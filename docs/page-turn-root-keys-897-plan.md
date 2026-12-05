# §1.897 紙めくりの演出中に ROOT に届いたキーを、全画面の描画 pass へ値として運ぶ — 設計

- 状態: 設計の下書き r2 (2026-12-05、設計の下書き担当。作業ツリー `G:\home\mimageviewer-triagefix18`、
  ブランチ `fix-897-root-keys-as-values`、master 2a97505b3 から)。r1 (fcb2bd195) への独立設計レビュー
  (GPT-6.1 Sol / xhigh、read-only) は「構造的修正への合意: AGREE、判定: REVISE」。r2 は P1 2 件・P2 2 件を
  反映した (末尾「r1 の指摘と改訂の対応」)。実装・テストは未着手。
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
- 直し方 (r2): ROOT pass の中で、次の 2 つを**値として取り出す**。
  1. ROOT のキーの材料 (native の key edge と egui の `Event::Key`)。ROOT の入力からは取り除く。
  2. ROOT pass でしか正しく読めない、そのキーの**所有の事実** (ROOT の keyboard owner、discrete / 押し続けの
     許可、ROOT の前面 UI によるナビゲーションの止め、編集履歴の許可の材料)。
  値は既存の `FullscreenRootFrameInput` (update のスタック上の引数) が 1 フレームだけ持つ。
- 全画面の描画 pass では、今のコードが ROOT 用に用意している 2 か所 (終了入力 A と、残りのキー D) で、
  **「ROOT 由来の範囲」(scope)** を開いて同じキー処理を呼ぶ。scope の中では、キーの材料と所有の事実が値から
  供給され、子自身のキーの材料は見えない。scope の外では子自身のキーだけが見える。
- 判定の原則: **ROOT 由来のキーは、演出の無いときの ROOT 経路 (`handle_fullscreen_root_key_input`) が ROOT pass
  で使うのと同じ所有の事実で判定する。表示先 (全画面) の UI の状態は、全画面の pass で今の値を読む。** 違うのは
  処理する場所 (§17.2 の A と D) だけ。
- r1 は ROOT のキーを子の入力へ混ぜる形だったが、混ぜると出どころが分からなくなり、ROOT の前面 UI の止め・
  押し続けの判定・ROOT の非テキスト widget のフォーカスの扱いを ROOT のキーだけに当てられない (r1 の P1・P2)。
  r2 は出どころを保つ。
- `Context` の viewport_id / input の比較で ROOT を判定するコードは無くなる。App・bundle に状態は足さない。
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

1. 演出中 (`page_turn_barrier_active()`) に ROOT へ届いた全画面のキーは、演出の無いときの ROOT 経路と同じ
   所有の判定で、表示中の全画面の操作として**ちょうど 1 回**処理される。Esc (閉じる) を含む。
2. 処理の順は §17.2 の A〜D のまま: 終了入力 (A) を、ROOT 由来と全画面自身の両方を集めてから解決し、
   その後に継続の commit (B)、表示の捕捉 (C)、残りのキー (D) を新しい snapshot で処理する。
   ROOT の B (ブックマーク) と全画面の × が同じフレームでも × が勝つ。
3. 同じキーを ROOT と全画面で 2 回処理しない。1 フレームの移動の予算 (`continuation_committed`) を守る。
4. ROOT の所有 (ROOT のテキスト入力・IME・モーダル) が持つキーは、全画面へ渡さない。
5. **ROOT の前面 UI (popup・メニュー) が開いているとき、ROOT 由来のナビゲーションのキーは拒否し、
   それ以外の今許可されている操作は許可する** (`fs_navigation_front_menu_presented` の送り元の止め、r1 P1-1)。
6. **ROOT 由来の自動繰り返しの押下は、演出の無いときの ROOT 経路と同じ証拠 (edge の並びと ROOT の押し続けの
   許可) で、ページ送りになるか捨てるかを決める** (r1 P1-2)。
7. ROOT のキーを F12 の別窓へ渡さない (root→detached を拒否する既存の routing のまま)。
8. 渡す値は 1 フレームだけ生きる。App に永続の pending を足さない (§17.2 の決定)。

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
  `should_restore_fullscreen_focus_from_main_focus` (`src/app.rs:4598-4610`) は `!fullscreen_root_key_handled` を
  条件に含み、演出中は handled = true なので、演出が終わるまで戻らない。
  (c) VST editor の切り替えなど、キーだけが main に届く場合 (`fullscreen_root_input_for_frame` の doc)。

### 1.4 ROOT 経路が今使っている所有の事実 (r2 で追加)

演出の無いときの ROOT 経路 (`handle_fullscreen_root_key_input` → `handle_fs_key_input_with_operation(ROOT の ctx)`) は、
ROOT の ctx から次を読む。r2 の値はこれをそのまま運ぶ。

| 事実 | 読む所 | ROOT の ctx で読むと |
| --- | --- | --- |
| keyboard owner | `keyboard_owner_for_pass(ctx)` (37741 ほか) | ROOT の owner。`fullscreen_raw_key_permit()` は非テキストの `FocusedUi` でも固定の Esc / 矢印を許す (`src/keyboard_input.rs:494-509`)。keymap の操作は `blocks_legacy_keymap_shortcuts()` で止まる |
| discrete / 押し続けの許可 | `keyboard_input_permits(ctx)` (37743) | ROOT が focused なら `FocusedViewport` の discrete と `FocusedKeyStatePermit { viewport: ROOT }` |
| 押し続けの判定 | `consume_page_turn_chord_inner` → `page_turn_chord_held(ctx, level_permit, chord)` (`src/keymap.rs:10584`・10762-10793) → `key_held_via_os(ROOT, ..)` (同 11402-11412) | 自動繰り返しだけのフレームでも、離しが同じフレームに無く OS で押されていれば `Trigger`。許可が無ければ `DroppedReleasedRepeat` (同 10754-10760) |
| ROOT の前面 UI の止め | `fs_navigation_front_menu_presented(ctx)` (`src/ui_fullscreen/in_page_scroll.rs:546-555`) | 送り元 (ROOT) の popup / メニューが開いていればナビゲーションを拒否 (37563・38692・40224 の 3 か所)。回帰テスト `src/ui_fullscreen/in_page_scroll/review_regression_tests.rs:149-162` |
| 編集履歴の許可 | `KeyboardOwner::edit_history_key_permit(viewport, popup_open, text_edit_focused)` (`src/keyboard_input.rs:454-483`)、呼び出しは `src/keymap.rs:12165`・12188・12296 付近 | 非テキストの `FocusedUi` でも popup が無ければ許可 |

子の pass の中では、これらは全部子の値になる (§1.3 と同じ理由)。r1 の「子の入力へ混ぜる」形では、混ぜた後に
ROOT のキーだけへこれらを当てる手段が無かった。

### 1.5 同じ状態の producer / consumer

| 区分 | 場所 | 今の働き |
| --- | --- | --- |
| producer (値) | `fullscreen_root_input_for_frame` (35828) | 唯一。`context: ctx.clone()` と `destination` を作る |
| 運搬 | `input_root_keyboard` の戻り値 → `update_frame` のスタック → `render_fullscreen_viewport_with_root_input` | 1 フレームだけ |
| consumer 1 | `begin_page_turn_viewer_frame` の `root_permitted`・終了キーのループ・`page_turn_pre_draw(&root.context)` | 子の入力を読む (無効) |
| consumer 2 | `render_fs_body` の ROOT 用キー処理 (29642-29711) | 常に偽 |
| ROOT のキーの材料の producer | main HWND の subclass (`source_viewport = ROOT` の `KeyEdge`)、egui-winit の ROOT の `RawInput` | |
| ROOT の材料の他の consumer | 転送の判定より前の ROOT の処理 (`input_update_begin` 等)、ROOT の widget | 変更しない |

