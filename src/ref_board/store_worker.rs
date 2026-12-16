//! One FIFO actor owns SQLite and image coding. Clients submit/poll only.
//! Keep this join owner outside run_native; UI on_exit only calls `retire`.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
};

use image::RgbaImage;

use super::{
    image_codec,
    model::*,
    store::{AddItemResult, Store, StoreError, StoreResult},
};

#[derive(Debug)]
pub(crate) enum Request {
    LoadSummary,
    LoadItems(WorkspaceId),
    /// Encoded BLOB and metadata, when the caller needs the persisted representation.
    LoadImage(ImageHash),
    /// Display preparation also decodes on this worker, never on the board/UI thread.
    DecodeImage(ImageHash),
    /// Send on the display-only reply channel: failures affect only this image.
    DecodeDisplay {
        hash: ImageHash,
        max_long_edge: u32,
    },
    /// Immutable snapshot with a clipboard generation reserved at acceptance.
    CopyItem {
        image_hash: ImageHash,
        view: ItemView,
        seq: u64,
    },
    CreateWorkspace(String),
    RenameWorkspace {
        workspace: WorkspaceId,
        name: String,
    },
    SetTopmost {
        workspace: WorkspaceId,
        topmost: bool,
    },
    DeleteWorkspace(WorkspaceId),
    /// Shares the original with history; limit/hash/encode run on the actor.
    AddItem {
        workspace: WorkspaceId,
        image: std::sync::Arc<RgbaImage>,
        source_label: String,
        item: NewItem,
        budget_bytes: u64,
    },
    DuplicateItem(ItemId),
    RaiseItem(ItemId),
    RemoveItem(ItemId),
    UpdatePlacement {
        item: ItemId,
        placement: Placement,
    },
    SaveMarks {
        item: ItemId,
        marks: Vec<super::marks::Mark>,
    },
    UpdateMemo {
        item: ItemId,
        memo: String,
    },
    UpdateView {
        item: ItemId,
        view: ItemView,
    },
    UpdateCrop {
        item: ItemId,
        view: ItemView,
        placement: Placement,
    },
    SetDisplayState(DisplayState),
    SetOperationMode(OperationMode),
    #[cfg(test)]
    Panic,
}

impl Request {
    fn is_mutation(&self) -> bool {
        !matches!(
            self,
            Self::LoadSummary
                | Self::LoadItems(_)
                | Self::LoadImage(_)
                | Self::DecodeImage(_)
                | Self::DecodeDisplay { .. }
                | Self::CopyItem { .. }
        )
    }
}

#[derive(Debug)]
pub(crate) struct DecodedImage {
    pub meta: ImageMeta,
    pub rgba: RgbaImage,
}

#[derive(Debug)]
pub(crate) enum Response {
    Summary(Summary),
    Items(Vec<ItemRow>),
    Image(Option<StoredImage>),
    DecodedImage(Option<DecodedImage>),
    DisplayImage(Option<super::display_pixels::DisplayPixels>),
    Workspace(Workspace),
    Added(AddItemResult),
    Duplicated(Option<ItemRow>),
    Raised { item: ItemId, z: Option<i64> },
    Changed(bool),
    Saved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorkerError {
    Store(StoreError),
    ChangesStopped,
    Unavailable,
    Stopped,
}

impl std::fmt::Display for WorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(error) => std::fmt::Display::fmt(error, f),
            Self::ChangesStopped => f.write_str("付箋ボードの変更を止めています"),
            Self::Unavailable => f.write_str("このセッションでは付箋ボードを使えません"),
            Self::Stopped => f.write_str("付箋ボードの受付は終了しています"),
        }
    }
}
impl std::error::Error for WorkerError {}

pub(crate) type WorkerResult = Result<Response, WorkerError>;

struct Envelope {
    request: Request,
    reply: mpsc::Sender<WorkerResult>,
    wake: Box<dyn FnOnce() + Send>,
}

/// The single sender stays inside admission's lock. No clone can bypass retire.
#[derive(Clone)]
pub(crate) struct StoreClient(Arc<Mutex<Option<mpsc::Sender<Envelope>>>>);

impl StoreClient {
    /// Ok means accepted into the FIFO, not that persistence has completed.
    /// The unbounded channel's send does no DB/codec work and waits on no worker.
    pub fn send(
        &self,
        request: Request,
        reply: mpsc::Sender<WorkerResult>,
        wake: Box<dyn FnOnce() + Send>,
    ) -> Result<(), WorkerError> {
        let admission = self.0.lock().unwrap();
        let tx = admission.as_ref().ok_or(WorkerError::Stopped)?;
        tx.send(Envelope {
            request,
            reply,
            wake,
        })
        .map_err(|_| WorkerError::Unavailable)
    }

    /// Nonblocking UI-side stop, shared by every client clone. Accepted work drains.
    pub fn retire(&self) {
        self.0.lock().unwrap().take();
    }
}

pub(crate) struct StoreWorker {
    client: StoreClient,
    thread: Option<JoinHandle<()>>,
}

impl StoreWorker {
    pub fn start() -> std::io::Result<Self> {
        Self::start_with(Store::open)
    }

    pub fn start_at(path: PathBuf) -> std::io::Result<Self> {
        Self::start_with(move || Store::open_at(&path))
    }

    fn start_with(
        open: impl FnOnce() -> StoreResult<Store> + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_clipboard_write(open, spawn_clipboard_write)
    }

