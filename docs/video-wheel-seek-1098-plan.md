# 動画・音声のホイールでシークする (§1.1098) 設計

- 状態: 実装済み (2026-12-15)、自動検証・独立実装レビュー・実機確認は未実施。runner への引継ぎは §7。
  v6.3 の「間に合えば」。利用者決定: 修飾キーは案 B (修飾なし = シーク量 1、Alt = シーク量 2)。
  Shift の前後ファイル移動、Ctrl のズーム / タイル列数は今のまま。通常の既定 (前後ファイル移動) は変えない。
- 要望: 5ch >>161・169 (1 目盛り 3〜5 秒程度、修飾キーで別の秒数)。
- 関連: [video-architecture.md](video-architecture.md) 「通常wheelの設定とイベント単位の消費（v3.7.0）」、
  [keymap-spec.md](keymap-spec.md) の動画の表、[key-customization-impl-plan.md](key-customization-impl-plan.md)。

## 1. 実装前のコード (設計時のコード読み)

- 設定: `RingShortcutSettings::video_normal_wheel_action: VideoNormalWheelActionId` (`NavigateItems` 既定 / `AdjustVolume`)。
  解決は `VideoNormalWheelActionId::resolve(delta) -> VideoNormalWheelResolvedAction` の 1 か所。
- native presenter: `render_core.rs::plan_native_wheel` が、領域 (シークストリップ・端パネル・モーダル) → 360 → 拡大表示 →
  `immediate_native_wheel_command` の順で所有を決める。`immediate_native_wheel_command` は
  Ctrl+タイル = 列数、Ctrl なしで Shift か Alt = `NavigateItem { via_wheel: true }`、修飾なし = `NormalWheel { delta }`、
  Ctrl (タイル外) = `None` (AppRemainder)。presenter は設定を持たず、App が `NormalWheel` を受けて設定を一度だけ解決する
  (`app/native_video.rs` の `resolved_normal_wheel`)。`NavigateDelta` に解決したものは source epoch の不一致を許す。
- egui (egui の動画・音楽ビュー): `ui_fullscreen.rs` の wheel 処理で、修飾なしのときだけ `resolve` を呼び、`None` (= 修飾あり)
  は前後ファイル移動へ落ちる。`fs_wheel_action_requests_navigation` も同じ `resolve` で「音量なら移動を求めない」を判定する。
- 相対シーク: KeyAction の小・中・大シークは `execute_*_media_key_action` の中で surface ごとに
  `native_video_seek_relative_with_hint` (native) / `music_seek_relative` (egui 音楽) / `player.seek_relative(PreserveIntent, User)`
  (egui 動画) を呼ぶ。秒数は `Settings::video_seek_seconds(step)` (読むときに 1〜600 へ丸め、保存値は書き換えない)。

## 2. 方針

### 2.1 設定の解決を 1 か所にする (二重処理しない)

- `VideoNormalWheelActionId` に `Seek` を足す (serde 名 `seek`、表示名「シーク (再生位置を戻す / 進める)」)。
- 解決関数を「修飾の種類」も受け取る形にし、App 側の唯一の解決にする:
  `RingShortcutSettings::resolve_video_normal_wheel(delta: f32, modifier: VideoWheelModifier) -> Option<VideoNormalWheelResolvedAction>`。
  - `VideoWheelModifier` は `None` / `Alt` の 2 値。Ctrl を含む・Shift を含む組み合わせは**ここへ来ない** (下の 2.2)。
  - 結果に `SeekSeconds(f64)` を足す (符号付きの秒数)。
  - `Seek` 選択時: `None` → ±シーク量 1、`Alt` → ±シーク量 2。
  - `Seek` 以外: `None` → 今の `resolve` と同じ。`Alt` → `NavigateDelta` (今の Alt と同じ前後ファイル移動)。
- native presenter は設定を持たないまま、Alt だけ (Shift・Ctrl なし) のホイールも `NormalWheel { delta, alt: true }` で App へ渡す
  (今は presenter が `NavigateItem` に変えている)。App は上の解決を 1 回だけ呼び、source gate と実行に同じ結果を使う。
  `NavigateDelta` に解決した Alt は、今の `NavigateItem { via_wheel: true }` と同じ扱い (epoch 不一致の許可、
  非アクティブ時の activation 判定 = false) になるので、Seek 以外の Alt の挙動は変わらない。
