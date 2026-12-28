//! Batch/combine drafts never dispatch output, workers or native pickers.
use super::cases_stage2_late::case;
use super::*;
use egui::accesskit::Role;

fn combine(app: &mut App, kind: u8, band: bool) {
    // image_combine/store.rs:247: a completed empty index prevents automatic disk reload.
    app.image_combine
        .index
        .set_keys_for_test(Default::default());
    app.image_combine.session = Some(crate::ui_dialogs::image_combine::CombineSession::Dialog(
        Box::new(
            crate::ui_dialogs::image_combine::CombineDialogState::dialog_stability_draft(
                kind, band,
            ),
        ),
    ));
}
fn combine_choices(kind: u8, band: bool) -> Vec<Choice> {
    let mut choices = vec![
        // image_combine/options_ui.rs:237: draft anchoring only, with no worker attached.
        Choice::combo("位置の基準点", &["左上", "中央", "右下"]),
        // image_combine/options_ui.rs:286: toggles only draft gap linkage.
        Choice::click(Role::CheckBox, "縦横を同じにする"),
        // image_combine/options_ui.rs:302: draft background flag; no renderer or file writer exists.
        Choice::click(Role::CheckBox, "透明な背景"),
        // image_combine/options_ui.rs:313: label placement changes only the draft.
        Choice::combo(
            "置き方",
            if band {
                &["重ねる", "下の帯"]
            } else {
                &["なし", "重ねる"]
            },
        ),
        // image_combine/options_ui.rs:326: draft label numbering only.
        Choice::combo("番号", &["01, 02, 03", "A, B, C", "1, 2, 3"]),
        // image_combine/options_ui.rs:337: draft badge style only; return to text to expose outline.
        Choice::combo("デザイン", &["角丸の箱", "丸いバッジ", "文字"]),
        // image_combine/options_ui.rs:351: draft outline only.
        Choice::click(Role::CheckBox, "黒の縁取り"),
        // image_combine/options_ui.rs:419: output dimensions are only stored in the draft.
        Choice::combo("出力の大きさ", &["幅", "高さ", "長辺", "そのまま"]),
        // image_combine/options_ui.rs:445: draft encoder only; finish at WebP for lossless control.
        Choice::combo("形式", &["JPEG", "PNG", "WebP"]),
        // image_combine/options_ui.rs:464: draft encoder flag only.
        Choice::click(Role::CheckBox, "可逆圧縮"),
        // image_combine/options_ui.rs:469: changing the destination does not invoke the picker.
        Choice::click(Role::RadioButton, "先頭の画像のフォルダ"),
        // image_combine/options_ui.rs:472: draft path mode only; Change is never clicked.
        Choice::click(Role::RadioButton, "指定のフォルダ"),
        // image_combine/presets.rs:156: no saved presets; save/delete would persist settings.
        Choice::skip(
            Role::ComboBox,
            "プリセット",
            "image_combine/presets.rs:156: empty preset collection; save/delete persist settings",
        ),
        // image_combine/presets.rs:175: opens an editor whose confirmation persists settings.
        Choice::skip(
            Role::Button,
            "保存...",
            "image_combine/presets.rs:175: no selection state; save ultimately persists settings",
        ),
        // image_combine/presets.rs:183: deletion persists settings.
        Choice::skip(
            Role::Button,
            "削除",
            "image_combine/presets.rs:183: persists settings",
        ),
        // image_combine.rs:1069: opens a native folder picker.
        Choice::skip(
            Role::Button,
            "変更...",
            "image_combine.rs:1069: native folder picker",
        ),
        // image_combine.rs:1081: submits the file-output worker.
        Choice::skip(
            Role::Button,
            "書き出す",
            "image_combine.rs:1081: starts file output",
        ),
        // image_combine.rs:1057: closes the measured window.
        Choice::skip(
            Role::Button,
            "キャンセル",
            "image_combine.rs:1057: closes this measured window",
        ),
    ];
    if kind == 0 || kind == 3 {
        // image_combine/options_ui.rs:98: draft layout only; end in the row branch.
        choices.push(Choice::combo("並べ方", &["縦一列", "横一列"]));
        if kind == 3 {
            // image_combine/options_ui.rs:121: this unscaled case exposes alignment and disables canvas ratio.
            choices.push(Choice::combo(
                "辺のそろえ方",
                &[
                    "いちばん小さい画像にそろえる",
                    "いちばん大きい画像にそろえる",
                    "そろえない",
                ],
            ));
            // image_combine/options_ui.rs:147: draft alignment only.
            choices.push(Choice::combo("そろえ位置", &["上", "中央", "下"]));
        } else {
            // image_combine/options_ui.rs:121: finish scaled so the later canvas-ratio control remains enabled.
            choices.push(Choice::combo(
                "辺のそろえ方",
                &[
                    "いちばん小さい画像にそろえる",
                    "そろえない",
                    "いちばん大きい画像にそろえる",
                ],
            ));
            // image_combine/options_ui.rs:147: alignment belongs to the separate unscaled row case.
            choices.push(Choice::skip(
                Role::ComboBox,
                "そろえ位置",
                "Hidden after scaling; exercised by image_combine_alignment",
            ));
        }
    } else if kind == 1 {
        // image_combine/options_ui.rs:98: draft layout only; end in the grid branch.
        choices.push(Choice::combo("並べ方", &["横一列", "グリッド"]));
        // options_ui.rs:120: the intermediate Row sample draws this existing
        // combo; image_combine_row owns all three line-size samples.
        choices.push(Choice::skip(
            Role::ComboBox,
            "辺のそろえ方",
            "Intermediate Row branch; Combo samples are exercised by image_combine_row (COMBINE_PARTITIONS/COVERAGE)",
        ));
        // image_combine/options_ui.rs:151: draft grid count mode only.
        choices.push(Choice::click(Role::CheckBox, "列数を自動で決める"));
        // image_combine/options_ui.rs:179: draft cell ratio only.
        choices.push(Choice::combo(
            "セルの比率",
            &["1:1", "16:9", "先頭の画像に合わせる"],
        ));
        // image_combine/options_ui.rs:182: draft cell fitting only.
        choices.push(Choice::combo("セルへの入れ方", &["埋める", "収める"]));
    } else {
        // image_combine/options_ui.rs:98: draft layout only; both justified branches are painted.
        choices.push(Choice::combo(
            "並べ方",
            &["列ごとに詰める", "行ごとに詰める"],
        ));
        // image_combine/options_ui.rs:195: draft split mode only.
        choices.push(Choice::click(Role::RadioButton, "自動"));
        // image_combine/options_ui.rs:198: draft counts only, no image decoding.
        choices.push(Choice::click(Role::RadioButton, "指定"));
    }
    if kind == 3 {
        // image_combine/options_ui.rs:240: unscaled row alignment disables canvas ratio; the row case exercises it enabled.
        choices.push(Choice::skip(
            Role::ComboBox,
            "全体の比率",
            "Disabled for unscaled rows; exercised by image_combine_row",
        ));
    } else {
        // image_combine/options_ui.rs:253: draft ratio only; finish unconstrained to expose grid cells.
        choices.push(Choice::combo("全体の比率", &["1:1", "指定", "固定しない"]));
    }
    // image_combine/options_ui.rs:110: draft reading direction only.
    choices.push(Choice::combo("向き", &["右から左", "左から右"]));
    if band {
        // options_ui.rs:358: placement's intermediate Overlay sample exposes
        // the anchor. The fixed overlay owner keeps all three samples active.
        choices.push(Choice::skip(
            Role::ComboBox,
            "ラベルの位置",
            "Intermediate Overlay branch; Combo samples are exercised by image_combine_row_labels_output (COMBINE_PARTITIONS/COVERAGE)",
        ));
        // image_combine/options_ui.rs:364: draft band color linkage only.
        choices.push(Choice::click(Role::CheckBox, "帯を背景と同じ色にする"));
        // image_combine/options_ui.rs:378: draft band alignment only.
        choices.push(Choice::combo("帯のそろえ位置", &["左", "中央", "右"]));
    } else {
        // image_combine/options_ui.rs:359: draft overlay anchor only.
        choices.push(Choice::combo("ラベルの位置", &["左上", "中央", "右下"]));
    }
    choices
}

