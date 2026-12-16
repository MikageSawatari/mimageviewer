# §1.1115 クリック直後の入力の順序 (TextEdit の押下と文字の処理順) — 設計

状態: 設計 (2026-12-16)。実装は統括の指示待ち。v6.3 には入れない (v6.4 以降)。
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

`src/app/tests/typing/click_then_type.rs`:

- `click_then_type_same_pass_empty_hint_field_keeps_first_char_first` — A。素の `egui::Context` と TextEdit 1 つ。
- `click_then_type_same_pass_empty_field_without_hint_control` — B (対照。今も通る)。
- `click_then_type_same_pass_nonempty_field_inserts_at_clicked_position` — C。
- `click_then_type_same_pass_unfocused_field_keeps_first_char` — D。
- `typing_tag_apply_click_then_type_same_pass` — 報告の経路。本物の App のフレームでタグのダイアログを開き、
  focus 済みの空欄を押す pass に `t` を入れ、続けて `ag` を入れる。各フレームで下書きと入力位置を確かめる。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/click_then_type/)'
```

結果は §7。

## 4. 直し方

### 4.1 方針: TextEdit の中で、押下より前の入力・押下・押下より後の入力を、届いた順に処理する

`vendor/egui/src/widgets/text_edit/builder.rs` の `TextEdit::show_returning_text` だけを変える。

1. その pass の入力列 (`InputState::events`) の中で、最初の `Event::PointerButton { pressed: true, .. }` の
   位置を境目にする (ボタンの種類は問わない。`pointer_interaction` が `any_pressed()` を見るのと揃える)。
   押下が無い pass は今と同じ (全部を 1 回で処理)。
2. 配置の途中の `handle_events` (1 回目) は、境目より前の入力だけを `events()` に渡す。
   AccessKit の値の設定 (`accesskit_set_text_request`) も 1 回目だけで扱う。
3. 押下の処理 (`pointer_interaction`・focus の要求・IME の中断) は今の場所のまま。ただし位置決めには、
   **1 回目までの入力を反映した配置**を使う。空欄 + hint text の経路では、`handle_events` に渡した
   `galley_clone` を位置決め用に残し、描画には今と同じく空の配置を使う (hint と文字を同時に描かない今の規則を保つ)。
4. 押下の処理の直後、`response.mark_changed()` より前に、境目から後の入力を 2 回目の `events()` で処理する。
   条件は今と同じく「この欄が focus を持つ」(押下で focus を得た直後の欄も含む。`Memory::request_focus` は
   同じ pass で `has_focus` を true にする)。別の場所でのクリック (既定の `SurrenderFocusOn::Clicks`) では、
   この欄は配置の確保 (`create_widget` の `pointer_clicked_elsewhere`) で focus を手放しているので、続きは
   押された側の欄が自分の 2 回目で受け取る。focus を手放さない設定 (`Never`、履歴の▼・一覧の行の押下、
   `src/ui_history_field.rs`) や、離しが次の pass になる場合は、今と同じくこの欄が続きを受け取る。
5. 2 回目で文字が変わったら、配置を作り直して描画に使い (hint の経路を除く)、`request_repaint` する。
   今の pass の確保済みの大きさは 1 回目の配置のまま (自動幅の欄は次の pass で合う。今の hint の経路の
   「1 フレーム遅れ」と同じ扱い)。`text_changed`・`cursor_range` (出力と AccessKit の選択変化) は 2 回の結果をまとめる。

これで A は `tag`、C は `xyabc`、D は `tag` になり、B は今と同じ。押下が無い pass と、押下より前の入力の
扱いは変わらない。押下の後に届いた文字だけが、時間の順どおり押下の後に入る。

### 4.2 採らない案と理由

- **mIV 側でクリックの後に待つ・入力を遅らせる・入力位置を末尾へ直す**: 遅らせる・後から直すのは症状の
  パッチ (CLAUDE.md の「バグ修正の一般原則」)。C・D も残る。
- **egui の pass 自体を押下の位置で分ける** (押下より後の入力を次の pass へ持ち越す): 順序の問題は全 widget に
  効くが、キー操作の所有 (`keyboard_input`)・IME の plugin (`ime_focus` は `begin_pass` より前に RawInput を
  viewport ごとに追う)・native presenter のキュー・複数 viewport の immediate 描画など、mIV の入力の所有者が
  全部 1 pass ずれ、影響の範囲が大きい。順序を誤るのは TextEdit (押下で入力位置を変え、同じ pass で文字を入れる
  widget) だけなので、TextEdit の中で直す。
- **空欄 + hint text の位置決めだけ新しい配置にする**: A は直るが、C・D の同じ原因が残る。4.1 の 3 として含める。

### 4.3 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

新しい状態・フラグ・持ち越しは作らない。1 pass の入力列を境目で 2 つに分けて同じ `events()` を 2 回呼ぶだけで、
pass をまたぐ保持は無い。押下が 1 pass に複数あっても境目は最初の 1 つ (押下の処理は今も 1 pass に 1 回)。
まれな失敗に当たるものは無い。

### 4.4 触れないもの

- `pointer_interaction` の中身 (§1.691 の右クリックの選択保持、二重・三重クリック、Shift クリック、drag の継続)。
- 押下が無い pass の drag 継続中の入力 (押下の境目が無いので今と同じ)。
- `crate::ime_focus` / `crates/egui-ime` の helper、`tag_apply.rs` の自動 focus (原因ではない)。
- IME: 押下の後に届いた `Ime` は 2 回目で処理する。新しい押下での `interrupt_ime` は今と同じ。

## 5. vendor の egui の変更であることの扱い

- 直す場所は vendor の egui なので、`vendor/egui/PATCHES.md` に節を足す (ファイル / hunk と保持する規則)。
- ブランチで本体 lib 全件 (`.\scripts\test-lib-full.ps1` を run-heavy の `-FullTest`) が要る (vendor の egui は共有の土台)。
- 上流 egui にも同じ順序の問題がある (0.38.0 の `builder.rs` は mIV の差分の外の箇所)。上流へ出すかは統括の判断。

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
ダイアログで egui ではない。C・D はすべての TextEdit に当たるので、欄ごとの対処はしない (4.1 で一括して直る)。

## 7. 記録

- 2026-12-16 17:47、run-heavy 経由 (`cargo nextest run -p mimageviewer --lib -E 'test(/click_then_type/)'`、
  土台は master 99ab939be + このテスト): 5 件中 1 件成功・4 件失敗。予想どおり。
  - A `click_then_type_same_pass_empty_hint_field_keeps_first_char_first`: 失敗、`"agt"` (期待 `"tag"`)。
  - B `click_then_type_same_pass_empty_field_without_hint_control`: 成功 (対照)。
  - C `click_then_type_same_pass_nonempty_field_inserts_at_clicked_position`: 失敗、`"yabcx"` (期待 `"xyabc"`)。
  - D `click_then_type_same_pass_unfocused_field_keeps_first_char`: 失敗、`"ag"` (期待 `"tag"`)。
  - `typing_tag_apply_click_then_type_same_pass`: 失敗。押下と `t` の pass の直後に `caret/composition end`
    が 0 (期待 1)。下書きは `t` で、入力位置だけが先頭へ戻った。報告の `tag-echo-05` → `ag-echo-05t` と同じ。
- 実行時の挙動は未確認 (開発側は製品を起動していない)。直した後の確認は、サブ PC で同じ「クリックしてすぐ入力」を頼む。
