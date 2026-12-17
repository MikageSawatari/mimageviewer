//! Exercise the production toolbar's background and child input ownership.
use super::*;
use crate::app::AppTestEnvForTest;
use crate::settings::{ToolbarSectionDisplay as TD, ToolbarSectionId as TS};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

struct State {
    app: AppTestEnvForTest,
    central: egui::Rect,
    toolbar_passes: usize,
    breadcrumb_input_minimum: f32,
}

fn harness(width: f32) -> Harness<'static, State> {
    let mut app = crate::app::setup_app_for_test();
    for &section in TS::default_order() {
        set_toolbar_section_visible(&mut app.settings, section, false);
    }
    for section in [TS::Sort, TS::Cols, TS::Tags] {
        set_toolbar_section_visible(&mut app.settings, section, true);
    }
    app.settings.toolbar_section_order = vec![TS::Sort, TS::Cols, TS::Tags];
    // Use the real wrapped layout's configured row break at both viewport widths.
    app.settings.toolbar_section_new_row = vec![TS::Cols];
    app.settings.toolbar_sort_display = TD::Buttons;
    app.settings.toolbar_sort_items = crate::settings::SortOrder::all().to_vec();
    app.settings.toolbar_cols_display = TD::Dropdown;
    app.settings.toolbar_cols_items = vec![3, 7];
    app.settings.grid_cols = 3;
    app.settings.toolbar_cols_details_visible = false;
    app.settings.toolbar_tags_display = TD::Buttons;
    app.settings.tags.clear();
    app.settings.show_grid_edge_buttons = false;
    app.settings.show_toolbar_facet_filter = false;
    crate::test_ui::builder()
        .with_size(egui::vec2(width, 400.0))
        .with_context_setup(|ctx| {
            ctx.set_zoom_factor(1.0);
            crate::ui_fonts::configure_fonts(ctx);
            // One step must mean one pass, including the shrink/input boundary.
            ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::new(1).unwrap());
        })
        .build_ui_state(
            |root, state: &mut State| {
                crate::test_ui::full_viewport_ui(root, |root| {
                    let ctx = root.ctx().clone();
                    // render_toolbar saves this normal Ui style as folder_style
                    // before applying its compact toolbar-only style.
                    state.breadcrumb_input_minimum = address_breadcrumb::minimum_width(root, true)
                        + crate::ui_history_field::BREADCRUMB_SUFFIX_WIDTH;
                    state.app.note_main_chrome_pointer_block_transition(&ctx);
                    state.app.render_toolbar(root);
                    state.toolbar_passes += 1;
                    state.central = egui::CentralPanel::default()
                        .show(root, |_ui| {})
                        .response
                        .rect;
                    state.app.show_toolbar_reset_confirm_dialog(&ctx);
                });
            },
            State {
                app,
                central: egui::Rect::NOTHING,
                toolbar_passes: 0,
                breadcrumb_input_minimum: 0.0,
            },
        )
}

fn widgets(harness: &Harness<'_, State>) -> Vec<egui::WidgetRect> {
    harness.ctx.viewport(|viewport| {
        viewport
            .prev_pass
            .widgets
            .layers()
            .flat_map(|(_, widgets)| widgets.iter().copied())
            .collect()
    })
}

fn background(harness: &Harness<'_, State>) -> egui::WidgetRect {
    let content = harness.state().app.toolbar_content_rect.unwrap();
    let backgrounds: Vec<_> = widgets(harness)
        .into_iter()
        .filter(|widget| widget.rect == content && widget.sense == egui::Sense::CLICK)
        .collect();
    assert_eq!(backgrounds.len(), 1, "one non-focusable background Ui");
    backgrounds[0]
}

fn child_rects(harness: &Harness<'_, State>) -> Vec<egui::Rect> {
    let all = widgets(harness);
    let content = harness.state().app.toolbar_content_rect.unwrap();
    // Keep leaf controls inside the body, including hover-only labels and disabled
    // buttons. Enclosing panel/frame widgets are not toolbar controls.
    all.iter()
        .filter(|widget| !all.iter().any(|child| child.parent_id == widget.id))
        .filter(|widget| {
            widget.visible && widget.rect != content && content.contains_rect(widget.rect)
        })
        .map(|widget| widget.rect)
        .collect()
}

