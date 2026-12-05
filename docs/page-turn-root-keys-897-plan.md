# §1.897 紙めくりの演出中に ROOT に届いたキーを、ROOT の pass の中で処理する — 設計

- 状態: 設計の下書き r3 (2026-12-05、設計の下書き担当。作業ツリー `G:\home\mimageviewer-triagefix18`、
  ブランチ `fix-897-root-keys-as-values`、master 2a97505b3 から)。r1 (fcb2bd195)・r2 (145bb47ac) は案 A の版で、
  r3 で Q5 の設計に書き直した。r1 への独立設計レビュー (GPT-6.1 Sol / xhigh、read-only) は
  「構造的修正への合意: AGREE、判定: REVISE」。r3 はまだ独立レビューを受けていない。実装・テストは未着手。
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
  (`FullscreenViewerPassOutcome`) を戻り値で返す。
- ROOT のキーの判定は、演出の無いときの ROOT 経路が使う関数そのもので行う。r1 のレビューの指摘 (ROOT の popup に
  よるナビゲーションの止め、自動繰り返し、非テキストの `FocusedUi`) は、今の ROOT 経路のコードがそのまま満たす (§3.6)。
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
3. 同じキーを ROOT と全画面で 2 回処理しない。1 フレームの移動の予算 (`continuation_committed`) を守る。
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
D を行わない (キーは今と同じく次の `begin_frame` で捨てられる)。

---

## 3. 設計

### 3.1 型

```rust
// src/ui_fullscreen.rs
/// ROOT pass の A の後に、同じフレームの D が残っていることを表す。中身は D を行う宛先の照合だけ。
/// 旧 `context: egui::Context` は消す。
pub(crate) struct FullscreenRootFrameInput {
    destination: PresentationDestination,
}

/// 全画面の描画 pass が ROOT pass へ返す結果。update のスタックで 1 フレームだけ生きる。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FullscreenViewerPassOutcome {
    /// `render_fs_body` が 1 回以上走った (描画の前の早い return で終わらなかった)。
    pub(crate) ran: bool,
    /// 全画面の pass で閉じた (`frame_exited`)。全画面の × を含む。
    pub(crate) exited: bool,
    /// 描画の経路が変わった (`frame_path_changed`、例: embedded との切り替え)。
    pub(crate) path_changed: bool,
    /// 全画面の pass で継続を commit した (`continuation_committed`)。D の移動の予算に使う。
    pub(crate) continuation_committed: bool,
}
```

- `FullscreenViewerPassOutcome` の各欄は、今の `render_fullscreen_viewport_with_root_input` の局所変数
  (`frame_exited`・`frame_path_changed`、29276-29277、と `begin_page_turn_viewer_frame` の `committed`) をそのまま写す。
  子の pass がやり直し (`request_discard`) で 2 回走っても、どれか 1 回で立った欄は立ったままにする (論理和)。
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
        return (true, None);                              // 今と同じ
    }
    return match self.handle_fullscreen_root_keys_before_viewer(ctx) {
        RootKeysBeforeViewer::Closed => (true, None),     // A で閉じた。D は無い
        RootKeysBeforeViewer::Swallowed => (true, None),  // モーダル表示中: ROOT 経路と同じく捨てる
        RootKeysBeforeViewer::Deferred => (true, Some(FullscreenRootFrameInput {
            destination: self.page_turn_destination(),
        })),
    };
}
(self.handle_fullscreen_root_key_input(ctx), None)       // 演出の無いとき: 今と同じ
```

`handle_fullscreen_root_keys_before_viewer(ctx)` (名前は案。ctx はここでは本当に ROOT):

1. `fullscreen_idx` が無ければ `Closed`。
2. `any_modal_dialog_open_for_fullscreen_keys()` なら `Swallowed` (ROOT 経路 35872-35874 と同じ)。
3. 全画面の App 全体の所有 (`sidecar_restore_blocks_projected_context()`・`is_overlay_edit_mode_active()`・
   `capture_region_selection.is_some()`) なら、終了キーと `page_turn_pre_draw` を行わずに `Deferred`
   (今の `owned_elsewhere` のうち App 全体の部分と同じ。残りのキーの扱いは D の本体、つまり ROOT 経路に任せる)。
4. `keyboard_input_permits(ctx).discrete.is_some()` なら、終了キーを判定する。判定は、今の
   `begin_page_turn_viewer_frame` の終了キーのループの本体 (37133-37176) を新しい関数
   `resolve_page_turn_exit_key(&mut self, input, fs_idx) -> Option<PageTurnExitKey>` に切り出し、全画面自身の判定と
   共用する (同じ判定を 2 か所に書かない)。閉じる結果なら `Closed`。静止画の Esc が閉じずに表示の状態だけを
   戻した (`apply_still_reader_escape` が偽) なら、そのフレームの A はそこで終わり (今のループの `Continue` と同じ)。
5. ROOT の owner が keymap の操作を止めなければ `page_turn_pre_draw(ctx)` (ROOT 経路 35880-35882 と同じ条件)。
6. `Deferred` を返す。

ROOT の終了キーの判定は ROOT の owner で行う: `consume_still_reader_close_key` は
`keyboard_owner_for_pass(ctx).fullscreen_raw_key_permit()` と `keyboard_input_permits(ctx)` を ROOT の ctx で読む
(`src/ui_fullscreen.rs:36872-36920`)。ROOT の非テキストの `FocusedUi` では固定の Esc が通り、`TextInput` / `Modal` では
通らない (`src/keyboard_input.rs:494-509`)。ROOT の IME 中の Enter は `should_close_fullscreen_on_enter` の
`ime_input_active(ctx)` で止まる (36905-36911)。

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
// ROOT pass に戻っている (ctx.viewport_id() == ROOT)。一覧の部品 (render_main_bars、106493) より前。
self.handle_fullscreen_root_keys_after_viewer(ctx, fullscreen_root_input, viewer_outcome);
```

