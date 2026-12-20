use super::modal_backdrop::ModalWindow;
use crate::help_ask::{HelpAskPhase, HelpAskResult, SearchOnlyReason};

pub(crate) struct HelpUiAction {
    close: bool,
    submit: bool,
}

use crate::help_ask::input_id;

fn draw_window(
    ctx: &egui::Context,
    input: &mut String,
    phase: &HelpAskPhase,
    result: Option<&HelpAskResult>,
    reason: Option<SearchOnlyReason>,
    enter: bool,
    escape: bool,
    open_url: &mut dyn FnMut(&str),
) -> HelpUiAction {
    let modal = ModalWindow::new(egui::Id::unique("help_ask_window"));
    let backdrop = egui::Id::unique("help_ask_backdrop");
    modal.show_backdrop(ctx, backdrop);
    let top = modal.is_top_modal(ctx, backdrop);
    let input_focused = ctx.memory(|m| m.focused() == Some(input_id()));
    let mut open = true;
    let mut action = HelpUiAction {
        close: top && escape,
        submit: false,
    };
    let screen = ctx.content_rect();
    let width = (screen.width() - 96.0).clamp(240.0, 660.0);
    modal
        .window("マニュアルに質問")
        .open(&mut open)
        .collapsible(false)
        .default_pos(screen.min + egui::vec2(48.0, 32.0))
        .default_width(width)
        .max_width(width)
        .default_height((screen.height() - 96.0).min(450.0))
        .max_height(screen.height() - 96.0)
        .show(ctx, |ui| {
            let scroll = &mut ui.spacing_mut().scroll;
            scroll.floating_allocated_width = scroll.bar_inner_margin + scroll.bar_width;
            if reason.is_some() {
                ui.weak("AI の準備に失敗しました。場所の検索は使えます");
            }
            let question_label = ui.label("知りたいことを書いてください");
            ui.add_enabled_ui(phase.accepts_question(), |ui| {
                ui.horizontal(|ui| {
                    // The operation row stays outside the scrolling results.
                    let button_width =
                        ui.fonts_mut(|fonts| {
                            fonts.layout_no_wrap(
                                "質問する".into(),
                                egui::TextStyle::Button.resolve(ui.style()),
                                ui.visuals().text_color(),
                            )
                        })
                        .size()
                        .x + ui.spacing().button_padding.x * 2.0;
                    let edit_width =
                        (ui.available_width() - button_width - ui.spacing().item_spacing.x)
                            .max(60.0);
                    let mut output = crate::ime_focus::show_singleline(ui, input, None, |edit| {
                        edit.id(input_id())
                            .char_limit(200)
                            .desired_width(edit_width)
                    });
                    output.response.response =
                        output.response.response.labelled_by(question_label.id);
                    let clicked = ui
                        .add_enabled(!input.trim().is_empty(), egui::Button::new("質問する"))
                        .clicked();
                    action.submit = top && should_submit(input_focused, enter, clicked);
                });
            });
            // Reserve the two actual fixed rows below the results.
            let row = ui
                .spacing()
                .interact_size
                .y
                .max(ui.text_style_height(&egui::TextStyle::Body));
            let reserved = row * 2.0 + ui.spacing().item_spacing.y * 3.0;
            let height = (ui.available_height() - reserved).max(row);
            egui::ScrollArea::vertical()
                .id_salt("help_ask_results")
                .auto_shrink([false, false])
                .max_height(height)
                .show(ui, |ui| {
                    match phase {
                        HelpAskPhase::Preparing | HelpAskPhase::PreparingWithQuestion { .. } => {
                            ui.label("マニュアルを準備しています…");
                        }
                        HelpAskPhase::Working { .. } => {
                            ui.label("マニュアルを探しています…");
                        }
                        HelpAskPhase::Idle => {}
                    }
                    if let Some(result) = result {
                        if result.places.is_empty() {
                            ui.label("マニュアルに、近い場所が見つかりませんでした");
                            manual_link(
                                ui,
                                "トラブルシューティング",
                                "troubleshooting.html",
                                None,
                                open_url,
                            );
                            manual_link(ui, "よくある質問", "faq.html", None, open_url);
                        } else {
                            ui.heading("マニュアルの場所");
                            for place in &result.places {
                                if ui
                                    .link(format!(
                                        "{} > {}",
                                        place.page.title, place.section.heading
                                    ))
                                    .clicked()
                                {
                                    open_url(&crate::help_ask::place_url(place));
                                }
                            }
                        }
                    }
                });
            manual_link(
                ui,
                "詳しく知りたいとき: AI アプリと mIV を連携する",
                "tut-ai-integration.html",
                None,
                open_url,
            );
            if ui.button("閉じる").clicked() {
                action.close = true;
            }
        });
    action.close |= !open;
    action
}

