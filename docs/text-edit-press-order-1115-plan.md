# §1.1115 クリック直後の入力の順序 (TextEdit の押下と文字の処理順) — 設計

状態: 当初の IME オフ修正 (§4) は実装済み。IME オンの再開分は §9 の r6 で実装済み、実装レビュー 3 回目で ACCEPT (2026-12-17)。r5 本体 lib 26491 件成功・151 件スキップ (レビュー全文記載)、r6 `ee3c7ba19` の絞り込み1225/1225成功、`75ded9841` の絞り込み1227/1227成功と vendor egui 5/5 成功を受領。最終版の本体 lib 全件と実機確認は未実施。記録は §9.8。v6.3 には入れない (v6.4 以降)。
backlog: [next-release-backlog.md の §1.1115](next-release-backlog.md)。

## 1. 観測と出どころ

- サブ PC の Claude の報告 (`C:\home\mimageviewer-subpc\v630\results-subpc\k1216b\report-k1216b-add1.md`、写真と tags.db):
  「タグを付ける/外す」ダイアログ (一覧で <kbd>T</kbd>) のタグの欄をクリックし、待たずに画面操作ツールで
  文字列をまとめて入力すると、先頭の 1 文字が末尾に付く (`tag-echo-05` → `ag-echo-05t`)。
  egui 0.37 の版 (d74eaf900) で 4 件中 3 件、0.38 の版で 4 件中 2 件。クリックの後 0.5 秒待つと、どちらも 4 件中 0 件。
- 実行時の挙動について、開発側の観測は無い。以下の原因はコードの読みと、§3 のテスト (headless の egui と App のフレーム) による。

## 2. 原因 (コードの参照)

### 2.1 欄

`src/ui_dialogs/tag_apply.rs` の `crate::ime_focus::add_sized_singleline(... &mut self.tag_apply_input ...)`。
hint text `作品名・作者名など` 付き。何も focus されていなければ毎フレーム `input_resp.request_focus()` で
focus を取り直すので、利用者がクリックする時点で欄はふつう focus を持ち、空 (付けた後に `tag_apply_input.clear()`)。
`crate::ime_focus` / `crates/egui-ime` の helper は入力位置を変えない (`set_char_range` は
`select_all_on_dialog_open` だけで、このダイアログは使っていない)。

### 2.2 入力位置を先頭へ戻す処理

`vendor/egui/src/widgets/text_edit/builder.rs` の `TextEdit::show_returning_text`:

1. **キーと文字の処理が先**: 欄の配置を作る途中で `handle_events` → `events()` が、その pass の
   `Event::Text` / `Key` / `Ime` を全部処理し、最後に `state.cursor.set_char_range` で入力位置を保存する
   (`t` を入れて入力位置 1)。
2. **押下の処理が後**: 配置の確保 (`allocate`) の後、`state.cursor.pointer_interaction(...)` が
   `response.hovered() && any_pressed()` のとき `ccursor_range = CCursorRange::one(cursor_at_pointer)` で
   入力位置を押下の位置に置き直す。
3. **空欄 + hint text では古い配置で位置を決める**: 文字列が空で hint text があると、`handle_events` には
   配置の写し (`galley_clone`) を渡し、押下の位置決めと描画には**文字を入れる前の空の配置** (`galley`) を使う
   (「最初の 1 打鍵は 1 フレーム遅れて表示する」の注記)。空の配置ではどこを押しても位置 0。

押下と最初の文字が同じ pass に入ると (画面操作ツールのクリック直後の入力、人の速い入力でも起こり得る)、
1 で `t` が入った後に 2・3 が入力位置を 0 へ戻し、残りの文字は `t` の前に入る。待つと押下と文字が別の
pass に分かれ、押下の pass では空欄の位置 0 が正しく、次の pass の文字はその後に入る。件数がばらつくのは、
押下と最初の文字が同じ pass に入るかどうかが、描画の間合いで決まるため。

**根本原因**: TextEdit は 1 pass の中の押下と、押下より後に届いたキー・文字を、時間の順ではなく
「キー・文字 → 押下」の固定の順で処理する。空欄 + hint text では、さらに押下の位置を古い配置で決める。

### 2.3 同じ原因の別の現れ方 (同じ形の欄)

原因は egui の TextEdit 自体にあるので、mIV のすべての TextEdit (helper 経由・raw とも) が同じ順序で動く。
現れ方は欄の状態で 3 つに分かれる (§3 のテストで固定):

| 欄の状態 | 押下と同じ pass の文字 | 今の結果 (例) | 正しい結果 |
| --- | --- | --- | --- |
| A. 空・hint text あり・すでに focus | 末尾へ回る | `tag` → `agt` | `tag` |
| B. 空・hint text なし・すでに focus | 見た目は正しい (押下位置が新しい配置の末尾) | `tag` | `tag` |
| C. 文字あり・すでに focus、文字の前を押す | 押す前の入力位置に入り、続きは押した位置に入る | `abc` + `x`,`y` → `yabcx` | `xyabc` |
| D. focus なし (クリックで focus を得る) | 捨てられる (`events()` は focus のある欄だけ処理) | `tag` → `ag` | `tag` |

A に当たる欄 (空で hint text 付き、表示中に自動で focus を取る) の数え上げは §6。

## 3. 再現テスト (今のコードで落ちる)

`src/app/tests/typing/click_then_type.rs`。素の `egui::Context` と TextEdit 1 つのもの (A〜D と順序の対) と、
本物の App のフレームでタグのダイアログを通すものがある。

| テスト | 形 | 今 | 直した後 |
| --- | --- | --- | --- |
| `click_then_type_same_pass_empty_hint_field_keeps_first_char_first` | A。押下 → `t` が同じ pass、続けて `ag` | 失敗 `agt` | 成功 `tag` |
| `click_then_type_same_pass_empty_field_without_hint_control` | B (対照) | 成功 | 成功 |
| `click_then_type_same_pass_nonempty_field_inserts_at_clicked_position` | C。`abc` の先頭を押下 → `x`、続けて `y` | 失敗 `yabcx` | 成功 `xyabc` |
| `click_then_type_text_before_press_on_empty_hint_field` | A の逆順。`t` → 押下 → 離しが同じ pass、続けて `ag` | 失敗 `agt` | 成功 `tag` (部分 1) |
| `click_then_type_text_before_press_release_next_pass_on_empty_hint_field` | A の逆順で、離しと `ag` が次の pass | 失敗 `agt` | 成功 `tag` (部分 1) |
| `click_then_type_text_before_press_keeps_old_caret` | C の逆順。`x` → 先頭を押下、続けて `y` | 成功 `yabcx` | 成功 `yabcx` (固定) |
| `click_then_type_shift_after_press_keeps_existing_text` | 押下 → 離し → Shift → `X` が同じ pass (条件 6 の固定) | 成功 | 成功 (並べ直さない) |
| `click_then_type_enter_before_press_keeps_committed_text` | Enter → 押下 → `x` が同じ pass (条件 7 の固定) | 成功 `abc` | 成功 (並べ直さない) |
| `click_then_type_double_click_on_empty_hint_field_is_unchanged` | 空欄 + hint text で 1 回目のクリックの後、二重クリックの押下 → 離し → `t` が同じ pass、続けて `ag` (共通条件 5 の固定。今の結果 `agt` を変えない) | 成功 `agt` | 成功 (部分 1・2 とも効かない) |
| `click_then_type_same_pass_unfocused_field_keeps_first_char` | D。押下で focus を得る pass の文字 | 失敗 `ag` | `#[ignore]` (§1.1116) |
| `typing_tag_apply_click_then_type_same_pass` | 報告の経路。focus 済みの空欄を押下 → `t` が同じ pass、続けて `ag`。各フレームで下書きと入力位置を確かめる | 失敗 (入力位置 0) | 成功 |

