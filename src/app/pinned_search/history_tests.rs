//! Search history is committed at submission or one settled, executed departure.
//! Everything uses the existing fake transport helpers; no real IPC is started.
use super::*;
use crate::app::{
    LocalSearchFilter, LocalSearchRequest, LocalSearchSubmission, SearchPending,
    SearchProgressShared,
};
use crate::global_search_ui::{
    MetadataAppliedSpec, SearchProducer, adopt_everything_for_test, everything_dataset_for_test,
    start_everything_for_test,
};
use std::{
    collections::HashSet,
    sync::{Arc, atomic::AtomicBool},
};

fn configure_surface(app: &mut App, pinned: bool) {
    app.settings.show_toolbar_search_container = pinned;
    app.settings.show_toolbar_search_local = pinned;
    app.settings.show_toolbar_search_metadata = pinned;
    app.settings.show_toolbar_search_everything = pinned;
}

fn input(kind: Kind, pinned: bool) -> SearchInputId {
    if pinned {
        SearchInputId::Pinned(kind)
    } else {
        SearchInputId::TemporaryBar(kind)
    }
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    ctx
}

fn key_input(key: egui::Key) -> egui::RawInput {
    egui::RawInput {
        events: vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    }
}

fn begin(app: &mut App, ctx: &egui::Context, raw: egui::RawInput) {
    ctx.begin_pass(raw);
    app.update_ime_state(ctx);
}

fn end(ctx: &egui::Context) {
    ctx.end_pass().drop_without_applying_deltas();
}

/// Draw actual helper-managed inputs so record_search_input_focus observes the
/// same widget registry as production, including fields that are currently idle.
fn draw_fields(
    app: &mut App,
    ctx: &egui::Context,
    fields: &[SearchInputId],
    focus: Option<SearchInputId>,
) {
    ctx.root_ui(|root| {
        egui::CentralPanel::default().show(root, |ui| {
            for &field in fields {
                let mut request = focus == Some(field);
                crate::ime_focus::show_singleline(
                    ui,
                    app.search_draft_mut(field.kind()),
                    Some(&mut request),
                    |edit| edit.id(field.id()),
                );
            }
        });
    });
}

fn remember_focused(app: &mut App, ctx: &egui::Context, field: SearchInputId) {
    begin(app, ctx, Default::default());
    draw_fields(app, ctx, &[field], Some(field));
    assert!(ctx.memory(|memory| memory.has_focus(field.id())));
    app.settle_search_input_departure(ctx, false);
    app.record_search_input_focus(ctx);
    let owner_key = ctx.viewport_id().0.with("search_input_owner");
    assert_eq!(
        ctx.data(|data| data.get_temp::<(SearchInputId, u64)>(owner_key)),
        Some((field, ctx.cumulative_pass_nr()))
    );
    end(ctx);
}

fn depart(app: &mut App, ctx: &egui::Context, field: SearchInputId, history_escape_taken: bool) {
    begin(app, ctx, Default::default());
    // A result receives focus before settle, as it does when the field loses
    // focus to a result click. Another widget also excludes IME focus recovery.
    ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique("history-result")));
    draw_fields(app, ctx, &[field], None);
    assert!(!ctx.memory(|memory| memory.has_focus(field.id())));
    app.settle_search_input_departure(ctx, history_escape_taken);
    app.record_search_input_focus(ctx);
    end(ctx);
}

fn local_submission(query: &str) -> Arc<LocalSearchSubmission> {
    Arc::new(LocalSearchSubmission {
        query: query.into(),
        target: Default::default(),
        or_mode: false,
    })
}

fn executed(app: &mut App, ctx: &egui::Context, kind: Kind, query: &str) {
    app.ensure_search_session(kind);
    *app.search_draft_mut(kind) = query.into();
    match kind {
        Kind::Container => app.favsearch.last_executed = query.into(),
        Kind::Local => {
            app.search_filter = Some(LocalSearchFilter {
                matches: HashSet::new(),
                submitted: local_submission(query),
            })
        }
        Kind::Metadata => {
            app.global_search.last_executed = query.into();
            app.global_search.metadata_run = crate::global_search_ui::MetadataAppliedSpec {
                query: app.global_search.last_executed.clone(),
                filters: app.global_search.filters.clone(),
            };
            app.global_search.accepted = SearchAccepted::Metadata {
                applied: Some(MetadataAppliedSpec {
                    query: query.into(),
                    filters: app.global_search.filters.clone(),
                }),
            };
            app.global_search.done = true;
        }
        Kind::Everything => {
            // Empty immutable results keep the existing prepare/adoption owner
            // while avoiding filesystem scans, decoding and the IPC transport.
            adopt_everything_for_test(app, ctx, query, everything_dataset_for_test(Vec::new()));
        }
    }
    assert!(app.edit_owner(kind));
}

fn persisted_history(directory: &std::path::Path) -> crate::settings::SearchInputHistory {
    crate::settings_db::SettingsDb::open(directory)
        .unwrap()
        .load_into_settings()
        .unwrap()
        .search_input_history
}

#[test]
fn section11074_history_delete_active_query_survives_departure_and_persistence_all_surfaces() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, pinned);
            let ctx = context();
            executed(&mut app, &ctx, kind, "deleted query");
            for other_kind in Kind::ALL {
                app.settings
                    .search_input_history
                    .record(other_kind, "other query");
                app.settings
                    .search_input_history
                    .record(other_kind, "deleted query");
            }
            let field = input(kind, pinned);
            remember_focused(&mut app, &ctx, field);
            let draft = app.search_draft(kind).to_owned();
            let toast_count = app.feedback_toasts_for_test.len();
            if pinned {
                app.handle_pinned_search_actions(
                    &ctx,
                    vec![Action::DeleteHistory(kind, "deleted query".into())],
                );
            } else {
                app.remove_search_input_history_entry(kind, "deleted query");
            }
            assert_eq!(app.search_draft(kind), draft);
            assert!(app.edit_owner(kind));
            assert_eq!(app.search_history_departure_hold, Some((kind, draft)));
            assert_eq!(app.feedback_toasts_for_test.len(), toast_count);
            // A second deletion must preserve the hold for the current draft.
            app.remove_search_input_history_entry(kind, "other query");
            depart(&mut app, &ctx, field, false);
            assert!(app.settings.search_input_history.entries(kind).is_empty());
            assert!(persisted_history(app.tmp.path()).entries(kind).is_empty());
            for other_kind in Kind::ALL.into_iter().filter(|other| *other != kind) {
                assert_eq!(
                    app.settings.search_input_history.entries(other_kind),
                    ["deleted query", "other query"]
                );
            }
            let generation = crate::settings::save_generation();
            app.remove_search_input_history_entry(kind, "deleted query");
            assert_eq!(crate::settings::save_generation(), generation);
        }
    }
}

#[test]
fn section11074_history_delete_other_query_preserves_normal_departure_all_surfaces() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, pinned);
            let ctx = context();
            executed(&mut app, &ctx, kind, "executed query");
            app.settings
                .search_input_history
                .record(kind, "removed other");
            app.remove_search_input_history_entry(kind, "removed other");
            assert!(app.search_history_departure_hold.is_none());
            let field = input(kind, pinned);
            remember_focused(&mut app, &ctx, field);
            depart(&mut app, &ctx, field, false);
            assert_eq!(
                app.settings.search_input_history.entries(kind),
                ["executed query"]
            );
        }
    }
}