// Keep dependent controls together: placement/design reveal label controls,
// format reveals lossless; layout/line sizing reveal alignment/canvas controls.
fn combine_partition_choices(kind: u8, band: bool, labels_output: bool) -> Vec<Choice> {
    combine_choices(kind, band).into_iter().map(|mut choice| {
        let belongs = matches!(choice.text, "置き方" | "番号" | "デザイン" | "黒の縁取り" | "ラベルの位置" | "帯を背景と同じ色にする" | "帯のそろえ位置" | "出力の大きさ" | "形式" | "可逆圧縮" | "先頭の画像のフォルダ" | "指定のフォルダ");
        if belongs != labels_output && !matches!(choice.action, ChoiceAction::Skip(_)) {
            choice.action = ChoiceAction::Skip("Same draft control is exercised by the sibling layout / labels_output case; see combine partition coverage test");
        }
        choice
    }).collect()
}
const COMBINE_PARTITIONS: &[(&str, &str, u8, bool)] = &[
    (
        "image_combine_row",
        "image_combine_row_labels_output",
        0,
        false,
    ),
    (
        "image_combine_grid",
        "image_combine_grid_labels_output",
        1,
        false,
    ),
    (
        "image_combine_justified",
        "image_combine_justified_labels_output",
        2,
        false,
    ),
    (
        "image_combine_band",
        "image_combine_band_labels_output",
        0,
        true,
    ),
    (
        "image_combine_alignment",
        "image_combine_alignment_labels_output",
        3,
        false,
    ),
];

