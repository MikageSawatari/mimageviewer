use super::PreferencesPage;

/// Settings-menu windows are destinations, not pages/anchors in the draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsWindow {
    AgentIntegration,
    RemoteConnection,
}

impl SettingsWindow {
    pub(super) fn hint(self) -> &'static str {
        match self {
            Self::AgentIntegration => "この設定は『設定』メニューの『AI 連携…』にあります",
            Self::RemoteConnection => "この設定は『設定』メニューの『リモート接続…』にあります",
        }
    }

    pub(super) fn button_label(self) -> &'static str {
        match self {
            Self::AgentIntegration => "AI 連携を開く",
            Self::RemoteConnection => "リモート接続を開く",
        }
    }

    fn terms(self) -> &'static [&'static str] {
        match self {
            Self::AgentIntegration => &[
                "AI 連携",
                "AI連携",
                "MCP",
                "許可の範囲",
                "縮小画像を AI に見せる",
                "撮影位置 (GPS) を AI に見せる",
                "AI 説明文を AI に見せる",
                "文字起こしを AI に見せる",
                "今開いている場所を AI に見せる",
                "設定の確認と変更を AI に任せる",
                "AI に見せる範囲",
                "最近使った AI アプリ",
                "AI による変更",
                "Claude Desktop",
                "ChatGPT (Codex)",
                "登録する",
                "登録を外す",
            ],
            Self::RemoteConnection => &[
                "リモート接続",
                "Tailscale",
                "リモート閲覧を有効にする",
                "PIN",
                "PIN を変更",
                "すべての端末をログアウト",
                "接続先",
                "利用状況",
            ],
        }
    }
}

pub(super) fn search_settings_windows(query: &str) -> Vec<SettingsWindow> {
    let terms: Vec<_> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    [
        SettingsWindow::AgentIntegration,
        SettingsWindow::RemoteConnection,
    ]
    .into_iter()
    .filter(|window| {
        terms.iter().all(|term| {
            window
                .terms()
                .iter()
                .any(|text| text.to_ascii_lowercase().contains(term))
        })
    })
    .collect()
}

pub(super) struct PrefSearchEntry {
    /// ページ内で一意な anchor id。
    pub anchor: &'static str,
    pub page: PreferencesPage,
    /// 画面に表示されるラベルと同じ文字列。
    pub title: &'static str,
    /// 画面に出ない表記揺れ・同義語。
    pub keywords: &'static [&'static str],
}

macro_rules! entry {
    ($anchor:literal, $page:ident, $title:expr, [$($keyword:literal),* $(,)?]) => {
        PrefSearchEntry {
            anchor: $anchor,
            page: PreferencesPage::$page,
            title: $title,
            keywords: &[$($keyword),*],
        }
    };
}

