//! §1.999: address activation and editing through real, windowless App frames.
#![cfg(windows)]

use super::phase_c_support::{AppTestEnv, setup_app};
use super::*;
use crate::ime_focus::typing_probe as probe;
use crate::ui_main::AddressBarNav;

fn address_id() -> egui::Id {
    egui::Id::unique("folder_address_input")
}

fn activation_id() -> egui::Id {
    egui::Id::unique("folder_address_breadcrumb_input")
}

fn key_pair(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    [true, false]
        .into_iter()
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        })
        .collect()
}

fn pointer(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn click(pos: egui::Pos2, button: egui::PointerButton) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        pointer(pos, button, true),
        pointer(pos, button, false),
    ]
}

struct Frames {
    env: AppTestEnv,
    backend: eframe::HeadlessEpiIntegration,
    ctx: egui::Context,
    nodes: Vec<(egui::accesskit::NodeId, egui::accesskit::Node)>,
    _observations: probe::Session,
}

impl Frames {
    fn new() -> Self {
        let mut env = setup_app();
        env.initialized = true;
        env.indexer_init = IndexerInit::Unavailable;
        env.settings.update_check_enabled = false;
        env.settings.minimize_to_tray_on_close = false;
        env.settings.show_toolbar_search_local = false;
        env.settings.show_toolbar_search_container = false;
        env.settings.show_toolbar_search_metadata = false;
        env.settings.show_toolbar_search_everything = false;
        env.last_main_focused = true;
        let display = crate::auto_tags::AutoTagDisplaySettings::new(
            crate::auto_tags::AutoTagReadPolicy::from_settings(&env.settings),
            Arc::new(crate::tag_dictionary::TagDictionary::bundled(0)),
            env.settings.auto_tag_name_mode,
        );
        env.auto_tag_dictionary = Some(Box::new(crate::auto_tags::AutoTagDisplayStartup::Ready {
            display,
            warning: None,
        }));
        let folder = env.tmp.path().join("breadcrumb-pages");
        std::fs::create_dir(&folder).unwrap();
        for name in ["first.png", "second.png", "third.png"] {
            image::RgbImage::new(2, 2).save(folder.join(name)).unwrap();
        }
        env.load_folder_and_finish_for_test(folder);
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        crate::ime_focus::install_ime_input_policy(&ctx);
        crate::egui_focus_policy::install_tab_shortcut_focus_policy(&ctx);
        ctx.enable_accesskit();
        let mut frames = Self {
            env,
            backend: eframe::HeadlessEpiIntegration::new(ctx.clone()),
            ctx,
            nodes: Vec::new(),
            _observations: probe::Session::new(),
        };
        // Settle first-pass toolbar measurement before observing input transitions.
        for _ in 0..3 {
            frames.tick(Vec::new());
        }
        assert!(frames.rect(activation_id()).is_some());
        assert!(frames.rect(address_id()).is_none());
        frames
    }

    fn tick(&mut self, events: Vec<egui::Event>) {
        probe::begin_frame();
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or(egui::Modifiers::NONE);
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 900.0),
            )),
            focused: true,
            events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                .chain(events)
                .collect(),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .focused = Some(true);
        let mut output = self.backend.update(&mut self.env.app, raw);
        if let Some(tree) = output.platform_output.accesskit_update.take() {
            self.nodes = tree.nodes;
        }
        output.drop_without_applying_deltas();
    }

    fn rect(&self, id: egui::Id) -> Option<egui::Rect> {
        self.ctx.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(_, widgets)| widgets.iter())
                .find(|widget| widget.id == id)
                .map(|widget| widget.rect)
        })
    }

    fn button_rect(&self, label: &str) -> egui::Rect {
        let (node, _) = self
            .nodes
            .iter()
            .find(|(_, node)| node.role() == egui::Role::Button && node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing button: {label}"));
        // TreeUpdate contains the original local egui ID, as in facet_835.
        let id = unsafe { egui::Id::from_high_entropy_bits(node.0) };
        self.rect(id)
            .expect("button must have a current widget rect")
    }

    fn assert_focus_contract(&self) {
        assert!(self.env.address_breadcrumb_edit.is_some());
        assert_eq!(
            self.ctx.memory(|memory| memory.focused()),
            Some(address_id())
        );
        assert_eq!(egui_ime::focused_text_input(&self.ctx), Some(address_id()));
    }

    fn assert_all_selected(&self) {
        let range = egui::TextEdit::load_state(&self.ctx, address_id())
            .unwrap()
            .cursor
            .char_range()
            .unwrap()
            .as_sorted_char_range();
        assert_eq!(range.start.0, 0);
        assert_eq!(range.end.0, self.env.address.chars().count());
    }

    fn assert_fallback_editor(&self) {
        assert!(self.env.address_breadcrumb_edit.is_none());
        assert!(self.rect(address_id()).is_some());
        assert!(self.rect(activation_id()).is_none());
        assert_eq!(
            self.ctx.memory(|memory| memory.focused()),
            Some(address_id())
        );
        assert_eq!(egui_ime::focused_text_input(&self.ctx), Some(address_id()));
    }

    fn type_current_path_in_fallback_editor(&mut self) -> String {
        let current = self
            .env
            .effective_folder()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        self.env.address = "unresolved address draft".into();
        self.tick(Vec::new());
        let pos = self.rect(address_id()).unwrap().center();
        self.tick(click(pos, egui::PointerButton::Primary));
        self.tick(key_pair(
            egui::Key::A,
            egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        ));
        let mut typed = String::new();
        for ch in current.chars() {
            typed.push(ch);
            self.tick(vec![egui::Event::Text(ch.to_string())]);
            assert_eq!(self.env.address, typed);
            self.assert_fallback_editor();
        }
        // The next pass used to replace this focused editor with breadcrumbs.
        self.tick(Vec::new());
        self.assert_fallback_editor();
        current
    }

    fn activate(&mut self, button: egui::PointerButton) {
        let pos = self.rect(activation_id()).unwrap().center();
        self.tick(click(pos, button));
        // Release pass keeps the region; focus and selection precede TextEdit's draw.
        assert!(self.rect(activation_id()).is_some());
        assert!(self.rect(address_id()).is_none());
        self.assert_focus_contract();
        self.assert_all_selected();
    }
}

#[test]
fn click_prepares_selection_then_first_text_frame_replaces_full_path() {
    let mut h = Frames::new();
    let selected = h.env.selected;
    h.activate(egui::PointerButton::Primary);
    h.tick(vec![egui::Event::Text("replacement".into())]);
    h.assert_focus_contract();
    assert!(h.rect(address_id()).is_some());
    assert_eq!(h.env.address, "replacement");
    assert_eq!(h.env.selected, selected);
    assert!(h.env.checked.is_empty());
    assert!(h.env.fullscreen_idx.is_none());
    assert!(probe::take_actions().is_empty());
}

#[test]
fn first_paste_frame_replaces_path_and_does_not_paste_into_grid() {
    for with_ctrl_v in [false, true] {
        let mut h = Frames::new();
        let selected = h.env.selected;
        let generation = h.env.items_generation;
        h.activate(egui::PointerButton::Primary);
        let mut events = if with_ctrl_v {
            key_pair(
                egui::Key::V,
                egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
            )
        } else {
            Vec::new()
        };
        events.push(egui::Event::Paste("pasted path".into()));
        h.tick(events);
        h.assert_focus_contract();
        assert_eq!(h.env.address, "pasted path");
        assert_eq!(h.env.items_generation, generation);
        assert_eq!(h.env.selected, selected);
        assert!(h.env.checked.is_empty());
        assert!(probe::take_actions().is_empty());
    }
}

