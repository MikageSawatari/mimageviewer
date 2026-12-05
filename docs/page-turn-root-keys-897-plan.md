# §1.897 紙めくりの演出中に ROOT に届いたキーを、全画面の描画 pass へ値として運ぶ — 設計

- 状態: 設計の下書き r1 (2026-12-05、設計の下書き担当。作業ツリー `G:\home\mimageviewer-triagefix18`、
  ブランチ `fix-897-root-keys-as-values`、master 2a97505b3 から)。独立設計レビュー前。実装・テストは未着手。
- 正本のバックログ: [next-release-backlog.md](next-release-backlog.md) §1.897
- 利用者の判断 (2026-12-05、統括経由): 案 A「ROOT のキーを値として運ぶ」。凍結の手続きが要る。
  見え方は変わらない (落ちていたキーが処理される) 想定。
- 関連する正本: [page-turn-animation-plan.md](page-turn-animation-plan.md) §17.2 (frame 共通境界と ROOT 転送)、
  [keymap-spec.md](keymap-spec.md) (Windows の edge queue)、[operation-script-plan.md](operation-script-plan.md)
  の「ROOT から転送されたキーの分岐」(§1.363 段 3 の記録)、[detached-rework-plan.md](detached-rework-plan.md) §2・§11
- 実行時の挙動は誰も観測していない。本書の不具合の説明は、コードの読み取りと既存テストの読み取りによる。

---

## 0. 要点

- 今は、演出中に ROOT のフォーカスで届いたキーを `egui::Context` の clone として子 viewport の pass へ渡している。
  egui の Context は 1 つの状態を共有するので、子 pass の中ではその clone も子の viewport を指す。ROOT のキーは
  どの処理からも見えず、消費されない (コードで確定、§1.3)。
- 直し方: ROOT pass の中で、ROOT の所有の判定をしてから、ROOT のキーの材料 (native の key edge と egui の
  `Event::Key`) を ROOT の入力から**取り出して値にする**。値は既存の `FullscreenRootFrameInput` (update の
  スタック上の引数) が 1 フレームだけ持ち、全画面の描画 pass の**入口で 1 回だけ**、その pass の入力へ
  受け渡す。以後は全画面の通常のキー処理 1 本が、子自身のキーと一緒に処理する。
- これで、ROOT 専用の分岐 3 つ (`root_permitted`、終了キーの 2 周目、描画中の ROOT 用キー処理) と
  `Context` の比較が要らなくなる。App に状態は足さない。detached の述語・viewport の生成と配送は変えない。

---

## 1. 今のコード

### 1.1 観測された失敗と出どころ

- 実行時の観測は無い。§1.363 段 3 の担当 (script-363) が、ROOT 転送の分岐を通す前提のテストを書いたところ
  落ちたと報告した (backlog §1.897、[operation-script-plan.md](operation-script-plan.md) の
  「ROOT から転送されたキーの分岐」)。報告に挙がっている共有メモ `script-363-impl.md` は、この作業環境では
  見つからなかった (未確認)。
- 確認セッション (2026-12-05、master 1afeb7ba7 のコード読み) が原因をコードで確定した。本書で現在のコード
  (2a97505b3) を読み直し、同じ結論になった (§1.3)。

### 1.2 守るべき不変条件

1. 演出中 (`page_turn_barrier_active()`) に ROOT へ届いた全画面のキーは、演出の無いときと同じく、表示中の
   全画面の操作として**ちょうど 1 回**処理される。Esc (閉じる) を含む。
2. 処理の順は §17.2 の A〜D のまま: 終了入力 (A) を、ROOT 由来と全画面自身の両方を集めてから解決し、
   その後に継続の commit (B)、表示の捕捉 (C)、残りのキー (D) を新しい snapshot で処理する。
   ROOT の B (ブックマーク) と全画面の × が同じフレームでも × が勝つ。
3. 同じキーを ROOT と全画面で 2 回処理しない。1 フレームの移動の予算 (`continuation_committed`) を守る。
4. ROOT の所有 (ROOT のテキスト入力・IME・モーダル) が持つキーは、全画面へ渡さない。
5. ROOT のキーを F12 の別窓へ渡さない (root→detached を拒否する既存の routing のまま)。
6. 渡す値は 1 フレームだけ生きる。使われなければ捨てる。App に永続の pending を足さない (§17.2 の決定)。

### 1.3 違反を作る経路 (確認済み)

egui 側の事実 (vendor のコードで確認):

- `ContextImpl::viewport_id()` は `viewport_stack.last()` を返す (`vendor/egui/src/context.rs:749-751`)。
  `Context::viewport_id()` はそれを読むだけ (同 5047)。
- `Context::input()` は `ctx.viewport().input`、つまり stack の先頭の viewport の入力を読む (同 1400-1402)。
  別の viewport の入力を読むのは `input_for(id, ...)` だけ (同 1406)。
- immediate viewport は、同じ Context の上で入れ子の `run_ui` として描かれる。本番の wgpu 統合は
  `egui_ctx.clone()` を返し (`vendor/eframe/src/native/wgpu_integration.rs:1764`)、その ctx で
  `ctx.run_ui(input, callback)` を呼ぶ (同 1795 付近)。子の `RawInput.viewports` には全 viewport の情報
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
4. `render_fullscreen_viewport_with_root_input` (`src/ui_fullscreen.rs:29195`) の `render_fs_body` (同 29554)
   は、非 embedded のとき `main_ctx.show_viewport_immediate(fs_id, ...)` の中で呼ばれる (同 32183-32185)。
   ここは子の pass で、`ctx.viewport_id()` は全画面の viewport。