    /// Keep the native clipboard boundary replaceable without bypassing the actor,
    /// its request snapshots, or the persisted-image decode and pixel transforms.
    fn start_with_clipboard_write(
        open: impl FnOnce() -> StoreResult<Store> + Send + 'static,
        clipboard_write: impl FnMut(RgbaImage, u64) -> StoreResult<()> + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_request_observer(open, clipboard_write, |_| {})
    }

    #[cfg(test)]
    pub(crate) fn start_at_observing_requests(
        path: PathBuf,
        observer: impl FnMut(&Request) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_request_observer(
            move || Store::open_at(&path),
            spawn_clipboard_write,
            observer,
        )
    }

    fn start_with_request_observer(
        open: impl FnOnce() -> StoreResult<Store> + Send + 'static,
        clipboard_write: impl FnMut(RgbaImage, u64) -> StoreResult<()> + Send + 'static,
        observer: impl FnMut(&Request) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("ref-board-store".into())
            .spawn(move || run(rx, open, clipboard_write, observer))?;
        Ok(Self {
            client: StoreClient(Arc::new(Mutex::new(Some(tx)))),
            thread: Some(thread),
        })
    }

    pub fn client(&self) -> StoreClient {
        self.client.clone()
    }

    /// Process-owner only, after UI/board shutdown. Never joins from an App pass.
    pub fn shutdown_and_join(&mut self) {
        self.client.retire();
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                crate::logger::log("[RefBoard] store worker terminated unexpectedly");
            }
        }
    }
}

impl Drop for StoreWorker {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}

enum Session {
    Writable(Store),
    ChangesStopped(Store),
    Unavailable(WorkerError),
}

impl Session {
    #[cfg(test)]
    fn process(&mut self, request: Request) -> WorkerResult {
        self.process_with_clipboard_write(request, &mut spawn_clipboard_write)
    }

    fn process_with_clipboard_write(
        &mut self,
        request: Request,
        clipboard_write: &mut impl FnMut(RgbaImage, u64) -> StoreResult<()>,
    ) -> WorkerResult {
        let mutation = request.is_mutation();
        let result = match self {
            Self::Unavailable(error) => return Err(error.clone()),
            Self::ChangesStopped(_) if mutation => return Err(WorkerError::ChangesStopped),
            Self::Writable(store) | Self::ChangesStopped(store) => {
                execute(store, request, clipboard_write)
            }
        };
        if let Err(error) = &result {
            crate::logger::log(&format!("[RefBoard] store request failed: {error}"));
            // Normal refusals are AddItemResult, not errors. Codec/validation failures
            // before a DB write do not activate the persistent-write failure policy.
            if mutation && matches!(error, StoreError::Database(_)) {
                if let Self::Writable(store) =
                    std::mem::replace(self, Self::Unavailable(WorkerError::Unavailable))
                {
                    *self = Self::ChangesStopped(store);
                }
                crate::logger::log("[RefBoard] 付箋ボードの変更を止めています");
            }
        }
        result.map_err(WorkerError::Store)
    }
}

fn run(
    rx: mpsc::Receiver<Envelope>,
    open: impl FnOnce() -> StoreResult<Store>,
    mut clipboard_write: impl FnMut(RgbaImage, u64) -> StoreResult<()>,
    mut observer: impl FnMut(&Request),
) {
    let mut session = match catch_unwind(AssertUnwindSafe(|| {
        let store = open()?;
        // Startup's one initial state read is also confined to this worker.
        store.load_summary()?;
        Ok::<_, StoreError>(store)
    })) {
        Ok(Ok(store)) => Session::Writable(store),
        Ok(Err(error)) => {
            crate::logger::log(&format!("[RefBoard] cannot open store: {error}"));
            Session::Unavailable(WorkerError::Store(error))
        }
        Err(_) => {
            crate::logger::log(
                "[RefBoard] store worker panicked while opening; unavailable for this session",
            );
            Session::Unavailable(WorkerError::Unavailable)
        }
    };
    // Disconnect means all senders were retired. recv drains every accepted request.
    for Envelope {
        request,
        reply,
        wake,
    } in rx
    {
        let result = match catch_unwind(AssertUnwindSafe(|| {
            observer(&request);
            session.process_with_clipboard_write(request, &mut clipboard_write)
        })) {
            Ok(result) => result,
            Err(_) => {
                crate::logger::log(
                    "[RefBoard] store worker panicked; unavailable for this session",
                );
                session = Session::Unavailable(WorkerError::Unavailable);
                Err(WorkerError::Unavailable)
            }
        };
        let _ = reply.send(result);
        // A disconnected recipient doesn't prevent draining or require an ACK.
        if catch_unwind(AssertUnwindSafe(wake)).is_err() {
            crate::logger::log(
                "[RefBoard] store wake callback panicked; unavailable for this session",
            );
            session = Session::Unavailable(WorkerError::Unavailable);
        }
    }
}

