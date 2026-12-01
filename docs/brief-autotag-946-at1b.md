# ブリーフ: §1.946 AI の自動タグ付け AT1b (画面と操作: 作成の入口・設定の画面・パネルの「AI のタグ」・外す/戻す/コピー/消す)

正本の設計は [auto-tagging-946-plan.md](auto-tagging-946-plan.md)。**§4.11・§4.11.1・§4.11.2 が §4.1〜§4.10 より優先する**。
AT1a (コミット `b7629a009` と、その独立レビューの対応) の API の上に作る。AT1a の申し送りは [autotag-946-at1a-handoff.md](autotag-946-at1a-handoff.md)。
食い違いを見つけたら、実装で埋めずに止めて報告すること。

## 前提 (必ず守ること)

- **アプリを起動しない。cargo のビルド・テスト・check を実行しない** (`cargo fmt` だけ可。ビルドとテストは設計担当が流す)。
- **git の commit・branch・reset・stash・checkout をしない**。作業ツリーに未コミットのまま残す。
- 着手前に読む: AT1a の指示書と申し送り、計画書の §4.4・§4.5・§4.11・§4.11.1・§4.11.2、[docs/coding-conventions.md](coding-conventions.md) (ダイアログ・IME・配色・UI スレッドの I/O)、
  [docs/ui-responsiveness.md](ui-responsiveness.md) §4、[docs/keymap-spec.md](keymap-spec.md) (新しいキー操作は足さない。メニューだけ)。
- CLAUDE.md の規則: UI スレッドで DB・ファイルを読まない (表示のキャッシュは worker で読む)、ダイアログは `default_pos()`・モーダル相当は
  `common_modal_dialog_open` へ登録、文字色は `ui.visuals()`、固定の文言に絵文字を使わない (`python scripts/check_ui_glyphs.py` が通る文字)。
  **まれな失敗は割り切り** (ログ + 通知)。再試行・多段の回復は作らない。
- 手のタグの仕組み (`item_tags`・`tag_item_state`・既存の `TagJobKind`・`meta_undo`・サイドカー) の挙動を変えない。

## AT1 の段の見直し (このブリーフで確定)

| 段 | 内容 |
| --- | --- |
| AT1a (済) | 表・読み取りの層・辞書・設定の値・追加モデル・推論・作成ジョブ (画面なし) |
| **AT1b (今回)** | 作成の入口・進捗の小窓・追加モデルと設定の画面・パネルの「AI のタグ」の行・外す/戻す・手のタグとしてコピー・範囲の消去・表示の設定の変更の経路 |
| AT1c | タグビュー・入力補完の「AI」の項目、MCP と「AI に見せる範囲」、メタ情報の書き出し v15 |
| AT1d | 一覧ごとの自動の表、内容の区分のボタン、自動のタグでの絞り込み、facet・色の候補の共通の判定、SmartFolder の「保存されない条件」 |
| AT1e (設計担当) | マニュアル・製品ページ・privacy の更新、既定の辞書の差し替え、`tagger-model-v1` の公開 |

## 作るもの

### 1. 作成の入口と進捗 (AI 説明文と同じ形)

- メニュー: `context_menu_model.rs` の AI 説明文の項目 (`MenuCommand::CreateAiCaptions` / `DeleteAiCaptions`、`caption_creation_node`・`caption_deletion_node`) と同じ並び・
  同じ表示条件 (Grid の面) で、**「AI でタグを付ける」** と **「AI が付けたタグを消す」** を足す。ツールメニュー (`MenuCommandId::ToolsCreateAiCaptions`、`ui_tools_menu.rs`) にも
  「AI でタグを付ける」を足す。キーの割り当ては足さない (keymap には項目を足すが既定のキーは無し。`docs/keymap.ini.default` も揃える)。
- 無効の理由は `caption_creation_disabled_reason` と同じ順で判定する関数を作る (リモートの所有・消去中・Stopping・対象なし)。
- 押したら AT1a の `request_auto_tags` を呼ぶ。追加モデルが無ければ、AI 説明文の `request_vlm_caption_setup_targets` (`ui_dialogs/vlm_addon.rs`) と同じ形の取得の確認を出し、
  取得の完了で AT1a の `auto_tag_model_ready` を呼ぶ。
- **対象の所有者は `AutoTagActivity` の 1 つだけ** (独立レビュー 15 回目 P2-4)。取得の確認を取り消したとき・ダウンロードを中止したとき・取得に失敗したときは、
  その `PreparingModel` を終わらせる (Finished。失敗はログと通知)。VLM の前例は取り消しでモデルの窓を更新するだけなので、そのまま写さないこと。
  環境設定の画面からモデルを取得しただけでは作成を始めない (`PreparingModel` が無いときの取得の完了は何も始めない)。
- 進捗の小窓は `show_caption_job_progress` と同じ作り (モードレス、件数、中止のボタン、Escape の扱い) で別の窓として作る。AI 説明文と同時に動いてよい。

### 2. 追加モデルと設定の画面

