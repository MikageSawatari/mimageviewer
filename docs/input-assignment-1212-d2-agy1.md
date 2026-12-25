# D2 agy 第3意見への対応

実コードの静的確認による記録。コンパイル・試験・実機は未実施。

| 指摘 | 結果・変更・試験 |
| --- | --- |
| 2-1・2-2・2-4 VST | 前の D2c 修正を確認。F12 の一覧受付、ツリー前の消費、VST の Explorer 解決は対応済み |
| 2-4 native メニュー | キーは resolve → Explorer の早期 return、割り当ては NativeVideo 専用入口 → execute_native_video_resolved_action で、双方とも fs_context_menu_idx だけでは拒否しない。★も同じ。egui の image_action_context_allowed はこの native 入口には介在しない。製品変更なし。`d2_native_explorer_and_rating_keep_menu_admission_and_never_seek` で2操作×メニュー開閉×キー／割り当てを比較し、Explorer の起動引数記録、★の値、固定シークが起きないことを検査 |
| 2-3 | 旧 ImageOpenFolder の警告を含む本体は変更なし。ページ一覧は apply_ring_action_in_phase の専用分岐で終わり、page_overview_key_action を持たない旧IDは実行しない。**編集については下記の見立てとの差がある** |
| 2-5 | 背景メニューと一覧キーの更新中受付の差は既存の grid_item_input_allowed によるもの。変更なし |
| 4-1 | メニューも D2 のキー／割り当ても dispatch_native_grid_context_command の PasteEditBundle → request_paste_page_edit_bundle へ合流する。新しい要求や worker は作らない。コメントを現状へ更新。dialog_entry_allowed は呼び出し元のメニューだけを除く既存 modal 拒否であり、キー／割り当ても同じ確認画面の入口として使用できる。既存所有者問題は下記へ分離 |
| 4-2 | D2 の一覧3操作は既存のコピー系・固定 Ctrl+V と同じ grid_clipboard_requests を入口に使用。ROOT、discrete permit、shortcuts_blocked_by_text_input、grid_item_input_allowed を通り、D2c で追加した既存 owner／viewer／ツリーの述語も通る。別窓の現在の前面状態だけで配送済み ROOT edge を捨てる新しい条件は追加しない |
| 4-3 | 通常のローカル検索・評価フィルタは rebuild_visible_indices → finish_visible_selection で選択を可視範囲へ移す。一方、★の targets_matching が明記する履歴復元等の一時的な非可視カーソルに備え、GridPasteEditBundle の対象にも同じ idx_visible を使用。隠れた選択を背景や別項目へ読み替えず拒否。`d2_grid_paste_rejects_hidden_selection_like_rating_targets` で実フィルタ後の選択補正と、古い選択を差し戻した3入口の無効果を検査 |
| 4-3 見開き | fullscreen のメニューも fullscreen_idx の対象を使い、D2 も同じ。`d2_image_edit_bundle_menu_keyboard_assignment_match` を LTR 見開きの基準1／相手2で比較するよう補強。削除は単一 selected を使い、★と同じ追加の idx_visible 防御はない。今回の貼り付けは★の述語へ揃え、削除は変更しない |
| 5-2 の1 | D2c の grid／fullscreen fixture の rebuild_page_identities_for_test を確認済み。今回の native fixture も書き換え後に再構築 |
| 5-2 の2 | d2_grid_targets_and_menu_admission_match にクリップボードを用意。single の有効5行と checked／background の無効行を件数でも固定し、すべて無効でも通る試験にしない。クリップボード無しの理由は既存の専用試験を維持 |

## 見立てとの差: 旧IDを編集中に実行する道

`is_valid_for_right_drag_context(EditMode)` は画像の旧操作のうち CloseMainWindow／QuitApplication／ImageFitModeCycle を除く形であり、ImageOpenFolder は許可される。
共通の欄から来る命令は Legacy の出どころを保ち、画像から継承するボタンも Legacy(Image) を使う。`apply_ring_action_in_phase` に編集一律の拒否はなく、ImageOpenFolder の本体へ届く。
したがって「編集でも画像の割り当ては手前で全て断る」という見立ては、旧IDについては成り立たない。追加された Key(FsOpenFolderInExplorer) が編集で拒否されることとは別。
ImageOpenFolder を指定したページ一覧／編集の公開入口の専用拒否試験は見つからなかった。既存の `assigned_c1_closed_and_unavailable_actions_never_reach_background_image` は別の Key を検査し、C2b の2段解決試験も別の旧IDを使う。旧動作を維持する指示に従い、ここは変更していない。

## 別担当への引き継ぎ: D2以前からの単ページ貼り付け所有者

agy の「確認・worker 回収は ROOT だけ」は誤り。`ui_fullscreen.rs` も `show_edit_bundle_paste_confirm_dialog` を呼び、その先頭が worker を回収する。`page_edit_owner_tests::real_bundle_adjustment_commit_publishes_to_inactive_same_key_context` も mounted sibling からの処理を検査している。

ただし `EditBundlePasteRequest`／`EditBundleApplyPending` は context ID を持たず、App のグローバル欄で、ViewerContextBundle には入らない。メイン側 `render_main_dialogs_after_context` も同じ確認／回収入口を無条件に呼ぶため、元の窓以外で処理される道が既存メニューにもある。

- 既存編集への貼り付けを別窓で要求し、その後メインの描画で確認を処理すると、グローバルの要求をメイン側でも表示できる。そこで確定した場合、`start_apply_page_edit_bundle` の世代／page_path_key 検査はその時点の mounted context で行われる。別世代・別パスなら取消、同じ世代・同じパスなら別 context でも開始できる。
- 確認なしの worker 完了をメイン側が先に回収した場合、DB の書き込み先は要求の固定キーで正しいが、`poll_edit_bundle_workers` の index 再解決・runtime 更新・Undo 無効化は回収時の context を使う。
- 通常補正は `publish_accepted_adjustment_page_edits` が別 context へ公開するため、「全ての編集が別窓へ反映されない」とは言えない。一方で mask／conceal の index 集合、crop、comic、キャッシュ世代と履歴の処理は回収側の欄を使用しており、同じ公開だけでは元窓の全種別の更新を保証できない。

関係箇所: `edit_bundle.rs` の要求型、`edit_bundle_app.rs` の request/start_apply/show_confirm/poll/commit/invalidate、`app/update_phases.rs` のメイン確認表示、`ui_fullscreen.rs` の全画面確認表示、`app/viewer_context_registry.rs` の context 交換。
実行による再現は未実施。既存メニューからも同じ要求・回収を使う構造上の問題として、指示どおり今回の修正対象にしていない。

検証: 今回の `cargo fmt` は1回、終了0。`git diff --check` も終了0。コンパイル・試験・製品起動・他モデルへの依頼・git の変更操作は行っていない。
