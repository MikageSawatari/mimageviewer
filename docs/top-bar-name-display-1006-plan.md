# 上部情報バーの名前表示 3 択 (§1.1006)

作成: 2026-12-06 / ブランチ `ui-requests-5150` / 基点 master `37432d8d8`。
状態: **設計 r1 (独立設計レビュー前)**。製品コードは未変更。実行時の観測は無く、現状の記述はすべてコードの読みによる。

## 1. 依頼と決定済みの点

正本は [次版バックログ](next-release-backlog.md) §1.1006 (利用者決定 2026-12-06)。

- 1 項目の設定で **「フルパス (既定)」「ファイル名のみ」「ウィンドウ表示ではファイル名のみ」** を選ぶ。
  設定が無い・読めない場合はフルパス (現状どおり)。
- 3 つ目の「全画面」は **実際にタイトルバーが無い状態**。`fullscreen_idx` の有無では判定しない。
  F12 の通常の別窓はウィンドウ扱い、その窓を F11 で全画面にした間はフルパス。
- どの選択でも、名前の行にマウスを重ねるとフルパスを確認できる。
- ZIP 内の画像は、短縮表示を画像のファイル名だけにする (書庫の場所と内部の階層は hover に残る)。
- 見開きの左右 2 行、解像度・サイズ・AI 処理などの情報は維持する。OS のウィンドウタイトルは変えない。

## 2. 現状 (コードの読み)

| 前提 | 根拠 |
| --- | --- |
| 上部バーの左の文字列は `compute_location_display(item, base_folder, filename)` が作る。通常は `<folder>\<filename>`、ZIP は `<archive> > <entry_name>`、PDF は `<pdf> > Page N` | `src/ui_fullscreen/draw_icons.rs` 1384 付近。`App::location_display_for` (`src/ui_fullscreen.rs` 32689 付近) が `effective_folder()` を base に渡す (変換書庫は元の RAR 等の場所) |
| 同じ `location_display_for` は読込中プレースホルダの下の文字列にも使う | `location_display_for_loading` (32702 付近)、見開きの読込中 (56226 付近) |
| 動画の `[HW/GPU]` 付記、VST3 起動待ちの置き換えは `location_display` に後から足す | `build_fs_frame_state` 相当 (34168〜34264 付近) |
| 描画は `App::draw_fs_hover_bar` の左側 (59255〜59365 付近)。1 行の幅で `…` 省略 | 単ページ表示には hover の全文表示が**無い**。見開き (2 行) だけ `hover_tip_dark` で `location + info` を出す |
| 呼び出し元は本番 2 か所 (31686 付近 = egui viewer、102149 付近)、テスト 4 か所 | `grep draw_fs_hover_bar(` |
| F12 の passive (固定・切り離し) 静止画窓は別の上部バーを持ち、`DetachedImageWindowSnapshot.location_display` + 寸法を描く | `src/app.rs` 2466〜2560、描画は `src/ui_fullscreen.rs` 25425 付近。hover は無い |
| native 動画 HUD の上部バーは、メタデータのタイトル → `file_name` → fallback の**ファイル名**を描く (パスは出さない) | `src/video/native_presenter/overlay_draw.rs` `draw_native_top_bar` (4929 付近) |
| 「その描画先で F11 全画面か」の正本は既にある: `ViewerChromeSurface::{MainEmbedded, Fullscreen, Detached { window_id, borderless_applied }}` と `is_f11_fullscreen()` | `src/ui_helpers.rs` 286 付近、組み立ては `App::viewer_chrome_surface` (`src/ui_fullscreen.rs` 23815 付近)。§1.344 ([設計](fullscreen-locked-chrome-suppression-plan.md) §4) と操作スクリプトの `window.fullscreen` (§1.927) が同じ値を使う |

`viewer_chrome_surface` は、F12 窓ならその窓が active session のときだけ `detached_viewer_borderless_fullscreen` を読み、
active detached が別にいる main の pass では `MainEmbedded` を返す。描画先 window binding との対応はこの関数が既に解いている。