`handle_fullscreen_root_keys_after_viewer(ctx, deferred, outcome)` (名前は案):

1. `deferred` が `None` なら何もしない。
2. `!outcome.ran`・`outcome.exited`・`outcome.path_changed` のどれかなら、D を行わない。1 行ログ
   `[fs-key] source=root deferred keys dropped reason=...` を出す。
   - `exited`: 全画面の × などで閉じた。ROOT の B などは捨てる (「× が先」、不変条件 2)。
   - `path_changed`: 描画の経路が変わった。今の全画面の pass も同じ場合は以降のキーを処理せずに戻る (29633-29636)。
   - `!ran`: 演出中・非 detached・非 embedded で全画面の pass が走らないのは、まれな場合 (§2 の割り切り)。
3. `deferred.destination != self.page_turn_destination()` なら D を行わない (今の宛先の照合、29643 と同じ意味)。
4. D の本体を呼ぶ: `handle_fullscreen_root_key_input_staged(ctx, RootKeyStage::AfterViewer { continuation_committed })`。
5. D で ROOT のキーを処理したら (本体が true を返し、キーの要約があった場合)、`ctx.request_repaint()` を 1 回要求する
   (§3.5)。

`handle_fullscreen_root_key_input` の本体を `handle_fullscreen_root_key_input_staged(ctx, stage)` に移し、
今の関数は `stage = RootKeyStage::Full` で呼ぶだけにする。段階の違いは 2 点だけ:

| 段階 | `page_turn_pre_draw(ctx)` (35880-35882) | 移動の予算 |
| --- | --- | --- |
| `Full` (演出の無いとき、今の経路) | 行う (今と同じ) | 制限なし (今と同じ) |
| `AfterViewer { continuation_committed }` | 行わない (A で行った) | `continuation_committed` なら `page_nav` と `jump_to` を捨てる (消える描画中の ROOT 用キー処理 29676-29683 と同じ規則)。スクリプトの枠の `navigation_already_accepted` にも `continuation_committed` を含める |

### 3.5 1 フレームの遅れと repaint

- D は全画面を描いた後なので、D の結果 (ページ送り・評価・ズームなど) は次のフレームの描画に入る。利用者が了承済み。
- 次のフレームが来ることを保証するため、D で ROOT のキーを処理したら `ctx.request_repaint()` を 1 回要求する。
  演出の無いときの ROOT 経路は描画の前に処理するので、同じフレームで描かれて repaint が要らない。D の repaint は、
  結果を描画の後に適用するという構造から要るもので、症状を消すための追加の repaint ではない (§4)。
  既存の関数 (ナビゲーション等) が既に repaint を要求しているかは実装担当が確かめる。要求していても、処理の有無で
  決まる 1 回の要求は無害なので残す。

### 3.6 r1 の指摘が Q5 でどう満たされるか

ROOT のキーは、A も D も ROOT の pass の中で ROOT の ctx を渡して処理するので、今の ROOT 経路の判定がそのまま働く。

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
| × と ROOT の B | × が勝つ | × で `exited` が立ち、ROOT の D を行わない |

変わる順は 2 つ (どちらも同じフレームに ROOT と全画面の両方の入力がある場合だけ):

