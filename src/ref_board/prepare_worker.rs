//! One lazy FIFO for drop inspection and rendering. A store acknowledgement
//! bounds raster handoff to one.
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};

use super::board_state::{AcceptedPlacement, RequestId};
use super::capture_pixels::{CaptureRect, Desktop, checked_pixel_bytes};
use crate::clipboard_capture::data::RawClipboardData;
use crate::materializer::{EditRenderer, MaterializePageEdits, MaterializeSource};

/// Raster jobs borrow the control's resource; queued jobs never retain pixels.
#[derive(Clone)]
pub(crate) enum PlacementMaterial {
    Edited(EditedPlacementMaterial),
    File(PathBuf),
    Clipboard(ClipboardMaterial),
    Capture(CaptureMaterial),
}

#[derive(Clone)]
pub(crate) struct CaptureMaterial {
    desktop: Weak<Desktop>,
    output: usize,
    rect: CaptureRect,
    history: Option<super::image_history::Request>,
}

#[derive(Clone)]
pub(crate) struct ClipboardMaterial {
    bytes: Weak<RawClipboardData>,
    history: Option<super::image_history::Request>,
}
impl std::ops::Deref for ClipboardMaterial {
    type Target = Weak<RawClipboardData>;
    fn deref(&self) -> &Self::Target {
        &self.bytes
    }
}

/// Captured by App without database reads. MergedSpread carries both pages and
/// uses the same renderer/compositor as edited export (including transparency).
#[derive(Clone)]
pub(crate) struct EditedPlacementMaterial {
    pub source: MaterializeSource,
    pub page_edits: Option<MaterializePageEdits>,
    pub pdf_render_long_edge: u32,
    pub raw_brightness: crate::raw::RawBrightness,
    pub source_label: String,
}

impl PlacementMaterial {
    pub fn file(path: PathBuf) -> Self {
        Self::File(path)
    }

    pub fn clipboard(bytes: &Arc<RawClipboardData>) -> Self {
        Self::Clipboard(ClipboardMaterial {
            bytes: Arc::downgrade(bytes),
            history: None,
        })
    }

    pub(super) fn with_history(mut self, history: Option<super::image_history::Request>) -> Self {
        match &mut self {
            Self::Clipboard(material) => material.history = history,
            Self::Capture(material) => material.history = history,
            Self::Edited(_) | Self::File(_) => {}
        }
        self
    }
    /// Edited and File are excluded regardless of an original source's filename.
    fn history(&self) -> Option<&super::image_history::Request> {
        match self {
            Self::Clipboard(material) => material.history.as_ref(),
            Self::Capture(material) => material.history.as_ref(),
            Self::Edited(_) | Self::File(_) => None,
        }
    }

    fn resource_alive(&self) -> bool {
        match self {
            Self::Clipboard(bytes) => bytes.strong_count() != 0,
            Self::Capture(material) => material.desktop.strong_count() != 0,
            Self::Edited(_) | Self::File(_) => true,
        }
    }

    pub fn source_label(&self) -> String {
        match self {
            Self::Edited(material) => material.source_label.clone(),
            Self::File(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Clipboard(_) => "クリップボード".into(),
            Self::Capture(_) => "範囲の取り込み".into(),
        }
    }

    pub fn is_image(&self) -> bool {
        fn image(source: &MaterializeSource) -> bool {
            match source {
                MaterializeSource::VideoFrame { .. } => false,
                MaterializeSource::File { image_page, .. } => *image_page,
                MaterializeSource::MergedSpread { left, right, .. } => image(left) && image(right),
                MaterializeSource::ZipEntry { .. } | MaterializeSource::PdfPage { .. } => true,
            }
        }
        match self {
            Self::Edited(material) => image(&material.source),
            // Actual format support is resolved by InspectDrop on this worker;
            // the board's admission query must never wait for the Susie pool.
            Self::File(path) => super::drop_input::accepts_file(path, false, true),
            Self::Clipboard(_) | Self::Capture(_) => true,
        }
    }
}

struct Epoch {
    generation: u64,
    cancel: Arc<AtomicBool>,
    retired: bool,
    resource: Option<RasterResource>,
}

struct RasterResource {
    id: RequestId,
    payload: RasterPayload,
    on_invalidated: Box<dyn FnOnce(RequestId) + Send>,
}

enum RasterPayload {
    ReadingClipboard,
    Bytes(Arc<RawClipboardData>),
    ReadingCapture,
    Desktop(Arc<Desktop>),
}

#[derive(Clone)]
pub(super) struct PreparationControl(Arc<Mutex<Epoch>>);

impl Default for PreparationControl {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Epoch {
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            retired: false,
            resource: None,
        })))
    }
}

#[derive(Clone)]
pub(super) struct PreparationToken {
    control: PreparationControl,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

impl PreparationControl {
    /// The reducer has already admitted this request. This owns its resources,
    /// not a second admission decision. Invalidation only queues its terminal event.
    pub fn begin_clipboard(
        &self,
        id: RequestId,
        on_invalidated: impl FnOnce(RequestId) + Send + 'static,
    ) -> bool {
        self.begin_resource(id, RasterPayload::ReadingClipboard, on_invalidated)
    }

    pub fn begin_capture(
        &self,
        id: RequestId,
        on_invalidated: impl FnOnce(RequestId) + Send + 'static,
    ) -> bool {
        self.begin_resource(id, RasterPayload::ReadingCapture, on_invalidated)
    }

