# 全画面からメイン専用ダイアログを開くと全画面の裏に隠れる (§1.1129)・タスク一覧がメニューから出ない (§1.1130)

2026-12-17。設計担当 ClaudeCode Opus 5.5。実行時の挙動についての記述は、出どころを書いたものを除き
コードの読みで、実機では未確認。

## 1. §1.1129 の原因

報告 (5ch >>184、報告者の観察): 画像の全画面で左のパネルの「モデル管理」を押すと、右クリックで
全画面を閉じられなくなる。右上の × では閉じられ、環境設定は裏で開いている。

コードで追った経路:

1. 補正パネルの「モデルを管理…」(`src/ui_adjustment_panel.rs` の `model_management_requested`) と
   白黒漫画モデルの「アドオン一覧を開く」(`manga_engine_preferences_requested`、`src/ui_mangajanai.rs`) は `open_preferences_page` →
   `open_preferences_request` を呼び、`show_preferences = true` にする。
2. 環境設定はメインの窓 (ROOT) の `render_main_settings_dialogs` でだけ描く
   (`src/app/update_phases.rs`)。専用の全画面 viewport が出ている間は ROOT の窓の裏に描かれる。
   動画の全画面と埋め込み全画面ではメインの update が描画の前に戻るので、まったく描かれない。
3. `show_preferences` は共通モーダルの表 (`modal_dialog_block_reason_filtered` の `"preferences"`) に
   載っているので、全画面の入力 (`any_modal_dialog_open_for_fullscreen_keys` →
   `ui_fullscreen.rs` の `modal_input_blocked`) が止まる。右クリックで閉じる経路もここで止まる。
   右上の × は止まらない。

壊れている不変条件は、コード自身が `grid_open_from_click_allowed` (src/app.rs) に書いている
「全画面はメインの窓の代わりに描かれるので、開いたままのダイアログは見えず閉じられないまま、
すべてのキーを握り続ける」。今回は逆向き (全画面の上からメイン専用ダイアログを開く) で同じ状態になる。
**描く面が見えない間も、入力を止める述語だけが立つ** のが原因。

同じ形の入口の棚卸し (Explore エージェントのコード読み、2026-12-17)。全画面の上から開ける
メイン専用ダイアログは、ほとんどが既に **先に全画面を閉じてから開く** 形にそろっている:

| 入口 | 現在の扱い |
| --- | --- |
| 全画面の右クリック「外部ツールの設定」(環境設定) | 全画面を閉じる (`context_menu.rs::native_menu_command_closes_fullscreen`、コメント「環境設定はメインウィンドウ側に出る」) |
| ゲームパッドのリングの保存グループ操作 (お気に入り編集・本・コレクション) | 全画面を閉じる |
| 付箋サービスからの管理・設定 (`ref_board.rs::poll_ref_board_main_request_with_visibility`) | 全画面を閉じる (`close_fullscreen_to_completion`) |
| 情報パネルのタグのリンク (`open_tag_view_for_tag`) | 全画面を閉じる |
| 深度・AI 着色・白黒漫画の取得、編集用追加パック、VST3、`?` など | 全画面の viewport に描く (owner surface で振り分け済み) |
| **補正パネル「モデルを管理…」「アドオン一覧を開く」** | **何もしない → §1.1129** |
| **情報パネルの類似画像「お気に入りの設定を開く」(2 か所、`ui_metadata_panel.rs`)** | **何もしない → 同じ形 (`show_favorites_editor`、`"favorites_editor"`)** |

これ以外に棚卸しで見つかったが今回は直さないもの (§5 の後続候補)。

## 2. §1.1129 の設計

### 2.1 方針: 全画面を閉じてからメインの窓に出す (既存の前例にそろえる)

案 A (採用): 全画面の上からメイン専用ダイアログを開いたら、全画面 (メインの窓を覆っている閲覧) を閉じ、
ダイアログはメインの窓に出す。右クリックの「外部ツールの設定」と同じ挙動。