#[test]
fn first_arrow_frame_keeps_text_focus_and_grid_selection() {
    for key in [
        egui::Key::ArrowDown,
        egui::Key::ArrowLeft,
        egui::Key::ArrowRight,
    ] {
        let mut h = Frames::new();
        let selected = h.env.selected;
        h.activate(egui::PointerButton::Primary);
        h.tick(key_pair(key, egui::Modifiers::NONE));
        h.assert_focus_contract();
        assert_eq!(h.env.selected, selected, "{key:?}");
        assert!(h.env.checked.is_empty());
        assert!(probe::take_actions().is_empty());
    }
}

#[test]
fn press_and_release_in_separate_frames_enters_only_after_release() {
    let mut h = Frames::new();
    let pos = h.rect(activation_id()).unwrap().center();
    h.tick(vec![
        egui::Event::PointerMoved(pos),
        pointer(pos, egui::PointerButton::Primary, true),
    ]);
    assert!(h.env.address_breadcrumb_edit.is_none());
    assert_ne!(h.ctx.memory(|memory| memory.focused()), Some(address_id()));
    h.tick(vec![pointer(pos, egui::PointerButton::Primary, false)]);
    h.assert_focus_contract();
    assert!(h.rect(address_id()).is_none());
    h.tick(Vec::new());
    h.assert_focus_contract();
    h.assert_all_selected();
    assert!(h.rect(address_id()).is_some());
}

#[test]
fn escape_restores_original_address_and_breadcrumb_buttons() {
    let mut h = Frames::new();
    let original = h.env.address.clone();
    h.activate(egui::PointerButton::Primary);
    h.tick(vec![egui::Event::Text("discard me".into())]);
    h.tick(key_pair(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(h.env.address_breadcrumb_edit.is_none());
    assert_eq!(h.env.address, original);
    h.tick(Vec::new());
    assert!(h.rect(activation_id()).is_some());
    assert!(h.rect(address_id()).is_none());
}

#[test]
fn outside_click_restores_original_address_after_focus_loss() {
    let mut h = Frames::new();
    let original = h.env.address.clone();
    h.activate(egui::PointerButton::Primary);
    h.tick(vec![egui::Event::Text("discard me".into())]);
    h.tick(click(
        egui::pos2(1580.0, 870.0),
        egui::PointerButton::Primary,
    ));
    assert!(h.env.address_breadcrumb_edit.is_none());
    assert_eq!(h.env.address, original);
}

#[test]
fn secondary_activation_enters_edit_without_opening_popup() {
    let mut h = Frames::new();
    h.activate(egui::PointerButton::Secondary);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    h.tick(Vec::new());
    h.assert_focus_contract();
    h.assert_all_selected();
    assert!(!egui::Popup::is_any_open(&h.ctx));
}

#[test]
fn text_context_menu_and_its_escape_keep_address_editing() {
    let mut h = Frames::new();
    h.activate(egui::PointerButton::Primary);
    h.tick(vec![egui::Event::Text("keep editing".into())]);
    let pos = h.rect(address_id()).unwrap().center();
    h.tick(click(pos, egui::PointerButton::Secondary));
    assert!(egui::Popup::is_any_open(&h.ctx));
    assert!(h.env.address_breadcrumb_edit.is_some());
    // Popup ownership must keep editing alive even if text no longer owns focus.
    h.ctx
        .memory_mut(|memory| memory.surrender_focus(address_id()));
    h.tick(Vec::new());
    assert!(egui::Popup::is_any_open(&h.ctx));
    assert!(h.env.address_breadcrumb_edit.is_some());
    h.tick(key_pair(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert!(h.env.address_breadcrumb_edit.is_some());
    assert_eq!(h.env.address, "keep editing");
}

#[test]
fn accessibility_click_activates_edit_but_tab_does_not() {
    let mut h = Frames::new();
    let selected = h.env.selected;
    let focused = h.ctx.memory(|memory| memory.focused());
    h.tick(key_pair(egui::Key::Tab, egui::Modifiers::NONE));
    assert!(h.env.address_breadcrumb_edit.is_none());
    assert!(h.rect(address_id()).is_none());
    assert_eq!(h.env.selected, selected);
    assert_eq!(h.ctx.memory(|memory| memory.focused()), focused);
    h.tick(vec![egui::Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_node: activation_id().accesskit_id(),
            target_tree: egui::accesskit::TreeId::ROOT,
            data: None,
        },
    )]);
    h.assert_focus_contract();
    h.tick(Vec::new());
    h.assert_focus_contract();
    h.assert_all_selected();
    assert!(h.rect(address_id()).is_some());
}

#[test]
fn finish_edit_preserves_new_folder_and_same_folder_generation_adoption() {
    for change_folder in [false, true] {
        let mut app = setup_app();
        let original = app.tmp.path().join("original");
        std::fs::create_dir(&original).unwrap();
        app.load_folder_and_finish_for_test(original.clone());
        app.begin_address_breadcrumb_edit(&egui::Context::default());
        if change_folder {
            let target = app.tmp.path().join("new-folder");
            std::fs::create_dir(&target).unwrap();
            app.load_folder_and_finish_for_test(target);
        } else {
            app.install_new_items(Vec::new(), Vec::new());
            app.address = "same folder adopted a new list".into();
            assert_eq!(app.effective_folder(), Some(original));
        }
        let adopted_address = app.address.clone();
        app.finish_address_breadcrumb_edit();
        assert!(app.address_breadcrumb_edit.is_none());
        assert_eq!(app.address, adopted_address);
    }
}

#[test]
fn zip_list_adoption_keeps_new_address_when_edit_finishes() {
    let mut app = setup_app();
    let archive = app.tmp.path().join("archive.zip");
    let tree = Arc::new(crate::zip_tree::ZipTree::build(
        archive.clone(),
        vec![crate::zip_loader::ZipImageEntry {
            entry_name: "chapter/page.png".into(),
            uncompressed_size: 0,
            mtime: 0,
            container_ancestry: Vec::new(),
        }],
    ));
    app.current_folder = Some(archive.clone());
    app.address = archive.to_string_lossy().into_owned();
    app.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree));
    app.begin_address_breadcrumb_edit(&egui::Context::default());
    let generation = app.items_generation;
    let folder = app.effective_folder();
    // Both ZIP adoption producers install their list before updating its address.
    app.install_new_items(Vec::new(), Vec::new());
    app.zip_nav.as_mut().unwrap().enter("chapter/");
    app.update_zip_nav_address();
    assert_ne!(app.items_generation, generation);
    assert_eq!(app.effective_folder(), folder);
    let adopted = app.address.clone();
    assert!(adopted.contains(" > chapter"));
    app.finish_address_breadcrumb_edit();
    assert_eq!(app.address, adopted);
}

