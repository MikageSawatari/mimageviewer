# 入力欄の履歴を 1 件ずつ消す (§1.1074) 設計

状態: 設計案 (2026-12-13、設計担当 ClaudeCode Opus 5.5)。独立レビュー前。実装は後で Codex GPT-6.1 Sol / high。
正本の要望は [next-release-backlog.md §1.1074](next-release-backlog.md)。共有部品の既存設計は
[search-input-history-plan.md](search-input-history-plan.md) (§1.756)。本書はその部品に「行を消す」を足す差分の設計。
本書のコードに関する記述は master `707442839` のコード読みによる (製品は起動していない)。

## 1. 利用者が決めたこと (変えない)

- 5ch 新スレ >>139 の要望 (フォルダバーの最近開いた場所から、一時的に開いた場所を消したい) を v6.2 に入れる (2026-12-13)。
- UI は利用者の案: **X の検索履歴の一覧のように、履歴の各行の右側に × を置いて 1 件ずつ消す**。
- **検索などの履歴も同じ UI にそろえる**。共有部品 `src/ui_history_field.rs` を使う全部の欄が対象 (§2)。
- 履歴を消すだけで、実ファイル・お気に入りは変えない (バックログの方針)。

§1.756 の設計 §1 には「1 件ずつの削除は付けない」と書いてある。今回の利用者の決定でこれを改める。
実装時に search-input-history-plan.md §1 のその 1 文を「§1.1074 で 1 件ずつの削除を足した」に直す。

## 2. 対象の欄と履歴の持ち主

部品の描き方は 2 通りある: 入力欄の下に自前の `Area` を出す `show_singleline` と、フォルダバーの階層表示
(入力欄が無い状態) でメニューを出す `show_button`。両方に × を付ける。

| 欄 | 描画箇所 | 部品の経路 | 履歴の持ち主 (正本) | 一覧に渡す中身 |
| --- | --- | --- | --- | --- |
| フォルダバー (階層表示中) | `ui_main.rs` `FolderTailPart::Input` の breadcrumb 分岐 | `show_button` (`egui::Popup::menu`) | 表示中の A/B スロットの `QuickFolderWorkspace::recent_folders` (スロット無しなら `App::recent_folders`)。`App::recent_folder_entries()` が返す一覧 | **現在のフォルダを除いた**最大 20 件のフルパス (`history_paths`) |
| フォルダバー (入力中) | 同じ箇所の入力欄分岐 | `show_singleline` | 同上 | 同上 |
| 現在地の絞り込み (一時バー) | `ui_main.rs` `render_search_bar` | `show_singleline` | `Settings::search_input_history` の `Local` | 保存されている一覧そのまま |
| コンテナ検索 (一時バー) | `ui_main.rs` favsearch バー | `show_singleline` | 同 `Container` | 同上 |
| アイテム検索 Ctrl+G (一時バー) | `global_search_ui.rs` | `show_singleline` | 同 `Metadata` | 同上 |
| Everything 検索 (一時バー) | `global_search_ui/everything/ui.rs` (`everything.rs` から呼ぶ) | `show_singleline` | 同 `Everything` | 同上 |
| 常設の検索欄 ×4 | `ui_pinned_search::draw_pinned_search` → `PinnedSearchAction` | `show_singleline` | 同 (種類ごと。一時バーと共有) | 同上 |

対象外: タグビューの入力欄 (`visible: false` で履歴を出さない)、`ui_toolbar_layout.rs` と
`address_breadcrumb.rs` のスナップショット用 fixture (§7 で × の見た目の確認に使う)。

持ち主ごとの規則 (コードの現状):

