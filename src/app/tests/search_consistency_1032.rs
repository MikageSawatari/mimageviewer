//! Field handlers share one synthetic quiet clock on both search surfaces.
use super::*;
use crate::app::{
    AppTestEnvForTest, FavSearchPending, IndexerInit, PhysicalHistoryIntent, StartupListIntent,
    ViewerPresentation,
};
use crate::search_input_quiet::SearchInputQuietReservation;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

fn fixture(kind: Kind, pinned: bool) -> (AppTestEnvForTest, egui::Context) {
    let mut app = crate::app::setup_app_for_test();
    app.indexer_init = IndexerInit::Unavailable;
    app.settings.show_toolbar_search_container = pinned;
    app.settings.show_toolbar_search_metadata = pinned;
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    app.open_search_shortcut(&ctx, kind);
    frame(&mut app, &ctx, kind, pinned, 0.0, vec![]);
    (app, ctx)
}

fn frame(
    app: &mut App,
    ctx: &egui::Context,
    kind: Kind,
    pinned: bool,
    time: f64,
    events: Vec<egui::Event>,
) {
    ctx.begin_pass(egui::RawInput {
        time: Some(time),
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 700.0),
        )),
        ..Default::default()
    });
    app.update_ime_state(ctx);
    ctx.root_ui(|root| {
        if pinned {
            egui::CentralPanel::default().show(root, |ui| {
                let response = app.draw_pinned_search_section(ui, kind);
                app.handle_pinned_search_actions(ctx, response.inner.actions);
            });
        } else {
            match kind {
                Kind::Container => app.render_favsearch_bar(root),
                Kind::Metadata => app.render_global_search_bar(root),
                _ => unreachable!(),
            }
        }
    });
    app.record_search_input_focus(ctx);
    app.poll_search_input_quiet_after_actions(ctx);
    ctx.end_pass().drop_without_applying_deltas();
}

fn quiet(app: &App, kind: Kind) -> Option<SearchInputQuietReservation> {
    match kind {
        Kind::Container => app.favsearch.input_quiet,
        _ => app.global_search.input_quiet,
    }
}