#[test]
fn breadcrumb_dispatch_uses_address_enter_worker_route_at_both_dispatchers() {
    for immediate in [false, true] {
        for breadcrumb in [false, true] {
            let mut app = setup_app();
            app.active_quick_folder_slot = None;
            let origin = app.tmp.path().join("origin");
            let target = app.tmp.path().join("target");
            std::fs::create_dir(&origin).unwrap();
            std::fs::create_dir(&target).unwrap();
            image::RgbImage::new(2, 2)
                .save(target.join("page.png"))
                .unwrap();
            app.load_folder_and_finish_for_test(origin.clone());
            let before = folder_scan::caller_scan_count_for_test();
            let navigation = if breadcrumb {
                AddressBarNav::Breadcrumb(target.clone())
            } else {
                AddressBarNav::AddressEnterPhysical(target.clone())
            };
            if immediate {
                app.dispatch_main_input_nav_immediate(navigation, false);
            } else {
                app.post_render_main_navigation(
                    &egui::Context::default(),
                    update_phases::MainFrameNavigation {
                        address_nav: Some(navigation),
                        ..Default::default()
                    },
                );
            }
            assert_eq!(folder_scan::caller_scan_count_for_test(), before);
            assert_eq!(app.current_folder.as_ref(), Some(&origin));
            assert!(app.direct_navigation_scan_pending());
            app.finish_direct_navigation_scan_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&target));
            assert_eq!(app.address, target.to_string_lossy());
            assert_eq!(app.folder_nav_back_stack.len(), 1);
            assert!(
                app.items
                    .iter()
                    .any(|item| matches!(item, GridItem::Image(_)))
            );
            assert_eq!(folder_scan::caller_scan_count_for_test(), before);
        }
    }
}

#[test]
fn enter_submits_edited_path_through_worker_without_opening_grid_image() {
    let mut h = Frames::new();
    let target = h.env.tmp.path().join("typed-target");
    std::fs::create_dir(&target).unwrap();
    h.activate(egui::PointerButton::Primary);
    h.tick(vec![egui::Event::Paste(
        target.to_string_lossy().into_owned(),
    )]);
    h.tick(key_pair(egui::Key::Enter, egui::Modifiers::NONE));
    assert!(h.env.address_breadcrumb_edit.is_none());
    assert!(h.env.fullscreen_idx.is_none());
    h.env.finish_direct_navigation_scan_for_test();
    assert_eq!(h.env.current_folder.as_ref(), Some(&target));
    assert_eq!(h.env.address, target.to_string_lossy());
}

#[test]
fn explanatory_address_keeps_existing_text_input_operation() {
    let mut h = Frames::new();
    h.env.address = "search result description".into();
    h.tick(Vec::new());
    assert!(h.rect(activation_id()).is_none());
    let pos = h.rect(address_id()).unwrap().center();
    h.tick(click(pos, egui::PointerButton::Primary));
    h.tick(key_pair(
        egui::Key::A,
        egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
    ));
    h.tick(vec![egui::Event::Text("fallback edit".into())]);
    assert_eq!(h.env.address, "fallback edit");
    assert!(h.env.address_breadcrumb_edit.is_none());
    assert!(h.env.checked.is_empty());
}