App のテストは、準備で欄の中央を押しているので、二重クリックにならないよう欄の右寄り (中央から 6 px より遠い)
を押す (Astra r1 P3-2)。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/click_then_type/)'
```

結果は §7。

## 4. 直し方

### 4.1 範囲: 欄の持ち主が変わらない押下だけを、届いた順に処理する

設計 r1 は「すべての TextEdit で、押下より前の入力・押下・押下より後の入力を届いた順に処理する」だった。
独立レビュー (Astra r1、REVISE) で、次の組み合わせが TextEdit ごとの `has_focus()` では一意に決まらないと指摘された:
押下で focus が別の欄へ移る pass の文字の持ち主 (描画順で両方の欄に入る・どちらにも入らない)、IME の変換中の押下と
確定・取消、1 pass の複数の押下、二重・三重クリック、複数行のスクロール追従。

CLAUDE.md の「設計の簡素化」に従い、組み合わせを扱い切る代わりに、**持ち主も選択の単位も変わらない押下**に
範囲を絞る。報告の形 (A) と C はこの範囲に入る。範囲外の pass は今と同じ 1 回の処理のまま (挙動を変えない)。

直し方は 2 つの部分に分ける。

- **部分 1 (位置決めの配置)**: 空欄 + hint text の経路で、押下の位置決めに、その pass で適用済みの入力を反映した配置
  (`handle_events` に渡した `galley_clone`) を使う。描画は今と同じく空の配置。hint の無い経路は今も適用済みの配置で
  位置を決めているので、hint の有無で位置決めの配置がそろう。押下の前に文字が入った pass (A の逆順。離しが同じ pass
  でも次の pass でも) はこれで直る (r2 P2-1)。
- **部分 2 (並べ直し)**: 押下の後に届いた入力を、押下の処理の後に適用する。

両部分とも、下の**共通条件 1〜8 がそろう pass だけ**に効く。部分 2 はさらに条件 9 を要る。部分 1 を常に効かせると、
範囲外の二重・三重クリックや Shift クリックで選択の範囲が変わり、次の文字が既存の文字を置き換える (r3 P1-1。
空の配置では単語の選択が `0..0` だが、`t` の入った配置では `0..1` になり、次の `ag` が `t` を消す)。

条件 (TextEdit の処理の始め、`handle_events` に入る時点で 1 回だけ判定する。共通条件のどれかが外れたら、
部分 1・2 とも効かせず今と同じ。`pointer_button_targets()` などの Context の読み取りは `ui.input()` の closure の外で行う
(Context の再入を避ける)):

1. **1 行の欄** (`multiline == false`)。複数行のスクロール追従 (r1 P2-4) を範囲から外す。
2. **前の pass から focus が続いている**: `had_focus_last_frame(id) && has_focus(id)`。この pass の中で得た focus
   (履歴欄の `activate_reserved_focus`、egui の予約された focus・AccessKit の focus 要求の実体化) は範囲外 (r2 P2-3)。
   `ui.widget_style()` の `read_response` で起こる別の場所の押下による focus の放棄 (r1 P1-1 の後半) の後に判定する。
   `set_focus_lock_filter` も `had_focus_last_frame` を要るので、後半の前の掛け直しが効く。
3. **この pass の押下はちょうど 1 回で、主ボタン、押下先がこの欄**: `Context::pointer_button_targets()` (§1.1074 P2、
   begin_pass で前 pass の widget から押下ごとに決めた証跡) の押下の辺がちょうど 1 つで、`button == Primary`、
   `target == Some(id)` (TextEdit の id。`WidgetAtom` に同じ id を渡している)、`eligible == true`。その辺の位置とボタンが、
   境目にするフィルタ前の `Event::PointerButton { pressed: true }` と一致する (列の中の押下もちょうど 1 つ)。
   独自に hit-test しない。
4. **ボタンの辺がこの押下とその離しだけ**: `InputState::pointer` の `button_edges()` (pass の中の順序付きの辺) が、
   条件 3 の押下 1 つと、あればその後の同じボタンの離し 1 つだけ。ほかのボタンの辺も、押下より前の離しも無く、
   pass の終わりに押されているボタンは、離しが無い場合の主ボタンだけ。前の pass から続く capture や保持
   (`vendor/egui/src/context/press_position_tests.rs` の規則) をこれで外す (r2 P2-2・r3 P3-1)。`any_down()` は pass の終わりの
   状態なので、それだけでは判定しない。
5. **ふつうのクリックで、drag になっていない**:
   - 押下の側: `press_click_count() <= 1`。
   - 離しが同じ pass にあるとき: その離しの辺の `click` が `Some((_, 1))` (離しの側で数え直した回数も 1。位置の無い
     離しや、長押しで click にならなかった離しは `None` なので外れる。r3 P2-2)。
   - 離しが無いとき: `could_any_button_be_click()` (まだ click になり得る保持)。
   - egui が実際に drag と判定していない: `Context::interaction_snapshot()` の `drag_started` と `dragged` が
     `Some(id)` でない。`is_decidedly_dragging()` は押下の pass では常に false なので使わない (r3 P2-1。widget の境界を
     越えた 4 pt の移動でも drag になる規則、`press_position_tests.rs`)。
6. **Shift が関わらない**: 押下の `modifiers.shift` と、pass の最終の `InputState::modifiers.shift` (`pointer_interaction`
   が読む値) がどちらも false (r2 P1-1。押下の後に Shift を押して大文字を打つ pass を外す)。
7. **入力の終わりをまたがない**: 押下より前のフィルタ後の入力に、この欄の `return_key` に一致する押下が無い。
   1 行の欄の `events()` は `return_key` で focus を手放して打ち切るので、押下より後を適用すると、確定する文字列が
   変わる (r2 P1-2。タグの欄の Enter による追加)。`events()` の中で打ち切るのはこの 1 か所だけ。
8. **IME と別の挿入経路が関わらない**: この欄が変換中でなく (`cursor_purpose` が `ImeComposition` でない)、この pass に
   `Event::Ime` と `Event::MiddleClickPaste` が無い (r1 P1-2・P3-1)。
9. **(部分 2 だけ) 押下より後に編集の入力がある**: 押下より後のフィルタ後の入力に、`Event::Text`・`Event::Paste`・`Event::Cut`・
   `Event::Copy`・押された `Event::Key` (離しは数えない) のどれかがある。離し・移動だけなら並べ直さない (r2 P2-1)。

共通条件 1〜8 がそろえば、押下の後の入力の持ち主はこの欄だけ: 前の pass から focus を持ち、押下先も自分なので、
`SurrenderFocusOn` のどの設定でも (hovered の欄は `pointer_clicked_elsewhere` にならない) focus は動かない。
ほかの欄は focus を持たない。履歴欄が描画中だけ `Never` にする場合も、▼・× は別の id なので条件 3 で外れる。

### 4.2 並べ直しの手順

`vendor/egui/src/widgets/text_edit/builder.rs` の `TextEdit::show_returning_text` と `events()` だけを変える。

1. 境目は、フィルタ前の `InputState::events` の中の、条件 3 の押下 (`Event::PointerButton { pressed: true }`) の位置。
   前半・後半それぞれを、そのときの focus のフィルタで絞る (フィルタ後の配列に境目の位置を流用しない。r1 P2-2)。
2. `events()` を「前処理 (undoer への最初の `feed_state`)」「入力列の適用」「後処理 (`set_char_range` と最後の
   `feed_state`)」に分ける。並べ直さない pass は今と同じ 1 回の呼び出しと同じ順になる。並べ直す pass では
   前処理 1 回・適用 2 回・後処理 1 回で、undoer へは今と同じく前後の 2 回だけ渡す (r1 P2-3)。前半の適用の後は
   入力位置を `state.cursor` に置く (押下の処理がそこから読む)。
3. 配置の途中の `handle_events` は前半だけを適用する。AccessKit の値の設定 (`accesskit_set_text_request`) は
   今と同じくこの 1 回目だけで扱う (全入力の最後の値を使う今の規則のまま。時間の順の対象外と明記する)。
4. 押下の処理 (`pointer_interaction`、focus の再要求、新しい押下での `interrupt_ime`) は今の場所のまま。
   位置決めには**前半を反映した配置**を使う (hint の経路では部分 1 の `galley_clone`)。並べ直す pass では、
   位置決めの座標に `interact_pointer_pos()` (離しの位置、または保持中の最後の位置) ではなく条件 3 の押下の位置を
   使う (layer の変換は `MiddleClickPaste` の経路と同じく `layer_transform_from_global`)。条件 5 で単独のクリックが成立しているか、まだその候補として保持中なので (先の離しを待つ処理は足さない)、
   操作の種類は変わらず、文字の位置だけが押した場所に合う。1 行の欄なので `available_width` の前提
   (r1 P2-4 の後半) は崩れない。
5. 押下の処理の直後、`text_changed` の `response.mark_changed()` より前に、後半を適用する。入る前に
   `set_focus_lock_filter` を今と同じく掛け直す (押下の `request_focus` が filter を初期化するため。r1 P2-2)。
   入力位置は押下の処理の後の `state.cursor` から読む。
6. 後半で文字が変わったら、配置を作り直して描画に使い (hint の経路を除く)、`request_repaint` する。
   今の pass の確保済みの幅は前半の配置のまま (自動幅の欄は次の pass で合う。今の hint の経路の
   「最初の 1 打鍵は 1 フレーム遅れ」と同じ扱い)。横のスクロール位置 (`text_offset`) は今と同じく、後の処理で
   最終の配置と入力位置から決まる。
7. 出力の統合: `prev_cursor_range` は前半の適用の前の値 (押下による選択の変化も `selection_changed` に入る)。
   `cursor_range` と保存する状態は後半の後の値。`text_changed` は前半・後半の OR で、`mark_changed` は今の 1 か所だけ。
   password 欄は今の layouter と秘匿の規則のまま (並べ直しは文字の扱いを変えない)。

結果: A は `tag` (部分 2)、A の逆順は `tag` (部分 1)、C は `xyabc` (部分 2)、C の逆順は `yabcx` (今と同じ)。
共通条件から外れる pass は今と同じ (部分 1 も効かない)。

### 4.3 範囲外 (今の挙動のまま) と理由

| 形 | 理由 |
| --- | --- |
| 押下で focus が別の欄・別の widget へ移る pass (D を含む) | 押下の後の入力の持ち主を決めるには、TextEdit ごとの `has_focus()` ではなく、pass の中の入力の持ち主を 1 か所で決める仕組みが要る (r1 P1-1)。本件の範囲を超えるので、症状のパッチは入れず §1.1116 にする (§4.4) |
| IME の変換中・`Ime` を含む pass | 未確定文字はバッファの中の選択範囲で表され、押下で範囲が移ると確定・取消の位置が食い違う (r1 P1-2)。今の「新しい押下で中断」の規則のまま。**2026-12-17 の再開で、押下の後に始まる変換は範囲に入れる (§9)** |
| 1 pass に押下が 2 回以上、二重・三重クリック、Shift クリック、右クリック | 集約された `Response` と押下の対応、単語・行の選択の単位、§1.691 の選択の保持 (r1 P2-1・P3-1) |
| 複数行の欄 | 配置の確保の後の挿入でスクロールの追従が崩れ得る (r1 P2-4)。複数行の自動 focus の欄は動画のしおりの一括貼り付けだけ |
| 押下の後に Shift を押す、押下より前に Enter、pass の中で得た focus、前の pass からのボタンの capture、drag | 条件 2・4〜7 (r2 P1-1・P1-2・P2-2・P2-3)。並べ直すと、選択の置換・確定する文字列・持ち主が変わり得る |
| 押下の無い pass (drag の継続中の入力など) | 境目が無い。今と同じ |

### 4.4 別項目にするもの (§1.1116)

統括が §1.1116 を取った (master 902a7549e)。master の backlog の本文は取り込みのときに統括が入れる。本文の案:

> ### 1.1116 クリックで focus を得る pass の文字が捨てられる / 押下で欄を移る pass の文字の持ち主 — §1.1115 の調査から (2026-12-16)
>
> - 状態: 起票。§1.1115 の設計 (`docs/text-edit-press-order-1115-plan.md` §4.3) で範囲外にした残り。実行時の観測は無い (headless のテストとコードの読み)。
> - 1: focus の無い 1 行の欄をクリックし、同じ pass に文字が届くと、その文字が捨てられる。egui の TextEdit の `events()` は focus のある欄だけ処理し、押下の focus の要求はその後に来る。テスト `click_then_type_same_pass_unfocused_field_keeps_first_char` (`#[ignore]`)。
> - 2: focus のある欄 A から欄 B を押し、同じ pass に文字が届くと、A・B のどちらが文字を受け取るかが、`SurrenderFocusOn` の設定・離しの pass・描画の順で変わる。TextEdit ごとの `has_focus()` では一意に決まらない (Astra r1 P1-1)。
> - 直すには、pass の中で入力の持ち主を 1 か所で決める仕組みが要る。egui の pass を押下で分ける案は、mIV の Win32 キー列 (`src/key_input.rs`) が egui の入力と同じ配送フレームに属する前提 (`src/app/update_phases.rs` の `input_begin_key_frame`) を崩すので採らない。mIV は描画の前にキー操作の持ち主を決めている (`keyboard_owner_for_pass`)。D の改善では、その文字がショートカットへ流れないことも確かめる。