fn executed(app: &App, kind: Kind) -> &str {
    match kind {
        Kind::Container => &app.favsearch.last_executed,
        _ => &app.global_search.last_executed,
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// Real toolbar -> search-bar -> navigation -> quiet-poll order, with a synthetic
/// clock and actual pointer events. Jobs are observed at the production start hooks.
struct ToolbarFrames {
    app: AppTestEnvForTest,
    ctx: egui::Context,
    kind: Kind,
    nodes: Vec<(egui::accesskit::NodeId, egui::accesskit::Node)>,
}

impl ToolbarFrames {
    fn new(kind: Kind) -> Self {
        use crate::app::top_level_grid_view::{TopLevelGridSurface, TopLevelSearchView};
        use crate::settings::{SortOrder, ToolbarSectionDisplay, ToolbarSectionId};

        let (mut app, ctx) = fixture(kind, true);
        app.settings.show_toolbar_search_container = kind == Kind::Container;
        app.settings.show_toolbar_search_metadata = kind == Kind::Metadata;
        app.settings.show_toolbar_search_local = false;
        app.settings.show_toolbar_search_everything = false;
        app.settings.show_toolbar_folder_tree_button = false;
        app.settings.show_toolbar_effetune = false;
        app.settings.show_toolbar_bookshelf = false;
        app.settings.show_toolbar_collections = false;
        app.settings.show_toolbar_cols = false;
        app.settings.show_toolbar_aspect = false;
        app.settings.show_toolbar_drives = false;
        app.settings.show_toolbar_favorites = false;
        app.settings.show_toolbar_smart_folders = false;
        app.settings.show_toolbar_rating = false;
        app.settings.show_toolbar_facet_filter = false;
        app.settings.show_toolbar_tags = false;
        app.settings.show_toolbar_vst3 = false;
        app.settings.show_toolbar_folder = false;
        app.settings.show_toolbar_sort = true;
        app.settings.sort_order = SortOrder::FileName;
        app.settings.toolbar_sort_items = vec![SortOrder::FileName];
        app.settings.toolbar_sort_display = ToolbarSectionDisplay::Buttons;
        app.settings.toolbar_section_order = vec![
            ToolbarSectionId::SearchContainer,
            ToolbarSectionId::SearchMetadata,
            ToolbarSectionId::Sort,
        ];

        // S needs a real DB to reach its Started hook. G needs a Ready manager;
        // no supervisor/real-library scan is required to observe request admission.
        let root = app.tmp.path().join("quiet-action-favorite");
        std::fs::create_dir_all(&root).unwrap();
        let mut favorite =
            crate::settings::FavoriteEntry::new("予約試験のお気に入り".into(), root.clone());
        favorite.auto_index_structure = true;
        favorite.auto_index_metadata = true;
        app.settings.favorites = vec![favorite];
        let db = crate::search_index_db::SearchIndexDb::open_at(
            &app.tmp.path().join("quiet-action-index.db"),
        )
        .unwrap();
        db.upsert_children(&root, &root, &[]).unwrap();
        app.search_index_db = Some(Arc::new(db));
        if kind == Kind::Metadata {
            let data = app.tmp.path().join("quiet-action-metadata");
            app.indexer_init = IndexerInit::Ready(
                crate::indexer_manager::IndexerManager::new_at(
                    &data,
                    &[],
                    crate::settings::IndexerSpeedProfile::default(),
                    Arc::clone(&app.activity_gate),
                    Vec::new(),
                )
                .unwrap(),
            );
        }
        // Model a retained search root, so the toolbar's real refresh control
        // routes to that search rather than reloading the previous physical list.
        app.top_level_grid_view
            .replace_surface(TopLevelGridSurface::Search(if kind == Kind::Container {
                TopLevelSearchView::Favorite
            } else {
                TopLevelSearchView::Global
            }));
        app.items_are_global_search_view = kind == Kind::Metadata;
        ctx.enable_accesskit();
        let mut frames = Self {
            app,
            ctx,
            kind,
            nodes: Vec::new(),
        };
        for time in [0.001, 0.002, 0.003] {
            frames.tick(time, vec![]);
        }
        assert!(
            frames
                .ctx
                .memory(|memory| memory.has_focus(kind.input_id()))
        );
        frames.tick(0.1, vec![egui::Event::Text("final pending".into())]);
        assert_eq!(frames.app.search_draft(kind), "final pending");
        assert!(quiet(&frames.app, kind).is_some());
        assert!(executed(&frames.app, kind).is_empty());
        frames
    }

    fn tick(&mut self, time: f64, events: Vec<egui::Event>) {
        crate::ime_focus::typing_probe::begin_frame();
        self.ctx.begin_pass(egui::RawInput {
            time: Some(time),
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 700.0),
            )),
            ..Default::default()
        });
        self.app.update_ime_state(&self.ctx);
        let mut navigation = crate::app::update_phases::MainFrameNavigation::default();
        self.ctx.root_ui(|root| {
            let (toolbar_fav_nav, address_nav) = self.app.render_toolbar(root);
            navigation.toolbar_fav_nav = toolbar_fav_nav;
            navigation.address_nav = address_nav;
            match self.kind {
                Kind::Container => self.app.render_favsearch_bar(root),
                Kind::Metadata => self.app.render_global_search_bar(root),
                _ => unreachable!(),
            }
        });
        self.app.record_search_input_focus(&self.ctx);
        self.app.post_render_main_navigation(&self.ctx, navigation);
        self.app.poll_search_input_quiet_after_actions(&self.ctx);
        let mut output = self.ctx.end_pass();
        if let Some(tree) = output.platform_output.accesskit_update.take() {
            self.nodes = tree.nodes;
        }
        output.drop_without_applying_deltas();
    }

    fn rect(&self, label: &str) -> egui::Rect {
        let (node, _) = self
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label) && !node.is_disabled())
            .unwrap_or_else(|| panic!("missing enabled control: {label}"));
        self.ctx.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(_, widgets)| widgets.iter())
                .find(|widget| widget.id.accesskit_id() == *node)
                .map(|widget| widget.rect)
                .unwrap_or_else(|| panic!("control has no rendered widget: {label}"))
        })
    }

    fn click(&mut self, label: &str, press: f64, release: f64) {
        let pos = self.rect(label).center();
        for (time, pressed) in [(press, true), (release, false)] {
            self.tick(
                time,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }
}

fn started_queries(kind: Kind, since: usize) -> Vec<String> {
    use crate::ime_focus::typing_probe::{self as probe, Outcome};
    let field = if kind == Kind::Container {
        "container"
    } else {
        "metadata"
    };
    probe::jobs()
        .into_iter()
        .skip(since)
        .filter(|job| job.field == field && job.outcome == Outcome::Started)
        .map(|job| job.query)
        .collect()
}

#[test]
fn section1032_deadline_and_bar_condition_click_start_only_the_final_request_after_toolbar() {
    use crate::ime_focus::typing_probe as probe;
    let _input = crate::key_input::lock_test_input();
    for kind in [Kind::Container, Kind::Metadata] {
        for change in ["or", "favorite", "kind"] {
            let _observations = probe::Session::new();
            let mut frames = ToolbarFrames::new(kind);
            let since = probe::jobs().len();
            let favorite = frames.app.settings.favorites[0].id;
            let target = match change {
                "or" => "OR",
                "favorite" => {
                    frames.click("お気に入り", 0.2, 0.21);
                    "予約試験のお気に入り"
                }
                _ => {
                    frames.click(
                        if kind == Kind::Container {
                            "種別"
                        } else {
                            "種類"
                        },
                        0.2,
                        0.21,
                    );
                    if kind == Kind::Container {
                        "ZIP"
                    } else {
                        "書庫・フォルダの本"
                    }
                }
            };
            // Settle the popup's sizing pass before pressing its actual option.
            frames.tick(0.22, vec![]);
            frames.tick(0.23, vec![]);
            assert!(started_queries(kind, since).is_empty());
            frames.click(target, 0.399, 0.401); // The draft's deadline is 0.4.
            assert_eq!(
                started_queries(kind, since),
                vec!["final pending"],
                "{kind:?}/{change}"
            );
            assert!(quiet(&frames.app, kind).is_none());
            match (kind, change) {
                (Kind::Container, "or") => assert!(frames.app.favsearch.last_executed_or_mode),
                (Kind::Metadata, "or") => {
                    assert!(frames.app.global_search.metadata_run.filters.or_mode)
                }
                (Kind::Container, "favorite") => assert_eq!(
                    frames.app.favsearch.last_executed_favorite_filter,
                    Some(favorite)
                ),
                (Kind::Metadata, "favorite") => assert_eq!(
                    frames.app.global_search.metadata_run.filters.favorite,
                    Some(favorite)
                ),
                (Kind::Container, _) => assert_eq!(
                    frames.app.favsearch.last_executed_kind_filter,
                    Some(crate::search_index_db::IndexKind::ZipFile)
                ),
                (Kind::Metadata, _) => assert_eq!(
                    frames.app.global_search.metadata_run.filters.kind,
                    Some(crate::fts_index::IndexKind::Zip)
                ),
                _ => unreachable!(),
            }
            frames.tick(0.8, vec![]);
            assert_eq!(
                started_queries(kind, since),
                vec!["final pending"],
                "late poll must not start again"
            );
        }
    }
}

#[test]
fn section1032_deadline_and_toolbar_refresh_click_start_one_draft_request() {
    use crate::ime_focus::typing_probe as probe;
    let _input = crate::key_input::lock_test_input();
    for kind in [Kind::Container, Kind::Metadata] {
        let _observations = probe::Session::new();
        let mut frames = ToolbarFrames::new(kind);
        let since = probe::jobs().len();
        frames.click("最新の情報に更新", 0.399, 0.401);
        assert_eq!(
            started_queries(kind, since),
            vec!["final pending"],
            "{kind:?}"
        );
        assert_eq!(executed(&frames.app, kind), "final pending");
        assert!(quiet(&frames.app, kind).is_none());
        frames.tick(0.8, vec![]);
        assert_eq!(started_queries(kind, since), vec!["final pending"]);
    }
}

#[test]
fn section1032_late_quiet_poll_rearms_each_pass_and_wakes_owner_after_deadline() {
    let _input = crate::key_input::lock_test_input();
    for kind in [Kind::Container, Kind::Metadata] {
        let (mut app, ctx) = fixture(kind, true);
        // Keep this repaint check independent of async result delivery. G's
        // unavailable index still accepts/finishes the run; S has no DB worker.
        app.search_index_db = None;
        frame(
            &mut app,
            &ctx,
            kind,
            true,
            0.01,
            vec![egui::Event::Text("pending".into())],
        );
        let owner = std::thread::current().id();
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = Arc::clone(&requests);
        ctx.set_repaint_observer(move |request| {
            observed.lock().unwrap().push((
                std::thread::current().id(),
                request.viewport_id,
                request.delay,
            ));
        });
        for (time, expected) in [
            (0.11, Duration::from_millis(200)),
            (0.21, Duration::from_millis(100)),
            (0.311, Duration::ZERO),
        ] {
            ctx.begin_pass(egui::RawInput {
                time: Some(time),
                ..Default::default()
            });
            // Drop begin-pass/previous drawing repaint traffic, and observe the
            // late phase alone. Ignore worker-thread wakeups of the same viewport.
            requests.lock().unwrap().clear();
            app.poll_search_input_quiet_after_actions(&ctx);
            let delays = requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(thread, viewport, _)| {
                    *thread == owner && *viewport == egui::ViewportId::ROOT
                })
                .map(|(_, _, delay)| *delay)
                .collect::<Vec<_>>();
            assert!(delays.contains(&expected), "{kind:?} at {time}: {delays:?}");
            if expected != Duration::ZERO {
                assert!(
                    !delays.contains(&Duration::ZERO),
                    "waiting must not spin: {kind:?}"
                );
                assert!(quiet(&app, kind).is_some());
            } else {
                assert!(quiet(&app, kind).is_none());
                assert_eq!(executed(&app, kind), "pending");
            }
            ctx.end_pass().drop_without_applying_deltas();
        }
    }
}