5. `begin_page_turn_viewer_frame(ctx, embedded, root_input)` (同 37039-37201):
   - `root_permitted` (同 37072-37079) は `keyboard_input_permits(&root.context)` と
     `keyboard_owner_for_pass(&root.context)` を見るが、どちらも子の viewport の値になる。
   - 終了キーのループ (同 37129-37177) は `[root.context, ctx]` を回すが、2 つとも子の入力を読む。
     `keyboard_input_permits` (`src/keyboard_input.rs:343-351`) は `ctx.viewport_id()` の focused (子は
     フォーカスが無いので false) と `frame_had_key_down(子)` (ROOT の edge は `source_viewport == ROOT` なので
     false) から判定し、discrete permit が無いので `continue` する。Esc はここで消費されない。
   - `page_turn_pre_draw(&root.context)` (同 37180-37181) の事実の観測も、`source = ctx.viewport_id()`
     (`src/ui_fullscreen/page_turn.rs:1870`) なので子の edge を見る。ROOT のキーは演出の取消・完了の事実にならない。
6. 描画中の ROOT 用キー処理 (`src/ui_fullscreen.rs:29642-29711`) は
   `root.context.viewport_id() != ctx.viewport_id()` が条件で、常に偽。ROOT 用の
   `handle_fs_key_input_with_operation` と `handle_fs_navigation_with_list_order_operation` は呼ばれない。
7. 子自身のキー処理 (同 30165-30170) も、子にフォーカスが無く子の edge も無いので、入口で戻る。
8. 結果: ROOT の edge は global の key frame に、egui の `Event::Key` は ROOT の `InputState` に残ったまま
   どの全画面の処理にも消費されず、次の `begin_frame` で捨てられる (`src/key_input.rs:5016-5047`)。
   ROOT pass は handled = true を返しているので、一覧のキー処理にも流れない (`update_phases.rs:2533-2547`)。

推測 (コードからの推論で、実行時の観測は無い):

- ROOT に演出中のフォーカスがあり得るのは、主に次の場合と読める。
  (a) 全画面を開いて 500 ms の猶予の間 (`src/app.rs:67712-67718`)。開いた直後の素早い連打で、2 打目以降が
  演出中に ROOT へ届く。
  (b) 「アプリを切り替えても全画面を保つ」が ON で ROOT にフォーカスが来たとき。フォーカスを全画面へ戻す
  `should_restore_fullscreen_focus_from_main_focus` は `!fullscreen_root_key_handled` を条件に含み
  (`src/app.rs:4598-` 付近)、演出中は handled = true なので、演出が終わるまで戻らない。
  (c) VST editor の切り替えなど、キーだけが main に届く場合 (`fullscreen_root_input_for_frame` の doc)。

### 1.4 同じ状態の producer / consumer

| 区分 | 場所 | 今の働き |
| --- | --- | --- |
| producer (値) | `fullscreen_root_input_for_frame` (35828) | 唯一。`context: ctx.clone()` と `destination` を作る |
| 運搬 | `input_root_keyboard` の戻り値 → `update_frame` のスタック → `render_fullscreen_viewport_with_root_input` | 1 フレームだけ |
| consumer 1 | `begin_page_turn_viewer_frame` の `root_permitted`・終了キーのループ・`page_turn_pre_draw(&root.context)` | 子の入力を読む (無効) |
| consumer 2 | `render_fs_body` の ROOT 用キー処理 (29642-29711) | 常に偽 |
| ROOT のキーの材料の producer | main HWND の subclass (`source_viewport = ROOT` の `KeyEdge`)、egui-winit の ROOT の `RawInput` | |
| ROOT の材料の他の consumer | 転送の判定より前の ROOT の処理 (`input_update_begin` 等)、ROOT の widget | 変更しない |

### 1.5 同型の入口と lifecycle

| 入口 | 今 | 本設計後 |
| --- | --- | --- |
| メインの全画面 (専用 viewport) | 演出中は転送 (無効) | 値で運ぶ (本件の対象) |
| メインの in-window 静止画 (embedded) | 転送しない (`(true, None)`)。ROOT pass の中で ROOT の ctx が処理 (正しい) | 変えない |
| active detached (F12) | 転送しない (`!viewer_session_is_detached()`)。F12 の描画は `render_fullscreen_viewport` (None) | 変えない |
| passive / pinned の別窓 | 別の context。ROOT の入力を受けない | 変えない |
| mIV Remote | IPC の命令。キーの経路ではない | 変えない |
| ゲームパッド | `page_turn_external_operations` 経由。キーの経路ではない | 変えない |
| native 動画の全画面 | 描画は native backdrop の分岐で早く戻る (29254 付近)。演出の対象外 | 変えない (値は捨てられる。今も処理されない) |
| ページ一覧 (overview) | 子の pass の overview 分岐が `handle_fs_key_input(ctx)` を呼ぶ | 受け渡したキーもそこで処理される |

lifecycle:

- open: 開いた時点では演出が無いので転送されない。
- switch: 同じフレームの入力で F12 へ移った場合 (`script_pass_destination` のコメント)、受け渡しの時点の
  `page_turn_destination()` が転送時の `destination` と違う → 値を捨てる (今の destination の照合を保つ)。
- close: 受け渡した Esc が A で `ExitViewer` を返す。continuation は commit されない。
- cancel: 転送の後、子の入口までに演出が終わっていれば、`begin_page_turn_viewer_frame` は通常の経路へ戻る。
  受け渡したキーは子の通常のキー処理で処理される (今は ROOT 用の分岐も無効なので落ちる)。
- 子の pass が走らないフレーム (fullscreen_idx が消えた、native 動画、`should_render_main_fullscreen_viewport`
  が偽): 値は `render_fullscreen_viewport_with_root_input` の終わりで捨てられる。今も処理されないので同じ。

---

## 2. 組み合わせを減らす手の検討 (CLAUDE.md「設計の簡素化」)

