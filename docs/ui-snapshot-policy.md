§1.1148 音楽・動画の左右固定 (2026-12-23、PNG生成・比較待ち)

利用者の明示指定により、音楽は App 全体を避ける通常方針の例外とし、
`src/ui_fullscreen/left_panel_lock_snapshot_tests.rs` で既存の音楽入力テストの App fixture と
実際の `draw_fs_music_view` を使う。切断済みプレーヤー・架空の曲パス・固定の曲情報・
ブックマーク・解析結果を渡す。実音源のデコードは起動しない。
波形は実描画が決めたキャッシュ寸法で本番の行ラスタ関数を使って準備し、
スペクトラムは合成音から本番の解析関数で作る。worker の完了待ちや追加 repaint は足さない。
旧 `music_left_panel_lock_{only,both,narrow}_dark` の手描き模型は取り除く。

新しい音楽 PNG は `music_left_lock_{only,both,narrow_both,small_screen,scale200}` と
`music_left_unlocked_transient`。動画は `left_panel_lock_native_{left,both,narrow,small_screen,scale200,transient}`。
動画は左右欄・上バー・呼び出しバーの本番 renderer と既存の下バー操作部 fixture を使い、
映像は明るい 4:3 の模様で代用する。下バー背景とシークバーの塗りは本体内に直接書かれ単体関数がないため、既存 fixture の矩形を使う。
いずれも暗色、各テスト 1 枚。小画面は 1093×614 pt、200% は 640×360 pt (1280×720 px)。
条件・テスト名の全一覧は [設計 §9](fullscreen-left-panel-lock-plan.md#9-テスト) を参照。
音楽は既存の lib snapshot モジュールの規則、動画は `left_panel_lock_native_snapshot_` の規則で GPU group に登録する。
製品コードの挙動は変更していない。実装担当は cargo・PNG の生成/比較を実施していない。
検証担当が共有 runner で生成し、配置・鍵・波形とスペクトラム・上下バーを目視して、更新なしの比較を行う。

§1.1124 段 A (2026-12-20、PNG生成・比較待ち)

`tests/ui_snapshot.rs::help_ask_results_small_screen` を追加する。
1093×614、明るいテーマで結果のある窓を製品と共通の renderer で描く。
App・実ファイル・thread・モデル・通信は使わない。入力・質問する・閉じるを固定し、
結果のリンクと操作行の矩形も検査する。PNG 名は `help_ask_results_small_screen`。
実装担当は cargo・PNG 生成・比較を実行していない。設計担当の共有 runner で生成・目視・通常比較する。

§1.1122 段2c (2026-12-18、PNG生成・比較待ち)

libの `ui_dialogs::trt_install::trt_stage2c_tests::gpu_tests::` に新規確認(明)、
更新確認(暗)、ゼロ取得(明)、更新完了(暗)の4枚を追加。
`ui_dialogs::preferences::pages::trt_stage2c_preferences_tests::gpu_tests::` は
旧パック案内(明)・ファイル不足案内(暗)の2枚を追加する。製品と同じrendererを使い、
App・取得thread・実ファイル・通信・推論は使わない。実装担当はGPU・cargo・PNG生成を実行していない。
設計担当がrunnerで6枚を生成・目視し、更新指定なしで比較する。
新規取得の容量・案内削除とaboutの本文変更について既存fixtureの直接の該当画像は見つからなかった。
`ui_snapshot` の既存比較もrunnerで確認する。状態の回帰は別のheadlessテストに置く。

§1.1078 段2の既定・告知（2026-12-15、PNG更新待ち）

新規の書庫設定がConvertになるため、環境設定「キャッシュ」の既定選択が変わる。
その選択を直接固定した既存PNG fixtureは見つからなかった。
v6.3.0の必読エントリ追加により、全件を描く `startup_dialogs_small_viewport` の
`startup_whats_new_1093x614` と `startup_whats_new_1366x728` は変わる。
修正1で必読の本文に、ソリッド圧縮などで直接読めないRARが対象であることを明記した。
設計担当がPNGを生成して目視し、更新後の通常比較を行う。実装担当はPNGを生成・更新していない。
同じ内容を使う `startup_dialogs_refit_after_viewport_resize` と
`ui_dialogs::whats_new::tests::` のgeometry回帰も共有runnerの対象とする。
詳細は [段2の実装記録](archive-auto-cache-1078-plan.md#10-段2の実装記録2026-12-15)。

§1.1095 は lib の `video::native_presenter::overlay_draw::tests::gpu_tests::native_tag_panel_1095_wrapped_snapshot`
（PNG `native_tag_panel_1095_wrapped.png`、260×160）の1枚を追加する。実際の `draw_native_tag_panel` に
ON/OFF の混ざった10タグを渡し、PNG 比較とは別に複数行の先頭・右端の rect も検査する。
App・実データファイル・worker・製品アプリは使わない。既存 `gpu_tests` 規則で GPU group に属する。
実装担当は cargo・PNG の生成/更新・比較を実行していない。2026-12-15 に設計担当が共有 runner で生成し、全10タグが4行に折り返して
全行が左14 px から始まることを目視、更新指定なしの比較も成功した。`ui_snapshot::` 全件を含む 733 件で既存 PNG の変更はなかった
（下の「実測待ち」とした fit HUD の狭幅4枚も不変）。
既存 PNG の画素変更を見込むものはコード読みでは見つからない。重点比較は
`fullscreen_fit_hud_popup_{standard,favorite}_narrow_{light,dark}.png` の4枚で、280 px の fixture は
外余白16・枠10・スクロール予約14を引くと controls の境目240 pxとなり、通常幅の分岐に入る見込み（実測待ち）。
同 HUD の tall/normal1093 と `fullscreen_specified_scale_live_{standard,favorite}_{normal,narrow}_{light,dark}.png`
は通常幅・1行の controls のため不変の見込み。`native_transcript_panels_{light,dark}.png` はタグなし、
`command_chords_catalog_dark.png` / `command_filter_assigned_dark.png` は今回の割り当て Label を描かず、
検索履歴・Everything バー・短語拒否の既存 PNG も Ctrl+G/F のタグ候補を描かないため対象外。
操作の割り当ては場所「すべて」の純粋 renderer だけを切り出し、長い実際の操作名を使う headless 回帰でも検査する。

§1.1098 は `ui_dialogs::preferences::pages::video_normal_wheel_setting_tests::gpu_tests::video_normal_wheel_seek_settings_snapshot_dark`
（480×200、PNG 名 `video_normal_wheel_seek_settings_dark`）を追加する。
環境設定と操作カスタマイズで共有する本体 renderer を使い、シーク選択・通常/Alt の秒数2欄と補足を描く。
App・実ファイル・製品 UI は起動しない。PNG は実装担当では生成していない。
設計担当が共有 runner で生成し、2欄・折り返し・欠けを目視後、更新指定なしで比較する。
テスト名と filter、検証の未実施範囲は [設計書 §7](video-wheel-seek-1098-plan.md#7-実装と-runner-への引継ぎ-2026-12-15) を参照。

§1.1073 段3は `ui_dialogs::user_upscale_models::tests::gpu_tests::user_upscale_list_light` /
`user_upscale_list_dark` / `user_upscale_register_light` / `user_upscale_register_dark` の4枚を追加する。
製品と同じ一覧・登録画面を使い、1093×614 の200%相当で描く。App・実ファイル・通信・モデル推論は起動しない。
登録画面の操作行は別のheadless回帰で通常倍率/200%相当の押下を検査する。
実装担当はPNGを生成していない。設計担当が共有runnerで生成し、明暗・注意書き・折り返し・操作行を目視後、
更新指定なしで比較する。補正パネルに「モデルを管理…」が増え、AIバックエンドの設定ページに一覧が増えるため、
既存の該当面も比較する。実施状況とfilterは [段3引き継ぎ](user-upscale-model-stage3-implementation.md) に記録する。

§1.1072 の2倍の写真モデル追加は、§1.1051 の取得量・初回設定・高画質モード tooltip の既存画像を更新する。
閉じた選択欄の画像では追加モデルの選択肢を確認できないため、環境設定と同じ model picker を開く
`upscale_select::tests::gpu_tests::nomosuni_model_picker_options_light` / `_dark` の2枚を追加する。
各テストは1枚だけ生成する。実装担当は画像を生成・更新していない。設計担当が共有runnerで生成し、
小画面の選択肢・操作行・折り返しを目視して、更新指定なしの比較を行う。

§1.1051 は `ui_snapshot::hq_model_download_light` / `hq_model_download_dark` / `hq_model_done_dark` の
3 テスト (各 1 枚。kittest は 1 テストに 1 つの SnapshotResults を求める) を追加する。
製品と同じ renderer を使い、App・実ファイル・通信なしで確認/完了の画面を描く。
初回設定の高画質の行に取得量が増えるため、既存 `startup_dialogs_small_viewport` 内の
`startup_first_setup_1093x614` も更新した。2026-12-13 に設計担当が共有 runner で 4 枚を生成・目視し、
更新指定なしの比較 (`ui_snapshot::(hq_model_|startup_dialogs_)` の 5 件) も成功した。

§1.1048 は入力欄の × / ▼ に hover / 押下の背景を加え、▼ は履歴を開いている間も背景を保つ。
`tests/ui_snapshot.rs` の `search_history_popup_light` / `search_history_popup_dark` の 2 枚が更新対象になる。
▼ はアドレスバーと同じ三角描画、× は文字の描画範囲を使って背景の中央に配置する。
× の hover を描く `search_field_suffix_hover_light` / `search_field_suffix_hover_dark`（各440×80、テスト名も同名）の2枚を追加する。
固定の hover 位置 (283, 20) が実際の × の rect の中央に当たることも fixture の戻り値で検査する。
共通の記号配置を変えるため、既存の `toolbar_pinned_search_history_light`（560×100）と
`toolbar_pinned_search_light`（1120×180）/ `toolbar_pinned_search_narrow_dark`（360×300）も比較・更新対象になる。
PNG の更新と目視は設計担当。実装担当は PNG を生成・更新せず、hover の背景とカーソルは shape / フレーム出力の回帰テストで検査する。
設計担当が `ui_snapshot::` 全件を `UPDATE_SNAPSHOTS=1` で回した結果、上の 5 枚と新しい 2 枚のほかに、同じ共通部品を描く
`everything_search_bar_{light,dark}`・`everything_search_bar_narrow_dark`・`folder_address_history_light`・
`folder_toolbar_{normal,narrow,dpi150}_*` (10 枚) も × / ▼ の位置と ▼ の大きさ (アドレスバーと同じ三角) だけが変わった。
差分の範囲は各 PNG の × / ▼ の周辺だけであることを画素差で確かめ、変更前後を拡大して目視した (2026-12-11)。
lib 内のスナップショット (`ui_snapshot::` の外) の `everything_search_bar_not_responding_narrow_dark`・`folder_bar_organize_destinations`・`folder_bar_organize_destinations_scrolled` の 3 枚も同じ理由で変わり、master への取り込み後の lib 全件で見つかったので統括が更新・目視した (2026-12-11)。

§1.873 は環境設定の本体 renderer を使う `tests/ui_snapshot.rs` の
`folder_thumb_layout_settings_light_single`（520×200）と
`folder_thumb_layout_settings_dark_grid4_narrow`（340×260）の 2 定義を追加する。
既存の「フォルダサムネイル」見出し・「代表画像の選択基準」・「表示する枚数」を一緒に描き、見出しの重複を検査できる範囲にする。単体 fixture も実画面と同じ `pref_panel_scroll_style()` と常設スクロールバーで本文の右側を確保する。
既存の `ui_dialogs::preferences::tests::preferences_folder_edit_restore_snapshot` の
`preferences_folder_edit_restore.png` も、フォルダの頁へ設定を追加するため更新対象。
2026-12-04 に設計担当が共有 runner で 3 枚を生成・目視し、更新指定なしの比較を通した。
目視では明暗・狭幅の選択肢、説明の折り返し、本文の到達性、見出しが 1 つであることを確かめた。
編集・Cancel・OK・保存・一覧再読込・新しい要求キーは、製品の環境設定と factory を通る
`folder_thumb_layout_preferences_edit_cancel_ok_reload_and_request` で別に検査する。

§1.957 は AI 連携の許可欄に画像の横の JSON・TXT の独立チェックと補足を加え、見せる情報に動画・音声の埋め込み情報と投稿情報を追加する。
更新対象は既存の `agent_integration_window_{disabled,read,open,organize,records}_{light,dark}` 10枚。
2026-12-04 に設計担当が共有 runner で 10 枚を生成し、目視と更新指定なしの比較 (10/10 PASS) を済ませた。
共通 renderer のマニュアル図 `fig-ai-tag-agent.webp` も再生成して目視した。

§1.978 はフォルダ確認の `auto_tag_folder_confirmation_{light,dark}` /
`caption_folder_confirmation_{light,dark}` と、進捗窓の `auto_tag_progress_background_{light,dark}` /
`caption_progress_background_{light,dark}` の計8面を追加する。既存 `caption_job_progress` も更新対象。
PNG の生成・目視・通常比較の状況は正本 §10 に記録する。
設計担当runnerへ、対象テストの完全名・選択filter・未実施項目を [正本 §10](auto-tag-folder-978-plan.md#10-実装と-runner-への引継ぎ-2026-12-03) で引き継ぐ。

§1.970: `app_icon_color_preferences_light_pink` (560×360) と
`app_icon_color_preferences_dark_changed_narrow` (320×520) を追加する。
環境設定 > 全般と同じ renderer で、7色の見本、説明、選択中の色と起動時の色が違う場合の注記を描く。
2026-12-04 に設計担当が共有 runner で `UPDATE_SNAPSHOTS=1` により生成し、目視 (明暗・狭幅の折り返し・起動時の色の注記) のうえ、更新指定なしの比較も通過した。
同日、色ごとの ID に合わせてピン留めの説明文を変えたので 2 枚を作り直し、同じく目視と更新指定なしの比較を通した。

§1.951 段2は共通のモデル目安の行を追加するため、既存の
`mangajanai_download_small_light` / `mangajanai_preferences_dark` /
`depth_addon_confirm_dark` / `depth_addon_preferences_dark` /
`vlm_setup_confirm_dark` / `vlm_setup_preferences_dark` / `asr_setup_confirm_dark` /
`mangajanai_trt_preferences_dark` / `auto_tag_preferences_dark` / `auto_tag_preferences_light`
の10枚が更新対象になる。後ろの3枚も、ClaudeCode の共有実行枠で差分が報告された。
`4c1d676f9` では ClaudeCode がテストを行い、この10枚を更新・目視した (利用者からの報告)。
その後の実装レビュー対応で「処理時間の目安」への改名、短い条件文・共通注記、VLM の C9 の時間へ
変えるため、同じ10枚が再び更新対象になる。この追補で実装担当は PNG に触れていない。
選択肢の名前は変えず tooltip だけなので、`mangajanai_panel_dark` は変更しない見込み。
実装担当は PNG を生成・更新していない。共有 runner で生成・比較し、設計担当が折り返し・本文の到達性・操作行を目視する。
実 UI renderer に数値表の差し替えを渡す handler-level 検査、小画面の tooltip 全体の矩形、
編集用追加ファイルの固定操作と本文の wheel 到達は headless 回帰に追加した。この追補の実行・実機確認は未実施。
GPU 設定の公開名・標準設定の意味は `ai_model_info_tests`、短い条件文と新しい見出し・VLM の中央値は
`model_footprint::tests` で検査する。新しい GPU 設定の描画は既存の PNG fixture には含まれていない。
条件文変更後は ClaudeCode が10枚を再生成し、関連586件のうち小画面のモード tooltip の矩形検査1件が
失敗、他585件は成功したとの利用者報告。修正はモード tooltip の末尾の共通条件・注記の削除だけで、
既存の tooltip の矩形検査は維持する。この tooltip を開く既存 PNG は無く、今回の PNG 更新対象はない。
実装担当は ClaudeCode が再生成した10枚を変更していない。修正後のテストは共有実行枠へ引き継ぐ。

§1.969 は環境設定の本体 renderer を使う headless 回帰
`ui_dialogs::preferences::pages::ai_size_limit_preferences_tests::manga_size_limit_third_row_explanation_and_edit_preserve_other_limits`
で明暗の3行の順序・注記の到達性・9候補の表示と編集を検査する。新しい PNG は追加せず、既存の AI size combo の候補と型の対応も共有する。
設計担当の run-heavy では関連スナップショット33件成功、lib の本テストは末尾候補の選択で失敗したとの報告。
スクロールの要らない候補 (2048 x 2048 未満) を選び、クリック中心の hit 領域と次フレームの選択表示を検査するようテストを修正した。
修正後のテストは設計担当が実行し成功。PNG の追加・更新は無い。

§1.976 は従来の `content_category_filter_toolbar_{light,dark,narrow_light,narrow_dark}` 4 PNG を削除し、
開いたプルダウンの `content_category_filter_menu_light` / `content_category_filter_menu_dark` (340×280) へ置き換える。
製品と同じメニュー・checkbox・popup 幅・wheel helper に固定の 5 件数を渡す。App・実ファイル・worker は使わない。
設計担当が新しい PNG 2 枚を生成・目視済み。lib 339 件、UI スナップショット全 281 件、図の生成は
すべて成功した (`c6792de67`、利用者からの実行結果の報告)。
マニュアルは同じ fixture の開いたプルダウンを明暗左右に並べた `fig-ai-tag-content-category.webp` を生成・目視済み。
狭幅専用 WebP は生成・参照・画像ファイルを撤去済み。操作・強制表示・無効・上部からの撤去は lib の headless 検査で扱う。
バー非表示設定からの一時表示・解除後の非表示復帰、本内部での無効表示を実バーで検査する追補では、既存画像の fixture は変えていない。
この追補のテストは実装担当では未実行で、上記の成功結果は追補前の証拠として保持する。

§1.946 の小窓タグメニュー修正は integration の `ui_snapshot::auto_tag_view_menu_small_window` に
`auto_tag_view_menu_small_light/dark` と `auto_tag_view_menu_small_scrolled_light/dark` の4枚を追加する。
1093×614で製品と共通のpopup rendererにピン留め40件・ほか各20件を渡し、区画内を2〜4列で描き、実wheelで末尾まで動かす。
セルは初回から実測寸法で固定配置し、popup開始時の既定4ステップの上限は増やさず、行の位置の安定も検査する。
PNG生成・目視・比較は未実施で設計担当へ引き継ぐ。既存の `auto_tag_view_menu_light/dark` も、区画単体の
fixtureが同じ格子rendererを使いボタンの幅・配置が変わるため更新対象。幾何・操作の検査と今回の範囲は
[修正記録](autotag-946-tagmenu-fix.md) を参照。

§1.917: `plane_view_lens_settings_light` / `plane_view_lens_settings_dark` (420×100) と
`plane_export_size_choices_dark` (460×230、テスト名 `plane_export_size_choices_snapshot_dark`) を追加する。
環境設定の1行と書き出しの寸法の選択は製品と同じ renderer を使う。PNGは未生成・未目視・比較未実行。
設計担当が共有 runner で対象3件を生成・目視し、更新指定なしで比較する。
書き出しダイアログ全体の魚眼向け文言・バリエーションと寸法表示も受入で確認する。

§1.843 第 2 段では、AI 連携の許可補足・見せる情報・許す操作にキー・リング・マウスボタン・ジェスチャーを加える。
更新対象は既存の `agent_integration_window_{disabled,read,open,organize,records}_{light,dark}` の10枚。
2026-11-25 に設計担当が共有 runner で再生成し、目視と通常比較 (10 件成功)、glyph lint を行った。

§1.362 段 A は lib の `ui_dialogs::export_batch::tests::gpu_tests` に
`batch_export_snapshot_default` / `batch_export_snapshot_expanded` /
`batch_export_snapshot_thumbnail_warning` を追加した。1093×614、製品の純粋 renderer を使い、
App・実ファイル・worker は使わない。設計担当が生成・目視した3枚で本文高の不足が判明した。
一括ダイアログ側の高さ指定と描画分割を修正し、長文の下端到達と短文の自然高の配置検査を追加した。
修正後の配置検査・PNG再生成・比較は実装担当では未実施。
設計担当が `UPDATE_SNAPSHOTS=1` で対象3件を再生成・目視し、更新指定なしで比較する。
小画面100%/200%の操作行・×・実wheelによる末尾到達は別のheadless回帰で検査する。

§1.880 は `folder_cell_background_settings_light` / `folder_cell_background_settings_dark`
(720×520) と `folder_cell_background_cells_light` / `folder_cell_background_cells_dark`
(630×500) の4定義を追加する。環境設定の本体 renderer と実際のセル painter を使う。
セル見本は代表画像あり・アイコンのみ・検索結果・選択中・画像・書庫内フォルダ・チェック中・本・ドライブを描く。
App・実ファイル・worker は使わず、代表画像はメモリ内の単色テクスチャ。
PNG の生成・目視・通常比較は未実施で、ClaudeCode が行う。`integration` の `ui_snapshot::` モジュールは既存の gpu group 対象。

§1.952 の保持数設定は GPU メモリのページに追加した。ページ自体の既存 PNG は無い。
新しい検索項目が「GPU」に一致するため、既存 `preferences_search_results.png` が更新対象。
PNG は実装担当では生成・更新していない。設計担当の共有 runner で生成・目視・通常比較を行う。
本体の環境設定 renderer と OK handler を使う
`ui_dialogs::preferences::tests::ai_upscale_resident_limit_preferences_edit_cancel_and_ok_update_runtime`
で、下書き・キャンセル・確定と runtime の atomic まで検査する。テスト実行は未実施。

# UI スナップショットテスト運用方針

§1.1073 段2は lib の `ui_dialogs::preferences::upscale_select::tests::gpu_tests` に
`upscale_select_preferences_size_small_light` / `upscale_select_preferences_image_type_small_dark`
を追加する。1093×614 の枠編集と固定操作を描く。integration の
`ui_snapshot::upscale_selection_menu_dark` は本番の共通モデル一覧で使用中の枠・空枠の省略・拡大なしの注記を描く。
枠編集の見出しを「条件でモデルを選ぶ」へ揃え、境目の数値欄にラベルを加えたため、
上記の枠編集2枚が期待画像の更新対象になる。モデル一覧の画像はこの変更の対象外。
PNG の生成・目視・比較は設計担当待ち。実装担当は PNG を生成していない。
通常の小画面スクロール・OK/Cancel・メニュー/巡回・受付の回帰は GPU を作らないテストで分ける。

§1.999 は `tests/ui_snapshot.rs` の `folder_address_breadcrumb_light`（560×100）の1枚を追加する。
製品と同じ階層ボタン・矢印・入力域の renderer に固定の実フォルダパスを渡し、App・実ファイル・worker は使わない。
PNG の生成・目視・更新指定なしの比較は未実施で、設計担当の共有 runner へ引き継ぐ。
入力切り替えとメニューの操作、小画面での幅とクリック到達性は別の headless 回帰で検査する。

§1.999 stage 3a は外観変更前の比較用に `folder_address_breadcrumb_history_light` / `_dark`
（各560×100）と `folder_address_breadcrumb_menu_light` / `folder_address_breadcrumb_submenu_light`
（各1093×360）を追加する。バーは製品の `address_input`・階層ボタン・履歴▼を同じ幅予約で合成する。
候補は alpha／beta（現在地）／book.zip／doc.pdf＋12フォルダの Ready listing を注入し、全子フォルダも注入して
App・実ファイル・worker を使わない。ポインターなし・fixture 内の animation_time 0・複数passで安定させ、
子は harness の focus＋Right で開く。既存 renderer の外観と既存PNGは変更しない。
PNG生成・目視・通常比較は未実施で、共有 runner に `UPDATE_SNAPSHOTS=1` での生成を引き継ぐ。

§1.999 stage 4 は `folder_address_breadcrumb_menu_large_light`（1100×900、Light）を追加する。
同じ純粋fixtureへ60フォルダを加え、viewport下端まで広がる多数行を記録する。既存のmenu／submenu各Lightも
60%上限撤廃により高さが変わる見込み。少数行の自然高・frame余白・下端配置の安定性・部分行はlibのgeometry試験で検査する。
PNG生成・目視・通常比較は共有runnerへ引き継ぎ、実装担当は生成しない。

§1.1000 は integration の `ui_snapshot::name_part_dialog_small_screen` に
`name_part_dialog_small_screen.png` (1093×614、Light) の1枚を定義する。
製品と同じ読み取り専用欄・語ボタン・選択表示・操作行を純粋 renderer で描く。
PNG の生成・目視・通常比較は未実施で、共有 runner へ引き継ぐ。
長い日本語名・長い語・多数の語の100%/200%の全固定部の矩形と実クリック、
語のスクロール末尾への到達は lib の `ui_dialogs::name_part::layout_tests::` が検査する。
App の選択保持と検索・コピー・タグへの受け渡しは別の headless 実入力テストで扱う。

§1.956 段階1は lib の `ui_dialogs::metadata_cleanup::watched_tests::gpu_tests::metadata_cleanup_missing_folder_snapshots`
に `metadata_cleanup_missing_folders_light` / `metadata_cleanup_missing_folders_dark` (520×350) の2枚を定義する。
製品と共通のフォルダ一覧 renderer に3フォルダ・40行と長い日本語パスを渡し、折りたたみを開いて描く。
`gpu_tests` の既存規則で GPU group の対象となる。利用者の負荷制限により実装担当は cargo を実行せず、
PNG は未生成・未目視・未比較。設計担当が共有 runner で生成し、折り返し・バーとの重なり・チェック欄を目視して
更新指定なしで比較する。選択と既定 OFF、製本との排他、サイドカーの再保存は別の headless 回帰で検査する。

§1.964 のマニュアル画像は `tests/manual_figures/mod.rs` に置き、`ui_snapshot::manual_figures` から読み込む。
`generate_ai_tag_manual_figures` は ignored テストで、通常比較や `UPDATE_SNAPSHOTS` の対象にはしない。
新しい一般語の fixture と本体の純粋な描画部品を使い、1.5 pixels_per_point・品質90で WebP 5枚を
`htdocs/mimageviewer/manual/images/fig-ai-tag-*.webp` へ出力する (§1.976 で区分の狭幅専用を撤去)。区分の fixture と PNG 定義は新しいプルダウンへ置き換える。
UI を変えたら作り直して目で確かめる。コマンド、画像内の全文字列、掲載先は
[§1.964 確認表](ai-tag-manual-figures-964.md) を参照。

§1.946 の実機確認後の配色修正では `auto_tag_metadata_panel_light` /
`auto_tag_metadata_panel_dark`（480×360）を追加する。親テーマ明暗の両方で、情報パネルの
暗色widget配色・実際の手タグ描画・AI区画の暗色スコープを使う。libのpaint検査では
文字コントラスト標準／強めも含め、手タグとAIチップの文字色・背景色の一致、見出しと
区分のコントラスト、親styleへ漏れないことを検査する。
共有チップへの変更で既存 `auto_tag_panel_{light,dark,light_strong,dark_strong}` も更新対象。
実装担当はPNG生成・テストを実行していない。設計担当が生成・目視・通常比較を行う。
AIタグ・内容区分の全描画先と、popup／補完Windowの明暗paint検査の棚卸しは
[配色監査](autotag-946-colour-audit.md) を参照する。

§1.893 の最小幅回帰としてlibの `preferences_context_menu_layout_narrow_pdf_page_snapshot` を追加する。
`preferences_context_menu_layout_narrow_pdf_page` は624ptの環境設定から左ツリーと間隔を除いた
436×700の領域に、Windowと同じ余白・右パネルのスクロールバー・PDF内ページ場面を描く。
本体の純粋rendererを使い、Appや実ファイルは使わない。nextestのgpu groupへ完全名で登録した。
既存の `preferences_context_menu_layout` / `preferences_context_menu_layout_open_with` も更新候補。
PNG生成・目視・通常比較は設計担当が行う。全場面×2幅の配置と操作は別のheadless検査で扱う。
初回差分について設計担当は配置検査の成功とsnapshot 3件の不一致を報告した（新規1件はbaselineなし）。
既定幅の中央揃えと狭幅の注記前の隙間を追補修正した。2回目の実装担当の引き継ぎ時点では、
PNG生成・目視・比較と強化した配置検査は未実施だった。
その後、設計担当（ClaudeCode）が `b91578e54` までのPNG生成・目視・比較を実施し、
配置検査とスナップショットテスト2件、および `ui_dialogs::preferences::` / `context_menu` の517件が成功した。
変異A（項目欄の固定高・中央寄せ）、B（`end_row` 削除）、C（注記のWrap）は各々狙った検査で失敗した。
`open_with` はスクロール位置の違いを含め、一部が約5px移動している（独立レビュー担当の画像観察）。
実機は未確認。独立レビュー: REVISE (P2・P3)、3 回目で対応。
3回目では文字Galleyの行数で複数行を判定し、1.4倍の全場面×2幅の配置・操作検査を追加した。
3回目の実装担当の引き継ぎ時点では、PNG比較と配置/操作・関連テストは未実施だった。
3回目ではPNGを追加・更新していない。その後、設計担当が `ca7dd7500` で
`ui_dialogs::preferences::` / `context_menu` の518件の成功と、スナップショット3枚に差分が無いことを確かめた。
実機は未確認。

§1.363 段5は、環境設定の本体rendererへ固定の読み込み結果を渡す
`ui_dialogs::preferences::operation_script::tests::operation_script_preferences_snapshot_light` /
`operation_script_preferences_snapshot_dark` の2件（560×690）を追加する。App・実ファイル・workerは使わない。
libの2件はnextestのgpu groupへ登録する。設計担当が初回の2枚を生成・目視し、レイアウトの崩れがないと報告した。
自動で動く処理の説明とボタン名の括弧を変更した後も、設計担当が `UPDATE_SNAPSHOTS=1` で再生成し2件成功と報告した。
今回の同一フレーム入力テストの変更では描画・PNGを変更していない。変更後のテストと更新指定なしの画像比較は実装担当では未実行。
下書きの確定・子の確認・ファイル操作の順序・狭い画面の到達性は別の回帰テストで検査する。
同一フレームの入力は `Harness::input_mut().events` にまとめる。kittest 0.37の `.click()` / `key_press()` は
キューの各イベントを別フレームで処理するため、それらを続けても同一フレームにならない。
ポインタのhoverとpressを先に成立させ、トリガーを動かすreleaseとキーを同じRawInputへ渡す。

§1.890 / §1.857 の変更は `prefs-890-857-862-plan.md` を参照。低コントラスト確認の PNG は追加せず、文言と遷移を headless テストで検査する。既定色の4枚は変更なしの見込み。狭幅の折り返しとラベル付きコンボの分離は既存 fixture の比較が必要で、PNG の生成・比較・目視は未実施 (コンパイル禁止の委任条件)。変更が出たものだけ設計担当が生成して目視する。

§1.843 の AI 連携は、既存の `agent_integration_window_{disabled,read,open,organize,records}_{light,dark}`
の10枚を更新対象にする。新しい許可2つと補足、3区画の表示、確認なしで実行する範囲の説明を追加した。
disabled / read は新しいチェックをOFF、open / organize / records はONにして描く。
新しいPNGや登録確認画面の更新は不要。1093×614 / 1366×728、100% / 200%の閉じる操作と末尾への
スクロールの検査は、既存のheadlessテストで全許可ONを扱う。
2026-11-23 に設計担当が更新指定ありで10枚を生成・目視し、更新指定なしの通常比較 (266件) も通った。

同日の `stack_script` 追加では、同じ10枚の許可補足・公開情報・許す操作に、本文の読み書きを含める。
設定許可 OFF では本文を見せないこと、ON でも連携無効なら渡さないことを既存の権限組合せテストで検査する。
環境設定のスタック用ボタンは処理先だけの変更で、表示文言とレイアウトは変えない。
**この追加後の PNG は未更新・未目視で、通常比較も未実施**。上記266件の成功は追加前の記録として保持し、
今回の証拠には再利用しない。生成・目視・通常比較と小画面の headless 回帰は統括へ引き継ぐ。

§1.858 段2・§1.860 は `hover_860_drop_targets_light` / `hover_860_drop_targets_dark`
（350×340）を追加する。App・worker・実ファイルを使わず、本体と共通のツリー行、
サムネイルセル、詳細行の背景描画に固定の落とし先を渡し、通常行／セルと並べる。
強調対象のパスと場所、外部だけの強調、変更時だけの再描画は別の headless 回帰で検査する。
**PNG は未生成・未目視、比較も未実行**。設計担当が共有 runner で対象2件を生成し、
明暗の塗り・枠・文字の判読性と欠け・重なりを確認してから、更新指定なしで比較する。
`integration` の `ui_snapshot::` モジュールは既存の `gpu` group 対象である。

§1.818 段階7のブラウザ連携は、純粋 renderer に固定の worker snapshot と入力文字列を渡す。
`browser818_preferences_light`、`browser818_preferences_dark_long_path`、
`browser818_preferences_unavailable`、`browser818_preferences_processing` の4定義（560×460）を追加した。
App・実環境・レジストリ・フォルダ picker は使用しない。`integration` の `ui_snapshot::` モジュールは既存の gpu group 対象。
PNG は未生成・未目視。設計担当が対象4件だけ `UPDATE_SNAPSHOTS=1` で生成し、欠け・重なり・明暗・長いパスを目視後、通常比較を行う。
設定の採用、worker 完了の回収、場所▼の条件と順序は別の状態／handler 回帰で検査する。

§1.823〜§1.826 の拡張では、環境設定fixtureの定義を更新した。既存の
`fullscreen_in_page_scroll_settings_light_default` / `fullscreen_in_page_scroll_settings_dark_enabled`
は540×220から540×340へ拡大し、滑らかな移動と N 字 / Z 字の移動量の行を加える。
新規に `fullscreen_scroll_then_turn_settings_light` / `fullscreen_wheel_zoom_settings_dark`
の2定義（各540×340）を加え、ホイールの追加2選択の説明を描く。
enabled fixtureは滑らかな移動ON・移動量50%・横優先を使い、既定fixtureはOFF・85%・縦優先を保つ。
**今回のPNGは未生成・未目視で、更新指定なしの比較も未実施**。下記の§1.474の成功記録を今回の証拠として再利用しない。
4件は実snapshot時にGPU rendererを作るため、nextestの `gpu` group 対象として登録する。
設定UIからOKを経た反映と実handlerの操作は別のheadless回帰で検査する。実装・検証状況は
[拡張設計の実装記録](fullscreen-scroll-page-turn-plan.md#11-実装記録)に集約する。

§1.474 のページ内スクロールは、環境設定の3項目を明／暗で描く
`fullscreen_in_page_scroll_settings_light_default`（540×220、27,932 bytes）と
`fullscreen_in_page_scroll_settings_dark_enabled`（540×220、29,450 bytes）、
読み順の小パネル `fullscreen_overflow_panel_reading_order`（720×340、16,461 bytes）を追加した。
既存の `fullscreen_overflow_panel_root` / `fullscreen_overflow_panel_page_turn_on`（各720×440）と
`fullscreen_overflow_panel_root_tall`（720×680）は読み順の行を加えて更新した。
tall は11行すべてを表示し、短い画面の root はスクロールする。
`preferences_viewer_notice_visibility`（560×360）も、同じ設定ページに3行増えた分の
スクロールバーの長さだけを更新した。差は右端の30ピクセル（x=544..551、y=42..47）で本文は同一。
7枚は計285,387 bytes。実装担当が、3項目・説明文・選択表示・戻る・閉じる・tallの全行を実際のPNGで目視し、
設計担当 (ClaudeCode) も新規3枚と root / root_tall を目視して、欠けや重なりがないことを確認した。
`UPDATE_SNAPSHOTS=1` は関係するlibの9件だけに指定し、更新後の通常比較も9/9成功。
integrationの `cargo test --test ui_snapshot -- --test-threads=2` も更新指定なしで259/259成功し、他のPNG変更はない。
行高・制約時の末尾到達・各選択と保存・キー／ホイールの所有は別のheadless回帰で検査する。
製品アプリは起動していない。実行結果と全画像の一覧は[設計書 §7](fullscreen-in-page-scroll-plan.md#implementation-record)に記録する。

入力履歴 popup の表示面テーマ追従（2026-11-14、v5.2.0 の退行修正）は、既存の Dark と同じ純粋 fixture に
`ResolvedTheme::Light` を渡す `search_history_popup_light` を追加する。明るい popup 背景・文字・選択行と
欠け・重なりがないことを目視した。既存 PNG (`search_history_popup_dark` を含む) は変わらない。

§1.764の自動切り出しは `cover_auto_crop_small_100_light` / `cover_auto_crop_small_200_dark` の2枚を追加する。
1093×614、UI倍率100%/200%で、製品と同じ純粋rendererに自動設定ON・手動範囲ありを渡す。
「手動の範囲を解除すると、自動の判定に戻ります。」の全文、固定操作行、画像全体とhandleを実装担当が目視した。
2枚は計165,429 bytes。既存の手動用2枚は更新しない。生成画素のみを使い、App・worker・製品アプリを起動しない。
共有のサムネイル設定を描く `preferences_favorite_view_state_dark` は、新しいcheckboxと説明に合わせ1枚だけ更新した。
620×260、77,887 bytes。実装担当が追加文の全文、後続の文字サイズ等の項目、scrollbarを目視確認した。
独立レビューと外部画像による検出精度の受入れは設計担当が別に行う。検証結果は[表紙範囲設計 §16](cover-crop-plan.md#16-第2段自動の実装引き継ぎ2026-11-12)へ記録する。

§1.764 の手動表紙範囲は `cover_crop_small_100_light` / `cover_crop_small_200_dark` の2枚を追加。
1093×614の物理領域で、200% は546.5×307の論理領域として検査する。2枚は計150,038 bytes。
製品と共通の純粋 Window renderer に生成画像を渡し、App・worker・製品アプリを起動しない。
実装担当と独立 reviewer が、100% の全説明文・画像・handle、200% の初期表示での画像全体・handle・固定操作行を目視した。
200% の補足文は同じ本文を下へスクロールして読む。headless 回帰は本文 clip と handle 全体、補足文への wheel 到達、
各操作の実クリック、無効な範囲の OK 後のエラー表示・DB 不変を100%/200%で検査する。
新規2件の更新後、更新指定なしの `ui_snapshot` 251件が成功。既存 PNG の変更はない。
これは実機の操作感・実 IME・GPU 表示の受入れではない。検証の正本は [表紙範囲設計 §15](cover-crop-plan.md#15-第1段手動の実装と検証2026-11-11)。

§1.732 はフォルダを含む削除の必須確認に合わせ、環境設定の説明文と既存の
`preferences_recycle_bin_delete_confirmation`（560×230、61,954 bytes）だけを更新した。
実装担当と独立 reviewer が全文・折り返し・余白を目視し、欠けや重なりがないことを確認した。
`preferences_folder_edit_restore`（620×680）も再生成して比較し、従来 PNG と byte 単位で一致した。
2件の更新指定なしの通常比較も成功した。純粋な設定描画 fixture で、製品アプリの起動は含まない。
一覧セルのレイアウト・チェック印の描画は変えていない。検証記録は
[フォルダ選択の設計 §7](folder-check-selection-plan.md#7-実装と検証の記録2026-11-10)を参照。

§1.759 は `tests/ui_snapshot.rs::exif_gps_maps_dark` で、製品と共通の EXIF renderer に
固定の撮影位置を渡す。`exif_gps_maps_dark.png` は300×165、12,267 bytesの1枚。
GPS の緯度・経度と「Google マップで開く」の文字欠け・重なりがないことを生成後に目視確認し、
更新指定なしの通常比較も1件成功した。App・worker・製品起動は含めず、ブラウザーも開かない。
写真切替・見開き左右・欠損／不正／非表示・固定の失敗通知は、lib の `gps_maps_panel_*` で
記録用 opener を注入して別に検査する。

3D写真 段C（2026-11-07）は `depth_export_settings_small_dark` /
`depth_export_progress_small_dark` の2枚（1093×614、55,224 / 29,457 bytes）を追加した。
設定の各選択・既定4ループ・固定操作行・タイトル×、進行数と取消の表示を実装担当と
独立reviewerが目視した。`depth_export_small_viewport_keeps_actions_visible_and_reaches_settings`
は1093×614と546.5×307（200%相当の論理面積）でスクロール末尾・固定操作行と
保存／取消／タイトル×の実クリックを検査する。進行表示は短文の自然高を維持する。
純描画fixtureで、App・worker・製品アプリは起動しない。UPDATEなしのdepth関連6/6成功、
既存535枚のSHA-256変更0。実行ログと段C全体の検証は[3D計画 §10](depth-parallax-plan.md#10-実装の段階-codex-への委任単位)に集約する。

§1.730 は共通 modal の Confirm を純粋描画する `caption_delete_confirmation_snapshot` で
`caption_delete_confirmation_dark.png` 1枚を保持する。App・DB・worker は fixture に含めない。
Counting / Deleting の可視性・全 phase の modal、集計取消後の遅着結果、Enter の非確定、Escape と IME、
1093×614 の Confirm のボタン・×は別の headless 回帰で検査する。
設定 catalog の PNG は `preferences_context_menu_layout{,_open_with}.png` の2枚。実アプリ操作の証拠とは分ける。

§1.727の加工内容選択は、製品と共通のWindow描画関数を使うlibの
`effect_picker_default_dark_snapshot`で、既定サイズ860×560の窓（PNGは1000×660）の
`local_adjust_effect_picker_default_dark.png`を1枚保持する。製品の暗色テーマ・
スクロールバー設定・既定フォントを適用し、App・保存先・worker・製品ウィンドウを
構築しない。既存PNGは更新しない。非整数DPI 1.25、製品UI倍率200%、Meiryoの
各条件はPNGを増やさず、全表示名の幅・30pt高・実列数・24passの窓寸法不変と
長名の実paint/clipをheadless回帰で検査する。Meiryoは選択faceの登録と既定との
実字幅差も必須にし、フォールバックによる条件の空振りを許さない。
追加PNGは95,352 bytes。見出し・検索行・長い効果名・列配置・待機中のスクロールバーを
生成後に目視確認した。製品起動・実機確認の証拠とは分ける。

§1.704 の場所メニューは、本体共通のメニューボタン／既知フォルダ行rendererを固定pathの
fixtureから描く `folder_location_menu_dark`（260×230、10,055 bytes）を追加する。
デスクトップ・ピクチャ・ダウンロード・ビデオ・ミュージックの順と文字を目視確認した。
既存 `folder_bar_organize_destinations_toggle`（480×700、82,453 bytes）だけを更新し、
新しい2項目のチェック表示と本文のscrollbarを目視確認した。2枚は計92,508 bytes。
既存のApp fixtureを更新するが、新しいメニューPNGはApp・OSの実フォルダ・workerを使わない。
実際の設定popupの614pt／900ptで、必要なときだけscrollし、wheelで末尾へ到達して
「フォルダバーを隠す」を操作できることと背面へのwheel非伝播をheadless検査する。
並び順・欠損・重複・表示OFFは共通列挙のstateテスト、実フォルダ取得はKnown Folder APIの
専用テストで分ける。更新指定なしの対象PNG比較は成功。製品起動・実機検収の証拠とはしない。

§1.464 のツリー行の貼り付けメニューは、`folder_tree_paste_menu_dark`（有効・Dark）、
`folder_tree_paste_menu_light`（有効・Light）、`folder_tree_paste_menu_disabled_dark`（無効・Dark）の
3枚（各260×130、計14,764 bytes）を追加する。固定のフォルダ行を右クリックし、製品と共通の
popup rendererで「貼り付け」の文字・明暗・無効表示を描く。有効/無効はfixtureの引数で渡し、
App・実環境のクリップボード・ファイルシステム・Shellには触れない。PNGは設計担当が生成し、3枚の文字の欠け・重なりと無効の淡色表示を目視確認した。既存PNGの変更はない。

v5受入B（2026-11-04）の登録確認は`agent_registration_confirmation_small_light`
（1093×614、70,109 bytes）を1枚追加する。実環境・設定ファイル・登録workerを使わない
固定fixtureで製品と共通の確認Windowを描く。本文・設定path・追加する内容・backupの説明・
固定操作行とタイトル×が収まることを生成後に目視した。既存10枚は更新しない。
`cargo test --test ui_snapshot agent_`の更新指定なし通常比較11件が成功した。
100%/200%の40frame geometry不変と長文の末尾到達／操作可視性はlibの専用回帰で検査し、
実アプリ初回クリック・実際の登録ファイル書き換えの証拠とは分ける。

§1.677の種類iconは利用者採択の配色A・既定ON・セル枠左上(4,4)pt・図形20pt＋背景24ptで固定する。
`thumbnail_type_icon_dark/light`の既存baselineはそのまま維持し、今回の仕上げでPNGは更新しない。
比較候補のB/C・色なし・16/24ptはsourceから撤去する。ignoredの`thumbnail_type_icon_write_previews`は残し、
確定仕様のOFF/ON・狭幅・最小32pt・多数badge・代表画像なし・名前200%最大4行・中央bookmark titleを
dark/light各6枚、`target/1677-preview/adopted/`へ明示実行時だけ生成する。過去の比較PNGと混ぜない。
通常のテストではPNG書き出しを行わず、2枚のbaseline比較と純layout・実paint回帰を維持する。
製品起動や実速度測定の代わりには扱わない。検証結果の正本は[§1.677の実装記録](next-release-backlog.md)。

§1.673 のバケツは、lib の純描画 fixture で `bucket_drawn_mask_options_dark`
（250×300、27,771 bytes）を1枚追加する。3ツール共通の基準選択・色差の無効表示・既存の範囲と
漏れ止め／はみ出しを描き、切替後の色差値保持もheadless入力で検査する。
生成PNGを目視し、選択状態と無効な色差表示を区別でき、文字・最下行が収まることを確認した。
既存PNGは更新しない。App・保存worker・製品起動を含めない。
3ツールのhandlerと保存再読込は別のlib回帰で検査する。

v0.7.0 で導入した `egui_kittest` ベースの UI 回帰テストの運用ルール。

§1.663のファイル名幅優先は `thumbnail_filename_width_dark`（460×440）の1枚で、
ON・100%・1行のフォルダ代表画像あり／なし、ZIP、VIDEO表示と名前・評価・長さ・前回位置を保持する。
既存の名前表示fixtureと同じ純粋レイアウト・セル描画を共有し、OFFの既存一覧PNGは更新しない。
設定追加による `preferences_favorite_view_state_dark` のみ更新する。
文字サイズ最小／最大・1〜4行・狭いセル・全形式・四隅とメーターの組み合わせは純粋レイアウト、
明暗×DPIの名前のink・当たり判定はheadless実painter、環境設定で編集→OK→本体配置はheadless入力回帰で検査する。
製品起動や実機検証の証拠とは区別する。
新規一覧52,855 bytesと更新設定ページ75,586 bytes（計128,441 bytes）を生成後に目視し、
形式と名前・評価・長さの分離、設定の説明・既存操作が表示範囲に収まることを確認した。

§1.1120 (2026-12-17): VLM の確認の状態に modal の backdrop を足したため、
`ui_dialogs::vlm_addon::tests::vlm_setup_confirm_snapshot` の `vlm_setup_confirm_dark.png` を更新した。
目視で、ダイアログの見た目は同じで、背面 (以前は白) が backdrop の灰色になっただけであることを確かめた。
`preferences_transfer_*` と `agent_registration_confirmation_small_light.png` は変わらなかった。
親の窓の不透明度・backdrop・入力の止め方は handler-level テスト (`modal_backdrop::test_support::check_child` ほか) で確かめる。

## 目的

§1.925 段Cは `tests/ui_snapshot.rs` の `mangajanai_panel_dark`、
`mangajanai_download_small_light`、`mangajanai_preferences_dark` を追加する。
純描画fixtureだけを使い、App・worker・モデルファイル・製品起動は含まない。
取得画面の1093×614と546.5×307の操作行・タイトル×はgeometryとクリックのテストでも検査する。
実装担当はPNGを生成していない。UPDATE_SNAPSHOTS=1での生成・目視・通常比較は設計担当へ引き継ぐ。

§1.672 の実親移動は `physical_parent_folder_bar_dark`（760×90）の1枚で、
論理親と独立したフォルダ＋上矢印ボタンのON表示を保持する。本体共通のpainterと
folder controls／幅調整／address inputを使う純描画fixtureで、App・実ファイルを開かない。
入力欄も既存IME helperとラベルの関連付けを使う。
設定checkbox追加により既存 `folder_bar_organize_destinations_toggle` だけを更新し、
新規10,592 bytes＋更新81,653 bytes（計92,245 bytes）を目視確認した。他の既存PNGは変更しない。
表示ON/OFF、360pt／1200ptでの入力欄の幅、メニューから表示へ反映、既定へのresetは
headless UI／geometryテストで検査する。製品起動・実機確認とは区別する。

mIV Sound F2a の名称変更では `preferences_effetune_input_limit_dark` と
`preferences_effetune_auto_open_light`、`preferences_effetune_taskbar_narrow_dark` の3枚を更新し、
文字以外の項目・配置を目視確認する。
About の上流2本の著作権と credit は、本体と共用する描画helperを使う
`miv_sound_credits_light`（480×180）と `miv_sound_credits_narrow_dark`（280×180）で確認する。
追加2枚は計40,255 bytes。狭幅の折り返し後にも全文が収まり、製品の起動や実データ操作は含まない。

ローカル AI 説明文のモデル導入 (V1-3b) は `vlm_setup_confirm_dark` (1093×614) と
`vlm_setup_preferences_dark` (600×260) の2枚を追加する。製品と共通の純粋描画を使い、
App・実モデル・HTTP・worker process を起動しない。確認／取得／非対応／完了／長いエラー／取消／削除確認の
7状態は1093×614と546.5×307 logical points (同じ物理画面の200%相当) で、全ボタンとタイトル×の矩形、
各状態の主操作のクリック到達性をheadlessで検査する。追加PNGは計133,451 bytes。
2枚を目視し、本文・注意・ボタン・busy時の無効表示が切れていないことを確認した。
既存 `preferences_search_results` は「AI 説明文」の検索結果が1行増えるため更新した。
旧画像／新画像／diffを目視し、既存4行は同じで追加行だけが差分 (閾値0.6で367px) と確認した。

タグビューの付与時刻（§2.23）は lib の `tag_sort_choices_dark`（320×240）の1枚で、
本体共通の専用3択（正式名・選択中表示）、列ヘッダソート中の無効な短名ボタン、
「タグ付与時刻」列の見出しと日時表示を保持する。App・DB・実ウィンドウを起動しない純描画fixtureを使う。
実際のメニュー・toolbar・facetで通常ソートが出ないこと、列ソート中の無効化と更新操作の維持は
headless UI 回帰で検査する。既存PNGは更新しない。

サムネイル一覧の名前表示（§1.456）は `thumbnail_name_style_multiline_dark`（460×440）の
1枚で、名前150%・最大3行の長い日本語名、フォルダ代表画像あり／なし、ZIP、動画を保持する。
実ファイルやAppを起動せず、本体共通の純粋レイアウトとセル描画へ生成textureを渡す。
既定の一覧セルのPNGは維持し、設定ページ全体の `preferences_favorite_view_state_dark` は
名前の文字サイズ・最大行数の項目追加に合わせて更新する。
明暗×DPIと描画ink／当たり判定の一致はheadless実painter回帰、名前の折り返し・行数削減・
全バッジの非交差は純粋レイアウト回帰で検査し、PNGを条件の全組合せへ増やさない。
生成後に新規・更新の両画像を目視確認した。新規1枚82,937 bytes、更新1枚70,101 bytes、
計153,038 bytesで、文字・説明・最下行が表示領域内に収まることを確認した。

フォルダツリーの現在地 (§1.451) は `folder_pane_location_light` / `folder_pane_location_dark`
の2枚 (420×380) で、本体と共通の行描画を使う。「現在地のみ・フォーカスなし」、
「操作カーソルと現在地が別行・フォーカスあり」、「同じ行・フォーカスあり」を各画像にまとめる。
背景判定の全8状態は純関数のunit testで検査し、現在地同期やworkerをsnapshot fixtureへ持ち込まない。
2枚は計64,747 bytes。生成後に両方を目視し、現在地の薄い背景と操作カーソルの選択背景が
明暗とも区別でき、文字・展開矢印・最下行が切れないことを確認した。既存PNGは変更しない。

Ctrl+G の短い語の拒否 (§1.229) は `global_search_short_term_reject_light` /
`global_search_short_term_reject_dark` の2枚で、単語1つと複数語の表示を保持する。
製品と共通の幅制限付きバッジを hover し、省略されたメッセージの全文も確認する。
App・索引・実ウィンドウは起動しない。

Everything 検索の無効理由（§1.386）は `everything_search_disabled_menu_hover_light` /
`everything_search_disabled_menu_hover_dark` の2枚で保持する。製品と共通の無効buttonを実際にhoverし、
理由本文・disabled状態を検査する。640×180の2枚は代表サイズであり、最小幅を意味しない。
`MIN_INNER_SIZE` はUI倍率で割ってviewportへ設定され、小さい作業領域では最小寸法自体も縮む。
最初の480ptのはみ出しをfixture拡大で避けた判断は誤りだった。共通tooltipを表示可能な論理幅から
枠幅を引いた幅で折り返し、480pt・200%で320pt・小さい作業領域の200%で240ptもgeometry検査する。
文言全文の矩形がviewport内に収まることをLight/Darkで検査し、共通helperの変更時は他のUI snapshotも比較する。
カーソル回避の位置はOSの現在の矢印／Iビーム等に依存させない。Everythingの公開fixtureは
ホットスポットの上／下への物理px寸法を引数で受け、snapshotと倍率geometry検査は `(0, 34)` を明示する。
製品は従来どおり実OSカーソルを計測する。両経路は寸法→アンカー変換とtooltip本文・配色・幅制限を共有し、
テスト検出用の環境変数／Context状態やOSカーソル変更は使わない。
2026-10-20に固定寸法で2枚を再生成し、目視確認した。既存PNGとbyte単位で一致するため画像差分はなく、
更新指定なしのUI nextest全191件も成功。検証ログはEverything計画§20.6を参照する。

egui の描画結果を PNG スナップショットとして保存し、意図しない見た目の変化を
`cargo test` の段階で検出する。「ダイアログの色が変わった」「ラベルが折り返して
レイアウトが崩れた」「テーマ切替で文字が読めない配色になった」などを早期にキャッチする。

**目的外の用途:**

- 機能テスト (値の正しさ、ロジックの挙動) → 通常のユニット/統合テストで行う
- パフォーマンステスト → `bench_scroll` 等のベンチマークで行う
- E2E シナリオテスト → `docs/e2e-smoke-test.md` の Computer Use 手動実行で行う

## ループアニメーションのsnapshot範囲 (§1.1094)

`ui_loop_anim::stage_d_tests::gpu_tests`は5効果（明滅/きらめき/光の走り/色の循環/粒子）のdark 1093×614、light 200%相当と、プリセットメニューdarkの11件を持つ。`ui_loop_anim::export_dialog::tests::gpu_tests`はMP4/GIF設定と置換の3件（`loop_anim_export_mp4_settings_small_screen` / `loop_anim_export_gif_settings_small_screen` / `loop_anim_export_replace_small_screen_200_percent`）を持つ。固定帯・本文・フッターやpickerの到達性は別のScrollLayout/入力回帰でも検査する。

これらのPNG生成/更新と関連テストは統括が担当し、A〜Dの独立レビュー完了が報告されている。経緯とbaseline名は[段C](sns-animation-tool-stage-c-implementation.md)・[段D](sns-animation-tool-stage-d-implementation.md)を参照。既存パラパラ再生/3D写真のPNGは共通化で期待を緩めない。利用者による見た目の確認は確認用ビルド2で扱う。段Eの文書更新では製品起動・PNGの生成/流用を行わない。

## 実行

通常フォルダの既定ページ構成（§1.425）は、本体と共通のチェック項目・説明文を描く
`preferences_plain_folder_spread_light_off` と `preferences_plain_folder_spread_dark_on` を追加する。
400×140 の明暗・OFF/ON を目視確認し、同じ headless fixture でチェック切替も検査する。
2枚は計42,193 bytes。既存 `preferences_viewer_notice_visibility` も更新指定で実行し、
表示範囲内の本文・スクロールバーが従来PNGとbyte単位で一致することを確認した。

```bash
# 通常実行 (既存スナップショットと比較)
cargo test -p mimageviewer --test integration ui_snapshot::

# 意図的に見た目を変更した場合のスナップショット更新
UPDATE_SNAPSHOTS=1 cargo test -p mimageviewer --test integration ui_snapshot::
```

更新後は `tests/snapshots/*.png` の差分を必ず目視確認してからコミットする。
git diff のバイナリ比較では変化の意図 (改善なのか回帰なのか) は判断できない。

音楽ビデオ P4d（2026-10-15）は既存の
`preferences_context_menu_layout{,_open_with}.png` の2枚を更新する。
本体と共通の設定表へ「音楽ビデオを作成」を追加し、確認場面へ一覧／フルスクリーンの音声を追加した。
画像の確認場面では新項目は「対象外」。1枚目の本文は同一で、スクロールバーだけ102px変わる
（範囲 x=604..611 / y=453..466、174397→174395 bytes）。2枚目は新しい1行と末尾への
スクロール位置が変わり、283125px変わる（範囲 x=24..611 / y=5..588、163198→163441 bytes）。
実装担当が更新前後の2枚を目視し、文字の欠け・重なりがないことを検査した。
寸法620×700、2枚合計337836 bytes。新規PNGは追加しない。
非対話の描画fixtureによる検査であり、製品GUIの起動や独立レビュー、実機検収ではない。
テスト件数と変異検証は [音楽ビデオ計画のP4d実装記録](music-video-export-plan.md#p4d-実装記録2026-10-15) を参照。

2026-11-03のv5統合では、ローカルAI説明文と音楽ビデオの双方を含むコードから、
libの `preferences_context_menu_layout_snapshot` だけを `UPDATE_SNAPSHOTS=1` で実行して
同じ2枚を再生成した（各620×700、168,289 / 159,378 bytes）。片親の画像は採用しない。
1枚目に「AI 説明文を作る」と既存の表示・順序・区切り線の操作、2枚目に
「音楽ビデオを作成」（画像の確認場面なので対象外）と「アプリケーションで開く…」内の
外部ツール設定があること、操作列の重なり・文字欠けがないことを目視確認した。
更新指定なしの比較は関連nextestに含めて成功。非対話のheadless fixtureで、製品は起動しない。
統合・検証の記録は [v5統合記録](v5-integration.md) の§11を参照。

閲覧中のページ一覧（§1.340）は専用8枚に加え、unit snapshotの
`fullscreen_overflow_panel_root`で「ページ一覧 [O]」を含む7行の入口を検査する。
行のtouch targetは48pxを維持し、狭い面では共通のscroll／clampを使う。
rootの入口追加で変わったPNGは1枚だけを更新して目視確認し、navigator submenuの基準は維持する。
これはnext-tile側の統合前の検証履歴。2026-10-27のmaster取り込み後は、共通overflowの
行高・行間修正と一覧入口を併せて比較する。再生成したRoot／RootTall／PageTurnOnは親担当が
実PNGを目視し、先頭の構成編集、次のページ一覧[O]、既存のページめくり／スライドショーを確認した。
Tall fixtureは10行×48ptにviewport高608ptが必要なため600→614へ調整した。
600ptで8ptスクロールする製品layoutは正しく、製品layoutは変更していない。
overflow panel8件は成功したが、同時実行のF11 fixture1件は失敗。guide2枚も再生成・目視確認済み。
後続のF11診断では実child 340×420／inner 326×372の全域に不透明BLACKを確認した。
固定canvasを前提にしたfixtureを、同passの実Area採取と独立した大きなWHITE背景に対する
全域BLACKの検査へ修正した。r7の1372件中1371 passed／1 F11 fixture failedを経て、
F11だけの最終focused検証は2 passed／0 failed、コンパイル込み95.47秒。
full rendererのPrime→Apply／SettleのBLACK・期限終了後のoverview復帰と、既存placement境界の
`ctx.run_pass`内でlive fake hostを渡して実`step()`がSettleへ進む検査を分ける。
実`IsWindow`がfake hostを無効化するheadlessの制約を明示し、実HWND遷移の検証と混同しない。
製品変更・新しいtest seam・Settle強制代入は行わず、既存deadlineだけをfixtureで設定する。
r7の他1371件は再利用し、focused 2件との重複合算や一度の1372件全成功は主張しない。
統合後の部分結果と未完了事項は[一覧設計書§25.5](detached-book-page-overview-plan.md#255-追加の部分検証と画像確認2026-10-27検証中)へ記録する。

音楽タイムラインの調・低域音量（鍵盤設計§14、2026-10-14）は、libの純ラスタ描画で
`timeline_bass_partial_raster`（240×80）と`timeline_key_states_raster`（660×80）を検査する。
前者はベース高さの低域音量化とKey既定色の灰色化で更新（変更2798px、範囲x=8..207/y=23..39）。
計算済み側のベース色と未計算側の灰色、上段波形が保たれることを更新前後のPNGで目視確認した。
後者は新規で、未計算／計算済み調なし／C長調を横並びにし、前2つの灰色と推定調の色を確認する。
新規PNGの説明ラベルも本体と同じ`ui_fonts::configure_fonts`で描く。
第3段階時点の2枚の合計は9336 bytes（1544＋7792）。実アプリ・Appの起動は行わない。

音名配色と音楽メニュー（鍵盤設計§15、2026-10-14）は、上記2枚の音名色を更新する。
C=赤と暗い音名だけの明度補正を鍵盤・ベース／調で共有する変更による。
上段の波形や未計算／調なしの灰色は維持する。
`music_overflow_hud_normal`（820×300）と`music_overflow_hud_narrow`（320×300）は
本体と共通の純粋な上部HUD描画を使い、「…」・Row・タイトル・閉じる操作が重ならないことを確認する。
`music_overflow_panel`（820×300）は共通overflow surfaceの「音名の色」の2択と選択中表示を確認する。
これら3枚は本体フォントを設定したlib harnessで生成し、App全体をsnapshot対象にしない。
実入力回帰は別のdisposable App fixtureで本体の`render_fullscreen_viewport`を通す。
第4段階の既存2枚は計9343 bytes（1544＋7799）、新規3枚は計46877 bytes、5枚合計56220 bytes。
既存2枚の変更はベース音の1820px（x=8..147/y=23..35）とC長調の3400px（x=424..623/y=47..63）だけ。
更新前後と新規3枚を目視確認し、波形・灰色の保持、文字表示、HUDと操作の非重複を確認した。
実行結果は鍵盤設計§15.6へ記録する。

第4段階の追加レビュー修正（鍵盤設計§15.7）は、共通パネルの行間3pxを高さ算定に含める。
`fullscreen_overflow_panel_root`（720×440）と`fullscreen_overflow_panel_navigator_submenu`（720×440）、
`music_overflow_panel`（820×300）は、基準画像を変更せずに通常比較で候補PNGを生成し、
更新前に左右比較を目視した。不要なbarが消え、パネル高がそれぞれ15／12／3px増え、
最終行と選択行が切れずに収まる。行間・文字・HUDは維持する。
3枚の変更は9883／10231／2883px、新しいbytesは29893／15285／22472。
通常幅／狭幅の音楽HUD画像は変更しない。確認画像と統計は`target/review-fixes-validation/`に保存する。
`spread_shift_hud_{resolved,unresolved}_{normal,narrow}_{light,dark}`の8枚も、
更新前の左右比較で目視確認した。本文は同じ自然な高さを保ち、余分な下部空白を除いて
パネル高を348→282pxへ縮める。差分はy=338..411の下端だけで、本文・marker・disabled表示・
チェック欄は一致する。normalは各26832px、narrowは各18792pxが変化し、画像寸法とbytesは維持する。

pitch-labのmaster統合では、上記P3の高さ・行間修正をmasterの共通実装へ統一する。
本文の行間は0、固定行高48ptで計算し、音楽の2択も同じ計算と
`test_ui::scroll_layout::ScrollLayout`の収まり／実入力による末尾到達検査を使う。
上記P3の画像説明は統合前の履歴。静止画Root／Navigatorと見開き調整HUD8枚はmaster側PNGを採用し、
以後の通常比較で維持を確認する。音楽パネルの更新前後は目視確認し、変更は鍵盤設計§15.8へ記録する。

本別見開き調整 (§1.364 D2) は`spread_shift_hud_{resolved,unresolved}_{normal,narrow}_{light,dark}`の
8ケースを定義する。normalは720×500、narrowは320×480。実HUDの調整submenuと調整の印を
使い、resolvedの基点jump・解除・全体checkboxの到達性を確認する。unresolvedはjumpのみ無効にし、
保存済み調整の明示解除を維持する。fixtureの操作は保存や製品起動を行わない。
基準PNGの生成・目視確認・実行結果の記録は検証ownerの担当で、テスト定義の追加だけで完了扱いにしない。

詳細一覧の名前色 (§1.346) は `details_name_colors_*` と `details_name_color_settings_*` の
Light／Dark × 標準／強い、計8枚を保持する。前者は六分類・長い日本語名・hover・選択・チェック・
切り取り・選択情報バー・カスタム・OFF、後者は本体と共通の環境設定表・比・警告・強い固定色を描く。
`cut_item_appearance_light/dark` は名前が不透明、他列とプレビューが薄い境界を合わせて確認する。
名前色の追加8枚は合計1,157,523 bytes (約1.10 MiB)。一覧620×580、設定表760×800で全項目を収める。
`preferences_favorite_view_state_dark` は同じページ全体を縦スクロールするため、名前色表を追加すると
スクロールバーのつまみが短くなる。既存本文が変わらないことを差分画像で確認して期待画像を更新する。

外部ツールの `{file_list}` (§1.329) は `external_tool_file_list_help_light/dark` と
`external_tool_preparing_light/dark` の4枚を追加する。本体と同じ記法説明・準備中の件数・
キャンセルボタンを描き、アプリの起動や外部プロセスの実起動は行わない。

環境設定の位置復元 (§1.365) は `preferences_restore_position_light_on` と
`preferences_restore_position_dark_off_narrow` の2枚で、本体と共通のチェック項目を描く。
既定 ON のライト表示と、OFF のダーク表示・狭い幅での折り返しを確認する。

本のページ一覧 (§1.340) は `page_overview_light/dark`、
`page_overview_narrow_light/dark`、`page_overview_rtl_dark`、
`page_overview_white_companion_dark`、`page_overview_eight_columns_dark`、
`page_overview_twenty_columns_dark` の8ケースを定義する。通常は600×420、狭幅は200×440、
8列は960×480、20列は2200×440。初期8列と上限20列を実際に描画し、通常／狭幅は
最小セル幅で実効列数が減ることも確認する。Light／Darkは親のテーマを表し、一覧自体は
共通rendererのchild Uiに`os_theme::apply_dark_ui`を適用して常に黒ベースにする。
親visuals／Contextの両theme style／theme preferenceの不変と強い文字コントラストの維持はunitテストで検査する。
本体と共通のrendererで固定ヘッダ・戻る・列数・番号／短名・現在ページとcursor・
placeholder／失敗セル・RTL順・白紙／表示余白の補助表示を描く。
fixtureはApp・実ファイル・workerを使わず、全ページ生成や製品起動を行わない。
取消／選択／wheel消費と小面の戻る到達性はheadless handlerテストで別に検査する。
PNG生成・目視確認・実行結果の記録は検証ownerが担当し、定義追加だけを実行済みと扱わない。
2026-10-27のmaster統合では、構成採用後の可視実items順とhiddenを一覧へ反映する。
白紙補助annotationは`None`のまま未接続で、白紙fixtureの描画はadapter契約の検査に限る。
Selectは既存照合の全通過でClosed→既存landing一回とし、Checking後許可・拒否や同期拒否でも
一覧を再openしない（一覧設計書§25.1追補）。この遷移はPNGと別のhandler回帰で確認し、
以下はgate導入前の画像更新・部分検証の履歴。現行gate導入後の指定自動検証成功は一覧設計書§25.6へ記録する。
初回`ui_snapshot`全件は203 passed／overview8件の画像差分。8枚の候補は親担当がすべて目視し、
geometry・背景・列数・RTLの保持を確認した。`ui-overview-update`は8 passed／8枚再生成、
コンパイル込み143.17秒。dark／eight columns／narrow lightの実PNGも親担当が追加で開き、
確認済み候補との見え方の一致を確認した。更新指定なしの`ui-snapshot-final`全件比較はexit 0、
211 passed／0 failed／0 ignored、コンパイル込み87.60秒。ここまでは通常／test-script check後の変更は
test-fixtureの診断だけだった。その後coordinatorは、受理済み移動を保持し、既存barrierの
Turning／Completing中だけ新規overview入場を拒否する新手順2を採択した。旧選択肢2の即退役ではない。O／HUD／ring／padは
同じavailability／open受付を使い、完了後にもう一度操作する。入場要求の保留・replay・新取消は作らない。
`app/page_overview.rs`の既存gate変更後にも全UI snapshotを通常比較し、211 passed／0 failed／0 ignored、
コンパイル込み135.37秒・テスト実行30.65秒で成功した。前回再生成した13枚はそのままで追加再生成はない。
新規O回帰2件、関連lib 1374件も特定除外なしで成功し、指定自動検証は完了、未merge。
最新の条件・件数と独立レビュー／full-lib／build-dev／実機確認の引継ぎは一覧設計書§25.6に記録し、
自動検証成功をこれらの受入まで完了したとは扱わない。
同frameのfront pointer captureをprimary終端／一覧／通常canvasで共有するmaster合流には、
old-owned releaseを取り逃さない3surfaceの実renderer回帰を追加した。追加時点の記録は§25.3、
その後の実行結果は§25.4へ記録する。PNGやテスト追加だけを入力終端の成功証拠にはしない。

TILE11の右ドラッグ／gesture認識とX長押しguideの接続漏れは、一覧rendererのearly returnが
共通入力・overlayを飛ばしたため、labelのpure testや`draw_page_overview`単体snapshotでは
検出できなかった。これらの検証とは別に、通常fullscreen／メイン内閲覧／active detachedの
実rendererへ入力を注入し、認識→paintされたguide→許可／禁止slotのreleaseまで検査する。
中ボタン短押し、primary取消／suppression終端、F11 stepとprime black frameの描画抑止も
共有境界の回帰に含める。passive Aとactive Bでmode／集合が異なる場合は、Aのimmutable
実行可能集合に基づくlabelを確認する。製品起動を伴わないheadless renderer回帰で補い、
App全体のsnapshotへ置き換えない。実数・結果は[一覧設計書§23](detached-book-page-overview-plan.md#23-一覧で省略された共通入力案内の接続tile112026-10-13)に記録する。

音響調整のタスクバー表示 (§1.378) は既存の`preferences_effetune_input_limit_dark` /
`preferences_effetune_auto_open_light`と、追加した320px幅の`preferences_effetune_taskbar_narrow_dark`で確認する。
本体と共通の描画helperを使い、既定ONのcheckbox、明暗の文字コントラスト、狭幅での折り返しと到達性を検査する。
native caption / taskbarの実Shell表示はこれらegui PNGの範囲外であり、利用者の実機確認で確定する。

2026-10-13の表示・前面化専用ボタン (§1.378) は`effetune_show_only_active_tooltip_dark`と
`effetune_show_only_inert_tooltip_light`で確認する。本体と共通のbutton/tooltip helperを使い、
点灯はDSP状態、操作は表示・前面化、hideは×という説明の折り返しと明暗コントラストを検査する。
App全体やhostを構築せず、単純な描画fixtureで生成する。2枚の基準PNGは目視確認済み。

画像folder→ZIP (§1.242 G) は `image_folder_zip_{notice_small_light,confirm_small_200_dark,
copying_small_light,result_small_dark}` の代表4枚を保持する。製品と共有する純粋なmodal描画を使い、
1093×614の長い日本語path・確認本文・進捗・結果と固定操作行を検査する。
`image_folder_zip_small_viewport_controls` は案内・準備・先行保存待ち・確認・画像保存・保存確定・
表示反映・成功・失敗の9phase × 2画面（1093×614 / 1366×728）× 100%/200% × Light/Dark、
計72条件で確定/取消/閉じる・タイトル×のviewport内矩形を確認する。全条件へPNGを増やさない。
代表4枚は合計388,195 bytes（約0.37 MiB）。生成後に全4枚を目視確認した。
App、変換worker、製品起動、実IME入力はこの純描画検査に含めない。

§1.482段Dは`tests/ui_snapshot.rs`の`ai_failure_feedback_hover_small_light`の1枚（1093×614）で、
本体と同じtoast actionのhover詳細を確認する。固定分類・エラー番号・画面/処理番号・ページ/寸法・観測日時だけの本文で、
hoverと明示クリックのコピーが同一であること、hoverだけではコピーしないこと、100%/200%の通知矩形が
画面内に収まることをheadless回帰で別に検査する。新しいdialogやviewportを作らず、既存の暗色tooltip helperを使う。
PNGは生成後に目視確認する。libの`ai_failure_feedback_hover_and_explicit_copy`は操作/コピー検査を保持し、PNG比較はintegration側だけが所有する。実ORT/GPU障害や製品起動の証拠とは区別する。

tooltip位置がカーソル画像寸法に依存するfixtureは、実デスクトップの`GetCursorInfo/GetIconInfo`を呼ばない。
integrationの`SNAPSHOT_CURSOR_EXTENT_PHYSICAL`（上0・下34 physical pixels）を明示して本体共通helperへ渡す。
enabledな暗色tooltipには`hover_tip_dark_with_cursor_extent`、disabled tooltipには既存の同等helperを使う。
製品の実カーソル寸法対応は維持する。§1.482の旧lib PNGは実寸/取得不可fallbackの差により
本文が同一でもtooltip全体が16px移動した。基準画像の単純な再生成や許容差拡大で済ませず、外部入力を固定する。

§1.482の前回終了通知は短い要点を常時表示し、「詳細（報告用）」は既定で畳む。
libの`previous_run_notice_{small_light,small_200_dark,observations_small_light}`は畳んだ表示、
`previous_run_notice_checkpoint_small_light`は展開した詳細と固定操作行を検査する。
要点・詳細見出し・操作行はScrollAreaの外、詳細本文だけがスクロールする。
常時表示の要点を優先するため、展開した詳細は要点と見出しを引いた残り高さを使う（本文だけの従来の45%要件とは分ける）。
明暗・小/大画面・100%/200%で折り畳み中の全文コピー、展開後の操作可視性、末尾到達後の操作行固定を検査する。
日時fixtureはUTC+09:00の数値オフセットを注入し、OSのタイムゾーンや現在日時に依存させない。

§1.995 パラパラ再生は、製品と同じ `ui_flipbook` renderer の fixture を使う
`tests/ui_snapshot.rs` の `flipbook_paused_controls_small_screen` と
`flipbook_preparing_small_screen` の 2 面を追加する。
1093×614 で一時停止中の操作バー・情報、準備中の進捗とキャンセル、閉じる操作の到達性を検査する。
fixture は App・ファイル読み込み・worker を起動せず、生成 texture の寿命は Context が所有する。
PNG の生成・目視・通常比較は設計担当の共有 runner で行う。実装担当はテスト定義のみ追加し、PNG は未生成。
入口追加により既存 `ui_tools_menu::tests::tools_menu_snapshot_dark_and_light` の
`tools_menu_dark` / `tools_menu_light` も更新対象になる。

§1.995 の MP4 / GIF 書き出し (§22) は、製品と同じ `ui_flipbook/export.rs` の renderer を
`draw_flipbook_export_snapshot_fixture(ctx, progress)` から呼び出す。
`tests/ui_snapshot.rs` の `flipbook_export_settings_small_screen` と
`flipbook_export_progress_small_screen` (いずれも 1093×614) を追加し、
設定・見積もり・出力先とファイル名・「書き出す」と、進捗・キャンセル操作が見えることを確認する。
§24 の設定画面は既存の `flipbook_export_settings_small_screen` を更新し、
保存先・テンプレート・同名処理を本文の ScrollArea に置き、エラーと操作行を外に置く。
本文末尾へのホイール到達と固定した操作行は handler-level の回帰でも検査する。
「書き出し...」を加える既存 `flipbook_paused_controls_small_screen` と、
準備中は同じボタンを無効で表示する `flipbook_preparing_small_screen` も更新対象。
fixture は App・実ファイル・読み込み worker・エンコーダを起動しない。
実装担当は PNG を生成・更新せず、設計担当が共有 runner で生成・目視・更新指定なしの比較を行う。
再生入力の遮断・Esc の両配送と discard・取消後の成功 / 失敗 / 取消の採用は handler-level の回帰で別に検査する。

§1.995 の AI 拡大 (§23) は、同じ renderer の `draw_flipbook_ai_snapshot_fixture(ctx, preparing)` で
`flipbook_ai_controls_small_screen` (ON) と `flipbook_ai_preparing_small_screen` を追加する。
OFF は既存の `flipbook_paused_controls_small_screen` を更新し、操作バーの切り替えと、
AI 拡大中の進捗・キャンセル・予想の残り時間を 1093×614 で検査する。
元に戻す準備ではキャンセルのボタンを出さず、残り時間も出さない。
残り時間を含む fixture は経過時間と済んだ数を固定し、実際の時計・AI モデル・読み込み worker を使わない。
PNG の生成・目視・通常比較は設計担当の共有 runner が所有し、実装担当はテスト定義のみを追加する。
コマ除外後の位置保持、作り直し中の入力遮断、AI 拡大中の Esc が再 pass で再生画面を閉じないことは
純粋関数 / handler-level の回帰で検査する。

## ディレクトリ構成

§1.341の両端配置は環境設定`preferences_singleton_spread_placement_setting*`と本別HUDの
`singleton_spread_endpoint_popup_{on,off}_{light,dark}`でON/OFFの実効表示・灰色・説明を保持する。
操作時の保存値非変更とOFF復帰はheadless入力回帰で検査し、PNGを機能証明の代わりにしない。

```
tests/
├── ui_snapshot.rs              # 全スナップショットテストの定義
└── snapshots/                  # 期待スナップショット PNG (コミット対象)
    ├── smoke_label_and_button_light.png
    ├── smoke_label_and_button_dark.png
    ├── susie_diagnostic_*.png    # Susie プラグイン診断 UI
    ├── changelog_markdown_*.png  # 更新履歴 Markdown の整形描画
    └── ...
```

## 設計方針

### 1. 再利用可能な UI 関数として切り出したものを対象にする

`App` を丸ごと構築するスナップショットは書かない (状態の組み合わせ爆発でメンテが
破綻する)。代わりに、以下のような純粋な描画関数を対象にする:

- `ui_susie_diagnostic::render_diagnostic(ui, status, plugins)`
- `changelog_markdown::render(ui, body)` — 更新履歴 Markdown サブセットの整形描画
- 必要に応じて `ui_helpers` などから切り出した整形系関数

UI コードをスナップショットしたい場合は、まずロジックを `fn foo(ui, args) -> ()`
の形に切り出してから、その関数を `test_ui::builder().build_ui(|ui| foo(ui, ...))`
でラップするのが基本パターン。

### 2. ハーネスは `tests/ui_snapshot.rs` 内のヘルパーを使う

- `snapshot_with_theme(name, theme, build_ui)`: 任意 UI + テーマ指定（文字コントラストは標準）
- `snapshot_with_theme_and_contrast(name, theme, contrast, build_ui)`: 任意 UI + テーマ + 文字コントラスト指定
- `snapshot_with_ui_font(name, settings, build_ui)` (Windows): 任意 UI フォント + 縦位置補正指定
- `snapshot_diagnostic(name, status, plugins)`: Susie 診断専用

これらはすべて `install_app_fonts()` を呼んで、本体と同じ `ui_fonts::configure_fonts()`
のフォント fallback (YuGothM / meiryo / msgothic + 記号・絵文字補完) を登録する。
豆腐化したスナップショットは「描画が崩れている」のか「フォントが無いだけ」のか
区別できないため常に登録する。

通常文字・薄い文字・ボタン状態の配色を変える場合は、Light / Dark の標準 snapshot に加えて
`TextContrast::Strong` の Light / Dark snapshot も更新し、背景色まで意図せず変わっていないことを
目視確認する。

UI フォント経路を変更する場合は `custom_ui_font_meiryo_bold_alignment_dark` に加え、
`recommended_ui_font_*_alignment_dark` (BIZ UDPGothic 9pt / Meiryo 10pt /
Meiryo UI 10pt) も更新し、通常文字、ツールバー専用 family、日本語 / CJK / 記号
fallback の縦位置を確認する。9/10pt は 96 DPI の typographic point を egui logical
point へ換算して描画する。同じ snapshot の「動画・音声 HUD」は `x1`、`Norm`、`0.0dB`、
再生時間を `miv-hud-text` で描き、選択フォントを変えても字面・位置が変わらないことを確認する。

Windows の integration / lib UI テストは共通 `tests/support/ui_harness.rs` の builder を使う。
`tests/ui_snapshot.rs` では `test_ui::builder()`、lib では `crate::test_ui::builder()` を入口とし、
raw `egui_kittest::Harness::builder()` / `Harness::new()` へ戻さない。
製品と同じ `DX12 | VULKAN` mask (`src/wgpu_backend_policy.rs`) を要求し、製品が使わない
WGL context の初期化を避ける。`WGPU_BACKEND` による mask 上書きも製品と同様に無効。
CPU adapter 優先 / predictable rendering / lazy 初期化は従来どおりで、各 Harness の
Device / Renderer は独立し、並列性と画像比較は維持する。非 Windows の設定は変更しない。
背景と採取 stack は [GPU snapshot 調査記録](ui-snapshot-gpu-investigation.md) を参照。

### 3. サイズは固定

高さを計算で決めるパネル・popup・メニューでは、`item_spacing`・separator・padding・
Frame の margin を式へ含めるか、該当する間隔を 0 にする。`show_rows` の引数は
spacing を含まない行高であり、Grid が gap 込みの slot を所有する場合は親の縦 spacing を 0 にする。
折り返す本文は固定の行数だけで高さを見積もらない。

`tests/support/scroll_layout.rs` の共通 helper（lib は `crate::test_ui::scroll_layout`、
integration は `test_ui::scroll_layout`）で、十分な高さでは `HeightExpectation::Fits` により
`content_size.y <= inner_rect.height()`（丸め許容は1物理pixel）・offset 0 を検査する。
高さ不足では `HeightExpectation::Scrolls` と、実際の wheel 等の入力後の
`assert_scrolled_to_end` で末尾の到達性を検査する。screen/panel 内の viewport も併せて検査する。
採取値は最終描画 pass の `ScrollAreaOutput` を使い、offset を直接書き換えて成功扱いにしない。
**snapshot は見た目の記録であり、スクロールの要否の検査にはならない。**

デフォルトは 480 × 360 px。理由:

- サイズ可変だと差分検出が過敏になる (描画誤差の累積)
- 小さすぎるとラベルが折り返しで消えて検出不能になる
- 大きすぎると PNG が肥大化してリポジトリが重くなる

起動時ダイアログの小画面回帰は例外として **1093×614 / 1366×728 logical points** を使う。
`startup_dialogs_small_viewport` は App を構築せず、本体と共有する Modal/Window 描画関数を
固定フィクスチャで呼び、本体のUI倍率100%/200%を固定画面へ適用する。
27状態×2サイズ×2倍率の108ケースすべてで、固定操作行の全ボタンとタイトル×を、
viewport/clip内の矩形・hover・mouse clickで検査する。到達性はこのgeometry検査で保証する。
Remote reader再接続、起動時書庫変換の各phase、disabled変換も含む。
共通本文の別の回帰検査で、小/大画面の100%/200%における長文の本文高（viewport高の45%以上）と
短文の自然高への縮小も確認する。操作ボタンだけ可視でも、本文が不必要に小さければ失敗する。
幅200ptへ縮めたWindowの長い操作ボタンと復元一覧の説明の折り返しも、100%/200%で
固定操作のviewport/clipを検査する。本文高は縮小後の実割当高を測り、操作行を含めない。
PNGは初回設定/書庫変換確認の1093×614・100%/200%の代表4枚と、
意図的に更新した変更点の100%・2サイズの2枚だけを保持する。
ほかの状態/サイズ/倍率にはsnapshot呼び出しもbaselineも増やさず、geometry検査を維持する。
対象と除外を [起動時画面の監査](startup-dialog-small-screen.md) に列挙する。
長いエラー文・ネットワークパス・全バージョンの累積告知を含める。
初回設定のクリック到達性と IME-safe Enter / Esc は `--lib first_setup` の回帰テストで検査する。
表示後の縮小/拡大は、同じContextを1920×1440→1093×614→1920×1440→1093×614と変更し、
全27状態の固定操作とタイトル×を最大2frame後に検査する。初回設定は本体フォントで見出しも
検査し、最終layout pass内でResponseを採取する。Context::run終了後のread_responseはdiscard
されたpassのwidgetを優先し得るため、過去passの矩形を現在の描画として検査しない。
通常の2passでは縮小したframe内に収まり、pass予算1の検査は強制frameを足さずrepaint scheduler
だけで再配置/hover/clickへ到達することを確認する。追加PNGは作らず代表6枚の比較を維持する。
実アプリや認定端末での観測とは区別する。ダイアログの設計要件は CLAUDE.md の
「ダイアログ (egui::Window)」節を参照。

### 4. 文字列や色のリテラルはフィクスチャに集約

複数テストで共通するプラグイン情報などは `*_fixture()` ヘルパー関数に切り出す。
同じ入力・別テーマのようなパターンで一貫性を保つ。

## 新しいスナップショットテストを追加する手順

1. 対象の UI コードが `fn(ui: &mut egui::Ui, ...)` の形になっていることを確認。
   そうでなければ先に `ui_*` モジュールに切り出す (ui_susie_diagnostic.rs を参考に)。
2. `tests/ui_snapshot.rs` に新しい `#[test]` を追加。
3. `UPDATE_SNAPSHOTS=1 cargo test -p mimageviewer --test integration ui_snapshot::` で PNG を生成。
4. 生成された PNG を目視で確認 (想定通りの描画か)。
5. PNG と `.rs` の変更を一緒にコミット。

UI を変えたブランチの独立レビューでは、該当の PNG (切り替えのある画面は各状態) をレビュー担当に画像で渡し、
コードを読む前に画像だけで「各部品が何をするか・どこに効くか」を書かせる。手順とチェックリストは
[ui-review-checklist.md](ui-review-checklist.md) (2026-12-19)。レビューで使う状態の画像が無ければ、ここの手順で撮る。

## リポジトリサイズ管理

PNG の容量は画面サイズや文字量によって変わるため、追加時に枚数と合計容量を確認する。
画面サイズ・倍率・状態の組合せはgeometry/操作の検査を中心にし、PNGは見た目を確認する
少数の代表画面へ絞る。起動時ダイアログは上記6枚を保持し、108条件へPNGを増やさない。
肥大化してきた場合:

- サイズを縮小 (例: 480×240 に変更)
- 冗長なテーマ差し替え分の統合 (Light / Dark のうち代表 1 枚のみ残す)
- git LFS 化 (最終手段)

## CI での扱い

現時点では CI 環境を持たないためローカル実行のみ。将来 GitHub Actions 等で
自動化する場合、Windows runner が必要 (本体と同じ Windows フォント fallback を登録するため
`C:\Windows\Fonts\*.ttc` を参照している)。Linux runner に移行する際は、
CJK フォントを自前で vendored するか `Noto Sans CJK` をインストールする必要がある。

## 既知の制限

- **フルスクリーンビューポート** (eframe の `show_viewport_immediate`) の単体
  スナップショットは現状対応外。メインビューポートと別管理のためハーネスで
  扱いづらい。必要になったら `Harness` の `run_steps` を複数サイクル回す方式で
  試す。
- **実ファイルの読み込みを伴う画像 UI** (グリッドセル等) は、この純描画 harness の対象外。
  読み込みを行わず固定の生成 texture を渡す純描画は検証できる。別バージョンの一時表示は
  `src/ui_fullscreen.rs::tests::similar_preview_navigator_snapshot_dark` で geometry と navigator
  paint を共有し、本文の clip と可視範囲枠を確認する。App・worker・native GPU の検証とは区別する。

## integration test と lib unit test の使い分け

`tests/ui_snapshot.rs` は外部の integration test なので、lib crate が公開する
`mimageviewer::*` の pub API だけを利用できる。現在の `src/lib.rs` は実際の `app`
module を含み、実行ファイルは薄い入口である。ただし `app` module は非公開で、
`App::draw_local_adjust_*` のような `pub(crate)` 関数は integration test から直接呼べない。

crate 内部の純粋な UI 描画をスナップショットしたいときは、**lib unit test
(`src/<module>.rs` 内 `#[cfg(test)] mod`) の中で `crate::test_ui::builder()` を使う**。
これは App 全体を構築する snapshot を許可するものではなく、対象は上記の純粋な描画関数とする:

```rust
// src/ui_adjustment_panel.rs::local_adjust_segmentation_tests 内
#[test]
fn local_adjust_panel_snapshot_empty_layer_list() {
    let mut fonts_ready = false;
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(280.0, 200.0))
        .build(move |ctx| {
            crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
            if !fonts_ready {
                crate::ui_fonts::configure_fonts(ctx);
                fonts_ready = true;
                ctx.request_repaint();
                return;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                super::draw_local_adjust_layer_list(ui, /* args... */);
            });
        });
    harness.run();
    harness.snapshot("local_adjust_panel_empty_layer_list");
}
```

スナップショットは **同じ `tests/snapshots/<name>.png`** に保存される (integration test と
lib unit test でディレクトリ共有)。**`UPDATE_SNAPSHOTS=1`** も同じ:

```bash
UPDATE_SNAPSHOTS=1 cargo test -p mimageviewer --lib local_adjust_panel_snapshot
```

実例: `src/ui_adjustment_panel.rs::local_adjust_segmentation_tests::local_adjust_panel_snapshot_*`
(5 件、補正レイヤーパネル + レイヤーリスト UI)。


§1.402 の通知時間設定は `notification_duration_preferences_light_standard`（480×115）と
`notification_duration_preferences_dark_short_narrow`（260×145）で、本体と共通の全体設定helperを描く。
3択の選択状態・狭幅の補足文の折り返しを確認する。App・実製品の起動は含めない。
2枚は計35,683 bytes。生成画像を目視確認し、更新モードを外した通常比較も2件成功した。

§1.683 の本棚管理は、App を構築せず製品と共通の Window / 本文 renderer を描く。
既存 `book_manager_numbered_dark`（900×600、名前順6冊）を更新し、
`book_manager_manual_light`（1093×614、手動順21冊）、
`book_manager_saving_small_dark`（547×307 PNG、1093×614・200%相当の546.5×307論理領域）、
`book_manager_unsaved_light`（700×460、1冊）、
`book_manager_readonly_dark`（700×460、順序読取異常・名前順6冊）を追加した。
各行の通常サイズ↑↓と端の無効化、方式ボタン、保存中/未保存/読取警告の明暗、
短い状態表示の固定枠、名前欄と右端scrollbarの非重複を全5枚で目視確認した。
合計428,180 bytes（約0.41 MiB）。製品起動・実IME・実保存をこのPNGの証拠にはしない。

`saved_group_number_ui_tests` の標準geometryは2画面×実効倍率2通り×5状態×5冊数の100条件で、
実wheelによる末尾到達・最終矢印と方式ボタンのclip/viewport内配置・可視行だけの描画を検査する。
21冊/255文字名/深いrootを使う6条件はnative pixels-per-point 1.25/1.5/2.0を実際に設定し、
546.5×307と折り返す350×460で物理pixelとGUI rounding後の行間隔・末尾到達を検査する。
各行は宣言したslotを先に予約し、自然な本文の上限と隣接行の実stepを別に検査する。
番号は先頭20冊、pinは保存なし/Manual/保存済みNameのresolver結果の部分列として検査する。
実Enterで同じ本をviewport外へ18回移動し、最初の保存で最後の可視行を動かす境界も検査する。
これらは状態表示のために本文の位置を変えず、組込scroll_toを即時適用してfocusを維持する回帰である。
閉じた管理の保存中再表示は共有描画の実pointer clickで検査する。
integrationの `book_manager_window_close_and_mode_controls_in_small_viewport` は12条件で×と方式ボタンを検査し、
geometryの全組合せへPNGを増やさない。
更新モードを外した `ui_snapshot` 全224件の通常比較も成功した。

検索欄の入力履歴（§1.756、2026-11-11）は、本体の共有部品を使う
`toolbar_pinned_search_history_light`（560×100）、`search_history_popup_dark`（440×240）、
`folder_address_history_light`（560×120）の3枚を追加した。計18,852 bytes。
既存の常設欄2枚・Everythingバー3枚・フォルダバー設定/整理先3枚・フォルダバー配置10枚、
計18枚を更新した。新規と更新の21枚は計729,735 bytesで、実装担当が全枚を目視し、
明暗・狭幅・150%で▼と文字、枠、右側操作、一覧の末尾に欠けや重なりがないことを確認した。
フォルダバーは全36条件のgeometry/hit検査を維持し、従来の23名を保持する。
履歴ボタンの移設でnormal/middleのinlineがrowとは異なる配置になるため、
現在は23名・23種類の画素配置を検査する（0.37採用時の22種類から1種類増加）。
更新指定あり/なしのintegration `ui_snapshot` は各251件成功した。
既存の整理先画像3枚はlibの該当25件でも通常比較を確認した。
新しい部品のfixtureも本体フォントを使い、glyphとaccessibilityの検査を無効にしない。
製品GUIの起動・実IMEの検収ではなく、設計担当の画像確認と実機確認は別に行う。

§1.756の設計担当の目視後、常設欄は履歴なしと同じ欄全体の幅へ戻し、履歴行は左揃え・
通常行の塗りなしへ修正した。`toolbar_pinned_search_light` / `toolbar_pinned_search_narrow_dark` /
`toolbar_pinned_search_history_light` / `search_history_popup_dark` の4枚だけを再更新（計61,794 bytes）。
実装担当が4枚を目視し、通常幅の折り返し、狭幅、選択行と通常行の区別を確認した。
一時バーとフォルダバーの既存PNGは変更していない。更新指定あり/なしで各251件成功。
追補の検証記録は設計書§12。

画像の結合 (§1.904 stage B) は `tests/ui_snapshot.rs` に
`image_combine_dialog_default_light` / `image_combine_dialog_band_dark` / `image_combine_dialog_small_200` を定義する。
1093×614で製品と同じWindow・メモリ内の色見本を使い、App・worker・実ファイルは使わない。
PNGの生成・目視・通常比較は共有runnerへ引き継ぐ。既存の `tools_menu_dark/light` と右クリックメニューの見本も新項目の追加対象。
小画面の末尾到達と固定操作行、Enter/Esc、generationと進捗の採用は別のheadlessテストで検査する。
