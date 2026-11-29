# §1.933 native 動画の提示後の表示状態・fence 更新

2026-11-28、実装担当のソース確認と変更記録。実機の再現・メモリ測定・コンパイル・テスト成功の記録ではない。
作業開始 HEAD は `629b907e6` (指示書追加のみ。親は `ce2308cfb`)。
ブランチは `fix-933-video-visible`。§1.931 の製品コード・状態・命令には依存しない。

## 1. 原因・修正の契約

提示成功後は、保持中の現フレームを `Visible { frame, fence: 今回の copy_fence_value }` にする。
これが必要な `mark_current_visible` が `debug_assert!` の引数にあり、release では呼ばれないのがコード上の原因。
`FramePresentationState::mark_current_visible` は Hidden→Visible と既存 Visible の fence 更新を担う
(`src/video/mod.rs:2110`)。GPU/CPU の提示そのものは assertion の外なので、最初の絵が出ることと、
次の更新に使う状態が正しいことは別になる。

`NativeFrameOutputContext::did_present_current_frame` (`src/video/mod.rs:4287`) に通常文の更新を集約し、
結果の bool だけを `debug_assert!` へ渡した。helper は `()` を返すため、元の bool 条件としては使えない。
再発防止のソース検査にもこの helper 自身を登録し、assertion 内へ呼出しを移す誤りを検出する。

指示書の候補は10か所だが、本ブランチの実際の更新漏れは9か所。
候補の旧5005行は `debug_assert!(false, "RequestSeekStripWindow ...")` で、状態変更ではない。
修正対象の不足として見逃したのではなく、元ソースを確認して除外した (下表の10行目)。

テストのため、従来の grade / panorama / zoom / canvas の command arm と visibility arm のフレーム処理を
`src/video/frame_refresh.rs` へ移した。本番の出力ループも同じ handler を使う。
`NativeFrameRefreshPresenter` は既存の presenter 呼出しだけを置換する境界で、実装は元の
`NativeRenderCore` メソッドへ転送する。拡縮の prepare / present / commit も既存の関数を共有する。
新しい資源所有者・フラグ・待機・回復処理は追加していない。
show は desired scale → hidden frame の提示 → PTS / 可視状態 / fence / retire → pump show / ack、
hide は pump hide / ack → 現フレームの Hidden 化、という順序を維持する。
同一 placement / candidate prime の分岐、detached 述語、viewport 配送には手を加えていない。

簡素化は、成功後の更新を既存 owner の1つの helper へ揃える形を採用。
長い非同期処理や新しい割込みの組合せを作らないので、モーダル化・再開やrollbackの状態追加は不要。
まれな失敗は既定の割り切りとし、既存のログ・通知と提示失敗処理を維持する。回復の仕組みは足さない。

## 2. 描き直しへの影響 (コードから、実機未確認)

`should_represent_for_visual_change(changed)` は `changed && Visible` だけを許可する
(`src/video/mod.rs:2126`)。grade も同じ条件に委譲する。settled resize も `visible_frame()` が必要
(`src/video/mod.rs:4368`)。grade / panorama / zoom にはさらに「desired scale がない」条件があり、
desired scale があれば既存の拡縮適用経路へ任せる (`src/video/frame_refresh.rs:151`)。

以下の「Hidden 残留時」は、窓は表示されたがフレームの型付き状態だけが Hidden という意味。
その後の背景色・grade・ズーム・パノラマ変更は shader / 設定へ届いても、保持フレームが再提示されず、
表示への反映が止まり得る。settled resize の保持フレーム再提示もできない。
Visible のまま fence だけが古い場合は、可視条件を引き続き満たすので、これだけで次の描き直しが止まるとは言えない。

旧行は作業開始時の `src/video/mod.rs`、現在位置は変更後のファイル。