| 検討した手 | 採用 | 理由 |
| --- | --- | --- |
| ROOT のキーを、全画面の入口で子自身のキーと**同じ 1 本の流れ**に受け渡し、通常のキー処理 1 回で処理する | **する** | ROOT 用の分岐 3 つと `root_permitted` の上書きが消える。A〜D の順・1 フレームの移動の予算・overview・編集の取り込みなどの既存の判定を ROOT のキーにもそのまま使う。「ROOT と子を 2 回呼ぶ」組み合わせが無くなる |
| ROOT の所有の判定 (テキスト入力・IME・モーダル) を ROOT pass で済ませ、渡すかどうかをそこで 1 回決める | **する** | 子の pass では ROOT の所有を正しく読めない (§1.3)。判定の時点と所有の境界を揃える (憲法 §2-5) |
| 演出中は ROOT のキーを受け付けない (モーダル扱い) | **しない** | 演出中の Esc が効かない状態そのもの。§17.2 は演出中のキーで演出を終えて操作を受ける設計 |
| 演出中も ROOT pass の中で ROOT のキーを処理する (転送をやめる) | **しない** | §17.2 の「× が先」「新しい snapshot で処理」に反する (ROOT の B が子の × より先にブックマークを作る)。利用者の判断 (案 A) とも違う |
| 演出の無いときも常に全画面へ渡す (ROOT の予備経路 `handle_fullscreen_root_key_input` を廃止) | **しない** | 演出の無い通常の挙動 (リリース済み) を変える。VST の切り替え等のフォーカスの扱いに広く波及する。本件の範囲を超える |
| 子の pass の中で一時的に入力を ROOT の材料と入れ替えて、今の 2 回呼ぶ形を保つ | **しない** | 入れ替えと戻しが 2 段になり、途中の消費を戻す処理が要る。egui の memory の focus や keyboard owner の cache は入れ替えられず、ROOT の所有で判定するという目的も果たせない |
| キー処理の関数へ「どの viewport の入力か」を明示の引数で渡す | **しない** | `handle_fs_key_input_with_operation` だけで約 2,900 行 (37727-40611) あり、keymap の消費の API まで型が変わる。利用者の判断 (値で運ぶ) より範囲が大きい |
| キーを `KeyAction` などに解決してから運ぶ | **しない** | 解決は表示状態とモードに依存し、全画面のキー処理がそのまま解決と実行を兼ねている。解決だけを切り出す層は無い |

[operation-script-plan.md](operation-script-plan.md) §2.1 は「並びを 1 フレームに 1 つずつキーの入口へ注入する」案を
取りやめている。その理由は、合成した操作を複数フレームにわたって注入し、全部の問い合わせ関数・native の 2 段の
照合へ届いたかを確かめる「実行中」の状態ができることだった。本設計の受け渡しは、実際に配送されたキーの材料を
**同じフレームの中で 1 回だけ**、native の edge と egui の event の**両方を同じ持ち主が一緒に**移すもので、
複数フレームの状態も届いたかの判定も作らない。

まれな失敗は既定の割り切り (ログ + 通知の対象になる失敗は本件に無い。受け渡せなかった値は捨てる)。

---

## 3. 設計

### 3.1 型と持ち主

```rust
// src/ui_fullscreen.rs (既存の型の中身を変える)
pub(crate) struct FullscreenRootFrameInput {
    destination: PresentationDestination,
    keys: RootKeyIngress,          // 旧 `context: egui::Context` を置き換える
}

// 新規 src/ui_fullscreen/root_key_ingress.rs (名前は案)
/// ROOT pass で ROOT の入力から取り出した、そのフレームのキーの材料。
/// 持ち主はこの値だけ。全画面の描画 pass の入口で 1 回だけ受け渡すか、捨てる。
pub(crate) struct RootKeyIngress {
    native: crate::key_input::TakenKeyDelivery, // 下の key_input の型 (Windows のみ中身あり)
    egui_keys: Vec<egui::Event>,                 // ROOT の InputState.events から移した Event::Key だけ
}
```

- 値の寿命は今の `FullscreenRootFrameInput` と同じ (update のスタック、1 フレーム)。App・bundle・context に
  欄を足さない。`Option` の sentinel や pending も足さない。
- `RootKeyIngress` は `Clone` にしない (2 回受け渡せないことを型で保つ)。

### 3.2 key_input に足す関数 (名前は案)

```rust
/// このフレームの、指定 viewport を配送先とする edge を、消費可能な frame と不変の operation_frame の
/// 両方から取り出す。取り出した edge は、以後この値以外のどの消費者からも見えない。
pub(crate) fn take_viewport_key_delivery(viewport: egui::ViewportId) -> TakenKeyDelivery;

/// 取り出した edge を、配送先を `to` に替えて同じフレームの frame / operation_frame へ戻す。
/// operation_id・source_hwnd・修飾キー・押下/離しの順は保つ。`to` を frame_active_viewports に入れる。
pub(crate) fn admit_viewport_key_delivery(delivery: TakenKeyDelivery, to: egui::ViewportId);
```

- frame (未消費) と operation_frame (消費済みも含む不変の事実) の両方を移す。ROOT pass で転送の判定より前に
  消費された edge は frame に無いが、その事実は operation_frame にあり、演出の事実の観測
  (`native_operation_key_edges`) は今の ROOT の予備経路と同じく消費済みも見るため。
- 押下と離しの両方を移す (同じフレームの「押して離した」の判定 `released_after_match` を保つため)。
- 配送先の表し方は判断点 (§9 Q1)。案: `KeyEdge.source_viewport` を「この edge を消費できる viewport」として
  書き換え、送り元の窓は `source_hwnd` が保つ。合成入力の経路が既に `source_viewport: self.target.viewport` と
  配送先を入れている (`src/key_input.rs:2435`) ので、それと同じ意味になる。keymap-spec の「viewport を焼き付ける」
  の記述 (`docs/keymap-spec.md:1169-1176`) を、この転送だけが ROOT pass の判定で配送先を移すと改める。
- `return_keys` (Enter の押下状態) は enqueue の時点で送り元の viewport に記録済みで、移さない。

### 3.3 ROOT pass 側 (producer)

`fullscreen_root_input_for_frame` の演出中の分岐を、次の順にする。

