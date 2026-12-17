# §1.1120 の続き: 子ダイアログが止めるのは自分の親の窓だけにする (設計)

- 状態: 設計 (2026-12-18、設計担当 ClaudeCode Opus 5.5)。§1.1120 本体は master 8e5660177 に入っている。
- 利用者の言葉 (統括経由、2026-12-18): 「3つが同時に開くケースはレアだとおもうので、一旦masterに取り込むで問題ないですが、このあとこの問題は改善できないでしょうか？ボタンがあるのに押せないのは困るので、修正はしたいです。」

## 1. 症状と原因

環境設定・進み具合の窓 (「AI 説明文を作成」`caption_job_progress`、「AI でタグを付ける」の進捗) ・
AI 説明文 / 自動タグ付けのモデルの確認が同時に開いている間、進み具合の窓の「中止」が押せない。

原因 (コード): §1.1120 で、環境設定の子は全画面の `egui::Modal` の幕 (`ModalWindow::show_backdrop` /
`egui::Modal`) で背面を止める形にした。egui の modal は「最上位の modal 層より下の層すべて」の入力を止める
(`Memory::allows_interaction` → `is_above_modal_layer`)。進み具合の窓は環境設定の子ではなく、メインの窓から
開いた別の窓 (Order::Middle の modeless Window) なので、止める理由がないのに一緒に止まる。

同じ形は VLM・タグ付けだけでなく、環境設定のほかの子 (ユーザーモデル・設定の書き出し/取り込み・AI 連携の
登録確認・フォルダの背景色の確認・操作スクリプトの確認) にもある。どれも、進み具合の窓が開いていれば
「中止」を止める。

## 2. 方針

**子のダイアログが止めるのは、その子の親の窓だけにする。** 子が開いても、操作できる窓の集合は
「親だけが開いているとき」から親を除いたものと同じにする。メインの窓は、親 (環境設定など) が開いている
間すでに App の述語 (`modal_dialog_block_reason`) で止まっているので、子が新たに止める必要はない。
進み具合の窓は親ではないので止まらない。

どの子がどの親を止めるかは **1 つの表** で決め、親の側 (中身の無効化・× ・移動・OK/キャンセルの結果・
生の Enter/Escape) と子の側 (層の位置・親を覆う幕・生の Enter/Escape) の両方がその表から導く。
「このボタンだけ通す」「進み具合の窓だけ modal の上に出す」のような例外は作らない。

### 2.1 簡素化の検討 (CLAUDE.md「状態の組み合わせを減らす」)

- 全画面の modal をやめると、egui の「前 pass の modal 層」に頼っていた 1 pass 遅れの問題 (§1.1120 r1〜r4)
  が消える。親の無効化は描画前に決まる bool だけで決まり、`ModalWindow` の毎 pass の `move_to_top`・
  「後から開いた modal が下に残る」既知の制約 (c) も無くなる。扱う組み合わせは減る。
- 「処理中はモーダルにして割り込みを消す」は、ここでは逆向き: 進み具合の窓の「中止」はいつでも押せるのが
  正しい操作で、子の確認とは状態を共有しない (確認は環境設定の下書きやモデルの取得を扱い、進み具合の窓は
  App が持つ別の job)。押せても食い違う状態はない。
- 不採用: 進み具合の窓を modal 層の上へ出す案。どの窓を上に出すかの例外表が増え、後から足す modeless 窓ごとに
  判断が要る。

## 3. 表 (1 か所)

新しい型を `src/ui_dialogs/modal_backdrop.rs` に置く (ファイル名は据え置き、中身は「子と親の範囲」)。

```rust
pub(crate) enum ParentWindow { Preferences, SettingsRestore, AgentIntegration }
pub(crate) enum ChildDialog {
    UserModels, Transfer, Registration, Vlm, Tagger, FolderBackground, OperationScript,
}
impl ChildDialog {
    /// The only table of which windows a child blocks.
    const fn parents(self) -> &'static [ParentWindow] {
        match self {
            Transfer => &[SettingsRestore, Preferences],
            Registration => &[AgentIntegration, Preferences],
            UserModels | Vlm | Tagger | FolderBackground | OperationScript => &[Preferences],
        }
    }
}
```

