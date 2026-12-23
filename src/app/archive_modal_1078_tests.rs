//! §1.1078: entry characterization captured before changing production admission.
use super::*;
use crate::archive_converter::ArchiveFormat;
use crate::ui_dialogs::archive_convert::{
    ArchiveConvertCompletionPolicy, ArchiveConvertPhase, ArchiveConvertState,
};
use crate::ui_dialogs::archive_convert::{
    ArchiveConvertMsg, ArchiveConvertProgressShared, ArchiveScanOutcome,
};

#[cfg(windows)]
mod section1259 {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Paint = Vec<(String, egui::Pos2)>;

    fn text(shapes: &[egui::epaint::ClippedShape]) -> Paint {
        fn visit(shape: &egui::Shape, out: &mut Paint) {
            match shape {
                egui::Shape::Text(s) => {
                    out.push((s.galley.text().to_owned(), s.pos + s.galley.size() * 0.5))
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        visit(shape, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for shape in shapes {
            visit(&shape.shape, &mut out);
        }
        out
    }

    fn close_icon(shape: &egui::Shape, window: egui::Rect) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| close_icon(s, window)),
            egui::Shape::LineSegment { points, .. } => {
                let delta = points[1] - points[0];
                let center = points[0] + delta * 0.5;
                // Locate the actual diagonal painted by egui's title-bar close button.
                // Do not guess a click position from a fixed window size.
                (delta.x > 4.0
                    && (delta.x - delta.y).abs() < 0.1
                    && center.x > window.right() - 40.0
                    && center.y < window.top() + 40.0
                    && window.contains(center))
                .then_some(center)
            }
            _ => None,
        }
    }

    struct Viewports {
        ctx: egui::Context,
        input: Rc<RefCell<(Vec<egui::Event>, bool)>>,
        paint: Rc<RefCell<Vec<(egui::ViewportId, Paint)>>>,
    }

    impl Viewports {
        fn new() -> Self {
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
            crate::ui_fonts::configure_fonts(&ctx);
            crate::ime_focus::install_ime_input_policy(&ctx);
            crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
            let input = Rc::new(RefCell::new((Vec::new(), false)));
            let paint = Rc::new(RefCell::new(Vec::new()));
            let events = input.clone();
            let capture = paint.clone();
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut child| {
                let (events, close) = events.borrow().clone();
                let mut raw = egui::RawInput {
                    viewport_id: child.ids.this,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1093.0, 614.0),
                    )),
                    events,
                    ..Default::default()
                };
                raw.viewports.insert(
                    child.ids.this,
                    egui::ViewportInfo {
                        parent: Some(egui::ViewportId::ROOT),
                        events: if close {
                            vec![egui::ViewportEvent::Close]
                        } else {
                            vec![]
                        },
                        ..Default::default()
                    },
                );
                // Areas belong to the viewport being run: read the dialog before the pass ends
                // and egui restores the parent viewport.
                let mut window = None;
                let output = crate::test_ui::headless_paint_output(ctx.run_ui(raw, |ui| {
                    (child.viewport_ui_cb)(ui);
                    window = ui
                        .ctx()
                        .memory(|m| m.area_rect(egui::Id::unique("archive_convert_dialog")));
                }));
                let mut painted = text(&output.shapes);
                if let Some(window) = window {
                    painted.push(("dialog-window".into(), window.min));
                    if let Some(pos) = output
                        .shapes
                        .iter()
                        .find_map(|s| close_icon(&s.shape, window))
                    {
                        painted.push(("dialog-x".into(), pos));
                    }
                }
                capture.borrow_mut().push((child.ids.this, painted));
                output.drop_without_applying_deltas();
            });
            Self { ctx, input, paint }
        }

        fn frame(&self, app: &mut App) -> Paint {
            self.run_frame(app, true)
        }

        /// `viewer_updated: false` leaves the detached host to the end-of-frame backstop.
        fn run_frame(&self, app: &mut App, viewer_updated: bool) -> Paint {
            // Like the native host, keep listing the children that are still open: the IME plugin
            // drops the composition of a viewport missing from ROOT's input.
            let viewports = std::iter::once(egui::ViewportId::ROOT)
                .chain(self.paint.borrow().iter().map(|(id, _)| *id))
                .map(|id| {
                    let parent = (id != egui::ViewportId::ROOT).then_some(egui::ViewportId::ROOT);
                    (
                        id,
                        egui::ViewportInfo {
                            parent,
                            ..Default::default()
                        },
                    )
                })
                .collect();
            self.paint.borrow_mut().clear();
            app.frame_counter += 1;
            let output = crate::test_ui::headless_paint_output(self.ctx.run_pass(
                egui::RawInput {
                    viewports,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1093.0, 614.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    // ROOT remains responsible for servicing workers, not this mounted draw.
                    if viewer_updated {
                        ctx.root_ui(|ui| {
                            app.update_active_viewer_context(ui, None);
                        });
                    }
                    app.render_active_detached_viewport_backstop(ctx);
                    app.show_archive_convert_dialog(ctx);
                },
            ));
            let root = text(&output.shapes);
            output.drop_without_applying_deltas();
            root
        }

        fn assert_owner(&self, app: &mut App, owner: egui::ViewportId) {
            self.frame(app); // establish Window geometry
            // egui hides a new Window during its sizing pass, so the first frame (the loading
            // shell) is checked by the Window itself instead of its text.
            for (id, paint) in self.paint.borrow().iter() {
                assert_eq!(
                    paint.iter().any(|(s, _)| s == "dialog-window"),
                    *id == owner,
                    "first frame {id:?}"
                );
            }
            let root = self.frame(app);
            self.assert_painted_once(root, owner);
            // The dialog that holds the keyboard must be the one painted in `owner`.
            assert_eq!(app.modal_dialog_block_reason(), Some("archive_convert"));
        }

        fn assert_painted_once(&self, root: Paint, owner: egui::ViewportId) {
            // The loading canvas also displays the full path. Count only the dialog's
            // source label, so a placeholder cannot make the pre-fix code pass.
            let count = |paint: &Paint| {
                paint
                    .iter()
                    .filter(|(s, _)| {
                        matches!(
                            s.as_str(),
                            "section1259.7z" | "ファイル: section1259.7z" | "入力: section1259.7z"
                        )
                    })
                    .count()
            };
            assert_eq!(count(&root), usize::from(owner == egui::ViewportId::ROOT));
            let paints = self.paint.borrow();
            assert!(!paints.is_empty(), "exercise the actual immediate viewport");
            for (id, paint) in paints.iter() {
                assert_eq!(count(paint), usize::from(*id == owner), "{id:?}: {paint:?}");
            }
            assert_eq!(
                paints.iter().filter(|(id, _)| *id == owner).count(),
                usize::from(owner != egui::ViewportId::ROOT)
            );
        }

        fn click(&self, app: &mut App, label: &str) {
            self.frame(app);
            let pos = self
                .paint
                .borrow()
                .iter()
                .flat_map(|(_, p)| p)
                .find(|(s, _)| s.trim() == label)
                .unwrap_or_else(|| panic!("missing {label}"))
                .1;
            for pressed in [true, false] {
                self.input.borrow_mut().0 = vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ];
                self.frame(app);
            }
            self.input.borrow_mut().0.clear();
        }
    }

    fn escape() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn phase(name: &str) -> ArchiveConvertPhase {
        match name {
            "confirm" => ArchiveConvertPhase::Confirm {
                summary: crate::archive_converter::ArchiveImageSummary {
                    image_count: 1,
                    total_uncompressed_bytes: 1,
                    nested_archive_count: 0,
                },
            },
            "converting" => ArchiveConvertPhase::Converting {
                progress: Arc::new(ArchiveConvertProgressShared::new()),
            },
            "password" => ArchiveConvertPhase::PasswordRequired {
                message: None,
                resume: crate::ui_dialogs::archive_convert::ArchivePasswordResume::Scan,
            },
            "error" => ArchiveConvertPhase::Error {
                message: "fixture error".into(),
            },
            _ => unreachable!(),
        }
    }

    fn grid(app: &mut App, source: PathBuf) {
        app.items = vec![GridItem::ConvertibleArchive {
            path: source,
            format: ArchiveFormat::SevenZ,
        }];
        app.visible_indices = vec![0];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.selected = Some(0);
        app.settings.detached_viewer_open_images_in_window = true;
    }

    fn open(app: &mut App, ctx: &egui::Context) -> DetachedGridArchiveOpenRequestOwner {
        assert!(app.open_grid_item_in_detached_book_context_with_auto_fullscreen(ctx, 0, false));
        app.settle_open_path_classification_for_test();
        let state = app
            .archive_convert
            .as_mut()
            .expect("real detached open starts conversion");
        // Keep the actual completion/request; replace only the worker transport.
        state.cancel.store(true, Ordering::Relaxed);
        state.cancel = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = mpsc::channel();
        state.rx = rx;
        state.allow_direct_read = false;
        state.suppress_confirm = false;
        state.phase = phase("confirm");
        let owner = state
            .completion
            .detached_grid_archive_owner()
            .unwrap()
            .clone();
        app.with_active_viewer_context(|viewer| assert!(viewer.fullscreen_idx.is_none()))
            .unwrap();
        owner
    }

    fn body(app: &mut App, ctx: &egui::Context) {
        app.with_active_viewer_context(|viewer| {
            viewer.items = vec![GridItem::Image(PathBuf::from("C:/section1259-page.jpg"))];
            viewer.visible_indices = vec![0];
            viewer.thumbnails = vec![ThumbnailState::Failed];
            viewer.image_metas = vec![None];
            viewer.fullscreen_idx = Some(0);
            crate::app::source_texture_test_support::seed(viewer, ctx, 0);
        })
        .unwrap();
    }

    #[test]
    fn section1259_preparing_detached_draws_each_archive_phase_once_only_in_owner() {
        std::thread::spawn(|| {
            for name in ["confirm", "converting", "password", "error"] {
                let mut app = setup_app_for_test();
                let views = Viewports::new();
                let source = app.tmp.path().join("section1259.7z");
                std::fs::write(&source, b"7z fixture").unwrap();
                grid(&mut app, source);
                let owner = open(&mut app, &views.ctx);
                app.archive_convert.as_mut().unwrap().phase = phase(name);
                views.assert_owner(
                    &mut app,
                    App::detached_image_window_viewport_id(owner.lease.window_id),
                );
                app.with_active_viewer_context(|v| assert!(v.fullscreen_idx.is_none()))
                    .unwrap();
                // The backstop only keeps an existing host with content alive. Once a page is
                // mounted and nothing drew the host this frame, it must draw the dialog too.
                body(&mut app, &views.ctx);
                app.set_detached_window_host_for_test(owner.lease.window_id, 0x1259);
                assert!(!app.active_detached_session_waiting_for_first_host());
                let root = views.run_frame(&mut app, false);
                views.assert_painted_once(
                    root,
                    App::detached_image_window_viewport_id(owner.lease.window_id),
                );
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn section1259_preparing_buttons_and_shell_escape_close_finish_once_preserving_main() {
        std::thread::spawn(|| {
            for (name, action) in [
                ("confirm", "キャンセル"),
                ("password", "キャンセル"),
                ("error", "閉じる"),
                ("confirm", "escape"),
                ("password", "escape"),
                ("converting", "escape"),
                ("error", "escape"),
                ("confirm", "x"),
                ("password", "x"),
                ("converting", "x"),
                ("error", "x"),
                ("confirm", "dialog-x"),
                ("password", "dialog-x"),
                ("converting", "dialog-x"),
                ("error", "dialog-x"),
            ] {
                let mut app = setup_app_for_test();
                let views = Viewports::new();
                let source = app.tmp.path().join("section1259.7z");
                std::fs::write(&source, b"7z fixture").unwrap();
                grid(&mut app, source);
                let before = (
                    app.items.clone(),
                    app.selected,
                    app.items_generation,
                    app.address.clone(),
                );
                let history = app.folder_nav_history_snapshot();
                let owner = open(&mut app, &views.ctx);
                app.archive_convert.as_mut().unwrap().phase = phase(name);
                let cancel = app.archive_convert.as_ref().unwrap().cancel.clone();
                views.assert_owner(
                    &mut app,
                    App::detached_image_window_viewport_id(owner.lease.window_id),
                );
                match action {
                    "escape" => {
                        views.input.borrow_mut().0 = vec![escape()];
                        views.frame(&mut app);
                    }
                    "x" => {
                        views.input.borrow_mut().1 = true;
                        views.frame(&mut app);
                    }
                    label => views.click(&mut app, label),
                }
                assert!(cancel.load(Ordering::Relaxed));
                assert!(app.archive_convert.is_none());
                assert!(!app.document_open_modal_admission_blocked());
                assert_eq!(app.modal_dialog_block_reason(), None);
                assert!(app.grid_open_from_click_allowed());
                assert!(app.active_viewer_context_id().is_none());
                assert!(app.active_detached_session.is_none());
                assert!(!app.detached_grid_archive_open_owner_is_current(&owner));
                assert!(
                    app.detached_window_manager
                        .take_initial_open_terminal(owner.lease)
                        .is_none()
                );
                let seq = app.detached_grid_archive_open_request_seq;
                assert_eq!(seq, owner.request_id + 1, "one request terminal only");
                assert!(!app.cancel_archive_convert_for_navigation("section1259_second_terminal"));
                assert_eq!(app.detached_grid_archive_open_request_seq, seq);
                assert_eq!(
                    (
                        app.items.clone(),
                        app.selected,
                        app.items_generation,
                        app.address.clone()
                    ),
                    before
                );
                assert_eq!(app.folder_nav_back_stack, history.back_stack);
                assert_eq!(app.folder_nav_forward_stack, history.forward_stack);
            }
        })
        .join()
        .unwrap();
    }

    /// Escape that cancels an IME composition belongs to the text field, not to the window.
    #[test]
    fn section1259_preparing_shell_leaves_composing_escape_to_the_password_field() {
        std::thread::spawn(|| {
            // `settled` covers the holdover; the first frame of the host is the loading shell.
            for (pdf, settled) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut app = setup_app_for_test();
                let views = Viewports::new();
                let source = app.tmp.path().join("section1259.7z");
                std::fs::write(&source, b"7z fixture").unwrap();
                grid(&mut app, source.clone());
                if pdf {
                    app.start_active_detached_loading_context(
                        &views.ctx,
                        None,
                        DetachedSource::Book,
                        source.clone(),
                        |viewer, _| {
                            viewer.pdf_password_request =
                                Some(PdfPasswordRequest::legacy(source.with_extension("pdf")));
                            DetachedLoadingContextInit::Continue
                        },
                    )
                    .unwrap();
                } else {
                    open(&mut app, &views.ctx);
                    app.archive_convert.as_mut().unwrap().phase = phase("password");
                }
                let reason = Some(if pdf {
                    "pdf_password"
                } else {
                    "archive_convert"
                });
                if settled {
                    views.frame(&mut app);
                    views.frame(&mut app);
                }
                let preedit = egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "未確定".into(),
                    active_range_chars: None,
                });
                if settled {
                    // The composition started on an earlier frame than its Escape.
                    views.input.borrow_mut().0 = vec![preedit];
                    views.frame(&mut app);
                    views.input.borrow_mut().0 = vec![escape()];
                } else {
                    views.input.borrow_mut().0 = vec![preedit, escape()];
                }
                views.frame(&mut app);
                assert!(!views.paint.borrow().is_empty());
                assert!(app.active_viewer_context_id().is_some(), "{pdf} {settled}");
                assert_eq!(app.modal_dialog_block_reason(), reason, "{pdf} {settled}");

                views.input.borrow_mut().0 =
                    vec![egui::Event::Ime(egui::ImeEvent::Commit(String::new()))];
                views.frame(&mut app);
                assert_eq!(app.modal_dialog_block_reason(), reason, "{pdf} {settled}");
                views.input.borrow_mut().0 = vec![escape()];
                views.frame(&mut app);
                assert!(app.active_viewer_context_id().is_none(), "{pdf} {settled}");
                assert_eq!(app.modal_dialog_block_reason(), None, "{pdf} {settled}");
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn section1259_preparing_confirm_button_starts_conversion() {
        std::thread::spawn(|| {
            let mut app = setup_app_for_test();
            let views = Viewports::new();
            let source = app.tmp.path().join("section1259.7z");
            std::fs::write(&source, b"7z fixture").unwrap();
            grid(&mut app, source);
            let owner = open(&mut app, &views.ctx);
            views.assert_owner(
                &mut app,
                App::detached_image_window_viewport_id(owner.lease.window_id),
            );
            views.click(&mut app, "変換して開く");
            assert!(matches!(
                app.archive_convert.as_ref().unwrap().phase,
                ArchiveConvertPhase::Converting { .. }
            ));
            assert!(app.detached_grid_archive_open_owner_is_current(&owner));
            assert!(app.document_open_modal_admission_blocked());
            app.cancel_archive_convert_for_navigation("section1259_cleanup");
        })
        .join()
        .unwrap();
    }

    /// One ArrowRight through the ordinary main-grid handler, starting from the first item.
    fn main_right_arrow_moves(app: &mut App) -> bool {
        app.selected = Some(0);
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: Some(egui::Key::ArrowRight),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .focused = Some(true);
        ctx.begin_pass(raw);
        assert!(app.handle_keyboard(&ctx).is_none());
        ctx.end_pass().drop_without_applying_deltas();
        app.selected != Some(0)
    }

    /// The main list must react the same way whichever document dialog a detached window owns.
    #[test]
    fn section1259_main_input_matches_epub_and_pdf_dialogs_in_a_detached_window() {
        std::thread::spawn(|| {
            for reason in ["archive_convert", "epub_convert", "pdf_password"] {
                let _input_guard = crate::key_input::lock_test_input();
                let mut app = setup_app_for_test();
                let source = app.tmp.path().join("section1259.7z");
                std::fs::write(&source, b"7z fixture").unwrap();
                let other = app.tmp.path().join("section1259-other.7z");
                std::fs::write(&other, b"7z fixture").unwrap();
                grid(&mut app, source.clone());
                app.items.push(GridItem::ConvertibleArchive {
                    path: other,
                    format: ArchiveFormat::SevenZ,
                });
                app.visible_indices = vec![0, 1];
                app.thumbnails.push(ThumbnailState::Pending);
                app.image_metas.push(None);
                // Control: the same key moves the selection while no dialog is open.
                assert_eq!(app.modal_dialog_block_reason(), None);
                assert!(app.grid_open_from_click_allowed());
                assert!(main_right_arrow_moves(&mut app), "{reason}: control");
                app.selected = Some(0);

                if reason == "archive_convert" {
                    open(&mut app, &egui::Context::default());
                } else {
                    app.build_active_context_for_test(
                        Some(1259),
                        DetachedSource::Book,
                        |viewer| {
                            viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
                            if reason == "epub_convert" {
                                let mut state =
                                    crate::ui_dialogs::epub_convert::EpubConvertState::completed_for_test(
                                        source.with_extension("epub"),
                                        OpenRequestOwner::Navigation,
                                        crate::epub_cache::PublishOutcome::Published,
                                        viewer.top_level_grid_view.generation(),
                                        viewer.smart_folder_transition_sequence,
                                        StartupListIntent::ExplicitList,
                                    );
                                state.phase =
                                    crate::ui_dialogs::epub_convert::EpubConvertPhase::Error(
                                        "fixture error".into(),
                                    );
                                viewer.epub_convert = Some(state);
                            } else {
                                viewer.pdf_password_request = Some(PdfPasswordRequest::legacy(
                                    source.with_extension("pdf"),
                                ));
                            }
                        },
                    );
                    // The owner is the detached window, not the main list.
                    assert!(app.epub_convert.is_none() && app.pdf_password_request.is_none());
                }

                assert_eq!(app.modal_dialog_block_reason(), Some(reason));
                app.note_modal_block_transition();
                assert_eq!(app.modal_block_reason_logged, Some(reason));
                // A double click opens nothing, a new open is refused, and the arrow is held.
                assert!(!app.grid_open_from_click_allowed(), "{reason}");
                assert!(app.document_open_modal_admission_blocked(), "{reason}");
                assert!(!main_right_arrow_moves(&mut app), "{reason}");

                match reason {
                    "archive_convert" => {
                        app.cancel_archive_convert_for_navigation("section1259_release_input");
                    }
                    "epub_convert" => {
                        app.with_active_viewer_context(|viewer| viewer.epub_convert = None)
                            .unwrap();
                    }
                    _ => assert!(app.cancel_pdf_password_dialog_request()),
                }
                app.note_modal_block_transition();
                assert_eq!(app.modal_block_reason_logged, None);
                assert!(app.grid_open_from_click_allowed(), "{reason}");
                assert!(main_right_arrow_moves(&mut app), "{reason}: released");
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn section1259_main_and_detached_modal_admission_and_body_routing() {
        std::thread::spawn(|| {
            for main_first in [false, true] {
                let mut app = setup_app_for_test();
                let views = Viewports::new();
                let source = app.tmp.path().join("section1259.7z");
                std::fs::write(&source, b"7z fixture").unwrap();
                grid(&mut app, source.clone());
                let window_id = if main_first {
                    // An unrelated preparing viewer must not steal main's conversion modal.
                    let window_id = app
                        .start_active_detached_loading_context(
                            &views.ctx,
                            None,
                            DetachedSource::Book,
                            source.clone(),
                            |_, _| DetachedLoadingContextInit::Continue,
                        )
                        .unwrap();
                    assert!(app.request_archive_convert(
                        source.clone(),
                        ArchiveFormat::SevenZ,
                        false,
                        StartupListIntent::ExplicitList
                    ));
                    let state = app.archive_convert.as_mut().unwrap();
                    state.cancel.store(true, Ordering::Relaxed);
                    state.cancel = Arc::new(AtomicBool::new(false));
                    let (_tx, rx) = mpsc::channel();
                    state.rx = rx;
                    state.phase = phase("confirm");
                    window_id
                } else {
                    open(&mut app, &views.ctx).lease.window_id
                };
                let destination = if main_first {
                    egui::ViewportId::ROOT
                } else {
                    App::detached_image_window_viewport_id(window_id)
                };
                views.assert_owner(&mut app, destination);
                let seq = app.detached_grid_archive_open_request_seq;
                assert_eq!(
                    app.open_grid_item_in_detached_book_context_with_admission(
                        &views.ctx, 0, false
                    )
                    .admission,
                    ActionAdmission::Rejected
                );
                assert_eq!(app.detached_grid_archive_open_request_seq, seq);
                let context = app.archive_convert.as_ref().unwrap().completion.context();
                let cancel = app.archive_convert.as_ref().unwrap().cancel.clone();
                assert!(!app.request_archive_convert(
                    source.clone(),
                    ArchiveFormat::SevenZ,
                    false,
                    StartupListIntent::ExplicitList
                ));
                assert_eq!(
                    app.archive_convert.as_ref().unwrap().completion.context(),
                    context
                );
                assert!(Arc::ptr_eq(
                    &cancel,
                    &app.archive_convert.as_ref().unwrap().cancel
                ));
                assert!(!cancel.load(Ordering::Relaxed));
                body(&mut app, &views.ctx);
                for name in ["confirm", "converting", "password", "error"] {
                    app.archive_convert.as_mut().unwrap().phase = phase(name);
                    views.assert_owner(&mut app, destination);
                }
                app.cancel_archive_convert_for_navigation("section1259_release_modal");
                assert!(!app.document_open_modal_admission_blocked());
                // Both previously refused entry points can be used once the modal releases.
                assert!(app.request_archive_convert(
                    source,
                    ArchiveFormat::SevenZ,
                    false,
                    StartupListIntent::ExplicitList
                ));
                app.cancel_archive_convert_for_navigation("section1259_release_main");
                let reopened = open(&mut app, &views.ctx);
                views.assert_owner(
                    &mut app,
                    App::detached_image_window_viewport_id(reopened.lease.window_id),
                );
                app.cancel_archive_convert_for_navigation("section1259_cleanup_reopened");
            }
        })
        .join()
        .unwrap();
    }
}

pub(super) fn visible_archive_for_refusal_diagnostics(app: &mut App) -> Arc<AtomicBool> {
    let cancel = hidden_rar_scan(app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    assert!(app.document_open_modal_admission_blocked());
    cancel
}

type RefusedInputCase = (&'static str, bool, fn(&mut App, &egui::Context));

/// Exercise the dispatchers, including wrappers that could otherwise duplicate
/// the downstream record. Every row represents one already resolved input.
#[test]
fn section1078_modal_refusal_input_boundaries_record_exactly_once() {
    use crate::ring_shortcut::{RingActionId, RingShortcutContext};
    let cases: &[RefusedInputCase] = &[
        ("grid_book_navigation_keys", false, |app, ctx| {
            app.handle_grid_book_navigation_keys(ctx, true, false, false, false);
        }),
        ("grid_book_navigation_keys", false, |app, ctx| {
            app.handle_grid_book_navigation_keys(ctx, false, true, false, false);
        }),
        ("grid_book_navigation_keys", false, |app, ctx| {
            app.handle_grid_book_navigation_keys(ctx, false, false, true, false);
        }),
        ("grid_book_navigation_keys", false, |app, ctx| {
            app.handle_grid_book_navigation_keys(ctx, false, false, false, true);
        }),
        ("grid_refresh_book_navigation", false, |app, ctx| {
            app.execute_grid_refresh_book_navigation(ctx, true, FolderNavMode::Grid);
        }),
        ("toggle_detached_viewer", false, |app, _| {
            app.toggle_detached_viewer_mode();
        }),
        ("fullscreen_ctrl_navigation", true, |app, ctx| {
            app.handle_fullscreen_ctrl_nav_context(ctx, 0, true, false);
        }),
        ("fullscreen_ctrl_navigation", true, |app, ctx| {
            app.handle_fullscreen_ctrl_nav_context(ctx, 0, false, false);
        }),
        ("fullscreen_list_order_navigation", true, |app, ctx| {
            app.handle_fullscreen_list_order_nav_context(ctx, 0, true, false);
        }),
        ("fullscreen_list_order_navigation", true, |app, ctx| {
            app.handle_fullscreen_list_order_nav_context(ctx, 0, false, false);
        }),
        ("fullscreen_list_order_navigation", true, |app, ctx| {
            app.handle_fullscreen_list_order_nav_context_with_position(
                ctx,
                0,
                false,
                false,
                None,
                BookOpenPosition::Last,
            );
        }),
        ("fullscreen_sibling_navigation", true, |app, ctx| {
            app.handle_fullscreen_sibling_nav_context(ctx, 0, true, false);
        }),
        ("fullscreen_sibling_navigation", true, |app, ctx| {
            app.handle_fullscreen_sibling_nav_context(ctx, 0, false, false);
        }),
        ("fullscreen_sibling_navigation", true, |app, ctx| {
            app.handle_fullscreen_sibling_nav_context_with_position(
                ctx,
                0,
                false,
                false,
                BookOpenPosition::Last,
            );
        }),
        ("grid_tree_folder_navigation", false, |app, ctx| {
            app.apply_ring_action(
                ctx,
                RingShortcutContext::Grid,
                RingActionId::TreeFolderNext,
                "test",
            );
        }),
        ("grid_tree_folder_navigation", false, |app, ctx| {
            app.apply_ring_action(
                ctx,
                RingShortcutContext::Grid,
                RingActionId::TreeFolderPrev,
                "test",
            );
        }),
        ("sibling_folder_navigation", false, |app, ctx| {
            app.apply_ring_action(
                ctx,
                RingShortcutContext::Grid,
                RingActionId::SiblingFolderNext,
                "test",
            );
        }),
        ("sibling_folder_navigation", false, |app, ctx| {
            app.apply_ring_action(
                ctx,
                RingShortcutContext::Grid,
                RingActionId::SiblingFolderPrev,
                "test",
            );
        }),
        ("sibling_folder_navigation", true, |app, ctx| {
            app.apply_ring_action(
                ctx,
                RingShortcutContext::ImageFullscreen,
                RingActionId::SiblingFolderNext,
                "test",
            );
        }),
        ("fullscreen_ctrl_navigation", true, |app, ctx| {
            app.apply_ring_action(
                ctx,
                RingShortcutContext::ImageFullscreen,
                RingActionId::TreeFolderNext,
                "test",
            );
        }),
        ("gamepad_grid_folder_navigation", false, |app, ctx| {
            app.handle_gamepad_folder_nav_for_test(ctx, true);
        }),
        ("gamepad_grid_folder_navigation", false, |app, ctx| {
            app.handle_gamepad_folder_nav_for_test(ctx, false);
        }),
        ("gamepad_grid_accept", false, |app, ctx| {
            assert!(app.handle_gamepad_grid_accept(ctx).is_none());
        }),
        ("bookmark_row", false, |app, ctx| {
            let path = PathBuf::from("C:/refused.mp4");
            let row = crate::bookmark_browser::BookmarkBrowserRow {
                source: crate::bookmark_browser::BookmarkRowSource::Media {
                    id: 1078,
                    path: path.clone(),
                    pts_secs: 0.0,
                    title: None,
                    is_audio: false,
                },
                item: GridItem::Video(path),
                relative_page_provenance: None,
                image_meta: None,
                marker_thumbnail: None,
                created_at_ms: 1,
                missing: false,
            };
            app.open_bookmark_browser_row(ctx, &row);
        }),
        ("manual_media_navigation", true, |app, ctx| {
            app.start_manual_media_navigation(
                ctx,
                &[0],
                0,
                1,
                false,
                "test",
                ManualMediaNavigationLanding::Fullscreen,
            );
        }),
        ("open_folder_or_archive", false, |app, _| {
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen(
                    PathBuf::from("C:/refused.zip"),
                    false,
                ),
                FolderOpenOutcome::Ignored
            );
        }),
        ("open_folder_or_archive", false, |app, _| {
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen_classified(
                    PathBuf::from("C:/refused.zip"),
                    false,
                    OpenRequestOwner::Navigation,
                    None,
                    None,
                    StartupListIntent::ExplicitList,
                ),
                FolderOpenOutcome::Ignored
            );
        }),
        ("load_folder", false, |app, _| {
            app.load_folder_with_scan(PathBuf::from("C:/refused"), None);
        }),
        ("claim_open_owner", false, |app, _| {
            assert!(!app.claim_open_request_owner(
                &PathBuf::from("C:/refused"),
                &OpenRequestOwner::Navigation
            ));
        }),
        ("start_folder_navigation", false, |app, _| {
            app.start_folder_nav(PathBuf::from("C:/refused"), true, FolderNavMode::Grid);
        }),
        ("drive_list_navigation", false, |app, _| {
            app.enter_drive_list_from_navigation(None);
        }),
        ("history_key_navigation", false, |app, _| {
            assert!(
                app.history_key_navigation(FolderHistoryDirection::Back)
                    .is_none()
            );
        }),
        ("history_navigation_input", false, |app, _| {
            app.dispatch_folder_history_input_for_test(FolderHistoryDirection::Forward);
        }),
        ("classify_open_path", false, |app, _| {
            assert_eq!(
                app.start_open_path_classification(
                    PathBuf::from("C:/refused.rar"),
                    ClassifiedOpenContinuation::Direct {
                        auto_fullscreen: false,
                        owner: OpenRequestOwner::Navigation,
                        restore_intent: StartupListIntent::ExplicitList,
                    },
                ),
                OpenAdmission::Refused(OpenAdmissionRefusal::DocumentOpenBusy)
            );
        }),
        ("classify_open_path", false, |app, _| {
            let source =
                crate::pdf_loader::LeasedEpubPath::try_new(PathBuf::from("C:/refused.rar"))
                    .unwrap();
            assert_eq!(
                app.start_open_path_classification_owned(
                    source,
                    ClassifiedOpenContinuation::Direct {
                        auto_fullscreen: false,
                        owner: OpenRequestOwner::Navigation,
                        restore_intent: StartupListIntent::ExplicitList,
                    },
                ),
                OpenAdmission::Refused(OpenAdmissionRefusal::DocumentOpenBusy)
            );
        }),
        ("physical_history_navigation", false, |app, _| {
            app.start_physical_history_transition(
                PhysicalHistoryIntent::Navigation {
                    replay: None,
                    auto_fullscreen: false,
                },
                PathBuf::from("C:/refused"),
                StartupListIntent::ExplicitList,
            );
        }),
        ("grid_open_selected", false, |app, ctx| {
            app.execute_grid_open_selected(ctx, false);
        }),
        ("zipdir_open", false, |app, ctx| {
            assert_eq!(
                app.activate_main_zipdir_with_admission(0, ctx, ZipDirOpenRequest::Activation),
                (ZipDirActivationOutcome::Refused, ActionAdmission::Rejected)
            );
        }),
        ("zipdir_open", false, |app, ctx| {
            assert_eq!(
                app.activate_main_zipdir_with_admission(0, ctx, ZipDirOpenRequest::ExplicitList),
                (ZipDirActivationOutcome::Refused, ActionAdmission::Rejected)
            );
        }),
        ("rating_navigation", false, |app, _| {
            app.start_rating_navigation(1, RatingNavigationIntent::Direct, None);
        }),
        ("rating_navigation", false, |app, _| {
            app.enter_rating_view(1);
        }),
        ("load_pdf", false, |app, _| {
            assert_eq!(
                app.load_pdf_as_folder_owned(
                    PathBuf::from("C:/refused.pdf"),
                    OpenRequestOwner::Navigation,
                    StartupListIntent::ExplicitList,
                ),
                FolderOpenOutcome::Ignored
            );
        }),
        ("folder_open_scan", false, |app, _| {
            app.start_folder_open_scan(
                PathBuf::from("C:/refused"),
                FolderOpenScanPurpose::PaneNavigation,
            );
        }),
        ("collection_grid_navigation", false, |app, _| {
            app.open_collection_grid_from_navigation(crate::collection_store::CollectionId::new());
        }),
        ("collection_grid_manager", false, |app, _| {
            app.global_search.active = true;
            app.open_collection_grid_from_manager(crate::collection_store::CollectionId::new());
        }),
        ("grid_physical_parent", false, |app, _| {
            app.current_folder = Some(PathBuf::from("C:/shown"));
            app.handle_grid_physical_parent_action();
        }),
        ("tag_grid_book_navigation", false, |app, ctx| {
            app.route_tag_view_grid_book_navigation(ctx, true);
        }),
        ("location_jump", false, |app, _| {
            app.dispatch_location_jump(crate::ui_main::LocationJumpTarget::Physical(
                PathBuf::from("C:/refused"),
            ));
        }),
        ("smart_folder_navigation", false, |app, _| {
            app.open_smart_folder_staged(uuid::Uuid::from_u128(1078), false);
        }),
        ("smart_folder_restore_navigation", false, |app, _| {
            app.restore_smart_folder_for_synthetic_path_with_cause(
                &smart_folder::smart_folder_synthetic_path(uuid::Uuid::from_u128(1078)),
                AutoAspectResetCause::Navigation,
            );
        }),
        ("startup_open_request", false, |app, ctx| {
            app.start_startup_open_path_resolve(
                PathBuf::from("C:/refused"),
                StartupOpenPathSource::Agent,
                ctx,
            );
        }),
        ("startup_open_request", false, |app, ctx| {
            app.start_startup_open_path_resolve(
                PathBuf::from("C:/refused"),
                StartupOpenPathSource::Activation,
                ctx,
            );
        }),
        #[cfg(windows)]
        ("detached_activation_input", false, |app, ctx| {
            let request = app.detached_activation_request(
                ctx,
                1078,
                detached_activation::DetachedActivationSource::ClientClick,
            );
            app.accept_discrete_detached_activation(ctx, request);
        }),
        ("collection_manual_navigation", true, |app, ctx| {
            app.start_collection_manual_navigation(
                ctx,
                0,
                1,
                ManualMediaNavigationLanding::Fullscreen,
                false,
            );
        }),
        (
            "collection_outer_fullscreen_navigation",
            true,
            |app, ctx| {
                app.start_collection_outer_fullscreen_navigation(ctx, 0, true, false, false);
            },
        ),
        ("list_origin_fullscreen_navigation", true, |app, ctx| {
            app.start_list_origin_fullscreen_navigation(ctx, 0, true, false, false);
        }),
        (
            "accumulate_list_origin_fullscreen_navigation",
            true,
            |app, _| {
                app.accumulate_list_origin_fullscreen_navigation(true, false);
            },
        ),
        ("list_origin_grid_navigation", false, |app, ctx| {
            app.start_list_origin_grid_navigation(ctx, true, false);
        }),
        ("collection_outer_grid_navigation", false, |app, ctx| {
            app.start_collection_outer_grid_navigation(ctx, true);
        }),
        #[cfg(windows)]
        ("activate_parked_media_window", false, |app, ctx| {
            assert!(!app.activate_parked_live_media_window_snapshot(ctx, 1078));
        }),
        #[cfg(windows)]
        ("park_detached_handoff", false, |app, ctx| {
            assert!(!app.park_detached_viewer_for_handoff(ctx, None, false));
        }),
        #[cfg(windows)]
        ("grid_detached_open", false, |app, ctx| {
            app.settings.detached_viewer_open_images_in_window = true;
            app.open_grid_item_in_detached_book_context_with_admission(ctx, 0, false);
        }),
        #[cfg(windows)]
        ("activate_detached_window", false, |app, ctx| {
            assert!(!app.activate_detached_image_window_snapshot(ctx, 1078));
        }),
        #[cfg(windows)]
        ("detached_grid_open_plan", false, |app, ctx| {
            app.execute_detached_grid_item_open_plan(
                ctx,
                DetachedGridItemOpenPlan::FolderCandidate {
                    path: PathBuf::from("C:/refused"),
                    collection_owner: None,
                },
                None,
            );
        }),
    ];
    for &(entry, fullscreen, invoke) in cases {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        app.items = vec![GridItem::Image(app.tmp.path().join("shown.jpg"))];
        if entry == "zipdir_open" {
            app.items = vec![GridItem::ZipDir {
                zip_path: app.tmp.path().join("shown.zip"),
                dir_prefix: "chapter/".into(),
                is_archive: false,
                representative: Some("chapter/page.jpg".into()),
            }];
        }
        app.visible_indices = vec![0];
        app.fullscreen_idx = fullscreen.then_some(0);
        let cancel = visible_archive_for_refusal_diagnostics(&mut app);
        let before = (app.items.clone(), app.items_generation, app.fullscreen_idx);
        let context = app.archive_convert_context_id().serial();
        let capture = crate::perf::close_nav::TestCapture::begin(None);
        invoke(&mut app, &ctx);
        for _ in 0..2 {
            app.handle_grid_book_navigation_keys(&ctx, false, false, false, false);
            assert!(app.document_open_modal_admission_blocked());
        }
        let refused: Vec<_> = capture
            .events()
            .into_iter()
            .filter(|event| {
                matches!(
                    event,
                    crate::perf::close_nav::TestEvent::ModalRefused { .. }
                )
            })
            .collect();
        assert_eq!(
            refused,
            vec![crate::perf::close_nav::TestEvent::ModalRefused {
                entry,
                reason: "archive_convert",
                context,
            }],
            "{entry}, fullscreen={fullscreen}"
        );
        assert_eq!(
            (app.items.clone(), app.items_generation, app.fullscreen_idx),
            before,
            "{entry}"
        );
        assert!(!cancel.load(Ordering::Relaxed), "{entry}");
        assert!(
            matches!(
                app.archive_convert.as_ref().unwrap().phase,
                ArchiveConvertPhase::Converting { .. }
            ),
            "{entry}"
        );
    }
}

#[test]
fn section1078_modal_refusal_queries_and_idle_frames_are_silent() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    visible_archive_for_refusal_diagnostics(&mut app);
    let capture = crate::perf::close_nav::TestCapture::begin(None);
    for _ in 0..3 {
        assert!(app.document_open_modal_admission_blocked());
        assert!(app.archive_convert_dialog_visible());
        let _ = app.history_nav_availability();
        let _ = app.activation_open_precheck(None);
        #[cfg(windows)]
        {
            assert!(!app.detached_window_can_activate(1078));
            let request = app.detached_activation_request(
                &ctx,
                1078,
                detached_activation::DetachedActivationSource::ClientClick,
            );
            let _ = app.detached_activation_admission(&ctx, &request);
            app.sync_detached_native_input_targets(&ctx);
        }
        app.handle_grid_book_navigation_keys(&ctx, false, false, false, false);
        app.dispatch_neutral_gamepad_poll_for_test(&ctx);
    }
    assert!(!capture.events().iter().any(|event| matches!(
        event,
        crate::perf::close_nav::TestEvent::ModalRefused { .. }
    )));
}

#[test]
fn section1078_modal_refusal_grid_frame_records_each_resolved_input() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let cancel = visible_archive_for_refusal_diagnostics(&mut app);
    let context = app.archive_convert_context_id().serial();
    for mask in 0u8..16 {
        let capture = crate::perf::close_nav::TestCapture::begin(None);
        app.handle_grid_book_navigation_keys(
            &ctx,
            mask & 1 != 0,
            mask & 2 != 0,
            mask & 4 != 0,
            mask & 8 != 0,
        );
        for _ in 0..2 {
            app.handle_grid_book_navigation_keys(&ctx, false, false, false, false);
        }
        let refused: Vec<_> = capture
            .events()
            .into_iter()
            .filter(|event| {
                matches!(
                    event,
                    crate::perf::close_nav::TestEvent::ModalRefused { .. }
                )
            })
            .collect();
        assert_eq!(
            refused,
            vec![
                crate::perf::close_nav::TestEvent::ModalRefused {
                    entry: "grid_book_navigation_keys",
                    reason: "archive_convert",
                    context,
                };
                mask.count_ones() as usize
            ],
            "resolved inputs mask={mask:04b}"
        );
        assert!(!cancel.load(Ordering::Relaxed));
    }
}

#[test]
fn section1078_modal_refusal_automatic_timers_and_continuations_are_silent() {
    type AutomaticCase = (&'static str, fn(&mut App, &egui::Context));
    let cases: &[AutomaticCase] = &[
        ("slideshow step", |app, ctx| app.advance_slideshow(ctx, 0)),
        ("slideshow folder", |app, ctx| {
            app.try_start_slideshow_next_folder(ctx, 0);
        }),
        ("collection slideshow folder", |app, ctx| {
            app.start_collection_outer_fullscreen_navigation(ctx, 0, true, true, false);
        }),
        ("neutral collection step", |app, ctx| {
            app.start_collection_manual_navigation(
                ctx,
                0,
                0,
                ManualMediaNavigationLanding::Fullscreen,
                false,
            );
        }),
        ("physical slideshow folder", |app, _| {
            app.start_folder_nav(
                PathBuf::from("C:/refused"),
                true,
                FolderNavMode::SlideshowNext,
            );
        }),
        ("slideshow inputless frame", |app, ctx| {
            app.handle_fs_navigation(
                ctx,
                false,
                false,
                None,
                None,
                None,
                crate::ui_fullscreen::FsPageNav::None,
                None,
                0,
            );
        }),
        ("video eof", |app, ctx| {
            app.handle_video_continuous_eof(ctx, 0, 1)
        }),
        #[cfg(windows)]
        ("video audio eof", |app, ctx| {
            app.handle_video_audio_mode_continuous_eof(ctx, 0, 1)
        }),
        ("music eof", |app, ctx| {
            app.handle_music_continuous_eof(ctx, 0, 1)
        }),
        ("reload poll", |app, ctx| {
            app.pending_reload = true;
            app.poll_pending_reload(ctx);
        }),
        ("classification poll", |app, ctx| {
            app.poll_open_path_classification(ctx)
        }),
        ("pdf poll", |app, _| app.poll_pdf_enumerate()),
        ("refresh poll", |app, ctx| {
            app.consume_folder_refresh_pending(ctx)
        }),
        ("initial startup deferral", |app, ctx| {
            app.start_startup_open_path_resolve(
                PathBuf::from("C:/refused"),
                StartupOpenPathSource::InitialStartup,
                ctx,
            );
        }),
        ("deferred startup poll", |app, ctx| {
            app.set_startup_open_path(PathBuf::from("C:/refused"));
            app.poll_deferred_startup_open_path(ctx);
        }),
        ("idle activation poll", |app, ctx| {
            app.poll_activation_open_paths(ctx)
        }),
        ("smart restore continuation", |app, _| {
            let navigation = app.capture_main_list_navigation(
                MainHistoryOperation::Restore { route: None },
                app.copied_destination_source_proof(),
            );
            app.restore_smart_folder_for_synthetic_path_with_navigation(
                &smart_folder::smart_folder_synthetic_path(uuid::Uuid::from_u128(1078)),
                Some(navigation),
            );
        }),
        ("classification continuation", |app, _| {
            assert_eq!(
                app.start_open_path_classification_at_stage(
                    PathBuf::from("C:/refused.rar"),
                    ClassifiedOpenContinuation::Direct {
                        auto_fullscreen: false,
                        owner: OpenRequestOwner::Navigation,
                        restore_intent: StartupListIntent::ExplicitList,
                    },
                    MainListRequestStage::Continuation,
                ),
                OpenAdmission::Refused(OpenAdmissionRefusal::DocumentOpenBusy)
            );
        }),
        ("owned classification continuation", |app, _| {
            let source =
                crate::pdf_loader::LeasedEpubPath::try_new(PathBuf::from("C:/refused.rar"))
                    .unwrap();
            assert_eq!(
                app.start_open_path_classification_owned_at_stage(
                    source,
                    ClassifiedOpenContinuation::Direct {
                        auto_fullscreen: false,
                        owner: OpenRequestOwner::Navigation,
                        restore_intent: StartupListIntent::ExplicitList,
                    },
                    MainListRequestStage::Continuation,
                ),
                OpenAdmission::Refused(OpenAdmissionRefusal::DocumentOpenBusy)
            );
        }),
        ("folder scan continuation", |app, _| {
            app.start_folder_open_scan_with_restore_and_navigation_at_stage(
                PathBuf::from("C:/refused"),
                FolderOpenScanPurpose::PaneNavigation,
                None,
                None,
                MainListRequestStage::Continuation,
            );
        }),
        ("classified open continuation", |app, _| {
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen_classified_with_navigation_at_stage(
                    PathBuf::from("C:/refused.zip"), false, OpenRequestOwner::Navigation,
                    None, None, StartupListIntent::ExplicitList, None,
                    MainListRequestStage::Continuation, DirectoryScanRoute::MainWorker,
                ),
                FolderOpenOutcome::Ignored
            );
        }),
        ("unclassified open continuation", |app, _| {
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen_owned_at_stage(
                    PathBuf::from("C:/refused.zip"),
                    false,
                    OpenRequestOwner::Navigation,
                    StartupListIntent::ExplicitList,
                    MainListRequestStage::Continuation,
                ),
                FolderOpenOutcome::Ignored
            );
        }),
        ("owned collection history continuation", |app, _| {
            let navigation = app.capture_main_list_navigation(
                MainHistoryOperation::Restore { route: None },
                app.copied_destination_source_proof(),
            );
            app.start_collection_history_transition_owned(
                FolderNavHistoryTarget::Path(PathBuf::from("C:/refused")),
                CollectionHistoryIntent::Restore,
                None,
                navigation,
            );
        }),
        ("owned rating continuation", |app, _| {
            let navigation = app.capture_main_list_navigation(
                MainHistoryOperation::Restore { route: None },
                app.copied_destination_source_proof(),
            );
            app.start_rating_navigation_owned(1, RatingNavigationIntent::Restore, None, navigation);
        }),
        ("pdf continuation", |app, _| {
            assert_eq!(
                app.load_pdf_as_folder_owned_with_source_kind(
                    PathBuf::from("C:/refused.pdf"),
                    OpenRequestOwner::Navigation,
                    StartupListIntent::ExplicitList,
                    Some(OpenPathKind::File),
                    None,
                ),
                FolderOpenOutcome::Ignored
            );
        }),
        #[cfg(windows)]
        ("detached grid plan continuation", |app, ctx| {
            app.execute_detached_grid_item_open_plan_with_admission(
                ctx,
                DetachedGridItemOpenPlan::FolderCandidate {
                    path: PathBuf::from("C:/refused"),
                    collection_owner: None,
                },
                None,
            );
        }),
        ("media resolver continuation", |app, ctx| {
            app.start_media_navigation_candidate_resolution(
                ctx,
                Vec::new(),
                1,
                "timer",
                MediaNavigationAction::MusicContinuousEof {
                    fs_idx: 0,
                    seek_serial: 1,
                    player_identity: 1,
                },
            );
        }),
        #[cfg(windows)]
        ("accepted hidden snapshot continuation", |app, ctx| {
            app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
            let owner = app.accepted_book_dfs_continuation(
                book_composition_permission::BookDfsContinuation::Navigation { forward: true },
            );
            app.continue_book_zip_dfs_after_hidden(ctx, owner);
        }),
    ];
    for &(name, invoke) in cases {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        app.items = vec![GridItem::Image(app.tmp.path().join("shown.jpg"))];
        app.visible_indices = vec![0];
        app.thumbnails = vec![ThumbnailState::Failed];
        app.image_metas = vec![None];
        app.fullscreen_idx = Some(0);
        app.slideshow_playing = true;
        app.slideshow_next_at = std::time::Instant::now();
        visible_archive_for_refusal_diagnostics(&mut app);
        let capture = crate::perf::close_nav::TestCapture::begin(None);
        invoke(&mut app, &ctx);
        assert!(
            !capture.events().iter().any(|event| matches!(
                event,
                crate::perf::close_nav::TestEvent::ModalRefused { .. }
            )),
            "{name}"
        );
    }
}

pub(super) fn hidden_rar_scan(app: &mut App) -> Arc<AtomicBool> {
    let (_tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    app.archive_convert = Some(Box::new(ArchiveConvertState {
        src_path: PathBuf::from("C:/hidden.rar"),
        input_seq: 0,
        format: ArchiveFormat::Rar,
        password: None,
        password_input: String::new(),
        phase: ArchiveConvertPhase::Scanning,
        cancel: Arc::clone(&cancel),
        rx,
        pending_nav: None,
        pending_direct_nav: None,
        allow_direct_read: true,
        completion: ArchiveConvertCompletionPolicy::Navigation(app.archive_convert_context_id()),
        restore_intent: StartupListIntent::ExplicitList,
        pending_sibling_output: None,
        auto_fullscreen: false,
        deferred_fullscreen: None,
        suppress_confirm: false,
        suppress_confirm_next_time: false,
    }));
    cancel
}

#[test]
fn section1078_hidden_rar_scan_keeps_the_open_admission_gate_open() {
    let mut app = setup_app_for_test();
    let cancel = hidden_rar_scan(&mut app);
    assert!(!app.archive_convert_dialog_visible());
    assert!(!app.document_open_modal_admission_blocked());
    assert!(!cancel.load(Ordering::Relaxed));
}

#[test]
fn section1078_hidden_scan_same_folder_refresh_keeps_owner_but_navigation_replaces_it() {
    let mut app = setup_app_for_test();
    let current = app.tmp.path().join("shown");
    app.current_folder = Some(current.clone());
    let cancel = hidden_rar_scan(&mut app);
    assert!(!app.cancel_archive_convert_for_navigation_to(&current, "same_folder_refresh"));
    assert!(!cancel.load(Ordering::Relaxed));
    let other = app.tmp.path().join("other");
    assert!(app.claim_open_request_owner(&other, &OpenRequestOwner::Navigation));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(app.archive_convert.is_none());
}

#[test]
fn section1078_hidden_scan_repeated_dfs_input_accumulates_without_replacing_archive() {
    let mut app = setup_app_for_test();
    let cancel = hidden_rar_scan(&mut app);
    let (tx, rx) = mpsc::channel();
    let dfs_cancel = Arc::new(AtomicBool::new(false));
    app.folder_nav_pending = Some(FolderNavPending {
        owner: app.capture_folder_nav_request_owner_with_cancel(Arc::clone(&dfs_cancel)),
        rx: rx.into(),
        forward: true,
        mode: FolderNavMode::Fullscreen {
            landing: crate::app::FolderNavLanding::Configured,
        },
    });
    let shown = app.tmp.path().join("shown");
    app.start_folder_nav(
        shown,
        true,
        FolderNavMode::Fullscreen {
            landing: crate::app::FolderNavLanding::Configured,
        },
    );
    assert_eq!(app.pending_folder_nav_steps, 1);
    assert!(!dfs_cancel.load(Ordering::Relaxed));
    assert!(!cancel.load(Ordering::Relaxed));
    drop(tx);
}

#[test]
fn section1078_all_visible_archive_phases_block_new_open_and_f12() {
    let mut app = setup_app_for_test();
    let current = app.tmp.path().join("shown-dfs");
    std::fs::create_dir(&current).unwrap();
    app.current_folder = Some(current.clone());
    app.start_folder_nav(current, true, FolderNavMode::Grid);
    let (tx, rx) = mpsc::channel();
    let pending = app
        .folder_nav_pending
        .as_mut()
        .expect("accepted DFS before modal");
    pending.replace_search_receiver_for_test(rx);
    let pending_id = pending.owner.request_id;
    let pending_cancel = Arc::clone(&pending.cancel);
    app.pending_folder_nav_steps = 2;
    hidden_rar_scan(&mut app);
    for phase in [
        ArchiveConvertPhase::Scanning,
        ArchiveConvertPhase::Confirm {
            summary: crate::archive_converter::ArchiveImageSummary {
                image_count: 1,
                total_uncompressed_bytes: 1,
                nested_archive_count: 0,
            },
        },
        ArchiveConvertPhase::PasswordRequired {
            message: None,
            resume: crate::ui_dialogs::archive_convert::ArchivePasswordResume::Scan,
        },
        ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        },
        ArchiveConvertPhase::Error {
            message: "failure".into(),
        },
    ] {
        let state = app.archive_convert.as_mut().unwrap();
        state.allow_direct_read = false;
        state.phase = phase;
        let enabled = app.settings.detached_viewer_enabled;
        let cancel = Arc::clone(&app.archive_convert.as_ref().unwrap().cancel);
        let rows = app.items.clone();
        assert!(app.document_open_modal_admission_blocked());
        assert!(
            !app.claim_open_request_owner(
                &PathBuf::from("C:/other"),
                &OpenRequestOwner::Navigation
            )
        );
        app.toggle_detached_viewer_mode();
        app.start_folder_nav(PathBuf::from("C:/other"), true, FolderNavMode::Grid);
        assert_eq!(
            app.folder_nav_pending.as_ref().unwrap().owner.request_id,
            pending_id
        );
        assert_eq!(app.pending_folder_nav_steps, 2);
        assert!(!pending_cancel.load(Ordering::Relaxed));
        let history = app.folder_nav_history_snapshot();
        app.dispatch_folder_history_input_for_test(FolderHistoryDirection::Back);
        assert_eq!(app.folder_nav_history_snapshot(), history);
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert_eq!(app.settings.detached_viewer_enabled, enabled);
        assert_eq!(app.items, rows);
        assert!(!cancel.load(Ordering::Relaxed));
    }
    drop(tx);
}

#[test]
fn section1078_modal_waits_for_a_prior_candidate_then_promotes_without_a_timer() {
    let mut app = setup_app_for_test();
    let source = app.tmp.path().join("pending.7z");
    let candidate = app.tmp.path().join("candidate.7z");
    std::fs::write(&candidate, b"7z").unwrap();
    let cancel = hidden_rar_scan(&mut app);
    assert_eq!(
        app.load_folder_or_convert_archive_with_auto_fullscreen_owned(
            candidate,
            false,
            OpenRequestOwner::Navigation,
            StartupListIntent::ExplicitList
        ),
        FolderOpenOutcome::Classifying
    );
    let (tx, rx) = mpsc::channel();
    app.archive_convert.as_mut().unwrap().rx = rx;
    tx.send(ArchiveConvertMsg::ScanDone(Ok(
        ArchiveScanOutcome::NeedsConversion {
            source,
            summary: crate::archive_converter::ArchiveImageSummary {
                image_count: 1,
                total_uncompressed_bytes: 1,
                nested_archive_count: 0,
            },
        },
    )))
    .unwrap();
    app.service_archive_convert(&egui::Context::default());
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::WaitingForModal(_)
    ));
    assert!(!app.document_open_modal_admission_blocked());
    app.top_level_grid_view.set_open_path_classification(None);
    app.service_archive_convert(&egui::Context::default());
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Confirm { .. }
    ));
    assert!(app.document_open_modal_admission_blocked());
    assert!(!cancel.load(Ordering::Relaxed));
}

#[cfg(windows)]
#[test]
fn section1078_input_handlers_preserve_visible_archive_and_current_display() {
    for entrance in [
        "keyboard",
        "mouse",
        "gamepad",
        "toolbar",
        "bookmark",
        "history",
        "pane",
        "independent",
    ] {
        let mut app = setup_app_for_test();
        let target = app.tmp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.auto_fullscreen_zip_pdf = false;
        app.items = vec![
            GridItem::Image(app.tmp.path().join("shown.jpg")),
            GridItem::Folder(target.clone()),
        ];
        app.thumbnails = vec![ThumbnailState::Failed; 2];
        app.image_metas = vec![None; 2];
        app.visible_indices = vec![0, 1];
        app.selected = Some(1);
        app.fullscreen_idx = Some(0);
        let previous = app.tmp.path().join("previous");
        app.push_nav_history_entry(previous);
        let sibling = app.build_window_context_for_test(1085, |app| {
            app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            app.items = vec![GridItem::Image(PathBuf::from("C:/sibling.jpg"))];
            app.fullscreen_idx = Some(0);
        });
        let cancel = hidden_rar_scan(&mut app);
        app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        };
        app.fs_nav_locked_gen = Some(app.items_generation);
        let before = (
            app.items.clone(),
            app.items_generation,
            app.selected,
            app.fullscreen_idx,
            app.fs_nav_locked_gen,
            app.folder_nav_history_snapshot(),
        );
        let owner = app.archive_convert.as_ref().unwrap().completion.context();
        let ctx = egui::Context::default();
        let mut frame = update_phases::MainFrameNavigation::default();
        match entrance {
            "keyboard" => {
                let result = app.execute_grid_open_selected(&ctx, false);
                if let std::ops::ControlFlow::Break(nav) = result.flow {
                    frame.keyboard_nav = nav;
                }
            }
            "mouse" => frame.grid_nav = app.accept_grid_container_open(&ctx, 1),
            "gamepad" => frame.gamepad_nav = app.handle_gamepad_grid_accept(&ctx),
            "toolbar" => frame.toolbar_fav_nav = Some(target.clone()),
            "history" => {
                app.dispatch_folder_history_input_for_test(FolderHistoryDirection::Back);
            }
            "pane" => {
                app.start_user_folder_pane_open(target.clone());
            }
            "independent" => {
                app.with_window_context_for_test(sibling, |app| {
                    let rows = app.items.clone();
                    let generation = app.items_generation;
                    assert_eq!(
                        app.load_folder_or_convert_archive_with_auto_fullscreen_owned(
                            target.clone(),
                            false,
                            OpenRequestOwner::Navigation,
                            StartupListIntent::ExplicitList,
                        ),
                        FolderOpenOutcome::Ignored
                    );
                    assert_eq!(app.items, rows);
                    assert_eq!(app.items_generation, generation);
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert!(app.folder_pane_open_pending.is_none());
                    assert!(
                        app.top_level_grid_view
                            .history_navigation_transition()
                            .is_none()
                    );
                });
            }
            "bookmark" => {
                let row = crate::bookmark_browser::BookmarkBrowserRow {
                    source: crate::bookmark_browser::BookmarkRowSource::Book(
                        crate::book_bookmarks::BookBookmark {
                            id: 1078,
                            container_key: crate::adjustment_db::normalize_path(&target),
                            container_path: target.clone(),
                            container_kind: crate::book_bookmarks::BookContainerKind::ImageFolder,
                            page_identity: crate::book_bookmarks::PageIdentity::RelativePath(
                                "page.jpg".into(),
                            ),
                            page_index_hint: 0,
                            created_at_ms: 1,
                            title: None,
                        },
                    ),
                    item: GridItem::Folder(target.clone()),
                    relative_page_provenance: None,
                    image_meta: None,
                    marker_thumbnail: None,
                    created_at_ms: 1,
                    missing: false,
                };
                assert_eq!(
                    app.open_bookmark_browser_row_with_admission(&ctx, &row),
                    ActionAdmission::Rejected
                );
            }
            _ => unreachable!(),
        }
        app.post_render_main_navigation(&ctx, frame);
        assert_eq!(
            (
                app.items.clone(),
                app.items_generation,
                app.selected,
                app.fullscreen_idx,
                app.fs_nav_locked_gen,
                app.folder_nav_history_snapshot()
            ),
            before,
            "{entrance}"
        );
        assert!(
            Arc::ptr_eq(&app.archive_convert.as_ref().unwrap().cancel, &cancel),
            "{entrance}"
        );
        assert_eq!(
            app.archive_convert.as_ref().unwrap().completion.context(),
            owner
        );
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.folder_nav_pending.is_none());
        assert!(app.folder_pane_open_pending.is_none());
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert!(app.bookmark_open_pending.is_none());
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
    }
}

