# §1.1263 動画・音楽のシークバーの上でホイールを回すと、カーソルが左右に動く

- 状態: 実装済み・関連テストとサブ PC2 の実機確認は済み (2026-12-26、v6.7。結果は release-verification-records.md)。§1.1212 の操作カスタマイズ画面 (901f37797) を取り込んだ作業枝。
- 要件と決定の正本: [next-release-backlog.md](next-release-backlog.md) の §1.1263。
- 設計時のコードの場所は `c6c871ea7` のもの。実装前にホイールの入口順・send_control の FIFO・bottom_front_regions・速度端数・共用設定 UI の前提が現コードでも成立することを確認。実行時の動きは未確認。

## 1. 決まっていること (利用者 2026-12-24)

- シークバーの上では常にこの動き。オン・オフの設定は作らない。
- MPC-BE と同じく、**マウスのカーソルそのもの**を左右に動かす。再生位置は変えない。変わるのはクリックしたときだけ。
- 既定は下回転 = 右、上回転 = 左 (2026-12-27 に変更、理由は下記)。1 ノッチ 5 px、Shift で 10 px、Ctrl で 1 px。向きと幅は設定で変えられる。

2026-12-27 利用者決定: 既定を「上へ回すと右」から「下へ回すと右 (先の時刻)、上へ回すと左」に変更した。画像のシークバー上のホイールと、動画・音声の通常ホイールをシークにした場合はいずれも下回転で進むため、同じ操作は同じ動きにする判断基準 K1 にそろえる。5ch の要望「上で右」(MPC-BE と同じ) は設定で選べる。設定名・AI の設定名・true = 上へ回すと左の意味は変えず、UI と AI の候補は既定を先にする。未公開の設定なので移行は不要。

## 2. 対象

シークバーは画面ごとではなく、描き方で 2 つにまとまる。

| 対象 | 描く所 | 出る画面 |
| --- | --- | --- |
| 動画の下部バーのシーク行 | `native_presenter/render_core.rs` の `native_seek_row_rects` | 動画の全画面・ウィンドウ内・F12 の別ウィンドウ・音声モードの VST 表示中 |
| 音楽の下部バーのシーク行 | `ui_music_panels.rs` の `draw_music_bottom_hud` (egui) | 音声ファイル、音声モードの動画 (別ウィンドウも同じ) |

音楽にも入れる。見た目をそろえてある 2 つのバーで動きが違うと、かえって分かりにくいため。

対象外 (今の動きのまま): シークストリップ (ホイールは表示範囲の変更)、音楽の中央の波形 (複数行で、左右の端の考え方が合わない)、画像のシークバー、一覧の中の動画プレビュー (操作できない表示)、mIV Remote の画面、動画編集の exe。

## 3. ホイールを受ける順番

### 3.1 動画

`push_native_wheel_event` の順番に 1 段だけ足す。

1. 音量の正規化スキャン中の専用処理 (今のまま。スキャン中はシークできない)
2. 前面の UI (確認の窓、タッチの案内、VST、スクロールするパネル、メニュー) (今のまま)
3. 速度のボタン (今のまま)
4. **シーク行 (新)**
5. シークストリップ → 360 度 → 拡大 → タイルの列数 → 普通の割り当て (今のまま)

シーク行が受ける条件は、次の全部。

- 下部バーとシーク行が出ていて、ポインタが当たり判定の中にある。
- その場所を前面の小窓 (速度の小窓、プレビューのボタンなど) が覆っていない (`bottom_front_regions`)。
- 長さが分かっていて、位置の操作ができる (バーのクリックが効くのと同じ条件)。長さが分からないときは今までの動きに任せる。

受けたら、修飾キーが何であっても後ろへは渡さない。**シークバーの上では、前後のファイル送り (Shift を含む)・音量・360 度の視野・拡大・タイルの列数にホイールが使えなくなる。** 決定どおりだが、公開文書に書く。

サムネイルのプレビューを出さない設定のときも動く。条件に入れると「常に」ではなくなるため。

### 3.2 音楽

`prepare_music_hud_for_wheel` の後、普通のホイールを集める前の所で、シーク行の分を消費する (速度のボタンと同じ考え方)。受ける条件と、修飾キーの扱いは動画と同じ。Ctrl+ホイール (波形の 1 行の秒数) は、シーク行の上でだけ効かなくなる。

## 4. 動かし方

### 4.1 量