- egui 側も同じ解決関数を呼ぶ。`fs_wheel_action_requests_navigation` は「結果が `NavigateDelta` か、解決の対象外 (従来の前後移動)」の
  ときだけ移動を求める (音量・シークは移動を求めない)。
- 実行: シークは KeyAction の小・中・大シークと同じ surface ごとの helper を使う (重複を作らず、該当分岐を
  `seek_media_relative_for_surface(surface, fs_idx, delta)` のような関数に切り出して両方から呼ぶ)。ヒント表示・
  `PreserveIntent` (一時停止中は一時停止のまま)・端での丸めはキーと同じになる。

### 2.2 修飾の分類 (案 B)

| 入力 | Seek 以外を選んでいるとき (今と同じ) | Seek を選んだとき |
| --- | --- | --- |
| 修飾なし | 前後ファイル移動 / 音量 | シーク量 1 |
| Alt | 前後ファイル移動 | シーク量 2 |
| Shift 単独 | native: 前後ファイル移動 / egui: 何もしない | 今のまま (同左) |
| Shift+Alt | 前後ファイル移動 (native・egui とも) | 今のまま (同左) |
| Ctrl (他の併用を含む) | タイル中は列数、それ以外は今の Ctrl 経路 | 今のまま |

- Alt の扱いが変わるのは **Seek を選んだときの Alt 単独だけ**。Shift+Alt は Seek でも今と同じ前後ファイル移動。
- egui の動画・音楽ビューでは、egui が Shift+ホイールを横軸に変えるため、今も Shift+ホイールは前後移動にならない
  (`wheel_input.rs` の軸の変換、`ui_fullscreen.rs` の既存テストが「移動しない」を期待)。利用者決定の「Shift は今のまま」に
  従い、egui 側の Shift 単独も今のまま (何もしない) にし、前後移動を新しく足さない。Shift+Alt は軸を変えない
  (`wheel_input.rs` は軸の修飾が片方だけのときに変換する) ので、今も修飾ありの前後移動に落ちる。これも今のまま。
  Seek の解決の対象は「Ctrl・Shift なしの Alt」と「修飾なし」だけで、Shift を含むものは解決に渡さない。

### 2.3 ホイールを持つ場面の優先順位 (変えない)

所有の順序は今の `plan_native_wheel` / egui の wheel 処理のまま。Seek はその最後の段 (今 `NormalWheel` が来る位置) だけを差し替える。

1. 端パネル・モーダル・メニューの ScrollArea、シークストリップ (範囲の段階変更) — Seek でも奪わない。
2. 360 度表示 (視野角)、通常動画の拡大・縮小表示 (倍率) — Seek でも奪わない。
3. タイル表示の Ctrl+ホイール (列数) — 変えない。
4. Shift・Alt・修飾なしの残り — 上の表。

- タイル表示中の修飾なし・Alt のホイールは、今はタイルが持たず前後ファイル移動になっている。Seek を選んだときは
  特別扱いせず、同じ規則でシークする (案。タイル中の ←→ は「シークしない」カーソル移動だが、ホイールは今もタイルの
  入力ではない。場面ごとの例外を増やさない)。相対シークはタイルカーソルを動かさないので、その後の Space / Enter は
  カーソルのタイルの位置へシークする (今のタイルの規則のまま。テストで固定する)。
- シークバー (下部 HUD の時間のバー) の上は今も領域の所有ではないので、Seek を選べばそこでもシークする。
- 音量の正規化のモーダルな走査中 (`normalize_scan_is_modal_for_current_player`): キーの小・中・大シークはこの間拒否され、
  前後ファイル移動だけが通る。ホイールのシークも同じに揃え、**どの surface でも Seek の結果を捨てる**。
  音量は今どおり native は捨て、egui は変えて保存する (この差は変更前から。今回は変えない)。
  Seek 以外の前後移動は今どおり通す。presenter の走査中の経路 (`push_native_wheel_event` の Scanning 分岐) も同じ
  `immediate_native_wheel_command` を使うので、Alt 単独は `NormalWheel { alt: true }` になる。仮 gain 適用後
  (`provisional_applied`) は通常どおりシークする。
- 音声 VST シェル (`music_vst_shell`): 今は `NormalWheel` も `NavigateItem` も許可リスト
  (`native_event_allowed_in_music_shell`) に無く、ホイールは何もしない。変えない (Seek も何もしない)。