#[test]
fn section11074_history_delete_hold_is_kind_scoped_and_ignores_idle_pinned_drafts() {
    let mut app = crate::app::setup_app_for_test();
    configure_surface(&mut app, true);
    let ctx = context();
    executed(&mut app, &ctx, Kind::Local, "current");
    app.global_search.everything_draft = "idle".into();
    app.settings
        .search_input_history
        .record(Kind::Local, "current");
    app.settings
        .search_input_history
        .record(Kind::Everything, "idle");
    app.remove_search_input_history_entry(Kind::Local, "current");
    app.remove_search_input_history_entry(Kind::Everything, "idle");
    assert_eq!(
        app.search_history_departure_hold,
        Some((Kind::Local, "current".into()))
    );
    app.handle_pinned_search_actions(&ctx, vec![Action::Edited(Kind::Everything)]);
    assert_eq!(
        app.search_history_departure_hold,
        Some((Kind::Local, "current".into()))
    );
    app.record_search_input_history(Kind::Everything);
    assert_eq!(
        app.search_history_departure_hold,
        Some((Kind::Local, "current".into()))
    );
    app.clear_search_draft_on_end(Kind::Everything);
    assert_eq!(
        app.search_history_departure_hold,
        Some((Kind::Local, "current".into()))
    );
    app.clear_search_draft_on_end(Kind::Local);
    assert!(app.search_history_departure_hold.is_none());
    assert_eq!(
        app.search_draft(Kind::Local),
        "current",
        "pinned draft remains"
    );
}

#[test]
fn section11074_history_delete_hold_releases_on_explicit_submit_edit_and_search_end() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            for release in ["submit", "edit", "end"] {
                let mut app = crate::app::setup_app_for_test();
                configure_surface(&mut app, pinned);
                let ctx = context();
                // Admission records explicit submissions even when transport
                // validation rejects them; keep Everything away from real IPC.
                let query = if kind == Kind::Everything {
                    "deleted query\0"
                } else {
                    "deleted query"
                };
                executed(&mut app, &ctx, kind, query);
                app.settings.search_input_history.record(kind, query);
                app.remove_search_input_history_entry(kind, query);
                match release {
                    "submit" => {
                        begin(&mut app, &ctx, Default::default());
                        assert!(app.submit_search_input(&ctx, kind, input(kind, pinned).id()));
                        end(&ctx);
                        assert_eq!(app.settings.search_input_history.entries(kind), [query]);
                    }
                    "edit" => {
                        *app.search_draft_mut(kind) = "different query".into();
                        if pinned {
                            app.handle_pinned_search_actions(&ctx, vec![Action::Edited(kind)]);
                        } else {
                            app.release_search_history_departure_hold(kind);
                        }
                        *app.search_draft_mut(kind) = query.into();
                        executed(&mut app, &ctx, kind, query);
                    }
                    "end" => {
                        app.end_search_input(&ctx, kind);
                        executed(&mut app, &ctx, kind, query);
                    }
                    _ => unreachable!(),
                }
                assert!(
                    app.search_history_departure_hold.is_none(),
                    "{kind:?}/{pinned}/{release}"
                );
                let field = input(kind, pinned);
                remember_focused(&mut app, &ctx, field);
                depart(&mut app, &ctx, field, false);
                assert_eq!(app.settings.search_input_history.entries(kind), [query]);
            }
        }
    }
}

#[test]
fn section11074_history_delete_hold_clear_input_and_save_off_release() {
    for kind in Kind::ALL {
        let mut app = crate::app::setup_app_for_test();
        configure_surface(&mut app, true);
        let ctx = context();
        executed(&mut app, &ctx, kind, "deleted query");
        app.settings
            .search_input_history
            .record(kind, "deleted query");
        app.remove_search_input_history_entry(kind, "deleted query");
        app.search_draft_mut(kind).clear();
        app.handle_pinned_search_actions(&ctx, vec![Action::ClearInput(kind)]);
        assert!(app.search_history_departure_hold.is_none());
        app.search_history_departure_hold = Some((kind, "deleted query".into()));
        let mut settings = (*app.settings).clone();
        settings.save_search_input_history = false;
        app.install_preferences_settings(settings);
        assert!(app.search_history_departure_hold.is_none());
    }
}

#[test]
fn section11074_history_delete_hold_trims_draft_and_preserves_quiet_reservation() {
    for kind in [Kind::Container, Kind::Metadata] {
        let mut app = crate::app::setup_app_for_test();
        let ctx = context();
        executed(&mut app, &ctx, kind, "  deleted query  ");
        app.settings
            .search_input_history
            .record(kind, "deleted query");
        let quiet = Some(crate::search_input_quiet::SearchInputQuietReservation::arm(
            std::time::Duration::from_secs(100),
        ));
        match kind {
            Kind::Container => app.favsearch.input_quiet = quiet,
            _ => app.global_search.input_quiet = quiet,
        }
        app.remove_search_input_history_entry(kind, "deleted query");
        assert_eq!(
            app.search_history_departure_hold,
            Some((kind, "deleted query".into()))
        );
        let field = input(kind, false);
        remember_focused(&mut app, &ctx, field);
        depart(&mut app, &ctx, field, false);
        assert!(app.settings.search_input_history.entries(kind).is_empty());
        assert_eq!(
            match kind {
                Kind::Container => app.favsearch.input_quiet,
                _ => app.global_search.input_quiet,
            },
            quiet
        );
    }
}

#[test]
fn section11074_history_delete_hold_releases_in_both_global_source_switch_directions() {
    for kind in [Kind::Metadata, Kind::Everything] {
        let mut app = crate::app::setup_app_for_test();
        configure_surface(&mut app, true);
        let ctx = context();
        executed(&mut app, &ctx, kind, "deleted query");
        app.settings
            .search_input_history
            .record(kind, "deleted query");
        app.remove_search_input_history_entry(kind, "deleted query");
        let other = if kind == Kind::Metadata {
            Kind::Everything
        } else {
            Kind::Metadata
        };
        app.ensure_search_session(other);
        assert!(app.search_history_departure_hold.is_none());
        assert_eq!(app.search_draft(kind), "deleted query");
    }
}

#[test]
fn section11074_history_delete_save_failure_warns_without_restoring_memory() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = context();
    executed(&mut app, &ctx, Kind::Local, "private query");
    app.settings
        .search_input_history
        .record(Kind::Local, "private query");
    assert!(app.settings.save_checked());
    let generation = crate::settings::save_generation();
    crate::settings_db::set_save_suppressed(true);
    app.remove_search_input_history_entry(Kind::Local, "private query");
    crate::settings_db::set_save_suppressed(false);
    assert!(
        app.settings
            .search_input_history
            .entries(Kind::Local)
            .is_empty()
    );
    assert_eq!(
        app.search_history_departure_hold,
        Some((Kind::Local, "private query".into()))
    );
    assert_eq!(crate::settings::save_generation(), generation);
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "検索欄の入力履歴の削除を保存できませんでした"
    );
    assert_eq!(
        persisted_history(app.tmp.path()).entries(Kind::Local),
        ["private query"]
    );
}