1. ROOT の残りのキーと全画面の残りのキーの順が「ROOT が先」から「全画面が先」になる。
2. ROOT の終了キーが全画面の × より先に解決される。違いが出るのは、× が閉じる代わりに表示の状態を戻す場合
   (3D 写真・パノラマ、37099-37112) と、静止画の Esc が表示の状態だけを戻す場合が同じフレームに重なるとき。
   今の設計の意図では × が状態を戻してそのフレームを終える。r3 では ROOT の Esc が状態を戻した後に、全画面の × が
   閉じる。設計担当の判断に挙げる (§9.2 Q8)。

### 3.8 変更する関数・消すコード

| 場所 | 変更 |
| --- | --- |
| `FullscreenRootFrameInput` (21075) | `context` を消し、`destination` だけにする |
| 新 `FullscreenViewerPassOutcome` | §3.1 |
| `fullscreen_root_input_for_frame` (35828) | §3.3 |
| 新 `handle_fullscreen_root_keys_before_viewer` | §3.3 (A) |
| 新 `resolve_page_turn_exit_key` | 終了キーのループの本体 (37133-37176) を切り出し、ROOT の A と全画面の A で共用 |
| `handle_fullscreen_root_key_input` (35851) | 本体を `handle_fullscreen_root_key_input_staged(ctx, stage)` へ移す。今の関数は `Full` で呼ぶだけ |
| 新 `handle_fullscreen_root_keys_after_viewer` | §3.4 (D の入口) |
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
- ROOT の残りのキーの結果は 1 フレーム遅れて描かれる (了承済み)。
- ROOT で押したキーで、演出が終わる・切り替わる (`page_turn_pre_draw(ROOT)` が ROOT の押下を事実として見る)。
- ROOT で押し続けたページ送りは、演出の無いときの ROOT 経路と同じく自動繰り返しで進む。

同じフレームに ROOT と全画面の両方の入力がある場合の順の違い (§3.7) は、§9.2 Q8 で判断を求める。

リリース済みの永続データ: 影響なし (設定・DB・キャッシュの形も意味も変えない)。

公開文書: マニュアルは演出中のキーについて特別な説明をしていない見込み (未確認。実装担当が
`htdocs/mimageviewer/manual/` を「めくり」「アニメーション」で検索して確かめる)。設計文書は §7 の一覧を更新する。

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
            let (handled, deferred) = app.fullscreen_root_input_for_frame(ui.ctx()); // A (本番の関数)
            assert!(handled);
            outcome = app.render_fullscreen_viewport_with_outcome(ui);                // 全画面の pass
            assert_eq!(ui.ctx().viewport_id(), egui::ViewportId::ROOT);              // ROOT へ戻っている
            app.handle_fullscreen_root_keys_after_viewer(ui.ctx(), deferred, outcome); // D (本番の関数)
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
  無し。ROOT に Esc (edge + event)。期待: A で `fullscreen_idx == None`、`deferred.is_none()`、全画面の pass は
  `ran == false`、ROOT の Esc の edge が frame に残っていない。
- R2 §1.363 段 3 で消したテストの復活: `operation_script_media_same_context_root_forwarding_reaches_child_owner_tail`
  (adc256441 で追加、13558102f で削除)。消した版は全画面に `focused: Some(true)` を与え ROOT のキーを egui の event
  だけで入れていたので、本番の形 (ROOT にフォーカス、全画面に無し、edge あり) に直す。r3 ではスクリプトが ROOT の D で
  走るので、名前と期待を「ROOT の D がスクリプトを 1 回走らせ、後処理と移動が 1 回」に合わせる (名前の案:
  `operation_script_media_same_context_root_keys_run_script_after_viewer_pass`)。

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
  モーダル表示中は `Swallowed` で `deferred.is_none()`。

順・回数・寿命:

- R6 1 回だけと予算: 演出中に ROOT の→ 1 回で移動はちょうど 1 回。同じフレームで全画面の pass が継続を commit したら
  (`outcome.continuation_committed`)、ROOT の→の移動は捨てる。
- R7 子のやり直しの pass: 子の最初の pass に `request_discard` を出させる (`discard_first_child_pass`)。`outcome` の
  `continuation_committed` は 1 回目で立ったまま。ROOT の D は 1 回だけ走り、移動は予算どおり。
- R8 × が先: 演出中に ROOT の B (ブックマーク) と全画面の HUD の × が同じフレーム。`outcome.exited`、D は走らず、
  ブックマークの要求は増えない (`page_turn_actual_close_widget_release_wins_before_continuation` の HUD の準備を流用)。