#[test]
fn section1032_container_metadata_burst_paste_replace_backspace_wait_once_on_both_surfaces() {
    let _input = crate::key_input::lock_test_input();
    for pinned in [false, true] {
        for kind in [Kind::Container, Kind::Metadata] {
            let (mut app, ctx) = fixture(kind, pinned);
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.01,
                vec![egui::Event::Text("alpha".into())],
            );
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.10,
                vec![egui::Event::Paste("beta".into())],
            );
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.20,
                vec![
                    key(egui::Key::A, egui::Modifiers::COMMAND),
                    egui::Event::Text("finalx".into()),
                ],
            );
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.25,
                vec![key(egui::Key::Backspace, egui::Modifiers::NONE)],
            );
            assert_eq!(app.search_draft(kind), "final");
            assert!(executed(&app, kind).is_empty());
            assert!(quiet(&app, kind).is_some());
            assert_eq!(app.pinned_search_state(kind), State::Running);
            frame(&mut app, &ctx, kind, pinned, 0.549, vec![]);
            assert!(executed(&app, kind).is_empty());
            frame(&mut app, &ctx, kind, pinned, 0.551, vec![]);
            assert_eq!(executed(&app, kind), "final");
            assert!(quiet(&app, kind).is_none());
            let run = app.global_search.run_sequence;
            frame(&mut app, &ctx, kind, pinned, 1.0, vec![]);
            assert_eq!(app.global_search.run_sequence, run);
        }
    }
}