fn batch_open(app: &mut App, watermark: u8) {
    let mut state =
        crate::ui_dialogs::export_batch::ExportBatchDialogState::dialog_stability_empty();
    if watermark != 0 {
        state.options.watermark.enabled = true;
        state.options.watermark.kind = if watermark == 3 {
            crate::export_batch::WatermarkKind::Image
        } else {
            crate::export_batch::WatermarkKind::Text
        };
        // watermark.rs:31 maps None directly to Missing, without filesystem metadata or a worker.
        state.options.watermark.image_path = None;
    }
    app.export_batch_dialog = Some(Box::new(state));
}

fn batch(name: &'static str, timestamps: bool, watermark: u8) -> Case {
    let mut c = case(
        name,
        "出力先とファイル名",
        || window("一括エクスポート"),
        |app, _| {
            app.export_batch_dialog = Some(Box::new(
                crate::ui_dialogs::export_batch::ExportBatchDialogState::dialog_stability_empty(),
            ))
        },
        vec![
            // export_batch.rs:201: draft destination only; picker and output are never dispatched.
            Choice::click(Role::RadioButton, "フォルダ"),
            // export_batch.rs:234: draft destination only.
            Choice::click(Role::RadioButton, "元と同じフォルダ"),
            // export_batch.rs:231: draft directory-layout flag only.
            Choice::click(Role::CheckBox, "元のフォルダ構造を保つ"),
            // export_batch.rs:288: overwrite policy is not executed until Start.
            Choice::click(Role::RadioButton, "連番"),
            // export_batch.rs:288: overwrite policy draft only.
            Choice::click(Role::RadioButton, "スキップ"),
            // export_batch.rs:288: overwrite policy draft only.
            Choice::click(Role::RadioButton, "上書き"),
            // export_batch.rs:320: encoder draft only; finish at same-format to expose fallback controls.
            Choice::combo("ファイル形式", &["JPEG", "PNG", "WebP", "元と同じ形式"]),
            // export_batch.rs:340: draft encoder flag only.
            Choice::click(Role::CheckBox, "WebP 可逆圧縮"),
            // export_batch.rs:355: draft fallback only.
            Choice::click(Role::RadioButton, "JPEG"),
            // export_batch.rs:355: draft fallback only.
            Choice::click(Role::RadioButton, "PNG"),
            // export_batch.rs:366: draft metadata flag; no file is opened.
            Choice::click(
                Role::CheckBox,
                "元の情報 (EXIF・XMP・AI プロンプト・色) を残す",
            ),
            // export_batch.rs:385: draft timestamp flag; no timestamps are written.
            Choice::click(Role::CheckBox, "元の更新日時にする"),
            // export_batch.rs:453: draft sizing only.
            Choice::combo(
                "リサイズ",
                &[
                    "割合",
                    "長辺",
                    "短辺",
                    "幅",
                    "高さ",
                    "枠に収める",
                    "そのまま",
                ],
            ),
            // export_batch.rs:503: draft upscaling permission only.
            Choice::click(Role::CheckBox, "拡大する"),
            // export_batch.rs:520: draft filter only.
            Choice::combo(
                "方式",
                &[
                    "バイキュービック",
                    "バイリニア",
                    "最近傍 (ドット絵向け)",
                    "Lanczos (既定)",
                ],
            ),
            // export_batch/watermark.rs:106: draft watermark only.
            Choice::click(Role::CheckBox, "透かしを入れる"),
            // export_batch/watermark.rs:112: draft watermark mode; image_path stays None, so no worker starts (line31).
            Choice::click(Role::RadioButton, "文字"),
            // export_batch/watermark.rs:117: empty-path mode switch cannot start the logo metadata worker.
            Choice::click(Role::RadioButton, "画像"),
            // export_batch/watermark.rs:183: draft outline flag only.
            Choice::click(Role::CheckBox, "黒の縁取り"),
            // export_batch/watermark.rs:234: draft image sizing only.
            Choice::combo("ロゴの大きさ", &["実寸", "出力の幅に対する割合"]),
            // export_batch/watermark.rs:260: draft anchor only; eight representative values.
            Choice::combo(
                "透かしの位置",
                &[
                    "左上",
                    "上中央",
                    "右上",
                    "左中央",
                    "中央",
                    "右中央",
                    "左下",
                    "下中央",
                ],
            ),
            // export_batch/presets.rs:148: no saved presets exist; save/delete would persist settings.
            Choice::skip(
                Role::ComboBox,
                "プリセット",
                "export_batch/presets.rs:148: no saved presets; persistence is excluded",
            ),
            // export_batch.rs:915: opens a native folder picker.
            Choice::skip(
                Role::Button,
                "変更...",
                "export_batch.rs:915: native folder picker",
            ),
            // export_batch.rs:931: opens a native image picker.
            Choice::skip(
                Role::Button,
                "画像を選ぶ...",
                "export_batch.rs:931: native image picker",
            ),
            // export_batch.rs:955: submits the file-output worker.
            Choice::skip(
                Role::Button,
                "書き出す",
                "export_batch.rs:955: starts output worker",
            ),
            // export_batch.rs:906: closes the measured window.
            Choice::skip(
                Role::Button,
                "キャンセル",
                "export_batch.rs:906: closes the window",
            ),
        ],
    );
    c.reason = Some("export_batch_dialog");
    c.open = match watermark {
        1 => |app, _| batch_open(app, 1),
        2 => |app, _| batch_open(app, 2),
        3 => |app, _| batch_open(app, 3),
        _ => |app, _| batch_open(app, 0),
    };
    for choice in &mut c.choices {
        if timestamps
            && choice.role == Role::RadioButton
            && matches!(choice.text, "連番" | "スキップ" | "上書き")
        {
            // export_batch/options.rs::can_keep_file_time: Replace disables timestamps; overwrite controls run in the other case.
            choice.action = ChoiceAction::Skip(
                "Keep Rename fixed while testing timestamps; overwrite changes are exercised by export_batch",
            );
        } else if !timestamps && choice.text == "元の更新日時にする" {
            // export_batch/options.rs::can_keep_file_time: the separate timestamp case keeps this control enabled.
            choice.action =
                ChoiceAction::Skip("Disabled after Replace; exercised by export_batch_file_time");
        }
        match choice.text {
            "透かしを入れる" if watermark != 0 => {
                // export_batch/watermark.rs:106: keep the parent enabled while testing children; the base case exercises this toggle.
                choice.action = ChoiceAction::Skip(
                    "Keep watermark enabled; toggle is exercised by export_batch",
                );
            }
            "文字" | "画像" if watermark != 1 => {
                // export_batch/watermark.rs:112..126: mode radios can hide unfinished child choices; exercise switches in their own case.
                choice.action = ChoiceAction::Skip(
                    "Mode switching is exercised by export_batch_watermark_modes",
                );
            }
            "黒の縁取り" if watermark != 2 => {
                // export_batch/watermark.rs:183: outline exists only in Text mode, kept fixed in the separate text case.
                choice.action = ChoiceAction::Skip(
                    "Text-only control; exercised by export_batch_watermark_text",
                );
            }
            "ロゴの大きさ" if watermark != 3 => {
                // export_batch/watermark.rs:234: image sizing exists only in Image mode, kept fixed in the separate image case.
                choice.action = ChoiceAction::Skip(
                    "Image-only control; exercised by export_batch_watermark_image",
                );
            }
            "透かしの位置" if watermark < 2 => {
                // export_batch/watermark.rs:260: retain the parent/mode while testing its popup in both fixed child cases.
                choice.action = ChoiceAction::Skip(
                    "Exercised with watermark enabled in the fixed text/image cases",
                );
            }
            _ => {}
        }
    }
    c
}

