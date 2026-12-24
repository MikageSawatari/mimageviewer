//! Exceptions must have a current witness; stale exceptions fail the suite.
use super::probe::{Finding, Report};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub(super) struct Limit {
    pub position: f32,
    pub size: f32,
}

pub(super) struct Exception {
    pub case: &'static str,
    pub rule: &'static str,
    pub component: &'static str,
    pub screen: Option<&'static str>,
    pub limit: Limit,
    pub amount: &'static str,
    pub operation: &'static str,
    pub backlog: &'static str,
    pub opening_growth: Option<f32>,
    pub reason: &'static str,
}

// A screen=None limit is the larger absolute delta across the two screens.
pub(super) const KNOWN: &[Exception] = &[
    // sample.log prints deltas for these six identities. The other 26 are
    // named but compacted away: keep them unexpected until measured.
    Exception {
        case: "text_add_annotation",
        rule: "2",
        component: "window",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 1.0,
        },
        amount: "メイン PC の出力 (8b086bd47 の代表81件): both screens [0,0,0,-1], first frame 73, 4 affected frames",
        operation: "hover Button:赤#0 (grid point and button center)",
        backlog: "§1.1249",
        opening_growth: None,
        reason: "ui_text.rs:1933-1937 overrides the selected palette button stroke after default ButtonStyle compensates its hover stroke; the containing layout shrinks.",
    },
    Exception {
        case: "text_add_annotation",
        rule: "2",
        component: "GenericContainer:#0",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 1.0,
        },
        amount: "メイン PC の出力 (8b086bd47 の代表81件): both screens [0,0,0,-1], first frame 73, 4 affected frames",
        operation: "hover Button:赤#0 (grid point and button center)",
        backlog: "§1.1249",
        opening_growth: None,
        reason: "ui_text.rs:1933-1937 overrides the selected palette button stroke after default ButtonStyle compensates its hover stroke; the containing layout shrinks.",
    },
    Exception {
        case: "text_add_annotation",
        rule: "2",
        component: "GenericContainer:#1",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 1.0,
        },
        amount: "メイン PC の出力 (8b086bd47 の代表81件): both screens [0,0,0,-1], first frame 73, 4 affected frames",
        operation: "hover Button:赤#0 (grid point and button center)",
        backlog: "§1.1249",
        opening_growth: None,
        reason: "ui_text.rs:1933-1937 overrides the selected palette button stroke after default ButtonStyle compensates its hover stroke; the containing layout shrinks.",
    },
    Exception {
        case: "text_add_annotation",
        rule: "2",
        component: "GenericContainer:#2",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 1.0,
        },
        amount: "メイン PC の出力 (8b086bd47 の代表81件): both screens [0,0,0,-1], first frame 73, 4 affected frames",
        operation: "hover Button:赤#0 (grid point and button center)",
        backlog: "§1.1249",
        opening_growth: None,
        reason: "ui_text.rs:1933-1937 overrides the selected palette button stroke after default ButtonStyle compensates its hover stroke; the containing layout shrinks.",
    },
    Exception {
        case: "text_add_annotation",
        rule: "2",
        component: "GenericContainer:#5",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 1.0,
        },
        amount: "メイン PC の出力 (8b086bd47 の代表81件): both screens [0,0,0,-1], first frame 73, 4 affected frames",
        operation: "hover Button:赤#0 (grid point and button center)",
        backlog: "§1.1249",
        opening_growth: None,
        reason: "ui_text.rs:1933-1937 overrides the selected palette button stroke after default ButtonStyle compensates its hover stroke; the containing layout shrinks.",
    },
    Exception {
        case: "text_add_annotation",
        rule: "2",
        component: "GenericContainer:#6",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 1.0,
        },
        amount: "メイン PC の出力 (8b086bd47 の代表81件): both screens [0,0,0,-1], first frame 73, 4 affected frames",
        operation: "hover Button:赤#0 (grid point and button center)",
        backlog: "§1.1249",
        opening_growth: None,
        reason: "ui_text.rs:1933-1937 overrides the selected palette button stroke after default ButtonStyle compensates its hover stroke; the containing layout shrinks.",
    },
    // preferences/pages.rs:1240-1270: Single removes the first-column threshold label.
    Exception {
        case: "preferences_external_tools",
        rule: "3",
        component: "ComboBox:複数選択#0",
        screen: None,
        limit: Limit {
            position: 0.875,
            size: 9.40625,
        },
        amount: "サブ PC の出力 t1249h: dx -0.875, dw -9.40625 on both screens",
        operation: "click Button:1 件#0",
        backlog: "§1.1249",
        opening_growth: None,
        reason: "Removing the threshold label changes the Grid first-column width and shifts the selector left.",
    },
    // preferences/pages.rs:7591: wrapped 104x42 preview buttons grow the row.
    Exception {
        case: "operation_pad_grid",
        rule: "3",
        component: "ComboBox:↑ 上#0",
        screen: None,
        limit: Limit {
            position: 16.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249g: dy ±16 / ±14; larger screen bound",
        operation: "select assignment / return",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The preview button above wraps and grows from 42 to 58/56pt.",
    },
    Exception {
        case: "operation_pad_image",
        rule: "3",
        component: "ComboBox:↓ 下#0",
        screen: None,
        limit: Limit {
            position: 16.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249g: peak dy -16 / -14; smaller-screen settled -7; larger bound",
        operation: "select None / return",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The wrapped preview button above shrinks back to 42pt.",
    },
    Exception {
        case: "operation_pad_video",
        rule: "3",
        component: "ComboBox:→ 右#0",
        screen: None,
        limit: Limit {
            position: 16.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249h: dy +16 / +14; larger screen bound",
        operation: "click Button:本棚に追加 (フレーム)#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The wrapped preview button above grows from 42 to 58/56pt.",
    },
    // export_batch.rs:448/474 adds the percent row; :372 wraps the note.
    Exception {
        case: "export_batch_file_time",
        rule: "3",
        component: "ComboBox:リサイズ#0",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 21.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249g: dy +21",
        operation: "click Button:割合#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "At the height limit the scrollbar narrows the body; the note above wraps from two to three lines.",
    },
    // ui_fullscreen.rs:66777 adds the conversion note; Window constrains its bottom.
    Exception {
        case: "export_dialog",
        rule: "3",
        component: "ComboBox:形式#0",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 17.3125,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249g: dy -17.3125; window top 32.7 -> 15.3",
        operation: "click Button:JPEG 95#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The conversion note increases height; the Window moves upward to constrain its bottom to the screen.",
    },
    Exception {
        case: "file_organize",
        rule: "3",
        component: "DisclosureTriangle:対象の一覧#0",
        screen: None,
        limit: Limit {
            position: 14.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249d settled: 1600x900@1 dy ±14.00、1093x614@1.5 dy ±13.34 (開くと負、閉じると正)、dw +0.00",
        operation: "click DisclosureTriangle:対象の一覧#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "押した部品そのものが動く",
    },
    Exception {
        case: "folder_targets",
        rule: "4",
        component: "window",
        screen: None,
        limit: Limit {
            position: 31.0,
            size: 63.0,
        },
        amount: "1600x900@1: dy -31 dh +63、1093x614@1.5: dy -30.7 dh +62.0",
        operation: "phase Confirm",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "metadata_transfer",
        rule: "4",
        component: "window",
        screen: None,
        limit: Limit {
            position: 19.0,
            size: 37.6,
        },
        amount: "1600x900@1: dy +19 dh -37.2、1093x614@1.5: dy +18.7 dh -37.6",
        operation: "phase synthetic export running",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "folder_targets",
        rule: "4",
        component: "row: 中止 -> タグを付ける",
        screen: None,
        limit: Limit {
            position: 45.0,
            size: 52.0,
        },
        amount: "サブ PC の出力 t1249h: dy +45 / +44.03125; dw +52",
        operation: "phase Confirm",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "metadata_transfer",
        rule: "4",
        component: "row: エクスポート -> キャンセル",
        screen: None,
        limit: Limit {
            position: 5.75,
            size: 13.0,
        },
        amount: "サブ PC の出力 t1249h: dy -4.78125 / -5.75; dw -13",
        operation: "phase synthetic export running",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "metadata_transfer",
        rule: "4",
        component: "row: キャンセル -> 閉じる",
        screen: None,
        limit: Limit {
            position: 37.6,
            size: 26.0,
        },
        amount: "サブ PC の出力 t1249h: dy -37.21875 / -37.5625; dw -26",
        operation: "phase synthetic export result",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "metadata_transfer",
        rule: "4",
        component: "row: エクスポート -> 閉じる",
        screen: None,
        limit: Limit {
            position: 40.7,
            size: 39.0,
        },
        amount: "サブ PC の出力 t1249h: dy -40 / -40.65625; dw -39",
        operation: "phase synthetic export result",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "subfolder_expansion_dialog",
        rule: "3",
        component: "ComboBox:サイズ:#0",
        screen: None,
        limit: Limit {
            position: 28.0,
            size: 76.53125,
        },
        amount: "サブ PC の出力 t1249h: dy +/-28 / +/-27.34375; dw down to -76.53125",
        operation: "click Button:範囲指定#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "押した部品そのものが動く。中央に置く egui::Modal の中身が 2 行増え、増えた高さの半分だけ上へ動く",
    },
    Exception {
        case: "subfolder_expansion_dialog",
        rule: "3",
        component: "ComboBox:日付:#0",
        screen: None,
        limit: Limit {
            position: 28.0,
            size: 84.75,
        },
        amount: "サブ PC の出力 t1249d settled: 両画面とも日数 dy -14.00 dw +0.00、期間へ dy -14.00 dw +84.75、すべてへ戻すと dy +28.00 dw -28.88",
        operation: "日数を指定/期間を指定",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "押した部品そのものが動く。中央に置く egui::Modal の中身が 1 行または 2 行増え、増えた高さの半分だけ上へ動く",
    },
    // Motions seen in the sub-PC run t1249f (8fce3f6a3); the user has not decided on any of them. Amounts describe the run; numeric limits bound all four absolute deltas.
    Exception {
        case: "export_batch",
        rule: "3",
        component: "RadioButton:元と同じフォルダ#0",
        screen: None,
        limit: Limit {
            position: 76.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy -76 / -75.1",
        operation: "click RadioButton:元と同じフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The destination folder row above the pressed control disappears.",
    },
    Exception {
        case: "export_batch_file_time",
        rule: "3",
        component: "RadioButton:元と同じフォルダ#0",
        screen: None,
        limit: Limit {
            position: 76.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy -76 / -75.1",
        operation: "click RadioButton:元と同じフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The destination folder row above the pressed control disappears.",
    },
    Exception {
        case: "export_batch_watermark_image",
        rule: "3",
        component: "RadioButton:元と同じフォルダ#0",
        screen: None,
        limit: Limit {
            position: 76.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy -76 / -75.1",
        operation: "click RadioButton:元と同じフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The destination folder row above the pressed control disappears.",
    },
    Exception {
        case: "export_batch_watermark_modes",
        rule: "3",
        component: "RadioButton:元と同じフォルダ#0",
        screen: None,
        limit: Limit {
            position: 76.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy -76 / -75.1",
        operation: "click RadioButton:元と同じフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The destination folder row above the pressed control disappears.",
    },
    Exception {
        case: "export_batch_watermark_text",
        rule: "3",
        component: "RadioButton:元と同じフォルダ#0",
        screen: None,
        limit: Limit {
            position: 76.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy -76 / -75.1",
        operation: "click RadioButton:元と同じフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The destination folder row above the pressed control disappears.",
    },
    Exception {
        case: "flipbook_export",
        rule: "3",
        component: "RadioButton:元と同じフォルダ#0",
        screen: None,
        limit: Limit {
            position: 52.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy -52 / -51.5",
        operation: "click RadioButton:元と同じフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The destination folder row above the pressed control disappears.",
    },
    Exception {
        case: "flipbook_export_gif",
        rule: "3",
        component: "RadioButton:元と同じフォルダ#0",
        screen: None,
        limit: Limit {
            position: 52.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy -52 / -51.5",
        operation: "click RadioButton:元と同じフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The destination folder row above the pressed control disappears.",
    },
    Exception {
        case: "image_combine_row_labels_output",
        rule: "3",
        component: "ComboBox:形式#0",
        screen: None,
        limit: Limit {
            position: 17.65625,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: JPEG dy +17 / +17.65625; return inverse; larger screen bound 17.65625. WebP to PNG +52 was classified scroll-end in t1249g and is excluded from KNOWN.",
        operation: "click Button:JPEG#0 / return format",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The JPEG transparency warning appears above the pressed format control.",
    },
    Exception {
        case: "image_combine_row_labels_output",
        rule: "3",
        component: "RadioButton:指定のフォルダ#0",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: pressed control becomes hidden.",
        operation: "click RadioButton:指定のフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The empty destination error reduces the body viewport and clips the pressed control.",
    },
    Exception {
        case: "image_combine_grid_labels_output",
        rule: "3",
        component: "ComboBox:形式#0",
        screen: None,
        limit: Limit {
            position: 17.65625,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: JPEG dy +17 / +17.65625; return inverse; larger screen bound 17.65625. WebP to PNG +52 was classified scroll-end in t1249g and is excluded from KNOWN.",
        operation: "click Button:JPEG#0 / return format",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The JPEG transparency warning appears above the pressed format control.",
    },
    Exception {
        case: "image_combine_grid_labels_output",
        rule: "3",
        component: "RadioButton:指定のフォルダ#0",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: pressed control becomes hidden.",
        operation: "click RadioButton:指定のフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The empty destination error reduces the body viewport and clips the pressed control.",
    },
    Exception {
        case: "image_combine_justified_labels_output",
        rule: "3",
        component: "ComboBox:形式#0",
        screen: None,
        limit: Limit {
            position: 17.65625,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: JPEG dy +17 / +17.65625; return inverse; larger screen bound 17.65625. WebP to PNG +52 was classified scroll-end in t1249g and is excluded from KNOWN.",
        operation: "click Button:JPEG#0 / return format",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The JPEG transparency warning appears above the pressed format control.",
    },
    Exception {
        case: "image_combine_justified_labels_output",
        rule: "3",
        component: "RadioButton:指定のフォルダ#0",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: pressed control becomes hidden.",
        operation: "click RadioButton:指定のフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The empty destination error reduces the body viewport and clips the pressed control.",
    },
    Exception {
        case: "image_combine_band_labels_output",
        rule: "3",
        component: "ComboBox:形式#0",
        screen: None,
        limit: Limit {
            position: 17.65625,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: JPEG dy +17 / +17.65625; return inverse; larger screen bound 17.65625. WebP to PNG +52 was classified scroll-end in t1249g and is excluded from KNOWN.",
        operation: "click Button:JPEG#0 / return format",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The JPEG transparency warning appears above the pressed format control.",
    },
    Exception {
        case: "image_combine_band_labels_output",
        rule: "3",
        component: "RadioButton:指定のフォルダ#0",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: pressed control becomes hidden.",
        operation: "click RadioButton:指定のフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The empty destination error reduces the body viewport and clips the pressed control.",
    },
    Exception {
        case: "image_combine_alignment_labels_output",
        rule: "3",
        component: "ComboBox:形式#0",
        screen: None,
        limit: Limit {
            position: 17.65625,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: JPEG dy +17 / +17.65625; return inverse; larger screen bound 17.65625. WebP to PNG +52 was classified scroll-end in t1249g and is excluded from KNOWN.",
        operation: "click Button:JPEG#0 / return format",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The JPEG transparency warning appears above the pressed format control.",
    },
    Exception {
        case: "image_combine_alignment_labels_output",
        rule: "3",
        component: "RadioButton:指定のフォルダ#0",
        screen: None,
        limit: Limit {
            position: 0.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: pressed control becomes hidden.",
        operation: "click RadioButton:指定のフォルダ#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The empty destination error reduces the body viewport and clips the pressed control.",
    },
    Exception {
        case: "image_combine_grid",
        rule: "3",
        component: "ComboBox:全体の比率#0",
        screen: None,
        limit: Limit {
            position: 28.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: dy -28 / +28.",
        operation: "click overall ratio choices",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The cell ratio choices above become a single line of text.",
    },
    Exception {
        case: "clipboard_capture_selection",
        rule: "opening",
        component: "window",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 0.0,
            size: 37.16,
        },
        amount: "サブ PC の出力 t1249f: small-screen total +37.16 (raw peak 37.15625)",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: Some(37.16),
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "clipboard_capture_selection",
        rule: "opening",
        component: "window",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 0.0,
            size: 144.0,
        },
        amount: "サブ PC の出力 t1249h: height 494 -> 638, total +144",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: Some(144.0),
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "image_combine_reopen_missing",
        rule: "opening",
        component: "window",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 0.0,
            size: 6.84,
        },
        amount: "サブ PC の出力 t1249f: small-screen total +6.84 (raw peak 6.84375)",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: Some(6.84),
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "image_combine_reopen_missing",
        rule: "opening",
        component: "window",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 0.0,
            size: 293.0,
        },
        amount: "サブ PC の出力 t1249f: +37 per frame, total +293; t1249f: 1600x900@1 peak [0.0, 0.0, 0.0, 148.0]",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: Some(293.0),
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "context_shortcuts_help",
        rule: "opening",
        component: "window",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 0.0,
            size: 137.0,
        },
        amount: "サブ PC の出力 t1249f: 1600x900@1 peak [0.0, 0.0, 0.0, 137.0]",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "stats",
        rule: "opening",
        component: "window",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 0.0,
            size: 18.09375,
        },
        amount: "サブ PC の出力 t1249f: 1093x614@1.5 peak [0.0, 0.0, 0.0, 18.09375]",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "stats",
        rule: "opening",
        component: "window",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 0.0,
            size: 22.0,
        },
        amount: "サブ PC の出力 t1249f: 1600x900@1 peak [0.0, 0.0, 0.0, 22.0]",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "external_tool_launch_confirmation",
        rule: "opening",
        component: "window",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 0.6875,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: 1093x614@1.5 peak [0.6875, 0.0, 0.0, 0.0]",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "external_tool_launch_confirmation",
        rule: "opening",
        component: "window",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 1.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: 1600x900@1 peak [1.0, 0.0, 0.0, 0.0]",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "remote_logout_all_confirm",
        rule: "opening",
        component: "window",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 0.6875,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: 1093x614@1.5 peak [0.6875, 0.0, 0.0, 0.0]",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "remote_logout_all_confirm",
        rule: "opening",
        component: "window",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 1.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f: 1600x900@1 peak [1.0, 0.0, 0.0, 0.0]",
        operation: "open",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The window moves or grows during the first opening frames.",
    },
    Exception {
        case: "auto_tag_remove",
        rule: "4",
        component: "キャンセル",
        screen: None,
        limit: Limit {
            position: 21.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy +21 / +20.6875",
        operation: "phase Confirm",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The phase transition changes the cancel row position.",
    },
    Exception {
        case: "transcript_delete",
        rule: "4",
        component: "キャンセル",
        screen: None,
        limit: Limit {
            position: 21.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy +21 / +20.6875",
        operation: "phase Confirm",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The phase transition changes the cancel row position.",
    },
    Exception {
        case: "epub_convert",
        rule: "4",
        component: "キャンセル",
        screen: None,
        limit: Limit {
            position: 45.0,
            size: 0.0,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy -45 / -44.65625",
        operation: "phase converting",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The phase transition changes the cancel row position.",
    },
    Exception {
        case: "preferences_transfer_exporting",
        rule: "4",
        component: "window",
        screen: None,
        limit: Limit {
            position: 81.0,
            size: 161.3125,
        },
        amount: "サブ PC の出力 t1249f (1600x900 / 1093x614): dy +81 / +80.65625; dh -161 / -161.3125",
        operation: "phase export complete",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "The phase transition changes the centered window height.",
    },
];
pub(super) const ALLOWED: &[Exception] = &[];

fn same_identity(e: &Exception, f: &Finding) -> bool {
    e.case == f.case
        && e.rule == f.rule
        && (e.component == "*" || e.component == f.component)
        && e.screen.is_none_or(|screen| screen == f.screen)
}

pub(super) fn matches(e: &Exception, f: &Finding) -> bool {
    same_identity(e, f) && within_limit(e, f)
}

pub(super) fn within_limit(e: &Exception, f: &Finding) -> bool {
    let bound = |values: &[f32], limit: f32| {
        limit.is_finite()
            && limit >= 0.0
            && values
                .iter()
                .all(|value| value.is_finite() && value.abs() <= limit + super::probe::EPSILON)
    };
    bound(&f.delta[..2], e.limit.position) && bound(&f.delta[2..], e.limit.size)
}

pub(super) fn classify(
    report: &Report,
    cases: &[&str],
    known: &[Exception],
    allowed: &[Exception],
) -> Report {
    let mut unexpected = Report::default();
    let mut expected = Report::default();
    for e in allowed.iter().filter(|e| e.component == "*") {
        unexpected.issue(
            e.case,
            "all",
            "invalid exception",
            "ALLOWED wildcard",
            0,
            e.reason,
        );
    }
    for finding in &report.findings {
        if known
            .iter()
            .chain(allowed.iter().filter(|e| e.component != "*"))
            .any(|e| matches(e, finding))
        {
            expected.findings.push(finding.clone());
        } else {
            unexpected.findings.push(finding.clone());
        }
    }
    if !expected.findings.is_empty() {
        eprintln!("known/allowed:\n{}", expected.table());
    }
    for (kind, list) in [("KNOWN", known), ("ALLOWED", allowed)] {
        eprintln!("{kind}: {} entries", list.len());
        for e in list.iter().filter(|e| cases.contains(&e.case)) {
            eprintln!(
                "{kind}: {} / {} / {} / screen={:?} / amount={} / limit={:?} / operation={} / backlog={} / {}",
                e.case,
                e.rule,
                e.component,
                e.screen,
                e.amount,
                e.limit,
                e.operation,
                e.backlog,
                e.reason
            );
            if !report.findings.iter().any(|f| same_identity(e, f)) {
                unexpected.issue(e.case, "all", "stale exception", e.component, 0, e.reason);
            }
        }
    }
    // Annotation's compact table hid 26 numeric deltas in the representative
    // sample. Keep signed peak per axis for every remaining identity.
    let mut annotation_peaks = BTreeMap::<_, [f32; 4]>::new();
    for finding in unexpected
        .findings
        .iter()
        .filter(|f| f.case == "text_add_annotation")
    {
        let peak = annotation_peaks
            .entry((&finding.screen, &finding.rule, &finding.component))
            .or_insert([0.0; 4]);
        for (previous, current) in peak.iter_mut().zip(finding.delta) {
            if !current.is_finite() || current.abs() > previous.abs() {
                *previous = current;
            }
        }
    }
    for ((screen, rule, component), delta) in annotation_peaks {
        eprintln!(
            "unregistered-peak case=text_add_annotation screen={screen} rule={rule} component={component} delta={delta:?}"
        );
    }
    // Keep compact tables while exposing every omitted identity for the next run.
    let mut names = BTreeMap::<_, BTreeSet<_>>::new();
    for finding in &unexpected.findings {
        names
            .entry((&finding.case, &finding.screen, &finding.rule))
            .or_default()
            .insert(&finding.component);
    }
    for ((case, screen, rule), components) in names {
        eprintln!(
            "unregistered-components case={case} screen={screen} rule={rule} components={components:?}"
        );
    }
    unexpected
}

pub(super) fn finish(report: &Report, cases: &[&str]) {
    let unexpected = classify(report, cases, KNOWN, ALLOWED);
    assert!(unexpected.findings.is_empty(), "\n{}", unexpected.table());
}
