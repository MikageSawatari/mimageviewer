//! Name and license memo use the production modal and App input phases.
use super::*;

enum Field {
    Name,
    Memo,
}

impl Adapter for Field {
    fn label(&self) -> String {
        match self {
            Self::Name => "user upscale name",
            Self::Memo => "user upscale memo",
        }
        .into()
    }

    fn open(&self, app: &mut App, ctx: &egui::Context) {
        app.prepare_user_model_typing_for_test(ctx);
    }

    fn locator(&self) -> Locator {
        Locator::Id(egui::Id::unique(match self {
            Self::Name => "user-upscale-name",
            Self::Memo => "user-upscale-memo",
        }))
    }

    fn draft<'a>(&self, app: &'a App) -> &'a str {
        let (name, memo, _) = app.user_model_typing_state_for_test();
        match self {
            Self::Name => name,
            Self::Memo => memo,
        }
    }

    fn opens_focused(&self) -> bool {
        false
    }
    fn opening_frame(&self) -> u64 {
        DIALOG_OPENING_FRAME
    }

    fn check_idle(&self, app: &App) {
        assert!(app.user_upscale_modal_open());
        assert!(
            app.user_model_typing_state_for_test().2,
            "typing must not register, rename or start inference"
        );
        assert!(
            app.search_pending.is_none()
                && app.favsearch_pending.is_none()
                && app.tag_view_pending.is_none()
                && app.global_search.pending.is_none()
        );
    }
}

fn harness(field: Field) -> Harness<Field> {
    let mut env = fixture();
    let paths = super::search::seed_images(&mut env);
    Harness::new_with_measurement(env, field, paths, false)
}

#[test]
fn typing_user_upscale_name_ascii() {
    harness(Field::Name).type_text("alp");
}
#[test]
fn typing_user_upscale_name_ime() {
    harness(Field::Name).compose_ime(&["k", "か", "かな"], "かな");
}
#[test]
fn typing_user_upscale_memo_ascii() {
    harness(Field::Memo).type_text("alp");
}
#[test]
fn typing_user_upscale_memo_ime() {
    harness(Field::Memo).compose_ime(&["k", "か", "かな"], "かな");
}

fn user_model_frame(
    env: &mut AppTestEnv,
    backend: &mut eframe::HeadlessEpiIntegration,
    events: Vec<egui::Event>,
) {
    probe::begin_frame();
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 900.0),
        )),
        focused: true,
        events: std::iter::once(egui::Event::ModifiersChanged(egui::Modifiers::NONE))
            .chain(events)
            .collect(),
        ..Default::default()
    };
    raw.viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .focused = Some(true);
    backend
        .update(&mut env.app, raw)
        .drop_without_applying_deltas();
    assert!(
        probe::take_actions().is_empty(),
        "name input must not leak into shortcuts"
    );
}