fn batch_destination_case() -> Case {
    let mut c = batch("export_batch_destination", false, 0);
    c.open = |app, _| {
        batch_open(app, 0);
        app.export_batch_dialog
            .as_mut()
            .unwrap()
            .options
            .destination = crate::export_batch::BatchDestination::Folder {
            path: crate::data_dir::get(),
            keep_structure: false,
        };
    };
    for choice in &mut c.choices {
        choice.action = ChoiceAction::Skip(
            "Destination-only phase audit; selections are exercised by export_batch",
        );
    }
    c.phases = vec![
        super::cases_stage2_late::phase(
            "same source folder",
            "サブフォルダ (空なら元のフォルダの直下)",
            |app, _| {
                app.export_batch_dialog
                    .as_mut()
                    .unwrap()
                    .options
                    .destination = crate::export_batch::BatchDestination::SameAsSource {
                    subfolder: String::new(),
                }
            },
            vec![
                Anchor::Widget(Role::Label, "ファイル名"),
                Anchor::Widget(Role::Button, "書き出す"),
                Anchor::Widget(Role::Button, "キャンセル"),
            ],
        ),
        super::cases_stage2_late::phase(
            "specified folder",
            "保存先",
            |app, _| {
                app.export_batch_dialog
                    .as_mut()
                    .unwrap()
                    .options
                    .destination = crate::export_batch::BatchDestination::Folder {
                    path: crate::data_dir::get(),
                    keep_structure: false,
                }
            },
            vec![
                Anchor::Widget(Role::Label, "ファイル名"),
                Anchor::Widget(Role::Button, "書き出す"),
                Anchor::Widget(Role::Button, "キャンセル"),
            ],
        ),
    ];
    for phase in &mut c.phases {
        phase.scroll_before = Some((Role::RadioButton, "フォルダ"));
    }
    c
}