案 B (不採用): 環境設定を全画面の viewport に描く。環境設定は大きく、そこから開く子ダイアログ
(TensorRT パックの取得、VLM・HQ・ASR・タグ付けモデルの取得、持ち込みモデル、外部ツール、破棄の確認、
Remote / AI 連携の設定) もすべてメイン専用なので、一式を viewport 間で動かすことになる。全画面を表示した
まま全画面に効く設定を変える組み合わせも増える。CLAUDE.md「状態の組み合わせを減らす」に従い採らない。
VST3 マネージャのように両方の viewport で描くと位置が二重管理になる問題 (update_phases.rs のコメント) もある。

既存の挙動との関係: 今は環境設定が全画面の裏に開くので、利用者は全画面を × で閉じない限り環境設定を
使えない。案 A はその手順を自動でするだけで、リリース済みの使える挙動を削らない。閉じた後は全画面の
× と同じ戻り先 (一覧・親へ戻るナビ) になる。

detached viewer (F12 の別ウィンドウ) は対象外。メインの窓は別の窓として見えているので、全画面を閉じない
(`viewer_session_blocks_main_window()` が false)。detached の述語・viewport 経路は変えない。

### 2.2 所有: 受け付けた要求 1 回ぶんだけ、全画面のフレームの close へ渡す (設計レビュー 1 回目で改めた)

1 回目の案 (毎フレーム「メイン専用ダイアログが出ていて全画面が覆っている」から close を導く) は取り下げた。
Astra の設計レビュー 1 回目 (P1・P2) の指摘どおり、close が即時に終わらない場合 (PDF / ZIP / 画像フォルダの
本から親へ戻る走査を受け付けた場合、`src/app.rs` の `handle_fullscreen_close_request_owned` →
`close_return`) に毎フレーム close を出し直し、走査を取り消し続ける (`snapshot_ops.rs` は 2 回目の close で
前の走査を取り消す)。また、ダイアログを開いている間に別の経路 (AI 連携の `open_in_viewer`、起動中の別
インスタンスからの受け渡し、起動の解決の完了など) で開いた全画面まで、次のフレームで閉じてしまう。

改めた形:

1. App に入口を 1 つ置く。`request_main_window_dialog_from_viewer(request) -> MainWindowDialogOpen`
   (`#[must_use]`)。`request` は型付きの列挙 (`Preferences(PreferencesOpenRequest)` / `FavoritesEditor`)。
   - 受け付けの判定は既存のものを使う。右クリックと同じ `dialog_entry_allowed()` と、環境設定なら
     `open_preferences_request` の既存の断り (エージェント登録・本の構成の編集・設定の移行・
     コレクションの並べ替え)。`open_preferences_request` は受け付けたかを返すようにする。
   - 断ったら何も変えず `Refused` を返す。
   - 要求した閲覧が閉じてよいもの (`viewer_session_blocks_main_window()`、detached ではない全画面・埋め込み
     全画面) なら、表示フラグを立てて `OpenedCloseViewer` を返す。
   - detached / 切り替え中の要求元は、受付後に表示フラグを立てて `Opened` を返し、窓を閉じない。
     2026-12-17 の設計担当の範囲決定により、detached の挙動は本ブランチ以前のままとする。
     sibling main の ROOT 使用・非表示・最小化は調べず、追加のトーストも出さない。
     これらの既存問題は detached rework / §1.1111 の対象として §5 に残す。
   - 全画面の外 (メニューバー等) からの入口はこの入口を通らない。