    fn begin_resource(
        &self,
        id: RequestId,
        payload: RasterPayload,
        on_invalidated: impl FnOnce(RequestId) + Send + 'static,
    ) -> bool {
        let mut epoch = self.0.lock().unwrap();
        if epoch.retired {
            return false;
        }
        assert!(epoch.resource.is_none(), "raster request already owned");
        epoch.resource = Some(RasterResource {
            id,
            payload,
            on_invalidated: Box::new(on_invalidated),
        });
        true
    }

    pub fn store_clipboard(
        &self,
        id: RequestId,
        bytes: RawClipboardData,
    ) -> Option<PlacementMaterial> {
        let mut epoch = self.0.lock().unwrap();
        let resource = epoch.resource.as_mut()?;
        if resource.id != id || !matches!(&resource.payload, RasterPayload::ReadingClipboard) {
            return None;
        }
        let bytes = Arc::new(bytes);
        let material = PlacementMaterial::clipboard(&bytes);
        resource.payload = RasterPayload::Bytes(bytes);
        Some(material)
    }

    pub fn store_capture(&self, id: RequestId, desktop: Arc<Desktop>) -> bool {
        let mut epoch = self.0.lock().unwrap();
        let Some(resource) = epoch.resource.as_mut() else {
            return false;
        };
        if resource.id != id || !matches!(&resource.payload, RasterPayload::ReadingCapture) {
            return false;
        }
        resource.payload = RasterPayload::Desktop(desktop);
        true
    }

    /// A short-lived borrow for creating native selection surfaces. Native
    /// windows must not retain this CPU snapshot after the modal is dismissed.
    pub fn capture_desktop(&self, id: RequestId) -> Option<Arc<Desktop>> {
        let epoch = self.0.lock().unwrap();
        let resource = epoch.resource.as_ref()?;
        if resource.id != id {
            return None;
        }
        match &resource.payload {
            RasterPayload::Desktop(desktop) => Some(desktop.clone()),
            _ => None,
        }
    }

    pub fn capture_material(
        &self,
        id: RequestId,
        output: usize,
        rect: CaptureRect,
        history: Option<super::image_history::Request>,
    ) -> Option<PlacementMaterial> {
        let epoch = self.0.lock().unwrap();
        let resource = epoch.resource.as_ref()?;
        if resource.id != id {
            return None;
        }
        let RasterPayload::Desktop(desktop) = &resource.payload else {
            return None;
        };
        capture_crop_bounds(desktop, output, rect).ok()?;
        Some(PlacementMaterial::Capture(CaptureMaterial {
            desktop: Arc::downgrade(desktop),
            output,
            rect,
            history,
        }))
    }

    /// A terminal reducer event has already finished this request. Stale
    /// completions must not release a newer request's bytes or notify again.
    pub fn release_clipboard(&self, id: RequestId) {
        let resource = {
            let mut epoch = self.0.lock().unwrap();
            if epoch
                .resource
                .as_ref()
                .is_some_and(|resource| resource.id == id)
            {
                epoch.resource.take()
            } else {
                None
            }
        };
        drop(resource);
    }

    #[cfg(test)]
    pub(super) fn clipboard_bytes_for_test(&self) -> Option<(RequestId, Weak<RawClipboardData>)> {
        let epoch = self.0.lock().unwrap();
        let resource = epoch.resource.as_ref()?;
        match &resource.payload {
            RasterPayload::Bytes(bytes) => Some((resource.id, Arc::downgrade(bytes))),
            RasterPayload::ReadingClipboard
            | RasterPayload::ReadingCapture
            | RasterPayload::Desktop(_) => None,
        }
    }

    pub(super) fn token(&self) -> PreparationToken {
        let epoch = self.0.lock().unwrap();
        PreparationToken {
            control: self.clone(),
            generation: epoch.generation,
            cancel: epoch.cancel.clone(),
        }
    }

    pub fn cancel(&self, retire: bool) {
        let resource = {
            let mut epoch = self.0.lock().unwrap();
            epoch.cancel.store(true, Ordering::Release);
            epoch.generation = epoch
                .generation
                .checked_add(1)
                .expect("preparation generation exhausted");
            epoch.cancel = Arc::new(AtomicBool::new(retire || epoch.retired));
            epoch.retired |= retire;
            epoch.resource.take()
        };
        if let Some(RasterResource {
            id,
            payload,
            on_invalidated,
        }) = resource
        {
            // Release even while the FIFO is blocked on an older store ACK.
            // The callback may enqueue/re-enter control, so neither it nor byte
            // destruction belongs under the epoch lock.
            drop(payload);
            on_invalidated(id);
        }
    }
}

impl PreparationToken {
    /// A capture read also belongs to the one typed resource reservation. A
    /// logical cancel releases that reservation without freeing its OS permit.
    pub(super) fn capture_is_current(&self, id: RequestId) -> bool {
        let epoch = self.control.0.lock().unwrap();
        !epoch.retired
            && epoch.generation == self.generation
            && !self.cancel.load(Ordering::Acquire)
            && epoch
                .resource
                .as_ref()
                .is_some_and(|r| r.id == id && matches!(r.payload, RasterPayload::ReadingCapture))
    }
    pub fn ensure_current(&self) -> Result<(), String> {
        self.with_current(|| ())
            .ok_or_else(|| "付箋の取り込みを取り消しました".into())
    }

    /// Linearize store admission with retire/cancel. Never hold this during I/O.
    pub fn with_current<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        let epoch = self.control.0.lock().unwrap();
        if epoch.retired
            || epoch.generation != self.generation
            || self.cancel.load(Ordering::Acquire)
        {
            None
        } else {
            Some(f())
        }
    }
}