- 幅は**物理ピクセル**で数える。表示倍率・UI 倍率を掛けない。MPC-BE の値 (5・10・1) と同じ意味になり、Ctrl の 1 が、選べる一番細かい位置になる。
- 設定の幅を `w` とする。普通 = `w`、Shift = `w × 2`、Ctrl = 1。既定 `w = 5` で決定の値になる。Shift と Ctrl を両方押したときは Ctrl を優先する。Alt は見ない (普通と同じ)。
- 120 に満たない細かい回転は、ピクセルの端数としてためる。向きが変わる、行を離れる、で捨てる。今の `speed_wheel_remainder` と同時に使うことは無いので、**1 つの入れ物に「どちらの端数か」を持たせ**、2 つ目の変数を足さない。

### 4.2 端

- バーの左端・右端で止まる。越える分は捨てる。止まった後も、ホイールはシーク行が受ける (前後のファイルへ送らない)。
- 止める位置は、当たり判定の内側に入る物理ピクセルにする。外へ出ると、次の 1 ノッチが普通の割り当てに渡ってファイルが替わるため。

### 4.3 動画のカーソルの動かし方

- カーソルの移動は、同じ世代の窓が表示中で、入力の持ち主が `Owned` のときだけ通し、`Released`・`Unknown` では移動だけを捨てる。

- 位置を決めて渡すのではなく、「今の場所から右へ何 px。範囲はここからここまで」を窓を持つスレッドへ渡す。そこで今のカーソル位置を取り、範囲の中にあれば足して、端で止めて `SetCursorPos` する。範囲の外にあれば (利用者が動かした後なら) 何もしない。
- **窓へ渡す絵の情報 (`publish_visual`) には載せない。** 最新の 1 つだけが残る作りなので、速く回すと途中の分が消える。`InterruptImeComposition` と同じく、順番に届く `send_control` の側へ回す。
- 動かした後の `WM_MOUSEMOVE` は、手で動かしたときと同じ入口へ届く見込み。プレビュー・縦線・カーソルの自動非表示はその入口に任せ、専用の更新は足さない。
- 複数のモニタで座標が負になる場合があるので、符号付きのまま扱う。

### 4.4 音楽のカーソルの動かし方

- egui の `CursorPosition` は使わない。描き終わりに 1 回だけ反映され、絶対位置で渡すので、続けて回したときに古い位置から計算しうる。動画と同じ小さな関数 (今の位置を取る → 範囲を見る → 足す → `SetCursorPos`) を UI スレッドから呼ぶ。
- 範囲は、窓の中の位置 (`ViewportInfo::inner_rect` と points → ピクセルの倍率) から画面の座標に直す。`inner_rect` が取れないときは、受けるだけで動かさない。

### 4.5 ボタンやタッチと重なったとき

マウスのボタンが押されている間とタッチの接触中は、**受けるが動かさない**。ドラッグ中にカーソルを動かすと、ドラッグでのシークになり、再生位置が変わるため。

### 4.6 減らした状態

- 「ホイールで選んでいる仮の位置」を持たない。位置はカーソルだけが持つ。これで、クリック先・プレビュー・縦線との食い違いが起きない。
- 「最後にホイールで動かしたか」の印も持たない。手で動かしたのと同じに扱う。

## 5. 設定

- 置き場所は「動画・音声の通常ホイール」のすぐ下。release/v6.7 では操作カスタマイズの「設定 → マウスボタン」と、環境設定の「動画」の両方に出る (`preferences/pages.rs` の描画関数を共用)。master の「動きの設定」への移設は §1.1212 とともに v6.8 へ回す。
- 項目は 2 つ。

| 項目 | 選択肢 | 既定 |
| --- | --- | --- |
| シークバーの上のホイール | 上へ回すと左 / 上へ回すと右 | 上へ回すと左 |
| 1 回で動く幅 | 1〜100 ピクセル | 5 |

- 説明の文案: 「シークバーの上でホイールを回すと、マウスのカーソルが左右に動きます。クリックすると、その位置へ移ります。Shift を押すと 2 倍、Ctrl を押すと 1 ピクセルずつ動きます。」
- 保存は `ring_shortcuts` の `video_normal_wheel_*` の隣。無い設定は既定値で読む。設定の書き出し・AI からの設定 (`option.*`) も、`video_normal_wheel_*` と同じ所に足す。
- 動画の描画側は設定を直接読まないので、向きと幅を既存の設定の写しに足して渡す。

## 6. 影響