| 持ち主 | 保存先 | 保存しない設定・使えないとき | 重複と順序 | 件数 |
| --- | --- | --- | --- | --- |
| フォルダ (A/B) | `settings.db` の `quick_folder_recent_folders` (A/B の 2 本)。旧形式の `recent_folders` は**スロット A の写し** (`sync_quick_folder_settings` が毎回 A の一覧を書く。旧版へ戻したとき用) | 保存しない設定は無い。`show_address_bar_history_menu` オフなら▼を出さない。検索中は▼が無効。detached の投影中 (`main_folder_history_available()` が false) は一覧が空 | `push_recent_folder_entry`: `path_eq` で重複を除き先頭へ | 20 (`MAX_RECENT_FOLDERS`) |
| 検索 (4 種類) | `settings.db` の `search_input_history` (種類ごとの `Vec<String>`) | `save_search_input_history` オフなら記録せず、中身は空、▼も出さない (オフ = 空) | `SearchInputHistory::record`: 前後の空白を除き、完全一致の重複を除いて先頭へ | 種類ごとに 20 |

読み込み時の旧形式の移行 (`App::new` 付近): A/B の一覧が両方空で旧 `recent_folders` が空でなければ、旧一覧を A へ
入れる。消した後もこの移行が古い履歴を生き返らせないことを §7 で確かめる。

## 3. 設計担当の推奨案

確定していない点は §10 で利用者に確かめる。推奨は次のとおり。

### 3.1 × の動き

- 各行の右端に × を置く。**押しても一覧を閉じず、その行を選んだことにもしない** (移動・検索はしない)。
- **確認なしですぐ消す** (X と同じ。全件クリアも確認なしで、1 件ならなおさら)。元に戻す操作は付けない。
  間違えて消しても、またその場所を開く・その語で検索すれば普通に履歴に入る。
- 消したらその場で設定を保存する (§5.3)。トーストは出さない (行が消えることが結果の表示)。
- 消した後の一覧は同じ位置に開いたまま、1 行減った形で描き直す。0 件になったら「履歴はありません」を出す。

### 3.2 キーボード

推奨: **一覧が開いていて行を選択しているとき (↑↓ で選んだ行がある) の <kbd>Shift</kbd>+<kbd>Delete</kbd> で、
選択中の行を消す**。ブラウザのアドレス欄の候補を消す操作と同じ組み合わせ。

- keymap の対象にしない (固定)。履歴の一覧の中の ↑↓・Enter・Esc は「コンボボックスと同じ部品内操作」として
  `KeyAction` の対象外 (keymap-spec.md の固定入力の表、§1.756 の行) で、行を消すキーも同じ部品内操作だから。
  固定の理由を keymap-spec.md の同じ行に足す。
- 修飾なしの <kbd>Delete</kbd> は今どおり入力欄の文字を消す (入力欄の編集なので一覧は閉じる)。
  階層表示中のメニュー (入力欄が無い) でも、そろえるため Shift+Delete だけにする。
- IME の変換中 (`ime_input_active`) は扱わない (他の履歴キーと同じ)。
- 選択している行が無いとき (▼で開いただけ) は扱わず、今どおりに流す (入力欄なら切り取り)。
- **Windows では Shift+Delete は「切り取り」でもある** (`crates/egui-ime/src/clipboard.rs` の
  `winit_clipboard_command` が `Event::Cut` を作る)。行を消すと決めた押下では、その `Key` イベント・同じ押下から
  作られた `Event::Cut`・native の key edge を全部消費し、入力欄の切り取りにも後段のショートカットにも渡さない。
  今の `claim_history_key` は修飾なしの押下だけを消すので、Shift 付きの押下と `Event::Cut` を消す claim を足す。
  **グリッドの `GridDelete` (既定 Delete = ごみ箱へ移動) などへ漏れると実ファイルに触れる**ので、§7 の検査を必須にする。
- 消した後の選択位置: 消した行の位置に留まる (次の行が選択される)。末尾を消したら 1 つ上。0 件なら選択なし。
  マウスの × で選択中より上の行を消したときは、選択が同じ項目に残るよう 1 つ上へずらす。
- 同じ入力の束で Shift+Delete と Enter が両方来たら、消すほうだけを行い Enter は消費して確定しない
  (まれ。どちらの順でも結果が 1 つに決まるように)。
- × の tooltip に「履歴から削除 (Shift+Delete)」と書き、キーの存在を知らせる。

キーを付けない案 (マウス・タッチだけ) は §9 の比較を参照。

### 3.3 履歴を保存しない設定のとき