#[test]
fn fallback_matching_current_path_keeps_editor_for_more_text() {
    let mut h = Frames::new();
    let selected = h.env.selected;
    let generation = h.env.items_generation;
    let current = h.type_current_path_in_fallback_editor();
    h.tick(vec![egui::Event::Text("_draft".into())]);
    h.assert_fallback_editor();
    assert_eq!(h.env.address, format!("{current}_draft"));
    assert_eq!(h.env.selected, selected);
    assert_eq!(h.env.items_generation, generation);
    assert!(h.env.fullscreen_idx.is_none());
    h.tick(key_pair(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(
        h.env.address,
        format!("{current}_draft"),
        "fallback edits have no breadcrumb entry to restore"
    );
}

#[test]
fn fallback_matching_current_path_enter_reaches_worker_navigation() {
    let mut h = Frames::new();
    let current = h.type_current_path_in_fallback_editor();
    let before = folder_scan::caller_scan_count_for_test();
    h.tick(key_pair(egui::Key::Enter, egui::Modifiers::NONE));
    assert!(h.env.direct_navigation_scan_pending());
    assert_eq!(folder_scan::caller_scan_count_for_test(), before);
    assert!(h.env.fullscreen_idx.is_none());
    h.env.finish_direct_navigation_scan_for_test();
    assert_eq!(h.env.effective_folder().unwrap().to_string_lossy(), current);
    assert!(h.env.address_breadcrumb_edit.is_none());
}

#[test]
fn fallback_matching_path_context_menu_escape_keeps_editor() {
    let mut h = Frames::new();
    let current = h.type_current_path_in_fallback_editor();
    let pos = h.rect(address_id()).unwrap().center();
    h.tick(click(pos, egui::PointerButton::Secondary));
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.ctx
        .memory_mut(|memory| memory.surrender_focus(address_id()));
    h.tick(Vec::new());
    assert!(h.rect(address_id()).is_some());
    assert!(h.rect(activation_id()).is_none());
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.tick(key_pair(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(!egui::Popup::is_any_open(&h.ctx));
    h.tick(key_pair(
        egui::Key::A,
        egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
    ));
    h.tick(vec![egui::Event::Text(format!("{current}_after_menu"))]);
    h.assert_fallback_editor();
    assert_eq!(h.env.address, format!("{current}_after_menu"));
}

#[test]
fn fallback_matching_path_keeps_editor_for_helper_focus_recovery() {
    let mut h = Frames::new();
    let current = h.type_current_path_in_fallback_editor();
    let selected = h.env.selected;
    h.ctx
        .memory_mut(|memory| memory.surrender_focus(address_id()));
    h.tick(key_pair(egui::Key::ArrowLeft, egui::Modifiers::NONE));
    h.assert_fallback_editor();
    assert_eq!(h.env.address, current);
    assert_eq!(h.env.selected, selected);
}

#[test]
fn fallback_matching_path_returns_to_breadcrumbs_after_focus_ends() {
    for escape in [false, true] {
        let mut h = Frames::new();
        let current = h.type_current_path_in_fallback_editor();
        if escape {
            h.tick(key_pair(egui::Key::Escape, egui::Modifiers::NONE));
        } else {
            h.tick(click(
                egui::pos2(1590.0, 890.0),
                egui::PointerButton::Primary,
            ));
        }
        h.tick(Vec::new());
        assert_eq!(h.env.address, current);
        assert!(h.env.address_breadcrumb_edit.is_none());
        assert!(h.rect(address_id()).is_none());
        assert!(h.rect(activation_id()).is_some());
    }
}

#[test]
fn absent_effective_folder_and_drive_list_keep_existing_editor() {
    for drive_list in [false, true] {
        let mut h = Frames::new();
        if drive_list {
            h.env.items_are_drive_list = true;
        } else {
            h.env.current_folder = None;
        }
        assert!(h.env.effective_folder().is_none());
        h.tick(Vec::new());
        assert!(h.rect(activation_id()).is_none());
        assert!(h.rect(address_id()).is_some());
        assert!(h.env.address_breadcrumb_edit.is_none());
    }
}

#[test]
fn adopted_directory_kind_wins_over_zip_suffix_and_conversion_uses_source_kind() {
    let mut app = setup_app();
    let folder = app.tmp.path().join("photos.zip");
    std::fs::create_dir(&folder).unwrap();
    app.load_folder(folder.clone());
    // Native ZIP paths enter the physical-history preflight owner, which
    // classifies this real directory before adopting its listing.
    super::phase_c_folder_nav_history_tests::finish_staged_physical_history_for_test(&mut app);
    app.finish_page_identity_preparation_for_test();
    assert_eq!(app.effective_folder(), Some(folder));
    assert!(app.address_breadcrumb_last_is_folder());
    let source = app.tmp.path().join("book.7z");
    app.archive_source_override = Some(source.clone());
    assert_eq!(app.effective_folder(), Some(source));
    assert!(!app.address_breadcrumb_last_is_folder());
}

#[test]
fn drag_activation_waits_for_release_then_selects_full_path() {
    let mut h = Frames::new();
    let rect = h.rect(activation_id()).unwrap();
    let start = rect.center() - egui::vec2(10.0, 0.0);
    let end = rect.center() + egui::vec2(10.0, 0.0);
    h.tick(vec![
        egui::Event::PointerMoved(start),
        pointer(start, egui::PointerButton::Primary, true),
    ]);
    h.tick(vec![egui::Event::PointerMoved(end)]);
    assert!(h.env.address_breadcrumb_edit.is_none());
    h.tick(vec![pointer(end, egui::PointerButton::Primary, false)]);
    h.assert_focus_contract();
    h.tick(Vec::new());
    h.assert_all_selected();
    h.assert_focus_contract();
}

#[test]
fn omitted_address_pass_loses_focus_and_finishes_edit_on_return() {
    let mut h = Frames::new();
    let original = h.env.address.clone();
    h.activate(egui::PointerButton::Primary);
    h.tick(vec![egui::Event::Text("abandoned draft".into())]);
    h.env.settings.show_toolbar_folder = false;
    h.tick(Vec::new());
    assert!(h.rect(address_id()).is_none());
    assert!(h.rect(activation_id()).is_none());
    assert!(h.env.address_breadcrumb_edit.is_some());
    assert_ne!(h.ctx.memory(|memory| memory.focused()), Some(address_id()));
    h.env.settings.show_toolbar_folder = true;
    h.tick(Vec::new());
    assert!(h.env.address_breadcrumb_edit.is_none());
    assert_eq!(h.env.address, original);
    h.tick(Vec::new());
    assert!(h.rect(activation_id()).is_some());
}

#[test]
fn global_local_search_and_snapshot_exclude_breadcrumbs_even_for_matching_path() {
    for mode in ["global", "favorite", "tags", "local", "snapshot"] {
        let mut h = Frames::new();
        match mode {
            "global" => h.env.global_search.active = true,
            "favorite" => h.env.favsearch.active = true,
            "tags" => h.env.tag_view.active = true,
            "local" => h.env.show_search_bar = true,
            "snapshot" => {
                h.env
                    .activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
                h.env.finish_page_identity_preparation_for_test();
                assert!(h.env.is_snapshot_active());
            }
            _ => unreachable!(),
        }
        h.env.address = h
            .env
            .effective_folder()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        h.tick(Vec::new());
        assert!(h.rect(activation_id()).is_none(), "{mode}");
        assert!(h.rect(address_id()).is_some(), "{mode}");
        assert!(h.env.address_breadcrumb_edit.is_none(), "{mode}");
    }
}

#[test]
fn empty_document_listing_keeps_final_segment_without_submenu() {
    let mut app = setup_app();
    let document = app.tmp.path().join("empty.pdf");
    app.current_folder = Some(document.clone());
    app.current_folder_signature = None;
    app.current_folder_last_mtime = None;
    app.install_new_items(Vec::new(), Vec::new());
    app.projection_recipe = book_materialization::ProjectionRecipe::Book(
        book_materialization::BookScope::Document(document),
    );
    assert!(app.items.is_empty());
    assert!(!app.address_breadcrumb_last_is_folder());
}

#[test]
fn early_mounted_zip_pending_is_a_leaf_without_changing_display_conditions() {
    let mut app = setup_app();
    let zip_path = app.tmp.path().join("loading.zip");
    let (_tx, rx) = mpsc::channel();
    app.current_folder = Some(zip_path.clone());
    app.address = zip_path.to_string_lossy().into_owned();
    app.items.clear();
    app.zip_nav = None;
    app.current_folder_last_mtime = None;
    app.current_folder_signature = None;
    app.projection_recipe = book_materialization::ProjectionRecipe::OrdinaryList;
    app.zip_enumerate_pending = Some(Box::new(ZipEnumeratePending {
        auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
        zip_path,
        presentation: ZipEnumerationPresentation::Existing(StartupListIntent::ExplicitList),
        input_seq: 0,
        cancel: Arc::new(AtomicBool::new(false)),
        rx,
    }));
    assert_eq!(
        app.address,
        app.effective_folder().unwrap().to_string_lossy()
    );
    assert!(!app.address_breadcrumb_last_is_folder());
    app.current_folder = Some(app.tmp.path().join("unrelated"));
    assert!(
        app.address_breadcrumb_last_is_folder(),
        "a pending sibling must not classify this folder"
    );
}

#[test]
fn breadcrumb_history_opens_without_edit_or_focus_reservation_and_navigates_recent() {
    let mut h = Frames::new();
    h.env.active_quick_folder_slot = None;
    let target = h.env.tmp.path().join("recent-target");
    std::fs::create_dir(&target).unwrap();
    h.env.recent_folders = vec![target.clone()];
    h.env.settings.show_address_bar_history_menu = true;
    h.tick(Vec::new());
    let selected = h.env.selected;
    let arrow = crate::ui_history_field::arrow_rect_for_test(&h.ctx, address_id());
    h.tick(click(arrow.center(), egui::PointerButton::Primary));
    h.tick(Vec::new());
    assert!(egui::Popup::is_any_open(&h.ctx));
    assert!(h.env.address_breadcrumb_edit.is_none());
    assert!(h.env.pending_text_input_focus.get().is_none());
    assert!(h.rect(activation_id()).is_some());
    assert!(h.rect(address_id()).is_none());
    h.tick(key_pair(egui::Key::ArrowDown, egui::Modifiers::NONE));
    assert_eq!(h.env.selected, selected);
    h.tick(key_pair(egui::Key::Enter, egui::Modifiers::NONE));
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert!(h.env.address_breadcrumb_edit.is_none());
    h.env.settle_open_path_classification_for_test();
    h.env.finish_direct_navigation_scan_for_test();
    h.env.finish_page_identity_preparation_for_test();
    assert_eq!(h.env.effective_folder(), Some(target));
}

#[test]
fn breadcrumb_drive_menu_selection_dispatches_physical_main_worker() {
    for enter in [false, true] {
        let mut h = Frames::new();
        h.env.active_quick_folder_slot = None;
        let origin = h.env.current_folder.clone();
        let target = h.env.tmp.path().join("fixed-drive-root");
        std::fs::create_dir(&target).unwrap();
        image::RgbImage::new(2, 2)
            .save(target.join("page.png"))
            .unwrap();
        h.env.breadcrumb_listings = Some(
            crate::ui_main::address_breadcrumb::drive_listings_for_test(vec![target.clone()]),
        );
        let rect = h.button_rect("ドライブ");
        h.tick(click(rect.center(), egui::PointerButton::Primary));
        // The opening pass is the popup's sizing pass; read rows from a laid-out pass.
        h.tick(Vec::new());
        assert!(egui::Popup::is_any_open(&h.ctx));
        let (row_id, row_rect) = h
            .ctx
            .data(|data| {
                data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                    "breadcrumb_test_row",
                    &target,
                )))
            })
            .unwrap();
        let before = folder_scan::caller_scan_count_for_test();
        let probes_before = crate::folder_tree::navigation_path_probe_count_for_test();
        if enter {
            h.ctx.memory_mut(|memory| memory.request_focus(row_id));
            h.tick(Vec::new());
            assert!(h.ctx.memory(|memory| memory.has_focus(row_id)));
            h.tick(key_pair(egui::Key::Enter, egui::Modifiers::NONE));
        } else {
            h.tick(click(row_rect.center(), egui::PointerButton::Primary));
        }
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert_eq!(folder_scan::caller_scan_count_for_test(), before);
        assert_eq!(
            crate::folder_tree::navigation_path_probe_count_for_test(),
            probes_before
        );
        assert_eq!(h.env.current_folder, origin);
        assert!(h.env.direct_navigation_scan_pending());
        assert!(h.env.address_breadcrumb_edit.is_none());
        assert!(h.env.pending_text_input_focus.get().is_none());
        h.env.finish_direct_navigation_scan_for_test();
        h.env.finish_page_identity_preparation_for_test();
        assert_eq!(h.env.effective_folder(), Some(target.clone()));
        assert_eq!(h.env.address, target.to_string_lossy());
        assert!(
            h.env
                .items
                .iter()
                .any(|item| matches!(item, GridItem::Image(_)))
        );
        assert_eq!(folder_scan::caller_scan_count_for_test(), before);
        assert_eq!(
            crate::folder_tree::navigation_path_probe_count_for_test(),
            probes_before
        );
    }
}

fn breadcrumb_popup_opener(menu: &str) -> (Frames, egui::Rect) {
    let mut h = Frames::new();
    let mut folder = h.env.current_folder.clone().unwrap();
    if menu == "children" {
        std::fs::create_dir(folder.join("child")).unwrap();
    } else if menu == "overflow" {
        for depth in 0..80 {
            folder.push(format!("ancestor{depth:03}"));
        }
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbImage::new(2, 2).save(folder.join(name)).unwrap();
        }
    }
    h.env.load_folder_and_finish_for_test(folder.clone());
    h.env.active_quick_folder_slot = None;
    h.env.recent_folders = vec![h.env.tmp.path().to_path_buf()];
    h.env.settings.show_address_bar_history_menu = true;
    for _ in 0..3 {
        h.tick(Vec::new());
    }
    let label = match menu {
        "history" => "入力履歴".to_owned(),
        "drives" => "ドライブ".to_owned(),
        "children" => format!(
            "子の場所: {}",
            folder.file_name().unwrap().to_string_lossy()
        ),
        "overflow" => "…".to_owned(),
        _ => unreachable!(),
    };
    if menu == "drives" {
        h.env.breadcrumb_listings =
            Some(crate::ui_main::address_breadcrumb::drive_listings_for_test(
                vec![h.env.tmp.path().join("fixed-drive")],
            ));
    }
    let rect = h.button_rect(&label);
    (h, rect)
}