#[test]
fn section11074_history_delete_click_routes_to_shared_owner_in_all_search_surfaces() {
    use std::{cell::RefCell, rc::Rc};

    for pinned in [false, true] {
        for kind in Kind::ALL {
            let mut env = crate::app::setup_app_for_test();
            configure_surface(&mut env, pinned);
            let ctx = context();
            executed(&mut env, &ctx, kind, "executed query");
            env.search_focus_request = false;
            env.favsearch.focus_request = false;
            env.global_search.focus_request = false;
            // A bad Everything submission remains local even if this regresses.
            let draft = if kind == Kind::Everything {
                "untouched\0"
            } else {
                "untouched"
            };
            *env.search_draft_mut(kind) = draft.into();
            for other in Kind::ALL {
                env.settings
                    .search_input_history
                    .record(other, "keep query");
                env.settings
                    .search_input_history
                    .record(other, if other == kind { draft } else { "delete query" });
            }
            let env = Rc::new(RefCell::new(env));
            let drawn = Rc::clone(&env);
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(800.0, 400.0))
                .with_context_setup(|ctx| {
                    crate::ime_focus::install_ime_input_policy(ctx);
                    crate::ui_fonts::configure_fonts(ctx);
                })
                .build_ui(move |root| {
                    let mut env = drawn.borrow_mut();
                    env.update_ime_state(root.ctx());
                    crate::test_ui::full_viewport_ui(root, |root| {
                        if pinned {
                            egui::CentralPanel::default().show(root, |ui| {
                                let output = env.draw_pinned_search_section(ui, kind);
                                env.handle_pinned_search_actions(ui.ctx(), output.inner.actions);
                            });
                        } else {
                            match kind {
                                Kind::Local => env.render_search_bar(root),
                                Kind::Container => env.render_favsearch_bar(root),
                                Kind::Metadata | Kind::Everything => {
                                    env.render_global_search_bar(root)
                                }
                            }
                        }
                    });
                    env.settle_search_input_departure(root.ctx(), false);
                    env.record_search_input_focus(root.ctx());
                });
            harness.run_steps(3);
            let field = input(kind, pinned).id();
            let click = |pos| {
                [
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            let arrow = crate::ui_history_field::arrow_rect_for_test(&harness.ctx, field).center();
            harness.input_mut().events.extend(click(arrow));
            harness.step();
            harness.run_steps(3);
            let delete = crate::ui_history_field::delete_rect_for_test(&harness.ctx, field, 0)
                .expect("visible search history delete button");
            harness.input_mut().events.extend(click(delete.center()));
            harness.step();
            harness.step();
            assert!(crate::ui_history_field::is_open_for(&harness.ctx, field));
            assert!(harness.ctx.memory(|memory| memory.has_focus(field)));
            {
                let env = env.borrow();
                assert_eq!(env.search_draft(kind), draft, "{kind:?}/{pinned}");
                assert_eq!(
                    env.settings.search_input_history.entries(kind),
                    ["keep query"]
                );
                assert_eq!(
                    persisted_history(env.tmp.path()).entries(kind),
                    ["keep query"]
                );
                assert_eq!(
                    env.search_history_departure_hold,
                    Some((kind, draft.into()))
                );
                for other in Kind::ALL.into_iter().filter(|other| *other != kind) {
                    assert_eq!(
                        env.settings.search_input_history.entries(other),
                        ["delete query", "keep query"]
                    );
                }
                assert!(
                    !env.settings
                        .search_input_history
                        .entries(kind)
                        .iter()
                        .any(|query| query == draft)
                );
            }
            // Exercise each renderer's actual draft-change notification, including
            // temporary Local/Everything and the otherwise idle pinned Everything.
            harness
                .input_mut()
                .events
                .push(egui::Event::Text("x".into()));
            harness.step();
            assert_ne!(env.borrow().search_draft(kind), draft);
            assert!(env.borrow().search_history_departure_hold.is_none());
        }
    }
}

fn render_search(app: &mut App, ctx: &egui::Context, kind: Kind, pinned: bool) {
    ctx.root_ui(|root| {
        if pinned {
            egui::CentralPanel::default().show(root, |ui| {
                let output = app.draw_pinned_search_section(ui, kind);
                app.handle_pinned_search_actions(ctx, output.inner.actions);
            });
        } else {
            match kind {
                Kind::Container => app.render_favsearch_bar(root),
                Kind::Local => app.render_search_bar(root),
                Kind::Metadata | Kind::Everything => app.render_global_search_bar(root),
            }
        }
    });
}

fn render_pinned_search_actions(app: &mut App, ctx: &egui::Context, kind: Kind) -> Vec<Action> {
    let mut actions = Vec::new();
    ctx.root_ui(|root| {
        egui::CentralPanel::default().show(root, |ui| {
            let output = app.draw_pinned_search_section(ui, kind);
            actions = output.inner.actions;
            app.handle_pinned_search_actions(ctx, actions.clone());
        });
    });
    actions
}

#[test]
fn section1756_search_input_history_keyboard_pick_uses_each_actual_search_renderer_once() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            let _input = crate::key_input::lock_test_input();
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, pinned);
            let ctx = context();
            app.ensure_search_session(kind);
            if kind == Kind::Metadata {
                // This case observes an accepted execution, rather than a submit
                // retained while startup is still preparing the index (§12.9.3).
                app.indexer_init = crate::app::IndexerInit::Ready(
                    crate::indexer_manager::IndexerManager::new_at(
                        &app.tmp.path().join("history-pick-index"),
                        &[],
                        crate::settings::IndexerSpeedProfile::default(),
                        Arc::clone(&app.activity_gate),
                        Vec::new(),
                    )
                    .unwrap(),
                );
            }
            let chosen = if kind == Kind::Everything {
                "picked history query\0"
            } else {
                "picked history query"
            };
            app.settings
                .search_input_history
                .record(kind, "older history query");
            app.settings.search_input_history.record(kind, chosen);
            *app.search_draft_mut(kind) = "different unsubmitted draft".into();
            app.items.clear();
            app.visible_indices.clear();
            if kind == Kind::Container {
                app.favsearch.last_executed = chosen.into();
            }
            let field = input(kind, pinned);
            begin(&mut app, &ctx, Default::default());
            render_search(&mut app, &ctx, kind, pinned);
            assert!(ctx.memory(|memory| memory.has_focus(field.id())));
            end(&ctx);

            begin(&mut app, &ctx, key_input(egui::Key::ArrowDown));
            render_search(&mut app, &ctx, kind, pinned);
            assert!(ctx.memory(|memory| memory.has_focus(field.id())));
            assert_eq!(app.search_draft(kind), "different unsubmitted draft");
            assert!(!ctx.input(|input| input.key_pressed(egui::Key::ArrowDown)));
            end(&ctx);

            let local_sequence = app.input_seq;
            let global_sequence = app.global_search.run_sequence;
            begin(&mut app, &ctx, key_input(egui::Key::Enter));
            if pinned {
                let actions = render_pinned_search_actions(&mut app, &ctx, kind);
                assert_eq!(
                    actions
                        .iter()
                        .filter(|action| matches!(action, Action::Picked(_, _)))
                        .count(),
                    1
                );
                assert!(actions.contains(&Action::Picked(kind, 0)));
                assert!(
                    !actions
                        .iter()
                        .any(|action| matches!(action, Action::Submit(_))),
                    "a pick replaces the renderer's ordinary Enter submit"
                );
            } else {
                render_search(&mut app, &ctx, kind, pinned);
            }
            assert_eq!(app.search_draft(kind), chosen, "{kind:?}/{pinned}");
            assert_eq!(
                app.settings.search_input_history.entries(kind),
                [chosen, "older history query"]
            );
            assert!(
                !ctx.memory(|memory| memory.has_focus(field.id())),
                "pick must surrender focus: {kind:?}/{pinned}"
            );
            assert!(!ctx.input(|input| input.key_pressed(egui::Key::Enter)));
            assert!(app.pending_text_input_focus.get().is_none());
            assert!(
                !app.route_pending_search_submit(&ctx),
                "consumed pick must not reach reserved submit"
            );
            match kind {
                Kind::Local => {
                    assert_eq!(app.submitted_local_search().unwrap().query, chosen);
                    assert_eq!(
                        app.input_seq,
                        local_sequence + 1,
                        "pick must execute exactly one local request"
                    );
                }
                Kind::Metadata => {
                    assert_eq!(
                        app.global_search.run_sequence,
                        global_sequence + 1,
                        "pick must schedule exactly one metadata request"
                    );
                    assert_eq!(app.global_search.last_executed, chosen);
                    assert!(app.global_search.input_quiet.is_none());
                    assert!(matches!(
                        app.global_search.pending,
                        Some(SearchProducer::Metadata(_))
                    ));
                }
                Kind::Everything => {
                    assert!(app.global_search.reject_message.is_some());
                    assert!(
                        app.global_search.pending.is_none(),
                        "invalid query avoids real IPC"
                    );
                }
                Kind::Container => {
                    assert!(!app.favsearch.focus_request);
                    assert!(app.favsearch_pending.is_none());
                }
            }
            let accepted_sequences = (app.input_seq, app.global_search.run_sequence);
            end(&ctx);
            begin(&mut app, &ctx, Default::default());
            render_search(&mut app, &ctx, kind, pinned);
            assert_eq!(
                (app.input_seq, app.global_search.run_sequence),
                accepted_sequences,
                "the next pass must not repeat the selection"
            );
            assert!(!ctx.memory(|memory| memory.has_focus(field.id())));
            end(&ctx);
        }
    }
}