- 子が開いているかは、今の述語をそのまま使う: `user_upscale_modal_open`・`preferences_transfer_dialog_open`・
  `agent_registration_dialog_open`・`vlm_setup.modal_open()`・`tagger_setup.modal_open()`・
  `folder_background_confirmation.is_some()`・`operation_script_confirmation.is_some()`。
  (今 `preferences.rs` の `child_blocks_parent` に並んでいる 7 つと同じ集合。)
- 親が開いているか: `show_preferences`・`show_settings_restore`・`agent_integration_dialog.is_some()`。
- 親の層: 3 つの Window に明示の `.id(...)` を付け、`ParentWindow::layer()` が返す。ID は今 egui が
  タイトルから作っている値と同じにする (環境設定・設定の復元は `Id::unique(Some(Cow::Borrowed(title)))`、
  AI 連携は既に `Id::unique("agent_integration_dialog")`)。位置・大きさの記憶は変わらない。
- 導くもの (App のメソッド):
  - `parent_blocked(p)`: 開いている子のどれかの `parents()` に p がある。
  - `child_parents(c)`: c の `parents()` のうち開いているもの。空なら子は親なしで、今までどおりの
    modeless の Window (VLM・タグ付けを環境設定の外から開いたとき)。
  - `parent_raw_keys_blocked(p)`: `parent_blocked(p)`、または p を親に持つ子の層が前の pass に見えていた
    (`areas().visible_last_frame`)。子を閉じたのと同じ pass の Enter/Escape が親へ届かないようにする。
    今 `user_upscale_blocks_preferences_keys` が `top_modal_layer` で見ている「完了を描画前に処理して
    子が消えた pass」もこれで覆う。

## 4. 親の側 (環境設定・設定の復元・AI 連携の 3 つ)

`parent_blocked(p)` が true の間:

- 中身: Window の closure の先頭で `disable_without_fade(ui)` (§1.1120 と同じ)。
- タイトルバー: `.close_button_enabled(false)`、`.movable(false)` (drag_area Anywhere も止まる)。
  `resizable` は変えない (false にすると egui は内容の大きさへ縮める)。端のつまみは子の幕が覆う。
- 結果: OK/キャンセル/× の結果を捨てる (§1.1120 のガードを表から導く形にする)。AI 連携は今 `blocked` で
  閉じる結果を捨てているので、それを表から導く。
- 生の Enter/Escape: `parent_raw_keys_blocked(p)` のとき受けない。今 `preferences.rs` に 7 つ並べて
  書いている `enter_pressed`/`escape_pressed` の条件をこれに置き換える。
- `Popup::close_all`: `parent_blocked(Preferences)` のとき (今と同じ)。

## 5. 子の側

`ChildScope` (modal_backdrop.rs) が、親を持つ子の描画を受け持つ。`ModalWindow` と
`preferences_model_backdrop` は消す。

- 層: 子は Order::Middle の層にする (今の ModalWindow は Foreground)。開いている親のうち **今いちばん上に
  ある親** の sublayer にする (`set_sublayer(top_parent, child)`)。egui は sublayer を親の直後に並べるので、
  子は常にすべての親より上に描かれる。親と子のまとまりより上に、進み具合の窓が来てもよい。
- 幕: 開いている親それぞれに、親の窓の矩形 (前 pass の `area_rect`、端のつまみ分
  `resize_grab_radius_side` だけ広げる) を覆う Area を置く。Order::Middle、`set_sublayer(parent, shade)`、
  click_and_drag を sense して、親のタイトルバー・端・中身へのポインタを受け止める。色は今の
  `egui::Modal` の backdrop と同じ半透明の黒 (角丸は窓に合わせる)。メインの窓や進み具合の窓は覆わない。
- 順: 毎 pass `move_to_top(child)` を呼び、同じ親の中で子が幕より上にいるようにする
  (egui の `end_pass` は安定な並べ替えなので、幕が押されて前面を望んだ pass も前の相対順が残る)。
- 前面化: ポインタが押された位置の層 (`layer_id_at(press_origin)`) が子か幕のとき、開いている親すべてを
  `move_to_top` する。子は上の親の sublayer なので一緒に上がる。進み具合の窓の下に隠れた確認も、
  クリックで前へ戻る。
- 生の Enter/Escape: `ChildScope::is_active(ctx)` = 見えている Middle の非 sublayer の窓のうち最上位が
  自分の親のどれか、かつ egui の modal 層が無い (`top_modal_layer().is_none()`)。進み具合の窓を前面に
  した間は、確認の Enter/Escape を受けない。登録確認の `is_top_modal` をこれに置き換える。