- R9 混在するフレーム: ROOT の→押下、表示先の B 押下 (表示先の edge + event)、ROOT の→離しを到着の順に 1 本で入れる。
  表示先の B は全画面の pass で 1 回、ROOT の→は D で 1 回。全画面の pass の後も ROOT の edge と event が残っている
  (全画面の pass が ROOT のキーを消費しない) ことを、D の直前の検査点で確かめる。
- R10 宛先の不一致: 全画面の pass の入力で F12 へ移る (宛先が変わる) 場合は D を行わない。ROOT のキーはどの viewer にも効かない。
- R11 全画面の pass が走らない場合: `outcome.ran == false` で D を行わず、ログを 1 行出す。
- R12 次のフレーム: D でページ送りした後、`ctx.has_requested_repaint()` が真。次のフレームの全画面の描画が新しいページを
  描く (`draw_current` の receipt で確かめる)。
- R13 終了キーの判定の共用: `resolve_page_turn_exit_key` を ROOT の ctx と全画面の ctx で呼び、それぞれの owner の許可で
  結果が決まる (ROOT の `FocusedUi` で Esc が通り、全画面の `TextInput` で通らない、など)。

兄弟の context の不変:

- R14 兄弟の別窓がある状態で R1・R6・R9 を行い、別窓の context の idx・演出の状態・frame の edge が変わらない。
- R15 active detached (F12) のセッション中は、演出中でも A / D に入らない (`fullscreen_root_input_for_frame` が
  `(handle_fullscreen_root_key_input, None)` を通る、今と同じ)。F12 の窓の idx は ROOT のキーで変わらない。
- 既存の `section1676_embedded_page_turn_barrier_keeps_pending_close_for_update_delivery`
  (`src/app/tests/archive_inner_book_s1.rs:2616`、embedded では `forwarded.is_none()`) はそのまま通ること。

### 6.3 既存テストで組み立てを直すもの (期待値は変えない)

| テスト | 今 | 直し方 |
| --- | --- | --- |
| `page_turn_actual_root_close_is_resolved_before_continuation_capture` (`src/ui_fullscreen.rs:105283-105305`) | 2 つの Context。手で作った値を `begin_page_turn_viewer_frame(..., Some(&forwarded))` へ | §6.1 の形。ROOT の Esc が A で閉じ、継続が commit されない。期待 (閉じる、`fullscreen_idx == None`) は同じ |
| `page_turn_merge_rating_key_rebases_root_forwarded_root_and_viewer_before_navigation` の route 1 (`src/ui_fullscreen/page_turn/merge_tests.rs:82-148`) | `root` の Context で値を手で作る | §6.1 の形 (ROOT に F6 と→)。r3 では ROOT の F6 と→は D で処理される。期待 (評価 0、`fullscreen_idx == Some(2)`) を D の後で確かめる。期待が変わるなら止めて報告 |
| `page_turn_merge_rating_empty_exits_all_key_routes_and_preserves_rating_history` の route 1 (同 151-210) | 同上 | 同上。期待 (`fullscreen_idx == None` 等) は同じ |
| `root_focus_loss_forwarding_cannot_cancel_the_child_turn` (`src/ui_fullscreen/page_turn/input_regression_tests.rs:1617-1670`) | `root_ctx` を別に作り値を手で作る | §6.1 の形で ROOT に `WindowFocused(false)` だけを入れる。A の `page_turn_pre_draw(ROOT)` は `source != destination` なので取り消さない (§3.3)。期待は同じ |
| `operation_script_owner_all_entries_defer_until_tail_and_dispatch_navigation_once` (`src/ui_fullscreen/operation_script_owner_tests.rs:425-432`) | 4 つの `FsScriptEntry` を回す | `ForwardedKey` を消すので、回す対象から外す。残る 3 つの期待は同じ (§9.2 Q7) |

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

変更ファイル (予定):

- `src/ui_fullscreen.rs` (§3.8 の表)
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
5. `FullscreenViewerPassOutcome` の欄は今の局所変数を写すだけにし、新しい判定を足さない。子のやり直しの pass では論理和。
6. 指示の前提をコードで確かめる: (a) 全画面の pass が ROOT を送り元とする edge と ROOT の `InputState.events` を消費・
   変更しないこと (R9 の検査点)、(b) `page_turn_pre_draw` を同じ viewport で 2 回呼んでいた今の重複を 1 回にしても
   全画面自身の挙動が変わらないこと、(c) D の本体が `AfterViewer` で `page_turn_pre_draw` を呼ばないこと以外は `Full` と
   同じ順で同じ関数を呼ぶこと、(d) スクリプトの枠の `navigation_already_accepted` に `continuation_committed` を含めると
   §1.363 の「移動は 1 回」の規則に合うこと。矛盾があれば設計担当へ返す。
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