- **§1.1212**: 普通のホイールの割り当ては変えない。シーク行が先に受けるだけ。
- **detached (F12)**: 別ウィンドウの判定・表示先の切り替えには触れない。同じ描画の部品が使われるだけ。実装で触れる必要が出たら、止めて [detached-rework-plan.md](detached-rework-plan.md) §2・§11 に従う。
- **mIV Remote**: IPC・Web の画面に変更は無い。
- **リモートデスクトップ**: ホイールの入口は同じ。手元のカーソルが `SetCursorPos` に付いて動くかは、実機で見る。動かない環境でも再生位置は変わらない。
- まれな失敗 (`GetCursorPos`・`SetCursorPos` の失敗) は割り切り (ログ、何もしない)。

## 7. テスト

- 受ける順番: 前面の小窓・メニュー・速度のボタンが先。シーク行は 360 度・拡大・タイル・普通の割り当てより先。ストリップの上は今のまま。修飾キーの全部の組で、後ろへ渡らない。
- 受けない場合: 長さ不明、行が隠れている、正規化スキャン中。
- 量: 普通・Shift・Ctrl・両方、向きの設定、120 未満の回転、向きの反転、行を離れたとき。
- 端: 止まる位置が当たり判定の中にある (倍率 100・125・150・200 %、奇数の幅)。端で回し続けても、普通の割り当てに渡らない。
- 届き方: 描画が 1 回も進まない間に続けて回しても、移動の指示が全部届く。
- ボタンを押している間とタッチ中: 受けて、移動の指示を出さない。
- 再生位置: ホイールだけでは `Seek` が 1 つも出ない。
- 音楽: 上と同じ順番と量。1 フレームに複数のホイールが来た場合。別ウィンドウ。
- 設定: 編集 → OK → 効果まで通す。旧い設定の読み込み、書き出しと取り込み、AI からの設定、既定値。
- `SetCursorPos` を呼ぶ所は差し替えられる形にし、**テストで本物のカーソルを動かさない**。
- UI スナップショット: 設定の 2 か所。

## 8. 実機で見ること (サブ PC・利用者)

1. 動画の全画面・F12・音楽で、既定では下へ回すと右、上へ回すと左。プレビューの絵と時刻が付いてくる。そのままクリックすると、その位置へ移る。
2. 速く回したときに、取りこぼしや戻りが無い。
3. 両端で止まり、そこで回し続けてもファイルが替わらない。
4. 表示倍率 100 % と 200 %、左側にあるモニタ (座標が負)。
5. カーソルが自動で隠れた後に回す → カーソルが出て動く。
6. バーをつかんで動かしている間に回す → 位置が飛ばない。
7. リモートデスクトップで、手元のカーソルも動くか。

## 9. 公開文書

`video.html` (通常ホイール・シークバー・360 度・拡大・タイルの説明)、`music.html`、`settings.html`、`shortcuts.html`、`tut-video.html`、更新履歴 (シークバーの上では前後のファイル送りが使えなくなること)。`docs/keymap-spec.md` に、固定の入力にする理由を書く。`docs/video-architecture.md` のホイールの順番を直す。

## 10. 実装の引き継ぎ (2026-12-26)

- 設計の動作・対象・設定値は変更していない。当初の設定は `seekbar_wheel_reverse`（false、既定は上記の 2026-12-27 決定で true に変更）と `seekbar_wheel_pixels`（5）を追加し、欠落時は serde の既定値を使う。既存の通常ホイールと同様、OK の確定で三者解決し、書き出し・取り込み・option.* に接続した。
- 端数は単一の `WheelRemainder` の Speed / Seek で所有する。Seek の数値単位は 120 分の 1 物理ピクセルとし、小さい整数の回転を先に足してから割る。毎回ピクセルへ割って足す際の丸め誤差を避けるための表現上の詳細で、仮の位置は保持しない。
- egui の Rect::contains は右下も含む。物理範囲は整数の半開区間とし、元の当たり判定へ pixel / scale で戻して両端を補正する。画面原点は別に物理座標へ丸め、負座標も保つ。
- 動画の単発指示は既存の IME 中断と同じ取り出し口で、置換される visual に残る前に send_control へ移す。一度の描画に多数の回転が来ても control キューの枠を回転数だけ使わないよう、既存の指示列を順序のまま一つの FIFO メッセージへまとめる。新しい待機・再試行・位置の状態は作らない。
- 音楽は既存の入力開始位置を再利用し、各 raw event の位置・ボタンを順に読み、シーク行が所有したホイールだけを消費する。再生エラーで下部バーを描かない場合も対象外。
- 別ウィンドウの判定・表示先の切り替えは変更していない。

実装担当は cargo を実行していない。コンパイル・Rust テスト・実機確認・検証バイナリの作成は未実施。PNG も未生成。

