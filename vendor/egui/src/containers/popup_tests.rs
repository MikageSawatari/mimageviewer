//! §1.1071: keep 0.37 popup close ownership while #8925 is deferred.
use super::*;
use crate::{Event, Modifiers, PointerButton, RawInput, pos2};

struct Menu {
    ctx: Context,
    owner_id: Id,
    time: f64,
    item_rect: Rect,
    owner_secondary_clicked: bool,
    activated: bool,
}

impl Menu {
    fn new() -> Self {
        let mut menu = Self {
            ctx: Context::default(),
            owner_id: Id::unique("section1071-context-menu-owner"),
            time: 0.0,
            item_rect: Rect::NOTHING,
            owner_secondary_clicked: false,
            activated: false,
        };
        menu.frame(vec![], false);
        menu
    }

    fn popup_id(&self) -> Id {
        self.owner_id.with("popup")
    }

    fn is_open(&self) -> bool {
        Popup::is_id_open(&self.ctx, self.popup_id())
    }

    fn frame(&mut self, events: Vec<Event>, open_on_press: bool) {
        // Split press/release frames stay well inside egui's click duration.
        self.time += 0.01;
        self.ctx
            .run_ui(
                RawInput {
                    time: Some(self.time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    let owner = ui.interact(
                        Rect::from_min_max(pos2(40.0, 40.0), pos2(560.0, 200.0)),
                        self.owner_id,
                        Sense::click(),
                    );
                    self.owner_secondary_clicked = owner.secondary_clicked();
                    let popup = if open_on_press {
                        Popup::menu(&owner)
                            .open_memory(
                                ui.input(|i| i.pointer.secondary_pressed())
                                    .then_some(SetOpenCommand::Bool(true)),
                            )
                            .at_pointer_fixed()
                    } else {
                        Popup::context_menu(&owner)
                    };
                    popup.show(|ui| {
                        ui.set_min_width(160.0);
                        let item = ui.allocate_response(vec2(160.0, 24.0), Sense::click());
                        self.item_rect = item.rect;
                        self.activated |= item.clicked();
                    });
                },
            )
            .drop_without_applying_deltas();
    }

    fn click(&mut self, pos: Pos2, button: PointerButton) {
        self.frame(vec![Event::PointerMoved(pos)], false);
        self.frame(vec![pointer(pos, button, true)], false);
        self.frame(vec![pointer(pos, button, false)], false);
    }

    fn open(&mut self) -> Pos2 {
        let pos = pos2(80.0, 80.0);
        self.click(pos, PointerButton::Secondary);
        assert!(self.owner_secondary_clicked);
        assert!(
            self.is_open(),
            "the initial opening click must not close it"
        );
        assert_eq!(Popup::position_of_id(&self.ctx, self.popup_id()), Some(pos));
        // Finish the invisible Area sizing pass and settle its measured width.
        self.frame(vec![], false);
        self.frame(vec![], false);
        assert!(self.is_open());
        assert!(self.item_rect.is_positive());
        pos
    }

    fn assert_closed(&mut self) {
        assert!(!self.is_open());
        self.frame(vec![], false);
        assert!(
            !self.is_open(),
            "closing must persist into the following frame"
        );
    }
}

fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn section1071_initial_context_menu_click_stays_open() {
    Menu::new().open();
}

#[test]
fn section1071_initial_press_opened_menu_survives_release() {
    let mut menu = Menu::new();
    let pos = pos2(80.0, 80.0);
    menu.frame(vec![Event::PointerMoved(pos)], false);
    menu.frame(vec![pointer(pos, PointerButton::Secondary, true)], true);
    assert!(menu.is_open());
    menu.frame(vec![pointer(pos, PointerButton::Secondary, false)], true);
    assert!(
        menu.is_open(),
        "the opening press must not own a closing click"
    );
    menu.frame(vec![], false);
    assert!(menu.is_open());
}

#[test]
fn section1071_secondary_click_at_same_position_closes_open_menu() {
    let mut menu = Menu::new();
    let pos = menu.open();
    menu.click(pos, PointerButton::Secondary);
    menu.assert_closed();
    assert!(!menu.activated);
}

#[test]
fn section1071_secondary_click_elsewhere_on_owner_closes_instead_of_reopening() {
    let mut menu = Menu::new();
    menu.open();
    let elsewhere = pos2(480.0, 80.0);
    assert!(!menu.item_rect.contains(elsewhere));
    menu.click(elsewhere, PointerButton::Secondary);
    // Prove this exercised Bool(true), rather than merely clicking outside the owner.
    assert!(menu.owner_secondary_clicked);
    menu.assert_closed();
    assert!(!menu.activated);
}

#[test]
fn section1071_secondary_click_outside_owner_closes_open_menu() {
    let mut menu = Menu::new();
    menu.open();
    menu.click(pos2(700.0, 500.0), PointerButton::Secondary);
    assert!(!menu.owner_secondary_clicked);
    menu.assert_closed();
    assert!(!menu.activated);
}

#[test]
fn section1071_primary_menu_click_activates_item_and_closes() {
    let mut menu = Menu::new();
    menu.open();
    menu.click(menu.item_rect.center(), PointerButton::Primary);
    assert!(menu.activated);
    menu.assert_closed();
}

#[test]
fn section1071_primary_click_outside_menu_closes() {
    for pos in [pos2(480.0, 80.0), pos2(700.0, 500.0)] {
        let mut menu = Menu::new();
        menu.open();
        menu.click(pos, PointerButton::Primary);
        menu.assert_closed();
        assert!(!menu.activated);
    }
}

#[test]
fn section1071_escape_closes_open_menu() {
    let mut menu = Menu::new();
    menu.open();
    menu.frame(
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        false,
    );
    menu.assert_closed();
    assert!(!menu.activated);
}