#[test]
fn section1078_archive_terminal_is_idempotent_and_remote_keeps_sibling_zip() {
    let mut app = setup_app_for_test();
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Error {
        message: "failure".into(),
    };
    assert!(app.cancel_archive_convert_for_navigation("test_cancel"));
    assert!(!app.cancel_archive_convert_for_navigation("test_cancel_twice"));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(!app.document_open_modal_admission_blocked());
    hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().completion =
        ArchiveConvertCompletionPolicy::SiblingZip(app.archive_convert_context_id());
    assert!(!app.cancel_archive_view_open_for_remote_session());
    assert!(app.archive_convert.is_some());
}

#[test]
fn section1078_ask_scanning_waits_for_candidate_and_later_c_retires_it() {
    for format in [ArchiveFormat::SevenZ, ArchiveFormat::Lzh] {
        for later_open in [false, true] {
            let mut app = setup_app_for_test();
            app.settings.archive_file_handling = crate::settings::ArchiveFileHandling::Ask;
            let candidate = app.tmp.path().join("candidate.7z");
            std::fs::write(&candidate, b"controlled classification").unwrap();
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen_owned(
                    candidate,
                    false,
                    OpenRequestOwner::Navigation,
                    StartupListIntent::ExplicitList
                ),
                FolderOpenOutcome::Classifying
            );
            let source = app.tmp.path().join(if format == ArchiveFormat::Lzh {
                "source.lzh"
            } else {
                "source.7z"
            });
            assert!(app.request_archive_convert_owned(
                source,
                format,
                false,
                OpenRequestOwner::Navigation,
                StartupListIntent::ExplicitList
            ));
            let (_tx, rx) = mpsc::channel();
            let state = app.archive_convert.as_mut().unwrap();
            state.rx = rx;
            let cancel = Arc::clone(&state.cancel);
            assert!(matches!(
                state.phase,
                ArchiveConvertPhase::WaitingForModal(_)
            ));
            assert!(!app.document_open_modal_admission_blocked());
            // B's refusal retires the classification candidate. C may win before
            // the next service boundary; a stale A must never become visible.
            app.top_level_grid_view.set_open_path_classification(None);
            if later_open {
                let later_path = app.tmp.path().join("C");
                assert!(app.claim_open_request_owner(&later_path, &OpenRequestOwner::Navigation));
                app.service_archive_convert(&egui::Context::default());
                assert!(cancel.load(Ordering::Relaxed));
                assert!(app.archive_convert.is_none());
            } else {
                app.service_archive_convert(&egui::Context::default());
                assert!(matches!(
                    app.archive_convert.as_ref().unwrap().phase,
                    ArchiveConvertPhase::Scanning
                ));
                assert!(app.document_open_modal_admission_blocked());
                assert!(!cancel.load(Ordering::Relaxed));
            }
        }
    }
}