- 環境設定の「拡張と診断」に **「AI タグ付け」** のページを足す (`PreferencesPage` に追加。AI 説明文のページ `page_ai_caption` と `vlm_addon::draw_preferences` の形)。
  - モデルの管理: `ui_dialogs/model_addon.rs` の共通の部品 (`draw_actions`・`draw_progress`) で取得・削除・フォルダを開く。削除の確認は深度の追加モデル (`depth_addon.rs`) と同じ。
  - しきい値 3 つ (general・キャラクター・作品名、0.2〜0.95)、上限 3 つ、名前の表示 (日本語名 / 英語 / 両方)、「辞書を読み直す」のボタン、上書きの辞書のフォルダを開くボタン。
  - 項目ごとに `anchored(..)` の anchor を付け、`ui_dialogs/preferences/search_index.rs` に検索の項目を足す。
- `settings_transfer.rs`: AT1a で除外した 7 項目を、`@prefs(…, "anchor", …)` 付きで書き出しの対象に戻す (`stage1.rs` の件数の検査を合わせて直す)。
- About のライセンスの表示 (`ui_dialogs/about.rs`) に haruka-tagger (Apache 2.0) と土台の MIT を足す。

### 3. 表示の設定の変更の経路 (§4.11.1)

- しきい値・上限・名前の表示・辞書の読み直しは、どれも AT1a の `AutoTagDisplaySettings` の版を進める 1 つの関数を通す。版が進んだら:
  パネルの表示のキャッシュ (下の 4) を全部失効、タグの付与のダイアログの候補のキャッシュ (`invalidate_tag_apply_suggestions`) を失効、
  実行済みのタグビューは閉じる (自動では検索し直さない。計画書 §4.2 の理由)。一覧の作り直しは AT1d でこの経路に足す。
- 辞書の読み直しは worker で行い、結果を受け取ったときに版を進める。壊れた上書きの辞書は通知を出して既定だけで続ける (AT1a の振る舞い)。

### 4. パネルの「AI のタグ」の行 (§4.5・§4.11)

- `ui_metadata_panel.rs` の手のタグの行 (`draw_tag_panel` の呼び出しの直後) に **「AI のタグ」** の行を足す。区切り線の「後に続く区画がある」の判定の並びにも足す。
- 表示用のキャッシュは `CaptionDisplayCache` (`caption_display_cache.rs`) と同じ形の worker の読み取り + 世代での失効で作る (例 `AutoTagDisplayCache`)。読むのは AT1a の
  `read_item` (版の合った `AutoTagReadContext`)。
- **本は本そのもののキーで読む** (AT1a は本の結果を `target.path()` = 本のキーに保存している。独立レビュー 15 回目 P2-2)。表紙は鮮度の比較にだけ使い、
  worker で表紙を解決して、保存した署名・`cover_ref`・回転と比べる (違えば「古い」)。
- **失効の入口** (独立レビュー 15 回目 P2-3): 全消去は `caption_display.clear()` が呼ばれる箇所と同じ所で行う。加えて、
  非破壊回転の変更 (キーごとの失効。`app.rs` の回転のキーの失効、`caption_display.invalidate_rotation_keys` と同じ所) と、
  自動の 3 表を変える STORES の操作の完了 (`StoreMutationEffects` に自動の 3 表の表示キャッシュの指定を足してつなぐ) と、AT1a の `AutoTagEvent::Changed`・
  下の 5 の完了と、表示の設定の版の変更をつなぐ。読み取りの最中に回転・設定・自動の行が変わったら、その結果は採らない (世代で捨てる)。
- 中身:
  - チップ: しきい値と上限を通った語を区分ごと (キャラクター・作品名・一般) に並べる。名前は設定に従う (両方のときは日本語名を出し、ツールチップに英語の語)。
    日本語名が空の語は英語の語を出す。チップには「AI」の小さな印を付け、手のタグのチップと見分けられる配色にする (`ui.visuals()` の値で)。
  - 各チップの右クリック: 「手のタグとしてコピー」「この AI のタグを外す」「このタグで探す」(探すは手のタグの「このタグで探す」と同じ動き。タグビューが AI のタグを探せるのは AT1c なので、
    AT1b では英語の語で手のタグを探す既存の動きに任せず、**項目を出さない** (AT1c で足す))。
  - 行の右クリック (または行の小さなボタン): 「すべて手のタグとしてコピー」。
  - 内容の区分の 1 行: 「内容の区分: やや注意」のように、4 つのうち最も高い区分を出す (ツールチップで 4 つの確からしさ)。
  - 「外した AI のタグ (n)」の折りたたみ: 中で各語に「戻す」。
  - 作成時の署名が今と違うときは「古い」と出す (AI 説明文の古い表示と同じ考え方)。

### 5. 外す・戻す・手のタグとしてコピー・範囲の消去 (§4.4・§4.11・§4.11.1・§4.11.2)

