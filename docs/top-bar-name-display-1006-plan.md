# 上部情報バーの名前表示 3 択 (§1.1006)

作成: 2026-12-06 / ブランチ `ui-requests-5150` / 基点 master `37432d8d8`。
状態: **設計 r2。r1 の独立設計レビュー (Sol / xhigh) は ACCEPT WITH CHANGES (P2 3 件・P3 1 件)、構造的修正であることに AGREE。
指摘は r2 で反映 (§7)。r2 の確認 (同じ担当) は ACCEPT WITH CHANGES (P3 1 件: passive 窓の例外を説明に書く、§3.5 に反映)、AGREE を維持。** 製品コードは未変更。実行時の観測は無く、現状の記述はすべてコードの読みによる。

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
| 上部バーの左の文字列は `App::location_display_for` (`src/ui_fullscreen.rs` 32689 付近) が `effective_folder()` + `item.name()` を `compute_location_display` (`src/ui_fullscreen/draw_icons.rs` 1384 付近) に渡して作る。通常は `<folder>\<filename>`、ZIP は `<archive> > <entry_name>`、PDF は `<pdf> > Page N` | コレクションの一覧などで `current_folder` と override が空のときは (`src/app/collection_grid.rs` 4055 付近)、フルパスのはずの表示が basename だけになる (既存の表示不足、r1 レビュー P2-2) |
| 同じ `location_display_for` は読込中プレースホルダの下の文字列にも使う | `location_display_for_loading` (32702 付近)、見開きの読込中 (56226 付近) |
| 動画の `[HW/GPU]` 付記、VST3 起動待ちの置き換えは `location_display` に後から足す | `FsFrameState` の組み立て (34168〜34264 付近) |
| 描画は `App::draw_fs_hover_bar` の左側 (59255〜59365 付近)。1 行の幅で `…` 省略 | 単ページ表示には hover の全文表示が**無い**。見開き (2 行) だけ `hover_tip_dark` で `location + info` を出す |
| 本番の呼び出しは 31686 付近の 1 か所 (egui viewer)。102149 付近はテストモジュールの中 | r1 レビューで訂正 |
| 描画先 (embedded か専用 viewport か) は pass の初めに `fullscreen_embedded_still_active()` で決まり (29431 付近)、その後の入力処理で F11 が `toggle_still_window_mode()` を呼ぶと `viewer_presentation` が同じ pass の中で変わる | `src/ui_fullscreen.rs` 39922 付近、`src/app/native_video.rs` 5255 付近 (r1 レビュー P2-1) |
| F12 の passive (固定・切り離し) 静止画窓は別の上部バーを持ち、`detached_image_snapshot_location_for_idx` (`src/app.rs` 73811 付近) の `item.name()` と寸法を描く。窓は毎回 `decorations(true)` で作る | `src/app.rs` 2466〜2560、描画 `src/ui_fullscreen.rs` 25425 付近、builder 24028 付近。hover は無い |
| 音楽ビュー (音声・動画→音声モード) は独自の上部 chrome で、メタデータのタイトル優先の `chrome.title` を描く | `draw_music_top_chrome_surface` (65235 付近)、12142 付近。`fullscreen_top_bar_chrome_allowed()` は音楽ビューを除外 (26910 付近) |
| native 動画 HUD の上部バーは、メタデータのタイトル → `file_name` → fallback の**ファイル名**を描く (パスは出さない) | `src/video/native_presenter/overlay_draw.rs` `draw_native_top_bar` (4929 付近) |
| 「その描画先で F11 全画面か」の正本: `ViewerChromeSurface::{MainEmbedded, Fullscreen, Detached { window_id, borderless_applied }}` と `is_f11_fullscreen()` | `src/ui_helpers.rs` 286 付近、`App::viewer_chrome_surface` (`src/ui_fullscreen.rs` 23815 付近)。§1.344 ([設計](fullscreen-locked-chrome-suppression-plan.md) §4) と操作スクリプトの `window.fullscreen` (§1.927) が使う |
| 表示中の書庫の元の場所 (変換書庫) を解く純関数がある | `export_batch::visible_source_path(source, current_folder, archive_source_override)` (`src/export_batch.rs` 45 付近)、item から `CompositeSource` を作る `composite_source_for_idx` (`src/ui_fullscreen.rs` 62794 付近) |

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
- 静止画・本・動画 (egui の上部バーを使う経路) で共通の 1 項目。F12 の窓ごとの値は持たない。
- 環境設定: 全画面表示のページ `page_spread_mode` の `spread/chrome-suppression` の近くに ComboBox
  「上部バーの名前表示」。説明 1 行「どの設定でも、名前にマウスを重ねるとフルパスを表示します。」。
- 追従させるもの (r1 レビュー P3): 設定検索 (`search_index.rs`)、設定の書き出しの分類 (`settings_transfer`)、
  `settings_transfer/stage1.rs` の `Stage1Value` (候補 3 つと表示名。既存の enum の例は 380 付近)。MCP の設定一覧
  (`src/app/agent_settings.rs` 81 付近) は同じ `capture_stage1()` を使うので、そこで公開と候補が決まる。
  手書きの `Settings::default()`、非既定値の転送 fixture、未知の値の転送拒否、設定数・行数のテスト。
