# 実装指示書: §1.975 付箋ボード スパイク S1〜S4 — 使い捨ての試作 `ref_board_probe`

作成: 2026-12-03 / ClaudeCode (設計担当)。実装担当: Codex `gpt-6.1-sol` / high。
ブランチ: `claude/fusen-975-impl`。

## 最初に読むもの

1. `CLAUDE.md` と `AGENTS.md`。
2. 設計書 `docs/reference-board-975-plan.md` の §5.3 (起動・起床・終了の契約、制御窓)、§5.5 (描画の方式 (a)(b))、§8 (動かせる / 見るだけ)、
   §9.3 (メニューの窓と前面、メニューと手の操作の所有)、§11 (DPI)、§15 (スパイク S1〜S4 の表)。
3. 既存の native 窓の例: `src/clipboard_capture/popup.rs` (専用スレッドの owner なし窓、DPI)、`src/bin/native_detached_probe.rs` (dev-tools の probe の登録の仕方)。

## 目的

付箋の窓を本実装する前に、Windows の挙動を実機で確かめるための**使い捨ての試作**を作る。製品の mIV には組み込まない。
実機での実行は設計担当がサブ PC に頼む。試作は**ログファイルに観測を書き出し**、人が画面を見なくても結果を判断できるようにする。

## 作るもの

`src/bin/ref_board_probe.rs` (1 ファイル、必要なら `src/bin/ref_board_probe/` 以下に分けてよい)。`Cargo.toml` に `[[bin]]` を追加し、
`required-features = ["dev-tools"]`、`test = false`、`bench = false` にする (通常のビルド・テストの対象にしない)。
Direct2D が要るなら `windows` crate の features に `Win32_Graphics_Direct2D` と `Win32_Graphics_Direct2D_Common` を加えてよい (Cargo.lock は変わらないはず。変わったら報告)。
mIV 本体の lib (`mimageviewer` crate のモジュール) には依存しない。data-dir・設定・DB には一切触れない。

### 動き

- 起動の引数: `--mode dcomp` (既定、§5.5 (b): DirectComposition + Direct2D、`WS_EX_NOREDIRECTIONBITMAP`) または `--mode layered` (§5.5 (a): `WS_EX_LAYERED` + `UpdateLayeredWindow`)。
  `--log <path>` (既定は exe の隣の `ref_board_probe.log`)。
- 専用のスレッド (main とは別) が USER32 の owner になり、Per-Monitor V2 (`SetThreadDpiAwarenessContext`) で次を作る:
  - message-only の制御窓 (`HWND_MESSAGE`)。`RegisterHotKey` をこの窓に登録する: <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>Z</kbd> = メニュー、
    <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>X</kbd> = 見るだけ / 動かせるの直接の切り替え、<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>C</kbd> = 隠す / 出すの直接の切り替え (どれも `MOD_NOREPEAT`)。登録の成否をログに書く。
  - 前面化できるメニュー用の top-level 窓 (`WS_POPUP`、`WS_EX_TOOLWINDOW`、見えない大きさ)。
  - 付箋の窓を 3 つ: owner なしの `WS_POPUP`、`WS_EX_TOOLWINDOW`、`WS_EX_TOPMOST`。プログラムで作った画像 (半透明の部分と完全に透明な穴を含むグラデーション、400×300 程度) を、
    それぞれ別の倍率・不透明度 (100% / 80% / 50%) で表示する。1 つは主モニター、残りは (あれば) 2 つ目のモニターに置く。
- 動かせる状態: 左ドラッグで移動 (自前の `SetCapture`。OS の移動の modal loop を使わない)、ホイールで拡大縮小 (カーソル中心)、右クリックで付箋のメニュー (`TrackPopupMenu`)。
  ボタンを離したら、先に状態を「何もしていない」にしてから `ReleaseCapture` し、その後の `WM_CAPTURECHANGED` をログに書く。
- 見るだけ: `WS_EX_LAYERED | WS_EX_TRANSPARENT` (dcomp の方式でも `SetLayeredWindowAttributes(255, LWA_ALPHA)` を付ける) と `WS_EX_NOACTIVATE` を付ける。切り替えのたびに拡張スタイルをログに書く。
- 付箋を出すときは `SW_SHOWNOACTIVATE`、位置の変更は `SWP_NOACTIVATE`。前面の窓 (`GetForegroundWindow` とその process 名) を、出す前と出した後にログに書く。
- ホットキーのメニュー: `WM_HOTKEY` を受けたら前面の窓を覚え、メニュー用の窓を `SetForegroundWindow` してから `TrackPopupMenu` (項目: 隠す / 出す、見るだけ / 動かせる、終了)。
  閉じた後、メニュー用の窓がまだ前面で、覚えた窓が有効なら 1 回だけ前面を戻す。前面化の成否・戻した結果・閉じ方 (選択 / Esc / 外側のクリック) が分かる範囲をログに書く。
  メニュー表示中に届いたホットキーは `EndMenu` でメニューを閉じてから処理する。
- ドロップ: 付箋の窓を board スレッドで `OleInitialize` + `RegisterDragDrop` し、エクスプローラーからのファイルのドロップを受ける (パスをログに書くだけ)。見るだけの間は拒否する (`DROPEFFECT_NONE`)。
- DPI: `WM_DPICHANGED` で推奨矩形を採用し、旧 DPI・新 DPI・推奨矩形をログに書く。`WM_DISPLAYCHANGE` もログに書く。
- 起床: main スレッドから 1 秒ごとに制御窓へ `PostMessageW` で「生存確認」を送り、受けた時刻をログに書く (メニュー表示中にも届くか)。
- 終了: メニューの「終了」またはコンソールの Ctrl+C で全部の窓を壊し、`UnregisterHotKey` してログを閉じる。

### ログの形式

1 行 1 イベント、`時刻(ms) イベント名 key=value ...`。最初の行に OS の版・モニターの一覧 (位置・作業領域・DPI)・mode を書く。

## 守ること

- 製品のコード (src/ の bin 以外) を変えない。設定・data-dir・レジストリに書かない。
- **cargo のビルド・テストは実行しない**。`cargo fmt` (引数なし) だけは実行してよい。コミットはしない。
- 不明な Win32 の挙動を推測で埋めない。試作はログに事実を書くだけにし、判断はしない。

## 完了の報告に書くこと

- 作ったファイル、Cargo.toml の変更、ビルドのコマンド (`cargo build --features dev-tools --bin ref_board_probe` など)。
- サブ PC で確かめる手順の案 (§15 の S1〜S4 ごとに、操作と、ログのどの行を見れば判定できるか)。