- 4 つとも `tag_write_worker` の待ち行列に入れて順に実行する (改名の移行はこの書き手が空になるのを待つ)。
- **コピーは、要求の時点で手のタグの書き込みの既存の受付の処理を通す** (`tag_ops.rs` の受付、独立レビュー 15 回目 P2-1)。本への追加の Undo の記録の失効と、
  保留中のタグの Undo の登録も既存の手のタグの追加と同じに行う。worker の完了の後で通常の追加の要求を出し直す形にはしない。
- **結果の型を分ける** (独立レビュー 15 回目 P2-5): 今の完了の処理 (`tag_ops.rs` の poll) は成功した `NoOp` でも手の `tags_cache` を更新し、条件によってサイドカーへ写す。
  「手のタグの結果」(コピー) と「自動だけの結果」(外す・戻す・範囲の消去) を型で分け、自動だけの結果は手のキャッシュ・サイドカーへの写し・Undo・完了の集計へ流さず、
  変わったキーの一覧と、範囲の消去の終わり (`AutoTagActivity::Removing` の終端) だけを通知する。コピーは今の手のタグの結果として扱う。
- `TagJobKind` に足す:
  - `HideAuto { tag }`: `auto_tag_hidden` に入れる。`RestoreAuto { tag }`: 消す。
  - `CopyAutoToManual { tags: Vec<(String /*英語の語*/, String /*要求時の表示の名前*/)> }`: 実行時に、その項目に自動の行がまだあり、外されていない語だけを、
    表示の名前で既存の `Delta` の追加の処理へ渡す (手のタグの Undo に今どおり積まれる)。
  - `RemoveAutoRange { keys }`: 範囲の項目の `auto_item_tags`・`auto_tag_items`・`auto_tag_hidden` を消す (手のタグは残る。Undo に積まない)。
  - 外す・戻すは**タグの Undo に積まない** (パネルの「外した AI のタグ」から戻す。§4.11.2)。
  - 結果は「この項目の自動のタグが変わった」として、パネルのキャッシュの失効と、AT1d が足す一覧の読み直しの要求の口 (`on_auto_tags_changed`) へ流す。
  - 世代: 自動の層だけを変える仕事 (外す・戻す・範囲の消去) は手のタグの世代 `TAG_WRITES` を進めず、自動の層の世代 (AT1a のレビュー対応で足した `AUTO_TAG_WRITES` 相当) を進める。
    コピーは手のタグを変えるので `TAG_WRITES` も進む (手のタグの既存の経路のまま)。
- 範囲の消去の流れは AI 説明文の削除 (`ui_dialogs/caption_delete.rs` の Counting → Confirm → Deleting) と同じ: worker で件数を数え (`auto_tag_items` に行がある項目。
  タグが 0 語で区分だけの項目も数える)、確認の文は「AI が付けたタグと内容の区分を消す」、**Enter では確定しない** (`clicked_by(egui::PointerButton::Primary)` の前例)。
  件数 0 ならダイアログを出さず案内だけ。状態は AT1a の `AutoTagActivity::Removing` を使う (作成ジョブ・メタ情報の取り込みと排他)。
  モーダル相当なので `common_modal_dialog_open` (`modal_dialog_block_reason`) に登録する。
- 対象の選び方は作成と同じ (選んだ項目、背景なら今のフォルダの直下)。

## テスト

- メニューの項目の表示と無効の理由、keymap の項目 (既定のキー無し)。
- 設定の画面: 「編集→OK→効果 (版が進む・キャッシュが失効する)」の通しのテスト。7 項目の書き出し・取り込み (`stage1` の件数の検査の更新を含む)。
- パネル: 表示用のキャッシュの読み取り・失効・世代、本は本のキーで読み表紙で鮮度を比べること、回転の変更・STORES の操作・設定の変更での失効と、
  読み取り中に変わったときに古い結果を採らないこと、名前の表示の 3 通り、古い表示。
- モデルの取得の取り消し・中止・失敗で `PreparingModel` が終わること、設定の画面からの取得では作成が始まらないこと。
- コピーが受付の処理を通ること (本への追加 → コピー → Undo の順で、コピーの Undo が先に取り消されること)。自動だけの結果が手の `tags_cache` を変えないこと。UI のスナップショット (`tests/ui_snapshot.rs`) に「AI のタグ」の行を 1 つ足す
  (配色の確認用。更新の手順は [ui-snapshot-policy.md](ui-snapshot-policy.md))。
- `tag_write_worker`: 4 つの仕事の実行、FIFO の順序 (コピー → 消去の順に入れたらコピーが先に効く・消去 → コピーなら何も写らない)、外した語はコピーされない、
  外す・戻すが Undo に積まれない、コピーは Undo に積まれる。改名の移行の待ちにこの 4 つが入ること。
- 範囲の消去: 件数 (区分だけの項目を含む)、Enter で確定しない、作成ジョブ・取り込みとの排他。
- 走らせるテストの filter を報告に書く。

## 報告してほしいこと

- 変えたファイルと、上の 1〜5 の実装箇所。設計と違う判断と理由 (無ければ「無し」)。止めた所。
- 足したテストと、流してほしい filter。UI スナップショットを足した場合はその名前 (設計担当が PNG を作って目で確かめる)。
- 受けていない独立レビューを文書に書かない。
