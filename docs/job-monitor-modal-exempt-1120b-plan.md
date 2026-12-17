# §1.1120 の続き: 進み具合の窓を、モデルの確認などの幕の上に出して操作できるようにする (設計)

- 状態: 設計 第 4 版 (2026-12-18、設計担当 ClaudeCode Opus 5.5)。§1.1120 本体は master 8e5660177 に入っている。
- 利用者の言葉 (統括経由、2026-12-18): 「3つが同時に開くケースはレアだとおもうので、一旦masterに取り込むで問題ないですが、このあとこの問題は改善できないでしょうか？ボタンがあるのに押せないのは困るので、修正はしたいです。」

## 1. 症状と原因

環境設定・進み具合の窓 (「AI 説明文を作成」・「AI でタグを付ける」・「文字起こしを作成」) ・VLM / タグ付けの
モデルの確認が同時に開いている間、進み具合の窓の「中止」が押せない。

原因 (コード): 環境設定の上の VLM / タグ付けの確認は `modal_backdrop::ModalWindow` で、全画面の幕
(`egui::Modal`、Order::Foreground) の上に確認の Window を sublayer で載せる。egui は最上位の modal 層より下の層
すべての入力を止める (`vendor/egui/src/memory/mod.rs` の `is_above_modal_layer` / `allows_interaction`、
`hit_test.rs` の背面の除外)。進み具合の窓は Order::Middle の modeless Window なので、幕の下に入る。

## 2. 検討した案

1. 第 1 版「子が止めるのは親の窓だけ」(全画面の modal をやめる): 不採用。親と並んで開ける窓
   (設定の復元・AI 連携・操作カスタマイズ) どうしが状態でつながっていて (例: 取り込み中に登録確認を始めると、
   完了後の `open_preferences_page` が拒否される)、全画面の modal が消していた組み合わせが戻る。
   親の止め方の作り直しでリサイズ・AccessKit・キーの所有者も漏れる (独立レビュー r1)。
2. 第 2 版「幕に穴をあけ、進み具合の窓の場所だけ下へ通す」: 不採用。egui の widget の hit test は幕の widget に
   先に当たり、穴の入力は描画・hover・押下・解放のすべてで例外が要る。別の窓に隠れた進み具合の窓の「中止」を
   見えないまま押せる (独立レビュー r2)。
3. **第 3 版 (採用): 進み具合の窓を、幕と確認の Window の間の層に移す。** 見えている所だけが押せ、egui の通常の
   描画順と hit test がそのまま使える。統括の「どの窓がどの窓を止めるかを 1 か所で決める」は、ModalWindow の幕が
   「どの窓を自分の上に通すか」を決める 1 か所になる。
4. 不採用: 「中止」のボタンだけ通す案 (統括が避けるよう指示)。進み具合の窓を常に Foreground にする案
   (確認がない時も環境設定などの上に出てしまう)。

簡素化の検討: 確認と進み具合の窓の組み合わせは、環境設定を開いていないときは今でも出荷済み (VLM・タグ付けの確認は
環境設定の外では幕なしで、進み具合の窓が押せる)。この変更は、環境設定の上でも同じ組み合わせにそろえるだけで、
新しい組み合わせを作らない。

## 3. 進み具合の窓 (job monitor) の条件

1. modeless の Window で、App が持つ背景の job 1 つの進み具合を見せる。
2. job への操作は「閉じる」(表示を隠すだけ、job は続く) と「中止」だけ。窓の移動・中のスクロール・文字の選択は
   マウスでできてよい。
3. 中止は、ほかの操作の排他 (作成中は削除・モデルの取り込みや削除を受け付けない等) を早く解かない。
   中止しても、worker が終わるまで job は「作成中」のままで、終わったときの処理は自然な完了と同じ境界を通る
   (独立レビュー r2 で caption・auto tag・transcript を確認済み: `caption_job.rs:154-163,477-520`、
   `auto_tag_job.rs:891-985,629-635`、`transcript_job.rs:136-154,357-415`)。

該当: caption (`caption_job.rs`)、auto tag (`auto_tag_job.rs`)、transcript (`transcript_job.rs`)。

## 4. 仕組み (第 4 版、独立レビュー r3 の指摘を反映)

### 4.1 どの幕が進み具合の窓を上に通すか (1 か所): `modal_backdrop.rs`

- `App::job_monitor_lift(&self) -> Option<egui::LayerId>` がただ 1 か所の表。返すのは、App の状態で今開いている
  「進み具合の窓を上に通す幕」の LayerId。
  - VLM・タグ付けの確認: `preferences_model_backdrop(show_preferences, modal_open())` のとき、その幕。
  - ユーザーモデル: `user_upscale_modal_open()` のとき。AI 連携の登録確認: `agent_registration_dialog_open()` のとき。
  - 幕の ID は固定 (`vlm_model_dialog_backdrop` など) なので、ID を作る関数をこの表と `ModalWindow` の両方が使う。
  - 2 つ以上が同時に開いていたら、前 pass の `top_modal_layer()` がそのうちの 1 つならそれ、そうでなければ
    表の先頭の 1 つ。
- 判断は **App の状態** で決める (描画の順に左右されない。進み具合の窓は幕より先に描かれることがある、r3 P1-1)。
- **ほかの modal が開いていたら通さない** (r3 P1-2): vendor の修正 (4.3 の 2) で、前 pass に `set_modal_layer` を
  呼んだ層の集合を Memory に残し、その中に表の幕以外の層があれば `None`。`egui::Modal` を直接使う確認・リモートの
  操作権・処理全体の幕が 1 つでも開いていれば、今までどおり止める。
