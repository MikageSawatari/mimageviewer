//! CPU-only capture resources and rendering; no native windows or real folders.
use super::*;
use crate::ref_board::{
    board_state::{Monitor, PlacePosition, PlaceRequest, PlaceSource},
    capture_pixels::Output,
    image_history,
    model::WorkspaceId,
};
use std::time::Duration;

fn desktop() -> Arc<Desktop> {
    Arc::new(Desktop {
        outputs: vec![Output {
            rect: CaptureRect {
                x: -3,
                y: -2,
                width: 3,
                height: 2,
            },
            bgra: (0u8..6)
                .flat_map(|n| [10 + n, 20 + n, 30 + n, 255])
                .collect(),
        }],
    })
}

fn selection() -> CaptureRect {
    CaptureRect {
        x: -2,
        y: -1,
        width: 2,
        height: 1,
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
                device: "capture-resource-test".into(),
                work_rect: [0, 0, 1200, 900],
                dpi: 96,
            }),
        },
    }
}

#[test]
fn capture_resource_is_one_typed_owner_and_release_is_request_scoped() {
    let control = PreparationControl::default();
    assert!(control.begin_capture(RequestId(1), |_| panic!("release must not invalidate")));
    assert!(
        control
            .store_clipboard(RequestId(1), RawClipboardData::default())
            .is_none()
    );
    let pixels = desktop();
    let weak = Arc::downgrade(&pixels);
    assert!(!control.store_capture(RequestId(2), pixels.clone()));
    assert!(control.store_capture(RequestId(1), pixels));
    assert!(control.capture_desktop(RequestId(2)).is_none());
    assert_eq!(
        Arc::strong_count(&control.capture_desktop(RequestId(1)).unwrap()),
        2
    );
    assert!(!control.store_capture(RequestId(1), desktop()));
    let material = control
        .capture_material(RequestId(1), 0, selection(), None)
        .unwrap();
    let queued = material.clone();
    assert_eq!(
        weak.strong_count(),
        1,
        "queued captures retain only Weak pixels"
    );
    control.release_clipboard(RequestId(2));
    assert!(material.resource_alive());
    control.release_clipboard(RequestId(1));
    assert!(weak.upgrade().is_none());
    assert!(!queued.resource_alive());

    assert!(control.begin_clipboard(RequestId(2), |_| {}));
    assert!(!control.store_capture(RequestId(2), desktop()));
    assert!(
        control
            .capture_material(RequestId(2), 0, selection(), None)
            .is_none()
    );
    let clipboard = control
        .store_clipboard(RequestId(2), RawClipboardData::default())
        .unwrap();
    control.release_clipboard(RequestId(1));
    assert!(clipboard.resource_alive());
    control.release_clipboard(RequestId(2));
    assert!(!clipboard.resource_alive());
}

#[test]
fn capture_cancel_releases_pixels_before_callback_and_callback_runs_outside_lock() {
    let control = PreparationControl::default();
    let callback_control = control.clone();
    let pixels = desktop();
    let weak = Arc::downgrade(&pixels);
    let callback_pixels = weak.clone();
    let (sent, received) = mpsc::channel();
    assert!(control.begin_capture(RequestId(1), move |id| {
        assert!(callback_pixels.upgrade().is_none());
        assert!(callback_control.begin_clipboard(RequestId(2), |_| {}));
        sent.send(id).unwrap();
    }));
    assert!(control.store_capture(RequestId(1), pixels));
    control.cancel(false);
    assert_eq!(received.try_recv().unwrap(), RequestId(1));
    assert!(weak.upgrade().is_none());
    control.release_clipboard(RequestId(1));
    control.cancel(true);
    assert!(!control.begin_capture(RequestId(3), |_| {}));
}