### 4.5 採らない案と理由

- **mIV 側でクリックの後に待つ・入力を遅らせる・入力位置を末尾へ直す**: 遅らせる・後から直すのは症状の
  パッチ (CLAUDE.md の「バグ修正の一般原則」)。C も残る。
- **egui の pass 自体を押下の位置で分ける** (押下より後の入力を次の pass へ持ち越す): 全 widget で順序が合うが、
  mIV の Win32 キー列 (`src/key_input.rs`) は egui の入力と同じ配送フレームに属する前提で、ショートカットの判定は
  その列から読む。egui の入力だけを次の pass へ送ると、キーの押下と文字が別のフレームに分かれる。キー列も同じ位置で
  分けるには、Win32 のメッセージと winit のイベントの順序を突き合わせる仕組みが要り、影響の範囲が大きい。
- **すべての TextEdit で並べ直す (設計 r1)**: §4.1 のとおり、持ち主の変わる組み合わせと IME を扱い切れない。
- **空欄 + hint text の位置決めだけ新しい配置にする**: A のうち中央を押した場合だけ直り、C と、欄の左寄りを押した
  A は残る。§4.2 の 4 として含める。

### 4.6 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

新しい状態・フラグ・pass をまたぐ持ち越しは作らない。判定は pass ごとに入力と既存の証跡から 1 回で決まり、
外れたら今と同じ経路。並べ直す範囲を「持ち主も選択の単位も変わらない」押下に絞ったことで、欄の切り替え・IME・
複数の押下・複数行の組み合わせを扱わずに済む (r1 で指摘された組み合わせの大半)。まれな失敗に当たるものは無い。

### 4.7 実装で足すテスト (実装の受け入れ条件)

§3 のテストに加えて、実装担当が足す。範囲外の形は「今と同じ結果」を、実装の前の版で記録した値と比べて固定する。

- 範囲外の固定: 二重・三重クリックの押下と文字が同じ pass、Shift クリック、右クリック (§1.691 の選択の保持)、
  1 pass に押下 2 回、IME の変換中の押下 (Preedit → 押下 → Commit / Disabled / 空 Preedit)、押下先が別の欄
  (2 つの欄、描画順の両方向、離しが同じ pass・次の pass)、複数行の欄、`MiddleClickPaste`。
- r4 の補足 (Astra r4 P3、設計は変えない):
  - 前半・後半の両方に文字がある pass: 空欄 + hint text で `Text("t")` → 中央を押下 → 離し → `Text("ag")` が `tag`、
    `abc` の末尾で `Text("x")` → 先頭を押下 → 離し → `Text("y")` が `yabcx`。文字列に加えて入力位置も確かめる。後半の始めに
    描画用の空の配置で `state.cursor.range()` を取ると入力位置が 0 に戻るので、後半も前半を反映した編集用の配置を使う。
  - 部分 1 だけが効く pass の出力の整合: 空欄 + hint text に `abc` を入れてから同じ pass で文字の途中を押す。押下の後の
    保存状態と `output.cursor_range` が一致すること。
- r3 で足した境界: 空欄 + hint text で二重・三重クリックの押下と `t` が同じ pass、続けて `ag` (部分 1 も効かず今と同じ
  `agt`。選択の範囲も今と同じ)、空欄 + hint text の左端を押して Shift → 大文字、widget の境界を越える 4 pt の移動を
  伴う押下 (drag) と文字、長押し・位置の無い離し (click にならない) と文字。どれも操作の直後の選択の範囲と次の文字まで
  確かめる。
- r2 で足した境界: 押下 → 離し → `ModifiersChanged(SHIFT)` → `Text("X")` が同じ pass (今と同じく既存の文字を消さない)、
  `Enter` → 押下 → `Text` が同じ pass (今と同じく確定する文字列は押下の前のもの。タグの欄の App のテストも)、
  押下は単独で離しの側だけ二重クリックになる位置 (前のクリックから 6 pt の外で押し、内で離す)、前の pass から右ボタンを
  押したまま主ボタンを押す、この pass で予約の focus を実体化した欄 (履歴欄)。
- 範囲内の整合: 押下の後の矢印・Enter (filter の掛け直し)、IME オフの Tab は focus 移動要求が無い場合 (mIV の Tab policy 下)、並べ直した後の Undo / Redo、
  `output.cursor_range` と保存状態の一致、`response.changed()`、password 欄。hint の経路の AccessKit の選択
  (描画用の空の配置から作るので、この pass ではずれ得る。今の「1 フレーム遅れ」と同じく、次の pass で最終の
  入力位置に合うこと。r2 P3-2)、自動幅の欄への長い貼り付けの次の pass の幅と横スクロールの位置。
- App のフレーム: §3 の App のテストに加え、範囲内の押下の後の文字がショートカットにならないこと
  (今のテストの harness は KeyAction への変換を毎フレーム検査する)。

### 4.8 触れないもの

- `pointer_interaction` の中身 (§1.691 の右クリックの選択保持、二重・三重クリック、Shift クリック、drag の継続)。
- `crate::ime_focus` / `crates/egui-ime` の helper、`tag_apply.rs` の自動 focus (原因ではない)。
- §1.1074 P2 の押下ごとの証跡 (読むだけ)。

## 5. vendor の egui の変更であることの扱い

- 直す場所は vendor の egui なので、`vendor/egui/PATCHES.md` に節を足す (ファイル / hunk と保持する規則)。
- ブランチで本体 lib 全件 (`.\scripts\test-lib-full.ps1` を run-heavy の `-FullTest`) が要る (vendor の egui は共有の土台)。
- 上流 egui にも同じ順序の問題がある (0.38.0 の `builder.rs` は mIV の差分の外の箇所)。外へ出すのは利用者の判断が要るので、
  今は出さない (統括、2026-12-16)。出せる形の要約は §8。

## 6. 同じ形の欄 (A: 空・hint text・表示中に自動 focus)

2026-12-16 のコード読み (製品コードのみ、テストは除く)。A の形がそろうもの (表示中に自動で focus を取り直す、
またはボタンで focus を要求する。開いたときにふつう空。hint text あり):

| 欄 | 場所 | focus の取り方 |
| --- | --- | --- |
| タグを付ける/外すのタグ (報告の欄) | `src/ui_dialogs/tag_apply.rs` `add_sized_singleline` | 何も focus が無ければ毎フレーム |
| メタデータ欄の「+」のタグ入力 (画像・音楽) | `src/ui_metadata_panel.rs` `add_sized_singleline` | 「+」で要求 |
| 動画の overlay の「+」のタグ入力 | `src/video/native_presenter/overlay_draw.rs` `add_sized_singleline` | 「+」で要求 |
| Ctrl+T のタグ表示の欄 (`#タグ`) | `src/ui_main.rs` `ui_history_field::show_singleline` | 開いたとき |
| Ctrl+G・Ctrl+F・お気に入り検索・Everything の検索欄 | `src/global_search_ui.rs`・`src/ui_main.rs`・`src/global_search_ui/everything/ui.rs` | 開いたとき (下書きが残っていれば文字ありで C の形) |
| PDF のパスワード・書庫のパスワード | `src/ui_dialogs/pdf_password.rs`・`src/ui_dialogs/archive_convert.rs` `add_singleline_sensitive` | 何も focus が無ければ毎フレーム |
| mIV Remote の PIN の変更 | `src/remote_ipc/ui.rs` `add_singleline_sensitive` | 「PIN を変更」の後に 1 回 |
| 題名の無いしおりの名前 (本・動画)、名前の無い補正の保存枠 | `src/ui_adjustment_panel.rs`・`overlay_draw.rs` | 編集の開始時 |
| 動画のしおりの一括貼り付け (複数行) | `overlay_draw.rs` raw `TextEdit::multiline` | 開いたとき・何も focus が無ければ毎フレーム |

文字の入った欄 (開くフォルダ・書き出し名など) は C の形、自動で focus を取らない欄 (ファセットの絞り込み、
環境設定の検索、文字の注釈のフォント検索など) は D の形に当たる。アドレス欄・コレクション名・本の名前・
スマートフォルダの条件は hint text が無いので A には当たらず、C・D の形だけ当たる。名前の変更は Win32 の
ダイアログで egui ではない。今回の修正 (§4) で直るのは、1 行の欄で前の pass から focus を持つ欄を押した場合
(A・C) と、空欄 + hint text で押下の前に文字が入った場合 (部分 1)。D・複数行の欄・§4.3 の範囲外の形は残る。D と欄の切り替えは
§1.1116 で扱う。欄ごとの対処はしない。

## 7. 記録

- 2026-12-16 17:47、run-heavy 経由 (`cargo nextest run -p mimageviewer --lib -E 'test(/click_then_type/)'`、
  土台は master 99ab939be + このテスト): 5 件中 1 件成功・4 件失敗。予想どおり。
  - A `click_then_type_same_pass_empty_hint_field_keeps_first_char_first`: 失敗、`"agt"` (期待 `"tag"`)。
  - B `click_then_type_same_pass_empty_field_without_hint_control`: 成功 (対照)。
  - C `click_then_type_same_pass_nonempty_field_inserts_at_clicked_position`: 失敗、`"yabcx"` (期待 `"xyabc"`)。
  - D `click_then_type_same_pass_unfocused_field_keeps_first_char`: 失敗、`"ag"` (期待 `"tag"`)。
  - `typing_tag_apply_click_then_type_same_pass`: 失敗。押下と `t` の pass の直後に `caret/composition end`
    が 0 (期待 1)。下書きは `t` で、入力位置だけが先頭へ戻った。報告の `tag-echo-05` → `ag-echo-05t` と同じ。
- 設計 r1 の独立レビュー (GPT-6.3 Astra / high、read-only、2026-12-16、対象 c1936ad25): REVISE。P1 2 件
  (押下で欄を移る pass の文字の持ち主、IME の変換中の押下)、P2 4 件 (複数の押下・二重クリック、filter、2 回の
  `events()` の統合と undoer、複数行のスクロール)、P3 2 件 (クリックの種類・password、App のテストが二重クリックに
  なり得る)。原因の分析 (A〜D) は正しいとの確認。r2 で §4 の範囲を絞り、§3 にテストを足した。
