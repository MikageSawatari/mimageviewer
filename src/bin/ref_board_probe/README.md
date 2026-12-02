# ref_board_probe — §1.975 S1〜S4 の使い捨て試作

製品には組み込まない standalone Win32 probe。mimageviewer の lib・設定・DB・data-dir を使わず、指定されたログだけを書き出す。
固定入力は製品の keymap の対象外。実装担当はビルド・テスト・実機実行をしていない。独立レビューは別担当。

## ビルドと起動（設計担当・サブ PC 担当向け）

通常のリポジトリの Windows ビルド前提を満たした PC で、ルートから実行する。
パッケージ共通の依存・build.rs の準備は必要だが、probe のソースは製品 lib を参照しない。

```powershell
cargo build --features dev-tools --bin ref_board_probe
.\target\debug\ref_board_probe.exe --mode dcomp --log .\probe-dcomp.log
# 終了してから比較対象を起動
.\target\debug\ref_board_probe.exe --mode layered --log .\probe-layered.log
```

サブ PC へは生成した `ref_board_probe.exe` をコピーする。製品の exe は起動しない。
引数省略時は dcomp、ログは exe の隣の `ref_board_probe.log`。ログは起動ごとに上書きするため、比較・競合の各プロセスには別の `--log` を指定する。
コンソールの Ctrl+C、またはメニューの「終了」で止める。コンソール窓の強制終了は正常終了の確認に使わない。

| 入力 | 操作 |
| --- | --- |
| Ctrl+Shift+Alt+Z | メニュー（H: 隠す/出す、M: 見るだけ/動かせる、Q: 終了） |
| Ctrl+Shift+Alt+X | 見るだけ/動かせるの直接切替 |
| Ctrl+Shift+Alt+C | 隠す/出すの直接切替 |
| 左ドラッグ | 自前 capture で移動 |
| ホイール | カーソル中心の倍率変更（幅 80〜2400 px） |
| 右クリック | 付箋のメニュー |
| Explorer からドロップ | パスをログに記録。ファイル内容は開かない |

## ログの読み方

各行は `起動からのms イベント名 key=value ...`。文字列は JSON の引用・エスケープで一行に収める。
`startup` に OS の版、物理画面矩形・作業領域・DPI・主モニター、mode、スレッド ID、起動時の Unix ms がある。
初期付箋は id=0 が主モニター、id=1/2 が（あれば）副モニター。倍率は 1.0/0.8/1.2、不透明度は 255/204/128。
画像の左寄りは alpha=255、中央は alpha=0 の穴、右寄りは半透明のグラデーション。

`result="Ok(...)"` はその API が成功を返したという観測に限る。
`render_submitted` は描画要求、`window_sample.visible` は USER32 の可視フラグ、`opaque_hit` / `hole_hit` は `WindowFromPoint` の戻り値。
これらだけで実画面の描画や背面アプリへのクリック配送を成功と判定しない。
`screen_pixel` は毎秒の画面上の 3 点の色（`COLORREF` は 0x00BBGGRR）。`valid=false` は `CLR_INVALID`。
排他的全画面・保護された表示などで GDI 読み戻しが画面そのものを表すかはこの試作では保証しない。
静止した背景に対する表示/非表示・mode 往復の色の比較に使い、判断できなければ未確認として画面観測を追加する。

## S1 — 描画・透過・非前面化・DPI

1. 静止した背景アプリを前面にし、Z メニューの Esc、または直接キー C で付箋を出す。両方式で繰り返す。
   `show_before/after` の前面 HWND・process が同じか、`render_result`、`d2d_limits.maximum_bitmap_size`（dcomp のみ）を見る。
2. X で動かせる → 見るだけ → 動かせるを複数回往復し、各状態で画像の左寄り・中央の穴・右寄りをクリックする。
   `exstyle` の requested/actual、dcomp の `layered_attributes`、`mode_before/after`、毎秒の `window_sample` と `screen_pixel` を比較する。
   見るだけで背面をクリックした後の `heartbeat.foreground/process`、動かせる状態の `drag_begin` も確認する。
   穴と左寄りで hit が異なるかは観測結果として記録し、方式間で同じ挙動だと仮定しない。