- 動画→音声モードの VST ホスト表示 (`video_audio_vst_active_for`): UI トグル 3 つだけを特別扱いし、ホイールは通常の動画の
  解決と実行へ落ちる。変えない (Seek を選べばここでもシークする)。この 2 つのモードは別々にテストする。
- 端パネルのうち native の VST パネル (プラグイン一覧の `ScrollArea`) は、今の `pointer_over_scroll_panel` /
  `native_wheel_region_owns` に入っておらず、上でホイールを回すと一覧はスクロールせず前後移動になる (変更前からの問題。
  コード読み、実機未確認)。Seek でも同じ位置でシークになるだけで今より悪くならないので、今回は直さず、別の項目として起票を
  統括へ提案する。
- egui の overlay を環境変数で無効にした診断用の構成 (`MIV_NATIVE_VIDEO_EGUI_OVERLAY=0`) では、App の
  `Window(MouseWheel)` の生の経路が Ctrl 以外を前後移動にしている (音量の設定も効かない)。通常の構成では presenter の
  コマンドに変えたホイールを生で再転送しないので二重にはならない。この診断用の経路は今回の対象外とし、変えない。
- source swap の保留中 (`drain_native_video_source_swap_pending_events`): 今は `NavigateItem` (= Shift・Alt) だけを移動し、
  修飾なしの `NormalWheel` は捨てている。Alt を `NormalWheel` に寄せても今の挙動を保つため、この drain でも同じ解決を呼び、
  **Alt で `NavigateDelta` に解決したときだけ**移動する。修飾なしの扱い (捨てる) は今回変えない (変更前からの非対称なので、
  直すなら別の項目にする)。シーク・音量は source 固有なので、この保留中は捨てる (今の修飾なしと同じ)。

### 2.4 適用範囲

- 動画 (native presenter・egui の動画)、音声 (egui の音楽ビュー) の両方。設定は今と同じく動画・音声で共通。
  音声は `music_seek_relative` を使う。動画→音声モード (音楽ビュー表示中) も音楽ビューの経路に乗る。
- 通常のフルスクリーン・ウィンドウ表示・F12 の別窓はどれも同じ App の handler を通る。detached の述語・viewport 経路は触らない。
- mIV Remote は対象外 (Remote は自分の UI を持ち、この設定を読まない)。画像・一覧のホイールは変えない。
- 連続入力: 今の前後移動・音量と同じ単位で 1 段とする。native は presenter のホイールイベント 1 つ = 1 段。egui は
  `wheel_input.rs` が修飾・phase・source の同じ連続イベントを 1 つの segment にまとめ (向きは条件にしない)、その和の符号で 1 段
  (同じ segment の中の逆向きは打ち消し合う。修飾や source が違えば別の segment)。どちらも今の音量と同じ扱いで、Seek のためのノッチの積算や別の単位は入れない。連続したシークは
  既存の相対シークと同じく、保留中のシーク先 (`user_seek_base_secs` 等) から積み上がる。
- egui のシークは入力受付時の `page_owner` (items 世代・項目・分割位置) と現在のページが一致するときだけ実行する。
  同じフレームで先行するホイールが移動を作った後は、移動の完了前でも後続シークを捨てる。移動が断られて同じ項目に留まった場合も捨てる (§9 の制限)。
  シークが移動より先なら元の項目へ適用してから従来どおり移動する。native は既存の source epoch 判定で所有を保つ。

### 2.5 秒数の設定

- **ホイール専用の 2 つの値**にする (小・中・大とは共用しない)。理由: >>169 は「別の秒数を設定したい」で、矢印キーの量を
  変えずにホイールだけ変えたい。小・中・大の選択 (どの段を使うか) を保存する案より、秒数を直接持つほうが画面も単純。
- 保存先: `RingShortcutSettings` に `video_normal_wheel_seek_secs: u32` と `video_normal_wheel_alt_seek_secs: u32` を足す
  (`#[serde(default = ...)]`)。ホイールの選択と同じ所に置くので、操作カスタマイズの書き出し / 読み込み
  (`OperationCustomizeBundle.ring_shortcuts`)・MCP の操作の読み書きと同じ単位で動く。環境設定の書き出しでは `ring_shortcuts` は
  今も「操作カスタマイズ共有が正本」で対象外のまま (分類表の変更なし)。