| 旧行 | 操作・現在位置 | release 修正前の状態と次の操作への影響 |
| --- | --- | --- |
| 4375 | resize の落ち着き後の再提示 (`mod.rs:4382`) | 入口が Visible 限定なので Hidden は作らず、古い fence が残る。背景色・grade・zoom・panorama・次のresizeの可視判定は通る。すでに Hidden 残留中なら、この入口自体が提示できない |
| 4832 | 保持フレームへの拡縮適用 (`mod.rs:4839`) | Visible なら古い fence。Hidden から `keep_hidden_after_present=false` で見せる場合は Hidden 残留となり、上記の視覚変更・settled resize が止まり得る。`true` の場合の Hidden 維持は意図どおり。拡縮は `frame()` を使うので、Hidden 自体は拡縮の実行を止めない |
| 5983 | `SetVideoGrade` (`frame_refresh.rs:188`) | Visible 限定の再提示後、古い fence が残る。これだけでは後続の視覚変更を抑止しない。Hidden 残留後のgrade変更はこの再提示へ到達しない |
| 6025 | `SetPanoramaPose` (`frame_refresh.rs:226`) | Visible 限定の再提示後、古い fence。後続の視覚変更は可視条件を通る。Hidden 残留中は視点変更による再提示が止まり得る |
| 6067 | `SetVideoZoomState` (`frame_refresh.rs:264`) | Visible 限定の再提示後、古い fence。後続の視覚変更は可視条件を通る。Hidden 残留中はズーム・パンによる再提示が止まり得る |
| 6099 | `SetVideoCanvasColor` (`frame_refresh.rs:292`) | Visible 限定の再提示後、古い fence。後続の視覚変更は可視条件を通る。Hidden 残留中は背景色変更による再提示が止まり得る |
| 6364 | `SetWindowVisible(true)` (`frame_refresh.rs:355`、呼出元 `mod.rs:6193`) | hidden frame を提示しても Hidden が残る。停止中は背景色・grade・zoom・panorama・settled resize が反映されなくなり得る。再showは再びhidden提示へ入る。desired scale の提示後も Hidden が残るため、元のreleaseでは同じshow内で重ねて提示される場合もある |
| 6662 | 同一 placement への `PreparePlacement` の再表示 (`mod.rs:6504`) | Hidden からの成功後も Hidden。後続の視覚変更・settled resize を抑止し得る。別のshowで一度絵を出しても、それだけでは状態が直らない |
| 6882 | 新 presenter への `PreparePlacement` prime (`mod.rs:6722`) | 元が Hidden ならそのままで視覚変更・settled resize を抑止し得る。元が Visible なら旧coreの fence が残り、新coreの完了値との比較が正しくなくなる。prime の提示そのものは実行される |
| 5005 | overlay command の到達禁止検査 (現在 `mod.rs` の `send_native_overlay_command`) | 定数 false と診断文字列だけ。状態・fence の変更を持たず、修正不要 |

通常再生が新フレームの提示に成功すると `commit_presented(frame, fence)` が通常文で新しい Visible を作る
(`src/video/mod.rs:8693`) ため、再生中も永久に Hidden のままとは限らない。
停止中は新フレームが来ず、上記の状態不一致が残りやすい。
`SwitchSource` は current を clear (`mod.rs:6268`)、非表示再生は最新1枚へ hold (`mod.rs:8379`)、
終了は clear (`mod.rs:8726`) を行い、別ソースのフレームを再提示のfallbackにはしない。
提示失敗時は、visual/resize は現状態を維持し、show は current を解放する既存処理のまま。
placement の失敗・abort・close のルーティングも変更していない。

## 3. 資源寿命・メモリ (コードから、実測未確認)

結論: **本件の更新漏れでフレームが無制限に積み上がる経路は見つからない**。
ただし、古いfence・Hidden誤分類はコピー完了を待つ保証を弱めるので、リークがないことは無害という意味ではない。
実機でのメモリ量・映像破綻・GPU競合の発生有無は未確認。

- current は `FramePresentationState` の Empty / Hidden / Visible のいずれか1つで、所有する `VideoFrame` は最大1枚
  (`src/video/mod.rs:2033`)。再提示・背景色変更のたびに current を追加するリストはない。
- current が置換されると、Visible は `(frame, fence)` で `present_retire` へ、Hidden は
  `native_reset_unpresented_frame` へ移りその場でdropされる (`mod.rs:4326`, `mod.rs:3928`)。
  CPU の `Vec<u8>` は VideoFrame のdropとともに解放される (`src/video/decoder.rs:1632`, `:1654`)。
- `retire_completed` は非0の先頭 fence が完了値以下なら解放し、未完・0・fenceなしのどの場合も
  `enforce_retire_cap` を呼ぶ (`mod.rs:4307`)。push時にも cap をかける。
  上限は `NATIVE_PRESENT_RETIRE_CAP=4` (`mod.rs:4232`, `:4339`)。
  したがって本ownerの保持量は current 1枚 + retire 最大4枚 (push直後の関数内だけ一時的に5枚のretire) まで。
  完了値がない場合の上限を確かめるheadlessテストも追加した。
