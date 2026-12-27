//! Real App-frame preferences coverage. No draft is committed.
use super::*;
mod assignments;
mod backend;
mod children;
mod controls;
mod operation;
mod partition;
mod structured;
use crate::ui_dialogs::preferences::{PreferencesPage, PreferencesState};
use egui::accesskit::Role;
fn make(
    name: &'static str,
    reason: &'static str,
    area: fn() -> egui::Id,
    marker: &'static str,
    open: fn(&mut App, &egui::Context),
) -> Case {
    Case {
        exercise: None,
        watch_parent: false,
        expect_visible: None,
        declaration_errors: Vec::new(),
        origin: name,
        opening_group: name,
        screen_exceptions: Vec::new(),
        row_families: Vec::new(),
        visible_rows: None,
        combo_displays: Vec::new(),
        execution: None,
        name,
        reason: Some(reason),
        area,
        marker,
        open,
        ready: |_| true,
        choices: Vec::new(),
        phases: Vec::new(),
        before_frame: None,
        ordered_choices: false,
        position_checks: true,
        position_owner: None,
        position_budget: None,
        representative: None,
    }
}
fn preferences(app: &mut App, page: PreferencesPage) {
    // Draft-only pages never apply/save; keep their visible destination text deterministic.
    if page == PreferencesPage::Capture {
        app.settings.capture_output_dir = Some(display_path("captures"));
    }
    if page == PreferencesPage::ClipboardCapture {
        app.settings.clipboard_capture_output_dir = Some(display_path("clipboard"));
    }
    app.pref_state = Some(Box::new(PreferencesState::for_dialog_stability(
        &app.settings,
        page,
    )));
    app.open_preferences_page(page);
    if page == PreferencesPage::ClipboardCapture {
        if let Some(state) = app.pref_state.as_mut() {
            state.clipboard_capture_default_output_dir = Some(display_path("clipboard"));
        }
    }
}
fn leak(value: String) -> &'static str {
    Box::leak(value.into_boxed_str())
}
// Explicit source dependencies, not widget discovery: keep children enabled until
// their checks finish. The common harness preserves declaration order for these.
fn dependency_order(case: &mut Case, children: &[&str], parents: &[&str]) {
    case.ordered_choices = true;
    case.choices.sort_by_key(|choice| {
        if let Some(index) = children.iter().position(|label| *label == choice.text) {
            (0, index)
        } else if let Some(index) = parents.iter().position(|label| *label == choice.text) {
            (2, index)
        } else {
            (1, 0)
        }
    });
}
fn navigation() -> Vec<Choice> {
    let mut result = Vec::new();
    // preferences.rs::draw_tree can reach ExplorerIntegration and real SendTo discovery.
    // Destinations have their own cases; these controls must not leave the audited page.
    for label in [
        "全体設定",
        "起動と連携",
        "表示",
        "パフォーマンス",
        "ライブラリ",
        "ファイル処理",
        "動画・音声",
        "拡張と診断",
    ] {
        for prefix in ["", "\u{25b6} ", "\u{25bc} "] {
            result.push(Choice::skip(Role::Button, leak(format!("{prefix}{label}")), "draw_tree: safe destinations have separate cases; ExplorerIntegration queries real SendTo"));
        }
    }
    for label in PAGE_LABELS {
        result.push(Choice::skip(
            Role::Button,
            leak(format!("    {label}")),
            "preferences.rs::draw_tree: destination has its own case",
        ));
    }
    result
}