- キー操作は追加しない (keymap 変更なし)。

### 3.2 フルパスと短い名前を作る 1 か所

`compute_location_display` を、item と論理 source から full と short の組を作る関数に置き換える。

```rust
pub(super) struct TopBarLocationText { pub full: String, pub short: String }
fn top_bar_location_text(&self, idx: usize) -> TopBarLocationText
```

| item | full (フルパス) | short (ファイル名のみ) |
| --- | --- | --- |
| `Image` / `Video` / `Audio` | item 自身の絶対パス | そのパスのファイル名 |
| `ZipImage` (変換書庫・入れ子を含む) | `<表示上の書庫の場所> > <entry_name>`。書庫の場所は `export_batch::visible_source_path` の規則 (表示中の変換キャッシュなら元の RAR 等、それ以外は `zip_path`)。関数を複製しない | `entry_name` の最後の要素 (`/` と `\` の両方で区切る) |
| `PdfPage` (EPUB 変換も PdfPage) | `<pdf の論理パス> > Page N` | `Page N` (ページ番号は落とさない。書庫と同じく入れ物の名前を外す) |

- full は `effective_folder()` に頼らず item 自身から作る。今の `effective_folder()` + 名前の作り方は、コレクションなど
  folder が空の一覧で basename になってしまうため (r1 P2-2)。通常のフォルダ・書庫・PDF では今の表示と同じ文字列になる。
  folder が空だった一覧では、「フルパス」の表示が basename からフルパスに変わる (既存の表示不足が直る。報告に書く)。
- short は item だけから決める (r1 で書いた「base が空なら short = full」の例外は撤去)。full の文字列を区切りで切り出さない。
- Stack・検索結果のコンテナなどの一覧の表示名は使わない。閲覧している leaf の item から作る。
- 動画の `[HW/GPU]` は full・short の両方に同じく付ける。VST3 起動待ちの文言は名前ではないので両方とも置き換える (従来どおり)。
- 読込中プレースホルダの下の文字列は上部バーではないので設定の影響を受けず、**full を使い続ける** (同じ関数の full)。

### 3.3 運び方と、描画先を決めた境界で解く (r1 P2-1)

- `FsFrameState` と `FsTopBarPageInfo` は `location_display: String` (= full) に加えて `location_name: String` (= short) を運ぶ。
  相方ページの `cached_top_bar_page_info` も同じ構造体なので両方を運ぶ。
- **「フルパスを出すか」は、その pass の描画先を決めた境界で 1 回だけ解く**。pass の初め (29431 付近で `embedded` を決める所) で
  描画先の `ViewerChromeSurface` を作り、`show_full_path = settings.top_bar_name_display.shows_full_path(surface.is_f11_fullscreen())`
  をその pass のローカル値として持ち、上部バーの呼び出しまで運ぶ。上部バーの直前で `viewer_chrome_surface()` を引き直さない
  (F11 を受けたフレームで、描画中の面と食い違うため)。
  - main の pass: `embedded` なら `MainEmbedded`、そうでなければ `Fullscreen`。`embedded` と別の判定を足さない。
  - F12 の active detached の pass: 既存の `viewer_chrome_surface()` が返す `Detached { borderless_applied }` を、pass の初めに読む。
    実装担当は、この pass で窓の装飾を変える処理 (`apply_detached_viewer_borderless_target`) が pass の途中で flag を書き換えるかを
    コードで確かめ、書き換えるなら pass の初めの値を使う (新しい状態は足さない)。食い違う経路が見つかったら設計担当へ返す。
  - App に保存する状態は無い。値は pass のローカル変数として渡すだけ。
- `draw_fs_hover_bar` には `show_full_path: bool` を 1 つ足し、`show_full_path` なら `location_display`、でなければ `location_name` を描く。
- §1.344 の `resolved_still_chrome()` も上部バーの直前で解いており、同じ F11 受付フレームの食い違いがあり得る。今回は直さず、
  気づいた点として報告する (範囲を広げない)。

### 3.4 hover でフルパス

- 単ページの 1 行にも、見開きと同じ `Sense::hover()` + `hover_tip_dark` を、既存のテキストの範囲 (`path_left..info_right`) に付ける。
  中身は見開きと同じく full と情報テキスト。見開きの既存 hover の中身も full のまま。
- 既存の入力側で、表示中の上部バー全体はキャンバス・タッチから除外されている (`src/ui_fullscreen.rs` 44146・44338 付近)。
  lock・自動で隠す・タッチの latch は変えない。狭い幅でボタンの範囲に重ならないことを確かめる。

### 3.5 F12 の窓

- active detached: §3.3 のとおり。F11 の仮想全画面の間だけフルパス。新しい判定・状態は足さない。
- passive (固定・切り離し) の静止画窓: 窓は常に装飾ありで作られる (`decorations(true)`) ので、常にウィンドウ扱い。
  表示は**今と同じファイル名のまま**にし、設定の影響を受けない。理由: 今もパスを出しておらず (重複の要望に当たらない)、
  寸法を同じ 1 行の後ろに付けて描くので、フルパスにすると寸法が切れて見えなくなる。テキストの範囲に hover を足し、
  フルパスと寸法を出す。そのため snapshot (`DetachedImageWindowSnapshot`、3 つの builder、手書きの Clone、`from_snapshot`) は
  §3.2 の関数で作った full を運ぶ (short は今の `item.name()` に代えて同じ関数の short)。
- native 動画 HUD と音楽ビューの上部 chrome は、もともとタイトルかファイル名だけを描き、パスを出さない。この設定の対象外で、変更しない
  (r1 P2-3。設定の説明とマニュアルに「画像・本の上部バー」と書く)。
- 設定の説明とマニュアルには、固定・切り離し後の窓はファイル名の表示のままであることも書く (r2 レビュー P3)。

### 3.6 状態を増やさない

- App・bundle・context に bool / Option / pending を足さない。表示は毎フレームの設定と、その pass で解いた値から決まるので、
  設定を OK で閉じた次のフレームから表示中の viewer にも効く (作り直しの処理は不要)。
- detached 凍結のルール: 既存の読み取り専用の投影を pass の初めに読むだけで、detached の述語・viewport の寿命・placement は変えない。
  passive snapshot には表示用の文字列を 1 つ足すだけ。症状パッチではない構造的な追加であることに、設計担当と独立設計レビュー (r1、AGREE) が
  合意した。実装の独立レビューでも同じ合意を取り、[detached 計画 §11](detached-rework-plan.md#11-リワーク外からの変更記録) に記録する。

### 3.7 対象外

- OS のウィンドウタイトル、サムネイルの tooltip、グリッドの場所欄、mIV Remote の Web UI、native 動画 HUD、音楽ビューの上部 chrome。
- passive 静止画窓の表示文字列 (hover だけ足す)。
- 読込中プレースホルダの文字列 (full のまま。folder が空の一覧ではフルパスになる)。

## 4. テスト

- 純関数: §3.2 の full / short (通常・ZIP の深い階層・`\` 区切りの entry・表示中の変換書庫・無関係な ZIP は元の場所に置き換えない・PDF・
  EPUB・日本語・current_folder が空の一覧・current_folder が leaf と無関係な一覧 (検索結果など))。
- 純関数: `shows_full_path` の 4 値 × `ViewerChromeSurface` 4 種 (MainEmbedded / Fullscreen / Detached false / Detached true)。
- 描画: `draw_fs_hover_bar` の単ページで `show_full_path=false` のとき短い名前が描かれ、hover でフルパスが出る。見開き 2 行も同様。
- F11 受付フレーム (r1 P2-1): main で embedded の pass 中に F11 を受けても、その pass のバーはウィンドウ扱いの選択のまま、
  次の pass から全画面扱いになる。逆向きも同じ。
- App: main の Fullscreen / MainEmbedded と active detached の borderless true / false で、pass が解く値が正しい。
  active detached がいるときの main の pass は MainEmbedded (既存の投影どおり)。
- passive: 表示はファイル名、hover はフルパスと寸法。設定の 3 値で表示が変わらない。
- 設定: 既定 `FullPath`、欠落キー・未知の値 → `FullPath`、保存と読み直し、`Stage1Value` の候補、転送の非既定値と未知値の拒否。
  環境設定で変更 → OK → 上部バーの表示が変わる通しテスト。設定検索で「上部バー」「名前」「ファイル名」から見つかる。設定数・書き出しキー数の更新。

## 5. 文書

- マニュアル: `htdocs/mimageviewer/manual/settings.html` (項目の説明)、上部バーを説明しているページ (viewer 系) に 1 文。
- 設計書: `docs/display-pipeline.md` の上部バーの節、`docs/spec.md`、`docs/detached-rework-plan.md` §11。
- UI 文字列を変えたら `python scripts/check_ui_glyphs.py`。

## 6. 利用者に確認する点

無し (決定済みの範囲で決まる)。次は設計の判断として報告する: PDF の短い表示を `Page N` にした点、読込中の文字列を変えない点、
passive 窓・音楽ビュー・native 動画 HUD を対象外にした点、folder が空の一覧で「フルパス」が本当のフルパスになる点。

## 7. r1 独立設計レビューへの対応

- P2-1 (F11 受付フレームの描画先との食い違い): §3.3 で、描画先を決めた pass の初めに 1 回だけ解いて運ぶ形に変更。テストを §4 に追加。
- P2-2 (フルパスの保証、passive の helper が名前だけ、base 空の例外の矛盾): §3.2 で item と論理 source から full / short を作る 1 か所に変更。
  passive は §3.5 (表示は据え置き、hover で full)。base 空の例外を撤去。
- P2-3 (音楽ビューが抜けている): §3.5 で対象外と明記 (タイトル優先の表示で、パスを出していない)。
- P3 (`Stage1Value` ほか): §3.1 の追従一覧に追加。
- 訂正: 本番の `draw_fs_hover_bar` の呼び出しは 1 か所 (§2)。