1. 今の条件 (全画面・非 detached・演出中) と embedded の `(true, None)` はそのまま。
2. 新しい関数 `fullscreen_root_key_forwarding(&mut self, ctx) -> RootKeyForwarding` (名前は案、
   `Forward` / `LeaveInRoot`) で、ROOT pass の ctx (ここでは本当に ROOT) から ROOT の所有を判定する:
   - `any_modal_dialog_open_for_fullscreen_keys()` → `LeaveInRoot` (ダイアログが使う)
   - `keyboard_owner_for_pass(ctx).blocks_legacy_keymap_shortcuts()` → `LeaveInRoot` (ROOT のテキスト入力等)
   - `ime_input_active(ctx)` → `LeaveInRoot`
   - `keyboard_input_permits(ctx).discrete.is_none()` → `LeaveInRoot` (ROOT に配送済みのキーが無い)
   - それ以外 → `Forward`
   旧 `root_permitted` (子の pass で計算していた、37072-37079) の意図をここへ移したもの。
   `handle_fullscreen_root_key_input` の冒頭の判定と同じ所有の事実を使う ([page-turn-animation-plan.md](page-turn-animation-plan.md)
   173・240 行の「ROOT 転送は `handle_fullscreen_root_key_input` と同じ所有・modal/IME 条件で宛先を確定」)。
3. `LeaveInRoot` → `(true, None)`。キーは ROOT に残す (handled = true は今と同じ)。
4. `Forward` → `RootKeyIngress::take_from_root_pass(ctx)`:
   - `key_input::take_viewport_key_delivery(ViewportId::ROOT)`
   - `ctx.input_mut(|i| ...)` で `i.events` から `Event::Key` だけを順を保って抜き出す。`Text`・`Ime`・
     `Copy`・`Cut`・`Paste` などは ROOT に残す。`i.raw.events` (不変の元の配送) は触らない。
   - 何も取れなければ `None` を返す。
   - `[fs-key] source=root forwarded edges=N events=M destination=...` を 1 行ログに出す (今は無言の経路)。
5. 戻り値は `(true, Some(FullscreenRootFrameInput { destination, keys }))`。

### 3.4 全画面の描画 pass 側 (consumer)

- `render_fs_body` の closure の先頭 (`let ctx = ...` の直後、ほかのどの入力処理よりも前) に 1 文:

  ```rust
  if let Some(root) = root_input.take() {
      root.admit_into_viewer_pass(ctx, self.page_turn_destination());
  }
  ```

  - `root_input` は closure が `&mut` で借りる `Option`。`take()` なので、egui が同じ viewport の pass を
    やり直しても (`request_discard`) 受け渡しは最初の pass の 1 回だけ。egui はやり直しの pass で
    `RawInput` の events を空にする (`vendor/egui/src/context.rs:1239`、`RawInput::take`) ので、子自身の
    event と同じ扱いになる。native の edge は frame に残り、消費の状態もやり直しをまたいで保たれる。
  - `admit_into_viewer_pass(self, ctx, current_destination)`:
    `self.destination != current_destination` なら捨てる (ログ 1 行)。一致すれば
    `key_input::admit_viewport_key_delivery(self.native, ctx.viewport_id())` と、
    `ctx.input_mut(|i| i.events.extend(self.egui_keys))`。`keys_down`・`modifiers`・`raw` は変えない
    (受け取る窓のキーボードの状態は変えない。native の照合は edge の修飾キーで行う)。
  - embedded のときは転送の値が作られないので通らない。仮に通っても `ctx.viewport_id()` は ROOT で、
    ROOT の材料を ROOT へ戻すだけになる (embedded 用の分岐を足さない)。
- 受け渡しの後は、全画面自身の入力として扱う。`keyboard_input_permits(ctx)` は子の focused が false でも、
  受け渡した押下の edge により `RoutedKeyEdge` の discrete permit を出す (`src/keyboard_input.rs:323-333`)。
  これは「その viewport へ配送された edge」の既存の意味と同じ。

### 3.5 変更する関数・消すコード

| 場所 | 変更 |
| --- | --- |
| `FullscreenRootFrameInput` (21075) | `context` を消し、`keys: RootKeyIngress` を持つ |
| `fullscreen_root_input_for_frame` (35828) | §3.3 の順。転送の判定と取り出しを ROOT pass で行う |
| 新 `fullscreen_root_key_forwarding` | ROOT の所有の判定 (§3.3-2) |
| `render_fullscreen_viewport_with_root_input` の `render_fs_body` | 先頭で受け渡す (§3.4)。29642-29711 の ROOT 用キー処理を**消す** |
| `begin_page_turn_viewer_frame` (37039) | 引数 `root_input` を消す。`root`・`root_permitted` を消し、`owned_elsewhere` の `&& !root_permitted` を消す。終了キーのループを `ctx` 1 つにする。`page_turn_pre_draw(&root.context)` を消す |
| `FsScriptEntry::ForwardedKey` (20968) | 使われなくなるので消す。ROOT 由来のスロットは `FsScriptEntry::Key` で集まる |
| `src/key_input.rs` | §3.2 の 2 関数と `TakenKeyDelivery` |
| 新 `src/ui_fullscreen/root_key_ingress.rs` | `RootKeyIngress` と `take_from_root_pass` / `admit_into_viewer_pass` |

`handle_fullscreen_root_key_input` (演出の無いときの ROOT の予備経路) は変えない。

### 3.6 detached の述語・viewport の経路に触れる所・触れない所

- 触れる: `render_fullscreen_viewport_with_root_input` と `begin_page_turn_viewer_frame` は、メインの全画面と
  F12 の描画が共有する関数。F12 は今も `root_input = None` で呼ぶ (`render_fullscreen_viewport`、29190-29192、
  および F12 の入口) ので、受け渡しの 1 文は何もせず、終了キーのループは今と同じ `ctx` 1 つを回る。
  F12 の挙動は変わらない (コード上の変更は引数の削除と、None でしか通らない分岐の削除)。
- 触れない: `viewer_session_is_detached()` / `_or_switching()` などの述語、`show_viewport_immediate` の id と
  builder、viewport の生成・破棄・寿命、placement、HWND の登録、root→detached を拒否する routing、
  `DetachedWindowRuntime`、App・bundle の欄。

---

## 4. 憲法 §2 との照合

1. rect 一致捕捉に条件を足さない: 触れない。
2. geometry 由来の host_lost を recreate のきっかけにしない: 触れない。
3. App に detached 用の bool / Option を足さない: 足さない。値は既存の `FullscreenRootFrameInput` (update の
   スタックの引数) の中身を替えるだけ。