- 2026-12-16、r2 のテスト (run-heavy 経由、`--run-ignored all`): 7 件中 2 件成功・5 件失敗。予想どおり。
  失敗: A (`agt`)、A の逆順 (`agt`)、C (`yabcx`)、D (`ag`、`#[ignore]`)、App (入力位置 0)。
  成功: B (対照)、C の逆順 (`yabcx`、固定)。
- 設計 r2 の独立レビュー (同じ会話の続き、対象 1dc827e0f): REVISE。P1 2 件 (押下の後の Shift で選択の置換、押下より
  前の Enter をまたぐ)、P2 3 件 (条件 7 と A の逆順の不整合、単一の押下の証跡と離しの側のクリック回数・capture・座標、
  pass の中で得た focus)、P3 2 件 (§6 の旧結論、hint の経路の AccessKit の選択と自動幅)。r3 で §4.1 を部分 1・2 に分け、
  条件を 1〜9 にし、§3 にテストを 3 本足した。
- 2026-12-16、r3 のテスト (run-heavy 経由、`--run-ignored all`): 10 件中 4 件成功・6 件失敗。予想どおり。
  失敗: A、A の逆順 (離しが同じ pass・次の pass)、C、D (`#[ignore]`)、App。成功: B、C の逆順、Shift の固定、Enter の固定。
- 設計 r3 の独立レビュー (同じ会話の続き、対象 316df82e4): REVISE。P1 1 件 (部分 1 を常に効かせると、範囲外の
  二重・三重クリックと Shift で選択が変わり文字が消える)、P2 2 件 (`is_decidedly_dragging()` は押下の pass で常に false、
  `could_any_button_be_click()` は離しの click の成立を保証しない)、P3 2 件 (条件 4 の判定方法、Shift の固定テストを完全一致に)。
  r4 で両部分を共通条件 1〜8 の下に置き、条件 4・5 を `button_edges()` と `interaction_snapshot()` に合わせ、テストを直した。
- 2026-12-16、r4 のテスト (run-heavy 経由、`--run-ignored all`): 11 件中 5 件成功・6 件失敗。予想どおり。
  失敗: A、A の逆順 2 本、C、D (`#[ignore]`)、App。成功: B、C の逆順、Shift の固定 (`abcX`)、Enter の固定、二重クリックの固定 (`agt`)。
- 設計 r4 の独立レビュー (同じ会話の続き、対象 8b603a3c2): **ACCEPT**。P1・P2 なし。P3 3 件 (前半・後半の両方に文字が
  ある pass のテスト、部分 1 だけの pass の出力の整合、保持中のクリックの説明) は実装で扱える補足で、§4.2 の 4 と §4.7 に入れた。
- 2026-12-16、実装 (GPT-6.1 Sol / high、builder.rs の `press_order_plan` と前半・押下・後半の順、テスト 27 本追加)。run-heavy 経由の `click_then_type` 38 件 (`--run-ignored all`): 37 件成功。失敗は D (`#[ignore]`、§1.1116) の 1 件だけで予想どおり。途中で直したのはコンパイルエラー 3 件と、テスト側の期待値の誤り 4 件 (選択の primary/secondary の取り違え、hint の経路で文字が入った pass の描画用の配置から位置を取った、範囲外の長押しの次の pass の drag の値、App のテストの候補件数の前提)。実装の誤りは無かった。
- 実装の 1 回目の独立レビュー (GPT-6.3 Astra / high、対象 d7e4f611c): REVISE。P2 3 件 (分割位置を決めた後に layouter や atom が live の入力を消費すると後半がずれる、§4.7 のタグ確定と予約 focus のテストが無い、focus filter の掛け直しをテストが検出しない)、P3 3 件 (範囲外のテストの一部が条件を外しても通る、App のテストの入力が T から変わった、後半の後の重複配置)。第 3 の意見 (agy、gemini-4-neon-high): REVISE。事実は Astra と重なる 2 件 (空振りのテスト、重複配置) と、押下の無いフレームでも `interaction_snapshot` が書き込みロックを取る件。誤り 1 件 (部分 1 は押下位置で hit-test しない: クリックの pass の `interact_pointer_pos` は離しの位置で後の移動を含まない、context.rs:2048-2061)。変更前からある件 1 件 (押下の後、同じ pass でポインタが欄の外へ出るとキャレットが動かない。変更前も同じ)。
- 修正 1 (Sol): 前後の入力を判定時の同じ `ui.input` の中で切り出して保存、重複配置を撤去、`interaction_snapshot` を押下の確認の後へ、テストを追加・強化 (46 件)。2026-12-16、run-heavy 経由: 新しい版で 45 件成功 (失敗は D の 1 件)。同じ 46 件を変更前の builder.rs (4e9771586) で流すと 26 件成功・20 件失敗。成功の 26 件は範囲外の固定 24 件と、今も正しい対照 2 件 (hint の無い空欄、押下の前後に文字がある C の逆順)。変更前で落ちる 20 件は範囲内の修正を確かめるテストと D。途中で固定値の推定の誤り 2 件 (予約 focus の欄の入力位置、Tab の後の focus) を、両方の版の実測に合わせて直した。
- 実装の 2 回目の独立レビュー (同じ会話の続き、対象 94c4ca788): REVISE。製品コードの不具合は無し。P2 1 件 (履歴欄のテストは kittest の `event()` が 1 件ずつ別のフレームになり、同じ pass の入力になっていない)、P3 3 件 (タグ確定の App テストが準備のクリックと二重クリックになり得る、フィルタ前の分割位置のテストが添字の誤用を検出できない、比較結果の分類)。agy の誤りの 1 件 (部分 1 の座標) は、こちらの判断に同意。
- 修正 2 (Sol、テストと builder.rs の prefix の複製を借用へ): 2026-12-16、run-heavy 経由で新しい版 46 件中 45 件成功 (失敗は D)。変更前の builder.rs では 26 件成功・20 件失敗で、内訳は前回と同じ。履歴欄 (押下・離し・文字を 1 フレーム) は変更前でも成功 (`agt`、固定値どおり)。分割位置のテストは変更前で入力位置 0 (新しい版は 1) と予想どおり区別する。
- 実装の 3 回目の独立レビュー (同じ会話の続き、対象 62d50e74c): **ACCEPT**。P1・P2・P3 なし。前回の 4 件はすべて解消。
- 2026-12-17、ブランチでの本体 lib 全件 (run-heavy の `-FullTest`、`.\scripts\test-lib-full.ps1`): 62d50e74c では 26414 件中 1 件失敗。`ime_focus::tests::raw_text_edits_are_ime_aware_or_explicitly_exempt` が、このテストの低レベル fixture の素の TextEdit 3 か所を数えた。理由付きの除外を足して (3dd36545f) 流し直し、26414 件すべて成功 (151 件はスキップ)。IME 関連と `click_then_type` (`test(/ime/) | test(/click_then_type/)`) は 1186 件すべて成功、UI スナップショット (`cargo test -p mimageviewer --test integration ui_snapshot::`) は 317 件成功 (1 件 ignore)。
- 実行時の挙動は未確認 (開発側は製品を起動していない)。直した後の確認は、サブ PC で同じ「クリックしてすぐ入力」を頼む。

## 9. IME オンのとき (再開、2026-12-17)

### 9.1 観測と出どころ

サブ PC の Claude (DESKTOP-4060TI、2026-12-17 09:04〜09:13、master e3848401a の dev-runtime、隔離 data-dir)。
報告は `results-subpc\r1115\report-1115.md`。

- IME オフは直っていた。空欄で 8 件中 8 件が打ったとおり、文字のある欄の途中を押して 3 回とも `abcZdef`。
- IME オン (記録のみ、§4.3 の範囲外): タグの欄をクリックし、すぐ `t a g u` などを 1 キーずつ押して Enter で確定した。
  3 回とも先頭がずれた。tags.db の中身は次のとおり (期待は `たぐ`・`たぎ`・`たご`)。
  - `tagu` → `ぐた`
  - `tagi` → `あぎt` (`t` は半角)
  - `tago` → `あごt`
- 変換中の写真では、変換中の文字が半角の `t` より**前**にある (c-preedit-2)。

利用者から見て同じ不具合なので、§1.1115 のまま扱う (統括の決定、2026-12-17)。§1.1116 とは契機が違うので一緒にしない。

### 9.2 Windows で IME オンの 1 打鍵目に届く順 (コードの参照)

winit 0.30.13 (`src/platform_impl/windows/event_loop.rs`) と mIV の vendor の egui-winit (`vendor/egui-winit/src/lib.rs`):

- キーの押下は `WM_KEYDOWN` (`VK_PROCESSKEY`) で、winit の `KeyboardInput` の論理キーは `NamedKey::Process` になる。
  egui-winit の `try_on_ime_processed_keyboard_input` がこれを隠す (`KeyHold::Hidden`)。離しも隠す。
  なので egui には `Event::Key` も `Event::Text` も届かない。
- `WM_IME_STARTCOMPOSITION` は `Ime::Enabled` になり、egui の `ImeEvent::Enabled` になる (Windows では落とさない)。
- `WM_IME_COMPOSITION` (`GCS_COMPSTR`) は `Ime::Preedit(text, range)` になる。1 打鍵目の `t` は、変換中の文字 `t` になる
  (Google 日本語入力。母音の前は半角の英字で示す)。
- 確定 (`GCS_RESULTSTR`) は `Preedit("")` と `Commit(text)`、`WM_IME_ENDCOMPOSITION` は `Ime::Disabled`。
- mIV の `crates/egui-ime` の `normalize_ime_input` は、文字なしで終わる変換の `Disabled` の前に `Preedit("")` を足す。
  順序は変えない。

クリックした pass の入力 (届いた順) は次のとおり。`tagu` では、同じ pass に `Preedit("た")` まで入ることがある。

```
PointerButton{pressed} → PointerButton{released} → Ime(Enabled) → Ime(Preedit "t")
```

### 9.3 原因

§1.1115 の修正の条件 8 は `Event::Ime` を含む pass を外すので、この pass は今の 1 回の処理を通る。

