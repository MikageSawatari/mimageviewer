# §1.1249 段2 実装引継ぎ (2026-12-24)

## 動きのある時計・削除の確認・§1.1212 の直しの取り込み (2026-12-25、72488c518)

結果 (メイン PC、画面なし。実際の画面では未確認): 検査の版 72488c518、製品は §1.1212 の直し cd4417844 まで。
`cargo build --tests` と合わせて 502 件が全部成功した (399 秒)。この検査だけの 497 件を続けて 3 回流し (485・511・482 秒)、
幅・大きさの結果 2,099 行が 3 回とも同じだった。操作カスタマイズの場面には `known.rs` の印が無い。

- 足した理由: `animation_time` を 0 にしていたので、スクロールバーが現れる約 0.1 秒の途中だけ中身がはみ出し、窓が広がったまま戻らない動きを
  見逃していた。§1.1212 の直し前の製品 (a58d813ff) では、足した検査が「動きの設定」などで落ち (最大 +3.56)、直した後の製品では広がりが 0 になった。
- 動きのある時計 (`animated.rs`)、開き直しの幅の比較 (`audit_opening`・`opening_check.rs`)、倍率 1.1〜2.0 の幅の場面を足した。決まりは設計書 §3.4。
- 時間: 幅の場面 34 件の 1 件ごとの時間の合計は 348〜449 秒、対象が多い削除の確認 3 件は 65〜97 秒。
  足す前の全体 (7f7b1f135) は 458 件で 423 秒。3 回の実測との差は約 60〜90 秒。残りの始まりと倍率は `MIV_1249_ANIMATED_FULL=1` で流せる (この版では流していない)。
- 削除の確認 (`delete_confirm_many`): 最初から 120 件を開くと動かない。**1 件の確認を出して閉じた後に 120 件を開くと**、高さ 168 で開き、1 コマに 36 ずつ
  405 まで伸びる (1600×900)。egui の `Area` が前の大きさを覚え、`ScrollArea` がその残りの高さまでしか取らないため。伸びは開いた後の 12 コマで 1 件にまとめて
  測り、印は左右・上・幅・高さを別々に測った値までにした。止まった後は許しなし。
- 毎回変わる文字: `smart_folder_editor` は一時フォルダの名前が窓の幅を変えていたので、決まった場所に替えた。実際にファイルを使うため
  残した場面は `fixture_text_audit.rs` に一覧がある。同じ PC では 3 回同じだったが、別の PC で同じ値になるかは確かめていない。
- レビュー (どちらも実装とは別の新しい会話の gpt-6.1-sol / xhigh): 1 回目は REVISE (P2 5 件)、再確認は REVISE (P2 1 件、途中だけ広がって戻る動きを落とさない)。
  全部直した。再確認の後の直しと、削除の確認を実機の順番に変えた部分は、独立レビューを受けていない (設計担当が差分とテストの結果で確かめた)。

## §1.1212 の新しい操作カスタマイズ画面 (2026-12-25)

枝 `claude/dialog-stability-1212-screens` (元は `claude/input-assign-1212-all` の e61dd71d1、a92b410fc まで取り込み済み)。
場面は `cases_preferences/operation.rs` と `operation/` の下。29 種類を大小の画面で分けた 58 件と、前からある `mouse_recorder`・`discard`。

- 内訳: 「操作から探す」10、「入力から決める」13、「動きの設定」4、ジェスチャの記録 2。
- ce860fa01 の結果 (メイン PC): この検査の全 429 件中 410 件が成功、19 件が失敗。18 件は新しい画面で見つかった 9 種類の動き、
  1 件は窓の左右の端を見る決まりを足して見つかった「バージョン情報」(`known.rs` に印を付けた)。
- 新しい画面の動きは v6.7 で §1.1212 の担当が直す (統括の決定)。`known.rs` に印を付けず、直しを取り込んで通す。
- 1 件ごとの時間の合計は ce860fa01 で 666 秒 (旧画面の約 30 件は 727 秒)。重い 9 種類は `position_budget` を (1, 3) に絞った。
- 測っていないもの: 窓を縮めて内側の幅が 720 未満になると左の列がコンボに変わる表示。検査の 2 つの画面では窓の幅がどちらも 900 になる。
  「操作から探す」でキーの行とリングの行を続けて押す流れ (リングの行は一覧の最後にまとまる)。
- `execution.rs` の使われない段階 (Idle・Hover・Survey・Actions) は定義ごと消した。
- 実装は Codex。713144b87 までの差分を、別の会話の gpt-6.1-sol / xhigh が 1 回レビューした (REVISE、P2 が 3 件)。3 件とも直した:
  途中の状態で目当ての部品が見えるかを確かめる (`Phase::reveal`・`scroll_before`)、`key_notice` を編集中に実際に出る通知に替える、
  代表の行でも個別の宣言を先に見る。直した後の再レビューは受けていない。
- 直した後の結果 (メイン PC、新しい画面・自己テスト・番人の 131 件): 111 件が成功、20 件が失敗。増えた 2 件は `key_notice` の大小で、
  「キーの変更を適用」が下へ 24 動く。新しい画面の 1 件ごとの時間の合計は 702 秒。

## master 取り込み 598a81c76 の後 (2026-12-25)

結果: メイン PC で、この検査 402 件と `book_video_append` の既存テスト 3 件、合わせて 405 件が全部成功した (422.4 秒、いちばん遅い件 58.0 秒)。`cargo build --tests` も通った。
この後で変えたのは、印の `backlog` の文字だけ。その窓の 5 件は、変えた後にもう一度流した。

- 4e082f696 では、足した 2 ケース (`book_video_append_confirm`・同 `_long_name`) が `0xc06d007e` で落ちた。窓を開くために一覧へ置いた動画に、詳細の情報を読む裏の処理 (`probe_media_details`) が走り、FFmpeg を呼んだためと読んでいる (コードの読み)。確認の窓は必要な値を自分で持つので、開いた直後に一覧を空へ戻した。FFmpeg の DLL を置かない作業ツリーのまま通ったので、もう動画には触れていない。
- 新しい動き 1 件: `book_video_append_confirm_long_name` は、開いた直後に窓が上へ 15 動く (1600×900 だけ、大きさは同じ)。未公開の窓なので、§1.1200 の担当が v6.7 で直し、同じコミットで印を外す。
- この差分 (テストだけ) の独立レビューは受けていない。

以下は、流す前に実装担当が書いた記録。


target/ds/base.txtの400件中395成功・5失敗を反映。全文のconstruction失敗のleft/right辞書を機械比較すると、sourceは149場所/173呼出し、一覧は148場所/172呼出し。追加は(src/ui_dialogs/book_video_append.rs, draw_confirmation)=1のみで、削除と既存件数変更は0だった。
理由母集合を115へ更新し、動画追加確認に普通名/長名2ケース・COVERAGE・Site・wrapperを追加。ui_fullscreen.rs:65930の通常入口を使い、66020の超1GB分岐が確認状態だけを置いてreturnすることを確認。追加/キャンセルは押さず、book_op_pending未開始をassertする。
flipbook_export/同_gifに「本」と2冊のCombo選択を追加。既存BookShelfSnapshot::from(Vec<BookInfo>)へ一覧を先に固定し、book_shelf.rs:182の非同期読取を始めない条件にする。製品側への追加入口は不要だった。上書き等を先に調べて本を最後に選び、古い元フォルダRadioのKNOWN2件を削除した。
preferences_slideshowへ一覧順/ランダムを追加（pages.rs:2255/2258）。ExportDialogはui_loop_anim.rs:127-131/166-172のEditingがGPU資源を所有するため引き続き開けない。loop_anim_modal_for_testはLoading(Failed)のSessionを作るだけで、ExportDialogを作れない。該当するSiteとCONTENT_FILESの根拠を現行行番号へ更新した。
未実測の動き候補は、長名確認の中央ModalでScrollAreaが初回に制約される際の外形変化と、フリップブックの本選択で本文の行数/scroll末尾が変わる際の移動。selectorは本文scroll外に固定されており、操作したRadio自体は不動の見込み。KNOWNの先行登録や製品側修正はしていない。
(この記録を書いた時点では、cargo もテストも流していなかった。)

## master取り込み前の結果 (2026-12-25、4a8052766)

以下の各節の「未実行」は、その節を書いた時点の状態。最後の版では、メイン PC で全 400 件が成功した (464.5 秒、いちばん遅い件 57.2 秒)。

実装の独立レビュー:

| 回 | 担当 | 対象 | 判定 |
|---|---|---|---|
| 1 | GPT-6.3 Astra / high | 段 2 の最初の版 | REJECT (P1 4・P2 8・P3 2) |
| 1 | agy | 同じ | REJECT (P1 4・P2 6) |
| 2 | Astra (同じ会話) | 4e84f175f | REJECT (P2 3・P3 1) |
| 3 | Astra (同じ会話) | 99baf743f | REJECT (残り 2 件) |
| 4 | GPT-6.1 Sol / xhigh (実装とは別の新しい会話) | 99baf743f..4a8052766 | ACCEPT、指摘なし |

4 回目の担当は、Astra のレビューを絞る 2026-12-24 の利用者の決定による。対象は、残り 2 件の直し (65852eda9) と 7 件の画面別の分割 (709b824b7・4a8052766)。
4a8052766 は、`execution.rs` の関数 `group` が同じ名前の局所変数に隠れてコンパイルできなかったのを、`work_group` へ改名したもの (名前だけの変更、設計担当が直した)。

## サブPC実測99baf743f後の画面分割追加（未実行）