- 同じcore内の古い非0 fence は通常小さい値なので、最新の再提示コピーが未完でも解放可能と判定され得る。
  Hidden 残留のまま置換された場合は retire 自体に入らない。
  問題の方向は「古い値により永久に待つ」よりも、共有slotを早く返し得ること。
  core交換後は旧coreの値が新coreの完了値より大きく、逆に保持が長引く場合もあるが、同じ4枚capに従う。
  どちらも可能性をコードから述べており、実機での発生を確認したものではない。
- copy fence は GPU copy の後に Signal され、今回の値を outcome に返す
  (`src/video/native_presenter/render_core.rs:8033`, `:8054`)。
  `D3d11Frame::drop` は所有HANDLEを閉じ、pool slot の `in_use=false` と通知を行う
  (`src/video/gpu_renderer/d3d11_device.rs:166`)。
  実テクスチャはpoolやpresenterのCOM参照が保持することがあり、フレームdrop直後に全VRAMが減るとは限らない。
- 共有出力poolは `OUTPUT_RING_SIZE=16` と grow条件で有界
  (`src/video/gpu_renderer/d3d11_device.rs:72`, `:1516`, `:1576`)。
  presenterの共有テクスチャcacheは8件 (`render_core.rs:94`, `:8885`) で、source switch時にclearされる
  (`src/video/mod.rs:6287`、`render_core.rs:8065`)。
  旧swapchain surfaceの保持も1世代 (`render_core.rs:2736`, `:7433`)。
  これらの保持はcurrent/retireの枚数とは別のCOM参照であり、足し算を「常にその枚数の別テクスチャ」とは解釈しない。
- placement交換時には旧core由来のretire prefixを fence 0 にして4枚capへ委ねる既存処理がある
  (`mod.rs:6901`)。この契約は変えていない。

アプリ全体・別decoder世代・別viewerやdriver内部のメモリまで一定であるという結論ではない。
ここでの判断は、この更新漏れとcurrent/retireおよび関連する既存の有界cacheに限る。

## 4. 全src監査の判断と回帰防止

開始HEADの `src/` を再帰走査し、コメント・文字列・raw文字列・文字literalを除外した実呼出し297件 / 98ファイルを確認。
引数内の呼出しと、独自getter / predicateの定義も照合した。
今回外へ出したのは状態更新13か所 (動画9 + サイドカー2 + 見開き2) と、局所iteratorの消費3か所。
残る281件は値・定数・読み取りpredicate・副作用のない一時値の計算。

動画以外の追加箇所 (旧行):

| 箇所 | 判断 |
| --- | --- |
| `src/app/sidecar_restore.rs:2570`, `:3280` | `install_sidecar_restore_result(None, effects)` は `&mut self` を取り、サイドカー復元のglobal/live-context effectsを適用する (`:3544`)。releaseでも必ず通常文で呼び、返ったwarningだけを検査 |
| `src/ui_fullscreen.rs:54828`, `:54829` | 保持した見開き描画の `draw_fs_display_unit_holdover_for_selection` 内。layoutと描画素材のoccurrence再対応付けを通常文で実行。`FullscreenPageLayout::rebind_occurrences` (`src/displayed_image_transform.rs:1238`) と `FsNavigatorTextureSources::rebind_occurrences` (`src/ui_fullscreen.rs:3348`) は状態を更新する。detached述語・viewport配送の変更ではない |
| `src/ui_fullscreen.rs:613`, `:753`, `:3609` | `Iterator::next(&mut self)` も通常文へ分離。いずれも直後に破棄される局所iteratorの末尾確認で、製品の永続状態への影響はない |

再発防止は `src/debug_assert_audit.rs` のソース検査。`src/lib.rs` の test-only module に登録。
debug_assert / debug_assert_eq / debug_assert_ne の全delimiter・複数行・入れ子を走査し、
診断引数も対象にする。既知の更新関数、collection/channel/iterator操作、mark_ / set_ / retire / fetch_ の
関数名をテスト内に置き、assertion内の呼出しを検出する。コメント・raw/通常文字列・文字literal・lifetimeを区別する。
parser用の小さなfixtureテストも追加した。Rustの型検査・purity解析ではないので、未知の更新関数名はレビューで
一覧へ追加する必要がある。今回の手動監査の代わりに完全な副作用解析をしたとは主張しない。

下表は開始HEADの全箇所。`read only` = 読み取り/比較で変更不要、`moved out: mutation` = 更新を通常文へ分離、
`moved out: local iterator only` = 局所iterator消費を分離。表の行番号は変更前のもので固定する。