1. `events()` (Whole) が先に `Preedit "t"` を入れる。空欄なので入力位置 0 に `t` が入り、`cursor_purpose` が
   `ImeComposition` (範囲 0..1) になる。
2. その後に押下を処理する (`builder.rs` の `pointer_interaction`)。
   - 位置決めには、文字を入れる前の空の配置を使う (hint の経路。`press_order` が無いので部分 1 も効かない)。入力位置は 0 になる。
   - 押下の処理が `cursor_purpose = Selection` にするので、バッファの中の `t` は変換中の文字ではなく、ふつうの文字として残る。
   - 新しい押下なので `interrupt_ime()` を頼む。egui-winit は pass の終わりに `set_ime_allowed(false)` → `set_ime_allowed(true)`
     を呼び、`ImmAssociateContextEx` で IME の入力コンテキストを外して付け直す。
3. OS の IME の変換中の `t` は、これで取り消される。結果を見ると、確定して `Commit("t")` が届いたのではない。届けば
   `tt` になる。取り消しの `Disabled` は、mIV の正規化で `Preedit("")` が前に足されても、TextEdit は変換中でないので無視する。
4. 次の打鍵からは新しい変換になり、入力位置 0 に `あ`・`あぎ` が入る。確定すると `あぎ` + 残った `t` = `あぎt` になる。
   `tagu` で `た` まで同じ pass に入った場合は、`た` が残り、`ぐ` が先頭に入って `ぐた` になる。

観測した 3 件は、どれもこの順で説明できる。3 の OS 側の取り消しは、結果からの推論で、OS のメッセージは見ていない。

崩れているものは 2 つある。

- **押下の処理の位置**: IME オフと同じく、押下の後に届いた変換を、押下の前に処理している。
- **変換の打ち切り**: 押下の後に始まった変換を、押下の打ち切りの要求が取り消している。押下で変換を打ち切る
  (上流の「新しい押下は入力位置を動かすので、進行中の変換を終える」) のは、**押下の時点で進行中の変換**のためにある。
  届いた順では、押下の時点にまだ変換は無い。

### 9.4 直し方 (r6 案)

r6 の変更 (実装の 1 回目のレビュー、Astra と agy の第 3 の意見から。範囲を狭める変更だけ):

- 9d の許す種類の検査は、**フィルタを通す前**の `events[split + 1..]` に当てる。標準の1行欄は `Tab`・`Escape` を外す (矢印は通す) ので、
  フィルタの後で数えると、押下の後の `Tab` がすり抜ける。`Focus::begin_pass` はまさにフィルタで外れたキーで focus の移動を
  決めるので、同じ pass で focus が別の欄へ移るのに打ち切りを省き、変換中の文字が元の欄に残り得る (agy P1)。
- 9e を足す: IME の経路では、この pass に focus の移動の要求が無い (`Memory::focus_direction() == FocusDirection::None`)。
  policy 無しで押下より前の `Tab` (9d の範囲の外) による移動要求が残る pass もこれで外す。
- 9a に「書き換えのできる欄 (`text.is_mutable()`)」を足す。読み取り専用の欄は IME の経路に入れない (agy P3)。
- **IME オフにも共通条件10を当てる**: 条件10は `focus_direction() == None` だけとする (レビュー2後の統括決定)。
  IME の raw 9d は維持するが、IME オフではフィルタで落ちるキーの有無だけで棄却しない。
  mIV は全タグ欄の Context に Tab policy を登録済み: main eframe Context (`src/lib.rs:2371`、ROOT・F12 detached・他の deferred/immediate viewport を含む)、
  native video presenter 独自 Context (`src/video/native_presenter/render_core.rs:12502`)。
  各 eframe pass は Context::run_ui → run_pass → on_begin_pass plugins を通り、policy は最初の focusable widget より前に
  Tab の focus_direction を None に戻す (イベントは残す)。よって実アプリの IME オフ `abc` 先頭クリック → x → Tab は xabc、focus は第一欄。
  policy が無い窓では実際の移動要求を条件10で安全側に除外する。plain egui で旧欄に文字が残り focus がどの欄にも残らない形は
  既存の §1.1116 の入力 owner 問題で、条件10では直さない。これを実アプリの Tab に一般化しない。

§4 の `press_order_plan` の範囲を、**押下と離しが同じ pass にそろい、押下の後に新しい変換が始まった pass**
(押下より後は IME・ポインタ・キーの離しと、それに付く時刻などの付帯情報だけ) へ広げる。
前の pass から続く変換、押下の前に始まった変換、離しが次の pass になる押下は、今のまま範囲外にする。

r1 からの変更 (Astra ime-r1、REVISE):

- P1: 離しが次の pass になると、離しの pass の `response.clicked()` で `cursor_purpose` が `Selection` に戻り、変換中の文字が
  ふつうの文字として残る。drag に移ると、選択の片端が動いて元の文字まで消え得る。→ IME の経路では、離しまで同じ
  pass に要る (9c)。保持中の押下と drag での変換の持ち主は扱わない。
- P2: `cursor_purpose` は OS の変換の状態ではない (前の押下の離しで `Selection` に戻った変換中の文字がある)。8a・8b だけでは
  「押下の後に始まった変換」と言えない。→ 押下より後の最初の `Ime` が `Enabled` (Windows の `WM_IME_STARTCOMPOSITION`、
  新しい変換の始まり) であることを要る (9b)。

条件の変更 (§4.1):

- **条件 8 を改める**: 次の 3 つが全部そろうこと。
  - 8a: この欄が変換中でない (`cursor_purpose` が `ImeComposition` でない。今と同じ)。
  - 8b: 押下の境目 (条件 3 のフィルタ前の押下) **より前**に `Event::Ime` が 1 つも無い。
  - 8c: `Event::MiddleClickPaste` が pass のどこにも無い (今と同じ)。
- **押下より後に `Event::Ime` がある pass (IME の経路) は、さらに次の 5 つが全部そろうこと**。どれかが外れたら、
  今と同じく範囲外 (部分 1・2 とも効かせず、今の 1 回の処理と打ち切り):
  - 9a: この欄が IME のイベントの持ち主 (`owns_ime_events`、`builder.rs` の始めで取った値を使う) で、書き換えのできる欄 (`text.is_mutable()`、r6)。
  - 9b: 押下より後の最初の `Event::Ime` が `ImeEvent::Enabled`。`Disabled`・空の `Preedit`・`Commit`・`DeleteSurrounding` から
    始まる列は、新しい変換の始まりの証拠にならないので外す。Linux の egui-winit は `Enabled` を落とすので、この経路は
    Windows だけで効く (mIV は Windows 専用)。
  - 9c: 条件 4・5 の離しが同じ pass にある (§4.1 の `release == true`)。離しの側の `click` が `Some((_, 1))` であることは
    条件 5 のまま。離しと `Enabled`・`Preedit` の前後は問わない (`押下 → Enabled → Preedit → 離し` も対象。どちらでも離しは
    この pass で処理済みになり、ime-r1 P1 の経路は起きない)。
  - 9d: 押下より後の入力 (r6: フィルタを通す前の列で数える。境目の押下そのものは除く。`i.events[split + 1..]`。今の `suffix` は境目の押下を含むので、
    同じ配列にそのまま当てない) が、次のものだけでできている: `Event::Ime`、ポインタの移動 (`PointerMoved`・`MouseMoved`・
    `PointerGone`)、この押下の離し (条件 4 の辺)、その離しの付帯情報 (同じボタンで `pressed: false` の `PointerButtonTime`。
    Windows では §1.919 の入力時刻の取得が押下と離しのそれぞれの直前に入れる。ime-r3 P1)、`PointerInputProvenance` (付帯情報で、
    ふつうの処理は無視する)、キーの離し (`Event::Key { pressed: false }`)、`ModifiersChanged` (r5。mIV の App は毎フレーム、
    欄を描く前に `resync_egui_modifiers_from_os` で値が同じでも入力の列の末尾へ足す、`src/app.rs` の `resync_egui_modifiers_from_os`。
    これを外すと、実アプリでは IME の経路が 1 度も成立しない。`ModifiersChanged` は `InputState` の修飾キーを更新するだけで、
    文字も選択も変えない。Shift は条件 6 が押下と pass の終わりの修飾キーで別に外す) (許す種類を列挙し、ほかは全部外す。外れた
    pass は今の挙動に戻るだけなので、迷う種類は外す側に置く)。`Text`・`Paste`・`Cut`・`Copy`・押された
    `Key` (Ctrl+A などの選択の変更)・AccessKit の要求 (`SetTextSelection` など) が 1 つでも混ざれば外す (ime-r2 P2)。
    変換が始まった後に変換の範囲をふつうの選択で置き換える入力を、新しい経路に持ち込まないため。押下より後の
    `cursor_range.on_event()` の選択の変更は `cursor_purpose` を更新しないので、混ざると次の取り消しが元の文字を消す。
    押された `Tab`・矢印・`Escape` は欄のフィルタで外れても、ここでは外す (r6、agy P1)。
  - 9e: この pass に focus の移動の要求が無い (`Memory::focus_direction() == FocusDirection::None`、r6)。押下より前の `Tab` など、
    9d の範囲の外のキーで focus が動く pass も外す。
- **条件 9 に `Event::Ime(_)` を足す**: IME の経路では、後半を押下の後に適用する。`Enabled` だけの場合も含める
  (打ち切りの判断に使うため)。`events()` の中で `Enabled` は何もしない。

手順の変更 (§4.2 の 4):

- 押下の処理の `if new_press { mem.interrupt_ime() }` を、IME の経路が成立した pass だけ頼まないようにする。
  理由: 8a・8b・9b で、押下の時点にこの欄の変換は無く、この pass の変換は押下の後に新しく始まったもの。打ち切る対象が無い。
  省くのは、この押下が頼む打ち切りだけ。ほかの経路の打ち切りの要求 (focus の移動など) はそのまま残る。IME の経路で
  ない範囲内の pass (IME オフ) では、今と同じく頼む (上流と同じ挙動のまま、変える範囲を最小にする)。
- 後半の `Preedit` は、押下で決まった入力位置 (空欄 + hint text では §4.2 の部分 1 の配置で決めた位置) に入り、
  `cursor_purpose` が `ImeComposition` になる。離しは同じ pass で処理済みなので、次の pass に `clicked()` は来ない。