- 範囲は既存の `VIDEO_SEEK_SECONDS_MIN..=MAX` (1〜600 秒)。読むときに丸め、保存値は書き換えない (`video_seek_seconds` と同じ)。
- **既定値の案: 修飾なし 5 秒、Alt 30 秒** (既存の中・大の既定と同じ。>>169 の「3〜5 秒」に収まり、Alt を長い動画を速く
  進める用にする)。別案: 修飾なし 5 秒、Alt 1 秒 (Alt を細かい調整用にする)。→ **利用者決定 (2026-12-15): 案 A**
  (利用者の言葉「案 A (5秒・30秒)」)。既定値は `ring_shortcut.rs` の 2 つの定数の 1 か所にまとめる。
- 方向: 下へ回す = 進む、上へ回す = 戻る (案)。mIV の「下 = 次のファイル」と揃える (音量は上 = 大きく)。

### 2.6 リリース済みの設定との互換

- 新しい版が旧版の設定を読む: 2 つの秒数の欄は無いので既定値。`video_normal_wheel_action` は旧版の値のまま。移行コードは不要
  (欄の追加と enum の値の追加だけで、既存の値の意味は変えない)。
- 旧版が新しい版の設定を読む (戻したとき): まず settings DB の既存の版の確認 (`schema_meta.app_version` が新しければ
  既定値で起動して保存を止める) が先に効くので、旧版の exe の実際の挙動はこの欄の追加と関係なくその仕組みで決まる (実機未確認)。
  JSON の値としては、`seek` を選んでいなければ未知の欄は無視され、`seek` を選んでいると旧版は未知の enum として読めない。settings DB の既存の仕組み (未知の enum は `Incompatible` = 新しい版が書いた設定として保存を止める) と、
  操作カスタマイズの読み込みの既存の扱い (未知の値は JSON エラーで取り込まない、`unknown_primary_click_mode_is_an_import_error`
  と同じ) のとおりで、新しい仕組みは足さない (まれな操作は既定の割り切り)。
- 書き出し / 読み込み: 旧版で書き出したファイルは新しい版で読める (欄が無ければ既定値)。新しい版で書き出したファイルは
  新しい版で 2 つの秒数ごと戻る。テストを足す。

### 2.7 2 つの画面で同じ設定を編集する件

この設定は環境設定 (動画のページ) と操作カスタマイズ (マウスボタン) の両方に出る。今は `initial_video_normal_wheel_action` で
「そのダイアログで触っていなければ live の値を採る」を 1 値で行っている。これを **選択と 2 つの秒数をまとめた 1 つの値**
(`VideoNormalWheelSettings { action, seek_secs, alt_seek_secs }`、Copy + Eq) に広げ、3 つを 1 単位で解決する
(片方のダイアログの選択と、もう片方の秒数が混ざらないようにする)。MCP の `set_settings` の投影
(`agent_settings.rs`) も同じ値を渡す。

### 2.8 設定画面の文言 (案)

- 選択肢: 「前後のファイルへ移動」「音量を上げる / 下げる」「シーク (再生位置を戻す / 進める)」。
- 「シーク」を選んだときだけ、選択の下に 2 つの秒数を出す:
  - 「ホイール: [ 5 ] 秒」
  - 「Alt+ホイール: [ 30 ] 秒」
  - 補足 (small): 「下へ回すと進み、上へ回すと戻ります。Shift や Ctrl を押したホイールは今までどおりです。」
- 既存の補足「端パネル、シークストリップ、360度表示、拡大表示、タイル表示が使うホイールはこの割り当ての対象外です。」は残す。
- 環境設定の動画のページと操作カスタマイズのマウスボタンのページは同じ描画関数 (`draw_video_normal_wheel_action_settings`)
  なので 1 か所の変更で両方に出る。
- MCP (`get_operations` / `set_operations`): 選択肢に `seek` が自動で増える。2 つの秒数も `option.video_normal_wheel_seek_secs` /
  `option.video_normal_wheel_alt_seek_secs` (整数、1〜600) として読み書きできるようにする (案。外すなら選択だけ)。
  今の `Option` の枠は選択以外を bool として扱うので、整数の枠として choices・値の検査 (整数・範囲) を別に書き、
  不正な値を含む要求は一部だけ適用せず全体を拒否する (今の `set_operations` と同じ)。

### 2.9 keymap の方針