| File | Original line (calls; decision) |
| --- | --- |
| `src/ai/detect/ultralytics.rs` | 67 (round_ties_even; read only)<br>71 (round_ties_even; read only) |
| `src/ai/transcript_postprocess.rs` | 40 (value/constant; read only) |
| `src/ai/trt_worker_lifecycle.rs` | 308 (value/constant; read only)<br>348 (value/constant; read only) |
| `src/ai/upscale.rs` | 792 (value/constant; read only)<br>1064 (value/constant; read only) |
| `src/app.rs` | 9956 (get, copied; read only)<br>9986 (value/constant; read only)<br>10433 (value/constant; read only)<br>10446 (value/constant; read only)<br>23387 (mismatch_is_expected; read only)<br>25378 (get, path_eq; read only)<br>40453 (main_folder_history_available; read only)<br>40472 (main_folder_history_available; read only)<br>45181 (Refused; read only)<br>47722 (len; read only)<br>52110 (is_none; read only)<br>52111 (is_none; read only)<br>63307 (value/constant; read only)<br>63655 (is_none; read only)<br>66016 (value/constant; read only)<br>66017 (value/constant; read only)<br>80479 (len; read only)<br>91629 (conceal_rescale_exact_enough; read only) |
| `src/app/agent_favorite.rs` | 163 (mcp_content_chars, is_ok_and; read only) |
| `src/app/agent_operations.rs` | 115 (check_budget, is_ok; read only) |
| `src/app/agent_settings.rs` | 249 (is_none; read only)<br>255 (check_settings_budget, is_ok; read only) |
| `src/app/book_shelf.rs` | 76 (book_order_saving; read only) |
| `src/app/close_return.rs` | 526 (value/constant; read only)<br>764 (projected_viewer_context_id; read only) |
| `src/app/detached_page_overview.rs` | 87 (len; read only) |
| `src/app/metadata_import_refresh.rs` | 473 (windows, all; read only) |
| `src/app/native_video.rs` | 6030 (value/constant; read only)<br>6118 (value/constant; read only)<br>10337 (value/constant; read only)<br>10398 (contains; read only)<br>13200 (value/constant; read only) |
| `src/app/sidecar_restore.rs` | 1934 (is_none; read only)<br>2570 (install_sidecar_restore_result, is_none; moved out: mutation)<br>3280 (install_sidecar_restore_result, is_none; moved out: mutation) |
| `src/app/smart_folder.rs` | 1701 (value/constant; read only)<br>3740 (value/constant; read only)<br>8620 (value/constant; read only)<br>9619 (as_ref, is_none_or, len; read only) |
| `src/app/snapshot_ops.rs` | 306 (value/constant; read only)<br>990 (len; read only)<br>998 (len; read only)<br>1008 (len; read only) |
| `src/app/startup_ops.rs` | 1479 (is_none; read only) |
| `src/app/tests.rs` | 13009 (get; read only) |
| `src/app/top_level_grid_view.rs` | 2159 (SmartFolder, definition_id; read only) |
| `src/app/viewer_context_registry.rs` | 3703 (into_iter, all, is_pending, mounted; read only) |
| `src/audio_decode.rs` | 908 (format, F32; read only)<br>909 (is_packed; read only) |
| `src/audio_thumbnail.rs` | 377 (value/constant; read only)<br>378 (value/constant; read only) |
| `src/collection_store/db.rs` | 515 (revision; read only) |
| `src/collection_store/read_lease.rs` | 188 (value/constant; read only)<br>189 (value/constant; read only)<br>191 (value/constant; read only) |
| `src/colorize.rs` | 228 (value/constant; read only)<br>844 (value/constant; read only)<br>1098 (value/constant; read only)<br>1101 (value/constant; read only) |
| `src/context_menu_model.rs` | 770 (parent; read only)<br>856 (value/constant; read only)<br>1487 (parent; read only) |
| `src/displayed_image_transform.rs` | 1132 (value/constant; read only)<br>1201 (is_none_or; read only) |
| `src/dupe/dct_phash.rs` | 26 (value/constant; read only) |
| `src/everything_results.rs` | 88 (value/constant; read only) |
| `src/export_crop.rs` | 332 (value/constant; read only) |
| `src/filename_stack.rs` | 169 (len; read only)<br>430 (iter, flat_map, all, contains_key, normalize_path; read only)<br>438 (iter, all, windows, normalize_path, compare, name_key, name_of, is_gt; read only) |
| `src/filename_stack_ui.rs` | 943 (Standard, is_rating, Normal, Prepared, Subfolder; read only) |
| `src/folder_pane.rs` | 1453 (value/constant; read only) |
| `src/global_search_ui.rs` | 2582 (len; read only)<br>2866 (len; read only) |
| `src/grid_item.rs` | 824 (is_size; read only)<br>909 (is_some_and; read only) |
| `src/image_combine/layout.rs` | 228 (iter, all, fract; read only) |
| `src/image_combine/render.rs` | 42 (right, bottom, iter, all, fract; read only) |
| `src/io_semaphore.rs` | 243 (value/constant; read only) |
| `src/key_input.rs` | 1315 (value/constant; read only)<br>1319 (value/constant; read only)<br>3691 (windows, all; read only) |
| `src/keymap.rs` | 9057 (trigger; read only)<br>9098 (trigger; read only)<br>9220 (trigger; read only)<br>9221 (press_multiplicity; read only)<br>9253 (trigger; read only)<br>9379 (trigger; read only)<br>9417 (trigger; read only)<br>9465 (trigger; read only)<br>9484 (trigger; read only)<br>9510 (trigger; read only)<br>9607 (trigger; read only)<br>9697 (trigger; read only)<br>9716 (trigger; read only)<br>9754 (trigger; read only)<br>9773 (trigger; read only)<br>10184 (value/constant; read only) |
| `src/local_adjust_effect_ui.rs` | 2226 (is_tone_detail_effect; read only)<br>3254 (is_focus_motion_effect; read only)<br>4026 (is_distort_effect; read only) |
| `src/log_writer.rs` | 186 (value/constant; read only)<br>379 (value/constant; read only) |
| `src/materializer.rs` | 1561 (temp_ownership_transition, stage; read only) |
| `src/metadata_transfer.rs` | 1636 (len; read only)<br>6653 (map, unwrap_or; read only) |
| `src/mouse_seek_debug.rs` | 571 (value/constant; read only) |
| `src/native_name_dialog.rs` | 134 (as_ptr; read only) |
| `src/panorama.rs` | 1093 (is_enabled; read only) |
| `src/pdf_loader.rs` | 3227 (value/constant; read only)<br>5015 (value/constant; read only)<br>5073 (value/constant; read only)<br>6620 (load; read only) |
| `src/remote_ipc/container.rs` | 1199 (is_none; read only)<br>1200 (is_none; read only)<br>1201 (value/constant; read only)<br>1202 (is_none; read only)<br>1203 (value/constant; read only)<br>1204 (value/constant; read only)<br>1208 (is_some; read only)<br>1213 (value/constant; read only)<br>1218 (is_none; read only)<br>1219 (value/constant; read only)<br>1220 (value/constant; read only)<br>1221 (value/constant; read only)<br>1222 (value/constant; read only)<br>1228 (as_deref, is_some_and, starts_with; read only)<br>1480 (value/constant; read only)<br>1536 (is_none; read only)<br>1567 (value/constant; read only)<br>5044 (iter, all, contains_key; read only) |
| `src/remote_ipc/pipe.rs` | 1033 (value/constant; read only) |
| `src/remote_ipc/raw_flights.rs` | 1151 (value/constant; read only)<br>1169 (value/constant; read only)<br>1193 (value/constant; read only) |
| `src/remote_ipc/ui.rs` | 313 (remote_session_logout_transition, phase; read only)<br>327 (remote_session_logout_transition, phase; read only)<br>346 (remote_session_logout_transition, phase, is_some; read only) |
| `src/rename_key_migration.rs` | 4194 (normalize_path; read only) |
| `src/settings.rs` | 2648 (value/constant; read only)<br>2655 (value/constant; read only)<br>2659 (value/constant; read only)<br>2722 (value/constant; read only) |
| `src/settings_db.rs` | 2190 (contains; read only)<br>2191 (contains; read only)<br>3428 (value/constant; read only)<br>4469 (value/constant; read only)<br>4479 (value/constant; read only) |
| `src/settings_restore.rs` | 1060 (value/constant; read only) |
| `src/similar_array_owner.rs` | 880 (value/constant; read only) |
| `src/similar_book_engine.rs` | 491 (try_from, len, unwrap_or; read only) |
| `src/similar_db.rs` | 1192 (is_none; read only)<br>1539 (is_none; read only)<br>2294 (is_none; read only)<br>2404 (is_none; read only)<br>2686 (value/constant; read only)<br>2863 (is_none; read only)<br>2935 (is_none; read only) |
| `src/similar_index.rs` | 3029 (value/constant; read only)<br>3037 (value/constant; read only)<br>4681 (value/constant; read only)<br>4684 (value/constant; read only)<br>4772 (value/constant; read only)<br>5329 (kind; read only) |
| `src/spread_shift/model.rs` | 527 (value/constant; read only)<br>528 (value/constant; read only)<br>529 (value/constant; read only)<br>530 (value/constant; read only)<br>531 (value/constant; read only)<br>532 (value/constant; read only) |
| `src/tag_prewarm.rs` | 213 (ptr_eq; read only) |
| `src/thumb_loader.rs` | 3724 (value/constant; read only)<br>4401 (value/constant; read only) |
| `src/ui_adjustment_panel.rs` | 12909 (has_pending_local_adjust_edit; read only) |
| `src/ui_dialogs/archive_convert.rs` | 634 (value/constant; read only)<br>641 (value/constant; read only)<br>645 (value/constant; read only) |
| `src/ui_dialogs/caption_job.rs` | 121 (is_none; read only) |
| `src/ui_dialogs/preferences.rs` | 3016 (is_none; read only) |
| `src/ui_dialogs/tag_editor.rs` | 227 (tag_writer_has_unpublished_jobs; read only) |
| `src/ui_folder_pane.rs` | 375 (height, abs; read only) |
| `src/ui_fullscreen.rs` | 593 (value/constant; read only)<br>613 (next, is_none; moved out: local iterator only)<br>706 (value/constant; read only)<br>753 (next, is_none; moved out: local iterator only)<br>1566 (get, copied; read only)<br>1586 (value/constant; read only)<br>1587 (value/constant; read only)<br>1590 (value/constant; read only)<br>1599 (categorized; read only)<br>1607 (value/constant; read only)<br>1613 (categorized; read only)<br>1620 (value/constant; read only)<br>1621 (value/constant; read only)<br>1637 (value/constant; read only)<br>1643 (value/constant; read only)<br>1649 (value/constant; read only)<br>1655 (value/constant; read only)<br>1662 (value/constant; read only)<br>1668 (value/constant; read only)<br>1673 (value/constant; read only)<br>1675 (value/constant; read only)<br>1681 (value/constant; read only)<br>1688 (value/constant; read only)<br>1866 (get, copied; read only)<br>2097 (value/constant; read only)<br>3514 (len; read only)<br>3580 (value/constant; read only)<br>3581 (is_none_or; read only)<br>3595 (value/constant; read only)<br>3596 (is_none; read only)<br>3609 (next, is_none; moved out: local iterator only)<br>5084 (value/constant; read only)<br>14487 (SimilarBookVisit; read only)<br>18145 (len; read only)<br>18169 (value/constant; read only)<br>18177 (value/constant; read only)<br>18995 (value/constant; read only)<br>19012 (len, Singleton; read only)<br>24286 (value/constant; read only)<br>24942 (value/constant; read only)<br>24943 (value/constant; read only)<br>30508 (value/constant; read only)<br>45659 (value/constant; read only)<br>50566 (value/constant; read only)<br>54828 (rebind_occurrences; moved out: mutation)<br>54829 (rebind_occurrences, first, and_then, page_turn_unit_binding; moved out: mutation)<br>54835 (value/constant; read only)<br>56019 (iter, all, as_ref, is_some_and, page_material_kind; read only) |
| `src/ui_fullscreen/draw_icons.rs` | 314 (is_positive; read only) |
| `src/ui_fullscreen/page_turn.rs` | 3406 (value/constant; read only) |
| `src/ui_main.rs` | 20685 (height, abs; read only)<br>22958 (value/constant; read only)<br>23153 (height, abs; read only)<br>24072 (height, min; read only) |
| `src/ui_metadata_panel.rs` | 533 (len; read only)<br>596 (len, min; read only)<br>859 (len; read only)<br>860 (len; read only) |
| `src/ui_video_tile.rs` | 72 (decide_seek_strip_surface; read only) |
| `src/undo_ops.rs` | 852 (tag_maintenance_in_progress; read only)<br>1337 (value/constant; read only)<br>1338 (contains_key; read only) |
| `src/video/audio.rs` | 1151 (len; read only) |
| `src/video/audio_diagnostics.rs` | 293 (value/constant; read only) |
| `src/video/clock.rs` | 617 (value/constant; read only) |
| `src/video/decoder.rs` | 1559 (current_seek_serial; read only)<br>7004 (format, F32; read only)<br>7005 (is_packed; read only)<br>7009 (is_null; read only) |
| `src/video/dsp/mod.rs` | 3253 (len; read only) |
| `src/video/engine/actor.rs` | 469 (value/constant; read only)<br>582 (value/constant; read only)<br>619 (is_finite; read only) |
| `src/video/engine/clock.rs` | 164 (is_finite; read only)<br>169 (is_finite; read only) |
| `src/video/frame_selection.rs` | 98 (value/constant; read only) |
| `src/video/media_timeline.rs` | 50 (is_finite; read only) |
| `src/video/mod.rs` | 2015 (value/constant; read only)<br>4375 (mark_current_visible; moved out: mutation)<br>4832 (mark_current_visible; moved out: mutation)<br>5005 (value/constant; read only)<br>5983 (mark_current_visible; moved out: mutation)<br>6025 (mark_current_visible; moved out: mutation)<br>6067 (mark_current_visible; moved out: mutation)<br>6099 (mark_current_visible; moved out: mutation)<br>6364 (mark_current_visible; moved out: mutation)<br>6662 (mark_current_visible; moved out: mutation)<br>6882 (mark_current_visible; moved out: mutation)<br>7550 (value/constant; read only)<br>8311 (value/constant; read only)<br>8312 (is_empty; read only)<br>8406 (len; read only)<br>8444 (is_none; read only) |
| `src/video/native_presenter/panorama_pipeline.rs` | 431 (value/constant; read only) |
| `src/video/native_presenter/render_core.rs` | 10156 (value/constant; read only) |
| `src/video/native_touch.rs` | 791 (value/constant; read only) |
| `src/video/native_ui_smoke.rs` | 3691 (value/constant; read only) |
| `src/video/native_window_host.rs` | 123 (value/constant; read only)<br>132 (is_none_or; read only)<br>461 (render_targets, presenter, generation; read only) |
| `src/video/native_window_pump.rs` | 2218 (is_none; read only) |
| `src/video/seek_strip_wave.rs` | 680 (value/constant; read only) |
| `src/video/stream/video_tap.rs` | 284 (format; read only) |
| `src/video/thumbnail.rs` | 665 (value/constant; read only) |
| `src/video/tile_thumbnails.rs` | 668 (value/constant; read only) |
| `src/wheel_input.rs` | 159 (value/constant; read only) |
| `src/wic_decoder.rs` | 87 (value/constant; read only)<br>148 (value/constant; read only)<br>355 (value/constant; read only) |

