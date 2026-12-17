# §1.897 紙めくりの演出中に ROOT に届いたキーを、ROOT の pass の中で処理する — 設計

- 状態: **設計 承認 (r10 ACCEPT WITH CHANGES、P2・P3 反映済み)** (2026-12-05、設計の下書き担当。作業ツリー
  `G:\home\mimageviewer-triagefix18`、ブランチ `fix-897-root-keys-as-values`、master 2a97505b3 から)。r1 (fcb2bd195)・r2 (145bb47ac) は
  案 A の版で、r3 (9e3d13576) で Q5 の設計に書き直した。独立設計レビュー (GPT-6.1 Sol / xhigh、read-only) は r1・r3〜r9 が
  「構造的修正への合意: AGREE、判定: REVISE」、r10 (d28e96a46) が「構造的修正への合意: AGREE、判定: ACCEPT WITH CHANGES」。
  r10 への指摘 (P2: 排出の egui 側で native の離しまで消える、P3: 意味の event の説明と後段の一覧の訂正) は本版で反映した
  (末尾の対応表)。承認時点では実装・テストは未着手だった。実装 f673f0830 の独立レビュー (同じ Sol / xhigh 担当) は構造的合意 AGREE、判定 REVISE。指摘の対応と設計担当の判断は §10.4、追加のビルドエラーへの対応と静的照合・detached の確認は §10.5。再レビューは構造的合意 AGREE、判定 **ACCEPT WITH CHANGES (08eda063a)**。関連 1851 件の成功と残る P2 / P3 への対応は §10.9 (a14730ce0 の追加回帰は失敗、観測の修正は §10.10、3645554d8 の結果は §10.11、2ea13de17 の結果と受付 / 描画の境界の修正は §10.12、修正後は未実行)。
  実装は §1.723 取り込み後の指定 HEAD 53d457ada から本ブランチで行った (下の §10、実行検証は未実施)。v5.14.0 には合わせなくてよい (統括、2026-12-05)。
- **実装の基点**: §1.723 (ブランチ `fix-723-shift-esc-claim`、ce0514ada、レビュー ACCEPT 済み・取り込み待ち) を取り込んだ
  後の master から始める。終了キーの Esc の消費は、§1.723 が足す `consume_fixed_escape(ctx, viewport)` (固定の Esc を egui で
  消費したら、同じ viewport の native の押下も claim する) を通す (§3.3)。設計時の基点 2a97505b3 は §1.723 より前だった。
  今回の実装の基点は指定 HEAD 53d457ada (§1.723 取り込み済み、master bf0be2e01 に設計を合わせたもの)。
- **利用者の判断 (2026-12-05、統括経由、利用者本人の回答): Q5 を採る。演出中も ROOT のキーは ROOT の pass の中で
  ROOT の ctx のまま処理する。全画面を描く前に終了キー (A)、描いた後に残りのキー (D)。全画面の pass の commit の
  有無などは戻り値で受ける。ROOT で処理したキーの結果が 1 フレーム遅れて描かれることは了承済み。案 A の、キー入力の
  共通部品 (key_input・keyboard_input・keymap・in_page_scroll の scope の分岐) への変更は行わない。**
  これより前の判断 (2026-12-05、案 A「ROOT のキーを値として運ぶ」) は、この判断で置き換わった。凍結の手続き
  (ClaudeCode と Codex の双方が構造的修正と合意し、detached-rework-plan.md §11 に記録) は引き続き要る。
- 正本のバックログ: [next-release-backlog.md](next-release-backlog.md) §1.897
- 関連する正本: [page-turn-animation-plan.md](page-turn-animation-plan.md) §17.2 (frame 共通境界と ROOT 転送)、
  [keymap-spec.md](keymap-spec.md) (Windows の edge queue)、[operation-script-plan.md](operation-script-plan.md)
  の「ROOT から転送されたキーの分岐」(§1.363 段 3 の記録)、[detached-rework-plan.md](detached-rework-plan.md) §2・§11
- 実行時の挙動は誰も観測していない。本書の不具合の説明は、コードの読み取りと既存テストの読み取りによる。

---

## 0. 要点

- 今は、演出中に ROOT のフォーカスで届いたキーを `egui::Context` の clone として子 viewport の pass へ渡している。
  egui の Context は 1 つの状態を共有するので、子 pass の中ではその clone も子の viewport を指す。ROOT のキーは
  どの処理からも見えず、消費されない (コードで確定、§1.3)。
- 直し方 (r3、Q5): ROOT のキーを子の pass へ渡すのをやめる。ROOT のキーは、演出の無いときと同じく ROOT の pass の中で
  ROOT の ctx のまま処理する。違いは処理を 2 つに分けることだけ。
  - **A (全画面を描く前)**: 終了キー (Esc / FsClose / FsBackToList) と、ROOT のキーの事実の観測
    (`page_turn_pre_draw(ROOT)`)。今の `fullscreen_root_input_for_frame` の位置 (入力の段) で行う。
  - **D (全画面を描いた後)**: 残りのキー。演出の無いときの ROOT 経路 (`handle_fullscreen_root_key_input`) と同じ本体を、
    全画面の pass の結果 (閉じたか、継続を commit したか) を受けて呼ぶ。
- 全画面の pass は ROOT のキーを一切扱わなくなる。ROOT から全画面へ渡すものは無く、全画面から ROOT へ結果
  (`FullscreenViewerPassOutcome`) を戻り値で返す。結果は描画の末尾の dispatcher (footer、`src/ui_fullscreen.rs:32456`)
  まで含めた「終了を受け付けたか」「移動を受け付けたか」を表す (r4、§3.1)。
- A と handler は、handler の前段の状態による振り分けを、副作用の無い 1 つの resolver (`FsKeyPrefixRoute`) で共有する。
  resolver は「前処理」(オーバーフローのパネルを閉じるか) と「行き先」(そのフレームの処理を終える所有者か、処理を続ける文脈か)
  を別々に持つ (r6、§3.3)。A が終了キーを判定するのは、行き先が通常の静止画の文脈 (`Continue(Ordinary)`、r9) で、その終了の操作が
  **専用** (割当の設定でも、本書で確定する keymap の外の固定キーの一覧でも、handler でその操作より前に消費される chord と重ならない)
  のときだけ。**共有**の終了の操作と、メディアの文脈 (`Continue(Media)`) の終了の操作は A では受けず、D の handler (演出の無いときと
  同じ順) に任せる。押された chord は見ない。keymap は変えない (r7〜r9、§2.1 の S3、§3.3)。