#[test]
#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn section1032_container_metadata_ime_commit_and_cancel_restart_full_wait() {
    let _input = crate::key_input::lock_test_input();
    for pinned in [false, true] {
        for kind in [Kind::Container, Kind::Metadata] {
            for commit in [false, true] {
                let (mut app, ctx) = fixture(kind, pinned);
                frame(
                    &mut app,
                    &ctx,
                    kind,
                    pinned,
                    0.01,
                    vec![egui::Event::Ime(egui::ImeEvent::Preedit {
                        text: "かな".into(),
                        active_range_chars: None,
                    })],
                );
                frame(
                    &mut app,
                    &ctx,
                    kind,
                    pinned,
                    1.0,
                    vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
                );
                assert!(executed(&app, kind).is_empty());
                assert!(quiet(&app, kind).is_some());
                let end = if commit {
                    egui::ImeEvent::Commit("かな".into())
                } else {
                    egui::ImeEvent::Disabled
                };
                frame(
                    &mut app,
                    &ctx,
                    kind,
                    pinned,
                    1.1,
                    vec![egui::Event::Ime(end)],
                );
                assert!(executed(&app, kind).is_empty(), "IME Enter is not submit");
                frame(&mut app, &ctx, kind, pinned, 1.399, vec![]);
                assert!(quiet(&app, kind).is_some());
                frame(&mut app, &ctx, kind, pinned, 1.401, vec![]);
                assert!(quiet(&app, kind).is_none());
                assert_eq!(executed(&app, kind), app.search_draft(kind));
            }
        }
    }
}

fn held_favorite(
    app: &mut App,
) -> (
    Arc<AtomicBool>,
    std::sync::mpsc::Sender<rusqlite::Result<crate::app::FavSearchPreparedResults>>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    app.favsearch_pending = Some(FavSearchPending {
        cancel: cancel.clone(),
        rx,
    });
    app.favsearch.execution_status = crate::tag_view::TagViewExecutionStatus::Running;
    (cancel, tx)
}