#[test]
fn capture_crops_physical_negative_coordinates_directly_to_rgba() {
    let control = PreparationControl::default();
    assert!(control.begin_capture(RequestId(1), |_| {}));
    assert!(control.store_capture(RequestId(1), desktop()));
    let material = control
        .capture_material(RequestId(1), 0, selection(), None)
        .unwrap();
    let PlacementMaterial::Capture(capture) = &material else {
        panic!("capture expected");
    };
    let rgba = render_capture(capture, &control.token()).unwrap();
    assert_eq!(rgba.dimensions(), (2, 1));
    assert_eq!(rgba.into_raw(), [34, 24, 14, 255, 35, 25, 15, 255]);
    assert!(material.is_image());
    assert!(
        control
            .capture_material(RequestId(1), 1, selection(), None)
            .is_none()
    );
    assert!(
        control
            .capture_material(
                RequestId(1),
                0,
                CaptureRect {
                    x: -4,
                    ..selection()
                },
                None
            )
            .is_none()
    );
    assert!(
        control
            .capture_material(
                RequestId(1),
                0,
                CaptureRect {
                    width: 0,
                    ..selection()
                },
                None
            )
            .is_none()
    );
}

#[test]
fn queued_capture_releases_pixels_while_an_older_store_ack_is_blocked() {
    let control = PreparationControl::default();
    let (sent, received) = mpsc::channel();
    let mut worker = PrepareWorker::start_with(
        control.clone(),
        Box::new(|material, _| {
            assert!(!matches!(material, PlacementMaterial::Capture(_)));
            Ok(image::RgbaImage::new(1, 1))
        }),
        move |result| sent.send(result).unwrap(),
    )
    .unwrap();
    assert!(worker.send(
        placement(1),
        PlacementMaterial::file("unused.bmp".into()),
        4
    ));
    let blocked = received.recv_timeout(Duration::from_secs(10)).unwrap();
    let pixels = desktop();
    let weak = Arc::downgrade(&pixels);
    assert!(control.begin_capture(RequestId(2), |_| {}));
    assert!(control.store_capture(RequestId(2), pixels));
    let material = control
        .capture_material(RequestId(2), 0, selection(), None)
        .unwrap();
    assert!(worker.send(placement(2), material, 8));
    control.cancel(false);
    assert!(weak.upgrade().is_none());
    assert!(worker.send(
        placement(3),
        PlacementMaterial::file("unused.bmp".into()),
        4
    ));
    drop(blocked);
    let current = received.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(current.placement.request.id, RequestId(3));
    drop(current);
    worker.shutdown_and_join();
    assert!(received.try_recv().is_err());
}

#[test]
fn confirmed_capture_history_shares_only_the_selected_rgba() {
    let control = PreparationControl::default();
    assert!(control.begin_capture(RequestId(1), |_| {}));
    assert!(control.store_capture(RequestId(1), desktop()));
    let request = image_history::Request {
        // This fake saver never resolves or writes any directory.
        destination: image_history::Destination::Default,
        kind: image_history::Kind::Capture,
        timestamp: mimageviewer_capture_file::CaptureTimestamp {
            month: "2026-12".into(),
            stamp: "20261206-000000-000".into(),
        },
    };
    let material = control
        .capture_material(RequestId(1), 0, selection(), Some(request))
        .unwrap();
    let (sent, received) = mpsc::channel();
    let (saved, history) = mpsc::channel();
    let mut worker = PrepareWorker::start_with_history(
        control.clone(),
        Box::new(|material, token| {
            let PlacementMaterial::Capture(capture) = material else {
                panic!("capture expected");
            };
            render_capture(capture, token)
        }),
        move |result| sent.send(result).unwrap(),
        Box::new(move |job| saved.send(job).unwrap()),
    )
    .unwrap();
    assert!(worker.send(placement(1), material, 8));
    let prepared = received.recv_timeout(Duration::from_secs(10)).unwrap();
    let history_job = history.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(history_job.request.kind, image_history::Kind::Capture);
    assert_eq!(history_job.pixels.dimensions(), (2, 1));
    assert!(Arc::ptr_eq(
        prepared.result.as_ref().unwrap(),
        &history_job.pixels
    ));
    drop(prepared);
    worker.shutdown_and_join();
    assert!(history.try_recv().is_err());
}