fn unfocused_breadcrumb_popup(menu: &str) -> Frames {
    let (mut h, rect) = breadcrumb_popup_opener(menu);
    h.tick(click(rect.center(), egui::PointerButton::Primary));
    h.tick(Vec::new());
    assert!(egui::Popup::is_any_open(&h.ctx), "{menu}");
    // Do not let FocusedUi mask the main popup owner in handler-level tests.
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.tick(Vec::new());
    assert!(h.ctx.memory(|memory| memory.focused()).is_none(), "{menu}");
    assert_eq!(
        h.env.keyboard_owner_for_pass(&h.ctx),
        crate::keyboard_input::KeyboardOwner::MainPopup {
            viewport: egui::ViewportId::ROOT
        }
    );
    h
}

#[test]
fn breadcrumb_opening_click_claims_same_batch_f12_delete_and_grid_shortcuts() {
    use crate::keymap::{Chord, KeyAction as Action, KeyName};
    for menu in ["history", "children", "overflow", "drives"] {
        for (action, key, name, modifiers) in [
            (
                Action::ToggleDetachedViewerMode,
                egui::Key::F12,
                KeyName::F12,
                egui::Modifiers::NONE,
            ),
            (
                Action::GridDelete,
                egui::Key::Delete,
                KeyName::Delete,
                egui::Modifiers::NONE,
            ),
            (
                Action::GridSelectAll,
                egui::Key::A,
                KeyName::A,
                egui::Modifiers::CTRL,
            ),
        ] {
            let (mut h, rect) = breadcrumb_popup_opener(menu);
            let chord = if modifiers.ctrl {
                Chord::ctrl(name)
            } else {
                Chord::key(name)
            };
            assert!(h.env.keymap.effective_chords(action).contains(&chord));
            assert!(!egui::Popup::is_any_open(&h.ctx));
            assert!(h.ctx.memory(|memory| memory.focused()).is_none());
            let selected = h.env.selected;
            let folder = h.env.current_folder.clone();
            let generation = h.env.items_generation;
            let detached_enabled = h.env.settings.detached_viewer_enabled;
            let _ = probe::take_actions();
            // One actual App input batch, with no settling pass after opening.
            let mut events = click(rect.center(), egui::PointerButton::Primary);
            events.extend(key_pair(key, modifiers));
            h.tick(events);
            assert!(
                probe::take_actions().is_empty(),
                "{menu}: opening batch dispatched {action:?} behind the popup"
            );
            assert!(egui::Popup::is_any_open(&h.ctx), "{menu}: {action:?}");
            assert_eq!(
                h.env.keyboard_owner_for_pass(&h.ctx),
                crate::keyboard_input::KeyboardOwner::MainPopup {
                    viewport: egui::ViewportId::ROOT
                }
            );
            assert_eq!(h.env.selected, selected);
            assert_eq!(h.env.current_folder, folder);
            assert_eq!(h.env.items_generation, generation);
            assert!(h.env.checked.is_empty());
            assert!(!h.env.show_delete_confirm);
            assert!(h.env.delete_pending.is_none());
            assert!(h.env.fullscreen_idx.is_none());
            assert_eq!(h.env.settings.detached_viewer_enabled, detached_enabled);
            h.tick(key_pair(egui::Key::Escape, egui::Modifiers::NONE));
            h.tick(Vec::new());
            assert!(!egui::Popup::is_any_open(&h.ctx));
            assert!(
                !h.env
                    .keyboard_owner_for_pass(&h.ctx)
                    .blocks_legacy_keymap_shortcuts()
            );
            h.tick(key_pair(egui::Key::A, egui::Modifiers::CTRL));
            assert!(
                !h.env.checked.is_empty(),
                "{menu}: grid resumes after close"
            );
        }
    }
}

#[test]
fn breadcrumb_open_and_escape_same_batch_releases_owner_next_pass() {
    for menu in ["history", "children", "overflow", "drives"] {
        let (mut h, rect) = breadcrumb_popup_opener(menu);
        let selected = h.env.selected;
        let folder = h.env.current_folder.clone();
        let generation = h.env.items_generation;
        let _ = probe::take_actions();
        let mut events = click(rect.center(), egui::PointerButton::Primary);
        events.extend(key_pair(egui::Key::Escape, egui::Modifiers::NONE));
        events.extend(key_pair(egui::Key::Delete, egui::Modifiers::NONE));
        h.tick(events);
        assert!(!egui::Popup::is_any_open(&h.ctx), "{menu}");
        // Headless update has ended the pass. A fresh owner lookup must not
        // inherit the claim made while the now-closed menu was being drawn.
        assert!(!matches!(
            h.env.keyboard_owner_for_pass(&h.ctx),
            crate::keyboard_input::KeyboardOwner::MainPopup { .. }
        ));
        assert!(probe::take_actions().is_empty(), "{menu}");
        assert_eq!(h.env.selected, selected);
        assert_eq!(h.env.current_folder, folder);
        assert_eq!(h.env.items_generation, generation);
        assert!(!h.env.show_delete_confirm);
        assert!(h.env.delete_pending.is_none());
        h.tick(Vec::new());
        assert!(
            !h.env
                .keyboard_owner_for_pass(&h.ctx)
                .blocks_legacy_keymap_shortcuts()
        );
        h.tick(key_pair(egui::Key::A, egui::Modifiers::CTRL));
        assert!(!h.env.checked.is_empty(), "{menu}: no stale popup owner");
    }
}