- IME の候補窓の位置 (`ime.cursor_rect`) と AccessKit の選択は、今と同じく描画用の配置から作る。空欄 + hint text の
  最初の pass は空の配置なので、候補窓は欄の始めに出る。次の pass で変換中の文字の位置に合う (§4.7 の「1 フレーム遅れ」と同じ)。

結果: クリックの pass の `Preedit "t"` は押下で決まった位置に変換中の文字として入り、OS の変換も続く。次の打鍵からは
同じ変換の中で `た` → `たぎ` になり、確定で `たぎ` になる。

範囲外 (今のまま):

- 押下より前に `Ime` がある pass。前の pass から変換中の欄の押下。
- 押下より後の最初の `Ime` が `Enabled` でない pass (変換の終わりや確定だけが押下の後に届く列を含む)。
- 離しが次の pass になる押下 (保持中・drag へ移る押下) で、押下の後に `Ime` がある pass。
- 押下の後に `Ime` と、ふつうの編集・選択の入力 (`Text`・`Paste`・`Cut`・`Copy`・押されたキー・AccessKit の要求) が混ざる pass (9d)。
- `owns_ime_events` でない欄。
- §4.3 のほかの形 (focus を得る押下、二重クリック、Shift、複数行など)。
- 前の pass で `Enabled` だけが届き、`Preedit` が押下の後に来る列。9b で外れる。Windows では `STARTCOMPOSITION` と
  `COMPOSITION` が同じキーの処理で続けて届くので、通常は分かれない。

### 9.5 採らない案

- **mIV の側で、クリックの直後の IME の入力を遅らせる・後から位置を直す**: 症状のパッチになる。
- **egui-winit の打ち切り (`set_ime_allowed` の付け外し) を `ImmNotifyIME(CPS_CANCEL)` などに替える**:
  打ち切りの方法を変えても、押下の後に始まった変換を打ち切る誤りは残る。
- **IME の pass でも押下を常に先に処理する** (条件 8b を外す): 押下の前の変換の確定・取り消しの位置が、押下で移った
  範囲と食い違う (r1 P1-2 の理由のまま)。

### 9.6 状態の組み合わせを減らす検討

新しい状態・pass をまたぐ持ち越しは足さない。判定は今と同じく pass ごとに 1 回で、条件 8 の「IME が関わる」を
「押下より前に IME がある」に狭め、IME の経路には 9a〜9e、両経路に共通条件10 (focus_direction が None) を当てる。打ち切りを頼むかどうかも、同じ `plan` から決まる。
変換中の押下 (押下より前に変換がある組み合わせ)、保持中・drag の押下と変換の持ち主 (ime-r1 P1)、OS の変換の状態を
egui の外から推し量ること (ime-r1 P2)、同じ pass で変換とふつうの編集・選択の入力が混ざる形 (ime-r2 P2) は扱わない。
9b〜9e は、扱う組み合わせを「1 回の pass で完結したクリックと、押下の後に始まる新しい変換だけ」に絞る。IME の raw 9d は policy が消さずに残す Tab 押下も除外する。

### 9.7 実装で足すテスト (handler-level、IME オンの届く順を与える)

`src/app/tests/typing/click_then_type.rs` に足す。どのテストでも、文字列・入力位置に加えて、押下の pass の
`platform_output.ime` の `should_interrupt_composition` を確かめる。`cursor_purpose` は `pub(crate)` なので App 側からは読めない。
変換中かどうかは、空の `Preedit` で変換中の文字が実際に消えるか (変換中なら消え、ふつうの文字なら残る) で確かめる。
直接見る必要があるものは vendor の egui の中のテストに置く (`vendor/egui/src/widgets/text_edit/` の近く、§1.1115 の既存の
vendor テストがあればそこ)。

- 空欄 + hint text、前の pass から focus。押下 (中央) → 離し → `Ime(Enabled)` → `Ime(Preedit "t")` を 1 pass で与える。
  その pass で打ち切りを頼まないこと。続く pass で `Preedit "た"` → `Preedit "たg"` → `Preedit "たぎ"` →
  `Preedit("")` + `Commit("たぎ")` → `Disabled` を与え、`たぎ` になること。変更前の版では、打ち切りを頼み、`たぎt` になる
  (テストは OS の取り消しを再現しないので、`あぎt` ではなく `たぎt`)。
- 同じ pass に `Preedit "t"` → `Preedit "た"` まで入る形 (`tagu` → `たぐ`)。
- 文字のある欄 `abcdef` の c と d の間を押して、同じ pass で `Enabled` → `Preedit "z"`。その後 `Commit("ず")` で `abcずdef`。
- `Enabled` だけが押下の後にある pass (`Preedit` は次の pass)。打ち切りを頼まず、次の pass の変換が押下した位置に入ること。
- 範囲外の固定 (今と同じ結果と打ち切りの要求):
  - 押下より前に `Enabled`・`Preedit` がある pass。
  - 前の pass から変換中の欄の押下 (§4.7 の既存の固定と重なるなら、打ち切りの要求の確認を足す)。
  - `owns_ime_events` でない欄。
- IME オフの範囲内の pass で、今と同じく打ち切りを頼むこと。
- ime-r1 P1 の固定 (範囲外になり、今と同じ結果と打ち切りの要求):
  - 押下 → `Enabled` → `Preedit "t"` の pass (離しは無し) → 次の pass で離し → その後 `Disabled` だけ (取り消し)。
  - 文字のある欄 `abcdef` で押下 → `Enabled` → `Preedit "z"` (離し無し) → 次の pass で末尾まで drag → 次の `Preedit "zu"`。
    範囲外なので、実装の前の版で記録した文字列・選択範囲・打ち切りの要求を正本にして固定する (テストは OS の取り消しを
    再現しないので、今の版でも drag で選んだ文字が置き換わり得る。「元の文字が消えない」は期待にしない。ime-r2 P3)。
- ime-r1 P2 の固定: 前の押下の離しと `Enabled` → `Preedit "t"` が同じ pass に届いて `t` が選択されたまま残った欄で、別の位置へ
  押下 → 離し → `Preedit("")` → `Commit("た")`。最初の `Ime` が `Enabled` でないので範囲外になり、今と同じく Commit が元の
  選択を置き換えること。
- ime-r2 P2 の固定 (9d で範囲外): 前の pass から focus のある `abcdef` で、`abc|def` を押下 → 離し → `Enabled` → `Preedit "z"` →
  同じ pass の後半に、この欄への AccessKit の `SetTextSelection(1..2)`。次の pass で取り消しの `Preedit("")`。`b` が消えず、
  今の版と同じ結果になること。押された `Ctrl+A` を後半に混ぜた形も同じ。
- Windows の実際の列 (ime-r3 P1): `PointerButtonTime(pressed=true)` → 押下 → `PointerButtonTime(pressed=false)` → 離し →
  `Enabled` → `Preedit "t"` を、短いふつうのクリックの時間で 1 pass に与える (`click_then_type.rs` の既存の時刻付きの入力を
  参考にする)。打ち切りを頼まず、確定で `たぎ` になること。時刻の無い合成の列だけでは、実機の経路を確かめたことにならない。
  時刻がクリックの判定に使われるよう `RawInput::input_clock` を設定し (既存の `Field::time`)、短い押下の時間で単一の
  クリックが成立したことも確かめる (ime-r4 P3)。
- 離しが変換の後に来る形 (9c で対象): 押下 → `Enabled` → `Preedit "t"` → 離しを 1 pass で与えても、1 本目と同じく打ち切りを
  頼まず、確定で `たぎ` になること。
- ほかの打ち切りの要求が残ること: IME の経路が成立した pass で、別の経路が打ち切りを頼むと、`should_interrupt_composition`
  が true のまま出ること。`Memory::begin_pass` が要求を初期化するので、要求は UI の closure の中で TextEdit より前に出す
  (`ui.memory_mut(|m| m.interrupt_ime())`)。
- 正規化の補いそのものを確かめるテストでは、TextEdit の結果に加えて、正規化の後のイベント列 (`Disabled` の前に
  `Preedit("")` が入ること) も検査する。空の `Commit("")` は TextEdit だけでも取り消しとして扱えるため。
- mIV の正規化を通した経路 (`crates/egui-ime` の入力の policy を入れた Context):
  - 上の 1 本目と同じ列で、確定の結果が `たぎ` になること (非空の `Commit` があるので `Preedit("")` は補われない)。
  - 取り消し: 上の 1 本目のクリックの pass の後、非空の `Preedit "た"` の次に `Disabled` だけを与えると、正規化が `Preedit("")`
    を補い、変換中の文字が消え、元の文字 (文字のある欄の形では `abcdef`) が残ること。空の `Commit("")` で取り消す形も同じ。
- 候補窓の位置: 空欄 + hint text の IME の経路の次の pass で、`platform_output.ime` の `cursor_rect` が変換中の文字の後ろに
  合うこと (最初の pass は欄の始めでよい)。
- App のフレーム: タグのダイアログ (§3 の `typing_tag_apply_click_then_type_same_pass` と同じ準備) で、押下 → 離し →
  `Enabled` → `Preedit "t"` を 1 フレームで与え、続くフレームで変換と確定を与える。下書きが `たぎ` になり、ショートカットに
  ならないこと。

### 9.8 記録

- 2026-12-17、原因をコードで特定 (§9.3)。
- 設計 r1 の独立レビュー (GPT-6.3 Astra / high、read-only、対象 ad3496111): REVISE。§9.2 の届く順と §9.3 の egui の中の
  因果はソースで成立、OS 側の取り消しは有力な仮説にとどまる (`ImmAssociateContextEx` の呼び出しだけでは取り消しの結果まで
  保証できない)、との確認。P1 1 件 (押下と離しが別の pass だと変換の印を失い、drag では元の文字を消し得る)、P2 1 件
  (8a・8b では押下の後に始まった変換を見分けられない)、P3 1 件 (正規化のテストが補う経路を通らない、`cursor_purpose` は
  App から読めない)。r2 で 9a〜9c を足し、§9.7 にテストを足した。
- 設計 r2 の独立レビュー (同じ会話の続き、対象 5908c5b02): REVISE。ime-r1 の 3 件は解消。P2 1 件 (変換の始まりの後、同じ
  pass で AccessKit の `SetTextSelection` や Ctrl+A がふつうの選択に置き換えると、次の取り消しが元の文字を消す)、P3 2 件
  (範囲外の drag のテストの期待値、離しと `Enabled` の前後)。r3 で 9d を足し、9c に前後を問わないと書き、§9.7 を直した。