#[test]
fn section1032_search_input_history_pick_while_preparing_waits_then_executes_once() {
    for pinned in [false, true] {
        let _input = crate::key_input::lock_test_input();
        let mut app = crate::app::setup_app_for_test();
        configure_surface(&mut app, pinned);
        let ctx = context();
        app.ensure_search_session(Kind::Metadata);
        assert!(!app.indexer_init.is_terminal());
        let chosen = "history selected during startup";
        app.settings
            .search_input_history
            .record(Kind::Metadata, chosen);
        begin(&mut app, &ctx, Default::default());
        render_search(&mut app, &ctx, Kind::Metadata, pinned);
        end(&ctx);
        begin(&mut app, &ctx, key_input(egui::Key::ArrowDown));
        render_search(&mut app, &ctx, Kind::Metadata, pinned);
        end(&ctx);
        let run = app.global_search.run_sequence;
        begin(&mut app, &ctx, key_input(egui::Key::Enter));
        render_search(&mut app, &ctx, Kind::Metadata, pinned);
        assert_eq!(app.global_search.metadata_draft, chosen);
        assert_eq!(app.global_search.run_sequence, run);
        assert!(app.global_search.pending.is_none());
        assert!(app.global_search.page_edit_prepare.is_none());
        assert!(matches!(app.global_search.input_quiet,
            Some(crate::search_input_quiet::SearchInputQuietReservation::Waiting { deadline })
                if deadline <= std::time::Duration::from_secs_f64(ctx.input(|input| input.time))));
        assert!(!ctx.input(|input| input.key_pressed(egui::Key::Enter)));
        assert_eq!(
            app.settings.search_input_history.entries(Kind::Metadata),
            [chosen]
        );
        end(&ctx);

        app.indexer_init = crate::app::IndexerInit::Unavailable;
        begin(&mut app, &ctx, Default::default());
        app.poll_global_search_debounce(&ctx);
        assert_eq!(app.global_search.run_sequence, run.wrapping_add(1));
        assert_eq!(app.global_search.last_executed, chosen);
        assert!(app.global_search.input_quiet.is_none());
        app.poll_global_search_debounce(&ctx);
        render_search(&mut app, &ctx, Kind::Metadata, pinned);
        assert_eq!(app.global_search.run_sequence, run.wrapping_add(1));
        assert_eq!(
            app.settings.search_input_history.entries(Kind::Metadata),
            [chosen]
        );
        end(&ctx);
    }
}

#[test]
fn section1756_search_input_history_suffix_and_mouse_pick_use_the_app_submit_boundary() {
    use egui_kittest::kittest::Queryable;
    let _input = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    configure_surface(&mut app, true);
    app.ensure_search_session(Kind::Container);
    app.favsearch.query = "different unsubmitted draft".into();
    app.favsearch.last_executed = "picked container query".into();
    app.settings
        .search_input_history
        .record(Kind::Container, "picked container query");
    app.settings
        .search_input_history
        .record(Kind::Container, "newer container query");
    let field = Kind::Container.input_id();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ime_focus::install_ime_input_policy(ctx);
            crate::ui_fonts::configure_fonts(ctx);
        })
        .with_size(egui::vec2(900.0, 360.0))
        .build_ui_state(
            |ui, app| {
                let ctx = ui.ctx().clone();
                app.update_ime_state(&ctx);
                let output = app.draw_pinned_search_section(ui, Kind::Container);
                app.handle_pinned_search_actions(&ctx, output.inner.actions);
            },
            app,
        );
    harness.run_steps(3);
    assert!(harness.ctx.memory(|memory| memory.has_focus(field)));
    let arrow_key = field.with(("history_field_arrow_rect", harness.ctx.viewport_id()));
    let arrow = harness
        .ctx
        .data(|data| data.get_temp::<egui::Rect>(arrow_key))
        .unwrap()
        .center();
    for pressed in [true, false] {
        harness.input_mut().events.extend([
            egui::Event::PointerMoved(arrow),
            egui::Event::PointerButton {
                pos: arrow,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        harness.step();
        assert!(harness.ctx.memory(|memory| memory.has_focus(field)));
    }
    harness.run_steps(3);
    let item = harness
        .get_by_label("picked container query")
        .rect()
        .center();
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(item),
        egui::Event::PointerButton {
            pos: item,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    harness.step();
    assert!(harness.ctx.memory(|memory| memory.has_focus(field)));
    assert_eq!(
        harness.state().favsearch.query,
        "different unsubmitted draft"
    );
    harness.input_mut().events.push(egui::Event::PointerButton {
        pos: item,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.run_steps(2);
    assert_eq!(harness.state().favsearch.query, "picked container query");
    assert_eq!(
        harness
            .state()
            .settings
            .search_input_history
            .entries(Kind::Container),
        ["picked container query", "newer container query"]
    );
    assert!(!harness.ctx.memory(|memory| memory.has_focus(field)));
    assert!(!harness.state().favsearch.focus_request);
    assert!(harness.state().favsearch_pending.is_none());
}

#[test]
fn section1756_search_input_history_submit_records_button_enter_and_reserved_routes() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            for route in ["button", "enter", "reserved"] {
                let _input = crate::key_input::lock_test_input();
                let mut app = crate::app::setup_app_for_test();
                configure_surface(&mut app, pinned);
                let ctx = context();
                app.ensure_search_session(kind);
                // Everything validation rejects NUL before creating any real run.
                // Failed searches still belong in the history by specification.
                let query = if kind == Kind::Everything {
                    "history-query\0"
                } else {
                    "history-query"
                };
                *app.search_draft_mut(kind) = query.into();
                app.items.clear();
                app.visible_indices.clear();
                if kind == Kind::Container {
                    app.favsearch.last_executed = query.into(); // No scan is needed.
                }
                let field = input(kind, pinned);
                if route == "enter" {
                    begin(&mut app, &ctx, Default::default());
                    render_search(&mut app, &ctx, kind, pinned);
                    assert!(ctx.memory(|memory| memory.has_focus(field.id())));
                    end(&ctx);
                }
                begin(
                    &mut app,
                    &ctx,
                    if route == "button" {
                        Default::default()
                    } else {
                        key_input(egui::Key::Enter)
                    },
                );
                match route {
                    "button" => assert!(app.submit_search_input(&ctx, kind, field.id())),
                    "reserved" => {
                        app.claim_pending_text_input_focus(
                            ctx.viewport_id(),
                            field.id(),
                            ctx.cumulative_pass_nr(),
                        );
                        assert!(app.route_pending_search_submit(&ctx), "{kind:?}/{pinned}");
                    }
                    _ => render_search(&mut app, &ctx, kind, pinned),
                }
                assert_eq!(
                    app.settings.search_input_history.entries(kind),
                    [query],
                    "{kind:?}/{pinned}/{route}"
                );
                assert_eq!(app.settings.search_input_history.len(), 1);
                if kind == Kind::Everything {
                    assert!(app.global_search.reject_message.is_some());
                    assert!(
                        app.global_search.pending.is_none(),
                        "validation must avoid real IPC"
                    );
                }
                end(&ctx);
            }
        }
    }
}

#[test]
fn section1756_search_input_history_executed_departure_records_all_kinds_and_surfaces() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, pinned);
            let ctx = context();
            executed(&mut app, &ctx, kind, "executed query");
            let field = input(kind, pinned);
            remember_focused(&mut app, &ctx, field);
            assert_eq!(
                app.settings.search_input_history.len(),
                0,
                "focused input is not a departure"
            );
            depart(&mut app, &ctx, field, false);
            assert_eq!(
                app.settings.search_input_history.entries(kind),
                ["executed query"],
                "{kind:?}/{pinned}"
            );
        }
    }
}