#[test]
fn section1032_container_edit_retires_old_result_and_backtracking_resubmits_even_empty() {
    for query in ["alpha", ""] {
        let (mut app, ctx) = fixture(Kind::Container, true);
        app.favsearch.last_executed = query.into();
        app.favsearch.results_paths = vec!["retained".into()];
        let (cancel, tx) = held_favorite(&mut app);
        app.favsearch.query = "other".into();
        app.handle_pinned_search_actions(&ctx, vec![Action::Edited(Kind::Container)]);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.favsearch_pending.is_none());
        assert!(tx.send(Err(rusqlite::Error::InvalidQuery)).is_err());
        assert_eq!(
            app.favsearch.results_paths,
            vec![std::path::PathBuf::from("retained")]
        );
        app.favsearch.query = query.into();
        app.handle_pinned_search_actions(&ctx, vec![Action::Edited(Kind::Container)]);
        assert!(app.favsearch.input_needs_search());
        assert!(app.submit_search_input(&ctx, Kind::Container, Kind::Container.input_id()));
        assert!(app.favsearch.input_quiet.is_none());
        assert_eq!(app.favsearch.last_executed, query);
        if query.is_empty() {
            assert!(app.favsearch.results_paths.is_empty());
        }
    }
}

#[test]
fn section1032_container_replacement_discards_waiting_and_started_requests() {
    for started in [false, true] {
        let (mut app, ctx) = fixture(Kind::Container, true);
        app.favsearch.query = "new".into();
        app.favsearch_input_edited(&ctx);
        let held = started.then(|| held_favorite(&mut app));
        let child = app.tmp.path().join("child");
        std::fs::create_dir_all(&child).unwrap();
        assert!(app.start_physical_history_transition(
            PhysicalHistoryIntent::Navigation {
                replay: None,
                auto_fullscreen: false
            },
            child.clone(),
            StartupListIntent::ExplicitList,
        ));
        assert!(app.favsearch.input_quiet.is_none());
        assert!(app.favsearch_pending.is_none());
        if let Some((cancel, _)) = held {
            assert!(cancel.load(Ordering::Relaxed));
            assert_eq!(
                app.favsearch.execution_status,
                crate::tag_view::TagViewExecutionStatus::Retired
            );
        }
        frame(&mut app, &ctx, Kind::Container, true, 0.5, vec![]);
        assert!(app.favsearch.last_executed.is_empty());
        app.finish_physical_navigation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&child));
    }
}

#[test]
fn section1032_viewing_edits_preserve_requests_rows_and_drop_previous_reservation() {
    for (kind, reopening) in [Kind::Container, Kind::Metadata]
        .into_iter()
        .flat_map(|kind| [false, true].map(|reopening| (kind, reopening)))
    {
        let (mut app, ctx) = fixture(kind, true);
        *app.search_draft_mut(kind) = "draft".into();
        app.handle_pinned_search_actions(&ctx, vec![Action::Edited(kind)]);
        assert!(quiet(&app, kind).is_some());
        app.items = vec![crate::grid_item::GridItem::Image("viewed.png".into())];
        if reopening {
            app.fs_nav_after_pdf_enumerate = Some(crate::app::DeferredFsReopen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                history_trigger: crate::app::HistoryTrigger::UserChosen,
                resume_slideshow: false,
                target: crate::app::DeferredFsTarget::First(
                    crate::app::ArchiveBookEntry::Activation,
                ),
                position: false.into(),
                from_explicit_open: true,
                preserve_after_password_prompt: true,
                restore_video_tile: false,
            });
        } else {
            app.fullscreen_idx = Some(0);
        }
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        assert!(app.tag_view_edit_waits_for_submit());
        let (cancel, _tx) = held_favorite(&mut app);
        let rows = app.items.clone();
        let run = app.global_search.run_sequence;
        *app.search_draft_mut(kind) = "unsubmitted".into();
        app.handle_pinned_search_actions(&ctx, vec![Action::Edited(kind)]);
        app.poll_search_input_quiet_after_actions(&ctx);
        assert!(quiet(&app, kind).is_none());
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(app.items, rows);
        assert_eq!(app.global_search.run_sequence, run);
        assert_eq!(app.fs_nav_after_pdf_enumerate.is_some(), reopening);
        app.fullscreen_idx = None;
        app.fs_nav_after_pdf_enumerate = None;
        frame(&mut app, &ctx, kind, true, 0.5, vec![]);
        assert!(executed(&app, kind).is_empty());
        assert_eq!(app.items, rows);
    }
}