fn execute(
    store: &mut Store,
    request: Request,
    clipboard_write: &mut impl FnMut(RgbaImage, u64) -> StoreResult<()>,
) -> StoreResult<Response> {
    Ok(match request {
        Request::LoadSummary => Response::Summary(store.load_summary()?),
        Request::LoadItems(ws) => Response::Items(store.load_items(ws)?),
        Request::LoadImage(hash) => Response::Image(store.load_image(hash)?),
        Request::DecodeImage(hash) => Response::DecodedImage(decode_image(store, hash)?),
        Request::DecodeDisplay {
            hash,
            max_long_edge,
        } => {
            if max_long_edge == 0 {
                return Err(StoreError::InvalidData(
                    "display size limit must be positive".into(),
                ));
            }
            let image = decode_image(store, hash)?.map(|mut image| {
                image.rgba = image_codec::limit_long_edge(
                    image.rgba,
                    max_long_edge.min(image_codec::MAX_LONG_EDGE),
                );
                super::display_pixels::DisplayPixels::from_decoded(image)
            });
            Response::DisplayImage(image)
        }
        Request::CopyItem {
            image_hash,
            view,
            seq,
        } => {
            if let Some(image) = decode_image(store, image_hash)? {
                let rgba = copy_pixels(image.rgba, &view)?;
                clipboard_write(rgba, seq)?;
            }
            Response::Saved
        }
        Request::CreateWorkspace(name) => Response::Workspace(store.create_workspace(&name)?),
        Request::RenameWorkspace { workspace, name } => {
            Response::Changed(store.rename_workspace(workspace, &name)?)
        }
        Request::SetTopmost { workspace, topmost } => {
            Response::Changed(store.set_topmost(workspace, topmost)?)
        }
        Request::DeleteWorkspace(ws) => Response::Changed(store.delete_workspace(ws)?),
        Request::AddItem {
            workspace,
            image,
            source_label,
            item,
            budget_bytes,
        } => Response::Added(store.add_rgba_item(
            workspace,
            image,
            source_label,
            &item,
            budget_bytes,
        )?),
        Request::DuplicateItem(item) => Response::Duplicated(store.duplicate_item(item)?),
        Request::RaiseItem(item) => Response::Raised {
            item,
            z: store.raise_item(item)?,
        },
        Request::RemoveItem(item) => Response::Changed(store.remove_item(item)?),
        Request::UpdatePlacement { item, placement } => {
            Response::Changed(store.update_placement(item, &placement)?)
        }
        Request::SaveMarks { item, marks } => Response::Changed(store.update_marks(item, &marks)?),
        Request::UpdateMemo { item, memo } => Response::Changed(store.update_memo(item, &memo)?),
        Request::UpdateView { item, view } => Response::Changed(store.update_view(item, &view)?),
        Request::UpdateCrop {
            item,
            view,
            placement,
        } => Response::Changed(store.update_crop(item, &view, &placement)?),
        Request::SetDisplayState(state) => {
            store.set_display_state(state)?;
            Response::Saved
        }
        Request::SetOperationMode(mode) => {
            store.set_operation_mode(mode)?;
            Response::Saved
        }
        #[cfg(test)]
        Request::Panic => panic!("injected store worker panic"),
    })
}

fn decode_image(store: &Store, hash: ImageHash) -> StoreResult<Option<DecodedImage>> {
    store
        .load_image(hash)?
        .map(|image| {
            let rgba = image_codec::decode_webp(&image.webp)?;
            if rgba.dimensions() != (image.meta.width, image.meta.height) {
                return Err(StoreError::InvalidData(
                    "saved image dimensions do not match WebP".into(),
                ));
            }
            Ok(DecodedImage {
                meta: image.meta,
                rgba,
            })
        })
        .transpose()
}

/// Crop in source axes, flip in those same axes, then rotate clockwise, matching
/// geometry::transformed_bounds. Opacity belongs to the window, not copied pixels.
fn copy_pixels(image: RgbaImage, view: &ItemView) -> StoreResult<RgbaImage> {
    if !view.is_valid() || image.width() == 0 || image.height() == 0 {
        return Err(StoreError::InvalidData("invalid copy geometry".into()));
    }
    let x = (view.crop.left * f64::from(image.width())).floor() as u32;
    let y = (view.crop.top * f64::from(image.height())).floor() as u32;
    let right = (view.crop.right * f64::from(image.width())).ceil() as u32;
    let bottom = (view.crop.bottom * f64::from(image.height())).ceil() as u32;
    let mut rgba = image::imageops::crop_imm(&image, x, y, right - x, bottom - y).to_image();
    if view.flip_h {
        image::imageops::flip_horizontal_in_place(&mut rgba);
    }
    if view.flip_v {
        image::imageops::flip_vertical_in_place(&mut rgba);
    }
    Ok(match view.rotation {
        Rotation90::Deg0 => rgba,
        Rotation90::Deg90 => image::imageops::rotate90(&rgba),
        Rotation90::Deg180 => image::imageops::rotate180(&rgba),
        Rotation90::Deg270 => image::imageops::rotate270(&rgba),
    })
}