#[test]
fn section1756_search_input_history_unexecuted_draft_departure_is_not_recorded() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, pinned);
            let ctx = context();
            executed(&mut app, &ctx, kind, "previous execution");
            *app.search_draft_mut(kind) = "still waiting for debounce".into();
            let field = input(kind, pinned);
            remember_focused(&mut app, &ctx, field);
            depart(&mut app, &ctx, field, false);
            assert_eq!(
                app.settings.search_input_history.len(),
                0,
                "{kind:?}/{pinned}"
            );
        }
    }
}

#[test]
fn section1032_search_input_history_quiet_departure_records_draft_and_keeps_reservation() {
    for pinned in [false, true] {
        for kind in [Kind::Container, Kind::Metadata] {
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, pinned);
            let ctx = context();
            executed(&mut app, &ctx, kind, "previous");
            *app.search_draft_mut(kind) = "draft before 300 ms".into();
            app.handle_pinned_search_actions(&ctx, vec![Action::Edited(kind)]);
            let field = input(kind, pinned);
            remember_focused(&mut app, &ctx, field);
            depart(&mut app, &ctx, field, false);
            assert_eq!(
                app.settings.search_input_history.entries(kind),
                ["draft before 300 ms"]
            );
            assert!(match kind {
                Kind::Container => app.favsearch.input_quiet.is_some(),
                _ => app.global_search.input_quiet.is_some(),
            });
        }
    }
}

#[test]
fn section1756_search_input_history_ended_by_escape_or_clear_does_not_record_departure() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            for escape in [false, true] {
                let _input = crate::key_input::lock_test_input();
                let mut app = crate::app::setup_app_for_test();
                configure_surface(&mut app, pinned);
                let ctx = context();
                executed(&mut app, &ctx, kind, "executed but cancelled");
                let field = input(kind, pinned);
                remember_focused(&mut app, &ctx, field);
                begin(
                    &mut app,
                    &ctx,
                    if escape {
                        key_input(egui::Key::Escape)
                    } else {
                        Default::default()
                    },
                );
                ctx.memory_mut(|memory| memory.surrender_focus(field.id()));
                if escape {
                    app.route_search_escape(&ctx, Some(field), &mut EscapeClaim::default());
                } else if pinned {
                    app.handle_pinned_search_actions(&ctx, vec![Action::Clear(kind)]);
                } else {
                    app.close_owned_search(&ctx, kind); // Existing temporary-bar × path.
                }
                assert!(!app.edit_owner(kind), "{kind:?}/{pinned}/{escape}");
                app.settle_search_input_departure(&ctx, false);
                assert_eq!(app.settings.search_input_history.len(), 0);
                end(&ctx);
            }
        }
    }
}

#[test]
fn section1756_search_input_history_popup_escape_and_disabled_saving_skip_departure() {
    for pinned in [false, true] {
        for disabled in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, pinned);
            let ctx = context();
            executed(&mut app, &ctx, Kind::Container, "executed query");
            let field = input(Kind::Container, pinned);
            remember_focused(&mut app, &ctx, field);
            app.settings.save_search_input_history = !disabled;
            depart(&mut app, &ctx, field, !disabled);
            assert!(app.edit_owner(Kind::Container));
            assert_eq!(app.settings.search_input_history.len(), 0);
        }
    }
}

#[test]
fn section1756_search_input_history_skipped_pass_cannot_replay_an_old_departure() {
    for pinned in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        configure_surface(&mut app, pinned);
        let ctx = context();
        executed(&mut app, &ctx, Kind::Container, "executed query");
        let field = input(Kind::Container, pinned);
        remember_focused(&mut app, &ctx, field);
        begin(&mut app, &ctx, Default::default());
        ctx.memory_mut(|memory| memory.surrender_focus(field.id()));
        // Simulate an update return before settle and record_search_input_focus.
        end(&ctx);
        depart(&mut app, &ctx, field, false);
        assert_eq!(app.settings.search_input_history.len(), 0);
        let owner_key = ctx.viewport_id().0.with("search_input_owner");
        assert!(
            ctx.data(|data| data.get_temp::<(SearchInputId, u64)>(owner_key))
                .is_none()
        );
    }
}

#[test]
fn section1756_search_input_history_a_to_b_to_results_is_independent_of_field_draw_order() {
    for reversed in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        configure_surface(&mut app, true);
        let ctx = context();
        let a = input(Kind::Container, true);
        let b = input(Kind::Local, true);
        let fields = if reversed { [b, a] } else { [a, b] };
        executed(&mut app, &ctx, Kind::Container, "container query");
        begin(&mut app, &ctx, Default::default());
        draw_fields(&mut app, &ctx, &fields, Some(a));
        app.record_search_input_focus(&ctx);
        end(&ctx);
        begin(&mut app, &ctx, Default::default());
        // Merely focusing another pinned field does not start its search.
        draw_fields(&mut app, &ctx, &fields, Some(b));
        app.settle_search_input_departure(&ctx, false);
        assert_eq!(
            app.settings.search_input_history.entries(Kind::Container),
            ["container query"]
        );
        // B is executed before the following pass, while B now owns focus.
        executed(&mut app, &ctx, Kind::Local, "local query");
        app.record_search_input_focus(&ctx);
        end(&ctx);
        depart(&mut app, &ctx, b, false);
        assert_eq!(
            app.settings.search_input_history.entries(Kind::Local),
            ["local query"]
        );
        assert_eq!(
            app.settings.search_input_history.entries(Kind::Container),
            ["container query"]
        );
    }
}

#[test]
fn section1756_search_input_history_local_departure_uses_current_pending_request() {
    for pinned in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        configure_surface(&mut app, pinned);
        let ctx = context();
        executed(&mut app, &ctx, Kind::Local, "old accepted query");
        let submitted = Arc::new(LocalSearchSubmission {
            query: "current pending query".into(),
            target: crate::fts_index::SearchTarget::Only(vec![
                crate::fts_index::SourceKind::Filename,
            ]),
            or_mode: true,
        });
        let (_stream, rx) = std::sync::mpsc::channel();
        app.search_pending = Some(SearchPending {
            request: Arc::new(LocalSearchRequest {
                cursor_policy: crate::app::LocalSearchCursorPolicy::Reset,
                submitted: submitted.clone(),
                list_identity: app.local_search_list_identity(),
            }),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(SearchProgressShared::new(0)),
            rx,
        });
        app.search_query = submitted.query.clone();
        app.search_target = submitted.target.clone();
        app.search_or_mode = submitted.or_mode;
        let field = input(Kind::Local, pinned);
        remember_focused(&mut app, &ctx, field);
        depart(&mut app, &ctx, field, false);
        assert!(app.search_pending.is_some());
        assert_eq!(
            app.settings.search_input_history.entries(Kind::Local),
            ["current pending query"]
        );
    }
}