## 3. 設計

### 3.1 設定

```rust
// src/settings.rs
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TopBarNameDisplay {
    #[default]
    FullPath,          // フルパス
    FileNameOnly,      // ファイル名のみ
    FileNameInWindow,  // ウィンドウ表示ではファイル名のみ
    #[serde(other)]
    Unknown,           // 将来版の値。sanitize で FullPath へ
}
impl TopBarNameDisplay {
    pub fn shows_full_path(self, f11_fullscreen: bool) -> bool {
        match self {
            Self::FullPath | Self::Unknown => true,
            Self::FileNameOnly => false,
            Self::FileNameInWindow => f11_fullscreen,
        }
    }
}
pub top_bar_name_display: TopBarNameDisplay, // #[serde(default)]
```

- 既存の `FsSidePanelMode` と同じ形 (`Unknown` の受け皿と sanitize)。新しい設定で**未リリース**なので移行は不要
  (欠落は serde 既定の `FullPath`)。
- 静止画・動画・音楽で共通の 1 項目。F12 の窓ごとの値は持たない。
- 環境設定: 「全画面表示」系のページ `page_spread_mode` の `spread/chrome-suppression` の近くに ComboBox
  「上部バーの名前表示」。説明 1 行「どの設定でも、名前にマウスを重ねるとフルパスを表示します。」。
  設定検索 (`search_index.rs`)、設定の書き出し (`settings_transfer`、書き出し対象に分類)、設定数のテストを追従させる。
- キー操作は追加しない (keymap 変更なし)。

### 3.2 短い名前の作り方 (1 か所)

`compute_location_display` の隣に `compute_location_name(item, filename) -> String` を置き、full と short を同じ item から作る。

