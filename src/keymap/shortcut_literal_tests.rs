use eframe::egui;
use std::collections::BTreeMap;

// A lexical scan: braces in comments, ordinary/raw strings and chars never
// participate in module balancing. Code after a test module is still scanned.
fn tokens(source: &str) -> Vec<(usize, &str)> {
    let token = regex::Regex::new(
        r####"(?s)//[^\n]*|/\*.*?\*/|r###".*?"###|r##".*?"##|r#".*?"#|r".*?"|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])'|\#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]|[{}]|\b(?:mod|fn)\b"####,
    ).unwrap();
    token
        .find_iter(source)
        .map(|m| (m.start(), m.as_str()))
        .collect()
}

fn production_literals(source: &str) -> Vec<&str> {
    let tokens = tokens(source);
    let mut literals = Vec::new();
    let mut depth = 0usize;
    let mut test_depth = None;
    let mut test_attribute = false;
    let mut test_module = false;
    for (_, token) in tokens {
        if token.starts_with("//") || token.starts_with("/*") {
            continue;
        }
        if token.starts_with('#') {
            test_attribute = true;
        } else if token == "mod" || token == "fn" {
            test_module = test_attribute;
            test_attribute = false;
        } else if token == "{" {
            depth += 1;
            if test_module && test_depth.is_none() {
                test_depth = Some(depth);
            }
            test_module = false;
            test_attribute = false;
        } else if token == "}" {
            if test_depth == Some(depth) {
                test_depth = None;
            }
            depth -= 1;
        } else if test_depth.is_none() && (token.starts_with('"') || token.starts_with('r')) {
            literals.push(token);
        }
    }
    literals
}

#[test]
fn scanner_keeps_production_after_test_module_and_ignores_literal_braces() {
    let source = r####"#[cfg(test)] mod tests { fn test() { let _ = r#"}"#; } }
        fn production() { let _ = "hint [X]"; }"####;
    assert_eq!(production_literals(source), vec!["\"hint [X]\""]);
}

#[test]
fn ui_shortcut_literals_are_dynamic_or_explicitly_fixed() {
    let pattern = regex::Regex::new(
        r"\[(?:(?:Ctrl|Shift|Alt)\+[^\]\n]+|[A-Z0-9]|BS|Home|End|Esc|Ctrl|Shift|Alt)\]|\((?:Ctrl|Shift|Alt)\+[^)\n]+\)|(?:Ctrl|Shift|Alt)\+\S|[A-Z0-9] キー",
    ).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = BTreeMap::new();
    for path in SCANNED_FILES {
        let source = std::fs::read_to_string(root.join(path)).unwrap();
        for literal in production_literals(&source) {
            if pattern.is_match(literal) {
                *found
                    .entry((path.to_string(), literal.to_string()))
                    .or_insert(0usize) += 1;
            }
        }
    }
    for &(path, literal, reason, expected) in FIXED_LITERALS {
        assert!(!reason.trim().is_empty());
        assert_eq!(
            found
                .remove(&(path.to_owned(), literal.to_owned()))
                .unwrap_or(0),
            expected,
            "stale shortcut allowance: {path}: {literal} ({reason})"
        );
    }
    assert!(
        found.is_empty(),
        "unclassified shortcut literals: {found:#?}"
    );
}

#[test]
fn ui_chord_spelling_preserves_defaults_arrows_plus_and_backspace() {
    use super::{Chord, KeyAction as A, KeyName, Keymap};
    let keymap = Keymap::default();
    assert_eq!(
        keymap.ui_chord_label(A::VideoFrameStepBack).as_deref(),
        Some("Ctrl+Shift+←")
    );
    assert_eq!(
        keymap.ui_key_parts(A::GridTreeFolderNext).as_deref(),
        Some("[Ctrl]+[↓]")
    );
    assert_eq!(
        keymap.ui_key_parts(A::GridParentFolder).as_deref(),
        Some("[BS]")
    );
    assert_eq!(
        keymap.clear_adjust_label(A::FsClearAdjust),
        "個別設定を解除 [Q]"
    );
    assert_eq!(
        keymap.ui_action_label("閉じる", A::FsImageAnalysis),
        "閉じる [Shift+Z]"
    );
    assert_eq!(
        Chord::ctrl(KeyName::Backspace).ui_parts(false).join("+"),
        "Ctrl+Backspace"
    );
    assert_eq!(Chord::shift(KeyName::Semicolon).ui_parts(false), vec!["+"]);
    assert_eq!(
        Chord::new(true, true, false, KeyName::Semicolon).ui_parts(true),
        vec!["Ctrl", "+"]
    );
}

