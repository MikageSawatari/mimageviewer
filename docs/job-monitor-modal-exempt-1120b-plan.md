# §1.1120 の続き: 進み具合の窓を、モデルの確認などの幕の上に出して操作できるようにする (設計)

- 状態: 設計 第 3 版 (2026-12-18、設計担当 ClaudeCode Opus 5.5)。§1.1120 本体は master 8e5660177 に入っている。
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

## 4. 仕組み

### 4.1 幕の側 (1 か所): `ModalWindow::show_backdrop`

- 幕が「進み具合の窓を上に通す幕」であることを、その pass の `ctx.data` に記録する (幕の LayerId)。
- 対象は `ModalWindow` の幕だけ (環境設定の上の VLM・タグ付け・ユーザーモデル・AI 連携の登録確認)。
  `egui::Modal` を直接使う確認 (設定の書き出し/取り込み・操作スクリプト・フォルダの背景色・フォルダを対象にする確認・
  コレクションなど) やリモートの操作権の幕・処理全体を止める幕は今のまま止める (独立レビュー r2 P2-2)。
  これらを通すかは、1 つずつ条件を確かめてから ModalWindow へ移す (別件)。

### 4.2 進み具合の窓の側: `JobMonitorWindow` (modal_backdrop.rs、仮名)

- 描く前に `ctx.memory(|m| m.top_modal_layer())` (前 pass の最上位の modal) を見る。それが 4.1 で記録された幕なら、
  Window を Order::Foreground にし、`set_sublayer_below_siblings(backdrop, monitor)` (下の 4.3) で幕のすぐ上・
  確認の Window の下に置く。そうでなければ今までどおり Order::Middle。
- 幕の上にいる間 (attached):
  - ボタンは `Sense::CLICK` (focus を取らない) にする。Tab・Enter・Space で「中止」「閉じる」が動かない。
    attached になった pass に、focus がこの窓の widget にあれば手放す。
  - × (タイトルバーの閉じる) も focus を取らないことを確かめる (取るなら × を使わず「閉じる」だけにする)。
  - Escape は今のまま (`common_modal_dialog_open` で止まる。transcript には Escape の処理が無い)。
- 幕が消えると次の pass から Order::Middle に戻る。LayerId が変わるので、egui はその窓を Middle の最前面に出す。
- 1 pass の遅れ: 確認が開いた最初の pass は前 pass の modal を見るので Middle のまま (幕の下)。次の pass から上に出る。
  確認が閉じた次の 1 pass は Foreground に残る (親の幕が無いので sublayer の並べ替えは何もしない)。どちらも入力の
  所有者は変わらない (最初の pass は止まる側、最後の pass は操作できる側)。

### 4.3 egui (vendor) の小さい修正 — `PATCHES.md` に記録する

`Areas::end_pass` は sublayer を「前の相対順」で親の直後に並べる。進み具合の窓を確認の Window より必ず下にするため、
`Memory::set_sublayer_below_siblings(parent, child)` (名前は実装担当が決める) を足し、その pass にこれで登録した子を
同じ親のほかの子より前に並べる。それ以外の並べ替えは変えない。

## 5. 変わること・変わらないこと

- 変わる: 環境設定の上で VLM・タグ付けのモデルの確認、ユーザーモデル、AI 連携の登録確認が開いている間も、
  進み具合の窓が幕の上 (確認の下) に明るく出て、「閉じる」「中止」・移動をマウスでできる。
- 変わらない: 確認の間、メインの窓・環境設定・ほかの modeless の窓は止まる。確認の Enter/Escape・Tab の範囲は
  変わらない。`egui::Modal` の確認の下では進み具合の窓は止まったまま。

## 6. テスト (handler-level)

1. vendor: `set_sublayer_below_siblings` の子が、同じ親の通常の子より下に並ぶ (前の順・前面化の要求・新しい層の
   すべての組み合わせ)。ほかの sublayer の並びは変わらない。
2. mIV (本番の描画順、tagger の確認は auto tag の進み具合より先、VLM は後): 環境設定 + 本物の
   `show_caption_job_progress` / `show_auto_tag_job_progress` / `show_transcript_job_progress` + VLM・タグ付けの確認で、
   生の PointerButton の押下と解放で「中止」が押せ、job が Stopping になる。環境設定のボタン・× は押せないまま。
   確認のボタンは押せる。
3. 層の順: 進み具合の窓が幕より上・確認の Window より下。進み具合の窓を押したあとも確認が上。確認と進み具合の窓が
   重なった所のクリックは確認へ行く。
4. focus: attached の間、Tab・Shift+Tab で進み具合の窓へ focus が移らない。attached 前に「中止」に focus があった
   場合も、attached の後の Enter/Space で中止しない。AccessKit の Click は通る。
5. `egui::Modal` の確認 (例: フォルダの背景色の確認) の下では、進み具合の窓は今までどおり押せない。
6. 開閉: 確認を閉じた後、進み具合の窓が Middle に戻り、環境設定と通常どおり重なる。確認の最初の pass・最後の pass。
7. 既存の §1.1120 のテストはそのまま通る。

## 7. まれな失敗

永続データに触れない。まれな失敗は既定の割り切り方針による (該当なし)。