#[test]
fn breadcrumb_history_pick_and_key_same_batch_releases_owner_next_pass() {
    let mut h = unfocused_breadcrumb_popup("history");
    let target = h.env.tmp.path().to_path_buf();
    h.tick(key_pair(egui::Key::ArrowDown, egui::Modifiers::NONE));
    let _ = probe::take_actions();
    let mut events = key_pair(egui::Key::Enter, egui::Modifiers::NONE);
    events.extend(key_pair(egui::Key::Delete, egui::Modifiers::NONE));
    events.extend(key_pair(egui::Key::A, egui::Modifiers::CTRL));
    h.tick(events);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert!(!matches!(
        h.env.keyboard_owner_for_pass(&h.ctx),
        crate::keyboard_input::KeyboardOwner::MainPopup { .. }
    ));
    assert!(probe::take_actions().is_empty());
    assert!(h.env.checked.is_empty());
    assert!(!h.env.show_delete_confirm);
    assert!(h.env.delete_pending.is_none());
    h.env.settle_open_path_classification_for_test();
    h.env.finish_direct_navigation_scan_for_test();
    h.env.finish_page_identity_preparation_for_test();
    assert_eq!(h.env.effective_folder(), Some(target));
    h.tick(Vec::new());
    assert!(!matches!(
        h.env.keyboard_owner_for_pass(&h.ctx),
        crate::keyboard_input::KeyboardOwner::MainPopup { .. }
    ));
}

#[test]
fn breadcrumb_popups_keep_arrow_keys_out_of_grid_before_row_focus() {
    for menu in ["history", "children", "overflow", "drives"] {
        let mut h = unfocused_breadcrumb_popup(menu);
        let folder = h.env.current_folder.clone().unwrap();
        h.env.keymap = crate::keymap::Keymap::from_ini_str("[Grid]\nGridOpenSelected = F24\n");
        assert_eq!(
            h.env
                .keymap
                .effective_chords(crate::keymap::KeyAction::GridOpenSelected),
            vec![crate::keymap::Chord::key(crate::keymap::KeyName::F24)]
        );
        let selected = h.env.selected;
        let generation = h.env.items_generation;
        // F24 has no widget-local menu meaning. The shared pass owner must
        // keep this remapped keymap action out of every grid entry.
        h.tick(key_pair(egui::Key::F24, egui::Modifiers::NONE));
        assert!(
            probe::take_actions().is_empty(),
            "{menu}: no grid keymap action may match behind the popup"
        );
        assert!(egui::Popup::is_any_open(&h.ctx), "{menu}");
        assert_eq!(h.env.selected, selected, "{menu}");
        assert_eq!(h.env.items_generation, generation, "{menu}");
        assert_eq!(h.env.current_folder, Some(folder.clone()), "{menu}");
        assert!(
            h.env.fullscreen_idx.is_none(),
            "{menu}: remapped GridOpenSelected must be blocked"
        );
        h.tick(key_pair(egui::Key::ArrowDown, egui::Modifiers::NONE));
        assert_eq!(
            h.env.selected, selected,
            "{menu} must own Down before its rows draw"
        );
        assert_eq!(h.env.items_generation, generation, "{menu}");
        assert_eq!(h.env.current_folder, Some(folder), "{menu}");
        assert!(h.env.checked.is_empty(), "{menu}");
        assert!(h.env.fullscreen_idx.is_none(), "{menu}");
    }
}

#[test]
fn breadcrumb_popups_block_independent_global_delete_and_grid_shortcut_entries() {
    use crate::keymap::{Chord, KeyAction as Action, KeyName};
    for menu in ["history", "children", "overflow", "drives"] {
        let mut h = unfocused_breadcrumb_popup(menu);
        let mut bindings = crate::keymap::KeymapSettings::default();
        bindings.set_override_chords(Action::GridCombineSelection, vec![Chord::key(KeyName::F23)]);
        bindings.set_override_chords(Action::GridCombineReopen, vec![Chord::key(KeyName::F22)]);
        h.env.keymap = crate::keymap::Keymap::from_settings(&bindings);
        let selected = h.env.selected;
        let folder = h.env.current_folder.clone();
        let generation = h.env.items_generation;
        assert!(selected.is_some());
        assert!(h.env.visible_indices.len() >= 3);
        for (action, key, name, modifiers) in [
            (
                Action::GlobalOpenFolder,
                egui::Key::O,
                KeyName::O,
                egui::Modifiers::CTRL,
            ),
            (
                Action::GridDelete,
                egui::Key::Delete,
                KeyName::Delete,
                egui::Modifiers::NONE,
            ),
            (
                Action::GridSelectAll,
                egui::Key::A,
                KeyName::A,
                egui::Modifiers::CTRL,
            ),
            (
                Action::ToggleDetachedViewerMode,
                egui::Key::F12,
                KeyName::F12,
                egui::Modifiers::NONE,
            ),
            (
                Action::GlobalLocalSearch,
                egui::Key::F,
                KeyName::F,
                egui::Modifiers::CTRL,
            ),
            (
                Action::GlobalEverythingSearch,
                egui::Key::R,
                KeyName::R,
                egui::Modifiers::CTRL,
            ),
            (
                Action::GridCombineSelection,
                egui::Key::F23,
                KeyName::F23,
                egui::Modifiers::NONE,
            ),
            (
                Action::GridCombineReopen,
                egui::Key::F22,
                KeyName::F22,
                egui::Modifiers::NONE,
            ),
        ] {
            let chord = if modifiers.ctrl {
                Chord::ctrl(name)
            } else {
                Chord::key(name)
            };
            assert!(
                h.env.keymap.effective_chords(action).contains(&chord),
                "{action:?}"
            );
            h.tick(key_pair(key, modifiers));
            assert!(
                probe::take_actions().is_empty(),
                "{menu}: {action:?} reached a grid entry"
            );
            assert_eq!(
                h.env.keyboard_owner_for_pass(&h.ctx),
                crate::keyboard_input::KeyboardOwner::MainPopup {
                    viewport: egui::ViewportId::ROOT
                }
            );
            assert!(egui::Popup::is_any_open(&h.ctx), "{menu}: {action:?}");
            assert_eq!(h.env.selected, selected);
            assert_eq!(h.env.current_folder, folder);
            assert_eq!(h.env.items_generation, generation);
            assert!(h.env.checked.is_empty());
            assert!(!h.env.open_folder_dialog.is_open());
            assert!(!h.env.show_delete_confirm);
            assert!(!h.env.show_search_bar && !h.env.global_search.active);
            assert!(!h.env.combine_dialog_modal());
            assert!(h.env.fullscreen_idx.is_none());
        }
        // Closing only the menu releases the pass owner on the following pass.
        h.tick(key_pair(egui::Key::Escape, egui::Modifiers::NONE));
        h.tick(Vec::new());
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert!(
            !h.env
                .keyboard_owner_for_pass(&h.ctx)
                .blocks_legacy_keymap_shortcuts()
        );
        h.tick(key_pair(egui::Key::A, egui::Modifiers::CTRL));
        assert!(
            !h.env.checked.is_empty(),
            "{menu}: grid keys must resume after closure"
        );
    }
}