2. 補正パネル (`draw_adjustment_panel`) と情報パネル (`draw_metadata_panel` の類似画像の 2 ボタン) は、
   自分で `open_preferences_page` / `show_favorites_editor = true` を呼ばず、この入口を呼ぶ。結果の
   `OpenedCloseViewer` を、そのフレームのパネルの出力として全画面のフレームへ返し、全画面のフレームは
   パネルを呼んだ直後に既存の `close_fs` に OR する。製品の呼び出しは `ui_fullscreen.rs` の
   `draw_adjustment_panel` の 1 か所と `draw_metadata_panel` の 2 か所 (補正パネルと並べる経路・単独の経路)
   だけ (Astra のコード読み、メインの一覧からの呼び出しは無い)。`draw_metadata_panel` が今返している
   右パネルの表示の有無は、合わせた出力の中に残す。補正パネルは要求を受け付けた後も、そのフレームの
   既存の編集・設定の後処理を最後まで行う。これで操作スクリプト・ホイールの裁定も close の意図を見る。close を出すのはこの
   1 回だけで、以後のフレームでは出し直さない。close の実行は × ・右クリックと同じ既存の経路
   (親へ戻る走査・ページ一覧の受け付けを含む) に任せ、その所有を変えない。
   遅延ホイール処理後、既存のフレーム候補 `FsKeyAction` に対する純粋関数で handoff を裁定する。
   handoff があると close を復元し、同フレームの page / jump / Ctrl / book / mouse / ページ一覧への戻りを落とす。
   App-global の `mouse_ring_nav` にはフレーム・viewer の来歴がないため触れない。
3. 右クリックの `native_menu_command_closes_fullscreen` (外部ツールの設定) は残す。動画の全画面では
   通常の再生中も `ui_fullscreen.rs` の native video の早期 return (`native_video_backdrop_target_for_fs`) で
   footer を通らないため。補正パネルと類似画像のボタンは動画の全画面の経路には描かれない
   (Astra のコード読み)。同じフレームで右クリックとパネルの両方から閉じても、`close_fs` は bool の OR で
   1 回にまとまる。

失敗の扱い (CLAUDE.md「まれな失敗は既定で割り切る」): close を受け付けた後に親へ戻る走査が失敗して
本を開いたまま残る場合 (既存の仕様で、閲覧を残す。既存の経路がログと警告を出す)、環境設定は裏に開いた
ままになる。右上の × で閉じるのをやり直せる (失敗の原因が続いていれば × でも同じく失敗し得る)。走査の
失敗はディスクの読み取りの失敗などでまれなので、自動の再試行も含めて仕組みは足さない。

全画面の外から開く経路 (メニューバー等) は今のまま `open_preferences_page` を使う。

### 2.3 detached rework 計画 §2 との関係

viewport の生成・破棄・placement・HWND の検出・入力配送は変えず、detached 用の状態も足さない。既存の
`viewer_session_blocks_main_window()` を読み、受け付けた要求を既存の close の所有者へ渡すだけ。
Astra は設計レビュー 1 回目で「既存の session の述語を読み、受け付けたダイアログの要求を既存の close の
所有者へ流すのは構造的修正」と明示して合意した (毎フレーム導く形には合意していない)。`detached-rework-plan.md`
§11 に記録する。

設計レビュー 2 回目 (Astra): 1 回目の P1・P2 は解消、`dialog_entry_allowed()` を受け付けに使うのは妥当、
構造的修正との合意を再確認。上の detached の併存・パネル出力の合流点・失敗時の文言を直したうえで
ACCEPT_WITH_CHANGES。

### 2.4 テスト (レビュー 1・2 回目の要求を含む)

- 全画面 (専用 viewport の状態) で補正パネルの要求から環境設定を開くと、そのフレームで close が 1 回出て、
  全画面が閉じ、`show_preferences` が残り、全画面の入力の停止がもう効かないこと。お気に入りの編集も同じ。
- 複数フレーム: PDF / ZIP または画像フォルダの本から親へ戻る走査を保留したまま数フレーム回し、走査の
  要求が同じまま取り消されず、1 回だけ採用されて全画面が閉じ、ダイアログが見えること
  (`src/app/tests/ui_scan_853_tests.rs` の仕組みを使う)。