#[test]
fn ui_chord_spelling_uses_first_binding_except_plain_clear_adjust() {
    use super::{KeyAction as A, Keymap};
    let keymap = Keymap::from_ini_str(
        "[FsVideo]\nVideoFrameStepBack.1 = F13\nVideoFrameStepBack.2 = F14\n[FsImage]\nFsClearAdjust.1 = Ctrl+Q\nFsClearAdjust.2 = W\nFsImageAnalysis = none\n[Grid]\nGridParentFolder = none\n",
    );
    assert_eq!(
        keymap.ui_action_label("前のフレーム", A::VideoFrameStepBack),
        "前のフレーム [F13]"
    );
    assert_eq!(
        keymap.clear_adjust_label(A::FsClearAdjust),
        "個別設定を解除 [W]"
    );
    assert_eq!(
        keymap.ui_action_label("閉じる", A::FsImageAnalysis),
        "閉じる"
    );
    assert!(keymap.ui_key_parts(A::GridParentFolder).is_none());
}

#[test]
fn grouped_shortcut_labels_follow_bindings_without_splitting_plus_keys() {
    use super::{KeyAction as A, Keymap};
    let actions = [A::FsCtrlNavPrev, A::FsCtrlNavNext];
    assert_eq!(
        Keymap::default()
            .ui_action_group_label(&actions, "", false)
            .as_deref(),
        Some("Ctrl+↑↓")
    );
    let custom =
        Keymap::from_ini_str("[FsImage]\nFsCtrlNavPrev = Ctrl+F13\nFsCtrlNavNext = Alt+F14\n");
    assert_eq!(
        custom.ui_action_group_label(&actions, "", false).as_deref(),
        Some("Ctrl+F13 / Alt+F14")
    );
    let plus = Keymap::from_ini_str(
        "[FsImage]\nFsCtrlNavPrev = Shift+Semicolon\nFsCtrlNavNext = Shift+A\n",
    );
    assert_eq!(
        plus.ui_action_group_label(&actions, "", false).as_deref(),
        Some("+ / Shift+A")
    );
    let empty = Keymap::from_ini_str("[FsImage]\nFsCtrlNavPrev = none\nFsCtrlNavNext = none\n");
    assert!(empty.ui_action_group_label(&actions, "", false).is_none());
}

#[test]
fn navigation_notices_use_current_or_unassigned_shortcuts() {
    use super::Keymap;
    use crate::ui_fullscreen::FsNavNoOpReason as R;
    assert_eq!(
        crate::app::App::nav_noop_title(&Keymap::default(), R::SearchResultList),
        "検索結果を開いてからCtrl+↑↓で移動できます"
    );
    let custom = Keymap::from_ini_str(
        "[Global]\nGlobalLocalSearch = F13\n[FsImage]\nFsCtrlNavPrev = none\nFsCtrlNavNext = none\n",
    );
    assert_eq!(
        crate::app::App::nav_noop_title(&custom, R::LocalFilterActive),
        "F13検索中はフォルダ移動しません"
    );
    assert_eq!(
        crate::app::App::nav_noop_title(&custom, R::SearchResultList),
        "検索結果を開くと移動できます"
    );
}

fn shortcut_labels_snapshot(name: &str, keymap: super::Keymap) {
    use super::KeyAction as A;
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(560.0, 180.0))
        .build_ui(move |ui| {
            ui.label(keymap.ui_action_label("前のフレーム", A::VideoFrameStepBack));
            ui.label(keymap.ui_action_label("次のフレーム", A::VideoFrameStepForward));
            ui.label(keymap.ui_action_label("閉じる", A::FsImageAnalysis));
            ui.label(keymap.clear_adjust_label(A::FsClearAdjust));
            if let Some(key) = keymap.ui_key_parts(A::FsCtrlNavNext) {
                ui.label(format!("{key} ツリー順で次へ"));
            }
            if let Some(key) = keymap.ui_key_parts(A::GridParentFolder) {
                ui.label(format!("[Esc] で一覧に戻り {key} で親フォルダへ"));
            }
        });
    harness.run();
    harness.snapshot(name);
}