#[test]
fn section1032_repress_all_searches_only_focuses_selects_and_preserves_owned_state() {
    // Use the same explicit Context passes and actual field renderers as the
    // search_submit/search_request tests. No worker polling or real clock is
    // needed to verify the shortcut's focus/selection and state preservation.
    fn begin(ctx: &egui::Context, time: f64) {
        ctx.begin_pass(egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 700.0),
            )),
            ..Default::default()
        });
    }

    fn draw(app: &mut App, ctx: &egui::Context, kind: Option<Kind>, pinned: bool) -> egui::Id {
        let mut outside = None;
        app.update_ime_state(ctx);
        ctx.root_ui(|root| {
            if !pinned {
                match kind {
                    Some(Kind::Local) => app.render_search_bar(root),
                    Some(Kind::Container) => app.render_favsearch_bar(root),
                    Some(Kind::Metadata | Kind::Everything) => app.render_global_search_bar(root),
                    None => app.render_tag_view_bar(root),
                }
            }
            egui::CentralPanel::default().show(root, |ui| {
                if pinned {
                    let response = app.draw_pinned_search_section(ui, kind.unwrap());
                    app.handle_pinned_search_actions(ctx, response.inner.actions);
                }
                outside = Some(ui.button("一覧の項目").id);
            });
        });
        outside.unwrap()
    }

    fn selection(ctx: &egui::Context, widget: egui::Id) -> std::ops::Range<egui::text::CharIndex> {
        egui::TextEdit::load_state(ctx, widget)
            .expect("the actual field was drawn")
            .cursor
            .char_range()
            .expect("the field has a cursor")
            .as_sorted_char_range()
    }

    let _input = crate::key_input::lock_test_input();
    let surfaces = Kind::ALL
        .into_iter()
        .flat_map(|kind| [false, true].map(|pinned| (Some(kind), pinned)))
        .chain([(None, false)]);
    for (kind, pinned) in surfaces {
        let mut app = crate::app::setup_app_for_test();
        app.indexer_init = IndexerInit::Unavailable;
        app.settings.show_toolbar_search_local = pinned;
        app.settings.show_toolbar_search_container = pinned;
        app.settings.show_toolbar_search_metadata = pinned;
        app.settings.show_toolbar_search_everything = pinned;
        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        crate::ui_fonts::configure_fonts(&ctx);
        let draft = if kind.is_some() {
            "keep 日本語 draft"
        } else {
            "#保持 日本語"
        };
        let widget = match kind {
            Some(kind) => {
                app.ensure_search_session(kind);
                *app.search_draft_mut(kind) = draft.into();
                if pinned {
                    kind.input_id()
                } else {
                    kind.temporary_id()
                }
            }
            None => {
                app.tag_view.active = true;
                app.tag_view.focus_request = true;
                app.tag_view.query = draft.into();
                App::tag_search_input_id()
            }
        };
        let end = egui::text::CharIndex(draft.chars().count());
        begin(&ctx, 0.0);
        let outside = draw(&mut app, &ctx, kind, pinned);
        let mut state = egui::TextEdit::load_state(&ctx, widget).unwrap();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(draft.chars().count()),
            )));
        state.store(&ctx, widget);
        ctx.memory_mut(|memory| memory.request_focus(outside));
        ctx.end_pass().drop_without_applying_deltas();

        // A pass with a real outside widget owning focus reproduces returning
        // from the list. A mere focus request must not pass as full selection.
        begin(&ctx, 0.01);
        draw(&mut app, &ctx, kind, pinned);
        assert!(
            ctx.memory(|memory| memory.has_focus(outside)),
            "{kind:?}/{pinned}"
        );
        assert_eq!(selection(&ctx, widget), end..end, "{kind:?}/{pinned}");
        ctx.end_pass().drop_without_applying_deltas();

        app.favsearch.nav_stack = vec!["child".into()];
        app.favsearch.results_paths = vec!["result".into()];
        let reservation = Some(SearchInputQuietReservation::arm(Duration::from_secs(100)));
        app.favsearch.input_quiet = reservation;
        app.global_search.input_quiet = reservation;
        app.tag_view.input_quiet = reservation;
        let sequence = app.quick_folder_switch_sequence;
        let run = app.global_search.run_sequence;
        let tag_run = app.tag_view.run;
        begin(&ctx, 0.02);
        match kind {
            Some(kind) => app.open_search_shortcut(&ctx, kind),
            None => app.open_tag_search_shortcut(&ctx),
        }
        draw(&mut app, &ctx, kind, pinned);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(
            ctx.memory(|memory| memory.has_focus(widget)),
            "{kind:?}/{pinned}"
        );
        assert_eq!(
            selection(&ctx, widget),
            egui::text::CharIndex(0)..end,
            "{kind:?}/{pinned}"
        );
        // The selected range must survive the next draw after the request was
        // consumed, not just exist in a transient TextEditOutput.
        begin(&ctx, 0.03);
        draw(&mut app, &ctx, kind, pinned);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(
            ctx.memory(|memory| memory.has_focus(widget)),
            "{kind:?}/{pinned}"
        );
        assert_eq!(
            selection(&ctx, widget),
            egui::text::CharIndex(0)..end,
            "{kind:?}/{pinned}"
        );
        match kind {
            Some(kind) => {
                assert!(app.edit_owner(kind));
                assert_eq!(app.search_draft(kind), draft);
            }
            None => {
                assert!(app.tag_view.active);
                assert_eq!(app.tag_view.query, draft);
            }
        }
        assert_eq!(app.quick_folder_switch_sequence, sequence);
        assert_eq!(app.global_search.run_sequence, run);
        assert_eq!(app.tag_view.run, tag_run);
        assert_eq!(
            app.favsearch.nav_stack,
            vec![std::path::PathBuf::from("child")]
        );
        assert_eq!(
            app.favsearch.results_paths,
            vec![std::path::PathBuf::from("result")]
        );
        assert_eq!(app.favsearch.input_quiet, reservation);
        assert_eq!(app.global_search.input_quiet, reservation);
        assert_eq!(app.tag_view.input_quiet, reservation);
    }
}