- 設計 r3 の独立レビュー (同じ会話の続き、対象 96d89ec36): REVISE。ime-r2 の指摘は解消。P1 1 件 (Windows のふつうのクリックは
  離しの直前に `PointerButtonTime` が入るので、9d が直したいクリックそのものを外す)、P3 1 件 (9d は境目の押下を除いた範囲に
  当てる、見出しと条件の数)。r4 で 9d に離しの `PointerButtonTime` と `PointerInputProvenance` を足し、判定の範囲を明記し、
  §9.7 に時刻付きの列のテストを足した。
- 設計 r4 の独立レビュー (同じ会話の続き、対象 4bc524281): **ACCEPT**。P1・P2 なし。P3 1 件 (時刻付きのテストでは
  `input_clock` を設定し、単一のクリックの成立も確かめる) は実装の補足で、§9.7 に入れた。OS 側の取り消しの推論と、直した後の
  実機の結果は未確認のまま。

- 2026-12-17、r4 の実装を `claude/1115-ime-on` (基点 `4041d85a7`) に追加。
  `press_order_plan` は入口の `owns_ime_events` を引数で受け、8b・8c と9a〜9dを判定し、
  IME の後半も分割する。押下自身の中断の要否を同じ plan に保持し、他の要求は消さない。
  新しい pass 間の状態・補正・遅延は追加していない。
- `click_then_type.rs` の既存 Field に IME 出力の保存・UI closure 内での別の中断要求・
  入口後の focus 取得を検査する layouter・正規化 policy 付き Context の構築を追加。
  新しい raw TextEdit は無いので `RAW_TEXT_EDIT_EXEMPTIONS` の追加は不要。
  `press_click_count()` は `pub(crate)` のため、時刻付きのテストは公開の release edge の
  `click == Some((_, 1))` と `time.input`、Response の click / 非 double-click で確認する。
  `Field::time` は `time` と `input_clock` の両方を設定する。
- 次表の **旧結果はすべて基点ソースからの導出で、実行結果ではない**。
  根拠は旧 `press_order_plan` が IME をすべて外し、Whole の `events()` → `pointer_interaction` →
  `cursor_purpose = Selection` / 新押下の中断、の順になること。空の hint 配置は位置0、
  通常配置は適用済み文字を使う。空 Preedit は Selection では無視され、非空 Commit / Preedit は
  現在の選択を置き換える。drag は primary だけ動かす。以下の C は `(primary, secondary)`、I は押下 pass の中断要求。
  テスト名は `click_then_type_ime_` の後半 (最後の App テストだけ全名)。

| 追加テスト | 検査・旧結果 (導出) | 新期待値 |
| --- | --- | --- |
| `empty_hint_composition_continues` | 最初 t / C(0,0) / I=true、最後たぎt / C(2,2) | 最初 t / C(1,0) / I=false、最後たぎ / C(2,2) |
| `two_preedits_in_press_pass` | 最初た / C(0,0) / I=true、最後たぐた / C(2,2) | 最初た / C(1,0) / I=false、最後たぐ / C(2,2) |
| `existing_text_inserts_at_press` | 最初 abcdefz / C(3,3) / I=true、最後 abcずdefz / C(4,4) | 最初 abczdef / C(4,3) / I=false、最後 abcずdef / C(4,4) |
| `enabled_only_after_press` | abcdef / C(3,3) / I=true、次からの変換・確定は abcずdef | 同じ文字・位置、押下時 I=false |
| `before_press_unchanged` | t / C(0,0) / I=true、空 Preedit + Disabled 後も t / C(0,0) | 同じ (8b、Whole) |
| `nonowner_snapshot_unchanged` | 入口の owner は false、layouter が focus を復帰。abcdef / C(3,3) / I=true、取消後も同じ | 同じ (9a、Whole)。focus 取得の中断も維持 |
| `off_press_still_interrupts` | t / C(1,1) / I=true | 同じ (既存 IME オフ経路) |
| `release_next_pass_unchanged` | t / C(0,0) / I=true、次 pass の離し・その後の Disabled でも同じ | 同じ (9c、Whole) |
| `held_drag_unchanged` | abcdefz / C(3,3) / I=true → drag C(7,3) → Preedit zu で abczu / C(5,3) | 同じ (9c、元の defz が置換される旧挙動も固定) |
| `selected_stale_preedit_commit_unchanged` | 前押下 I=true。離し + 変換で t / C(1,0) が Selection のまま残る。次押下の空 Preedit + Commit はた / C(0,0) / I=true | 同じ (9b、Whole) |
| `mixed_selection_unchanged` | AccessKit 1..2 と Ctrl+A の各形: abcdefz / C(3,3) / I=true、次の空 Preedit でも b を含め全体が残る | 同じ (9d、Whole) |
| `first_event_not_enabled_unchanged` | Disabled / 空 Preedit / Preedit t / Commit た / DeleteSurrounding(0,0) の順に文字は空・空・t・た・空、すべて C(0,0) / I=true。前 pass Enabled でも t / C(0,0) / I=true | 同じ (9b、Whole) |
| `timed_windows_click` | 10.0〜10.05 の単一クリック、離しの input 時刻あり。t / C(0,0) / I=true → 最後たぎt | 同じ単一クリック、t / C(1,0) / I=false → 最後たぎ |
| `release_after_preedit_same_pass` | t / C(0,0) / I=true → 最後たぎt | t / C(1,0) / I=false → 最後たぎ (離しの前後不問) |
| `preserves_other_interrupt_request` | closure で先に別の中断を要求。t / C(0,0) / I=true、空 Preedit 後も t | t / C(1,0) / I=true、空 Preedit 後は空 / C(0,0) |
| `normalized_commit` | t / C(0,0) / I=true → 最後たぎt / C(2,2)。非空 Commit + Disabled に補完なし | t / C(1,0) / I=false → 最後たぎ / C(2,2)、同じく補完なし |
| `normalized_cancel` | 空欄は t / C(0,0)、既存欄は abcdeft / C(3,3)、I=true。Preedit たの後の Disabled / 空 Commit は空 Preedit が補われ、最終 t / C(0,0) または abcdeft / C(3,3) | 押下時は t / C(1,0) または abctdef / C(4,3)、I=false。補完列自体を検査し、最終は元の空欄 / C(0,0) または abcdef / C(3,3) |
| `candidate_rect_catches_up_next_pass` | t / C(0,0) / I=true、次 pass の候補窓も文字の前 | t / C(1,0) / I=false、次 pass の候補窓は文字の後ろ (公開 galley 位置と一致) |
| `typing_tag_apply_click_then_type_ime_same_pass` | 実 App の下書き t / C(0,0) / I=true → たぎt、KeyAction は無し | t / C(1,0) / I=false → たぎ、後続フレームも既存 harness で選択・IME owner・KeyAction 無しを検査 |

- 既存 `click_then_type_carried_ime_composition_press_unchanged` に押下 pass の I=true の検査を追加。
  持ち越し変換 t を Text x で置換し、押下で C(1,1) になる旧期待値は変更していない (8a、Whole)。
- 当時は設計とコードの矛盾を見つけられなかった。現行 `Memory::owns_ime_events` は `has_focus` を返すため、
  9a のテストは入口で非 owner、配置時に focus を戻す形にしたが、当初の文字列・保存 caret・中断要求の assertion だけでは
  snapshot の取り違えを検出できなかった。r6 で出力 cursor_range の検査を追加する (下記)。
  OS が中断要求にどう応答するかは、この headless テストからは判定しない。
- 利用者の指示により cargo・nextest・ビルド・テスト・製品起動は実行していない。
  変更した Rust 2ファイルを standalone rustfmt で整形しただけで、コンパイル結果・テスト結果・
  今回の実装レビュー結果は無い。コミットなし。共有 runner の検証と実装レビュー、実機確認は未実施。

- 2026-12-17、統括から基点実装 commit `07b272be6` の共有 runner 結果を受領:
  `cargo nextest run -p mimageviewer --lib --run-ignored all -E 'test(/click_then_type/) | test(/ime/)'`
  は1222件中1217件成功・5件失敗。統括指定の対応対象は
  `typing_tag_apply_click_then_type_ime_same_pass` の押下フレームの中断要求 assertion だけ。
  Field-level IME テストはすべて成功したとの報告。残りは §1.1116 の ignore と無関係な ignored benchmark。
- この App 失敗をソースで追跡し、**r4 条件9dの設計漏れ**を確認。
  `src/app.rs` の `update_frame` は `resync_egui_modifiers_from_os` を呼び (調査時110474行)、
  その後 `render_main_dialogs_before_open` (110944行) → `show_tag_apply_dialog`
  (`src/app/update_phases.rs:892`) → TextEdit (`src/ui_dialogs/tag_apply.rs:128`) を描く。
  resync は focused の Windows 入力に、値が同じでも無条件で
  `input.events.push(Event::ModifiersChanged(modifiers))` を行う (`src/app.rs:70160`)。
  今回のテストは ROOT.focused=true を設定しており、この追加を通る。
  従って欄が読む列は `押下 → 離し → Enabled → Preedit t → ModifiersChanged` になる。
- `EventFilter::matches` は Key 以外をそのまま通す
  (`vendor/egui/src/data/input/event_filter.rs:50`)。末尾の ModifiersChanged は
  `press_order_plan` の9d許可列挙 (`builder.rs:1436`) に無く、`_ => false` により
  `None` へ戻る (`builder.rs:1462`)。Whole で変換を処理した後、新押下が実際に
  `mem.interrupt_ime()` を要求する (`builder.rs:955`)。
  end_pass がその要求を IME 出力へ反映する (`vendor/egui/src/context.rs:3529`) ので、
  テストの出力読取の誤りではない。複数 pass の OR を仮定しなくても中断要求を説明できる。
  harness の tick 同様に ModifiersChanged を先頭へ足しても、App が末尾へ追加する分は残る。
  実アプリにも存在する経路なので、テスト設定だけの違いとして期待値を true に変えることはしない。
- 統括の「設計変更が必要なら停止」に従い、実装・テスト・§9.4 は変更せず停止。
  次は9dで ModifiersChanged を扱う設計判断・独立レビューが必要。
  今回はこの §9.8 記録だけを追加し、cargo・テスト・ビルド・コミットは実行していない。
  現状の再実行では同じ App assertion の失敗が残る見込みで、修正後の成功結果は未受領。