fn spawn_clipboard_write(rgba: RgbaImage, seq: u64) -> StoreResult<()> {
    thread::Builder::new()
        .name("ref-board-copy".into())
        .spawn(move || {
            if catch_unwind(AssertUnwindSafe(|| {
                crate::ui_dialogs::context_menu::set_image_to_clipboard(
                    &image::DynamicImage::ImageRgba8(rgba),
                    seq,
                );
            }))
            .is_err()
            {
                crate::logger::log("[RefBoard] clipboard worker panicked");
            }
        })
        .map_err(|error| StoreError::Image(format!("cannot start clipboard worker: {error}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::store::DB_NAME;
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    fn submit(client: &StoreClient, request: Request) -> mpsc::Receiver<WorkerResult> {
        let (tx, rx) = mpsc::channel();
        client.send(request, tx, Box::new(|| {})).unwrap();
        rx
    }

    fn receive(rx: mpsc::Receiver<WorkerResult>) -> WorkerResult {
        rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    fn created(response: WorkerResult) -> WorkspaceId {
        match response.unwrap() {
            Response::Workspace(ws) => ws.id,
            other => panic!("unexpected response {other:?}"),
        }
    }

    #[test]
    fn requests_execute_fifo_and_shutdown_drains_accepted_writes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let mut worker = StoreWorker::start_at(path.clone()).unwrap();
        let client = worker.client();
        let clone = client.clone();
        let ws = created(receive(submit(
            &client,
            Request::CreateWorkspace("initial".into()),
        )));
        let mut replies = Vec::new();
        for index in 0..64 {
            replies.push(submit(
                &clone,
                Request::RenameWorkspace {
                    workspace: ws,
                    name: format!("name-{index}"),
                },
            ));
            replies.push(submit(&client, Request::LoadSummary));
        }
        // Do not collect responses as a precondition for join.
        worker.shutdown_and_join();
        let (tx, _) = mpsc::channel();
        assert_eq!(
            clone.send(Request::LoadSummary, tx, Box::new(|| {})),
            Err(WorkerError::Stopped)
        );
        for index in 0..64 {
            assert!(matches!(
                replies.remove(0).recv().unwrap().unwrap(),
                Response::Changed(true)
            ));
            match replies.remove(0).recv().unwrap().unwrap() {
                Response::Summary(summary) => {
                    assert_eq!(summary.workspaces[0].name, format!("name-{index}"))
                }
                other => panic!("unexpected response {other:?}"),
            }
        }
        assert_eq!(
            Store::open_at(&path)
                .unwrap()
                .load_summary()
                .unwrap()
                .workspaces[0]
                .name,
            "name-63"
        );
        worker.shutdown_and_join(); // Idempotent, including Drop.
    }

    #[test]
    fn retire_stops_all_clones_but_keeps_accepted_requests() {
        let temp = tempfile::tempdir().unwrap();
        let mut worker = StoreWorker::start_at(temp.path().join(DB_NAME)).unwrap();
        let client = worker.client();
        let clone = client.clone();
        let first = submit(&client, Request::CreateWorkspace("accepted".into()));
        client.retire();
        let (tx, _) = mpsc::channel();
        assert_eq!(
            clone.send(
                Request::CreateWorkspace("rejected".into()),
                tx,
                Box::new(|| {})
            ),
            Err(WorkerError::Stopped)
        );
        worker.shutdown_and_join();
        created(receive(first));
        assert_eq!(
            Store::open_at(&temp.path().join(DB_NAME))
                .unwrap()
                .load_summary()
                .unwrap()
                .workspaces
                .len(),
            1
        );
    }

    #[test]
    fn write_failure_stops_queued_changes_but_reads_continue() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let ws = {
            let mut store = Store::open_at(&path).unwrap();
            store.create_workspace("original").unwrap().id
        };
        let mut worker = StoreWorker::start_with(move || Store::open_query_only_at(&path)).unwrap();
        let client = worker.client();
        let fail = submit(
            &client,
            Request::RenameWorkspace {
                workspace: ws,
                name: "cannot-save".into(),
            },
        );
        let reject = submit(&client, Request::CreateWorkspace("also-rejected".into()));
        let read = submit(&client, Request::LoadSummary);
        worker.shutdown_and_join();
        assert!(matches!(
            receive(fail),
            Err(WorkerError::Store(StoreError::Database(_)))
        ));
        assert!(matches!(receive(reject), Err(WorkerError::ChangesStopped)));
        match receive(read).unwrap() {
            Response::Summary(summary) => {
                assert_eq!(summary.workspaces.len(), 1);
                assert_eq!(summary.workspaces[0].name, "original");
            }
            other => panic!("unexpected response {other:?}"),
        }
    }

    #[test]
    fn normal_add_refusals_do_not_stop_changes() {
        let temp = tempfile::tempdir().unwrap();
        let mut worker = StoreWorker::start_at(temp.path().join(DB_NAME)).unwrap();
        let client = worker.client();
        let ws = created(receive(submit(
            &client,
            Request::CreateWorkspace("first".into()),
        )));
        let request = |workspace, budget_bytes| Request::AddItem {
            workspace,
            image: RgbaImage::new(1, 1).into(),
            source_label: "source".into(),
            item: NewItem::default(),
            budget_bytes,
        };
        assert!(matches!(
            receive(submit(&client, request(ws, 0))),
            Ok(Response::Added(AddItemResult::OverBudget))
        ));
        assert!(matches!(
            receive(submit(&client, request(WorkspaceId(ws.0 + 1), 4))),
            Ok(Response::Added(AddItemResult::WorkspaceMissing))
        ));
        created(receive(submit(
            &client,
            Request::CreateWorkspace("still-writable".into()),
        )));
        assert!(matches!(
            receive(submit(&client, request(ws, 4))),
            Ok(Response::Added(AddItemResult::Added(_)))
        ));
        worker.shutdown_and_join();
    }

    #[test]
    fn reply_is_sent_before_wake_and_disconnected_recipients_do_not_block_drain() {
        let temp = tempfile::tempdir().unwrap();
        let mut worker = StoreWorker::start_at(temp.path().join(DB_NAME)).unwrap();
        let client = worker.client();
        let (reply, response) = mpsc::channel();
        let (notice, observed) = mpsc::channel();
        client
            .send(
                Request::LoadSummary,
                reply,
                Box::new(move || {
                    notice
                        .send(matches!(response.try_recv(), Ok(Ok(Response::Summary(_)))))
                        .unwrap();
                }),
            )
            .unwrap();
        assert!(observed.recv_timeout(Duration::from_secs(10)).unwrap());
        let wakes = Arc::new(AtomicUsize::new(0));
        let (reply, response) = mpsc::channel();
        drop(response);
        let count = wakes.clone();
        client
            .send(
                Request::CreateWorkspace("saved-without-recipient".into()),
                reply,
                Box::new(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                }),
            )
            .unwrap();
        worker.shutdown_and_join();
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        assert_eq!(
            Store::open_at(&temp.path().join(DB_NAME))
                .unwrap()
                .load_summary()
                .unwrap()
                .workspaces
                .len(),
            1
        );
    }

    #[test]
    fn panic_disables_session_and_replies_to_remaining_requests() {
        let temp = tempfile::tempdir().unwrap();
        let mut worker = StoreWorker::start_at(temp.path().join(DB_NAME)).unwrap();
        let client = worker.client();
        let panic = submit(&client, Request::Panic);
        let write = submit(&client, Request::CreateWorkspace("must-not-write".into()));
        let read = submit(&client, Request::LoadSummary);
        worker.shutdown_and_join();
        for rx in [panic, write, read] {
            assert!(matches!(receive(rx), Err(WorkerError::Unavailable)));
        }
        assert!(
            Store::open_at(&temp.path().join(DB_NAME))
                .unwrap()
                .load_summary()
                .unwrap()
                .workspaces
                .is_empty()
        );
    }

    #[test]
    fn open_panic_and_wake_panic_disable_session_without_restart() {
        let mut worker = StoreWorker::start_with(|| panic!("injected open panic")).unwrap();
        assert!(matches!(
            receive(submit(&worker.client(), Request::LoadSummary)),
            Err(WorkerError::Unavailable)
        ));
        worker.shutdown_and_join();

        let temp = tempfile::tempdir().unwrap();
        let mut worker = StoreWorker::start_at(temp.path().join(DB_NAME)).unwrap();
        let client = worker.client();
        let (tx, rx) = mpsc::channel();
        client
            .send(
                Request::LoadSummary,
                tx,
                Box::new(|| panic!("injected wake panic")),
            )
            .unwrap();
        assert!(matches!(receive(rx), Ok(Response::Summary(_))));
        assert!(matches!(
            receive(submit(&client, Request::LoadSummary)),
            Err(WorkerError::Unavailable)
        ));
        worker.shutdown_and_join();
    }

    #[test]
    fn unknown_version_is_typed_and_preserved_by_worker() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE original(value TEXT); INSERT INTO original VALUES('keep'); PRAGMA user_version=99;").unwrap();
        }
        let bytes = std::fs::read(&path).unwrap();
        let mut worker = StoreWorker::start_at(path.clone()).unwrap();
        let client = worker.client();
        for request in [Request::LoadSummary, Request::CreateWorkspace("no".into())] {
            assert!(matches!(
                receive(submit(&client, request)),
                Err(WorkerError::Store(StoreError::UnsupportedVersion(99)))
            ));
        }
        worker.shutdown_and_join();
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn open_failure_is_reported_without_recreating_path() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        std::fs::create_dir(&path).unwrap();
        let mut worker = StoreWorker::start_at(path.clone()).unwrap();
        assert!(matches!(
            receive(submit(&worker.client(), Request::LoadSummary)),
            Err(WorkerError::Store(StoreError::Database(_)))
        ));
        worker.shutdown_and_join();
        assert!(path.is_dir());
    }

    #[test]
    fn image_prepare_and_decode_run_through_worker() {
        let temp = tempfile::tempdir().unwrap();
        let mut worker = StoreWorker::start_at(temp.path().join(DB_NAME)).unwrap();
        let client = worker.client();
        let ws = created(receive(submit(
            &client,
            Request::CreateWorkspace("board".into()),
        )));
        let image = RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 120]));
        let hash = image_codec::image_hash(2, 1, image.as_raw());
        assert!(matches!(
            receive(submit(
                &client,
                Request::AddItem {
                    workspace: ws,
                    image: image.clone().into(),
                    source_label: "label".into(),
                    item: NewItem::default(),
                    budget_bytes: 8
                }
            )),
            Ok(Response::Added(AddItemResult::Added(_)))
        ));
        match receive(submit(&client, Request::DecodeImage(hash))).unwrap() {
            Response::DecodedImage(Some(decoded)) => {
                assert_eq!(decoded.rgba, image);
                assert_eq!(decoded.meta.hash, hash);
                assert_eq!(decoded.meta.source_label, "label");
            }
            other => panic!("unexpected response {other:?}"),
        }
        worker.shutdown_and_join();
    }

    #[test]
    fn queued_add_then_multiple_raises_use_actor_order_even_before_replies_are_collected() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let mut worker = StoreWorker::start_at(path.clone()).unwrap();
        let client = worker.client();
        let ws = created(receive(submit(
            &client,
            Request::CreateWorkspace("board".into()),
        )));
        let add = || Request::AddItem {
            workspace: ws,
            image: RgbaImage::new(1, 1).into(),
            source_label: "test".into(),
            item: NewItem::default(),
            budget_bytes: 4,
        };
        let Response::Added(AddItemResult::Added(first)) = receive(submit(&client, add())).unwrap()
        else {
            panic!()
        };
        let Response::Added(AddItemResult::Added(second)) =
            receive(submit(&client, add())).unwrap()
        else {
            panic!()
        };
        // This add remains uncollected while A then B are raised. Last accepted
        // raise wins; no reducer estimate or pending reply can suppress either.
        let pending_add = submit(&client, add());
        let raise_a = submit(&client, Request::RaiseItem(first.id));
        let raise_b = submit(&client, Request::RaiseItem(second.id));
        let raise_b_again = submit(&client, Request::RaiseItem(second.id));
        worker.shutdown_and_join();
        let Response::Added(AddItemResult::Added(third)) = receive(pending_add).unwrap() else {
            panic!()
        };
        assert_eq!((first.z, second.z, third.z), (1, 2, 3));
        assert!(
            matches!(receive(raise_a), Ok(Response::Raised { item, z: Some(4) }) if item == first.id)
        );
        assert!(
            matches!(receive(raise_b), Ok(Response::Raised { item, z: Some(5) }) if item == second.id)
        );
        assert!(
            matches!(receive(raise_b_again), Ok(Response::Raised { item, z: Some(5) }) if item == second.id)
        );
        let rows = Store::open_at(&path).unwrap().load_items(ws).unwrap();
        assert_eq!(
            rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            vec![third.id, first.id, second.id]
        );
    }

    #[test]
    fn display_worker_returns_validated_premultiplied_bgra_and_keeps_copy_rgba_unchanged() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let (send, written) = mpsc::channel();
        let mut worker = StoreWorker::start_with_clipboard_write(
            move || Store::open_at(&path),
            move |rgba, _| {
                send.send(rgba).unwrap();
                Ok(())
            },
        )
        .unwrap();
        let client = worker.client();
        let ws = created(receive(submit(
            &client,
            Request::CreateWorkspace("pixels".into()),
        )));
        let source =
            RgbaImage::from_raw(3, 1, vec![255, 100, 40, 128, 9, 8, 7, 0, 3, 2, 1, 255]).unwrap();
        let hash = image_codec::image_hash(3, 1, source.as_raw());
        receive(submit(
            &client,
            Request::AddItem {
                workspace: ws,
                image: source.clone().into(),
                source_label: "pixels".into(),
                item: NewItem::default(),
                budget_bytes: 12,
            },
        ))
        .unwrap();
        let Response::DisplayImage(Some(mut display)) = receive(submit(
            &client,
            Request::DecodeDisplay {
                hash,
                max_long_edge: 8192,
            },
        ))
        .unwrap() else {
            panic!("missing display")
        };
        assert_eq!((display.width, display.height), (3, 1));
        assert_eq!(display.meta.hash, hash);
        assert_eq!(display.validated_pitch(), Some(12));
        assert_eq!(
            display.bgra_premultiplied,
            [20, 50, 128, 128, 0, 0, 0, 0, 1, 2, 3, 255]
        );
        display.bgra_premultiplied.pop();
        assert_eq!(display.validated_pitch(), None);
        display.width = u32::MAX;
        assert_eq!(display.validated_pitch(), None);
        display.width = 0;
        assert_eq!(display.validated_pitch(), None);
        let Response::DecodedImage(Some(decoded)) =
            receive(submit(&client, Request::DecodeImage(hash))).unwrap()
        else {
            panic!("missing rgba")
        };
        assert_eq!(decoded.rgba, source);
        receive(submit(
            &client,
            Request::CopyItem {
                image_hash: hash,
                view: ItemView::default(),
                seq: 1,
            },
        ))
        .unwrap();
        assert_eq!(
            written
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap(),
            source
        );
        worker.shutdown_and_join();
    }

    #[test]
    fn display_decode_downscales_only_pixels_and_failures_do_not_stop_writes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let mut store = Store::open_at(&path).unwrap();
        let ws = store.create_workspace("board").unwrap().id;
        let rgba = RgbaImage::from_pixel(8, 4, image::Rgba([12, 34, 56, 200]));
        let AddItemResult::Added(row) = store
            .add_rgba_item(ws, rgba, "label".into(), &NewItem::default(), 128)
            .unwrap()
        else {
            panic!()
        };
        let mut session = Session::Writable(store);
        let response = session
            .process(Request::DecodeDisplay {
                hash: row.image_hash,
                max_long_edge: 3,
            })
            .unwrap();
        let Response::DisplayImage(Some(decoded)) = response else {
            panic!()
        };
        assert_eq!((decoded.width, decoded.height), (3, 2));
        assert_eq!(decoded.validated_pitch(), Some(12));
        assert_eq!((decoded.meta.width, decoded.meta.height), (8, 4));
        assert_eq!(decoded.meta.hash, row.image_hash);
        assert!(matches!(
            session.process(Request::DecodeDisplay {
                hash: row.image_hash,
                max_long_edge: 0
            }),
            Err(WorkerError::Store(StoreError::InvalidData(_)))
        ));
        // Corrupt just one raster through a second connection; the next decode
        // fails on its dedicated response path and the session remains writable.
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE images SET webp=x'0001' WHERE hash=?1",
            [row.image_hash.to_string()],
        )
        .unwrap();
        assert!(matches!(
            session.process(Request::DecodeDisplay {
                hash: row.image_hash,
                max_long_edge: 8192
            }),
            Err(WorkerError::Store(StoreError::Image(_)))
        ));
        assert!(matches!(
            session.process(Request::CreateWorkspace("still writable".into())),
            Ok(Response::Workspace(_))
        ));
    }

    #[test]
    fn display_and_copy_are_read_only_when_changes_have_stopped() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = Store::open_at(&temp.path().join(DB_NAME)).unwrap();
        let ws = store.create_workspace("board").unwrap().id;
        let AddItemResult::Added(row) = store
            .add_rgba_item(
                ws,
                RgbaImage::new(2, 1),
                "test".into(),
                &NewItem::default(),
                8,
            )
            .unwrap()
        else {
            panic!()
        };
        let mut session = Session::ChangesStopped(store);
        assert!(matches!(
            session.process(Request::DecodeDisplay {
                hash: row.image_hash,
                max_long_edge: 1
            }),
            Ok(Response::DisplayImage(Some(_)))
        ));
        let request = Request::CopyItem {
            image_hash: ImageHash([0xff; 32]),
            view: ItemView::default(),
            seq: 12,
        };
        assert!(!request.is_mutation());
        assert!(matches!(
            session.process_with_clipboard_write(request, &mut |_, _| {
                panic!("missing data must not invoke the clipboard writer")
            }),
            Ok(Response::Saved)
        ));
        let mut copied = None;
        assert!(matches!(
            session.process_with_clipboard_write(
                Request::CopyItem {
                    image_hash: row.image_hash,
                    view: ItemView {
                        rotation: Rotation90::Deg90,
                        opacity: 0.1,
                        ..Default::default()
                    },
                    seq: 13,
                },
                &mut |rgba, seq| {
                    copied = Some((rgba, seq));
                    Ok(())
                }
            ),
            Ok(Response::Saved)
        ));
        let (rgba, seq) = copied.unwrap();
        // The payload view wins over the stored item's default view, even
        // after mutations have stopped. No new clipboard generation is issued.
        assert_eq!(rgba.dimensions(), (1, 2));
        assert_eq!(seq, 13);
        assert!(matches!(
            session.process(Request::RaiseItem(row.id)),
            Err(WorkerError::ChangesStopped)
        ));
        assert!(matches!(
            session.process(Request::DecodeDisplay {
                hash: ImageHash([0xff; 32]),
                max_long_edge: 1
            }),
            Ok(Response::DisplayImage(None))
        ));
    }

    #[test]
    fn copy_requests_apply_fractional_source_crop_all_flips_and_rotations_without_opacity() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        // Source labels 1..=20, row-major. Every RGBA component is observable,
        // including RGB under zero alpha and alpha values 0, 1, 128 and 255.
        let source = RgbaImage::from_fn(5, 4, |x, y| {
            let label = (y * 5 + x + 1) as u8;
            image::Rgba([
                label,
                label * 3,
                255 - label,
                [0, 1, 128, 255][usize::from(label % 4)],
            ])
        });
        let hash = image_codec::image_hash(5, 4, source.as_raw());
        let (written, writes) = mpsc::channel();
        let caller = thread::current().id();
        let mut worker = StoreWorker::start_with_clipboard_write(
            move || Store::open_at(&path),
            move |rgba, seq| {
                assert_ne!(thread::current().id(), caller);
                written.send((rgba, seq)).unwrap();
                Ok(())
            },
        )
        .unwrap();
        let client = worker.client();
        let ws = created(receive(submit(
            &client,
            Request::CreateWorkspace("copy".into()),
        )));
        assert!(matches!(
            receive(submit(
                &client,
                Request::AddItem {
                    workspace: ws,
                    image: source.clone().into(),
                    source_label: "copy".into(),
                    item: NewItem::default(),
                    budget_bytes: 80,
                }
            )),
            Ok(Response::Added(AddItemResult::Added(_)))
        ));
        // The fractional source rectangle covers exactly 7 8 9 / 12 13 14.
        // Expected labels are explicit so the oracle uses no production
        // crop/flip/rotation helpers or coordinate-transform formula.
        let cases = [
            (
                false,
                false,
                Rotation90::Deg0,
                (3, 2),
                [7, 8, 9, 12, 13, 14],
            ),
            (
                false,
                false,
                Rotation90::Deg90,
                (2, 3),
                [12, 7, 13, 8, 14, 9],
            ),
            (
                false,
                false,
                Rotation90::Deg180,
                (3, 2),
                [14, 13, 12, 9, 8, 7],
            ),
            (
                false,
                false,
                Rotation90::Deg270,
                (2, 3),
                [9, 14, 8, 13, 7, 12],
            ),
            (true, false, Rotation90::Deg0, (3, 2), [9, 8, 7, 14, 13, 12]),
            (
                true,
                false,
                Rotation90::Deg90,
                (2, 3),
                [14, 9, 13, 8, 12, 7],
            ),
            (
                true,
                false,
                Rotation90::Deg180,
                (3, 2),
                [12, 13, 14, 7, 8, 9],
            ),
            (
                true,
                false,
                Rotation90::Deg270,
                (2, 3),
                [7, 12, 8, 13, 9, 14],
            ),
            (false, true, Rotation90::Deg0, (3, 2), [12, 13, 14, 7, 8, 9]),
            (
                false,
                true,
                Rotation90::Deg90,
                (2, 3),
                [7, 12, 8, 13, 9, 14],
            ),
            (
                false,
                true,
                Rotation90::Deg180,
                (3, 2),
                [9, 8, 7, 14, 13, 12],
            ),
            (
                false,
                true,
                Rotation90::Deg270,
                (2, 3),
                [14, 9, 13, 8, 12, 7],
            ),
            (true, true, Rotation90::Deg0, (3, 2), [14, 13, 12, 9, 8, 7]),
            (true, true, Rotation90::Deg90, (2, 3), [9, 14, 8, 13, 7, 12]),
            (
                true,
                true,
                Rotation90::Deg180,
                (3, 2),
                [7, 8, 9, 12, 13, 14],
            ),
            (
                true,
                true,
                Rotation90::Deg270,
                (2, 3),
                [12, 7, 13, 8, 14, 9],
            ),
        ];
        let mut seq = 730;
        for (flip_h, flip_v, rotation, dimensions, labels) in cases {
            let expected = labels.map(|label| {
                let index = label - 1;
                *source.get_pixel(index % 5, index / 5)
            });
            for opacity in [0.1, 0.25, 0.75, 1.0] {
                seq += 1;
                let view = ItemView {
                    crop: NormRect {
                        left: 0.21,
                        top: 0.26,
                        right: 0.79,
                        bottom: 0.74,
                    },
                    flip_h,
                    flip_v,
                    rotation,
                    opacity,
                };
                assert!(matches!(
                    receive(submit(
                        &client,
                        Request::CopyItem {
                            image_hash: hash,
                            view: view.clone(),
                            seq
                        }
                    )),
                    Ok(Response::Saved)
                ));
                let (rgba, received_seq) = writes.recv_timeout(Duration::from_secs(10)).unwrap();
                assert_eq!(received_seq, seq);
                assert_eq!(rgba.dimensions(), dimensions, "{view:?}");
                assert_eq!(
                    rgba.pixels().copied().collect::<Vec<_>>(),
                    expected,
                    "{view:?}"
                );
            }
        }
        worker.shutdown_and_join();
        assert!(writes.try_recv().is_err());
    }

    #[test]
    fn copy_pixels_include_fractional_edges_and_preserve_subpixel_crops() {
        let source = RgbaImage::from_fn(4, 3, |x, y| {
            image::Rgba([(y * 4 + x + 1) as u8, 12, 34, 128])
        });
        for (crop, dimensions, labels) in [
            (
                NormRect::default(),
                (4, 3),
                vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
            ),
            (
                NormRect {
                    left: 0.25,
                    top: 0.0,
                    right: 0.75,
                    bottom: 1.0,
                },
                (2, 3),
                vec![2, 3, 6, 7, 10, 11],
            ),
            (
                NormRect {
                    left: 0.26,
                    top: 0.34,
                    right: 0.27,
                    bottom: 0.35,
                },
                (1, 1),
                vec![6],
            ),
            // An arbitrarily narrow crop crossing a pixel boundary needs both pixels.
            (
                NormRect {
                    left: 0.499,
                    top: 0.34,
                    right: 0.501,
                    bottom: 0.35,
                },
                (2, 1),
                vec![6, 7],
            ),
            (
                NormRect {
                    left: 0.99,
                    top: 0.99,
                    right: 1.0,
                    bottom: 1.0,
                },
                (1, 1),
                vec![12],
            ),
        ] {
            let rgba = copy_pixels(
                source.clone(),
                &ItemView {
                    crop,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(rgba.dimensions(), dimensions, "{crop:?}");
            assert_eq!(
                rgba.pixels().map(|pixel| pixel[0]).collect::<Vec<_>>(),
                labels,
                "{crop:?}"
            );
            assert!(rgba.pixels().all(|pixel| pixel[3] == 128));
        }
    }

    #[test]
    fn copy_request_invalid_geometry_and_corrupt_image_never_reach_clipboard_writer() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let mut store = Store::open_at(&path).unwrap();
        let ws = store.create_workspace("copy".into()).unwrap().id;
        let AddItemResult::Added(row) = store
            .add_rgba_item(
                ws,
                RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 128])),
                "copy".into(),
                &NewItem::default(),
                8,
            )
            .unwrap()
        else {
            panic!()
        };
        let mut session = Session::Writable(store);
        let mut unexpected_write = |_, _| panic!("invalid copy must not reach native clipboard");
        for crop in [
            NormRect {
                left: f64::NAN,
                ..Default::default()
            },
            NormRect {
                left: -0.01,
                ..Default::default()
            },
            NormRect {
                right: 1.01,
                ..Default::default()
            },
            NormRect {
                right: 0.0,
                ..Default::default()
            },
        ] {
            assert!(matches!(
                session.process_with_clipboard_write(
                    Request::CopyItem {
                        image_hash: row.image_hash,
                        view: ItemView {
                            crop,
                            ..Default::default()
                        },
                        seq: 42,
                    },
                    &mut unexpected_write,
                ),
                Err(WorkerError::Store(StoreError::InvalidData(_)))
            ));
        }
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE images SET webp=x'0001' WHERE hash=?1",
            [row.image_hash.to_string()],
        )
        .unwrap();
        assert!(matches!(
            session.process_with_clipboard_write(
                Request::CopyItem {
                    image_hash: row.image_hash,
                    view: ItemView::default(),
                    seq: 43,
                },
                &mut unexpected_write,
            ),
            Err(WorkerError::Store(StoreError::Image(_)))
        ));
        assert!(matches!(
            session.process(Request::CreateWorkspace("still writable".into())),
            Ok(Response::Workspace(_))
        ));
    }
}
