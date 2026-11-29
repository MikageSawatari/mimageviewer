# 実装指示書: §1.931 隅の表示の重なりと Ctrl+Alt+V の貼り付け (サブ PC 確認の指摘)

担当: Codex GPT-6.1 Sol / high (実装)。設計・検収: ClaudeCode Opus 5.5 / high。
ブランチ: `cvd-sim-931` (この作業ツリー `C:\home\mimageviewer\.claude\worktrees\cvd-sim-931-616265`、master 7bac38335 に揃えてある)。
設計の正本は [docs/cvd-simulation-plan.md](../cvd-simulation-plan.md)。§5.4・§6.1・§10・§11 を先に読むこと。
前提がコードと合わないときは、勝手に変えずに止めて報告する。

## 0. 決まり (必ず守る)

- **cargo のビルド・テスト・check・clippy を一切実行しない**。`cargo fmt` (引数なし) だけは実行してよい。
  テストは書くだけ書き、実行は設計担当が行う。コンパイルが怪しい所は報告に書く。
- 製品のバイナリを起動しない。git の commit・branch 操作をしない。
- 書き込みは §3 の範囲だけ。範囲外が必要なら止めて報告する。区切りで止めて報告しない (全部終えてから報告)。
- detached viewer の述語・viewport の振り分けには触れない (CLAUDE.md の凍結ルール)。
- 独立レビューを受けた、と文書に書かない。実装記録は「実装担当の内部確認」と書く。
- UI 文字列に絵文字や環境依存の記号を使わない。

## 1. 観測 (サブ PC の Claude、master eb3dbffc9 の build-dev。写真は `C:\home\mimageviewer-subpc\v5100-931\results\`)

1. 右下の「色覚シミュレーション: 2 型 50%」が 2 行に折り返し、静止画の全画面ではページ番号 (4/6) とシークバー右端のボタンに、
   動画の全画面では HUD 右端の dB 表示とボタンに、別ウィンドウの動画では音量バーの右端に重なった。ワイプ比較では右下の
   「比較中」の表示にも重なった (`2-50.png`・`3-wipe.png`・`5-on2.png`・`5-detached-on.png`)。
2. 一覧の「ファイル名」欄にフォーカスがあるとき Ctrl+Alt+V を押すと、色覚は切り替わらず (期待どおり)、クリップボードが貼り付けられた。

## 2. 原因 (設計担当がコードで確認したこと)

- 表示は `src/cvd_sim.rs::paint_indicator_label` の `Area::anchor(RIGHT_BOTTOM, (-10,-10))`。ほかの HUD の位置を何も知らない。
  `Area` の中身の最大幅は前の frame の Area の幅なので、文字列が長くなると伸びずに折り返す。
  native overlay (`render_core.rs` の `run_ui` の先頭、`overlay_visible` の判定より前) でも同じ関数を使う。
  また native では `compute_hud_regions` が Tooltip の Area を HUD HWND の入力領域に入れるので、ボタンの上に重なると入力も奪い得る。
- 貼り付けは今回より前からある挙動: `crates/egui-ime/src/clipboard.rs::winit_clipboard_command` が、文字の
  clipboard 命令 (X/C/V) で Alt を許している (egui-winit 0.33.3 の互換として残した)。一方、native overlay 側の
  `native_windows_clipboard_command` は `ctrl && !alt` で Alt を除いている。Windows では AltGr が Ctrl+Alt として届く。

## 3. 直すこと

### 3.1 隅の表示: 「置き場所の決まり」を 1 か所にし、各画面が自分の配置を渡す

`src/cvd_sim.rs` に次を置く (名前は合わせなくてよいが、責任の分け方は守る):

- 純関数 `indicator_rect(free: Rect, obstacles: &[Rect], size: Vec2) -> Option<Rect>`:
  - 候補 = `free` の右下 (余白 10pt)。候補が `obstacles` のどれか (隙間 6pt 分ふくらませたもの) と交わる間、
    候補の下端をその障害物の上端 − 隙間 へ上げる (上にしか動かさないので必ず終わる)。
  - 候補の上端が `free.top` より上に出る、または幅が `free` に収まらないときは `None` (描かない)。
- 文字列は**折り返さない**。大きさは `layout_no_wrap` 相当で測り、`Label` は `wrap_mode(TextWrapMode::Extend)`、
  `Area` は `fixed_pos(rect.min)` で置く (`anchor` を使わない。前 frame の大きさに依存させない)。
  長い表記が `free` に入らないときは短い表記 (例「色覚 2型 50%」) で測り直し、それも入らなければ描かない。
  短い表記の文言は `cvd_sim::label` と同じ所で作る (1 つの意味を 2 か所に書かない)。
- 描画は従来どおり `Order::Tooltip`・`interactable(false)`。見た目 (色・余白) は変えなくてよい。
- 配置の受け渡し: 画面を持つ側が、その pass・その viewport の `IndicatorLayout { free, obstacles }` を
  `ctx` の一時データ (viewport id と pass 番号の組で鍵を作る、または pass 番号を値に持たせて古いものを無視する) に置き、
  end-pass plugin (`src/app.rs` の `CvdSimIndicatorPlugin`) がそれを読んで描く。置かれていない viewport は
  `free = ctx.content_rect()`、障害物なしで従来の右下。
- native overlay は自分の egui ctx で同じ純関数を使い、**HUD を描き終えた後** (同じ `run_ui` の中の最後) に描く。
  `overlay_visible` が偽でも描くこと (今の挙動。`native_cvd_overlay_snapshot_marks_dirty_and_indicator_survives_hidden_hud_and_tiles` を守る)。