## 5. 追加テスト・検証の引継ぎ

### 独立レビュー追補 (2026-11-28)

設計担当から、`83715d181` の関連テストは debug assertions 有効・無効の両構成で各245/245成功、
独立レビュー (別の Sol xhigh) は **ACCEPT with changes** と報告された。
P3の2件に対応し、show直前の表示済みPTSを3.0へ変えて提示後の5.0への更新を検査するよう修正した。
ソース走査は単独のフィールド区切り `:` と turbofish `::<…>` を区別し、
`State { retired: true, .. }` の誤検出防止fixtureを追加した。既存のturbofish検出fixtureも維持する。
今回の追補差分のテストは未実行 (cargoはfmtのみ許可、commit禁止)。上記の245/245成功とは区別する。
差分外の既存P2「AcquireSync の timeout を成功扱い」は別項目として追跡し、§1.933の出荷を止める理由にはしない。

### 初回実装時のテスト・引継ぎ記録

`src/video/frame_refresh_tests.rs` に7件追加 (Windows限定、GPU・HWND・decoder threadを作らない)。
テストは更新処理を通常文で呼び、通常の `assert!` / `assert_eq!` で観測するため、
debug assertions 無効でも検査自体は省略されない。

| テスト名 (`native_frame_refresh_` 以下) | 検査する内容 |
| --- | --- |
| `paused_hide_show_then_canvas_and_grade_represent` | 停止clockのまま本番と同じ visibility / canvas / grade handlerを通す。show 9→10、canvas 10→11、grade 11→12、PTS、retire解放、置換時に最後のfence 12を退役待ちへ渡すこと。同じshow・canvas・gradeの再送は提示しない |
| `hidden_visual_changes_stay_idle_until_show` | 非表示中のcanvas・gradeは提示せず、showで1回だけ提示しVisibleになる |
| `resize_scale_zoom_panorama_update_presented_fence` | 本番のsettled resize関数、拡縮要求handler・prepare / present / commit、zoom / panorama command handlerを通し、9→10→11→12→13を検査。拡縮完了イベントと、次フレーム置換時のfence 13も検査 |
| `show_with_desired_scale_presents_only_once` | desired scaleを持ったHiddenのshowが拡縮適用でVisibleとなり、通常showの重複提示をしない |
| `hidden_scale_keeps_hidden_when_requested` | `keep_hidden_after_present=true` の既存契約を維持し、次のshowでは新しいfenceでVisibleにする |
| `failed_present_does_not_advance_fence_or_pts` | canvas / resize / scale失敗ではfence不変、scale未commit。show失敗はcurrentをclear、既存retireとPTSは維持。Emptyのshowは提示しない |
| `retirement_stays_bounded_without_completed_fence` | 完了fenceがない状態で連続置換してもretireは最大4枚。current clear後も上限を守り、完了値で解放 |