pub(super) fn cases() -> Vec<Case> {
    let mut out = vec![
        batch("export_batch", false, 0),
        batch("export_batch_file_time", true, 0),
        batch("export_batch_watermark_modes", false, 1),
        batch("export_batch_watermark_text", false, 2),
        batch("export_batch_watermark_image", false, 3),
        batch_destination_case(),
    ];
    for &(layout_name, labels_name, kind, band) in COMBINE_PARTITIONS {
        let open: fn(&mut App, &egui::Context) = match (kind, band) {
            (1, _) => |app, _| combine(app, 1, false),
            (2, _) => |app, _| combine(app, 2, false),
            (3, _) => |app, _| combine(app, 3, false),
            (_, true) => |app, _| combine(app, 0, true),
            _ => |app, _| combine(app, 0, false),
        };
        for (name, labels_output) in [(layout_name, false), (labels_name, true)] {
            let mut c = case(
                name,
                "配置",
                || egui::Id::unique("image_combine_dialog"),
                open,
                combine_partition_choices(kind, band, labels_output),
            );
            c.reason = Some("image_combine");
            out.push(c);
        }
    }
    for (name, missing, marker, area) in [
        (
            "image_combine_reopen_loading",
            false,
            "構成と元の画像を確認しています",
            "image_combine_reopen_loading",
        ),
        (
            "image_combine_reopen_missing",
            true,
            "次の画像は見つかりません。元の画像を移動・改名している場合は、元の場所へ戻してください。",
            "image_combine_reopen_missing",
        ),
    ] {
        let open: fn(&mut App, &egui::Context) = if missing {
            |app, ctx| app.dialog_stability_combine_reopen(ctx, true)
        } else {
            |app, ctx| app.dialog_stability_combine_reopen(ctx, false)
        };
        let area: fn() -> egui::Id = if area == "image_combine_reopen_missing" {
            || egui::Id::unique("image_combine_reopen_missing")
        } else {
            || egui::Id::unique("image_combine_reopen_loading")
        };
        let mut c = case(
            name,
            marker,
            area,
            open,
            if missing {
                vec![
                    // image_combine/reopen.rs:253: accepts missing-source removal and spawns the preparation worker.
                    Choice::skip(
                        Role::Button,
                        "見つからない画像を外して開く",
                        "Would spawn source preparation and decoding",
                    ),
                ]
            } else {
                vec![]
            },
        );
        c.reason = Some("image_combine");
        out.push(c);
    }
    out
}
pub(super) const COVERAGE: &[(&str, &[&str])] = &[
    (
        "export_batch_dialog",
        &[
            "export_batch",
            "export_batch_file_time",
            "export_batch_watermark_modes",
            "export_batch_watermark_text",
            "export_batch_watermark_image",
            "export_batch_destination",
        ],
    ),
    (
        "image_combine",
        &[
            "image_combine_row",
            "image_combine_row_labels_output",
            "image_combine_grid",
            "image_combine_grid_labels_output",
            "image_combine_justified",
            "image_combine_justified_labels_output",
            "image_combine_band",
            "image_combine_band_labels_output",
            "image_combine_alignment",
            "image_combine_alignment_labels_output",
            "image_combine_reopen_loading",
            "image_combine_reopen_missing",
        ],
    ),
];
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[];
#[test]
fn dialog_stability_export_batch_destination() {
    super::run("export_batch_destination");
}