| item | フルパス (従来どおり) | ファイル名のみ |
| --- | --- | --- |
| 通常の画像・動画・音声 | `<folder>\<filename>` | `<filename>` |
| `ZipImage` (変換書庫を含む) | `<archive> > <entry_name>` | `entry_name` の最後の要素 (`/` と `\` の両方で区切る) |
| `PdfPage` (EPUB 変換も PdfPage) | `<pdf> > Page N` | `Page N` (ページ番号は落とさない。書庫と同じく入れ物の名前を外す) |
| base が空 (従来から入れ物を出さない場合) | 従来どおり | full と同じ文字列 |

- 動画の `[HW/GPU]` は full・short の両方に同じく付ける。VST3 起動待ちの文言は名前ではないので両方とも置き換える (従来どおり)。
- 短い名前を full の文字列から切り出さない (区切りの推測をしない)。item と論理 source から作る。

### 3.3 運び方と選択

- `FsTopBarPageInfo` (と `FsFrameState`) に `location_name: String` を足し、`location_display` は**フルパスのまま**にする。
  キャッシュ (`cached_top_bar_page_info`) も同じ構造体なので両方を運ぶ。
- `draw_fs_hover_bar` に `name_display: TopBarNameDisplay` と `f11_fullscreen: bool` を渡すのではなく、
  呼び出し元で解いた `show_full_path: bool` を 1 つ渡す。呼び出し元は
  `self.settings.top_bar_name_display.shows_full_path(self.viewer_chrome_surface().is_f11_fullscreen())` で決める
  (§1.344 の `resolved_still_chrome()` を作るのと同じ pass・同じ `self`)。
- 描画は `show_full_path` なら `location_display`、でなければ `location_name` を 1 行に描く。
- 読込中プレースホルダの下の文字列 (`location_display_for_loading`) は上部バーではないので**変えない** (フルパスのまま)。

### 3.4 hover でフルパス

- 単ページの 1 行にも、見開きと同じ `hover_tip_dark` を付ける。中身は見開きと同じく `location_display` (フルパス) と情報テキスト。
  見開きの既存 hover の中身はフルパスのまま変えない (短縮時も full を出す)。
- hover 中は見開きの既存処理と同じく `page_nav` を既定に戻す (行の上で端の移動を起こさない)。ボタン列には重ねない
  (行の矩形は `path_left..info_right`、既存の見開きと同じ範囲)。
- passive 静止画窓の上部バーにも、テキスト範囲の hover でフルパス (+ 寸法) を出す。

### 3.5 F12 の窓

- active detached: `viewer_chrome_surface()` が `Detached { borderless_applied }` を返すので、F11 の仮想全画面の間だけフルパス。
  新しい判定・状態は足さない。
- passive (固定・切り離し) の静止画窓: `DetachedImageWindowSnapshot` に `location_name` を足し、snapshot を作る 3 か所
  (`src/app.rs` 74000 / 74219 / 74259 付近) で full と short を同じ item から作る。描画時の選択は、
  `DeferredDetachedImageWindowView::from_snapshot` で現在の設定を投影する (同じ構造体の `margin_color` と同じ扱い)。
  passive 窓の F11 判定: §1.344 設計 §4 の表のとおり、現行の passive は通常窓の経路で、`adopt_active_detached_viewport_runtime_from_passive`
  は borderless を false にする。**実装担当は passive 窓が装飾なしのまま残る経路が無いことをコードで確かめ、あれば設計担当へ返す**
  (passive 用の borderless の bool を新設しない)。無ければ passive は常にウィンドウ扱い。
- native 動画 HUD はもともとファイル名 (またはタイトル) だけなので、この設定の対象外 (変更なし)。

### 3.6 状態を増やさない

- App・bundle・context に bool / Option / pending を足さない。表示は毎フレームの設定と既存の投影から決まるので、
  設定を OK で閉じた次のフレームから表示中の viewer にも効く (作り直しの処理は不要)。
- detached 凍結のルール: 既存の読み取り専用の投影 `viewer_chrome_surface()` を読むだけで、detached の述語・viewport の寿命・
  placement は変えない。passive snapshot には表示用の文字列を 1 つ足すだけ。症状パッチではない構造的な追加であることを
  設計担当と独立レビューの双方で合意し、[detached 計画 §11](detached-rework-plan.md#11-リワーク外からの変更記録) に記録する。

### 3.7 対象外

- OS のウィンドウタイトル、サムネイルの tooltip、グリッドの場所欄、mIV Remote の Web UI、native 動画 HUD。
- 読込中プレースホルダの文字列。

## 4. テスト

- 純関数: `compute_location_name` (通常・ZIP の深い階層・`\` 区切りの entry・変換書庫・PDF・base 空・日本語)。
- 純関数: `shows_full_path` の 4 値 × `ViewerChromeSurface` 4 種 (MainEmbedded / Fullscreen / Detached false / Detached true)。
- 描画: `draw_fs_hover_bar` の単ページで `show_full_path=false` のとき短い名前が描かれ、hover でフルパスが出る。見開き 2 行も同様
  (既存の depth_panel_tests の呼び出しの形を使う)。
- App: main の Fullscreen / MainEmbedded と active detached の borderless true / false で、呼び出し元が解く値が正しい。
  active detached がいるときの main の pass は MainEmbedded (既存の投影どおり)。
- passive: `FileNameOnly` / `FileNameInWindow` で `DeferredDetachedImageWindowView` が短い名前を運び、hover はフルパス。
- 設定: 既定 `FullPath`、欠落キー・未知の値 → `FullPath`、保存と読み直し。環境設定で変更 → OK → 上部バーの表示が変わる通しテスト。
  設定検索で「上部バー」「名前」「ファイル名」から見つかる。設定数・書き出しキー数の更新。

## 5. 文書

- マニュアル: `htdocs/mimageviewer/manual/settings.html` (項目の説明)、上部バーを説明しているページ (viewer 系) に 1 文。
- 設計書: `docs/display-pipeline.md` の上部バーの節、`docs/spec.md`、`docs/detached-rework-plan.md` §11。
- UI 文字列を変えたら `python scripts/check_ui_glyphs.py`。

## 6. 利用者に確認する点

無し (決定済みの範囲で決まる)。PDF の短い表示を `Page N` にした点と、読込中の文字列を変えない点は設計の判断として報告する。
