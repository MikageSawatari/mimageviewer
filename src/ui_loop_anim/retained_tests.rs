use super::*;
use crate::loop_anim::{
    autosave::LoopAnimAutosave,
    draft_writer::LoopAnimDraftProcessOwner,
    history::History,
    presets::{PresetKind, apply_preset},
    store,
};

fn configured(mut doc: LoopAnimDoc) -> LoopAnimDoc {
    let mut raster = local_adjust_core::RasterVectorMask::empty(8, 8);
    // Exact storage-grid values let this persistence test compare the entire
    // document without conflating retention with the existing mask quantizer.
    raster.alpha_mut()[9] = 192. / 255.;
    raster.alpha_mut()[10] = 64. / 255.;
    doc.freeze = Some(
        AnimMask {
            source: local_adjust_core::LocalMask::RasterVector(raster),
            inverted: true,
            expand_px: 2.,
            feather_px: 3.,
            ..Default::default()
        }
        .into(),
    );
    doc.camera = Some(
        CameraMotion {
            start: NormalizedRect {
                min: [0.05, 0.05],
                max: [0.95, 0.95],
            },
            middle: NormalizedRect {
                min: [0.1, 0.1],
                max: [0.9, 0.9],
            },
        }
        .into(),
    );
    // Distinct non-default crops within CAMERA_ZOOM (1..=1.3). Validate the
    // shared fixture before handing it to an asynchronous persistence path.
    doc.validate()
        .expect("retained fixture must be persistable");
    doc
}

#[test]
fn retained_draft_writer_reports_out_of_range_camera_for_both_enabled_states() {
    for enabled in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let mut doc = configured(store::test_doc(&tmp.path().join("source.png")));
        let camera = doc.camera.as_mut().unwrap();
        camera.enabled = enabled;
        camera.kept_mut().middle = NormalizedRect {
            min: [0.2, 0.2],
            max: [0.8, 0.8],
        };
        assert!(doc.validate().is_err(), "1/0.6 exceeds the zoom limit");
        let key = opening::source_key(&doc.source);
        let source = doc.source.clone();
        let mut owner = LoopAnimDraftProcessOwner::start(tmp.path().to_owned()).unwrap();
        let writer = owner.client();
        writer
            .save(
                key.clone(),
                Arc::new(doc),
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
            )
            .unwrap();
        owner.shutdown_and_join();
        assert_eq!(
            writer.errors(),
            vec![crate::loop_anim::draft_writer::SAVE_FAILURE.to_string()]
        );
        assert!(
            store::read_draft(tmp.path(), &key, source)
                .unwrap()
                .is_none()
        );
    }
}

fn toggle(doc: &mut LoopAnimDoc, camera: bool, enabled: bool) -> bool {
    if camera {
        set_camera_enabled(doc, enabled, AspectRatio::Square)
    } else {
        set_freeze_enabled(doc, enabled)
    }
}

#[test]
fn retained_disabled_freeze_remains_an_editable_mask_target() {
    let tmp = tempfile::tempdir().unwrap();
    let mut doc = configured(store::test_doc(&tmp.path().join("source.png")));
    assert!(set_freeze_enabled(&mut doc, false));
    let mut state = super::tests::state();
    state.select_layer(None);
    state.mask.active = true;
    let slot = state.selected_layer.map_or(SlotId::Freeze, SlotId::Layer);
    let before = mask::mask_ref(&doc, slot).unwrap().clone();
    mask::mask_mut(&mut doc, slot).unwrap().feather_px = 4.;
    assert!(!doc.freeze.as_ref().unwrap().enabled);
    assert_eq!(mask::mask_ref(&doc, slot).unwrap().feather_px, 4.);
    assert_ne!(mask::mask_ref(&doc, slot).unwrap(), &before);
    assert!(set_freeze_enabled(&mut doc, true));
    assert_eq!(mask::mask_ref(&doc, slot).unwrap().feather_px, 4.);
}

#[test]
fn retained_first_enable_uses_empty_freeze_and_current_aspect_camera() {
    let tmp = tempfile::tempdir().unwrap();
    let mut doc = store::test_doc(&tmp.path().join("source.png"));
    doc.work_size = [8, 4];
    assert!(doc.freeze.is_none());
    assert!(doc.camera.is_none());
    assert!(!set_freeze_enabled(&mut doc, false));
    assert!(!set_camera_enabled(&mut doc, false, AspectRatio::Square));
    assert!(set_freeze_enabled(&mut doc, true));
    let freeze = doc.freeze.as_ref().unwrap();
    assert!(freeze.enabled);
    let local_adjust_core::LocalMask::RasterVector(mask) = &freeze.kept().source else {
        panic!("first enable uses the existing empty manual mask default");
    };
    assert_eq!((mask.width, mask.height), (8, 4));
    assert!(mask.alpha.iter().all(|&alpha| alpha == 0.));
    assert!(set_camera_enabled(&mut doc, true, AspectRatio::Square));
    let crop = AspectRatio::Square.crop(doc.work_size);
    assert_ne!(crop, NormalizedRect::FULL);
    assert_eq!(
        doc.camera.as_ref().unwrap().kept(),
        &CameraMotion {
            start: crop,
            middle: crop
        }
    );
    assert!(doc.camera.as_ref().unwrap().enabled);
}