#[test]
fn dialog_stability_export_batch() {
    super::run("export_batch");
}
#[test]
fn dialog_stability_export_batch_file_time() {
    super::run("export_batch_file_time");
}
#[test]
fn dialog_stability_export_batch_watermark_modes() {
    super::run("export_batch_watermark_modes");
}
#[test]
fn dialog_stability_export_batch_watermark_text() {
    super::run("export_batch_watermark_text");
}
#[test]
fn dialog_stability_export_batch_watermark_image() {
    super::run("export_batch_watermark_image");
}
#[test]
fn dialog_stability_image_combine_row() {
    super::run("image_combine_row");
}
#[test]
fn dialog_stability_image_combine_grid() {
    super::run("image_combine_grid");
}
#[test]
fn dialog_stability_image_combine_justified() {
    super::run("image_combine_justified");
}
#[test]
fn dialog_stability_image_combine_band() {
    super::run("image_combine_band");
}
#[test]
fn dialog_stability_image_combine_alignment() {
    super::run("image_combine_alignment");
}
#[test]
fn dialog_stability_image_combine_reopen_loading() {
    super::run("image_combine_reopen_loading");
}
#[test]
fn dialog_stability_image_combine_reopen_missing() {
    super::run("image_combine_reopen_missing");
}

#[test]
fn dialog_stability_image_combine_row_labels_output() {
    super::run("image_combine_row_labels_output");
}