#[test]
fn section1756_search_input_history_metadata_running_result_departure_records_without_completion() {
    for pinned in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        configure_surface(&mut app, pinned);
        let ctx = context();
        executed(&mut app, &ctx, Kind::Metadata, "running metadata query");
        let (_stream, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(SearchProducer::Metadata(
            crate::indexer_manager::SearchHandle {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            },
        ));
        app.global_search.done = false;
        assert_eq!(app.pinned_search_state(Kind::Metadata), State::Running);
        let field = input(Kind::Metadata, pinned);
        remember_focused(&mut app, &ctx, field);
        depart(&mut app, &ctx, field, false);
        assert!(app.global_search.pending.is_some());
        assert!(!app.global_search.done);
        assert_eq!(
            app.settings.search_input_history.entries(Kind::Metadata),
            ["running metadata query"]
        );
    }
}

#[test]
fn section1756_search_input_history_everything_pending_query_precedes_retained_results() {
    for pinned in [false, true] {
        for current_draft in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, pinned);
            let ctx = context();
            executed(&mut app, &ctx, Kind::Everything, "old accepted query");
            let _cancel = start_everything_for_test(&mut app, &ctx, "current pending query");
            app.global_search.everything_draft = if current_draft {
                "current pending query"
            } else {
                "old accepted query"
            }
            .into();
            let field = input(Kind::Everything, pinned);
            remember_focused(&mut app, &ctx, field);
            depart(&mut app, &ctx, field, false);
            assert_eq!(
                app.settings.search_input_history.len(),
                usize::from(current_draft)
            );
            if current_draft {
                assert_eq!(
                    app.settings.search_input_history.entries(Kind::Everything),
                    ["current pending query"]
                );
            }
        }
    }
}

#[test]
fn section1756_search_input_history_rejected_or_disabled_submissions_do_not_record() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            for disabled in [false, true] {
                let _input = crate::key_input::lock_test_input();
                let mut app = crate::app::setup_app_for_test();
                configure_surface(&mut app, pinned);
                app.ensure_search_session(kind);
                let ctx = context();
                let query = if kind == Kind::Everything {
                    "history-query\0"
                } else {
                    "history-query"
                };
                *app.search_draft_mut(kind) = query.into();
                app.favsearch.last_executed = query.into();
                app.settings.save_search_input_history = !disabled;
                app.show_stats_dialog = !disabled;
                begin(&mut app, &ctx, Default::default());
                assert_eq!(
                    app.submit_search_input(&ctx, kind, input(kind, pinned).id()),
                    disabled
                );
                assert_eq!(
                    app.settings.search_input_history.len(),
                    0,
                    "{kind:?}/{pinned}/{disabled}"
                );
                end(&ctx);
            }
        }
    }
}

fn history_keys(keys: &[egui::Key]) -> egui::RawInput {
    #[cfg(windows)]
    crate::key_input::set_test_frame(
        keys.iter()
            .map(|key| crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 0,
                source_viewport: egui::ViewportId::ROOT,
                virtual_key: match key {
                    egui::Key::ArrowDown => 0x28,
                    egui::Key::ArrowUp => 0x26,
                    egui::Key::Enter => 0x0D,
                    _ => unreachable!(),
                },
                scan_code: 0,
                extended: false,
                pressed: true,
                repeat: false,
                ctrl: false,
                shift: false,
                alt: false,
            })
            .collect(),
    );
    egui::RawInput {
        events: keys
            .iter()
            .map(|&key| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect(),
        ..Default::default()
    }
}

/// Use the production bars and backend-sized frames (including egui discard
/// passes), without a desktop window or a GPU renderer.
fn history_pointer_case(
    search: Option<(Kind, bool)>,
    split: bool,
    settle: bool,
    scale: f32,
    hover: bool,
) {
    use egui_kittest::kittest::Queryable as _;
    use std::{cell::RefCell, rc::Rc};

    let _input = crate::key_input::lock_test_input();
    let mut env = crate::app::setup_app_for_test();
    let current = env.tmp.path().join("current");
    std::fs::create_dir(&current).unwrap();
    let targets: Vec<_> = (0..8)
        .map(|index| {
            let path = env.tmp.path().join(format!("target-{index}"));
            std::fs::create_dir(&path).unwrap();
            path
        })
        .collect();
    env.current_folder = Some(current.clone());
    env.address = current.to_string_lossy().into_owned();
    env.active_quick_folder_slot = None;
    env.recent_folders = targets.clone();
    env.items = targets
        .iter()
        .cloned()
        .map(crate::app::GridItem::Folder)
        .collect();
    env.visible_indices = (0..targets.len()).collect();
    env.items_are_drive_list = false;
    env.settings.toolbar_section_order = vec![crate::settings::ToolbarSectionId::Folder];
    env.settings.show_address_bar_history_menu = true;
    env.settings.show_toolbar_facet_filter = true;
    let chosen = if search.is_some_and(|(kind, _)| kind == Kind::Everything) {
        "chosen\0"
    } else {
        "chosen"
    };
    let field = if let Some((kind, pinned)) = search {
        configure_surface(&mut env, pinned);
        env.ensure_search_session(kind);
        env.search_focus_request = false;
        env.favsearch.focus_request = false;
        env.global_search.focus_request = false;
        *env.search_draft_mut(kind) = "draft".into();
        env.favsearch.last_executed = chosen.into();
        env.settings.search_input_history.record(kind, chosen);
        input(kind, pinned).id()
    } else {
        egui::Id::unique("folder_address_input")
    };
    let env = Rc::new(RefCell::new(env));
    let drawn = env.clone();
    let navigation = Rc::new(RefCell::new(None));
    let nav = navigation.clone();
    let mut harness = crate::test_ui::builder()
        .with_size(if scale == 1.5 {
            egui::vec2(728.0, 409.0)
        } else {
            egui::vec2(800.0, 500.0)
        })
        .with_pixels_per_point(scale)
        .with_context_setup(|ctx| {
            crate::ime_focus::install_ime_input_policy(ctx);
            crate::ui_fonts::configure_fonts(ctx);
        })
        .build_ui(move |root| {
            let mut env = drawn.borrow_mut();
            env.update_ime_state(root.ctx());
            crate::test_ui::full_viewport_ui(root, |root| {
                if let Some((kind, pinned)) = search {
                    if pinned {
                        egui::CentralPanel::default().show(root, |ui| {
                            let output = env.draw_pinned_search_section(ui, kind);
                            env.handle_pinned_search_actions(ui.ctx(), output.inner.actions);
                        });
                    } else {
                        match kind {
                            Kind::Local => env.render_search_bar(root),
                            Kind::Container => env.render_favsearch_bar(root),
                            Kind::Metadata | Kind::Everything => env.render_global_search_bar(root),
                        }
                    }
                } else {
                    if let Some(path) = env.render_toolbar(root).1 {
                        *nav.borrow_mut() = Some(path);
                    }
                    env.render_facet_filter_bar(root);
                }
            });
        });
    harness.run_steps(3);
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    if search.is_none() {
        // This suite checks the helper-managed editor's history popup, focus
        // reservation and facet hit ownership. Activate the physical address
        // editor through its production input region before opening that popup.
        let activation = egui::Id::unique("folder_address_breadcrumb_input");
        if harness.ctx.read_response(field).is_none() {
            let pos = harness.ctx.read_response(activation).unwrap().rect.center();
            harness.input_mut().events.extend([
                egui::Event::PointerMoved(pos),
                pointer(pos, true),
                pointer(pos, false),
            ]);
            harness.step();
            harness.step();
        }
        assert!(harness.ctx.read_response(field).is_some());
    }
    let arrow = crate::ui_history_field::arrow_rect_for_test(&harness.ctx, field).center();
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(arrow),
        pointer(arrow, true),
        pointer(arrow, false),
    ]);
    harness.step();
    assert!(
        crate::ui_history_field::is_open_for(&harness.ctx, field),
        "arrow {search:?}/{scale}"
    );
    if settle {
        harness.run_steps(3);
    }
    let layer = egui::LayerId::new(
        egui::Order::Foreground,
        field.with("history_field_popup_area"),
    );
    let rows: Vec<_> = harness.ctx.viewport(|viewport| {
        viewport
            .prev_pass
            .widgets
            .get_layer(layer)
            .filter(|widget| {
                widget.id != layer.id.with("move")
                    && widget.sense.senses_click()
                    && !widget.sense.senses_drag()
                    && !(0usize..20)
                        .any(|index| widget.id == field.with(("history_row_delete", index)))
            })
            .copied()
            .collect()
    });
    assert_eq!(rows.len(), if search.is_some() { 1 } else { targets.len() });
    let (index, pos) = if search.is_none() {
        let field_width = harness
            .ctx
            .viewport(|viewport| viewport.prev_pass.widgets.get(field).unwrap().rect.width());
        assert!(
            rows[0].rect.width() > field_width,
            "popup must extend beyond the address input"
        );
        let size = harness.get_by_label("サイズ").rect();
        rows.iter()
            .enumerate()
            .find_map(|(index, row)| {
                let overlap = row.rect.intersect(size);
                overlap.is_positive().then_some((index, overlap.center()))
            })
            .expect("folder history must overlap the actual facet Size button")
    } else {
        (0, rows[0].rect.center())
    };
    let before = harness.ctx.layer_id_at(pos);
    if hover {
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.step();
        assert!(harness.ctx.read_response(rows[index].id).unwrap().hovered());
    }
    harness
        .input_mut()
        .events
        .extend([egui::Event::PointerMoved(pos), pointer(pos, true)]);
    if split {
        harness.step();
    }
    harness.input_mut().events.push(pointer(pos, false));
    harness.step();
    let diagnostic = format!(
        "{search:?}/split={split}/settle={settle}/scale={scale}, hit={before:?}, row={:?}",
        rows[index]
    );
    if let Some((kind, _)) = search {
        assert_eq!(
            env.borrow_mut().search_draft_mut(kind),
            chosen,
            "{diagnostic}"
        );
    } else {
        assert!(
            matches!(&*navigation.borrow(), Some(crate::ui_main::AddressBarNav::RecentFolder(path)) if crate::folder_tree::path_eq(path, &targets[index])),
            "{diagnostic}: {:?}",
            navigation.borrow()
        );
        assert!(env.borrow().settings.facet_filter.size_preset.is_none());
        assert!(
            !egui::Popup::is_any_open(&harness.ctx),
            "Size menu must stay closed"
        );
    }
    assert!(
        !crate::ui_history_field::is_open_for(&harness.ctx, field),
        "{diagnostic}"
    );
    assert_eq!(
        before,
        Some(layer),
        "{diagnostic}: history must own the hit test"
    );
    assert!(rows[index].enabled && rows[index].visible, "{diagnostic}");
}

