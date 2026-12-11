# 次リリース検討バックログ

このファイルは、**いま着手できる**作業候補だけを置く恒久バックログ。
完了した項目はコミット履歴・リリースノート・個別設計メモに任せ、このファイルからは削除する。

判断待ち・再現待ち・見送りは [backlog-on-hold.md](backlog-on-hold.md) へ分けてある。
着手できないものをここに混ぜると、次に手を付けるものを探しにくくなるため。

運用ルール:

- 着手前に `docs/README.md` から該当領域の設計ドキュメントを読む。
- 着手中のものだけ `対応中` と明記してよい。完了したらこのファイルから削除する。
- 着手できなくなったら (再現しない / 利用者の返答待ち / 見送り判断)、節ごと
  [backlog-on-hold.md](backlog-on-hold.md) へ移す。番号は変えない。
- 判断保留・見送りの理由は、次に再判断する人が困らない最小限だけ残す。
- **節番号は既存の最大値の次を使う**。他のドキュメントやコミットから §番号で参照されるので、
  重複させると照合できなくなる (2026-09-03 に §1.169 / §1.170 で実際に起きた)。
- **§1.200 は欠番**。2026-09-08 に 2 つの節が同じ番号を取ってしまい、2026-09-12 に
  それぞれ **§1.224** (一時表示ナビゲーターの未開始クリック) と **§1.225**
  (詳細表示からの静止画シーク・画質設定) へ振り直した。**1.200 は再利用しない。**
  v3.7.0 期の作業台帳など当時の記録に残る §1.200 は、原則 §1.225 を指す。
- **§1.328 の重複を解消 (2026-10-05)**。2026-10-04 に 2 セッションが同じ番号を取った。先に起票した
  master の「ZIP から戻ったときの選択復元」を §1.328 に残し、後から起票した next-file-ops の
  「動画・音声の再生位置バー」を §1.333 へ振り直した。2026-10-04〜05 の記録の §1.328 はどちらかを文脈で読む。
- **§1.407 の重複を解消 (2026-10-20)**。2026-10-20 に 2 セッションが同じ番号を取った。master に先に入り利用者も
  目にしていた「AVIF を専用ライブラリで内蔵デコードする」を §1.407 に残し、dpi-placement-1384 で起票した
  「メインから開く全画面の窓の配置」を §1.408 へ振り直した。dpi-placement-1384 の 733624656〜0748b0879 の
  コミットメッセージに残る §1.407 は §1.408 を指す。
- **ファイルをまたぐ番号の重複 (2026-10-21 に確認、振り直していない)**: §1.334 (本ファイル = zip_loader テストの共有キャッシュ /
  保留側 = MIDI 再生) と §1.252 (本ファイル = UI フォントプレビューの debounce / 保留側 = 動画字幕)。記録の §1.334 / §1.252 は文脈で読む。
- **§1.724の重複を解消 (2026-11-07)**: `db11ebbc5`で先に起票した「非表示ファイル名の一覧」を§1.724のまま本書へ移した。後の`84017d897`で同番号になった「加工内容を選択の窓が広がる」は§1.725へ変更した。同コミット等の旧§1.724は文脈で読む。
- **§1.875・§1.876 の重複を解消 (2026-11-23)**: 本書の「移動後の編集内容の復元確認」を §1.875、「ツールバー空白の右クリック」を §1.876 に残す。`88cbcf094` で保留側へ追加した旧 §1.875「フォルダをまたぐサムネイル列」は §1.881、旧 §1.876「ZIP と通常画像の識別性」は §1.882 へ変更した。過去の参照は内容から読み分ける。
- **設計の正本を個別の plan へ移した項目も、バックログのどちらかに節を残す**。作業候補の
  一覧はこのファイルと [backlog-on-hold.md](backlog-on-hold.md) の 2 つだけで見ているので、
  plan にしか無い項目は存在ごと見落とす。plan が正本のときは、ここには現状と残りだけを
  短く書いて plan へリンクする。
- 依存ライブラリ更新は `CLAUDE.md` のリリース手順チェックリスト Phase 2 と整合させる。

---

## 1. 優先候補

### 1.1049 v6.0.0 の公開時に基準へ一時的に受け入れた rustc 警告 29 種を片付ける (v6.1 候補) — 2026-12-11

- 状態: **未着手 (v6.1 候補)**。v6.0.0 のタグの push で、push 前の警告の検査が v5.17.0 以降に増えた警告で止まった。配布ビルド・ReleaseChecks・利用者の確認が済んだ入力 (`3f0b68a45`) を変えないため、統括の判断でコードは直さず `scripts/warning-baseline.txt` を更新して公開した。動作に関わる警告ではない (未使用の import・使われていない関数・`#[must_use]` の戻り値を捨てるテスト・egui の非推奨 API・`ref_board` の可視性)。
- 主な対象: `src/ref_board/` (未使用 import と `board_driver.rs` の private_interfaces 5 件)、`src/app.rs` の未使用メソッド 5 件、`src/app/sana_colorize.rs::commit_ai_colorize_display_unit`、`src/ui_fullscreen/page_turn.rs` の `paint_flat_page*`・`ui_fullscreen.rs::full_uv_rect`、`src/app/tests/manual_nav_wrap.rs` の `FolderOpenOutcome` 14 件、各テストの未使用 `NodeT`、`egui::ImeEvent::{Enabled,Disabled}`・`egui::Id::new` の非推奨。
- 使われていない関数は、消してよいか (途中の機能の残りでないか) を確かめてから消す。片付けたら `python scripts/check_rust_warnings.py --update` で基準を戻し、減った分を commit に書く。

### 1.1048 検索欄の × と履歴の ▼ で、押せる範囲が分かりにくい (指の形のカーソルにならない) (v6.1 候補) — 利用者報告 (2026-12-11)

- 状態: **未着手 (v6.1 候補)**。v6.0.0 のインストーラ版の確認で利用者が指摘 (利用者の言葉: 「検索欄の×ですが、カーソルの形が変わらないのでどの範囲で押せるのかわかりにくいかもしれません。ただ、履歴の▼ボタンも同じです。」)。v6.0.0 には入れず v6.1 で直す。
- 対象: <kbd>Ctrl</kbd>+<kbd>S</kbd>・<kbd>Ctrl</kbd>+<kbd>G</kbd>・タグビューの検索欄の × (v6.0.0 で追加) と、履歴付きの入力欄の ▼。共通部品は `src/ui_history_field.rs` (`clear_button_key` ほか)。Everything 検索は `src/global_search_ui/everything/ui.rs`。
- 方針の候補: 押せる範囲に入ったら `CursorIcon::PointingHand` にし、範囲の目印 (hover の背景) も揃える。既存の例は `src/feedback.rs`・`src/ui_adjustment_panel.rs` の `.on_hover_cursor(PointingHand)`。× と ▼ だけを直すと他の小さなボタンとずれるので、文字欄に埋め込んだボタン全体で揃えるかを着手時に決める (ドラッグ操作のカーソル変更を既定 OFF にした方針とは別。こちらはクリックの的の表示)。
- UI の見た目が変わるので、snapshot の更新手順 ([ui-snapshot-policy.md](ui-snapshot-policy.md)) に従う。

### 1.1047 §1.1041 の第 3 の意見から出た、全画面の本移動の小さな不整合 (v6.1 候補) — 2026-12-11

- 状態: **調査済み・未着手 (v6.1 候補)**。agy (Gemini 4 Neon) のレビューを Sol xhigh が真偽判定した結果のうち、§1.1046 以外。どれも v5.17.0 から、または §1.1041 で見えるようになった仕様境界で、退行ではない。
- お気に入り検索の結果の中で、全画面のまま書庫へ進むと、全画面が閉じて戻らない (`apply_folder_nav_result` の Favsearch 分岐、`Classifying` を受けた時点で復帰の意図を失う。変換が要らない RAR でも起きる)。既存の typed DFS continuation へ揃える。規模: 小〜中。
- 巻フォルダの名前に `BookScopeKey` が拒む文字 (`:` など) があると、§1.1041 の新しい着地の選択が `.ok()?` で終わり、全画面が閉じる。既存の書庫内 DFS の fallback 契約へ揃える。規模: 小。
- 独立した別ウィンドウ (物理スコープ固定) では、巻フォルダだけの本の 01巻に着地した後の Ctrl+↓ が物理 DFS になり 02巻を飛ばす。既存の明示仕様 (`docs/archive/detached/detached-rework-stage-folder-nav.md`)。変えるなら独立窓の仕様変更として扱う (detached リワークの規則に従う)。
- 判定で「不具合として未立証」「通常条件では成立しない」とされたもの (archive_convert 系の完了 repaint、★固定の target None fallback、同期 Loaded 後の再評価) は採用しない。

### 1.1046 全画面で次の書庫の変換確認・パスワード・エラーが全画面の裏に出て、進めず戻れなくなる / 動画の全画面から次の RAR へ進むと止まる — §1.1041 の第 3 の意見 (2026-12-11)

- 状態: **修正済み・独立レビュー ACCEPT・統括のテスト済み・実機確認済み (2026-12-11、v6.0.0)**。サブ PC2 が master 64ed607b1 の確認用ビルドで、動画の全画面から Ctrl+↑ でソリッドでない RAR へ着地、動画の全画面から Ctrl+↓ でソリッド RAR の確認ダイアログがメイン窓に隠れずに出て確定で全画面着地、静止画の全画面の上に確認ダイアログが出てキャンセル・Esc・確定が効き、キャンセル後もページ送りと Ctrl+↓ が効くことを確認 (写真)。master の lib 全件は 25,441 件成功・1 件 (テストの App 構築検査) を 64ed607b1 で修正。統括の関連 filter (be98591e9) 1385 件すべて成功。独立レビュー Sol xhigh は r1 REVISE (SmartFolder/Collection の要求失効)・r2 REVISE (Collection のパスワード転送漏れ)・r3 ACCEPT・r4 ACCEPT。第 3 の意見 agy は 1 回目 REVISE (ROOT の Esc 退行・要求失効・テストの弱さ)・2 回目 REVISE (Collection のキャンセルで fs_nav_lock 残留)・3 回目 ACCEPT。途中で見つかった既存の不具合も直した: SmartFolder の Ctrl+↓↑ で変換が要る書庫へ進むと worker を開始せず止まる (v5.17.0 から、612a5e288)、Collection の全画面横断で書庫ダイアログをキャンセルするとフォルダ移動が塞がる (v5.17.0 以前から、be98591e9)。経緯: 統括の取り込み 6dd25474d (初版)、d8aa74cb7、7bb77e15a、15c69d17d、612a5e288、350e86d61 (テストのみ)、be98591e9。元の全画面の裏の表示／native 未回収は v5.17.0 から存在し、Esc の退行は 6dd25474d で入り 7bb77e15a で直した。
- (1) 通常の静止画全画面は別の OS ウィンドウ。次の本が変換を要する書庫 (ソリッド・暗号化・入れ子の RAR、7z、LZH) で、確認 (既定の `Ask`)・パスワード・エラーのダイアログが出ると、RAR 系のダイアログは ROOT にしか描かれず、全画面の裏に隠れる。その間は移動要求が残り、共通の modal gate がページ送りと通常のショートカットを止めるので、「進めず、戻れず、固まったように見える」。EPUB 変換と PDF パスワードは全画面側にも描く経路があり、該当しない。非ソリッド・非暗号化・入れ子なしの RAR は確認なしで直接読むので踏まない。
- (2) 修正前は動画のネイティブ全画面 (native backdrop) の分岐が、書庫の変換結果の回収 (`poll_archive_convert_messages`、当時は `show_archive_convert_dialog` の中) を呼ばずに return し、次の本が RAR なら非ソリッドでも採用されず止まっていた。
- 修正: `service_archive_convert` に結果回収と完了後の採用をまとめ、ROOT の `render_update_before_frame` から毎フレーム一度だけ呼ぶ。`show_archive_convert_dialog` は描画と利用者操作だけを担当する。描画先は `archive_convert_dialog_viewport` 一か所で決め、通常静止画全画面は既存 EPUB/PDF と同じ fullscreen callback、通常/embedded は ROOT へ出す。ROOT と全画面で二重に描かない。既存 modal とキャンセルの帰路は維持する。
- native 全画面: EPUB/PDF は静止画 callback には経路があるが、`show_native_video_black_backdrop` に文書ダイアログの overlay 経路はない。確認・パスワード・エラー待ちは `close_native_presentation_for_archive_dialog` から共通の表示 teardown と既存 `retire_media_output` を使い、ROOT へ出す。通常 close にある Smart transition の退役・Collection sequence の取消は行わない。直接読める RAR は従来どおり確認・変換なしで採用する。detached の述語・配送経路は変更していない。
- r1 指摘の真偽: **真**。従来の `close_fullscreen_for_folder_nav_reopen` は `close_fullscreen_content_for_destination` で Smart の fullscreen FolderNav を退役し、Collection sequence を進めた。Collection は `PreparedCollectionPhysicalNavigation` へ移管後も古い `fullscreen_idx` を要求した。表示終了と取消を分離し、移管前は従来の action gate、移管後は既存の typed owner が context・surface/items generation・sequence・exact target membership・revision/watch・保持編集を検証する。MAIN の移管済み OuterFullscreen/Slideshow は出発元の表示 index に依存せず、確定後の先頭着地意図を保持する。他 context の既存 action 条件は変えない。明示 close／別移動／取消による失効は維持する。
- 簡素化の検討: 本移動の受理時点で先に native 全画面を抜ける案は、非同期の RAR 直接読み判定前に適用すると、直接読める RAR でも全画面を抜けるため不採用。採用済み目的地は既存の Smart transition／`PreparedCollectionPhysicalNavigation` で保持し、新しい pending・表示フラグ・継続状態は追加しない。
- 追加テスト (`src/app/tests/manual_nav_wrap.rs`、すべて `boundary_advance_1023_` 接頭辞): `section1046_dialog_phases_draw_only_in_fullscreen_callback` (確認・パスワード・エラーの実 callback pass と ROOT 非描画)、`section1046_confirm_converts_and_keeps_fullscreen`、`section1046_cancel_keeps_book_and_allows_both_directions` (r1 で取消後の別本 B への再移動と A への戻りも追加)、`section1046_renderer_does_not_drain_worker_results`、`section1046_native_direct_rar_completes_without_dialog_rendering`、`section1046_native_physical_request_survives_next_frame_and_lands` (旧 `section1046_native_confirmation_exits_to_root` を改名・強化)、`section1046_native_password_and_error_exit_to_root`。
- r1 の追加テスト: `section1046_native_smart_request_survives_next_frame_and_lands` (`src/app/smart_folder_archive_dialog_1046_tests.rs`)、`section1046_native_collection_request_survives_next_frame_and_lands`、`section1046_native_collection_explicit_cancel_retires_transferred_request` (`src/app/collection_archive_dialog_1046_tests.rs`)。3 経路とも native 表示終了後に複数 service フレームを進め、同じ要求が生存し、確認後に目的の本の先頭へ全画面着地することを検査する。Collection の明示取消による失効も検査する。実 OS ウィンドウの重なりと native presenter は headless 検査の対象外。修正後の実行結果は未取得。
- agy 指摘 1 は **真**。`6dd25474d` で ROOT の描画を `update_frame` 後の `render_update_owner_dialogs` に移し、先に `route_search_escape` が modal の Esc を消費していた。ROOT 描画を `render_main_conversion_dialogs` の元の位置へ戻した。startup overlay、全画面 close navigation の即時採用、native backdrop、静止画 enter 抑止、embedded の各早期 return は return 前に描く。これらと通常経路は排他的なので同じ ROOT pass で二度呼ばず、描画済みフラグは追加しない。viewport 判定と service での単一回収は維持する。
- agy 指摘 3 も **真**。`section1046_confirm_converts_and_keeps_fullscreen` は実 `render_fullscreen_viewport` callback が描いた「変換して開く」の位置へ child viewport の押下・解放を送る形に変更。`section1046_cancel_keeps_book_and_allows_both_directions` は同じ callback へ Esc を送り、再度 B を確定する操作も実ボタン経由にした。`section1046_renderer_does_not_drain_worker_results` は描画先 viewport で本文が描かれたことと、queued password 結果が service まで残ることを検査する。各テストの近くに旧コードで失敗する理由を記載した (旧バイナリでの実行は未実施)。描画先の回帰も ROOT の実 conversion 段を呼び、背後への二重描画を検査する。
- agy 対応の追加テスト (`boundary_advance_1023_` 接頭辞、`src/app/tests/manual_nav_wrap.rs`): `section1046_root_escape_update_frame_cancels_once`、`section1046_embedded_escape_update_frame_cancels_once`、`section1046_native_exit_root_escape_update_frame_cancels_once`。実 `App::ui` → `update_frame` で ROOT に確認が一回だけ描かれ、Esc でキャンセルされ、背面の検索は閉じないことを検査する。embedded では閲覧画面も閉じないことを検査する。修正後の実行結果は未取得。
- r2 指摘は **真**。Collection preflight の `ConvertiblePasswordRequired` だけが `PreparedCollectionPhysicalNavigation` への転送から漏れ、`MainGridArchive` の従来の fullscreen index 条件で native 表示終了後に失効した。既存の転送条件と `PhysicalHistoryPreflightPayload` への対応付けへ追加した (製品コード 4 行、新しい owner／状態は追加しない)。Collection の全9結果を監査し、typed 転送は `PdfOpenFailure`・`ConvertibleArchive`・`ConvertiblePasswordRequired`・`RarOpen`、専用 password 待機は `PdfPasswordRequired`、通常採用は `Media`・`Folder`・`Zip`・`PdfPages` と確認した。同型の転送漏れは他にない。
- r2 の追加テスト (`src/app/collection_archive_dialog_1046_tests.rs`): `section1046_native_collection_password_survives_next_frame_and_lands`、`section1046_native_collection_password_cancel_retires_transferred_request`。既存のヘッダー暗号化・分割 RAR fixture を実 worker で検査し、実 `ConvertiblePasswordRequired` 結果を変更せず再投入して typed physical owner への移管を検証する。native 表示終了後3フレームも同一要求・cancel token が生存し、ROOT の password widget/Enter による実再走査・変換後に目的の本の先頭 `page.png` へ全画面着地すること、または待機中の Esc で要求が失効することを検査する。修正後のテスト実行・実機確認は未実施。
- Smart native テストのタイムアウト原因は **製品コード**。`begin_smart_folder_dfs_navigation` が `ChildPreflight::ArchiveConvert` を作った後、grid open／reload／offscreen root の経路と違って `start_smart_archive_conversion_current` を呼ばなかった。`ArchiveConvert::poll` は外部の書庫 owner を待つだけなので、実 worker が一度も始まらず確認にも届かない。DFS の `FolderNav` continuation と fullscreen sequence を結び付けた直後に既存開始処理へ渡す。新しい pending・再試行・repaint は追加しない。失敗した `section1046_native_smart_request_survives_next_frame_and_lands` は確認・3フレーム保持・全画面先頭着地の期待を維持し、実 DFS 受理と書庫 owner の同一 request ID への接続を早期に検査するよう強化した。同じ開始漏れを踏む通常一覧の DFS も `section1046_smart_grid_dfs_starts_archive_confirmation_and_lands` で検査する。修正後のテストは未実行。
- `612a5e288` の通常一覧テストの失敗原因は **テストの前提・期待値**。一覧を `viewer_presentation = MainWindow` で表現していたが、この値は viewer の表示先であり、一覧／閲覧中の区別ではない。共通 installer → `close_fullscreen_now_for_destination` → `prepare_viewer_presentation_close` は `non_detached_viewer_presentation` から `video_in_window_mode = false` なら `Fullscreen`、true なら `MainWindow` へ戻す。一覧では `fullscreen_idx = None` のため viewer/main-blocking/native backdrop は非アクティブのままで、全画面へ入る製品不具合ではない。0.375秒の失敗も `Confirm` 到達・確定・目的の本への着地の全検査を通過した後である。テストの初期表示先を設定と一致させ、通常一覧は両設定で検査する。各フレームの viewer 非アクティブ・自動全画面予約なし・ROOT 配送に加え、確定前3フレームは `Confirm` と元の本を保持し、確定直後に `Converting` となることを明示検査する。製品コードは変更しない。修正後のテストは未実行。
- agy 2回目 P1 は **真**。Collection の `OuterFullscreen`／外側へ進む `Slideshow` はロックを取得するが、typed physical owner への転送後は `dfs_continuation = None` のため、確認・パスワード取消／失敗／失効の終端がロックと holdover を残した。`StagedHistory` ダイアログの取消も deferred fullscreen を持たず解放しなかった。履歴上、`ConvertibleArchive`／`PdfOpenFailure` は typed 転送を導入した `56c11e621` (2026-10-08)、`RarOpen` は `8b327fa02` (2026-10-09) から同じ構造で、`v5.17.0` タグでも確認した。`ConvertiblePasswordRequired` は以前の deferred fullscreen 経路なら取消時に解放され、`15c69d17d` の typed 転送追加でこの残留へ入った。
- ロック終端の修正: `CollectionNavigationAction::owns_fs_navigation_lock` を pending／転送済み owner で共用し、`PhysicalHistoryTransition::fs_navigation_lock_owner` が DFS と Collection の所有を一か所で判定する。失敗・失効・ダイアログ取消・明示取消・置換・採用前の拒否は共通の `release_failed_physical_navigation_lock` を通し、保持した source context／items generation のロックだけを解放する。明示取消は Collection pending がなくても転送済み physical owner を終了する。新規受付では古い owner の退役後に新しいロックを取得し、同じ items generation の新要求を古い終端が解放する組み合わせを除いた。遅い完了／取消は従来の request ID 照合で新要求へ作用しない。確定・採用後の解放経路は変更せず、新しい pending／状態フィールドは追加しない。
- 今回の追加テスト (`src/app/collection_archive_dialog_1046_tests.rs`): `section1046_native_collection_confirm_cancel_unlocks_and_accepts_next_book`、`section1046_still_collection_dialog_cancel_unlocks_and_accepts_next_book` (確認／実暗号化パスワード)、`section1046_collection_slideshow_dialog_cancel_unlocks_and_accepts_next_book`、`section1046_collection_failure_and_stale_release_owned_lock`、`section1046_collection_replacement_keeps_new_lock_and_ignores_old_completion`。既存の `section1046_native_collection_explicit_cancel_retires_transferred_request`／`section1046_native_collection_password_cancel_retires_transferred_request` も、ロック・holdover の消滅と実 Ctrl ナビ handler による別の本への先頭着地まで強化した。native は ROOT で取消後に元の表示を metadata-only で再設定し、静止画は表示中 viewport のダイアログ owner に Esc を送る。置換では同一 generation の新しい確認待ち要求を保持したまま古い完了／取消を拒否する。旧コードで失敗する理由を各テストの近くへ記載した。修正後のテストは未実行。
- 報告者 (5ch >>94/>>101) の症状を説明しうるのは (1) だけで、報告者の RAR が変換を要する作りの場合に限る。

### 1.1045 スタック表示の全画面送りが、一覧に見えているスタックの順と大きく違う (サブ展開で目立つ) — 利用者報告 (2026-12-11)

- 状態: **原因を調査済み・未着手 (2026-12-11)。v6.1 で直す (利用者決定 2026-12-11)**。利用者の報告: サブ展開で複数フォルダを展開してからスタック表示にし、画像を全画面で前後に送ると、送られる順が一覧に見えているスタックの順と大きく違う。スタック表示にする前の順に近い。
- 原因 (コードを読んだ結果、実画面では未確認):
  - 全画面用の一覧 (`src/filename_stack.rs` の `materialize_flat`) は、スタックごとにメンバーを並べた後、`arrange_grid_items_with_sort_metadata` に並び順 (`Some(sort)`) を渡しているため、行の中で全メンバーを並べ直す。スタックの区切りもフォルダの区切りも消え、全部の画像をファイル名 (や日時) で並べた順になる。b9ef1bcbc (2026-07-12、一覧の種類別の並び) から。
  - 一覧 (`materialize_aggregated`) も同じ関数で並べ直す。スタックのセルは並べ替えの名前に内部キーを使う (`GridItem::name` が `Stack { key }` を返す)。サブ展開では内部キーが「親フォルダのパス + 区切り + 接頭辞」なので、スタックはフォルダごとにまとまって並ぶ。一方、1 枚だけのセルはファイル名で並ぶ。このため一覧の順と全画面の順が大きくずれ、一覧の中でも 1 枚のセルとスタックが別の基準で並ぶ。
  - 通常のフォルダ (サブ展開でない) で名前順なら、ずれはほぼ見えない (接頭辞でまとめた順と、ファイル名の順がほぼ同じ)。日時順では通常のフォルダでもずれうる。
- 方針の案: 全画面の順は、一覧に見えているスタックの順でメンバーを続けた順にする (設計書 `docs/filename-stack-plan.md` の「全グループのメンバーを順に展開」どおり)。その前に、サブ展開でのスタックの並べ方 (フォルダごとにまとめるか、代表のファイル名で全体を並べるか) と、1 枚のセルの並べ方を 1 つの基準に揃える設計を決める。Shift+↓↑、全画面を閉じて一覧に戻ったときの選択、ページ編集の投影、★順 (すでに並べ直さない) との整合をテストで固定する。

### 1.1044 最大化で起動するとフォルダツリーの幅が狭く戻る (保存した比率を最大化前の幅に掛けている) — 5ch 新スレ >>102 (2026-12-11)

- 状態: **master 取り込み・実機確認済み (2026-12-11、v6.0.0)**。サブ PC2 が master 020e18a17 の確認用ビルドで、最大化のまま幅 40% に広げて再起動 2 回・50px 調整して再起動のどちらも幅が保たれ、最大化の解除で同じ割合 (37.3%) に縮み、最大化で戻ることを確認 (写真の画素で計測)。最大化していない起動は未確認。報告 (>>102): 再起動後にツリー幅が狭くなり、触らなければそのまま、少しでも調整すると次回起動で狭くなる。
- 原因 (コードを読んだ結果、実画面では未確認): 最大化で起動する設定のとき、ウィンドウは通常サイズで作って最初の描画のあとに最大化する (§1.327、v4.4.0)。ツリーの初期幅は「保存比率 × 最初に描いたときの画面幅」(§1.472、v4.10.1) なので、最大化前の狭い幅から計算され、egui の Panel がその幅を保持したまま最大化される。ドラッグで保存される比率は最大化後の幅に対する値なので、次の起動でまた狭くなる。最近の退行ではなく、§1.472 の修正から残っている。
- 実装担当のコード確認: `app.rs::maximize_startup_window_after_visible_commit` の visible commit 後の `Maximized(true)`、起動時の `InnerSize` 補正、`Panel::outer_size` の PanelState 優先、`show_folder_pane_panel` の操作時だけの比率更新を照合し、上記の原因と一致した。§1.472 は現行の本台帳には節が残っていないため、元コミット `b153c4b32` の記録と現行 section1472 テストを確認した。製品画面での再現確認は未実施。
- 修正: 保存比率を表示幅の唯一の所有者とし、ハンドルのドラッグ中・終了フレーム以外は毎フレーム「保存比率 × 現在の content_width」を既存の幅制約に収め、PanelState の幅キャッシュへ同期してから描く。`PanelState::load` / 公開 `outer_rect` / `Context::data_mut` の `insert_persisted` で実装できるため、vendor の変更・公開 API の追加は不要。ドラッグ中と離したフレームは既存 Panel のポインター処理を保ち、その次のフレームから更新後の比率で幅を求める。AccessKit の操作による比率更新も維持する。設定の保存形式、幅180〜900pt・右側240pt確保、§1.327 の起動順序は変更しない。保存比率は操作で確定した実幅 / その時の content_width とし、有限・正の値だけを採用する。比率の上下限0.12〜0.45による保存時のクランプは r1 対応で撤去した。旧設定もそのまま読めるため移行は不要。追加の状態・時間条件・再試行はない。
- 変更した回帰テスト（`src/ui_folder_pane.rs::tests`、未実行）: `section1044_section1472_startup_growth_restores_proportional_width_across_restarts`（1280幅で3フレーム→1920幅で3フレーム、Contextを作り直して5起動、比率0.35・最大化後672pt）、`section1044_section1472_same_size_startup_preserves_ratio_and_width`（1920→1920）、`section1044_section1472_window_and_initial_width_limits_do_not_change_ratio`（1920→1280・下限180・上限900・右側240確保・元の幅へ復帰）、`section1044_section1472_handle_drag_preserves_full_width_range_after_release_and_restart`（1280幅で800pt、640幅で400pt、1920幅で180pt/900pt、幅制約への到達と超過について、保持中・release・終了後3フレーム・新Contextの3フレームで幅を保持）、`section1044_section1472_handle_release_then_window_growth_uses_new_ratio`（release最終座標・終了後の拡大追従）。旧テストの「同一起動中は初回の実幅を保持する」という期待を今回の比例追従へ変更した。
- 追加した回帰テスト（未実行）: `section1044_window_resize_during_handle_drag_keeps_pointer_geometry`（ドラッグ中の拡大・縮小・幅制約、保持・release・その後の追従）、`section1044_blocked_handle_drag_preserves_ratio_while_window_resizes`（モーダル等でリサイズを無効にした間の操作抑止と比例追従）。既存 section1472 の境界以外のドラッグ・AccessKit の適用対象と抑止を維持し、AccessKit の3操作には操作後の拡大時の表示幅assertも追加した。
- 独立レビュー r1: **REVISE（P2 × 1）**。実装担当がコードで指摘を確認した。Panelの調整可能幅と保存比率0.12〜0.45の範囲が一致せず、1280幅で800→576pt、640幅で400→288pt、1920幅で180→230.4ptとrelease後に跳ね戻る。AccessKit Incrementも比率0.45を越えた幅を維持できず、追加テストが跳ね戻りを期待値にしていた。
- r1 対応（統括の設計判断）: 既存の調整可能幅を維持するため、保存比率の上下限と定数 `FOLDER_PANE_MIN_RATIO` / `FOLDER_PANE_MAX_RATIO` を削除し、操作後の実幅から比率を保存する。微小な調整も次フレームで戻らないよう、比率更新の差分しきい値0.0005も撤去した。`section1044_small_handle_adjustment_preserves_exact_ratio_after_release` はドラッグ認識後に2560幅で1ptだけ調整して離し、確定幅からの比率と終了後・新Contextでの幅保持を検査する。上記ドラッグテストとドラッグ中の画面幅変更テストを、操作した幅をrelease後・再起動後にも保持する期待へ修正した。`section1044_accesskit_repeated_increment_reaches_width_limit_without_snapback` は1280/640/1920幅で比率0.45からIncrementを繰り返し、各操作後3フレームの幅保持、幅上限への到達・超過操作・新Contextでの復元を検査する。`section1044_accesskit_set_value_and_decrement_preserve_full_width_range` は指定4ケースのSetValueとDecrement後の幅保持・再起動を検査する。この対応のcargo検証と再レビューは未実施。
- 検証引き継ぎ: 利用者の指示で実装担当は cargo（build / test / check / fmt）を実行せず、検証用バイナリも未作成。統括の共有 runner では `cargo nextest run -p mimageviewer --lib -E 'test(section1044) | test(section1472) | test(main_chrome_folder_tree_clicks_follow_common_modal_ownership)'` を先に流し、整形・必要な自動 gate・検証用ビルドを実施する。幅の状態遷移は同一 Context の headless geometry / 実ハンドルへの合成入力で検査し、PNG の追加・更新はない。仕様§2.4・設定表・マニュアル・製品ページも比例追従の説明へ更新した。
- 統括の検証 (2026-12-11): r1 対応後の関連テスト 60 件成功 (`section1044` / `section1472` / `ui_folder_pane` / モーダル中のクリック)。独立レビュー r2 (Sol xhigh): **ACCEPT** (r1 の P2 解消、新しい指摘なし)。
- 第 3 の意見 (agy / Gemini 4 Neon、読み取り専用): **ACCEPT**、P3 × 2。統括の判断で今回は直さず記録だけ。(1) ドラッグ中にモーダルが開閉して `resizable` が切り替わる 1 フレームで、`Panel::show` 前の `handle_drag` と後の再読み取りが食い違い、クランプ中の幅の比率を保存しうる。直すなら後段もポインタ側は `handle_drag` を再利用する。(2) §1.472 からの既存: `egui::Modal` を閉じた直後の 1 フレームに届いた AccessKit のリサイズ要求は Panel が破棄するのに、比率の判定だけ受理とみなす。直すなら `allows_interaction` を判定に加える。どちらも操作が重なる狭い条件で、幅が少し変わる以上の害はない。

### 1.1043 手動で並べた表示順を使う連番・正規表現による一括リネームを検討する — 5ch 新スレ >>98 (2026-12-11)

- 状態: **検討候補・未着手、収録版・時期未定**。利用者が、名前の重複対策とタグ・評価・編集情報の引き継ぎが必要なため、操作カスタマイズの整理 (§1.1042) とは分けて実装方法を検討する旨を返信済みと報告 (2026-12-11)。実装範囲・方式は未確定。
- 要望: [新スレ >>98](https://egg.5ch.io/test/read.cgi/software/1796204217/98)。サムネイルを手動で並べ替えた後、選択したファイルをその順番で連番にしたり、正規表現で名前を置き換えたりして、手動順をファイル名にも反映したい。
- 現状 (5ch 担当のコード確認のみ、実アプリの操作は未実施): 通常の実ファイル/実フォルダの改名は `src/ui_dialogs/rename_item.rs::request_grid_rename_dialog` が複数チェックを拒否し、1 項目ずつ `IFileOperation::RenameItem` で処理する。一括の連番・正規表現リネームは無い。手動順はファイル名とは別に保存し、mIV 内での改名は `poll_rename_pending` から `adopt_folder_order_rename` と既存のパスキー移行へつないでいる。
- 検討する仕様: 対象はまず通常フォルダの実ファイルを想定し、選択した順ではなく採用済みの表示順で対象と番号を決める。連番の開始値・桁数・接頭辞/接尾辞、拡張子を維持する範囲、正規表現の置換規則、適用前の旧名→新名のプレビューを整理する。連番を先に出し正規表現を後段に分ける案も比較するが、段階分けもまだ決定していない。ZIP/PDF 内のページや本棚の管理本の番号付けを、そのまま通常ファイルの改名と同一視しない。
- 安全性と既存データ: 同じ新名になる項目・既存ファイルとの衝突・大文字小文字だけの変更・名前の入れ替えを事前に扱い、意図せず上書きしない。複数の改名で古いパスと新しいパスが重なる場合も、タグ・評価・編集情報・読書位置・手動順などが別の項目へ移らないよう、既存のパスキー移行との整合を設計する。単一改名を無条件にループするだけの実装にはしない。長い処理は UI を止めず、処理中の別のファイル変更を抑止し、取消や一部失敗のときは完了済み/未処理を区別して知らせる。
- 関連と検証: [folder-manual-order-plan.md](folder-manual-order-plan.md)、[shell-file-operations-context-menu-plan.md](shell-file-operations-context-menu-plan.md)、`src/rename_key_migration.rs` を参照。表示順と採番順、選択外のファイルの保護、日本語名・拡張子・衝突・入れ替え、改名後のメタ情報と手動順を確認する。対象範囲と移行方法を決めてから規模を見積もる。

### 1.1042 操作カスタマイズのコマンド一覧を、割り当ての有無・連番項目のまとめ・適用範囲の表示で探しやすくする — 5ch 新スレ >>98 (2026-12-11)

- 状態: **検討候補・未着手、収録版・時期未定**。利用者が、割り当て済みだけの表示、番号/ドライブ違いの項目のまとめ、分類名や表示方法の見直しを検討する旨を返信済みと報告 (2026-12-11)。具体的な UI は未確定で、既存の操作・割り当ては維持する。
- 要望: [新スレ >>98](https://egg.5ch.io/test/read.cgi/software/1796204217/98)。今キー等が設定されている項目だけに絞りたい。お気に入り番号やドライブ別の操作をサブ設定にまとめたい。「場所」の「すべて」と「全体共通」、分類名や操作対象の画面が分かりにくいという指摘。リネームの提案は §1.1043 で別に検討する。
- 現状 (5ch 担当のコード確認のみ、実アプリの操作は未実施): `src/ui_dialogs/preferences/pages.rs::command_filter_controls` は操作とキーの文字列検索だけ。`command_overview_rows_with_overrides` はキー・リング・マウス・パッドの割り当てを行ごとに集めており、割り当てのない操作も一覧に出す。`src/ui_dialogs/preferences.rs::operation_keyboard_context_filter_label` の `None` (「すべて」) は表示フィルターを外す指定で、`KeyContext::Global` (「全体共通」) は操作の適用範囲。複数画面で効く共通操作もあるため、画面ごとに完全に独立しているわけではない。
- 方針 1 — 割り当ての有無: キーだけでなくリング・マウス・パッドも含めて、実効割り当てがある項目だけを表示できるようにする。既定の割り当ても含む「割り当てあり」と、利用者が既定から変更した項目とは別の条件として扱う。表示行のキャッシュ (`CommandRowsInput`) も新しいフィルターの変更で更新されるようにする。
- 方針 2 — 連番項目: お気に入り 1〜20、ドライブ別などをグループ表示し、展開または番号/ドライブ選択から個々の割り当てを編集する案。既存の `KeyAction`・操作名・設定の保存形式・スクリプトとの互換を変えず、表示側で整理する。まとめた中の割り当て済み項目・競合や検索一致を見落とさず、対象を選ばず別番号の設定を書き換えることがない形にする。具体的なまとめ方は設計時に決める。
- 方針 3 — 分類と名称: 「すべて」の削除を決定したものではなく、絞り込み解除と共通操作の適用範囲を区別して分かる表示にする。「場所」などの見出し、画像/動画の画面名、編集モードやレーティングの分類も、実際の適用先・操作分類と照合して見直す。分類の変更を入力の受付範囲や既存キーの挙動変更へ直結させない。
- 関連と検証: [key-command-catalog-plan.md](key-command-catalog-plan.md)、[keymap-spec.md](keymap-spec.md)、[key-customization-impl-plan.md](key-customization-impl-plan.md) を参照。未割り当て/既定/変更済み、各入力手段、操作名/キー検索との併用、共通操作の表示、グループ内の番号別編集・競合表示、編集後の表示更新とスクロール/フォーカスを確認する。

### 1.1041 全画面の Ctrl+↓・末尾からの送りで、次の本の中が巻フォルダだけだと全画面が閉じる / 次の RAR の種類判定の完了で画面が起きない — 5ch 新スレ >>94 (2026-12-11)

- 状態: **master に取り込み済み (2026-12-11、v6.0.0、ブランチ claude/rar-boundary-1041 28ca5d03a)**。利用者決定 2026-12-11。独立レビュー (Sol xhigh、統括が実行): 1 回目 REVISE (P2 2 件: 一覧の Enter・直接開く ON にも降下が掛かる、全ページ非表示の巻で書庫内 DFS の継続を失う)、2 回目 ACCEPT、3 回目 (§1.678 の調査テストの契約変更) ACCEPT。detached への影響は構造修正と判断。ブランチの lib 全件 25,395 件中 2 件 (§1.678 の旧挙動を固定した調査テスト) が失敗 → 新しい契約へ書き換え、関連 139 件成功。実機確認は未実施 (サブ PC で確認予定)。詳細と worker の監査は [境界送りの計画 §1.1041](boundary-advance-1023-plan.md#11041-rar-調査で確認した-2-件の修正2026-12-11)。
- 経緯: >>94「RAR の本 A → 次の本 B」「RAR 内の 01巻 → 02巻」で末尾から送っても進まない、という報告。agy の読み取り調査の手がかりを開発側のテストで確認: (1) 次の本の根が巻フォルダだけ (RAR 直接・変換済み・ZIP) だと find_fullscreen_nav_target_filtered が ZipDir を拾わず全画面が閉じる、(2) DFS→RAR の種類判定 worker が完了時に UI を起こさず入力まで止まる。
- あわせて、連結読みではスクロールで末尾に着いても進まない仕様を設定画面とマニュアルに明記した (ee7b01b50)。
- 追補 (§1.1041b): 直下フォルダ 1 つの書庫のテストを追加。直接 RAR・変換キャッシュ RAR・ZIP の連続送り、巻の分岐、戻り、非同期完了の起床、準備中の入力と完了後の操作を対象とする。**統括の実行待ち**。

### 1.1040 操作スクリプトに一覧順の本移動と「前の本の末尾を開く」操作を追加する — 5ch 新スレ >>91 (2026-12-10)

- 状態: **未着手、v6.1 予定** (2026-12-10 夜に利用者決定。v6.0.0 には入れない: 末尾指定は本の非同期の開き直しをまたぐため、一覧順の移動と合わせて v6.1 で出す)。利用者が追加を検討する旨を返信済み (2026-12-10)。操作名や具体的な構文は未確定で、実装・時期は約束していない。
- 要望: [新スレ >>91](https://egg.5ch.io/test/read.cgi/software/1796204217/91)。操作カスタマイズにある「一覧の表示順で次の本を開く」と同じ移動をスクリプトでも使いたい。また、サンプル「最後のページなら次の本へ」で進んだ後、前の本の末尾ページへ戻る操作を組みたい。`["FsSiblingPrev", "FsJumpLast"]` は組み合わせ制約で使えないため、`"FsSiblingPrev.Last"` のような単一操作への拡張が提案された。
- 現状 (5ch 担当のコード確認のみ、実アプリの操作は未実施): `FsListOrderPrev/Next` は既存のキー操作だが、`src/operation_script/contract.rs::ALLOWED_OPERATIONS` には無い。`FsSiblingPrev` は種別 C、`FsJumpLast` は種別 B で、`validate_output` が B/C 合計 1 回・並びの最後だけに制限するため、報告の組み合わせは拒否される。画像のスクリプト実行側 (`src/ui_fullscreen.rs::apply_fullscreen_shared_key_action`) にも一覧順移動の分岐はまだ無い。
- 方針: (1) 一覧順で前後の本を開く操作を、既存の `handle_fullscreen_list_order_nav_context_with_operation` と受付条件・結果処理を共用して公開する。(2) 「前の本の末尾を開く」を 1 回の移動として扱えるようにする。移動後に別の `FsJumpLast` を予約する方式や、任意の複数移動を許す制約緩和にはしない。兄弟移動と一覧順移動の末尾指定をどこまで共通化するか、公開する操作名・構文は設計時に整理する。
- 末尾指定の注意: ZIP/PDF では列挙完了後にページを選ぶため、`FolderNavMode` から `DeferredFsReopen` と読み込み後の再表示まで、1 つの移動要求として着地位置を引き継ぐ。既存の `resume_to_last_page` は保存済み読書位置への復帰を表し、最終ページの指定ではない。通常フォルダの即時表示も含め、移動先の読み込み・本の構成が確定してから、非表示ページや見開き・分割を考慮した末尾の表示単位を選ぶ。
- 検証: 一覧の並べ替え・絞り込み・検索結果の対象範囲を維持すること、前後移動と移動先なし、フォルダ/ZIP/PDF、未列挙/列挙済み、保存済み読書位置との優先関係、見開き・非表示ページを確認する。移動中の拒否・取消・失敗や別の本を開いた後に末尾指定が漏れず、スクリプトの移動回数・イベントからの移動禁止を保つ。規模は一覧順操作の公開が小規模寄り、末尾指定は非同期の開き直しも含むため、それより広い変更と見込む (未実装・未計測)。設計は [operation-script-plan.md](operation-script-plan.md) と [list-order-book-navigation-plan.md](list-order-book-navigation-plan.md) を参照する。

### 1.1039 通常の画像・動画の閲覧画面で左右反転表示できるようにする — 5ch 新スレ >>86 (2026-12-10)

- 状態: **master に取り込み済み (2026-12-10、v6.0.0、ブランチ claude/flip-1039 93e177fd4 を v6-trial 経由で 7b7eed6e6、独立レビュー r3 ACCEPT)**。利用者が試用版で左右反転と動画の回転を確認 (2026-12-10)。利用者決定 (2026-12-10): 動画の回転も v6.0.0 に入れ、一覧で回した動画は再生でも回す (更新履歴に書く)、R = 右・Shift+R = 左、F12 の窓では一時表示だけでタイトルは変えない、編集ツール・360°・比較・魚眼・3D 写真では反転しない、シークのプレビューと動画のタイルは v6 では回さない、反転中は紙めくりを使わない、動画の静止画キャプチャ (Ctrl+S・本への追加) に保存済みの回転を入れる (反転は入れない)、「重要な変更点」に載せる。以前の状態: 未着手・追加を検討。利用者が「現在は未対応で、追加を検討する」と返信済み (2026-12-10)。
- 要望: [新スレ >>86](https://egg.5ch.io/test/read.cgi/software/1796204217/86) の、画像や動画を左右反転して表示できるかという質問。操作カスタマイズの質問とは別の要望として記録する。
- 対象: 通常の画像表示と動画再生で、元ファイルを書き換えずに表示だけを左右反転する。参照ボードの付箋にある反転操作とは別に、通常の閲覧画面でも使えるようにする。
- 着手時に決めること: 切り替え操作の置き場所、キー等への割り当て、反転状態の保持・解除の範囲。既定キーや永続保存の仕様は、この時点では決めていない。
- 確認範囲: 画像・動画それぞれの描画経路、回転・ズーム・見開きとの組み合わせ、全画面・F12 の別ウィンドウ・複数ウィンドウ。画像や映像だけを反転し、文字・HUD やページの読む方向まで反転させない。ドラッグ等の座標変換も含めて設計し、既存の閲覧操作を維持する。

### 1.1038 タグ付けの実行中は、大きな一覧 (サブ展開など) で「内容の区分」の件数が全部 0 になり絞り込みも効かない (2026-12-10)

- 状態: **master に取り込み済み (2026-12-10、v6.0.0、ブランチ claude/listing-1038 9a42d4c6f、独立レビュー ACCEPT)**。以前の状態: **着手**。リリース済みの不具合 (v5.11.0 の AI タグ付けから)。v6.0.0 に間に合えば入れる (利用者 2026-12-10「v6 に間に合えば」)。土曜 (12-12) の昼までに独立レビュー ACCEPT が見えなければ v6.1 (公開を日曜 12-13 夜へ延ばしたので締め切りも延長、利用者 2026-12-10「土曜の昼まで」)。
- 報告 (利用者、v5.17.0 の配布版): `G:\home\imagedl\images\pixiv` をサブ展開 (201,137 件) し、そのフォルダでタグ付けを進めている間、「内容の区分」のメニューが未判定も含めて全部 (0)。
- 原因 (統括、コードと利用者の perf ログから): 区分の件数と絞り込みは、一覧の AI タグの表 (`src/app/auto_tag_listing.rs`) を読み終えて採用した後にだけ数える (`content_category_bucket` は未採用の行を数えない)。表の読み直しは、タグの書き込みが 32 件たまるか 200 ms たつたびに要求され (`poll_main_auto_tag_listing`、`AUTO_TAG_WRITES`)、`AutoTagListing::request` は「新しい要求が前の要求を必ず置き換える」(`src/auto_tag_listing.rs:73`)。結果を採用するのは最後の要求だけ (`poll` の `identity.number != next_request` で破棄)。利用者の perf ログでは、20 万件の `read_items_bulk` が 1 回 9〜12 秒かかり、t=10942〜11160 秒の間に途切れずに続いている。読み終わる前に次の要求が出るので、サブ展開の後 (新しい items_generation) の表が一度も採用されず、件数が 0 のままになる。読み直しが CPU を使い続ける点も同じ原因。
- 方針の案 (統括): 同じ stamp の読み直しは、実行中の読み込みを置き換えず、終わってから 1 回にまとめる (読んでいる間に来た書き込みは次の 1 回に入れる)。実行中の結果は stamp が同じなら採用する。書き込まれた項目だけを読み直す差分更新は、必要なら別に検討する。

### 1.1037 「お気に入りに追加」「フォルダを開く」を開いたとき、文字欄のカーソルが前回の位置 (文字列の途中) に出る (2026-12-10)

- 状態: **master に取り込み済み (2026-12-10、v6.0.0、ブランチ claude/dialog-select-1037 39514fa5b、独立レビュー ACCEPT)**。以前の状態: **着手**。v6.0.0 に間に合えば入れる。開いたときは全選択にする (利用者 2026-12-10、全選択が書き換えやすいとの判断)。
- 報告 (利用者、試用版のスクリーンショット): フォルダのツールバーの ♡ でお気に入りに追加するとき、表示名の欄のカーソルが `dlsitenest` の途中 (3 文字目の後ろ) に出る。
- コードの事実 (統括): `src/ui_dialogs/fav_add.rs:146-158` は初回に `request_focus` するだけでカーソル位置を決めていない。egui は TextEdit の状態 (カーソル) を Id ごとに覚えており、同じ Id で開き直すと前回の文字位置が残る、という見立て (前回の位置はログに無く未確認)。`src/ui_dialogs/open_folder.rs:60` も同じ形。既に範囲を指定している例は `src/ui_dialogs/name_part.rs:151` (`set_char_range`)。
- 方針: 開いた最初のフレームで、欄の全文字を選択した状態にする (Windows の「ファイル名を指定して実行」・エクスプローラーのアドレス欄・ブラウザのブックマーク名と同じ)。2 つのダイアログで同じ helper を使う。

### 1.1036 ファセットバーに「ページ数」の絞り込みを足す (本・ZIP/PDF/EPUB・画像フォルダ) (2026-12-10)

- 状態: **master に取り込み済み (2026-12-10、v6.0.0、ブランチ claude/page-facet-1036 a6fc3668b、独立レビュー ACCEPT)**。区分は 〜10・11〜20・21〜50・51〜100・101〜200・201〜、既定のボタンに足す、画像フォルダは P 表示・ページ数順と同じ数え方 (利用者 2026-12-10)。以前の状態: **着手**。v6.0.0 に間に合えば入れる (利用者 2026-12-10「v6 に間に合えば」)。土曜 (12-12) の昼までに独立レビュー ACCEPT が見えなければ v6.1 (公開を日曜 12-13 夜へ延ばしたので締め切りも延長、利用者 2026-12-10「土曜の昼まで」)。
- 要望 (利用者、試用版のスクリーンショット): 絞り込みのボタンに動画の「長さ」はあるが「ページ数」が無い。「ページ数の絞り込みも追加できるでしょうか」。
- コードの事実 (統括が読んだもの): ページ数は詳細表示の列・並べ替え・ツールチップ用に、項目ごとに遅延で取得する仕組みがある (`src/app.rs` の `DetailsPageCountConfig`・`PageCountValue`・`details_page_count_value`)。PDF は親フォルダの catalog DB にページ数を保存している。「長さ」の絞り込みは、使われたときだけ一覧の全項目の長さを取得する形 (`src/app/duration_metadata.rs` の `duration_facet_requested`・`request_duration_facet_load`)。
- 方針の案 (統括): 「長さ」と同じ形で、絞り込みが使われたときだけページ数を取得する。区分の既定値 (例: 〜20・21〜50・51〜200・201〜) とページ数の無い項目 (画像・動画) の扱いは設計で決める。大きな PDF のフォルダでの取得の重さを計測する。

### 1.1035 場所欄の階層表示で、ドライブ名の左にドライブの一覧を出す ▶ を足す (2026-12-10)

- 状態: **実装済み・独立レビュー ACCEPT (2026-12-10、Sol xhigh r2)、master に取り込み済み** (ブランチ `claude/drive-menu-1035`、関連 lib 611 件・snapshot 7 件成功 (共有 runner)、実機は未確認。設計は [breadcrumb-999-plan.md §12](breadcrumb-999-plan.md#12-11035-ドライブの--2026-12-10設計-r10))。v6.0.0 に間に合えば入れる (利用者 2026-12-10「足して (v6 に間に合えば)」)。v6.0.0 に入れる (master へ取り込み、2026-12-10)。
- 報告 (利用者、試用版のスクリーンショット): 場所欄の階層表示 (§1.999、v5.15.0 で出荷) で、各階層の ▶ からはその下のフォルダを選べるが、最初のドライブ (`E:`) の左には何も無く、ドライブを替えるには左の「場所」ボタンを使うしかない。「そこだけ別操作なのも不便そう」。
- 方針 (統括): エクスプローラーのアドレスバーと同じく、ドライブ名の左に ▶ を置き、ドライブの一覧を出す。ほかの階層の ▶ と同じ見た目・動き・所有 (§1.999 の候補メニュー)。ドライブの一覧は「場所」ボタンと同じ取得経路を使い、UI スレッドで遅いドライブを待たない。

### 1.1034 タグビューの最初の検索の待ち (AI タグの索引の組み立て) を、起動後に裏で組み立てておくことで減らす — 利用者 (2026-12-09)

- 状態: **段 A (組み立ての高速化) を master に取り込み済み (2026-12-10、v6.0.0、ブランチ claude/tag-index-1034 9b0dc97c9、独立レビュー ACCEPT)**。利用者の規模で組み立て 8.4〜11.5 秒 → 0.8〜1.4 秒、索引の推定 144 → 73 MB。段 B (起動後に裏で組み立てる) は入れない (利用者 2026-12-10「段 A だけ」、最初の検索の待ちは 1 秒前後で足りるため。使わない人にメモリと CPU を使わせない)。以前の状態: **未着手、v6.0.0 以降の検討項目** (利用者「初回のまちについて、起票をお願いします」2026-12-09)。
- 出どころ: v5.17.0 のインストーラ版の確認で、利用者が「検索速くなったきはしますが、それでも初回の検索はすこし待たされます」と報告 (観測者: 利用者)。§1.1028 で読む量は減った (サブ PC2 の 1,000 万行の環境で最初の検索 12 秒→4 秒、観測者: サブ PC2) が、索引の組み立ては残っている。
- 今の仕組み (コードで確認): タグビューの検索 worker (`src/tag_view/search_service.rs`) が `AutoTagIndexCache` を持ち、最初の検索のときに `get_or_build` が `VisibleAutoTagIndex::build` で AI タグを全部読んで索引を組み立てる (`src/auto_tags.rs`)。2 回目以降は使い回すが、tags.db の `data_version` か設定の版が変わると作り直す (AI タグ付けや手動のタグ変更の後の最初の検索でも待つ)。
- 案 1 (統括の推奨): AI タグがある環境では、起動後 (一覧の最初の表示が済んだ後など、前面の作業の邪魔をしない時点) に検索 worker を起こして索引を組み立てておく。tags.db が変わった後も、次の検索を待たずに裏で組み立て直す案を合わせて検討する。費用: タグビューを使わない日もメモリ (大きい環境で数十〜80 MB 程度、§1.1026 の見積もり) と起動後の CPU を使う。既定で有効にするか、設定にするかを決める。
- 案 2: 索引をディスクに保存して次回はそれを読む。起動時の負担は小さいが、タグを変えたときの保存し直しと整合の仕組みが要り、作りが大きい。
- 着手時: 起動直後の前面の作業 (一覧の表示・サムネイル) と資源を取り合わないか、perf ログで起動の区間を比べる ([ui-responsiveness.md](ui-responsiveness.md))。§1.1026 の 1・2 (退役 worker とインポートの待ち・自動の作り直し) と同じ検索 service の寿命に触れるので、一緒に設計する。

### 1.1033 タグビューで部分一致と入力候補を使いやすくする — 5ch 新スレ >>72 (2026-12-09)

- 状態: **未着手・検討項目、方式と収録版は未定**。利用者が検討する方針での返信案作成と起票を指示 (2026-12-09)。機能の実装・時期を確約した扱いにはしない。
- 要望: [新スレ >>72](https://egg.5ch.io/test/read.cgi/software/1796204217/72)。現在の完全一致・前方一致に加え、タグ名の部分一致、入力中のオートコンプリート、画像情報パネルのタグから検索する操作が欲しい。
- 現状 (コード確認、実アプリの操作は未実施): `src/tag_view.rs::select_tag_view_matches_with_automatic` は、入力全体の完全一致で手動または AI タグの結果があればそれを使い、なければ複数語を AND で扱い、各語も完全一致の結果がなければ前方一致へ進む。単一語も同じく完全一致優先・前方一致へのフォールバック。`src/auto_tags.rs::name_matches` は英語名と辞書の日本語名が対象。常に前方一致するモードを選ぶ UI はなく、部分一致は未対応。
- 入力候補の現状: `src/ui_main.rs::render_tag_view_bar` の入力欄にはオートコンプリートがない。「一覧▼」(`show_tag_view_choice_menu`) でピン留め・最近・件数の多いタグ・AI タグを選ぶ機能はあるが、入力中の文字から候補を出すものではない。タグを付ける側の既存の候補表示と混同しない。
- 検討方針: 部分一致をどう指定するか (既存の自動判定に混ぜるか、検索方法として選ぶかを含む) と、入力からタグ候補を選ぶ UI を設計する。完全一致優先・前方一致・複数タグの AND・手動/AI タグの合成・英語/日本語名・表示条件・件数上限の既存仕様を勝手に変えない。候補選択と本検索の確定を整理し、候補を出すだけで画像一覧を毎回作り直さない (§1.1032 と併せて検討)。大量のタグでも UI スレッドで全件走査・DB 読み込みを行わず、上限付きの候補や既存の検索資源の再利用を検討する。
- 既存機能で案内するもの: >>45 は「右サイドパネルの imageinfo」と明記している。画像右側の「Image Info」には、手動タグも AI タグも右クリックの「このタグで探す」が実装済み (`src/ui_metadata_panel.rs::draw_tag_panel` のタグメニュー、`src/auto_tag_panel.rs::draw_auto_tag_section` の Search → `App::open_tag_view_for_tag`)。通常クリックでの付与・解除を検索に置き換えず、この操作を案内する。新規実装の約束とは分ける。
- 方針案 (2026-12-09、§1.1032 と共通): [search-consistency-1032-1033-plan.md](search-consistency-1032-1033-plan.md) §6。候補は §1.1028 後のタグビュー検索 worker で作り、部分一致は候補にだけ使う案。利用者の判断待ち。
- 関連: 入力・開閉の改善は §1.1032、大量タグの初回検索と保存形式は §1.1028。部分一致や候補表示を足す際も、大量データでの待ち時間・キャンセル・入力途中の古い結果の採用を回帰確認する。

### 1.1032 タグビューを閉じずに入力を消し、途中の語で検索・一覧更新を繰り返さずに探し直せるようにする — 5ch 新スレ >>72 (2026-12-09)

- 状態: **残りも master に取り込み済み (2026-12-10、v6.0.0、ブランチ claude/search-unify-1032 fe37bd2c6、独立レビュー r2 ACCEPT)**。以前の状態: **残り (Ctrl+S・Ctrl+G の入力待ち、閲覧中の確定待ちの S/G への拡大、欄内の入力を消す ×、外側の「閉じる」「解除」、再押下は欄へ移る) を実装済み、関連テスト成功・独立レビュー ACCEPT、master 未取り込み・実機未確認 (2026-12-10、ブランチ `claude/search-unify-1032`、設計と記録は [設計 §12](search-consistency-1032-1033-plan.md))**。入力候補・部分一致は §1.1033。以前の状態: **タグビューの入力待ちは v5.17.0 で出荷 (公開 2026-12-09、利用者がインストーラ版で確認)**。残り (下記) は v6 以降で、判断点 1〜6 の回答は設計書 §8.1 (ブランチ `claude/search-spec-1032`、master 未取り込み)。以前の状態:入力が 300 ms 止まってから検索し、変換中は検索せず確定・取消後に待ち直す。Enter・一覧▼・種類変更は即検索。v5.17.0 はこのタグビューの入力待ちだけを出す (2026-12-09 利用者決定)。Ctrl+S・Ctrl+G を同じ規則にそろえる作業、入力だけを消すボタン、再押下の統一は v6 以降 (方針案の判断点はその時にあらためて相談)。この項目全体はまだ閉じない。利用者が改善の記録を指示 (2026-12-09)。
- 報告: [新スレ >>72](https://egg.5ch.io/test/read.cgi/software/1796204217/72)。タグビューを切り替える操作と閉じる操作が別系統で、入力クリアのボタンもないため、別のタグを探すたび検索を閉じている。Backspace などで文字を消す途中にも検索・サムネイル一覧の作り直し・先読みが走ることが気になる。
- 現状 (コード確認、実アプリの操作は未実施): `src/ui_main.rs::render_tag_view_bar` にある × は `close_tag_view` を呼ぶ終了操作で、入力だけを消すボタンではない。入力欄の Ctrl+A → Delete/Backspace なら閉じずに全文を消せる。検索結果の表示中に空欄にすると空の一覧になり、元の場所へ戻るのは閉じたとき (`src/app.rs::apply_prepared_tag_view_result`)。
- 入力途中の処理: 修正前は一覧表示中の編集ごとに検索し、途中の語でも項目一覧・サムネイルを更新していた。今回のタグビュー分では編集時に旧要求を取り消し受信口を捨て、待ち予約だけを置く。表示一覧と件数は次の結果まで保持する。閲覧中は従来どおり Enter 等の明示確定を待つ。実装の置き場所・不変条件は [設計 §11](search-consistency-1032-1033-plan.md#11-タグビューの入力待ちの実装記録-2026-12-09)。
- 開閉の違い: ツールバーの「検索」は `open_tag_view` で開く/入力欄へフォーカスするだけ。Ctrl+T は `toggle_tag_view` で開閉するが、検索欄にフォーカスがあると受け付けない (`src/app/update_phases.rs`)。ピン留めタグのボタンには、同じ単一タグを再度選んだ場合だけ閉じる経路もある (`activate_toolbar_tag_view_for_tag`)。「切り替えと閉じるが別系統」はこの違いを指している可能性があるが、どの導線を指したかまでは未確認。
- 改善候補: (1) 終了用 × と区別した、入力だけを消すボタンを追加し、タグビューと元の場所への戻り先を保持する。(2) タグビューは入力が300 ms止まってから一度検索する方式を採用し、上記の範囲を実装した。(3) 検索を開く・閉じる・入力を消す操作の表示と挙動を整理する。(1)(3) と Ctrl+S・Ctrl+G は v6 以降に回す (2026-12-09 利用者決定)。自動検索の無条件な廃止や、入力中のキー受付ガードの単純削除はしない。
- 方針案 (2026-12-09): [search-consistency-1032-1033-plan.md](search-consistency-1032-1033-plan.md)。Ctrl+F/S/G/T の今の動きを比較し、一覧を入れ替える Ctrl+S・Ctrl+G・タグビューの検索開始を「入力が止まってから + Enter 等はすぐ」にそろえる案 A。タグビューの入力待ちのみ利用者が採択し v5.17.0 向けに実装、残りは v6 以降にあらためて判断 (同書 §8・§11)。
- 着手時: 日本語 IME の変換確定と検索実行を混同しないこと、貼り付け・全文選択からの置換・ボタンクリア・空欄・種類変更・一覧▼・Esc/×・閲覧中の確定を確認する。取り消した古い検索の結果を採用せず、入力候補 (§1.1033) と検索確定の扱いも揃える。既存の検索所有権・戻り先・閲覧継続の規則は [search-architecture.md](search-architecture.md) を参照する。

### 1.1031 隣の欄の値で範囲が決まる数値欄 (外側の半径など) に「0.25」と打つと、打ちかけの「0」で値が書き換わる — §1.1020 の作業中に発見 (2026-12-09)

- 状態: **v6.1 へ回す (2026-12-10)**。リリース済みの挙動。v6.0.0 に「間に合えば入れる」で着手し、対象を 14 か所に広げて「打っている間は反映せず確定時に反映」で実装した (利用者 2026-12-10「14 か所その形で」、ブランチ `fix-1031-numeric-commit` の 00f786488)。独立レビューが REVISE: Enter を押さずにタブ・入力方式を切り替えると欄が描かれなくなり、打った値が黙って失われる (今までは打鍵ごとに書いていたので退行)。また vendor の egui はフォーカスを失った通知が 2 フレーム続き、Esc の次のフレームで確定される (Esc で取り消せないのは今までも同じ)。正しく直すには vendor の egui に数値編集のセッション (編集中の文字列と元の値、確定・取消を 1 回) を足し、14 か所それぞれで欄が消える遷移の前に確定を通す必要があり、共有土台の変更で全件テストが要るため v6.0.0 からは外した (colorize-1020 では 5c7af0d13 で revert)。経緯・遷移の表は colorize の担当の共有メモ。
- 出どころ: AI 着色 §1.1020 の担当セッション (colorize-1020) が、スライダーを共通部品へ移す作業 (段 F/G) の中でコードを読んで報告 (2026-12-09)。実機での観測者はまだいない。
- 対象 (colorize-1020 の担当がコードを読んで回答、2026-12-09。実機での観測者はいない): どれも補正パネルの局所補正 (補正レイヤー) の中で、描いた直後に兄弟の値に合わせて値を直す 4 か所。
  1. マスク「円形」の「外側 横」「外側 縦」: `src/ui_adjustment_panel.rs` の `draw_local_mask_editor` (9518-9519 行付近)、`outer_radius = outer_radius.max(inner_radius + 0.001)`、範囲 0〜1.5。
  2. 効果「集中線/スピード線」の「外側範囲」: `src/local_adjust_effect_ui.rs` の `draw_effect_params` の SpeedLines (2611-2612 行付近)、「中心抜き」より小さければ `(inner_radius + 0.02).min(1.0)`、範囲 0.02〜1.0。
  3. 効果「フラッシュ」(RadialFlash) の「外側範囲」: 同ファイル 2741-2742 行付近、2 と同じ式・範囲。
  4. マスク「輝度」の「下限」「上限」: `src/ui_adjustment_panel.rs` の `draw_range_mask_sliders` (9429-9430 行付近)、上限 < 下限で 2 つを入れ替える、範囲 0〜1 (例: 下限 0.3 で上限へ「0.5」と打つと途中の「0」で入れ替わる、コードからの推測)。
  - 同じ形 (`if a < b`・`.max(兄弟 + …)`・`swap`) は局所補正・補正パネル・文字・モザイク・消しゴム・環境設定で探してほかに無し。光のにじみの内側/外側は制約が無く対象外。
- 経路: egui の Slider の数値欄 (DragValue) が 1 文字ごとに解析して書き込み、同じフレームの描画の直後に呼び出し側の式が値を直す。値が外から変わったので DragValue が編集中の文字列を新しい値で置き換え、「0.25」の途中の「0」が 0.101・0.18 などになる。master (egui::Slider を直接使う形) も、§1.1020 の段 F/G で共通部品 PanelSlider へ移した後も同じ。
- 観測の出どころ: 1 と 2 は egui_kittest で再現 (呼び出し側の式を写した最小の土台。局所補正の画面全体は通していない)。3 と 4 はコードを読んだだけ。§1.1020 の段 F のテスト `panel_slider_numeric_sample_avoids_released_cross_field_normalization` (`src/ui_helpers/panel_slider/tests.rs`) が、旧 Slider と PanelSlider の結果の一致としてこの挙動を固定している (直すときはこのテストも変える)。
- 着手時: 制約を当てる時点を「入力の確定 (Enter・フォーカスを外す・ドラッグ終了)」に移すのが候補。§1.1020 の取り込みの後の master で直すと、共通部品の 1 か所で扱える。

### 1.1027 英語版 (UI・マニュアル・製品ページ) — v7 候補、まず試作で手間を測る (2026-12-08)

- 状態: **試作に着手** (利用者決定 2026-12-08「起票して試作」)。入れる版は試作の結果を見て決める (v7 候補)。
- 利用者の目標: プロのローカライズ水準までは求めず、フリーソフトとして大きな違和感なく使える英語版。既定は日本語のままで、今の利用者の使い方は変えない。
- 利用者の判断基準: 最初の移行の手間を除き、その後の開発のペースが数割以上落ちるなら見送る。
- 統括の見積もり (2026-12-08、未計測): 本体の UI の日本語の文字列はコードにじかに約 2 万か所 (重複を除き約 1.35 万、576 ファイル)。翻訳の仕組みは無い。ほかに mIV Remote の Web 画面 (約 1,300 か所)、マニュアル 79 ページ、製品ページ・privacy、インストーラ、Store、更新履歴、起動時の「新しい機能」の案内。移行後のペースの落ち込みは、英訳の追加を実装と同じ作業に組み込み、英訳漏れを検査で止めれば 1 割前後の見込み。大半は英語の画面のはみ出しの確認とマニュアルの 2 言語更新。数割に届き得るのは、英語のマニュアルを日本語と同じ深さで揃える・英語の画面を機能ごとに実機で確かめる・英語圏からの報告が多い、の場合。
- 試作の範囲:
  1. 切り替えの仕組みの設計 (文字列の持ち方、`format!` で組み立てる文の語順と単数・複数、英訳漏れの検査、フォント、テストとスナップショットの扱い)。全体に及ぶので実装前に Sol の独立レビュー。
  2. ダイアログ 1 つと環境設定の 1 ページを仕組みに移し、疑似ローカライズ (英語の長さを模した仮の文字列) ではみ出しの出方と、幅の機械的な検査を試す。
  3. 実際の小さな機能 1〜2 件を日英両方で作り、英語を足した分の作業時間を実測する。
  4. 結果 (1 か所あたりの移行費用、移行後の上乗せの割合) を報告し、利用者が続けるか見送るかを決める。
- 試作は master に入れない (ブランチ `claude/i18n-1027` に置く)。v5.16.0 の公開作業と重いジョブの枠を優先する。

### 1.1026 §1.1022 のタグ検索 worker の後始末 3 件 (退役させた worker をインポートが待たない・設計書と自動の作り直し・使っていない語の一覧) — agy の第 3 の意見 (2026-12-08)

- 状態: **1・2 は段 C として master に取り込み済み (2026-12-10、v6.0.0、claude/tag-index-1034、独立レビュー ACCEPT)**。以前の状態: **1・2 は未着手、v6.0.0 へ延期** (利用者 2026-12-09「v6 に延期で問題ありません」。もとは 2026-12-08 に「次の版で直す」)。3 は §1.1028 の作り替えで消えた (`IndexedAutoItem` は `item_key` と `created_at` だけを持つ、v5.17.0)。
- 出どころ: agy (Gemini 4 Neon) に §1.1022 (a3233c71f) の第 3 の意見を頼んだ結果 (Sol の結果は伏せた)。5 件のうち、統括がコードで照合して事実だった 3 件。誤り 1 件 (viewer context ごとの pending の取り違え。`tag_view_pending` は App に 1 つで swap の対象外) と、設計どおり 1 件 (AI タグ付けの commit 中の連続入力で索引を 2 回組み立てる) は除いた。記録は [agy-cli-usage.md](agy-cli-usage.md) §15。
1. **退役させた worker をメタ情報インポートが待たない** (`src/app.rs` の `execute_tag_view` と `quiesce_metadata_transfer_context_writers`)。インポートの待ちを取り消した後に検索すると、終わっていない古い service を join せずに手放して新しい service を作る。その後にインポートし直すと、新しい service の終了だけを見て進むので、古い worker が `tags.db` を開いたままのことがある。索引の組み立ては終了の合図を見るので、残るのは中断点の無い区間 (オフラインの NAS の metadata 等) にいるときだけ。起きた場合はインポートの失敗になる見立て (agy、未確認)。タグは失われない。直し方の案: 手放した service を App に持ち続け、インポートの待ちはそれらの終了も見る。
2. **worker の異常終了の後、次の検索で自動で作り直す**。設計書 ([ai-tag-search-scaling-1022-plan.md](ai-tag-search-scaling-1022-plan.md) の「現役の要求の切断」と [async-architecture.md](async-architecture.md)) は「自動の再起動・再試行はしない」と書くが、`execute_tag_view` は `shutdown_requested() || is_finished()` の service を一律に作り直す。害は小さい (次の検索が動く)。設計書とコードのどちらに揃えるかを決める。
3. **`IndexedAutoItem::words` を書くだけで読まない** (`src/auto_tags.rs`)。索引の常駐メモリ (報告者規模で約 80MB) の一部の無駄。消す。

### 1.1025 「先頭 / 末尾でさらに送ったとき」が「止まる」の設定で、本の構成で末尾のページを非表示にしていると、表示中の最後のページで「次」を押すとページ一覧へ戻るか閉じる — §1.1023 の作業中に発見 (2026-12-08)

- 状態: **未着手 (見出しを先に起票)**。既存の挙動 (§1.1023 で入ったものではない)。意図した動きか不具合かは未判断。入れる版は未定。
- 出どころ: §1.1023 の担当セッション (book-advance-1023、ブランチ `claude/book-advance-1023`) が、コードを読んで見つけたと報告した。実機での観測は無い。どの経路でページ一覧へ戻るか、閉じるかの条件 (どのコードか) は、着手するときにそのセッションの記録と設計書 `docs/boundary-advance-1023-plan.md` (ブランチ上) で確かめる。
- 着手時: 末尾の判定が「表示される最後のページ」ではなく「本の最後のページ」を見ていないか確かめる。§1.1023 で 1 か所にまとめた境界の判定 (`claude/book-advance-1023`) が master に入った後で直す。

### 1.1024 GPT 生成のアニメ調画像に出る細かい鱗状の模様を、描き直さずに消す補正 (gpt-anime-denoise の方式) を、補正レイヤーなどに足せるか検討する — 利用者の提案 (2026-12-08)

- 状態: **未着手、検討タスクとして起票**。利用者「この機能を補正レイヤー等で追加できないか検討するタスクを追加してもらえますか」(2026-12-08)。入れる版は未定。
- 参考: [CXP-2024/gpt-anime-denoise](https://github.com/CXP-2024/gpt-anime-denoise) (2026-11 作成)。README には、コードは MIT、モデルは同梱せず各配布元から取得すると書かれている。統括が 2026-12-08 に README を読んで要約したもので、コードは読んでおらず、効果も試していない。
- README に書かれている方式: 既定は 2 段。
  1. 画像を 60% に縮めてから、Real-ESRGAN x4plus anime 6B で拡大し、元の大きさに戻す。細かく密な模様は縮小で平均されて消え、拡大のときにも戻らない。
  2. 軽い L0 平滑化 (Xu et al. 2011 の L0 勾配最小化、λ = 0.001) をかける。色の面の中の小さな起伏は 1 色にまとまり、線と色の境目はそのまま残る。
  - 強さの段は 3 つ。プリセットは「縮小率・λ」の組で、80%・0.0006 / 60%・0.001 / 45%・0.0018。
  - 守りたい所を元の画像へ混ぜ戻すブラシ、投げ縄、人物の自動選択 (別のモデル)、色で塗る修正も付いている。
  - Real-CUGAN・APISR を使う別案もある。写真調の画像にも既定の方式を勧めている (柔らかい階調は少し平らになる)。
- mIV 側の手がかり (コードで確認): Real-ESRGAN x4plus anime 6B は、AI アップスケールですでに使っている (`ModelKind::UpscaleRealEsrganAnime6B`、`realesrgan_x4plus_anime_6b.onnx`)。新しく作る必要があるのは「縮小 → AI 拡大 → 元の大きさ」の組み合わせと L0 平滑化 (mIV にはまだ無い)。守りたい所を混ぜ戻すのは、補正レイヤーのマスク (ブラシ・図形) で同じことができる見込み。
- 検討すること:
  - どこに置くか。候補は 3 つ: 補正レイヤーの 1 つ (マスクで範囲を決められる)、補正パネルの AI 処理の 1 つ、表示時の AI 処理。
  - L0 平滑化をどう実装するか。FFT を使う反復計算で、大きな画像では重い (README では 2,400 万画素で約 25 秒、元の実装は PyTorch)。GPU (wgpu) か CPU か。表示用か、書き出し・編集を反映したコピーだけにするか。
  - AI アップスケールと同時に使うときの順序と重さ。
  - 結果のキャッシュ。
  - 効果の確かめ方。試験画像は中身を確かめたものだけ使う。README の例の画像は、MIT の対象外で商用不可と書かれているので使わない。
  - Real-CUGAN・APISR は今回の範囲に入れない (APISR は GPL-3.0)。
  - 公開文書と UI では、処理の内容で説明する (例「細かい模様を抑える」)。生成ツールの名前を書くかどうかは、2026-12-02 の公開文書の方針 (生成ツール名は対応の説明として書いてよい) に沿って決める。

### 1.1020 AI 着色 (Sana Manga Coloring v1) を補正のカラー化に「AI 着色」として足す — v6.0.0 (2026-12-08)

- 状態: **master に取り込み済み (2026-12-10、v6.0.0、colorize-1020 29ab98364 を v6-trial 経由で 7b7eed6e6)**。利用者が試用版で確認 (2026-12-10、原寸のページでも色が付く)。追加モデルの Release `sana-colorize-model-v1` を Pre-release で公開 (2026-12-10、10 ファイルの大きさ・sha256 が一致)。残り: LUT の案内の位置の修正、サブ PC で取得画面からのダウンロード確認。見開きの AI 先読みの数え方 (演出 OFF も表示単位で切り上げ、相方は枠外) は利用者了承 (2026-12-10)。以前の状態: 実装開始。v6.0.0 に入れる (利用者決定 12-06「v6.0.0 = 付箋ボード + AI カラー化 (Sana)」、12-08「今から並行で始める」)。
- 設計の正本 (調査と決定): `C:/home/mimageviewer-research/colorize-2026-12/report-2-comicolormate.md` の §7 (特に §7.3 の ort での動作試験、§7.4 の決定 5 項目、§7.4.1 の v2 見送り、§7.5 の TensorRT 見送り)。本体の設計書は実装セッションが `docs/` に作る。
- 決定の要点: Sana v1 (`f2ac524`) のみ・DirectML INT8 のみ (TensorRT なし、CPU 実行なし)・混ぜ具合の既定 100%・5 項目のタグを補正パネルのプルダウンで選べる (既定おまかせ)・step キャッシュ既定有効・約 2.7GB を mIV の GitHub Release から追加モデルとして取得・間に合わないページは白黒で見せ、着色が終わったらフェード (LUT カラー化の「切り替わりを見せない」要件は変えない)。

### 1.1019 環境設定の検索のジャンプ先のアンカー `general/image-folder-book` が 2 か所にあり、飛び先とハイライトがずれる — agy の調査から (2026-12-08)

- 状態: **未着手 (見出しを先に起票)**。既存の挙動 (退行ではない)。入れる版は未定。利用者の指示「起票する」(2026-12-08)。
- コードの事実 (統括が確認): `src/ui_dialogs/preferences/pages.rs` 369 行と 408 行が同じアンカー文字列を `anchored` に渡している。
- agy の指摘 (未照合): 2 つは全機能モードと複数ウィンドウモードの行で、`anchored` は最初の 1 か所で `pending_anchor` を消費し、ハイライトは一致した全箇所に付く。複数ウィンドウモードで検索から飛ぶと、上の無効化された行へ飛び、枠が 2 か所に出る。実機の観測は無い。
- 着手時: アンカーを分けるか、モードで出す行を 1 つにする。検索の索引 (`search_index.rs`) との対応と、アンカーの一意性の検査も足す。出典 [preferences-redundancy-candidates-2026-12-agy.md](preferences-redundancy-candidates-2026-12-agy.md) の候補 4。

### 1.1018 環境設定を開いたまま操作カスタマイズでゲームパッドの有効・全画面のクリック動作を変えると、環境設定の OK で元の値に戻る可能性 — agy の調査から (2026-12-08)

- 状態: **未着手 (見出しを先に起票)**。既存の挙動 (退行ではない)。入れる版は未定。利用者の指示「起票する」(2026-12-08)。
- コードの事実 (統括が確認): 環境設定の OK で、開いている間にほかの場所で変わった値を引き継ぐ `Settings::overwrite_non_preferences_from` (`src/settings.rs` 12006 行付近) は、操作カスタマイズの項目のうち `keymap` と `ring_shortcuts` だけを引き継ぎ、`gamepad_enabled` と `fullscreen_primary_click` を含まない。
- agy の指摘 (未照合): 2 項目は操作カスタマイズのページで編集される (`pages.rs` 2590・2661 行付近)。`fullscreen_primary_click` は設定の取り込みの対象でもある。実際に巻き戻る操作手順 (両方のダイアログを同時に開けるか) はまだ確かめていない。
- 着手時: まず両ダイアログを同時に開けるかをコードで確かめる。開けるなら、操作カスタマイズが持つ項目を一覧にして引き継ぎを揃え、引き継ぎ漏れを検査するテストを足す (項目を足すたびに漏れる形なので、一覧の正本を 1 つにする)。出典 [preferences-redundancy-candidates-2026-12-agy.md](preferences-redundancy-candidates-2026-12-agy.md) の候補 1。

### 1.1017 補正レイヤーのショートカット一覧 (`?`) に、割り当てを変えられる Delete (図形マスクの削除) が固定の行として残る — agy の調査から (2026-12-08)

- 状態: **未着手 (見出しを先に起票)**。既存の挙動 (退行ではない)。入れる版は未定。利用者の指示「起票する」(2026-12-08)。
- コードの事実 (統括が確認): `src/ui_dialogs/context_shortcuts.rs` 262 行付近の `LOCAL_ADJUST_FIXED_SHORTCUT_ROWS` に `"Delete"`「選択中の図形マスクを削除する」がある。実際の削除は `KeyAction::LaDeleteShape` で、割り当てを変えられる。
- 起きること (推測): 割り当てを変えた・外した後も、一覧に Delete が固定の行として出る。割り当て側の行からも出るなら二重表示。
- 着手時: 固定の行を外し、割り当ての行だけで表示する。ほかの文脈の固定の行にも、割り当てに移った操作が残っていないか列挙する。出典 [keymap-redundancy-candidates-2026-12-agy.md](keymap-redundancy-candidates-2026-12-agy.md) の候補 5。

### 1.1016 テキスト注釈モードの Delete / Backspace (選択した注釈の削除) がキー割り当てを通らず、割り当てを変えられない — agy の調査から (2026-12-08)

- 状態: **未着手 (見出しを先に起票)**。既存の挙動 (退行ではない)。入れる版は未定。利用者の指示「起票する」(2026-12-08)。
- コードの事実 (統括が確認): `src/ui_text.rs` 2340 行付近で、egui の `consume_key` で Delete / Backspace を直接見ている。同種の消しゴム (`EraseDeleteShape`)・隠す (`ConcealDeleteShape`)・補正レイヤー (`LaDeleteShape`) は `KeyAction` になっている。
- agy の指摘 (未照合): egui 側だけを消費するので、Win32 側のキューの押下が残る。`docs/keymap-spec.md` の固定の入力の一覧に、テキスト注釈の削除は無い。同じ所の Esc も `consume_fixed_escape` を通っていない (候補 6)。
- 着手時: `KeyAction` を足す (CLAUDE.md の手順どおり `ini_name`・`context`・`default_chords`・`ALL_ACTIONS`・`docs/keymap.ini.default`・ヘルプの表記まで)。既定のキーは変えない。出典 [keymap-redundancy-candidates-2026-12-agy.md](keymap-redundancy-candidates-2026-12-agy.md) の候補 1。

### 1.1014 RAR・7z・LZH を変換して開いているとき、一括エクスポート (Ctrl+E) の「フォルダ」の既定の保存先が内部の変換キャッシュのフォルダになる — v5.15.0 のサブ PC 確認から (2026-12-07)

- 状態: **未着手 (見出しだけ先に起票)**。v5.14.0 にもある既存の挙動 (退行ではない)。
- 観測 (サブ PC の Claude、2026-12-07、§1.1005 の手順 7): 新しいデータフォルダで `pack.7z` を変換して開き Ctrl+E を押すと、「フォルダ」が選ばれた状態の保存先が `<data>\archive_cache\f8\…` だった。「元と同じフォルダ」は元の書庫の場所を指し、§1.1005 の修正どおり。
- 原因 (コード): `batch_export_initial_options` (`src/ui_dialogs/export_batch.rs` 857 行付近) が、保存先が空のとき `export_batch_directory` → `export_last_directory` → `current_folder` の順で決める。変換して閲覧中の `current_folder` は変換キャッシュの ZIP なので、前回の保存先が無いとキャッシュを指す。v5.14.0 の同じ関数にも同じ並びがある。
- 着手時: §1.1005 の `export_batch::visible_source_path` と同じく `App::archive_source_override` から元の書庫の親を使う。`current_folder` を書き出し・保存先の既定に使うほかの入口 (画像の保存・パラパラの書き出し・結合など) も同型か列挙する。

### 1.1013 全画面でポップアップ (回転メニュー等) を開いたまま Esc を押すと、メニューと全画面が一度に閉じる — v5.15.0 のサブ PC 確認から (2026-12-07)

- 状態: **未着手 (見出しだけ先に起票)**。v5.14.0 にもある既存の挙動 (§1.999 の退行ではない)。
- 観測 (サブ PC の Claude、2026-12-07、§1.999 の手順 19): 全画面で回転メニューを開き Esc を 1 回送ると、メニューと全画面の両方が閉じた。ログの Escape は 1 回だけ。
- コードの事実: 全画面の Esc は `consume_fullscreen_raw_key` で閉じる (`src/ui_fullscreen.rs` の `escape_close`)。`fullscreen_raw_key_permit` はポップアップの開閉を見ない (§1.999 の `MainPopup` は ROOT の一覧のパンくずメニューだけ)。v5.14.0 も同じ経路。一覧側のダイアログは `app_escape_allowed` (パス開始時にポップアップが開いていれば Esc を通さない) を使う。
- 着手時: 回転メニューの中の R・L・. などの既存の許可 (§1.999 の 2026-12-07 の退行修正) を止めずに、Esc だけを「開いていたポップアップを閉じる」に回す。全画面のほかのポップアップ・右クリックメニュー・detached viewer の同型の経路も列挙する (detached は凍結ルールに従う)。

### 1.1012 未変換 EPUB の表紙を、親フォルダの代表サムネイルの候補にも使う — 新スレ >>36 (2026-12-07)

- 状態: **未着手 (見出しだけ先に起票)**。v5.15.0 には入れない。
- 要望: [新スレ >>36](https://egg.5ch.io/test/read.cgi/software/1796204217/36)「epubのサムネイル、フォルダ内も」(5ch 担当は「EPUB が入っているフォルダの代表サムネイル」と解釈)。
- 今の作り (コードと設計書): 未変換 EPUB から抽出した表紙は EPUB 自身のタイルには出すが、親フォルダの代表の自動選択では未変換の子 EPUB を候補から外す。§1.794 で意図して対象外にした ([設計書 §4.8](epub-cover-thumbnail-794-plan.md))。設計書の後続案は「子の `epub1` 行を代表の候補として読むだけの形」。代表の選定・証明・seed と更新判定を合わせる必要があり、拡張子を足すだけではない。
- 返信方針 (利用者が返信案を採用、2026-12-07、投稿の確認はまだ): 親フォルダの代表画像の意味なら、今回の EPUB 表紙対応では対象外だったことを説明し、作成済みの表紙も代表画像に使えるよう改善を検討する。実装・収録時期は約束しない。「EPUB の中の各ページのサムネイル」という意味にも読めるため、各ページの一覧は PDF に変換して開けば表示でき、未変換のままのページ一覧には非対応であることも案内する。後者の実装を本項の対応範囲に加える決定ではない。

### 1.1011 native 動画を Esc で閉じた直後に `session quarantined: native video bounded event route overflow` が出る — v5.15.0 の実機確認から (2026-12-07)

- 状態: **未着手 (見出しだけ先に起票)**。v5.15.0 には入れない。
- 観測 (サブ PC の Claude、ログから): 普通に再生中の動画を Esc で閉じると、閉じる処理の 4ms 後に pump スレッドがこの行を出す。画面は一覧に戻り、エラー表示は無い (同じく サブ PC の Claude が観測)。同じ並びの行は §1.1010 より前の版のサブ PC ログにもある (11-29 の v5.10.0 確認版 fbfac96a5、12-02 の 11cbda83a)。
- コードの事実: `channel_fault` / `overflow_fault` は満杯 (Full) だけでなく受け手の切断 (Disconnected) でも立つ送信が複数ある (`NativeOutputEventSender::send_inner`、`NativeCommandSender` の送信、`NativeWindowEventSender::send`、pump の `send_lifecycle`)。pump は次の周回でこれを「overflow」として quarantine し、`init_error` に失敗の文言を入れる。閉じる途中で片側が先に受け手を落とし、もう片側が最後の送信をしている可能性が高い (未確認、どの送信かは未特定)。
- 着手時: どの送信が立てたかを型付きの理由で記録してから直す (推測で直さない)。閉じる途中の切断を停止として扱うなら §1.1010 の分類 (`NativeOutputExit`) と揃える。複数ウィンドウ・detached の閉じる経路も同型か確認する。

### 1.1009 native 動画の「最初に見えた」(`first_presented`) と clock の anchor が、source の切り替え直後に旧 source から書き戻され得る — §1.916 r5 の Sol レビューから (2026-12-07)

- 状態: **未着手 (見出しだけ先に起票)**。通常ループの present と hidden hold にも変更前から同じ窓がある (Sol 同意)。世代付けは全経路の契約の変更になる。詳細は §1.916 の「別の項目にする」(1)。

### 1.1003 紙めくりの演出中に操作スクリプトでページを移動すると、移動が消える (共有の barrier がスクリプトの移動から継続を作れない) — §1.897 の実装の調査から (2026-12-06)

- 状態: **未着手・コード読みのみ、収録版未定**。実行時の観測なし。§1.897 の実装担当 (Codex) のコード読み (master 77afaff59)。全画面 (子) にフォーカスがあるときも ROOT からでも同じで、§1.897 の変更とは独立の既存の問題。
- 見立て (コード): `merge_script_action` がスクリプトの移動の `navigation_operation` を `None` にする (`src/ui_fullscreen.rs` 21158 付近)。`page_turn/barrier.rs` の `page_turn_defer_navigation_intent` は operation が None のとき非キーの fact (pointer / pad / slideshow) だけを探すので (267 付近)、キーから起動したスクリプトでは継続の command を作れない。それでも受理扱いで戻るので (`ui_fullscreen.rs` 48217 付近)、idx も継続も更新されずに移動が消える。
- 次: スクリプトの移動に barrier が使える識別子を与えるか、barrier の受付の規則を変えるかを設計する (detached の凍結の決まりに注意)。§1.897 の R2 (`operation_script_media_same_context_root_keys_run_script_after_viewer_pass`) は、子フォーカスと ROOT の結果の一致だけを確かめている。

### 1.984 動画アップスケールの旧版の途中データと今回の設定が違うと、作り直す前に失敗する — 旧スレ >>994、新スレ >>16・18 (2026-12-05 再掲)

- 状態: **v5.17.0 で途中でフレームの大きさ・形式が変わる動画の「Input changed」の修正を出荷 (公開 2026-12-09、5ch 新スレ >>60、報告者の動画では未確認)。** 以前の状態: **v5.15.0 で「失敗: I/O」の詳細の表示と MJPEG の壊れたフレームの補いを出荷 (公開 2026-12-08)。報告者の動画が失敗する原因は未特定で、この項目に残す。** 以前の状態: **v5.15.0 分 (「失敗: I/O」の詳細・MJPEG の壊れたフレーム) を master に取り込み (2026-12-07、9425403ab)。lib 全件と実機確認はまだ、報告者の動画の失敗原因は未特定**。以前の状態: **修正 A (古い形式の途中データで設定が違うと作り直す) は v5.14.0 で出荷 (2026-12-06)。残りは「失敗: I/O」の詳細の記録・表示の改善 (v5.15.0 の方針) と原因調査**。新スレ >>23 の別の MJPEG 動画 (VGA・29.99fps) では、>>31 で失敗表示にマウスを重ねても何も出ないと回答された。報告者の原因は未特定で、以前の「デコードできないフレームがある」仮説や AI 初期化失敗のどちらも確定しない。開発側の合成 MJPEG のテストと調査はブランチ `claude/upscale-drift-984b-c7a9ad` の `75082459b` ([調査メモ](video-upscale-plan-drift-994.md) §11.10、master 未取り込み)。旧件の再報告調査・調査用テストは `b022d8bb0` (同ブランチ、§11) にある。旧件は v5.13.0 で修正・出荷した後、[新スレ >>16](https://egg.5ch.io/test/read.cgi/software/1796204217/16) の「前は最後、今回はすぐ」で追加調査し、残りを元の番号で再掲した。
- 分かったこと (開発セッションのコード読み・調査用テスト): v5.13.0 のこの表示は、復号前に `validate_manifest_matches_job` が前回の途中データと今回の倍率・品質等を照合する経路から出る。旧方式のデータは最初から作り直す設計なのに、その判定より先に設定の照合が走る。旧版の途中データを残したまま設定を変えて登録し直すと、作り直しに進めず、再試行でも同じ失敗になる。登録画面は毎回 4x / 3 標準で開くため、設定を意図せず変える可能性もあるが、報告者がこの条件だったとは断定しない。
- 調査の証拠: 開発担当は合成 MPEG-2 TS の調査用テストで、旧版の途中データが同じ設定なら最初から処理して成功し、設定を変えると AI を呼ぶ前に失敗することを確認した。関連する既存 2 件と合わせ 5 件成功との報告。製品の実機再現ではない。
- 修正方針: 旧方式の途中データは、設定が違う場合も失敗にせず作り直して最初から処理する。設計の独立レビューは ACCEPT WITH CHANGES、指摘は反映済み (開発担当報告)。現方式の途中データと設定が違う場合の拒否まで外さない。旧版の失敗表示が残っているだけのケースや、報告者の環境での原因確定とは分ける。実装・テスト・実装レビューと収録判断は開発セッションで進める。
- 対外案内: [新スレ >>18](https://egg.5ch.io/test/read.cgi/software/1796204217/18) に返信済み。見つかった不具合は直すが、報告者も同じ原因かは未確認とし、失敗表示にマウスを重ねたときの説明の 1 行目だけを任意で尋ねた (何も表示されない場合はその旨だけ)。ログ提出や再現のやり直しは頼んでいない。
- 回避手順と注意: 元動画を選び「ツール」→「この動画のアップスケールを削除」で前回の作業データを消し、希望の倍率・品質で登録し直せば、この不具合は回避できる見込みと案内した。削除すると失敗した行を含むキューのタスクも消えるため、説明の確認は削除前に行ってもらう。その動画の完成済みアップスケールも消すので、残したい場合は行わない旨を明記済み。今回の案内は失敗中のタスクが対象。一般に処理中の対象を削除する場合は先に中止が必要。回避後に成功しても、今回の原因が確定した扱いにはしない。
- [新スレ >>31](https://egg.5ch.io/test/read.cgi/software/1796204217/31) の回答 (報告者の観測、2026-12-06): 「失敗: I/O」の行にマウスを重ねても何も表示されなかった。統括と 5ch 担当がコードで確認した、詳細を持たない主な経路は (1) v5.12.0 以前の失敗行を読み込む場合 (`failure_detail` は v5.13.0 で追加)、(2) AI 初期化失敗 (`start_next_video_upscale_task` の `AiRuntimeInitSnapshot::Failed` が理由を捨てて `mark_failed(..., FailureReason::Io)` とする。v5.14.0 も同じ)。「I/O」はほかに分類できない失敗も含む表示で、ファイルの読み書きの失敗とは限らない。後者はログに `[AI] Runtime init failed: …` が残るが、報告者のログは未取得。同じ起動中の AI の利用可否や、今回の失敗行の作成時期も未確認。
- 解釈の注意: ジョブ実行中の失敗は現行では `mark_failed_with_detail(..., Some(e))` で記録し、タスクの行は `failure_detail` がある場合にだけ hover の説明を付ける。ただし **「説明が出ない」という観測だけで詳細が空だと確定しない**。表示側で説明が出ていない可能性も残るため、これだけで破損フレーム説を除外したり、GPU の初期化失敗・GPU の性能不足と断定したりしない。>>23 は「別の動画を試した」と述べており、古い失敗行だとも決めつけない。以前の「版をもう一度尋ねる」返信案は採用せず、利用者はまず記録・表示を見直す返信案を採用する方針 (2026-12-06、投稿の確認はまだ) とした。
- v5.15.0 で直すこと (利用者決定 2026-12-06): AI の準備に失敗したときも、失敗の行に実際の初期化エラーを記録して表示する。詳細のない以前の失敗行にも、理由が記録されていないことを表示する (過去の実際の原因は復元できず、推測した理由を補わない)。旧版の行の表示は読み取りだけで、キューの保存形式は変えない (`failure_detail` は出荷済みの任意項目)。再起動後も理由を確認でき、再試行時には古い詳細が消えること、未記録・空の詳細も無反応の表示にならないことをテストする。hover 表示そのものも検証し、今回の環境での原因究明と、理由が記録・表示されない不備の改善を分ける。報告者へ再現や設定変更、同じ質問を重ねて依頼せず、まず開発側で確かめる。 あわせて、デコードできないフレームが 1 枚でもあると全体が止まる件 (調査メモ §11.10、報告者の動画では未確認) も v5.15.0 で扱う (利用者決定 2026-12-06)。
- 別件: 同名・別拡張子の動画が作業フォルダを共有する問題は §1.1001 に分けてあり、今回の報告と同じ原因とはしない。前後のフレームを使う動画専用の拡大モデルの要望 (>>31) は §1.1008 (保留文書) に分けた。

### 1.996 Rust の warning を整理する (must_use の無視・未使用コード・clippy の書き方の指摘) — v5.13.0 の push の出力から、利用者判断 (2026-12-04)

- 状態: **段1・段2 は master へ取り込み (ce5983fa6、2026-12-05、統括。master be020ceed の本体 lib 全件 23,397 件成功)。ブランチ `warnings-996` で完了 (ac17e5d08・e32eb78a2・44a7347bc、独立レビューはどちらも ACCEPT、本体 lib 全件は e32eb78a2 で 23,246 件成功、残る 2 件は nextest の gpu グループの追従漏れで 44a7347bc で解消)。master への取り込みは統括。再発防止の検査と後続の整理はブランチ `warn-gate-996` で実装済み (pre-push の警告増加の検査、dev-tools の bin、疑い 2 件の整理、lib 全件の前の非テストの check)、独立レビュー ACCEPT・関連テスト成功 (2026-12-06)、master への取り込み待ち。段3 は v5.14.0 の公開と付箋ボード (§1.975) の master 取り込みの後に行う。v5.14.0 で進める (利用者 2026-12-04「バックログに積んで、次のv5.14.0で進められれば」)**。
- 段 2 の結果 (2026-12-05): `-p mimageviewer` の `--lib --bins`・`--all-targets`・`--features test-script`・`portable`・`manual-e2e` でエラー 0。残る警告は detached 凍結の 54 件 (一覧は [detached 計画 §11](detached-rework-plan.md#11-リワーク外からの変更記録) の §1.996 段1 の記録) と vendor (tantivy・egui-winit) だけ。`--features dev-tools` の bin 4 本 (gpu_lanczos_spike・normalize_scan_test・normalize_scan_bench・gen_bucket_figures) は master の時点でコンパイルできない (段 2 とは無関係、未対応)。別に調べる疑い: `CacheMaintPending.cancel` を立てる側が無い、旧 AudioTap の lifecycle が片側だけ使われている (どちらも `expect` の reason に記録)。
- 経緯: v5.13.0 の `git push` (pre-push の clippy と build、`dda5b660b`) の出力に warning が大量に出ていると利用者が気づいた。件数は統括がその出力を集計したもの。
  - clippy: 本体 lib 2,520 件、lib のテスト 3,804 件 (うち 2,191 件は重複)、`local-adjust-core` 177 件、`comic-core` と `musicvideo-core` が 19 件ずつ、ほかの crate は数件ずつ。
  - 通常のビルドの警告: 本体 lib 426 件。
- 段 1 (優先、挙動に関わり得る): `src/app/snapshot_ops.rs` の 2678 行と 2687 行 (`snapshot_load_grid_with_scan`) で、must_use の戻り値が捨てられている。印の説明は「folder open outcomes must be handled before committing navigation state」。捨てると何が起きるか (開けなかったときに履歴や移動の状態が確定してしまわないか) をコードで追い、必要なら結果を扱う。テストのコードにも同じ無視が数か所ある (`src/app/tests.rs`・`final_ai_status_tests.rs` など)。
  - 2026-12-04 の設計担当判断で、`Loaded` だけ既存の読書 open へ進め、その他は snapshot の読書を終了する範囲に限定。close の順序は維持し、拒否後は一覧に戻る。一般の分類／変換は一覧として継続し、非メイン EPUB の target・スライドショー再開を運ぶ拡張は対象外（既知の制限、別項目化は統括判断）。結果の返却・各 caller の終了処理・grid の bool・テストの assertion を修正。実装記録は [detached 計画 §11](detached-rework-plan.md#11-リワーク外からの変更記録)。コンパイル・テストは共有 runner へ引き継ぐ。
- 段 2 (通常のビルドの警告、約 430 件): 使っていない関数・メソッド・フィールド・型が約 400 件。ほかに egui の非推奨 API (`Id` の作り方) 22 件、未使用の import 10 件、型の公開範囲の食い違い (`more private than the item`) 24 件。消すのは、本当に使っていないコードだけにする。テスト専用や将来用のコードは `#[cfg(test)]` へ移すか、理由を書いて残す。
- 段 3 (clippy の書き方の指摘、約 6,000 件): 多い順に collapsible_if 708 件、too_many_arguments 437 件、field_reassign_with_default 409 件、let_unit_value 352 件、needless_borrow 233 件、large_enum_variant 140 件。一括で書き換えると、並行するブランチと大量に衝突する。合わない規則は workspace の lint 設定で止め、残りは機械的に直せるもの (`cargo clippy --fix`) から少しずつ進める。進め方 (いつ・どの範囲で) は着手時に決める。
  - 2026-12-05 夜の利用者判断 (統括の推奨に「おすすめどおり」): **今は着手しない。v5.14.0 の公開と付箋ボード (§1.975) の master 取り込みの後に行う。**
- 再発防止: 段 1・段 2 が片付いたら、新しい warning を増やさない検査を足す。たとえば pre-push や CI で、件数が基準を超えたら止める。今の pre-push は clippy を流すだけで、warning では止まらない。
  - 2026-12-05 夜の利用者判断: 統括へ出した案 A で実装する。既存の pre-push に、`cargo check --all-targets --features test-script` の警告を「ファイル + lint 名 + 項目名」で数え、基準ファイル (detached 凍結の 54 件と vendor の分) に無いものが出たら push を止める検査を足す。ブランチ `warn-gate-996` で進める。
  - 同じ判断で、dev-tools の bin 4 本は 1 本ずつ使う意味を調べて直すか消す。疑い 2 件 (`CacheMaintPending.cancel`・旧 AudioTap) は続けて調べ、実害があれば原因を直し、使われていないだけなら整理する。
  - 2026-12-06 の結果 (`warn-gate-996`、独立レビューはすべて ACCEPT): 最新の master を取り込み、今日の取り込み (§1.995・本の高速化・fix-831) で増えた非テストの警告 7 件と、段 2 が detached 凍結の 1 行として残していた app.rs のテスト専用 wrapper 10 件を整理した。警告の検査は primary span ごとに数える (rustc がまとめる `multiple methods are never used` に項目が増えても止まる)。基準 `scripts/warning-baseline.txt` (v2) は detached 凍結の分と vendor の 72 件。6 構成の check はエラー 0、関連テスト 772 件成功。pre-push は約 61〜69 秒増える ([計測](git-workflow.md))。lib 全件の前の非テストの check は約 17 秒。
  - 続きの実装 (2026-12-05、`warn-gate-996`、共有 runner 検証待ち): pre-push の rustc warning 増加検査と合成 fixture テスト、dev-tools の bin 3 本の現行 API 追従、旧 Lanczos spike bin の撤去、未使用の `CacheMaintPending.cancel` と旧 AudioTap 一式の撤去。spike の lib module は内部テスト 4 件が使うため保持し、製品使用の WGSL も維持した。warning 基準はコメントだけを用意し、設計担当が実ビルドの `python scripts/check_rust_warnings.py --update` で生成する。コンパイル・Rust テストは実装担当では実行しない。
- 注意: 大きな機械的変更になるので、master 取り込みの前後で関連ブランチとの衝突を確かめる。共有の土台 (App 全体) を変えるので、本体 lib 全件の対象にする。

### 1.975 画像をフレームレスの窓でデスクトップの好きな場所に置き、ワークスペースとして保存・切り替える (資料ボード) — 利用者要望 (2026-12-02)

- 状態: **設計確定 第 9 版 (2026-12-03、名前は「付箋ボード」、独立レビュー Codex Sol xhigh 9 回目で ACCEPT、利用者への質問はすべて回答済み)。実装は P0 から、v5.13.0 以降の予定 (利用者 2026-12-03 に実装の開始を了承、§1.967 の後)**。設計: [reference-board-975-plan.md](reference-board-975-plan.md) (他アプリの調査は §2、利用者への質問は §17)。
- 試用 (2026-12-06、ブランチ `claude/fusen-975-impl`): 新しく置いた付箋の光 (1.6 秒、`4e6c140db`)・付箋の常時の枠 (既定 ON、設定で OFF、`1a5222df6`)・辺と角のつかみ幅 (`50e205e29`) は、利用者が試用版で確かめ「動作良さそう」と報告 (観測者: 利用者)。経緯は設計書 §14.21・§14.23。
- 要望 (利用者): 画像をフレームレスの窓で、デスクトップの任意の場所 (サブモニターなど) に置く。表示する内容はワークスペースとして保存し、切り替えられる。
  - 想定の使い方: ゲーム A とゲーム B を遊ぶとき、それぞれの資料をサブモニターに出しておく。
  - 画像の一部を切り抜いて置く。必要に応じてワークスペースを切り替えたり、表示をオフにしたりする。
- 進め方: 似た機能を持つアプリ (PureRef ほか) の機能と操作をよく調べてから設計する。

### 1.971 TensorRT で処理できないときは、AI アップスケールをしない選択肢 — 利用者の案 (2026-12-02)

- 状態: **起票のみ、やるかどうかから検討する。v5.13.0 以降の候補 (利用者 2026-12-03、v5.12.0 は §1.976・§1.977 を優先して出すため)**。
- 5ch >>922 (§1.925・§1.926 の提案者) への返信 (TensorRT 対応) は、§1.948 の記録では 2026-12-01 時点で未投稿。§1.948 は v5.11.0 で出荷した。
- きっかけ: 問い合わせの利用者に、DirectML では重すぎてまともに動かないという事例があった (利用者が受けた報告)。TensorRT が使えないなら、重い処理を続けるよりアップスケールを諦めたい、という案。
- 今の動き (統括がコードと文書で確認):
  - 白黒漫画モデル (MangaJaNai) は、TensorRT のエンジンが確認中・版が合わない・壊れている・バックエンドが TensorRT でない、のどれかなら DirectML で処理し、通知する (`docs/preset-and-adjustment.md` §7、マニュアル settings.html の白黒漫画モデルの節)。確認中は待たずに DirectML。
  - 環境設定の「TensorRT 用のエンジン」の欄は、TensorRT パックと元のモデルの両方が入ってから出る (`src/ui_dialogs/mangajanai_addon.rs` の `manga_engine_preferences_view`)。元のモデルは DirectML で続けるときに使うので、どちらか一方だけを選んで取る作りにはなっていない。
- 検討すること:
  - 設定を足すか (例:「TensorRT で処理できないときは AI アップスケールをしない」)。足すなら既定は今のまま (DirectML で続ける)。
  - 対象を白黒漫画モデルだけにするか、AI アップスケール全般にするか。
  - しないときの表示 (元の画像のまま + 通知 1 回) と、起動直後のエンジン確認中の扱い (待つか、その間はしないか)。
  - 関連する小さな改善: 元のモデルを取り終えたとき、TensorRT を使っていれば「TensorRT 用のエンジンも追加できます」と案内する、またはまとめて取れるようにする (利用者の質問から、2026-12-02)。§1.969 (AI アップスケールの既定の上限) とも合わせて考える。
- 参考の数字 (利用者の環境 RTX 4090、v5.11.0 インストーラ版の mimageviewer.log から統括が集計、2026-12-02): 約 1630×2376 のページを 2 倍、TensorRT で 16 ページ平均 0.92 秒 (初回 2.0 秒、以降 0.83〜0.87 秒)。同じ日の先の確認では DirectML が約 1.9 秒、裏で画像生成が動いている状態の TensorRT が約 1.25 秒だった。

### 1.966 AI のタグ付けで、GPU のメモリが 8GB の PC での使用量を測る — §1.946 の出荷後 (2026-12-02)

- 状態: **計測済み (2026-12-02、サブ PC2。8 GB の型では未確認)**。結果は設計書 [auto-tagging-946-plan.md](auto-tagging-946-plan.md) §6 AT0 の「§1.966 の計測」。サブ PC2 の GPU は RTX 3080 Laptop の **16 GB の型**だった (8 GB の PC ではない)。プロセスの専用 GPU メモリの最大 1,282 MiB から、8 GB の PC でもタグ付けだけなら足りる見込み (推定)。以前の状態: 計測の依頼文を作成済み (2026-12-02)。依頼文は統括の共有メモ `subpc2-brief-966-autotag-vram.md` (図形だけの合成画像 250 枚、プロセスの GPU メモリを 0.5 秒おきに記録)。v5.11.0 では外した (統括の判断 2026-12-02)。RTX 4060 Ti での使用量はサブ PC の確認で記録する。

### 1.961 リリースの手順に、無駄な作業や二重の確認がないかを見直す — v5.10.1 の公開作業から (2026-12-01)

- 状態: **(a) は実装・レビュー ACCEPT (2026-12-02、ブランチ `claude/release-flow-961-c0d946`)**。設計と (b) の残りは [release-flow-review-961.md](release-flow-review-961.md)。新しい pre-push は 2026-12-02 夜に統括が導入した (テスト側の BOM の直し 0beb2cbac の後)。(b) は v5.13.0 以降 (利用者 2026-12-03)。以前の状態: v5.10.1 の公開後に確かめる (利用者 2026-12-01)。開発の流れの見直しで、製品の変更ではない。
- v5.10.1 の公開作業で気づいたこと (統括):
  - **push の前の検査 (`.git/hooks/pre-push`)**: `cargo fmt --all --check`・`cargo clippy --all-targets`・`cargo check --features portable` を、`git push` を実行した作業場所に対して流す。タグだけを push するときも、push する中身 (タグ) ではなく、その作業場所 (今回は master) を検査していた。v5.10.1 の中身は、配布ビルドで全件テスト・ポータブル版の実際のビルドまで済んでいたので、二重 (しかも別の中身) の確認になった。裏で master の全件テストが動いていたため、ビルドの場所の取り合いで push に長くかかった。
  - **本体のフォルダの中の worktree (`.claude\worktrees\`)**: `cargo fmt --all` が、`crates\unrar-patched` のワークスペースを外側の `C:\home\mimageviewer\Cargo.toml` と取り違えて必ず失敗する。そのため、その worktree からは push の検査が通らない。今回は、変えたファイルを `rustfmt --check` で直接確かめ、本体の作業場所から push した。
  - **配布ビルドの前の段**: 新しい worktree では、`build-dist.ps1` の最初の全件テストに要る 6 本の release exe が無いので、先に `build-release.ps1` を流した。`build-dist.ps1` もその後で release を作り直すので、release のビルドが 2 回走った。
  - **テストの重なり**: test-script 版の lib 全件と、`build-dist.ps1` の全体テスト (既定の機能) を別々に流した。どちらも必要かは、決まりどおりだが、時間 (合計約 1 時間) に見合うかを見直す。
  - 白黒漫画モデルの実モデルのテスト (`--run-ignored only`) を run-heavy で流したとき、テストは成功したのに枠の終了コードが 1 になった (コマンドの組み方の問題と見ている、未確認)。
- 見直す候補: タグだけの push では検査を省くか、タグの中身を検査する。`.claude\worktrees\` でも `cargo fmt --all` が通るようにする (`unrar-patched` に `[workspace]` を足す、など)。配布ビルドの前の release のビルドを不要にする (全件テストの前提の exe の作り方を見直す)。修正だけの版 (パッチ版) での手順の省略の基準を、手順書に書く。

### 1.398 操作のない間に、ZIP/PDF からフォルダの代表サムネイルを作成する — 5ch >>581 (2026-10-18)

- 状態: **v5.13.0 以降に延期 (利用者 2026-12-03、v5.12.0 は §1.976・§1.977 を優先して出すため)**。 以前の状態: **v5.12.0 に延期 (利用者 2026-12-02。v5.11.0 は §1.946・§1.948 を中心に 12-03 に早めに出すため)**。 以前の状態: **次の版 (v5.10.0 の次) に入れる (利用者決定 2026-12-01)。範囲は表示中のフォルダのサムネイル (ZIP・PDF・フォルダの代表) だけ。お気に入り・AI 説明文・文字起こしは今回入れず、操作のない間の作業を 1 か所が持つ仕組みに後から種類を足す (統括の提案、利用者が了承)**。 以前の状態: **次の版の後に回す (利用者 2026-10-18)**。設計案作成・独立レビュー前・未実装。規模は実装 1,000〜1,800 行・6〜10 日の見積り。[idle 作成計画](folder-representative-idle-archive-plan.md) に対象範囲・取消・否定結果の記憶・移行・段階実装案を記載。既定 ON/OFF と探索予算は受入前に決める。
- 要望: 代表サムネイルがないフォルダだけを対象に、先読みなどが止まっている間に配下の ZIP/PDF の先頭画像・ページを調べ、フォルダを開いて回らなくても代表画像が出るようにする。
- 現状: フォルダ代表の自動選定は、直下画像を優先し、ZIP/PDF は作成済みキャッシュだけを使う。通常のフォルダ代表探索では書庫を開いたり PDF を描画したりしない。既存の idle upgrade は読み込み済みサムネイルの高画質化用で、代表画像がないフォルダの作成は対象外。
- 対応: 通常の一覧表示・先読みを優先し、操作のない間だけ低優先度 worker で候補を少しずつ作成する。画面周辺など対象範囲・探索階層・同時実行数・試行量を制限し、全ライブラリの再帰走査にはしない。入力や通常要求が戻ったら新規投入を止め、実行中処理は対応可能な取消境界で止める。1ページだけでも大きな ZIP/PDF の開始処理は重いため、NAS を含め負荷を測る。
- 作成済みキャッシュを既存の代表選定へ接続し、表示中フォルダの更新も所有コンテキスト内に限る。手動の代表固定、既存の候補順・探索深度・対象形式の設定を維持し、背景処理から変換・パスワード等のダイアログを出さない。
- **見つからなかった結果も記憶する**: 同じ場所を idle のたびに探し続けない。現在の一覧内では `ThumbnailState::Failed` により再試行を止めているが、候補なしの選定 proof は保存されない。再訪時も含む再利用範囲を設計し、候補・キャッシュ・固定代表・設定の変更や明示更新で再探索できるようにする。未探索・既存キャッシュなしを「画像なし」と確定せず、取消や一時的な読取失敗も恒久的な対象外にしない。
- 検証: 成功・空書庫・画像なし・未キャッシュ・取消、同じ idle/再訪での無駄な反復、追加・削除・代表固定変更後の再探索、操作再開時の応答性と複数窓の分離。既存 catalog/proof の無効化を再利用し、深い階層の変更を親 mtime だけで検知できるとは扱わない。
- 関連: [folder-representative-plan.md](folder-representative-plan.md)、[thumbnail-request-lifecycle-plan.md](thumbnail-request-lifecycle-plan.md)。規模 / 優先度: Medium / P3。

### 1.930 mIV Sound の Click Remover が、78 回転盤の大きなプチプチを取り逃す — §1.922 のデモの検証から (2026-11-28)

- 状態: **次の版の後に回す (mIV Sound の項目、利用者決定 2026-12-01「すでにそこそこボリュームがありそうなので、mIV Sound は次に」)**。 以前の状態: **未着手、収録版未定**。幅 0.2〜2 ms で周りより 15〜30 dB 大きいプチプチが、感度・長さを変えても取れない (製品外で同じ wasm を使って再現、観測者: §1.843 の担当)。雑音の床が高い録音で、検出の閾値が上がっている可能性。場所は mIV Sound のフォーク (`G:\home\miv-sound` の external/effetune の dsp/plugins/restoration の click_remover)。再現の材料は `G:\home\mimageviewer-demo922` の clips\A_clip と tools\render\render-chain.mjs (製品外の描画スクリプト)。上流の EffeTune と同じ挙動なら上流への報告も候補。

### 1.929 mIV Sound の Noise Reduction の効きが 0.1〜0.2 秒外れて、雑音が急に大きくなる — §1.922 のデモの検証から (2026-11-28)

- 状態: **次の版の後に回す (mIV Sound の項目、利用者決定 2026-12-01「すでにそこそこボリュームがありそうなので、mIV Sound は次に」)**。 以前の状態: **未着手、収録版未定**。手で組んだ A の版で、元の音は大きくなっていないのに出力だけが 200 Hz〜5 kHz で同時に 12〜21 dB 上がる所が 50 秒に約 9 回ある (利用者も「たまに急にノイズが大きくなる」と報告)。7.8 秒の例は、直前の取り逃したプチプチ (§1.930) が引き金で、そのプチプチを消すと消えた。35.05 秒は引き金不明。外れる長さが保持時間 (120 ms) とほぼ同じ。Smoothing 80 で半分ほど減るが消えない。場所は同じフォークの dsp/plugins/restoration/noise_reduction/kernel.cpp。上流の EffeTune と同じ挙動なら上流への報告も候補。

### 1.924 mIV Sound の窓の入力欄で日本語を打つと、2 文字目で前面が mIV の本体の窓へ移る — §1.843 第 3 段のサブ PC 確認から (2026-11-27)

- 状態: **利用者の実機では起きない (2026-11-27)**。利用者がメイン PC の v5.8.0 で、全画面の一時停止中に mIV Sound のプリセット名の欄へ「てすと」を手で打ったところ、最後まで打てた。ヘッドフォン EQ の検索欄などでも、フォーカスが移ることは無かった (利用者の報告)。RDP 越しにツールで IME とキーを送る方法に固有の動きの見込みが高い。サブ PC の画面操作で日本語入力を確かめる手順は、この欄では使えない (確認の手段の問題として扱い、製品は直さない)。
- 当初の観測 (サブ PC の Claude、RDP 越しの画面操作): mIV Sound の窓のプリセット名の欄にフォーカスを置き、IME を ON にして「てすと」を 1 文字ずつ送ると、1 文字目「t」は欄に未確定で入り変換候補の窓も出るが、2 文字目「e」の直後に前面が mIV の本体の窓へ移り、欄のフォーカスが外れる。全画面プレーヤー (一時停止中) でも一覧の画面でも同じ。mcp-sound-843c のビルドと、v5.8.0 相当の v580f (292c851f4、v5.8.0 との差は版番号・更新履歴だけ) の両方で起きた。
- ログ: 前面が移った時刻に、本体の `[ui-frame-gap]` (数十秒ぶりの描画) と `[heartbeat] app_update` が出ている。mIV が前面を変えた記録 (`SetForegroundWindow` など) は無い。1 回目は打ったキーの一部 (子音) が全画面の `[fs-key]` に記録された。
- 未確定: RDP 越しにキーと IME を送る方法 (WM_IME_CONTROL) のせいかどうか。手元の実機のキーボードで起きるかは誰も確かめていない。前面が移ったのと本体の描画の再開のどちらが先かも未確認。
- 記録: `C:\home\mimageviewer-subpc\mcp843c\results\notes.md` の 11.3、`ime-v580.md`。

### 1.922 §1.843 第 3 段の公開デモ: レコード音源のノイズを除き、こもりを改善する設定を MCP で AI に作らせる — 利用者要望 (2026-11-27)

- 状態: **中止 (利用者決定 2026-11-28)**。サブ PC2 で A (1909 年の 78 回転盤、CC0) と B (1917 年、米国 PD) を AI に組ませたが、利用者が聴いて思うような結果にならず、デモ動画は中止。§1.843 第 3 段の MCP 機能は v5.9.0 にそのまま入れる (利用者の言葉:「デモ動画は中止として、MCP自体はこのままリリースしたいと思います」)。A で分かったこと (製品外で同じ wasm を使って再現、観測者: §1.843 の担当): AI は雑音除去 12 dB の後に音量を +9 dB 上げ、静かな所の雑音が元とほぼ同じ大きさのままだった。手で組んだ版 (プチプチ除去 + 雑音除去 24 dB + 5 kHz より上を削る) は利用者が「聞きやすい」と評価。B は評価の途中で止めた。知識の無い人の言葉の依頼でも、B 側に組む・プリセットに保存する・ロックを解く手順は tool の説明だけで正しく動いた。改善の候補は §1.928〜§1.930。記録: `G:\home\mimageviewer-demo922\PLAN.md` (6〜9 節)、`C:\home\mimageviewer-subpc\demo922\results\`。
- 当初の計画: §1.843 第 3 段 (MCP で AI に mIV Sound を組み立てさせる) を出す版のリリースで、一緒に公開する (利用者の言葉:「レコードの音源からノイズを除いて、こもった感じを改善する設定を作ってほしい」と MCP で依頼して改善する、みたいなデモを作り、リリース時に一緒に公開したい)。
- 素材: 自由に使えるレコードの音源 (パブリックドメインか、再配布・改変・公開デモでの利用を許すライセンス) を探す。出典とライセンスを記録し、利用者が採用を判断する。利用者の手持ちの音源は使わない。
- 作るもの: 依頼文と AI の応答 (組み立てた設定)、処理前後の音の聴き比べ。公開の形 (動画・音声つきのページ・マニュアルの例など) と置き場所は利用者と決める。
- 依存: §1.843 第 3 段が master に入り、実機確認が済んでいること (今は mcp-sound-843c、master 未取り込み)。

### 1.918 音響調整の遅延が上限を超えたとき、止めずに素通しにして、窓から直せるようにする — §1.843 第 3 段の設計から (2026-11-27)

- 状態: **次の版の後に回す (mIV Sound の項目、利用者決定 2026-12-01「すでにそこそこボリュームがありそうなので、mIV Sound は次に」)**。 以前の状態: **未着手、収録版未定 (手の操作でも起きる既存の挙動)**。利用者の決定 (2026-11-27、§1.843 第 3 段の S6「推奨どおり + 別項目を起こす」) で別項目にした。出典は mcp-keys-843 の設計担当 (コードから)。
- 今の挙動: 使う側の遅延とユーザー VST の遅延の合計が 2 秒を超えると、処理のたびの検査 (`src/video/audio.rs` の `admit_effetune`) が LatencyExceeded を出し、controller が Failed になって音響調整が経路から外れる (`slot.clear()`)。mIV を起動し直すまで窓も編集も使えない。保存した状態にその並びが残ると、次の起動でもまた止まり得る。
- 直す形の案: 上限を超えている間は mIV Sound の出力を使わずに素通しにし、host・窓・編集は残して利用者が並びを直せるようにする。窓とトーストに「遅延が X 秒で上限 2 秒を超えているので、音響調整を素通しにしています」と出す。遅延が上限より下がったら (編集・取り消し・A/B の切り替え) 自動で mIV Sound の出力に戻す。ローカルの再生とリモートの配信の両方が対象。関わる所: `src/effetune/composition.rs`・`src/video/audio.rs`・`src/effetune/mod.rs` (Failed への移り方)、リモートの経路、`docs/effetune-integration-plan.md`。

### 1.892 mIV Remote で見開きの設定を変えた直後、☰ が 1 回目で開かないことがある — v5.8.0 のサブ PC 確認から (2026-11-25)

- 状態: **未着手・原因未確認、収録版未定 (以前からの挙動の見込み)**。観測: サブ PC 担当 (2026-11-25、master 14a448b3a、§1.746 手順 6 の確認中、Claude アプリ内のブラウザでマウス操作): 「見開き 右→左 / 左→右」→「1ページ表示」の直後、☰ が 1 回目のクリックで開かないことが 2 回あった。
- §1.746 との関係 (small-bugs-746 の担当のコード読み): §1.746 が Remote 側で変えたのは向きの判定 `inputAdvancesRightToLeft` に読む方向を渡す 7 か所だけで、☰ の処理 (`createMenuButton` → `TOGGLE_MENU` → `commandMenu.toggle()`) は使っていない。以前からの挙動と判断。
- 次: 見開きの設定を選んだメニューが閉じる処理と ☰ の toggle が同じクリックで打ち消し合っていないか、remote-web-log.jsonl と app.js で確かめる。

### 1.887 全件を部品にしている一覧が 4 か所残っている (類似画像の結果・重なる本・本のブックマーク・音楽のジャンプ一覧) — §1.867 の調査から (2026-11-24)

- 状態: **未着手、収録版未定。件数の実例を見てから直すかを決める**。§1.867 の調査担当 (hang-867) のサブエージェントのコード読み。実機では確かめていない。
- 内容: 件数が利用者のデータで増え得る一覧のうち、`show_rows` / `show_viewport` / 自前の範囲計算なしに、毎フレーム全件を egui の部品にしている箇所が 4 か所ある。§1.827 (ツリー) と同じ形で、件数が大きいと AccessKit のノードの受け渡しで止まり得る。下の棚卸しは §1.867 から移した (§1.867 は §1.827 と同じ原因で v5.6.0 で対処済みと確認し、v5.7.0 の整理で本書から外した。調査の全文は git 履歴の本書 `82b6c57e1` にある)。
  - **同じ形の経路の棚卸し (2026-11-24、調査担当のサブエージェントのコード読み、master 7139e4141 前後。実機では確かめていない)**: 件数が利用者のデータで増え得る一覧を、`show_rows` / `show_viewport` / 自前の範囲計算なしに全件 egui の部品にしている箇所。メイングリッド (`render_grid`)・詳細表示 (`render_details_list`)・本の管理・場所ファセット・文字起こしパネルなどは仮想化済み。
    - 開いている間は毎フレーム、件数の上限なし (優先度が高い): (1) `src/ui_metadata_panel.rs` の `draw_similar_page_results` (4225 行、類似画像の結果。hits を truncate していない)、(2) 同ファイルの `draw_book_relations` (4501 行、重なる本。間接的な上限は候補 1 万ページで打ち切りのみ)、(3) `src/ui_adjustment_panel.rs` の `draw_bookmark_panel_body` (16151 行、本のブックマーク)、(4) `src/video/native_presenter/overlay_draw.rs` の `draw_native_jump_panel_body` (音楽ビューの左パネルのジャンプ一覧。本体の Context で描くので AccessKit の対象になる見込み)。
    - 開いたときだけ、利用者のデータに比例: タグファセット (`show_scrollable_facet_choices`)・AI モデル / 生成ツールのファセット (`show_ai_facet_choices`。同じファイルの仮想化版 `show_virtualized_facet_choice_rows` に揃えられる)、コレクション管理 (`show_collection_manager`、コレクション数に上限なし)、書庫 / EPUB キャッシュ管理、内容の復元確認、整理先のサブメニュー、フォントの ComboBox、EPUB 一括変換の結果・書き出しエラー・アップスケールのタスク一覧。
    - 件数は固定だが大きい: キー設定の一覧 (約 595 操作 × 5 列)、ショートカット一覧。
    - 補足 (egui のコード読み): 選択できる Label と TextEdit は、折り返しの 1 行ごとに AccessKit の子ノードを作る (`vendor/egui/src/accesskit_text.rs`)。部品の数よりノードは多くなり得る。
    - 見立て (未確認): ツリーほどの停止になるのは、数千件の結果が出て一覧が丸ごと入れ替わるとき (類似画像の結果・ブックマークの大量貼り付けなど)。直すなら §1.827 と同じく見える行だけを描く形に揃え、テストで「ノード数が件数に比例しない」を固定する。どれを直すかは件数の実例を見てから決める。
- 次: 各一覧で、利用者のデータで何件まで増え得るかを確かめ、増え得るものだけ見えている行だけを作る形にする。

### 1.877 Edge では、ブラウザ拡張のアイコンにマウスを重ねても説明 (状態の文) が出ない — 拡張 0.2.1 の確認から (2026-11-23)

- 状態: **再現しない・対応不要 (2026-11-27)**。利用者がメイン PC の Edge で、ストアから入れた拡張で確かめたところ、送る前は「mIV で見る - mImageViewer 連携」、画像を送った後は状態の文を含む複数行の説明 (「mIV への受け渡しが完了しました。」など) がアイコンのツールチップに出た (利用者の報告とスクリーンショット)。`setTitle` の改行を含む説明も Edge で出ている。当初の観測は 0.2.1 を開発者モードで読み込んだときのもので、出なかった理由は未確認 (マウスを重ねた時間・ツールバーへの固定の有無など)。`!` の状態の説明も同じ `setTitle` の経路で出す作り。
- 当初の状態: 未着手・原因未確認、収録版未定 (拡張側)。利用者の観測 (メイン PC の Edge、拡張 0.2.1 を開発者モードで読み込み): 拡張のアイコンにマウスを重ねても、説明 (title) が出ない。Chrome では出る (0.2.0・0.2.1 の確認で、切り替えの説明などが読めた)。
- 拡張は状態の言葉の説明を title に任せ、バッジは `...` / `OK` / `!` の短い印だけにしている (0.2.1)。Edge で title が出ないと、`!` の理由が利用者に分からない。
- 次: Edge で `chrome.action.setTitle` の表示がどうなるか (ツールバーに固定しているか、Edge の版) を確かめる。出ないのが Edge の仕様なら、`!` のときに読める別の入口 (ポップアップ・オプションのページなど) を検討する。

### 1.871 別ウィンドウがあると宛先なしの通知が窓ごとに 2 つ出る / native の通知が文字数に関係なく約 2 秒で消える — §1.843 のサブ PC 確認から (2026-11-23)

- 状態: **後半 (native の通知の時間) は v5.7.0 で出荷 (49cd154c4)。残りは前半 (窓ごとに 2 つ出る件) で、未着手、収録版未定。後半はサブ PC で確認 OK (2026-11-24、master 1d0433e84、観測はサブ PC 担当の Claude。長い通知が約 4.2〜4.9 秒見える。結果 v570c\results-871)**。既存の通知の仕組みで、§1.843 の変更が原因ではない見込み。
- 確認 2026-12-05 (担当: 確認セッション、master 1afeb7ba7 のコード読みと、書いた場合はテストの実行。製品の実行時の観測なし): 前半 (窓ごとに 2 つ出る) の分類 (d) 相談。原因はコード読みで既知 (宛先なしの通知を egui 側が窓ごとに描く)。宛先の設計は `docs/toast-destination-871-plan.md` の r1 で退けられていて (§8)、§9 の決定どおり窓の identity に依存しない解決で設計し直す必要がある。detached の描画経路にかかり、どの窓に出すかは利用者の決定が要る。今回は手を付けていない。
- 判断 2026-12-05 (利用者、統括経由): **v5.14.0 から外す**。宛先の再設計 (操作した窓に出す。時間のかかる処理の完了の通知は、完了した時点で前面にある窓に出す) と独立設計レビューは進めるが、実装は v5.14.0 の後に回す。設計は docs/toast-destination-871-plan.md §10 (ブランチ fix-871-toast-destination)。
  - v5.7.0 では、動画の通知の時間だけを直した。長い通知も、文字数で決めた時間まで見える。
  - 窓ごとに 2 つ出る件 (宛先の作り直し) は v5.7.0 の後に回す。設計書は `docs/toast-destination-871-plan.md` (§9)。
- 観測 (サブ PC 担当、§1.843 第 1 段の確認、ビルド 047b20c7b): 閲覧表示から F12 で別ウィンドウを出した状態で AI から設定を変えると、同じ文の通知が本体の窓と別ウィンドウに 1 つずつ出た。通知は約 2 秒で消え、3 行あるお気に入りの通知は読み切るには短く感じた。
- コード (mcp-guide-843 の担当の読み、未確認): AI の変更の通知は既存のタグ・★・コレクションと同じ `poll_agent_changes` → `show_feedback_toast` を通る。宛先なし (`surface=None`) の通知は `publish_feedback_toast` が native (動画用) と egui の 2 か所に出し、egui 側は窓ごとに描かれていると読める。egui の表示時間は `feedback_toast_duration` (文字数で伸び、上限 5.5 秒) だが、native の通知は `resolve_timing` の `native_fade_end` で 1.8 秒 / 2.5 秒に固定されている。観測した約 2 秒が native 側だったかは突き合わせていない。
- 直すとき: 窓ごとの描き分けは detached の描画の経路にかかるので、凍結の決まり (CLAUDE.md) に従う。どの窓に通知を出すか (前面の窓だけか、操作の元の窓か) を先に決める。native の通知の時間を文字数に合わせるかもあわせて決める。

### 1.866 サブ PC の ReleaseChecks で、起動直後の frame 1→2 の間が上限 500 ms の前後にあり、v5.6.0 の perf-uncached が 504 ms で FAIL — v5.6.0 の公開前の確認から (2026-11-23)

- 状態: **未着手、収録版未定**。v5.6.0 は利用者の判断で、理由付きの FAIL として記録して配布へ進めた (利用者の言葉: 「理由付きで進める」、2026-11-23)。
- 観測 (サブ PC 担当が流した run `release-checks-20261123-012604-a077d1e4`、キット `relcheck-1af9508e1-20261123-012334`): perf-uncached の frame 1→2 が 504 ms (起動直後の `startup.first_frame` t=0.815 から、検索の準備の `metadata_search_ready` t=1.319 まで)。perf-cached は同じ形で 442 ms (上限内、PASS_WITH_WARNINGS)。同じサブ PC の v5.5.1 は 461・451 ms。メイン PC の以前の記録は 110〜230 ms。
- 統括の確認: `scripts/release_check_analysis.py` の判定に同じログを上限 505 ms で通すと known-startup-first-frame になる (上限以外の条件は満たしている)。合否の読み替えには使っていない。
- 進め方の候補: (a) 起動の overlay の間に検索の準備を待つ時間がサブ PC (RDP、描画の間隔 32 ms 前後) で長い理由を perf の内訳で調べる。(b) 上限をサブ PC の記録から決め直すなら、利用者の了承 (2026-10-11 の決定の見直し) が要る。上限だけを上げて黙らせない。

### 1.854 テストの組み立てで edit_preview_repaint_ctx が未設定のため、本番と違う経路を通る箇所がある — §1.828 の調査から (2026-11-22)

- 状態: **未着手、収録版未定 (テストの共通基盤)**。§1.828 の NG-1 (速いダブルクリックで今のフォルダの枝が開閉しない) は、テストの組み立てで `edit_preview_repaint_ctx` を設定していないため、サイドカー復元の開始時のその場での入力の除去が働かず、テストでは再現しなかった (tree-reclick-828 の担当の調べ)。この値は再描画の要求などほかの処理でも使われ、本番では常に設定されている。未設定のままだと本番と違う経路を通る箇所がほかにもあり得る。組み立ての既定で設定する形を検討し、影響するテストを洗い出す。

### 1.852 ui-smoke・page-turn-smoke も MainWindowHandle で mIV の窓を前面化している — ReleaseChecks の修正から (2026-11-22)

- 状態: **未着手、収録版未定 (試験側、製品は変わらない)**。ReleaseChecks では、runner が `Process.MainWindowHandle` で mIV の root を選び、winit の内部の窓 (Winit Thread Event Target、見えていて持ち主なし) を取り違えていた。mIV が test-script から知らせる root の HWND を使うよう直した (relcheck-subpc の `3f60030ce`、master 取り込み 67f3c0435)。`scripts/ui-smoke.ps1` (1916 行付近) と `scripts/page-turn-smoke.ps1` (174 行付近) に同じ書き方が残っている。同じ形で直す。

### 1.848 タグ・レーティングの一覧の並べ替えでも、待ちの間のキーが前の順で効く — §1.838 の設計レビューから (2026-11-22)

- 状態: **未着手、収録版未定 (軽微)**。原因 (コードから、§1.838 の設計レビューで確認、実機未確認): §1.838 と同じ形の既存の問題。
- 確認 2026-12-05 (担当: 確認セッション、master 8ffa6df92 のコード読み (調査担当のサブエージェント)。テスト・製品の実行での観測なし): 分類 (a) + (d) 相談。§1.838 (61a224e47・c05bef37b) は既存の待ち (folder_pane_open_pending の目的) から入力の止めを導いたが、タグの一覧 (`execute_tag_view` → tag_view_pending) と★一覧 (`start_rating_build` の Reorder) は `grid_item_input_block()` に入っていない。同じ直し方はそのままでは使えない: TagViewPending は目的を持たず入力途中の検索・自動更新・戻るでも使い、★一覧の Reorder も作り直し・やり直しで使うので、待ちに「並べ替えの要求か」を型で持たせてから止める必要がある。直すと並べ替えの待ちの間は項目のクリック・キーを受け付けなくなる (§1.838 の案 a と同じ種類の変化)。今は選んだ項目が新しい並びでもそのまま残る (コードから)。相談。
- 判断 2026-12-05 (利用者、統括経由「おすすめどおり」): **直さない・閉じる**。直すと並べ替えの待ちの間は項目を操作できなくなり、今の実害 (選んだ項目は新しい並びでも残る) は小さいため。
  - タグの一覧は、前の items を残したまま `tag_view_pending` を作る。
  - レーティングの Reorder は、`navigation: None` の待ちを作る。
  - どちらの待ちも、項目の入力の共有ゲート (`grid_item_input_block()`) の対象外。
  - 待ちの持ち主が §1.838 と別なので、別の項目にした。詳細は `docs/sort-change-input-hold-838-plan.md` §2.1 (ブランチ range-filter-835)。

### 1.843 MCP で、AI が mIV の使い方を案内し、設定を確認・変更できるようにする — 利用者要望 (2026-11-21)

- 状態: **v5.13.0 以降に延期 (利用者 2026-12-03、v5.12.0 は §1.976・§1.977 を優先して出すため)**。 以前の状態: **v5.12.0 に延期 (利用者 2026-12-02。v5.11.0 は §1.946・§1.948 を中心に 12-03 に早めに出すため)**。 以前の状態: **次の版 (v5.10.0 の次) に入れる (利用者決定 2026-12-01)。範囲は利用者のデータ (スマートフォルダ・クイックフォルダ・ピン留め等) の読み書き**。 以前の状態: **第 3 段 (mIV Sound の組み立て §1.843-3) と組み方の手がかり (§1.928) は v5.9.0 で出荷。** 以前の状態: **第 1 段 (使い方の案内・今開いている場所・環境設定の確認と変更・外部ツール・スタック用スクリプト・お気に入りと索引) は v5.7.0 で出荷 (d68327fe1 ほか、既定はオフ)。第 2 段 (キー割り当てと操作カスタマイズ) は v5.8.0 で出荷。残りは第 3 段 (mIV Sound の組み立て)。**第 2 段は v5.8.0 で始める (利用者決定 2026-11-25「v5.8.0 で始める」、X で Ctrl+C の画像コピーを AI に聞いて確かめられなかった件から)**。第 3 段は未着手、収録版未定。**第 2 段の範囲 (利用者決定 2026-11-25)**: v5.8.0 はキー割り当て・操作カスタマイズまで (master 0381f253e)。環境設定の外の画面の設定のうち、一覧の見た目・詳細一覧の列・ボタンの表示 (設計書 §11 の約 170 の大半) は「今後、優先度は低め」。利用者の言葉:「1,2，３は今後で良さそうです。ユーザが画面を見てすぐに把握できそうな項目は、AIに画面右クリックしてメニューから設定できます、と案内させることができれば一旦は十分かとおもい、優先度を低くしても良いと考えています。」利用者のデータ (スマートフォルダ・クイックフォルダ・ピン留めなど) は「別のタスクで集めたデータをコレクションにして見れるようにして、のような使い方が想定できるので、後々早めに実装したい」(コレクションの作成・追加は既存の MCP ツールで可能)。ツールバーの並びは次の段。ツールバーなど環境設定の外で変える設定も v5.7.0 では扱っていない (CHANGELOG)**。その前の状態: **v5.7.0 に入れる (利用者決定 2026-11-23)。第 1 段は stack_script 以外実装済み (mcp-guide-843、master 取り込み中)。stack_script は §1.863 の後**。以前の状態: **検討中 (設計の調査から)、収録版未定**。利用者の要望: AI アプリが mIV の使い方を把握し、利用者の相談に合わせて案内・提案し、希望があれば設定を変える。
- 利用者が挙げた例 (3 つ):
  1. 「画像を見るとき、ホイールで前後の画像へ移動せずズームするようにできない?」→「設定で変えられます、変更しますか?」と聞いて、了承されたら変える。
  2. 「AI 画像のプロンプトで検索するにはどう操作する?」→ Ctrl+F と Ctrl+G の違いを短く説明し、今見ている場所が索引の対象かを把握したうえで案内する。希望があれば、お気に入りへの登録や索引作成の設定を行う。
  3. 「レコードの曲を再生しているが、ノイズを消して高音質にできない?」→ mIV Sound の処理の並びを組み立てる。
- **利用者決定 (2026-11-21)**: (1) 設定変更も、ほかの MCP の処理と同じく呼び出しごとの確認はしない。(2) どれも設定で利用者が許可したときだけ権限を渡す (既定はオフ)。許可した後は個別の確認をしない。(3) mIV Sound の組み立ては規模が大きいので第 2 段にし、まず使い方の案内と設定まわりまでを一式で出す。調査結果 (4 段の案) と設計は検討セッション mcp-guide-843 が進める。AI に変えさせない設定の範囲 (許可そのもの・通信・外部ツール等) は設計書で案を出して利用者に確認する。
- **利用者決定 (2026-11-21、追加)**: (4) 設定の中に「AI が読めるが変えられない」項目の段を作らない。任せると決めた利用者にとって「AI だからできない」は負担になり、区分を増やすこと自体が複雑化になるため。書き出し・取り込みの表にある設定は AI が読めて変えられる。表の外 (AI 連携の許可そのもの・通信・外部ツール・スクリプト・パス) は受け付けないまま (統括の案: 許可の自己拡大と、任意のプログラム実行への悪用を防ぐため)。(5) 段の順は、第 1 段 = 案内・今の状態・設定・お気に入りと索引、第 2 段 = キー割り当てと操作カスタマイズ、第 3 段 = mIV Sound の組み立て。設計書はブランチ `mcp-guide-843` の `docs/mcp-guide-settings-plan.md` (独立レビュー ACCEPT、この決定で改訂中)。
- **利用者決定 (2026-11-21、さらに追加)**: (6) 外部ツールとスタック用スクリプトも対象外にしない (利用者が自力で書くのは難しく、AI に任せたい部分のため)。外からの指示の混入は起こり得るが、許可した利用者にとって許容範囲と判断。これに合わせ、範囲の基準を「書き出し・取り込みの表」から「利用者が mIV の画面で変えられる設定」へ置き直し、AI に変えさせないのは原則「AI 連携の許可そのもの」だけにする方向で設計を改訂中 (上の (4) の「表の外は受け付けない」は取り消し)。残す項目と通信の設定の扱いは、設計担当の報告を受けて利用者に確認する。
- 検討する点 (調査前の覚え書き): 使い方の知識の渡し方 (マニュアルを MCP から引けるようにするか)、設定の読み書きの範囲と権限 (変更前の確認、戻し方、変えさせない設定)、今の表示状態 (開いている場所・索引の対象か) の取得、mIV Sound の構成を外から組む経路、既存の MCP の権限の仕組みとの整合。通信・権限に関わるので、製品ページの「安心して使えます」と `privacy.html` の確認が要る。

### 1.845 ドラッグ元のログ「SHDoDragDrop done effect=」が、移動の回も何も起きなかった回も 1 になる — §1.836 のサブPC確認から (2026-11-21)

- 状態: **未着手、収録版未定 (軽微、以前から)**。観測 (サブPC担当、v5.5.0 + 833e7c7b5): 移動が成立した回も、落とせない場所で離した回も、ログの effect が 1 だった。推論 (tree-dnd-464、未確認): `src/file_drag.rs` は「0 以外ならドロップ成立」と見ているので、この判定は当てになっていない見込み。成立の判定に依存している処理があるかを先に洗う。
- 確認 2026-12-05 (担当: 確認セッション、master 8ffa6df92 のコード読み (調査担当のサブエージェント)。テスト・製品の実行での観測なし): 分類 (c)。`src/file_drag.rs` は `SHDoDragDrop(..., DROPEFFECT_COPY)` の Ok(effect) をログに出す。windows crate のラッパーは HRESULT の成功コード (DROP / CANCEL) を Ok にまとめる。mIV 内の移動は受け側が自分で移動して COPY を返す設計なので、移動の回の 1 は設計どおり。空白で離した回は受け側が NONE を返すのに 1 になる理由は、リポジトリ内の材料では決められない。この値から作る `DragOutcome.dropped` はどこからも読まれておらず、製品の動作への影響はない (設計書 `file-drag-drop-design.md` §12.1・§12.5 も「effect はログだけ」)。確かめるなら、生の HRESULT と effect を記録する版で 4 通り (外部へのコピー・内部の移動・空白で離す・Esc) を実機で集める。

### 1.841 「スクロール＋ページ送り」で速く回し続けると、途中の端で止まらずに送られる — v5.5.0 のサブPC確認から (2026-11-21)

- 状態: **未着手、収録版未定 (軽微、直すなら設計の相談が要る)**。観測 (サブPC担当): 60 ノッチを約 1.6 秒で回すと、ページの下端を越えて次のページへ送られた。設計 (`docs/fullscreen-scroll-page-turn-plan.md` §4.3) どおりで、端に着いたノッチで止まり次のノッチで送る (同じ frame のノッチだけまとめる)。止まりを体感させるには時刻と端の状態を持つ必要があり、§6 の「端を状態に持たない」決定を変えることになる。惰性で回るホイールでは毎回起き得る。

### 1.833 Ctrl+S / Ctrl+T の欄に入ると IME がオンに戻っていることがある — §1.832 前のサブPC確認から (2026-11-21)

- 状態: **未調査、収録版未定 (v5.5.0 の対象外)**。サブPC担当が、Ctrl+S / Ctrl+T の入力確認 (2026-11-21、v5.4.0・修正前・修正後の 3 版) の手順外で観測した。3 版とも同じで、v5.4.0 から既にある。サブPC担当は、IME の開閉を窓へのメッセージで切り替えた試験の操作のせいかもしれないと書いている。利用者の通常操作で起きるかは未確認。記録: `C:\home\mimageviewer-subpc\favsearch-typing\results\notes.md` (リポジトリ外)。

### 1.814 全件テスト (test-full) で負荷や実機のキー状態により不安定になるテスト — v5.4.0 向けの取り込み後の全件から (2026-11-18)

- 状態: **(a)〜(c) は v5.4.0 で出荷 (test-814-flaky、d35c947c3)。(d)〜(f) は未対応。(g) は原因を確認し、入力入口のテスト専用修正をブランチ `load-flakes-814g` で実装・検証済み (master 未取り込み、2026-11-21)**。以前の状態: **master 入り (2026-11-19、d35c947c3)・実機未確認**。以前の状態: **ブランチ `test-814-flaky` で修正 (master 未取り込み)**。製品のコードではなく、テストの作りの問題。いずれも単独で流し直すと通る (統括が確認)。
- 修正 (2026-11-18): 製品の挙動は変えていない。
  - (a) 4 箇所とも、偽の入力を消さずに `SyntheticKeyCommand::up` で放す (`release_hold()`)。`up` で Home と一緒に押した Ctrl も放されることは `src/key_input.rs` の `release_key` / `modifiers()` で確かめた。破壊検証 (実装担当): 実キーを読む側を「押されている」に固定しても直したテストは通り、旧 186 行の放し方に戻すと落ちる。
  - (b) 4 件を、検索の種類 4 × 操作の分類 (`Entry`) の 56 件に分けた。各操作が新しい App で始まる形はそのまま。直列で 1 件あたり最大 5.8 秒 (分ける前は 1 件 46〜48 秒、実装担当の計測)。分けたテストの和が移動する操作全部と一致し、重複も無いことを検査するテストを足した。
  - (c) `open_at_with_migration_info` の中身を、待ち時間を引数に取る private の `open_at_with_busy_timeout` に移した。製品は今の 2 秒で呼ぶ。同時に開くテストだけ 60 秒で呼び、製品の 2 秒の待ちではなく、直列化 (移行 1 回・revision 一致・デッドロックなし) を検査する。破壊検証 (実装担当): IMMEDIATE を DEFERRED にすると、1 回目で 0.04 秒の `database is locked` として落ちる。製品で負荷のもと 2 秒を超えたときの扱いは、まれな失敗の割り切りのまま。
- (a) 実機の Ctrl を読むテスト: `src/ui_fullscreen/compare_original_tests.rs` の 186・283・638・695 行が、キーを放したことを `clear_test_synthetic_input()` (偽の入力の消去) で表している。消した後の判定 `physical_key_down_from` (`src/key_input.rs`) は `GetAsyncKeyState(VK_CONTROL)` で PC の実際のキーを読むので、その瞬間に Ctrl が押されていると落ちる (5093a7d70 の取り込み後の全件で 186 行の 1 件が失敗、単独では成功。判断は子セッション perf-801-776 のコード読み)。直し方: 消さずに `SyntheticKeyCommand::up` + `advance_test_synthetic_input` で放し、偽の入力が有効なまま判定する (`src/keymap.rs` の既存テストと同じ形)。消去は最後の後片付けだけにする。`up` で一緒に押した Ctrl も放されるかを実装時に確かめる。待ち時間は足さない。
- (b) 上限に近い遅いテスト: `app::search_nav_entry_inventory_tests::search_nav_inventory_{container,everything,metadata,tag}_all_independent_key_inputs` の 4 件が、本体 lib 全件で 203〜210 秒、単独で 60〜87 秒かかり、test-full の負荷で 300 秒の上限を超えた (5093a7d70 の取り込み後)。テストを分けるか、走査の費用を減らすかを検討する。上限を延ばすだけにはしない。
- (c) 負荷で DB の書き込み待ちが 5 秒を超えるテスト: `folder_thumb_pins::tests::concurrent_refresh_opens_preserve_pin_rows_and_store_revision` が test-full の中で `database is locked` (busy_timeout 超過) で失敗した (822f96595 の取り込み後)。単独の 10 回連続では全部成功。テストのスレッド数・待ちの前提が負荷に耐えるかを見直す。
- (d) **未対応 (2026-11-19、v5.4.0 のリリース準備で発見)**: `test-lib-full.ps1 -Features test-script` の全件 (4735863b8 の 1 つ前のソース) で `epub_convert::tests::sibling_save_passes_original_stem_to_worker_after_copying_source` が epub_convert.rs:1707 の unwrap で失敗 (`Io: ファイル名、ディレクトリ名、またはボリューム ラベルの構文が間違っています。 (0x8007007B)`)。単独の --stress-count 10 では全部成功。負荷の下でだけ出る。g3・RAR 評価と同じく、テストの外部依存 (一時フォルダ・ワーカーの起動) を疑う。v5.4.0 は止めない。同じ全件中の test-full (既定 feature) では 2 回とも通っている。
- (e) **未対応 (2026-11-19、v5.4.0 の配布ビルドの全体テストで発見)**: `archive_conversion_failure_diagnostics::locked_zip_publish_reports_plain_message_and_native_error_without_overwrite` が tests/archive_conversion_failure_diagnostics.rs:64 の `read_to_string(logs_dir()/archive-conversion-failure-test.log)` で NotFound (os error 3)。4ac4227ca のソース、21,115 件中この 1 件だけ失敗。単独の --stress-count 20 では全部成功。同じ全件で並行して走る別のテストと、ログの置き場所 (`data_dir::logs_dir`) を共有していないかを疑う。v5.4.0 は止めない。
- (f) **未対応 (2026-11-19、v5.4.0 の配布ビルドの全体テストで発見)**: `previous_run_diagnostics::tests::diagnostic_device_latch_is_saved_by_normal_maintenance_and_clean_suppresses_notice` が previous_run_diagnostics.rs:1428 の `finish_until(..., 20 秒)` で偽 (0.44 秒で失敗、待ち切れではない)。c636d3410 のソース、21,115 件中この 1 件だけ。単独の --stress-count 20 では全部成功。(e) と合わせ、配布ビルドの全体テストが毎回別の 1 件で落ちたため、v5.4.0 は利用者の了承 (2026-11-19「省いて作る」) で `-SkipRustTests` を使った。根拠: §1.815 より前のソースは 1 回目の配布ビルドで全件成功、§1.815 のブランチは lib 全件 19,007 件成功、落ちた各テストは単独で成功。
- (g) **原因確認・テスト専用修正を実装・検証済み (ブランチ `load-flakes-814g`、master 未取り込み、2026-11-21)**: `ui_fullscreen::page_turn::` のテスト群 (cover / landscape / permission_service など) が全件で不安定だった。master の test-full (03e1cb024 の頃) で `permission_service_regression_tests::permission_service_handlers_pdf_zip_automatic_and_composed_turn_on_receipt` が 580 行の `draw(...)` (めくりが始まらない、zip=true composed=true RtlCover target=1) で失敗。統括の単独 20 回・page_turn 204 件の 5 回並列、次の test-full は成功。scroll-823 や duration-762 の全件にも同群の失敗があった。原因は負荷ではなく、`lock_test_input()` が状態を初期化するだけで synthetic timeline を有効にしないため、`physical_key_down_from` が `GetAsyncKeyState` で開発者の実際のキーを読んでいたこと。(a) と同じ種類の再発。合成本の表示許可の返事が遅いという見立ては、統括の検証で反証された。
  - 破壊検証 (実行・観測は load-flakes-814g の ClaudeCode。一時的な変更で、コミットしていない): OS 側だけを Shift 押下に固定すると、merge_master 3 件・landscape 1 件・permission_service 1 件が実際の全件と同じ行で失敗し、initial_placement も失敗した。Ctrl / Alt は zoom hold、Z は depth の色のテストへ影響した。全キーを押下に固定すると lib の 120 件の結果が変わった。この 120 件を起点に、共有 fixture と現在レベルを読む兄弟経路を点検した。
  - 入力入口の修正: テストのロックを取ったスレッドでは、timeline 未使用時の現在レベルを全キー解放とする。明示的に synthetic API で押したキーだけを timeline から読む。`clear_test_synthetic_input()` / reset が状態を丸ごと置換しても、この既定値は保つ。自動で timeline を有効にするとイベント生成・focus・HWND 登録・repeat の経路も有効になり、batch が無くても egui の修飾キーを上書きし得るため、現在レベルの差し替えだけにした。(a) の `release_hold()` は維持する。製品ビルドは変更しない。
  - 再発防止: テストビルドの物理キー入口は、呼び出したスレッドに入力ロックが無ければ、`lock_test_input()` を取るよう伝えて panic する。別テストのロックや有効な timeline で通過させない。nextest の別プロセス実行と cargo test の同一プロセス並列実行で規則を揃え、App を動かす子スレッドは自身でロックを取る。OS reader の配線テストだけは private helper に偽の reader を注入して検査し、実キーボードを読むテストは残さない。解放の既定値・clear/reset 後・未取得・別スレッド所有の回帰を追加した。今回の実装担当は指示に従い compiler / runner を実行していない。
  - 追補 (Round 2): 初回修正 `8c840ac64` の通常 lib 全件では、未取得 panic が 294 件残った（実行・観測は load-flakes-814g の ClaudeCode）。全キー押下にしても結果が変わらない読み手があり、120 件の一覧だけでは足りなかった。共通 `AppTestEnv` と履歴 `CaseEnv` が入力 guard を所有する形へ変更した。同じスレッドの明示 guard は `Rc` の scope を共有し、fixture の前後どちらで取っても再取得で停止せず、途中の guard 破棄で入力を消さない。入力 → data-dir の順で取り、App と後処理・data-dir の後まで入力を保持する。子スレッド内の fixture 生成もそのスレッドで取得し、未取得 assert は緩めない。入れ子・破棄順・部分 move・子スレッドの回帰を追加し、統括のコンパイル・検証待ち。
  - 検証 (実行・観測は load-flakes-814g の ClaudeCode、どちらも run-heavy の `-FullTest`・12 並列): `b165a25c6` の通常の本体 lib 全件は 19,296 件すべて成功 (709 秒)。同じソースで、実キーを読む側を「全キー押下」に固定した 本体 lib 全件も 19,296 件すべて成功 (715 秒。修正前の同じ条件では 120 件が失敗)。CPU 負荷 (22 スレッド) の下の 7 件 × 20 回では、修正前に 1 回の反復で page_turn の 5 件が同時に落ちた (実キーの押下と同じ形)。
  - 残る別件は実装で解消済み (2026-11-25、コンパイル・テスト・独立レビュー待ち): 一覧の固定 Ctrl+V も ROOT の配送済み non-repeat key-down edge へ移し、`GetAsyncKeyState` の transition bit の直接読取を撤去した。V がフレーム前に解放される短い打鍵を受け、headless は frame edge、clipboard capture の test_script は同じ合成 timeline を使う。観測・根拠・回帰は [ui-sync-853-plan.md §5.12](ui-sync-853-plan.md#512-一覧の-ctrlv-の取りこぼし) を参照。
- (h) **§1.765 から統合 (2026-11-26、未対応)**: 負荷のかかった lib 全件で落ち、単独で流し直すと通った時間切れ系のテスト (観測は統括と各ブランチの担当、2026-11-11〜16)。製品の不具合ではなくテストの安定性の問題。
  - 11-11: `ui_fullscreen::overflow_input_tests::overflow_closed_state_does_not_reclaim_buttons_or_touch_from_a_stale_area` (単独 9 回成功)、`app::multiwindow_scenario_tests::multiwindow_scenario_a_zip_sidecar_restore_reaches_paint` (実時間 10 秒の待ち。全件中は 11.5 秒、単独は約 0.8 秒)。
  - 11-12〜13: `app::collection_navigation::tests::now_playing_collection_eof_terminal_errors_and_cancellations_respect_request_owner` (2 回)、`app::folder_scan::section1375_scan_perf_tests::section1375_large_physical_scan_10k_100k` (600 秒で時間切れ、単独 110 秒)、`ui_fullscreen::tests::real_book_strip_press_previews_one_page_over_wide_an…`。
  - 11-14: `ui_fullscreen::continuous_quality_tests::section1674_paged_continuous_round_trip_refreshes_pdf_geometry_and_visible_quality` (1 回だけ。単独 9 件は全成功)。同日の `page_turn` と `wheel_frame_tests` の 21 件は、実機のキー状態を読む問題で (g) により解消。
  - 11-16: `ui_crop::tests::export_crop_and_sns_split_numeric_escape_runs_fullscreen_handler_before_panels` (再描画の要求元は `src/ui_fullscreen.rs` の 1 か所)、`ui_fullscreen::crop_order_tests::crop_z_aim_frame_and_dim_paint_after_aim_overlay_once` (Z の照準 (長押し) の判定が実時間に依存している見込み、未確定)。
  - 方針: 上限を延ばして隠さず、テストが待つ対象を決定的にする (別スレッドの完了を明示的に待つ・テスト内で同期実行する)。原因が分かるまでは、全件で落ちたテストを単独で流し直して切り分ける。
- (i) **未対応 (2026-11-30、v5.10.0 の取り込み後の全件で発見)**: 負荷で 1 回だけ落ち、単独では通ったテスト 2 件。製品のコードではなく、テストの待ちの前提の問題と見ている (未調査)。
  - 11-29: `video::tests::real_decoder_eof_partial_tail_drains_during_quiet_before_loop_seek` (10-15 からある動画の EOF のテスト) が既定の本体 lib 全件で失敗。test-script 版の全件と、単独の 5 回連続はすべて成功 (統括が確認)。
  - 11-30: `auto_aspect_cache::tests::collection_cache_clear_orders_get_and_rejects_old_epoch` が master fbfac96a5 の既定の本体 lib 全件で `src/auto_aspect_cache.rs:686` の unwrap で失敗 (`get_bounded` の 1 秒の待ちが負荷で切れたと見ている)。test-script 版の全件と、単独の 5 回連続はすべて成功 (統括が確認)。
  - 12-01: 同じ `video::tests::real_decoder_eof_partial_tail_drains_during_quiet_before_loop_seek` が、v5.10.0 のリリース前の test-script 版の lib 全件 (master ac23cec6a、22,504 件中この 1 件だけ) で `src/video/mod.rs:15868` の `(processed - 0.010).abs() < 1.0 / f64::from(RATE)` (EOF の時点で処理済みの尾が 10 ms ちょうど) に失敗。同じ構成で単独に 10 回流して 10 回とも成功 (統括)。実時間で尾の長さを測るテストで、負荷のもとでは尾の一部が先に処理されると見ている (推定)。
  - 方針は (h) と同じ。待ちの上限を延ばして隠さず、テストが何を待っているかを見直す。

### 1.809 UI 全般のマウス移動に伴う GPU 負荷を減らせるか確認する — 5ch >>805・810 (2026-11-18)

- 状態: **v5.4.0 は見送り・別 worktree で作業を継続 (利用者 2026-11-19: 「キーカスタマイズだけ直っていれば利用上は問題なさそう」)**。以前の状態: **ヘッドレス計測済み (2026-11-19)、削る変更は未実装・採否の判断待ち**。以前の経緯: 返答待ちを解除・調査は未着手、不具合かは未確定だった。[>>806](https://egg.5ch.io/test/read.cgi/software/1782419551/806) で操作への影響を確認し、[>>810](https://egg.5ch.io/test/read.cgi/software/1782419551/810) で回答が得られたため、保留から通常バックログへ移す。実装の採否・収録版は未定。操作カスタマイズの CPU 改善 (§1.808・§1.811) とは分けて追跡する。
- 報告者の観測: 操作しづらさがあるのは操作カスタマイズのコマンド一覧・キーボードで、スクロールやホバー時。環境設定の左リストでは体感上の重さはない。ただし RTX 4070 で左リスト上を上下に動かすと GPU 使用率が 2 割台で推移し、ツールバー・メニューバーなど操作可能な UI の多くでも上昇する。一方、操作カスタマイズのキーボード上では 1〜4% 程度だった。左リスト固有の障害や、使用率が無制限に増え続ける報告とは扱わない。
- 開発者の観測: 手元でもマウス移動による GPU 使用率の上昇を確認したが、環境設定左リストの操作の重さは感じていない。既存のヘッドレス計測は左リストの CPU 処理と再描画要求を見たもので、実機の GPU 処理時間や、CPU / GPU の負荷の出方が異なる理由を実証したものではない。
- 方針・対外回答: 一定の再描画負荷は想定内としたうえで、**再描画まわりで負荷を減らせる部分がないか確認する**と返信済み (2026-11-18、利用者申告)。報告された使用率の大きさまで正常と断定せず、同じ操作への影響を再質問しない。
- 調査: 同じ画面・表示条件でマウス移動中と静止中の再描画頻度と GPU の仕事量を開発側で比較し、重複した描画や不要な更新など削減できる処理を確認する。CPU が軽いほど描画頻度が上がって GPU が目立つという説明は仮説のまま扱う。操作性を落とす一律の再描画間引きやフレームレート制限は、この報告だけを根拠に導入しない。優先度: P3。
- 計測 (2026-11-19、ヘッドレスの近似場面、`perf-811-command-overview` ブランチ。詳細と限界は [hover-809-gpu-work-measurement.md](hover-809-gpu-work-measurement.md)): マウス移動中は全フレームで即時の描き直しが求められ、窓全体を描き直す。環境設定の左一覧・メニュー・ツールバーの上では移動中のフレームの 87〜99%、サムネイル一覧の上では 100% が前のフレームと描画内容まで同じ。キーボード図の上ではほぼ毎フレーム変わる (同じは 4〜12%)。メイン PC の RTX 4090 で render pass は 1 フレーム 0.05〜0.27 ms、240 Hz の移動中で 1 秒あたり 13〜51 ms。present・DWM は測っていない。報告者の 4070 の使用率との因果は未確認。
- 削れる候補 (未実装): 描画内容が前と完全に同じで、テクスチャ更新・paint callback・screenshot・窓の大きさや surface の変化が無いフレームは、render と present を省く。比較の基準は、その viewport / surface に最後に正常に present した絵 (UI を回しても paint しない経路があるため)。CPU 処理・入力の応答・描き直しの要求は変えないので、間引きではない。環境設定の左一覧・メニュー・ツールバー・サムネイル一覧の場面で、render pass の GPU 時間を 87〜100% 減らせる見込み (代表フレームの中央値によるモデル上の見積もり。キーボード図では 4〜15%)。ただし vendor の eframe / egui-wgpu の paint・present と複数 viewport の経路を変えるので、detached リワークのルールの手続きと実装前の独立レビューが要る。実機の効果は、実装した版の修正前後比較でしか確かめられない。採否は利用者の判断待ち。

### 1.799 既存の「1 ページずらし」がコレクションの最上位で、ずらした意味どおりに着地しない可能性 (2026-11-16)

- 状態: **閉じた (2026-12-05、利用者判断: 今のまま。前提の誤りのため不具合ではない)**。以前の状態: 未着手・コード読みのみ・未確認 (実機での観測は無い)。§1.796 の設計レビュー (独立レビュー担当 GPT-6.1 Sol / xhigh のコード読み) で見つかった。
- 確認 2026-12-05 (担当: 確認セッション、master 1afeb7ba7 のコード読みと、書いた場合はテストの実行。製品の実行時の観測なし): 分類 (a) コードで原因確定 + (d) 相談。`queue_spread_shift_action` がずらしを確定して Target(new_idx) を出し、`handle_fs_navigation` がコレクション最上位では ±1 の表示単位送りへ変換する。起点の相方はずらす前に描いた組から取るので (`resolve_visible_spread_pair`)、actor は前方を max(primary, partner)+1 から探し、1 ページ行き過ぎる (推論)。多くは同じ組が出るだけだが、末尾では境界表示で前の組へ戻って見え、次が横長なら 1 ページ飛ばす。演出中に保留されたずらしは直接着地するので経路で結果が違う。案 1: ずらしを型付きの意図で運び最上位でも直接着地 (`handle_fs_navigation` は detached の最上位も通るので凍結の決まりの 2 者合意が要る)。案 2: 最上位では受け付けない (§1.796 と同じ、退行)。
- 見立て (コード): 既存の `queue_spread_shift_action` は見開き調整を設定してから `FsPageNav::Target(new_idx)` で送る。コレクションの最上位では、`handle_fs_navigation` (src/ui_fullscreen.rs、`start_collection_manual_display_unit_navigation` の分岐) がこの `Target` を「次の表示単位へ進む」コレクション専用の送りへ乗り換えるため、`[1,2]` から 1 ページずらすと、ずらした組 `[2,3]` ではなく先の組へ進む可能性がある。
- 次に調べること: コレクションの最上位で見開きを表示し、Ctrl+→ (既定) で 1 ページずらしたときの着地を、テストまたはサブ PC で確かめる。§1.796 の新しい操作はコレクションの最上位では受け付けない設計なので、この項目とは独立。
- 判断 2026-12-05 (利用者、統括経由): **今のまま閉じる**。最上位でずらせない今の挙動 (警告) を残し、ブランチ fix-799-spread-shift-intent は取り込まない。先に選んだ「最上位でもずらして着地・演出も出す」(案 1) は、下の誤った前提の上での判断だったので無効とする。`Realigned` の型の整理なども残さない。必要になったら別項目で起票する。
- 前提の誤り (2026-12-05、実装担当の再調査と設計担当のコード読み。製品の実行時の観測なし): コレクションの最上位の一覧は `ProjectionRecipe::ExtractedResult(ExtractedSurface::Collection)` で登録され (`src/app/collection_grid.rs` の `install_collection_grid_items_with_thumbnail_sources`、8c0bf79a6 から)、`queue_spread_shift_action` (`src/ui_fullscreen.rs`) は `pairing_edit_availability` が `ExtractedResult` のとき `admit_pairing_action` で Nudge を拒否し、警告を出して戻る。このため上の見立ての `handle_fs_navigation` の ±1 送りへの乗り換えには届かない。マニュアル (`htdocs/mimageviewer/manual/fullscreen.html`) にも「コレクションの最上位では使えません」とある (§1.796、v5.3.0 から)。設計書 r6 は「最上位では受け付けない案はリリース済みの操作の退行」として退けていたが、この前提も誤り。経緯と失敗 15 件の分類はブランチの docs/spread-shift-intent-799-plan.md (未取り込み) にある。
- 規模 / 優先度: 調査次第 / P3。

### 1.784 音声 decoder の pkt_timebase と encoder delay / pre-skip の PTS — コード調査 (2026-11-14)

`decoder.rs` の音声 decoder は `pkt_timebase` を設定していないため、MP3 や Ogg Opus の
skip sample / pre-skip が適用された音声サンプルと frame PTS の関係を別途確認する。
[動画の時刻原点の設計](video-timeline-origin-plan.md) §8 の対象外項目であり、同修正では
これらの形式の O_eff=0 と従来の音声時刻を維持する。`pkt_timebase` を設定する際は
先頭の可聴サンプル・seek 後の trim・EOF drain・Remote と範囲デコードを回帰検証する。

### 1.798 upscale の分割で key の packet 順と表示順の frame 番号を区別する (2026-11-15)

- 状態: **§1.984 に含めて修正 (2026-12-04、v5.13.0 予定)**。upscale は seek をやめ、先頭から通しで復号して出力だけを
  分ける方式になったので、key の番号付け自体が無くなった。以前の状態: 未着手・コード上の問題候補。`KeyframePoint.frame` は key の packet 順の番号だが、
  `src/video/upscale/job.rs` の分割復号は表示順の frame 番号として扱っている。
  open GOP の映像では境界の frame がずれ得る。レビュー担当の独立 headless probe では
  MPEG-2 TS の2個目の key が packet 順13番・表示順15番だった。
- §1.785 の seek 着地とは別の番号付けの問題で、seek を確認付きに差し替えても直らない。
  そのため今回の修正では upscale の seek・分割を変更していない。
- 次の調査では索引作成・manifest・各分割の decoder 出力の番号の所有を整理し、open GOP / B frame の
  境界で重複・欠落がないことを、先頭からの全復号の表示順と比較する。
  根拠と範囲は [seek 設計 §3.2](mpeg-keyframe-seek-plan.md#32-置き換える呼び出し-全部)。

### 1.781 msedgewebview2.exe の「アプリケーション エラー」(例外 0x80000003) のダイアログがまた出る — 利用者の観測 (2026-11-14)

- 状態: **v5.5.0 の目標に入れる (利用者 2026-11-19、進み具合を見て調整。公開の目処は 11-21 土〜11-23 月・祝の夜)**。以前の状態: **未着手・調査から。急がない (利用者「すぐに直さなくても大丈夫、バックログに積んで今後改善したい」)**。
- 観測 (利用者、2026-11-14 の画面写真): 「msedgewebview2.exe - アプリケーション エラー。例外 unknown software exception (0x80000003) がアプリケーションの 0x00007FF72696D384 で発生しました」。どの操作の最中・どのプログラムの WebView2 かは分かっていない。
- 記録 (統括が読み取りで確認): Application ログには 2026-11-13 20:16 に同じ例外の msedgewebview2.exe (157.0.4341.46、オフセット 0x14d30c) の記録が 1 件あり、WER の ReportArchive にも同じ 1 件がある (親プロセスの記録は無い)。11-14 の分は、確認した時点 (12:09) ではまだ記録が無く、落ちたプロセスも残っていなかった。そのとき動いていた WebView2 のブラウザは、Windows の検索・LINE・mIV Sound (`mimageviewer-vst3-host.exe`、`%APPDATA%\mimageviewer\effetune\webview`) の 3 つだけ。
- 既知の原因 (前例): WebView2 のコントローラを閉じきらずにホストが終わると、残ったブラウザが 0x80000003 で落ちてダイアログが出る ([派生版計画](effetune-fork-plan.md) §5、2026-10-24 にテストで発生)。mIV Sound のホストは「閉じて、その保存領域のブラウザの終了を待つ」形に直してある。このほか WebView2 を使うのは EPUB→PDF 変換の worker (`mimageviewer-epub-pdf.exe`) と、テスト (miv-sound の ctest、lib 全件の WebView2 を使うテスト) で、11-13〜14 は複数のセッションがこれらのテストを並行で回していた。
- 次にすること: どのプログラムの WebView2 かを特定する。次に出たときに、ダイアログを閉じる前に、落ちたプロセスの親とコマンドライン (`--user-data-dir`) を読めるようにする (例: WER の LocalDumps を msedgewebview2.exe に設定して、ダンプからコマンドラインを読む)。mIV 側 (mIV Sound のホスト・EPUB worker) とテストの終了経路で、閉じきらずに終わる道が残っていないかをコードで洗う。利用者に追加の作業を頼むのは、開発側の手がかりで絞れなかった場合だけ。
- 調査 (2026-11-20、bugs476 担当。読み取りとコードの照合だけ。製品は起動していない):
  - 記録: Application ログ (id 1000) の msedgewebview2.exe 0x80000003 は 11-01 以降 2 件。11-13 20:16 (既知) と、**11-19 02:11:45 の新しい 1 件** (157.0.4341.60、障害モジュール msedge.dll、オフセット 0x393ec00、PID 0xE8F0)。WER の Report.wer に親・コマンドラインは無い。11-14 に利用者が見たダイアログの分は、今も記録が無い。
  - 11-19 02:11 の時点: perf ログでは、00:49 起動の mIV (pid 98624) の最後の記録が 01:18、次の起動は 08:48。native-exception.log にこの間の異常終了の記録は無い。本体 lib 全件の実行記録もこの時刻には無い。**どのプログラムの WebView2 かは、既存の記録からは特定できなかった。**
  - コード上の「WebView2 を閉じきらずに host が終わる」経路 (前例では host の強制終了でダイアログが出た、派生版計画 §16.1):
    1. `DspBridge::disable_with_reason` / `remove_plugin` (`src/video/dsp/mod.rs`) は `shutdown_async()` (Shutdown を送るだけ) の直後に slot の `Arc<Bridge>` を落とし、最後の参照なら `Bridge::drop` (`src/video/dsp/bridge.rs`) がすぐ `child.kill()` する。呼ばれるのは mIV Sound / VST の無効化、`EffetuneController::fail`、`DspBridge::drop` (通常の終了も含む)。host がプラグインを解放する前に kill し得る。
    2. host の親監視 (`crates/vst3-host/src/main.cpp` `start_parent_watchdog`) は、親 (mIV・host を起こしたテスト) が消えると `ExitProcess(0)` で終わり、プラグインを解放しない。mIV の異常終了や、nextest がテストを打ち切ったときに通る。
    3. 終了 fence の期限切れの `terminate_host_now` (まれ)。
    4. EPUB worker (`crates/epub-pdf-worker/src/webview.rs`) は `Close()` を呼ぶが browser の終了は待たない。worker は KILL_ON_JOB_CLOSE の Job の中なので、強制終了でもダイアログにはならない見込み (未確認)。
  - 1 が通常の終了のたびに負けているなら、ダイアログはもっと多く出るはず。実際は 11-01 以降 2 件なので、1 が主因とは言えない。
- **実装済み (診断のみ、挙動は不変、2026-11-20)**: `Bridge::drop` の kill 直前 (host の生存確認が `Ok(None)` の場合、または確認失敗時) と `terminate_now` の `TerminateProcess` 直前に、`crate::logger::log` で1行を記録する。既に終了した host の Drop と偽 host (`child: None`) は記録しない。kill / TerminateProcess の順序・回数・既存の待機は変えない。
  - 行の例: `[VST3] host forced termination reason=drop_after_shutdown host_pid=1234 environment=miv_sound shutdown_elapsed_ms=27 webview2=[5678<-1234,5679<-5678]`。
  - `reason` は enum による `drop_after_shutdown` / `drop_without_shutdown` / `exit_fence_expired`。`environment` は起動時の `miv_sound` / `user_vst`。`shutdown_elapsed_ms` は最初に送信・flush が成功した Shutdown からの経過 ms (送信成功の記録がなければ `none`)。
  - `webview2` は終了直前の単一 ToolHelp snapshot から得た msedgewebview2.exe の PID と親 PID (`子<-親`)。host の直接の子と孫の2世代を対象とし、ゼロ件は `[]`。取得失敗は `webview2=unavailable(snapshot: <error>)` / `unavailable(process_inventory: <error>)`、Drop の生存確認失敗は同じ行の `try_wait=unavailable(<error>)` に記録し、いずれも終了処理を続ける。
  - 次の Application ログ (id 1000) の「障害が発生したプロセス ID」を、発生時刻とこの行の `webview2=[...]` の子 PID に照合する。Application ログが16進なら10進へ変換する (例: `0x162E` = `5678`)。snapshot 時点の親子関係の観測であり、単独でクラッシュ原因を断定しない。
  - 整形・子孫抽出の純粋関数に単体テストを追加 (`video::dsp::bridge::forced_termination::tests` の 6 件)。実装担当 (Codex) は利用者の 2026-11-20 の決まりどおりコンパイル・テストをせず、設計担当が run-heavy で流した: `cargo nextest run -p mimageviewer --lib -E 'test(/forced_termination|webview2_descendants|video::dsp::/)'` **43 件成功**、本体 lib 全件 **19,023 件成功・0 失敗 (slow 5)・88 skip、1,634.6 秒**。
  - 独立レビュー (gpt-6.1-sol / xhigh、2026-11-20、コード読解のみ): **ACCEPT**、指摘なし。注記: ToolHelp の全プロセス列挙は同期で、所要時間の上限はない (実測なし)。強制終了の時点だけで走る。
- 残る診断案 (今回の実装対象外): EPUB worker は WebView2 の browser の PID (`BrowserProcessId`) を変換の記録に残す。これで絞れなかったときだけ、利用者に WER の LocalDumps (msedgewebview2.exe、管理者の設定) を相談する。
- 関連: テストや試作で WebView2 を作るときは閉じてから終了を待つ方針 (派生版計画 §5)、§1.755。規模 / 優先度: 調査から / P3。

### 1.774 ★固定中に検索を開くと、固定時の一覧が持ち主のないまま残る — サブ PC の確認から (2026-11-12)

- 状態: **未着手・次の版以降。出荷済みの見え方が変わるので、着手前に利用者と相談する**。
- 観測 (サブ PC 担当、依頼 43): ★固定の一覧 (2 件) から「アイテム検索で探す」を選ぶと、一覧は 2 件のまま、★固定の「(2)」が消え、アドレス欄は固定時の検索の文字のまま。ソートを変えると今のフォルダを読み直し、検索結果から開いたフォルダとしてパンくずが出る。Ctrl+G・Ctrl+R とも同じ。
- 原因 (§1.690 の担当セッションがコードで判断): 検索を開く処理が★固定を終わらせて戻り先を検索へ渡すが、一覧は読み直さずアドレス欄も書き直さない。★固定中に Ctrl+G・Ctrl+R・Ctrl+F・Ctrl+S で検索を開くどの入口でも同じで、v5.1.0 から変わっていない関数による。
- 直し方の候補: 検索を開いた時点で、★固定を閉じたときと同じく元のフォルダへ戻す。設計レビューが要る。
- 関連: §1.690、[名前で検索の設計](search-from-item-plan.md)。規模 / 優先度: 設計時に見積もる / P3。

### 1.790 止めた窓をキーボードやスナップの一覧で最大化・配置しても再開しない — 独立レビューの指摘 (2026-11-15、§1.767 第 2 段)

- 状態: 未着手。利用者の判断 (2026-11-15、統括経由) で §1.767 第 2 段の対象外にし、別の項目として後で扱う。実機では未観測で、ソースの照合と公開仕様による。
- 内容: 止めた窓 (複数ウィンドウの前の窓、止まったメディアウィンドウ) を、マウスやタッチでボタンを押さずに最大化・配置すると、窓は動くが再開しない。対象は Alt+Space のメニューからの最大化、Win+↑、Win+Z (またはボタンの上に出るスナップの一覧) からの配置の選択。あわせて、止めた窓を最小化ボタンで最小化した後に、タスクバーから戻したときも止めたままになる (利用者の判断 2026-11-15、統括経由: 止めた窓の最小化ボタンは最小化だけで再開しない。タスクバーから戻したときの扱いはこの項目で一緒に決める)。再開の入口が、マウス・タッチの押下で始まる操作だけにあるため。§1.767 第 2 段より前からある。
- 先に決めること: キーボードで止めた窓を操作できる状態そのもの (Alt+Tab で止めた窓を前に出したとき、再開するか) の扱い。利用者の決定 (案 1、2026-11-15) が挙げた再開の操作は、マウス・タッチの操作だけ。
- 直し方の方向: 上を利用者と決めてから、OS のコマンド (WM_SYSCOMMAND) やウィンドウの配置の変化を、どの所有者が再開の入口として扱うかを設計する。§1.767 第 2 段の caption button の確定 (一致する WM_SYSCOMMAND を唯一の確定点にする) と揃える。記録はブランチ `feat-767-stage2` の docs/depth-parallax-realmachine50-investigation.md §5.11 「既知の残り」。
- 関連: §1.767 第 2 段。規模 / 優先度: Small〜Medium / P3。

### 1.788 ページ一覧などの raw click の判定が、1 frame の中の別の操作の位置を使い得る — 独立レビューの指摘 (2026-11-15、§1.767 第 2 段)

- 状態: **保留 (2026-12-05、利用者判断: v5.14.0 の公開後に設計し直す)**。ブランチ fix-788-release-point-click (worktree G:\home\mimageviewer-triagefix19) は取り込まずに残す。以前の状態: 未着手。§1.767 第 2 段の 3 回目の独立レビュー (Sol xhigh) で見つかった既存の問題。実機では未観測で、ソースの照合による。
- 確認 2026-12-05 (担当: 確認セッション、master 8ffa6df92 のコード読み (調査担当のサブエージェント)。テスト・製品の実行での観測なし): 分類 (a) + (d) detached 凍結。「この frame にクリックがあったか」(`button_clicked`、frame 全体の bool) と frame の最後の `interact_pos` を組み合わせる形なので、同じ batch に Up(H) → Move(T) が入ると H のクリックが T に当たり、逆にクリックが落ちる。§1.767 (81406ab92) は egui にクリックの解放点の API を足してシークバーだけ直した。残る箇所: `ui_page_overview.rs` の `primary_click_in_drawn_rect` (戻る・列数・↑↓・セル選択・溝のスクロール)、ページ一覧の ×、補正パネルのブックマーク行、フォルダペインの右クリック貼り付けメニュー (外側のクリックで閉じる判定も同型)。ページ一覧は detached 窓 (active / passive) でも同じ描画関数を通るので、直すには凍結の決まりの手続きが要る。直し方はクリックの解放点ごとに判定する helper を共用する形で、通常のクリックの見え方は変わらない。
- 内容: frame 全体の `button_clicked` / `primary_clicked` / `any_click` と、frame の最後の `interact_pos` での hit-test を組み合わせている箇所がある。`src/ui_page_overview.rs` の `primary_click_in_drawn_rect` (ページ選択・戻る・列数)、`src/ui_fullscreen/page_overview.rs` の `draw_page_overview_window_close` (×)、vendor egui の `Response::clicked_elsewhere`・`container_clicked`・`container_secondary_clicked`。1 つの入力 batch の中で、H を離す → 別の位置で押す → 窓の外で離す → T へ戻る、が起きると、H のクリックの資格が T のページ選択や × に流用される。位置ありの release でも同じ形 (同じ batch の中で Up(H) → Down → Up(Y)) になる。
- 起き得る条件: UI スレッドが長く止まり、その間の入力が 1 batch にまとまったとき。
- 直し方の方向: クリックの資格と、そのクリック自身の解放点での hit-test を結び付ける。batch 全体の取消にはしない。実 `egui_winit::State` から通す回帰を足す。詳細はブランチ `feat-767-stage2` の docs/positionless-release-consumer-audit.md 「既知の残り」。
- 経緯 2026-12-05 (担当: 確認セッション。コード読みとテスト、製品の実行時の観測なし): raw click を各クリックの解放点で判定し、popup のトグルボタン (動画 HUD の速度ボタンなど) へのクリックを外側で閉じる判定から除くため、`src/ui_helpers.rs` の helper が押下の所有 (前の pass の `pointer_button_targets()` の owner) を Held(Button / Other) として自前で追う形で実装した (vendor/egui は不変)。独立レビュー (Sol xhigh) の r2〜r5 で、毎回 helper の所有と egui のクリックの資格が食い違う別の入力の列が見つかった: r2 現在の rect での再判定、r3 secondary 始点の集約捕捉を primary が引き継ぐ、r4 移動で資格を失った primary が別ボタンの押下で復活する、r5 集約 owner の不一致を資格の失効として扱い、隣り合うボタンの間の 5px の移動で pass のまとめ方だけで開く / 開かないが変わる (r5 で構造への合意が DISAGREE)。いずれもレビュー担当のソース照合で、実行の観測なし。
- Astra の結論 (2026-12-05、gpt-6-astra / medium の追加確認): helper に条件を足し続ける方式は入力判定の実質的な複製になるので勧めない。「同じ pass でトグルが成立したら外側判定をしない」案は状態が最小だが、承認済みの「外側で押してボタンへ動いただけでは開かない」を撤回し、同じ pass の別の外側クリックも無視する。推奨は、押下の所有とクリックの資格 (移動・時間の超過、取消、終端による不可逆の失効) を 1 つの gesture として vendor/egui の producer で一元管理し、解放ごとに公開する形。原文は確認セッションの scratchpad (codex-astra788.txt)。
- agy の意見 (2026-12-05、gemini-4-neon-high、読み取り専用。Astra の結論は伏せて、課題・r2〜r5・ブランチ 93e42035d のコードだけを渡した。コード読みで、実行の観測なし): 結論は Astra と同じ方向。
  - 今の方式は塞ぎ切れない。helper は押下の帰属 (`pointer_button_targets`)・ボタン間で共有のクリックの資格 (`button_edges().click`)・集約 owner という 3 つの信号を合成している。r4 の対策 `retain_egui_owner` (`src/ui_helpers.rs:133`) は pass 末尾の判定を持ち込むことになり、r5 の原因になった。
  - egui の `PointerState` は押下の位置・時刻・「動きすぎ」の印をボタン間で 1 つしか持たない (`vendor/egui/src/input_state/mod.rs:1117-1125`、統括がコードで確認)。
  - 推奨 案 A: vendor/egui がボタンごとの押下の位置・時刻・移動超過を持ち、集約に混ざらない押下判定と結んだ読み取り専用の記録を解放ごとに出す。`PopupButtonCapture` は廃止する。
  - 比べた案 B: 集約 clicked が消費した解放の ID だけ公開する。差分は小さいが、外で押してボタンへ動いたときに開いてしまう。
  - 比べた案 C: vendor を変えず、解放点だけで判定する。状態は増えないが、ボタン端の 2px の許容がなくなる。Astra に無かった案。
  - 状態を減らす手 (1 pass の 2 個目以降の解放を捨てる) は効かない。r3〜r5 はどれも 1 pass に解放 1 つの列だから。
  - 最初の回帰 3 本の案: (1) 端から隣のボタン上へ 5px 動かす列を、1 pass と 2 pass に分けて同じ結果になる。(2) 別ボタンの資格を借りない・失効を復活させない (r3・r4 の列)。(3) [Down(外), Up(外), Move(ボタン)] では開かない。[ボタン内で押し 1px 外で離す, Down(外), Up(外)] は開いた後の 2 個目で閉じる。
  - 原文は統括の scratchpad (agy788-out.json、消えることがある)。
- 次: v5.14.0 の公開後に、vendor/egui で押下の所有とクリックの資格を一元化する形で設計からやり直す (設計書の独立レビューから。vendor の変更なので本体 lib 全件の対象)。今のブランチの設計書 docs/release-point-click-788-plan.md と r2〜r5 の入力の列は、回帰テストの材料として使う。
- 関連: §1.767 第 2 段 (位置なしの release、81406ab92)。規模 / 優先度: Small〜Medium / P3。

### 1.743 検索の合成 catalog で、ZIP 内画像・PDF ページの行が書庫をまたいで再利用され得る (2026-11-09)

- 状態: **未着手・未確認 (コード読みだけ)**。§1.741 の独立設計レビュー (r2 指摘 5・r3 指摘 6) で判明。
- 確認 2026-12-05 (担当: 確認セッション、master 8ffa6df92 のコード読み (調査担当のサブエージェント)。テスト・製品の実行での観測なし): 分類 (b) 今のコードでは起きない。ZIP 内画像・PDF ページのキーは書庫を含まないが、行はキー + mtime + size が一致したときだけ使われる。検索で (0,0) 署名の ZipImage を作る唯一の経路 `build_drilled_zip_items_with_recipe` (`global_search_ui.rs`) は ZIP 内 entry のヒットからしか作られず、ingest は zip_entry を書かない (`ingest_worker.rs`、設計書 `search-container-item-redesign.md` も到達しないと記載)。INDEX_VERSION 12 より古い索引は作り直すので、旧索引の経路も無い。将来 ZIP 内 entry を索引に入れるときは、`use_full_path_keys` のとき書庫を含むキーにする。別件の候補 (推測): ブックマーク一覧の署名の mtime は作成時刻なので、同じ size で書庫を差し替えると古いサムネイルが残り得る。
- 疑い: 検索の一覧の `ZipImage` (entry 名)・`PdfPage` (ページ番号)・`ZipDir` (prefix) の要求キーは書庫を含まず (`src/app.rs` の `make_load_request_with_visibility`)、検索の ZIP 内の行は署名が `(0,0)` のことがある (`src/global_search_ui.rs` 1535 行付近)。別の書庫の同名 `cover.png` が同じキー・同じ署名になり、`__search_results__` の行を取り違え得る。今の通常の索引には ZIP 内のヒットが無い (同 1292 行付近) ので、旧索引・古い索引の経路に限られる見込み。§1.741 の実装で Ctrl+G / Ctrl+R の行がいつも `__search_results__` に入るようになると、開始元ごとに分かれていた行が 1 つの DB で再利用され得る。
- 次の一手: 今の索引・旧索引で ZIP 内のヒットが出る経路を棚卸しし、出るならキーに書庫の identity を含める (§1.741 とは別の変更)。規模 / 優先度: 調査次第 / P3。

### 1.739 Terminal から取り出した Direct 帰路が、同じ窓で後から開いた reader を置き換える (2026-11-08、§1.676 調査で確認)

- 状態: **未着手・master 既存の別件。§1.675／§1.676 の対象外**。S1 実装レビュー R2 で同型の寿命問題を調査し、ZipListReturn だけを修正した。Direct への横展開は未実施。調査記録は[内部本計画 §9](archive-inner-book-open-return-plan.md)。実機確認は未実施。
- 現状: ZIP の root ページを直接読む → Terminal close で teardown → 親フォルダへの Direct nav を take → 同じ context でページを再 open → 古い Direct を配送すると、後発 reader の items が置き換わる。現在の `src/app/close_return.rs:404`（`take_close_return_navigation`）は Terminal の Navigation から nav を返す際に origin を保持しない。`src/app.rs:71865` の reader 受理で呼ぶ `retire_zip_close_return_for_reader_acceptance`（`src/app/close_return.rs:80`）は ZipListReturn 専用で、`src/app.rs:24952` の Direct consumer も reader の受付寿命を照合せず load を始める。
- 方針: 同じ context に新しい reader が受理されたら、その context の旧 close return を終了させる所有規則を Direct の take／配送まで設計する。consumer に `fullscreen_idx` の有無を見るガードや並列 pending を追加して済ませない。別 context の reader や専用帰路を終了しないことを先に整理する。§1.676 で採択した ZipListReturn の修正を勝手に他 variant へ広げず、独立した設計・レビューで扱う。
- 検証: Terminal take → 同じ窓でキーボード／ページセルのダブルクリックによる再 open → 旧 Direct 配送を handler-level で再現し、後発 reader の items・fullscreen_idx・zip_nav が不変で、何も install されないことを確認する。別 context の session・runtime・viewport も不変とする。今回の起票では製品コード・既存テストを変更しない。

### 1.738 検索前の場所がない Everything 結果から書庫内へ入ると、階層だけが進んで一覧が変わらない (2026-11-08、§1.675 調査で確認)

- 状態: **未着手・master 既存の別件。§1.675／§1.676 の対象外**。master `bec01bf11` の「ページを表示」OFF の既存経路でも成立することをソースと headless 調査で確認した。報告者の実機再現とは区別する。調査記録は[内部本計画 §9](archive-inner-book-open-return-plan.md)。
- 確認 2026-12-05 (担当: 確認セッション、master 1afeb7ba7 のコード読みと、書いた場合はテストの実行。製品の実行時の観測なし): 分類 (a) 原因はコードで確定 + (d) 相談。`zip_nav_show_current_level` (app.rs 43441 行付近) は `folder_nav_current_entry()` が None なら install の前に return するが、呼び出し側が先に zip_nav を書き換えるので階層だけ進む (利用者の入口 `activate_main_zipdir_with_admission` も同じ)。テストで再現: 調査ブランチ triage-1205 (a1b4a8ca6) で ignore を外した `investigation_master_everything_no_origin_zipdir_rows_match_nav` が、nav は A/ に進むのに一覧の行が [A/, B/] のままで落ちる (確認セッションが 2026-12-05 に実行)。設計案 (系譜と履歴の場所を分ける、nav の代入を install の中へ) を独立設計レビュー (Sol / xhigh) に出し REVISE: 方向には同意、ただし採用の副作用 (全画面 DFS の holdover・世代待ちロック、しおり移動の成功返却、★抑制、帰還の teardown) と成功判定を同じ境界へ集めること、Everything の物理子孫 (結果フォルダ → 子の書庫 → 内部) を拒否しない条件にすること、共有 DFS と linked F12 の帰還が detached と共有なので凍結の手続きが要ること。範囲が大きいので今回は実装せず相談。
- 判断 2026-12-05 (利用者、統括経由「おすすめどおり」): **次の版以降に回す**。構造の直しが大きく、detached の凍結の手続きも要るため。設計の方向 (系譜と履歴の場所を分ける、準備と拒否しない確定に分ける) は独立設計レビュー r1 (Sol / xhigh、REVISE) で同意済み。r1 の指摘: 採用の副作用 (全画面 DFS の holdover・世代待ちロック、しおり移動の成功返却、★抑制、帰還の teardown) と成功判定を同じ境界へ集め、表示関数は型付きの採用結果を返す (「境界なので外へ」と「採用拒否」を同じ false にしない) / Everything の物理子孫 (結果フォルダ → 子の書庫 → 内部) を拒否しない条件にし、帰還アンカーと現在の物理位置を分ける / 共有 DFS と linked F12 の帰還が detached と共有なので凍結の手続きが要る。再現テストは調査ブランチ triage-1205 (a1b4a8ca6) の `investigation_master_everything_no_origin_zipdir_rows_match_nav`。
- 現状: 検索前の origin folder を持たない Everything 結果を採用し、そこから開いた書庫の内部 A/B 一覧で A へ入ると、`zip_nav_enter` は先に nav を A へ進めるが、表示は A/B 一覧のままになる。Search の `TopLevelGridView.return_to` に履歴の source entry がなく、`current_top_level_restore_snapshot` → `folder_nav_current_target` → `folder_nav_current_entry` が None を返すため、`zip_nav_show_current_level` が items・世代・address を install する前に return する。
- コード: master `bec01bf11` の `src/app.rs:40520`（enter）、`:40190`／`:40207`〜`:40208`（表示採用の early return）、`:25237`（current entry）、`:26269`（current target）、`:26465`／`:26512`（Search snapshot）。現在の対応箇所は `src/app.rs:40747`、`:40417`／`:40434`〜`:40435`、`:25315`、`:26347`、`:26543`。欠けているのは Search 側の履歴 source entry で、書庫 tree の列挙結果ではない。
- 方針: origin がない検索結果でも、ZIP 階層と表示一覧を同じ採用単位で更新できる所有境界を設計する。見ていない実フォルダを origin として捏造したり、nav だけの症状修正に留めたりしない。検索へ戻る経路と履歴 Back／Forward の意味を確認してから着手する。
- 検証: `src/app/tests/everything_close_return.rs` の `investigation_master_everything_no_origin_zipdir_rows_match_nav` は、望ましい「表示行と nav が一致する」契約を assert し、`#[ignore = "pre-existing master bug: Everything without search origin; separate backlog item"]` として保持している。別件修正時に有効化し、設定 OFF の一覧移動と origin ありの検索帰路を回帰する。今回の起票では製品コードを変更しない。

### 1.736 v5.0.0 を vGPU 付きの Windows Sandbox で起動すると、ゲスト Windows が 0x3B で止まる (2026-11-07)

- 状態: **未着手・原因未特定**。Store 申請前の確認で判明。vGPU なしの Sandbox では正常に起動したので、Store 申請は進めた。
- 観測 (サブ PC 担当、依頼 19、`C:\miv-sandbox\results\v5.0.0-20261107-233449`): 署名済み v5.0.0 setup を Store と同じ引数で入れ (exit 0)、explorer 経由で起動して約 8 秒後に Sandbox が「予期せず終了しました (0x80370106)」。サブ PC の Application ログに WER id 1001 ContainerCrashDump、P1=0x3B、P2=0xC0000005。ダンプファイルは残っていなかった。watch.txt は t=0s の 1 行だけで、mIV の窓が出たかは不明。Sandbox 内の GPU は RTX 4060 Ti (vGPU、ドライバ 10.0.26100.1150)。
- 比較: 2026-10-25 の v4.8.1 は同じ wsb (vGPU=Enable、4096MB) で完走。vGPU=Disable の v5.0.0 は正常 (依頼 19b)。v4.8.1 をいま同じ環境で回す比較はまだしていない (サブ PC の GPU ドライバや Sandbox が 10-25 以降に変わったかも未確認)。
- 見方 (推測): ユーザーモードのアプリ単独でゲストのカーネルは止まらないので、vGPU の準仮想化ドライバ側の不具合を mIV v5 の GPU 初期化 (wgpu Dx12 か、v5 で増えた Vulkan を使う経路の読み込み) が踏んだ可能性がある。実機の利用者環境で同じことが起きる根拠は今のところ無い。
- 次の一手: 同じ vGPU 設定で v4.8.1 と v5.0.0 を並べて回し、環境の変化か v5 の変化かを切り分ける。v5 側なら、起動直後の GPU 初期化の段階 (startup-logs) を見て、どの API 呼び出しの直後で止まるかを特定する。

### 1.758 全画面で同じキーの押下が 1 フレームに 2 回届くと、ページ送りが 1 回分になることがある (2026-11-10)

- 状態: **未調査・観測 1 回**。サブ PC 担当が依頼 30 (§1.754 の PDF 確認、`C:\miv-subpc\results-30\`) の手順外で観測。PDFium の更新とは無関係と見ている (設計担当の推測、未確認)。
- 観測 (サブ PC 担当): `shapes-gradient-alpha.pdf` の 2 ページ目を拡大 (`.` を 3 回) した状態から、画面操作ツールで → を 4 回押すと、新しい版は 5 ページ目、前の版は 6 ページ目で止まった。新しい版のログ (`after-logs/mimageviewer.log` 410 行) では 1 フレームの `[fs-key]` に `ArrowRight:down, ArrowRight:up, ArrowRight:down` が並んでいた。
- 疑い: 同じフレームの 2 回目の押下が数えられていない (egui の `key_pressed` は 1 フレームで真偽 1 つ。`keymap::consume_action_press_count` で回数を数える経路は一部の操作だけ)。ただし拡大中の → はページ内の移動を先に行うことがあるので、回数の違いがその移動から来ている可能性もある。押下が 1 フレームに重なるのは、描画が重いときや入力が速いときで、通常の操作でも起こり得る。
- 次の一手: 全画面のページ送り・拡大中の → の経路が押下回数を数えているかをコードで確かめ、同じフレームに 2 回押す handler-level のテストで再現を見る。数えていなければ、他の操作と同じく回数で処理する。
- 規模 / 優先度: 調査次第 / P3。

### 1.797 sidecar 復元・メタ情報の取り込みの全体 snapshot が、読み取り後の在メモリの更新を古い内容で上書きし得る (2026-11-16)

- 状態: **未着手・未確認 (コード読みだけ。実アプリ・テストでは誰も確かめていない)**。収録版は未定。§1.761 の設計の独立レビュー (Sol xhigh、2026-11-15) で判明した。§1.761 に限らない既存の問題で、リリース済みの版から既にある見込み。
- 疑い (コード): 編集の 7 family (補正・部分補正・消しゴム・隠蔽・注釈・回転・切り取り) の在メモリの owner を、worker が読んだ全体 snapshot で丸ごと置き換える経路が 2 つある。sidecar 復元の `apply_sidecar_restore_global_effects` (`src/app/sidecar_restore.rs` 3012〜3024 行付近) と、メタ情報の取り込みの `replace_metadata_import_page_state_snapshot` (`src/app.rs` 50871 行付近) である。snapshot の型 `ImportPageStateSnapshot` (`src/metadata_transfer.rs` 224 行付近) は、読み取った時点を示す世代 stamp を持たない。そのため、worker が DB を読んだ後、採用までの間に利用者が回転などを変えると、在メモリだけが古い値に戻り得る。DB は利用者の新しい値のままなので、次回起動で正しくなる見込み。
- 次の一手: 再現テスト (snapshot の読み取り → 回転の変更 → snapshot の採用 → owner が古い値になるか) で確かめる。起きるなら、採用の時点で読み取り後の変更をどう扱うかを設計する。§1.761 の設計で分かったことを先に踏まえる。`src/page_edit_write_epoch.rs` の `PAGE_EDIT_WRITES` は、回転の書き込みが参加しておらず、通知が family を区別しない。部分補正は DB への書き込みより前に在メモリを更新する。回転を参加させると、編集 snapshot を使う既存の reader (仮想一覧・検索の準備・本の構成など) の再準備が増える。規模 / 優先度: 調査次第 (Small〜Medium) / P3。

### 1.711 host の Job 化による WebView2 の取り残し防止 (2026-11-05、設計のみ・実装停止)

- **確認した原因**: Bridge の通常 spawn と host 単体 kill は WebView2 を含む子孫を所有しない。KILL_ON_JOB_CLOSE の既存 `job_process` 再利用で、停止生成→Job 割当→再開、Bridge Drop/exit fence/mIV 異常終了時の tree 終了、正常 Shutdown の待ち維持を設計した。
- **停止の理由・判断**: 独立レビュー (GPT-6.1 Sol / xhigh) とコード照合で、別 `--data-dir` の同時起動とユーザー VST の既存共通 UDF を確認した。[Microsoft の仕様](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/user-data-folder) 上、同 UDF の browser は host 間で共有される。先発 Bridge の Job 終了が後発の現役画面まで終了し、後発 Job だけでは共有 browser を回収できない。既存の終了順序・所有との衝突に当たるため、利用者が許可した設計のみの停止を適用し、host/Job の製品コード差分は残さない。
- **残り**: UDF 利用者と process tree の所有を一致させる設計判断。mIV Sound だけへ限定した部分実装、ユーザー VST の保存先変更、正常終了時だけ kill を外す回避策は採らない。[移行設計 §5.2b](effetune-fork-plan.md) に候補設計・衝突経路・再開条件を記録。実 WebView2 による再現試験や Job fixture の成功は主張しない。
- 関連 (§1.755 から移した、2026-11-26): 派生版の lifecycle テストは高負荷で終了時に WebView2 のブラウザプロセスが残り、その終了を待ち続ける (0.15.0-miv.7 でも同じ負荷で再現する既存の問題)。製品で窓を閉じた後に残るかは未調査。

### v5.13.0 で出荷した 5ch 由来の項目と、報告者への案内 (2026-12-04)

v5.13.0 (2026-12-04 公開) で出荷し、本書から外した項目のうち、5ch の要望・報告から来たもの。案内したら行を消す。経緯は git 履歴 (`2ec78cd6c` の本書) と [リリース記録](release-verification-records.md) にある。
- §1.984 動画アップスケールが「セグメント計画不一致」で止まる (>>994): >>977〜988 で既存のオフライン処理と登録の仕方は案内済み。原因の修正 (元動画を先頭から 1 つのデコーダで通す) の出荷の案内は未。この版より前に途中まで処理した動画は最初から処理し直す。
  - 再報告 (新スレ >>16、2026-12-05「最新版でもおきました。前は最後におきて、今回はすぐおきました。」): v5.13.0 では、旧版の途中データが残ったまま倍率・品質を変えて登録し直すと、最初から処理し直さずに処理の開始前に失敗する (コード読みと調査用テスト)。修正 (案 A) を v5.14.0 に入れる (利用者決定 2026-12-05、ブランチ `claude/upscale-drift-984b-c7a9ad`)。報告者の原因がこれかは未確認。調査と返信案は [video-upscale-plan-drift-994.md](video-upscale-plan-drift-994.md) §11。
- §1.985 画像と動画の余白色を別々に設定 / §1.986 シークバー横のページ数の位置 (>>996): 出荷の案内は未。
- §1.944 見開きでも魚眼ズームと傾け (>>934): 利用者が方針を返信済み (2026-11-30、利用者の申告)。出荷の案内は未。
- §1.945 操作のスクリプトから入れ物全体の評価 `s.container.rating` (>>936): 出荷の案内は未。
- §1.873 フォルダのサムネイルに最大 4 枚 (>>882): 出荷の案内は未。
- 出荷済みで外部の報告由来でない項目: §1.978・§1.979・§1.990・§1.994・§1.983・§1.982・§1.981・§1.980・§1.973・§1.972・§1.970・§1.957・§1.952・§1.951 (利用者の要望・報告、サブ PC の確認、開発側の調査・レビューから)。

### v5.7.0 で出荷した 5ch 由来の項目と、報告者への案内 (2026-11-25)

v5.7.0 (2026-11-25 公開) で出荷し、本書から外した項目のうち、5ch の要望から来たもの。案内したら行を消す。経緯は git 履歴 (`82b6c57e1` の本書) にある。
- §1.880 通常時のフォルダのセルの背景色 (>>886): 利用者は「設定を検討する」旨を返信する方針だった (実装・公開時期は約束していない)。返信が済んだかは本書に記録なし。出荷の案内は未。
- §1.874 3D 写真の動きを続けたまま拡大・縮小・回転 (>>882): 収録・着手は約束していなかった。返信の記録なし。出荷の案内は未。
- §1.471 画像のダブルクリックで閲覧を閉じる (>>639・882): 2026-10-28 に >>640 で見送りの理由とマウスボタンへの割り当ての代替を案内済み。>>882 の再要望への返信の記録なし。出荷の案内は未 (「操作カスタマイズ」→「マウスボタン」の「閲覧中の左クリック」で選ぶ)。
- §1.793 ドライブ別の前回の場所を常設タブから開く (>>785・787、>>786 で用途を確認済み): 出荷の案内は未。
- 出荷済みで外部の報告由来でない項目: §1.772・§1.863・§1.867 (§1.827 と同じ原因で v5.6.0 で対処済みと確認して閉じた。棚卸しは §1.887 へ移した)・§1.868・§1.870・§1.876・§1.878・§1.883・§1.884・§1.885 (利用者の要望・報告、サブ PC の確認、開発側の調査から)。

### v5.1.0 で出荷した 5ch・メール由来の項目と、報告者への案内 (2026-11-10)

v5.1.0 (2026-11-10 公開) で出荷し、本書から外した項目のうち、5ch・メールの報告・要望から来たもの。案内したら行を消す。経緯は git 履歴 (`fa614117a` の本書) と [リリース記録](release-verification-records.md) にある。
- §1.741 Everything 検索で作った ZIP・PDF のサムネイルが親フォルダの代表画像に使われない (>>746): 2026-11-09 に利用者が「改善を検討する」と返信済み。出荷の案内は未。
- §1.726 ページ切替後の表示位置を「読み始め」から選べる (>>739): 出荷の案内は未。
- §1.697 フォルダ・書庫・PDF を種類のアイコンで表示する (>>728・730): 出荷の案内は未。
- §1.691 Everything 検索欄で部分選択・切り取りしにくい (>>718、>>722 で報告者が確認すると回答): 出荷の案内は未。
- §1.675 書庫内フォルダ・入れ子書庫にもページの直接表示を適用 (>>694・696): 出荷の案内は未。
- §1.676 書庫内の本を閉じたら選んだ内部一覧へ戻る (>>697): 出荷の案内は未。
- §1.452 本のサムネイルキャッシュを表紙だけにする設定 (>>623・627): 出荷の案内は未。
- §1.731 コレクション経由とレーティング一覧経由でサムネイルキャッシュを消し合う (メール報告、v4.11.0 の利用者): 出荷の案内は未。
- 出荷済みで外部の報告由来でない項目: §1.735・§1.737・§1.750 (利用者の要望・報告)。3D 写真は設計書 [depth-parallax-plan.md](depth-parallax-plan.md) が正本で、本書に節はなかった。

### v5.0.0 で出荷した 5ch 由来の項目と、報告者への案内 (2026-11-07)

v5.0.0 (2026-11-07 公開) で出荷し、本書から外した項目のうち、5ch の報告・要望から来たもの。案内したら行を消す。経緯は git 履歴 (`8d1d1fa78` の本書) と [リリース記録](release-verification-records.md) にある。
- §1.724 非表示になったファイル名と理由の一覧 (>>736・738): 出荷の案内は未。
- §1.721 ★付きの親フォルダへ戻ると評価の絞り込みが一時解除される (>>734): 出荷の案内は未。
- §1.686 外部でフォルダを移動・削除しても左ツリーに古い枝が残る (>>707・710): 出荷の案内は未。
- 出荷済みで外部の報告由来でない項目: §1.681・§1.683・§1.684・§1.693〜§1.696・§1.698〜§1.708・§1.710・§1.712〜§1.717・§1.719・§1.720・§1.722・§1.725・§1.727・§1.729・§1.730 (利用者の要望、v5 受入・サブ PC の確認、開発側の調査から)。

### v4.11.0 で出荷した 5ch・X 由来の項目と、報告者への案内 (2026-11-02)

v4.11.0 (2026-11-02 公開) で出荷し、本書から外した項目のうち、5ch・X の報告・要望から来たもの。案内したら行を消す。経緯は git 履歴 (`6def65e3b` 以前の本書) と [リリース記録](release-verification-records.md) にある。
- §1.668 コレクションのサムネイルを保存・§1.669 本の構成の照合を省く (X @Rottytops): 出荷の案内は未。
- 出荷済みで外部の報告由来でない項目: §1.670 (独立した別ウィンドウを閉じてもメインが変わらない、§1.664 の調査で判明)、§1.673 (マスクを壁にしたバケツ)、§1.674 (連結読みの隣ページの画質)、§1.679 (補正キャンバスの素早いクリック)、§1.680 (一覧の素早いダブルクリック)。

### v4.10.0 で出荷した 5ch 由来の項目と、報告者への案内 (2026-10-30)

v4.10.0 (2026-10-30 公開) で出荷し、本書から外した項目のうち、5ch の報告・要望から来たもの。案内したら行を消す。
- §1.470 キーで段階的に拡大・縮小 (>>639): 返信済み。ただし返信では「+ / − で拡大・縮小」と案内した。出荷した既定は `.` (拡大) / `,` (縮小) / テンキー + −。利用者の判断で日本語配列での位置を理由に変えたので、案内するときに既定キーを書く。
- §1.461 通常フォルダの画像でもページめくり (>>571・>>637): >>638 で「次のリリースで対応」と回答済み。出荷の案内は未。
- §1.456 一覧の名前の文字サイズ・最大行数 (>>629): 出荷の案内は未。
- §1.480 画像フォルダを Enter で開くと自動表示が ON でもページ一覧で止まる (>>649 の調査中に開発側で発見、v4.2.0 から): >>649 の評価フィルタの件は開発側で再現しなかった。報告者へは未返信。

### 直近の 5ch 投稿とバックログの照合 (2026-11-02、>>687〜723)

- >>687 の評価復元、>>691 の実親への移動、>>700 の種類表示は v4.11.0 で出荷し、>>713・714・715 で個別案内済み。>>667 の名前幅は >>712、異常終了時の報告用コピーは >>711 で案内済みのため、上の未案内欄から除いた。v4.10.2 の検索帰路・突然終了対策も >>684・685 で案内済みで、>>688 は短時間の確認では落ちず ZIP 表示も解決したとの報告（恒久的な原因解消の証明とはしない）。
- >>694・696 は §1.675、>>697 は §1.676、>>704 の一覧順移動は §1.682、>>707・710 の左ツリー更新は §1.686 に記録済み。内部 D&D は保留側 §1.464 に経緯を追補し、今回実装採用した扱いにはしない。>>688 の左クリック割り当て・>>695 のバックアップは >>690・699 で現仕様・既存機能を案内したもので、新規対応の確約はない。
- 未記載だった >>717・718 と返信 >>721・722 は §1.688〜1.692 へ分けて追加。>>702・706・719・720 と返信 >>723、他アプリ調査は保留側 §1.687 へ記録した。仕様検討・再現待ちを実装確約と混同せず、各項目の収録版は未定。今回の照合範囲は >>687〜723 で、スレ全体を再監査した主張ではない。

### 1.685 選択済みの項目や、直前と同じ位置のダブルクリックが続けて無視される (v4.10.2 から) — サブPC観測 (2026-11-02)

- 状態: **v4.10.2 からある不具合 (退行ではない)・原因未特定・製品未修正。v5 以降で調査** (2026-11-02、サブ PC での版比較で判断)。headless 検査では再現しなかった (下記)。
- 版比較 (依頼 3、2026-11-02、観測者はサブ PC 担当。記録は `C:\miv-subpc\results-3\`): v4.10.2 と v4.11.0 のポータブル版を、最大化した同じ窓・同じ座標・画面操作ツールの double_click で比べた。「同じ位置のダブルクリックが続けて無視される」動きは **v4.10.2 でも起き、回数は v4.11.0 より多かった**。開かなかった場面は両版とも、対象が既に選択済みの項目か、直前のダブルクリックと同じ位置だった。未選択の項目に初めて同じ位置でダブルクリックした場面は、両版とも毎回開いた。一覧へ Backspace で戻った直後の最初のダブルクリックは、v4.10.2 が 4 回とも開かず、v4.11.0 は 3 回中 2 回開いた。依頼 2 の #12/#14 (inner_B から同じ位置の 002) そのものは、最大化した配置では両版とも再現しなかった (依頼 2 はセル幅約 240、今回は約 361)。両版の data の状態は揃えていない。v4.11.0 の公開は、この比較で退行ではないと判断して進めた (利用者の事前指示「問題なければリリースを進める」による)。
- 次に調べること: 選択済みの項目と、直前のダブルクリックと同じ位置で、押下が対のクリックにならない理由。実マウスで動かさずに続けて押した場合に起きるか (利用者の観測が無い)。画面操作ツールの 2 回のクリックの間隔。
- 観測の出典: 2026-11-02、サブPC担当、v4.11.0署名済みポータブル（`2322f5a2c`と同じソース）、画面操作ツールのdouble_click。ZIPを(530,420)で開き2秒後に同位置の未選択002を開こうとしても選択・openなし。ZIP内のinner_Bから同位置の002も2回失敗し、003を単クリックした後なら成功、(540,430)への10px移動でも成功。PDFを(289,420)で開いた後の選択済みPage 1も失敗。位置が違う全画面復帰後は10/10成功、inner_Aを(290,420)で開いた後の(530,420)の002も成功。クリック間にポインタ移動イベントを出さないツール入力の報告であり、製品へ届いたRawInputの全列・実マウスでの発生は今回採取していない。
- 現行の製品ソースは観測対応commit `2322f5a2c`と無差分（`git diff 2322f5a2c HEAD -- src vendor/egui`）。追加した `src/app/tests/same_position_double_click.rs` は実 `render_grid` → 共通セル／背景ハンドラ → `post_render_main_navigation` → 実folder/ZIP採用 → ページopenを使う。使い捨てPNG/ZIPとAppTestEnvだけを使い、最初の位置合わせ以外の `PointerMoved` は送らない。Folder / ZipFile / ZipDir、選択済み001と未選択002、採用後に空frameを挟まず入力時刻を2秒進める場合と200frame描画する場合、2回目のdouble-clickを4 edge pass / 2 click pass / 1 batchに分ける場合を検査。比較用の初回openは旧版でも一覧へ入れる4 edge passに固定した。初回も1 batchにする追加検査と、選択済み再クリックONで最初のreleaseで開いて残りedgeが破棄される追加検査も残す。
- 前後比較方法: §1.681と同じ一時source置換。`93e7cd7a3`とHEADで異なる既存Rust source9ファイル（`src/`と`vendor/egui/src/context.rs`）をバイト退避し、旧版へ置換、新しいテストmoduleの登録だけ追加。同じ3テストを実行してから9ファイルすべてをバイト一致で復元、HEAD/branch不変・製品ソース無差分を確認。新しい2テストは初回openも同batchにする現行の補完検査。v4.10.2比較は追加しない（直前の基点で同batchの既知差を確認できたため）。手順・復元記録は `target/samepos-compare.py` / `target/samepos-compare-result.json`。

| 同一座標・移動なしのheadless検査（初回openは4 edge pass） | §1.680前 `93e7cd7a3` | 現行 `17808e40d`＋追加テスト |
|---|---|---|
| 一覧入替後のdouble-clickを4 edge passに分割（12条件） | 全成功 | 全成功 |
| 一覧入替後のdouble-clickを2 click passに分割（12条件） | 全成功 | 全成功 |
| 一覧入替後のdouble-click全体を1 batch（12条件） | 最初のFolder/選択済み001/空frameなしでopenせず失敗、そのテスト内の残り条件は未実行 | 全成功 |

- 旧版の失敗は§1.680で確認・修正した「Responseの集約boolから1 batchの2クリックを1回だけ登録する」経路と一致する。**旧版失敗→現行成功であり、今回報告の新しい退行を示す前後差ではない**。旧版は2成功/1失敗、8.54秒、exit101、compile4分35秒（`target/samepos-before.log`）。現行の同じ3テストは3成功・36条件成功、12.12秒（`target/samepos-current-sparse.log`）。初期fixtureのZIP内移動を戻りnav数だけで数えたassertionは、同期一覧入替も数えるよう修正した。これはテスト側の不備で、製品の再現失敗として扱わない。
- 現行の補完検査: 初回も1 batchとする場合、再クリックONで残りedgeを破棄する場合を含め、**5テスト・60条件すべて成功、20.01秒、exit0**（`target/samepos-current-final.log`）。再クリックONの12条件のうち、初期選択と一致するtarget0の6条件が実際の早期open／残り破棄の検査、target1の6条件は最後のreleaseで開く対照。独立Sol/xhighのfixture確認で重大な不備なし。早期openの前提を将来も保つため、この実行後に初回入力前のselected=Some(0) assertionだけを追加し、最終関連nextestの対象に含めた。製品ソースは変更していない。
- コード上で確かめた拒否境界: 共通routerはraw入力とegui判定済みrelease・押下witnessを順序照合し、pressのwidget ID/有効性・前回矩形・描画hit領域を照合してから選択とクリック対へ渡す。`GridPressWitnesses` / `GridPrimaryHitRegions` / 消費印はframe所属で、クリック対はindex/context/時刻を持つ。セル用の「同じ座標を拒否し続け、移動や別セルクリックで解除する」状態・待機時間は確認できなかった。独立Sol/xhighの静的確認も同じ所見。従って別セル単クリック／10px移動で直る理由や、拒否がいつまで続くかを今回の共通routerの診断として断定しない。
- 未検証の別境界: `vendor/egui-winit/src/lib.rs::on_mouse_button_input` は保持pointer位置がNoneならPointerButtonを生成しない。CursorLeftやTouch End/Cancelがその位置を消し、CursorMovedが戻すため、条件付きでは移動まで押下が届かない機構がある。ただしこのbackendは§1.680で変更されておらず、今回の通常folder/ZIP openで位置が消えた証拠もない。**今回の原因と認定しない**。headlessのRawInput注入はこのnative配送を検査しない。
- 次の開発側の切り分け: 観測する同じ試行でnative MouseInput/保持pointer位置、egui RawInput、押下witness/current cell IDと矩形を照合し、「配送前の消失」「press所属拒否」「選択／対の不成立」のどこで止まるかを確定する。今回は製品起動禁止に従い未実施。追加の実機総当たりを報告者へ依頼する段階にはしない。
- 最終検証（Codex担当、`17808e40d`＋本テスト差分、すべて `MSBUILDDISABLENODEREUSE=1`）: `cargo fmt` 実施、`cargo fmt --check` exit0、17.75秒（`target/samepos-fmt.log`）。`cargo check -p mimageviewer --lib --tests --features test-script` はdev profileでexit0、162.78秒、既存warningあり（`target/samepos-check.log`）。`git diff --check` exit0（`target/samepos-diff-check.log`）。コマンド・exit・所要時間は `target/samepos-verification-results.json`。
- 最終関連検証: `cargo nextest run -p mimageviewer --lib -E 'test(grid) | test(selection) | test(activation) | test(ui_main::) | test(touch_correlation::) | test(section1680) | test(section1679) | test(ratingnav649)' --profile default --ignore-default-filter --run-ignored default --retries 0 --no-fail-fast --no-tests fail`。通常feature／test profile／default nextest、**1,315件すべて成功（slow5）、失敗・timeoutなし、14,240 skip、実行200.731秒、exit0**。run `ce9ed532-8c90-4073-9717-78423daf08e3`、`target/samepos-related.log`、JUnit `target/nextest/default/junit.xml`。初回入力前assertionを含む追加5件・60条件と§1.679／§1.680／ratingnav649も成功。slow5件は一覧親router、startup activation、§1.674表示読込、§1.679の図形終点／cancelで、すべて既定期限内に成功した。
- 最終引継ぎ: 変更はテスト登録・新しいテストmodule・本記録の3ファイルだけ。HEAD `17808e40d` / branch `inv-samepos-dblclick` は不変、製品ソース無差分。製品修正時の条件付き検証である全件lib／UI snapshot／確認用core buildは、今回のテスト・記録のみの差分では実施しない。製品未起動・未コミット。原因とnative入力配送が未確定である点を残して設計担当へ渡す。
- 追加の観測 (2026-11-16、依頼 62、観測者はサブ PC 担当、画面操作ツール、ブランチ `fix-745-747-page-view` の 360e90cca の build-dev、記録は `C:\miv-subpc\results-62\notes.md`): フルスクリーンから Esc で一覧に戻った直後、選ばれている `W_02.jpg` をダブルクリックしても 2 回とも開かず、ログに `open_fullscreen` の行も入力の行も出なかった。同じ項目を **Enter** で開くと開いた。同じ一覧で、選ばれていない項目へのダブルクリック (手順 18 の `W_02`、手順 21 の `W_01`) は開いた。§1.745 / §1.747 の変更は一覧の入力に触れていない (コード読み) ので、この項目と同じ形の既存の動きとして記録する。

### 1.678 Ctrl+↓で直下が複数フォルダだけのZIPへ移ると独立viewerが閉じる (2026-11-01 原因調査)

- 状態: **§1.1041 (2026-12-11、v6.0.0) で Ctrl+↓ の着地を最初の巻の 1 ページ目と決め、main/linked/独立とも着地するよう修正。調査テストを新しい契約に更新**。独立窓の既知不具合テストの ignore を外し、窓と main の状態の保持を検査する。Ctrl+PageUp/PageDown も同じ Dfs 意図を受ける既存 consumer と確認し、前後の回帰を追加。今回 cargo・commit は未実行、更新後のテスト結果は未取得。以下は `inv-ctrl-down-close` / `8ff7fed9b` の修正前調査の記録。
- 観測の出典: サブPC担当が2026-11-01、master `78bd5b6a3` のportable／隔離データで画面操作して観測。閲覧履歴から独立窓で `zip_flat.zip`（直下16画像）を開き、→2回→Ctrl+↓で `zip_inner_folders.zip`（`inner_A/001.jpg..010.jpg`、`inner_B/…`）へ移ると窓が閉じ、mainは閲覧履歴のまま。本調査は `C:\miv-subpc\results\notes.md` §6と同ディレクトリの `logs/mimageviewer.log`・`perf_events.jsonl` を読み、実機操作の追試はしていない。

#### 確認済みの経路と、不成立だった説明

1. `handle_fullscreen_ctrl_nav_context`（`src/ui_fullscreen.rs`）は独立静止画の `DetachedPhysical` を検索等の分岐より先に処理し、`effective_folder()` 起点の `FolderNavMode::Fullscreen` を窓のbundleで開始する。main/linkedが後段で使う `zip_nav_dfs_fullscreen` はこの分岐では呼ばない。今回のflat ZIPには内部の次章がないので、これは今回の移動先選定の相違原因ではないが、内部章を持つ既存readerの次操作も修正時の棚卸し対象。
2. `spawn_folder_nav` → `folder_tree::folder_has_still_image_with_memo` → `folder_qualifies` は、ZIPの**全階層**から `first_visible_image_entry` が1画像見つかれば停止対象とする。perf seq=93: t=5172.857 `dfs_begin`、5172.858 `dfs_end found=true hit_image_folder=true hit_path=…zip_inner_folders.zip`。空書庫としてskipされたのではなく、このZIPへの移動が成功扱いで受理された。
3. `apply_folder_nav_result` → `close_fullscreen_for_folder_nav_reopen` → `load_folder_nav_target` → `load_zip_as_folder`。旧窓ID=1／HWND=0x160b5cを再利用し、`reopen_fullscreen_after_folder_nav_load` は `DeferredFsReopen { target: None, … }` を置いて列挙を待つ。perf t=5172.861 `apply_end reason=enumerate_defer`。この時点の `items=[]` は正常な列挙待ちであり、ここでは閉じていない。
4. t=5172.891に20画像を認識、5172.896 `archive/items_installed item_count=2`、同世代 `9223372041149743106`。`ZipNavState::new`／`ZipTree::collapse_redundant` は「直下画像0・子1」のときだけラッパーを降りる。子2個なのでrootのまま、採用行は `ZipDir(inner_A/)` と `ZipDir(inner_B/)`。**画像デコード失敗や空のitemsではなく、確定した分岐一覧**である。
5. `inner_A - mimageviewer` は内部への自動降下の証拠ではない。keep-alive builderがタイトル算出に仮のindex=0を渡し、`detached_image_snapshot_title_for_idx` が `items[0].name()` を使ったもの。ログも `source=keep_alive_holdover fs_idx=0 items_len=2 main_fs_idx=None`。この `main_fs_idx` はmount中の `self.fullscreen_idx` を出すため、実際の閲覧indexは未設定である。
6. sidecar／page identityの復元完了（5173.014〜5173.021）後、`finish_installed_zip_first_display` がdeferred要求をtakeし、`open_deferred_fullscreen_after_enumerate` → `find_fullscreen_nav_target_filtered` が現在階層のimage-likeを探す。代替コンテナ探索も `ZipFile` / `PdfFile` / `ConvertibleArchive` だけで、**`ZipDir` は選ばず内部DFSもしない**。`NoPlayableItem` → `finish_visible_container_fs_nav_failed` でnavigation sequenceを終える。既に表示済みのReady sessionは `terminate_active_detached_open_before_viewport` の初回Preparing/Building対象外なので、ここでは明示terminalにならない。
7. fullscreen indexなし、deferred/pendingなし、`fs_viewport_shown=true` となり、`keep_fullscreen_viewport_alive` のcleanupへ落ちる。t=5173.022 `active-detached-session clear reason=keep_alive_cleanup` → Visible(false)、5173.035 unbind。`update_active_viewer_context` の `fullscreen_idx=None && !active_detached_transition_outstanding() && !fs_viewport_shown` によりbundleも退役する。user closeではないのに「indexも待機もない」をclose intentとして扱った終端であり、BA-5/BA-7の境界。

#### 仕様判定と比較

- **不具合と判断する範囲**: 画像を持つ移動先を成功扱いで採用し、使用中の独立readerを通知なく失わせること。画像0件の正常なclose仕様が根拠ではない。`fullscreen-navigation-consistency.md` §2.2は画像なしでは境界案内、stage-folder-nav §2は移動時に窓ID・位置・サイズ維持、同§2.1はindex/pending/shownからterminalを推測しない契約。現状は「全階層で資格確認」と「現在階層で表示解決」が異なる単位を見ており、後段のcleanupが失敗をcloseへ変換する。
- **未決定の仕様**: このZIPへCtrl+↓で入った際、最初の内部本へ着地するか、分岐一覧を提示するか、表示可能なscopeが確定するまで旧本を保持して案内するか。全階層の画像をフラット化する仕様や、直接openも勝手に子へ降りる仕様は現在存在しない。§1.675の直接open設計も、直下ページがない場合の分岐一覧を維持している。原因調査だけでその仕様を変更しない。
- main内閲覧／main所有のlinked F12: 同じ全階層資格判定後、mainのphysical-history preflight／hydrationを通り、結局rootの2行に対して先頭ページを解決できずfullscreenが解除される。mainには内部フォルダ一覧が残るので、その後Enter等で子を選べる。linked F12の窓は非表示になり、mainの同じ一覧が利用できる。**この操作の実機比較結果は今回取得していない**（サブPCメモの「対照」は通常closeの比較で、当該Ctrl+↓の比較ではない）。追加headless比較の範囲は下記。
- 一覧から直接open: mainの自動ページ表示も同じroot/現在階層解決で2行の分岐一覧に留まる。単一wrapperはcollapseで画像階層になりページを表示できる。この正常なcollapseと、複数の子本の自動選択は別である。独立fresh openは同じ `NoPlayableItem` でもPreparing/Buildingのため、`terminate_active_detached_open_before_viewport("deferred_open_no_playable_item")` が明示的にClosingへ進める。既存Ready readerの今回の `keep_alive_cleanup` とは終端が異なる。
- 兄弟経路: Ctrl+PageUp/PageDownも同じload/reopen/ZIP完了consumerを使うので同型の候補。RAR直読み／変換cacheのZIP backingもこのconsumerへ収束するが、当該素材では未実行。PDFの真の0ページ、Required leaf消失、構成による非表示、password取消などの正当な初回terminalは別契約として維持する必要がある。

#### いつからか

- **§1.670の新規退行ではない**。`2fe8f4605^` と `2fe8f4605` で、`folder_qualifies`、Ctrlハンドラ、apply後reopen、`find_fullscreen_nav_target_filtered`、deferred open/outcome、初回terminal、transition outstanding、keep-aliveの9関数は同一。§1.670は閉じた独立窓からmainへの帰還権限・consumerを撤去した変更で、今回の画像解決・close判定は変えていない。mainが履歴のままなのは採択済み仕様に沿う結果であり、それ自体が閉鎖原因ではない。
- source履歴上は**独立窓の物理ナビ導入 `c754a1333`（2026-07-24）時点で同型の条件が揃う**。ZIP全階層の `first_image_entry` 停止、複数子をroot一覧へmaterialize、ZipDir非対象のページresolver、再open不成立後のkeep-alive cleanupが既にある。現在の `NoPlayableItem` enum化等より古い。これはsourceで確認した成立時点で、旧commitのビルド／実行bisectや、過去リリースすべてでの実機再現をした主張ではない。実ログで確認できる版は上記 `78bd5b6a3`。

#### headless再現・検証

- `src/app/tests/ctrl_down_close_1678.rs` に実ZIP・実DFS workerを使う調査テストを追加。製品コードは変更していない。通常設定は既存 `AppTestEnv` の一時data-dirに隔離し、egui headless passだけを使う。実アプリ・OS窓・OSキー入力は起動／使用しない。fixtureは同じ16画像→2フォルダ各10画像の構造をPNGで作り、初回content passでReadyになった後、既存ページindex=2を設定して共通Ctrlナビhandlerから処理する（→2回のraw input自体は再生しない）。実際の列挙・hydration・ページ解決を完了させ、現行keep-aliveでsessionがclearされること、mainの履歴surface・items・選択・scroll不変を検査した。sidecar backup ON/OFFとも同じ。`NoPlayableItem` という中間戻り値は実ログには出ていないため、その分岐の同定はsourceとこの再現結果の照合による。
- main/linkedの比較fixtureはmain所有bundle＋linked presentationを使い、同じCtrlナビhandler・実DFS・physical-history preflight／hydrationを通してroot2行・fullscreenなしになることを確認した。実F12キー入力／HWNDの非表示／z-orderは未検証。直接openはmainのauto-open consumerと独立grid routerをそれぞれ検査し、複数子では分岐一覧（独立freshでは明示Closing）、単一wrapperではページ表示となった。
- 検証対象は `8ff7fed9b` ＋本調査のテスト差分、通常features／test profile。すべて `$env:MSBUILDDISABLENODEREUSE = '1'` を指定。`cargo test -p mimageviewer --lib section1678 --no-fail-fast` は **4成功・0失敗・既知不具合1 ignored、exit 0**（`target/section1678-tests.log`）。既知不具合の期待契約テストはignoreとして保持し、`cargo test -p mimageviewer --lib section1678_regression_independent_ctrl_down_must_keep_usable_viewer -- --ignored` を明示実行すると **1失敗・exit 101**、失敗文言は `Ctrl+Down to a ZIP containing twenty pages silently closed the reader`（`target/section1678-known-failure.log`）。通常gateを赤くするためではなく、修正前の失敗を再実行できる証拠として残す。修正時には期待契約テストを有効化し、現誤動作のcharacterizationのassertも採択した正しい契約へ更新する。
- 既存の `cargo test -p mimageviewer --lib zip_nav_ctrl_updown` は **3成功・exit 0**（内部DFS・wrapper・変換元キー、`target/section1678-internal-dfs.log`）、`cargo test -p mimageviewer --lib detached_folder_nav_boundary_keeps_current_pdf_and_window` は **1成功・exit 0**（真の境界では既存PDFと窓を保持、`target/section1678-boundary.log`）。`cargo fmt --check` はexit 0（`target/section1678-fmt.log`）、`git diff --check` も成功。原因調査／test-onlyのため全件gate・製品確認用build・実機起動は行っていない。

#### 構造的な修正案（未採択・未実装）

- 分類は**主BA-7（要求の表示解決とterminalの所有）、表出BA-5（keep-aliveがindex/pendingの欠如からcloseを生成）**。BA-1のhost誤同定、BA-4のviewport generation更新、BA-6のplacement不整合を示す証拠はない。sidecarの完了は不整合を表面化させた時点であり、待ち時間や追加guardを原因としない。
- 推奨する設計の単位は「一覧を開く」と「本を読み継ぐ」のtypedな受付・完了契約。既存folder-nav request/worker/prepared listingの所有境界で、**資格を判定したものと実際に開けるscope/pageを対にして解決してからcommit**する。読書ナビとして内部本を対象にするなら、既存 `ZipNavState` の有限DFS・collapse・本別構成/読書位置を再利用して先頭の表示可能scopeを準備し、main/linked/独立へ同じ意味の着地を渡す。rootの直接一覧openはその意図を維持する。内部DFSの現行main/独立差、逆方向・兄弟移動も含め、子選択の仕様を設計担当が決めてから実装する。
- 成立しない読書ナビは要求ownerが明示的な「不成立」として完了させる。使用中readerのitems/cache/閲覧位置を破壊する前に判定し、旧本保持＋既存の境界案内へ終える案がある。ただし「このZIPへ入れなくする」だけを既定修正にせず、mainの分岐一覧へ進める既存機能との違いを設計判断として明示する。独立窓でも一覧を出す案は専用窓の表示面設計が必要で規模が増す。
- terminal closeは要求owner/runtimeの明示イベントから決める。keep-aliveに `ZipDir` 特例を足す、pending boolを増やす、空indexのまま永久保持する、遅延／retry／repaint／窓の閉鎖再生成で隠す案は採らない。root causeのtarget解決と、rendererがclose権限を推測する境界を一緒にレビューする。deferred viewportへの全面R4移行だけでは移動先ページの未解決は直らない。
- 簡素化検討: 追加modalでは「解決成功後にページがない」という不一致を消せない。既存要求の受付〜完了に揃え、新規のrollback/supersession機構を作らず、準備中は既存navigation gateを使う。表示可能scopeを準備してからの一回commitを優先する。まれなI/O失敗には既定のログ＋通知を使い、回復状態機械は増設しない。
- 規模: **中〜大 / P2候補**。worker側のscope解決＋typed landing／既存採用・hydration／読書位置・構成／runtime終端／main・linked・独立の回帰までが1まとまり。独立に分岐一覧を実装するなら大。R4全面リワークは本案の必須条件にしない。着手時は§2の既存条件に従い、ClaudeCodeと独立Codex reviewerの「症状パッチでなく構造修正」の合意を取り、実際の変更範囲をdetached計画§11へ記録する。

### 1.481 ゲームパッドの本openとEnter/ダブルクリックで、parkと拡張子付き実フォルダの受付が異なる — §1.480 の着手前調査で開発側が確認 (2026-10-29)

- 状態: **未着手・§1.480から分離（設計担当決定 2026-10-29）**。報告者が観測した不具合ではなく、コード・履歴から確認した出荷済みの入口差。今回の修正ではゲームパッドをhelperへ移さず、両差を維持する。
- 確認 2026-12-05 (担当: 確認セッション、master 8ffa6df92 のコード読み (調査担当のサブエージェント)。テスト・製品の実行での観測なし): 一部解消。「拡張子付き実フォルダの受付」の差は 5f0ab660f (§1.853、2026-11-26) で消えている: ゲームパッドも Enter・ダブルクリックと同じ `grid_physical_navigation` を通る (`gamepad_input.rs` の `handle_gamepad_grid_accept`)。park の差 (`park_active_detached_context_for_new_grid_open` を呼ばない) は残る。
- park: `handle_gamepad_grid_accept` のFolder/ZIP/PDFには、Enter/double-clickがauto時に呼ぶ `park_active_detached_context_for_new_grid_open` がない。ゲームパッドの初期追加 `07eb006ce` からこの差があり、park導入 `5ba4d5373` もゲームパッドを変更していない。現在はmain前面ならrootの一覧へ配送されるため、active contextが有っても「常にviewerへ配送されるのでpark不要」とは説明できない。一方、下位ZIPには別のpreserve/promote処理もあるため、呼出しを足すだけで直ると断定しない。
- 実フォルダの判別: double-clickは `GridItem::Folder` の型で履歴記録・評価解除・自動表示予約を行うが、ゲームパッドは `!is_virtual_folder(path)` という拡張子判定を使う。実directoryの名前が `A.zip` / `A.pdf` 等の場合、ゲームパッドだけこの副作用を実行しない。差は `77f9a346d` で入り、v4.9.0にも存在する。
- 修正時: main/activeの配送と下位ZIPの退避・昇格を含めて所有境界を調査し、どの入力でどの本と窓を保持するか先に決める。[CLAUDE.md「Detached viewer リワーク中のルール」](../CLAUDE.md#detached-viewer-リワーク中のルール) と [detached計画 §2](detached-rework-plan.md#2-憲法-全ステージ共通の不変条件禁止事項-️-最重要) に従い、構造的修正の合意と§11の記録を行う。症状guardや新しいpendingで吸収しない。
- 検証: 同じmain/active contextと本でEnter/double-click/gamepadを比較し、park先・窓の保持・本のowner・一覧記録・履歴を確認する。拡張子付き実Folderは型と物理実体に基づく採択仕様を直接検査する。§1.480の回帰には、ゲームパッドの拡張子付き実Folderの受付が従来のままである検査を追加する。

### 1.487 旧二指touchの第二指のMoveが、新しく始めたmouse dragへ混ざる — >>661の統合確認から (2026-10-30)

- 状態: **未着手・>>661から分離（設計担当判断 2026-10-30）**。touchとmouseを同時に使う操作の既存不具合と、同frameの複数所属release混在に対する許容範囲。通常の一覧移動で旧bounds・速度・captureを持ち越す>>661とは分けて扱う。
- 再現: 旧一覧で二指touch → 別一覧へ移る → 主指を離す（第二指は保持）→ 新mouseで一覧背景をdrag → 旧第二指を動かす。backendの空いたpointer gateから出るsynthetic Moveを、新mouseのnative scrollが採る。
- 基点検証: v4.10.0の `b10dc7406` をテスト用に展開し、同じ入力列・実worker・両入力の対照・実rendererを通す回帰が失敗。no-tailはnative offset756を維持、旧Moveありは756→800、直後のmouse移動も対照656に対し576となる。基点の同frame描画は756のまま、行丸め後は両方630となり、このfixtureでは差が見えない。>>661修正後はphysics後の位置でviewport／content originを確定するため同frameのviewportも800となる。この反映タイミングの差を「今回の影響なし」とは扱わない。
- 根拠と証跡: [>>661調査書の基点比較](scroll-661-investigation.md#mixed-input-v410-baseline)。native pointer eventの由来を受理境界へつなぎ、本物mouseのcapture・慣性・直前位置を保って旧touch由来だけを隔離する設計が必要。修正案・規模は未確定。
- 回帰は `src/app/tests/scroll_661.rs::retired_secondary_touch_move_cannot_drive_a_new_mouse_capture` を理由付きignoreで保持。基点でもState不変assertが失敗することを記録し、設計担当の指示に従って>>661の必須gateから除外する。実機イベント配送・製品画面は未確認。
- 同frameのrelease／click混在も本項の範囲（設計担当判断 2026-10-30）。旧touchのreleaseとMouseのclick-bearing releaseが同frameに入る場合は、v4.10.0と同じくセル応答を抑止しない。例: 旧touchでcellをpress→一覧session交代→同frameに旧End／release／Gone→widgetのない場所へmouseをMoved／press／release。この場合も旧cellのnative clickは適用される。混在しない旧touch releaseは>>661の修正で拒否する。`mixed_retired_capture_and_uncaptured_mouse_click_keep_v410_pointer_fallback` はこの許容挙動を自動検査し、ignoreしない。[設計補足・再修正台帳](scroll-661-investigation.md#implementation-review-mixed-release)を参照。egui中核interactionの変更案は保守負担から不採用。

- 許容範囲はMouseの混在に限らない。抑止しないCurrent tapや所属不明のclick-bearing releaseが同frameに混ざる場合も、v4.10.0と同じpointer fallbackとする。純touchでCurrentとRetiredが共存する場合を含む「複数所属のreleaseが混在するframe」では、cell clickを完全に隔離したとは扱わない。すべてのclick-bearing releaseが抑止対象の場合だけ拒否する規則であり、既存Current gestureの抑止要求は維持する。

### 1.486 Snapshot（★固定）の固定ownerとcanonical origin / routeの単一所有

- 状態: **未着手・§1.473から分離（設計担当決定 2026-10-30）**。根拠は[§1.473調査記録の再停止](history-parent-1473-investigation.md#再停止snapshotの固定ownerに関する設計前提不足2026-10-30)。`docs/`全体の`### 1.48`を検索し、1.486が未使用であることを確認して採番した。
- 問題: 固定rowsはSnapshotState、canonical origin/routeはTopLevelGridViewが別々に持つ。一時的な別surfaceの採用で帰路が失われ、既存の固定list復帰はrows/path/recipeまででsurface・行provenance・routeを一括で再採用しない。同じpathの固定listと別surfaceもpath比較では区別できない。
- 方針: 固定ownerと完全な帰路の単一所有、一時surfaceを採用しても失わない配送、固定listの再採用をsurface・行provenance・routeまで含むowner操作として設計する。解除/dismiss、Back/Forward、fork/close、同pathと異なるcontextの生命周期を揃え、新bool/並列Option/逆算guardで補わない。
- §1.473の限定対応: 閲覧履歴rootからの親は既存の固定解除を終えて捕捉済canonical originへ戻す。固定listの完全な再採用機構は今回作らない。
- 受入候補: 普通Folder/ReadingHistory/★/Bookmarks/検索由来の固定から別surfaceへ入り、固定listへの復帰・解除・一時ビュー移譲を確認する。特に同pathの別visit、行flag/来歴/route、行・scroll、未採用/取消、bundle/fork/closeとsibling不変を含める。設計時に通常利用の挙動を確定する。

### 1.650 連結読みでズームすると、画面の中央にあった内容がずれる — §1.470 の独立レビューで判明 (2026-10-29)

- 状態: **v5.0.0 では延期 (2026-11-06)**。v5 公開前の不具合整理で着手したが、規模が見積もり (Small〜Medium) を超えたため止めた。製品コードは未変更。
  - 延期の理由 (実装担当 Codex のコード調査と、その独立確認): 見開きの unit は固定の間隔を引いてからページ倍率を求める (`src/ui_fullscreen.rs` 46336 行付近) ため、
    ページ本体の倍率比が `fs_zoom` の比と一致しない。例: ページ幅 1000×2・画面幅 1000・見開き間隔 200 で `fs_zoom` を 1→2 にすると実倍率は 0.4→0.9 (2.25 倍) で、
    unit 中心から 100pt の内容は 225pt へ動くべきところ、`s' = f*s + (f-1)*q` 型の換算では 200pt になり 25pt ずれる。横連結は unit 内にも固定間隔があり、
    unit の extent 比に置き換えても解決しない。
  - 必要な作り: 「基準点の下のページとページ内の正規化位置」を、実際の配置で旧ズームから新ズームへ写す。キーズームは入口に viewport を持たないため、
    レイアウト owner が書く前フレームの配置 (表示許可後のページ列) の派生 cache と、再アンカー (`vertical_reading_reanchor_scroll`) に合わせた cache 原点の更新が要る。
    viewer context ごとの新しい所有状態になり、`viewer_context_registry.rs` の swap / 初期化と複数ウィンドウの所有境界に触れる。CLAUDE.md の規則どおり、
    実装前に独立設計レビューを受ける必要があり、公開前の日程では扱わない。
  - 経緯: §1.470 のキー拡大・縮小の独立レビューで判明した。キーだけでなく、Ctrl+ホイール・ピンチ・ゲームパッドのズームも同じ構造なので、§1.470 では直さずに分けた。
- 内容: 縦 / 横連結では、連結方向の位置を `fs_vertical_scroll` が持つが、どのズーム入力も `fs_pan` だけを拡縮する (`apply_touch_zoom_factor_about_pivot` / `apply_wheel_zoom`)。そのため、現在ページの中心から進んだ位置でズームすると、画面の中央 (キー) やマウス位置 (ホイール) にあった内容が連結方向へずれる。独立レビューの例: 縦連結で現在ページの中心から 200pt 進んだ状態で 1.25 倍にすると、中央の内容が 50pt 動く。
- 進め方: 連結読みのズームの基準点を、連結方向のスクロール位置も含めて保つ処理を 1 か所に作り、キー・ホイール・ピンチ・ゲームパッドで共用する (`fs_zoom_owner` と同じく入力ごとに書かない)。ページ間の間隔・ページごとの fit を含めた座標の換算を確かめる。
- 関連: §1.470、`src/ui_fullscreen.rs` の連結読みスクロール (`fs_vertical_scroll`)、[display-pipeline.md](display-pipeline.md)。規模 / 優先度: Small〜Medium / P3。

### 1.640 一覧で未表示のページを焼き込むと、旧形式の切り取りと PDF ページの注釈の基準寸法が表示時とずれることがある — §1.261 の設計レビューで判明 (2026-10-28)

- 出典: §1.261 (編集を反映した画像のコピー) の設計を Codex Sol がレビューした際の指摘。コードで確認した。実機での観測は未確認。
- 内容: 一括書き出し・製本・(§1.261 の) 一覧からのコピーは、未表示のページでは表示側の canonical 寸法 (`canonical_source_dimensions`) を持たないため、焼き込みの基準寸法を decode 後の寸法から決める。
  - 旧形式 (基準寸法なし) の切り取りは、合成の最後に AI 拡大後の寸法を基準として採用する (`books.rs` の `compose_book_page_with_cancel`、`with_legacy_source_size(image.size)`)。表示済みページの Ctrl+E は AI 前の寸法で補完するので、AI 拡大を使うと切り出す範囲が変わる。さらに worker がその値を `crop_legacy_writeback` で DB へ書き戻す。
  - 注釈は `comic_source_dims` が無いと decode 後・AI 前の寸法を基準にする。PDF ページは表示時の描画寸法と書き出しの長辺 4096 が違い得るため、注釈の位置・大きさが表示とずれる可能性がある。
- 直し方の候補: 旧形式 crop の基準は AI 前の寸法で解決する。PDF 注釈は作成時の基準寸法を保存・復元する。表示キャッシュなし / ありの producer を通した比較テストを足す。
- 規模 / 優先度: Small〜Medium / P3 (旧形式データ + AI 拡大、または PDF への注釈 + 一覧からの書き出しの組み合わせに限る)。

### 1.641 焼き込み用の編集 snapshot の固定 (注釈フォント・補正レイヤー・マスク) が UI スレッドで同期に走る — §1.261 の実装レビューで判明 (2026-10-28)

- 出典: §1.261 (編集を反映した画像のコピー) の実装を Codex Sol が独立レビューした際の指摘。コードで確認した。停止時間の実測はしていない。
- 内容: `App::book_baked_edit_snapshot` (`src/ui_fullscreen.rs`) は、要求時の編集を固定するために UI スレッドで呼ばれる。未読み込みのページでは、その中で注釈フォントの読み込み・解析 (`ensure_comic_fonts_for` → `rebuild_comic_fontset`)、補正レイヤーの DB 読み込みと JSON 復元、消しゴム / 隠蔽マスクの展開が同期に走る。呼び出し元は Ctrl+E (`open_export_dialog` 系)、一括書き出し (`batch_export_item_for_idx`)、本の焼き込み、§1.261 のコピーの 4 つで、共通の性質。一括書き出しは 1 フレーム 6ms の予算で 1 件ずつ準備する (`advance_export_batch_preparation`) ので、1 回に止まるのは最大 1 ページ分。
- 直し方の候補: UI では対象・設定・読み込み済み編集の参照だけを固定し、未読み込み素材の読み込み・マスク展開・フォント解析は worker 側で行う。要求時の編集を固定する契約と、共通の合成関数は保つ。4 つの呼び出し元を同時に移し、未読み込み素材を使う要求で UI が読み込み完了を待たない回帰テストを足す。
- 規模 / 優先度: Medium / P3 (どの入口も 1 回に 1 ページ分 (見開きで 2 ページ) で、未読み込みの素材がある場合に限る)。

### 1.600 先読みの画像受信時に、保存済みの消しゴムマスクを UI スレッドで同期に読んでいる — §1.457 の設計レビューで判明 (2026-10-28)

- 状態: **未着手**。§1.457 では範囲外として残した (段階 A / B はこの経路を使うが変えていない)。
- 内容 (コードの参照、未計測): `poll_prefetch` の画像受信 → `auto_apply_saved_mask` (`src/ui_erase.rs`) が、マスク DB の読み取り・rasterize・
  入力の black flatten を UI スレッドで行ってから MI-GAN を起動する。表示時の `ensure_erase_result_texture_impl` も同じく同期でマスク DB を読む。
  既存の `EraseInpaintMaskSource::Saved` (worker で DB を読む) と、`erase_from_saved_mask` (worker で black flatten) に寄せられる見込み。
- 進め方: `docs/ui-responsiveness.md` §4 に沿って、まず perf で区間を測る。直すときは既存の inpaint owner の入口を 1 つにまとめ、二重起動を作らない。
- 規模 / 優先度: Small〜Medium / P3。

### 1.455 全件テストで、毎回違うテストが 1 件だけ落ちる (プロセスが終わらない / 音声ワーカーの終了待ち) — 3 ブランチ取り込み後の master で観測 (2026-10-27)

- 状態: **2 件目のテストの順序競合を修正・実行未確認、1 件目は未特定のまま対象外**。確認 2026-12-05 (担当: 確認セッション)、コードから:
  `src/video/decoder.rs::recv_audio_decode_input` は control/packet だけを待ち、出力の切断は `emit_audio_samples` の送信で検出する。`assert_audio_only_loss_fails_actor` は demux 停止中に最初の PCM 送信が drop より先に終わると、ワーカーが次の入力待ちに残る。
  `src/video/clock.rs` に既存と同型の `cfg(test)` の送信直前 gate を追加し、受信側の drop → gate 解除 → 送信失敗の順を固定。同型の `exited_audio_worker_rejects_pending_switch_and_keeps_video_seek_alive` も修正した。製品挙動・既存の待機期限は変更せず、実行・レビューによる確認は未実施。
- 観測 (ClaudeCode、2026-10-27、master `3dbd94a6e` = §1.340・§1.450/1.451・§1.454 の取り込み直後、`test-lib-full.ps1` 通常版):
  - 1 回目: `app::close_return_tests::close_return_changed_bookmark_poll_preserves_live_main_position_before_consumer` が TIMEOUT (300 秒)。
    テスト自体は 4.34 秒で `ok` を出しており、その後プロセスが終了しなかった。ログ `target/test-lib-full/runs/20261027T081520212Z-5ed0da0b/`。
    単独で 5 回流すと 5 回とも約 1.2 秒で成功。
  - 2 回目: 上のテストは成功し、`video::decoder::audio_track_fixture_tests::audio_only_failed_event_waits_for_full_engine_lane` が
    `assertion failed: clock.audio_worker_exited()` (`src/video/decoder.rs:10803`、10 秒の待ち) で失敗。ログ `target/test-lib-full/runs/20261027T084434669Z-f2d7c431/`。
    単独で 3 回流すと 3 回とも成功。
  - 同じ master の test-script 版全件 (14,692 件) と ui_snapshot (213 件) は成功。どちらのテストも今回の 3 本では変更していない
    (`close_return.rs` は §1.454 で 6 行変えたが、コレクションの親移動の部分)。各ブランチ単体の全件実行はすべて成功していた。
- 調べること: 1 件目はテスト成功後にプロセスが終わらない (終了時に残るスレッド・join・静的破棄の待ち)。2 件目は音声ワーカーの終了を 10 秒の期限で待つ箇所。
  負荷をかけて再現させる手段を先に作る (§1.447・§1.449 と共通化できるか)。待ちや再試行を足して隠さない。
- 規模 / 優先度: 調査後に見積り / P3 (リリース前の全件確認の手戻りになる)。

### 1.446 ffmpeg-sys のビルドスクリプトが、ときどきアクセス違反 (0xc0000005) で落ちる — v4.8.1・v4.8.2 のリリース作業で観測 (2026-10-26)

- 状態: **未着手**。開発環境の問題で、製品の動きには関係しない。
- 観測 (ClaudeCode): `ffmpeg-sys-the-third v3.0.1+ffmpeg-7.1` の build script (`build-script-build`) が `STATUS_ACCESS_VIOLATION` で終了し、ビルドが止まる。
  2026-10-24 の push 前検査 (`STATUS_ILLEGAL_INSTRUCTION`)、2026-10-25 の基盤セッションの診断ビルド、2026-10-26 の `build-dev.ps1` と ReleaseChecks の診断 portable ビルドで計 4 回以上。
  どれも同じ条件で流し直すと通った。C: と G: の両方の作業ツリーで起きている。並行ビルドや画像生成で負荷の高い時間帯に多い。
- 調べること: build script 内の bindgen / libclang (`LIBCLANG_PATH`) の読み込みで落ちているか、ダンプを取る (WER の LocalDumps を build script の exe 名に設定)。
  libclang の版、並列度 (`CARGO_BUILD_JOBS`) を下げたときの再現率、メモリの逼迫との関係。リトライや待ちを足して隠さない。
- 規模 / 優先度: 調査後に見積り / P3 (リリース作業の手戻りになる)。

### 1.432 フォルダのサムネイル要求を作るとき、代表画像のピン解決が UI スレッドでファイル・DB を読む — §1.410 の独立レビューで判明 (2026-10-25)

- 状態: **未着手・起票 (2026-10-25)**。通常のフォルダ一覧から元々ある共通経路の課題で、§1.410 で Everything のフォルダ行も同じ経路を通るようになった (費用は通常一覧と同じ)。
- 根拠 (コード読みのみ。実機・perf ログでは未確認): `make_load_request_with_visibility` → `apply_folder_thumb_pin` (`src/app.rs` 99031・99367 行付近、`8f4fdf02c` 時点) が、要求の生成時に cascade 解決の `fs::metadata`・ピン DB の照会・`VideoPinDb::lookup` (動画ピンの WebP を 1 件ずつ取得、99492 行付近) を UI スレッドで行う。要求は保持範囲・要求中判定で絞られるので一度に全件ではないが、UNC 上のピンでは止まり得る。
- 直し方の方向: ピンの解決結果を worker 側 (一覧の準備、または thumbnail worker) で求めて要求に渡し、UI スレッドからは参照だけにする。`docs/ui-responsiveness.md` §4 のチェックリストを通し、区間に `perf::event` を入れて実測してから判断する。
- 規模 / 優先度: Medium / P3。

### 1.423 画像を WIC が開いている最中にごみ箱へ送ると、削除が一時的に失敗し得る — テスト基盤の作業中のコード調査 (2026-10-23)

- 出どころ: テスト基盤 (§1.420 / §1.389) のセッションのコード調査。実際の失敗は観測されていない (未確認)。
- 内容: WIC はファイル名を渡して画像を開くので、デコード中はファイルが開いたままになる。その間に同じファイルをごみ箱へ送ると、共有違反で削除が一時的に失敗し得る。
- 対応の方向: 削除経路が失敗をどう扱っているか (通知・再試行の有無) と、WIC へ渡す前にストリームで開く・デコードを取り消してから削除するなどの手を比べる。
  まれな失敗なので、CLAUDE.md の「まれな失敗は既定で割り切る」に沿い、黙って失敗しない (ログと通知) ことを最低線にする。
- 規模 / 優先度: 調査後に見積り / P3。

### 1.422 全件テストで、nextest 自体が集計を出した後に終了しないことがある — §1.420 の作業中に 1 回観測 (2026-10-23)

- 観測 (テスト基盤のセッション、1 回): nextest が結果の集計を出した後、プロセスが終了しなかった (記録は作業ツリーの `target/nextest-post-summary-spin.json` で、作業ツリーと一緒に消えた)。
  §1.420 の打ち切りはテスト単位なので、この止まり方には効かない。1 日止まった件の原因の候補の 1 つ。
- 対応の方向: `scripts/test-lib-full.ps1` / `test-full.ps1` に、実行全体の上限時間を超えたら nextest を止めて「集計後に終了しなかった」と記録する見張りを付ける。
  再現したら、そのときのプロセスの状態 (子プロセス・ハンドル) を残し、nextest 側の不具合か mIV のテストが残したものかを切り分ける。
- 規模 / 優先度: Small / P3。

### 1.421 検索の結果待ちの間に別の場所へ移ると、遅れて届いた検索結果で一覧が置き換わる — §1.419 の調査で判明 (2026-10-23)

- 出どころ: §1.419 の調査と独立レビュー (コード参照)。実行時の観測報告は無い。
- 現状 (コード確認): お気に入り検索 (`poll_favsearch` → `apply_prepared_favsearch_results`、`src/app.rs:33807`) とタグ検索
  (`poll_tag_view`、`src/app.rs:33434`) は、結果を受け取ると移動後の一覧や世代を確かめずに一覧を差し替える。
  `retire_replaced_main_list_requests` などの受付境界も `favsearch_pending` / `tag_view_pending` を取り消さない。
  Everything は Activation を延期させず (`document_open_modal_admission_blocked` に含まれない、`src/app.rs:40959`)、
  結果の採用が accepted source を変えて、後発の ZIP preflight の証明を古くし得る (`src/global_search_ui/everything.rs:437`)。
  結果待ちの間に利用者が別の場所をクリックした場合も、二重起動の転送を受けた場合も同じ。
- §1.419 で扱わなかった理由: 検索は「検索を保ったまま結果の中を移動する」一覧で (`commit_staged_search_navigation_effects`)、
  結果待ちを取り消すだけでは、取消後の表示・`last_executed` と同じ query の再実行・件数表示の後始末が検索ごとに要る
  (§1.419 独立レビュー第 2 回 P2)。入口も後始末も §1.419 と別。
- 対応: 検索の受付と終端を設計する。新しい main 要求が受理されたときの検索 3 種の扱い (結果待ちの退役、検索モードを保つか終えるか、
  入力欄・件数・同じ query の再実行) を 1 つの規則にし、記憶クリア (`clear_quick_folder_slots`) のような同一覧の失効では止めない。
  「設計の簡素化」に従い、新しい main 要求の受理で検索モード自体を既存の終了経路 (`dismiss_*_without_restore`) で閉じる案を先に検討する。
- 規模 / 優先度: 未見積もり (設計時に精査) / P3。

### 1.416 画像フォルダ ZIP 化のテストが `no such table: book_bookmarks` で一度だけ落ちる — §1.165 の作業中に遭遇 (2026-10-22)

- 出典: §1.165 の実装担当 (Codex) が `test-lib-full.ps1` を回した 1 回目に、
  `app::image_folder_zip_operation::tests::image_folder_zip_real_parent_scan_has_one_owner_with_watcher_and_suffix_directory` が
  `no such table: book_bookmarks` で失敗した。同じテストの単独実行と全件の再実行では成功。§1.165 の変更とは無関係の経路。
- 見立て (実装担当、未確認): テスト用 DB の schema 初期化と、別スレッドからの `book_bookmarks` 参照の順序の競合。失敗時の実行順は記録されていない。
- 方針: 推測で待ちや再試行を足さない。まず再現の手段を作る (同テストの反復実行、`book_bookmarks` の schema 初期化を遅らせる注入など) ことから。
- 規模 / 優先度: Small / P3 (製品の不具合ではないが、全件テストの再実行を招く)。
- 追加の観測 (2026-10-28): pageturn-1461-1457 の全件で、`book_composition_editor::metadata_transfer_tests::epub_save_retired_owner_precedes_metadata_preview_import_and_export` が同じ `no such table: book_bookmarks` で 1 回失敗し、単独では成功した (fixture の最初の export が、別 thread の schema 作成より先に SELECT し得る構造)。

### 1.406 連動した別ウィンドウ中の検索受付と結果採用の所有を揃える — §1.386 の独立設計レビューで分離 (2026-10-19)

- 利用者決定: §1.386 は理由表示だけとし、Ctrl+R の条件拡大と Ctrl+G の同型欠陥を本項へ分離する。今回は未修正。
- コード上の欠陥（実機未確認）: Ctrl+G は linked detached 中も開始できる。初回結果の `adopt_prepared_search_view` → `replace_search_view_items_with_ratings` (`src/global_search_ui.rs:3697,2176`、調査時 HEAD `be318299f`) が `invalidate_idx_state_and_queues` (`src/app.rs:44289`) で `fs_cache.clear()` し、連動中の VideoPlayer を Drop し得る。Everything は入口だけ広げても source切替／送信／採用前の `finish_everything_edit_boundary` が viewer を閉じる。
- 後続設計: source交換時の main保持fork、同一結果の streaming/sort/rating の既存identity remap、detachedへ／からの表示切替と結果採用の直列化、forkのrating publicationの採用中再入防止を一緒に設計する。一律fork・追加guard・時間待ち・機能制限で代替しない。
- C1は独立化／promote後の受動更新だけを止める。最初の移管とSearch producer/return originのmain所有、通常open／closeのpromote／parkを維持し、main以外からの二度目のpromoteを作らない。
- 調査とレビュー申し送り: [Everything計画 §20.3](everything-search-plan.md#203-今回やらないこと後続-1406-への申し送り)。BA-7/BA-5の構造設計としてClaudeCodeと独立Codexの合意後に着手。Ctrl+G/Rのlinked動画／音声、切替途中、再投影、cancel/error/close/remountを回帰対象にする。
- 規模 / 優先度: Medium / P2。

### 1.385 動画フルスクリーンで、VST の窓に重なった下 HUD が前に戻らない — 利用者の実機観測 (2026-10-15)
- 観測 (利用者、v4.7.0 候補 = HUD 前面化の自己循環を止める修正の前): 動画フルスクリーンで VST の窓を下 HUD に重ねると、下 HUD は VST の窓の後ろのまま。カーソルを下端にしばらく乗せても手前に来ない。上 HUD を出すと、VST の窓が上 HUD に重ならない位置へ移動する。
- 設計 (docs/vst3-integration.md の Z-order ポリシー) では、VST の z-order 変更時の raise burst と、上下端の hover polling (cursor が activation zone にあり 200ms 以上経過) で HUD を戻すことになっている。独立レビュー (2026-10-15) の読み: VST の窓が帯を覆うとマウス入力が VST に届き、polling の `cursor_input_owned` を満たせない。presenter→登録 editor の移動では app-active が変わらず hook も発火しない。
- EffeTune の窓は VST チェーン (`dsp_bridge`) の editor snapshot / raise hook の対象外 (別管理、コード参照)。利用者の想定どおり。
- 対応: 下 HUD の帯に VST の窓が重なったときの復帰経路を、所有境界 (どの窓が前に来たかの通知) で設計する。delay や繰り返しの raise を足さない。サブモニターの点滅調査 (docs/video-secondary-monitor-flicker-investigation.md) の診断と合わせて扱う。
- 規模 / 優先度: Medium / P3。

### 1.408 倍率の違うモニターで、メインから開く全画面の窓の配置が §1.384 と同じ境界を通る — §1.384 の設計で判明 (2026-10-20)
- 内容 (コードの参照。利用者の報告は無く、実機での発生は未確認): メインから開く全画面 viewport
  (`ui_fullscreen.rs` の `fullscreen_viewport_geometry` と builder) は、対象モニターの矩形をそのモニターの DPI で論理化し、
  builder の位置・大きさとして渡す。egui-winit / winit はそれを作成直後の HWND の DPI で物理化するので、
  作成直後の窓の DPI と対象モニターの DPI が違うと、§1.384 と同じく倍率がずれうる。
- §1.384 で直さない理由: 物理座標で配置してから見せるには、その viewport の HWND を生存世代と対応付けて得る境界が要る
  (今は detached の HWND registry ではなく command binding で扱っている。rect 一致探索の拡張は不可)。
  設計と経緯は [detached-dpi-placement-plan.md](detached-dpi-placement-plan.md) §3.8。
  同じ箇所の全画面の背景 (`fullscreen_backdrop_physical_rect`) は §1.384 で物理の `rcMonitor` に直した
  (§1.384 は 2026-10-21 に master へ取り込み済み、7d664b275。別ウィンドウ側の変換境界は `src/detached_window_geometry.rs`)。
- 着手時: まず倍率の違う 2 台で、メイン窓を 100% 側に置いて静止画・動画を全画面で開き、窓の矩形を確かめる。
- 規模 / 優先度: 未見積もり / P3。

### 1.383 parked-live の音楽ウィンドウで Norm のゲインが鍵盤の明るさに反映されない — HarmNet 鍵盤の設計レビューで判明 (2026-10-12)

音楽ビューの鍵盤は、Norm (ラウドネス正規化) の適用ゲインを明るさ (presence) に反映する。通常のフルスクリーンの描画
(`src/ui_fullscreen.rs` の音楽ビュー) は `normalize_ui_state_for_player(...).applied_gain_db()` を渡すが、
parked-live の音楽ウィンドウ (`draw_parked_live_music_window`) は `music_spectrum.draw(ui, rect, 0.0, ...)` で 0dB を
渡しており、park / 復帰で鍵盤の明るさが変わる (設計レビュー GPT-6.1 Sol の指摘、コードの参照のみで実機未確認)。
HarmNet 化の前から同じ式なので、今回の変更で生じた差ではない。
- 直し方の案: parked-live でも既存の `info.normalize_ui_state.applied_gain_db()` を渡す。detached の描画経路に触れるので、
  凍結ルールの手続き (双方の合意と `docs/detached-rework-plan.md` §11 への記録) が要る。
- 経緯: `docs/music-keyboard-harmnet-plan.md` §10 / §12 (P4)。

### 1.381 自動テストが一時フォルダーを消せずに %TEMP% へ大量に残す — Everything が応答しなくなった件の調査で判明 (2026-10-14)

- 状態 (2026-11-30、統括が数えた): **テスト側の原因 (開いたままの handle) は未対応。ただし 2026-11-15 から run-heavy が子の TEMP を `G:\home\mimageviewer-tmp\<実行ごと>` に向け、終わるとフォルダーごと消すので、run-heavy 経由のビルド・テストでは %TEMP% に残らなくなった** (11-30 の G: 側は実行中の 1 つだけ)。11-30 の %TEMP% 直下の `.tmp*` は 125,778 個で、11-13・11-14 の 2 日で約 11 万個 (TEMP を移す前)。11-20 以降は約 3,900 個で、うち約 3,400 個は空のフォルダー、残りの多くは mIV のテスト用データ (`cache`・`logs`・`books` など)。run-heavy を通らない実行 (別の作業ツリーで直接流したテストなど) の分と見ている (推定)。

利用者の Everything (約 2,860 万件) が頻繁に応答しなくなった件を調べたところ、`%LOCALAPPDATA%\Temp` に 1,475 万件 (全体の約半分) があり、大半が mIV のテストが残した `.tmpXXXXXX` フォルダー (約 77 万個、中身は設定 DB 一式や `cache`・`logs`) と `mimageviewer_*_test_*.db` (約 8 千個) だった (Everything の検索で設計担当が確認)。9 月より前 19.7 万、9 月中 約 18 万、10 月に入って約 40 万と、テストを流すたびに増えていた。
- 推定原因 (未確認): テスト終了時の一時フォルダー削除は走るが、DB やログのファイルが開いたまま (process 全体の共有 handle、worker、logger 等) だと Windows では消せず、`TempDir` の削除失敗が黙って無視される。
- 2026-10-14 に利用者の了承を得て、1 日以上前で中身が mIV のテスト用データに見えるもの (フォルダー 691,724 個、ファイル 7,281 個) を削除した。Everything の除外に Temp を追加済み (利用者)。
- 対応案: 開いたままの handle を閉じてから消す、テスト終了時に削除できたことを検査する、test-full の後に残った一時フォルダーを数えて増えていれば知らせる。

- 追記 (2026-11-14、統括): 再発。並行セッションの全件テストが時間切れや揺れで落ちる件の調査で、`%TEMP%` に約 45 万件 (`.tmp*` が 447,367 件、`mimageviewer*` が約 1 万件、最古は 11-04) あった。利用者の了承を得て、1 日より古い 368,340 件を削除した (失敗 0、ジャンクション 0)。残った「1 日以内」の 103,731 件は、11-13〜14 の 1 日で増えた分で、複数のセッションが lib 全件 (nextest) を並行で何度も流したため。nextest はテストを 1 件ずつ別プロセスで動かすので、プロセスの終わりで drop されない一時フォルダ (std::process::exit・panic の abort・時間切れの kill・tempdir の into_path / keep など) が残る経路を洗う必要がある。対策の優先度を上げる (P2): テストの一時フォルダを TEMP 直下ではなく作業ツリーの target 配下 (例: `target/test-tmp/<run>`) に作り、test-lib-full.ps1・test-full.ps1 の開始と終了でまとめて消す形が、個々の漏れを直すより確実。あわせて、全件の後に残った一時フォルダの数を数えて記録する。
### 1.380 計算した高さと実際の中身の高さが食い違うパネルの残り — 再発防止の監査で判明・コード調査 (2026-10-13)

静止画 HUD の「…」でスクロールバーが出た件 (利用者の報告) を受けた全パネルの監査で、直さずに残したもの。根拠と式は [docs/calculated-panel-height-audit.md](calculated-panel-height-audit.md) の残件節。いずれも実機での発生は未確認。
- クリップボード取り込みの画像選択: 失敗カードのエラー文が折り返すと、固定の仮想行の高さを超える。
- 見開きの調整メニュー: 保存した基点の名前がとても長いと、固定の本文の高さに収まらない。
- テキスト注釈の右の詳細: 小さい画面でクリック吸収の範囲と本文の高さが食い違う。左の一覧の最低の高さ、切り取り・表示トリムの枠の予算も候補。
- 本の構成の編集画面の右側の行の重なりは、§1.242 の組の作り直しの中で直す (ここでは扱わない)。

### 1.379 補正レイヤーで、マウスで図形を動かしている間にキーで動かすと、取り消し・Esc・保存の順序が食い違う — §1.372 の実装前調査 (2026-10-12)
- 状態: **未着手 (時期未定)**。§1.372 の範囲外として分けた (coordinator 判断 2026-10-12)。
- 内容 (コードの参照、実機での再現の主張ではない): 補正レイヤー (ローカル調整) の図形をポインタで操作している最中に、キーで移動・回転すると、(1) 履歴に別操作が混ざる (key entry が S0→S2、pointer entry が S1→S2)、(2) 次のポインタ更新が開始時の DragState.base から結果を作るのでキーの変更が上書きされる、(3) Esc で確定済みのキー変更が画面だけ消える、が起こり得る。経路: `ui_adjustment_panel.rs` の `update_selected_local_adjust_shape` / `apply_local_adjust_shape_drag_from_canvas` / Esc 処理、`undo_ops.rs` の `set_local_adjust_layers_for_idx_with_undo`。
- 案 (worktree mimageviewer-nextfix の docs/page-adjustment-owner-plan.md §9 に根拠と候補): ポインタを押したままでもキーを受け付け、別操作の受理の境界でそれまでのポインタ変更を確定して継続の基準を更新する。判断点は交互入力の Undo の粒度と Esc の取消範囲。ポインタ中のキーを拒否する案は、できる操作が減るので採らない方向。

### 1.354 既存の画像経路の EXIF 読み取りで、小さい入力から大量のメモリを確保しうる — 次の版の音声ジャケット (§1.347) の独立レビューで発見 (2026-10-08)
- **状態: 今後検討 (利用者 2026-10-08)**。
- 出典: §1.347 (音楽のジャケット画像) の独立実装レビュー P1。音声の埋め込み画像の経路は、専用の有界な Orientation 読み取りに置き換えて対処済み (next-audio-art、`docs/audio-album-art-plan.md` §20.1)。既存の画像経路は同じ parser を使ったまま残っている。
- 内容 (コードの参照): 固定版 `rexif 0.7.5` の `tiff.rs::parse_ifds` は sub-IFD の entry を集約して展開するため、参照先が繰り返し指される EXIF では、入力サイズに比べて出力の entry 数と割り当てが大きくなりうる。JPEG prefix の 16MiB 入力上限はあるが、展開後の entry 数の上限ではない。
- 到達する経路 (コードの参照): `thumb_loader.rs::read_exif_orientation_from_bytes` (直接 `rexif::parse_buffer`)、同ファイルの `read_exif_orientation_from_file` → `exif_reader.rs::read_rexif_from_path`。通常 / ZIP / verified-source のサムネイル、全画面の `app.rs::start_fs_load` → `canonical_image_loader.rs` の Still 分岐、音声・動画の同名画像、メタデータ / 類似画像 / book / image-cache にも同型の呼び出し元がある。
- 規模の見積り: レビュー担当の見積りで約 60KiB の入力から約 2,500 万 entry・Vec header 約 1.8GB。固定版のソースからの見積りで、製品を起動して測った値ではない (未確認)。
- 方針候補: Orientation だけが要る経路は §1.347 の有界な読み取り (IFD0 の inline SHORT だけを読み、参照を追わない) を共通化して使う。EXIF の全項目を表示する経路は、entry 数・展開深さに上限のある読み取りへ置き換えるか、`rexif` の更新・差し替えを検討する。
- 規模 / 優先度: Medium / P3。

### 1.395 窓が大きすぎると Surface::configure の寸法超過で落ちる — 残りは動画 overlay の同型 1 件 (2026-10-18)

- 状態: **本体・別ウィンドウの修正は master に取り込み済み** (`0f290c222`、設計担当の隔離 data-dir での画面操作確認は `57217ad0a`、2026-10-20 に節を整理)。
  `vendor/egui-wgpu` の `Painter` が surface を付ける全 viewport の HWND に device 上限 (8192) の外寸制約を持たせ、超えた窓は縮めてから configure する。
  詳細は `vendor/egui-wgpu/PATCHES.md`・[detached リワーク §11](detached-rework-plan.md)、発端の観測の訂正は [段7検証記録](egui-0.37-stage7-verification.md)。
  仮想デスクトップが物理 8192 を超える多画面は開発機に無く、その環境での実機確認はできていない。
- 残り (同型の候補、コード上の判断・未再現): 動画 native presenter の overlay (`src/video/native_presenter/overlay_gpu.rs` が既定上限 8192 の
  別 device を作り、`NativeEguiOverlay::configure` は寸法の上限を見ない) も、窓が 8192 を超えれば同じ検査に当たり得る。`Painter` を通らないので
  今回の制約は効かない。通常は本体窓・モニター寸法に従うので優先度は低い。
- 見送り: device 上限を adapter の実上限 (DX12 で 16384) まで上げる案は、egui の `max_texture_side` (font atlas・画像 texture) も変わるため採らない。
- 規模 / 優先度: Small / P3 (残りの overlay 分)。

### 1.389 全件テストを別の重い処理と並行すると、変更と無関係なテストが毎回違う組み合わせで落ちる — v4.7.1 作業中の記録 (2026-10-16)

- 観測 (このセッションの全件実行の記録。単独で再実行するとどれも成功):
  - ページめくり D2 のブランチで本体 lib 全件を 3 回回したとき、3 / 2 / 1 件が落ちた。別の作業ツリー (§1.387) でも
    同時に全件テストが走っていた時間帯。落ちたのは `detached_native_video_navigation_syncs_main_selection` (worker 未完了)、
    `streaming_drain_and_reacquire_between_frames_do_not_restore_local_view` (AcquiringRemote のまま)、
    `abort_on_cancel_returns_interrupted_immediately` (218ms で時間上限)、
    `finite_source_reaches_end_after_filling_the_live_window_without_a_next_fetch` (producer 完了待ち timeout)、
    `startup_configuration_away_back_then_normal_stop_cannot_reuse_old_marker` (scan marker 不一致)、
    `incremental_reconcile_uses_existing_supervisor_watcher_without_new_fulls` (similar array の base publish の `MoveFileExW` がアクセス拒否 → 120 秒で timeout)。
    記録の正本は [page-turn 計画 §27](page-turn-animation-plan.md) の D2 検証記録。
  - §1.387 を master へ取り込んだ直後 (`578c0bced`) の全件で 5 件が落ちた。別の作業ツリーで Codex がビルド中だった。
    すべてページめくりの実時計を使うテスト: `page_turn_mainwindow_submits_visible_vacant_leaf_both_directions`、
    `permission_service_handlers_pdf_zip_automatic_and_composed_turn_on_receipt`、
    `page_turn_permission_service_vacant_composed_handler_starts_and_completes_both_ways`、
    `page_turn_gap_setting_change_before_repaint_skips_stale_outgoing_at_acceptance`、
    `page_turn_actual_native_roi_roundoff_starts_and_completes_ltr_rtl_forward_backward`。
  - 何も並行しない状態の全体テスト (master `f69942205`・`76aebc18f` の test-full) では全件成功している。
- 見込み (コードの読み): worker 待ち・時間上限・producer 待ち・ページめくりの 5 件は、実時間の上限や実時計の進み具合に
  依存していて負荷で外れる、で説明が付く (ページめくりは `draw_current` が実時計を読むので、遅いフレームで途中の状態を飛ばす)。
  **scan marker 不一致と `MoveFileExW` のアクセス拒否の 2 件は、負荷だけでは説明できない** (独立レビューの指摘)。
- 方針: 実時計に依存するテストは fake clock / 明示的な時刻注入へ移す (ページめくり D4 で時計を型に分けるのに合わせる)。
  時間上限は負荷で変わらない検査 (完了の通知・状態) に置き換える。上の 2 件は、テスト同士が同じファイル・同じ marker を
  共有していないかを先に調べる。assert を弱めない、retry を足さない。§1.321 / §1.334 と同じ系統。
- 2026-10-18 追記 (ClaudeCode、master `155b8dabf` の全件実行): `startup_configuration_away_back_then_normal_stop_cannot_reuse_old_marker` が
  `db.scanned_once_matches(&fingerprint)` の assertion (`src/similar_index.rs` 11083 行) で 1 件だけ落ちた。直前の全件では成功。
  **単独実行でも 13 回中 1 回落ちた** (並行負荷が無くても起きる)。マージは similar_index に触れていない (master との差分なし)。
  「並行負荷のときだけ」という見立てはこのテストには当てはまらない可能性があり、時刻・ファイル時刻の粒度など単独で起きる原因を先に調べる。
- 規模 / 優先度: Small〜Medium / P2 (全件テストの偽失敗でリリース判断が止まる)。

- 2026-10-23 追記分 (`app::section375_tests` の負荷時 15 回中 5 回、`metadata_transfer` と `pdf_loader` の時間依存) は、テスト側の原因を直して
  master に取り込んだ (`751804637`、負荷をかけた繰り返し実行で全部成功)。止まったテストを打ち切って名前を残す §1.420 も同じ取り込みで済んだ。
  上の 2026-10-16 の記録のうち `pdf_loader` の `abort_on_cancel_returns_interrupted_immediately` (218ms) は、この取り込みで直したテストと同じもの。
  D2 ブランチの他の失敗と、2026-10-18 の similar_index (単独 13 回中 1 回) は残っている。
- 同じ負荷試験で、範囲外として残したもの (テスト基盤セッションの報告、2026-10-23。名前と失敗内容は [テスト速度の記録](test-speed-report.md) の負荷試験の節):
  `book_structural_op` 系 2 件、`close_return` 1 件、`still_window_mode_key_tests` の AcquiringRemote 系 17 件 (`left: AcquiringRemote` のまま)、
  clipboard の deadline テスト (300 秒で打ち切り)。どれも負荷をかけたときだけ落ち、負荷の無い実行では成功。

### 1.334 `zip_loader::tests::shared_directory_cache_reparses_when_the_archive_identity_changes` が全体実行でまれに落ちる — テスト側の共有キャッシュ (2026-10-05)

- 観測: next-file-ops (570587339) を master へ取り込んだ後の `cargo test -p mimageviewer --lib` 全体 (10,631 件) で 1 回だけ失敗。`the changed archive identity must be cached` (src/zip_loader.rs の `slot_for_path_for_test` が None)。単独で再実行すると成功。テストは 2026-09-07 からあり、今回の取り込みで変わっていない。
- 見込み (コードの読み、未確認): プロセス共有の `ARCHIVE_DIRECTORY_CACHE` を並行する他のテストも使うため、書き直し後の読み込みと slot の確認の間に、別テストの追い出しや clear で slot が消える。
- 方針: テストごとに独立したキャッシュ実体を使う (他のテストと同じ global を共有しない)。assert は弱めない。
- 規模 / 優先度: Small / P3 (全体テストのまれな偽失敗)。

### 1.322 初回起動直後に Windows のメモリ使用量の報告 (RADAR_PRE_LEAK_64) が出る — Sandbox 記録 (2026-10-03)

- 観測 (サブPCの Windows Sandbox、利用者が確認): v4.3.0 の単体exe版を日本語を含む APPDATA で初回起動した約 26 秒後に WER 1001 `RADAR_PRE_LEAK_64` (P1 mimageviewer-core.exe 4.3.0.0、ダンプなし)。クラッシュ・ハングではなく、mIV は応答を続けて正常終了。インストール版の初回起動では出ていない。
- 2 回目の配布ビルド (告知修正後) でもサブPCの自動計測で再度出た: 日本語 APPDATA の単体exe版を起動して約 29 秒後に 1 件、Fault bucket は前回と同じ 2116605665071906769 (type 5)、ダンプなし (WER\Temp は収集時点で消えていた)。初回・2 回目のインストール版起動では両ビルドとも出ていない。mIV は応答を続け 1.0 秒で正常終了。
- 推測: 初回の展開 (AI モデル・ONNX Runtime・EffeTune など) と起動処理が重なって、確保済みメモリがしきい値を超えた。発生条件の違いは未確認。
- 設計決定 (2026-10-05、利用者指定): core のみを計測する。EffeTune / DLL / exe の launcher 展開は core 起動前で、core の private bytes には含まれない。launcher logger / ログ受け渡しは追加しない。上記のメモリ増加原因は推測のままで、計装を追加しても RADAR の原因特定・修正とは扱わない。
- 実装済み (2026-10-05、独立レビュー待ち): core の startup milestone と AI runtime / EffeTune / PDF pool / Susie init の begin/end に `process_memory` を追加。private commit / working set / peak working set / pagefile commit charge、PID、stage を記録し、perf 有効時だけ起動する 1 秒周期 sampler は core 起動から 60 秒で終了。初期化順・機能は変えない。正本は [ui-responsiveness.md §6.2](ui-responsiveness.md#62-core-の起動メモリ診断-1322)。
- 自動検証: `perf::memory::tests` 2 件、AI runtime `init_owner_` 6 件、`python scripts/test_analyze_perf.py` 64 件成功。通常 / portable の core `cargo check`、`cargo fmt --check`、`git diff --check` 成功。メモリ API テストの計測対象は unit test process で、製品の起動観測ではない。
- Codex P2/P3 対応 (2026-10-05、709e99426 の独立レビュー指摘): sampler の毎秒 flush を削除し、通常運転は既存の UI update 内の約1秒周期 flush を利用。正常終了時の flush が従来なかったため、利用者 / ClaudeCode の指定により UI ループと既存 shutdown 完了後の共通経路で1回 flush を追加。session に UTC Unix milliseconds / 対応する相対秒と、取得成功時の core 作成時刻を追加し、`memory` 解析器は各 sample の UTC を表示 (旧ログの相対表示は維持)。
- 追補の自動検証: `cargo test -p mimageviewer --lib perf::` 15 件、Python 解析器 66 件成功。通常 / portable の core `cargo check`、`cargo fmt --check`、`git diff --check` 成功。`build-dev.ps1 -PreserveRuntime -WaitForOtherBuildsMinutes 0` も正常プロファイルの core / remote / EPUB worker と VCRT PE 検証が成功 (core 増分ビルド 1分56秒、起動なし)。clock のテストは非ゼロの相対時刻との対応・FILETIME の変換・unit test process の作成時刻を検証し、Python は有効化前後の UTC 換算と旧 session ヘッダーを検証した。正常終了の flush 位置はソース確認で、製品を起動した採取検証ではない。
- 次の一手: 利用者の初回 Sandbox 環境で単体 exe を `.\mimageviewer.exe --perf-log` として起動。launcher の展開後に core の PID / StartTime (UTC) を記録し、**core の StartTime から少なくとも60秒**経過後に正常終了する (launcher 起動からの60秒では不足しうる)。launcher が `--perf-log` を core に転送することをコードで確認済み。WER 1001 の TimeCreated (UTC) と本文も保存し、`%APPDATA%\mimageviewer\logs\perf_events.jsonl` の session PID / 作成時刻を同一実行として照合する。`python scripts/analyze_perf.py <log> memory` の UTC / stage と `startup` で WER 時刻を比較する。設定の性能ログ ON はモデル / Susie worker 展開後の有効化なので、初回の全区間を採取するには CLI を使う。上記26秒 / 29秒は利用者の launcher 起動基準の観測で、JSONL `t` の core 基準とは区別する。今回の実装担当は製品起動・RADAR 再現を行っていない。

### 1.321 search_metadata_e2e の負荷時失敗 — 初期化漏れ修正済み、強負荷での別失敗は未解決 (2026-10-04)

- 観測: v4.3.0 の 3 回目の配布ビルド (master a924081e5/ebb86ebb7) の全体テストで、`tests/search_metadata_e2e.rs` の 9 件が `tests/common/mod.rs:294` の `wait_until timed out after 10s: initial scan for favorite ...` で同時に失敗。同じファイルを単独で回すと 14 件すべて 6 秒で通った。1 時間前の配布ビルド (6b2bc99c9) でも通っていた。差分は告知と文書だけで、索引の処理は変えていない。
- 確定した原因: 共通 fixture がアプリ起動時の Susie 初期化を行っていなかった。
  起動スキャン変更で追加された `fts_scan_extensions()` が走査指紋作成時に process-global
  `get_pool()` を呼び、統合テストではライブラリに `cfg(test)` が付かないため、本番用の
  5 秒 fallback を待つ。新規プロセスの計測で `initial_scan_done=false`、
  `in_full_scan=false`、pool 未作成が 5.004 秒続き、その後の walk / ingest / commit / reload
  は 33 ms で完了した。明示的に無効として初期化した対照では 62 ms で terminal に到達。
- 修正: fixture と両 indexer 起動 helper で無効の Susie pool を process ごとに一度だけ
  準備し、初期化と走査の組合せを除いた。実設定の読み取り、worker の起動・展開はない。
  初回待ちの上限は 10 秒のまま。完了フラグだけでなく typed な Full 成功を確認し、
  timeout に manager / supervisor の状態、進捗、pool の有無、reader 可視件数を付ける。
- 確定と推測の境界: 修正前の強負荷試験では同じ初回 10 秒失敗を再現、修正後は消えた。
  診断付き対照では9件同時失敗を再現し、8件は before-walk、1件は遅れて ingest に入った。
  fallback 成立の5.411秒後ではなく約10.411秒まで一部の待機者が進まなかった。
  `get_pool` の相対 timeout 反復と fallback 時の notify 不在が追加待ちを許すが、
  その実行の各 Condvar wakeup は記録していない。テストをこの fallback に依存させない。
  元の build #5 には状態ログがないため、その9件が停止した厳密な段階は未確定。
  writer / I/O semaphore / activity gate / 再構成 worker は各 manager の所有であり、
  別テストの索引と共有する scan gate / HDD 直列化 / debounce はこの初回経路にない。
- 残件: 8プロセス並行 × 32 test threads の修正後80実行では、初回10秒 timeout は0、
  別の非ゼロ失敗は7実行（初回 Full の Failed terminal 2件、watcher の8秒待ち5件）。
  後者は上限を延ばしたり成功条件を緩めたりせず残した。Failed の具体的な I/O エラーと
  watcher の受信 / 反映経路を切り分ける。追加のログ付き80実行では初回10秒 timeout は0、
  Tantivy 書き込み時の `Access denied (os error 5)` が3件（Full Failed 2件、直接batch 1件）。
  permission error の発生元と watcher の残件は未確定。稀な I/O 失敗への自動再試行は足さず、
  次の担当はログをもとに OS 側の干渉 / 書き込み経路を調べ、必要なら再走査・再起動で
  再生成する割り切りを設計担当・利用者へ相談する。
  全失敗の解消や製品の starvation が証明されたとは扱わない。
  詳細・実行数・ログは [起動スキャン計画 §11.11](startup-index-scan-plan.md#1111-search-e2e-の初期化漏れと負荷検証-2026-10-04)。
- v4.3.0 では、この 9 件以外の全テストが通っていたこと、単独で通ることを確認したうえで、`-SkipRustTests` で配布物を作り直した (例外扱い)。

### 1.320 検索結果の取り込み中に UI とサムネイル処理がそろって約 0.8 秒止まる — perf smoke (2026-10-03)

- 観測: v4.3.0 配布前の perf smoke 1 回目 (利用者操作、release build 6b2bc99c9)。Ctrl+G 検索の結果を受け取っている最中の frame n=1843 で update 844 ms、うち OtherWorkerPolls 817.6 ms。thread cycles は約 14 ms 分しかなく、UI スレッドは計算せず待っていた。同時刻にサムネイル worker 8 本が `load_phases` の unaccounted 791〜822 ms (decode 本体は 19〜40 ms)、perf イベント全体にも約 801 ms の空白がある。ログ: `target/release-verification/v4.3.0-perf_smoke-perf_events.jsonl`。
- 2 回目 (起動後 1 分待ってから同じ操作、`...perf_smoke2-perf_events.jsonl`) では再現しなかった。起動時の索引照合は 1 回目でも 0.8〜0.9 秒で終わっており、起動時スキャンとの重なりではない。
- 第二意見 (Codex xhigh、read-only): 関係する関数 (`spawn_search`、検索イベントの poll、結果の取り込み、タグ候補 SQL、通常 / perf ロガー、`load_one_cached`) は v4.2.0 から変わっておらず、e9b5f36b7 の索引所有設計に原因の根拠はない。第 1 候補は通常ロガーの共用 mutex を持ったままの同期 `write_all` + `flush` ([logger.rs:238](../src/logger.rs))。UI の結果取り込みとサムネイル成功時の両方が通るので、同時の待ちを 1 つで説明できる。次点は OS / プロセス全体の停止、結果取り込み時の同期 SQL ([global_search_ui.rs:1912](../src/global_search_ui.rs))。いずれも待ち先を記録していないため未確定。
- 次の一手: 通常ロガーの mutex 取得待ち・保持時間・`write_all` 時間を保持者 tid 付きでメモリに記録し、OtherWorkerPolls (details_meta / 検索 events / 結果取り込み / タグ prewarm / 動画 pin) とサムネイルの未計測区間を wall time と cycles の対で分ける。再測定時は OS トレース (待機スタック・ディスク I/O・hard fault) を添える。
- 計装実装 (2026-10-04、`next-perf-stall-instrument`): `--perf-log` 有効時だけ、通常 / perf logger の wait または hold が50 ms以上なら `log.slow_io` に tid・呼出元・待ち開始時の保持者 snapshot・write/flush/rotation（perfでは診断出力）の内訳と実区間を残す。再帰を避ける128件の固定配列方式で、登録/排出ともキューのtry_lockを1回だけ試す。登録競合/飽和等の欠落は `diagnostic_dropped`、排出競合は記録を保持して後続perf書込に回す。OtherWorkerPolls が50 ms以上なら `ui.other_worker_polls_breakdown` に排他的な段別 wall/cycles を出す。`thumb.load_phases` は raster提供・stats・通常/perfログの時間を分離し、prefill DBはraster提供内、catalog DBは既存cache_save内として二重計上しない。
- レビュー反映 (Codex P2/P3、2026-10-04): perf mutex内の診断キュー出版待ちを上記try_lock方式でなくした。解析器はouterのprev_update_msとinnerのupdate_breakdownを同じnで併記し、末尾perf出力等でouterだけ820 msとなるフレームも閾値500 msで報告する。UIの外枠は既存markのcyclesを共有し、空pollでは追加cyclesを読まない。thumbは候補別wallと全体total_cycles（成功時2回）を測り、未計測の候補別cyclesをゼロとして出さない。
- 次回の読み方: `python scripts/analyze_perf.py <log> hitches --ms 500`。フレーム番号のUI内訳、重なるlogger wait/holdと保持者tid、複数thumbのnormal_log/stats/offer_raster/prefill_db、全イベントの空白を並べて見る。通常loggerの約800 ms hold/write/flushとUI・thumbのwaitが揃うかをまず確認する。snapshotは待ち開始時だけなので交代した保持者は区間イベントで照合する。長いtag/pinなら同期SQL経路、どの計測にも出ない低cyclesの同時空白ならOS traceへ進む。行順は遅延出力で前後し得る。キュー欠落や後続書込のない終了時の未出力もあるため、診断なしを「待ちなし」と扱わない。機能変更・原因修正は未実施、再発時の検収は未完了。詳細は [UI応答性の計装一覧](ui-responsiveness.md#恒久的に使える計装)。
- v4.3.0 は記録のうえで出荷 (1 回だけの観測で再現せず、退行の根拠なし)。

### 1.332 runtime 以外にも、古い版・古い生成物が残り得るキャッシュ — §1.331 の棚卸し (2026-10-05)

- 出典: §1.331 (旧 runtime 版の削除、2026-10-05 master 0bb1b8afc、利用者が開発機で確認) の実装担当の棚卸し。§1.331 / §1.316 は完了して削除した。
- 今回の「今の版だけ残す」ルールに含めなかったもの (それぞれ別の所有者で保持方針を決める):
  - `vst3/hosts/<host+CRT SHA256>` は旧hashが残る。host抽出／実行中bridgeのownerでcurrentと読手を確定する必要があり、runtime配下の清掃には含めない。
  - `addons/editing/packs/<pack-version>` と `downloads/<zip>.partial` は利用者が取得する追加パック。active pointer／font・model読手／download再開を持つため、別途保持方針を決める。
  - `tensorrt-engines/<model-kind>` 内のTensorRT/ORT生成cacheはモデル・GPU・precision等のhashに依存する。複数の有効なvariantが共存するため「currentだけ」を適用しない。pack本体は固定の`tensorrt/`でありmIV版別世代ではないが、manifest asset名のzip／`.partial`が変更・再開用に残り得るためinstaller ownerで別途検討する。
  - `archive_cache/<hash前2文字>/<path-hash>/<basename>.zip`、`epub_cache/<hash前2文字>/<path-hash>/<stem>.g<id>.pdf` は閲覧元ごとのcacheで、既存のcache管理を使う。「current版だけ」のruntimeルールには含めない。
  - Susie32 exe、PDFium、ORT DLLはdata-dir直下の固定名、埋込みmodelは`models/<filename>`で置換するためmIV版別世代ではない。廃止model名は残り得るが、外部/追加modelと区別するmanifestが必要。
- 規模 / 優先度: Small〜Medium / P3 (vst3/hosts は host 更新のたびに増えるので最初に見る)。

### 1.315 EPUB 変換のパス解決で残した 3 件 — コード調査 (2026-10-01)

- 出典: v4.3.0 の「unsafe archive path: /titlepage.xhtml」修正 (5ch で別々の利用者 2 人が報告、ZIP 直下の OPF で相対参照に `/` を付けていた) の第二意見 (Codex xhigh) と実装担当の棚卸し。修正内容と解決規則は [EPUB 計画 §4.5.1](epub-pdf-integration-plan.md#451-ワーカーのパス解決-v430)。
- 残した 3 件 (いずれも利用者からの報告はなく、該当する本は未確認):
  1. `xhtml_info` が `<base href>` を見ていない。ブラウザの effective base と食い違うと、直接画像の判定や寸法推定が別ファイルを使い得る (EPUB 3.3 では `<base>` は非推奨で禁止ではない)。
  2. 大文字小文字だけが違う ZIP 名を Windows へ展開すると同じファイルになるが、衝突を検出していない。
  3. 生成する `_miv_print_*` / `_miv_reflow_*` が既存メンバーと同名だと上書きする。

### 1.284 同じフォルダにある同一内容のコピーへ「編集内容の復元」確認が出てわかりにくい (2026-09-26)

- 出典: 利用者 (開発者本人) が §1.237B R4 の実機確認中に観測。`011_0.png` に★4 を付けてからソート横の更新を押すと、
  「編集内容の復元」確認が出た。同じフォルダに同一内容のコピーが 3 件あった。原因の特定は読み取り専用の Sol 調査
  (ログ: 22.9 秒に★4、28.2 秒の再読込で 3 件検出、28.3 秒に確認表示、利用者が復元を選択)。2 回目に出なかったのは
  3 件が復元済みになったため。仕様どおりの動作 (`docs/edit-content-identity-plan.md` §5、2026-08 からある機能) だが、
  更新の直後に出ると理由がわからない。
- 前提: ★・補正はパスごとに持つので、同じフォルダのコピーに個別の評価を付けることは今もできる。確認は、複製先に
  既に編集があれば出ない。「複製しない」を選ぶと `restore_declined` に記録され、以後は尋ねない。
- **方針 (利用者決定 2026-09-26)**: 条件で判断する。元ファイルが残っていて、コピーが同じフォルダにある場合は候補から外す。
  書き込みは増やさず、後から同じフォルダに置いたコピーにも効く。元ファイルを別の場所へ移した後は、残ったコピーに
  確認が出てよい (機能本来の「移動の引き継ぎ」に近い)。確認ダイアログの題名と説明で「同じ内容のコピーが見つかった」
  ことを明示する。
  - 採らなかった案: 編集時に同じフォルダの同一内容ファイルへ「編集なし」(`restore_declined` 相当) を自動記録する。
    元を移しても尋ねない利点はあるが、編集のたびに記録が増え、後から置いたコピーには効かない。
  - 着手時に詰める: 同じフォルダでコピーを作って編集し、元へ写したい使い方の扱い。ZIP 内など、フォルダ以外の入れ物での
    「同じフォルダ」の定義。
- 同時に見つかった無駄: 更新 1 回で、フォルダ読込とスタック表示の再構成の両方がサイドカー確認 (約 44 ms) を走らせる
  (`start_loading_stack_items` から `begin_sidecar_restore`)。同じフォルダの再構成では採用済みの結果を引き継ぐ。
- 規模 / 優先度: Small〜Medium / P3。

### 1.283 コレクションの手動並びを★順に並べ直す / ブックマーク一覧の評価順 — §1.237B の対象外分 (2026-09-25)

- 出典: §1.237B の設計で利用者が決定 (2026-09-25)。評価順ソートは Collection とブックマークを対象外にした
  ([rating-snapshot-order-plan.md](rating-snapshot-order-plan.md) §0.2 / §0.3)。
- Collection: 手動並びは利用者が並べ替えられるので、評価順ソートの代わりに「★順に並べ直す」の一回きり操作を
  加える案がある。保存済みの manual position をその時点の評価で書き換えるだけなので、collection.db の
  `standard_sort` に新しい値を書かず、v4.1.0 へ戻したときに全 Collection が開けなくなる問題
  (未知の `standard_sort` で catalog 検証が失敗する) を起こさない。操作は Undo 可能にする。
- ブックマーク: §1.237B ではブックマーク一覧の既存の並べ方 (通常の sort と登録時刻順) を残し、評価順の選択肢だけを
  使えなくした。必要なら build worker に完全な評価 facts の読み取りを足す。
- 規模 / 優先度: 各 Small〜Medium / P3。

### 1.279 フルスクリーンで最初に高画質縮小を使うフレームが UI スレッドで約 0.6 秒止まる (2026-09-25)

- 既定の拡大縮小の初回は §1.776 案 A で軽くなった（コード上、未使用の枝の作成を除外。製品 release での効果は未計測）。くっきり拡大 (NIS)・アニメ拡大 (Anime4K) の初回の重さは残る (案 B、§1.776)。
- 重複: §1.87 (セッション最初の拡大で 0.5 秒止まる) と同じ現象。着手するときは 2 つをまとめて扱う (2026-10-21 整理で確認)。

- 出典: v4.1.0 公開前の perf smoke (`perf_events.1.jsonl`、2026-09-25 20:15)。観測は perf ログから。
- 内容: そのセッションで最初の `gpu/lanczos_regenerate` (t=6.65) と同じフレームで、`fs_viewport_breakdown.media_ms`
  が 572.9ms (update 全体 582.9ms)。同じセッションの残り 260 回の regenerate は 50ms 未満で、media_ms>50 は
  この 1 回だけ。初回だけの pipeline / shader 準備と推測 (未確認)。v4.1.0 では `src/gpu_lanczos.rs` の製品経路は
  変えていない (cfg(test) の記録欄のみ) ので退行ではないと判断したが、v4.0.0 の比較ログは残っていない。
- 方針候補: 初回コストの実体を計装で確かめ (pipeline 作成 / shader compile / 初回 buffer 確保のどれか)、
  起動後のアイドル時またはフルスクリーン初回表示の前に worker 側で準備する。UI スレッドで待たない。
- 規模 / 優先度: 原因確認後に見積もり / P3。

### 1.278 複数ウィンドウの静止画で HUD 固定中に Ctrl+↑↓ すると、一瞬 HUD なしの大きさで表示されてからリサイズされる (2026-09-25)

- 出典: 利用者 (開発者本人) が v4.1.0 公開前の実機で観測。
- 症状: 「複数ウィンドウ」の別ウィンドウで静止画を表示し、上下の HUD (上部バー・下部バー) を固定した状態で
  <kbd>Ctrl</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> で前後のフォルダへ移動すると、移動先の画像が一瞬 HUD を除かない
  (画面全体の) 大きさで描かれ、直後に HUD を除いた大きさへリサイズされてちらつく。
- 未確認: フル機能ウィンドウでも起きるか、フォルダ内の ←/→ でも起きるか、ZIP/PDF でも起きるか。原因は未調査。
- 調べる方向 (推測、未確認): フォルダ移動後の最初のフレームで、固定 HUD の予約領域が表示寸法の計算に
  入る前に描いている可能性。移動先 context の初回描画と HUD 固定状態の読み出し順を、第 1 層の PaintRecord
  (初回フレームの画像矩形) で確かめるのがよい。detached 経路に触れる修正は
  [detached-rework-plan.md](detached-rework-plan.md) の構造修正・レビュー規則に従う。
- 規模 / 優先度: 原因判明後に再見積もり / P3。

### 1.262 ポータブル版の複数コピーを同時起動できない (single-instance 名が data_dir で分かれない) — コード調査 (2026-09-21)

- 現状 (コード参照のみ、実機では未確認): single-instance の 4 つの名前 (mutex / activate event /
  open-path pipe / shutdown event) に `_data_<hash>` が付くのは、解決済み data_dir がその build
  flavor の既定と**異なるときだけ** (`src/single_instance.rs` の `data_dir_namespace_suffix`)。
  portable の既定は各コピー自身の `<exe_dir>\data` (`src/data_dir.rs` の `flavor_default`) なので、
  別フォルダへ置いたコピー同士は、data_dir が別でもどちらも suffix 無しの
  `Global\mImageViewerInstance_portable_v1` を取り合う。
- コード上の帰結: 2 個目のコピーは起動せず、1 個目のコピーの activate event を叩いて終了する。
  起動引数のパスも 1 個目へ転送される (`src/lib.rs` の single-instance 分岐)。保存先が別で DB は
  衝突しないので、排他する理由の無い組み合わせを排他している。
- 現状の回避策: 2 個目を `--data-dir` で自分の `data` 以外へ向ける。既定と同じパスを明示しても
  suffix は付かないので分かれない。
- 方針 (利用者決定 2026-09-21): **portable は常に解決済み data_dir から suffix を導出する。**
  非 portable は現状維持 (既定 data_dir の名前はインストーラの `AppMutex` / shutdown event と
  一致している必要がある)。
- 変更箇所の当たり: `ProcessNames::for_data_dir` / `data_dir_namespace_suffix` の「既定と同じなら
  suffix 無し」を portable では適用しない。基底名の `_portable_v1` はそのまま残し、その後ろへ
  suffix を付ける。portable は launcher を使わないので、launcher の build.rs による定数抽出には
  影響しない。
- 不変条件: 同じコピー (= 同じ data_dir) の 2 重起動排除と、表記違い (相対 / junction /
  大文字小文字 / verbatim prefix) の同一視は維持する (`resolved_data_dir_key`)。4 つの名前は
  必ず同じ suffix で揃える。
- 移行: 不要 (永続データではない)。フォルダを移動すると名前が変わるが、実行中でなければ影響しない。
- 同時に更新する文書: [portable-build-plan.md](portable-build-plan.md) §4.5 の「ポータブル同士の
  2 重起動排除は引き続き効く」を同一コピー同士に限る記述へ直し、§8 の検証チェックリストへ
  「別フォルダのコピー 2 つを同時起動」を足す。利用者向けマニュアルに複数コピーの記述が
  あるかは未確認。
- テスト: `default_data_dir_keeps_all_legacy_names_exactly` は非 portable の契約として残す。
  portable feature 下で「既定 data_dir でも suffix が付く」「別 exe_dir の既定同士は別名になる」を足す。
- 規模 / 優先度: Small / P3。

### 1.260 画像を敷き詰めて表示し、タイル素材の継ぎ目を確認する — 利用者要望 (2026-09-20)

- 出典: 利用者から GrpView (<https://tools.grape-vine.jp/grp_view/index.html>) の「リピート表示」の
  紹介 (2026-09-20)。**タイル素材を扱うときに便利そう**という位置づけ。
- やりたいこと: フルスクリーンで見ている画像を**縦横に繰り返して表示**し、タイル (シームレス)
  素材の継ぎ目をその場で確かめる。加工はしない (継ぎ目を消す処理ではなく、確認のための表示)。
- 他ソフトの状況 (調査は `internal/tile-view-2026-09/10-evidence.md`、2026-09-20):
  - ペイント・ドット絵・3D 系では**標準的**。Krita の Wrap Around Mode、Aseprite の Tiled Mode、
    Photoshop の Pattern Preview (22.0)、Blender の Repeat Image。
  - **画像ビューアでは珍しい**。XnView MP は 0.38 から一覧画面のプレビュー枠で「Draw as tiled」を
    持つが、**メインのビューアには無く、拡大して継ぎ目を確かめられない**という不満が公式フォーラムに
    残っている。IrfanView は壁紙用のタイル設定のみ。NeeView の敷き詰めは背景画像用で別物。
  - したがって **「メインの表示で拡大しながら継ぎ目を見られる」ことが差になり得る**。
    ただし「画像ビューアで唯一」とは書かない (GrpView と XnView MP がある)。
- 決めること:
  - **何を敷き詰めるか**。補正・ポストフィルタ・AI アップスケール・表示トリム・切り取り・回転を
    適用した「今見えている絵」か、元画像か。**表示中の見た目をそのまま敷き詰める**のが自然に見えるが、
    切り取りと表示トリムは「タイルの境界を変える」操作なので、どちらを正とするか決める。
  - **対象の範囲**。単ページのみか、見開き・連結読み・横長分割・比較ビューでも出すか。
    動画・音楽は対象外でよい。ZIP / PDF のページは対象にできるはず。
  - **操作**。拡大縮小と移動を通常表示と同じにするか、敷き詰め専用にするか。
    (XnView MP の不満点が「拡大できない」なので、**拡大とセットにするのが要点**。)
  - **継ぎ目の見せ方**。タイルの境界線や中心の印を重ねる選択肢を出すか。
  - **透過画像**の扱い。市松模様の上に敷き詰めるのか、透過部分も含めて繰り返すのか。
  - **状態の保存**。画像を切り替えたら解除するか、モードとして保ち続けるか。永続設定にするか。
  - **キー割り当て**。CLAUDE.md の方針どおり `KeyAction` へ追加する (`ini_name` / `context` /
    `trigger` / `default_chords` / `ALL_ACTIONS` / 呼び出し側 helper / `docs/keymap.ini.default`)。
  - mIV Remote と F12 別ウィンドウを v1 の対象にするか (対象外で始めてよい)。
- 実装の当たり所 (2026-09-20 のコード確認):
  - **繰り返し描画の前例がある**。透過表示の市松模様が `egui::TextureWrapMode::Repeat` の
    テクスチャを使っている (`src/ui_fullscreen.rs:38148` 付近の `ensure_checker_texture`)。
  - ただし**表示中の画像テクスチャの wrap mode は未確認**。egui はテクスチャ読み込み時に設定が
    決まるので、(a) 敷き詰め用に wrap mode を変えて読み直す か (b) 同じテクスチャで複数のタイルを
    並べて描く かを選ぶ。(b) は枚数が増えると描画が重くなるので上限の判断が要る。
    正本は [display-pipeline.md](display-pipeline.md)。
  - v3.8.0 の余白色は、敷き詰め中は余白が無くなるので見えなくなる。
- 規模 / 優先度: Small〜Medium / P3 (利用者要望。閲覧の不具合より後)。

### 1.252 `request_repaint_after` 同型残件: UI フォントプレビューの debounce 起床再武装 — 未実装 (2026-09-19)

- 出典: Ctrl+G 進捗表示の実装時監査。正本は
  [global-search-progress-and-prompt-provenance-plan.md](global-search-progress-and-prompt-provenance-plan.md) §2.4。
- Ctrl+G の走査件数表示、候補ページごとの進捗、debounce 再武装、worker wake、描画間引きは
  2026-09-19 に実装済み。元の §1.252 を完了項目のまま残さず、監査で見つかった実作業だけを置く。
- 残件: `PreferencesState::mark_ui_font_changed` は変更時に 160 ms の repaint を 1 回だけ要求する。
  `poll_ui_font_tasks` が 150 ms 未満で呼ばれたときに残り時間を再要求しないため、そのパスが先に来ると
  プレビュー生成が次の外部入力まで止まる可能性がある。deadline owner が pending 中は毎パス残り時間を
  再要求する形へ直し、deadline 前の別パスを挟む回帰テストを追加する。
- 規模 / 優先度: Small / P2。Ctrl+G 本体や検索 worker は触らない。

### 1.243 TensorRT ワーカーの決定的な起動失敗の後も、AI 処理のたびに起動をやり直す — 修正済み、残りは確認 (2026-09-15) — v4.0.0 で出荷、残り: 通知の「ワーカーを再起動」無反応の調査・Remote AI 再確認

- 正本: [typed lifecycle owner 設計](tensorrt-worker-lifecycle-plan.md)。修正は `ffeaacfa9` (未リリース)。遅延起動・自動再試行・
  手動再起動・パック導入は `TrtWorkerLifecycleOwner` ([trt_worker_lifecycle.rs](../src/ai/trt_worker_lifecycle.rs)) の単一状態を見る。
  「決定的失敗の後に demand を 12 回流しても起動は 1 回」を含む不変条件はテストで固定済み。隔離ポータブル版での限定実機 5 項目は
  ClaudeCode が PASS と報告 ([結果](../target/section243-verification-20260915/RESULTS.md))。
- 残り:
  - **通知の初期位置で「ワーカーを再起動」ボタンが反応しない観測** (ClaudeCode、隔離ポータブル版)。原因・再現性とも未確定で、
    正本 §13 に記録してある。通知の入力所有 / layer 順を §1.232 と照合する別調査として扱い、解決済みにしない。
  - 任意項目の Remote AI 再確認は未実施 (§1.241 の Remote 結果と自動回帰で代替している)。
  - 署名済みの最終配布物での起動確認は公開工程で行う。
- 規模 / 優先度: 確認のみ / **v4.0.0 出荷前**。

### 1.241 VC++ ランタイムの無い Windows で起動画面のまま応答なしになる — 修正済み、残りは公開工程の確認と Store 再申請 (2026-09-15)

- 正本: [調査記録と修正候補](msstore-startup-hang-vcrt-investigation-20260915.md)。修正は `dd96be073` (未リリース)。
  ①`ort` の失敗経路は upstream の修正を `crates/ort-patched` へ backport、②VC++ ランタイム 4 本を全配布形態で exe 隣へ同梱
  (`vendor/vcrt/provenance.json`、gate は `scripts/check-vcrt-pe-dependencies.ps1`)、③AI 初期化は `AiRuntimeInitOwner` が
  worker 上で 1 回だけ行い UI スレッドは待たない。CLAUDE.md の記述とリリース手順 Phase 3 step 12 も更新済み。
- 確認済み (ClaudeCode が Windows Sandbox と開発機の隔離ポータブル版で観測。記録は
  `target/section241-release-verification-20260915/RESULTS.md`): 配布 3 形態の初回・2 回目起動、DLL を読めない場合に AI なしで
  起動が続くこと、GPU 実機の DirectML / TensorRT / 被写体分離 / Remote AI。**いずれも署名なしの確認用ビルド。**
- 残り:
  - 「Defender 有効 かつ VC++ ランタイム無し」の環境は未確認 (Sandbox では Defender を有効にできない。クリーンな VM が要る)。
  - 正本 §5 の「Store 申請前にクリーンな Windows (Sandbox) で起動を確認する」が、CLAUDE.md リリース手順 Phase 5 step 19 に未反映。
  - **Store 再申請は修正版の正式リリース後。**
- **2026-09-29 v4.1.0 の更新申請も同じ文面で却下** (`10.1.2.10` / "loads indefinitely at launch"、Dell Inspiron 12-5280、
  OS build 26200.8246)。`dd96be073` は v4.1.0 に入っているので、同じ原因とは限らない。原因は未特定・こちらで未再現。
  利用者が Developer Support へスクリーンショット (「起動中…」の下の段階表示)・機種・ログを依頼済み。
  起動画面は startup-init の `IndexerManager::new` 完了まで出続ける (コードの参照、`poll_startup_init`)。
  2026-10-03〜04: v4.3.0 の**署名済み** setup.exe (Store と同じサイレント引数) をサブPCの Sandbox (VC++ 無し) で初回・2 回目起動し、どちらも数秒でウィンドウが出て 600 秒応答した (サブPCのスクリプト記録)。
  2026-10-04 に v4.3.0 で再申請 (版付き直リンク、認定の注意事項で止まった場合のスクリーンショット・ログ・機種・待ち時間を依頼)。次: 認定結果待ち。
- **2026-10-06 追記: 小画面の初回設定が完了できない可能性 (認定端末では未確認)。**
  利用者の今回の依頼では、v4.3.0 も "loads indefinitely at launch" で却下されたとの報告。
  サブPCでの GPU なし Sandbox run の記録
  `C:\miv-sandbox\results\v4.3.0-20261006-172052\shot-*.png` では、約820px高の画面でも
  初回設定モーダルの下端と「開始」が画面外へ出ている (サブPC run の観測。
  `shot-015s.png` は本体一覧と初回設定を表示済みの画像で、エージェントはこの保存画像を参照)。
  コード上も旧 `src/ui_dialogs/first_setup.rs` は高さ制限/ScrollArea が無く、初回設定中は
  `common_modal_dialog_open` が背面のキー/ホイール操作を止める。この状態を認定者が
  「起動が終わらない」と判断したというのが**仮説**で、認定者のスクリーンショット/ログによる裏付けは無い。
  Dell Inspiron 12-5280 の実解像度/倍率も未取得。1366×768、125%倍率なら約1093×614 logical
  となる想定で修正・自動回帰を行う。既存の VC++/ort 修正とは別の問題として扱う。
  対策は本文を viewport 内へ制限して縦スクロール化し、見出しと開始/閉じる操作を固定する。
  同時に起動時/直後の通知・復元経路の長文による操作行の押し出しを監査する。
  監査と描画回帰の記録: [起動時ダイアログの小画面対応](startup-dialog-small-screen.md)。
- 規模 / 優先度: 確認と手順追記 / **P0** (Store の再申請を止めている)。

### 1.234 `settings.db-shm` を削除できず、設定の復元と完全リセットが両方失敗する — 根本原因は修正済み、残り 3 件 (2026-09-13)

- 正本: [設定復旧の設計](settings-recovery-234-231-plan.md)。修正は `405297f29` (未リリース)。`-shm` を掴んでいたのは Remote IPC の
  常設 `LiveFavorites` (`SettingsFavoritesReader`) だった。復元・完全リセットの前に、設定を読む処理の完了と接続の解放を型付きの
  lease で待つ。実 Remote reader を開いた状態での復元 / 完全リセット、UI を止めないこと、失敗後の再オープンはテストで固定。
  使い捨て portable で復元と完全リセットの成功、終了後の退避 / DB / WAL / SHM を検査済み。
  **初期案の「`-shm` の削除失敗を無視する」「`-wal` を先に消す」は採っていない** (接続を閉じれば両方消せるため)。
- 残り:
  - **完全リセットの失敗文言が、実際の被害と合っていない。** 削除ループの失敗は今も一律 `RestoreFailure::Terminal` で、
    世代バックアップだけ消えて現在の設定が無事な場合も「不整合な状態になっている可能性があります」と出る。
  - `RestoreError::Io` に、失敗した操作と対象パスが載っていない (`std::io::Error` のまま)。次に同種の失敗が出たとき、
    どのファイルで止まったかが表示から分からない。
  - §1.231 と共通の、初回起動の live 確認が保留。
- 規模 / 優先度: Small / P2 (復旧経路が全部塞がる P1 の症状は解消済み)。

### 1.231 設定の復元で、来歴用のファイル名 version が「開けるか」の判定を上書きする — 修正済み、残り 2 件 (2026-09-13)

- 正本: [設定復旧の設計](settings-recovery-234-231-plan.md)。修正は `8319a1225` (未リリース)。clean install では preupgrade
  snapshot を作らず、一覧の互換性判定は DB の中身の版 (`content_app_version`) だけで決める。来歴 (ファイル名) は表示用に分離した。
  既存の `preupgrade-vunknown` は「利用不可（新しい版）」になり、実際の版跨ぎで作られた snapshot は従来どおり復元できる (テストで固定)。
- 残り:
  - **全世代が利用不可のときに、初期化導線が読めるか**を確かめていない。偽の行が消えたので誤りダイアログ自体が出なくなる見込みだが、
    結果表示は今も背景を覆う Modal で、この状態を固定するテストも記録も無い。
  - clean install の初回起動の live 確認が保留 (§1.234 と共通。正本の検証記録の末尾)。
- 規模 / 優先度: Small / P2。

### 1.224 一時表示ナビゲーターの未開始クリックが、同passのfocus lossで消える (2026-09-08)

- P2、コード確認済み・実機再現未確認。固定表示OFFでholdキーにより表示している間、
  既存gestureの無い状態からpress/release→focus loss（またはhold release）が同passに届くと、
  `handle_fs_navigator_input` 冒頭の最終focus/現在ModifierHold gateが先行操作まで捨てる。
- duplicate-detection のR4入力修正で発見した既存欠陥。変更前HEADでも同じgateを確認した。
  今回の類似長押し修正に伴う回帰ではなく、別変更として扱う。
- WindowsではRightCtrl/RightShift/RightAltも設定できるため、左右を失うegui event Modifiersだけへ
  置換しない。現在OS levelを偽の過去focus permitで読んだり、gate全撤去で非表示領域を操作可能にしない。
- 設計候補は、viewer-owned navigatorに実描画済みhit領域・表示根拠Fixed/Holdを所有させ、
  次入力のfocused区間で開始し、既存gesture終端と最終表示許可を分ける。未実装・要設計レビュー。
  現在の表示/修飾カスタム、Hold由来のkeyboard owner制約、modal、page/source/close失効を保つ。
- 経緯と範囲判断は [レビュー修正記録](duplicate-detection-review-fixes-20260907.md) の
  「R4 ordered Flat接続の先行レビュー」とその後の範囲訂正を参照。

### 1.0i Remote の寸法 probe を「近傍だけ」にするか — R-23 の残り (2026-08-30)

**一括・並列化は v3.3.1 で済んだ** (R-23)。実ファイル画像の寸法読みが 1 件ずつだった
のを、ZIP (書庫を 1 回開く) / PDF (worker 1 往復) と同じ「まとめて 1 回」へ揃え、
rayon の既定プールで並べた。**答えは 1 つも変えていない** (等価性テストあり)。

**残っているのは「件数そのものを減らすか」という判断で、これは答えが変わる。**
`build_remote_spread_page_groups` は横長ページを境に以降の組み方が変わるので、
近傍だけ読んで残りを後から埋めると、**埋まった瞬間に見開きの組が組み替わる**。

**方針決定 (2026-08-30、利用者判断)**: **B は採らない。** 表示中にページの組が変わるのは
体験として悪い。直すなら **C (永続化)** か、待たせる間の**進捗表示**で体験を改善する方向。

- **A. 現状維持**: 全件読む。並列化で 3〜4 倍速いが件数に比例する。**通常のフォルダでは
  実質ゼロ**なので、当面はこれで足りる。
- **B. 近傍だけ + 非同期補完**: ~~初期応答は一定~~ → **不採用**。横長ページを境に以降の
  組み方が変わるので、補完が届いた瞬間に見開きが組み替わる。
- **C. 永続化**: 一度読んだ寸法を残す。**答えを変えない**のでこちらが本命。
  設計上の論点は「どこへ書くか」— カタログ DB には寸法列があるが、remote service は
  別プロセスなので所有権をどうするか。サムネイル blob を持たない**寸法だけの行**を
  許すかどうかも含めて決める。
- **D. 進捗表示**: 待ち時間そのものは減らないが、無言で固まるのをやめる。C と併用可。

**行が無い条件を正確に**: 既定の `Auto` 方針は「2MB 以上」または「decode+display が 25ms
以上」でキャッシュする。つまり**小さくて速い画像は、一度見た後もカタログ行が無い**。
「未閲覧のフォルダだけの問題」ではない。

**計測について**: 合成ファイル (1200x1800 PNG/JPEG、OS キャッシュ温) では 1 件 32µs、
並列化で 3.28 倍。レビューの実測は初回 454µs/件。**合成の数字を実機の見積もりに使わない**
(過去に 30 倍外している)。NAS のように I/O が支配する環境ほど並列化の効きは大きい。

### 1.0k テキスト注釈の編集が重いのは「毎フレーム全画面を焼き直す」ため (2026-08-30 調査)

**発端**: 利用者から「テキスト注釈の編集が重い。1/2・1/4 解像度にする設定を入れて
しのいでいるが、解像度を落とさずに軽くならないか。R-07 / R-14 でそれが直るのか」。

**答えは直らない。R-07 / R-14 は別サブシステム。** 形は同じ (大きな値を UI スレッドが
持って複製する) だが、直す場所が重ならない。

| | R-07 / R-14 | この項目 |
| --- | --- | --- |
| 対象 | 補正レイヤーのマスク | テキスト注釈 (comic overlay) |
| 触るファイル | `ui_adjustment_panel.rs` / `local_adjust_db.rs` / `edit_bundle.rs` / `sidecar.rs` | `app.rs` の同期ベイク / `crates/comic-core/src/raster.rs` / `comic_overlay.rs` |
| 重さの正体 | マスクの直列化・圧縮・DB 保存、文書の複製 | 全画面のベイク + composite + GPU upload |

#### 何が毎フレーム走っているか (コード確認、[app.rs](../src/app.rs) `ensure_comic_composite_texture`)

編集中 (`text_mode`) は **意図的に同期ベイク**している。非同期にすると、ドラッグ中は
毎フレーム `comic_generation` が進んで常に未完 → 下地 (注釈なし) にフォールバックし、
枠だけ動いてテキストが消える。その退行を避けるための同期である。**この判断自体は正しい。**

同期で走る中身は 4 つとも**全画面サイズ**:

1. `bake_annotation_layers` — レイヤーを画像と同じ w×h で確保して描く (Multiply が混ざると複数枚)
2. `composite_annotation_layers` — 下地と合成してもう 1 枚 w×h
3. `clamp_for_gpu(..).into_owned()` — さらに 1 枚コピー
4. `ctx.load_texture` — w×h を毎フレーム GPU へ upload

`text_preview_scale` (1/2 … 1/8) はこの 4 つ全部を 1/N&sup2; にする。よく効くのは当然で、
**裏を返すと「全画面を焼き直している」ことが重さの全部**ということでもある。

#### 解像度を落とさず速くできるか — できる見込みはある

**ドラッグ中に実際に変わるのは、動かしているオブジェクトの旧位置 ∪ 新位置だけ**である。
下地 (`base`) は `Arc::ptr_eq` が保たれていて変わらない (= 作り直していない)。
つまり全画面を焼き直す必要が無い。

- 部分アップロードの手段は**ある**: epaint 0.33.3 に `TextureHandle::set_partial(pos, ..)`
  (`epaint/src/texture_handle.rs:78`、`ImageDelta::partial`)。確認済み
- 規模は**中**。`bake_annotation_layers` に「原点つきの窓」を渡せるようにする契約変更 +
  composite の窓化 + `app.rs` 側の dirty rect 追跡

**着手前に潰すこと**:

- 影 / 縁取り / ぼかしは幾何 bbox の外へ出る。padding は**推測せず bake 側から出す**
- 窓に重なる他オブジェクトは z 順で焼き直す必要がある (窓に clip して全件通す)
- Multiply レイヤーは画素ごとなので窓化しても結果は変わらない
- 文字の入力・改行は 1 オブジェクトの bbox が変わるだけなので同じ枠組みに乗る

**まだ測っていない。** §1.0 の表にある 70.6ms / 27.7ms は**補正レイヤーの数字**であって
この経路のものではない。着手時に、原寸で 1 フレームのどこに時間が行っているかを先に測る
(4 段のどれが支配的かで、窓化だけで足りるか upload の形まで変えるかが決まる)。

### 1.0 v3.3.0 レビューからの持ち越し — 残っている行だけ (2026-08-29 に判断、2026-09-17 にコード照合)

正本は [docs/review-v3.3.0/README.md](review-v3.3.0/README.md)。R-07 (d) / (b) / (c) / R-11 は v3.4.0 までに出荷済みなので表から外した
(経緯と実測は [briefs/local-adjust-ownership-progress.md](briefs/local-adjust-ownership-progress.md))。
下は 2026-09-17 時点の現行コードで未対応と確認できた行。**いずれも退行ではなく P3。**

| ID | 内容 | 現状 (コードから) |
| --- | --- | --- |
| R-18 | Remote の ZIP 寸法 probe が 64KiB で打ち切る | `ZIP_HEADER_PROBE_BYTES = 64 * 1024` ([container.rs](../src/remote_ipc/container.rs))。段階的な読み足しは無く、読めなければ unresolved として数えるだけ。v3.2.0 は寸法を一切持たなかったので、それより悪くはない |
| R-19 | 360 動画の roll が描画へ渡らない | roll は parse されるが、初期姿勢 (`panorama_initial_pose`) は yaw / pitch だけを返し、shader の uniform にも roll が無い。該当素材のみ。shader 配線 + 実機確認が要る |
| R-12 | detached parked fallback が UI で `parent().is_dir()` | クリック 1 回につき 1 syscall。修正方向は detached の lifecycle 変更 (凍結ルールの対象) で、1 syscall のために所有境界を動かす取引が見合わないと判断済み |
| R-13 | 見開き分割の既定キー 8 / 9 が、環境設定の説明と仕様書に載っていない | `FsSpreadSplitLtr` / `Rtl` に 8 / 9 が割り当て済みだが、[preferences/pages.rs](../src/ui_dialogs/preferences/pages.rs) の説明 (「数字キー 1-5 … 6 … 7 … 0」) と `docs/spec.md`・`docs/page-split-plan.md` が古いまま。文言だけの修正で済む |
| R-16 | サイドカーの読み込み・解析が UI スレッドに残る | 取り込み (import) は worker へ移設済み。残るのは `sidecar_mut` / `tag_sidecar_mut` 経由の同期 `read_to_string` + JSON parse |
| R-22 | 波形の粗いピーク列の 1 chunk が最大 1,800 秒 | `COARSE_BINS_PER_CHUNK = 600` ([seek_strip_wave.rs](../src/video/seek_strip_wave.rs))。途中で譲る仕組みは無い。doc コメントの「60-second chunks」も実態とずれている |
| R-10 | Susie のクラッシュ対象 ID が「エントリ名 + 長さ」止まり | [backlog-on-hold.md](backlog-on-hold.md) §1.141 へ移動済み (検証手段が無い) |

- [review-v3.3.0/README.md](review-v3.3.0/README.md) の一覧は R-09 / R-11 / R-16 を「未着手」のままにしている。上の行に着手するとき一緒に直す。
- 補正レイヤーの保留が detached context と App-global にまたがる 1 件 (BA-7 系) は
  [detached-rework-plan.md](detached-rework-plan.md) 側で管理している。

### 1.7 detached 中の発火面解決の残り (? / トースト / スタック) — BA 報告

- 残り (P3、発火面の window_id 粒度が必要):
  1. **? キーのショートカット一覧**: detached 中にグリッドから開くと FS 用一覧が
     出る。修正には発火元の面情報を consume サイトから通す必要がある。
  2. **トーストの面粒度**: 発火面のビューアを閉じた後に完了したバッチのトーストが
     不可視のまま消える / active detached + main fullscreen 同時表示時に Viewer 面が
     両ビューアに出る (2 値 enum の粒度の限界)。許容中。
  3. **複数ウィンドウ×スタックの理想形**: スタックをクリックするとメイン一覧が
     フラット読書ビューに切り替わる (フル機能と同じ挙動)。理想は「メインは集約のまま、
     窓側だけフラット文脈を持つ」だが、窓が自前のフラット items 文脈 (bundle 化された
     stack 状態) を持つ設計が必要 (複数ウィンドウの bundle 化と同系統)。現行でも
     Shift+↓↑ ジャンプは動作する。
- 優先度: P3。

### 1.9 parked 窓のリソース制御 (サムネ pipeline 停止 / VRAM 合算予算) — 角度⑥送り

- 出典: v2.3.0 角度⑥レビュー (Sol/Terra 一致、docs/archive/review-v2.3.0/sol-angle-reviews.md)。
  いずれも bounded な効率問題でデータ喪失は無し。park/再活性ライフサイクルの構造に
  踏み込むため、リリース直前パッチではなく detached リワーク後続で設計対応する。
  1. **P2: park してもサムネ pipeline が止まらない**: `pause_background_work_keep_current_frame`
     は fullscreen/AI 系のみ cancel し、bundle の `cancel_token` / `reload_queue` /
     `heavy_io_queue` に触れない。park 時点で積まれていたデコードが走り切り、結果
     `ColorImage` が誰も poll しない rx に溜まる (窓の再活性化 / close まで保持)。
     対応案 = park 時に queue を drain (worker pool は殺さない)。ただし Requested 状態の
     サムネが再活性化時に再要求される仕組みの確認が必要 (state が Requested のまま
     queue から消えると復帰後にロードされない恐れ)。
  2. **P2: サムネ VRAM 上限が文脈単位**: `update_keep_range_and_requests` の予算は
     mounted 文脈にしか効かず、parked bundle N 個がそれぞれ上限近くまで保持し得る
     (動画サムネは eviction 対象外なのでフォルダサイズ分)。対応 = 全 bundle 合算の
     予算会計 + cross-bundle eviction (リワークの資源予算ステージ)。
  3. P3: `display_px_shared` が App-global のため、detached 文脈のデコード解像度が
     メイングリッドの表示密度に引きずられる (適用ミスは無し、品質/CPU の無駄のみ)。
- 関連: v2.3.0 で対応済みの境界 = bundle Drop の解放 (角度①でクリーン確認)、
  文脈別 channel/cancel/世代 (P2-9)。

### 1.10 終了時の削除 worker 未調整 — 角度⑤送り (P2、実害小)

- 出典: v2.3.0 角度⑤ Sol P2。数百件削除の実行中に終了すると、実行中の
  IFileOperation チャンクは完走するが後続チャンクは開始されず、部分削除の最終報告と
  完了後クリーンアップ (resume purge 等) が走らない。一覧は次回起動の走査で実態に
  収束するため破壊は無し。対応案 = 終了時に cancel を立てて現行チャンクの完了を
  短時間待つ + 次回起動時の注意トースト。v2.2.0 出荷時からの既存挙動。

### 1.12 detached 静止画窓から音声/動画へのフォルダ内ナビ不可 (メディア昇格導線)

- 出典: v2.3.0 実機検証 §5 #33 (2026-07-10)。別窓 (静止画) で ↑↓ ナビ中、音声/動画の
  アイテムへは移動できない (静止画窓はメディア再生セッションを持てない設計境界)。
  音楽ビュー→画像の方向は移動できるため非対称。ユーザー許容済み (「一旦これでもよさそう」)。
- 対応案: detached リワークの後続ステージで「静止画窓がメディアに到達したらメディア
  セッションへ昇格 (または既存メディア窓へ委譲)」の導線を設計。凍結ルール下では
  症状パッチを入れない。

### 1.13 duration 不明/不正 MPEG-PS のシークバー不能

- 背景: `sample.mpg` で実機確認済み。duration が不明または不正な MPEG-PS は
  シークバーで移動できない。VLC は同じファイルをバイトシーク + PTS 再スキャン方式で
  シークできる。
- 対応案: decode EOF で実尺を学習して `VideoInfo` / HUD の duration へ反映するか、
  duration を信頼できない場合にバイト位置シークへフォールバックする。
- 裁定: v2.2.0 以前から同挙動で、ユーザー裁定により次版送り。優先度 P3。
  final-report 追補 5 の P3 参照。

### 1.17 UI レイアウト崩れ (文字はみ出し / 見切れ) の自動検出 QA (英語対応は当面見送り)

- **決定 (2026-09-15): 英語対応を含む UI 翻訳は当面見送り。** ユーザーは中国語を読めず、
  英語も訳の正誤を一人で確認できる水準ではないため、責任を持てない文言を出さない。
  - GitHub Issue [#2](https://github.com/MikageSawatari/mimageviewer/issues/2) (i18n support) に
    「翻訳の予定なし・バックログの英語対応も保留中で当面不可」と返信し、not planned で close した。
  - 投稿者は自分のフォーク (`HibernalGlow/neoxide`) で簡体字中国語の翻訳層 (日本語原文を
    キーに訳を引き、未訳は日本語へ戻す方式) をコミット済み。継続は MIT の範囲で自由と伝えた。
    質問は英語 / 中国語で受け、こちらは機械翻訳で読む。
  - 下記の QA ツールは日本語のレイアウト崩れにも効くので、英語対応とは切り離して候補に残す。
  - 英語 / 中国語対応をエージェント側から再提案しない。再開はユーザーが言い出した場合のみ。
- 背景: 英語対応 (UI ローカライズ) を検討したが、AlternativeTo は「英語 UI 必須」
  (FAQ: DB 登録アプリは英語対応が必須) のため、日本語のみの現状では掲載できない。
  一方、多機能ゆえに英語 UI を実機で全画面目視 QA するのは負担が大きく、しかも日本語でも
  文字はみ出し / 見切れのレイアウトバグが繰り返し発生している。そこで **まず言語非依存の
  「レイアウト崩れ自動検出」QA ツールに投資**し、日本語バグに即効かつ将来の英語化の
  「目視 2 倍」問題を先に解消する。英語対応の可否はその後に再判断する。
  (2026-07-13 相談。ユーザー方針: QA 投資を先行 → その後に英語対応を再検討。今は別作業中のため別途着手)
- 現状 (確認済み):
  - egui は文字配置時に galley サイズが取れ、painter は clip rect を持つため
    「galley 幅 > 割り当て幅」で見切れを機械判定できる。
  - UI スナップショット基盤 `tests/ui_snapshot.rs` (egui_kittest) が既にある (回帰検出向け)。
  - 文字列は現状ハードコード (i18n 未 externalize)。見切れ計装は現行日本語のままでも動く
    ので、i18n とは分離して先行できる。
- 方針 (QA ツール先行 → 英語再検討):
  - QA ツール (言語非依存・日本語バグにも効く):
    1. **見切れ計装**: 描画時に galley 幅 vs clip/available 幅を比較し、超過した文字列 +
       ウィジェット位置をログ列挙する。全画面を人が見なくても崩れ候補の一覧が出る。
    2. **疑似ローカライズ (幅ストレス)**: UI 文字列を ~1.4x 長い擬似文字列に置換したビルドで
       幅不足のウィジェットを炙り出す (英語が長くなる前提の先行テスト。日本語のままでも
       将来はみ出しやすい箇所を潰せる)。
    3. 既存 egui_kittest スナップショットを併用 (変化検出。最終は差分画像を目視)。
    4. (任意) スクショ自動キャプチャ + ビジョン判定で「切れ / 重なり」を triage。
    - 限界: 得意なのは見切れ / はみ出し / 行あふれ。位置ズレ・不格好な折り返し・パネルの
      重なりは取りこぼしがあり、多少の目視が残る。
  - 英語対応 (QA ツール整備後に可否判断):
    - 前工程 = 文字列の externalize (i18n 化)。
    - AI 一括翻訳 + **用語集** (見開き=Two-page spread 等を先に固定) + 各文字列の文脈付与で
      用語ゆらぎ / 品詞ズレを抑える。
    - **変数整合チェック**: `%s` / `{}` / 改行 の個数・種類が元と英訳で一致するか機械照合。
    - **逆翻訳 QA**: 重要文字列 (削除 / 上書き / 警告 / エラーダイアログ) に限定して英→日へ
      訳し戻し、元日本語と比較する。英語力が無くても意味ズレを検知できる (日本語同士の比較)。
    - 実機確認は見切れ計装 + 疑似ロカライズで大半を機械化し、目視は残差のみ。
    - "English is machine-assisted; feedback welcome" と明示し、OSS の Issue / PR で継続改善。
- AlternativeTo 連携: 英語 UI が入れば掲載可。申請素材 (Tagline / Description の v2.3.0 版
  = 音楽再生 + VST3 入り / Website / Source / License Free+OSS(MIT) / 画像 = icon.png + ss_*.png
  含む ss_music.png / Alternative to = NeeView・MangaMeeya・Leeyes・ZipPla・Honeyview・
  ImageGlass・IrfanView・XnView MP・nomacs・FastStone) は準備済み。GitHub Topics / 英語 README
  サマリ / egui Showcase / awesome-egui PR は UI 言語非依存の枠なので実施済み。
- 規模 / リスク: QA 計装 = Medium (描画経路への hook + 幅バジェット定義)。英語化 = Large
  (externalize + 翻訳 + QA 工程)。QA ツールは日本語バグにも効くため単独で投資回収がある。
- 優先度: P2 candidate (QA ツール)。英語対応は当面見送り (2026-09-15 決定、冒頭参照)。

### 1.21 自動選定した親コンテナ代表サムネイルに編集プレビューを反映

- 出典: v2.5.0 リリース前実機確認 (2026-07-17)。ZIP 内画像を編集しても、親階層の
  ZIP セルで自動選定された代表サムネイルには編集結果が反映されない。
- v2.6.0 で手動ピン経路は対応済み。cascade 解決後の固定 leaf (直接 Image / ZipEntry /
  PdfPage、ネスト ZipDir、変換アーカイブ) は canonical page key を親要求へ渡し、編集
  preview を catalog より優先する。固定 leaf の個別色調補正も注釈前の下地へ適用し、
  保存 / 無効化通知を親セルへ伝播する。
- 残件は **自動代表選定だけ**。worker 内で leaf を選定した後に page key を組み立て、
  対応する編集 preview があれば raw decode / catalog より優先する。自動選定結果と親
  キャッシュの無効化条件も同時に設計する。
- 不変条件:
  - 現行の編集 preview 内容 (erase / local_adjust / conceal / crop / comic 注釈) だけを
    自動選定 leaf へ反映する。自動代表へどの色調補正を適用するかは別途決め、手動固定済みの
    個別色調補正規則を変えない。
  - UI スレッドへ ZIP/PDF 列挙や SQLite 単件照会を追加しない。
- 規模 / 優先度: Medium〜Large / P3。

### 1.31 wndproc の内側で GPU 待ちのある描画をする構造

- 出典: §1.30 の解析 (2026-08-01、Codex Sol の独立レビュー)。**v2.9.1 の範囲外**。
- **進捗 (2026-08-16)**: **§1.31-A は完了、§1.31-B は未着手**。A で vendored eframe に
  per-window / viewport / surface-generation 単位の typed scheduler と about_to_wait 外側
  paint drain を新設し、通常 RedrawRequested、bootstrap、AccessKit、不可視窓の要求済み work が
  message dispatch 中に renderer へ入る経路を除去した。inline 例外は event provenance が
  非ゼロ Resized の InteractiveResize frame と、その親 frame が作る immediate viewport render
  subtree だけ。reducer 11契約、既存 hidden throttle 3件、別 thread の SendMessageTimeoutW が
  RedrawWindow で同期 damage を発生させる Windows process test を gate 化した。
  **A が除去したのは「同期メッセージ自身が GPU 待ちを開始する経路」だけ**であり、外側 paint 中の
  GPU 待ちに後着の同期メッセージが巻き込まれる問題は B のまま残る。
- 何が問題か: winit は `WM_PAINT` 内で `RedrawRequested` を**同期 dispatch** し、eframe はそこで
  `run_ui_and_paint` を直接呼ぶ。さらに Windows の resize では flicker 防止のため意図的に同期 paint
  する。結果として **wndproc の内側で swapchain acquire と Present を行う**。Microsoft も
  `Present` が message-pump thread を待ち得ると明記している。
  main surface は `AutoVsync` / maximum frame latency **1** なので、前フレームが retire しない限り
  次の acquire が待たされる。
- 効果: 窓の owner / z-order / visibility を動かす操作、DWM 合成の切替 (Independent Flip / MPO)、
  device-loss 周辺のいずれかが絡むと、**同期メッセージ 1 通で UI が任意時間停止し得る**。
  Stage 4 で閉じた側 (presenter スレッドが窓を持ったままブロックする) に対し、こちらは
  「UI スレッドが自分の窓のメッセージ処理中に GPU で止まる」。**同じ上位の破綻の別の面**で、
  Stage 4 の pump 分離では届かない。
- Stage 4 以降の運用制約 (維持すること): pump thread では GPU API を呼ばない。held frame の
  再提示にも re-arm 用 `AcquireSync` を追加せず、reader key の維持と producer 側回復を使う
  ([video-architecture.md](video-architecture.md) の `FramePresentationState` 節)。
- 方向 (Codex 案):
  - wndproc は damage / resize / redraw 要求を記録して**即 return** する。
  - 実描画は外側の event-loop 境界へ post して coalesce する。
  - `Idle / Painting / Pending` の単一 typed render state を置き、**再入 acquire を禁止**する。
  - surface acquire は短時間・nonblocking にし、間に合わなければその frame を捨てる。
  - msg / paint depth / wait handle / timeout / Present 前後 / cloak / visibility を 1 つの trace に残す。
  - 同期 `SendMessage` 中に presentation availability を故意に止め、**wndproc が有限時間で返る**
    Windows 回帰テストを追加する。
  - 必要なら eframe / winit / wgpu を vendor patch し、upstream へ最小再現を出す。
- 併せて直す観測の穴: 今回 `ui-heartbeat-watchdog` は生きていたのに `panic.log` へ何も書かれ
  なかった。**active native fullscreen 中は main HWND が隠れていても watchdog を suspend しない**
  ようにする (危険な操作の最中こそ黙る、という現状は逆)。
- **v3.0.0 の判断 (2026-08-13)**: **構造修正は v3.0.0 をブロックしない**。
  - 根拠: この問題が実際に牙を剥いた唯一の事例は §1.30 で、それは **VST エディタの開閉が
    窓の owner / z-order を動かす**ことが引き金だった。v3.0.0 の Web 配信は、HTTP サーバと
    トランスコードを**UI スレッド外**で回すもので、**窓の所有関係にも同期メッセージにも
    手を出さない**。§1.31 の露出面を新たに増やさない。
  - その §1.30 も revert 後は再現していない (上記のとおり保留)。
- **観測の穴は解消済み (v3.0.0 前)**。`ui_heartbeat_should_stay_active_while_hidden`
  ([app.rs](../src/app.rs)) が keep-alive の述語に **mounted media session** (フルスクリーンの
  動画 / 音声、動画→音声モード、`FsCacheEntry::Video`) を含めるようになり、ネイティブ動画
  フルスクリーン中に main HWND が隠れても watchdog が armed のままになる。以下は当時の記録。
- ~~ただし観測の穴だけは v3.0.0 の前に埋める (Small)~~。§1.30 のとき
  `ui-heartbeat-watchdog` は生きていたのに `panic.log` へ何も残らなかった。
  [app.rs:62646 付近](../src/app.rs:62646) を見ると、main HWND が不可視になった時点で
  watchdog を suspend し、**例外は `viewer_session_is_detached_or_switching()` だけ**。
  ネイティブ動画フルスクリーン中は main HWND が隠れるため、**最も危ない操作の最中に
  watchdog が黙る**。keep-alive の述語にアクティブなメディアセッションを含める。
  これだけ入れておけば、次に野生で固まったときにログが残る。
- message-dispatch / render 位相分離は §1.31-A として完了。nonblocking acquire / Present と
  message service latency の上限制約は §1.31-B として後続する。
- **着手順の確定 (2026-08-16、ClaudeCode / Codex Sol 合意)**:
  `§1.85-A → §1.86 → §1.31 本体` の 3 段。根拠と逆順の失敗モードは
  [codex-texture-delivery-test-brief.md](briefs/codex-texture-delivery-test-brief.md) §0。
  §1.31 は frame drop を通常経路にするので、その経路の delta 配送を先に契約化する。
  **§1.86 は障害影響としては P3 のままだが、本項の依存関係上は必須前提**として扱う。
- **前提充足 (2026-08-16)**: §1.86 の単一 delta transaction owner と non-submit outcome の
  finalization 契約が完成し、その上で §1.31-A の位相分離まで完了。通常 frame drop と readiness
  wake を足す §1.31-B は未着手。
- **本体を A / B に分割 (2026-08-16、ClaudeCode / Codex Sol 合意)**:
  - **§1.31-A**: message-dispatch 位相と render 位相の分離。**同期メッセージ自身が GPU 待ちを
    開始する経路**を除去する。vendored eframe だけで完結する (winit / wgpu は vendor しない)。
    ブリーフ = [codex-render-phase-separation-brief.md](briefs/codex-render-phase-separation-brief.md)。
  - **§1.31-B**: presentation と message service latency の上限制約。
    **A を merge しても §1.31 は完了しない**。UI スレッドが外側の paint で GPU を待つ間も
    message pump は止まるため、他スレッドの `SendMessage` は依然ブロックする。A が消すのは
    「同期メッセージが GPU 待ちを**開始させた**」経路だけ。
  - **B の実現可能性は確認済み (2026-08-17、コードで実地確認)**。acquire 側は
    **wgpu の vendor 不要**で組める:
    - `Dx12UseFrameLatencyWaitableObject` の既定は **`Wait`**
      ([wgpu-types instance.rs](https://docs.rs/wgpu-types/27.0.1/))。つまり現状の
      `acquire_texture` は frame-latency waitable object を待ち、wgpu-core の
      `FRAME_TIMEOUT_MS = 1000` で打ち切られても**その結果を捨てて先へ進む**。
    - `DontWait` は doc に「**This is useful if the application wants to wait for the
      waitable object itself**」と明記されており、まさに B の用途。swapchain は
      waitable flag 付きで作られ、handle は取れるが wgpu は待たない。
    - handle への到達経路も public: `wgpu::Surface::as_hal::<Dx12>()` (surface.rs) →
      `wgpu_hal::dx12::Surface::waitable_handle()`。
    - → 設計: 起動時に `DontWait` を設定し、paint 前に `WaitForSingleObject(handle, 0)` で
      非ブロッキング判定。未 signal なら damage を保持したまま `DeferredNotReady` として
      その frame を捨て、signal されたら wake する。**時間窓ではなく OS の事実で判定する**
      ので憲法 5 に適合する。
    - 注意: DX12 専用。backend が DX12 でない場合 `as_hal` は None を返すので、その場合は
      現行挙動へフォールバックする (新しい失敗経路を作らない)。
    - 参考: mIV は既に `MIV_WGPU_FRAME_LATENCY` で `desired_maximum_frame_latency` を
      設定しており ([lib.rs](../src/lib.rs))、native presenter は自前 swapchain で
      `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT` を既に使っている
      ([render_core.rs](../src/video/native_presenter/render_core.rs))。機構は既知。
  - **Present 側は別問題で、これは vendor 不要では閉じない**。`SurfaceTexture::present()` は
    戻り値が `()` で、HAL の FIFO Present は interval 1 かつ `DXGI_PRESENT_DO_NOT_WAIT` 無し
    (`DO_NOT_WAIT` は blocked 時に `DXGI_ERROR_WAS_STILL_DRAWING` を返す契約)。
    厳密に bounded にするなら wgpu / core / hal の patch か render thread 分離が要る。
  - ~~**B は acquire だけ先に閉じて、Present は A 後の実測を見てから判断する**のが妥当。~~
    **2026-08-17 撤回。acquire も先に測る**。下記参照。
- **B は「計測 (B0) が先」に変更 (2026-08-17、Codex Sol の設計レビューで差し戻し)**。
  正本 = [codex-acquire-readiness-gate-brief.md](briefs/codex-acquire-readiness-gate-brief.md)。
  差し戻しの決め手 2 つ (どちらもコードで実地確認済み):
  - **acquire を閉じても message service latency は上限化されない**。非ゼロ `Resized` は
    message-dispatch 中に `on_window_resized` → `configure_surface` を通り、wgpu-hal DX12 の
    `configure` は `ResizeBuffers` の前に `wait_for_present_queue_idle()` を呼ぶ。その中身は
    **`WaitForSingleObject(event, INFINITE)`** (`wgpu-hal-27.0.4/src/dx12/device.rs`)。
    unconfigure / drop 側にも同じ待ちがある。**§1.31-A が残した inline resize 例外は、
    acquire より手前で無期限 GPU wait に入れる。** 「acquire は最大 1 秒」も強すぎた
    (1000ms は frame-latency wait の timeout であって acquire 全体の上限ではない)。
  - **§1.31-A の後、acquire が実害を起こしている証拠が無い**。§1.30 の実スタックが本当に
    この wait だったかも未確定のまま。`configure` の `INFINITE` / acquire / Present の
    3 候補があり、どれが効いているか不明な状態で 1 つを選んで直さない。
  - 旧 acquire gate 案には他に P0 が 4 件あった (ブリーフ §3 に訂正付きで保存):
    `waitable_handle` は `unsafe` で「swap chain が生きている間だけ有効」→ worker へ raw handle を
    渡すのは未定義動作 (`DuplicateHandle` が要る) / UI と worker を同時 waiter にすると signal の
    取り合いになる / §1.31-A の `surface_generation` は handle generation の正本ではない
    (`RecreateSurface` で増えず、`set_window(None)` は全 surface を clear する) /
    immediate viewport は親の pass 内で自前 surface を acquire するので outer gate では捕まらず、
    gate の実体は `egui-wgpu::Painter` の per-surface seam に要る。
  - **API 到達性の結論は正しかった**: wgpu 27 に `hal` feature は無いが native build では
    `cfg(wgpu_core)` で `wgpu::hal` が re-export され、`Surface::as_hal` も public (`unsafe`)。
    mIV の依存構成で `wgpu/dx12` / `wgpu-hal/dx12` が有効、`wgpu-hal 27.0.4` 一つに解決される。
    **acquire handle へ到達するための wgpu vendoring は不要**。
  - **`NativeEguiOverlay` は別の `wgpu::Instance`** (`src/video/native_presenter/render_core.rs`)
    で既定 `Wait` のまま動く。`src/lib.rs` の設定は届かないので、
    「mIV の acquire 全体を直した」とは言えない。
- **§1.31-A 着手前の 2026-08-16 に訂正した認識**
  (前セッションの読み違い。同じ誤りを繰り返さないため履歴として残す):
  - **外側の paint 位相は現在存在しない**。`check_redraw_requests` は
    [run.rs:198](../vendor/eframe/src/native/run.rs:198) `handle_event_result` の末尾と
    [run.rs:396](../vendor/eframe/src/native/run.rs:396) `new_events` から呼ばれ、
    `WinitAppWrapper` には `about_to_wait` の実装が無い (trait 既定の no-op)。
    不可視窓の direct paint を「既に外側」と読まないこと。
  - **`RepaintNow` は resize 専用ではない**。producer は初回 `resumed` (bootstrap) /
    非ゼロ `Resized` / AccessKit initial tree の 3 つで、`EventResult::RepaintNow(WindowId)` は
    理由を失っている。位相を分けるには reason の型付けが要る。
  - **無限 `WM_PAINT` の懸念は撤回してよい**。winit は `RedrawRequested` を送った後に
    `DefWindowProcW(WM_PAINT)` を呼び、これが update region を validate する。
    eframe が描画せず戻っても再送ループにはならない。
  - **厳密な `MARKER_IN_SIZE_MOVE` 限定は採らない**。winit の非公開状態であり、
    取りに行くと winit の vendor patch か全 HWND subclass が要る。A の inline 例外は
    「非ゼロ `Resized`」とする (現行は全 redraw が inline なので、これでも厳密に狭い)。
- **設計時に確定すべき点 (2026-08-16 に追加で判明したもの)**:
  - **`WM_PAINT` 内の同期 `RedrawRequested` だけでは足りない**。Windows の resize では
    [eframe run.rs:121](../vendor/eframe/src/native/run.rs:121) が `RepaintNow` を受けて
    その場で `run_ui_and_paint` を直接呼んでいる (flicker 対策)。同期 paint の入口は 2 つある。
  - **acquire を短くしても Present 側の上限が未規定**。wgpu-core の acquire timeout は
    `FRAME_TIMEOUT_MS = 1000` 固定 (present.rs)。DX12 backend は frame-latency waitable object の
    `wait(timeout)` が返す `false` を捨てて先へ進む (`unsafe { sc.wait(timeout) }?;` で bool を破棄)。
    Present は FIFO なら interval 1 で `DXGI_PRESENT_DO_NOT_WAIT` 無し。
    **公開 wgpu API の設定だけでは短時間 try-acquire にできない**。lower-layer patch /
    waitable-object の明示 readiness gate / 非ブロッキング Present 戦略のいずれかまで設計に含める。
    なお §1.30 の「wait は本当に無限か」は、コード上は 1000ms 上限側と整合する
    (= デッドロックより飢餓)。ただし実際に観測された `WaitForSingleObjectEx` がこの wait かは
    `latency_waitable_object` の設定次第なので、live evidence の項目は開いたままにする。
  - 通常の frame drop は `Skipped` と**別の outcome** (`DeferredNotReady` 等) にする。
    通常動作なので warning 対象ではなく、damage の保持と readiness wake が要る。
  - `Idle / Painting / Pending` を global scalar にすると複数 viewport の dirty 状態を失う。
    viewport ID / dirty set / 最新 resize / surface 世代を持たせる。
  - drop 後に即 repost すると spin する。waitable signal / event / 明示的 scheduler wake で再 arm する。
  - `WM_PAINT` を即 return する際の `BeginPaint` / `EndPaint` または validation 規則を決めないと
    無限 `WM_PAINT` になる。
  - immediate viewport は UI callback 中に同期再帰する
    ([wgpu_integration.rs](../vendor/eframe/src/native/wgpu_integration.rs) の nested 経路)。
    フレーム全体を単純に `Painting` にすると detached / immediate viewport を塞ぐので、
    state の適用範囲を定義する。
  - dropped frame でも `textures_delta` は配送する (= §1.86 の契約)。screenshot request は
    成功まで保持 / 再投入する。
  - Windows 回帰テストは 2 つの性質を分ける: (a) `WM_PAINT` / 同期 message handler が有限時間で
    返ること (b) presentation 不能中も外側 render step と message-pump の service latency が有限で
    あること。ハング防止に raw `SendMessage` ではなく `SendMessageTimeout` を使い、実 DWM stall では
    なく決定的な readiness gate を止めて再現する。
- 規模 / 優先度: **残るのは §1.31-B の上限制約 = Large / P1 candidate (基盤)**。
  watchdog の穴 (Small / P2) は上記のとおり解消済み。

### 1.35 リネーム移行ジャーナルの部分失敗が再試行されない

- 出典: v2.9.1 出荷後の他セッションレビュー (2026-08-01、Codex)。source inspection で確認済み。
- 機構 (仕様判断あり): worker が `panicked` を返したときだけ
  ジョブを `rename_migration_boot_retry` へ戻す。`report.errors` に個別ストアの失敗が
  入った場合はトーストを出すものの、ジョブは完了扱いでジャーナルから消える。一時的な
  DB ロックや I/O エラーだと、編集結果やパス依存設定の一部が旧パスに残ったまま再起動でも
  回復しない。
  - **これは現状のコードコメントが明記している意図的な選択**である
    (「per-store エラーは通常経路と同じ best-effort = 再試行しない」、v2.3.0 角度⑤ 検収時の判断)。
    したがって着手前に「一時エラーと恒久エラーを区別できるか」「再試行の上限をどう置くか」を
    決めること。無条件の再試行は、決定的に失敗するストアで無限ループになる。
  - 移行処理自体は冪等に設計されているので、失敗ストアを保持して再試行する形にはできる。
- 規模 / 優先度: Medium / P2 (仕様判断を先に決める)。もう 1 件あった「UI スレッドでの同期 I/O」は
  v2.10.0 で latest-value worker へ移して close 済み。

### 1.37 トレイ常駐再生まわりの所有境界 2 件

- 出典: v2.9.1 出荷後の他セッションレビュー (2026-08-01、ClaudeCode)。source inspection で確認済み。
  v2.9.1 で「トレイ格納中も再生を続ける」経路を新設したことで、いずれも**この版から初めて
  実際に通る**組み合わせになった。
  1. **P3: 再生継続中に video processor cache を落とす**。
     [tray_integration.rs](../src/tray_integration.rs) の `release_gpu_resources` は
     detached 早期 return より前で `release_idle_pools()` を呼び、その中の
     `processor_cache.take()` は**無条件**である (`hw_frames_pool.clear()` と
     `shared_output_pool.retain(in_use)` は refcount 上安全)。
     ⚠ **呼び出し順自体は v0.9.1 (`287eea9f`, 2026-05-19) からで、v2.9.1 で動かしたわけではない**。
     新しいのは「格納中も再生が続く」ことのほうで、その結果この経路が再生中に走るようになった。
     トレイ格納の瞬間に video processor の作り直しが 1 回入るはずで、実害は小さい。
  2. **P3: 外部 hide 検出が tray 所有権に追随していない**。[app.rs](../src/app.rs) の
     `IsWindowVisible` 追従分岐は `viewer_session_is_detached_or_switching()` だけで heartbeat
     suspension を決め、`sync_media_presenter_visibility_for_tray()` /
     `sync_retained_viewport_visibility_for_tray()` を呼ばない (これらは `hide_to_tray` /
     復帰経路にしか無い)。同フレーム後半の `sync_tray_resident_media_wake()` が**値が変化した
     ときだけ**自己修復するので実害は出にくいが、hide の所有者が 2 つある状態である。
- 規模 / 優先度: どちらも Small / P3。3 件目だった「WM_PAINT ブリッジに背圧が無い」は
  v2.10.0 で claim / ack 構造へ変えて close 済み。

### 1.38 ネイティブ名前ダイアログが `App::update` の内側でモーダルを回す

- 出典: v2.9.1 出荷後の他セッションレビュー (2026-08-01、ClaudeCode)。source inspection で確認済み。
- 何が問題か: [rename_item.rs](../src/ui_dialogs/rename_item.rs) の
  `show_rename_dialog_window` は `loop` の中で `native_name_dialog::prompt_name`
  (`DialogBoxIndirectParamW` = 独自のモーダルメッセージループ) を呼び、バリデーション失敗の
  たびに再表示する。`App::update` は `WM_PAINT` → `RedrawRequested` の同期 dispatch から
  呼ばれるので、**wndproc の内側で無制限長のモーダルが回る**。
  §1.31「UI スレッドが自分のメッセージ処理中に任意時間止まる」構造の一種なので、
  **§1.31 の設計を決めるときに一緒に見る**のが筋が良い。
  なお rename 自体は `rename_item_async` で worker 化されており、ここは**ダイアログの
  モーダル span だけ**の問題である。
- **副次的な退行は対応済み (2026-08-01)**: 既存 `rename_pending` を左下の進捗 overlay に接続し、
  シェル rename 実行中の「変更中...」表示を復帰した。モーダル構造は変更していない。
- 規模 / 優先度: Medium / P2 (§1.31 に合流)。残るのはモーダル span の構造だけ。

### 1.69 変換対象アーカイブのキャッシュパスが未解決のとき、ZipDir タイルだけ黙って失敗し得る

- 出典: §1.66 の修正 (`ff56abea`) の周辺を洗って見つけた。**利用者報告ではなく、
  実際に到達するかも未確認**。今回の不具合ではなく以前からある形。
- 形: `converted_archive_cache_paths` (= 変換キャッシュ ZIP へのパス表) は worker が
  非同期に作るので、表が空の窓がある。この窓での振る舞いが item 種別ごとに違う。
  - `GridItem::ConvertibleArchive`: `?` で **LoadRequest を作らない** → 後のフレームで
    再要求される。安全。
  - フォルダピン経由: `ff56abea` で「表が届いたら依存タイルだけ組み直す」ようにした。
  - **`GridItem::ZipDir`: `unwrap_or(zip_path)` で元アーカイブのパスへ落ちる**。RAR は
    `zip_loader` が `rar_loader` へ振り分けるので読めるが、**7z / ソリッド RAR は ZIP として
    開こうとして失敗**し、そのサムネイルは失敗のまま残る。
- 到達性: コードのコメントによると、`ZipDir` が元 RAR/7z/LZH のパスを持つのは
  **レーティング一覧に復元されたとき**。実際にその状態を作って確認していない。
- 方針: **まず到達するかを確かめる。** 到達しないなら、3 経路で fallback の作法が違うこと
  自体をコメントで明示して閉じる。到達するなら `ff56abea` の依存追跡
  (`pin_archive_dependencies`) を ZipDir にも広げる。**確認前に直さないこと。**
- 規模 / 優先度: Small / P3。

### 1.95 OS 側でコピー・移動したファイルへ編集内容を引き継ぐ — 残りは同計画の未着手分

- 正本: [edit-content-identity-plan.md](edit-content-identity-plan.md)。
  Phase 1 (A1-A6) は v3.3.0 で出荷済み。
- **残り**: 同計画の「未着手」節 — アプリ内コピー / ページ移動の同じ失効漏れ、
  復元を通っていないファイルの注釈サムネイル。
- 規模 / 優先度: 小〜中 / P3 (実害は余計な確認ダイアログ。データは失われない)。

### 1.108 開くときは黒地、切り替えるときは前の画像 — 表示先の占有を routing 境界で判定する

- 出典: 2026-08-20 の利用者報告 (グリッドで PDF をダブルクリックすると、1 ページ目が遅いときに
  無反応に見える) と、それに続く仕様整理。
- **確定した規則 (利用者判断)**: **表示先に既に中身があるか**で分ける。
  - **A (中身が無い)**: 新しいウィンドウが開く / F12 デタッチで新規窓 / 同一ウィンドウ内で
    ファイルを開く → **黒地を挟んでフルスクリーンへ移る**。開く操作の結果が即座に返る
  - **B (中身がある)**: Ctrl+↑↓ / メイン側から既存 detached を切り替え → **前の画像を保持**。
    黒を挟むとちらつく
  - どちらも待ちが 500ms を超えたら中央に「読み込み中」(v3.1.3 で実装済み)
- **却下された導出**: `FsNavigationSequence::previous.is_none()` では分離できない。詳細と
  全経路の分類は [docs/briefs/fs-open-black-vs-holdover.md](briefs/fs-open-black-vs-holdover.md)
  の「第 1 段階の結果」。要点:
  - `previous` は「直前の表示単位を texture として捕捉できたか」であり、表示先の占有ではない
  - **A の production 経路のほとんどに navigation sequence が無い** (`open_fullscreen` を直接通る)
  - **B の多くにも sequence が無い** (Home/End、スタック Shift+↑↓、連結読みのシーク、
    スライドショー、native 動画の前後移動、passive snapshot クリック、remote 復元 等)
  - 反例: グリッド由来・`from_explicit_open == true` でも、linked detached の既存窓を
    更新するなら B
- **正しい判定地点**: teardown 後の `open_fullscreen` ではなく、**表示先の surface / context を
  選ぶ routing 境界**。`ViewerPresentation`、viewer session、detached runtime state、
  mounted bundle の `fullscreen_idx`、native presenter の owner を見る必要がある。
- **リワーク R2 (状態の集約) が所有する領域と重なる。**独立した作業として着手しない。
  `previous.is_none()` を viewport 側へ足す実装は §2 の症状パッチに当たる (Codex 判定)。
  条件を増やす形の部分対応も、単一の所有者を持たない routing 判断へ条件を足すことになるため
  採らない (利用者判断)。
- 現状: 中央の「読み込み中」により**無反応に見える問題は解消済み**。残るのは
  「グリッドが見えたまま待つ (黒地にならない)」という見た目の差のみ。
- 規模 / 優先度: 中〜大 / P3 (実害は見た目。R2 で routing の所有者が決まってから)。

### 1.110 別ウィンドウの題が、表示ページ不定のときに一覧の先頭ファイル名になる

- 出典: 2026-08-20、keep-alive backstop の所有権修正 (`detached-rework-plan.md` §11) の
  フェーズ 1 調査で Codex が指摘。**その修正とは別件なので、同時に直さず切り離した** (憲法 7)。
- 機構: detached の viewport builder は題の index を
  `self.fullscreen_idx.unwrap_or(0)` で決める ([ui_fullscreen.rs:12791](../src/ui_fullscreen.rs:12791))。
  **表示ページが定まっていない正規のギャップ** (列挙待ち、パスワード待ち、フォルダ移動の途中など) では
  `None` になり、**その一覧の先頭ファイル名**が題になる。
- 症状: 一瞬だけ、開いているものと無関係なファイル名がタイトルバーに出る。
  backstop の所有権修正で「別 context の名前が出る」方は消えたが、**こちらは残る**
  (同じ context の中で、たまたま先頭のファイル名が出る)。
- 直す方向: **`unwrap_or(0)` をやめる。** 表示ページが定まっていないことは「先頭ページ」ではない。
  ギャップ中は直前に表示していた題を保つか、アプリ名だけにするかを決める。
  **`Option` を握りつぶさずに、ギャップを型で表す**のが筋。
- 同型の入口: 静止画スナップショット窓の題
  ([app.rs:40534](../src/app.rs:40534) 付近の `detached_image_snapshot_title_for_idx`) も
  `items.get(idx)` が空振りしたとき `"mimageviewer"` に落ちる。こちらは先頭へ落ちないので
  挙動は穏当だが、**ギャップの表し方を揃えるなら一緒に見る**。
- 規模 / 優先度: 小 / P3 (実害は一瞬の見た目。所有権の方が先)。

### 1.122 F12 で動画をメイン ⇄ 別ウィンドウへ往復させると重い — 主因は解消、残り 1 件

- 主因 2 つ (16ms pump のイベント駆動化、`egui_overlay` の wgpu device 共有) は
  v3.3.0 で出荷済み・実機確認済み。switch total 231.8 → 198.1ms、動画を開いている間の
  UI フレーム 121.7/秒 → 48.0/秒。詳細な計測記録はコミット履歴を参照。
- **残り: `overlay_first_render` (37.2ms)**。overlay ごとに新しい `egui::Context` を
  作るので font atlas を毎回建て直している。次に見るならここか `publish` (`SetFocus`)。
- `d3d11_device` の共有は**見送り確定**。1 device に immediate context は 1 本しか作れず、
  `Present` まで同じ submission owner に寄せる必要がある。共有 `GpuVideoDevice` で
  immediate context 競合による hard-stuck を既に経験済みなので、26ms のために戻らない。
- ⚠ **guard / delay / retry で待ち時間を隠さない。**
- 規模 / 優先度: Medium / P3 (残りは体感上実用域)。

### 1.123 スレッド終了中の heap 例外を、例外ハンドラ自身が二次クラッシュで握り潰す — (B) 実装済み、(A) 原因未確定

- 状態 (2026-10-26): **(B) は v4.8.2 で出荷** (例外ハンドラは起動時に開いた `logs/native-exception.log` へ、ヒープ・TLS を使わずに記録する)。残りは (A) 元の例外の原因で、当時のダンプとログが無いため未確定。

- 出典: 2026-08-25、R2e ステージ④の smoke 準備中。タグを付けて上のフォルダへ移動した直後に
  `mimageviewer-core.exe` が **0xc0000005 で異常終了**。`panic.log` に記録なし
  (= Rust panic ではない)。**R2e とは無関係の既存不具合**
  ([logger.rs](../src/logger.rs) も [lib.rs](../src/lib.rs) の handler も
  このブランチでは 1 行も変更していない)。
- **WER のフルダンプから取得したスタック** (`cdb -z <dump> -c ".ecxr; kn"`)。下から読む:

  ```
  0b ntdll!RtlUserThreadStart
  0a kernel32!BaseThreadInitThunk
  09 ntdll!RtlExitUserThread          ← スレッドが終了処理に入っている
  08 ntdll!LdrShutdownThread          ← DLL_THREAD_DETACH / TLS デストラクタ実行中
  07 ntdll!LdrShutdownThread
  06 ntdll!RtlFreeHeap+0x726          ← ここで一次例外が発生
  05 ntdll!KiUserExceptionDispatcher
  02 mimageviewer_core!mimageviewer::native_exception_handler+0xa0   ← 自前ハンドラが走る
  01 mimageviewer_core!mimageviewer::logger::current_thread_id_num+0x19
  00 mimageviewer_core!std::thread::current::current+0xf   ← 二次 AV (rcx=0)
  ```

- **問題は 2 つある。**

  **(A) 一次例外**: スレッド終了中の `RtlFreeHeap` で例外。ヒープの不整合か、
  TLS デストラクタ順序に依存した解放。直前のログは**フォルダ移動でワーカー 12 本を
  停止して 12 本を起動**した箇所 (`w0 stopped` … `spawning 10 regular + 2 I/O workers`)。

  **(B) 自前ハンドラが、その文脈で走れない**:
  [lib.rs:693](../src/lib.rs:693) の `native_exception_handler` は
  `logger::current_thread_id_num()` ([logger.rs:272](../src/logger.rs:272)) を呼び、
  その中の `std::thread::current()` が **TLS 依存**である。
  `LdrShutdownThread` 以降は TLS が破棄済みなので `rcx=0` を deref して二次 AV になる。
  **ハンドラが自分で死ぬので `panic.log` に何も残らない。**

- ⚠ **(B) を直しても (A) は直らない。だが (B) を直さないと (A) は永久に見えない。**
  例外ハンドラが証拠ごと消していたため、**(B) を先に直した。**
- **(B) の TLS 依存は修正済み** (2026-08-25、`7e16fadde`、v3.3.0)。`logger::current_thread_id_num()` は
  Windows では `GetCurrentThreadId()` を直接呼ぶ。この変更だけでは、ハンドラ内の String 整形や
  panic.log のパス生成・open・ローテーションによるヒープ使用は残っていた。
- **(B) の残りを実装 (2026-10-25、branch claude/bugs-328-135-123-192-86051c、未 merge)**:
  [native_exception_log.rs](../src/native_exception_log.rs) が起動時に専用 `logs/native-exception.log` を開き、
  ハンドラは CAS・飽和カウンタ・固定 2048 byte バッファ・core の整形と raw `WriteFile` 1 回だけで記録を試みる。
  ヒープ・Rust TLS・ロック・スタック取得は使わない。起動時のみ 1 MiB **超**で `.bak` に置換し、
  セッション中は 256 行で停止 (最終行に注記)。sink 初期化・VEH 登録失敗は logger 初期化後にログへ出し、
  既存 log writer の一度だけの診断ログ失敗トーストへ渡す。再試行・代替出力・回復処理の回復は加えない。
  Rust panic・UI HANG・watchdog は従来どおり `panic.log`。診断 ZIP には専用ログと `.bak` も既存経路で入る。
- **記録の限界**: `chance=first` は SEH で処理される例外も含む。常に `CONTINUE_SEARCH` を返し、
  OS 側の既定処理を変更しないが、記録・WER dump は保証しない。STACK_OVERFLOW は best-effort
  (外部 DLL 作成スレッドのスタック余裕は保証されない)。code/address/thread/version/exe・ntdll base が残れば、
  exe/ntdll 内のアドレスの RVA を求められる。スタックは残さず、(A) と同じ原因での再発と断定はできない。
- **(A) の設計時の調査結果**: 当時のフルダンプと直前の通常ログは残っていない。設計担当の調査では、
  TLS 修正後の既定 data dir の `panic.log` に `NATIVE EXCEPTION` は 0 件 (最後の書込み 2026-10-19)。
  唯一の記録は修正前の 2026-07-15 で、別件の可能性がある。ヒープ破損時に記録自体が失敗した可能性は排除できない。
  保存されたスタックから分かるのはスレッド終了処理中の `RtlFreeHeap` での例外までで、
  解放対象・破壊したスレッド・特定 FFI は分からない。二重解放や use-after-free も残るため、(A) は今回修正しない。
- **(A) の次の手**: 再現調査を行うなら、使い捨ての**専用名**コピー (例: `miv-pageheap.exe`) にだけ
  Application Verifier / full page heap を設定する。page heap はイメージ名に対する永続設定なので、通常版と同名には掛けない。
  既存設定の確認・試験後の解除を含め、対象・時間・desktop 使用範囲について利用者の明示了承が必要。
  書き込み位置で全ての破壊を捕まえられるとは限らない。今回この実機試験は行っていない。
- **(B) の検証 (2026-10-25)**: 実装担当 (Codex) のコミット前検証で、焦点テスト
  (`cargo nextest run -p mimageviewer --lib -E 'test(/native_exception|panic_log|log_writer/)'`) が成功した。
  新規テストは整形・recorder・起動時ローテーション・共有モード・初期化失敗・診断失敗通知と、子プロセスで実際に
  AV (終了 `0xC0000005`) と stack overflow (終了 `0xC00000FD`) を起こして専用ログに 1 行残ることを見る試験。
  独立レビュー (`8c366103e`) は ACCEPT WITH CHANGES で、長い `--data-dir` で sink を開けない P2 を受けて
  起動時の open を std 経由に直した。実アプリでの確認・page heap は未実施。
- 規模 / 優先度: Small (B) / Medium (A)。**P2** — 通常操作 (タグ付け → フォルダ移動) で落ちた。

### 1.136 detached placement のテストが、実機のモニター配置に依存して揺れる — 未対応

- 出典: 2026-08-27、video-strip セッションがちらつき調査中に見つけ、
  `docs/detached-close-flicker-handoff.md` §8 で引き継いだもの。同資料は「壊れているのでは
  なく揺れている」と正しく区別した上で、**何が揺らしているかは未特定**としていた。

```
app::tests::still_window_mode_key_tests::detached_builder_placement_latch_does_not_follow_live_drag_updates
```

実行ごとに結果が変わる (単独実行で FAILED → 直後に 3 回連続 ok、フル実行でも両方あり)。
失敗時の値は `{x:80, y:80, w:960, h:720}` = 設定既定。

#### 原因 (2026-08-27 特定)

**共有状態でも実行順でもなく、テストが実機のディスプレイ構成を見ている。**

`set_detached_window_runtime_placement` は `detached_window_runtime_placement_is_usable` を通らない
placement を **無言で return** する ([app.rs](../src/app.rs) `runtime_placement_rejected` は
debug ログのみ)。その判定は:

```rust
placement.is_sane() && crate::monitor::title_bar_on_some_monitor(placement.x, placement.y, placement.w)
```

`title_bar_on_some_monitor` ([monitor.rs:61](../src/monitor.rs:61)) は **`MonitorFromPoint` を
`MONITOR_DEFAULTTONULL` で直接呼ぶ**。テスト用の差し替えは無い。

テストの `initial` は `x:1564, y:240.66667, w:1167` なので、検査点は
**(2147, 255)** 。ここがどのモニターにも乗らない瞬間 (ディスプレイのスリープ /
構成変更 / DPI 変更 / ロックなど) に実行されると placement が保存されず、
`active_detached_seed_placement` の `unwrap_or_else` が設定既定へ落ちる。
**観測された失敗値と一致する。**

#### 直す方向

- latch の振る舞いを見るテストが OS 問い合わせを通るのが問題。
  `title_bar_on_some_monitor` にテスト override を与えるか、placement 検証を注入可能にする。
- **無言の拒否を残さない**。`set_detached_window_runtime_placement` の拒否は debug ログだけなので、
  探す側には何も見えない。型で返すか、少なくともテストから見える形にする。
- 同形の依存が他のテストにも無いかを見る (`title_bar_on_some_monitor` /
  `MonitorFromPoint` / モニター列挙を通る検証全般)。

- 規模 \\ 優先度: Small ～ Medium / P2 (出荷ブロッカーではないが、
  **リリース前の全体テストが理由なく赤くなる**ので早めに閉じる)。

### 1.169 360 を保持したまま通常画像を経由すると、衝突モードが同時に開く (2026-09-02)

**症状**: フォルダ内で 360 画像 → 通常画像 → 360 画像とめくると、通常画像のところで
補正パネルや分析モードを開いていても、360 画像へ戻った時点でそれらが開いたまま 360 が
表示される。<kbd>V</kbd> で入り直せば衝突モードは閉じる。

**原因**: 360 の state は「保持しつつ非アクティブ化」する設計
([panorama-360-view-plan.md §6.3](panorama-360-view-plan.md))。`panorama_state` は残り、
`is_panorama_mode_active(fs_idx)` が素材ごとに有効 / 無効を切り替える。**再アクティブ化は
state の有無だけで決まり、`toggle_panorama_mode` の ON 経路 (= 衝突モードを止める後始末)
を通らない**。通常画像の側では 360 が非アクティブなので、抑止 gate も開いている。

**360 のセッション意図 (旧 §1.145、v3.5.0 で実装) より前からある挙動**で、その復帰経路
(`reconcile_panorama_session_intent`) は
V キーと同じ入口・同じ後始末を通るので、こちらとは別の話。Codex レビューが同型の経路として
指摘した (2026-09-02)。

**決めること**: 「360 が有効になる瞬間」を state 生成時ではなく**アクティブ化時**に移すか
(= 保持設計の作り直し)、通常画像側で開ける物を制限するか。前者が構造的に正しいが、
`is_panorama_mode_active` の呼び出し全域に影響する。**症状パッチ (再アクティブ化を検出して
その場でパネルを閉じる guard) は入れない** — 同じ判定が 2 か所に生まれる。

規模 / 優先度: 中 / P3。目に見えるが、V で入り直せば直る。

### 1.170 切り離した動画窓のヘルプが、メインウィンドウに出る (2026-09-02)

**症状**: F12 で切り離した動画ウィンドウで `?` (ショートカット一覧) を押すと、**メイン
ウィンドウ側にヘルプが表示される**。押した窓には出ない。利用者報告 (2026-09-02、右情報パネルのロック (旧 §1.158) の
実機確認中に発見)。

**原因は未特定**。調べる人向けの取っかかりだけ残す:

- native presenter はヘルプを自分で持っている (`shortcut_help_open`、中央モーダル)。
  [docs/video-architecture.md](video-architecture.md) の「`WM_CHAR` / Text はヘルプ開閉には
  使わず」の段に、presenter 側が effective chord へ追従する仕組みが書いてある。
- App 側は `consume_context_shortcuts_help_key` を root ([app.rs](../src/app.rs) 34109 付近) と
  フルスクリーン ([ui_fullscreen.rs](../src/ui_fullscreen.rs) 19142 / 19606 / 19917 付近) で
  消費する。**切り離した窓のキーが presenter ではなく root 側へ届いている**か、両方が
  反応して root 側だけが描いている、のどちらかが疑わしい。まず**どちらが消費したか**を
  観測してから直すこと (推測で分岐を足さない)。
- **[1.162](#1162) と同じ家系**: 切り離した窓での操作が、メインウィンドウ側の owner へ
  落ちる。あちらは owner 窓が `main_hwnd` 固定という特定済みの原因なので、同じ形か
  どうかを最初に確かめると早い。

⚠️ detached 経路なので、着手前に [detached-rework-plan.md](detached-rework-plan.md) §2
(憲法) を読むこと。症状パッチ (押した窓を推測する guard、時間窓、二重消費の抑止) を
入れない。

規模 / 優先度: 小〜中 / P3。ヘルプが出ないわけではなく、出る場所が違う。

### 1.177 一括書き出しの準備が、1 件でも重ければその間 UI が止まる (v3.5.0 レビュー R08)

- Ctrl+E の準備はフレーム予算 (6ms) で分割したが、**予算を見るのは 1 件を終えた後**。
  マスクの DB 読み出しと展開、補正レイヤーの読み込み、注釈フォントの準備、AI runtime の
  初期化は同期のまま UI 上にある。1 件で 100ms 以上かかればその全部の時間止まり、
  ダイアログの初回表示もキャンセルも待たされる。
- 多数件を 1 フレームで処理しなくなった効果はあるが (v3.5.0 の F04)、**UI 応答性の
  境界そのものは動いていない**。
- 直し方: UI は軽量な identity と未保存編集 override だけを固定し、重い snapshot 作成を
  worker へ出す。`materializer::load_page_edits` が既に worker 側で同じことをしているので、
  合流させるのが筋。遅い DB / 大きなマスク / 未初期化 runtime を注入して、準備中の UI tick と
  キャンセル応答を確かめる。
- 関連: §1.170 (見開き合成) と同じ「source snapshot → worker composite」境界。

### 1.172 関連付けの cache miss で、右クリックが同期 Shell 列挙へ戻る (v3.5.0 レビュー R10)

- 先行準備 (フォルダー読み込みごと、最大 8 拡張子) が届いていない拡張子では、メニュー組み立て
  中に `enumerate_handlers` を UI から呼ぶ。先行 worker が同じ拡張子を列挙中でも待機状態を
  区別せず重複列挙する。
- v3.5.0 で「毎回の右クリックで列挙し直す」のは直った (拡張子ごとの一覧を保持)。残るのは
  **最初の 1 回**と、準備が間に合わなかった拡張子。
- 直し方: 拡張子ごとの準備状態 (未要求 / 実行中 / 準備済み) を worker が所有し、メニューへ
  非同期に候補を渡す。**項目を落として軽くする対処はしない。** メニューは同じフレームで
  組み立てるので、非同期化には「準備できるまで関連付けの項目を出さない」等の UX 判断が要る。

### 1.173 同じページを開いた別ウィンドウへ、編集の失効が届かない (v3.5.0 レビュー R11 / BA-7)

- A と B の独立 viewer で同じページを開き、A で一括貼付 / リセットをすると、DB と A は
  更新されるが B の `adjustment_page_params`・マスク・補正レイヤー・注釈の保持状態と派生
  キャッシュへ mutation が配送されない。B は古い表示を使い続ける。
- **v3.5.0 の退行ではない。** 単一ページの貼り付けにも同じ穴があり、
  [docs/detached-rework-plan.md](detached-rework-plan.md) §11 にも未実装と記録済み。
  v3.5.0 では「要求を出した context へ結果を戻す」ところまでを直した (F08)。
- 直し方: page-key 単位の mutation 通知を該当 context へ配送する。別ページ・別 context は
  失効させない。2 窓同一ページと 2 窓別ページの対になる回帰テストが要る。detached リワークの
  所有境界 (BA-7) に属するので、リワーク側と整合を取ってから着手する。
- **同じ層にある残件 (2026-09-03、v3.5.0 レビュー T01 の修正時に確認)**: 別の窓で Ctrl+Z を
  押したときの補正 Undo。復元先をページ識別子にしたので、**別ページの正本を書き換えることは
  無くなり、正本 (DB) はそのページへ正しく戻る**。ただし、そのページを開いている窓の
  `adjustment_page_params` は変更後のまま残るので、その窓が読み直すまで表示に反映されない。
  ここで場当たりの通知を足すと本項の設計と二重になるため、**本項でまとめて配送する**。

### 1.175 `ui_snapshot` のテスト実行体が、たまにアクセス違反で落ちる / 進まなくなる

**2026-11-01 再観測 (利用者、スクリーンショットあり):** 4 つの worktree で Codex のテストが並行して走っている間に、`ui_snapshot-4bb1df74fa788cd2.exe - アプリケーション エラー` のダイアログが出た。文面は「例外 不明なソフトウェア例外 (0x0000087d) がアプリケーションの 0x00007FFE6839408A で発生しました」。アドレスはこの起動中の `KERNELBASE.dll` + 0xC408A (ClaudeCode が同じ boot の module 配置から算出。`RaiseException` 付近と推測) で、アクセス違反 (0xc0000005) ではなく、どこかのモジュールが投げたソフトウェア例外が処理されなかった形。投げた側のモジュールと 0x87D の意味は未確定。同じハッシュの実行体が badge-1663 / realparent-1672 / pdfq-1674 / rating-1671 の 4 worktree にあり、どの run かは特定していない。Windows のイベントログ (Application の 1000) には記録が無く、ダイアログを閉じるまでプロセスが残るため、その間テストの run が止まる可能性がある。10-09 の GL 初期化を外す修正の後も、別の形で残っていることになる。次は既存の cdb 手順で、AV に加えてこの例外コードでも止めて stack を取る。 同じ日、§1.677 の作業中に Codex の `ui_snapshot` 実行が **exit 2173 (=0x87D)** で 164 件目の後に異常終了しており、ダイアログはこの run (worktree `G:\home\mimageviewer-badge-1663`) のものと見られる (時刻の突き合わせはしていない)。

**2026-10-09 Line F 後続修正 (base `5d7b30619`):** Windows 製品 root は `DX12 | VULKAN`、
native video は独立 D3D11 / DX12 HUD で、GL を要求しないことを確認した。
既定 kittest の GL 初期化は製品経路と不一致で、捕捉した2件の AV はその WGL 生成中だった。
共通 test builder の要求 mask を製品の共通 policy に揃え、integration / lib の163箇所へ接続した。
CPU adapter 優先・lazy 初期化・各 Harness の独立 GPU 所有・並列性・既存画像は維持する。
共有 Device / 直列化 / retry は追加しない。未採取 hang と driver 内部原因は未確定のまま区別する。
旧AV捕捉と同じ9起動のstressは各142/142、全snapshot142/142、通常全lib11,417成功・52 ignored。
追加test-script全libでは既存fake-frame double-clickが1件失敗し単独でも再現、別件として保持する。
詳細・回帰結果・dump の主要 stack と削除状況は [GPU snapshot 調査記録](ui-snapshot-gpu-investigation.md)、
引き継ぎは `target/F-1175-fix-msg.txt`。実アプリ起動・コミットなし。

**2026-10-09 Line F 調査 (`next-qa` / `d1c95344e`):** actual `ui_snapshot` の4-thread実行で
second-chance AVを捕捉。fault threadはWGL hidden-window ownerで、
`setup_pixel_format → ChoosePixelFormat → nvoglv64.dll` の生成経路。別WGL threadsの初期化と
bootstrap contextの削除も同時に観測した。GPU描画やprocess-exit teardownの事故とは未証明。
既定maskはadapter選択前にGLも初期化するので、描画にDX12を選んでもこの経路へ入る。
小さなstress probe・actual suiteの成功は故障の否定に使わず、失敗attemptとstackを保持。
原因の引き金は未確定、製品/vendor/既存harness/期待画像の修正なし、直列化/retryによるgate変更なし。
詳細と対照結果・次の構造修正候補は [GPU snapshot 調査記録](ui-snapshot-gpu-investigation.md)。
`target/F-1175-msg.txt` に引き継ぎを残す。実アプリ起動・WER registry変更・コミットなし。

**2026-10-09 Line A / master統合gateで再観測:** 最終差分の並列snapshot（4 threads）は終盤4件で停滞した後、
`ui_snapshot-bfef3a5205bc7fdd.exe` が `0xc0000005 / STATUS_ACCESS_VIOLATION` で異常終了した。
実終了値は `-1073741819`、gate経過750秒。timeoutで中断した結果ではなく、製品変更との因果関係や
fault moduleは未確定。証跡は `target/A-merge-final-snapshot.log` と `target/A-merge-final-results.json`。
ソース・期待画像を変えず直列で一度再実行し、124/124成功（94.38秒、exit 0）。
証跡は `target/A-merge-final-snapshot-serial.log`。同じ最終差分の全libは11,359成功・52 ignoredで
AVなし（`target/A-merge-final-lib.log`）。並列AVを直列成功で消さず、既存の調査対象として残す。
製品バイナリは起動せず、他worktreeのプロセスも操作していない。

**2026-10-09 再観測 (利用者):** 次の版の並行作業中、テストを回している間に「wgpu Device Class」のメモリ read エラーダイアログがときどき出ると利用者が報告 (スクリーンショットあり)。タイトルの実行体名は `mimageviewer-7b8981ee7979cd4e…` で、`ui_snapshot` ではなく **lib テストの実行体** (`cargo test -p mimageviewer --lib`。環境設定などの egui_kittest snapshot を含む)。同じ時間帯は複数の worktree で cargo test / build が並行しており、実装担当の `cargo test` は `test-full.ps1 -SuppressCrashDialogs` を通らないためダイアログが出る。同型の AV が lib 実行体でも起きることになるので、調査対象を lib 実行体にも広げる。利用者の判断待ち: 調査の時期 (推奨は次の版の取り込みが一段落した後、他の重い処理と重ねずに cdb で繰り返し実行して例外時の stack を取る)。

**2026-09-08 再観測:** v3.7.0向け動画高さ設定追加後の全体gateで、
`ui_snapshot-6bb93fba2c7d6bab.exe` が45件の途中で `0xc0000005 / STATUS_ACCESS_VIOLATION` により終了した。
利用者が報告した「wgpu Device Class」のWindowsメモリreadエラーダイアログとexe名が一致する。
証跡は`target/v370-work/video-height/test-full-final-1.log`（8847〜8867行、全体exit101）。
既存報告と同型だが、今回の変更との因果関係やfault moduleは未確定で、GPU競合とは断定しない。
通常の再実行を止め、他suiteの成功を保持して未完了のsnapshot検証を区別する。
同ログには`test-full.ps1`末尾のvendor2suiteが到達していないため、全体gateを成功扱いしない。
以下の頻度・原因推測・リリース判断は9/3以前の観測記録であり、今回の合格を保証しない。

同日、非表示CDB下で同じtest exeを1回だけ実行したところ45/45が成功（10.07秒）、
second-chance AVはなくdump未生成、debugger exit0、終了後に対象processは残っていなかった。
証跡は`target/v370-work/video-height/cdb-ui-snapshot-final-2.pipe.log`と同`-2.log`。
初回のCDB引数エラーはdebuggee起動前に終了しており、別途`-1.log`へ保持した。
debug outputにはD3D12の`INVALID_SUBRESOURCE_STATE #538`と
`RESOURCE_BARRIER_BEFORE_AFTER_MISMATCH #527`（wgpu内部external texture params buffer）が記録された。
OBSの`graphics-hook64.dll`とShadowPlayの`nvspcap64.dll`のloadも観測したが、
今回はAVを再現しておらず、いずれもクラッシュの原因とは断定しない。GPU backend・driver・
外部hook・device生成破棄のどこに原因があるかは、例外時stackを得てから判断する。
snapshotの今回不足分は同一exeの45/45で補完できたが、本項目の根因は未解決のまま残す。

- **症状は 2 つある。同じものかは未確定。**
  - **アクセス違反**: 43 件のうち十数件を通過したところで、テスト実行体が
    `exit code 0xc0000005 (STATUS_ACCESS_VIOLATION)` でプロセスごと死ぬ。assertion 失敗では
    ないので、どのテストが原因かも harness の出力からは分からない。
    2026-09-03 の配布ビルドで発生 (`ui_snapshot-cd01fab322c84861.exe`)。
  - **停滞**: 43 件のうち 20 件を通過した後、CPU を使い続けたまま完了しなくなる。
    2026-09-03 の第 6 回レビューで発生し、15 分後に手動停止。
- **頻度**: 2026-09-03 の同一 HEAD 付近で観測した範囲では、6 回中 1 回程度。
  逐次実行 (`--test-threads=1`) と、その後の並列 2 回はいずれも 4 秒台で完走した。
  **「逐次なら出ない」とは言えない** — 逐次の試行回数が足りていない。
- **9/3当時、v3.6.0の変更以前にも観測していた**。落ちた HEAD で 2 回連続 PASS し、同じ HEAD の
  別ビルドでも並列のまま 4.81 秒で PASS している。以前の版でも起きている。

**調査できる。手段は揃っている** (「再現しないから無理」ではない):

- `cdb.exe` が入っている: `C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe`。
- テスト実行体の隣に **PDB がある** (`target/debug/deps/ui_snapshot-<hash>.pdb`) ので、
  スタックはシンボル付きで解決できる。
- 実行体のパスは毎回ハッシュが変わるが、
  `cargo test -p mimageviewer --test ui_snapshot --no-run --message-format=json` の
  `executable` フィールドから取れる。
- WER の LocalDumps は **この PC で既に使っている** (`mimageviewer-core.exe` に対して
  DumpType=2 / `%LOCALAPPDATA%\CrashDumps` / 10 世代)。ただし exe 名が毎ビルド変わるので、
  同じ「実行ファイル名ごと」の設定は使いにくい。既定 (全プロセス) を有効にすると
  無関係なアプリの dump まで集まる。**cdb で回すほうが素直。**

**手順の案** (上から):

1. 実行体のパスを cargo の JSON から取り、`cdb -g -G -c "sxe -c \"!analyze -v; .dump /ma
   <out>.dmp; q\" av; g"` で包んで**繰り返し起動**する。6 回に 1 回なら、20〜30 分回せば
   1 本は捕まる見込み。落ちたところのスタックが出る。
2. スタックが `wgpu` / D3D12 / OpenGL のどれを指しているかで、次の切り分けが決まる。
3. `--test-threads=1` を **数十回**回して、並列でしか出ないのかを確かめる
   (現状は試行が足りず「並列で 1 回出た」だけ)。
4. `WGPU_BACKEND` を `dx12` / `gl` / `vulkan` で固定して、backend 依存かを見る。
5. `egui_kittest` (`snapshot` + `wgpu` feature、`Harness` ごとに device を作る) の
   upstream に同種の報告があるかを確認する。43 件が並列で device を作っては壊すので、
   **driver / backend 側の競合を疑ってはいるが、まだ何の根拠もない**。

**なぜ今すぐやらないか**: リリースを止める理由にならない (引き直せば通る、成果物には
影響しない) が、**毎回の配布ビルドで一定確率で止まる**ので、放置すると
「テストゲートが赤 = とりあえず再実行」が習慣になる。それが一番まずい。

- 規模 / 優先度: Medium / P2 (v3.6.0 で 1 度は時間を取る)。

### 1.440 動画・音楽 HUD の音量スライダーが、離すフレームの位置を使わない (2026-10-24)

- 状態: **未着手 (v4.9.0 で試作して撤回、2026-10-27)**。
- 出典: §1.192の調査で見つけた同型 (コード読み、当初は実機未確認)。共有の `draw_overlay_volume_slider` は
  最後のドラッグ値で終了し、releaseフレームの位置を採用しない。nativeの合成release座標と実releaseを区別する必要もある。
- 規模 / 優先度: Small / P3 (再着手時は所有の設計・レビューを先行する)。

経緯と撤回:

1. releaseフレームの位置を採用する修正を実装した。
2. ClaudeCodeが隔離data-dirの実アプリで退行を発見。音楽HUDの音量をクリックして-0.8dBにし、再生/一時停止クリックでは変わらないことを確認する。
   続いてドラッグで+9dB付近へ動かしたままEscでビューを閉じ、一覧でボタンを離す。
   開き直すと+9dBだが、最初にHUDの再生ボタンをクリックすると音量が最小になる。
   2回再現し、修正前masterでは同じ手順で起きなかった。
3. 所有をdrag開始Id・viewport・連続描画へ限定したが、独立レビューP2で速い短ドラッグの取りこぼしと、
   nativeシークの押下のみの状態がsource/モードreset後も残る経路を指摘された。
4. press〜releaseの単一所有 `OverlayPress` に統一したが、3回目の独立レビューP2で、音量ドラッグ中にNormスキャンで操作不能になっても
   所有が残り `SetVolume` を出し続ける経路を指摘された。
5. 3回連続で「ドラッグの終わらせ忘れ」に関するP2が続いたため、利用者判断で§1.440/§1.441をv4.9.0から外し、
   製品コードをmaster `7a8a25b06` の内容へ差し戻した。§1.429は残す。

学び / 再着手条件:

- 「離した位置を採用する」には、所有が必ず正しく終わることが前提。実装前にドラッグの所有者と終了条件を設計書へ列挙し、
  独立レビューを通してから実装する。
- 終了条件の棚卸し: release / Escape / ビューを閉じる / source・モード切替 / 非表示・自動非表示 /
  操作不能化 (disabled、Normスキャンを含む) / capture喪失 / タッチ終端。動画nativeと音楽egui-winitの別入口も確認する。
- 上の隔離実アプリの再現手順を回帰テストにする。表示だけでなく再生側の値と、取消/閉鎖/disabled後に値変更を出さないことを検査する。
- 残件: 音楽HUDのタッチ終端座標。egui-winitのTouch Endがポインターを終端座標へ更新せず、Move=A / End=Bで音楽側はAを採用する
  (native動画側はB)。全eguiタッチへの影響を検討する必要があり、v4.9.0では未対応。
- 試作: ブランチ `hud-1440-1441-trial` (`f65cc515c`) に最終形 (`Option<OverlayPress<T>>`、`overlay_press_update`、
  動画音量/音楽音量/音楽seek/native seek rowの4経路) を保存済み。未解決P2を含む試作であり、そのまま再投入しない。

### 1.441 音楽 HUD のシークが、離すフレームの最後の移動を取りこぼす (2026-10-24)

- 状態: **未着手 (v4.9.0 で試作して撤回、2026-10-27)**。
- 出典: §1.192の調査で見つけた同型 (コード読み、実機未確認)。音楽HUDのseek行は `clicked || dragged` のときだけSeekを出し、
  releaseフレームの最後の移動を採用しない。
- 規模 / 優先度: Small / P3。
- §1.440と同時にv4.9.0向けの試作を撤回し、master `7a8a25b06` の内容へ差し戻した。
  経緯、再着手前の所有/終了条件の設計・独立レビュー、実機回帰、タッチ終端座標の残件、保存した試作は§1.440を参照。

### 1.442 HUD の減光中に終わったドラッグに、終わりが届かない (2026-10-24)

- 出典: §1.192 の調査 (コード読み、実機未確認)。HUD の減光中は native の MouseButton をすべて捨てる
  (`src/video/native_presenter/render_core.rs` の減光時の入力処理。cleanup の release も)。減光をまたいで終わったドラッグには
  egui にも §1.192 の終わり方の型にも終端が届かず、シーク行・ストリップの所有が残り得る。
- 直す方向: 減光で入力の所有を外すときに、押下状態と所有中のジェスチャを明示的に `Cancelled` で終わらせる遷移を置く。
- 規模 / 優先度: Small / P3。

### 1.199 native 動画の同一batchで領域を跨ぐと、先のwheel操作が失われる可能性 (2026-09-07)

- **コード上の候補、実行再現は未実施。調査優先度 P2。** §1.197の独立Astra調査と親の照合で発見。
- strip wheelはegui MouseWheelへ積まれるが、その後のcanvas wheel/moveでpointer_posが変わると、
  draw_native_seek_stripは最後のpointerだけを使い、先のstrip wheelを消費しない可能性がある。
  panelにも最終hoverへの集約が及ぶ。Zoom固有ではなく、既存360/通常navigationにもある境界。
- GPU不要の既存strip描画ハーネスへ、`PointerMoved(strip), MouseWheel, PointerMoved(canvas)`と
  逆順を与え、Window spanのStepSeekStripRangeが各1回出るか確認できる。先にこの再現を取る。
  panelは実ScrollAreaを通す別確認が必要で、booleanの領域分類だけをスクロール成功と扱わない。
- 正しい修正はeventごとの位置/領域所有と一括egui入力の統合を要する。§1.197で調査中の
  VideoZoomWheel commandからraw wheelへの二重転送とは別の根因であり、variant追加では直らない。
- §1.197の自動化は一入力ごとにreceiptを待つ範囲を先に完成させ、混在batch保全まで成功と表明しない。
  詳細: [ui-smoke-automation-plan.md](ui-smoke-automation-plan.md) S3b。

### 1.197 実機確認を、アプリを起動して操作する自動テストへ置き換える (2026-09-07)

- **2026-09-08 追加の利用者判断:** §1.225 (当時の §1.200) など通常閲覧の修正を早く届けるため、
  自動化の全面完成は v3.7.0 のリリース条件にしない。未完成の動画操作自動化と
  §1.198 の測定 runner 改良は後続へ回し、必要な製品検証は既存自動テストと
  了承済み枠での手動・ログ確認を組み合わせて実施する。既存草案・成功記録は保持する。
- **2026-09-08の利用者指定:** 実アプリ起動・操作は原則リリース前の検証枠へ集約し、
  対象・所要時間・PC使用範囲への明示了承後だけ実施する。通常開発では実装・非対話テストを進める。
  予告や過去のマウス方式選択は実行了承の代わりにならない。
  [実アプリ検証の実行確認](interactive-release-verification.md)を既存の必須検証にも適用する。
- 2026-09-07 の実装前提検証・独立レビューを反映した段階設計は
  [ui-smoke-automation-plan.md](ui-smoke-automation-plan.md)。S0の診断portable隔離を
  先行し、S1の複数窓、S2のegui pointer、S3のnative入力を別々に検証する。
  既存の`target_rendered`は入力callback到達であり、PDFのpaint成功を表す値ではない。
- 進捗: S0隔離scriptに続き、`b20a1e502`でS1aのread-only窓一覧・実texture由来のpaint証跡を実装。
  S1bの対象配送とbackend窓識別も実装し、37+29+7+3件の焦点テスト・feature有無core check・
  独立レビュー成功。2026-09-08に隔離portableの対話desktop実行で複数窓PDFがexit 0。
  手作業3項目のうち動画zoomが残る。S2本体は独立Astraレビューとfeatureあり焦点テスト・
  featureあり/なしcore check・通常lib焦点テストを通り、隔離portable実行で静止画列dragが成功。
  2026-09-08の最終scenarioでは左右方向・最終Up・別trackのpage着地・PDF sibling不変を確認し、
  複数窓PDFの回帰実行も成功した。実mode条件待ちと量子化に対応した座標を用いる。
  S3aはsource epoch0の誤判定、送信tokenの幅・非再利用、PowerShell間のbuild照合を修正した。
  2026-09-08 06:36の隔離liveで、新prefixの2点moveが要求座標・受信値の完全一致で
  WM/pump/renderを通過しexit 0。S3bのbutton/wheel/panと負例の自動化は未完了。
  以下の部品表は開始時点の棚卸しを保持する。
- 動機: リリースごとの手作業確認が**リリース間隔を延ばす主因**になっている。
  v3.6.0 では、レビュー指摘 1 件につき 1 項目という誤った単位で 15 項目まで膨らんだ。
  正しい単位は「**自動テストが届かない経路の数**」で、そこまで絞ると 3 項目になる
  (複数ウィンドウで PDF / 列のドラッグ / 動画のズーム)。**その 3 つも自動化したい。**

#### 既にあるもの

| 部品 | 実体 |
| --- | --- |
| スクリプトランナー | `src/test_script.rs` (1,751 行)。`--test-script <path>` で起動、Rhai |
| 操作 / 待ち / 失敗 | `run_action` / `wait_until` / `hold_key` / `release_key` / `fail` |
| 状態観測 | `TestScriptSnapshot` (`is_fullscreen` / `fs_idx` / `items_len` / `pending_thumbs` / `modal_open` ほか) |
| 判定 | 成功 / 失敗 / **環境不成立** を区別した終了コード |
| キー入力 | `src/key_input.rs`。egui の `Event::Key` と `GetAsyncKeyState` の**両方**へ同じ押下状態を答える (物理入力と同じ 2 表現) |
| 隔離 | `--data-dir`、`scripts/prepare-portable-smoke.ps1` |
| 前例 | `scripts/page-turn-smoke.ps1` |

#### 足りないもの

1. **egui 面のポインタ合成**。`SyntheticNavigationKey` は方向 / PageUp・Down / Home・End /
   Enter / Esc の 10 個だけで、マウスが無い。`Event::PointerMoved` / `PointerButton` /
   `MouseWheel` を、キーと同じ timeline へ載せる。
   **これで一覧・ダイアログ・静止画フルスクリーン (シークバーとサムネイル列を含む) が回る。**
   実機でしか出なかった列の不具合 (押下フレームで `drag_started` が立たない / 離すフレームは
   `dragged=false` / `interact_pointer_pos` は押している間だけ / RTL で送る向きが反転) は
   **すべて egui のイベント層**なので、ここで捕まる。

2. **動画 (native presenter) は別の継ぎ目が要る。** ⚠️ **egui への注入は届かない。**
   HUD・シークバー・ストリップ・ズームは Win32 + D3D11 の面で、入力は
   `src/video/native_window.rs` の wndproc (`WM_MOUSEMOVE` / `WM_LBUTTONDOWN` /
   `WM_MOUSEWHEEL`) から入り、`NativeVideoOutputEvent` として App へ渡る
   (`src/app/native_video.rs` の `apply_native_video_zoom_wheel` / `_drag` は生の
   `mouse.x` / `mouse.y` を物理 px で受け取っている)。
   - `NativeVideoOutputEvent` へ直接注入すると**presenter 自身の当たり判定を飛ばす**。
     「ストリップや左右パネルの上ではそれぞれの操作を優先する」という、まさに
     確認したい部分が抜ける
   - 2026-09-07 の調査で、per-HWND sinkから両routeへ注入するだけでも不十分と判明。
     実OSのcursor/button/captureを読む定期監視が、合成dragを上書きするため。
     診断入力providerの追加設計との比較を説明し、**利用者は実マウス入力を選択**した。
     テスト中は前面とマウスを使用し、使い捨てportableの既存Windows入力経路を通す。
     exact host・実描画矩形・配送/処理receiptを設計し、無配送を「優先判定成功」と誤認しない。
     実際に到達・観測したOS経路だけを確認済みとし、GPU scanout等は別の限界として残す。

3. **座標の指定方法**。座標直書きはレイアウト変更で総崩れになる。
   `TestScriptSnapshot` は今は真偽値と数値だけなので、**名前付きの矩形**
   (`seek_bar` / `strip_cell(i)` / `video_canvas` / `grid_cell(i)`) を載せ、
   スクリプトは `drag("seek_bar", from: 0.2, to: 0.8)` のように**論理指定**する。

4. **複数窓の指定と切替**。ホスト側は現在、対象 PID の「最大の可視窓」を前面にするだけで、
   窓を選べない。registry が持つ窓 identity / host claim で指定できるようにする。
   `TestScriptSnapshot` も現在は mount 中の投影中心なので、**窓ごとの context / ページ /
   表示状態**を読む入口が要る。

#### これで消える手作業

| 手作業 | 必要なもの |
| --- | --- |
| 複数ウィンドウで PDF を開く | (4) だけ。**ポインタ無しで自動化できる** — `run_action` + `wait_until` で足りる |
| 静止画の列をドラッグ | (1) + (3) |
| 動画のズーム | (2) + (3) |

#### 見積もりと注意

- ポインタ無しの smoke 基盤: 2〜4 日。複数窓の指定・切替まで含めて約 1 週間 (Astra 見積)。
  egui のポインタ合成と矩形公開で +1〜2 日。動画側の継ぎ目は設計次第。
- `build-portable.ps1` は現在 `portable` feature だけなので、**smoke 専用に
  `portable,test-script` を作る**必要がある。診断版を配布物へ混ぜない出力分離も要る。
- `run_action` は**キー入力層を迂回する**。F12 の動作は `ToggleDetachedViewerMode` で
  確認できるが、**物理 F12 の配送までは検証したことにならない**。
- **自動化できないまま残るもの**: 実 HWND のフォーカス・重なり順、OS レベルの入力配送、
  GPU の実出力、通常プロファイル固有の移行、launcher の展開。
- **エージェントは通常データディレクトリでアプリを起動しない**。隔離コピー
  (`target\portable-smoke\`) の起動だけが許される。
- 出典: v3.6.0 出荷前の検討 (Codex Astra、読み取り専用)。
  提案 3 (実アプリ smoke) をポインタ対応まで広げたもの。
- 規模 / 優先度: 大 / **P1** (毎リリースの手作業を減らす投資。次版の頭で着手する)。

### 1.196 panic.log に 5 か月ぶんの未処理クラッシュが 12 種たまっていた (2026-09-07)

- 経緯: v3.6.0 の出荷直前に、複数ウィンドウで PDF を開くと必ず落ちる不具合が実機で出た。
  そのとき `panic.log` を開いたら、**2026-04 以降のクラッシュが 15 種 52 件記録されていて、
  どれもバックログにも既知の問題ページにも載っていなかった**。
  出荷前チェックリストには R8「セッション終了後に `panic.log` を確認」が既にあり、
  **手順の抜けではなく実行しなかったこと**が原因である。
- 対策として `scripts/check-panic-log.ps1` を入れた。記録されたすべての panic に
  `docs/panic-acknowledged.tsv` の disposition (fixed / filed / external) を要求し、
  無いものがあれば exit 1 する。リリース手順 Phase 2 の先頭で回す。
- **本項は、その seed で `filed` にした 12 種の棚卸しそのもの。** 1 種ずつ、
  現行版で再現するか / 既に直っているか / 依存側の問題かを判定して処理する。

| 種別 | 場所 | 最終 | 件数 |
| --- | --- | --- | --- |
| index out of bounds | `src/ui_main.rs:1013` | 2026-04-21 | 3 |
| index out of bounds | `src/ui_main.rs:1026` | 2026-04-21 | 1 |
| RefCell already mutably borrowed | `src/video/dsp/gui.rs:221` | 2026-05-03 | 7 |
| RefCell already borrowed | `src/video/gpu_renderer/d3d11_device.rs:759` | 2026-05-14 | 1 |
| `Option::unwrap()` on None | ffmpeg-the-third `resampling/context.rs:189` | 2026-05-14 | 14 |
| wgpu Out of Memory | wgpu `wgpu_core.rs:2015` / `:2568` | 2026-05-15 | 各 1 |
| min > max, or either was NaN | `core/num/f32.rs:1434` (clamp) | 2026-05-21 | 1 |
| texture size と texel count の不一致 | egui-wgpu `renderer.rs:615` | 2026-05-27 | 1 |
| wgpu Validation Error | wgpu `wgpu_core.rs:1970` | 2026-08-14 | 9 |
| wgpu Validation Error | wgpu `wgpu_core.rs:1588` | 2026-08-27 | 8 |
| egui layout indent | egui `ui.rs:2569` | 2026-04-14 | 1 |

- **自前のコードのものを先に見る**: `ui_main.rs` の添字 2 件、`video/dsp/gui.rs` と
  `d3d11_device.rs` の RefCell 2 件、clamp の NaN 1 件。
- wgpu の Validation Error は **2026-08 まで続いている**ので、直近の版でも起きている可能性が高い。
  同時刻の `mimageviewer.log` と突き合わせて操作を特定する。
- disposition を `filed` から動かすときは `docs/panic-acknowledged.tsv` も更新する
  (fingerprint 列は script の出力からコピーする。手で書くと正規化がずれる)。
- 規模 / 優先度: 中 / P2 (1 種ずつ独立して進められる)。

### 1.193 編集バッジがファイル名スタックへ集約されない (2026-09-07)

- 出典: v3.6.0 リリース差分レビュー (Codex Astra) の指摘 7。**v3.6.0 の退行ではない。**
- 症状: 非代表メンバーに保存済みの編集があっても、スタックの集約セルにバッジが出ない。
  レビューは新しい「切」バッジについて報告したが、**確認したところ 6 種すべてが同じ**
  (補 / レ / 消 / 隠 / 文 / 切)。
- 機構: `App::item_has_one_level_edit_key` (`src/app.rs:48200` 付近) は Folder / ZipFile /
  PdfFile / ConvertibleArchive / ZipDir / SearchContainer を扱い、
  **`GridItem::Stack` は `_ => false` に落ちる**。フォルダと書庫への集約は実装済みなので、
  スタックだけが抜けている。
- **今回入れなかった理由**: 6 種すべてに関わるので、「スタックが編集済みページを含むとは
  何か」を 1 つ決める話になる。出荷直前に広げる範囲ではないと判断した。
- 判断が要る点: スタックは代表画像 1 枚を見せる集約セルなので、
  **代表だけを見るか、畳んだ全メンバーを見るか**。フォルダ / 書庫の「1 つ上の見える親にだけ
  表示し、さらに上位へは伝播しない」規則との整合も要る
  (`htdocs/mimageviewer/manual/grid.html` の状態バッジの説明)。
- 規模 / 優先度: 小〜中 / P3。
**2026-09-07 に一度実装し、性能を測って取り下げた。**

- 実装した形: `item_has_one_level_edit_key` に `GridItem::Stack` の腕を足し、
  `StackView` へ「メンバーの正規化 page key → group index」の写像を持たせて、
  **フォルダ配下の編集済み key 側を走査**してグループ所属を引いた
  (メンバー数ではなく編集済みページ数に比例させる狙い)。
  スクリプトで作った任意のグループでも正しく、修正前に落ちる回帰テストも付けた。
- **測ったら破綻していた。** debug ビルド、50 セル × 7 バッジ × 100 フレームの 1 フレーム平均:

| そのフォルダの編集済みページ数 | スタック | フォルダ (既存) |
| ---: | ---: | ---: |
| 0 | 1.66 ms | 1.43 ms |
| 400 | 32.2 ms | 1.61 ms |
| 2,000 | 127.3 ms | 1.48 ms |
| 10,000 | 197.5 ms | 1.48 ms |

- **フォルダ側は平ら**で、スタック側だけ線形に伸びる。理由は探索範囲:
  フォルダは `sub000\` という prefix で範囲が絞れるのに対し、**スタックのキーは
  範囲を狭めない**ので、フォルダ全体の編集済みキーを歩くことになる。
  スクリプト由来のグループは prefix 関係とは限らないため、prefix で絞る手は使えない。
- **したがって、素朴な走査では入れられない。** 必要なのは
  **group → 「編集を含むか」の索引**で、7 つのキー集合それぞれの更新箇所で失効させる。
  出荷直前の変更としては大きすぎたので v3.6.0 では見送った。
- 実装と測定テスト (`measure_stack_badge_cost`) は commit していない。
  作り直すときは、上の表を再現するところから始めると判断が早い。
- **これは退行ではない。** リリース済みの版でもスタックへは集約していない。

## 2. 一覧 / サムネイル / フォルダ走査

### 1.1029 一覧の動画サムネイルに使うコマを、指定位置 (秒数または %) の直前のキーフレームにする設定 — メールの要望 (2026-12-08)、§1.348 と同じ FFmpeg 経路 (2026-12-09)

- 状態: **未着手、v5.17.0 より後 (利用者決定 2026-12-09「1029はそれ以降」)**。方針の案は利用者と統括で決めた (2026-12-09)。実装の約束はしていない。
- 出典: 2026-12-08 のメールの要望。P キーで 1 本ずつ選ばなくても、既定で「動画の何秒目 (または長さの何 % の位置)」をサムネイルにしたい。同じメールの再生アイコンの要望は、既存の「動画サムネイルの目印」(v3.2.0 から、再生アイコン・左下バッジ・なし) を案内する返信案を作った。返信の送信は未確認。
- 現状 (コード確認、製品の起動なし): 一覧の動画サムネイルの優先順は、ピン留めフレーム (P キー) → 同名画像 → Windows Shell (`IShellItemImageFactory`、`src/video_thumb.rs`) (`src/app.rs` の「動画サムネイル優先順位」)。どのコマを使うかは Windows が決めており、mIV は選べない。mIV Remote の一覧も同じ Shell を呼ぶ (`src/remote_ipc/thumbnail.rs`)。
- 方針の案 (2026-12-09):
  1. **キーフレームだけをデコードする**。指定位置へ後ろ向きに seek し、着いたキーフレームをそのまま採用する。キーフレームから指定位置まではデコードしない。1 本あたりの処理は、開く・長さを読む・seek・1 コマのデコードで済む。既存のシークバー hover サムネ (`src/video/thumbnail.rs::should_adopt_seek_keyframe`、許容幅を無限にした場合と同じ) と、動画タイル (`tile_thumbnails.rs`) の seek・HW デコードを使える。
  2. **採用するのは指定位置の直前のキーフレーム**。キーフレームの間隔が長い動画 (画面録画など) では指定位置から大きく離れ、先頭のコマになることもある。これは割り切る。
  3. **位置は秒数または動画の長さに対する % のどちらかで指定できる** (利用者決定 2026-12-09、メールの要望どおり)。設定は「秒数 / %」の切り替えと値の入力欄。上限は付けない。秒数が動画より長いときは長さで切り詰め、最後のキーフレームを使う。% は長さを使うので、TS など長さが推定になる形式では少しずれ得るが、サムネイル用途なので割り切る。
     - 上限を付けない理由 (FFmpeg の seek の仕組みからの見立て、未計測): MP4・MOV は開いた時点で読んだ sample の表を引くだけ、索引のある MKV・WebM は索引を 1 回読むだけ、TS・MPEG は時刻での二分探索なので、後ろの位置でも費用はほとんど変わらない。例外は索引の無い MKV・AVI (途中で止まった録画など) で、先頭から読み進めるので後ろほど遅くなる。まれなので割り切る。
- 守ること:
  - 既定は今の動作 (Windows Shell) のまま。動画の多いフォルダを初めて開いたとき、エクスプローラーのキャッシュがある Shell より遅く見える可能性があるため、利用者が選んだときだけ使う。
  - 優先順はピン留め → 同名画像 → この設定 → Shell。FFmpeg で取れなかったら Shell に戻す (まれな失敗は既定の割り切り)。
  - デコードは worker で行い、UI スレッドから同期で呼ばない (`docs/ui-responsiveness.md` §4)。並行数・取消・一覧を離れたときの破棄を設計する。HDD・NAS ではファイルの途中を読むので遅くなり得る。
  - 設定を変えたら動画サムネイルを作り直す。今のサムネイルキャッシュが動画の取得元を区別しているかは未確認なので、設計時にキーを確かめる。
  - mIV Remote の一覧も同じ設定に揃える。
- §1.348 (`docs/backlog-on-hold.md`、H.265 だけ一覧サムネイルが出ない) との関係: 同じ FFmpeg 経路で、Shell が失敗したときの代わりにもなる。§1.348 で保留にした「一覧表示中にデコードを走らせる負荷」の判断を、この項目で一緒に行う。
- 負荷 (未計測): 1 本あたり数十〜数百 ms の見込み (コードの作りからの見立て)。着手前に、H.264・H.265・4K・NAS 上のファイルなどで 1 本あたりの時間を測ってから方式を決める。

### 1.942 ZIP を左ツリーへ並べ、展開したときだけ内部のフォルダを調べる — 5ch >>932、遅延取得の検討 (2026-11-29)

- 状態: **v5.13.0 以降に延期 (利用者 2026-12-03、v5.12.0 は §1.976・§1.977 を優先して出すため)**。 以前の状態: **v5.12.0 に延期 (利用者 2026-12-02。v5.11.0 は §1.946・§1.948 を中心に 12-03 に早めに出すため)**。 以前の状態: **次の版 (v5.10.0 の次) に入れる (利用者決定 2026-12-01)**。 以前の状態: **設計・検討タスク、未着手、収録版未定**。利用者は、ZIP を並べ、内部は展開したときだけ非同期に調べる方向でまず検討すると決定 (2026-11-29)。実装の採否・時期はまだ約束しない。子フォルダの有無の表示 (§1.941) と合わせて検討するが、実フォルダの改善だけを先行できるよう分ける。スレへの投稿済みとは確認していない。
- 出典: [>>932](https://egg.5ch.io/test/read.cgi/software/1782419551/932) の「zipもツリーに出てます」という ViX との比較。利用者から「ViX では ZIP の中身までツリーに出るようだ」と補足があった。報告者が ZIP の内部までを必須と明言したわけではなく、今回 ViX や mIV を起動して比較検証したわけでもない。
- 現状 (コード確認、製品の起動なし): `src/folder_pane.rs::scan_real_subfolders_inner` は実ディレクトリだけを列挙し、ZIP/PDF は除外する。`active_filesystem_folder` は ZIP 等を閲覧中も元ファイルの親を指す。Ctrl+↑↓ 用の `folder_tree` と、一覧内の `ZipTree` / `ZipDir` は左ツリーとは別の仕組みで、そのまま左へ表示できる状態ではない。
- 検討する動作: ZIP 自体は名前・種類からツリーへ並べ、一覧表示のために全 ZIP の中身を先読みしない。未確認の ZIP には展開できる表示を残し、展開要求で内部のフォルダ構成を非同期に取得する。内部フォルダが無いと確認できれば展開矢印を消すが、ZIP 本体を開いて画像を閲覧する操作は残す。内部フォルダの有無を展開前から正確に示す案や、件数の先行集計は初期案に含めない。
- 負荷・キャッシュ: 通常 ZIP の内部フォルダは、画像を解凍せずエントリ名から求める。明示的な directory entry の無い `folder/page.jpg` も扱う。ただし目次の読み込みは必要で、多数エントリや NAS では無負荷にならない。再帰的な画像展開・代表サムネ生成・ネスト書庫の事前 materialize はツリー表示のために開始しない。取得は必要な枝だけに限定し、多数展開時の並行数・取消・非表示時の寿命を設計する。結果は「フォルダなし」も含めて再利用し、ZIP の変更時は失効する。取得失敗・パスワード待ち・取消を「フォルダなし」として保存しない。
- 設計する境界: 実フォルダ・ZIP 本体・ZIP 内部の階層を型と論理 source / prefix で区別し、開く・現在地追従・並べ替え・更新・折りたたみ・キー操作を既存の ZIP ナビゲーションへ接続する。実フォルダ用の読み取りや貼り付け・ドロップ等へ ZIP 内部の仮想パスを渡さない。RAR・PDF・EPUB・ZIP 内 ZIP の展開まで暗黙に広げず、対象形式と深さは設計時に確定する。安全なパス処理と既存の読書位置・編集内容の identity を維持する。
- 確認候補: 画像だけの ZIP、単一/複数/暗黙の内部フォルダ、大量エントリ、遅い保存先、更新・削除・失敗、展開の取消・開き直し。現時点で速度・動作の実測や受入テストは行っていない。関連: [ツリー再照合](folder-tree-refresh-plan.md)、[ツリー D&D](folder-tree-dnd-plan.md)、[ネスト ZIP](nested-zip-tree-plan.md)、[仮想フォルダ](virtual-folders.md)。

### 1.318 起動時の索引走査を HDD ごとに 1 本ずつ順に回す (D2) — 実測から保留 (2026-10-03)

- 背景: v4.3.0 の起動時索引スキャン軽減 ([startup-index-scan-plan.md](startup-index-scan-plan.md) §8 の段 3)。
  「起動時に、mIV を終了していた間の変更を確認しない」設定 (既定 OFF) を ON にすれば起動時の走査は
  ほぼゼロになる。本項目は **設定 OFF (既定) の利用者向け** の追加改善。
- 実測 (利用者環境、2026-10-03 OS 再起動直後・設定 OFF、`mimageviewer.log`): 冷えた状態の起動時間は
  HDD 上の走査で決まっていた。
  - 名前索引 d:\home\18 (HDD、12,219 フォルダ) 95 秒、e:\share\18 (HDD、29,177 フォルダ) 309.8 秒。
  - 別バージョン索引 (全 root) 311.9 秒。e:\share\18 の名前索引とほぼ同時に終わっており、同じ HDD を
    並行に走査して互いのシークを増やしている可能性がある (ログからは確定できない)。
  - SSD 上のアイテム索引は改修で十分縮んだ (comfyui 32→18 秒)。キャッシュが温まった状態では
    名前索引 e:\share\18 は 6.5 秒、別バージョン索引は 42 秒。
- 案 (D2): 名前索引・アイテム索引・別バージョン索引の起動時の全体走査を、**同じ物理ディスク上では
  1 本ずつ** 順に走らせる (系統をまたぐボリューム単位の順番待ち)。後から走る系統は OS のキャッシュに当たる。
  別バージョン索引は既にボリュームごとの並列上限を持つので、その仕組みとの関係を設計で決める。
- 見送った案 (D1): 名前索引とアイテム索引の走査を 1 回にまとめる。上の HDD 2 か所は名前索引だけの
  お気に入りでアイテム索引の走査が無く、効果が無い。
- 着手前に: 同条件 (OS 再起動直後・設定 OFF) で系統ごとの開始・終了時刻を perf に出し、並行走査が
  実際に遅くしているかを先に確かめる。効果が出なければ実装しない。
- 規模 / 優先度: Medium / P3 (設定 ON で常駐利用の課題は解決済み)。

### 1.311 Remote の起動で例外が出ると、記録も代わりの表示も出ずに画面が真っ黒のまま残る — 独立レビュー (2026-09-30)

- 出典: Remote が真っ黒になった件 (2026-09-30、利用者が iPad で報告。原因は `app.js` の起動ブロックが後方の `const` を
  TDZ で読んでいたこと、branch `remote-boot-order` で修正) の独立レビューで見つかった、もとからある診断の穴。
- `boot()` の最初の描画 (`renderLoading`) が `try` の外にあり、`boot()` が返す Promise も誰も捕捉しない。
  そこで例外が起きると unhandled rejection になるが、telemetry は認証前の event を捨てる (`app.js` の telemetry 送信側)。
  さらに起動の早い段階で立つ `__mivRemoteAppStarted` が HTML 側の代替表示を抑止するので、利用者には真っ黒の画面だけが残り、
  Remote のログにも何も届かない。今回もログに「全モジュールを取得した後、何も来ない」ことしか残らず、原因はコードを読んで特定した。
- 方針候補: 起動の最初の描画も含めて `boot()` 全体を失敗時の表示 (`renderError` 相当) に通す。認証前でも、起動失敗だけは
  個人情報を含まない固定の分類で送る経路を用意する (`/api/telemetry` はセッション取得を要求しない)。代替表示を抑止する印は、
  最初の画面を実際に描けた後に立てる。
- 規模 / 優先度: Small / P3 (起動失敗そのものは今回の修正で解消済み。次に同種の失敗が起きたときの調査を速くするための項目)。

### 1.308 動画のサムネイルに長さを表示する — 実装済み (2026-09-30) — v4.3.0 で出荷、残り: 初回 probe 時間・体感の計測

- **実装**: 動画・音声の右下へ既定 ON の長さバッジを追加。一致数と既存バッジを優先する。
  可視 + 先読みの既存遅延取得に乗せ、集約ビューも実ファイルの親 catalog の `video_meta` を共有。
  長さ・解像度・コーデックと確定失敗を保存し、typed `Interrupted` (取消 / timeout / 一時 I/O 失敗) は保存しない。
  一時失敗は再 open で再取得し、空ファイルの確定失敗も保存する。表示モード切替で旧 stage を取り消し、
  保存前の source 照合・取消確認は DB ロックの外で行う。確認後の変更で古い行が残っても
  identity 不一致の miss として再取得する。モード切替後も専用選択情報の要求を同じ計画に引き継ぐ。
  既存 settings.db の不足項目は ON。設計と簡素化の判断は [catalog-design.md](catalog-design.md#動画音声メタデータ-video_meta)。
  実機の初回 probe 時間・体感計測は下記「未計測」のとおり未実施。

- 出典: 利用者メール (2026-09-30、v4.2.0)。「スマホで撮った画像と動画を取り込んだフォルダで、
  動画が短いのか長いのかを、ファイルを選択してツールチップで確認している。サムネイル表示枠の
  どこかに出せると便利」。
- **決定 (2026-09-30 開発者判断)**:
  - **右下にバッジで出す。** ただし**フィルタ一致数を優先**し、長さバッジが譲る
    (普段出ないのは一致数のほうなので、角は一致数に渡す)。
  - **既定 ON。**
  - **PDF のページ数と同じく永続キャッシュまで実装する** (速度を優先)。
  - **長さ・解像度・コーデックをまとめて保存する** (根拠は下記「まとめて保存する理由」)。
  - 表示形式は **`分:秒` / `時:分:秒`** (`1:02:03`)。
- **担当**: master 側で動画まわりを進めているセッションで実施する (2026-09-30 利用者判断)。

#### 既にあるもの (作らなくてよい)

- **データと取得処理**: `DetailsColumn::VideoDuration` と `thumb_tooltip_show_video_duration`
  が既存で、利用者が今見ているツールチップの値がそれ。取得は
  [`probe_video_details`](../src/app/metadata_ops.rs:1630) で、FFmpeg でコンテナのヘッダを
  開くだけ。cancel トークンと 10 秒の打ち切り付き。
- **遅延取得の仕組み**: [`poll_details_meta_load`](../src/app.rs:59382) が、可視範囲 + 先読みの
  段階取得、スクロール時の優先差し込み、idle gate、表示集合が変わったときの cancel を持つ。
  利用者の言う「ページ数と同じように遅延して表示」はこの経路そのもの。
- **四隅の配置**: [thumb_overlay_layout.rs](../src/thumb_overlay_layout.rs) が占有を一括管理し、
  **占有と衝突したら上へ逃げ、逃げ場が無ければ出さない**仕組みを既に持つ
  (`occupied` と `filter_match_count` の持ち上げ処理)。新しい衝突処理は書かない。

#### 現在の四隅の占有 (コードから)

| 位置 | 載っているもの |
| --- | --- |
| 左上レーン | 再生位置 (`bookmark_time`)、タグ、編集バッジ (補 / レ / 消 / 隠 / 文 / 切 / 📌) |
| 右上 | 選択チェック、スタックの「N 枚」(+ `TOP_RIGHT_RESERVE = 28.0`) |
| 下辺 | 左に種別ラベル (MP4 等)、中央にファイル名、**★は左下角** (ふさがれたら上へ逃げる) |
| **右下** | **フィルタ一致数だけ**。しかも一致数を出しているときのみ |

**右下には常設の住人がいない。**★が左下角なので、通常は競合しない。

#### 実装の要点

1. 設定を 1 つ追加 (**既定 ON**)。参考として既存の既定は
   `thumb_tooltip_show_video_duration = true` / `details_show_page_count = true` /
   `details_show_video_duration = false`。
2. **[`details_lazy_columns_visible()`](../src/app.rs:59657) の Thumbnail 分岐に条件を足す。**
   今このモードで取っているのは **AI モデルファセットと「選択情報の対象 1 件」だけ**なので、
   ここが実質の変更点 (可視範囲の動画を全部 probe するようになる)。段階取得には乗る。
3. `thumb_overlay_layout` に `BadgePriority` を 1 つ足して右下へ置く。衝突時は既存の
   「上へ逃げる / 逃げ場が無ければ出さない」に乗せる。
4. **永続キャッシュ**: フォルダごとの catalog DB に `video_meta` を追加する。形は既存の
   [`pdf_meta`](../src/catalog.rs:1127) / `container_page_meta` と同じ
   (`filename` PK + `mtime` + `file_size` + 値) にし、**miss のときだけ probe** する。
   - 追加テーブルなので**既存行に触らない additive 変更**。移行コードは不要だが、
     その判断をコミットメッセージに残す (CLAUDE.md「永続データ・スキーマ変更時の判断」)。
   - 無効化は既存 2 テーブルと同じく `mtime` / `file_size` 一致で判定する。
   - メモリ内の `DetailsLazyMeta` はそのまま残し、DB をその下の層として噛ませる。

#### まとめて保存する理由 (詳細表示の高速化に直結する)

**長さ・解像度・コーデックは 1 回の probe から 3 つとも出る。**
[metadata_ops.rs:948](../src/app/metadata_ops.rs:948) で
`video_probe.map(|probe| (probe.duration_secs, probe.dims, probe.codec))` と 1 度に取り出し、
取得可否も `load_video_meta` という**単一のフラグ**で束ねている。

- **長さだけ保存すると、詳細表示は結局 probe する。**解像度・コーデックが DB に無いので、
  同じファイルをもう一度開くことになり、詳細表示は速くならない。
- **3 つまとめて保存すれば、動画・音声の詳細メタ経路がまるごと DB 読みになる。**
  詳細列・ツールチップ・選択情報バーが、今の「開くたびに probe」から解放される。
- 保存量は 1 ファイルあたり整数数個と短いコーデック名だけで、増分は小さい。
- **対象は動画だけではない。**[metadata_ops.rs:939](../src/app/metadata_ops.rs:939) の
  `video_meta_failed` 判定が `GridItem::Video(_) | GridItem::Audio(_)` の両方を見ており、
  音声は [`probe_audio_details`](../src/app/metadata_ops.rs:1669) が同じ型を返す
  (長さ + コーデック、解像度は `None`)。**同じ表で音声も賄える。**

#### 追加決定

- **決定 (2026-09-30 利用者)**: 読めなかったファイルも「読めなかった」として DB に残す (`pdf_meta` の `password_required` と同じ negative cache。`mtime` / `file_size` が変わるまで読み直さない)。
- **決定 (2026-09-30 利用者)**: 音声ファイルも同じ表に入れ、**音声セルにも長さのバッジを出す**。
- 桁が増えたとき (`1:02:03`) も全文の実測幅を使い、左隣の要素とぶつかったら
  既存の「上へ逃げる / 逃げ場が無ければ出さない」に従う。セルの幅に収まらない場合も省略する。

#### 未計測

- 1 件あたりの probe 時間と、**キャッシュが空のフォルダを初めて開いたときの体感**。
  2 回目以降は DB を引くだけになる。

#### 回帰確認

- 動画セルの右下に出る。★ / 種別ラベル / ファイル名と重ならない。
- フィルタ一致数を出している状態で重ならない (長さが上へ逃げる)。
- セルが小さいとき、既存のバッジを押しのけない (逃げ場が無ければ出さない)。
- **2 回目以降のフォルダ表示で probe が走らない** (perf ログで確認)。
- ファイルを差し替えて `mtime` / `file_size` が変わるとキャッシュが無効になる。
- 詳細列とツールチップの値が従来と一致する。
- 動画以外のセルには出ない (音声セルに出すかは上の決めことに従う)。
- **フィルタ一致数と同時に出る状況で、一致数が角に残り、長さのほうが譲る。**
- 詳細表示で、長さ・解像度・コーデックの 3 つとも DB から出る (probe が走らない)。
- 規模 / 優先度: Small〜Medium / P3 (利用者提案)。

### 1.309 共通の代表サムネ pin resolver が UI スレッドで metadata・入れ子 pin・動画 WebP を読む — 独立レビュー (2026-09-30)

- 出典: §1.307 の実装中の Codex 独立レビュー。コード上の I/O 経路を確認した発見で、実測した停止時間や新しい利用者報告はない。
- 通常フォルダ・検索・スマートフォルダ・サブフォルダ展開・Collection は、UI の `make_load_request` から同じ
  `apply_folder_thumb_pin` を呼ぶ。通常 enqueue は `src/app.rs:45651`、優先要求は `src/app.rs:45185`、品質更新は
  `src/app.rs:46248`。共通の pin 適用・cascade 解決は `src/app.rs:87243` / `src/app.rs:87252`。
- Auto aspect の初期 seed は `src/app.rs:18971`、色 scan の要求構築は `src/app/color_filter.rs:617` でも同じ
  `make_load_request` を使う。これらも将来の worker 移行対象に含める。
- cascade resolver は `src/folder_thumb_pins.rs:845` で `std::fs::metadata`、`src/folder_thumb_pins.rs:919` 付近の
  子コンテナ lookup から `src/app.rs:87147` の closure を通して nested pin DB を参照する。
  Video leaf は `src/app.rs:87322` の `VideoPinDb::lookup` で WebP を UI へ読み出す。
  代表 pin が適用される各要求でこの同期参照が発生する。worker の `lookup_many` / video-folder seed を用意しても、
  要求構築で resolver をもう一度呼ぶコストは残る。
- §1.307 は「他一覧と同じ仕組み」の最小修正を優先し、この既存コストを Collection にも許容する設計判断。
  この項目は別変更で、共通解決を thumbnail worker へ移す。通常・優先・詳細／seek・SourceOnly 品質更新が同じ境界を使い、
  cascade identity、full-path key、seed availability、コンテナ変換、generation / cancel / viewer-context 所有を保持する。
- 規模 / 優先度: Medium / P3。全一覧に共通の変更なので独立設計レビューと回帰を行う。今回の §1.307 では実装しない。

### 1.300 通常版とポータブル版に同じ --data-dir を指定すると同じデータフォルダを同時に使えてしまう (2026-09-28)

- 出典: EPUB D15 (キャッシュの即時削除) の設計中に実装担当がコードで発見。独立レビューも確認。
- 内容: 二重起動防止の mutex 名が版 (flavor) ごとに異なる (`src/single_instance.rs:59`) ため、両版に同じ `--data-dir` を
  明示すると 2 つの core が同じデータフォルダの DB (設定・評価・タグ・EPUB キャッシュ等) を同時に使える。既定のデータフォルダは
  別なので通常の使い方では起きない。
- 現状の扱い: この使い方は対応外 (単一 core 前提)。D15 もこの前提で設計し、別 core 検出は入れない (設計担当判断 2026-09-28)。
- 方針案: mutex・通知名を解決済みデータフォルダだけで決め、同じデータフォルダの同時使用そのものを防ぐ。launcher の通知
  (`crates/launcher/src/main.rs:370`) と installer の停止判定 (`installer/mimageviewer.iss:80`) も合わせて見直す。
- 規模 / 優先度: Small〜Medium / P3。

### 1.302 非 Windows 向けの代わりの処理 (`cfg(not(windows))`) と影ハーネスを整理する — CI job 廃止の後始末 (2026-09-29)

- 経緯: v4.2.0 の公開準備中、ubuntu の非 Windows cfg `cargo check` job が EPUB / フォルダ履歴の取り込みで 5 件のエラーになった。
  mIV は Windows 専用で他 OS へ移す予定がなく、この job のための修正が 7 月以降 8 回以上続いたため、**利用者の判断で job を廃止した**
  (`.github/workflows/ci.yml`、CLAUDE.md リリース手順 6.5)。
- 残っているもの (コードの参照): `src/` に `cfg(not(windows))` が 90 ファイル 355 か所。どこでも実行・テストされない分岐で、
  job 廃止後はコンパイルが通る保証もない。`scripts/check-non-windows-shadow.ps1` もゲートから外れた。
- 方針案: `cfg(not(windows))` 側の代わりの処理を消し、Windows 専用のコードから意味のない `#[cfg(windows)]` を外すかを判断する。
  一括で消すと差分が大きいので、触る領域の作業のついでに消すか、機械的な一括変更 (Windows のビルド結果が変わらないことを確認) にするかを先に決める。
  影ハーネスは削除候補。`docs/release-verification-records.md` の過去の記録は残す。
- 規模 / 優先度: Medium / P3 (利用者への影響なし。コードの見通しの問題)。

### 1.303 別ウィンドウを開くと、フォーカスを 2 回取る (読み込み中の枠と、ページの表示) — smoke のログから (2026-09-29)

- 観測 (AlwaysOnTop smoke のログ、`target/ui-smoke-runs/20260929T121319957Z-204608-AlwaysOnTop-5f0bd9d4`): グリッドから別ウィンドウを開くと、
  読み込み中の枠を表示した時点 (`detached_loading_shell`) と、ページを表示した時点 (`open_fullscreen` の後) の 2 回、
  別ウィンドウの viewport に `Visible(true)` + `Focus` が出る。約 100 ms の間に元のウィンドウへ戻ると、2 回目でフォーカスを奪い返される。
  利用者が実機で困った報告は無い。v4.1.0 から同じかは未確認。
- 対応: v4.2.0 では smoke の待ち合わせを「ページが描かれて別ウィンドウが前面」まで延ばした (`scripts/ui-smoke/always-on-top.rhai`)。
  製品側でフォーカス要求を 1 回にまとめるかは、detached リワーク (§2) の所有規則に沿って判断する。
- 規模 / 優先度: Small / P3。

### 1.305 環境設定の OK で、ダイアログ表示中に環境設定の外で変わった設定値が開いた時点の値へ戻る — コード調査 (2026-09-27)

- §1.317 の設定取り込み後の OK も既存経路を使うため、`video_playback_speed` 等の最新値が戻る問題を引き継ぐ。転送対象外の分類だけでは解消せず、今回未修正 (2026-10-04、利用者承認済み)。
- 出典: §1.251 (音声トラック選択) S5 の独立レビューと実装者の調査。環境設定はダイアログを開いた時点の `Settings` を
  複製し (`preferences.rs` の開始時コピー)、OK で設定全体を差し替える (`settings.rs` の差し替え前の移送は一部の
  フィールドだけ)。ダイアログ表示中に別ウィンドウの再生・操作などで変わった値は、OK で開いた時点の値に戻る。
- 再生位置 (`video_resume_positions`) と音声トラックの選択は §1.251 S5 で修正済み (クリア操作の有無だけを編集意図
  として保持し、クリアしていなければ live の値を引き継ぐ)。
- 同じ形の候補が 69 フィールドある (静的な照合。環境設定の外に書き込みがあり、移送されないもの。ダイアログ表示中に
  その更新経路が同時に使えるかは未確認)。例: 動画の音量・mute・速度・ループ・seek strip の状態、フルスクリーンの
  fit / ナビゲーター、隠蔽ブラシの設定、書き出しの最後のフォルダ、スライドショー、VST の plugin 一覧、トレイ常駐など。
  一覧は §1.251 S5 の実装報告にある。
- 対応方針 (案): 環境設定が編集したフィールドだけを差分として適用する形にする (開いた時点の全体コピーで差し替え
  ない)。どのフィールドが環境設定で編集され得るかを 1 か所で持ち、それ以外は live の値を保つ。
- 観測: 利用者・エージェントとも実機での観測は無い (コード上の判断)。
- 規模 / 優先度: Medium / P3。

### 1.306 映像と音声の長さが大きく異なる動画で、片方が終わった区間への seek が巻き戻り・準備完了待ちになる — コード調査 (2026-09-27)

- 出典: §1.251 (音声トラック選択) の再生中の切り替えの修正に対する独立レビュー。音声トラックの切り替えは位置を保つ
  seek を使うので、この区間で切り替えると同じ影響を受けるが、原因は seek 全般の終端の扱いにある。
- 映像が先に終わり音声だけが続く区間: 映像の終端は現行では素材全体を読み終えた後にしか届かず (`decoder.rs` の
  video EOF)、その区間の位置へ seek すると映像が target 以降のフレームを出せず準備完了 (`FirstFrameReady`) が来ない。
  音声トラックの切り替えは表示中の (最後の) フレームの時刻へ seek するので、音声が巻き戻る。
- 音声が先に終わり映像だけが続く区間: その位置へ seek すると音声の `BufferReady` が素材全体の EOF 待ちになり、
  Buffering 中の映像の先読み制限で demux が EOF まで進めず、準備完了待ちが長引く可能性がある。
- 既存の対処は時間の保険 (`seek_eof_stuck_since`) と、末尾の相対 seek の境界判定だけ。
- 音声トラックの切り替えでは、長さの分かる切り替え先がその位置で終わっている場合は保留にして避けている
  (§1.251 設計 §7.3)。範囲の分からないトラック (MKV で `DURATION` タグが無い等)、および範囲の中で音声の packet が
  長く途切れているトラックでは、その位置以降に準備量の音声が無いと Buffering のまま止まり得る (元のトラックでは
  起きない、切り替え固有の経路)。そのトラックに音声がある範囲への seek か、元のトラックへの切り替えで回復する。
  根本の解決は、切り替え先の音声を準備できない世代の準備完了規則として、seek 全般の終端の扱いと合わせて検討する。
- 対応方針 (案): stream ごとの終端を全体 EOF より前に確定して engine の readiness に反映する、または片方の stream が
  終わった世代の準備完了規則を設ける。§1.251 の設計第 8 版の検討 (docs/audio-track-selection-plan.md §7.3) を参照。
- 観測: 利用者・エージェントとも実機での観測は無い (コード上の判断)。該当する素材 (長さが大きく異なる A/V) の
  テスト素材は未作成。
- **§1.310 の修正で逃げ道が 1 つ減った (2026-09-30、利用者判断で許容)**: これまでは準備完了待ちで止まった状態からSpace で 0 秒へ再生し直せた。これは `toggle_play` が demux の入力終端フラグを「再生終了」と取り違えていた副作用で、§1.310 で再生し直しの判定を engine の `Eof` に改めたため、この状態では Space で戻れなくなる (独立レビュー指摘、`tail-audio.mkv` で映像終端後へ seek)。シークバーで手前へ seek し直す・次の項目へ移る経路は残るとコード上は判断 (実行時は未確認)。
  - 構造の所見 (§1.310 実装担当の調査、2026-09-30): seek 後に「このストリームからはもう出力が来ない」ことを示す経路が無い。映像 EOF は decoder が engine へ知らせずに消費し ([decoder.rs](../src/video/decoder.rs) の video EOF 処理)、target より前のフレームは捨てて最後のフレームを残さない。音声 EOF も drain するだけで完了を知らせない。readiness は `FirstFrameReady` / `BufferReady` だけを待ち、「出し切った」という結果を持たない。直すには seek 世代ごとの lane 結果 (待ち / 出力あり / 出し切り)、最後のフレームの提示、音声の出し切りと残る側の clock 選択、`Buffering` から `Eof` への解決、キューが詰まっても出し切りを確定できる進行保証が要り、demux・decoder・audio pump・presentation・pacing の所有をまたぐ。短い尻尾だけを先に直す部分修正も可能だが、長い尻尾は残る。利用者判断で v4.3.0 では行わず、次の版以降でまとめて設計する。
- 規模 / 優先度: Medium-Large / P3。

### 1.294 並列実行時だけ落ちるライブラリテスト 2 件 (2026-09-27) — content identity の隔離は修正済み (2026-10-01)

- 観測: 2026-09-27 の全ライブラリテスト (他 worktree のビルドと並行、高負荷) で各 1 回失敗。どちらも単独実行では 3 回とも成功。
- `content_identity::tests::an_origin_whose_edits_were_all_removed_stops_being_a_restore_source`
  (`src/content_identity.rs` の空の復元元の掃除): 掃除は「観測中に編集記録が 1 件でも出たらこの回は掃除しない」を
  プロセス共通の `record_sequence()` で判定する。並列の別テストが編集を記録すると掃除が見送られ、flag が下がらず失敗する。
  製品の挙動としては意図どおり (次のフォルダ訪問でやり直す)。テストの隔離の問題。EPUB 作業の S2c-2 検収で
  「RECORD_SEQUENCE 共有の不安定テスト」として別課題にされていたもの。
- 追記 (2026-10-01、§1.313 fix3): 上記と同じ content identity test が pin reload fix2 の通常並列 full lib で2回連続して失敗した。モジュール内だけの既存 `lock_record_sequence` を、App fixture も保持する共通 `data_dir::test_override_lock` に揃え、standalone の sequence reader／writer 11テストをその lock で直列化した。直接 probe／失敗した recorder submit と、App の pin／rating／tag／undo／ページ編集等の間接 record が別テストの cleanup と重ならない。既に App fixture を持つテストと共通 detection helper では再取得しない。製品の sequence／掃除仕様と assertion は変更しない。通常並列の full lib 2回がともに 9915 pass／0 fail／51 ignored（528.65秒／545.20秒）。結果は [pin-reload-audit.md](pin-reload-audit.md) fix3 に記録。LUT 待機と下記 GL／wgpu crash は今回の修正対象ではなく、未解決のまま。
- `app::tests::pipeline_cache_refactor_tests::colorize_display_gate_requires_final_effect_for_creative_lut`:
  非同期の LUT 読み込みを `yield_now` 1 万回だけ待つ。高負荷で待ち切れない。
- 追記 (2026-09-27): 同日、並列の全ライブラリテストでテスト実行ファイル自体のアクセス違反 (`0xc0000005`、Windows のエラーダイアログ「wgpu Device Class ...: mimageviewer-<hash>」を**利用者が目撃**、スクリーンショットあり) が別 worktree で 2 回起きた。並列度を下げた再実行では完走。「wgpu Device Class」は GL の隠しウィンドウ名で、ui_snapshot で以前から見ている間欠クラッシュと同じ系統と推定 (未確認、ダンプなし)。エラーダイアログが出るとテストが止まったままになるので、無人実行では問題が大きい。
- 方針: content identity は既存の共通 test lock による隔離を適用。残る LUT 待機は待ち回数を増やすだけの対処をせず、
  完了通知を待つ形で直す。規模 / 優先度: Small / P3 (リリース判定のたびに単独再実行の手間がかかる)。

### 1.296 補正済み可視サムネイル生成にフレーム予算を設ける — 独立レビュー (2026-09-27)

- 観測: 20 列対応の独立レビューと実関数を通した headless 計測テスト。4K・Windows 175% の横長セルでは可視範囲と追加行で約 400 セルとなり、補正生成だけで約 40ms と見積もられる。描画・GPU 転送を含む実フレーム値は `--perf-log` の可視セル別フレーム集計で確認する。
- 契機: 全体標準の変更・全ページ適用/解除などの一括無効化、一覧に戻る時の未生成セル、トレイ復帰後のサムネイル再ロード、列数/表示サイズ変更や keep 範囲への再入場。単一ページの色調スライダー終了とメタデータ取込の不要な全消去は個別無効化に変更済み。
- 次回以降の案: 可視セルの補正生成に 1 フレーム予算を設ける。その際、予算待ちのセルに未補正画像を一瞬見せない表示方針（保持画像・プレースホルダー等）を合わせて設計し、利用者が選ぶ。今回のリリースでは予算を入れず、一時的な重さを許容する。データと最終的な表示の正しさには影響しない。
- 規模 / 優先度: Medium / P2（次回以降、利用者判断待ち）。

### 1.415 別ウィンドウ・固定の一覧が、本の構造変更の後も旧い path のキーで編集情報を読み直す — コード調査 (2026-10-21)

- 出典: §1.272 (本の構造変更での path キー DB の付け替え。e0d096601 で取り込み済み、記録は [book-key-migration-plan.md](book-key-migration-plan.md)) の独立コードレビュー (Codex gpt-6.1-sol / xhigh) の指摘。**コードを読んで見つけたもので、実アプリでは確かめていない** (観測者なし)。
- 構造: 本の並べ替え・移動・改名の後、別ウィンドウ (F12) と Snapshot・検索/コレクション由来の固定一覧は、リリース済みの仕様どおり旧い path・旧い items を保つ ([spread-shift-memory-plan.md](spread-shift-memory-plan.md) §11.6、[book-key-migration-plan.md](book-key-migration-plan.md) §3.10)。ところが編集の全体通知 (`PAGE_EDIT_WRITES`) を受けた通常の再照合 (`poll_page_edit_reconciliation`) は、それらの context でも旧い path のキーで DB を読み直す。旧キーが空になれば編集表示 (補正・表示トリム等) が消え、詰め直しで旧キーが別の画像の行になれば、旧い画素にその画像の編集が重なる。
- 退行ではない: §1.272 の修正より前の 8 種 (補正・ローカル調整・切り取り・マスク・隠蔽・注釈・★・タグ) の付け替えも同じ全体通知を出していた。§1.272 の修正で付け替え対象に加えたストア (表示トリム・内容同一性・編集プレビュー等) は、変更前は旧キーに残っていたので、固定一覧では「偶然そのまま見えていた」ものが見えなくなる、という表示上の差はある。
- 直し方の方向: 「保持している窓が持つ path キーと、キーの所有画像が変わる操作」の契約を決める (旧キーを読み直さない / 窓を作り直す / 閉じる)。detached viewer リワークの範囲 ([detached-rework-plan.md](detached-rework-plan.md)) で扱う。症状パッチは入れない。
- 規模 / 優先度: Medium / P3 (本の構造変更をしたとき、同じ本を別ウィンドウ・固定一覧で開いている場合だけ)。

### 1.274 一括加工の途中で本を並べ替えると、詰め直し後に同じ名前になった別ページへ編集が付き得る — コード調査 (2026-09-24)

- 出典: 同上 (調査の C01 / C02)。コードを読んで見つけたもので、実行して確かめてはいない。
- 構造: 一括加工 (`edit_bundle_bulk`) と個別加工 (`edit_bundle_app`) の worker は、開始時に捕捉した path キーへ、
  UI への完了通知より前に DB を書く。その間に同じ本の並べ替え・移動 (詰め直し) が完了すると、旧 path に
  別のページが来ている状態で書き込む。
- 直し方の方向: 本の構造変更 (並べ替え・移動・改名・削除) を始める前に、その本のページへの進行中の
  書き込みの完了を待つ (または書き込み側が開始時と書き込み時の本の世代を比べて拒否する)。
  R2 では全書き込みを関所に通す大掛かりな形にしたが、この不具合だけなら構造変更側の待ち合わせで足りる見込み。
- 規模 / 優先度: Medium / P3 (一括加工と並べ替えを同時に行ったときだけ)。

### 1.271 タグの sidecar を有効にした本を並べ替えると、sidecar の中の旧ファイル名が別の画像を指す — コード調査 (2026-09-24)

- 出典: X 投稿予約 R2 の変更入口調査と設計レビュー (`x-scheduled-post` ブランチの
  `docs/x-post-r2-mutation-inventory.md` A22 / B21 / C09、`docs/x-post-r2-design.md` §8)。
  **コードを読んで見つけたもので、実行して確かめてはいない** (観測者なし)。
- 構造 (コードから):
  - 設定「タグの sidecar」(`tag_sidecar_backup_enabled`、既定 OFF) が有効だと、本ページへのタグ付けで
    本フォルダに `mimageviewer.dat` が作られる (`src/tag_ops.rs:21-39`、`src/app.rs:61074-61096`)。
    製本設計 (`docs/compile-book-plan.md` §2.4) の「本はサイドカー無しの純フォルダ」と食い違う。
  - sidecar の項目は相対ファイル名がキーで、画像の identity を持たない (`src/sidecar.rs:79-104`)。
    1 項目に補正・マスク・注釈とタグが同居する。
  - 本の並べ替え・別本への移動・詰め直しでページのファイル名が変わっても、sidecar は書き直されない。
    後で復元 (`src/app/sidecar_restore.rs`、`src/sidecar_import.rs`) が走ると、旧名で組み立てたキーへ
    書き戻す。並べ替えで `0001_…` という名前が別の画像に移った本では、sidecar に残る旧 `0001_…` の
    タグが、**今その名前を持つ別の画像**に付き得る
    (`src/sidecar_import.rs:301,1308-1334`、`src/tags_db.rs:370-400`)。
- R2 での暫定対応 (x-scheduled-post、2026-09-24 利用者の判断): 製本ルートの中の本フォルダ・役割本では
  sidecar から**自動復元しない**。本を製本ルートの外へ移した後は通常フォルダとして復元されるので、
  そこでは古い相対名による付着が残り得る (この項目で直すまでの例外)。
- 直し方の方向: 本の構造変更 (並べ替え・移動・改名・削除) の journal の段階で、sidecar を**全フィールドについて**
  新しい相対名へ付け替える (タグだけで作り直すと補正等のバックアップを消す)。書き込み・復元・journal の
  調停、完了印、復元中の再分類の扱いが要る。設計レビューで挙がった論点は `docs/x-post-r2-design.md` §7 の
  v5〜v11 の記録にある。
- 確認方法 (直す前に): タグの sidecar を有効にし、2 ページの本の 1 ページ目にだけタグを付けて並べ替えで
  入れ替え、mIV のデータ (tags.db) を消して本を開き直したときに、タグがどちらの画像に付くかを見る。
- 規模 / 優先度: Medium / P3 (既定 OFF の設定と、DB を失った後の復元が重なったときだけ)。

### 1.269 非アクティブ窓の元ファイルが外部で消えたとき、再アクティブ化で parked 表示を保てない — コードレビュー (2026-09-23)

- 出どころ: §1.267 実装時の実装担当 (GPT-6 Sol) の報告と、独立レビュー (別の Sol) のコード確認。**実機での観測ではない**。
- 内容: 別ウィンドウが parked の間に元の画像がアプリ外で削除・移動されると、再アクティブ化は passive snapshot を外して
  新しい context を commit し、非同期の読み込みが失敗を返すのはその後になる。parked 表示 (最後に描いた絵) が失われ得る。
- **既存の挙動**: 物理画像の再オープン経路も親フォルダを確認した後に非同期 scan を commit し、対象が無ければ後で失敗する
  ([app.rs](../src/app.rs) の passive reopen / 物理 fallback)。§1.267 で追加したコレクション経路も同じ形で、**退行ではない**。
- 直し方の方向 (レビュー提案): 候補の再オープンが画像の準備完了を確かめるまで snapshot と表示を保持し、失敗したら候補を捨てて
  parked 状態に戻す。**両方の再オープン経路に同じ所有規則を適用**する。detached の lifecycle に触れるので、リワーク規則
  (実装前レビュー・構造修正の合意・§11 記録) に従う。
- 規模 / 優先度: 中 / P3 (外部で削除されたときだけの端のケース)。

### 1.266 起動直後、類似索引の点検中は新しく作るサムネイルが表示直前で止まる — 原因特定済み (2026-09-23)

- 出どころ: v4.0.0 公開前の実機確認。利用者が「新しい v4.0.0 の初回起動でコレクションを開いたら、
  6 件しかないのにサムネイルが出るまで数秒以上待たされた」と報告 (D:/E: は索引作り直しでアクティブ時間 100%)。
  もう一度起動したらすぐ出た、とも報告。
- **ログから分かったこと** (公開担当が同セッションの `mimageviewer.log` / `perf_events.jsonl` を解析、
  原因箇所は GPT-6 Sol の読み取り専用調査):
  - コレクションの一覧自体はクリックから 82ms で揃った。6 件中 3 件は 0.5 秒以内に表示。
  - 残り 3 件 (H: の PNG 2 件、D: の ZIP 1 件、別々のワーカー) と前フォルダの残りジョブ 1 件が、
    **26.039〜26.044 秒に一斉に完了**した。実際の decode は各 88〜158ms。`visible_thumb_all_ready` は 14,987ms。
  - 同じ時刻の直前 26.032 秒に、起動時の類似索引の点検 (`similar reconcile ... kind=full reason=initial`) が
    `inventory_loaded` に達している (4.332 秒開始、21.7 秒)。
- **原因 (コード)**: サムネイル生成は表示結果を返す前に `offer_thumbnail_raster`
  ([thumb_loader.rs](../src/thumb_loader.rs)) から類似索引の `put_prefill_if`
  ([similar_db.rs](../src/similar_db.rs)) を呼び、`SimilarDb.conn` の Mutex を待つ。一方、点検の
  `load_full_reconcile_inventory` は同じ Mutex を**保持したまま**全 container / item 行 (今回 約 467 万行) を読む。
  前面のサムネイルが背面の長い DB 排他に従属する**優先度逆転**。取消トークンもこの待ちに届かない。
- **既存の不具合で、v4.0.0 の退行ではない**。prefill の呼び出しと同じ Mutex は v3.9.1 にもある。
  コレクション固有でもなく、起動直後にキャッシュの無いサムネイルを作れば通常フォルダでも起きる。
  コレクションのサムネイルは毎回生成扱いなので当たりやすい。
- 点検の inventory 読み込みは、ふだんの起動では 3.6〜4.1 秒 (直前 2 セッションのログ)。今回の 21.7 秒は
  初回起動の索引作り直しと重なった影響と見ているが、**Mutex の取得・解放時刻は計装が無く未計測**。
- 直し方の方向: (1) サムネイル側は類似索引 DB を待たない (prefill は背面の owner へ渡す、または取れなければ
  諦める best-effort にする)、(2) 点検の長い読み込みが接続を占有し続けない (読み取り専用接続や分割読み込み)。
  着手時は先に Mutex の保持時間を perf 計装で測る。
- 利用者判断 (2026-09-23): 重大ではない。一時的な負荷の影響として**優先度は低め**、他の要望を先に実装する。
- 規模 / 優先度: 中 / P3。

### 1.246 mIV Remote の ZIP 一覧が本体と違う並べ方をしていて、読書位置がずれる疑い — 未確認 (2026-09-15)

- 出典: §1.242 の影響調査中に**コードを読んで見つけた疑い**。実行して確かめてはいない (観測者なし)。
- 構造 (コードから):
  - 本体は ZIP の階層を `materialize_level(.., BOOK_READING_PAGE_ORDER)` で作った後、一覧の行配置設定に
    従って `arrange_grid_items` で並べ直す (しおりの解決も同じ、`src/book_bookmarks.rs:1554-1556`)。
    `arrange_grid_items` は「設定された 4 行のカテゴリ割り当てで items を並べ直す」(`src/grid_item.rs:621`)。
  - mIV Remote の `enumerate_zip` (`src/remote_ipc/container.rs:4605`) は `materialize_level` の結果を
    **並べ直さずに**そのまま一覧にする。同じファイルの `enumerate_zip_page_context` (`container.rs:3487`) は
    `arrange_grid_items` を呼んでいるので、Remote の中でも経路によって並べ方が違う。
  - 読書位置 `book_resume.db` は本体の `items` の番号で保存され、Remote はその番号を**自分の並び**に当てて
    解決する (`resolve_resume_page`、`container.rs:4488`)。
  - したがって、**フォルダと画像が混ざる階層**で `materialize_level` の出力順と行配置設定の順が違うと、
    Remote の一覧順・読書位置の再開ページが本体とずれる可能性がある。画像だけの階層では差が出ない想定。
- 確認方法: ルートにサブフォルダと画像が混在する ZIP を用意する。環境設定の一覧の行配置を既定から変えた場合と
  既定のままの場合で、本体で途中まで読んで閉じ、Remote で同じ ZIP を開いたときの一覧順と再開ページを比べる。
  あわせて `materialize_level` の出力順 (フォルダが先か) をテストで固定する。
- 直し方の方向 (確認できたら): 本の階層の一覧を作る処理を本体・しおり・Remote で 1 つにする
  (§1.242 の下準備と同じ作業。先にこちらだけ単独で直してもよい)。
- 規模 / 優先度: Small-Medium / P3 (混在階層かつ行配置の組み合わせ次第)。

### 2.2 サムネイルバッジのレーン配置共通化

- 背景 / 現象:
  1. ZIP / PDF / RAR 等の形式バッジだけを従来比 70% に縮小したため、従来サイズを
     維持している緑色のフォルダ名バッジが相対的に大きく見える。フォルダ名は可変長で
     セル幅の 80% まで使うため、面積差も目立つ。
  2. ブックマーク一覧では、通常セルの左上バッジ列 (編集状態 / pin / タグ) と
     ブックマーク時刻を別々に同じ左上座標から描画している。後から描く時刻がタグの
     先頭を覆い、見た目では隠れた領域がタグのクリック判定として残る可能性もある。
  3. 動画の `UP` バッジも左上を独自使用しており、タグや編集状態バッジと同じ衝突を
     起こし得る。右上のチェック / スタック枚数、左下のコンテナ形式 / フォルダ名 /
     評価、右下の絞り込み件数も、現在は個別の座標計算または相互の高さ推定で配置している。
- 原則:
  - 共通化の単位は「全バッジを同じ見た目で描く巨大関数」ではなく、セル四隅の使用領域を
    割り当てる純粋なレイアウトとする。形式、フォルダ名、時刻、評価など意味の異なる
    バッジは、共通の計測 / padding / 配置部品を使いつつ個別スタイルを維持する。
  - 中央の再生・代替・切り取り・集約マークの描画は個別に維持し、§1.677の種類iconがONなら
    共通の`fit_content_marker`へ確定済み予約を渡して描画前に回避する。実描画targetをhit領域にも使う。
- 実装案:
  1. セルの `inner` と表示対象を受け、`TopLeft` / `TopRight` / `BottomLeft` /
     `BottomRight` の各レーンに実測済み `BadgePlacement` (矩形、文字 / style、優先度) を返す
     `ThumbnailOverlayLayout` 相当の純粋なレイアウト層を設ける。
  2. **v2.9.1 完了**: 第1段階は左上を移行し、ブックマーク時刻 → 編集状態 / pin → タグの順に幅を予約する。
     `UP` も同じレーンへ入れ、残り幅が不足する場合だけタグを実測で省略または非表示にする。
     描画と hover / click 判定は同じ `BadgePlacement` の矩形を使い、再計算をなくす。
  3. **v2.9.1 完了**: 第2段階は左下を移行し、フォルダ名 / ZIP / PDF / 変換アーカイブ、評価、ファイル名
     プレートの予約幅・縦積みを同じレイアウト結果から決める。フォルダ名バッジは形式
     バッジと機械的に同じ 70% へ揃えず、長い名前の可読性を残したコンパクトな専用
     スタイルをスナップショット比較で決める。
  4. **現行実装**: 右上check/stack、右下filter件数・動画長さも同じ純layoutで予約する。
     §1.256で下端meter帯 + gapを追加し、右下のcell基準にも予約を反映した。
  5. **§1.677 現行実装**: 既定ONの種類iconを最初にセル枠左上(4,4)ptへ24pt固定で予約する。
     図形20pt・配色Aは利用者採択済み。カテゴリ順と同じ4分類の色を使い、その他は無彩色。
     上段・中央bookmark title・下段・右のbadgeはslotを避け、狭幅では補助要素が縮小／省略する。
     最小32ptでも種類slotは動かさず、checkは残幅へ縮小する。OFFでは予約も外し従来配置を保つ。
     既存コンテンツmarkも同じ予約を避け、名前・形式・評価・meter・hit領域との非交差を回帰で保持する。
- v2.9.1 実装記録 (2026-07-31):
  - `src/thumb_overlay_layout.rs` に painter 非依存の純粋レイアウトを新設。セルごとに 1 回だけ
    構築した左上 / 左下の配置結果を、通常描画、タグ hit-test、`UP`、ブックマーク時刻へ渡す。
  - 左下は形式 / フォルダ名とファイル名プレートの実測矩形を下段へ置き、その行の上へ評価を
    4px gap で積む。旧 `lower_left_container_badge_height` の高さ推定は撤去した。
  - フォルダ名は旧フォントの 85%、8.5pt 下限・13.5pt 上限、横 padding 0.30em・縦
    padding 0.12em の専用 style とした。長い CJK 名の可読性を残しつつ、70% 形式バッジとの
    面積差を抑える値を snapshot で確認した。
  - 純関数 unit test 5 件と、フォルダ / ZIP / PDF / RAR、ブックマーク時刻 + タグの snapshot を
    追加・更新して目視確認済み。当時未着手だった右上 / 右下も現在は同じlayoutが所有する。
  - 左下の item 種別 → コンテナバッジ / ファイル名プレートの対応は `bottom_left_content`
    として painter 非依存に切り出した。旧 `cell_has_lower_left_container_badge` の
    unit test 4 件 (フォルダは Loaded まではファイル名、アーカイブは常に形式バッジ) を
    同じ規則の検証として移設してある。ここは「フォルダ名と ★ が重なる」報告の退行ガード。
- **第3段階と一緒に片付ける残件 (v2.9.1 では未対応)**: 左上レーンは cursor を右へ送るだけで、
  **セル幅でクランプしていない**。時刻 + `UP` + 編集バッジ 6 個が同時に立つ狭いセルでは
  レーンが右へはみ出す (タグだけは実測で省略される)。第2段階以前からある挙動だが、
  時刻を同じレーンへ入れたぶん到達しやすくなった。直すには「溢れたときどのバッジを落とすか」の
  方針が要るので、右上 / 右下を同じ所有境界へ移す第3段階と合わせて決める。
- 完了条件 / 回帰テスト:
  - ブックマーク時刻と `#` から始まるタグが重ならず、表示矩形とクリック矩形が一致する。
  - `UP` + 編集状態 / pin + タグ、狭いセル、長い CJK タグでもバッジ同士が重ならない。
  - 長いフォルダ名 + 評価、ZIP / PDF / RAR + ファイル名 + 評価で重なりやセル外描画がない。
  - レイアウト純関数で矩形の非交差・優先順位・狭幅時の省略を unit test し、代表的な
    フォルダ / 形式バッジとブックマーク時刻 + タグを `docs/ui-snapshot-policy.md` に従う
    snapshot で確認する。
- 規模 / 優先度: Medium / P2 candidate。現在の重なりだけを座標ずらしで直す症状パッチは
  入れず、まず左上レーンの単一所有化から着手する。

### 2.7 RAR の header 全走査が、一覧判定とサムネイル生成で 2 回走る

- 出典: v3.1.2 で入れた RAR 判定の逐次公開 (旧 §2.3) の caller 監査 (2026-08-19)。その brief の
  §1.4 として着手したが、範囲を超えると判断して停止条件どおり切り出した。**v3.1.2 で閉じたのは
  「全件判定を待つ表示遅延」であって、判定そのものの重複ではない。**
- 機構: フォルダ一覧の eligibility 判定が `inspect_for_direct_read_cancelable` で RAR の
  header を全走査した後、**書庫を開くときの `zip-enumerate` worker** が
  `enumerate_image_entries_detailed` で**同じ RAR の header をもう一度全部**列挙する。
  30,000 entry 級の RAR が多いフォルダでは、この 2 回目がそのまま体感時間に乗る。
- **訂正 (2026-09-04)**: 元の記述は 2 回目の主体を thumbnail worker としていたが、**現在の
  thumbnail 経路は全走査していない** — `zip_loader::read_first_image_bytes` →
  `rar_loader::read_first_image_bytes` で最初の画像エントリを見つけた時点で打ち切る。
  同じ header を 2 回読む事実は残るが、2 回目は open 側。着手時はここを見に行くこと。
- なぜ今回入れなかったか: 1 回へ統合するには `RarInspection` が entry / 代表情報を保持し、
  thumbnail と open 双方の列挙契約を変える必要がある。逐次公開とは独立した変更で、
  同じ commit に混ぜると切り分けられなくなる。
- 直す方向:
  - `rar_loader` の判定結果が、そのフォルダ generation の間だけ代表画像選択に必要な情報も
    持つようにする。`DECISION_CACHE_CAPACITY` (32、full inspection 保持) を単に増やす修正には
    しない。メモリが増えるだけで、判定回数は減らない。
  - 統合後は **同一 RAR の header 判定回数を計装または test double で 1 回に固定する**
    (逐次公開側の完了条件として書かれていた項目をここへ引き継ぐ)。
- 計測の起点: `C:\tmp\miv-rar-thumbnail-test-100` (30,000 entry の RAR を 30 個複製)。
  v3.1.2 時点の実測は visible 12 件が 0.801〜0.860 秒、候補 #130 が 4.021 秒
  (worker 累積 3,257.5ms)。2 回目の走査を消せばここがさらに下がるはず。
- 規模 / 優先度: 中 / P2。表示は既に出るようになったので体感の急所ではないが、
  同じ I/O を 2 回やっている事実は残っている。

### 2.10 グリッド以外の egui ダブルクリック消費箇所に場所条件が無い

- 出典: v3.1.2 のダブルクリック対応の追補として行った `Response::double_clicked()` 全箇所棚卸し
  (2026-08-19)。egui 0.33.3 は
  前回クリック位置を持たないため、同じ context 内の離れた widget / 領域のクリックも時間内なら
  ダブルクリックとして各 consumer へ届き得る。
- 今回は利用者報告のあったグリッドセルだけを修正し、本項の consumer は変更しない。現存する
  8 分岐は、詳細表示の列幅 best-fit、360° navigator の視点移動、通常 navigator の zoom 中心移動、
  分析表示の zoom reset、通常 fullscreen の transform reset、360° canvas の視点 reset、native
  presenter egui overlay の音量 reset と再生速度 reset。
- native HWND が `WM_*BUTTONDBLCLK` から作る `double_click` は Windows 自身の時間・距離判定を
  通るため本項の対象外。着手時は一律のピクセル閾値を足さず、各 consumer の意味単位 (同じ
  handle / navigator / canvas / slider など) と、別 widget クリックで pair を切る owner を決める。
- 優先度: P2。latent 誤操作の棚卸し項目で、実害報告が出た consumer から個別に再現確認する。

### 2.14 PDF のフルスクリーンが PDFium 経路を 2 本持っている

- 出典: 2026-08-20、ワーカー起動失敗の調査 (フェーズ 1) で判明。
- **機構**: 同じフルスクリーン表示なのに、初回ページと再レンダリングで別の PDFium を使う。

  | | 初回ページ | 再レンダリング |
  | --- | --- | --- |
  | 入口 | `render_page_for_display` ([app.rs:50276](../src/app.rs:50276)) | `render_page_async` ([pdf_loader.rs:3502](../src/pdf_loader.rs:3502)) |
  | 実行場所 | ワーカープロセス 5 個 | **メインプロセス内の 1 スレッド** |
  | Critical 予約 | 効く | 効かない |
  | レーン分割・昇格 | 効く | 効かない |
  | context epoch の間引き | 効く | 効かない |

  再レンダリングはズームだけでなく、`ensure_pdf_display_resolution` による表示解像度合わせ
  (現ページ + 見開き相方、[ui_fullscreen.rs:13561](../src/ui_fullscreen.rs:13561)) も通る。
  つまり**通常の PDF 閲覧が日常的にこの経路を使う**。
- **`render_page_async` はフォールバックではない**。`worker_count` を見ずに常に
  `get_worker()` を使う専用経路で、呼び出し元は [app.rs:50765](../src/app.rs:50765) の 1 つだけ。
  ワーカー起動失敗の対応 ([briefs/pdf-worker-startup-failure.md](briefs/pdf-worker-startup-failure.md))
  では**意図的に残した**。
- 移すかどうかの論点 (2026-08-20 に整理):

  **ズーム連打では並列化は効かない。** 新しいズーム要求は前の要求をキャンセルする
  (`fs_pending.remove(&idx)` → `cancel.store(true)`、[app.rs:50710](../src/app.rs:50710) 付近) ので
  キューに積み上がらず、無駄になるのは実行中の 1 件だけ。その実行中の PDFium レンダリングは
  **プールでも中断できない** (`CancelWaitPolicy` は結果の扱いであって PDFium を止める話ではない)。
  要求は互いに上書きするので、並列に走らせても欲しいのは最新の 1 件だけ。

  **効く可能性があるのは 2 ケース:**
  1. **AI 先読みのレンダリング中にズームしたとき。** in-process は `priority_rx` を先に drain
     するが、それはキューの順序を変えるだけで、**既に走っている非 priority の先読みが
     終わるまで待つ** (実測で 1.5 秒級)。プールなら先読み = Normal、ズーム = Critical で、
     予約により最低 1 ワーカーが空いているので即座に始まる。
  2. **見開きの左右ページ。** 2 ページとも必要な独立した処理なのに今は 1 スレッドで直列。
     Critical は lane cap の対象外なので、プールなら同時に走れる。

  **払うコスト: ビットマップの IPC 転送。** ワーカーの応答は**無圧縮の生 RGBA**
  ([pdf_loader.rs:1219](../src/pdf_loader.rs:1219))。ズーム再レンダリングは長辺 8192px まで
  行くので、A4 比なら 8192 × 5794 × 4 ≒ **190 MB をパイプに流す**。in-process は mpsc で
  ポインタを渡すだけ。プールが `serialize_us` / `write_us` / `wire_bytes`
  ([pdf_loader.rs:494](../src/pdf_loader.rs:494)) を計測しているのは、このコストが効くから
  (初回ページも 4K ビューポートで約 33 MB 払っている)。

  | | 得るもの | 払うもの |
  | --- | --- | --- |
  | プールへ移す | 先読み実行中の待ち解消、見開きの並列化 | ズーム解像度で最大 190 MB の直列化 + パイプ転送 |

- **有力な第 3 案: in-process にいる 2 つを分ける** (2026-08-20 追記)。
  `render_page_async` を使っているのは性質が正反対の 2 つで、まとめて扱う理由が無い。

  | 用途 | 呼び出し元 | 性質 |
  | --- | --- | --- |
  | ズーム / 表示解像度合わせ | `request_pdf_rerender(.., true)` ([ui_fullscreen.rs:6960](../src/ui_fullscreen.rs:6960)) | **利用者操作に同期。低遅延が要る。最大 8192px と巨大** |
  | AI 先読み用の native 再レンダ | `prefetch_final_ai` → `request_pdf_rerender(idx, 1.0, false)` ([app.rs:52845](../src/app.rs:52845)) | **完全にバックグラウンド。遅延は問題にならない** |

  なお**通常のページ先読みは既にプール側**なので競合しない
  (`ensure_fs_page_load` → `start_fs_load` → `render_page_for_display`、
  [app.rs:56551](../src/app.rs:56551))。in-process にいるのは上の 2 つだけ。

  **AI 用 native 再レンダだけをプールへ移す**と:
  - ズームは in-process のまま = レスポンス劣化の懸念が無い
  - in-process スレッドがズーム専用になり、**先読みに塞がれなくなる** (= 上の「効く 2 ケース」の
    ①がプール移行なしで解消する)
  - IPC 転送コストは AI 側が払うが、そちらは元々バックグラウンド
  - 見開き並列 (②) は解決しない

  **①が主因だと実測で分かったら、この案を先に検討する。**

- **測るもの** (上の表がそのまま測定項目になる):
  1. **先読み実行中のズーム要求の待ち時間** — in-process (先読み完了まで待つ) vs
     プール (予約ワーカーで即開始)。
  2. **ズーム解像度での IPC 転送コスト** — 既存の `WorkerRenderMetrics` がそのまま使える。
     長辺 2048 / 4096 / 8192 で `serialize_us` + `write_us` を取る。
  3. **見開き 2 ページの完了までの時間** — 直列 vs 並列。

  1 と 3 の得が 2 の損を上回るかで決める。§2.13 の計装と同時に入れると安い。
- 規模 / 優先度: 中 / P3 (現状で壊れてはいない。実測して有意差が出たときに動かす)。

### 2.19 バックグラウンドインデクサの残り時間が「まだ出せない」と「壊れている」を区別できない — 利用者報告

- 出典: 2026-08-23。お気に入り編集ダイアログの「🔄 バックグラウンドインデクサ」に残り時間が出ておらず、
  機能を消したのか不具合かという問い合わせ。しばらく待つと `[残り 02:12 (215件/秒)]` が出た
  (= スキャンから取込フェーズへ進んだ)。**現行仕様どおりの挙動で、退行ではない。**
- 機構: 残り時間は「残件数 ÷ 直近レート」で出しているので、**全体件数 N が確定しているフェーズ**でしか
  計算できない。

  | フェーズ | 呼び出し | 残り時間 |
  | --- | --- | --- |
  | 削除 (n/N) / 取込 (n/N) | `set_msg_and_count` ([ingest_worker.rs:218](../src/ingest_worker.rs:218), [:253](../src/ingest_worker.rs:253), [name_bulk_indexer.rs:150](../src/name_bulk_indexer.rs:150)) | 出る |
  | スキャン: `<dir>` (n 件) | `set` ([search_walker.rs:246](../src/search_walker.rs:246)) | 出ない |
  | 取込待ち (writer 使用中) | `set` ([indexer_supervisor.rs:534](../src/indexer_supervisor.rs:534)) | 出ない |
  | 名前索引の更新 / 更新スキャン | `set` ([name_index_supervisor.rs:386](../src/name_index_supervisor.rs:386), [:673](../src/name_index_supervisor.rs:673)) | 出ない |

  counted フェーズに入った直後もサンプル 2 点かつ件数が進むまでは `remaining_secs=None`、
  取込完了時は `clear_count()` で消える ([indexer_progress.rs](../src/indexer_progress.rs))。
- 問題: 「まだ計算できない」「そもそも総数の概念がない」「壊れている」が**すべて同じ無表示**で、
  利用者から区別できない。大きいフォルダ / HDD・NAS / 操作中で ActivityGate が walk を止めている
  条件ではスキャンが数分続き、その間ずっと空欄のままになる。
- 直す方向: 空欄をやめ、フェーズに応じた理由を出す (例: スキャン中 = `[件数集計中…]`、
  counted 直後 = `[残り 計測中…]`、差分更新 = 表示しない)。
  - **理由は型で持たせる。** 現状 UI は `eta: Option<EtaSnapshot>` の有無しか見ておらず、None の理由
    (カウント未設定 / サンプル不足) を区別できない。`ProgressReporter` 側に理由を持たせ、UI はそれを
    表示するだけにする。**メッセージ文字列の前方一致で "スキャン:" を判定するのはやらない**
    (文言を変えた瞬間に静かに壊れる)。
  - `aggregate_total_eta` ([favorites_editor.rs:938](../src/ui_dialogs/favorites_editor.rs:938)) は
    「残り = max(各 remaining)、速度 = Σ(各 rate)」で集約している。理由付き None が混ざったときの
    集約規則 (1 つでも計測中なら全体も計測中扱いにするか) を決める。
  - タイトルバー側の ETA 表示 ([app.rs:10296](../src/app.rs:10296) のキャッシュ経由) も同じ扱いに揃える。
- 規模 / 優先度: 小 (表示のみ。索引の動作自体は変えない) / P3。

### 2.20 別ウィンドウで動画が切り替わると、静止画ウィンドウの画像が縦横比の狂った状態で固着する — 利用者報告

> ⚠ detached viewer リワーク中の領域。**症状パッチを入れない** (CLAUDE.md 凍結ルール)。
> 分類は **BA-7** (bundle 外の App-global 状態が別 context から汚染される)。
> findings-12 D3 (book open が main context 経由で `auto_aspect` を汚し、メイングリッドが
> アスペクトリフローした) と**同型**。

- 出典: 2026-08-23。静止画をフルスクリーンで見ている最中に、別ウィンドウで動画が切り替わった
  タイミングで、静止画が**圧縮されて縦横比の狂った状態**で表示された。**画像を開き直すと復帰**
  (= 1 フレームのちらつきではなく、再解決まで残る状態)。
- ログで確認できた事実 (`mimageviewer.log`、セッション経過 6284〜6296s):
  - 独立した 2 つの viewer session が同時に開いていた。
    session 31 = 静止画 (`<生成画像のフォルダ>\...`、items_gen=24 / 300 件、表示中 idx=96 =
    `<生成画像>.png` **896x1152**)、session 4 = 動画 (`<動画フォルダ>\...`、
    items_gen=6 / 171 件)。
  - **動画側の切り替えが App-global の `open_fullscreen` を通っている。**
    `[6285.031s] === open_fullscreen: idx=2 ===` は利用者が静止画側で操作した記録ではなく、
    動画ウィンドウの swap ([app.rs:44508](../src/app.rs:44508))。
    9 秒間に 6 回 (6284.9 / 6285.8 / 6290.7 / 6291.7 / 6292.3 / 6293.0) 発生している。
  - つまり静止画ウィンドウの描画中に、`fullscreen_idx` を含む App-global が動画ウィンドウの
    都合で書き換えられていた。
- **コード読みで確認できた構造** (この症状の原因と断定はしていない。候補の絞り込み):
  - `DisplayedImageTransform::resolve` は `full_image_rect = display_size * total_scale` の
    一様スケールなので、**この経路では縦横比は歪められない**
    ([displayed_image_transform.rs:167](../src/displayed_image_transform.rs:167))。
  - 歪みが表現できるのは `from_resolved_rect` だけ。呼び出し側が渡した矩形に対して
    `scale_x` / `scale_y` を別々に出し、**食い違っていても平均して受け入れる**
    ([displayed_image_transform.rs:183](../src/displayed_image_transform.rs:183))。
  - この穴は認識されていて、`resolve_fs_transform_in_layout_rect` が「レイアウト矩形は枠に
    すぎないので、実テクスチャから最終矩形を出し直す」ガードとして用意されている
    ([ui_fullscreen.rs:4094](../src/ui_fullscreen.rs:4094) の doc comment が
    "no caller can publish a non-uniform pixel scale" と明記)。
  - **単ページ ([ui_fullscreen.rs:24707](../src/ui_fullscreen.rs:24707)) と連結読み
    ([:29060](../src/ui_fullscreen.rs:29060)) はこのガードを通る。通っていない呼び出しが 2 つある**:

    | 場所 | 渡している矩形 | 由来 |
    | --- | --- | --- |
    | 見開き左右 ([:10381](../src/ui_fullscreen.rs:10381) / [:10397](../src/ui_fullscreen.rs:10397)) | `rects.left_rect` / `right_rect` | `spread_layout_geometry(left_size, right_size, ...)` = **ページ寸法**。`texture_size` には実テクスチャを渡すので、両者の比が食い違えば歪む |
    | detached の凍結スナップショット ([:10172](../src/ui_fullscreen.rs:10172)、`detached_continuous_frozen_pages_for_snapshot`) | `page.rect` | レイアウトが決めた矩形をそのまま渡している。直前に一様な `logical_scale` を計算しているのに、矩形側には反映していない |

  - 後者は **detached ウィンドウが凍結描画に落ちるときの経路**で、「別ウィンドウ側の操作で
    こちらが凍結スナップショットに切り替わる」という今回の状況と形が合う。**ただし利用者が
    単ページ / 見開き / 連結読みのどれで見ていたかはログに出ていない** (`spread` / `連結` の
    ログ出力が 1 件も無い) ので、経路は特定できていない。

- **上の 2 経路は塞がった (2026-09-04 に確認)。この節に残るのは Codex 追補の側だけ。**
  - 見開き左右も detached の凍結スナップショットも、いまは `resolve_fs_spread_page_transform`
    という 1 つの入口を通る。レイアウト矩形を `from_resolved_rect` へ直接渡さず、
    `fit_display_size_in_rect` で一様に letterbox してから `resolve_fs_transform_in_layout_rect`
    を呼ぶ (`e2987744c` / `76148e06a` = v3.4.0、`00680be94` = v3.5.0)。
  - **ただし `from_resolved_rect` 自体は今も非一様を無言で受け入れる。** `scale_x` と `scale_y`
    を別に出して平均するだけで、拒否もログもない。「次にやること」に書いた
    `|scale_x - scale_y|` の計装は未実施。**別の呼び出しが増えたときに同じことが起きる。**
  - **Codex 追補の placement 所有境界はそのまま**。最大化時の placement 更新は実測 `outer_rect`
    を捨てて seed placement に `maximized = true` を立てて書き戻し、passive 側は正規化矩形を
    現在の `full_rect` へ X/Y 独立に戻すだけで、`image_dims` からの contain / 一様 scale の
    再解決を通らない。
- **Codex 追補 (2026-08-23、ClaudeCode 分析との差分)**:
  - perf ログでは、静止画を開いた直後の `896x1152` final composite は
    `scale_x=scale_y=1.188666`、Lanczos も `1597x2054` で、画像データ・texture・通常の
    transform は縦横比を保っていた。6293.759s の開き直しも同じ cache の hit だけで直っており、
    cache 内容の破損ではない。
  - 時系列では、動画の実 source swap (6285.031s) より先に、ParkedLive 動画窓のクリック復帰が
    6283.984s に queue されている。この復帰入口は、現在の静止画を
    `park_and_close_current_active_detached_viewer_for_media_handoff` で passive snapshot にしてから
    動画 bundle を active にする ([app.rs:40136](../src/app.rs:40136) →
    [:40414](../src/app.rs:40414) → [:42678](../src/app.rs:42678))。したがって、利用者からは
    「動画切替時」に見えても、歪んだ表示矩形が作られる候補時点は source swap より約 1 秒前の
    **active still → passive snapshot handoff** である。
  - この legacy still park は `build_active_detached_image_window_snapshot(None)` を呼ぶ
    ([app.rs:42583](../src/app.rs:42583))。`ctx=None` なので `frozen_continuous_pages` は必ず空になり、
    passive 描画は mode にかかわらず `window.image_rect_norm` の単画像 fallback を使う
    ([app.rs:41752](../src/app.rs:41752)、[ui_fullscreen.rs:10641](../src/ui_fullscreen.rs:10641))。
    今回の経路については、ClaudeCode 分析が未確定としていた見開き / 連結の
    `from_resolved_rect` 候補より、この fallback の方が直接対応する。
  - 静止画 host は 6282.159s に `rect=(-11,-11 3862x2110)` で登録されており、Windows の最大化
    outer rect と整合する。一方、maximized の placement 更新は実測 client size ではなく
    restore 用 seed の `w/h` を runtime に保持する ([app.rs:43781](../src/app.rs:43781))。
    snapshot bake はその placement の `w/h` で画像矩形を fit して正規化する
    ([app.rs:41689](../src/app.rs:41689)、[ui_fullscreen.rs:10242](../src/ui_fullscreen.rs:10242)) が、
    passive draw は正規化矩形を現在の `full_rect` へ X/Y 独立で戻すだけで、保存済み
    `image_dims` による contain / 一様 scale の再解決を行わない。restore 窓と最大化 viewport の
    アスペクトが違えば、この最後の写像だけで texture が非一様に圧縮され得る。
  - したがって、App-global `open_fullscreen` の書換えは handoff の起動条件ではあるが、それ自体が
    passive 静止画の geometry を汚染した証拠はまだない。Codex の第一候補は **BA-7 の global
    state 汚染ではなく、maximized 時の restore placement と live viewport を混ぜた snapshot
    geometry ownership の不一致**。数値の最終確認には、既存案の `from_resolved_rect` 計装に加え、
    snapshot bake の `placement/maximized/image_rect_norm` と passive draw の
    `full_rect/復元後 image_rect/scale_x/scale_y` を同じ window/session id で記録する必要がある。
    `from_resolved_rect` は bake 前の一様な矩形だけを見て正常終了し、その後の
    `rect_from_normalized` で生じる歪みを捕捉できない可能性がある。
- **次にやること (直す前に)**: 無言で受け入れている所を鳴らす。
  `from_resolved_rect` で `|scale_x - scale_y|` が閾値を超えたら、`page_idx` / `texture_size` /
  渡された矩形 / session を添えてログに出す。加えて active still → passive snapshot では、bake
  時の `placement/maximized/image_rect_norm` と draw 時の `full_rect/image_rect/scale_x/scale_y` を
  同じ window/session id で記録する。**推測で直さない** — 上の候補のどれでもない可能性が残って
  いる。再現手順は「静止画ウィンドウを開いたまま、別ウィンドウで動画を数回切り替える」で、
  利用者側では再現している。
- **直す方向**: 特定できたら、`from_resolved_rect` の一様でない矩形を**受け入れずに拒否**するか、
  全呼び出しを `resolve_fs_transform_in_layout_rect` 経由に寄せる。ガードが既に存在して
  文書化までされているのに 2 経路が素通りしている状態を、分岐追加ではなく入口の一本化で閉じる。
- 規模 / 優先度: 中 / P2 (表示の破綻だが開き直せば復帰する。凍結領域なので構造修正が前提)。
- **2026-08-23 追記 — §1.115 と根が同じ。** 最大化された別ウィンドウが表示されている間、
  placement 更新が**毎フレーム走り、82/82 が中身の変わらない書き込み**であることを
  `MIV_DETACHED_WINDOW_DEBUG` のログで確認した。maximized 分岐が実測 rect を捨てて restore 用
  seed の w/h を書き戻すため ([app.rs:43782](../src/app.rs:43782))、最大化中の placement は
  実ジオメトリを表さない。**Codex がここで指摘した「bake は placement の w/h、draw は最大化
  viewport の `full_rect`」というズレの供給源がこれ。** 直し方は §1.115 の案 A
  (現在ジオメトリと restore ジオメトリを別に持つ) で、両方の入力が同時に正しくなる。
- 関連: §1.115 (**同じ根**。最大化中のちらつき)、
  [docs/detached-rework-plan.md](detached-rework-plan.md) §2 (憲法) / BA-7、
  findings-12 D3 (同型の App-global 汚染)。

## 3. 補正 / AI

### 3.3 ページ送り中の AI アップスケールを待たない / 打ち切る

- 出典: 元画像プレビュー中の見開き 1 ページずらし停止 (2026-08-17 修正済み) の実 perf log。
  停止中に AI upscale 1.3s × 3 回が
  逐次実行され、5.22s / 4.30s の停止時間の大半を占めた。
- その修正は「元画像を描く frame が加工済み source を readiness として待つ」不整合だけを直した。
  AI コストそのものは変更しておらず、元画像表示以外でも通過先 / stale target の推論待ちが起こり得る。
- 方針: ページ送りで表示 target から外れた AI upscale を待たず、context-owned producer の cancel / 打切りと
  着地点だけの再開を ownership・generation・完了回収まで含めて設計する。時間窓や `Awaiting` の強制解除、
  AI 結果の silent fallback では直さない。
- 規模 / 優先度: 中 / P2 performance。

## 4. 入力カスタマイズ / マウス / ゲームパッド

### 4.1 Shift / Alt + ホイールのカスタマイズ再設計

- 背景: v1.7.0 のリングショートカット / マウスボタン実装中に、Shift / Alt + ホイールのペアバインドを
  追加候補にしたが、実機確認で動画まわりの退行リスクが高いと判断した。
- 方針:
  - v1.7.0 では公開 UI / 入力経路から外し、通常ホイール、Ctrl+ホイール、中ボタンドラッグの既存挙動を維持する。
  - 将来再開する場合は、グリッド / 画像フルスクリーン / 動画フルスクリーンを別々に設計する。
  - native video overlay の consumed wheel、modifier 転送、動画タイルの Ctrl+ホイール、編集パネル / スクロールパネルとの
    優先順位を先に決める。
- 実装メモ: `ring_shortcuts.shift_wheel_pair` / `alt_wheel_pair` は互換読み込み用フィールドとして残すが、
  現行 UI / 入力経路からは参照しない。
- 補足: マスク編集モードで筆系ツールを選び、キャンバス上にカーソルがある場合だけの
  `Shift+ホイール` は筆半径変更の固定入力として別途実装する。一般の入力経路や上記互換フィールドへ
  接続せず、パネル上・筆以外・動画では消費しないため、本項の横断カスタマイズ再設計を再開したものではない。
- 規模 / リスク: Medium / 中。動画系の手動確認を含めて別タスクで扱う。

## 5. リリース前確認 / 依存更新

> 版ごとに実際に取った測定値 (perf smoke / idle health / bench / 依存確認) は
> [release-verification-records.md](release-verification-records.md) にある。ここには
> **手順そのものの未解決点**だけを置く。

### 5.0 次版の「重要な変更点」に載せるもの

[src/version_highlights.rs](../src/version_highlights.rs) の `TABLE` へ書く候補をここに貯める。
**既定の挙動が変わったもの**は `must_read` に入れる (更新後初回起動で自動表示される。
ここに載せないと利用者に伝わらない)。リリース手順 Phase 1 の 5.5 で `TABLE` へ書き写し、
**書いたらこの節から消す**。

| 変更 | 区分 | 入る版 |
| --- | --- | --- |
| (いまは候補なし) | | |

2026-09-17 整理: それまで載っていた 5 行 (右クリック最上位の切り取り / コピー、「非表示 N 件」の内訳、静止画シークバーの
サムネイル列とプレビュー、Ctrl+F の AI プロンプト検索の高速化、JPEG の二重読みの解消) は**すべて v3.6.0 で出荷済み**だったので消した。
v3.6.0 の `TABLE` はダイアログを短く保つため新機能 3 件に絞っており、残りは更新履歴だけに載せる判断だった。
**版をまたいで残った行を、後の版の `TABLE` へ書き写さないこと。**

### 5.13 マニュアルの右クリックメニュー画像を撮り直す

- 対象: `htdocs/mimageviewer/manual/images/tut-file-ops-1.webp`。
- §1.179 で右クリックメニューの先頭に「切り取り」「コピー」が入ったが、この画像は
  それ以前のメニューのまま。**alt テキストは現物に合わせて据え置いてある**ので、
  撮り直したら本文・alt の両方を新しいメニューに合わせて直す。
- 撮り方は [screenshot-howto.md](screenshot-howto.md)。実ファイルを右クリックした状態で撮る。
- 規模 / 優先度: 小 / リリース前。

### 5.1 ネイティブ依存

| 対象 | 現状 / 次の確認 | 注意点 |
| --- | --- | --- |
| VST3 SDK / bridge | C++ ソース変更がなければ再ビルド不要 | 更新時は商用プラグインで実機確認 |
| PDFium | v3.4.0 サイクルで `chromium/8035` へ更新済み (`vendor/pdfium/VERSION` が正) | 更新後は通常 / パスワード付き PDF の表示とページ数を実機確認 |
| FFmpeg | v3.4.0 サイクルで `n7.1.5-16-g9a4bb2c579` へ更新済み (**DLL の ProductVersion が正**。`vendor/ffmpeg/VERSION` はローリング名を掴んで腐る) | DLL・VERSION・LGPL 対応ソース・製品ページの FFmpeg 節を同じ commit に揃えて動画 / 音声を実機確認 |

### 5.2 Rust クレート

- 互換範囲の一括更新とは分け、次のメジャー更新 / rc 脱出は個別判断する:
  - `ort`
  - `pdfium-render`
  - `ffmpeg-the-third`
  - `image`
  - `zip`
  - `sevenz-rust2`
  - `delharc`
  - `unrar`
  - `turbojpeg`
- 更新後に確認するもの:
  - `scripts/test-full.ps1` (全体は nextest、doctest は別段)
  - 検索 bench 回帰
  - perf smoke
  - `scripts/check-vcrt-pe-dependencies.ps1` (全配布 PE の import と app-local VC runtime の gate。`build-dist.ps1` が必須実行する)

### 5.9 リリース手順: 配布ビルド前に core / remote の存在が要る

- 重複: §5.3 の 2 件目の P2 (クリーン環境での test-full) と同じ問題。着手するときはまとめて扱う (2026-10-21 整理で確認)。

- 出典: v3.0.0 リリース前確認 (2026-08-14)。`scripts/test-full.ps1` が
  **テストを 1 件も実行しないままビルドエラーで落ちた**。
- 原因: `--workspace` に launcher package が入り、その build.rs が内包対象の
  `target\release\mimageviewer-core.exe` と `mimageviewer-remote.exe` の存在を検査する。
  remote は v3.0.0 で増えたので、それ以前の成果物しか無い環境で初めて表面化した。
- `build-dist.ps1` は test-full を `cargo clean` の**前**に回すため、直前のビルドが
  残っている通常のリリース機では起きない。新しい clone や `cargo clean` 直後に起きる。
- 当座の回避と前提は CLAUDE.md「開発中のビルド・テスト選択」に記載済み。
- 直す方向: test-full が不足分を先に build するか、launcher を `--workspace` の
  テスト対象から外す (launcher 自身に unit test があるかを確認してから決める)。
- 規模 / 優先度: 小 / P3。

### 5.3 リリース / テストスクリプトの並行実行耐性とクリーン環境再現性

- 出典: v2.8.0 リリース前確認 (2026-07-26)。別セッションで
  `scripts/build-release.ps1` を実行中に通常並列の `scripts/test-full.ps1` を実行すると、
  `mimageviewer` のライブラリテストが assertion / panic を出さず `0xffffffff` で終了した。
  リリース処理の完了後、同じコミットを競合プロセスなしで再実行すると正式ゲートは
  `[test-full] PASS` で完走したため、製品テストの並列不具合ではなくリリースツール間の
  干渉と判定。v2.8.0 の出荷は止めず、次版でツールを堅牢化する。
- **P2: `build-release.ps1` の停止対象が広すぎる (v2.9.1 対応済み)**:
  - 原因はプロセス名の前方一致 `mimageviewer*`。Cargo のテストハーネスは
    `target\debug\deps\mimageviewer-<hash>.exe` で、**リポジトリ配下にあるため path 判定も
    通過**し、別セッションの `cargo test` ごと `Stop-Process -Force` していた。
  - 停止対象を `mimageviewer` / `mimageviewer-core` / `mimageviewer-vst3-host` /
    `mimageviewer-susie32` の完全名 allowlist に変更した。`build-portable.ps1` も同じ
    欠陥を持っていたので揃えた (`build-dev.ps1` は元から完全名指定で影響なし)。
  - path を読めないプロセス (昇格 / 保護) は従来どおり停止するが、allowlist を通った
    ものだけになったのでテストハーネスは対象外。
  - リポジトリ単位の test / release 相互排他ロックは**入れていない**。名前の取り違えが
    原因だったので、まず allowlist だけで様子を見る。再発したらロックを検討する。
- **P2: クリーン環境の正式テストゲートが release core に依存する**:
  - `scripts/test-full.ps1` の workspace test には launcher が含まれるが、launcher の
    build script は既存の `target\release\mimageviewer-core.exe` を要求する。このため
    release core がないクリーン checkout ではテストゲートを開始できず、既存成果物が
    ある開発環境でだけ成功する。
  - 対応案 = launcher のテストを正式ゲート内で別段に分けて必要な core を明示的に用意
    するか、launcher のテストビルドを埋め込み用 release core から分離する。
  - 完了条件 = `target\release\mimageviewer-core.exe` が存在しないクリーン環境から
    `scripts/test-full.ps1` が完走し、launcher のテストも省略されないこと。
- 規模 / 優先度: Small〜Medium / P2。いずれも製品 runtime の品質問題ではなく、
  同一 worktree で複数セッションを使うリリース運用とクリーン再現性の改善。

### 1.84 表示キャッシュに item-context 世代の刻印が無い (latent、ABA 危険)

- 出典: v3.0.0 出荷前の holdover 調査 (2026-08-14) で Codex が併せて指摘。
  **今回の不具合 (`docs/briefs/pdf-page-turn-and-stale-composite-plan.md`) の原因ではない**
  が、同じ調査で見つかった同型の穴。
- **5 項目のうち 3 つは済んでいる** (2026-08-14、`4ee159439` / `4c0779be6`、v3.0.0 で出荷)。
  `EditResultKey` は `item_id` と `items_generation` を持ち、`FinalCompositeKey` はそれを内包する。
  `current_edit_result_texture` は `idx` / `items_generation` / `item_id` の 3 条件で照合し、
  `current_final_composite_texture` は `edit_key_describes_current_page` を通る。
- **残っているのは 2 つ**。どちらも `idx` だけで引いており、item 文脈を持たない:
  - `current_comic_composite_texture` — `comic_cache.get(&idx)` の直引き。裏も
    `HashMap<usize, ComicCacheEntry>` のまま (`ItemsGenerationMap` ではない)
  - `conceal_cache` — `HashMap<usize, ConcealCacheEntry>`。`ConcealCacheEntry` が持つのは
    global な conceal 世代だけで、読み側も `idx` + その世代しか見ない
- **今は `close_fullscreen` が各キャッシュをクリアするので救われているだけ**
  (src/app.rs 49757)。軽量な items 差し替え経路がそのクリアを通らないと ABA になる。
- **意図された正しい形が同じファイルにある**: `ContinuousPageTransition` は
  `items_generation` を自分で持ち、`keep_set_evict` でも照合している (src/app.rs 6434)。
- 直すときの注意 (Codex): 「current 系 helper 3 つに条件を足す」では**不十分**。
  exact-key ヒットが src/app.rs 55292 / 55640 にもあるため、
  **key / read / insert のライフサイクル全体**に item 文脈を通す必要がある。
- 規模 / 優先度: 中 / P2。リリース直前に触る範囲ではない。

### 1.87 セッション最初の拡大で UI スレッドが 0.5 秒止まる (拡大パイプラインの初回作成)

- 既定の拡大縮小の初回は §1.776 案 A で軽くなった（コード上、未使用の枝の作成を除外。製品 release での効果は未計測）。くっきり拡大 (NIS)・アニメ拡大 (Anime4K) の初回の重さは残る (案 B、§1.776)。
- 重複: §1.279 (2026-09-25) と同じ現象 (最初の高画質縮小で UI スレッドが止まる)。着手するときは 2 つをまとめて扱う (2026-10-21 整理で確認)。

- 出典: v3.0.0 リリース前の perf smoke (2026-08-15)。
- 実測: `gpu/lanczos_regenerate` は同セッション 16 回のうち **1 回目だけ
  `encode_submit_cpu_ms=495.1`**。残り 15 回は 0.2〜7.8ms (中央値 0.5ms)。
  同フレームの `ui/fs_viewport_breakdown` は `central_ms=495.3` / `media_ms=495.2` で、
  495ms 全部がフルスクリーン中央の描画に乗っている。セッション中で 50ms を超えた
  UI スレッド作業はこの 1 件だけ。
- 読み: 初回だけという分布は wgpu の pipeline / shader を最初の 1 回で作っている形。
  利用者から見ると「その日はじめて画像を拡大表示した瞬間に 0.5 秒固まる」。
- **今回入った退行ではない**。既定の高品質拡大は v2.12.0 からで、warm-up の構造は
  そのとき入っている (§1.46)。v3.0.0 のブロッカーとしては扱わない。
- 直すなら: 起動後の暇なフレーム、または一覧描画の最初の 1 回で pipeline を先に作る。
  どのタイミングなら利用者の操作とぶつからないかは計測してから決める
  (起動直後に足すと今度は起動が遅くなる)。
- 規模 / 優先度: 小〜中 / P3。

### 1.94 音声モードの退出が期限切れで detach+attach+seek に落ち、音が途切れる

- 出典: 利用者報告 (2026-08-18)。メインウィンドウへ結合した状態で <kbd>F11</kbd> と <kbd>Z</kbd> を
  連打すると、切り替えのたびに**メインウィンドウのグリッドが一瞬見えるちらつき**と、
  **音の途切れ**が起きる。
- **同日 (2026-08-18) に入れた「別ウィンドウの動画再生中に外部アプリから戻ると Z だけ効かない」の
  修正が原因ではない**。その経路は `source=egui_key` で記録されるが、実ログ中に
  2 回しか無く (別ウィンドウでの成功例)、後述のタイムアウト 7 件のいずれとも時刻が重ならない。
  失敗時の enter はすべて既存の `source=native_key`。ちらつき自体はリリース版 v3.1.1
  (本修正を含まないプロセス) でも観測されている。
- **実測した機構** (1 セッションで 7 回発生、`mimageviewer.log`):

  ```
  180.776 exit: placement changed, re-placing via SwitchPlacement
  180.877 exit ignored reason=exit_pending  deadline_remaining_ms=1099
  181.409 exit ignored reason=exit_pending  deadline_remaining_ms=567
  181.986 exit timed out; falling back to detach+attach+seek
  181.986 fallback exit: re-attached presenter, seek=32.298
  ```

  placement 切替を伴う退出が **`VideoAudioExitPending.deadline` 内に完了せず**、
  detach → attach → **seek** のフォールバックへ落ちる。この seek が**音の途切れ**、presenter の
  付け直しが**ちらつき**。連打すると毎回この経路に入る。
- **構造上の問題**: 退出の完了判定に**時間窓 (`deadline`) を使っている**。憲法 §2 規則 5
  「races を時間窓で吸収しない」に当たる。本来は placement 切替の完了イベントで確定すべきところを
  経過時間で見切っているため、切替が遅い状況では必ずフォールバックする。
- **直す方向**: deadline を伸ばさない。`SwitchPlacement` の完了 (または presenter の再配置完了) を
  typed なイベントとして受け、それで退出を確定させる。フォールバックは「イベントが来ない」ことが
  確定した場合の最後の手段に落とす。着手前に、退出の producer / consumer と
  open / switch / close / cancel / error の各 lifecycle を列挙すること。
- detached / native video のリワーク凍結領域。症状パッチを入れず、原因に対応付けてから直す。
  着手時は [detached-rework-plan.md](detached-rework-plan.md) §2 を読み、
  ClaudeCode / Codex 双方で「症状パッチではない」ことの合意を取る。
- 再現手順: メインウィンドウのフルスクリーンで動画再生 → <kbd>F11</kbd> と <kbd>Z</kbd> を連打。
  判定はログの `timed out; falling back to detach+attach+seek` の有無で機械的にできる。
- 規模 / 優先度: 中 / P2 (音が途切れるので体感は悪いが、連打しない通常操作では出ない)。

### 1.295 環境設定 OK 後の通常フォルダ再読込が UI スレッドで走査する

- §1.317 の取り込みで `show_hidden_files` 等を変更した後の OK も同期再読込を引き継ぐ。ファイル転送の worker 化とは別問題で、今回未修正 (2026-10-04、利用者承認済み)。
- 観測者: 独立レビュー (2026-09-27、EPUB 設定 D13 のレビュー)。
- RAR / 7z / LZH と EPUB の処理設定を変更して OK すると、共通経路
  `src/ui_dialogs/preferences.rs:2640` → `src/app.rs:21352` → `src/app.rs:22959` が
  事前走査なしで `scan_directory_with_settings` を UI スレッドから呼ぶ。大量のファイルや
  ネットワークフォルダでは OK 後に画面が止まり得る。D13 固有ではない既存の経路。
- 対応時は両設定に共通の再読込を worker へ移し、結果の世代・取消と表示中フォルダの
  所有権を維持する。

## 6. 着手時に読み直す関連ドキュメント

| 領域 | ドキュメント |
| --- | --- |
| UI 同期 I/O / worker 化 | `docs/ui-responsiveness.md`, `docs/async-architecture.md` |
| サブフォルダ展開 / フラット仮想ビュー | `docs/subfolder-expansion-view-plan.md`, `docs/ui-responsiveness.md`, `docs/async-architecture.md`, `docs/details-view-and-filter-plan.md`, `docs/virtual-folders.md` |
| ZIP / PDF / 変換アーカイブ | `docs/virtual-folders.md`, `docs/shell-file-operations-context-menu-plan.md` |
| フォルダ移動 / Ctrl+↑↓ | `docs/fullscreen-navigation-consistency.md`, `docs/keymap-spec.md` |
| 入力カスタマイズ / マウス / ゲームパッド | `docs/keymap-spec.md`, `docs/key-customization-impl-plan.md`, `docs/ring-shortcut-plan.md`, `docs/operation-customize-share-plan.md` |
| フルスクリーン / F12 別ウィンドウ / 連結読み | `docs/display-pipeline.md`, `docs/detached-viewer-implementation-plan.md`, `docs/fullscreen-navigation-consistency.md` |
| 表示 / AI / 補正 | `docs/display-pipeline.md`, `docs/preset-and-adjustment.md` |
| 詳細表示 / スマートフィルタ | `docs/details-view-and-filter-plan.md`, `CLAUDE.md` の UI / スクロール節 |
| タグ / フルスクリーン右パネル / 動画 overlay | `docs/tag-catalog-redesign-plan.md`, `docs/display-pipeline.md`, `docs/video-architecture.md`, `docs/detached-viewer-implementation-plan.md` |
| リリース / 依存更新 | `CLAUDE.md` のリリース手順、各 native 依存管理節 |
