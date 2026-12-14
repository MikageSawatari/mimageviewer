use super::*;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use std::path::PathBuf;

fn state() -> LoopAnimUiState {
    LoopAnimUiState {
        selected: Some(1),
        playback: Playback::Paused(0.0),
        aspect: AspectRatio::Source,
        export_view: false,
        zoom: 1.0,
        pan: egui::Vec2::ZERO,
        path: Vec::new(),
        short_space: None,
    }
}

fn document() -> LoopAnimDoc {
    let mut doc = LoopAnimDoc::new(
        LoopAnimSource {
            source: CombineSourceRef::File {
                path: PathBuf::from("C:/test.png"),
            },
            composition_identity: None,
            annotation_space: None,
        },
        SourceBasis {
            composed_size: [2560, 1440],
            composed_hash: 0,
        },
        [2560, 1440],
        [0; 3],
    );
    for id in 1..=8 {
        doc.layers.push(LoopAnimLayer {
            id,
            name: "流れ".into(),
            enabled: true,
            effect: EffectKind::Flow.effect(),
            mask: AnimMask::default(),
        });
    }
    doc
}

fn app() -> AppTestEnvForTest {
    let mut app = setup_app_for_test();
    app.items = vec![
        GridItem::Image(PathBuf::from("C:/test.png")),
        GridItem::Image(PathBuf::from("C:/other.png")),
    ];
    app.visible_indices = vec![0, 1];
    app.items_generation = 1;
    app.move_grid_cursor(Some(0), crate::app::GridCursorIntent::Automatic);
    app
}

#[test]
fn loop_anim_admission_counts_every_selected_item_without_expanding_stacks() {
    let mut app = app();
    assert_eq!(app.loop_anim_target(Some(0), false), Ok(0));
    app.checked.insert(1);
    assert_eq!(app.loop_anim_target(Some(0), false), Ok(1));
    app.checked.insert(0);
    assert!(app.loop_anim_target(Some(0), false).is_err());
    app.checked.clear();
    assert!(app.loop_anim_target(Some(0), true).is_err());
    for item in [
        GridItem::Video(PathBuf::from("C:/test.mp4")),
        GridItem::Folder(PathBuf::from("C:/folder")),
        GridItem::Audio(PathBuf::from("C:/test.mp3")),
        GridItem::Stack {
            key: "test".into(),
            representative: PathBuf::from("C:/test.png"),
            count: 2,
        },
    ] {
        app.items[0] = item;
        assert!(app.loop_anim_target(Some(0), false).is_err());
    }
    app.items[0] = GridItem::PdfPage {
        pdf_path: PathBuf::from("C:/book.pdf"),
        page_num: 0,
        content_type: None,
    };
    assert_eq!(app.loop_anim_target(Some(0), false), Ok(0));
    app.items[0] = GridItem::ZipImage {
        zip_path: PathBuf::from("C:/book.zip"),
        entry_name: "page.png".into(),
    };
    assert_eq!(app.loop_anim_target(Some(0), false), Ok(0));
    app.fs_cache.insert(
        0,
        crate::fs_animation::FsCacheEntry::Animated {
            frames: Vec::new(),
            frame_pixels: Vec::new(),
            current_frame: 0,
            playback: crate::fs_animation::AnimationPlayback::Paused,
            load_seq: 0,
        },
    );
    assert!(
        app.loop_anim_disabled_reason(Some(0), false)
            .unwrap()
            .contains("アニメーション")
    );
}