- 設計 r5 (設計担当、2026-12-17): 9d の許す種類に `ModifiersChanged` を足す。値は問わない (Shift は条件 6 で外れる)。
  r4 の独立レビューの後の小さい変更なので、別の設計レビューは挟まず、実装の 1 回目の独立レビュー (Astra と agy) で
  この変更も確かめる。テストは、App のフレームのテストに加えて、Field の列の末尾に `ModifiersChanged(NONE)` を足す形と、
  `ModifiersChanged(SHIFT)` で外れる形 (条件 6) を足す。

- 2026-12-17、r5 を実装 (基点 `ba77194bf`)。9d に `Event::ModifiersChanged(_)` を追加し、
  App テストは変更せず維持。Field に `click_then_type_ime_trailing_modifiers_none_keeps_composition`
  と `click_then_type_ime_trailing_shift_unchanged` を追加。
  NONE の旧期待値は最初 t / C(0,0) / I=true → 最終たぎt / C(2,2)、新期待値は
  最初 t / C(1,0) / I=false → 最終たぎ / C(2,2)。
  SHIFT は条件6により旧・新とも最初 t / C(0,0) / I=true。Shift を離して次の変換・確定を与えると
  最終たぎt / C(2,2)。旧期待値はいずれもソースからの導出で、実行結果ではない。
  SHIFT の Whole は Preedit の後、Shift-click が空の hint 配置で両端を0にして Selection に戻すため、
  次の変換は残った t の前へ入る。新しい raw TextEdit は追加していない。
  cargo・nextest・ビルド・テスト・コミットは実行していない。r5 の実行・レビュー結果は未受領。

- 2026-12-17、統括から `2377edec2` の click_then_type + ime 共有 runner 1217/1217 成功を受領。
  その後、レビュー2全文の記載として本体 lib 26491 件成功・151 件スキップも受領。初回実装レビューは Astra REVISE (P2 1 / P3 2、製品コードには問題なし、r5 は安全と評価)、
  第三の意見 agy REVISE (P1 1 / P2 1 / P3 1)。この指摘を受けた r6 を実装。
  IME の9dは raw suffix を検査し、9aには text.is_mutable() を追加。9e の focus_direction は input lock 外で読む。
  初回 r6 は **IME オフも共通条件10で変更**し、focus_direction が None でない場合と raw suffix のフィルタで外れる押下キーを棄却した。
  後者は実アプリの Tab policy により移動しない入力まで除外するため、レビュー2後の統括決定で削除 (下記)。
- 非 owner テストは出力 cursor_range (6,6) と保存 caret (3,3) を別に検査するよう強化。
  owner check を外した誤分割は出力 (3,3) になり、この assertion で検出する。
  Disabled → Enabled → Preedit t の押下後列は、最初の Ime が Enabled でないため Whole、t / 保存 C(0,0) / I=true。
  read-only &str 欄は abcdef / 保存 C(3,3) / 出力 C(6,6)、IME 出力なしを期待。
  plain egui の Tab 後置 (第二欄なし)、Shift+Tab の後 Shift を離す列、Tab 前置、Ctrl付き Tab・Escape (フィルタで外れる)・ArrowRight (フィルタは通り raw 9d で外れる) も追加。
  これらは t / 保存 C(0,0) / I=true、クリックの request_focus で当該欄に focus が残る。
  範囲外の期待値は `4041d85a7` の Whole / Focus / TextBuffer のソースから導出したもので、実測値ではない。
  既存 IME オフ Tab テストは Whole の abcx / 保存 C(0,0) / 出力 C(4,4) に変更。
  raw 境目前の filtered Tab テストも Whole の abc / 保存 C(0,0) に変更。
- 第二欄を伴う plain egui (mIV の Tab policy 無し) の click + Tab 2テストは、当時期待値の要求が衝突するため設計担当へ確認した。
  `4041d85a7` でも、空欄 + hint は events を widget allocation より前に適用するため、まず x または t が入る。
  `Focus::interested_in_focus` の Next は第一欄で `give_to_next=true` にし (`memory/mod.rs:685`)、
  押下の `request_focus` は focus を戻しても give_to_next を消さない (`memory/mod.rs:956`)。
  第二欄の allocation が focus を取得し、その get_response がクリック位置を欄外と判定して放棄する
  (`context.rs:2089`)。最終 focus は無しになり、第一欄の x / t は保存 C(0,0) で残る。IME は中断要求 true。
  従って旧 Whole を保存する r6 では「非 focus 欄に文字を残さない」を assertion にはできない。
  この時点では旧結果を固定するか、残存を解消する設計へ範囲を広げるかの回答待ちで、2ケースの追加を保留した。
  r6 の製品実装・上記6テスト追加と既存3テスト修正・文書更新は行ったが、cargo・nextest・ビルド・テスト・
  コミットは実行していない。standalone rustfmt と git diff --check のみ実施。
- 2026-12-17、統括の決定を受け、第二欄を伴う plain egui の2テストも旧 Whole の結果で固定して追加。
  `click_then_type_tab_with_second_field_whole_unchanged` は第一欄 x / 保存 C(0,0) / 出力 C(1,1)、
  `click_then_type_ime_tab_with_second_field_whole_unchanged` は第一欄 t / 保存 C(0,0) / 出力 C(1,0)。
  両方とも押下 pass の中断要求 true、第二欄は空、最終 focus は無し。期待値はソースからの導出で実測ではない。
  第一欄の残存は既存の §1.1116 (クリックの pass で focus が移る入力 owner の問題) に属し、
  今回の共通条件10の修正範囲外。残存を消す修正やテスト用の focus 操作は追加していない。
  新しい raw TextEdit の第二欄は理由付き監査免除を追加。cargo・テスト・ビルド・コミットは未実施。
- 2026-12-17、`ee3c7ba19` のレビュー2全文を読んだ。REVISE、P1なし・P2 2件・P3 3件。
  P2は実アプリの Tab policy の見落としと条件10後半の検出不能テスト、P3は境目添字テストの空振り、
  矢印フィルタの誤説明、古い設計・検証記録。統括から同 commit の共有 runner 絞り込み1225/1225成功を受領。
  レビュー全文には r5 全 lib 26491件成功・151件スキップも記載されていた。
- 統括決定に従い条件10の raw filtered-key 検査を撤去し、focus_direction == None のみ残した。
  IME の raw 9d は変更せず、押下後の押された Tab を引き続き除外する。
  mIV の Tab policy は `src/lib.rs:2371` と native presenter `render_core.rs:12502` の登録をコードで確認。
  ROOT・F12 detached・他の deferred/immediate viewport は同じ eframe Context の begin-pass plugin を通る。
- 実 policy 付き Field の2テストを追加。IME オフ abc の先頭へ x → Tab は xabc / 保存・出力 C(1,1)、
  focus は第一欄、第二欄は空・非 focus、中断 true。IME オンの空欄 t → Tab は raw 9d で Whole、
  t / 保存 C(0,0) / 出力 C(1,0)、focus は第一欄、第二欄は空・非 focus、中断 true。
  これらはソースから導出した期待値で、今回の追加テストの実測値ではない。
  前の「focus がどの欄にも残らない」2テストは plain egui の固定として保持し、コメントに policy 無しを明記。
- Memory::focus_direction は公開せず、vendor 内 `press_order_tests::tab_policy_clears_direction_before_text_edit_press_order`
  で policy と同じ on_begin_pass callback を登録。TextEdit の layouter (plan 読取直前) で None を検査し、
  xabc / C(1,1) / 第一欄 focus も検査する。mIV 側は実 policy を使い、vendor 側だけ同じ操作を再現する。
  境目添字テストは plain Tab の Whole C(0,0) を残し、Ctrl+Tab の分割 C(1,1) を追加。
  Ctrl+ArrowRight は標準 singleline のフィルタを通り raw 9d で外れる、とコメント・記録を訂正。
  追加・変更テストの期待値はコードから導出。cargo・nextest・ビルド・テスト・コミットは未実施で、
  standalone rustfmt と git diff --check のみ実施 (実装担当)。
- `75ded9841` (レビュー 2 の修正) は共有 runner で絞り込み1227/1227成功・vendor egui `press_order|text_edit` 5/5 成功。レビュー 3 は ACCEPT (P1・P2 なし、P3 2 件は文書の記録で、この記録で対応)。最終版の本体 lib 全件と実機確認は未実施。

## 8. 当初の IME オフ実装の上流向け要約 (提出しない、英語)

上流の egui へは報告しない (利用者の判断、2026-12-16)。当初の IME オフ実装 (§4) の要約を記録として残す。
§9 の IME 対応と r6 共通条件10による対象範囲の縮小は、この歴史的要約には含めない。

Not submitted: the user decided not to report this upstream (2026-12-16). Kept as a record only.

**Title:** TextEdit applies a pass's keyboard input before its pointer press (caret jumps / first keystroke moves to the end)

**Repro (egui 0.38.0, also 0.37):** a focused, empty single-line `TextEdit` with `hint_text`. Deliver one `RawInput` with
`PointerButton { pressed: true }`, `PointerButton { pressed: false }` and `Text("t")` (press inside the field), then a second
`RawInput` with `Text("ag")`. Result: `"agt"` instead of `"tag"`. Happens in practice when a click and the first keystroke land
in the same frame (UI automation, fast typing on a busy frame). Without hint text the visible result is correct only because the
press maps to the end of the new text; with existing text `"abc"`, pressing in front of it and typing `x`, `y` this way gives
`"yabcx"` instead of `"xyabc"`.

**Cause:** in `TextEdit::show_returning_text`, `events()` applies all of the pass's Text/Key events and stores the caret, and only
afterwards `TextCursorState::pointer_interaction` places the caret at the press. In the hint-text path the press is also
hit-tested against the stale empty galley (the one kept for painting), which always maps to index 0.

**Fix (as implemented in mIV, scoped):** for a single-line field that already had focus in the previous pass, when the pass has
exactly one plain primary press on that field (single click by both press- and release-side click counts, not dragged, no
Shift, no IME / middle-click paste, no return key before the press): apply the events before the press, then the press
(hit-tested at the press position against the galley with those events applied), then the events after the press. In the
same scope, the hint-text path hit-tests against the galley with this pass's applied input. Everything else keeps the
current single-pass order. Not covered: a press that moves focus to another widget in the same pass (keyboard ownership
within a pass would need a central owner).