- 検索: `save_search_input_history` オフでは中身が空で▼も出ないので、× が出る場面が無い。何も足さない。
- フォルダ: 保存しない設定は無い。▼を隠す設定 (`show_address_bar_history_menu` オフ) では一覧が出ないので × も無い。
- detached の投影中のフォルダ履歴は一覧が空なので × は出ない。消す処理も `main_folder_history_available()` が
  false なら何もしない (記録側の `remember_recent_folder` と同じ入口の条件)。

### 3.4 フォルダの A/B と旧形式のどれから消すか

推奨: **今表示している一覧の持ち主だけから消す** (= `recent_folder_entries()` が返す一覧。普通は表示中の A か B)。

- もう片方のスロットの一覧は変えない。A/B は一覧を分けて持つ設計で、見えていない側の一覧が変わると驚くため。
- 旧形式の `recent_folders` は A の写しなので、消した後に `sync_quick_folder_settings()` を通せば自動でそろう。
  旧形式を別に消す処理は作らない。
- 戻る/進む (←/→) の履歴、一覧位置の記憶 (`folder_history`)、お気に入り、A/B の記憶した場所、実フォルダは変えない。
- 現在のフォルダは一覧に出ない (今の仕様) ので、今いる場所は消せない。別の場所へ移ると一覧に出て消せる。

### 3.5 消した後にまた開いたら

普通に履歴に入る (先頭へ)。「消した項目を二度と記録しない」除外リストは作らない。続けて使いたくない場所を
抑える目的ではなく、一時的に開いた場所を一覧から除くための機能だから。続けて使う場所はお気に入りに残す (既存の案内どおり)。

### 3.6 mIV Remote・AI 連携 (MCP)・診断ログ

- 検索の入力履歴は Remote・MCP・診断ログに渡さない設計 (§1.756 §8) で、フォルダの最近開いた場所も
  Remote・MCP・agent_ipc の応答には出ていない (`crates/remote-web`・`crates/mcp-server`・`src/remote_ipc`・
  `src/agent_ipc` に該当の参照が無いことを確認)。したがって **他の経路から見える一覧は無く、足す扱いも無い**。
- 消した項目の中身 (検索語・パス) をログ・perf event に書かない。保存に失敗したときのログも件数・種類だけにする。

## 4. 状態の組み合わせを減らす検討 (CLAUDE.md の設計原則)

- **部品は履歴を持たない・保存しない** (§1.756 §3.3 の契約を保つ)。部品は「この行を消す」と返すだけで、
  消すのは各持ち主。持ち主はフォルダ (App の A/B) と検索 (`SearchInputHistory`) の 2 つだけで、
  6 つの描画箇所はこの 2 つの関数を呼ぶ。新しい状態・保留中の削除・取り消し用の控えは作らない。
- **一覧は毎 pass 持ち主から読み直す** (今の設計どおり、snapshot を持たない)。消した次の pass に 1 行減って描かれる。
  開いている間に中身が変わる要因は「記録」と「この削除」だけで、記録は確定・離脱 (どちらも一覧を閉じる) で起きる。
  したがって「開いたまま別の理由で一覧が変わる」組み合わせは今と変わらない。
- **消す対象は番号ではなく値で決める**。部品は描いた一覧の番号を返し、呼び出し側は**同じ pass に自分が渡した一覧から
  その場で値 (検索語・パス) に読み替えて**、持ち主から値で消す。フォルダは現在地を除いた一覧を渡しているので、
  保存されている一覧の番号とずれる。値で消せば、このずれと、同じ値を 2 回消そうとした場合の両方を扱わずに済む
  (同じ値の 2 回目は何もしない)。
- **選択・確定・入力を消す (×)・行を消す は同じ pass で 1 つだけ**。Enter で選ぶと一覧は描く前に閉じるので、
  同じ pass に行の × は押せない。行の × と入力欄の × は別の widget で、同じ押下を両方が取ることはない。
  Shift+Delete と Enter の同時は §3.2 のとおり消すほうに決める。
- egui の discard による同じ入力の再 pass: egui は 2 回目の pass に入力イベントを渡さない
  (`vendor/egui/src/context.rs` の `run_dyn` が `new_input.take()` でイベントを移す) ので、同じクリックで
  2 回消すことは起きない。値で消すのでもし起きても別の行は消えない。§7 で再 pass のテストを置く。