fn row_ends(harness: &Harness<'_, State>) -> [egui::Pos2; 2] {
    let content = harness.state().app.toolbar_content_rect.unwrap();
    let first = harness
        .get_by_role_and_label(egui::accesskit::Role::Label, "ソート:")
        .rect();
    let last = harness.get_by_role(egui::accesskit::Role::ComboBox).rect();
    assert!(
        last.top() > first.bottom(),
        "toolbar must have multiple rows"
    );
    let children = child_rects(harness);
    let points = [first.center().y, last.center().y].map(|y| {
        let pos = egui::pos2(content.right() - 1.0, y);
        assert!(content.contains(pos));
        assert!(children.iter().all(|rect| !rect.contains(pos)));
        // Both rows must have trailing space, rather than an inter-widget gap.
        assert!(
            children
                .iter()
                .filter(|rect| rect.top() <= y && y <= rect.bottom())
                .all(|rect| rect.right() < pos.x)
        );
        pos
    });
    points
}

fn pointer_button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn secondary_click(harness: &mut Harness<'_, State>, pos: egui::Pos2) {
    harness.hover_at(pos);
    for pressed in [true, false] {
        harness.event(pointer_button(pos, egui::PointerButton::Secondary, pressed));
        harness.step();
    }
    harness.run();
}

fn assert_no_background_menu(harness: &Harness<'_, State>) {
    assert!(harness.query_by_label("表示するセクション").is_none());
    let bg = background(harness);
    assert!(!egui::Popup::is_id_open(
        &harness.ctx,
        bg.id.with("sticky_context_menu")
    ));
}

fn address_band_harness(width: f32, new_row: bool) -> Harness<'static, State> {
    let mut harness = harness(width);
    {
        let app = &mut harness.state_mut().app;
        app.settings.show_toolbar_cols = false;
        app.settings.show_toolbar_tags = false;
        app.settings.show_toolbar_folder = true;
        app.settings.toolbar_section_order = vec![TS::Sort, TS::Folder];
        app.settings.toolbar_section_new_row = if new_row { vec![TS::Folder] } else { vec![] };
        app.address = "C:\\section1748\\folder".into();
    }
    harness.run();
    harness
}

fn address_rect(harness: &Harness<'_, State>) -> egui::Rect {
    let id = egui::Id::unique("folder_address_input");
    widgets(harness)
        .iter()
        .find(|widget| widget.id == id)
        .unwrap()
        .rect
}

fn breadcrumb_harness() -> Harness<'static, State> {
    let mut harness = address_band_harness(1576.0, true);
    {
        let app = &mut harness.state_mut().app;
        let folder = app.tmp.path().join("section1999-address");
        std::fs::create_dir_all(&folder).unwrap();
        app.load_folder_and_finish_for_test(folder);
        app.finish_page_identity_preparation_for_test();
    }
    harness.run();
    assert!(
        harness
            .query_by_role(egui::accesskit::Role::TextInput)
            .is_none()
    );
    harness.get_by_label("場所を入力");
    harness
}

fn enter_address_input(harness: &mut Harness<'_, State>) {
    if harness
        .query_by_role(egui::accesskit::Role::TextInput)
        .is_none()
    {
        harness.get_by_label("場所を入力").click();
        harness.run();
    }
    harness.get_by_role(egui::accesskit::Role::TextInput);
}

fn breadcrumb_geometry_harness(zoom: f32) -> Harness<'static, State> {
    let mut harness = harness(1400.0);
    {
        let app = &mut harness.state_mut().app;
        for &section in TS::default_order() {
            set_toolbar_section_visible(&mut app.settings, section, section == TS::Folder);
        }
        app.settings.toolbar_section_order = vec![TS::Folder];
        app.settings.toolbar_section_new_row.clear();
        app.settings.show_address_bar_history_nav = true;
        app.settings.show_address_bar_quick_folders = true;
        app.settings.show_toolbar_parent_button = true;
        app.settings.show_toolbar_physical_parent_button = true;
        app.settings.show_toolbar_prev_folder = true;
        app.settings.show_toolbar_next_folder = true;
        app.settings.show_address_bar_history_menu = true;
        app.settings.show_address_bar_favorite_button = true;
        app.settings.show_address_bar_folder_pin = false;
        app.settings.show_address_bar_stack_toggle = false;
        app.settings.auto_fullscreen_image_folders = false;
        let folder = app
            .tmp
            .path()
            .join("pictures/2026/summer/selected")
            .join("現在の場所の長い名前".repeat(10));
        std::fs::create_dir_all(&folder).unwrap();
        app.load_folder_and_finish_for_test(folder);
        app.finish_page_identity_preparation_for_test();
        app.active_quick_folder_slot = None;
        app.recent_folders = vec![app.tmp.path().to_path_buf()];
    }
    harness.ctx.set_zoom_factor(zoom);
    // Consume the zoom transition using the preceding viewport, as egui does
    // before the backend supplies a newly measured logical rect. The caller
    // updates kittest's cached rect before running subsequent passes.
    harness.step();
    assert_eq!(harness.ctx.zoom_factor(), zoom);
    assert_eq!(harness.ctx.native_pixels_per_point(), Some(1.0));
    assert_eq!(harness.ctx.pixels_per_point(), zoom);
    harness
}