#[test]
fn section1078_convert_waits_for_existing_password_modal_then_starts_conversion() {
    let mut app = setup_app_for_test();
    hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().suppress_confirm = true;
    let (tx, rx) = mpsc::channel();
    app.archive_convert.as_mut().unwrap().rx = rx;
    app.pdf_password_request =
        Some(PdfPasswordRequest::try_legacy(app.tmp.path().join("B.pdf")).unwrap());
    tx.send(ArchiveConvertMsg::ScanDone(Ok(
        ArchiveScanOutcome::NeedsConversion {
            source: app.tmp.path().join("A.7z"),
            summary: crate::archive_converter::ArchiveImageSummary {
                image_count: 1,
                total_uncompressed_bytes: 1,
                nested_archive_count: 0,
            },
        },
    )))
    .unwrap();
    app.service_archive_convert(&egui::Context::default());
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::WaitingForModal(_)
    ));
    assert!(!app.archive_convert_dialog_visible());
    app.pdf_password_request.take();
    app.service_archive_convert(&egui::Context::default());
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Converting { .. }
    ));
    assert!(app.document_open_modal_admission_blocked());
}

#[test]
fn section1078_hidden_scan_new_dfs_candidate_finishes_before_promotion() {
    let mut app = setup_app_for_test();
    let current = app.tmp.path().join("current");
    std::fs::create_dir(&current).unwrap();
    hidden_rar_scan(&mut app);
    app.start_folder_nav(current, true, FolderNavMode::Grid);
    let (dfs_tx, dfs_rx) = mpsc::channel();
    app.folder_nav_pending
        .as_mut()
        .unwrap()
        .replace_search_receiver_for_test(dfs_rx);
    let (tx, rx) = mpsc::channel();
    app.archive_convert.as_mut().unwrap().rx = rx;
    tx.send(ArchiveConvertMsg::ScanDone(Ok(
        ArchiveScanOutcome::NeedsConversion {
            source: app.tmp.path().join("A.7z"),
            summary: crate::archive_converter::ArchiveImageSummary {
                image_count: 1,
                total_uncompressed_bytes: 1,
                nested_archive_count: 0,
            },
        },
    )))
    .unwrap();
    let ctx = egui::Context::default();
    app.service_archive_convert(&ctx);
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::WaitingForModal(_)
    ));
    dfs_tx
        .send(FolderNavThreadResult {
            target: None,
            hit_image_folder: false,
        })
        .unwrap();
    let result = app.poll_folder_nav().unwrap();
    app.apply_folder_nav_result(&ctx, result);
    app.service_archive_convert(&ctx);
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Confirm { .. }
    ));
}