ホイールはマウス入力で keymap.ini の対象外 (今の「修飾なしマウスホイール」の行と同じ)。Alt+ホイールも KeyAction にしない。
固定の理由 (マウス入力・ホイールの選択に付属する修飾) を keymap-spec の動画の表に残す。

## 3. 状態の組み合わせを減らす検討

- 新しい状態は持たない (選択 1 つと秒数 2 つの設定値だけ)。シークは既存の相対シークの helper を使い、進行中の状態や待ちを足さない。
- 修飾は App 側で 2 値 (`None` / `Alt`) に畳み、Shift・Ctrl の組み合わせは今の経路のまま触らない。
- 場面の優先順位は今の所有の順序をそのまま使い、Seek のための例外 (タイル中だけ別、シークバー上だけ別) を作らない。
- まれな失敗 (設定の保存失敗など) は既定の割り切り (既存の保存経路のログ + 通知) で、新しい回復処理を足さない。

## 4. テスト (handler-level)

- 解決関数: 各選択 × `None` / `Alt` × 上下 × 0 / NaN / ∞。Seek 以外の結果が今の `resolve` と同じこと。
- native: `immediate_native_wheel_command` / `plan_native_wheel` の各修飾 (なし・Alt・Shift・Shift+Alt・Ctrl・Ctrl+Alt) と
  タイル表示・領域の所有・360・拡大表示。Alt 単独が `NormalWheel { alt: true }` になること。
- App (native の event handler): Seek で修飾なし / Alt が設定の秒数だけ相対シークし、ファイルを移動しないこと。
  再生中 / 一時停止中 (一時停止のまま)、先頭で戻す / 末尾で進める (丸め、次のファイルへ行かない)、epoch 不一致のシークは捨てる、
  Seek 以外の Alt は今と同じ移動 (epoch 不一致でも移動)、source swap 保留中の Alt 移動、既定 (`NavigateItems`) のままなら今の
  挙動と同じ。
- native の追加: 音量の正規化のモーダルな走査中は Seek を捨て前後移動は通す (修飾なし・Alt、仮 gain 適用後は通常どおり)、
  parked / remote の所有で捨てる既存の filter、command→event の 2 つの変換 (`video/mod.rs`) が `alt` を運ぶこと、
  連続したシークが保留中のシーク先から積み上がること、音声 VST シェル (何もしない) と動画→音声の VST ホスト (シークする) を別々に、
  タイル中のシーク後に Space / Enter がカーソルのタイルへ行くこと。
- egui: 音楽ビュー・egui 動画で同じ組み合わせ。パネル上・ストリップ上で発火しないこと。`fs_wheel_action_requests_navigation`。
  同じフレームの同じ向き / 逆向き / 修飾の混ざったイベント。Shift 単独は今どおり何もしないこと、Shift+Alt は Seek でも Seek 以外でも今どおり前後移動すること。音楽のループ区間の再計算が
  キーのシークと同じになること。
- 設定画面: シークを選んだときだけ秒数の欄が出ること (スナップショットに影響するならポリシーに従う)。
- 設定: serde の往復、欄の無い旧 JSON の読み込み、操作カスタマイズの書き出し / 読み込みの往復、2 つのダイアログの 1 単位の解決、
  MCP の選択肢と秒数の読み書き (入れる場合)。

## 5. 文書

マニュアル (`htdocs/mimageviewer/manual/` の動画の操作と環境設定・操作カスタマイズの該当箇所)、keymap-spec の動画の表、
key-customization-impl-plan の通常ホイールの記述、video-architecture の「通常wheelの設定」、mcp-guide-settings-plan の
`option.video_normal_wheel_action` の行、バックログ §1.1098。

## 6. 設計レビューの記録

- 1 回目 (Sol xhigh、2026-12-15): REVISE、7 件。採用: 正規化の走査中のシーク拒否 (P2)、2 つの VST モードの区別 (P2)、
  overlay 無効の生の経路を対象外と明記 (P3)、egui の segment 単位の記述 (P3)、旧版の版の確認の但し書き (P3)、テストの追加。
  egui の Shift (P2) は事実だが、利用者決定の「今のまま」に従い egui の Shift は何もしないまま (前後移動を足さない) とした。
  VST パネルのホイールの所有 (P2) は変更前からの問題で、Seek で悪くならないため今回は直さず起票を提案する。