pub(super) struct PreparedPlacement {
    pub placement: AcceptedPlacement,
    pub token: PreparationToken,
    pub result: Result<Arc<image::RgbaImage>, String>,
    pub source_label: String,
    pub budget_bytes: u64,
    /// Dropping this on cancellation is also an acknowledgement.
    pub acknowledge: mpsc::Sender<()>,
}

struct PrepareJob {
    placement: AcceptedPlacement,
    material: PlacementMaterial,
    budget_bytes: u64,
    token: PreparationToken,
}

enum Job {
    Prepare(PrepareJob),
    InspectDrop {
        paths: Vec<PathBuf>,
        reply: Box<dyn FnOnce(Vec<PathBuf>, bool) + Send>,
        token: PreparationToken,
    },
}

#[cfg(test)]
pub(super) fn prepared_for_test(
    control: &PreparationControl,
    placement: AcceptedPlacement,
) -> (PreparedPlacement, mpsc::Receiver<()>) {
    let (acknowledge, receive) = mpsc::channel();
    (
        PreparedPlacement {
            placement,
            token: control.token(),
            result: Ok(Arc::new(image::RgbaImage::new(1, 1))),
            source_label: "test".into(),
            budget_bytes: 4,
            acknowledge,
        },
        receive,
    )
}

pub(super) struct PrepareWorker {
    sender: Option<mpsc::Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    control: PreparationControl,
}

pub(super) type Render = Box<
    dyn FnMut(&PlacementMaterial, &PreparationToken) -> Result<image::RgbaImage, String> + Send,
>;

type FileDecoder = Box<
    dyn FnMut(
            &Path,
            Option<&crate::raw::RawDecodeContext>,
            &PreparationToken,
        ) -> Result<image::RgbaImage, String>
        + Send,
>;

fn decode_file(
    path: &Path,
    raw: Option<&crate::raw::RawDecodeContext>,
    token: &PreparationToken,
) -> Result<image::RgbaImage, String> {
    token.ensure_current()?;
    let pixels = if crate::raw_format::is_raw_path(path) {
        raw.ok_or_else(|| "RAW の読み込みを準備できませんでした".to_owned())?
            .full(
                crate::raw::RawOwnedSource::Path(path.to_path_buf()),
                Some(token.cancel.clone()),
            )
            .map_err(|error| error.to_string())?
    } else {
        let source = crate::image_decode::Source::Path(path);
        crate::image_decode::decode(
            source,
            crate::avif_decoder::Workload::Display,
            true,
            Some(&token.cancel),
        )
        .map_err(|error| error.to_string())?
        .oriented(source)
    };
    token.ensure_current()?;
    Ok(pixels.into_rgba8())
}

fn recognizes_file(path: &Path, is_directory: bool) -> bool {
    // Reject containers/media/directories before asking the plugin pool.
    if !super::drop_input::accepts_file(path, is_directory, true) {
        return false;
    }
    let supports_image = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            crate::folder_tree::is_recognized_image_ext(&extension.to_ascii_lowercase())
        });
    super::drop_input::accepts_file(path, is_directory, supports_image)
}

/// Validate physical coordinates and the allocation before touching any pixels.
fn capture_crop_bounds(
    desktop: &Desktop,
    output: usize,
    rect: CaptureRect,
) -> Result<(usize, usize, usize, usize), String> {
    let invalid = || "取り込む範囲が不正です".to_owned();
    desktop.validate()?;
    rect.validate()?;
    let source = desktop.outputs.get(output).ok_or_else(invalid)?;
    let x = i64::from(rect.x) - i64::from(source.rect.x);
    let y = i64::from(rect.y) - i64::from(source.rect.y);
    if !source.rect.contains_rect(rect) {
        return Err(invalid());
    }
    let stride = source.rect.width as usize * 4;
    let bytes = checked_pixel_bytes(rect.width, rect.height)?;
    Ok((x as usize, y as usize, stride, bytes))
}

fn render_capture(
    material: &CaptureMaterial,
    token: &PreparationToken,
) -> Result<image::RgbaImage, String> {
    token.ensure_current()?;
    let desktop = material
        .desktop
        .upgrade()
        .ok_or_else(|| "付箋の取り込みを取り消しました".to_owned())?;
    let (x, y, stride, bytes) = capture_crop_bounds(&desktop, material.output, material.rect)?;
    let source = &desktop.outputs[material.output];
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(bytes)
        .map_err(|_| "取り込む画像のメモリを確保できませんでした".to_owned())?;
    rgba.resize(bytes, 0);
    let row_bytes = material.rect.width as usize * 4;
    for (row, target) in rgba.chunks_exact_mut(row_bytes).enumerate() {
        token.ensure_current()?;
        let start = (y + row) * stride + x * 4;
        for (bgra, rgba) in source.bgra[start..start + row_bytes]
            .chunks_exact(4)
            .zip(target.chunks_exact_mut(4))
        {
            rgba.copy_from_slice(&[bgra[2], bgra[1], bgra[0], bgra[3]]);
        }
    }
    token.ensure_current()?;
    image::RgbaImage::from_raw(material.rect.width, material.rect.height, rgba)
        .ok_or_else(|| "取り込む範囲が不正です".into())
}

