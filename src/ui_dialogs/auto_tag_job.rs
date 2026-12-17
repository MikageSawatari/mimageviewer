//! Menu admission and modeless progress for the App-owned tagging activity.
use crate::app::App;
use crate::auto_tag_job::{AutoTagActivity, AutoTagProgress};
use crate::feedback::FeedbackKind;
use eframe::egui;
use std::path::Path;

impl App {
    pub(crate) fn auto_tag_creation_disabled_reason(
        &self,
        background: bool,
    ) -> Option<&'static str> {
        if self.remote_session_blocks_local_control() {
            return Some("リモート閲覧中は AI でタグを付けられません");
        }
        if matches!(
            self.auto_tag.as_deref(),
            Some(AutoTagActivity::Removing { .. })
        ) {
            return Some("AI のタグの消去を処理しています。終わってから選んでください");
        }
        if self.main_chrome_pointer_blocked() {
            return Some("ほかの操作を終えてから AI でタグを付けてください");
        }
        if matches!(self.auto_tag.as_deref(), Some(AutoTagActivity::Stopping(_))) {
            return Some("前の AI のタグの作成の終了を待ってください");
        }
        if self.tagger_setup.finishing_operation() {
            return Some("追加モデルの前の処理が終わってから選んでください");
        }
        if self.auto_tag_targets(background).paths.is_empty() {
            return Some(crate::context_menu_model::AUTO_TAG_NO_TARGET_REASON);
        }
        None
    }

    pub(crate) fn request_auto_tags_from_ui(&mut self, ctx: &egui::Context, background: bool) {
        if let Some(reason) = self.auto_tag_creation_disabled_reason(background) {
            self.show_feedback_result(reason.into(), FeedbackKind::Info);
            return;
        }
        let targets = self.auto_tag_targets(background);
        let targets = match self.request_folder_targets(
            ctx,
            background,
            targets,
            crate::app::folder_targets::FolderTargetPurpose::AutoTag,
        ) {
            Ok(()) => return,
            Err(targets) => targets,
        };
        self.request_auto_tags_for_targets(ctx, targets);
    }

    pub(crate) fn request_auto_tags_for_targets(
        &mut self,
        ctx: &egui::Context,
        targets: crate::auto_tag_job::AutoTagTargets,
    ) {
        match self.request_auto_tags(targets) {
            Ok(true) => self.request_tagger_model_for_auto_tags(ctx),
            Ok(false) => self.show_auto_tag_progress = true,
            Err(error) => self.show_feedback_result(error, FeedbackKind::Info),
        }
    }

    pub(crate) fn show_auto_tag_job_progress(&mut self, ctx: &egui::Context) {
        if !self.show_auto_tag_progress {
            return;
        }
        let escape = self.dialog_escape_pressed(ctx)
            && ctx.viewport_id() == egui::ViewportId::ROOT
            && ctx.input(|input| input.viewport().focused).unwrap_or(true)
            && !self.common_modal_dialog_open()
            && !egui::Popup::is_any_open(ctx)
            && !ctx.any_popup_open()
            && ctx.memory(|memory| {
                memory
                    .layer_ids()
                    .filter(|layer| {
                        layer.order == egui::Order::Middle
                            && memory.areas().is_visible(layer)
                            && memory.areas().parent_layer(*layer).is_none()
                    })
                    .last()
            }) == Some(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique("auto_tag_job_progress"),
            ))
            && matches!(
                self.keyboard_owner_for_pass(ctx),
                crate::keyboard_input::KeyboardOwner::ApplicationShortcut { .. }
                    | crate::keyboard_input::KeyboardOwner::FocusedUi { .. }
            );
        if escape {
            ctx.input_mut(|input| {
                input.consume_key(input.modifiers, egui::Key::Escape);
            });
            self.show_auto_tag_progress = false;
            return;
        }
        let (job, stopping) = match self.auto_tag.as_deref() {
            Some(AutoTagActivity::Running(job)) => (job, false),
            Some(AutoTagActivity::Stopping(job)) => (job, true),
            _ => {
                self.show_auto_tag_progress = false;
                return;
            }
        };
        if draw_progress_with_elapsed(
            ctx,
            &job.progress,
            job.current_path(),
            stopping,
            &mut self.show_auto_tag_progress,
            job.started_at.elapsed(),
        ) {
            self.stop_auto_tag_job();
        }
    }
}

#[cfg(test)]
fn draw_progress(
    ctx: &egui::Context,
    progress: &AutoTagProgress,
    current: Option<&Path>,
    stopping: bool,
    open: &mut bool,
) -> bool {
    draw_progress_with_elapsed(
        ctx,
        progress,
        current,
        stopping,
        open,
        std::time::Duration::ZERO,
    )
}