### 1.6 同型の入口と lifecycle

| 入口 | 今 | 本設計後 |
| --- | --- | --- |
| メインの全画面 (専用 viewport) | 演出中は転送 (無効) | 値で運び、ROOT 由来の scope で処理 (本件の対象) |
| メインの in-window 静止画 (embedded) | 転送しない (`(true, None)`)。ROOT pass の中で ROOT の ctx が処理 (正しい) | 変えない |
| active detached (F12) | 転送しない (`!viewer_session_is_detached()`)。F12 の描画は `render_fullscreen_viewport` (None) | 変えない |
| passive / pinned の別窓 | 別の context。ROOT の入力を受けない | 変えない |
| mIV Remote | IPC の命令。キーの経路ではない | 変えない |
| ゲームパッド | `page_turn_external_operations` 経由。キーの経路ではない | 変えない |
| native 動画の全画面 | 描画は native backdrop の分岐で早く戻る (29254 付近)。演出の対象外 | 変えない (値は描画の後に ROOT へ返す、§3.5) |
| ページ一覧 (overview) | 子の pass の overview 分岐が `handle_fs_key_input(ctx)` を呼ぶ | D の ROOT 由来の scope で同じ関数を呼ぶ |

lifecycle:

- open: 開いた時点では演出が無いので転送されない。
- switch: 同じフレームの入力で F12 へ移った場合 (`script_pass_destination` のコメント)、scope を開く時点の
  `page_turn_destination()` が転送時の `destination` と違えば scope を開かない (今の destination の照合を保つ)。
- close: ROOT 由来の Esc が A で `ExitViewer` を返す。continuation は commit されない。
- cancel: 転送の後、子の入口までに演出が終わっていれば、`begin_page_turn_viewer_frame` は通常の経路へ戻る。
  ROOT 由来のキーは D の scope で処理される (今は無効なので落ちる)。
- 子の pass が走らないフレーム (fullscreen_idx が消えた、native 動画、`should_render_main_fullscreen_viewport`
  が偽): 値に残った材料は ROOT へ返す (§3.5)。

---

## 2. 組み合わせを減らす手の検討 (CLAUDE.md「設計の簡素化」)

| 検討した手 | 採用 | 理由 |
| --- | --- | --- |
| ROOT の所有の判定 (テキスト入力・IME・モーダル) を ROOT pass で済ませ、渡すかどうかをそこで 1 回決める | **する** | 子の pass では ROOT の所有を正しく読めない (§1.3)。判定の時点と所有の境界を揃える (憲法 §2-5) |
| ROOT 由来のキーの所有の事実を、ROOT 経路と同じもの (§1.4) に限って値で運び、表示先の UI の事実は全画面の pass で読む | **する (r2)** | 「ROOT 経路と同じ判定」という 1 つの原則で、前面 UI の止め・押し続け・非テキストの widget・編集履歴の扱いが全部決まる。表示先のモーダル・popup・編集の取り込みは今どおり全画面の pass が持つ |
| 出どころを保ち、ROOT 由来と全画面自身を別の scope で処理する (今のコードの「ROOT を先、全画面を後」の 2 回の呼び出しを、正しい入力で行う) | **する (r2)** | 同じフレームに両方のキーがあっても、それぞれ自分の所有の事実で判定できる。§17.2 の設計が元々この形 |
| ROOT のキーを、全画面の入口で子自身のキーと 1 本の流れに混ぜる (r1 の案) | **やめた (r2)** | 混ぜた後は出どころが分からず、ROOT の前面 UI の止め・ROOT の押し続けの許可・ROOT の `FocusedUi` の許可を ROOT のキーだけに当てられない (r1 P1-1・P1-2・P2-1)。混在するフレームでは全画面の owner が ROOT のキーを止め、`root_permitted` の意図とも違った |
| 演出中は ROOT のキーを受け付けない (モーダル扱い) | **しない** | 演出中の Esc が効かない状態そのもの。§17.2 は演出中のキーで演出を終えて操作を受ける設計 |
| 演出中も ROOT pass の中で ROOT のキーを処理する (転送をやめる) | **しない** (§9.2 Q5 に、分けて処理する変形を記録) | ROOT pass の中で全部を処理すると、§17.2 の「× が先」「新しい snapshot で処理」に反する (ROOT の B が子の × より先にブックマークを作る)。利用者の判断 (案 A) とも違う |
| 演出の無いときも常に全画面へ渡す (ROOT の予備経路 `handle_fullscreen_root_key_input` を廃止) | **しない** | 演出の無い通常の挙動 (リリース済み) を変える。VST の切り替え等のフォーカスの扱いに広く波及する。本件の範囲を超える |
| キー処理の関数へ「どの入力か」を明示の引数で渡す | **しない** | `handle_fs_key_input_with_operation` だけで約 2,900 行 (37727-40611) あり、keymap の消費の API まで型が変わる。scope は同じ情報を、入口の 2 か所で開閉する 1 つの値で渡す |
| キーを `KeyAction` などに解決してから運ぶ | **しない** | 解決は表示状態とモードに依存し、全画面のキー処理がそのまま解決と実行を兼ねている。解決だけを切り出す層は無い |

[operation-script-plan.md](operation-script-plan.md) §2.1 は「並びを 1 フレームに 1 つずつキーの入口へ注入する」案を
取りやめている。その理由は、合成した操作を複数フレームにわたって注入し、全部の問い合わせ関数・native の 2 段の
照合へ届いたかを確かめる「実行中」の状態ができることだった。本設計は、実際に配送されたキーの材料と、その所有の
事実を**同じフレームの中で**、1 つの値が持ち、native の edge と egui の event の**両方を同じ持ち主が**扱う。
複数フレームの状態も届いたかの判定も作らない。scope の中で読み替える helper は §3.4 に列挙し、取り残しを
テストで検査する (§6.2 R12)。

まれな失敗は既定の割り切り (ログ + 通知の対象になる失敗は本件に無い)。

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
/// ROOT pass で取り出した、そのフレームの ROOT のキー。持ち主はこの値だけ。
pub(crate) struct RootKeyIngress {
    material: crate::key_input::ForwardedKeyMaterial, // ROOT の edge (frame と operation_frame) と egui の Event::Key
    facts: RootKeyOwnership,                          // ROOT pass で判定した所有の事実 (§1.4)
    processed: bool,                                  // 全画面の pass のやり直しで 2 回処理しない
}

/// ROOT 経路 (`handle_fullscreen_root_key_input`) が ROOT の ctx から読むのと同じ事実。
#[derive(Clone, Copy)]
pub(crate) struct RootKeyOwnership {
    owner: KeyboardOwner,                          // keyboard_owner_for_pass(ROOT)
    permits: KeyboardInputPermits,                 // keyboard_input_permits(ROOT): discrete と押し続けの許可 (viewport = ROOT)
    navigation_blocked_by_root_front_ui: bool,     // fs_front_menu_presented(ROOT, ROOT の content_rect)
    root_popup_open: bool,                         // 編集履歴の許可の材料 (§3.4 の表)
    root_text_edit_focused: bool,                  // 同上
}
```

- 値の寿命は今の `FullscreenRootFrameInput` と同じ (update のスタック、1 フレーム)。App・bundle・context に
  欄を足さない。`RootKeyIngress` は `Clone` にしない。
- 所有の事実の欄は「ROOT 経路が ROOT の ctx から読むもの」に限る。実装担当は §3.4 の表を起点に、
  `handle_fs_key_input_with_operation` と、そこから呼ばれる keymap / keyboard_input の関数で ctx から読む
  **キーの所有に関する**値を一覧にして、表に無いものが見つかれば設計担当へ返す。

### 3.2 key_input に足すもの (名前は案)

```rust
/// このフレームの ROOT を送り元とする edge を、消費できる frame と不変の operation_frame の両方から取り出す。
/// 送り元 (source_viewport / source_hwnd) は変えない。取り出した edge は、この値と scope 以外から見えない。
pub(crate) fn take_forwarded_key_material(source: egui::ViewportId) -> ForwardedKeyMaterial;