- 対象外のまま (今回は変えない): `egui::Modal` を直接使う確認 (設定の書き出し/取り込み・操作スクリプト・
  フォルダの背景色・フォルダを対象にする確認・コレクションなど)。

### 4.2 進み具合の窓の側: `JobMonitorWindow` (modal_backdrop.rs、仮名)

- `job_monitor_lift()` が `Some(backdrop)` の pass (attached):
  - Window を Order::Foreground にし、vendor の `set_sublayer_below_siblings(backdrop, monitor)` で幕のすぐ上・
    確認の Window の下に置く。
  - Window 全体をキーボード focus の対象から外す (vendor の修正 4.3 の 3)。× ・タイトルバー・本文のボタン・
    Label を含む。マウスのクリック・ドラッグと AccessKit の Click は通す。× と「閉じる」はそのまま (操作を減らさない)。
  - 文字の選択を止める (`selectable_labels = false`)。選択中の文字は層の切り替えで解除される (仕様)。
  - Escape は今のまま (`common_modal_dialog_open` で止まる。transcript には Escape の処理が無い)。
- `None` の pass: 今までどおり Order::Middle。sublayer も focus の除外も登録しない。
- 3 つの進み具合の窓は `fade_in(false)` にする (Order が変わると LayerId が変わり、egui が新しい窓として
  fade-in し直すため、r3 P2-2)。Order が変わった pass は egui がその窓を前面に出す。進み具合の窓が 2 つ以上あると、
  切り替えのたびに描く順 (caption → auto tag → transcript) で重なる (受け入れる)。
- 開く pass・閉じる pass (r3 P2-1): App の状態で決めるので、確認を開いた次の pass から attached、閉じた pass から
  Middle。確認の最初の pass は egui の modal が前 pass の値で効くため、どの窓も止まらない (egui の modal 共通の
  1 pass。今の §1.1120 と同じ)。閉じた pass は前 pass の modal が残り、Middle に戻った進み具合の窓は 1 pass 止まる
  (止まる側にずれるだけ)。

### 4.3 egui (vendor) の修正 — `PATCHES.md` に記録する

1. `Memory::set_sublayer_below_siblings(parent, child)`: `Areas::end_pass` の sublayer の並べ替えで、同じ親の子を
   「below で登録した子の群」「ほかの子の群」の 2 群に分け、各群の中は今の順序表の相対順を保って、親 → below 群 →
   ほかの群の順に並べる (安定な 2 群分割、r3 P3-1)。それ以外の並べ替えは変えない。
2. 前 pass に `set_modal_layer` を呼んだ層の集合 (今の pass の集合と前 pass の集合を持ち、`begin_pass` で入れ替える)。
   読む関数を 1 つ公開する。
3. 層をキーボード focus の対象から外す: `Memory::exclude_layer_from_focus(layer)` (その pass の登録)。
   その層の widget は `Context::create_widget` で FOCUSABLE を外し、focus を持っていれば手放し、focus 候補にも
   登録されない (`interested_in_focus`)。AccessKit の Focus も通らない。Click・Drag と AccessKit の Click は変えない。

## 5. 変わること・変わらないこと

- 変わる: 環境設定の上で VLM・タグ付けのモデルの確認、ユーザーモデル、AI 連携の登録確認が開いている間も、
  進み具合の窓が幕の上 (確認の下) に明るく出て、「閉じる」「中止」・移動をマウスでできる。
- 変わらない: 確認の間、メインの窓・環境設定・ほかの modeless の窓は止まる。確認の Enter/Escape・Tab の範囲は
  変わらない。`egui::Modal` の確認の下では進み具合の窓は止まったまま。

## 6. テスト (handler-level)

1. vendor: (1) below 群の子が同じ親のほかの子より下で、群の中の相対順が保たれる (前の順・前面化の要求・新しい層の
   組み合わせ)。ほかの sublayer の並びは変わらない。(2) 前 pass の modal の層の集合。(3) focus の除外: Tab・
   Shift+Tab・AccessKit の Focus で除外した層へ focus が移らない。除外の前から持っていた focus が手放される。
   Enter/Space の擬似クリックが起きない。クリック・ドラッグ・AccessKit の Click は通る。
2. mIV (本番の描画順、tagger の確認は auto tag の進み具合より先、VLM は 3 つの進み具合より後): 環境設定 + 本物の
   `show_caption_job_progress` / `show_auto_tag_job_progress` / `show_transcript_job_progress` + VLM・タグ付けの確認で、
   生の PointerButton の押下と解放で「中止」が押せ、job が Stopping になる。環境設定のボタン・× は押せないまま。
   確認のボタンは押せる。
3. 層の順: 進み具合の窓が幕より上・確認の Window より下。進み具合の窓を押したあとも確認が上。重なった所のクリックは
   確認へ行く。caption と auto tag を同時に出し、片方を前面にしてから確認を開閉する。
4. focus: attached の間、Tab で進み具合の窓 (× ・タイトルバー・ボタン) へ focus が移らない。attached 前に「中止」に
   focus があった場合も、attached の後の Enter/Space で中止しない。確認の Enter/Escape は効く。
5. ほかの modal: `ModalWindow` (A) の上に `egui::Modal` (B) を開くと進み具合の窓は止まる (A → A+B → A の遷移、
   AccessKit の Click も)。`egui::Modal` だけの確認の下でも止まったまま。
6. 開閉: 押下と解放の間に確認が開く・閉じる。確認を閉じた後、進み具合の窓が Middle に戻り、fade-in しない。
7. 既存の §1.1120 のテストはそのまま通る。

## 7. まれな失敗

永続データに触れない。まれな失敗は既定の割り切り方針による (該当なし)。
