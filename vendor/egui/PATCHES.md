# egui 0.38.0 のローカル変更（段2a-1／2a-2／2a-3）

更新基準: [egui 0.38 更新計画](../../docs/egui-0.38-update-plan.md) §1・§3・§4（2026-12-15）。
原本: crates.io `egui` 0.38.0、archive SHA-256 `e31ec8afef9124ff0d878187fc02023e61af8823e328bbefd4a4c2b112ca438b`。
上流 commit: `21a8dcf42b84f2e8cbdcfd8b2b414488535d0d67`（`crates/egui`）。
原本ファイル inventory は [upstream-provenance.json](../upstream-provenance.json)。
再取り込みは `python vendor/import-upstream.py --version 0.38.0 egui`（既存の配置先は上書きしない）。

各節の「0.38.0 判定」が今回の採否。既存 mIV 差分は上流と重なる箇所も含めて維持し、
採否を変える箇所は明記する。旧版の設計・実行結果・レビュー・準備 graph の記述は履歴として残す。
それらを0.38での成功・合意へ読み替えない。今回の cargo・製品起動・実機検証は未実施。

## §1.1202: 再表示の窓を同じ pass の押下より上に置く (2026-12-23)

目的: 子を閉じて親を押した後、押下と再表示が同じ pass に入ると、以前の親が上という順が
安定ソートで残っていた。`src/memory/mod.rs` の `Areas` に一時集合 `touched` を追加し、
`(Order, 段)` で安定ソートする。段2は既存の `wants_to_be_on_top`、段1は `touched`。
両集合は pass 終了時に消す。`src/containers/area.rs` は、新しく見えた
`Window | Modal | Popup | Menu` だけ段2、押下・ドラッグとそれ以外の再表示は段1へ送る。
公開 `move_to_top` の署名・可視化・明示昇格の意味、Order 境界、サブレイヤー処理は維持。
`wants_to_be_on_top` の名前と serde 形式は保持し、`touched` は serde(skip) とする。

上流への復帰・更新時は `containers/section1202_tests.rs` と `memory/section1202_tests.rs` を比較する。
同時押下/離し・別 pass・タップによる窓の再表示と入力到達、種類別優先度、明示要求との合成、
HUD 再表示中のパネル操作、Foreground ComboBox の sizing 後の選択、discard 後の順序、
別 viewport、旧 serde 形式 (`--features persistence`) が保たれることを確認してから差分を外す。
本体の `section1202` と自動検出・modal_backdrop の回帰も対象。
検証 (2026-12-23、run-heavy): vendor egui の lib 308/308、本体の関連 1166/1166 成功。段の区別を無くすと vendor 5 件・
本体 2 件が、構成エディタの `set_sublayer` を外すと構成の確認の 1 件が失敗することも確かめた。
独立レビュー (gpt-6.3-astra / high) は設計・実装とも ACCEPT。実機での確認は未実施。
fade 中の即再表示と本の構成エディタの frame 単位の二重描画抑止は対象外。

## §1.1115: focus が続く1行欄の押下と入力を届いた順に処理する (2026-12-16)