#[test]
fn loop_anim_modal_registers_both_admission_gates_and_remote_drops_session() {
    let mut app = app();
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    app.loop_anim = Some(LoopAnimSession(Box::new(Session {
        phase: LoopAnimPhase::Failed(String::new()),
        ui: state(),
        underlay: [0; 3],
        uploaded_frame: None,
    })));
    assert!(app.common_modal_dialog_open());
    assert_eq!(app.modal_dialog_block_reason(), Some("loop_anim"));
    assert!(app.document_open_modal_admission_blocked());
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    let acquired = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "loop-anim-test".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    assert_eq!(acquired.status, mimageviewer_ipc::SessionStatus::Active);
    app.poll_remote_session(&ctx);
    assert!(app.loop_anim.is_none());
    // The animation owner is gone, while Remote intentionally retains the
    // global local-input gate for the lifetime of its control session.
    assert!(app.common_modal_dialog_open());
    assert_eq!(app.modal_dialog_block_reason(), Some("remote_session"));
    assert!(!app.document_open_modal_admission_blocked());
    assert!(app.remote_session_blocks_local_control());
    assert!(
        app.loop_anim_disabled_reason(Some(0), false)
            .unwrap()
            .contains("リモート接続中")
    );
    handle.local_disconnect();
    app.poll_remote_session(&ctx);
    assert_eq!(
        handle.snapshot().phase,
        crate::remote_ipc::session::RemoteControlPhase::Local
    );
    assert!(app.loop_anim.is_none());
    assert!(!app.common_modal_dialog_open());
    assert!(!app.document_open_modal_admission_blocked());
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn loop_anim_canvas_points_roundtrip_after_zoom_and_pan() {
    let rect = egui::Rect::from_min_size(egui::pos2(30.0, 50.0), egui::vec2(700.0, 500.0));
    let transform = CanvasTransform::fit(rect, [2560, 1440], 2.5, egui::vec2(37.0, -19.0));
    for p in [[0.0, 0.0], [1.0, 1.0], [0.37, 0.81]] {
        let result = transform.inverse(transform.point(p)).unwrap();
        assert!((result[0] - p[0]).abs() < 0.00001);
        assert!((result[1] - p[1]).abs() < 0.00001);
    }
    assert!(
        transform
            .inverse(transform.origin - egui::vec2(1.0, 1.0))
            .is_none()
    );
}

#[test]
fn loop_anim_fixed_header_footer_and_scroll_body_fit_small_screen() {
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
    use std::sync::Mutex;
    let observed = Arc::new(Mutex::new(None));
    let result = observed.clone();
    let mut doc = document();
    let mut state = state();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui(move |ui| {
            let screen = ui.ctx().content_rect();
            let row = ui
                .spacing()
                .interact_size
                .y
                .max(ui.text_style_height(&egui::TextStyle::Heading));
            let layout = ModalLayout::new(screen, row, ui.spacing().item_spacing.y);
            let header = ui
                .scope_builder(egui::UiBuilder::new().max_rect(layout.header), |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("ループアニメーション");
                        ui.button("×")
                    })
                })
                .response
                .rect;
            let footer = ui
                .scope_builder(egui::UiBuilder::new().max_rect(layout.footer), |ui| {
                    footer(ui, &mut doc, &mut state, Instant::now())
                })
                .response
                .rect;
            let scroll = ui
                .scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                    ui.allocate_ui_with_layout(
                        layout.body.size(),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("loop_anim_effects")
                                .max_height(layout.body.height())
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    panel_body(ui, &mut doc, &mut state, None);
                                })
                        },
                    )
                    .inner
                })
                .inner;
            *result.lock().unwrap() = Some((
                header,
                footer,
                ScrollLayout::from_output(&scroll),
                layout.body,
            ));
        });
    harness.run();
    let (header, footer, scroll, body) = observed.lock().unwrap().unwrap();
    let bounds = harness.ctx.content_rect().expand(1.0);
    assert!(bounds.contains_rect(header), "header clipped: {header:?}");
    assert!(bounds.contains_rect(footer), "footer clipped: {footer:?}");
    assert!(header.bottom() <= body.top() + 1.0);
    assert!(body.bottom() <= footer.top() + 1.0);
    scroll.assert_height(
        HeightExpectation::Scrolls,
        bounds,
        harness.ctx.pixels_per_point(),
    );
    harness.event(egui::Event::PointerMoved(scroll.inner.center()));
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -4000.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run_steps(40);
    let (after_header, after_footer, after, _) = observed.lock().unwrap().unwrap();
    after.assert_scrolled_to_end(scroll, harness.ctx.pixels_per_point());
    assert_eq!(header, after_header);
    assert_eq!(footer, after_footer);
}

#[test]
fn loop_anim_fixed_space_consumes_both_edges_and_ignores_repeat() {
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let event = |pressed, repeat| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: Some(egui::Key::Space),
        pressed,
        repeat,
        modifiers: egui::Modifiers::NONE,
    };
    // egui computes repeat from keys_down, overwriting the incoming flag.
    // Establish a held Space before delivering its repeat and release.
    ctx.begin_pass(egui::RawInput {
        events: vec![event(true, false)],
        ..Default::default()
    });
    assert_eq!(space_edges(&ctx), (true, false));
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    ctx.begin_pass(egui::RawInput {
        events: vec![event(true, true), event(false, false)],
        ..Default::default()
    });
    assert_eq!(space_edges(&ctx), (false, true));
    assert!(!ctx.input(|input| input.events.iter().any(|event| matches!(
        event,
        egui::Event::Key {
            key: egui::Key::Space,
            ..
        }
    ))));
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    ctx.begin_pass(egui::RawInput {
        events: vec![event(true, false), event(false, false)],
        ..Default::default()
    });
    assert_eq!(space_edges(&ctx), (true, true));
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn loop_anim_space_press_and_repeat_do_not_click_a_focused_control() {
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0));
    let mut clicked = false;
    let mut captured = (false, false);
    for step in 0..4 {
        let (pressed, repeat) = match step {
            2 => (true, true),
            3 => (false, false),
            _ => (true, false),
        };
        let events = if step == 0 {
            Vec::new()
        } else {
            vec![egui::Event::Key {
                key: egui::Key::Space,
                physical_key: Some(egui::Key::Space),
                pressed,
                repeat,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        #[cfg(windows)]
        crate::key_input::set_test_routed_frame(if step == 0 {
            Vec::new()
        } else {
            vec![crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 0,
                source_viewport: egui::ViewportId::ROOT,
                virtual_key: 0x20,
                scan_code: 0,
                extended: false,
                pressed,
                repeat,
                ctrl: false,
                shift: false,
                alt: false,
            }]
        });
        let _ = crate::test_ui::headless_paint_output(ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                captured = space_edges(ui.ctx());
                let response = ui.button("再生");
                response.request_focus();
                clicked |= response.clicked();
            },
        ));
        assert!(
            !clicked,
            "Space must belong to the short-press owner, step {step}"
        );
        assert_eq!(
            captured,
            match step {
                1 => (true, false),
                3 => (false, true),
                _ => (false, false),
            }
        );
        #[cfg(windows)]
        assert!(!crate::key_input::pressed_key_down(
            egui::ViewportId::ROOT,
            |edge| edge.virtual_key == 0x20
        ));
    }
}