- 2 回目 (同): REVISE、3 件 (egui の Shift+Alt は今も前後移動、画面の補足の Shift の記述、segment のまとめる条件)。すべて採用。
- 3 回目 (同): ACCEPT (指摘なし)。秒数の既定値は利用者の確認待ち (その後 12-15 に利用者が案 A の 5 秒 / 30 秒に決定)。

## 7. 実装と runner への引継ぎ (2026-12-15)

### 変更範囲と前提確認

- 設定・解決: `src/ring_shortcut.rs`。既定値は同ファイルの
  `VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS` / `VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS` だけに定義。
  旧 JSON は serde default で読み、保存値の範囲外は読むときだけ丸める。
- native 配送: `src/video/native_presenter/render_core.rs`、`src/video/mod.rs`。
  planner と Scanning が同じ immediate helper を使うこと、command→event の2つの変換を確認した。
- 実行: `src/app.rs`、`src/app/native_video.rs`、`src/ui_fullscreen.rs`。
  epoch gate、activation 分類、source swap drain、音声 VST シェルの許可リスト、surface ごとのキーシーク、
  正規化の拒否を確認して接続した。detached 述語・viewport 経路は変更していない。
- 設定の三値一括解決・共通 UI: `src/ui_dialogs/preferences.rs`、`src/ui_dialogs/preferences/pages.rs`、`src/app/agent_settings.rs`。
- MCP・共有ファイル: `src/operation_customize_agent.rs`、`src/operation_customize_agent/tests.rs`、
  `src/operation_customize_share.rs`、`src/app/agent_operations_tests.rs`。
- 文書: `docs/keymap-spec.md`、`docs/key-customization-impl-plan.md`、`docs/video-architecture.md`、
  `docs/mcp-guide-settings-plan.md`、`docs/next-release-backlog.md`、本書、`docs/ui-snapshot-policy.md`、
  `htdocs/mimageviewer/index.html`、`htdocs/mimageviewer/manual/video.html`、`settings.html`、`shortcuts.html`。

主要前提とコードの矛盾は見つからなかった。配置上の判断として、`native_video` モジュールは Windows 限定なので、
共通の `VideoKeyActionSurface`・相対シーク helper・egui の境界ヒント関数は `app.rs` へ置いた。
egui の正規化 gate は、Windows では同じ判定へ委譲し非 Windows では false を返す既存
`music_normalize_modal_active` を使い、非 Windows に Windows 専用関数を参照させない。
機能・秒数・修飾の仕様変更はない。

既存テストの変更は、新 API へ呼び出しを寄せる変更、必須の `alt: false` の追加、Alt 単独の新しい command の期待、
初期設定フィールドの三値化への追従、単一 wheel fixture の複数イベント helper への委譲に限る。
既存の期待する再生・移動動作は変えていない。

### 追加テスト (全30本、実行は未実施)

runner の本体 lib 対象へ渡す substring filter とテスト名。既存の隣接回帰も合わせて確認する。