### 9.2 設計担当の判断 (判断が要る点)

r1・r2 で挙げた Q1〜Q6 は残し、r3 で変わる点を追記する。

- Q1 配送先の表し方 (`KeyEdge.source_viewport` を書き換えるか、欄を足すか)。r2 で解消。**r3 で置換**: キーを子の pass へ
  運ばないので、配送先も送り元の扱いも変えない。
- Q2 使われなかった ROOT のキーの行き先。r2 は描画の後に ROOT へ戻す案。**r3 で置換**: キーは ROOT から取り出さないので、
  D で使われなかったキーは演出の無いときと同じく ROOT に残り、D の後に描かれる ROOT の部品 (`render_main_bars`、
  `src/app.rs:106493` 以降) から見える。戻す処理は要らない。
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
  構造の一部と扱い、症状パッチではない根拠を §4 に書いた。独立レビューでこの扱いへの合意を取る。
- Q10 (r3 で追加) 全画面の pass が走らなかったフレーム (`outcome.ran == false`)。案: D を行わず 1 行ログ (まれな失敗の割り切り)。
  演出中・非 detached・非 embedded で走らないのは、描画の入口の早い return (`fullscreen_idx` が無い・native 動画の背景
  など) で、紙めくりの演出とは通常重ならない (コードの読み)。

---

## r1 の指摘と改訂の対応

r1 (fcb2bd195) への独立設計レビュー (GPT-6.1 Sol / xhigh、read-only) の判定: 構造的修正への合意 AGREE、判定 REVISE。
§6.1 の共有 Context の形は本番と一致と確認された。

| 指摘 / 版 | 内容 (要約) | 対応 |
| --- | --- | --- |
| P1-1 | ROOT の popup によるナビゲーションの止めが、子の入力へ混ぜると失われる。ROOT で判定した操作別の許可を運び、popup 中のナビゲーションの拒否と、今許可されている操作の維持を両方検証する | r2: 出どころを保つ scope の形にし、ROOT pass の判定を運んだ。**r3: ROOT のキーを ROOT の pass で ROOT の ctx のまま処理するので、`fs_navigation_front_menu_presented` (`in_page_scroll.rs:546-555`) の送り元の確かめがそのまま働く (§3.6)。テスト R3a〜R3d** |
| P1-2 | 子に押し続けの許可が無く、自動繰り返しだけの入力は捨てられる。維持する挙動と渡す証拠を確定し、初めての押下と自動繰り返しだけのフレームを分けた回帰を入れる | r2: ROOT の押し続けの許可を運んだ。**r3: D は ROOT の ctx で `consume_page_turn_chord_inner` → `page_turn_chord_held` → `key_held_via_os(ROOT)` (`keymap.rs:10553`・10754-10793・11402-11412) を通るので、演出の無いときと同じ証拠で同じ結果になる (§3.6)。テスト R4a〜R4e** |
| P2-1 | ROOT の `FocusedUi` を一律に拒否するのは、通常経路と同じ所有条件ではない | r2: 非テキストの `FocusedUi` を渡し owner を運んだ。**r3: A と D が ROOT の owner を読む今の関数 (`consume_still_reader_close_key`、`fullscreen_raw_key_permit`、`edit_history_key_permit`、`keyboard_input.rs:454-509`) をそのまま使う (§3.3・§3.6)。テスト R5a〜R5c** |
| P2-2 | native の fixture が global の frame を ROOT の入力で置き換え、兄弟の edge の不変を確かめられない | r2: `set_test_routed_frame` に到着順の 1 本の列、子自身の event の map。**r3: 同じ fixture に、A → 全画面の pass → D の 3 つの呼び出しを本番の順で入れた (§6.1)。テスト R9・R14** |
| r3 (Q5 への切り替え) | 利用者の判断 (2026-12-05): Q5 を採る。1 フレームの遅れは了承、案 A の共通部品への変更はしない | ROOT のキーを子の pass へ渡すのをやめ、ROOT の pass の中で A (描画の前) と D (描画の後) に分けて処理する形に書き直した。全画面の pass の結果は `FullscreenViewerPassOutcome` で受ける (§3.1)。共有 Context の比較に頼っていた 3 か所を ROOT の引数ごと消す (§1.4)。D の本体は演出の無いときの ROOT 経路と同じ関数 (§3.4)。r2 の scope と key_input・keyboard_input・keymap・in_page_scroll の変更はすべて取り下げた。Q1〜Q4・Q6 は r3 で置換、Q5 は決定、Q7〜Q10 を追加 |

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