const PAGE_LABELS: &[&str] = &[
    "全体設定",
    "フォント",
    "起動時の動作",
    "外部ツール",
    "エクスプローラ連携",
    "サムネイル",
    "スライドショー",
    "キャプチャ保存",
    "クリップボード取り込み",
    "ブラウザ連携",
    "書き出しの焼き込み",
    "LUT",
    "通常メニュー",
    "右クリックメニュー",
    "並列読み込み",
    "先読み",
    "GPUメモリ",
    "AI バックエンド",
    "AI 説明文",
    "AI タグ付け",
    "3D 写真の追加モデル",
    "白黒漫画モデル",
    "AI 着色モデル",
    "キャッシュ",
    "フォルダ・ファイル",
    "製本",
    "同名ファイル",
    "表示するファイル種類",
    "EXIF表示",
    "閲覧表示",
    "履歴と復元",
    "Susie プラグイン",
    "RAW 現像",
    "検索インデックス",
    "タスクトレイ常駐",
    "レーティング",
    "更新確認",
    "動画",
    "VST3 プラグイン",
    "編集用追加ファイル",
    "操作のスクリプト",
    "開発者",
];
fn preferences_general(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::General);
}
fn preferences_general_case() -> Case {
    let mut case = make(
        "preferences_general",
        "preferences",
        || super::window("環境設定"),
        "全体設定",
        preferences_general,
    );
    case.choices = navigation();
    // preferences/pages.rs:277: uncommitted draft only.
    {
        let mut choice = Choice::skip(
            Role::RadioButton,
            "システムに合わせる (Windows のアプリ用色に追従)",
            "pages.rs:277: theme affects all widgets; fixed Light fixture",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:282: uncommitted draft only.
    {
        let mut choice = Choice::skip(
            Role::RadioButton,
            "ライト (サムネイル白基調)",
            "pages.rs:282: Light remains fixed for stable measurements",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:287: uncommitted draft only.
    {
        let mut choice = Choice::skip(
            Role::RadioButton,
            "ダーク (全体暗色)",
            "pages.rs:287: Light remains fixed for stable measurements",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:383: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "フル機能ウィンドウ（編集機能あり）");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:400: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "開いたとき、ページ一覧を表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:405: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::RadioButton,
            "開いたとき、ページを表示（1 ページ目・続きはライブラリ・履歴と復元から設定可能）",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:416: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "動画・音声は別ウィンドウで再生");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:431: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "複数ウィンドウ（編集機能なし）");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:43: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "環境設定を開き直したときに前回の位置を復元する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:248: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "画像のみのフォルダは、PDF/ZIP のように本として扱う",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:297: enum label, draft only.
    case.choices.push(Choice::click(Role::RadioButton, "標準"));
    // preferences/pages.rs:302: enum label, draft only.
    case.choices.push(Choice::click(Role::RadioButton, "強め"));
    // preferences/pages.rs:63: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "短い");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:63: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "標準");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:63: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "長い");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::General));
    case
}
fn preferences_font(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Font);
}
fn preferences_font_case() -> Case {
    let mut case = make(
        "preferences_font",
        "preferences",
        || super::window("環境設定"),
        "フォント",
        preferences_font,
    );
    case.choices = navigation();
    case.choices.push(Choice::skip(
        Role::ComboBox,
        "フォント:",
        "pages.rs:636 queues OS font raster preview; default-only catalog has no alternative",
    ));
    case.choices
        .extend(controls::for_page(PreferencesPage::Font));
    case
}
fn preferences_startup(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Startup);
}
fn preferences_startup_case() -> Case {
    let mut case = make(
        "preferences_startup",
        "preferences",
        || super::window("環境設定"),
        "起動時の動作",
        preferences_startup,
    );
    case.choices = navigation();
    // preferences/pages.rs:747: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "前回のカーソル位置を復元する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:717: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "前回終了した場所"));
    // preferences/pages.rs:722: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "デスクトップ"));
    // preferences/pages.rs:727: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "ドライブ一覧"));
    // preferences/pages.rs:732: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "閲覧履歴"));
    // preferences/pages.rs:737: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "指定フォルダ"));
    // preferences/pages.rs:814: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "前回終了時の状態"));
    // preferences/pages.rs:819: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "通常ウィンドウ"));
    // preferences/pages.rs:824: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "最大化"));
    case.choices
        .extend(controls::for_page(PreferencesPage::Startup));
    case
}
fn preferences_external_tools(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::ExternalTools);
}
fn preferences_external_tools_case() -> Case {
    let mut case = make(
        "preferences_external_tools",
        "preferences",
        || super::window("環境設定"),
        "外部ツール",
        preferences_external_tools,
    );
    case.choices = navigation();
    // preferences/pages.rs:1081: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "コンソール窓を表示する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1315: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "一時ファイルを残す");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::ExternalTools));
    case
}
fn preferences_thumbnail(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Thumbnail);
}
fn preferences_thumbnail_case() -> Case {
    let mut case = make(
        "preferences_thumbnail",
        "preferences",
        || super::window("環境設定"),
        "サムネイル",
        preferences_thumbnail,
    );
    case.choices = navigation();
    // preferences/pages.rs:1695: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "サムネイルに種類アイコンを表示する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1711: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "実フォルダ");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1712: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "書庫 (ZIP・RAR など)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1713: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "PDF・EPUB");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1720: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "つながった表紙から表表紙を自動で切り出す (書庫・PDF の本)",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1728: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "右綴じ");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1733: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "左綴じ");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1739: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "画像フォルダの本も対象にする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1748: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "画像のファイル名を表示する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1774: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ファイル名の表示幅を優先する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1807: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "★3 と ★2 の間（既定）");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1812: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "すべての評価より下");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1902: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "アイドル時にキャッシュ由来のサムネイルを高画質化する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1932: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "選択済み項目をもう一度クリックすると開く");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1944: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "カーソル移動をループする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1997: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ファイル名");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1998: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "画像解像度");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1999: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "長さ");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2000: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "種類");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2001: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ページ数");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2002: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "サイズ");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2003: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "更新日時");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2004: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "作成日時");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2005: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "動画解像度");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2006: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "コーデック");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2007: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "親フォルダ名");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2008: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "場所");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2009: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "閲覧履歴: 最終閲覧");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2013: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "閲覧履歴: 閲覧位置");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2174: uncommitted draft only.
    {
        let mut choice =
            Choice::click(Role::CheckBox, "同名の画像をサムネイルに使う（動画・音声）");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2111: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "動画のサムネイルにマウスを乗せると、音声なしで再生する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2214: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "動画・音声の長さをサムネイルに表示する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2223: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "本のページ数をサムネイルに表示する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2075: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "本・動画・音声のサムネイルに前回の位置を表示",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11987: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "サムネイルの余白部分のダブルクリックで親フォルダへ移動",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2039: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "お気に入りごとに表示状態を記憶する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1918: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("選択方式:", &["チェック方式", "エクスプローラー方式"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1954: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "表示方法:",
            &["ツールチップ", "下部情報バー", "両方", "非表示"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1972: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "詳細表示時の下部情報バー:",
            &["一覧と同じ設定", "専用の設定", "表示しない"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2091: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("表示:", &["再生アイコン", "左下バッジ", "なし"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2195: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("表示:", &["音楽アイコン", "左下バッジ", "なし"]);
        choice.occurrence = 1;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Thumbnail));
    // pages.rs:1724: crop binding/folder controls require auto-crop enabled.
    dependency_order(
        &mut case,
        &["右綴じ", "左綴じ", "画像フォルダの本も対象にする"],
        &["つながった表紙から表表紙を自動で切り出す (書庫・PDF の本)"],
    );
    case
}
fn preferences_slideshow(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Slideshow);
}
fn preferences_slideshow_case() -> Case {
    let mut case = make(
        "preferences_slideshow",
        "preferences",
        || super::window("環境設定"),
        "スライドショー",
        preferences_slideshow,
    );
    case.choices = navigation();
    // preferences/pages.rs:2255: slideshow/order enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "一覧順"));
    // preferences/pages.rs:2258: slideshow/order enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "ランダム"));
    // preferences/pages.rs:2320: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "フォルダ内でループ"));
    // preferences/pages.rs:2325: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "次のフォルダへ進む"));
    // preferences/pages.rs:2330: enum label, draft only.
    case.choices
        .push(Choice::click(Role::RadioButton, "最後で停止"));
    case.choices
        .extend(controls::for_page(PreferencesPage::Slideshow));
    case
}
fn preferences_capture(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Capture);
}
fn preferences_capture_case() -> Case {
    let mut case = make(
        "preferences_capture",
        "preferences",
        || super::window("環境設定"),
        "キャプチャ保存",
        preferences_capture,
    );
    case.choices = navigation();
    // preferences/pages.rs:2626: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("保存形式", &["PNG", "JPEG 95", "JPEG 85", "JPEG 75"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Capture));
    case
}
fn preferences_clipboard_capture(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::ClipboardCapture);
}
fn preferences_clipboard_capture_case() -> Case {
    let mut case = make(
        "preferences_clipboard_capture",
        "preferences",
        || super::window("環境設定"),
        "クリップボード取り込み",
        preferences_clipboard_capture,
    );
    case.choices = navigation();
    // preferences/pages.rs:2473: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "画像がコピーされたら自動で保存する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:2479: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "ページ (HTML) がコピーされたら、含まれる画像を選んで保存できるようにする",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::ClipboardCapture));
    case
}
fn preferences_browser_integration(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::BrowserIntegration);
}
fn preferences_browser_integration_case() -> Case {
    let mut case = make(
        "preferences_browser_integration",
        "preferences",
        || super::window("環境設定"),
        "ブラウザ連携",
        preferences_browser_integration,
    );
    case.choices = navigation();
    case.choices.push(Choice::skip(
        Role::CheckBox,
        "ブラウザ連携を使う",
        "browser_integration.rs:61 emits Apply to change real browser registration",
    ));
    case.choices
        .extend(controls::for_page(PreferencesPage::BrowserIntegration));
    case
}
fn preferences_bake_stage(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::BakeStage);
}
fn preferences_bake_stage_case() -> Case {
    let mut case = make(
        "preferences_bake_stage",
        "preferences",
        || super::window("環境設定"),
        "書き出しの焼き込み",
        preferences_bake_stage,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::BakeStage));
    case
}
fn preferences_creative_lut(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::CreativeLut);
}
fn preferences_creative_lut_case() -> Case {
    let mut case = make(
        "preferences_creative_lut",
        "preferences",
        || super::window("環境設定"),
        "LUT",
        preferences_creative_lut,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::CreativeLut));
    case
}
fn preferences_menu_layout(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::MenuLayout);
}
fn preferences_menu_layout_case() -> Case {
    let mut case = make(
        "preferences_menu_layout",
        "preferences",
        || super::window("環境設定"),
        "通常メニュー",
        preferences_menu_layout,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::MenuLayout));
    case
}
fn preferences_context_menu_layout(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::ContextMenuLayout);
}
fn preferences_context_menu_layout_case() -> Case {
    let mut case = make(
        "preferences_context_menu_layout",
        "preferences",
        || super::window("環境設定"),
        "右クリックメニュー",
        preferences_context_menu_layout,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::ContextMenuLayout));
    case.ordered_choices = true;
    case
}
fn preferences_parallelism(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Parallelism);
}
fn preferences_parallelism_case() -> Case {
    let mut case = make(
        "preferences_parallelism",
        "preferences",
        || super::window("環境設定"),
        "並列読み込み",
        preferences_parallelism,
    );
    case.choices = navigation();
    // preferences/pages.rs:7980: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "手動");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:8051: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "少なめ (1 スレッド、既定)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:8051: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "多め (最大 4 スレッド)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:8051: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "解析しない");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Parallelism));
    case
}
fn preferences_prefetch(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Prefetch);
}
fn preferences_prefetch_case() -> Case {
    let mut case = make(
        "preferences_prefetch",
        "preferences",
        || super::window("環境設定"),
        "先読み",
        preferences_prefetch,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::Prefetch));
    case
}
fn preferences_gpu_memory(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::GpuMemory);
}
fn preferences_gpu_memory_case() -> Case {
    let mut case = make(
        "preferences_gpu_memory",
        "preferences",
        || super::window("環境設定"),
        "GPUメモリ",
        preferences_gpu_memory,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::GpuMemory));
    case
}
fn preferences_ai_backend(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::AiBackend);
}
fn preferences_ai_backend_case() -> Case {
    let mut case = make(
        "preferences_ai_backend",
        "preferences",
        || super::window("環境設定"),
        "AI バックエンド",
        preferences_ai_backend,
    );
    case.choices = navigation();
    // preferences/pages.rs:8961: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "DirectML (デフォルト)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::AiBackend));
    case
}
fn preferences_ai_caption(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::AiCaption);
}
fn preferences_ai_caption_case() -> Case {
    let mut case = make(
        "preferences_ai_caption",
        "preferences",
        || super::window("環境設定"),
        "AI 説明文",
        preferences_ai_caption,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::AiCaption));
    case
}
fn preferences_ai_tagging(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::AiTagging);
}
fn preferences_ai_tagging_case() -> Case {
    let mut case = make(
        "preferences_ai_tagging",
        "preferences",
        || super::window("環境設定"),
        "AI タグ付け",
        preferences_ai_tagging,
    );
    case.choices = navigation();
    // preferences/pages.rs:9127: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "日本語名");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9132: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "英語");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9137: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "両方 (日本語名と、ツールチップに英語)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::AiTagging));
    case
}
fn preferences_depth_addon(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::DepthAddon);
}
fn preferences_depth_addon_case() -> Case {
    let mut case = make(
        "preferences_depth_addon",
        "preferences",
        || super::window("環境設定"),
        "3D 写真の追加モデル",
        preferences_depth_addon,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::DepthAddon));
    case
}
fn preferences_manga_addon(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::MangaAddon);
}
fn preferences_manga_addon_case() -> Case {
    let mut case = make(
        "preferences_manga_addon",
        "preferences",
        || super::window("環境設定"),
        "白黒漫画モデル",
        preferences_manga_addon,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::MangaAddon));
    case
}
fn preferences_sana_colorize_addon(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::SanaColorizeAddon);
}
fn preferences_sana_colorize_addon_case() -> Case {
    let mut case = make(
        "preferences_sana_colorize_addon",
        "preferences",
        || super::window("環境設定"),
        "AI 着色モデル",
        preferences_sana_colorize_addon,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::SanaColorizeAddon));
    case
}
fn preferences_cache(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Cache);
}
fn preferences_cache_case() -> Case {
    let mut case = make(
        "preferences_cache",
        "preferences",
        || super::window("環境設定"),
        "キャッシュ",
        preferences_cache,
    );
    case.choices = navigation();
    // preferences/pages.rs:9490: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "既存 .webp は常にキャッシュ (処理が重いため推奨)",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9494: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "PDF ページは常にキャッシュ (処理が重いため推奨)",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9498: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "ZIP 内画像は常にキャッシュ (処理が重いため推奨)",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9513: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "編集結果をサムネイル一覧に保持する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9618: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "容量上限を有効にする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9421: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "Off（生成しない）");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9421: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "Auto（自動判定・推奨）");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9421: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "Always（常に生成）");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9598: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "確認してから変換する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9598: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "確認せず変換する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9598: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "無視する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Cache));
    case
}
fn preferences_folder(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Folder);
}
fn preferences_folder_case() -> Case {
    let mut case = make(
        "preferences_folder",
        "preferences",
        || super::window("環境設定"),
        "フォルダ・ファイル",
        preferences_folder,
    );
    case.choices = navigation();
    // preferences/pages.rs:11077: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "隠しファイル・フォルダを表示する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11148: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "フォルダに入り直したとき、前回のカーソル位置を復元する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11164: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "コピー・移動したファイルの編集内容を復元するか確認する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11192: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "フォルダに補正・マスク設定のバックアップを保存する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11200: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "フォルダにタグのバックアップを保存する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11227: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "分類ルールをスクリプト (カスタム) で行う");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10952: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "場所▼と Remote の「場所」に整理先を表示する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:1661: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ごみ箱へ移すときは削除前の確認を省略する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11042: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("表示する枚数", &["1 枚", "最大 4 枚"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Folder));
    case
}
fn preferences_book(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Book);
}
fn preferences_book_case() -> Case {
    let mut case = make(
        "preferences_book",
        "preferences",
        || super::window("環境設定"),
        "製本",
        preferences_book,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::Book));
    case
}
fn preferences_duplicate_files(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::DuplicateFiles);
}
fn preferences_duplicate_files_case() -> Case {
    let mut case = make(
        "preferences_duplicate_files",
        "preferences",
        || super::window("環境設定"),
        "同名ファイル",
        preferences_duplicate_files,
    );
    case.choices = navigation();
    // preferences/pages.rs:11379: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "同名の ZIP/CBZ と RAR/7z/LZH がある場合、ZIP/CBZ だけ表示",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11386: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "同名の EPUB と PDF がある場合、PDF だけ表示",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11394: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "同名の動画・音声がある画像を省略");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11402: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "同名の画像が複数拡張子で存在する場合、優先度で選択",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11488: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "本を表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11489: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "フォルダを表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11490: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "両方表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::DuplicateFiles));
    case
}
fn preferences_file_type_visibility(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::FileTypeVisibility);
}
fn preferences_file_type_visibility_case() -> Case {
    let mut case = make(
        "preferences_file_type_visibility",
        "preferences",
        || super::window("環境設定"),
        "表示するファイル種類",
        preferences_file_type_visibility,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::FileTypeVisibility));
    case
}
fn preferences_exif_display(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::ExifDisplay);
}
fn preferences_exif_display_case() -> Case {
    let mut case = make(
        "preferences_exif_display",
        "preferences",
        || super::window("環境設定"),
        "EXIF表示",
        preferences_exif_display,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::ExifDisplay));
    case
}
fn preferences_spread_mode(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::SpreadMode);
}
fn preferences_spread_mode_case() -> Case {
    let mut case = make(
        "preferences_spread_mode",
        "preferences",
        || super::window("環境設定"),
        "閲覧表示",
        preferences_spread_mode,
    );
    case.choices = navigation();
    // preferences/pages.rs:12487: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "先頭 / 末尾の案内を表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12493: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "処理状況を表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12499: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "先読み状況を表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12558: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "PDF / EPUB の右開き指定に従う");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12565: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "見開きの調整を本ごとに記憶する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12594: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "表紙の次のページを単独で表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12598: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "最終ページを単独で表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12650: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "拡大しない");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12654: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "縮小しない");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12690: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "下部ページシークバーを固定表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12826: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "上部情報バーを固定表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12847: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ページ番号を常時表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12855: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "メインに戻ったらフルスクリーンへ復帰");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13482: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "止まる");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13485: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "反対側の端へ移る (ループ)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13492: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "末尾から次のフォルダ・本へ進む");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13499: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::RadioButton,
            "先頭から前、末尾から次のフォルダ・本へ移る",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12199: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "通常フォルダにも既定のページ構成を使う");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13692: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "末尾に表紙を添える");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13697: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "自動余白カットを標準で有効にする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13707: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ページめくりアニメーション");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13712: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "めくる");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13717: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "スライド");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:14245: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "見開き先頭の単ページを片側に配置");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:14253: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "見開き末尾の単ページを片側に配置");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11910: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ページシークバーにサムネイル列を表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11917: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "サムネイル列を固定表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12330: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ページ内のスクロールを滑らかに動かす");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12335: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "閲覧時のドラッグ移動を画像の端までに制限する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12356: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "列 / 段を替えるときは別の移動量にする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12423: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("左右パネルの表示", &["通常ホバー", "クリック表示"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12534: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "デフォルトのページ構成",
            &[
                "1ページ表示",
                "見開き 左→右",
                "見開き 左→右（表紙あり）",
                "見開き 右→左",
                "見開き 右→左（表紙あり）",
                "横長分割 左→右",
                "横長分割 右→左",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12608: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("デフォルトの連結方式", &["ページ単位", "縦連結", "横連結"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12622: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("横連結の方向", &["左→右", "右→左"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12639: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "ズーム/フィット",
            &[
                "ページ全体",
                "横幅フィット",
                "縦幅フィット",
                "100%原寸",
                "指定サイズ",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12676: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("元画像範囲の長辺", &["2048px", "4096px", "制限なし"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12706: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "マウスオーバーのサムネイル",
            &[
                "常に表示する",
                "サムネイルストリップ表示中は表示しない",
                "常に表示しない",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12725: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "サムネイル列表示中の通常シークバー",
            &["表示する", "表示しない"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12740: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "ページシークバーの方向",
            &["読み方向に合わせる", "常に左→右"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12760: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "シークバー横のページ数の位置",
            &["シークバーの方向に合わせる", "右に固定", "左に固定"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12776: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "カーソルキー左右の方向",
            &[
                "ページ表示 / 読み方向に合わせる",
                "シークバー方向に合わせる",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12886: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("ページジャンプ量", &["全体の割合", "固定ページ数"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:13008: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "投影方式",
            &["透視投影", "立体射影", "等距離射影", "等立体角射影"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12389: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "上部バーの名前表示",
            &[
                "フルパス",
                "ファイル名のみ",
                "ウィンドウ表示ではファイル名のみ",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12254: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("ページ切替後の表示位置", &["中央", "読み始め"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11926: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("サムネイル列の高さ", &["最大", "大", "中", "小", "最小"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11849: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "シーク位置プレビューの大きさ",
            &["最大", "大", "中", "小", "最小"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12272: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("上下キー", &["ページ送り", "ページ内スクロール"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12282: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "通常のホイール",
            &[
                "ページ送り",
                "ページ内スクロール",
                "スクロール＋ページ送り",
                "ズーム",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12304: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "ホイールでの拡大・縮小の刻み",
            &[
                "標準（約 14%）",
                "5%",
                "10%",
                "20%",
                "30%",
                "50%",
                "100%（2 倍）",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:12319: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("N 字スクロールの順序", &["縦優先 (N 字)", "横優先 (Z 字)"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::SpreadMode));
    // pages.rs:12169/11923: unit/height controls become disabled after their gates.
    dependency_order(
        &mut case,
        &["幅 / 単位", "高さ / 単位", "サムネイル列の高さ"],
        &[
            "幅を指定する",
            "高さを指定する",
            "ページシークバーにサムネイル列を表示",
        ],
    );
    case
}
fn preferences_playback_resume(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::PlaybackResume);
}
fn preferences_playback_resume_case() -> Case {
    let mut case = make(
        "preferences_playback_resume",
        "preferences",
        || super::window("環境設定"),
        "履歴と復元",
        preferences_playback_resume,
    );
    case.choices = navigation();
    // preferences/pages.rs:14447: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "手動で開いた本・動画・音声を閲覧履歴に記録する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:14490: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "検索欄の入力履歴を保存する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::PlaybackResume));
    case
}
fn preferences_susie_plugins(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::SusiePlugins);
}
fn preferences_susie_plugins_case() -> Case {
    let mut case = make(
        "preferences_susie_plugins",
        "preferences",
        || super::window("環境設定"),
        "Susie プラグイン",
        preferences_susie_plugins,
    );
    case.choices = navigation();
    // preferences/pages.rs:14519: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "Susie 画像プラグインを有効にする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:14534: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "プラグインを並列実行する (推奨: ON)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::SusiePlugins));
    // pages.rs:14532: the parallel draft flag requires susie_enabled.
    dependency_order(
        &mut case,
        &["プラグインを並列実行する (推奨: ON)"],
        &["Susie 画像プラグインを有効にする"],
    );
    case
}
fn preferences_raw_develop(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::RawDevelop);
}
fn preferences_raw_develop_case() -> Case {
    let mut case = make(
        "preferences_raw_develop",
        "preferences",
        || super::window("環境設定"),
        "RAW 現像",
        preferences_raw_develop,
    );
    case.choices = navigation();
    // ui_raw.rs:51: draft brightness only.
    case.choices.extend([
        Choice::click(Role::Button, "プレビューに合わせる"),
        Choice::click(Role::Button, "補正しない"),
    ]);
    case.choices
        .extend(controls::for_page(PreferencesPage::RawDevelop));
    case
}
fn preferences_indexer_speed(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::IndexerSpeed);
}
fn preferences_indexer_speed_case() -> Case {
    let mut case = make(
        "preferences_indexer_speed",
        "preferences",
        || super::window("環境設定"),
        "検索インデックス",
        preferences_indexer_speed,
    );
    case.choices = navigation();
    // preferences/pages.rs:9701: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "Low (1 permit, UI 優先, 既定)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9701: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "Medium (2 permits)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9701: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::click(Role::RadioButton, "High (4 permits, NVMe 向け)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::IndexerSpeed));
    case
}
fn preferences_tray_residency(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::TrayResidency);
}
fn preferences_tray_residency_case() -> Case {
    let mut case = make(
        "preferences_tray_residency",
        "preferences",
        || super::window("環境設定"),
        "タスクトレイ常駐",
        preferences_tray_residency,
    );
    case.choices = navigation();
    // preferences/pages.rs:9738: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "アプリを閉じる代わりに、タスクトレイに常駐する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9757: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "常駐中はインデックス更新を一時停止する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::TrayResidency));
    case
}
fn preferences_rating(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Rating);
}
fn preferences_rating_case() -> Case {
    let mut case = make(
        "preferences_rating",
        "preferences",
        || super::window("環境設定"),
        "レーティング",
        preferences_rating,
    );
    case.choices = navigation();
    // preferences/pages.rs:9804: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "レーティングを XMP にも書き込む");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Rating));
    case
}
fn preferences_update_check(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::UpdateCheck);
}
fn preferences_update_check_case() -> Case {
    let mut case = make(
        "preferences_update_check",
        "preferences",
        || super::window("環境設定"),
        "更新確認",
        preferences_update_check,
    );
    case.choices = navigation();
    // preferences/pages.rs:9854: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "新バージョンを自動的に確認する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::UpdateCheck));
    case
}
fn preferences_video(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Video);
}
fn preferences_video_case() -> Case {
    let mut case = make(
        "preferences_video",
        "preferences",
        || super::window("環境設定"),
        "動画",
        preferences_video,
    );
    case.choices = navigation();
    // preferences/pages.rs:9985: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "ハードウェアデコードを有効にする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10112: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "起動直後はミュートで開始");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10262: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "リモート端末への動画配信を有効にする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9906: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "上部情報バーを固定表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9911: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "下部シークバーを固定表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9920: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "シークストリップを固定表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9963: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "動画・音楽の画面のクリックで再生 / 一時停止する",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:5765: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "再生時間を小数点以下 3 桁まで表示する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10395: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "mIV Sound に渡す前に 0dB を超える音を抑える",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10408: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "起動後の最初の動画再生で音響調整の窓を自動で開く",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10421: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "音響調整の窓をタスクバーに表示する");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10434: uncommitted draft only.
    {
        let mut choice = Choice::click(
            Role::CheckBox,
            "メインウィンドウを最小化しても音響調整の窓を表示したままにする",
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10002: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo("デインターレース", &["自動", "常に有効", "無効"]);
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10063: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "ループ再生:",
            &[
                "ループしない",
                "全体ループ",
                "チャプターループ",
                "ブックマークループ",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9929: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "マウスオーバーのサムネイル",
            &[
                "常に表示する",
                "サムネイルストリップ表示中は表示しない",
                "常に表示しない",
            ],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:9945: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "サムネイルストリップ表示中の通常シークバー",
            &["表示する", "表示しない"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:11787: explicit enum alternatives, draft only.
    {
        let mut choice = Choice::combo(
            "シーク位置プレビューの大きさ",
            &["最大", "大", "中", "小", "最小"],
        );
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Video));
    // audio_output.rs:145/222: keep exclusive mode after both radio samples so
    // the sample-rate combo still exists when the harness restores combo values.
    dependency_order(
        &mut case,
        &["サンプルレート:"],
        &["Windows の共有", "WASAPI 排他"],
    );
    case
}
fn preferences_vst3(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Vst3);
}
fn preferences_vst3_case() -> Case {
    let mut case = make(
        "preferences_vst3",
        "preferences",
        || super::window("環境設定"),
        "VST3 プラグイン",
        preferences_vst3,
    );
    case.choices = navigation();
    // preferences/pages.rs:10563: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "VST3 プラグイン処理を有効にする");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    // preferences/pages.rs:10853: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "音声入力なしのプラグインも表示");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Vst3));
    case
}
fn preferences_editing_addon(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::EditingAddon);
}
fn preferences_editing_addon_case() -> Case {
    let mut case = make(
        "preferences_editing_addon",
        "preferences",
        || super::window("環境設定"),
        "編集用追加ファイル",
        preferences_editing_addon,
    );
    case.choices = navigation();
    case.choices
        .extend(controls::for_page(PreferencesPage::EditingAddon));
    case
}
fn preferences_operation_script(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::OperationScript);
}
fn preferences_operation_script_case() -> Case {
    let mut case = make(
        "preferences_operation_script",
        "preferences",
        || super::window("環境設定"),
        "操作のスクリプト",
        preferences_operation_script,
    );
    case.choices = navigation();
    // operation_script.rs:53: consent preseeded; checkbox only changes draft.
    case.choices
        .push(Choice::click(Role::CheckBox, "操作のスクリプトを使う"));
    case.choices
        .extend(controls::for_page(PreferencesPage::OperationScript));
    case
}
fn preferences_developer(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::Developer);
}
fn preferences_developer_case() -> Case {
    let mut case = make(
        "preferences_developer",
        "preferences",
        || super::window("環境設定"),
        "開発者",
        preferences_developer,
    );
    case.choices = navigation();
    // preferences/pages.rs:14695: uncommitted draft only.
    {
        let mut choice = Choice::click(Role::CheckBox, "性能ログを記録する (次回起動から有効)");
        choice.occurrence = 0;
        case.choices.push(choice);
    }
    case.choices
        .extend(controls::for_page(PreferencesPage::Developer));
    case
}
pub(super) fn cases() -> Vec<Case> {
    let mut result = vec![
        preferences_general_case(),
        preferences_font_case(),
        preferences_startup_case(),
        preferences_external_tools_case(),
        preferences_thumbnail_case(),
        preferences_slideshow_case(),
        preferences_capture_case(),
        preferences_clipboard_capture_case(),
        preferences_browser_integration_case(),
        preferences_bake_stage_case(),
        preferences_creative_lut_case(),
        preferences_menu_layout_case(),
        preferences_context_menu_layout_case(),
        preferences_parallelism_case(),
        preferences_prefetch_case(),
        preferences_gpu_memory_case(),
        preferences_ai_backend_case(),
        preferences_ai_caption_case(),
        preferences_ai_tagging_case(),
        preferences_depth_addon_case(),
        preferences_manga_addon_case(),
        preferences_sana_colorize_addon_case(),
        preferences_cache_case(),
        preferences_folder_case(),
        preferences_book_case(),
        preferences_duplicate_files_case(),
        preferences_file_type_visibility_case(),
        preferences_exif_display_case(),
        preferences_spread_mode_case(),
        preferences_playback_resume_case(),
        preferences_susie_plugins_case(),
        preferences_raw_develop_case(),
        preferences_indexer_speed_case(),
        preferences_tray_residency_case(),
        preferences_rating_case(),
        preferences_update_check_case(),
        preferences_video_case(),
        preferences_vst3_case(),
        preferences_editing_addon_case(),
        preferences_operation_script_case(),
        preferences_developer_case(),
    ];
    result.extend(children::cases());
    result.extend(operation::cases());
    result.extend(structured::cases());
    result.extend(structured::separator_cases());
    result.push(structured::scenario_case());
    result.push(structured::expansion_case());
    result.extend(backend::cases());
    result.extend(assignments::cases());
    // Source-audited menu dependencies apply to these nine cases only. Keep
    // the common Case factory and EXIF/context fixture ordering independent.
    for case in &mut result {
        if matches!(
            case.name,
            "preferences_menu_layout"
                | "preferences_menu_favorites"
                | "preferences_menu_smart"
                | "preferences_menu_books"
                | "preferences_menu_collections"
                | "preferences_menu_tags"
                | "preferences_menu_tools"
                | "preferences_menu_settings"
                | "preferences_menu_help"
        ) {
            structured::order_menu_choices(case);
        }
    }
    let mut result = partition::cases(result);
    for case in &mut result {
        if case.name == "preferences_spread_mode_part2" {
            // pages.rs:14242 disables both singleton controls once animation
            // is enabled. Apply this order after partitioning so owners stay
            // unchanged; styles become newly enabled after the final gate.
            dependency_order(
                case,
                &[
                    "見開き先頭の単ページを片側に配置",
                    "見開き末尾の単ページを片側に配置",
                ],
                &["ページめくりアニメーション"],
            );
        }
    }
    result
}
pub(super) const PAGE_COVERAGE: &[(&str, &str)] = &[
    ("General", "preferences_general"),
    ("Font", "preferences_font"),
    ("Startup", "preferences_startup"),
    ("ExternalTools", "preferences_external_tools"),
    ("Thumbnail", "preferences_thumbnail"),
    ("Slideshow", "preferences_slideshow"),
    ("Capture", "preferences_capture"),
    ("ClipboardCapture", "preferences_clipboard_capture"),
    ("BrowserIntegration", "preferences_browser_integration"),
    ("BakeStage", "preferences_bake_stage"),
    ("CreativeLut", "preferences_creative_lut"),
    ("MenuLayout", "preferences_menu_layout"),
    ("ContextMenuLayout", "preferences_context_menu_layout"),
    ("Parallelism", "preferences_parallelism"),
    ("Prefetch", "preferences_prefetch"),
    ("GpuMemory", "preferences_gpu_memory"),
    ("AiBackend", "preferences_ai_backend"),
    ("AiCaption", "preferences_ai_caption"),
    ("AiTagging", "preferences_ai_tagging"),
    ("DepthAddon", "preferences_depth_addon"),
    ("MangaAddon", "preferences_manga_addon"),
    ("SanaColorizeAddon", "preferences_sana_colorize_addon"),
    ("Cache", "preferences_cache"),
    ("Folder", "preferences_folder"),
    ("Book", "preferences_book"),
    ("DuplicateFiles", "preferences_duplicate_files"),
    ("FileTypeVisibility", "preferences_file_type_visibility"),
    ("ExifDisplay", "preferences_exif_display"),
    ("SpreadMode", "preferences_spread_mode"),
    ("PlaybackResume", "preferences_playback_resume"),
    ("SusiePlugins", "preferences_susie_plugins"),
    ("RawDevelop", "preferences_raw_develop"),
    ("IndexerSpeed", "preferences_indexer_speed"),
    ("TrayResidency", "preferences_tray_residency"),
    ("Rating", "preferences_rating"),
    ("UpdateCheck", "preferences_update_check"),
    ("Video", "preferences_video"),
    ("Vst3", "preferences_vst3"),
    ("EditingAddon", "preferences_editing_addon"),
    ("OperationScript", "preferences_operation_script"),
    ("Developer", "preferences_developer"),
    (
        "ExplorerIntegration",
        "Excluded: pages.rs:1518 refresh_send_to_status_if_needed calls :1683 send_to_shortcut_status against real Windows SendTo",
    ),
];
pub(super) const COVERAGE: &[(&str, &[&str])] = &[
    (
        "operation_customize_reset_confirm",
        &[
            "operation_customize_settings_reset",
            "operation_customize_settings_reset_small",
        ],
    ),
    (
        "preferences",
        &[
            "preferences_context_expansion",
            "preferences_exif_shooting_part2",
            "preferences_exif_shooting_part3",
            "preferences_exif_image_part2",
            "preferences_exif_gps_part2",
            "preferences_context_menu_layout_part5",
            "preferences_context_menu_layout_small",
            "preferences_spread_mode_small",
            "preferences_spread_mode_part2_small",
            "preferences_context_menu_layout_part3_small",
            "preferences_context_scenario",
            "preferences_context_separators_containers",
            "preferences_context_separators_containers_small",
            "preferences_context_separators_stack",
            "preferences_context_separators_surfaces",
            "preferences_context_separators_surfaces_small",
            "preferences_context_separators_surfaces_part2",
            "preferences_context_separators_surfaces_part2_small",
            "preferences_context_separators_first",
            "preferences_context_separators_first_part2",
            "preferences_context_separators_first_part2_small",
            "preferences_upscale_rule_kind",
            "preferences_thumbnail_part2",
            "preferences_thumbnail_part3",
            "preferences_thumbnail_part3b",
            "preferences_thumbnail_part4",
            "preferences_spread_mode_part2",
            "preferences_spread_mode_part3",
            "preferences_spread_mode_part3b",
            "preferences_spread_mode_part4",
            "preferences_context_menu_layout_part2",
            "preferences_context_menu_layout_part3",
            "preferences_context_menu_layout_part4",
            "preferences_upscale_size1",
            "preferences_upscale_image1",
            "preferences_upscale_size2",
            "preferences_upscale_image2",
            "preferences_upscale_size3",
            "preferences_upscale_image3",
            "preferences_upscale_size4",
            "preferences_upscale_image4",
            "preferences_upscale_size5",
            "preferences_upscale_image5",
            "preferences_exif_shooting",
            "preferences_exif_image",
            "preferences_exif_gps",
            "preferences_exif_other",
            "preferences_menu_favorites",
            "preferences_menu_smart",
            "preferences_menu_books",
            "preferences_menu_books_small",
            "preferences_menu_collections",
            "preferences_menu_collections_small",
            "preferences_menu_tags",
            "preferences_menu_tools",
            "preferences_menu_tools_small",
            "preferences_menu_settings",
            "preferences_menu_help",
            "preferences_context_open_with",
            "preferences_context_search",
            "preferences_general",
            "preferences_font",
            "preferences_startup",
            "preferences_external_tools",
            "preferences_thumbnail",
            "preferences_slideshow",
            "preferences_capture",
            "preferences_clipboard_capture",
            "preferences_browser_integration",
            "preferences_bake_stage",
            "preferences_creative_lut",
            "preferences_menu_layout",
            "preferences_context_menu_layout",
            "preferences_parallelism",
            "preferences_prefetch",
            "preferences_gpu_memory",
            "preferences_ai_backend",
            "preferences_ai_caption",
            "preferences_ai_tagging",
            "preferences_depth_addon",
            "preferences_manga_addon",
            "preferences_sana_colorize_addon",
            "preferences_cache",
            "preferences_folder",
            "preferences_book",
            "preferences_duplicate_files",
            "preferences_file_type_visibility",
            "preferences_exif_display",
            "preferences_spread_mode",
            "preferences_playback_resume",
            "preferences_susie_plugins",
            "preferences_raw_develop",
            "preferences_indexer_speed",
            "preferences_tray_residency",
            "preferences_rating",
            "preferences_update_check",
            "preferences_video",
            "preferences_video_part2",
            "preferences_vst3",
            "preferences_editing_addon",
            "preferences_operation_script",
            "preferences_developer",
            "preferences_folder_background",
            "preferences_script_enable",
            "preferences_script_reset",
            "preferences_trt_delete",
            "preferences_editing_delete",
            "preferences_audio_clear",
            "preferences_favorite_clear",
            "preferences_hq_confirm",
        ],
    ),
    ("preferences_discard_confirm", &["preferences_discard"]),
    (
        "operation_customize",
        &[
            "operation_customize_assignments_change",
            "operation_customize_assignments_change_small",
            "operation_customize_browse",
            "operation_customize_browse_small",
            "operation_customize_conflict",
            "operation_customize_conflict_small",
            "operation_customize_conflict_only",
            "operation_customize_conflict_only_small",
            "operation_customize_key_edit",
            "operation_customize_key_edit_small",
            "operation_customize_key_notice",
            "operation_customize_key_notice_small",
            "operation_customize_replace_confirm",
            "operation_customize_replace_confirm_small",
            "operation_customize_width_tabs",
            "operation_customize_width_tabs_small",
            "operation_customize_width_tabs_125",
            "operation_customize_width_tabs_100",
            "operation_customize_width_tabs_110",
            "operation_customize_width_tabs_130",
            "operation_customize_width_tabs_150",
            "operation_customize_width_tabs_170",
            "operation_customize_width_tabs_200",
            "operation_customize_width_commands",
            "operation_customize_width_commands_small",
            "operation_customize_width_commands_125",
            "operation_customize_width_commands_100",
            "operation_customize_width_commands_170",
            "operation_customize_width_commands_200",
            "operation_customize_width_candidates",
            "operation_customize_width_fresh",
            "operation_customize_width_fresh_small",
            "operation_customize_width_fresh_125",
            "operation_customize_width_fresh_110",
            "operation_customize_width_fresh_130",
            "operation_customize_width_fresh_150",
            "operation_customize_width_fresh_170",
            "operation_customize_width_fresh_200",
            "operation_customize_width_narrow",
            "operation_customize_width_narrow_125",
            "operation_customize_width_narrow_130",
            "operation_customize_width_candidates_small",
            "operation_customize_width_candidates_125",
            "operation_customize_width_candidates_100",
            "operation_customize_width_candidates_170",
            "operation_customize_width_candidates_200",
            "operation_customize_select_rows",
            "operation_customize_select_rows_small",
            "operation_customize_selected",
            "operation_customize_selected_ring",
            "operation_customize_selected_small",
            "operation_customize_selected_ring_small",
            "operation_customize_input_button",
            "operation_customize_input_button_small",
            "operation_customize_input_choose",
            "operation_customize_input_choose_small",
            "operation_customize_input_edit_common",
            "operation_customize_input_edit_common_small",
            "operation_customize_input_gamepad",
            "operation_customize_input_gamepad_small",
            "operation_customize_input_gesture",
            "operation_customize_input_gesture_small",
            "operation_customize_input_gestures",
            "operation_customize_input_gestures_small",
            "operation_customize_input_gestures_repeated",
            "operation_customize_input_gestures_repeated_small",
            "operation_customize_input_group_confirm",
            "operation_customize_input_group_confirm_small",
            "operation_customize_input_keyboard",
            "operation_customize_input_keyboard_small",
            "operation_customize_input_keyboard_candidates",
            "operation_customize_input_keyboard_candidates_small",
            "operation_customize_input_ring",
            "operation_customize_input_ring_small",
            "operation_customize_input_screens",
            "operation_customize_input_screens_small",
            "operation_customize_input_switch",
            "operation_customize_input_switch_small",
            "operation_customize_recorder_recorded",
            "operation_customize_recorder_recorded_small",
            "operation_customize_recorder_rerecord",
            "operation_customize_recorder_rerecord_small",
            "operation_customize_settings",
            "operation_customize_settings_small",
            "operation_customize_settings_right_drag",
            "operation_customize_settings_right_drag_small",
            "operation_customize_settings_share_blocked",
            "operation_customize_settings_share_blocked_small",
            "operation_customize_mouse_recorder",
            "operation_customize_discard",
        ],
    ),
    (
        "operation_customize_discard_confirm",
        &["operation_customize_discard"],
    ),
    (
        "settings_restore",
        &[
            "settings_restore_ok",
            "settings_reset_ok",
            "preferences_transfer_importing",
            "preferences_transfer_exporting",
            "settings_restore_family_running",
            "settings_restore_list",
            "settings_restore_operation_list",
            "settings_restore_restore_confirm",
            "settings_restore_reset_confirm",
            "settings_restore_recoverable",
            "settings_restore_terminal",
            "settings_restore_operation_export",
            "settings_restore_operation_diff",
            "settings_restore_operation_import",
            "settings_restore_operation_reset",
            "preferences_transfer_import",
            "preferences_transfer_export",
            "preferences_transfer_exported",
        ],
    ),
];
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[];

#[test]
fn dialog_stability_preferences_general() {
    super::run("preferences_general");
}
#[test]
fn dialog_stability_preferences_font() {
    super::run("preferences_font");
}
#[test]
fn dialog_stability_preferences_startup() {
    super::run("preferences_startup");
}
#[test]
fn dialog_stability_preferences_external_tools() {
    super::run("preferences_external_tools");
}
#[test]
fn dialog_stability_preferences_thumbnail() {
    super::run("preferences_thumbnail");
}
#[test]
fn dialog_stability_preferences_slideshow() {
    super::run("preferences_slideshow");
}
#[test]
fn dialog_stability_preferences_capture() {
    super::run("preferences_capture");
}
#[test]
fn dialog_stability_preferences_clipboard_capture() {
    super::run("preferences_clipboard_capture");
}
#[test]
fn dialog_stability_preferences_browser_integration() {
    super::run("preferences_browser_integration");
}
#[test]
fn dialog_stability_preferences_bake_stage() {
    super::run("preferences_bake_stage");
}
#[test]
fn dialog_stability_preferences_creative_lut() {
    super::run("preferences_creative_lut");
}
#[test]
fn dialog_stability_preferences_menu_layout() {
    super::run("preferences_menu_layout");
}
#[test]
fn dialog_stability_preferences_context_menu_layout() {
    super::run("preferences_context_menu_layout");
}
#[test]
fn dialog_stability_preferences_parallelism() {
    super::run("preferences_parallelism");
}
#[test]
fn dialog_stability_preferences_prefetch() {
    super::run("preferences_prefetch");
}
#[test]
fn dialog_stability_preferences_gpu_memory() {
    super::run("preferences_gpu_memory");
}
#[test]
fn dialog_stability_preferences_ai_backend() {
    super::run("preferences_ai_backend");
}
#[test]
fn dialog_stability_preferences_ai_caption() {
    super::run("preferences_ai_caption");
}
#[test]
fn dialog_stability_preferences_ai_tagging() {
    super::run("preferences_ai_tagging");
}
#[test]
fn dialog_stability_preferences_depth_addon() {
    super::run("preferences_depth_addon");
}
#[test]
fn dialog_stability_preferences_manga_addon() {
    super::run("preferences_manga_addon");
}
#[test]
fn dialog_stability_preferences_sana_colorize_addon() {
    super::run("preferences_sana_colorize_addon");
}
#[test]
fn dialog_stability_preferences_cache() {
    super::run("preferences_cache");
}
#[test]
fn dialog_stability_preferences_folder() {
    super::run("preferences_folder");
}
#[test]
fn dialog_stability_preferences_book() {
    super::run("preferences_book");
}
#[test]
fn dialog_stability_preferences_duplicate_files() {
    super::run("preferences_duplicate_files");
}
#[test]
fn dialog_stability_preferences_file_type_visibility() {
    super::run("preferences_file_type_visibility");
}
#[test]
fn dialog_stability_preferences_exif_display() {
    super::run("preferences_exif_display");
}
#[test]
fn dialog_stability_preferences_spread_mode() {
    super::run("preferences_spread_mode");
}
#[test]
fn dialog_stability_preferences_playback_resume() {
    super::run("preferences_playback_resume");
}
#[test]
fn dialog_stability_preferences_susie_plugins() {
    super::run("preferences_susie_plugins");
}
#[test]
fn dialog_stability_preferences_raw_develop() {
    super::run("preferences_raw_develop");
}
#[test]
fn dialog_stability_preferences_indexer_speed() {
    super::run("preferences_indexer_speed");
}
#[test]
fn dialog_stability_preferences_tray_residency() {
    super::run("preferences_tray_residency");
}
#[test]
fn dialog_stability_preferences_rating() {
    super::run("preferences_rating");
}
#[test]
fn dialog_stability_preferences_update_check() {
    super::run("preferences_update_check");
}
#[test]
fn dialog_stability_preferences_video() {
    super::run("preferences_video");
}
#[test]
fn dialog_stability_preferences_vst3() {
    super::run("preferences_vst3");
}
#[test]
fn dialog_stability_preferences_editing_addon() {
    super::run("preferences_editing_addon");
}
#[test]
fn dialog_stability_preferences_operation_script() {
    super::run("preferences_operation_script");
}
#[test]
fn dialog_stability_preferences_developer() {
    super::run("preferences_developer");
}