fn check_initial_name_selection(registration: bool) {
    use crate::ime_focus::TextInputDialogState;

    let mut env = fixture();
    let _observations = probe::Session::new();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    crate::ime_focus::install_ime_input_policy(&ctx);
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
    let name_id = egui::Id::unique("user-upscale-name");
    let memo_id = egui::Id::unique("user-upscale-memo");
    let mut frame = |env: &mut AppTestEnv, events: Vec<egui::Event>| {
        user_model_frame(env, &mut backend, events);
    };
    let selection = || {
        let range = egui::TextEdit::load_state(&ctx, name_id)
            .unwrap()
            .cursor
            .char_range()
            .unwrap()
            .as_sorted_char_range();
        range.start.0..range.end.0
    };
    env.prepare_user_model_name_open_for_test(&ctx, registration);
    if registration {
        frame(&mut env, Vec::new());
        assert!(
            !probe::fields().iter().any(|field| field.id == name_id),
            "inspection must not consume the opening focus request before the name is drawn"
        );
        assert_eq!(
            env.user_model_name_open_state_for_test(),
            Some(TextInputDialogState::Closed)
        );
        env.finish_user_model_inspection_for_test();
    } else {
        // Area::begin sizes a brand-new Window invisibly before its first
        // interactive draw. Registration already had this pass while inspecting.
        frame(&mut env, Vec::new());
        let fields: Vec<_> = probe::fields()
            .into_iter()
            .filter(|field| field.id == name_id)
            .collect();
        assert!(
            !fields.is_empty(),
            "the sizing pass must visit the actual name field"
        );
        assert!(
            fields.iter().all(|field| !field.enabled),
            "a new Window's sizing pass must not be interactive"
        );
        assert_eq!(
            env.user_model_name_open_state_for_test(),
            Some(TextInputDialogState::AwaitingFocus)
        );
        assert!(
            !ctx.memory(|memory| memory.has_focus(name_id)),
            "the disabled sizing pass must not acquire name focus"
        );
    }
    // Both routes must select the name on the very first interactive frame,
    // without a click, Ctrl+A, a retry loop or an arbitrary warm-up delay.
    frame(&mut env, Vec::new());
    let original = env.user_model_typing_state_for_test().0.to_owned();
    assert!(!original.is_empty());
    assert!(
        probe::fields()
            .iter()
            .any(|field| field.id == name_id && field.enabled)
    );
    assert!(ctx.memory(|memory| memory.has_focus(name_id)));
    assert_eq!(
        env.user_model_name_open_state_for_test(),
        Some(TextInputDialogState::Open)
    );
    assert_eq!(selection(), 0..original.chars().count());

    frame(&mut env, vec![egui::Event::Text("写".into())]);
    assert_eq!(env.user_model_typing_state_for_test().0, "写");
    assert_eq!(selection(), 1..1);
    frame(&mut env, Vec::new());
    assert_eq!(selection(), 1..1);
    frame(&mut env, vec![egui::Event::Text("真".into())]);
    assert_eq!(env.user_model_typing_state_for_test().0, "写真");
    frame(
        &mut env,
        vec![key(egui::Key::ArrowLeft, true, egui::Modifiers::NONE)],
    );
    frame(
        &mut env,
        vec![key(egui::Key::ArrowLeft, false, egui::Modifiers::NONE)],
    );
    assert_eq!(selection(), 1..1);
    frame(&mut env, vec![egui::Event::Text("新".into())]);
    assert_eq!(env.user_model_typing_state_for_test().0, "写新真");
    assert_eq!(selection(), 2..2);

    if !registration {
        let memo = probe::fields()
            .iter()
            .find(|field| field.id == memo_id)
            .unwrap()
            .rect
            .center();
        frame(
            &mut env,
            vec![egui::Event::PointerMoved(memo), pointer(memo, true)],
        );
        frame(&mut env, vec![pointer(memo, false)]);
        frame(&mut env, Vec::new());
        assert!(
            ctx.memory(|memory| memory.has_focus(memo_id)),
            "later frames must not reclaim name focus"
        );
        assert_eq!(env.user_model_typing_state_for_test().0, "写新真");
    }
}

#[test]
fn typing_user_upscale_rename_selects_initial_name_only_once() {
    check_initial_name_selection(false);
}

#[test]
fn typing_user_upscale_inspection_selects_name_on_first_visible_frame() {
    check_initial_name_selection(true);
}

#[test]
fn typing_user_upscale_pending_name_request_yields_to_other_widget_focus() {
    use crate::ime_focus::TextInputDialogState;

    let mut env = fixture();
    let _observations = probe::Session::new();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    crate::ime_focus::install_ime_input_policy(&ctx);
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
    let name_id = egui::Id::unique("user-upscale-name");
    let memo_id = egui::Id::unique("user-upscale-memo");
    let mut frame = |env: &mut AppTestEnv, events: Vec<egui::Event>| {
        user_model_frame(env, &mut backend, events);
    };

    env.prepare_user_model_name_open_for_test(&ctx, true);
    frame(&mut env, Vec::new()); // The new Window's disabled sizing pass.
    frame(&mut env, Vec::new()); // Interactive inspection, with no name field yet.
    let cancel_focused = || {
        let cancel = probe::target_rect("user-upscale-cancel").unwrap();
        ctx.memory(|memory| memory.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|response| response.rect == cancel)
    };
    // Navigate actual widgets, without activating Cancel or injecting focus.
    for _ in 0..32 {
        frame(
            &mut env,
            vec![key(egui::Key::Tab, true, egui::Modifiers::NONE)],
        );
        frame(
            &mut env,
            vec![key(egui::Key::Tab, false, egui::Modifiers::NONE)],
        );
        if cancel_focused() {
            break;
        }
    }
    assert!(
        cancel_focused(),
        "Tab must reach the inspection's Cancel button"
    );
    assert_eq!(
        env.user_model_name_open_state_for_test(),
        Some(TextInputDialogState::Closed)
    );
    env.finish_user_model_inspection_for_test();
    env.poll_user_upscale_models(&ctx);
    assert_eq!(
        env.user_model_name_open_state_for_test(),
        Some(TextInputDialogState::AwaitingFocus)
    );
    assert!(cancel_focused());

    frame(&mut env, Vec::new());
    assert_eq!(
        env.user_model_name_open_state_for_test(),
        Some(TextInputDialogState::Open),
        "the pending name request must be consumed by the other widget's focus"
    );
    assert!(!ctx.memory(|memory| memory.has_focus(name_id)));
    let original = env.user_model_typing_state_for_test().0.to_owned();
    assert!(!original.is_empty());
    let selection = || {
        egui::TextEdit::load_state(&ctx, name_id)
            .unwrap()
            .cursor
            .char_range()
            .map(|range| {
                let range = range.as_sorted_char_range();
                range.start.0..range.end.0
            })
    };
    let initial_selection = selection();
    assert_ne!(initial_selection, Some(0..original.chars().count()));
    let memo = probe::fields()
        .iter()
        .find(|field| field.id == memo_id && field.enabled)
        .unwrap()
        .rect
        .center();
    frame(
        &mut env,
        vec![egui::Event::PointerMoved(memo), pointer(memo, true)],
    );
    frame(&mut env, vec![pointer(memo, false)]);
    assert!(ctx.memory(|memory| memory.has_focus(memo_id)));
    frame(&mut env, vec![egui::Event::Text("メモ".into())]);
    assert_eq!(env.user_model_typing_state_for_test().1, "メモ");
    frame(
        &mut env,
        vec![key(egui::Key::Escape, true, egui::Modifiers::NONE)],
    );
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
    frame(
        &mut env,
        vec![key(egui::Key::Escape, false, egui::Modifiers::NONE)],
    );
    frame(&mut env, Vec::new());
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
    assert_eq!(selection(), initial_selection);
    assert_eq!(env.user_model_typing_state_for_test().0, original);
    assert!(env.user_upscale_modal_open());
}