/// All material variants share the worker's cancellation and ACK boundary.
fn material_renderer(raw: Option<crate::raw::RawDecodeContext>, mut file: FileDecoder) -> Render {
    let mut renderer = EditRenderer::new(raw.clone());
    Box::new(move |material, token| {
        token.ensure_current()?;
        if !material.is_image() {
            return Err("動画・音声は付箋にできません".into());
        }
        match material {
            PlacementMaterial::File(path) => {
                if !recognizes_file(path, false) {
                    return Err("このファイルは付箋にできません".into());
                }
                token.ensure_current()?;
                file(path, raw.as_ref(), token)
            }
            PlacementMaterial::Clipboard(bytes) => {
                let bytes = bytes
                    .upgrade()
                    .ok_or_else(|| "付箋の取り込みを取り消しました".to_owned())?;
                crate::clipboard_capture::data::decode_image_rgba(&bytes)
            }
            PlacementMaterial::Capture(material) => render_capture(material, token),
            PlacementMaterial::Edited(material) => {
                let pixels = renderer.render(
                    &material.source,
                    material.page_edits.as_ref(),
                    material.pdf_render_long_edge,
                    material.raw_brightness,
                    &token.cancel,
                    &|| token.ensure_current(),
                )?;
                let rgba = crate::capture::color_image_to_rgba(&pixels.image);
                image::RgbaImage::from_raw(
                    pixels.image.resolution()[0] as u32,
                    pixels.image.resolution()[1] as u32,
                    rgba,
                )
                .ok_or_else(|| "画像の寸法が不正です".into())
            }
        }
    })
}

impl PrepareWorker {
    pub(super) fn default_renderer(raw: Option<crate::raw::RawDecodeContext>) -> Render {
        material_renderer(raw, Box::new(decode_file))
    }
    pub fn start(
        control: PreparationControl,
        raw: Option<crate::raw::RawDecodeContext>,
        deliver: impl Fn(PreparedPlacement) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_reporting(control, raw, deliver, |_| {})
    }
    pub fn start_reporting(
        control: PreparationControl,
        raw: Option<crate::raw::RawDecodeContext>,
        deliver: impl Fn(PreparedPlacement) + Send + 'static,
        history_failed: impl Fn(String) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_history(
            control,
            Self::default_renderer(raw),
            deliver,
            Box::new(move |job| {
                if let Err(error) = super::image_history::save(job) {
                    crate::logger::log(format!("[RefBoard] Image history save failed: {error}"));
                    history_failed(error);
                }
            }),
        )
    }

    pub(super) fn start_with(
        control: PreparationControl,
        render: Render,
        deliver: impl Fn(PreparedPlacement) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_history(
            control,
            render,
            deliver,
            Box::new(|job| {
                if let Err(error) = super::image_history::save(job) {
                    crate::logger::log(format!("[RefBoard] Image history save failed: {error}"));
                }
            }),
        )
    }

