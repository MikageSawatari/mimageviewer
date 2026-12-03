//! One lazy FIFO renderer. A store acknowledgement bounds raster handoff to one.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};

use super::board_state::AcceptedPlacement;
use crate::materializer::{EditRenderer, MaterializePageEdits, MaterializeSource};

/// Captured by App without database reads. MergedSpread carries both pages and
/// uses the same renderer/compositor as edited export (including transparency).
#[derive(Clone)]
pub(crate) struct PlacementMaterial {
    pub source: MaterializeSource,
    pub page_edits: Option<MaterializePageEdits>,
    pub pdf_render_long_edge: u32,
    pub raw_brightness: crate::raw::RawBrightness,
    pub source_label: String,
}

impl PlacementMaterial {
    pub fn is_image(&self) -> bool {
        fn image(source: &MaterializeSource) -> bool {
            match source {
                MaterializeSource::VideoFrame { .. } => false,
                MaterializeSource::File { image_page, .. } => *image_page,
                MaterializeSource::MergedSpread { left, right, .. } => image(left) && image(right),
                MaterializeSource::ZipEntry { .. } | MaterializeSource::PdfPage { .. } => true,
            }
        }
        image(&self.source)
    }
}

struct Epoch {
    generation: u64,
    cancel: Arc<AtomicBool>,
    retired: bool,
}

#[derive(Clone)]
pub(super) struct PreparationControl(Arc<Mutex<Epoch>>);

impl Default for PreparationControl {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Epoch {
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            retired: false,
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
    fn token(&self) -> PreparationToken {
        let epoch = self.0.lock().unwrap();
        PreparationToken {
            control: self.clone(),
            generation: epoch.generation,
            cancel: epoch.cancel.clone(),
        }
    }

    pub fn cancel(&self, retire: bool) {
        let mut epoch = self.0.lock().unwrap();
        epoch.cancel.store(true, Ordering::Release);
        epoch.generation = epoch
            .generation
            .checked_add(1)
            .expect("preparation generation exhausted");
        epoch.cancel = Arc::new(AtomicBool::new(retire || epoch.retired));
        epoch.retired |= retire;
    }
}

impl PreparationToken {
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
    pub result: Result<image::RgbaImage, String>,
    pub source_label: String,
    pub budget_bytes: u64,
    /// Dropping this on cancellation is also an acknowledgement.
    pub acknowledge: mpsc::Sender<()>,
}

struct Job {
    placement: AcceptedPlacement,
    material: PlacementMaterial,
    budget_bytes: u64,
    token: PreparationToken,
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
            result: Ok(image::RgbaImage::new(1, 1)),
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

type Render = Box<
    dyn FnMut(&PlacementMaterial, &PreparationToken) -> Result<image::RgbaImage, String> + Send,
>;

impl PrepareWorker {
    pub fn start(
        control: PreparationControl,
        raw: Option<crate::raw::RawDecodeContext>,
        deliver: impl Fn(PreparedPlacement) + Send + 'static,
    ) -> std::io::Result<Self> {
        let mut renderer = EditRenderer::new(raw);
        Self::start_with(
            control,
            Box::new(move |material, token| {
                if !material.is_image() {
                    return Err("動画・音声は付箋にできません".into());
                }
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
                    pixels.image.size[0] as u32,
                    pixels.image.size[1] as u32,
                    rgba,
                )
                .ok_or_else(|| "画像の寸法が不正です".into())
            }),
            deliver,
        )
    }

    pub(super) fn start_with(
        control: PreparationControl,
        mut render: Render,
        deliver: impl Fn(PreparedPlacement) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::channel::<Job>();
        let thread = thread::Builder::new()
            .name("ref-board-prepare".into())
            .spawn(move || {
                for job in receiver {
                    if job.token.ensure_current().is_err() {
                        continue;
                    }
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        render(&job.material, &job.token)
                    }))
                    .unwrap_or_else(|_| Err("付箋の画像の準備に失敗しました".into()));
                    if job.token.ensure_current().is_err() {
                        continue;
                    }
                    let (acknowledge, ack) = mpsc::channel();
                    deliver(PreparedPlacement {
                        placement: job.placement,
                        token: job.token,
                        result,
                        source_label: job.material.source_label,
                        budget_bytes: job.budget_bytes,
                        acknowledge,
                    });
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
    ) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(Job {
                placement,
                material,
                budget_bytes,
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
mod tests {
    use super::super::board_state::*;
    use super::super::model::WorkspaceId;
    use super::*;
    use std::time::Duration;

    fn material() -> PlacementMaterial {
        PlacementMaterial {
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
        let mut input = material();
        input.source = MaterializeSource::VideoFrame {
            path: "movie.mp4".into(),
            target_millis: 0,
        };
        assert!(!input.is_image());
        input.source = MaterializeSource::MergedSpread {
            label: "spread".into(),
            left: Box::new(material().source),
            right: Box::new(input.source),
        };
        assert!(!input.is_image());
        input.source = MaterializeSource::File {
            path: "sound.mp3".into(),
            image_page: false,
        };
        assert!(!input.is_image());
    }
}