pub(super) const PREF_SEARCH_INDEX: &[PrefSearchEntry] = &[
    entry!(
        "extensions/operation-script",
        OperationScript,
        "操作のスクリプトを使う",
        [
            "操作のスクリプト",
            "スクリプト操作",
            "Rhai",
            "slots",
            "on_event",
            "再読み込み",
            "既定に戻す"
        ]
    ),
    entry!(
        "file-types/categories",
        FileTypeVisibility,
        "表示するファイル種類",
        [
            "非表示",
            "画像",
            "RAW",
            "動画",
            "音声",
            "ZIP",
            "PDF",
            "EPUB",
            "RAR",
            "7z",
            "LZH"
        ]
    ),
    entry!(
        "file-types/extensions",
        FileTypeVisibility,
        "個別に非表示にする拡張子",
        ["png", "cr2", "形式", "拡張子"]
    ),
    entry!(
        "general/theme",
        General,
        "テーマ",
        ["theme", "外観", "ライト", "ダーク"]
    ),
    entry!(
        "general/text-contrast",
        General,
        "文字のコントラスト",
        ["文字色", "見やすさ", "contrast"]
    ),
    entry!(
        "general/app-icon-color",
        General,
        "アプリのアイコンの色",
        [
            "アイコン色",
            "タスクバー",
            "通知領域",
            "トレイ",
            "ピン留め",
            "次回起動",
            "再起動",
            "ピンク",
            "スカイブルー",
            "グリーン",
            "オレンジ",
            "ネイビー",
            "ティール",
            "グラファイト",
            "icon",
            "color"
        ]
    ),
    entry!(
        "general/notification-duration",
        General,
        "通知の表示時間",
        ["短い", "標準", "長い", "トースト", "メッセージ", "通知時間"]
    ),
    entry!(
        "general/restore-position",
        General,
        "環境設定を開き直したときに前回の位置を復元する",
        [
            "再表示",
            "記憶",
            "スクロール",
            "ページ",
            "選択",
            "折りたたみ",
            "絞り込み",
            "restore"
        ]
    ),
    entry!(
        "general/ai-processing",
        General,
        "表示時の AI 処理 (アップスケール / ノイズ除去)",
        [
            "人工知能",
            "高画質",
            "軽量",
            "upscale",
            "denoise",
            "デノイズ"
        ]
    ),
    entry!(
        "general/viewer-mode",
        General,
        "ビューワモード",
        [
            "viewer",
            "ビューア",
            "別ウィンドウ",
            "複数ウィンドウ",
            "F12"
        ]
    ),
    entry!(
        "general/book-display",
        General,
        "本の表示モード",
        ["ZIP", "PDF", "ページ一覧", "本"]
    ),
    entry!(
        "general/image-folder-book",
        General,
        "画像のみのフォルダは、PDF/ZIP のように本として扱う",
        ["画像フォルダ", "本扱い"]
    ),
    entry!(
        "general/media-window",
        General,
        "動画・音声は別ウィンドウで再生",
        [
            "メディアウィンドウ",
            "video",
            "audio",
            "ビューワ",
            "ビューア"
        ]
    ),
    entry!(
        "font/ui-font",
        Font,
        "UI フォント",
        ["font", "書体", "文字", "追加フォント"]
    ),
    entry!(
        "font/vertical-adjust",
        Font,
        "縦位置の微調整:",
        ["上下", "ずれ", "位置", "pt"]
    ),
    entry!(
        "startup/mode",
        Startup,
        "起動時に開く場所",
        [
            "起動フォルダ",
            "startup",
            "前回",
            "デスクトップ",
            "閲覧履歴"
        ]
    ),
    entry!(
        "startup/restore-cursor",
        Startup,
        "前回のカーソル位置を復元する",
        ["カーソル", "選択", "位置", "cursor", "復元"]
    ),
    entry!(
        "startup/specific-folder",
        Startup,
        "指定フォルダ:",
        ["パス", "folder", "directory"]
    ),
    entry!(
        "startup/window-state",
        Startup,
        "起動時のウィンドウ状態",
        [
            "最大化",
            "ウィンドウサイズ",
            "サイズ復元",
            "位置",
            "maximize",
            "window"
        ]
    ),
    entry!(
        "external-tools/list",
        ExternalTools,
        "登録した外部ツール",
        [
            "外部ツール",
            "アプリケーションで開く",
            "open with",
            "関連付け",
            "実行ファイル",
            "スクリプト",
            "コンソール",
            "引数",
            "複数選択",
            "確認",
            "上限"
        ]
    ),
    entry!(
        "explorer/context-menu-inline",
        ExplorerIntegration,
        "mIV の右クリックメニュー",
        [
            "コンテキストメニュー",
            "shell",
            "サブメニュー",
            "併記",
            "windows のメニュー"
        ]
    ),
    entry!(
        "explorer/sendto",
        ExplorerIntegration,
        "SendTo",
        ["送る", "エクスプローラー", "Explorer", "登録"]
    ),
    entry!(
        "thumbnail/type-icon",
        Thumbnail,
        "サムネイルに種類アイコンを表示する",
        ["フォルダ", "書庫", "画像", "ZIP", "RAR", "PDF", "目印"]
    ),
    entry!(
        "thumbnail/folder-background",
        Thumbnail,
        "フォルダのセルの背景に色を付ける",
        ["フォルダ", "背景", "色", "黄色", "Light", "Dark"]
    ),
    entry!(
        "thumbnail/container-type-icon",
        Thumbnail,
        "代表画像の代わりに種類のアイコンで表示する",
        [
            "実フォルダ",
            "フォルダ",
            "書庫",
            "PDF",
            "EPUB",
            "サムネイル",
            "コンテナ",
            "代表画像",
            "固定",
            "キャッシュ",
            "ZIP",
            "RAR",
            "アイコン"
        ]
    ),
    entry!(
        "thumbnail/cover-auto-crop",
        Thumbnail,
        "つながった表紙から表表紙を自動で切り出す (書庫・PDF の本)",
        [
            "表紙",
            "背",
            "裏表紙",
            "切り出し",
            "範囲",
            "綴じ方向",
            "画像フォルダの本も対象にする",
            "写真",
            "表紙が変わったとき",
            "書庫",
            "PDF"
        ]
    ),
    entry!(
        "thumbnail/show-image-names",
        Thumbnail,
        "画像のファイル名を表示する",
        [
            "画像 ファイル名",
            "ファイル名 常に表示",
            "画像の名前",
            "PNG 名前",
            "書庫"
        ]
    ),
    entry!(
        "thumbnail/name-font-scale",
        Thumbnail,
        "名前の文字サイズ:",
        [
            "サムネイル",
            "一覧",
            "ファイル名",
            "フォルダ名",
            "拡大",
            "倍率",
            "フォント",
            "スケーリング"
        ]
    ),
    entry!(
        "thumbnail/name-prioritize-width",
        Thumbnail,
        "ファイル名の表示幅を優先する",
        [
            "サムネイル",
            "一覧",
            "形式",
            "バッジ",
            "ZIP",
            "RAR",
            "PDF",
            "上の段",
            "長い名前"
        ]
    ),
    entry!(
        "thumbnail/name-max-lines",
        Thumbnail,
        "名前の最大行数:",
        [
            "サムネイル",
            "一覧",
            "ファイル名",
            "フォルダ名",
            "長い名前",
            "折り返し",
            "複数行",
            "省略"
        ]
    ),
    entry!(
        "thumbnail/favorite-view-state",
        Thumbnail,
        "お気に入りごとに表示状態を記憶する",
        ["場所", "表示状態", "見開き", "ソート", "リセット", "クリア"]
    ),
    entry!(
        "thumbnail/rating-sort-unrated",
        Thumbnail,
        "評価順での未評価の位置",
        ["評価", "未評価", "並び", "ソート", "レーティング", "星"]
    ),
    entry!(
        "thumbnail/category-order",
        Thumbnail,
        "グリッドのカテゴリ表示順",
        ["表示順", "フォルダ", "画像", "動画", "アーカイブ"]
    ),
    entry!(
        "thumbnail/video-indicator",
        Thumbnail,
        "動画サムネイルの目印",
        ["再生アイコン", "左下バッジ", "非表示"]
    ),
    entry!(
        "thumbnail/video-hover-preview",
        Thumbnail,
        "動画のサムネイルにマウスを乗せると、音声なしで再生する",
        ["ホバー", "プレビュー", "無音", "マウス", "再生"]
    ),
    entry!(
        "thumbnail/audio-indicator",
        Thumbnail,
        "音声サムネイルの目印",
        ["音声", "音楽", "マーク", "左下バッジ", "非表示"]
    ),
    entry!(
        "thumbnail/page-count",
        Thumbnail,
        "本のページ数をサムネイルに表示する",
        ["本", "ページ数", "バッジ", "ZIP", "PDF", "画像フォルダ"]
    ),
    entry!(
        "thumbnail/resume-meter",
        Thumbnail,
        "本・動画・音声のサムネイルに前回の位置を表示",
        [
            "読書",
            "再生位置",
            "動画",
            "音声",
            "進捗",
            "メーター",
            "ZIP",
            "PDF"
        ]
    ),
    entry!(
        "thumbnail/idle-upgrade",
        Thumbnail,
        "アイドル時にキャッシュ由来のサムネイルを高画質化する",
        ["thumbnail", "画質", "高品質", "再デコード"]
    ),
    entry!(
        "thumbnail/click-selection",
        Thumbnail,
        "選択方式:",
        [
            "一覧のクリック選択",
            "クリック選択",
            "クリック",
            "チェック",
            "エクスプローラー",
            "複数選択",
            "選択済み項目",
            "もう一度",
            "開く",
            "余白",
            "ダブルクリック",
            "ダブルタップ",
            "親フォルダ"
        ]
    ),
    entry!(
        "thumbnail/cursor-wrap",
        Thumbnail,
        "カーソル移動をループする",
        ["矢印", "先頭", "末尾", "循環"]
    ),
    entry!(
        "thumbnail/selection-info",
        Thumbnail,
        "表示方法:",
        ["選択情報", "ツールチップ", "下部情報バー"]
    ),
    entry!(
        "thumbnail/details-selection-bar",
        Thumbnail,
        "詳細表示時の下部情報バー:",
        ["詳細表示", "列設定", "専用設定"]
    ),
    entry!(
        "thumbnail/details-name-colors",
        Thumbnail,
        "名前の色分け",
        [
            "詳細一覧",
            "名前",
            "色",
            "フォルダ",
            "本",
            "単体画像",
            "RAW",
            "動画",
            "音声",
            "Light",
            "Dark",
            "HEX",
            "カスタム",
            "既定",
            "コントラスト",
            "通常行",
            "交互行",
            "hover",
            "選択",
            "チェック",
            "切り取り"
        ]
    ),
    entry!(
        "thumbnail/tooltip-items",
        Thumbnail,
        "ツールチップに表示する項目:",
        ["ファイル名", "解像度", "コーデック", "場所", "日時"]
    ),
    entry!(
        "slideshow/interval",
        Slideshow,
        "ページ送り間隔:",
        ["スライドショー", "秒", "interval"]
    ),
    entry!(
        "slideshow/order",
        Slideshow,
        "順番:",
        [
            "一覧順",
            "ランダム",
            "シャッフル",
            "スライドショー",
            "random",
            "shuffle"
        ]
    ),
    entry!(
        "slideshow/continuous",
        Slideshow,
        "連結読みスライドショー:",
        ["待機時間", "スクロール時間", "スクロール量"]
    ),
    entry!(
        "slideshow/end-action",
        Slideshow,
        "フォルダの最後まで進んだら:",
        ["ループ", "次のフォルダ", "停止"]
    ),
    entry!(
        "capture/format",
        Capture,
        "保存形式",
        ["PNG", "JPEG", "JPG", "キャプチャ"]
    ),
    entry!(
        "clipboard-capture/image",
        ClipboardCapture,
        "画像がコピーされたら自動で保存する",
        [
            "クリップボード",
            "clipboard",
            "コピー",
            "画像",
            "自動保存",
            "監視"
        ]
    ),
    entry!(
        "clipboard-capture/folder",
        ClipboardCapture,
        "保存先フォルダ",
        [
            "クリップボード",
            "clipboard",
            "保存場所",
            "出力先",
            "既定に戻す"
        ]
    ),
    entry!(
        "clipboard-capture/html",
        ClipboardCapture,
        "ページ (HTML) がコピーされたら、含まれる画像を選んで保存できるようにする",
        ["クリップボード", "HTML", "ページ", "画像", "コピー", "監視"]
    ),
    entry!(
        "browser-integration/enabled",
        BrowserIntegration,
        "ブラウザ連携を使う",
        [
            "ブラウザ",
            "Chrome",
            "Edge",
            "連携",
            "登録",
            "解除",
            "mIV で見る"
        ]
    ),
    entry!(
        "browser-integration/folder",
        BrowserIntegration,
        "ブラウザ閲覧の保存先",
        ["ブラウザ", "保存先", "保存場所", "フォルダ", "既定に戻す"]
    ),
    entry!(
        "capture/folder",
        Capture,
        "保存先フォルダ",
        ["保存場所", "出力先", "directory", "capture"]
    ),
    entry!(
        "bake-stage/matrix",
        BakeStage,
        "書き出しの焼き込み",
        [
            "製本",
            "エクスポート",
            "外部ツール",
            "AI アップスケール",
            "カラー化",
            "ポストフィルタ",
            "スマートシャープ",
            "LUT",
            "どこまで"
        ]
    ),
    entry!(
        "lut/manage",
        CreativeLut,
        ".cube LUTを追加…",
        ["3D LUT", "ルック", "色", "カラー", "creative"]
    ),
    entry!(
        "lut/display-name",
        CreativeLut,
        "表示名:",
        ["LUT名", "登録解除", "プリセット"]
    ),
    entry!(
        "menu/layout",
        MenuLayout,
        "メニューバーの上位メニューと固定項目の表示順を変更します。登録済みお気に入り、タグ一覧、更新確認など状態で変わる項目は固定位置に残ります。",
        [
            "通常メニュー",
            "メニューバー",
            "表示",
            "非表示",
            "並べ替え",
            "順番"
        ]
    ),
    entry!(
        "context-menu/layout",
        ContextMenuLayout,
        "確認する表示場面",
        [
            "右クリックメニュー",
            "コンテキストメニュー",
            "区切り線",
            "余白",
            "ファイル",
            "表示",
            "非表示",
            "並べ替え",
            "シャッフル",
            "ランダム",
            "shuffle",
            "random"
        ]
    ),
    entry!(
        "parallelism/mode",
        Parallelism,
        "手動",
        ["自動", "スレッド", "CPU", "並列", "parallel"]
    ),
    entry!(
        "raw-develop/settings",
        RawDevelop,
        "同時現像数:",
        [
            "RAW",
            "現像",
            "明るさ",
            "プレビュー",
            "補正しない",
            "LibRaw",
            "メモリ"
        ]
    ),
    entry!(
        "parallelism/pdf",
        Parallelism,
        "PDF の同時処理数",
        ["PDF", "同時", "プロセス", "メモリ", "次回起動"]
    ),
    entry!(
        "parallelism/music_bass",
        Parallelism,
        "音楽のベースと調の解析",
        [
            "音楽",
            "ベース",
            "調",
            "解析",
            "CPU",
            "スレッド",
            "少なめ",
            "多め",
            "解析しない",
            "music",
            "bass"
        ]
    ),
    entry!(
        "prefetch/full-image",
        Prefetch,
        "フルサイズ画像の先読み",
        ["前の画像", "次の画像", "prefetch"]
    ),
    entry!(
        "prefetch/thumbnail",
        Prefetch,
        "サムネイルの先読み",
        ["前のページ", "次のページ", "GPU"]
    ),
    entry!(
        "prefetch/ai",
        Prefetch,
        "AI・カラー化の先読み",
        [
            "アップスケール",
            "ノイズ除去",
            "デノイズ",
            "denoise",
            "colorize"
        ]
    ),
    entry!(
        "prefetch/retained-ai-count",
        Prefetch,
        "最大枚数:",
        ["AI 結果", "CPU メモリ", "保持", "RAM"]
    ),
    entry!(
        "prefetch/retained-ai-memory",
        Prefetch,
        "最大 CPU メモリ (RAM):",
        ["AI キャッシュ", "容量", "MB"]
    ),
    entry!(
        "prefetch/ai-size-limit",
        Prefetch,
        "AI 処理のサイズ上限",
        [
            "長辺",
            "短辺",
            "アップスケール",
            "白黒漫画モデル",
            "MangaJaNai",
            "ノイズ除去",
            "デノイズ",
            "denoise",
            "pixel"
        ]
    ),
    entry!(
        "gpu-memory/limit",
        GpuMemory,
        "上限:",
        ["GPU メモリ", "VRAM", "容量", "無制限"]
    ),
    entry!(
        "gpu-memory/ai-upscale-resident-limit",
        GpuMemory,
        "AI の拡大モデルを読み込んだままにする数:",
        [
            "AI",
            "アップスケール",
            "モデル",
            "GPU メモリ",
            "読み込み直し",
            "保持",
            "上限",
            "最大 5 つ"
        ]
    ),
    entry!(
        "ai-backend/upscale-models",
        AiBackend,
        crate::ui_dialogs::user_upscale_models::UPSCALE_MODELS_HEADING,
        [
            "AI",
            "ONNX",
            "持ち込み",
            "追加",
            "名前",
            "削除",
            "フォルダ",
            "登録",
            "モデル"
        ]
    ),
    entry!(
        "ai-backend/upscale-select",
        AiBackend,
        "条件でモデルを選ぶ",
        [
            "AI",
            "モデル",
            "条件",
            "長辺",
            "短辺",
            "画素数",
            "写真",
            "イラスト",
            "漫画",
            "3D CG",
            "2xNomosUni",
            "2 倍"
        ]
    ),
    entry!(
        "ai-backend/backend",
        AiBackend,
        "バックエンド:",
        [
            "DirectML",
            "TensorRT",
            "NVIDIA",
            "GPU",
            "AI",
            "アップスケール",
            "ノイズ除去",
            "デノイズ",
            "denoise"
        ]
    ),
    entry!(
        "ai-backend/tensorrt-pack",
        AiBackend,
        "TensorRT",
        ["パック", "ダウンロード", "削除", "engine", "CUDA"]
    ),
    entry!(
        "ai-caption/manage",
        AiCaption,
        "AI 説明文",
        [
            "Qwen",
            "Vulkan",
            "モデル",
            "GPU",
            "VRAM",
            "ダウンロード",
            "削除"
        ]
    ),
    entry!(
        "ai-tagging/manage",
        AiTagging,
        "AI タグ付け",
        [
            "haruka-tagger",
            "自動タグ",
            "モデル",
            "ダウンロード",
            "削除",
            "フォルダ"
        ]
    ),
    entry!(
        "ai-tagging/threshold-general",
        AiTagging,
        "一般のしきい値",
        ["general", "確からしさ", "AI タグ"]
    ),
    entry!(
        "ai-tagging/threshold-character",
        AiTagging,
        "キャラクターのしきい値",
        ["character", "確からしさ", "AI タグ"]
    ),
    entry!(
        "ai-tagging/threshold-copyright",
        AiTagging,
        "作品名のしきい値",
        ["copyright", "確からしさ", "AI タグ"]
    ),
    entry!(
        "ai-tagging/cap-general",
        AiTagging,
        "一般の上限",
        ["general", "表示数", "AI タグ"]
    ),
    entry!(
        "ai-tagging/cap-character",
        AiTagging,
        "キャラクターの上限",
        ["character", "表示数", "AI タグ"]
    ),
    entry!(
        "ai-tagging/cap-copyright",
        AiTagging,
        "作品名の上限",
        ["copyright", "表示数", "AI タグ"]
    ),
    entry!(
        "ai-tagging/name-mode",
        AiTagging,
        "名前の表示",
        ["日本語名", "英語", "両方", "AI タグ"]
    ),
    entry!(
        "ai-tagging/dictionary-reload",
        AiTagging,
        "辞書を読み直す",
        ["日本語名", "再読み込み", "AI タグ"]
    ),
    entry!(
        "ai-tagging/dictionary-folder",
        AiTagging,
        "上書きの辞書のフォルダを開く",
        ["ja-overrides.json", "日本語名", "付けないタグ", "AI タグ"]
    ),
    entry!(
        "depth-addon/manage",
        DepthAddon,
        "3D 写真の追加モデル",
        ["3D", "奥行き", "深度", "モデル", "ダウンロード", "削除"]
    ),
    entry!(
        "stem-addon/manage",
        StemAddon,
        "パート別の音量の追加モデル",
        ["歌だけ", "4 パート", "モデル", "ダウンロード", "削除"]
    ),
    entry!(
        "manga-addon/manage",
        MangaAddon,
        "白黒漫画モデル",
        [
            "MangaJaNai",
            "TensorRT",
            "エンジン",
            "漫画",
            "高画質",
            "モデル",
            "ダウンロード",
            "削除"
        ]
    ),
    entry!(
        "sana-colorize-addon/manage",
        SanaColorizeAddon,
        "AI 着色モデル",
        ["Sana", "カラー化", "漫画", "モデル", "ダウンロード", "削除"]
    ),
    entry!(
        "light-v6-colorize-addon/manage",
        SanaColorizeAddon,
        "AI 着色モデル (V6)",
        [
            "LightV6",
            "manga-light-colorizer",
            "カラー化",
            "漫画",
            "モデル",
            "ダウンロード",
            "削除"
        ]
    ),
    entry!(
        "editing-addon/manage",
        EditingAddon,
        "編集用追加ファイル",
        [
            "追加パック",
            "フォント",
            "被写体分離",
            "ダウンロード",
            "オノマトペ"
        ]
    ),
    entry!(
        "cache/mode",
        Cache,
        "モード",
        ["Off", "Auto", "Always", "サムネイルキャッシュ"]
    ),
    entry!(
        "cache/book-cover-only",
        Cache,
        "本 (ZIP・PDF など) は表紙のサムネイルだけ保存する",
        [
            "表紙",
            "本棚",
            "代表画像",
            "先頭ページ",
            "容量",
            "RAW",
            "ページの寸法"
        ]
    ),
    entry!(
        "cache/auto-time",
        Cache,
        "時間しきい値 (decode + display の合計がこれ以上ならキャッシュ):",
        ["ミリ秒", "ms", "速度", "decode"]
    ),
    entry!(
        "cache/auto-size",
        Cache,
        "サイズしきい値 (このサイズ以上は無条件キャッシュ):",
        ["MB", "容量", "画像サイズ"]
    ),
    entry!(
        "cache/auto-kinds",
        Cache,
        "既存 .webp は常にキャッシュ (処理が重いため推奨)",
        ["WebP", "PDF", "ZIP", "常にキャッシュ"]
    ),
    entry!(
        "cache/edit-preview",
        Cache,
        "編集結果をサムネイル一覧に保持する",
        ["プレビューキャッシュ", "派生 WebP", "編集", "容量上限"]
    ),
    entry!(
        "cache/archive-handling",
        Cache,
        "RAR / 7z / LZH の処理",
        ["対応アーカイブ", "変換", "無視"]
    ),
    entry!(
        "cache/epub-handling",
        Cache,
        "EPUB の処理",
        ["確認", "PDF に変換", "無視"]
    ),
    entry!(
        "cache/archive-limit",
        Cache,
        "容量上限を有効にする",
        ["変換済みアーカイブ", "キャッシュ", "無制限", "MB"]
    ),
    entry!(
        "cache/stem-limit",
        Cache,
        "分けた音",
        ["容量上限を有効にする", "キャッシュ", "無制限", "MB", "管理"]
    ),
    entry!(
        "folder/organize-destinations",
        Folder,
        "ファイル整理先",
        [
            "コピー",
            "移動",
            "登録",
            "表示名",
            "パス",
            "順序",
            "場所",
            "表示",
            "Remote",
            "メニュー"
        ]
    ),
    entry!(
        "folder/hidden-files",
        Folder,
        "隠しファイル・フォルダを表示する",
        ["hidden", "不可視", "システムファイル"]
    ),
    entry!(
        "folder/thumbnail-sort",
        Folder,
        "代表画像の選択基準",
        ["フォルダサムネイル", "並び順", "ソート"]
    ),
    entry!(
        "folder/thumbnail-layout",
        Folder,
        "表示する枚数",
        [
            "最大 4 枚",
            "1 枚",
            "フォルダサムネイル",
            "フォルダのサムネイル",
            "代表画像",
            "固定",
            "表紙範囲"
        ]
    ),
    entry!(
        "folder/thumbnail-depth",
        Folder,
        "サブフォルダ探索階層:",
        ["深さ", "代表画像", "再帰"]
    ),
    entry!(
        "folder/skip-empty",
        Folder,
        "空フォルダのスキップ上限:",
        ["Ctrl", "フォルダ移動", "画像なし"]
    ),
    entry!(
        "folder/restore-cursor-on-revisit",
        Folder,
        "フォルダに入り直したとき、前回のカーソル位置を復元する",
        ["再訪", "先頭", "スクロール", "復元", "フォルダ移動"]
    ),
    entry!(
        "folder/edit-restore",
        Folder,
        "コピー・移動したファイルの編集内容を復元するか確認する",
        ["編集内容", "復元", "コピー", "移動", "照合"]
    ),
    entry!(
        "folder/delete-confirmation",
        Folder,
        "ごみ箱へ移すときは削除前の確認を省略する",
        ["削除", "確認", "削除確認", "ゴミ箱", "完全削除", "delete"]
    ),
    entry!(
        "folder/backup",
        Folder,
        "フォルダに補正・マスク設定のバックアップを保存する",
        [
            "mimageviewer.dat",
            "sidecar",
            "サイドカー",
            "設定バックアップ"
        ]
    ),
    entry!(
        "folder/tag-backup",
        Folder,
        "フォルダにタグのバックアップを保存する",
        ["tag", "タグ", "sidecar", "mimageviewer.dat"]
    ),
    entry!(
        "folder/stack-script",
        Folder,
        "分類ルールをスクリプト (カスタム) で行う",
        ["スタック", "Rhai", "正規表現", "stack_rules"]
    ),
    entry!(
        "book/root",
        Book,
        "本棚の保存先",
        ["製本", "保存先フォルダ", "books", "本"]
    ),
    entry!(
        "duplicate/archive-folder",
        DuplicateFiles,
        "同名のフォルダと本 (ZIP/PDF/EPUB/RAR/7z/LZH) がある場合",
        [
            "重複",
            "同名",
            "archive",
            "本を表示",
            "フォルダを表示",
            "両方表示",
            "本側をスキップ"
        ]
    ),
    entry!(
        "duplicate/zip-archive",
        DuplicateFiles,
        "同名の ZIP/CBZ と RAR/7z/LZH がある場合、ZIP/CBZ だけ表示",
        ["重複", "優先", "archive"]
    ),
    entry!(
        "duplicate/epub-pdf",
        DuplicateFiles,
        "同名の EPUB と PDF がある場合、PDF だけ表示",
        ["重複", "優先", "本"]
    ),
    entry!(
        "duplicate/video-image",
        DuplicateFiles,
        "同名の動画・音声がある画像を省略",
        ["重複", "動画", "音声", "sidecar", "サイドカー"]
    ),
    entry!(
        "duplicate/image-priority",
        DuplicateFiles,
        "同名の画像が複数拡張子で存在する場合、優先度で選択",
        ["拡張子", "優先順位", "JPEG", "PNG", "WebP"]
    ),
    entry!(
        "exif/hidden-tags",
        ExifDisplay,
        "メタデータパネルで非表示にする EXIF タグを選択します。",
        ["Image Info", "メタデータ", "タグ", "非表示"]
    ),
    entry!(
        "exif/custom-tag",
        ExifDisplay,
        "カスタム追加:",
        ["MakerNote", "内部名", "EXIF タグ"]
    ),
    entry!(
        "spread/top-bar-name-display",
        SpreadMode,
        "上部バーの名前表示",
        ["フルパス", "名前", "ファイル名", "ウィンドウ", "画像", "本"]
    ),
    entry!(
        "spread/chrome-suppression",
        SpreadMode,
        crate::ui_helpers::FULLSCREEN_CHROME_SUPPRESSION_SETTING_LABEL,
        [
            "F11",
            "固定",
            "ロック",
            "上部バー",
            "下部バー",
            "ストリップ",
            "左右のパネル",
            "右情報パネル",
            "左パネル",
            "ナビゲータ"
        ]
    ),
    entry!(
        "spread/side-panels",
        SpreadMode,
        "左右パネルの表示",
        ["サイドパネル", "ホバー", "クリック"]
    ),
    entry!(
        "spread/image-margin-color",
        SpreadMode,
        "画像の余白色",
        [
            "フルスクリーン",
            "背景色",
            "余白",
            "サムネイル",
            "黒",
            "灰",
            "白",
            "RGB"
        ]
    ),
    entry!(
        "spread/video-margin-color",
        SpreadMode,
        "動画の余白色",
        [
            "フルスクリーン",
            "背景色",
            "レターボックス",
            "黒",
            "灰",
            "白",
            "RGB"
        ]
    ),
    entry!(
        "spread/manual-nav-wrap",
        SpreadMode,
        "先頭 / 末尾でさらに送ったとき",
        [
            "反対側の端へ移る (ループ)",
            "止まる",
            "末尾から次のフォルダ・本へ進む",
            "先頭から前、末尾から次のフォルダ・本へ移る",
            "前の本 戻る",
            "次の本",
            "次のフォルダ",
            "末尾",
            "進む",
            "前後移動",
            "手動",
            "折り返し",
            "画像",
            "動画",
            "音声",
            "wrap"
        ]
    ),
    entry!(
        "spread/boundary-notice",
        SpreadMode,
        "先頭 / 末尾の案内を表示",
        ["境界", "最初", "最後", "通知"]
    ),
    entry!(
        "spread/processing-status",
        SpreadMode,
        "処理状況を表示",
        ["読込中", "AI 処理", "消去補完", "ステータス"]
    ),
    entry!(
        "spread/prefetch-status",
        SpreadMode,
        "先読み状況を表示",
        ["AI 先読み", "進捗", "前後ページ", "ステータス"]
    ),
    entry!(
        "spread/progress-style",
        SpreadMode,
        "進み具合の表示",
        ["標準", "控えめ", "進捗", "細い線"]
    ),
    entry!(
        "spread/page-layout",
        SpreadMode,
        "デフォルトのページ構成",
        ["単ページ", "見開き", "比較", "構成"]
    ),
    entry!(
        "spread/page-layout-plain-folders",
        SpreadMode,
        "通常フォルダにも既定のページ構成を使う",
        [
            "通常フォルダ",
            "見開き",
            "既定",
            "ページ構成",
            "本として扱わない"
        ]
    ),
    entry!(
        "spread/document-direction",
        SpreadMode,
        "PDF / EPUB の右開き指定に従う",
        ["PDF", "EPUB", "右開き", "綴じ方向"]
    ),
    entry!(
        "spread/remember-adjustment",
        SpreadMode,
        "見開きの調整を本ごとに記憶する",
        ["見開き", "1ページずらし", "Ctrl", "保存", "復元", "記憶"]
    ),
    entry!(
        "spread/final-cover",
        SpreadMode,
        "末尾に表紙を添える",
        ["表紙", "末尾", "見開き", "本ごとの設定"]
    ),
    entry!(
        "spread/auto-view-trim",
        SpreadMode,
        "自動余白カットを標準で有効にする",
        ["トリム", "余白", "自動", "既定", "本ごとの設定", "回転"]
    ),
    entry!(
        "spread/page-turn-animation",
        SpreadMode,
        "ページめくりアニメーション",
        [
            "紙めくり",
            "スライドショー",
            "時間",
            "演出",
            "animation",
            "先頭",
            "末尾",
            "実効配置"
        ]
    ),
    entry!(
        "spread/singleton-placement",
        SpreadMode,
        "見開き先頭の単ページを片側に配置",
        [
            "単ページ",
            "先頭",
            "末尾",
            "片側",
            "本ごとの設定",
            "ページめくり",
            "アニメーション",
            "本来の側",
            "実効配置",
            "無効化",
            "保存済み設定",
            "連結読み",
            "mIV Remote"
        ]
    ),
    entry!(
        "spread/page-alone",
        SpreadMode,
        "表紙の次のページを単独で表示",
        ["最終ページ", "白い相方", "見開き", "本ごとの設定"]
    ),
    entry!(
        "spread/reading-flow",
        SpreadMode,
        "デフォルトの連結方式",
        ["連結読み", "縦", "横", "flow"]
    ),
    entry!(
        "spread/direction",
        SpreadMode,
        "横連結の方向",
        ["右から左", "左から右", "RTL", "LTR", "読み方向"]
    ),
    entry!(
        "spread/fit-cycle",
        SpreadMode,
        "フィット循環に含めるモード",
        ["切り替え", "リング", "ジェスチャ", "0キー", "倍率"]
    ),
    entry!(
        "spread/fit",
        SpreadMode,
        "ズーム/フィット",
        ["拡大", "縮小", "倍率", "zoom"]
    ),
    entry!(
        "spread/page-start-position",
        SpreadMode,
        "ページ切替後の表示位置",
        [
            "中央",
            "読み始め",
            "上端",
            "右端",
            "左端",
            "はみ出す",
            "初期位置"
        ]
    ),
    entry!(
        "spread/specified-scale",
        SpreadMode,
        "指定サイズ",
        [
            "幅",
            "高さ",
            "％",
            "%",
            "px",
            "point",
            "サイズ",
            "余白",
            "5倍",
            "最大倍率",
            "共通",
            "20倍"
        ]
    ),
    entry!(
        "spread/no-upscale",
        SpreadMode,
        "拡大しない",
        ["自動フィット", "倍率制限"]
    ),
    entry!(
        "spread/no-downscale",
        SpreadMode,
        "縮小しない",
        ["自動フィット", "倍率制限"]
    ),
    entry!(
        "spread/anime-limit",
        SpreadMode,
        "元画像範囲の長辺",
        ["アニメ塗り拡大", "サイズ上限", "upscale"]
    ),
    entry!(
        "spread/seek-bar",
        SpreadMode,
        "下部ページシークバーを固定表示",
        ["ページバー", "下部バー", "固定"]
    ),
    entry!(
        "spread/seek-strip",
        SpreadMode,
        "ページシークバーにサムネイル列を表示",
        [
            "静止画",
            "漫画",
            "サムネイル",
            "高さ",
            "最大",
            "大",
            "中",
            "小",
            "最小",
            "個別",
            "px",
            "表示倍率"
        ]
    ),
    entry!(
        "spread/seek-preview",
        SpreadMode,
        "マウスオーバーのサムネイル",
        ["静止画", "プレビュー", "サムネイル列", "常に表示"]
    ),
    entry!(
        "spread/seek-preview-size",
        SpreadMode,
        "シーク位置プレビューの大きさ",
        [
            "静止画",
            "シーク",
            "サムネイル",
            "最小",
            "小",
            "中",
            "大",
            "最大",
            "px",
            "個別"
        ]
    ),
    entry!(
        "spread/seek-bar-with-strip",
        SpreadMode,
        "サムネイル列表示中の通常シークバー",
        ["静止画", "ページシークバー", "表示しない"]
    ),
    entry!(
        "spread/seek-direction",
        SpreadMode,
        "ページシークバーの方向",
        ["読み方向", "先頭", "末尾"]
    ),
    entry!(
        "spread/seek-page-label-position",
        SpreadMode,
        "シークバー横のページ数の位置",
        ["ページ番号", "方向に合わせる", "右に固定", "左に固定"]
    ),
    entry!(
        "spread/cursor-direction",
        SpreadMode,
        "カーソルキー左右の方向",
        ["矢印キー", "左右キー", "ページ移動"]
    ),
    entry!(
        "spread/up-down-key-action",
        SpreadMode,
        "上下キー",
        ["矢印キー", "修飾なし", "ページ送り", "ページ内スクロール"]
    ),
    entry!(
        "spread/wheel-action",
        SpreadMode,
        "通常のホイール",
        [
            "マウスホイール",
            "ページ送り",
            "ページ内スクロール",
            "スクロール＋ページ送り",
            "ズーム",
            "拡大",
            "縮小"
        ]
    ),
    entry!(
        "spread/wheel-zoom-step",
        SpreadMode,
        "ホイールでの拡大・縮小の刻み",
        [
            "ホイール",
            "拡大",
            "縮小",
            "刻み",
            "倍率",
            "ズーム",
            "Ctrl",
            "5%",
            "10%",
            "20%",
            "30%",
            "50%",
            "100%"
        ]
    ),
    entry!(
        "spread/plane-view-lens",
        SpreadMode,
        "魚眼のレンズ",
        [
            "魚眼ズーム",
            "魚眼レンズ",
            "等距離",
            "立体射影",
            "等立体角",
            "ズーム",
            "拡大",
            "縮小",
            "Ctrl",
            "Shift",
            "ホイール",
            "fisheye"
        ]
    ),
    entry!(
        "spread/n-scroll-order",
        SpreadMode,
        "N 字スクロールの順序",
        [
            "ページ内スクロール",
            "読み順",
            "縦優先",
            "横優先",
            "N 字",
            "Z 字"
        ]
    ),
    entry!(
        "spread/smooth-page-scroll",
        SpreadMode,
        "ページ内のスクロールを滑らかに動かす",
        ["滑らか", "スムーズ", "N 字", "Z 字", "キー", "ホイール"]
    ),
    entry!(
        "spread/bound-drag-pan",
        SpreadMode,
        "閲覧時のドラッグ移動を画像の端までに制限する",
        ["ドラッグ", "パン", "移動", "端", "制限", "余白"]
    ),
    entry!(
        "spread/n-scroll-step",
        SpreadMode,
        "順に読む操作 (N 字 / Z 字) 1 回",
        [
            "ページ内スクロール",
            "スクロール量",
            "移動量",
            "割合",
            "%",
            "K",
            "J"
        ]
    ),
    entry!(
        "spread/n-scroll-wrap-step",
        SpreadMode,
        "列 / 段を替えるときは別の移動量にする",
        [
            "列",
            "段",
            "折り返し",
            "重なり",
            "N 字",
            "Z 字",
            "ページ内スクロール",
            "スクロール量",
            "移動量",
            "割合",
            "%",
            "K",
            "J"
        ]
    ),
    entry!(
        "spread/top-bar",
        SpreadMode,
        "上部情報バーを固定表示",
        ["上部バー", "固定", "情報"]
    ),
    entry!(
        "spread/bar-gap",
        SpreadMode,
        "固定バーと表示内容の間隔",
        ["画像", "映像", "余白", "gap", "px"]
    ),
    entry!(
        "spread/page-number",
        SpreadMode,
        "ページ番号を常時表示",
        ["ページ数", "右下", "overlay"]
    ),
    entry!(
        "spread/keep-fullscreen",
        SpreadMode,
        "メインに戻ったらフルスクリーンへ復帰",
        ["Alt+Tab", "フォーカス", "fullscreen"]
    ),
    entry!(
        "spread/cursor-hide",
        SpreadMode,
        "マウスカーソルを隠すまで",
        ["ポインター", "非表示", "秒"]
    ),
    entry!(
        "spread/panorama-projection",
        SpreadMode,
        "投影方式",
        [
            "360",
            "パノラマ",
            "魚眼",
            "立体射影",
            "等距離",
            "等立体角",
            "リトルプラネット",
            "projection",
            "panorama",
            "fisheye"
        ]
    ),
    entry!(
        "spread/page-jump-steps",
        SpreadMode,
        "複数ページ移動の数",
        [
            "複数ページ",
            "ページ移動",
            "10 ページ",
            "100 ページ",
            "500 ページ",
            "小中大"
        ]
    ),
    entry!(
        "spread/page-jump",
        SpreadMode,
        "ページジャンプ量",
        ["Shift", "割合", "固定ページ数"]
    ),
    entry!(
        "spread/spread-gap",
        SpreadMode,
        "見開きのページ間隔",
        ["ページ間", "余白", "gap"]
    ),
    entry!(
        "spread/continuous-gap",
        SpreadMode,
        "連結読みのページ間隔",
        ["ページ間", "余白", "gap"]
    ),
    entry!(
        "spread/continuous-scroll",
        SpreadMode,
        "スクロール量 (連結読み・ページ内スクロール)",
        [
            "ホイール",
            "マウスホイール",
            "矢印キー",
            "D-pad",
            "スティック"
        ]
    ),
    entry!(
        "resume/modes",
        PlaybackResume,
        "一覧から開く",
        [
            "続きから",
            "先頭から",
            "最初から",
            "動画",
            "音声",
            "ZIP",
            "PDF"
        ]
    ),
    entry!(
        "resume/video-audio",
        PlaybackResume,
        "動画・音声の再生位置",
        ["すべてクリア", "レジューム", "記憶", "履歴", "resume"]
    ),
    entry!(
        "resume/book",
        PlaybackResume,
        "本 (フォルダ / ZIP / PDF) の読書位置",
        ["すべてクリア", "続き", "記憶"]
    ),
    entry!(
        "resume/history-enabled",
        PlaybackResume,
        "手動で開いた本・動画・音声を閲覧履歴に記録する",
        ["history", "最近見た", "閲覧履歴"]
    ),
    entry!(
        "resume/history-limit",
        PlaybackResume,
        "保持件数:",
        ["履歴件数", "最大", "記憶"]
    ),
    entry!(
        "resume/search-input-history-enabled",
        PlaybackResume,
        "検索欄の入力履歴を保存する",
        [
            "検索",
            "履歴",
            "入力履歴",
            "history",
            "コンテナ",
            "Everything"
        ]
    ),
    entry!(
        "resume/search-input-history-clear",
        PlaybackResume,
        "検索欄の入力履歴をすべて消去",
        ["検索", "履歴", "入力履歴", "history", "削除", "クリア"]
    ),
    entry!(
        "susie/enabled",
        SusiePlugins,
        "Susie 画像プラグインを有効にする",
        ["SPI", "plugin", "プラグイン"]
    ),
    entry!(
        "susie/parallel",
        SusiePlugins,
        "プラグインを並列実行する (推奨: ON)",
        ["ワーカー", "同時", "parallel"]
    ),
    entry!(
        "susie/folder-scan",
        SusiePlugins,
        "プラグインフォルダ:",
        ["再読み込み", "reload", "フォルダー", "ロード済み"]
    ),
    entry!(
        "indexer/offline-change-scan",
        IndexerSpeed,
        crate::ui_helpers::OFFLINE_CHANGE_SCAN_SETTING_LABEL,
        [
            "起動",
            "終了",
            "スキャン",
            "索引",
            "今すぐ確認",
            "検索",
            "offline"
        ]
    ),
    entry!(
        "indexer/speed",
        IndexerSpeed,
        "速度プロファイル",
        ["インデクサ", "index", "I/O", "High", "Low"]
    ),
    entry!(
        "tray/residency",
        TrayResidency,
        "アプリを閉じる代わりに、タスクトレイに常駐する",
        ["最小化", "閉じる", "常駐", "tray"]
    ),
    entry!(
        "tray/pause-indexer",
        TrayResidency,
        "常駐中はインデックス更新を一時停止する",
        ["pause", "スキャン", "ファイル監視"]
    ),
    entry!(
        "tray/startup",
        TrayResidency,
        "Windows の起動時の常駐",
        ["自動起動", "スタートアップ", "サインイン", "常駐"]
    ),
    entry!(
        "rating/xmp",
        Rating,
        "レーティングを XMP にも書き込む",
        ["評価", "星", "★", "xmp:Rating", "F1"]
    ),
    entry!(
        "update/automatic",
        UpdateCheck,
        "新バージョンを自動的に確認する",
        ["アップデート", "更新チェック", "GitHub", "version"]
    ),
    entry!(
        "update/releases",
        UpdateCheck,
        "リリース履歴を開く",
        ["変更履歴", "release", "バージョン"]
    ),
    entry!(
        "video/audio-output",
        Video,
        "音声の出力",
        [
            "出力機器",
            "オーディオ",
            "WASAPI",
            "排他",
            "サンプルレート",
            "スピーカー",
            "ヘッドホン",
            "Windows の共有"
        ]
    ),
    entry!(
        "video/hardware-decode",
        Video,
        "ハードウェアデコードを有効にする",
        ["GPU", "D3D11VA", "HEVC", "4K", "hardware"]
    ),
    entry!(
        "video/deinterlace",
        Video,
        "デインターレース",
        ["インターレース", "横縞", "bwdif"]
    ),
    entry!(
        "video/bar-visibility",
        Video,
        "再生画面のバー",
        [
            "上部情報バー",
            "下部シークバー",
            "シークストリップ",
            "固定表示",
            "鍵",
            "領域を確保",
            "余白",
            "マウスオーバーのサムネイル",
            "サムネイルストリップ表示中の通常シークバー"
        ]
    ),
    entry!(
        "video/click-play-pause",
        Video,
        "動画・音楽の画面のクリックで再生 / 一時停止する",
        [
            "クリック",
            "再生",
            "一時停止",
            "タップ",
            "音声",
            "音楽",
            "鍵盤",
            "スペクトラム"
        ]
    ),
    entry!(
        "video/time-millis",
        Video,
        "再生時間を小数点以下 3 桁まで表示する",
        [
            "動画",
            "音楽",
            "音声",
            "再生位置",
            "時間",
            "小数秒",
            "ミリ秒",
            "millis",
            "ms"
        ]
    ),
    entry!(
        "video/frame-jump-steps",
        Video,
        "複数フレーム移動の数",
        [
            "動画",
            "小",
            "中",
            "大",
            "コマ送り",
            "コマ戻し",
            "フレーム移動",
            "コマ数",
            "キー",
            "リング",
            "マウスジェスチャ",
            "マウスボタン",
            "ゲームパッド"
        ]
    ),
    entry!(
        "video/seek-steps",
        Video,
        "相対シークの秒数",
        [
            "動画",
            "音声",
            "小",
            "中",
            "大",
            "キー",
            "マウスボタン",
            "ゲームパッド",
            "タップ",
            "seek"
        ]
    ),
    entry!(
        "video/normal-wheel",
        Video,
        "動画・音声の通常ホイール",
        [
            "マウス",
            "ホイール",
            "前後のファイル",
            "音量",
            "割り当て",
            "シークバーの上のホイール",
            "上へ回すと右",
            "上へ回すと左",
            "1 回で動く幅:",
            "カーソル",
            "ピクセル",
            "wheel",
            "volume"
        ]
    ),
    entry!(
        "video/speed-cycle",
        Video,
        "速度の順送り",
        ["再生速度", "倍速", "speed", "cycle"]
    ),
    entry!("video/loop", Video, "ループ再生:", ["繰り返し", "loop"]),
    entry!(
        "video/start-muted",
        Video,
        "起動直後はミュートで開始",
        ["無音", "mute", "音量"]
    ),
    entry!(
        "video/default-volume",
        Video,
        "既定音量",
        ["ボリューム", "volume", "dB"]
    ),
    entry!(
        "video/seek-thumbnail-tolerance",
        Video,
        "シーク時のズレ許容 (秒)",
        ["プレビュー", "サムネイル", "速度", "位置", "seek"]
    ),
    entry!(
        "video/seek-strip-height",
        Video,
        "シークストリップの高さ",
        ["動画", "最大", "px", "カスタマイズ", "seek"]
    ),
    entry!(
        "video/seek-preview-size",
        Video,
        "シーク位置プレビューの大きさ",
        [
            "動画",
            "シーク",
            "サムネイル",
            "最小",
            "小",
            "中",
            "大",
            "最大",
            "px",
            "個別"
        ]
    ),
    entry!(
        "video/seek-strip-cycle",
        Video,
        "シークストリップをキーで切り替えるときに通す表示",
        ["動画", "波形", "全体", "周辺", "キー", "seek"]
    ),
    entry!(
        "video/seek-strip-interval",
        Video,
        "シークストリップの画像間隔",
        ["動画", "サムネイル", "見渡す", "大まか", "seek"]
    ),
    entry!(
        "video/seek-strip-waveform-span",
        Video,
        "音声波形で見渡す範囲",
        ["動画", "波形", "音声", "見渡す", "長時間", "seek"]
    ),
    entry!(
        "video/remote-streaming",
        Video,
        "リモート端末への動画配信を有効にする",
        ["リモート", "remote", "配信", "ストリーミング"]
    ),
    entry!(
        "video/effetune-input-limit",
        Video,
        "mIV Sound に渡す前に 0dB を超える音を抑える",
        ["音響調整", "OVERLOAD", "ピーク", "mIV Sound"]
    ),
    entry!(
        "video/effetune-auto-open",
        Video,
        "起動後の最初の動画再生で音響調整の窓を自動で開く",
        [
            "音響調整",
            "ビジュアライザー",
            "自動表示",
            "初回",
            "mIV Sound"
        ]
    ),
    entry!(
        "video/effetune-taskbar",
        Video,
        "音響調整の窓をタスクバーに表示する",
        ["音響調整", "タスクバー", "taskbar", "復元", "mIV Sound"]
    ),
    entry!(
        "video/effetune-minimized",
        Video,
        "メインウィンドウを最小化しても音響調整の窓を表示したままにする",
        ["音響調整", "ビジュアライザー", "最小化", "mIV Sound"]
    ),
    entry!(
        "video/normalize-cache",
        Video,
        "音量ノーマライズ測定値",
        ["LUFS", "音量均一", "測定", "クリア"]
    ),
    entry!(
        "video/sidecar-thumbnail",
        Thumbnail,
        "同名の画像をサムネイルに使う（動画・音声）",
        ["サイドカー", "sidecar", "動画サムネイル", "音声", "音楽"]
    ),
    entry!(
        "vst3/enabled",
        Vst3,
        "VST3 プラグイン処理を有効にする",
        ["音声", "エフェクト", "EQ", "LUFS", "チェーン", "スキャン"]
    ),
    entry!(
        "developer/diagnostics",
        Developer,
        "ログを zip にする",
        ["診断情報", "サポート", "エラーログ", "export"]
    ),
    entry!(
        "developer/performance-log",
        Developer,
        "性能ログを記録する (次回起動から有効)",
        ["perf", "重い", "カクつく", "パフォーマンス"]
    ),
];