| ファイル | filter | 追加したテスト名 |
| --- | --- | --- |
| `src/ring_shortcut.rs` | `normal_video_wheel_` | `normal_video_wheel_seek_resolver_covers_actions_modifiers_and_invalid_deltas`、`normal_video_wheel_seek_settings_round_trip_default_old_json_and_clamp_only_on_read` |
| `src/app/native_video.rs` | `native_normal_wheel_` | `native_normal_wheel_seek_preserves_intent_bounds_and_accumulates_pending_targets`、`native_normal_wheel_seek_scan_gate_and_alt_navigation_keep_source_ownership`、`native_normal_wheel_seek_respects_parked_remote_and_distinct_vst_owners`、`native_normal_wheel_seek_leaves_tile_cursor_for_space_and_enter`、`native_normal_wheel_source_swap_only_preserves_alt_navigation` |
| `src/video/mod.rs` | `native_normal_wheel_` | `native_normal_wheel_command_conversions_preserve_alt_delta_and_source_epoch` |
| `src/video/native_presenter/render_core.rs` | `native_wheel_modifier_matrix_ / normalize_scanning_wheel_routes_alt_` | `normalize_scanning_wheel_routes_alt_to_app_and_preserves_shift_ctrl`、`native_wheel_modifier_matrix_preserves_shift_ctrl_and_carries_alt`、`native_wheel_modifier_matrix_preserves_region_panorama_zoom_priority` |
| `src/ui_fullscreen.rs` | `media_wheel_seek_` | `media_wheel_seek_uses_configured_seconds_and_preserves_playback_intent`、`media_wheel_seek_clamps_at_both_ends_without_navigation`、`media_wheel_seek_preserves_shift_shift_alt_and_ctrl_routes`、`media_wheel_seek_same_frame_segments_accumulate_and_cancel_like_volume`、`media_wheel_seek_is_blocked_during_modal_scan_and_resumes_after_provisional_gain`、`media_wheel_seek_navigation_admission_uses_the_same_modifier_resolution`、`media_wheel_seek_keeps_music_panel_and_popup_ownership`、`media_wheel_seek_music_bookmark_loop_target_matches_the_real_key_handler` |
| `src/ui_dialogs/preferences.rs` | `normal_wheel_three_values / normal_wheel_group` | `normal_wheel_three_values_merge_as_one_group_in_both_dialogs`、`normal_wheel_group_cancel_and_reopen_keep_both_seek_amounts` |
| `src/ui_dialogs/preferences/pages.rs` | `video_normal_wheel_seek_` | `video_normal_wheel_seek_controls_only_appear_for_seek_and_keep_settings`、`video_normal_wheel_seek_controls_edit_both_values_and_preserve_unedited_raw_values`、`gpu_tests::video_normal_wheel_seek_settings_snapshot_dark` (GPU の test-group に入れるため `gpu_tests` の下、設計担当が移動) |
| `src/operation_customize_share.rs` | `video_normal_wheel_` | `video_normal_wheel_seek_settings_survive_bundle_export_import`、`video_normal_wheel_old_bundle_keeps_action_and_defaults_both_seek_amounts` |
| `src/operation_customize_agent/tests.rs` | `operations_video_normal_wheel_` | `operations_video_normal_wheel_seek_choices_integer_values_and_reset_round_trip`、`operations_video_normal_wheel_invalid_integer_refuses_the_entire_edit` |
| `src/app/agent_operations_tests.rs` | `agent_operations_video_normal_wheel_` | `agent_operations_video_normal_wheel_seek_readback_and_settings_projection_keep_group`、`agent_operations_video_normal_wheel_invalid_seconds_never_save_or_publish_partial_edits` |

### 確認の範囲と未実施事項

- standalone `rustfmt --edition 2024 --config skip_children=true` による変更 Rust ファイルの整形・構文解析、
  `git diff --check`、`python scripts/check_ui_glyphs.py`、`python scripts/check_site_cards.py` を実施。
- 指示に従い cargo・製品起動・コミット・ブランチ切り替え・外部取得はしていない。
  Rust の型検査・テスト実行、検証バイナリの作成、独立実装レビュー、実機動作は未確認。
- 新しい snapshot は `video_normal_wheel_seek_settings_dark` (480×200) の1枚。
  共有 runner で生成し、秒数2欄・補足の折り返し・欠けを目視後、更新指定なしで比較する。PNG は設計担当が共有 runner で生成し、目視後に更新指定なしで比較して成功 (12-15)。
- command→event の sender 側は実 event bus を使うテスト、GPU loop 側は既存の同種回帰と同じ source 配線検査。
  後者の実 HWND/GPU 配送を実行した証拠ではない。
- egui fallback の seek strip 入力 consumer は `ui_fullscreen.rs` に存在せず、strip の所有は native presenter の既存・追加回帰へ委ねる。
  egui では音楽パネル・popup の所有を検査する。いずれも実テスト実行は未実施。
- 既定値は利用者決定の 5 秒 / 30 秒 (12-15、上の §2.5)。旧版 exe に戻した際の既存設定保護 gate、VST パネルの既存 wheel 所有問題は設計時と同じ未確認事項。
  VST パネルの件は別項目として扱い、この変更では修正していない。

## 8. 初回実装レビューの修正 (2026-12-15、35e5820b4 への追補)

- P1: egui の音量分岐へ追加したモーダル走査中の拒否を撤去した。変更前からの
  「native は音量を拒否、egui は音量を変更して保存」の差を維持する。シークの拒否は両方に残す。
- P2: egui のシークは入力受付時のページ所有者と照合し、同フレームに移動を作った後は捨てる。
  source epoch を使う native の配送は変更しない。
- P3: 環境設定・操作カスタマイズの取消回帰は、本体の描画入口で下書きを作り、実際の
  「キャンセル」→「破棄して閉じる」を押し、同じ入口から開き直して live と下書きの三値を検査する。