- 全画面の pass が移動を受け付けたか (`outcome.navigation_accepted`) は、今のスクリプトの検査 (36117-36122) と同じ集合に、
  「全画面の pass の間に継続の枠が子によって埋まった」事実 (r7) を足して、全画面の側だけで求める (§3.1)。それが真のフレームでは、
  ROOT の D を丸ごと行わない (handler を呼ばない。r8、§2.1 の S1')。一部の consumer だけを止めて後段の consumer にキーが流れる
  組み合わせは起きない。失うのは、そのフレームに ROOT で押した移動以外のキーと共有の終了の操作の 1 回分 (§2.1 の表)。r5 の予算と
  r6・r7 の S1 (移動の入力だけを読まない) は撤去した。
- 演出中のフレーム (A が演出中の分岐に入ったフレーム) では、A・D がどう処理したか (A で閉じた、D を省いた、D が走った) に関わらず、
  ROOT の pass の中で D の位置が終わった時点で、ROOT に残っているキーの押下を**全部、全画面が所有して排出する** (r10、§3.4 の
  「演出中のフレームの ROOT のキーの排出」)。native の押下は既存の `key_input::consume_all_key_down_with_result` で、egui の押下の
  event は ROOT の `InputState.events` から `Key { pressed: true, .. }` だけを取り除いて排出し (離しは両系統とも残す)、後段のアプリ操作 (フォーカスの無い検索バーを閉じる Esc、全画面を
  閉じた後の一覧の F12 など) へ流さない。ROOT のテキスト入力 (IME を含む)・モーダルが所有するときは排出しない。排出の場所は
  1 か所、規則は 1 つで、理由ごとの分岐は無い。共有の部品は変えず、App に状態は足さない。
- ROOT のキーの判定は、D では演出の無いときの ROOT 経路が使う handler そのもので行う。r1 のレビューの指摘 (ROOT の popup に
  よるナビゲーションの止め、自動繰り返し、非テキストの `FocusedUi`) は、D では今の ROOT 経路のコードがそのまま満たし、
  A では resolver と終了キーの判定関数の共用で満たす (§3.6)。
- 共有 Context の比較に頼っていた 3 か所 (`root_permitted`、終了キーのループと `page_turn_pre_draw(&root.context)`、
  描画中の ROOT 用キー処理) は、ROOT の引数ごと消す。本番ではどれも子の値を読んでいたので、消しても全画面自身の
  キーの扱いは変わらない (§1.4)。
- App・bundle・context に状態は足さない。key_input・keyboard_input・keymap・in_page_scroll は変えない。
  detached の述語・viewport の生成と配送は変えない。

---

## 1. 今のコード

### 1.1 観測された失敗と出どころ

- 実行時の観測は無い。§1.363 段 3 の担当 (script-363) が、ROOT 転送の分岐を通す前提のテストを書いたところ
  落ちたと報告した (backlog §1.897、[operation-script-plan.md](operation-script-plan.md) の
  「ROOT から転送されたキーの分岐」)。報告に挙がっている共有メモ `script-363-impl.md` は、この作業環境では
  見つからなかった (未確認)。
- 確認セッション (2026-12-05、master 1afeb7ba7 のコード読み) が原因をコードで確定した。本書で現在のコード
  (2a97505b3) を読み直し、同じ結論になった (§1.3)。r1 の独立レビューも §1.3 の Context の構造を本番と一致と確認した。

### 1.2 守るべき不変条件

1. 演出中 (`page_turn_barrier_active()`) に ROOT へ届いた全画面のキーは、演出の無いときの ROOT 経路と同じ所有の判定で、
   表示中の全画面の操作として**ちょうど 1 回**処理される。Esc (閉じる) を含む。
2. §17.2 の順を保つ: 終了入力を継続の commit より先に解決し、残りのキー (D) は commit の後の状態で処理する。
   全画面の × (閉じる) と ROOT の B (ブックマーク) が同じフレームなら × が勝つ (閉じるだけで、ブックマークは作らない)。
   全画面の pass が終了を受け付けたフレーム (本から親一覧へ戻る受付のように `fullscreen_idx` が残る場合を含む) では、
   ROOT の D を行わない (r4)。
3. 同じキーを ROOT と全画面で 2 回処理しない。1 フレームの移動は 1 回: 全画面の pass が移動を受け付けたフレーム (今の
   スクリプトの検査と同じ集合 + 全画面の継続の登録、§3.1) では、ROOT の D を行わない (r8、§3.4)。D を行うフレームでは、
   handler は演出の無い経路と同じ引数で呼ばれ、ROOT 内の要求の選択 (上書きの順・先に消費する consumer) は変わらない。
3b. (r9、r10 で書き直し) 演出中に ROOT へ届いたキーは全画面が所有する。演出中のフレームでは、A・D の処理の後に ROOT に残った押下
   (egui の event と native の押下の両方) を全部排出し、update の後段のアプリ操作 (検索バーの Esc、一覧の部品、全画面を閉じた後の
   一覧のショートカット) へ流さない。ROOT のテキスト入力 (IME を含む)・
   モーダルが所有するキーは不変条件 4 のとおり全画面の操作にせず、捨てもしない。
3a. ROOT の終了キーは、演出の無いときの ROOT 経路の handler と同じ前段の振り分け・同じ優先順を通る。処理を終える所有者が
   キーを持つときは受けず、キーを持たない UI (オーバーフローのパネル) は閉じてから終了へ進み、共有の終了の操作 (設定で
   ほかの操作と chord が重なるもの) と、メディアの文脈の終了の操作は handler の優先順に任せる (r7、r9)。
4. ROOT の所有 (ROOT のテキスト入力・IME・モーダル) が持つキーは、全画面の操作にしない。
5. ROOT の前面 UI (popup・メニュー) が開いているとき、ROOT のナビゲーションのキーは拒否し、それ以外の今許可されて
   いる操作は許可する (r1 P1-1)。
6. ROOT の自動繰り返しの押下は、演出の無いときの ROOT 経路と同じ証拠で、ページ送りになるか捨てるかを決める (r1 P1-2)。
7. ROOT のキーを F12 の別窓へ渡さない (root→detached を拒否する既存の routing のまま)。
8. ROOT から D への値も、全画面から ROOT への結果も 1 フレームだけ生きる。App に永続の pending を足さない
   (§17.2 の決定)。

### 1.3 違反を作る経路 (確認済み)

egui 側の事実 (vendor のコードで確認):

- `ContextImpl::viewport_id()` は `viewport_stack.last()` を返す (`vendor/egui/src/context.rs:749-751`)。
  `Context::viewport_id()` はそれを読むだけ (同 5047)。
- `Context::input()` は `ctx.viewport().input`、つまり stack の先頭の viewport の入力を読む (同 1400-1402)。
  別の viewport の入力を読むのは `input_for(id, ...)` だけ (同 1406)。
- immediate viewport は、同じ Context の上で入れ子の `run_ui` として描かれる。本番の wgpu 統合は
  `egui_ctx.clone()` を返し (`vendor/eframe/src/native/wgpu_integration.rs:1764`)、その ctx で
  `ctx.run_ui(input, callback)` を呼ぶ (同 1799 付近)。子の `RawInput.viewports` には全 viewport の情報
  (ROOT の focused を含む) が入る (同 1755-1758)。
- `Context` は内部の状態の `Arc` を共有するので、clone も stack の先頭 (子) を見る。

mIV 側の経路:

1. ROOT pass: `App::input_root_keyboard` (`src/app/update_phases.rs:2491`) が
   `fullscreen_root_input_for_frame(ctx)` を呼ぶ (同 2510-2511)。
2. `fullscreen_root_input_for_frame` (`src/ui_fullscreen.rs:35828-35849`) は、全画面・非 detached・演出中で、
   in-window 静止画でなければ、`FullscreenRootFrameInput { context: ctx.clone(), destination }` を返し、
   handled = true にする。ROOT のキーはこの時点では何もされない。
3. update は値をスタックで運び (`src/app.rs:105970-105971`)、`render_fullscreen_viewport_with_root_input`
   へ渡す (同 106122-106123)。
4. `render_fs_body` (`src/ui_fullscreen.rs:29554`) は、非 embedded のとき `main_ctx.show_viewport_immediate(fs_id, ...)`
   の中で呼ばれる (同 32183-32185)。ここは子の pass で、`ctx.viewport_id()` は全画面の viewport。
5. `begin_page_turn_viewer_frame(ctx, embedded, root_input)` (同 37039-37201):
   - `root_permitted` (同 37072-37079) は `keyboard_input_permits(&root.context)` と
     `keyboard_owner_for_pass(&root.context)` を見るが、どちらも子の viewport の値になる。
   - 終了キーのループ (同 37129-37177) は `[root.context, ctx]` を回すが、2 つとも子の入力を読む。
     ROOT の edge は `source_viewport == ROOT` なので、子の viewport を引数にした判定には出てこない。Esc はここで
     消費されない。
   - `page_turn_pre_draw(&root.context)` (同 37180-37181) の事実の観測も、`source = ctx.viewport_id()`
     (`src/ui_fullscreen/page_turn.rs:1870`) なので子の edge を見る。
6. 描画中の ROOT 用キー処理 (`src/ui_fullscreen.rs:29642-29691`) は
   `root.context.viewport_id() != ctx.viewport_id()` が条件で、常に偽。
7. 子自身のキー処理 (同 30165-30170) も、子にフォーカスが無く子の edge も無いので、入口で戻る。
8. 結果: ROOT の edge は global の key frame に、egui の `Event::Key` は ROOT の `InputState` に残ったまま
   消費されず、次の `begin_frame` で捨てられる (`src/key_input.rs:5016-5047`)。ROOT pass は handled = true を返して
   いるので、一覧のキー処理にも流れない (`update_phases.rs:2533-2547`)。

推測 (コードからの推論で、実行時の観測は無い): ROOT に演出中のフォーカスがあり得るのは、(a) 全画面を開いて 500 ms の
猶予の間 (`src/app.rs:67712-67718`)、(b)「アプリを切り替えても全画面を保つ」が ON で ROOT にフォーカスが来たとき
(フォーカスを戻す `should_restore_fullscreen_focus_from_main_focus`、`src/app.rs:4598-4610` は `!fullscreen_root_key_handled`
を条件に含み、演出中は戻らない)、(c) VST editor の切り替えなど、キーだけが main に届く場合。

### 1.4 消す 3 か所が本番で何をしていたか

本番 (共有 Context) では `root.context` は子と同じ状態を指すので:

| 場所 | 本番での実際の働き | 消した後 |
| --- | --- | --- |
| `root_permitted` と `owned_elsewhere` の `&& !root_permitted` (37072-37088) | 子の discrete と子の owner から計算される。子の owner が止める状態では `root_permitted` も偽なので、`blocks && !root_permitted` は `blocks` と同じ | `\|\| keyboard_owner_for_pass(ctx).blocks_legacy_keymap_shortcuts()` にする。全画面自身の扱いは同じ |
| 終了キーのループの `root.context` の回 (37129-37177) と `page_turn_pre_draw(&root.context)` (37180-37181) | 1 回目 (root.context) が子の終了キーを消費し、2 回目 (ctx) は何も見つけない。`page_turn_pre_draw` は子の入力で 2 回呼ばれる | ループは ctx の 1 回、`page_turn_pre_draw` も ctx の 1 回。全画面自身の終了キーの扱いは同じ。`page_turn_pre_draw` を同じ viewport で 2 回呼んでいた分の重複が無くなる (§7-6 で実装担当が確かめる) |
| 描画中の ROOT 用キー処理 (29642-29691) | 常に偽で、呼ばれない | 消す |

### 1.5 演出の無いときの ROOT 経路 (Q5 で D の本体にするもの)

`handle_fullscreen_root_key_input(ctx)` (`src/ui_fullscreen.rs:35851-35952`) は ROOT の ctx で次を行う。

1. `fullscreen_idx` が無い・detached・in-window 静止画なら戻る (35852-35870)。
2. モーダル表示中は捨てる (handled = true、35872-35874)。
3. ページ一覧の中ならページ一覧のキー (35875-35880)。
4. ROOT の owner が keymap の操作を止めなければ `page_turn_pre_draw(ctx)` (35880-35882)。
5. ヘルプのキー、キーの要約の検査 (35883-35921)、ログ `[fs-key] source=root` (35923-35929)。
6. `handle_fs_key_input_with_operation(ctx, ..)` (35931-35937、本体は 37727-40611)、スクリプトの枠
   (`run_fullscreen_script_slot_for_action`、35939-35946)、`finish_fullscreen_key_action_with_operation`
   (35947-35952、本体は 36147-36190)。

### 1.6 同じ状態の producer / consumer と、同型の入口

| 区分 | 場所 | 今 | r3 |
| --- | --- | --- | --- |
| producer (値) | `fullscreen_root_input_for_frame` (35828) | `context: ctx.clone()` と `destination` | ROOT の A を行い、D を残すときだけ `destination` だけの値を返す |
| 運搬 | `input_root_keyboard` の戻り値 → `update_frame` のスタック | 描画へ渡す | 描画には渡さない。描画の後の D へ渡す |
| consumer | `begin_page_turn_viewer_frame`・`render_fs_body` の ROOT 用キー処理 | 子の入力を読む (無効) | ROOT の引数ごと消す |
| 新しい戻り値 | `render_fullscreen_viewport_with_outcome` → `FullscreenViewerPassOutcome` | (無し) | 全画面の pass が閉じたか・描画の経路が変わったか・継続を commit したかを返す |

| 入口 | 今 | r3 |
| --- | --- | --- |
| メインの全画面 (専用 viewport) | 演出中は転送 (無効) | ROOT pass の A と D (本件の対象) |
| メインの in-window 静止画 (embedded) | 転送しない (`(true, None)`)。全画面の body が main の ctx で処理 | 変えない |
| active detached (F12) | 転送しない (`!viewer_session_is_detached()`)。F12 の描画は `render_fullscreen_viewport` (root 入力なし) | 変えない |
| passive / pinned の別窓、mIV Remote、ゲームパッド | ROOT のキーを受けない | 変えない |

---

## 2. 組み合わせを減らす手の検討 (CLAUDE.md「設計の簡素化」)

| 検討した手 | 採用 | 理由 |
| --- | --- | --- |
| **ROOT のキーは ROOT の pass の中で ROOT の ctx のまま処理し、全画面の pass の結果だけを戻り値で受ける (Q5)** | **する (利用者の判断)** | ROOT の所有の判定・押し続けの判定・前面 UI の止めを、演出の無いときの ROOT 経路の関数がそのまま行う。キーの材料も所有の事実も運ばないので、運んだ値を当てる仕組み (scope) が要らない。ROOT と全画面のキーが別の pass で処理されるので、出どころが混ざる組み合わせが無い |
| ROOT のキーを子の入力へ混ぜる (案 A、r1) | 退けた | 混ぜた後は出どころが分からず、ROOT の前面 UI の止め・押し続けの許可・`FocusedUi` の許可を ROOT のキーだけに当てられない (r1 のレビュー P1-1・P1-2・P2-1) |
| ROOT のキーと所有の事実を値で運び、全画面の pass の「ROOT 由来の scope」で処理する (案 A、r2) | 退けた (利用者の判断) | 判定はできるが、key_input・keyboard_input・keymap・in_page_scroll の消費と許可の関数すべてに scope の分岐が要り、取り残しを検査で塞ぐ形になる。結果の描画が同じフレームに入る利点は、1 フレームの遅れの了承で不要になった |
| D の本体を、演出の無いときの ROOT 経路と同じ関数にする (段階の引数だけ違う) | **する** | 「ROOT のキーの処理」を 2 か所に書かない。演出の有無で ROOT のキーの判定が違う組み合わせが生まれない |
| A を入力の段 (今の `fullscreen_root_input_for_frame` の位置) で行う | **する** | 演出の無いときの ROOT 経路が Esc で閉じるのと同じ位置。閉じた直後の `reconcile_fullscreen_after_main_focus`・`stack_reconcile_after_fullscreen_close` (`update_phases.rs:2526-2532`) を今と同じ順で通る |
| 演出中は ROOT のキーを受け付けない (モーダル扱い) | しない | 演出中の Esc が効かない状態そのもの |
| ROOT の pass の中で ROOT のキーを全部、全画面を描く前に処理する | しない | ROOT の B が全画面の × より先にブックマークを作り、§17.2 の「× が先」と「D は commit の後の状態」に反する |

まれな失敗は既定の割り切り。本件で該当するのは「全画面の pass が走らなかったフレーム」(§3.4) だけで、ログを出して
D を行わない (そのフレームの ROOT の残りの押下は、ほかの演出中のフレームと同じく排出される、r10)。

### 2.1 r6〜r8: 仕組みを減らす案の比較 (再レビューと統括の指示)

r5 は再レビューの指摘に仕組みを足して応え、移動の予算 (受付箇所ごとの `admit()`)・設定全体の重複判定・2 値の resolver を
持っていた。r6 から、指摘ごとに仕組みを足す前に仕組みそのものを減らす案を比べている。r7 までは毎回別の組み合わせで P1 が
出た (r6: 押された chord の判定、r7: S1 が先に消費する consumer を止める・固定キー)。r8 では、消費の順を再現する方向に手を
広げず、もう一段減らす。

| 案 | 減るもの | 失うもの・残る問題 | 採否 |
| --- | --- | --- | --- |
| **S1' (r8 で採る) 全画面の受付があるフレーム (`ViewerAccepted`) では、ROOT の D を丸ごと行わない** | r6・r7 の S1 の仕組み全部 (`FsNavigationAdmission`、handler の 38692・40222-40224 の変更、スクリプトへの引数)。handler は D でも演出の無い経路と同じ引数で呼ぶ | そのフレームに ROOT で押した移動以外のキー (ブックマーク・評価・ズームなど) と、共有の終了の操作の 1 回分が効かない (下の「S1' で失うもの」)。専用の終了の操作は A (描画の前) で処理済みなので失わない | **採る** |
| S1 (r6・r7) handler の `navigation_allowed` に全画面の受付を加え、移動の入力だけを読まない | — | 先に消費する consumer (移動) だけを止めるので、同じ chord を後で消費する別の consumer にキーが流れ、結果が変わる。例: `FsBackToList` と `FsPageNext` を F24 に重ねると、演出の無い経路ではページ送り (38836) が先に消費して `FsBackToList` (39860) は発火しないが、`ViewerAccepted` では F24 が残って一覧へ戻る (r7 への P1-1) | 退ける (r8) |
| S1 を直す: 移動の入力は今どおり消費し、結果 (副作用) だけを捨てる | — | 消費した後の副作用 (継続の直接登録・組み合わせの変更・直接の移動・欄の設定) を受付箇所ごとに止める判定が要る。r5 の予算と同じ形 (約 12 か所) に戻り、受付箇所の漏れの検査も要る | 退ける (費用が S1' の失うものより大きい) |
| r5 の移動の予算 (`Gate` で受付箇所ごとに `admit()`) | — | 子の受付が無くても、先に `admit()` した ROOT の要求が勝ち、今の上書きの順 (40504・37492) が変わる (r5 への P1) | 退ける (r6) |
| S2 (r6) 重複割当の判定を、そのフレームに押された先取りの操作に絞る (`pressed_action`) | — | 消費の順 (`FsBackToList` は評価のキーより後)・no-repeat の消費・複数割当を A で再現できなかった (r6 への P1-2〜P1-4) | 退ける (r7) |
| **S3 (r7、r8 で固定キーを加える) 割当の設定と固定キーの一覧から、終了の操作ごとに専用 / 共有を決める。共有の終了の操作だけを D に回す** | 押下の判定・先取りの一覧。消費の順・no-repeat・複数割当を A で再現しない | 共有の終了の操作に限り、演出中は継続の commit の後に処理される。`ViewerAccepted` のフレームでは S1' により効かない (§9.2 Q13) | **採る** |
| r5 の設定全体の判定 (`exit_chord_contested(&keymap)`) | — | 1 つの重なりで、重複していない固定の Esc や Backspace まで A を通らない (r5 への P1) | 退ける (r6) |
| resolver をやめ、終了キーも常に D に任せる | resolver そのもの | 終了キーが継続の commit の後になり、Q5 の「終了キーは描画の前」と R19b に反する | 退ける (Q5 から変わる) |

**S1' の形** (r8): D の入口 (`handle_fullscreen_root_keys_after_viewer`、§3.4) で、`outcome.navigation_accepted` が真なら
`exit_accepted`・`path_changed`・`!ran` と同じく D を行わず、1 行ログ (`[fs-key] source=root deferred keys dropped
reason=viewer_navigation_accepted`) を出す。handler は呼ばない。そのフレームの ROOT の押下は、演出中のほかのフレームと同じく
D の位置の後に排出される (r10、§3.4 の「演出中のフレームの ROOT のキーの排出」。ROOT のテキスト入力・モーダルが所有するときは
排出しない)。
`outcome.navigation_accepted` の意味は §3.1 (今のスクリプトの検査の集合 + r7 の `continuation_filled_by_pass`)。

- handler を呼ばないので、ある consumer だけが止まって後段の consumer にキーが流れる組み合わせ (r7 への P1-1) は構造上起きない。
  全画面の受付が無いフレームの D は、演出の無い ROOT 経路と同じ関数を同じ引数で通る。
- r8 では、読まれなかったキーを ROOT の入力に残し、前面 UI のときに読まれなかったキーと同じ扱いだとしていた。これは誤りだった
  (r8 への P1-2): 残った Esc は update の後段の `route_search_escape` (`src/app.rs:106494`) に届き、テキストにフォーカスが無くても
  `closable_owner()` (`src/app/pinned_search.rs:1421-1423`) で検索バーを閉じる (`FsBackToList = Esc` で固定の Esc を共有にし、
  継続の commit のフレームに ROOT で Esc、のとき)。popup が出ているときは `app_escape_allowed` (`src/keyboard_input.rs:207`) で
  この経路が止まるので、前面 UI のときと同じではなかった。r9 では D を行わないフレームのキーを捨てる形にしたが、native だけの押下と
  A が閉じたフレームが残った (r9 への P1)。r10 では、演出中のフレームの ROOT の残りの押下を D の位置の後の 1 か所で全部排出する
  (不変条件 3b、§3.4)。演出の無い経路で handler がキーを処理したときに後段がそのキーを見ないのは、`route_search_escape`
  と一覧の部品については handler の消費 (egui の event の除去と native の押下の claim) によるもので、フラグで止めているのではない
  (グリッドのキー処理とクリップボードの操作だけが `fullscreen_root_key_handled` で止まる)。D を行わないフレームでも同じ消費の形を
  使う。
- フォルダペイン (r8 への P3): ツリーの矢印の操作 (カーソル移動) は描画の側ではなく、`handle_keyboard` から呼ぶ
  `handle_folder_pane_keyboard` (`src/app.rs:62265`) にある。演出中は A が `fullscreen_root_key_handled = true` を返すので
  `handle_keyboard` ごと呼ばれず (`src/app/update_phases.rs:2542-2546`)、D の有無に関わらずツリーのカーソルは動かない。
  egui の部品のフォーカスの移動は別の仕組みで、egui が pass の始め (`begin_pass`) に入力から決める。Tab によるフォーカスの移動は
  mIV の方針で全体に無効 (`src/egui_focus_policy.rs:1-16`)。矢印で部品のフォーカスが移るかは egui と部品の event filter による
  (未確認)。どちらも D の処理より前に決まるので、本書の変更 (D の有無・捨てる処理) の影響を受けず、演出の無い経路と同じ。

**S1' で失うもの** (r7 の S1 の表を置き換える):

| `ViewerAccepted` のフレームに ROOT で押したもの | S1' | 消える旧規則 (29676-29683、継続の commit のとき) |
| --- | --- | --- |
| 移動のキー (ページ送り・大きな移動・Home / End・コンテキストの移動・スタック移動・見開きずらし / ステップ・マウスとブラウザの戻る / 進む・動画のファイル移動) | 効かない | `page_nav` と `jump_to` だけを捨てていた |
| ページ内スクロール・移動を含むスクリプト・移動を含まないスクリプト | 効かない (スクリプトは実行されない) | ページ内スクロールとスクリプトは捨てていなかった |
| 移動でないキー (ブックマーク・評価・ズーム・回転など) | 効かない | 捨てていなかった |
| 共有の終了の操作 (§3.3)・メディアの文脈の終了の操作 (r9) | 効かない | 捨てていなかった (旧規則では終了は止めない) |
| 専用の終了の操作 (通常の静止画の文脈で、固定の Esc・`FsClose`・`FsBackToList` のうち専用のもの) | 効く (A が描画の前に処理) | — |
| (r9、r10) 全画面の操作に割り当たっていないキーで、update の後段のアプリ操作に届き得たもの (フォーカスの無い検索バーを閉じる Esc、ROOT の非テキストの部品へのキー) | 効かない (排出される。r10 からは D を行うフレームでも同じ。§3.4 の「演出の無い経路との差」) | 旧規則では ROOT の pass のキーが子の pass で読まれず、ROOT に残っていた (§1.3) |
| (r9) ROOT のテキスト入力 (IME を含む)・モーダルが所有するキー | 今どおりその部品へ届く (排出しない) | — |

- `ViewerAccepted` のフレームは、演出中は主に (1) 継続の commit のフレーム (演出 1 回の終わりに 1 フレーム)、(2) 全画面が継続を
  登録したフレーム (全画面にもキーが届くフォーカスの移るフレームか、全画面へのホイール・クリックの移動)、(3) ROOT にフォーカスが
  ある間に全画面へホイール・クリックで移動したフレーム。単発の押下が (1) に当たるのは、演出 1 回につき 1 フレームの幅。
- 押し続け: 自動繰り返しの edge がこれらのフレームに当たったとき、その 1 回が効かない (繰り返しの間隔が約 33 ms、フレームが
  約 16.7 ms なら、commit のフレームでは演出 2 回に 1 回ほど 1 段分。既定の設定から求めた目安で、計測ではない)。
- 旧規則より広い。方針 (commit と追加の移動を重ねない) は r4・r6 の再レビューが合意した。S1' は移動以外のキーまで 1 回分捨てる
  ので、r6 では退けたが、r7 で S1 の「一部だけ止めると後段へ流れる」問題が出たため、捨てる範囲を広げる代わりに組み合わせを
  無くす側を採る (§9.2 Q15)。

**S3 の形** (§3.3 に詳細、r7、r8 で固定キーの一覧を加えた): 終了の操作は 3 つ: 固定の Esc 経路 (`consume_fullscreen_raw_key`
の Esc、§1.723 の `consume_fixed_escape`)、`FsClose` (handler の消費位置 38694)、`FsBackToList` (同 39860)。専用 / 共有は、
(1) keymap の `binding_conflicts()` (`src/keymap.rs:9324`、`pub`) と、(2) 本書で確定する固定キーの一覧 (§3.3 の表) の両方で
決める。どちらかで重なれば共有。

- (1) `FsClose` / `FsBackToList` は、その操作が conflict の `action` か `other_action` に現れれば共有。固定の Esc 経路は、
  `reserved_kind == Some(EscapeNavigation)` の conflict のうち、その `action` が全画面の今の文脈で有効なものがあれば共有。
  修飾付きの Esc (Shift / Alt) との重なりは、§1.723 の取り込みを前提に同じ conflict で検出できる (r7 の再レビューの確認)。
  修飾なしの矢印は予約 (`PlainArrowNavigation`、8816 以下) なので、ここに出る。
- (2) 固定キーの一覧は keymap の外の chord で、handler が終了の操作より前に消費するもの (§3.3 の表)。警告は出ない。r9 で
  FX3 (固定の Ctrl+Y・Ctrl+Shift+Z) を加え、handler と呼び出す helper の全体をたどる手順で一覧を作り直した。
- (r9) 判定するのは行き先が `Continue(Ordinary)` のときだけ。メディアの文脈 (`Continue(Media)`) には、動画の
  `handle_video_input` (38286 から呼ぶ) の固定の Esc (シーク列・タイル表示のとき、63955-63963) と固定の Ctrl / Shift 付きの左右
  (タイル表示のとき、63785-63830)、音楽ビューの固定の左右 (38625・38634) など、状態で変わる固定の消費が多い。これらを一覧に
  加える代わりに、メディアの文脈では終了の操作を 3 つとも A で受けず、D の handler に任せる (§9.2 Q17)。
- 既定の割当では、(1) は空 (既定どうしは警告しない、9325-9329)、(2) とも重ならない (既定の `FsClose` = Enter、
  `FsBackToList` = Backspace、固定の Esc は一覧の chord と別)。したがって既定の割当では 3 つとも専用 (R20 (e))。
- 使う関数は `binding_conflicts()`・`effective_chords()` (`pub`) と `actions_can_overlap` (8595、`pub(crate)`) だけで、
  **keymap は変えない** (コードで確認)。`binding_conflicts()` は上書きが無ければ即座に空を返す。A は ROOT にキーの押下がある
  フレームでだけ求める。実装担当は上書きの多い設定で 1 回の時間を `perf::event` で測り、重ければ App に状態を足さずに設計担当へ
  返す。

---

## 3. 設計

### 3.1 型

```rust
// src/ui_fullscreen.rs
/// A が演出中の分岐に入ったフレームであることを表す (r10)。update のスタックで 1 フレームだけ生きる。
/// `after_viewer` は同じフレームに D が残っているときの宛先の照合 (A で閉じた・モーダル・embedded の静止画では None)。
/// 値が Some のフレームでは、D の位置の後に ROOT の残りの押下を排出する (§3.4)。旧 `context: egui::Context` は消す。
pub(crate) struct FullscreenRootFrameInput {
    after_viewer: Option<PresentationDestination>,
}

/// 全画面の描画 pass が ROOT pass へ返す結果。update のスタックで 1 フレームだけ生きる。
/// 描画の末尾の dispatcher (footer) まで含めた、そのフレームの受付の結果を表す (r4)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FullscreenViewerPassOutcome {
    /// `render_fs_body` が 1 回以上走った (描画の前の早い return で終わらなかった)。
    pub(crate) ran: bool,
    /// 描画の経路が変わった (`frame_path_changed`、例: embedded との切り替え)。
    pub(crate) path_changed: bool,
    /// 全画面の pass が終了を受け付けた。下の「終了の受付」の列挙のどれか。
    pub(crate) exit_accepted: bool,
    /// 全画面の pass が移動を受け付けた。下の「移動の受付」の列挙のどれか。
    pub(crate) navigation_accepted: bool,
}
```

「終了の受付」(`exit_accepted`) は次のどれか:

- `frame_exited` が立った (全画面の pass の中で閉じた。今の設定箇所は 29630・29639・29699・29933・30190・30331・32144)。
- footer の dispatcher (`handle_fs_navigation_with_render_perf`、32456-32470) へ `close_fs` か `close_to_page_list` を渡した。
  `frame_exited` を立てずに footer へ終了を渡す経路はこれだけある: 全画面のキーの終了 (`key_action.close`、30225-30227、
  `close_to_page_list` 30228-)、主ボタンのクリックの終了 (`click_close`、30296-30298)、コンテキストメニューの「閉じる」
  (`menu_result.close`、31795-31797)、viewport の close_requested (29886)、ページ一覧 (29925・30180・30327)、連続表示の終端
  (30520・30563)、スクリプト (32133)、ホイールの提案 (32439・32452)。
- pass の後に `pending_return_to_parent.is_pending()` が真。本から親一覧へ戻る終了は `pending_return_to_parent` を立てて
  `fullscreen_idx` を残す (`src/app.rs:86919-86929`、`FullscreenCloseRequestOutcome::ReturnAccepted`) ので、`fullscreen_idx` の
  有無では分からない。

「移動の受付」(`navigation_accepted`) は、今のスクリプトの検査 (36117-36122) が「移動は受け付け済み」と数える集合を正本にする
(r6、r5 への P2)。r5 の予算 (受付箇所の記録) はやめた (§2.1、r8 では S1')。式は今のまま 1 つの helper に移し、スクリプトの検査と
`outcome.navigation_accepted` の両方がそれを呼ぶ (同じ意味を 2 か所に書かない)。今の式は次の論理和:

- `action.navigation_already_accepted()` (21140): `has_navigation_request()` (21129、終了 `close`・`close_to_page_list` と移動の欄
  `page_nav`・`ctrl_nav`・`list_order_nav`・`sibling_nav`・`mouse_nav`・`jump_to`) または `page_transition != Unchanged`
- `frame.navigation_accepted`: そのフレームの全画面のキーの `navigation_already_accepted()` (30171)
- `continuation_committed` (継続の commit)
- `self.pending_return_to_parent.is_pending()` (親一覧へ戻る受付)
- `self.mouse_ring_nav.is_some()` (リングの移動)
- (r7 で `outcome` にだけ足す) 全画面の pass の間に、継続の枠が空から埋まった (`continuation_filled_by_pass`、下の表)

今の集合との差 (足し引き) は次の表だけ:

| 項目 | 今の集合 | `outcome.navigation_accepted` | 理由 |
| --- | --- | --- | --- |
| 評価する時点 | スクリプトの枠の時点 (32126 付近) | footer の dispatch の直前 (32455) と、その後の `pending_return_to_parent` | 足す。ホイール・クリックの提案 (32420-32453) はスクリプトの枠より後で移動の欄に入るので、同じ式を footer の直前の欄で評価し、論理和に加える。項目の種類は増えない |
| 終了 (`close`・`close_to_page_list`・`pending_return_to_parent`) | 入る | 入る (引かない) | `exit_accepted` と重なるが、D は先に `exit_accepted` を見て取りやめる (§3.4 の 2)。重なりは害が無いので集合を変えない |
| 評価による再配置・閉じる (`page_transition` の `Rebased` 39346・`Closed` 39337)、ページ一覧の入力 (37806) | 入る | 入る | 全画面の pass で評価により再配置したフレームは、ROOT の D を行わない (§3.4)。評価そのもの (全画面でも ROOT でも) は移動ではないので止めない。ROOT の D で評価が `Rebased` を返した場合は、同じ handler の呼び出しの中のスクリプトの移動を、今の検査 (`key_action.navigation_already_accepted()`、35973) が拒否する (今の挙動のまま、新しい記録は要らない) |
| 全画面の pass の間に、継続の枠が子によって空から埋まった (`continuation_filled_by_pass`、演出中の `page_turn_defer_*` による直接登録で、commit は無い) | 入らない | **入る (r7 で足す)** | 継続の先着の規則 (`barrier.rs:300-301`) は、ROOT の D の継続の登録は捨てるが、barrier の条件から外れる ROOT の移動 (Ctrl のフォルダ移動。dispatcher が 48073 で barrier の条件から外し、48234 のコンテキスト移動へ進む) は止めない (r6 への P1-1)。事実は、全画面の描画の関数の局所変数で、pass の入口と出口の「継続がある」(`PresentationState::Completing { continuation: Some(..) }`) を比べて求める (App に状態を足さない)。足すのは `outcome` だけで、全画面の pass のスクリプトの検査は今の集合のまま (全画面自身の挙動は変えない、§9.2 Q14 と同じ扱い) |
| 全画面の pass の、演出の無い分岐での直接の移動 (スタック移動の `stack_jump`、`filename_stack_ui.rs:2285-2300`) | 入らない | 入らない (足さない) | 演出の barrier が同じ pass の中で commit 無しに終わり、かつ全画面と ROOT の両方に同じフレームでキーが届いた場合だけ起きる (キーが 2 つの窓に同じフレームで届くのはフォーカスの移るフレームに限る)。起きたときは 2 回押したのと同じく 2 回動く。見開きずらし・ステップの演出の無い分岐は `page_nav` を立てる (35556、`spread_step.rs:99`) ので集合に入る。§9.2 Q14 |
| スライドショーのタイマーの移動 (footer の `slideshow_timer_pass`) | 入らない | 入らない (足さない) | 今のスクリプトの検査とそろえる。演出中のタイマーの移動は継続として登録され、上の先着の規則に従う |

- 各欄は、全画面の pass の局所変数・footer に渡す値・今の集合の式から写すだけで、新しい判定を足さない。子の pass がやり直し
  (`request_discard`) で 2 回走っても、どれか 1 回で立った欄は立ったままにする (論理和)。footer は描画の関数で 1 回だけ。
- 早い return (32201-32214 の `frame_path_changed || frame_exited`、`frame_snapshot` が無い場合) でも、それまでに立った欄を返す。
- 名前は案。`FullscreenRootFrameInput` は `DeferredRootFullscreenKeys` などへの改名も可 (実装担当の判断でよい)。

### 3.2 描画の関数

| 今 | r3 |
| --- | --- |
| `render_fullscreen_viewport(&mut self, ui)` (29191、F12 やテストが多数呼ぶ) | そのまま (戻り値 `()`)。中で下の関数を呼び、結果を捨てる |
| `render_fullscreen_viewport_with_root_input(&mut self, ui, root_input)` (29195) | `render_fullscreen_viewport_with_outcome(&mut self, ui) -> FullscreenViewerPassOutcome` に替える。ROOT の引数は無くなる |
| `begin_page_turn_viewer_frame(ctx, embedded, root_input)` (37039) | `begin_page_turn_viewer_frame(ctx, embedded)`。§1.4 の表のとおり ROOT の部分を消す |

`render_fullscreen_viewport` の呼び出し元 (`src/app/gamepad_input.rs:567` ほか、テストを含め多数) は変えない。

### 3.3 A: 全画面を描く前 (入力の段)

`fullscreen_root_input_for_frame` の演出中の分岐を次にする。

```rust
if self.fullscreen_idx.is_some() && !self.viewer_session_is_detached() && self.page_turn_barrier_active() {
    #[cfg(windows)]
    if self.fullscreen_embedded_still_active() {
        return (true, Some(FullscreenRootFrameInput { after_viewer: None })); // D は無い。排出は行う (r10)
    }
    let after_viewer = match self.handle_fullscreen_root_keys_before_viewer(ctx) {
        RootKeysBeforeViewer::Closed => None,     // A で閉じた。D は無い
        RootKeysBeforeViewer::Swallowed => None,  // モーダル表示中: ROOT 経路と同じく D は無い
        RootKeysBeforeViewer::Deferred => Some(self.page_turn_destination()),
    };
    // どの場合も「演出中のフレーム」として返す。排出は update の D の位置の後の 1 か所 (§3.4、r10)
    return (true, Some(FullscreenRootFrameInput { after_viewer }));
}
(self.handle_fullscreen_root_key_input(ctx), None)       // 演出の無いとき: 今と同じ
```

`handle_fullscreen_root_keys_before_viewer(ctx)` (名前は案。ctx はここでは本当に ROOT):

1. `fullscreen_idx` が無ければ `Closed`。
2. `any_modal_dialog_open_for_fullscreen_keys()` なら `Swallowed` (ROOT 経路 35872-35874 と同じ)。
3. 前段の振り分け `route = self.resolve_fs_key_prefix_route(ctx, fs_idx)` (下の「前段の resolver」) を求める。
   - `route.disposition` が `Terminal(..)` (別の UI・モードがそのフレームのキーを持ち、handler はそこで処理を終える) なら、終了キーを
     判定しない。前処理も行わない。キーは ROOT に残り、D の handler が同じ振り分けで前処理とその UI への引き渡しを行う
     (演出の無い経路でも、そのフレームではその UI がキーを持つ)。
   - `route.disposition` が `Continue(Media(..))` (r9) なら、終了キーを判定しない。前処理も行わない。キーは ROOT に残り、D の
     handler が演出の無い経路と同じ順で扱う (§2.1 の S3 の形、§9.2 Q17)。
   - `route.disposition` が `Continue(Ordinary)` なら、`share = self.fs_exit_binding_share()` (下の「専用と共有」)
     を求める。共有の終了の操作 (固定の Esc 経路・`FsClose`・`FsBackToList` のうち共有のもの) は判定しない。キーは ROOT に残り、
     D の handler が演出の無い経路と同じ順で扱う。
   - それ以外 (行き先が `Continue(Ordinary)` で、その終了の操作が専用) は終了キーを判定する。判定は、今の `begin_page_turn_viewer_frame` の終了キーのループの本体 (37133-37176) を
     新しい関数 `resolve_page_turn_exit_key(&mut self, input, fs_idx) -> Option<PageTurnExitKey>` に切り出し、全画面自身の
     判定と共用する。終了キーを消費したら、`route.prelude.dismiss_overflow_panel` のときはパネルを閉じてから (handler 37821-37831
     と同じ順) 結果を適用する。閉じる結果なら `Closed`。静止画の Esc が閉じずに表示の状態だけを戻した
     (`apply_still_reader_escape` が偽) なら、そのフレームの A はそこで終わり (今のループの `Continue` と同じ)。終了キーが無ければ
     前処理は行わない (D の handler が今どおり行う)。
4. 全画面の App 全体の所有 (`sidecar_restore_blocks_projected_context()`・`is_overlay_edit_mode_active()`・
   `capture_region_selection.is_some()`) が無く、ROOT の owner が keymap の操作を止めなければ `page_turn_pre_draw(ctx)`
   (前半は今の `owned_elsewhere` のうち App 全体の部分、後半は ROOT 経路 35880-35882 と同じ条件)。
5. `Deferred` を返す。

**前段の resolver** (r6、r5 への P2): 演出の無いときの ROOT 経路の handler (`handle_fs_key_input_with_operation`、37727-) は、
終了キーの消費 (`consume_still_reader_close_key` 38694、`FsBackToList` 39860) より前に、状態による早い return・前処理・
処理を続けるモードの分岐を通る。r5 の resolver は `Owned(..)` / `Proceed { dismiss_overflow_panel }` の 2 値で、(1) パネルを閉じた後に
範囲選択・編集・メディアへ進む場合の「閉じる」と「その先の行き先」を同時に表せず、(2) メディアのように処理を続ける文脈を、
処理を終える所有者と同じ `Owned` に入れていた (再生の操作の後も処理を続ける 38411)。r6 では前処理と行き先を別の欄に持つ。

```rust
// src/ui_fullscreen.rs (fullscreen の handler の内側の整理。名前は案)
/// handler の前段の、状態から決まる振り分け。副作用なし。handler と A が先頭で 1 回求め、同じ値で分かれる。
struct FsKeyPrefixRoute {
    prelude: FsKeyPrelude,
    disposition: FsKeyDisposition,
}
/// 行き先の前に行う前処理。行き先がどれでも行う。
struct FsKeyPrelude {
    /// オーバーフローのパネルが開いていて、そのフレームにキーの押下がある (37824-37831)。
    /// パネルはキーを持たないので、閉じた後に同じキーの処理を続ける。
    dismiss_overflow_panel: bool,
}
enum FsKeyDisposition {
    /// 別の UI・モードがそのフレームのキーを持ち、handler はそこへ渡して処理を終える (早い return)。
    Terminal(FsKeyPrefixOwner),
    /// handler は処理を続け、終了キーの判定 (38694) まで進み得る。
    Continue(FsKeyContext),
}
enum FsKeyPrefixOwner {
    NoDiscreteKey,          // 37783-37786
    Modal,                  // 37789-37792
    SeekStripPopup,         // 37795-37802: popup が Esc / 矢印 / Enter を持つ
    PageOverview,           // 37804-37808
    SlideshowSettingsFocus, // 37812-37818: スライドショー設定のフォーカスがキーを持つ
    CaptureRegion,          // 37856-37862: 範囲選択が Esc を持ち、戻る
    OverlayEdit(OverlayEditKind), // 37920-38143: 消しゴム・文字・隠蔽・ローカル調整・書き出しの切り抜き・SNS 分割
}
enum FsKeyContext {
    /// 通常の静止画の文脈。
    Ordinary,
    /// 動画・音楽ビュー・アニメーションの項目 (38153-38438)。メディアの操作が終了キーより先に消費されるが、
    /// handler は戻らずに処理を続ける (例: 38411)。
    Media(FsMediaKind),
}
// App のメソッド
fn resolve_fs_key_prefix_route(&self, ctx: &egui::Context, fs_idx: usize) -> FsKeyPrefixRoute;
/// 通常の静止画の文脈 (`Continue(Ordinary)`) での、終了の操作ごとの専用 / 共有 (r7、r9 で文脈を Ordinary に限った。
/// 下の「専用と共有」)。keymap の `binding_conflicts()` と固定キーの一覧の定数を読むだけ。
fn fs_exit_binding_share(&self) -> FsExitBindingShare;
```

- 振り分けの順は handler の今の順と同じ。37821 より前の `Terminal` に当たったら、前処理は無し (`dismiss_overflow_panel = false`)。
  37821 より後の `Terminal` (範囲選択・編集モード) は、前処理と組み合わさる (例: パネルが開いたまま範囲選択中に Esc なら、
  `{ dismiss_overflow_panel: true, Terminal(CaptureRegion) }`。handler は今どおりパネルを閉じてから範囲選択へ Esc を渡す)。
- handler は先頭で 1 回 `resolve_fs_key_prefix_route` を呼び、前処理は `route.prelude` で、各分岐の状態の条件は `route.disposition`
  との照合で分かれる。実行 (ズームの一時状態のリセット、パネルを閉じる、各モードの専用の handler、メディアの操作) は今の場所に残す。
  途中で状態を変える分岐 (ページ一覧の切り替え 37834-37843、パイプラインのデバッグキー 37851 など) は、変えた後すぐ戻るので、
  先頭で 1 回求めた値と食い違わない (実装担当が確かめる。食い違う分岐があれば設計担当へ返す)。
- `Terminal` に入れるのは、その分岐が実際に早い return をするものだけ。実装担当は各値について handler の分岐が戻ることを確かめ、
  戻らずに終了キーの判定へ進み得る分岐が見つかれば、`Continue` の文脈として扱い設計担当へ返す。
- `Media` は `Continue` だが、r9 では A は `Media` の終了の操作を判定しない (r8 までは専用なら判定していた)。動画の
  `handle_video_input` と音楽ビューは、状態 (シーク列・タイル表示・音楽ビュー) で変わる固定の Esc・左右を終了の操作より前に
  消費する (§2.1 の S3 の形)。`Media` は handler の振り分けとしてだけ働き、A は前処理も行わない。通常の新しい演出はメディアの
  項目では始まらない (`page_turn_view_eligible`、§9.2 Q17 の「対象外の範囲」)。既存の barrier が残る遷移で `Media` になり得るかは
  実装担当が確かめる (起きても起きなくても A の扱いは同じ)。
- r4 の表にあった「ROOT の前面 UI」「コンテキストメニュー」「IME」は、handler の前段の早い return ではない。終了キーの
  判定関数 (`consume_still_reader_close_key`) の中の条件 (`should_close_fullscreen_on_enter` の IME とコンテキストメニュー、
  `fullscreen_raw_key_permit` の owner) として A と handler で共用されるので、resolver には入れない。
- 共有のキー部品 (key_input・keyboard_input・keymap・`consume_key` の仕組み) には手を入れない。resolver が読むのは App の状態と
  egui の popup / memory / input だけ。

**専用と共有** (r7、設計担当の判断。r8 で固定キーの一覧を確定。r6 の「先取りの操作」と r5 の `exit_chord_contested` を置き換える。
§2.1 の S3):

```rust
// src/ui_fullscreen.rs (名前は案)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FsExitBindingShare {
    fixed_escape_shared: bool, // 固定の Esc と重なる割当が、今の文脈で有効な操作にある
    fs_close_shared: bool,     // FsClose が binding_conflicts() に現れるか、固定キーの一覧 (38694 より前) と重なる
    back_to_list_shared: bool, // FsBackToList が binding_conflicts() に現れるか、固定キーの一覧 (39860 より前) と重なる
}
```

**固定キーの一覧** (r8、r7 への P1-2。r9 で FX3 を加え、作り方を書き直した (r8 への P1-1)。handler (37727-39860) とそこから呼ぶ
helper の中で、行き先が `Continue(Ordinary)` のときに終了の操作より前に消費される、keymap の外 (`KeyAction` でない) の chord。
`Terminal` の行き先 (範囲選択の Esc 37857、編集モードの矢印・括弧・Esc・Ctrl+Z 37951・38064-38126) と `Continue(Media)` (動画・
音楽ビューの固定の消費、§2.1 の S3 の形) は A が判定しないので入れない):

| 記号 | chord | 消費する所 | 消費の位置 | 重なりを見る終了の操作 | 予約一覧 (`binding_conflicts`) で検出されるか |
| --- | --- | --- | --- | --- | --- |
| FX1 | Ctrl+Alt+Shift+D (修飾は 3 つを全部含む。`pipeline_debug.rs:104-118` は `ctrl && alt && shift` の egui event を消費) | パイプラインのデバッグキー (37851) | 38694 より前 | `FsClose`・`FsBackToList` (固定の Esc は chord が別なので重ならない) | されない (`RESERVED_BINDINGS` 8816 以下に無い) |
| FX2 | Shift+← / Shift+→ / Shift+↓ / Shift+↑ (`Chord::shift(矢印)`) | `consume_fixed_page_turn_chord` の Shift の別名 (38902-38977。←→ は常に、↓↑ はフラット読書でないとき。修飾なしの矢印で送れなかったときに試す) | 38694 より後、39860 より前 | `FsBackToList` だけ (`FsClose` は 38694 で先に消費される) | されない (予約の `GridRangeSelection` は一覧の文脈で、全画面の操作とは重ならない) |
| FX3 (r9) | Ctrl+Y / Ctrl+Shift+Z (`Chord::ctrl(Y)`・`Chord::ctrl_shift(Z)`。修飾の完全一致、`consume_owned_chord` 10875 と `matches_key_edge` 1272) | メタデータの Redo (`handle_meta_undo_keys` 39441 → `undo_ops.rs:369-377` → `EditHistoryKey::MetaRedo`、`keymap.rs:9827-9830`)。`edit_history_key_permit` が許せば、履歴が空でも消費する (消費の後に履歴を見る) | 38694 より後、39860 より前 | `FsBackToList` だけ | されない (`MetaRedo` は `KeyAction` ではない) |
| (参考) 修飾なしの矢印 ←→↓↑ | `Chord::key(矢印)` | 同じ 38907-38911 | 38694 より後 | — | される (予約 `PlainArrowNavigation`)。一覧に入れない |
| (参考) F12 など keymap の操作 | 既定の `ToggleDetachedViewerMode` (37904-37916)、`HelpShowContextShortcuts` (35886・`keymap.rs:9146`)、`FsZoomMode` の押し続けの edge (`update_fs_zoom_mode_keys` 37849) | keymap の操作 | 38694 より前 | — | される (`KeyAction` なので conflict に出る)。一覧に入れない |
| (参考) `FsCopyExif` の後の Copy / Cut | `handle_exif_copy_key` (39040、`ui_metadata_panel.rs:3315-3326`) は `FsCopyExif` (`KeyAction`) を消費したときだけ、egui の意味の event (`Copy` / `Cut`) を取り除く | — | 38694 より後 | — | chord の消費ではない (キーの event・native の押下は `FsCopyExif` の消費が扱う)。一覧に入れない |
| (参考) マウス・ブラウザの戻る / 進む | `take_pending_mouse_nav` (37740、`lib.rs:1054`) | — | 38694 より前 | — | keymap の chord ではない (process 全体の押下の溜め。`KeyName` にブラウザのキーは無い)。一覧に入れない |

- 判定は chord の一致で行う。FX1 は「キーが D で、修飾に Ctrl・Alt・Shift をすべて含む」chord を重なりとする (ほかの修飾が増えても
  消費されるので)。FX2・FX3 はその chord と等しい chord を重なりとする。発火の条件 (フラット読書か、編集履歴の許可があるか、履歴が
  空か) は見ずに、重なれば共有とする (共有の側に倒しても、D で演出の無い経路と同じ順になるだけ)。
- 一覧の正本は本書のこの表。実装では `FsExitBindingShare` を求める関数の中に 1 つの定数として置き、handler に keymap の外の
  固定の消費を足すときは、この表と定数を同時に直す (コメントで相互に参照する)。R20 (f) が定数の各行について「警告が空なのに共有に
  なり、D の handler で演出の無い経路と同じ結果になる」ことを検査する。R20 (g) は `KeyAction` の列挙なので、FX3 のような
  `KeyAction` でない消費は捉えられない。一覧に無い固定の消費は、R20 (h) の chord の総当たり (専用と判定した chord が、演出の無い
  経路の handler で実際にその終了の操作に届くか) で捉える。
- 一覧の作り方 (r9。r8 は handler の本体の検索だけで、helper の中の FX3 を見落とした):
  1. handler の本体 (37727-39860) で、`consume_key`・`key_pressed`・`consume_fixed_*`・`consume_owned_chord`・`consume_edit_history_key`・
     `input_mut`・`.events`・`claim_local_key`・`keys_down` を検索した。
  2. 同じ範囲で `ctx` を渡して呼ぶ App のメソッド (約 40 種) と keymap のメソッド (`consume_action` 系・`consume_first_action`・
     `consume_page_turn_action`・`consume_fixed_page_turn_chord`・`consume_edit_history_key`) を列挙し、各 helper の本体を 1 の語と
     `consume_action` 系・`pressed_action` で検索した。helper から先の呼び出しは、キーを消費した後の操作の本体で、キーを読む関数は
     見当たらなかった (2 段目以降は名前と本体の部分的な検索で、網羅はしていない。R20 (h) で補う)。
  3. 分類: `KeyAction` の消費 (conflict に出る)・固定の消費 (一覧へ)・読むだけ (38266 の矢印の有無、39220 のログ) に分けた。
     `Continue(Ordinary)` の経路で固定の消費は FX1・FX2・FX3 と予約の修飾なしの矢印だけだった。メディアの経路の固定の消費
     (`handle_video_input` 63785-63830・63884・63894・63955-63963、音楽ビュー 38625・38634) と `Terminal` の経路の固定の消費は、
     A が判定しないので一覧の外。handler の前の D の本体 (`handle_fullscreen_root_key_input_staged`) の `consume_context_shortcuts_help_key`
     (35886) は `KeyAction`。
  実装の時点でたどり直して増えていたら、一覧へ足す (設計担当へ報告する)。
- 既定の割当では FX1・FX2・FX3 と重ならない (既定の `FsClose` = Enter、`FsBackToList` = Backspace、`src/keymap.rs:7869-7870`)。
  既定の割当で共有になる終了の操作は無い。

- 求め方は §2.1 の「S3 の形」。`self.keymap.binding_conflicts()` を 1 回読み、`action` / `other_action` / `reserved_kind` を見る。
  conflict の種類 (`Hard`・`ActiveOverlap`・`TriggerMismatch`・`Reserved`、8720-8725) は区別せず、現れたら共有とする。
- `resolve_page_turn_exit_key` は `FsExitBindingShare` を受け、共有の操作の消費を飛ばす。今の `consume_still_reader_close_key`
  (36872-36920) は Esc と `FsClose` を 1 つの関数で消費するので、「固定の Esc を消費するか」「`FsClose` を消費するか」を引数で
  選べる形に分ける (fullscreen の関数の内側の整理。keymap・keyboard_input は変えない)。handler の経路は 3 つとも消費する (今と同じ)。
  `FsBackToList` の判定も同じく A では専用のときだけ。消費はその操作の今の関数 (固定の Esc は §1.723 の `consume_fixed_escape`、
  `FsClose` / `FsBackToList` は `consume_action`) を使い、chord 単位で消費する関数は要らない。
- 専用の終了の操作の chord は、割当でも固定キーでも、handler の中でその終了の操作より前に消費される chord と重ならない。
  A が先に受けても、その chord について演出の無い経路と同じ結果になる。
- **同じフレームに別の chord で届いたキーとの順** (r8、r7 への P2): 専用の終了キーと、handler の中で終了キーより前に消費される
  別のキー (例: 既定の F12 = `ToggleDetachedViewerMode`、37904-37916) が同じフレームに ROOT へ届いた場合、演出の無い経路では
  F12 が先に処理されて handler が戻り、閉じない。演出中は A が終了を先に解決して閉じる (F12 は処理されない)。これは Q5 の
  「終了を描画の前に先に解決する」から導かれる優先順で、利用者の方針として受け入れる (統括、2026-12-05)。R22 で固定する
  (§3.7 の 3、§9.2 Q16)。
- 例: `FsClose` と `ToggleAlwaysOnTop` を F24 に重ねた設定では `FsClose` だけが共有。`FsBackToList` を評価のキー (F6) に重ねると
  `FsBackToList` が共有。`FsBackToList` を Shift+← にすると、警告は出ないが FX2 と重なるので共有。`FsBackToList` を Ctrl+Y に
  すると、警告は出ないが FX3 と重なるので共有 (r9)。どれも D の handler が今の順で扱う。
- 残る差は §9.2 Q13。

ROOT の終了キーの判定は ROOT の owner で行う: `consume_still_reader_close_key` は
`keyboard_owner_for_pass(ctx).fullscreen_raw_key_permit()` と `keyboard_input_permits(ctx)` を ROOT の ctx で読む
(`src/ui_fullscreen.rs:36872-36920`)。ROOT の非テキストの `FocusedUi` では固定の Esc が通り、`TextInput` / `Modal` では
通らない (`src/keyboard_input.rs:494-509`)。ROOT の IME 中の Enter は `should_close_fullscreen_on_enter` の
`ime_input_active(ctx)` で止まる (36905-36911)。

**終了キーの native の押下** (r4、r3 への P2。r5・r6 でも同じ): 今の固定の Esc の消費 (`consume_fullscreen_raw_key`、
`src/keyboard_input.rs:559-569`) は egui の event だけを取り除き、native の押下 (`source_viewport = ROOT` の edge) は残る。
§1.723 (ce0514ada) は `consume_fixed_escape(ctx, viewport)` を足し、`consume_fullscreen_raw_key` の Esc をこれに通して、
egui で消費した固定の Esc と同じ viewport の native の押下も claim する。本件は §1.723 の取り込み後の master から始め、
`resolve_page_turn_exit_key` の Esc は (`consume_still_reader_close_key` → `consume_fullscreen_raw_key` を通じて)
`consume_fixed_escape(ctx, ROOT)` で消費する。本件で native の claim を別に書かない。`FsClose` / `FsBackToList` は keymap の
消費 (`consume_action`) を通るので、native の押下はそちらが扱う (今と同じ)。

`page_turn_pre_draw(ROOT)` は、ROOT の edge を `source = ROOT` の事実として観測する (`src/ui_fullscreen/page_turn.rs:1868-1886`)。
ROOT の owner が止めるときは事実を捨てる (1887-1891)。ROOT のフォーカスが外れた事実 (`focus_lost`) は、`source` が
表示先でないので演出を取り消さない (1904-1918)。今の `root_focus_loss_forwarding_cannot_cancel_the_child_turn` が
守っている性質は、そのまま成り立つ。

### 3.4 全画面の描画 pass と D (描いた後)

全画面の描画 pass (`render_fs_body`) は ROOT のキーを扱わない。全画面の pass の中の A (×・全画面自身の終了キー・
`page_turn_pre_draw(ctx)`)、B (継続の commit)、C (表示の捕捉)、全画面自身の残りのキーは今のまま。

update (`src/app.rs:106121-106124` 付近) を次にする。

```rust
let viewer_outcome = if should_render_main_fullscreen_viewport {
    self.render_fullscreen_viewport_with_outcome(ui)
} else {
    FullscreenViewerPassOutcome::default()
};
// ROOT pass に戻っている (ctx.viewport_id() == ROOT)。一覧のショートカット (106486)・一覧の部品 (106493) より前。
if let Some(root_turn) = fullscreen_root_input {
    if let Some(destination) = root_turn.after_viewer {
        self.handle_fullscreen_root_keys_after_viewer(ctx, destination, viewer_outcome);
    }
    self.drain_root_turn_keys(ctx); // 演出中のフレームの ROOT の残りの押下の排出。この 1 か所だけ (r10)
}
```

`handle_fullscreen_root_keys_after_viewer(ctx, destination, outcome)` (名前は案。r10 で、排出はここから外し update の 1 か所へ移した):

1. (r10 で削除。`after_viewer` が None のフレームではこの関数を呼ばない)
2. `!outcome.ran`・`outcome.exit_accepted`・`outcome.path_changed`・`outcome.navigation_accepted` のどれかなら、D を行わない
   (handler を呼ばない)。1 行ログ `[fs-key] source=root deferred keys dropped reason=...` を出す。そのフレームの ROOT の押下は、
   ほかの演出中のフレームと同じく下の「演出中のフレームの ROOT のキーの排出」で排出される (ここでは捨てない。r10)。
   - `exit_accepted`: 全画面の × などで閉じた、または終了を受け付けた (親一覧へ戻る受付で `fullscreen_idx` が残る場合を含む)。
     ROOT の B などは捨てる (「× が先」、不変条件 2)。
   - `path_changed`: 描画の経路が変わった。今の全画面の pass も同じ場合は以降のキーを処理せずに戻る (29633-29636)。
   - `navigation_accepted` (r8、§2.1 の S1'): 全画面の pass が移動を受け付けた (継続の commit・全画面の移動・全画面の継続の登録)。
     commit と追加の移動を重ねないため、そのフレームの ROOT のキーは読まない。失うものは §2.1 の表。
   - `!ran`: 演出中・非 detached・非 embedded で全画面の pass が走らないのは、まれな場合 (§2 の割り切り)。
3. `destination != self.page_turn_destination()` なら D を行わない (今の宛先の照合、29643 と同じ意味)。排出は 2 と同じく下の 1 か所。
4. D の本体を呼ぶ: `handle_fullscreen_root_key_input_staged(ctx, RootKeyStage::AfterViewer)`。
5. D で ROOT のキーを処理したら (本体が true を返し、キーの要約があった場合)、`ctx.request_repaint()` を 1 回要求する
   (§3.5)。

`handle_fullscreen_root_key_input` の本体を `handle_fullscreen_root_key_input_staged(ctx, stage)` に移し、
今の関数は `stage = RootKeyStage::Full` で呼ぶだけにする。段階の違いは 1 点だけ:

| 段階 | `page_turn_pre_draw(ctx)` (35880-35882) |
| --- | --- |
| `Full` (演出の無いとき、今の経路) | 行う (今と同じ) |
| `AfterViewer` | 行わない (A で行った) |

handler (`handle_fs_key_input_with_operation`) とスクリプトの枠 (`run_fullscreen_script_slot_for_action`) は、D でも演出の無い
経路と同じ引数で呼ぶ (r8。r6・r7 の `FsNavigationAdmission` と、38692・40222-40224・35973 の変更は撤去)。D が handler を呼ぶのは
全画面の受付が無いフレームだけなので、ROOT 内の要求の選択 (上書きの順・先に消費する consumer) は演出の無い経路と同じになる。

r3 の「`continuation_committed` なら `page_nav` と `jump_to` だけを捨てる」(消える描画中の ROOT 用キー処理 29676-29683 の
規則) から、r4 で「全画面の pass が受け付けた移動なら、ROOT の移動を全部捨てる」に広げた (§9.2 Q11、r4 の再レビューが方針に合意)。
r5 は受付箇所の予算で行って ROOT 内の優先順を変え、r6・r7 は handler の移動の入力だけを止めて後段の consumer へキーを流した。
r8 は、そのフレームの D を丸ごと行わない。

**演出中のフレームの ROOT のキーの排出** (r9 で追加、**r10 で 1 か所・1 つの規則に書き直し**。r9 への P1 2 件、統括の方針
「演出中に ROOT へ届いたキーは全画面が所有する」):

規則は 1 つ: A が演出中の分岐に入ったフレーム (`fullscreen_root_input_for_frame` が `Some(FullscreenRootFrameInput)` を返した
フレーム) では、ROOT の pass の中で D の位置が終わった時点 (update の、全画面の描画と D の直後) に、ROOT に残っているキーの押下を
全部、全画面が所有して排出する。A がどう処理したか (A で閉じた・モーダルで捨てた・embedded の静止画)、D を省いたか、D が走ったかで
分けない。ROOT のテキスト入力 (IME を含む)・モーダルが所有しているときだけ排出しない (不変条件 3b・4)。

r9 では「D を行わないフレームだけ、egui の押下の event を列挙して `claim_local_key` で捨てる」形で、A が閉じたフレームを外して
いた。r9 の再レビューで 2 つの流出が分かった: (1) egui の event の無い native だけの押下が残る。全画面の × で閉じたフレーム
(`exit_accepted`) では、全画面の終了の後に計算される `main_viewer_blocked` が偽になるので、native だけの F12 が一覧のショートカット
(`src/app/update_phases.rs:1022` の `ToggleDetachedViewerMode`) に読まれ、`toggle_detached_viewer_mode` が設定
`detached_viewer_enabled` を反転して保存する (`src/app.rs:98125-98126`)。(2) A が Enter で閉じたフレームの F12 (R22) も、同じく
後段で実行される。どちらも「理由ごとに捨てる / 捨てない」を分けたために残った穴なので、r10 は分岐を無くす。

update の呼び出し (§3.4 の上のコードの再掲):

```rust
if let Some(root_turn) = fullscreen_root_input {
    if let Some(destination) = root_turn.after_viewer {
        self.handle_fullscreen_root_keys_after_viewer(ctx, destination, viewer_outcome); // D (または D を行わない判定)
    }
    self.drain_root_turn_keys(ctx); // 排出はこの 1 か所だけ
}
// この後に一覧のショートカット (106486)・一覧の部品 (106493)・route_search_escape (106494) が続く
```

`drain_root_turn_keys(ctx)` (名前は案。状態を持たない):

1. ROOT の所有者を、handler が使うのと同じ判定で見る。`self.any_modal_dialog_open_for_fullscreen_keys()` (全画面の pass の中で
   開いたモーダルを含む、今の値) が真か、`self.keyboard_owner_for_pass(ctx)` (ROOT の pass で A のときに決まった値) が `Modal` か
   `TextInput { .. }` (`Focused`・`FocusRecovery`・`ImeComposing`・`PendingFocus` のどれでも) なら、何もしない。
2. それ以外なら、
   - native: 既存の `crate::key_input::consume_all_key_down_with_result(egui::ViewportId::ROOT, true, |_| true)`
     (`src/key_input.rs:5182-5191`、`pub`) で、ROOT を送り元とするそのフレームの押下の edge (自動繰り返しを含む) を全部取り除く。
     離しの edge は残る。
   - egui: `ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { pressed: true, .. })))` で、ROOT の
     `InputState.events` から押下の `Key` event だけを取り除く。離しの `Key` event は残す。
   - (r10 の再レビューの P2) r10 の下書きでは egui 側に `keyboard_input::claim_local_key` を使っていたが、これは同じキーの native の
     edge を押下・離しとも取り除く (`src/keyboard_input.rs:245`、`consume_key_edges` の述語が押下 / 離しを区別しない) ので、
     native の離しまで消えていた。egui 側は上の `retain` に替え、`claim_local_key` は使わない。
   native は `key_input` の既存の公開関数、egui は egui の `InputState` の直接の操作で、key_input・keyboard_input は変えない。
   native を egui の event の有無に依存せず排出するので、native だけの押下も残らない。
3. 排出しないもの (仕様): 文字の event (`Text`)・意味の event (`Copy` / `Cut` / `Paste`)・離しの event (egui の `Key { pressed: false }`
   と native の離しの edge)・押下中の状態 (`keys_down`) は触らない。
   - 意味の event を読むのは、テキスト入力 (1 で除いた所有者)、`handle_clipboard_shortcuts` (演出中は `fullscreen_root_key_handled`
     で止まる)、egui のラベルの文字選択 (`vendor/egui/src/text_selection/label_text_selection.rs:351`、選択中のラベルの文字を
     コピーする) (r10 の再レビューの P3 で訂正)。ラベルの文字選択がそのフレームの Copy / Cut を受けるのは、演出の無い経路と同じで、
     本書はそれを変えない (意味の event は全画面の操作ではなく、全画面の handler も取らない)。
   - これと別に、**押下の排出の保証**は「排出の後、update の後段で ROOT のキーの押下 (egui の押下の `Key` event と native の押下の
     edge) を読む処理は何も受け取らない」ことに限る (下の表)。意味の event を読む処理は、この保証の対象ではない。
4. 1 行ログ `[fs-key] source=root turn keys drained count=<n> kept_for=<所有者>` を出す (キーが無いフレームでは出さない)。

排出の後、update の後段で ROOT のキーの押下を読む処理 (下の表) は何も受け取らない。全画面の終了の後に `main_viewer_blocked` が偽に
なっても同じ。

| update の後段 (排出より後に ROOT のキーを読み得るもの) | 演出中 (r10) |
| --- | --- |
| グリッドのキー処理 `handle_keyboard` (フォルダペインのツリーの操作 `handle_folder_pane_keyboard`、`src/app.rs:62265`) とクリップボードの操作 | 排出より前 (入力の段) にあり、A が `fullscreen_root_key_handled = true` を返すので呼ばれない (`src/app/update_phases.rs:2536`・2542) |
| 一覧のショートカット `input_main_grid_shortcuts` (`src/app.rs:106486`、F12 は `src/app/update_phases.rs:1022`) | 排出の後なので押下が無い。全画面の終了の後 (`main_viewer_blocked` が偽) でも同じ |
| フォーカスの無い検索バーを Esc で閉じる `route_search_escape` (`src/app.rs:106494`、`src/app/pinned_search.rs:1400-1440`) | 押下が無い |
| 一覧の削除キー `handle_delete_key` (`src/app.rs:106567`、`pressed_action(GridDelete)` を読む) (r10 の再レビューの P3 で追加) | 押下が無いので止まる。全画面の終了の後でも同じ。追加の guard は要らない |
| 一覧の部品のうちフォーカスを持つもの (`render_main_bars`、`src/app/update_phases.rs:2556-2597`) | テキスト入力: 排出しないので届く。非テキストの部品: 押下が無い |
| テキストの欄の履歴の一覧の Esc (`take_escape`、`src/app.rs:106367`) とフォーカスのある検索の欄の Esc (`capture_search_escape_input`、106377) | 欄にフォーカスがあれば owner が `TextInput` なので排出せず届く。それ以外は押下が無い |
| メニューバーの描画 (`render_menubar`、`src/ui_main.rs:10850`)・ダイアログ | メニューバーはキーの押下を読まず、排出の後に押下を別の経路から戻す処理も無い (関数の末尾まで、r10 の再レビューが確認)。ダイアログが開いていれば所有者が `Modal` なので排出しない |

実装担当は、排出の位置から update の終わりまでに ROOT のキーの押下を読む処理がこの表のほかに無いこと (§7 の 6 (e))、embedded の
静止画のフレームで、排出の位置から embedded の早い return (`src/app.rs:106340` 付近) までに、embedded の全画面が読むべき ROOT の
押下が無いことを確かめる。あれば設計担当へ返す。

**演出の無い経路との差** (統括の指示。D が走ったフレームでも、D が読まなかったキーは排出される):

演出の無い経路では、全画面の handler (入力の段) が消費しなかった ROOT の押下は update の後段へ流れる。演出中 (r10) は排出される。
差が出るのは「全画面の handler が消費しない押下」で、かつ「後段にそれを読む処理がある」場合だけ:

| 全画面の handler が消費しない ROOT の押下 | 演出の無い経路での行き先 | 演出中 (r10) | 差の評価 |
| --- | --- | --- | --- |
| 全画面の操作に割り当たっていないキー (所有者が `ApplicationShortcut`) | 一覧のショートカットは全画面の間は `main_viewer_blocked` で止まる。`route_search_escape` は Esc だけを読み、Esc は全画面の handler が固定の Esc として消費する。行き先はほぼ無い (コードの読み) | 排出 | 差はほぼ無い |
| ROOT の非テキストの部品にフォーカスがある (`FocusedUi`) ときの Enter・Space・文字など (keymap の操作は `blocks_legacy_keymap_shortcuts` で止まり、handler は固定の Esc・矢印だけを消費する) | フォーカスのある部品 (ボタンなど) が受ける | 排出 (部品は受けない) | 差がある。演出中は ROOT にフォーカスが来るのはフォーカスの移るフレームで、そこで ROOT の非テキストの部品にもフォーカスがある組み合わせはまれ (コードの読み、未確認)。失うものは小さいと判断する |
| handler の前段で `Terminal` の所有者が残したキー (例: 静止画のシーク列の popup が開いていると Esc・矢印・Enter を残す、37795-37802) | ROOT の入力に残り、後段の `route_search_escape` まで届き得る (popup が全画面の子の viewport にあるときは、その popup は ROOT の event を読まない) | 排出 | 演出の無い経路のほうが後段へ流れる (フォーカスの無い検索バーを閉じ得る)。演出中は流れない。演出の無い経路の挙動は本件の範囲外 (憲法 §2-7) で、別件として報告する |
| A・D が閉じた / 一覧へ戻ったフレームの、同じフレームの別のキー (R22 の F12 など) | 演出の無い経路では handler が先に別のキーを処理して戻るので、そもそも閉じない (§3.7 の 3) | 排出 (閉じた後の一覧の操作にならない) | Q16 で受け入れた優先順 (終了が先) を後段まで保つ |
| 全画面の受付があり D を省いたフレームのキー | (演出の無い経路には無いフレーム) | 排出 | §2.1 の「S1' で失うもの」 |

失うものは「ROOT の非テキストの部品へのキーが、演出中のフレームでは届かない」ことで、まれな組み合わせに限られるので、止めずに
進める (統括の指示の「失うものが大きい場合は止める」には当たらないと判断した)。

### 3.5 1 フレームの遅れと repaint

- D は全画面を描いた後なので、D の結果 (ページ送り・評価・ズームなど) は次のフレームの描画に入る。利用者が了承済み。
- 次のフレームが来ることを保証するため、D で ROOT のキーを処理したら `ctx.request_repaint()` を 1 回要求する。
  演出の無いときの ROOT 経路は描画の前に処理するので、同じフレームで描かれて repaint が要らない。D の repaint は、
  結果を描画の後に適用するという構造から要るもので、症状を消すための追加の repaint ではない (§4)。
  既存の関数 (ナビゲーション等) が既に repaint を要求しているかは実装担当が確かめる。要求していても、処理の有無で
  決まる 1 回の要求は無害なので残す。

### 3.6 r1 の指摘が Q5 でどう満たされるか

ROOT のキーは、A も D も ROOT の pass の中で ROOT の ctx を渡して処理する。D は演出の無いときの ROOT 経路の handler
そのものなので、下の表の判定がそのまま働く。A は handler の一部 (終了キーの判定) だけを先に行うので、handler の前段の保護を
そのままは引き継がない (r3 への P1-2)。r5・r6 では、A は handler と同じ resolver (`FsKeyPrefixRoute`、r6 で前処理と行き先に分けた) で前段の振り分けを求め、
handler と同じ終了キーの判定関数を使う (§3.3)。`FocusedUi` の Esc は `fullscreen_raw_key_permit` で、IME とコンテキストメニューの
Enter は `should_close_fullscreen_on_enter` で、A と handler が同じ判定をする。共有の終了の操作 (重複割当) は、A は受けず handler の優先順に任せる (r7)。

| r1 の指摘 | 満たす今のコード |
| --- | --- |
| P1-1 ROOT の popup によるナビゲーションの止め | `fs_navigation_front_menu_presented(ctx)` (`src/ui_fullscreen/in_page_scroll.rs:546-555`) は、宛先 (全画面) が `ctx.viewport_id()` (ROOT) と違うとき、送り元 (ROOT) の前面 UI をまず確かめ、次に宛先の前面 UI を確かめる。D は ROOT の ctx でこの関数に届く (呼び出しは `src/ui_fullscreen.rs:37563`・38692・40224)。ROOT 経路の回帰テストが同じ性質を守っている (`src/ui_fullscreen/in_page_scroll/review_regression_tests.rs:149-162`) |
| P1-2 自動繰り返しと押し続け | `consume_page_turn_chord_inner` (`src/keymap.rs:10553`) が `classify_page_turn_input` (10754-10760) で、初めての押下は `Trigger`、自動繰り返しは `still_held` のときだけ `Trigger`、それ以外は `DroppedReleasedRepeat`。`still_held` は `page_turn_chord_held` (10762-10793) が ROOT の押し続けの許可 (`keyboard_input_permits(ROOT)` の `current_level`) と `key_held_via_os(ROOT, ..)` (11402-11412) で決める。D は ROOT の ctx を渡すので、ROOT 経路と同じ証拠で同じ結果になる。押し続けの記録 (`record_page_turn_edge_hold`、8276) も ROOT 経路と同じく ROOT の viewport に付く |
| P2-1 ROOT の非テキストの `FocusedUi` | A の `consume_still_reader_close_key` と D の `handle_fs_key_input_with_operation` が ROOT の owner を読む。`fullscreen_raw_key_permit()` は非テキストの `FocusedUi` で固定の Esc / 矢印を許し、`TextInput` / `Modal` では許さない (`src/keyboard_input.rs:494-509`、テスト 1127)。keymap の操作は `blocks_legacy_keymap_shortcuts()` で止まる。編集履歴は `edit_history_key_permit` (454-483、テスト 1054) が ROOT の popup / TextEdit で決める |
| P2-2 fixture で ROOT・子・兄弟の入力を一緒に準備する | §6.1 の fixture (r2 と同じ `set_test_routed_frame` に到着順の 1 本の列、子自身の event を viewport ごとに渡す map) を使う |

r2 の Q6 (押し続けの記録先の、演出の有無による差) は、D が ROOT 経路と同じ記録先 (ROOT) を使うので無くなる。
表示先の「押し続けで通し描画へ上げる」判定 (`fs_page_turn_input_held`、`src/ui_fullscreen.rs:32807-32895`) は、
ROOT で押し続けた場合は演出の有無に関わらず働かない (コードの読み、未確認)。演出の無いときと同じ。

### 3.7 §17.2 の順

| 段 | 今の設計の意図 (§17.2) | r3 |
| --- | --- | --- |
| 終了入力 | ×、ROOT の終了キー、全画面の終了キーを集めて解決 | ROOT の終了キーは入力の段 (A)。×と全画面の終了キーは全画面の pass の入口。どちらも継続の commit より前 |
| ROOT の事実の観測 | `page_turn_pre_draw(ROOT)` → `page_turn_pre_draw(全画面)` | 同じ順 (ROOT は入力の段、全画面は全画面の pass の入口) |
| 継続の commit (B)・表示の捕捉 (C) | 全画面の pass | 変えない |
| ROOT の残りのキー (D) | commit の後、全画面の捕捉の前 (同じフレームの描画に入る) | 全画面の pass の後 (次のフレームの描画に入る)。commit の後という条件は保つ |
| 全画面の残りのキー | ROOT の D の後 | 全画面の pass の中 (ROOT の D より前) |
| × と ROOT の B | × が勝つ | × で `exit_accepted` が立ち、ROOT の D を行わない |

変わる順は 3 つ (1・2 は同じフレームに ROOT と全画面の両方の入力がある場合、3 は同じフレームに ROOT へ 2 つのキーが届く場合):

1. ROOT の残りのキーと全画面の残りのキーの順が「ROOT が先」から「全画面が先」になる。
2. ROOT の終了キーが全画面の × より先に解決される。違いが出るのは、× が閉じる代わりに表示の状態を戻す場合
   (3D 写真・パノラマ、37099-37112) と、静止画の Esc が表示の状態だけを戻す場合が同じフレームに重なるとき。
   今の設計の意図では × が状態を戻してそのフレームを終える。r3 では ROOT の Esc が状態を戻した後に、全画面の × が
   閉じる。設計担当の判断に挙げる (§9.2 Q8)。
3. (r8) 同じフレームに ROOT へ、専用の終了キーと、handler で終了キーより先に処理される別のキー (例: 既定の F12) が届いたとき、
   演出の無い経路では別のキーが先に処理されて handler が戻り閉じないが、演出中は A が終了を先に解決して閉じる。Q5 の
   「終了を先に解決する」から導かれる優先順として受け入れる (統括、§9.2 Q16、R22)。

### 3.8 変更する関数・消すコード

| 場所 | 変更 |
| --- | --- |
| `FullscreenRootFrameInput` (21075) | `context` を消し、`after_viewer: Option<宛先>` だけにする。A が演出中の分岐に入ったフレームでは常に Some (r10) |
| 新 `FullscreenViewerPassOutcome` | §3.1 |
| `fullscreen_root_input_for_frame` (35828) | §3.3 |
| 新 `handle_fullscreen_root_keys_before_viewer` | §3.3 (A) |
| 新 `resolve_page_turn_exit_key` | 終了キーのループの本体 (37133-37176) を切り出し、ROOT の A と全画面の A で共用 |
| 新 `FsKeyPrefixRoute` と `resolve_fs_key_prefix_route` | §3.3 の前段の resolver (r5、r6 で前処理 `FsKeyPrelude` と行き先 `Terminal` / `Continue` に分けた)。handler の前段の分岐もこの結果で分かれる |
| 新 `fs_exit_binding_share` と `FsExitBindingShare` | §3.3 の専用と共有 (r7、r8 で固定キーの一覧を加え、r9 で FX3 を加えて文脈を `Continue(Ordinary)` に限った)。keymap の公開の `binding_conflicts()` と、本書の固定キーの一覧 (関数の中の 1 つの定数) を読むだけ |
| スクリプトの検査 (36117-36122) | 式を 1 つの helper に移し、`outcome.navigation_accepted` と共用する (§3.1) |
| `handle_fullscreen_root_key_input` (35851) | 本体を `handle_fullscreen_root_key_input_staged(ctx, stage)` へ移す。今の関数は `Full` で呼ぶだけ |
| 新 `handle_fullscreen_root_keys_after_viewer` | §3.4 (D の入口。`navigation_accepted` を含む取りやめの条件、r8。r9 で加えた捨てる処理は r10 で外し、update の排出の 1 か所へ移した) |
| 新 `drain_root_turn_keys` (名前は案) | §3.4 の「演出中のフレームの ROOT のキーの排出」(r9 の `drop_root_keys_owned_by_fullscreen` を r10 で置き換え)。所有者の判定 (モーダル・テキスト入力なら何もしない) と、既存の `key_input::consume_all_key_down_with_result` の呼び出しと、ROOT の `InputState.events` からの押下の `Key` event の除去だけ (離しは残す)。状態を持たない。update の D の位置の直後の 1 か所から呼ぶ |
| `render_fullscreen_viewport_with_root_input` (29195) | `render_fullscreen_viewport_with_outcome(ui) -> FullscreenViewerPassOutcome`。ROOT の引数を消す |
| `render_fs_body` の 29642-29691 | 消す |
| `begin_page_turn_viewer_frame` (37039) | ROOT の引数を消す。`root_permitted` と `&& !root_permitted` を消す。終了キーのループと `page_turn_pre_draw` は ctx の 1 回 |
| `src/app.rs` の update (106121-106124 付近) | §3.4 |
| `FsScriptEntry::ForwardedKey` (20968) | 生成元 (29659-29663) が無くなるので消す。ROOT のスクリプトは D の本体 (ROOT 経路の `run_fullscreen_script_slot_for_action`) で走る (§9.2 Q7) |

key_input・keyboard_input・keymap・in_page_scroll は変えない (利用者の判断)。

### 3.9 detached の述語・viewport の経路に触れる所・触れない所

- 触れる: `render_fullscreen_viewport_with_root_input` (改名) と `begin_page_turn_viewer_frame` は、メインの全画面と
  F12 の描画が共有する関数。F12 は今も ROOT の入力なしで呼ぶ (`render_fullscreen_viewport`、29191-29193) ので、
  消す ROOT の部分は F12 では元々通らない。戻り値が増えるが、F12 の呼び出しは捨てる。F12 の挙動は変わらない。
- 触れない: `viewer_session_is_detached()` / `_or_switching()` などの述語、`show_viewport_immediate` の id と builder、
  viewport の生成・破棄・寿命、placement、HWND の登録、root→detached を拒否する routing、`DetachedWindowRuntime`、
  App・bundle の欄。`fullscreen_root_input_for_frame` の `!viewer_session_is_detached()` の条件はそのまま。

---

## 4. 憲法 §2 との照合

1. rect 一致捕捉に条件を足さない: 触れない。
2. geometry 由来の host_lost を recreate のきっかけにしない: 触れない。
3. App に detached 用の bool / Option を足さない: 足さない。ROOT から D への値 (`FullscreenRootFrameInput`) と全画面から
   ROOT への結果 (`FullscreenViewerPassOutcome`) は update のスタックで 1 フレームだけ生きる。
4. placement の新しい保存先・同期経路を作らない: 触れない。
5. 時間窓で競合を吸収しない: 使わない。D を行うかは、同じフレームの全画面の pass の結果と宛先の一致で決める。
   押し続けの判定は既存の ROOT 経路の材料のまま。
6. 実機の新症状にヒューリスティックを入れない: 該当なし (コードの読みとテストで直す)。
7. 指示書に無いものを直さない: §1.896、ROOT で押し続けたときの通し描画 (§3.6 末尾) には触れない。
8. 既存の detached テストを削除・弱体化しない: 消すテストは無い。本番と違う形 (Context を 2 つ作る) で ROOT 転送を
   組み立てている 4 本は、本番の形 (共有 Context) と r3 の呼び出しの順へ組み立てを直す。期待値は変えない
   (§6.3。変わる場合は止めて報告。ClaudeCode の確認を取る)。
   `operation_script_owner_all_entries_defer_until_tail_and_dispatch_navigation_once` は、消す variant (`ForwardedKey`) を
   回す対象から外す (§6.3、§9.2 Q7)。

BA との対応: 「viewport の identity を別のもの (Context の clone) で代用した」という点で BA-4 の系統に近い。
ただし detached 固有の経路ではなく、メインの全画面の ROOT→子の転送の不具合。

症状パッチではなく構造的修正だと言える根拠:

- 根本原因 (共有 Context の clone を「ROOT の入力」の代わりに子の pass へ渡していたこと) を、渡すこと自体をやめて
  取り除く。ROOT のキーは、ROOT の入力を正しく読める唯一の場所 (ROOT の pass) で処理する。
- 持ち主を 1 つにする: ROOT のキーの処理は `handle_fullscreen_root_key_input_staged` の 1 本 (演出の有無は段階の引数
  だけ) と、全画面と共用する終了キーの判定 `resolve_page_turn_exit_key` だけ。全画面の pass は ROOT のキーを持たない。
- 判定の正本を 1 つにする: 演出中と演出の無いときで、ROOT のキーの所有・押し続け・前面 UI の判定が同じ関数になる。
- 判定の仕組みを足さない (r8): 全画面の受付による ROOT の移動の止めは、D の入口の取りやめの条件に 1 項を加えるだけで、
  handler の中に判定や記録を置かない。「全画面の受付」の意味は今のスクリプトの検査の集合を共用する。
- 所有者を 1 つにする (r9、r10 で 1 か所に): 演出中に ROOT へ届いたキーは全画面が所有する。演出中のフレームの残りの押下の排出は、
  その所有の帰結としての消費で、既存の入口 (`consume_all_key_down_with_result`) と egui の押下の event の除去を使う。排出は update の
  1 か所・1 つの規則で、A・D の結果ごとの分岐を持たない。後段の consumer ごとに条件を足す (例: `route_search_escape` に「演出中なら」を加える) ことはしない。
  捨てたこととその理由はログに出す (黙った fallback ではない)。
- guard・遅延・再試行・一括 reset・silent fallback を足さない。D の `request_repaint` は、利用者が了承した
  「結果は次のフレームに描かれる」構造の一部 (結果を描画の後に適用するので、次のフレームが要る) で、症状を隠す
  追加の repaint ではない。全画面の pass が走らなかった場合の D の取りやめは、ログを出す割り切り (§2) で、黙った
  fallback ではない。
- 消す 3 か所は本番では無効か重複だった (§1.4)。r1 の独立レビューは「ROOT の所有境界で処理し、既存のフレーム内の
  引数で運ぶ」方針を構造的修正と認めた。r3 では運ぶものが結果に変わったので、改めて合意を取る。

---

## 5. 見え方・操作の変化と永続データ

利用者の判断の範囲に入る変化:

- 演出中に ROOT のフォーカスで押したキー (Esc・Enter・ページ送り・B など) が、演出の無いときの ROOT 経路と同じ
  判定で全画面の操作として効く。ROOT の popup が開いていればナビゲーションは効かず、ほかの操作は効く。
  ROOT の非テキストの部品にフォーカスがあれば、固定の Esc / 矢印は効き、keymap の操作は効かない。
- ROOT の終了キーは、そのフレームで全画面を閉じる (A は描画の前)。
  ただし別の UI がキーを持つ状態 (ROOT のシーク列の popup・ページ一覧・編集モードなど) では、A は受けず D の handler が
  その UI へ渡す (演出の無いときも、そのキーでは閉じない)。オーバーフローのパネルは閉じてから閉じる。終了の操作が共有 (割当の設定か固定キーの一覧で
  ほかの操作と chord が重なる) のときは、D の handler の優先順に任せる (結果は演出の無い経路と同じで、処理されるのが継続の
  commit の後になる。r7、§9.2 Q13)。メディアの項目 (動画・音楽ビュー・アニメーション) では、終了の操作も D の handler が扱う
  (r9、§9.2 Q17)。通常の静止画で重複していない終了の操作は常に A で処理する。
- 全画面の pass が移動を受け付けたフレーム (主に継続の commit のフレームと、全画面が継続を登録したフレーム) に ROOT で押した
  キーは、専用の終了の操作 (A で処理) を除いて効かない (移動以外のキーも 1 回分。r8、§2.1 の S1'、§9.2 Q15)。
- 演出中のフレームに ROOT で押したキーのうち、全画面の操作として処理されなかったものは排出され、後段のアプリ操作には届かない
  (例: 検索バーを残して閲覧中に、そのフレームの Esc で検索バーが閉じることは無い。演出中に Enter で閉じたフレームの F12 で
  別窓の設定が切り替わることも無い)。ROOT のテキストの欄・IME・ダイアログが持つキーは今どおりそこへ届く。ROOT の非テキストの部品
  (ボタンなど) にフォーカスがある場合の Enter などは、演出中のフレームでは届かない (r10、§3.4 の「演出の無い経路との差」)。
- ROOT の残りのキーの結果は 1 フレーム遅れて描かれる (了承済み)。
- ROOT で押したキーで、演出が終わる・切り替わる (`page_turn_pre_draw(ROOT)` が ROOT の押下を事実として見る)。
- ROOT で押し続けたページ送りは、演出の無いときの ROOT 経路と同じく自動繰り返しで進む。

同じフレームに ROOT と全画面の両方の入力がある場合の順の違い (§3.7) は、§9.2 Q8 で判断を求める。

リリース済みの永続データ: 影響なし (設定・DB・キャッシュの形も意味も変えない)。

公開文書: `htdocs/mimageviewer/manual/fullscreen.html` と `settings.html` の演出の説明を照合した。
従来は演出中にメインへ届くキーの説明が無かったため、`fullscreen.html` に専用終了キーの優先、残りの操作の 1 コマの遅れ、
同時に切り替えが確定した瞬間の入力の省略、文字入力・ダイアログの保持を追記した。版番号と実装用語は書かない。

---

## 6. テスト

### 6.1 共有 Context の形を本番と同じに回す方法

本番の形は「1 つの `egui::Context` を ROOT と全画面の viewport が共有し、全画面は ROOT pass の中の
`show_viewport_immediate` から、同じ Context の入れ子の `run_ui` で描かれる」(§1.3。r1 の独立レビューが本番と一致と確認)。
既存の例: `src/app/multiwindow_scenario_tests.rs:723-760` の `ScenarioDriver`、`src/ui_fullscreen/front_popup_input_tests.rs:2068-2094`。

```rust
// 骨子 (名前は案)。src/ui_fullscreen/page_turn/input_regression_tests.rs に置く
// (ready_wheel_viewer / accept_actual_wheel / draw_current がそこにある)。
struct SharedImmediateFrame {
    ctx: egui::Context,                                                     // これ 1 つだけ
    child_events: Rc<RefCell<HashMap<egui::ViewportId, Vec<egui::Event>>>>, // 子自身の egui の event
    child_passes: Rc<RefCell<Vec<(egui::ViewportId, Option<bool>)>>>,
    discard_first_child_pass: Rc<Cell<bool>>,
}

/// そのフレームの native の入力。ROOT・表示先・兄弟の edge を到着の順のまま 1 本の列で渡す。
struct FrameKeys {
    edges: Vec<KeyEdge>,           // source_viewport に ROOT / 表示先 / 兄弟を入れる。押下と離しを混ぜてよい
    active: Vec<egui::ViewportId>, // edge が無くても frame-active にする viewport
}

impl SharedImmediateFrame {
    fn install(ctx: &egui::Context) -> Self {
        ctx.set_embed_viewports(false);
        // 本番と同じ: renderer は受け取った ctx (= 同じ Context) で入れ子の run_ui を呼ぶ。
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let child = viewport.ids.this;
            let mut raw = egui::RawInput { viewport_id: child, focused: false, screen_rect: .., ..Default::default() };
            raw.events = child_events.borrow_mut().remove(&child).unwrap_or_default();
            raw.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { focused: Some(true), .. });
            raw.viewports.insert(child, egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT), focused: Some(false), ..
            });
            ctx.run_ui(raw, |ui| {
                passes.borrow_mut().push((ui.ctx().viewport_id(), ui.input(|i| i.viewport().focused)));
                if discard.replace(false) { ui.ctx().request_discard("test: replay the child pass"); }
                (viewport.viewport_ui_cb)(ui);
            }).drop_without_applying_deltas();
        });
        ..
    }

    /// ROOT pass。update_frame と同じ 3 つの呼び出しを、同じ順で同じ pass の中で行う。
    fn root(&self, app: &mut App, root_events: Vec<egui::Event>, keys: FrameKeys) -> FullscreenViewerPassOutcome {
        // set_test_frame_for_viewport は frame を 1 つの viewport の入力で置き換え source も書き換える
        // (src/key_input.rs:5265-5283) ので使わない。set_test_routed_frame は各 edge の source を保つ (同 5285-5305)。
        crate::key_input::set_test_routed_frame(keys.edges);
        for viewport in keys.active { crate::key_input::add_test_frame_active_viewport(viewport); }
        let mut raw = egui::RawInput { viewport_id: egui::ViewportId::ROOT, focused: true, events: root_events, .. };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(true);
        let mut outcome = FullscreenViewerPassOutcome::default();
        self.ctx.run_ui(raw, |ui| {
            assert_eq!(ui.ctx().viewport_id(), egui::ViewportId::ROOT);
            let (handled, root_turn) = app.fullscreen_root_input_for_frame(ui.ctx()); // A (本番の関数)
            assert!(handled);
            outcome = app.render_fullscreen_viewport_with_outcome(ui);                // 全画面の pass
            assert_eq!(ui.ctx().viewport_id(), egui::ViewportId::ROOT);              // ROOT へ戻っている
            // D と排出 (本番の update と同じ順。r10。update の該当部分を 1 つの関数に切り出し、それを呼んでもよい)
            if let Some(root_turn) = root_turn {
                if let Some(destination) = root_turn.after_viewer {
                    app.handle_fullscreen_root_keys_after_viewer(ui.ctx(), destination, outcome);
                }
                app.drain_root_turn_keys(ui.ctx());
            }
        }).drop_without_applying_deltas();
        outcome
    }
}
```

守ること:

- ROOT 用に 2 つ目の `egui::Context` を作らない。`FullscreenRootFrameInput` を手で組み立てない (欄は private)。
- ROOT のキーは、本番と同じく native の edge (`source_viewport = ROOT`) と egui の `Event::Key` の両方で入れる。
- ROOT・表示先・兄弟の edge は `set_test_routed_frame` に到着の順のまま 1 本で渡す。子自身の egui の event は
  `child_events` で表示先へ渡す。
- 押し続けの状態は合成入力のタイムライン (`arm_test_synthetic_input` / keymap のテストの `arm_held_right_for_test`、
  `src/keymap.rs:16830-16857`) で作る。テストでは OS の押下を読まない。
- 演出の状態は `ready_wheel_viewer(&ctx, false, mode)` と `accept_actual_wheel` で全画面の viewport に作る。前提として
  `page_turn_barrier_active()`、`!fullscreen_embedded_still_active()`、`page_turn_destination().viewport == fullscreen_viewport_id()`
  を assert する。
- 兄弟の別窓は `build_window_context_for_test` (例 `src/ui_fullscreen/in_page_scroll/review_regression_tests.rs:189`)
  か multiwindow の fixture で作り、その viewport の edge を同じ列に入れる。
- `set_immediate_viewport_renderer` は thread local。各テストの中で入れる。`lock_test_input()` と最後の
  `clear_test_frame()` を既存のテストと同じく使う。
- 1 本は update の全体 (`eframe::App::logic` + `ui`) を通す: `ScenarioDriver::root_with_events` か
  `eframe::HeadlessEpiIntegration` (`src/app/tests/archive_inner_book_s1.rs:2513-2545`)。この場合 edge は到着の順に
  `enqueue_test_pending_edge` (`src/key_input.rs:5258`) で入れる。update の中で A と D の間に入る処理 (ゲームパッド・
  detached の管理) を含めて、本番の順で通ることを確かめる。

### 6.2 新しいテスト

再現 (修正前に落ちる形):

- R1 `root_escape_during_turn_closes_the_viewport_viewer_in_shared_context`: 演出中、ROOT にフォーカス、全画面にフォーカス
  無し。ROOT に Esc (edge + event)。期待: A で `fullscreen_idx == None`、A の戻り値の `after_viewer` が None (r10)、全画面の pass は
  `ran == false`。ROOT の Esc の native の押下が frame に残っていない (§1.723 の `consume_fixed_escape` が claim する。
  §1.723 の取り込み前の基点ではこの期待は成り立たないので、実装は取り込み後の master から始める)。Enter (`FsClose`) で閉じる
  場合も同じ期待を、keymap の消費で確かめる。
- R2 §1.363 段 3 で消したテストの復活: `operation_script_media_same_context_root_forwarding_reaches_child_owner_tail`
  (adc256441 で追加、13558102f で削除)。消した版は全画面に `focused: Some(true)` を与え ROOT のキーを egui の event
  だけで入れていたので、本番の形 (ROOT にフォーカス、全画面に無し、edge あり) に直す。r3 ではスクリプトが ROOT の D で
  走るので、名前と期待を「ROOT の D と子フォーカスで、スクリプトの実行が各 1 回、後処理と移動の扱いが一致」に合わせる (名前の案:
  `operation_script_media_same_context_root_keys_run_script_after_viewer_pass`)。
  設計担当の判断 2026-12-06: 子フォーカスの master でも同じ移動が消える既存問題があるため、R2 は ROOT と子の結果の一致を検査する。共有 barrier とスクリプトの識別子の問題の修正は §1.897 の範囲外で、master の §1.1003 (275b9a7c9) として起票済み。根拠は §10.7。

r1 の指摘の回帰:

- R3a ROOT に popup を開いた状態 (`review_regression_tests.rs:149-162` と同じ作り方) で、演出中に ROOT の→ / K。
  ナビゲーションは起きない (`fullscreen_idx`・`fs_pan` が変わらない)。
- R3b 同じ状態で、ナビゲーションでない今許可されている操作 (例: 評価のキー、ズーム) は効く。
- R3c popup を閉じた後の同じ ROOT の→は効く。
- R3d 表示先の popup の止めは今どおり: 表示先に popup があれば ROOT の→も止まる。
- R4a 初めての押下だけのフレーム: ROOT の→ (repeat=false)。ページ送りが 1 回 (結果は次のフレームの描画)。
- R4b 自動繰り返しだけのフレーム + 押し続け: R4a の次のフレームで ROOT の→ (repeat=true)、合成のタイムラインで押された
  まま。ページ送りが 1 回 (`AutoRepeat`)。押し続けの記録は ROOT の viewport に付く (演出の無いときと同じ)。
- R4c 自動繰り返しの後に同じフレームで離し: `DroppedReleasedRepeat`、ページ送り無し。
- R4d 自動繰り返しだけのフレームで ROOT にフォーカスが無い: 捨てる。
- R4e 比較: R4a〜R4d を演出の無いときの ROOT 経路で行い、ページ送りの回数と `PageTurnConsumeResult` の種類が演出中と同じ。
- R5a ROOT の非テキストの `FocusedUi`: 演出中の ROOT の Esc で閉じる (A)、ROOT の矢印でページ送り (D)、keymap の操作
  (例 B) は効かない。演出の無いときの ROOT 経路と結果が同じ。
- R5b 同じ状態で編集履歴のキー: ROOT の popup が無ければ許可、あれば拒否。
- R5c ROOT の owner が `TextInput` / ROOT の IME 入力中: 全画面は変わらず、ROOT の edge と event は ROOT の処理に残る。
  モーダル表示中は `Swallowed` で `after_viewer` が None (r10)。どちらも D の位置の後の排出は何もしない (所有者がテキスト入力・モーダル)。

順・回数・寿命:

- R6 1 回だけ: 演出中に ROOT の→ 1 回で移動はちょうど 1 回。同じフレームで全画面の pass が継続を commit したら
  (`outcome.navigation_accepted`)、ROOT の→は読まれず、D の位置の後の排出で取り除かれる (r10。排出の後に ROOT の `InputState.events`
  と ROOT の edge に→が無い)。
- R7 子のやり直しの pass: 子の最初の pass に `request_discard` を出させる (`discard_first_child_pass`)。`outcome` の
  `navigation_accepted` は 1 回目で立ったまま。ROOT の D は 1 回だけ走り、ROOT の移動は読まれない。
- R8 × が先: 演出中に ROOT の B (ブックマーク) と全画面の HUD の × が同じフレーム。`outcome.exit_accepted`、D は走らず、
  ブックマークの要求は増えない (`page_turn_actual_close_widget_release_wins_before_continuation` の HUD の準備を流用)。
- R9 混在するフレーム: ROOT の→押下、表示先の B 押下 (表示先の edge + event)、ROOT の→離しを到着の順に 1 本で入れる。
  表示先の B は全画面の pass で 1 回、ROOT の→は D で 1 回。全画面の pass の後も ROOT の edge と event が残っている
  (全画面の pass が ROOT のキーを消費しない) ことを、D の直前の検査点で確かめる。
- R10 宛先の不一致: 全画面の pass の入力で F12 へ移る (宛先が変わる) 場合は D を行わない。ROOT のキーはどの viewer にも効かず、D の位置の後に排出される (r10)。
- R11 全画面の pass が走らない場合: `outcome.ran == false` で D を行わず、ログを 1 行出す。
- R12 次のフレーム: D でページ送りした後、`ctx.has_requested_repaint()` が真。次のフレームの全画面の描画が新しいページを
  描く (`draw_current` の receipt で確かめる)。
- R13 終了キーの判定の共用: `resolve_page_turn_exit_key` を ROOT の ctx と全画面の ctx で呼び、それぞれの owner の許可で
  結果が決まる (ROOT の `FocusedUi` で Esc が通り、全画面の `TextInput` で通らない、など)。

終了の受付・移動の受付 (r4、r3 への P1-1):

- R16 `frame_exited` を立てずに footer へ終了を渡す経路 + ROOT の B (r5、r4 への P2): 演出中、全画面のコンテキストメニューの
  「閉じる」(`menu_result.close`、31795-31797) で終了する。同じフレームに ROOT に B。2 つの場合を分ける:
  (a) 通常の画像フォルダの全画面: footer の後に `fullscreen_idx == None`、`frame_exited` は偽のまま、`outcome.exit_accepted`、
  D は走らず、ブックマークの要求は増えない。
  (b) 本 (ZIP / PDF などのコンテナ) の全画面で、親一覧へ戻る終了になる場合: `pending_return_to_parent.is_pending()`、
  `fullscreen_idx.is_some()` のまま、`outcome.exit_accepted`、D は走らず、ブックマークの要求は増えない。
  同じ (a)・(b) を、全画面のキーの終了 (`key_action.close`、30225-30227) と主ボタンのクリックの終了 (`click_close`、30296-30298)
  でも行う (どれも `frame_exited` を立てない)。
- R17 全画面の移動の受付 + 移動を含む ROOT のスクリプト: 全画面の pass が通常の入力で移動を受け付ける (例: 全画面のホイールか
  全画面の→で `page_nav` を footer へ渡す) のと同じフレームに、ROOT に移動を含むスクリプトのキー (例: `["FsZoomIn","FsPageNext"]`
  を割り当てた枠)。期待 (r8 で確定): `outcome.navigation_accepted`、ROOT の D は行われず、スクリプトは実行されない (ズームも
  実行されない。D を行わないので検証まで進まない)。移動は全画面の 1 回だけ。ホイールの移動は footer の直前の評価 (§3.1 の表の
  1 行目) で数えられることも確かめる。同じスクリプトを全画面の受付の無いフレームで押した場合は、演出の無い ROOT 経路と同じ結果。
- R17b 移動の入力の組み合わせ (r6、r5 への P1。(iv) を足した。r8 で S1' に合わせて期待を直した)。入力の種類: 通常のページ送り
  (→)・見開きずらし・見開きステップ・スタック移動 (フラット読書ビューの Shift+↓)・Home。
  (i) 全画面の pass がこれらのどれかを `page_nav` などの欄で受け付けた (継続の commit は無い) 同じフレームに、ROOT がこれらのどれか:
  `outcome.navigation_accepted`。ROOT の D は行われず、ROOT のキーは読まれずに排出される (r10。排出の後に ROOT の `InputState.events` と ROOT の edge に無い)。継続の登録、
  見開きの組み合わせ (spread shift の anchor・`adjust_spread_target`・spread step の開始位置)、スタックの位置、`fullscreen_idx`、
  履歴が、全画面の移動だけを反映している。
  (ii) 全画面の pass の commit で演出が終わったフレーム (`continuation_committed`) に、ROOT が同じ入力: `set_live_spread_shift`・
  `set_spread_step`・`stack_jump`・`open_fullscreen_from_fs_navigation` が ROOT の D から呼ばれない。
  (iii) 全画面の pass が見開きずらし・ステップ・スタック移動 (欄を立てずに継続を直接登録する経路) で受け付け、commit は無い場合:
  `outcome.navigation_accepted` は真 (r7、`continuation_filled_by_pass`)。同じフレームの ROOT の (a) 同じ種類の移動、(b) Ctrl の
  フォルダ移動 (`FsCtrlNavNext` / `Prev`。dispatcher の barrier の条件の外、48073・48234) の入力は読まれない。継続が全画面の要求の
  まま (行き先・`operation_id`・intent) で、(b) ではコンテキストの移動 (フォルダの切り替え・履歴) が起きないことを確かめる。
  逆に、継続の枠が pass の前から埋まっていた (前のフレームの登録) 場合は `continuation_filled_by_pass` が立たないことも確かめる。
  (iv) 全画面の受付が無いフレームに、ROOT に複数の移動の入力 (→ と ← を同じフレーム、→ と見開きずらし、→ とスタック移動、
  → と Home): ROOT の D の handler が返す `FsKeyAction` の移動の欄と `navigation_operation` (`operation_id`)、継続に登録された
  行き先と `operation_id` が、演出の無い ROOT 経路で同じ入力をしたときの handler の結果と一致する (今の上書きの順、40504・37492、
  がそのまま働く)。比べる点は handler の戻り値と `navigation_operation` にそろえ、演出の有無で違う footer の後の処理 (直接の移動か
  継続の登録か) は、行き先と `operation_id` の一致で照らす (実装担当が比較点を決めて固定する)。
- R17d Q14 の限定の例外の固定 (r7、r6 の再レビューの指示): 演出の barrier が全画面の pass の中で commit 無しに終わり、同じフレームに
  全画面のスタック移動 (演出の無い分岐の `stack_jump`) と ROOT の→が届いた場合、両方が適用される (2 回押したのと同じ。全画面の
  `stack_jump` の行き先から ROOT の→がもう 1 段進む)。今の判断 (Q14) の挙動として固定する。
- R17c 終了・親一覧への帰還・評価による再配置とスクリプト (r6、r5 への P2):
  (a) 全画面の pass で評価を変えて今の項目が一覧から外れ (`Rebased`)、同じフレームに ROOT に→と、移動を含むスクリプトのキー:
  `outcome.navigation_accepted` (`page_transition` は集合に入る)。ROOT の D は行われず、→もスクリプト (移動でない部分を含む) も実行されない (r8)。
  (b) ROOT の D で評価を変えて `Rebased` になり、同じ handler の呼び出しにスクリプトの移動: 評価と再配置は行われ、スクリプトの移動は
  今の検査 (`key_action.navigation_already_accepted()`) で拒否される。演出の無い ROOT 経路で同じ操作をした結果と一致する。
  (c) 全画面の pass の終了 (全画面のキーの終了、コンテキストメニューの「閉じる」) + ROOT のスクリプトのキー: D は走らず、ROOT の
  スクリプトは実行されない。
  (d) 本の全画面で親一覧へ戻る終了 (`pending_return_to_parent.is_pending()`、`fullscreen_idx` は残る) + ROOT のスクリプトのキー: 同じ。

A の受付 (r4、r3 への P1-2。r5 で resolver に置き換え、r6 で前処理と行き先に分けた):

- R18 popup が Esc / Enter を持つ場合: (a) ROOT のシーク列の popup を開いた状態で、演出中に ROOT の Esc。A は受けず
  (`fullscreen_idx` が A の後も残る)、D の handler も 37795-37802 で戻る。popup が Esc を受け取れる (ROOT の `InputState.events`
  に Esc が残る)。全画面は閉じない。(b) 同じく Enter。(c) スライドショー設定のスライダーにフォーカスがある状態で ROOT の Esc /
  矢印: A は受けず、D の handler も 37812-37818 で戻り、全画面は閉じない・ページ送りしない。演出の無いときの ROOT 経路で同じ
  操作をした結果と一致する。
- R19 resolver の各振り分け: `FsKeyPrefixOwner` の各値の状態 (ページ一覧・範囲選択・各編集モード・スライドショー設定のフォーカス・
  シーク列の popup) で、演出中に ROOT の Esc。A は終了キーを消費しない。D の handler の結果が、演出の無いときの ROOT 経路で同じ
  操作をした結果と一致する。`Continue(Media)` の状態 (動画・音楽ビュー・アニメーションの項目、演出が起きる範囲で) では、A は
  終了キーを判定せず (r9、§9.2 Q17)、全画面の受付が無いフレームの D の handler の結果が、演出の無い経路と一致する (動画のタイル
  表示の Esc はタイル表示を解除し、閉じない、など)。さらに、handler と A が同じ状態で同じ `FsKeyPrefixRoute`
  (前処理と行き先の両方) を得ることを、各状態で直接確かめる。
- R19b オーバーフローのパネル (r5、r4 への P1-2): commit できる継続がある演出中に、オーバーフローのパネル (スライドショー設定
  以外) を開き、ROOT に Esc。期待: A がパネルを閉じてから全画面を閉じる。継続は commit されない (継続の移動の履歴の更新と、
  継続の行き先のページのロードが起きない)。演出の無いときの ROOT 経路で同じ操作をした結果 (パネルを閉じて閉じる) と一致する。
- R20 重複割当と固定キー (r8、S3 と S1' に合わせて書き直した):
  (a) 専用と共有の値: 既定の割当では 3 つとも専用。`FsClose` と `ToggleAlwaysOnTop` を F24 に重ねると `fs_close_shared`。
  `FsBackToList` を評価のキー (F6) に重ねると `back_to_list_shared`。今の文脈で有効な操作に Esc を割り当てると (`Reserved` /
  `EscapeNavigation`) `fixed_escape_shared`。`fs_exit_binding_share` の値を直接確かめる。
  (b) 共有があっても専用の終了は A を通る: `FsClose` を F24 で共有にした設定のまま、commit できる継続がある演出中に、ROOT で固定の
  Esc を押すと A が閉じ、継続は commit されない (履歴の更新・行き先のロードも起きない)。Backspace (`FsBackToList` が専用) でも同じく
  A が一覧へ戻る。`FsClose = F24`、`ToggleAlwaysOnTop = F24, F23` で、F23 の自動繰り返しと独立した Esc が同じフレームでも、Esc は
  A が閉じる。
  (c) 共有の操作は、全画面の受付が無いフレームの D で、演出の無い経路と同じ結果: (c1) `FsClose` と `ToggleAlwaysOnTop` を F24 にして
  F24: 最前面の切り替えが起き、閉じない。押し続けの自動繰り返しのフレームでも演出の無い経路と同じ (no-repeat の消費で edge が消費され、
  再実行されず、閉じない)。(c2) `FsBackToList` を F6 に重ねて F6: 評価が適用され、一覧へ戻らない。(c3) 固定の Esc を共有にした
  設定で Esc: 演出の無い経路と一致。どれも commit できる継続があるが、そのフレームでは commit が起きない状態で行う。
  (d) 共有の操作と `ViewerAccepted` (r8、r7 への P1-1): `FsBackToList` と `FsPageNext` を F24 に重ね (`FsBackToList` は共有)、
  全画面の pass が継続を commit するフレームに ROOT で F24。期待: A は受けず、D は行われず、ページ送りも一覧へ戻る操作も起きない
  (F24 は D の位置の後に排出される、r10)。r7 の S1 では F24 が一覧へ戻る操作に流れた。全画面の受付が無いフレームでは、演出の無い
  経路と同じくページ送りになる。
  (e) 既定の割当: `binding_conflicts()` は空で、固定キーの一覧とも重ならず、3 つとも専用。静止画への単一の Enter・Esc・Backspace は
  A で処理され、演出の無い経路の結果と一致する (owner・IME・Enter の抑止は共用の判定)。アニメーションの項目 (`Continue(Media)`)
  では A は受けず、D の handler で Enter は閉じない (`should_close_fullscreen_on_enter`、r9)。比べるのは単一の終了の入力に限る (同じフレームの別のキーとの順は R22)。
  (f) 警告の出ない固定キーとの衝突 (r8、r7 への P1-2): (f1) `FsBackToList = Shift+←` (`FsFixedJumpPrev` と `VideoSeekBackSmall` は
  割当なし): `binding_conflicts()` は空なのに `back_to_list_shared`。演出中に ROOT で Shift+← を押すと A は受けず、D の handler が
  固定の Shift+← を先に消費し (38916-38920)、一覧へ戻らない。演出の無い経路と一致する。(f2) `FsClose = Ctrl+Alt+Shift+D`:
  警告は空で `fs_close_shared`。D の handler でパイプラインのデバッグキー (37851) が先に消費し、閉じない。演出の無い経路と一致する
  (デバッグの書き出しは差し替え関数で数え、実ファイルは書かない)。(f3) 固定キーの一覧の定数の各行 (FX1〜FX3 の各 chord と、
  その行の「重なりを見る終了の操作」の組) について、割り当てたときに警告が空で共有になり、全画面の受付の無いフレームの演出中の結果が
  演出の無い経路と一致することを、定数から生成して確かめる (表の行を足せば検査も増える)。(f4) (r9、r8 への P1-1) `FsBackToList = Ctrl+Y`、
  および `FsBackToList = Ctrl+Shift+Z` (ほかは既定): `binding_conflicts()` は空なのに `back_to_list_shared`。メタデータの履歴が
  **空**の状態と、Redo できる履歴がある状態の両方で、演出中に ROOT でその chord を押すと A は受けず、D の handler でメタデータの Redo
  (39441、`MetaRedo`) が先に消費し、一覧へ戻らない (履歴が空なら Redo も何もしない。履歴があれば Redo が 1 回)。演出の無い経路と
  一致する。`MetaRedo` は `KeyAction` ではないので (g) の列挙には現れず、この (f3)・(f4) と (h) で捉える。
  (g) 一覧での確認: フルスクリーンで有効な Press の全操作 `X` (`ALL_ACTIONS` から作る) について、`X` を `FsClose` と同じキーに
  割り当てたとき、および `FsBackToList` と同じキーに割り当てたときの両方で、全画面の受付の無いフレームの演出中の結果 (実行された
  操作・閉じたか・一覧へ戻ったか) が演出の無い経路と一致する。
  (h) chord の総当たり (r9、一覧に無い固定の消費を捉える): `Continue(Ordinary)` の代表の状態 (通常の画像フォルダの静止画、
  メタデータの履歴が空) で、候補の chord (`KeyName` の全キー × 修飾の組 {なし, Shift, Ctrl, Alt, Ctrl+Shift, Ctrl+Alt, Alt+Shift,
  Ctrl+Alt+Shift}) を 1 つずつ `FsBackToList` に、別に `FsClose` に割り当てる。`fs_exit_binding_share()` が専用と判定した chord に
  ついてだけ、演出の無い経路の handler にその chord を 1 回入れ、その終了の操作が実際に起きる (一覧へ戻る / 閉じる) ことを確かめる
  (共有と判定した chord は D の handler に任せるので確かめない。割当として無効な chord は飛ばす)。専用なのに終了が起きない chord が
  あれば、一覧に無い固定の消費があるので、失敗の表示に chord を出す。1 つの App を状態の reset で使い回し、時間が長い (目安 30 秒超)
  場合は設計担当へ返す。状態で変わる固定の消費 (FX2 の発火の条件など) は代表の状態では現れないことがあるので、(h) は一覧の
  正本の代わりではなく、たどり直しの補助とする。
- R21 前処理と行き先の共存 (r6、r5 への P2): (a) オーバーフローのパネルを開いたまま範囲選択中、および各編集モードで、演出中に
  ROOT の Esc: route は `{ dismiss_overflow_panel: true, Terminal(..) }`。A は終了キーもパネルも扱わない。D の handler がパネルを
  閉じてから、その UI へ Esc を渡す (範囲選択の取り消しなど)。演出の無い経路の結果と一致する。(b) パネルを開いたまま
  アニメーションの項目 (`Continue(Media)`、演出が起きる範囲で) で ROOT の Esc: A は終了キーもパネルも扱わない (r9)。全画面の受付の
  無いフレームの D の handler がパネルを閉じてから閉じる。演出の無い経路と一致する。(c) 同じ状態で `VideoPlayPause` のキーを押す:
  A は判定しない。D の handler がパネルを閉じてから再生を切り替え、処理を続ける。演出の無い経路と一致する。演出がメディアの項目で起きない場合は、(b)・(c) を
  resolver の値と handler の分岐の単体の検査で行う。
- R22 同じフレームの F12 と Enter (r8、r7 への P2、§3.7 の 3): 既定の割当で、演出中に ROOT へ F12 (`ToggleDetachedViewerMode`) と
  Enter (`FsClose`、専用) が同じフレームに届く。期待: A が Enter で閉じ、F12 は処理されない (別窓へ切り替わらない)。演出の無い経路
  では F12 が先に処理されて閉じない。この差を Q5 の「終了を先に解決する」優先順として固定する (§9.2 Q16)。r10: そのフレームを
  `App::update` の後段まで通し、F12 が一覧のショートカット (`src/app/update_phases.rs:1022`) にも届かず、設定
  `detached_viewer_enabled` の値が変わらず、設定の保存が起きない (保存は差し替えで数えるか試験用のデータの場所で確かめ、利用者の
  設定には書かない) ことを確かめる。F12 を egui の event 付きで入れる場合と native だけで入れる場合の両方で行う。
- R23 演出中のフレームの ROOT のキーの排出 (r8 で追加、r9・**r10 で書き直し**、r8 への P1-2・r9 への P1)。update の後段の処理まで
  本番の経路で通す: そのフレームを `App::update` で回し (§6.1 の共有 Context の fixture。update を通せない部分があれば、D の位置から
  `route_search_escape` までを update と同じ順で本番の関数を呼ぶ形にし、順が update と同じことを実装担当が確かめる)、入力の
  キューの残りではなく、後段が変えたはずの状態を見る。
  (a) 主の経路 (r8 の再レビューの例): 現在地フィルタの検索バーを開いて条件を適用し、下書きの文字列も入れ、テキストの欄にはフォーカスを
  置かずに画像を全画面で閲覧する。`FsBackToList = Esc` (固定の Esc と共有)。全画面の pass が継続を commit するフレーム
  (`navigation_accepted`) に ROOT で Esc。期待: A は受けず、D は行われず、ROOT の Esc は排出される (排出の後に ROOT の
  `InputState.events` に Esc が無く、ROOT の native の Esc の押下の edge も無い)。update を最後まで通した後、検索バーが開いたまま、
  適用中の条件・下書き・`closable_owner()` の結果が変わらない。全画面は閉じず、一覧へ戻らない。ログに
  `reason=viewer_navigation_accepted` と `turn keys drained` が 1 行ずつ。
  (b) 子の終了 + native だけの F12 (r10、r9 への P1-1): 同じ準備で、全画面の HUD の × で閉じるフレーム (`exit_accepted`、
  `fullscreen_idx` が None になり `main_viewer_blocked` が偽になる) に、ROOT へ **egui の event の無い native だけの F12** と Esc。
  期待: update を最後まで通した後、`detached_viewer_enabled` が変わらず、設定の保存が起きない (R22 と同じく差し替えか試験用のデータの
  場所で数える)。検索バー・条件・下書きも変わらない。同じことを、宛先が変わるフレームと、本の全画面で親一覧へ戻る受付
  (`pending_return_to_parent`、`fullscreen_idx` が残る) のフレームでも行う。
  (c) D が走ったフレームの、D が読まなかったキー (r10): 全画面の受付の無いフレームに ROOT で→ (D がページ送り) と、全画面の操作に
  割り当たっていないキー。期待: ページ送りが 1 回、割り当たっていないキーは排出され、後段に届かない。同じ準備で Esc を押した場合、
  D の handler が演出の無い経路と同じ順で Esc を扱い (固定の Esc の経路が先)、結果 (閉じる / 一覧へ戻る) と検索バー・条件・下書きが、
  演出の無い経路で同じ操作をした結果と一致する。
  (d) **設計担当の判断 1 の訂正 2026-12-06: 一時検索欄について「前提の誤りのため外す」を撤回し、全 update の回帰を戻す。**
  main 全画面中、一時欄の `Local.temporary_id()` の TextEdit は有効。availability は履歴 popup と ▼ だけを止める。
  実際に描いた一時欄をクリックしてフォーカスを取得し、演出の有無それぞれで文字入力・矢印によるカーソル移動・Esc を全 update へ配送する。
  ROOT の TextInput の所有とフォーカスを保って文字を挿入でき、Esc は検索欄を閉じて viewer を閉じないこと、および通常経路との一致を検査する。
  固定欄は TextEdit 全体が無効なので対象を分ける (§10.4)。TextInput の各 phase・IME の変換中の排出除外は (e) の単体回帰も維持する。
  detached の演出中に有効な main の検索欄は、A / D / 排出の対象外である (§10.5 のコード確認)。
  (e) 所有者ごとの単体の検査: 排出の関数に対し、`ApplicationShortcut`・非テキストの `FocusedUi`・`Unclaimed` では egui の押下の
  event と native の押下 (egui の event の無いものを含む、自動繰り返しを含む) を全部取り除き、`Modal`・`TextInput` の各 phase と
  `any_modal_dialog_open_for_fullscreen_keys()` が真のときは何もしない。取り除くときも文字・意味・離しの event と離しの edge は残る。
  (r10 の再レビューの P2) 同じフレームに、同じキー (例: B) の **native の押下と離しの edge** と **egui の押下と離しの `Key` event**
  が両方ある場合を明記して確かめる: 排出の後、native は押下の edge が無く離しの edge が残り、egui は押下の event が無く離しの event
  が残る。自動繰り返しの押下と離しが同じフレームにある場合も同じ。
  (f) グリッドとフォルダペイン (r8 への P3): フォルダペインを開いて egui のフォーカスを置き、(a) と同じ commit のフレームに ROOT で
  →と B。期待: `handle_keyboard` は呼ばれず (`fullscreen_root_key_handled`)、ツリーのカーソル (`handle_folder_pane_keyboard` が動かす
  選択) と一覧の選択が変わらない。ブックマークは作られない。排出の後に ROOT の→・B の押下が無い。egui の部品のフォーカスの移動
  (pass の始めに egui が決めるもの) は、演出の無い経路で同じ入力をした場合と同じであることだけを確かめる (本書の変更の対象外)。
  (g) 排出の位置が 1 か所であること (r10): A で閉じたフレーム・モーダルのフレーム・embedded の静止画のフレーム・D を省いたフレーム・
  D が走ったフレームのそれぞれで、排出の関数がちょうど 1 回呼ばれる (呼び出しの数を数える test hook か、ログの行で確かめる)。

兄弟の context の不変:

- R14 兄弟の別窓がある状態で R1・R6・R9 を行い、別窓の context の idx・演出の状態・frame の edge が変わらない。
- R15 active detached (F12) のセッション中は、演出中でも A / D に入らない (`fullscreen_root_input_for_frame` が
  `(handle_fullscreen_root_key_input, None)` を通る、今と同じ)。F12 の窓の idx は ROOT のキーで変わらない。
- 既存の `section1676_embedded_page_turn_barrier_keeps_pending_close_for_update_delivery`
  (`src/app/tests/archive_inner_book_s1.rs:2616`) は、r10 で A の戻り値の形が変わるので、2672 の検査の組み立てを直す (§6.3)。

### 6.3 既存テストで組み立てを直すもの (期待値は変えない)

| テスト | 今 | 直し方 |
| --- | --- | --- |
| `operation_script_event_hook_is_before_forwarded_overview_and_normal_key_paths` (`src/ui_fullscreen/operation_script_event_tests.rs`) | 削除する ROOT 転送の分岐を文字列で探している | 設計担当の追加判断 (2026-12-05): 分岐の削除に伴い、その assertion だけを外して `operation_script_event_hook_is_before_overview_and_normal_key_paths` へ改名する。検出が描画本体で 1 回、ページ一覧と通常のキー処理より前という残りの期待は維持する |
| `page_turn_actual_root_close_is_resolved_before_continuation_capture` (`src/ui_fullscreen.rs:105283-105305`) | 2 つの Context。手で作った値を `begin_page_turn_viewer_frame(..., Some(&forwarded))` へ | §6.1 の形。ROOT の Esc が A で閉じ、継続が commit されない。期待 (閉じる、`fullscreen_idx == None`) は同じ |
| `page_turn_merge_rating_key_rebases_root_forwarded_root_and_viewer_before_navigation` の route 1 (`src/ui_fullscreen/page_turn/merge_tests.rs:82-148`) | `root` の Context で値を手で作る | §6.1 の形 (ROOT に F6 と→)。r3 では ROOT の F6 と→は D で処理される。期待 (評価 0、`fullscreen_idx == Some(2)`) を D の後で確かめる。期待が変わるなら止めて報告 |
| `page_turn_merge_rating_empty_exits_all_key_routes_and_preserves_rating_history` の route 1 (同 151-210) | 同上 | 同上。期待 (`fullscreen_idx == None` 等) は同じ |
| `root_focus_loss_forwarding_cannot_cancel_the_child_turn` (`src/ui_fullscreen/page_turn/input_regression_tests.rs:1617-1670`) | `root_ctx` を別に作り値を手で作る | §6.1 の形で ROOT に `WindowFocused(false)` だけを入れる。A の `page_turn_pre_draw(ROOT)` は `source != destination` なので取り消さない (§3.3)。期待は同じ |
| `operation_script_owner_all_entries_defer_until_tail_and_dispatch_navigation_once` (`src/ui_fullscreen/operation_script_owner_tests.rs:425-432`) | 4 つの `FsScriptEntry` を回す | `ForwardedKey` を消すので、回す対象から外す。残る 3 つの期待は同じ (§9.2 Q7) |
| (r10) `section1676_embedded_page_turn_barrier_keeps_pending_close_for_update_delivery` (`src/app/tests/archive_inner_book_s1.rs:2616`、検査は 2666-2674) | embedded の静止画の演出中に A の第 2 の戻り値が `None` であること (`forwarded.is_none()`、「embedded の表示は main の Context で入力を持つ」) を見る | r10 では A が演出中の分岐に入ったフレームは常に `Some(FullscreenRootFrameInput { after_viewer })` を返す (排出の対象であることを表す)。検査を `forwarded.is_some_and(|f| f.after_viewer.is_none())` (D が無い = ROOT のキーを別の pass へ渡さない) に直す。検査の意味(embedded は D を持たず、main の Context の全画面が入力を持つ) と `handled`・`pending_return_to_parent` の期待は変えない。期待の書き方が変わるので、ClaudeCode の確認を取る (憲法 §2-8) |

機械的な変更 (期待値は同じ): `begin_page_turn_viewer_frame(ctx, x, None)` の呼び出し (`src/ui_fullscreen.rs`、
`src/ui_fullscreen/page_turn.rs:5728-5771`、`input_regression_tests.rs` の各所、`begin_current_page_turn_frame_for_test`)
は、第 3 引数を消すだけ。

変えないもの: `operation_script_media_root_fallback_runs_script_and_postprocessing_for_unfocused_child`
(演出の無いときの ROOT 経路、`Full` の段階で今と同じ)、`review_regression_tests.rs` の ROOT 経路の popup のテスト、
`render_fullscreen_viewport` を呼ぶ既存のテスト (戻り値は `()` のまま)。

### 6.4 流すテストの範囲 (統括の段階分けに従う)

新規・変更したテストと、`page_turn`・`operation_script`・`in_page_scroll`・`still_window_mode_key_tests`・`fullscreen_root`・
`archive_inner_book_s1` の filter。r3 は key_input / keyboard_input / keymap を変えないので、キー入力の共通の土台の
変更には当たらない。`App::update` の順 (A と D の位置) を変えるので、本体 lib 全件をブランチで流すかは統括が決める。

---

## 7. 実装の指示書に入れる変更ファイルと、実装担当が守る点

実装の基点: §1.723 (`fix-723-shift-esc-claim`、ce0514ada) を取り込んだ後の master から新しいブランチを作る。
`consume_fixed_escape` が master に無い状態では始めない。

変更ファイル (予定):

- `src/ui_fullscreen.rs` (§3.8 の表、§3.3 の resolver `FsKeyPrefixRoute` と `fs_exit_binding_share`、§3.1 の集合の helper と `continuation_filled_by_pass`、
  §3.4 の D の入口の取りやめ、§3.3 の固定キーの一覧)。r5 の予定にあった `spread_step.rs`・`filename_stack_ui.rs` の変更は無くなった (r6)
- `src/app.rs` (update の描画の後に D を呼ぶ、§3.4)
- `src/app/update_phases.rs` (戻り値の型の名前が変わる場合だけ)
- テスト: `src/ui_fullscreen/page_turn/input_regression_tests.rs`、`src/ui_fullscreen/page_turn/merge_tests.rs`、
  `src/ui_fullscreen/page_turn.rs` (呼び出しの引数)、`src/ui_fullscreen/operation_script_media_tests.rs` (R2)、
  `src/ui_fullscreen/operation_script_owner_tests.rs` (§6.3)、`src/ui_fullscreen.rs` のテスト
- 文書: [page-turn-animation-plan.md](page-turn-animation-plan.md) §17.2 (ROOT のキーは ROOT の pass で、終了キーは
  描画の前、残りは描画の後に処理し、結果は次のフレームに描かれる。全画面の pass は結果を戻り値で返す)、
  [keymap-spec.md](keymap-spec.md) 189 行 (共有 Context の転送分岐を直したこと)、
  [architecture-overview.md](architecture-overview.md) 117 行、[operation-script-plan.md](operation-script-plan.md) の
  「ROOT から転送されたキーの分岐」(直したこと、`ForwardedKey` を消したこと、R2 の復活)、
  [detached-rework-plan.md](detached-rework-plan.md) §11 (下の案)、[next-release-backlog.md](next-release-backlog.md) §1.897

実装担当が守る点:

1. 着手前に [detached-rework-plan.md](detached-rework-plan.md) §2 を読む。App・bundle・context に bool / Option /
   pending を足さない。時間窓・再試行を足さない。repaint は §3.5 の 1 か所だけ。
2. key_input・keyboard_input・keymap・in_page_scroll を変えない (利用者の判断)。変えないと成り立たない点が見つかったら、
   自分で判断せず設計担当へ返す。
3. `Context::viewport_id()` / `input()` の比較で「ROOT の入力か」を判定するコードを書かない。ROOT のキーは ROOT の pass
   の中で ROOT の ctx を渡して処理するだけにする。
4. ROOT のキーの処理を 2 か所に書かない: D は `handle_fullscreen_root_key_input_staged` の 1 本、終了キーは
   `resolve_page_turn_exit_key` の 1 本。
5. `FullscreenViewerPassOutcome` の欄は今の局所変数と footer に渡す値を写すだけにし、新しい判定を足さない。子のやり直しの
   pass では論理和。「終了の受付」「移動の受付」の列挙 (§3.1) に漏れが無いかを、全画面の pass の終了・移動の入口
   (`frame_exited` の設定箇所、footer、スクリプトの枠、`pending_return_to_parent`、`mouse_ring_nav`) を全部たどって確かめる。
5a. 前段の resolver (§3.3) は、handler の終了キーの消費 (38694・39860) より前の状態による早い return・前処理・処理を続ける文脈を
   全部たどって作り、handler の既存の分岐もその結果で分かれるようにする。前処理と行き先は別の欄に持つ。`Terminal` には実際に
   早い return をする分岐だけを入れる。終了の操作の専用 / 共有は `binding_conflicts()` から求め、先取りの操作の一覧は作らない (r7)。実行 (リセット・パネルを閉じる・専用の handler) は今の場所に残す。
   keymap・key_input・keyboard_input・`consume_key` の仕組みに手を入れないと成り立たない点が出たら、止めて設計担当へ返す。
5c. 全画面の受付による ROOT の移動の止めは、D の入口の取りやめ (§3.4 の 2) の 1 か所だけで行う。handler・スクリプトの枠の
   引数や受付箇所に判定を足さない (r8)。固定キーの一覧 (§3.3) は実装の時点で、handler の本体と呼び出す helper を §3.3 の「一覧の作り方」
   の手順でたどり直し、増えていたら設計担当へ報告する (r9。helper の中の消費を見落とさない)。A が終了キーを判定するのは
   `Continue(Ordinary)` だけにする (r9)。
5d. (r9、r10 で書き直し) 演出中のフレームの ROOT の残りの押下の排出は、§3.4 の「演出中のフレームの ROOT のキーの排出」の
   1 つの関数を update の D の位置の直後の 1 か所から呼ぶだけで行う。A・D の結果 (閉じた・省いた・走った) ごとに排出の有無や方法を
   分けない。後段の consumer (`route_search_escape`・一覧のショートカット・一覧の部品・履歴の欄など) に「演出中なら」の条件を
   足さない。新しいフラグ・状態を足さない。所有者の判定は handler と同じもの (`keyboard_owner_for_pass`・
   `any_modal_dialog_open_for_fullscreen_keys`) を使う。排出は native を既存の `key_input::consume_all_key_down_with_result`、egui を
   `InputState.events` からの押下の `Key` event の除去で行い、離しは両系統とも残す。`claim_local_key` は使わない (native の離しまで
   消えるため、r10 の再レビューの P2)。key_input・keyboard_input は変えない。
5b. 終了キーの Esc の native の押下は、§1.723 の `consume_fixed_escape` に任せる。本件で native の claim を別に書かない。
6. 指示の前提をコードで確かめる: (a) 全画面の pass が ROOT を送り元とする edge と ROOT の `InputState.events` を消費・
   変更しないこと (R9 の検査点)、(b) `page_turn_pre_draw` を同じ viewport で 2 回呼んでいた今の重複を 1 回にしても
   全画面自身の挙動が変わらないこと、(c) D の本体が `AfterViewer` で `page_turn_pre_draw` を呼ばないこと以外は `Full` と
   同じ順で同じ関数を呼ぶこと、(d) 全画面の受付があるフレームで D を行わないことが、§1.363 の「移動は 1 回」の規則に合うこと、(e) (r9、r10) update の排出の位置より
   後で ROOT のキーの押下を読む処理が §3.4 の表のものだけであること、embedded の静止画のフレームで排出の位置から embedded の早い
   return までに embedded の全画面が読むべき ROOT の押下が無いこと。矛盾があれば設計担当へ返す。
7. 既存の detached テストは消さない・弱くしない。§6.3 以外で期待値が変わるテストが出たら止めて報告する。
8. 独立レビューを受けていないのに「ACCEPT」と書かない (誰のレビューかを書く)。

detached-rework-plan.md §11 の記録の案 (実装と合意の後に書く):

> ### 2026-12-xx: 紙めくりの演出中に ROOT に届いたキーを ROOT の pass の中で処理する (§1.897)
>
> - 正本: [設計](page-turn-root-keys-897-plan.md)。演出中に ROOT のフォーカスで届いたキーを `egui::Context` の clone で
>   子の pass へ渡していたため、共有 Context の子 pass の中では子の入力を読み、キーがどこにも消費されなかった
>   (コードの読みとテストで確定。実行時の観測は無い)。渡すのをやめ、ROOT の pass の中で終了キーを描画の前に、
>   残りのキーを描画の後に、演出の無いときの ROOT 経路と同じ関数で処理する形にした (利用者の判断: Q5、1 フレームの
>   遅れは了承済み)。全画面の pass は閉じたか・継続を commit したかを戻り値で返す。
> - detached に触れる範囲: メインと F12 が共有する描画の関数と `begin_page_turn_viewer_frame` から ROOT の引数と、
>   共有 Context の比較に頼っていた 3 か所を消した。F12 は元々 ROOT の入力なしで呼ぶので、挙動は変わらない。
> - 変えないもの: detached の述語、viewport の生成・配送・寿命、placement、root→detached を拒否する routing、
>   key_input・keyboard_input・keymap・in_page_scroll。App・bundle に新しい bool / Option / pending は足していない。
> - 合意 (設計 / 実装): (独立レビューの担当・セッション・言葉を記録する)

---

## 8. 実機でしか確かめられない点

- 全画面を開いた直後 (500 ms の猶予の間) に素早くページ送りを連打し、演出中の 2 打目以降と Esc が効くか。
- 同じく開いた直後にページ送りのキーを押し続けたとき、自動繰り返しで進み続けるか、離したところで止まるか。
- 1 フレームの遅れが、連打や押し続けで目に付くか (了承済みだが、見え方の確認として)。
- 「アプリを切り替えても全画面を保つ」を ON にし、演出中にメインの窓へフォーカスを移してキーを押したとき、
  全画面が操作され、演出の後にフォーカスが全画面へ戻るか。
- VST の editor 等でキーだけがメインに届く状態での演出中のキー (再現の手順がある場合)。
- 確認の依頼は CLAUDE.md の規則どおり、利用者かサブ PC の担当が行う。エージェントは製品を起動しない。

---

## 9. 前提の食い違いと、判断が要る点

### 9.1 前提の食い違い (課題文・見立てとの差)

1. 行番号は現在のコードで少しずれている: 比較の分岐は 29642-29691 (見立ては 29656-29711)、終了キーのループは
   37129-37177 (見立ては 37122-37152)。内容は見立てどおり。
2. 落ちるのは Esc と終了キーだけではない。描画中の ROOT 用キー処理も常に偽なので、演出中に ROOT に届いた全画面のキーは
   すべて処理されない。`root_permitted` と `page_turn_pre_draw(&root.context)` も子の値を読む。
3. 見立ての「script-363 の共有 Context 版テスト (adc256441) は削除された」: adc256441 は追加したコミットで、削除は
   13558102f。削除の理由は同じコミットで直した operation-script-plan.md・keymap-spec.md・architecture-overview.md が
   「共有Contextの転送分岐は本機能では変更しない」「ROOT 側の予備経路を使う」と記録している。共有メモ
   `script-363-impl.md` はこの環境で見つからなかった。
4. 消したテストは全画面に `focused: Some(true)` を与えていた。本番の形 (ROOT にフォーカス、全画面に無し) とは違うので、
   直して戻す (§6.2 R2)。
5. ROOT の前面 UI によるナビゲーションの止めは、既存のコード (`in_page_scroll.rs:546-555`) と回帰テスト
   (`review_regression_tests.rs:149-162`) が送り元と表示先の両方で行う。r1 はこれを見落としていた。r3 では ROOT の ctx で
   この関数に届くので、そのまま働く。
6. (r3) 今の設計の意図 (§17.2) では ROOT の残りのキーは同じフレームの描画に入る。r3 では次のフレームになる (利用者が了承)。
   同じフレームに ROOT と全画面の両方の入力がある場合の順も変わる (§3.7)。
7. (r4) 固定の Esc の今の消費 (`consume_fullscreen_raw_key`、`src/keyboard_input.rs:559-569`) は egui の event だけを取り除き、
   native の押下を残す。r3 の R1 の「native の押下が残らない」は今の基点では成り立たなかった。§1.723 (ce0514ada、取り込み待ち)
   がこれを直すので、実装の基点を §1.723 の取り込み後の master にした。
8. (r4) 本から親一覧へ戻る終了は `fullscreen_idx` を残す (`src/app.rs:86919-86929`)。r3 は「閉じたか」を `frame_exited` だけで
   表していたので、この終了の後に ROOT の D が走り得た。また、右クリック・メニュー・ホイールの終了と移動は `frame_exited` の
   確認より後の footer (32420-32470) で dispatch される。

### 9.2 設計担当の判断 (判断が要る点)

r1・r2 で挙げた Q1〜Q6 は残し、r3・r4 で変わる点を追記する。

- Q1 配送先の表し方 (`KeyEdge.source_viewport` を書き換えるか、欄を足すか)。r2 で解消。**r3 で置換**: キーを子の pass へ
  運ばないので、配送先も送り元の扱いも変えない。
- Q2 使われなかった ROOT のキーの行き先。r2 は描画の後に ROOT へ戻す案。**r3 で置換**: キーは ROOT から取り出さないので、
  D で使われなかったキーは演出の無いときと同じく ROOT に残り、D の後に描かれる ROOT の部品 (`render_main_bars`、
  `src/app.rs:106493` 以降) から見える。戻す処理は要らない。**r10 で置換**: 演出中のフレームでは、D で使われなかったキーを
  含め、ROOT の残りの押下は D の位置の後に全部排出される (テキスト入力・モーダルの所有を除く、§3.4)。演出の無い経路との差は
  §3.4 の「演出の無い経路との差」の表。
- Q3 全画面側の owner がキーを止める状態での ROOT のキー。r2 で撤回 (ROOT の owner で判定)。**r3 で置換**: ROOT のキーは
  ROOT の pass で ROOT の owner により判定されるので、全画面の owner は関係しない。App 全体のモーダルは D の本体の
  モーダルの検査で、編集の取り込み・範囲選択・副画面の復元は A の検査 (§3.3-3) と D の本体で今どおり扱う。
- Q4 ROOT pass で取り出す egui の event を `Event::Key` だけにする点。**r3 で置換**: event を取り出さない。`Copy` / `Cut` /
  `Paste` の扱いは演出の無いときの ROOT 経路と同じ。
- Q5 ROOT pass の中で処理を 2 つに分ける別案。**r3 で決定 (利用者の判断、2026-12-05)**: 採用。1 フレームの遅れは了承済み。
  案 A の共通部品への変更はしない。
- Q6 押し続けの記録先の差。**r3 で置換**: D が ROOT 経路と同じ記録先 (ROOT) を使うので、演出の有無による差は無くなる (§3.6)。
- Q7 (r3 で追加) `FsScriptEntry::ForwardedKey` を消すか。生成元 (描画中の ROOT 用キー処理) が無くなり、ROOT のスクリプトは
  D の本体 (ROOT 経路の `run_fullscreen_script_slot_for_action`) で走る。案: 消して、`operation_script_owner_tests.rs` の
  回す対象から外す (残すと生成元の無い variant が残る)。operation-script-plan.md の記録も直す。
- Q8 (r3 で追加) 同じフレームの全画面の × と ROOT の Esc の順。r3 では ROOT の終了キー (A) が全画面の × より先に解決される。
  違いが出るのは 3D 写真・パノラマで × が閉じる代わりに表示を戻す場合と、静止画の Esc が表示の状態だけを戻す場合が
  同じフレームに重なるときで、今の設計の意図では × がそのフレームを終えるのに対し、r3 では ROOT の Esc の後に × が閉じる。
  案: この順を受け入れる。2 つの入力が同じフレームに重なるのは、利用者が別々の窓でキーとクリックを同時に行う場合に
  限られる。× を先にするには ROOT の A を全画面の pass の中へ戻す必要があり、Q5 の形と合わない。
- Q9 (r3 で追加) D の `request_repaint`。案: D で ROOT のキーを処理したら 1 回要求する (§3.5)。1 フレームの遅れを了承した
  構造の一部と扱い、症状パッチではない根拠を §4 に書いた。**r4 で合意済み**: r3 の再レビューが「描画後に適用した変更を次の
  フレームへ反映する通知であり、症状パッチではない」と同意した。
- Q10 (r3 で追加) 全画面の pass が走らなかったフレーム (`outcome.ran == false`)。案: D を行わず 1 行ログ (まれな失敗の割り切り)。
  演出中・非 detached・非 embedded で走らないのは、描画の入口の早い return (`fullscreen_idx` が無い・native 動画の背景
  など) で、紙めくりの演出とは通常重ならない (コードの読み)。
- Q11 (r4 で追加、r5・r6 で実装の形を変更) D の移動の止め方の広さ。方針 (全画面の pass が受け付けた移動を優先し、そのフレームの
  ROOT の移動を全部止める) は r4 の再レビューが合意した。r5 は受付箇所の予算で行い、ROOT 内の優先順まで変えた (r5 への P1)。
  **r6**: 予算をやめ、handler の既存の `navigation_allowed` (38692) に全画面の受付を加える (§2.1 の S1、§3.4)。ROOT 内の優先順は
  今のまま。「全画面の受付」の意味は今のスクリプトの検査の集合 (§3.1)。失うもの (そのフレームの ROOT の移動のキーと自動繰り返しの
  1 回) は §2.1。r4 の記述: 全画面の pass が受け付けた移動 (継続の commit・通常の入力の移動・スクリプトの移動・リングの移動) が
  あれば、ROOT のキーの移動を全部捨てる。消える描画中の ROOT 用キー処理の規則 (継続の commit のときだけ `page_nav` と `jump_to`
  を捨てる) より広い。狭い側にすると、同じフレームに全画面と ROOT で別々に移動した場合に 2 回動く。**r8**: r6・r7 の S1 (移動の入力
  だけを読まない) は後段の consumer へキーを流したので、そのフレームの D を丸ごと行わない S1' に替えた (§2.1、Q15)。
- Q12 (r4 で追加) A の終了キーの受付条件の表と handler の二重の記述。**r5 で置換**: 前段の状態による振り分けを resolver にまとめた。
  **r6**: resolver を前処理 (`FsKeyPrelude`) と行き先 (`Terminal` / `Continue`) の 2 つの欄にした (§3.3)。**r7**: r6 の先取りの
  keymap の操作の一覧 (handler の順の 2 つ目の記述) は、S3 (割当の設定による専用 / 共有) に置き換えて無くした。
- Q13 (r5 で追加、r6・r7 で変更、**r8 で書き直し**) 共有の終了の操作。終了の操作ごとに、設定 (keymap の割当、または本書の固定キーの
  一覧) で、その終了の chord が handler の中でその操作より前の consumer と重なるかを決め、重なる (共有の) 操作だけを D に回す
  (§3.3、§2.1 の S3)。重ならない終了の操作 (独立した Esc や Backspace) は常に A を通る。**D に回るのは、設定 (割当または固定キー)
  で終了の chord が先行の consumer と重なる場合に限る。** 固定キーとの重なりは警告が出ないので、警告の有無では範囲を限れない
  (r7 への P1-2)。既定の割当では、割当の重なりも固定キーとの重なりも無い (§3.3)。**残る差**: 共有の終了の操作は、演出中は (1)
  全画面の受付が無いフレームでは継続の commit の後に、演出の無い経路と同じ handler の順で処理され、(2) 全画面の受付があるフレーム
  では S1' により処理されない (その 1 回が効かない)。メディアの文脈では r9 から終了の操作がすべて D に回る (Q17)。案: これを割り切り
  として受け入れる。r6 の Q13 にあった no-repeat の説明は誤りで
  (`consume_action_no_repeat` は繰り返しを実行しないが edge を消費する、`key_input.rs:5222`・`keymap.rs:10884`・10927)、r7 で記述ごと
  消した。
- Q14 (r5 で追加、**r6 で置換**) 全画面の pass の handler は今のまま呼ぶ。今は、全画面の pass が継続を commit した後でも、
  全画面自身の見開きずらし・スタック移動などが同じ pass の中で移動をし得る (コードの読み、未確認)。本件はこれを変えない
  (憲法 §2-7)。r5 の「全画面の pass の予算」は無くなった。§3.1 の表の「演出の無い分岐での直接の移動 (`stack_jump`)」を集合に
  入れない点もここで判断を求める。案: 入れない (全画面と ROOT に同じフレームでキーが届くのはフォーカスの移るフレームだけで、
  起きたときも 2 回押したのと同じ結果)。**r7**: r6 の再レビューが限定の例外として許容した。例は R17d で回帰に固定する。
- Q15 (r6 で追加、r7 で書き直し、**r8 で置換**) S1' で失うもの (§2.1 の「S1' で失うもの」の表) を受け入れるか。全画面の受付がある
  フレーム (継続の commit、全画面の移動、全画面の継続の登録) に ROOT で押したキーは、専用の終了の操作を除いて効かない (移動以外の
  キー・共有の終了の操作・スクリプトも 1 回分)。押し続けの自動繰り返しは、そのフレームに当たった 1 回が効かない。旧規則
  (commit のときの `page_nav` と `jump_to`) より広い。r6 では「移動以外のキーまで捨てる」ことを理由に S1' を退けたが、移動だけを
  止める S1 は、先に消費する consumer を止めて後段の consumer へキーを流す (r7 への P1-1)。S1 のまま直すには消費した後の副作用を
  受付箇所ごとに止める必要があり、r5 の予算の形に戻る (§2.1 の表)。案: S1' を受け入れる (統括の方針、2026-12-05)。
  **r9 で追記、r10 で変更**: 演出中のフレームの ROOT の残りの押下は、読まないだけでなく全部排出される (統括の方針)。失うものに、
  全画面の操作に割り当たっていないキーで後段のアプリ操作に届き得たもの (フォーカスの無い検索バーを閉じる Esc、ROOT の非テキストの
  部品への Enter など) が加わる。r10 からは D が走るフレームでも同じ (§3.4 の「演出の無い経路との差」)。テキスト入力・IME・
  モーダルが持つキーは失わない。
- Q16 (r8 で追加) 同じフレームに ROOT へ届いた、専用の終了キーと、handler で終了キーより先に処理される別のキー (例: 既定の F12 と
  Enter)。演出の無い経路では F12 が先に処理されて閉じないが、演出中は A が終了を先に解決して閉じる (§3.3、§3.7 の 3)。**統括の判断
  (2026-12-05): Q5 の「終了を先に解決する」から導かれる結果として受け入れる。** R22 で固定する。
- Q17 (r9 で追加、**r10 で説明を直した**) メディアの文脈 (`Continue(Media)`: 動画・音楽ビュー・アニメーションの項目) では、A は
  終了キーを判定しない。メディアの handler は状態で変わる固定の消費 (動画のタイル表示・シーク列の Esc、タイル表示の Ctrl / Shift
  付きの左右、音楽ビューの左右) を終了の操作より前に持つ (§2.1 の S3 の形)。これを固定キーの一覧に加えて状態ごとに専用 / 共有を
  決めるより、メディアの文脈では 3 つとも D に回すほうが組み合わせが減る (CLAUDE.md「設計の簡素化」)。r9 の再レビューが方向に合意した。
  費用 (r10 で正確にした): メディアの文脈で演出中のフレームが起きた場合、終了キーは **D が走るフレーム、つまり全画面の pass が移動を
  受け付けなかったフレームでだけ** D の handler が処理する (継続の commit の後の状態で、演出の無い経路と同じ順)。継続の commit が
  成立したフレーム (と全画面の移動・継続の登録を受け付けたフレーム) では D そのものを省くので、そのフレームの終了キーは処理されず、
  D の位置の後に排出される。案: 受け入れる。
  **対象外の範囲 (r9 の再レビューの確認、r10 で記録)**: 通常の新しい演出の対象は `page_turn_view_eligible`
  (`src/ui_fullscreen/page_turn.rs:2004-2023`) で決まり、動画・音声は `GridItem::has_page_data` (2019-2022) で、既知のアニメーションは
  `fs_entry_is_animated` (2007) で対象外になる。アニメーションの先頭のフレームだけを保持する状態も対象外 (再レビューの確認)。
  したがって、通常の新しい演出の始まりで `Continue(Media)` の状態になることは無い。これとは別に、**既存の barrier が残る遷移** (演出の
  barrier が有効なまま、表示先の項目や状態が変わる場合。例: 継続の行き先や、演出中の操作で今の項目がメディアの文脈になる場合) で
  `Continue(Media)` になり得るかは確かめていない (未確認)。実装担当が確かめ、起き得るなら R19・R21 の `Continue(Media)` の検査を
  その遷移で行う。起きないなら、`Media` は handler の振り分けとしてだけ働き、R19・R21 の該当部分は resolver の値と handler の分岐の
  単体の検査で行う。

---

## r1 の指摘と改訂の対応

r1 (fcb2bd195) への独立設計レビュー (GPT-6.1 Sol / xhigh、read-only) の判定: 構造的修正への合意 AGREE、判定 REVISE。
§6.1 の共有 Context の形は本番と一致と確認された。r3 (9e3d13576)・r4・r5 (d0dd94bfd)・r6 (efa1bdc50)・r7 (8296fcc44) への再レビュー (同) の判定も AGREE、REVISE。

| 指摘 / 版 | 内容 (要約) | 対応 |
| --- | --- | --- |
| P1-1 | ROOT の popup によるナビゲーションの止めが、子の入力へ混ぜると失われる。ROOT で判定した操作別の許可を運び、popup 中のナビゲーションの拒否と、今許可されている操作の維持を両方検証する | r2: 出どころを保つ scope の形にし、ROOT pass の判定を運んだ。**r3: ROOT のキーを ROOT の pass で ROOT の ctx のまま処理するので、`fs_navigation_front_menu_presented` (`in_page_scroll.rs:546-555`) の送り元の確かめがそのまま働く (§3.6)。テスト R3a〜R3d** |
| P1-2 | 子に押し続けの許可が無く、自動繰り返しだけの入力は捨てられる。維持する挙動と渡す証拠を確定し、初めての押下と自動繰り返しだけのフレームを分けた回帰を入れる | r2: ROOT の押し続けの許可を運んだ。**r3: D は ROOT の ctx で `consume_page_turn_chord_inner` → `page_turn_chord_held` → `key_held_via_os(ROOT)` (`keymap.rs:10553`・10754-10793・11402-11412) を通るので、演出の無いときと同じ証拠で同じ結果になる (§3.6)。テスト R4a〜R4e** |
| P2-1 | ROOT の `FocusedUi` を一律に拒否するのは、通常経路と同じ所有条件ではない | r2: 非テキストの `FocusedUi` を渡し owner を運んだ。**r3: A と D が ROOT の owner を読む今の関数 (`consume_still_reader_close_key`、`fullscreen_raw_key_permit`、`edit_history_key_permit`、`keyboard_input.rs:454-509`) をそのまま使う (§3.3・§3.6)。テスト R5a〜R5c** |
| P2-2 | native の fixture が global の frame を ROOT の入力で置き換え、兄弟の edge の不変を確かめられない | r2: `set_test_routed_frame` に到着順の 1 本の列、子自身の event の map。**r3: 同じ fixture に、A → 全画面の pass → D の 3 つの呼び出しを本番の順で入れた (§6.1)。テスト R9・R14** |
| r3 (Q5 への切り替え) | 利用者の判断 (2026-12-05): Q5 を採る。1 フレームの遅れは了承、案 A の共通部品への変更はしない | ROOT のキーを子の pass へ渡すのをやめ、ROOT の pass の中で A (描画の前) と D (描画の後) に分けて処理する形に書き直した。全画面の pass の結果は `FullscreenViewerPassOutcome` で受ける (§3.1)。共有 Context の比較に頼っていた 3 か所を ROOT の引数ごと消す (§1.4)。D の本体は演出の無いときの ROOT 経路と同じ関数 (§3.4)。r2 の scope と key_input・keyboard_input・keymap・in_page_scroll の変更はすべて取り下げた。Q1〜Q4・Q6 は r3 で置換、Q5 は決定、Q7〜Q10 を追加 |
| r3 再レビュー P1-1 (9e3d13576 へ) | `FullscreenViewerPassOutcome` が描画関数全体の終了・移動の結果を表していない。footer で右クリック・メニューからの終了と移動が dispatch され、本から親一覧へ戻る終了は `pending_return_to_parent` を立てて `fullscreen_idx` を残すので、`exited == false` のまま ROOT の D が走り得る。`continuation_committed` だけでは子の通常入力の移動を ROOT のスクリプトへ伝えられない。回帰「親一覧への終了の受付 + ROOT の B」「子の移動の受付 + 移動を含む ROOT のスクリプト」を足す | **r4**: 結果の欄を `exit_accepted` / `navigation_accepted` に替え、footer まで含めた受付を列挙した (§3.1)。終了の受付は `frame_exited`・footer の close・pass の後の `pending_return_to_parent`。移動の受付は今のスクリプトの検査 (36117-36122) と同じ集合で、helper を共用する。D は終了の受付で取りやめ、移動の受付で ROOT の移動を全部捨てる (§3.4、Q11)。テスト R16・R17・R17b |
| r3 再レビュー P1-2 | A は既存の ROOT handler が終了キーの前に通す保護 (シーク列の popup の早期 return 37795、スライドショー設定のフォーカスの早期 return 37812 など) を通らない。適用条件を列挙し、popup が Esc / Enter を持つ場合をテストする | **r4**: A の終了キーの受付条件を表にした (§3.3)。handler の前段の保護に当たる状態では A は終了キーを受けず、D (handler そのもの) に任せる。§3.6 に、A は受付条件で、D は handler で満たすと書き分けた。テスト R18 (シーク列の popup の Esc / Enter、スライドショー設定のフォーカス)・R19 (表の各行)。表と handler の二重の記述は Q12 |
| r3 再レビュー P2 | R1 の「ROOT の Esc の native の押下が残らない」は、固定の Esc の消費が egui の event だけを取り除く今の処理と合わない | **r4**: 実装の基点を §1.723 (ce0514ada、`consume_fixed_escape`) の取り込み後の master にし、終了キーの Esc はその helper で egui と native の両方を消費すると書いた (冒頭・§3.3・§7)。R1 の期待はその前提で保つ |
| r3 再レビューで確認された点 | Q9 の `request_repaint` は症状パッチではない、消す 3 か所の説明は正しい、D が ROOT の handler を通る範囲で r1 の指摘 (自動繰り返し・`FocusedUi`・送り元の popup の止め) は保てる、fixture は適切 | Q9 を「r4 で合意済み」とした。ほかは変更なし |
| r4 再レビュー P1-1 | Q11 は戻り値の移動欄を捨てるだけでは成立しない。見開きずらし (35495)・見開きステップ (`spread_step.rs:124`)・スタック移動 (40372) は欄を立てずに継続を直接登録し、commit の後は組み合わせの変更・直接の移動が handler 内で先に走る。段階の引数から移動の可否を受付箇所まで渡して副作用の前で止め、受付の結果を実際の受付箇所から集計する。R17b にこれらを加え、継続と組み合わせの状態も検査する | **r5**: `FsNavigationBudget` を `FsKeyAction` の欄として受付箇所まで渡し、副作用の前で `admit()` する (§3.4)。`outcome.navigation_accepted` は予算の記録を写す (§3.1)。ROOT の D だけ `Gate`、全画面の pass と演出の無い経路は `Record` (Q14)。R17b を (i)〜(iii) に広げ、継続の待ち行列・見開きの組み合わせ・スタックの位置・履歴を検査する |
| r4 再レビュー P1-2 | オーバーフローのパネルはキーを所有せず、閉じてから同じキーの処理を続ける (37821)。r4 の除外では ROOT の Esc でも子の commit が先、終了が後になる。キーを別の UI が所有する場合と、パネルを閉じて終了へ進む場合を分ける。R19 に「commit できる継続 + パネル + ROOT の Esc で commit・履歴・ロードが起きない」を加える | **r5**: resolver の `Owned(..)` と `Proceed { dismiss_overflow_panel }` に分けた (§3.3)。パネルは A でも閉じてから終了へ進む。r4 の表にあった前面 UI・コンテキストメニュー・IME は前段の早い return ではないので resolver から外し、終了キーの判定関数の中の共用の条件とした。R19b を追加 |
| r4 再レビュー P1-3 | A より先に成立する別の操作との優先順位が決まっていない。重複割当は警告だけで割当が保持される (`keymap.rs:8928`)。`FsClose` と `ToggleAlwaysOnTop` が同じキーなら、通常の経路では最前面の操作が先に消費する (37883) が、A は先に閉じる。前段の振り分けを副作用の無い resolver にまとめ A と handler で共有する。重複割当で通常経路と結果が一致することを回帰にする。共有のキー部品との関係を確かめる | **r5**: 状態による振り分けは `FsKeyPrefixRoute` で共有した (fullscreen の handler の内側の整理で、共有のキー部品は変えない)。keymap の操作による先取りは、消費せずに押下を判定する関数が keymap に無い (診断用の peek だけ) ので、押下ではなく割当の設定から `exit_chord_contested` で判定し、重なれば A は受けない (既存の公開の読み取り関数だけを使う)。崩れる順は Q13。R20 (重複割当で演出の有無の結果が一致、`ALL_ACTIONS` の一覧での確認) を追加。正しい判定に keymap の変更が要ると分かったら実装担当は止める |
| r4 再レビュー P2 | R16 の例 (HUD の × と Esc) は `frame_exited` で検出できる。`frame_exited == false` のまま footer に終了を渡す経路を明記し、通常の画像の終了と、`fullscreen_idx` が残る親一覧への終了で、`exit_accepted` と D の不実行を検査する | **r5**: §3.1 に footer へ終了を渡す経路を列挙した。R16 をコンテキストメニューの「閉じる」・全画面のキーの終了・主ボタンのクリックの終了で、(a) 通常の画像、(b) 親一覧へ戻る終了 に分けた |
| r4 再レビューで確認された点 | ROOT のキーを ROOT の pass / ctx で処理する方向は構造的修正。Q9、共有 Context の fixture、消す 3 か所、§1.723 を前提にした修正は合意を維持。「全画面の移動を優先する」方針にも合意 | 変更なし |
| r5 再レビュー P1-1 (d0dd94bfd へ) | Q13 の割り切りに合意しない。設定全体の `exit_chord_contested` は、`FsClose` と `ToggleAlwaysOnTop` を F24 に重ねただけで、重複していない固定の Esc や Backspace まで A を通らなくする。公開の非消費の `pressed_action` (9907) があり、「keymap の変更が必須」は再検証が要る。今回の入力と実際の先取り条件に判定を絞り、例外が残るなら Q5 から変わる範囲として判断を取り直す。R20 に重複設定下の独立した Esc / Backspace と commit できる継続の組み合わせを足す | **r6**: 設定全体の判定をやめ、先取りの操作 (handler が終了キーより前に keymap で消費する操作、行き先の文脈ごと) が終了キーと同じ chord でそのフレームに押されたときだけ A は受けない (§3.3、§2.1 の S2)。`pressed_action`・`effective_chords` は `pub` で keymap は変えない (コードで確認)。残る差は自動繰り返しの 1 件で、Q5 から変わる範囲として Q13 に挙げた。R20 を (a)〜(f) に直し、(d) 独立した Esc / Backspace + commit できる継続、(e) 一覧の検査で先取りの一覧の漏れと余分の両方を検出、(f) 残る差の記録 |
| r5 再レビュー P1-2 | `Gate` が ROOT 内の既存の優先順まで変える。`admit()` は成功で即座に受付済みになるが、欄の設定は最終の移動とは限らない (Next の後に Prev が同じ `page_nav` を上書き、40504・37492)。子の移動が無くても先の要求が勝つ。子による抑止と ROOT 内の要求の選択を分ける。R17b に「子の受付なし + ROOT に複数の移動入力」を加え、演出なしの結果と行き先・`operation_id` を比べる | **r6**: 統括の指示で仕組みを減らす案を比べ (§2.1)、予算と `admit()` をやめた (S1)。D は、全画面の受付があれば handler の既存の `navigation_allowed` (38692、前面 UI の止めと同じ値) を偽にして呼ぶ。値は handler の呼び出しの間変わらず、何も記録しないので、ROOT 内の選択は今のまま。失うものと頻度は §2.1、Q15。R17b に (iv) を足し、(i)〜(iii) を S1 に合わせて直した |
| r5 再レビュー P2-1 | 予算への集約で既存の拒否条件を落とさない指示が要る。`navigation_already_accepted()` は終了と `page_transition` を含み、スクリプトの検査は `pending_return_to_parent` も含む。評価の `Rebased` (39334) は移動の欄を立てない。何を受付済みと数えるかを設計で確定し、終了・親一覧への帰還・評価による再配置とスクリプトの回帰を足す | **r6**: 今のスクリプトの検査の集合を正本にし、式を 1 つの helper に移してスクリプトの検査と `outcome.navigation_accepted` が共用する (§3.1)。足し引きは表にした (評価する時点を footer の直前まで延ばす 1 点だけ足す。演出中の継続の直接登録・演出の無い分岐の `stack_jump`・スライドショーのタイマーは足さない、理由つき)。評価は止めず、`Rebased` は集合に入る。R17c (a)〜(d) を追加 |
| r5 再レビュー P2-2 | resolver が前処理と後段の行き先を同時に表せない。パネルを閉じた後に範囲選択・編集・メディアへ進む場合、「閉じる」と「その先」の両方が要る。Media は一律に戻る所有者ではない (38411)。処理を終える所有者と処理を続ける文脈を分ける。パネルと後段のモードの共存の比較テストを足す | **r6**: `FsKeyPrefixRoute { prelude: FsKeyPrelude, disposition: Terminal(owner) / Continue(context) }` にした (§3.3)。`Media` は `Continue` の文脈で、A は先取りの操作が押されていなければ終了キーを判定する。`Terminal` には実際に早い return をする分岐だけを入れる (実装担当が確かめる)。R19 を直し、R21 (パネル + 範囲選択・編集モード・アニメーション) を追加 |
| r5 再レビューで確認された点 | r4 の P1-2 (パネルと終了の順) と P2 (footer 経由の終了のテスト) は解消。ROOT の pass / ctx に入力の所有を戻す修正への構造的合意を維持。Q9、共有 Context の fixture、3 か所の削除、§1.723 の取り込みの前提も変更なし。先頭で 1 回 resolver を求める方針は可能 | 変更なし |
| r6 再レビュー P1-1 (efa1bdc50 へ) | 子が継続を直接登録しても `navigation_accepted` が偽で、ROOT は `Open` で処理される。Ctrl のフォルダ移動は dispatcher の barrier の条件から外れ (48073)、コンテキスト移動 (48234) へ進むので、継続の先着の規則では止まらない。「集合に足しても結果は同じ」は成立しない。R17b(iii) に「子の直接登録 + ROOT の Ctrl 移動」を足す | **r7**: 全画面の pass の間に継続の枠が子によって空から埋まった事実 (`continuation_filled_by_pass`、描画の関数の局所変数で入口と出口を比べる) を `outcome.navigation_accepted` に足した (§3.1 の表、全画面の pass のスクリプトの検査は今のまま)。止まる範囲は Q15 の表に入れた。R17b(iii) を直し、Ctrl のフォルダ移動の場合と、pass の前から埋まっていた場合を足した |
| r6 再レビュー P1-2 | 先取り判定が `FsBackToList` の消費順を再現していない (`FsClose` は 38694、`FsBackToList` は評価のキー 39296 より後の 39860)。`FsBackToList` を評価解除の F6 に重ねると、通常経路は評価が先で閉じないのに A が先に一覧へ戻る。R20 の一覧の検査を両方に | **r7 (設計担当の判断で S2 を置き換え)**: 押された chord で判定するのをやめ、終了の操作ごとに割当の設定 (`binding_conflicts()`) から専用 / 共有を決め、共有の操作は A で受けず D に任せる (§3.3、§2.1 の S3)。消費の順を A で再現する必要が無くなった。R20 (c2)・(d) で `FsBackToList` も検査する |
| r6 再レビュー P1-3 | Q13 の no-repeat の説明と R20(f) の期待が逆。`consume_action_no_repeat` は繰り返しを実行しなくても押下を消費する (`key_input.rs:5222`、`keymap.rs:10884`・10927)。F24 の繰り返しの例では、通常経路も D も `FsClose` を読めず、最前面の操作も再実行されず閉じない | **r7**: S3 で A が押下を見なくなったので、誤った説明と R20(f) は記述ごと消えた。訂正の経緯を Q13 に書いた。共有の操作の繰り返しは R20 (c1) で「演出の無い経路と同じ (再実行されず閉じない)」を確かめる |
| r6 再レビュー P1-4 | `pressed_action(p)` と割当の集合の積では、押された chord を特定できない (`FsClose = F24`、`ToggleAlwaysOnTop = F24, F23` で、F23 の繰り返しと独立した Esc が同じフレームだと A が止まり、Esc が commit の後になる) | **r7**: S3 で押下の判定そのものを無くした。例の設定でも固定の Esc は専用なので A が閉じる。R20 (b) に加えた |
| r6 再レビュー P2 | Q15 の「今の規則と同量」は誤り。旧分岐が捨てていたのは `page_nav` と `jump_to` だけで、S1 はコンテキスト移動とページ内スクロールも止める。移動を含むスクリプトは検証で全体が拒否される (`contract.rs:416`) ので、`["FsZoomIn","FsPageNext"]` のズームも実行されない。止める範囲と R17 の期待を設計で確定する | **r7**: §2.1 に「S1 で止まる操作の範囲」の表 (旧規則との対照つき) を置き、Q15 を書き直した。R17 の期待を「全体が拒否され、ズームも実行されない」で確定した |
| r6 再レビューで確認された点 | r5 の Gate の優先順の変更、終了・`Rebased` の拒否条件の欠落、resolver の表現不足は解消。S1 の簡素化は妥当。Q14 の `stack_jump` の除外は限定の例外として許容 (例を回帰に固定する)。構造的合意を維持 | R17d で Q14 の例を固定した。ほかは変更なし |
| r7 再レビュー P1-1 (8296fcc44 へ) | S1 は先に消費する consumer を止めるので、共有キーでも結果が変わる。`FsBackToList` と `FsPageNext` を F24 に重ねると、通常の handler はページ送り (38836) が先に消費して `FsBackToList` (39860) は発火しないが、D が `ViewerAccepted` だとページ送りの消費が飛ばされ、残った F24 で一覧へ戻る。既存の先取り消費で後段の終了へ渡らなかったキーを終了へ流さない設計が要る。R20(d) に commit を成立させる例を明記する | **r8 (統括の方針)**: 消費の順を再現する方向に広げず、全画面の受付があるフレームでは ROOT の D を丸ごと行わない (S1')。handler を呼ばないので、後段の consumer へキーが流れる組み合わせは構造上起きない。S1 の仕組み (`FsNavigationAdmission`、38692・40222-40224・35973 の変更) は撤去した。S1' と「S1 のまま直す費用」を §2.1 の表で比べ、失うもの (移動以外のキーの 1 回分) は Q15。読まれなかったキーが `render_main_bars` まで届く扱いは前面 UI のときと同じと確かめた (§2.1、R23)。R20(d) にこの例を置いた |
| r7 再レビュー P1-2 | `binding_conflicts()` だけでは専用を証明できない。予約一覧の外の固定キー (Ctrl+Alt+Shift+D、`consume_fixed_page_turn_chord` の Shift+矢印の別名) があり、警告の出ない設定でも共有になり得る。固定一覧と判定方法を設計で確定し、Q13 の「警告を見て作った設定に限る」を直す。R20 に警告が空の固定キー衝突を足す | **r8**: handler (37727-39860) をたどり、`Continue` の行き先で終了の操作より前に消費される keymap の外の chord を §3.3 の表に確定した (FX1 Ctrl+Alt+Shift+D は 38694 より前で `FsClose`・`FsBackToList` に、FX2 Shift+矢印は 38694 と 39860 の間で `FsBackToList` に効く。修飾なしの矢印と修飾付きの Esc と F12 は予約・keymap の操作として conflict に出る)。専用 / 共有は `binding_conflicts()` とこの表の両方で決める。既定の割当では重ならないことを確かめた。Q13 を「設定 (割当または固定キー) で先行の consumer と重なる場合に限る」に書き直した。R20(f) を追加 |
| r7 再レビュー P2 | 既定の F12 と Enter が同じフレームに届くと、通常の handler は F12 を処理して戻る (37908) が、S3 の A は専用の Enter で先に閉じる。警告設定に限らない差。Q5 の帰結として採るなら優先順を明記し回帰に固定する | **r8 (統括の判断で受け入れ)**: Q5 の「終了を先に解決する」から導かれる優先順として §3.3・§3.7 の 3 に明記し、Q16 と R22 で固定した。R20(e) の既定の同等性は単一の終了の入力に限ると書いた |
| r7 再レビューで確認された点 | r6 の直接登録の集計、no-repeat の期待、複数割当の再現例、Q15 の範囲表は修正済み。構造的合意を維持。修飾付きの Esc の予約衝突は §1.723 の取り込みを前提に検出できる | 変更なし (§2.1 の S3 の形に、§1.723 を前提に修飾付きの Esc を検出できると書いた) |
| r8 再レビュー P1-1 (64006ff10 へ) | 固定のメタデータ Redo が一覧から漏れている。`handle_meta_undo_keys` (39441) は `FsBackToList` より前に固定の Ctrl+Y / Ctrl+Shift+Z を消費し (keymap.rs:9827)、履歴が空でも消費する。`FsBackToList = Ctrl+Y` は警告が空で専用と判定され A が閉じるが、通常の handler は Redo が先に消費して閉じない。FX3 として加え (影響は `FsBackToList` だけ)、R20(f) に警告が空・履歴が空でも一致する回帰を足す。`MetaRedo` は `KeyAction` でないので R20(g) では捉えられない | **r9**: §3.3 の表に FX3 (Ctrl+Y・Ctrl+Shift+Z、39441 → `undo_ops.rs:369-377` → `keymap.rs:9827-9830`、`FsBackToList` だけ、`binding_conflicts` で検出されない) を加えた。一覧の作り方を、handler の本体だけでなく `ctx` を渡して呼ぶ helper (約 40 種) の本体まで検索する手順で書き直した (§3.3 の「一覧の作り方」)。たどり直しで、`Continue(Media)` の経路に状態で変わる固定の消費 (動画のタイル表示・シーク列の Esc 63955-63963、タイル表示の Ctrl / Shift 付きの左右 63785-63830、音楽ビューの左右 38625・38634) が多いことが分かったので、一覧を広げる代わりに A が終了キーを判定する文脈を `Continue(Ordinary)` に絞った (§9.2 Q17)。R20(f) を定数から生成する (f3) と、履歴が空 / ありの両方の (f4) に書き直し、`KeyAction` でない消費を捉える chord の総当たり (h) を加えた |
| r8 再レビュー P1-2 | S1' で残した Esc が後段の検索終了へ流れる。現在地フィルタのバーを残しテキストにフォーカスを置かずに閲覧、`FsBackToList = Esc` で固定の Esc を共有、commit のフレームに ROOT で Esc → A は受けず、S1' は D を省いて Esc を残し、`route_search_escape` (app.rs:106494) がフォーカス無しでも `closable_owner()` (pinned_search.rs:1421) で検索を終了する。popup の場合は `app_escape_allowed` で遮断されるので R23 の比較では保証できない。D 省略後の入力所有を後段まで確定し、R23 は後段まで通して検索状態の保持を検査する | **r9 (統括の方針)**: 演出中に ROOT へ届いたキーは全画面が所有する (不変条件 3b)。D を行わないフレーム (受付・終了の受付・経路の変化・宛先の不一致・走らない) では、そのフレームの ROOT のキーの押下を全画面が所有して捨てる (§3.4 の「D を行わないフレームの ROOT のキー」)。演出の無い経路で後段がキーを見ないのは、グリッドとクリップボードは `fullscreen_root_key_handled`、`route_search_escape` と一覧の部品は handler の消費によるもので、D を行わないフレームでは既存の `keyboard_input::claim_local_key` で同じ形の消費をする (新しいフラグ・状態は無し)。ROOT のテキスト入力 (IME を含む)・モーダルが所有するときは捨てない (handler も取らない)。後段の 5 つの consumer を表にした。R23 を `App::update` の後段まで通し、検索バー・条件・下書き・`closable_owner()` が変わらないことと、テキスト入力の所有では演出の無い経路と一致することを検査する形に書き直した。r8 の「前面 UI のときと同じ」の記述は誤りとして消した |
| r8 再レビュー P3 | フォルダペインの矢印の操作は描画の側ではなく `handle_folder_pane_keyboard` (app.rs:62265) にあり、`handle_keyboard` ごと省略されるのでツリーのカーソル移動は起きない。egui 部品のフォーカス操作とツリー操作の期待を分けて書く | **r9**: §2.1 で、ツリーのカーソル移動は `handle_keyboard` → `handle_folder_pane_keyboard` にあり、演出中は `fullscreen_root_key_handled` で D の有無に関わらず動かないこと、egui の部品のフォーカスの移動は pass の始めに egui が決める別の仕組み (Tab は mIV の方針で無効、矢印は未確認) で本書の変更の影響を受けないことを分けて書いた。R23 (f) で固める |
| r8 再レビューで確認された点 | r7 の P1-1 は S1' で解消、P2 は Q16・R22 で優先順が明確になった。S1' の簡素化と R22 の優先順に合意。構造的合意 (AGREE) を維持 | 変更なし |
| r9 再レビュー P1-1 (508c8acc3 へ) | egui の押下の event を列挙する手順では native だけの押下を claim できない。`exit_accepted` のフレームでは `main_viewer_blocked` が子の終了の後に計算されて偽になるので、「一覧のショートカットは止まっている」前提が成り立たない。演出中に ROOT へ native だけの F12 が届き、子の × が閉じると、F12 が `update_phases.rs:1022` に読まれ別窓の設定を反転・保存し得る。ROOT の native の押下も排出する設計にし (`consume_all_key_down_with_result`)、R23(b) に「子の終了 + native だけの F12」を足す | **r10 (統括の方針)**: 排出を update の D の位置の直後の 1 か所にまとめ、演出中のフレームでは A・D の処理に関わらず ROOT の残りの押下を全部排出する (§3.4 の「演出中のフレームの ROOT のキーの排出」)。native は既存の `key_input::consume_all_key_down_with_result(ROOT, true, |_| true)`、egui は既存の `claim_local_key` を使い、共有の部品は変えない。排出は一覧のショートカット (106486) より前なので、`main_viewer_blocked` が偽になっても届かない。テキスト入力・モーダルの所有は除く (r9 の条件を保った)。R23(b) に子の終了 + native だけの F12 (設定 `detached_viewer_enabled` が変わらず保存も起きない) を足し、宛先の変化と親一覧へ戻る受付でも行う |
| r9 再レビュー P1-2 | A が閉じたフレーム (`Closed`) を捨てる処理から外しているので、R22 の既定の F12 + Enter で A が Enter で閉じても F12 が残り、後段の `input_main_grid_shortcuts` が実行し、`app.rs:98125` で設定を反転・保存する。A で終了が成立したフレームの残りのキーも同じ所有境界で扱い、R22 を update の後段まで通して設定値が変わらないことを検査する | **r10**: `Closed`・モーダル・embedded の静止画を含め、A が演出中の分岐に入ったフレームはすべて「演出中のフレーム」として `FullscreenRootFrameInput { after_viewer }` を返し (A で閉じた等は `after_viewer: None`)、update の 1 か所で排出する。除外の分岐と、理由ごとに捨て方を分ける r9 の表は無くし、1 つの規則にした。D が走ったフレームでも D が読まなかったキーは排出されるので、演出の無い経路との差を §3.4 の表に書いた (失うのは ROOT の非テキストの部品へのキーで、まれな組み合わせなので止めずに進めた)。R22 に、update の後段まで通し F12 が一覧のショートカットにも届かず `detached_viewer_enabled` が変わらず保存も起きないことを、egui の event 付きと native だけの両方で確かめる検査を足した。R23(g) で排出がどのフレームでもちょうど 1 回であることを確かめる |
| r9 再レビューの Q17 への指摘 | Q17 の方向には合意。ただし commit が成立したフレームでは D 自体を省くので、終了キーはそのフレームには処理されない。子が移動を受け付けなかったフレームだけ、D が終了を処理する。通常の新しい演出では動画・音声 (`has_page_data`) と既知のアニメーション (page_turn.rs:2004) とアニメーションの先頭フレームだけを保持する状態は対象外。既存の barrier が残る遷移とは分けて記録する | **r10**: Q17 の費用の説明を「D が走るフレーム (全画面の pass が移動を受け付けなかったフレーム) でだけ D が終了を処理し、commit が成立したフレームでは処理されず排出される」に直した。通常の新しい演出の対象外の範囲 (`page_turn_view_eligible`、2004-2023) を Q17 に記録し、既存の barrier が残る遷移で `Continue(Media)` になり得るかは未確認として分けて書いた。§3.3 の `Media` の記述も合わせた |
| r9 再レビューで確認された点 | FX3・R20(f)/(h)・フォルダペインの説明は r8 の指摘に対応。Q17 の方向に合意。ROOT の pass / ctx に入力の所有を戻す本体への構造的合意 (AGREE) を維持 | 変更なし |
| r10 再レビュー P2 (d28e96a46 へ、判定 ACCEPT WITH CHANGES) | `consume_all_key_down_with_result` は離しを残すが、その後の `claim_local_key` が同じキーの native の edge を押下・離しとも除去する (keyboard_input.rs:245)。同じフレームに native と egui の B の押下・離しがあれば native の離しも消え、R23(e) の期待と矛盾する。egui 側は `InputState.events` の `Key { pressed: true, .. }` だけを除去する形にし、R23(e) に両系統の押下・離しの組を明記する | **反映**: egui 側を `InputState.events` からの押下の `Key` event の `retain` による除去に替え、`claim_local_key` は使わないと明記した (§0、§3.4 の手順 2、§3.8、§4、§7 の 5d)。共有の部品は変えない。R23(e) に、native の押下・離しの edge と egui の押下・離しの event が同じフレームに両方ある場合 (自動繰り返しを含む) を足した |
| r10 再レビュー P3 | `Copy` / `Cut` はテキスト入力とクリップボード処理以外に egui のラベル選択も読む (label_text_selection.rs:351)。意味の event を残す仕様と押下を排出する保証を分けて書く。後段の一覧に `handle_delete_key` (app.rs:106567、`pressed_action(GridDelete)`) が抜けている。排出で止まるので guard は不要だが一覧に足す | **反映**: §3.4 の手順 3 を「排出しないもの (仕様)」と「押下の排出の保証」に分け、意味の event を読む処理にラベルの文字選択を加えた (演出の無い経路と同じで、本書は変えない)。後段の表に `handle_delete_key` を足した (押下が無いので止まる、guard は要らない) |
| r10 再レビューで確認された点 | r9 の P1 2 件は解消。新しい P1 は無い。メニューバーは関数の末尾まで確かめ、排出の後に押下を別の経路から戻す処理は無い。embedded でも全画面のキー処理と footer は排出より前に終わり、親一覧への帰還の要求は押下とは別の状態なので残る。`section1676` の検査を `after_viewer.is_none()` へ変える判断に合意。Q17 の説明と対象外の範囲は妥当。排出は明示したフレーム単位の入力の所有を完結させる処理で、症状を隠す一括 reset ではない。構造的合意 (AGREE) を維持 | 変更なし (§3.4 の「メニューバーは読みの範囲 (先頭から約 550 行)」を、再レビューが末尾まで確かめた旨に直した) |

r1・r2 (退けた版) の要約:

- r1 (fcb2bd195): ROOT pass で ROOT の edge と `Event::Key` を取り出し、配送先へ書き換えて全画面の入力に混ぜ、全画面の pass で
  1 本の流れとして処理する案。出どころが失われ、P1-1・P1-2・P2-1 を満たせなかった。
- r2 (145bb47ac): 出どころを保ち、ROOT の材料と所有の事実 (owner・許可・前面 UI の止め・編集履歴の材料) を値で運び、
  全画面の pass の 2 か所で「ROOT 由来の scope」を開いて処理する案。判定は満たすが、key_input・keyboard_input・keymap・
  in_page_scroll の消費と許可の関数すべてに scope の分岐が要った。利用者の判断で Q5 に置き換えた。

## 設計担当 (ClaudeCode) の判断 r3 (2026-12-05、Q5)

- 構造的修正であることに同意する。共有 Context の比較 (子の pass の中では常に子を指す) に頼る 3 つの分岐を消し、ROOT のキーは ROOT の pass で ROOT の ctx のまま、演出の無いときと同じ ROOT 経路の関数で処理する。新しい App / bundle の状態・時間窓・guard を足さない。
- Q8 (同じフレームの全画面の × と ROOT の Esc): 受け入れる。別々の窓でクリックとキーが同じフレームに重なる場合に限られる。
- Q9 (D の後の request_repaint): 利用者が了承した「結果が 1 フレーム遅れて描かれる」を成立させるための、次のフレームを作る要求であり、症状を隠す追加の repaint ではないと判断する。独立レビューの合意を求める。
- Q7 (`FsScriptEntry::ForwardedKey` の削除): 生成元が無くなるので消してよい。テストの対象から外す理由を設計書とテストのコメントに書く。
- 残りのキーの処理順が「ROOT が先」から「全画面が先」に変わる点は、利用者が選んだ Q5 (描いた後に ROOT の残りのキー) の帰結として受け入れる。
- テストの範囲: update の順を変える共有の経路なので、ブランチでは関連テストを流し、lib 全件は統括の取り込みの後の回に任せる (CLAUDE.md のテストの段階分け)。

## 設計担当 (ClaudeCode) の判断 r6 (2026-12-05、r5 への再レビューを受けて)

- 統括の指示 (仕組みを減らす案を先に比べる) に従い、§2.1 の S1 と S2 を採る。r5 で足した移動の予算と設定全体の重複判定は撤去する。
- S1 (**r8 で S1' に置き換えた**、下の判断 r8): 全画面の受付による ROOT の移動の止めは、handler が前面 UI のときに使う既存の `navigation_allowed` に 1 項を加えるだけにする。
  ROOT 内の優先順は今のまま。失うもの (そのフレームの ROOT の移動のキーと自動繰り返しの 1 回) は Q15 で受け入れる案。
- S2 (**r7 で S3 に置き換えた**、下の判断 r7): 重複割当は、先取りの操作が終了キーと同じ chord でそのフレームに押されたときだけ A が受けない。keymap は変えない
  (`pressed_action`・`effective_chords` が `pub` であることをコードで確認)。自動繰り返しの 1 件の差 (Q13) は Q5 から変わる範囲
  なので、統括経由で利用者の判断を取り直してほしい。
- 「全画面の受付」の意味は今のスクリプトの検査の集合を正本にし、式を共用する (§3.1)。足すのは評価の時点 (footer の直前) だけ。
- resolver は前処理と行き先 (処理を終える所有者 / 処理を続ける文脈) に分ける (§3.3)。
- 凍結の手続きの項目は v5.14.0 に間に合わなくてよい (統括)。

## 設計担当 (ClaudeCode) の判断 r7 (2026-12-05、r6 への再レビューを受けて)

- **S2 を S3 に置き換える** (統括の判断): r6 の再レビューの P1 4 件のうち 3 件 (P1-2・P1-3・P1-4) は、押された chord で先取りを
  判定する S2 から出ていた。押されたキーで判定するのをやめ、割当の設定から終了の操作ごとに専用 / 共有を決める。専用の終了の
  操作は A で受け、共有の終了の操作は A では受けず D (演出の無いときと同じ handler の順) に任せる。消費の順・no-repeat・
  複数割当を A で再現する必要が無くなる。r5 の設定全体の判定との違いは、重なりを持つ終了の操作だけが D に回り、独立した
  Esc や Backspace は常に A を通る点。残る差 (共有の終了の操作に限り commit の後) は Q13 の新しい割り切り。
- 子が継続を直接登録した事実を `outcome.navigation_accepted` に足す (P1-1)。継続の先着の規則の外にある ROOT の移動
  (Ctrl のフォルダ移動) も止めるため。
- S1 で止まる範囲を正確に書き (Q15)、R17 の混在スクリプトの期待を「全体が拒否される」で確定する。方針 (commit と追加の移動を
  重ねない) は維持する。

## 設計担当 (ClaudeCode) の判断 r8 (2026-12-05、r7 への再レビューを受けて)

- 統括の方針: r7 まで毎回別の組み合わせで P1 が出たので、消費の順の再現に手を広げず、もう一段減らす。
- **S1' を採る**: 全画面の受付があるフレームでは ROOT の D を丸ごと行わない。ROOT のキーは消費せず、前面 UI のときに読まれなかった
  キーと同じ扱いにする。一部の consumer だけを止めて後段へ流れる問題 (r7 への P1-1) は構造上起きない。失うのは、そのフレームに
  ROOT で押した移動以外のキー (と共有の終了の操作) の 1 回分。r6・r7 の S1 は撤去する。
- **固定キーの一覧を設計で確定する**: 専用 / 共有は `binding_conflicts()` と §3.3 の固定キーの一覧の両方で決める。既定の割当では
  重ならない。Q13 は「設定 (割当または固定キー) で終了の chord が先行の consumer と重なる場合に限り D に回る」とする。
- **同じフレームの F12 と Enter**: Q5 の「終了を先に解決する」から導かれる結果として受け入れ、R22 で固定する (Q16)。

## 設計担当 (ClaudeCode) の判断 r9 (2026-12-05、r8 への再レビューを受けて)

- **FX3 を加え、一覧の作り方を直す**: r8 は handler の本体だけを検索し、helper (`handle_meta_undo_keys`) の中の固定の消費を見落とした。
  r9 は helper の本体まで検索する手順を §3.3 に書き、網羅の主張はその手順の範囲に限る (2 段目以降は網羅していない)。一覧に無い
  消費は R20 (h) の chord の総当たりで捉える。
- **A が判定する文脈を `Continue(Ordinary)` に絞る**: たどり直しで、メディアの文脈には状態で変わる固定の消費が多いと分かった。
  一覧を状態ごとに広げる代わりに、メディアの文脈では終了の操作を D に回す (組み合わせを減らす側。§9.2 Q17)。
- **D を行わないフレームのキーは全画面が所有して捨てる** (統括の方針): 演出の無い経路で後段がキーを見ないのは handler の消費による
  ので、D を行わないフレームでも既存の `claim_local_key` で同じ形の消費をする。新しいフラグ・状態、後段の consumer ごとの条件は
  足さない。テキスト入力・IME・モーダルの所有は除く。非テキストの部品への Enter などの 1 回分を失うことは、統括の方針に従って
  受け入れる (§2.1 の表、Q15)。
- **フォルダペインの記述を直す**: ツリーの操作 (`handle_keyboard` の中、演出中は呼ばれない) と egui の部品のフォーカス (pass の始めに
  egui が決める、本書の対象外) を分けた。

## 設計担当 (ClaudeCode) の判断 r10 (2026-12-05、r9 への再レビューを受けて)

- **排出を 1 か所・1 つの規則にする** (統括の方針): r9 は「D を行わないフレームだけ、egui の event を列挙して捨てる」形で、理由ごとに
  捨てる / 捨てないを分けたため、native だけの押下と A が閉じたフレームが残った。r10 は、A が演出中の分岐に入ったフレームなら、A・D の
  処理に関わらず、D の位置の直後に ROOT の残りの押下 (egui と native の両方) を全部排出する。除外はテキスト入力・モーダルの所有だけ。
  `FullscreenRootFrameInput` を「演出中のフレーム」の値にし (`after_viewer` は D の有無)、App に状態は足さない。
- **演出の無い経路との差を受け入れる**: D が走ったフレームでも D が読まなかったキーは排出される。差が出るのは ROOT の非テキストの部品へ
  のキー (Enter など) で、演出中に ROOT のフォーカスとその部品のフォーカスが重なるのはまれなので、止めずに進めた (§3.4 の表)。演出の
  無い経路で `Terminal` の所有者が残したキーが後段へ流れ得る点は、本件の範囲外として別件で報告する。
- **Q17 の説明を直し、対象外の範囲を記録する**: 終了キーを D が処理するのは全画面の pass が移動を受け付けなかったフレームだけ。
  通常の新しい演出はメディアの項目では始まらない (`page_turn_view_eligible`)。既存の barrier が残る遷移は未確認として分けた。

## 10. 実装の記録 (2026-12-05 着手、08eda063a の関連 1851 件成功・R23(d) は 2ea13de17 で受付 / 描画の境界の fixture が失敗、修正後は未実行・未取り込み)

- 作業ツリーと基点: `G:\home\mimageviewer-triagefix18`、`fix-897-root-keys-as-values`、HEAD 53d457ada。着手時は clean。
  利用者指示により cargo のビルド・テスト・検証バイナリ作成・commit は行っていない。再現テスト R1 を製品コードより先に追加したが、
  修正前の失敗も修正後の成功も実行では確認していない。実装の独立レビューは未実施。
- `src/ui_fullscreen.rs`: `FullscreenRootFrameInput` から Context を除去し、A / D と残りの押下の排出を ROOT の pass に置いた。
  D は `handle_fullscreen_root_key_input_staged` の `AfterViewer` で、通常経路は `Full`。`page_turn_pre_draw` の有無だけを分け、
  handler とスクリプトの実行・finisher の引数と順は共通。終了キーの消費と適用は `resolve_page_turn_exit_key` / `apply_page_turn_exit_key` で共用する。
  handler の前段は副作用の無い `resolve_fs_key_prefix_route` に集約し、前処理と Terminal / Continue を別々に保持する。
- `fs_exit_binding_share` は keymap の既存の conflict と FX1〜FX3 の定数を読む。通常の静止画の専用終了だけを A で扱い、Media の終了は D へ回す。
  handler の前段と helper (`consume_pipeline_debug_shortcut`、`consume_fixed_page_turn_chord`、`handle_meta_undo_keys` ほか) を照合し、
  Ordinary の固定の消費に FX1〜FX3 以外を追加する変更はしていない。`perf::event("ui", "fs_exit_binding_share", ..)` に経過時間を記録するが、
  上書きの多い設定での計測は実行禁止のため未実施。Q17 の通常の新規演出の対象外は `page_turn_view_eligible` と一致し、
  既存 barrier と Media の残存遷移の実行確認は未実施。
- `render_fullscreen_viewport_with_outcome` は子 pass の再実行を論理和で集計し、途中の終了・描画経路変更と footer の終了要求、
  dispatcher 後の親一覧への帰還、スクリプトと共用する移動の集合を返す。`page_turn_has_continuation` (page_turn.rs) は局所比較のための read-only helper。
  `continuation_filled_by_pass` の観測を加える先は outcome だけで、子のスクリプトの既存の受付集合は変えない。
- `src/app.rs` の描画直後の 1 か所で D の有無を判断し、その後に `drain_root_turn_keys` を呼ぶ。テキスト入力・モーダルは保持し、
  native の押下と egui の押下の Key event だけを排出する。後段の検索終了・一覧ショートカット・部品・削除には guard を足していない。
  embedded の全画面キーと footer は排出より前に終わり、その後の親一覧への帰還は押下とは別の既存状態のまま配送する。
- 同型の入口: main の専用全画面だけが A / D の対象。embedded の静止画は従来の本体で処理し D は無し。active detached は ROOT を拒否する既存条件のまま。
  passive/pinned の別窓・Remote・ゲームパッドは ROOT の clone を受け取らず、既存の入力・継続の経路を保持する。
  open / switch / close / cancel の宛先・所有の判定を追加状態へ移さず、既存の宛先と当該 pass の受付を用いる。
  `page_turn_pre_draw` の旧同一 viewport 二重呼び出しは、同じ frame/source の fact と同じ pointer delivery の観測だった。
  子の 1 回へ整理し、ROOT の fact は ROOT で 1 回観測する。ROOT の focus_lost で子を取り消さない条件は変えていない。

### 10.1 回帰と既存テスト

- R1: `root_escape_during_turn_closes_the_viewport_viewer_in_shared_context` (Esc / Enter、A の終了と native claim)。
- R2: `operation_script_media_same_context_root_keys_run_script_after_viewer_pass` (D でスクリプトと後処理、no-repeat)。
- `page_turn_root_897_*`: 共有 Context の子 pass から戻った時点の ROOT の入力、popup とナビゲーション、初回 / repeat / release / unfocused と通常経路の比較、
  commit と再 pass、子の通常の送りの登録、HUD と footer の終了、専用終了とパネル、共有の割当と FX1〜FX3、Ordinary の公開 Press 操作の重複判定、
  全 KeySlot × 8 修飾 × 2 終了操作の専用 chord の handler 到達性、Terminal と前処理の共存、D の取りやめとスクリプト、宛先の不一致、
  全所有者の押下の排出 (native-only / repeat / 同じキーの離し / 文字・意味の event)、兄弟 context と active detached、App 全体での Enter と F12 の優先を追加。
  fixture は native の列を 1 回だけ設定し、子自身の egui event は viewport ごとの map から渡す。新しい pass の破棄では textures_delta を clear する。
- 実装レビューへの追補 (2026-12-06):
  `page_turn_root_897_direct_shift_step_stack_registration_skips_root_ctrl_folder_navigation` は見開きずらし・ステップ・スタックの実 handler で移動欄を立てずに継続が登録されることと、子の描画結果によって ROOT の Ctrl+Down / B が D を通らず排出されることを検査する。
  `page_turn_root_897_book_parent_return_with_live_fullscreen_idx_drops_root_keys` は実 ZIP の選択した本を開き、キャンバスの終了から親一覧への保留を作り、fullscreen_idx が残っていても ROOT の B / →が動かず、保留を 1 回配送して親一覧へ帰ることを検査する。
  `page_turn_root_897_update_search_bar_keeps_applied_filter_and_draft` は固定 / 一時の実 TextEdit で入力し、Enter で条件を適用し、別の未送信 draft を入力してから R23(a) の commit + ROOT Esc を全 update で通す。適用条件・draft・バー・closable_owner と押下の排出を検査する。
  R23(d) は一時欄について回帰を戻した。新規 `page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary` は全画面中の実 TextEdit をクリックし、演出あり / なしの両方で TextInput の所有、1 字ずつの入力・矢印でのカーソル移動後の挿入、Esc による一時欄だけの終了を全 update で比較する。固定欄が無効となる根拠とは分ける (§10.4・§10.9)。各 phase の排出除外の単体回帰も維持。a14730ce0 の追加回帰は owner ID の観測で失敗。検索欄の実 ID を begin-pass の focused / recovery で比較し、App の共通保護 owner は同じ pass の cache として別に厳密比較する観測へ修正した (§10.10)。3645554d8 は通常側の全入力を通過後、演出側の最初の tick で barrier が落ちた。簡易描画の白い下地と実描画の黒い下地の不一致をなくすため、演出の準備・開始も全体 update の実描画に統一した (§10.11)。演出中のクリック・文字・矢印・Esc と barrier の検査は維持し、同じ演出の Started も要求する。2ea13de17 は wheel を受け付けた直後の Offered を Started と仮定して失敗。wheel 受付フレームと次の incoming 描画フレームを分け、同じ tracker の Offered → Started を要求する fixture へ修正した (§10.12)。修正後は未実行。
  R20(g) は `FS_IMAGE_ACTIVE_SCOPES` と `is_user_facing()` で Ordinary の集合を全列挙し、App を作らない 1 個の Keymap の conflict 表で終了操作との全組を検査する (2026-12-06 の実行後の修正)。実 Full handler と A→D の結果の比較は代表 2 組を別テストに分けた (§10.6)。両者の初期 barrier 条件を同じにして、受付条件と順序の比較を混同しない。
  `page_turn_root_897_fixed_debug_and_shift_arrows_match_ordinary_execution_and_exit` は FX1 の出力要求 1 回と非終了、FX2 の送りの登録と非終了を同じ比較で検査する。デバッグ出力・キャプチャ保存・OS コピーの要求は明示的な cfg(test) の記録先へ差し替え、実ファイル出力・OS clipboard I/O を行わない。キャプチャは既存の pixel work の準備に成功してから要求を記録する。
- §6.3 の既存テストは共有 Context と A → viewer → D の順へ移行した。`ForwardedKey` の列挙は生成元の撤去に合わせて外した。
  `section1676` の期待は利用者が指定した `after_viewer.is_none()` に変更し、その他の状態の期待を維持した。
  ソースを検索するイベント検出テストの更新は、設計担当の追加判断を §6.3 に追記した上で行った。
- 初回の実装セッションでは cargo は未実施。設計担当の f673f0830 の関連テストのビルドは E0599 で失敗し、テストは 1 件も走っていない。今回も cargo は利用者指示により未実施。初回の `rustfmt --check` (直接実行) と `git diff --check` は成功。
  ソース上で旧 API の残存無し、全呼び出しの引数、イベント検出の位置と回数、update の排出が 1 か所であること、変更禁止の製品ファイルが未変更であることを確認した。
  型の確認は参照先と所有権をソースで照合した範囲であり、コンパイラでの確認はしていない。設計担当の nextest の式 (変更した既存テストの名前も含める):

  ```text
  test(page_turn) | test(operation_script) | test(in_page_scroll) | test(still_window_mode_key_tests) | test(fullscreen_root) | test(archive_inner_book_s1) | test(double_click_close) | test(depth_main_window) | test(initial_placement)
  ```

### 10.2 操作スクリプトのイベントと A の順 (追加の確認依頼への回答)

- `on_event` はキー action の消費を契機に直接呼ぶ仕組みではない。`OperationScriptEvents::observe`
  (`src/app/operation_script_runtime/events.rs:146`) が表示状態の識別から Open / View / Page / Select を作る。
  終了キーと ScriptSlot の割当が重なる場合は `fs_exit_binding_share` によって共有となり、A はその終了操作を消費しない。
- ROOT の専用終了の順は通常時と同じ。`input_root_keyboard` (`src/app/update_phases.rs:2511`) から入力の段で処理し、
  `src/app.rs:106251` の入力は `106402` の全画面描画より前。通常時も `fullscreen_root_input_for_frame`
  (`src/ui_fullscreen.rs:35964`) が `handle_fullscreen_root_key_input_staged(..., Full)` を呼び、終了の dispatcher まで処理してから描画する。
  A もこの同じ入力の段で専用終了を処理するので、描画本体のイベント検出 (`src/ui_fullscreen.rs:29768`) を新たに横取りする順序差は無い。
- ROOT のキー起動で変わった状態の検出が同じフレームか次のフレームかには、もともと順序の保証は無い
  ([operation-script-plan.md §イベントの検出位置](operation-script-plan.md)、ROOT の予備経路の説明)。D の変更が次の検出へ入ることは本書 §3.5・§3.7 の変更と一致する。
  この確認のためにイベントの検出位置や実行経路は変更していない。

### 10.3 変更ファイルと理由

| ファイル | 理由 |
| --- | --- |
| `src/ui_fullscreen.rs`、`src/app.rs`、`src/ui_fullscreen/page_turn.rs` | A / D、共通 resolver、描画の結果、継続の有無の読み取り、update の 1 か所の排出 |
| `src/ui_fullscreen/page_turn/input_regression_tests.rs`、`src/ui_fullscreen/operation_script_media_tests.rs` | 再現と回帰 (新規 21 本)、共有 Context fixture、既存の ROOT focus_loss の組み立てを移行 |
| `src/ui_fullscreen/page_turn/merge_tests.rs` | 評価と移動の既存期待を保って ROOT fixture を移行 |
| `src/ui_fullscreen/operation_script_event_tests.rs` | 設計担当の追加判断どおり、消した分岐への assertion だけを外し、検出回数と位置の期待を維持 |
| `src/ui_fullscreen/operation_script_owner_tests.rs` | 生成元を消した `ForwardedKey` の列挙を外す |
| `src/app/tests/archive_inner_book_s1.rs` | 指定の `section1676` の `after_viewer.is_none()` へ変更 |
| `src/app/depth_main_window_tests.rs`、`src/ui_fullscreen/double_click_close_lifecycle_tests.rs`、`src/ui_fullscreen/initial_placement/tests/viewport_input.rs` | 旧描画 API または旧 frame 入口の引数の機械的な移行 |
| `src/ui_fullscreen/in_page_scroll/drag_bound_handler_tests.rs`、`smooth_render_tests.rs`、`src/ui_fullscreen/next_final_demand_tests.rs`、`overview_page_turn_tests.rs` | 同上 (in_page_scroll の製品コードは変更無し) |
| `src/ui_fullscreen/page_turn/` の `clock_tests.rs`、`completion_placement_tests.rs`、`cover_tests.rs`、`coverage_lifecycle_tests.rs`、`crop_order_tests.rs`、`draw_submit_tests.rs` | frame 入口の第 3 引数の機械的な除去 |
| 同ディレクトリの `landscape_tests.rs`、`layout_epoch_tests.rs`、`merge_master_tests.rs`、`page_edit_admission_tests.rs`、`permission_service_regression_tests.rs`、`plain_folder_regression_tests.rs`、`roi_tests.rs`、`slide_tests.rs`、`slideshow_regression_tests.rs`、`wait_indicator_tests.rs` | 同上、既存の状態の期待は変更無し |
| 本書、`docs/page-turn-animation-plan.md`、`keymap-spec.md`、`architecture-overview.md`、`operation-script-plan.md` | 現在の ROOT 処理とイベントの位置、テストの変更理由、未検証の記録 |
| `docs/detached-rework-plan.md`、`docs/next-release-backlog.md` | 設計の構造的合意と実装範囲、未レビュー・未実行の明記、対応行 (既存行の改行を保持) |
| `htdocs/mimageviewer/manual/fullscreen.html` | 演出中にメインへ届くキー、終了の優先、1 コマの遅れと入力の省略を説明 |
| 実装レビュー追補: `src/ui_fullscreen/root_key_effect_probe.rs`、`src/pipeline_debug.rs`、`src/ui_dialogs/context_menu.rs` | R20(g) / FX1 / FX2 の実 handler 比較用の cfg(test) の出力要求の記録。製品の入力の順と外部出力は変更無し |
| 同: `src/ui_fullscreen.rs`、`page_turn.rs`、`page_turn/input_regression_tests.rs`、`src/app/tests/archive_inner_book_s1.rs` | 排出ログの実件数、公開 API を変えない上書き、現キューの検査、共有 fixture と追加 4 テスト (§10.1) |

### 10.4 実装レビュー REVISE への対応と設計担当の判断 (2026-12-06)

- 受領結果: f673f0830 の関連テストのビルドは `Keymap::set_override_chords` の E0599 で失敗 (実行 0 件)。既存テストと同じ `KeymapSettings::set_override_chords` → `Keymap::from_settings` に変更した。製品 Keymap の公開範囲は変えていない。
- 独立実装レビューは設計 r10 を担当した Sol / xhigh、構造的合意 AGREE、判定 REVISE。今回の差分の再レビュー・コンパイル・テストは未実施で、ACCEPT の記録ではない。
- P1: `native_operation_key_edges` は消費されない配送履歴。R1、assert_drained、所有者ごと・兄弟 viewport の押下を現キューの `pressed_key_down` で検査し、離しは `consume_key_edges` の結果で残存と 1 回だけの消費を検査する。操作 ID の元の配送を照合する既存の履歴の使用は残した。
- P2: R20(g) の Ordinary の集合への限定、Full と A→D の結果の比較、FX1 / FX2 の実消費、R17b(iii) / R16 / R23(a) の追加範囲は §10.1 の実テスト名のとおり。既存の期待を弱める変更はしない。
- P3: `drain_root_turn_keys` の native 件数は `consume_all_key_down_with_result(...).matched_count`。A / D が消費済みの Enter 等を排出件数へ含めない。保持する所有者のログの有無も現キューを読む。排出の場所と保持対象は変えていない。
- **設計担当の判断 1 の訂正 2026-12-06: R23(d) を外す判断を一時検索欄について撤回する。** 初回判断は availability が TextEdit も無効にすると解釈したが、一時欄では誤りだった。
  一時欄 (`Local.temporary_id()`) は `src/ui_main.rs:19621-19640` で show_singleline に availability を渡すだけで、`src/ui_history_field.rs:207-210` の enabled は履歴 popup / ▼ 用。TextEdit 自体は `323-331` で有効のまま描く。`src/app/main_chrome.rs:21-35` の gate はモーダル等によるもので、全画面そのものを条件にしない (`src/app.rs:25040-25043`)。従って全画面中にも実フォーカスと文字入力が成立し得る。
  固定欄は別で、`src/app/pinned_search.rs:1478` の availability が `src/ui_pinned_search.rs:207` の add_enabled_ui(enabled.is_ok()) を通して TextEdit 全体を無効にする。main 全画面の拒否は `src/app.rs:67964-67972` / `src/app/pinned_search.rs:1079-1080` による。固定欄に対する判断は維持する。
  一時欄の R23(d) は実 TextEdit と全 update の回帰へ戻した (§10.1・§10.9)。所有者の直接 cache では代用しない。製品の入力順・述語・viewport 経路は変更しない。R23(a) の実入力は従来どおり全画面を開く前に行う。detached の対象外の根拠 (§10.5) も変わらない。
- 今回は製品の入力の順・detached 述語・viewport 経路・待ち時間を変えていない。追加 hook は cfg(test) で明示的な記録中だけ有効。利用者指示により cargo・commit は実行せず、設計担当が上の nextest 式でビルドと実行を行う。
- 静的確認: 修正した Rust 7 ファイルへの直接の `rustfmt --check --edition 2024 --config skip_children=true` と `git diff --check` は成功。新規 hook を含む。型・実行結果の確認は上記のとおり設計担当へ引き継ぐ。

### 10.5 E0624 の修正・テストの静的照合・detached の対象外の確認 (2026-12-06)

- 設計担当の de6dd9e14 の関連テストのビルドは、`archive_inner_book_s1.rs` の `page_turn_has_continuation` が private (E0624) で失敗し、今回もテストは 1 件も走っていない。製品の同メソッドは `page_turn.rs:6285` の `pub(super)` のままとし、当該 assertion を既存の `#[cfg(test)] pub(crate) fn continuation_operation_for_test(&self) -> Option<(ViewerOperationId, usize)>` (`page_turn.rs:1526`) の `.is_none()` へ変更した。どちらも Completing の continuation: Some の有無を見るため、期待を弱めていない。製品の公開範囲や accessor は追加していない。
- 追加・変更テストの呼び出しと宣言をソースで照合した。コンパイラによる型・借用検査の代わりではなく、この範囲では追加の不整合を見つけていない。

| 照合範囲 | 宣言・型・所有の確認 |
| --- | --- |
| App の 2 回帰 → SharedImmediateFrame | `ui_fullscreen.rs:107` / `page_turn.rs:34` の再公開と型・メソッドは cfg(test, windows) 内。install(&Context)、seed_turn(&self, &mut App)、canonical_continuation(&self, &mut App)、root(&self, &mut App, Vec<Event>, Vec<KeyEdge>)、raw(Vec<Event>) を照合。AppTestEnv は DerefMut<Target=App> (`src/app/tests.rs:16006`) |
| App → 継続 / 検索 / テクスチャ / frame | 上記 accessor と `App::page_turn_presentation` は pub(crate)。検索の open_search_shortcut / finish_text_input_submit / closable_owner、source_texture_test_support::seed(&mut App, &Context, usize)、record_page_dims_for_spread(usize, (u32,u32))、cancel_fs_page_load(usize) は pub(crate)。LocalSearchFilter / Submission の非公開フィールドは app の子のテストからの参照で、Clone / Debug / PartialEq / Eq を持つ (`src/app.rs:8436-8454`) |
| Headless update / egui の closure | HeadlessEpiIntegration::new(Context)、update(&mut dyn eframe::App, RawInput) -> FullOutput (`vendor/eframe/src/native/epi_integration.rs:252-264`) と App の trait 実装を照合。依存の miv-test-script-window-witness は Cargo.toml:545 で有効。Context::run_ui の FnMut(&mut Ui)、即時 renderer の 'static callback を照合。Rc/RefCell の clone が所有し、app / output の借用は各 closure / collect の中で終わる。破棄前の textures_delta.clear は維持 |
| ui_fullscreen の子の回帰 / 出力 hook | private の before-viewer / resolver / handle_fs_key_input_with_operation、pub(super) の page_turn_has_continuation は ui_fullscreen の子から見える。handler の &mut Option<ViewerOperationId> と結果 FsKeyAction、Cell の Option<(ViewerOperationId,usize)> (Copy)、Owned の JSON 差分 / CopyText / 回転の比較、cfg(test) の effect capture の FnOnce と戻り値を照合 |
| keymap / native / 直接登録の型 | 上書きは KeymapSettings::set_override_chords(KeyAction, Vec<Chord>) と Keymap::from_settings(&KeymapSettings)。pressed_key_down は Fn(KeyEdge)->bool、consume_key_edges は FnMut(KeyEdge)->bool と (bool,bool)。KeyEdge / ViewerOperationId は Copy。StackView::build の PathBuf / Vec / char / SortOrder と StackMember / ListingSortMetadata を照合 |
| 旧 API の移行先 | 初回実装から今回までの変更された Rust テスト 30 ファイルを棚卸しし、主要 7 API の呼び出しの引数個数を宣言と照合。begin_page_turn_viewer_frame は (ctx, embedded)、render_fullscreen_viewport / with_outcome は (ui)、ROOT の入口は (ctx)、D は (ctx, destination, outcome)、排出は (ctx)。App 側の描画 wrapper も pub(crate) を確認。文字列検索のイベント検出テストと ForwardedKey の撤去は元の変更範囲のまま |

- **detached の演出中の ROOT に A / D / 排出は作用しない** (コード確認。実行確認ではない)。ROOT の入口 `fullscreen_root_input_for_frame` (`src/ui_fullscreen.rs:35968-35986`) は、現在の context の fullscreen_idx が Some、`!viewer_session_is_detached()`、現在の context の barrier が有効、の全条件を満たすときだけ A と Some(FullscreenRootFrameInput) を作る。detached なら fallback の Full handler も同 36323-36327 で false を返し、戻り値の第 2 要素は None。main が一覧 (fullscreen_idx が None) の場合も None。
- `src/app.rs:106251` の ROOT の入力は、同 106307 の `update_active_viewer_context` より前。別窓の描画は `with_active_viewer_context` の中で行い (`app.rs:73038-73172`)、`page_turn_presentation` は bundle の交換対象 (`viewer_context_registry.rs:4759`) で、with_viewer_context_state は元の context を復元する (同 6574-6606)。従って別窓の barrier を main の barrier として参照しない。
- D と排出の製品の呼び出しは `src/app.rs:106408-106412` の `if let Some(root_turn) = fullscreen_root_input` の中だけ。別窓の演出があっても main が一覧ならこの値は None なので、main の検索欄の Key / Text event は今回の排出には届かない。main が自身の全画面の演出も持つときだけ、その main の状態に対して A / D / 排出が働く。detached 述語・viewport・入力経路は今回も変更していない。
- cargo・commit・修正後の独立レビューは未実施。製品の変更は無しで、テストの assertion と本書・detached §11・backlog の記録だけを更新した。
- 静的確認の結果: 上記 30 ファイルの直接の `rustfmt --check --edition 2024 --config skip_children=true` と `git diff --check` は成功。backlog は該当の追補 / 次の 2 行だけを置換し、その他のバイト・改行コードが HEAD と一致することを確認した。型・借用の照合はソースを読んだ範囲であり、コンパイラでの確認は未実施。

### 10.6 関連 nextest の失敗の切り分けと fixture の修正 (2026-12-06)

設計担当の報告: 3716aa76a の関連 nextest は 1849 件。既存の page_turn / operation_script / section1676 / section1341 / section1723_ 等はすべて成功し、新規 §1.897 の 7 件が失敗、R20(g) が 300 秒でタイムアウトした。以下は panic とソースの照合による切り分けで、修正後の cargo・実行・独立レビューは未実施。

| 失敗 | 分類と変更 |
| --- | --- |
| R16 `page_turn_root_897_book_parent_return_with_live_fullscreen_idx_drops_root_keys` | 観測と fixture の誤り。book_bookmark_request_seq は追加以外の ensure_current_book_bookmarks_loaded の読込要求でも増える。cfg(test) の既存 effect probe で add_current_book_bookmark の入口そのものを数え、0 回を要求する。B が呼ばれたら有効な本かどうかにかかわらず失敗し、期待を弱めない。ROOT 入力の直前の barrier 有効も明示的に検査する |
| R23(a) `page_turn_root_897_update_search_bar_keeps_applied_filter_and_draft` | fixture の誤り。描画用 ready_app は items / fs_cache だけを作り thumbnails が無い。これを全 update の一覧へ流して ui_main の添字参照が失敗した。既存の typing / plain-folder 回帰と同じく、実在する小さな PNG 4 枚を load_folder_and_finish_for_test で一覧へ公開する physical_listing fixture に変更。thumbnails と items の長さ、一覧であることを検査する |
| R2 `operation_script_media_same_context_root_keys_run_script_after_viewer_pass` | **master の子フォーカスにもある既存問題 (§1.897 の対象外)**。merge_script_action はスクリプト移動の navigation_operation を None にし、共有 barrier は非キーの fact だけを選ぶため、ScriptSlot のキー fact では command が作られず、移動が消える。設計担当の判断 2026-12-06 に従い、ROOT と子を同じスクリプト・実 turn・native / egui 配送で比較する R2 へ変更した。両経路で初回のスクリプト評価 1 回、repeat は 0 回、後処理・idx・継続先・barrier の状態の一致を検査する。共有問題の修正は行わず、master の §1.1003 (275b9a7c9) として起票済み。master の根拠は §10.7 |
| R8 `page_turn_root_897_hud_close_wins_and_drains_native_only_f12` | fixture の誤り。UI の準備・押下・離しを別フレームにして、その間に終了 / flat 完了しても最後の ROOT キーが演出中に届くと仮定していた。空入力で barrier が無い Full handler、または終了後は handled=false が正当。実 widget の矩形を演出前に prime_without_root_keys で作り、新しい実 turn のフレームに HUD の押下・離しと ROOT の B / F12 をまとめる。キーのフレームで barrier 有効を要求し、handled の assertion は維持。子の focus の準備も renderer と一致させる (フラグ差だけから WindowFocused event の発生は主張しない) |
| R3 `page_turn_root_897_popup_blocks_navigation_but_allows_non_navigation` | fixture / 状態の期待の誤り。止めた押下の後の継続無しの flat は、後の begin_page_turn_viewer_frame で正当に完了する。閉じた後の通常の送りを古い barrier の継続だと決めつけていた。popup の ROOT / 子それぞれで「開いている矢印」「許可されたズーム」「閉じた後の矢印」を新しい実 turn から検査する。最後は正確な継続先 idx+1 を要求し、単なる no-op を成功にしない。popup の準備も子のフォーカスを変えない |
| R4 `page_turn_root_897_repeat_admission_matches_ordinary_root_route` | fixture の誤り。state=Inactive の代入だけでは古い navigation sequence が残り、新しい target を拒否する。通常側を wheel 未受付の新しい ready fixture にして sequence が空であることを検査する。離したケースは egui / native Up に加えて合成タイムラインにも Up を入れ、current level と配送の前提を一致させる。4 ケースの受付の期待と通常 / 演出中の一致は維持 |
| R22 `page_turn_root_897_update_enter_wins_f12_and_does_not_change_detached_setting` | fixture の誤り。initialized=true だけでは IndexerInit::NotStarted の overlay_active が真のままで、起動 overlay がキーを消費していた (`app.rs::IndexerInit::overlay_active`、update の render_startup_overlay / consume_input_during_startup)。physical_listing は IndexerInit::Unavailable を使う既存の headless 準備にそろえ、終了後の一覧にも有効な thumbnail の枠を持つ。Enter の suppress が無いことも検査する |
| R20(g) `page_turn_root_897_all_overlapping_press_actions_make_exit_shared` | fixture のロックの再取得。外側の ready_app が AppTestEnv の data_dir::test_override_lock を保持したまま compare helper が次の AppTestEnv を作って停止した。単なる件数過多ではない。全列挙を App / worker / Context の無い 1 個の Keymap と 1 回の conflict scan に変更し、代表比較は下の別テストに分離した。タイムアウトの延長や retry は無し |

- 共通の焦点の前提: `ready_wheel_viewer_with_focus` を追加し、既存の ready_wheel_viewer の focused=true は維持する。§1.897 の ROOT フォーカス fixture だけを最初から子 focused=false にする。ROOT の focus_lost で別の子を取り消さない製品の条件は変更していない。physical_listing は実データ公開を使い、全 update 前に表の長さをそろえる guard を製品へ追加しない。
- R20(g) の純粋な全列挙は 1 秒程度を目標にした構成 (1 回の conflict scan)。新規 `page_turn_root_897_shared_global_predecessor_matches_ordinary_execution_and_exit` は FsClose と Global の ToggleAlwaysOnTop、`page_turn_root_897_shared_navigation_predecessor_matches_ordinary_execution_and_exit` は FsBackToList と FsPageNext を実 Full / A→D で比較する。各テストは同時に AppTestEnv を 1 つだけ持ち、終了・実行結果・継続先を要求する。FX1 / FX2 の代表比較も維持。所要時間は未計測。
- 変更範囲: input_regression_tests.rs の fixture / 上記テスト、archive_inner_book_s1.rs の一覧 fixture と追加の入口の観測、app.rs::add_current_book_bookmark の cfg(test) の明示的 capture 中だけの記録。製品の公開範囲・detached 述語・viewport 経路・barrier の実装・待ち時間は変更していない。共有 barrier とスクリプト移動の既存問題は §1.897 の対象外とし、master の §1.1003 (275b9a7c9) として起票済み。
- 再実行の絞り込み (R2 は ROOT / 子の結果の一致を検査): `test(page_turn_root_897) | test(operation_script_media_same_context_root_keys_run_script_after_viewer_pass)`。共有 fixture の既存回帰も含む確認は、§10.1 の広い式を使う。cargo・commit は実行しない。
- 静的確認: 変更した Rust 3 ファイルの直接の rustfmt --check と git diff --check は成功。新 helper の公開範囲は cfg(test, windows) の pub(crate) のまま、一覧公開 / IndexerInit / 合成 Up / KeymapSettings の引数と型を宣言へ照合した。backlog は状態 1 行と次の 1 行だけを置換 / 追記し、その他のバイト・改行を保持した。修正後の成功と 1 秒の所要時間は未確認。R2 は後掲の設計担当判断により、ROOT / 子の結果を比較する assertion へ変更した。

### 10.7 R2 の ROOT / 子フォーカスの比較と master の既存問題 (2026-12-06)

- **設計担当の判断 2026-12-06**: §1.897 が保証するのは、演出中に ROOT へ届くキーを子フォーカス時と同じ規則で処理すること。子でも移動が消える既存問題なら、その修正を §1.897 に含めず、R2 を両経路の結果の一致の検査へ変更する。
- 読んだ master は **77afaff59eefe230cbb430a73db740a8f54e167d**。他の worktree は操作せず git object から読んだ。master の `src/ui_fullscreen.rs:30246` は子のキーから FsScriptEntry::Key を登録し、`finish_fs_script_frame` (36155、merge は 36212) が通常の子の描画 tail でスクリプトの結果を merge する。`merge_script_action` (21158) は navigation_operation=None にする。これと dispatcher (48217) の関数本体、および `src/ui_fullscreen/page_turn/barrier.rs::page_turn_defer_navigation_intent` (226-319) の本体は作業ブランチと一致した。
- master の barrier は operation=None なら同じ destination の非キー fact だけを探す (barrier.rs:267-278)。新しい子の F17 キーは `page_turn_pre_draw` (master page_turn.rs:1864) / observe_for_frame (1490) でキー fact として観測され、同時の pointer / pad / slideshow 入力は無い。従って子のスクリプトでも fact=None、command=None のまま true を返し、dispatcher は idx を進めずに戻る。master の子フォーカスにもある問題とコードで確認した。F17 は終了キーでなく、begin_page_turn_viewer_frame の ROOT 転送関連の差がこの結論を変える経路ではない。finish_fs_script_frame の master の受付の式と本ブランチの fs_frame_navigation_accepted は同じ集合で、この入力ではいずれもスクリプトを許可する。
- `operation_script_media_same_context_root_keys_run_script_after_viewer_pass` は同一テストで子側を先に測り、その結果を ROOT 側と比較する。スクリプトの操作列は同じ FsNavigatorToggle / FsPageNext。各経路は別の同形の App を順次作り、viewport ごとの元の native edge と egui event だけを配送する。子の場合は子 focused=true / ROOT=false、ROOT の場合はその逆。実行後と repeat 後の idx・継続先・barrier 状態を比較し、navigator の 1 回の反転と notice、reader が閉じないことも維持する。継続を無条件に要求する期待から §1.897 の一致の保証へ置き換え、既存の移動消失を固定の期待にはしていない。
- 厳密な回数は実際の script.evaluate_slot の直前を既存の cfg(test) の effect probe へ記録する。両経路で初回に script_slot:1 が 1 件、repeat は 0 件を要求し、toggle の偶奇だけで回数を推測しない。評価・validation・実行は通常のまま続ける。SharedImmediateFrame は R2 用の明示的な focus_script_input_on_root を追加し、他の fixture は ROOT の既存の設定と子 false の既定値を維持する。前の 6 件の修正と R20(g) の分割は変更しない。
- **master の §1.1003 (275b9a7c9) として起票済み**: 演出中のスクリプト移動が navigation_operation=None と共有 barrier の識別子の扱いにより消える、master 既存の問題。§1.897 の範囲外として扱う。barrier・識別子・製品の公開範囲・detached 述語・viewport 経路は修正していない。
- master / 作業ブランチのテストの実行、cargo、commit、修正後の独立レビューは未実施。コードでの確認と比較回帰の追加であり、実行成功を主張しない。再実行の式は §10.6 の R2 を含む式のまま。
- 静的確認: 変更した Rust 3 ファイルの直接の rustfmt --check と git diff --check は成功。focus helper と既存の effect probe の可視性・引数、比較する Option / Vec / tuple と FnOnce の借用を宣言と照合した。backlog は該当の「次」の 1 行を R2 の判断と次の 2 行へ置き換えた以外、既存のバイト・改行を維持した。


### 10.8 ceaaa13b6 の関連テストと残り 3 件の fixture (2026-12-06)

- 設計担当の実行結果: nextest 1851 件中 1848 件成功、下記 3 件失敗。R2 の ROOT / 子の比較、R20(g) の純粋な全列挙と代表比較は成功し、タイムアウトは解消した。根拠は共有された fail897e.txt。以下はその後のコード読みと fixture の修正であり、修正後の実行成功ではない。

| 回帰 | 原因と今回の変更 |
| --- | --- |
| R16 `page_turn_root_897_book_parent_return_with_live_fullscreen_idx_drops_root_keys` | fixture の begin-pass の順序違反。SharedImmediateFrame::install は追跡を登録せず、prime_without_root_keys の実描画より後の seed_turn で初めて install_fs_navigator_input_tracking を呼んでいた。共有 fixture の install で既存の追跡 plugin を登録し、最初の pass から FsNavigatorFrameInput::for_current_pass の不変条件を満たす。製品の expect は変更しない |
| R8 `page_turn_root_897_hud_close_wins_and_drains_native_only_f12` | fixture の前フレームの hit-test の準備不足。演出前の実 HUD を prime しても、その後の seed_turn の画像だけの pass がボタンの登録を失わせる。seed の後、直前の子 pass で begin_page_turn_viewer_frame の実 close_response を登録し、その矩形の中心へ押下・離しを配送する。既存の page_turn_actual_close_widget_release_wins_before_continuation と同じ準備。barrier 有効・handled・終了・ROOT B の非実行・native-only F12 の排出の期待は維持 |
| R3 `page_turn_root_897_popup_blocks_navigation_but_allows_non_navigation` | fixture が popup の open_id だけを作り、実 child pass で描画しなかった。egui::Memory::end_pass は表示されない popup を廃棄するため、D に来る時点で前面 UI が無く、矢印の受付が正当だった。実 Popup::show で準備し、以後の所有 viewport の begin-pass callback でも open_memory(None) で表示する (閉じた popup を再び開かない)。D の直前に開閉状態と通常キーの所有条件を追加検査し、開いている矢印は継続無し、ズームは実行、閉じた矢印は正確な idx+1 の継続という期待を維持 |

- 3 件ともテストの前提の修正。製品の実装不足や承認済み設計との食い違いを示す箇所は見つからなかった。Rust の変更は `src/ui_fullscreen/page_turn/input_regression_tests.rs` の cfg(test, windows) の fixture / 上記テストだけ。A / D / 排出・detached 述語・viewport の製品経路・公開範囲は変更しない。待ち時間・retry・期待値の緩和は追加しない。
- 新しいテスト名は追加せず、上記 3 件の準備と前提の assertion を修正した。既存の pass helper が出力を捨てる前に textures_delta を clear する手順も維持。再実行: `test(page_turn_root_897_book_parent_return) | test(page_turn_root_897_hud_close) | test(page_turn_root_897_popup)`。共有 fixture を含む広い確認は §10.1 の式。
- cargo・commit・修正後の実行と独立レビューは未実施。設計の合意と実装レビュー AGREE / REVISE の記録は変更しない。
- 静的確認: 変更した Rust 1 ファイルの直接の rustfmt --check と git diff --check は成功。呼出先の可視性・引数と Popup callback の Send / Sync、close_response の参照と矩形の Copy を宣言へ照合した。backlog は既存の「次」1 行を対応と次の 2 行へ置き換え、それ以外のバイト・改行を保持した。

### 10.9 08eda063a の成功・再レビューと一時検索欄の R23(d) の復帰 (2026-12-06)

- 設計担当の実行結果: **08eda063a の関連 nextest 1851 件すべて成功**。独立実装再レビュー (Sol / xhigh) は構造的合意 AGREE、判定 **ACCEPT WITH CHANGES (08eda063a)**。この追記時点の追加分は未実行で、追加差分のレビュー結果は未受領。その後の a14730ce0 の結果と観測の修正は §10.10。
- P2 / 設計担当の判断 1 の訂正: 固定と一時では無効化の範囲が異なることを呼出先までコードで確認した (§10.4)。一時欄は全画面中も文字を受け付け得るため R23(d) を戻す。製品の入力順・述語・viewport 経路は変更しない。
- 新規 `page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary`: 実 PNG を公開する physical_listing と HeadlessEpiIntegration::update を使う。既存の fullscreen_keep_on_app_switch 設定を両経路で使って viewer を保ち、ROOT の入力配送での TextInput の所有を、main のフォーカスによる終了の方針と分けて検査する。wall-time の grace に依存せず、OS による Focus 要求の反映はこの headless 回帰の対象にしない。演出側は実 wheel から seed し、既存 TestClock で motion 時刻を固定する (待ち時間や製品の演出時間は延長しない)。通常側は新しい App で演出を無効にして同じページを描く。
- 全画面中に描いた実 TextEdit の有効な矩形をクリックしてフォーカスを取得し、native の押下 / 離しと egui の Key / Text を配送する。a → b → ← → x が axb となること、Esc が一時欄 / 下書き / 検索 owner を終了して viewer の idx は保つことを比較する。入力の各フレームで実 child pass、演出側の barrier の継続、継続送り無しを要求する。TextInput の所有は同じ ROOT pass の end callback で製品の cache を読み取るだけで、テストからは設定しない。既存の effect probe は viewer action の漏出が無いことを検査し、出力を捨てる前に textures_delta を clear する。
- P3: backlog の状態は関連 1851 件成功・追加分は未実行へ更新。R2 の既存問題は master の §1.1003 (275b9a7c9) として起票済み。設計 r10 の承認と、実装の今回の判定を区別して記録する。
- 変更は input_regression_tests.rs の新規回帰と正本・detached §11・backlog・operation-script-plan.md の記録。製品コードは変更しない。cargo・commit・追加回帰の実行は未実施。再実行: `test(page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary)`、関連範囲は §10.1 の式。
- 静的確認: 追加した Rust 回帰の直接の rustfmt --check と git diff --check は成功。TestClock::at の pub(super) は page_turn の子孫である回帰から参照可能で、App の各入口・effect probe・native pending API・backend.update の公開範囲と引数を宣言へ照合した。owner の記録は Send / Sync の Arc<Mutex<Vec<Option<KeyboardOwner>>>> で読み取りだけを行い、AppTestEnv は同時に 1 個だけ持つ。backlog は §1.897 の既存 4 行を置換した以外のバイト・改行を保持した。コンパイラによる型・借用検査は未実施。

### 10.10 a14730ce0 の R23(d) の owner ID の観測 (2026-12-06)

- 設計担当の実行結果: page_turn_root_897 / operation_script の 378 件中 377 件成功。追加の `page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary` だけが失敗。fail897f.txt の left は ROOT / Id::NULL / Focused、right は temporary_search_input / Focused。ログにはキーと during_turn が無く、失敗ケースの実測による特定はできない。以下の切り分けはコードからの判断。
- **(1) テストの観測の前提の誤り**。egui の `Focus::begin_pass` は未修飾 Esc で描画前に focused_widget=None にする (`vendor/egui/src/memory/mod.rs:598-600`)。TextEdit / IME helper は矢印を lock するが Esc は lock しない (`vendor/egui/src/widgets/text_edit/builder.rs:148-154`、`crates/egui-ime/src/lib.rs:504-513`)。
- NULL の producer は App の共通 `keyboard_ownership_snapshot`。前フレームの `search_has_focus` が真なら、`src/app.rs:24783` が Memory の focused_widget=None を Id::NULL へ置換し、`24789` が TextInputClaim(Focused) を作る。`src/keyboard_input.rs:623-628` の decide_keyboard_owner は claim の ID / phase をそのまま KeyboardOwner::TextInput へ移す。別に `app.rs:24797` に IME composing 中の focused_ui=None 用の NULL fallback があるが、今回の Focused とは異なる producer。IME helper の contract の Default や診断用の NULL は、今回の Focused claim の直接の生成元ではない。
- この owner は `input_update_begin` (`src/app/update_phases.rs:81-88`、呼出し `src/app.rs:106081`) で一度決まり、同 pass の cache を読み直す (`src/app.rs:24833-24845`、cache の作成 `24849-24851`)。A (`ui_fullscreen.rs:35989`) / 通常 Full (`36314`) を分ける前の共通処理なので、演出なしの Esc にも同じ NULL / Focused が成立する。end-pass で読む cache は「検索欄を描いた後に ID が更新された owner」ではない。演出中だけ、または全画面 ROOT だけで起きる ID 消失を示す差ではない。
- 検索欄自身の ID は失われていない。IME helper の `focused_text_input` (`crates/egui-ime/src/lib.rs:313-325`) は Memory の現在のフォーカスを要求する一方、`recovering_text_input` (`409-422`) は直前の実描画の contract を使い、Esc の begin-pass でフォーカスが外れた場合も元の ID を返す。検索の実 consumer `capture_search_escape_input` (`src/app/pinned_search.rs:1367-1380`) もこの focused / recovery の ID を使う。全 TextInput の batch を shortcut / 排出から保護する App owner と、検索欄を識別する helper ID を取り違えていた。
- 観測の修正: ROOT の begin-pass で Memory の focus と helper の focused / recovery ID、元のキー、pass 番号を受動的に記録する。検索欄が Esc で終了する前のこの ID を temporary_id と厳密比較し、end-pass の App cache は同じ pass に対応付けて別に厳密比較する。通常の文字 / 矢印は temporary_id / Focused、Esc は NULL / Focused を要求する。比較を単なる「TextInput なら良い」へ変更しない。両経路の最終 trace にもキー・元の widget ID・実 owner を含め、完全一致を要求する。
- 文字・カーソル移動・一時欄 / 下書き / owner の終了・viewer の維持・barrier / 継続の期待は維持。各キーの assertion に during_turn とキーを追加し、owner / ID の失敗には全 ROOT pass の観測も表示する。テストから owner の cache や helper contract は設定しない。出力の textures_delta を clear する手順も維持。
- 変更は同じ回帰テストと文書だけ。製品コード・入力の順・述語・viewport 経路・公開範囲は未変更。cargo・commit・修正後の実行 / 独立レビューは未実施。レビューの記録は ACCEPT WITH CHANGES (08eda063a) のままとし、今回差分の受入を主張しない。再実行: `test(page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary)`。
- 静的確認: 変更した Rust 1 ファイルの直接の rustfmt --check と git diff --check は成功。focused_text_input / recovering_text_input / cached_keyboard_owner の可視性・引数と read-only の実装、Context の begin / end callback の順、同じ pass 番号への対応付け、記録型の Copy / Send / Sync と Vec の借用をソースへ照合した。製品 Rust の差分は無し。backlog は §1.897 の既存 3 行の置換以外のバイト・改行を保持した。コンパイラによる確認と修正後の成功は主張しない。

### 10.11 3645554d8 の R23(d) の演出 fixture (2026-12-06)

- 設計担当の実行結果: 関連 378 件中 377 件成功。R23(d) だけが、during_turn=true の最初の tick の直後・クリック前の barrier の検査で false != true。ループは false → true の順なので、今回の通常側は文字・矢印・Esc・owner / helper ID の全検査を通過した。a14730ce0 のログ自体にはキー / ループの表示が無かったが、同 commit のループ順と Esc の NULL の生成条件 (§10.10) は「通常側の Esc で止まり、演出側は未実行」という見立てに一致する。今回が演出側まで到達した最初の報告。
- **(1) fixture の描画条件の不一致**。`SharedImmediateFrame::seed_turn` は `draw_current` の簡易描画を使い、画像の underlay を Solid(WHITE) で固定していた (`src/ui_fullscreen.rs:105229`)。実 full update の単ページ描画は fs_bg_style を使う (`30784`、draw への引渡し `30817`)。App の初期 fs_transparent_bg_mode=0 (`src/app.rs:22528`) は Solid(BLACK) (`src/ui_fullscreen.rs:11592-11600`)。検索欄やフォーカスによらず、最初の実描画だけで保持したページと異なる下地になる。
- underlay は `PageTurnPreparedBinding` の比較対象 (`src/ui_fullscreen/page_turn/binding.rs:96-103`) で、with_prepared が実際の下地を保存する (`224-229`)。`same_material_and_geometry` (`page_turn.rs:1039-1040`) → `same_prepared_output` (`binding.rs:137-142`) の比較が不一致となり、Turning の描画分岐は source_geometry_or_binding_changed として Flat に戻す (`page_turn.rs:3173-3206`)。barrier が真なのは Turning / Completing だけ (`page_turn/barrier.rs:131-137`) なので、ここで false になる。白から黒へのこの不一致だけで解除条件を満たし、検索欄による製品の不足ではない。

| ライフサイクル | 条件・今回の切り分け |
| --- | --- |
| 開始 | `page_turn_view_eligible` (page_turn.rs:2029-2049) の paged / 静止画 / 非編集・非 zoom 等を満たし、受付済み navigation の fact と素材 / binding を持つ offer (2516-2887) を描画で Turning へ進める (3031-3144)。採用された curl output で tracker が Started / motion Running になる (712-721)。検索欄・ROOT のフォーカス・fullscreen_keep_on_app_switch は view eligibility の除外条件ではない |
| 継続 | Turning の現在の binding / material / geometry が一致する (3173-3188) こと。下地もその一部。motion の progress が 1 未満なら projection を描く (3235-3236)。TestClock は presentation_now (1250-1255) と開始・描画の双方へ作用し、同じ時刻なら MotionClock::progress (1240-1246) は 0。今回の最初の tick は時間切れでなく描画条件の不一致で説明できる |
| 終了 / 取消 | 材料・形・binding の不一致は Flat へ戻る (3190-3206)。時間の満了は Completing に入り (3355-3377)、canonical flat の採用を次の owning frame で確認して Flat に戻す (barrier.rs:327-393)。明示的な別 operation は cancel(new_operation) (page_turn.rs:1482-1490)、所有 viewport の focus_lost / 非表示 / loupe も既存の取消条件 (1885-1933)。演出中のクリックでまだ入力所有者が無ければ pointer の新 operation となる (185-195、1490) |

- 同じ簡易 seed を使う既存の回帰との差: R8 は HUD の close を begin-frame で処理して通常の画像描画の前に退出し、R16 はキャンバス終了の受付を作る。R23(a) は canonical continuation の Completing を先に作って commit を検査する。これらの成功は、簡易描画の Turning を実 full update の画像描画に渡したまま維持できる証拠ではない。
- fixture の修正は R23(d) の中だけ。実全画面の TextEdit にクリックで先にフォーカスを取得し、その所有を保ったまま、全体 update の実描画で [3,2,1,0] を準備し、子 viewport へ実 wheel を配送して 1 へ送る。以後も同じ全体 update で描くので、下地・geometry・素材の受け渡しが一貫する。既存の seed_turn や製品の描画条件は変更しない。600ms の設定と既存 TestClock は従来のままで、待ち時間・retry は追加しない。
- 先に実 TextEdit の focus を作るのは、所有者未確定の pointer press が新 operation となる既存の取消規則を入力テストの準備へ混ぜないため。**演出中の既存のクリックは残し**、同じ実欄が所有を保つことを検査する。演出中の全キー・Esc・barrier の期待も維持。seed 完了時に Turning と実下地の一致、採用 curl の Started を要求し、その同じ tracker が最初の tick・クリック・全キーの後も Started のままであることを追加検査する。単なる再開始や一時的な Completing で成功にしない。
- 製品の不足や §1.897 の設計との食い違いを示す条件ではない。ROOT の TextInput 所有がある状態でも、子の wheel で開始した実演出を継続して ROOT キーを処理する、元の R23(d) の保証を検査する。製品コード・入力の順・述語・viewport 経路・公開範囲は未変更。
- cargo・commit・fixture 修正後の実行 / 独立レビューは未実施。受領済み判定は ACCEPT WITH CHANGES (08eda063a) のまま。再実行: `test(page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary)`。
- 静的確認: 変更した Rust 1 ファイルの直接の rustfmt --check と git diff --check は成功。新規参照の transparent_bg_style / same_underlay / SubmissionTracker::status / fingerprint / test events の可視性と引数を宣言へ照合し、入れ子のテストから参照できること、App の incoming の借用を越えて返すものは tracker の Arc clone だけであることを確認した。backlog は §1.897 の既存 3 行の置換以外のバイト・改行を保持。コンパイラ検査と fixture 修正後の成功は未確認。

### 10.12 2ea13de17 の R23(d): wheel の受付と incoming 出力の別フレーム (2026-12-06)

- 設計担当の実行結果: 関連 378 件中 377 件成功、R23(d) だけ seed で失敗。fail897g.txt は state=offered、opportunity / offered の ready_at_accept までで、curl_submitted の start も skip / cancel も無い。素材が受付時点でそろったことと、incoming を描いて出力が採用されたことを同じ段だと仮定した fixture の誤り。製品コードは変更しない。
- **修正前にたどった実経路**: 子の wheel は handle_fs_wheel_and_click_frame で proposal として捕捉される (`src/ui_fullscreen.rs:30362-30395`)。子はそのフレームの画像を描き (`30784-30828`)、ready の記録をする (`31152`)。子の HUD 後に wheel を claim (`32216-32217`) して callback を抜けた後、ROOT で proposal を apply (`32541-32554`)、navigation を dispatch (`32593`) する。この時点で offer_page_turn_with_operation (`49198`) が Offered を作り (`page_turn.rs:2868-2888`)、target=1 へ land する (`ui_fullscreen.rs:49209`)。子の描画は既に終わっているので、同じ全体 update の終わりに incoming の Turning / Started はまだ作れない。

| Offered → Started の段 | 成立条件と所有者 |
| --- | --- |
| 受付 | fact / ready sources / outgoing の採用済み素材、view / budget 等の既存条件を通して Offered を作る (page_turn.rs:2516-2888)。今回の ready_at_accept と Offered はこの段の成功を示す。leases は保持資源の記録であり出力採用の証拠ではない |
| 次の子の描画 | 空入力の次の全体 update が同じ子を描く。begin_page_turn_viewer_frame / page_turn_pre_draw が通常の ready / sequence の処理を通し、fs_page_turn_decision_for_frame が target の通常準備を解決する (ui_fullscreen.rs:37527-37540、33206-33239)。描いた incoming を submit_paged_display_unit_at_crop_phase が Offered と照合する (page_turn.rs:3031-3075)。outgoing の採用、destination / items / mode / reading_rtl / slice、現在の binding / prepare policy / viewport geometry、incoming の content / occurrence / source texture ID / generation が一致することが必要 |
| Turning の作成と curl の提出 | prepare_leaf が成功し、準備後の pin budget も通れば Turning(AwaitingAcceptedOutput) へ移る (page_turn.rs:3077-3142)。progress=0 の curl を描き (3235-3330)、receipt と Curl event を queue_submission へ渡す (3416)。実 full 描画の emit_fs_page_turn_ready_for_display_unit は ready の保留を作る経路で、この curl event を取り除く経路ではない (ui_fullscreen.rs:33905-33949) |
| 出力の採用 | SharedImmediateFrame の実子 renderer は ctx.run_ui を最後まで回す。SubmissionPlugin::on_end_pass がその子の pending receipt / event を保持 (page_turn.rs:631-639)。output_hook は再 pass 用の discard を除き (645-659)、receipt を採用し (673)、fact と destination の一致を確認 (677-681)。Curl + Offered なら初めて ledger.status=Started と start/curl_submitted を公開する (803-819)。ROOT の output とは子の output の所有が異なる |
| TestClock | progress は AwaitingAcceptedOutput なら 0、出力採用後は start_at との差 (1240-1247)。origin は output_hook の presentation_now (712-721) で決まる。固定した TestClock (1250-1255) は最初の curl の作成・Started を妨げず、時刻を進める必要は無い。今回不足したのは時間ではなく incoming を描く owning pass |

- 参考にした既存テストは `child_key_and_wheel_navigation_start_and_complete_after_outer_root_acceptance`。子の入力 → 外側 ROOT の受付 → **次の子 frame で begin + draw_current** → Started の順を明示する (`input_regression_tests.rs`、変更前 3178-3255)。従来の同ファイルの accept_actual_wheel は navigation を draw_current より先に直接呼ぶため、全体 update の後段で受け付ける今回と同一 frame での開始を比較できない (変更前 3450-3475)。時計 / 出力採用の条件は `delayed_prepare_starts_at_zero_then_finishes_by_wall_time_after_first_accepted_output` (`page_turn/clock_tests.rs:44-119`) を照合した。同じ HeadlessEpiIntegration の全体 update で wheel → Started を独立に検査する既存回帰は見つからず、段ごとの既存回帰と製品の順を照合したもので、全体 update の既存成功を主張しない。
- fixture は wheel の実全体 update の直後に target=1・子の描画・Offered・tracker Offered を厳密検査し、その tracker を保持する。次の **1 回の空入力の全体 update** で incoming を描き、子の描画・Turning・同じ Arc の tracker・Started・固定時計での origin を要求する。until-Started の loop、retry、sleep、演出時間の延長は追加しない。素材の seed の時点、準備した 4 ページ、実 TextEdit の所有、演出中のクリックと全キー / Esc / barrier / 同じ Started の検査も維持する。
- cargo・commit・修正後の実行 / 独立レビューは未実施。受領済み判定は ACCEPT WITH CHANGES (08eda063a) のまま。製品の入力順・述語・viewport 経路・公開範囲は未変更。再実行: `test(page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary)`。
- 静的確認: 変更した Rust 1 ファイルへの直接の rustfmt --check と git diff --check は成功。Started の発行まで producer / consumer の順を照合し、既存の子 → ROOT → 次の子の回帰と clock 回帰を参照した。新たに読む started_at / presentation_now と既存の tracker の可視性・返り値、Offered の借用を越えて保持する Arc clone と次の Turning の同一性比較を宣言へ照合した。製品 Rust の差分は無し。backlog は §1.897 の既存 3 行の置換以外のバイト・改行を保持。コンパイラ検査と修正後の成功は未確認。

### 10.13 §1.1003 受理済みの移動の識別と共通 barrier (段2・段3・段5、2026-12-16)

段1の案 B を `fix/small-bugs-next` へ実装した。この作業では cargo・ビルド・テスト・コミット・アプリ起動を行っていない。
設計レビュー (GPT-6.1 Sol / xhigh、会話 `01a27b72-55df-7f11-ade6-5980819d2032`) REVISE、構造的修正への合意あり。実装レビューは未実施。
設計担当の共有実行枠で、最初は8件中7件成功・R2 が ROOT harness の `assert!(handled)` で失敗した。
段3の harness 修正後は9件中8件成功し、replay の無い R2 と `page_turn_script_1003` の7件は成功。
初回の子 pass の replay は専用テストだけが失敗し、実在を確認した。修正は後続の件とし、今回のブランチには入れない。
専用の再現・対照テストコードは本ブランチの回帰群に含めず、後続の件の調査ノートで扱う。

#### 受理済みの移動の識別

- 不変条件: 有効な from / target の binding を持つ解決済み要求を、空いている presentation barrier が引き受けたなら、
  物理入力の attribution が無いことを理由に continuation を失わない。
- `page_turn_defer_navigation_intent` は明示 operation があれば従来の一致 fact / 明示 ID からの fact 作成を保つ。
  operation が None のときも従来の同じ destination の非キー fact の選択を保つ。それでも fact が無い場合だけ、
  `UnattributedNavigation(next_operation_batch())` / `Press` / `unidentified_navigation` の fact を作る。
  destination・source viewport・diagnostic_input_seq は受理した所有 context / pass の値。
- 生成した fact は `ResolvedPageTurnNavigation.fact` 内だけに保持する。observer、transaction の facts、演出候補へ入れない。
  `merge_script_action` の None と、無関係な入力 ID をスクリプトへ継承しない規則は維持する。
- 既存 continuation と採用済み receipt は後の要求 / replay で置き換えない。target / slice / contract / binding と1枠の予算は従来どおり。
  flat 採用より前や採用した同じ frame に commit せず、後の所有 frame で既存の取り出し・着地を一度だけ通す。
- 初めから演出 OFF / barrier なしの移動、通常の演出候補、複数 B/C の事前拒否、閉じる優先は変えない。
  新しいスクリプトの実行待ちや再評価を作らず、既存の同期評価と最後の移動の1枠へ集約する。
  演出中をモーダルにして入力を止める案は、既存の割り込み移動を制限するため採らない。
- 変更範囲は共通 barrier とコメント。detached の専用述語・viewport 配送・mount・placement は不変。
  BA-7 の所有境界を直す理由と設計の合意は detached-rework-plan.md §11 に記録した。

#### 残件と ON→OFF の調べ

設計レビュー P2: 単ページで `["FsReadingDirectionToggle", "FsPageNext"]` のように、演出中に読み方向を変えてから移動すると、
command が保存されても、旧 incoming の `reading_rtl` と現在値が一致せず、`PageTurnUnitBinding::matches_layout` / `matches_current`、
`page_turn_take_continuation` の既存検査で破棄され得る。今回の B が作る退行ではない。**binding の検査は緩めない**。
この状態で移動しないことをテストで固定せず、演出の既提示単位と切替後の移動の所有を設計する残件として返す。

`["FsPageTurnAnimationToggle", "FsPageNext"]` の ON→OFF は、コード上は同じ種類の残件ではない。
`toggle_page_turn_animation` → `adopt_page_turn_animation_settings` → `cancel_all_page_turn_effects_for_settings` → `cancel_for_settings` は、
Turning を Completing にし、旧 pending ready / transaction を退役させ、incoming に新しい採用証拠を与えて NeedFlat へ戻す。
その後のスクリプトの移動は今回の command-local fact で保持できる。enabled は `PageTurnUnitBinding` の一致条件に含まれず、
OFF 後も Completing があれば `page_turn_pre_draw` / navigation handler は mandatory flat を処理する。
これを主回帰と同じ実キー・通常描画・flat 採用の経路で検査する正対照を追加した。
`page_turn_script_1003_toggle_off_then_navigation_keeps_canonical_completion` は設計担当の共有実行で成功した。実機確認は未実施。

#### 段3: R2 の handled 失敗の原因 (テストの前提)

元の R2 は replay=false → true、それぞれ子フォーカス → ROOT の順に実行していた。
コード上、最初の replay=false / 子フォーカスの組で、初回の native・egui twin、repeat、flat 未採用の空 frame、
flat 採用 frame、commit frame を経た後、**commit 後の最後の空 frame** に `shared.root` を呼んでいた。
その直前に idx=2・barrier=false を検査済みで、ROOT の egui / native の入力も空である。

`fullscreen_root_input_for_frame` は barrier がある間は専用経路で handled=true を返すが、
barrier が無い場合は `handle_fullscreen_root_key_input_staged` へ進む。
非 embedded の全画面で modal / overview / キーも無ければ、shortcut summary が None なので正当に false を返す。
`root_observe_d` は全 frame に true を要求していたため、製品の処理結果ではなく harness の適用条件が誤っていた。
提示ログにはループ値や段の表示は無いが、最初の組だけでもこの呼出しは必ず assertion 違反になり、後の ROOT / replay=true 条件を検証する前に止まる。

段3では `SharedImmediateFrame::idle_root` を追加し、idxあり・barrierなし・ROOT入力なしの通常 frame では **handled=false かつ root_turn=None** を要求する。
従来の `root` / `root_observe` は引き続き handled=true を要求し、既存の期待は緩めない。
R2 と専用テストの最後の空 frame だけを idle_root に変更した。製品の入力経路は変更していない。

#### 初回の子 pass の replay による要求消失 (実在を確認・修正は後続の件)

**実在を専用テストで確認 (設計担当が実行、失敗)。修正は後続の件で行い、今回のブランチでは入れない。**
段3の harness 修正後、設計担当の共有実行は9件中8件成功。
`operation_script_media_child_script_navigation_survives_initial_pass_replay` だけが、
`operation_script_media_tests.rs:115` の `expect("script navigation must retain its resolved continuation")` で失敗した。
子フォーカスで紙めくり中に script の移動を受け、その初回 pass を forced discard / replay すると、continuation に移動が残らない。
replay の無い R2 と関連7件の成功とは分けて扱う。

コードでは、初回子 pass の FsPageNext が action を作って外側 page_nav へ戻る一方、共通 navigation handler は show_viewport_immediate の後で実行する。
第2 pass では slot の押下と `finish_fs_script_frame` の request が既に消費され、空の key_action.page_nav が初回の移動要求を上書きする経路がある。
段4で検討した評価済み結果の replay への再投影も含め、修正の設計・実装は後続の件へ引き継ぐ。binding の検査を緩めたり、移動しない結果を正解にしたりしない。

再現に使った専用テストは、実際に2 pass が実行され、continuation を保存し、flat の採用後に目標へ一度だけ進むという正しい結果を要求した。
この再現コードは本ブランチの回帰対象には含めず、調査ノートへ残す。
通常キーにも同じ問題があるかを判定するため、段5で同じ harness の `→` 対照
(`operation_script_media_child_arrow_navigation_survives_initial_pass_replay`) の採取コードを用意した。対照の実行結果は未確認。
対照も後続調査の資料として扱い、通常キーが成功する／失敗するとは現時点では断定しない。

#### 回帰と実行担当への引継ぎ

- 強化: `operation_script_media_same_context_root_keys_run_script_after_viewer_pass`。
  forced replay を含めず、子 / ROOT の双方へ native・egui twin と repeat を配送する。
  両経路で評価1回、Unattributed continuation target=2、未採用 flat 中は idx=1 を保持し、
  採用 frame は idx=1、次の所有 frame に idx=2 へ一度だけ着地する。sequence 作成・実 open・履歴投入も各1回を確認する。
  物理 listing は AppTestEnv の一時画像、履歴 writer は一時 DB。実設定や実データを使わない。
- 追加 (すべて `page_turn/input_regression_tests.rs`):
  - `page_turn_script_1003_arrow_then_y_commits_after_adopted_flat_once`: 実 → で P01→P02 の演出中に実 y の FsPageNext を受け、P03 へ一度だけ進む。egui / native twin、同 frame の commit 拒否、生成 fact が演出候補に入らないこと。
  - `page_turn_script_1003_toggle_off_then_navigation_keeps_canonical_completion`: 上記のスクリプトを ON→OFF→FsPageNext にした正対照。
  - `page_turn_script_1003_fact_selection_keeps_synthetic_identity_command_local`: Turning / Completing の空枠 × fact なし / キーだけ / 非キー混在。混在時は既存非キー fact を保持し、transaction の facts を増やさない。
  - `page_turn_script_1003_empty_and_occupied_slots_preserve_adopted_receipt`: Completing の空枠と既存枠を分け、後の要求が最初の command / 採用済み receipt の共有証拠を置換しない。
  - `page_turn_script_1003_off_or_no_barrier_and_multiple_moves_keep_existing_rules`: OFF / ON かつ barrier なしの従来移動と、複数移動列の全体事前拒否 (非移動の prefix も実行しない)。
  - `page_turn_script_1003_close_wins_before_saved_navigation`: flat 採用後も次の close が保存済み移動より先に解決され、sequence / open を起こさない。
  - `page_turn_script_1003_owner_navigation_does_not_change_sibling_context`: 別 context の位置・generation・presentation・継続・pending / facts を変えない。
- cfg(test) の補助: `hold_submission_acceptance_for_test` は指定 viewport の output の採用だけを保留する。
  入力処理・描画・discard / replay は通常経路。解除後には新しい実出力の receipt が必要で、古い output を遡って採用しない。
  `continuation_flat_accepted_for_test` は実 receipt の状態を読むだけ。実 sequence 代入直後の probe は明示的な
  `capture_with_page_sequences` 内だけで記録し、既存の effect capture の期待を変えない。いずれも製品ビルドに存在しない。
  R2 は既存 TestClock を固定し、演出の自然な時間切れに依存しない。

共有実行枠へ渡す nextest filter (この作業では実行しない):

```text
test(page_turn_script_1003) | test(operation_script_media_same_context_root_keys_run_script_after_viewer_pass)
```

関連回帰を含む次の範囲は、上の focused の後に実行担当が判断する:

```text
test(page_turn_root_897) | test(operation_script_) | test(page_turn_actual_) | test(accepted_native_key_continuation) | test(accepted_slideshow_continuation) | test(manual_nav_wrap_barrier)
```

共有 barrier の変更なので、最終の全体 gate・確認用 build と実装レビューは別途必要。
設計担当から共有された R2 と関連7件の成功、および後続の件の専用 replay 再現の失敗を区別する。実機確認は未実施。
静的確認: 段2で変更した Rust 6 ファイルの直接の rustfmt --edition 2024 --config skip_children=true --check と git diff --check は成功。
binding.rs・vendor/・next-release-backlog.md に差分が無いことも確認した。コンパイラによる型・借用検査は未実施。
段3も変更したテスト2ファイルの直接の rustfmt --edition 2024 --config skip_children=true --check と git diff --check は成功。
段3・段5では製品コードを変更していない。段5の通常キー対照の採取・実行結果は、後続の件の調査ノートへ引き継ぐ。