- 見た目:
  - 大きさを変えられる子 (ユーザーモデル・登録確認・VLM・タグ付け) は今の Window のまま
    (`ChildScope::window(title)` が `.id`・`.order(Middle)` を付ける)。
  - `egui::Modal` だった子 (書き出し/取り込み・フォルダの背景色・操作スクリプト) は、`egui::Modal` と同じ
    `Area` (中央に anchor、`Frame::popup`) を Order::Middle で作る `ChildScope::popup_area()` に替える。
    見た目は幕の範囲以外変えない。`response.should_close()` (Escape・幕のクリック) は使えなくなるので、
    Escape は `dialog_escape_pressed && is_active` で明示する。幕のクリックで閉じる動作は無くなり、
    前面化になる (変更前より誤って閉じにくくなる)。
- 親なし (`child_parents` が空): VLM・タグ付けを環境設定の外から開いたとき。今と同じ modeless の
  Window で、幕も sublayer も無い。

## 6. 変わること・変わらないこと

- 変わる: 環境設定などの子が開いている間、進み具合の窓 (と、親と並んで開いているほかの modeless 窓) を
  操作できる。全画面の灰色の幕は無くなり、親の窓だけが暗くなる。スナップショット
  `vlm_setup_confirm_dark.png` が変わる (更新して目視)。
- 変わる (出荷済み): AI 連携の登録確認 (9a762799b) は、メインの窓から開いた AI 連携の上で全画面の幕を
  出していた。AI 連携自体はメインの窓を止めない窓なので、登録確認の間もメインの窓が操作できるようになる
  (AI 連携だけが開いているときと同じ)。登録確認が書き換えるのは AI アプリの設定ファイルで、メインの窓の
  操作と状態を共有しない。
- 変わらない: 子が開いている間に親が操作できないこと、親の × ・OK・キャンセルが効かないこと、
  メインの窓が止まっていること (親が開いている間の App の述語)、子を閉じると親に戻ること。

## 7. 範囲の外 (起票の候補、番号はまだ取らない)

- 環境設定の子のうち、表の 7 つ以外で全画面の `egui::Modal` のもの (環境設定の変更の破棄の確認・
  お気に入りの表示状態のクリアの確認・設定の復元の中の確認と結果) は今回は変えない。これらも進み具合の窓を
  止める。表に足せば同じ形になる。お気に入りのクリアは統括の起票候補 2 (Escape が子と親を両方閉じる) と
  同じ場所なので、利用者の返事を待つ。
- 幕の無い確認の Window (起票候補 1) も、表に足せば同じ形で直る。

## 8. テスト (handler-level)

`modal_backdrop.rs` の `test_support` を、全画面の幕の前提から親の範囲の前提に書き換える。

1. 表の検査: 7 つの子それぞれで、子を開くと表の親だけが `parent_blocked`、ほかの親は false。
2. 進み具合の窓: 環境設定 + modeless の peer Window + 各子 (7 つ) を開き、peer のボタンが初回 pass から
   押せる。親のボタン・× ・タイトルバーのドラッグ・端のリサイズが効かない。子のボタンが押せる。
3. 実際の進み具合の窓: `show_caption_job_progress` / `show_auto_tag_job_progress` を VLM・タグ付けの確認と
   環境設定と同時に描き、「中止」で job が止まる (少なくとも caption か auto tag の一方は本物の描画関数で)。
4. 層の順: 子が親より上。peer を前面にしたあと子 (または幕) を押すと、親と子が peer より上に戻る。
   transfer (親 2 つ) で、子が上の親より上にいる。
5. 生のキー: peer が最前面の間、登録確認・transfer・フォルダの背景色・操作スクリプトの Enter/Escape が
   効かない。子を閉じた同じ pass の Escape が親を閉じない (tagger のように親より先に描かれる子で)。
6. 見た目: 親の中身が薄くならない (既存の `assert_opaque`)、幕は親の矩形だけを塗り、画面全体は塗らない。
7. 親なし: 環境設定を閉じた状態の VLM・タグ付けの確認は幕も sublayer も無い (既存テストの維持)。
8. 既存の §1.1120 のテスト (held-OK・履歴クリア・source 検査) は意味を保って書き換える。source 検査に
   「環境設定の子で `egui::Modal::new` / `ModalWindow` を使わない」を足す。

## 9. まれな失敗

この変更は永続データに触れない。まれな失敗は既定の割り切り方針による (該当なし)。