fn should_submit(input_focused: bool, enter: bool, clicked: bool) -> bool {
    clicked || (input_focused && enter)
}

fn manual_link(
    ui: &mut egui::Ui,
    label: &str,
    page: &str,
    anchor: Option<&str>,
    open_url: &mut dyn FnMut(&str),
) {
    if ui.link(label).clicked() {
        open_url(&crate::ui_helpers::manual_url(page, anchor));
    }
}

impl crate::app::App {
    pub(crate) fn show_help_ask(&mut self, ctx: &egui::Context) {
        self.show_help_ask_with(ctx, &mut |url| {
            let _ = crate::external_links::open_url(url);
        });
    }

    fn show_help_ask_with(&mut self, ctx: &egui::Context, open_url: &mut dyn FnMut(&str)) {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        let Some(window) = self.help_ask.as_mut() else {
            return;
        };
        window.input_context = Some(ctx.clone());
        if !window.poll() {
            self.help_ask.take();
            crate::logger::log("help: session disconnected");
            self.show_feedback_toast(
                "マニュアルの検索を続けられませんでした。窓を開き直してください".into(),
            );
            return;
        }
        let enter = self.dialog_enter_pressed(ctx);
        let escape = self.dialog_escape_pressed(ctx);
        let window = self.help_ask.as_mut().unwrap();
        let action = draw_window(
            ctx,
            &mut window.input,
            &window.phase,
            window.last_result.as_ref(),
            window.reason,
            enter,
            escape,
            open_url,
        );
        let submitted = !action.close && action.submit && window.submit();
        if action.close {
            self.help_ask.take();
        } else if submitted {
            self.finish_text_input_submit(ctx, input_id());
        }
    }
}