    pub(super) fn start_with_history(
        control: PreparationControl,
        mut render: Render,
        deliver: impl Fn(PreparedPlacement) + Send + 'static,
        mut history: Box<dyn FnMut(super::image_history::Job) + Send>,
    ) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::channel::<Job>();
        let thread = thread::Builder::new()
            .name("ref-board-prepare".into())
            .spawn(move || {
                for job in receiver {
                    let job = match job {
                        Job::Prepare(job) => job,
                        Job::InspectDrop {
                            paths,
                            reply,
                            token,
                        } => {
                            if token.ensure_current().is_err() {
                                continue;
                            }
                            let mut files = Vec::new();
                            let mut skipped = false;
                            for path in paths {
                                if token.ensure_current().is_err() {
                                    break;
                                }
                                let accepted = std::fs::metadata(&path).is_ok_and(|metadata| {
                                    metadata.is_file() && recognizes_file(&path, metadata.is_dir())
                                });
                                if accepted {
                                    files.push(path);
                                } else {
                                    skipped = true;
                                }
                            }
                            // Linearize delivery with cancellation. This reply
                            // only queues an event and posts the board wakeup.
                            let _ = token.with_current(|| reply(files, skipped));
                            continue;
                        }
                    };
                    if job.token.ensure_current().is_err() || !job.material.resource_alive() {
                        continue;
                    }
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        render(&job.material, &job.token)
                    }))
                    .unwrap_or_else(|_| Err("付箋の画像の準備に失敗しました".into()))
                    .map(Arc::new);
                    // This short adoption is the history commit point. Only
                    // metadata and an Arc clone are captured under the token.
                    let adopted = job
                        .token
                        .with_current(|| {
                            job.material.resource_alive().then(|| {
                                job.material.history().zip(result.as_ref().ok()).map(
                                    |(request, pixels)| super::image_history::Job {
                                        request: request.clone(),
                                        pixels: pixels.clone(),
                                    },
                                )
                            })
                        })
                        .flatten();
                    let Some(history_job) = adopted else {
                        continue;
                    };
                    let (acknowledge, ack) = mpsc::channel();
                    deliver(PreparedPlacement {
                        placement: job.placement,
                        token: job.token,
                        result,
                        source_label: job.material.source_label(),
                        budget_bytes: job.budget_bytes,
                        acknowledge,
                    });
                    // No token lock, ACK clone or read permit crosses this I/O.
                    if let Some(job) = history_job {
                        history(job);
                    }
                    // Worker-side only. At most one result (including one RGBA) is
                    // outstanding, through board and store, until its reply arrives.
                    let _ = ack.recv();
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
            control,
        })
    }

    pub fn send(
        &self,
        placement: AcceptedPlacement,
        material: PlacementMaterial,
        budget_bytes: u64,
    ) -> bool {
        if let Some(sender) = &self.sender {
            return sender
                .send(Job::Prepare(PrepareJob {
                    placement,
                    material,
                    budget_bytes,
                    token: self.control.token(),
                }))
                .is_ok();
        }
        false
    }

    /// Resolve filesystem and image support facts on the preparation FIFO.
    /// Reply only queues/posts to the board: it runs under the cancellation
    /// control lock and must not re-enter preparation or perform blocking work.
    pub(super) fn inspect_drop(
        &self,
        paths: Vec<PathBuf>,
        reply: impl FnOnce(Vec<PathBuf>, bool) + Send + 'static,
    ) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(Job::InspectDrop {
                paths,
                reply: Box::new(reply),
                token: self.control.token(),
            });
        }
    }

    pub fn shutdown_and_join(&mut self) {
        self.control.cancel(true);
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[path = "placement_pixels_tests.rs"]
mod placement_pixels_tests;

#[cfg(test)]
#[path = "capture_resource_tests.rs"]
mod capture_resource_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn only_clipboard_material_creates_history_and_excluded_jobs_do_not_create_directories() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("history");
        let history = super::super::image_history::Request {
            destination: super::super::image_history::Destination::Explicit(root.clone()),
            kind: super::super::image_history::Kind::Paste,
            timestamp: mimageviewer_capture_file::CaptureTimestamp {
                month: "2026-12".into(),
                stamp: "20261201-000000-000".into(),
            },
        };
        let control = PreparationControl::default();
        let (send, receive) = mpsc::channel();
        let (saved, files) = mpsc::channel();
        let mut worker = PrepareWorker::start_with_history(
            control,
            Box::new(|_, _| Ok(image::RgbaImage::new(1, 1))),
            move |result| send.send(result).unwrap(),
            Box::new(move |job| saved.send(super::super::image_history::save(job)).unwrap()),
        )
        .unwrap();
        for (index, material) in [material(), PlacementMaterial::file("not-read.bmp".into())]
            .into_iter()
            .enumerate()
        {
            assert!(worker.send(
                placement(index as u64 + 1),
                material.with_history(Some(history.clone())),
                4
            ));
            drop(receive.recv_timeout(Duration::from_secs(10)).unwrap());
        }
        let bytes = clipboard_bytes();
        assert!(!root.exists());
        assert!(worker.send(
            placement(3),
            PlacementMaterial::clipboard(&bytes).with_history(Some(history)),
            4
        ));
        drop(receive.recv_timeout(Duration::from_secs(10)).unwrap());
        assert!(
            files
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap()
                .exists()
        );
        worker.shutdown_and_join();
        assert!(files.try_recv().is_err());
    }
    use super::super::board_state::*;
    use super::super::model::WorkspaceId;
    use super::*;
    use std::time::Duration;

    fn material() -> PlacementMaterial {
        PlacementMaterial::Edited(edited_material())
    }

    fn edited_material() -> EditedPlacementMaterial {
        EditedPlacementMaterial {
            source: MaterializeSource::File {
                path: "unused.png".into(),
                image_page: true,
            },
            page_edits: None,
            pdf_render_long_edge: 1024,
            raw_brightness: crate::settings::Settings::default().raw_brightness,
            source_label: "test".into(),
        }
    }
    fn placement(id: u64) -> AcceptedPlacement {
        AcceptedPlacement {
            workspace: WorkspaceId(1),
            request: PlaceRequest {
                origin: None,
                id: RequestId(id),
                source: PlaceSource::Main,
                position: PlacePosition::CursorMonitor(Monitor {
                    device: "test".into(),
                    work_rect: [0, 0, 1200, 900],
                    dpi: 96,
                }),
            },
        }
    }

    fn clipboard_bytes() -> Arc<RawClipboardData> {
        let mut dib = vec![0; 44];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[40..44].copy_from_slice(&[30, 20, 10, 128]);
        Arc::new(RawClipboardData {
            dib: Some(dib),
            ..Default::default()
        })
    }

    #[test]
    fn clipboard_resource_release_is_request_scoped_and_does_not_notify() {
        let control = PreparationControl::default();
        let (invalidated, events) = mpsc::channel();
        assert!(control.begin_clipboard(RequestId(1), move |id| {
            invalidated.send(id).unwrap();
        }));
        let material = control
            .store_clipboard(RequestId(1), RawClipboardData::default())
            .unwrap();
        let PlacementMaterial::Clipboard(bytes) = &material else {
            panic!("clipboard material expected");
        };
        assert_eq!(bytes.strong_count(), 1);
        let cloned_job_material = material.clone();
        assert_eq!(bytes.strong_count(), 1);
        control.release_clipboard(RequestId(2));
        assert!(material.resource_alive());
        assert!(
            control
                .store_clipboard(RequestId(1), RawClipboardData::default())
                .is_none()
        );
        control.release_clipboard(RequestId(1));
        assert!(bytes.upgrade().is_none());
        assert!(!cloned_job_material.resource_alive());
        control.cancel(false);
        assert!(events.try_recv().is_err());

        assert!(control.begin_clipboard(RequestId(2), |_| {}));
        assert!(
            control
                .store_clipboard(RequestId(1), RawClipboardData::default())
                .is_none()
        );
        let next = control
            .store_clipboard(RequestId(2), RawClipboardData::default())
            .unwrap();
        control.release_clipboard(RequestId(1));
        assert!(next.resource_alive());
        control.release_clipboard(RequestId(2));
        assert!(!next.resource_alive());
    }

    #[test]
    fn clipboard_invalidation_notifies_once_outside_lock_and_retire_blocks_begin() {
        let control = PreparationControl::default();
        let callback_control = control.clone();
        let (invalidated, events) = mpsc::channel();
        let second_invalidated = invalidated.clone();
        assert!(control.begin_clipboard(RequestId(1), move |id| {
            // A callback may acquire the control again: it never runs while
            // cancellation holds the epoch lock, even during clipboard read.
            assert!(callback_control.begin_clipboard(RequestId(2), move |id| {
                second_invalidated.send(id).unwrap();
            }));
            invalidated.send(id).unwrap();
        }));
        control.cancel(false);
        assert_eq!(events.try_recv().unwrap(), RequestId(1));
        control.release_clipboard(RequestId(1));
        control.cancel(true);
        assert_eq!(events.try_recv().unwrap(), RequestId(2));
        control.cancel(true);
        assert!(events.try_recv().is_err());
        assert!(!control.begin_clipboard(RequestId(3), |_| {
            panic!("retired control cannot adopt a resource");
        }));
        assert!(
            control
                .store_clipboard(RequestId(2), RawClipboardData::default())
                .is_none()
        );
    }

    #[test]
    fn queued_clipboard_bytes_are_released_before_blocked_store_ack() {
        let control = PreparationControl::default();
        let (prepared, results) = mpsc::channel();
        let (invalidated, events) = mpsc::channel();
        let mut worker = PrepareWorker::start_with(
            control.clone(),
            Box::new(|material, _| {
                assert!(!matches!(material, PlacementMaterial::Clipboard(_)));
                Ok(image::RgbaImage::new(1, 1))
            }),
            move |value| prepared.send(value).unwrap(),
        )
        .unwrap();
        worker.send(placement(1), material(), 4);
        let outstanding = results.recv_timeout(Duration::from_secs(10)).unwrap();
        for id in 2..6 {
            let invalidated = invalidated.clone();
            assert!(control.begin_clipboard(RequestId(id), move |id| {
                invalidated.send(id).unwrap();
            }));
            let material = control
                .store_clipboard(RequestId(id), RawClipboardData::default())
                .unwrap();
            let PlacementMaterial::Clipboard(bytes) = &material else {
                panic!("clipboard material expected");
            };
            let bytes = bytes.clone();
            assert_eq!(bytes.strong_count(), 1);
            worker.send(placement(id), material, 4);
            assert_eq!(bytes.strong_count(), 1);
            control.cancel(false);
            assert_eq!(events.try_recv().unwrap(), RequestId(id));
            assert!(bytes.upgrade().is_none());
        }
        assert!(results.try_recv().is_err());
        worker.send(placement(6), material(), 4);
        drop(outstanding);
        let current = results.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(current.placement.request.id, RequestId(6));
        drop(current);
        worker.shutdown_and_join();
        assert!(events.try_recv().is_err());
        assert!(results.try_recv().is_err());
    }

    #[test]
    fn released_clipboard_jobs_are_silent_before_and_after_render() {
        let control = PreparationControl::default();
        let render_control = control.clone();
        let (prepared, results) = mpsc::channel();
        let mut worker = PrepareWorker::start_with(
            control.clone(),
            Box::new(move |material, _| {
                if let PlacementMaterial::Clipboard(bytes) = material {
                    let active_decode = bytes.upgrade().unwrap();
                    // A running decoder may retain its one old Arc, but its
                    // result becomes silent once resource ownership ends.
                    render_control.release_clipboard(RequestId(3));
                    assert!(bytes.upgrade().is_some());
                    drop(active_decode);
                    assert!(bytes.upgrade().is_none());
                }
                Ok(image::RgbaImage::new(1, 1))
            }),
            move |value| prepared.send(value).unwrap(),
        )
        .unwrap();
        worker.send(placement(1), material(), 4);
        let outstanding = results.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(control.begin_clipboard(RequestId(2), |_| {
            panic!("explicit release is already terminal");
        }));
        let queued = control
            .store_clipboard(RequestId(2), RawClipboardData::default())
            .unwrap();
        worker.send(placement(2), queued, 4);
        control.release_clipboard(RequestId(2));
        assert!(control.begin_clipboard(RequestId(3), |_| {
            panic!("explicit release is already terminal");
        }));
        let active = control
            .store_clipboard(RequestId(3), RawClipboardData::default())
            .unwrap();
        worker.send(placement(3), active, 4);
        worker.send(placement(4), material(), 4);
        drop(outstanding);
        let current = results.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(current.placement.request.id, RequestId(4));
        drop(current);
        worker.shutdown_and_join();
        assert!(results.try_recv().is_err());
    }

    #[test]
    fn file_and_clipboard_dispatch_share_fifo_and_error_ack() {
        let (tx, rx) = mpsc::channel();
        let (started, starts) = mpsc::channel();
        let render = material_renderer(
            None,
            Box::new(move |path, raw, token| {
                assert!(raw.is_none());
                token.ensure_current()?;
                started.send(path.to_path_buf()).unwrap();
                if path == Path::new("bad.png") {
                    Err("decode failed".into())
                } else {
                    Ok(image::RgbaImage::from_pixel(
                        2,
                        1,
                        image::Rgba([1, 2, 3, 64]),
                    ))
                }
            }),
        );
        let mut worker =
            PrepareWorker::start_with(PreparationControl::default(), render, move |result| {
                tx.send(result).unwrap()
            })
            .unwrap();
        let clipboard_bytes = clipboard_bytes();
        worker.send(placement(1), PlacementMaterial::file("first.PNG".into()), 4);
        worker.send(
            placement(2),
            PlacementMaterial::clipboard(&clipboard_bytes),
            4,
        );
        worker.send(placement(3), PlacementMaterial::file("bad.png".into()), 4);
        worker.send(placement(4), PlacementMaterial::file("last.png".into()), 4);

        let first = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            starts.recv_timeout(Duration::from_secs(10)).unwrap(),
            Path::new("first.PNG")
        );
        assert_eq!(first.placement.request.id, RequestId(1));
        assert_eq!(first.source_label, "first.PNG");
        assert_eq!(
            first.result.as_ref().unwrap().get_pixel(0, 0).0,
            [1, 2, 3, 64]
        );
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(first);

        let clipboard = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(clipboard.placement.request.id, RequestId(2));
        assert_eq!(clipboard.source_label, "クリップボード");
        assert_eq!(
            clipboard.result.as_ref().unwrap().get_pixel(0, 0).0,
            [10, 20, 30, 128]
        );
        assert!(matches!(starts.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(clipboard);

        let failed = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            starts.recv_timeout(Duration::from_secs(10)).unwrap(),
            Path::new("bad.png")
        );
        assert_eq!(failed.placement.request.id, RequestId(3));
        assert_eq!(failed.result.as_ref().unwrap_err(), "decode failed");
        assert!(matches!(starts.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(failed);

        let last = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(last.placement.request.id, RequestId(4));
        assert!(last.result.is_ok());
        drop(last);
        worker.shutdown_and_join();
    }

    #[test]
    fn cancelled_file_decode_discards_old_file_and_clipboard_before_new_generation() {
        let control = PreparationControl::default();
        let (tx, rx) = mpsc::channel();
        let (started, starts) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let render = material_renderer(
            None,
            Box::new(move |path, _, token| {
                started.send(path.to_path_buf()).unwrap();
                if path == Path::new("running.png") {
                    wait.recv_timeout(Duration::from_secs(10)).unwrap();
                    assert!(token.cancel.load(Ordering::Acquire));
                }
                // Even a decoder that finishes successfully after cancellation must
                // not publish a stale raster.
                Ok(image::RgbaImage::new(1, 1))
            }),
        );
        let mut worker = PrepareWorker::start_with(control.clone(), render, move |result| {
            tx.send(result).unwrap();
        })
        .unwrap();
        worker.send(
            placement(1),
            PlacementMaterial::file("running.png".into()),
            4,
        );
        starts.recv_timeout(Duration::from_secs(10)).unwrap();
        let old_clipboard = clipboard_bytes();
        let current_clipboard = clipboard_bytes();
        worker.send(
            placement(2),
            PlacementMaterial::clipboard(&old_clipboard),
            4,
        );
        worker.send(
            placement(3),
            PlacementMaterial::file("queued.png".into()),
            4,
        );
        control.cancel(false);
        worker.send(
            placement(4),
            PlacementMaterial::clipboard(&current_clipboard),
            4,
        );
        worker.send(
            placement(5),
            PlacementMaterial::file("current.png".into()),
            4,
        );
        release.send(()).unwrap();
        let clipboard = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(clipboard.placement.request.id, RequestId(4));
        assert!(matches!(starts.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(clipboard);
        let current = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(current.placement.request.id, RequestId(5));
        assert_eq!(
            starts.recv_timeout(Duration::from_secs(10)).unwrap(),
            Path::new("current.png")
        );
        drop(current);
        worker.shutdown_and_join();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn file_material_accepts_recognized_images_and_raw_but_not_media_or_archives() {
        for path in ["image.PNG", "photo.cr2", "picture.avif"] {
            assert!(PlacementMaterial::file(path.into()).is_image(), "{path}");
        }
        for path in ["movie.mp4", "sound.mp3", "pages.zip", "pages.pdf"] {
            assert!(!PlacementMaterial::file(path.into()).is_image(), "{path}");
        }
    }

    #[test]
    fn drop_inspection_waits_for_ack_and_reports_skipped_paths_once_per_batch() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("file.png");
        let second = temp.path().join("second.JPG");
        let directory = temp.path().join("directory.png");
        let archive = temp.path().join("pages.zip");
        std::fs::write(&file, b"not decoded during inspection").unwrap();
        std::fs::write(&second, b"not decoded during inspection").unwrap();
        std::fs::write(&archive, b"not an accepted image").unwrap();
        std::fs::create_dir(&directory).unwrap();
        let (prepared, result) = mpsc::channel();
        let (inspected, inspection) = mpsc::channel();
        let mut worker = PrepareWorker::start_with(
            PreparationControl::default(),
            Box::new(|_, _| Ok(image::RgbaImage::new(1, 1))),
            move |value| prepared.send(value).unwrap(),
        )
        .unwrap();
        worker.send(placement(1), material(), 4);
        let outstanding = result.recv_timeout(Duration::from_secs(10)).unwrap();
        worker.inspect_drop(
            vec![
                file.clone(),
                directory,
                archive,
                temp.path().join("missing.png"),
                second.clone(),
            ],
            move |files, skipped| inspected.send((files, skipped)).unwrap(),
        );
        assert!(matches!(
            inspection.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        drop(outstanding);
        let (files, skipped) = inspection.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(files, vec![file, second]);
        assert!(skipped);
        worker.shutdown_and_join();
        assert!(inspection.try_recv().is_err());
    }

    #[test]
    fn cancelled_drop_inspection_is_suppressed_before_current_batch_proceeds() {
        let control = PreparationControl::default();
        let (prepared, result) = mpsc::channel();
        let (old, old_result) = mpsc::channel();
        let (current, current_result) = mpsc::channel();
        let mut worker = PrepareWorker::start_with(
            control.clone(),
            Box::new(|_, _| Ok(image::RgbaImage::new(1, 1))),
            move |value| prepared.send(value).unwrap(),
        )
        .unwrap();
        worker.send(placement(1), material(), 4);
        let outstanding = result.recv_timeout(Duration::from_secs(10)).unwrap();
        worker.inspect_drop(Vec::new(), move |files, skipped| {
            old.send((files, skipped)).unwrap();
        });
        control.cancel(false);
        worker.inspect_drop(Vec::new(), move |files, skipped| {
            current.send((files, skipped)).unwrap();
        });
        drop(outstanding);
        let (files, skipped) = current_result
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        assert!(files.is_empty());
        assert!(!skipped);
        assert!(old_result.try_recv().is_err());
        worker.shutdown_and_join();
    }

    #[test]
    fn fifo_waits_for_store_ack_before_rendering_next_result() {
        let control = PreparationControl::default();
        let (tx, rx) = mpsc::channel();
        let (started, starts) = mpsc::channel();
        let mut worker = PrepareWorker::start_with(
            control,
            Box::new(move |_, token| {
                token.ensure_current()?;
                started.send(()).unwrap();
                Ok(image::RgbaImage::new(1, 1))
            }),
            move |result| tx.send(result).unwrap(),
        )
        .unwrap();
        worker.send(placement(1), material(), 4);
        worker.send(placement(2), material(), 4);
        let first = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        starts.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(first.placement.request.id, RequestId(1));
        assert!(matches!(starts.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(first);
        let second = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(second.placement.request.id, RequestId(2));
        drop(second);
        worker.shutdown_and_join();
    }

    #[test]
    fn cancel_stops_running_and_queued_jobs_and_new_generation_can_proceed() {
        let control = PreparationControl::default();
        let (tx, rx) = mpsc::channel();
        let (started, starts) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let mut count = 0;
        let mut worker = PrepareWorker::start_with(
            control.clone(),
            Box::new(move |_, token| {
                count += 1;
                if count == 1 {
                    started.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(10)).unwrap();
                }
                token.ensure_current()?;
                Ok(image::RgbaImage::new(1, 1))
            }),
            move |result| tx.send(result).unwrap(),
        )
        .unwrap();
        worker.send(placement(1), material(), 4);
        worker.send(placement(2), material(), 4);
        starts.recv_timeout(Duration::from_secs(10)).unwrap();
        control.cancel(false);
        worker.send(placement(3), material(), 4);
        release.send(()).unwrap();
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(result.placement.request.id, RequestId(3));
        drop(result);
        worker.shutdown_and_join();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn retire_invalidates_a_rendered_result_before_store_admission() {
        let control = PreparationControl::default();
        let token = control.token();
        assert!(token.ensure_current().is_ok());
        control.cancel(true);
        assert!(
            token
                .with_current(|| panic!("must not submit a retired raster"))
                .is_none()
        );
        assert!(control.token().ensure_current().is_err());
    }

    #[test]
    fn shutdown_discards_rendered_but_not_store_accepted_result() {
        use super::super::{
            store::{DB_NAME, Store},
            store_worker::StoreWorker,
        };
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let ws = {
            let mut store = Store::open_at(&path).unwrap();
            store.create_workspace("board").unwrap().id
        };
        let mut store_worker = StoreWorker::start_at(path.clone()).unwrap();
        let (service, _receiver) = super::super::service::test_channel(store_worker.client());
        let (tx, rx) = mpsc::channel();
        let mut worker = PrepareWorker::start_with(
            service.0.preparation.clone(),
            Box::new(|_, _| Ok(image::RgbaImage::new(1, 1))),
            move |result| tx.send(result).unwrap(),
        )
        .unwrap();
        let mut request = placement(1);
        request.workspace = ws;
        worker.send(request, material(), 4);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        service.retire();
        super::super::board_thread::prepared(&service, result);
        worker.shutdown_and_join();
        store_worker.shutdown_and_join();
        assert!(
            Store::open_at(&path)
                .unwrap()
                .load_items(ws)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn initial_placement_scale_uses_stored_dimensions_and_accepted_add_survives_shutdown() {
        use super::super::{
            store::{DB_NAME, Store},
            store_worker::StoreWorker,
        };
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let ws = {
            let mut store = Store::open_at(&path).unwrap();
            store.create_workspace("board").unwrap().id
        };
        let mut store_worker = StoreWorker::start_at(path.clone()).unwrap();
        let (service, _receiver) = super::super::service::test_channel(store_worker.client());
        let (tx, rx) = mpsc::channel();
        let mut worker = PrepareWorker::start_with(
            service.0.preparation.clone(),
            Box::new(|_, _| Ok(image::RgbaImage::new(16384, 2))),
            move |result| tx.send(result).unwrap(),
        )
        .unwrap();
        let mut request = placement(1);
        request.workspace = ws;
        worker.send(request, material(), 8192 * 4);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        super::super::board_thread::prepared(&service, result);
        service.retire();
        worker.shutdown_and_join();
        store_worker.shutdown_and_join();
        let store = Store::open_at(&path).unwrap();
        let items = store.load_items(ws).unwrap();
        assert_eq!(items.len(), 1);
        let saved = store.load_image(items[0].image_hash).unwrap().unwrap();
        assert_eq!((saved.meta.width, saved.meta.height), (8192, 1));
        assert!((f64::from(saved.meta.width) * items[0].placement.scale - 400.0).abs() < 1e-8);
    }

    #[test]
    fn video_audio_and_spreads_containing_them_are_refused() {
        let mut input = edited_material();
        input.source = MaterializeSource::VideoFrame {
            path: "movie.mp4".into(),
            target_millis: 0,
            user_rotation: crate::rotation_db::Rotation::None,
        };
        assert!(!PlacementMaterial::Edited(input.clone()).is_image());
        input.source = MaterializeSource::MergedSpread {
            label: "spread".into(),
            left: Box::new(edited_material().source),
            right: Box::new(input.source),
        };
        assert!(!PlacementMaterial::Edited(input.clone()).is_image());
        input.source = MaterializeSource::File {
            path: "sound.mp3".into(),
            image_page: false,
        };
        assert!(!PlacementMaterial::Edited(input).is_image());
    }
}