- **モーダルにする・閉じて作り直す** は不要と判断した。削除は 1 回の押下で終わる同期の操作で、途中状態が無い。
- **まれな失敗は割り切り**: 保存の失敗はログ (件数・種類だけ) と警告トーストで終え、再試行・取り消し・控えは作らない。
  メモリ上の一覧からは消えたままにする (次の保存で書かれる)。強制終了で保存前の削除が失われても、
  また消せばよい (利用者のデータは失われない。履歴は作り直せる記録)。
- 環境設定を開いている間: 検索欄は使えない (`pinned_search_availability` が Err) ので▼も開かない。
  フォルダバーで消した場合も、環境設定の OK は履歴を live 値から引き継ぐ
  (`Settings::overwrite_non_preferences_from` が `recent_folders`・`quick_folder_recent_folders`・`search_input_history`
  を live から取る) ので巻き戻らない。環境設定の「入力履歴: N 件」は毎 frame live から数え直している
  (`show_preferences_dialog`) ので、追加の同期は要らない。

## 5. 部品と持ち主の変更の形

### 5.1 部品 `src/ui_history_field.rs`

- `HistoryFieldOutput` に `deleted: Option<usize>` を足す (渡された `entries` の番号)。`picked` と同じ pass に
  両方 `Some` にならない。`deleted` が `Some` の pass では `submit_requested` も false。
- `show_button` の戻り値を `Option<usize>` から、`picked` と `deleted` を持つ小さな struct に変える
  (呼び出し側はフォルダバー 1 か所と fixture 2 か所)。
- 削除できるかの option は足さない。▼を出す欄 (`visible`) では常に × を出す。全部の欄を同じ UI にする利用者の決定に合わせ、
  欄ごとに出し忘れる余地を作らない。呼び出し側が `deleted` を処理し忘れる余地は §7 の各欄のテストで塞ぐ。
- 選択位置 (`HistoryPopupState::highlight`、`show_button` では `HistoryButtonState::highlight`) は部品が持っているので、
  §3.2 の選択位置の規則は部品が行う。
- `show_button` のメニューは今 `PopupCloseBehavior::CloseOnClick` (egui の menu の既定。中をクリックしても閉じる)。
  × で閉じないよう、**この履歴メニューだけ** `CloseOnClickOutside` にする。行のクリックは今も自分で `ui.close()` を
  呼んでいるので、選べば閉じる動きは変わらない。メニューの中の空白や「履歴はありません」のクリックでは閉じなくなる
  (入力欄側の一覧と同じ動き。§1.756 の「空白・スクロールバーで離脱しない」とそろう)。他の階層メニューは変えない。
- 入力欄側の一覧 (`Area`) は今の閉じる条件 (外側の押下・編集・フォーカス喪失) のままで、× は一覧の中なので閉じない。
  × の押下も「一覧の layer の上」なので、今の `surrender_focus_on = Never` の判定で入力欄のフォーカスを保つ。

### 5.2 呼び出し側

各描画箇所で、`deleted` の番号を**自分が渡した一覧からその場で値に読み替え**、持ち主の関数を呼ぶ。

| 描画箇所 | 読み替え | 呼ぶもの |
| --- | --- | --- |
| フォルダバー 2 経路 | `history_paths[index]` | `App::remove_recent_folder_entry(path)` (新規) |
| 検索の一時バー 4 欄 | `search_input_history.entries(kind)[index]` | `App::remove_search_input_history_entry(kind, text)` (新規) |
| 常設の検索欄 | 同上。`PinnedSearchAction::DeleteHistory(kind, String)` を足して App へ返す | 同上 |

Everything の一時バーは `draw_everything_controls` が `EverythingControls` を返す形なので、そこに消す値を足す。

### 5.3 持ち主の関数 (新規 2 つ)

- `SearchInputHistory::remove(kind, text) -> bool`: その種類の一覧から完全一致の値を除く (一覧は重複が無い)。
- `App::remove_search_input_history_entry(kind, text)`: `remove` が true のときだけ `settings.save_checked()`。
  失敗したら `execute_clear_search_input_history` と同じく、ログと警告トースト「検索欄の入力履歴の削除を保存できませんでした」。