#[cfg(windows)]
#[test]
fn section1078_archive_modal_preserves_only_latest_activation_after_terminal() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    let latest = app.tmp.path().join("latest");
    for path in [app.tmp.path().join("older"), latest.clone()] {
        std::fs::create_dir(&path).unwrap();
        app.activation_open_path_tx
            .send(crate::single_instance::ActivationOpenPath::received(
                path, None,
            ))
            .unwrap();
    }
    app.poll_activation_open_paths(&ctx);
    assert!(app.startup_open_path_resolve_pending.is_none());
    app.cancel_archive_convert_for_navigation("terminal");
    app.poll_activation_open_paths(&ctx);
    assert_eq!(
        app.startup_open_path_resolve_pending
            .as_ref()
            .unwrap()
            .requested
            .as_path(),
        latest.as_path()
    );
    assert!(app.activation_open_path_rx.try_recv().is_err());
}

#[cfg(windows)]
fn competing_dfs(
    app: &mut App,
    context: ViewerContextId,
    path: &Path,
) -> (
    u64,
    mpsc::Sender<Result<collection_navigation::PhysicalHistoryPreflightPayload, String>>,
) {
    app.with_window_context_for_test(context, |app| {
        let owner = app.capture_folder_nav_request_owner();
        let id = owner.request_id;
        let result = FolderNavResult {
            resolution: FolderNavResolution::Resolved(owner),
            target: Some(FolderNavTarget {
                route: FolderNavRoute::Detached(crate::folder_tree::FolderNavLanding {
                    logical_source: path.to_path_buf(),
                    backing_path: path.to_path_buf(),
                    kind: crate::folder_tree::FolderNavLandingKind::NativeZipPdf,
                    source_kind: crate::folder_tree::FolderNavSourceKind::File,
                }),
                smart_kind: None,
                scanned: FolderNavScanResult::NotNeeded,
            }),
            hit_image_folder: true,
            forward: true,
            mode: FolderNavMode::SiblingGrid,
            queued_steps: 0,
        };
        assert!(app.prepare_competing_folder_navigation(result).is_none());
        let pending = app.folder_nav_pending.as_mut().unwrap();
        assert_eq!(pending.owner.request_id, id);
        let FolderNavWork::PreflightingTarget { preflight, .. } = &mut pending.rx else {
            panic!("accepted target phase")
        };
        let (controlled, tx) =
            collection_navigation::PhysicalHistoryPreflight::controlled_for_test();
        *preflight = controlled;
        (id, tx)
    })
}

