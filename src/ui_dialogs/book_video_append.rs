use crate::app::App;
use crate::ui_dialogs::steady_modal;
use eframe::egui;

#[doc(hidden)]
pub fn draw_book_video_append_snapshot_fixture(ctx: &egui::Context) {
    let _ = draw_confirmation(ctx, "旅行の写真", 3, 1_520_000_000);
}

fn draw_confirmation(
    ctx: &egui::Context,
    book_name: &str,
    count: usize,
    bytes: u64,
) -> (bool, bool, egui::Rect) {
    let response =
        steady_modal(ctx, egui::Id::unique("book_video_append_confirm")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 32.0).clamp(240.0, 420.0));
            ui.heading("動画を本へ追加");
            ui.label("追加先の本:");
            let body_height = ctx.content_rect().height() * 0.4;
            // Keep the scroll budget independent of the Modal's previous size.
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), body_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(body_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(book_name).wrap());
                        });
                },
            );
            ui.label(format!(
                "動画 {count} 件、合計 {:.2} GB をコピーします。",
                bytes as f64 / 1_000_000_000.0
            ));
            ui.label("追加しますか？");
            ui.horizontal(|ui| {
                let accept = ui.button("追加");
                let cancel = ui.button("キャンセル");
                (
                    accept.clicked(),
                    cancel.clicked(),
                    accept.rect.union(cancel.rect),
                )
            })
            .inner
        });
    response.inner
}

impl App {
    pub(crate) fn show_book_video_append_confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(request) = self.book_video_append_confirmation.as_ref() else {
            return;
        };
        let (count, bytes) = (request.video_count, request.video_bytes);
        // An Enter-bound add command must not approve on its held-key repeat.
        let enter = self.dialog_enter_pressed(ctx)
            && ctx.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::Enter,
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                })
            });
        let escape = self.dialog_escape_pressed(ctx);
        let (accept, cancel, _) = draw_confirmation(ctx, &request.book_name, count, bytes);
        if enter {
            Self::consume_dialog_key(ctx, egui::Key::Enter);
        }
        if escape {
            Self::consume_dialog_key(ctx, egui::Key::Escape);
        }
        if cancel || escape {
            self.resolve_book_video_append_confirmation(ctx, false);
        } else if accept || enter {
            self.resolve_book_video_append_confirmation(ctx, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_append_confirmation_buttons_stay_stable_from_first_visible_pass() {
        let names = [
            "旅行の写真".to_owned(),
            "本".repeat(255),
            "長い本の名前".repeat(100),
        ];
        for size in [
            egui::vec2(1093.0, 614.0),
            egui::vec2(1600.0, 900.0),
            egui::vec2(2560.0, 1440.0),
        ] {
            for name in &names {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let mut first_visible_buttons = None;
                for pass in 0..8 {
                    let mut buttons = egui::Rect::NOTHING;
                    let output = ctx.run_pass(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            time: Some(pass as f64 / 60.0),
                            ..Default::default()
                        },
                        |ctx| {
                            let (_, _, rect) = draw_confirmation(ctx, name, 3, 1_520_000_000);
                            buttons = rect;
                        },
                    );
                    drop(crate::test_ui::headless_paint_output(output));
                    // The first pass measures an invisible Area. Every visible
                    // pass must already have its final position and size.
                    if pass == 0 {
                        continue;
                    }
                    assert!(
                        screen.contains_rect(buttons),
                        "{size:?}, name length {}, pass {pass}: {buttons:?}",
                        name.chars().count()
                    );
                    let expected = *first_visible_buttons.get_or_insert(buttons);
                    assert_eq!(
                        buttons,
                        expected,
                        "{size:?}, name length {}, pass {pass}",
                        name.chars().count()
                    );
                }
            }
        }
    }

    #[test]
    fn video_append_opening_enter_cannot_accept_but_next_fresh_enter_can() {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("books");
        let source = app.tmp.path().join("movie.mp4");
        std::fs::write(&source, b"video").unwrap();
        app.settings.book_root = Some(root);
        app.items = vec![crate::grid_item::GridItem::Video(source)];
        app.image_metas = vec![Some((0, 1_000_000_001))];
        app.selected = Some(0);
        let ctx = egui::Context::default();
        let key_input = |pressed| egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let opening = ctx.run_pass(key_input(true), |ctx| {
            app.add_grid_selection_to_named_book(ctx, "target".into());
            app.show_book_video_append_confirm_dialog(ctx);
        });
        drop(crate::test_ui::headless_paint_output(opening));
        assert!(app.book_video_append_confirmation.is_some());
        assert!(app.book_op_pending.is_none());
        let release = ctx.run_pass(key_input(false), |ctx| {
            app.show_book_video_append_confirm_dialog(ctx)
        });
        drop(crate::test_ui::headless_paint_output(release));
        let accepting = ctx.run_pass(key_input(true), |ctx| {
            app.show_book_video_append_confirm_dialog(ctx)
        });
        drop(crate::test_ui::headless_paint_output(accepting));
        assert!(app.book_video_append_confirmation.is_none());
        let pending = app
            .book_op_pending
            .take()
            .expect("next fresh press accepts the fixed request");
        assert!(
            pending
                .rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .is_ok()
        );
    }

    #[test]
    fn video_append_confirmation_ignores_enter_repeat_and_escape_cancels() {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("books");
        app.settings.book_root = Some(root.clone());
        app.items = vec![crate::grid_item::GridItem::Video(
            app.tmp.path().join("movie.mp4"),
        )];
        app.image_metas = vec![Some((0, 1_000_000_001))];
        app.selected = Some(0);
        let ctx = egui::Context::default();
        // egui computes repeat from its held-key state, not the supplied event flag.
        let priming_output = ctx.run_pass(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |_| {},
        );
        drop(crate::test_ui::headless_paint_output(priming_output));
        app.add_grid_selection_to_named_book(&ctx, "target".into());
        for (key, repeat) in [(egui::Key::Enter, true), (egui::Key::Escape, false)] {
            let output = ctx.run_pass(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| app.show_book_video_append_confirm_dialog(ctx),
            );
            drop(crate::test_ui::headless_paint_output(output));
            assert!(app.book_op_pending.is_none());
            assert_eq!(app.book_video_append_confirmation.is_some(), repeat);
        }
        assert!(!root.exists());
    }

    #[test]
    fn video_append_confirmation_long_book_name_buttons_fit_small_screen() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1093.0, 614.0));
        let output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let (_, _, buttons) =
                    draw_confirmation(ctx, &"長い本の名前".repeat(100), 100_000, u64::MAX);
                assert!(screen.contains_rect(buttons));
            },
        );
        drop(crate::test_ui::headless_paint_output(output));
    }
}