#[test]
fn section1032_container_noop_submit_consumes_wait_and_automatic_refresh_preserves_it() {
    let (mut app, ctx) = fixture(Kind::Container, true);
    app.favsearch.last_executed = "executed".into();
    app.favsearch.execution_status = crate::tag_view::TagViewExecutionStatus::Adopted;
    app.favsearch.query = "draft".into();
    app.favsearch_input_edited(&ctx);
    app.favsearch.query = "executed".into();
    app.favsearch_input_edited(&ctx);
    assert!(app.submit_search_input(&ctx, Kind::Container, Kind::Container.input_id()));
    assert!(app.favsearch.input_quiet.is_none());
    assert_eq!(
        app.favsearch.execution_status,
        crate::tag_view::TagViewExecutionStatus::Adopted
    );
    app.favsearch.query = "draft".into();
    app.favsearch_input_edited(&ctx);
    let reservation = app.favsearch.input_quiet;
    app.refresh_executed_favsearch();
    assert_eq!(app.favsearch.last_executed, "executed");
    assert_eq!(app.favsearch.query, "draft");
    assert_eq!(app.favsearch.input_quiet, reservation);
    app.execute_favsearch(); // Manual refresh is an explicit draft submission.
    assert_eq!(app.favsearch.last_executed, "draft");
    assert!(app.favsearch.input_quiet.is_none());
}

#[test]
fn section1032_container_close_switch_and_inactive_poll_discard_wait() {
    for action in ["close", "switch", "inactive"] {
        let (mut app, ctx) = fixture(Kind::Container, true);
        app.favsearch.query = "pending draft".into();
        app.favsearch_input_edited(&ctx);
        match action {
            "close" => app.close_favsearch(),
            "switch" => app.open_global_search(),
            _ => {
                app.favsearch.active = false;
                app.poll_search_input_quiet_after_actions(&ctx);
            }
        }
        assert!(app.favsearch.input_quiet.is_none(), "{action}");
        app.poll_search_input_quiet_after_actions(&ctx);
        assert!(app.favsearch_pending.is_none());
    }
}

