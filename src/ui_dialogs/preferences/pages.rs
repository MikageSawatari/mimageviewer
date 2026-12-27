use super::*;
use crate::context_menu_model::{
    ContextMenuItemId, ContextMenuLayoutSettings, ContextMenuParentId, ContextMenuPreviewItemState,
    ContextMenuPreviewScenario, ContextMenuSeparatorBefore, context_menu_layout_preview,
};
#[cfg(test)]
use crate::keymap::compact_operation_label_with_suffixes;
use crate::keymap::{
    BindingConflict, BindingConflictKind, Chord, KeyAction, KeyContext, KeyName, KeyTrigger,
    Keymap, MenuCommandId, MenuCommandOrderSettings, MenuLayoutSettings, ModKind,
    ReservedBindingKind, TopMenuId, compact_key_action_label, compact_operation_label,
    menu_command_can_be_hidden, menu_command_spec, menu_commands_for_parent,
    parse_chord_for_action, pin_settings_always_on_top_command,
};
use crate::ring_shortcut::ring_bindings_for_key_action;
use crate::ring_shortcut::{
    MouseGestureDirection, RightDragContext, RightDragMode, RingActionId, RingDirection,
    RingShortcutContext, RingShortcutSettings, ViewerShortRightClickAction,
    format_mouse_gesture_pattern, mouse_gesture_direction_from_delta,
};
use crate::settings::{
    self, AiFeatureMode, AppIconColor, ArchiveFileHandling, CachePolicy, FullscreenFitMode,
    FullscreenHorizontalCursorDirection, FullscreenJumpMode, FullscreenNScrollOrder,
    FullscreenPageStartPosition, FullscreenSeekDirection, FullscreenUpDownKeyAction,
    FullscreenWheelAction, FullscreenWheelZoomStep, GridItemDisplayKind, Parallelism,
    ReadingDirection, ReadingFlow, SortOrder, SpreadMode, StartupFolderMode, StartupWindowState,
    TextContrast, UI_FONT_VERTICAL_ADJUST_MAX, UI_FONT_VERTICAL_ADJUST_MIN, UiFontSelection,
    UiTheme,
};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashSet};

#[cfg(test)]
pub(super) use crate::ui_dialogs::ref_board_settings::draw_hotkey_row as draw_ref_board_hotkey_row;
#[cfg(test)]
#[path = "pages/panel_slider_tests.rs"]
mod panel_slider_tests;

pub(super) fn draw_preferences_restore_position_setting(
    ui: &mut egui::Ui,
    settings: &mut Settings,
) {
    ui.checkbox(
        &mut settings.preferences_restore_position,
        "環境設定を開き直したときに前回の位置を復元する",
    )
    .on_hover_text(
        "アプリを終了するまで、ページ、スクロール位置、選択項目や折りたたみ状態を覚えます。",
    );
}
pub(super) fn draw_notification_duration_setting(
    ui: &mut egui::Ui,
    value: &mut crate::settings::NotificationDuration,
) {
    use crate::settings::NotificationDuration;
    ui.label(egui::RichText::new("通知の表示時間").strong());
    ui.horizontal_wrapped(|ui| {
        for choice in [
            NotificationDuration::Short,
            NotificationDuration::Standard,
            NotificationDuration::Long,
        ] {
            ui.radio_value(value, choice, choice.label());
        }
    });
    ui.label(
        egui::RichText::new(
            "警告・エラーは「短い」でも標準の時間を確保します。進捗表示には適用しません。",
        )
        .weak(),
    );
}

fn draw_ai_feature_modes(
    ui: &mut egui::Ui,
    selected: &mut AiFeatureMode,
    hq_admission: crate::hq_model_addon::Admission,
) {
    for &mode in AiFeatureMode::all() {
        let response = ui.radio_value(
            selected,
            mode,
            crate::hq_model_addon::mode_choice_label(mode, hq_admission),
        );
        crate::ai::model_footprint::tooltip(
            response,
            crate::ai::model_footprint::mode_tooltip(mode),
        );
    }
}

fn app_icon_sample_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("preferences_app_icon_samples");
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let started = crate::perf::is_enabled().then(std::time::Instant::now);
    // Embedded, bounded samples: decode once per egui Context and upload a single
    // 224 x 32 atlas. Keeping the handle avoids work on subsequent UI frames.
    let size = 32;
    let mut atlas = image::RgbaImage::new(size * AppIconColor::ALL.len() as u32, size);
    for (index, color) in AppIconColor::ALL.into_iter().enumerate() {
        let sample = image::load_from_memory(color.png_bytes())
            .expect("embedded application icon PNG")
            .resize_exact(size, size, image::imageops::FilterType::Triangle)
            .to_rgba8();
        image::imageops::replace(&mut atlas, &sample, index as i64 * i64::from(size), 0);
    }
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [atlas.width() as usize, atlas.height() as usize],
        atlas.as_raw(),
    );
    let texture = ctx.load_texture(
        "preferences_app_icon_samples",
        image,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    if let Some(started) = started {
        crate::perf::emit_ms("ui", "app_icon_samples", 0, started);
    }
    texture
}

pub(super) fn draw_app_icon_color_setting(
    ui: &mut egui::Ui,
    selected: &mut AppIconColor,
    running: AppIconColor,
) {
    ui.label(egui::RichText::new("アプリのアイコンの色").strong());
    let texture = app_icon_sample_texture(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        for (index, color) in AppIconColor::ALL.into_iter().enumerate() {
            let count = AppIconColor::ALL.len() as f32;
            let uv = egui::Rect::from_min_max(
                egui::pos2(index as f32 / count, 0.0),
                egui::pos2((index + 1) as f32 / count, 1.0),
            );
            let sample = egui::Image::new((texture.id(), egui::vec2(32.0, 32.0))).uv(uv);
            if ui
                .add(
                    egui::Button::image_and_text(sample, color.display_name())
                        .selected(*selected == color),
                )
                .clicked()
            {
                *selected = color;
            }
        }
    });
    ui.label(
        egui::RichText::new(
            "mIV の窓・タスクバー・通知領域のアイコンの色を選びます。次回の起動から変わります。",
        )
        .weak(),
    );
    ui.label(
        egui::RichText::new(
            "色を変えて mIV を再起動すると、タスクバーでは前の色のピン留めとは別のボタンになります。前の色のピン留めを外し、起動中のボタンを右クリックしてピン留めし直してください。",
        )
        .weak(),
    );
    ui.label(
        egui::RichText::new(
            "スタートメニュー・デスクトップのショートカットと、エクスプローラーで見える mimageviewer.exe のアイコンは変わりません。",
        )
        .weak(),
    );
    if *selected != running {
        ui.label(
            egui::RichText::new(format!(
                "今の窓は起動したときの色 ({}) です",
                running.display_name()
            ))
            .weak(),
        );
    }
}

#[cfg(test)]
mod app_icon_color_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn app_icon_color_samples_keep_one_small_texture_per_context() {
        let ctx = egui::Context::default();
        let first = app_icon_sample_texture(&ctx);
        assert_eq!(first.resolution(), [32 * AppIconColor::ALL.len(), 32]);
        for _ in 0..3 {
            assert_eq!(app_icon_sample_texture(&ctx).id(), first.id());
        }
    }

    #[test]
    fn app_icon_color_buttons_select_all_colors_and_keep_running_color() {
        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            for width in [320.0, 560.0] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(width, 700.0))
                    .build_ui_state(
                        move |root_ui, settings| {
                            crate::os_theme::apply_resolved(root_ui.ctx(), theme);
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                draw_app_icon_color_setting(
                                    ui,
                                    &mut settings.app_icon_color,
                                    AppIconColor::Pink,
                                );
                            });
                        },
                        Settings::default(),
                    );
                harness.run();
                for color in AppIconColor::ALL {
                    let button = harness.get_by_label(color.display_name());
                    assert!(harness.ctx.content_rect().contains_rect(button.rect()));
                    button.click();
                    harness.run();
                    assert_eq!(harness.state().app_icon_color, color);
                    if color != AppIconColor::Pink {
                        let note = format!(
                            "今の窓は起動したときの色 ({}) です",
                            AppIconColor::Pink.display_name()
                        );
                        let response = harness.get_by_label(&note);
                        assert!(harness.ctx.content_rect().contains_rect(response.rect()));
                    }
                }
            }
        }
    }
}

fn draw_image_folder_book_setting(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    multi_window_row: bool,
) {
    let current_mode_row = state.settings.detached_viewer_open_images_in_window == multi_window_row;
    let enabled = current_mode_row && (multi_window_row || state.settings.auto_fullscreen_zip_pdf);
    let draw = |ui: &mut egui::Ui, state: &mut PreferencesState| {
        ui.add_enabled_ui(enabled, |ui| {
            ui.checkbox(
                &mut state.settings.auto_fullscreen_image_folders,
                "画像のみのフォルダは、PDF/ZIP のように本として扱う",
            );
        });
    };
    if current_mode_row {
        anchored(ui, state, "general/image-folder-book", draw);
    } else {
        // Keep the same row layout, but only the current mode owns the search target.
        ui.scope(|ui| draw(ui, state));
    }
}

pub(super) fn page_general(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;
    if state.transfer_feedback.is_some() {
        super::transfer::render_transfer_feedback(ui, state.transfer_feedback.as_ref());
        ui.separator();
    }
    anchored(ui, state, "general/theme", |ui, state| {
        ui.label(egui::RichText::new("テーマ").strong());
        ui.add_space(4.0);
        // Standard は旧設定互換のため enum に残っているが、UI では表示しない (System = 追従 or Light)。
        // 保存値が Standard になっていたら Light に寄せる (System に勝手に戻すのは避ける)。
        if state.settings.ui_theme == UiTheme::Standard {
            state.settings.ui_theme = UiTheme::Light;
        }
        ui.radio_value(
            &mut state.settings.ui_theme,
            UiTheme::System,
            "システムに合わせる (Windows のアプリ用色に追従)",
        );
        ui.radio_value(
            &mut state.settings.ui_theme,
            UiTheme::Light,
            "ライト (サムネイル白基調)",
        );
        ui.radio_value(
            &mut state.settings.ui_theme,
            UiTheme::Dark,
            "ダーク (全体暗色)",
        );
    });
    ui.add_space(10.0);
    anchored(ui, state, "general/text-contrast", |ui, state| {
        ui.label(egui::RichText::new("文字のコントラスト").strong());
        ui.horizontal(|ui| {
            ui.radio_value(
                &mut state.settings.text_contrast,
                TextContrast::Standard,
                TextContrast::Standard.label(),
            );
            ui.radio_value(
                &mut state.settings.text_contrast,
                TextContrast::Strong,
                TextContrast::Strong.label(),
            );
        });
        ui.label(
            egui::RichText::new(
                "メイン画面、メニュー、ダイアログ、フルスクリーンの文字をまとめて切り替えます。",
            )
            .weak(),
        );
    });
    ui.add_space(12.0);
    anchored(ui, state, "general/app-icon-color", |ui, state| {
        draw_app_icon_color_setting(
            ui,
            &mut state.settings.app_icon_color,
            crate::app_icon::process_color(),
        );
    });
    ui.add_space(12.0);
    anchored(ui, state, "general/notification-duration", |ui, state| {
        draw_notification_duration_setting(ui, &mut state.settings.notification_duration);
    });
    ui.add_space(12.0);
    anchored(ui, state, "general/restore-position", |ui, state| {
        draw_preferences_restore_position_setting(ui, &mut state.settings);
    });
    ui.add_space(12.0);
    ui.label(
        egui::RichText::new(format!(
            "画像の余白色と動画の余白色は「表示 › 閲覧表示」で変更できます。{}",
            shortcut_keymap
                .ui_chord_label(crate::keymap::KeyAction::FsBgCycle)
                .map(|key| format!(
                    "\n{key} キーは透過画像内の背景だけを循環します (黒 → 白 → 市松)。"
                ))
                .unwrap_or_default()
        ))
        .weak(),
    );

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(8.0);
    anchored(ui, state, "general/ai-processing", |ui, state| {
        ui.label(egui::RichText::new("表示時の AI 処理 (アップスケール / ノイズ除去)").strong());
        ui.add_space(4.0);
        draw_ai_feature_modes(ui, &mut state.settings.ai_feature_mode, state.hq_admission);
        ui.label(
            egui::RichText::new(
                "画像を見るときの自動アップスケール・ノイズ除去と、白黒漫画モデル・AI 着色に効きます。\n\
             表示が重い、オンボード GPU、低スペック環境では「なし」を推奨します。\n\
             軽量では高速汎用・漫画トーン保持モデルと AI 着色 (V6) を使えます。ノイズ除去は実行しません。\n\
             高画質では写真・イラスト・質感保持モデルとノイズ除去、白黒漫画モデルと AI 着色 (Sana / V6) も使えます。\n\
             AI 着色の Sana モデルには「高画質」が必要です。\n\
             「高画質」を選び、その追加モデルが無い場合は、確定後に取得の画面が開きます。\n\
             AI 着色のモデルは補正パネルか、拡張と診断の「AI 着色モデル」から別に追加します。\n\
             消しゴムや補正の被写体マスクなど編集ツールの AI、動画アップスケールは\n\
             この設定の影響を受けません。",
            )
            .weak(),
        );
        if ui
            .link("処理時間の目安を開く")
            .on_hover_text("ブラウザでマニュアルの AI 処理時間表を開きます。")
            .clicked()
        {
            let url = crate::ui_helpers::manual_url("settings.html", Some("ai-processing-time"));
            crate::ui_helpers::open_url(&url);
        }
    });

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(8.0);
    anchored(ui, state, "general/viewer-mode", |ui, state| {
        ui.label(egui::RichText::new("ビューワモード").strong());
        ui.add_space(4.0);

        ui.radio_value(
            &mut state.settings.detached_viewer_open_images_in_window,
            false,
            "フル機能ウィンドウ（編集機能あり）",
        );
        ui.indent("viewer_mode_full_feature", |ui| {
        ui.label(
            egui::RichText::new(
                format!("フル機能を使えますが、画像/動画はメインウィンドウまたは 1 つの別ウィンドウ表示{window_key}します。フルスクリーンへの切り替え{fullscreen_key}も可能です。", window_key = shortcut_keymap.ui_hint_prefix(KeyAction::ToggleDetachedViewerMode, "（", " で切り替え）"), fullscreen_key = shortcut_keymap.ui_hint_prefix(KeyAction::FsToggleWindowMode, "（", "）")),
            )
            .weak(),
        );
        ui.add_space(4.0);
        let full_mode = !state.settings.detached_viewer_open_images_in_window;
        anchored(ui, state, "general/book-display", |ui, state| {
        ui.label(egui::RichText::new("本の表示モード").strong());
        ui.add_enabled_ui(full_mode, |ui| {
            ui.radio_value(
                &mut state.settings.auto_fullscreen_zip_pdf,
                false,
                "開いたとき、ページ一覧を表示",
            );
            ui.radio_value(
                &mut state.settings.auto_fullscreen_zip_pdf,
                true,
                "開いたとき、ページを表示（1 ページ目・続きはライブラリ・履歴と復元から設定可能）",
            );
        });
        });
        draw_image_folder_book_setting(ui, state, false);
        ui.add_space(4.0);
        anchored(ui, state, "general/media-window", |ui, state| {
        ui.add_enabled_ui(full_mode, |ui| {
            ui.checkbox(
                &mut state.settings.fullfeature_media_window,
                "動画・音声は別ウィンドウで再生",
            );
            ui.label(
                egui::RichText::new(
                    format!("動画/音声を独立したメディアウィンドウで再生し、再生を続けたままメインウィンドウで画像を閲覧できます。{window_hint}", window_hint = shortcut_keymap.ui_hint_prefix(KeyAction::ToggleDetachedViewerMode, "", " でメインウィンドウ表示との切り替えができます。")),
                )
                .weak(),
            );
        });
        });
    });

        ui.add_space(8.0);
        ui.radio_value(
            &mut state.settings.detached_viewer_open_images_in_window,
            true,
            "複数ウィンドウ（編集機能なし）",
        );
        ui.indent("viewer_mode_multi_window", |ui| {
            ui.label(egui::RichText::new(shortcut_keymap.multi_window_viewer_description()).weak());
            ui.add_space(4.0);
            draw_image_folder_book_setting(ui, state, true);
        });

        ui.label(
        egui::RichText::new(
            "ページを表示する場合、開く位置は「履歴と復元」設定に従います。複数ウィンドウでは、ZIP/PDF/対応アーカイブは常にページを直接表示します。",
        )
        .weak(),
    );
        ui.label(
        egui::RichText::new(
            "この設定を切り替えると、混在状態を避けるため開いている別ウィンドウは自動で閉じます。",
        )
        .weak(),
    );
        ui.label(
        egui::RichText::new(
            "※ 複数ウィンドウで開いた別ウィンドウでは、消しゴム・補正レイヤーなどの画像編集機能は利用できません。全体の色調補正やポストフィルタなどの表示調整は利用できます。",
        )
        .weak(),
    );
    });
}

#[cfg(test)]
mod general_anchor_tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn image_folder_book_search_scrolls_and_highlights_only_the_current_mode_row() {
        fn collect_highlights(
            shape: &egui::Shape,
            stroke: egui::Stroke,
            rects: &mut Vec<egui::Rect>,
        ) {
            match shape {
                egui::Shape::Rect(rect) if rect.stroke == stroke => rects.push(rect.rect),
                egui::Shape::Vec(children) => {
                    for child in children {
                        collect_highlights(child, stroke, rects);
                    }
                }
                _ => {}
            }
        }

        let anchor = "general/image-folder-book";
        let label = "画像のみのフォルダは、PDF/ZIP のように本として扱う";
        let highlight_stroke = egui::Stroke::new(3.0, egui::Color32::from_rgb(1, 2, 3));
        for multi_window in [false, true] {
            let settings = Settings {
                detached_viewer_open_images_in_window: multi_window,
                auto_fullscreen_zip_pdf: true,
                ..Settings::default()
            };
            let draft = PreferencesState::for_commit(
                &settings,
                #[cfg(windows)]
                &[],
            );
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(720.0, 300.0))
                .build_ui_state(
                    move |root_ui, state| {
                        root_ui.style_mut().scroll_animation = egui::style::ScrollAnimation::none();
                        root_ui.visuals_mut().selection.stroke = highlight_stroke;
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let output = egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    page_general(ui, &mut state.0);
                                    // Allow either row to land at the viewport center.
                                    ui.add_space(400.0);
                                });
                            state.1 = output.inner_rect;
                            state.2 = output.state.clamped_offset().y;
                        });
                    },
                    (draft, egui::Rect::NOTHING, 0.0_f32),
                );
            harness.run_steps(3);
            assert_eq!(harness.state().2, 0.0);
            harness.state_mut().0.pending_anchor = Some(anchor);
            harness.run_steps(3);
            assert_eq!(harness.state().0.pending_anchor, None);
            assert_eq!(
                harness.state().0.highlight.map(|value| value.0),
                Some(anchor)
            );
            assert!(harness.state().2 > 0.0);

            let mut rows = harness.query_all_by_label(label).collect::<Vec<_>>();
            rows.sort_by(|left, right| left.rect().top().total_cmp(&right.rect().top()));
            assert_eq!(rows.len(), 2);
            let active = &rows[usize::from(multi_window)];
            let inactive = &rows[usize::from(!multi_window)];
            assert!(!active.accesskit_node().is_disabled());
            assert!(inactive.accesskit_node().is_disabled());
            assert!(harness.state().1.contains_rect(active.rect()));
            assert!((active.rect().center().y - harness.state().1.center().y).abs() < 8.0);

            let mut highlights = Vec::new();
            for clipped in &harness.output().shapes {
                collect_highlights(&clipped.shape, highlight_stroke, &mut highlights);
            }
            assert_eq!(highlights.len(), 1, "multi_window={multi_window}");
            assert!(highlights[0].contains_rect(active.rect()));
            assert!(!highlights[0].intersects(inactive.rect()));
        }
    }
}

pub(super) fn page_font(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let ctx = ui.ctx().clone();
    state.ensure_ui_font_tasks_started(&ctx);
    state.poll_ui_font_tasks(&ctx);

    anchored(ui, state, "font/ui-font", |ui, state| {
        ui.label(egui::RichText::new("UI フォント").strong());
        ui.label(
        egui::RichText::new(
            "選択した日本語フォントを画面全体で使用します。Italic / Oblique や日本語を含まないフォントは候補に表示しません。記号・絵文字は既定フォントで補います。",
        )
        .weak(),
    );
        ui.label(
        egui::RichText::new(
            "フォントの大きさは、設定メニューの「スケーリング」で UI 全体と一緒に調整できます。",
        )
        .weak(),
    );
        ui.add_space(4.0);

        let mut selected = state.settings.ui_font.selection.clone();
        let selected_label = selected.display_name().to_string();
        let filter = state.ui_font_filter.trim().to_lowercase();
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("フォント:");
            egui::ComboBox::from_id_salt("ui_font_face")
                .selected_text(selected_label)
                .width(270.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut selected,
                        UiFontSelection::Default,
                        "既定 (Yu Gothic)",
                    );
                    ui.separator();
                    if state.ui_font_catalog_rx.is_some() {
                        ui.label(egui::RichText::new("システムフォントを読み込み中…").weak());
                    }
                    egui::ScrollArea::vertical()
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Always,
                            ..Default::default()
                        })
                        .id_salt("ui_font_face_list")
                        .max_height(260.0)
                        .show(ui, |ui| {
                            for face in &state.ui_font_catalog {
                                if !filter.is_empty() && !face.search_text().contains(&filter) {
                                    continue;
                                }
                                let suffix = if face.imported { "  [追加]" } else { "" };
                                ui.selectable_value(
                                    &mut selected,
                                    face.selection.clone(),
                                    format!("{}{suffix}", face.label),
                                );
                            }
                        });
                })
                .response
                .labelled_by(label.id);
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("絞り込み:");
            crate::ime_focus::add_singleline(ui, &mut state.ui_font_filter, None, |edit| {
                edit.desired_width(210.0).hint_text("フォント名")
            });
            let import_busy = state.ui_font_import_rx.is_some();
            if ui
                .add_enabled(!import_busy, egui::Button::new("フォントファイルを追加…"))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("TrueType / OpenType", &["ttf", "otf", "ttc", "otc"])
                    .pick_file()
            {
                state.start_ui_font_import(path, &ctx);
            }
        });

        if selected != state.settings.ui_font.selection {
            state.settings.ui_font.selection = selected;
            state.settings.ui_font.vertical_adjust = 0.0;
            state.mark_ui_font_changed(&ctx);
        }
    });

    ui.add_space(4.0);
    anchored(ui, state, "font/vertical-adjust", |ui, state| {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("縦位置の微調整:");
            let response = ui
                .add(
                    crate::ui_helpers::PanelSlider::new(
                        &mut state.settings.ui_font.vertical_adjust,
                        UI_FONT_VERTICAL_ADJUST_MIN..=UI_FONT_VERTICAL_ADJUST_MAX,
                    )
                    .accessibility_label("縦位置の微調整:")
                    .reset_to(0.0)
                    .suffix(" pt")
                    .step_by(0.25),
                )
                .labelled_by(label.id);
            if response.changed() {
                state.mark_ui_font_changed(&ctx);
            }
            if ui
                .add_enabled(
                    state.settings.ui_font.vertical_adjust != 0.0,
                    egui::Button::new("0 に戻す"),
                )
                .clicked()
            {
                state.settings.ui_font.vertical_adjust = 0.0;
                state.mark_ui_font_changed(&ctx);
            }
        });
        ui.label(
            egui::RichText::new(
                "文字の実メトリクスから自動補正した位置に加える値です。正の値で下へ移動します。",
            )
            .weak(),
        );
    });

    ui.add_space(6.0);
    ui.label(egui::RichText::new("プレビュー").strong());
    egui::Frame::new()
        .fill(egui::Color32::from_gray(36))
        .inner_margin(egui::Margin::same(6))
        .corner_radius(4.0)
        .show(ui, |ui| {
            // The preview frame adds 6 px on each side. Its preferred inner
            // width must still fit the page when the preferences window is narrow.
            ui.set_min_width(420.0_f32.min(ui.available_width()));
            if let Some(texture) = &state.ui_font_preview_texture {
                let available = ui.available_width().min(texture.resolution_vec2().x);
                let size = egui::vec2(
                    available,
                    texture.resolution_vec2().y * available / texture.resolution_vec2().x,
                );
                ui.image((texture.id(), size));
            } else if state.ui_font_preview_error.is_none() {
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("プレビューを作成中…");
                });
                ui.add_space(20.0);
            }
        });
    if let Some(error) = &state.ui_font_preview_error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    if let Some(message) = &state.ui_font_message {
        ui.label(egui::RichText::new(message).weak());
    }
}

pub(super) fn page_startup(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "startup/mode", |ui, state| {
        ui.label(egui::RichText::new("起動時に開く場所").strong());
        ui.add_space(4.0);

        ui.radio_value(
            &mut state.settings.startup_folder_mode,
            StartupFolderMode::Previous,
            StartupFolderMode::Previous.label(),
        );
        ui.radio_value(
            &mut state.settings.startup_folder_mode,
            StartupFolderMode::Desktop,
            StartupFolderMode::Desktop.label(),
        );
        ui.radio_value(
            &mut state.settings.startup_folder_mode,
            StartupFolderMode::Drives,
            StartupFolderMode::Drives.label(),
        );
        ui.radio_value(
            &mut state.settings.startup_folder_mode,
            StartupFolderMode::ReadingHistory,
            StartupFolderMode::ReadingHistory.label(),
        );
        ui.radio_value(
            &mut state.settings.startup_folder_mode,
            StartupFolderMode::Specific,
            StartupFolderMode::Specific.label(),
        );
    });

    ui.add_space(6.0);
    anchored(ui, state, "startup/restore-cursor", |ui, state| {
        ui.indent("startup_restore_cursor", |ui| {
            ui.checkbox(
                &mut state.settings.restore_last_cursor,
                "前回のカーソル位置を復元する",
            );
            ui.label(
                egui::RichText::new(
                    "前回終了したときにいた場所をそのまま開いた場合だけ、選んでいた項目にカーソルを戻します。項目が無くなっていたときは先頭を選びます。",
                )
                .weak(),
            );
        });
    });

    ui.add_space(8.0);
    anchored(ui, state, "startup/specific-folder", |ui, state| {
        ui.add_enabled_ui(
            state.settings.startup_folder_mode == StartupFolderMode::Specific,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("指定フォルダ:");
                    let edit_width = (ui.available_width() - 120.0).clamp(180.0, 420.0);
                    let mut output = crate::ime_focus::show_singleline(
                        ui,
                        &mut state.startup_folder_path_input,
                        None,
                        |edit| edit.desired_width(edit_width).hint_text("例: D:\\Images"),
                    );
                    let menu_changed = crate::ui_helpers::singleline_text_edit_context_menu(
                        ui,
                        &mut output,
                        &mut state.startup_folder_path_input,
                    );
                    let response = output.response;
                    if response.changed() || menu_changed {
                        let trimmed = state.startup_folder_path_input.trim();
                        state.settings.startup_folder_path = if trimmed.is_empty() {
                            None
                        } else {
                            Some(std::path::PathBuf::from(trimmed))
                        };
                    }
                    if ui.button("フォルダを開く").clicked()
                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                    {
                        state.startup_folder_path_input = dir.display().to_string();
                        state.settings.startup_folder_path = Some(dir);
                        state.settings.startup_folder_mode = StartupFolderMode::Specific;
                    }
                });
            },
        );
        ui.label(
        egui::RichText::new(
            "指定フォルダが開けない場合はデスクトップに、デスクトップも取得できない場合は前回フォルダにフォールバックします。",
        )
        .weak(),
    );
    });

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(10.0);

    anchored(ui, state, "startup/window-state", |ui, state| {
        ui.label(egui::RichText::new("起動時のウィンドウ状態").strong());
        ui.add_space(4.0);

        ui.radio_value(
            &mut state.settings.startup_window_state,
            StartupWindowState::RememberLast,
            StartupWindowState::RememberLast.label(),
        );
        ui.radio_value(
            &mut state.settings.startup_window_state,
            StartupWindowState::Normal,
            StartupWindowState::Normal.label(),
        );
        ui.radio_value(
            &mut state.settings.startup_window_state,
            StartupWindowState::Maximized,
            StartupWindowState::Maximized.label(),
        );

        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "ウィンドウの位置とサイズは、どの選択でも前回終了時のものを復元します。\n最大化を解いたときは、その位置とサイズに戻ります。",
            )
            .weak(),
        );
    });
}

fn external_tool_batch_behavior_note(
    tool: &crate::external_tool::ExternalTool,
) -> Option<&'static str> {
    (matches!(
        &tool.launch,
        crate::external_tool::ExternalToolLaunch::OsDefault
    ) && tool.selection == crate::external_tool::SelectionPolicy::Batch)
        .then_some("OS の関連付けでは「まとめて渡す」を選んでも、対象ごとに 1 件ずつ起動します。")
}

pub(super) fn page_external_tools(ui: &mut egui::Ui, state: &mut PreferencesState) {
    state.ensure_external_tool_editor_loaded();

    anchored(ui, state, "external-tools/list", |ui, state| {
        ui.label(egui::RichText::new("登録した外部ツール").strong());
        ui.label(
            egui::RichText::new(
                "登録と設定はこの画面だけで完結します。下の「現在の実ファイルで起動して確認」
だけは、環境設定を開いた時点で選んでいた実ファイル 1 件を使います。",
            )
            .weak(),
        );
        ui.label(
            egui::RichText::new(
                "一覧の上から 10 件が固定キースロット 1〜10 です。「上へ」「下へ」で並べ替えると、対応するスロットも変わります。11 件目以降は固定キーの対象外です。",
            )
            .weak(),
        );
        ui.add_space(6.0);

        // 一覧はフルパスと引数を出さない。出すと横幅がダイアログを突き抜け、
        // 広げないと右端が読めなくなる (2026-08-31 利用者報告)。どちらも下の
        // 「選択したツールの設定」に出ているので、ここは選ぶための最小限にする。
        egui::Grid::new("external_tools_table")
            .num_columns(3)
            .striped(true)
            .min_col_width(120.0)
            .show(ui, |ui| {
                ui.strong("固定キースロット");
                ui.strong("名前");
                ui.strong("起動方法");
                ui.end_row();
                for (index, tool) in state
                    .settings
                    .external_tools
                    .clone()
                    .into_iter()
                    .enumerate()
                {
                    let selected = state.external_tool_selected == Some(tool.id);
                    ui.label(external_tool_key_slot_label(index));
                    if ui.selectable_label(selected, tool.display_name()).clicked() {
                        state.select_external_tool(Some(tool.id));
                    }
                    ui.add(egui::Label::new(tool.launch_summary()).truncate());
                    ui.end_row();
                }
            });

        ui.add_space(6.0);
        // 関連付けの列挙は拡張子ごとなので、その拡張子をここで選ぶ。以前は
        // メインウィンドウで選択中のファイルから採っていたが、環境設定で出来ることが
        // 裏の一覧の選択で変わるのは他のどのページとも違い、分かりづらい
        // (2026-08-31 利用者報告)。環境設定の中だけで完結させる。
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("拡張子");
            egui::ComboBox::from_id_salt("external_tool_association_ext")
                .selected_text(format!(".{}", state.external_tool_association_ext))
                .show_ui(ui, |ui| {
                    for (group, extensions) in association_extension_groups() {
                        ui.label(egui::RichText::new(group).weak());
                        for extension in extensions {
                            ui.selectable_value(
                                &mut state.external_tool_association_ext,
                                (*extension).to_string(),
                                format!(".{extension}"),
                            );
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            if ui.button("この拡張子の関連付けアプリから追加").clicked() {
                state.external_tool_add_source = Some(ExternalToolAddSource::Associated);
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("プログラム / スクリプトを選んで追加").clicked() {
                state.external_tool_add_source = Some(ExternalToolAddSource::Executable);
            }
            let selected_index = state.external_tool_selected.and_then(|id| {
                state
                    .settings
                    .external_tools
                    .iter()
                    .position(|tool| tool.id == id)
            });
            if ui
                .add_enabled(selected_index.is_some(), egui::Button::new("複製"))
                .clicked()
                && let Some(index) = selected_index
            {
                let duplicate = state.settings.external_tools[index].clone();
                state.add_external_tool(duplicate);
            }
            if ui
                .add_enabled(
                    selected_index.is_some_and(|index| index > 0),
                    egui::Button::new("上へ"),
                )
                .clicked()
                && let Some(index) = selected_index
            {
                state.settings.external_tools.swap(index, index - 1);
            }
            if ui
                .add_enabled(
                    selected_index
                        .is_some_and(|index| index + 1 < state.settings.external_tools.len()),
                    egui::Button::new("下へ"),
                )
                .clicked()
                && let Some(index) = selected_index
            {
                state.settings.external_tools.swap(index, index + 1);
            }
            if ui
                .add_enabled(selected_index.is_some(), egui::Button::new("削除"))
                .clicked()
                && let Some(index) = selected_index
            {
                state.settings.external_tools.remove(index);
                let next = index.min(state.settings.external_tools.len().saturating_sub(1));
                let selected = state.settings.external_tools.get(next).map(|tool| tool.id);
                state.select_external_tool(selected);
            }
        });
    });

    drive_external_tool_add(ui.ctx(), state);
    // 列挙の結果と失敗理由は、それを起こしたボタンの隣に出す。以前は選択中ツールの
    // 詳細のいちばん下 (= ダイアログを広げないと見えない位置) に薄い文字で出ていた
    // ため、押しても何も起きないように見えた (2026-08-31 利用者報告)。
    if let Some(message) = &state.external_tool_message {
        ui.label(egui::RichText::new(message).color(ui.visuals().warn_fg_color));
    }
    draw_external_tool_handler_choices(ui, state);

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);

    let Some(id) = state.external_tool_selected else {
        ui.label("外部ツールを追加すると、ここで設定を編集できます。");
        return;
    };
    let Some(index) = state
        .settings
        .external_tools
        .iter()
        .position(|tool| tool.id == id)
    else {
        return;
    };
    let mut tool = state.settings.external_tools[index].clone();

    ui.label(egui::RichText::new("選択したツールの設定").strong());
    ui.add_space(4.0);
    egui::Grid::new("external_tool_editor")
        .num_columns(2)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            let field_label = ui.label("名前");
            crate::ime_focus::add_singleline(ui, &mut tool.name, None, |edit| {
                edit.desired_width(360.0)
            }).labelled_by(field_label.id);
            ui.end_row();

            let field_label = ui.label("プログラム / スクリプト");
            if tool.launch.uses_process_options() {
                let mut output = crate::ime_focus::show_singleline(
                    ui,
                    &mut state.external_tool_executable_input,
                    None,
                    |edit| edit.desired_width(360.0),
                );
                output.response.response = output.response.response.labelled_by(field_label.id);
                let menu_changed = crate::ui_helpers::singleline_text_edit_context_menu(
                    ui,
                    &mut output,
                    &mut state.external_tool_executable_input,
                );
                if output.response.changed() || menu_changed {
                    tool.launch = crate::external_tool::ExternalToolLaunch::Executable(
                        PathBuf::from(&state.external_tool_executable_input),
                    );
                    state.external_tool_executable_status = ExternalToolPathStatus::Checking;
                }
            } else {
                ui.add_enabled(false, egui::Label::new(tool.launch_description()));
            }
            ui.end_row();

            let field_label = ui.label("引数");
            ui.add_enabled_ui(tool.launch.uses_process_options(), |ui| {
                crate::ime_focus::add_singleline(ui, &mut tool.arguments, None, |edit| {
                    edit.desired_width(360.0)
                }).labelled_by(field_label.id);
            });
            ui.end_row();

            let field_label = ui.label("作業フォルダー");
            ui.add_enabled_ui(tool.launch.uses_process_options(), |ui| {
                let mut output = crate::ime_focus::show_singleline(
                    ui,
                    &mut state.external_tool_working_directory_input,
                    None,
                    |edit| edit.desired_width(360.0),
                );
                output.response.response = output.response.response.labelled_by(field_label.id);
                let menu_changed = crate::ui_helpers::singleline_text_edit_context_menu(
                    ui,
                    &mut output,
                    &mut state.external_tool_working_directory_input,
                );
                if output.response.changed() || menu_changed {
                    let input = state.external_tool_working_directory_input.trim();
                    tool.working_directory = if input.is_empty() {
                        None
                    } else {
                        Some(PathBuf::from(input))
                    };
                    state.external_tool_working_directory_status = ExternalToolPathStatus::Checking;
                }
            });
            ui.end_row();

            ui.label("");
            ui.add_enabled_ui(tool.launch.uses_process_options(), |ui| {
                ui.checkbox(&mut tool.show_console, "コンソール窓を表示する");
            });
            ui.end_row();

            ui.label("");
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "スクリプトの出力を読みたいときに使います。GUI を自分で開くツールには関係しません。",
                    )
                    .weak(),
                )
                .wrap(),
            );
            ui.end_row();

            let field_label = ui.label("渡すもの");
            let payload_options = [
                (
                    crate::external_tool::PayloadPolicy::TempEdited,
                    "一時ファイル (編集を反映)",
                ),
                (
                    crate::external_tool::PayloadPolicy::TempOriginal,
                    "一時ファイル (編集前)",
                ),
                (
                    crate::external_tool::PayloadPolicy::OriginalFile,
                    "元のファイル",
                ),
            ];
            enum_combo(ui, "external_tool_payload", &mut tool.payload, &payload_options).labelled_by(field_label.id);
            ui.end_row();

            let passes_real_file =
                tool.payload == crate::external_tool::PayloadPolicy::OriginalFile;
            // 合成した見開きに対応する「元のデータ」は存在しない。元バイト列を渡す
            // 2 つでは合成を選べない。既に選ばれていたら**書き戻して**落とす —
            // 残すと UI に無い値が保存されたままになり、実行時だけ合成が起きる
            // (Codex Sol 指摘 #4)。
            let passes_original_bytes = tool.payload.passes_original_bytes();
            tool.spread = tool.effective_spread();
            ui.label("");
            ui.add(
                egui::Label::new(
                    egui::RichText::new(match tool.payload {
                        crate::external_tool::PayloadPolicy::TempEdited => concat!(
                            "補正・回転・注釈・消しゴムなど、このページに加えた編集を反映した ",
                            "PNG を一時ファイルへ書き出します。元のファイルは変わりません。",
                            "AI 処理・カラー化・LUT・ポストフィルタ・スマートシャープを",
                            "どこまで焼き込むかは「書き出しの焼き込み」で選べます (既定は編集まで)。",
                        ),
                        crate::external_tool::PayloadPolicy::TempOriginal => concat!(
                            "編集を反映せず、元のデータをそのまま一時ファイルへ書き出します。",
                            "JPEG は JPEG のまま、EXIF や生成メタデータも残ります。",
                            "元のファイルは変わりません。",
                        ),
                        crate::external_tool::PayloadPolicy::OriginalFile => concat!(
                            "ディスク上のファイルそのものを渡します。",
                            "ツールで上書き保存すると元のファイルが変わり、mIV が読み直します。",
                            "圧縮ファイル内のページと PDF のページには元のファイルが無いため、",
                            "起動できません。",
                        ),
                    })
                    .weak(),
                )
                .wrap(),
            );
            ui.end_row();

            let field_label = ui.label("動画");
            ui.add_enabled_ui(!passes_real_file, |ui| {
                enum_combo(
                    ui,
                    "external_tool_video",
                    &mut tool.video,
                    &[
                        (crate::external_tool::VideoPolicy::File, "動画ファイル"),
                        (
                            crate::external_tool::VideoPolicy::CurrentFrame,
                            "表示中のフレーム",
                        ),
                    ],
                ).labelled_by(field_label.id);
            })
            .response
            .on_disabled_hover_text(
                "「元のファイル」を渡すツールでは、動画も動画ファイルそのものを渡します",
            );
            ui.end_row();

            if !passes_real_file
                && tool.video == crate::external_tool::VideoPolicy::File
            {
                ui.label("");
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "動画は一時ファイルへコピーせず、動画ファイルそのものを渡します (数 GB になるため)。",
                        )
                        .weak(),
                    )
                    .wrap(),
                );
                ui.end_row();
            }

            let field_label = ui.label("見開き");
            enum_combo(
                ui,
                "external_tool_spread",
                &mut tool.spread,
                if passes_original_bytes {
                    // 合成した見開きに対応する元のデータは存在しない。
                    &[
                        (crate::external_tool::SpreadPolicy::BothPages, "両ページ"),
                        (
                            crate::external_tool::SpreadPolicy::MainPageOnly,
                            "主ページのみ",
                        ),
                    ][..]
                } else {
                    &[
                        (crate::external_tool::SpreadPolicy::Merged, "合成"),
                        (crate::external_tool::SpreadPolicy::BothPages, "両ページ"),
                        (
                            crate::external_tool::SpreadPolicy::MainPageOnly,
                            "主ページのみ",
                        ),
                    ][..]
                },
            ).labelled_by(field_label.id);
            ui.end_row();

            if tool.spread == crate::external_tool::SpreadPolicy::Merged {
                ui.label("");
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(concat!(
                            "合成は、画面に見えている見開きをそのまま 1 枚の PNG にします。",
                            "「書き出しの焼き込み」の段はこの 1 枚には適用されません。",
                        ))
                        .weak(),
                    )
                    .wrap(),
                );
                ui.end_row();
            }

            let field_label = ui.label("複数選択");
            enum_combo(
                ui,
                "external_tool_selection",
                &mut tool.selection,
                &[
                    (crate::external_tool::SelectionPolicy::Single, "1 件"),
                    (crate::external_tool::SelectionPolicy::Each, "1 件ずつ起動"),
                    (crate::external_tool::SelectionPolicy::Batch, "まとめて渡す"),
                ],
            ).labelled_by(field_label.id);
            ui.end_row();

            match tool.selection {
                crate::external_tool::SelectionPolicy::Single => {
                    ui.label("");
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(
                                "1 件だけ渡します。2 件以上選ばれているときは起動しません。",
                            )
                            .weak(),
                        )
                        .wrap(),
                    );
                    ui.end_row();
                }
                crate::external_tool::SelectionPolicy::Each
                | crate::external_tool::SelectionPolicy::Batch => {
                    ui.label("確認なしで起動する上限");
                    ui.add(
                        egui::DragValue::new(&mut tool.confirmation_threshold)
                            .speed(1.0)
                            .suffix(" 件"),
                    )
                    .on_hover_text("対象件数がこの値を超えると、起動前に確認します");
                    ui.end_row();

                    ui.label("起動する対象件数の上限");
                    ui.add(
                        egui::DragValue::new(&mut tool.max_targets)
                            .speed(1.0)
                            .suffix(" 件"),
                    )
                    .on_hover_text("対象件数がこの値を超えると、起動しません");
                    ui.end_row();
                }
            }

            if tool.selection == crate::external_tool::SelectionPolicy::Single
                && tool.spread == crate::external_tool::SpreadPolicy::BothPages
            {
                ui.label("");
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "見開き表示中は 2 件になるため、この組み合わせでは起動しません。",
                        )
                        .color(ui.visuals().warn_fg_color),
                    )
                    .wrap(),
                );
                ui.end_row();
            }

            if let Some(note) = external_tool_batch_behavior_note(&tool) {
                ui.label("");
                ui.add(
                    egui::Label::new(egui::RichText::new(note).color(ui.visuals().warn_fg_color))
                        .wrap(),
                );
                ui.end_row();
            }

            let field_label = ui.label("PDF レンダリング長辺");
            enum_combo(
                ui,
                "external_tool_pdf_edge",
                &mut tool.pdf_render_long_edge,
                &[(2048, "2048"), (4096, "4096"), (8192, "8192")],
            ).labelled_by(field_label.id);
            ui.end_row();
        });

    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut tool.keep_temp, "一時ファイルを残す");
    });

    // payload と両立しない下位設定を、保存前にここで揃える。設定画面に「効かない選択」を
    // 残さない (`normalize_for_payload` の doc comment を参照)。
    tool.normalize_for_payload();

    let launch_changed = tool.launch != state.settings.external_tools[index].launch;
    let working_directory_changed =
        tool.working_directory != state.settings.external_tools[index].working_directory;
    state.settings.external_tools[index] = tool.clone();
    if launch_changed || working_directory_changed {
        state.schedule_external_tool_path_check(std::time::Duration::from_millis(300));
    }

    draw_external_tool_path_status(
        ui,
        "プログラム / スクリプト",
        &state.external_tool_executable_status,
    );
    draw_external_tool_path_status(
        ui,
        "作業フォルダー",
        &state.external_tool_working_directory_status,
    );

    if tool.launch.uses_process_options() {
        ui.add_space(6.0);
        crate::external_tool::draw_external_tool_placeholder_help(ui);
    }
    ui.add_space(6.0);
    // 引数プレビューは毎フレーム組み立てる。起動計画のログはここでは出さない
    // (環境設定を開いているだけで plan 行が毎フレーム流れ、実際の起動が埋もれる)。
    match crate::external_tool::build_launch_request_for_preview(&tool, &state.external_tool_target)
    {
        Ok(request) => {
            ui.label(egui::RichText::new("現在の対象での引数プレビュー").strong());
            match &request.launch {
                crate::external_tool::ExternalToolLaunch::Association { .. } => {
                    ui.label(format!("{}でファイルを開きます", tool.launch_description()));
                }
                crate::external_tool::ExternalToolLaunch::OsDefault => {
                    ui.label("OS の関連付けでファイルを開きます");
                }
                crate::external_tool::ExternalToolLaunch::Executable(_) => {
                    if request.arguments.is_empty() {
                        ui.label("(引数なし)");
                    } else {
                        for (position, argument) in request.arguments.iter().enumerate() {
                            ui.monospace(format!(
                                "{}: {}",
                                position + 1,
                                argument.to_string_lossy()
                            ));
                        }
                    }
                }
            }
            if ui.button("現在の実ファイルで起動して確認").clicked() {
                state.external_tool_launch_requested =
                    Some((tool.clone(), state.external_tool_target.clone()));
            }
        }
        Err(error) => {
            ui.label(egui::RichText::new(error).weak());
            ui.add_enabled(false, egui::Button::new("現在の実ファイルで起動して確認"));
        }
    }
}

fn enum_combo<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &'static str,
    value: &mut T,
    options: &[(T, &'static str)],
) -> egui::Response {
    let selected = options
        .iter()
        .find_map(|(candidate, label)| (*candidate == *value).then_some(*label))
        .unwrap_or("不明");
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (candidate, label) in options {
                ui.selectable_value(value, *candidate, *label);
            }
        })
        .response
}

fn external_tool_key_slot_label(index: usize) -> String {
    if index < 10 {
        (index + 1).to_string()
    } else {
        "なし（対象外）".to_owned()
    }
}

/// 「追加」を押した直後の処理。**用途 (表示用 / 編集用) は聞かない。**
///
/// 以前は追加の前に 2 択のモーダルを挟み、`payload` と `spread` の既定を出し分けていた。
/// その 2 択は `for_editing` フラグと組で意味を持っていたもので、フラグを
/// `PayloadPolicy::OriginalFile` へ畳んだ時点で「渡すもの」の 1 項目に過ぎなくなった。
/// アプリを選ぶ前に用途を決めさせる理由はもう無いので、表示用の既定で追加して、
/// 必要なら編集欄の「渡すもの」で変えてもらう (説明文もそこに出る)。
fn drive_external_tool_add(ctx: &egui::Context, state: &mut PreferencesState) {
    let Some(source) = state.external_tool_add_source.take() else {
        return;
    };
    match source {
        ExternalToolAddSource::Executable => {
            if let Some(handler) = crate::open_with::pick_exe_dialog() {
                let mut tool = crate::external_tool::ExternalTool::defaults_for_viewing();
                tool.name = handler.display_name;
                tool.launch =
                    crate::external_tool::ExternalToolLaunch::Executable(handler.executable);
                state.add_external_tool(tool);
            }
        }
        ExternalToolAddSource::Associated => {
            state.start_external_tool_handler_enumeration(ctx);
        }
    }
}

/// 関連付けアプリを調べる対象として選べる拡張子。**一覧は増やさず、mIV が実際に
/// 開ける拡張子の正本 (`folder_tree` の定数) をそのまま並べ替えて出す。**
pub(super) fn association_extension_groups() -> [(&'static str, &'static [&'static str]); 4] {
    [
        ("画像", crate::folder_tree::SUPPORTED_EXTENSIONS),
        ("動画", crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS),
        ("音声", crate::folder_tree::SUPPORTED_AUDIO_EXTENSIONS),
        ("書庫 / PDF / EPUB", &["zip", "cbz", "pdf", "epub"]),
    ]
}

/// 環境設定を開いた時点の選択から初期値を採るときに使う。一覧に無い拡張子
/// (Susie プラグイン任せの形式など) は候補に出せないので既定へ落とす。
pub(super) fn association_extension_is_known(extension: &str) -> bool {
    association_extension_groups()
        .iter()
        .any(|(_, extensions)| extensions.contains(&extension))
}

fn draw_external_tool_handler_choices(ui: &mut egui::Ui, state: &mut PreferencesState) {
    if state.external_tool_handlers_pending.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("関連付けアプリを調べています…");
        });
        return;
    }
    if state.external_tool_candidates.is_empty() {
        return;
    }
    ui.group(|ui| {
        ui.label(egui::RichText::new("追加する関連付けアプリ").strong());
        if ui.button("OS の既定の関連付け").clicked() {
            let tool = crate::external_tool::ExternalTool::defaults_for_viewing();
            state.add_external_tool(tool);
            state.external_tool_candidates.clear();
        }
        // Windows の「プログラムから開く」と同じく、おすすめとその他を見出しで分ける。
        // 一覧そのものは絞らない (2026-09-01 利用者指摘)。
        let candidates = state.external_tool_candidates.clone();
        let mut previous_recommended: Option<bool> = None;
        for candidate in candidates {
            if previous_recommended != Some(candidate.is_recommended) {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(if candidate.is_recommended {
                        "おすすめのアプリ"
                    } else {
                        "その他のアプリ"
                    })
                    .weak(),
                );
            }
            previous_recommended = Some(candidate.is_recommended);
            if ui.button(&candidate.display_name).clicked() {
                let mut tool = crate::external_tool::ExternalTool::defaults_for_viewing();
                tool.name = candidate.display_name;
                tool.launch = candidate.launch;
                state.add_external_tool(tool);
                state.external_tool_candidates.clear();
                break;
            }
        }
    });
}

fn draw_external_tool_path_status(ui: &mut egui::Ui, label: &str, status: &ExternalToolPathStatus) {
    let text = match status {
        ExternalToolPathStatus::Unchecked => return,
        ExternalToolPathStatus::Checking => format!("{label}: 確認中…"),
        ExternalToolPathStatus::Valid => format!("{label}: 確認済み"),
        ExternalToolPathStatus::Invalid => format!("{label}: 見つからないか、種類が一致しません"),
        ExternalToolPathStatus::Error(error) => format!("{label}: 確認できませんでした ({error})"),
    };
    ui.label(egui::RichText::new(text).weak());
}

pub(super) fn page_explorer_integration(ui: &mut egui::Ui, state: &mut PreferencesState) {
    refresh_send_to_status_if_needed(state);

    anchored(ui, state, "explorer/context-menu-inline", |ui, state| {
        // 見出しで「mIV の」と言い切る。同じページの下にある SendTo は
        // **エクスプローラー側**の右クリックの話なので、区別が要る (2026-08-30 利用者指摘)。
        ui.label(egui::RichText::new("mIV の右クリックメニュー").strong());
        ui.add_space(4.0);
        // チェックボックスをやめてラジオにする。ON/OFF のどちらが何なのかが読めず、
        // しかも一番使われる既定 (= サブメニュー) 側が文言に出てこなかった。
        let mut inline = state.settings.show_windows_context_menu_inline;
        ui.radio_value(&mut inline, false, "Windows のメニューをサブメニューにする");
        ui.radio_value(
            &mut inline,
            true,
            "Windows のメニューを mIV のメニューと一緒に表示する",
        );
        state.settings.show_windows_context_menu_inline = inline;
        ui.add_space(4.0);
        // 説明はホバーではなく常時見せる。意味が読めなかった原因がホバー任せだったため。
        // 設定検索から直接この項目へ飛ぶと見出しが視界に入らないことがあるので、
        // 1 行目でどちらの右クリックの話かを明示する。
        ui.label(
            egui::RichText::new(
                "mIV でファイルやフォルダを右クリックしたときに出る Windows の項目の並べ方です。\n\
                 Windows のメニューは表示に少し時間がかかることがあるため、サブメニューにすると\n\
                 最初の表示が速くなります。",
            )
            .weak(),
        );
    });
    ui.add_space(10.0);

    anchored(ui, state, "explorer/sendto", |ui, state| {
        ui.label(
            "Windows の「送る」メニューに mImageViewer を追加します。\n\
         エクスプローラでファイルやフォルダを右クリック → 送る → mImageViewer から開けます。",
        );
        ui.add_space(10.0);

        ui.label(egui::RichText::new("SendTo").strong());
        ui.add_space(4.0);

        match &state.send_to_status {
            Some(Ok(status)) => {
                if status.registered && status.target_matches {
                    ui.colored_label(egui::Color32::from_rgb(120, 200, 120), "登録済みです。");
                } else if status.registered {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 190, 90),
                        "登録済みですが、現在の mImageViewer とは別の実行ファイルを指しています。",
                    );
                } else {
                    ui.label("未登録です。");
                }

                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "ショートカット: {}",
                        status.shortcut_path.display()
                    ))
                    .monospace()
                    .weak(),
                );
                ui.label(
                    egui::RichText::new(format!("登録先: {}", status.expected_target.display()))
                        .monospace()
                        .weak(),
                );
                if let Some(target) = &status.target
                    && !status.target_matches
                {
                    ui.label(
                        egui::RichText::new(format!("現在のリンク先: {}", target.display()))
                            .monospace()
                            .weak(),
                    );
                }
            }
            Some(Err(err)) => {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 120, 120),
                    format!("状態を確認できませんでした: {err}"),
                );
            }
            None => {}
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("SendTo に登録").clicked() {
                state.send_to_status =
                    Some(crate::explorer_integration::register_send_to_shortcut());
                state.send_to_action_message = Some(match &state.send_to_status {
                    Some(Ok(_)) => "SendTo に登録しました。".to_string(),
                    Some(Err(err)) => format!("登録に失敗しました: {err}"),
                    None => String::new(),
                });
            }
            if ui.button("SendTo から削除").clicked() {
                state.send_to_status =
                    Some(crate::explorer_integration::unregister_send_to_shortcut());
                state.send_to_action_message = Some(match &state.send_to_status {
                    Some(Ok(_)) => "SendTo から削除しました。".to_string(),
                    Some(Err(err)) => format!("削除に失敗しました: {err}"),
                    None => String::new(),
                });
            }
            if ui.button("SendTo フォルダを開く").clicked()
                && let Some(Ok(status)) = &state.send_to_status
            {
                open_in_explorer(&status.send_to_dir);
            }
            if ui.button("状態を更新").clicked() {
                refresh_send_to_status(state);
            }
        });

        if let Some(msg) = &state.send_to_action_message {
            ui.add_space(6.0);
            let color = if msg.contains("失敗") {
                egui::Color32::from_rgb(230, 120, 120)
            } else {
                egui::Color32::from_rgb(120, 200, 120)
            };
            ui.colored_label(color, msg);
        }

        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(
                "SendTo には現在起動している mImageViewer の実行ファイルを登録します。\n\
             インストーラ版では launcher、ポータブル版や開発実行では現在の exe を使います。",
            )
            .weak(),
        );
    });
}

pub(super) fn draw_recycle_bin_delete_confirmation_setting(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    ui.checkbox(
        &mut settings.skip_recycle_bin_delete_confirmation,
        "ごみ箱へ移すときは削除前の確認を省略する",
    );
    ui.label(
        egui::RichText::new(
            "ON にすると、ごみ箱へ移せる項目は確認せずに移動を始めます。ただしフォルダを含む場合は必ず確認します。ZIP / PDF /\
             対応アーカイブを削除すると、中にあるすべてのファイルをごみ箱へ移します。1 つの項目に、\
             一覧に表示されていない多数のファイルが含まれる場合があります。ごみ箱に残っている間は\
             元に戻せます。完全に削除される可能性がある場合は、この設定が ON でも確認します。",
        )
        .weak(),
    );
}

fn refresh_send_to_status_if_needed(state: &mut PreferencesState) {
    if state.send_to_status.is_none() {
        refresh_send_to_status(state);
    }
}

fn refresh_send_to_status(state: &mut PreferencesState) {
    state.send_to_status = Some(crate::explorer_integration::send_to_shortcut_status());
}

fn favorite_standard_settings_notice(ui: &mut egui::Ui, state: &PreferencesState) {
    if state.favorite_view_state_active {
        ui.small("ここでは標準の設定を変えます。現在地は独自の表示状態を記憶中です。");
    }
}

pub(super) fn page_thumbnail(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let page_width = ui.available_width();
    anchored(ui, state, "thumbnail/type-icon", |ui, state| {
        ui.checkbox(
            &mut state.settings.thumb_show_type_icon,
            "サムネイルに種類アイコンを表示する",
        );
        ui.small(
            "画像が表示された後も、左上の固定マークでフォルダ・書庫・画像などを見分けられます。",
        );
    });
    anchored(ui, state, "thumbnail/folder-background", |ui, state| {
        // フォルダのセルの背景に色を付ける
        super::folder_background::draw_settings(ui, &mut state.settings);
    });
    anchored(ui, state, "thumbnail/container-type-icon", |ui, state| {
        ui.label("代表画像の代わりに種類のアイコンで表示する:");
        ui.horizontal_wrapped(|ui| {
            let kinds = &mut state.settings.thumb_container_icon_kinds;
            ui.checkbox(&mut kinds.folder, "実フォルダ");
            ui.checkbox(&mut kinds.archive, "書庫 (ZIP・RAR など)");
            ui.checkbox(&mut kinds.pdf_epub, "PDF・EPUB");
        });
        ui.small(
            "選んだ種類は代表画像を使わずアイコンで表示します。書庫の中のフォルダは「書庫」に従います。画像・動画・音声と、本を開いた後のページはそのままです。固定した代表画像やキャッシュは残り、外すと再び表示されます。",
        );
    });
    anchored(ui, state, "thumbnail/cover-auto-crop", |ui, state| {
        ui.checkbox(
            &mut state.settings.thumb_cover_auto_crop,
            "つながった表紙から表表紙を自動で切り出す (書庫・PDF の本)",
        )
        .on_hover_text("お気に入りごとの入/切は「お気に入り」→「編集」で変えられます。");
        ui.add_enabled_ui(state.settings.thumb_cover_auto_crop, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("綴じ方向:");
                ui.radio_value(
                    &mut state.settings.thumb_cover_auto_crop_binding,
                    settings::ReadingDirection::Rtl,
                    "右綴じ",
                );
                ui.radio_value(
                    &mut state.settings.thumb_cover_auto_crop_binding,
                    settings::ReadingDirection::Ltr,
                    "左綴じ",
                );
            });
            ui.checkbox(
                &mut state.settings.thumb_cover_auto_crop_folders,
                "画像フォルダの本も対象にする",
            );
        });
        ui.small("表表紙の側はこの綴じ方向で判定します。手動で指定した範囲を優先し、判定できない表紙は全体を表示します。");
        ui.small("写真のように見える表紙は切りません。画像フォルダの本は、表紙が変わったときに判定し直します。");
    });
    anchored(ui, state, "thumbnail/show-image-names", |ui, state| {
        ui.checkbox(
            &mut state.settings.thumb_show_image_names,
            "画像のファイル名を表示する",
        );
        ui.small("画像 (書庫の中の画像を含む) のサムネイルの下にもファイル名を表示します。文字サイズ・行数・表示幅の設定がそのまま効きます。");
    });
    anchored(ui, state, "thumbnail/name-font-scale", |ui, state| {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("名前の文字サイズ:");
            egui::ComboBox::from_id_salt("thumb_name_font_scale_percent")
                .selected_text(format!("{}%", state.settings.thumb_name_font_scale_percent))
                .show_ui(ui, |ui| {
                    for percent in settings::THUMB_NAME_FONT_SCALE_PERCENT_OPTIONS {
                        ui.selectable_value(
                            &mut state.settings.thumb_name_font_scale_percent,
                            percent,
                            format!("{percent}%"),
                        );
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.small("全体の「スケーリング」とは別に、サムネイル一覧のファイル名・フォルダ名だけを大きくします。");
    });
    anchored(ui, state, "thumbnail/name-prioritize-width", |ui, state| {
        ui.checkbox(
            &mut state.settings.thumb_name_prioritize_width,
            "ファイル名の表示幅を優先する",
        );
        ui.small("形式の表示をファイル名のすぐ上の段に移します。");
    });
    anchored(ui, state, "thumbnail/name-max-lines", |ui, state| {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("名前の最大行数:");
            egui::ComboBox::from_id_salt("thumb_name_max_lines")
                .selected_text(format!("{} 行", state.settings.thumb_name_max_lines))
                .show_ui(ui, |ui| {
                    for lines in
                        settings::THUMB_NAME_MAX_LINES_MIN..=settings::THUMB_NAME_MAX_LINES_MAX
                    {
                        ui.selectable_value(
                            &mut state.settings.thumb_name_max_lines,
                            lines,
                            format!("{lines} 行"),
                        );
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.small("行数を増やすと長い名前を折り返して表示します。収まらない部分は省略します。");
    });
    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);
    anchored(ui, state, "thumbnail/rating-sort-unrated", |ui, state| {
        use crate::rating_sort::RatingSortUnratedPosition;
        ui.label(egui::RichText::new("評価順での未評価の位置").strong());
        ui.radio_value(
            &mut state.settings.rating_sort_unrated_position,
            RatingSortUnratedPosition::BetweenThreeAndTwo,
            "★3 と ★2 の間（既定）",
        );
        let below_all = ui.radio_value(
            &mut state.settings.rating_sort_unrated_position,
            RatingSortUnratedPosition::BelowAll,
            "すべての評価より下",
        );
        #[cfg(all(windows, feature = "test-script"))]
        crate::test_script::register_clickable_widget("すべての評価より下", &below_all);
        #[cfg(not(all(windows, feature = "test-script")))]
        let _ = below_all;
        ui.small(
            "低い順では、この並びを逆にします。評価を変えた後は一覧を更新すると並びが変わります。",
        );
    });
    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);
    anchored(ui, state, "thumbnail/category-order", |ui, state| {
        ui.label(egui::RichText::new("グリッドのカテゴリ表示順").strong());
        ui.small(
        "各カテゴリを表示する行を選びます。同じ行のカテゴリは、現在のソート順で混ぜて表示します。空の行は表示時に詰められます。",
    );
        // このページで唯一お気に入りごとに記憶する項目 (FavoriteViewState::grid_display_order)。
        favorite_standard_settings_notice(ui, state);
        let s = &mut state.settings;
        ui.add_space(4.0);
        egui::Grid::new("grid_category_display_order")
            .num_columns(5)
            .striped(true)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.strong("表示順");
                for kind in GridItemDisplayKind::ALL {
                    ui.strong(kind.label());
                }
                ui.end_row();
                for row in 0..4 {
                    ui.label(format!("{}", row + 1));
                    for kind in GridItemDisplayKind::ALL {
                        let selected = s.grid_display_order.row_for(kind) == row;
                        let response = ui.radio(selected, "");
                        crate::ui_helpers::set_accessibility_label_with(&response, || {
                            format!("{} / {}", kind.label(), row + 1)
                        });
                        if response.clicked() {
                            s.grid_display_order.assign(kind, row);
                        }
                    }
                    ui.end_row();
                }
            });
        ui.horizontal_wrapped(|ui| {
            if ui.button("既定に戻す").clicked() {
                s.grid_display_order = settings::GridDisplayOrder::default();
            }
            ui.small("アーカイブ類: ZIP / PDF / 対応アーカイブ");
        });
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);
    anchored(ui, state, "video/sidecar-thumbnail", |ui, state| {
        draw_media_sidecar_thumbnail_settings(ui, &mut state.settings);
    });
    ui.add_space(8.0);
    anchored(ui, state, "thumbnail/video-indicator", |ui, state| {
        draw_video_thumbnail_indicator_settings(ui, &mut state.settings);
    });
    anchored(ui, state, "thumbnail/video-hover-preview", |ui, state| {
        draw_video_hover_preview_setting(ui, &mut state.settings);
    });
    ui.add_space(8.0);
    anchored(ui, state, "thumbnail/audio-indicator", |ui, state| {
        draw_audio_thumbnail_indicator_settings(ui, &mut state.settings);
    });
    draw_media_duration_settings(ui, &mut state.settings);
    anchored(ui, state, "thumbnail/page-count", |ui, state| {
        draw_page_count_settings(ui, &mut state.settings);
    });

    ui.add_space(8.0);
    anchored(ui, state, "thumbnail/resume-meter", |ui, state| {
        draw_book_resume_meter_settings(ui, &mut state.settings);
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);
    anchored(ui, state, "thumbnail/idle-upgrade", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(
            &mut s.thumb_idle_upgrade,
            "アイドル時にキャッシュ由来のサムネイルを高画質化する",
        );
        ui.label(
            "  スクロール停止後、キャッシュ復元 (WebP q=75) のサムネイルを\n  \
         元画像から再デコードして差し替えます。visible 側から順次処理。",
        );
    });

    ui.add_space(12.0);
    anchored(ui, state, "thumbnail/click-selection", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("一覧のクリック選択").strong());
        ui.horizontal(|ui| {
            let label = ui.label("選択方式:");
            egui::ComboBox::from_id_salt("grid_click_selection_mode")
                .selected_text(s.grid_click_selection_mode.label())
                .show_ui(ui, |ui| {
                    for &mode in crate::settings::GridClickSelectionMode::all() {
                        ui.selectable_value(&mut s.grid_click_selection_mode, mode, mode.label());
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.label(
        "チェック方式は通常クリックや空白クリックで既存チェックを維持します。\n\
         エクスプローラー方式は通常クリックや空白クリックで選択を置き換え、Ctrl / Shift クリックで複数選択します。",
    );
        ui.checkbox(
            &mut s.grid_open_selected_item_on_click,
            "選択済み項目をもう一度クリックすると開く",
        );
        ui.small(
            "修飾キーなしのマウスクリックにだけ適用します。エクスプローラー方式で他の項目が選択されているときは、1 件へ畳むだけで開きません。タッチ操作は対象外です。",
        );
        draw_grid_background_double_click_setting(ui, s);
    });
    ui.add_space(6.0);
    anchored(ui, state, "thumbnail/cursor-wrap", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(&mut s.grid_cursor_wrap, "カーソル移動をループする");
        ui.small("先頭で↑、末尾で↓を押したとき、反対の端へ移動します。");
    });

    ui.add_space(12.0);
    anchored(ui, state, "thumbnail/selection-info", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("選択情報の表示").strong());
        ui.horizontal(|ui| {
            let label = ui.label("表示方法:");
            egui::ComboBox::from_id_salt("selection_info_display_mode")
                .selected_text(s.selection_info_display_mode.label())
                .show_ui(ui, |ui| {
                    for &mode in crate::settings::SelectionInfoDisplayMode::all() {
                        ui.selectable_value(&mut s.selection_info_display_mode, mode, mode.label());
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.label(
        "ツールチップは選択行の下に表示します。下部情報バーはヘッダと選択中の 1 行をウィンドウ下部に表示します。",
    );
    });
    anchored(ui, state, "thumbnail/details-selection-bar", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("詳細表示時の下部情報バー:");
            egui::ComboBox::from_id_salt("details_selection_bar_mode")
                .selected_text(s.details_selection_bar_mode.label())
                .show_ui(ui, |ui| {
                    for &mode in crate::settings::DetailsSelectionBarMode::all() {
                        ui.selectable_value(&mut s.details_selection_bar_mode, mode, mode.label());
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.small(
        "サムネイル表示では一覧と同じ列設定を使います。詳細表示では、一覧と同じ設定・専用の設定・表示しないを選べます。",
    );
    });
    ui.add_space(12.0);
    ui.separator();
    anchored(ui, state, "thumbnail/details-name-colors", |ui, state| {
        super::name_colors::draw_settings(ui, &mut state.settings);
    });
    ui.add_space(12.0);
    ui.separator();
    anchored(ui, state, "thumbnail/tooltip-items", |ui, state| {
        let s = &mut state.settings;
        ui.label("ツールチップに表示する項目:");
        ui.add_space(4.0);
        ui.checkbox(&mut s.thumb_tooltip_show_filename, "ファイル名");
        ui.checkbox(&mut s.thumb_tooltip_show_image_dimensions, "画像解像度");
        ui.checkbox(&mut s.thumb_tooltip_show_video_duration, "長さ");
        ui.checkbox(&mut s.thumb_tooltip_show_kind, "種類");
        ui.checkbox(&mut s.thumb_tooltip_show_page_count, "ページ数");
        ui.checkbox(&mut s.thumb_tooltip_show_file_size, "サイズ");
        ui.checkbox(&mut s.thumb_tooltip_show_modified, "更新日時");
        ui.checkbox(&mut s.thumb_tooltip_show_created, "作成日時");
        ui.checkbox(&mut s.thumb_tooltip_show_video_dimensions, "動画解像度");
        ui.checkbox(&mut s.thumb_tooltip_show_video_codec, "コーデック");
        ui.checkbox(&mut s.thumb_tooltip_show_location, "親フォルダ名");
        ui.checkbox(&mut s.thumb_tooltip_show_full_location, "場所");
        ui.checkbox(
            &mut s.thumb_tooltip_show_reading_history_last_read,
            "閲覧履歴: 最終閲覧",
        );
        ui.checkbox(
            &mut s.thumb_tooltip_show_reading_history_progress,
            "閲覧履歴: 閲覧位置",
        );
    });
    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);
    // 狭い幅では、上のカテゴリ表示順の表や名前の色の表がページより広くなり、egui の領域
    // (`Region::expand_to_include_rect`) がその幅まで広がる。この区切りは長い説明文を持つので、
    // 広がった幅ではなくページを描き始めた時点の見えている幅で折り返す (依頼 56、2026-11-15)。
    ui.scope(|ui| {
        ui.set_max_width(page_width);
        draw_favorite_view_state_section(ui, state);
    });
}

/// サムネイルページ末尾の「お気に入りごとの表示状態」の区切り。
///
/// お気に入りごとに記憶するのは `settings::FavoriteViewState` の項目だけで、このページの
/// ほかの設定は含まない。名前・アイコンの設定のすぐ後に見出しなしで置いていた時期に、
/// 上に並んだ設定まで切り替わると読まれた (2026-11-15) ため、独立した見出しの下に置き、
/// 記憶する項目と共通の項目を区切りの中で書き分ける。記憶する項目を変えたら説明も直す。
pub(super) fn draw_favorite_view_state_section(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "thumbnail/favorite-view-state", |ui, state| {
        ui.label(egui::RichText::new("お気に入りごとの表示状態").strong());
        ui.checkbox(
            &mut state.settings.remember_favorite_view_state,
            "お気に入りごとに表示状態を記憶する",
        );
        ui.small(
            "お気に入り配下で、次の項目だけをその場所専用に自動で記憶します: サムネイル／詳細、サムネイルサイズと比率、グリッドのカテゴリ表示順、ソート、単ページ／見開き、連結方式、指定サイズの幅・高さ。",
        );
        ui.small(
            "このページのほかの設定 (種類アイコン、表表紙の自動切り出し、名前の表示、ツールチップの項目など) と、詳細一覧の列設定・選択列は、すべての場所で共通です。OFF にしても保存済みの状態は残ります。",
        );
        favorite_standard_settings_notice(ui, state);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    state.favorite_view_state_entry_count > 0,
                    egui::Button::new("保存済みの表示状態をすべてクリア…").wrap(),
                )
                .clicked()
            {
                state.favorite_view_state_clear_confirm_open = true;
            }
            ui.weak(format!(
                "保存済み: {} 件",
                state.favorite_view_state_entry_count
            ));
        });
        if let Some(message) = state.favorite_view_state_clear_result.as_deref() {
            ui.small(message);
        }
    });
}

pub(super) fn draw_book_resume_meter_settings(
    ui: &mut egui::Ui,
    settings: &mut settings::Settings,
) {
    ui.checkbox(
        &mut settings.thumb_show_resume_meter,
        "本・動画・音声のサムネイルに前回の位置を表示",
    );
    ui.small(
        "記録された読書位置・再生位置を、常に左から右へ伸びるメーターで表示します。最後まで視聴した動画・音声は、長さの取得を待たず満タンで表示します。途中位置はページ数・長さを確認できたものに表示します。以前に見終えたもので記録が残っていないものには表示しません。長さの表示とは独立して切り替えられます。",
    );
}

pub(super) fn draw_video_thumbnail_indicator_settings(
    ui: &mut egui::Ui,
    settings: &mut settings::Settings,
) {
    ui.label(egui::RichText::new("動画サムネイルの目印").strong());
    ui.horizontal(|ui| {
        let label = ui.label("表示:");
        egui::ComboBox::from_id_salt("video_thumbnail_indicator")
            .selected_text(settings.video_thumbnail_indicator.label())
            .show_ui(ui, |ui| {
                for &indicator in crate::settings::VideoThumbnailIndicator::all() {
                    ui.selectable_value(
                        &mut settings.video_thumbnail_indicator,
                        indicator,
                        indicator.label(),
                    );
                }
            })
            .response
            .labelled_by(label.id);
    });
    ui.small(
        "動画の代表画像に重ねる再生アイコンを、左下の小さなバッジへ替えるか、非表示にできます。音声の音楽アイコンには影響しません。",
    );
}

fn draw_video_hover_preview_setting(ui: &mut egui::Ui, settings: &mut settings::Settings) {
    ui.checkbox(
        &mut settings.thumb_video_hover_preview,
        "動画のサムネイルにマウスを乗せると、音声なしで再生する",
    );
}

#[cfg(test)]
mod video_hover_preview_setting_tests {
    mod gpu_tests {
        fn snapshot(name: &str, theme: crate::os_theme::ResolvedTheme, enabled: bool) {
            let mut ready = false;
            let mut settings = crate::settings::Settings::default();
            settings.thumb_video_hover_preview = enabled;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(460.0, 220.0))
                .build_ui(move |root| {
                    crate::test_ui::full_viewport_ui(root, |root| {
                        crate::os_theme::apply_resolved(root.ctx(), theme);
                        if !ready {
                            crate::ui_fonts::configure_fonts(root.ctx());
                            ready = true;
                            root.ctx().request_repaint();
                            return;
                        }
                        egui::CentralPanel::default().show(root, |ui| {
                            super::super::draw_video_thumbnail_indicator_settings(
                                ui,
                                &mut settings,
                            );
                            super::super::draw_video_hover_preview_setting(ui, &mut settings);
                        });
                    });
                });
            harness.run();
            harness.snapshot(name);
        }

        #[test]
        fn video_hover_preview_setting_light_on() {
            snapshot(
                "video_hover_preview_setting_light_on",
                crate::os_theme::ResolvedTheme::Light,
                true,
            );
        }

        #[test]
        fn video_hover_preview_setting_dark_off() {
            snapshot(
                "video_hover_preview_setting_dark_off",
                crate::os_theme::ResolvedTheme::Dark,
                false,
            );
        }
    }
}

pub(super) fn draw_media_sidecar_thumbnail_settings(
    ui: &mut egui::Ui,
    settings: &mut settings::Settings,
) {
    ui.label(egui::RichText::new("動画・音声のサムネイル").strong());
    ui.add_space(4.0);
    ui.checkbox(
        &mut settings.video_thumb_use_sidecar_image,
        "同名の画像をサムネイルに使う（動画・音声）",
    )
    .on_hover_text(
        "例: movie.mp4 + movie.jpg、song.mp3 + song.jpg を同じフォルダに置きます。\n\
         「同名の動画・音声がある画像を省略」も ON にする必要があります。\n\
         OFF の場合、動画は Windows 標準サムネイル、MP3 は埋め込み画像を使います。\n\
         画像行の省略は別設定です。省略が ON なら、この項目を OFF にしても画像行は表示されません。\n\
         既存設定の OFF は音声にも引き継ぎます。動画のピン留めフレームは常に最優先。",
    );
    ui.small("同名画像の表示・省略は「ファイル処理 → 同名ファイル」で設定します。");
}

pub(super) fn draw_audio_thumbnail_indicator_settings(
    ui: &mut egui::Ui,
    settings: &mut settings::Settings,
) {
    ui.label(egui::RichText::new("音声サムネイルの目印").strong());
    ui.horizontal(|ui| {
        let label = ui.label("表示:");
        egui::ComboBox::from_id_salt("audio_thumbnail_indicator")
            .selected_text(settings.audio_thumbnail_indicator.label())
            .show_ui(ui, |ui| {
                for &indicator in crate::settings::AudioThumbnailIndicator::all() {
                    ui.selectable_value(
                        &mut settings.audio_thumbnail_indicator,
                        indicator,
                        indicator.label(),
                    );
                }
            })
            .response
            .labelled_by(label.id);
    });
    ui.small("同名画像・埋め込み画像に重ねる音楽アイコンを、左下の文字バッジへ替えるか、非表示にできます。画像がない場合の音楽アイコンは常に表示します。");
}

pub(super) fn draw_media_duration_settings(ui: &mut egui::Ui, settings: &mut settings::Settings) {
    ui.add_space(6.0);
    ui.checkbox(
        &mut settings.thumb_show_media_duration,
        "動画・音声の長さをサムネイルに表示する",
    );
    ui.small("右下に分:秒、1 時間以上は時:分:秒で表示します。フィルタ一致数や他の表示と重なる場合は上へ移し、収まらない場合は表示しません。");
}

pub(super) fn draw_page_count_settings(ui: &mut egui::Ui, settings: &mut settings::Settings) {
    ui.add_space(6.0);
    ui.checkbox(
        &mut settings.thumb_show_page_count,
        "本のページ数をサムネイルに表示する",
    );
    ui.small("ZIP・PDF・画像だけのフォルダなどの右下にページ数を表示します。初めて表示する本は中を数えるため、少し遅れて表示されます。フィルタ一致数や他の表示と重なる場合は上へ移し、収まらない場合は表示しません。");
}

pub(super) fn page_slideshow(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;

    anchored(ui, state, "slideshow/interval", |ui, state| {
        ui.horizontal(|ui| {
            let label = ui.label("ページ送り間隔:");
            ui.add(
                crate::ui_helpers::PanelSlider::new(
                    &mut state.settings.slideshow_interval_secs,
                    0.5..=30.0,
                )
                .accessibility_label("ページ送り間隔:")
                .suffix(" 秒")
                .fixed_decimals(1),
            )
            .labelled_by(label.id);
        });
    });

    ui.add_space(8.0);
    anchored(ui, state, "slideshow/order", |ui, state| {
        ui.label("順番:");
        use crate::settings::SlideshowOrder;
        let order = &mut state.settings.slideshow_order;
        ui.radio_value(order, SlideshowOrder::List, SlideshowOrder::List.label());
        ui.radio_value(
            order,
            SlideshowOrder::Random,
            SlideshowOrder::Random.label(),
        );
        ui.label(
            egui::RichText::new(
                "ランダムでは、一覧の画像を 1 枚ずつ順不同に表示します (見開き表示でも 1 枚ずつ)。本の中のページは順番どおりです",
            )
            .size(11.0)
            .weak(),
        );
    });

    ui.add_space(8.0);
    anchored(ui, state, "slideshow/continuous", |ui, state| {
        ui.label("連結読みスライドショー:");
        ui.horizontal(|ui| {
            let label = ui.label("待機時間:");
            ui.add(
                crate::ui_helpers::PanelSlider::new(
                    &mut state.settings.slideshow_continuous_wait_secs,
                    0.1..=30.0,
                )
                .accessibility_label("待機時間:")
                .suffix(" 秒")
                .fixed_decimals(1),
            )
            .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("スクロール時間:");
            ui.add(
                crate::ui_helpers::PanelSlider::new(
                    &mut state.settings.slideshow_continuous_scroll_secs,
                    0.0..=5.0,
                )
                .accessibility_label("スクロール時間:")
                .suffix(" 秒")
                .fixed_decimals(1),
            )
            .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("1回のスクロール量:");
            ui.add(
                crate::ui_helpers::PanelSlider::new(
                    &mut state.settings.slideshow_continuous_scroll_percent,
                    1..=100,
                )
                .accessibility_label("1回のスクロール量:")
                .suffix(" %"),
            )
            .labelled_by(label.id);
        });
    });

    ui.add_space(8.0);
    anchored(ui, state, "slideshow/end-action", |ui, state| {
        ui.label("フォルダの最後まで進んだら:");
        use crate::settings::SlideshowEndAction;
        let action = &mut state.settings.slideshow_end_action;
        ui.radio_value(
            action,
            SlideshowEndAction::LoopFolder,
            SlideshowEndAction::LoopFolder.label(),
        );
        ui.radio_value(
            action,
            SlideshowEndAction::NextFolder,
            SlideshowEndAction::NextFolder.label(),
        );
        ui.radio_value(
            action,
            SlideshowEndAction::Stop,
            SlideshowEndAction::Stop.label(),
        );
        ui.add_space(2.0);
        let hint = egui::Color32::from_gray(140);
        ui.label(
            egui::RichText::new("「次のフォルダへ進む」は、移動先に画像が1枚も無ければ停止します")
                .size(11.0)
                .color(hint),
        );
        ui.label(
            egui::RichText::new("スライドショー中、動画は自動でスキップします")
                .size(11.0)
                .color(hint),
        );

        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(format!("フルスクリーンで {slideshow_key} ▶ ボタンで開始 / 停止。上部の「…」からも設定を変更できます", slideshow_key = shortcut_keymap.ui_chord_label(KeyAction::FsSlideshow).map(|key| format!("{key} キーまたは")).unwrap_or_default()))
                .size(11.0)
                .color(hint),
        );
    });
}

/// 出力ごとに「どこまで焼くか」を選ぶ表。
///
/// **1 か所にまとめて置く。** この設定の値は「製本と Ctrl+E で何が違うか」が見えることに
/// あるので、各機能のページへ散らすと比べられなくなる。
///
/// 行ごとに 1 つだけ選ぶ (radio)。段は積み上げなので、**選んだ段までが塗られる**見せ方に
/// する。チェックボックスの表にすると「AI だけ入れて編集は外す」を作ろうとさせてしまう。
pub(super) fn page_bake_stage(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "bake-stage/matrix", page_bake_stage_body);
}

type BakeStageField = fn(&mut crate::settings::Settings) -> &mut crate::bake_stage::BakeStage;

fn bake_stage_rows() -> [(&'static str, BakeStageField, &'static str); 5] {
    [
        ("製本", |s| &mut s.bake_stage_book, "本棚へ追加するページ"),
        (
            "エクスポート (1 枚)",
            |s| &mut s.bake_stage_export,
            "フルスクリーン",
        ),
        (
            "エクスポート (まとめて)",
            |s| &mut s.bake_stage_export_batch,
            "一覧で選んで",
        ),
        (
            "外部ツール",
            |s| &mut s.bake_stage_external_tool,
            "別のアプリへ渡す一時ファイル",
        ),
        (
            "クリップボードへコピー",
            |s| &mut s.bake_stage_clipboard,
            "右クリックの編集を反映した画像をコピー",
        ),
    ]
}

fn page_bake_stage_body(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;
    use crate::bake_stage::BakeStage;

    ui.heading("書き出しの焼き込み");
    ui.add(
        egui::Label::new(concat!(
            "画像をファイルやクリップボードへ出すとき、どこまで反映するかを出力ごとに選びます。",
            "右の段ほど多くを焼き込みます。",
        ))
        .wrap(),
    );
    ui.add_space(8.0);

    let rows = bake_stage_rows();

    egui::Grid::new("bake_stage_matrix")
        .num_columns(4)
        .spacing([18.0, 6.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label("");
            for stage in BakeStage::ALL {
                ui.label(egui::RichText::new(stage.label()).strong());
            }
            ui.end_row();

            for (name, field, hint) in rows {
                let action = match name {
                    "エクスポート (1 枚)" => Some(crate::keymap::KeyAction::FsExport),
                    "エクスポート (まとめて)" => {
                        Some(crate::keymap::KeyAction::GridExportSelection)
                    }
                    _ => None,
                };
                let hint = action
                    .and_then(|action| shortcut_keymap.ui_chord_label(action))
                    .map(|key| format!("{hint}の {key}"))
                    .unwrap_or_else(|| hint.to_owned());
                ui.label(name).on_hover_text(hint);
                let current = *field(&mut state.settings);
                for stage in BakeStage::ALL {
                    // 選んだ段「まで」が入るので、手前の段も塗る。どこまで進むかが読める。
                    let included = stage <= current;
                    let mut selected = included;
                    let response = ui.checkbox(&mut selected, "");
                    crate::ui_helpers::set_accessibility_label_with(&response, || {
                        format!("{name} / {}", stage.label())
                    });
                    if response.clicked() {
                        *field(&mut state.settings) = stage;
                    }
                }
                ui.end_row();
            }
        });

    ui.add_space(10.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(concat!(
                "編集 = 補正・回転・注釈・消しゴム・隠蔽・切り取り。",
                "AI 処理 = AI アップスケールとノイズ除去。",
                "表示用補正 = スマートシャープ・カラー化・LUT・ポストフィルタ。",
            ))
            .weak(),
        )
        .wrap(),
    );
    ui.add_space(6.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(concat!(
                "後から別のソフトで加工するなら、浅い段のほうが扱いやすくなります。",
                "そのまま見せる画像を作るなら、深い段が画面に近くなります。",
            ))
            .weak(),
        )
        .wrap(),
    );
}

pub(super) fn page_clipboard_capture(ui: &mut egui::Ui, state: &mut PreferencesState) {
    page_clipboard_capture_controls(ui, state, true);
}

// Preserve the already-approved S1 snapshots; S3 has separate snapshots of the
// complete production page, including the new HTML monitoring control.
pub(super) fn page_clipboard_capture_s1_snapshot(ui: &mut egui::Ui, state: &mut PreferencesState) {
    page_clipboard_capture_controls(ui, state, false);
}

fn page_clipboard_capture_controls(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    html_control: bool,
) {
    anchored(ui, state, "clipboard-capture/image", |ui, state| {
        ui.checkbox(
            &mut state.settings.clipboard_capture_image_enabled,
            "画像がコピーされたら自動で保存する",
        );
        if html_control {
            anchored(ui, state, "clipboard-capture/html", |ui, state| {
                ui.checkbox(
                    &mut state.settings.clipboard_capture_html_enabled,
                    "ページ (HTML) がコピーされたら、含まれる画像を選んで保存できるようにする",
                );
            });
        }
        ui.label(egui::RichText::new(
            "監視は mImageViewer の起動中だけ動きます。タスクトレイ常駐と組み合わせて使えます。",
        ).weak());
        if state.clipboard_capture_startup_failed {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "この環境ではクリップボードの監視を開始できませんでした",
            );
        }
    });
    ui.add_space(12.0);
    anchored(ui, state, "clipboard-capture/folder", |ui, state| {
        ui.label("保存先フォルダ");
        let pending = state.clipboard_capture_folder_task.is_some();
        let mut choose = false;
        let mut open = false;
        ui.add_enabled_ui(!pending, |ui| {
            let edit_width = ui.available_width();
            let hint = state
                .clipboard_capture_default_output_dir
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "確認中".to_owned());
            let mut output = crate::ime_focus::show_singleline(
                ui,
                &mut state.clipboard_capture_output_dir_input,
                None,
                |edit| edit.desired_width(edit_width).hint_text(hint),
            );
            let menu_changed = crate::ui_helpers::singleline_text_edit_context_menu(
                ui,
                &mut output,
                &mut state.clipboard_capture_output_dir_input,
            );
            if output.response.changed() || menu_changed {
                let path = state.clipboard_capture_output_dir_input.trim();
                state.settings.clipboard_capture_output_dir =
                    (!path.is_empty()).then(|| PathBuf::from(path));
                state.clipboard_capture_folder_message = None;
            }
            ui.horizontal_wrapped(|ui| {
                choose = ui.button("変更…").clicked();
                if ui.button("既定に戻す").clicked() {
                    state.clipboard_capture_output_dir_input.clear();
                    state.settings.clipboard_capture_output_dir = None;
                    state.clipboard_capture_folder_message = None;
                }
                open = ui
                    .add_enabled(
                        state.settings.clipboard_capture_output_dir.is_some()
                            || state.clipboard_capture_default_output_dir.is_some(),
                        egui::Button::new("フォルダを開く"),
                    )
                    .clicked();
            });
        });
        let effective = state
            .settings
            .clipboard_capture_output_dir
            .clone()
            .or_else(|| state.clipboard_capture_default_output_dir.clone());
        let effective_label = effective
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "確認中".to_owned());
        ui.label(egui::RichText::new(format!("実際の保存先: {effective_label}")).weak());
        ui.label(
            egui::RichText::new(
                "月ごとのフォルダに保存します。フォルダは最初に保存するときに作成します。",
            )
            .weak(),
        );
        if choose || open {
            state.clipboard_capture_folder_message = None;
            let (tx, rx) = mpsc::channel();
            let ctx = ui.ctx().clone();
            let spawn = std::thread::Builder::new()
                .name("clipboard-capture-folder".into())
                .spawn(move || {
                    let result = if choose {
                        let mut picker = rfd::FileDialog::new();
                        if let Some(path) = &effective {
                            picker = picker.set_directory(path);
                        }
                        Ok(ClipboardCaptureFolderResult::Selected(picker.pick_folder()))
                    } else if let Some(effective) = effective {
                        if !effective.is_dir() {
                            Err(
                                "保存先フォルダはまだありません。最初に保存するときに作成します。"
                                    .into(),
                            )
                        } else {
                            #[cfg(windows)]
                            {
                                std::process::Command::new("explorer.exe")
                                    .arg(&effective)
                                    .spawn()
                                    .map(|_| ClipboardCaptureFolderResult::Opened)
                                    .map_err(|error| format!("フォルダを開けませんでした: {error}"))
                            }
                            #[cfg(not(windows))]
                            {
                                Ok(ClipboardCaptureFolderResult::Opened)
                            }
                        }
                    } else {
                        Err("保存先フォルダを確認中です。".into())
                    };
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            match spawn {
                Ok(_) => state.clipboard_capture_folder_task = Some(rx),
                Err(error) => {
                    state.clipboard_capture_folder_message =
                        Some(format!("フォルダ操作を開始できませんでした: {error}"))
                }
            }
        }
        if pending {
            ui.spinner();
        }
        if let Some(message) = &state.clipboard_capture_folder_message {
            ui.label(egui::RichText::new(message).color(ui.visuals().warn_fg_color));
        }
    });
}

pub(super) fn page_capture(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;
    ui.label(
        shortcut_keymap
            .ui_chord_label(crate::keymap::KeyAction::FsCapture)
            .map(|key| format!("{key} で保存するキャプチャの形式と保存先を設定します。"))
            .unwrap_or_default(),
    );
    ui.add_space(8.0);

    anchored(ui, state, "capture/format", |ui, state| {
        let s = &mut state.settings;
        egui::ComboBox::from_label("保存形式")
            .selected_text(s.capture_format.label())
            .show_ui(ui, |ui| {
                for format in [
                    crate::capture::CaptureFormat::Png,
                    crate::capture::CaptureFormat::Jpeg95,
                    crate::capture::CaptureFormat::Jpeg85,
                    crate::capture::CaptureFormat::Jpeg75,
                ] {
                    ui.selectable_value(&mut s.capture_format, format, format.label());
                }
            });
    });

    ui.add_space(8.0);
    anchored(ui, state, "capture/folder", |ui, state| {
        let s = &mut state.settings;
        ui.label("保存先フォルダ");
        ui.horizontal_wrapped(|ui| {
            let edit_width = (ui.available_width() - 190.0).clamp(180.0, 360.0);
            let mut output = crate::ime_focus::show_singleline(
                ui,
                &mut state.capture_output_dir_input,
                None,
                |edit| {
                    edit.desired_width(edit_width)
                        .hint_text(crate::capture::default_output_dir().display().to_string())
                },
            );
            let menu_changed = crate::ui_helpers::singleline_text_edit_context_menu(
                ui,
                &mut output,
                &mut state.capture_output_dir_input,
            );
            let response = output.response;
            if response.changed() || menu_changed {
                let trimmed = state.capture_output_dir_input.trim();
                s.capture_output_dir = if trimmed.is_empty() {
                    None
                } else {
                    Some(std::path::PathBuf::from(trimmed))
                };
            }
            if ui.button("既定に戻す").clicked() {
                state.capture_output_dir_input.clear();
                s.capture_output_dir = None;
            }
            if ui.button("フォルダを開く").clicked() {
                let dir = s
                    .capture_output_dir
                    .clone()
                    .unwrap_or_else(crate::capture::default_output_dir);
                crate::capture::open_output_dir_async(dir);
            }
        });

        let effective = s
            .capture_output_dir
            .clone()
            .unwrap_or_else(crate::capture::default_output_dir);
        ui.label(
            egui::RichText::new(format!("実際の保存先: {}", effective.display()))
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
        );
    });
}

pub(super) fn page_operation_behavior(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let settings = &mut state.settings.ring_shortcuts;

    ui.small("右ドラッグ操作中に表示するガイドと、マウスジェスチャ実行後の通知を切り替えます。オフにしても、割り当てたリングショートカットやマウスジェスチャ自体は実行されます。");
    ui.add_space(8.0);
    ui.checkbox(
        &mut settings.mouse_ring_help_visible,
        "右ドラッグのリングショートカットガイドを表示する",
    );
    ui.checkbox(
        &mut settings.mouse_gesture_help_visible,
        "マウスジェスチャの登録一覧 / 入力中表示を表示する",
    );
    ui.checkbox(
        &mut settings.mouse_gesture_result_toast_visible,
        "マウスジェスチャ実行後の通知を表示する",
    );
}

pub(super) fn page_right_drag_modes(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let settings = &mut state.settings.ring_shortcuts;

    ui.label(egui::RichText::new("マウス右ドラッグ").strong());
    ui.small("右ドラッグの用途を文脈ごとに選びます。画像と動画では、移動しない短い右クリックの動作も個別に選べます。");
    egui::Grid::new("right_drag_mode_grid")
        .num_columns(3)
        .spacing([10.0, 6.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label(egui::RichText::new("対象").strong());
            ui.label(egui::RichText::new("右ドラッグ").strong());
            ui.label(egui::RichText::new("右クリック短押し").strong());
            ui.end_row();
            for &context in RightDragContext::all() {
                ui.label(context.label());
                right_drag_mode_combo(ui, settings, context);
                match context {
                    RightDragContext::ImageFullscreen | RightDragContext::VideoFullscreen => {
                        viewer_short_right_click_combo(ui, settings, context);
                    }
                    RightDragContext::Grid => {
                        ui.label("右クリックメニュー (固定)");
                    }
                    RightDragContext::EditMode => {
                        ui.label("編集操作を優先 (固定)");
                    }
                }
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    let grid_right_drag_enabled = matches!(
        settings.right_drag_mode(RightDragContext::Grid),
        RightDragMode::RingShortcut | RightDragMode::MouseGesture
    );
    ui.add_enabled_ui(grid_right_drag_enabled, |ui| {
        ui.checkbox(
            &mut settings.select_grid_item_on_right_drag_start,
            "ファイル上で右ドラッグを始めたとき、そのファイルを選択",
        );
    });
    ui.small("グリッドの空き位置から右ドラッグを始めた場合は、現在の選択を維持します。");
    ui.small("画像または動画で「何もしない」と右ドラッグの「未使用」を組み合わせると、短い右クリックには反応しません。長押しメニューは維持されます。");
}

pub(super) fn page_ring_shortcut_assignments(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RingShortcutContext,
) {
    ui.small("ゲームパッド X リングと、右ドラッグ mode をリングショートカットにした文脈で使う 8 方向スロットです。");
    ring_shortcut_context_editor(ui, &mut state.settings.ring_shortcuts, context);
}

/// 設定タブの「ゲームパッド」。**割り当てではなく、デバイスを読むかどうか**を持つ。
/// 割り当ての編集はトップレベルの「ゲームパッド」タブ
/// ([`page_gamepad_assignments`]) 側。
pub(super) fn page_gamepad_device(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.small("ゲームパッドからの操作を受け付けるかどうかを切り替えます。割り当ての編集は上の「ゲームパッド」タブです。");
    ui.add_space(8.0);
    ui.checkbox(
        &mut state.settings.gamepad_enabled,
        "ゲームパッドの操作を受け付ける",
    );
    ui.add_space(4.0);
    if state.settings.gamepad_enabled {
        ui.small("オフにすると、接続されていてもボタン・スティックの操作を一切受け付けません。誤って触れてしまう場合に使ってください。");
        ui.small("マウスジェスチャとリングショートカットのマウス操作は、この設定の対象外です。");
    } else {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "現在ゲームパッドは無効です。接続していても操作を受け付けません。",
        );
    }
}
pub(super) fn page_gamepad_assignments(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RingShortcutContext,
) {
    ui.small("固定ボタンは既定動作で使い、X+方向リングだけ編集できます。");
    if !state.settings.gamepad_enabled {
        // 無効のまま割り当てを編集して「効かない」と悩まないように、ここでも言う。
        ui.add_space(4.0);
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "現在ゲームパッドは無効です (設定 → ゲームパッド)。ここでの割り当ては保存されますが、有効にするまで動きません。",
        );
    }
    ui.add_space(8.0);
    gamepad_layout_preview(ui, context);
    ui.add_space(12.0);
    ui.label(egui::RichText::new("X+方向リング").strong());
    let preview_profile = state.settings.ring_shortcuts.profile(context).clone();
    gamepad_ring_preview(ui, state, &preview_profile, context);
    ui.add_space(8.0);
    ring_shortcut_context_editor_without_preview(ui, &mut state.settings.ring_shortcuts, context);
}

pub(super) fn page_mouse_gesture_bindings(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RightDragContext,
) {
    ui.label(egui::RichText::new(context.label()).strong());
    ui.small("右ドラッグ mode をマウスジェスチャにした文脈で使います。同じ方向の連続入力は 1 stroke に圧縮され、最大 4 stroke まで登録できます。");
    mouse_gesture_context_editor(ui, state, context);
}

pub(crate) const SEEKBAR_WHEEL_DIRECTION_CHOICES: [(bool, &str); 2] =
    [(true, "上へ回すと左"), (false, "上へ回すと右")];

pub(super) fn draw_video_normal_wheel_action_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    let label = ui.label(egui::RichText::new("動画・音声の通常ホイール").strong());
    let wheel_action = &mut settings.ring_shortcuts.video_normal_wheel_action;
    let combo = egui::ComboBox::from_id_salt("video_normal_wheel_action")
        .width(260.0)
        .selected_text(wheel_action.label())
        .show_ui(ui, |ui| {
            for candidate in crate::ring_shortcut::VideoNormalWheelActionId::available() {
                ui.selectable_value(wheel_action, *candidate, candidate.label());
            }
        })
        .response
        .labelled_by(label.id);
    crate::ui_helpers::set_accessibility_label_with(&combo, || {
        "動画・音声の通常ホイール".to_owned()
    });
    if *wheel_action == crate::ring_shortcut::VideoNormalWheelActionId::Seek {
        for (label, seconds) in [
            (
                "ホイール:",
                &mut settings.ring_shortcuts.video_normal_wheel_seek_secs,
            ),
            (
                "Alt+ホイール:",
                &mut settings.ring_shortcuts.video_normal_wheel_alt_seek_secs,
            ),
        ] {
            ui.horizontal(|ui| {
                let label = ui.label(label);
                ui.add(
                    egui::DragValue::new(seconds)
                        .range(
                            crate::settings::VIDEO_SEEK_SECONDS_MIN
                                ..=crate::settings::VIDEO_SEEK_SECONDS_MAX,
                        )
                        .clamp_existing_to_range(false)
                        .suffix(" 秒"),
                )
                .labelled_by(label.id);
            });
        }
        ui.small("下へ回すと進み、上へ回すと戻ります。Shift や Ctrl を押したホイールは今までどおりです。");
    }
    ui.small("端パネル、シークバー、シークストリップ、360度表示、拡大表示、タイル表示が使うホイールはこの割り当ての対象外です。");
    ui.add_space(8.0);
    let label = ui.label(egui::RichText::new("シークバーの上のホイール").strong());
    let reverse = &mut settings.ring_shortcuts.seekbar_wheel_reverse;
    let combo = egui::ComboBox::from_id_salt("seekbar_wheel_reverse")
        .selected_text(SEEKBAR_WHEEL_DIRECTION_CHOICES[usize::from(!*reverse)].1)
        .show_ui(ui, |ui| {
            for (direction, label) in SEEKBAR_WHEEL_DIRECTION_CHOICES {
                ui.selectable_value(reverse, direction, label);
            }
        })
        .response
        .labelled_by(label.id);
    crate::ui_helpers::set_accessibility_label_with(&combo, || {
        "シークバーの上のホイール".to_owned()
    });
    ui.horizontal(|ui| {
        let label = ui.label("1 回で動く幅:");
        ui.add(
            egui::DragValue::new(&mut settings.ring_shortcuts.seekbar_wheel_pixels)
                .range(
                    crate::ring_shortcut::SEEKBAR_WHEEL_MIN_PIXELS
                        ..=crate::ring_shortcut::SEEKBAR_WHEEL_MAX_PIXELS,
                )
                .clamp_existing_to_range(false)
                .suffix(" ピクセル"),
        )
        .labelled_by(label.id);
    });
    ui.small("シークバーの上でホイールを回すと、マウスのカーソルが左右に動きます。クリックすると、その位置へ移ります。Shift を押すと 2 倍、Ctrl を押すと 1 ピクセルずつ動きます。");
    ui.small("シークバーの上では、ホイールで前後のファイルへは移れません。");
}

pub(super) fn page_mouse_buttons(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.label(egui::RichText::new("閲覧中の左クリック").strong());
    ui.radio_value(
        &mut state.settings.fullscreen_primary_click,
        crate::settings::FullscreenPrimaryClickMode::PageTurn,
        "クリックでページを送る (既定)",
    );
    ui.radio_value(
        &mut state.settings.fullscreen_primary_click,
        crate::settings::FullscreenPrimaryClickMode::DoubleClickClose,
        "クリックでは送らず、ダブルクリックで閉じる",
    );
    ui.small("画像の閲覧中のマウスの左クリックに適用します。動画・音楽・編集中・360 度表示のクリックと、タッチのタップは変わりません。拡大・移動・回転した表示では、ダブルクリックでまず表示を戻します。動画・音楽のクリックは 環境設定 → 動画 で変えられます。");
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);
    ui.small("戻る/進むボタンは、リングショートカットと同じ単発アクションから選べます。");
    ui.small("割り当てはグリッド、画像フルスクリーン、動画フルスクリーンで別々に保存します。");
    ui.add_space(8.0);
    draw_video_normal_wheel_action_settings(ui, &mut state.settings);

    ui.add_space(8.0);
    for &context in RingShortcutContext::all() {
        mouse_button_context_editor(ui, state, context);
    }
}

fn command_filter_controls(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    assignment_filter_hover: Option<&str>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("検索:");
        ui.label("操作");
        crate::ime_focus::add_singleline(ui, &mut state.command_filter, None, |edit| {
            edit.desired_width(220.0).hint_text("操作名 / 説明 / 場所")
        });
        ui.label("キー");
        ui.add(
            egui::TextEdit::singleline(&mut state.command_key_filter)
                .desired_width(140.0)
                .hint_text("例: F11 / Numpad9"),
        );
        if ui.button("クリア").clicked() {
            state.command_filter.clear();
            state.command_key_filter.clear();
        }
        if let Some(hover) = assignment_filter_hover {
            let mut assigned = state.command_assignment_filter == CommandAssignmentFilter::Assigned;
            if ui
                .checkbox(&mut assigned, "割り当てのある操作だけ")
                .on_hover_text(hover)
                .changed()
            {
                state.command_assignment_filter = if assigned {
                    CommandAssignmentFilter::Assigned
                } else {
                    CommandAssignmentFilter::All
                };
            }
        }
    });
}

/// A dialog owns these derived rows. Compare borrowed inputs before cloning a
/// new snapshot so pointer movement does not copy settings or rebuild labels.
pub(super) struct CommandRowsCache {
    input: CommandRowsInput,
    rows: Arc<Vec<OperationOverviewRow>>,
    width: Option<CommandAssignmentWidth>,
}

struct CommandRowsInput {
    keymap: Arc<CommandKeymapCache>,
    raw_source: crate::keymap::KeymapSettings,
    ring: RingShortcutSettings,
    gamepad_enabled: bool,
    context: Option<KeyContext>,
    filter: String,
    key_filter: String,
    assignment_filter: CommandAssignmentFilter,
}

impl CommandRowsInput {
    fn matches(&self, state: &PreferencesState, keymap: &Arc<CommandKeymapCache>) -> bool {
        Arc::ptr_eq(&self.keymap, keymap)
            && self.raw_source == state.settings.keymap
            && self.ring == state.settings.ring_shortcuts
            && self.gamepad_enabled == state.settings.gamepad_enabled
            && self.context == state.operation_keyboard_context
            && self.filter == state.command_filter
            && self.key_filter == state.command_key_filter
            && self.assignment_filter == state.command_assignment_filter
    }

    fn new(state: &PreferencesState, keymap: &Arc<CommandKeymapCache>) -> Self {
        Self {
            keymap: Arc::clone(keymap),
            raw_source: state.settings.keymap.clone(),
            ring: state.settings.ring_shortcuts.clone(),
            gamepad_enabled: state.settings.gamepad_enabled,
            context: state.operation_keyboard_context,
            filter: state.command_filter.clone(),
            key_filter: state.command_key_filter.clone(),
            assignment_filter: state.command_assignment_filter,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct CommandWidthInput {
    pixels_per_point: f32,
    default_font: egui::FontId,
    monospace_font: egui::FontId,
    override_text_style: Option<egui::TextStyle>,
    text_styles: std::collections::BTreeMap<egui::TextStyle, egui::FontId>,
    definitions: egui::FontDefinitions,
    options: egui::epaint::text::TextOptions,
    item_spacing_x: f32,
    extra_text_line_spacing: f32,
    valign: egui::Align,
}

impl CommandWidthInput {
    fn fonts(ui: &egui::Ui) -> (egui::FontId, egui::FontId) {
        let style = ui.style();
        let default = egui::FontSelection::Default.resolve(style);
        // RichText::monospace sets TextStyle, not FontFamily. Its explicit
        // style precedes override_text_style, but override_font_id wins both.
        let monospace = style
            .override_font_id
            .clone()
            .unwrap_or_else(|| egui::TextStyle::Monospace.resolve(style));
        (default, monospace)
    }

    fn matches(&self, ui: &egui::Ui) -> bool {
        let (default_font, monospace_font) = Self::fonts(ui);
        self.pixels_per_point == ui.ctx().pixels_per_point()
            && self.default_font == default_font
            && self.monospace_font == monospace_font
            && self.override_text_style == ui.style().override_text_style
            && self.text_styles == ui.style().text_styles
            && self.item_spacing_x == ui.spacing().item_spacing.x
            && self.extra_text_line_spacing == ui.spacing().extra_text_line_spacing
            && self.valign == ui.text_valign()
            && ui.fonts(|fonts| {
                self.definitions == *fonts.definitions() && self.options == *fonts.options()
            })
    }

    fn new(ui: &egui::Ui) -> Self {
        let (default_font, monospace_font) = Self::fonts(ui);
        let (definitions, options) =
            ui.fonts(|fonts| (fonts.definitions().clone(), *fonts.options()));
        Self {
            pixels_per_point: ui.ctx().pixels_per_point(),
            default_font,
            monospace_font,
            override_text_style: ui.style().override_text_style.clone(),
            text_styles: ui.style().text_styles.clone(),
            definitions,
            options,
            item_spacing_x: ui.spacing().item_spacing.x,
            extra_text_line_spacing: ui.spacing().extra_text_line_spacing,
            valign: ui.text_valign(),
        }
    }
}

struct CommandAssignmentWidth {
    input: CommandWidthInput,
    value: f32,
}

fn cached_command_rows(
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
    overview: bool,
) -> Arc<Vec<OperationOverviewRow>> {
    let cached = if overview {
        &state.command_overview_cache
    } else {
        &state.command_list_cache
    };
    if let Some(cache) = cached
        && cache.input.matches(state, keymap)
    {
        return Arc::clone(&cache.rows);
    }
    #[cfg(test)]
    COMMAND_ROW_BUILDS.with(|count| count.set(count.get() + 1));
    // Keep the frame's effective keymap/conflicts snapshot, but read the raw
    // status from live settings, preserving the existing mid-frame reset behavior.
    let overridden = raw_overridden_actions(&state.settings.keymap);
    let conflicted = conflicted_actions(&keymap.conflicts);
    let rows = Arc::new(if overview {
        command_overview_rows_with_overrides(state, &keymap.keymap, &conflicted, &overridden)
    } else {
        command_list_rows(state, &keymap.keymap, &conflicted, &overridden)
    });
    let cache = CommandRowsCache {
        input: CommandRowsInput::new(state, keymap),
        rows: Arc::clone(&rows),
        width: None,
    };
    *if overview {
        &mut state.command_overview_cache
    } else {
        &mut state.command_list_cache
    } = Some(cache);
    rows
}

fn cached_command_width(ui: &egui::Ui, state: &mut PreferencesState, overview: bool) -> f32 {
    let cache = (if overview {
        &mut state.command_overview_cache
    } else {
        &mut state.command_list_cache
    })
    .as_mut()
    .expect("rows prepared before width");
    if let Some(width) = &cache.width
        && width.input.matches(ui)
    {
        return width.value;
    }
    #[cfg(test)]
    COMMAND_WIDTH_BUILDS.with(|count| count.set(count.get() + 1));
    let value = cache
        .rows
        .iter()
        .map(|row| {
            if overview {
                assignment_summary_width(ui, &row.assignments)
            } else {
                assignment_values_width(ui, &row.assignments[0].1)
            }
        })
        .fold(0.0_f32, f32::max);
    cache.width = Some(CommandAssignmentWidth {
        input: CommandWidthInput::new(ui),
        value,
    });
    value
}

pub(super) fn page_command_overview(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.small("現在のキーボード、右ドラッグ、マウスボタン、ゲームパッド X リングの割り当てをまとめて確認します。左端の「編集」で割り当て編集ダイアログを開きます。");
    ui.add_space(8.0);

    #[cfg(test)]
    let phase_timer = hover_measurement::timer("overview_keymap_conflicts");
    let keymap = state.command_keymap();
    let conflicts = &keymap.conflicts;
    #[cfg(test)]
    drop(phase_timer);
    command_conflict_summary(ui, state, &conflicts);

    ui.add_space(8.0);
    command_filter_controls(
        ui,
        state,
        Some(
            "キー・右ドラッグ・マウス・ゲームパッドのどれかに割り当てがある操作だけを表示します。既定の割り当ても含みます。",
        ),
    );

    ui.add_space(12.0);
    #[cfg(test)]
    let phase_timer = hover_measurement::timer("overview_rows");
    let rows = cached_command_rows(state, &keymap, true);
    #[cfg(test)]
    drop(phase_timer);
    #[cfg(test)]
    let phase_timer = hover_measurement::timer("overview_width");
    let assignment_width = cached_command_width(ui, state, true);
    #[cfg(test)]
    drop(phase_timer);
    #[cfg(test)]
    let phase_timer = hover_measurement::timer("overview_grid");
    egui::Grid::new("operation_command_overview_actions")
        .num_columns(5)
        .spacing([10.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            ui.strong("編集");
            ui.strong("操作");
            ui.strong("場所");
            ui.strong("割り当て");
            ui.strong("状態");
            ui.end_row();

            for row in rows.iter() {
                if ui.small_button("編集").clicked() {
                    match &row.target {
                        OperationOverviewTarget::Key(action) => {
                            open_operation_assignment_editor(
                                state,
                                OperationAssignmentTarget::Key(*action),
                                OperationAssignmentTab::Keyboard,
                            );
                        }
                        OperationOverviewTarget::Ring { context, action } => {
                            open_operation_assignment_editor(
                                state,
                                OperationAssignmentTarget::Ring {
                                    context: *context,
                                    action: action.clone(),
                                },
                                OperationAssignmentTab::RingPad,
                            );
                        }
                    }
                }
                command_row_tooltip(ui.label(&row.label), row.hover);
                ui.label(&row.context);
                assignment_summary_with_measured_width(ui, &row.assignments, assignment_width);
                if row.status.is_empty() {
                    ui.label(egui::RichText::new("既定").weak());
                } else {
                    let color = if row.conflicted {
                        egui::Color32::from_rgb(220, 120, 80)
                    } else {
                        ui.visuals().text_color()
                    };
                    ui.label(egui::RichText::new(&row.status).color(color));
                }
                ui.end_row();
            }
        });
    #[cfg(test)]
    drop(phase_timer);
    ui.small("未設定のリング / マウス操作を追加するときは、上部の各タブまたは編集ダイアログから割り当ててください。");
}

#[derive(Clone, Debug, PartialEq)]
enum OperationOverviewTarget {
    Key(KeyAction),
    Ring {
        context: RingShortcutContext,
        action: RingActionId,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct OperationOverviewRow {
    label: String,
    context: String,
    assignments: Vec<(&'static str, Vec<String>)>,
    status: String,
    conflicted: bool,
    hover: &'static str,
    target: OperationOverviewTarget,
}

fn assignments_have_values(groups: &[(&str, Vec<String>)]) -> bool {
    groups.iter().any(|(_, values)| !values.is_empty())
}

fn command_row_matches_assignment_filter(
    row: &OperationOverviewRow,
    filter: CommandAssignmentFilter,
) -> bool {
    match filter {
        CommandAssignmentFilter::All => true,
        CommandAssignmentFilter::Assigned => assignments_have_values(&row.assignments),
    }
}

#[cfg(test)]
fn command_overview_rows(
    state: &PreferencesState,
    keymap: &Keymap,
    conflicted: &HashSet<KeyAction>,
) -> Vec<OperationOverviewRow> {
    // Reference status path used before caching; keep parity coverage against
    // override_chord_labels rather than deriving its answer from the new set.
    let overridden = KeyAction::all()
        .iter()
        .copied()
        .filter(|action| {
            state
                .settings
                .keymap
                .override_chord_labels(*action)
                .is_some()
        })
        .collect();
    command_overview_rows_with_overrides(state, keymap, conflicted, &overridden)
}

fn command_overview_rows_with_overrides(
    state: &PreferencesState,
    keymap: &Keymap,
    conflicted: &HashSet<KeyAction>,
    overridden_actions: &HashSet<KeyAction>,
) -> Vec<OperationOverviewRow> {
    let mut rows = Vec::new();
    for &action in KeyAction::all()
        .iter()
        .filter(|action| action.is_user_facing())
    {
        let ring_bindings = ring_bindings_for_key_action(action);
        let matches_key_context = operation_keyboard_context_filter_matches(
            state.operation_keyboard_context,
            action.context(),
        );
        let matches_ring_context = ring_bindings.iter().any(|(context, _)| {
            ring_context_matches_key_context(*context, state.operation_keyboard_context)
        });
        if !matches_key_context && !matches_ring_context {
            continue;
        }
        let overridden = overridden_actions.contains(&action);
        let key_labels = keymap.chord_labels(action);
        if !command_action_matches_filter(action, state.command_filter.trim())
            || !command_key_labels_match_filter(&key_labels, state.command_key_filter.trim())
        {
            continue;
        }
        let is_conflicted = conflicted.contains(&action);
        let mut status = Vec::new();
        if overridden {
            status.push("上書き");
        }
        if is_conflicted {
            status.push("競合");
        }
        let mut assignments = vec![("キー", key_labels)];
        if !ring_bindings.is_empty() {
            let multi_context = ring_bindings.len() > 1;
            let mut ring = Vec::new();
            let mut mouse = Vec::new();
            let mut pad = Vec::new();
            for (context, ring_action) in ring_bindings {
                let ring_for_context =
                    ring_assignment_labels(&state.settings.ring_shortcuts, context, &ring_action);
                ring.extend(contextual_assignment_labels(
                    ring_for_context,
                    context,
                    multi_context,
                ));
                mouse.extend(contextual_assignment_labels(
                    mouse_assignment_labels(&state.settings.ring_shortcuts, context, &ring_action),
                    context,
                    multi_context,
                ));
                let pad_for_context = gamepad_ring_assignment_labels(
                    &state.settings.ring_shortcuts,
                    state.settings.gamepad_enabled,
                    context,
                    &ring_action,
                );
                pad.extend(contextual_assignment_labels(
                    pad_for_context,
                    context,
                    multi_context,
                ));
            }
            if !ring.is_empty() || !mouse.is_empty() || !pad.is_empty() {
                assignments.extend([("リング", ring), ("マウス", mouse), ("パッド", pad)]);
                status.push("設定あり");
            }
        }
        rows.push(OperationOverviewRow {
            label: compact_key_action_label(action),
            context: key_action_context_label(action).to_owned(),
            assignments,
            status: status.join(" / "),
            conflicted: is_conflicted,
            hover: key_action_detail_label(action),
            target: OperationOverviewTarget::Key(action),
        });
    }

    for &context in RingShortcutContext::all() {
        if !ring_context_matches_key_context(context, state.operation_keyboard_context) {
            continue;
        }
        for action in RingActionId::available_for_context(context)
            .into_iter()
            .filter(|action| *action != RingActionId::None)
        {
            if ring_action_has_key_action(context, &action) {
                continue;
            }
            if !state.command_key_filter.trim().is_empty() {
                continue;
            }
            let label = compact_operation_label(action.label_for_context(context));
            let hover = ring_action_detail_label(&action, context);
            if !operation_text_matches_filter(
                &label,
                &hover,
                context.label(),
                state.command_filter.trim(),
            ) {
                continue;
            }
            let ring = ring_assignment_labels(&state.settings.ring_shortcuts, context, &action);
            let mouse = mouse_assignment_labels(&state.settings.ring_shortcuts, context, &action);
            let pad = gamepad_ring_assignment_labels(
                &state.settings.ring_shortcuts,
                state.settings.gamepad_enabled,
                context,
                &action,
            );
            let has_assignment = !ring.is_empty() || !mouse.is_empty() || !pad.is_empty();
            rows.push(OperationOverviewRow {
                label,
                context: context.label().to_owned(),
                assignments: vec![("リング", ring), ("マウス", mouse), ("パッド", pad)],
                status: if has_assignment {
                    "設定あり".to_owned()
                } else {
                    "未設定".to_owned()
                },
                conflicted: false,
                hover,
                target: OperationOverviewTarget::Ring { context, action },
            });
        }
    }

    rows.retain(|row| command_row_matches_assignment_filter(row, state.command_assignment_filter));
    rows.sort_by(|a, b| {
        a.context
            .cmp(&b.context)
            .then_with(|| natural_operation_label_cmp(&a.label, &b.label))
            .then_with(|| a.hover.cmp(&b.hover))
    });
    rows
}

fn ring_context_matches_key_context(
    context: RingShortcutContext,
    filter: Option<crate::keymap::KeyContext>,
) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    match (context, filter) {
        (RingShortcutContext::Grid, crate::keymap::KeyContext::Grid) => true,
        (RingShortcutContext::ImageFullscreen, crate::keymap::KeyContext::FsImage) => true,
        (RingShortcutContext::VideoFullscreen, crate::keymap::KeyContext::FsVideo) => true,
        _ => false,
    }
}

fn natural_operation_label_cmp(a: &str, b: &str) -> Ordering {
    crate::ui_helpers::natural_sort_key(a)
        .cmp(&crate::ui_helpers::natural_sort_key(b))
        .then_with(|| a.cmp(b))
}

fn key_action_context_label(action: KeyAction) -> &'static str {
    action.context().description()
}

/// Use the actual context, including individual edit modes, when no place column is present.
fn contextual_key_action_label(action: KeyAction) -> String {
    format!(
        "{} ({})",
        compact_key_action_label(action),
        key_action_context_label(action)
    )
}

fn chord_assignment_candidate_label(
    action: KeyAction,
    context_filter: Option<KeyContext>,
) -> String {
    // The edit-mode filter groups several contexts, just like "all" does.
    if context_filter.is_none_or(|context| {
        operation_keyboard_context_filter_for_context(context) == Some(KeyContext::Erase)
    }) {
        contextual_key_action_label(action)
    } else {
        compact_key_action_label(action)
    }
}

fn key_action_detail_label(action: KeyAction) -> &'static str {
    match action {
        KeyAction::FsPageOverviewToggle => {
            "ページ一覧の表示切替。もう一度実行すると一覧を閉じ、元のページ表示に戻ります。"
        }
        _ => action.description(),
    }
}

fn ring_action_detail_label(action: &RingActionId, context: RingShortcutContext) -> &'static str {
    if let Some(key_action) = action
        .script_slot_key_action()
        .or_else(|| action.saved_group_key_action())
    {
        return key_action_detail_label(key_action);
    }
    match action {
        RingActionId::ImagePageOverview => key_action_detail_label(KeyAction::FsPageOverviewToggle),
        RingActionId::GridSelectAll => "表示中のチェック可能な項目をすべてチェックする",
        RingActionId::ImageSpreadShiftLeft => {
            "見開きを画面左方向へ1ページずらす。右→左の見開きでは前/次の意味を反転します"
        }
        RingActionId::ImageSpreadShiftRight => {
            "見開きを画面右方向へ1ページずらす。右→左の見開きでは前/次の意味を反転します"
        }
        RingActionId::ImageSpreadShiftPrev => {
            "見開きを前のページ方向へ1ページずらす。右→左の見開きでも前/次の意味を反転しません"
        }
        RingActionId::ImageSpreadShiftNext => {
            "見開きを次のページ方向へ1ページずらす。右→左の見開きでも前/次の意味を反転しません"
        }
        RingActionId::ImageZoomMode => {
            "全画面ズームモードを切り替えます。Zキー長押し時の照準表示はスキップし、現在のカーソル位置でズーム状態へ入ります"
        }
        RingActionId::MinimizeWindow => "現在操作中のウィンドウを最小化する",
        RingActionId::CloseMainWindow => {
            "メインウィンドウの［×］と同じ動作。タスクトレイ常駐が有効ならトレイへ格納します"
        }
        RingActionId::QuitApplication => {
            "タスクトレイ常駐設定にかかわらず、保存処理を行ってアプリを終了します"
        }
        RingActionId::GridScrollTop => "選択とチェックを変えず、一覧だけを先頭までスクロールします",
        RingActionId::GridScrollBottom => {
            "選択とチェックを変えず、一覧だけを末尾までスクロールします"
        }
        RingActionId::GridMoveFirst => "Homeキーと同じく、選択を一覧の先頭項目へ移動して表示します",
        RingActionId::GridMoveLast => "Endキーと同じく、選択を一覧の末尾項目へ移動して表示します",
        _ => action.label_for_context(context),
    }
}

fn ring_binding_for_key_action(action: KeyAction) -> Option<(RingShortcutContext, RingActionId)> {
    ring_bindings_for_key_action(action).into_iter().next()
}

fn ring_action_has_key_action(context: RingShortcutContext, action: &RingActionId) -> bool {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|action| action.is_user_facing())
        .flat_map(ring_bindings_for_key_action)
        .any(|(binding_context, binding_action)| {
            binding_context == context && binding_action == *action
        })
}

fn contextual_assignment_labels(
    labels: Vec<String>,
    context: RingShortcutContext,
    include_context: bool,
) -> Vec<String> {
    if include_context {
        labels
            .into_iter()
            .map(|label| format!("{}: {label}", context.label()))
            .collect()
    } else {
        labels
    }
}

fn assignment_text_width(ui: &egui::Ui, text: impl Into<egui::WidgetText>) -> f32 {
    text.into()
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size()
        .x
}

fn assignment_values_width(ui: &egui::Ui, values: &[String]) -> f32 {
    values
        .iter()
        .map(|value| assignment_text_width(ui, egui::RichText::new(value).monospace()))
        .fold(0.0_f32, f32::max)
}

fn assignment_summary_width(ui: &egui::Ui, groups: &[(&str, Vec<String>)]) -> f32 {
    groups
        .iter()
        .filter(|(_, values)| !values.is_empty())
        .map(|(label, values)| {
            assignment_text_width(ui, format!("{label}:"))
                + ui.spacing().item_spacing.x
                + assignment_values_width(ui, values)
        })
        .fold(0.0_f32, f32::max)
}

fn assignment_summary(ui: &mut egui::Ui, groups: &[(&str, Vec<String>)], column_width: f32) {
    assignment_summary_with_measured_width(
        ui,
        groups,
        column_width.max(assignment_summary_width(ui, groups)),
    );
}

fn assignment_summary_with_measured_width(
    ui: &mut egui::Ui,
    groups: &[(&str, Vec<String>)],
    column_width: f32,
) {
    if !assignments_have_values(groups) {
        ui.label(egui::RichText::new("なし").weak());
        return;
    }

    ui.vertical(|ui| {
        ui.set_min_width(column_width);
        for (label, values) in groups {
            for value in values {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(format!("{label}:")).weak()).extend(),
                    );
                    ui.add(egui::Label::new(egui::RichText::new(value).monospace()).extend());
                });
            }
        }
    });
}

pub(super) fn page_command_settings(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    _keyboard_capture_blocked: bool,
) {
    ui.small("キーボード操作の割り当てを編集します。競合や予約キーへの割り当ては警告として表示しますが、保存は禁止しません。");
    ui.small("Esc / 修飾なし矢印 / サムネイル一覧の Shift+矢印は解除できない固定操作です。競合をなくすには、割り当てた側を変更または解除してください。");
    ui.add_space(8.0);

    let cache = state.command_keymap();
    let conflicts = &cache.conflicts;
    command_conflict_summary(ui, state, &conflicts);

    ui.add_space(10.0);
    command_filter_controls(
        ui,
        state,
        Some("キーの割り当てがある操作だけを表示します。既定の割り当ても含みます。"),
    );
    ui.horizontal(|ui| {
        if ui.button("すべて既定に戻す").clicked() {
            state.settings.keymap.overrides.clear();
            state.command_edit_loaded_for = None;
            state.command_capture_slot = None;
            state.command_edit_error = None;
            state.command_edit_notice = None;
        }
    });

    ui.add_space(8.0);
    keyboard_chord_picker(ui, state, &cache);

    ui.add_space(8.0);
    command_list(ui, state, &cache);
}

pub(super) fn draw_operation_assignment_editor_dialog(
    ctx: &egui::Context,
    state: &mut PreferencesState,
    keyboard_capture_blocked: bool,
) {
    let Some(editor) = state.operation_assignment_editor.clone() else {
        return;
    };

    let mut open = true;
    let title = operation_assignment_editor_title(&editor.target);
    let safe_rect = ctx.content_rect().shrink2(egui::vec2(32.0, 48.0));
    let safe_size = safe_rect.size().max(egui::vec2(360.0, 280.0));
    let default_size = egui::vec2(680.0, 620.0).min(safe_size);
    let min_size = egui::vec2(520.0, 360.0).min(safe_size);
    egui::Window::new(title)
        .drag_area(egui::WindowDrag::Anywhere)
        .open(&mut open)
        .resizable(true)
        .collapsible(false)
        .default_size(default_size)
        .min_size(min_size)
        .max_size(safe_size)
        .constrain_to(safe_rect)
        .show(ctx, |ui| {
            operation_assignment_editor_header(ui, &editor.target);
            ui.add_space(6.0);
            operation_assignment_editor_tabs(ui, state, &editor);
            ui.separator();
            ui.add_space(6.0);

            let chord_keyboard_editor = matches!(
                (&editor.target, editor.tab),
                (
                    OperationAssignmentTarget::Chord(_),
                    OperationAssignmentTab::Keyboard
                )
            );
            if chord_keyboard_editor {
                draw_operation_assignment_editor_body(ui, state, &editor, keyboard_capture_blocked);
            } else {
                let available_h = ui.available_height().max(120.0);
                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .id_salt("operation_assignment_editor_body")
                    .max_height(available_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        draw_operation_assignment_editor_body(
                            ui,
                            state,
                            &editor,
                            keyboard_capture_blocked,
                        );
                    });
            }
        });

    if !open {
        state.operation_assignment_editor = None;
        state.command_editor_source_chord = None;
        state.command_capture_slot = None;
    }
}

pub(super) fn draw_mouse_gesture_recorder_dialog(
    ctx: &egui::Context,
    state: &mut PreferencesState,
) {
    let Some(mut recorder) = state.operation_mouse_gesture_recorder.clone() else {
        return;
    };

    let mut open = true;
    let mut add_pattern = false;
    let mut close_requested = false;
    let title = if recorder.replace_index.is_some() {
        format!("マウスジェスチャ再記録: {}", recorder.context.label())
    } else {
        format!("マウスジェスチャ追加: {}", recorder.context.label())
    };
    egui::Window::new(title).drag_area(egui::WindowDrag::Anywhere)
        .open(&mut open)
        .resizable(true)
        .movable(false)
        .collapsible(false)
        .default_size([460.0, 360.0])
        .min_width(420.0)
        .show(ctx, |ui| {
            ui.small("下の枠内で右ボタンを押しながらマウスを動かして、ジェスチャを記録します。上下左右の最大 4 stroke まで登録できます。");
            ui.add_space(8.0);

            let desired = egui::vec2(ui.available_width().max(320.0), 190.0);
            let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
            ui.painter()
                .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
            ui.painter().rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "右ドラッグで記録",
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().weak_text_color(),
            );

            let secondary_down =
                ui.input(|i| i.pointer.button_down(egui::PointerButton::Secondary));
            let pointer_pos = ui.input(|i| i.pointer.interact_pos());
            if secondary_down
                && response.hovered()
                && !recorder.recording
                && let Some(pos) = pointer_pos
            {
                recorder.recording = true;
                recorder.pattern.clear();
                recorder.points.clear();
                recorder.points.push(pos);
                recorder.error = None;
            }
            if recorder.recording {
                if secondary_down {
                    if let Some(pos) = pointer_pos {
                        update_mouse_gesture_recording(&mut recorder, pos);
                    }
                    ctx.request_repaint();
                } else {
                    recorder.recording = false;
                    if recorder.pattern.is_empty() {
                        recorder.error = Some("ジェスチャが短すぎます。もう一度右ドラッグしてください。".to_owned());
                    }
                }
            }

            if recorder.points.len() >= 2 {
                for pair in recorder.points.windows(2) {
                    ui.painter().line_segment(
                        [pair[0], pair[1]],
                        egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                    );
                }
            }

            ui.add_space(8.0);
            let pattern_label = if recorder.pattern.is_empty() {
                "未記録".to_owned()
            } else {
                format_mouse_gesture_pattern(&recorder.pattern)
            };
            ui.horizontal(|ui| {
                ui.label("記録:");
                ui.monospace(pattern_label);
            });
            if let Some(error) = &recorder.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(conflict) = mouse_gesture_duplicate_label(
                &state.settings.ring_shortcuts,
                recorder.context,
                &recorder.pattern,
            )
            {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("同じジェスチャが既にあります: {conflict}"),
                );
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let action_label = if recorder.replace_index.is_some() {
                    "更新"
                } else {
                    "追加"
                };
                if ui
                    .add_enabled(!recorder.pattern.is_empty(), egui::Button::new(action_label))
                    .clicked()
                {
                    add_pattern = true;
                }
                if ui.button("やり直し").clicked() {
                    recorder.pattern.clear();
                    recorder.points.clear();
                    recorder.recording = false;
                    recorder.error = None;
                }
                if ui.button("閉じる").clicked() {
                    close_requested = true;
                }
            });
        });

    if add_pattern && !recorder.pattern.is_empty() {
        let profile = state
            .settings
            .ring_shortcuts
            .mouse_gesture_profile_mut(recorder.context);
        let binding = crate::ring_shortcut::MouseGestureBinding::new(
            recorder.pattern.clone(),
            recorder.action.clone(),
        );
        let idx = if let Some(idx) = recorder.replace_index {
            if let Some(slot) = profile.bindings.get_mut(idx) {
                *slot = binding;
                idx
            } else {
                profile.bindings.push(binding);
                profile.bindings.len() - 1
            }
        } else {
            profile.bindings.push(binding);
            profile.bindings.len() - 1
        };
        state.operation_mouse_gesture_inputs.insert(
            (recorder.context, idx),
            format_mouse_gesture_pattern(&recorder.pattern),
        );
        state.operation_mouse_gesture_context = recorder.context;
        state.operation_mouse_gesture_recorder = None;
    } else if open && !close_requested {
        state.operation_mouse_gesture_recorder = Some(recorder);
    } else {
        state.operation_mouse_gesture_recorder = None;
    }
}

fn update_mouse_gesture_recording(recorder: &mut OperationMouseGestureRecorder, pos: egui::Pos2) {
    let Some(&last) = recorder.points.last() else {
        recorder.points.push(pos);
        return;
    };
    let delta = pos - last;
    let Some(direction) = mouse_gesture_direction_from_delta(delta) else {
        return;
    };
    if recorder.pattern.last().copied() != Some(direction) {
        if recorder.pattern.len() >= crate::ring_shortcut::MOUSE_GESTURE_MAX_STROKES {
            recorder.error = Some("最大 4 stroke までです。".to_owned());
        } else {
            recorder.pattern.push(direction);
            recorder.error = None;
        }
    }
    recorder.points.push(pos);
}

fn mouse_gesture_duplicate_label(
    settings: &RingShortcutSettings,
    context: RightDragContext,
    pattern: &[MouseGestureDirection],
) -> Option<String> {
    if pattern.is_empty() {
        return None;
    }
    let profile = settings.mouse_gesture_profile(context);
    profile
        .bindings
        .iter()
        .find(|binding| binding.pattern == pattern)
        .map(|binding| {
            binding
                .action
                .label_for_context(context.gesture_action_context())
                .to_owned()
        })
}

fn operation_assignment_editor_title(target: &OperationAssignmentTarget) -> String {
    match target {
        OperationAssignmentTarget::Key(action) => {
            format!("操作割り当て編集: {}", compact_key_action_label(*action))
        }
        OperationAssignmentTarget::Chord(chord) => {
            format!("キーから割り当て: {}", chord.display_name())
        }
        OperationAssignmentTarget::Ring { context, action } => {
            format!(
                "操作割り当て編集: {} / {}",
                context.label(),
                action.label_for_context(*context)
            )
        }
        OperationAssignmentTarget::RingSlot { context, direction } => {
            format!(
                "ゲームパッド X+{} 割り当て: {}",
                direction_short_label(*direction),
                context.label()
            )
        }
        OperationAssignmentTarget::MouseButton { context, slot } => {
            format!("マウス{}割り当て: {}", slot.label(), context.label())
        }
        OperationAssignmentTarget::MouseGesture { context, index } => {
            format!("マウスジェスチャ編集: {} / #{}", context.label(), index + 1)
        }
    }
}

fn operation_assignment_editor_header(ui: &mut egui::Ui, target: &OperationAssignmentTarget) {
    match target {
        OperationAssignmentTarget::Key(action) => {
            ui.label(egui::RichText::new(compact_key_action_label(*action)).strong());
            ui.small(key_action_detail_label(*action));
            if let Some((context, ring_action)) = ring_binding_for_key_action(*action) {
                ui.small(format!(
                    "この操作は {} のリング / マウス / パッドにも割り当てられます: {}",
                    context.label(),
                    ring_action.label_for_context(context)
                ));
            }
        }
        OperationAssignmentTarget::Chord(chord) => {
            ui.label(
                egui::RichText::new(format!("キー: {}", chord.display_name()))
                    .strong()
                    .size(14.0),
            );
            ui.small(
                "場所ごとの割り当て状態を確認し、割り当てたい場所を選んでから操作を選びます。",
            );
        }
        OperationAssignmentTarget::Ring { context, action } => {
            ui.label(egui::RichText::new(action.label_for_context(*context)).strong());
            ui.small(ring_action_detail_label(action, *context));
        }
        OperationAssignmentTarget::RingSlot { context, direction } => {
            ui.label(
                egui::RichText::new(format!("{} / X+{}", context.label(), direction.label()))
                    .strong(),
            );
            ui.small("この方向に実行するリングショートカットを選びます。");
        }
        OperationAssignmentTarget::MouseButton { context, slot } => {
            ui.label(
                egui::RichText::new(format!("{} / {}", context.label(), slot.label())).strong(),
            );
            ui.small("物理ボタン単体に実行する一発アクションを選びます。");
        }
        OperationAssignmentTarget::MouseGesture { context, index } => {
            ui.label(
                egui::RichText::new(format!("{} / ジェスチャ #{}", context.label(), index + 1))
                    .strong(),
            );
            ui.small("このジェスチャの実行アクション、再記録、削除を行います。");
        }
    }
}

fn operation_assignment_editor_tabs(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    editor: &OperationAssignmentEditor,
) {
    ui.horizontal_wrapped(|ui| {
        for tab in [
            OperationAssignmentTab::Keyboard,
            OperationAssignmentTab::RingPad,
            OperationAssignmentTab::MouseButtons,
            OperationAssignmentTab::MouseGesture,
        ] {
            let enabled = operation_assignment_tab_enabled(&editor.target, tab);
            let selected = editor.tab == tab;
            if ui
                .add_enabled(enabled, egui::Button::selectable(selected, tab.label()))
                .clicked()
                && let Some(current) = state.operation_assignment_editor.as_mut()
            {
                current.tab = tab;
            }
        }
    });
}

fn operation_assignment_tab_enabled(
    target: &OperationAssignmentTarget,
    tab: OperationAssignmentTab,
) -> bool {
    match target {
        OperationAssignmentTarget::Key(action) => match tab {
            OperationAssignmentTab::Keyboard => true,
            OperationAssignmentTab::MouseButtons => ring_binding_for_key_action(*action)
                .is_some_and(|(context, action)| {
                    action.is_available_for_mouse_button_assignment(context)
                }),
            OperationAssignmentTab::RingPad | OperationAssignmentTab::MouseGesture => {
                ring_binding_for_key_action(*action).is_some()
            }
        },
        OperationAssignmentTarget::Chord(_) => tab == OperationAssignmentTab::Keyboard,
        OperationAssignmentTarget::Ring { context, action } => match tab {
            OperationAssignmentTab::Keyboard => false,
            OperationAssignmentTab::MouseButtons => {
                action.is_available_for_mouse_button_assignment(*context)
            }
            OperationAssignmentTab::RingPad | OperationAssignmentTab::MouseGesture => true,
        },
        OperationAssignmentTarget::RingSlot { .. } => tab != OperationAssignmentTab::Keyboard,
        OperationAssignmentTarget::MouseButton { .. } => {
            tab == OperationAssignmentTab::MouseButtons
        }
        OperationAssignmentTarget::MouseGesture { .. } => {
            tab == OperationAssignmentTab::MouseGesture
        }
    }
}

fn draw_operation_assignment_editor_body(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    editor: &OperationAssignmentEditor,
    keyboard_capture_blocked: bool,
) {
    match (&editor.target, editor.tab) {
        (OperationAssignmentTarget::Key(action), OperationAssignmentTab::Keyboard) => {
            let cache = state.command_keymap();
            let keymap = &cache.keymap;
            let conflicts = &cache.conflicts;
            command_editor_for_action(
                ui,
                state,
                &keymap,
                &conflicts,
                keyboard_capture_blocked,
                *action,
            );
        }
        (OperationAssignmentTarget::Key(action), OperationAssignmentTab::RingPad) => {
            if let Some((context, ring_action)) = ring_binding_for_key_action(*action) {
                state.operation_ring_context = context;
                ring_action_slot_editor(ui, state, context, ring_action);
            }
        }
        (OperationAssignmentTarget::Key(action), OperationAssignmentTab::MouseButtons) => {
            if let Some((context, ring_action)) = ring_binding_for_key_action(*action) {
                ring_action_mouse_button_editor(ui, state, context, ring_action);
            }
        }
        (OperationAssignmentTarget::Key(action), OperationAssignmentTab::MouseGesture) => {
            if let Some((context, ring_action)) = ring_binding_for_key_action(*action) {
                let right_drag_context = right_drag_context_for_ring_context(context);
                state.operation_mouse_gesture_context = right_drag_context;
                ring_action_mouse_gesture_editor(ui, state, right_drag_context, ring_action);
            }
        }
        (OperationAssignmentTarget::Chord(chord), OperationAssignmentTab::Keyboard) => {
            let cache = state.command_keymap();
            command_editor_source_chord_section(ui, state, &cache.keymap, *chord);
        }
        (OperationAssignmentTarget::Ring { context, action }, OperationAssignmentTab::RingPad) => {
            state.operation_ring_context = *context;
            ring_action_slot_editor(ui, state, *context, action.clone());
        }
        (
            OperationAssignmentTarget::RingSlot { context, direction },
            OperationAssignmentTab::RingPad,
        ) => {
            state.operation_ring_context = *context;
            ring_slot_assignment_editor(ui, state, *context, *direction);
        }
        (
            OperationAssignmentTarget::MouseButton { context, slot },
            OperationAssignmentTab::MouseButtons,
        ) => {
            mouse_button_assignment_editor(ui, state, *context, *slot);
        }
        (
            OperationAssignmentTarget::MouseGesture { context, index },
            OperationAssignmentTab::MouseGesture,
        ) => {
            state.operation_mouse_gesture_context = *context;
            mouse_gesture_assignment_editor(ui, state, *context, *index);
        }
        (
            OperationAssignmentTarget::Ring { context, action },
            OperationAssignmentTab::MouseButtons,
        ) => {
            ring_action_mouse_button_editor(ui, state, *context, action.clone());
        }
        (
            OperationAssignmentTarget::RingSlot { context, .. },
            OperationAssignmentTab::MouseButtons,
        ) => {
            mouse_button_context_editor(ui, state, *context);
        }
        (
            OperationAssignmentTarget::Ring { context, action },
            OperationAssignmentTab::MouseGesture,
        ) => {
            let right_drag_context = right_drag_context_for_ring_context(*context);
            state.operation_mouse_gesture_context = right_drag_context;
            ring_action_mouse_gesture_editor(ui, state, right_drag_context, action.clone());
        }
        (
            OperationAssignmentTarget::RingSlot { context, .. },
            OperationAssignmentTab::MouseGesture,
        ) => {
            let right_drag_context = right_drag_context_for_ring_context(*context);
            state.operation_mouse_gesture_context = right_drag_context;
            page_mouse_gesture_bindings(ui, state, right_drag_context);
        }
        _ => {
            ui.small("この操作ではこの割り当て種別を編集できません。");
        }
    }
}

fn draw_command_context_assignment(
    ui: &mut egui::Ui,
    action: KeyAction,
) -> egui::InnerResponse<egui::Response> {
    crate::ui_helpers::indented_wrapped(ui, 12.0, |ui| {
        ui.label(format!(
            "{}: {}",
            key_action_context_label(action),
            compact_key_action_label(action)
        ))
        .on_hover_text(action.description())
    })
}

fn command_editor_source_chord_section(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Keymap,
    chord: Chord,
) {
    let chord_label = chord.display_name();
    ui.label(
        egui::RichText::new(format!("キー: {chord_label}"))
            .strong()
            .size(14.0),
    );
    ui.small("場所ごとの現在の割り当てです。割り当てたい場所を選ぶと、下に候補が表示されます。");

    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            let label = ui.label("場所:");
            let selected = operation_keyboard_context_filter_label(
                state.operation_assignment_keyboard_context,
            );
            egui::ComboBox::from_id_salt((
                "command_editor_source_chord_context",
                chord_label.clone(),
            ))
            .selected_text(selected)
            .width(190.0)
            .show_ui(ui, |ui| {
                for context in key_assignment_context_filters() {
                    let label = operation_keyboard_context_filter_label(context);
                    ui.selectable_value(
                        &mut state.operation_assignment_keyboard_context,
                        context,
                        label,
                    );
                }
            })
            .response
            .labelled_by(label.id);
        });

        let matches = actions_for_chord(keymap, chord, state.operation_assignment_keyboard_context);
        if matches.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("現在の割り当て:");
                ui.label(egui::RichText::new("割り当てなし").weak());
            });
        } else if state.operation_assignment_keyboard_context.is_none() {
            // 場所「すべて」: 場所ごとに 1 行ずつ改行して表示する (横に連結すると複数割り当て時に
            // 読みにくい、実機 FB)。各行は「場所: 操作」で、場所名ぶん軽くインデントする。
            ui.label("現在の割り当て:");
            for action in matches {
                draw_command_context_assignment(ui, action);
            }
        } else {
            // 特定の場所では横並び。複数文脈を含む編集モードは候補と同じ場所名を添える。
            ui.horizontal_wrapped(|ui| {
                ui.label("現在の割り当て:");
                for action in matches {
                    ui.label(chord_assignment_candidate_label(
                        action,
                        state.operation_assignment_keyboard_context,
                    ))
                    .on_hover_text(action.description());
                }
            });
        }
    });

    ui.add_space(8.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        let heading = match state.operation_assignment_keyboard_context {
            Some(context) => format!(
                "{} に割り当てる操作を選ぶ",
                operation_keyboard_context_filter_label(Some(context))
            ),
            None => "割り当てる操作を選ぶ".to_string(),
        };
        ui.label(egui::RichText::new(heading).strong());
        ui.add_space(4.0);
        command_filter_controls(ui, state, None);
        ui.add_space(4.0);
        let filter = state.command_filter.trim().to_string();
        let key_filter = state.command_key_filter.trim().to_string();
        let candidate_height = ui.available_height().max(180.0);
        egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
            .id_salt(("command_editor_chord_assign_list", chord_label))
            .max_height(candidate_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new(("command_editor_chord_assign_grid", chord.display_name()))
                    .num_columns(4)
                    .spacing([8.0, 3.0])
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("割り当て");
                        ui.strong("操作");
                        ui.strong("現在のキー");
                        ui.strong("状態");
                        ui.end_row();

                        for &action in KeyAction::all()
                            .iter()
                            .filter(|action| action.is_user_facing())
                        {
                            if !operation_keyboard_context_filter_matches(
                                state.operation_assignment_keyboard_context,
                                action.context(),
                            ) {
                                continue;
                            }
                            let labels = keymap.chord_labels(action);
                            if !command_action_matches_filter(action, &filter)
                                || !command_key_labels_match_filter(&labels, &key_filter)
                            {
                                continue;
                            }
                            if ui.small_button("割り当て").clicked() {
                                assign_chord_to_action_editor(state, keymap, action, chord);
                            }
                            ui.label(chord_assignment_candidate_label(
                                action,
                                state.operation_assignment_keyboard_context,
                            ))
                                .on_hover_text(action.description());
                            assignment_values(ui, &labels, 0.0);
                            ui.label(chord_assignment_candidate_status(keymap, action, chord))
                                .on_hover_text(
                                    "空きあり: 未使用のキー欄へ自動入力します。\n置換が必要: 編集ダイアログで置き換える行を選びます。",
                                );
                            ui.end_row();
                        }
                    });
            });
    });
}

fn key_assignment_context_filters() -> [Option<KeyContext>; 9] {
    [
        None,
        Some(KeyContext::Global),
        Some(KeyContext::Grid),
        Some(KeyContext::FsCommon),
        Some(KeyContext::FsPageOverview),
        Some(KeyContext::Rating),
        Some(KeyContext::FsImage),
        Some(KeyContext::FsVideo),
        Some(KeyContext::Erase),
    ]
}

fn assign_chord_to_action_editor(
    state: &mut PreferencesState,
    keymap: &Keymap,
    action: KeyAction,
    chord: Chord,
) {
    open_command_editor_dialog(state, action, Some(chord));
    ensure_command_editor_loaded(state, keymap, action);
    let label = chord.display_name();
    if let Some(slot) = state
        .command_chord_inputs
        .iter()
        .position(|input| command_input_matches_chord(action, input, chord))
    {
        state.command_edit_notice = Some(format!(
            "{label} はすでにキー {} に入っています。必要なら「適用して閉じる」で保存します。",
            slot + 1
        ));
        state.command_edit_error = None;
        return;
    }
    let Some(slot) = state
        .command_chord_inputs
        .iter()
        .position(|input| input.trim().is_empty())
    else {
        state.command_edit_notice = Some(format!(
            "空きキー欄がありません。置き換えたい行の「このキーに置換」を押すと {label} に差し替えます。"
        ));
        state.command_edit_error = None;
        return;
    };
    state.command_chord_inputs[slot] = label;
    state.command_edit_notice = Some(format!(
        "キー {} に {} を入れました。「適用して閉じる」で保存します。",
        slot + 1,
        state.command_chord_inputs[slot]
    ));
    state.command_edit_error = None;
}

fn operation_assignment_editor_context(
    target: &OperationAssignmentTarget,
) -> Option<RingShortcutContext> {
    match target {
        OperationAssignmentTarget::Ring { context, .. }
        | OperationAssignmentTarget::RingSlot { context, .. } => Some(*context),
        OperationAssignmentTarget::MouseButton { context, .. } => Some(*context),
        OperationAssignmentTarget::MouseGesture { context, .. } => {
            Some(context.gesture_action_context())
        }
        OperationAssignmentTarget::Key(_) | OperationAssignmentTarget::Chord(_) => None,
    }
}

fn open_operation_assignment_editor(
    state: &mut PreferencesState,
    target: OperationAssignmentTarget,
    tab: OperationAssignmentTab,
) {
    // 一覧 filter は利用者の選択として保持する。編集側はセッション固有の値を持ち、
    // Key target では対象 action から導出するため、編集を開いても一覧 filter は変えない。
    state.operation_assignment_keyboard_context = match &target {
        OperationAssignmentTarget::Key(action) => Some(action.context()),
        OperationAssignmentTarget::Chord(_) => state.operation_keyboard_context,
        _ => None,
    };
    if let OperationAssignmentTarget::Chord(chord) = &target {
        state.command_editor_source_chord = Some(*chord);
    }
    if let Some(context) = operation_assignment_editor_context(&target) {
        state.operation_ring_context = context;
        state.operation_mouse_gesture_context = right_drag_context_for_ring_context(context);
    }
    if let OperationAssignmentTarget::MouseGesture { context, .. } = &target {
        state.operation_mouse_gesture_context = *context;
    }
    state.operation_assignment_editor = Some(OperationAssignmentEditor { target, tab });
}

fn close_assignment_editors(state: &mut PreferencesState) {
    state.operation_assignment_editor = None;
    state.operation_assignment_keyboard_context = None;
    state.command_editor_source_chord = None;
    state.command_capture_slot = None;
    state.command_edit_notice = None;
}

fn keyboard_chord_picker(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
) {
    ui.group(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("キーボード図").strong());
            ui.checkbox(&mut state.operation_keyboard_ctrl, "Ctrl");
            ui.checkbox(&mut state.operation_keyboard_shift, "Shift");
            ui.checkbox(&mut state.operation_keyboard_alt, "Alt");
            ui.small(
                "ホバーで割り当て状況を表示。クリックすると選択中コマンドの空きキー欄へ入ります。",
            );
        });
        ui.add_space(6.0);

        ui.vertical(|ui| {
            ui.small("メインキー");
            let rows = keyboard_picker_main_rows();
            draw_keyboard_picker_rows(ui, state, keymap, &rows);

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.small("ナビゲーション");
                    let rows = keyboard_picker_navigation_rows();
                    draw_keyboard_picker_rows(ui, state, keymap, &rows);
                });
                ui.add_space(18.0);
                ui.vertical(|ui| {
                    ui.small("テンキー");
                    let rows = keyboard_picker_numpad_rows();
                    draw_keyboard_picker_rows(ui, state, keymap, &rows);
                });
            });
        });
    });
}

fn draw_keyboard_picker_rows(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
    rows: &[&'static [KeyboardPickerCell]],
) {
    for row in rows {
        ui.horizontal(|ui| {
            for &cell in *row {
                match cell {
                    KeyboardPickerCell::Key(key, label) => {
                        let chord = Chord::new(
                            state.operation_keyboard_ctrl,
                            state.operation_keyboard_shift,
                            state.operation_keyboard_alt,
                            key,
                        );
                        let label = label.unwrap_or_else(|| key.display_name());
                        let width = keyboard_picker_cell_width(label, key);
                        let response =
                            ui.add_sized([width, 24.0], egui::Button::new(label).small());
                        let clicked = response.clicked();
                        keyboard_picker_tooltip(response, || {
                            cached_keyboard_chord_tooltip(state, keymap, chord)
                        });
                        if clicked {
                            assign_keyboard_picker_chord(state, &keymap.keymap, chord);
                        }
                    }
                    KeyboardPickerCell::Disabled(label) => {
                        let width = keyboard_picker_label_width(label);
                        ui.add_enabled_ui(false, |ui| {
                            ui.add_sized([width, 24.0], egui::Button::new(label).small())
                        })
                        .inner
                        .on_hover_text("現在は割り当て対象外です。");
                    }
                    KeyboardPickerCell::KeyIndent(label) => {
                        // The substituted key's width plus the gap that would follow it. add_space
                        // only advances the cursor, and the key after it is treated as the row's
                        // first item, so it gets no leading item_spacing - which left A short of
                        // Q by exactly one gap when this was the width alone.
                        ui.add_space(
                            keyboard_picker_label_width(label) + ui.spacing().item_spacing.x,
                        );
                    }
                    KeyboardPickerCell::Spacer(width) => {
                        ui.add_space(width);
                    }
                }
            }
        });
    }
}

#[derive(Clone, Copy)]
enum KeyboardPickerCell {
    Key(KeyName, Option<&'static str>),
    Disabled(&'static str),
    /// Assignable key rows use this when the key occupying the same leading column is omitted.
    /// The renderer derives the indent from the same label-width table as a real key, so changing
    /// standard key widths cannot leave the rows out of alignment.
    KeyIndent(&'static str),
    Spacer(f32),
}

fn keyboard_picker_main_rows() -> [&'static [KeyboardPickerCell]; 6] {
    use KeyboardPickerCell::{Key, KeyIndent};
    const EXTENDED_FUNCTION: &[KeyboardPickerCell] = &[
        Key(KeyName::F13, None),
        Key(KeyName::F14, None),
        Key(KeyName::F15, None),
        Key(KeyName::F16, None),
        Key(KeyName::F17, None),
        Key(KeyName::F18, None),
        Key(KeyName::F19, None),
        Key(KeyName::F20, None),
        Key(KeyName::F21, None),
        Key(KeyName::F22, None),
        Key(KeyName::F23, None),
        Key(KeyName::F24, None),
    ];
    const FUNCTION: &[KeyboardPickerCell] = &[
        Key(KeyName::F1, None),
        Key(KeyName::F2, None),
        Key(KeyName::F3, None),
        Key(KeyName::F4, None),
        Key(KeyName::F5, None),
        Key(KeyName::F6, None),
        Key(KeyName::F7, None),
        Key(KeyName::F8, None),
        Key(KeyName::F9, None),
        Key(KeyName::F10, None),
        Key(KeyName::F11, None),
        Key(KeyName::F12, None),
    ];
    const NUMBER: &[KeyboardPickerCell] = &[
        Key(KeyName::Esc, None),
        Key(KeyName::Num1, None),
        Key(KeyName::Num2, None),
        Key(KeyName::Num3, None),
        Key(KeyName::Num4, None),
        Key(KeyName::Num5, None),
        Key(KeyName::Num6, None),
        Key(KeyName::Num7, None),
        Key(KeyName::Num8, None),
        Key(KeyName::Num9, None),
        Key(KeyName::Num0, None),
        Key(KeyName::Minus, None),
        Key(KeyName::JisCaret, Some("^")),
        Key(KeyName::IntlYen, Some("￥")),
        Key(KeyName::Backspace, None),
    ];
    const QWERTY: &[KeyboardPickerCell] = &[
        Key(KeyName::Tab, None),
        Key(KeyName::Q, None),
        Key(KeyName::W, None),
        Key(KeyName::E, None),
        Key(KeyName::R, None),
        Key(KeyName::T, None),
        Key(KeyName::Y, None),
        Key(KeyName::U, None),
        Key(KeyName::I, None),
        Key(KeyName::O, None),
        Key(KeyName::P, None),
        Key(KeyName::JisAt, Some("@")),
        Key(KeyName::OpenBracket, None),
    ];
    // The rows below stand in for CapsLock and Shift, which are not assignable and so are not
    // drawn. Align them with Q by substituting the width of the real Tab cell. `add_space` does
    // not add item spacing; the following key supplies the same spacing as Q after the real Tab.
    const HOME: &[KeyboardPickerCell] = &[
        KeyIndent("Tab"),
        Key(KeyName::A, None),
        Key(KeyName::S, None),
        Key(KeyName::D, None),
        Key(KeyName::F, None),
        Key(KeyName::G, None),
        Key(KeyName::H, None),
        Key(KeyName::J, None),
        Key(KeyName::K, None),
        Key(KeyName::L, None),
        Key(KeyName::Semicolon, None),
        Key(KeyName::Colon, None),
        Key(KeyName::CloseBracket, None),
        Key(KeyName::Enter, None),
    ];
    const BOTTOM: &[KeyboardPickerCell] = &[
        KeyIndent("Tab"),
        Key(KeyName::Z, None),
        Key(KeyName::X, None),
        Key(KeyName::C, None),
        Key(KeyName::V, None),
        Key(KeyName::B, None),
        Key(KeyName::N, None),
        Key(KeyName::M, None),
        Key(KeyName::Comma, None),
        Key(KeyName::Period, None),
        Key(KeyName::Slash, None),
        Key(KeyName::IntlRo, Some("＼")),
        Key(KeyName::Space, None),
    ];
    [EXTENDED_FUNCTION, FUNCTION, NUMBER, QWERTY, HOME, BOTTOM]
}

fn keyboard_picker_navigation_rows() -> [&'static [KeyboardPickerCell]; 2] {
    use KeyboardPickerCell::{Disabled, Key, Spacer};
    const NAV_TOP: &[KeyboardPickerCell] = &[
        Disabled("Insert"),
        Key(KeyName::Home, None),
        Key(KeyName::PageUp, None),
        Spacer(48.0),
        Spacer(48.0),
        Key(KeyName::Up, None),
    ];
    const NAV_BOTTOM: &[KeyboardPickerCell] = &[
        Key(KeyName::Delete, None),
        Key(KeyName::End, None),
        Key(KeyName::PageDown, None),
        Spacer(48.0),
        Key(KeyName::Left, None),
        Key(KeyName::Down, None),
        Key(KeyName::Right, None),
    ];
    [NAV_TOP, NAV_BOTTOM]
}

fn keyboard_picker_numpad_rows() -> [&'static [KeyboardPickerCell]; 5] {
    use KeyboardPickerCell::{Disabled, Key, Spacer};
    const NUMPAD_TOP: &[KeyboardPickerCell] = &[
        Disabled("NumLock"),
        Key(KeyName::NumpadDivide, Some("Num/")),
        Key(KeyName::NumpadMultiply, Some("Num*")),
        Key(KeyName::NumpadSubtract, Some("Num-")),
    ];
    const NUMPAD_789: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad7, Some("Num7")),
        Key(KeyName::Numpad8, Some("Num8")),
        Key(KeyName::Numpad9, Some("Num9")),
        Key(KeyName::NumpadAdd, Some("Num+")),
    ];
    const NUMPAD_456: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad4, Some("Num4")),
        Key(KeyName::Numpad5, Some("Num5")),
        Key(KeyName::Numpad6, Some("Num6")),
        Key(KeyName::NumpadEnter, Some("Enter")),
    ];
    const NUMPAD_123: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad1, Some("Num1")),
        Key(KeyName::Numpad2, Some("Num2")),
        Key(KeyName::Numpad3, Some("Num3")),
        Spacer(62.0),
    ];
    const NUMPAD_0: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad0, Some("Num0")),
        Key(KeyName::NumpadDecimal, Some("Num.")),
        Spacer(44.0),
        Spacer(62.0),
    ];
    [NUMPAD_TOP, NUMPAD_789, NUMPAD_456, NUMPAD_123, NUMPAD_0]
}

fn keyboard_picker_cell_width(label: &str, key: KeyName) -> f32 {
    match key {
        KeyName::Backspace => 76.0,
        KeyName::Enter => 68.0,
        KeyName::NumpadEnter => 62.0,
        KeyName::Space => 132.0,
        KeyName::PageUp | KeyName::PageDown => 62.0,
        _ => keyboard_picker_label_width(label),
    }
}

fn keyboard_picker_label_width(label: &str) -> f32 {
    match label {
        "Insert" | "Delete" | "PageUp" | "PageDown" | "NumLock" => 62.0,
        _ => 44.0,
    }
}

fn keyboard_picker_tooltip<T: Into<egui::WidgetText>>(
    response: egui::Response,
    text: impl FnOnce() -> T,
) -> egui::Response {
    // on_hover_text also supplies AccessKit descriptions, even before hover.
    if response.ctx.has_accesskit_node(response.id) {
        response.on_hover_text(text())
    } else {
        response.on_hover_ui(|ui| {
            // Match egui::Response::on_hover_text's width and Label exactly.
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.add(egui::Label::new(text()));
        })
    }
}

fn command_row_tooltip(response: egui::Response, text: &'static str) -> egui::Response {
    keyboard_picker_tooltip(response, || {
        #[cfg(test)]
        COMMAND_ROW_TOOLTIP_BUILDS.with(|count| count.set(count.get() + 1));
        text
    })
}

pub(super) struct KeyboardTooltipCache {
    keymap: Arc<CommandKeymapCache>,
    context: Option<KeyContext>,
    modifiers: [bool; 3],
    text: std::collections::HashMap<Chord, egui::WidgetText>,
}

fn cached_keyboard_chord_tooltip(
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
    chord: Chord,
) -> egui::WidgetText {
    let modifiers = [
        state.operation_keyboard_ctrl,
        state.operation_keyboard_shift,
        state.operation_keyboard_alt,
    ];
    let context = state.operation_keyboard_context;
    if state.keyboard_tooltip_cache.as_ref().is_none_or(|cache| {
        !Arc::ptr_eq(&cache.keymap, keymap)
            || cache.context != context
            || cache.modifiers != modifiers
    }) {
        state.keyboard_tooltip_cache = Some(KeyboardTooltipCache {
            keymap: Arc::clone(keymap),
            context,
            modifiers,
            text: Default::default(),
        });
    }
    state
        .keyboard_tooltip_cache
        .as_mut()
        .unwrap()
        .text
        .entry(chord)
        .or_insert_with(|| {
            // Arc-backed RichText lets AccessKit and hover share the same text.
            // Match WidgetText::Text's default Label format, including its deferred
            // placeholder color rather than capturing a local style color here.
            egui::RichText::new(keyboard_chord_tooltip(&keymap.keymap, chord, context))
                .color(egui::Color32::PLACEHOLDER)
                .into()
        })
        .clone()
}

#[cfg(test)]
thread_local! {
    static KEYBOARD_TOOLTIP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static COMMAND_ROW_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static COMMAND_WIDTH_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static COMMAND_ROW_TOOLTIP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn keyboard_chord_tooltip(
    keymap: &Keymap,
    chord: Chord,
    context_filter: Option<crate::keymap::KeyContext>,
) -> String {
    #[cfg(test)]
    KEYBOARD_TOOLTIP_BUILDS.with(|count| count.set(count.get() + 1));
    #[cfg(test)]
    let _phase_timer = hover_measurement::timer("key_tooltip_text");
    let mut lines = vec![chord.display_name()];
    let mut matches = Vec::new();
    for &action in KeyAction::all()
        .iter()
        .filter(|action| action.is_user_facing())
    {
        if !operation_keyboard_context_filter_matches(context_filter, action.context()) {
            continue;
        }
        if keymap.effective_chords(action).contains(&chord) {
            matches.push(format!(
                "{} / {}",
                key_action_context_label(action),
                action.description()
            ));
        }
    }
    if matches.is_empty() {
        lines.push("割り当てなし".to_string());
    } else {
        lines.extend(matches);
    }
    lines.join("\n")
}

/// Standalone phase timings deliberately kept out of production draw paths.
/// These call the same functions once per frame, but are not additive timings
/// of the complete dialog (they use a separate, warmed egui context/layout).
#[cfg(test)]
pub(super) mod hover_measurement {
    use super::*;
    use serde_json::json;
    use std::time::Instant;

    thread_local! {
        static PHASES: std::cell::RefCell<Option<std::collections::BTreeMap<&'static str, f64>>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) struct Timer(&'static str, Option<Instant>);
    pub(super) fn timer(name: &'static str) -> Timer {
        Timer(
            name,
            PHASES.with(|p| p.borrow().is_some()).then(Instant::now),
        )
    }
    impl Drop for Timer {
        fn drop(&mut self) {
            if let Some(start) = self.1 {
                PHASES.with(|p| {
                    if let Some(phases) = p.borrow_mut().as_mut() {
                        *phases.entry(self.0).or_default() +=
                            start.elapsed().as_secs_f64() * 1000.0;
                    }
                });
            }
        }
    }

    pub(in super::super) fn phase_breakdown(
        state: &mut PreferencesState,
        warmup: usize,
        measured: usize,
        commands: bool,
        accesskit: bool,
    ) -> serde_json::Value {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        if accesskit {
            ctx.enable_accesskit();
        }
        let mut samples = Vec::new();
        for frame in 0..warmup + measured {
            PHASES.with(|p| *p.borrow_mut() = Some(Default::default()));
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 640.0),
                    )),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let _page_timer = timer("page_total");
                            if commands {
                                page_command_overview(ui, state);
                            } else {
                                let start = timer("keyboard_keymap_cache");
                                let cache = state.command_keymap();
                                drop(start);
                                let start = timer("keyboard_picker");
                                keyboard_chord_picker(ui, state, &cache);
                                drop(start);
                                command_list(ui, state, &cache);
                            }
                        });
                    });
                },
            );
            let phases = PHASES.with(|p| p.borrow_mut().take().unwrap());
            if frame >= warmup {
                assert_eq!(output.platform_output.num_completed_passes, 1);
                samples.push(phases);
            }
            output.drop_without_applying_deltas();
        }
        let mut phases = serde_json::Map::new();
        for name in [
            "page_total",
            "overview_keymap_conflicts",
            "overview_rows",
            "overview_width",
            "overview_grid",
            "keyboard_keymap_cache",
            "keyboard_picker",
            "list_rows",
            "list_width",
            "list_grid",
            "key_tooltip_text",
        ] {
            if samples.iter().any(|s| s.contains_key(name)) {
                phases.insert(
                    name.into(),
                    super::super::hover_perf::summary(
                        samples.iter().map(|s| s.get(name).copied().unwrap_or(0.0)),
                    ),
                );
            }
        }
        json!({"case": format!("{}_phases_{}_ak{}", if commands {"C"} else {"K"}, if state.settings.keymap.overrides.is_empty() {"default"} else {"20_overrides"}, accesskit),
            "kind": "standalone_instrumented_production_page_not_additive_to_dialog", "phase_ms": phases, "measured_frames": measured,
            "note": "Rows/width include cache lookups; Grid includes row layout and tooltip registration. page_total is the same Context's page interval, added after the before measurement only for after residual shares. key_tooltip_text is nested within keyboard_picker. Missing means no construction in steady frames."})
    }

    pub(in super::super) fn breakdown(
        state: &mut PreferencesState,
        warmup: usize,
        measured: usize,
    ) -> serde_json::Value {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut timings: Vec<[f64; 3]> = Vec::new();
        for frame in 0..warmup + measured {
            let mut times = [0.0; 3];
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 640.0),
                    )),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let start = Instant::now();
                            let cache = state.command_keymap();
                            times[0] = start.elapsed().as_secs_f64() * 1000.0;
                            let start = Instant::now();
                            keyboard_chord_picker(ui, state, &cache);
                            times[1] = start.elapsed().as_secs_f64() * 1000.0;
                            let start = Instant::now();
                            command_list(ui, state, &cache);
                            times[2] = start.elapsed().as_secs_f64() * 1000.0;
                        });
                    });
                },
            );
            if frame >= warmup {
                assert_eq!(output.platform_output.num_completed_passes, 1);
                timings.push(times);
            }
            output.drop_without_applying_deltas();
        }
        let mut phases = serde_json::Map::new();
        for (index, name) in [
            "keymap_and_conflicts_cache",
            "keyboard_chord_picker",
            "command_list",
        ]
        .iter()
        .enumerate()
        {
            phases.insert(
                (*name).into(),
                super::super::hover_perf::summary(timings.iter().map(|t| t[index])),
            );
        }
        let key_count = keyboard_picker_main_rows()
            .into_iter()
            .chain(keyboard_picker_navigation_rows())
            .chain(keyboard_picker_numpad_rows())
            .flat_map(|row| row.iter())
            .filter(|cell| matches!(cell, KeyboardPickerCell::Key(..)))
            .count();
        let filtered_actions = KeyAction::all()
            .iter()
            .filter(|a| {
                a.is_user_facing()
                    && operation_keyboard_context_filter_matches(
                        state.operation_keyboard_context,
                        a.context(),
                    )
            })
            .count();
        assert!(state.command_filter.is_empty() && state.command_key_filter.is_empty());
        json!({"case": if state.settings.keymap.overrides.is_empty() {"K_breakdown_default"} else {"K_breakdown_20_overrides"},
            "kind": "standalone_same_functions_not_additive_to_dialog", "measured_frames": measured,
            "count_note": "steady unchanged settings and warmed rows/width caches, AccessKit off, no hovered key in this standalone layout; calls, not heap allocations; first construction is outside measured frames",
            "phase_ms": phases, "effective_chords_calls_per_page_frame_calculated": {
                "assignable_keys": key_count,
                "filtered_user_facing_actions": filtered_actions,
                "from_settings_conflict_scan": 0,
                "second_conflict_scan": 0,
                "keyboard_tooltip_eager_scans": 0,
                "command_list_chord_labels": 0, "total": 0}})
    }
}

fn assign_keyboard_picker_chord(state: &mut PreferencesState, keymap: &Keymap, chord: Chord) {
    let matches = actions_for_chord(keymap, chord, state.operation_keyboard_context);
    state.command_editor_source_chord = Some(chord);
    state.command_selected = None;
    state.command_edit_loaded_for = None;
    state.command_capture_slot = None;
    state.command_edit_error = None;
    state.command_edit_notice = None;
    open_operation_assignment_editor(
        state,
        OperationAssignmentTarget::Chord(chord),
        OperationAssignmentTab::Keyboard,
    );
    state.command_edit_error = if matches.is_empty() {
        Some("このキーに割り当てるコマンドを下の一覧から選んでください。".to_string())
    } else {
        None
    };
}

fn actions_for_chord(
    keymap: &Keymap,
    chord: Chord,
    context_filter: Option<crate::keymap::KeyContext>,
) -> Vec<KeyAction> {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|action| action.is_user_facing())
        .filter(|action| {
            operation_keyboard_context_filter_matches(context_filter, action.context())
                && keymap.effective_chords(*action).contains(&chord)
        })
        .collect()
}

fn open_command_editor_dialog(
    state: &mut PreferencesState,
    action: KeyAction,
    source_chord: Option<Chord>,
) {
    state.command_editor_source_chord = source_chord;
    open_operation_assignment_editor(
        state,
        OperationAssignmentTarget::Key(action),
        OperationAssignmentTab::Keyboard,
    );
}

fn push_unique_label(labels: &mut Vec<String>, label: String) {
    if !labels.contains(&label) {
        labels.push(label);
    }
}

fn right_drag_context_for_ring_context(context: RingShortcutContext) -> RightDragContext {
    match context {
        RingShortcutContext::Grid => RightDragContext::Grid,
        RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
        RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
    }
}

fn ring_assignment_labels(
    settings: &RingShortcutSettings,
    context: RingShortcutContext,
    action: &RingActionId,
) -> Vec<String> {
    let right_drag_context = right_drag_context_for_ring_context(context);
    if settings.right_drag_mode(right_drag_context) != RightDragMode::RingShortcut {
        return Vec::new();
    }
    settings
        .profile(context)
        .slots
        .iter()
        .enumerate()
        .filter_map(|(idx, slot)| {
            (slot == action).then(|| {
                RingDirection::all()
                    .get(idx)
                    .map(|direction| format!("右ドラッグ {}", direction.label()))
            })?
        })
        .collect()
}

fn gamepad_ring_assignment_labels(
    settings: &RingShortcutSettings,
    gamepad_enabled: bool,
    context: RingShortcutContext,
    action: &RingActionId,
) -> Vec<String> {
    if !gamepad_enabled {
        return Vec::new();
    }
    settings
        .profile(context)
        .slots
        .iter()
        .enumerate()
        .filter_map(|(idx, slot)| {
            (slot == action).then(|| {
                RingDirection::all()
                    .get(idx)
                    .map(|direction| format!("X+{}", direction.label()))
            })?
        })
        .collect()
}

fn mouse_assignment_labels(
    settings: &RingShortcutSettings,
    context: RingShortcutContext,
    action: &RingActionId,
) -> Vec<String> {
    let mut labels = Vec::new();
    let buttons = settings.mouse_button_profile(context);
    if action.is_available_for_mouse_button_assignment(context) {
        if buttons.back == *action {
            push_unique_label(&mut labels, "戻るボタン".to_string());
        }
        if buttons.forward == *action {
            push_unique_label(&mut labels, "進むボタン".to_string());
        }
        if buttons.middle == *action {
            push_unique_label(&mut labels, "ホイールクリック".to_string());
        }
    }

    for &right_drag_context in RightDragContext::all() {
        if right_drag_context.gesture_action_context() != context
            || settings.right_drag_mode(right_drag_context) != RightDragMode::MouseGesture
        {
            continue;
        }
        let profile = settings.mouse_gesture_profile(right_drag_context);
        for binding in &profile.bindings {
            if binding.action == *action {
                push_unique_label(
                    &mut labels,
                    format!(
                        "{} {}",
                        right_drag_context.label(),
                        format_mouse_gesture_pattern(&binding.pattern)
                    ),
                );
            }
        }
    }
    labels
}

fn effective_mouse_button_action(
    action: &RingActionId,
    context: RingShortcutContext,
) -> RingActionId {
    if action.is_available_for_mouse_button_assignment(context) {
        action.clone()
    } else {
        RingActionId::None
    }
}

fn command_conflict_summary(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    conflicts: &[BindingConflict],
) {
    if conflicts.is_empty() {
        ui.label(
            egui::RichText::new("競合している割り当てはありません。")
                .size(11.0)
                .weak(),
        );
        return;
    }

    ui.group(|ui| {
        ui.label(
            egui::RichText::new(format!("競合している割り当て: {} 件", conflicts.len()))
                .strong()
                .color(ui.visuals().warn_fg_color),
        );
        ui.small("上から処理される側が優先される場合があります。必要に応じて片方を別キーに変更するか、割り当てを解除してください。");

        egui::Grid::new("command_conflicts")
            .num_columns(4)
            .spacing([8.0, 3.0])
            .striped(true)
            .show(ui, |ui| {
                ui.strong("キー");
                ui.strong("種類");
                ui.strong("操作");
                ui.strong("相手");
                ui.end_row();

                for conflict in conflicts {
                    ui.monospace(conflict.chord.display_name());
                    ui.label(binding_conflict_kind_label(conflict.kind))
                        .on_hover_text(binding_conflict_kind_help(conflict.kind));
                    if ui
                        .button(contextual_key_action_label(conflict.action))
                        .on_hover_text(conflict.action.description())
                        .clicked()
                    {
                        open_command_editor_dialog(state, conflict.action, Some(conflict.chord));
                    }
                    if let Some(other) = conflict.other_action {
                        if ui
                            .button(contextual_key_action_label(other))
                            .on_hover_text(other.description())
                            .clicked()
                        {
                            open_command_editor_dialog(state, other, Some(conflict.chord));
                        }
                    } else {
                        ui.label(
                            conflict
                                .reserved_kind
                                .map_or("固定キー", ReservedBindingKind::label),
                        );
                    }
                    ui.end_row();
                }
            });
    });
}

fn raw_overridden_actions(settings: &crate::keymap::KeymapSettings) -> HashSet<KeyAction> {
    // Match override_chord_labels(...).is_some(), including invalid/empty chords
    // and aliases/duplicates, rather than the parsed effective Keymap overrides.
    settings
        .overrides
        .iter()
        .filter_map(|binding| KeyAction::parse_ini_name(&binding.action))
        .collect()
}

fn command_list(ui: &mut egui::Ui, state: &mut PreferencesState, keymap: &Arc<CommandKeymapCache>) {
    #[cfg(test)]
    let phase_timer = hover_measurement::timer("list_rows");
    let rows = cached_command_rows(state, keymap, false);
    #[cfg(test)]
    drop(phase_timer);
    #[cfg(test)]
    let phase_timer = hover_measurement::timer("list_width");
    let key_column_width = cached_command_width(ui, state, false);
    #[cfg(test)]
    drop(phase_timer);
    #[cfg(test)]
    let _grid_timer = hover_measurement::timer("list_grid");
    ui.label(egui::RichText::new("コマンド一覧").strong());

    egui::Grid::new("command_settings_actions")
        .num_columns(5)
        .spacing([8.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            ui.strong("編集");
            ui.strong("操作");
            ui.strong("キー");
            ui.strong("場所");
            ui.strong("状態");
            ui.end_row();

            for row in rows.iter() {
                let OperationOverviewTarget::Key(action) = &row.target else {
                    unreachable!()
                };
                let action = *action;
                let selected = state.command_selected == Some(action);
                if ui
                    .selectable_label(selected, if selected { "選択中" } else { "編集" })
                    .clicked()
                {
                    open_command_editor_dialog(state, action, None);
                }

                command_row_tooltip(ui.label(&row.label), row.hover);

                assignment_values_with_measured_width(ui, &row.assignments[0].1, key_column_width);

                ui.label(&row.context);

                if row.status.is_empty() {
                    ui.label(egui::RichText::new("既定").weak());
                } else {
                    let color = if row.conflicted {
                        egui::Color32::from_rgb(220, 120, 80)
                    } else {
                        ui.visuals().text_color()
                    };
                    ui.label(egui::RichText::new(&row.status).color(color));
                }
                ui.end_row();
            }
        });
}

fn command_list_rows(
    state: &PreferencesState,
    keymap: &Keymap,
    conflicted: &HashSet<KeyAction>,
    overridden: &HashSet<KeyAction>,
) -> Vec<OperationOverviewRow> {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|action| {
            action.is_user_facing()
                && operation_keyboard_context_filter_matches(
                    state.operation_keyboard_context,
                    action.context(),
                )
                && command_action_matches_filter(*action, state.command_filter.trim())
        })
        .map(|action| (action, keymap.chord_labels(action)))
        .filter(|(_, labels)| {
            command_key_labels_match_filter(labels, state.command_key_filter.trim())
        })
        .map(|(action, labels)| {
            let mut status = Vec::new();
            if overridden.contains(&action) {
                status.push("上書き");
            }
            let is_conflicted = conflicted.contains(&action);
            if is_conflicted {
                status.push("競合");
            }
            OperationOverviewRow {
                label: compact_key_action_label(action),
                context: key_action_context_label(action).to_owned(),
                assignments: vec![("キー", labels)],
                status: status.join(" / "),
                conflicted: is_conflicted,
                hover: action.description(),
                target: OperationOverviewTarget::Key(action),
            }
        })
        .filter(|row| command_row_matches_assignment_filter(row, state.command_assignment_filter))
        .collect()
}

fn command_editor_for_action(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Keymap,
    conflicts: &[BindingConflict],
    keyboard_capture_blocked: bool,
    action: KeyAction,
) {
    ui.label(egui::RichText::new("割り当て編集").strong());
    ensure_command_editor_loaded(state, keymap, action);
    if let Some(slot) = state.command_capture_slot
        && let Some(result) = poll_command_chord_capture(ui.ctx(), action, keyboard_capture_blocked)
    {
        match result {
            Ok(label) if slot < state.command_chord_inputs.len() => {
                state.command_chord_inputs[slot] = label;
                state.command_edit_error = None;
                state.command_edit_notice = Some(format!(
                    "キー {} に {} を入力しました。「適用して閉じる」で保存します。",
                    slot + 1,
                    state.command_chord_inputs[slot]
                ));
            }
            Ok(_) => {}
            Err(message) => {
                state.command_edit_error = Some(message);
                state.command_edit_notice = None;
            }
        }
        state.command_capture_slot = None;
    }

    let title = compact_key_action_label(action);
    ui.label(egui::RichText::new(&title).strong());
    if title != action.description() {
        ui.label(action.description());
    }
    ui.small(format!(
        "{} / {}",
        key_action_context_label(action),
        key_trigger_label(action.trigger())
    ));

    let effective_labels = keymap.chord_labels(action);
    ui.small("現在有効なキー:");
    assignment_summary(ui, &[("キー", effective_labels)], 0.0);

    let assignment_state = match state.settings.keymap.override_chord_labels(action) {
        Some(labels) if labels.is_empty() => "状態: キー割り当て解除を保存済み",
        Some(_) => "状態: 上書き設定を使用中",
        None => "状態: 既定キーを使用中",
    };
    ui.small(assignment_state);
    if let Some(source_chord) = state.command_editor_source_chord {
        ui.small(format!(
            "選択中のキー: {}。空欄に追加するか、任意の行をこのキーに置換できます。",
            source_chord.display_name()
        ));
    }

    ui.add_space(8.0);
    let modifier_hold = action.trigger() == KeyTrigger::ModifierHold;
    if modifier_hold {
        modifier_hold_command_editor(ui, state);
    } else {
        let preview_conflicts = preview_command_editor_conflicts(state, action, conflicts);
        for idx in 0..state.command_chord_inputs.len() {
            ui.horizontal(|ui| {
                let key_label = ui.add_sized(
                    [48.0, ui.spacing().interact_size.y],
                    egui::Label::new(format!("キー {}", idx + 1)),
                );
                {
                    let input = &mut state.command_chord_inputs[idx];
                    ui.add_sized(
                        [command_chord_input_width(), ui.spacing().interact_size.y],
                        egui::TextEdit::singleline(input).hint_text(if idx == 0 {
                            "例: Ctrl+F / F13 / none"
                        } else {
                            ""
                        }),
                    )
                    .labelled_by(key_label.id);
                }
                let capture_active = state.command_capture_slot == Some(idx);
                let capture_label = if capture_active {
                    "入力待ち..."
                } else {
                    "押して入力"
                };
                if ui
                    .add(egui::Button::new(capture_label).small())
                    .on_hover_text("次に押したキーをこの欄へ入れます。Esc でキャンセルします")
                    .clicked()
                {
                    state.command_capture_slot = Some(idx);
                    state.command_edit_error = None;
                    state.command_edit_notice = None;
                }
                if ui
                    .add(egui::Button::new("解除").small())
                    .on_hover_text("この行のキー割り当てだけを解除します")
                    .clicked()
                {
                    state.command_chord_inputs[idx].clear();
                    if state.command_capture_slot == Some(idx) {
                        state.command_capture_slot = None;
                    }
                    state.command_edit_error = None;
                    state.command_edit_notice =
                        Some(format!("キー {} の割り当てを解除しました。", idx + 1));
                }
                if let Some(source_chord) = state.command_editor_source_chord {
                    let source_label = source_chord.display_name();
                    let already_this_row = command_input_matches_chord(
                        action,
                        state.command_chord_inputs[idx].as_str(),
                        source_chord,
                    );
                    if already_this_row {
                        ui.label(egui::RichText::new("選択中").weak());
                    } else if ui
                        .add(egui::Button::new("このキーに置換").small())
                        .on_hover_text(format!(
                            "キー {} を {} に置き換えます",
                            idx + 1,
                            source_label
                        ))
                        .clicked()
                    {
                        state.command_chord_inputs[idx] = source_label;
                        state.command_capture_slot = None;
                        state.command_edit_error = None;
                        state.command_edit_notice = Some(format!(
                            "キー {} を {} に置き換えました。「適用して閉じる」で保存します。",
                            idx + 1,
                            state.command_chord_inputs[idx]
                        ));
                    }
                }
            });
            if let Some(label) = command_slot_conflict_label(
                &preview_conflicts,
                action,
                state.command_chord_inputs[idx].as_str(),
            ) {
                ui.horizontal(|ui| {
                    ui.add_space(56.0);
                    ui.colored_label(egui::Color32::from_rgb(220, 150, 80), label)
                        .on_hover_text("このキーを同時に使う可能性がある操作があります。必要に応じて片方を変更するか解除してください。");
                });
            }
        }
        ui.small("空欄または none の行は保存時に割り当てから外れます。すべて空欄にすると、この操作のキー割り当ては解除されます。");
    }

    if let Some(error) = &state.command_edit_error {
        ui.colored_label(egui::Color32::from_rgb(220, 90, 80), error);
    }
    if let Some(notice) = &state.command_edit_notice {
        ui.colored_label(egui::Color32::from_rgb(80, 130, 180), notice);
    }

    ui.horizontal(|ui| {
        if ui.button("適用して閉じる").clicked() {
            apply_command_editor(state, action);
            if state.command_edit_error.is_none() {
                close_assignment_editors(state);
            }
        }
        if ui.button("既定に戻す").clicked() {
            state.settings.keymap.remove_override(action);
            state.command_edit_loaded_for = None;
            state.command_capture_slot = None;
            state.command_edit_error = None;
            close_assignment_editors(state);
        }
        if ui.button("閉じる").clicked() {
            close_assignment_editors(state);
        }
    });

    let related: Vec<BindingConflict> = conflicts
        .iter()
        .copied()
        .filter(|conflict| conflict.action == action || conflict.other_action == Some(action))
        .collect();
    if !related.is_empty() {
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("このコマンドの競合")
                .strong()
                .color(ui.visuals().warn_fg_color),
        );
        for conflict in related {
            ui.horizontal(|ui| {
                ui.monospace(conflict.chord.display_name());
                ui.label(binding_conflict_kind_label(conflict.kind))
                    .on_hover_text(binding_conflict_kind_help(conflict.kind));
                let other = if conflict.action == action {
                    conflict.other_action
                } else {
                    Some(conflict.action)
                };
                if let Some(other) = other {
                    if ui
                        .button(contextual_key_action_label(other))
                        .on_hover_text(other.description())
                        .clicked()
                    {
                        select_command_action(state, other);
                    }
                } else if let Some(kind) = conflict.reserved_kind {
                    ui.label(kind.label());
                }
            });
        }
    }
}

fn command_chord_input_width() -> f32 {
    300.0
}

fn chord_assignment_candidate_status(keymap: &Keymap, action: KeyAction, chord: Chord) -> String {
    if keymap.effective_chords(action).contains(&chord) {
        return "割り当て済み".to_string();
    }
    let labels = keymap.chord_labels(action);
    if labels.len() >= 3 {
        "置換が必要".to_string()
    } else {
        "空きあり".to_string()
    }
}

fn command_input_matches_chord(action: KeyAction, input: &str, chord: Chord) -> bool {
    parse_chord_for_action(action, input.trim())
        .ok()
        .flatten()
        .is_some_and(|parsed| parsed == chord)
}

fn preview_command_editor_conflicts(
    state: &PreferencesState,
    action: KeyAction,
    fallback: &[BindingConflict],
) -> Vec<BindingConflict> {
    let Ok(chords) = parse_command_chord_inputs_for_editor(action, &state.command_chord_inputs)
    else {
        return fallback.to_vec();
    };
    let mut settings = state.settings.keymap.clone();
    if chords.is_empty() {
        settings.disable_action(action);
    } else {
        settings.set_override_chords(action, chords);
    }
    Keymap::from_settings(&settings).binding_conflicts()
}

fn command_slot_conflict_label(
    conflicts: &[BindingConflict],
    action: KeyAction,
    input: &str,
) -> Option<String> {
    let chord = parse_chord_for_action(action, input.trim())
        .ok()
        .flatten()?;
    let mut peers = Vec::new();
    for conflict in conflicts
        .iter()
        .filter(|conflict| conflict.chord == chord)
        .filter(|conflict| conflict.action == action || conflict.other_action == Some(action))
    {
        let peer = if conflict.action == action {
            conflict
                .other_action
                .map(contextual_key_action_label)
                .or_else(|| conflict.reserved_kind.map(|kind| kind.label().to_string()))
        } else {
            Some(contextual_key_action_label(conflict.action))
        };
        if let Some(peer) = peer
            && !peers.contains(&peer)
        {
            peers.push(peer);
        }
    }
    if peers.is_empty() {
        None
    } else {
        Some(format!("「{}」と競合", peers.join("、")))
    }
}

fn modifier_hold_command_editor(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.label("長押しに使う修飾キー:");
    ui.horizontal_wrapped(|ui| {
        for &kind in ModKind::all() {
            let label = kind.display_name();
            let selected = modifier_hold_editor_choice(&state.command_chord_inputs) == Some(kind);
            if ui.selectable_label(selected, label).clicked() {
                set_single_command_chord_input(state, kind.settings_name());
            }
        }
        let disabled = modifier_hold_editor_choice(&state.command_chord_inputs).is_none();
        if ui.selectable_label(disabled, "割り当て解除").clicked() {
            state.command_chord_inputs = std::array::from_fn(|_| String::new());
            state.command_capture_slot = None;
            state.command_edit_error = None;
        }
    });
    ui.small("左右不問または右側限定の修飾キー、もしくは割り当て解除を選んでから「適用して閉じる」を押します。");
}

fn modifier_hold_editor_choice(inputs: &[String; 3]) -> Option<ModKind> {
    let mut labels = inputs.iter().map(|s| s.trim()).filter(|s| !s.is_empty());
    let first = labels.next()?;
    if labels.next().is_some() || first.eq_ignore_ascii_case("none") {
        return None;
    }
    ModKind::parse(first)
}

fn set_single_command_chord_input(state: &mut PreferencesState, label: &str) {
    state.command_chord_inputs = std::array::from_fn(|idx| {
        if idx == 0 {
            label.to_string()
        } else {
            String::new()
        }
    });
    state.command_capture_slot = None;
    state.command_edit_error = None;
}

fn assignment_values(ui: &mut egui::Ui, values: &[String], column_width: f32) {
    assignment_values_with_measured_width(
        ui,
        values,
        column_width.max(assignment_values_width(ui, values)),
    );
}

/// The command list already measured every row to obtain the shared column width.
fn assignment_values_with_measured_width(ui: &mut egui::Ui, values: &[String], column_width: f32) {
    if values.is_empty() {
        ui.label(egui::RichText::new("未設定").weak());
    } else {
        ui.vertical(|ui| {
            // A chord is one unit; only separate bindings start a new line.
            // Reserve its measured font width before Grid lays out later columns.
            ui.set_min_width(column_width);
            for value in values {
                ui.add(egui::Label::new(egui::RichText::new(value).monospace()).extend());
            }
        });
    }
}

fn select_command_action(state: &mut PreferencesState, action: KeyAction) {
    state.command_selected = Some(action);
    state.command_edit_loaded_for = None;
    state.command_capture_slot = None;
    state.command_edit_error = None;
    state.command_edit_notice = None;
}

fn ensure_command_editor_loaded(state: &mut PreferencesState, keymap: &Keymap, action: KeyAction) {
    if state.command_edit_loaded_for == Some(action) {
        return;
    }
    let labels = state
        .settings
        .keymap
        .override_chord_labels(action)
        .unwrap_or_else(|| keymap.chord_labels(action));
    state.command_chord_inputs =
        std::array::from_fn(|idx| labels.get(idx).cloned().unwrap_or_default());
    state.command_edit_loaded_for = Some(action);
    state.command_capture_slot = None;
    state.command_edit_error = None;
    state.command_edit_notice = None;
}

fn apply_command_editor(state: &mut PreferencesState, action: KeyAction) {
    let deduped = match parse_command_chord_inputs_for_editor(action, &state.command_chord_inputs) {
        Ok(chords) => chords,
        Err(message) => {
            state.command_edit_error = Some(message);
            return;
        }
    };
    if deduped.is_empty() {
        state.settings.keymap.disable_action(action);
    } else {
        state.settings.keymap.set_override_chords(action, deduped);
    }
    state.command_edit_loaded_for = None;
    state.command_capture_slot = None;
    state.command_edit_error = None;
    state.command_edit_notice = Some("キー割り当てを保存しました。".to_string());
}

fn parse_command_chord_inputs_for_editor(
    action: KeyAction,
    inputs: &[String; 3],
) -> Result<Vec<Chord>, String> {
    let mut deduped = Vec::new();
    for input in inputs
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
    {
        match parse_chord_for_action(action, &input) {
            Ok(Some(chord)) => {
                if !deduped.contains(&chord) {
                    deduped.push(chord);
                }
            }
            Ok(None) => {}
            Err(err) => {
                return Err(format!("{input}: {err}"));
            }
        }
    }
    Ok(deduped.into_iter().take(3).collect())
}

fn poll_command_chord_capture(
    ctx: &egui::Context,
    action: KeyAction,
    keyboard_capture_blocked: bool,
) -> Option<Result<String, String>> {
    if keyboard_capture_blocked {
        return None;
    }
    #[cfg(windows)]
    if crate::key_input::is_frame_active(ctx.viewport_id()) {
        let mut result = None;
        crate::key_input::consume_key_down(ctx.viewport_id(), false, |edge| {
            if is_win32_modifier_key(edge.virtual_key) {
                return false;
            }
            let Some(name) = KeyName::from_win32(edge.virtual_key, edge.scan_code, edge.extended)
            else {
                result = Some(Err(format!(
                    "このキーは割り当て対象外です: VK=0x{:02X}, scan=0x{:02X}",
                    edge.virtual_key, edge.scan_code
                )));
                return true;
            };
            if name == KeyName::Esc {
                result = Some(Err("キー入力待ちをキャンセルしました。".to_string()));
                return true;
            }
            let chord = Chord::new(edge.ctrl, edge.shift, edge.alt, name);
            let label = chord.display_name();
            result = Some(parse_chord_for_action(action, &label).map(|_| label));
            true
        });
        return result;
    }
    ctx.input_mut(|i| {
        let mut result = None;
        i.events.retain(|event| {
            if result.is_some() {
                return true;
            }
            let egui::Event::Key {
                key,
                pressed,
                repeat,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if !*pressed || *repeat {
                return true;
            }
            if *key == egui::Key::Escape {
                result = Some(Err("キー入力待ちをキャンセルしました。".to_string()));
                return false;
            }
            let Some(name) = KeyName::from_egui(*key) else {
                result = Some(Err(format!("このキーは割り当て対象外です: {key:?}")));
                return false;
            };
            let chord = Chord::new(modifiers.ctrl, modifiers.shift, modifiers.alt, name);
            let label = chord.display_name();
            result = Some(parse_chord_for_action(action, &label).map(|_| label));
            false
        });
        result
    })
}

#[cfg(windows)]
fn is_win32_modifier_key(virtual_key: u32) -> bool {
    matches!(virtual_key, 0x10 | 0x11 | 0x12 | 0xA0..=0xA5)
}

fn command_action_matches_filter(action: KeyAction, filter: &str) -> bool {
    operation_text_matches_filter(
        &compact_key_action_label(action),
        key_action_detail_label(action),
        key_action_context_label(action),
        filter,
    ) || operation_text_matches_filter(
        "",
        "",
        operation_keyboard_context_filter_label(operation_keyboard_context_filter_for_context(
            action.context(),
        )),
        filter,
    )
}

fn operation_text_matches_filter(
    label: &str,
    description: &str,
    context: &str,
    filter: &str,
) -> bool {
    let filter = filter.trim().to_ascii_lowercase();
    if filter.is_empty() {
        return true;
    }
    label.to_ascii_lowercase().contains(&filter)
        || description.to_ascii_lowercase().contains(&filter)
        || context.to_ascii_lowercase().contains(&filter)
}

fn command_key_labels_match_filter(labels: &[String], filter: &str) -> bool {
    let filter = filter.trim().to_ascii_lowercase();
    if filter.is_empty() {
        return true;
    }
    labels
        .iter()
        .any(|label| label.to_ascii_lowercase().contains(&filter))
}

fn conflicted_actions(conflicts: &[BindingConflict]) -> HashSet<KeyAction> {
    let mut actions = HashSet::new();
    for conflict in conflicts {
        actions.insert(conflict.action);
        if let Some(other) = conflict.other_action {
            actions.insert(other);
        }
    }
    actions
}

fn binding_conflict_kind_label(kind: BindingConflictKind) -> &'static str {
    match kind {
        BindingConflictKind::Hard => "同じ文脈",
        BindingConflictKind::ActiveOverlap => "同時有効",
        BindingConflictKind::TriggerMismatch => "種類違い",
        BindingConflictKind::Reserved => "固定キー",
    }
}

fn binding_conflict_kind_help(kind: BindingConflictKind) -> &'static str {
    match kind {
        BindingConflictKind::Hard => {
            "同じ文脈の操作に同じキーが割り当てられています。同時には使い分けできないため、処理順で先に判定された操作が優先されます。"
        }
        BindingConflictKind::ActiveOverlap => {
            "別の文脈の操作ですが、同じ画面で同時に有効になる可能性があります。必要に応じて片方を別キーに変更してください。"
        }
        BindingConflictKind::TriggerMismatch => {
            "同じキーが、押下・長押し・修飾キー長押しなど別の種類の入力に割り当てられています。意図しない反応になる場合があります。"
        }
        BindingConflictKind::Reserved => {
            "解除できない固定操作と同じキーへの割り当てです。競合をなくすには、割り当てた側を変更または解除してください。競合したまま使う場合、どちらが動くかは処理順で決まり、画面によって異なります。"
        }
    }
}

fn key_trigger_label(trigger: KeyTrigger) -> &'static str {
    match trigger {
        KeyTrigger::Press => "押下",
        KeyTrigger::ModifierHold => "修飾キー長押し",
        KeyTrigger::KeyHold => "キー長押し",
    }
}

pub(super) fn page_menu_layout(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "menu/layout", |ui, state| {
        ui.small("メニューバーの上位メニューと固定項目の表示順を変更します。登録済みお気に入り、タグ一覧、更新確認など状態で変わる項目は固定位置に残ります。");
        ui.small("設定の「常に最前面」は先頭固定です。表示・非表示を切り替えられます。");
        ui.add_space(8.0);

        let layout_snapshot = state.settings.menu_layout.clone();
        let top_order = menu_layout_top_order(&layout_snapshot);
        let hidden = menu_layout_hidden_set(&layout_snapshot);
        let mut edit: Option<MenuLayoutEdit> = None;

        ui.horizontal(|ui| {
            if ui.button("既定に戻す").clicked() {
                edit = Some(MenuLayoutEdit::Reset);
            }
            if ui.button("すべて表示").clicked() {
                edit = Some(MenuLayoutEdit::ShowAll);
            }
        });

        ui.add_space(8.0);

        for (top_index, &top) in top_order.iter().enumerate() {
            let command_order = menu_layout_command_order(&layout_snapshot, top);
            let visible_count = command_order
                .iter()
                .filter(|id| !hidden.contains(id))
                .count();
            let mut top_visible = visible_count > 0;

            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(top_index > 0, egui::Button::new("↑").small())
                    .on_hover_text("上へ")
                    .clicked()
                {
                    edit = Some(MenuLayoutEdit::MoveTop(top_index, -1));
                }
                if ui
                    .add_enabled(
                        top_index + 1 < top_order.len(),
                        egui::Button::new("↓").small(),
                    )
                    .on_hover_text("下へ")
                    .clicked()
                {
                    edit = Some(MenuLayoutEdit::MoveTop(top_index, 1));
                }
                if ui.checkbox(&mut top_visible, top.label()).changed() {
                    edit = Some(MenuLayoutEdit::SetTopVisible(top, top_visible));
                }
                ui.label(
                    egui::RichText::new(format!("{visible_count} / {}", command_order.len()))
                        .weak()
                        .size(11.0),
                );
            });

            // The view owner controls openness; egui only keeps rendering caches.
            let open = state
                .menu_expanded
                .get(&top)
                .copied()
                .unwrap_or(top_visible);
            let response = egui::CollapsingHeader::new(format!("{} の項目", top.label()))
                .id_salt(("menu_layout_top", top, state.right_panel_scroll_generation))
                .default_open(open)
                .open(Some(open))
                .show(ui, |ui| {
                    // The other three columns are the visibility checkbox and
                    // the two small arrows. Wrap item names in the remaining
                    // width instead of letting the longest name widen the table.
                    let column_spacing = 8.0;
                    let control_column_width = ui.spacing().interact_size.x;
                    let item_wrap_width =
                        (ui.available_width() - 3.0 * control_column_width - 3.0 * column_spacing)
                            .max(control_column_width);
                    egui::Grid::new(("menu_layout_commands", top))
                        .num_columns(4)
                        .spacing([column_spacing, 4.0])
                        .max_col_width(item_wrap_width)
                        .striped(true)
                        .show(ui, |ui| {
                            for (command_index, &command) in command_order.iter().enumerate() {
                                let mut command_visible = !hidden.contains(&command);
                                let can_hide = menu_command_can_be_hidden(command);
                                let checkbox = egui::Checkbox::new(&mut command_visible, "");
                                if ui
                                    .add_enabled(can_hide, checkbox)
                                    .on_hover_text(if can_hide {
                                        "表示"
                                    } else {
                                        "環境設定への入口なので非表示にできません"
                                    })
                                    .changed()
                                {
                                    edit = Some(MenuLayoutEdit::SetCommandVisible(
                                        command,
                                        command_visible,
                                    ));
                                }

                                let label = menu_command_spec(command)
                                    .map(|spec| spec.label)
                                    .unwrap_or(command.stable_name());
                                ui.label(label);

                                if ui
                                    .add_enabled(
                                        command_index > 0
                                            && command != MenuCommandId::SettingsAlwaysOnTop
                                            && !(top == TopMenuId::Settings && command_index == 1),
                                        egui::Button::new("↑").small(),
                                    )
                                    .on_hover_text("上へ")
                                    .clicked()
                                {
                                    edit =
                                        Some(MenuLayoutEdit::MoveCommand(top, command_index, -1));
                                }
                                if ui
                                    .add_enabled(
                                        command_index + 1 < command_order.len()
                                            && command != MenuCommandId::SettingsAlwaysOnTop,
                                        egui::Button::new("↓").small(),
                                    )
                                    .on_hover_text("下へ")
                                    .clicked()
                                {
                                    edit = Some(MenuLayoutEdit::MoveCommand(top, command_index, 1));
                                }
                                ui.end_row();
                            }
                        });
                });
            state
                .menu_expanded
                .insert(top, open ^ response.header_response.clicked());
            if response.header_response.clicked() {
                ui.ctx().request_repaint();
            }
        }

        if let Some(edit) = edit {
            apply_menu_layout_edit(&mut state.settings.menu_layout, edit);
        }
    });
}

pub(super) fn page_context_menu_layout(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "context-menu/layout", |ui, state| {
        draw_context_menu_layout_settings(
            ui,
            &mut state.settings.context_menu_layout,
            &mut state.context_menu_preview_scenario,
            &mut state.context_menu_expanded,
            state.right_panel_scroll_generation,
        );
    });
}

pub(super) fn draw_context_menu_layout_settings(
    ui: &mut egui::Ui,
    layout: &mut ContextMenuLayoutSettings,
    scenario: &mut ContextMenuPreviewScenario,
    expanded: &mut HashMap<ContextMenuParentId, bool>,
    view_generation: u64,
) {
    use egui::widget_style::CheckboxStyle;

    const ITEM_PREVIEW_WIDTH: f32 = 18.0;
    const ARROW_COLUMN_WIDTH: f32 = 32.0;
    const COLUMN_SPACING: f32 = 8.0;
    ui.small(
        "一覧とフルスクリーンで共用する mImageViewer 項目の表示と順序です。\
         その場面で利用できない項目は従来どおり省きます。",
    );
    ui.small("表示場面は確認用です。項目や区切り線の変更は、一覧とフルスクリーンの全場面へ共通に適用します。");
    ui.add_space(6.0);

    let scenario_label = ui.label("確認する表示場面");
    let scenario_combo = egui::ComboBox::from_id_salt("context_menu_preview_scenario")
        .width(ui.available_width())
        .truncate()
        .selected_text(scenario.label())
        .show_ui(ui, |ui| {
            for value in ContextMenuPreviewScenario::ALL {
                ui.selectable_value(scenario, *value, value.label());
            }
        });
    // The already-rendered normal combo owns this frame's first-line height.
    let first_line_height = scenario_combo.response.rect.height();
    scenario_combo
        .response
        .labelled_by(scenario_label.id)
        .on_hover_text(scenario.label());
    ui.small(scenario.condition_note());
    ui.small(
        "検索結果や閲覧履歴など、場面ごとに使える項目だけが実際の右クリックメニューへ出ます。",
    );
    ui.add_space(6.0);

    let snapshot = layout.clone();
    let preview = context_menu_layout_preview(*scenario, &snapshot);
    let mut edit = None;
    // Reserve the right-hand controls first. Item names and preview status use
    // the remaining width, rather than widening the table for the longest name.
    let button_font = egui::TextStyle::Button.resolve(ui.style());
    let separator_text_width = ["非表示（既定）", "非表示（先頭）", "項目が非表示", "対象外"]
        .into_iter()
        .map(|label| {
            ui.painter()
                .layout_no_wrap(label.to_owned(), button_font.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max);
    let separator_combo_width = (separator_text_width
        + 2.0 * ui.spacing().button_padding.x
        + ui.spacing().icon_width
        + ui.spacing().icon_spacing)
        .ceil();
    let reset_width = ui.spacing().interact_size.x;
    let separator_column_width = separator_combo_width + ui.spacing().item_spacing.x + reset_width;
    ui.horizontal_wrapped(|ui| {
        if ui.button("右クリック設定をすべて既定に戻す").clicked() {
            edit = Some(ContextMenuLayoutEdit::Reset);
        }
        if ui.button("右クリック項目をすべて表示").clicked() {
            edit = Some(ContextMenuLayoutEdit::ShowAll);
        }
        if ui.button("区切り線だけ既定に戻す").clicked() {
            edit = Some(ContextMenuLayoutEdit::ResetSeparators);
        }
    });

    for &parent in ContextMenuParentId::ALL {
        let order = snapshot.resolved_order(parent);
        ui.add_space(6.0);
        let open = expanded
            .get(&parent)
            .copied()
            .unwrap_or(parent == ContextMenuParentId::Root);
        let response = egui::CollapsingHeader::new(parent.label())
            .id_salt(("context_menu_layout_parent", parent, view_generation))
            .default_open(open)
            .open(Some(open))
            .show(ui, |ui| {
                let item_column_width = (ui.available_width()
                    - 2.0 * ARROW_COLUMN_WIDTH
                    - separator_column_width
                    - 3.0 * COLUMN_SPACING)
                    .max(ITEM_PREVIEW_WIDTH + ui.spacing().item_spacing.x + ui.spacing().icon_width);
                egui::Grid::new(("context_menu_layout_items", parent))
                    .num_columns(4)
                    .min_col_width(ARROW_COLUMN_WIDTH)
                    .spacing([COLUMN_SPACING, 4.0])
                    .max_col_width(item_column_width)
                    .striped(true)
                    .show(ui, |ui| {
                        let row_height = ui.spacing().interact_size.y;
                        ui.allocate_ui_with_layout(
                            egui::vec2(item_column_width, row_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(item_column_width);
                                ui.strong("表示・項目");
                            },
                        );
                        ui.label("\u{00a0}");
                        ui.label("\u{00a0}");
                        ui.strong("前の区切り線");
                        ui.end_row();
                        for (index, &item) in order.iter().enumerate() {
                            let mut visible = snapshot.is_visible(item);
                            let separator = snapshot.separator_before(item);
                            let preview_state = preview.state(item);
                            let available_scenario_labels = preview
                                .available_scenarios(item)
                                .iter()
                                .map(|candidate| candidate.label())
                                .collect::<Vec<_>>()
                                .join("、");
                            // Start at the Grid's content origin, so the recorded
                            // cell spans all wrapped content without a centered offset.
                            let changed = ui
                                .scope_builder(
                                    egui::UiBuilder::new()
                                        .layout(egui::Layout::left_to_right(egui::Align::Min)),
                                    |ui| {
                                        ui.set_width(item_column_width);
                                        let (preview_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(ITEM_PREVIEW_WIDTH, first_line_height),
                                            egui::Sense::hover(),
                                        );
                                        #[cfg(test)]
                                        ui.ctx().data_mut(|data| {
                                            data.insert_temp(
                                                egui::Id::unique(("context_menu_item_preview", item)),
                                                preview_rect,
                                            );
                                        });
                                        if matches!(
                                            preview_state,
                                            ContextMenuPreviewItemState::Available {
                                                separator_before: true
                                            }
                                        ) {
                                            ui.painter().hline(
                                                preview_rect.x_range(),
                                                preview_rect.center().y,
                                                ui.visuals().widgets.noninteractive.fg_stroke,
                                            );
                                        }
                                        ui.horizontal_wrapped(|ui| {
                                            ui.set_width(
                                                (item_column_width
                                                    - ITEM_PREVIEW_WIDTH
                                                    - ui.spacing().item_spacing.x)
                                                    .max(ui.spacing().icon_width),
                                            );
                                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                            // Preserve the Checkbox's ordinary font/line spacing;
                                            // only its first text row shares the controls' height.
                                            let mut item_text = egui::WidgetText::from(item.label())
                                                .into_galley(
                                                    ui,
                                                    Some(egui::TextWrapMode::Extend),
                                                    f32::INFINITY,
                                                    egui::TextStyle::Body,
                                                )
                                                .job
                                                .as_ref()
                                                .clone();
                                            item_text.first_row_min_height = first_line_height;
                                            // Measure the same icon/text layout as Checkbox, then
                                            // give it that Galley so wrapping and row count agree.
                                            // Mirrors `Checkbox::ui` in vendor/egui/src/widgets/checkbox.rs;
                                            // keep in step when that layout changes.
                                            let checkbox_id = ui.next_auto_id();
                                            let checkbox_style: CheckboxStyle =
                                                ui.widget_style(checkbox_id, &Default::default());
                                            let min_size = checkbox_style.atom_layout.min_size.max(
                                                egui::vec2(0.0, checkbox_style.checkbox_size),
                                            );
                                            let icon_size = egui::vec2(
                                                checkbox_style.checkbox_size,
                                                checkbox_style.checkbox_size.max(min_size.y),
                                            );
                                            let measured = checkbox_style
                                                .atom_layout
                                                .apply(egui::WidgetAtom::new((
                                                    egui::Atom::custom(
                                                        egui::IdSalt::new("checkbox_icon"),
                                                        icon_size,
                                                    ),
                                                    item_text,
                                                )))
                                                .min_size(min_size)
                                                .measure(ui, ui.available_size());
                                            let item_galley = measured
                                                .container
                                                .iter_texts()
                                                .next()
                                                .expect("the item Checkbox contains one text atom")
                                                .clone();
                                            let item_is_multiline = item_galley.rows.len() > 1;
                                            let checkbox = ui.checkbox(&mut visible, item_galley);
                                            let status = match preview_state {
                                                ContextMenuPreviewItemState::Unavailable => Some((
                                                    "対象外",
                                                    format!("{}はこの場面で対象外", item.label()),
                                                    format!(
                                                        "「{}」では使わない項目です。順序を変えても、この場面には追加されません。\n表示される確認場面：{}",
                                                        scenario.label(), available_scenario_labels
                                                    ),
                                                )),
                                                ContextMenuPreviewItemState::Hidden => Some((
                                                    "非表示中",
                                                    format!("{}は項目非表示中", item.label()),
                                                    format!(
                                                        "項目表示を ON にすると、次の確認場面に表示されます。\n{}",
                                                        available_scenario_labels
                                                    ),
                                                )),
                                                ContextMenuPreviewItemState::First => Some((
                                                    "先頭",
                                                    format!("{}はこの場面で先頭", item.label()),
                                                    "この場面では同じ階層の先頭にあるため、前に区切り線を表示できません。".to_owned(),
                                                )),
                                                ContextMenuPreviewItemState::Available { .. } => None,
                                            };
                                            if let Some((text, label, tooltip)) = status {
                                                let galley = egui::WidgetText::from(
                                                    egui::RichText::new(text).small().weak(),
                                                )
                                                .into_galley(
                                                    ui,
                                                    Some(egui::TextWrapMode::Extend),
                                                    f32::INFINITY,
                                                    egui::TextStyle::Small,
                                                );
                                                if item_is_multiline
                                                    || galley.size().x
                                                        > ui.available_size_before_wrap().x
                                                {
                                                    // Automatic wrapping carries the tall Checkbox's
                                                    // row height; end it explicitly for a natural-height note.
                                                    ui.end_row();
                                                }
                                                let status = ui.add(
                                                    egui::Label::new(galley)
                                                        .wrap_mode(egui::TextWrapMode::Extend),
                                                );
                                                status.widget_info(|| {
                                                    egui::WidgetInfo::labeled(
                                                        egui::Role::Label,
                                                        true,
                                                        &label,
                                                    )
                                                });
                                                status.on_hover_text(tooltip);
                                            }
                                            checkbox.changed()
                                        })
                                        .inner
                                    },
                                )
                                .inner;
                            if changed {
                                edit = Some(ContextMenuLayoutEdit::SetVisible(item, visible));
                            }
                            if order.len() > 1 {
                                // Center controls within the first text row, even when later rows grow.
                                let up_enabled = index > 0;
                                let up = context_menu_control_cell(
                                    ui,
                                    ARROW_COLUMN_WIDTH,
                                    first_line_height,
                                    |ui| {
                                        ui.add_enabled(
                                            up_enabled,
                                            egui::Button::new("↑").small().min_size(egui::vec2(
                                                ARROW_COLUMN_WIDTH,
                                                row_height,
                                            )),
                                        )
                                    },
                                )
                                .inner
                                .on_hover_text("上へ");
                                up.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        up_enabled,
                                        format!("{}を上へ", item.label()),
                                    )
                                });
                                if up.clicked() {
                                    edit = Some(ContextMenuLayoutEdit::Move(parent, index, -1));
                                }
                                let down_enabled = index + 1 < order.len();
                                let down = context_menu_control_cell(
                                    ui,
                                    ARROW_COLUMN_WIDTH,
                                    first_line_height,
                                    |ui| {
                                        ui.add_enabled(
                                            down_enabled,
                                            egui::Button::new("↓").small().min_size(egui::vec2(
                                                ARROW_COLUMN_WIDTH,
                                                row_height,
                                            )),
                                        )
                                    },
                                )
                                .inner
                                .on_hover_text("下へ");
                                down.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        down_enabled,
                                        format!("{}を下へ", item.label()),
                                    )
                                });
                                if down.clicked() {
                                    edit = Some(ContextMenuLayoutEdit::Move(parent, index, 1));
                                }
                            } else {
                                ui.label("\u{00a0}");
                                ui.label("\u{00a0}");
                            }
                            context_menu_control_cell(
                                ui,
                                separator_column_width,
                                first_line_height,
                                |ui| {
                                    ui.set_width(separator_column_width);
                                    let explicit = separator != ContextMenuSeparatorBefore::Inherit;
                                    match preview_state {
                                        ContextMenuPreviewItemState::Available { separator_before } => {
                                            let selected = if explicit {
                                                context_menu_separator_bool_label(separator_before)
                                                    .to_string()
                                            } else {
                                                format!(
                                                    "{}（既定）",
                                                    context_menu_separator_bool_label(separator_before)
                                                )
                                            };
                                            let mut chosen = None;
                                            let combo = egui::ComboBox::from_id_salt((
                                                "context_menu_separator_before",
                                                parent,
                                                item,
                                            ))
                                            .width(separator_combo_width)
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selected_text(selected)
                                            .show_ui(ui, |ui| {
                                                if ui
                                                    .selectable_label(!separator_before, "非表示")
                                                    .clicked()
                                                {
                                                    chosen = Some(ContextMenuSeparatorBefore::Absent);
                                                }
                                                if ui
                                                    .selectable_label(separator_before, "表示")
                                                    .clicked()
                                                {
                                                    chosen = Some(ContextMenuSeparatorBefore::Present);
                                                }
                                            });
                                            combo.response.widget_info(|| {
                                                egui::WidgetInfo::labeled(
                                                    egui::Role::ComboBox,
                                                    true,
                                                    format!("{}の前の区切り線", item.label()),
                                                )
                                            });
                                            combo.response.on_hover_text(
                                                "主表示は選択した場面で実際に描かれる線です。変更は全場面へ共通に適用します。",
                                            );
                                            if let Some(chosen) = chosen {
                                                edit = Some(ContextMenuLayoutEdit::SetSeparatorBefore(
                                                    item, chosen,
                                                ));
                                            }
                                        }
                                        ContextMenuPreviewItemState::First => {
                                            let response = ui
                                                .add_enabled(
                                                    false,
                                                    egui::Button::new("非表示（先頭）"),
                                                );
                                            response.widget_info(|| {
                                                egui::WidgetInfo::labeled(
                                                    egui::Role::Button,
                                                    false,
                                                    format!(
                                                        "{}の前の区切り線（先頭のため非表示）",
                                                        item.label()
                                                    ),
                                                )
                                            });
                                            response.on_disabled_hover_text(
                                                    "この場面では先頭項目なので、前に線を表示できません。",
                                                );
                                        }
                                        ContextMenuPreviewItemState::Hidden => {
                                            let response = ui.add_enabled(
                                                false,
                                                egui::Button::new("項目が非表示"),
                                            );
                                            response.widget_info(|| {
                                                egui::WidgetInfo::labeled(
                                                    egui::Role::Button,
                                                    false,
                                                    format!(
                                                        "{}の前の区切り線（項目が非表示）",
                                                        item.label()
                                                    ),
                                                )
                                            });
                                            response.on_disabled_hover_text(format!(
                                                "項目表示を ON にすると、次の確認場面に表示されます。\n{}",
                                                available_scenario_labels
                                            ));
                                        }
                                        ContextMenuPreviewItemState::Unavailable => {
                                            let response =
                                                ui.add_enabled(false, egui::Button::new("対象外"));
                                            response.widget_info(|| {
                                                egui::WidgetInfo::labeled(
                                                    egui::Role::Button,
                                                    false,
                                                    format!(
                                                        "{}の前の区切り線（この場面では対象外）",
                                                        item.label()
                                                    ),
                                                )
                                            });
                                            response.on_disabled_hover_text(format!(
                                                    "「{}」では使わない項目です。\n表示される確認場面：{}",
                                                    scenario.label(), available_scenario_labels
                                                ));
                                        }
                                    }
                                    if explicit {
                                        let reset = ui
                                            .add(
                                                egui::Button::new("↶")
                                                    .small()
                                                    .min_size(egui::vec2(reset_width, row_height)),
                                            )
                                            .on_hover_text("この項目の区切り線を既定に戻す");
                                        reset.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::Role::Button,
                                                true,
                                                format!(
                                                    "{}の区切り線を既定に戻す",
                                                    item.label()
                                                ),
                                            )
                                        });
                                        if reset.clicked() {
                                            edit = Some(ContextMenuLayoutEdit::SetSeparatorBefore(
                                                item,
                                                ContextMenuSeparatorBefore::Inherit,
                                            ));
                                        }
                                    }
                                },
                            );
                            ui.end_row();
                        }
                    });
            });
        expanded.insert(parent, open ^ response.header_response.clicked());
        if response.header_response.clicked() {
            ui.ctx().request_repaint();
        }
    }
    ui.small(
        "外部ツール、関連付けアプリ、そのサブメニューと Windows のメニューは固定枠です。\
         表示位置と内部の並び順は変更しません。",
    );

    if let Some(edit) = edit {
        apply_context_menu_layout_edit(layout, edit);
    }
}

// Only single-line controls use this frame. Use the same Grid content origin as
// the growable item cell; the raw cursor is outside the cell margin in egui 0.38.
fn context_menu_control_cell<R>(
    ui: &mut egui::Ui,
    width: f32,
    first_line_height: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let rect = egui::Rect::from_min_size(
        ui.available_rect_before_wrap().min,
        egui::vec2(width, first_line_height),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        add_contents,
    )
}

fn context_menu_separator_bool_label(present: bool) -> &'static str {
    if present { "表示" } else { "非表示" }
}

enum MenuLayoutEdit {
    Reset,
    ShowAll,
    MoveTop(usize, i32),
    SetTopVisible(TopMenuId, bool),
    MoveCommand(TopMenuId, usize, i32),
    SetCommandVisible(MenuCommandId, bool),
}

#[cfg(test)]
#[test]
fn ask_ai_preferences_menu_customization_lists_reorders_and_hides_command() {
    let mut layout = MenuLayoutSettings::default();
    let command = MenuCommandId::HelpAskAi;
    let order = menu_layout_command_order(&layout, TopMenuId::Help);
    let index = order.iter().position(|id| *id == command).unwrap();
    assert_eq!(order[index - 2], MenuCommandId::HelpOpenManual);
    assert_eq!(order[index - 1], MenuCommandId::HelpAskManual);
    apply_menu_layout_edit(
        &mut layout,
        MenuLayoutEdit::MoveCommand(TopMenuId::Help, index, -1),
    );
    assert_eq!(
        menu_layout_command_order(&layout, TopMenuId::Help)[index - 1],
        command
    );
    apply_menu_layout_edit(
        &mut layout,
        MenuLayoutEdit::SetCommandVisible(command, false),
    );
    assert!(menu_layout_hidden_set(&layout).contains(&command));
    apply_menu_layout_edit(
        &mut layout,
        MenuLayoutEdit::SetCommandVisible(command, true),
    );
    assert!(!menu_layout_hidden_set(&layout).contains(&command));
}

fn apply_menu_layout_edit(layout: &mut MenuLayoutSettings, edit: MenuLayoutEdit) {
    match edit {
        MenuLayoutEdit::Reset => {
            *layout = MenuLayoutSettings::default();
        }
        MenuLayoutEdit::ShowAll => {
            layout.hidden_commands.clear();
        }
        MenuLayoutEdit::MoveTop(index, delta) => {
            let mut order = menu_layout_top_order(layout);
            if move_index(&mut order, index, delta) {
                write_menu_layout_top_order(layout, &order);
            }
        }
        MenuLayoutEdit::SetTopVisible(top, visible) => {
            let mut hidden = menu_layout_hidden_set(layout);
            for spec in menu_commands_for_parent(top) {
                if visible {
                    hidden.remove(&spec.id);
                } else if menu_command_can_be_hidden(spec.id) {
                    hidden.insert(spec.id);
                }
            }
            write_menu_layout_hidden(layout, &hidden);
        }
        MenuLayoutEdit::MoveCommand(parent, index, delta) => {
            let mut order = menu_layout_command_order(layout, parent);
            let target = index as i32 + delta;
            let crosses_pinned = parent == TopMenuId::Settings && (index == 0 || target == 0);
            if !crosses_pinned && move_index(&mut order, index, delta) {
                write_menu_layout_command_order(layout, parent, &order);
            }
        }
        MenuLayoutEdit::SetCommandVisible(command, visible) => {
            let mut hidden = menu_layout_hidden_set(layout);
            if visible {
                hidden.remove(&command);
            } else if menu_command_can_be_hidden(command) {
                hidden.insert(command);
            }
            write_menu_layout_hidden(layout, &hidden);
        }
    }
}

#[cfg(test)]
#[test]
fn always_on_top_menu_editor_keeps_fixed_slot_and_allows_visibility_change() {
    let mut layout = MenuLayoutSettings::default();
    let original = menu_layout_command_order(&layout, TopMenuId::Settings);
    assert_eq!(original[0], MenuCommandId::SettingsAlwaysOnTop);

    apply_menu_layout_edit(
        &mut layout,
        MenuLayoutEdit::MoveCommand(TopMenuId::Settings, 0, 1),
    );
    apply_menu_layout_edit(
        &mut layout,
        MenuLayoutEdit::MoveCommand(TopMenuId::Settings, 1, -1),
    );
    assert_eq!(
        menu_layout_command_order(&layout, TopMenuId::Settings),
        original
    );

    apply_menu_layout_edit(
        &mut layout,
        MenuLayoutEdit::SetCommandVisible(MenuCommandId::SettingsAlwaysOnTop, false),
    );
    assert!(menu_layout_hidden_set(&layout).contains(&MenuCommandId::SettingsAlwaysOnTop));
    apply_menu_layout_edit(
        &mut layout,
        MenuLayoutEdit::SetCommandVisible(MenuCommandId::SettingsAlwaysOnTop, true),
    );
    assert!(!menu_layout_hidden_set(&layout).contains(&MenuCommandId::SettingsAlwaysOnTop));
}

fn move_index<T>(items: &mut [T], index: usize, delta: i32) -> bool {
    let Some(target) = (index as i32).checked_add(delta) else {
        return false;
    };
    if target < 0 || target as usize >= items.len() {
        return false;
    }
    items.swap(index, target as usize);
    true
}

fn menu_layout_top_order(layout: &MenuLayoutSettings) -> Vec<TopMenuId> {
    let mut out = Vec::with_capacity(TopMenuId::ALL.len());
    for name in &layout.top_menu_order {
        if let Some(id) = TopMenuId::parse_stable_name(name)
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    for &id in TopMenuId::ALL {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn write_menu_layout_top_order(layout: &mut MenuLayoutSettings, order: &[TopMenuId]) {
    layout.top_menu_order = order
        .iter()
        .map(|id| id.stable_name().to_string())
        .collect();
}

fn menu_layout_command_order(layout: &MenuLayoutSettings, parent: TopMenuId) -> Vec<MenuCommandId> {
    let mut out = Vec::new();
    for order in &layout.command_order {
        if TopMenuId::parse_stable_name(&order.parent) != Some(parent) {
            continue;
        }
        for name in &order.commands {
            let Some(id) = MenuCommandId::parse_stable_name(name) else {
                continue;
            };
            if out.contains(&id) {
                continue;
            }
            if menu_command_spec(id).is_some_and(|spec| spec.parent == parent) {
                out.push(id);
            }
        }
    }
    for spec in menu_commands_for_parent(parent) {
        if !out.contains(&spec.id) {
            out.push(spec.id);
        }
    }
    pin_settings_always_on_top_command(parent, &mut out);
    out
}

fn write_menu_layout_command_order(
    layout: &mut MenuLayoutSettings,
    parent: TopMenuId,
    order: &[MenuCommandId],
) {
    layout
        .command_order
        .retain(|entry| TopMenuId::parse_stable_name(&entry.parent) != Some(parent));
    layout.command_order.push(MenuCommandOrderSettings {
        parent: parent.stable_name().to_string(),
        commands: order
            .iter()
            .map(|id| id.stable_name().to_string())
            .collect(),
    });
}

fn menu_layout_hidden_set(layout: &MenuLayoutSettings) -> BTreeSet<MenuCommandId> {
    layout
        .hidden_commands
        .iter()
        .filter_map(|name| MenuCommandId::parse_stable_name(name))
        .filter(|id| menu_command_can_be_hidden(*id))
        .collect()
}

fn write_menu_layout_hidden(layout: &mut MenuLayoutSettings, hidden: &BTreeSet<MenuCommandId>) {
    layout.hidden_commands = MenuCommandId::ALL
        .iter()
        .copied()
        .filter(|id| menu_command_can_be_hidden(*id))
        .filter(|id| hidden.contains(id))
        .map(|id| id.stable_name().to_string())
        .collect();
}

fn right_drag_mode_combo(
    ui: &mut egui::Ui,
    settings: &mut RingShortcutSettings,
    context: RightDragContext,
) {
    let mut mode = settings.right_drag_mode(context);
    if context.ring_context().is_none() && mode == RightDragMode::RingShortcut {
        mode = RightDragMode::Disabled;
    }
    let response = egui::ComboBox::from_id_salt(("right_drag_mode", context))
        .width(220.0)
        .selected_text(mode.label())
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut mode,
                RightDragMode::Disabled,
                RightDragMode::Disabled.label(),
            );
            if context.ring_context().is_some() {
                ui.selectable_value(
                    &mut mode,
                    RightDragMode::RingShortcut,
                    RightDragMode::RingShortcut.label(),
                );
            } else {
                ui.add_enabled(false, egui::Label::new(RightDragMode::RingShortcut.label()))
                    .on_hover_text(
                        "編集モードのリング割り当ては未対応です。ジェスチャを使ってください。",
                    );
            }
            ui.selectable_value(
                &mut mode,
                RightDragMode::MouseGesture,
                RightDragMode::MouseGesture.label(),
            );
        })
        .response;
    crate::ui_helpers::set_accessibility_label_with(&response, || {
        format!("{} / 右ドラッグ", context.label())
    });
    settings.set_right_drag_mode(context, mode);
}

fn viewer_short_right_click_combo(
    ui: &mut egui::Ui,
    settings: &mut RingShortcutSettings,
    context: RightDragContext,
) {
    let Some(mut action) = settings.viewer_short_right_click_action(context) else {
        return;
    };
    let response = egui::ComboBox::from_id_salt(("viewer_short_right_click", context))
        .width(230.0)
        .selected_text(action.label())
        .show_ui(ui, |ui| {
            for candidate in [
                ViewerShortRightClickAction::CloseFullscreen,
                ViewerShortRightClickAction::None,
                ViewerShortRightClickAction::ContextMenu,
            ] {
                let label = candidate.label();
                ui.selectable_value(&mut action, candidate, label);
            }
        })
        .response;
    crate::ui_helpers::set_accessibility_label_with(&response, || {
        format!("{} / 右クリック短押し", context.label())
    });
    settings.set_viewer_short_right_click_action(context, action);
}
fn mouse_button_context_editor(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RingShortcutContext,
) {
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(context.label()).strong());
        if ui.button("既定に戻す").clicked() {
            state
                .settings
                .ring_shortcuts
                .reset_mouse_button_profile(context);
        }
    });

    state
        .settings
        .ring_shortcuts
        .mouse_button_profile_mut(context)
        .sanitize(context);
    egui::Grid::new(("mouse_button_bindings", context))
        .num_columns(3)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            mouse_button_row(ui, state, context, MouseButtonSlot::Back);
            mouse_button_row(ui, state, context, MouseButtonSlot::Forward);
            mouse_button_row(ui, state, context, MouseButtonSlot::Middle);
        });
}

fn mouse_button_row(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RingShortcutContext,
    slot: MouseButtonSlot,
) {
    let action = state
        .settings
        .ring_shortcuts
        .mouse_button_profile(context)
        .action(slot);
    if ui.small_button("編集").clicked() {
        open_operation_assignment_editor(
            state,
            OperationAssignmentTarget::MouseButton { context, slot },
            OperationAssignmentTab::MouseButtons,
        );
    }
    ui.label(slot.label());
    let effective = effective_mouse_button_action(&action, context);
    ui.label(effective.label_for_context(context))
        .on_hover_text(ring_action_detail_label(&effective, context));
    ui.end_row();
}

fn mouse_button_assignment_editor(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RingShortcutContext,
    slot: MouseButtonSlot,
) {
    let mut close_requested = false;
    ui.group(|ui| {
        let assignment_label = ui
            .label(egui::RichText::new(format!("{} / {}", context.label(), slot.label())).strong());
        ui.small("なしを選ぶとこのボタン単体では何もしません。");
        ui.add_space(6.0);

        let available = RingActionId::available_for_mouse_button_context(context);
        let profile = state
            .settings
            .ring_shortcuts
            .mouse_button_profile_mut(context);
        profile.sanitize(context);
        let value = match slot {
            MouseButtonSlot::Back => &mut profile.back,
            MouseButtonSlot::Forward => &mut profile.forward,
            MouseButtonSlot::Middle => &mut profile.middle,
        };
        let selected_text = effective_mouse_button_action(value, context)
            .label_for_context(context)
            .to_owned();
        egui::ComboBox::from_id_salt(("mouse_button_assignment_editor", context, slot))
            .width(300.0)
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                for action in &available {
                    ui.selectable_value(value, action.clone(), action.label_for_context(context))
                        .on_hover_text(ring_action_detail_label(action, context));
                }
            })
            .response
            .labelled_by(assignment_label.id);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("割り当て解除").clicked() {
                *value = RingActionId::None;
            }
            if ui.button("閉じる").clicked() {
                close_requested = true;
            }
        });
    });
    if close_requested {
        close_assignment_editors(state);
    }
}

fn mouse_gesture_context_editor(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RightDragContext,
) {
    let mut open_recorder = false;
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(context.label()).strong());
        if ui.button("ジェスチャを追加").clicked() {
            open_recorder = true;
        }
        if ui.button("既定に戻す").clicked() {
            state
                .settings
                .ring_shortcuts
                .reset_mouse_gesture_profile(context);
            state
                .operation_mouse_gesture_inputs
                .retain(|(ctx, _), _| *ctx != context);
        }
    });

    let action_context = context.gesture_action_context();
    let rows = {
        let profile = state
            .settings
            .ring_shortcuts
            .mouse_gesture_profile_mut(context);
        profile.sanitize(context);
        profile.bindings.clone()
    };
    state
        .operation_mouse_gesture_inputs
        .retain(|(ctx, idx), _| *ctx != context || *idx < rows.len());

    egui::Grid::new(("mouse_gesture_bindings", context))
        .num_columns(4)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label(egui::RichText::new("編集").strong());
            ui.label(egui::RichText::new("ジェスチャ").strong());
            ui.label(egui::RichText::new("操作").strong());
            ui.label("");
            ui.end_row();

            for (idx, binding) in rows.iter().enumerate() {
                if ui.small_button("編集").clicked() {
                    open_operation_assignment_editor(
                        state,
                        OperationAssignmentTarget::MouseGesture {
                            context,
                            index: idx,
                        },
                        OperationAssignmentTab::MouseGesture,
                    );
                }
                ui.monospace(format_mouse_gesture_pattern(&binding.pattern));
                ui.label(binding.action.label_for_context(action_context))
                    .on_hover_text(ring_action_detail_label(&binding.action, action_context));
                ui.label(egui::RichText::new("再記録は編集から").size(11.0).weak());
                ui.end_row();
            }
        });

    let profile = state.settings.ring_shortcuts.mouse_gesture_profile(context);
    let mut seen = BTreeSet::new();
    let mut duplicates = Vec::new();
    for binding in &profile.bindings {
        let label = format_mouse_gesture_pattern(&binding.pattern);
        if !seen.insert(label.clone()) {
            duplicates.push(label);
        }
    }
    if !duplicates.is_empty() {
        duplicates.sort();
        duplicates.dedup();
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("同じジェスチャが重複しています: {}", duplicates.join(" / ")),
        );
    }
    if profile.bindings.is_empty() {
        ui.small("登録済みジェスチャはありません。右ドラッグ mode をマウスジェスチャにしても、この文脈では何も実行しません。");
    }

    if open_recorder {
        let action = RingActionId::available_for_right_drag_context(context)
            .into_iter()
            .find(|action| *action != RingActionId::None)
            .unwrap_or(RingActionId::None);
        state.operation_mouse_gesture_recorder = Some(OperationMouseGestureRecorder {
            context,
            action,
            replace_index: None,
            pattern: Vec::new(),
            points: Vec::new(),
            recording: false,
            error: None,
        });
    }
}

fn mouse_gesture_assignment_editor(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RightDragContext,
    index: usize,
) {
    let action_context = context.gesture_action_context();
    let Some(binding) = state
        .settings
        .ring_shortcuts
        .mouse_gesture_profile(context)
        .bindings
        .get(index)
        .cloned()
    else {
        ui.small("このジェスチャは削除済みです。");
        if ui.button("閉じる").clicked() {
            close_assignment_editors(state);
        }
        return;
    };

    let mut action = binding.action.clone();
    let mut close_requested = false;
    let mut delete_requested = false;
    let mut rerecord_requested = false;
    ui.group(|ui| {
        let assignment_label = ui.label(
            egui::RichText::new(format!(
                "{} / {}",
                context.label(),
                format_mouse_gesture_pattern(&binding.pattern)
            ))
            .strong(),
        );
        ui.small("操作を変更するか、実際の右ドラッグでジェスチャを再記録します。");
        ui.add_space(6.0);

        egui::ComboBox::from_id_salt(("mouse_gesture_assignment_editor", context, index))
            .width(300.0)
            .selected_text(action.label_for_context(action_context))
            .show_ui(ui, |ui| {
                for candidate in RingActionId::available_for_right_drag_context(context) {
                    ui.selectable_value(
                        &mut action,
                        candidate.clone(),
                        candidate.label_for_context(action_context),
                    )
                    .on_hover_text(ring_action_detail_label(&candidate, action_context));
                }
            })
            .response
            .labelled_by(assignment_label.id);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("再記録").clicked() {
                rerecord_requested = true;
            }
            if ui.button("削除").clicked() {
                delete_requested = true;
            }
            if ui.button("閉じる").clicked() {
                close_requested = true;
            }
        });
    });

    if action != binding.action
        && let Some(slot) = state
            .settings
            .ring_shortcuts
            .mouse_gesture_profile_mut(context)
            .bindings
            .get_mut(index)
    {
        slot.action = action.clone();
    }
    if rerecord_requested {
        state.operation_mouse_gesture_recorder = Some(OperationMouseGestureRecorder {
            context,
            action: action.clone(),
            replace_index: Some(index),
            pattern: Vec::new(),
            points: Vec::new(),
            recording: false,
            error: None,
        });
    }
    if delete_requested {
        if index
            < state
                .settings
                .ring_shortcuts
                .mouse_gesture_profile(context)
                .bindings
                .len()
        {
            state
                .settings
                .ring_shortcuts
                .mouse_gesture_profile_mut(context)
                .bindings
                .remove(index);
        }
        state
            .operation_mouse_gesture_inputs
            .retain(|(ctx, _), _| *ctx != context);
        close_assignment_editors(state);
    } else if close_requested {
        close_assignment_editors(state);
    }
}

fn ring_action_slot_editor(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RingShortcutContext,
    action: RingActionId,
) {
    ui.label(egui::RichText::new("リング / X+方向").strong());
    ui.small("チェックした方向にこの操作を割り当てます。既に別の操作が入っている方向をチェックすると置き換えます。");
    ui.add_space(6.0);

    let profile = state.settings.ring_shortcuts.profile_mut(context);
    profile.sanitize(context);
    egui::Grid::new(("ring_action_slot_editor", context, action.as_str()))
        .num_columns(4)
        .spacing([8.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            for &direction in RingDirection::all() {
                let idx = direction.slot_index();
                let current = profile
                    .slots
                    .get(idx)
                    .cloned()
                    .unwrap_or(RingActionId::None);
                let mut checked = current == action;
                if ui.checkbox(&mut checked, direction.label()).changed() {
                    profile.slots[idx] = if checked {
                        action.clone()
                    } else {
                        RingActionId::None
                    };
                }
                ui.label(current.label_for_context(context))
                    .on_hover_text(current.as_str());
                if idx % 2 == 1 {
                    ui.end_row();
                }
            }
        });
}

fn ring_action_mouse_button_editor(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RingShortcutContext,
    action: RingActionId,
) {
    ui.label(egui::RichText::new("マウスボタン").strong());
    ui.small(
        "物理ボタンへこの操作を割り当てます。チェックを外すと、そのボタンは未割り当てになります。",
    );
    ui.add_space(6.0);

    if !action.is_available_for_mouse_button_assignment(context) {
        ui.small("この操作はこの画面のマウスボタンには割り当てられません。");
        return;
    }

    let profile = state
        .settings
        .ring_shortcuts
        .mouse_button_profile_mut(context);
    let mut back = profile.back == action;
    if ui.checkbox(&mut back, "戻るボタン").changed() {
        profile.back = if back {
            action.clone()
        } else {
            RingActionId::None
        };
    }
    let mut forward = profile.forward == action;
    if ui.checkbox(&mut forward, "進むボタン").changed() {
        profile.forward = if forward {
            action.clone()
        } else {
            RingActionId::None
        };
    }
    let mut middle = profile.middle == action;
    if ui.checkbox(&mut middle, "ホイールクリック").changed() {
        profile.middle = if middle { action } else { RingActionId::None };
    }
}

fn ring_action_mouse_gesture_editor(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RightDragContext,
    action: RingActionId,
) {
    ui.label(egui::RichText::new("マウスジェスチャ").strong());
    ui.small(
        "この操作へ登録済みのジェスチャだけを表示します。追加は実際に右ドラッグして記録します。",
    );
    ui.add_space(6.0);

    if ui.button("ジェスチャを追加").clicked() {
        state.operation_mouse_gesture_recorder = Some(OperationMouseGestureRecorder {
            context,
            action: action.clone(),
            replace_index: None,
            pattern: Vec::new(),
            points: Vec::new(),
            recording: false,
            error: None,
        });
    }

    let profile = state
        .settings
        .ring_shortcuts
        .mouse_gesture_profile_mut(context);
    profile.sanitize(context);
    let mut remove_idx = None;
    egui::Grid::new(("ring_action_mouse_gesture_editor", context, action.as_str()))
        .num_columns(3)
        .spacing([8.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            ui.strong("ジェスチャ");
            ui.strong("操作");
            ui.label("");
            ui.end_row();
            for (idx, binding) in profile.bindings.iter().enumerate() {
                if binding.action != action {
                    continue;
                }
                ui.monospace(format_mouse_gesture_pattern(&binding.pattern));
                ui.label(
                    binding
                        .action
                        .label_for_context(context.gesture_action_context()),
                );
                if ui.small_button("削除").clicked() {
                    remove_idx = Some(idx);
                }
                ui.end_row();
            }
        });
    if let Some(idx) = remove_idx {
        profile.bindings.remove(idx);
        state
            .operation_mouse_gesture_inputs
            .retain(|(ctx, _), _| *ctx != context);
    }
    if !profile
        .bindings
        .iter()
        .any(|binding| binding.action == action)
    {
        ui.small("この操作へ登録済みのジェスチャはありません。");
    }
}

fn ring_slot_assignment_editor(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    context: RingShortcutContext,
    direction: RingDirection,
) {
    let mut close_requested = false;
    ui.group(|ui| {
        let assignment_label = ui.label(
            egui::RichText::new(format!("X+{} / {}", direction.label(), context.label()))
                .strong(),
        );
        ui.small("この方向に割り当てる操作を選びます。右ドラッグをリングショートカットにしている文脈では、同じ方向の右ドラッグにも使われます。");
        ui.add_space(6.0);

        let available = RingActionId::available_for_context(context);
        let profile = state.settings.ring_shortcuts.profile_mut(context);
        profile.sanitize(context);
        let idx = direction.slot_index();
        egui::ComboBox::from_id_salt(("ring_slot_assignment_editor", context, direction))
            .width(280.0)
            .selected_text(profile.slots[idx].label_for_context(context))
            .show_ui(ui, |ui| {
                for action in &available {
                    ui.selectable_value(
                        &mut profile.slots[idx],
                        action.clone(),
                        action.label_for_context(context),
                    )
                    .on_hover_text(ring_action_detail_label(action, context));
                }
            }).response.labelled_by(assignment_label.id);
        ui.add_space(8.0);
        if ui.button("閉じる").clicked() {
            close_requested = true;
        }
    });
    if close_requested {
        close_assignment_editors(state);
    }
}

fn gamepad_layout_preview(ui: &mut egui::Ui, context: RingShortcutContext) {
    ui.group(|ui| {
        ui.label(egui::RichText::new("ゲームパッド固定ボタン").strong());
        ui.small("固定ボタンは既定動作で使い、下の X+方向リングだけ編集できます。");
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                gamepad_fixed_button_label(
                    ui,
                    "LT",
                    gamepad_left_trigger_label(context),
                    gamepad_trigger_tooltip(context, false),
                );
                gamepad_fixed_button_label(
                    ui,
                    "LB",
                    "前フォルダ",
                    "前のフォルダへ移動します。",
                );
                ui.add_space(4.0);
                ui.label(egui::RichText::new("方向 / 左スティック").strong().size(11.0));
                gamepad_dpad_preview(ui, context);
            });

            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    gamepad_fixed_button_label(
                        ui,
                        "Select",
                        gamepad_select_label(context),
                        gamepad_select_tooltip(context),
                    );
                    gamepad_fixed_button_label(
                        ui,
                        "Start",
                        "お気に入り",
                        "お気に入りの移動パネルを開きます。",
                    );
                });
                ui.add_space(8.0);
                ui.add_sized(
                    [204.0, 88.0],
                    egui::Label::new(
                        egui::RichText::new("X 単体\nピッカーパネル\n\nX+方向は下のリング設定")
                            .size(11.0),
                    )
                    .wrap()
                    .selectable(false),
                )
                .on_hover_text("X を方向入力なしで離すとピッカーパネルを開きます。X+方向リングは下の 8 方向スロットで編集します。");
            });

            ui.add_space(16.0);
            ui.vertical(|ui| {
                gamepad_fixed_button_label(
                    ui,
                    "RT",
                    gamepad_right_trigger_label(context),
                    gamepad_trigger_tooltip(context, true),
                );
                gamepad_fixed_button_label(
                    ui,
                    "RB",
                    "次フォルダ",
                    "次のフォルダへ移動します。",
                );
                ui.add_space(4.0);
                egui::Grid::new(("gamepad_face_buttons", context))
                    .num_columns(3)
                    .spacing([4.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("");
                        gamepad_fixed_button_label(
                            ui,
                            "Y",
                            gamepad_y_label(context),
                            gamepad_y_tooltip(context),
                        );
                        ui.end_row();
                        gamepad_fixed_button_label(
                            ui,
                            "X",
                            "ピッカー",
                            "X 単体でピッカーパネルを開きます。X を押しながら方向入力すると、下の X+方向リングを実行します。",
                        );
                        gamepad_fixed_button_label(
                            ui,
                            "B",
                            gamepad_b_label(context),
                            gamepad_b_tooltip(context),
                        );
                        gamepad_fixed_button_label(
                            ui,
                            "A",
                            gamepad_a_label(context),
                            gamepad_a_tooltip(context),
                        );
                        ui.end_row();
                    });
                ui.add_space(4.0);
                gamepad_button_label(
                    ui,
                    "右スティック",
                    "ズーム",
                    gamepad_right_stick_tooltip(context),
                );
            });
        });
    });
}

fn gamepad_fixed_button_label(ui: &mut egui::Ui, button: &str, default_label: &str, tooltip: &str) {
    let hover = format!("{tooltip}\n\n既定: {default_label}");
    gamepad_button_label(ui, button, default_label, &hover);
}

fn gamepad_button_label(ui: &mut egui::Ui, button: &str, label: &str, tooltip: &str) {
    let text = format!("{button}\n{label}");
    ui.add_sized(
        [84.0, 40.0],
        egui::Label::new(egui::RichText::new(text).size(11.0))
            .wrap()
            .selectable(false),
    )
    .on_hover_text(tooltip);
}

fn gamepad_dpad_preview(ui: &mut egui::Ui, context: RingShortcutContext) {
    egui::Grid::new(("gamepad_dpad_preview", context))
        .num_columns(3)
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            ui.label("");
            gamepad_button_label(ui, "↑", "上", gamepad_direction_tooltip(context, "上"));
            ui.end_row();
            gamepad_button_label(ui, "←", "左", gamepad_direction_tooltip(context, "左"));
            ui.label(egui::RichText::new("移動").size(11.0).weak());
            gamepad_button_label(ui, "→", "右", gamepad_direction_tooltip(context, "右"));
            ui.end_row();
            ui.label("");
            gamepad_button_label(ui, "↓", "下", gamepad_direction_tooltip(context, "下"));
            ui.end_row();
        });
}

fn gamepad_ring_preview(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    profile: &crate::ring_shortcut::RingShortcutProfile,
    context: RingShortcutContext,
) {
    egui::Grid::new(("gamepad_ring_preview", context))
        .num_columns(3)
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            const CELLS: [Option<RingDirection>; 9] = [
                Some(RingDirection::UpLeft),
                Some(RingDirection::Up),
                Some(RingDirection::UpRight),
                Some(RingDirection::Left),
                None,
                Some(RingDirection::Right),
                Some(RingDirection::DownLeft),
                Some(RingDirection::Down),
                Some(RingDirection::DownRight),
            ];
            for (idx, cell) in CELLS.iter().enumerate() {
                match cell {
                    Some(direction) => {
                        let action = profile
                            .slots
                            .get(direction.slot_index())
                            .unwrap_or(&RingActionId::None);
                        let label = action.label_for_context(context);
                        let text = format!("X+{}\n{}", direction_short_label(*direction), label);
                        if ui
                            .add_sized(
                                [104.0, 42.0],
                                egui::Button::new(egui::RichText::new(text).size(11.0)).wrap(),
                            )
                            .on_hover_text(format!(
                                "{}\n{}",
                                direction.label(),
                                ring_action_detail_label(action, context)
                            ))
                            .clicked()
                        {
                            open_operation_assignment_editor(
                                state,
                                OperationAssignmentTarget::RingSlot {
                                    context,
                                    direction: *direction,
                                },
                                OperationAssignmentTab::RingPad,
                            );
                        }
                    }
                    None => {
                        ui.add_sized(
                            [104.0, 42.0],
                            egui::Label::new(egui::RichText::new("X 単体\nピッカー").size(11.0))
                                .wrap()
                                .selectable(false),
                        )
                        .on_hover_text("X を方向入力なしで離すとピッカーパネルを開きます。");
                    }
                }
                if (idx + 1) % 3 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn direction_short_label(direction: RingDirection) -> &'static str {
    match direction {
        RingDirection::Up => "↑",
        RingDirection::UpRight => "↗",
        RingDirection::Right => "→",
        RingDirection::DownRight => "↘",
        RingDirection::Down => "↓",
        RingDirection::DownLeft => "↙",
        RingDirection::Left => "←",
        RingDirection::UpLeft => "↖",
    }
}

fn gamepad_direction_tooltip(context: RingShortcutContext, direction: &str) -> &'static str {
    match context {
        RingShortcutContext::Grid => {
            "サムネイル一覧ではカーソルを移動します。X を押しながら入力すると X+方向リングになります。"
        }
        RingShortcutContext::ImageFullscreen => {
            "画像フルスクリーンでは前後移動や連続読書スクロールに使います。X を押しながら入力すると X+方向リングになります。"
        }
        RingShortcutContext::VideoFullscreen => match direction {
            "左" | "右" => {
                "動画フルスクリーンではシークに使います。X を押しながら入力すると X+方向リングになります。"
            }
            _ => {
                "動画フルスクリーンでは前後ファイル移動に使います。X を押しながら入力すると X+方向リングになります。"
            }
        },
    }
}

fn gamepad_left_trigger_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "スクロール",
        RingShortcutContext::ImageFullscreen => "ズームアウト",
        RingShortcutContext::VideoFullscreen => "左シーク",
    }
}

fn gamepad_right_trigger_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "スクロール",
        RingShortcutContext::ImageFullscreen => "ズームイン",
        RingShortcutContext::VideoFullscreen => "右シーク",
    }
}

fn gamepad_trigger_tooltip(context: RingShortcutContext, right: bool) -> &'static str {
    match context {
        RingShortcutContext::Grid => "サムネイル一覧ではスクロールに使います。",
        RingShortcutContext::ImageFullscreen => "画像フルスクリーンではズームに使います。",
        RingShortcutContext::VideoFullscreen if right => {
            "動画フルスクリーンでは右方向シークに使います。"
        }
        RingShortcutContext::VideoFullscreen => "動画フルスクリーンでは左方向シークに使います。",
    }
}

fn gamepad_select_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "場所パネル",
        RingShortcutContext::ImageFullscreen => "見開き切替",
        RingShortcutContext::VideoFullscreen => "マーカー移動",
    }
}

fn gamepad_select_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "場所移動パネルを開きます。",
        RingShortcutContext::ImageFullscreen => "見開き表示を切り替えます。",
        RingShortcutContext::VideoFullscreen => "ブックマーク / チャプターの移動パネルを開きます。",
    }
}

fn gamepad_y_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "フォルダツリー",
        RingShortcutContext::ImageFullscreen => "補助操作",
        RingShortcutContext::VideoFullscreen => "タイルモード",
    }
}

fn gamepad_y_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => {
            "フォルダツリーを表示 / 非表示にします。Y+方向でツリー操作もできます。"
        }
        RingShortcutContext::ImageFullscreen => {
            "Y+上下で先頭 / 末尾へ移動、Y+左右で見開きの左右位置を調整します。"
        }
        RingShortcutContext::VideoFullscreen => {
            "動画ではタイルモードを切り替えます。Y+左右で前後マーカー移動、Y+上下で通常の上下操作を行います。"
        }
    }
}

fn gamepad_a_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "決定 / 開く",
        RingShortcutContext::ImageFullscreen => "次の画像",
        RingShortcutContext::VideoFullscreen => "再生 / 一時停止",
    }
}

fn gamepad_a_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "選択中の項目を開きます。",
        RingShortcutContext::ImageFullscreen => "次の画像へ移動します。",
        RingShortcutContext::VideoFullscreen => {
            "再生 / 一時停止または決定操作として Enter 相当を送ります。"
        }
    }
}

fn gamepad_b_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "戻る",
        RingShortcutContext::ImageFullscreen => "閉じる",
        RingShortcutContext::VideoFullscreen => "閉じる",
    }
}

fn gamepad_b_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "親フォルダへ戻ります。",
        RingShortcutContext::ImageFullscreen => "フルスクリーンを閉じます。",
        RingShortcutContext::VideoFullscreen => "動画フルスクリーンを閉じます。",
    }
}

fn gamepad_right_stick_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "サムネイル一覧では未使用です。",
        RingShortcutContext::ImageFullscreen => "画像フルスクリーンではズームに使います。",
        RingShortcutContext::VideoFullscreen => "動画フルスクリーンでは未使用です。",
    }
}

fn ring_shortcut_context_editor(
    ui: &mut egui::Ui,
    settings: &mut RingShortcutSettings,
    context: RingShortcutContext,
) {
    ring_shortcut_context_editor_impl(ui, settings, context, true);
}

fn ring_shortcut_context_editor_without_preview(
    ui: &mut egui::Ui,
    settings: &mut RingShortcutSettings,
    context: RingShortcutContext,
) {
    ring_shortcut_context_editor_impl(ui, settings, context, false);
}

fn ring_shortcut_context_editor_impl(
    ui: &mut egui::Ui,
    settings: &mut RingShortcutSettings,
    context: RingShortcutContext,
    show_preview: bool,
) {
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(context.label()).strong());
        if ui.button("既定に戻す").clicked() {
            settings.reset_profile(context);
        }
    });

    let available = RingActionId::available_for_context(context);
    ui.horizontal_top(|ui| {
        {
            let profile = settings.profile_mut(context);
            profile.sanitize(context);
            egui::Grid::new(("ring_shortcut_slots", context))
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    for &direction in RingDirection::all() {
                        let idx = direction.slot_index();
                        let label = ui.label(direction.label());
                        let selected = profile.slots[idx].label_for_context(context);
                        egui::ComboBox::from_id_salt(("ring_shortcut_slot", context, direction))
                            .width(190.0)
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for action in &available {
                                    ui.selectable_value(
                                        &mut profile.slots[idx],
                                        action.clone(),
                                        action.label_for_context(context),
                                    );
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        ui.end_row();
                    }
                });
        }

        if show_preview {
            ui.add_space(16.0);
            let preview_profile = settings.profile(context).clone();
            ring_shortcut_preview(ui, &preview_profile, context);
        }
    });
}

fn ring_shortcut_preview(
    ui: &mut egui::Ui,
    profile: &crate::ring_shortcut::RingShortcutProfile,
    context: RingShortcutContext,
) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new("プレビュー").strong());
        egui::Grid::new(("ring_shortcut_preview", context))
            .num_columns(3)
            .spacing([4.0, 4.0])
            .show(ui, |ui| {
                const CELLS: [Option<RingDirection>; 9] = [
                    Some(RingDirection::UpLeft),
                    Some(RingDirection::Up),
                    Some(RingDirection::UpRight),
                    Some(RingDirection::Left),
                    None,
                    Some(RingDirection::Right),
                    Some(RingDirection::DownLeft),
                    Some(RingDirection::Down),
                    Some(RingDirection::DownRight),
                ];

                for (i, cell) in CELLS.iter().enumerate() {
                    match cell {
                        Some(direction) => {
                            let idx = direction.slot_index();
                            let action = profile
                                .slots
                                .get(idx)
                                .unwrap_or(&RingActionId::None)
                                .label_for_context(context);
                            let text = format!("{}\n{}", direction.label(), action);
                            ui.add_sized(
                                [96.0, 42.0],
                                egui::Label::new(egui::RichText::new(text).size(11.0)).wrap(),
                            );
                        }
                        None => {
                            ui.add_sized(
                                [96.0, 42.0],
                                egui::Label::new(egui::RichText::new("中央\n取消").size(11.0))
                                    .wrap(),
                            );
                        }
                    }
                    if (i + 1) % 3 == 0 {
                        ui.end_row();
                    }
                }
            });
    });
}

pub(super) fn page_book(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "book/root", |ui, state| {
        let s = &mut state.settings;

        ui.label("製本した本（本棚）の保存先フォルダを設定します。");
        ui.add_space(8.0);

        ui.label("本棚の保存先");
        ui.horizontal_wrapped(|ui| {
            let edit_width = (ui.available_width() - 190.0).clamp(180.0, 360.0);
            let mut output =
                crate::ime_focus::show_singleline(ui, &mut state.book_root_input, None, |edit| {
                    edit.desired_width(edit_width)
                        .hint_text(crate::books::default_books_root().display().to_string())
                });
            let menu_changed = crate::ui_helpers::singleline_text_edit_context_menu(
                ui,
                &mut output,
                &mut state.book_root_input,
            );
            let response = output.response;
            if response.changed() || menu_changed {
                let trimmed = state.book_root_input.trim();
                s.book_root = if trimmed.is_empty() {
                    None
                } else {
                    Some(std::path::PathBuf::from(trimmed))
                };
            }
            if ui.button("既定に戻す").clicked() {
                state.book_root_input.clear();
                s.book_root = None;
            }
            if ui.button("フォルダを開く").clicked() {
                let dir = s
                    .book_root
                    .clone()
                    .unwrap_or_else(crate::books::default_books_root);
                crate::capture::open_output_dir_async(dir);
            }
        });

        let effective = s
            .book_root
            .clone()
            .unwrap_or_else(crate::books::default_books_root);
        ui.label(
            egui::RichText::new(format!("本棚: {}", effective.display()))
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
        );
        ui.label(
        egui::RichText::new(
            "保存先を変更しても既存の本は移動しません。元の場所に通常のフォルダとして残ります。",
        )
        .size(11.0)
            .color(ui.visuals().weak_text_color()),
    );
    });
}

pub(super) fn page_raw_develop(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "raw-develop/settings", |ui, state| {
        crate::ui_raw::draw_settings(ui, &mut state.settings);
    });
}

pub(super) fn page_parallelism(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "parallelism/mode", |ui, state| {
        let s = &mut state.settings;
        let is_auto = s.parallelism == Parallelism::Auto;

        let mut current_auto = is_auto;
        if ui
            .radio(
                current_auto,
                format!(
                    "自動（CPUコア数の半分: {} スレッド）",
                    state.auto_thread_count
                ),
            )
            .clicked()
        {
            s.parallelism = Parallelism::Auto;
            current_auto = true;
        }

        ui.horizontal(|ui| {
            let manual = ui.radio(!current_auto, "手動");
            if manual.clicked() {
                s.parallelism = Parallelism::Manual(state.manual_threads);
            }
            ui.add_enabled(
                !current_auto,
                egui::DragValue::new(&mut state.manual_threads)
                    .range(1..=crate::settings_transfer::stage1::PARALLELISM_MAX)
                    .suffix(" スレッド"),
            )
            .labelled_by(manual.id);
            if !current_auto {
                s.parallelism = Parallelism::Manual(state.manual_threads);
            }
        });
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);

    anchored(ui, state, "parallelism/pdf", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("PDF の同時処理数").strong());
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let label = ui.label("同時処理数:");
            let mut count = settings::clamp_pdf_worker_count(s.pdf_worker_count) as u32;
            if ui
                .add(
                    egui::DragValue::new(&mut count)
                        .range(settings::PDF_WORKER_COUNT_MIN..=settings::PDF_WORKER_COUNT_MAX)
                        .suffix(" 個"),
                )
                .labelled_by(label.id)
                .changed()
            {
                s.pdf_worker_count = count;
            }
        });

        ui.add_space(6.0);
        ui.label("増やすと、PDF を同時に描ける数が増えます。");
        ui.label(
            egui::RichText::new(
                "数を 1 つ増やすごとに専用のプロセスが 1 つ増え、描く画像の大きさに応じたメモリを使います。",
            )
            .weak()
            .size(11.0),
        );
        ui.label(
            egui::RichText::new("※ 変更は次回起動から有効です。")
                .weak()
                .size(11.0),
        );
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);
    anchored(ui, state, "parallelism/music_bass", |ui, state| {
        use crate::settings::MusicBassAnalysis;
        ui.label(egui::RichText::new("音楽のベースと調の解析").strong());
        ui.add_space(4.0);
        ui.label(
            "音楽ビューで曲を開いたとき、タイムラインのベースの色と調を曲全体について計算します。",
        );
        ui.label("少なめは CPU の使用を抑えますが、曲全体の色がそろうまでに時間がかかります。");
        ui.add_space(4.0);
        for &mode in MusicBassAnalysis::all() {
            ui.radio_value(&mut state.settings.music_bass_analysis, mode, mode.label());
        }
        ui.label(
            egui::RichText::new("※ 変更は次に開いた曲から有効です。")
                .weak()
                .size(11.0),
        );
    });
}

pub(super) fn page_prefetch(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "prefetch/full-image", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("フルサイズ画像の先読み").strong());
        ui.add_space(4.0);
        ui.label("フルサイズ表示時に前後の画像を先読みする枚数（各最大 50 枚）。");
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let label = ui.label("後方（前の画像）:");
            ui.add(
                egui::DragValue::new(&mut s.prefetch_back)
                    .range(0..=crate::settings_transfer::stage1::PREFETCH_MAX)
                    .suffix(" 枚"),
            )
            .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("前方（次の画像）:");
            ui.add(
                egui::DragValue::new(&mut s.prefetch_forward)
                    .range(0..=crate::settings_transfer::stage1::PREFETCH_MAX)
                    .suffix(" 枚"),
            )
            .labelled_by(label.id);
        });
    });

    ui.add_space(12.0);
    anchored(ui, state, "prefetch/thumbnail", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("サムネイルの先読み").strong());
        ui.add_space(4.0);
        ui.label(
            "サムネイルグリッドで現在位置の前後に何ページ分を GPU に保持するか。\n\
         範囲外はメモリから破棄され、スクロールで戻ると再読み込みされます。",
        );
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let label = ui.label("後方（前のページ）:");
            ui.add(
                egui::DragValue::new(&mut s.thumb_prev_pages)
                    .range(0..=crate::settings_transfer::stage1::THUMB_PREFETCH_MAX)
                    .suffix(" ページ"),
            )
            .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("前方（次のページ）:");
            ui.add(
                egui::DragValue::new(&mut s.thumb_next_pages)
                    .range(0..=crate::settings_transfer::stage1::THUMB_PREFETCH_MAX)
                    .suffix(" ページ"),
            )
            .labelled_by(label.id);
        });
    });

    ui.add_space(12.0);
    anchored(ui, state, "prefetch/ai", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("AI・カラー化の先読み").strong());
        ui.add_space(4.0);
        ui.label("フルスクリーン表示時に AI とカラー化の最終結果を前後の画像へ先読みする枚数。");
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let label = ui.label("後方（前の画像）:");
            ui.add(
                egui::DragValue::new(&mut s.ai_upscale_prefetch_back)
                    .range(0..=crate::settings_transfer::stage1::AI_PREFETCH_MAX)
                    .suffix(" 枚"),
            )
            .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("前方（次の画像）:");
            ui.add(
                egui::DragValue::new(&mut s.ai_upscale_prefetch_forward)
                    .range(0..=crate::settings_transfer::stage1::AI_PREFETCH_MAX)
                    .suffix(" 枚"),
            )
            .labelled_by(label.id);
        });
    });

    ui.add_space(12.0);
    ui.label(egui::RichText::new("AI アップスケール結果の保持 (CPU メモリ)").strong());
    ui.add_space(4.0);
    ui.label(
        "フルスクリーンを閉じた後も、完了済みの AI アップスケール / ノイズ除去結果を\n\
         CPU メモリ (RAM) に残す上限です。どちらかを 0 にすると保持しません。",
    );
    ui.add_space(4.0);

    anchored(ui, state, "prefetch/retained-ai-count", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal(|ui| {
            let label = ui.label("最大枚数:");
            ui.add(
                egui::DragValue::new(&mut s.retained_final_ai_cache_max_entries)
                    .range(
                        settings::RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MIN
                            ..=settings::RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MAX,
                    )
                    .suffix(" 枚"),
            )
            .labelled_by(label.id);
        });
    });
    anchored(ui, state, "prefetch/retained-ai-memory", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal(|ui| {
            let label = ui.label("最大 CPU メモリ (RAM):");
            ui.add(
                egui::DragValue::new(&mut s.retained_final_ai_cache_max_mib)
                    .range(
                        settings::RETAINED_FINAL_AI_CACHE_MAX_MIB_MIN
                            ..=settings::RETAINED_FINAL_AI_CACHE_MAX_MIB_MAX,
                    )
                    .suffix(" MB"),
            )
            .labelled_by(label.id);
        });
    });

    ui.add_space(12.0);
    ui.label(egui::RichText::new("AI 処理のサイズ上限").strong());
    ui.add_space(4.0);
    ui.label("長辺と短辺がどちらも上限未満の画像のみ AI 処理を実行します (上限以上はスキップ)。");
    ui.add_space(4.0);

    anchored(ui, state, "prefetch/ai-size-limit", |ui, state| {
        draw_ai_size_limit_preferences(ui, &mut state.settings);
    });
}

fn draw_ai_size_limit_preferences(ui: &mut egui::Ui, s: &mut Settings) {
    ui.horizontal(|ui| {
        let label = ui.label("アップスケール:");
        if let Some(new_limit) = ai_size_limit_combo(
            ui,
            "pref_ai_upscale_size_limit",
            s.ai_upscale_limit(),
            label.id,
        ) {
            s.ai_upscale_size_limit = Some(new_limit);
        }
    });
    ui.horizontal(|ui| {
        let label = ui.label("ノイズ除去:");
        if let Some(new_limit) = ai_size_limit_combo(
            ui,
            "pref_ai_denoise_size_limit",
            s.ai_denoise_limit(),
            label.id,
        ) {
            s.ai_denoise_size_limit = Some(new_limit);
        }
    });
    ui.horizontal(|ui| {
        let label = ui.label("白黒漫画モデル:");
        if let Some(new_limit) = ai_size_limit_combo(
            ui,
            "pref_manga_upscale_size_limit",
            s.manga_upscale_size_limit,
            label.id,
        ) {
            s.manga_upscale_size_limit = new_limit;
        }
    });
    ui.label(
        egui::RichText::new(
            "白黒漫画モデルを使うページは、アップスケールの上限とこの上限の広いほうで判定します。",
        )
        .size(11.0)
        .weak(),
    );
    ui.add_space(2.0);
    ui.label(
        egui::RichText::new(
            "アップスケールは最終結果を長辺 8192px 以下へ直接組み立てますが、上限が大きい\n\
             ほどタイル数・合成バッファ・処理時間が増えます。メモリが不足する環境では\n\
             小さい上限を選んでください。",
        )
        .size(11.0)
        .weak(),
    );
}

/// AI 処理サイズ上限の候補 (長辺, 短辺, 表示ラベル)。
/// 判定は `ai::upscale::should_process_rect` (長辺・短辺とも未満なら処理) を参照。
///
/// ⚠ 長辺は `crate::app::MAX_TEXTURE_DIM` (8192) 以下に保つこと。render-to-target
/// 後も最終合成バッファは GPU テクスチャ上限内に収める。
/// 6144 / 8192 クラスは結合見開きスキャンなど大判向けの高負荷オプション。
const AI_SIZE_LIMIT_LABELS: [&str; 9] = [
    "512 x 512 未満",
    "1024 x 1024 未満",
    "2048 x 1024 未満",
    "2048 x 2048 未満",
    "4096 x 2048 未満",
    "4096 x 4096 未満 (高負荷)",
    "6144 x 4096 未満 (超高負荷)",
    "8192 x 4096 未満 (超高負荷)",
    "8192 x 8192 未満 (超高負荷)",
];
#[cfg(test)]
const AI_SIZE_LIMIT_OPTIONS: [(u32, u32, &str); 9] = {
    let mut values = [(0, 0, ""); 9];
    let mut index = 0;
    while index < values.len() {
        let pair = crate::settings_transfer::stage1::AI_SIZE_OPTIONS[index];
        values[index] = (pair.0, pair.1, AI_SIZE_LIMIT_LABELS[index]);
        index += 1;
    }
    values
};

/// 「長辺 x 短辺 未満」候補のコンボボックスを描画し、選択が変わったら Some を返す。
/// 現在値が候補に無い場合 (旧設定の読み替え値等) は現在値をそのまま表示する。
fn ai_size_limit_combo(
    ui: &mut egui::Ui,
    id: &str,
    current: crate::ai::upscale::AiProcessSizeLimit,
    label: egui::Id,
) -> Option<crate::ai::upscale::AiProcessSizeLimit> {
    let selected_label = crate::settings_transfer::stage1::AI_SIZE_OPTIONS
        .iter()
        .zip(AI_SIZE_LIMIT_LABELS)
        .find(|((long, short), _)| *long == current.long_edge_px && *short == current.short_edge_px)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| format!("{} 未満", current.label()));
    let mut picked = None;
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected_label)
        .width(200.0)
        .show_ui(ui, |ui| {
            for (&(long, short), label) in crate::settings_transfer::stage1::AI_SIZE_OPTIONS
                .iter()
                .zip(AI_SIZE_LIMIT_LABELS)
            {
                let is_sel = long == current.long_edge_px && short == current.short_edge_px;
                if ui.selectable_label(is_sel, label).clicked() && !is_sel {
                    picked = Some(crate::ai::upscale::AiProcessSizeLimit {
                        long_edge_px: long,
                        short_edge_px: short,
                    });
                }
            }
        })
        .response
        .labelled_by(label);
    picked
}

pub(super) fn page_gpu_memory(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "gpu-memory/limit", |ui, state| {
        let s = &mut state.settings;

        let vram_label = match state.vram_mib {
            Some(mib) if mib >= 1024 => format!("{:.1} GiB", mib as f64 / 1024.0),
            Some(mib) => format!("{} MiB", mib),
            None => "取得失敗 (4 GiB 仮定)".to_string(),
        };
        ui.label(format!(
            "mImageViewer 全体の GPU メモリ上限:\n\
         一覧とフルスクリーン表示へ、現在の表示に合わせて自動配分します。\n\
         検出した GPU の VRAM: {vram_label}",
        ));

        ui.horizontal(|ui| {
            let label = ui.label("上限:");
            ui.add(
                crate::ui_helpers::PanelSlider::new(
                    &mut s.gpu_memory_percent,
                    0..=crate::settings_transfer::stage1::GPU_MEMORY_PERCENT_MAX,
                )
                .accessibility_label("上限:")
                .step_by(5.0)
                .suffix(" %"),
            )
            .labelled_by(label.id);
        });

        let pct = s.gpu_memory_percent;
        let text = if pct == 0 {
            "  ↑ 0% = 無制限 (推奨しない)".to_string()
        } else {
            let cap_mib = crate::gpu_info::vram_cap_from_percent(pct) / (1024 * 1024);
            format!(
                "  ↑ VRAM の {}% = 約 {} MiB をアプリ全体の上限とします (推奨: 50%)",
                pct, cap_mib
            )
        };
        ui.label(text);
    });
    ui.add_space(12.0);
    anchored(
        ui,
        state,
        "gpu-memory/ai-upscale-resident-limit",
        |ui, state| {
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("AI の拡大モデルを読み込んだままにする数:");
                let limit = &mut state.settings.ai_upscale_resident_limit;
                egui::ComboBox::from_id_salt("ai_upscale_resident_limit")
                    .selected_text(upscale_resident_limit_label(*limit))
                    .show_ui(ui, |ui| {
                        for value in 1..=5 {
                            ui.selectable_value(limit, value, upscale_resident_limit_label(value));
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
            ui.label(
            "拡大モデルを、使い終わった後も GPU メモリに残しておく数です。\n\
             少ないほど GPU メモリが空き、多いほどモデルを切り替えたときの読み込み直し \
             (1 回に 1 秒ほど) が減ります。3 なら、表示時の AI 処理の「自動」が使い分けるモデルが全部残ります。\n\
             最大 5 つまで残せます。白黒漫画モデルは別に 2 つまで残します。\n\
             上限の変更は、次のモデル読み込みや処理の終了時に反映します。",
        );
        },
    );
}

fn upscale_resident_limit_label(limit: u32) -> String {
    if limit == 5 {
        "5 (上限)".to_owned()
    } else {
        limit.to_string()
    }
}

/// Pure renderer: no GPU enumeration, device creation or worker inventory here.
fn draw_ai_gpu_info(
    ui: &mut egui::Ui,
    adapter: crate::ai::runtime::directml::AdapterDisplayState,
    route: crate::ai::runtime::directml::RegistrationRoute,
    vendor: Option<&Result<Option<crate::gpu_info::GpuVendor>, String>>,
    asr: Option<&Result<String, String>>,
) {
    use crate::ai::runtime::directml::{AdapterDisplayState, AdapterKind, RegistrationRoute};
    let gpu = match adapter {
        AdapterDisplayState::Checking => "確認中".into(),
        AdapterDisplayState::Unavailable => "確認できませんでした".into(),
        AdapterDisplayState::Ready(info) => format!(
            "{} ({}、GPU メモリ 専用 {:.1} GB / 共有 {:.1} GB)",
            info.name,
            match info.kind {
                AdapterKind::Discrete => "外付け",
                AdapterKind::Integrated => "内蔵",
                AdapterKind::Unknown => "種類は不明",
            },
            info.dedicated_bytes as f64 / 1_073_741_824.0,
            info.shared_bytes as f64 / 1_073_741_824.0,
        ),
    };
    ui.label(format!("DirectML の優先 GPU: {gpu}"));
    let route = match route {
        RegistrationRoute::None => "まだ準備していません",
        RegistrationRoute::Selected(_) => "優先 GPU",
        RegistrationRoute::OrtDefault => "標準設定",
        RegistrationRoute::Cpu => "CPU",
    };
    ui.label(format!(
        "最後に準備した AI モデルの GPU 設定 (DirectML): {route}"
    ));
    ui.label(egui::RichText::new("準備済みのモデルを使っても変わりません。標準設定は Windows の既定の GPU と同じとは限りません。").weak());
    ui.label(match vendor {
        None => "TensorRT: 確認中",
        Some(Ok(Some(crate::gpu_info::GpuVendor::Nvidia))) => "TensorRT: 使えます (NVIDIA の GPU)",
        Some(Ok(Some(_))) => "TensorRT: NVIDIA の GPU が必要です",
        Some(Ok(None) | Err(_)) => "TensorRT: GPU を確認できませんでした",
    });
    let asr = match asr {
        None => "確認中",
        Some(Ok(name)) => name,
        Some(Err(_)) => "確認できませんでした",
    };
    ui.label(format!("文字起こし: {asr}"));
    crate::ai::model_footprint::draw_addon(ui, crate::ai::model_footprint::AddonKind::Asr);
}

/// The page owns the displayed title; the shared editor and fixtures reuse it.
pub(super) const UPSCALE_SELECT_HEADING: &str = "条件でモデルを選ぶ";

#[derive(Debug, PartialEq, Eq)]
enum CurrentBackendNote {
    PackUnavailable,
    ChangePending,
}

#[derive(Debug, PartialEq, Eq)]
struct CurrentBackendLine {
    label: &'static str,
    note: Option<CurrentBackendNote>,
}

/// 保存済みの owner の段階を表示する。下書きで未導入の TensorRT を選ぶ場合は
/// 従来どおり未導入の注記を優先し、変更待ちの注記は出さない。I/O・状態取得はしない。
fn trt_current_backend_label(
    state: &PreferencesState,
    selected: crate::ai::AiBackend,
) -> CurrentBackendLine {
    use crate::ai::trt_worker_lifecycle::TrtWorkerPhase;

    if selected == crate::ai::AiBackend::TensorRt && !state.trt_pack_installed {
        return CurrentBackendLine {
            label: "現在動作中: DirectML",
            note: Some(CurrentBackendNote::PackUnavailable),
        };
    }
    let label = match state.trt_worker_phase {
        TrtWorkerPhase::Attached => "現在動作中: TensorRT (ワーカー稼働中)",
        TrtWorkerPhase::Starting => "現在動作中: TensorRT (起動中)",
        TrtWorkerPhase::Eligible if state.trt_pack_installed => {
            "現在動作中: TensorRT (対応する AI 処理のときに起動します)"
        }
        TrtWorkerPhase::Disabled | TrtWorkerPhase::Eligible | TrtWorkerPhase::Failed => {
            "現在動作中: DirectML"
        }
    };
    CurrentBackendLine {
        label,
        note: state
            .ai_backend_change_pending(selected)
            .then_some(CurrentBackendNote::ChangePending),
    }
}

fn draw_trt_current_backend(
    ui: &mut egui::Ui,
    state: &PreferencesState,
    selected: crate::ai::AiBackend,
) {
    let line = trt_current_backend_label(state, selected);
    ui.horizontal_wrapped(|ui| {
        ui.label(line.label);
        match line.note {
            Some(CurrentBackendNote::PackUnavailable) => {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 160, 50),
                    "(パックが未インストールのため TensorRT は使用されません)",
                );
            }
            Some(CurrentBackendNote::ChangePending) => {
                ui.colored_label(
                    egui::Color32::from_rgb(120, 180, 220),
                    "(OK を押すと反映、再起動不要)",
                );
            }
            None => {}
        }
    });
}

fn trt_pack_update_message(state: &PreferencesState) -> Option<&'static str> {
    if !state.trt_pack_installed {
        return None;
    }
    let engines = state.trt_builtin_engines.as_deref()?;
    if crate::ai::model_catalog::TRT_WORKER_MODELS
        .iter()
        .all(|kind| engines.contains(*kind))
    {
        return None;
    }
    if engines.engine_set == Some(crate::ai::trt_engine_table::ENGINE_SET_ALL_STANDARD) {
        Some(
            "TensorRT のエンジンのファイルが足りません。パックを更新すると直ります。\n(最大 約 151 MB)",
        )
    } else {
        Some(
            "パックの更新があります。更新すると「高速汎用」と「写真 (2 倍)」も TensorRT で動きます (約 151 MB)",
        )
    }
}

fn draw_trt_pack_update(ui: &mut egui::Ui, state: &mut PreferencesState) {
    if let Some(message) = trt_pack_update_message(state) {
        ui.label(message);
        if ui.button("パックを更新").clicked() {
            state.trt_install_requested =
                Some(crate::ai::tensorrt_installer::InstallOperation::Update);
        }
    }
}

#[cfg(test)]
mod trt_stage2c_preferences_tests {
    use super::*;

    fn state(engine_set: Option<u32>, missing: bool) -> PreferencesState {
        let mut state = PreferencesState::for_trt_ui_test(&crate::settings::Settings::default());
        state.trt_pack_installed = true;
        let mut engines = crate::ai::tensorrt_pack::BuiltinEngineSet::for_test(engine_set);
        if missing {
            engines.usable_kinds.pop();
        }
        state.trt_builtin_engines = Some(std::sync::Arc::new(engines));
        state
    }

    #[test]
    fn trt_update_guidance_distinguishes_legacy_missing_files_complete_and_pending() {
        for engine_set in [None, Some(99)] {
            assert_eq!(
                trt_pack_update_message(&state(engine_set, false)),
                Some(
                    "パックの更新があります。更新すると「高速汎用」と「写真 (2 倍)」も TensorRT で動きます (約 151 MB)"
                )
            );
        }
        assert_eq!(
            trt_pack_update_message(&state(Some(2), true)),
            Some(
                "TensorRT のエンジンのファイルが足りません。パックを更新すると直ります。\n(最大 約 151 MB)"
            )
        );
        assert_eq!(trt_pack_update_message(&state(Some(2), false)), None);
        let mut pending = state(None, false);
        pending.trt_builtin_engines = None;
        assert_eq!(trt_pack_update_message(&pending), None);
        pending = state(None, false);
        pending.trt_pack_installed = false;
        assert_eq!(trt_pack_update_message(&pending), None);
    }

    #[test]
    fn trt_update_button_requests_update_without_changing_draft() {
        use egui_kittest::kittest::Queryable;
        let mut draft = state(None, false);
        draft.settings.ai_backend = Some("tensorrt".into());
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(560., 180.))
            .build_ui_state(
                |root, state| {
                    egui::CentralPanel::default().show(root, |ui| draw_trt_pack_update(ui, state));
                },
                draft,
            );
        harness.run();
        harness.get_by_label("パックを更新").click();
        harness.run();
        assert_eq!(
            harness.state().trt_install_requested,
            Some(crate::ai::tensorrt_installer::InstallOperation::Update)
        );
        assert_eq!(
            harness.state().settings.ai_backend.as_deref(),
            Some("tensorrt")
        );
    }

    mod gpu_tests {
        fn snapshot(name: &str, missing: bool, theme: crate::os_theme::ResolvedTheme) {
            let mut state = super::state(if missing { Some(2) } else { None }, missing);
            let mut ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(560., 180.))
                .build_ui(move |root| {
                    crate::test_ui::full_viewport_ui(root, |root| {
                        crate::os_theme::apply_resolved(root.ctx(), theme);
                        if !ready {
                            crate::ui_fonts::configure_fonts(root.ctx());
                            ready = true;
                            root.ctx().request_repaint();
                            return;
                        }
                        egui::CentralPanel::default()
                            .show(root, |ui| super::draw_trt_pack_update(ui, &mut state));
                    });
                });
            harness.run();
            harness.snapshot(name);
        }
        #[test]
        fn trt_stage2c_legacy_update_light() {
            snapshot(
                "trt_stage2c_legacy_update_light",
                false,
                crate::os_theme::ResolvedTheme::Light,
            );
        }
        #[test]
        fn trt_stage2c_missing_files_dark() {
            snapshot(
                "trt_stage2c_missing_files_dark",
                true,
                crate::os_theme::ResolvedTheme::Dark,
            );
        }
    }
}

#[cfg(test)]
mod trt_1159_current_backend_tests {
    use super::*;
    use crate::ai::AiBackend;
    use crate::ai::tensorrt_pack::BuiltinEngineSet;
    use crate::ai::trt_worker_lifecycle::TrtWorkerPhase;

    fn state(phase: TrtWorkerPhase) -> PreferencesState {
        let mut settings = crate::settings::Settings::default();
        settings.ai_backend = Some("tensorrt".into());
        let mut state = PreferencesState::for_trt_ui_test(&settings);
        state.trt_pack_installed = true;
        state.trt_worker_phase = phase;
        state
    }

    #[test]
    fn trt_1159_current_backend_label_table() {
        use TrtWorkerPhase::{Attached, Disabled, Eligible, Failed, Starting};

        let directml = "現在動作中: DirectML";
        let eligible = "現在動作中: TensorRT (対応する AI 処理のときに起動します)";
        let starting = "現在動作中: TensorRT (起動中)";
        let attached = "現在動作中: TensorRT (ワーカー稼働中)";
        let legacy = BuiltinEngineSet::for_test(None);
        let complete = BuiltinEngineSet::for_test(Some(2));
        let mut partial = complete.clone();
        partial.usable_kinds.truncate(1);
        let empty = BuiltinEngineSet::default();
        // 最後の列は [パック未導入, 導入済み]。更新案内の有無は行の判定と独立。
        let cases = [
            (Disabled, None, [directml, directml]),
            (Disabled, Some(complete.clone()), [directml, directml]),
            (Failed, None, [directml, directml]),
            (Failed, Some(complete.clone()), [directml, directml]),
            (Attached, None, [attached, attached]),
            (Attached, Some(empty.clone()), [attached, attached]),
            (Starting, None, [starting, starting]),
            (Starting, Some(empty.clone()), [starting, starting]),
            (Eligible, None, [directml, eligible]),
            (Eligible, Some(legacy), [directml, eligible]),
            (Eligible, Some(partial), [directml, eligible]),
            (Eligible, Some(complete), [directml, eligible]),
            (Eligible, Some(empty), [directml, eligible]),
        ];
        for (phase, engines, labels) in cases {
            for installed in [false, true] {
                for saved in [AiBackend::DirectMl, AiBackend::TensorRt] {
                    for selected in [AiBackend::DirectMl, AiBackend::TensorRt] {
                        let mut state = state(phase);
                        state.trt_pack_installed = installed;
                        state.trt_builtin_engines = engines.clone().map(std::sync::Arc::new);
                        state.saved_ai_backend = saved;
                        state.settings.ai_backend = Some(selected.as_str().into());
                        let expected = if !installed && selected == AiBackend::TensorRt {
                            CurrentBackendLine {
                                label: directml,
                                note: Some(CurrentBackendNote::PackUnavailable),
                            }
                        } else {
                            CurrentBackendLine {
                                label: labels[usize::from(installed)],
                                note: (selected != saved)
                                    .then_some(CurrentBackendNote::ChangePending),
                            }
                        };
                        assert_eq!(
                            trt_current_backend_label(&state, selected),
                            expected,
                            "phase={phase:?}, engines={engines:?}, installed={installed}, saved={saved:?}, selected={selected:?}"
                        );
                    }
                }
            }
        }
    }

    fn assert_current_backend_drawn(phase: TrtWorkerPhase, label: &str) {
        use egui_kittest::kittest::Queryable;

        let mut draft = state(phase);
        // 下書きだけ DirectML に変えても、保存済みの owner の段階を表示する。
        draft.settings.ai_backend = Some("directml".into());
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(560., 180.))
            .build_ui_state(
                |root, state| {
                    egui::CentralPanel::default().show(root, |ui| {
                        draw_trt_current_backend(ui, state, AiBackend::DirectMl);
                    });
                },
                draft,
            );
        harness.run();
        harness.get_by_label(label);
        harness.get_by_label("(OK を押すと反映、再起動不要)");
    }

    #[test]
    fn trt_1159_eligible_label_is_drawn() {
        assert_current_backend_drawn(
            TrtWorkerPhase::Eligible,
            "現在動作中: TensorRT (対応する AI 処理のときに起動します)",
        );
    }

    #[test]
    fn trt_1159_starting_label_is_drawn() {
        assert_current_backend_drawn(TrtWorkerPhase::Starting, "現在動作中: TensorRT (起動中)");
    }

    #[test]
    fn trt_1159_saved_tensorrt_has_no_pending_note() {
        use egui_kittest::kittest::Queryable;

        for (phase, label) in [
            (
                TrtWorkerPhase::Eligible,
                "現在動作中: TensorRT (対応する AI 処理のときに起動します)",
            ),
            (TrtWorkerPhase::Starting, "現在動作中: TensorRT (起動中)"),
        ] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(560., 180.))
                .build_ui_state(
                    |root, state| {
                        egui::CentralPanel::default().show(root, |ui| {
                            draw_trt_current_backend(ui, state, AiBackend::TensorRt);
                        });
                    },
                    state(phase),
                );
            harness.run();
            harness.get_by_label(label);
            assert!(
                harness
                    .query_by_label("(OK を押すと反映、再起動不要)")
                    .is_none()
            );
        }
    }

    #[test]
    fn trt_1159_unavailable_pack_shows_warning_without_pending_note() {
        use egui_kittest::kittest::Queryable;

        let mut draft = state(TrtWorkerPhase::Eligible);
        draft.trt_pack_installed = false;
        draft.saved_ai_backend = AiBackend::DirectMl;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(560., 180.))
            .build_ui_state(
                |root, state| {
                    egui::CentralPanel::default().show(root, |ui| {
                        draw_trt_current_backend(ui, state, AiBackend::TensorRt);
                    });
                },
                draft,
            );
        harness.run();
        harness.get_by_label("現在動作中: DirectML");
        harness.get_by_label("(パックが未インストールのため TensorRT は使用されません)");
        assert!(
            harness
                .query_by_label("(OK を押すと反映、再起動不要)")
                .is_none()
        );
    }

    mod gpu_tests {
        use super::*;

        fn snapshot(name: &str, phase: TrtWorkerPhase, theme: crate::os_theme::ResolvedTheme) {
            let state = state(phase);
            let mut ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(560., 180.))
                .build_ui(move |root| {
                    crate::test_ui::full_viewport_ui(root, |root| {
                        crate::os_theme::apply_resolved(root.ctx(), theme);
                        if !ready {
                            crate::ui_fonts::configure_fonts(root.ctx());
                            ready = true;
                            root.ctx().request_repaint();
                            return;
                        }
                        egui::CentralPanel::default().show(root, |ui| {
                            draw_trt_current_backend(ui, &state, AiBackend::TensorRt);
                        });
                    });
                });
            harness.run();
            harness.snapshot(name);
        }

        #[test]
        fn trt_1159_eligible_light() {
            snapshot(
                "trt_1159_eligible_light",
                TrtWorkerPhase::Eligible,
                crate::os_theme::ResolvedTheme::Light,
            );
        }

        #[test]
        fn trt_1159_starting_dark() {
            snapshot(
                "trt_1159_starting_dark",
                TrtWorkerPhase::Starting,
                crate::os_theme::ResolvedTheme::Dark,
            );
        }
    }
}

/// AI 推論バックエンド (DirectML / TensorRT) の選択ページ。
///
/// Phase 3 アーキテクチャ:
/// - メイン: 常に DirectML
/// - TensorRT 有効化: 別プロセスのワーカーが起動して、Upscale/Denoise を担当
/// - 切り替えはホットリロードでアプリ再起動不要
pub(super) fn page_ai_backend(ui: &mut egui::Ui, state: &mut PreferencesState) {
    use crate::ai::AiBackend;
    use crate::gpu_info::GpuVendor;

    anchored(ui, state, "ai-backend/upscale-models", |ui, state| {
        crate::ui_dialogs::user_upscale_models::draw_management(ui, &mut state.user_models);
    });
    ui.separator();
    anchored(ui, state, "ai-backend/upscale-select", |ui, state| {
        let users: Vec<_> = state
            .user_models
            .snapshot
            .iter()
            .flat_map(|registry| registry.items.iter())
            .map(|model| {
                (
                    crate::ai::model_catalog::UpscaleModelRef::User(model.id).as_saved(),
                    model.name.clone(),
                    model.unavailable.is_none(),
                )
            })
            .collect();
        state.hq_model_setup_requested |= super::upscale_select::draw_with_actions(
            ui,
            &mut state.settings.upscale_select_slots,
            state.settings.ai_feature_mode,
            &users,
        );
    });
    ui.separator();
    ui.add_space(8.0);
    ui.label(egui::RichText::new("AI 推論バックエンド").strong());
    ui.add_space(4.0);
    ui.label(
        "AI アップスケール / ノイズ除去 / 消しゴム機能で使う実行環境を選択します。\n\
         TensorRT は NVIDIA GPU 専用ですが、DirectML より大幅に高速 \
         (アップスケール 1.5-2.7x、ノイズ除去 2.6-2.8x)。",
    );
    ui.add_space(4.0);
    ui.add_space(8.0);

    ui.separator();
    ui.add_space(8.0);

    (state.gpu_display_starter)(ui.ctx());
    if let Some(Ok(vendor)) = crate::ai::backend_display::vendor() {
        state.gpu_vendor = *vendor;
    }
    draw_ai_gpu_info(
        ui,
        crate::ai::runtime::directml::directml_adapter_display(),
        crate::ai::runtime::directml::last_registration_route(),
        crate::ai::backend_display::vendor(),
        crate::ai::backend_display::asr(),
    );
    ui.add_space(8.0);

    // 起動時にフォールバックが起きた場合のバナー
    if let Some(reason) = &state.current_runtime_fallback_reason {
        ui.colored_label(egui::Color32::from_rgb(220, 160, 50), format!("⚠ {reason}"));
        ui.add_space(8.0);
    }

    // バックエンド選択
    let nvidia = matches!(state.gpu_vendor, Some(GpuVendor::Nvidia));
    let current_choice = state
        .settings
        .ai_backend
        .as_deref()
        .and_then(AiBackend::from_str)
        .unwrap_or_default();

    let mut new_choice = current_choice;
    anchored(ui, state, "ai-backend/backend", |ui, state| {
        ui.label("バックエンド:");
        anchored(ui, state, "ai-backend/tensorrt-pack", |ui, _state| {
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(
                    &mut new_choice,
                    AiBackend::DirectMl,
                    "DirectML (デフォルト)",
                );
                let trt_resp = ui.add_enabled(
                    nvidia,
                    egui::RadioButton::new(new_choice == AiBackend::TensorRt, "TensorRT"),
                );
                if trt_resp.clicked() && nvidia {
                    new_choice = AiBackend::TensorRt;
                }
                if !nvidia {
                    trt_resp.on_hover_text("NVIDIA GPU が検出されていません");
                }
            });
        });
        if new_choice != current_choice {
            state.settings.ai_backend = Some(new_choice.as_str().to_string());
        }
    });
    ui.add_space(8.0);

    // 現在の動作状態 (ホットリロード対応 = 再起動不要)
    draw_trt_current_backend(ui, state, new_choice);
    ui.add_space(8.0);

    // TensorRT 詳細
    if new_choice == AiBackend::TensorRt {
        ui.separator();
        ui.add_space(8.0);
        ui.label(egui::RichText::new("TensorRT 設定").strong());
        ui.add_space(4.0);

        if !state.trt_pack_installed {
            // pack 未インストール
            ui.colored_label(
                ui.visuals().error_fg_color,
                "❌ TensorRT パックが未インストールです",
            );
            ui.add_space(4.0);
            ui.label(
                "TensorRT 高速化パック (約 2.36 GB) を GitHub からダウンロードします。\n\
                 完了後、TensorRT がその場で自動的に有効になります。",
            );
            ui.add_space(8.0);
            if ui
                .button("TensorRT パックをダウンロード (即時実行)")
                .on_hover_text(
                    "確認画面で「開始」を押すとダウンロードします。\n\
                     OK / キャンセルとは無関係です。\n\n\
                     GitHub Releases から CUDA / cuDNN / TensorRT runtime と \
                     事前ビルド済み AI エンジンをダウンロードします (約 2.36 GB)。\n\
                     対応 GPU: RTX 30 / 40 / 50 シリーズ。",
                )
                .clicked()
            {
                state.trt_install_requested =
                    Some(crate::ai::tensorrt_installer::InstallOperation::Install);
            }
        } else {
            // pack インストール済み
            ui.colored_label(
                ui.visuals().text_color(),
                format!("✓ パック展開済み ({} MiB)", state.trt_pack_size_mib),
            );
            draw_trt_pack_update(ui, state);
            ui.add_space(8.0);

            // パック削除 / 再 DL 管理
            // 削除ボタンは pack 全体 (DLL + エンジンキャッシュ + INSTALL_OK) を消し、
            // 再起動なしでこのダイアログ上で「ダウンロード」フローへ戻る。
            // 削除/DL は OK/キャンセルとは独立な即時実行 (ファイル操作のため)。
            ui.label(format!(
                "エンジンキャッシュ: {} MiB",
                state.trt_engine_cache_size_mib
            ));
            ui.label(
                egui::RichText::new(
                    "(ドライバ更新後等にエラーが出る場合や再 DL を試したい場合は\n\
                     パックを削除すると、次のステップでダウンロードに戻れます)",
                )
                .small(),
            );
            ui.add_space(4.0);
            if ui
                .button("TensorRT パックを削除 (即時実行)")
                .on_hover_text(
                    "押すとすぐ実行されます。\n\
                     OK / キャンセルとは無関係です。",
                )
                .clicked()
            {
                state.trt_cache_delete_confirm_open = true;
            }
            // 確認ダイアログ
        }
    }
}

/// Cached VLM model/GPU view. All management work is dispatched by App.
pub(super) fn page_ai_caption(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.label("このモデルは「マニュアルに質問」の答えの文にも使います");
    anchored(ui, state, "ai-caption/manage", |ui, state| {
        let (download, remove, folder) =
            super::super::vlm_addon::draw_preferences(ui, &state.vlm_view);
        state.vlm_download_requested |= download;
        state.vlm_remove_requested |= remove;
        state.vlm_folder_requested |= folder;
    });
}

/// The page only edits a draft or records requests; file/model work belongs to App workers.
pub(super) fn page_ai_tagging(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "ai-tagging/manage", |ui, state| {
        let (download, remove, folder) =
            super::super::tagger_addon::draw_preferences(ui, &state.tagger_view);
        state.tagger_download_requested |= download;
        state.tagger_remove_requested |= remove;
        state.tagger_folder_requested |= folder;
    });
    ui.separator();
    ui.label(egui::RichText::new("表示するタグ").strong());
    ui.label("しきい値以上のタグを、確からしさの高い順に上限まで表示します。作成し直す必要はありません。");
    anchored(ui, state, "ai-tagging/threshold-general", |ui, state| {
        auto_tag_threshold(
            ui,
            "一般のしきい値",
            &mut state.settings.auto_tag_threshold_general,
        );
    });
    anchored(ui, state, "ai-tagging/threshold-character", |ui, state| {
        auto_tag_threshold(
            ui,
            "キャラクターのしきい値",
            &mut state.settings.auto_tag_threshold_character,
        );
    });
    anchored(ui, state, "ai-tagging/threshold-copyright", |ui, state| {
        auto_tag_threshold(
            ui,
            "作品名のしきい値",
            &mut state.settings.auto_tag_threshold_copyright,
        );
    });
    anchored(ui, state, "ai-tagging/cap-general", |ui, state| {
        auto_tag_cap(ui, "一般の上限", &mut state.settings.auto_tag_cap_general);
    });
    anchored(ui, state, "ai-tagging/cap-character", |ui, state| {
        auto_tag_cap(
            ui,
            "キャラクターの上限",
            &mut state.settings.auto_tag_cap_character,
        );
    });
    anchored(ui, state, "ai-tagging/cap-copyright", |ui, state| {
        auto_tag_cap(
            ui,
            "作品名の上限",
            &mut state.settings.auto_tag_cap_copyright,
        );
    });
    ui.weak("上限は項目ごとの数です。0 にするとその区分のタグを表示しません。");
    anchored(ui, state, "ai-tagging/name-mode", |ui, state| {
        use crate::settings::AutoTagNameMode;
        ui.label(egui::RichText::new("名前の表示").strong());
        ui.radio_value(
            &mut state.settings.auto_tag_name_mode,
            AutoTagNameMode::Japanese,
            "日本語名",
        );
        ui.radio_value(
            &mut state.settings.auto_tag_name_mode,
            AutoTagNameMode::English,
            "英語",
        );
        ui.radio_value(
            &mut state.settings.auto_tag_name_mode,
            AutoTagNameMode::Both,
            "両方 (日本語名と、ツールチップに英語)",
        );
        ui.weak("日本語名がないタグは英語で表示します。");
    });
    ui.separator();
    anchored(ui, state, "ai-tagging/dictionary-reload", |ui, state| {
        if ui
            .button("辞書を読み直す")
            .on_hover_text(
                "上書きの辞書をすぐに読み直します。OK / キャンセルとは無関係に反映されます。",
            )
            .clicked()
        {
            state.auto_tag_dictionary_reload_requested = true;
        }
    });
    anchored(ui, state, "ai-tagging/dictionary-folder", |ui, state| {
        if ui.button("上書きの辞書のフォルダを開く").clicked() {
            state.auto_tag_dictionary_folder_requested = true;
        }
        ui.weak("ja-overrides.json を編集すると、日本語名の変更や、付けないタグの指定ができます。");
    });
}

fn auto_tag_threshold(ui: &mut egui::Ui, label: &str, value: &mut f32) {
    let slider_label = label;
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(label);
        ui.add(
            crate::ui_helpers::PanelSlider::new(
                value,
                settings::AUTO_TAG_THRESHOLD_MIN..=settings::AUTO_TAG_THRESHOLD_MAX,
            )
            .id_salt(slider_label)
            .accessibility_label(slider_label)
            .fixed_decimals(2)
            .step_by(0.01),
        )
        .labelled_by(label.id);
    });
}

fn auto_tag_cap(ui: &mut egui::Ui, label: &str, value: &mut usize) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(label);
        ui.add(egui::DragValue::new(value).range(0..=usize::MAX).speed(1))
            .labelled_by(label.id);
    });
}

/// Depth addon shares the cached management controls with the VLM page.
pub(super) fn page_depth_addon(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "depth-addon/manage", |ui, state| {
        let (download, remove, folder) =
            super::super::depth_addon::draw_preferences(ui, &state.depth_view);
        state.depth_download_requested |= download;
        state.depth_remove_requested |= remove;
        state.depth_folder_requested |= folder;
    });
}

pub(super) fn page_manga_addon(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "manga-addon/manage", |ui, state| {
        let (download, remove, folder) =
            super::super::mangajanai_addon::draw_preferences(ui, &state.manga_view);
        state.manga_download_requested |= download;
        state.manga_remove_requested |= remove;
        state.manga_folder_requested |= folder;
        if let Some(engine) = &state.manga_view.engine {
            let (download, remove, folder) =
                super::super::mangajanai_addon::draw_engine_preferences(ui, engine);
            state.manga_engine_download_requested |= download;
            state.manga_engine_remove_requested |= remove;
            state.manga_engine_folder_requested |= folder;
        }
    });
}

pub(super) fn page_sana_colorize_addon(ui: &mut egui::Ui, state: &mut PreferencesState) {
    use crate::ai::sana_colorize::input::AiColorizeInputKind;
    (state.directml_display_starter)(ui.ctx());
    anchored(ui, state, "sana-colorize-addon/manage", |ui, state| {
        draw_ai_colorize_addon_preferences(ui, state, AiColorizeInputKind::Sana);
    });
    ui.separator();
    anchored(ui, state, "light-v6-colorize-addon/manage", |ui, state| {
        draw_ai_colorize_addon_preferences(ui, state, AiColorizeInputKind::LightV6);
    });
}

fn draw_ai_colorize_addon_preferences(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    model: crate::ai::sana_colorize::input::AiColorizeInputKind,
) {
    use crate::ai::sana_colorize::input::AiColorizeInputKind;
    let view = match model {
        AiColorizeInputKind::Sana => &state.sana_colorize_view,
        AiColorizeInputKind::LightV6 => &state.light_v6_colorize_view,
    };
    let (download, remove, folder) = super::super::sana_colorize_addon::draw_preferences_for(
        ui,
        view,
        state.settings.ai_feature_mode,
        model,
    );
    if download {
        state.sana_colorize_download_requested = Some(model);
    }
    if remove {
        state.sana_colorize_remove_requested = Some(model);
    }
    if folder {
        state.sana_colorize_folder_requested = Some(model);
    }
}

/// 編集用追加パック (オノマトペ向けフォント + 被写体分離モデル) の管理ページ。
/// `from_settings` の snapshot を表示し、実際の処理は App に要求する。
pub(super) fn page_editing_addon(ui: &mut egui::Ui, state: &mut PreferencesState) {
    use crate::editing_addon::AddonStatus;

    anchored(ui, state, "editing-addon/manage", |ui, state| {
        ui.label(egui::RichText::new("編集用追加ファイル").strong());
        ui.add_space(4.0);
        ui.label(
            "吹き出し・テキスト・オノマトペ機能と、補正レイヤーの被写体分離 (人物などの\n\
         切り抜き) で使う、追加フォントと AI モデルをまとめて管理します。\n\
         基本的なテキスト編集はこのパックが無くてもシステムフォントで利用できます。",
        );
        ui.add_space(8.0);

        match state.editing_addon_status.clone() {
            AddonStatus::Valid { version } => {
                ui.colored_label(
                    egui::Color32::from_rgb(100, 200, 100),
                    format!("✓ 導入済み (バージョン {version})"),
                );
                ui.add_space(8.0);
                ui.label(format!(
                    "ディスク使用量: 約 {} MiB",
                    state.editing_addon_size_mib
                ));
                crate::ai::model_footprint::draw_addon(
                    ui,
                    crate::ai::model_footprint::AddonKind::Editing,
                );
                ui.label(format!(
                    "含まれるフォント: {} 書体",
                    state.editing_addon_font_count
                ));
                if !state.editing_addon_subject_model.is_empty() {
                    ui.label(format!(
                        "被写体分離モデル: {}",
                        state.editing_addon_subject_model
                    ));
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .button("更新を確認・再ダウンロード")
                        .on_hover_text(
                            "配布一覧から最新の編集用追加パックを取得して導入し直します。\n\
                         OK / キャンセルとは無関係に、すぐにダウンロードフローへ進みます。",
                        )
                        .clicked()
                    {
                        state.start_editing_addon_install_requested = true;
                    }
                    if ui
                        .button("インストール先を開く")
                        .on_hover_text("追加ファイルの保存先フォルダを Explorer で開きます。")
                        .clicked()
                    {
                        state.open_editing_addon_folder_requested = true;
                    }
                });
                ui.add_space(8.0);
                if ui
                    .button("削除")
                    .on_hover_text(
                        "追加フォントと AI モデルを削除します。\n\
                     ユーザー追加フォントや保存済み編集データは消えません。",
                    )
                    .clicked()
                {
                    state.editing_addon_delete_confirm_open = true;
                }

                // 削除確認ダイアログ
            }
            AddonStatus::Missing => {
                ui.colored_label(egui::Color32::from_rgb(200, 160, 80), "未導入です");
                ui.add_space(6.0);
                ui.label(
                    "初めて編集機能へ入ったときにも確認ダイアログが出ますが、ここから\n\
                 先にダウンロードしておくこともできます (約 550 MB)。",
                );
                crate::ai::model_footprint::draw_addon(
                    ui,
                    crate::ai::model_footprint::AddonKind::Editing,
                );
                ui.add_space(10.0);
                if ui
                    .button("ダウンロード")
                    .on_hover_text(
                        "オノマトペ向けフォントと被写体分離モデルをダウンロードします。\n\
                     OK / キャンセルとは無関係に、すぐにダウンロードフローへ進みます。",
                    )
                    .clicked()
                {
                    state.start_editing_addon_install_requested = true;
                }
                ui.add_space(8.0);
                if ui
                    .button("インストール先を開く")
                    .on_hover_text("追加ファイルの保存先フォルダを Explorer で開きます。")
                    .clicked()
                {
                    state.open_editing_addon_folder_requested = true;
                }
            }
            AddonStatus::Corrupt(msg) => {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 100, 100),
                    "⚠ 導入データが壊れています",
                );
                ui.add_space(4.0);
                ui.label(msg);
                ui.add_space(10.0);
                ui.label("再ダウンロードすると修復できます。");
                crate::ai::model_footprint::draw_addon(
                    ui,
                    crate::ai::model_footprint::AddonKind::Editing,
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("再ダウンロード").clicked() {
                        state.start_editing_addon_install_requested = true;
                    }
                    if ui.button("インストール先を開く").clicked() {
                        state.open_editing_addon_folder_requested = true;
                    }
                });
            }
        }
    });
}

pub(super) fn reset_epub_file_handling(settings: &mut crate::settings::Settings) {
    settings.epub_file_handling = crate::settings::EpubFileHandling::default();
}

pub(super) fn book_cover_only_setting(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.checkbox(
        &mut state.settings.cache_book_cover_only,
        "本 (ZIP・PDF など) は表紙のサムネイルだけ保存する",
    );
    ui.label(
        egui::RichText::new(
            "本棚に並ぶ表紙 (先頭ページ、または代表に固定した画像) だけを保存し、本の中のページのサムネイルは保存しません。\n\
             容量を抑えられますが、本を開き直したときなどにページ一覧の表示が遅くなることがあります。保存済みのキャッシュは消えません。\n\
             次にフォルダや本を開いたときから反映されます。",
        )
        .small()
        .weak(),
    );
}

pub(super) fn page_cache(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.label(
        "サムネイルキャッシュをいつ生成するかを指定します。\n\
         Off にしても既存のキャッシュは引き続き読み込まれます。",
    );
    ui.add_space(8.0);

    anchored(ui, state, "cache/mode", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("モード").strong());
        ui.add_space(4.0);
        for policy in [CachePolicy::Off, CachePolicy::Auto, CachePolicy::Always] {
            if ui.radio(s.cache_policy == policy, policy.label()).clicked() {
                s.cache_policy = policy;
            }
        }
    });

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);

    anchored(ui, state, "cache/book-cover-only", book_cover_only_setting);
    ui.add_space(8.0);

    let auto_active = state.settings.cache_policy == CachePolicy::Auto;

    ui.add_enabled_ui(auto_active, |ui| {
        anchored(ui, state, "cache/auto-time", |ui, state| {
            let s = &mut state.settings;
            ui.label(egui::RichText::new("Auto モードのしきい値").strong());
            ui.add_space(4.0);

            let label = ui.label("時間しきい値 (decode + display の合計がこれ以上ならキャッシュ):");
            ui.add(
                crate::ui_helpers::PanelSlider::new(
                    &mut s.cache_threshold_ms,
                    crate::settings_transfer::stage1::CACHE_THRESHOLD_MIN_MS
                        ..=crate::settings_transfer::stage1::CACHE_THRESHOLD_MAX_MS,
                )
                .accessibility_label(
                    "時間しきい値 (decode + display の合計がこれ以上ならキャッシュ):",
                )
                .step_by(5.0)
                .suffix(" ms"),
            )
            .labelled_by(label.id);
            ui.label("  小さいほど多くキャッシュ。25 ms 推奨。");
        });

        ui.add_space(8.0);

        anchored(ui, state, "cache/auto-size", |ui, state| {
            let s = &mut state.settings;
            let label = ui.label("サイズしきい値 (このサイズ以上は無条件キャッシュ):");
            let mut size_mb = (s.cache_size_threshold_bytes as f64) / 1_000_000.0;
            if ui
                .add(
                    crate::ui_helpers::PanelSlider::new(
                        &mut size_mb,
                        (crate::settings_transfer::stage1::CACHE_THRESHOLD_MIN_BYTES as f64
                            / 1_000_000.0)
                            ..=(crate::settings_transfer::stage1::CACHE_THRESHOLD_MAX_BYTES as f64
                                / 1_000_000.0),
                    )
                    .accessibility_label("サイズしきい値 (このサイズ以上は無条件キャッシュ):")
                    .step_by(0.5)
                    .suffix(" MB"),
                )
                .labelled_by(label.id)
                .changed()
            {
                s.cache_size_threshold_bytes = (size_mb * 1_000_000.0) as u64;
            }
            ui.label("  2 MB 推奨。これ以上の重い画像が確実にキャッシュされます。");
        });

        ui.add_space(8.0);

        anchored(ui, state, "cache/auto-kinds", |ui, state| {
            let s = &mut state.settings;
            ui.checkbox(
                &mut s.cache_webp_always,
                "既存 .webp は常にキャッシュ (処理が重いため推奨)",
            );
            ui.checkbox(
                &mut s.cache_pdf_always,
                "PDF ページは常にキャッシュ (処理が重いため推奨)",
            );
            ui.checkbox(
                &mut s.cache_zip_always,
                "ZIP 内画像は常にキャッシュ (処理が重いため推奨)",
            );
        });
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    anchored(ui, state, "cache/edit-preview", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("編集結果のプレビューキャッシュ").strong());
        ui.add_space(4.0);
        ui.checkbox(
            &mut s.edit_preview_cache_enabled,
            "編集結果をサムネイル一覧に保持する",
        );
        ui.label(
        egui::RichText::new(
            "編集を閉じたときや別ページへ移動したとき、消しゴム・補正レイヤー・隠蔽加工・テキスト／スタンプ・切り取りの結果を派生 WebP として保存します。\n\
             色調補正は一覧表示時に適用し、最終AI・ポストフィルタは含めません。元画像と非破壊編集データは変更しません。画質は高品質（最大辺 2048 px）固定です。",
        )
        .small()
        .weak(),
    );
        const EDIT_PREVIEW_BYTES_PER_MB: u64 = 1_000_000;
        let mut edit_preview_limit_mb = s
            .edit_preview_cache_max_bytes
            .saturating_add(EDIT_PREVIEW_BYTES_PER_MB - 1)
            / EDIT_PREVIEW_BYTES_PER_MB;
        edit_preview_limit_mb = edit_preview_limit_mb.max(1);
        ui.add_enabled_ui(s.edit_preview_cache_enabled, |ui| {
            if ui
                .horizontal(|ui| {
                    let label = ui.label("容量上限:");
                    ui.add(
                        egui::DragValue::new(&mut edit_preview_limit_mb)
                            .range(
                                (crate::settings_transfer::stage1::EDIT_CACHE_MIN_BYTES / 1_000_000)
                                    ..=(crate::settings_transfer::stage1::EDIT_CACHE_MAX_BYTES
                                        / 1_000_000),
                            )
                            .speed(100.0)
                            .suffix(" MB"),
                    )
                    .labelled_by(label.id)
                })
                .inner
                .changed()
            {
                s.edit_preview_cache_max_bytes =
                    edit_preview_limit_mb.saturating_mul(EDIT_PREVIEW_BYTES_PER_MB);
            }
        });
        ui.label(
            egui::RichText::new("OFF にして OK を押すと、この派生キャッシュは削除されます。")
                .small()
                .weak(),
        );
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    anchored(ui, state, "cache/archive-handling", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("変換済みアーカイブキャッシュ").strong());
        ui.add_space(4.0);
        ui.label(
            "RAR / 7z / LZH から作成した ZIP キャッシュの容量上限です。\n\
         上限を超えた場合、次回の変換完了後に最終アクセスが古いものから削除します。",
        );
        ui.add_space(6.0);
        ui.label(egui::RichText::new("RAR / 7z / LZH の処理").strong());
        let mut archive_handling = s.archive_file_handling_resolved();
        for &handling in ArchiveFileHandling::all_user_visible() {
            if ui
                .radio_value(&mut archive_handling, handling, handling.label())
                .on_hover_text(handling.description())
                .changed()
            {
                s.set_archive_file_handling(archive_handling);
            }
        }
        ui.label(
        egui::RichText::new(
            "「無視する」では、一覧・フォルダ移動・ZIP 内の入れ子変換提案で RAR / 7z / LZH を扱いません。",
        )
        .small()
        .weak(),
    );
    });
    ui.add_space(8.0);
    anchored(ui, state, "cache/epub-handling", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("EPUB の処理").strong());
        for &handling in crate::settings::EpubFileHandling::all() {
            ui.radio_value(&mut s.epub_file_handling, handling, handling.label())
                .on_hover_text(handling.description());
        }
        if ui.button("既定値に戻す").clicked() {
            reset_epub_file_handling(s);
        }
        ui.label(
            egui::RichText::new(
                "「無視する」では、EPUB を一覧・フォルダ移動の対象にせず、変換済みの本も開きません。",
            )
            .small()
            .weak(),
        );
    });
    ui.add_space(8.0);
    anchored(ui, state, "cache/archive-limit", |ui, state| {
        let s = &mut state.settings;
        let mut archive_limit_enabled = s.archive_cache_max_bytes > 0;
        const ARCHIVE_CACHE_LIMIT_BYTES_PER_MB: u64 = 1_000_000;
        if ui
            .checkbox(&mut archive_limit_enabled, "容量上限を有効にする")
            .changed()
        {
            s.archive_cache_max_bytes = if archive_limit_enabled {
                crate::settings::DEFAULT_ARCHIVE_CACHE_MAX_BYTES
            } else {
                0
            };
        }
        if archive_limit_enabled {
            let mut limit_mb = (s
                .archive_cache_max_bytes
                .saturating_add(ARCHIVE_CACHE_LIMIT_BYTES_PER_MB - 1)
                / ARCHIVE_CACHE_LIMIT_BYTES_PER_MB)
                .max(1);
            if ui
                .horizontal(|ui| {
                    let label = ui.label("上限:");
                    ui.add(
                        egui::DragValue::new(&mut limit_mb)
                            .range(
                                (crate::settings_transfer::stage1::ARCHIVE_CACHE_MIN_BYTES
                                    / 1_000_000)
                                    ..=(crate::settings_transfer::stage1::ARCHIVE_CACHE_MAX_BYTES
                                        / 1_000_000),
                            )
                            .speed(100.0)
                            .suffix(" MB"),
                    )
                    .labelled_by(label.id)
                })
                .inner
                .changed()
            {
                s.archive_cache_max_bytes =
                    limit_mb.saturating_mul(ARCHIVE_CACHE_LIMIT_BYTES_PER_MB);
            }
            ui.label(format!(
                "現在の上限: {} MB",
                crate::ui_helpers::format_count(limit_mb)
            ));
        } else {
            ui.label("現在の上限: 無制限");
        }
    });
}

/// 検索インデックスの起動時確認と速度プロファイル設定ページ。
///
/// `IndexerSpeedProfile` は `GlobalIoSemaphore` の permit 数を決める。
/// 値の変更は **次回起動時に反映** される (ランタイム差し替えは `sync_with_favorites`
/// でも反映されないので現状は再起動が必要)。
pub(super) fn page_indexer_speed(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;
    use crate::settings::IndexerSpeedProfile;
    anchored(ui, state, "indexer/offline-change-scan", |ui, state| {
        crate::ui_helpers::draw_offline_change_scan_setting(
            ui,
            &mut state.settings.skip_offline_change_scan,
        );
        ui.label(
            egui::RichText::new("[今すぐ確認] は「お気に入り > 編集」にあります。")
                .weak()
                .size(11.0),
        );
    });
    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    anchored(ui, state, "indexer/speed", |ui, state| {
        ui.label(
        shortcut_keymap.ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch).map(|key| format!("{key} グローバルメタ検索用のバックグラウンドインデクサの速度を設定します。\n\
         I/O 同時実行数 (permit 数) を切り替えて、UI 応答性とインデックス速度のバランスを調整します。")).unwrap_or_default(),
    );
        ui.add_space(8.0);
        ui.label(egui::RichText::new("速度プロファイル").strong());
        ui.add_space(4.0);

        let s = &mut state.settings;
        for profile in IndexerSpeedProfile::all() {
            let selected = s.indexer_speed_profile == *profile;
            if ui.radio(selected, profile.label()).clicked() {
                s.indexer_speed_profile = *profile;
            }
        }

        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "※ 速度プロファイルの変更は次回起動時に反映されます。\n\
             ※ PDF ワーカー / サムネイル読み込みとも I/O を共有するため、\n  \
             High にするとインデックス中に通常操作がもたつく可能性があります。\n\
             ※ 未使用で放置してもアクティブなインデクサが無ければ I/O は消費しません。\n\
             ※ 索引化の対象はお気に入りごとに選べます (「お気に入り > 編集」ダイアログ)。",
            )
            .weak()
            .size(11.0),
        );
    });
}

/// v0.9: タスクトレイ常駐設定ページ。
///
/// お気に入りダイアログにも同じ項目があるが、環境設定側は「全体設定を探したとき
/// にここでも見つかる」ことを意図した冗長配置。両者は `settings` の同じフィールドを
/// 参照するので片方を変更すればもう片方も同期する。
pub(super) fn page_tray_residency(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "tray/residency", |ui, state| {
        let s = &mut state.settings;
        ui.label(
            "閉じるボタンを押したときのアプリ終了挙動と、常駐中のインデックス処理を制御します。",
        );
        ui.add_space(10.0);

        ui.label(egui::RichText::new("閉じるボタンの挙動").strong());
        ui.add_space(4.0);
        ui.checkbox(
            &mut s.minimize_to_tray_on_close,
            "アプリを閉じる代わりに、タスクトレイに常駐する",
        )
        .on_hover_text(
            "OFF (既定): [×] でアプリ終了。終了中の変更を次回起動時に確認するかは\n\
         「ライブラリ > 検索インデックス」で選べます。\n\
         ON: [×] でウィンドウを隠してタスクトレイに常駐。ファイル変更を\n\
         追い続けるため、次回開いたときは最新のインデックスがそのまま使えます。\n\
         終了はタスクトレイアイコンを右クリックして「終了」を選んでください。",
        );
    });
    ui.add_space(12.0);

    anchored(ui, state, "tray/pause-indexer", |ui, state| {
        let s = &mut state.settings;
        ui.add_enabled_ui(s.minimize_to_tray_on_close, |ui| {
            ui.label(egui::RichText::new("常駐中のインデックス更新").strong());
            ui.add_space(4.0);
            ui.checkbox(
                &mut s.pause_indexer_while_minimized,
                "常駐中はインデックス更新を一時停止する",
            )
            .on_hover_text(
                "OFF (既定): 常駐中もファイル監視と初回スキャンを続けます。\n\
             ON: 常駐中は全て止め、ウィンドウを開いた瞬間に再開します (溜まっていた\n\
             ファイル変更もそこで順次処理)。\n\n\
             OFF でも常駐中は I/O 並列度が自動で 1 に絞られるので、ゲームや動画再生など\n\
             他アプリの I/O 負荷が気になる場合でも普通は OFF のままで問題ありません。",
            );
        });
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(
            "※ タスクトレイ常駐はトレイアイコンからの「開く / 常駐時のスキャンを一時停止 / 終了」\n  \
             メニューでも操作できます。\n\
             ※ トレイアイコン左クリックでウィンドウが復帰します。",
        )
        .weak()
        .size(11.0),
    );
}

/// レーティング ★ の XMP 書き込み設定ページ。opt-in。
/// ファイル書き換えを伴う機能なので、タグ設定と同じく UI で明示的に ON にしないと動かない。
pub(super) fn page_rating(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;
    anchored(ui, state, "rating/xmp", |ui, state| {
        let s = &mut state.settings;

        ui.label(
            format!("{}★をファイル内の XMP `xmp:Rating` にも書き込むか設定します。\nファイル移動後もレーティングを保持したい場合に有効にしてください。", {
                let keys = (1..=5).filter_map(|stars| shortcut_keymap.first_rating_chord_label(false, stars)).collect::<Vec<_>>();
                if keys.is_empty() { String::new() } else {
                    let text = if keys == ["F1", "F2", "F3", "F4", "F5"] { format!("{}〜{}", keys[0], keys[4]) } else { keys.join("/") };
                    format!("{text} で付与する")
                }
            }),
        );
        ui.add_space(10.0);

        ui.checkbox(
            &mut s.write_rating_to_xmp,
            "レーティングを XMP にも書き込む",
        )
        .on_hover_text(
            "OFF (既定): レーティングはアプリ内データベースだけに保存。ファイルは非破壊。\n\
         ファイルを別フォルダに移動すると★は失われます (アプリはパスで管理するため)。\n\
         ON: ★ を付けるたびにファイル内の XMP `xmp:Rating` も更新します。\n\
         Lightroom / Windows エクスプローラー「評価」列など、XMP 対応ソフトで同じ★が見えます。",
        );

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(6.0);

        ui.label(egui::RichText::new("有効化した場合の注意").strong());
        ui.add_space(4.0);
        ui.label(format!(
            "・対応形式は JPEG / PNG / WebP のみです。\n  \
         それ以外 (RAW / HEIC / AVIF / TIFF / ZIP 内画像 / PDF ページ等) は従来通り\n  \
         アプリ内データベースだけに保存されるため、別フォルダへ移動すると★は失われます。\n\
         ・★ を付け外しするたびにファイル本体が書き換わり、更新日時が新しくなります。\n\
         ・フォルダやコンテナ (ZIP / PDF) 本体{rating_keys}★は、\n  \
         書き込み先が無いため常にアプリ内データベースのみです (この設定と無関係)。",
            rating_keys = shortcut_keymap.container_rating_phrase()
        ));

        ui.add_space(10.0);
        ui.label(
        egui::RichText::new(
            "※ 書き込みに失敗した場合 (読み取り専用・排他ロック等) は画面右下にトーストで通知します。\n\
             その場合も★自体はアプリ内データベースには反映済みです。",
        )
        .weak()
        .size(11.0),
    );
    });
}

/// バージョン更新確認の設定ページ。
/// ON で起動時 + 24 時間ごとに GitHub Releases API を叩いて新バージョンを確認する。
pub(super) fn page_update_check(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "update/automatic", |ui, state| {
        let s = &mut state.settings;
        ui.label(
            "起動時と 24 時間ごとに新しいバージョンが公開されていないか確認します。\n\
         新バージョンを検出するとメニューバーに通知バッジが表示されます。",
        );
        ui.add_space(10.0);

        ui.checkbox(
            &mut s.update_check_enabled,
            "新バージョンを自動的に確認する",
        )
        .on_hover_text(
            "ON (既定): 起動時と 24 時間ごとに GitHub のリリースページに問い合わせ。\n\
             OFF: 自動確認を行いません。ヘルプメニューの「更新を確認…」で手動確認は可能。",
        );

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(
                "通信先: api.github.com (HTTPS、未認証)。\n\
             失敗 (オフライン等) は通知せず黙って終了します。\n\
             問い合わせ内容はバージョン情報のみで、ユーザーデータは送信しません。",
            )
            .size(11.0)
            .color(ui.visuals().weak_text_color()),
        );

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(6.0);
    });
    if let Some(ref skipped) = state.settings.update_check_dismissed_version.clone() {
        ui.label(format!("現在「{skipped}」の通知は非表示にしています。"));
        if ui.button("通知を再度有効にする").clicked() {
            state.settings.update_check_dismissed_version = None;
        }
        ui.add_space(8.0);
    }

    ui.label(
        egui::RichText::new(format!("現在のバージョン: v{}", env!("CARGO_PKG_VERSION"))).size(12.0),
    );
    ui.add_space(4.0);
    anchored(ui, state, "update/releases", |ui, _state| {
        if ui.button("リリース履歴を開く").clicked() {
            crate::ui_helpers::open_url(crate::update_check::releases_page_url());
        }
    });
}

pub(super) fn draw_video_bar_visibility_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    ui.label(egui::RichText::new("再生画面のバー").strong());
    ui.add_space(4.0);
    ui.label("動画の上部バーと、下部バー・シークストリップを固定表示できます。");
    ui.add_space(6.0);

    ui.checkbox(&mut settings.video_top_bar_locked, "上部情報バーを固定表示");
    ui.small("ON のときは再生画面上端に情報バー領域を確保し、映像をその下の領域にフィットします。上部情報バー端の鍵アイコンからも切り替えできます。");
    let mut bottom_lock = settings.video_bottom_lock();
    let mut seek_bar_locked = bottom_lock.bar_locked();
    if ui
        .checkbox(&mut seek_bar_locked, "下部シークバーを固定表示")
        .changed()
    {
        bottom_lock = bottom_lock.with_bar(seek_bar_locked);
        settings.set_video_bottom_lock(bottom_lock);
    }
    ui.small("ON のときは再生画面下端にシークバー領域を確保し、映像をその上の領域にフィットします。下部シークバー端の鍵アイコンからも切り替えできます。");
    let mut seek_strip_locked = bottom_lock.strip_locked();
    if ui
        .checkbox(&mut seek_strip_locked, "シークストリップを固定表示")
        .changed()
    {
        settings.set_video_seek_strip_locked(seek_strip_locked);
    }
    ui.small("ON にするとストリップを開いたままにし、下部シークバーも固定して、ストリップの領域を映像から除外します。ストリップ右上の鍵アイコンからも切り替えできます。");
    ui.small("固定バーと映像の間隔は、静止画フルスクリーンと共通の余白設定を使います。");
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let combo = egui::ComboBox::from_id_salt("マウスオーバーのサムネイル")
            .selected_text(settings.video_seek_hover_preview_mode.label())
            .show_ui(ui, |ui| {
                for mode in crate::settings::VideoSeekHoverPreviewMode::ALL {
                    ui.selectable_value(
                        &mut settings.video_seek_hover_preview_mode,
                        mode,
                        mode.label(),
                    );
                }
            });
        combo
            .response
            .labelled_by(ui.label("マウスオーバーのサムネイル").id);
    });
    ui.horizontal_wrapped(|ui| {
        let combo = egui::ComboBox::from_id_salt("サムネイルストリップ表示中の通常シークバー")
            .selected_text(settings.video_seek_bar_with_strip.label())
            .show_ui(ui, |ui| {
                for mode in crate::settings::VideoSeekBarWithStrip::ALL {
                    ui.selectable_value(
                        &mut settings.video_seek_bar_with_strip,
                        mode,
                        mode.label(),
                    );
                }
            });
        combo
            .response
            .labelled_by(ui.label("サムネイルストリップ表示中の通常シークバー").id);
    });
}

pub(super) fn draw_video_click_play_pause_setting(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.checkbox(
        &mut settings.video_click_toggles_playback,
        "動画・音楽の画面のクリックで再生 / 一時停止する",
    );
    ui.small("OFF にすると、画面のクリック・タップでは再生 / 一時停止しません。操作バーの再生ボタン、キー、リング、ゲームパッドはそのまま使えます。音楽の波形のクリックは、この設定に関係なく再生位置の移動です。");
}

pub(super) fn page_video(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "video/audio-output", |ui, state| {
        super::audio_output::draw(ui, &mut state.settings, &mut state.audio_output_devices);
    });
    {
        anchored(ui, state, "video/hardware-decode", |ui, state| {
            let s = &mut state.settings;

            ui.label(egui::RichText::new("ハードウェアデコード").strong());
            ui.add_space(4.0);
            ui.label(
            "GPU の動画デコード機能 (Direct3D 11) を使って HEVC / 4K 動画の CPU 負荷を下げます。\n\
         D3D11VA 非対応のコーデックは CPU デコードで再生し、対応コーデックの初期化失敗はエラーとして表示します。",
        );
            ui.add_space(6.0);
            ui.checkbox(&mut s.video_hw_decode, "ハードウェアデコードを有効にする")
            .on_hover_text(
                "ON (既定): 対応コーデックは GPU でデコード。D3D11VA 非対応コーデックは CPU でデコード。\n\
         OFF: 常に CPU でデコード。\n\
         切り替え後は次に開く動画から反映されます。",
            );
        });

        ui.add_space(12.0);
        anchored(ui, state, "video/deinterlace", |ui, state| {
            let s = &mut state.settings;
            ui.label(egui::RichText::new("デインターレース").strong());
            ui.add_space(4.0);
            ui.label(
                "インターレース動画の横縞ノイズを、FFmpeg の bwdif フィルタで表示前に補正します。",
            );
            ui.add_space(6.0);
            egui::ComboBox::from_label("デインターレース")
                .selected_text(s.video_deinterlace.label())
                .show_ui(ui, |ui| {
                    for &mode in crate::settings::VideoDeinterlaceMode::all() {
                        ui.selectable_value(&mut s.video_deinterlace, mode, mode.label());
                    }
                });
            ui.label(
            egui::RichText::new("自動: インターレースとしてデコードされたフレームだけ補正。切り替え後は次に開く動画から反映されます。")
                .small(),
        );
        });

        ui.add_space(12.0);
        anchored(ui, state, "video/bar-visibility", |ui, state| {
            draw_video_bar_visibility_settings(ui, &mut state.settings);
        });

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        ui.label(egui::RichText::new("再生").strong());
        ui.add_space(4.0);
        anchored(ui, state, "video/click-play-pause", |ui, state| {
            draw_video_click_play_pause_setting(ui, &mut state.settings);
        });
        ui.add_space(8.0);
        anchored(ui, state, "video/seek-steps", |ui, state| {
            let s = &mut state.settings;
            ui.label("相対シークの秒数");
            ui.horizontal_wrapped(|ui| {
                for (label, value) in [
                    ("小", &mut s.video_seek_small_secs),
                    ("中", &mut s.video_seek_medium_secs),
                    ("大", &mut s.video_seek_large_secs),
                ] {
                    let label = ui.label(label);
                    ui.add(
                        egui::DragValue::new(value)
                            .range(
                                crate::settings::VIDEO_SEEK_SECONDS_MIN
                                    ..=crate::settings::VIDEO_SEEK_SECONDS_MAX,
                            )
                            .suffix(" 秒"),
                    )
                    .labelled_by(label.id);
                }
            });
            ui.small("キー、リング、マウスジェスチャ、ゲームパッド、動画の左右タップで選んだ小・中・大シークに共通です。");
        });
        ui.add_space(8.0);
        anchored(ui, state, "video/normal-wheel", |ui, state| {
            draw_video_normal_wheel_action_settings(ui, &mut state.settings);
        });
        ui.add_space(8.0);
        anchored(ui, state, "video/loop", |ui, state| {
            let s = &mut state.settings;
            ui.horizontal(|ui| {
                let label = ui.label("ループ再生:");
                let mut current = s.video_loop_mode;
                egui::ComboBox::from_id_salt("video_loop_mode")
                    .selected_text(current.label())
                    .show_ui(ui, |ui| {
                        for mode in crate::settings::VideoLoopMode::all() {
                            ui.selectable_value(&mut current, *mode, mode.label());
                        }
                    })
                    .response
                    .labelled_by(label.id);
                if current != s.video_loop_mode {
                    s.video_loop_mode = current;
                    // 旧 bool 設定も新モードと矛盾しないよう同期 (古いコード誤読対策)。
                    s.video_loop = !matches!(current, crate::settings::VideoLoopMode::Off);
                }
            });
        });
        anchored(ui, state, "video/speed-cycle", |ui, state| {
            let s = &mut state.settings;
            s.video_speed_cycle =
                crate::settings::sanitized_video_speed_cycle(&s.video_speed_cycle);
            ui.label("速度の順送り");
            ui.horizontal_wrapped(|ui| {
                for speed in crate::video::clock::PLAYBACK_SPEED_CHOICES {
                    let mut selected = s.video_speed_cycle.contains(&speed);
                    let enabled = !selected || s.video_speed_cycle.len() > 2;
                    if ui
                        .add_enabled(
                            enabled,
                            egui::Checkbox::new(
                                &mut selected,
                                crate::video::clock::format_playback_speed(speed),
                            ),
                        )
                        .changed()
                    {
                        if selected {
                            s.video_speed_cycle.push(speed);
                        } else {
                            s.video_speed_cycle.retain(|value| *value != speed);
                        }
                        s.video_speed_cycle =
                            crate::settings::sanitized_video_speed_cycle(&s.video_speed_cycle);
                    }
                }
            });
            ui.small("順送りのキーで、選んだ速度を小さい順に切り替えます。");
        });
        anchored(ui, state, "video/start-muted", |ui, state| {
            let s = &mut state.settings;
            ui.checkbox(&mut s.video_start_muted, "起動直後はミュートで開始");
        });

        ui.add_space(8.0);
        anchored(ui, state, "video/default-volume", |ui, state| {
            let s = &mut state.settings;
            ui.horizontal(|ui| {
                let mut vol_pos = crate::settings::video_volume_linear_to_fader_pos(s.video_volume);
                let response = ui.add(
                    crate::ui_helpers::PanelSlider::new(&mut vol_pos, 0.0..=1.0)
                        .text("既定音量")
                        .show_value(false)
                        .clamping(egui::SliderClamping::Always),
                );
                if response.changed() {
                    s.video_volume = crate::settings::video_volume_fader_pos_to_linear(vol_pos);
                }
                ui.label(crate::settings::format_video_volume_db(s.video_volume));
            });
        });

        ui.add_space(8.0);
        anchored(ui, state, "video/seek-thumbnail-tolerance", |ui, state| {
            let s = &mut state.settings;
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("シーク時のズレ許容 (秒)");
                ui.add(
                    egui::DragValue::new(&mut s.video_seek_thumbnail_tolerance_secs)
                        .range(
                            crate::settings::VIDEO_SEEK_THUMBNAIL_TOLERANCE_MIN_SECS
                                ..=crate::settings::VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS,
                        )
                        .speed(0.1)
                        .fixed_decimals(1),
                )
                .labelled_by(label.id);
            });
            ui.label(
                egui::RichText::new(
                    "大きいほどシークバーのプレビューが早く表示されます。0.0 は位置の正確さを優先します。\n\
                     大きめの値で構いません。迷ったら大きめにしてください。値を上げても、実際のズレはその動画で利用できる近い画像までに限られます。",
                )
                .small(),
            );
        });

        ui.add_space(8.0);
        anchored(ui, state, "video/seek-strip-height", |ui, state| {
            draw_video_seek_strip_height_settings(ui, &mut state.settings);
        });

        ui.add_space(8.0);
        anchored(ui, state, "video/seek-preview-size", |ui, state| {
            draw_video_seek_preview_size_settings(ui, &mut state.settings);
        });

        ui.add_space(8.0);
        anchored(ui, state, "video/seek-strip-cycle", |ui, state| {
            let s = &mut state.settings;
            ui.label("シークストリップをキーで切り替えるときに通す表示");
            let mut cycle = s.video_seek_strip_cycle;
            for showing in crate::video::seek_strip_layout::SEEK_STRIP_SHOWING_ORDER {
                let mut enabled = cycle.contains(showing);
                if ui.checkbox(&mut enabled, showing.label()).changed() {
                    cycle.set(showing, enabled);
                }
            }
            // 全部外すとキーが無反応になるので、その場で既定へ戻す。
            s.video_seek_strip_cycle = cycle.normalized();
            ui.label(
                egui::RichText::new(
                    "外した表示もシークバー右下のボタンのメニューからは選べます。すべて外した場合は「場面 (周辺)」だけが有効に戻ります。",
                )
                .small(),
            );
        });

        ui.add_space(8.0);
        anchored(ui, state, "video/seek-strip-interval", |ui, state| {
            let s = &mut state.settings;
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("シークストリップの画像間隔");
                egui::ComboBox::from_id_salt("video_seek_strip_min_interval")
                    .selected_text(crate::video::seek_strip::format_seek_strip_range_value(
                        crate::settings::VideoSeekStripMode::Thumbnails,
                        s.video_seek_strip_min_interval_secs,
                    ))
                    .show_ui(ui, |ui| {
                        for &step in crate::video::seek_strip::THUMBNAIL_RANGE_STEPS_SECS {
                            ui.selectable_value(
                                &mut s.video_seek_strip_min_interval_secs,
                                step,
                                crate::video::seek_strip::format_seek_strip_range_value(
                                    crate::settings::VideoSeekStripMode::Thumbnails,
                                    step,
                                ),
                            );
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
            ui.label(
                egui::RichText::new(
                    "大きいほど、ストリップ 1 画面でより長い時間を見渡せるため、大まかな位置を探す用途に向きます。",
                )
                .small(),
            );
        });

        ui.add_space(8.0);
        anchored(ui, state, "video/seek-strip-waveform-span", |ui, state| {
            let s = &mut state.settings;
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("音声波形で見渡す範囲");
                egui::ComboBox::from_id_salt("video_seek_strip_waveform_span")
                    .selected_text(crate::video::seek_strip::format_seek_strip_range_value(
                        crate::settings::VideoSeekStripMode::Waveform,
                        s.video_seek_strip_waveform_span_secs,
                    ))
                    .show_ui(ui, |ui| {
                        for &step in crate::video::seek_strip::WAVEFORM_RANGE_STEPS_SECS {
                            ui.selectable_value(
                                &mut s.video_seek_strip_waveform_span_secs,
                                step,
                                crate::video::seek_strip::format_seek_strip_range_value(
                                    crate::settings::VideoSeekStripMode::Waveform,
                                    step,
                                ),
                            );
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
            ui.label(
                egui::RichText::new(
                    "大きいほど、音声波形で動画の長い範囲を一度に見渡せます。初めて表示するまでの時間は長くなります。",
                )
                .small(),
            );
        });

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);
        ui.label(egui::RichText::new("リモート動画ストリーミング").strong());
        ui.add_space(4.0);
        anchored(ui, state, "video/remote-streaming", |ui, state| {
            let s = &mut state.settings;
            ui.checkbox(
                &mut s.remote_video_streaming_enabled,
                "リモート端末への動画配信を有効にする",
            );
        });

        // 再生位置レジューム (続き/先頭の切替・位置クリア) は「履歴と復元」ページに集約。
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);
    }

    anchored(ui, state, "video/effetune-input-limit", |ui, state| {
        draw_effetune_input_limit_settings(ui, &mut state.settings);
    });
    anchored(ui, state, "video/effetune-auto-open", |ui, state| {
        draw_effetune_auto_open_settings(ui, &mut state.settings);
    });
    anchored(ui, state, "video/effetune-taskbar", |ui, state| {
        draw_effetune_taskbar_settings(ui, &mut state.settings);
    });
    anchored(ui, state, "video/effetune-minimized", |ui, state| {
        draw_effetune_minimized_settings(ui, &mut state.settings);
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);
    });

    anchored(ui, state, "video/normalize-cache", |ui, state| {
        draw_audio_normalize_cache_controls(ui, state);
    });

    // VST3 プラグイン処理は専用ページ "VST3 プラグイン" に分離した (= ユーザー要望
    // 「環境設定の中に新しい項目」)。動画タブには出さない。
}

pub(super) fn page_creative_lut(ui: &mut egui::Ui, state: &mut PreferencesState) {
    state.poll_creative_lut_import();

    anchored(ui, state, "lut/manage", |ui, state| {
        ui.label(
            "静止画と動画のプレビューに使う Creative 3D LUT を管理します。\n\
         すぐに使える組み込みプリセットに加えて、一般的な .cube（LUT_3D_SIZE）を\
         追加できます。入力色空間の変換用ではなく、通常の表示結果へ好みのルックを\
         加える用途です。",
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "追加したLUTはアプリのデータフォルダーへコピーします。登録後は元ファイルを\
             移動・削除しても利用できます。",
            )
            .small()
            .weak(),
        );
        ui.add_space(10.0);

        let importing = state.creative_lut_import_rx.is_some();
        if ui
            .add_enabled(!importing, egui::Button::new(".cube LUTを追加…"))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("3D LUT", &["cube"])
                .pick_file()
        {
            state.start_creative_lut_import(path, ui.ctx());
        }
        if let Some(message) = state.creative_lut_message.as_deref() {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(message).small());
        }
    });

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(6.0);

    anchored(ui, state, "lut/display-name", |ui, state| {
        let mut remove = None;
        for (index, entry) in state.settings.creative_luts.iter_mut().enumerate() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                if let Some(builtin) = entry.builtin {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(&entry.name).strong());
                        ui.label(
                            egui::RichText::new("組み込みプリセット")
                                .small()
                                .color(ui.visuals().selection.bg_fill),
                        );
                    });
                    ui.label(egui::RichText::new(builtin.description()).small().weak());
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("表示名:");
                        crate::ime_focus::add_singleline(ui, &mut entry.name, None, |edit| {
                            edit.desired_width(220.0).hint_text("LUT名")
                        });
                        if ui.button("登録解除").clicked() {
                            remove = Some(index);
                        }
                    });
                    let managed_path = entry
                        .managed_path()
                        .expect("user LUT always has a managed path");
                    ui.label(
                        egui::RichText::new(format!("管理コピー: {}", managed_path.display()))
                            .small()
                            .weak(),
                    )
                    .on_hover_text(managed_path.display().to_string());
                    ui.label(
                        egui::RichText::new(format!("登録元: {}", entry.path.display()))
                            .small()
                            .weak(),
                    )
                    .on_hover_text(entry.path.display().to_string());
                }
            });
            ui.add_space(5.0);
        }
        if let Some(index) = remove {
            if let Some(name) = state.remove_creative_lut(index) {
                state.creative_lut_message = Some(format!(
                    "「{name}」の登録を解除しました。OKで管理コピーも削除します。"
                ));
            }
        }
    });
}

pub(super) fn draw_effetune_input_limit_settings(ui: &mut egui::Ui, settings: &mut Settings) {
    {
        ui.label(egui::RichText::new("音響調整 (mIV Sound)").strong());
        ui.checkbox(
            &mut settings.effetune_pre_limiter_enabled,
            "mIV Sound に渡す前に 0dB を超える音を抑える",
        )
        .on_hover_text(
            "音量を全体的に下げず、0dB を超えるピークを抑えます。音の可視化だけでも OVERLOAD が出るのを防ぎます。\n\
             mIV Sound 内で音量を管理する場合は OFF にできます。出力の保護は常に有効です。\n\
             OK を押すと再生中の音声にも反映します。リモート配信では先読み済みの音声の後から反映します。",
        );
    }
}

pub(super) fn draw_effetune_auto_open_settings(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.checkbox(
        &mut settings.effetune_auto_open_on_video,
        "起動後の最初の動画再生で音響調整の窓を自動で開く",
    )
    .on_hover_text(
        "初期値は OFF です。再生が始まったときに、この起動で一度だけ、キー操作を奪わずに開きます。\n\
         全画面・最小化・トレイ格納・リモート閲覧中は開きません。復帰しただけでは開きません。\n\
         音声ファイルは対象外です。OK を押すと反映します。再生中に ON にしても、その再生では開きません。\n\
         未起動の音響調整を開始した場合、窓を閉じても終了まで音の処理を続けます。",
    );
}

pub(super) fn draw_effetune_taskbar_settings(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.checkbox(
        &mut settings.effetune_show_in_taskbar,
        "音響調整の窓をタスクバーに表示する",
    )
    .on_hover_text(
        "初期値は ON です。音響調整の窓をタスクバーから最小化・復元できます。\n\
         OK を押すと、開いている窓にも反映します。閉じている窓は開きません。\n\
         音響調整の窓を最小化・閉じる操作では、音の処理は続きます。\n\
         メインウィンドウの最小化中は「表示したままにする」の設定に従い、リモート閲覧中は隠れます。",
    );
}

pub(super) fn draw_effetune_minimized_settings(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.checkbox(
        &mut settings.effetune_keep_visible_when_minimized,
        "メインウィンドウを最小化しても音響調整の窓を表示したままにする",
    )
    .on_hover_text(
        "表示していた音響調整の窓を、メインウィンドウの最小化中も残します。初期値は OFF です。\n\
         OK を押すと反映します。最小化中でも切り替わります。自分で閉じた窓は開きません。\n\
         リモート閲覧で操作している間は、この設定にかかわらず隠れます。\n\
         タスクトレイへの格納だけでは窓は隠れません。",
    );
}

fn draw_audio_normalize_cache_controls(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.add_space(12.0);
    ui.label(egui::RichText::new("音量ノーマライズ測定値").strong());
    ui.add_space(4.0);

    if state.audio_normalize_db_available {
        ui.label(format!(
            "現在 {} 件の動画について音量ノーマライズ測定値を保存しています。",
            state.audio_normalize_entry_count
        ));
        ui.label(
            egui::RichText::new("削除しても、現在再生中に適用済みの音量はその場では変更しません。")
                .small()
                .weak(),
        );
        ui.add_space(4.0);
        if ui
            .add_enabled(
                state.audio_normalize_entry_count > 0,
                egui::Button::new("すべての音量ノーマライズ測定値をクリア"),
            )
            .clicked()
        {
            state.audio_normalize_clear_result = None;
            state.audio_normalize_clear_confirm_open = true;
        }
    } else {
        ui.label(
            egui::RichText::new("音量ノーマライズ測定値 DB を開けませんでした。")
                .small()
                .weak(),
        );
    }

    if let Some(msg) = state.audio_normalize_clear_result.as_deref() {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(msg).small());
    }
}

/// VST3 プラグイン専用ページ (= 環境設定 ツリーの "VST3 プラグイン" カテゴリ)。
///
/// - 有効化チェックボックス
/// - 推奨プラグイン候補のスキャン + 検索
/// - チェーン編集 (上限 10、↑↓ 並べ替え、× 削除)
/// - 候補一覧 (= クリックで末尾追加)
///
/// 動画再生中はホバーバー VST ボタンの **プレイバックパネル**で ON/OFF + GUI
/// 表示の運用切替のみ行う設計。
#[cfg(windows)]
pub(super) fn page_vst3(ui: &mut egui::Ui, state: &mut PreferencesState) {
    use crate::settings::Vst3PluginEntry;

    const MAX_CHAIN_LEN: usize = crate::settings_transfer::stage1::VST3_CHAIN_MAX_LEN;

    let mut scan_finished: Option<Result<Vec<crate::video::dsp::DiscoveredPlugin>, String>> = None;
    let mut scan_disconnected = false;
    if let Some(rx) = state.vst3_scan_rx.as_ref() {
        loop {
            match rx.try_recv() {
                Ok(Vst3ScanMessage::Progress { done, total, path }) => {
                    state.vst3_scan_done = done;
                    state.vst3_scan_total = total;
                    state.vst3_scan_current = path;
                    ui.ctx().request_repaint();
                }
                Ok(Vst3ScanMessage::Finished(result)) => {
                    scan_finished = Some(result);
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    scan_disconnected = true;
                    break;
                }
            }
        }
    }
    if let Some(result) = scan_finished {
        match result {
            Ok(found) => {
                state.vst3_scan_done = state.vst3_scan_total;
                state.vst3_discovered = found;
                state.vst3_scan_error = None;
            }
            Err(err) => {
                state.vst3_scan_error = Some(err);
            }
        }
        state.vst3_scan_rx = None;
        state.vst3_scan_in_progress = false;
        state.vst3_scan_current.clear();
    } else if scan_disconnected {
        state.vst3_scan_rx = None;
        state.vst3_scan_in_progress = false;
        state.vst3_scan_current.clear();
        state.vst3_scan_error = Some("VST3 scan worker が終了しました".to_string());
    }

    ui.label(
        "動画音声を VST3 プラグインで加工してから再生します。\n\
         LUFS 測定 (Youlean LM2 等) や EQ (FabFilter Pro-Q 等) で動画の音声を\n\
         リアルタイムに分析・加工できます。",
    );
    ui.add_space(8.0);

    // ポータブル配布物の host が欠けている場合も、起動時の能力判定に合わせる。
    let supported = crate::video::dsp::vst3_supported();
    if !supported {
        state.settings.vst3_enabled = false;
    }
    anchored(ui, state, "vst3/enabled", |ui, state| {
        if supported {
            ui.checkbox(
                &mut state.settings.vst3_enabled,
                "VST3 プラグイン処理を有効にする",
            )
            .on_hover_text(
                "ON: 動画再生時に下のチェーンのプラグインを順番に通します。\n\
         OFF (既定): プラグイン処理なし (= 通常再生)。",
            );
        } else {
            let mut off = false;
            ui.add_enabled(
                false,
                egui::Checkbox::new(&mut off, "VST3 プラグイン処理を有効にする"),
            )
            .on_hover_text("VST3 ホストのファイルが見つかりません");
        }
    });
    if !supported {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "VST3 ホストのファイルが見つかりません。\
                 配布 zip をすべて展開し直してください。",
            )
            .weak()
            .small(),
        );
        return;
    }

    if !state.settings.vst3_enabled {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("(チェーンの編集は VST3 プラグイン処理を ON にすると操作できます)")
                .weak()
                .small(),
        );
        return;
    }

    // ── 自動 OFF された plugin の警告 (= MAX_PDC_LATENCY_SECS=2s 超で auto-bypass) ──
    // 警告は VST3 enabled 時のみ表示。再生中に latency 変化で発火するので、
    // ここに常設しておけばユーザーは設定画面を開いた時に気付ける。
    if !state.vst3_auto_bypassed.is_empty() {
        ui.add_space(8.0);
        let warn_color = egui::Color32::from_rgb(220, 80, 80);
        for (name, ms) in &state.vst3_auto_bypassed {
            ui.label(
                egui::RichText::new(format!(
                    "[!] 「{}」は遅延 {:.1}ms (上限 2000ms 超) のため自動 OFF にしました。\n     プラグイン側で遅延を減らしてから手動で再 ON してください。",
                    name, ms
                ))
                .color(warn_color)
                .strong()
                .small(),
            );
        }
    }

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    // ── チェーン編集 ──
    let chain_len = state.settings.vst3_plugins.len();
    ui.label(
        egui::RichText::new(format!(
            "プラグインチェーン ({chain_len}/{MAX_CHAIN_LEN} 個)"
        ))
        .strong(),
    );
    ui.label(
        egui::RichText::new(
            "上から順に音声を通します。動画再生中はホバーバー VST ボタンのパネル\n\
             から ON/OFF (バイパス) を切り替えできます。",
        )
        .small()
        .weak(),
    );
    ui.add_space(4.0);

    let mut clicked_remove: Option<usize> = None;
    let mut clicked_move_up: Option<usize> = None;
    let mut clicked_move_down: Option<usize> = None;

    if state.settings.vst3_plugins.is_empty() {
        ui.label(egui::RichText::new("(空)").weak());
    } else {
        let total = state.settings.vst3_plugins.len();
        for (idx, entry) in state.settings.vst3_plugins.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("{}.", idx + 1)).weak());
                let name = std::path::Path::new(&entry.path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("(不明)");
                ui.label(egui::RichText::new(name).strong())
                    .on_hover_text(entry.path.as_str());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("×")
                        .on_hover_text("チェーンから削除")
                        .clicked()
                    {
                        clicked_remove = Some(idx);
                    }
                    let down_enabled = idx + 1 < total;
                    if ui
                        .add_enabled(down_enabled, egui::Button::new("↓").small())
                        .on_hover_text("下へ")
                        .clicked()
                    {
                        clicked_move_down = Some(idx);
                    }
                    let up_enabled = idx > 0;
                    if ui
                        .add_enabled(up_enabled, egui::Button::new("↑").small())
                        .on_hover_text("上へ")
                        .clicked()
                    {
                        clicked_move_up = Some(idx);
                    }
                });
            });
        }
    }
    if let Some(idx) = clicked_remove {
        state.settings.vst3_plugins.remove(idx);
    }
    if let Some(idx) = clicked_move_up {
        if idx > 0 {
            state.settings.vst3_plugins.swap(idx, idx - 1);
        }
    }
    if let Some(idx) = clicked_move_down {
        if idx + 1 < state.settings.vst3_plugins.len() {
            state.settings.vst3_plugins.swap(idx, idx + 1);
        }
    }

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);

    // ── プラグイン追加 ──
    ui.horizontal(|ui| {
        let scan_label = if state.vst3_scan_in_progress {
            "スキャン中...".to_string()
        } else if state.vst3_discovered.is_empty() {
            "プラグインをスキャン".to_string()
        } else {
            "再スキャン".to_string()
        };
        if ui
            .add_enabled(!state.vst3_scan_in_progress && state.audio_plugin_startup.user_vst_allowed(), egui::Button::new(scan_label))
            .on_hover_text(
                "%COMMONPROGRAMFILES%\\VST3\\ 等を再帰走査し、bridge subprocess で audio input/output を確認します",
            )
            .clicked()
        {
            let (tx, rx) = std::sync::mpsc::channel();
            state.vst3_scan_rx = Some(rx);
            state.vst3_scan_in_progress = true;
            state.vst3_scan_error = None;
            state.vst3_scan_done = 0;
            state.vst3_scan_total = 0;
            state.vst3_scan_current = "候補を列挙中...".to_string();
            if let Err(e) = std::thread::Builder::new()
                .name("vst3-scan-probe".into())
                .spawn(move || {
                    let _ = tx.send(Vst3ScanMessage::Progress {
                        done: 0,
                        total: 0,
                        path: "候補を列挙中...".to_string(),
                    });
                    let roots = crate::video::dsp::default_vst3_paths();
                    let progress_tx = tx.clone();
                    let result =
                        crate::video::dsp::scan_with_audio_probe_progress(&roots, |done, total, path| {
                            let label = path
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("")
                                .to_string();
                            let _ = progress_tx.send(Vst3ScanMessage::Progress {
                                done,
                                total,
                                path: label,
                            });
                        });
                    let _ = tx.send(Vst3ScanMessage::Finished(result));
                })
            {
                state.vst3_scan_rx = None;
                state.vst3_scan_in_progress = false;
                state.vst3_scan_current.clear();
                state.vst3_scan_error = Some(format!("scan worker 起動失敗: {e}"));
            }
        }
        if state.vst3_scan_in_progress {
            let mut progress = if state.vst3_scan_total > 0 {
                format!(
                    "({}/{})",
                    state.vst3_scan_done, state.vst3_scan_total
                )
            } else {
                "(列挙中)".to_string()
            };
            if !state.vst3_scan_current.is_empty() {
                progress.push(' ');
                progress.push_str(&state.vst3_scan_current);
            }
            ui.label(egui::RichText::new(progress).small().weak());
        }
        if !state.vst3_discovered.is_empty() {
            let hidden_unusable = state
                .vst3_discovered
                .iter()
                .filter(|p| p.hidden_by_default())
                .count();
            let probe_errors = state
                .vst3_discovered
                .iter()
                .filter(|p| p.has_probe_error())
                .count();
            ui.label(
                egui::RichText::new(if hidden_unusable > 0 && !state.vst3_show_unusable {
                    let mut text = format!(
                        "{} 個検出 / 音声入力なし {} 個は非表示",
                        state.vst3_discovered.len(), hidden_unusable
                    );
                    if probe_errors > 0 {
                        text.push_str(&format!(" / error {probe_errors} 個"));
                    }
                    format!("({text})")
                } else if hidden_unusable > 0 {
                    let mut text = format!(
                        "{} 個検出 / 音声入力なし {} 個を含む",
                        state.vst3_discovered.len(), hidden_unusable
                    );
                    if probe_errors > 0 {
                        text.push_str(&format!(" / error {probe_errors} 個"));
                    }
                    format!("({text})")
                } else if probe_errors > 0 {
                    format!("({} 個検出 / error {probe_errors} 個)", state.vst3_discovered.len())
                } else {
                    format!("({} 個検出)", state.vst3_discovered.len())
                })
                .small()
                .weak(),
            );
        }
        let chain_full = state.settings.vst3_plugins.len() >= MAX_CHAIN_LEN;
        if chain_full {
            ui.colored_label(
                egui::Color32::from_rgb(220, 160, 60),
                "上限 (10 個) に達しています",
            );
        }
    });
    if let Some(err) = &state.vst3_scan_error {
        ui.label(
            egui::RichText::new(format!("スキャンに失敗しました: {err}"))
                .small()
                .color(ui.visuals().error_fg_color),
        );
    }
    ui.label(
        egui::RichText::new(
            "認証が必要な VST3 は、他の DAW で 1 度起動して認証を済ませてから再スキャンしてください。",
        )
        .small()
        .weak(),
    );

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label("検索:");
        let mut output =
            crate::ime_focus::show_singleline(ui, &mut state.vst3_filter, None, |edit| {
                edit.hint_text("プラグイン名…").desired_width(f32::INFINITY)
            });
        crate::ui_helpers::singleline_text_edit_context_menu(
            ui,
            &mut output,
            &mut state.vst3_filter,
        );
    });
    if state.vst3_discovered.iter().any(|p| p.hidden_by_default()) {
        ui.checkbox(
            &mut state.vst3_show_unusable,
            "音声入力なしのプラグインも表示",
        )
        .on_hover_text(
            "Instrument / MIDI FX 等、動画音声を入力として受け取れない VST3 も候補に表示します。",
        );
    }
    ui.add_space(2.0);

    if state.vst3_discovered.is_empty() {
        ui.label(
            egui::RichText::new("「プラグインをスキャン」ボタンを押してください。")
                .weak()
                .small(),
        );
        return;
    }

    let chain_full = state.settings.vst3_plugins.len() >= MAX_CHAIN_LEN;
    let filter_lower = state.vst3_filter.to_ascii_lowercase();
    let existing: std::collections::HashSet<String> = state
        .settings
        .vst3_plugins
        .iter()
        .map(|e| e.path.clone())
        .collect();
    let available_height = ui.available_height().max(120.0);
    let mut clicked_add: Option<String> = None;
    let output = egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
        .id_salt("vst3-pref-page-picker-scroll")
        .vertical_scroll_offset(state.vst3_picker_scroll_y)
        .max_height(available_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for plugin in &state.vst3_discovered {
                if plugin.hidden_by_default() && !state.vst3_show_unusable {
                    continue;
                }
                let path_s = plugin.path.to_string_lossy().to_string();
                let already_in_chain = existing.contains(&path_s);
                if !filter_lower.is_empty()
                    && !plugin
                        .display_name
                        .to_ascii_lowercase()
                        .contains(&filter_lower)
                {
                    continue;
                }
                let base_label = if plugin.has_probe_error() {
                    format!("{}  (error)", plugin.display_name)
                } else if let Some(reason) = plugin.hidden_reason() {
                    format!("{}  ({reason})", plugin.display_name)
                } else {
                    plugin.display_name.clone()
                };
                let label = if already_in_chain {
                    format!("{base_label}  (追加済み)")
                } else {
                    base_label
                };
                let enabled = !already_in_chain && !chain_full && !plugin.has_probe_error();
                let hover = if let Some(err) = &plugin.probe_error {
                    format!(
                        "{path_s}\n\nprobe error: {err}\n\n認証が必要な場合は、他の DAW で認証を済ませてから再スキャンしてください。"
                    )
                } else {
                    path_s.clone()
                };
                let resp = ui
                    .add_enabled(enabled, egui::Button::new(label))
                    .on_hover_text(hover);
                if resp.clicked() {
                    clicked_add = Some(path_s);
                }
            }
        });
    state.vst3_picker_scroll_y = output.state.clamped_offset().y;
    if let Some(path) = clicked_add {
        if state.settings.vst3_plugins.len() < MAX_CHAIN_LEN
            && !state.settings.vst3_plugins.iter().any(|e| e.path == path)
        {
            state.settings.vst3_plugins.push(Vst3PluginEntry {
                path,
                bypass: false,
                state: None,
                user_hidden: false,
                gui_pos: None,
                gui_size: None,
            });
        }
    }
}

#[cfg(not(windows))]
pub(super) fn page_vst3(_ui: &mut egui::Ui, _state: &mut PreferencesState) {}

pub(super) fn draw_file_organize_destinations_settings(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.label(egui::RichText::new("ファイル整理先").strong());
    ui.checkbox(
        &mut settings.show_location_file_organize_destinations,
        "場所▼と Remote の「場所」に整理先を表示する",
    );
    let destinations = &mut settings.file_organize_destinations;
    ui.label("一覧の右クリックから使うコピー・移動先を登録します。OK で確定します。");
    let count = destinations.len();
    let mut reorder = None;
    let mut remove = None;
    for (index, destination) in destinations.iter_mut().enumerate() {
        ui.push_id(("organize-destination", index), |ui| {
            ui.group(|ui| {
                // 狭い右ペインでも編集欄と操作列を上下に分け、パスを隠さない。
                ui.horizontal(|ui| {
                    let field_label = ui.label("表示名");
                    let width = ui.available_width().max(80.0);
                    crate::ime_focus::add_singleline(ui, &mut destination.name, None, |edit| {
                        edit.desired_width(width)
                    })
                    .labelled_by(field_label.id);
                });
                ui.horizontal(|ui| {
                    ui.label("パス");
                    let mut path = destination.path.to_string_lossy().into_owned();
                    let width = ui.available_width().max(80.0);
                    let response = crate::ime_focus::add_singleline(ui, &mut path, None, |edit| {
                        edit.desired_width(width)
                    });
                    if response.changed() {
                        destination.path = PathBuf::from(path);
                    }
                    response.on_hover_text(destination.path.display().to_string());
                });
                ui.horizontal(|ui| {
                    if ui.button("参照…").clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_folder()
                    {
                        destination.path = path;
                    }
                    if ui.add_enabled(index > 0, egui::Button::new("↑")).clicked() {
                        reorder = Some((index, index - 1));
                    }
                    if ui
                        .add_enabled(index + 1 < count, egui::Button::new("↓"))
                        .clicked()
                    {
                        reorder = Some((index, index + 1));
                    }
                    if ui
                        .button("削除")
                        .on_hover_text("登録を外します。フォルダは削除しません。")
                        .clicked()
                    {
                        remove = Some(index);
                    }
                });
                if let Err(error) = destination.validate() {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
        });
    }
    if let Some(index) = remove {
        destinations.remove(index);
    } else if let Some((from, to)) = reorder {
        destinations.swap(from, to);
    }
    if ui.button("追加…").clicked()
        && let Some(path) = rfd::FileDialog::new().pick_folder()
    {
        destinations.push(crate::settings::FileOrganizeDestination::from_path(path));
    }
}

pub(super) fn draw_folder_thumb_sort_settings(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.label(egui::RichText::new("フォルダサムネイル").strong());
    ui.add_space(4.0);
    ui.label("フォルダの代表画像を選ぶ順序を指定します。");
    ui.add_space(4.0);
    egui::ComboBox::from_label("代表画像の選択基準")
        .selected_text(settings.folder_thumb_sort.label())
        .show_ui(ui, |ui| {
            for &order in SortOrder::folder_thumb_options() {
                ui.selectable_value(&mut settings.folder_thumb_sort, order, order.label());
            }
        });
}

pub(super) fn draw_folder_thumb_layout_settings(ui: &mut egui::Ui, settings: &mut Settings) {
    use crate::settings::FolderThumbLayout;
    egui::ComboBox::from_label("表示する枚数")
        .selected_text(settings.folder_thumb_layout.label())
        .show_ui(ui, |ui| {
            for &layout in FolderThumbLayout::all() {
                ui.selectable_value(&mut settings.folder_thumb_layout, layout, layout.label());
            }
        });
    ui.label(
        egui::RichText::new(
            "自動で選ぶ画像を最大 4 枚まで並べます。固定したフォルダは 1 枚で表示します。",
        )
        .size(11.0)
        .color(ui.visuals().weak_text_color()),
    );
    ui.label(
        egui::RichText::new(
            "4 枚表示では自動の表紙範囲を使いません。表紙範囲を指定すると 1 枚に戻ります。",
        )
        .size(11.0)
        .color(ui.visuals().weak_text_color()),
    );
}

pub(super) fn page_folder(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;

    anchored(ui, state, "folder/organize-destinations", |ui, state| {
        draw_file_organize_destinations_settings(ui, &mut state.settings);
    });
    ui.add_space(12.0);
    anchored(ui, state, "folder/hidden-files", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("ファイル・フォルダの表示").strong());
        ui.add_space(4.0);
        ui.checkbox(&mut s.show_hidden_files, "隠しファイル・フォルダを表示する");
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("システムファイル ($Recycle.Bin 等) は常に非表示です")
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
        );
    });

    ui.add_space(12.0);
    anchored(ui, state, "folder/thumbnail-sort", |ui, state| {
        draw_folder_thumb_sort_settings(ui, &mut state.settings);
        ui.add_space(4.0);
    });
    anchored(ui, state, "folder/thumbnail-layout", |ui, state| {
        draw_folder_thumb_layout_settings(ui, &mut state.settings);
        ui.add_space(12.0);
    });
    anchored(ui, state, "folder/thumbnail-depth", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("フォルダサムネイル探索").strong());
        ui.add_space(4.0);
        ui.label(
        "フォルダの代表画像を探すとき、サブフォルダを何階層まで探索するか。\n\
         直下の画像を設定した順序で優先します。画像がない場合だけ、子フォルダと作成済みサムネイルのある ZIP/PDF を設定した深さまで探します。0 では直下の画像のみ使用します。",
    );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = ui.label("サブフォルダ探索階層:");
            ui.add(
                egui::DragValue::new(&mut s.folder_thumb_depth)
                    .range(0..=10u32)
                    .suffix(" 階層"),
            )
            .labelled_by(label.id);
        });

        ui.add_space(12.0);
    });
    anchored(ui, state, "folder/skip-empty", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("フォルダ移動").strong());
        ui.add_space(4.0);
        ui.label(format!(
            "{tree_keys} で移動先フォルダに画像がない場合、自動でスキップする最大回数。",
            tree_keys = shortcut_keymap
                .ui_action_group_label(
                    &[KeyAction::FsCtrlNavPrev, KeyAction::FsCtrlNavNext],
                    "",
                    false
                )
                .unwrap_or_else(|| "前後移動".to_owned())
        ));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = ui.label("空フォルダのスキップ上限:");
            ui.add(
                egui::DragValue::new(&mut s.folder_skip_limit)
                    .range(1..=30usize)
                    .suffix(" 回"),
            )
            .labelled_by(label.id);
        });

        ui.add_space(12.0);
    });
    anchored(
        ui,
        state,
        "folder/restore-cursor-on-revisit",
        |ui, state| {
            ui.checkbox(
                &mut state.settings.restore_folder_cursor_on_revisit,
                "フォルダに入り直したとき、前回のカーソル位置を復元する",
            );
            ui.label(
            egui::RichText::new(
                "OFF にすると、フォルダを開き直したときは一覧の先頭を選びます。起動時の復元は「起動」の設定に従います。",
            )
            .size(11.0)
            .color(ui.visuals().weak_text_color()),
        );
            ui.add_space(12.0);
        },
    );
    anchored(ui, state, "folder/edit-restore", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(
            &mut s.edit_restore_prompt_enabled,
            "コピー・移動したファイルの編集内容を復元するか確認する",
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("OFF にすると照合のためのファイル読み取りを一切行いません")
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
        );
        ui.add_space(12.0);
    });
    anchored(ui, state, "folder/delete-confirmation", |ui, state| {
        ui.label(egui::RichText::new("ファイルの削除").strong());
        ui.add_space(4.0);
        draw_recycle_bin_delete_confirmation_setting(ui, &mut state.settings);
        ui.add_space(12.0);
    });
    anchored(ui, state, "folder/backup", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("設定のバックアップ").strong());
        ui.add_space(4.0);
        ui.label(
            "画像補正・消しゴムマスクの設定をフォルダごとに mimageviewer.dat として\n\
         隠しファイルで保存します。フォルダを丸ごと別ドライブへ移動しても設定が\n\
         保持されるようになります。",
        );
        ui.add_space(4.0);
        ui.checkbox(
            &mut s.sidecar_backup_enabled,
            "フォルダに補正・マスク設定のバックアップを保存する",
        );
        ui.add_space(4.0);
    });
    anchored(ui, state, "folder/tag-backup", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(
            &mut s.tag_sidecar_backup_enabled,
            "フォルダにタグのバックアップを保存する",
        );
        ui.add_space(4.0);
        ui.label(
        egui::RichText::new(
            "タグのバックアップは既定 OFF です。共有フォルダに整理用タグを残したくない場合は OFF のまま使えます。\n\
             OFF 中は該当バックアップの書き込みも既存ファイルの読み込みも行いません (既存の mimageviewer.dat は削除されず残ります)。",
        )
        .size(11.0)
        .color(ui.visuals().weak_text_color()),
    );
    });

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(8.0);
    anchored(ui, state, "folder/stack-script", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("ファイル名スタック").strong());
        ui.add_space(4.0);
        ui.label(
        "アドレスバーの「スタック」ボタンで、似たファイルを自動で分類して 1 つに畳んで表示します。\n\
         既定では末尾連番・先頭連番・更新時刻 (連写) などを順に判定します。",
    );
        ui.add_space(4.0);
        ui.checkbox(
            &mut s.stack_script_enabled,
            "分類ルールをスクリプト (カスタム) で行う",
        )
        .on_hover_text(
            "OFF: 内蔵の自動分類ルールを使います。\n\
         ON: データフォルダの stack_rules.rhai (無ければ内蔵既定) を使います。",
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .button("スクリプトを開く")
                .on_hover_text("stack_rules.rhai を作成 (無ければ既定で) してエディタで開きます")
                .clicked()
            {
                crate::filename_stack_script::enqueue_open_user_script();
            }
            if ui
                .button("既定に戻す")
                .on_hover_text("stack_rules.rhai を内蔵の既定スクリプトで上書きします")
                .clicked()
            {
                crate::filename_stack_script::enqueue_reset_user_script();
            }
            if ui.link("書き方をヘルプで見る").clicked() {
                let url = crate::ui_helpers::manual_url("stack.html", None);
                crate::ui_helpers::open_url(&url);
            }
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "スクリプトは Rhai 言語で書きます (正規表現も使えます)。書き方や AI への依頼\n\
             テンプレートはヘルプの「スタック表示」ページを参照してください。",
            )
            .size(11.0)
            .color(ui.visuals().weak_text_color()),
        );
    });
}

pub(super) fn page_file_type_visibility(ui: &mut egui::Ui, state: &mut PreferencesState) {
    use crate::file_type_visibility::{FileTypeCategory, FileTypeVisibility, normalize_extension};
    anchored(ui, state, "file-types/categories", |ui, state| {
        ui.label("一覧に表示する種類を選んでください。");
        ui.small(
            "種類と拡張子の両方が許可された項目を表示します。フォルダ・ドライブは表示します。",
        );
        ui.small("評価・タグ・ブックマークなどの登録データは削除しません。");
        egui::Grid::new("file_type_categories")
            .num_columns(2)
            .show(ui, |ui| {
                for (index, category) in FileTypeCategory::ALL.into_iter().enumerate() {
                    let mut visible = !state
                        .settings
                        .file_type_visibility
                        .excluded_categories
                        .contains(&category);
                    if ui.checkbox(&mut visible, category.label()).changed() {
                        if visible {
                            state
                                .settings
                                .file_type_visibility
                                .excluded_categories
                                .remove(&category);
                        } else {
                            state
                                .settings
                                .file_type_visibility
                                .excluded_categories
                                .insert(category);
                        }
                    }
                    if index % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
    });
    ui.add_space(8.0);
    anchored(ui, state, "file-types/extensions", |ui, state| {
        ui.label("個別に非表示にする拡張子");
        ui.small("例: png、cr2。別名拡張子は個別に指定します。");
        ui.horizontal_wrapped(|ui| {
            let input_width = 120.0_f32.min(ui.available_width().max(40.0));
            crate::ime_focus::show_singleline(
                ui,
                &mut state.file_type_extension_input,
                None,
                |edit| edit.hint_text("拡張子").desired_width(input_width),
            );
            if ui.button("非表示に追加").clicked() {
                match normalize_extension(&state.file_type_extension_input) {
                    Ok(extension) => {
                        state
                            .settings
                            .file_type_visibility
                            .excluded_extensions
                            .insert(extension);
                        state.file_type_extension_input.clear();
                        state.file_type_extension_error = None;
                    }
                    Err(error) => state.file_type_extension_error = Some(error),
                }
            }
        });
        if let Some(error) = state.file_type_extension_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let extensions: Vec<_> = state
            .settings
            .file_type_visibility
            .excluded_extensions
            .iter()
            .cloned()
            .collect();
        let mut remove = None;
        for extension in extensions {
            ui.horizontal(|ui| {
                ui.label(format!(".{extension}"));
                if ui.small_button("表示する").clicked() {
                    remove = Some(extension);
                }
            });
        }
        if let Some(extension) = remove {
            state
                .settings
                .file_type_visibility
                .excluded_extensions
                .remove(&extension);
        }
    });
    ui.add_space(8.0);
    if ui.button("すべて表示に戻す").clicked() {
        state.settings.file_type_visibility = FileTypeVisibility::default();
        state.file_type_extension_error = None;
    }
    ui.small("OK で確定すると一覧を作り直します。検索結果・サブ展開は閉じます。");
    ui.small(
        "開いている本・再生中のメディアは終了まで継続します。登録・評価・タグは削除しません。",
    );
    ui.small("書庫の開封処理は「キャッシュ」の書庫・EPUB 設定に従います。");
}

pub(super) fn page_duplicate_files(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "duplicate/archive-folder", |ui, state| {
        draw_same_name_folder_book(ui, &mut state.settings.same_name_folder_book);
    });
    ui.add_space(4.0);
    anchored(ui, state, "duplicate/zip-archive", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(
            &mut s.skip_archive_if_zip_exists,
            "同名の ZIP/CBZ と RAR/7z/LZH がある場合、ZIP/CBZ だけ表示",
        );
    });
    ui.add_space(4.0);
    anchored(ui, state, "duplicate/epub-pdf", |ui, state| {
        ui.checkbox(
            &mut state.settings.skip_epub_if_pdf_exists,
            "同名の EPUB と PDF がある場合、PDF だけ表示",
        );
    });
    ui.add_space(4.0);
    anchored(ui, state, "duplicate/video-image", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(
            &mut s.skip_image_if_video_exists,
            "同名の動画・音声がある画像を省略",
        );
    });
    ui.add_space(4.0);
    anchored(ui, state, "duplicate/image-priority", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(
            &mut s.skip_duplicate_images,
            "同名の画像が複数拡張子で存在する場合、優先度で選択",
        );

        if s.skip_duplicate_images {
            ui.add_space(4.0);
            ui.indent("ext_priority", |ui| {
                ui.label(
                    egui::RichText::new("拡張子の優先度（上が最優先）:")
                        .size(12.0)
                        .color(ui.visuals().weak_text_color()),
                );
                ui.add_space(2.0);

                let mut swap: Option<(usize, usize)> = None;
                let len = state.settings.image_ext_priority.len();

                let output = egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .max_height(200.0)
                    .id_salt("dup_ext_scroll")
                    .vertical_scroll_offset(state.duplicate_priority_scroll_y)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for i in 0..len {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("{}.", i + 1))
                                        .size(11.0)
                                        .color(ui.visuals().weak_text_color()),
                                );
                                ui.label(&state.settings.image_ext_priority[i]);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        // Both arrows keep their column on every row. Skipping
                                        // the one that does not apply - ▼ on the last row, ▲ on
                                        // the first - let the remaining arrow slide into the
                                        // vacated slot, so the bottom entry's ▲ sat where every
                                        // other row shows ▼. Disabled rather than omitted.
                                        if ui
                                            .add_enabled(
                                                i + 1 < len,
                                                egui::Button::new("▼").small(),
                                            )
                                            .clicked()
                                        {
                                            swap = Some((i, i + 1));
                                        }
                                        if ui
                                            .add_enabled(i > 0, egui::Button::new("▲").small())
                                            .clicked()
                                        {
                                            swap = Some((i, i - 1));
                                        }
                                    },
                                );
                            });
                        }
                    });

                state.duplicate_priority_scroll_y = output.state.clamped_offset().y;
                if let Some((a, b)) = swap {
                    state.settings.image_ext_priority.swap(a, b);
                }

                ui.add_space(4.0);
                if ui.button("デフォルトに戻す").clicked() {
                    state.settings.image_ext_priority = settings::default_image_ext_priority();
                }
            });
        }
    });
}

pub(super) fn draw_same_name_folder_book(
    ui: &mut egui::Ui,
    policy: &mut crate::same_name_folder_book::SameNameFolderBookPolicy,
) {
    ui.label("同名のフォルダと本 (ZIP/PDF/EPUB/RAR/7z/LZH) がある場合");
    ui.horizontal_wrapped(|ui| {
        use crate::same_name_folder_book::SameNameFolderBookPolicy::*;
        ui.radio_value(policy, PreferBook, "本を表示");
        ui.radio_value(policy, PreferFolder, "フォルダを表示");
        ui.radio_value(policy, ShowBoth, "両方表示");
    });
}

pub(super) fn page_exif_display(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    enter_pressed: bool,
) {
    use crate::exif_reader::TagGroup;

    anchored(ui, state, "exif/hidden-tags", |ui, state| {
        ui.label(
            "メタデータパネルで非表示にする EXIF タグを選択します。\n\
         チェックを入れたタグは「Image Info」サイドパネルに表示されません。",
        );
        ui.add_space(8.0);

        // 内側で max_height スクロールを作ると外側の pref_panel ScrollArea と
        // 二重スクロールになり、内側のスクロールバーが操作しづらい。外側の単一スクロールに
        // 任せる。
        for &group in TagGroup::ordered() {
            draw_exif_group(ui, state, group);
            ui.add_space(2.0);
        }
        draw_exif_custom_tags(ui, state);
    });

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);

    anchored(ui, state, "exif/custom-tag", |ui, state| {
        ui.horizontal_wrapped(|ui| {
            let field_label = ui.label("カスタム追加:");
            let response = ui
                .text_edit_singleline(&mut state.exif_add_tag_input)
                .labelled_by(field_label.id);
            if (ui.button("追加").clicked() || (response.lost_focus() && enter_pressed))
                && !state.exif_add_tag_input.trim().is_empty()
            {
                let tag = state.exif_add_tag_input.trim().to_string();
                if !state.settings.exif_hidden_tags.contains(&tag) {
                    state.settings.exif_hidden_tags.push(tag.clone());
                }
                // 次フレームで該当行を viewport にスクロールするマーカー
                state.exif_scroll_to_added = Some(tag);
                state.exif_add_tag_input.clear();
            }
        });
        ui.label(
            egui::RichText::new(
                "MakerNote 系などリストに無いタグはここから追加できます (内部名で入力)。",
            )
            .small()
            .color(ui.visuals().weak_text_color()),
        );

        ui.add_space(4.0);
        if ui.button("デフォルトに戻す").clicked() {
            state.settings.exif_hidden_tags = settings::default_exif_hidden_tags();
        }
    });
}

/// 1 グループ分のヘッダー (折りたたみ + 全選択/全解除) と、展開中ならチェックリストを描画する。
fn draw_exif_group(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    group: crate::exif_reader::TagGroup,
) {
    use crate::exif_reader;

    // チェックリストに出すタグ一覧 (登録順)
    let tags: Vec<&'static exif_reader::TagInfo> =
        exif_reader::known_tags_in_group(group).collect();
    let total = tags.len();
    let hidden_count = tags
        .iter()
        .filter(|t| state.settings.exif_hidden_tags.iter().any(|h| h == t.name))
        .count();

    let collapsed = state.exif_collapsed_groups.contains(&group);
    let arrow = if collapsed { "▶" } else { "▼" };
    let header = format!(
        "{arrow} {}  ({hidden_count}/{total} 非表示)",
        group.display_name()
    );

    ui.horizontal(|ui| {
        if ui.selectable_label(false, header).clicked() {
            if collapsed {
                state.exif_collapsed_groups.remove(&group);
            } else {
                state.exif_collapsed_groups.insert(group);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("全解除").clicked() {
                let names: Vec<&str> = tags.iter().map(|t| t.name).collect();
                state
                    .settings
                    .exif_hidden_tags
                    .retain(|h| !names.iter().any(|n| n == h));
            }
            if ui.small_button("全選択").clicked() {
                for tag in &tags {
                    if !state
                        .settings
                        .exif_hidden_tags
                        .iter()
                        .any(|h| h == tag.name)
                    {
                        state.settings.exif_hidden_tags.push(tag.name.to_string());
                    }
                }
            }
        });
    });

    if collapsed {
        return;
    }

    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 18,
            right: 0,
            top: 0,
            bottom: 4,
        })
        .show(ui, |ui| {
            for tag in &tags {
                let mut hidden = state
                    .settings
                    .exif_hidden_tags
                    .iter()
                    .any(|h| h == tag.name);
                let label = format!("{}  —  {}", tag.name, tag.display);
                if ui.checkbox(&mut hidden, label).changed() {
                    if hidden {
                        if !state
                            .settings
                            .exif_hidden_tags
                            .iter()
                            .any(|h| h == tag.name)
                        {
                            state.settings.exif_hidden_tags.push(tag.name.to_string());
                        }
                    } else {
                        state.settings.exif_hidden_tags.retain(|h| h != tag.name);
                    }
                }
            }
        });
}

/// `TAG_REGISTRY` に無い「カスタム」タグ (ユーザーが手動追加したもの) のリスト + × 削除。
fn draw_exif_custom_tags(ui: &mut egui::Ui, state: &mut PreferencesState) {
    use crate::exif_reader::{self, TagGroup};

    let known: std::collections::HashSet<&'static str> = TagGroup::ordered()
        .iter()
        .flat_map(|&g| exif_reader::known_tags_in_group(g))
        .map(|t| t.name)
        .collect();

    let custom: Vec<String> = state
        .settings
        .exif_hidden_tags
        .iter()
        .filter(|t| !known.contains(t.as_str()))
        .cloned()
        .collect();

    if custom.is_empty() {
        return;
    }

    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(format!("▼ カスタム  ({} 件)", custom.len()))
            .color(ui.visuals().text_color())
            .size(13.0),
    );

    let mut to_remove: Option<String> = None;
    let scroll_target = state.exif_scroll_to_added.clone();
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 18,
            right: 0,
            top: 0,
            bottom: 4,
        })
        .show(ui, |ui| {
            for tag in &custom {
                let row = ui.horizontal(|ui| {
                    ui.label(tag);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            to_remove = Some(tag.clone());
                        }
                    });
                });
                // 直前に追加された行を viewport にスクロールイン
                if scroll_target.as_deref() == Some(tag.as_str()) {
                    row.response.scroll_to_me(Some(egui::Align::Center));
                }
            }
        });

    if let Some(t) = to_remove {
        state.settings.exif_hidden_tags.retain(|x| x != &t);
    }
    // マーカーを 1 フレームで消費
    if state.exif_scroll_to_added.is_some() {
        state.exif_scroll_to_added = None;
    }
}

pub(super) fn draw_video_seek_strip_height_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("シークストリップの高さ");
        egui::ComboBox::from_id_salt("video_seek_strip_height")
            .selected_text(settings.video_seek_strip_height.label())
            .show_ui(ui, |ui| {
                for preset in crate::video::seek_strip_layout::SeekStripHeight::ALL {
                    ui.selectable_value(
                        &mut settings.video_seek_strip_height,
                        preset,
                        preset.label(),
                    );
                }
            })
            .response
            .labelled_by(label.id);
    });
    ui.label(
        egui::RichText::new(
            "低いほど画像は小さくなりますが、動画全体を表示したときに一度に並ぶ枚数が増えます。",
        )
        .small(),
    );
    ui.add_space(4.0);
    ui.label("各段階の高さ（100% 表示時の px 相当）");
    let values = &mut settings.video_seek_strip_height_values;
    for (preset, value) in [
        (
            crate::video::seek_strip_layout::SeekStripHeight::Maximum,
            &mut values.maximum,
        ),
        (
            crate::video::seek_strip_layout::SeekStripHeight::Large,
            &mut values.large,
        ),
        (
            crate::video::seek_strip_layout::SeekStripHeight::Medium,
            &mut values.medium,
        ),
        (
            crate::video::seek_strip_layout::SeekStripHeight::Small,
            &mut values.small,
        ),
        (
            crate::video::seek_strip_layout::SeekStripHeight::Smallest,
            &mut values.smallest,
        ),
    ] {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(preset.label());
            ui.add(
                egui::DragValue::new(value)
                    .range(
                        crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MIN_POINTS
                            ..=crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS,
                    )
                    .suffix(" px"),
            )
            .labelled_by(label.id);
        });
    }
    ui.small(
        "Windows の表示倍率に合わせて画面上の高さも変わります。各段階は個別に設定でき、静止画の値には影響しません。",
    );
}

pub(super) fn draw_video_seek_preview_size_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    let size = &mut settings.video_seek_preview_size;
    let draw = |ui: &mut egui::Ui| {
        let label = ui.label("シーク位置プレビューの大きさ");
        egui::ComboBox::from_id_salt("video_seek_preview_size")
            .selected_text(size.label())
            .show_ui(ui, |ui| {
                for step in crate::settings::VideoSeekPreviewSize::ALL {
                    ui.selectable_value(size, step, step.label());
                }
            })
            .response
            .labelled_by(label.id);
    };
    if ui.available_width() < 320.0 {
        ui.vertical(draw);
    } else {
        ui.horizontal(draw);
    }
    ui.label("各段階の画像幅の上限（100% 表示時の px 相当）");
    let values = &mut settings.video_seek_preview_size_values;
    for (preset, value) in [
        (
            crate::settings::VideoSeekPreviewSize::Maximum,
            &mut values.maximum,
        ),
        (
            crate::settings::VideoSeekPreviewSize::Large,
            &mut values.large,
        ),
        (
            crate::settings::VideoSeekPreviewSize::Medium,
            &mut values.medium,
        ),
        (
            crate::settings::VideoSeekPreviewSize::Small,
            &mut values.small,
        ),
        (
            crate::settings::VideoSeekPreviewSize::Smallest,
            &mut values.smallest,
        ),
    ] {
        ui.horizontal(|ui| {
            let label = ui.label(preset.label());
            ui.add(
                egui::DragValue::new(value)
                    .range(
                        crate::settings::VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS
                            ..=crate::settings::VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS,
                    )
                    .suffix(" px"),
            )
            .labelled_by(label.id);
        });
    }
    ui.small("各段階は個別に変更でき、シークストリップの高さや静止画の値には影響しません。画面が狭いときは収まる大きさに縮みます。");
}

pub(super) fn draw_still_seek_preview_size_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    let size = &mut settings.still_seek_preview_size;
    let draw = |ui: &mut egui::Ui| {
        let label = ui.label("シーク位置プレビューの大きさ");
        egui::ComboBox::from_id_salt("still_seek_preview_size")
            .selected_text(size.label())
            .show_ui(ui, |ui| {
                for step in crate::settings::StillSeekPreviewSize::ALL {
                    ui.selectable_value(size, step, step.label());
                }
            })
            .response
            .labelled_by(label.id);
    };
    if ui.available_width() < 320.0 {
        ui.vertical(draw);
    } else {
        ui.horizontal(draw);
    }
    ui.label("各段階の画像枠の高さ（100% 表示時の px 相当）");
    let values = &mut settings.still_seek_preview_size_values;
    for (preset, value) in [
        (
            crate::settings::StillSeekPreviewSize::Maximum,
            &mut values.maximum,
        ),
        (
            crate::settings::StillSeekPreviewSize::Large,
            &mut values.large,
        ),
        (
            crate::settings::StillSeekPreviewSize::Medium,
            &mut values.medium,
        ),
        (
            crate::settings::StillSeekPreviewSize::Small,
            &mut values.small,
        ),
        (
            crate::settings::StillSeekPreviewSize::Smallest,
            &mut values.smallest,
        ),
    ] {
        ui.horizontal(|ui| {
            let label = ui.label(preset.label());
            ui.add(
                egui::DragValue::new(value)
                    .range(
                        crate::settings::STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS
                            ..=crate::settings::STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS,
                    )
                    .suffix(" px"),
            )
            .labelled_by(label.id);
        });
    }
    ui.small("各段階は個別に変更でき、サムネイル列の高さや動画の値には影響しません。画面が狭いときは収まる大きさに縮みます。");
}

pub(super) fn draw_still_seek_strip_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    let mut strip_visible = settings.still_seek_strip_visible;
    if ui
        .checkbox(&mut strip_visible, "ページシークバーにサムネイル列を表示")
        .changed()
    {
        settings.set_still_seek_strip_visible(strip_visible);
    }
    let mut strip_locked = settings.still_bottom_lock().strip_locked();
    if ui
        .checkbox(&mut strip_locked, "サムネイル列を固定表示")
        .changed()
    {
        settings.set_still_seek_strip_locked(strip_locked);
    }

    ui.add_enabled_ui(settings.still_seek_strip_visible, |ui| {
        ui.horizontal(|ui| {
            let label = ui.label("サムネイル列の高さ");
            egui::ComboBox::from_id_salt("still_seek_strip_height")
                .selected_text(settings.still_seek_strip_height.label())
                .show_ui(ui, |ui| {
                    for preset in crate::settings::StillSeekStripHeight::ALL {
                        ui.selectable_value(
                            &mut settings.still_seek_strip_height,
                            preset,
                            preset.label(),
                        );
                    }
                })
                .response
                .labelled_by(label.id);
        });

        ui.add_space(4.0);
        ui.label("各段階の高さ（100% 表示時の px 相当）");
        let values = &mut settings.still_seek_strip_height_values;
        for (preset, value) in [
            (
                crate::settings::StillSeekStripHeight::Maximum,
                &mut values.maximum,
            ),
            (
                crate::settings::StillSeekStripHeight::Large,
                &mut values.large,
            ),
            (
                crate::settings::StillSeekStripHeight::Medium,
                &mut values.medium,
            ),
            (
                crate::settings::StillSeekStripHeight::Small,
                &mut values.small,
            ),
            (
                crate::settings::StillSeekStripHeight::Smallest,
                &mut values.smallest,
            ),
        ] {
            ui.horizontal(|ui| {
                let label = ui.label(preset.label());
                ui.add(
                    egui::DragValue::new(value)
                        .range(
                            crate::settings::STILL_SEEK_STRIP_HEIGHT_MIN_POINTS
                                ..=crate::settings::STILL_SEEK_STRIP_HEIGHT_MAX_POINTS,
                        )
                        .suffix(" px"),
                )
                .labelled_by(label.id);
            });
        }
        ui.small(
            "Windows の表示倍率に合わせて画面上の高さも変わります。各段階は個別に設定できます。",
        );
    });
    ui.small("列の固定を ON にすると下部バーも固定し、バーと列を画像領域から除外します。列を閉じると列の固定も解除されます。");
}

pub(super) fn draw_grid_background_double_click_setting(ui: &mut egui::Ui, s: &mut Settings) {
    ui.checkbox(
        &mut s.grid_background_double_click_parent,
        "サムネイルの余白部分のダブルクリックで親フォルダへ移動",
    );
    ui.small("画像・ファイル名・バッジを除く余白と、詳細一覧の最終行より下に適用します。タッチ／ペンのダブルタップも同じ設定です。");
}

pub(super) fn draw_fullscreen_fit_cycle_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    ui.label(egui::RichText::new("フィット循環に含めるモード").strong());
    for &mode in FullscreenFitMode::all() {
        let mut included = mode.cycle_enabled(&settings.fullscreen_fit_cycle_excluded);
        let can_toggle = !included
            || FullscreenFitMode::all()
                .iter()
                .filter(|mode| mode.cycle_enabled(&settings.fullscreen_fit_cycle_excluded))
                .count()
                > 1;
        if ui
            .add_enabled(can_toggle, egui::Checkbox::new(&mut included, mode.label()))
            .changed()
        {
            settings.set_fullscreen_fit_cycle_enabled(mode, included);
        }
    }
    ui.small("1つ以上選択してください。0キー・リング・ジェスチャ・マウスボタンの循環に適用します。直接選択メニューにはすべてのモードが表示されます。");
}

pub(super) fn draw_fullscreen_specified_scale_axis_controls(
    ui: &mut egui::Ui,
    axis: &mut crate::settings::SpecifiedScaleAxisSetting,
    label: &str,
    dark_popup: bool,
) -> Option<egui::Rect> {
    use crate::settings::SpecifiedScaleAxis;
    let current = axis.value;
    let (mut number, mut pixels) = match current {
        SpecifiedScaleAxis::PercentTenths(value) => (value as f64 / 10.0, false),
        SpecifiedScaleAxis::LogicalPixels(value) => (value as f64, true),
    };
    let range = if pixels {
        SpecifiedScaleAxis::LOGICAL_PIXELS_MIN as f64
            ..=SpecifiedScaleAxis::LOGICAL_PIXELS_MAX as f64
    } else {
        SpecifiedScaleAxis::PERCENT_TENTHS_MIN as f64 / 10.0
            ..=SpecifiedScaleAxis::PERCENT_TENTHS_MAX as f64 / 10.0
    };
    let drag = egui::DragValue::new(&mut number)
        .range(range)
        .speed(if pixels { 1.0 } else { 0.1 })
        .fixed_decimals(if pixels { 0 } else { 1 });
    let response = if dark_popup {
        ui.add_sized(egui::vec2(64.0_f32.min(ui.available_width()), 24.0), drag)
    } else {
        ui.add(drag)
    };
    crate::ui_helpers::set_accessibility_label(&response, label);
    if response.changed() {
        axis.value = if pixels {
            SpecifiedScaleAxis::LogicalPixels(number.round() as u32)
        } else {
            SpecifiedScaleAxis::PercentTenths((number * 10.0).round() as u32)
        }
        .sanitized();
    }
    // ComboBox itself contains an unmeasured horizontal child.
    // Preallocate its real button dimensions so the outer wrapping
    // row chooses a new line before that child is positioned.
    let unit_text = if pixels { "px" } else { "％" };
    let galley = ui.painter().layout_no_wrap(
        unit_text.to_owned(),
        egui::TextStyle::Button.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    let padding = ui.spacing().button_padding;
    let unit_size = egui::vec2(
        48.0_f32
            .max(
                galley.size().x
                    + ui.spacing().icon_spacing
                    + ui.spacing().icon_width
                    + 2.0 * padding.x,
            )
            .ceil(),
        ui.spacing()
            .interact_size
            .y
            .max(galley.size().y.max(ui.spacing().icon_width) + 2.0 * padding.y)
            .ceil(),
    );
    let _unit_response = ui
        .allocate_ui_with_layout(
            unit_size,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let combo = egui::ComboBox::from_id_salt("unit")
                    .selected_text(unit_text)
                    .width(unit_size.x);
                let combo = if dark_popup {
                    combo.popup_style(crate::os_theme::dark_popup_style(ui.ctx()))
                } else {
                    combo
                };
                combo.show_ui(ui, |ui| {
                    ui.selectable_value(&mut pixels, false, "％");
                    ui.selectable_value(&mut pixels, true, "px");
                })
            },
        )
        .inner;
    crate::ui_helpers::set_accessibility_label_with(&_unit_response.response, || {
        format!("{label} / 単位")
    });
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique(("specified_scale_unit_response", label)),
            _unit_response.response.rect,
        );
    });
    if pixels != matches!(current, SpecifiedScaleAxis::LogicalPixels(_)) {
        axis.value = axis.value.with_pixel_unit(pixels);
    }
    let popup_id = _unit_response.response.id.with("popup");
    egui::Popup::is_id_open(ui.ctx(), popup_id)
        .then(|| egui::AreaState::load(ui.ctx(), popup_id).map(|area| area.rect()))
        .flatten()
}

pub(super) fn draw_fullscreen_specified_scale_max_controls(
    ui: &mut egui::Ui,
    max_tenths: &mut u32,
    dark_popup: bool,
) -> bool {
    use crate::settings::{
        FULLSCREEN_SPECIFIED_SCALE_MAX_MAX_TENTHS, FULLSCREEN_SPECIFIED_SCALE_MAX_MIN_TENTHS,
    };

    let before = *max_tenths;
    let mut number = before as f64 / 10.0;
    let drag = egui::DragValue::new(&mut number)
        .range(
            FULLSCREEN_SPECIFIED_SCALE_MAX_MIN_TENTHS as f64 / 10.0
                ..=FULLSCREEN_SPECIFIED_SCALE_MAX_MAX_TENTHS as f64 / 10.0,
        )
        .speed(0.1)
        .fixed_decimals(1)
        .suffix(" 倍");
    let response = if dark_popup {
        ui.add_sized(egui::vec2(72.0_f32.min(ui.available_width()), 24.0), drag)
    } else {
        ui.add(drag)
    };
    crate::ui_helpers::set_accessibility_label(&response, "自動フィットの最大倍率（共通）");
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("specified_scale_max_response"),
            response.rect,
        );
    });
    if response.changed() {
        *max_tenths = ((number * 10.0).round() as u32).clamp(
            FULLSCREEN_SPECIFIED_SCALE_MAX_MIN_TENTHS,
            FULLSCREEN_SPECIFIED_SCALE_MAX_MAX_TENTHS,
        );
    }
    *max_tenths != before
}

pub(super) fn draw_fullscreen_specified_scale_settings(
    ui: &mut egui::Ui,
    value: &mut crate::settings::FullscreenSpecifiedScale,
    max_tenths: &mut u32,
) -> bool {
    use crate::settings::SpecifiedScaleAxisSetting;

    fn axis_row(ui: &mut egui::Ui, label: &str, axis: &mut SpecifiedScaleAxisSetting) {
        ui.push_id(label, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut axis.enabled, format!("{label}を指定する"));
                // Keep numeric and unit controls as separate items of this
                // wrapping row. A grouped child measures its width only after
                // placement and can overflow the remaining row width.
                if !axis.enabled {
                    ui.disable();
                }
                let _ = draw_fullscreen_specified_scale_axis_controls(ui, axis, label, false);
            });
        });
    }

    let before = *value;
    ui.label(egui::RichText::new("指定サイズ").strong());
    axis_row(ui, "幅", &mut value.width);
    axis_row(ui, "高さ", &mut value.height);
    ui.small("％は画像表示領域を100％とします。pxは100％表示時の長さで、Windows・アプリの表示倍率に追従します。");
    ui.small("範囲: 0.1〜1000.0％ / 1〜32768px。幅と高さの両方を指定すると、その枠に収まるように表示します。両方OFFならページ全体にフィットします。");
    ui.small("OFFにしても数値と単位を記憶します。初期の幅・高さ80％は余白を残す設定例です。用途に合わせて変更できます。");
    let mut max_changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.label("自動フィットの最大倍率（共通）");
        max_changed = draw_fullscreen_specified_scale_max_controls(ui, max_tenths, false);
    });
    ui.small("指定サイズの自動フィットで、元画像を拡大する倍率の上限です。1.0〜20.0倍で指定でき、初期値は5.0倍です。すべての本で共通です。");
    ui.small("AI拡大前の元画像サイズを基準にします。「縮小しない」は指定枠より優先します。手動ズーム・Zにはこの上限を適用しません。");
    *value != before || max_changed
}

fn draw_plain_folder_spread_setting(ui: &mut egui::Ui, enabled: &mut bool) {
    ui.checkbox(enabled, "通常フォルダにも既定のページ構成を使う");
    ui.small("本として扱わないフォルダで、そのフォルダに保存したページ構成がないときに使います。フォルダの開き方（一覧表示・直接ページ表示）と連結方式は変わりません。");
}

#[cfg(test)]
mod plain_folder_spread_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn plain_folder_spread_preference_snapshots_and_toggle() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for (name, theme, enabled) in [
            (
                "preferences_plain_folder_spread_light_off",
                crate::os_theme::ResolvedTheme::Light,
                false,
            ),
            (
                "preferences_plain_folder_spread_dark_on",
                crate::os_theme::ResolvedTheme::Dark,
                true,
            ),
        ] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(400.0, 140.0))
                .build_ui_state(
                    move |root_ui, enabled| {
                        crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                            crate::os_theme::apply_resolved(root_ui.ctx(), theme);
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                draw_plain_folder_spread_setting(ui, enabled);
                            });
                        });
                    },
                    enabled,
                );
            harness.run();
            harness.snapshot(name);
            harness
                .get_by_label("通常フォルダにも既定のページ構成を使う")
                .click();
            harness.run();
            assert_eq!(*harness.state(), !enabled);
            snapshots.extend(harness.take_snapshot_results());
        }
    }
}

pub(super) fn draw_fullscreen_page_start_position_setting(
    ui: &mut egui::Ui,
    settings: &mut Settings,
) {
    ui.horizontal_wrapped(|ui| {
            let combo = egui::ComboBox::from_id_salt("ページ切替後の表示位置")
        .selected_text(settings.fullscreen_page_start_position.label())
        .show_ui(ui, |ui| {
            for &position in FullscreenPageStartPosition::all() {
                ui.selectable_value(&mut settings.fullscreen_page_start_position, position, position.label());
            }
        })
        .response
        .on_hover_text("読み始めは、縦にはみ出すときは上端、横にはみ出すときは読み方向の始まり（右→左なら右端、左→右なら左端）に合わせます。");
            combo.labelled_by(ui.label("ページ切替後の表示位置").id);
        });
    ui.small("画面からはみ出すとき、ページを切り替えた直後にどこから表示するか。");
}

fn draw_fullscreen_up_down_key_action_setting(
    ui: &mut egui::Ui,
    value: &mut FullscreenUpDownKeyAction,
) {
    egui::ComboBox::from_label("上下キー")
        .selected_text(value.label())
        .show_ui(ui, |ui| {
            for &action in FullscreenUpDownKeyAction::all() {
                ui.selectable_value(value, action, action.label());
            }
        });
}

fn draw_fullscreen_wheel_action_setting(ui: &mut egui::Ui, value: &mut FullscreenWheelAction) {
    egui::ComboBox::from_label("通常のホイール")
        .selected_text(value.label())
        .show_ui(ui, |ui| {
            for &action in FullscreenWheelAction::all() {
                ui.selectable_value(value, action, action.label());
            }
        });
    ui.small(match value.normalized() {
        FullscreenWheelAction::PageTurn => "ページ単位の表示で、前または次のページへ送ります。",
        FullscreenWheelAction::InPageScroll => "ページ単位の表示で、画像が画面からはみ出す分だけ動かします。ページの端で止まり、次のページへは送りません。",
        FullscreenWheelAction::ScrollThenPageTurn => "読み順にスクロールし、端でもう一度回すと前または次のページへ送ります。",
        FullscreenWheelAction::Zoom => "ページ単位の表示で、カーソル位置を基準に拡大・縮小します。シークバー上や Alt+ホイールはページ送りです。",
        FullscreenWheelAction::Unknown => unreachable!(),
    });
}

fn draw_fullscreen_wheel_zoom_step_setting(
    shortcut_keymap: &crate::keymap::Keymap,
    ui: &mut egui::Ui,
    value: &mut FullscreenWheelZoomStep,
) {
    ui.horizontal_wrapped(|ui| {
        let combo = egui::ComboBox::from_id_salt("ホイールでの拡大・縮小の刻み")
            .selected_text(value.label())
            .show_ui(ui, |ui| {
                for &step in FullscreenWheelZoomStep::all() {
                    ui.selectable_value(value, step, step.label());
                }
            });
        combo
            .response
            .labelled_by(ui.label("ホイールでの拡大・縮小の刻み").id);
    });
    ui.small(format!("静止画のホイールズーム（通常のホイールがズーム・Ctrl+ホイール・編集中）で、1 段ごとに拡大する倍率です。縮小はその逆の倍率です。{zoom_key}ズーム・動画・キー・中ボタンドラッグ・タッチ・ゲームパッド・360 度には適用しません。", zoom_key = shortcut_keymap.ui_chord_label(KeyAction::FsZoomMode).map(|key| format!("{key} ")).unwrap_or_default()));
}

fn draw_fullscreen_n_scroll_order_setting(ui: &mut egui::Ui, value: &mut FullscreenNScrollOrder) {
    egui::ComboBox::from_label("N 字スクロールの順序")
        .selected_text(value.label())
        .show_ui(ui, |ui| {
            for &action in FullscreenNScrollOrder::all() {
                ui.selectable_value(value, action, action.label());
            }
        });
    ui.small("ページ内を順に読み進める操作 (既定 K / J) の順序です。");
}

fn draw_fullscreen_smooth_page_scroll_setting(ui: &mut egui::Ui, value: &mut bool) {
    ui.checkbox(value, "ページ内のスクロールを滑らかに動かす");
    ui.small("ページ内を動かすキー・ホイールに適用します。タッチパッド、連結読み、ドラッグ、ズームには適用しません。");
}

fn draw_fullscreen_bound_drag_pan_setting(ui: &mut egui::Ui, value: &mut bool) {
    ui.checkbox(value, "閲覧時のドラッグ移動を画像の端までに制限する");
    ui.small("ページ単位の静止画表示で、画面からはみ出す方向は画像の端で止まり、画面に収まる方向は動きません。補正パネルを開いているときや編集中、ズームモード・連結読み・360 度表示には適用しません。キー・ホイール・ズームの動きは変わりません。");
}

fn draw_fullscreen_n_scroll_step_setting(ui: &mut egui::Ui, value: &mut u32) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("順に読む操作 (N 字 / Z 字) 1 回");
        ui.add(
            egui::DragValue::new(value)
                .range(10..=100u32)
                .speed(1)
                .suffix(" %"),
        )
        .labelled_by(label.id);
    });
    ui.small("ページ内を順に読む操作だけに効きます。");
}

fn draw_fullscreen_n_scroll_wrap_step_setting(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.horizontal_wrapped(|ui| {
        let mut separate = settings.fullscreen_n_scroll_wrap_step_percent.is_some();
        let label = ui.checkbox(&mut separate, "列 / 段を替えるときは別の移動量にする");
        if label.changed() {
            settings.fullscreen_n_scroll_wrap_step_percent =
                separate.then_some(settings.fullscreen_n_scroll_step_percent.clamp(10, 100));
        }
        let mut resolved = settings
            .fullscreen_n_scroll_wrap_step_percent
            .unwrap_or(settings.fullscreen_n_scroll_step_percent)
            .clamp(10, 100);
        if ui
            .add_enabled(
                separate,
                egui::DragValue::new(&mut resolved)
                    .range(10..=100u32)
                    .speed(1)
                    .suffix(" %"),
            )
            .labelled_by(label.id)
            .changed()
        {
            settings.fullscreen_n_scroll_wrap_step_percent = Some(resolved);
        }
    });
    ui.small("N 字では次の列へ、Z 字では次の段へ移るときの量です。100% は表示領域 1 つ分で、端に近いときは残りの分だけ動きます。");
}

pub(super) fn draw_top_bar_name_display_setting(
    ui: &mut egui::Ui,
    value: &mut crate::settings::TopBarNameDisplay,
) {
    let combo_width = ui.available_width().min(260.0);
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("上部バーの名前表示");
        egui::ComboBox::from_id_salt("top_bar_name_display")
            .selected_text(value.label())
            .width(combo_width)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .show_ui(ui, |ui| {
                for &mode in crate::settings::TopBarNameDisplay::all() {
                    ui.selectable_value(value, mode, mode.label());
                }
            })
            .response
            .labelled_by(label.id);
    });
    ui.small("画像・本の上部バーに適用します。");
    ui.small("どの設定でも、名前にマウスを重ねるとフルパスを表示します。");
    ui.small("固定・切り離し後の窓は、ファイル名の表示のままです。");
}

pub(super) fn page_spread_mode(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;

    anchored(ui, state, "spread/top-bar-name-display", |ui, state| {
        draw_top_bar_name_display_setting(ui, &mut state.settings.top_bar_name_display);
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/chrome-suppression", |ui, state| {
        crate::ui_helpers::draw_fullscreen_chrome_suppression_setting(
            ui,
            &mut state.settings.fullscreen_chrome_suppression,
        );
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/side-panels", |ui, state| {
        let s = &mut state.settings;
        egui::ComboBox::from_label("左右パネルの表示")
            .selected_text(s.fullscreen_side_panel_mode.label())
            .show_ui(ui, |ui| {
                for &mode in crate::settings::FsSidePanelMode::all() {
                    ui.selectable_value(&mut s.fullscreen_side_panel_mode, mode, mode.label());
                }
            });
        ui.small("通常ホバーは左端 / 右端で各パネルを表示します。クリック表示は最端の細いバーをクリックして開きます。");
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/image-margin-color", |ui, state| {
        let color = &mut state.settings.fullscreen_image_margin_color;
        ui.label(egui::RichText::new("画像の余白色").strong());
        ui.horizontal_wrapped(|ui| {
            for (label, preset) in [
                ("黒", [0, 0, 0]),
                ("灰", [128, 128, 128]),
                ("白", [255, 255, 255]),
            ] {
                if ui.selectable_label(*color == preset, label).clicked() {
                    *color = preset;
                }
            }
            ui.separator();
            let color_label = ui.label("任意の色");
            ui.color_edit_button_srgb(color).labelled_by(color_label.id);
        });
        ui.small("静止画・本の画像外と、静止画サムネイル列の空欄に使います。");
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/video-margin-color", |ui, state| {
        let color = &mut state.settings.fullscreen_video_margin_color;
        ui.label(egui::RichText::new("動画の余白色").strong());
        ui.horizontal_wrapped(|ui| {
            for (label, preset) in [
                ("黒", [0, 0, 0]),
                ("灰", [128, 128, 128]),
                ("白", [255, 255, 255]),
            ] {
                if ui.selectable_label(*color == preset, label).clicked() {
                    *color = preset;
                }
            }
            ui.separator();
            let color_label = ui.label("任意の色");
            ui.color_edit_button_srgb(color).labelled_by(color_label.id);
        });
        ui.small("動画の映像外に使います。動画に元から含まれる黒帯や字幕は変わりません。");
    });
    ui.small("どちらの余白色を変えても、透過画像内の黒 / 白 / 市松、音声画面、操作パネルは変わりません。");
    ui.add_space(8.0);
    ui.label(egui::RichText::new("前後移動").strong());
    anchored(ui, state, "spread/manual-nav-wrap", |ui, state| {
        draw_fullscreen_manual_nav_wrap_setting(
            shortcut_keymap,
            ui,
            &mut state.settings.fullscreen_manual_nav_wrap,
            &mut state.settings.fullscreen_manual_nav_advance_folder,
            &mut state.settings.fullscreen_manual_nav_advance_backward,
        );
    });
    ui.add_space(8.0);
    ui.label(egui::RichText::new("案内と状況表示").strong());
    anchored(ui, state, "spread/boundary-notice", |ui, state| {
        ui.checkbox(
            &mut state.settings.fullscreen_boundary_notice_visible,
            "先頭 / 末尾の案内を表示",
        );
    });
    anchored(ui, state, "spread/processing-status", |ui, state| {
        ui.checkbox(
            &mut state.settings.fullscreen_processing_status_visible,
            "処理状況を表示",
        );
    });
    anchored(ui, state, "spread/prefetch-status", |ui, state| {
        ui.checkbox(
            &mut state.settings.fullscreen_prefetch_status_visible,
            "先読み状況を表示",
        );
    });
    anchored(ui, state, "spread/progress-style", |ui, state| {
        ui.horizontal(|ui| {
            let label = ui.label("進み具合の表示:");
            egui::ComboBox::from_id_salt("fullscreen_progress_style")
                .selected_text(state.settings.fullscreen_progress_style.label())
                .show_ui(ui, |ui| {
                    for &value in crate::settings::FullscreenProgressStyle::all() {
                        ui.selectable_value(
                            &mut state.settings.fullscreen_progress_style,
                            value,
                            value.label(),
                        );
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.small("控えめでは、画面の上端の細い線で進み具合を示します。カーソルを画面の上のほうへ動かすと詳しい表示が出ます。");
    });
    ui.small("「処理状況」は現在のページ、「先読み状況」は前後ページの準備を示します。OFF にしても処理自体は変わりません。");
    ui.small("まだ表示できる画像がない間の「読込中...」は、これらの設定にかかわらず表示されます。");
    ui.add_space(8.0);
    ui.label(
        "フルスクリーンで画像を開いたときの初期表示。\n数字キー 1-5 でページ構成、6 で連結方式、7 で横方向、0 でズーム/フィットを切り替えできます。",
    );
    favorite_standard_settings_notice(ui, state);
    ui.add_space(4.0);
    anchored(ui, state, "spread/page-layout", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let combo = egui::ComboBox::from_id_salt("デフォルトのページ構成")
                .selected_text(s.default_spread_mode.label())
                .show_ui(ui, |ui| {
                    for &mode in SpreadMode::all() {
                        ui.selectable_value(&mut s.default_spread_mode, mode, mode.label());
                    }
                });
            combo
                .response
                .labelled_by(ui.label("デフォルトのページ構成").id);
        });
    });
    anchored(
        ui,
        state,
        "spread/page-layout-plain-folders",
        |ui, state| {
            draw_plain_folder_spread_setting(
                ui,
                &mut state.settings.apply_default_spread_to_plain_folders,
            );
        },
    );
    anchored(ui, state, "spread/document-direction", |ui, state| {
        ui.checkbox(
            &mut state.settings.follow_document_reading_direction,
            "PDF / EPUB の右開き指定に従う",
        );
        ui.small("本ごとに保存した見開き設定がある場合は、その設定を優先します。");
    });
    anchored(ui, state, "spread/remember-adjustment", |ui, state| {
        ui.checkbox(
            &mut state.settings.remember_spread_shift_per_book,
            "見開きの調整を本ごとに記憶する",
        );
        ui.small(format!("{spread_keys}で合わせ直した組み合わせを記憶します。OFFにしても今の表示と保存済み調整は残り、新しく開く本には適用しません。", spread_keys = shortcut_keymap.ui_action_group_label(&[KeyAction::FsSpreadShiftLeft,KeyAction::FsSpreadShiftRight], "", true).unwrap_or_else(|| "前後移動".to_owned())));
    });
    anchored(ui, state, "spread/final-cover", |ui, state| {
        draw_final_cover_spread_setting(ui, &mut state.settings.final_cover_spread_enabled);
    });
    anchored(ui, state, "spread/auto-view-trim", |ui, state| {
        draw_auto_view_trim_default_setting(ui, &mut state.settings.auto_view_trim_default_enabled);
    });
    anchored(ui, state, "spread/page-turn-animation", |ui, state| {
        draw_page_turn_animation_setting(
            ui,
            &mut state.settings.page_turn_animation_enabled,
            &mut state.settings.page_turn_animation_duration_ms,
            &mut state.settings.page_turn_animation_style,
        );
    });
    anchored(ui, state, "spread/singleton-placement", |ui, state| {
        draw_singleton_spread_placement_setting(
            ui,
            &mut state.settings.singleton_spread_first_enabled,
            &mut state.settings.singleton_spread_last_enabled,
            state.settings.page_turn_animation_enabled,
        );
    });
    anchored(ui, state, "spread/page-alone", |ui, state| {
        ui.checkbox(
            &mut state.settings.page_after_cover_alone_enabled,
            "表紙の次のページを単独で表示",
        );
        ui.checkbox(
            &mut state.settings.last_page_alone_enabled,
            "最終ページを単独で表示",
        );
        ui.small("表紙あり見開きだけに適用します。単独ページの空き側は白く表示し、書き出し画像には含めません。本ごとに変更できます。");
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/reading-flow", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let combo = egui::ComboBox::from_id_salt("デフォルトの連結方式")
                .selected_text(s.default_reading_flow.label())
                .show_ui(ui, |ui| {
                    for &flow in ReadingFlow::all() {
                        ui.selectable_value(&mut s.default_reading_flow, flow, flow.label());
                    }
                });
            combo
                .response
                .labelled_by(ui.label("デフォルトの連結方式").id);
        });
    });
    anchored(ui, state, "spread/direction", |ui, state| {
        let s = &mut state.settings;
        egui::ComboBox::from_label("横連結の方向")
            .selected_text(s.default_reading_direction.label())
            .show_ui(ui, |ui| {
                for &direction in &[ReadingDirection::Ltr, ReadingDirection::Rtl] {
                    ui.selectable_value(
                        &mut s.default_reading_direction,
                        direction,
                        direction.label(),
                    );
                }
            });
    });
    anchored(ui, state, "spread/fit-cycle", |ui, state| {
        draw_fullscreen_fit_cycle_settings(ui, &mut state.settings);
    });
    anchored(ui, state, "spread/fit", |ui, state| {
        let s = &mut state.settings;
        egui::ComboBox::from_label("ズーム/フィット")
            .selected_text(s.fullscreen_fit_mode.label())
            .show_ui(ui, |ui| {
                for &mode in FullscreenFitMode::all() {
                    ui.selectable_value(&mut s.fullscreen_fit_mode, mode, mode.label());
                }
            });
    });
    ui.horizontal(|ui| {
        anchored(ui, state, "spread/no-upscale", |ui, state| {
            let s = &mut state.settings;
            ui.checkbox(&mut s.fullscreen_fit_no_upscale, "拡大しない");
        });
        anchored(ui, state, "spread/no-downscale", |ui, state| {
            let s = &mut state.settings;
            ui.checkbox(&mut s.fullscreen_fit_no_downscale, "縮小しない");
        });
    });
    ui.small("自動フィット時の倍率制限。ホイールなどの手動ズームは制限しません。");
    anchored(ui, state, "spread/page-start-position", |ui, state| {
        draw_fullscreen_page_start_position_setting(ui, &mut state.settings);
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/specified-scale", |ui, state| {
        draw_fullscreen_specified_scale_settings(
            ui,
            &mut state.settings.fullscreen_specified_scale,
            &mut state.settings.fullscreen_specified_scale_max_tenths,
        );
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/anime-limit", |ui, state| {
        let s = &mut state.settings;
        ui.label(egui::RichText::new("アニメ塗り拡大のサイズ上限").strong());
        ui.small(
            "画面に表示されている元画像範囲の長辺が上限を超える場合は、標準の拡大で表示します。",
        );
        egui::ComboBox::from_label("元画像範囲の長辺")
            .selected_text(s.anime_upscale_source_limit.label())
            .show_ui(ui, |ui| {
                for limit in crate::settings::AnimeUpscaleSourceLimit::ALL {
                    ui.selectable_value(&mut s.anime_upscale_source_limit, limit, limit.label());
                }
            });
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/seek-bar", |ui, state| {
        let s = &mut state.settings;
        let bottom_lock = s.still_bottom_lock();
        let mut bar_locked = bottom_lock.bar_locked();
        if ui
            .checkbox(&mut bar_locked, "下部ページシークバーを固定表示")
            .changed()
        {
            s.set_still_bottom_lock(bottom_lock.with_bar(bar_locked));
        }
        ui.small("ON のときはフルスクリーン下端にシークバー領域を確保し、画像をその上の領域にフィットします。下部シークバー端の鍵アイコンからも切り替えできます。");
    });
    anchored(ui, state, "spread/seek-strip", |ui, state| {
        draw_still_seek_strip_settings(ui, &mut state.settings);
    });
    anchored(ui, state, "spread/seek-preview-size", |ui, state| {
        draw_still_seek_preview_size_settings(ui, &mut state.settings);
    });
    anchored(ui, state, "spread/seek-preview", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let combo = egui::ComboBox::from_id_salt("マウスオーバーのサムネイル")
                .selected_text(s.still_seek_hover_preview_mode.label())
                .show_ui(ui, |ui| {
                    for mode in crate::settings::StillSeekHoverPreviewMode::ALL {
                        ui.selectable_value(
                            &mut s.still_seek_hover_preview_mode,
                            mode,
                            mode.label(),
                        );
                    }
                });
            combo
                .response
                .labelled_by(ui.label("マウスオーバーのサムネイル").id);
        });
    });
    anchored(ui, state, "spread/seek-bar-with-strip", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let combo = egui::ComboBox::from_id_salt("サムネイル列表示中の通常シークバー")
                .selected_text(s.still_seek_bar_with_strip.label())
                .show_ui(ui, |ui| {
                    for mode in crate::settings::StillSeekBarWithStrip::ALL {
                        ui.selectable_value(&mut s.still_seek_bar_with_strip, mode, mode.label());
                    }
                });
            combo
                .response
                .labelled_by(ui.label("サムネイル列表示中の通常シークバー").id);
        });
    });
    anchored(ui, state, "spread/seek-direction", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let combo = egui::ComboBox::from_id_salt("ページシークバーの方向")
                .selected_text(s.fullscreen_seek_direction.label())
                .show_ui(ui, |ui| {
                    for &direction in FullscreenSeekDirection::all() {
                        ui.selectable_value(
                            &mut s.fullscreen_seek_direction,
                            direction,
                            direction.label(),
                        );
                    }
                });
            combo
                .response
                .labelled_by(ui.label("ページシークバーの方向").id);
        });
        ui.small("「読み方向に合わせる」では、右→左の本はシークバー右端が先頭です。この設定はシークバーのつまみ・塗り・バー上のクリック／ドラッグに適用されます。");
    });
    anchored(ui, state, "spread/seek-page-label-position", |ui, state| {
        let position = &mut state.settings.fullscreen_seek_page_label_position;
        ui.horizontal_wrapped(|ui| {
            let combo = egui::ComboBox::from_id_salt("シークバー横のページ数の位置")
                .selected_text(position.label())
                .show_ui(ui, |ui| {
                    for &value in crate::settings::FullscreenSeekPageLabelPosition::all() {
                        ui.selectable_value(position, value, value.label());
                    }
                });
            combo
                .response
                .labelled_by(ui.label("シークバー横のページ数の位置").id);
        });
        ui.small("方向に合わせる場合、右→左のバーでは左、左→右のバーでは右に表示します。ページの進む方向やサムネイル列の並びは変わりません。");
    });
    anchored(ui, state, "spread/cursor-direction", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let combo = egui::ComboBox::from_id_salt("カーソルキー左右の方向")
                .selected_text(s.fullscreen_horizontal_cursor_direction.label())
                .show_ui(ui, |ui| {
                    for &direction in FullscreenHorizontalCursorDirection::all() {
                        ui.selectable_value(
                            &mut s.fullscreen_horizontal_cursor_direction,
                            direction,
                            direction.label(),
                        );
                    }
                });
            combo
                .response
                .labelled_by(ui.label("カーソルキー左右の方向").id);
        });
        ui.small(format!("通常の左右キーによるページ移動だけに適用します。前／次コマンド、{video_keys}、{spread_keys}、{page_keys}画面端クリック、ホイールの方向は変わりません。", page_keys = shortcut_keymap.ui_action_group_label(&[KeyAction::FsFixedJumpPrevNoRtl,KeyAction::FsFixedJumpNextNoRtl], "／", false).map(|keys| format!("{keys}、")).unwrap_or_default(), spread_keys = shortcut_keymap.ui_action_group_label(&[KeyAction::FsSpreadShiftLeft,KeyAction::FsSpreadShiftRight], "", true).unwrap_or_else(|| "前後移動".to_owned()), video_keys = shortcut_keymap.ui_action_group_label(&[KeyAction::FsFixedJumpPrev,KeyAction::FsFixedJumpNext], "", true).unwrap_or_else(|| "前後移動".to_owned())));
    });
    anchored(ui, state, "spread/up-down-key-action", |ui, state| {
        draw_fullscreen_up_down_key_action_setting(
            ui,
            &mut state.settings.fullscreen_up_down_key_action,
        );
    });
    anchored(ui, state, "spread/wheel-action", |ui, state| {
        draw_fullscreen_wheel_action_setting(ui, &mut state.settings.fullscreen_wheel_action);
    });
    anchored(ui, state, "spread/wheel-zoom-step", |ui, state| {
        draw_fullscreen_wheel_zoom_step_setting(
            shortcut_keymap,
            ui,
            &mut state.settings.fullscreen_wheel_zoom_step,
        );
    });
    anchored(ui, state, "spread/plane-view-lens", |ui, state| {
        draw_plane_view_lens_setting(ui, &mut state.settings.plane_view_lens);
    });
    anchored(ui, state, "spread/n-scroll-order", |ui, state| {
        draw_fullscreen_n_scroll_order_setting(ui, &mut state.settings.fullscreen_n_scroll_order);
    });
    anchored(ui, state, "spread/smooth-page-scroll", |ui, state| {
        draw_fullscreen_smooth_page_scroll_setting(
            ui,
            &mut state.settings.fullscreen_smooth_page_scroll,
        );
    });
    anchored(ui, state, "spread/bound-drag-pan", |ui, state| {
        draw_fullscreen_bound_drag_pan_setting(ui, &mut state.settings.fullscreen_bound_drag_pan);
    });
    anchored(ui, state, "spread/top-bar", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(&mut s.fullscreen_top_bar_locked, "上部情報バーを固定表示");
        ui.small("ON のときはフルスクリーン上端に情報バー領域を確保し、画像と重ならないようにフィットします。上部バーの鍵アイコンからも切り替えできます。");
    });
    // 上下は同じ固定クロームの余白なので、見た目を揃え、設定項目を増やしすぎない
    // 共通値 1 つにする。個別値が必要になる具体例が出るまでは対称な設定を正本とする。
    anchored(ui, state, "spread/bar-gap", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("固定バーと表示内容の間隔");
            ui.add(
                egui::DragValue::new(&mut s.fullscreen_fixed_bar_gap_px)
                    .range(0..=crate::settings::FULLSCREEN_FIXED_BAR_GAP_MAX_PX)
                    .speed(1)
                    .suffix(" px"),
            )
            .labelled_by(label.id);
        });
        ui.small("静止画と動画の固定表示中の上部情報バー / 下部シークバーに共通で適用します。0 px ではバーの直後まで画像・映像領域として使います。");
    });
    anchored(ui, state, "spread/page-number", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(
            &mut s.fullscreen_page_number_overlay,
            "ページ番号を常時表示",
        );
        ui.small("フルスクリーン右下に現在ページ / 総ページ数を小さく表示します。");
    });
    anchored(ui, state, "spread/keep-fullscreen", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(
            &mut s.fullscreen_keep_on_app_switch,
            "メインに戻ったらフルスクリーンへ復帰",
        );
        ui.small(format!("ON のときは、Alt+Tab などで mIV のメインウィンドウへ戻っても表示を閉じず、フルスクリーン側へフォーカスを戻します。メインも操作する場合は {detached_key}を使ってください。", detached_key = shortcut_keymap.ui_chord_label(KeyAction::ToggleDetachedViewerMode).map(|key| format!("{key} 別ウィンドウ")).unwrap_or_else(|| "別ウィンドウ".to_owned())));
    });
    anchored(ui, state, "spread/cursor-hide", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal(|ui| {
            let label = ui.label("マウスカーソルを隠すまで");
            ui.add(
                egui::DragValue::new(&mut s.fullscreen_cursor_hide_delay_secs)
                    .range(
                        crate::settings::FULLSCREEN_CURSOR_HIDE_DELAY_MIN_SECS
                            ..=crate::settings::FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS,
                    )
                    .speed(0.1)
                    .fixed_decimals(1)
                    .suffix(" 秒"),
            )
            .labelled_by(label.id);
        });
        s.fullscreen_cursor_hide_delay_secs =
            crate::settings::clamp_fullscreen_cursor_hide_delay_secs(
                s.fullscreen_cursor_hide_delay_secs,
            );
    });
    anchored(ui, state, "spread/page-jump", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("ページジャンプ量");
            egui::ComboBox::from_id_salt("fullscreen_jump_mode")
                .selected_text(s.fullscreen_jump_mode.label())
                .show_ui(ui, |ui| {
                    for &mode in FullscreenJumpMode::all() {
                        ui.selectable_value(&mut s.fullscreen_jump_mode, mode, mode.label());
                    }
                })
                .response
                .labelled_by(label.id);
            match s.fullscreen_jump_mode {
                FullscreenJumpMode::Percent => {
                    ui.add(
                        egui::DragValue::new(&mut s.fullscreen_jump_percent)
                            .range(
                                crate::settings::FULLSCREEN_JUMP_PERCENT_MIN
                                    ..=crate::settings::FULLSCREEN_JUMP_PERCENT_MAX,
                            )
                            .speed(1)
                            .suffix(" %"),
                    )
                    .labelled_by(label.id);
                }
                FullscreenJumpMode::FixedPages => {
                    ui.add(
                        egui::DragValue::new(&mut s.fullscreen_fixed_jump_count)
                            .range(
                                crate::settings::FULLSCREEN_FIXED_JUMP_MIN
                                    ..=crate::settings::FULLSCREEN_FIXED_JUMP_MAX,
                            )
                            .speed(1)
                            .suffix(" ページ"),
                    )
                    .labelled_by(label.id);
                }
            }
        });
        s.fullscreen_jump_percent = s.fullscreen_jump_percent.clamp(
            crate::settings::FULLSCREEN_JUMP_PERCENT_MIN,
            crate::settings::FULLSCREEN_JUMP_PERCENT_MAX,
        );
        s.fullscreen_fixed_jump_count = s.fullscreen_fixed_jump_count.clamp(
            crate::settings::FULLSCREEN_FIXED_JUMP_MIN,
            crate::settings::FULLSCREEN_FIXED_JUMP_MAX,
        );
        ui.small(format!("{image_jump_hint}割合は画像・ZIP/PDF ページの総数から計算します。動画フルスクリーンでは {video_keys}は 1 秒シークのままです。", image_jump_hint = { let keys = shortcut_keymap.ui_chord_label(KeyAction::FsFixedJumpPrev).into_iter().chain(shortcut_keymap.ui_chord_label(KeyAction::FsFixedJumpNext)).collect::<Vec<_>>().join(" / "); if keys.is_empty() { String::new() } else { format!("画像フルスクリーンの {keys} で前後へジャンプする量です。") } }, video_keys = shortcut_keymap.ui_action_group_label(&[KeyAction::VideoSeekBackSmall,KeyAction::VideoSeekForwardSmall], "", true).unwrap_or_else(|| "前後移動".to_owned())));
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/spread-gap", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal(|ui| {
            let label = ui.label("見開きのページ間隔");
            ui.add(
                egui::DragValue::new(&mut s.spread_page_gap_px)
                    .range(0..=200u32)
                    .speed(1)
                    .suffix(" px"),
            )
            .labelled_by(label.id);
        });
    });
    anchored(ui, state, "spread/continuous-gap", |ui, state| {
        let s = &mut state.settings;
        ui.horizontal(|ui| {
            let label = ui.label("連結読みのページ間隔");
            ui.add(
                egui::DragValue::new(&mut s.continuous_reading_gap_px)
                    .range(0..=200u32)
                    .speed(1)
                    .suffix(" px"),
            )
            .labelled_by(label.id);
        });
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/continuous-scroll", |ui, state| {
        let s = &mut state.settings;
        ui.label("スクロール量 (連結読み・ページ内スクロール)");
        ui.horizontal(|ui| {
            let label = ui.label("ホイール 1 ノッチ");
            ui.add(
                egui::DragValue::new(&mut s.continuous_reading_wheel_scroll_percent)
                    .range(1..=100u32)
                    .speed(1)
                    .suffix(" %"),
            )
            .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("矢印キー / D-pad 1 回");
            ui.add(
                egui::DragValue::new(&mut s.continuous_reading_key_scroll_percent)
                    .range(1..=100u32)
                    .speed(1)
                    .suffix(" %"),
            )
            .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("左スティック最大");
            ui.add(
                egui::DragValue::new(&mut s.continuous_reading_gamepad_scroll_percent_per_sec)
                    .range(10..=300u32)
                    .speed(1)
                    .suffix(" %/秒"),
            )
            .labelled_by(label.id);
        });
    });
    ui.add_space(8.0);
    anchored(ui, state, "spread/n-scroll-step", |ui, state| {
        draw_fullscreen_n_scroll_step_setting(
            ui,
            &mut state.settings.fullscreen_n_scroll_step_percent,
        );
    });
    anchored(ui, state, "spread/n-scroll-wrap-step", |ui, state| {
        draw_fullscreen_n_scroll_wrap_step_setting(ui, &mut state.settings);
    });
    ui.add_space(8.0);
    ui.label(egui::RichText::new("360 度ビュー").strong());
    anchored(ui, state, "spread/panorama-projection", |ui, state| {
        let s = &mut state.settings;
        egui::ComboBox::from_label("投影方式")
            .selected_text(s.panorama_projection.label())
            .show_ui(ui, |ui| {
                for &mode in crate::panorama::PanoProjection::all() {
                    ui.selectable_value(&mut s.panorama_projection, mode, mode.label())
                        .on_hover_text(mode.description());
                }
            });
        ui.small(
            "360 度ビューを開いたときの投影方式です。表示中は上部バーの投影ボタンでも\n\
             切り替えられます (そちらの変更はこの既定値を書き換えません)。",
        );
        ui.small(s.panorama_projection.description());
    });
}

#[cfg(test)]
mod video_normal_wheel_setting_tests {
    use super::*;
    use crate::ring_shortcut::{
        VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS, VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS,
        VideoNormalWheelActionId,
    };
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn video_normal_wheel_seek_controls_only_appear_for_seek_and_keep_settings() {
        for action in VideoNormalWheelActionId::available() {
            let mut settings = Settings::default();
            settings.ring_shortcuts.video_normal_wheel_action = *action;
            let expected = settings.ring_shortcuts.video_normal_wheel_settings();
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(480.0, 440.0))
                .build_ui_state(draw_video_normal_wheel_action_settings, settings);
            harness.run();
            let controls: Vec<_> = harness
                .query_all_by_role(egui::accesskit::Role::SpinButton)
                .collect();
            if *action == VideoNormalWheelActionId::Seek {
                assert_eq!(controls.len(), 3);
                for (label, seconds) in [
                    ("ホイール:", VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS),
                    ("Alt+ホイール:", VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS),
                ] {
                    let label = harness.get_by_role_and_label(egui::accesskit::Role::Label, label);
                    let control = harness.get_by(|node| {
                        node.role() == egui::accesskit::Role::SpinButton
                            && node
                                .labelled_by()
                                .any(|node| node.id() == label.accesskit_node().id())
                    });
                    assert_eq!(
                        control.accesskit_node().numeric_value(),
                        Some(f64::from(seconds))
                    );
                    assert_eq!(
                        control.accesskit_node().min_numeric_value(),
                        Some(f64::from(crate::settings::VIDEO_SEEK_SECONDS_MIN))
                    );
                    assert_eq!(
                        control.accesskit_node().max_numeric_value(),
                        Some(f64::from(crate::settings::VIDEO_SEEK_SECONDS_MAX))
                    );
                }
                harness.get_by_label("下へ回すと進み、上へ回すと戻ります。Shift や Ctrl を押したホイールは今までどおりです。");
            } else {
                assert_eq!(controls.len(), 1);
            }
            assert_eq!(
                harness.state().ring_shortcuts.video_normal_wheel_settings(),
                expected
            );
        }
    }

    #[test]
    fn video_normal_wheel_seek_controls_edit_both_values_and_preserve_unedited_raw_values() {
        let mut settings = Settings::default();
        settings.ring_shortcuts.video_normal_wheel_action = VideoNormalWheelActionId::Seek;
        settings.ring_shortcuts.video_normal_wheel_seek_secs = 0;
        settings.ring_shortcuts.video_normal_wheel_alt_seek_secs = u32::MAX;
        let expected = settings.ring_shortcuts.video_normal_wheel_settings();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(480.0, 440.0))
            .build_ui_state(draw_video_normal_wheel_action_settings, settings);
        harness.run();
        assert_eq!(
            harness.state().ring_shortcuts.video_normal_wheel_settings(),
            expected
        );
        for (label, text) in [("ホイール:", "17"), ("Alt+ホイール:", "83")] {
            harness
                .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
                .focus();
            harness.run();
            harness.get_by_label(label).type_text(text);
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
        }
        assert_eq!(
            harness.state().ring_shortcuts.video_normal_wheel_seek_secs,
            17
        );
        assert_eq!(
            harness
                .state()
                .ring_shortcuts
                .video_normal_wheel_alt_seek_secs,
            83
        );
    }

    /// Renders through the GPU snapshot harness, so it lives in the nextest `gpu` group.
    mod gpu_tests {
        use super::*;

        #[test]
        fn video_normal_wheel_seek_settings_snapshot_dark() {
            let mut settings = Settings::default();
            settings.ring_shortcuts.video_normal_wheel_action = VideoNormalWheelActionId::Seek;
            let mut harness = crate::test_ui::builder()
                .with_context_setup(|ctx| {
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    crate::ui_fonts::configure_fonts(ctx);
                })
                .with_size(egui::vec2(480.0, 440.0))
                .build_ui_state(draw_video_normal_wheel_action_settings, settings);
            harness.run();
            harness.snapshot("video_normal_wheel_seek_settings_dark");
        }
    }
}

#[cfg(test)]
mod fullscreen_in_page_scroll_setting_tests {
    use super::*;

    fn draw(ui: &mut egui::Ui, settings: &mut Settings) {
        draw_fullscreen_up_down_key_action_setting(ui, &mut settings.fullscreen_up_down_key_action);
        draw_fullscreen_wheel_action_setting(ui, &mut settings.fullscreen_wheel_action);
        draw_fullscreen_wheel_zoom_step_setting(
            &crate::keymap::Keymap::from_settings(&settings.keymap),
            ui,
            &mut settings.fullscreen_wheel_zoom_step,
        );
        draw_fullscreen_n_scroll_order_setting(ui, &mut settings.fullscreen_n_scroll_order);
        draw_fullscreen_smooth_page_scroll_setting(ui, &mut settings.fullscreen_smooth_page_scroll);
        draw_fullscreen_bound_drag_pan_setting(ui, &mut settings.fullscreen_bound_drag_pan);
        ui.add_space(8.0);
        ui.label("スクロール量 (連結読み・ページ内スクロール)");
        draw_fullscreen_n_scroll_step_setting(ui, &mut settings.fullscreen_n_scroll_step_percent);
        draw_fullscreen_n_scroll_wrap_step_setting(ui, settings);
    }

    fn snapshot(
        name: &str,
        theme: crate::os_theme::ResolvedTheme,
        enabled: bool,
        wheel: FullscreenWheelAction,
    ) {
        let mut settings = Settings::default();
        settings.fullscreen_wheel_action = wheel;
        if wheel == FullscreenWheelAction::Zoom {
            settings.fullscreen_wheel_zoom_step = FullscreenWheelZoomStep::Percent50;
        }
        if enabled {
            settings.fullscreen_up_down_key_action = FullscreenUpDownKeyAction::InPageScroll;
            settings.fullscreen_n_scroll_order = FullscreenNScrollOrder::HorizontalFirst;
            settings.fullscreen_smooth_page_scroll = true;
            settings.fullscreen_bound_drag_pan = true;
            settings.fullscreen_n_scroll_step_percent = 50;
            settings.fullscreen_n_scroll_wrap_step_percent = Some(100);
        }
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            // Include wheel zoom steps, drag bounds and all scroll rows without cropping.
            .with_size(egui::vec2(540.0, 660.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, theme);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let available_bottom = ui.max_rect().bottom();
                        draw(ui, &mut settings);
                        assert!(
                            ui.min_rect().bottom() <= available_bottom,
                            "the scroll settings must fit the 540x660 snapshot fixture: content={:?}, available_bottom={available_bottom}",
                            ui.min_rect(),
                        );
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn fullscreen_in_page_scroll_settings_snapshot_light_default() {
        snapshot(
            "fullscreen_in_page_scroll_settings_light_default",
            crate::os_theme::ResolvedTheme::Light,
            false,
            FullscreenWheelAction::PageTurn,
        );
    }

    #[test]
    fn fullscreen_in_page_scroll_settings_snapshot_dark_enabled() {
        snapshot(
            "fullscreen_in_page_scroll_settings_dark_enabled",
            crate::os_theme::ResolvedTheme::Dark,
            true,
            FullscreenWheelAction::InPageScroll,
        );
    }

    #[test]
    fn fullscreen_scroll_then_turn_settings_snapshot_light() {
        snapshot(
            "fullscreen_scroll_then_turn_settings_light",
            crate::os_theme::ResolvedTheme::Light,
            true,
            FullscreenWheelAction::ScrollThenPageTurn,
        );
    }

    #[test]
    fn fullscreen_wheel_zoom_settings_snapshot_dark() {
        snapshot(
            "fullscreen_wheel_zoom_settings_dark",
            crate::os_theme::ResolvedTheme::Dark,
            true,
            FullscreenWheelAction::Zoom,
        );
    }

    #[test]
    fn fullscreen_n_scroll_wrap_row_tracks_reading_and_discards_override_when_unchecked() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(540.0, 160.0))
            .build_ui_state(
                |root, settings| {
                    egui::CentralPanel::default().show(root, |ui| {
                        draw_fullscreen_n_scroll_wrap_step_setting(ui, settings)
                    });
                },
                Settings {
                    fullscreen_n_scroll_step_percent: 15,
                    ..Settings::default()
                },
            );
        let numeric = |node: &egui_kittest::kittest::AccessKitNode<'_>| {
            node.min_numeric_value() == Some(10.0) && node.max_numeric_value() == Some(100.0)
        };
        let label = "列 / 段を替えるときは別の移動量にする";
        harness.run();
        assert!(harness.get_by(numeric).accesskit_node().is_disabled());
        assert_eq!(
            harness.get_by(numeric).accesskit_node().numeric_value(),
            Some(15.0)
        );
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
            .click();
        harness.run();
        assert_eq!(
            harness.state().fullscreen_n_scroll_wrap_step_percent,
            Some(15)
        );
        assert!(!harness.get_by(numeric).accesskit_node().is_disabled());
        harness.state_mut().fullscreen_n_scroll_wrap_step_percent = Some(100);
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
            .click();
        harness.run();
        assert_eq!(harness.state().fullscreen_n_scroll_wrap_step_percent, None);
        harness.state_mut().fullscreen_n_scroll_step_percent = 50;
        harness.run();
        assert_eq!(
            harness.get_by(numeric).accesskit_node().numeric_value(),
            Some(50.0)
        );
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
            .click();
        harness.run();
        assert_eq!(
            harness.state().fullscreen_n_scroll_wrap_step_percent,
            Some(50)
        );
    }

    #[test]
    fn fullscreen_n_scroll_narrow_controls_remain_visible_and_clickable() {
        use egui_kittest::kittest::{NodeT, Queryable};

        let reading_label = "順に読む操作 (N 字 / Z 字) 1 回";
        let wrap_label = "列 / 段を替えるときは別の移動量にする";
        for width in [220.0, 280.0, 360.0] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(width, 400.0))
                .build_ui_state(
                    |root, (settings, visible)| {
                        egui::CentralPanel::default().show(root, |ui| {
                            ui.spacing_mut().scroll = super::super::pref_panel_scroll_style();
                            egui::ScrollArea::vertical()
                                .scroll_source(egui::scroll_area::ScrollSource {
                                    drag: egui::scroll_area::DragScroll::Always,
                                    ..Default::default()
                                })
                                .scroll_bar_visibility(
                                    egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                                )
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    // Capture the viewport before any row can expand max_rect.
                                    *visible = ui.max_rect().intersect(ui.clip_rect());
                                    // Match the separate search-anchor scopes in the dialog.
                                    ui.scope(|ui| {
                                        draw_fullscreen_n_scroll_step_setting(
                                            ui,
                                            &mut settings.fullscreen_n_scroll_step_percent,
                                        );
                                    });
                                    ui.scope(|ui| {
                                        draw_fullscreen_n_scroll_wrap_step_setting(ui, settings);
                                    });
                                });
                        });
                    },
                    (
                        Settings {
                            fullscreen_n_scroll_step_percent: 15,
                            fullscreen_n_scroll_wrap_step_percent: Some(85),
                            ..Settings::default()
                        },
                        egui::Rect::NOTHING,
                    ),
                );
            harness.run();
            for expected in [Some(85), None, Some(15)] {
                assert_eq!(
                    harness.state().0.fullscreen_n_scroll_wrap_step_percent,
                    expected
                );
                let visible = harness.state().1;
                let checkbox =
                    harness.get_by_role_and_label(egui::accesskit::Role::CheckBox, wrap_label);
                assert!(
                    visible.contains_rect(checkbox.rect()),
                    "{width}: checkbox; visible={visible:?}, rect={:?}",
                    checkbox.rect()
                );
                let reading =
                    harness.get_by_role_and_label(egui::accesskit::Role::Label, reading_label);
                assert!(
                    visible.contains_rect(reading.rect()),
                    "{width}: reading label; visible={visible:?}, rect={:?}",
                    reading.rect()
                );
                for (label, value, disabled) in [
                    (reading.accesskit_node().id(), 15, false),
                    (
                        checkbox.accesskit_node().id(),
                        expected.unwrap_or(15),
                        expected.is_none(),
                    ),
                ] {
                    let control = harness.get_by(|node| {
                        node.role() == egui::accesskit::Role::SpinButton
                            && node.numeric_value() == Some(value as f64)
                            && node.labelled_by().any(|node| node.id() == label)
                    });
                    assert_eq!(control.accesskit_node().is_disabled(), disabled);
                    assert!(
                        visible.contains_rect(control.rect()),
                        "{width}: DragValue {value}; visible={visible:?}, rect={:?}",
                        control.rect()
                    );
                }
                for description in [
                    "ページ内を順に読む操作だけに効きます。",
                    "N 字では次の列へ、Z 字では次の段へ移るときの量です。100% は表示領域 1 つ分で、端に近いときは残りの分だけ動きます。",
                ] {
                    let label =
                        harness.get_by_role_and_label(egui::accesskit::Role::Label, description);
                    assert!(
                        visible.contains_rect(label.rect()),
                        "{width}: {description}; visible={visible:?}, rect={:?}",
                        label.rect()
                    );
                }
                if expected != Some(15) {
                    checkbox.click();
                    harness.run();
                }
            }
        }
    }

    #[test]
    fn fullscreen_n_scroll_order_selector_preserves_other_input_settings() {
        use egui_kittest::kittest::Queryable;

        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(540.0, 440.0))
            .build_ui_state(
                |root_ui, (settings, fonts_ready)| {
                    let ctx = &root_ui.ctx().clone();
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        *fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| draw(ui, settings));
                },
                (Settings::default(), false),
            );
        harness.run();
        for (selected, expected) in [
            ("横優先 (Z 字)", FullscreenNScrollOrder::HorizontalFirst),
            ("縦優先 (N 字)", FullscreenNScrollOrder::VerticalFirst),
        ] {
            harness.get_by_label("N 字スクロールの順序").click();
            harness.run();
            harness.get_by_label(selected).click();
            harness.run();
            assert_eq!(harness.state().0.fullscreen_n_scroll_order, expected);
            assert_eq!(
                harness.state().0.fullscreen_up_down_key_action,
                FullscreenUpDownKeyAction::PageTurn
            );
            assert_eq!(
                harness.state().0.fullscreen_wheel_action,
                FullscreenWheelAction::PageTurn
            );
        }
    }
}

pub(super) fn draw_fullscreen_manual_nav_wrap_setting(
    shortcut_keymap: &crate::keymap::Keymap,
    ui: &mut egui::Ui,
    wrap: &mut bool,
    advance: &mut bool,
    backward: &mut bool,
) {
    use crate::settings::FsManualNavEndAction;

    let mut action = if *advance && *backward {
        FsManualNavEndAction::AdvanceBothWays
    } else if *advance {
        FsManualNavEndAction::AdvanceFolder
    } else if *wrap {
        FsManualNavEndAction::Wrap
    } else {
        FsManualNavEndAction::Stop
    };
    ui.label("先頭 / 末尾でさらに送ったとき");
    let mut selected = ui
        .radio_value(&mut action, FsManualNavEndAction::Stop, "止まる")
        .clicked();
    selected |= ui
        .radio_value(
            &mut action,
            FsManualNavEndAction::Wrap,
            "反対側の端へ移る (ループ)",
        )
        .clicked();
    selected |= ui
        .radio_value(
            &mut action,
            FsManualNavEndAction::AdvanceFolder,
            "末尾から次のフォルダ・本へ進む",
        )
        .clicked();
    selected |= ui
        .radio_value(
            &mut action,
            FsManualNavEndAction::AdvanceBothWays,
            "先頭から前、末尾から次のフォルダ・本へ移る",
        )
        .clicked();
    if selected {
        *wrap = action == FsManualNavEndAction::Wrap;
        *advance = action.moves_folder();
        *backward = action == FsManualNavEndAction::AdvanceBothWays;
    }
    match action {
        FsManualNavEndAction::Stop => {
            ui.small("先頭 / 末尾で止まり、「先頭です」「末尾です」を案内します。");
        }
        FsManualNavEndAction::Wrap => {
            ui.small(
                "手動の前後移動を、現在の閲覧順の中で折り返します。別フォルダや別の本へは移りません。",
            );
            ui.small("一覧のカーソル移動、スライドショー、動画・音声の連続再生のループとは別の設定です。");
        }
        FsManualNavEndAction::AdvanceBothWays => {
            ui.small(shortcut_keymap.folder_advance_both_ways_hint());
        }
        FsManualNavEndAction::AdvanceFolder => {
            ui.small(shortcut_keymap.folder_advance_hint());
            ui.small(
                "連結読みではスクロールで末尾に着いても進まず、縦連結の左右キーや横連結の上下キーなどでさらに次の画像へ送ると進みます。",
            );
        }
    }
}

#[cfg(test)]
mod fullscreen_manual_nav_wrap_setting_tests {
    use super::*;

    fn snapshot(
        name: &str,
        theme: crate::os_theme::ResolvedTheme,
        wrap: bool,
        advance: bool,
        backward: bool,
    ) {
        let mut fonts_ready = false;
        let mut wrap = wrap;
        let mut advance = advance;
        let mut backward = backward;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(400.0, 230.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, theme);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.label(egui::RichText::new("前後移動").strong());
                        draw_fullscreen_manual_nav_wrap_setting(
                            &crate::keymap::Keymap::default(),
                            ui,
                            &mut wrap,
                            &mut advance,
                            &mut backward,
                        );
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn fullscreen_manual_nav_wrap_setting_snapshot_light_off() {
        snapshot(
            "fullscreen_manual_nav_wrap_setting_light_off",
            crate::os_theme::ResolvedTheme::Light,
            false,
            false,
            false,
        );
    }

    #[test]
    fn fullscreen_manual_nav_wrap_setting_snapshot_dark_on() {
        snapshot(
            "fullscreen_manual_nav_wrap_setting_dark_on",
            crate::os_theme::ResolvedTheme::Dark,
            true,
            false,
            false,
        );
    }

    #[test]
    fn boundary_advance_1023_setting_snapshot_dark_advance() {
        snapshot(
            "fullscreen_manual_nav_wrap_setting_dark_advance",
            crate::os_theme::ResolvedTheme::Dark,
            false,
            true,
            false,
        );
    }

    #[test]
    fn boundary_advance_1023_setting_radios_preserve_other_policies_and_show_priority() {
        use egui_kittest::kittest::{NodeT, Queryable};

        let settings = Settings {
            fullscreen_manual_nav_wrap: true,
            fullscreen_manual_nav_advance_folder: true,
            ..Settings::default()
        };
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(400.0, 230.0))
            .build_ui_state(
                |root_ui, (settings, fonts_ready)| {
                    let ctx = &root_ui.ctx().clone();
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        *fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        draw_fullscreen_manual_nav_wrap_setting(
                            &crate::keymap::Keymap::from_settings(&settings.keymap),
                            ui,
                            &mut settings.fullscreen_manual_nav_wrap,
                            &mut settings.fullscreen_manual_nav_advance_folder,
                            &mut settings.fullscreen_manual_nav_advance_backward,
                        );
                    });
                },
                (settings, false),
            );
        harness.run();
        let original = harness.state().0.clone();
        assert_eq!(
            harness
                .get_by_label("末尾から次のフォルダ・本へ進む")
                .accesskit_node()
                .toggled(),
            Some(egui::accesskit::Toggled::True)
        );
        assert!(harness.state().0.fullscreen_manual_nav_wrap);
        assert!(harness.state().0.fullscreen_manual_nav_advance_folder);
        for (label, wrap, advance, backward) in [
            ("末尾から次のフォルダ・本へ進む", false, true, false),
            (
                "先頭から前、末尾から次のフォルダ・本へ移る",
                false,
                true,
                true,
            ),
            ("止まる", false, false, false),
            ("反対側の端へ移る (ループ)", true, false, false),
            ("末尾から次のフォルダ・本へ進む", false, true, false),
        ] {
            harness.get_by_label(label).click();
            harness.run();
            let current = &harness.state().0;
            assert_eq!(current.fullscreen_manual_nav_wrap, wrap);
            assert_eq!(current.fullscreen_manual_nav_advance_folder, advance);
            assert_eq!(current.fullscreen_manual_nav_advance_backward, backward);
            assert_eq!(current.grid_cursor_wrap, original.grid_cursor_wrap);
            assert_eq!(current.slideshow_end_action, original.slideshow_end_action);
            assert_eq!(current.video_loop_mode, original.video_loop_mode);
            assert_eq!(
                current.fullscreen_boundary_notice_visible,
                original.fullscreen_boundary_notice_visible
            );
        }
    }

    #[test]
    fn section1069_manual_nav_wrap_setting_snapshot_dark_both_ways() {
        snapshot(
            "fullscreen_manual_nav_wrap_setting_dark_both_ways",
            crate::os_theme::ResolvedTheme::Dark,
            false,
            true,
            true,
        );
    }
}

pub(super) fn draw_final_cover_spread_setting(ui: &mut egui::Ui, enabled: &mut bool) {
    ui.checkbox(enabled, "末尾に表紙を添える");
    ui.small("表紙あり見開きで末尾が単ページになる本に適用します。本ごとの設定が優先されます。");
}

pub(super) fn draw_auto_view_trim_default_setting(ui: &mut egui::Ui, enabled: &mut bool) {
    ui.checkbox(enabled, "自動余白カットを標準で有効にする");
    ui.small("本ごとの設定が優先されます。回転したページには適用しません。");
}

pub(super) fn draw_page_turn_animation_setting(
    ui: &mut egui::Ui,
    enabled: &mut bool,
    duration_ms: &mut u32,
    style: &mut crate::settings::PageTurnAnimationStyle,
) {
    ui.checkbox(enabled, "ページめくりアニメーション");
    ui.small("単発のページ送りとスライドショーでページが切り替わるときの効果。連打・読込待ち・連結読みには適用しません。");
    ui.add_enabled_ui(*enabled, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("動き:");
            ui.radio_value(
                style,
                crate::settings::PageTurnAnimationStyle::Curl,
                "めくる",
            );
            ui.radio_value(
                style,
                crate::settings::PageTurnAnimationStyle::Slide,
                "スライド",
            );
        });
        let row_width = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("時間");
            // A wrapped row reports its full width even after the label. Reserve
            // the label, spacing, editable value and ms suffix explicitly.
            ui.spacing_mut().slider_width =
                (row_width - label.rect.width() - ui.spacing().item_spacing.x - 80.0)
                    .clamp(40.0, 200.0);
            ui.add(
                crate::ui_helpers::PanelSlider::new(duration_ms, 100..=600)
                    .accessibility_label("時間")
                    .suffix(" ms"),
            )
            .labelled_by(label.id);
        });
    });
}

#[cfg(test)]
mod page_turn_animation_settings_tests {
    use super::*;

    fn snapshot(
        name: &str,
        theme: crate::os_theme::ResolvedTheme,
        enabled: bool,
        mut style: crate::settings::PageTurnAnimationStyle,
    ) {
        let mut fonts_ready = false;
        let mut enabled = enabled;
        let mut duration_ms = 200;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(320.0, 320.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, theme);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        draw_page_turn_animation_setting(
                            ui,
                            &mut enabled,
                            &mut duration_ms,
                            &mut style,
                        );
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn page_turn_animation_settings_snapshot_light_on() {
        snapshot(
            "page_turn_animation_settings_light_on",
            crate::os_theme::ResolvedTheme::Light,
            true,
            crate::settings::PageTurnAnimationStyle::Curl,
        );
    }

    #[test]
    fn page_turn_animation_settings_snapshot_dark_off() {
        snapshot(
            "page_turn_animation_settings_dark_off",
            crate::os_theme::ResolvedTheme::Dark,
            false,
            crate::settings::PageTurnAnimationStyle::Curl,
        );
    }

    #[test]
    fn page_turn_animation_settings_snapshot_light_slide() {
        snapshot(
            "page_turn_animation_settings_light_slide",
            crate::os_theme::ResolvedTheme::Light,
            true,
            crate::settings::PageTurnAnimationStyle::Slide,
        );
    }

    #[test]
    fn page_turn_animation_settings_toggle_preserves_singleton_preferences() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let settings = crate::settings::Settings {
            singleton_spread_first_enabled: false,
            singleton_spread_last_enabled: true,
            ..crate::settings::Settings::default()
        };
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(540.0, 320.0))
            .build_ui_state(
                |root_ui, (settings, fonts_ready)| {
                    let ctx = &root_ui.ctx().clone();
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        *fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        draw_page_turn_animation_setting(
                            ui,
                            &mut settings.page_turn_animation_enabled,
                            &mut settings.page_turn_animation_duration_ms,
                            &mut settings.page_turn_animation_style,
                        );
                        draw_singleton_spread_placement_setting(
                            ui,
                            &mut settings.singleton_spread_first_enabled,
                            &mut settings.singleton_spread_last_enabled,
                            settings.page_turn_animation_enabled,
                        );
                    });
                },
                (settings, false),
            );
        harness.run();
        let first_label = "見開き先頭の単ページを片側に配置";
        let last_label = "見開き末尾の単ページを片側に配置";
        for label in ["めくる", "スライド"] {
            assert!(harness.get_by_label(label).accesskit_node().is_disabled());
        }
        for enabled in [true, false] {
            harness.get_by_label("ページめくりアニメーション").click();
            harness.run();
            assert_eq!(harness.state().0.page_turn_animation_enabled, enabled);
            assert!(!harness.state().0.singleton_spread_first_enabled);
            assert!(harness.state().0.singleton_spread_last_enabled);
            for label in ["めくる", "スライド"] {
                assert_eq!(
                    harness.get_by_label(label).accesskit_node().is_disabled(),
                    !enabled
                );
            }
            if enabled {
                harness.get_by_label("スライド").click();
                harness.run();
            } else {
                // A disabled radio cannot replace the saved Slide choice.
                harness.get_by_label("めくる").click();
                harness.run();
            }
            assert_eq!(
                harness.state().0.page_turn_animation_style,
                crate::settings::PageTurnAnimationStyle::Slide
            );
            assert_eq!(harness.state().0.page_turn_animation_duration_ms, 200);
            for (label, saved) in [(first_label, false), (last_label, true)] {
                let node = harness.get_by_label(label).accesskit_node();
                assert_eq!(node.is_disabled(), enabled);
                assert_eq!(
                    node.toggled(),
                    Some(if enabled || saved {
                        egui::accesskit::Toggled::True
                    } else {
                        egui::accesskit::Toggled::False
                    })
                );
                if enabled {
                    // Headless pointer input still reaches the disabled widget's
                    // location; it must not update either persisted setting.
                    harness.get_by_label(label).click();
                    harness.run();
                    assert!(!harness.state().0.singleton_spread_first_enabled);
                    assert!(harness.state().0.singleton_spread_last_enabled);
                }
            }
        }
        harness.get_by_label(first_label).click();
        harness.run();
        assert!(harness.state().0.singleton_spread_first_enabled);
        assert!(harness.state().0.singleton_spread_last_enabled);
        harness.get_by_label(last_label).click();
        harness.run();
        assert!(harness.state().0.singleton_spread_first_enabled);
        assert!(!harness.state().0.singleton_spread_last_enabled);
    }
}

enum ContextMenuLayoutEdit {
    Reset,
    ShowAll,
    ResetSeparators,
    Move(ContextMenuParentId, usize, i32),
    SetVisible(ContextMenuItemId, bool),
    SetSeparatorBefore(ContextMenuItemId, ContextMenuSeparatorBefore),
}

fn apply_context_menu_layout_edit(
    layout: &mut ContextMenuLayoutSettings,
    edit: ContextMenuLayoutEdit,
) {
    match edit {
        ContextMenuLayoutEdit::Reset => *layout = ContextMenuLayoutSettings::default(),
        ContextMenuLayoutEdit::ShowAll => layout.show_all(),
        ContextMenuLayoutEdit::ResetSeparators => layout.reset_separators(),
        ContextMenuLayoutEdit::Move(parent, index, delta) => {
            let mut order = layout.resolved_order(parent);
            if move_index(&mut order, index, delta) {
                layout.set_order(parent, &order);
            }
        }
        ContextMenuLayoutEdit::SetVisible(item, visible) => layout.set_visible(item, visible),
        ContextMenuLayoutEdit::SetSeparatorBefore(item, before) => {
            layout.set_separator_before(item, before)
        }
    }
}

#[cfg(test)]
mod context_menu_layout_settings_tests {
    use super::*;

    #[test]
    fn display_mirror_1039_menu_customization_edits_the_registered_row() {
        let id = ContextMenuItemId::ToggleDisplayMirror;
        let parent = ContextMenuParentId::Root;
        let mut layout = ContextMenuLayoutSettings::default();
        let original_order = layout.resolved_order(parent);
        let index = original_order
            .iter()
            .position(|candidate| *candidate == id)
            .unwrap();
        assert_eq!(original_order[index - 1], ContextMenuItemId::RotateRight);
        apply_context_menu_layout_edit(&mut layout, ContextMenuLayoutEdit::Move(parent, index, -1));
        assert_eq!(layout.resolved_order(parent)[index - 1], id);
        apply_context_menu_layout_edit(&mut layout, ContextMenuLayoutEdit::SetVisible(id, false));
        assert!(!layout.is_visible(id));
        apply_context_menu_layout_edit(
            &mut layout,
            ContextMenuLayoutEdit::SetSeparatorBefore(id, ContextMenuSeparatorBefore::Present),
        );
        let restored: ContextMenuLayoutSettings =
            serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(restored, layout);
        assert_eq!(
            restored.separator_before(id),
            ContextMenuSeparatorBefore::Present
        );
        apply_context_menu_layout_edit(&mut layout, ContextMenuLayoutEdit::ShowAll);
        assert!(layout.is_visible(id));
        apply_context_menu_layout_edit(&mut layout, ContextMenuLayoutEdit::Reset);
        assert_eq!(layout.resolved_order(parent), original_order);
    }

    #[test]
    fn edits_each_hierarchy_without_flattening_and_reset_restores_defaults() {
        let mut layout = ContextMenuLayoutSettings::default();
        let open_with_before = layout.resolved_order(ContextMenuParentId::OpenWith);

        apply_context_menu_layout_edit(
            &mut layout,
            ContextMenuLayoutEdit::Move(ContextMenuParentId::Root, 1, -1),
        );
        assert_eq!(
            &layout.resolved_order(ContextMenuParentId::Root)[..2],
            &[ContextMenuItemId::CopyFiles, ContextMenuItemId::CutFiles]
        );
        assert_eq!(
            layout.resolved_order(ContextMenuParentId::OpenWith),
            open_with_before,
            "root ordering must not flatten or reorder submenu children"
        );

        apply_context_menu_layout_edit(
            &mut layout,
            ContextMenuLayoutEdit::SetVisible(ContextMenuItemId::CopyPath, false),
        );
        apply_context_menu_layout_edit(
            &mut layout,
            ContextMenuLayoutEdit::SetSeparatorBefore(
                ContextMenuItemId::CopyPath,
                ContextMenuSeparatorBefore::Present,
            ),
        );
        assert!(!layout.is_visible(ContextMenuItemId::CopyPath));
        apply_context_menu_layout_edit(&mut layout, ContextMenuLayoutEdit::ShowAll);
        assert!(layout.is_visible(ContextMenuItemId::CopyPath));
        assert_eq!(
            layout.separator_before(ContextMenuItemId::CopyPath),
            ContextMenuSeparatorBefore::Present,
            "show all changes visibility only"
        );
        apply_context_menu_layout_edit(&mut layout, ContextMenuLayoutEdit::ResetSeparators);
        assert_eq!(
            layout.separator_before(ContextMenuItemId::CopyPath),
            ContextMenuSeparatorBefore::Inherit
        );
        assert_eq!(
            &layout.resolved_order(ContextMenuParentId::Root)[..2],
            &[ContextMenuItemId::CopyFiles, ContextMenuItemId::CutFiles],
            "separator reset must preserve ordering"
        );
        apply_context_menu_layout_edit(&mut layout, ContextMenuLayoutEdit::Reset);
        assert_eq!(layout, ContextMenuLayoutSettings::default());
    }

    #[test]
    fn page_start_position_ui_selects_both_positions() {
        use egui_kittest::kittest::Queryable;
        for width in [320.0, 560.0] {
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(width, 180.0))
                .build_ui_state(
                    |root_ui, (settings, fonts_ready)| {
                        if !*fonts_ready {
                            crate::ui_fonts::configure_fonts(root_ui.ctx());
                            *fonts_ready = true;
                            root_ui.ctx().request_repaint();
                            return;
                        }
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            draw_fullscreen_page_start_position_setting(ui, settings);
                        });
                    },
                    (Settings::default(), false),
                );
            harness.run();
            for (label, expected) in [
                ("読み始め", FullscreenPageStartPosition::ReadingStart),
                ("中央", FullscreenPageStartPosition::Center),
            ] {
                harness.get_by_label("ページ切替後の表示位置").click();
                harness.run();
                harness.get_by_label(label).click();
                harness.run();
                assert_eq!(harness.state().0.fullscreen_page_start_position, expected);
            }
        }
    }

    #[test]
    fn fit_cycle_subset_ui_keeps_the_last_mode_enabled() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut settings = crate::settings::Settings::default();
        settings.fullscreen_fit_cycle_excluded = vec![
            "Page".into(),
            "Width".into(),
            "Height".into(),
            "SpecifiedScale".into(),
        ];
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(480.0, 300.0))
            .build_ui_state(
                |root_ui, (settings, fonts_ready)| {
                    let ctx = &root_ui.ctx().clone();
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        *fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        draw_fullscreen_fit_cycle_settings(ui, settings)
                    });
                },
                (settings, false),
            );
        harness.run();
        assert!(
            harness
                .get_by_label("100%原寸")
                .accesskit_node()
                .is_disabled()
        );
        harness.get_by_label("ページ全体").click();
        harness.run();
        assert!(
            !harness
                .get_by_label("100%原寸")
                .accesskit_node()
                .is_disabled()
        );
        harness.get_by_label("100%原寸").click();
        harness.run();
        assert!(
            harness
                .get_by_label("ページ全体")
                .accesskit_node()
                .is_disabled()
        );
        assert!(
            FullscreenFitMode::Page.cycle_enabled(&harness.state().0.fullscreen_fit_cycle_excluded)
        );
    }

    #[test]
    fn actual_settings_ui_scrolls_and_edits_move_hide_show_all_and_reset() {
        use egui_kittest::kittest::Queryable;

        let state = (
            ContextMenuLayoutSettings::default(),
            ContextMenuPreviewScenario::GridImageWithDynamicApps,
            false,
            HashMap::new(),
        );
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(620.0, 420.0))
            .build_ui_state(
                |root_ui, (layout, scenario, fonts_ready, expanded)| {
                    let ctx = &root_ui.ctx().clone();
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        *fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                draw_context_menu_layout_settings(
                                    ui, layout, scenario, expanded, 0,
                                );
                            });
                    });
                },
                state,
            );

        harness.get_by_label("コピーの前の区切り線").click();
        harness.run();
        harness.get_by_label("表示").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .0
                .separator_before(ContextMenuItemId::CopyFiles),
            ContextMenuSeparatorBefore::Present
        );
        let root_separator_column_x = harness.get_by_label("コピーの前の区切り線").rect().left();
        harness.get_by_label("コピーの区切り線を既定に戻す").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .0
                .separator_before(ContextMenuItemId::CopyFiles),
            ContextMenuSeparatorBefore::Inherit
        );

        harness.get_by_label("切り取りを下へ").click();
        harness.run();
        assert_eq!(
            &harness.state().0.resolved_order(ContextMenuParentId::Root)[..2],
            &[ContextMenuItemId::CopyFiles, ContextMenuItemId::CutFiles]
        );

        harness.get_by_label("コピー").click();
        harness.run();
        assert!(!harness.state().0.is_visible(ContextMenuItemId::CopyFiles));
        harness.get_by_label("右クリック項目をすべて表示").click();
        harness.run();
        assert!(harness.state().0.is_visible(ContextMenuItemId::CopyFiles));

        harness.get_by_label("コピー").click();
        harness.run();
        harness
            .get_by_label("右クリック設定をすべて既定に戻す")
            .click();
        harness.run();
        assert_eq!(harness.state().0, ContextMenuLayoutSettings::default());

        harness
            .get_by_label("「アプリケーションで開く…」内の項目")
            .scroll_to_me();
        harness.run();
        harness
            .get_by_label("「アプリケーションで開く…」内の項目")
            .click();
        harness.run();
        // A newly opened egui Grid records its measured columns on the first frame and
        // presents the shared widths on the requested follow-up repaint.
        harness.run();
        harness.get_by_label("外部ツールの設定…").scroll_to_me();
        harness.run();
        assert!(harness.query_by_label("外部ツールの設定…").is_some());
        assert!(
            harness.query_by_label("外部ツールの設定…を上へ").is_none(),
            "a one-item hierarchy must not expose meaningless arrow buttons"
        );
        assert!(harness.query_by_label("外部ツールの設定…を下へ").is_none());
        assert!(
            harness
                .query_by_label("外部ツールの設定…の前の区切り線")
                .is_some(),
            "the stable leaf still exposes its separator setting"
        );
        let open_with_separator_column_x = harness
            .get_by_label("外部ツールの設定…の前の区切り線")
            .rect()
            .left();
        assert!(
            (root_separator_column_x - open_with_separator_column_x).abs() <= 1.0,
            "both hierarchy grids must share the separator column: root={root_separator_column_x}, open_with={open_with_separator_column_x}"
        );
    }
}

pub(super) fn draw_singleton_spread_placement_setting(
    ui: &mut egui::Ui,
    first: &mut bool,
    last: &mut bool,
    animation_enabled: bool,
) {
    // ON displays the local paged effective placement without changing either
    // stored preference, which continuous reading and Remote still use.
    let mut effective_first = true;
    let mut effective_last = true;
    ui.add_enabled_ui(!animation_enabled, |ui| {
        ui.checkbox(
            if animation_enabled {
                &mut effective_first
            } else {
                first
            },
            "見開き先頭の単ページを片側に配置",
        );
        ui.checkbox(
            if animation_enabled {
                &mut effective_last
            } else {
                last
            },
            "見開き末尾の単ページを片側に配置",
        );
    });
    ui.small("ページめくりアニメーションが ON の間は、PCのページ単位の見開きで先頭・末尾を本来の側に置きます。OFFにすると保存済み設定へ戻ります。連結読みとmIV Remoteは保存済み設定に従います。");
    ui.small(
        "本の端に単独で残るページだけが対象です。保存済み設定では本ごとの指定が優先されます。",
    );
}

pub(super) fn page_playback_resume(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let shortcut_cache = state.command_keymap();
    let shortcut_keymap = &shortcut_cache.keymap;

    use crate::settings::ResumeMode;
    anchored(ui, state, "resume/modes", |ui, state| {
        let s = &mut state.settings;

        ui.label(format!(
            "動画・音声・ZIP/PDF (本) の位置復元と、閲覧履歴を管理します。\n\
         一覧から開いたとき / 移動したとき ({tree_keys} や ↓↑・ホイールでの前後移動) に、前回の\n\
         位置 (続きから) で開くか、最初/先頭から開くかを選べます。保存された位置が無いときは\n\
         自動的に先頭になります。",
            tree_keys = shortcut_keymap
                .ui_action_group_label(
                    &[KeyAction::FsCtrlNavPrev, KeyAction::FsCtrlNavNext],
                    "",
                    false
                )
                .unwrap_or_else(|| "前後移動".to_owned())
        ));
        ui.add_space(10.0);

        // 「動画 × 一覧から開く」は互換のため既存 bool (video_grid_open_starts_from_beginning) が
        // 保存先。accessor 経由で ResumeMode として読み書きする。他 3 セルは専用 enum フィールド。
        let mut video_open = s.video_open_resume();
        let mut video_nav = s.video_nav_resume;
        let mut book_open = s.book_open_resume;
        let mut book_nav = s.book_nav_resume;
        let mut music_open = s.music_open_resume;
        let mut music_nav = s.music_nav_resume;

        let combo_width = 96.0;
        let combo = |ui: &mut egui::Ui, id: &str, val: &mut ResumeMode| {
            egui::ComboBox::from_id_salt(id)
                .selected_text(val.label())
                .width(combo_width)
                .show_ui(ui, |ui| {
                    for &m in ResumeMode::all() {
                        ui.selectable_value(val, m, m.label());
                    }
                })
                .response
        };

        let column_spacing = 24.0;
        let row_label_width = ui
            .painter()
            .layout_no_wrap(
                "ZIP / PDF (本)".to_owned(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x
            .max(ui.spacing().interact_size.x);
        // Keep all three columns and their labels. Only the long navigation
        // heading needs to wrap when the page cannot fit its unbroken text.
        let column_wrap_width =
            (ui.available_width() - row_label_width - combo_width - 2.0 * column_spacing)
                .max(combo_width);
        egui::Grid::new("playback_resume_grid")
            .num_columns(3)
            .spacing([column_spacing, 10.0])
            .max_col_width(column_wrap_width)
            .show(ui, |ui| {
                ui.label("");
                let open_label = ui.strong("一覧から開く");
                let nav_label = ui.strong(format!(
                    "移動 (↓↑ / ホイール / {tree_keys})",
                    tree_keys = shortcut_keymap
                        .ui_action_group_label(
                            &[KeyAction::FsCtrlNavPrev, KeyAction::FsCtrlNavNext],
                            "",
                            false
                        )
                        .unwrap_or_else(|| "前後移動".to_owned())
                ));
                ui.end_row();

                let row_label = ui.strong("動画");
                combo(ui, "pr_video_open", &mut video_open)
                    .labelled_by(row_label.id)
                    .labelled_by(open_label.id);
                combo(ui, "pr_video_nav", &mut video_nav)
                    .labelled_by(row_label.id)
                    .labelled_by(nav_label.id);
                ui.end_row();

                let row_label = ui.strong("ZIP / PDF (本)");
                combo(ui, "pr_book_open", &mut book_open)
                    .labelled_by(row_label.id)
                    .labelled_by(open_label.id);
                combo(ui, "pr_book_nav", &mut book_nav)
                    .labelled_by(row_label.id)
                    .labelled_by(nav_label.id);
                ui.end_row();

                let row_label = ui.strong("音声");
                combo(ui, "pr_music_open", &mut music_open)
                    .labelled_by(row_label.id)
                    .labelled_by(open_label.id);
                combo(ui, "pr_music_nav", &mut music_nav)
                    .labelled_by(row_label.id)
                    .labelled_by(nav_label.id);
                ui.end_row();
            });

        s.set_video_open_resume(video_open);
        s.video_nav_resume = video_nav;
        s.book_open_resume = book_open;
        s.book_nav_resume = book_nav;
        s.music_open_resume = music_open;
        s.music_nav_resume = music_nav;

        ui.add_space(12.0);
        ui.label(
            egui::RichText::new(
                "既定: 動画は「一覧から開く=続きから」「移動=続きから」。\n\
             ZIP/PDF は「一覧から開く=続きから」「移動=先頭から」。\n\
             音声は「一覧から開く=最初から」「移動=最初から」。\n\
             例えば「移動は続き・開いたら先頭」のように、セルごとに自由に組み合わせられます。",
            )
            .size(11.0)
            .color(ui.visuals().weak_text_color()),
        );
    });

    // ── 保存済み位置の管理 (記憶件数の確認 + クリア) ──
    // s (= &mut state.settings) の借用は上の書き戻しで終わるので、以降は state を直接使う。
    ui.add_space(14.0);
    ui.separator();
    ui.add_space(8.0);
    ui.label(egui::RichText::new("保存済み位置の管理").strong());
    ui.add_space(4.0);

    // 動画・音声の再生位置と音声トラック選択。クリアは OK 適用時に反映。
    anchored(ui, state, "resume/video-audio", |ui, state| {
        let video_count = state.settings.video_resume_positions.len();
        let watched_count = state.settings.video_watched_to_end.len();
        let track_count = state.settings.video_audio_track_choices.len();
        ui.label(format!(
            "動画・音声の再生位置: {video_count} 件、最後まで視聴: {watched_count} 件、音声トラックの選択: {track_count} 件を記憶。"
        ));
        if (video_count > 0 || watched_count > 0 || track_count > 0)
            && ui
                .button("再生位置・視聴済み記録と音声トラックの選択をすべてクリア")
                .clicked()
        {
            state.clear_video_media_memory();
        }
    });

    ui.add_space(8.0);

    // 本 = フォルダ / ZIP / PDF (読書位置は専用 DB。クリアは App 側で即時実行)。
    anchored(ui, state, "resume/book", |ui, state| {
        let book_count = state.book_resume_entry_count;
        ui.label(format!(
            "本 (フォルダ / ZIP / PDF) の読書位置: {book_count} 件を記憶。"
        ));
        if book_count > 0 && ui.button("本の読書位置をすべてクリア").clicked() {
            state.book_resume_clear_requested = true;
        }
        if let Some(msg) = &state.book_resume_clear_result {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(msg)
                    .size(11.0)
                    .color(ui.visuals().weak_text_color()),
            );
        }
    });

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(8.0);
    ui.label(egui::RichText::new("閲覧履歴").strong());
    anchored(ui, state, "resume/history-enabled", |ui, state| {
        ui.checkbox(
            &mut state.settings.reading_history_enabled,
            "手動で開いた本・動画・音声を閲覧履歴に記録する",
        );
    });
    anchored(ui, state, "resume/history-limit", |ui, state| {
        ui.horizontal(|ui| {
            let label = ui.label("保持件数:");
            ui.add(
                egui::DragValue::new(&mut state.settings.reading_history_limit)
                    .range(1..=crate::reading_history_db::READING_HISTORY_LIMIT_MAX)
                    .speed(10),
            )
            .labelled_by(label.id);
            ui.label(format!(
                "/ 最大 {}",
                crate::reading_history_db::READING_HISTORY_LIMIT_MAX
            ));
        });
        let history_count = state.reading_history_entry_count;
        ui.label(format!("閲覧履歴: {history_count} 件を記憶。"));
        if history_count > 0 && ui.button("閲覧履歴をすべてクリア").clicked() {
            state.reading_history_clear_requested = true;
        }
        if let Some(msg) = &state.reading_history_clear_result {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(msg)
                    .size(11.0)
                    .color(ui.visuals().weak_text_color()),
            );
        }
    });

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(8.0);
    ui.label(egui::RichText::new("検索欄の入力履歴").strong());
    anchored(
        ui,
        state,
        "resume/search-input-history-enabled",
        |ui, state| {
            ui.checkbox(
                &mut state.settings.save_search_input_history,
                "検索欄の入力履歴を保存する",
            );
            ui.label(egui::RichText::new(
            "コンテナ検索・現在地の絞り込み・アイテム検索・Everything 検索で実行した検索語を、欄ごとに最近の 20 件まで PC 内に保存し、入力欄の▼か ↓ キーで選び直せます。オフにすると、今の入力履歴も消去します (設定の自動バックアップには、しばらく残ります)。",
        ).weak());
        },
    );
    anchored(
        ui,
        state,
        "resume/search-input-history-clear",
        |ui, state| {
            let count = state.search_input_history_entry_count;
            ui.label(format!("入力履歴: {count} 件を記憶。"));
            if count > 0 && ui.button("検索欄の入力履歴をすべて消去").clicked() {
                state.search_input_history_clear_requested = true;
            }
            if let Some(message) = &state.search_input_history_clear_result {
                ui.label(egui::RichText::new(message).weak());
            }
        },
    );
}

pub(super) fn page_susie_plugins(ui: &mut egui::Ui, state: &mut PreferencesState) {
    anchored(ui, state, "susie/enabled", |ui, state| {
        let s = &mut state.settings;
        ui.checkbox(&mut s.susie_enabled, "Susie 画像プラグインを有効にする");
        ui.label(
            egui::RichText::new(
                "OFF にするとプラグインフォルダを読み込まなくなります。\n\
             有効時は `mimageviewer-susie32.exe` (32bit ワーカープロセス) を起動して\n\
             プラグインをロードします。ワーカーが存在しない環境では自動的に無効化されます。",
            )
            .weak(),
        );
    });
    ui.add_space(8.0);

    anchored(ui, state, "susie/parallel", |ui, state| {
        let s = &mut state.settings;
        ui.add_enabled_ui(s.susie_enabled, |ui| {
            ui.checkbox(
                &mut s.susie_allow_parallel,
                "プラグインを並列実行する (推奨: ON)",
            );
            ui.label(
                egui::RichText::new(
                    "OFF にするとワーカープロセス数を 1 に固定します。\n\
                 古いプラグインで一時ファイル衝突・INI の同時書き込み等の\n\
                 問題が疑われる場合に切り分け用として OFF にしてください。",
                )
                .weak(),
            );
        });
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);

    anchored(ui, state, "susie/folder-scan", |ui, state| {
        let s = &mut state.settings;
        let plugin_dir = crate::susie_loader::plugin_dir();
        ui.horizontal(|ui| {
            ui.label("プラグインフォルダ:");
        });
        ui.label(
            egui::RichText::new(plugin_dir.display().to_string())
                .monospace()
                .weak(),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("📁 フォルダを開く").clicked() {
                let _ = crate::susie_loader::ensure_plugin_dir();
                open_in_explorer(&plugin_dir);
            }
            if ui.button("⟳ プラグインを再読み込み").clicked() {
                crate::susie_loader::reload(s.susie_enabled, s.susie_allow_parallel);
            }
        });

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        // ロード済みプラグイン一覧 / 診断情報
        // 診断は "編集中の" enabled フラグを見る (OK 前にトグルした直後でも
        // チェックボックス表示と診断パネルが同じ状態を示すようにする)。
        ui.label(egui::RichText::new("ロード済みプラグイン").strong());
        ui.add_space(4.0);
        let status = crate::susie_loader::pool_status(s.susie_enabled);
        let plugins: Vec<crate::susie_loader::PluginInfo> = if matches!(
            status,
            crate::susie_loader::PoolStatus::ReadyWithPlugins { .. }
        ) {
            crate::susie_loader::try_get_pool()
                .map(|pool| pool.plugins().to_vec())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        crate::ui_susie_diagnostic::render_diagnostic(ui, &status, &plugins);
    });
}

/// 本体とsnapshotで共用する描画。I/Oは提出後にworkerだけが行う。
pub(super) fn draw_diagnostics_export(
    ui: &mut egui::Ui,
    view: &crate::diagnostics::ExportView,
) -> (bool, Option<std::path::PathBuf>) {
    use crate::diagnostics::ExportView;
    let submit = ui
        .add_enabled(
            !matches!(view, ExportView::Running),
            egui::Button::new("ログを zip にする"),
        )
        .clicked();
    let mut open_folder = None;
    match view {
        ExportView::Running => {
            ui.label("保存中…");
        }
        ExportView::Finished(Ok(saved)) => {
            ui.add_space(6.0);
            ui.colored_label(
                egui::Color32::from_rgb(120, 200, 120),
                format!("保存しました: {}", saved.path.display()),
            );
            if saved.evidence_incomplete {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "証拠不完全: 一部のログが欠けています。残っているログを保存しました",
                );
            }
            if let Some(parent) = saved.path.parent() {
                if ui.button("保存先フォルダを開く").clicked() {
                    open_folder = Some(parent.to_path_buf());
                }
            }
        }
        ExportView::Finished(Err(message)) => {
            ui.add_space(6.0);
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("書き出しに失敗しました: {message}"),
            );
        }
        ExportView::Idle => {}
    }
    (submit, open_folder)
}

/// 開発者 / 診断ページ。
///
/// 普通の利用者が「再生できない」「重い」等の不具合をサポートに伝えるとき、
/// コマンドライン引数や `%APPDATA%` の手探りなしでログを集められるようにする。
pub(super) fn page_developer(ui: &mut egui::Ui, state: &mut PreferencesState) {
    #[cfg(debug_assertions)]
    if ui.button("AI 説明文の初回案内 (開発用)").clicked() {
        state.vlm_download_requested = true;
    }
    ui.label(
        "不具合をサポートに調べてもらうための診断機能です。\n\
         通常の利用では設定する必要はありません。",
    );
    ui.add_space(12.0);

    // ── 診断情報の書き出し ──────────────────────────────────────
    anchored(ui, state, "developer/diagnostics", |ui, state| {
        ui.label(egui::RichText::new("診断情報").strong());
        ui.add_space(4.0);
        ui.label(
            "動作ログ・エラーログ・(記録していれば) 性能ログを 1 つの zip に\n\
         まとめてデスクトップに保存します。サポートへはこの zip を送ってください。",
        );
        ui.add_space(6.0);

        let (submit, open_folder) = draw_diagnostics_export(ui, &state.diag_export_view);
        if submit {
            state.diag_export_submit = true;
        }
        if let Some(folder) = open_folder {
            open_in_explorer(&folder);
        }

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("※ zip にはファイル名やフォルダのパスが含まれます。")
                .weak()
                .size(11.0),
        );
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    // ── 性能ログ ────────────────────────────────────────────────
    anchored(ui, state, "developer/performance-log", |ui, state| {
        ui.label(egui::RichText::new("性能ログ").strong());
        ui.add_space(4.0);
        ui.checkbox(
            &mut state.settings.perf_log_enabled,
            "性能ログを記録する (次回起動から有効)",
        )
        .on_hover_text(
            "OFF (既定): 性能ログは記録しません。\n\
         ON: フレーム単位の詳細な性能イベントを記録します。\n\
         「動作が重い」「カクつく」といった不具合をサポートに調べてもらうときだけ\n\
         ON にしてください。ログファイルが大きくなるため、普段は OFF のままで\n\
         問題ありません。変更は次回起動時から反映されます。",
        );
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    ui.label(
        egui::RichText::new(
            "※ 動作ログ・エラーログは常に記録されています (古いものは自動的に\n  \
             整理されるためディスクを圧迫しません)。上の「ログを zip にする」で\n  \
             まとめて取り出せます。",
        )
        .weak()
        .size(11.0),
    );
}

fn open_in_explorer(path: &std::path::Path) {
    // Explorer でフォルダを開く。path が存在しなければ何もしない。
    if !path.exists() {
        return;
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod ai_model_info_tests {
    use super::*;
    use crate::ai::runtime::directml::{
        AdapterDisplay, AdapterDisplayState, AdapterKind, RegistrationRoute,
    };
    use egui_kittest::kittest::Queryable;

    #[test]
    fn backend_page_uses_injected_starter_and_defaults_to_no_probe_in_ui_tests() {
        thread_local! {
            static STARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        }
        fn fake_start(_ctx: &egui::Context) {
            STARTS.with(|starts| starts.set(starts.get() + 1));
        }
        let state = PreferencesState::for_commit(
            &Settings::default(),
            #[cfg(windows)]
            &[],
        );
        assert!(std::ptr::fn_addr_eq(
            state.gpu_display_starter,
            super::super::start_ai_gpu_display as fn(&egui::Context)
        ));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, 900.0))
            .build_ui_state(|ui, state| page_ai_backend(ui, state), state);
        // The actual page, including its startup boundary, uses the no-op
        // default. No DirectML worker, vendor query or ASR child is started.
        harness.run();
        STARTS.with(|starts| starts.set(0));
        harness.state_mut().gpu_display_starter = fake_start;
        harness.run_steps(2);
        assert!(STARTS.with(|starts| starts.get()) > 0);
    }

    #[test]
    fn sana_colorize_page_uses_injected_starter_and_defaults_to_no_probe_in_ui_tests() {
        thread_local! {
            static STARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        }
        fn fake_start(_ctx: &egui::Context) {
            STARTS.with(|starts| starts.set(starts.get() + 1));
        }
        let state = PreferencesState::for_commit(
            &Settings::default(),
            #[cfg(windows)]
            &[],
        );
        assert!(std::ptr::fn_addr_eq(
            state.directml_display_starter,
            super::super::start_directml_display as fn(&egui::Context)
        ));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, 900.0))
            .build_ui_state(|ui, state| page_sana_colorize_addon(ui, state), state);
        // Open this page directly, without visiting the backend page or panel.
        // The test default is a no-op and must not start native GPU queries.
        harness.run();
        STARTS.with(|starts| starts.set(0));
        harness.state_mut().directml_display_starter = fake_start;
        harness.run_steps(2);
        assert!(STARTS.with(|starts| starts.get()) > 0);
    }

    fn ai_colorize_v6_preferences_fixture(installed: bool) -> PreferencesState {
        let mut state = PreferencesState::for_commit(
            &Settings::default(),
            #[cfg(windows)]
            &[],
        );
        let mut app = crate::app::setup_app_for_test();
        app.sana_colorize_addon = crate::sana_colorize_addon::SanaColorizeAddon::new(
            r"C:\mIV\addons\sana-colorize".into(),
        );
        app.light_v6_colorize_addon = crate::light_v6_colorize_addon::LightV6ColorizeAddon::new(
            r"C:\mIV\addons\light-v6-colorize".into(),
        );
        let mut sana = crate::sana_colorize_addon::Snapshot::installed_for_test(1).state;
        let mut v6 = crate::light_v6_colorize_addon::Snapshot::installed_for_test(1).state;
        if let crate::sana_colorize_addon::InstallationState::Installed(models) = &mut sana {
            models.bytes = 2_700_000_000;
        }
        if let crate::light_v6_colorize_addon::InstallationState::Installed(models) = &mut v6 {
            models.bytes = 191_335_312;
        }
        app.sana_colorize_addon
            .queue_completion_for_test(if installed {
                sana
            } else {
                crate::sana_colorize_addon::InstallationState::Missing
            });
        app.light_v6_colorize_addon
            .queue_completion_for_test(if installed {
                v6
            } else {
                crate::light_v6_colorize_addon::InstallationState::Missing
            });
        app.sana_colorize_addon.poll();
        app.light_v6_colorize_addon.poll();
        use crate::ai::sana_colorize::input::AiColorizeInputKind;
        state.sana_colorize_view = app.ai_colorize_preferences_view(AiColorizeInputKind::Sana);
        state.light_v6_colorize_view =
            app.ai_colorize_preferences_view(AiColorizeInputKind::LightV6);
        assert_eq!(state.sana_colorize_view.size.is_some(), installed);
        assert_eq!(state.light_v6_colorize_view.size.is_some(), installed);
        state
    }

    #[test]
    fn ai_colorize_v6_preferences_rows_route_download_remove_and_folder_to_model() {
        use crate::ai::sana_colorize::input::AiColorizeInputKind;
        for (label, installed) in [
            ("ダウンロード", false),
            ("削除", true),
            ("フォルダを開く", true),
        ] {
            for (index, model) in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6]
                .into_iter()
                .enumerate()
            {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 1400.0))
                    .build_ui_state(
                        |ui, state| page_sana_colorize_addon(ui, state),
                        ai_colorize_v6_preferences_fixture(installed),
                    );
                harness.run();
                harness.get_by_label(super::super::super::sana_colorize_addon::DIALOG_TITLE);
                harness.get_by_label("AI 着色モデル (V6)");
                assert_eq!(
                    harness
                        .get_all_by_label(if installed {
                            "導入済みです"
                        } else {
                            "未導入です"
                        })
                        .count(),
                    2
                );
                harness
                    .get_all_by_label(label)
                    .nth(index)
                    .expect("both model rows")
                    .click();
                harness.run();
                let state = harness.state();
                assert_eq!(
                    state.sana_colorize_download_requested,
                    (label == "ダウンロード").then_some(model)
                );
                assert_eq!(
                    state.sana_colorize_remove_requested,
                    (label == "削除").then_some(model)
                );
                assert_eq!(
                    state.sana_colorize_folder_requested,
                    (label == "フォルダを開く").then_some(model)
                );
            }
        }
    }

    mod gpu_tests {
        #[test]
        fn ai_colorize_v6_preferences_rows_snapshots() {
            use super::*;
            let mut results = egui_kittest::SnapshotResults::default();
            for (name, theme, installed) in [
                (
                    "preferences_ai_colorize_v6_missing_light",
                    crate::os_theme::ResolvedTheme::Light,
                    false,
                ),
                (
                    "preferences_ai_colorize_v6_installed_dark",
                    crate::os_theme::ResolvedTheme::Dark,
                    true,
                ),
            ] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 1400.0))
                    .build_ui_state(
                        move |ui, state| {
                            crate::os_theme::apply_resolved(ui.ctx(), theme);
                            page_sana_colorize_addon(ui, state);
                        },
                        ai_colorize_v6_preferences_fixture(installed),
                    );
                harness.run();
                harness.snapshot(name);
                results.extend(harness.take_snapshot_results());
            }
            results.unwrap();
        }

        #[test]
        fn hq_preferences_mode_choices_available_snapshot_dark() {
            use super::*;
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(620.0, 110.0))
                .build_ui_state(
                    |root_ui, selected| {
                        crate::os_theme::apply_resolved(
                            root_ui.ctx(),
                            crate::os_theme::ResolvedTheme::Dark,
                        );
                        crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                draw_ai_feature_modes(
                                    ui,
                                    selected,
                                    crate::hq_model_addon::Admission::Downloaded,
                                );
                            });
                        });
                    },
                    AiFeatureMode::HighQuality,
                );
            harness.run();
            harness.snapshot("hq_preferences_mode_choices_available_dark");
        }
    }

    #[test]
    fn backend_gpu_information_shows_pending_failure_memory_kind_and_creation_route() {
        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            for (adapter, route, expected_gpu, expected_route) in [
                (
                    AdapterDisplayState::Checking,
                    RegistrationRoute::None,
                    "確認中".to_owned(),
                    "まだ準備していません",
                ),
                (
                    AdapterDisplayState::Unavailable,
                    RegistrationRoute::OrtDefault,
                    "確認できませんでした".to_owned(),
                    "標準設定",
                ),
                (
                    AdapterDisplayState::Ready(AdapterDisplay {
                        name: "selected GPU".into(),
                        device_id: 2,
                        dedicated_bytes: 2 * 1024 * 1024 * 1024,
                        shared_bytes: 8 * 1024 * 1024 * 1024,
                        kind: AdapterKind::Integrated,
                    }),
                    RegistrationRoute::Selected(2),
                    "selected GPU (内蔵、GPU メモリ 専用 2.0 GB / 共有 8.0 GB)".to_owned(),
                    "優先 GPU",
                ),
                (
                    AdapterDisplayState::Ready(AdapterDisplay {
                        name: "unknown GPU".into(),
                        device_id: 2,
                        dedicated_bytes: 0,
                        shared_bytes: 8 * 1024 * 1024 * 1024,
                        kind: AdapterKind::Unknown,
                    }),
                    RegistrationRoute::Cpu,
                    "unknown GPU (種類は不明、GPU メモリ 専用 0.0 GB / 共有 8.0 GB)".to_owned(),
                    "CPU",
                ),
                (
                    AdapterDisplayState::Ready(AdapterDisplay {
                        name: "discrete GPU".into(),
                        device_id: 1,
                        dedicated_bytes: 24 * 1024 * 1024 * 1024,
                        shared_bytes: 8 * 1024 * 1024 * 1024,
                        kind: AdapterKind::Discrete,
                    }),
                    RegistrationRoute::Selected(1),
                    "discrete GPU (外付け、GPU メモリ 専用 24.0 GB / 共有 8.0 GB)".to_owned(),
                    "優先 GPU",
                ),
            ] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(600.0, 950.0))
                    .build_ui(move |ui| {
                        crate::os_theme::apply_resolved(ui.ctx(), theme);
                        draw_ai_gpu_info(
                            ui,
                            adapter.clone(),
                            route,
                            Some(&Ok(Some(crate::gpu_info::GpuVendor::Nvidia))),
                            Some(&Ok("ASR GPU".into())),
                        );
                    });
                harness.run();
                harness.get_by_label(&format!("DirectML の優先 GPU: {expected_gpu}"));
                harness.get_by_label(&format!(
                    "最後に準備した AI モデルの GPU 設定 (DirectML): {expected_route}"
                ));
                harness.get_by_label("準備済みのモデルを使っても変わりません。標準設定は Windows の既定の GPU と同じとは限りません。");
                harness.get_by_label("TensorRT: 使えます (NVIDIA の GPU)");
                harness.get_by_label("文字起こし: ASR GPU");
            }
        }
        for (asr, expected) in [
            (None, "確認中"),
            (Some(Err("inventory failed".into())), "確認できませんでした"),
        ] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(600.0, 950.0))
                .build_ui(move |ui| {
                    draw_ai_gpu_info(
                        ui,
                        AdapterDisplayState::Checking,
                        RegistrationRoute::None,
                        None,
                        asr.as_ref(),
                    );
                });
            harness.run();
            harness.get_by_label(&format!("文字起こし: {expected}"));
            harness.get_by_label("TensorRT: 確認中");
        }
    }

    #[test]
    fn installed_asr_estimate_is_visible_on_backend_page_without_setup() {
        use crate::ai::model_footprint::{FootprintKey, assert_test_table_rendered};
        assert_test_table_rendered(FootprintKey::Asr, |ui| {
            draw_ai_gpu_info(
                ui,
                AdapterDisplayState::Checking,
                RegistrationRoute::None,
                None,
                Some(&Ok("installed ASR GPU".into())),
            );
        });
    }

    #[test]
    fn editing_preferences_use_both_table_entries_when_installed_or_missing() {
        use crate::ai::model_footprint::{FootprintKey, assert_test_table_rendered};
        for installed in [false, true] {
            for kind in [
                crate::ai::ModelKind::InpaintMiGan,
                crate::ai::ModelKind::SubjectMatte,
            ] {
                let mut state = PreferencesState::for_commit(
                    &Settings::default(),
                    #[cfg(windows)]
                    &[],
                );
                if installed {
                    state.editing_addon_status = crate::editing_addon::AddonStatus::Valid {
                        version: "fixture".into(),
                    };
                }
                assert_test_table_rendered(FootprintKey::Model(kind), move |ui| {
                    page_editing_addon(ui, &mut state);
                });
            }
        }
    }

    #[test]
    fn mode_radios_read_the_table_and_preserve_the_selected_mode() {
        use crate::ai::model_footprint::{
            FootprintKey, lookup, mode_models, mode_tooltip, with_test_footprint,
        };
        for mode in [AiFeatureMode::Light, AiFeatureMode::HighQuality] {
            for model in mode_models(mode) {
                let mut entry = lookup(model);
                entry.machine_label = "table machine sentinel";
                with_test_footprint(FootprintKey::Model(model), entry, || {
                    let mut harness = crate::test_ui::builder()
                        .with_context_setup(|ctx| {
                            crate::ui_fonts::configure_fonts(ctx);
                            ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
                        })
                        .with_size(egui::vec2(1093.0, 900.0))
                        .build_ui_state(
                            |ui, selected| {
                                draw_ai_feature_modes(
                                    ui,
                                    selected,
                                    crate::hq_model_addon::Admission::Missing,
                                )
                            },
                            AiFeatureMode::Disabled,
                        );
                    harness.run();
                    let label = crate::hq_model_addon::mode_choice_label(
                        mode,
                        crate::hq_model_addon::Admission::Missing,
                    );
                    harness.get_by_label(&label).hover();
                    harness.run();
                    let tooltip = mode_tooltip(mode);
                    assert!(tooltip.contains("table machine sentinel"));
                    harness.get_by_label(&tooltip);
                    assert_eq!(*harness.state(), AiFeatureMode::Disabled);
                    harness.get_by_label(&label).click();
                    harness.run();
                    assert_eq!(*harness.state(), mode);
                });
            }
        }
    }

    #[test]
    fn mode_footprint_tooltips_fit_small_viewports() {
        use crate::ai::model_footprint::mode_tooltip;
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
            for mode in [AiFeatureMode::Light, AiFeatureMode::HighQuality] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(|ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
                    })
                    .with_size(size)
                    .build_ui_state(
                        |ui, selected| {
                            draw_ai_feature_modes(
                                ui,
                                selected,
                                crate::hq_model_addon::Admission::Missing,
                            )
                        },
                        AiFeatureMode::Disabled,
                    );
                harness.run();
                harness
                    .get_by_label(&crate::hq_model_addon::mode_choice_label(
                        mode,
                        crate::hq_model_addon::Admission::Missing,
                    ))
                    .hover();
                harness.run();
                let rect = harness.get_by_label(&mode_tooltip(mode)).rect();
                assert!(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(rect),
                    "{mode:?} {size:?}: {rect:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod ai_size_limit_preferences_tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn manga_size_limit_third_row_explanation_and_edit_preserve_other_limits() {
        let explanation =
            "白黒漫画モデルを使うページは、アップスケールの上限とこの上限の広いほうで判定します。";
        let size = egui::vec2(600.0, 360.0);
        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    move |root_ui, settings| {
                        crate::os_theme::apply_resolved(root_ui.ctx(), theme);
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            draw_ai_size_limit_preferences(ui, settings);
                        });
                    },
                    Settings::default(),
                );
            harness.run();
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let mut previous_bottom = 0.0;
            for label in ["アップスケール:", "ノイズ除去:", "白黒漫画モデル:"] {
                let control = harness.get_by_role_and_label(egui::accesskit::Role::ComboBox, label);
                let rect = control.rect();
                assert!(viewport.contains_rect(rect), "{label}: {rect:?}");
                assert!(
                    rect.top() >= previous_bottom,
                    "the manga limit must be the third row"
                );
                previous_bottom = rect.bottom();
            }
            assert!(viewport.contains_rect(harness.get_by_label(explanation).rect()));
            assert_eq!(
                harness
                    .get_by_role_and_label(egui::accesskit::Role::ComboBox, "白黒漫画モデル:")
                    .value()
                    .as_deref(),
                Some("4096 x 2048 未満"),
            );
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "白黒漫画モデル:")
                .click();
            harness.run();
            for label in AI_SIZE_LIMIT_LABELS {
                harness.get_by_role_and_label(egui::accesskit::Role::Button, label);
            }
            // Every candidate exists (checked above). Pick a non-default one that is
            // visible without scrolling in this small window, so the click goes
            // through the ordinary pointer path and the real setter.
            let choice = "2048 x 2048 未満";
            let node = harness.get_by_role_and_label(egui::accesskit::Role::Button, choice);
            // FullNodeId packs egui's local widget ID above the tree index,
            // matching the existing UI snapshot helpers.
            let full_id: u128 = node.accesskit_node().id().into();
            let id = unsafe { egui::Id::from_high_entropy_bits((full_id >> 64) as u64) };
            let response = harness.ctx.read_response(id).unwrap();
            assert!(
                response.interact_rect.contains(node.rect().center()),
                "the chosen candidate must be pointer-clickable: {response:?}"
            );
            node.click();
            harness.run();
            assert_eq!(
                harness.state().manga_upscale_size_limit,
                crate::ai::upscale::AiProcessSizeLimit::square(2048)
            );
            assert_eq!(harness.state().ai_upscale_size_limit, None);
            assert_eq!(harness.state().ai_denoise_size_limit, None);
            harness.run();
            assert_eq!(
                harness
                    .get_by_role_and_label(egui::accesskit::Role::ComboBox, "白黒漫画モデル:")
                    .value()
                    .as_deref(),
                Some(choice),
                "the real setting edit must persist into the next frame"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_assignment_1095_all_context_long_label_wraps_inside_inset() {
        let action = *KeyAction::all()
            .iter()
            .filter(|action| action.is_user_facing())
            .max_by_key(|&&action| compact_key_action_label(action).chars().count())
            .unwrap();
        for width in [120.0, 160.0] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(width, 400.0))
                .build_ui_state(
                    move |ui, state: &mut (egui::Rect, egui::Rect, egui::Rect)| {
                        state.0 = ui.available_rect_before_wrap();
                        // The exact renderer used by place "all"; omit the
                        // independent key picker and assignment-candidate list.
                        state.1 = super::draw_command_context_assignment(ui, action)
                            .inner
                            .rect;
                        assert!(state.1.height() > ui.spacing().interact_size.y);
                        state.2 = ui.label("after").rect;
                    },
                    (
                        egui::Rect::NOTHING,
                        egui::Rect::NOTHING,
                        egui::Rect::NOTHING,
                    ),
                );
            harness.run();
            let (parent, label, after) = *harness.state();
            assert!((label.left() - parent.left() - 12.0).abs() <= 0.5);
            assert!(label.right() <= parent.right() + 0.5);
            assert!(after.top() > label.bottom());
        }
    }

    use super::{
        AI_SIZE_LIMIT_OPTIONS, KeyboardPickerCell, OperationAssignmentTab,
        OperationAssignmentTarget, PreferencesState, apply_command_editor, bake_stage_rows,
        close_assignment_editors, command_action_matches_filter, command_key_labels_match_filter,
        compact_key_action_label, compact_operation_label, compact_operation_label_with_suffixes,
        effective_mouse_button_action, external_tool_batch_behavior_note,
        external_tool_key_slot_label, keyboard_picker_cell_width, keyboard_picker_label_width,
        keyboard_picker_main_rows, modifier_hold_editor_choice, mouse_assignment_labels,
        natural_operation_label_cmp, open_operation_assignment_editor,
        operation_assignment_tab_enabled, ring_bindings_for_key_action,
    };
    use crate::app::MAX_TEXTURE_DIM;
    use crate::keymap::{Chord, KeyAction, KeyContext, KeyName, ModKind};
    use crate::ring_shortcut::{
        MouseGestureBinding, MouseGestureDirection, RightDragContext, RightDragMode, RingActionId,
        RingShortcutContext, RingShortcutSettings,
    };
    use eframe::egui;
    use std::{collections::HashSet, sync::Arc};

    #[test]
    fn specified_scale_editor_off_on_restores_pixel_and_percent_values() {
        use crate::settings::{
            FullscreenSpecifiedScale, SpecifiedScaleAxis, SpecifiedScaleAxisSetting,
        };
        use eframe::egui;
        use egui_kittest::kittest::Queryable;

        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(300.0, 540.0))
            .build_ui_state(
                |root_ui, (value, changed, fonts_ready)| {
                    let ctx = &root_ui.ctx().clone();
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        *fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let mut max_tenths = 50;
                        *changed = super::draw_fullscreen_specified_scale_settings(
                            ui,
                            value,
                            &mut max_tenths,
                        );
                    });
                },
                (
                    FullscreenSpecifiedScale {
                        width: SpecifiedScaleAxisSetting::enabled(
                            SpecifiedScaleAxis::LogicalPixels(800),
                        ),
                        height: SpecifiedScaleAxisSetting::enabled(
                            SpecifiedScaleAxis::PercentTenths(123),
                        ),
                    },
                    false,
                    false,
                ),
            );
        harness.run();
        assert!(!harness.state().1, "drawing alone must not edit the draft");
        harness.get_by_label("幅を指定する").click();
        harness.run();
        assert_eq!(
            harness.state().0.width,
            SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(800))
        );
        assert_eq!(
            harness.state().0.height,
            SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::PercentTenths(123))
        );
        harness.get_by_label("高さを指定する").click();
        harness.run();
        assert_eq!(
            harness.state().0,
            FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(800)),
                height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(123))
            }
        );
        harness.get_by_label("幅を指定する").click();
        harness.run();
        assert_eq!(
            harness.state().0.width,
            SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(800))
        );
        assert_eq!(
            harness.state().0.height,
            SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(123))
        );
        harness.get_by_label("高さを指定する").click();
        harness.run();
        assert_eq!(
            harness.state().0.height,
            SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::PercentTenths(123))
        );
    }

    #[test]
    fn specified_scale_editor_unit_change_preserves_number_and_rounds_pixels() {
        use crate::settings::{
            FullscreenSpecifiedScale, SpecifiedScaleAxis, SpecifiedScaleAxisSetting,
        };
        use eframe::egui;
        use egui_kittest::kittest::Queryable;

        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(400.0, 540.0))
            .build_ui_state(
                |root_ui, (value, fonts_ready)| {
                    let ctx = &root_ui.ctx().clone();
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        *fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let mut max_tenths = 50;
                        super::draw_fullscreen_specified_scale_settings(ui, value, &mut max_tenths);
                    });
                },
                (
                    FullscreenSpecifiedScale {
                        width: SpecifiedScaleAxisSetting::enabled(
                            SpecifiedScaleAxis::PercentTenths(805),
                        ),
                        height: SpecifiedScaleAxisSetting::disabled(
                            SpecifiedScaleAxis::PercentTenths(800),
                        ),
                    },
                    false,
                ),
            );
        harness.run();
        harness
            .get_by(|node| {
                node.role() == egui::accesskit::Role::ComboBox
                    && node.value().as_deref() == Some("％")
                    && !node.is_disabled()
            })
            .click();
        harness.run();
        harness.get_by_label("px").click();
        harness.run();
        assert_eq!(
            harness.state().0.width,
            SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(81))
        );
        assert_eq!(
            harness.state().0.height,
            SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800))
        );
    }

    #[test]
    fn specified_scale_editor_numeric_text_keeps_valid_axis_values() {
        use crate::settings::{
            FullscreenSpecifiedScale, SpecifiedScaleAxis, SpecifiedScaleAxisSetting,
        };
        use eframe::egui;
        use egui_kittest::kittest::Queryable;

        for (axis, text, expected) in [
            (
                SpecifiedScaleAxis::PercentTenths(800),
                "12.5",
                SpecifiedScaleAxis::PercentTenths(125),
            ),
            (
                SpecifiedScaleAxis::LogicalPixels(800),
                "12.5",
                SpecifiedScaleAxis::LogicalPixels(13),
            ),
            (
                SpecifiedScaleAxis::PercentTenths(800),
                "0",
                SpecifiedScaleAxis::PercentTenths(1),
            ),
            (
                SpecifiedScaleAxis::LogicalPixels(800),
                "0",
                SpecifiedScaleAxis::LogicalPixels(1),
            ),
            (
                SpecifiedScaleAxis::PercentTenths(800),
                "1001",
                SpecifiedScaleAxis::PercentTenths(10000),
            ),
            (
                SpecifiedScaleAxis::LogicalPixels(800),
                "32769",
                SpecifiedScaleAxis::LogicalPixels(32768),
            ),
        ] {
            let pixels = matches!(axis, SpecifiedScaleAxis::LogicalPixels(_));
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(400.0, 520.0))
                .build_ui_state(
                    |root_ui, (value, fonts_ready)| {
                        let ctx = &root_ui.ctx().clone();
                        if !*fonts_ready {
                            crate::ui_fonts::configure_fonts(ctx);
                            *fonts_ready = true;
                            ctx.request_repaint();
                            return;
                        }
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let mut max_tenths = 50;
                            super::draw_fullscreen_specified_scale_settings(
                                ui,
                                value,
                                &mut max_tenths,
                            );
                        });
                    },
                    (
                        FullscreenSpecifiedScale {
                            width: SpecifiedScaleAxisSetting::enabled(axis),
                            height: SpecifiedScaleAxisSetting::disabled(
                                SpecifiedScaleAxis::PercentTenths(800),
                            ),
                        },
                        false,
                    ),
                );
            harness.run();
            let numeric = |node: &egui_kittest::kittest::AccessKitNode<'_>| {
                node.min_numeric_value() == Some(if pixels { 1.0 } else { 0.1 })
                    && node.max_numeric_value() == Some(if pixels { 32768.0 } else { 1000.0 })
                    && !node.is_disabled()
            };
            harness.get_by(numeric).focus();
            harness.run();
            // An incomplete numeric edit stays in the stock DragValue editor;
            // it must not publish an invalid typed setting.
            harness.get_by(numeric).type_text("-");
            harness.run();
            assert_eq!(
                harness.state().0.width,
                SpecifiedScaleAxisSetting::enabled(axis)
            );
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            harness.run();
            harness.get_by(numeric).type_text(text);
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            assert_eq!(
                harness.state().0.width,
                SpecifiedScaleAxisSetting::enabled(expected),
                "input={text}, pixels={pixels}"
            );
            assert!(harness.state().0.is_valid());
            assert_eq!(
                harness.state().0.height,
                SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800))
            );
        }
    }

    #[test]
    fn specified_scale_max_editor_numeric_text_updates_common_cap_within_bounds() {
        use crate::settings::FullscreenSpecifiedScale;
        use eframe::egui;
        use egui_kittest::kittest::Queryable;

        for (text, expected) in [("2.5", 25), ("0", 10), ("20.1", 200), ("1.14", 11)] {
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(500.0, 560.0))
                .build_ui_state(
                    |root_ui, (value, max_tenths, changed, fonts_ready)| {
                        let ctx = &root_ui.ctx().clone();
                        crate::ime_focus::install_ime_input_policy(ctx);
                        if !*fonts_ready {
                            crate::ui_fonts::configure_fonts(ctx);
                            *fonts_ready = true;
                            ctx.request_repaint();
                            return;
                        }
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            *changed |= super::draw_fullscreen_specified_scale_settings(
                                ui, value, max_tenths,
                            );
                        });
                    },
                    (FullscreenSpecifiedScale::default(), 50_u32, false, false),
                );
            harness.run();
            assert!(!harness.state().2, "drawing must not edit the common cap");
            let numeric = |node: &egui_kittest::kittest::AccessKitNode<'_>| {
                node.min_numeric_value() == Some(1.0)
                    && node.max_numeric_value() == Some(20.0)
                    && !node.is_disabled()
            };
            harness.get_by(numeric).focus();
            harness.run();
            harness.get_by(numeric).type_text("-");
            harness.run();
            assert_eq!(harness.state().1, 50, "incomplete edits stay unpublished");
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            harness.run();
            harness.get_by(numeric).type_text(text);
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            assert_eq!(harness.state().1, expected, "input={text}");
            assert!(harness.state().2, "cap edits must notify the caller");
            assert_eq!(harness.state().0, FullscreenSpecifiedScale::default());
        }
    }

    #[test]
    fn specified_scale_editor_narrow_controls_remain_visible_and_clickable() {
        use crate::settings::{
            FullscreenSpecifiedScale, SpecifiedScaleAxis, SpecifiedScaleAxisSetting,
        };
        use eframe::egui;
        use egui_kittest::kittest::Queryable;

        for width in [220.0, 280.0] {
            let size = egui::vec2(width, 640.0);
            let mut harness = crate::test_ui::builder().with_size(size).build_ui_state(
                |root_ui, (value, fonts_ready)| {
                    let ctx = &root_ui.ctx().clone();
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        *fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let mut max_tenths = 50;
                                super::draw_fullscreen_specified_scale_settings(
                                    ui,
                                    value,
                                    &mut max_tenths,
                                );
                            });
                    });
                },
                (
                    FullscreenSpecifiedScale {
                        width: SpecifiedScaleAxisSetting::enabled(
                            SpecifiedScaleAxis::PercentTenths(10000),
                        ),
                        height: SpecifiedScaleAxisSetting::enabled(
                            SpecifiedScaleAxis::LogicalPixels(32768),
                        ),
                    },
                    false,
                ),
            );
            harness.run();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for label in ["幅を指定する", "高さを指定する"] {
                assert!(
                    screen.contains_rect(harness.get_by_label(label).rect()),
                    "{width}: {label}"
                );
            }
            for unit in ["％", "px"] {
                let control = harness.get_by(|node| {
                    node.role() == egui::accesskit::Role::ComboBox
                        && node.value().as_deref() == Some(unit)
                });
                assert!(
                    screen.contains_rect(control.rect()),
                    "{width}: {unit}; screen={screen:?}, control={:?}",
                    control.rect()
                );
            }
            harness.get_by_label("高さを指定する").click();
            harness.run();
            assert_eq!(
                harness.state().0.height,
                SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(32768))
            );
            harness.get_by_label("高さを指定する").click();
            harness.run();
            assert_eq!(
                harness.state().0.height,
                SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(32768))
            );
        }
    }

    #[test]
    fn single_export_bake_stage_row_updates_its_setting() {
        let mut settings = crate::settings::Settings::default();
        let (_, field, _) = bake_stage_rows()
            .into_iter()
            .find(|(label, _, _)| *label == "エクスポート (1 枚)")
            .expect("single export row");
        *field(&mut settings) = crate::bake_stage::BakeStage::Edits;

        assert_eq!(
            settings.bake_stage_export,
            crate::bake_stage::BakeStage::Edits
        );
        assert_eq!(bake_stage_rows().len(), 5);
    }

    #[test]
    fn external_tool_key_slot_labels_mark_the_ten_slot_boundary() {
        assert_eq!(external_tool_key_slot_label(0), "1");
        assert_eq!(external_tool_key_slot_label(9), "10");
        assert_eq!(external_tool_key_slot_label(10), "なし（対象外）");
        assert_eq!(external_tool_key_slot_label(usize::MAX), "なし（対象外）");
    }

    #[test]
    fn external_tool_batch_note_is_only_for_os_default_batch() {
        use crate::external_tool::{ExternalTool, ExternalToolLaunch, SelectionPolicy};

        let mut tool = ExternalTool::defaults_for_viewing();
        tool.selection = SelectionPolicy::Batch;
        assert!(external_tool_batch_behavior_note(&tool).is_some());

        tool.selection = SelectionPolicy::Each;
        assert_eq!(external_tool_batch_behavior_note(&tool), None);

        tool.selection = SelectionPolicy::Batch;
        tool.launch = ExternalToolLaunch::Association {
            handler_id: "handler".to_string(),
        };
        assert_eq!(external_tool_batch_behavior_note(&tool), None);
    }

    /// AI サイズ上限プリセットの長辺は GPU テクスチャ上限 (8192) を超えてはならない。
    /// render-to-target 後も最終 AI / composite は `MAX_TEXTURE_DIM` 以下に保つ。
    /// また表示は「長辺 x 短辺」なので short <= long を保つ。
    #[test]
    fn ai_size_limit_presets_stay_within_gpu_texture_limit() {
        let max = MAX_TEXTURE_DIM as u32;
        for (long, short, label) in AI_SIZE_LIMIT_OPTIONS {
            assert!(
                long <= max,
                "preset '{label}' long_edge {long} exceeds MAX_TEXTURE_DIM {max}"
            );
            assert!(
                short <= long,
                "preset '{label}' short_edge {short} exceeds long_edge {long}"
            );
        }
        // 最大プリセットが 8192 x 8192 であること (要望: 8192 まで対応)。
        let largest = AI_SIZE_LIMIT_OPTIONS.last().copied().unwrap();
        assert_eq!((largest.0, largest.1), (max, max));
    }

    #[test]
    fn operation_labels_sort_numbers_naturally() {
        let mut labels = vec![
            "サムネイル列数を20列に",
            "サムネイル列数を11列に",
            "サムネイル列数を10列に",
            "サムネイル列数を1列に",
            "サムネイル列数を2列に",
            "サムネイル列数を9列に",
        ];
        labels.sort_by(|a, b| natural_operation_label_cmp(a, b));
        assert_eq!(
            labels,
            vec![
                "サムネイル列数を1列に",
                "サムネイル列数を2列に",
                "サムネイル列数を9列に",
                "サムネイル列数を10列に",
                "サムネイル列数を11列に",
                "サムネイル列数を20列に",
            ]
        );
    }

    #[test]
    fn sequential_switch_compaction_changes_only_the_two_broken_labels() {
        const LEGACY_SUFFIXES: &[&str] = &[
            "を切り替える",
            "に切り替える",
            "を表示する",
            "を開始または終了する",
            "を開始または確定する",
            "する",
        ];

        let changed: Vec<_> = KeyAction::all()
            .iter()
            .copied()
            .filter_map(|action| {
                let description = action.description();
                let before = compact_operation_label_with_suffixes(description, LEGACY_SUFFIXES);
                let after = compact_operation_label(description);
                (before != after).then_some((action, before, after))
            })
            .collect();

        assert_eq!(
            changed,
            vec![
                // §1.931: same "…を順に切り替える" shape as VideoLoop.
                (
                    KeyAction::ViewCvdSimCycle,
                    "色覚シミュレーションの型を順".to_string(),
                    "色覚シミュレーションの型".to_string(),
                ),
                (
                    KeyAction::VideoLoop,
                    "動画のループ方式を順".to_string(),
                    "動画のループ方式".to_string(),
                ),
                (
                    KeyAction::VideoSpeedCycle,
                    "決めた再生速度を順".to_string(),
                    "決めた再生速度".to_string(),
                ),
                (
                    KeyAction::VideoScaleFilterNext,
                    "動画の拡大方法を順".to_string(),
                    "動画の拡大方法".to_string(),
                ),
            ]
        );
    }

    #[test]
    fn source_chord_candidates_match_shared_operation_and_key_filters() {
        let action = KeyAction::GridToggleStackMode;
        let key_labels = vec!["F11".to_string(), "Ctrl+Alt+Numpad9".to_string()];

        assert!(command_action_matches_filter(action, "スタック"));
        assert!(!command_action_matches_filter(action, "動画のミュート"));
        assert!(command_key_labels_match_filter(&key_labels, "f11"));
        assert!(command_key_labels_match_filter(&key_labels, "numpad9"));
        assert!(!command_key_labels_match_filter(&key_labels, "F12"));
    }

    #[test]
    fn script_939_source_chord_candidates_identify_all_slot_contexts_and_select_exact_action() {
        let keymap = crate::keymap::Keymap::default();
        let mut state = zoom_key_editor_state();
        let chord = Chord::key(crate::keymap::KeyName::F16);
        for number in 1..=20 {
            let mut labels = HashSet::new();
            for (prefix, place) in [
                ("ScriptSlot", "全体共通"),
                ("GridScriptSlot", "サムネイル一覧"),
                ("FsImageScriptSlot", "画像フルスクリーン"),
                ("FsVideoScriptSlot", "動画フルスクリーン"),
            ] {
                let action = KeyAction::from_ini_name(&format!("{prefix}{number}")).unwrap();
                let label = super::chord_assignment_candidate_label(action, None);
                assert_eq!(label, format!("スクリプト操作 {number} ({place})"));
                assert!(labels.insert(label));
                assert_eq!(
                    super::chord_assignment_candidate_label(action, Some(action.context())),
                    format!("スクリプト操作 {number}")
                );
                super::assign_chord_to_action_editor(&mut state, &keymap, action, chord);
                assert_eq!(
                    state.operation_assignment_editor.as_ref().unwrap().target,
                    OperationAssignmentTarget::Key(action)
                );
                assert_eq!(state.command_edit_loaded_for, Some(action));
                assert!(
                    state
                        .command_chord_inputs
                        .iter()
                        .any(|input| input == "F16")
                );
            }
            assert_eq!(labels.len(), 4);
        }
    }

    #[test]
    fn script_939_edit_candidates_lists_and_keyboard_tooltips_keep_each_actual_context() {
        let actions = [
            KeyAction::FsScrubZoomHold,
            KeyAction::EraseScrubZoomHold,
            KeyAction::ConcealScrubZoomHold,
            KeyAction::CropScrubZoomHold,
            KeyAction::TextScrubZoomHold,
            KeyAction::LaScrubZoomHold,
        ];
        let mut state = zoom_key_editor_state();
        state.operation_keyboard_context = None;
        state.command_filter.clear();
        state.command_key_filter.clear();
        let keymap = crate::keymap::Keymap::default();
        let overview = super::command_overview_rows(&state, &keymap, &Default::default());
        let list =
            super::command_list_rows(&state, &keymap, &Default::default(), &Default::default());
        let tooltip = super::keyboard_chord_tooltip(
            &keymap,
            Chord::ctrl(crate::keymap::KeyName::Space),
            None,
        );
        let mut labels = HashSet::new();
        for action in actions {
            let label = super::chord_assignment_candidate_label(action, None);
            assert!(label.contains(action.context().description()));
            assert!(labels.insert(label.clone()));
            for rows in [&overview, &list] {
                let row = rows
                    .iter()
                    .find(|row| row.target == super::OperationOverviewTarget::Key(action))
                    .unwrap();
                assert_eq!(row.context, action.context().description());
            }
            assert!(tooltip.contains(action.context().description()));
            assert!(super::command_action_matches_filter(
                action,
                action.context().description()
            ));
            if action != KeyAction::FsScrubZoomHold {
                assert_eq!(
                    super::chord_assignment_candidate_label(
                        action,
                        Some(crate::keymap::KeyContext::Erase)
                    ),
                    label
                );
                assert!(super::command_action_matches_filter(action, "編集モード"));
            }
        }
        assert_eq!(labels.len(), 6);
    }

    #[test]
    fn script_939_conflict_labels_preserve_same_named_peers_from_every_screen() {
        let keymap = crate::keymap::Keymap::from_ini_str(
            "[Global]\nScriptSlot1 = F16\n[Grid]\nGridScriptSlot1 = F16\n[FsImage]\nFsImageScriptSlot1 = F16\n[FsVideo]\nFsVideoScriptSlot1 = F16\n",
        );
        let conflicts = keymap.binding_conflicts();
        let label =
            super::command_slot_conflict_label(&conflicts, KeyAction::ScriptSlot1, "F16").unwrap();
        for (action, place) in [
            (KeyAction::GridScriptSlot1, "サムネイル一覧"),
            (KeyAction::FsImageScriptSlot1, "画像フルスクリーン"),
            (KeyAction::FsVideoScriptSlot1, "動画フルスクリーン"),
        ] {
            let expected = format!("スクリプト操作 1 ({place})");
            assert_eq!(super::contextual_key_action_label(action), expected);
            assert_eq!(label.matches(&expected).count(), 1);
            let reverse = super::command_slot_conflict_label(&conflicts, action, "F16").unwrap();
            assert_eq!(reverse, "「スクリプト操作 1 (全体共通)」と競合");
        }
    }

    #[test]
    fn script_939_screen_slots_use_scoped_key_rows_and_preserve_global_ring_rows() {
        let mut state = zoom_key_editor_state();
        state.command_filter = "スクリプト操作".into();
        state.command_key_filter.clear();
        for &context in RingShortcutContext::all() {
            state.settings.ring_shortcuts.profile_mut(context).slots[0] = RingActionId::ScriptSlot1;
            state.settings.ring_shortcuts.set_right_drag_mode(
                super::right_drag_context_for_ring_context(context),
                crate::ring_shortcut::RightDragMode::RingShortcut,
            );
        }
        let keymap = crate::keymap::Keymap::default();
        for (context, prefix) in [
            (crate::keymap::KeyContext::Grid, "GridScriptSlot"),
            (crate::keymap::KeyContext::FsImage, "FsImageScriptSlot"),
            (crate::keymap::KeyContext::FsVideo, "FsVideoScriptSlot"),
        ] {
            state.operation_keyboard_context = Some(context);
            let rows = super::command_overview_rows(&state, &keymap, &Default::default());
            for number in 1..=20 {
                let action = KeyAction::from_ini_name(&format!("{prefix}{number}")).unwrap();
                let matching: Vec<_> = rows
                    .iter()
                    .filter(|row| row.target == super::OperationOverviewTarget::Key(action))
                    .collect();
                assert_eq!(matching.len(), 1);
                assert_eq!(matching[0].label, format!("スクリプト操作 {number}"));
                assert_eq!(
                    matching[0].assignments,
                    vec![("キー", Vec::<String>::new())]
                );
            }
            for row in &rows {
                if let super::OperationOverviewTarget::Key(action) = row.target {
                    assert!(
                        action.context() == context
                            || action.context() == crate::keymap::KeyContext::Global
                    );
                }
            }
            let global = rows
                .iter()
                .find(|row| {
                    row.target == super::OperationOverviewTarget::Key(KeyAction::ScriptSlot1)
                })
                .unwrap();
            assert!(
                global
                    .assignments
                    .iter()
                    .any(|(kind, labels)| *kind == "リング" && labels.len() == 3)
            );
        }
    }

    #[test]
    fn script_slot_ring_assignments_share_global_key_rows_and_descriptions() {
        let mut state = zoom_key_editor_state();
        let keymap = crate::keymap::Keymap::default();
        let actions: Vec<_> = RingActionId::available_for_context(RingShortcutContext::Grid)
            .into_iter()
            .filter(|action| action.script_slot_key_action().is_some())
            .collect();
        assert_eq!(actions.len(), 20);
        for ring in actions {
            let key = ring.script_slot_key_action().unwrap();
            let bindings = ring_bindings_for_key_action(key);
            assert_eq!(bindings.len(), 3);
            assert_eq!(compact_key_action_label(key), key.description());
            for &context in RingShortcutContext::all() {
                assert!(bindings.contains(&(context, ring.clone())));
                assert!(super::ring_action_has_key_action(context, &ring));
                assert_eq!(
                    super::ring_action_detail_label(&ring, context),
                    super::key_action_detail_label(key)
                );
            }
        }
        let ring = RingActionId::ScriptSlot1;
        for &context in RingShortcutContext::all() {
            state.settings.ring_shortcuts.profile_mut(context).slots[0] = ring.clone();
            state.settings.ring_shortcuts.set_right_drag_mode(
                super::right_drag_context_for_ring_context(context),
                crate::ring_shortcut::RightDragMode::RingShortcut,
            );
        }
        let rows = super::command_overview_rows(&state, &keymap, &Default::default());
        let row = rows
            .iter()
            .find(|row| {
                matches!(
                    row.target,
                    super::OperationOverviewTarget::Key(KeyAction::ScriptSlot1)
                )
            })
            .unwrap();
        for category in ["リング", "パッド"] {
            let labels = &row
                .assignments
                .iter()
                .find(|(name, _)| *name == category)
                .unwrap()
                .1;
            assert_eq!(labels.len(), 3, "{category}: {labels:?}");
        }
        assert!(!rows.iter().any(|row| matches!(
            &row.target,
            super::OperationOverviewTarget::Ring { action, .. } if *action == ring
        )));
    }

    #[test]
    fn saved_group_ring_assignments_share_key_rows_and_descriptions() {
        let mut state = zoom_key_editor_state();
        let keymap = crate::keymap::Keymap::default();
        let actions: Vec<_> = RingActionId::available_for_context(RingShortcutContext::Grid)
            .into_iter()
            .filter(|action| action.saved_group_key_action().is_some())
            .collect();
        assert_eq!(actions.len(), 44);
        for ring in actions {
            let key = ring.saved_group_key_action().unwrap();
            let bindings = ring_bindings_for_key_action(key);
            assert_eq!(bindings.len(), 3);
            for &context in RingShortcutContext::all() {
                assert!(bindings.contains(&(context, ring.clone())));
                assert!(super::ring_action_has_key_action(context, &ring));
                assert_eq!(ring.label_for_context(context), key.description());
                assert_eq!(
                    super::ring_action_detail_label(&ring, context),
                    super::key_action_detail_label(key),
                );
            }
        }
        let ring = RingActionId::OpenCollection1;
        for &context in RingShortcutContext::all() {
            state.settings.ring_shortcuts.profile_mut(context).slots[0] = ring.clone();
            state.settings.ring_shortcuts.set_right_drag_mode(
                super::right_drag_context_for_ring_context(context),
                crate::ring_shortcut::RightDragMode::RingShortcut,
            );
        }
        let rows = super::command_overview_rows(&state, &keymap, &Default::default());
        let row = rows
            .iter()
            .find(|row| {
                matches!(
                    row.target,
                    super::OperationOverviewTarget::Key(KeyAction::GridOpenCollection1)
                )
            })
            .unwrap();
        for category in ["リング", "パッド"] {
            let labels = &row
                .assignments
                .iter()
                .find(|(name, _)| *name == category)
                .unwrap()
                .1;
            assert_eq!(labels.len(), 3, "{category}: {labels:?}");
            for &context in RingShortcutContext::all() {
                assert!(labels.iter().any(|label| label.contains(context.label())));
            }
        }
        assert!(!rows.iter().any(|row| matches!(
            &row.target,
            super::OperationOverviewTarget::Ring { action, .. } if *action == ring
        )));
    }

    #[test]
    fn page_overview_toggle_name_survives_compaction_and_selects_the_shared_operation() {
        let action = KeyAction::FsPageOverviewToggle;
        let context = RingShortcutContext::ImageFullscreen;
        let ring = RingActionId::ImagePageOverview;
        let label = "ページ一覧の表示切替";
        assert_eq!(compact_key_action_label(action), label);
        assert_eq!(compact_operation_label(action.description()), label);
        assert_eq!(
            compact_operation_label(ring.label_for_context(context)),
            label
        );
        assert_eq!(
            super::key_action_detail_label(action),
            super::ring_action_detail_label(&ring, context)
        );
        assert!(!super::key_action_detail_label(action).contains("O キーと同じ操作"));
        assert!(super::key_action_detail_label(action).contains("もう一度実行すると一覧を閉じ"));

        let mut state = zoom_key_editor_state();
        let keymap = crate::keymap::Keymap::default();
        for filter in [label, "表示切替", "元のページ表示"] {
            state.command_filter = filter.to_string();
            let rows = super::command_overview_rows(&state, &keymap, &Default::default());
            assert_eq!(rows.len(), 1, "{filter}");
            assert_eq!(rows[0].label, label);
            assert!(
                matches!(rows[0].target, super::OperationOverviewTarget::Key(found) if found == action)
            );
        }
        open_operation_assignment_editor(
            &mut state,
            OperationAssignmentTarget::Key(action),
            OperationAssignmentTab::Keyboard,
        );
        assert_eq!(
            super::operation_assignment_editor_title(&OperationAssignmentTarget::Key(action)),
            format!("操作割り当て編集: {label}")
        );
        assert_eq!(
            ring_bindings_for_key_action(action),
            vec![(context, ring.clone())]
        );
        assert!(RingActionId::available_for_context(context).contains(&ring));
        assert!(RingActionId::available_for_mouse_button_context(context).contains(&ring));
        assert!(
            RingActionId::available_for_right_drag_context(RightDragContext::ImageFullscreen)
                .contains(&ring)
        );
    }

    #[test]
    fn operation_labels_keep_drive_commands_contiguous_with_zip_pdf_commands() {
        let mut rows: Vec<(KeyAction, String)> = KeyAction::all()
            .iter()
            .copied()
            .filter(|action| {
                action.drive_letter().is_some()
                    || action.switch_drive_letter().is_some()
                    || matches!(
                        action,
                        KeyAction::GridOpenSelectedAsPage | KeyAction::GridOpenSelectedAsList
                    )
            })
            .map(|action| {
                let label = compact_key_action_label(action);
                assert_eq!(label, compact_operation_label(action.description()));
                (action, label)
            })
            .collect();
        rows.sort_by(|(_, a), (_, b)| natural_operation_label_cmp(a, b));

        let drive_positions: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter_map(|(index, (action, _))| {
                (action.drive_letter().is_some() || action.switch_drive_letter().is_some())
                    .then_some(index)
            })
            .collect();
        assert_eq!(drive_positions.len(), 48);
        assert!(
            drive_positions
                .windows(2)
                .all(|pair| pair[1] == pair[0] + 1)
        );

        let first = drive_positions[0];
        let last = *drive_positions.last().unwrap();
        let drive_rows = &rows[first..=last];
        for (pair, expected_letter) in drive_rows.chunks_exact(2).zip('C'..='Z') {
            assert!(
                pair.iter()
                    .any(|(action, _)| action.drive_letter() == Some(expected_letter))
            );
            assert!(
                pair.iter()
                    .any(|(action, _)| action.switch_drive_letter() == Some(expected_letter))
            );
        }

        let non_drive_rows: Vec<KeyAction> = rows[..first]
            .iter()
            .chain(&rows[last + 1..])
            .map(|(action, _)| *action)
            .collect();
        assert_eq!(non_drive_rows.len(), 2);
        assert!(non_drive_rows.contains(&KeyAction::GridOpenSelectedAsPage));
        assert!(non_drive_rows.contains(&KeyAction::GridOpenSelectedAsList));
    }

    #[test]
    fn modifier_hold_editor_accepts_every_mod_kind_choice() {
        for &kind in ModKind::all() {
            let inputs = [
                kind.settings_name().to_string(),
                String::new(),
                String::new(),
            ];
            assert_eq!(modifier_hold_editor_choice(&inputs), Some(kind));
        }
    }

    #[test]
    fn settings_dialog_key_actions_map_to_grid_ring_actions() {
        assert_eq!(
            ring_bindings_for_key_action(KeyAction::GridPhysicalParentFolder),
            vec![(
                RingShortcutContext::Grid,
                RingActionId::GridPhysicalParentFolder
            )]
        );
        assert!(super::ring_action_has_key_action(
            RingShortcutContext::Grid,
            &RingActionId::GridPhysicalParentFolder
        ));
        for action in [KeyAction::FsZoomIn, KeyAction::FsZoomOut] {
            assert!(ring_bindings_for_key_action(action).is_empty());
        }
        assert_eq!(
            ring_bindings_for_key_action(KeyAction::FsPageOverviewToggle),
            vec![(
                RingShortcutContext::ImageFullscreen,
                RingActionId::ImagePageOverview
            )]
        );
        assert_eq!(
            ring_bindings_for_key_action(KeyAction::GridOrganizeFiles),
            vec![(RingShortcutContext::Grid, RingActionId::GridOrganizeFiles)]
        );
        assert_eq!(
            ring_bindings_for_key_action(KeyAction::FsFitModeCycle),
            vec![(
                RingShortcutContext::ImageFullscreen,
                RingActionId::ImageFitModeCycle
            )]
        );
        assert_eq!(
            ring_bindings_for_key_action(KeyAction::GridOpenPreferences),
            vec![(RingShortcutContext::Grid, RingActionId::OpenPreferences)]
        );
        assert_eq!(
            ring_bindings_for_key_action(KeyAction::GridOpenOperationCustomize),
            vec![(
                RingShortcutContext::Grid,
                RingActionId::OpenOperationCustomize,
            )]
        );
    }

    #[test]
    fn copy_key_actions_map_to_matching_ring_contexts() {
        for (grid, image, ring) in [
            (
                KeyAction::GridCopyFiles,
                KeyAction::FsCopyFiles,
                RingActionId::CopyFiles,
            ),
            (
                KeyAction::GridCopyPath,
                KeyAction::FsCopyPath,
                RingActionId::ImageCopyPath,
            ),
            (
                KeyAction::GridCopyFileName,
                KeyAction::FsCopyFileName,
                RingActionId::ImageCopyFileName,
            ),
            (
                KeyAction::GridCopyImage,
                KeyAction::FsCopyImage,
                RingActionId::ImageCopyToClipboard,
            ),
            (
                KeyAction::GridCopyEditedImage,
                KeyAction::FsCopyEditedImage,
                RingActionId::CopyEditedImage,
            ),
        ] {
            for (action, context) in [
                (grid, RingShortcutContext::Grid),
                (image, RingShortcutContext::ImageFullscreen),
            ] {
                assert_eq!(
                    ring_bindings_for_key_action(action),
                    vec![(context, ring.clone())]
                );
                assert!(operation_assignment_tab_enabled(
                    &OperationAssignmentTarget::Key(action),
                    OperationAssignmentTab::RingPad,
                ));
                assert!(operation_assignment_tab_enabled(
                    &OperationAssignmentTarget::Key(action),
                    OperationAssignmentTab::MouseButtons,
                ));
            }
        }
    }

    fn hover811_contexts() -> Vec<Option<KeyContext>> {
        use KeyContext::*;
        std::iter::once(None)
            .chain(
                [
                    Global,
                    Grid,
                    FsCommon,
                    FsPageOverview,
                    Rating,
                    FsImage,
                    FsVideo,
                    Erase,
                    Conceal,
                    Crop,
                    SnsSplit,
                    Text,
                    LocalAdjust,
                ]
                .into_iter()
                .map(Some),
            )
            .collect()
    }

    fn hover811_state(overrides: bool) -> PreferencesState {
        let mut state = zoom_key_editor_state();
        if overrides {
            for action in KeyAction::all()
                .iter()
                .copied()
                .filter(|a| a.is_user_facing() && a.default_chords().iter().next().is_some())
                .take(20)
            {
                state
                    .settings
                    .keymap
                    .set_override_chords(action, action.default_chords().iter().collect());
            }
        }
        for &context in RingShortcutContext::all() {
            state.settings.ring_shortcuts.profile_mut(context).slots[0] =
                RingActionId::OpenCollection1;
            state.settings.ring_shortcuts.set_right_drag_mode(
                super::right_drag_context_for_ring_context(context),
                RightDragMode::RingShortcut,
            );
        }
        state
    }

    fn command_assignment_filter_state() -> PreferencesState {
        let mut state = hover811_state(false);
        for &context in RingShortcutContext::all() {
            state
                .settings
                .ring_shortcuts
                .profile_mut(context)
                .slots
                .fill(RingActionId::None);
            let buttons = state
                .settings
                .ring_shortcuts
                .mouse_button_profile_mut(context);
            buttons.back = RingActionId::None;
            buttons.forward = RingActionId::None;
            buttons.middle = RingActionId::None;
        }
        for &context in RightDragContext::all() {
            state
                .settings
                .ring_shortcuts
                .mouse_gesture_profile_mut(context)
                .bindings
                .clear();
            state
                .settings
                .ring_shortcuts
                .set_right_drag_mode(context, RightDragMode::Disabled);
        }
        state
    }

    #[test]
    fn command_assignment_filter_keeps_defaults_and_added_keys_but_removes_unassigned() {
        use super::CommandAssignmentFilter;
        for overview in [false, true] {
            let mut state = command_assignment_filter_state();
            assert_eq!(
                CommandAssignmentFilter::default(),
                CommandAssignmentFilter::All
            );
            assert_eq!(
                state.command_assignment_filter,
                CommandAssignmentFilter::All
            );
            assert!(state.settings.keymap.overrides.is_empty());
            let assigned = KeyAction::FsZoomIn;
            let unassigned = KeyAction::GridToggleStackMode;
            let target = |action| super::OperationOverviewTarget::Key(action);
            let snapshot = state.command_keymap();
            let all = super::cached_command_rows(&mut state, &snapshot, overview);
            assert!(all.iter().any(|row| row.target == target(unassigned)));
            state.command_assignment_filter = CommandAssignmentFilter::Assigned;
            let rows = super::cached_command_rows(&mut state, &snapshot, overview);
            assert!(rows.iter().any(|row| row.target == target(assigned)));
            assert!(!rows.iter().any(|row| row.target == target(unassigned)));

            state
                .settings
                .keymap
                .set_override_chords(unassigned, vec![Chord::key(KeyName::F24)]);
            state.settings.keymap.set_override_chords(assigned, vec![]);
            let snapshot = state.command_keymap();
            let rows = super::cached_command_rows(&mut state, &snapshot, overview);
            assert!(rows.iter().any(|row| row.target == target(unassigned)));
            assert!(!rows.iter().any(|row| row.target == target(assigned)));
        }
    }

    #[test]
    fn command_assignment_filter_preserves_row_order_and_combines_context_name_and_key_search() {
        use super::CommandAssignmentFilter;
        for overview in [false, true] {
            let mut state = hover811_state(true);
            let snapshot = state.command_keymap();
            for context in hover811_contexts() {
                state.operation_keyboard_context = context;
                for (filter, key_filter) in
                    [("", ""), ("コピー", ""), ("", "Ctrl+"), ("表示", "F11")]
                {
                    state.command_filter = filter.into();
                    state.command_key_filter = key_filter.into();
                    state.command_assignment_filter = CommandAssignmentFilter::All;
                    let all = super::cached_command_rows(&mut state, &snapshot, overview);
                    // Derive the expected subset from the displayed assignment column,
                    // independently of the production filter helper.
                    let expected: Vec<_> = all
                        .iter()
                        .filter(|row| row.assignments.iter().any(|(_, values)| !values.is_empty()))
                        .cloned()
                        .collect();
                    state.command_assignment_filter = CommandAssignmentFilter::Assigned;
                    let assigned = super::cached_command_rows(&mut state, &snapshot, overview);
                    assert_eq!(
                        &*assigned, &expected,
                        "{overview}/{context:?}/{filter}/{key_filter}"
                    );
                }
            }
            // A nonempty intersection and independent rejection by each search condition.
            let action = KeyAction::GridToggleStackMode;
            state
                .settings
                .keymap
                .set_override_chords(action, vec![Chord::key(KeyName::F24)]);
            state.operation_keyboard_context = Some(KeyContext::Grid);
            state.command_filter = "スタック".into();
            state.command_key_filter = "F24".into();
            let snapshot = state.command_keymap();
            let rows = super::cached_command_rows(&mut state, &snapshot, overview);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].target, super::OperationOverviewTarget::Key(action));
            for (context, filter, key_filter) in [
                (KeyContext::Grid, "動画のミュート", "F24"),
                (KeyContext::Grid, "スタック", "F23"),
                (KeyContext::FsVideo, "スタック", "F24"),
            ] {
                state.operation_keyboard_context = Some(context);
                state.command_filter = filter.into();
                state.command_key_filter = key_filter.into();
                assert!(super::cached_command_rows(&mut state, &snapshot, overview).is_empty());
            }
        }
    }

    #[test]
    fn command_assignment_filter_keeps_each_input_source_and_shared_pad_when_ring_is_disabled() {
        use super::CommandAssignmentFilter;
        let context = RingShortcutContext::Grid;
        // This action has no keyboard counterpart, so it exercises ring-only rows too.
        let action = RingActionId::QuitApplication;
        assert!(!super::ring_action_has_key_action(context, &action));
        let target = super::OperationOverviewTarget::Ring {
            context,
            action: action.clone(),
        };
        for source in [
            "ring",
            "mouse_back",
            "mouse_forward",
            "mouse_middle",
            "gesture",
            "pad",
        ] {
            let mut state = command_assignment_filter_state();
            state.command_assignment_filter = CommandAssignmentFilter::Assigned;
            let snapshot = state.command_keymap();
            assert!(
                !super::cached_command_rows(&mut state, &snapshot, true)
                    .iter()
                    .any(|row| row.target == target)
            );
            match source {
                "ring" | "pad" => {
                    state.settings.ring_shortcuts.profile_mut(context).slots[0] = action.clone();
                    if source == "ring" {
                        state.settings.ring_shortcuts.set_right_drag_mode(
                            RightDragContext::Grid,
                            RightDragMode::RingShortcut,
                        );
                    }
                }
                "mouse_back" => {
                    state
                        .settings
                        .ring_shortcuts
                        .mouse_button_profile_mut(context)
                        .back = action.clone()
                }
                "mouse_forward" => {
                    state
                        .settings
                        .ring_shortcuts
                        .mouse_button_profile_mut(context)
                        .forward = action.clone()
                }
                "mouse_middle" => {
                    state
                        .settings
                        .ring_shortcuts
                        .mouse_button_profile_mut(context)
                        .middle = action.clone()
                }
                "gesture" => {
                    state
                        .settings
                        .ring_shortcuts
                        .set_right_drag_mode(RightDragContext::Grid, RightDragMode::MouseGesture);
                    state
                        .settings
                        .ring_shortcuts
                        .mouse_gesture_profile_mut(RightDragContext::Grid)
                        .bindings
                        .push(MouseGestureBinding::new(
                            vec![MouseGestureDirection::Up],
                            action.clone(),
                        ));
                }
                _ => unreachable!(),
            }
            let rows = super::cached_command_rows(&mut state, &snapshot, true);
            let row = rows.iter().find(|row| row.target == target).unwrap();
            let groups: Vec<_> = row
                .assignments
                .iter()
                .filter(|(_, values)| !values.is_empty())
                .map(|(label, _)| *label)
                .collect();
            assert_eq!(
                groups,
                match source {
                    "ring" => vec!["リング", "パッド"],
                    "pad" => vec!["パッド"],
                    _ => vec!["マウス"],
                }
            );
            if source == "ring" {
                // Ring and X+direction share slots: changing right-drag mode
                // removes the ring label but cannot make the whole row unassigned.
                state
                    .settings
                    .ring_shortcuts
                    .set_right_drag_mode(RightDragContext::Grid, RightDragMode::Disabled);
                let rows = super::cached_command_rows(&mut state, &snapshot, true);
                let row = rows.iter().find(|row| row.target == target).unwrap();
                assert!(row.assignments[0].1.is_empty());
                assert!(!row.assignments[2].1.is_empty());
            }
        }
    }

    fn command_assignment_filter_non_key_targets()
    -> [(RingActionId, super::OperationOverviewTarget); 2] {
        [
            (
                RingActionId::OpenCollection1,
                super::OperationOverviewTarget::Key(KeyAction::GridOpenCollection1),
            ),
            (
                RingActionId::QuitApplication,
                super::OperationOverviewTarget::Ring {
                    context: RingShortcutContext::Grid,
                    action: RingActionId::QuitApplication,
                },
            ),
        ]
    }

    #[test]
    fn command_assignment_filter_gesture_mode_updates_rows_and_cache() {
        for (action, target) in command_assignment_filter_non_key_targets() {
            let mut state = command_assignment_filter_state();
            state
                .settings
                .ring_shortcuts
                .mouse_gesture_profile_mut(RightDragContext::Grid)
                .bindings
                .push(MouseGestureBinding::new(
                    vec![MouseGestureDirection::Up],
                    action,
                ));
            // Enabling another context must not enable this context's gesture.
            state.settings.ring_shortcuts.set_right_drag_mode(
                RightDragContext::ImageFullscreen,
                RightDragMode::MouseGesture,
            );
            let snapshot = state.command_keymap();
            let all = super::cached_command_rows(&mut state, &snapshot, true);
            let row = all.iter().find(|row| row.target == target).unwrap();
            assert!(row.assignments.iter().all(|(_, values)| values.is_empty()));
            state.command_assignment_filter = super::CommandAssignmentFilter::Assigned;
            assert!(
                !super::cached_command_rows(&mut state, &snapshot, true)
                    .iter()
                    .any(|row| row.target == target)
            );
            let builds = super::COMMAND_ROW_BUILDS.with(|n| n.get());

            state
                .settings
                .ring_shortcuts
                .set_right_drag_mode(RightDragContext::Grid, RightDragMode::MouseGesture);
            let enabled = super::cached_command_rows(&mut state, &snapshot, true);
            let row = enabled.iter().find(|row| row.target == target).unwrap();
            assert!(
                row.assignments
                    .iter()
                    .any(|(label, values)| *label == "マウス" && values.len() == 1)
            );
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 1);
            assert!(Arc::ptr_eq(
                &enabled,
                &super::cached_command_rows(&mut state, &snapshot, true)
            ));
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 1);

            state
                .settings
                .ring_shortcuts
                .set_right_drag_mode(RightDragContext::Grid, RightDragMode::Disabled);
            assert!(
                !super::cached_command_rows(&mut state, &snapshot, true)
                    .iter()
                    .any(|row| row.target == target)
            );
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 2);
        }
    }

    #[test]
    fn command_assignment_filter_gamepad_enabled_updates_rows_and_cache() {
        for (action, target) in command_assignment_filter_non_key_targets() {
            for mode in [RightDragMode::Disabled, RightDragMode::MouseGesture] {
                let mut state = command_assignment_filter_state();
                state.settings.gamepad_enabled = false;
                state
                    .settings
                    .ring_shortcuts
                    .profile_mut(RingShortcutContext::Grid)
                    .slots[0] = action.clone();
                state
                    .settings
                    .ring_shortcuts
                    .set_right_drag_mode(RightDragContext::Grid, mode);
                let snapshot = state.command_keymap();
                let all = super::cached_command_rows(&mut state, &snapshot, true);
                let row = all.iter().find(|row| row.target == target).unwrap();
                assert!(row.assignments.iter().all(|(_, values)| values.is_empty()));
                state.command_assignment_filter = super::CommandAssignmentFilter::Assigned;
                assert!(
                    !super::cached_command_rows(&mut state, &snapshot, true)
                        .iter()
                        .any(|row| row.target == target)
                );
                let builds = super::COMMAND_ROW_BUILDS.with(|n| n.get());

                state.settings.gamepad_enabled = true;
                let enabled = super::cached_command_rows(&mut state, &snapshot, true);
                let row = enabled.iter().find(|row| row.target == target).unwrap();
                assert!(
                    row.assignments
                        .iter()
                        .any(|(label, values)| *label == "パッド" && values.len() == 1)
                );
                assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 1);
                assert!(Arc::ptr_eq(
                    &enabled,
                    &super::cached_command_rows(&mut state, &snapshot, true)
                ));
                assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 1);

                state.settings.gamepad_enabled = false;
                assert!(
                    !super::cached_command_rows(&mut state, &snapshot, true)
                        .iter()
                        .any(|row| row.target == target)
                );
                assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 2);
            }
        }
    }

    #[test]
    fn command_assignment_filter_cache_rebuilds_only_after_filter_or_assignments_change() {
        use super::CommandAssignmentFilter;
        for overview in [false, true] {
            let mut state = command_assignment_filter_state();
            let mut snapshot = state.command_keymap();
            let all = super::cached_command_rows(&mut state, &snapshot, overview);
            let builds = super::COMMAND_ROW_BUILDS.with(|n| n.get());
            assert!(Arc::ptr_eq(
                &all,
                &super::cached_command_rows(&mut state, &snapshot, overview)
            ));
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds);
            state.command_assignment_filter = CommandAssignmentFilter::Assigned;
            let assigned = super::cached_command_rows(&mut state, &snapshot, overview);
            assert!(assigned.len() < all.len());
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 1);
            assert!(Arc::ptr_eq(
                &assigned,
                &super::cached_command_rows(&mut state, &snapshot, overview)
            ));
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 1);
            state.settings.keymap.set_override_chords(
                KeyAction::GridToggleStackMode,
                vec![Chord::key(KeyName::F24)],
            );
            snapshot = state.command_keymap();
            let edited = super::cached_command_rows(&mut state, &snapshot, overview);
            assert_eq!(edited.len(), assigned.len() + 1);
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 2);
            assert!(Arc::ptr_eq(
                &edited,
                &super::cached_command_rows(&mut state, &snapshot, overview)
            ));
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 2);
            if overview {
                state
                    .settings
                    .ring_shortcuts
                    .profile_mut(RingShortcutContext::Grid)
                    .slots[0] = RingActionId::QuitApplication;
                let ring = super::cached_command_rows(&mut state, &snapshot, overview);
                assert_eq!(ring.len(), edited.len() + 1);
                assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 3);
                state
                    .settings
                    .ring_shortcuts
                    .profile_mut(RingShortcutContext::Grid)
                    .slots[0] = RingActionId::None;
                assert_eq!(
                    &*super::cached_command_rows(&mut state, &snapshot, overview),
                    &*edited
                );
                assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), builds + 4);
            }
            state.command_assignment_filter = CommandAssignmentFilter::All;
            let restored = super::cached_command_rows(&mut state, &snapshot, overview);
            assert_eq!(restored.len(), all.len());
            let expected_builds = builds + if overview { 5 } else { 3 };
            assert_eq!(super::COMMAND_ROW_BUILDS.with(|n| n.get()), expected_builds);
        }
    }

    #[test]
    fn command_assignment_filter_keyboard_ignores_non_key_assignments() {
        let mut state = command_assignment_filter_state();
        state.command_assignment_filter = super::CommandAssignmentFilter::Assigned;
        state
            .settings
            .ring_shortcuts
            .profile_mut(RingShortcutContext::Grid)
            .slots[0] = RingActionId::OpenCollection1;
        let snapshot = state.command_keymap();
        let target = super::OperationOverviewTarget::Key(KeyAction::GridOpenCollection1);
        let overview = super::cached_command_rows(&mut state, &snapshot, true);
        assert!(overview.iter().any(|row| row.target == target));
        let keyboard = super::cached_command_rows(&mut state, &snapshot, false);
        assert!(!keyboard.iter().any(|row| row.target == target));
    }

    #[test]
    fn command_assignment_filter_checkbox_changes_overview_rows_without_editing_settings() {
        use egui_kittest::kittest::Queryable;
        let state = command_assignment_filter_state();
        let original_settings = serde_json::to_value(&state.settings).unwrap();
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1000.0, 600.0))
            .build_ui_state(
                |ui, (state, fonts_ready)| {
                    if !*fonts_ready {
                        crate::ui_fonts::configure_fonts(ui.ctx());
                        *fonts_ready = true;
                        ui.ctx().request_repaint();
                        return;
                    }
                    super::page_command_overview(ui, state);
                },
                (state, false),
            );
        harness.run();
        let all = harness
            .state()
            .0
            .command_overview_cache
            .as_ref()
            .unwrap()
            .rows
            .len();
        harness.get_by_label("割り当てのある操作だけ").click();
        harness.run();
        let state = &harness.state().0;
        assert_eq!(
            state.command_assignment_filter,
            super::CommandAssignmentFilter::Assigned
        );
        assert!(state.command_overview_cache.as_ref().unwrap().rows.len() < all);
        assert_eq!(
            serde_json::to_value(&state.settings).unwrap(),
            original_settings
        );
        harness.get_by_label("割り当てのある操作だけ").click();
        harness.run();
        assert_eq!(
            harness.state().0.command_assignment_filter,
            super::CommandAssignmentFilter::All
        );
        assert_eq!(
            harness
                .state()
                .0
                .command_overview_cache
                .as_ref()
                .unwrap()
                .rows
                .len(),
            all
        );
    }

    #[test]
    fn command_assignment_filter_clear_preserves_checkbox_and_candidates_ignore_assignment_filter()
    {
        use egui_kittest::kittest::Queryable;
        let action = KeyAction::GridToggleStackMode;
        let mut state = command_assignment_filter_state();
        state.command_assignment_filter = super::CommandAssignmentFilter::Assigned;
        state.operation_assignment_keyboard_context = Some(KeyContext::Grid);
        state.command_filter = "スタック".into();
        state.command_key_filter = "F24".into();
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1000.0, 600.0))
            .build_ui_state(|ui, (state, fonts_ready, candidates)| {
                if !*fonts_ready {
                    crate::ui_fonts::configure_fonts(ui.ctx());
                    *fonts_ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                if *candidates {
                    let snapshot = state.command_keymap();
                    super::command_editor_source_chord_section(ui, state, &snapshot.keymap, Chord::key(KeyName::F24));
                } else {
                    super::command_filter_controls(ui, state, Some("キーの割り当てがある操作だけを表示します。既定の割り当ても含みます。"));
                }
            }, (state, false, false));
        harness.run();
        harness.get_by_label("クリア").click();
        harness.run();
        assert!(harness.state().0.command_filter.is_empty());
        assert!(harness.state().0.command_key_filter.is_empty());
        assert_eq!(
            harness.state().0.command_assignment_filter,
            super::CommandAssignmentFilter::Assigned
        );
        harness.state_mut().0.command_filter = compact_key_action_label(action);
        harness.state_mut().2 = true;
        harness.run();
        assert!(harness.query_by_label("割り当てのある操作だけ").is_none());
        harness.get_by_label(&compact_key_action_label(action));
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "割り当て")
            .click();
        harness.run();
        assert_eq!(harness.state().0.command_edit_loaded_for, Some(action));
        assert!(
            harness
                .state()
                .0
                .command_chord_inputs
                .iter()
                .any(|label| label == "F24")
        );
    }

    #[test]
    fn command_filter_assigned_snapshot_dark() {
        let mut state = command_assignment_filter_state();
        state.command_assignment_filter = super::CommandAssignmentFilter::Assigned;
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(940.0, 80.0))
            .build_ui(move |ui| {
                crate::os_theme::apply_resolved(ui.ctx(), crate::os_theme::ResolvedTheme::Dark);
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ui.ctx());
                    fonts_ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                super::command_filter_controls(ui, &mut state, Some("キー・右ドラッグ・マウス・ゲームパッドのどれかに割り当てがある操作だけを表示します。既定の割り当ても含みます。"));
            });
        harness.run();
        harness.snapshot("command_filter_assigned_dark");
    }

    #[test]
    fn hover811_rows_match_original_overview_and_list_for_all_contexts_and_filters() {
        let ctx = egui::Context::default();
        for overrides in [false, true] {
            let mut state = hover811_state(overrides);
            let keymap = state.command_keymap();
            let conflicted = super::conflicted_actions(&keymap.conflicts);
            for context in hover811_contexts() {
                state.operation_keyboard_context = context;
                for (filter, key_filter) in
                    [("", ""), ("コピー", ""), ("", "Ctrl+"), ("表示", "F11")]
                {
                    state.command_filter = filter.into();
                    state.command_key_filter = key_filter.into();
                    let original =
                        super::command_overview_rows(&state, &keymap.keymap, &conflicted);
                    let cached = super::cached_command_rows(&mut state, &keymap, true);
                    assert_eq!(
                        &*cached, &original,
                        "overview {overrides}/{context:?}/{filter}/{key_filter}"
                    );
                    let cached_list = super::cached_command_rows(&mut state, &keymap, false);
                    // Reconstruct the previous list's filter, labels and status directly.
                    let original_list: Vec<_> = KeyAction::all()
                        .iter()
                        .copied()
                        .filter(|action| {
                            action.is_user_facing()
                                && super::operation_keyboard_context_filter_matches(
                                    context,
                                    action.context(),
                                )
                                && super::command_action_matches_filter(*action, filter)
                        })
                        .map(|action| (action, keymap.keymap.chord_labels(action)))
                        .filter(|(_, labels)| {
                            super::command_key_labels_match_filter(labels, key_filter)
                        })
                        .collect();
                    assert_eq!(cached_list.len(), original_list.len());
                    let output = ctx.run_ui(Default::default(), |ui| {
                        let overview_width = original
                            .iter()
                            .map(|row| super::assignment_summary_width(ui, &row.assignments))
                            .fold(0.0_f32, f32::max);
                        let list_width = original_list
                            .iter()
                            .map(|(_, labels)| super::assignment_values_width(ui, labels))
                            .fold(0.0_f32, f32::max);
                        for (overview, expected) in [(true, overview_width), (false, list_width)] {
                            let builds = super::COMMAND_WIDTH_BUILDS.with(|n| n.get());
                            assert_eq!(
                                super::cached_command_width(ui, &mut state, overview),
                                expected,
                                "width {overview}/{overrides}/{context:?}/{filter}/{key_filter}"
                            );
                            assert_eq!(super::COMMAND_WIDTH_BUILDS.with(|n| n.get()), builds + 1);
                            assert_eq!(
                                super::cached_command_width(ui, &mut state, overview),
                                expected
                            );
                            assert_eq!(super::COMMAND_WIDTH_BUILDS.with(|n| n.get()), builds + 1);
                        }
                    });
                    output.drop_without_applying_deltas();
                    for (row, (action, labels)) in cached_list.iter().zip(original_list) {
                        assert_eq!(row.target, super::OperationOverviewTarget::Key(action));
                        assert_eq!(row.label, super::compact_key_action_label(action));
                        assert_eq!(row.context, super::key_action_context_label(action));
                        assert_eq!(row.assignments, vec![("キー", labels)]);
                        let mut status = Vec::new();
                        if state
                            .settings
                            .keymap
                            .override_chord_labels(action)
                            .is_some()
                        {
                            status.push("上書き");
                        }
                        if conflicted.contains(&action) {
                            status.push("競合");
                        }
                        assert_eq!(row.status, status.join(" / "));
                        assert_eq!(row.hover, action.description());
                    }
                    for overview in [false, true] {
                        let first = super::cached_command_rows(&mut state, &keymap, overview);
                        assert!(Arc::ptr_eq(
                            &first,
                            &super::cached_command_rows(&mut state, &keymap, overview)
                        ));
                    }
                }
            }
        }
    }

    #[test]
    fn hover811_rows_rebuild_for_each_input_and_preserve_mid_frame_snapshot() {
        for overview in [false, true] {
            let mut state = hover811_state(false);
            let mut snapshot = state.command_keymap();
            let mut rows = super::cached_command_rows(&mut state, &snapshot, overview);
            let mut change =
                |state: &mut PreferencesState, snapshot: &Arc<super::super::CommandKeymapCache>| {
                    let next = super::cached_command_rows(state, snapshot, overview);
                    assert!(!Arc::ptr_eq(&rows, &next));
                    assert!(Arc::ptr_eq(
                        &next,
                        &super::cached_command_rows(state, snapshot, overview)
                    ));
                    rows = next;
                };
            state.command_filter = "コピー".into();
            change(&mut state, &snapshot);
            state.command_key_filter = "Ctrl+".into();
            change(&mut state, &snapshot);
            state.operation_keyboard_context = Some(KeyContext::Grid);
            change(&mut state, &snapshot);
            state
                .settings
                .ring_shortcuts
                .profile_mut(RingShortcutContext::Grid)
                .slots[0] = RingActionId::GridSelectAll;
            change(&mut state, &snapshot);
            state.command_chord_inputs = ["F24".into(), "".into(), "".into()];
            apply_command_editor(&mut state, KeyAction::GridCopyFiles);
            snapshot = state.command_keymap();
            change(&mut state, &snapshot);
            // Reset changes the live status, but the already captured frame
            // still displays the old effective chords and conflicts.
            state.command_key_filter.clear();
            change(&mut state, &snapshot);
            state.settings.keymap.overrides.clear();
            change(&mut state, &snapshot);
            drop(change);
            let row = rows
                .iter()
                .find(|r| r.target == super::OperationOverviewTarget::Key(KeyAction::GridCopyFiles))
                .unwrap();
            assert_eq!(row.assignments[0].1, vec!["F24"]);
            assert!(!row.status.contains("上書き"));
            let fresh = state.command_keymap();
            let next = super::cached_command_rows(&mut state, &fresh, overview);
            assert!(!Arc::ptr_eq(&rows, &next));
            let row = next
                .iter()
                .find(|r| r.target == super::OperationOverviewTarget::Key(KeyAction::GridCopyFiles))
                .unwrap();
            assert_eq!(
                row.assignments[0].1,
                fresh.keymap.chord_labels(KeyAction::GridCopyFiles)
            );
            // Selection and keyboard modifiers do not affect either row table.
            state.command_selected = Some(KeyAction::GridCopyFiles);
            state.operation_keyboard_ctrl = true;
            state.operation_keyboard_shift = true;
            state.operation_keyboard_alt = true;
            assert!(Arc::ptr_eq(
                &next,
                &super::cached_command_rows(&mut state, &fresh, overview)
            ));
            state.settings.keymap.legacy_ini_migration_done = true;
            let changed = super::cached_command_rows(&mut state, &fresh, overview);
            assert!(!Arc::ptr_eq(&next, &changed));
        }
    }

    #[test]
    fn hover811_width_reuses_and_tracks_actual_font_selection_spacing_and_alignment() {
        for overview in [false, true] {
            let ctx = egui::Context::default();
            let mut state = hover811_state(true);
            let snapshot = state.command_keymap();
            super::COMMAND_WIDTH_BUILDS.with(|n| n.set(0));
            let output = ctx.run_ui(Default::default(), |ui| {
                super::cached_command_rows(&mut state, &snapshot, overview);
                let mut builds = super::COMMAND_WIDTH_BUILDS.with(|n| n.get());
                fn verify(
                    ui: &egui::Ui,
                    state: &mut PreferencesState,
                    overview: bool,
                    builds: &mut usize,
                ) {
                    let width = super::cached_command_width(ui, state, overview);
                    *builds += 1;
                    assert_eq!(super::COMMAND_WIDTH_BUILDS.with(|n| n.get()), *builds);
                    let rows = if overview {
                        &state.command_overview_cache
                    } else {
                        &state.command_list_cache
                    };
                    let expected = rows
                        .as_ref()
                        .unwrap()
                        .rows
                        .iter()
                        .map(|row| {
                            if overview {
                                super::assignment_summary_width(ui, &row.assignments)
                            } else {
                                super::assignment_values_width(ui, &row.assignments[0].1)
                            }
                        })
                        .fold(0.0_f32, f32::max);
                    assert_eq!(width, expected);
                    assert_eq!(super::cached_command_width(ui, state, overview), width);
                    assert_eq!(super::COMMAND_WIDTH_BUILDS.with(|n| n.get()), *builds);
                }
                verify(ui, &mut state, overview, &mut builds);
                ui.style_mut()
                    .text_styles
                    .insert(egui::TextStyle::Monospace, egui::FontId::monospace(23.0));
                verify(ui, &mut state, overview, &mut builds);
                ui.style_mut().override_text_style = Some(egui::TextStyle::Heading);
                verify(ui, &mut state, overview, &mut builds);
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(27.0));
                verify(ui, &mut state, overview, &mut builds);
                let input = super::CommandWidthInput::new(ui);
                assert_eq!(input.default_font, egui::FontId::proportional(27.0));
                assert_eq!(input.monospace_font, egui::FontId::proportional(27.0));
                ui.spacing_mut().item_spacing.x += 3.0;
                verify(ui, &mut state, overview, &mut builds);
                ui.spacing_mut().extra_text_line_spacing += 2.0;
                verify(ui, &mut state, overview, &mut builds);
                let valign = if ui.text_valign() == egui::Align::TOP {
                    egui::Align::BOTTOM
                } else {
                    egui::Align::TOP
                };
                ui.style_mut().override_text_valign = Some(valign);
                verify(ui, &mut state, overview, &mut builds);
            });
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn hover811_width_tracks_pixels_fonts_definitions_and_text_options_without_rebuilding_rows() {
        fn frame(
            ctx: &egui::Context,
            state: &mut PreferencesState,
            overview: bool,
        ) -> (
            Arc<Vec<super::OperationOverviewRow>>,
            super::CommandWidthInput,
        ) {
            let mut result = None;
            let output = ctx.run_ui(Default::default(), |ui| {
                let snapshot = state.command_keymap();
                let rows = super::cached_command_rows(state, &snapshot, overview);
                super::cached_command_width(ui, state, overview);
                let cache = if overview {
                    &state.command_overview_cache
                } else {
                    &state.command_list_cache
                };
                result = Some((
                    rows,
                    cache
                        .as_ref()
                        .unwrap()
                        .width
                        .as_ref()
                        .unwrap()
                        .input
                        .clone(),
                ));
            });
            output.drop_without_applying_deltas();
            result.unwrap()
        }
        for overview in [false, true] {
            let ctx = egui::Context::default();
            let mut state = hover811_state(false);
            let (rows, initial) = frame(&ctx, &mut state, overview);
            let (_, same) = frame(&ctx, &mut state, overview);
            assert_eq!(initial, same);
            super::COMMAND_WIDTH_BUILDS.with(|n| n.set(0));
            ctx.set_pixels_per_point(1.5);
            let (next_rows, scaled) = frame(&ctx, &mut state, overview);
            assert!(Arc::ptr_eq(&rows, &next_rows));
            assert_ne!(same.pixels_per_point, scaled.pixels_per_point);
            assert_eq!(super::COMMAND_WIDTH_BUILDS.with(|n| n.get()), 1);
            let mut definitions = scaled.definitions.clone();
            definitions
                .families
                .insert(egui::FontFamily::Name("hover811-extra".into()), vec![]);
            ctx.set_fonts(definitions);
            let (next_rows, changed_fonts) = frame(&ctx, &mut state, overview);
            assert!(Arc::ptr_eq(&rows, &next_rows));
            assert_ne!(scaled.definitions, changed_fonts.definitions);
            assert_eq!(super::COMMAND_WIDTH_BUILDS.with(|n| n.get()), 2);
            ctx.global_style_mut(|style| {
                style.visuals.text_options.font_hinting = !style.visuals.text_options.font_hinting
            });
            let (next_rows, changed_options) = frame(&ctx, &mut state, overview);
            assert!(Arc::ptr_eq(&rows, &next_rows));
            assert_ne!(changed_fonts.options, changed_options.options);
            assert_eq!(super::COMMAND_WIDTH_BUILDS.with(|n| n.get()), 3);
            frame(&ctx, &mut state, overview);
            assert_eq!(super::COMMAND_WIDTH_BUILDS.with(|n| n.get()), 3);
        }
    }

    #[test]
    fn hover811_keyboard_tooltip_cache_matches_original_and_invalidates_each_dependency() {
        let mut state = hover811_state(true);
        let snapshot = state.command_keymap();
        let keys: Vec<_> = super::keyboard_picker_main_rows()
            .into_iter()
            .chain(super::keyboard_picker_navigation_rows())
            .chain(super::keyboard_picker_numpad_rows())
            .flat_map(|row| row.iter())
            .filter_map(|cell| match cell {
                super::KeyboardPickerCell::Key(key, _) => Some(*key),
                _ => None,
            })
            .collect();
        for context in hover811_contexts() {
            state.operation_keyboard_context = context;
            for (ctrl, shift, alt) in [
                (false, false, false),
                (true, false, false),
                (true, true, false),
                (true, true, true),
                (false, true, true),
                (false, false, true),
            ] {
                state.operation_keyboard_ctrl = ctrl;
                state.operation_keyboard_shift = shift;
                state.operation_keyboard_alt = alt;
                for &key in &keys {
                    let chord = Chord::new(ctrl, shift, alt, key);
                    let expected = super::keyboard_chord_tooltip(&snapshot.keymap, chord, context);
                    let actual = super::cached_keyboard_chord_tooltip(&mut state, &snapshot, chord);
                    assert_eq!(actual.text(), expected);
                    super::KEYBOARD_TOOLTIP_BUILDS.with(|n| n.set(0));
                    assert_eq!(
                        super::cached_keyboard_chord_tooltip(&mut state, &snapshot, chord).text(),
                        expected
                    );
                    assert_eq!(super::KEYBOARD_TOOLTIP_BUILDS.with(|n| n.get()), 0);
                }
                assert_eq!(
                    state.keyboard_tooltip_cache.as_ref().unwrap().text.len(),
                    102
                );
            }
        }
        state.operation_keyboard_ctrl = false;
        state.operation_keyboard_shift = false;
        state.operation_keyboard_alt = false;
        state.operation_keyboard_context = None;
        let chord = Chord::key(KeyName::F24);
        super::cached_keyboard_chord_tooltip(&mut state, &snapshot, chord);
        state.command_chord_inputs = ["F24".into(), "".into(), "".into()];
        apply_command_editor(&mut state, KeyAction::GridCopyFiles);
        let changed = state.command_keymap();
        super::KEYBOARD_TOOLTIP_BUILDS.with(|n| n.set(0));
        let text = super::cached_keyboard_chord_tooltip(&mut state, &changed, chord);
        assert!(text.text().contains(KeyAction::GridCopyFiles.description()));
        assert_eq!(super::KEYBOARD_TOOLTIP_BUILDS.with(|n| n.get()), 1);
        assert_eq!(state.keyboard_tooltip_cache.as_ref().unwrap().text.len(), 1);
        state.settings.keymap.overrides.clear();
        let reset = state.command_keymap();
        let text = super::cached_keyboard_chord_tooltip(&mut state, &reset, chord);
        assert_eq!(
            text.text(),
            super::keyboard_chord_tooltip(&reset.keymap, chord, None)
        );
    }

    #[test]
    fn hover811_keyboard_tooltip_rebuilds_once_for_each_owner_input_and_keeps_lazy_subset() {
        let mut state = hover811_state(false);
        let snapshot = state.command_keymap();
        let chord = Chord::key(KeyName::F1);
        super::cached_keyboard_chord_tooltip(&mut state, &snapshot, chord);
        for input in 0..4 {
            match input {
                0 => state.operation_keyboard_ctrl = true,
                1 => state.operation_keyboard_shift = true,
                2 => state.operation_keyboard_alt = true,
                3 => state.operation_keyboard_context = Some(KeyContext::Grid),
                _ => unreachable!(),
            }
            let chord = Chord::new(
                state.operation_keyboard_ctrl,
                state.operation_keyboard_shift,
                state.operation_keyboard_alt,
                KeyName::F1,
            );
            super::KEYBOARD_TOOLTIP_BUILDS.with(|n| n.set(0));
            super::cached_keyboard_chord_tooltip(&mut state, &snapshot, chord);
            super::cached_keyboard_chord_tooltip(&mut state, &snapshot, chord);
            assert_eq!(super::KEYBOARD_TOOLTIP_BUILDS.with(|n| n.get()), 1);
            assert_eq!(state.keyboard_tooltip_cache.as_ref().unwrap().text.len(), 1);
        }
    }

    #[test]
    fn hover811_cached_keyboard_tooltip_uses_original_label_layout_format() {
        let mut state = hover811_state(false);
        let snapshot = state.command_keymap();
        let chord = Chord::key(KeyName::F1);
        let expected = super::keyboard_chord_tooltip(&snapshot.keymap, chord, None);
        let cached = super::cached_keyboard_chord_tooltip(&mut state, &snapshot, chord);
        for override_font in [None, Some(egui::FontId::monospace(23.0))] {
            let mut style = egui::Style::default();
            style.override_font_id = override_font;
            style.override_text_style = Some(egui::TextStyle::Heading);
            style.visuals.override_text_color = Some(egui::Color32::RED);
            for valign in [egui::Align::TOP, egui::Align::Center, egui::Align::BOTTOM] {
                let original = egui::WidgetText::from(expected.clone()).into_layout_job(
                    &style,
                    egui::FontSelection::Default,
                    valign,
                );
                let actual =
                    cached
                        .clone()
                        .into_layout_job(&style, egui::FontSelection::Default, valign);
                assert_eq!(actual, original);
            }
        }
    }

    #[test]
    fn hover811_row_tooltips_are_lazy_and_accesskit_preserves_every_description() {
        for overview in [false, true] {
            for accessible in [false, true] {
                let ctx = egui::Context::default();
                if accessible {
                    ctx.enable_accesskit();
                }
                let mut state = hover811_state(true);
                let snapshot = state.command_keymap();
                for frame in 0..2 {
                    super::COMMAND_ROW_TOOLTIP_BUILDS.with(|n| n.set(0));
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1600.0, 1200.0),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            if overview {
                                super::page_command_overview(ui, &mut state);
                            } else {
                                super::command_list(ui, &mut state, &snapshot);
                            }
                        },
                    );
                    let rows = super::cached_command_rows(&mut state, &snapshot, overview);
                    let builds = super::COMMAND_ROW_TOOLTIP_BUILDS.with(|n| n.get());
                    if accessible {
                        // A new Grid first runs an invisible sizing pass, which has
                        // no AccessKit nodes. Check descriptions in both final
                        // outputs, and count registrations in the steady visible pass.
                        if frame == 1 {
                            assert_eq!(output.platform_output.num_completed_passes, 1);
                            assert_eq!(builds, rows.len());
                        }
                        let update = output.platform_output.accesskit_update.as_ref().unwrap();
                        for row in rows.iter() {
                            assert!(
                                update
                                    .nodes
                                    .iter()
                                    .any(|(_, node)| node.value() == Some(row.label.as_str())
                                        && node.description() == Some(row.hover)),
                                "missing description: {} / {}",
                                row.label,
                                row.context
                            );
                        }
                    } else {
                        assert_eq!(builds, 0);
                        assert!(output.platform_output.accesskit_update.is_none());
                    }
                    output.drop_without_applying_deltas();
                }
            }
        }
    }

    #[test]
    fn hover808_raw_override_status_matches_original_helper() {
        use crate::keymap::{KeyBindingOverride, KeymapSettings};
        let settings = KeymapSettings {
            overrides: vec![
                KeyBindingOverride {
                    action: " gridcopyfiles ".into(),
                    chords: vec![],
                },
                KeyBindingOverride {
                    action: "GridCopyPath".into(),
                    chords: vec!["invalid chord".into()],
                },
                KeyBindingOverride {
                    action: "GRIDCOPYFILES".into(),
                    chords: vec!["F24".into()],
                },
                KeyBindingOverride {
                    action: "unknown action".into(),
                    chords: vec!["F23".into()],
                },
            ],
            ..Default::default()
        };
        let actual = super::raw_overridden_actions(&settings);
        assert_eq!(actual.len(), 2);
        for fixture in [
            KeymapSettings::default(),
            KeymapSettings {
                overrides: vec![KeyBindingOverride {
                    action: "GridCopyFiles".into(),
                    chords: vec![],
                }],
                ..Default::default()
            },
            KeymapSettings {
                overrides: vec![KeyBindingOverride {
                    action: "GridCopyPath".into(),
                    chords: vec!["F24".into()],
                }],
                ..Default::default()
            },
        ] {
            let actions = super::raw_overridden_actions(&fixture);
            for &action in KeyAction::all() {
                assert_eq!(
                    actions.contains(&action),
                    fixture.override_chord_labels(action).is_some(),
                    "{action:?}"
                );
            }
        }
        for &action in KeyAction::all() {
            assert_eq!(
                actual.contains(&action),
                settings.override_chord_labels(action).is_some(),
                "{action:?}"
            );
        }
        // Invalid raw bindings still display as overridden, although not effective.
        let keymap = crate::keymap::Keymap::from_settings(&settings);
        assert_eq!(
            keymap.chord_labels(KeyAction::GridCopyPath),
            crate::keymap::Keymap::empty().chord_labels(KeyAction::GridCopyPath)
        );
    }

    #[test]
    fn hover808_cache_reuses_unchanged_and_tracks_assignment_reset_and_direct_edits() {
        use std::sync::Arc;
        let mut state = zoom_key_editor_state();
        let initial = state.command_keymap();
        for _ in 0..5 {
            assert!(Arc::ptr_eq(&initial, &state.command_keymap()));
        }
        state.operation_keyboard_ctrl = true;
        state.command_filter = "different display filter".into();
        assert!(Arc::ptr_eq(&initial, &state.command_keymap()));

        fn assert_fresh_parity(
            state: &mut PreferencesState,
        ) -> Arc<super::super::CommandKeymapCache> {
            let cache = state.command_keymap();
            let fresh = crate::keymap::Keymap::from_settings(&state.settings.keymap);
            for &action in KeyAction::all() {
                assert_eq!(
                    cache.keymap.chord_labels(action),
                    fresh.chord_labels(action)
                );
            }
            assert_eq!(cache.keymap.warnings(), fresh.warnings());
            assert_eq!(cache.conflicts, fresh.binding_conflicts());
            assert!(Arc::ptr_eq(&cache, &state.command_keymap()));
            cache
        }
        let action = KeyAction::GridCopyFiles;
        state.command_chord_inputs = ["F24".into(), "".into(), "".into()];
        apply_command_editor(&mut state, action);
        let assigned = assert_fresh_parity(&mut state);
        assert!(!Arc::ptr_eq(&initial, &assigned));
        assert_eq!(assigned.keymap.chord_labels(action), vec!["F24"]);
        // The page's captured Arc stays valid when an editor changes the source.
        assert_eq!(
            initial.keymap.chord_labels(action),
            crate::keymap::Keymap::empty().chord_labels(action)
        );

        state.settings.keymap.remove_override(action); // Existing per-action reset path.
        let reset = assert_fresh_parity(&mut state);
        assert!(!Arc::ptr_eq(&assigned, &reset));
        state
            .settings
            .keymap
            .overrides
            .push(crate::keymap::KeyBindingOverride {
                action: action.ini_name().into(),
                chords: vec!["Esc".into()],
            });
        let mutated = assert_fresh_parity(&mut state);
        assert!(!Arc::ptr_eq(&reset, &mutated));
        assert!(!mutated.conflicts.is_empty());
        state.settings.keymap.overrides.clear(); // Existing reset-all path.
        let cleared = assert_fresh_parity(&mut state);
        assert!(!Arc::ptr_eq(&mutated, &cleared));
        assert!(cleared.conflicts.is_empty());
        state.settings.keymap.legacy_ini_migration_done = true;
        let metadata = assert_fresh_parity(&mut state);
        assert!(!Arc::ptr_eq(&cleared, &metadata));
        let weak = Arc::downgrade(&metadata);
        drop(metadata);
        drop(state);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn hover808_page_render_refreshes_cache_on_next_frame() {
        use std::sync::Arc;
        let ctx = egui::Context::default();
        let mut state = zoom_key_editor_state();
        state.command_filter = KeyAction::GridCopyFiles.description().into();
        fn frame(ctx: &egui::Context, state: &mut PreferencesState, time: f64) {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600.0, 1200.0),
                    )),
                    time: Some(time),
                    ..Default::default()
                },
                |ui| super::page_command_settings(ui, state, false),
            );
            let cache = state
                .command_keymap_cache
                .as_ref()
                .expect("page must use its state cache");
            assert_eq!(cache.source, state.settings.keymap);
            let fresh = crate::keymap::Keymap::from_settings(&state.settings.keymap);
            assert_eq!(
                cache.keymap.chord_labels(KeyAction::GridCopyFiles),
                fresh.chord_labels(KeyAction::GridCopyFiles)
            );
            assert_eq!(cache.conflicts, fresh.binding_conflicts());
            fn has_monospace_chord(shape: &egui::epaint::Shape, value: &str) -> bool {
                match shape {
                    egui::epaint::Shape::Text(text) => {
                        text.galley.text() == value
                            && text.galley.job.sections.iter().any(|section| {
                                section.format.font_id.family == egui::FontFamily::Monospace
                            })
                    }
                    egui::epaint::Shape::Vec(shapes) => {
                        shapes.iter().any(|shape| has_monospace_chord(shape, value))
                    }
                    _ => false,
                }
            }
            for value in fresh.chord_labels(KeyAction::GridCopyFiles) {
                assert!(
                    output
                        .shapes
                        .iter()
                        .any(|shape| has_monospace_chord(&shape.shape, &value)),
                    "row did not display current chord {value}"
                );
            }
            output.drop_without_applying_deltas();
        }
        frame(&ctx, &mut state, 0.0);
        let initial = Arc::clone(state.command_keymap_cache.as_ref().unwrap());
        frame(&ctx, &mut state, 1.0);
        assert!(Arc::ptr_eq(
            &initial,
            state.command_keymap_cache.as_ref().unwrap()
        ));
        state.command_chord_inputs = ["F24".into(), "".into(), "".into()];
        apply_command_editor(&mut state, KeyAction::GridCopyFiles);
        frame(&ctx, &mut state, 2.0);
        let assigned = Arc::clone(state.command_keymap_cache.as_ref().unwrap());
        assert!(!Arc::ptr_eq(&initial, &assigned));
        state.settings.keymap.overrides.clear();
        frame(&ctx, &mut state, 3.0);
        let reset = Arc::clone(state.command_keymap_cache.as_ref().unwrap());
        assert!(!Arc::ptr_eq(&assigned, &reset));
        state
            .settings
            .keymap
            .overrides
            .push(crate::keymap::KeyBindingOverride {
                action: "GridCopyFiles".into(),
                chords: vec!["Esc".into()],
            });
        frame(&ctx, &mut state, 4.0);
        assert!(!Arc::ptr_eq(
            &reset,
            state.command_keymap_cache.as_ref().unwrap()
        ));
        assert!(
            !state
                .command_keymap_cache
                .as_ref()
                .unwrap()
                .conflicts
                .is_empty()
        );
    }

    #[test]
    fn hover808_keyboard_tooltip_is_lazy_without_hover_and_accesskit_keeps_descriptions() {
        let ctx = egui::Context::default();
        let mut state = zoom_key_editor_state();
        let keymap = state.command_keymap();
        for accessible in [false, true] {
            if accessible {
                ctx.enable_accesskit();
            }
            super::KEYBOARD_TOOLTIP_BUILDS.with(|count| count.set(0));
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600.0, 1200.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    super::keyboard_chord_picker(ui, &mut state, &keymap);
                },
            );
            let builds = super::KEYBOARD_TOOLTIP_BUILDS.with(|count| count.get());
            if accessible {
                assert_eq!(builds, 102);
                let update = output.platform_output.accesskit_update.as_ref().unwrap();
                let mut checked = 0;
                for cell in super::keyboard_picker_main_rows()
                    .into_iter()
                    .chain(super::keyboard_picker_navigation_rows())
                    .chain(super::keyboard_picker_numpad_rows())
                    .flat_map(|row| row.iter())
                {
                    let KeyboardPickerCell::Key(key, label) = *cell else {
                        continue;
                    };
                    let label = label.unwrap_or_else(|| key.display_name());
                    let expected = super::keyboard_chord_tooltip(
                        &keymap.keymap,
                        crate::keymap::Chord::key(key),
                        None,
                    );
                    assert!(
                        update
                            .nodes
                            .iter()
                            .any(|(_, node)| node.label() == Some(label)
                                && node.description() == Some(expected.as_str())),
                        "missing description for {key:?} / {label}"
                    );
                    checked += 1;
                }
                assert_eq!(checked, 102);
            } else {
                assert_eq!(builds, 0);
                assert!(output.platform_output.accesskit_update.is_none());
            }
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn hover808_hovered_lazy_tooltip_matches_eager_text() {
        fn texts(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Text(text) => out.push(text.galley.text().into()),
                egui::epaint::Shape::Vec(shapes) => {
                    for shape in shapes {
                        texts(shape, out);
                    }
                }
                _ => {}
            }
        }
        for accessible in [false, true] {
            let ctx = egui::Context::default();
            if accessible {
                ctx.enable_accesskit();
            }
            ctx.global_style_mut(|style| {
                style.interaction.tooltip_delay = 0.0;
                style.interaction.show_tooltips_only_when_still = false;
            });
            let keymap = crate::keymap::Keymap::empty();
            let expected = super::keyboard_chord_tooltip(
                &keymap,
                crate::keymap::Chord::key(KeyName::F1),
                None,
            );
            let mut pointer = egui::pos2(10.0, 10.0);
            let mut shown = false;
            for frame in 0..5 {
                super::KEYBOARD_TOOLTIP_BUILDS.with(|count| count.set(0));
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(900.0, 640.0),
                        )),
                        time: Some(frame as f64),
                        events: vec![egui::Event::PointerMoved(pointer)],
                        ..Default::default()
                    },
                    |ui| {
                        let response = ui.button("F1");
                        pointer = response.rect.center();
                        super::keyboard_picker_tooltip(response, || {
                            super::keyboard_chord_tooltip(
                                &keymap,
                                crate::keymap::Chord::key(KeyName::F1),
                                None,
                            )
                        });
                    },
                );
                let mut rendered = vec![];
                for clipped in &output.shapes {
                    texts(&clipped.shape, &mut rendered);
                }
                if rendered.contains(&expected) {
                    shown = true;
                    // One hovered key's tooltip per pass, not a scan for every key.
                    let builds = super::KEYBOARD_TOOLTIP_BUILDS.with(|count| count.get());
                    assert!(builds > 0 && builds <= output.platform_output.num_completed_passes);
                }
                output.drop_without_applying_deltas();
            }
            assert!(shown, "tooltip was not displayed (AccessKit {accessible})");
        }
    }

    fn command_chord_layout_state() -> PreferencesState {
        let mut state = zoom_key_editor_state();
        state.command_filter = "コピー".into();
        state.command_key_filter = "Ctrl+".into();
        state.operation_keyboard_context = Some(crate::keymap::KeyContext::Grid);
        for &action in KeyAction::all() {
            state.settings.keymap.set_override_chords(action, vec![]);
        }
        for (action, labels) in command_chord_layout_bindings() {
            let chords = labels
                .iter()
                .map(|label| {
                    crate::keymap::parse_chord_for_action(action, label)
                        .unwrap()
                        .unwrap()
                })
                .collect();
            state.settings.keymap.set_override_chords(action, chords);
        }
        state
    }

    fn command_chord_layout_bindings() -> [(KeyAction, Vec<&'static str>); 2] {
        [
            (
                KeyAction::GridCopyFiles,
                vec!["Ctrl+Alt+NumpadSubtract", "Ctrl+Alt+-"],
            ),
            (
                KeyAction::GridCopyPath,
                vec!["Ctrl+Shift+PageUp", "Alt+Home", "Ctrl+Shift+F24"],
            ),
        ]
    }

    #[test]
    fn command_chords_keep_one_line_and_reserve_measured_column_width() {
        use egui_kittest::kittest::Queryable;

        for (width, scale, font_size) in
            [(760.0, 1.0, 13.0), (300.0, 1.0, 20.0), (760.0, 2.0, 17.0)]
        {
            let state = command_chord_layout_state();
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(width, 720.0) / scale)
                .with_pixels_per_point(scale)
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(
                    move |ui, (state, expected)| {
                        crate::test_ui::assert_logical_viewport(
                            ui.ctx(),
                            egui::vec2(width, 720.0) / scale,
                            scale,
                        );
                        ui.style_mut().text_styles.insert(
                            egui::TextStyle::Monospace,
                            egui::FontId::monospace(font_size),
                        );
                        let keymap = state.command_keymap();
                        expected.clear();
                        for (action, _) in command_chord_layout_bindings() {
                            for value in keymap.keymap.chord_labels(action) {
                                let galley =
                                    egui::WidgetText::from(egui::RichText::new(&value).monospace())
                                        .into_galley(
                                            ui,
                                            Some(egui::TextWrapMode::Extend),
                                            f32::INFINITY,
                                            egui::FontSelection::Default,
                                        );
                                expected.push((value, galley.size()));
                            }
                        }
                        super::command_list(ui, state, &keymap);
                    },
                    (state, Vec::<(String, egui::Vec2)>::new()),
                );
            harness.run();
            let expected = &harness.state().1;
            assert_eq!(expected.len(), 5);
            let key_left = harness.get_by_label(&expected[0].0).rect().left();
            let mut key_right = key_left;
            for (value, size) in expected {
                let rect = harness.get_by_label(value).rect();
                assert!(
                    (rect.width() - size.x).abs() <= 1.0,
                    "{value}: {rect:?} vs {size:?}"
                );
                assert!(
                    (rect.height() - size.y).abs() <= 1.0,
                    "chord wrapped: {value}"
                );
                assert!(
                    (rect.left() - key_left).abs() <= 1.0,
                    "key column must align"
                );
                key_right = key_right.max(rect.right());
            }
            let path_chords: Vec<_> = expected[2..]
                .iter()
                .map(|(label, _)| harness.get_by_label(label).rect())
                .collect();
            assert!(
                path_chords
                    .windows(2)
                    .all(|pair| pair[0].bottom() <= pair[1].top())
            );
            let contexts: Vec<_> = harness
                .get_all_by_label(super::key_action_context_label(KeyAction::GridCopyFiles))
                .collect();
            assert!(!contexts.is_empty());
            for context in contexts {
                assert!(
                    context.rect().left() + 1.0 >= key_right,
                    "next column overlaps chord"
                );
            }
        }
    }

    #[test]
    fn command_chords_catalog_snapshot_dark() {
        let mut state = command_chord_layout_state();
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(900.0, 300.0))
            .build_ui(move |ui| {
                crate::os_theme::apply_resolved(ui.ctx(), crate::os_theme::ResolvedTheme::Dark);
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ui.ctx());
                    fonts_ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                let keymap = state.command_keymap();
                super::command_list(ui, &mut state, &keymap);
            });
        harness.run();
        harness.snapshot("command_chords_catalog_dark");
    }

    #[test]
    fn video_seek_key_actions_map_to_matching_video_ring_actions_only() {
        for (key, ring) in [
            (
                KeyAction::VideoSeekBackSmall,
                RingActionId::VideoSeekBackSmall,
            ),
            (
                KeyAction::VideoSeekForwardSmall,
                RingActionId::VideoSeekForwardSmall,
            ),
            (
                KeyAction::VideoSeekBackMedium,
                RingActionId::VideoSeekBackMedium,
            ),
            (
                KeyAction::VideoSeekForwardMedium,
                RingActionId::VideoSeekForwardMedium,
            ),
            (
                KeyAction::VideoSeekBackLarge,
                RingActionId::VideoSeekBackLarge,
            ),
            (
                KeyAction::VideoSeekForwardLarge,
                RingActionId::VideoSeekForwardLarge,
            ),
        ] {
            assert_eq!(
                ring_bindings_for_key_action(key),
                vec![(RingShortcutContext::VideoFullscreen, ring.clone())]
            );
            assert!(ring.is_valid_for_mouse_button_context(RingShortcutContext::VideoFullscreen));
            assert!(
                ring.is_available_for_mouse_button_assignment(RingShortcutContext::VideoFullscreen),
                "the next-version build must offer video seek as a mouse-button candidate"
            );
            assert!(operation_assignment_tab_enabled(
                &OperationAssignmentTarget::Key(key),
                OperationAssignmentTab::MouseButtons,
            ));
            assert!(operation_assignment_tab_enabled(
                &OperationAssignmentTarget::Key(key),
                OperationAssignmentTab::RingPad,
            ));
            assert!(operation_assignment_tab_enabled(
                &OperationAssignmentTarget::Key(key),
                OperationAssignmentTab::MouseGesture,
            ));
            assert!(operation_assignment_tab_enabled(
                &OperationAssignmentTarget::Ring {
                    context: RingShortcutContext::VideoFullscreen,
                    action: ring.clone(),
                },
                OperationAssignmentTab::MouseButtons,
            ));
        }
    }

    #[test]
    fn video_seek_assignment_is_visible_in_physical_mouse_ui() {
        let action = RingActionId::VideoSeekBackSmall;
        let context = RingShortcutContext::VideoFullscreen;
        let mut settings = RingShortcutSettings::default();
        settings.mouse_button_profile_mut(context).back = action.clone();

        assert_eq!(
            effective_mouse_button_action(&action, context),
            action,
            "the saved value is shown as the active physical assignment"
        );
        assert_eq!(
            mouse_assignment_labels(&settings, context, &action),
            vec!["戻るボタン".to_string()],
            "the active physical assignment must be visible in the overview"
        );
        assert_eq!(
            settings.mouse_button_profile(context).back,
            action,
            "effective UI projection must not mutate the stored value"
        );

        settings
            .mouse_gesture_profile_mut(RightDragContext::VideoFullscreen)
            .bindings
            .push(MouseGestureBinding::new(
                vec![MouseGestureDirection::Up],
                action.clone(),
            ));
        assert_eq!(
            mouse_assignment_labels(&settings, context, &action),
            vec!["戻るボタン".to_string()],
            "an inactive gesture must not hide the independent mouse button assignment"
        );
        settings.set_right_drag_mode(
            RightDragContext::VideoFullscreen,
            RightDragMode::MouseGesture,
        );
        let labels = mouse_assignment_labels(&settings, context, &action);
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0], "戻るボタン");
        assert!(labels[1].contains('↑'));
    }

    #[test]
    fn history_clear_key_actions_map_to_grid_ring_actions() {
        for (key, ring) in [
            (
                KeyAction::GridClearSearchInputHistory,
                RingActionId::ClearSearchInputHistory,
            ),
            (
                KeyAction::GridClearReadingHistory,
                RingActionId::ClearReadingHistory,
            ),
        ] {
            assert_eq!(
                ring_bindings_for_key_action(key),
                vec![(RingShortcutContext::Grid, ring)]
            );
        }
        assert_eq!(
            ring_bindings_for_key_action(KeyAction::GridClearRecentFolders),
            vec![(RingShortcutContext::Grid, RingActionId::ClearRecentFolders,)]
        );
        assert_eq!(
            ring_bindings_for_key_action(KeyAction::GridClearQuickFolderSlots),
            vec![(
                RingShortcutContext::Grid,
                RingActionId::ClearQuickFolderSlots,
            )]
        );
    }

    #[test]
    fn zoom_key_editor_keeps_plus_when_only_another_row_changes() {
        let mut state = zoom_key_editor_state();
        let keymap = crate::keymap::Keymap::from_ini_str(
            "[FsImage]\nFsZoomIn.1 = +\nFsZoomIn.2 = Semicolon\nFsZoomIn.3 = NumpadAdd\n",
        );
        let action = KeyAction::FsZoomIn;
        open_operation_assignment_editor(
            &mut state,
            OperationAssignmentTarget::Key(action),
            OperationAssignmentTab::Keyboard,
        );
        super::ensure_command_editor_loaded(&mut state, &keymap, action);
        assert_eq!(state.command_chord_inputs[0], "+");
        state.command_chord_inputs[2] = "F24".into();
        apply_command_editor(&mut state, action);
        assert_eq!(state.command_edit_error, None);
        let restored = crate::keymap::Keymap::from_settings(&state.settings.keymap);
        assert_eq!(
            restored.effective_chords(action),
            vec![
                crate::keymap::Chord::shift(KeyName::Semicolon),
                crate::keymap::Chord::key(KeyName::Semicolon),
                crate::keymap::Chord::key(KeyName::F24)
            ]
        );
    }

    fn zoom_key_editor_state() -> PreferencesState {
        PreferencesState::from_settings(
            &crate::settings::Settings::default(),
            crate::external_tool::LaunchTarget::None,
            None,
            crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
            false,
            0,
            0,
            0,
        )
    }

    #[cfg(windows)]
    #[test]
    fn zoom_key_capture_display_can_be_saved() {
        let _guard = crate::key_input::lock_test_input();
        for (ctrl, alt) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut state = zoom_key_editor_state();
            let keymap = crate::keymap::Keymap::empty();
            let action = KeyAction::FsZoomIn;
            super::ensure_command_editor_loaded(&mut state, &keymap, action);
            let ctx = eframe::egui::Context::default();
            let _ = ctx
                .run_pass(Default::default(), |ctx| {
                    crate::key_input::set_test_frame(vec![crate::key_input::KeyEdge {
                        operation_id: crate::key_input::KeyOperationId::unassigned(),
                        source_hwnd: 1,
                        source_viewport: ctx.viewport_id(),
                        virtual_key: 0xBB,
                        scan_code: 0,
                        extended: false,
                        pressed: true,
                        repeat: false,
                        ctrl,
                        shift: true,
                        alt,
                    }]);
                    let expected = crate::keymap::Chord::new(ctrl, true, alt, KeyName::Semicolon);
                    let captured = super::poll_command_chord_capture(ctx, action, false)
                        .unwrap()
                        .unwrap();
                    assert_eq!(captured, expected.display_name());
                    state.command_chord_inputs[0] = captured;
                    apply_command_editor(&mut state, action);
                    assert_eq!(state.command_edit_error, None);
                    let restored = crate::keymap::Keymap::from_settings(&state.settings.keymap);
                    assert_eq!(restored.effective_chords(action)[0], expected);
                    crate::key_input::clear_test_frame();
                })
                .drop_without_applying_deltas();
        }
    }

    #[test]
    fn opening_key_assignment_editor_preserves_overview_context_filter() {
        let mut state = PreferencesState::from_settings(
            &crate::settings::Settings::default(),
            crate::external_tool::LaunchTarget::None,
            None,
            crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
            false,
            0,
            0,
            0,
        );
        state.operation_keyboard_context = None;

        let action = KeyAction::GridOpenPreferences;
        open_operation_assignment_editor(
            &mut state,
            OperationAssignmentTarget::Key(action),
            OperationAssignmentTab::Keyboard,
        );

        assert_eq!(state.operation_keyboard_context, None);
        assert_eq!(
            state.operation_assignment_keyboard_context,
            Some(action.context())
        );

        state.command_chord_inputs[0] = "F24".to_string();
        apply_command_editor(&mut state, action);
        assert_eq!(state.command_edit_error, None);
        close_assignment_editors(&mut state);
        assert_eq!(state.operation_keyboard_context, None);
        assert_eq!(state.operation_assignment_keyboard_context, None);
    }

    /// The home and bottom rows have to be indented, because the keys that indent them on a real
    /// keyboard - CapsLock and Shift - are not assignable and so are not drawn. Without this the
    /// rows sit flush left while QWERTY starts one Tab in, which reads as the row being shifted a
    /// key to the left (reported 2026-08-17). Asserted on the row data rather than a snapshot
    /// because this page has no snapshot coverage.
    #[test]
    fn letter_rows_are_indented_where_capslock_and_shift_would_sit() {
        let rows = keyboard_picker_main_rows();
        let leading_indent = |row: &[KeyboardPickerCell]| match row.first() {
            Some(KeyboardPickerCell::KeyIndent(label)) => {
                Some((*label, keyboard_picker_label_width(label)))
            }
            _ => None,
        };

        // QWERTY is indented by a real key (Tab), so it needs no spacer.
        let qwerty = rows[3];
        assert!(
            matches!(
                qwerty.first(),
                Some(KeyboardPickerCell::Key(KeyName::Tab, _))
            ),
            "QWERTY row should still start at Tab"
        );
        assert_eq!(leading_indent(qwerty), None);

        for (label, row, first_key) in [
            ("home", rows[4], KeyName::A),
            ("bottom", rows[5], KeyName::Z),
        ] {
            let (indent_key, indent) = leading_indent(row)
                .unwrap_or_else(|| panic!("{label} row must start with a key indent"));
            assert_eq!(indent_key, "Tab", "{label} row must substitute Tab");
            assert_eq!(
                indent,
                keyboard_picker_cell_width(KeyName::Tab.display_name(), KeyName::Tab),
                "{label} row indent must exactly match the standard Tab key width"
            );
            assert!(
                matches!(row.get(1), Some(KeyboardPickerCell::Key(key, _)) if *key == first_key),
                "{label} row should place {first_key:?} directly after the indent"
            );
        }
    }
}
#[cfg(test)]
mod spread_step_assignment_tests {
    use super::*;

    #[test]
    fn spread_step_key_rows_map_both_directions_to_image_assignments() {
        for (key, ring) in [
            (
                KeyAction::FsSpreadStepPrev,
                RingActionId::ImageSpreadStepPrev,
            ),
            (
                KeyAction::FsSpreadStepNext,
                RingActionId::ImageSpreadStepNext,
            ),
        ] {
            assert_eq!(
                ring_bindings_for_key_action(key),
                vec![(RingShortcutContext::ImageFullscreen, ring.clone())]
            );
            assert!(ring_action_has_key_action(
                RingShortcutContext::ImageFullscreen,
                &ring
            ));
            assert!(!ring_action_has_key_action(
                RingShortcutContext::Grid,
                &ring
            ));
            assert!(!ring_action_has_key_action(
                RingShortcutContext::VideoFullscreen,
                &ring
            ));
        }
    }
}

fn draw_plane_view_lens_setting(ui: &mut egui::Ui, value: &mut crate::plane_view::PlaneLensKind) {
    ui.horizontal(|ui| {
        let label = ui.label("魚眼のレンズ");
        let combo = egui::ComboBox::from_id_salt("plane_view_lens")
            .selected_text(value.label())
            .show_ui(ui, |ui| {
                for lens in crate::plane_view::PlaneLensKind::ALL {
                    ui.selectable_value(value, lens, lens.label());
                }
            });
        combo.response.labelled_by(label.id);
    });
}

#[cfg(test)]
mod plane_view_lens_tests {
    mod gpu_tests {
        fn snapshot(name: &str, theme: crate::os_theme::ResolvedTheme) {
            let mut ready = false;
            let mut value = crate::plane_view::PlaneLensKind::default();
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(420., 100.))
                .build_ui(move |root| {
                    crate::test_ui::full_viewport_ui(root, |root| {
                        crate::os_theme::apply_resolved(root.ctx(), theme);
                        if !ready {
                            crate::ui_fonts::configure_fonts(root.ctx());
                            ready = true;
                            root.ctx().request_repaint();
                            return;
                        }
                        egui::CentralPanel::default().show(root, |ui| {
                            super::super::draw_plane_view_lens_setting(ui, &mut value)
                        });
                    });
                });
            harness.run();
            harness.snapshot(name);
        }
        #[test]
        fn plane_view_lens_settings_light() {
            snapshot(
                "plane_view_lens_settings_light",
                crate::os_theme::ResolvedTheme::Light,
            );
        }
        #[test]
        fn plane_view_lens_settings_dark() {
            snapshot(
                "plane_view_lens_settings_dark",
                crate::os_theme::ResolvedTheme::Dark,
            );
        }
    }
}

/// Draw outside the parent contents: children keep their own enabled UI and lifetime.
pub(super) fn draw_confirmations(ctx: &egui::Context, state: &mut PreferencesState, escape: bool) {
    use crate::editing_addon::AddonStatus;

    if state.favorite_view_state_clear_confirm_open {
        let id = egui::Id::unique("favorite_view_state_clear_confirm");
        let was_open = super::super::modal_backdrop::confirmation_was_open(ctx, id, true);
        let escape = super::super::modal_backdrop::confirmation_escape(
            ctx,
            egui::LayerId::new(egui::Order::Foreground, id),
            was_open,
            escape,
        );

        let mut clear = false;
        let mut cancel = false;
        let response = egui::Modal::new(id).show(ctx, |ui| {
            ui.set_min_width(420.0);
            ui.heading("お気に入りの表示状態をすべてクリアしますか？");
            ui.label("お気に入り本体は削除されません。次回入ったときに改めて記憶します。");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("すべてクリア").clicked() {
                    clear = true;
                }
                if ui.button("キャンセル").clicked() {
                    cancel = true;
                }
            });
        });
        if clear {
            state.favorite_view_state_clear_requested = true;
            state.favorite_view_state_clear_confirm_open = false;
        } else if cancel || response.backdrop_response.clicked() || escape {
            state.favorite_view_state_clear_confirm_open = false;
        }
    }
    if !state.favorite_view_state_clear_confirm_open {
        super::super::modal_backdrop::confirmation_was_open(
            ctx,
            egui::Id::unique("favorite_view_state_clear_confirm"),
            false,
        );
    }

    if state.trt_cache_delete_confirm_open {
        let id = egui::Id::unique("preferences_trt_cache_delete_confirm_open");
        let was_open = super::super::modal_backdrop::confirmation_was_open(ctx, id, true);
        let modal = super::super::modal_backdrop::ModalWindow::new(id);
        let backdrop_id = id.with("backdrop");
        let escape = super::super::modal_backdrop::confirmation_escape(
            ctx,
            egui::LayerId::new(egui::Order::Foreground, backdrop_id),
            was_open,
            escape,
        );
        modal.show_backdrop(ctx, backdrop_id);

        let mut do_delete = false;
        let mut do_cancel = false;
        let mut window_open = state.trt_cache_delete_confirm_open;
        let pack_total_mib = state.trt_pack_size_mib + state.trt_engine_cache_size_mib;
        modal
            .window("TensorRT パック削除の確認")
            .drag_area(egui::WindowDrag::Anywhere)
            .collapsible(false)
            .resizable(false)
            .open(&mut window_open)
            .show(ctx, |ui| {
                ui.label(format!(
                    "TensorRT パック ({} MiB) を削除します。",
                    pack_total_mib
                ));
                ui.label(
                    "削除後は同じダイアログで「TensorRT パックをダウンロード」\n\
                     ボタンが表示されます。再 DL に 5〜15 分かかります。",
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("削除する").clicked() {
                        do_delete = true;
                    }
                    if ui.button("キャンセル").clicked() {
                        do_cancel = true;
                    }
                });
            });
        if escape {
            window_open = false;
        }
        // 確認ダイアログの × でも閉じれるよう、open フラグを反映する。
        // (`.open(&mut state.x.clone())` は clone 経由で書き戻しが届かないバグ)
        state.trt_cache_delete_confirm_open = window_open;
        if do_delete {
            // 実際の削除は App 側に委譲。理由:
            // - TRT worker pool が DLL を握ったままだと remove_dir_all が失敗する
            //   ため、lifecycle owner が全 request lease と background reaper の
            //   child shutdown 完了を待ってから削除する必要がある
            // - ai_backend = TensorRT のままだと削除完了後の AI 機能呼び出しで再 start して
            //   失敗 (= 削除直後の DLL 不在) → エラーダイアログが出る
            // → App 側で「disable → retire barrier → 背景削除 → DirectML 保存」を
            //   一括処理する
            state.uninstall_trt_pack_requested = true;
            // 実行を App/lifecycle owner が受理した後だけ projection を削除済みに
            // 更新する。modeless install と競合して拒否された場合は現在値を保つ。
            state.trt_cache_delete_confirm_open = false;
        } else if do_cancel {
            state.trt_cache_delete_confirm_open = false;
        }
    }
    if !state.trt_cache_delete_confirm_open {
        super::super::modal_backdrop::confirmation_was_open(
            ctx,
            egui::Id::unique("preferences_trt_cache_delete_confirm_open"),
            false,
        );
    }

    if state.editing_addon_delete_confirm_open {
        let id = egui::Id::unique("preferences_editing_addon_delete_confirm_open");
        let was_open = super::super::modal_backdrop::confirmation_was_open(ctx, id, true);
        let modal = super::super::modal_backdrop::ModalWindow::new(id);
        let backdrop_id = id.with("backdrop");
        let escape = super::super::modal_backdrop::confirmation_escape(
            ctx,
            egui::LayerId::new(egui::Order::Foreground, backdrop_id),
            was_open,
            escape,
        );
        modal.show_backdrop(ctx, backdrop_id);

        let mut do_delete = false;
        let mut do_cancel = false;
        let mut window_open = state.editing_addon_delete_confirm_open;
        modal
            .window("編集用追加ファイル削除の確認")
            .drag_area(egui::WindowDrag::Anywhere)
            .collapsible(false)
            .resizable(false)
            .open(&mut window_open)
            .show(ctx, |ui| {
                ui.label(format!(
                    "編集用追加ファイル (約 {} MiB) を削除します。",
                    state.editing_addon_size_mib
                ));
                ui.label(
                    "削除してもユーザー追加フォントや保存済みの編集データは\n\
                 消えません。再び必要になったらこのページから\n\
                 再ダウンロードできます。",
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("削除する").clicked() {
                        do_delete = true;
                    }
                    if ui.button("キャンセル").clicked() {
                        do_cancel = true;
                    }
                });
            });
        if escape {
            window_open = false;
        }
        // × ボタンでも閉じれるよう open フラグを書き戻す。
        state.editing_addon_delete_confirm_open = window_open;
        if do_delete {
            state.uninstall_editing_addon_requested = true;
            // 表示も即「未導入」へ同期 (= App 側で実際に削除される)。
            state.editing_addon_status = AddonStatus::Missing;
            state.editing_addon_size_mib = 0;
            state.editing_addon_font_count = 0;
            state.editing_addon_subject_model.clear();
            state.editing_addon_delete_confirm_open = false;
        } else if do_cancel {
            state.editing_addon_delete_confirm_open = false;
        }
    }
    if !state.editing_addon_delete_confirm_open {
        super::super::modal_backdrop::confirmation_was_open(
            ctx,
            egui::Id::unique("preferences_editing_addon_delete_confirm_open"),
            false,
        );
    }

    if state.audio_normalize_clear_confirm_open {
        let id = egui::Id::unique("preferences_audio_normalize_clear_confirm_open");
        let was_open = super::super::modal_backdrop::confirmation_was_open(ctx, id, true);
        let modal = super::super::modal_backdrop::ModalWindow::new(id);
        let backdrop_id = id.with("backdrop");
        let escape = super::super::modal_backdrop::confirmation_escape(
            ctx,
            egui::LayerId::new(egui::Order::Foreground, backdrop_id),
            was_open,
            escape,
        );
        modal.show_backdrop(ctx, backdrop_id);

        let mut open = true;
        let entry_count = state.audio_normalize_entry_count;
        modal
            .window("音量ノーマライズ測定値のクリア")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(format!(
                    "保存済みの音量ノーマライズ測定値 ({entry_count} 件) をすべて削除しますか？"
                ));
                ui.label("次回以降、必要な動画は再スキャンされます。");
                ui.label("この操作は元に戻せません。");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("クリア").clicked() {
                        state.audio_normalize_clear_requested = true;
                        state.audio_normalize_clear_confirm_open = false;
                    }
                    if ui.button("キャンセル").clicked() {
                        state.audio_normalize_clear_confirm_open = false;
                    }
                });
            });
        if escape {
            open = false;
        }
        if !open {
            state.audio_normalize_clear_confirm_open = false;
        }
    }
    if !state.audio_normalize_clear_confirm_open {
        super::super::modal_backdrop::confirmation_was_open(
            ctx,
            egui::Id::unique("preferences_audio_normalize_clear_confirm_open"),
            false,
        );
    }
}

// The dialog's exact row builder, with no drawing or draft changes.
#[cfg(test)]
pub(super) fn dialog_stability_command_inventory(
    state: &mut PreferencesState,
    overview: bool,
) -> (Vec<String>, Vec<String>) {
    let keymap = state.command_keymap();
    let rows = cached_command_rows(state, &keymap, overview);
    let mut counts = std::collections::HashMap::new();
    let all: Vec<String> = rows
        .iter()
        .map(|row| {
            let occurrence = counts.entry(row.label.clone()).or_insert(0_usize);
            let name = format!("{}#{}", row.label, occurrence);
            *occurrence += 1;
            name
        })
        .collect();
    let mut indices = vec![0];
    if !rows.is_empty() {
        indices.push(rows.len() - 1);
    }
    if let Some((i, _)) = rows
        .iter()
        .enumerate()
        .max_by_key(|(_, r)| r.label.chars().count())
    {
        indices.push(i);
    }
    if let Some((i, _)) = rows.iter().enumerate().max_by_key(|(_, r)| {
        r.assignments
            .iter()
            .flat_map(|(_, v)| v)
            .map(|s| s.chars().count())
            .sum::<usize>()
    }) {
        indices.push(i);
    }
    // Actual branches in page_command_overview / command_list: target, context,
    // empty/single/multiple assignments, and default/custom/conflict status.
    let mut shapes = std::collections::HashSet::new();
    for (i, row) in rows.iter().enumerate() {
        let shape = (
            matches!(&row.target, OperationOverviewTarget::Ring { .. }),
            row.context.clone(),
            row.assignments
                .iter()
                .map(|(_, v)| v.len().min(2))
                .collect::<Vec<_>>(),
            row.status.clone(),
            row.conflicted,
        );
        if shapes.insert(shape) {
            indices.push(i);
        }
    }
    indices.sort_unstable();
    indices.dedup();
    let selected = indices
        .into_iter()
        .filter_map(|i| all.get(i).cloned())
        .collect();
    (all, selected)
}