#[test]
fn section1756_history_pointer_search_same_frame() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            history_pointer_case(Some((kind, pinned)), false, true, 1.0, false);
        }
    }
}

#[test]
fn section1756_history_pointer_search_no_hover_two_frames() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            history_pointer_case(Some((kind, pinned)), true, true, 1.0, false);
        }
    }
}

#[test]
fn section1756_history_pointer_folder_over_facet() {
    for scale in [1.0, 1.5] {
        history_pointer_case(None, false, true, scale, false);
    }
}

#[test]
fn section1756_history_pointer_folder_over_facet_two_frames() {
    for scale in [1.0, 1.5] {
        history_pointer_case(None, true, true, scale, false);
    }
}

#[test]
fn section1756_history_pointer_immediately_after_open() {
    for search in [None, Some((Kind::Local, false)), Some((Kind::Local, true))] {
        history_pointer_case(search, false, false, 1.5, false);
    }
}

#[test]
fn section1756_history_pointer_immediately_after_open_two_frames() {
    for search in [None, Some((Kind::Local, false)), Some((Kind::Local, true))] {
        history_pointer_case(search, true, false, 1.5, false);
    }
}

#[test]
fn section1756_history_pointer_search_hover_then_fast_click() {
    for pinned in [false, true] {
        history_pointer_case(Some((Kind::Metadata, pinned)), false, true, 1.0, true);
    }
}