fn breadcrumb_geometry_at(
    harness: &mut Harness<'_, State>,
    width: f32,
    zoom: f32,
    check_hits: bool,
) -> crate::ui_toolbar_layout::FolderTailLayout {
    use crate::ui_toolbar_layout::FolderTailLayout;
    // kittest, like egui-winit, delivers screen_rect in zoomed logical points.
    harness.set_size(egui::vec2(width, 614.0 / zoom));
    harness.run_steps(3);
    crate::test_ui::assert_zoomed_logical_viewport(
        &harness.ctx,
        egui::vec2(width, 614.0 / zoom),
        1.0,
        zoom,
    );
    let viewport = harness.ctx.content_rect();
    assert!((viewport.width() - width).abs() < 0.5);
    assert!((viewport.height() * zoom - 614.0).abs() < 0.5);
    let folder = harness
        .state()
        .app
        .toolbar_section_anchors
        .iter()
        .find(|(section, _)| *section == TS::Folder)
        .unwrap()
        .1;
    let input = harness.get_by_label("場所を入力").rect();
    let history = harness.get_by_label("入力履歴").rect();
    let overflow = harness.get_by_label("…").rect();
    let name = harness
        .state()
        .app
        .current_folder
        .as_ref()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let current = harness.get_by_label(&name).rect();
    let left = harness.get_by_label("場所▼").rect();
    let right = harness.get_by_label("♡").rect();
    let tolerance = 1.0 / harness.ctx.pixels_per_point();
    for (label, rect) in [
        ("input", input),
        ("history", history),
        ("overflow", overflow),
        ("current", current),
    ] {
        assert!(
            folder.expand(tolerance).contains_rect(rect),
            "{label} escaped address bar: width={width}, zoom={zoom}, folder={folder:?}, rect={rect:?}"
        );
        assert!(
            viewport.expand(tolerance).contains_rect(rect),
            "{label} escaped viewport: width={width}, zoom={zoom}, rect={rect:?}"
        );
    }
    assert!(
        input.width() >= 48.0 - tolerance,
        "input minimum: {input:?}"
    );
    assert!(
        current.width() >= 32.0 - tolerance,
        "current minimum: {current:?}"
    );
    assert!(
        (history.width() - crate::ui_history_field::BREADCRUMB_SUFFIX_WIDTH).abs() <= tolerance
    );
    assert!(
        input.right() <= history.left() + tolerance,
        "{input:?} {history:?}"
    );
    assert!(input.y_range().intersects(history.y_range()));
    assert!((input.right() - history.left()).abs() <= tolerance);
    assert!((input.top() - history.top()).abs() <= tolerance);
    assert!((input.height() - history.height()).abs() <= tolerance);
    if check_hits {
        for label in ["場所を入力", "入力履歴", "…", name.as_str()] {
            let (id, rect) = {
                let node = harness.get_by_label(label);
                let id = unsafe {
                    egui::Id::from_high_entropy_bits(
                        (u128::from(node.accesskit_node().id()) >> 64) as u64,
                    )
                };
                (id, node.rect())
            };
            harness.hover_at(rect.center());
            harness.run_steps(1);
            let response = harness.ctx.read_response(id).unwrap();
            assert!(
                response.contains_pointer(),
                "{label}: width={width}, zoom={zoom}"
            );
            assert!(
                response.interact_rect.expand(tolerance).contains_rect(rect),
                "{label} clipped: {rect:?} / {:?}",
                response.interact_rect
            );
        }
    }
    if input.y_range().intersects(right.y_range()) {
        if input.y_range().intersects(left.y_range()) {
            FolderTailLayout::Inline
        } else {
            assert!(left.bottom() <= input.top() + tolerance);
            FolderTailLayout::NewRow
        }
    } else {
        assert!(left.bottom() <= input.top() + tolerance);
        assert!(input.bottom() <= right.top() + tolerance);
        FolderTailLayout::SeparateRows
    }
}