- `App::remove_recent_folder_entry(path)`: `main_folder_history_available()` が false なら何もしない。
  `recent_folder_entries()` と同じ持ち主 (表示中のスロット、無ければ `App::recent_folders`) から `path_eq` で除き、
  除いたときだけ `sync_quick_folder_settings()` → `settings.save_checked()`。失敗時はログと警告トースト。
  既存の `forget_recent_folder` (変換キャッシュの ZIP を除く内部用) は `sync_quick_folder_settings()` を呼ばない。
  新しい関数はそれを流用せず、同期と保存までを 1 か所で行う。
- 保存は UI スレッドの同期書き込みになる。既存の全件クリア (`execute_clear_recent_folders`・
  `execute_clear_search_input_history`) と同じ経路で、利用者の操作 1 回につき 1 回だけ呼ぶ
  (ui-responsiveness.md の「`settings.save()` は毎 frame ではなく、設定が変わる操作時だけ」)。毎 frame の経路には入れない。

## 6. UI の細部

- **形**: 行は今の `Button::selectable` のまま。行の末尾に × の分の atom (`Atom::custom`、幅 `SUFFIX_WIDTH` = 22pt、
  高さは行の高さ) を予約し、描いた後に `response.rect(<atom id>)` の位置へ枠なしの × ボタンを**行より後に**足す
  (入力欄の × と▼と同じ方法。後に足した widget がヒットテストで手前になる)。文字は × の手前で省略する。
  行の高さ・一覧の幅 (フォルダは `(content_rect.width * 0.72).clamp(560, 1100)`、検索は入力欄の幅以上) は変えない。
- **× は常に表示する** (hover した行だけでなく)。X と同じで、どこを押せば消えるかがすぐ分かり、タッチでも使える。
  普段は弱い文字色、× の上に乗ったら入力欄の × と同じ hover の背景 (`suffix_button_background`) と通常の文字色。
- **当たり判定**: × の矩形 (22pt × 行の高さ) の中の押下と離しは × だけのもので、行の選択にならない。それ以外は行。
  押下と離しが × と行にまたがったら、どちらのクリックにもならない (egui の click の規則のまま)。
- **強調表示**: ポインタが × の上にあるときも、その行の hover の強調を保つ (行の矩形にポインタがあるかで判定。
  後に足した × が hover を取るので、行の `hovered()` だけでは消えてしまう)。キーボードで選んだ行の強調は今のまま。
- **スクロール**: 消しても今のスクロール位置を保つ (ScrollArea が内容の縮みに合わせて自動で詰める)。
  `scroll_to_me` は今どおりキーボードで選択を動かしたときだけ。Shift+Delete の後は選択した行が見えるよう `scroll_to_me` する。
- **一覧の高さ**: 1 行減ると Area / メニューの高さが変わる。今の再描画要求 (`layout_menu_contents` の request_repaint、
  Area の sizing) で次の frame に縮む。消した pass に `request_repaint` する。
- **グリフ**: `×` (U+00D7)。入力欄の「入力を消す」と同じ字で、`scripts/check_ui_glyphs.py` の許可済み。
- **読み上げ・tooltip**: × の `WidgetInfo` は「履歴から削除」。tooltip は「履歴から削除 (Shift+Delete)」(キーを付けない
  なら「履歴から削除」)。行の tooltip (全文) は今のまま。
- **IME とフォーカス**: × は入力欄の外 (一覧の中) なので、押しても入力欄のフォーカス・カーソル・下書きは変えない。
  ポインタ操作は今の `surrender_focus_on = Never` の判定に入るので、フォーカスを失わず、離脱の記録
  (`settle_search_input_departure`) にもならない。× は `ime_composition_unfinished` の間は無効
  (入力欄の × と同じ規則。編集で一覧は閉じるので実際にはほぼ起きない)。
  階層表示中のメニューでは、↓↑で行へ移したキーボードフォーカスを、消した後は新しい選択行へ移す。