#[cfg(windows)]
#[test]
fn section1078_accepted_sibling_modal_refusal_keeps_both_displays_and_archive_owner() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let sibling = app.build_window_context_for_test(1078, |app| {
        app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        app.items = vec![GridItem::Image(PathBuf::from("C:/shown.jpg"))];
        app.fullscreen_idx = Some(0);
    });
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    let root_rows = app.items.clone();
    let root_generation = app.items_generation;
    let (_, tx) = competing_dfs(&mut app, sibling, Path::new("C:/next.pdf"));
    tx.send(Ok(
        collection_navigation::PhysicalHistoryPreflightPayload::PdfPasswordRequired,
    ))
    .unwrap();
    app.with_window_context_for_test(sibling, |app| {
        let result = app.poll_folder_nav().unwrap();
        app.apply_folder_nav_result(&ctx, result);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.pdf_password_request.is_none());
    });
    assert!(!cancel.load(Ordering::Relaxed));
    assert_eq!(app.items, root_rows);
    assert_eq!(app.items_generation, root_generation);
}

#[cfg(windows)]
#[test]
fn section1078_ready_rechecks_freed_modal_slot_and_reuses_readable_payload() {
    use collection_navigation::PhysicalHistoryPreflightPayload as Payload;
    for password in [true, false] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let sibling = app.build_window_context_for_test(1079, |app| {
            app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            app.items = vec![GridItem::Image(PathBuf::from("C:/shown.jpg"))];
            app.current_folder = Some(PathBuf::from("C:/shown"));
        });
        hidden_rar_scan(&mut app);
        app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        };
        let path = if password {
            PathBuf::from("C:/prepared.pdf")
        } else {
            PathBuf::from("C:/missing-prepared.zip")
        };
        let (id, tx) = competing_dfs(&mut app, sibling, &path);
        app.cancel_archive_convert_for_navigation("A_finished_during_B_preflight");
        let payload = if password {
            Payload::PdfPasswordRequired
        } else {
            Payload::Zip(crate::zip_loader::PreparedZipEnumeration::prepare(
                path.clone(),
                crate::zip_loader::ZipEnumeration {
                    entries: vec![crate::zip_loader::ZipImageEntry {
                        entry_name: "prepared.jpg".into(),
                        uncompressed_size: 1,
                        mtime: 0,
                        container_ancestry: Vec::new(),
                    }],
                    has_foreign_archives: false,
                    legacy_renames: Vec::new(),
                },
                app.settings.file_type_visibility.clone(),
            ))
        };
        tx.send(Ok(payload)).unwrap();
        let main_generation = app.items_generation;
        app.with_window_context_for_test(sibling, |app| {
            let result = app.poll_folder_nav().unwrap();
            assert_eq!(result.resolution.owner().request_id, id);
            app.apply_folder_nav_result(&ctx, result);
            if password {
                assert!(matches!(
                    app.pdf_password_request
                        .as_ref()
                        .map(|request| &request.owner),
                    Some(PdfPasswordRequestOwner::Direct(_))
                ));
                assert_eq!(app.current_folder.as_deref(), Some(Path::new("C:/shown")));
            } else {
                assert_eq!(app.current_folder.as_ref(), Some(&path));
                assert!(
                    app.zip_enumerate_pending.is_none(),
                    "prepared rows must not enumerate the missing backing"
                );
                assert!(app.items.iter().any(|item| item.name() == "prepared.jpg"));
            }
        });
        assert_eq!(app.items_generation, main_generation);
    }
}