fn draw_progress_with_elapsed(
    ctx: &egui::Context,
    progress: &AutoTagProgress,
    current: Option<&Path>,
    stopping: bool,
    open: &mut bool,
    elapsed: std::time::Duration,
) -> bool {
    let mut stop = false;
    let mut close = false;
    egui::Window::new("AI でタグを付ける")
        .id(egui::Id::unique("auto_tag_job_progress"))
        .open(open)
        .default_pos(ctx.content_rect().min + egui::vec2(16.0, 16.0))
        .default_width(420.0)
        .max_width((ctx.content_rect().width() - 32.0).max(180.0))
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 130.0).max(40.0)).show(ui, |ui| {
            ui.label(format!("{} / {} 件", progress.done, progress.total));
            ui.add(
                egui::Label::new(
                    current
                        .and_then(Path::file_name)
                        .unwrap_or_default()
                        .to_string_lossy(),
                )
                .truncate(),
            );
            ui.label(format!(
                "作成 {} / 既にあり {}",
                progress.created, progress.already_created
            ));
            ui.label(format!(
                "対象外 {} (動画の表紙 {})",
                progress.unsupported, progress.video_cover
            ));
            ui.label(format!(
                "ファイルなし {} / 未変換 {} / パスワードが必要 {}",
                progress.missing, progress.unconverted, progress.password_required
            ));
            ui.label(format!(
                "読めなかった・失敗 {} / 変更により破棄 {}",
                progress.failed, progress.discarded
            ));
            if let Some(remaining) = crate::app::folder_targets::remaining_time(elapsed, progress.done, progress.total) {
                ui.label(remaining);
            }
            ui.label("閉じても作業は続きます。ツールメニューの『AI のタグ付けの作成状況』で開き直せます。");
            });
            ui.horizontal(|ui| {
                close = ui.button("閉じる").clicked();
                stop = ui
                    .add_enabled(!stopping, egui::Button::new("中止"))
                    .clicked();
                if stopping {
                    ui.label("終了しています...");
                }
            });
        });
    if close {
        *open = false;
    }
    stop
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::auto_tag_job_worker::AutoTagWorker;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn auto_tag_progress_stop_with_preferences_and_vlm_remove_confirmation() {
        use crate::ui_dialogs::preferences::{PreferencesOpenRequest, PreferencesPage};
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("one.png");
        app.request_auto_tags(vec![path].into()).unwrap();
        let mut channels = None;
        app.auto_tag_model_ready_with_for_test(|cancel| {
            let (worker, commands, events) = AutoTagWorker::test_channels(cancel);
            channels = Some((commands, events));
            Ok(worker)
        })
        .unwrap();
        let _channels = channels.unwrap();
        app.show_auto_tag_progress = true;
        app.open_preferences_request(PreferencesOpenRequest {
            page: PreferencesPage::Startup,
            anchor: None,
        });
        app.vlm_setup.set_confirmation_for_test(true);
        crate::ui_dialogs::modal_backdrop::test_support::check_real_progress_peer(
            app,
            |app, ctx| {
                app.show_tagger_setup_dialog(ctx);
                app.show_auto_tag_job_progress(ctx);
                app.show_preferences_dialog(ctx);
                app.show_vlm_addon_dialog(ctx);
            },
            |app| matches!(app.auto_tag.as_deref(), Some(AutoTagActivity::Stopping(_))),
            egui::Id::unique("vlm_model_dialog"),
        );
    }

    #[test]
    fn auto_tag_progress_tools_menu_reopens_running_job_without_interrupting_it() {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("one.png");
        app.request_auto_tags(vec![path].into()).unwrap();
        let mut channels = None;
        app.auto_tag_model_ready_with_for_test(|cancel| {
            let (worker, commands, events) = AutoTagWorker::test_channels(cancel);
            channels = Some((commands, events));
            Ok(worker)
        })
        .unwrap();
        let _channels = channels.unwrap();
        app.show_auto_tag_progress = false;
        let label = app
            .keymap
            .menu_command_label(crate::keymap::MenuCommandId::ToolsShowAutoTagProgress);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1600.0, 700.0))
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.note_main_chrome_pointer_block_transition(ui.ctx());
                    app.render_menubar(ui);
                },
                app,
            );
        harness.run_steps(4);
        harness
            .get_by_label(crate::keymap::TopMenuId::Tools.label())
            .click();
        harness.run_steps(2);
        harness.get_by_label(&label).click();
        harness.run_steps(2);
        assert!(harness.state().show_auto_tag_progress);
        let Some(AutoTagActivity::Running(job)) = harness.state().auto_tag.as_deref() else {
            panic!()
        };
        assert_eq!((job.progress.done, job.progress.total), (0, 1));
    }

    #[test]
    fn auto_tag_progress_close_and_escape_preserve_running_job() {
        for close in ["Close window", "閉じる", "Escape"] {
            let mut app = crate::app::setup_app_for_test();
            app.request_auto_tags(vec!["a.png".into()].into()).unwrap();
            let mut channels = None;
            app.auto_tag_model_ready_with_for_test(|cancel| {
                let (worker, commands, events) = AutoTagWorker::test_channels(cancel);
                channels = Some((commands, events));
                Ok(worker)
            })
            .unwrap();
            let _channels = channels.unwrap();
            app.show_auto_tag_progress = true;
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(900.0, 600.0))
                .build_ui_state(
                    |ui, app: &mut crate::app::AppTestEnvForTest| {
                        app.show_auto_tag_job_progress(ui.ctx())
                    },
                    app,
                );
            harness.run_steps(4);
            if close == "Escape" {
                harness.key_press(egui::Key::Escape);
            } else {
                harness.get_by_label(close).click();
            }
            harness.run_steps(2);
            assert!(!harness.state().show_auto_tag_progress);
            assert!(matches!(
                harness.state().auto_tag.as_deref(),
                Some(AutoTagActivity::Running(_))
            ));
        }
    }

    #[test]
    fn auto_tag_progress_small_window_stop_button_visible() {
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    |ui, stopped: &mut bool| {
                        *stopped |= draw_progress(
                            ui.ctx(),
                            &AutoTagProgress {
                                total: 100,
                                done: 10,
                                ..Default::default()
                            },
                            Some(Path::new("長い名前です.png")),
                            false,
                            &mut true,
                        );
                    },
                    false,
                );
            harness.run_steps(4);
            let stop = harness.get_by_role_and_label(egui::accesskit::Role::Button, "中止");
            assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(stop.rect()));
            let close = harness.get_by_role_and_label(egui::accesskit::Role::Button, "閉じる");
            assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(close.rect()));
            stop.click();
            harness.run_steps(2);
            assert!(*harness.state());
        }
    }

    #[test]
    fn auto_tag_progress_escape_preserves_text_ime_modal_and_covering_windows() {
        for owner in ["text", "ime", "modal", "covered"] {
            let mut app = crate::app::setup_app_for_test();
            app.request_auto_tags(vec!["a.png".into()].into()).unwrap();
            let mut channels = None;
            app.auto_tag_model_ready_with_for_test(|cancel| {
                let (worker, commands, events) = AutoTagWorker::test_channels(cancel);
                channels = Some((commands, events));
                Ok(worker)
            })
            .unwrap();
            let _channels = channels.unwrap();
            app.show_auto_tag_progress = true;
            if owner == "text" {
                app.search_has_focus = true;
            } else if owner == "modal" {
                app.open_folder_dialog.open();
            }
            let mut harness = crate::test_ui::builder()
                .with_context_setup(|ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::ime_focus::install_ime_input_policy(ctx);
                })
                .with_size(egui::vec2(900.0, 600.0))
                .build_ui_state(
                    move |ui, app: &mut crate::app::AppTestEnvForTest| {
                        app.show_auto_tag_job_progress(ui.ctx());
                        if owner == "covered" {
                            egui::Window::new("Another tool").show(ui.ctx(), |ui| {
                                ui.label("Another window owns Escape");
                            });
                        }
                    },
                    app,
                );
            harness.run_steps(4);
            if owner == "ime" {
                harness.event(egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "変換中".into(),
                    active_range_chars: None,
                }));
                harness.run_steps(1);
            }
            harness.key_press(egui::Key::Escape);
            harness.run_steps(2);
            assert!(harness.state().show_auto_tag_progress, "{owner}");
            assert!(matches!(
                harness.state().auto_tag.as_deref(),
                Some(AutoTagActivity::Running(_))
            ));
        }
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;

    #[test]
    fn auto_tag_progress_snapshots_with_background_notice_and_eta() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for dark in [false, true] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(640.0, 420.0))
                .build_ui(move |ui| {
                    crate::os_theme::apply_resolved(
                        ui.ctx(),
                        if dark {
                            crate::os_theme::ResolvedTheme::Dark
                        } else {
                            crate::os_theme::ResolvedTheme::Light
                        },
                    );
                    draw_progress_with_elapsed(
                        ui.ctx(),
                        &AutoTagProgress {
                            total: 220000,
                            done: 20,
                            created: 18,
                            already_created: 2,
                            ..Default::default()
                        },
                        Some(Path::new("表紙の画像.png")),
                        false,
                        &mut true,
                        std::time::Duration::from_secs(30),
                    );
                });
            harness.run_steps(4);
            harness.snapshot(if dark {
                "auto_tag_progress_background_dark"
            } else {
                "auto_tag_progress_background_light"
            });
            snapshots.extend(harness.take_snapshot_results());
        }
        snapshots.unwrap();
    }
}
