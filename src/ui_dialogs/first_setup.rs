use eframe::egui;

use crate::app::App;
use crate::settings::{AiFeatureMode, UiTheme};

impl App {
    pub(crate) fn first_setup_visible(&self) -> bool {
        self.settings_boot_problem_source.is_none()
            && !self.settings.first_setup_completed
            && !self.startup_notice_viewer_open()
    }

    pub(crate) fn show_first_setup_dialog(&mut self, ctx: &egui::Context) {
        // settings.db を読めず defaults で保護起動した場合は「初回」ではない。
        // 復元案内を優先し、既定値を初回設定として保存しようとする誤解を防ぐ。
        if !self.first_setup_visible() {
            return;
        }

        let enter_pressed = self.dialog_enter_pressed(ctx);
        let old_image_folder_books_enabled = self.settings.auto_fullscreen_image_folders_enabled();
        let response = draw_first_setup_dialog(ctx, &mut self.settings, self.hq_setup.admission());
        if old_image_folder_books_enabled != self.settings.auto_fullscreen_image_folders_enabled() {
            self.auto_tag_listing_filter_changed();
        }
        let completed =
            first_setup_should_confirm(&response, enter_pressed, self.ime_input_active(ctx));

        if completed {
            let selected = first_setup_ai_mode(ctx, self.settings.ai_feature_mode);
            let download = crate::hq_model_addon::mode_requires_download(
                selected,
                self.hq_setup.allows_high_quality(),
            );
            self.settings.ai_feature_mode = if download {
                AiFeatureMode::Light
            } else {
                selected
            };
            self.settings.first_setup_completed = true;
            self.settings.save();
            self.apply_ai_feature_mode_change();
            if download {
                self.request_hq_model_setup(ctx);
            }
        }
    }
}

fn first_setup_ai_mode(ctx: &egui::Context, initial: AiFeatureMode) -> AiFeatureMode {
    ctx.data(|data| data.get_temp(egui::Id::unique("first_setup_ai_mode")))
        .unwrap_or(initial)
}

fn first_setup_should_confirm(
    response: &egui::ModalResponse<egui::Response>,
    enter_pressed: bool,
    ime_active: bool,
) -> bool {
    // Enter on a focused option/link belongs to that widget.
    let focus_allows_confirm = response
        .inner
        .ctx
        .memory(|memory| memory.focused().is_none_or(|id| id == response.inner.id));
    // egui also synthesizes button clicks from focused Enter/Space. Do not let
    // that bypass the dialog IME policy; keep pointer/accessibility activation.
    let ime_keyboard_click = ime_active
        && response.inner.ctx.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
        });
    response.inner.clicked_by(egui::PointerButton::Primary)
        || (response.inner.clicked() && !ime_keyboard_click)
        || (response.is_top_modal
            && !response.any_popup_open
            && focus_allows_confirm
            && enter_pressed)
}

