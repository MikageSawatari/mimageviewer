//! Exceptions must have a current witness; stale exceptions fail the suite.
use super::probe::{Finding, FindingKind, Report};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub(super) struct Limit {
    pub position: f32,
    pub size: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Exception {
    pub kind: FindingKind,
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

const fn annotation_hover(component: &'static str, position: f32, size: f32) -> Exception {
    Exception {
        kind: FindingKind::Compare,
        case: "text_add_annotation",
        rule: "2",
        component,
        screen: None,
        limit: Limit { position, size },
        amount: "メイン PC の出力 (af1ae8744 の代表 113 件): 赤 dh -2; 線太さの行 dy -2; 下のボタン dy -1; 窓 dh -1。両画面で同じ",
        operation: "hover Button:赤#0 (the selected color)",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "ui_text.rs:1933-1937 overrides the selected button's stroke after the default style compensated its hover stroke.",
    }
}

const fn animated_opening(
    case: &'static str,
    screen: &'static str,
    component: &'static str,
    size: f32,
) -> Exception {
    Exception {
        kind: FindingKind::Compare,
        case,
        rule: "animated-opening",
        component,
        screen: Some(screen),
        limit: Limit {
            position: 0.0,
            size,
        },
        amount: "w1.log: positive settled width difference, per screen/start",
        operation: "animated opening only",
        backlog: "§1.1277",
        opening_growth: None,
        reason: "§1.1277",
    }
}

// w8.log visible frames 1 -> 12. Fixed, animated-0 and animated-3 agree.
// The fractional values are also confirmed by the full-precision opening/idle deltas.
const DELETE_OPENINGS: &[(&str, &str, [f32; 4], &str)] = &[
    (
        "delete_confirm_many",
        "1600x900@1",
        [-41.0, -136.0, 0.0, 237.0],
        "w8.log: dx -41 dy -136 dw 0 dh +237",
    ),
    (
        "delete_confirm_many",
        "1093x614@1.5",
        [-41.3125, -134.65625, 0.0, 233.03125],
        "w8.log: dx -41.3125 dy -134.65625 dw 0 dh +233.03125",
    ),
    (
        "delete_confirm_many",
        "1920x1129@1",
        [-41.0, -137.0, 0.0, 237.0],
        "w8.log: dx -41 dy -137 dw 0 dh +237",
    ),
    (
        "delete_confirm_many_long",
        "1600x900@1",
        [-41.0, -139.0, 0.0, 242.0],
        "w8.log: dx -41 dy -139 dw 0 dh +242",
    ),
    (
        "delete_confirm_many_long",
        "1093x614@1.5",
        [-41.3125, -139.34375, 0.0, 243.03125],
        "w8.log: dx -41.3125 dy -139.34375 dw 0 dh +243.03125",
    ),
    (
        "delete_confirm_many_long",
        "1920x1129@1",
        [-41.0, -139.0, 0.0, 242.0],
        "w8.log: dx -41 dy -139 dw 0 dh +242",
    ),
];
const fn delete_opening(index: usize) -> Exception {
    let row = DELETE_OPENINGS[index];
    Exception {
        kind: FindingKind::Compare,
        case: row.0,
        rule: "opening",
        component: "window",
        screen: Some(row.1),
        limit: Limit {
            position: -row.2[1],
            size: row.2[3],
        },
        amount: row.3,
        operation: "open after a single confirmation, visible frames 1..12",
        backlog: "§1.1277",
        opening_growth: None,
        reason: "§1.1277: 1 件の確認の後に開くと、前の小さい大きさから伸びる。サブ PC2 の実機でも観測",
    }
}

// A screen=None limit is the larger absolute delta across the two screens.
pub(super) const KNOWN: &[Exception] = &[
    delete_opening(0),
    delete_opening(1),
    delete_opening(2),
    delete_opening(3),
    delete_opening(4),
    delete_opening(5),
    animated_opening(
        "agent_integration",
        "1600x900@1",
        "window width start=0",
        2.0,
    ),
    animated_opening(
        "agent_integration",
        "1600x900@1",
        "window width start=3",
        0.4688,
    ),
    animated_opening(
        "agent_integration",
        "1093x614@1.5",
        "window width start=0",
        0.1875,
    ),
    {
        let mut entry = annotation_hover("window height return from Button:赤#0", 0.0, 1.0);
        entry.rule = "settled-size";
        entry.amount = "all5.log: 両画面 dh +1.0";
        entry.operation = "pointer leaves Button:赤#0";
        entry
    },
    Exception {
        kind: FindingKind::Compare,
        case: "about",
        rule: "3-window-x",
        component: "window right edge",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 0.625,
            size: 0.0,
        },
        amount: "メイン PC の出力 (ce860fa01 の 429 件): 1093x614@1.5 [+0.625,0,0,0]、最初のフレーム 573、13 フレーム",
        operation: "click DirectML ライセンス 全文",
        backlog: "§1.1277",
        opening_growth: None,
        reason: "ライセンスの全文を開くと窓の右端が 698.4 から 699.0 へ広がり、閉じても戻らない。1600x900@1 では動かない。中身の幅が 1/1.5 の丸めで窓を押し広げる疑いだが、原因の行は未特定。窓の左右の端を見る決まりを足して見つかった。",
    },
    // pages.rs:12036-12043 uses a natural-width DragValue before the unit.
    // Percent uses one decimal (80.0), pixels zero (80); DragValue's text Button
    // (vendor/egui/src/widgets/drag_value.rs:524-529,611-625) becomes narrower.
    // The unbounded preferences branch and decimal switch originated in
    // 4b8fe1c07 (4.5.0, 2026-10-09); db47fecb95 extracted the shared helper.
    // The exact 1.03125 amount is witnessed by 355bc33b0, not an old-version run.
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_spread_mode",
        rule: "3",
        component: "ComboBox:幅 / 単位#0",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 1.03125,
            size: 0.0,
        },
        amount: "メイン PC の出力 (355bc33b0 の235件): both screens [-1.03125,0,0,0], first frame 366, 24 affected frames",
        operation: "select px / return ％",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "pages.rs:12036-12043 changes the preceding natural-width numeric field from 80.0 to 80; its text-sized DragValue Button shifts the separate unit combo. Layout introduced in 4b8fe1c07 (v4.5.0, 2026-10-09), extracted by db47fecb95.",
    },
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_spread_mode",
        rule: "3",
        component: "ComboBox:高さ / 単位#0",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 1.03125,
            size: 0.0,
        },
        amount: "メイン PC の出力 (355bc33b0 の235件): both screens [-1.03125,0,0,0], first frame 546, 24 affected frames",
        operation: "select px / return ％",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "pages.rs:12036-12043 changes the preceding natural-width numeric field from 80.0 to 80; its text-sized DragValue Button shifts the separate unit combo. Layout introduced in 4b8fe1c07 (v4.5.0, 2026-10-09), extracted by db47fecb95.",
    },
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_spread_mode_small",
        rule: "3",
        component: "ComboBox:幅 / 単位#0",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 1.03125,
            size: 0.0,
        },
        amount: "メイン PC の出力 (355bc33b0 の235件): both screens [-1.03125,0,0,0], first frame 366, 24 affected frames",
        operation: "select px / return ％",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "pages.rs:12036-12043 changes the preceding natural-width numeric field from 80.0 to 80; its text-sized DragValue Button shifts the separate unit combo. Layout introduced in 4b8fe1c07 (v4.5.0, 2026-10-09), extracted by db47fecb95.",
    },
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_spread_mode_small",
        rule: "3",
        component: "ComboBox:高さ / 単位#0",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 1.03125,
            size: 0.0,
        },
        amount: "メイン PC の出力 (355bc33b0 の235件): both screens [-1.03125,0,0,0], first frame 546, 24 affected frames",
        operation: "select px / return ％",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "pages.rs:12036-12043 changes the preceding natural-width numeric field from 80.0 to 80; its text-sized DragValue Button shifts the separate unit combo. Layout introduced in 4b8fe1c07 (v4.5.0, 2026-10-09), extracted by db47fecb95.",
    },
    // Hovering the selected palette button shrinks it by 2pt, so every later row and the window move.
    annotation_hover("window", 0.0, 1.0),
    annotation_hover("GenericContainer:#0", 0.0, 1.0),
    annotation_hover("GenericContainer:#1", 0.0, 1.0),
    annotation_hover("GenericContainer:#2", 0.0, 1.0),
    annotation_hover("GenericContainer:#5", 0.0, 1.0),
    annotation_hover("GenericContainer:#6", 0.0, 1.0),
    annotation_hover("Button:キャンセル#0", 1.0, 0.0),
    annotation_hover("Button:ピンク#0", 1.0, 0.0),
    annotation_hover("Button:太#0", 2.0, 0.0),
    annotation_hover("Button:極太#0", 2.0, 0.0),
    annotation_hover("Button:標準#0", 2.0, 0.0),
    annotation_hover("Button:橙#0", 1.0, 0.0),
    annotation_hover("Button:細#0", 2.0, 0.0),
    annotation_hover("Button:緑#0", 1.0, 0.0),
    annotation_hover("Button:赤#0", 0.0, 2.0),
    annotation_hover("Button:追加#0", 1.0, 0.0),
    annotation_hover("Button:青#0", 1.0, 0.0),
    annotation_hover("Button:黄#0", 1.0, 0.0),
    annotation_hover("ColorWell:Color#0", 2.0, 0.0),
    annotation_hover("GenericContainer:#10", 2.0, 0.0),
    annotation_hover("GenericContainer:#11", 2.0, 0.0),
    annotation_hover("GenericContainer:#12", 2.0, 0.0),
    annotation_hover("GenericContainer:#13", 1.0, 0.0),
    annotation_hover("GenericContainer:#14", 1.0, 0.0),
    annotation_hover("GenericContainer:#15", 1.0, 0.0),
    annotation_hover("GenericContainer:#16", 0.0, 1.0),
    annotation_hover("GenericContainer:#17", 0.0, 1.0),
    annotation_hover("GenericContainer:#9", 0.0, 2.0),
    annotation_hover("Label:(3.0 px)#0", 2.0, 0.0),
    annotation_hover("Label:カスタム:#0", 2.0, 0.0),
    annotation_hover("Label:線太さ#0", 2.0, 0.0),
    annotation_hover("Window:注釈を追加#0", 0.0, 1.0),
    // preferences/pages.rs:1240-1270: Single removes the first-column threshold label.
    Exception {
        kind: FindingKind::Compare,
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
    // export_batch.rs:448/474 adds the percent row; :372 wraps the note.
    Exception {
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Issue,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Issue,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Issue,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Issue,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Issue,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
        kind: FindingKind::Compare,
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
pub(super) const ALLOWED: &[Exception] = &[
    key_editor_movement("phase open keys"),
    key_editor_movement("phase close keys"),
    menu_heading(
        "operation_customize_target_menu",
        "1600x900@1",
        "Label:使う画面:#0",
    ),
    menu_heading(
        "operation_customize_target_menu",
        "1600x900@1",
        "GenericContainer:#5",
    ),
    menu_heading(
        "operation_customize_target_menu_small",
        "1093x614@1.5",
        "Label:使う画面:#0",
    ),
    menu_heading(
        "operation_customize_target_menu_small",
        "1093x614@1.5",
        "GenericContainer:#5",
    ),
];
const fn menu_heading(
    case: &'static str,
    screen: &'static str,
    component: &'static str,
) -> Exception {
    Exception {
        kind: FindingKind::Compare,
        case,
        rule: "menu checkbox",
        component,
        screen: Some(screen),
        limit: Limit {
            position: 0.0,
            size: 99.5,
        },
        amount: "見出しの文字の幅だけ (使う画面: → 使う画面を選んでください)",
        operation: "menu checkbox",
        backlog: "§1.1315 (設計 §21.8)",
        opening_growth: None,
        reason: "文字が変わる見出しは長いほうの幅をいつも予約している。変わるのは文字自体の幅だけで、見出しの位置とほかの部品の動きは許さない。",
    }
}
const fn key_editor_movement(operation: &'static str) -> Exception {
    Exception {
        kind: FindingKind::Compare,
        case: "operation_customize_key_edit",
        rule: "4",
        component: "キーを追加",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 214.0,
            size: 0.0,
        },
        amount: "§1.1315: キー追加中は枠が広がる分だけ上へ動く",
        operation,
        backlog: "§1.1315 (設計 §21.9)",
        opening_growth: None,
        reason: "キー追加中だけ一覧5行を残して編集枠を広げる。開く時の-214と閉じる時の+214だけを許し、復帰位置は実窓の高さ試験で別に比較する。",
    }
}

fn same_identity(e: &Exception, f: &Finding) -> bool {
    e.case == f.case
        && e.kind == f.kind
        && e.rule == f.rule
        && (e.component == "*" || e.component == f.component)
        && e.screen.is_none_or(|screen| screen == f.screen)
}

pub(super) fn matches(e: &Exception, f: &Finding) -> bool {
    // This design allowance belongs only to entering the expanded key editor.
    if e.case == "operation_customize_key_edit"
        && e.component == "キーを追加"
        && e.rule == "4"
        && f.operation != e.operation
    {
        return false;
    }
    same_identity(e, f)
        && within_limit(e, f)
        && (e.case != "operation_customize_key_edit"
            || e.component != "キーを追加"
            || (f.delta[0] == 0.0
                && f.delta[2] == 0.0
                && f.delta[3] == 0.0
                && f.delta[1]
                    == if e.operation == "phase open keys" {
                        -214.0
                    } else {
                        214.0
                    }))
}

pub(super) fn within_limit(e: &Exception, f: &Finding) -> bool {
    if e.rule == "opening" && e.component == "window" {
        if let Some(row) = DELETE_OPENINGS
            .iter()
            .find(|r| r.0 == e.case && Some(r.1) == e.screen)
        {
            // Keep independent bounds: a large height allowance must not allow width drift.
            return f.delta.iter().zip(row.2).all(|(actual, bound)| {
                actual.is_finite() && actual.abs() <= bound.abs() + super::probe::EPSILON
            });
        }
    }
    if f.rule == "animated-opening" {
        return f.delta[0] == 0.0
            && f.delta[1] == 0.0
            && f.delta[3] == 0.0
            && e.limit.size.is_finite()
            && e.limit.size >= 0.0
            && f.delta[2].is_finite()
            && f.delta[2] > 0.0
            && f.delta[2] <= e.limit.size + super::settled_size::SETTLED_SIZE_EPSILON;
    }
    let tolerance = if f.rule == "settled-size" {
        0.0
    } else {
        super::probe::EPSILON
    };
    let bound = |values: &[f32], limit: f32| {
        limit.is_finite()
            && limit >= 0.0
            && values
                .iter()
                .all(|value| value.is_finite() && value.abs() <= limit + tolerance)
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
                "{kind}: {} / {} / {} / finding_kind={:?} / screen={:?} / amount={} / limit={:?} / operation={} / backlog={} / {}",
                e.case,
                e.rule,
                e.component,
                e.kind,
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
    // The compact table shows only the first few parts. Print the signed peak per
    // axis for every remaining identity.
    let mut peaks = BTreeMap::<_, [f32; 4]>::new();
    for finding in &unexpected.findings {
        let peak = peaks
            .entry((
                &finding.case,
                &finding.screen,
                &finding.rule,
                &finding.component,
                finding.kind,
            ))
            .or_insert([0.0; 4]);
        for (previous, current) in peak.iter_mut().zip(finding.delta) {
            if !current.is_finite() || current.abs() > previous.abs() {
                *previous = current;
            }
        }
    }
    for ((case, screen, rule, component, kind), delta) in peaks {
        eprintln!(
            "unregistered-peak case={case} screen={screen} rule={rule} component={component} kind={kind:?} delta={delta:?}"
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
    // Opening audits own their scoped stale checks; ordinary interactions cannot witness these marks.
    let known: Vec<_> = KNOWN
        .iter()
        .filter(|e| e.rule != "animated-opening")
        .copied()
        .collect();
    let unexpected = classify(report, cases, &known, ALLOWED);
    assert!(unexpected.findings.is_empty(), "\n{}", unexpected.table());
}

pub(super) fn classify_openings(report: &Report, scopes: &[(&str, String, usize)]) -> Report {
    let known: Vec<_> = KNOWN
        .iter()
        .filter(|e| {
            e.rule == "animated-opening"
                && scopes.iter().any(|(case, screen, start)| {
                    e.case == *case
                        && e.screen == Some(screen.as_str())
                        && e.component == format!("window width start={start}")
                })
        })
        .copied()
        .collect();
    let cases: Vec<_> = scopes.iter().map(|(case, _, _)| *case).collect();
    classify(report, &cases, &known, &[])
}

#[test]
fn dialog_stability_selftest_delete_opening_limits_and_post_opening() {
    use super::egui::{Rect, pos2, vec2};
    use super::probe::Snapshot;
    let snapshot = |rect| Snapshot {
        rect: Some(rect),
        widgets: vec![],
        invisible: vec![],
        hidden: 0,
    };
    for row in DELETE_OPENINGS {
        let entry = KNOWN
            .iter()
            .find(|e| e.case == row.0 && e.screen == Some(row.1) && e.rule == "opening")
            .unwrap();
        let first = Rect::from_min_size(pos2(500.0, 400.0), vec2(534.0, 168.0));
        let after = |d: [f32; 4]| {
            Rect::from_min_size(
                first.min + vec2(d[0], d[1]),
                first.size() + vec2(d[2], d[3]),
            )
        };
        let mut exact = Report::default();
        exact.opening(
            row.0,
            row.1,
            &snapshot(first),
            &snapshot(after(row.2)),
            12,
            "open",
        );
        assert!(
            classify(&exact, &[row.0], &[*entry], &[])
                .findings
                .is_empty()
        );
        for axis in 0..4 {
            let mut excessive = row.2;
            excessive[axis] += if excessive[axis] < 0.0 { -1.0 } else { 1.0 };
            let mut report = Report::default();
            report.opening(
                row.0,
                row.1,
                &snapshot(first),
                &snapshot(after(excessive)),
                12,
                "open",
            );
            assert!(
                classify(&report, &[row.0], &[*entry], &[])
                    .findings
                    .iter()
                    .any(|f| f.rule == "opening"),
                "axis {axis}"
            );
        }
        let settled = after(row.2);
        for moved in [
            settled.translate(vec2(1.0, 0.0)),
            settled.translate(vec2(0.0, 1.0)),
            Rect::from_min_size(settled.min, settled.size() + vec2(1.0, 0.0)),
            Rect::from_min_size(settled.min, settled.size() + vec2(0.0, 1.0)),
        ] {
            let mut post = Report {
                findings: exact.findings.clone(),
            };
            post.stable(
                row.0,
                row.1,
                "1",
                &snapshot(settled),
                &snapshot(moved),
                13,
                "idle after opening",
            );
            let unexpected = classify(&post, &[row.0], &[*entry], &[]);
            assert!(unexpected.findings.iter().any(|f| f.rule == "1"));
        }
    }
}

#[test]
fn key_editor_expansion_allowance_is_limited_to_its_named_phase() {
    let e = &ALLOWED[0];
    let mut finding = Finding {
        kind: FindingKind::Compare,
        case: e.case.into(),
        screen: e.screen.unwrap().into(),
        rule: e.rule.into(),
        component: e.component.into(),
        delta: [0.0, -214.0, 0.0, 0.0],
        frame: 1,
        operation: e.operation.into(),
    };
    assert!(matches(e, &finding));
    finding.operation = "phase unrelated".into();
    assert!(!matches(e, &finding));
    finding.operation = e.operation.into();
    finding.component = "  OK  ".into();
    assert!(!matches(e, &finding));
}

#[test]
fn key_editor_close_allowance_requires_the_signed_inverse() {
    let e = &ALLOWED[1];
    let mut f = Finding {
        kind: FindingKind::Compare,
        case: e.case.into(),
        screen: e.screen.unwrap().into(),
        rule: e.rule.into(),
        component: e.component.into(),
        delta: [0.0, 214.0, 0.0, 0.0],
        frame: 1,
        operation: e.operation.into(),
    };
    assert!(matches(e, &f));
    f.delta[1] = -214.0;
    assert!(!matches(e, &f));
}