#[test]
fn typing_user_upscale_keyboard_reopen_selects_name_on_first_visible_frame() {
    use crate::ime_focus::TextInputDialogState;

    let mut env = fixture();
    let _observations = probe::Session::new();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    crate::ime_focus::install_ime_input_policy(&ctx);
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
    let name_id = egui::Id::unique("user-upscale-name");
    let mut frame = |env: &mut AppTestEnv, events: Vec<egui::Event>| {
        user_model_frame(env, &mut backend, events);
    };

    env.prepare_user_model_name_open_for_test(&ctx, false);
    frame(&mut env, Vec::new()); // Measure the child Window only on its first open.
    frame(&mut env, Vec::new());
    assert!(ctx.memory(|memory| memory.has_focus(name_id)));
    // The parent already has a selected model when the user reopens Rename.
    let view = &mut env.pref_state.as_mut().unwrap().user_models;
    view.selected = Some(view.snapshot.as_ref().unwrap().items[0].id);
    let cancel = probe::target_rect("user-upscale-cancel").unwrap().center();
    frame(
        &mut env,
        vec![egui::Event::PointerMoved(cancel), pointer(cancel, true)],
    );
    frame(&mut env, vec![pointer(cancel, false)]);
    assert!(!env.user_upscale_modal_open());
    frame(&mut env, Vec::new()); // The parent is interactive again.

    let rename_focused = || {
        let rename = probe::target_rect("user-upscale-rename").unwrap();
        ctx.memory(|memory| memory.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|response| response.rect == rename)
    };
    for _ in 0..128 {
        frame(
            &mut env,
            vec![key(egui::Key::Tab, true, egui::Modifiers::NONE)],
        );
        frame(
            &mut env,
            vec![key(egui::Key::Tab, false, egui::Modifiers::NONE)],
        );
        if rename_focused() {
            break;
        }
    }
    assert!(
        rename_focused(),
        "Tab must focus the parent's Rename button"
    );
    let parent_layer = ctx
        .read_response(ctx.memory(|memory| memory.focused()).unwrap())
        .unwrap()
        .layer_id;
    frame(
        &mut env,
        vec![key(egui::Key::Space, true, egui::Modifiers::NONE)],
    );
    assert!(env.user_upscale_modal_open());
    let fields: Vec<_> = probe::fields()
        .into_iter()
        .filter(|field| field.id == name_id)
        .collect();
    assert!(!fields.is_empty());
    assert!(
        fields.iter().all(|field| field.enabled),
        "reopening the measured Window must draw an interactive name immediately"
    );
    assert!(ctx.memory(|memory| memory.has_focus(name_id)));
    assert_ne!(ctx.read_response(name_id).unwrap().layer_id, parent_layer);
    assert_eq!(
        env.user_model_name_open_state_for_test(),
        Some(TextInputDialogState::Open)
    );
    let range = egui::TextEdit::load_state(&ctx, name_id)
        .unwrap()
        .cursor
        .char_range()
        .unwrap()
        .as_sorted_char_range();
    let original = env.user_model_typing_state_for_test().0.to_owned();
    assert!(!original.is_empty());
    assert_eq!(range.start.0..range.end.0, 0..original.chars().count());
    frame(
        &mut env,
        vec![key(egui::Key::Space, false, egui::Modifiers::NONE)],
    );
    frame(&mut env, vec![egui::Event::Text("改名".into())]);
    assert_eq!(env.user_model_typing_state_for_test().0, "改名");
}