- **色**: `os_theme` の popup の配色 (今の行と同じ) を使い、固定色を足さない。

## 7. テスト計画

部品 (handler-level、egui_kittest。`src/ui_history_field.rs` の tests と `breadcrumb_button_tests`):

- × のクリックで `deleted` が返り、`picked`・`submit_requested` は返らず、一覧は開いたまま、入力欄のフォーカスが残る。
  押下と離しを別の pass に分けても同じ。
- × と行にまたがる押下・離しでは、何も選ばず何も消さない。行の × 以外の部分のクリックは今どおり選ぶ。
- 同じ入力の再 pass (discard) で 2 回 `deleted` が返らない。
- Shift+Delete: 選択中の行で `deleted`、選択なし・IME 変換中・修飾なし Delete では返らない。Shift+Delete の
  `Key`・`Event::Cut`・native key edge が消費され、入力欄の文字が切り取られない。Enter と同じ束なら消すほうだけ。
- 消した後の選択位置 (途中・末尾・最後の 1 件・選択より上をマウスで消す)。0 件で「履歴はありません」。
- `show_button` のメニュー: × で閉じない、行のクリックでは今どおり閉じる、外のクリックで閉じる、Esc で閉じる。
- × の上の hover で行の強調が残る。

各欄の状態遷移 (App テスト。`src/app/pinned_search/history_tests.rs`、`src/app/tests/address_breadcrumb_tests.rs` 付近):

- 6 つの描画箇所それぞれで、× を押すとその持ち主の一覧から**その値だけ**が消え、settings.db に保存され、
  再読み込みしても戻らない。検索は一時バーと常設欄で同じ種類の一覧が共有されること。他の種類は変わらない。
- フォルダ: 現在地を除いた一覧の n 番目を消したとき、保存されている一覧で正しいパスが消える (番号ずれの検査)。
  表示中が B なら A は変わらない。A の最後の 1 件まで消して再起動しても、旧形式 `recent_folders` から生き返らない。
  戻る/進む・お気に入り・A/B の場所は変わらない。detached の投影中は何もしない。消した後にまた開くと先頭に入る。
- 削除が検索の確定・離脱の記録を起こさない (`settle_search_input_departure` が記録しない)。
- **漏れの検査**: keymap で `GridDelete` を Shift+Delete に割り当てたテスト用 keymap で、一覧を開いて Shift+Delete を
  押しても `GridDelete` が発火しない (検索欄・フォルダの入力欄・階層表示のメニューの 3 通り)。
- 保存失敗の割り切り: 保存が失敗する状態で、警告が出て、メモリ上は消えたままであること (ログに値が出ないこと)。

UI スナップショット ([ui-snapshot-policy.md](ui-snapshot-policy.md)):

- 更新が要る: `search_history_popup_light` / `_dark` (開いた一覧に × が入る)。`toolbar_pinned_search_history_light`
  (560×100 の閉じた欄) は変わらない見込みで、変われば理由を確かめる。
- 新規: 階層表示のメニューを開いた状態 (light / dark) と、× の上に hover した状態 (行の強調が残ること)。
  今は階層表示の履歴は閉じた状態の画像しか無い。
- `UPDATE_SNAPSHOTS=1` で更新し、PNG を目視する。`python scripts/check_ui_glyphs.py`。

実行の範囲: 本書の変更は共有の土台 (App の状態・非同期・複数ウィンドウ・vendor・テストの共通基盤) に当たらないので、
ブランチでは上の関連テストだけを流す (CLAUDE.md のテストの段階分け)。

## 8. 公開文書・設計文書の更新

- `htdocs/mimageviewer/manual/grid.html` の `#folder-address`: ▼の一覧の段落に「各行の右の × で、その場所だけを
  一覧から消せます (確認なし。フォルダやお気に入りは変わりません。また開くと一覧に戻ります)。キーでは選択中の行を
  Shift+Delete で消せます。」の趣旨を足す。A/B の一覧は別々であることも 1 句添える。
- `htdocs/mimageviewer/manual/search.html` の `#search-input-history`: 同じ趣旨 (その語だけ消える・種類ごと・
  常設欄と一時バーで共有・その場で保存)。