#[test]
fn dialog_stability_image_combine_grid_labels_output() {
    super::run("image_combine_grid_labels_output");
}

#[test]
fn dialog_stability_image_combine_justified_labels_output() {
    super::run("image_combine_justified_labels_output");
}

#[test]
fn dialog_stability_image_combine_band_labels_output() {
    super::run("image_combine_band_labels_output");
}

#[test]
fn dialog_stability_image_combine_alignment_labels_output() {
    super::run("image_combine_alignment_labels_output");
}

pub(super) fn assert_combine_partitions_preserve_every_action() {
    fn actions(choices: &[Choice]) -> Vec<String> {
        let mut out = Vec::new();
        for c in choices {
            let action = match &c.action {
                ChoiceAction::Skip(_) | ChoiceAction::NotShown(_) => continue,
                ChoiceAction::Click => "click".to_owned(),
                ChoiceAction::ClickWitness(witness) => format!("click witness {witness}"),
                ChoiceAction::Combo(items) => format!("combo {items:?}"),
            };
            out.push(format!("{:?}:{}#{}:{action}", c.role, c.text, c.occurrence));
        }
        out.sort();
        out
    }
    let registered = cases();
    for &(layout, labels, kind, band) in COMBINE_PARTITIONS {
        let expected = actions(&combine_choices(kind, band));
        let layout_case = registered.iter().find(|case| case.name == layout).unwrap();
        let labels_case = registered.iter().find(|case| case.name == labels).unwrap();
        let mut actual = actions(&layout_case.choices);
        let labels_actions = actions(&labels_case.choices);
        assert!(
            !actual.is_empty() && !labels_actions.is_empty(),
            "both partitions must own actions"
        );
        actual.extend(labels_actions);
        actual.sort();
        assert_eq!(
            expected, actual,
            "partition lost or duplicated action: {layout}/{labels}"
        );
        for name in [layout, labels] {
            assert_eq!(registered.iter().filter(|c| c.name == name).count(), 1);
            assert!(COVERAGE.iter().any(|(_, names)| names.contains(&name)));
        }
    }
    // A transient branch's Skip must point to an actual active owner, including
    // registration and reason coverage, rather than merely naming another case.
    for (borrower, control, owner) in [
        ("image_combine_grid", "辺のそろえ方", "image_combine_row"),
        (
            "image_combine_grid_labels_output",
            "辺のそろえ方",
            "image_combine_row",
        ),
        (
            "image_combine_band",
            "ラベルの位置",
            "image_combine_row_labels_output",
        ),
        (
            "image_combine_band_labels_output",
            "ラベルの位置",
            "image_combine_row_labels_output",
        ),
    ] {
        let borrower_case = registered
            .iter()
            .find(|case| case.name == borrower)
            .unwrap();
        assert!(borrower_case.choices.iter().any(|choice| {
            choice.role == Role::ComboBox
                && choice.text == control
                && matches!(choice.action, ChoiceAction::Skip(reason) if reason.contains(owner))
        }));
        let owner_case = registered.iter().find(|case| case.name == owner).unwrap();
        assert!(owner_case.choices.iter().any(|choice| {
            choice.role == Role::ComboBox
                && choice.text == control
                && matches!(choice.action, ChoiceAction::Combo(items) if items.len() == 3)
        }));
        assert!(COVERAGE.iter().any(|(_, names)| names.contains(&owner)));
    }
}