#[cfg(windows)]
#[test]
fn section1078_new_open_retires_only_the_owned_preflighting_dfs() {
    let mut app = setup_app_for_test();
    let sibling = app.build_window_context_for_test(1080, |app| {
        app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
    });
    hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    let (_, tx) = competing_dfs(&mut app, sibling, Path::new("C:/late.pdf"));
    app.cancel_archive_convert_for_navigation("archive_finished");
    app.with_window_context_for_test(sibling, |app| {
        let cancel = Arc::clone(&app.folder_nav_pending.as_ref().unwrap().owner.cancel);
        app.retire_book_deferred_open();
        assert!(app.folder_nav_pending.is_none());
        assert!(cancel.load(Ordering::Relaxed));
    });
    assert!(
        tx.send(Ok(
            collection_navigation::PhysicalHistoryPreflightPayload::PdfPasswordRequired
        ))
        .is_err()
    );
}

#[cfg(windows)]
#[test]
fn section1078_native_convert_progress_retires_only_its_own_presentation() {
    let mut app = setup_app_for_test();
    app.items = vec![GridItem::Video(PathBuf::from("C:/metadata-only.mp4"))];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().suppress_confirm = true;
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    app.fs_nav_locked_gen = Some(app.items_generation);
    assert!(app.attach_archive_convert_deferred_fullscreen(
        false,
        false,
        HistoryTrigger::UserChosen
    ));
    assert!(app.native_video_fullscreen_active_for_main_backdrop());
    app.prepare_archive_convert_dialog_presentation();
    assert!(app.fullscreen_idx.is_none());
    assert!(
        app.archive_convert
            .as_ref()
            .unwrap()
            .deferred_fullscreen
            .is_some()
    );
    assert_eq!(
        app.archive_convert_dialog_viewport(),
        Some(egui::ViewportId::ROOT)
    );
    assert!(!cancel.load(Ordering::Relaxed));
    app.cancel_archive_convert_for_navigation("first_case_finished");

    app.items = vec![GridItem::Video(PathBuf::from(
        "C:/sibling-metadata-only.mp4",
    ))];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    let sibling = app.build_window_context_for_test(1081, |app| {
        app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
    });
    app.with_window_context_for_test(sibling, |app| {
        hidden_rar_scan(app);
        app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        };
    });
    app.prepare_archive_convert_dialog_presentation();
    assert_eq!(app.fullscreen_idx, Some(0));
    assert!(app.native_video_fullscreen_active_for_main_backdrop());
    assert_eq!(
        app.archive_convert_dialog_viewport(),
        Some(App::detached_image_window_viewport_id(1081))
    );
}

#[cfg(windows)]
#[test]
fn section1078_main_owner_viewport_query_from_sibling_is_read_only() {
    let mut app = setup_app_for_test();
    app.items = vec![GridItem::Image(PathBuf::from("C:/main.jpg"))];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    hidden_rar_scan(&mut app);
    let expected = app.archive_convert_dialog_viewport();
    assert_ne!(expected, Some(egui::ViewportId::ROOT));
    let sibling = app.build_window_context_for_test(1082, |app| {
        app.items = vec![GridItem::Image(PathBuf::from("C:/sibling.jpg"))];
        app.fs_nav_locked_gen = Some(app.items_generation);
    });
    app.with_window_context_for_test(sibling, |app| {
        let before = (
            app.items.clone(),
            app.items_generation,
            app.fs_nav_locked_gen,
        );
        assert_eq!(app.archive_convert_dialog_viewport(), expected);
        assert_eq!(
            (
                app.items.clone(),
                app.items_generation,
                app.fs_nav_locked_gen
            ),
            before
        );
    });
}