#[test]
fn section1032_temporary_edit_at_deadline_runs_after_toolbar_without_old_word_execution() {
    let _input = crate::key_input::lock_test_input();
    for kind in [Kind::Container, Kind::Metadata] {
        let (mut app, ctx) = fixture(kind, false);
        frame(
            &mut app,
            &ctx,
            kind,
            false,
            0.01,
            vec![egui::Event::Text("old".into())],
        );
        let run = app.global_search.run_sequence;
        ctx.begin_pass(egui::RawInput {
            time: Some(0.311),
            events: vec![egui::Event::Text("new".into())],
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 700.0),
            )),
            ..Default::default()
        });
        app.update_ime_state(&ctx);
        ctx.root_ui(|root| {
            let _ = app.render_toolbar(root);
            match kind {
                Kind::Container => app.render_favsearch_bar(root),
                _ => app.render_global_search_bar(root),
            }
        });
        app.record_search_input_focus(&ctx);
        app.post_render_main_navigation(&ctx, Default::default());
        app.poll_search_input_quiet_after_actions(&ctx);
        ctx.end_pass().drop_without_applying_deltas();
        assert_eq!(app.search_draft(kind), "oldnew");
        assert!(executed(&app, kind).is_empty());
        // A metadata edit retires the old stream/prepare identity immediately.
        // An erroneous pre-edit toolbar execution would advance it a second time.
        let edited_run = if kind == Kind::Metadata {
            run.wrapping_add(1)
        } else {
            run
        };
        assert_eq!(app.global_search.run_sequence, edited_run);
        assert!(app.global_search.pending.is_none());
        assert!(quiet(&app, kind).is_some());
        frame(&mut app, &ctx, kind, false, 0.612, vec![]);
        assert_eq!(executed(&app, kind), "oldnew");
        assert_eq!(
            app.global_search.run_sequence,
            if kind == Kind::Metadata {
                edited_run.wrapping_add(1)
            } else {
                edited_run
            }
        );
    }
}

#[test]
fn section1032_container_child_back_discards_draft_reservation_before_deadline() {
    let (mut app, ctx) = fixture(Kind::Container, true);
    let parent = app.tmp.path().join("parent");
    let child = parent.join("child");
    std::fs::create_dir_all(&child).unwrap();
    app.current_folder = Some(child.clone());
    app.favsearch.nav_stack = vec![parent.clone(), child];
    app.favsearch.query = "unsubmitted".into();
    app.favsearch_input_edited(&ctx);
    app.favsearch_back();
    assert!(app.favsearch.input_quiet.is_none());
    frame(&mut app, &ctx, Kind::Container, true, 0.5, vec![]);
    app.finish_physical_navigation_for_test();
    assert_eq!(app.current_folder.as_ref(), Some(&parent));
    assert!(app.favsearch.last_executed.is_empty());
}

#[test]
fn section1032_escape_at_deadline_discards_without_starting_on_both_surfaces() {
    let _input = crate::key_input::lock_test_input();
    for pinned in [false, true] {
        for kind in [Kind::Container, Kind::Metadata] {
            let (mut app, ctx) = fixture(kind, pinned);
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.01,
                vec![egui::Event::Text("cancelled".into())],
            );
            let run = app.global_search.run_sequence;
            ctx.begin_pass(egui::RawInput {
                time: Some(0.5),
                events: vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 700.0),
                )),
                ..Default::default()
            });
            app.update_ime_state(&ctx);
            let owner = app.capture_search_escape_input(&ctx);
            ctx.root_ui(|root| {
                let _ = app.render_toolbar(root);
                match kind {
                    Kind::Container => app.render_favsearch_bar(root),
                    _ => app.render_global_search_bar(root),
                }
            });
            assert!(executed(&app, kind).is_empty());
            assert_eq!(app.global_search.run_sequence, run);
            app.route_search_escape(&ctx, owner, &mut super::EscapeClaim::default());
            app.post_render_main_navigation(&ctx, Default::default());
            app.poll_search_input_quiet_after_actions(&ctx);
            ctx.end_pass().drop_without_applying_deltas();
            assert!(quiet(&app, kind).is_none());
            assert!(!app.edit_owner(kind));
        }
    }
}

#[test]
fn section1032_container_backtracking_wait_cannot_snapshot_retired_request_as_displayed_rows() {
    let (mut app, ctx) = fixture(Kind::Container, true);
    app.favsearch.last_executed = "requested A".into();
    let (_cancel, _tx) = held_favorite(&mut app);
    app.favsearch.query = "draft B".into();
    app.favsearch_input_edited(&ctx);
    app.favsearch.query = "requested A".into();
    app.favsearch_input_edited(&ctx);
    assert!(app.favsearch_pending.is_none());
    assert_eq!(app.favsearch.query, app.favsearch.last_executed);
    assert_eq!(
        app.snapshot_button_disabled_reason().as_deref(),
        Some("検索結果の確定後にお試しください (Ctrl+S)")
    );
}