/// 残った edge を同じフレームの frame / operation_frame へ戻す (§3.5)。
pub(crate) fn return_forwarded_key_material(material: ForwardedKeyMaterial);

/// 表示先 `destination` の pass の中で、ROOT 由来の範囲を開く。guard が生きている間、
/// destination を引数に取る消費・判定の関数は、`material` の edge だけを見る (全画面自身の edge は見えない)。
/// guard の drop で、残りを `material` へ戻す。入れ子は禁止 (debug_assert)。
pub(crate) fn enter_forwarded_scope(
    destination: egui::ViewportId,
    material: &mut ForwardedKeyMaterial,
    facts: ForwardedKeyFacts, // 押し続けの判定に要る ROOT の許可など、key_input / keymap が読む分
) -> ForwardedScopeGuard<'_>;
```

- 押下と離しの両方を移す (同じフレームの「押して離した」の判定 `released_after_match` を保つため)。
- operation_frame の事実 (ROOT pass で転送の判定より前に消費されたものを含む) も移す。演出の事実の観測
  (`native_operation_key_edges`) は、今の ROOT 経路と同じく消費済みも見るため。
- **送り元を書き換えない**。r1 の案 (配送先へ書き換え) はやめた。`keymap-spec.md:1169-1176` の「送り元の HWND と
  viewport を焼き付ける」はそのまま成り立ち、押し続けの判定で使う ROOT の Enter の latch (`routed_return_key_held(ROOT, ..)`)
  も送り元のまま読める。
- scope の状態は native の配送の持ち主 (`KeyInputState`) の中に、guard の寿命だけ置く。App には置かない。
  `begin_frame` で scope が開いていないことを debug_assert する (scope は描画 pass の中で閉じる)。

### 3.3 ROOT pass 側 (producer)

`fullscreen_root_input_for_frame` の演出中の分岐:

1. 今の条件 (全画面・非 detached・演出中) と embedded の `(true, None)` はそのまま。
2. 新しい関数 `fullscreen_root_key_forwarding(&mut self, ctx) -> RootKeyForwarding` (名前は案、`Forward(RootKeyOwnership)` /
   `LeaveInRoot`) で、ROOT pass の ctx (ここでは本当に ROOT) から判定する。**ROOT 経路がそのキーを処理し得るか**を
   基準にする (r1 P2-1):
   - `any_modal_dialog_open_for_fullscreen_keys()` → `LeaveInRoot` (ROOT 経路も捨てる。ダイアログが使う)
   - `ime_input_active(ctx)` → `LeaveInRoot`
   - ROOT の owner が `Modal` または `TextInput` → `LeaveInRoot` (ROOT 経路の全画面のキー処理は、この owner では
     固定キーも keymap の操作も受けない。キーは ROOT の入力欄のもの)
   - ROOT の owner が非テキストの `FocusedUi` → `Forward`。所有の事実に `FocusedUi` をそのまま入れるので、
     scope の中で固定の Esc / 矢印は通り (`fullscreen_raw_key_permit`)、keymap の操作は止まり、編集履歴は
     ROOT の popup の有無で決まる。r1 の「`blocks_legacy_keymap_shortcuts()` なら一律に渡さない」はやめた。
   - `keyboard_input_permits(ctx).discrete.is_none()` → `LeaveInRoot` (ROOT に配送済みのキーが無い)
   - それ以外 (`ApplicationShortcut` / `Unclaimed`) → `Forward`
3. `LeaveInRoot` → `(true, None)`。キーは ROOT に残す (handled = true は今と同じ)。
4. `Forward(facts)` → `RootKeyIngress::take_from_root_pass(ctx, facts)`:
   - `key_input::take_forwarded_key_material(ViewportId::ROOT)`
   - `ctx.input_mut(|i| ...)` で `i.events` から `Event::Key` だけを順を保って抜き出し、material に入れる。
     `Text`・`Ime`・`Copy`・`Cut`・`Paste` などは ROOT に残す。`i.raw.events` (不変の元の配送) は触らない。
   - 何も取れなければ `None`。
   - `[fs-key] source=root forwarded edges=N events=M owner=... destination=...` を 1 行ログに出す (今は無言の経路)。
5. 戻り値は `(true, Some(FullscreenRootFrameInput { destination, keys }))`。

`navigation_blocked_by_root_front_ui` は、今の `fs_navigation_front_menu_presented` の送り元の止め
(`viewport != ctx.viewport_id() && self.fs_front_menu_presented(ctx, ctx.content_rect())`) と同じ計算を ROOT pass で行う。

### 3.4 全画面の描画 pass 側 (consumer): ROOT 由来の scope

`render_fs_body` は値を `&mut Option<FullscreenRootFrameInput>` で借りる。最初の pass でだけ使い
(`processed` を立てる)、やり直しの pass (`request_discard`) では使わない。

- **A (終了入力)**: `begin_page_turn_viewer_frame` の終了キーのループを、今の「`[root.context, ctx]` を回す」から
  「ROOT 由来の scope の中で 1 回、scope の外で 1 回」に替える。順は今と同じ ROOT が先。
  `page_turn_pre_draw` も同じく、ROOT 由来の scope の中で 1 回 (ROOT のキーの事実を観測)、外で 1 回。
  `owned_elsewhere` の `&& !root_permitted` は、ROOT 由来の scope の中では ROOT の owner で判定されるので消す
  (scope の外の判定は全画面の owner のまま)。
- **D (残りのキー)**: 29642-29711 の ROOT 用キー処理を、条件 `root.context.viewport_id() != ctx.viewport_id()` を
  消して、ROOT 由来の scope の中で呼ぶ形にする。呼ぶ関数と、`continuation_committed` による移動の予算は今のまま。
- scope を開く条件は `root.destination == self.page_turn_destination()` の一致だけ (今と同じ照合)。

scope の中で読み替えるもの (ROOT 由来のキーの所有の事実と材料) と、読み替えないもの (表示先の UI):

| 区分 | 関数・事実 | scope の中 |
| --- | --- | --- |
| 材料 | key_input の destination を引数に取る消費・判定 (`consume_key_press_edges_with_result`・`consume_key_down*`・`consume_key_edges`・`frame_had_key_down`・`pressed_key_down`・`claim_key_down_dispatch`・`native_operation_key_edges`・`operation_key_edges`・`is_frame_active` など) | material の edge だけ |
| 材料 | egui の twin (`Event::Key`) の消費 (`claim_egui_twin_key_events` など `ctx.input_mut` で events を触る所) | scope の間、表示先の `InputState.events` を material の event と入れ替え、閉じるときに戻す。表示先自身の event は scope の間見えない |
| 所有 | `keyboard_owner_for_pass` / `cached_keyboard_owner` | `facts.owner` |
| 所有 | `keyboard_input_permits` / `focused_key_state_permit` | `facts.permits` (viewport = ROOT) |
| 所有 | `FocusedKeyStatePermit::allows` / `FullscreenRawKeyPermit::allows` / `EditHistoryKeyPermit::allows` など、permit の viewport と `ctx.viewport_id()` を比べる所 | permit の viewport が scope の送り元 (ROOT) なら許可 |
| 所有 | `fs_navigation_front_menu_presented` の送り元の止め | `facts.navigation_blocked_by_root_front_ui`。表示先の止め (`fs_front_menu_presented_for_viewport(destination)`) は今の値 |
| 所有 | 編集履歴の許可の `popup_open` / `text_edit_focused` | `facts.root_popup_open` / `facts.root_text_edit_focused` |
| 押し続け | `page_turn_chord_held` → `key_held_via_os(permit.viewport(), ..)` | permit は ROOT のもの。`routed_return_key_held(ROOT, ..)` と OS の押下を読む (送り元を書き換えないので、そのまま ROOT を読む) |
| 押し続けの記録 | `record_page_turn_edge_hold(ctx, ctx.viewport_id(), still_held)` | 表示先 (めくった全画面) に記録する (下の「押し続けの挙動」) |
| 表示先の UI | モーダル (App 全体)・編集の取り込み・範囲選択・表示先の popup / シークストリップ / 回転メニュー・overview・`fs_context_menu_idx`・HUD の × | 読み替えない。全画面の pass の今の値 |

実装担当は、上の「材料」「所有」の列の関数を全部 scope に対応させ、表に無いのに `ctx.viewport_id()` からキーの
材料や所有を読む関数が見つかったら設計担当へ返す (§6.2 R12 で取り残しを検査する)。

**押し続け・自動繰り返しの挙動 (r1 P1-2 で確定)**:

- 初めての押下を含むフレーム: ページ送り (`Trigger`、`InitialPress`)。押し続けの許可は要らない。今の ROOT 経路と同じ。
- 自動繰り返しだけのフレーム: 同じフレームに離しが無く、ROOT の押し続けの許可があり、OS でそのキーが押されて
  いれば `Trigger` (`AutoRepeat`、`still_held = true`)。どれかが欠ければ `DroppedReleasedRepeat`。
  今の ROOT 経路 (ROOT の ctx で判定) と同じ証拠で、同じ結果になる。r1 の「全画面にフォーカスが無いので押し続けは
  使えない」(r1 §5) は撤回する。
- 渡す証拠: (1) ROOT の edge の並び (初めての押下か自動繰り返しか、同じフレームの後の離し、operation_id)、
  (2) ROOT pass で判定した押し続けの許可 `FocusedKeyStatePermit { viewport: ROOT }` (ROOT がそのフレームで focused
  だった事実)。OS の押下の読み取りは判定の時点で行う (今の ROOT 経路と同じ。憲法 §2-5 が禁じる「離散の押下の
  新旧の代わりに現在の level を使う」ではなく、既存の `classify_page_turn_input` の `still_held` の材料のまま)。
- 押し続けの記録 (`record_page_turn_edge_hold`) は、めくった表示先の viewport に付く (scope の中でも `ctx.viewport_id()`
  は表示先)。これで、表示先の「押し続けで通し描画へ上げる」判定 (`fs_page_turn_input_held` →
  `page_turn_edge_hold_this_frame(ctx, 表示先)`、`src/ui_fullscreen.rs:32807-32895`・33203-33215) が、ROOT で押し続けた
  ページ送りにも働く。
- 演出の無いときの ROOT 経路では、この記録が ROOT の viewport に付き、表示先は「フォーカスが無い」(`viewport_unfocused`)
  と判定されて通し描画へ上がらない (コードの読み。未確認)。本件はリリース済みの演出の無いときの経路を変えないので、
  ここは揃えない。差は §5 と §9.2 Q6 に記録する。

### 3.5 値の終わり方

- `render_fullscreen_viewport_with_root_input` の終わり (ROOT pass に戻った後) で、値に残った材料を ROOT へ返す:
  `key_input::return_forwarded_key_material` と、`ctx.input_mut` (ここでは ROOT) で残りの `Event::Key` を ROOT の
  `InputState.events` へ戻す。
- 返す理由: 演出の無いときの ROOT 経路では、全画面のキー処理が使わなかったキーは ROOT に残り、ROOT の widget
  (非テキストの `FocusedUi` の部品など) が使う。演出中もその後の ROOT の widget からは同じに見える (§9.2 Q2)。
- 子の pass が走らなかった場合も同じく返す (今の不具合の形でも ROOT に残っているので、そこは変わらない)。

### 3.6 変更する関数・消すコード

| 場所 | 変更 |
| --- | --- |
| `FullscreenRootFrameInput` (21075) | `context` を消し、`keys: RootKeyIngress` を持つ |
| `fullscreen_root_input_for_frame` (35828) | §3.3 の順。判定と取り出しを ROOT pass で行う |
| 新 `fullscreen_root_key_forwarding` | ROOT 経路と同じ所有の判定 (§3.3-2) |
| `render_fullscreen_viewport_with_root_input` | 値を `&mut` で `render_fs_body` へ貸し、終わりで残りを ROOT へ返す (§3.5) |
| `render_fs_body` の 29642-29711 | 条件の Context の比較を消し、ROOT 由来の scope の中で今の処理を呼ぶ |
| `begin_page_turn_viewer_frame` (37039) | 引数を `Option<&mut RootKeyIngress>` (と destination の照合) に替える。`root_permitted` と `&& !root_permitted` を消す。終了キーのループと `page_turn_pre_draw` を「scope の中 1 回、外 1 回」にする |
| `FsScriptEntry::ForwardedKey` (20968) | 残す (ROOT 由来の D の入口として今と同じ意味で使う)。r1 の削除案は撤回 |
| `src/key_input.rs` | §3.2 の関数と型。destination を引数に取る消費・判定の関数に scope の分岐 |
| `src/keyboard_input.rs`・`src/keymap.rs` | §3.4 の表の「所有」の関数に scope の分岐 |
| `src/ui_fullscreen/in_page_scroll.rs` | `fs_navigation_front_menu_presented` の送り元の止めに scope の分岐 |
| 新 `src/ui_fullscreen/root_key_ingress.rs` | `RootKeyIngress` / `RootKeyOwnership`、`take_from_root_pass`、`with_scope(ctx, f)`、`return_to_root` |

`handle_fullscreen_root_key_input` (演出の無いときの ROOT の予備経路) は変えない。

### 3.7 detached の述語・viewport の経路に触れる所・触れない所

- 触れる: `render_fullscreen_viewport_with_root_input` と `begin_page_turn_viewer_frame` は、メインの全画面と
  F12 の描画が共有する関数。F12 は今も `root_input = None` で呼ぶ (`render_fullscreen_viewport`、29190-29192、
  および F12 の入口) ので、scope は開かれず、終了キーのループは今と同じ `ctx` 1 つ分だけ回る。
  key_input / keyboard_input / keymap の scope の分岐は、scope が開いていないときは今と同じ値を返す。
  F12 の挙動は変わらない。
- 触れない: `viewer_session_is_detached()` / `_or_switching()` などの述語、`show_viewport_immediate` の id と
  builder、viewport の生成・破棄・寿命、placement、HWND の登録、root→detached を拒否する routing、
  `DetachedWindowRuntime`、App・bundle の欄。

---

## 4. 憲法 §2 との照合

1. rect 一致捕捉に条件を足さない: 触れない。
2. geometry 由来の host_lost を recreate のきっかけにしない: 触れない。
3. App に detached 用の bool / Option を足さない: 足さない。値は既存の `FullscreenRootFrameInput` の中身を替える
   だけ。scope の状態は native の配送の持ち主 (`KeyInputState`) に guard の寿命だけ置き、フレームをまたがない。
4. placement の新しい保存先・同期経路を作らない: 触れない。
5. 時間窓で競合を吸収しない: 使わない。渡すかは ROOT pass の中で ROOT の所有の事実 (同じ時間・同じ所有の境界)
   で決め、scope を開くかは `PresentationDestination` の一致で決める。押し続けの判定は既存の
   `classify_page_turn_input` の材料 (edge の並び + 同じフレームの ROOT の許可 + 判定時の OS の押下) のままで、
   離散の押下の新旧を現在の level で代用しない。
6. 実機の新症状にヒューリスティックを入れない: 該当なし (実機の症状からではなく、コードの読みとテストで直す)。
7. 指示書に無いものを直さない: §1.896 (native 動画の長押しメニュー)、演出の無いときの ROOT 経路の押し続けの
   記録先 (§3.4 末尾) には触れない。
8. 既存の detached テストを削除・弱体化しない: 消すテストは無い。本番と違う形 (Context を 2 つ作る) で
   ROOT 転送を組み立てている 4 本は、本番の形 (共有 Context) へ**組み立てを直す**。期待値は変えない
   (§6.3。ClaudeCode の確認を取る)。

BA との対応: 「viewport の identity を別のもの (ここでは Context の clone) で代用した」という点で BA-4 の系統に
近い。ただし detached 固有の経路ではなく、メインの全画面の ROOT→子の転送の不具合。

症状パッチではなく構造的修正だと言える根拠:

- 根本原因 (共有 Context を「ROOT の入力」の代わりに渡していること) を取り除き、キーの材料と、ROOT pass でしか
  正しく読めない所有の事実を値として運ぶ。guard・遅延・再試行・追加 repaint・一括 reset・silent fallback を足さない。
- 持ち主を 1 つにする: ROOT のキーは、ROOT pass の判定の後は `RootKeyIngress` だけが持ち、全画面の pass では
  ROOT 由来の scope の中だけで消費され、残りは ROOT へ戻る。同時に 2 か所から消費できる時間が無い。
- 判定の正本を 1 つにする: ROOT 由来のキーは ROOT 経路と同じ所有の事実で、表示先の UI は表示先で判定する。
  r1 の独立レビューは方針 (ROOT の所有境界で取り出し、既存のフレーム内の引数で運ぶ) を構造的修正と認めた。

---

## 5. 見え方・操作の変化と永続データ

利用者の判断「見え方は変わらない (落ちていたキーが処理される)」の範囲に入ると考える変化:

- 演出中に ROOT のフォーカスで押したキー (Esc・Enter・ページ送り・B など) が、演出の無いときの ROOT 経路と同じ
  判定で全画面の操作として効く。ROOT の popup が開いていればナビゲーションは効かず、ほかの操作は効く。
  ROOT の非テキストの部品にフォーカスがあれば、固定の Esc / 矢印は効き、keymap の操作は効かない。
- ROOT で押したキーで、演出が子で押したときと同じく終わる・切り替わる (`page_turn_pre_draw` が ROOT 由来の押下を
  事実として見るようになる)。今は ROOT のキーでは演出が止まらない。
- ROOT で押し続けたページ送りは、子で押し続けたときと同じく自動繰り返しで進む。

範囲の内か判断が要る、細かい変化 (§9.2):

- 演出中に ROOT で押し続けたページ送りでは、表示先の「押し続けで通し描画へ上げる」判定が働く (§3.4)。演出の無い
  ときに ROOT で押し続けた場合は働かない (コードの読み、未確認)。演出の有無で通し描画への上がり方が違う (Q6)。
- 全画面のキー処理が使わなかった ROOT のキーは、ROOT へ戻すが、全画面の描画より前に描かれた ROOT の部品からは
  そのフレームでは見えない (Q2)。

リリース済みの永続データ: 影響なし (設定・DB・キャッシュの形も意味も変えない)。

公開文書: マニュアルは演出中のキーについて特別な説明をしていない見込み (未確認。実装担当が
`htdocs/mimageviewer/manual/` を「めくり」「アニメーション」で検索して確かめる)。設計文書は §7 の一覧を更新する。

---

## 6. テスト

### 6.1 共有 Context の形を本番と同じに回す方法

本番の形は「1 つの `egui::Context` を ROOT と全画面の viewport が共有し、全画面は ROOT pass の中の
`show_viewport_immediate` から、同じ Context の入れ子の `run_ui` で描かれる」(§1.3。r1 の独立レビューが本番と一致と確認)。
テストはこれをそのまま作る。既存の例: `src/app/multiwindow_scenario_tests.rs:723-760` の `ScenarioDriver`
(子ごとの event を map で渡す)、`src/ui_fullscreen/front_popup_input_tests.rs:2068-2094`、13558102f で入った
`operation_script_media_root_fallback_runs_script_and_postprocessing_for_unfocused_child`。

```rust
// 骨子 (名前は案)。src/ui_fullscreen/page_turn/input_regression_tests.rs に置く
// (ready_wheel_viewer / accept_actual_wheel / draw_current がそこにある)。
struct SharedImmediateFrame {
    ctx: egui::Context,                                                // これ 1 つだけ。ROOT 用に別の Context を作らない
    child_events: Rc<RefCell<HashMap<egui::ViewportId, Vec<egui::Event>>>>, // 子自身の egui の event (r1 P2-2)
    child_passes: Rc<RefCell<Vec<(egui::ViewportId, Option<bool>)>>>,
    discard_first_child_pass: Rc<Cell<bool>>,
}

