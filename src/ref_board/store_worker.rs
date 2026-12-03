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
    /// Raster ownership transfers here; limit/hash/encode all run on the actor.
    AddItem {
        workspace: WorkspaceId,
        image: RgbaImage,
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
    DisplayImage(Option<DecodedImage>),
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
        let (tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("ref-board-store".into())
            .spawn(move || run(rx, open))?;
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
    fn process(&mut self, request: Request) -> WorkerResult {
        let mutation = request.is_mutation();
        let result = match self {
            Self::Unavailable(error) => return Err(error.clone()),
            Self::ChangesStopped(_) if mutation => return Err(WorkerError::ChangesStopped),
            Self::Writable(store) | Self::ChangesStopped(store) => execute(store, request),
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

fn run(rx: mpsc::Receiver<Envelope>, open: impl FnOnce() -> StoreResult<Store>) {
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
        let result = match catch_unwind(AssertUnwindSafe(|| session.process(request))) {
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

fn execute(store: &mut Store, request: Request) -> StoreResult<Response> {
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
                image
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
                spawn_clipboard_write(rgba, seq)?;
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
            image: RgbaImage::new(1, 1),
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
                    image: image.clone(),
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
            image: RgbaImage::new(1, 1),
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
        assert_eq!(decoded.rgba.dimensions(), (3, 2));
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
        // Missing data has no clipboard side effect, but still exercises the
        // actual read-only session admission and fixed request snapshot.
        assert!(matches!(session.process(request), Ok(Response::Saved)));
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
    fn copy_pixels_apply_source_crop_flips_then_clockwise_rotation_without_opacity() {
        // Source rows: 1 2 3 4 / 5 6 7 8 / 9 10 11 12.
        let source =
            RgbaImage::from_fn(4, 3, |x, y| image::Rgba([(y * 4 + x + 1) as u8, 0, 0, 171]));
        let values = |image: RgbaImage| image.pixels().map(|pixel| pixel[0]).collect::<Vec<_>>();
        let base = ItemView {
            crop: NormRect {
                left: 0.25,
                top: 0.0,
                right: 0.75,
                bottom: 1.0,
            },
            opacity: 0.25,
            ..Default::default()
        };
        let cropped = copy_pixels(source.clone(), &base).unwrap();
        assert_eq!(cropped.dimensions(), (2, 3));
        assert!(cropped.pixels().all(|pixel| pixel[3] == 171));
        assert_eq!(values(cropped), vec![2, 3, 6, 7, 10, 11]);
        for (rotation, expected) in [
            (Rotation90::Deg0, vec![3, 2, 7, 6, 11, 10]),
            (Rotation90::Deg90, vec![11, 7, 3, 10, 6, 2]),
            (Rotation90::Deg180, vec![10, 11, 6, 7, 2, 3]),
            (Rotation90::Deg270, vec![2, 6, 10, 3, 7, 11]),
        ] {
            assert_eq!(
                values(
                    copy_pixels(
                        source.clone(),
                        &ItemView {
                            flip_h: true,
                            rotation,
                            ..base.clone()
                        }
                    )
                    .unwrap()
                ),
                expected
            );
        }
        assert_eq!(
            values(
                copy_pixels(
                    source.clone(),
                    &ItemView {
                        flip_v: true,
                        ..base.clone()
                    }
                )
                .unwrap()
            ),
            vec![10, 11, 6, 7, 2, 3]
        );
        let tiny = ItemView {
            crop: NormRect {
                left: 0.26,
                top: 0.34,
                right: 0.27,
                bottom: 0.35,
            },
            ..base
        };
        assert_eq!(values(copy_pixels(source, &tiny).unwrap()), vec![6]);
    }
}