#[test]
fn breadcrumb_history_unselected_enter_closes_only_menu_without_opening_grid() {
    let mut h = Frames::new();
    h.env.settings.show_address_bar_history_menu = true;
    h.env.active_quick_folder_slot = None;
    h.env.recent_folders = vec![h.env.tmp.path().to_path_buf()];
    h.tick(Vec::new());
    let selected = h.env.selected;
    let generation = h.env.items_generation;
    let folder = h.env.current_folder.clone();
    let rect = h.button_rect("入力履歴");
    h.tick(click(rect.center(), egui::PointerButton::Primary));
    h.tick(Vec::new());
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.tick(key_pair(egui::Key::Enter, egui::Modifiers::NONE));
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert_eq!(h.env.selected, selected);
    assert_eq!(h.env.items_generation, generation);
    assert_eq!(h.env.current_folder, folder);
    assert!(h.env.fullscreen_idx.is_none());
    assert!(!h.env.direct_navigation_scan_pending());
}

#[test]
fn existing_file_menu_preserves_unfocused_open_folder_and_delete_shortcuts() {
    use crate::keymap::KeyAction;
    for (key, modifiers, action) in [
        (
            egui::Key::O,
            egui::Modifiers::CTRL,
            KeyAction::GlobalOpenFolder,
        ),
        (
            egui::Key::Delete,
            egui::Modifiers::NONE,
            KeyAction::GridDelete,
        ),
    ] {
        let mut h = Frames::new();
        let rect = h.button_rect(crate::keymap::TopMenuId::File.label());
        h.tick(click(rect.center(), egui::PointerButton::Primary));
        h.tick(Vec::new());
        h.ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        h.tick(Vec::new());
        assert!(egui::Popup::is_any_open(&h.ctx));
        assert!(!crate::ui_main::address_breadcrumb::owns_root_popup(
            &h.ctx,
            h.env.breadcrumb_listings.as_ref()
        ));
        assert!(
            matches!(h.env.keyboard_owner_for_pass(&h.ctx), crate::keyboard_input::KeyboardOwner::ApplicationShortcut { scope } if scope.surface == crate::keyboard_input::ShortcutSurface::Main)
        );
        let _ = probe::take_actions();
        h.tick(key_pair(key, modifiers));
        assert!(
            probe::take_actions()
                .iter()
                .any(|(matched, _)| *matched == action),
            "{action:?}: preserve pre-1.999 dispatch"
        );
        assert_eq!(
            h.env.open_folder_dialog.is_open(),
            action == KeyAction::GlobalOpenFolder
        );
        assert_eq!(h.env.show_delete_confirm, action == KeyAction::GridDelete);
        assert!(h.env.delete_pending.is_none()); // Only the existing confirmation is requested.
    }
}

#[test]
fn focused_search_context_menu_preserves_enter_submit_in_real_app_frames() {
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase};
    use crate::ui_pinned_search::PinnedSearchKind as Kind;
    for kind in [
        Some(Kind::Local),
        Some(Kind::Container),
        Some(Kind::Metadata),
        Some(Kind::Everything),
        None,
    ] {
        for pinned in [false, true] {
            if kind.is_none() && pinned {
                continue;
            }
            let mut h = Frames::new();
            let field = if let Some(kind) = kind {
                match kind {
                    Kind::Local => h.env.settings.show_toolbar_search_local = pinned,
                    Kind::Container => h.env.settings.show_toolbar_search_container = pinned,
                    Kind::Metadata => h.env.settings.show_toolbar_search_metadata = pinned,
                    Kind::Everything => h.env.settings.show_toolbar_search_everything = pinned,
                }
                h.env.open_search_shortcut(&h.ctx, kind);
                if pinned {
                    kind.input_id()
                } else {
                    kind.temporary_id()
                }
            } else {
                h.env.tag_view.active = true;
                h.env.tag_view.focus_request = true;
                App::tag_search_input_id()
            };
            // Existing field readiness is at most two frames; settle layout too.
            for _ in 0..4 {
                h.tick(Vec::new());
            }
            assert_eq!(
                h.ctx.memory(|memory| memory.focused()),
                Some(field),
                "{kind:?} pinned={pinned}"
            );
            let pos = h.rect(field).expect("actual search editor").center();
            h.tick(click(pos, egui::PointerButton::Secondary));
            h.tick(Vec::new());
            let response = h.ctx.read_response(field).unwrap();
            assert!(egui::Popup::is_id_open(
                &h.ctx,
                egui::Popup::default_response_id(&response)
            ));
            assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(field));
            assert!(
                matches!(h.env.keyboard_owner_for_pass(&h.ctx), KeyboardOwner::TextInput { widget_id, phase: TextInputPhase::Focused, .. } if widget_id == field)
            );
            assert!(probe::take_submits().is_empty());
            let _ = probe::take_actions();
            h.tick(key_pair(egui::Key::Enter, egui::Modifiers::NONE));
            // Observe the accepted submit/claim boundary, not merely focus loss
            // or a per-edit automatic search that happened before Enter.
            assert_eq!(
                probe::take_submits(),
                vec![field],
                "{kind:?} pinned={pinned}"
            );
            assert!(
                probe::take_actions()
                    .iter()
                    .all(|(action, _)| *action != crate::keymap::KeyAction::GridOpenSelected)
            );
            assert!(h.ctx.memory(|memory| memory.focused()).is_none());
            if kind == Some(Kind::Everything) {
                assert_eq!(
                    h.env.global_search.reject_message.as_deref(),
                    Some(crate::everything_ipc::EverythingError::EmptyQuery.user_message())
                );
                assert!(h.env.global_search.pending.is_none());
            }
        }
    }
}

#[test]
fn breadcrumb_input_band_padding_activates_the_editor_contract() {
    let mut h = Frames::new();
    let rect = h.rect(activation_id()).unwrap();
    let pos = egui::pos2(rect.center().x, rect.top() - 1.0);
    h.tick(click(pos, egui::PointerButton::Primary));
    h.assert_focus_contract();
    h.tick(Vec::new());
    h.assert_focus_contract();
    h.assert_all_selected();
}