#[cfg(windows)]
#[test]
fn section1078_detached_response_wait_never_foregrounds_main() {
    use crate::app::external_open::MainReturn;
    use crate::app::external_view_dialog::test_effects::Scope;
    for state in [MainReturn::Tray, MainReturn::Minimize, MainReturn::Keep] {
        for password in [true, false] {
            let mut app = setup_app_for_test();
            app.window_visible = state != MainReturn::Tray;
            let owner = app.build_window_context_for_test(1084, |app| {
                app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
                app.viewer_presentation = ViewerPresentation::DetachedWindow;
            });
            let (tx, rx) = mpsc::channel();
            app.with_window_context_for_test(owner, |app| {
                hidden_rar_scan(app);
                app.archive_convert.as_mut().unwrap().rx = rx;
            });
            let outcome = if password {
                Err(crate::archive_converter::ConvertError::PasswordRequired)
            } else {
                Ok(ArchiveScanOutcome::NeedsConversion {
                    source: app.tmp.path().join("A.7z"),
                    summary: crate::archive_converter::ArchiveImageSummary {
                        image_count: 1,
                        total_uncompressed_bytes: 1,
                        nested_archive_count: 0,
                    },
                })
            };
            tx.send(ArchiveConvertMsg::ScanDone(outcome)).unwrap();
            let effects = Scope::new();
            let ctx = egui::Context::default();
            let mut raw = egui::RawInput::default();
            raw.viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .minimized = Some(state == MainReturn::Minimize);
            ctx.run_pass(raw, |ctx| app.render_update_before_frame(ctx))
                .drop_without_applying_deltas();
            assert!(effects.take().is_empty());
            assert_eq!(app.window_visible, state != MainReturn::Tray);
            assert_eq!(
                app.archive_convert.as_ref().unwrap().completion.context(),
                owner
            );
            assert!(app.archive_convert_dialog_visible());
        }
    }
}

#[cfg(windows)]
#[test]
fn section1078_smart_and_subfolder_open_modals_hold_detached_archive_promotion() {
    for smart in [true, false] {
        let mut app = setup_app_for_test();
        let root = app.tmp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let owner = app.build_window_context_for_test(1083, |app| {
            app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        });
        let (tx, rx) = mpsc::channel();
        app.with_window_context_for_test(owner, |app| {
            hidden_rar_scan(app);
            app.archive_convert.as_mut().unwrap().rx = rx;
        });
        let request_id = if smart {
            let mut definition = crate::settings::SmartFolderDefinition::new("pending root");
            definition.rules.push(crate::settings::SmartFolderRule::new(
                root.clone(),
                true,
                Default::default(),
            ));
            let id = definition.id;
            app.settings.smart_folders.push(definition);
            app.open_smart_folder_staged(id, false);
            assert!(app.staged_smart_root_modal_visible());
            Some((id, app.smart_folder_transition_sequence))
        } else {
            app.start_subfolder_expansion_scan_roots(root.clone(), vec![root]);
            assert!(app.subfolder_expansion_pending.is_some());
            None
        };
        tx.send(ArchiveConvertMsg::ScanDone(Ok(
            ArchiveScanOutcome::NeedsConversion {
                source: app.tmp.path().join("A.7z"),
                summary: crate::archive_converter::ArchiveImageSummary {
                    image_count: 1,
                    total_uncompressed_bytes: 1,
                    nested_archive_count: 0,
                },
            },
        )))
        .unwrap();
        let ctx = egui::Context::default();
        app.service_archive_convert(&ctx);
        assert!(matches!(
            app.archive_convert.as_ref().unwrap().phase,
            ArchiveConvertPhase::WaitingForModal(_)
        ));
        if let Some((definition_id, id)) = request_id {
            assert!(app.smart_folder_transition.is_some());
            assert!(app.staged_smart_root_modal_visible());
            assert_eq!(app.smart_folder_transition_sequence, id);
            assert!(matches!(
                app.smart_folder_request_status(definition_id, id),
                smart_folder::SmartFolderRequestStatus::Pending
            ));
            assert!(app.cancel_staged_smart_root_modal_request(id));
            assert!(matches!(
                app.smart_folder_request_status(definition_id, id),
                smart_folder::SmartFolderRequestStatus::Retired
            ));
        } else {
            assert!(app.subfolder_expansion_pending.is_some());
            app.cancel_subfolder_expansion_pending();
        }
        app.service_archive_convert(&ctx);
        assert!(matches!(
            app.archive_convert.as_ref().unwrap().phase,
            ArchiveConvertPhase::Confirm { .. }
        ));
    }
}

#[cfg(windows)]
#[test]
fn section1078_visible_sibling_modal_rejects_slideshow_before_any_route_side_effect() {
    use crate::app::top_level_grid_view::{SmartFolderViewState, TopLevelGridSurface};
    for route in ["physical", "zip", "snapshot", "collection", "smart"] {
        for entrance in ["timer", "next_folder"] {
            let mut app = setup_app_for_test();
            let ctx = egui::Context::default();
            // Observe the timer's actual scheduling output after egui's cold pass settles.
            for _ in 0..2 {
                ctx.run_pass(Default::default(), |_| {})
                    .drop_without_applying_deltas();
            }
            let shown = app.tmp.path().join("shown");
            std::fs::create_dir(&shown).unwrap();
            let page = shown.join("shown.jpg");
            std::fs::write(&page, b"disposable image metadata fixture").unwrap();
            let book = shown.join("shown.zip");
            let (tx, rx) = mpsc::channel();
            let sibling = app.build_window_context_for_test(12078, |owner| {
                owner.navigation_scope = ViewerNavigationScope::DetachedPhysical;
                owner.settings.detached_viewer_enabled = false;
                owner.settings.detached_viewer_open_images_in_window = false;
                owner.settings.slideshow_end_action =
                    crate::settings::SlideshowEndAction::NextFolder;
                owner.current_folder = Some(shown.clone());
                owner.items = vec![GridItem::Image(page.clone())];
                owner.visible_indices = vec![0];
                owner.thumbnails = vec![ThumbnailState::Failed];
                owner.image_metas = vec![None];
                if route == "zip" {
                    let tree = crate::zip_tree::ZipTree::build(
                        book.clone(),
                        ["shown.jpg", "child/next.jpg"]
                            .map(|name| crate::zip_loader::ZipImageEntry {
                                entry_name: name.into(),
                                uncompressed_size: 1,
                                mtime: 0,
                                container_ancestry: Vec::new(),
                            })
                            .to_vec(),
                    );
                    owner.zip_nav = Some(crate::zip_tree::ZipNavState::new(Arc::new(tree)));
                    owner.current_folder = Some(book.clone());
                    owner.items = vec![GridItem::ZipImage {
                        zip_path: book.clone(),
                        entry_name: "shown.jpg".into(),
                    }];
                } else if route == "snapshot" {
                    owner.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
                    assert!(owner.is_snapshot_active());
                } else if route == "collection" {
                    tests::install_collection_item_for_detached_plan(
                        owner,
                        &page,
                        crate::collection_store::CollectionResolvedKind::Image,
                    );
                    owner.navigation_scope = ViewerNavigationScope::CollectionRoot;
                    assert!(owner.collection_outer_fullscreen_navigation_available(0));
                } else if route == "smart" {
                    owner.navigation_scope = ViewerNavigationScope::Main;
                    owner
                        .top_level_grid_view
                        .replace_surface(TopLevelGridSurface::SmartFolder(
                            SmartFolderViewState::root(uuid::Uuid::new_v4(), Vec::new()),
                        ));
                    assert!(owner.top_level_grid_view.smart_folder().is_some());
                }
                owner.fullscreen_idx = Some(0);
                owner.selected = Some(0);
                owner.slideshow_playing = true;
                owner.slideshow_anchor_idx = Some(0);
                owner.slideshow_next_at = std::time::Instant::now();
                owner.folder_nav_pending = Some(FolderNavPending {
                    owner: owner.capture_folder_nav_request_owner(),
                    rx: rx.into(),
                    forward: true,
                    mode: FolderNavMode::Grid,
                });
                owner.pending_folder_nav_steps = 2;
                owner.pending_folder_nav_mode = FolderNavMode::Grid;
                assert!(!owner.fs_nav_is_locked());
            });
            let cancel = hidden_rar_scan(&mut app);
            app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
                progress: Arc::new(ArchiveConvertProgressShared::new()),
            };
            let root_rows = app.items.clone();
            app.with_window_context_for_test(sibling, |owner| {
                let old_request = owner.folder_nav_pending.as_ref().unwrap();
                let request_id = old_request.owner.request_id;
                let request_cancel = Arc::clone(&old_request.cancel);
                let before = (
                    owner.items.clone(),
                    owner.items_generation,
                    owner.fullscreen_idx,
                    owner.selected,
                    owner.fs_nav_locked_gen,
                    owner.slideshow_playing,
                    owner.slideshow_anchor_idx,
                    owner.slideshow_next_at,
                    owner.top_level_grid_view.generation(),
                );
                let prefix = owner.zip_nav.as_ref().map(|nav| nav.current_raw().to_vec());
                assert!(owner.fs_holdover_tex.is_none());
                if entrance == "timer" {
                    let output = ctx.run_pass(Default::default(), |ctx| {
                        owner.handle_fs_navigation(
                            ctx,
                            false,
                            false,
                            None,
                            None,
                            None,
                            crate::ui_fullscreen::FsPageNav::None,
                            None,
                            0,
                        );
                    });
                    assert!(
                        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                            > std::time::Duration::ZERO,
                        "{route}/{entrance}: refused timer must not spin"
                    );
                    output.drop_without_applying_deltas();
                } else {
                    // Refusal is handled. false would loop the current book at the caller.
                    assert!(owner.try_start_slideshow_next_folder(&ctx, 0));
                }
                assert_eq!(
                    (
                        owner.items.clone(),
                        owner.items_generation,
                        owner.fullscreen_idx,
                        owner.selected,
                        owner.fs_nav_locked_gen,
                        owner.slideshow_playing,
                        owner.slideshow_anchor_idx,
                        owner.slideshow_next_at,
                        owner.top_level_grid_view.generation()
                    ),
                    before,
                    "{route}/{entrance}"
                );
                assert_eq!(
                    owner.zip_nav.as_ref().map(|nav| nav.current_raw().to_vec()),
                    prefix
                );
                assert!(owner.fs_holdover_tex.is_none(), "{route}/{entrance}");
                assert_eq!(
                    owner.folder_nav_pending.as_ref().unwrap().owner.request_id,
                    request_id
                );
                assert!(!request_cancel.load(Ordering::Relaxed));
                assert_eq!(owner.pending_folder_nav_steps, 2);
                assert!(matches!(owner.pending_folder_nav_mode, FolderNavMode::Grid));
                assert!(!owner.top_level_grid_view.collection_navigation_pending());
                assert!(owner.smart_folder_transition.is_none());
            });
            assert_eq!(app.items, root_rows);
            assert!(!cancel.load(Ordering::Relaxed));
            drop(tx);
        }
    }
}

#[cfg(windows)]
#[test]
fn section1078_visible_modal_rejects_media_eof_before_dedup_or_resolver_replacement() {
    for kind in ["video", "audio_mode", "music", "manual", "resolver"] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let source = app
            .tmp
            .path()
            .join(if kind == "music" { "a.mp3" } else { "a.mp4" });
        let sibling = app.build_window_context_for_test(13078, |owner| {
            owner.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            owner.items = vec![if kind == "music" {
                GridItem::Audio(source.clone())
            } else {
                GridItem::Video(source.clone())
            }];
            owner.fullscreen_idx = Some(0);
            owner.visible_indices = vec![0];
            owner.video_continuous_mode = crate::video::VideoContinuousMode::ContinuousLoop;
            if kind == "audio_mode" {
                owner.video_audio_mode = Some(0);
            }
            owner.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                        source, 3.0,
                    )),
                    load_seq: 0,
                },
            );
        });
        let cancel = hidden_rar_scan(&mut app);
        app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        };
        app.with_window_context_for_test(sibling, |owner| {
            let (request_tx, requests) = mpsc::channel();
            let (_response_tx, result_rx) = mpsc::channel();
            owner.media_navigation_resolver = Some(MediaNavigationResolver {
                request_tx,
                result_rx,
                next_request_id: 78,
            });
            owner.media_navigation_pending = Some(MediaNavigationPending {
                request_id: 77,
                items_generation: owner.items_generation,
                input_seq: owner.input_seq,
                owner_window_id: owner.current_media_navigation_owner(),
                fullscreen_idx: owner.fullscreen_idx,
                source: "accepted-before-modal",
                action: MediaNavigationAction::Manual {
                    fs_idx: 0,
                    delta: 1,
                    landing: ManualMediaNavigationLanding::Fullscreen,
                },
                started_at: std::time::Instant::now(),
            });
            owner.video_continuous_last_eof = Some((9, 99));
            let serial = match owner.fs_cache.get(&0).unwrap() {
                FsCacheEntry::Video { player, .. } => player.current_seek_serial(),
                _ => unreachable!(),
            };
            match kind {
                "video" => owner.handle_video_continuous_eof(&ctx, 0, serial),
                "audio_mode" => owner.handle_video_audio_mode_continuous_eof(&ctx, 0, serial),
                "music" => owner.handle_music_continuous_eof(&ctx, 0, serial),
                "manual" => owner.start_manual_media_navigation(
                    &ctx,
                    &[0],
                    0,
                    1,
                    true,
                    "manual-modal",
                    ManualMediaNavigationLanding::Fullscreen,
                ),
                "resolver" => owner.start_media_navigation_candidate_resolution(
                    &ctx,
                    Vec::new(),
                    1,
                    "resolver-modal",
                    MediaNavigationAction::Manual {
                        fs_idx: 0,
                        delta: 1,
                        landing: ManualMediaNavigationLanding::Fullscreen,
                    },
                ),
                _ => unreachable!(),
            }
            assert_eq!(owner.video_continuous_last_eof, Some((9, 99)), "{kind}");
            assert_eq!(
                owner.media_navigation_pending.as_ref().unwrap().request_id,
                77,
                "{kind}"
            );
            assert_eq!(
                owner
                    .media_navigation_resolver
                    .as_ref()
                    .unwrap()
                    .next_request_id,
                78
            );
            assert!(matches!(
                requests.try_recv(),
                Err(mpsc::TryRecvError::Empty)
            ));
            assert_eq!(owner.fullscreen_idx, Some(0));
            assert!(owner.fs_cache.contains_key(&0));
        });
        assert!(!cancel.load(Ordering::Relaxed));
    }
}