4. placement の新しい保存先・同期経路を作らない: 触れない。
5. 時間窓で競合を吸収しない: 使わない。転送するかは ROOT pass の中で ROOT の所有の事実 (同じ時間・同じ所有の
   境界) で決め、受け渡すかは `PresentationDestination` の一致で決める。物理キーの現在の level を代わりに使わない。
6. 実機の新症状にヒューリスティックを入れない: 該当なし (実機の症状からではなく、コードの読みとテストで直す)。
7. 指示書に無いものを直さない: §1.896 (native 動画の長押しメニュー) や key_input のほかの消費者には触れない。
8. 既存の detached テストを削除・弱体化しない: 消すテストは無い。本番と違う形 (Context を 2 つ作る) で
   ROOT 転送を組み立てている 4 本は、本番の形 (共有 Context) へ**組み立てを直す**。期待値 (閉じる・評価・
   移動の結果) は変えない (§6.3 に列挙。ClaudeCode の確認を取る)。

BA との対応: 「viewport の identity を別のもの (ここでは Context の clone) で代用した」という点で BA-4 の系統に
近い。ただし detached 固有の経路ではなく、メインの全画面の ROOT→子の転送の不具合。

症状パッチではなく構造的修正だと言える根拠:

- 根本原因 (共有 Context を「ROOT の入力」の代わりに渡していること) を取り除き、キーの材料そのものを値として
  運ぶ。guard・遅延・再試行・追加 repaint・一括 reset・silent fallback を足さない。
- 持ち主を 1 つにする: ROOT のキーは、ROOT pass の判定の後は `RootKeyIngress` だけが持ち、受け渡しの後は
  全画面の pass の入力だけが持つ。同時に 2 か所が持つ時間が無い (今は ROOT の InputState・global frame と
  clone の 3 か所から読める形だった)。
- 分岐が減る: ROOT 用の 3 か所の処理と `root_permitted` の上書きが消え、全画面のキー処理は 1 回になる。
  新しい分岐は「ROOT pass で渡すか」1 つと「受け渡し」1 文だけ。

---

## 5. 見え方・操作の変化と永続データ

利用者の判断「見え方は変わらない (落ちていたキーが処理される)」の範囲に入ると考える変化:

- 演出中に ROOT のフォーカスで押したキー (Esc・Enter・ページ送り・B など) が、全画面の操作として効く。
- ROOT で押したキーで、演出が子で押したときと同じく終わる・切り替わる (`page_turn_pre_draw` が ROOT 由来の押下を
  事実として見るようになる)。今は ROOT のキーでは演出が止まらない。

範囲の内か判断が要る、細かい変化 (§9 Q2・Q3):

- 演出中に ROOT に届いたキーのうち全画面のキー処理が使わなかったものは、ROOT の widget ではなく全画面の
  pass の残りの処理 (全画面の widget) から見える。今 (不具合のある形) は ROOT の InputState に残るので、
  ROOT の widget から見えていた。演出の数百 ms の間、ROOT の一覧は全画面の後ろにある。
- 全画面側の keyboard owner がキーを止める状態 (全画面の入力欄にフォーカスがある等) では、ROOT から渡した
  キーも止まる。旧設計の意図 (`root_permitted` で全画面側の止めを上書きする) は、D の通常のキー処理が全画面の
  owner で判定するので一貫して守れない。止まる側に揃える。
- 全画面側にフォーカスが無いので、「押し続け」の level の判定 (`FocusedKeyStatePermit`) は使えない。演出の自動の
  継続は押し続けではなく、届いた押下・自動繰り返しの edge ごとに受ける。Enter で開いた直後の Enter の抑止
  (`fs_suppress_enter_close_until_release`) も、全画面側にフォーカスが来るまで解けない (閉じない側に倒れる)。

リリース済みの永続データ: 影響なし (設定・DB・キャッシュの形も意味も変えない)。

公開文書: マニュアルは演出中のキーについて特別な説明をしていない (未確認なので、実装担当が
`htdocs/mimageviewer/manual/` を「めくり」「演出」で検索して確かめる)。設計文書は §7 の一覧を更新する。

---

## 6. テスト

### 6.1 共有 Context の形を本番と同じに回す方法

本番の形は「1 つの `egui::Context` を ROOT と全画面の viewport が共有し、全画面は ROOT pass の中の
`show_viewport_immediate` から、同じ Context の入れ子の `run_ui` で描かれる」(§1.3)。テストはこれを
そのまま作る。既存の例: `src/app/multiwindow_scenario_tests.rs:723-760` の `ScenarioDriver`、
`src/ui_fullscreen/front_popup_input_tests.rs:2068-2094`、13558102f で入った
`operation_script_media_root_fallback_runs_script_and_postprocessing_for_unfocused_child`。

```rust
// 骨子 (名前は案)。src/ui_fullscreen/page_turn/input_regression_tests.rs に置く
// (ready_wheel_viewer / accept_actual_wheel / draw_current がそこにある)。
struct SharedImmediateFrame {
    ctx: egui::Context,                                           // これ 1 つだけ。ROOT 用に別の Context を作らない
    child_passes: Rc<RefCell<Vec<(egui::ViewportId, Option<bool>)>>>,
    discard_first_child_pass: Rc<Cell<bool>>,
}

impl SharedImmediateFrame {
    fn install(ctx: &egui::Context) -> Self {
        ctx.set_embed_viewports(false);
        // 本番と同じ: renderer は受け取った ctx (= 同じ Context) で入れ子の run_ui を呼ぶ。
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let child = viewport.ids.this;
            let mut raw = egui::RawInput { viewport_id: child, focused: false, screen_rect: .., ..Default::default() };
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

    /// ROOT pass。update_frame と同じ 2 つの呼び出しを、同じ順で同じ pass の中で行う。
    fn root(&self, app: &mut App, root_events: Vec<egui::Event>, root_edges: Vec<KeyEdge>) {
        crate::key_input::set_test_frame_for_viewport(egui::ViewportId::ROOT, root_edges);
        crate::key_input::add_test_frame_active_viewport(app.fullscreen_viewport_id());
        let mut raw = egui::RawInput { viewport_id: egui::ViewportId::ROOT, focused: true, events: root_events, .. };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(true);
        self.ctx.run_ui(raw, |ui| {
            assert_eq!(ui.ctx().viewport_id(), egui::ViewportId::ROOT);
            let (handled, forwarded) = app.fullscreen_root_input_for_frame(ui.ctx()); // 本番の producer
            assert!(handled);
            app.render_fullscreen_viewport_with_root_input(ui, forwarded);           // 本番の consumer
        }).drop_without_applying_deltas();
        // 形の証明: 子の pass が同じ Context の上で、ROOT 以外の id・フォーカス無しで走った。
        assert!(self.child_passes.borrow().iter()
            .any(|(id, focused)| *id != egui::ViewportId::ROOT && *focused == Some(false)));
    }
}
```