#[test]
fn section11074_folder_history_delete_visible_rows_in_breadcrumb_and_editor() {
    for editing in [false, true] {
        let mut h = Frames::new();
        let current = h.env.effective_folder().unwrap();
        let first = h.env.tmp.path().join("delete-history-first");
        let second = h.env.tmp.path().join("delete-history-second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        h.env.active_quick_folder_slot = Some(QuickFolderSlotId::A);
        h.env.quick_folder_workspaces[0].recent_folders =
            vec![current.clone(), first.clone(), second.clone()];
        h.env.settings.show_address_bar_history_menu = true;
        h.tick(Vec::new());
        if editing {
            let pos = h.rect(activation_id()).unwrap().center();
            h.tick(click(pos, egui::PointerButton::Primary));
            h.tick(Vec::new());
        }
        let arrow = crate::ui_history_field::arrow_rect_for_test(&h.ctx, address_id());
        h.tick(click(arrow.center(), egui::PointerButton::Primary));
        h.tick(Vec::new());
        let selected = h.env.selected;
        let generation = h.env.items_generation;
        let delete = crate::ui_history_field::delete_rect_for_test(&h.ctx, address_id(), 0)
            .expect("first visible row has a delete button");
        h.tick(click(delete.center(), egui::PointerButton::Primary));
        h.tick(Vec::new());
        assert_eq!(
            h.env.quick_folder_workspaces[0].recent_folders,
            [current.clone(), second.clone()],
            "visible index zero excludes current folder: editing={editing}"
        );
        assert_eq!(h.env.effective_folder(), Some(current));
        assert_eq!(h.env.selected, selected);
        assert_eq!(h.env.items_generation, generation);
        assert_eq!(h.env.address_breadcrumb_edit.is_some(), editing);
        if editing {
            assert!(crate::ui_history_field::is_open_for(&h.ctx, address_id()));
            assert!(h.ctx.memory(|memory| memory.has_focus(address_id())));
        } else {
            assert!(egui::Popup::is_any_open(&h.ctx));
        }
        let loaded = crate::settings_db::SettingsDb::open(h.env.tmp.path())
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert_eq!(
            loaded.quick_folder_recent_folders[0],
            h.env.quick_folder_workspaces[0].recent_folders
        );
        assert!(first.is_dir(), "deleting history must preserve the folder");
    }
}

#[test]
fn section11074_folder_history_delete_scopes_owner_and_preserves_navigation_and_favorites() {
    let mut app = setup_app();
    let first = app.tmp.path().join("recent-first");
    let second = app.tmp.path().join("recent-second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    app.settings
        .add_favorite("keep favorite".into(), first.clone());
    app.quick_folder_workspaces[0].recent_folders = vec![first.clone(), second.clone()];
    app.quick_folder_workspaces[1].recent_folders = vec![second.clone(), first.clone()];
    app.quick_folder_workspaces[0].target = Some(first.clone());
    app.quick_folder_workspaces[1].target = Some(second.clone());
    app.quick_folder_workspaces[1]
        .history
        .back_stack
        .push(FolderNavHistoryTarget::Path(first.clone()).into());
    app.quick_folder_workspaces[1]
        .history
        .forward_stack
        .push(FolderNavHistoryTarget::Path(second.clone()).into());
    app.active_quick_folder_slot = Some(QuickFolderSlotId::B);
    let histories =
        std::array::from_fn::<_, 2, _>(|index| app.quick_folder_workspaces[index].history.clone());
    let targets =
        std::array::from_fn::<_, 2, _>(|index| app.quick_folder_workspaces[index].target.clone());
    let favorites = serde_json::to_value(&app.settings.favorites).unwrap();
    app.remove_recent_folder_entry(&first);
    assert_eq!(
        app.quick_folder_workspaces[0].recent_folders,
        [first.clone(), second.clone()]
    );
    assert_eq!(
        app.quick_folder_workspaces[1].recent_folders,
        [second.clone()]
    );
    for index in 0..2 {
        assert_eq!(app.quick_folder_workspaces[index].history, histories[index]);
        assert_eq!(app.quick_folder_workspaces[index].target, targets[index]);
    }
    assert_eq!(
        serde_json::to_value(&app.settings.favorites).unwrap(),
        favorites
    );
    let loaded = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(
        loaded.quick_folder_recent_folders[0],
        [first.clone(), second.clone()]
    );
    assert_eq!(loaded.quick_folder_recent_folders[1], [second.clone()]);
    assert_eq!(loaded.recent_folders, loaded.quick_folder_recent_folders[0]);
    let generation = crate::settings::save_generation();
    app.remove_recent_folder_entry(&first);
    assert_eq!(crate::settings::save_generation(), generation);
    app.remember_recent_folder(&first);
    assert_eq!(
        app.quick_folder_workspaces[1].recent_folders,
        [first.clone(), second]
    );
    assert!(first.is_dir());
}

#[test]
fn section11074_folder_history_delete_last_a_entry_cannot_migrate_back_on_restart() {
    let mut app = setup_app();
    let first = app.tmp.path().join("last-a-entry");
    app.active_quick_folder_slot = Some(QuickFolderSlotId::A);
    app.quick_folder_workspaces[0].recent_folders = vec![first.clone()];
    app.quick_folder_workspaces[1].recent_folders.clear();
    app.settings.recent_folders = vec![first.clone()];
    app.remove_recent_folder_entry(&first);
    let loaded = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert!(loaded.recent_folders.is_empty());
    assert!(loaded.quick_folder_recent_folders.iter().all(Vec::is_empty));
    app.replace_app_from_settings(loaded, super::AiRuntimeFixture::NotStarted);
    assert!(app.recent_folder_entries().is_empty());
    assert!(
        app.quick_folder_workspaces
            .iter()
            .all(|workspace| workspace.recent_folders.is_empty())
    );
}

#[test]
fn section11074_folder_history_delete_none_owner_keeps_ab_and_legacy_copy() {
    let mut app = setup_app();
    let first = app.tmp.path().join("fallback-recent");
    let other = app.tmp.path().join("ab-recent");
    app.active_quick_folder_slot = None;
    app.recent_folders = vec![first.clone(), other.clone()];
    app.quick_folder_workspaces[0].recent_folders = vec![first.clone()];
    app.quick_folder_workspaces[1].recent_folders = vec![other.clone()];
    app.remove_recent_folder_entry(&first);
    assert_eq!(app.recent_folders, [other.clone()]);
    assert_eq!(
        app.quick_folder_workspaces[0].recent_folders,
        [first.clone()]
    );
    assert_eq!(app.quick_folder_workspaces[1].recent_folders, [other]);
    let loaded = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(loaded.active_quick_folder_slot, None);
    assert_eq!(loaded.recent_folders, [first]);
}

#[test]
fn section11074_folder_history_delete_detached_projection_is_noop() {
    let mut app = setup_app();
    let first = app.tmp.path().join("main-recent");
    app.active_quick_folder_slot = Some(QuickFolderSlotId::A);
    app.quick_folder_workspaces[0].recent_folders = vec![first.clone()];
    let sibling = app.build_window_context_for_test(110740, |_| {});
    let generation = crate::settings::save_generation();
    app.with_window_context_for_test(sibling, |owner| {
        assert!(!owner.main_folder_history_available());
        owner.remove_recent_folder_entry(&first);
    });
    assert_eq!(app.quick_folder_workspaces[0].recent_folders, [first]);
    assert_eq!(crate::settings::save_generation(), generation);
}

#[test]
fn section11074_folder_history_delete_save_failure_preserves_memory_deletion_and_warns() {
    let mut app = setup_app();
    let first = app.tmp.path().join("private-folder");
    app.active_quick_folder_slot = Some(QuickFolderSlotId::A);
    app.quick_folder_workspaces[0].recent_folders = vec![first.clone()];
    app.sync_quick_folder_settings();
    assert!(app.settings.save_checked());
    let generation = crate::settings::save_generation();
    crate::settings_db::set_save_suppressed(true);
    app.remove_recent_folder_entry(&first);
    crate::settings_db::set_save_suppressed(false);
    assert!(app.recent_folder_entries().is_empty());
    assert!(app.settings.recent_folders.is_empty());
    assert_eq!(crate::settings::save_generation(), generation);
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "最近開いたフォルダ履歴の削除を保存できませんでした"
    );
    let loaded = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(loaded.quick_folder_recent_folders[0], [first]);
}