変更ファイルは `src/ui_fullscreen.rs`、`src/app/native_video.rs` (テストのみ)、
`src/ui_dialogs/preferences.rs` (テストのみ)、`src/app/gamepad_input.rs` (テスト helper のみ)、
本書、`docs/video-architecture.md` の6つ。指示書からの仕様上の逸脱はない。
テスト helper は既存の要求捕捉を共用し、移動先の解決結果を先にキューへ置く選択を追加した。
実ファイル・resolver worker・新しい player の起動に依存せず、製品の移動 handler で同フレーム内の項目交代を通す。

追加1本 (初回実装と合わせて31本)、変更3本:

| 区分 | テスト名 | substring filter |
| --- | --- | --- |
| 追加 | `media_wheel_seek_mixed_navigation_keeps_source_and_destination_ownership` | `media_wheel_seek_` |
| 変更 (egui の音楽・動画で走査中の音量変更と保存を追加検査) | `media_wheel_seek_is_blocked_during_modal_scan_and_resumes_after_provisional_gain` | `media_wheel_seek_` |
| 変更 (現 epoch の走査中の音量拒否と非保存を追加検査) | `native_normal_wheel_seek_scan_gate_and_alt_navigation_keep_source_ownership` | `native_normal_wheel_seek_scan_gate_` |
| 変更 (実際の取消・再表示) | `normal_wheel_group_cancel_and_reopen_keep_both_seek_amounts` | `normal_wheel_group_cancel_` |

混在入力は音楽・動画、移動→シーク／シーク→移動、移動の同フレーム完了／完了待ちの8条件を検査する。
standalone rustfmt と `git diff --check` で整形・構文・差分を確認した。指示に従い cargo・製品起動・コミット・
ブランチ切り替えは実行せず、今回の型検査・テスト実行と指摘対応後の独立再レビューは設計担当へ引き継ぐ。

### 混在入力 fixture の要求 ID 修正

設計担当の共有 runner で関連348本中347本成功、混在入力の1本が同フレーム移動の assertion で失敗した。
原因はテスト helper の要求 ID 不一致。`MediaNavigationResolver::allocate_request_id` は加算後の値を返すため、
fixture の `next_request_id: 1` は ID 2 を発行し、先にキューへ置いた ID 1 の応答は
`poll_media_navigation_pending` → `media_navigation_response_is_latest` で正しく破棄されていた。
製品と同じ初期値 0 へ修正し、ready 応答と実要求の ID 一致・同フレームでの pending 解消も helper で検査する。
製品コードと P2 の所有判定は変更せず、移動先の identity と再生位置70秒の assertion も維持した。
対象 filter は `media_wheel_seek_mixed_navigation_keeps_source_and_destination_ownership`。
修正後のテスト実行は未実施 (cargo 禁止)。standalone rustfmt と差分検査で確認し、再実行を設計担当へ引き継ぐ。

## 9. 2 回目の実装レビューと受け入れた制限 (2026-12-15)

4a6c4dd1b の後、共有 runner で関連 348 本がすべて成功した。2 回目の独立レビュー (Sol xhigh) は P1・P3・要求 ID の修正を解消と判定し、
新たに P2 を 1 件挙げた: egui で同じフレームに「Shift+Alt の移動 → 通常ホイールのシーク」と入り、移動が断られて同じ項目に留まった場合
(最後の項目で折り返し・フォルダ移動が無効など) も、後続のシークが捨てられる。

**統括の判断で、これは設計どおりの制限として受け入れる。** 理由:

- 間違った項目をシークすることはない。正当な入力が 1 フレーム分落ちるだけ。
- 1 フレーム (約 16 ms) の中で修飾キーを変えてホイールを回す操作は、通常まず起きない。
- 直すには、前後移動の処理そのものから「断られた / 待ち / 移動済み」の結果を返させる必要がある。それには、前後移動・コレクション・スナップショット・検索・本の許可・ページめくり・native swap の共有の移動処理すべてに結果の型を通すことになり、試作では製品コードが約 1,400 行増えた。ホイールのシークの範囲に見合わない。
- 待ちの種類を 1 か所に並べて後から推し量る案は、同じ意味を 2 か所に書くことになり、待ちの種類が増えたときに追い忘れるので採らない。

両案の差分は採用せず、作業ツリーを 4a6c4dd1b に戻した。