- `htdocs/mimageviewer/manual/shortcuts.html` の「検索欄・アドレス欄の履歴」の表に Shift+Delete の行。
- `htdocs/mimageviewer/privacy.html` と `index.html`: 保存する中身・通信は変わらないので文面の変更は不要。
  確かめた上で変えない (「〜だけ」の記述が偽にならないことの確認)。
- `docs/keymap-spec.md` の固定入力の表 (§1.756 の行): Shift+Delete と、固定にする理由・Cut との関係を足す。
- `docs/search-input-history-plan.md` §1 の「1 件ずつの削除は付けない」を改め、本書へ参照を張る。
- `docs/README.md` の索引に本書を足す。
- 更新履歴はリリース作業 (Phase 0) で書く。

## 9. 規模の見積もりと、採らなかった案

規模 (実装担当 1 人、Codex で 1〜2 往復の見込み):

- 部品: × の描画・当たり判定・選択位置・`deleted`・`show_button` の戻り値と閉じ方。100〜200 行。
- Shift+Delete の claim (Shift 付きの押下と `Event::Cut` と native edge)。30〜60 行。
- 持ち主の関数 2 つと 6 か所の呼び出し・`PinnedSearchAction`・`EverythingControls`。80〜150 行。
- テスト 400〜700 行、スナップショット 4〜6 枚、文書 6 ファイル。
- Shift+Delete を付けない場合は claim とその漏れ検査が無くなり、2〜3 割小さくなる。

採らなかった案:

| 案 | 採らなかった理由 |
| --- | --- |
| 行の右クリックメニューに「削除」 | 利用者は × を選んだ。右クリックは見つけにくく、タッチで使いにくい |
| hover した行だけに × を出す | X の一覧は常に出している。タッチでは hover が無い。行ごとに幅が変わらないよう、どうせ幅は予約する |
| 消す前に確認を出す | 全件クリアも確認なし。1 件の削除は影響が小さく、また開けば戻る |
| 消した値の除外リスト (二度と記録しない) | 一時的な場所を一覧から除く目的に対して過剰。続けて使う場所はお気に入りが担う |
| A/B の両方から消す | 一覧はスロットごとに分けて持つ設計。見えていない側が変わると驚く (§10 で確かめる) |
| 部品に削除・保存の処理を持たせる (callback で持ち主を渡す) | 部品は履歴を知らない契約 (§1.756 §3.3)。持ち主が 2 つあり、保存と失敗の扱いは持ち主ごとに違う |
| 消す対象を番号のまま持ち主へ渡す | フォルダは現在地を除いた一覧を渡すので番号がずれる。値で消せば同じ値の 2 回目も無害 |
| 履歴の編集 (パスを書き換える)・固定 | バックログの検討項目だったが、利用者の案は × の削除。固定はお気に入りが担う。要望があれば別項目 |
| 修飾なし Delete で行を消す | 入力欄では文字の削除。階層表示のメニューだけ Delete にすると欄で違う動きになる |
| 消した後に元に戻す (Undo・トーストの「元に戻す」) | 状態と経路が増える。また開けば戻る記録なので割り切る |

保存形式は変えない (どちらの一覧も今の形のまま値が 1 つ減るだけ)。移行は要らない。

## 10. 利用者に確かめる点

1. **キーボードで消すキーを付けるか** (推奨: 付ける)
   - A. 付ける: 一覧で選んだ行を Shift+Delete で消す。固定のキー (操作カスタマイズの対象外)。ブラウザの候補を消す操作と同じ。
   - B. 付けない: × (マウス・タッチ) だけ。実装は 2〜3 割小さい。
2. **フォルダの一覧で、A と B のどちらから消すか** (推奨: A)
   - A. 今表示している側 (A か B) の一覧からだけ消す。もう片方は変えない。
   - B. A と B の両方から、その場所を消す。

ほかの点 (確認なしですぐ消す・一覧を閉じない・また開けば入る・× を常に表示・保存しない設定では × が出ない・
Remote/AI 連携は影響なし) は、利用者の案と既存の規則から決めた。違う考えがあれば知らせてほしい。