守ること:

- ROOT 用に 2 つ目の `egui::Context` を作らない。`FullscreenRootFrameInput` を手で組み立てない (欄は private に
  する)。必ず `fullscreen_root_input_for_frame` で作らせる。
- ROOT のキーは、本番と同じく native の edge (`source_viewport = ROOT`) と egui の `Event::Key` の両方で入れる。
  egui の event だけだと、本番に無い形になる (main HWND には subclass があり edge が出る)。
- 演出の状態は、既存の `ready_wheel_viewer(&ctx, false, mode)` と `accept_actual_wheel` で全画面の viewport に作る
  (`root_focus_loss_forwarding_cannot_cancel_the_child_turn` と同じ)。前提として
  `page_turn_barrier_active()`、`!fullscreen_embedded_still_active()`、`page_turn_destination().viewport ==
  fullscreen_viewport_id()` を assert する (`settings.video_in_window_mode = false`、
  `viewer_presentation = Fullscreen` が要る場合は media テストに合わせる)。
- `set_immediate_viewport_renderer` は thread local。各テストの中で入れる。`lock_test_input()` と最後の
  `clear_test_frame()` を既存のテストと同じく使う。
- 可能なら 1 本は update の全体 (`eframe::App::logic` + `ui`) を通す: `ScenarioDriver::root_with_events` か
  `eframe::HeadlessEpiIntegration` (`src/app/tests/archive_inner_book_s1.rs:2513-2545`)。native の edge は
  `begin_frame` が frame を作り直すので、`set_test_frame_for_viewport` ではなく
  `enqueue_test_pending_edge` (`src/key_input.rs:5258`) で入れる。演出の状態を update の中で作れない場合は
  上の 2 呼び出しの形で足りる (update_frame と同じ関数を同じ順で呼んでいる)。

### 6.2 新しいテスト

再現 (修正前に落ちる形):

- R1 `root_escape_during_turn_closes_the_viewport_viewer_in_shared_context`: 演出中、ROOT にフォーカス、全画面に
  フォーカス無し。ROOT に Esc (edge + event)。期待: `fullscreen_idx == None`、continuation は commit されない、
  ROOT の Esc の edge が frame に残っていない。今のコードでは Esc がどこにも消費されず、全画面が残るので落ちる。
- R2 §1.363 段 3 で消したテストの復活:
  `operation_script_media_same_context_root_forwarding_reaches_child_owner_tail` (adc256441 で追加、13558102f で
  削除。削除の理由は operation-script-plan.md の「ROOT から転送されたキーの分岐」に記録: この分岐が共有 Context
  では働かず、§1.363 では直さずに別件にした)。ただし消した版は全画面に `focused: Some(true)` を与え、ROOT の
  キーを egui の event だけで入れていたので、本番の形 (ROOT にフォーカス、全画面に無し、edge あり) に直して戻す。
  期待はスクリプトの `FsNavigatorToggle` が全画面の pass の末尾で 1 回効くこと。

handler-level・状態遷移:

- R3 1 回だけ: 演出中に ROOT の→ (ページ送り) 1 回で、移動はちょうど 1 回 (継続の commit があったフレームは
  既存の予算どおり捨てる)。全画面にも同じフレームに→がある場合も、2 回の移動にならない。
- R4 やり直しの pass: R3 で子の最初の pass に `request_discard` を出させる (`discard_first_child_pass`、
  `max_passes` は既定の 2)。受け渡しが 1 回だけで、移動は 1 回。
- R5 終了が先: 演出中に ROOT の B (ブックマーク) と全画面の HUD の × が同じフレーム。閉じるだけで、ブックマークの
  要求が増えない (`page_turn_actual_close_widget_release_wins_before_continuation` の HUD の準備を流用)。
- R6 ROOT の所有は ROOT で判定: (a) ROOT の入力欄にフォーカス (keyboard owner が TextInput)、(b) モーダル表示中、
  (c) ROOT の IME 入力中。いずれも転送の値が `None`、ROOT の edge と event が ROOT に残る、全画面は変わらない。
- R7 宛先の不一致: ROOT pass の後、子の入口までに宛先が変わる場合 (テストでは `render_fullscreen_viewport_with_root_input`
  の前に `page_turn_destination()` を変える操作を挟む) は捨てる。どの viewer にも効かない。
- R8 演出が先に終わった場合: 転送の後、子の入口で演出が既に無い (同じフレームで完了済み) とき、受け渡したキーは
  子の通常のキー処理で 1 回処理される。
- R9 key_input の単体: `take_viewport_key_delivery` の後、ROOT の `frame_had_key_down` / `native_operation_key_edges`
  が空、`admit_viewport_key_delivery` の後、宛先で見えて operation_id・source_hwnd・順が同じ。押下と離しが
  同じフレームにある場合の `released_after_match` が保たれる。ROOT の他の viewport の edge は動かない。

兄弟の context の不変:

- R10 別窓がある状態 (passive の別窓を 1 つ開いた multiwindow の fixture) で R1 と R3 を行い、別窓の context の
  idx・演出の状態・frame の edge が変わらない。
- R11 active detached (F12) のセッション中は、演出中でも転送の値が作られない (`fullscreen_root_input_for_frame`
  が `(handle_fullscreen_root_key_input, None)` の側を通る、今と同じ)。F12 の窓の idx は ROOT のキーで変わらない。