追加したテストは `cargo nextest run -p mimageviewer --lib -E 'test(/seekbar_wheel/)'` で選べる（ここでは未実行）。通常の回帰範囲は `playback_overflow`、`playback_speed_music`、`left_panel_lock`、`video_normal_wheel_setting_tests`、`operation_customize_agent`、`operation_customize_share`、`operation_customize_commit_tests`、`preferences::search_index`。

PNG を作るテスト（次の担当が既存の snapshot 更新手順で実行する）:

- `seekbar_wheel_preferences_video_snapshot_dark` → `seekbar_wheel_preferences_video_dark`
- `seekbar_wheel_operation_behavior_snapshot_dark` → `seekbar_wheel_operation_behavior_dark`
- `video_normal_wheel_seek_settings_snapshot_dark` → 既存 `video_normal_wheel_seek_settings_dark` の更新

追加したテスト名（未実行）:

```text
agent_operations_seekbar_wheel_readback_persistence_and_settings_projection
operations_seekbar_wheel_choices_edits_reset_and_invalid_values
seekbar_wheel_1263_amount_modifiers_reversal_and_ownership
seekbar_wheel_1263_fine_native_deltas_do_not_lose_pixels
seekbar_wheel_1263_fractional_dpi_round_trip_keeps_endpoint_owned
seekbar_wheel_1263_inclusive_integer_right_bottom_accept_inward_motion
seekbar_wheel_1263_physical_edges_and_live_cursor_accumulation
seekbar_wheel_bundle_round_trip_and_old_bundle_defaults
seekbar_wheel_cursor_commands_survive_visual_overwrite_and_route_only_to_original_epoch
seekbar_wheel_edit_commit_and_cursor_effect_in_both_dialogs
seekbar_wheel_music_fractions_speed_switch_and_contact
seekbar_wheel_music_front_scope_duration_and_origin
seekbar_wheel_music_leaving_and_returning_discards_fraction_in_order
seekbar_wheel_music_modifiers_order_physical_pixels_and_edges
seekbar_wheel_music_player_error_disables_hidden_seek_row
seekbar_wheel_music_uses_each_events_pointer_position
seekbar_wheel_native_batch_65_through_256_uses_one_control_slot_in_order
seekbar_wheel_native_buttons_consume_without_movement_or_seek
seekbar_wheel_native_fraction_resets_on_leave_and_owner_change
seekbar_wheel_native_gates_and_front_surfaces
seekbar_wheel_native_modifiers_precede_all_background_routes_without_seek
seekbar_wheel_native_physical_bounds_stay_inside_hit_rect_at_all_scales
seekbar_wheel_native_touch_consumes_without_movement
seekbar_wheel_operation_behavior_snapshot_dark
seekbar_wheel_pair_merges_independently_from_ring_and_normal_wheel
seekbar_wheel_preferences_video_snapshot_dark
```

## 11. レビューとテストの記録 (2026-12-26)

- 実装レビュー (GPT-6.1 Sol / xhigh、実装とは別の会話): 1 回目 REQUEST_CHANGES (P2 1 件: カーソルを動かす時点で入力の持ち主を確かめていない)。直した後の再確認で、上の指摘は対応済み、新しい P2 1 件 (音楽で、シーク行と別の欄のホイールが同じコマに混ざると、別の欄のスクロールが二重になる)。元の `discard_pending_scroll()` に戻し、合計の量を見るテストを足した。戻した後の 3 回目のレビューは頼んでいない。
- agy: ACCEPT_WITH_FIXES。操作カスタマイズの確定から開いている動画への設定の同期、前面の小窓・リングの判定、テストの不足を直した。「スクロールの残りを消さない」という指摘は、上の二重計上のもとになるため採らない。
- 関連テスト 2,230 件成功 (358fd547c)。見本画像 5 枚を更新。実機はその後、サブ PC2 で確認済み。

## 12. release/v6.7 の旧画面への復元 (2026-12-26)

§1.1212 の取り消しで失われた設定行を、master と同じ文言・範囲・ID・読み上げ名で旧画面の共用関数へ戻した。ダイアログ検査の選択肢と参照先、確定テストの描画先を合わせ、動画テスト用の `drain_chrome_snapshots` だけを復元した。新しい割り当て用の `NativeOverlayRingPickerStyle` / `style` が残った動画テストの初期化も旧構造体へ合わせた。

この復元について行ったのはソース・テスト名・差分の静的照合だけ。コンパイル、テスト、画像の更新、独立レビュー、実機確認は未実施。§11 の既存の検証結果は今回の差分の検証を示さない。