#[test]
fn ui_shortcut_labels_default_snapshot() {
    shortcut_labels_snapshot("ui_shortcut_labels_default", super::Keymap::default());
}

#[test]
fn ui_shortcut_labels_custom_snapshot() {
    shortcut_labels_snapshot(
        "ui_shortcut_labels_custom",
        super::Keymap::from_ini_str(
            "[FsVideo]\nVideoFrameStepBack = F13\nVideoFrameStepForward = F14\n[FsImage]\nFsImageAnalysis = Alt+Z\nFsClearAdjust = X\nFsCtrlNavNext = Ctrl+Right\n[Grid]\nGridParentFolder = Alt+Up\n",
        ),
    );
}

#[test]
fn ui_shortcut_labels_unassigned_snapshot() {
    shortcut_labels_snapshot(
        "ui_shortcut_labels_unassigned",
        super::Keymap::from_ini_str(
            "[FsVideo]\nVideoFrameStepBack = none\nVideoFrameStepForward = none\n[FsImage]\nFsImageAnalysis = none\nFsClearAdjust = none\nFsCtrlNavNext = none\n[Grid]\nGridParentFolder = none\n",
        ),
    );
}

// The inventory is deliberately explicit; generation is not part of the test.
const SCANNED_FILES: &[&str] = &[
    "src/ui_fullscreen.rs",
    "src/app/native_video.rs",
    "src/video/native_presenter/render_core.rs",
    "src/video/native_presenter/overlay_draw.rs",
    "src/ui_adjustment_panel.rs",
    "src/ui_analysis_panel.rs",
    "src/ui_conceal.rs",
    "src/ui_erase.rs",
    "src/ui_text.rs",
    "src/ui_main.rs",
    "src/ui_dialogs/favorites_editor.rs",
    "src/ui_dialogs/fav_add.rs",
    "src/ui_dialogs/preferences/pages.rs",
    "src/ui_metadata_panel.rs",
    "src/context_menu_model.rs",
    "src/ui_dialogs/context_menu.rs",
    "src/app.rs",
];
const FIXED_LITERALS: &[(&str, &str, &str, usize)] = &[
    (
        "src/ui_fullscreen.rs",
        r####""閉じる [Esc]""####,
        "固定 Esc。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_fullscreen.rs",
        r####""クリック: クリップボードにコピー\nCtrl+クリック: 範囲を選んでコピー""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_fullscreen.rs",
        r####""[Esc] でサムネイル一覧に戻り\n{key} で空フォルダを越えて移動できます""####,
        "固定 Esc。変更可能なキーは補間する",
        2,
    ),
    (
        "src/ui_fullscreen.rs",
        r####""[Esc] で一覧に戻り {key} で親フォルダへ""####,
        "固定 Esc。変更可能なキーは補間する",
        2,
    ),
    (
        "src/ui_fullscreen.rs",
        r####""[Esc] で検索を閉じると""####,
        "固定 Esc。変更可能なキーは補間する",
        2,
    ),
    (
        "src/ui_fullscreen.rs",
        r####""video Shift+Enter pressed → external player""####,
        "診断ログまたはエラー分類用の識別文字列。操作案内ではない",
        1,
    ),
    (
        "src/app/native_video.rs",
        r####""Ctrl+ホイール""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/video/native_presenter/overlay_draw.rs",
        r####""サムネ列数を増やす [Ctrl+ホイール下]""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/video/native_presenter/overlay_draw.rs",
        r####""サムネ列数を減らす [Ctrl+ホイール上]""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_analysis_panel.rs",
        r####""Ctrl+Alt+ 右クリック""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_conceal.rs",
        r####""{hint0}\n\
                                            Ctrl+ホイール:ズーム\n\
                                            矢印:選択/全体を移動 (Ctrl:10倍)\n\
                                            Shift+ハンドル:拘束/等比/15°snap\n\
                                            Alt+ハンドル:中心固定\n\
                                            {hint1}  {hint2}  {preset_hint}\n\
                                            多角形:始点クリック/右クリック{polygon_key}で確定 Escで取消\n\
                                            {hint4}  {hint5}\n\
                                            {hint6}\n\
                                            Esc:解除/終了  {hint7}\n\
                                            終了時に保存""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_erase.rs",
        r####""{hint0}\n\
                            {hint1}\n\
                            Ctrl+ホイール:ズーム\n\
                            矢印:シフト [/]:回転 (Ctrl:10倍)\n\
                            {hint2}\n\
                            Shift/Alt+ハンドル:拘束/中心固定\n\
                            多角形:始点クリック/右クリック{polygon_key}で確定 Escで取消\n\
                            {hint3}  {hint4}\n\
                            {hint5}""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""未評価のみ表示 (Ctrl+クリック)""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""★{} のみ表示 (Ctrl+クリック)""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""すべて表示 (Shift+クリック)""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""★{} 以上を表示 (Shift+クリック)""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""★{} と未評価 (Ctrl+Shift+クリック)""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""未評価を表示{shortcut}\n通常クリック: 切り替え\nCtrl+クリック: これのみ\nShift+クリック: すべて表示""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""★{idx} を表示{shortcut}\n通常クリック: 切り替え\nCtrl+クリック: これのみ\nShift+クリック: ★{idx} 以上\nCtrl+Shift+クリック: ★{idx} と未評価""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""内容の区分 (AI が推定した区分): {label}\nクリック: 切り替え / Ctrl: この区分のみ / Shift: この区分以上\nCtrl+Shift: この区分と未判定 / 同じ状態を選ぶとすべて表示""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""左: タグビュー / 右: 選択したアイテムへ付与 / Shift+右: この場所(コンテナ)へ付与""####,
        "タグチップの固定 Shift+右クリック。KeyAction ではない",
        1,
    ),
    (
        "src/ui_main.rs",
        r####""左: タグビュー / Shift+右: この場所(コンテナ)へ付与 (右で選択へ付与するには項目を選ぶ)""####,
        "タグチップの固定 Shift+右クリック。KeyAction ではない",
        1,
    ),
    (
        "src/ui_dialogs/preferences/pages.rs",
        r####""Alt+ホイール:""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_dialogs/preferences/pages.rs",
        r####""Esc / 修飾なし矢印 / サムネイル一覧の Shift+矢印は解除できない固定操作です。競合をなくすには、割り当てた側を変更または解除してください。""####,
        "固定 Esc・矢印・一覧の Shift+矢印範囲選択",
        1,
    ),
    (
        "src/ui_dialogs/preferences/pages.rs",
        r####""例: Ctrl+F / F13 / none""####,
        "キー割り当て文法の設定例。実行操作の案内ではない",
        1,
    ),
    (
        "src/ui_dialogs/preferences/pages.rs",
        r####""ページ単位の表示で、カーソル位置を基準に拡大・縮小します。シークバー上や Alt+ホイールはページ送りです。""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_dialogs/preferences/pages.rs",
        r####""静止画のホイールズーム（通常のホイールがズーム・Ctrl+ホイール・編集中）で、1 段ごとに拡大する倍率です。縮小はその逆の倍率です。{zoom_key}ズーム・動画・キー・中ボタンドラッグ・タッチ・ゲームパッド・360 度には適用しません。""####,
        "固定のマウス修飾・ドラッグ・ホイール操作。変更可能なキーは補間する",
        1,
    ),
    (
        "src/ui_dialogs/preferences/pages.rs",
        r####""ON のときは、Alt+Tab などで mIV のメインウィンドウへ戻っても表示を閉じず、フルスクリーン側へフォーカスを戻します。メインも操作する場合は {detached_key}を使ってください。""####,
        "OS のウィンドウ切り替え。別ウィンドウのキーは補間する",
        1,
    ),
    (
        "src/ui_dialogs/context_menu.rs",
        r####""削除[Y]""####,
        "ダイアログ固有の固定 Y/N",
        1,
    ),
    (
        "src/ui_dialogs/context_menu.rs",
        r####""キャンセル[N]""####,
        "ダイアログ固有の固定 Y/N",
        1,
    ),
    (
        "src/app.rs",
        r####""external_rescan: reloading current folder while Ctrl+E export continues ({})""####,
        "診断ログまたはエラー分類用の識別文字列。操作案内ではない",
        1,
    ),
    (
        "src/app.rs",
        r####""一覧画面で Ctrl+V を押すと開けます""####,
        "grid_clipboard_requests の固定貼り付け入力。KeyAction ではない",
        1,
    ),
];