- 既存の `section1676_embedded_page_turn_barrier_keeps_pending_close_for_update_delivery`
  (`src/app/tests/archive_inner_book_s1.rs:2616`、embedded では `forwarded.is_none()`) はそのまま通ること。

### 6.3 既存テストで組み立てを直すもの (期待値は変えない)

| テスト | 今 | 直し方 |
| --- | --- | --- |
| `page_turn_actual_root_close_is_resolved_before_continuation_capture` (`src/ui_fullscreen.rs:105283-105305`) | `owner` と `root` の 2 つの Context。手で作った値を `begin_page_turn_viewer_frame(..., Some(&forwarded))` へ | §6.1 の形で、ROOT の Esc が continuation の commit より先に閉じることを確かめる。期待 (`ExitViewer`、`fullscreen_idx == None`) は同じ |
| `page_turn_merge_rating_key_rebases_root_forwarded_root_and_viewer_before_navigation` の route 1 (`src/ui_fullscreen/page_turn/merge_tests.rs:82-148`) | `root` の Context を作り `FullscreenRootFrameInput { context: root.clone(), .. }` を手で作る | §6.1 の形 (ROOT に F6 と→の edge + event)。期待 (評価 0、`fullscreen_idx == Some(2)`) は同じ |
| `page_turn_merge_rating_empty_exits_all_key_routes_and_preserves_rating_history` の route 1 (同 151-210) | 同上 | 同上。期待 (`fullscreen_idx == None` 等) は同じ |
| `root_focus_loss_forwarding_cannot_cancel_the_child_turn` (`src/ui_fullscreen/page_turn/input_regression_tests.rs:1617-1670`) | `root_ctx` を別に作り、値を手で作る | §6.1 の形で ROOT に `WindowFocused(false)` だけを入れる。新しい設計ではフォーカスの事実は運ばないので、演出が取り消されない期待はそのまま成り立つ |

機械的な変更 (期待値は同じ):

- `begin_page_turn_viewer_frame(ctx, x, None)` の呼び出し (`src/ui_fullscreen.rs`、`src/ui_fullscreen/page_turn.rs:5728-5771`、
  `input_regression_tests.rs` の各所、`begin_current_page_turn_frame_for_test`) から第 3 引数を消す。
- `operation_script_owner_all_entries_defer_until_tail_and_dispatch_navigation_once`
  (`src/ui_fullscreen/operation_script_owner_tests.rs:425-432`) の入口の一覧から `FsScriptEntry::ForwardedKey` を消す
  (列挙子の削除に伴う)。

変えないもの: `operation_script_media_root_fallback_runs_script_and_postprocessing_for_unfocused_child`
(演出の無いときの ROOT の予備経路。`forwarded.is_none()` の期待のまま)。

### 6.4 流すテストの範囲 (統括の段階分けに従う)

新規・変更したテストと、`page_turn`・`operation_script`・`still_window_mode_key_tests`・`key_input`・`keymap` の
page-turn 関連の filter。key_input の配送の型に触れる場合は §9 Q1 の決め方で範囲が変わる (`KeyEdge` に欄を足す場合は
共有の土台の変更になり、本体 lib 全件が要る)。

---

## 7. 実装の指示書に入れる変更ファイルと、実装担当が守る点

変更ファイル (予定):

- `src/ui_fullscreen.rs` (§3.5 の表)
- `src/ui_fullscreen/root_key_ingress.rs` (新規) と `src/ui_fullscreen.rs` の `mod` 宣言
- `src/key_input.rs` (§3.2)
- テスト: `src/ui_fullscreen/page_turn/input_regression_tests.rs`、`src/ui_fullscreen/page_turn/merge_tests.rs`、
  `src/ui_fullscreen/page_turn.rs` (呼び出しの引数)、`src/ui_fullscreen/operation_script_owner_tests.rs`、
  `src/ui_fullscreen/operation_script_media_tests.rs` (R2 の復活)、`src/ui_fullscreen.rs` のテスト
- 文書: [page-turn-animation-plan.md](page-turn-animation-plan.md) §17.2 (「frame-local な input 参照」を「ROOT pass で
  取り出したキーの値、入口で 1 回受け渡す」に改める注記)、[keymap-spec.md](keymap-spec.md) 189 行と 1169-1176 行、
  [architecture-overview.md](architecture-overview.md) 117 行、[operation-script-plan.md](operation-script-plan.md)
  の「ROOT から転送されたキーの分岐」(直したことと R2 の復活を書く)、
  [detached-rework-plan.md](detached-rework-plan.md) §11 (下の案)、[next-release-backlog.md](next-release-backlog.md) §1.897

実装担当が守る点:

1. 着手前に [detached-rework-plan.md](detached-rework-plan.md) §2 を読む。App・bundle・context に bool / Option /
   pending を足さない。時間窓・再試行・追加 repaint を足さない。
2. `Context::viewport_id()` / `input()` の比較で「ROOT の入力か」を判定するコードを新しく書かない。ROOT の判定は
   ROOT pass の中だけで行う。
3. 受け渡しは `render_fs_body` の先頭の 1 か所だけ。ほかの入力処理より前に置く (`consume_sidecar_restore_viewport_input`・
   `update_ime_state`・`detect_operation_script_events` より前)。
4. native の edge と egui の event は同じ値が一緒に移す。片方だけを移す・片方を写しで残す (2 か所が持つ) をしない。
5. 指示の前提をコードで確かめる: (a) 受け渡しより前に子の pass で egui の operation batch (`key_operation_ingress`) が
   作られても、受け渡した押下は native の事実 (operation_frame) から識別されること
   (`operation_key_edges`、`src/key_input.rs:4478-4505`)。(b) `source_hwnd` と `source_viewport` の組を照合する
   消費者 (HWND の登録との照合、`routed_return_key_held` 等) が無いか、あれば影響を書く。(c) `page_turn_pre_draw` の
   事実の `source` が ROOT から全画面に変わることで、同じ operation_id の重複の判定が変わらないこと。矛盾があれば
   設計担当へ返す。
6. 既存の detached テストは消さない・弱くしない。§6.3 以外で期待値が変わるテストが出たら止めて報告する。
7. 独立レビューを受けていないのに「ACCEPT」と書かない (誰のレビューかを書く)。