`src/debug_assert_audit.rs` に3件追加: 全srcソース検査、3種類のmacro/delimiter・複数行・入れ子・
generic/UFCS・診断引数の検出fixture、literal/comment/lifetime/後続文を誤検出しないfixture。
これらは全て**追加のみで未実行**。同一placementのpump処理と新core primeはGPU/窓の本番境界に残し、
headlessテストで実際のHWNDやdriver挙動まで確認したとはしない。

設計担当へ依頼するnextest filter (本体lib、通常構成とdebug assertions無効構成の両方):

```text
-E 'test(native_frame_refresh_) | test(frame_presentation_) | test(video_scale) | test(video_grade) | test(debug_assert_)'
```

監査で追加修正した経路の既存回帰も依頼する:

```text
-E 'test(sidecar_restore::tests::) | test(holdover) | test(rebind) | test(backing_click) | test(navigator)'
```

実施した軽量確認は `cargo fmt`、`cargo fmt --check`、`git diff --check` とソースの静的監査のみ。
変更後の静的走査では実呼出し289件、既知の更新呼出しのassertion内残存は0件。
これは追加したRustテストを実行した結果ではなく、ソース監査の結果。
依頼に従い cargo build / test / check / clippy、検証バイナリ作成、製品起動、commitは行っていない。
コンパイル・自動テスト・独立レビュー・実機確認の結果は設計担当で追記する。