0.38.0 判定: 実装。上流の TextEdit は pass 全体の入力を押下より先に処理するため、
クリック直後の文字が古い入力位置へ入り、hint の空の配置が入力位置を先頭へ戻していた。
正本は [設計 r4 §4](../../docs/text-edit-press-order-1115-plan.md#4-直し方)。

| ファイル / hunk | 変更と保持する規則 |
| --- | --- |
| `src/widgets/text_edit/builder.rs` / `press_order_plan` | handle_events 入口で共通条件1〜8を1回判定。押下先証跡、raw events、button_edges、drag snapshot と focus を使う。範囲外では部分1・2とも効かせない |
| 同ファイル / `show_returning_text` | hint 描画用の空の配置を維持し、位置決めと後半の cursor 読み取りに適用済みの編集用配置を使う。条件9では raw 押下を境に個別にフィルタし、前半・押下・後半の順にする。後半前に focus filter を再設定。押下座標は layer 座標へ変換 |
| 同ファイル / `events`・`EventsPhase`・`feed_event_state` | undo の feed は前後の2回だけ。prev_cursor_range は前半前、最終 cursor は押下・後半後、changed は OR、mark_changed は1か所。AccessKit の値設定は前半だけ。password の秘匿・pointer_interaction・IME 中断規則は維持 |

回帰は `src/app/tests/typing/click_then_type.rs` と `src/ui_history_field.rs` の予約 focus テスト。
既存11件 (ignore 1件と App のテストを含む) は保持。
前後の文字と cursor、部分1の出力、範囲外のクリック・IME・欄切替・drag・capture、
Undo/Redo・矢印・Tab/Enter・password・AccessKit と次 pass の自動幅を検査する。
2026-12-16、レビュー修正前の run-heavy 経由の `click_then_type` 38 件 (`--run-ignored all`) で 37 件成功。失敗は §1.1116 へ回した
`#[ignore]` の 1 件 (押下で focus を得る pass の文字、範囲外) だけ。上流の egui へは報告しない (利用者の判断)。実機確認は未実施。

レビュー修正1: 分割する入力列は判定時の同じ `ui.input` 内で前後をフィルタして保存し、
途中の layouter / atom が live events を消費しても境目がずれないようにした。
後半の配置は `events` が更新したものをそのまま使い、重複配置を撤去。
drag snapshot の取得は押下先証跡の適格性を確認した後だけにした。
focus filter の次 pass、範囲外の旧結果、押下座標・フィルタ前の境目・入力列消費、
タグ確定と予約 focus の回帰を追加・強化。2026-12-16、`click_then_type` 46 件で 45 件成功 (失敗は §1.1116 の ignore 1 件)。同じ 46 件を変更前の builder.rs (4e9771586) でも流し、変更前でも成功する 26 件 (範囲外の固定 24 件と対照 2 件) を確かめた。
実装の 3 回目の独立レビューで ACCEPT。2026-12-17、ブランチの本体 lib 全件 26414 件成功 (run-heavy `-FullTest`)、UI スナップショット 317 件成功。

## §1.1115 IME: 同じ pass のクリック後に始まる変換を押下の後に処理する (2026-12-17)

正本は [IME 設計 r6 §9](../../docs/text-edit-press-order-1115-plan.md#9-ime-オンのとき-再開2026-12-17)。
`src/widgets/text_edit/builder.rs` の既存 `press_order_plan` の条件8を8a〜8cへ狭め、
押下後に IME がある場合は9a〜9e (入口の mutable な IME owner、最初の Enabled、同じ pass の単一クリックの離し、
通常の編集・選択が混ざらない後半) を追加。離しの `PointerButtonTime` と
`PointerInputProvenance` も許す。r5 では App が毎フレーム末尾へ追加する `ModifiersChanged` も値を問わず許す。
Shift は従来どおり条件6 (押下時・pass 最終の修飾キー) で外す。IME の有無を条件9にも反映する。
r6 は IME の9dをフィルタ前の列で検査し、9aに mutable buffer を追加。
共通条件10は IME オン・オフとも focus_direction == None のみ (レビュー2後の統括決定)。
IME オフの raw filtered-key 検査は撤去し、実際の移動要求がある場合に Whole に戻す。
IME の raw 9d は維持し、フィルタで落ちる Tab/Escape を含む押されたキーを除外する (標準 singleline は矢印を通す)。
plan が対象とした IME 経路だけ、押下自身の `interrupt_ime()` を省き、後半の変換を維持する。
ほかの中断要求は消さず、IME オフの中断規則・範囲外の Whole 経路は従来どおり。

回帰は `src/app/tests/typing/click_then_type.rs` に r5 まで21テスト、r6 修正で10テストを追加し、既存テストを強化。
vendor の `press_order_tests.rs` は API を広げず、Tab policy と同じ callback 後の focus_direction == None と xabc を検査。
文字列・caret・押下 pass の `platform_output.ime.should_interrupt_composition`、
実時刻付き単一クリック、正規化後の取消イベント列、次 pass の候補窓位置、実 App のタグ下書きを検査する。
範囲外の期待値は変更前のソースから導出し、実測値ではない (§9.8 に記録)。
r4 の共有 runner 結果は Field-level IME テスト成功、App の中断要求の検査失敗と統括から受領。
r5 で末尾 `ModifiersChanged(NONE)` の変換継続と `ModifiersChanged(SHIFT)` の従来結果・中断要求を検査する
2テストを追加し、既存 App テストは維持。Shift の旧結果はソースから導出した期待値で、実測値ではない。
実装担当は利用者の指示により cargo・ビルド・テストを実行しておらず、今回のコミットもしていない。
r5 `2377edec2` の共有 runner click_then_type + ime は1217/1217成功、レビュー2全文には全 lib 26491件成功・151件スキップも記載。
初回実装レビューは Astra REVISE (P2 1 / P3 2、製品コードは問題なし・r5 は安全と評価)、
agy REVISE (P1 1 / P2 1 / P3 1)。r6 `ee3c7ba19` は絞り込み1225/1225成功、レビュー2は REVISE (P1なし / P2 2 / P3 3)。
`75ded9841` (レビュー 2 の修正) は共有 runner で絞り込み1227/1227成功・vendor egui `press_order|text_edit` 5/5 成功。レビュー 3 は ACCEPT (P1・P2 なし、P3 2 件は文書の記録で、この記録で対応)。最終版の本体 lib 全件と実機確認は未実施。
policy 無しの plain egui の第二欄 Tab テスト2件は旧 Whole を固定。旧欄の残存は既存 §1.1116 の範囲外の入力 owner 問題。
実アプリは main eframe Context (ROOT・F12 detached・他 viewport) と native presenter Context の両方に Tab policy がある。
実 policy 付きの追加テストでは IME オフは xabc / C(1,1)、IME オンは raw 9d により Whole の t / C(0,0)、いずれも第一欄 focus。

## §1.1031: live の数値入力を focus 喪失後に再解析して書かない (2026-12-16)

`src/widgets/drag_value.rs` の focus 喪失後の再解析による書き込みを
`update_while_editing == false` の場合だけにした。live の欄では TextEdit の changed で
最終の IME 確定も書くため、古い文字列を再解析すると変更後の相手の範囲で別の値を作ってしまう。
文字列の除去、live 更新、確定時だけ書く欄の既存の経路は保持する。
`src/widgets/drag_value_numeric_edit_tests.rs` に実 Context の headless 回帰を追加。
範囲を戻した後の focus 喪失、custom parser、IME 確定と Enter/クリック、deferred の経路、
矢印/AccessKit の setter 制約、表示のみでの保存値の保持を検査する。
既存の `slider_tests` の §1.445 丸め回帰も引き続き対象。cargo・テスト実行は設計担当へ引き継ぐ。

## §1.1074 P2: 押下の位置から click / drag の候補を決める（段2、2026-12-16）

0.38.0 判定: 実装。押下と移動が同じ pass、離しが次の pass になると、
上流の集約は pass 最後のポインタ位置を押下先として持ち越す。
履歴行と × などの境界で押した側と違う操作になるため、押下位置の hit-test を共有する。
設計の正本は [更新計画 §5](../../docs/egui-0.38-update-plan.md#5-段-2-11074-p2-の-egui-側の修正-押下先を押下の位置で決める)。

| ファイル / hunk | 変更と保持する規則 |
| --- | --- |
| `src/context.rs` / `ContextImpl::begin_pass` の `viewport.hits` 計算直後 | raw `PointerButton { pressed: true }` ごとに押下位置の `WidgetHits` を押下順で1回だけ作る。既存の `pointer_button_targets` と `interact` が同じ pass-local 列を読み、証跡内の重複 hit-test は撤去する。最後の位置の `viewport.hits` は hover / drag 継続用に残す |
| `src/interaction.rs` / `interact` の引数と `PointerEvent::Pressed` | n番目の押下は列のn番目の click / drag 候補を使う。候補が `None` のときだけ置く既存条件、Escape・long touch の前処理順、release、drag 継続・終端はそのまま。列長不一致は debug assertion、release は新しい候補を置かない。`InteractionState` の field は増やさない |
| `src/context.rs` / test module 宣言、`src/context/press_position_tests.rs`、`src/interaction.rs` / `press_hit_count_tests` | 実 Context / RawInput の入力遷移と、候補列の長さの契約を検査する |

証跡は focus 喪失で capture を外し、集約は外さない既存の違いを維持する。
この不整合の統合は段2の範囲外であり、対照テストで今の結果を固定する。
viewport の生成・退役や、本体の部品側に独自の押下保持は足さない。
今回の cargo・コンパイル・テスト・製品起動は未実施。

段2修正1 (2026-12-16): 親子viewportのテストはResponseをpass外で評価せず、
`facts` 内でbutton別のclickと各flagを値へ固定する。`clicked_by` が現在のviewport入力を
読むため、子pass終了後の評価は親の入力を混ぜていた。全9件の共通観測を修正し、
親子の別buttonの非発火と、後続pass後の記録済み結果の保持も検査する。
hit-test / captureの製品実装は変更しない。修正後のコンパイル・実行は未確認。

## §1.1071: #8925 の再右クリックでの開き直しを戻す（2026-12-15）

0.38.0 判定: **リリース済みの挙動を保つため、#8925 の再右クリックの開き直しを戻す (統括判断 2026-12-15)。** 開いているメニューの持ち主をもう一度右クリックすると、0.37 と同じく閉じる。上流の新しい挙動に合わせるかは、必要になったときに別件として相談する。

pristine 0.37.0 と 0.38.0 の `src/containers/popup.rs` の差分は、`just_opened` の追加、
Memory の `Bool(true)` での再設定、close 用の押下所有判定の置換の3点だけ。
この3点だけを戻し、`was_open_last_frame` を押下所有の基準にする。
開いているメニュー上／同じ owner の別位置への再右クリックは、既存の click close 処理で閉じる。
初回のクリック／押下で開いたメニューを同じ click／release で閉じない既存処理は残す。

変更は single-line TextEdit に限定されない。`Popup::context_menu`、`Response::context_menu`、
`Response::container_context_menu` 等が通る `Popup::show` の Memory `Bool(true)` 全体が対象。
他の上流修正、既存の sizing pass と mIV の retained popup ID getter、menu の項目実行、
外側クリックと Escape の close、focus／IME policy は変更しない。
mIV 側に guard・強制 close・遅延を追加しない。

`src/containers/popup_tests.rs` に実 Context／RawInput の headless 回帰8件を追加。
初回クリック、初回押下→release、同じ位置／同じ owner の別位置／owner 外の再右クリック、
項目の左クリック実行、外側の左クリック、Escape を検査する。
既存の本体 singleline context menu 回帰は変更しない。
本修正では cargo を実行していないため、追加回帰を含むコンパイル・テスト結果は未確認。

## §1.1021: Opt-in tooltip in a layer with an open popup (2026-12-08)

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

`Tooltip::for_enabled_in_popup(response)` を追加。同じ layer に開いた popup がある場合の
抑止だけを外し、サブメニューを開いた menu 行でも説明を表示できるようにする。
判定は内部の `should_show_tooltip_impl` で共有し、遅延・grace・スクロール後・クリック後・
drag・hover・1 layer 1 tooltip・everything_is_visible 等は既定と同じ。
公開 `should_show_tooltip` のシグネチャと挙動、`for_enabled`／`for_disabled` は変えない。
`Response::on_hover_text_in_popup(text)` は既存の `describe_for_accessibility` を呼び、
tooltip 幅と Label の組み立てを private helper で `on_hover_text` と共有する。
`on_hover_text` の挙動は変えず、AccessKit の規則を本体へ複製しない。
mIV は場所欄の候補行・再帰サブメニュー行・「…」の祖先行だけでこの Response API を使い、
帯と履歴は既定を保つ。

回帰は `containers::tooltip::tests::section1021_default_tooltip_stays_suppressed_with_open_popup`
（実 popup を同じ layer に開き、既定は抑止、opt-in は遅延後に可視内容を表示）と
`section1021_popup_tooltip_waits_for_delay`（opt-in でも遅延前は非表示）。
両テストは Tooltip API と `Response::on_hover_text_in_popup` の両経路を検査し、
遅延後の本文が可視の AccessKit ツリーにあることを確かめる。
本体の `address_breadcrumb::tests::breadcrumb_*tooltip*` は長短のフォルダ行・兄弟の leaf・
再帰・「…」の既定 gate を検査する。時刻を明示し、grace を 0 にして、初回の不可視 sizing pass
と幅の確定を経たフルパス本文で確認する。cargo／テスト実行は設計担当の共有 runner 待ち。

`vendor/upstream-provenance.json` と `vendor/import-upstream.py` は pristine upstream の
inventory／取り込み手順として変更しない。上流更新時は本 API と回帰を一緒に移す。

## §1.999: Opt-in sideways submenu placement (2026-12-08)

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

`SubMenu::side_popup(anchor, outer_width)` を追加。呼び出し側が内容高から下端overflow分だけ
上へずらしたanchorを渡し、eguiはRIGHT_START／LEFT_STARTだけを横幅で選ぶ。
前passの高さがリサイズ前のままでもside選択を妨げないよう、`RectAlign::find_best_align`
へ横幅と高さ0を渡してから選んだalignだけをPopupへ指定する。上下のalignは使わない。
明示widthが保存済みwidthと1物理pixelを超えて異なるときだけsizing passを要求し、
狭幅への変更中に古いwidthが親行の名前を覆う描画を見せない。widthが一致したら通常描画へ戻る。

popupのanchorだけを差し替え、元の `button_response.rect` によるhover、clip、focus、
キー進入、menu ownershipとclose処理は変えない。指定なしのSubMenuは既定の配置を維持する。
mIVのパンくず候補でのみ使い、狭幅時の幅制限やviewport高の計算は本体が所有する。
nativeと同じ行揃えには、呼出側が行anchorをframe上下余白の合計の半分だけ縦へ
広げてからoverflowを補正し、横は行rectの左右を保つ。`section1999_side_popup_matches_native_row_alignment_and_gap`
で、overflowがない先頭行と親行の上端、および既定SubMenuと横gapが一致することを検査する。
回帰はeguiの `section1999_side_popup_keeps_hover_at_button`／
`section1999_default_submenu_keeps_native_anchor` と、本体の `address_breadcrumb::tests::`
（少数／多数／全高、左配置、狭幅、リサイズ、repaint停止）。cargo／実行結果は共有runner待ち。

`vendor/upstream-provenance.json` と `vendor/import-upstream.py` はpristine upstreamの
原本・SHA-256 inventory／取り込み手順なので変更しない。ローカル差分は本節と追跡済み
`src/containers/menu.rs` に記録する。上流更新時にはopt-in APIと上記回帰を一緒に移す。

## §1.728: Resize grip hit area covers the painted grip (2026-12-07)

0.38.0 判定: 判断変更。resize_corner_geometry を共有する規則を保ち、描画色は上流 resize_stroke (#8903) に合わせる。

角の resize handle は角を中心とする ±10 pt の正方形だったが、描画する grip は
角丸に合わせて内側へずらすため、その内側部分が hit area の外に出ていた。
`WindowDrag::Anywhere` の窓ではそこを押すと Area が drag を取り、縮小の代わりに
窓が移動した。スクロールできる一覧では ScrollArea が取る場合もあり、問題を隠していた。
`resize_corner_geometry` が描画する角（一方向だけの resize 時の選択も含む）と grip rect を
一度の規則で決め、描画と hit area が共有する。その角の `interact_rect` だけを従来の
正方形と grip rect の和へ広げ、描画した grip 全体を角の handle 内に収める。
描画位置・offset・色、widget の `rect`、辺と他の角の hit area、handle の ID・名前・順序・
`move_to_top`、`resize_grab_radius_*` の既定値、`WindowDrag` と hit-test の規則は変えない。
本体の窓の最小サイズや drag 設定にも変更を加えない。

egui の回帰は `section1728_painted_grip_resizes_drag_anywhere_window`、
`section1728_painted_grip_resizes_title_bar_window`、
`section1728_drag_anywhere_body_still_moves_window`、
`section1728_only_painted_corner_hit_rect_covers_grip`。
本体は調査用の ignored module を `picker_corner_1728_tests` に置き換え、
`section1728_change_mask_painted_grip_resizes`、`section1728_add_layer_painted_grip_resizes`、
`section1728_effect_picker_painted_grip_resizes`、
`section1728_effect_picker_without_scroll_painted_grip_resizes` で実描画関数への入力を検査する。
設計担当の実行 (2026-12-07、run-heavy): egui の `window::tests` 6/6 成功、本体の `picker_corner_1728|picker_layout_1727|picker_width_1725` 19/19 成功。修正前の window.rs に戻すと本体の新テスト 4 件が「角の handle が drag を持たない」で失敗することも確かめた。独立レビュー (gpt-6.1-sol / xhigh) は ACCEPT。実機での確認は未実施。

## §1.748: Post-layout focus with an initial filter (2026-12-05)

0.38.0 判定: 判断変更。初期 filter・viewport 別中断所有・集約を残し、同じ widget への再要求は3入口とも中断しない（追補参照）。

`Memory::request_focus_with_filter` は、新しくフォーカスを取る widget と初期の
`EventFilter` を同じ操作で設定する。既存の `set_focus_lock_filter` は前 pass でも
フォーカスを持つ widget にだけ適用されるため、release 後の欄への要求では次の入力が
矢印だった場合の focus navigation を防げなかった (独立レビュー REVISE の P2 をコードで確認)。
既存の `request_focus` は変更せず、default filter と IME の中断を含む従来の動作を保つ。
`set_focus_lock_filter` の前 pass 条件は緩めない。明示の初期 filter を指定する製品側の
呼出しは `egui-ime::request_singleline_focus` だけで、帯の release 時の取得を維持する。
press 時点で取る案は、長押しでメニューを開く際にも欄へフォーカスを移すため採らない。
待ち・retry・追加の状態は増やさない。上流移植時は本体の helper と一緒に扱う。
回帰は `section1748_focus_request_with_filter_locks_the_next_input_pass`、
`egui-ime` の `section1748_post_layout_focus_request_records_contract_and_locks_arrows`、
本体の `section1748_address_band_next_pass_left_arrow_keeps_focus`。
今回の cargo・テスト・実機確認と再レビューは未実施。

## §1.919: Native button time (2026-11-27)

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

`PointerButtonTime` と `RawInput.input_clock` で入力時刻を pass の時計へ変換する。
`EdgeTime::since` は両端に入力時刻があるときだけその差を使い、片端でも不明なら pass 差へ戻す。
`PointerState::button_edges` は判定済みの押す・離す・位置・クリック回数を同じ内部記録から返す。
時間注釈とボタンの間に許されるのは provenance だけ。cancel 後の edge は返さない。

## 依頼55 独立レビュー: 位置のない物理button終端（2026-11-15）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

再レビューの規則を反映し、位置なし終端は保持だけを終え、click／tap／短押し／drop／seek／closeの
認可にはしない。例外は本体のParked復帰だけ。`PointerEvent::Released.position: Option<Pos2>`を
同じcanonical列に保持し、`PointerState::button_events`／`button_releases`／`button_release_position`で
公開する。既存release／drag_stopped通知はcleanup用として維持し、frameの一括bool取消に置き換えない。

`Context::get_response`は最終snapshotのdrag levelを旧releaseで再clearしない。
`Response::drag_stopped_pos()` はinteraction snapshotで旧Idを実際に終えた終端だけに結ぶ。
未知終端・Escape等はNoneとし、同frameの別clickのUpや旧interact_posを借用しない。
同frameの新しい保持がある通常interact_posと、停止した旧操作の位置を区別する。
`button_click_position`はcanonicalなclick終端の実点だけを公開し、seekのclick目標とheld更新を分離する。
同widgetへの終端→再pressも別operationとして新drag_startedを出し、新heldへ旧stopを付けない。
Dndは単一plugin内で新heldと既知終端のready payloadを別操作として保持する。
旧heldは最初の終端でtakeし、未知なら破棄、既知なら実点／viewport付きreadyへ渡す。
新UI発行heldは旧readyを消さず、drop／終了は対象viewportのreadyだけを消費・退役する。
drop先は通常と同じwidget/layer hit-testを実release点で評価し、後着hoverや開始位置で認可しない。
scrollの外部capture short press／barと通常inertiaもこの位置資格に揃える。
Panelの位置なし停止も新collapse/expandを認可しない。pre-drag自然幅を保持する既存PanelStateとは別に、
resize widgetが適用済みの幅だけをtemp geometryとして持ち、未知終端ではその幅の保存と保持終了だけを行う。

上流へ戻す際は本体の独自recognizer・並べ替え・seek／text／captureのconsumer移行と一緒に扱う。
`any_released=false`や`click=None`への一括置換では、通常dragの保持終端と正当なdropを両立できない。
全consumerの検索・判定と実State回帰、テスト証跡は依頼50調査書§5.9とその監査付表を参照。

`Event::PointerButtonReleased { button, modifiers }` はintegrationがforwardした押下に対する
実releaseで、解放座標がない場合に用いる。PointerStateのdown／press_originを終え、
click=NoneのReleasedを一つ記録する。hover／interact位置を作らず、PointerGone自体の意味は変えない。
Contextの順序付きbutton capture witnessも終端し、同frame後続pressに旧widgetを渡さない。
上流へ戻す際はegui-winitの実mouse保持所有とraw終端、Appのrelease ordinal／command取消を
一緒に移す。既知の古い座標を通常PointerButton releaseへ転用してはならない。
実widgetとState・callbackのheadless回帰および根拠は依頼50調査書§5.8を参照。

## §1.767 A: pointer開始の所有証跡（2026-11-14）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

`Event::PointerInputProvenance(Id)`は、直後のraw Touch Start／primary pressだけに属するopaqueな証跡で、
単独ではpointer・キー・IME・focusを操作しない。egui-winitの実入力追加点で所有者が返したIDを付け、
Appの既存gesture ownerが同じIDのscope付きproofと照合する。旧Active表示の蓄積済clickを新Parked callbackへ
再所属させないためのAの契約であり、Cのnative allocation寿命・HWND同定は変更しない。
並列Vecのindexではなく同じevent列に置くため、RawInputのtake／append、native State再生成時の保留入力、
先頭へのキーrelease追加、layout replayでも証跡とpressの関係が保たれる。孤立markerを後のpressへ持ち越してはならない。
InputStateの既存event保持を使い、RawInput／IME／touch終端の一括clearをしない。

上流へ戻すときはegui-winitのobserver・本体gesture consumerと一緒に扱うこと。
observerを導入しないintegrationはmarkerを生成せず、従来の入力動作を維持する。
`data/input/event.rs`のheadless試験で非操作性・take／append・replay時の保持を検査する。

`Response::clicked_with_keyboard_or_accessibility()`は既存の`FAKE_PRIMARY_CLICKED`だけを公開する。
Parked窓のpointer closeを同じcanonical gesture ownerへ移し、既存keyboard／accessibility操作は
保持するためのprojectionであり、新たなキー判定・focus変更を加えない。同frameのpointer操作と
keyboard操作が共存しても、pointer位置や`clicked_by`の否定から入力元を推測しない。
`response.rs`の3試験でpointerだけ／keyboardだけ／同時入力を検査する。
上流へ戻す際は既存`clicked()`の意味を保ち、アプリ側のpointer command ownerと合わせて移す。

## §1.767: native入力所有者の正確なpointer取消（2026-11-14）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

`Context::cancel_pointer_button_for(ViewportRegistration, PointerButton, Id)` は、
integrationが継続して所有するsynthetic gestureだけを、通常入力を処理する前の
input pluginから一度だけ取り消す。呼出側はlogical registrationと押下先widgetの所有を
保持し、physical takeoverを受ける前にsynthetic所有を手放すこと。backendのnative退役hookから
Contextへ再入する用途ではない。

一致する既存logical lifetimeの指定button levelだけを終了し、release/clickを生成しない。
Memoryのclick/drag captureと前passのinteraction snapshotは指定widget一致分だけを除去し、
通常の`drag_stopped` commitを生成させない。他buttonのlevel、別widgetのcapture、兄弟viewport、
座標、キー、IMEを保持する。logical lifetimeが消えていればno-opで、新しいviewportを作らない。
cancelをlayout再passへ再配送すると第1passの後継pressを消すため、呼出側は終端要求を一度で消費する。

`src/context/pointer_cancellation_tests.rs` は短時間click/dragと通常releaseの対照、他buttonと
別widget captureの保持をheadlessな実widgetで検査する。本体の入力回帰は実`run_ui`の
`request_discard`、physical takeover、その後のnative退役、同logical/native再生成と
logical ID再openを区別して検査する。
最終検証は本crateの `pointer_cancellation|viewport_retirement|input_state` 26件成功、
本体の指定回帰2,257件成功、引数なしfmt成功。コマンドと中間失敗を含む証跡は
[依頼50調査書 §4.4](../../docs/depth-parallax-realmachine50-investigation.md#44-c-実装記録2026-11-14独立設計レビュー反映)に記録する。

原本とchecksum・VCSの記録は [upstream-provenance.json](../upstream-provenance.json) を参照。
段2a-1では0.37.0原本を基準に、旧`vendor/egui`の既存パッチを付け直した。
段2a-2のIME中断要求の生成・集約修正と段2a-3の非描画退役は末尾の追補に記録する。
rootの依存切替・製品操作差の受入れはこの段階に含めない。
README、Cargo.toml.orig、同梱Cargo.lockは原本を保持する。

## 差分台帳

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

分類は [更新計画 §4.8](../../docs/egui-0.37-update-plan.md#48-vendorパッチ台帳) に従う。

| 項目 | 分類 | 変更と保証 |
| --- | --- | --- |
| `PointerState::released_buttons_with_click_counts` | (b) 保持 | `src/input_state/mod.rs`。本家が判定した全button releaseを順に値へ射影し、非clickは`None`で残す。判定やイベントの生成・消費は変更しない |
| 旧クリック分類fixture | (c) 新分類へ移行 | 旧位置列`(20,20)→(30,30)→(40,40)→(50,50)`は全てcount 1。別の近接位置列で1/2/3/3を検査し、全button・非click・focus区間・順序・discard後の非再生を維持する |
| `InputState::discard_pending_scroll` | (b) 新ownerへ適応 | `src/input_state/mod.rs`。0.37の`WheelState::unprocessed_wheel_delta`だけをゼロにし、scrollとwheel zoomの未来passへの残量を終端する |
| repaint delay witness | (b) 保持 | `src/context.rs`とCargo.tomlの`miv-repaint-witness` feature。現在viewportのschedulerを読み、outstandingがあれば0、有限delayならその値、要求なしなら`None`。状態を変更しない |
| 本家click分類 | (a) 差分不要 | 0.37の距離・時間条件をそのまま使用する。旧分類を再実装せず、本家の事実を別回帰で固定する |
| license本文 | (b) 保持 | 旧vendorのMIT / Apache本文をbyte変更なしで同梱する |
| §1.691 非primary押下での部分選択保持 | (b・新規) | `src/text_selection/text_cursor_state.rs`。upstream [#4393](https://github.com/emilk/egui/issues/4393) の選択内右クリックによる選択崩壊を修正。primary pressが無いpassでは選択内（両端の文字境界を含む）の非primary pressを無操作として扱い、範囲・granular anchor・focus／cursor purposeを保持。ドラッグ更新はprimary保持中だけ。`text_cursor_state_tests.rs`とAppの`everything_select_1691.rs`で回帰検査 |
| §1.768 retained popup ID の readonly 射影 | (b・新規) | `src/containers/popup.rs` の `Popup::current_open_id_for` と `src/memory/mod.rs` の `Memory::retained_popup_id_for`。描画前の input hook から incoming viewport の実保持IDを取得する。popup の開閉・イベント生成・消費には介入しない。詳細と関連回帰は末尾の追補を参照 |

段2a-1ではIME中断要求のviewport所有・pass出力集約を変更していない（段2a-2追補を参照）。
非描画viewport退役入口は段2a-3追補を参照。

## Wheel終端の境界

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

前面popup等の既存入力ownerが終了するpassの終端に呼ぶ。現在passのpublic deltaと
wheel eventの消費は呼出側が行う。新WheelStateでは旧scroll／zoomの二つのqueueが一つに
統合されているため、未配送deltaだけを破棄する。現在delta、pointer、focus、touch、
gestureのstatus・source・時刻・modifier latchは保持し、次passの新規wheelは通常どおり処理する。
開いている間の平滑化を毎pass消す用途や、汎用の非表示入力終端には使わない。

## 回帰と検証の扱い

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

- 射影は旧2回帰を移植し、実`Context::run_ui`でdiscardを通す。検査後のFullOutputは
  `drop_without_applying_deltas`でheadless明示破棄する。
- 分類は近接／離れたclick、6 logical points未満・ちょうど・超過（倍率1／2）、
  doubleの厳密な時間境界、tripleの直近二区間条件を検査する。
- wheelはscroll／zoom双方の未配送残量、現passと所有状態の保持、後続idleでの非再生、
  新規wheelの受理を検査する。終端しない比較経路では残量が再生されることも確認する。
- witnessは要求なし／遅延／即時／outstandingを読み、schedulerが変わらないことを検査する。

準備graph・実行件数・command・結果は親担当の段2a検証台帳に記録する。
本書は旧版の成功結果を0.37へ流用せず、未実行の回帰を成功済みとは扱わない。

## ライセンス

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

packageの`MIT OR Apache-2.0`宣言は維持する。原本crateには本文がないため、
旧`vendor/egui`の同名本文をコピーする。

| コピー元 | SHA-256 |
| --- | --- |
| `../../vendor/egui/LICENSE-MIT` | `3fceb7b317f3c70451942b0e123723a2e250c7eaf970ce4b490a57a94c5588ff` |
| `../../vendor/egui/LICENSE-APACHE` | `1ac50a5abd5cff5331d59928d83369b66b0099a88f0111dc2175526b3c666dec` |

## 段2a-2: IME中断要求の生成・集約（2026-10-17）

0.38.0 判定: 判断変更。初期 filter・viewport 別中断所有・集約を残し、同じ widget への再要求は3入口とも中断しない（追補参照）。

設計第4.4版§4.5と、detached計画§11で合意済みの所有境界を準備graphで実装した。
対象HEADは`8023e4bdd`。以下は**実装担当の内部確認**であり、正式な独立レビュー・受入れではない。

| 項目 | 分類 | 変更と保証 |
| --- | --- | --- |
| IME中断要求のviewport所有 | (b・新規) | `src/memory/mod.rs`。Memory共通のrequested_interrupt_imeを既存のviewport別Focusへ移す。interrupt_ime、request_focus、request_focus_next_frameは現在のFocusだけを更新する |
| pass開始・出力の対象 | (b・新規) | Focus::begin_passで対象entryだけresetする。end_passの既存getterは同じviewportのFocusを読み、子end後の既存viewport復帰で親Focusへ戻る。手動退避・復元や第二mapは作らない |
| 未配送PlatformOutput集約 | (b・新規) | `src/data/output.rs`。同じviewportの新IME metadataを採り、中断要求は旧・新のORを保持。新Noneなら旧Someを保持し、take後や次の新規runへ要求を持ち越さない |
| 実入れ子・実discard回帰 | (b・新規) | `src/context/ime_interrupt_tests.rs`、登録はcontext.rs。共通名ime_interruptで選択する6件。親子のPlatformOutputは混ぜない |

Focus map全体が既存のserde(skip)対象であるため、新しい永続形式・設定は作らない。
移管した既存要求以外のbool、App補助フラグ、追加repaint、新queue、retryは追加していない。
後続の非描画退役・eframe・egui-wgpu・root製品graphには触れない。

回帰は実show_viewport_immediateのheadless rendererから、同じContextの子run_uiを実行する。
実TextEditと事前focus passを使い、親のみ／子のみ／両方／なしについて3要求入口を検査する。
親子ともSome(IMEOutput)、各1pass、親へのviewport復帰、次の要求なしrunで両方falseを確認する。
rendererはthread-localの元callbackへ必ず戻す。Memoryのviewport IDをテストから切り替えない。

実discard回帰は第1passだけ要求し、第2passでTextEditの位置とpurposeを変える。
再passの実行、最新rect／cursor_rect／purposeと中断要求true、次の新規runでfalseを検査する。
補助回帰はSome/None・要求有無の16組とtake後の消失を検査する。
全FullOutputは各viewport別に検査用metadataを採取してから、headlessで明示破棄する。

修正前は6件中4失敗。所有修正だけ／集約修正だけを戻す変異はそれぞれ4成功・2失敗で、
修正済みbytesへ復元後は6件全成功。準備graphの全lib結果はegui 98件、egui-winit 43件、
egui-ime 26件が成功（各exit 0）。commandと証拠は[段2台帳](../../docs/egui-0.37-stage2-verification.md)に記録する。

本家にも報告する価値がある。実入れ子run_ui／実discardの最小回帰と、各修正の独立した修正前後の証拠を添えられる（今回は未送信）。

## 段2a-3: 承認済み子viewportの非描画退役（2026-10-17）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

開始HEAD `9c54f4f1d`。設計第4.4版§4.2・§4.8・段2a順序11と、detached計画§11の
Close lifecycle構造合意に基づく。以下は**実装担当の内部確認**である。

| 項目 | 分類 | 変更と保証 |
| --- | --- | --- |
| `Context::retire_viewport` | (b・新規) | 承認済み子とその子孫の登録を終了し、実際に除去したIDを返す。ROOT／pass中は拒否、未知／重複はno-op。同じIDの明示的な新規openは可能 |
| 通常GCと共通の退役処理 | (b・新規) | `src/context.rs`。viewport登録・親関係・viewport別Memory・font galley cacheを同じ処理で除去。子孫を同じ終了境界へ合流する |
| viewport別Memory終了 | (b・新規) | `src/memory/mod.rs`。対象のareas／interactions／Focus（IME中断要求を含む）／popupsだけを除去。現在ownerが対象ならROOTへ戻す。兄弟は変更しない |
| callback所有物の破棄 | (b・新規) | 明示入口と通常GCとも、除去したViewportStateをContext lockの外へ移してからdropする |
| 実Context回帰 | (b・新規) | `src/context/viewport_retirement_tests.rs`の8件。兄弟の入力・実TextEdit IME・状態、後続出力、hide/minimize、通常GC、owner復帰、lock外drop、未配送texture delta、入口制約を検査 |

呼出しはcompleteなrun_ui／run_pass／run_logicの終了後、plugin callbackおよびbackend／Contextの
lock外とする。先行出力・texture deltaの配送と、閉じたIDの新規publish停止はbackend ownerの責務。
共有texture manager・widget data／cache・plugin所有状態は消去しない。新しい抑止ラッチ・
退役済みIDリスト・App補助フラグ・追加repaint・保持queue・retryは追加しない。
egui-ime pluginの状態は従来のRawInput live-set処理に従うため、本入口でplugin全体をresetしない。

Memory終了を外す変異は4成功／4失敗、通常GCの共通処理を外す変異は6成功／2失敗（各exit 101）。
修正済みbytesへの復元後は8件全成功。全libはegui 106件、egui-winit 43件、egui-ime 26件が成功。
egui-winitの既存兄弟IME回帰は、metadataだけでなく親からdeferred子登録を維持するfixtureへ適応した。
producerとassertは変更していない。command・初回失敗の原因・証拠は[段2台帳](../../docs/egui-0.37-stage2-verification.md)に記録する。

eframeのClose受付・消費・backend window／surface／State終了は段2cへ残す。
本家へは通常GCのviewport別Memory残留とlock下callback破棄を、最小回帰と共に報告する価値がある（未送信）。

## 段2c-4a: 処理済み子Closeのcached metadata消費（2026-10-17）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

`Context::consume_viewport_close`を限定追加した（b・新規）。**実装担当の内部確認**。
eframeの子Close hookが承認／拒否した一回だけ、既存の全ViewportState.input.raw.viewportsから
対象Closeを消費する。root／UI pass中は拒否し、通常input events・兄弟Close・他metadataは保つ。
public input_mut_forで未知IDを列挙すると登録を作るため、既存内部mapだけを走査する。
未知IDで登録を作らず、新しいCloseは抑止しない。新状態・queue・一括resetは追加しない。
実Contextのrun_logic後snapshotと次の新Closeを検査する回帰を追加した。
承認時の登録終了は既存retire_viewportのままで、IME policy整理は準備egui-imeの明示入口へ接続する。
検証結果は段2台帳。正式な独立ACCEPT・実機確認ではない。


## Stage 3: approved viewport retirement (design revision 4.5, 2026-10-17)

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

Implementation record only; independent acceptance and execution evidence belong
in the stage-3 verification ledger.

- ViewportRegistration identifies one real Context registration. The read-only
  Context::viewport_registration lookup never creates a target. Existing App
  bindings may retain Context plus this identity after Context GC.
- approve_viewport_retirement captures the exact target and owned descendants,
  normalizes overlapping approvals in the existing root command column, and
  emits RetireApproved. It does not request Close, repaint, UI, or native cleanup.
- Full/LogicOnly/direct begin-end/pass-outside drains share the output contract.
  Dynamic run_depth and the existing viewport stack keep authority in that same
  root column through immediate nesting and discard retries. No second queue,
  pending flag, retirement history, or retry was added.
- ViewportOutput carries its own registration and exact parent registration.
  append never mixes builders/callbacks/ordinary commands from different lives.
  Old output cannot modify or recreate a reopened same-ID native viewport.
- retire_approved_viewports uses the normal target-limited Context GC cleanup;
  user callbacks drop outside the Context lock. Additional TextureHandle frees
  can be transferred to the existing shared renderer owner.
- consume_registered_viewport_close checks and consumes atomically, preserving
  Close metadata belonging to a new same-ID registration created by a hook.

The new stage3_viewport_retirement_tests module adds six real Context scenarios
for logic, GC/discard, immediate nesting, append/reopen, overlap/direct end_pass,
and unlocked callback drop/additional free. Existing stage-2 retirement tests
remain intact. The first compile found a module-name collision and an associated
setter called as a method; both source errors have been corrected.

An additional discard/native-reopen texture ordering gap remains unresolved:
run_dyn can retain pass-1 texture output while a pass-2 immediate renderer submits
an old native callback's free first. No new delivery callback has been added;
the design owner must decide that new ownership boundary before implementation.

## Stage 3: formal vendor graph

0.38.0 判定: 判断変更。正式 vendor と root / standalone graph を0.38へそろえる。以下の準備 graph の記述・結果は履歴。

Earlier descriptions of vendor-next/preparation-only graphs are historical.
Stage 3 uses the formal vendor/ crates from the root Cargo.toml and Cargo.lock.
Each normalized vendor manifest has its own [workspace] and [patch.crates-io]
pointing at the same formal egui, egui-winit, egui-wgpu, and eframe crates.
Cargo.toml.orig and the upstream README are retained. Original upstream lockfile
hashes remain in the provenance inventory. Active standalone Cargo.lock files were
initially copied from the root lock during WIP setup and are resolved/recorded by
ordinary offline Cargo; they are not original upstream lockfiles.
The shared IME implementation lives in crates/egui-ime; egui-winit and
eframe use ../../crates/egui-ime. Archive/VCS/checksum and original file hashes
were moved to vendor/upstream-provenance.json. Graph migration is not evidence
that runtime checks or release gates have passed.


## Stage 3: discard texture delivery (design revision 4.6, 2026-10-17)

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

Implementation record and implementer internal inspection only. Independent
acceptance and command results belong in the stage-3 verification ledger.

- Context::enter_discard_texture_delivery installs a Context-identity-bound,
  thread-local resource dispatcher with an RAII restore guard. Captures can be
  non-Send; native backends capture Weak references to existing renderer owners.
  The dispatcher owns no pending delta and invokes consumers outside its TLS
  borrow and Context/texture-manager locks.
- run_dyn moves only its accumulated textures_delta after a real retry is
  confirmed, after output hooks and before the next begin_pass. Final/limited
  passes and direct begin/end keep ordinary FullOutput delivery; no matching
  scope preserves headless behavior. Nested immediate retries share the scope.
- Four discard_texture_delivery regressions cover Context isolation, normal /
  early-return / unwind restoration, limits/direct/empty output, actual plugin
  mutation/IME output and receipt-model observation, and nested immediate retry.
  Receipt-model tests are not evidence for the product page-turn plugin.

## Stage 5: Rust 1.99 warning cleanup (2026-10-17)

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

- `src/containers/scene.rs`: remove the `core::f32` module import so
  `f32::EPSILON` resolves to the primitive associated constant instead of the
  deprecated module constant. The numeric value and scene behavior are unchanged.
  No TextEdit compatibility patch is added; the upstream 0.37 same-batch pointer
  focus/Text behavior was explicitly accepted by the mIV user.

## Stage 7: retain the unpublished font reservation (2026-10-17)

0.38.0 判定: 移植。上流のフォント遅延生成と合わせ、未公開 atlas の予約保持・初回 Full 公開境界と回帰を残す。

`Context::take_viewport_retirement_texture_delta` now checks the existing
Managed(0) TextureManager metadata under the same write lock before taking any
pending delta. Until the first real atlas is published, every update remains
with TextureManager. The first normal end_pass replaces the upstream 0x0 font
reservation with the valid atlas and exports the complete batch. Nothing is
filtered, discarded, replayed, or moved into an additional pending owner.

The pass-outside retirement collector previously drained that reservation on
the first ordinary WindowEvent, even without a close request. A ready wgpu
renderer then attempted to create a zero-width texture. Upstream 0.37's ordinary
Full path publishes the real font atlas before draining, and its renderer has
no zero-size discard contract. Published-atlas metadata (rather than the
existence of Fonts during begin_pass) defines this resource publication boundary.
Subsequent no-paint updates/free-only delivery and font reload remain supported.
The Context regression checks pre-Full whole/partial/free ownership, real font
definition changes, and no duplicate delivery. See the stage-7 startup ledger.

## Section 1.445: preserve live Slider edits through normalization (2026-10-26)

0.38.0 判定: 移植。live 値と編集文字の正規化を残し、上流の DragValue Escape 修正 (#8924) も取り込む。

The deferred-edit patch in 4d7b1b0ea was rejected: callers rely on live values
before changing adjustment scope, replacing a settings page, or painting a mask.
That change and its additional Escape cleanup have been withdrawn.

- Slider passes a get/set closure to DragValue instead of a local f64 bridge.
  The setter applies existing SliderCore rounding; the getter returns the same
  effective value as Slider::get_value. EditState remembers what the next frame
  will read, including rounding, clamping and storage conversion. User text is
  kept while the rounded value is applied immediately.
- The #8403 external-change comparison remains intact. Changes made by other
  code still invalidate the text. Upstream introduced it in
  d802a982ce959839d92f4f6718fdffa41143110e, included in egui 0.36.2.
- Equal-value writes are skipped; passive stepped-slider clamping does not snap
  untouched off-grid settings. Existing non-step decimal rounding remains.
- DragValue reads storage back after numeric operations before generating their
  display text (arrows/AccessKit); typed text is not reformatted this way.
- SliderCore shares number-field configuration through a get/set helper.
  No new pending state or application-side ordering change is introduced.
- Widget tests cover live text, external changes, storage conversion, off-grid
  values, numeric-operation text and changed flags. Application tests use actual
  panels/handlers for scope, preferences navigation/draft budget and erase input.

Evidence: [docs/section445-stepped-slider-input.md](../../docs/section445-stepped-slider-input.md).

## Scroll #661: external vertical geometry and position, Stage B (2026-10-30)

0.38.0 判定: 移植。外部 geometry・位置・入力寿命と順序の契約を残し、上流 scrollbar hover fade と合わせる。

Implementation checkpoint for the accepted design in
[docs/scroll-661-investigation.md](../../docs/scroll-661-investigation.md).
Stage C input-session/capture ownership and final application acceptance are
still pending; this checkpoint is not a release candidate.

- `src/containers/scroll_area.rs` adds the opt-in
  `external_vertical_scroll(ExternalVerticalScroll { content_height, position })`
  builder and `ExternalScrollPosition::{Sync, Set, AppGesture}`. The caller owns
  canonical position and supplies the same current height used to allocate content.
  Current Y bounds are available before native physics, and opt-in content origin
  and viewport use the position after physics. Measured height is debug-checked
  against the declaration, including margins; callers use an explicit shared
  minimum viewport height and margin policy.
- Sync preserves native motion. Set ends previous Y velocity/animation even for
  an equal value or an already valid application-clamped value. Out-of-range
  external values also clamp and terminate previous motion. AppGesture owns Y
  motion and avoids double application through native drag/coast/target/bar paths.
  A Set still allows current native input and preserves a held bar grab anchor.
- Ordinary ScrollArea callers retain their original pre-physics placement and
  native input/physics paths. No interaction ID/session policy, capture transfer,
  Context/Interaction/InputState, egui-winit/eframe, or scroll_physics changes are
  part of Stage B. Cargo.toml.orig and upstream provenance remain unchanged.
- Ten additional same-file real-Context tests cover current growth/shrink/minimum
  geometry, content origin/viewport, Set with velocity/target/both and equal
  positions, Sync motion retention, range correction, AppGesture background/bar
  ownership, held-bar Set, and native coast/nested/both-axes/stick/scroll-to/wheel
  chaining controls. The first background fixture lacked a previous registered
  background widget; a warm-up frame restored the retained Stage B capture
  precondition. A wheel fixture initially omitted the current event phase/source
  fields; the fixture compile error was corrected.

Implementer verification (Windows, `MSBUILDDISABLENODEREUSE=1`, offline standalone
graph, target `vendor/egui/target`): focused `containers::scroll_area::tests`
11 passed; full egui lib nextest 150 passed / 0 skipped / 0 failed
(run `d5f03cea-ba7d-47fa-83de-03c21601c043`), with the repository nextest config,
default profile, retries 0, ignore-default-filter, and no-fail-fast. Direct
`rustfmt --edition 2024 --check src/containers/scroll_area.rs` passed. Full App
regressions, shared graphs, independent review and verification-build evidence
belong to the application investigation ledger; no product was launched here.

## Scroll #661: stable transport and input lifetime, Stage C (2026-10-30)

0.38.0 判定: 移植。外部 geometry・位置・入力寿命と順序の契約を残し、上流 scrollbar hover fade と合わせる。

The same opt-in builder now requires `interaction_session: Id` (logical input
lifetime) and `interaction_id: Id` (stable viewport transport). App-owned geometry
State IDs remain independent. This record supersedes Stage B's pending vendor
capture work; full App integration and independent acceptance remain separate.

- State keeps a serde-skipped `Native | ExternalVertical(session)` association.
  An association change ends only its Y velocity/target/grab/momentum bounce;
  canonical position and sibling geometry are preserved. External backgrounds
  register the current inner rectangle. Background and Y-bar IDs derive from
  the stable transport, so switching geometry/session does not invalidate a
  press already delivered by egui begin-pass hit testing.
- One private temp-data capture owner per transport records an Idle result or
  a Sequence with viewport-frame/press-ordinal stamp, session, role, button and
  Held/Released phase. The phase also records the processed viewport frame and
  last held position. Ordered PointerEvents delimit the final unfinished press;
  only actual Memory::interaction potential click/drag holding authorizes its
  role. Response flags do not prove a new press. Existing clipped-rectangle hit
  radius is retained, and coordinates alone never take another widget's press.
- Old held input cannot move the destination or inject release velocity. A
  release followed by a new same-ID press initializes a new sequence without
  old delta/velocity or bar grab anchor. Current-session continuation and normal
  release/coast remain active; a held bar survives ordinary Set. An additional
  button or duplicate down cannot reassign the previous sequence. Lost egui
  capture retires its authority. Completed short bar clicks use native click
  evidence instead of pretending that final held evidence exists.
- The same `ctx.cumulative_frame_nr()` result prevents replayed input and native
  Y motion from applying twice during discard, including session changes between
  passes, while retaining bar grab anchors. There is no event queue, history map,
  synthetic input, capture setter/transfer, or modification to Context,
  interaction, InputState, egui-winit/eframe, or scroll_physics.
- Nine additional real-Context tests cover first-destination press and normal
  drag/release/coast, old drag -> switch/release/new same-ID press with missing
  aggregate Response flags, bar re-press, two geometry sizes and State IDs,
  stale held/extra-button/duplicate-down/escape, short bar click, another widget,
  session physics and sibling isolation, and actual discard with a session change.
  Stage B tests remain intact. During fixture construction, strict rectangle
  containment rejected a valid near-bar native hit; the receiver now matches
  egui's clipped hit radius. An end-pass fixture doing widget registration hit
  the callback's reentrant plugin mutex; registration was moved into the normal
  test UI body without changing production callback behavior.

First Stage C checkpoint verification: `MSBUILDDISABLENODEREUSE=1`, offline standalone
graph, target `vendor/egui/target`; focused scroll-area tests 20 passed, full egui
lib nextest 159 passed / 0 skipped / 0 failed
(run `7b6af0b8-d691-40a4-9e73-d98460a9a91b`, same config/profile/retry policy as
Stage B), and direct rustfmt check passed. No product was launched. App R1/R2,
other shared graphs and independent completion review are tracked in the main
investigation ledger and are not claimed by these vendor results.

Independent-review follow-up: the existing processed-frame stamp now includes
the displayed session, separately from the press owner. A same-owner Sync retry
retains the first pass's native offset even when App's half-row readback threshold
kept its canonical value unchanged. Set, AppGesture and a new association retain
their explicit position priority. Changed bounds clamp the retained result; same
bounds preserve legitimate rubber-band displacement, including the existing
end-of-area rubber-band classification. No extra pending field or flag was added.

Two further real-Context regressions check App-style canonical 280 with a sub-row
drag/coast/target, final viewport and rounded content origin, explicit-position and
new-session controls, rubber-band retention and extent shrink during discard.
The first origin assertion was corrected to use the existing physical-pixel/UI
rounding contract for fractional native motion. The revised production boundary
and tests received independent ACCEPT. Latest standalone egui lib nextest:
161 passed / 0 failed / 0 skipped, with `MSBUILDDISABLENODEREUSE=1` and no product
launch; the run after restoring the mutation probe is recorded in
`target/scroll661-stage-c-vendor-final.log` (1.735 s) in the repository root.

## Scroll #661: Stage C review corrections (2026-10-30)

0.38.0 判定: 移植。外部 geometry・位置・入力寿命と順序の契約を残し、上流 scrollbar hover fade と合わせる。

Two opt-in boundary defects identified during independent review are corrected
in `src/containers/scroll_area.rs`; the same file contains their regressions.

- A completed short bar click followed by a new held press in one input batch
  now applies the click before initializing/updating the final held grab. The
  handle geometry is recomputed between these ordered inputs. Publishing the
  earlier click's Released phase cannot replace a later press stamp in the
  transport owner. The actual-Context regression sends press/release/press,
  confirms native click evidence and final bar holding, then moves and releases
  the second press. It checks the final Held/Released stamp, grab anchor and
  ordered track position. No capture field, queue or history map was added.
- AxisPhysics deliberately leaves non-rubber drag/coast edge correction to its
  caller. The opt-in path now finalizes that correction and ends out-of-range
  velocity before constructing content origin and viewport. This uses the
  existing rubber-band classification and preserves legitimate overscroll.
  Actual-Context tests cover drag and coast crossing the current maximum with
  rubber-banding off/on, and same-session extent shrink to fitting content
  with old coast and Sync(0), including returned State/viewport/origin agreement.
- Default callers retain their original placement and single-position bar
  calculation. No change was made to Context, interaction, InputState,
  scroll_physics, egui-winit/eframe, Cargo.toml.orig or upstream provenance.

The three new regressions were first run against unchanged production code:
0 passed / 3 failed (exit 100), run
`170da53b-59f1-4ded-bdac-099bac239ec5`. The click test observed the older ordinal
0 Released owner instead of ordinal 1 Held; the geometry tests observed drawn
Y 1029.3407 versus returned 1000 and drawn 39.3407 versus returned 0.
The first fixture compile used retired Context style API names and was corrected
before this RED run. A subsequent focused run passed 24/25; the remaining
release comparison differed by 0.000061 pt through remapping and now uses a
0.001 pt tolerance while retaining the concrete ordered-position assertion.

Final standalone egui lib nextest: **164 passed / 0 failed / 0 skipped**, run
`90002ec4-c515-49d6-89ab-325fd1a1adbe`, test duration 0.858 s (3.61 s including
compile), exit 0. Command: `cargo nextest run --offline --manifest-path
vendor/egui/Cargo.toml --target-dir vendor/egui/target --lib --no-fail-fast
--retries 0 --ignore-default-filter`. Both runs used
`MSBUILDDISABLENODEREUSE=1` and froze source while Cargo was running; SHA-256
before/after matches are in the evidence JSON. Direct rustfmt check and
`git diff --check` passed. Logs/evidence are repository-root
`target/scroll661-revise-vendor-{red,green}.{log,json}`. Product launch, desktop
input, real-profile access and commits were not performed. Application checks
and independent acceptance are recorded separately in the main investigation.

Follow-up review found the opposite interval order: a prior-frame bar owner can
release before a new completed short click, leaving no final held press. The
first correction incorrectly treated that older release position as later than
the click. A fourth actual-Context regression now covers established bar
hold/drag -> release -> short press/release -> next frame. Native click evidence,
final button-up and the new Released stamp are verified before checking position.
Against the first correction it failed at **127.99998 versus expected 620**,
run `cf3c14a9-6ea5-4333-a342-bbd7845e31b0`, exit 100.

The existing frame-local `bar_position` now carries the owning `ExternalPress`
stamp instead of a bare position. The two bounded interval results (owner
continuation/release and completed click) are applied in press-stamp order, so
both old-release -> new-click and click -> final-held preserve event order and
initialize each new grab after the earlier handle movement. This adds no
persistent state, flag, queue or history. Default native input remains one
position through the same calculation. The original three regressions remain.

Latest standalone full egui lib nextest supersedes the 164-test checkpoint:
**165 passed / 0 failed / 0 skipped**, run
`0eeb7c0e-f5d9-427d-8554-bdf8e188047e`, duration 1.088 s (5.36 s including
compile), exit 0, using the same command/environment as above. Source remained
frozen during both runs; final SHA-256 is
`465e6febc5054cc2ee2bdc2a7618d88058761106f9d96575acd30c58fb9b40e8`.
Evidence is `target/scroll661-revise-vendor-order-{red,green}.{log,json}`.
Direct rustfmt and diff checks passed. No product or desktop session was started.

## §1.691: preserve selection on non-primary presses (2026-11-08)

0.38.0 判定: 移植。選択保持と上流 TextEdit の新規押下時の明示 IME 中断・縦中央・pixel 吸着を両立させる。

`TextCursorState::pointer_interaction` fixes the TextEdit selection collapse
tracked by upstream [egui#4393](https://github.com/emilk/egui/issues/4393).
A hovered, non-empty character range retains both endpoints and `granular_drag`
when the pointer boundary is inside it (inclusive) and no primary button was
pressed in this pass. The method returns `false`, including with Shift held,
so this press does not request focus or reset the TextEdit cursor purpose.
Outside/empty selections, primary presses, Shift extension, and granular
double/triple presses keep the existing behavior. Selection dragging updates
only while the primary button is down.

`interaction.rs` assigns potential drag capture on every PointerEvent::Pressed,
without filtering the button. Its click_and_drag promotion also accepts
secondary-only motion; the real-Context TextEdit regression asserts that this
route actually reaches `is_being_dragged` before checking range/anchor retention.
No application or IME workaround and no label_text_selection.rs edit is included.
Labels have their own any_pressed resets and may need a separate follow-up.

The adjacent `text_cursor_state_tests.rs` uses real Context/TextEdit frames for
secondary/middle/extra presses, inclusive endpoints and reversed ranges,
Shift+secondary, outside/empty selections and paste position, primary drag,
simultaneous primary/secondary press, and secondary-only drag. A real-response
state-boundary test additionally checks the `false` result and granular anchor.
The existing four App tests exercise temporary and pinned Everything fields.

Bookkeeping audit: upstream-provenance.json is an original-file hash inventory;
its recorded hashes remain unchanged. import-upstream.py imports pristine crates
and refuses existing destinations; it has no patch allow-list to extend.
check-dependency-updates.ps1 discovers PATCHES.md dynamically; its offline test
now checks discovery for egui as well. No source-diff allow-list was found in
the repository's Rust/Python/PowerShell checks. The current patch is also listed
in docs/egui-0.37-update-plan.md §4.8; earlier stage verification inventories
are historical checkpoints and are preserved.

Initial implementer verification, before the designer follow-up (Windows,
`MSBUILDDISABLENODEREUSE=1` for every Cargo invocation, uncommitted worktree
diff): **application acceptance was incomplete at this checkpoint**.

| Command | Result |
| --- | --- |
| `cargo test --offline --manifest-path vendor/egui/Cargo.toml --lib section1691` | Initial 10 tests passed, 0 failed |
| `cargo test --offline --manifest-path vendor/egui/Cargo.toml --lib text_selection::text_cursor_state` | Final 20 passed (11 new), 0 failed, 179 filtered out. An intermediate compile failed because the test fixture omitted the argument to `Id::unique`; corrected before this successful run |
| `cargo nextest run -p mimageviewer --lib -E 'test(/section1691/)'` | 3 passed, 1 failed, 16,636 skipped; run `c3b62420-2e28-4d20-b6d5-95dd5b98a77d`, shell exit 1 |
| `cargo nextest run -p mimageviewer --lib -E 'test(/context_menu\|singleline\|ime_focus\|text_edit/)'` | 187 passed, 0 failed, 16,453 skipped; run `90459fa0-cfd5-43ff-8a1d-dc1a7f19bbab`, exit 0. The command's regex uses ordinary OR bars; the backslashes here only escape Markdown table delimiters |
| `cargo test -p egui-ime` | 30 unit tests passed, 0 failed; 0 doctests; exit 0 |
| `cargo check -p mimageviewer --bin mimageviewer-core` | Failed in turbojpeg-sys 1.2.0's native build: CMake configure/generate succeeded, `cmake --build ... --target install --config Debug --parallel 24` / MSBuild exited 1; shell exit 1. No Rust type error was reported |
| `scripts/test-check-dependency-updates.ps1` | All offline regression checks passed; script exit 0, no individual assertion count emitted |

The remaining App failure at that checkpoint was `section1691_right_click_inside_partial_selection_cuts_it`
at `src/app/tests/everything_select_1691.rs:271`, in the temporary field. Its
preceding assertion confirms the right-click retains chars 3..6, but clicking
the menu's Cut leaves the query unchanged instead of deleting `abc`. Thus the
decided pointer fix does not make all four App tests pass. The three other tests
remain green. Source inspection found an additional candidate: Context's
outside-click focus surrender and TextEdit's `!owns_ime_events` branch that
collapses selection before the application context-menu helper reads it.
This specific focus transition has not been traced in the failing App run and
is not reported as a confirmed second diagnosis. No scope extension or change
to TextEdit builder, Context, application helpers, or IME was made; the design
owner must resolve the remaining failure before acceptance.

The main-library full suite and product launch were not run. A verification
binary was not built because the required App regression and core check are
not green. Changes remain uncommitted for the design owner.
Final formatting checks: `cargo fmt` (no arguments), the earlier `cargo fmt
--check`, `rustfmt --edition 2024 --check
vendor/egui/src/text_selection/text_cursor_state.rs`, and `git diff --check`
completed without errors. Root formatting introduced no additional file changes.

Designer follow-up (2026-11-08): the design owner confirmed the additional
focus-surrender/selection-collapse path using temporary App instrumentation,
subsequently reverted, and authorized a menu-opening target snapshot in the
application helper. That helper fix is application code, not an additional
vendored-egui patch. The pointer patch and upstream hashes above remain unchanged.

Final follow-up results supersede the initial App failure above: the unchanged
four App regressions passed (run `e9f0d3c1-a1bd-45ec-8478-c95961fad7dc`, 4 passed /
0 failed). The expanded `context_menu|singleline|ime_focus|text_edit|ui_helpers`
filter passed 271 / 0, including all eight new application-helper regressions
(run `3ae27166-7672-4289-8992-b04944a9a540`). The same standalone egui cursor
command passed 20 / 0 again, and `cargo test -p egui-ime` passed 30 / 0 with
0 doctests. All used `MSBUILDDISABLENODEREUSE=1`. Earlier helper-only runs were
0 / 7 and 7 / 1: the fixture first exceeded egui's 0.8-second click limit, then
incorrectly expected an already open popup to stay open after an outside
secondary click. Both fixture expectations were corrected without changing
egui's open/close semantics. Menu Paste execution remains untested because the
application clipboard reader has no injection seam; no global fake or OS
clipboard fixture was added. Core check was not retried after the native-build
failure above, as directed by the designer; no verification binary was built.

## §1.768: 描画前の retained popup ID の readonly 射影（2026-11-16）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

| 項目 | 分類 | 変更と保証 |
| --- | --- | --- |
| `Popup::current_open_id_for(ctx, viewport_id)` | (b・新規) | `src/containers/popup.rs`。指定viewportについてMemoryが実際に保持するpopup IDを`Option<Id>`で返すpublic getter |
| `Memory::retained_popup_id_for(viewport_id)` | (b・新規) | `src/memory/mod.rs`。既存のviewport別`popups`を読むcrate内getter。追加のowner mapや永続状態を作らない |

目的は、Appのpre-input hookで、描画前のincoming viewportの保持IDを一度だけ捕捉すること。
input hook時の`Context::viewport_id()`は直前のviewportを指し得るため、`RawInput::viewport_id`を明示する。
App側の親Esc eligibilityと対象メニューのclaimは、同じviewport・pass・popup IDのsnapshotを読む。
helper到達時のMemoryや、同じpassで開いて閉じたpopupも残る描画記録から所有者を再推測しない。

getterはlive Memoryだけを観測する。`everything_is_visible`の仮の所有者やpass-localな描画記録は返さない。
捕捉時点は呼出側が決める。popupのopen／close／toggle／退役処理、focus、Escを含む入力イベントの生成・消費には介入しない。
App側のclaim実装はvendor patchに含めず、保存形式・schemaも変更しない。

関連回帰は本体libの`section1768`フィルターで選択する:

- `src/keyboard_input/popup_escape_tests.rs`: pass開始後のopen／close／別IDへの切替でもsnapshotを維持、
  incoming viewportと直前viewportの分離、manual `begin_pass`、policyの重複installを検査する3件。
- `src/app/tests/section1768/extended.rs`: 実helperへのlate open／close／replacementの3件。
  既存のtemporary／pinned検索と先読みopen-folderでfresh release+Esc／retained menu／二度目Esc、
  native twin・native-only、IME、修飾、兄弟viewport、layout retry、folder-paneのowner gateを維持する。

これらは描画順や別viewportのMemoryに依存せず、同じpass開始時の対象メニューを親とclaimが共有する契約の回帰である。

## 0.38: focus 再要求と IME 中断の規則（2026-12-15）

0.38.0 判定: 判断変更。上流 #8885 の規則を mIV の全 focus 要求入口へ適用する（更新計画 §3.3）。

`request_focus`・`request_focus_with_filter`・`request_focus_next_frame` は、既に focus を持つ
同じ widget への再要求では IME を中断しない。filter の差し替えだけも中断の理由にしない。
別 widget への要求と明示の `interrupt_ime` は従来どおり中断する。初期 filter と
`FocusWidget::via` は両方保持し、中断要求の viewport 所有・discard 出力の OR 集約は変えない。
TextEdit の新規押下での明示中断と、続く drag 中に中断しない上流の処理を取り込む。
既存 IME 回帰は「同じ id の再要求は中断なし」と「別 id / 明示中断は親子で隔離」を分け、
隔離の検査を残す。本体の全要求元の監査と実行結果は実装・検証担当の記録による。

## §1.1212: viewport を指定した現在の focus の readonly 射影（2026-12-24）

`Memory::focused_in(viewport_id)`（`src/memory/mod.rs`）は、既存の viewport 別 `focus` を読むだけの public getter。
対象の viewport の pass より前にパッド入力を処理する App が、その窓で文字を入力中かを調べるために使う。
追加の owner map や永続状態は作らず、focus の要求・解除・退役処理には介入しない。退役した viewport では `None` を返す。

## §1.1430: 押されているボタン自身の離しだけをクリックにする（2026-12-30）

`src/input_state/mod.rs` の位置付き `PointerButton` の release は、`down` を更新する前に
`self.down[button as usize]` を見て、離したボタンが押されている場合だけ既存のクリック判定を行う。
指を置いたままマウスの右を押してポインタの所有者を交代した後、遅れて届いた指の離しが、
マウスの右が押されていることで左クリックに化ける問題を防ぐ。押されているボタンの離しと
位置なしの release の処理は従来どおり。上流移植時も離したボタン自身の押下状態と確認順を維持する。
関連回帰は `egui-winit` の `touch_owner_1430_egui_late_finger_release_cannot_click_held_right_mouse_target` と
`touch_owner_1430_egui_held_left_release_still_clicks_with_right_held`。
設計は [touch-pointer-owner-1430-plan.md](../../docs/touch-pointer-owner-1430-plan.md) §3.5。