#[test]
fn section1999_breadcrumb_compound_history_fits_small_viewport_and_layout_boundaries() {
    use crate::ui_toolbar_layout::FolderTailLayout;
    for zoom in [1.0, 2.0] {
        let mut harness = breadcrumb_geometry_harness(zoom);
        breadcrumb_geometry_at(&mut harness, 1093.0 / zoom, zoom, true);
        let input_minimum = harness.state().breadcrumb_input_minimum;
        let wide = (input_minimum * 10.0).max(1400.0).ceil() as i32;
        assert_eq!(
            breadcrumb_geometry_at(&mut harness, wide as f32, zoom, false),
            FolderTailLayout::Inline,
        );
        let folder = harness
            .state()
            .app
            .toolbar_section_anchors
            .iter()
            .find(|(section, _)| *section == TS::Folder)
            .unwrap()
            .1;
        let history = harness.get_by_label("入力履歴").rect();
        // Read both reservations from the actual fully-inline compound field.
        // Start halfway through the right-control reservation: the standalone
        // input minimum fits, whereas input + right controls cannot fit.
        let outer_margin = harness.ctx.content_rect().width() - folder.width();
        let right_reservation = folder.right() - history.right();
        assert!(right_reservation > 2.0);
        let start = (input_minimum + outer_margin + right_reservation * 0.5).ceil() as i32;
        assert!(start as f32 - outer_margin >= input_minimum);
        assert!(start as f32 - outer_margin < input_minimum + right_reservation);
        let mut previous = (
            start,
            breadcrumb_geometry_at(&mut harness, start as f32, zoom, false),
        );
        assert_eq!(previous.1, FolderTailLayout::SeparateRows);
        let mut modes = vec![previous.1];
        let mut boundaries = 0;
        // Locate real production layout transitions without hardcoding font
        // widths. Refine each changing interval to the two adjacent 1pt widths.
        for width in ((start + 32)..wide)
            .step_by(32)
            .chain(std::iter::once(wide))
        {
            let mode = breadcrumb_geometry_at(&mut harness, width as f32, zoom, false);
            modes.push(mode);
            if mode != previous.1 {
                let (mut low, mut high) = (previous.0, width);
                while high - low > 1 {
                    let middle = (low + high) / 2;
                    if breadcrumb_geometry_at(&mut harness, middle as f32, zoom, false)
                        == previous.1
                    {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                let before = breadcrumb_geometry_at(&mut harness, low as f32, zoom, true);
                let after = breadcrumb_geometry_at(&mut harness, high as f32, zoom, true);
                assert_ne!(before, after);
                modes.extend([before, after]);
                boundaries += 1;
            }
            previous = (width, mode);
        }
        assert!(
            boundaries >= 2,
            "production must exercise both tail transitions"
        );
        for mode in [
            FolderTailLayout::Inline,
            FolderTailLayout::NewRow,
            FolderTailLayout::SeparateRows,
        ] {
            assert!(modes.contains(&mode), "missing {mode:?} at zoom={zoom}");
        }
    }
}

fn primary_click(harness: &mut Harness<'_, State>, pos: egui::Pos2) {
    harness.hover_at(pos);
    for pressed in [true, false] {
        harness.event(pointer_button(pos, egui::PointerButton::Primary, pressed));
        harness.step();
    }
}

#[test]
fn section1748_address_band_primary_click_focuses_field_above_and_below() {
    for (width, new_row) in [(1576.0, true), (2400.0, false)] {
        for above in [true, false] {
            let mut harness = address_band_harness(width, new_row);
            let rect = address_rect(&harness);
            let pos = egui::pos2(
                rect.center().x,
                if above {
                    rect.top() - 1.0
                } else {
                    rect.bottom() + 1.0
                },
            );
            assert!(!rect.contains(pos));
            assert!(background(&harness).interact_rect.contains(pos));
            assert!(child_rects(&harness).iter().all(|rect| !rect.contains(pos)));
            let id = egui::Id::unique("folder_address_input");
            assert!(!harness.ctx.memory(|memory| memory.has_focus(id)));
            primary_click(&mut harness, pos);
            // Check the click's pass, before another settling/render pass.
            assert!(harness.ctx.memory(|memory| memory.has_focus(id)));
            assert!(harness.state().app.address_has_focus);
            assert_eq!(egui_ime::focused_text_input(&harness.ctx), Some(id));
            assert_no_background_menu(&harness);
        }
    }
}

#[test]
fn section1748_address_band_next_pass_left_arrow_keeps_focus() {
    let mut harness = address_band_harness(1576.0, true);
    let rect = address_rect(&harness);
    let neighbor = harness.get_by_label("場所▼").rect();
    assert!(neighbor.right() < rect.left());
    assert!(neighbor.y_range().intersects(rect.y_range()));
    let pos = egui::pos2(rect.center().x, rect.top() - 1.0);
    primary_click(&mut harness, pos);
    let id = egui::Id::unique("folder_address_input");
    assert!(harness.ctx.memory(|memory| memory.has_focus(id)));
    let passes = harness.state().toolbar_passes;
    harness.event(egui::Event::Key {
        key: egui::Key::ArrowLeft,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    assert_eq!(harness.state().toolbar_passes, passes + 1);
    assert!(harness.ctx.memory(|memory| memory.has_focus(id)));
    assert!(harness.state().app.address_has_focus);
    assert_no_background_menu(&harness);
}

#[test]
fn section1748_address_band_does_not_extend_into_neighbor_gaps() {
    for right in [false, true] {
        let mut harness = address_band_harness(1576.0, true);
        let rect = address_rect(&harness);
        let pos = egui::pos2(
            if right {
                rect.right() + 1.0
            } else {
                rect.left() - 1.0
            },
            rect.center().y,
        );
        assert!(background(&harness).interact_rect.contains(pos));
        assert!(child_rects(&harness).iter().all(|rect| !rect.contains(pos)));
        primary_click(&mut harness, pos);
        assert!(
            !harness
                .ctx
                .memory(|memory| memory.has_focus(egui::Id::unique("folder_address_input")))
        );
        assert!(!harness.state().app.address_has_focus);
        assert_no_background_menu(&harness);
    }
}

#[test]
fn section1748_address_band_secondary_click_keeps_background_menu() {
    let mut harness = address_band_harness(1576.0, true);
    let rect = address_rect(&harness);
    let pos = egui::pos2(rect.center().x, rect.top() - 1.0);
    secondary_click(&mut harness, pos);
    assert!(harness.query_by_label("表示するセクション").is_some());
    assert!(
        !harness
            .ctx
            .memory(|memory| memory.has_focus(egui::Id::unique("folder_address_input")))
    );
    assert!(!harness.state().app.address_has_focus);
}

#[test]
fn section1748_address_band_long_touch_keeps_background_menu_without_focus() {
    let mut harness = address_band_harness(1576.0, true);
    let rect = address_rect(&harness);
    let pos = egui::pos2(rect.center().x, rect.top() - 1.0);
    let touch = |phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos,
        force: None,
    };
    harness.input_mut().events.extend([
        touch(egui::TouchPhase::Start),
        egui::Event::PointerMoved(pos),
        pointer_button(pos, egui::PointerButton::Primary, true),
    ]);
    harness.step();
    let duration = harness
        .ctx
        .options(|options| options.input_options.max_click_duration);
    let held_until = harness.ctx.input(|input| input.time + duration + 0.1);
    harness.input_mut().time = Some(held_until);
    harness.step();
    harness.input_mut().time = None;
    harness.run();
    assert!(harness.query_by_label("表示するセクション").is_some());
    assert!(
        !harness
            .ctx
            .memory(|memory| memory.has_focus(egui::Id::unique("folder_address_input")))
    );
    harness.input_mut().events.extend([
        touch(egui::TouchPhase::End),
        pointer_button(pos, egui::PointerButton::Primary, false),
        egui::Event::PointerGone,
    ]);
    harness.step();
    assert!(
        !harness
            .ctx
            .memory(|memory| memory.has_focus(egui::Id::unique("folder_address_input")))
    );
}

#[test]
fn section1748_address_band_geometry_excludes_other_wrapped_rows() {
    let section = egui::Rect::from_x_y_ranges(0.0..=500.0, 7.0..=103.0);
    let controls = egui::Rect::from_x_y_ranges(0.0..=500.0, 10.0..=100.0);
    let row = egui::Rect::from_x_y_ranges(0.0..=500.0, 48.0..=74.0);
    let input = egui::Rect::from_x_y_ranges(150.0..=450.0, 50.0..=70.0);
    assert_eq!(
        address_input_band_rect(input, row, controls, section),
        egui::Rect::from_x_y_ranges(150.0..=450.0, 48.0..=74.0)
    );
    assert_eq!(
        address_input_band_rect(input, controls, controls, section),
        egui::Rect::from_x_y_ranges(150.0..=450.0, 7.0..=103.0)
    );
}

#[test]
fn section1876_empty_right_ends_open_visibility_menu_at_both_widths() {
    for width in [1576.0, 2400.0] {
        let mut harness = harness(width);
        harness.run();
        assert_eq!(harness.ctx.zoom_factor(), 1.0);
        let points = row_ends(&harness);
        let rightmost_control = child_rects(&harness)
            .iter()
            .map(|rect| rect.right())
            .reduce(f32::max)
            .expect("toolbar controls");
        // Also cover the panel space beyond the widest row's last control.
        assert!(points[0].x > rightmost_control);
        for pos in points {
            assert!(background(&harness).interact_rect.contains(pos));
            secondary_click(&mut harness, pos);
            assert!(harness.query_by_label("表示するセクション").is_some());
            assert!(harness.query_by_label("既定に戻す").is_none());
            // The popup's own controls retain input and the menu stays open.
            let before = harness.state().app.settings.show_toolbar_rating;
            harness.get_by_label("レーティング (★)").click();
            harness.run();
            assert_eq!(harness.state().app.settings.show_toolbar_rating, !before);
            assert!(harness.query_by_label("表示するセクション").is_some());
            egui::Popup::close_all(&harness.ctx);
            harness.state_mut().app.settings.show_toolbar_rating = false;
            harness.run();
        }
    }
}

#[test]
fn section1876_row_two_children_keep_context_menus_and_combo_clicks() {
    for width in [1576.0, 2400.0] {
        let mut harness = harness(width);
        harness.run();
        let first_y = row_ends(&harness)[0].y;
        for (label, menu_item) in [("列:", "出す列:"), ("タグ:", "表示:")] {
            let child = harness.get_by_role_and_label(egui::accesskit::Role::Label, label);
            assert!(child.rect().top() > first_y);
            child.click_secondary();
            harness.run();
            assert!(harness.query_by_label(menu_item).is_some());
            assert_no_background_menu(&harness);
            egui::Popup::close_all(&harness.ctx);
            harness.run();
        }
        harness.get_by_role(egui::accesskit::Role::ComboBox).click();
        harness.run();
        assert_no_background_menu(&harness);
        harness.get_by_label("7 列").click();
        harness.run();
        assert_eq!(harness.state().app.settings.grid_cols, 7);
        assert_no_background_menu(&harness);
    }
}

#[test]
fn section1876_shrink_retires_old_row_before_the_next_input_pass() {
    for width in [1576.0, 2400.0] {
        let mut harness = harness(width);
        harness.run();
        let old_content = harness.state().app.toolbar_content_rect.unwrap();
        let pos = row_ends(&harness)[1];
        let passes = harness.state().toolbar_passes;
        harness.state_mut().app.settings.show_toolbar_cols = false;
        harness.state_mut().app.settings.show_toolbar_tags = false;
        harness.step(); // Exactly one pass draws the smaller toolbar.
        assert_eq!(harness.state().toolbar_passes, passes + 1);
        let content = harness.state().app.toolbar_content_rect.unwrap();
        assert!(content.height() < old_content.height());
        assert!(old_content.contains(pos) && pos.y > content.bottom());
        assert!(harness.state().central.contains(pos));
        // No hover/settling pass: deliver the complete click in the next input pass.
        harness.input_mut().events.extend([
            egui::Event::PointerMoved(pos),
            pointer_button(pos, egui::PointerButton::Secondary, true),
            pointer_button(pos, egui::PointerButton::Secondary, false),
        ]);
        harness.step();
        assert_eq!(harness.state().toolbar_passes, passes + 2);
        assert_no_background_menu(&harness);
        harness.run();
        assert_no_background_menu(&harness);
    }
}

#[test]
fn section1876_background_accesskit_bounds_are_valid_and_children_remain() {
    let mut harness = harness(1576.0);
    harness.run();
    let bg = background(&harness);
    let root = harness.queryable_node();
    let node = root
        .children_recursive()
        .find(|node| node.accesskit_node().locate().0 == bg.id.accesskit_id())
        .expect("background Ui remains in the accessibility tree");
    if let Some(bounds) = node.accesskit_node().data().bounds() {
        assert!(
            [bounds.x0, bounds.y0, bounds.x1, bounds.y1]
                .into_iter()
                .all(f64::is_finite)
        );
        assert!(bounds.x0 <= bounds.x1 && bounds.y0 <= bounds.y1);
    }
    assert!(
        node.query_by_role_and_label(egui::accesskit::Role::Label, "ソート:")
            .is_some()
    );
    assert!(
        node.query_by_role_and_label(egui::accesskit::Role::Label, "タグ:")
            .is_some()
    );
    assert!(
        node.query_by_role(egui::accesskit::Role::ComboBox)
            .is_some()
    );
}

#[test]
fn section1876_modal_blocks_row_two_background_and_releases_it_on_close() {
    let mut harness = harness(2400.0);
    harness.run();
    let pos = row_ends(&harness)[1];
    harness.state_mut().app.show_toolbar_reset_confirm = true;
    harness.run();
    assert!(harness.state().app.common_modal_dialog_open());
    assert!(harness.query_by_label("キャンセル").is_some());
    assert!(!background(&harness).enabled);
    secondary_click(&mut harness, pos);
    assert_no_background_menu(&harness);
    harness.get_by_label("キャンセル").click();
    harness.run();
    assert!(!harness.state().app.common_modal_dialog_open());
    secondary_click(&mut harness, pos);
    assert!(harness.query_by_label("表示するセクション").is_some());
}

#[test]
fn section1876_long_touch_on_row_two_empty_space_opens_visibility_menu() {
    let mut harness = harness(1576.0);
    harness.run();
    let pos = row_ends(&harness)[1];
    let bg = background(&harness);
    let touch = |phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos,
        force: None,
    };
    harness.input_mut().events.extend([
        touch(egui::TouchPhase::Start),
        egui::Event::PointerMoved(pos),
        pointer_button(pos, egui::PointerButton::Primary, true),
    ]);
    harness.step();
    assert_no_background_menu(&harness);
    let duration = harness
        .ctx
        .options(|options| options.input_options.max_click_duration);
    let held_until = harness.ctx.input(|input| input.time + duration + 0.1);
    harness.input_mut().time = Some(held_until);
    harness.step();
    assert!(harness.ctx.read_response(bg.id).unwrap().long_touched());
    harness.input_mut().time = None;
    harness.run();
    assert!(harness.query_by_label("表示するセクション").is_some());
    harness.input_mut().events.extend([
        touch(egui::TouchPhase::End),
        pointer_button(pos, egui::PointerButton::Primary, false),
        egui::Event::PointerGone,
    ]);
    harness.step();
}

#[test]
fn section1876_row_two_heading_drag_reorders_sections() {
    let mut harness = harness(1576.0);
    harness
        .state_mut()
        .app
        .settings
        .toolbar_section_drag_enabled = true;
    harness.run();
    let start = harness
        .get_by_role_and_label(egui::accesskit::Role::Label, "列:")
        .rect()
        .left_center()
        + egui::vec2(2.0, 0.0);
    let end = harness
        .get_by_role_and_label(egui::accesskit::Role::Label, "ソート:")
        .rect()
        .left_center();
    assert!(start.y > end.y);
    for event in [
        egui::Event::PointerMoved(start),
        pointer_button(start, egui::PointerButton::Primary, true),
        egui::Event::PointerMoved(end),
        pointer_button(end, egui::PointerButton::Primary, false),
    ] {
        harness.event(event);
        harness.step();
    }
    harness.run();
    let order = &harness.state().app.settings.toolbar_section_order;
    let index = |section| order.iter().position(|&id| id == section).unwrap();
    assert!(index(TS::Cols) < index(TS::Sort));
    assert_no_background_menu(&harness);
    assert!(
        !harness
            .ctx
            .plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .has_selection()
    );
}

#[test]
fn section1876_row_two_address_context_menu_selects_text() {
    let mut harness = harness(1576.0);
    let text = "C:\\section1876\\address selection";
    {
        let app = &mut harness.state_mut().app;
        app.settings.show_toolbar_cols = false;
        app.settings.show_toolbar_tags = false;
        app.settings.show_toolbar_folder = true;
        app.settings.toolbar_section_order = vec![TS::Sort, TS::Folder];
        app.settings.toolbar_section_new_row = vec![TS::Folder];
        app.address = text.to_string();
    }
    harness.run();
    enter_address_input(&mut harness);
    let field = harness.get_by_role(egui::accesskit::Role::TextInput);
    let first = harness
        .get_by_role_and_label(egui::accesskit::Role::Label, "ソート:")
        .rect();
    assert!(field.rect().top() > first.bottom());
    field.click_secondary();
    harness.run();
    assert_no_background_menu(&harness);
    harness.get_by_label("すべて選択").click();
    harness.run();
    let id = egui::Id::unique("folder_address_input");
    let state = egui::TextEdit::load_state(&harness.ctx, id).unwrap();
    assert_eq!(
        state.cursor.char_range().unwrap(),
        egui::text::CCursorRange::select_all_str(text)
    );
    assert!(harness.ctx.memory(|memory| memory.has_focus(id)));
    assert_eq!(harness.state().app.address, text);
    assert_no_background_menu(&harness);
}

#[test]
fn section1999_breadcrumb_segment_and_arrow_secondary_click_block_background_menu() {
    for label in ["section1999-address", "子の場所: section1999-address"] {
        let mut harness = breadcrumb_harness();
        harness.get_by_label(label).click_secondary();
        harness.run();
        assert_no_background_menu(&harness);
        assert!(harness.state().app.address_breadcrumb_edit.is_none());
        assert!(
            !harness
                .ctx
                .memory(|memory| { memory.has_focus(egui::Id::unique("folder_address_input")) })
        );
        assert!(harness.query_by_label("すべて選択").is_none());
    }
}

#[test]
fn section1999_breadcrumb_input_context_menu_selects_full_path() {
    let mut harness = breadcrumb_harness();
    let text = harness.state().app.address.clone();
    enter_address_input(&mut harness);
    harness
        .get_by_role(egui::accesskit::Role::TextInput)
        .click_secondary();
    harness.run();
    assert_no_background_menu(&harness);
    harness.get_by_label("すべて選択").click();
    harness.run();
    let id = egui::Id::unique("folder_address_input");
    let state = egui::TextEdit::load_state(&harness.ctx, id).unwrap();
    assert_eq!(
        state.cursor.char_range().unwrap(),
        egui::text::CCursorRange::select_all_str(&text)
    );
    assert!(harness.ctx.memory(|memory| memory.has_focus(id)));
    assert!(harness.state().app.address_breadcrumb_edit.is_some());
    assert_eq!(harness.state().app.address, text);
    assert_no_background_menu(&harness);
}

#[test]
fn section1876_row_two_pinned_tag_secondary_click_keeps_tag_action() {
    let mut harness = harness(1576.0);
    let path;
    {
        let app = &mut harness.state_mut().app;
        let folder = app.tmp.path().join("section1876-tags");
        std::fs::create_dir_all(&folder).unwrap();
        path = folder.join("image.jpg");
        std::fs::write(&path, b"fixture").unwrap();
        app.settings.auto_fullscreen_image_folders = false;
        app.load_folder_and_finish_for_test(folder);
        app.finish_page_identity_preparation_for_test();
        app.selected = Some(0);
        app.last_main_focused = true;
        app.folder_pane.set_focus_grid();
        app.settings.tags = vec![crate::settings::TagDef::new("section1876".into())];
        assert_eq!(
            app.tag_target_paths(crate::app::ActionSurface::MainWindow),
            [path.clone()]
        );
    }
    harness.run();
    let tag = harness.get_by_label("#section1876");
    let first = harness
        .get_by_role_and_label(egui::accesskit::Role::Label, "ソート:")
        .rect();
    assert!(tag.rect().top() > first.bottom());
    tag.click_secondary();
    harness.run();
    assert_eq!(
        harness
            .state()
            .app
            .tags_cache
            .get(&crate::tags_db::item_key_for_path(&path)),
        Some(&vec!["#section1876".to_string()])
    );
    assert_no_background_menu(&harness);
}