## 6. 実機確認の短い案 (まだ依頼・実行しない)

設計担当の自動検証・ビルド後、隔離portableデータを使う確認として、明示承認を得た一回のセッションにまとめる。
目安3〜5分、マウス・キーボードと前面窓を使用。通常のsettingsや利用者の元動画は書き換えない。

1. テスト用動画を開いて一時停止。音声モードへ切り替えてから映像へ戻し、直後に背景色・gradeを変更する。
   再生やseekを挟まず、停止した同じフレームへ両方がすぐ反映されることを確認する。
2. 停止したまま窓をresizeして落ち着かせ、拡縮フィルタ・Vズーム/パンを順に変更する。
   360素材ではパノラマの視点も変更し、次に背景色・gradeが引き続き反映されることを確認する。
3. 停止したまま既存の窓表示/全画面の切替を往復し、同じ背景色・grade変更を1回確認する。
   その後再生・停止・閉じるが従来どおり動くことを確認する。

fence値と退役の厳密な比較はheadlessテストの担当で、見た目だけから値の正しさは判定しない。
メモリ確認を追加する場合は同じ素材・解像度で再表示を数回行い、既存perfログのretire/cache/pool項目を比較する。
単発のVRAM増減だけを本件のリークと断定せず、再現があれば別途根拠を採取する。