#[test]
fn retained_fixed_settings_toggle_preserves_values_and_each_toggle_is_one_undo() {
    for camera in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let original = Arc::new(configured(store::test_doc(&tmp.path().join("source.png"))));
        let mut current = original.clone();
        let mut history = History::default();
        assert!(toggle(Arc::make_mut(&mut current), camera, false));
        history.record(original.clone(), &current);
        let disabled = current.clone();
        assert!(!toggle(Arc::make_mut(&mut current), camera, false));
        assert!(history.undo(&mut current));
        assert_eq!(current, original);
        assert!(!history.undo(&mut current));
        assert!(history.redo(&mut current));
        assert_eq!(current, disabled);
        assert!(!history.redo(&mut current));
        assert!(toggle(Arc::make_mut(&mut current), camera, true));
        history.record(disabled.clone(), &current);
        assert_eq!(current, original);
        assert!(history.undo(&mut current));
        assert_eq!(current, disabled);
        assert!(history.redo(&mut current));
        assert_eq!(current, original);
    }
}

fn autosaved_disabled_setting_reopens(camera: bool) {
    let mut app = super::tests::app();
    let original = configured(super::c2_tests::prepare_file(&mut app));
    let mut disabled = original.clone();
    assert!(toggle(&mut disabled, camera, false));
    let data = crate::data_dir::get();
    let key = opening::source_key(&disabled.source);
    let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
    let now = Instant::now();
    let mut autosave = LoopAnimAutosave::new(key.clone(), 0);
    autosave.observe(1, now);
    autosave
        .flush(
            &owner.client(),
            Arc::new(disabled.clone()),
            1,
            now + std::time::Duration::from_millis(1500),
            false,
        )
        .unwrap();
    assert_eq!(autosave.written, 1);
    owner.shutdown_and_join();
    assert_eq!(
        owner.client().errors(),
        Vec::<String>::new(),
        "autosave writer must succeed before the DB read"
    );
    // A fresh writer and a checked DB read prevent the pending-write shortcut
    // from satisfying this persistence regression without writing a row.
    assert_eq!(
        store::read_draft(&data, &key, original.source.clone())
            .unwrap()
            .unwrap(),
        disabled
    );
    let mut reopened_owner = LoopAnimDraftProcessOwner::start(data).unwrap();
    app.loop_anim_draft_writer = Some(reopened_owner.client());
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    app.open_loop_anim(&ctx, Some(0), false);
    let mut modal = app.loop_anim.take().expect("new opening accepted");
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    while matches!(modal.0.phase, LoopAnimPhase::Reading { .. }) {
        app.poll_loop_anim_open(&mut modal.0, &ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let LoopAnimPhase::Loading(Loading::Source { plan, job }) = &modal.0.phase else {
        panic!("checked persisted draft must reach source loading");
    };
    let mut candidate = (**plan.candidate.as_ref().unwrap()).clone();
    assert_eq!(candidate, disabled);
    let (prepared, _) = job
        .rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .unwrap();
    assert_eq!(prepared.image.size, [8, 8]);
    assert!(toggle(&mut candidate, camera, true));
    assert_eq!(candidate, original);
    // GPU adoption is deliberately outside this non-GPU persistence test;
    // the real Reading and material Loading paths above preserve both values.
    app.loop_anim = Some(modal);
    app.close_loop_anim(LoopAnimCloseReason::User);
    reopened_owner.shutdown_and_join();
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn retained_freeze_autosave_database_and_actual_open_preserve_disabled_mask() {
    autosaved_disabled_setting_reopens(false);
}

#[test]
fn retained_camera_autosave_database_and_actual_open_preserve_disabled_rects() {
    autosaved_disabled_setting_reopens(true);
}

#[test]
fn retained_reset_clears_disabled_settings_and_undo_restores_them() {
    let tmp = tempfile::tempdir().unwrap();
    let mut doc = configured(store::test_doc(&tmp.path().join("source.png")));
    assert!(set_freeze_enabled(&mut doc, false));
    assert!(set_camera_enabled(&mut doc, false, AspectRatio::Source));
    let original = Arc::new(doc);
    // The reset action uses this same constructor and protected reset entry.
    let reset = LoopAnimDoc::new(
        original.source.clone(),
        original.basis,
        original.work_size,
        original.underlay,
    );
    assert!(reset.freeze.is_none());
    assert!(reset.camera.is_none());
    let mut history = History::default();
    history.record_reset(original.clone(), &reset);
    let mut current = Arc::new(reset);
    assert!(history.undo(&mut current));
    assert_eq!(current, original);
    assert!(!history.undo(&mut current));
    assert!(history.redo(&mut current));
    assert!(current.freeze.is_none());
    assert!(current.camera.is_none());
}

#[test]
fn retained_slow_zoom_replaces_disabled_camera_and_enables_it_as_one_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let mut doc = configured(store::test_doc(&tmp.path().join("source.png")));
    assert!(set_camera_enabled(&mut doc, false, AspectRatio::Source));
    let before = Arc::new(doc);
    let result = apply_preset(&before, PresetKind::SlowZoom, AspectRatio::Square).unwrap();
    assert!(result.doc.camera.as_ref().unwrap().enabled);
    assert_ne!(
        result.doc.camera.as_ref().unwrap().kept(),
        before.camera.as_ref().unwrap().kept()
    );
    assert_eq!(result.doc.freeze, before.freeze);
    let mut history = History::default();
    history.record(before.clone(), &result.doc);
    let mut current = Arc::new(result.doc);
    assert!(history.undo(&mut current));
    assert_eq!(current, before);
    assert!(!history.undo(&mut current));
    assert!(history.redo(&mut current));
    assert!(current.camera.as_ref().unwrap().enabled);
}

mod gpu_tests {
    use super::super::canvas_tests::gpu_tests::{editing, render_state};
    use super::*;

    #[test]
    fn retained_fixed_settings_actual_close_flush_and_reopen_adoption_preserve_values() {
        // Editing and successful Loading adoption own GPU resources even though
        // this regression compares state, so the complete UI lifetime belongs
        // to the GPU group rather than stopping at the non-GPU load plan.
        let render = render_state();
        for camera in [false, true] {
            let mut app = super::super::tests::app();
            let original = configured(super::super::c2_tests::prepare_file(&mut app));
            let key = opening::source_key(&original.source);
            let data = crate::data_dir::get();
            let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
            app.loop_anim_draft_writer = Some(owner.client());
            let ctx = egui::Context::default();
            let mut edit = editing(
                &render,
                &ctx,
                original.clone(),
                egui::ColorImage::new([8, 8], vec![egui::Color32::from_rgb(40, 80, 120); 64]),
            );
            let mut disabled = (*edit.doc).clone();
            assert!(toggle(&mut disabled, camera, false));
            edit.adopt(disabled.clone(), false).unwrap();
            assert_eq!(edit.revision, 1);
            app.loop_anim = Some(LoopAnimSession(Box::new(Session {
                phase: LoopAnimPhase::Editing(edit),
                ui: super::super::tests::state(),
                underlay: original.underlay,
                uploaded_frame: None,
                autosave: Some(LoopAnimAutosave::new(key.clone(), 0)),
                origin: LoopAnimOrigin::New,
                export_options: Default::default(),
            })));
            app.close_loop_anim(LoopAnimCloseReason::User);
            assert!(app.loop_anim.is_none());
            owner.shutdown_and_join();
            assert_eq!(
                owner.client().errors(),
                Vec::<String>::new(),
                "close flush must succeed before the DB read"
            );
            let saved = store::read_draft(&data, &key, original.source.clone())
                .unwrap()
                .unwrap();
            assert_eq!(saved.freeze, disabled.freeze);
            assert_eq!(saved.camera, disabled.camera);

            let mut reopened_owner = LoopAnimDraftProcessOwner::start(data).unwrap();
            app.loop_anim_draft_writer = Some(reopened_owner.client());
            app.wgpu_render_state = Some(render.clone());
            ctx.begin_pass(Default::default());
            app.open_loop_anim(&ctx, Some(0), false);
            ctx.end_pass().drop_without_applying_deltas();
            super::super::c2_tests::gpu_tests::wait_phase(&mut app, &ctx, |phase| {
                matches!(phase, LoopAnimPhase::Editing(_))
            });
            let LoopAnimPhase::Editing(edit) = &mut app.loop_anim.as_mut().unwrap().0.phase else {
                unreachable!()
            };
            assert_eq!(edit.doc.freeze, disabled.freeze);
            assert_eq!(edit.doc.camera, disabled.camera);
            let mut enabled = (*edit.doc).clone();
            assert!(toggle(&mut enabled, camera, true));
            edit.adopt(enabled, false).unwrap();
            assert_eq!(edit.doc.freeze, original.freeze);
            assert_eq!(edit.doc.camera, original.camera);
            app.close_loop_anim(LoopAnimCloseReason::User);
            reopened_owner.shutdown_and_join();
        }
    }
}
