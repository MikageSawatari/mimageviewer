//! Source-derived declarations for shared page helpers; no discovered-widget inference.
use super::*;
fn combo(name: &'static str, values: impl IntoIterator<Item = String>) -> Choice {
    let values: Vec<_> = values.into_iter().map(leak).collect();
    Choice::combo(name, Box::leak(values.into_boxed_slice()))
}
pub(super) fn for_page(page: PreferencesPage) -> Vec<Choice> {
    let mut result = Vec::new();
    match page {
        PreferencesPage::General => {
            // pages.rs:54/74/125: duration, AI mode and next-start icon only edit draft.
            let mut standard = Choice::click(Role::RadioButton, "標準");
            standard.occurrence = 1;
            result.push(standard);
            for mode in crate::settings::AiFeatureMode::all() {
                result.push(Choice::click(
                    Role::RadioButton,
                    leak(crate::hq_model_addon::mode_choice_label(
                        *mode,
                        crate::hq_model_addon::Admission::Missing,
                    )),
                ));
            }
            for color in crate::app_icon::AppIconColor::ALL {
                result.push(Choice::click(Role::Button, color.display_name()));
            }
            let mut second = Choice::click(
                Role::CheckBox,
                "画像のみのフォルダは、PDF/ZIP のように本として扱う",
            );
            second.occurrence = 1;
            result.push(second);
        }
        PreferencesPage::ExternalTools => {
            // pages.rs:906: extension selection alone doesn't enumerate handlers (Add does).
            result.push(Choice::combo("拡張子", &[".png", ".jpg"]));
            // pages.rs:1063-1312: these five enum_combo controls edit the selected draft tool.
            result.extend([
                Choice::combo("渡すもの", &["一時ファイル (編集前)", "一時ファイル (編集を反映)"]),
                Choice::combo("動画", &["表示中のフレーム", "動画ファイル"]),
                Choice::combo("見開き", &["両ページ", "主ページのみ"]),
                Choice::combo("複数選択", &["1 件", "1 件ずつ起動", "まとめて渡す"]),
                Choice::combo("PDF レンダリング長辺", &["4096", "2048", "8192"]),
                Choice::skip(Role::Button, "検査用ツール", "pages.rs:891 selected synthetic row; changing target schedules a path-check worker"),
            ]);
        }
        PreferencesPage::Thumbnail => {
            // folder_background.rs:8 / name_colors.rs:12: settings draft only.
            result.extend([
                Choice::click(Role::CheckBox, "フォルダのセルの背景に色を付ける"),
                Choice::click(Role::CheckBox, "名前の色分け"),
                Choice::combo("名前の文字サイズ:", &["125%", "100%", "200%"]),
                Choice::combo("名前の最大行数:", &["2 行", "1 行", "4 行"]),
            ]);
            // name_colors.rs:60-83: each category's Default/Custom changes the draft RGB only.
            for category in crate::details_name_colors::DetailsNameCategory::ALL {
                result.push(Choice::combo(category.label(), &["カスタム", "既定"]));
            }
            // pages.rs:1844-1852: category/row matrix only assigns draft display order.
            for row in 1..=4 {
                for kind in crate::settings::GridItemDisplayKind::ALL {
                    result.push(Choice::click(
                        Role::RadioButton,
                        leak(format!("{} / {row}", kind.label())),
                    ));
                }
            }
        }
        PreferencesPage::GpuMemory => {
            // pages.rs:8368: resident count is not applied before OK.
            result.push(Choice::combo(
                "AI の拡大モデルを読み込んだままにする数:",
                &["1", "3", "5 (上限)"],
            ));
        }
        PreferencesPage::BakeStage => {
            // pages.rs:2348/2420: five output policies, cumulative stage selectors, draft only.
            for name in [
                "製本",
                "エクスポート (1 枚)",
                "エクスポート (まとめて)",
                "外部ツール",
                "クリップボードへコピー",
            ] {
                for stage in crate::bake_stage::BakeStage::ALL {
                    let label = leak(format!("{name} / {}", stage.label()));
                    result.push(if stage == crate::bake_stage::BakeStage::Edits {
                        // pages.rs:2418: Edits remains included. Ai changes from true
                        // to false when clicking Edits from the fixture's deepest stage.
                        Choice::click_witness(
                            Role::CheckBox,
                            label,
                            leak(format!("{name} / AI 処理")),
                        )
                    } else {
                        Choice::click_witness(Role::CheckBox, label, label)
                    });
                }
            }
        }
        PreferencesPage::ExifDisplay => result.extend(structured::exif_choices(
            crate::exif_reader::TagGroup::Camera,
        )),
        PreferencesPage::MenuLayout => {
            result.extend(structured::menu_choices(crate::keymap::TopMenuId::File))
        }
        PreferencesPage::ContextMenuLayout => result.extend(structured::context_choices(
            crate::context_menu_model::ContextMenuParentId::Root,
        )),
        PreferencesPage::Parallelism => {
            // pages.rs:7966: constructor fixes auto_thread_count=1; no runtime pool resize.
            result.push(Choice::click(
                Role::RadioButton,
                "自動（CPUコア数の半分: 1 スレッド）",
            ));
        }
        PreferencesPage::FileTypeVisibility => {
            // pages.rs:11285: only draft exclusion set changes, no file or settings write.
            for category in crate::file_type_visibility::FileTypeCategory::ALL {
                result.push(Choice::click(Role::CheckBox, category.label()));
            }
        }
        PreferencesPage::Cache => {
            // pages.rs:9578: archive handling radios edit only the pending settings.
            for handling in crate::settings::ArchiveFileHandling::all_user_visible() {
                result.push(Choice::click(Role::RadioButton, handling.label()));
            }
            // pages.rs:9597: EPUB has a separate Ignore radio after archive Ignore.
            let mut ignore = Choice::click(Role::RadioButton, "無視する");
            ignore.occurrence = 1;
            result.push(ignore);
            // pages.rs:9394: passed as a function pointer to anchored(), draft only.
            result.push(Choice::click(
                Role::CheckBox,
                "本 (ZIP・PDF など) は表紙のサムネイルだけ保存する",
            ));
        }
        PreferencesPage::Folder => {
            // pages.rs:11030: representative selection policy, draft only.
            result.push(combo(
                "代表画像の選択基準",
                crate::settings::SortOrder::folder_thumb_options()
                    .iter()
                    .take(8)
                    .map(|v| v.label().to_owned()),
            ));
        }
        PreferencesPage::SpreadMode => {
            // ui_helpers.rs:382: four independent draft suppression flags.
            for label in [
                "上部バー",
                "下部バーとストリップ",
                "左右のパネル",
                "ナビゲータ",
            ] {
                result.push(Choice::click(Role::CheckBox, label));
            }
            // pages.rs:12437/12457: independent image/video RGB draft presets.
            for occurrence in 0..2 {
                for label in ["黒", "灰", "白"] {
                    let mut choice = Choice::click(Role::Button, label);
                    choice.occurrence = occurrence;
                    result.push(choice);
                }
            }
            // pages.rs:12507/18319: pure enum controls.
            result.push(combo(
                "進み具合の表示:",
                crate::settings::FullscreenProgressStyle::all()
                    .iter()
                    .map(|v| v.label().to_owned()),
            ));
            result.push(combo(
                "魚眼のレンズ",
                crate::plane_view::PlaneLensKind::ALL
                    .iter()
                    .map(|v| v.label().to_owned()),
            ));
            // pages.rs:12169: enable axis before exercising its units; no native viewer opens.
            result.extend([
                Choice::click(Role::CheckBox, "幅を指定する"),
                Choice::click(Role::CheckBox, "高さを指定する"),
            ]);
            result.extend([
                Choice::combo("幅 / 単位", &["px", "％"]),
                Choice::combo("高さ / 単位", &["px", "％"]),
            ]);
            // pages.rs:12008: cycle exclusions live in the draft; at least one remains enabled.
            for mode in crate::settings::FullscreenFitMode::all() {
                result.push(Choice::click(Role::CheckBox, mode.label()));
            }
        }
        PreferencesPage::PlaybackResume => {
            // pages.rs:14302-14374: six draft-only resume policies, both row and column labels.
            let keymap =
                crate::keymap::Keymap::from_settings(&crate::settings::Settings::default().keymap);
            let keys = keymap
                .ui_action_group_label(
                    &[
                        crate::keymap::KeyAction::FsCtrlNavPrev,
                        crate::keymap::KeyAction::FsCtrlNavNext,
                    ],
                    "",
                    false,
                )
                .unwrap_or_else(|| "前後移動".into());
            let navigation = format!("移動 (↓↑ / ホイール / {keys})");
            for row in ["動画", "ZIP / PDF (本)", "音声"] {
                for column in ["一覧から開く", navigation.as_str()] {
                    result.push(Choice::combo(
                        leak(format!("{row} {column}")),
                        &["最初から", "続きから"],
                    ));
                }
            }
        }
        PreferencesPage::Video => {
            // audio_output.rs:115-143: radios edit draft; constructor supplies Ready(synthetic).
            result.extend([
                Choice::click(Role::RadioButton, "Windows の共有"),
                Choice::click(Role::RadioButton, "WASAPI 排他"),
            ]);
            // pages.rs:2823/10085/11711/10171: draft selectors, no media opens.
            result.push(combo(
                "動画・音声の通常ホイール",
                crate::ring_shortcut::VideoNormalWheelActionId::available()
                    .iter()
                    .map(|v| v.label().to_owned()),
            ));
            result.push(combo(
                "シークバーの上のホイール",
                crate::ui_dialogs::preferences::operation_customize::controls::SEEKBAR_WHEEL_DIRECTION_CHOICES
                    .iter()
                    .map(|(_, label)| (*label).to_owned()),
            ));
            for speed in crate::video::clock::PLAYBACK_SPEED_CHOICES {
                result.push(Choice::click(
                    Role::CheckBox,
                    leak(crate::video::clock::format_playback_speed(speed)),
                ));
            }
            result.push(combo(
                "シークストリップの高さ",
                crate::video::seek_strip_layout::SeekStripHeight::ALL
                    .iter()
                    .map(|v| v.label().to_owned()),
            ));
            for showing in crate::video::seek_strip_layout::SEEK_STRIP_SHOWING_ORDER {
                result.push(Choice::click(Role::CheckBox, showing.label()));
            }
            result.extend([
                Choice::combo("出力機器:", &["検査用出力", "Windows の既定"]),
                Choice::combo("サンプルレート:", &["44.1 kHz", "48 kHz", "機器の既定"]),
            ]);
            // pages.rs:10194/10227: numeric strip ranges edit draft only.
            for (label, mode, values) in [
                (
                    "シークストリップの画像間隔",
                    crate::settings::VideoSeekStripMode::Thumbnails,
                    crate::video::seek_strip::THUMBNAIL_RANGE_STEPS_SECS,
                ),
                (
                    "音声波形で見渡す範囲",
                    crate::settings::VideoSeekStripMode::Waveform,
                    crate::video::seek_strip::WAVEFORM_RANGE_STEPS_SECS,
                ),
            ] {
                result.push(combo(
                    label,
                    values
                        .iter()
                        .take(8)
                        .map(|&v| crate::video::seek_strip::format_seek_strip_range_value(mode, v)),
                ));
            }
        }
        PreferencesPage::IndexerSpeed => {
            // pages.rs:9674 / ui_helpers.rs:523: next-start draft flag only.
            result.push(Choice::click(
                Role::CheckBox,
                crate::ui_helpers::OFFLINE_CHANGE_SCAN_SETTING_LABEL,
            ));
        }
        PreferencesPage::AiBackend => {
            // pages.rs:8965-8978: backend radios change the draft; install buttons untouched.
            result.push(Choice::click(Role::RadioButton, "TensorRT"));
            // upscale_select.rs:120: gates only assemble/remove draft rules.
            for index in 1..=5 {
                result.push(Choice::click(
                    Role::CheckBox,
                    leak(format!("選択 {index} を使う")),
                ));
            }
            result.extend(super::backend::rule_choices(None));
        }
        PreferencesPage::Prefetch => {
            // pages.rs:8200: process-size caps are on Prefetch, edit draft only.
            for label in ["アップスケール:", "ノイズ除去:", "白黒漫画モデル:"] {
                result.push(Choice::combo(
                    label,
                    &["512 x 512 未満", "8192 x 8192 未満 (超高負荷)"],
                ));
            }
        }
        _ => {}
    }
    result
}