/// Pure renderer fixture: no App, thread, files, or profile.
#[doc(hidden)]
pub fn draw_help_ask_snapshot_fixture(ctx: &egui::Context) {
    static PAGES: &[help_index::HelpPage] = &[help_index::HelpPage {
        id: "fullscreen.html",
        title: "フルスクリーン表示",
        sections: &[help_index::HelpSection {
            id: "fullscreen.html#panorama",
            heading: "360 度パノラマビュー",
            parts: &["説明"],
            aliases: &[],
        }],
    }];
    let result = HelpAskResult {
        places: vec![help_index::SectionRef {
            page: &PAGES[0],
            section: &PAGES[0].sections[0],
            score: 1.0,
        }],
    };
    draw_window(
        ctx,
        &mut "パノラマを見たい".to_owned(),
        &HelpAskPhase::Idle,
        Some(&result),
        None,
        false,
        false,
        &mut |_| {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn help_handler_enter_input_link_close_and_ime() {
        for target in ["input", "link", "close", "ime"] {
            let mut app = crate::app::setup_app_for_test();
            let (mut window, commands, events, _) = crate::help_ask::test_window(None);
            window.input = "知りたいこと".into();
            window.phase = HelpAskPhase::Idle;
            app.help_ask = Some(window);
            // Keep the sender alive and replace Shell with a no-op for link Enter.
            let mut h = crate::test_ui::builder()
                .with_context_setup(|ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::ime_focus::install_ime_input_policy(ctx);
                })
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui_state(
                    |ui, app: &mut crate::app::AppTestEnvForTest| {
                        app.update_ime_state(ui.ctx());
                        app.show_help_ask_with(ui.ctx(), &mut |_| {});
                    },
                    app,
                );
            h.run_steps(6);
            match target {
                "link" => h
                    .get_by_label("詳しく知りたいとき: AI アプリと mIV を連携する")
                    .focus(),
                "close" => h.get_by_label("閉じる").focus(),
                _ => {
                    crate::ime_focus::request_singleline_focus_id(&h.ctx, input_id());
                }
            }
            h.run_steps(2);
            if target == "ime" {
                h.event(egui::Event::Ime(egui::ImeEvent::Enabled));
                h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "確定前".into(),
                    active_range_chars: None,
                }));
                h.run_steps(2);
            }
            h.key_press(egui::Key::Enter);
            h.run_steps(2);
            if target == "input" {
                assert!(matches!(
                    commands.try_recv(),
                    Ok(crate::help_ask::Command::Ask { request_id: 1, .. })
                ));
                assert!(commands.try_recv().is_err());
            } else {
                assert!(commands.try_recv().is_err());
            }
            assert_eq!(h.state().help_ask.is_none(), target == "close");
            drop(events);
        }
    }

    #[test]
    fn help_handler_escape_closes_without_submitting() {
        let mut app = crate::app::setup_app_for_test();
        let (window, commands, events, lifetime) = crate::help_ask::test_window(None);
        app.help_ask = Some(window);
        let mut h = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.update_ime_state(ui.ctx());
                    app.show_help_ask_with(ui.ctx(), &mut |_| {});
                },
                app,
            );
        h.run_steps(6);
        crate::ime_focus::request_singleline_focus_id(&h.ctx, input_id());
        h.event(egui::Event::Ime(egui::ImeEvent::Enabled));
        h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "確定前".into(),
            active_range_chars: None,
        }));
        h.run_steps(2);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().help_ask.is_some());
        h.event(egui::Event::Ime(egui::ImeEvent::Disabled));
        h.run_steps(2);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().help_ask.is_none());
        assert!(commands.try_recv().is_err());
        assert!(lifetime.exit.load(std::sync::atomic::Ordering::Acquire));
        drop(events);
    }

    #[cfg(windows)]
    #[test]
    fn help_session_failure_logs_no_question_marker_and_closes() {
        let mut app = crate::app::setup_app_for_test();
        let marker = "HELP_PRIVATE_MARKER_1124";
        let (mut window, _commands, events, lifetime) = crate::help_ask::test_window(None);
        window.input = marker.into();
        app.help_ask = Some(window);
        drop(events); // Fake an abnormal session termination, without a process.
        let (_, lines) = crate::logger::capture_for_test(|| {
            app.show_help_ask_with(&egui::Context::default(), &mut |_| {});
        });
        assert!(
            lines
                .iter()
                .any(|line| line.contains("help: session disconnected"))
        );
        assert!(lines.iter().all(|line| !line.contains(marker)));
        assert!(app.help_ask.is_none());
        assert!(lifetime.exit.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn help_reopen_undo_cannot_restore_previous_question() {
        let mut app = crate::app::setup_app_for_test();
        let (mut window, _commands, events, _) = crate::help_ask::test_window(None);
        window.phase = HelpAskPhase::Idle;
        app.help_ask = Some(window);
        let mut h = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.update_ime_state(ui.ctx());
                    app.show_help_ask_with(ui.ctx(), &mut |_| {});
                },
                app,
            );
        h.run_steps(6);
        crate::ime_focus::request_singleline_focus_id(&h.ctx, input_id());
        h.event(egui::Event::Text("PRIVATE_OLD_QUESTION".into()));
        h.run_steps(10);
        assert_eq!(
            h.state().help_ask.as_ref().unwrap().input,
            "PRIVATE_OLD_QUESTION"
        );
        assert!(egui::text_edit::TextEditState::load(&h.ctx, input_id()).is_some());
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().help_ask.is_none());
        assert!(egui::text_edit::TextEditState::load(&h.ctx, input_id()).is_none());
        assert_ne!(h.ctx.memory(|m| m.focused()), Some(input_id()));
        let (mut window, _commands2, events2, _) = crate::help_ask::test_window(None);
        window.phase = HelpAskPhase::Idle;
        h.state_mut().help_ask = Some(window);
        h.run_steps(6);
        crate::ime_focus::request_singleline_focus_id(&h.ctx, input_id());
        h.run_steps(2);
        h.event(egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        });
        h.run_steps(2);
        assert_eq!(h.state().help_ask.as_ref().unwrap().input, "");
        drop((events, events2));
    }

    #[test]
    fn help_disconnect_and_root_close_discard_text_state_and_focus() {
        for root in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let (mut window, _commands, events, _) = crate::help_ask::test_window(None);
            window.input_context = Some(ctx.clone());
            egui::text_edit::TextEditState::default().store(&ctx, input_id());
            ctx.memory_mut(|m| m.request_focus(input_id()));
            app.help_ask = Some(window);
            if root {
                let mut raw = egui::RawInput::default();
                raw.viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .events
                    .push(egui::ViewportEvent::Close);
                ctx.begin_pass(raw);
                let _ = app.accept_root_lifecycle_before_frame(&ctx);
                ctx.end_pass().drop_without_applying_deltas();
                drop(events);
            } else {
                drop(events);
                app.show_help_ask_with(&ctx, &mut |_| {});
            }
            assert!(app.help_ask.is_none());
            assert!(egui::text_edit::TextEditState::load(&ctx, input_id()).is_none());
            assert_ne!(ctx.memory(|m| m.focused()), Some(input_id()));
        }
    }
    #[test]
    fn help_enter_only_submits_from_input_or_submit_button() {
        assert!(should_submit(true, true, false));
        assert!(!should_submit(false, true, false)); // link or close owns Enter
        assert!(should_submit(false, false, true));
        assert!(!should_submit(true, false, false)); // IME-confirmation helper returned false
    }
}