各画面の `free` と `obstacles` (調査の結果。抜けがあれば足し、何を足したか報告する):

- **静止画の全画面・別ウィンドウ** (`src/ui_fullscreen.rs`、同じ描画): `free` = 画面の矩形から、表示中の右の情報パネル・
  左の補正パネルの幅を除いたもの。`obstacles` = 表示中のシーク panel 全体 (バー + 帯 + 余白、`StillSeekGeometry`)、
  ページ番号の pill (`draw_fullscreen_page_number_overlay_with_geometry` で描いた矩形)、比較のピンの表示
  (`draw_compare_pin_indicator`)、表示中のナビゲーター (`fullscreen_navigator_panel_rect`)、下左の状態枠 (`fs_ai_status`) と
  読み込み表示 (`ui_raw.rs`) の矩形、音楽表示の下の HUD。上バー・トーストは上側なので対象外でよい。
  描いた矩形をその場で集める形にし、条件 (表示する・しない) を別に書き写さない。
- **一覧の窓**: `free` = グリッドの中央 panel の矩形 (下の詳細の状態バー・選択情報バーの上)。右の縦スクロールバーの幅は除く。
  一覧と全画面が同じ viewport に描かれる場合は、全画面が描かれた pass では全画面の配置を使う (後から置いた方が勝つ、など
  ルールを 1 つ決めて注記する)。
- **動画の native HUD** (`src/video/native_presenter/`): `free` = overlay の矩形から、表示中の右のメタデータ panel・左の jump panel を
  除いたもの。`obstacles` = 表示中の下の HUD (シーク行 + 操作行 + シークの帯)、トースト、シークのホバー予覧
  (`last_drawn_preview_rect`)、VST3 panel。タイル表示中はタイルの上に乗らないこと: タイル表示の上部のヘッダー行の、
  ボタンと重ならない所に置くか、別の重ならない置き方を選び、選んだ理由を報告する。
- **その他の egui viewport** (EPUB 変換・tray などの別 viewport があれば): 右下にボタンがある画面では、ボタンと重ならない配置を
  渡すか、その viewport では描かない。どちらにしたかを viewport ごとに報告する。

### 3.2 Ctrl+Alt+V などの貼り付け

- `crates/egui-ime/src/clipboard.rs::winit_clipboard_command` の文字の命令 (X/C/V) を、Alt を含むときは命令にしない
  (`modifiers.command && !modifiers.alt`)。専用キー (Cut/Copy/Paste) と Windows の Shift+Delete / Ctrl+Insert / Shift+Insert は今のまま。
- doc comment と真理値表のテスト (`clipboard_shortcut_modifier_truth_table_preserves_bridge_differences`) を新しい決まりに合わせる。
  2 つの bridge の違いは「専用キーと Insert/Delete だけ」になる。
- `vendor/egui-winit/src/keyboard_input_tests.rs` に、Ctrl+Alt+V が `Event::Paste` を作らず `Event::Key` として届くこと、
  Ctrl+V・Ctrl+Shift+V は今までどおり貼り付けになることのテストを足す。AltGr で文字を打つ配列 (論理キーが文字) で
  貼り付けにならないことも 1 件。
- 文字入力の欄にフォーカスがあるときの色覚の操作が「切り替わらない」ままであることは変えない。
- `vendor/egui-winit` に差分台帳 (PATCHES.md 等) があれば 1 行足す。

## 4. テスト (書くだけ。実行は設計担当)

- `indicator_rect` の単体: 障害物なし / 1 つ / 積み重なり / 入らないとき None / 長い表記→短い表記の切り替え。
- 全画面: 一時停止の全画面相当の状態 (ページ番号の pill とシーク panel が出ている、右の情報パネルが出ている、比較ピンが出ている) で、
  plugin が置いた表示の矩形が、それぞれの矩形と交わらず、1 行 (高さ ≒ 1 行分) であること。UI 倍率 1.0 / 1.5、
  窓幅 1093 と 640 程度で確かめる。既存の `cvd_sim_indicator_stays_small_and_does_not_steal_canvas_clicks` も通るように直す。
- native: 下の HUD を出した状態・右 panel を出した状態・タイル表示で、表示の矩形が下の HUD の操作行・dB・Lock と交わらないこと。
  HUD を隠した状態でも描かれること (既存テスト)。
- UI スナップショット: 全画面の右下 (ページ番号の pill + 表示) の小さなスナップショットを 1 枚足す
  (`tests/snapshots/` の PNG の生成は設計担当。テストのコードだけ書き、名前を報告する)。

## 5. 文書

- `docs/cvd-simulation-plan.md`: §5.4 または §6.1 の隅の表示の記述を新しい決まりに直し、§10 に「10.10 サブ PC 確認の指摘への対応」を
  足す (観測者を書く。原因・直し方・各画面の配置・Ctrl+Alt+V の扱い。AltGr への影響: AltGr+文字キーで文字が出ない配列では、
  これまで貼り付けなどになっていたものが、ならなくなる)。
- `docs/keymap-spec.md` に clipboard 命令の Alt の扱いを 1 行。

## 6. 報告

変更したファイル、各画面の `free` / `obstacles` に何を入れたか (抜けや判断を含む)、タイル表示と別 viewport の扱い、
コンパイルが怪しい所、書いたテストの名前。