#[cfg(windows)]
#[test]
fn section1078_visible_modal_keeps_accepted_media_result_and_queued_dfs_continuations() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let shown = app.tmp.path().join("accepted-shown");
    std::fs::create_dir(&shown).unwrap();
    let sibling = app.build_window_context_for_test(14078, |owner| {
        owner.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        owner.current_folder = Some(shown.clone());
        owner.items = vec![GridItem::Audio(shown.join("a.mp3"))];
        owner.visible_indices = vec![0];
        owner.fullscreen_idx = Some(0);
        owner.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                    shown.join("a.mp3"),
                    3.0,
                )),
                load_seq: 0,
            },
        );
    });
    let response_tx = app.with_window_context_for_test(sibling, |owner| {
        let (request_tx, _requests) = mpsc::channel();
        let (response_tx, result_rx) = mpsc::channel();
        let (serial, identity) = match owner.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => {
                (player.current_seek_serial(), player.media_identity())
            }
            _ => unreachable!(),
        };
        owner.video_continuous_last_eof = Some((0, serial));
        owner.media_navigation_resolver = Some(MediaNavigationResolver {
            request_tx,
            result_rx,
            next_request_id: 2,
        });
        owner.media_navigation_pending = Some(MediaNavigationPending {
            request_id: 1,
            items_generation: owner.items_generation,
            input_seq: owner.input_seq,
            owner_window_id: owner.current_media_navigation_owner(),
            fullscreen_idx: Some(0),
            source: "accepted-eof",
            action: MediaNavigationAction::MusicContinuousEof {
                fs_idx: 0,
                seek_serial: serial,
                player_identity: identity,
            },
            started_at: std::time::Instant::now(),
        });
        response_tx
    });
    let queued = PhysicalHistoryDfsContinuation {
        queued_steps: 2,
        mode: FolderNavMode::Grid,
        history_trigger: HistoryTrigger::AutoAdvance,
        restore_video_tile: false,
        resume_slideshow: false,
        fullscreen: false,
        target: None,
    };
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    app.with_window_context_for_test(sibling, |owner| {
        let previous_seek = match owner.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => {
                assert!(!player.intent_playing());
                player.current_seek_serial()
            }
            _ => unreachable!(),
        };
        response_tx
            .send(MediaNavigationResolverResponse {
                request_id: 1,
                result: MediaNavigationResolveResult {
                    target_idx: Some(0),
                    missing: Vec::new(),
                },
            })
            .unwrap();
        owner.poll_media_navigation_pending(&ctx);
        assert!(owner.media_navigation_pending.is_none());
        assert_eq!(owner.fullscreen_idx, Some(0));
        assert!(owner.fs_cache.contains_key(&0));
        match owner.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => {
                assert_ne!(player.current_seek_serial(), previous_seek);
                assert!(
                    player.intent_playing(),
                    "accepted EOF resumes its existing player"
                );
            }
            _ => unreachable!(),
        }
        // These steps were already owned by the completed traversal, not new key presses.
        owner.finish_main_list_after_hydration(MainListAfterHydration::Dfs {
            continuation: queued,
            ctx: ctx.clone(),
        });
        assert!(owner.folder_nav_pending.is_some());
        assert_eq!(owner.pending_folder_nav_steps, 1);
    });
    assert!(!cancel.load(Ordering::Relaxed));
}

#[cfg(windows)]
#[test]
fn section1078_hidden_book_continuation_keeps_authority_and_rejects_a_replaced_source() {
    use book_composition_permission::{BookDfsAdmission, BookDfsContinuation};
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let shown = app.tmp.path().join("accepted-book");
    std::fs::create_dir(&shown).unwrap();
    let sibling = app.build_window_context_for_test(15078, |owner| {
        owner.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        owner.current_folder = Some(shown.clone());
        owner.items = vec![GridItem::Image(shown.join("page.jpg"))];
        owner.fullscreen_idx = Some(0);
    });
    let accepted = app.with_window_context_for_test(sibling, |owner| {
        owner.accepted_book_dfs_continuation(BookDfsContinuation::Slideshow)
    });
    assert!(!BookDfsAdmission::Accepted(accepted.clone()).allows(&app));
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    app.with_window_context_for_test(sibling, |owner| {
        let stale = accepted.clone();
        assert!(BookDfsAdmission::Accepted(accepted.clone()).allows(owner));
        owner.continue_book_zip_dfs_after_hidden(&ctx, accepted);
        assert!(
            owner.folder_nav_pending.is_some(),
            "same accepted request may reach outer DFS"
        );
        owner.cancel_pending_folder_nav();
        owner.retire_book_presentation_permission();
        let replacement = owner.accepted_book_dfs_continuation(BookDfsContinuation::Slideshow);
        assert_ne!(
            replacement, stale,
            "permission lifetime is part of owner identity"
        );
        assert!(!BookDfsAdmission::Accepted(stale.clone()).allows(owner));
        owner.continue_book_zip_dfs_after_hidden(&ctx, stale);
        assert!(owner.folder_nav_pending.is_none());
        assert!(owner.fs_holdover_tex.is_none());
    });
    assert!(!cancel.load(Ordering::Relaxed));
}

#[test]
fn section1078_visible_modal_retains_pending_reload_before_consumption() {
    let mut app = setup_app_for_test();
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    app.current_folder = Some(app.tmp.path().join("shown"));
    app.pending_reload = true;
    let rows = app.items.clone();
    app.poll_pending_reload(&egui::Context::default());
    assert!(app.pending_reload);
    assert_eq!(app.items, rows);
    assert!(!cancel.load(Ordering::Relaxed));
}

#[cfg(windows)]
#[test]
fn section1078_hidden_dfs_continuation_rejects_new_snapshot_target_before_holdover() {
    use book_composition_permission::BookDfsContinuation;
    for continuation in [
        BookDfsContinuation::Slideshow,
        BookDfsContinuation::Navigation { forward: true },
    ] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let shown = app.tmp.path().join("snapshot-hidden-book");
        std::fs::create_dir(&shown).unwrap();
        let sibling = app.build_window_context_for_test(16078, |owner| {
            owner.navigation_scope = ViewerNavigationScope::Main;
            owner.current_folder = Some(shown.clone());
            owner.items = vec![
                GridItem::Image(shown.join("a.jpg")),
                GridItem::Image(shown.join("b.jpg")),
            ];
            owner.visible_indices = vec![0, 1];
            owner.thumbnails = vec![ThumbnailState::Failed; 2];
            owner.image_metas = vec![None; 2];
            owner.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
            assert!(owner.is_snapshot_active());
            owner.fullscreen_idx = Some(0);
            owner.slideshow_playing = true;
            owner.slideshow_anchor_idx = Some(0);
        });
        let accepted = app.with_window_context_for_test(sibling, |owner| {
            owner.accepted_book_dfs_continuation(continuation)
        });
        let cancel = hidden_rar_scan(&mut app);
        app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        };
        app.with_window_context_for_test(sibling, |owner| {
            let before = (
                owner.items.clone(),
                owner.items_generation,
                owner.fullscreen_idx,
                owner.selected,
                owner.slideshow_playing,
                owner.slideshow_anchor_idx,
            );
            assert!(owner.fs_holdover_tex.is_none());
            owner.continue_book_zip_dfs_after_hidden(&ctx, accepted);
            assert_eq!(
                (
                    owner.items.clone(),
                    owner.items_generation,
                    owner.fullscreen_idx,
                    owner.selected,
                    owner.slideshow_playing,
                    owner.slideshow_anchor_idx
                ),
                before
            );
            assert!(owner.fs_holdover_tex.is_none());
            assert!(owner.fs_nav_locked_gen.is_none());
            assert!(owner.folder_nav_pending.is_none());
            assert!(owner.folder_pane_open_pending.is_none());
            assert!(
                owner
                    .top_level_grid_view
                    .open_path_classification()
                    .is_none()
            );
            assert!(
                owner
                    .top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
            );
        });
        assert!(!cancel.load(Ordering::Relaxed));
    }
}

#[cfg(windows)]
#[test]
fn section1078_snapshot_modal_refusal_finishes_only_caller_holdover_and_reschedules_once() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let shown = app.tmp.path().join("snapshot-held-page.jpg");
    app.items = vec![GridItem::Image(shown.clone())];
    app.visible_indices = vec![0];
    app.thumbnails = vec![ThumbnailState::Failed];
    app.image_metas = vec![None];
    app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
    app.fullscreen_idx = Some(0);
    app.slideshow_playing = true;
    app.slideshow_anchor_idx = Some(0);
    crate::app::source_texture_test_support::seed(&mut app, &ctx, 0);
    let modal_owner = app.build_window_context_for_test(107841, |owner| {
        owner.items = vec![GridItem::Image(PathBuf::from("C:/modal-owner.jpg"))];
        owner.fullscreen_idx = Some(0);
        crate::app::source_texture_test_support::seed(owner, &ctx, 0);
        owner.capture_fs_nav_holdover(0);
    });
    let cancel = hidden_rar_scan(&mut app);
    let state = app.archive_convert.as_mut().unwrap();
    state.allow_direct_read = false;
    state.suppress_confirm = false;
    state.completion = ArchiveConvertCompletionPolicy::Navigation(modal_owner);
    state.phase = ArchiveConvertPhase::Confirm {
        summary: crate::archive_converter::ArchiveImageSummary {
            image_count: 1,
            total_uncompressed_bytes: 1,
            nested_archive_count: 0,
        },
    };
    assert!(app.is_snapshot_active());
    assert_ne!(modal_owner, app.archive_convert_context_id());
    let before = (app.items.clone(), app.items_generation, app.fullscreen_idx);
    let expired = std::time::Instant::now();
    app.slideshow_next_at = expired;
    app.capture_fs_nav_holdover(0);
    assert!(app.fs_holdover_tex.is_some());
    assert!(app.fs_nav_is_locked());
    assert!(app.snapshot_advance_for_slideshow(&ctx, true));
    assert!(app.fs_holdover_tex.is_none());
    assert!(!app.fs_nav_is_locked());
    assert!(app.slideshow_playing);
    assert!(app.slideshow_next_at > expired);
    assert_eq!(
        (app.items.clone(), app.items_generation, app.fullscreen_idx),
        before
    );
    assert!(!app.folder_nav_in_flight());
    assert!(app.folder_pane_open_pending.is_none());
    let deadline = app.slideshow_next_at;
    for _ in 0..3 {
        ctx.run_pass(Default::default(), |_| {})
            .drop_without_applying_deltas();
    }
    for _ in 0..3 {
        let output = ctx.run_pass(Default::default(), |ctx| {
            app.handle_fs_navigation(
                ctx,
                false,
                false,
                None,
                None,
                None,
                crate::ui_fullscreen::FsPageNav::None,
                None,
                0,
            );
        });
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                > std::time::Duration::ZERO
        );
        output.drop_without_applying_deltas();
        assert_eq!(app.slideshow_next_at, deadline);
        assert_eq!(
            (app.items.clone(), app.items_generation, app.fullscreen_idx),
            before
        );
    }
    app.with_window_context_for_test(modal_owner, |owner| {
        assert!(owner.fs_holdover_tex.is_some());
        assert!(owner.fs_nav_is_locked());
        assert_eq!(owner.fullscreen_idx, Some(0));
    });
    assert!(!cancel.load(Ordering::Relaxed));
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Confirm { .. }
    ));
}