### 6.1 実機確認の手順 (設計担当が具体化、2026-11-28。まだ依頼していない)

- 比べるもの: 修正前 = インストール版 v5.9.0、修正後 = このブランチの `.\scripts\build-dev.ps1` の版。
  `dev-runtime` profile は release を継ぐので debug assertions が無く、どちらも不具合が出る条件 (release 相当) になる。
- 期待する結果はコードからの見込みで、誰も実機で見ていない。

| # | 操作 | 修正後に期待すること | 修正前の見込み (コードから) |
| --- | --- | --- | --- |
| A | 動画を全画面で開き、Space で一時停止する。Z で音声モードへ切り替えて映像を消し、もう一度 Z で映像へ戻す (再生しない)。左端にカーソルを置いて動画の左パネルを出し、明るさのスライダーを大きく動かす | 止まった画面の明るさがすぐ変わる | 止まった画面が変わらない (再生か seek をすると変わる) |
| B | A と同じく一時停止 → Z → Z の後、F11 で窓表示にし、窓の寸法を変えて手を離す | 寸法の変更が落ち着いた後、止まった画面が新しい寸法で描き直される | 古い寸法の絵を DComp が拡縮したまま残る |
| C | 比較用: Z を挟まずに、一時停止だけで A の明るさの変更をする | 修正前・修正後とも、すぐ変わる | 同じ (Hidden を経ないので不具合の条件にならない) |

- C で変わり A で変わらなければ、修正前の版で不具合の条件を再現できたことになる。
- メモリは見た目では判定しない。気になる場合は A を 10 回くり返し、perf ログの retire / pool の項目を前後で比べる。