並列10・全件成功の実測で、menu_tools 73.6秒、context_separators_containers 71.2秒、surfaces_part2 62.1秒、first_part2 60.3秒、surfaces 59.8秒、menu_books 58.9秒、menu_collections 58.6秒だった7件をStage::Completeで画面別に分割した（preferences_は省略）。
各_small wrapper、COVERAGE、CONTENT_FILES、既存の分割自己テストの対象一覧を追加。リリース前の既存cases_preferences::*指定が追加分も含む。7件に該当するKNOWNは無いため追加・転記は不要。
位置担当・フラグ・上限と押下・全samples・phaseを複製するだけで、メニューの上限なし検査も維持する。Completeには作業別分割の位置上限設定を新しく強制せず、元のSome/Noneを自己テストで照合する。
execution.rsはownerをnamesの先頭とする単一GROUPS表へ統合し、splitとvalidateが同じ名前・stagesを参照する。実行・コンパイル・分割後の時間は未確認。cargo・テスト・fmt・commitは実施していない。

## review3の残り2件（未実行）

subfolder_expansion.rs:203～206は固定プリセットからCustomDaysへ切替時に30へ戻す。初期45日では保てないため、日付ComboのCustomDays期待値へSpinButton「日付:」の出現を加え、固定30日の選択では不在も確認する。vendor/eguiのDragValueはWidgetInfo::drag_valueでSpinButtonを作り、製品:231～243の入力はCustomDaysだけに描かれる。
combo_display_errorsは通常の表示重複を全Comboで拒否し、同表示をWithControlで区別する場合も1つの表示単独期待と1つの部品付き期待までに限定する。自己テストdialog_stability_selftest_combo_display_overlap_and_witnessで重複拒否と両方向の誤選択を確認するコードを追加した。
除外属性の適用先追跡は削除し、配下の全.rsのコード中属性を一律に検査する短いattribute_errorsへ置き換えた。ignoreで始まる中身、cfg( / cfg_attr(で始まりcfg(test)でない中身を拒否する。例外は理由つきconst一覧の1件（mod.rs先頭の#![cfg(windows)]）だけ。実コードに他の例外が要るcfgは見つからなかった。
wrapper_run_errorsは元の2引数へ戻し、suite_rootの引き回しを削除。自己テストdialog_stability_test_exclusion_attributes_are_rejectedはignoreの前/後/macro内、cfg(feature)、cfg_attr(test,ignore)の拒否とcfg(test)・コメント・文字列の許可、例外のファイル/先頭限定を確認する1件へ縮めた。
cargo・テスト・fmt・commit・製品起動は未実施。コンパイルと実際の日付入力ノードの照合・属性検出は未確認。

## 4e84f175fのメインPC全86件成功後の時間分割（未実行）

60秒超のspread_mode（65.3秒）、spread_mode_part2（67.0秒）、context_menu_layout_part3（62.1秒）を既存Stage::Completeで画面別に分け、各_small wrapper・COVERAGE・CONTENT_FILESを追加。
リリース前一覧はcases_preferences::*で追加分も含む（明記コメントを追加）。元の全選択肢・samplesと画面ごとの検査を維持し、part2/part3はposition_owner/position_checks/上限を元のまま複製する。
既存の分割自己テストで4ケースの担当維持、片画面欠落と担当変更の拒否を検査するコードへ拡張。単位コンボ2部品のKNOWNは元名/大画面と_small/小画面へ各々登録し直し、画面無指定行は残さない。
各画面へ単純に半分配分した参考値は順に32.7秒/33.5秒/31.1秒で、画面別の実測や上限の保証ではない。分割後の時間・コンパイル・実行は未確認。cargo・テスト・fmt・commitは実施していない。

## review2の残り4件（4e84f175f上、未実行）

コンボはpopup閉鎖・状態変化に加え、落ち着いた本体valueと要求項目の完全一致を要求し、一致したsampleだけを記録する。
全cases_*.rsとpreferences配下のCombo宣言/生成helperをselected_textと照合し、現在のfixtureで異なる表示は次の2項目だけだった。ContentRestoreは短いsource-a/b、画像結合は同一choices、enum_combo・operation/context・モデル/画質・export・audioも同じlabelを使う。
表示の異なる項目だけCase.combo_displaysへ宣言する。サブフォルダ展開の日付欄の「日数を指定」→「30日以内」、「期間を指定」→当日〜当日が対象（subfolder_expansion.rs:201～217/settings.rs:1760～1762）。
初期選択の回避と最後の戻しも表示対応を逆引きする。日跨ぎで期待期間が変われば失敗とし、許容は足さない。
既存dialog_stability_selftest_partial_combo_is_not_completeへ誤値・本体喪失・一致・表示対応の照合を追加した。
保存先はcaptureのテスト用thread_local読取1か所へ統合。clipboard/付箋履歴の開始/読取に先頭cfg(test)文を置き、旧prepareと共有OnceLockの上書き/assertを削除した。
ガード破棄後のTLS復元と共有resolver不変を確認する自己テストコードを追加。別スレッドにはTLSを継承しないため、native capture/save/fetch・付箋履歴workerを起動する操作は引き続き押さない。
別スレッド読取はclipboard_capture/native.rs:861～889の保存、fetchのJob::Save/save_selected、ref_boardのprepare_workerからimage_history::save/destinationへの経路にある。通常経路は変更せず、Harnessではmain_hwnd=Noneでnative開始を抑え、実保存jobを起動しない。実行でのスレッド監視は未実施。
focusedの対応ケースentryへ4つのinventory照合も合成し、fixtureでwrapper片側だけの欠落を失敗させる確認を追加した。
設計書57行の未解決記述を更新。製品ビルドに残る変更は無い。コンパイル・自己テスト・PSスクリプトの実行は未確認で、cargo・テスト・fmt・commit・製品起動は未実施。

## 355bc33b0のメインPC出力後（修正後は未実行）

出どころはメイン PC の出力（355bc33b0、235件中232成功・3失敗）。前回の5件は成功。
幅/高さの単位Comboはpages.rs:12036～12043で隣のDragValueが80.0から80へ短くなるため、両画面でdx -1.03125。
vendor/egui/src/widgets/drag_value.rs:524～529/611～625の文字に合わせた自然幅による移動で、各ComboをKNOWNへ個別登録（位置1.03125、寸法0）。
git blame/logでは構造の導入が4b8fe1c07（v4.5.0、2026-10-09）、共通helper抽出がdb47fecb95。過去版で同じ変位を実測したという意味ではない。
part2～4は単位操作を先頭ケースへ委譲しており、他設定ページに同helper呼出しは無い。共通HUD側は数値欄64pt固定。

singleton2項目はpages.rs:14242でアニメーションON時に無効になる。分割後のpart2で既存dependency_orderを使い、子2項目→親の順にした。
89f5b821bでは40cost境界で親がpart1、子がpart2だった。749c2a241の先頭操作移動・比例分配で同じpartに入り、親ON先行へ変わった。
「指定サイズ」はpages.rs:12001～12009/settings.rs:11983～11992の最後1モード保護で無効になっていた。
「ページ全体」CheckBoxの担当だけpart4からpart3へ移し、part4で必ず1モード残す。操作の全multisetを分割前後で照合し、既存part3bの照合も維持。
この指定サイズの失敗はサブ PC の出力t1249hにも残っており、それ以前に本当に押せて成功していたとは確認できない。

context_menu_layoutは既存Executionで画面だけ分割し、元名は大画面、追加のpreferences_context_menu_layout_smallは小画面の全処理を担当する。
Stage::Completeで各画面の元の操作順・全samples・静止60コマ・ホバー・送り・位置上限3/中央3部品をそのまま残す。
execution::validateは両画面の担当各1件と全choice宣言一致を検査する。通常の兄弟partはこの画面別担当を1つの元ownerとして参照する。
dialog_stability_selftest_split_origin_and_position_boundを拡張し、画面・全作業・位置担当/上限の維持と片画面欠落の拒否を確認するコードを足した（未実行）。

| ケース（preferences_省略） | 今回の秒 | 分割後の見込み秒（実測ではない） |
| --- | ---: | ---: |
| context_menu_layout | wall 75.354（両画面） | 大画面 約38 |
| context_menu_layout_small | 上行から分担 | 小画面 約39 |
| spread_mode | timing合計47.073（wall 47.324） | 変更せず |
| spread_mode_part2 | timing合計46.829（wall 47.234） | 変更せず |

成功したcontextの画面別timingは今回のログに無く、75.354秒を旧t1249hの画面別時間比で配分し切り上げた見込み。負荷・描画内容の差を保証するものではない。
ログに残ったtimingでほかに45秒超は表のspread2件のみ。55秒超と記録されたのはcontextだけで、成功ケースの全timingは残っていない。分割後45秒以内、押下成功、コンパイルは未確認。
設計書へ、続けてポインタを動かす検査では遅延tooltipを開かない限界を1行追記した。
cargo・テスト・fmt・commit・製品起動は未実施。製品コード、scripts/.configは変更していない。

## 113c357aaのメインPC出力後（修正後は未実行）

target/ds/sample.logは262件中257成功・5失敗。ソース文字列117出現は114種類で、新理由は無かった。
重複はapp.rs:26356～26358のexternal_tool_preparing / external_tool_launch_confirmation / external_tool_pickerで、各行の条件と返却値に同じ文字列がある。
ソース側は集合、一覧側だけ重複検査を残した。wrapper解析はbare runとsuper修飾runの共通処理へ直し、登録行から引数を得る。段1専用許可は足さず、同型macroと誤引数の既存自己テストを拡張した。
tooltip自己テストは同位置PointerMovedの連投を止め、クリック後frame49で一度移動して静止する。vendor/egui input_state/mod.rs:1270～1282、tooltip.rs:374～383/450～458の条件に合わせ、120コマと論理時刻は維持。
Harnessも同じeguiの論理時刻で判定されるが、各点2回PointerMovedを送る現在のホバーは遅延tooltipを開かず、即時hoverだけを調べる（今回変更なし）。
Gridの中間Rowで出る「辺のそろえ方」はimage_combine_row、Bandの中間Overlayで出る「ラベルの位置」はimage_combine_row_labels_outputを名指ししたSkipへ。
両partへ宣言し、既存combine_partition_action_coverageに借り側Skip・担当側3samplesのactive Combo・COVERAGEの照合を追加した。NotShownは実際に見えるため使わない。
画像結合options_ui.rs:98～480、export_batch.rs:201～520とwatermark分岐、単一exportのformat/metadata、preferences全pageのselection生成とcontrols/structured/backend/operation_controlsを再照合。
環境設定の主要中間分岐はGeneralのviewer、ExternalTools、Thumbnail、Context scene、AI rule両shape、Video exclusive、Spreadのaxes/strip/flowで、既存宣言またはLabel/数値入力のみだった。追加の選択宣言漏れは確認できなかった。
担当2ケースの実行記録は今回のsample.logでは確認できず、active宣言と画面別全sample完了を要求する実行経路の確認に留まる。辺ComboはRow/Columnの双方で常設、ラベル位置の担当はRow固定・Overlayを最後に維持するため、各3sample中に自身を消す操作はない。
修正後の実押下・tooltip表示・コンパイルは未確認。cargo・テスト・fmt・commitは未実施。

## review1修正（cffe42963上、未実行）

Astra/agyの指摘をソースで照合し、次を変更した。製品の非test本体は変更していない。

| 項目 | 変更・自己テスト |
|---|---|
| A | scroll-endに横ゼロ、縦の正方向と縮み上限、interact枠不変を追加。既存scroll_end_matchingに反例追加。 |
| B | Finding/ExceptionにIssue/Compareを持たせ、KNOWNとstaleを種類別に照合。hiddenの既存5行はIssue。known_zero_limit_movesを拡張。 |
| C | growth停止時を基準に続く4描画も規則1で比較。既存redraw_growth_is_detected_against_fixed_baselineを拡張。 |
| D | 全tickの対象窓で未宣言selectionを1名前1回検出。selftest_transient_selection_is_audited_once。 |
| E | seen/activatedを画面ごとに評価。Caseの画面例外欄はあるが今回は0件。既存choices_require_seen_and_activated_across_screensを修正。 |
| F | コンボの各選択成功を画面別に記録、本体喪失も失敗。selftest_partial_combo_is_not_complete。 |
| G | 共通タイトルでは到達としない。sceneは実ComboBox値、復元はOK有効/validation成功/エラー消失、transfer完了はExported42/空issues/Close有効。selftest_common_title_does_not_prove_phase_change、selftest_restored_footer_requires_enabled_ok_and_no_error。 |
| H | wrapperのrun先を読む。position_ownerは同じoriginのみ（補完6件のoriginは元のcontextページ）。既存test_declarations_read_all_wrapper_formsとselftest_split_origin_and_position_bound。 |
| I | clipboardと付箋履歴の保存先ownerを一時フォルダReadyへ。captureの既定先もthread-localのcfg(test)差替えへ固定し、Harness破棄で元へ戻す。入れ子の差替え/復元の自己テストコードを追加（未実行）。 |
| J | focusedはdialogで覆うlegacy entryだけ0件を許す。重複除去では全pathの印をANDし、無印entryとdialog entry自体の0件は即失敗。共有modと本文対応は維持。test-test-tools.ps1に無印0件/重複順序/空dialogの確認を追加。 |
| K | 空Skip理由を宣言エラーへ。selftest_invisible_skip_still_requires_reason。余分な読むだけの画面行の完全な総数検査は実装せず、文書を実装に合わせた。 |
| L | 製品raw_input_hook後にtime/input_clockをframe/60へ。クリック間は30論理コマ。selftest_logical_click_and_tooltip_timeで二度押しなし/tooltipコマ一致。 |
| M | enumのコメント・属性・複数行形式を落とさないparserへ。既存preferences_pages_match_sourceを拡張。 |
| N | 全Anchorにroleを指定。selftest_anchor_requires_the_declared_role。 |
| O | 分割の有効max_positionsは1～3必須。selftest_split_origin_and_position_bound。 |
| P | 対象2関数の全body文字列を収集。既存inventory_parser_collects_all_body_literalsへ変更。 |

テスト名は上表の先頭にdialog_stability_が付く（clipboard既存テストとPSスクリプトを除く）。
Dの監査では43適用phaseと主要コンボ中間分岐を確認し、新規選択宣言は不要だった。
EPUBの実行/保存/errorはLabel/Progress/Buttonのみ、CacheのZIP/PDFとMetadata再帰は既宣言。
RefBoard常時手前も既存Skip。ExternalToolsの中間追加は説明/数値入力、AI ruleの両shape・Thumbnail・Spread・Videoの従属選択欄も既宣言。
Eの正当な画面差はコードから見つからず、例外を増やしていない。
Gの共通markerは補完15適用phaseと復元1phaseをconditionで補強。その他は状態固有の本文。実行での全43phase到達は未確認。
NでLabelを使うのはHelpの質問見出しとVideoの入力行、それ以外の現行AnchorはButton。

Iはimpl9検収後に、capture::default_output_dir先頭のcfg(test)文とthread-local Option<PathBuf>で差替えた。非test本文は不変。
Harness::newが一時フォルダを設定し、thread-bound guardのDropで元へ戻す。
grepで毎コマのsync_clipboard_capture（app.rs:22044/22045）がclipboardと付箋履歴の両resolverを起動すると確認した。
別スレッドへthread-localは渡らないため、両ownerをcfg(test)準備でReadyへ固定し、workerを始めない。
キャプチャ設定ページのhint/実際の保存先とbooksの既定先も同じdefault_output_dir経由。pictures_rootの直接呼出しはその関数内だけ。
その他のShell経路は起動処理・利用者操作・除外したExplorer連携で、当該ページと毎コマ経路に残る直接呼出しは見つからなかった。実行による監視は未実施。
input_clockも合成時刻に合わせるため、通常PointerButtonのpass/inputが別時計にはならない。pointer_input_timeはperf有効時の差分記録のみ。

操作文字列まで照合する案は統括の指定に従い不採用。construction parserの隅と一時の業務時刻は今回の対象外として変更しない。
Kの余分Label行は見落としの限界として記載し、検出したと主張しない。
実施はソース照合、PS構文/ASCII静的確認、git diff --checkのみ。cargo・全テスト・fmt・commit・製品起動は未実施。
既定先差替えの実動作、全画面のactivated/全samples/phase、時刻の実動作、スクリプト回帰の実行は未確認。

## メイン PC 代表81件後（8b086bd47上、未実行）

出どころは「メイン PC の出力 (8b086bd47 の代表81件)」。77成功・4失敗。
[menu原因と9件の操作順](dialog-stability-sample-menu.md)、
[注釈KNOWNの実測と不足](dialog-stability-sample-known.md)、
[二乗処理の除去・画面別担当・時間見込み](dialog-stability-sample-timing.md) を参照。
既知は実測6identityだけ追加し、実測の4軸差が省略されていた26identityは失敗のまま残す。
次回はunregistered-peakで省略せず数値を出す。commands小画面のopening幅差は原因未確定のため未登録。
コンパイル・実際の押下・性能改善量・60秒以内は未確認。製品コードとscripts/.configは変更していない。

## t1249j の宣言修正（5e48c7983上、未実行）

サブ PC の出力 t1249j は515件中303件が補完区切り線の宣言assertで停止した。
Root逆順でRemoveReadingHistoryが先頭になる試験側の誤りを修正した。
20対象の場面・先頭・製品ソース行と宣言検査の棚卸しは
[今回の表と記録](dialog-stability-j-separators.md) を参照。
宣言はCase.declaration_errorsへ集め、dialog_stability_case_declarationsが全件を報告する。
個別runは選んだcaseだけ描画前に検査する。cargo・テスト・fmt・commit・製品起動は未実施。

## t1249h の修正 (f1076d631上、未実行)

出どころはサブ PC の出力 t1249h (`095b4f6e6`、並列10、300秒打切り)。503件中464成功・37失敗・2時間切れ。
以下はソースからの修正と見込みであり、修正後の成功記録ではない。以前の1個の数値limitの説明はこの節で更新する。

- KNOWNのlimitを必須の `Limit { position, size }` へ変更。位置はdx/dy、大きさはdw/dhを別々に0.5pt以内で照合する。
  サイズ欄は位置28・大きさ76.53125、folder_targets行は45・52、metadataの実行中行は5.75・13。
  幅が大きいことを根拠に位置の許容を広げない。独立した二つの上限の自己テストを追加。
- clipboard_capture_selection大画面は494→638、総量144へ訂正。小37.16とreopen_missingの293/6.84は維持。
  operation_pad_videoの誤った上欄のKNOWNを削除し、右欄だけを残した。
- 外部ツールの複数選択をKNOWNへ追加。`preferences/pages.rs:1240..1270` のSingleで閾値のラベル行が消え、
  Grid第1列幅が変わる。位置0.875、大きさ9.40625を別上限にする。
- scroll-endの操作別説明・判定は残し、意味が合っていなかったcount=0の集計行と専用収集フィールドを削除。
- GPU準備は `ui_dialogs/vlm_addon.rs::dialog_stability_prepare_model_addons` をHarnessで一度呼ぶ。
  既存VLM fixtureの固定Ready GPU、scan済みMissingを利用し、ASR/Tagger/Depth/Manga/Sana/LightV6も未確認状態へ戻さない。
  ASRはfixtureがUncheckedへ戻していた経路も修正。MangaはUnstartedを無条件pollするのでIdleとMissing engineの両方を固定。
  Sana/LightV6はMissingでscanを開始しない。TRTはhandle無しの固定状態で、実installは未押下のactionに限定される。
  GPU検出、モデル走査、index取得、外部プロセスを始める条件をソースで照合した。実行による副作用監視は未実施。

### 注釈窓の未確定な1点縮小

`ui_text.rs:1933..1937` は選択色のボタンだけstroke2を指定する。
`egui/theme/default_style.rs:54..70` はhoverの標準stroke1で先にinner_marginを計算し、
`widgets/button.rs:354..355` が後から明示strokeへ置換しても余白を補正しない。
`frame.rs:361..364` と `container_atom.rs:255..257` から、最小26pt境界で実高が1pt変わる機構は確認できる。
ただしサブ PC の出力 t1249h の座標が赤ボタンの実rect内かは旧ログに情報がなく、確定できない。
そのためKNOWNを追加せず、窓と32部品の失敗を残す。窓の-1だけで内部部品を包括許可する方法も採用しない。
次回のrule2で窓の高さが変わる場合、`hover-hit` にポインタ直下の部品名・id・rectを出し、命中先を確認できるようにする。

### choicesと一覧

menuの行Checkboxを実名「表示」へ修正。Settings aggregateは必須のPreferencesが残り自身は外せないため理由付きSkip。
Context separatorはAvailableだけComboで、First/Hidden/Unavailableはdisabled Buttonである。
全項目visibleの下書きから、全separatorを先、visibility checkboxを後に操作する。子→親の宣言順を使うcaseだけordered_choicesを指定する。
新しく有効になったものの優先と選択済みの後回しは維持する。
Contextの分割は操作順でなく製品のrowラベルで割り当て、separatorとcheckboxを同じ担当にする。
既定場面でUnavailable/Firstの20欄は、場面や下書きの順番を変えると押せるため、
containers/stack/surfaces/first（後ろ2つは各part2も）の6補完ケースで9種類の場面を分担する。
適用phaseは計15。全20欄と製品モデルの非Available集合の完全一致、
各欄が担当場面でAvailableになることを照合し、実行側でも全欄のactivatedを要求する。
静止・ホバーは既定場面の先頭partが担当し、補完ケースも押下後静止・段階・送りの外側比較を残す。

Spreadのchrome4欄を分類し、実在しない旧名を削除。幅/高さと単位、strip高さは対応軸とstripを先に有効にした下書きで子を先に押す。
Susieは有効な下書きでparallelを先に押す。Videoのexclusive rateもmodeを戻す前に押し、復帰時のrate欄を残す。
Spreadの単位/strip高さ、Videoのrateはサンプル末尾が初期値になる下書きにする。
サンプルで初期値に戻っているComboは復帰を予約しない。まだ値が違うものの最後の復帰は維持する。
Videoの速度は最低2つを残す制約があるため、全11個を2ケースへ交互に分担し、各下書きで相方の速度を有効のまま残す。
Cacheの同名Ignoreの出現番号、indexerのoffline条件、Videoの追加選択欄、Thumbnailのcrop依存を製品ソースへ合わせた。
アップスケール/ノイズ除去/白黒漫画モデルの欄は実際に描かれるPrefetchへ移し、AI backend側のnever seen宣言から除いた。
全26件のchoices/selection/missing-item行を読み、固定のSkipと試験データで有効にできる部品を区別した。各根拠はケースの英語コメントに記載。

case_test_declarationsの旧見落としは、name-only tests!の51件とtuple型slots/contexts/group_casesの30件、計81件。
#[test] fnを実際に生成するmatcherの変数位置を読み、引数を対応づける。コメント・文字列・非testマクロは除く。
HEAD当初は288ケース＝直接176＋=>型31＋旧漏れ81。追加のpart3b2件、video_part2、separator補完6件を含む現在は297ケース・297宣言。
静的集計は直接185＋=>型31＋wrapper81、297名・重複0。実行時にも登録と宣言の完全一致を要求する。
欠落の失敗文にはケース名を出し、複数書式と重複保持の自己テストを追加した。Rustでの検査自体はまだ流していない。

### 時間の担当と見込み

ふだんの17ケースの検査回数・画面数は減らしていない。
番号付きpartはposition_ownerを宣言し、静止・ホバーの担当がちょうど1つであることをinventoryで検査する。
後続partは押下のみ、ただし既存12描画中の4コマ後を基準として残り8コマの全体静止も確認する。
先頭partとcontext_scenario、commands/keyboardは3位置・中央3部品の上限を宣言し、省いた位置と名前はomittedへ出す。
SpreadはBの宣言増減に合わせて実際の宣言コストを均等配分。Spread/Thumbnailのpart3が重いため各part3bを追加し、Videoも2分割する。
分割前後の操作multiset一致を検査し、source対応一覧・理由一覧・wrapperも追加した。
担当を変えることで省くのは同じページで繰り返す長い静止・ホバーであり、押下対象は減らしていない。

各件の秒とframes/fpsは [時間表](dialog-stability-h-timing.md)。既存完了分は見込み16.7～54.9秒、
新しい分割はSpread各約42.8秒、Thumbnail各約36.3秒、Video上側約54.9/43.3秒。
補完separator6件は約59.0/24.1/残り4件各49.4～51.4秒。phaseと単価を揃えると60秒を超える2件を再分割した。
59秒のcontainersは余裕が少なく、実測の保証ではない。
Videoは新操作31～35押し/画面を個別加算した。他ページの操作増加約4%、再配分の偏り、追加した比較のCPU時間は未測定。
commands/keyboardは打切りでtiming行がなく、位置数か単価かの実測切分けはできない。
上限後のコマ予算と必要fpsを表に示し、60秒以内を成功扱いにしていない。

everything_searchとui_history_field.rsは変更せず、KNOWNにも入れていない。
コンパイル・cargo・テスト・fmt・commit・製品起動は未実施。差分の静的照合のみで、choices全件のactivated、
GPU確認が実行時にも始まらないこと、KNOWNのstale、新しい各件の実時間は未確認。

## t1249g の修正 (impl4作業ツリー上、未実行)

サブ PC の出力t1249g (`89f5b821b`) は83件中77成功・6失敗。missing readyとbegin-passの失敗は無くなった。
`C:/home/mimageviewer-subpc/build-results/t1249g/err.log` と `target/ds/g.json`、videoの追加欄は `target/ds/f.json` を読み取った。
scripts/と.config/は今回変更していない。以下は短縮後の実行結果ではなく、コードと受領出力の照合である。
以前の「量は照合しない」「小画面の総量は未記入」という記録は、この節の必須limitと小画面の印で更新する。

| 対象 | 確認した原因と量 | 今回の変更 |
| --- | --- | --- |
| operation_pad grid/videoの上、imageの下 | `preferences/pages.rs:7591` の104×42の見本ボタンが折返しで58/56へ増え、欄が±16/±14動く。imageの小画面はpeak -14、settled -7 | KNOWNへ追加、両画面の大きい方16をlimitに使用 |
| operation_pad videoの右 | t1249fに `ComboBox:→ 右#0`、本棚に追加(フレーム)で+16/+14 | 同じ見本ボタンの原因として追加、limit16 |
| export_batch_file_timeのリサイズ | t1249gで1600×900のみ+21。`export_batch.rs:448/474` の割合行追加で上限へ着き、スクロールバーで狭くなる。`:370` の注意書きが42→63へ折返す | その画面だけKNOWN、limit21 |
| export_dialogの形式 | t1249gの小画面で-17.3125。`ui_fullscreen.rs:66777` の形式変換の行で下端が画面を超え、Window上端が32.7→15.3へ制約される | 小画面だけKNOWN、limit17.3125 |
| exportのプリセット/メタデータ | `ui_fullscreen.rs:66820..66836` は空プリセット＋マスク無しを無効化。`:66761` は元と出力の同形式を要求 | 空4件を理由付きSkip。隔離fixtureを実JPEGへ変更。出力もJPEGから始め、PNG→WebP→JPEGの順で変換行の追加も調べ、JPEGで有効なメタデータ欄を押す。t1249gの操作名はJPEG選択だが、新fixtureでは最初のPNG選択が変換行を出す |
| mask_detect | 顔を外すと下位の形と詳細が消える (`app/mask_detect.rs:1275..1304`) | 初期face_selected=false、顔を押してから出現した下位部品を押す |
| layer transition自己テスト | 最後のrun_pass出力が未消費 | drop_without_applying_deltasを追加。他自己テストの全13描画箇所も破棄経路を照合 |

KNOWNには全行で必須の数値limitを置いた。dx/dy/dw/dhの絶対値がどれか1つでもlimit+0.5を超えれば新規の失敗とする。
screen=Noneは両画面・複数操作の大きい方を使い、その方針をコードに明記した。
段1の例ではfolder_targets窓63、metadata_transfer窓37.6、日付欄は幅の84.75が最大。
JPEG形式欄はt1249gの小画面17.65625が大きい。hidden等の量0の記録はlimit0で、別の大きな動きを隠さない。
自己テストは `dialog_stability_selftest_known_limit_exact` / `_exceeded` / `dialog_stability_selftest_known_zero_limit_moves`。
WebP→PNG +52、「置き方」なし +14、about閉じる +67はt1249gでscroll-endと分類された事実として記録し、KNOWNへは加えない。

小画面のopening-growth印はclipboard_capture_selection=37.16、image_combine_reopen_missing=6.84を追加した。
元の出力の精度は37.15625と6.84375。従来どおり0.5ptの許容差で比較し、大画面144/293も維持する。

### aboutの見込みと追加の省略

短縮前は187秒。33ms/コマを使い、両画面の合計で見積もる。
5代表の開閉10押下/画面は150コマ。ScrollIntoViewは前後の代表走査10回と操作/戻し用最大10回で最大100コマ。
位置ごとの全検査は132+2Cコマ(Cは押せる部品数)。6位置だけでも最小1002コマ/画面、両画面で約66.1秒となる。
そこでaboutだけ、初期を含め到達順の最大3位置で静止60＋ホバーを検査し、部品中央は先頭・末尾・最長文字の最大3点にする。
35格子点と窓外、5代表の開閉、全スクロール中の外形/外側比較、4コマ待機は残す。
省略位置は `omitted kind=static-hover-position`、中央ホバーから省く全部品名は `kind=hover-center` に出す。
最大概算は (初期約10 + 150 + 100 + 3×138)×2 = 1348コマ、約44.5秒＋App/フォント準備。
opened noticeの全位置や全ボタン中央をホバーしたという意味にはならない。33msは平均で、本文量や競合による変動もあり、60秒以内の実測確認は必要。

### image_combineの実行時被覆

既存のmultiset検査が、各操作(role/text/occurrence/コンボの全サンプルを含む)をちょうど1つの担当ケースへ割り当てる。
各担当ケースは両画面のactivatedを集約し、Click/Comboが一度も押せなければnever activatedで失敗する。
Skipはactivatedへ入らず、相方の失敗を通さない。したがって宣言の欠落/重複と、担当ケースの押下不足の両方を検出する。
ただし片方だけを手動実行して相方の実行を強制する仕組みではない。リリース前のモジュール選択、またはSiteの10ケースによるfocused選択で両方を流す必要がある。

今回の修正後はコンパイル・テスト・fmt・commit・製品起動を行っていない。fixture変更後の動き/KNOWNのstale、aboutと分割後の時間は未確認。
製品の配置や動きは変えていない。差分の静的確認のみ。

## 案Aへの変更 (89f5b821b の後、未実行)

統括の決定で、ふだんの全件は段1の17ケースと一覧・自己テストを残し、残りの窓はリリース前だけにする。
`.config/nextest-release-only.txt` は完全名43行とモジュール9行。実除外テスト数はnextest list後に数え、行数とは別にreceiptへ記録する。
完全名だけの一覧では従来の式・鍵・表示を維持する。末尾`::*`のみを許し、境界付き先頭一致、重複/重なり/不正/欠落/0件一致をexit 7にする。

変更した窓/本文ファイルからのfocused選択はSiteとCONTENT_FILESを読む。対応の二重管理はしない。
共有ファイルとHarness共通は段1・一覧・自己テスト、cases_*変更は所有モジュールも選ぶ。既存filterと広域exit 2は維持する。
純粋な宣言照合はinventoryへ置き、ふだんも流れる。新しいケースは登録・wrapper・日常/リリース前の所属をRustで照合する。

96区間ケースとscroll_partitionは廃止。aboutのDisclosureとcommands/keyboardの行は、製品リストから先頭・末尾・最長・描画形差を代表にする。
commands/keyboardは操作前後の実際のフィルターを使う。全行の描画は残し、代表位置と先頭・末尾で静止・ホバーを検査する。
宣言の全数は独立のprobe側ノード数とも照合する。`omitted`は省略名を全件出す。`sampled`は代表数、`pressed`は実際の押下成功数。
読むだけの行の編集ボタンは副作用のある子窓を開くため押さず、行のpressedは0になる。
image_combineの5ケースは各2分割し、`*_labels_output`を追加。inventoryのmultiset検査で全操作の欠落/重複を拒否する。
形式と指定先の既存KNOWNは、その操作を担当する新ケースへ移した。新しい移動は登録していない。

伸びて止まる窓の内部GenericContainer番号やadded ButtonのKNOWNを削除した。
100%画面のclipboard_capture_selection (144pt) とimage_combine_reopen_missing (293pt) はopening/windowに印と総量を置く。
opening findingsは印があっても残す。最初の可視コマから最大60コマ、5コマ連続の寸法不変を確認し、総量の増加・減少・無伸長は0.5ptを境に失敗する。
その後は通常の検査へ戻す。小画面の印の総量は次の実測待ち。止まる/止まらない/印なし/古い印/総量上下限の自己テストを追加した。
以下の以前の96区間・内部番号KNOWN・19部品未登録の説明は過去の記録で、現在の方式はこの節が優先する。

今回の変更ファイルは、一覧、4本のPowerShellスクリプト、新規timing集計Python、Harness/known/growth/inventory/construction、
ケースのfactory・代表・分割、製品側のcfg(test)一覧取得入口(about.rs、preferences.rs、preferences/pages.rs)、設計書と検証手順と本書。
CLAUDE.mdは変更していない。製品の通常の描画・動作・公開範囲は変更していない。

静的確認: PowerShell Parserは4本ともエラー0、スクリプトはASCII、PythonはAST解析、git diff --checkは問題なし。
cargo・テスト・fmt・commit・製品起動は行っていない。コンパイル、実nextestでのfilter一致、receipt互換の動作、各ケース60秒以内は未確認。
設計担当が先に流すスクリプト検査は `scripts/test-lib-preflight.ps1` と `scripts/test-test-tools.ps1`。
Rustは `dialog_stability_routine_and_release_cases_match`、`dialog_stability_content_files_and_case_tests_match`、
`dialog_stability_combine_partition_action_coverage`、`dialog_stability_growth_`を先行する。
timing集計は `python scripts/summarize-dialog-stability-timing.py <log>`。全件/組別の12並列見込みは計算値で、実測時間欄は空けておく。

正本は [設計](dialog-stability-test-plan.md)。段2追加時の基点は `68cef573a`。今回の修正基点は `8fce3f6a3`。
製品挙動・配色・文言・配置、共通0.5ptの許容差、KNOWN / ALLOWEDの照合条件は変更していない。
KNOWNの説明用の量は、サブ PC の出力 t1249dと、下記のサブPCのt1249f出力に合わせて更新した。
ソースとvendor APIの照合のみ。cargo・テスト・ビルド・fmt・commit・製品起動は未実施。
今回の修正後の合否と実行時間は未確認。以下の受領結果はサブPCの出力であり、今回の実行記録ではない。

## t1249f の受領と今回の修正 (A〜I)

サブPCの `8fce3f6a3` の出力は481件中339成功・140失敗・2時間切れ。
読み取り対象は `C:/home/mimageviewer-subpc/build-results/t1249f/err.log` と `target/ds/f.json`。
ログを書き換えていない。以下は製品ソースとの照合に基づく検査側の修正で、再実行結果はまだない。

### 原因、根拠、先に流す代表テスト

テスト名はすべて `dialog_stability_` で始まる。表では接頭辞も含めて記す。

| 依頼 | 原因とソースの根拠 | 変更 | 代表テスト |
| --- | --- | --- | --- |
| A1 | `vendor/egui/src/containers/window.rs:104` は `Atoms::text()` のOptionをhashする。直接の題名文字列とは別ID | 題名由来を共通 `window()` へ統一。残った日本語の直接IDは `ui_dialogs/thumb_quality.rs:760` の明示IDであるサムネイル画質だけ | `dialog_stability_preferences_general`, `dialog_stability_settings_restore_list`, `dialog_stability_thumb_quality` |
| A2 transcript / tray | `ui_dialogs/transcript_job.rs:465` は明示ID `transcript_job_progress`。`ui_dialogs/tray_integration.rs:650` のボタンは「OK」 | 明示IDと目印を修正。閉じるボタンは押さない | `dialog_stability_transcript_progress`, `dialog_stability_tray_enabled_notice` |
| A2 editing add-on / user model | `ui_dialogs/editing_addon.rs:324` は `editing_addon_dialog`。`preferences.rs:4348` の表示gateより後の `:4755` でuser-model子窓を描く。親の理由は `app.rs:26315` のpreferences | 明示IDを修正。既存cfg(test)組立関数で親PreferencesStateと表示要求も作る | `dialog_stability_editing_addon_install`, `dialog_stability_user_upscale_rename`, `dialog_stability_user_upscale_delete` |
| A2 assignment / recorder | `preferences/pages.rs::draw_operation_assignment_editor_dialog/body` は題名由来IDとタブ別本文。`draw_mouse_gesture_recorder_dialog` の本文は「記録:」 | 実際の所有stateをreadyで確認し、タブ別本文と記録本文を目印にする | `dialog_stability_operation_customize_assignment`, `dialog_stability_operation_customize_assignment_ring`, `dialog_stability_operation_customize_mouse_recorder` |
| A3 | 10秒待ちでは誤ったIDごとに時間を消費する | 開く時と段階切替の待機を120コマで打切り。要求ID・area/markerの有無、観測したAccessKit Windowの題名とArea IDを報告 | `dialog_stability_preferences_general`, `dialog_stability_transcript_progress` |
| B | `lib.rs:2400` の実起動時の登録がHarnessに無い。`ui_fullscreen.rs:4035` はbegin-passへ実際の追跡を登録 | 同じ `install_fs_navigator_input_tracking` をContext作成時に1回呼ぶ。追跡済みの偽値は入れない | `dialog_stability_context_shortcuts_help`, `dialog_stability_external_tool_launch_confirmation`, `dialog_stability_ref_board_settings` |
| C | `ui_main.rs:25710` はitemsとthumbnailsを同じidxで読む。seed_itemはitemsだけを作っていた | 対応するFailed thumbnail・画像寸法・visible_indicesを作り、details_orderを再構築 | `dialog_stability_name_part`, `dialog_stability_tag_apply` |
| D previous run | `ui_previous_run_notice.rs:135` はCollapsingHeader | choicesの役割をDisclosureTriangleへ | `dialog_stability_previous_run_notice` |
| D ref board | `ui_dialogs/ref_board_settings.rs:487` は提案する修飾キーの組合せをvalidateして無効化する。`ref_board/hotkey.rs:96` は無修飾のFキーを許す | キーのサンプルを製品Key::ALLにあるF1/F2へ。無効だった最後の修飾キーが有効になってから優先押下される。Skipにしない | `dialog_stability_ref_board_settings` |
| D preferences | read-only Parallelism段階をchoices監査が後から走査する。復元段階の目印はGeneral上端で、下端に送ったままだった | read-only radiosを明示分類し、auto_thread_countを固定。下書き復元時は `preferences.rs:4398` の実ページ要求でGeneral・scroll0へ戻す | `dialog_stability_preferences`, `dialog_stability_preferences_parallelism` |
| D TRT | `ui_dialogs/trt_install.rs:357` でConfirmとRunningのlayer orderが違う。固定Runningで1コマ非描画になる分岐は確認できない | 目印とarea、前段階に存在したWindow/Dialogの可視ノードがそろってから基準を取る。記憶されたarea_rectだけで判断しない (`vendor/egui/src/containers/window.rs:700`) | `dialog_stability_trt_install` |
| D timeout | Commands/Keyboardは大きな全行Gridを描く (`preferences/pages.rs::page_command_overview/page_command_list`) | 各48のスクロール区間ケースを追加。全ケースで製品の全行を描く。selectorは元ケースで押す。行cacheの切詰め・製品描画の変更はしない | `dialog_stability_operation_customize_commands`, `dialog_stability_operation_customize_commands_rows24`, `dialog_stability_operation_customize_keyboard_rows48` |
| D construction | `construction.rs::item_end/test_attribute/calls` がRegexを繰り返し構築。親module確認もsourceを再読込 | RegexをOnceLockで共有。constructor語の無いファイルは字句解析せず、本文を親module検査と共有。対象構文と全作成箇所の期待表は維持 | `dialog_stability_construction_parser_ignores_tests_and_literals`, `dialog_stability_construction_sites_match_source` |
| E | `vendor/egui/src/containers/scroll_area.rs:1242,1710` の内容Uiは親の鎖と切り取り矩形に残る。末尾補正は `:2271` | 内容の移動・高さ・見える高さ・末尾と、上方部品の増減/高さ差を最大5件出す。3条件を満たすscroll-endだけ規則3の位置差から除き、操作ごとの一覧と件数を必ず残す | `dialog_stability_scroll_end_matching`, `dialog_stability_operation_pad_grid`, `dialog_stability_export_batch_file_time` |
| F | image_combineの空の指定先は検証エラーをfooterへ出す (`ui_dialogs/image_combine.rs::footer_error`)。本文が縮み、選択部品が切り取られる | invisibleからも状態を読み、押下成功を記録。隠れた問題を `pressed control became hidden` の規則3・元部品名1行にまとめ、missing/未変化/never activatedへ分裂させない | `dialog_stability_selftest_clipped_pressed_control_retains_state`, `dialog_stability_image_combine_row`, `dialog_stability_image_combine_grid` |
| G | 従来の集計にコマ数・種類別秒数が無い | 操作境界の実時間を分類。準備・開くまで・静止・ホバー・押下・送る・段階の秒/コマ数、押下回数、累積の検査位置数を `timing case=... screen=...` 固定行へ | `dialog_stability_preferences`, `dialog_stability_operation_customize_commands_rows24` |
| H | 今回指定されたサブPCの実測移動 | 下記のKNOWNだけ追加。照合はケース・規則・部品・任意screenのまま。量の照合、0.5pt変更、包括的例外は追加しない | `dialog_stability_image_combine_grid`, `dialog_stability_clipboard_capture_selection`, `dialog_stability_preferences_transfer_exporting` |

### 測り方と時間の分割

`movement.rs` は押下部品の親の鎖にある、縦に切り取られた内容の全体矩形を調べる。
小さい行コンテナだけが偶然条件に合ったことを採用せず、最大の内容範囲を測る。
(a)部品と入れ物のdx/dyがそれぞれ0.5pt以内、(b)内容高が0.5pt超短縮、(c)操作後の内容末尾と切り取り末尾が0.5pt以内、
のすべてを要求する。データが無い場合もlayoutのまま失敗する。規則1/2/opening/4にはこの除外を使わない。
4自己テストは一致例と、短くならない・末尾でない・移動が一致しない3例。
`settled` 各行に同じ説明を付け、規則3の移動/隠れにもframeと操作付き説明を出す。
scroll-end一覧はコマ数ではなく操作番号・部品でまとめる。

分割は内容高を48の連続区間に分け、既に描かれている実在の子ノードへScrollIntoViewする。
区間が1画面より長ければ、実際の切り取り範囲が区間を覆うまで追加で送る。
送り中の窓・外側の比較、4コマの待機、送った後の60コマ・全ホバー点を維持する。
selectorを押す元ケースでは、初期位置に加え、絞り込みで変わった状態の下端の静止・ホバーも維持する。
区間の隙間・目標/内容の消失・下端へ到達不能は失敗。
`dialog_stability_scroll_partitions_cover_full_content` が全区間の無欠落を検査する。
Appは各ケース・各画面で新しく作る。各ケース60秒以内という目標と全体時間は再実行待ち。

TensorRTのレイヤー切替に関して、`vendor/egui/src/widget_rect.rs:168` は空になったlayerのキーを残す。
同じArea IDを持つ古いForegroundと現在のMiddleから、最初のキーだけを選ぶと空の層を読む可能性がある。
probeは現在のWidgetRectがある層を選び、診断にもorder・部品数を残す。
これは検査側の読み先の修正で、製品が1コマ非描画になったという確定ではない。
`dialog_stability_selftest_window_layer_transition` は同一IDのForeground→Middleを描き、共通probeをWindowのResponseとも照合する。

### KNOWNの範囲と未登録部分

- export_batchの5ケースとflipbook_exportの2ケースの「元と同じフォルダ」。指定先の行が消える上方向の移動。
- image_combineの5ケースの形式(JPEG注意行)、gridの全体比率(セル比率行)、5ケースの指定フォルダが隠れる問題。
- 指定された6ケースのopening。clipboard_capture_selectionとimage_combine_reopen_missingの継続する静止/ホバーの伸びは、ログに部品名があるものだけ登録。
- auto_tag_remove/transcript_delete/epub_convertのキャンセル行、preferences_transfer_exportingの状態切替。
- WebP→PNGの+52をKNOWNに入れていない。scroll-endの3条件で判定する。

reopen_missingの静止/ホバーは、受領した両方のログが「ほか19個」で部品名を省略している。
その19件の名前は復元できず、推測した名前や`*`をKNOWNへ追加していない。未登録の差は失敗のまま残る。
指定に無い移動もKNOWNへ追加していない。KNOWNのstale検査も維持する。
次回は省略表とは別に `unregistered-components` の1行へ未登録の全識別名を出し、同じ省略で再調査を繰り返さずに済むようにする。

### 原因未確定の移動

- operation_pad: `preferences/pages.rs:2807` は編集前の割当でプレビューを描き、`:7587` の104×42・wrap付きボタンは次のコマに文字が変わる。
  `vendor/egui/src/ui.rs:1576,1797` のadd_sizedは内容を切り捨てず、`grid.rs:279` は実際の高さを採用するため、長い割当で上のプレビューが伸びることが第一候補。
  編集Gridの可変文字ComboBox (`pages.rs:7803`) もある。サブPCの出力ではgrid/videoのsettledは+16/+14、imageはpeak -16/-14だがsettledは小画面-7のみ。
  全量がどの部品由来かは今回追加した上方部品・内容原点の出力で確認する。KNOWNに入れない。
- export_batch_file_time: 割合の入力行 (`export_batch.rs:471`) はリサイズComboBox (`:448`) より下なので、その追加だけでは上の欄の+21を説明できない。
  窓の原点は不変で、高さだけ+1.5。画面/親サイズで決まる本文の高さ (`ui_dialogs/mod.rs:267`) とeguiのoffset補正が候補。
  内容の高さ・原点・末尾を今回の出力で確認する。原因を確定せずKNOWNへ入れない。

### 変更ファイルと製品側の入口

- 共通: `mod.rs`, `probe.rs`, 新規`movement.rs`, `construction.rs`, `selftest_identity.rs`, `known.rs`。
- ケース: `cases_a.rs`, `cases_b.rs`, `cases_stage2_early.rs`, `cases_stage2_late.rs`, `cases_stage2_late_export.rs`, `cases_stage2_late_more.rs`, `cases_stage2_late_viewer.rs`, `cases_stage2_extra.rs`。
- 環境設定: `cases_preferences.rs`、`cases_preferences/assignments.rs`, `backend.rs`, `children.rs`, `operation.rs`, `operation_controls.rs`, `partition.rs`, `structured.rs`、新規`command_rows.rs`。
- 製品側: `src/ui_dialogs/user_upscale_models.rs` の既存cfg(test)組立関数 `dialog_stability_user_model` のみ。親PreferencesStateと表示要求を作る6行を追加。観測用入口や通常の可視性変更は無い。
- 文書: この引継ぎ書。設計書の既存のt1249fm追記はそのまま保持。

ソースとvendor API、差分の静的照合のみ実施。cargo・テスト・ビルド・fmt・commit・製品起動は実施していない。
`git diff --check` は問題なし。代表テスト名の存在、各48区間の宣言の重複/欠落が無いことをソースから照合した。
製品側ファイルは、既存cfg(test)関数内の追加6行を除くとHEADの本文と一致する。
コンパイル、全件再実行、KNOWNの一致とstale、E/Fの実測説明、分割後の所要時間は未確認。

## これまでのログ受領と候補の順序修正

サブ PC の出力 `C:/home/mimageviewer-subpc/build-results/t1249d/settled.txt` を読み、
段1の[実測表](dialog-stability-stage1-implementation.md)と`known.rs`の説明量を更新した。
1093×614 @1.5 のサイズは範囲指定でdy -27.34、すべてへ戻すと+27.34。
日付は両画面とも日数でdy -14、期間への切替でさらに-14、すべてで+28。
期間指定の部品幅は+84.75、すべてへ戻すと-28.88。
ファイル整理先の一覧開閉はdy ±14.00 / ±13.34。実装者の今回の実行ではない。

画面外で新たに有効になったBより、Bを無効にする既存visibleのCが先に選ばれる経路を、
全visible/hidden候補共通の優先関数で扱う。比較するenabled名集合は操作直前のもので、
ScrollIntoViewでは更新しない。`selftest_order.rs`にBの有効化・追加の2ケースを足し、
共通関数によるB優先と、スクロール後の実際のB押下、後続CがBを無効／削除することを検査する。
この修正後のコンパイル・テスト・整形・ビルド・commit・製品起動は行っていない。

## 範囲と構成

追加修正の利用者報告は、段1の `68cef573a` が205件中201成功・4失敗。今回の変更後の結果ではない。
openingはready完了前も含む最初の可視描画を基準とし、続く4フレームまで窓外形を比較する。
最初の4件の寸法出力も維持する。段2のopeningは上記t1249fの指定範囲をKNOWNへ追加した。それ以外は未登録のまま検出する。

`cases_stage2_early.rs`、`cases_stage2_late*.rs`、`cases_stage2_extra.rs` に残りの窓、
子の確認窓、理由のない進捗窓・通知・アニメーション書き出しを追加した。
`cases_preferences.rs` と同名ディレクトリはExplorerIntegrationを除く41ページ、
操作カスタマイズ、割当編集・ジェスチャ記録・復元・転送の子窓を扱う。
長いEXIF・メニュー・詳細設定はケースを分ける。ページ名はPreferencesPageのソースと照合する。
段2追加時の登録はAppケース計283件 (段1の17件を含む)、環境設定関連130件。今回さらに全行スクロールの分割96ケースを追加した。
これは実行件数の記録ではなく、ケース参照とテスト識別子をソースから照合した数。

理由114件を103件Cases・10件NotWindow・1件Unavailableへ分類した。
PendingとMAX_PENDINGを削除し、Unavailableは件数でなく `{depth_export}` と照合する。
作成場所の `construction.rs` / `construction_sites.rs` は148組・172呼出しについて、
Window / Modal / ModalWindow / startup modalと共通確認ヘルパーの呼出元を
`(ファイル, 関数名)` で数える。コメント・文字列・テスト専用項目を除き、行番号はキーにしない。

スクロールの所属は段1の親の鎖・切り取り・実際の移動による判定を維持する。
製品の観測用フックは追加しない。切り取られた未分類の選択部品もchoices失敗にする。
宣言済みの押下先へ送った位置で静止・ホバーを検査する。
読むだけの長い一覧も下へ送る。仮想行は画面外ノードがないので、切り取られた中身の
表示済み子部品へAccessKitのScrollDownを送り、位置が止まった後で静止・ホバーを検査する。
送っている全区間で窓と外側を比較し、同じ相対位置の静止・ホバーは繰り返さない。
独立したScrollAreaのoffset・WindowのResponseと共通probeを突き合わせる自己テストも追加した。
ScrollDownが持つ既定の0.1秒アニメーションは、合成したその操作だけ、公開Ui APIでScrollIntoViewと同じ即時スクロールにする。
4フレームの待機を延ばしたり、途中の外側比較を省いたりしない。

初期状態から別の部品を無効にする選択は、下書き状態を分けて各部品を実際に押す。
一括エクスポートの更新日時保持と上書き、画像結合の全体比率と辺をそろえない配置を別ケースにした。
大きなページでは明示した部品を分割し、他の分割が担当する部品は理由つきSkipとする。
各ケースは新しいAppを使い、Appの使い回しや測定条件の削減はしない。

手作りのEXIF見出しはAccessKitのselectedが常にfalseで、文字だけが変わる。
probeの選択状態に解決済みの文字も含め、その実例の自己テストを追加した。幾何の判定は変えない。
焼き込みの累積チェックは、押したセルが点灯したままで後段セルだけが消える。
このセルだけはClickWitnessに変化する同じ行の部品名を明示し、次の描画でその状態変化を要求する。
押したセルの全フレームの位置判定は同じ。今回の修正で、成功した通常チェックも名前単位で1回だけ押し、自動往復は廃止した。
下書きの段階値とResponse矩形を別に確認する自己テストを追加した。
`Case.before_frame` はテスト専用wrapperから各UI passの直前に呼び、準備のフレーム番号・進捗時計を固定する。
raw input / logic / ui / outputは本物のAppへ委譲し、pass数や製品処理は変えない。

## 開けない範囲

| 対象 | 根拠と扱い |
| --- | --- |
| 理由 `depth_export` | `src/app/depth_export.rs::Operation` は全段階で `Arc<DepthRenderResources>` を必須保持。実GPUテクスチャが必要。理由一覧の唯一のUnavailable |
| loop animation 書き出し・リセット確認 | `src/ui_loop_anim.rs::Editing` はGPU資源を保持。`src/loop_anim/render.rs:242..257` の生成はDevice / QueueとTexture / Viewが必要。作成場所の除外理由。GPU不要のChooseDraft確認はケースあり |
| ExplorerIntegration | `preferences/pages.rs::draw_explorer_integration` は描くだけで実SendTo / レジストリ状態を取得する。ページを描かず一覧に理由を残す |
| AI failure通知の専用入力 | Appは `ai/failure_notice.rs:28..37` のprivateなprocess-global OnceLockを読む。製品offerは環境/GPU調査workerを開始する。安全に戻せるApp入力がなく、共有 `draw_notice` はprevious_run_noticeで検査する。専用入力の実App検査は除外理由に明記。製品に描画差替えフックを足さない |
| startup worker notice / snapshot fixture | `ui_dialogs/mod.rs::draw_startup_worker_notice` はsnapshot fixtureからだけ呼ばれる。archive / settings_restoreのfixture専用作成箇所も実App入口と区別して記録 |
| new_folder / rename、作業画面、メニュー | 段1のNotWindow分類を維持。実Windowsの窓を起動しない。flipbook / loop_animの作業画面と、その上の子窓は別に扱う |

## 未確認

コンパイル、全件実行、choicesの表示・押下実績、スクロール後の結果、新しい動きと量、
既知エントリのstale、nextest並列で1分以内という目安は統括側の実行待ち。
不具合が出たら製品修正や許容差の変更で通さず、その結果を引き継ぐ。

## 押さない部品と理由

個別の名前・種類・出現番号と監査箇所は各ケースのchoicesと英語コメントが正本。
未知の選択部品を役割だけで自動的にSkipへ入れる分類は設けない。

| 操作の組 | 押さない理由 |
| --- | --- |
| 実行・確定・適用・保存・削除・クリア・復元・書き出し | ファイル / DB / 設定保存や実workerを開始する。下書きだけを操作 |
| ファイル・フォルダ・画像・フォントの選択 | rfd / Windowsの窓、実ファイルの読込・列挙・コピーへ届く |
| アドオンの取得・削除、更新確認、AI送信、外部リンク | 通信、プロセス起動、環境調査、実ファイル操作へ届く |
| AI連携の許可範囲・公開情報のチェック | 選択すると即時に権限設定の保存workerを開始 (`agent_integration.rs`) |
| ボード管理の「常に手前」・開く・作成・削除 | 実際のネイティブサービスへコマンドを送る |
| ブラウザ連携の適用、ExplorerIntegrationへの移動 | レジストリ・実OS連携へ届く |
| コピー・コピーして閉じる | 実クリップボードを書き換える |
| テキスト等の挿入プリセット | 挿入と保存へ届く。描画だけで選択を示しAccessKit状態のない普通のボタンも押さない |
| Systemテーマ、閉じる・キャンセル | Systemは実OS状態を読む。残りは選択状態がなく、測定中の窓を閉じる |
| フォント選択 | draft変更後にpreview workerがフォントを読む。catalogとpreview keyを固定したページは描く |
| 別ページ・別分割の担当部品 | 専用ケースで押す。依存値はそのケース開始時に組み立てる。空のプリセット一覧は項目がない |

## 動きの候補 (コード読み・未実測)

中央のModalは高さがΔh増えると原則dy=-Δh/2。画面端の拘束で量は変わる。
以下を新しいKNOWN / ALLOWEDには追加していない。押下部品自体の移動と状態切替での窓の変化を区別する。

| 窓・操作 | 見込みとコード上の原因 |
| --- | --- |
| subfolder expansion・サイズ範囲 / 日付の日数・期間指定 | 段1の既知。2行で約-28pt、1行で約-14pt。中央Modalの条件欄が増える |
| file organize・対象一覧の開閉 | 段1の既知。約-14pt。中央Modalの本文が変わる |
| folder targets / metadata transfer・Counting / Running / 結果 | 段1の既知。説明・進捗・操作行の高さが違う。実測値は段1の表を維持 |
| 初回設定・ページ表示 / ビューワ選択 | 下位部品の有効化を変えるが、部品は描いたまま。行数を増やす分岐ではない。小画面のスクロール先も検査 |
| 設定取り込み・説明 / 進行 / 結果 | `preferences/transfer.rs:216, 269..320` の中央Modal。書き出し中の本文8行相当が、完了の文と閉じる行へ減る。固定状態の切替でdh約-100〜-200pt、dy約+50〜+100ptが粗い見込み (折返し・フォント次第、未実測)。正確には高さ差Δhに対し-Δh/2。実処理を始めるボタンは押さない |
| collections・名前 / 削除 / 取込確認 | 各中央Modalは別ID。検証文・取込結果の行数で高さが変わり得る。確定操作は押さない |
| edit bundle・確認 / 待機 / 実行、smart folder・走査 / 確認 | 本文とボタン構成が違う固定状態を別ケースで開く。異なる窓IDの切替を同じ押下部品の移動とは扱わない |
| 外部ツール・確認 / 準備 / materialize | 中央Modalの件数・ネットワーク警告・進捗文による高さ差。開始ボタンは押さず固定状態を描く |
| その他の破棄・削除・背景色・スクリプト・ループ構成確認 | 監査したchoicesに、押すと行数が変わる選択部品はない。確定ボタンは押さない。静止・ホバーは検査 |

EPUB変換・キャッシュ作成・ボード管理・TensorRT・clipboard・前回終了通知などは本文が変わるが、
通常の上端指定のWindow。中央Modalと混同せず、窓・部品・必要なphaseアンカーを共通規則で測る。

## 追加・拡張した cfg(test) の入口

以下は状態を組み立てるためだけの入口。時計・フレーム固定も既存状態の組立てで、観測用フックではない。
設定familyのRunningはJoinHandleが必要なので、Contextが保持するsenderの破棄で終わるI/Oのない受信待ちthreadを使う。
VLMは既存cfg(test)関数の可視性のみ拡張した。

<!-- constructor inventory -->
| ファイル | cfg(test) の入口 |
| --- | --- |
| `src/app/book_composition_editor.rs` | `dialog_stability_composition_editor` (L48), `dialog_stability_composition_confirmation` (L57) |
| `src/app/folder_manual_order.rs` | `dialog_stability_folder_order_reset` (L22) |
| `src/app/image_folder_zip_operation.rs` | `dialog_stability_image_folder_zip` (L16) |
| `src/app/mask_detect.rs` | `dialog_stability_mask_detect_progress` (L168) |
| `src/app/saved_group_actions.rs` | `dialog_stability_saved_group` (L79) |
| `src/app/sidecar_restore.rs` | `dialog_stability_fixture_hold` (L863) |
| `src/app/smart_folder.rs` | `dialog_stability_smart` (L148), `receiver` (L149) |
| `src/auto_tag_job.rs` | `dialog_stability_auto_tag_progress` (L1019), `dialog_stability_auto_tag_clock` (L1030) |
| `src/clipboard_capture/fetch.rs` | `dialog_stability_fixture` (L1155) |
| `src/edit_bundle_bulk.rs` | `dialog_stability_target` (L331), `dialog_stability_other` (L338), `dialog_stability_reset` (L367) |
| `src/external_tool.rs` | `dialog_stability_external` (L7327), `dialog_stability_hold_external_preparing` (L7369) |
| `src/remote_ipc/ui.rs` | `dialog_stability_remote_logout` (L225) |
| `src/settings_restore.rs` | `for_dialog_stability` (L249) |
| `src/ui_dialogs/agent_integration.rs` | `dialog_stability_agent_registration` (L1571), `dialog_stability_agent_main` (L1591) |
| `src/ui_dialogs/asr_addon.rs` | `dialog_stability_fixture` (L635) |
| `src/ui_dialogs/caption_job.rs` | `dialog_stability_caption_progress` (L1926), `dialog_stability_caption_clock` (L1937) |
| `src/ui_dialogs/clipboard_capture.rs` | `dialog_stability_clipboard` (L910) |
| `src/ui_dialogs/collections.rs` | `dialog_stability_collection` (L9982), `dialog_stability_collection_import` (L9999), `dialog_stability_collection_status` (L10006) |
| `src/ui_dialogs/cover_crop.rs` | `dialog_stability_fixture` (L110), `dialog_stability_fail` (L119) |
| `src/ui_dialogs/depth_addon.rs` | `dialog_stability_confirm` (L63) |
| `src/ui_dialogs/epub_batch_convert.rs` | `dialog_stability_running` (L36) |
| `src/ui_dialogs/epub_convert.rs` | `dialog_stability_confirm` (L94) |
| `src/ui_dialogs/export_batch.rs` | `dialog_stability_empty` (L731) |
| `src/ui_dialogs/image_combine.rs` | `dialog_stability_draft` (L202) |
| `src/ui_dialogs/image_combine/reopen.rs` | `dialog_stability_combine_reopen` (L62) |
| `src/ui_dialogs/mangajanai_addon.rs` | `dialog_stability_confirm` (L48) |
| `src/ui_dialogs/preferences.rs` | `for_dialog_stability` (L2613), `dialog_stability_group` (L2685), `dialog_stability_confirmation` (L2712) |
| `src/ui_dialogs/sana_colorize_addon.rs` | `dialog_stability_confirm` (L97) |
| `src/ui_dialogs/settings_restore.rs` | `dialog_stability_running` (L63), `for_dialog_stability` (L73) |
| `src/ui_dialogs/tagger_addon.rs` | `dialog_stability_fixture` (L1268) |
| `src/ui_dialogs/transcript_job.rs` | `dialog_stability_transcript_progress` (L1028) |
| `src/ui_dialogs/trt_install.rs` | `dialog_stability_fixture` (L737) |
| `src/ui_dialogs/user_upscale_models.rs` | `dialog_stability_user_model` (L58) |
| `src/ui_dialogs/vlm_addon.rs` | `set_confirmation_for_test` (L69) |
| `src/ui_flipbook.rs` | `dialog_stability_flipbook_export` (L1722) |
| `src/ui_loop_anim.rs` | `dialog_stability_loop_draft` (L40) |

## 変更ファイル

- `docs/dialog-stability-stage1-implementation.md`
- `docs/dialog-stability-stage2-implementation.md`
- `docs/dialog-stability-test-plan.md`
- `src/app/book_composition_editor.rs`
- `src/app/folder_manual_order.rs`
- `src/app/image_folder_zip_operation.rs`
- `src/app/mask_detect.rs`
- `src/app/saved_group_actions.rs`
- `src/app/sidecar_restore.rs`
- `src/app/smart_folder.rs`
- `src/app/tests/dialog_stability/cases_a.rs`
- `src/app/tests/dialog_stability/cases_b.rs`
- `src/app/tests/dialog_stability/cases_preferences.rs`
- `src/app/tests/dialog_stability/cases_preferences/assignments.rs`
- `src/app/tests/dialog_stability/cases_preferences/backend.rs`
- `src/app/tests/dialog_stability/cases_preferences/children.rs`
- `src/app/tests/dialog_stability/cases_preferences/controls.rs`
- `src/app/tests/dialog_stability/cases_preferences/operation.rs`
- `src/app/tests/dialog_stability/cases_preferences/operation_controls.rs`
- `src/app/tests/dialog_stability/cases_preferences/partition.rs`
- `src/app/tests/dialog_stability/cases_preferences/structured.rs`
- `src/app/tests/dialog_stability/cases_stage2_early.rs`
- `src/app/tests/dialog_stability/cases_stage2_extra.rs`
- `src/app/tests/dialog_stability/cases_stage2_late.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_animation.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_export.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_more.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_remaining.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_viewer.rs`
- `src/app/tests/dialog_stability/construction.rs`
- `src/app/tests/dialog_stability/construction_sites.rs`
- `src/app/tests/dialog_stability/inventory.rs`
- `src/app/tests/dialog_stability/mod.rs`
- `src/app/tests/dialog_stability/probe.rs`
- `src/app/tests/dialog_stability/selftest_identity.rs`
- `src/app/tests/dialog_stability/selftest_stage2.rs`
- `src/app/tests/typing/inventory.rs`
- `src/app/tests/typing/mod.rs`
- `src/auto_tag_job.rs`
- `src/clipboard_capture/fetch.rs`
- `src/edit_bundle_bulk.rs`
- `src/external_tool.rs`
- `src/remote_ipc/ui.rs`
- `src/settings_restore.rs`
- `src/ui_dialogs/agent_integration.rs`
- `src/ui_dialogs/asr_addon.rs`
- `src/ui_dialogs/caption_job.rs`
- `src/ui_dialogs/clipboard_capture.rs`
- `src/ui_dialogs/collections.rs`
- `src/ui_dialogs/cover_crop.rs`
- `src/ui_dialogs/depth_addon.rs`
- `src/ui_dialogs/epub_batch_convert.rs`
- `src/ui_dialogs/epub_convert.rs`
- `src/ui_dialogs/export_batch.rs`
- `src/ui_dialogs/image_combine.rs`
- `src/ui_dialogs/image_combine/reopen.rs`
- `src/ui_dialogs/mangajanai_addon.rs`
- `src/ui_dialogs/preferences.rs`
- `src/ui_dialogs/sana_colorize_addon.rs`
- `src/ui_dialogs/settings_restore.rs`
- `src/ui_dialogs/tagger_addon.rs`
- `src/ui_dialogs/transcript_job.rs`
- `src/ui_dialogs/trt_install.rs`
- `src/ui_dialogs/user_upscale_models.rs`
- `src/ui_dialogs/vlm_addon.rs`
- `src/ui_flipbook.rs`
- `src/ui_loop_anim.rs`


## 今回の変更ファイル (案A)

- `.config/nextest-release-only.txt`
- `docs/development-build-and-test.md`
- `docs/dialog-stability-stage2-implementation.md`
- `docs/dialog-stability-test-plan.md`
- `scripts/summarize-dialog-stability-timing.py`
- `scripts/test-lib-full.ps1`
- `scripts/test-lib-preflight.ps1`
- `scripts/test-test-tools.ps1`
- `scripts/test-tools-common.ps1`
- `src/app/tests/dialog_stability/cases_a.rs`
- `src/app/tests/dialog_stability/cases_b.rs`
- `src/app/tests/dialog_stability/cases_preferences.rs`
- `src/app/tests/dialog_stability/cases_preferences/command_rows.rs`
- `src/app/tests/dialog_stability/cases_preferences/operation.rs`
- `src/app/tests/dialog_stability/cases_preferences/partition.rs`
- `src/app/tests/dialog_stability/cases_stage2_early.rs`
- `src/app/tests/dialog_stability/cases_stage2_extra.rs`
- `src/app/tests/dialog_stability/cases_stage2_late.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_more.rs`
- `src/app/tests/dialog_stability/construction.rs`
- `src/app/tests/dialog_stability/construction_sites.rs`
- `src/app/tests/dialog_stability/growth.rs`
- `src/app/tests/dialog_stability/inventory.rs`
- `src/app/tests/dialog_stability/known.rs`
- `src/app/tests/dialog_stability/mod.rs`
- `src/app/tests/dialog_stability/selftest.rs`
- `src/ui_dialogs/about.rs`
- `src/ui_dialogs/preferences.rs`
- `src/ui_dialogs/preferences/pages.rs`