/// Pure dialog rendering shared with small-viewport regression and snapshot tests.
/// Escape/backdrop clicks deliberately do not complete or skip first setup.
#[doc(hidden)]
pub fn draw_first_setup_dialog(
    ctx: &egui::Context,
    settings: &mut crate::settings::Settings,
    hq_admission: crate::hq_model_addon::Admission,
) -> egui::ModalResponse<egui::Response> {
    let mut selected_mode = first_setup_ai_mode(ctx, settings.ai_feature_mode);
    let response = super::show_startup_modal(ctx, egui::Id::unique("first_setup_modal"), |ui| {
        ui.set_width(560.0_f32.min((ctx.content_rect().width() - 48.0).max(1.0)));
        ui.heading("初回設定");
        ui.add_space(8.0);
        ui.label("使い始める前に、表示とAI処理の基本設定を選んでください。");

        let footer = super::startup_dialog_footer_height(ui, &["開始"], 26.0);
        super::startup_dialog_scroll_body(ui, "first_setup_options", footer, |ui| {
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(egui::RichText::new("テーマ").strong());
            if settings.ui_theme == UiTheme::Standard {
                settings.ui_theme = UiTheme::Light;
            }
            ui.radio_value(&mut settings.ui_theme, UiTheme::System, "システムと同じ");
            ui.radio_value(&mut settings.ui_theme, UiTheme::Light, "ライト");
            ui.radio_value(&mut settings.ui_theme, UiTheme::Dark, "ダーク");

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("表示時の AI 処理 (アップスケール / ノイズ除去)").strong(),
            );
            for &mode in AiFeatureMode::all() {
                ui.radio_value(
                    &mut selected_mode,
                    mode,
                    crate::hq_model_addon::mode_choice_label(mode, hq_admission),
                );
            }
            ui.label(
                egui::RichText::new(
                    "表示時の拡大・ノイズ除去、白黒漫画モデル・AI 着色に効きます。\n\
                     AI 着色 (V6) は「軽量」「高画質」、Sana は「高画質」で使えます。\n\
                     消しゴムや補正の被写体マスクなど編集ツールの AI は影響を受けません。\n\
                     AI 処理は GPU 負荷が高いため、表示が重い環境では「なし」を推奨します。\n\
                     高画質には、GPU によっては処理に時間がかかる AI モデルが含まれます。",
                )
                .weak(),
            );
            if ui
                .link("処理時間の目安を開く")
                .on_hover_text("ブラウザでマニュアルの AI 処理時間表を開きます。")
                .clicked()
            {
                let url =
                    crate::ui_helpers::manual_url("settings.html", Some("ai-processing-time"));
                crate::ui_helpers::open_url(&url);
            }

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(egui::RichText::new("ビューワモード").strong());
            ui.radio_value(
                &mut settings.detached_viewer_open_images_in_window,
                false,
                "フル機能ウィンドウ（編集機能あり）",
            );
            // サブ選択肢 (本の開き方 / 画像フォルダ) は ui.indent で 1 段字下げして、
            // 上位のモード選択 (フル機能 / 複数ウィンドウ) との階層を視覚的に分ける。
            // 字下げが無いと 4 つの radio が同列に見えて何を選ぶ設定か分からなくなる
            // (環境設定ページ pages.rs の viewer_mode_* と同じパターン)。
            ui.indent("first_setup_viewer_mode_full", |ui| {
                ui.add_enabled_ui(!settings.detached_viewer_open_images_in_window, |ui| {
                    ui.radio_value(
                        &mut settings.auto_fullscreen_zip_pdf,
                        false,
                        "本はページ一覧を表示して開く",
                    );
                    ui.radio_value(
                        &mut settings.auto_fullscreen_zip_pdf,
                        true,
                        "本はページを表示して開く",
                    );
                    ui.add_enabled_ui(settings.auto_fullscreen_zip_pdf, |ui| {
                        ui.checkbox(
                            &mut settings.auto_fullscreen_image_folders,
                            "画像のみのフォルダは、PDF/ZIP のように本として扱う",
                        );
                    });
                });
            });
            ui.add_space(8.0);
            ui.radio_value(
                &mut settings.detached_viewer_open_images_in_window,
                true,
                "複数ウィンドウ（編集機能なし）",
            );
            ui.indent("first_setup_viewer_mode_multi", |ui| {
                ui.add_enabled_ui(settings.detached_viewer_open_images_in_window, |ui| {
                    ui.checkbox(
                        &mut settings.auto_fullscreen_image_folders,
                        "画像のみのフォルダは、PDF/ZIP のように本として扱う",
                    );
                });
            });
        });
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(6.0);
        ui.button("開始")
    });
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("first_setup_ai_mode"), selected_mode));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    mod gpu_tests {
        use super::*;

        #[test]
        fn hq_first_setup_available_snapshot_dark() {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui_state(
                    |root_ui, settings: &mut crate::settings::Settings| {
                        crate::os_theme::apply_resolved(
                            root_ui.ctx(),
                            crate::os_theme::ResolvedTheme::Dark,
                        );
                        crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                            egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                root_ui,
                                |ui| {
                                    draw_first_setup_dialog(
                                        ui.ctx(),
                                        settings,
                                        crate::hq_model_addon::Admission::Local,
                                    );
                                },
                            );
                        });
                    },
                    crate::settings::Settings::default(),
                );
            harness.run_steps(12);
            harness.snapshot("hq_first_setup_available_dark");
        }
    }

    #[test]
    fn hq_first_setup_labels_follow_current_verification_without_changing_the_draft() {
        use crate::hq_model_addon::{Admission, mode_choice_label};
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 900.0))
            .build_ui_state(
                |ui, state: &mut (crate::settings::Settings, Admission)| {
                    draw_first_setup_dialog(ui.ctx(), &mut state.0, state.1);
                },
                (crate::settings::Settings::default(), Admission::Missing),
            );
        for admission in [
            Admission::Missing,
            Admission::Incomplete,
            Admission::Local,
            Admission::Downloaded,
        ] {
            harness.state_mut().1 = admission;
            harness.run_steps(2);
            for &mode in AiFeatureMode::all() {
                harness.get_by_label(&mode_choice_label(mode, admission));
            }
            assert_eq!(harness.state().0.ai_feature_mode, AiFeatureMode::Light);
            assert!(!harness.state().0.first_setup_completed);
        }
    }

    #[test]
    fn hq_first_setup_radio_is_a_draft_until_start() {
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 900.0))
            .build_ui_state(
                move |ui, settings: &mut crate::settings::Settings| {
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ui.ctx());
                        fonts_ready = true;
                        ui.ctx().request_repaint();
                        return;
                    }
                    draw_first_setup_dialog(
                        ui.ctx(),
                        settings,
                        crate::hq_model_addon::Admission::Missing,
                    );
                },
                crate::settings::Settings::default(),
            );
        harness.run();
        harness
            .get_by_label(&crate::hq_model_addon::mode_choice_label(
                AiFeatureMode::HighQuality,
                crate::hq_model_addon::Admission::Missing,
            ))
            .click();
        harness.run();
        assert_eq!(harness.state().ai_feature_mode, AiFeatureMode::Light);
        assert_eq!(
            first_setup_ai_mode(&harness.ctx, AiFeatureMode::Light),
            AiFeatureMode::HighQuality
        );
        assert!(!harness.state().first_setup_completed);
    }

    #[cfg(windows)]
    #[test]
    fn hq_first_setup_start_saves_only_admitted_mode_and_then_opens_download() {
        use crate::hq_model_addon::{InstalledModels, Source, StartupCheck};
        for check in [
            StartupCheck::Missing,
            StartupCheck::Available(InstalledModels {
                source: Source::Local,
                root: "unused".into(),
            }),
            StartupCheck::Incomplete("injected verification failure".into()),
        ] {
            let available = check.allows_high_quality();
            let admission = check.admission();
            let initial = if matches!(check, StartupCheck::Incomplete(_)) {
                AiFeatureMode::HighQuality
            } else {
                AiFeatureMode::Light
            };
            let mut app = crate::app::tests::phase_c_support::setup_app();
            app.settings.first_setup_completed = false;
            app.settings.ai_feature_mode = initial;
            assert!(app.settings.save_checked());
            app.install_hq_startup(&check, check.startup_notice(false));
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1093.0, 900.0))
                .build_ui_state(
                    move |ui, app: &mut crate::app::tests::phase_c_support::AppTestEnv| {
                        if !fonts_ready {
                            crate::ui_fonts::configure_fonts(ui.ctx());
                            fonts_ready = true;
                            ui.ctx().request_repaint();
                            return;
                        }
                        app.show_first_setup_dialog(ui.ctx());
                    },
                    app,
                );
            harness.run();
            harness
                .get_by_label(&crate::hq_model_addon::mode_choice_label(
                    AiFeatureMode::HighQuality,
                    admission,
                ))
                .click();
            harness.run();
            assert_eq!(harness.state().settings.ai_feature_mode, initial);
            harness.get_by_label("開始").click();
            harness.run();
            let expected = if available {
                AiFeatureMode::HighQuality
            } else {
                AiFeatureMode::Light
            };
            assert_eq!(harness.state().settings.ai_feature_mode, expected);
            assert!(harness.state().settings.first_setup_completed);
            assert_eq!(harness.state().hq_setup.confirming_for_test(), !available);
            let persisted = crate::settings_db::SettingsDb::open(harness.state().tmp.path())
                .unwrap()
                .load_into_settings()
                .unwrap();
            assert_eq!(persisted.ai_feature_mode, expected);
        }
    }

    #[test]
    fn first_setup_refits_after_viewport_shrinks() {
        #[derive(Default)]
        struct State {
            settings: crate::settings::Settings,
            confirmed: bool,
            watched: Vec<egui::Id>,
            responses: Vec<egui::Response>,
        }
        for scale in [1.0, 2.0] {
            for max_passes in [1, 2] {
                let mut first_draw = true;
                let mut harness = crate::test_ui::builder()
                    .with_size(egui::vec2(1920.0, 1440.0) / scale)
                    .with_pixels_per_point(scale)
                    .with_context_setup(move |ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        ctx.options_mut(|o| o.max_passes = max_passes.try_into().unwrap());
                    })
                    .build_ui_state(
                        move |root_ui, state: &mut State| {
                            let ctx = &root_ui.ctx().clone();
                            assert!((ctx.pixels_per_point() - scale).abs() < 0.01);
                            assert_eq!(ctx.native_pixels_per_point(), Some(scale));
                            assert_eq!(ctx.zoom_factor(), 1.0);
                            if first_draw {
                                crate::test_ui::assert_logical_viewport(
                                    ctx,
                                    egui::vec2(1920.0, 1440.0) / scale,
                                    scale,
                                );
                                first_draw = false;
                            }
                            let response = draw_first_setup_dialog(
                                ctx,
                                &mut state.settings,
                                crate::hq_model_addon::Admission::Missing,
                            );
                            state.confirmed |= first_setup_should_confirm(&response, false, false);
                            // Read inside the final pass: outside Context::run,
                            // read_response can prefer the discarded pass's widgets.
                            state.responses = state
                                .watched
                                .iter()
                                .map(|id| ctx.read_response(*id).unwrap())
                                .collect();
                        },
                        State::default(),
                    );
                harness.run();
                harness.state_mut().watched = ["初回設定", "開始"]
                    .map(|label| {
                        let node = harness.get_by_label(label);
                        unsafe {
                            egui::Id::from_high_entropy_bits(
                                (u128::from(node.accesskit_node().id()) >> 64) as u64,
                            )
                        }
                    })
                    .to_vec();
                for size in [
                    egui::vec2(1093.0, 614.0),
                    egui::vec2(1920.0, 1440.0),
                    egui::vec2(1093.0, 614.0),
                ] {
                    // Harness set_size takes current egui points. winit divides
                    // native client pixels by effective ppp before RawInput.
                    harness.set_size(size / scale);
                    harness.step();
                    if max_passes == 1 {
                        // With the pass budget exhausted, only scheduled repaints
                        // may settle the new placement. Never force settling frames.
                        harness.run();
                    }
                    crate::test_ui::assert_logical_viewport(&harness.ctx, size / scale, scale);
                    let viewport = harness.ctx.content_rect();
                    assert!(
                        (viewport.size() * scale - size).length() < 1.0,
                        "scale {scale}: {viewport:?}, native {size:?}"
                    );
                    for response in &harness.state().responses {
                        assert!(
                            viewport.contains_rect(response.rect),
                            "scale {scale}, passes {max_passes}: {:?} in {viewport:?}",
                            response.rect
                        );
                        assert!(response.interact_rect.contains_rect(response.rect));
                    }
                    harness.run();
                }
                let pos = harness.state().responses[1].rect.center();
                harness.hover_at(pos);
                harness.run();
                assert!(harness.state().responses[1].hovered());
                for pressed in [true, false] {
                    harness.event(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                harness.run();
                assert!(harness.state().confirmed, "scale {scale}: footer click");
            }
        }
    }

    #[test]
    fn first_setup_start_button_is_visible_and_clickable_on_small_viewports() {
        for size in [
            egui::vec2(1093.0, 614.0),
            egui::vec2(1366.0, 728.0),
            egui::vec2(640.0, 480.0),
            egui::vec2(480.0, 360.0),
        ] {
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder().with_size(size).build_ui_state(
                move |root_ui,
                      state: &mut (
                    crate::settings::Settings,
                    bool,
                    Option<(egui::Rect, egui::Rect)>,
                )| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    let response = draw_first_setup_dialog(
                        ctx,
                        &mut state.0,
                        crate::hq_model_addon::Admission::Missing,
                    );
                    state.2 = Some((response.inner.rect, response.inner.interact_rect));
                    state.1 |= first_setup_should_confirm(&response, false, false);
                },
                (crate::settings::Settings::default(), false, None),
            );
            harness.run();
            let (rect, interact_rect) = harness.state().2.unwrap();
            assert!(
                egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(rect),
                "{size:?}: {rect:?}"
            );
            assert!(
                interact_rect.contains_rect(rect),
                "{size:?}: {rect:?} clipped to {interact_rect:?}"
            );
            harness.get_by_label("開始").click();
            harness.run();
            assert!(harness.state().1, "{size:?}");
        }
    }

    #[test]
    #[expect(
        deprecated,
        reason = "Exercise retained IME compatibility notifications and cancellation ordering"
    )]
    fn first_setup_enter_confirms_defaults_but_ime_enter_and_escape_do_not() {
        for (key, composing, focus_start, expected) in [
            (egui::Key::Enter, false, false, true),
            (egui::Key::Enter, true, false, false),
            (egui::Key::Escape, false, false, false),
            (egui::Key::Enter, false, true, true),
            (egui::Key::Enter, true, true, false),
            (egui::Key::Space, true, true, false),
        ] {
            // Test the handler's decision without saving settings or starting AI.
            let mut app = crate::app::setup_app_for_test();
            app.settings.first_setup_completed = false;
            let ctx = egui::Context::default();
            crate::ime_focus::install_ime_input_policy(&ctx);
            // Modal ownership and Area geometry are published on the next frame.
            let mut start_id = None;
            for _ in 0..3 {
                let _ = ctx
                    .run_pass(egui::RawInput::default(), |ctx| {
                        let hq_admission = app.hq_setup.admission();
                        start_id = Some(
                            draw_first_setup_dialog(ctx, &mut app.settings, hq_admission)
                                .inner
                                .id,
                        );
                    })
                    .drop_without_applying_deltas();
            }
            if focus_start {
                ctx.memory_mut(|memory| memory.request_focus(start_id.unwrap()));
            }
            let mut events = Vec::new();
            if composing {
                events.push(egui::Event::Ime(egui::ImeEvent::Enabled));
                events.push(egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "設定".into(),
                    active_range_chars: None,
                }));
            }
            events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx
                .run_pass(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        let enter = app.dialog_enter_pressed(ctx);
                        let hq_admission = app.hq_setup.admission();
                        let response =
                            draw_first_setup_dialog(ctx, &mut app.settings, hq_admission);
                        let ime_active = app.ime_input_active(ctx);
                        assert_eq!(
                            first_setup_should_confirm(&response, enter, ime_active),
                            expected
                        );
                        if expected && !focus_start {
                            ctx.memory_mut(|memory| {
                                memory.request_focus(egui::Id::unique("focused_option"))
                            });
                            assert!(!first_setup_should_confirm(&response, enter, ime_active));
                        }
                    },
                )
                .drop_without_applying_deltas();
            assert!(!app.settings.first_setup_completed);
        }
    }
}