/// そのフレームの native の入力。ROOT・表示先・兄弟の edge を、到着の順のまま 1 本の列で渡す (r1 P2-2)。
struct FrameKeys {
    edges: Vec<KeyEdge>,               // 各 edge の source_viewport に ROOT / 表示先 / 兄弟を入れる。押下と離しを混ぜてよい
    active: Vec<egui::ViewportId>,     // edge が無くても frame-active にする viewport (subclass 登録済みに相当)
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

    /// ROOT pass。update_frame と同じ 2 つの呼び出しを、同じ順で同じ pass の中で行う。
    fn root(&self, app: &mut App, root_events: Vec<egui::Event>, keys: FrameKeys) {
        // set_test_frame_for_viewport は frame / operation_frame を 1 つの viewport の入力で置き換え、
        // source_viewport も書き換える (src/key_input.rs:5265-5283) ので、混在の準備には使わない。
        // set_test_routed_frame は各 edge の source_viewport を保ち、frame-active も edge から作る (同 5285-5305)。
        crate::key_input::set_test_routed_frame(keys.edges);
        for viewport in keys.active { crate::key_input::add_test_frame_active_viewport(viewport); }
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

- ROOT 用に 2 つ目の `egui::Context` を作らない。`FullscreenRootFrameInput` を手で組み立てない (欄は private)。
  必ず `fullscreen_root_input_for_frame` で作らせる。
- ROOT のキーは、本番と同じく native の edge (`source_viewport = ROOT`) と egui の `Event::Key` の両方で入れる。
- ROOT・表示先・兄弟の edge は `set_test_routed_frame` に**到着の順のまま 1 本で**渡す。ROOT と表示先の押下・離しが
  入り混じる順 (例: ROOT の→押下、表示先の B 押下、ROOT の→離し) を作れること。子自身の egui の event は
  `child_events` で表示先の viewport へ渡す。
- 押し続けの状態は、合成入力のタイムライン (`arm_test_synthetic_input` / keymap のテストの `arm_held_right_for_test`、
  `src/keymap.rs:16830-16857`) で作る。テストでは OS の押下を読まない (`physical_key_down_from`、`src/key_input.rs:3443-3460`)。
- 演出の状態は、既存の `ready_wheel_viewer(&ctx, false, mode)` と `accept_actual_wheel` で全画面の viewport に作る
  (`root_focus_loss_forwarding_cannot_cancel_the_child_turn` と同じ)。前提として `page_turn_barrier_active()`、
  `!fullscreen_embedded_still_active()`、`page_turn_destination().viewport == fullscreen_viewport_id()` を assert する
  (`settings.video_in_window_mode = false`、`viewer_presentation = Fullscreen` が要る場合は media テストに合わせる)。
- 兄弟の別窓は、既存の `build_window_context_for_test` (例 `src/ui_fullscreen/in_page_scroll/review_regression_tests.rs:189`)
  か multiwindow の fixture で作り、その viewport の edge を同じ列に入れる。
- `set_immediate_viewport_renderer` は thread local。各テストの中で入れる。`lock_test_input()` と最後の
  `clear_test_frame()` を既存のテストと同じく使う。
- 可能なら 1 本は update の全体 (`eframe::App::logic` + `ui`) を通す: `ScenarioDriver::root_with_events` か
  `eframe::HeadlessEpiIntegration` (`src/app/tests/archive_inner_book_s1.rs:2513-2545`)。この場合は `begin_frame` が
  frame を作り直すので、edge は到着の順に `enqueue_test_pending_edge` (`src/key_input.rs:5258`) で入れる。
  演出の状態を update の中で作れない場合は上の 2 呼び出しの形で足りる (update_frame と同じ関数を同じ順で呼ぶ)。

### 6.2 新しいテスト

再現 (修正前に落ちる形):

- R1 `root_escape_during_turn_closes_the_viewport_viewer_in_shared_context`: 演出中、ROOT にフォーカス、全画面に
  フォーカス無し。ROOT に Esc (edge + event)。期待: `fullscreen_idx == None`、continuation は commit されない、
  ROOT の Esc の edge が frame に残っていない。今のコードでは Esc がどこにも消費されず、全画面が残るので落ちる。
- R2 §1.363 段 3 で消したテストの復活:
  `operation_script_media_same_context_root_forwarding_reaches_child_owner_tail` (adc256441 で追加、13558102f で
  削除。削除の理由は operation-script-plan.md の「ROOT から転送されたキーの分岐」に記録: この分岐が共有 Context
  では働かず、§1.363 では直さずに別件にした)。消した版は全画面に `focused: Some(true)` を与え、ROOT のキーを egui の
  event だけで入れていたので、本番の形 (ROOT にフォーカス、全画面に無し、edge あり) に直して戻す。

ROOT の前面 UI (r1 P1-1):

- R3a ROOT に popup を開いた状態 (`review_regression_tests.rs:149-162` と同じ作り方、widget のフォーカスは無し) で、
  演出中に ROOT の→ / K (ページスクロール)。ナビゲーションは起きない (`fullscreen_idx`・`fs_pan` が変わらない)。
- R3b 同じ状態で、ナビゲーションでない今許可されている操作 (例: 評価のキー、ズーム) は効く。
- R3c popup を閉じた後の同じ ROOT の→は効く。
- R3d 表示先 (全画面) の popup の止めは今どおり: 表示先に popup があれば ROOT の→も止まる。

押し続け・自動繰り返し (r1 P1-2。初めての押下のフレームと自動繰り返しだけのフレームを分ける):

- R4a 初めての押下だけのフレーム: ROOT の→ (repeat=false)。ページ送りが 1 回。押し続けの状態に関係なく `Trigger`。
- R4b 自動繰り返しだけのフレーム + 押し続け: 前のフレームで R4a を行った後、ROOT の→ (repeat=true)、合成のタイムラインで
  押されたまま。ページ送りが 1 回 (`AutoRepeat`)。表示先に押し続けの記録が付く (`page_turn_edge_hold_this_frame(ctx, 表示先)
  == Some(true)`)。
- R4c 自動繰り返しの後に同じフレームで離し: `DroppedReleasedRepeat`、ページ送り無し。
- R4d 自動繰り返しだけのフレームで、ROOT にフォーカスが無い (ROOT pass の permit が無い): ROOT 経路と同じく捨てる
  (`LeaveInRoot` か `DroppedReleasedRepeat` のどちらになるかを実装で確かめて固定する)。
- R4e 比較: R4a〜R4c を演出の無いときの ROOT 経路 (`handle_fullscreen_root_key_input`) で行い、ページ送りの回数と
  `PageTurnConsumeResult` の種類が演出中と同じであること。

ROOT の owner (r1 P2-1):

- R5a ROOT の非テキストの `FocusedUi` (ROOT のボタン等にフォーカス): 演出中の ROOT の Esc で閉じる、ROOT の矢印で
  ページ送り、keymap の操作 (例 B) は効かない。演出の無いときの ROOT 経路と結果が同じ。
- R5b 同じ状態で編集履歴のキー: ROOT の popup が無ければ許可、あれば拒否 (`edit_history_key_permit` の表と同じ)。
- R5c ROOT の owner が `TextInput` / ROOT がモーダル表示中 / ROOT の IME 入力中: 転送の値が `None`、ROOT の edge と
  event が ROOT に残る、全画面は変わらない。

順・回数・寿命:

- R6 1 回だけ: 演出中に ROOT の→ 1 回で、移動はちょうど 1 回 (継続の commit があったフレームは既存の予算どおり捨てる)。
- R7 やり直しの pass: R6 で子の最初の pass に `request_discard` を出させる (`discard_first_child_pass`、`max_passes` は
  既定の 2)。ROOT 由来の処理は 1 回だけで、移動は 1 回。
- R8 終了が先: 演出中に ROOT の B (ブックマーク) と全画面の HUD の × が同じフレーム。閉じるだけで、ブックマークの
  要求が増えない (`page_turn_actual_close_widget_release_wins_before_continuation` の HUD の準備を流用)。
- R9 混在するフレーム (r1 P2-2): ROOT の→押下、表示先の B 押下 (表示先の edge + 表示先の egui event)、ROOT の→離しを
  到着の順に 1 本で入れる。ROOT の→は ROOT の判定で 1 回、表示先の B は表示先の判定で 1 回。ROOT 由来の scope の
  中で表示先の B が消費されず、scope の外で ROOT の→が消費されない。
- R10 宛先の不一致: ROOT pass の後、子の入口までに `page_turn_destination()` が変わる場合は scope を開かず、
  ROOT のキーは描画の後に ROOT へ戻る。どの viewer にも効かない。
- R11 残りを ROOT へ戻す: 全画面のキー処理が使わない ROOT のキー (例: 割り当ての無いキー) は、描画の後に ROOT の
  frame と `InputState.events` に戻っている。子の pass が走らない場合 (例: `should_render_main_fullscreen_viewport` が偽
  に相当する呼び方) も戻る。
- R12 scope の取り残しの検査: scope の中で、§3.4 の表の「材料」「所有」の関数を全部呼び、ROOT の値が返ること
  (表のとおり)。scope の外では表示先の値が返ること。scope を閉じた後に表示先自身の edge と event が元のままであること。
- R13 key_input の単体: `take_forwarded_key_material` の後、ROOT の `frame_had_key_down` / `native_operation_key_edges`
  が空。scope の中では表示先を引数にした判定が material を見る。`return_forwarded_key_material` の後、送り元・
  operation_id・source_hwnd・順が元と同じ。兄弟の viewport の edge は終始動かない。

兄弟の context の不変:

- R14 兄弟の別窓がある状態で R1・R6・R9 を行い、別窓の context の idx・演出の状態・frame の edge が変わらない
  (兄弟の edge を同じ列に入れて、最後まで残っていることを確かめる)。
- R15 active detached (F12) のセッション中は、演出中でも転送の値が作られない (`fullscreen_root_input_for_frame`
  が `(handle_fullscreen_root_key_input, None)` の側を通る、今と同じ)。F12 の窓の idx は ROOT のキーで変わらない。
- 既存の `section1676_embedded_page_turn_barrier_keeps_pending_close_for_update_delivery`
  (`src/app/tests/archive_inner_book_s1.rs:2616`、embedded では `forwarded.is_none()`) はそのまま通ること。

### 6.3 既存テストで組み立てを直すもの (期待値は変えない)

| テスト | 今 | 直し方 |
| --- | --- | --- |
| `page_turn_actual_root_close_is_resolved_before_continuation_capture` (`src/ui_fullscreen.rs:105283-105305`) | `owner` と `root` の 2 つの Context。手で作った値を `begin_page_turn_viewer_frame(..., Some(&forwarded))` へ | §6.1 の形で、ROOT の Esc が continuation の commit より先に閉じることを確かめる。期待 (`ExitViewer`、`fullscreen_idx == None`) は同じ |
| `page_turn_merge_rating_key_rebases_root_forwarded_root_and_viewer_before_navigation` の route 1 (`src/ui_fullscreen/page_turn/merge_tests.rs:82-148`) | `root` の Context を作り `FullscreenRootFrameInput { context: root.clone(), .. }` を手で作る | §6.1 の形 (ROOT に F6 と→の edge + event)。期待 (評価 0、`fullscreen_idx == Some(2)`) は同じ |
| `page_turn_merge_rating_empty_exits_all_key_routes_and_preserves_rating_history` の route 1 (同 151-210) | 同上 | 同上。期待 (`fullscreen_idx == None` 等) は同じ |
| `root_focus_loss_forwarding_cannot_cancel_the_child_turn` (`src/ui_fullscreen/page_turn/input_regression_tests.rs:1617-1670`) | `root_ctx` を別に作り、値を手で作る | §6.1 の形で ROOT に `WindowFocused(false)` だけを入れる。フォーカスの事実は運ばないので、演出が取り消されない期待はそのまま成り立つ |

機械的な変更 (期待値は同じ): `begin_page_turn_viewer_frame(ctx, x, None)` の呼び出し (`src/ui_fullscreen.rs`、
`src/ui_fullscreen/page_turn.rs:5728-5771`、`input_regression_tests.rs` の各所、`begin_current_page_turn_frame_for_test`)
は、引数の型が替わるだけ (None のまま)。

変えないもの: `operation_script_media_root_fallback_runs_script_and_postprocessing_for_unfocused_child`
(演出の無いときの ROOT の予備経路)、`review_regression_tests.rs` の ROOT 経路の popup のテスト、
`operation_script_owner_all_entries_defer_until_tail_and_dispatch_navigation_once` (`FsScriptEntry::ForwardedKey` は残す)。

### 6.4 流すテストの範囲 (統括の段階分けに従う)

新規・変更したテストと、`page_turn`・`operation_script`・`in_page_scroll`・`still_window_mode_key_tests`・`key_input`・
`keyboard_input`・`keymap` の filter。r2 は key_input / keyboard_input / keymap の消費・許可の関数に scope の分岐を
入れるので、キー入力の共通の土台の変更に当たる。本体 lib 全件をブランチで流すかは統括が決める (CLAUDE.md の
「共有の土台を変えるブランチだけは例外で全件」に当たる見込み)。

---

## 7. 実装の指示書に入れる変更ファイルと、実装担当が守る点

変更ファイル (予定):

- `src/ui_fullscreen.rs` (§3.6 の表)
- `src/ui_fullscreen/root_key_ingress.rs` (新規) と `src/ui_fullscreen.rs` の `mod` 宣言
- `src/key_input.rs` (§3.2 と scope の分岐)
- `src/keyboard_input.rs`・`src/keymap.rs` (§3.4 の「所有」「押し続け」の関数の scope の分岐)
- `src/ui_fullscreen/in_page_scroll.rs` (`fs_navigation_front_menu_presented`)
- テスト: `src/ui_fullscreen/page_turn/input_regression_tests.rs`、`src/ui_fullscreen/page_turn/merge_tests.rs`、
  `src/ui_fullscreen/page_turn.rs` (呼び出しの引数)、`src/ui_fullscreen/operation_script_media_tests.rs` (R2 の復活)、
  `src/ui_fullscreen.rs` のテスト、`src/key_input.rs` のテスト (R13)
- 文書: [page-turn-animation-plan.md](page-turn-animation-plan.md) §17.2 (「frame-local な input 参照」を「ROOT pass で
  取り出したキーと所有の事実の値、表示先の pass の ROOT 由来の scope で処理」に改める注記)、
  [keymap-spec.md](keymap-spec.md) 189 行 (共有 Context の転送分岐を直したこと) と edge queue の節 (ROOT 由来の scope の
  説明を足す。送り元の焼き付けは変えない)、[architecture-overview.md](architecture-overview.md) 117 行、
  [operation-script-plan.md](operation-script-plan.md) の「ROOT から転送されたキーの分岐」(直したことと R2 の復活)、
  [detached-rework-plan.md](detached-rework-plan.md) §11 (下の案)、[next-release-backlog.md](next-release-backlog.md) §1.897

実装担当が守る点:

1. 着手前に [detached-rework-plan.md](detached-rework-plan.md) §2 を読む。App・bundle・context に bool / Option /
   pending を足さない。時間窓・再試行・追加 repaint を足さない。
2. `Context::viewport_id()` / `input()` の比較で「ROOT の入力か」を判定するコードを新しく書かない。ROOT の判定は
   ROOT pass の中だけで行い、子の pass では値と scope だけを使う。
3. scope を開くのは `begin_page_turn_viewer_frame` の A と、`render_fs_body` の D の 2 か所だけ。入れ子にしない。
4. native の edge と egui の event は同じ値が一緒に持つ。片方だけを移す・写しで残す (2 か所が持つ) をしない。
   送り元 (source_viewport / source_hwnd) を書き換えない。
5. §3.4 の表の関数を全部 scope に対応させる。表に無いのに `ctx.viewport_id()` からキーの材料や所有を読む関数を
   見つけたら、自分で判断せず設計担当へ返す。表示先の UI の事実は読み替えない。
6. 指示の前提をコードで確かめる: (a) 演出の無いときの ROOT 経路が ROOT の ctx から読むキーの所有の事実が §1.4 の表で
   尽きているか、(b) `page_turn_pre_draw` の事実の `source` が ROOT のままで、同じ operation_id の重複の判定と
   `focus_lost` の扱いが今の意図どおりか、(c) R4d の結果 (§6.2)。矛盾があれば設計担当へ返す。
7. 既存の detached テストは消さない・弱くしない。§6.3 以外で期待値が変わるテストが出たら止めて報告する。
8. 独立レビューを受けていないのに「ACCEPT」と書かない (誰のレビューかを書く)。

detached-rework-plan.md §11 の記録の案 (実装と合意の後に書く):

> ### 2026-12-xx: 紙めくりの演出中に ROOT に届いたキーを値として全画面へ運ぶ (§1.897)
>
> - 正本: [設計](page-turn-root-keys-897-plan.md)。演出中に ROOT のフォーカスで届いたキーを `egui::Context` の clone で
>   子の pass へ渡していたため、共有 Context の子 pass の中では子の入力を読み、キーがどこにも消費されなかった
>   (コードの読みとテストで確定。実行時の観測は無い)。ROOT pass でキーと所有の事実を取り出し、表示先の pass の
>   ROOT 由来の scope で、演出の無いときの ROOT 経路と同じ判定で処理する形にした。
> - detached に触れる範囲: メインと F12 が共有する `render_fullscreen_viewport_with_root_input` と
>   `begin_page_turn_viewer_frame` で、ROOT 由来の scope を開く 2 か所を置いた。F12 は今も None で呼ぶので scope は
>   開かれず、挙動は変わらない。
> - 変えないもの: detached の述語、viewport の生成・配送・寿命、placement、root→detached を拒否する routing。
>   App・bundle に新しい bool / Option / pending は足していない。
> - 合意 (設計 / 実装): (独立レビューの担当・セッション・言葉を記録する)

---

## 8. 実機でしか確かめられない点

- 全画面を開いた直後 (500 ms の猶予の間) に素早くページ送りを連打し、演出中の 2 打目以降と Esc が効くか。
- 同じく開いた直後にページ送りのキーを押し続けたとき、自動繰り返しで進み続けるか、離したところで止まるか。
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
5. 「見え方は変わらない」について: r2 では落ちていたキーが ROOT 経路と同じ判定で効く。残る差は §5 の 2 点
   (押し続けの通し描画、残りのキーが全画面の描画より前の ROOT の部品から見えない) で、演出中に ROOT にフォーカスが
   ある数百 ms の間だけ。
6. (r2) ROOT の前面 UI によるナビゲーションの止めは、既存のコード (`in_page_scroll.rs:546-555`) と回帰テスト
   (`review_regression_tests.rs:149-162`) が送り元と表示先の両方で行うと決めている。r1 はこれを見落とし、子へ混ぜると
   送り元の止めに届かなくなっていた。

### 9.2 設計担当の判断 (判断が要る点)

r1 で挙げた Q1〜Q4 は残し、r2 で変わる点を追記する。

- Q1 配送先の表し方: (a) `KeyEdge.source_viewport` を配送先として書き換える (r1 の案)、(b) `KeyEdge` に配送先の欄を足す。
  **r2 で解消**: 子の入力へ混ぜないので配送先を表す必要が無くなった。送り元は書き換えず、ROOT 由来の scope が
  「表示先の pass で ROOT の材料を読む」範囲を表す。keymap-spec の「焼き付け」の記述も改めない。
- Q2 使われなかった ROOT のキーの行き先: r1 は「全画面の pass の残りに見せる」案。**r2 で変更**: 子へ混ぜないので
  全画面の部品からは見えない。描画の後に ROOT へ戻す (§3.5)。ROOT 経路で残ったキーが ROOT の部品へ行くのと揃う。
  残る差: 全画面の描画より前に描かれた ROOT の部品からは、そのフレームでは見えない。戻さずに捨てる形 (単純だが、
  ROOT の非テキストの部品のキーが演出中だけ消える) と比べて、戻す形を案にした。
- Q3 全画面側の owner がキーを止める状態で ROOT のキーも止まる点: r1 は「止まる側に揃える」案。**r2 で撤回**:
  ROOT 由来のキーは ROOT の owner で判定する (旧 `root_permitted` の意図、演出の無いときの ROOT 経路と同じ)。
  全画面の入力欄にフォーカスがあっても、ROOT で押した Esc は ROOT の判定で効く。表示先のモーダル・popup・
  シークストリップ・編集の取り込みは今どおり表示先で止める。
- Q4 ROOT pass で取り出す egui の event を `Event::Key` だけにする点。`Copy` / `Cut` / `Paste` (意味の event) は
  ROOT に残す案。r2 でも同じ。実装担当が `clipboard_semantic_requests` (`src/app.rs:67078` 付近) の使われ方を確かめる。
- Q5 (r2 で追加) ROOT pass の中で処理を 2 つに分ける別案: ROOT 由来の A (終了入力と `page_turn_pre_draw`) を、全画面の
  描画の**前**に ROOT pass で ROOT の ctx のまま行い、D (残りのキー) を全画面の描画から戻った**後**に ROOT pass で
  行う (全画面の pass の `continuation_committed` を戻り値で受けて移動の予算に使う)。ROOT の ctx が本当に ROOT の時に
  処理するので、§3.4 の scope と helper の読み替えが要らず、P1・P2 は今の ROOT 経路の判定がそのまま満たす。
  §17.2 の順 (ROOT の終了入力が commit より先、ROOT の D は commit の後の snapshot で、全画面の × が ROOT の B より先) も
  保てる。違い: ROOT の D の結果がそのフレームの描画に入らず次のフレームになる。キーを全画面の pass へ運ぶ形ではなく、
  全画面の pass の結果 (commit の有無) を ROOT へ戻す形なので、利用者の判断 (案 A「ROOT のキーを値として運ぶ」) の文言と
  違う。r2 は案 A の文言に従って scope の形にしたが、変更の範囲は Q5 のほうがかなり小さい (key_input / keyboard_input /
  keymap に手を入れない)。統括から利用者へ、案 A のままか Q5 にするかを確かめてもらうのがよいと考える。
- Q6 (r2 で追加) 押し続けの記録先の差: 演出中に ROOT で押し続けたページ送りは、表示先に押し続けの記録が付いて通し描画へ
  上がる。演出の無いときの ROOT 経路は ROOT に記録が付き、表示先は上がらない (コードの読み、未確認)。本件ではリリース済み
  の演出の無いときの経路を変えないので揃えない。揃えるなら別件 (演出の無いときの ROOT 経路の記録先を表示先にする)。

---

## r1 の指摘と改訂の対応

r1 (fcb2bd195) への独立設計レビュー (GPT-6.1 Sol / xhigh、read-only) の判定: 構造的修正への合意 AGREE、判定 REVISE。
§6.1 の共有 Context の形は本番と一致と確認された。

| 指摘 | 内容 (要約) | r2 の対応 |
| --- | --- | --- |
| P1-1 | ROOT の popup によるナビゲーションの止めが失われる。既存の `in_page_scroll.rs:546` は送り元と表示先の両方を確かめるが、子の入力へ混ぜると送り元の確かめに届かない。ROOT で判定した操作別の許可を運び、popup 中のナビゲーションの拒否と、今許可されている操作の維持を両方検証する | 子へ混ぜる形をやめ、出どころを保つ ROOT 由来の scope にした (§0・§2・§3.4)。ROOT pass で `navigation_blocked_by_root_front_ui` を判定して運び、scope の中の `fs_navigation_front_menu_presented` の送り元の止めに使う (§3.1・§3.3・§3.4)。不変条件 5 を追加 (§1.2)。テスト R3a〜R3d (§6.2) |
| P1-2 | 「自動繰り返しの edge ごとに受ける」は成立しない。子に押し続けの許可が無く、自動繰り返しだけの入力は `DroppedReleasedRepeat` になる。維持する挙動と渡す証拠を確定し、初めての押下と自動繰り返しだけのフレームを分けた回帰を入れる | ROOT pass の押し続けの許可 (`FocusedKeyStatePermit { viewport: ROOT }`) を所有の事実として運び、scope の中の `page_turn_chord_held` で使う。挙動は演出の無いときの ROOT 経路と同じに確定 (§3.4「押し続け・自動繰り返しの挙動」)。送り元を書き換えないので ROOT の Enter の latch もそのまま読む。押し続けの記録は表示先に付く (§3.4、Q6)。r1 §5 の記述は撤回。不変条件 6 を追加。テスト R4a〜R4e |
| P2-1 | ROOT の `FocusedUi` を一律に拒否する判定は、通常経路と同じ所有条件ではない (固定の Esc / 矢印の許可、編集履歴の条件付きの例外)。許可範囲を整理し、R6 に非テキストの `FocusedUi` を足す | 渡す基準を「ROOT 経路がそのキーを処理し得るか」に改めた。非テキストの `FocusedUi` は渡し、owner をそのまま運んで scope の中で ROOT 経路と同じ許可にする (§3.3-2、§1.4 の表)。編集履歴の材料 (ROOT の popup / TextEdit) も運ぶ。テスト R5a〜R5c (旧 R6 を分けた)。Q3 を撤回 |
| P2-2 | §6.1 の native の fixture (`set_test_frame_for_viewport`) は global の frame を ROOT の入力で置き換えるので、兄弟の edge の不変を確かめられない。`set_test_routed_frame` 等で ROOT・子・兄弟の入力を一緒に準備し、押下・離しの混在する順と子自身の event も渡せるようにする | §6.1 の fixture を `set_test_routed_frame` に 1 本の到着順の列で渡す形 (`FrameKeys`) にし、子自身の egui の event を viewport ごとに渡す `child_events` を足した。update 全体を通す場合は `enqueue_test_pending_edge` を到着順に使う。混在のテスト R9、兄弟の不変 R14 |

r2 で r1 から変えたほかの点: 配送先の書き換え (旧 Q1) をやめた。使われなかった ROOT のキーは ROOT へ戻す (Q2)。
`FsScriptEntry::ForwardedKey` は残す。キー入力の共通の関数に scope の分岐が入るので、流すテストの範囲が広がる (§6.4)。
ROOT pass の中で処理を分ける、より小さい別案を Q5 に記録した。