3. 左ドラッグ・ホイールを行う。`position_before/after` の前面、`wheel` のカーソル位置、矩形の変化を見る。
   `gesture_idle reason=button_up before_release=true` が `capture_changed state="Idle"` より前にあるかを見る。
4. 異なる DPI のモニターへドラッグする。`dpi_changed` の旧/新 DPI・推奨矩形、`position_after reason=dpi` の採用矩形、`drag_dpi_rebase` を見る。
   モニター構成変更時は `display_change` を見る。該当環境が無ければ未確認とする。

切り抜き UI は指示書の作成対象に含まれないため、この probe では §15 S1(5) の「切り抜き中の DPI 変更の取消」は確認できない。

## S2 — ゲームとの前後関係

1. 付箋を別モニターへ置き、ゲームをボーダーレスにして前面にする。数秒待ち、C の隠す/出すも行う。
2. 同じモニターで排他的全画面にも切り替え、同じ操作を行う。
3. `heartbeat` のゲームの process、`window_sample` の owner=0・TOPMOST のビット・above・hit、`screen_pixel`、前面変更ログを比較する。
   背景を静止させると表示/非表示の色を比較しやすい。GDI で判別不能な表示は未確認として報告する。

試作は繰り返し raise しない。排他的全画面で見えなくても自動的に異常扱いしない。

## S3 — ホットキー・メニュー・起床・終了

1. 起動時の `hotkey_register` 3 件を確認する。前面が他アプリ/ゲーム、付箋が表示/非表示、動かせる/見るだけの各状態で Z/X/C を使う。
   キーを押し続けたときの `hotkey` 回数も見る。
2. Z を開いたまま 3 秒待つ。`heartbeat menu_active=true` の受信時刻と `heartbeat_post` の sequence を照合し、メニュー中にも制御窓が起きるか確認する。
3. 選択、Esc、外側クリック、Alt+Tab で閉じる操作をそれぞれ行い、続けて Z を開く。
   `menu_foreground` の API 戻り値・実際の前面、`menu_input`、`menu_closed.selected/evidence`、`foreground_restore` を見る。
   `mouse_button` は入力を観測した印であり、外側クリックと断定しない。観測できない閉じ方は `cancel_or_api_failure` のまま残す。
4. メニュー中に X/C/Z、右クリックメニュー中にも X/C を押す。
   `hotkey route=msgfilter|wndproc` → `end_menu` → `menu_closed` → `command` の順、メニューが重ならないことを見る。
5. 別ログを指定してもう一つ probe を起動し、`hotkey_register` の競合時のエラーを採る。最初の probe を終了し、二つ目も終了してから再起動して登録し直す。
6. メニュー終了と Ctrl+C の両方で終了する。`hotkey_unregister`、`drop_revoke`、`window_destroy`、`host_destroy`、`ole_uninitialize`、`board_exit`、`shutdown` を見る。

この probe には Empty の状態や mIV 本体の窓はない。非表示でも制御窓が残ることは確認できるが、製品の Empty/本体を隠した状態は後段の検証対象。

## S4 — STA の Explorer ドロップ

1. 通常権限の Explorer から、動かせる付箋の左寄りにファイル（複数・日本語や空白を含むパスも）をドロップする。
   `ole_initialize`、付箋ごとの `drop_register`、`drag_enter/over`、`drop_path`、`drop_complete` を見る。
2. X で見るだけにして同じ操作を行う。届いた callback では `effect=0` になり、`drop_complete` が増えないことを確認する。
   クリック透過により callback 自体が届かない場合もあるため、無記録だけで拒否の成否を断定しない。`exstyle` と hit の記録も添える。
3. X で動かせるへ戻し、再びドロップを受けるか確認する。
4. ファイルを付箋上へドラッグしたまま X を押す場合も調べ、届いた `drag_over/drop_attempt` の readonly と effect を見る。
   OLE の `GetData` がメッセージを処理した後も状態を再確認し、拒否した場合は `drop_rejected_after_get_data` を記録する。

## API 参照

- [DirectComposition BeginDraw と更新オフセット](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositionsurface-begindraw)
- [TrackPopupMenu と前面窓](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-trackpopupmenu)
- [メニューのメッセージを観測する WH_MSGFILTER](https://learn.microsoft.com/en-us/windows/win32/controls/cc-faq-iemenubar)