detached-rework-plan.md §11 の記録の案 (実装と合意の後に書く):

> ### 2026-12-xx: 紙めくりの演出中に ROOT に届いたキーを値として全画面へ運ぶ (§1.897)
>
> - 正本: [設計](page-turn-root-keys-897-plan.md)。演出中に ROOT のフォーカスで届いたキーを `egui::Context` の clone で
>   子の pass へ渡していたため、共有 Context の子 pass の中では子の入力を読み、キーがどこにも消費されなかった
>   (コードの読みとテストで確定。実行時の観測は無い)。
> - detached に触れる範囲: メインと F12 が共有する `render_fullscreen_viewport_with_root_input` に受け渡しの 1 文を置き、
>   ROOT 用のキー処理を消した。`begin_page_turn_viewer_frame` の ROOT 用の引数を消した。F12 は今も None で呼ぶので
>   挙動は変わらない。
> - 変えないもの: detached の述語、viewport の生成・配送・寿命、placement、root→detached を拒否する routing。
>   App・bundle に新しい bool / Option / pending は足していない。
> - 合意 (設計 / 実装): (独立レビューの担当・セッション・言葉を記録する)

---

## 8. 実機でしか確かめられない点

- 全画面を開いた直後 (500 ms の猶予の間) に素早くページ送りを連打し、演出中の 2 打目以降と Esc が効くか。
- 「アプリを切り替えても全画面を保つ」を ON にし、演出中にメインの窓へフォーカスを移してキーを押したとき、
  全画面が操作され、演出の後にフォーカスが全画面へ戻るか。
- VST の editor 等でキーだけがメインに届く状態での演出中のキー (再現の手順がある場合)。
- 確認の依頼は CLAUDE.md の規則どおり、利用者かサブ PC の担当が行う。エージェントは製品を起動しない。

---

## 9. 前提の食い違いと、判断が要る点

### 9.1 前提の食い違い (課題文・見立てとの差)

1. 行番号は現在のコードで少しずれている: 比較の分岐は 29642-29711 (見立ては 29656-29711)、終了キーのループは
   37129-37177 (見立ては 37122-37152)。内容は見立てどおり。
2. 落ちるのは Esc と終了キーだけではない。描画中の ROOT 用キー処理 (29642-29711) も常に偽なので、演出中に ROOT に
   届いた全画面のキーはすべて処理されない。`root_permitted` と `page_turn_pre_draw(&root.context)` も子の値を読む。
3. 見立ての「script-363 の共有 Context 版テスト (adc256441) は削除された」: adc256441 は追加したコミットで、削除は
   13558102f。削除の理由はコミットのメッセージには無く、同じコミットで直した operation-script-plan.md・
   keymap-spec.md・architecture-overview.md が「共有Contextの転送分岐は本機能では変更しない」「ROOT 側の予備経路を使う」と
   記録している。共有メモ `script-363-impl.md` はこの環境で見つからなかった。
4. 消したテストは全画面に `focused: Some(true)` を与えていた。§1.897 の本番の形 (ROOT にフォーカス、全画面に無し) とは
   違うので、そのまま戻すのではなく直して戻す (§6.2 R2)。
5. 「見え方は変わらない」について: 落ちていたキーが効くほかに、§5 の細かい変化 (使われなかったキーの行き先、全画面の
   owner による止め、押し続けの判定) がある。いずれも演出中に ROOT にフォーカスがある数百 ms の間だけ。

### 9.2 判断が要る点

- Q1 配送先の表し方: (a) `KeyEdge.source_viewport` を配送先として書き換える (案。合成入力と同じ意味、`KeyEdge` の形は
  変わらない)、(b) `KeyEdge` に配送先の欄を足し、消費者の照合を配送先に替える (送り元を不変に保てるが、`KeyEdge` を
  作る約 30 か所が変わり、共有の土台の変更になる)。設計の案は (a)。keymap-spec の「焼き付け」の記述を改める必要がある。
- Q2 使われなかった ROOT のキーの行き先: 全画面の pass の残りに見せる (案。全画面の窓に届いたキーとして扱う) か、
  全画面のキー処理の後に残りを ROOT へ戻すか。戻す形は受け渡しを 2 段にし、ROOT の widget は既に描いた後なので
  戻しても使われない。案のほうが単純。
- Q3 全画面側の owner がキーを止める状態で ROOT のキーも止まる点 (§5): 旧設計の `root_permitted` の意図とは違う。
  止まる側に揃える案でよいか。
- Q4 ROOT pass で取り出す egui の event を `Event::Key` だけにする点。`Copy` / `Cut` / `Paste` (意味の event) は
  ROOT に残す案。全画面のコピーのキーは native の edge と `Event::Key` で照合される見込みだが、実装担当が
  `clipboard_semantic_requests` の使われ方を確かめる。

## 設計担当 (ClaudeCode) の判断 (2026-12-05)

- 構造的修正であることに同意する。共有 Context の viewport_id / input の比較 (子の pass の中では常に子を指す) に頼るのをやめ、ROOT pass で ROOT の入力から取り出したキーを値で運び、子の pass の全画面の通常のキー処理 1 本で処理する。guard・時間窓・新しい App / bundle の状態を足さず、ROOT 用の分岐 3 つと `root_permitted` を消す。
- Q1: `KeyEdge.source_viewport` を配送先へ書き換える案を採る (合成入力と同じ意味、`KeyEdge` を作る箇所を変えない)。docs/keymap-spec.md の「viewport を焼き付ける」の記述を、転送で配送先へ書き換える例外として改める。
- Q2: 使われなかった ROOT のキーは全画面の pass に残す (受け渡しを 1 段にする)。
- Q3: 全画面側の owner が止めるときは ROOT のキーも止まる側に揃える。
- Q4: 取り出す egui の event は `Event::Key` だけ。Copy / Cut / Paste は ROOT に残す。
- §5 の演出中の数百 ms に限った細かい差 3 点は、落ちていたキーが処理されるようになる範囲の差として受け入れる (利用者の判断「ROOT のキーを値として運ぶ」の範囲内)。