fn history_pending_grid_case(
    search: Option<(Kind, bool)>,
    keys: &[egui::Key],
    edit: Option<egui::Event>,
) {
    let _input = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let ctx = context();
    crate::ui_fonts::configure_fonts(&ctx);
    let current = app.tmp.path().join("current");
    let target = app.tmp.path().join("target");
    let after = app.tmp.path().join("after");
    let unsubmitted_address = app.tmp.path().join("unsubmitted-address");
    std::fs::create_dir(&current).unwrap();
    std::fs::create_dir(&target).unwrap();
    std::fs::create_dir(&after).unwrap();
    std::fs::create_dir(&unsubmitted_address).unwrap();
    let draft = if search.is_some_and(|(kind, _)| kind == Kind::Everything) {
        "draft\0"
    } else {
        "draft"
    };
    let chosen = if search.is_some_and(|(kind, _)| kind == Kind::Everything) {
        "chosen\0"
    } else {
        "chosen"
    };
    let field = if let Some((kind, pinned)) = search {
        configure_surface(&mut app, pinned);
        app.ensure_search_session(kind);
        app.search_focus_request = false;
        app.favsearch.focus_request = false;
        app.global_search.focus_request = false;
        *app.search_draft_mut(kind) = draft.into();
        app.favsearch.last_executed = draft.into();
        app.settings.search_input_history.record(kind, chosen);
        input(kind, pinned).id()
    } else {
        app.current_folder = Some(current.clone());
        // §1.999 gives the adopted path a breadcrumb-only history menu with
        // no editor-focus reservation. Keep this regression on the existing
        // TextEdit route: an unsubmitted address differs from the adopted
        // folder, and remains distinct from the saved history destination.
        app.address = unsubmitted_address.to_string_lossy().into_owned();
        app.active_quick_folder_slot = None;
        app.recent_folders = vec![target.clone()];
        assert_eq!(app.recent_folder_entries(), &[target.clone()]);
        app.settings.toolbar_section_order = vec![crate::settings::ToolbarSectionId::Folder];
        app.settings.show_address_bar_history_menu = true;
        egui::Id::unique("folder_address_input")
    };
    app.items = vec![
        crate::app::GridItem::Folder(target.clone()),
        crate::app::GridItem::Folder(current.clone()),
        crate::app::GridItem::Folder(after),
    ];
    // A middle cursor in one column must move for either leaked vertical arrow.
    app.visible_indices = vec![0, 1, 2];
    app.settings.grid_cols = 1;
    app.selected = Some(1);
    let draw = |app: &mut App| {
        if let Some((kind, pinned)) = search {
            render_search(app, &ctx, kind, pinned);
            None
        } else {
            ctx.root_ui(|ui| app.render_toolbar(ui).1)
        }
    };
    let mut initial = history_keys(&[]);
    initial.screen_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(1600.0, 500.0),
    ));
    begin(&mut app, &ctx, initial);
    assert!(draw(&mut app).is_none());
    end(&ctx);
    assert!(ctx.read_response(field).is_some());
    assert!(!ctx.memory(|m| m.has_focus(field)));
    let pos = crate::ui_history_field::arrow_rect_for_test(&ctx, field).center();
    let click = egui::RawInput {
        events: vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        ..Default::default()
    };
    begin(&mut app, &ctx, click);
    assert!(draw(&mut app).is_none());
    assert!(
        !ctx.memory(|m| m.has_focus(field)),
        "test must observe the reservation before helper focus"
    );
    assert_eq!(app.pending_text_input_focus.get().unwrap().widget_id, field);
    assert!(crate::ui_history_field::is_open_for(&ctx, field));
    end(&ctx);
    let mut raw = history_keys(keys);
    if let Some(event) = edit.clone() {
        raw.events.insert(0, event);
    }
    begin(&mut app, &ctx, raw);
    assert!(
        matches!(app.keyboard_owner_for_pass(&ctx), crate::keyboard_input::KeyboardOwner::TextInput { widget_id, phase: crate::keyboard_input::TextInputPhase::PendingFocus, .. } if widget_id == field)
    );
    assert!(
        app.handle_keyboard(&ctx).is_none(),
        "{search:?}/{keys:?}: grid must not open a result"
    );
    assert_eq!(
        app.selected,
        Some(1),
        "{search:?}/{keys:?}: grid must not move selection"
    );
    let nav = draw(&mut app);
    assert!(
        matches!(crate::keyboard_input::cached_keyboard_owner(&ctx), Some(crate::keyboard_input::KeyboardOwner::TextInput {
        widget_id, phase: crate::keyboard_input::TextInputPhase::Focused, ..
    }) if widget_id == field),
        "the same owner must receive actual focus for the rest of this pass"
    );
    assert!(
        app.handle_keyboard(&ctx).is_none(),
        "post-render grid handler must remain blocked"
    );

    for key in keys {
        assert!(
            !ctx.input(|i| i.key_pressed(*key)),
            "history must consume {key:?}"
        );
    }
    #[cfg(windows)]
    assert!(!crate::key_input::pressed_key_down(
        ctx.viewport_id(),
        |edge| matches!(edge.virtual_key, 0x0D | 0x26 | 0x28)
    ));
    if keys.contains(&egui::Key::Enter) {
        assert!(app.pending_text_input_focus.get().is_none());
        assert!(!crate::ui_history_field::is_open_for(&ctx, field));
        if let Some((kind, _)) = search {
            let expected = if keys.contains(&egui::Key::ArrowDown) {
                chosen
            } else {
                draft
            };
            if edit.is_some() {
                assert!(
                    app.search_draft(kind).contains("edit-marker"),
                    "pending input must reach TextEdit before submit"
                );
                assert_eq!(
                    app.settings.search_input_history.entries(kind)[0],
                    app.search_draft(kind)
                );
            } else {
                assert_eq!(app.search_draft(kind), expected);
                assert_eq!(app.settings.search_input_history.entries(kind)[0], expected);
            }
        } else {
            let history_selected = keys.contains(&egui::Key::ArrowDown);
            let expected = if history_selected {
                &target
            } else {
                &unsubmitted_address
            };
            let expected_transport = if history_selected {
                // Selecting a saved history row is the §1.805 recent-folder
                // producer (worker scan, explicit-list intent at dispatch).
                matches!(
                    &nav,
                    Some(crate::ui_main::AddressBarNav::RecentFolder(path))
                        if crate::folder_tree::path_eq(path, expected)
                )
            } else {
                // Enter without a selected history row submits the marked
                // §1.805 address-Enter physical target (search is decided at dispatch).
                matches!(
                    &nav,
                    Some(crate::ui_main::AddressBarNav::AddressEnterPhysical(path))
                        if crate::folder_tree::path_eq(path, expected)
                )
            };
            assert!(
                expected_transport,
                "{keys:?}: normal address/history navigation: {nav:?} expected {expected:?}"
            );
        }
    } else {
        assert!(nav.is_none());
        assert!(ctx.memory(|m| m.has_focus(field)));
        assert!(crate::ui_history_field::is_open_for(&ctx, field));
    }
    end(&ctx);
    if !keys.contains(&egui::Key::Enter) {
        begin(&mut app, &ctx, history_keys(&[]));
        assert!(
            ctx.memory(|m| m.has_focus(field)),
            "reserved arrows must not transfer focus at end_pass"
        );
        assert!(crate::ui_history_field::is_open_for(&ctx, field));
        assert!(draw(&mut app).is_none());
        end(&ctx);
    } else if search.is_none() {
        begin(&mut app, &ctx, history_keys(&[egui::Key::ArrowUp]));
        assert!(!app.address_has_focus);
        assert!(
            !app.shortcuts_blocked_by_text_input(&ctx),
            "address submit must release the next pass"
        );
        assert!(app.handle_keyboard(&ctx).is_none());
        assert_eq!(
            app.selected,
            Some(0),
            "grid keys must resume after address submission"
        );
        end(&ctx);
    }
}

#[test]
fn section1756_history_same_pass_arrow_click_reserves_next_pass_search_keys_before_grid() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            for keys in [
                vec![egui::Key::ArrowDown],
                vec![egui::Key::ArrowUp],
                vec![egui::Key::Enter],
                vec![egui::Key::ArrowDown, egui::Key::Enter],
            ] {
                history_pending_grid_case(Some((kind, pinned)), &keys, None);
            }
        }
    }
}

#[test]
fn section1756_history_same_pass_arrow_click_reserves_next_pass_folder_keys_before_grid() {
    for keys in [
        vec![egui::Key::ArrowDown],
        vec![egui::Key::ArrowUp],
        vec![egui::Key::Enter],
        vec![egui::Key::ArrowDown, egui::Key::Enter],
    ] {
        history_pending_grid_case(None, &keys, None);
    }
}

#[test]
fn section1756_pending_history_text_and_paste_enter_reach_the_editor_before_submit() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            for edit in [
                egui::Event::Text("edit-marker".into()),
                egui::Event::Paste("edit-marker".into()),
            ] {
                history_pending_grid_case(Some((kind, pinned)), &[egui::Key::Enter], Some(edit));
            }
        }
    }
}

#[test]
fn section1756_history_focus_reservation_yields_to_another_fields_arrow_in_both_draw_orders() {
    for reversed in [false, true] {
        for (first, second) in [
            (Kind::Metadata, Kind::Everything),
            (Kind::Everything, Kind::Metadata),
        ] {
            let _input = crate::key_input::lock_test_input();
            let mut app = crate::app::setup_app_for_test();
            configure_surface(&mut app, true);
            let ctx = context();
            crate::ui_fonts::configure_fonts(&ctx);
            app.ensure_search_session(Kind::Everything);
            app.global_search.focus_request = false;
            for kind in [first, second] {
                app.settings.search_input_history.record(kind, "history");
            }
            let order = if reversed {
                [second, first]
            } else {
                [first, second]
            };
            let draw = |app: &mut App| {
                ctx.root_ui(|root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for kind in order {
                                let response = app.draw_pinned_search_section(ui, kind);
                                app.handle_pinned_search_actions(&ctx, response.inner.actions);
                            }
                        });
                    });
                })
            };
            let mut raw = history_keys(&[]);
            raw.screen_rect = Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 400.0),
            ));
            begin(&mut app, &ctx, raw);
            draw(&mut app);
            end(&ctx);
            for kind in [first, second] {
                let pos =
                    crate::ui_history_field::arrow_rect_for_test(&ctx, kind.input_id()).center();
                begin(
                    &mut app,
                    &ctx,
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: true,
                                modifiers: egui::Modifiers::NONE,
                            },
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                );
                app.keyboard_owner_for_pass(&ctx);
                draw(&mut app);
                assert_eq!(
                    app.pending_text_input_focus.get().unwrap().widget_id,
                    kind.input_id()
                );
                assert!(!ctx.memory(|m| m.has_focus(first.input_id()) || m.has_focus(second.input_id())), "outside pointer must supersede pending focus");
                end(&ctx);
            }
            begin(&mut app, &ctx, history_keys(&[egui::Key::ArrowDown]));
            assert!(app.handle_keyboard(&ctx).is_none());
            draw(&mut app);
            assert!(ctx.memory(|m| m.has_focus(second.input_id())));
            assert!(crate::ui_history_field::is_open_for(
                &ctx,
                second.input_id()
            ));
            end(&ctx);
            begin(&mut app, &ctx, history_keys(&[]));
            assert!(ctx.memory(|m| m.has_focus(second.input_id())));
            end(&ctx);
        }
    }
}