- 断った場合 (`dialog_entry_allowed()` が偽・`open_preferences_request` の断り) は何も変えず閉じないこと。
- ダイアログが開いている間に別の経路で開いた全画面が、次のフレームで閉じないこと。
- detached では閉じないこと (正負の対照)。埋め込み全画面でも閉じること。
- detached の要求は受付後に `Opened`、フラグあり、窓を閉じないという従来挙動を検査する。
- 純粋な handoff 裁定を直接検査する。close が reset 済みでも復元し、競合候補をすべて落とす。
  handoff がなければ通常の ×・右クリックを含む全候補を変更しない。
- 実 Ctrl+Down と実 Ctrl+PageDown をそれぞれパネル要求と同じ embedded フレームに配送し、
  競合する folder navigation を開始せず、親へ戻る要求が複数フレーム維持されて一度だけ完了すること。
- 走査の失敗で閲覧が残った場合に、次のフレーム以降で close を自動で出し直さないこと。
- 同じフレームで右クリックの「外部ツールの設定」とパネルの要求が重なっても close は 1 回。

### 2.5 実機確認 (2026-12-18)

観測者: サブ PC2 の Claude (MIKANOTE、1920×1200・100%、RDP)。ビルド: master @ c458772b4 の dev-runtime、
新しい `--data-dir`。報告と写真・ログは `C:\home\mimageviewer-subpc\v640n\1129\results-return\` (`report-1129.md`)。

- A〜D は期待どおりと報告された。
  - A: 専用全画面で「モデルを管理…」を押すと全画面が閉じ、環境設定が「AI バックエンド」で前面に出た。
    キャンセル後に開き直すと、右クリックのメニューと `Esc` 2 回が効いた。
  - B: 「お気に入りの設定を開く」で全画面が閉じ、お気に入りの窓が出た。
  - C: `F11` の窓の中の表示からも同じで、ログの `in_window=true` / `false` が 1 回ずつ出た。
  - D: ZIP のページ一覧から開いた全画面は、本のページ一覧へ戻った。
- 報告で記録された違い 3 点のコードでの判断:
  - **B の文が「この画像は索引に含まれていません」だった: 依頼文の期待の書き方の誤り。**
    `SimilarIndexManager::query_item` (`src/similar_index.rs`) は、索引の有無より先に「表示中の項目がお気に入りの範囲の下にあるか」を見て、
    範囲の外なら索引を読まずに `ItemQuery::NotIndexed` を返す。新しい data-dir ではお気に入りが無く範囲が空なので、
    どの画像も `NotIndexed` (`ui_metadata_panel.rs` の文「この画像は索引に含まれていません」) になる。
    `NoIndex` の「索引がありません」は、範囲の中の画像で索引のファイルが無い場合だけに出る。
    どちらでも同じ「お気に入りの設定を開く」のボタンが出て、同じ `MainWindowDialogRequest::FavoritesEditor` を通るので、確認の目的は果たしている。
  - **E (`F12` の別ウィンドウ) で、環境設定がメインの窓に開いたのに、前面は別ウィンドウのままだった: この変更の前からの動き (v6.3.0 と同じ)。**
    v6.3.0 の補正パネルは `open_preferences_page` を呼び、これは `open_preferences_request` で `show_preferences` を立てるだけだった。
    今の detached の要求は `request_main_window_dialog_from_viewer` → `Opened` で、同じ `open_preferences_request` を呼ぶだけ。
    どちらの版も ROOT へ `ViewportCommand::Focus` を送らないので、メインの窓は別ウィンドウの裏に残る。
    ログの `held by a dialog: preferences` のとおり開いてはいる。detached から開くメイン専用ダイアログでメインの窓を前に出すかは、§5 の後続の候補に足した。
    メインのタイトルバーを押した後に別ウィンドウがメインの裏に隠れたのも、OS の重なり順どおりの動き。
  - **E-4 の前の画像の 1 クリックで P2 → P1 になった: 期待どおりの動き (依頼文の手順の誤り)。**
    閲覧の左クリックの既定は `FullscreenPrimaryClickMode::PageTurn`。マニュアル (`fullscreen.html`) のとおり、画面の左半分のクリックは前の画像へ進む。
    別ウィンドウはタスクバーから前に出してあり、押した位置は中央より左だった。依頼文は「画像の上を 1 回クリックして前面にする」としたが、
    前面にするだけならタイトルバーを押す手順にすべきだった。
- 確かめていないこと: E-2 で環境設定が一瞬だけ前に出たか、最初から裏だったか (3 秒後の写真では裏)。
  コードでは Focus を送らないので、前に出る経路は無い。

## 3. §1.1130 の調べた結果

報告 (5ch >>185、報告者の観察): 約 2 日起動したままにしていたら「リスト」が出なくなり、メニューから
選んでも反応がなかった。mIV の再起動で戻った。**どの一覧かは報告に書かれていない。** 統括は動画の
アップスケールのタスクの一覧と読んだ (未確認)。

タスクの一覧 (`show_video_upscale_tasks_window`) についてコードで確かめたこと:

- メニュー「アップスケールタスク表示」(ツールメニュー、既定で表示) は
  `show_video_upscale_tasks = true` にするだけ。開いている間はもともと true なので、**開いているのに
  見えない状態になると、メニューは何もしない**。再起動で false に戻る (保存しない) ので戻る。
- 窓は開いている間、メインの窓の毎フレームの描画で描かれる (`render_main_conversion_dialogs`)。
  この関数の手前に早期 return はない (メニューが描けているなら一覧も描かれる)。
- egui の窓は既定で `constrain` が有効で、毎フレーム画面内へ押し戻されるので、画面外に出たままには
  ならない (vendor/egui `Area::show` / `constrain_window_rect_to_area`)。
- 全画面から開く経路はない (棚卸し: 登録ダイアログも一覧もメニューバーからだけ)。§1.1129 の形ではない。
- egui の層の順は、窓をクリックするか、前のフレームで見えていなかったときだけ前面へ移る。開いたまま
  別の窓が上に重なると、メニューから選んでも前面へ戻らない。ただし重なった窓は利用者に見えるはず。
- 「2 日」に効く蓄積は見つからなかった (時刻は f64 で差を取ってから f32 にしている。窓の Id は固定)。

**原因はコードからは特定できない。** どの一覧かで調べる場所がまったく変わる (タスクの一覧・
AI の進捗の窓・付箋の一覧・履歴など) ので、報告者への確認は調査方針を変える。統括に、5ch の返信で
「どの一覧だったか (メニューの名前)」だけを尋ねることを提案する。

### 3.1 §1.1130 の再表示・ログ変更は撤去

再表示・ログ変更は一度実装した後、2026-12-17 の統括指示で撤去した。
報告者の回答を待ち、回答前の推測による修正は行わない。ツールメニューのコマンドと窓の Id は元の挙動に戻した。

## 4. テスト (§1.1130)

再表示・ログのテストは実装時に追加し、統括指示による変更撤去とともに削除した。
以後の実装・テストは報告者の回答待ちとする。

## 5. 今回直さない同じ形の入口 (後続候補)

棚卸しで見つかったが、実機の確認が要る、または入口の性質が違うもの:

- detached の要求から main 専用ダイアログを開くときの sibling-context 問題は今回の報告以前からある。
  main に埋め込み閲覧または deferred reopen が残るケースは、`src/app/tests.rs` の
  `main_embedded_fullscreen_still_renders_while_detached_context_is_active` と
  `main_embedded_transition_results_are_polled_before_render` が併存と列挙前の描画を示す。
  `main_embedded_fullscreen_reopen_pending()` は `fs_nav_deferred_reopen_wait_active()` を使い、
  列挙以外に本の許可・変換・sidecar の継続も含む。parked main にもこの完全な述語を読む設計が必要。
- ROOT のトレイ非表示・最小化中にも detached は継続する。
  `ui_heartbeat_should_stay_active_while_hidden()` と `window_visible`、ROOT の viewport 入力情報が根拠。
  その状態で main 専用モーダルを開く問題は detached rework / §1.1111 で扱う。
- detached から main 専用ダイアログを開いても、メインの窓を前に出さない (ROOT へ `ViewportCommand::Focus` を送らない)。
  メインの窓が見えていても別ウィンドウの裏に開き、利用者には何も起きなかったように見える。v6.3.0 からの動きで、
  サブ PC2 の実機確認 (2026-12-18、§2.5 の E) で観測された。前に出すなら、上の 2 件 (メインの窓が埋め込み閲覧・
  トレイ非表示・最小化で見えない場合) と合わせて、detached の要求の受け付けを決める側 (§1.1111) で扱う。
- App-global の `mouse_ring_nav` はフレーム・viewer の来歴を持たず、別 context の navigation かもしれない。
  `handle_fs_navigation_with_render_perf` が発行し、`poll_main_viewport_close_return_before_grid` は
  値の存在で CloseReturn の走査を取り消す。今回の裁定では消去せず、所有の整理を後続に残す。

- 全画面の右クリック「名前の変更」: Windows 標準の名前入力 (owner はメインの HWND)。専用の静止画全画面では
  開くが、全画面との重なり順は未確認。動画の全画面と埋め込み全画面ではメインの描画の段が走らないので
  起動されず、`show_rename_dialog` (`"rename"`) が全画面の入力を止めたままになる (コード読み、Astra も
  設計レビュー 1 回目で確認した不具合と判断)。専用全画面で動いている挙動を確かめてから、別の項目で扱う。
- 手動の更新確認の結果が全画面を開いた後に届くと `show_update_dialog` が全画面の裏に出る。
- 全画面のまま起動した場合の設定の起動時の問題の案内 (`startup_notice_viewer_open` を見ていない)。
- 動画の全画面・埋め込み全画面ではメインの描画の段が走らないため、ROOT でだけ描くダイアログは
  一切描かれない。埋め込み全画面では Remote の接続中のダイアログがどこにも描かれない
  (`ui_fullscreen.rs` の `if !embedded` と、その前提が成り立たないと書いた同じ関数のコメント)。
- 全画面を閉じてからメイン専用ダイアログを開く書き方が 4 通りある (右クリックの close 結果、
  `close_fullscreen_to_completion`、`close_fullscreen` の直接呼び出し、今回の footer)。
  §1.1111 (ダイアログの受け付けの共通化) でまとめる候補。

## 6. 実装引き継ぎ (2026-12-17)

- `src/app/main_window_dialog.rs` は既存の受付条件と、要求元の
  `viewer_session_blocks_main_window()` による close 判断を維持する。
  detached は従来どおり `Opened`。ラウンド1の sibling surface 判定はラウンド2で撤去した。
- `arbitrate_main_dialog_handoff` は遅延ホイール処理後、フレーム内の `FsKeyAction` だけを裁定する。
  handoff close を復元し、ローカルの競合候補を落とす。App-global の `mouse_ring_nav` は読み書きしない。
- 裁定の直接テストは reset・競合・handoff なしを扱う。headless の衝突テストは既存の
  physical/logical 入力境界へ Ctrl+Down と Ctrl+PageDown を配送し、パネル要求と同じフレームで処理する。
  受理された親へ戻る走査を保留し、複数フレームにわたる要求の維持と一度だけの完了を検査する。
- ラウンド2の cargo・バイナリ実行・整形・実機確認は指示により未実行。