/// AND 部分一致で検索し、設計上の優先順位とツリー順で返す。
pub(super) fn search_preferences(
    query: &str,
    tree_position: impl Fn(PreferencesPage) -> (&'static str, usize, usize),
) -> Vec<&'static PrefSearchEntry> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let normalized_query = query.trim().to_ascii_lowercase();
    let mut results = Vec::new();
    for (index, entry) in PREF_SEARCH_INDEX.iter().enumerate() {
        let title = entry.title.to_ascii_lowercase();
        let keywords: Vec<String> = entry
            .keywords
            .iter()
            .map(|keyword| keyword.to_ascii_lowercase())
            .collect();
        let (category, category_index, page_index) = tree_position(entry.page);
        let page = entry.page.label().to_ascii_lowercase();
        let category = category.to_ascii_lowercase();
        let all_match = terms.iter().all(|term| {
            title.contains(term)
                || keywords.iter().any(|keyword| keyword.contains(term))
                || page.contains(term)
                || category.contains(term)
        });
        if !all_match {
            continue;
        }
        let rank = if title.starts_with(&normalized_query) {
            0
        } else if terms.iter().all(|term| title.contains(term)) {
            1
        } else if terms.iter().all(|term| {
            title.contains(term) || keywords.iter().any(|keyword| keyword.contains(term))
        }) {
            2
        } else {
            3
        };
        results.push((rank, category_index, page_index, index, entry));
    }
    results.sort_by_key(|item: &(u8, usize, usize, usize, &PrefSearchEntry)| {
        (item.0, item.1, item.2, item.3)
    });
    results
        .into_iter()
        .map(|(_, _, _, _, entry)| entry)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn audio_output_terms_reach_the_video_audio_output_anchor() {
        for query in [
            "音声の出力",
            "出力機器",
            "オーディオ",
            "WASAPI",
            "排他",
            "サンプルレート",
            "スピーカー",
            "ヘッドホン",
        ] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.page == PreferencesPage::Video
                        && entry.anchor == "video/audio-output"),
                "{query}"
            );
        }
        assert!(anchors_in_pages_source(PAGES_SOURCE).contains(&"video/audio-output"));
    }

    #[test]
    fn folder_thumb_layout_search_uses_folder_layout_anchor() {
        for query in [
            "表示する枚数",
            "最大 4 枚",
            "フォルダサムネイル",
            "表紙範囲",
        ] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.page == PreferencesPage::Folder
                        && entry.anchor == "folder/thumbnail-layout")
            );
        }
    }

    #[test]
    fn upscale_resident_limit_search_uses_gpu_memory_anchor() {
        for query in ["AI", "GPU", "読み込み直し"] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.page == PreferencesPage::GpuMemory
                        && entry.anchor == "gpu-memory/ai-upscale-resident-limit")
            );
        }
    }

    #[test]
    fn settings_window_hints_match_window_titles_and_main_items_only() {
        for query in [
            "AI 連携",
            "AI連携",
            "MCP",
            "許可の範囲",
            "登録",
            "GPS",
            "AI 説明文を AI に見せる",
            "文字起こしを AI に見せる",
            "今開いている場所を AI に見せる",
            "設定の確認と変更を AI に任せる",
            "最近使った AI アプリ",
            "AI による変更",
        ] {
            assert_eq!(
                search_settings_windows(query),
                [SettingsWindow::AgentIntegration],
                "{query}"
            );
        }
        for query in [
            "リモート接続",
            "PIN",
            "pin 変更",
            "Tailscale",
            "すべての端末をログアウト",
        ] {
            assert_eq!(
                search_settings_windows(query),
                [SettingsWindow::RemoteConnection],
                "{query}"
            );
        }
        for query in ["", "  ", "GPU", "テーマ", "存在しない設定", "PIN 登録"] {
            assert!(search_settings_windows(query).is_empty(), "{query}");
        }
    }

    const PAGES_SOURCE: &str = include_str!("pages.rs");
    const PREFERENCES_SOURCE: &str = include_str!("../preferences.rs");
    const RAW_SETTINGS_SOURCE: &str = include_str!("../../ui_raw.rs");
    const NAME_COLORS_SOURCE: &str = include_str!("name_colors.rs");
    const FOLDER_BACKGROUND_SOURCE: &str = include_str!("folder_background.rs");
    const DEPTH_ADDON_SOURCE: &str = include_str!("../depth_addon.rs");
    const BROWSER_INTEGRATION_SOURCE: &str = include_str!("browser_integration.rs");
    const OPERATION_SCRIPT_SOURCE: &str = include_str!("operation_script.rs");

    #[test]
    fn same_name_folder_book_choice_queries_target_the_existing_anchor() {
        for query in [
            "本を表示",
            "フォルダを表示",
            "両方表示",
            "ZIP フォルダ",
            "本側をスキップ",
        ] {
            let results = search_preferences(query, |_| ("ファイル", 0, 0));
            let result = results
                .iter()
                .find(|entry| entry.anchor == "duplicate/archive-folder")
                .unwrap_or_else(|| panic!("same-name preference missing for {query}"));
            assert_eq!(result.page, PreferencesPage::DuplicateFiles);
            assert_eq!(
                result.title,
                "同名のフォルダと本 (ZIP/PDF/EPUB/RAR/7z/LZH) がある場合"
            );
        }
    }

    #[test]
    fn app_icon_color_search_finds_color_tray_and_pinning_setting() {
        for query in [
            "アイコン 色",
            "タスクバー ピン留め",
            "トレイ 色",
            "スカイブルー",
            "icon color",
        ] {
            let results = search_preferences(query, test_tree_position);
            let found = results
                .iter()
                .find(|entry| entry.anchor == "general/app-icon-color")
                .unwrap_or_else(|| panic!("application icon setting missing for {query}"));
            assert_eq!(found.page, PreferencesPage::General);
        }
    }

    fn anchors_in_pages_source(source: &str) -> Vec<&str> {
        source
            .split("anchored(")
            .skip(1)
            .filter_map(|rest| {
                let start = rest.find('"')? + 1;
                let end = rest[start..].find('"')? + start;
                Some(&rest[start..end])
            })
            .collect()
    }

    fn missing_pages(
        pages: &[PreferencesPage],
        entries: &[PrefSearchEntry],
    ) -> Vec<PreferencesPage> {
        let indexed: HashSet<_> = entries.iter().map(|entry| entry.page).collect();
        pages
            .iter()
            .copied()
            .filter(|page| !indexed.contains(page))
            .collect()
    }

    fn preference_page_variants_in_source(source: &str) -> Vec<&str> {
        let marker = "pub(crate) enum PreferencesPage {";
        let body = source
            .split_once(marker)
            .expect("PreferencesPage enum が preferences.rs にありません")
            .1;
        let body = body
            .split_once("\n}")
            .expect("PreferencesPage enum の終端がありません")
            .0;
        body.lines()
            .filter_map(|line| line.trim().strip_suffix(','))
            .filter(|name| {
                !name.is_empty()
                    && name
                        .chars()
                        .all(|character| character == '_' || character.is_ascii_alphanumeric())
            })
            .collect()
    }

    /// 変換対象形式の名前は、`ArchiveFormat` を単一の持ち主として 3 か所に出る:
    /// 設定ページの見出し (`page_cache` のリテラル)、この検索索引の title、そして
    /// `非表示 N 件` の内訳とその設定リンク (`ui_main::omitted_entries_breakdown_label`)。
    ///
    /// 前 2 つは `index_entries_are_unique_valid_and_placed_in_pages` が
    /// 「索引の title が pages.rs のソースに出ること」で結び付けている。ここでは残る 1 本、
    /// **索引の title が `ArchiveFormat` 由来の名前を使っていること**を固定する。
    /// これで形式を足したときに、内訳側だけが新しくなって設定ページと索引が古いまま、
    /// という分かれ方をしない。
    #[test]
    fn the_archive_handling_title_spells_the_formats_the_way_archive_format_does() {
        let labels = crate::archive_converter::ArchiveFormat::convertible_labels();
        let entry = PREF_SEARCH_INDEX
            .iter()
            .find(|entry| entry.anchor == "cache/archive-handling")
            .expect("cache/archive-handling が索引にありません");
        assert!(
            entry.title.contains(&labels),
            "索引の title `{}` が ArchiveFormat 由来の形式名 `{labels}` を含んでいません。
             形式を追加したら、設定ページの見出しと索引の title も同時に直すこと。",
            entry.title
        );
    }

    /// `PreferencesOpenRequest` の定数は、ページと anchor を手で組にして持っている。
    /// 項目を別ページへ移したときに定数だけ古くなると、導線が**黙って別ページへ着地する**
    /// (押した利用者には「設定が見つからない」としか見えない)。索引を正本として組を照合する。
    #[test]
    fn preferences_open_request_constants_point_at_indexed_anchors() {
        use super::super::{PreferencesOpenRequest, PreferencesPage};

        for request in [
            PreferencesOpenRequest::DUPLICATE_FILES,
            PreferencesOpenRequest::ARCHIVE_HANDLING,
            PreferencesOpenRequest::HIDDEN_FILES,
        ] {
            let Some(anchor) = request.anchor else {
                // ページ全体が答えになる導線。ページが実在することだけ確かめる。
                assert!(
                    PREF_SEARCH_INDEX
                        .iter()
                        .any(|entry| entry.page == request.page),
                    "{:?} に索引項目が 1 つもありません",
                    request.page
                );
                continue;
            };
            let entry = PREF_SEARCH_INDEX
                .iter()
                .find(|entry| entry.anchor == anchor)
                .unwrap_or_else(|| panic!("anchor `{anchor}` が索引にありません"));
            assert_eq!(
                entry.page, request.page,
                "anchor `{anchor}` は {:?} にありますが、定数は {:?} を指しています",
                entry.page, request.page
            );
        }

        // 上のループが空回りしていないことの保険 (variant を消したときに気付ける)。
        assert_eq!(
            PreferencesOpenRequest::ARCHIVE_HANDLING.page,
            PreferencesPage::Cache
        );
    }

    fn assert_call_contains_argument(source: &str, function: &str, expected_argument: &str) {
        let call_start = format!("{function}(");
        let arguments = source
            .split_once(call_start.as_str())
            .unwrap_or_else(|| panic!("呼び出し `{call_start}` がソースにありません"))
            .1;
        let mut depth = 1;
        for (index, character) in arguments.char_indices() {
            match character {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let arguments: String = arguments[..index]
                            .chars()
                            .filter(|character| !character.is_whitespace())
                            .collect();
                        assert!(
                            arguments.contains(expected_argument),
                            "呼び出し `{call_start}` の引数に `{expected_argument}` がありません"
                        );
                        return;
                    }
                }
                _ => {}
            }
        }
        panic!("呼び出し `{call_start}` に対応する閉じ括弧がありません");
    }

    #[test]
    fn page_anchor_calls_are_unique_across_preferences_sources() {
        let mut placed = HashSet::new();
        let mut duplicates = Vec::new();
        for anchor in anchors_in_pages_source(PAGES_SOURCE)
            .into_iter()
            .chain(anchors_in_pages_source(BROWSER_INTEGRATION_SOURCE))
            .chain(anchors_in_pages_source(OPERATION_SCRIPT_SOURCE))
        {
            if !placed.insert(anchor) {
                duplicates.push(anchor);
            }
        }
        assert!(
            duplicates.is_empty(),
            "環境設定の anchor 呼び出しが重複しています: {duplicates:?}"
        );
    }

    #[test]
    fn index_entries_are_unique_valid_and_placed_in_pages() {
        let mut anchors = HashSet::new();
        let placed: HashSet<_> = anchors_in_pages_source(PAGES_SOURCE)
            .into_iter()
            .chain(anchors_in_pages_source(BROWSER_INTEGRATION_SOURCE))
            .chain(anchors_in_pages_source(OPERATION_SCRIPT_SOURCE))
            .collect();
        for entry in PREF_SEARCH_INDEX {
            assert!(
                anchors.insert(entry.anchor),
                "検索索引で anchor が重複しています: {}",
                entry.anchor
            );
            assert!(!entry.title.is_empty(), "title が空です: {}", entry.anchor);
            if entry.anchor == "indexer/offline-change-scan" {
                // この項目はお気に入り編集と共有する描画 helper が表示文字列を所有する。
                assert_eq!(
                    entry.title,
                    crate::ui_helpers::OFFLINE_CHANGE_SCAN_SETTING_LABEL
                );
                assert!(
                    PAGES_SOURCE.contains("crate::ui_helpers::draw_offline_change_scan_setting(")
                );
            } else if entry.anchor == "spread/chrome-suppression" {
                assert_eq!(
                    entry.title,
                    crate::ui_helpers::FULLSCREEN_CHROME_SUPPRESSION_SETTING_LABEL
                );
                assert!(
                    PAGES_SOURCE
                        .contains("crate::ui_helpers::draw_fullscreen_chrome_suppression_setting(")
                );
            } else {
                let title_source = if entry.anchor == "ai-backend/upscale-models" {
                    assert_eq!(
                        entry.title,
                        crate::ui_dialogs::user_upscale_models::UPSCALE_MODELS_HEADING
                    );
                    assert!(PAGES_SOURCE.contains("crate::ui_dialogs::user_upscale_models::draw_management(ui, &mut state.user_models)"));
                    let source = include_str!("../user_upscale_models.rs");
                    assert!(source.contains("egui::RichText::new(UPSCALE_MODELS_HEADING)"));
                    source
                } else if entry.anchor == "raw-develop/settings" {
                    assert!(
                        PAGES_SOURCE
                            .contains("crate::ui_raw::draw_settings(ui, &mut state.settings)")
                    );
                    RAW_SETTINGS_SOURCE
                } else if entry.anchor.starts_with("browser-integration/") {
                    assert!(
                        PREFERENCES_SOURCE
                            .contains("PreferencesPage::BrowserIntegration => browser_integration::page(ui, state)")
                    );
                    BROWSER_INTEGRATION_SOURCE
                } else if entry.anchor == "extensions/operation-script" {
                    assert!(PREFERENCES_SOURCE.contains(
                        "PreferencesPage::OperationScript => operation_script::page(ui, state)"
                    ));
                    OPERATION_SCRIPT_SOURCE
                } else if entry.anchor == "manga-addon/manage" {
                    assert!(PAGES_SOURCE.contains(
                        "super::super::mangajanai_addon::draw_preferences(ui, &state.manga_view)"
                    ));
                    include_str!("../mangajanai_addon.rs")
                } else if matches!(
                    entry.anchor,
                    "sana-colorize-addon/manage" | "light-v6-colorize-addon/manage"
                ) {
                    let (model, view) = if entry.anchor == "sana-colorize-addon/manage" {
                        ("Sana", "sana_colorize_view")
                    } else {
                        ("LightV6", "light_v6_colorize_view")
                    };
                    let row_source = PAGES_SOURCE.split_once(entry.anchor).unwrap().1;
                    assert_call_contains_argument(
                        row_source,
                        "draw_ai_colorize_addon_preferences",
                        &format!("AiColorizeInputKind::{model}"),
                    );
                    assert!(
                        PAGES_SOURCE
                            .contains(&format!("AiColorizeInputKind::{model} => &state.{view}"))
                    );
                    assert_call_contains_argument(
                        PAGES_SOURCE,
                        "super::super::sana_colorize_addon::draw_preferences_for",
                        "ui,view,state.settings.ai_feature_mode,model",
                    );
                    include_str!("../sana_colorize_addon.rs")
                } else if entry.anchor == "stem-addon/manage" {
                    PREFERENCES_SOURCE
                } else if entry.anchor == "cache/stem-limit" {
                    include_str!("../stem_cache_manager.rs")
                } else if entry.anchor == "depth-addon/manage" {
                    assert!(PAGES_SOURCE.contains(
                        "super::super::depth_addon::draw_preferences(ui, &state.depth_view)"
                    ));
                    DEPTH_ADDON_SOURCE
                } else if entry.anchor == "ai-tagging/manage" {
                    assert!(PAGES_SOURCE.contains(
                        "super::super::tagger_addon::draw_preferences(ui, &state.tagger_view)"
                    ));
                    include_str!("../tagger_addon.rs")
                } else if entry.anchor == "file-types/categories" {
                    assert_eq!(entry.title, PreferencesPage::FileTypeVisibility.label());
                    assert!(PREFERENCES_SOURCE.contains("ui.heading(state.selected.label())"));
                    PREFERENCES_SOURCE
                } else if entry.anchor == "video/audio-output" {
                    assert!(PAGES_SOURCE.contains(
                        "super::audio_output::draw(ui, &mut state.settings, &mut state.audio_output_devices)"
                    ));
                    include_str!("audio_output.rs")
                } else if entry.anchor == "video/normal-wheel" {
                    let page_source = PAGES_SOURCE
                        .split_once("pub(super) fn page_video(")
                        .unwrap()
                        .1;
                    let anchored_source = page_source
                        .split_once("anchored(ui, state, \"video/normal-wheel\"")
                        .unwrap()
                        .1;
                    assert_call_contains_argument(
                        anchored_source,
                        "draw_video_normal_wheel_action_settings",
                        "ui,&mutstate.settings",
                    );
                    assert!(
                        PAGES_SOURCE
                            .contains("pub(crate) use super::operation_customize::controls::*;")
                    );
                    include_str!("operation_customize/controls.rs")
                } else if entry.anchor == "thumbnail/folder-background" {
                    assert!(PAGES_SOURCE.contains(
                        "super::folder_background::draw_settings(ui, &mut state.settings)"
                    ));
                    FOLDER_BACKGROUND_SOURCE
                } else if entry.anchor == "thumbnail/details-name-colors" {
                    assert!(
                        PAGES_SOURCE
                            .contains("super::name_colors::draw_settings(ui, &mut state.settings)")
                    );
                    NAME_COLORS_SOURCE
                } else {
                    PAGES_SOURCE
                };
                assert!(
                    title_source.contains(entry.title),
                    "title が pages.rs の表示文字列と一致しません: {} / {}",
                    entry.anchor,
                    entry.title
                );
            }
            let mut keywords = HashSet::new();
            for keyword in entry.keywords {
                assert!(
                    keywords.insert(keyword.to_ascii_lowercase()),
                    "keywords が重複しています: {} / {}",
                    entry.anchor,
                    keyword
                );
            }
            assert!(
                placed.contains(entry.anchor),
                "検索索引にある anchor が pages.rs の anchored 呼び出しにありません: {}",
                entry.anchor
            );
        }
    }

    #[test]
    fn all_page_list_covers_every_preferences_page_variant() {
        let source_variants: HashSet<String> =
            preference_page_variants_in_source(PREFERENCES_SOURCE)
                .into_iter()
                .map(str::to_owned)
                .collect();
        let listed_variants: HashSet<String> = PreferencesPage::ALL
            .iter()
            .map(|page| format!("{page:?}"))
            .collect();
        let missing: Vec<_> = source_variants.difference(&listed_variants).collect();
        let stale: Vec<_> = listed_variants.difference(&source_variants).collect();
        assert!(
            missing.is_empty() && stale.is_empty(),
            "PreferencesPage::ALL と列挙子が一致しません: ALL に不足={missing:?}, 存在しない値={stale:?}"
        );
    }

    #[test]
    fn every_page_anchor_is_indexed_and_every_page_has_an_entry() {
        let indexed: HashSet<_> = PREF_SEARCH_INDEX.iter().map(|entry| entry.anchor).collect();
        for anchor in anchors_in_pages_source(PAGES_SOURCE)
            .into_iter()
            .chain(anchors_in_pages_source(BROWSER_INTEGRATION_SOURCE))
            .chain(anchors_in_pages_source(OPERATION_SCRIPT_SOURCE))
        {
            assert!(
                indexed.contains(anchor),
                "pages.rs に置いた anchor が検索索引にありません: {anchor}"
            );
        }

        let missing = missing_pages(PreferencesPage::ALL, PREF_SEARCH_INDEX);
        assert!(
            missing.is_empty(),
            "検索 entry が 1 件もない PreferencesPage: {missing:?}"
        );
    }

    #[test]
    fn missing_page_check_reports_a_new_unindexed_page() {
        let indexed = [PrefSearchEntry {
            anchor: "test/general",
            page: PreferencesPage::General,
            title: "test",
            keywords: &[],
        }];
        let pages = [PreferencesPage::General, PreferencesPage::Font];
        assert_eq!(missing_pages(&pages, &indexed), vec![PreferencesPage::Font]);
    }

    fn test_tree_position(page: PreferencesPage) -> (&'static str, usize, usize) {
        let index = PreferencesPage::ALL
            .iter()
            .position(|candidate| *candidate == page)
            .unwrap();
        ("カテゴリ", 0, index)
    }

    #[test]
    fn top_bar_name_display_search_reaches_its_anchor() {
        for query in ["上部バー", "名前", "ファイル名"] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.anchor == "spread/top-bar-name-display"
                        && entry.page == PreferencesPage::SpreadMode),
                "{query}"
            );
        }
    }

    #[test]
    fn auto_view_trim_default_search_reaches_its_anchor() {
        for query in ["自動余白カット", "トリム 既定", "余白 回転"] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.anchor == "spread/auto-view-trim"
                        && entry.page == PreferencesPage::SpreadMode)
            );
        }
    }

    #[test]
    fn page_start_position_search_reaches_its_anchor() {
        for query in ["ページ切替後", "読み始め", "初期位置", "はみ出す 中央"] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.anchor == "spread/page-start-position"
                        && entry.page == PreferencesPage::SpreadMode)
            );
        }
    }

    #[test]
    fn plain_folder_spread_search_reaches_its_anchor() {
        for query in ["通常フォルダ", "見開き 既定", "ページ構成"] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.anchor == "spread/page-layout-plain-folders"
                        && entry.page == PreferencesPage::SpreadMode)
            );
        }
    }

    #[test]
    fn label_margin_settings_search_has_independent_anchors() {
        for (query, anchor) in [
            ("画像 余白色", "spread/image-margin-color"),
            ("動画 余白色", "spread/video-margin-color"),
            ("ページ数 右に固定", "spread/seek-page-label-position"),
            ("ページ数 左に固定", "spread/seek-page-label-position"),
        ] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(
                        |entry| entry.anchor == anchor && entry.page == PreferencesPage::SpreadMode
                    ),
                "{query}: {anchor}"
            );
        }
    }

    #[test]
    fn effetune_taskbar_search_matches_the_build_flavor() {
        let result = search_preferences("mIV Sound タスクバー", test_tree_position);
        assert_eq!(
            result.first().map(|entry| entry.anchor),
            Some("video/effetune-taskbar")
        );
    }

    #[test]
    fn effetune_minimized_search_matches_the_build_flavor() {
        let result = search_preferences("mIV Sound 最小化", test_tree_position);
        assert_eq!(
            result.first().map(|entry| entry.anchor),
            Some("video/effetune-minimized")
        );
    }

    #[test]
    fn effetune_auto_open_search_matches_the_build_flavor() {
        let result = search_preferences("mIV Sound 自動表示", test_tree_position);
        assert_eq!(
            result.first().map(|entry| entry.anchor),
            Some("video/effetune-auto-open")
        );
    }

    #[test]
    fn title_prefix_precedes_title_substring() {
        let results = search_preferences("表示", test_tree_position);
        let prefix = results
            .iter()
            .position(|entry| entry.title.starts_with("表示"))
            .unwrap();
        let substring = results
            .iter()
            .position(|entry| !entry.title.starts_with("表示") && entry.title.contains("表示"))
            .unwrap();
        assert!(prefix < substring);
    }

    #[test]
    fn search_uses_and_ascii_case_insensitive_and_keywords() {
        let ai = search_preferences("upSCALE 高画質", test_tree_position);
        assert_eq!(
            ai.first().map(|entry| entry.anchor),
            Some("general/ai-processing")
        );
        assert!(search_preferences("upscale 存在しない語", test_tree_position).is_empty());
        assert!(
            search_preferences("マウスホイール", test_tree_position)
                .iter()
                .any(|entry| entry.anchor == "spread/continuous-scroll")
        );
    }

    #[test]
    fn page_turn_endpoint_effective_placement_is_searchable() {
        for query in [
            "先頭 アニメーション 実効配置",
            "末尾 アニメーション 無効化",
            "保存済み設定 連結読み",
            "本来の側 mIV Remote",
        ] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| {
                        entry.page == PreferencesPage::SpreadMode
                            && entry.anchor == "spread/singleton-placement"
                    }),
                "missing endpoint setting for {query}"
            );
        }
    }

    #[test]
    fn specified_scale_search_targets_shared_editor_anchor() {
        for query in [
            "指定サイズ",
            "幅 高さ",
            "％",
            "px",
            "5倍",
            "最大倍率",
            "20倍",
        ] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| {
                        entry.page == PreferencesPage::SpreadMode
                            && entry.anchor == "spread/specified-scale"
                    }),
                "missing specified-size result for {query}"
            );
        }
    }

    #[test]
    fn raw_settings_search_targets_dedicated_page() {
        for query in [
            "RAW 現像",
            "同時現像数",
            "RAW 明るさ",
            "LibRaw",
            "補正しない",
        ] {
            let results = search_preferences(query, test_tree_position);
            assert!(!results.is_empty(), "no RAW settings result for {query}");
            assert!(results.iter().any(|entry| {
                entry.page == PreferencesPage::RawDevelop && entry.anchor == "raw-develop/settings"
            }));
        }
    }

    #[test]
    fn raw_keyword_includes_development_and_visibility_settings() {
        let results = search_preferences("raw", test_tree_position);
        assert!(
            results
                .iter()
                .any(|entry| entry.page == PreferencesPage::RawDevelop
                    && entry.anchor == "raw-develop/settings")
        );
        assert!(
            results
                .iter()
                .any(|entry| entry.page == PreferencesPage::FileTypeVisibility
                    && entry.anchor == "file-types/categories")
        );
    }

    #[test]
    fn offline_scan_and_full_check_keywords_open_the_indexer_setting_anchor() {
        for query in [
            "終了 スキャン",
            "今すぐ確認",
            "offline",
            "検索インデックス 起動",
        ] {
            let result = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "indexer/offline-change-scan")
                .unwrap();
            assert_eq!(result.page, PreferencesPage::IndexerSpeed);
            assert_eq!(
                result.title,
                crate::ui_helpers::OFFLINE_CHANGE_SCAN_SETTING_LABEL
            );
        }
    }

    #[test]
    fn recycle_bin_confirmation_search_opens_the_folder_file_page() {
        let result = search_preferences("ごみ箱 削除確認", test_tree_position)
            .into_iter()
            .find(|entry| entry.anchor == "folder/delete-confirmation")
            .expect("the moved recycle-bin setting must remain searchable");
        assert_eq!(result.page, PreferencesPage::Folder);
        assert_eq!(result.page.label(), "フォルダ・ファイル");
    }

    #[test]
    fn music_click_1211_search_opens_video_setting() {
        for query in [
            "動画 クリック",
            "動画 再生",
            "動画 一時停止",
            "動画 タップ",
            "音声",
            "音楽",
            "鍵盤",
            "スペクトラム",
        ] {
            let result = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "video/click-play-pause")
                .expect("動画のクリック設定が検索できる");
            assert_eq!(result.page, PreferencesPage::Video);
        }
        assert!(PAGES_SOURCE.contains("anchored(ui, state, \"video/click-play-pause\""));
        assert!(PAGES_SOURCE.contains("動画・音楽の画面のクリックで再生 / 一時停止する"));
        assert!(
            PAGES_SOURCE.contains("音楽の波形のクリックは、この設定に関係なく再生位置の移動です。")
        );
    }

    #[test]
    fn time_millis_1354_search_anchor_and_terms() {
        for query in ["小数秒", "ミリ秒", "音楽 再生位置", "millis"] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "video/time-millis")
                .unwrap();
            assert_eq!(entry.page, PreferencesPage::Video);
        }
        assert!(PAGES_SOURCE.contains("anchored(ui, state, \"video/time-millis\""));
        assert!(PAGES_SOURCE.contains("&mut state.settings.video_time_show_millis"));
    }

    #[test]
    fn new_seek_and_wheel_settings_are_searchable_at_their_real_pages() {
        let seek_steps = search_preferences("シーク 秒数", test_tree_position)
            .into_iter()
            .find(|entry| entry.anchor == "video/seek-steps")
            .expect("相対シークの秒数が検索できる");
        assert_eq!(seek_steps.page, PreferencesPage::Video);

        let normal_wheel = search_preferences("通常ホイール 音量", test_tree_position)
            .into_iter()
            .find(|entry| entry.anchor == "video/normal-wheel")
            .expect("動画・音声の通常ホイールが検索できる");
        assert_eq!(normal_wheel.page, PreferencesPage::Video);
        assert!(PAGES_SOURCE.contains("anchored(ui, state, \"video/normal-wheel\""));

        let video_height = search_preferences("動画 最大 px カスタマイズ", test_tree_position)
            .into_iter()
            .find(|entry| entry.anchor == "video/seek-strip-height")
            .expect("動画シークストリップの段階別高さが検索できる");
        assert_eq!(video_height.page, PreferencesPage::Video);

        let still_height = search_preferences("サムネイル 高さ 最大", test_tree_position)
            .into_iter()
            .find(|entry| entry.anchor == "spread/seek-strip")
            .expect("静止画サムネイル列の最大高さが検索できる");
        assert_eq!(still_height.page, PreferencesPage::SpreadMode);
    }

    #[test]
    fn fullscreen_in_page_scroll_settings_are_searchable() {
        for (query, anchor) in [
            ("上下キー ページ内", "spread/up-down-key-action"),
            ("ホイール ページ内", "spread/wheel-action"),
            ("横優先 読み順", "spread/n-scroll-order"),
            ("Z 字", "spread/n-scroll-order"),
            ("ページ内 スクロール量", "spread/continuous-scroll"),
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == anchor)
                .expect("ページ内スクロール設定が検索できる");
            assert_eq!(entry.page, PreferencesPage::SpreadMode);
        }
    }

    #[test]
    fn listing_shuffle_is_searchable_in_context_menu_configuration() {
        for query in ["ランダム", "シャッフル", "並べ替え random", "shuffle"] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "context-menu/layout")
                .expect("shuffle menu configuration is searchable");
            assert_eq!(entry.page, PreferencesPage::ContextMenuLayout);
        }
    }

    #[test]
    fn slideshow_order_is_searchable_with_real_page_anchor() {
        for query in ["ランダム", "シャッフル", "スライドショー 一覧順", "shuffle"]
        {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "slideshow/order")
                .expect("スライドショーの順番が検索できる");
            assert_eq!(entry.page, PreferencesPage::Slideshow);
            assert!(anchors_in_pages_source(PAGES_SOURCE).contains(&"slideshow/order"));
        }
    }

    #[test]
    fn plane_view_lens_setting_is_searchable() {
        for query in [
            "魚眼のレンズ",
            "魚眼 ズーム",
            "等距離",
            "立体射影",
            "等立体角",
            "fisheye",
            "Ctrl Shift ホイール",
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "spread/plane-view-lens")
                .expect("魚眼のレンズが検索できる");
            assert_eq!(entry.page, PreferencesPage::SpreadMode);
            assert_eq!(entry.title, "魚眼のレンズ");
        }
    }

    #[test]
    fn section1856_wheel_zoom_step_setting_is_searchable() {
        for query in [
            "ホイール",
            "拡大",
            "縮小",
            "刻み",
            "倍率",
            "ズーム",
            "ホイール 倍率",
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "spread/wheel-zoom-step")
                .expect("ホイールズームの刻みが検索できる");
            assert_eq!(entry.page, PreferencesPage::SpreadMode);
        }
    }

    #[test]
    fn fullscreen_bound_drag_pan_setting_is_searchable() {
        for query in ["ドラッグ", "パン", "移動", "端", "制限", "余白"] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "spread/bound-drag-pan")
                .expect("閲覧時のドラッグ移動制限が検索できる");
            assert_eq!(entry.page, PreferencesPage::SpreadMode);
        }
    }

    #[test]
    fn fullscreen_manual_nav_wrap_setting_is_searchable() {
        for query in ["手動 ループ", "前後移動 折り返し", "動画 wrap"] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "spread/manual-nav-wrap")
                .expect("手動の前後移動ループ設定が検索できる");
            assert_eq!(entry.page, PreferencesPage::SpreadMode);
        }
    }

    #[test]
    fn boundary_advance_1023_setting_is_searchable() {
        for query in [
            "先頭 / 末尾でさらに送ったとき",
            "止まる",
            "末尾から次のフォルダ・本へ進む",
            "次の本",
            "次のフォルダ",
            "末尾 進む",
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "spread/manual-nav-wrap")
                .expect("手動の前後移動の末尾動作が検索できる");
            assert_eq!(entry.page, PreferencesPage::SpreadMode);
        }
    }

    #[test]
    fn section1069_manual_nav_backward_setting_is_searchable() {
        for query in [
            "先頭から前、末尾から次のフォルダ・本へ移る",
            "前の本",
            "先頭",
            "戻る",
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "spread/manual-nav-wrap")
                .expect("先頭から前の本へ戻る設定が検索できる");
            assert_eq!(entry.page, PreferencesPage::SpreadMode);
        }
    }

    #[test]
    fn cache_book_cover_only_is_searchable_at_the_cache_page() {
        for query in [
            "表紙 キャッシュ",
            "代表画像 容量",
            "先頭ページ",
            "ページの寸法",
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "cache/book-cover-only")
                .expect("本の表紙だけを保存する設定が検索できる");
            assert_eq!(entry.page, PreferencesPage::Cache);
        }
    }

    #[test]
    fn clipboard_capture_search_finds_monitor_and_output_folder() {
        for (query, anchor) in [
            ("clipboard 自動保存", "clipboard-capture/image"),
            ("クリップボード 保存場所", "clipboard-capture/folder"),
        ] {
            let result = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == anchor)
                .expect("clipboard capture settings must be discoverable");
            assert_eq!(result.page, PreferencesPage::ClipboardCapture);
        }
    }
    #[test]
    fn page_count_883_thumbnail_badge_setting_is_searchable() {
        for query in ["本 ページ数", "サムネイル ページ数", "画像フォルダ バッジ"]
        {
            let result = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "thumbnail/page-count")
                .expect("page count badge setting must be discoverable");
            assert_eq!(result.page, PreferencesPage::Thumbnail);
        }
    }

    #[test]
    fn thumb_video_hover_preview_setting_is_searchable() {
        for query in ["動画 ホバー", "サムネイル 無音", "動画 プレビュー"] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "thumbnail/video-hover-preview")
                .expect("video hover preview setting must be discoverable");
            assert_eq!(entry.page, PreferencesPage::Thumbnail);
        }
        assert!(PAGES_SOURCE.contains("anchored(ui, state, \"thumbnail/video-hover-preview\""));
    }

    #[test]
    fn audio_thumbnail_indicator_and_common_sidecar_settings_are_searchable() {
        for (query, anchor, page) in [
            (
                "音声 マーク",
                "thumbnail/audio-indicator",
                PreferencesPage::Thumbnail,
            ),
            (
                "音声 サイドカー",
                "video/sidecar-thumbnail",
                PreferencesPage::Thumbnail,
            ),
            (
                "動画 サイドカー",
                "video/sidecar-thumbnail",
                PreferencesPage::Thumbnail,
            ),
            (
                "音声 重複",
                "duplicate/video-image",
                PreferencesPage::DuplicateFiles,
            ),
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == anchor)
                .expect("audio thumbnail setting is searchable");
            assert_eq!(entry.page, page);
            assert!(PAGES_SOURCE.contains(&format!("anchored(ui, state, \"{anchor}\"")));
        }
    }

    #[test]
    fn thumb_cover_auto_crop_search_finds_its_anchor() {
        for query in [
            "表表紙",
            "表紙 切り出し",
            "綴じ方向",
            "綴じ方向 書庫",
            "画像フォルダの本も対象にする",
            "画像フォルダ 写真",
            "表紙 変わったとき",
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "thumbnail/cover-auto-crop")
                .unwrap_or_else(|| panic!("missing automatic cover crop setting for {query}"));
            assert_eq!(entry.page, PreferencesPage::Thumbnail);
        }
        assert!(PAGES_SOURCE.contains("anchored(ui, state, \"thumbnail/cover-auto-crop\""));
    }

    #[test]
    fn thumb_container_icon_kinds_search_finds_its_anchor() {
        for query in [
            "代表画像 アイコン",
            "コンテナ",
            "実フォルダ",
            "フォルダ 種類",
            "書庫 PDF",
            "EPUB",
        ] {
            let entry = search_preferences(query, test_tree_position)
                .into_iter()
                .find(|entry| entry.anchor == "thumbnail/container-type-icon")
                .unwrap_or_else(|| panic!("missing container icon setting for {query}"));
            assert_eq!(entry.page, PreferencesPage::Thumbnail);
            assert_eq!(entry.title, "代表画像の代わりに種類のアイコンで表示する");
        }
        assert!(PAGES_SOURCE.contains("anchored(ui, state, \"thumbnail/container-type-icon\""));
    }

    #[test]
    fn thumb_name_settings_search_finds_font_scale_and_wrapping() {
        for (query, anchor) in [
            ("画像 ファイル名", "thumbnail/show-image-names"),
            ("ファイル名 常に表示", "thumbnail/show-image-names"),
            ("画像の名前", "thumbnail/show-image-names"),
            ("PNG 名前", "thumbnail/show-image-names"),
            ("名前 文字サイズ", "thumbnail/name-font-scale"),
            ("フォント スケーリング", "thumbnail/name-font-scale"),
            ("名前 最大行数", "thumbnail/name-max-lines"),
            ("フォルダ名 折り返し", "thumbnail/name-max-lines"),
            ("長い名前 複数行", "thumbnail/name-max-lines"),
            ("形式 上の段", "thumbnail/name-prioritize-width"),
            ("ファイル名 表示幅", "thumbnail/name-prioritize-width"),
            ("ZIP バッジ", "thumbnail/name-prioritize-width"),
        ] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.page == PreferencesPage::Thumbnail && entry.anchor == anchor),
                "missing thumbnail-name result: {query}"
            );
        }
    }

    #[test]
    fn details_name_color_search_finds_categories_themes_and_validation() {
        for query in [
            "名前 色",
            "RAW HEX",
            "Light カスタム",
            "通常行 コントラスト",
            "切り取り 名前",
        ] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.page == PreferencesPage::Thumbnail
                        && entry.anchor == "thumbnail/details-name-colors"),
                "missing name-color result: {query}"
            );
        }
    }

    #[test]
    fn click_selection_search_terms_find_selection_mode() {
        for query in ["一覧のクリック選択", "クリック選択"] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.anchor == "thumbnail/click-selection"
                        && entry.page == PreferencesPage::Thumbnail)
            );
        }
    }

    #[test]
    fn search_input_history_search_finds_save_and_clear_controls() {
        let placed = anchors_in_pages_source(PAGES_SOURCE);
        for query in ["検索", "履歴", "入力履歴", "history"] {
            let found = search_preferences(query, test_tree_position);
            for anchor in [
                "resume/search-input-history-enabled",
                "resume/search-input-history-clear",
            ] {
                assert!(
                    found.iter().any(|entry| entry.anchor == anchor
                        && entry.page == PreferencesPage::PlaybackResume),
                    "missing search history control for {query}: {anchor}"
                );
                assert!(placed.contains(&anchor));
            }
        }
    }

    #[test]
    fn section1795_folder_revisit_search_finds_folder_anchor() {
        for query in ["フォルダ 再訪", "カーソル 復元", "フォルダ 先頭"] {
            assert!(
                search_preferences(query, test_tree_position)
                    .iter()
                    .any(|entry| entry.page == PreferencesPage::Folder
                        && entry.anchor == "folder/restore-cursor-on-revisit"),
                "{query}"
            );
        }
        assert!(
            anchors_in_pages_source(PAGES_SOURCE).contains(&"folder/restore-cursor-on-revisit")
        );
    }

    #[test]
    fn ai_colorize_v6_search_finds_each_models_management_row() {
        for (query, anchor) in [
            ("Sana", "sana-colorize-addon/manage"),
            ("V6", "light-v6-colorize-addon/manage"),
            ("LightV6", "light-v6-colorize-addon/manage"),
            ("manga-light-colorizer", "light-v6-colorize-addon/manage"),
        ] {
            let results = search_preferences(query, test_tree_position);
            assert!(
                results
                    .iter()
                    .any(|entry| entry.page == PreferencesPage::SanaColorizeAddon
                        && entry.anchor == anchor),
                "{query}: {anchor}"
            );
            assert!(anchors_in_pages_source(PAGES_SOURCE).contains(&anchor));
        }
    }

    #[test]
    fn auto_tag_preferences_search_finds_model_display_and_dictionary_controls() {
        for (query, anchor) in [
            ("haruka-tagger", "ai-tagging/manage"),
            ("一般 しきい値", "ai-tagging/threshold-general"),
            ("キャラクター しきい値", "ai-tagging/threshold-character"),
            ("作品名 しきい値", "ai-tagging/threshold-copyright"),
            ("general 表示数", "ai-tagging/cap-general"),
            ("character 上限", "ai-tagging/cap-character"),
            ("copyright 上限", "ai-tagging/cap-copyright"),
            ("AI タグ 両方", "ai-tagging/name-mode"),
            ("辞書 再読み込み", "ai-tagging/dictionary-reload"),
            ("ja-overrides.json", "ai-tagging/dictionary-folder"),
        ] {
            assert!(search_preferences(query, test_tree_position).iter().any(|entry|
                entry.page == PreferencesPage::AiTagging && entry.anchor == anchor
            ), "{query}: {anchor}");
            assert!(
                anchors_in_pages_source(PAGES_SOURCE).contains(&anchor),
                "{anchor}"
            );
        }
    }
}

#[cfg(test)]
#[test]
fn frame_jump_1354_search_aliases() {
    for query in ["コマ送り", "コマ戻し", "フレーム移動", "コマ数"] {
        assert!(
            search_preferences(query, |page| (
                "カテゴリ",
                0,
                PreferencesPage::ALL
                    .iter()
                    .position(|p| *p == page)
                    .unwrap()
            ))
            .iter()
            .any(|e| e.anchor == "video/frame-jump-steps")
        );
    }
}

#[cfg(test)]
#[test]
fn page_jump_1312_search_aliases() {
    for query in [
        "複数ページ",
        "ページ移動",
        "10 ページ",
        "100 ページ",
        "500 ページ",
        "小中大",
    ] {
        assert!(
            search_preferences(query, |page| (
                "カテゴリ",
                0,
                PreferencesPage::ALL
                    .iter()
                    .position(|p| *p == page)
                    .unwrap()
            ))
            .iter()
            .any(|e| e.anchor == "spread/page-jump-steps")
        );
    }
}
