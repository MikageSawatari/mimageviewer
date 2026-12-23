# §1.1094 ループアニメーション 段 ②: 編集の画面とプレビューの 2 枚並び (v6.4 向けの設計)

2026-12-18、設計担当 (ClaudeCode Opus 5.5)。作り直しの設計書 `docs/loop-animation-ui-redesign-plan.md` (Astra 設計レビュー 4 回目で ACCEPT) の §2.2 から、2 枚並びだけを切り出して v6.4 に入れる (利用者決定 12-18)。あわせて「マスクを編集」のチェックと「マスクを表示」の切り替えを無くし、キャンバスの入力の持ち主を 1 つの判定で決める (利用者決定 12-18、§9)。**窓の形 (§2.1)・パネルの並び (§2.4)・プリセットの置き換え (§2.3)・線のドラッグ (§2.5) は入れない**。今の全画面の Area (`src/ui_loop_anim.rs:2872` 付近、`ModalLayout` `:2646〜2690`) のまま、キャンバスの枠 (`layout.canvas`) の中だけを変える。
コードの参照は `G:\home\mimageviewer-warn1094` の HEAD f99b9c167 (master c70c56f1e + 設計書)。作業ツリーには段 ① (開いたら再生 `Playing`・β の表記) の実装途中の変更があるが、このメモとは別の段。
第 1 回の設計レビュー (Astra、REVISE、P1 2・P2 6・P3 5) を受けた第 2 版を、第 2 回で ACCEPT (P2 2・P3 3 は実装で反映、§13)。対応は §12・§13。
この機能は未リリース。保存の形式は変えない。まれな失敗は既定の割り切り (ログ + 通知)。

## 1. 目的 (利用者の感想)
- 開いても何も起きないように見える。「書き出しの枠で見る」が既定オフなので、呼吸・ゆっくり寄るなどの動きが分からない。
- 効果を見るときもマスクの色が重なっていて、書き出しと違う見た目になる。
→ 編集の画面 (操作する) とプレビュー (書き出しと同じ見た目で再生) を同時に並べる。

## 2. 並べ方

追記: 以下の推論受付フレーム・`MaskJobPending` の 1 枚表示は、末尾「処理中の表示」で 2 枚表示へ変更した。書き出しの子画面は従来どおり。

- `layout.canvas` を 1 つの helper `split_canvas(canvas: Rect, landscape: bool) -> (edit: Rect, preview: Rect)` で 2 つに分ける。間は 8 px。2 つの枠は同じ大きさ (半分ずつ)。
- 並べ方は `state.aspect.ratio(doc.work_size) > 1.` (書き出しの枠が横長) なら上下 (上が編集、下がプレビュー)、それ以外 (縦長・正方形) は左右 (左が編集、右がプレビュー)。`aspect.crop(..).size()` は正規化座標なので使わない (第 1 回 P2-5)。出力の丸め・カメラの位相には依らない。縦横比の選択を変えると並べ方も変わる。
- 2 枚並びにするのは `Editing` の phase だけ (第 1 回 P2-2 と縮小案)。推論を受け付けた frame・`MaskJobPending` (今のスピナーと取消)・書き出しの設定・書き出し中・完了は、**今の 1 枚の止めた画面のまま** (`paint_frozen_canvas` を変えない)。phase が変わると絵の位置が変わるのは仕様とする。

## 3. 編集の画面
- 今の `canvas()` (`src/ui_loop_anim.rs:2115〜`) を、`edit` の枠で呼ぶ。入力を受けるのはこちらだけ (第 1 回 P2-3): 新しい押下 (左・右・中ボタン)・ホイール・Shift+ホイール・Space のパン・左右ドラッグのズームの判定を、すべて編集の枠の中に限る。今の判定は raw event を順に処理し、画像の中かどうかも見るが、拡大した作業の画像はプレビューの座標まで延びることがあるので、**画像の中の判定の前に、押した位置が編集の枠の中かを見る**。
  - 編集の枠で始めたドラッグは、プレビュー側へ出ても今の捕捉の規則で終わりまで扱う。プレビューで始めたドラッグが編集の枠へ入っても始めない。
  - 筆のカーソルと半径の円は、編集の枠の中で、持ち主が Mask (§9) のときだけ描く。描画の clip も編集の枠。
- 描くもの: 効果を掛けない作業の画像全体 (zoom / pan は今どおり)。**いつも**重ねる: 選んだもののマスクの色 (選んだ層の slot。動かさない範囲を選んでいてその範囲があればその slot)・書き出しの枠の線 (今の位相の枠)・マスクの図形と多角形の途中の点・流れと揺れの線・波紋の中心。表示の切り替えは無い (§9)。
- 効果を掛けない: uniform は `apply_editing_uniforms` の後に**全層の enabled を 0** にし (筆の一時表示のある層も。`render.rs:1082〜1117` は一時表示の層の enabled を `doc.layers[i].enabled` から書き直すので、その後で 0 にする)、crop は `[0,0,1,1]`。マスクの色に要る層の数・mask の index・筆の一時表示の texture は残す。

## 4. プレビュー
- `preview` の枠に、入力を受けない (`Sense::hover`) 領域として描く。zoom / pan は無し。クリックしても何もしない。
- 描くもの: 書き出しと同じ見た目。`paint = CanvasTransform::fit(preview.shrink(8.), available_preview_size(doc, aspect, format), 1., ZERO).rect()`、crop は今の `export_view` の時と同じ `camera_crop(doc, phase, frame)`。uniform は今の `frame_bytes` + `apply_editing_uniforms` のまま (派生の場が未到着の層は今どおり無効。全層を doc の enabled で上書きしない。第 1 回 P2-4)。マスクの色 (overlay) は無し。図形・線・枠の線は重ねない。
- 筆で塗っている途中のマスクも効果に反映する (今の筆の一時表示 `edit.render_previews()` を共有)。

## 5. 描画の資源
- 同じ frame に paint callback を 2 つ置くと、egui_wgpu はすべての `prepare` を先に走らせるので、1 組の `DrawResources` (uniform buffer と bind group、`render.rs:713〜`) を共有すると後の `prepare` が前を上書きする。→ `LoopAnimPreview` (`render.rs:809〜`) に **2 組目の `DrawResources`** を持たせる。読む texture (元の画像・マスク・派生の場・筆の一時表示) は共有する。
- `LoopAnimShaderCallback` (`render.rs:1073〜`) に `view: CanvasView { Edit, Preview }` と、overlay (マスクの色の slot) を引数として持たせ、`prepare` / `paint` はその view の uniform buffer と bind group を使う。共有の `LoopAnimPreview.overlay` を描くたびに切り替える形はやめる (選択を変えただけで bind group を作り直さないで済む。第 1 回 P2-4)。Edit は「全層の enabled 0 (各層の `20 + i * 40 + 3` 番目の f32)・crop 全体・overlay あり」、Preview は「今の uniform・overlay なし」。
- `LoopAnimPreview` を作り直す所 (`new`・`with_strokes`・`with_editing` ほか、2 組目が要る所すべて) で 2 組とも作る / 更新する。
- VRAM: `maximum_allocation_bytes` (`render.rs:34`) を `DRAW_BYTES * 3` に、`draw_bytes()` (`render.rs:830`) を `DRAW_BYTES * 2` にする。`Session::vram_bytes` は `preview.draw_bytes()` 経由で反映される。書き出しの renderer は 1 組のまま。共有の texture と筆の一時表示は二重に数えない。
- `DrawResources::new` は `Result` を返さない。GPU が無いときは今の「GPU の描画を利用できません」の経路のまま。wgpu の確保の失敗は今と同じ扱い (専用の回復は作らない)。

## 6. 「書き出しの枠で見る」を無くす
- `LoopAnimUiState::export_view` (`src/ui_loop_anim.rs:118`) とチェック (`:2611`)、その分岐 (本番のコードで 12 か所: `:2023,2159,2448,2457,2467,2474,2724,2755`、`stage_d.rs:300` ほか) を消す。プレビューが常にその役をする。
- `export_view` がオンの間は入力・マスクのキーを止めていた所 (`:2023,2724,2755`) は、条件から外す (編集の画面はいつも操作できる)。

## 7. 止めた画面 (子の phase)

追記: 以下の推論受付フレーム・`MaskJobPending` の 1 枚表示は、末尾「処理中の表示」で変更した。処理中も 2 枚を表示し、再生を続ける。

- 変えない (§2)。推論を受け付けた frame・`MaskJobPending`・書き出しの設定・書き出し中・完了は、今の 1 枚の止めた画面・スピナーのまま。`preview_size_tests.rs` も変わらない。ただし callback の構造体が変わるので、止めた画面 (`exporting.rs:193〜196,444〜473`) は `CanvasView::Preview`・overlay `None` で描く。`with_editing` の overlay の引数を消すなら、書き出しの開始と `edit.poll` の呼び出しも合わせる (第 2 回 P3-2)。
- 子の画面から戻った直後のホイール (第 2 回 P2-2): 子の画面の間は `pointer_inputs` を呼ばないので、`PointerOwner.position` に古い編集の枠の座標が残る。戻った後、移動の event なしでホイールだけ来ると、古い座標でズームや筆の半径の変更が通り得る。キャンバスへ入力を配送しない frame でも、pointer の最後の位置だけは `PointerOwner` に反映する (または戻るときに古い位置を無効にして取り直す)。ふつうの編集の frame の raw event の順の処理は今のまま。

## 8. 再生
- 段 ① の「開いたら再生」のまま。編集の画面は効果を掛けないので、再生中でもマスクを塗れる。再生中は今どおり毎 frame 描き直す。

## 9. 「マスクを編集」「マスクを表示」を無くし、入力の持ち主を 1 つに決める (利用者決定 12-18)
理由: 2 枚並びでは、プレビューがいつも効果だけを、編集の画面がいつもマスク・線・枠を出すので、表示の切り替えは要らない。「マスクを編集」のオン / オフは、点の入力とマスクの入力がぶつかるのを分けるための状態だったが、これを選んでいるものから決めれば、`active` × `show` × 選んだ効果 の組み合わせが消える (CLAUDE.md「状態の組み合わせを減らす」)。今の感想「マスクを追加しようとしてもチェックが入っておらず、編集の始め方が分からない」(§1.7 の B2・B3) も、状態ごと無くなる。

- `MaskUi::active` と `MaskUi::show` (`src/ui_loop_anim/mask.rs:34〜40`) を消す。チェック (`mask.rs:1024〜1025`) も消す。これらは UI の一時状態で、保存はしていない想定 (保存していたら、読むときに読み飛ばす。この機能は未リリースなので移行は要らない)。
- 点を置く効果: 流れ・揺れ・波紋 (`handle_canvas_input` が扱う 3 つ)。それ以外の層と動かさない範囲では、キャンバスの入力はいつもマスクの入力。
- 点を置く効果の層を選んでいるときだけ、入力の切り替え `CanvasMode { Effect, Range }` を使う (`LoopAnimUiState` に 1 つ)。利用者の感想 (2026-12-19: タブにもボタンにも見えず操作と中身の関係が不明) により、先頭の 2 択を廃止。効果の欄に「画面で線を置く」(波紋は「画面で中心を置く」)、「動かす範囲」の欄に「画面で範囲を描く」の枠付き・選択状態付きボタンを置く。
- 入力の持ち主と、実際にできる操作は分ける: 持ち主は入力の振り分けだけを決め、筆で塗れるかは今の `effective_target` が決める。

  | 選んでいるもの | 持ち主 | できる操作 |
  | --- | --- | --- |
  | 流れ・揺れ・波紋、Effect | Effect | 点・中心 |
  | 流れ・揺れ・波紋、Range | Mask | マスクの種類・対象に従う |
  | それ以外の層 | Mask | マスクの種類・対象に従う |
  | 動かさない範囲あり | Mask | マスクの種類・対象に従う |
  | 動かさない範囲なし | Mask | 編集の対象なし。画像を変えない |

- 範囲が全体のまま (`Full`、対象 `None`) で道具のボタンが出ないとき、範囲の欄に「筆で塗るには、マスクの種類を「手動」にします」と出す。全体を自動で手描きに変える処理は入れない (作り直しの §2.4 の範囲)。
- 入力の持ち主は 1 つの関数で決める: `fn canvas_input_owner(doc, state) -> InputOwner { Effect, Mask }` = 選んだ層が点を置く効果で `CanvasMode::Effect` なら Effect、それ以外は Mask。今 `state.mask.active` を見ている所 (`src/ui_loop_anim.rs:2153,2177,2323,2489,2727,2765,2777` ほか) は全部これに替える。`PointerScope.mask_active` (`:2153`) も独立の状態にせず、この関数の結果から作る。描く物 (マスクの図形・多角形の途中の点・流れと揺れの線・波紋の中心) は、持ち主に関わらず重ねる (今の `if mask.active { overlay } else if ..` (`:2485〜2554`) を独立の描画に分ける。第 1 回 P3)。
- 選ぶものと `CanvasMode` を変えるのは、1 つの遷移の関数 `set_canvas_target(edit, state, layer: Option<u32>, mode)` だけにする (第 1 回 P1-1・P2-1)。一覧で選ぶ・効果を足す・層を消す・プリセット・Undo / Redo で選び直す (`history_ui_boundary`、今は `state.selected_layer` に直接書いている `:933〜965`)・各欄の操作ボタン・道具のボタン・`LaTool*` のキー・推論の成功は、全部これを通す。
- 決め方:
  - 選ぶ層の ID が実際に変わったら、層の種類にかかわらず `CanvasMode::Effect` にする (点を置かない層では `canvas_input_owner` がいつも Mask を返すので、種類を調べなくてよい。パネルで足した層は `next` にしか無いことがあるため、種類を調べない形にする。第 2 回 P2-1)。同じ層が残る (Undo / Redo で選択が変わらない、同じ層の押し直し) なら今のモードを保つ。ただし履歴の境界の未確定入力・一時 texture の整理は今どおり行う。
  - リセット (`opening.rs:511〜523` の `select_layer(None)`) もこの関数を通す。選択 ID が変わらない対象の消失 (選んでいる動かさない範囲を外す) は今の `retire_removed_mask_target` のまま (`clear_fixed_tests.rs:563〜595,913〜928` の約束を保つ。第 2 回 P3-1)。「ゆっくり寄る」(`applied.selected_layer == None`) は今の選択を保つ意味なので、`stage_d.rs:274` の `if let Some(id)` を保ち、`None` を渡さない。
  - 各欄の操作ボタン: 押した方。
  - マスクの道具のボタン (`mask.rs:1057〜1065`、`.changed()` を `.clicked()` に) と `LaTool*` のキー: Range (点を置く効果の層を選んでいるとき)。道具が実際に変わったときだけ今の `mask_tool_switch_cleanup` を通す。
  - ふつうの推論 (`MaskJobHistory::Record`) が採用されたとき: Range (`jobs.rs:275〜276` の `active`/`show` をオンにしていた所)。呼吸の推論 (`ExtendPreset`) と、取消・失敗では変えない。
- 遷移の関数がする後始末 (持ち主か選ぶ層が変わったとき。同じ持ち主でも層が変われば行う):
  - 進行中の筆は、今の中断と同じく確定する (`mask_interruption_cleanup(true)` の扱い)。未確定の多角形・図形の選択は捨てる。
  - 確定前の点 (`state.path`)・波紋のドラッグ (`ripple_drag`) は捨てる。
  - 画面のドラッグ (`view_drag`) を終える。短押しの Space (`short_space`) は捨てる。
  - pointer の捕捉は、`pointer_inputs` の scope が変わったときの Cancel で終える (`canvas_input.rs:10〜16,166〜172`)。古い Release が新しい操作に届かないこと。
  - パネルが `next` (文書の写し) を編集中でも、キー (`edit.doc`)・推論 (`jobs.rs`) からでも、同じ関数で同じ後始末になる。
- キー: `LaConfirmPolygon`・`LaDeleteShape`・多角形の点の Undo は、持ち主が Mask のときだけ働く。`LaShowMask` は表示の状態が無くなるので、消費だけして何もしない (固定のキーへは渡さない。Esc に割り当てていても閉じない)。`LaPaintAdd`・`LaPaintErase` は今どおり。
- 今 `active`/`show` を立てている所はその行を消す: 動かさない範囲を選ぶ (`src/ui_loop_anim.rs:1870`)、領域・色の取得の後 (`:2388,2404`)、水面の続きの処理 (`stage_d.rs:300〜302`。水面の 2 層は揺らぎと光の走りで点を置く効果ではないので、筆を選ぶだけでそのまま塗れる)。
- これで B2 と B3 のマスクの色の条件は要らなくなる (B3 の道具の `.clicked()` は上の遷移に入れる)。2 枚並びが凍結に間に合わず外れる場合だけ、案内の文の段で B2・B3 を今の形で入れる。
- マニュアル (`manual/loop-animation.html` のマスクの編集・表示・キーの節、`manual/shortcuts.html` の LaShowMask) と、仕様書 `docs/keymap-spec.md:83,94〜102,121` (編集オフ・`LaShowMask`・書き出しの枠で見る間の Undo の扱い) を新しい形に直す。`LaShowMask` は `fixed_key_overridden` の一覧に残す。

## 10. 検査
- `split_canvas`: 横長の枠 (「素材に合わせる」で横長の素材も) で上下、縦長・正方形で左右。2 つの枠が重ならず `canvas` に収まる。
- **GPU (必須、第 1 回 P2-6)**: 今の `OffscreenGpu` (`src/loop_anim/render/gpu_tests/stage_d.rs:441〜478`) で、同じ frame に 2 つの callback を描き、画素を比べる。編集の側は元の画像 + マスクの色 (効果が掛からない)、プレビューの側は効果 + カメラ (マスクの色が無い)。筆の途中・無効な層・空のマスクを含める。今の `editing_mask_overlay_is_above_color_and_particles` (効果の掛かった絵にマスクを乗せる前提) は新しい仕様に直す。
- 入力: プレビューの枠での押下 (左・右・中)・ホイール・Shift+ホイール・Space のパン・ズームで、何も起きず履歴も増えない。拡大した作業の画像がプレビューの座標まで延びている状態でも同じ。編集の枠で始めた筆がプレビュー側へ出ても続き、離して確定する。プレビューで始めたドラッグが編集の枠へ入っても始まらない。今のパンの検査 (`canvas_tests.rs:1751〜1765`、`layout.canvas.center()` を押している) は編集の枠の中心に直す。
- 入力の持ち主:
  - 流れの層を選ぶと Effect で、クリックで点が置ける。「画面で範囲を描く」で Mask。
  - 範囲が全体のままの流れの層で「画面で範囲を描く」・`LaToolBrush` を押しても画像は変わらず、案内が出る。手動の範囲なら筆で塗れる (全体と手動を分けて検査)。
  - 選ばれている筆を押し直すと Range になる。
  - 流れ・揺れ・波紋以外の層・動かさない範囲ではいつも Mask。流れ・揺れ・波紋の 3 つとも、選んだら Effect に初めから戻る。Range の状態から流れ・揺れ・波紋を新しく足すと Effect (第 2 回 P2-1・P3-3)。リセットの後。動かさない範囲が無いときは画像を変えない。
  - Undo / Redo: 流れの層 A があり、波紋の層 B を足して「画面で範囲を描く」にしてから足したのを Undo → A が選び直され Effect になる。同じ層が残る Undo / Redo ではモードが変わらない。同じ層の押し直し・削除・追加も分けて検査 (`canvas_tests.rs:1971〜2004` を広げる)。
  - 後始末: Mask → Effect で未確定の多角形が消え、Effect → Mask で確定前の点が消える。波紋の中心をドラッグ中に `LaToolBrush` を押すと、ドラッグが終わり、後の Release が筆に届かない。同じ frame に古い Release → 新しい Press が来ても混ざらない。
  - ふつうの推論の採用で Range、呼吸の推論・取消・失敗では変わらない。水面の 1 層目を塗って 2 層目を選び、そのまま塗れる。
- キー: 持ち主が Effect のとき `LaConfirmPolygon`・`LaDeleteShape`・多角形の点の Undo が働かない。`LaShowMask` を Esc に割り当てて押しても閉じない。
- 子の画面 (書き出しの設定) から Esc で戻った直後、移動の event なしでホイールだけが届いても、古い位置でズーム・半径の変更が起きない (ポインタがプレビューの側にあるとき)。
- VRAM の上限 (`DRAW_BYTES * 3`) と `draw_bytes()` (`* 2`)。
- 止めた画面・推論の待ち・書き出しの大きさ (`preview_size_tests.rs`) は変わらない。ただし推論受付フレーム・推論の待ちは、末尾「処理中の表示」の 2 枚表示と入力遮断の検査へ変更した。
- `export_view`・`mask.active`・`mask.show` を前提にしていた検査は、新しい仕様に合わせて直す。
- スナップショットはループアニメーションの分 (`stage_d_tests.rs`・`export_dialog/tests.rs`、`docs/ui-snapshot-policy.md:542〜544`)。今のパネルの fixture はキャンバスを描かないので、2 枚並びの確認は上の GPU と入力の検査で行う。

## 11. 状態の組み合わせ (CLAUDE.md)
- `export_view`・`mask.active`・`mask.show` の 3 つの bool (8 通り × 選んだ効果) が消える。新しく足す状態は `CanvasMode` の 2 値 1 つで、意味を持つのは点を置く効果の層を選んでいるときだけ。入力の持ち主は `canvas_input_owner` 1 つで決まる。`CanvasView` (編集 / プレビュー) は描くときの引数で、状態としては持たない。

## 段 ③: 操作の案内 (2026-12-19)

追記: 以下の「推論受付後には見出しを出さない」は、末尾「処理中の表示」で変更した。推論受付フレーム・処理中の 2 枚にも見出しを出す。

- `Editing` の2枚を描いた後、それぞれの枠の左上に「編集」「プレビュー」を painter だけで重ねる。弱い文字色とテーマの窓背景の半透明色を使い、枠で clip する。入力領域・入力の持ち主・選択の遷移・GPU の資源は変えない。推論受付後や子の phase の1枚には出さない。
- 流れ・揺れ・波紋の2択ボタン直下に、Effect のときだけクリックによる点／中心の置き方を表示する。Range とそれ以外の効果には表示しない。操作自体は変更しない。
- 水面の通知は塗る案内を先頭にし、プリセット名と追加した効果の説明を続ける。100% の空パネルの Fits／バーなしと、スクロールバーの内余白を含む予約幅の直接検査も補強する。
- 回帰を追加したが、この作業では利用者の指定により cargo・製品起動・PNG 生成／更新・独立レビューは実施しない。既存の段 D の PNG は点を置かない効果のパネルとプリセットメニュー、書き出しの PNG は子の画面なので、今回の見出し／案内による変更は見込まない。2枚全体・流れ／揺れ／波紋の新しい画面の目視と必要な PNG の追加は引き継ぐ。

## 12. 第 1 回の設計レビューへの対応
| 指摘 | 対応 |
| --- | --- |
| P1-1 Undo / Redo の選び直しが初期化を通らない | 選ぶもの・モードを変えるのを遷移の関数 1 つにし、`history_ui_boundary` も通す。同じ層が残るときは保つ (§9、§10) |
| P1-2 「範囲を塗る」で既定の層は塗れない | 名前を「画面で範囲を描く」に、全体のときの案内、道具の `.clicked()`、全体と手動を分けた検査 (§9、§10) |
| P2-1 進行中の操作の終わらせ方 | 遷移の関数の後始末を列挙 (筆・点・図形・波紋・view_drag・short_space・捕捉の Cancel)、`PointerScope` は関数の結果から (§9) |
| P2-2 推論の受付と待ち | 子の phase と推論は今の 1 枚の画面・スピナーのまま (縮小案を採用、§2、§7) |
| P2-3 プレビューへの入力 | 押下・ホイール・パン・ズームを編集の枠に限る。枠の判定を画像の判定より先に。カーソルも (§3、§10) |
| P2-4 プレビューの uniform | 今の `frame_bytes` + `apply_editing_uniforms`。overlay を callback の引数に (§4、§5) |
| P2-5 並べ方の寸法 | `aspect.ratio(work_size) > 1.` (§2) |
| P2-6 同じ frame の実際の描画 | `OffscreenGpu` の画素の比較を必須に (§10) |
| P3 (5 件) | `DrawResources::new` の失敗の書き方、描画の独立、keymap-spec、スナップショットの所在、パンの検査の位置 (§5、§9、§10) |

## 13. 第 2 回の設計レビュー (ACCEPT) の指摘の反映
| 指摘 | 反映 |
| --- | --- |
| P2-1 新しく足した層は `next` にしか無い | 選択 ID が変わったら種類によらず Effect に (§9、§10) |
| P2-2 子の画面から戻った直後のホイールの位置 | 入力を配送しない frame でも pointer の位置を反映 (§7、§10) |
| P3-1 リセットと動かさない範囲の削除 | リセットも遷移の関数へ。`retire_removed_mask_target` は維持。ゆっくり寄るは `None` を渡さない (§9) |
| P3-2 止めた画面の callback | `CanvasView::Preview`・overlay `None` (§7) |
| P3-3 「流れ以外」 | 「流れ・揺れ・波紋以外」に、3 つとも検査 (§10) |

役割の分担 (第 2 回 §3): `set_canvas_target` = 選択・モードの変更と後始末、`canvas_input_owner` = 今の入力の持ち主、`mask_ui_changed` = マスクの道具・対象の変更、`history_ui_boundary` = 履歴による文書の入れ替えと一時状態の整理、`retire_removed_mask_target` = 選択 ID が変わらない対象の消失、`pointer_inputs` = 押下の捕捉と終了。

## 処理中の表示 (被写体を選ぶ / 領域を分ける)

案 C (2026-12-19 利用者決定)。被写体を選ぶ・領域を分ける処理を受け付けたフレームと `MaskJobPending` の表示だけを変更する。
状態はモーダルのまま、ジョブの所有・取消・結果の採用と `Session::poll` の早期 return は変えない。
編集とプレビューの 2 枚・見出しを編集中と同じ配置で描き、再生中のプレビューは動き続ける。
描くだけの編集側は hover 領域とし、ポインターのカーソルとブラシの円を出さない。
右と下の欄は同じ描画を無効化して使い、文書と UI の複製への変更は捨てる。
右の欄のスクロール ID と領域を共有し、処理前後で位置を保つ。
受け付ける操作は「キャンセル」と Esc のみ。
処理中のホイールは、無効の欄と入力を受けない絵では誰も受け取らない。各 pass の末尾では、同じ viewport の次の pass へ持ち越す平滑化の残りだけを破棄し、今の pass の差分とイベントは残す。復帰後の新しい入力は通常どおり扱う。
処理中は popup を持たず、欄の描画前にこのモーダルが開いている popup だけを ID 指定で閉じる。閉じる pass の Esc もジョブの取消として扱う。

右の欄の一番上の帯には必ずスピナー・処理の文字・「キャンセル」を 1 行で出す。
お知らせより進み具合を優先するが、お知らせ自体は消さない。取り消し後は待機の文字と無効なボタンを出す。
帯の高さは変えず、ボタンの幅を先に確保し、文字は残りの幅で省略する。
案 A (絵の上に枠) は絵を隠すため、案 B (ボタンのそば) はプリセットから呼ぶとボタンがなく、
欄がスクロールされていると見えないため採らなかった。

回帰テストと新規ダークのスナップショット定義を `src/ui_loop_anim/mask_progress_tests.rs` に置く。
既存の状態遷移テストと画像の基準は変更しない。

## マスクの見え方とモードのボタン (2026-12-19 利用者決定)

- 控えめなマスクでは範囲が分かりづらいとの感想に対応する。App の保存しない `local_adjust_mask_color_preset.colors()` を毎フレーム描画へ渡す。文書・UI 状態・自動保存へは追加しない。塗りは encoded sRGB の `base_rgb` × マスク値 × 155/255、縁は `boundary_rgb` × 235/255。
- `Frame` の末尾に名前付き `overlay_base` / `overlay_edge` を追加し、サイズ・バイト列・全 callback 構築を合わせる。プレビューと書き出しは overlay なしのまま。追加サンプルは編集で選んだ 1 枚だけ。
- 0.5 の等値線は上下左右の 4 サンプルの中心差分から画面上の距離を近似する。サンプル間隔は物理 px の `frame.paint.zw` の逆数。幅約 2 px (半幅 1 px、外側 0.5 px の平滑化) とし、拡大・縮小に追従する。微分命令を使わず、前段の非一様分岐による naga uniformity 制約を避ける。マスクが一定の所には縁を描かない。
- 流れ・揺れの入力中の点と確定・削除の組の先頭に「画面で線を置く」、波紋の中心の操作のそばに「画面で中心を置く」を置く。案内はボタン直下に常時表示し、Range の間は weak にする (12-19 補足)。「動かす範囲」の見出し直下に「画面で範囲を描く」を置く。両方とも `egui::Button::selected` で選択状態と accesskit を出す。
- 点を置かない効果と「動かさない範囲」は常にマスクの操作なので、このボタンは出さない。既存の入力 owner・選択変更・道具やキーによる Range 遷移は維持する。新しい状態や形式移行は不要 (未出荷)。
- 検証は依頼者が実行する。実装担当は cargo・ビルド・製品起動・他エージェントの呼び出し・git 書き込みを行わない。GPU 回帰と3枚の暗色スナップショットを追加。確認用 PNG は `mask_overlay_review_pngs_when_requested` が `LOOP_ANIM_REVIEW_PNG_DIR` 指定時だけ3配色を出力する。
- 新規回帰: `mask_overlay_palettes_boundary_physical_width_and_preview_export` (3配色の内外・境界・64/128物理px・Preview/書き出し不変)、`canvas_mode_buttons_sections_accessibility_and_tool_selection` (配置・選択状態・道具・対象外)、既存 `two_view_effect_guidance_keeps_space_in_both_modes` の案内位置検査を更新。
- 新規スナップショット: `loop_anim_canvas_mode_flow_effect_dark` / `loop_anim_canvas_mode_flow_range_dark` / `loop_anim_canvas_mode_ripple_effect_dark`。既存 `loop_anim_mask_progress_pending_notice_dark` は波紋の選択欄が写るため更新見込み。Stage D の色・光・粒子と書き出し設定の画像は今回のボタンを描かず不変の見込み。画像の生成・比較は未実施。


### 12-19 追加依頼: 優先1〜4の実装と残件

- HEAD `5ccb1f6da` から続行。マスクの濃さ155/255・縁235/255と中心差分の方式は維持する。
- `mask_overlay_review_pngs_when_requested` の確認用PNGを9枚へ拡張。同じ `LOOP_ANIM_REVIEW_PNG_DIR` 指定時のみ、明るい淡色・暗い模様・色相が一周する模様の各3配色を出す。512pxの作業/出力画像に、幅12pxの滑らかな円の縁と、ぼかしなしの矩形を両方置く。`mask_overlay_{light,dark,color}_{pink_cyan,cyan_orange,yellow_violet}.png`。指定なしではファイルを書かない。`docs/ui-review-checklist.md` はこのHEADには無かったため参照を省略。
- 確認の配置: 共通の `confirmation_dialog` (`egui::Modal`) に文・直下の横並びボタン・×をまとめる。テーマの `Frame::window` を使用し、背景クリックを無視、Enterでは確定しない。Esc/×/各ボタンの既存の処理は保つ。`ConfirmReset` と `ConfirmClearFixed` は描くだけの2枚表示と無効化した右/下の欄を使い回す。`ChooseDraft` は絵のない背景に同形の小窓を出す。固定設定の削除文は対象の名前を明示する。
- 書き出しは `with_dark_context_style` の包みを外す。他の暗色固定は無かった。通常のアプリDarkと従来のdark_visualsは同じapp_visualsを使うため、既存の暗色書き出し3画像は不変の見込み。Lightでは窓の塗り・文字色をそのStyleから取り、表示前後のLight/Dark両Styleとtheme_preferenceを変えない。
- 利用者の補足「行数が変わって下のUIがずれたので見間違えた」に対応し、点を置く説明文は常時表示、Range中はweakにした。他に右の欄でcanvas_modeによる行の増減は無い。流れ・揺れ・波紋についてボタン押下による往復で、範囲の見出しと種類欄の矩形が変わらない回帰を追加。
- 今夜の優先順に従い、優先5 (一覧の行の意味の統一)、6 (設定の枠と名前の見出し)、7 (絵の外の見出し) は残す。選択型・カメラの選択・enabledの保存・削除のライフサイクルは変更していない。ConfirmClearFixed/FixedTargetと関連action/腕は引き続き使用するため削除しない。これら残件用の途中コードは入れていない。優先8の各欄の操作ボタンは前回の実装を維持する。
- 追加テスト: `confirmation_dialog_centers_message_buttons_ignores_backdrop_and_enter`、`reset_confirmation_preserves_two_views_and_blocks_background`、`export_dialog_inherits_light_colors_and_preserves_both_styles_on_close`、`canvas_mode_switch_preserves_range_control_positions`。既存の削除確認・Esc/Spaceの検査は継続し、削除対象の新しい文言に追従。
- 新規スナップショット: `loop_anim_confirm_reset_dark` / `loop_anim_confirm_reset_light` / `loop_anim_export_settings_light`。既存 `loop_anim_canvas_mode_flow_range_dark` は説明文と配置が変わる。Effectの流れ/波紋、`loop_anim_mask_progress_pending_notice_dark` は今回不変の見込み (pending fixtureはRangeではない)。絵の矩形は変えていない。残した5〜7用の画像は未追加。
- 実装担当はcargo/ビルド/製品起動/git書き込み/他エージェント呼び出しを行わない。依頼者がテストとPNG生成・比較を行う。


### 12-19 続きその3 (HEAD a90afe0b1)

前節の残件5〜7を実装した。この節が固定行・確認の旧記述より優先する。

- 選択は既存の `Option<u32>` (効果/動かさない範囲) を維持し、許可された代案としてカメラは選択せず開閉する。`camera_settings_open` は開閉だけのUI状態で、選択の番兵ではない。名前のボタンを「カメラの設定を開く/閉じる」と明示し、開閉しても画像の入力対象を変えない旨を表示。追加時は枠を開く。選択型全体の置換を避け、既存のマスク・履歴・入力の所有境界を維持する。
- 固定行も効果と同じ空ラベルのチェック (accesskit名は「〜を使用」)、枠付きの名前ボタン、削除ボタン。無いときは追加ボタン。チェックは `LoopAnimDoc::freeze_enabled` / `camera_enabled` (既定true) のみ変え、内容は保持。draft/recipe/自動保存の文書に入る。未出荷なので移行なし。SlowZoomの適用はカメラを有効に戻す。
- 無効な固定範囲は変位計算で0として扱うが、編集overlayの元の値とtextureは保持。カメラ無効は固定crop、出力寸法のzoom計算も1にする。編集overlayは選択中なら従来の効果同様に無効でも表示。
- 削除はその場で文書に反映し既存adopt/履歴に乗る。選択中の固定範囲を消すと効果と同じ末尾選択へ移す。set_canvas_targetとretire_removed_mask_targetによる筆/多角形の後始末を維持。`ConfirmClearFixed`、`FixedTarget`、`fixed_setting_has_content`、Ask/Clear/CancelClearFixedのactionと、poll/close/自動保存/VRAM等の腕を撤去。削除確認を前提にしたテストは直接削除・実際のUndo・有効状態保持の検査へ置き換え、カメラの制約/保存/履歴のテストは継続する。
- 効果と固定範囲の設定を `Frame::group` で、名前の見出しからマスク道具まで囲む。長い名前は1行にtruncateし、名前が種類と違うときは「種類: …」。通常のテーマ色のみを使用。モードによる説明の高さは維持する。
- `canvas_views(ctx,bounds,landscape)` がsplit後の各枠からBody文字の高さ+6pxを取り、同じ画像矩形を編集入力・描画のみ・pending・確認背景に渡す。見出しは画像の上の外側、Body/通常文字色で描画のみ。既存の座標/heading検査を新しい矩形と「見出しでは入力しない」条件に更新。
- 先行の8件: Light検査はdraw closureで開いている各frameだけテーマを適用し、その直後に両Styleとpreferenceを記録。閉じた後は適用せず比較するので検査が変更を覆い隠さない。削除確認の4件は旧仕様として置換。resetのGPU harnessはmask_progress同様、callbackと同じdeviceのPREDICTABLE rendererを登録。header closeのテストはresetでは中央小窓の×、通常段では上の帯の×を検査する。
- 書き出し2画像のカーソル差とRange説明の変化は利用者が目視して受け入れ済み。dark_visualsとアプリDarkは同じapp_visualsを使っており、今回の調査ではカーソル差の原因までは確定していない。
- 追加回帰: `fixed_rows_add_toggle_preserve_delete_and_named_group` (draft roundtripを含む)、`fixed_delete_is_immediate_and_undo_restores_configuration`、`disabled_fixed_mask_and_camera_match_absent_in_preview_and_export`。heading回帰を `two_view_headings_above_images_ignore_click_and_preserve_work_coordinates` へ更新。
- 新規画像: `loop_anim_settings_effect_dark` / `loop_anim_settings_freeze_dark` / `loop_anim_settings_camera_dark` / `loop_anim_settings_add_fixed_dark`。既存のcanvas-mode3枚、Stage Dパネル群/メニュー、mask_progress、confirm_resetは新しい行/枠/見出しで変更見込み。export dialog単独3枚は今回の製品差分による変化は見込まない。画像生成・比較・Rustのコンパイル/テストは依頼者に委ねる。


### 12-19 続きその4 (HEAD d8e2da408)

- `LoopAnimDoc::active_camera()` / `active_freeze()` を有無かつ有効の判定の正本にする。UI履歴境界・パネル・footer・render・出力寸法/書き出しで同じカメラ判定を使う。無効中の縦横比はstate.aspectの独立値で、カメラのaspect/poseを書き換えない。有効に戻せばカメラのaspectを採用。固定範囲のGPU情報が残っていても文書から削除済みなら変位を止めない。
- Enterは確認の持ち主がボタン描画前に全Key event (修飾/リピート/押下/解放によらず) を除く。ボタンは通常の有効な見た目を維持。ResetとChooseDraftは同じ確認定義と描画/ホイール残量破棄経路へ。×は右端、文は閉じる画面と元に戻す方法を明記。
- 見出しは1行/Body/通常文字色、帯でclipしtruncateする。点を置く効果のみ「編集: 流れ/揺れの線を置く」「編集: 波紋の中心を置く」「編集: 動かす範囲を描く」。それ以外と固定範囲は「編集」を選択。見出しの高さはモードによらない。
- Effect中のマスクの道具・塗る/消す・編集対象の行は選択中の塗りを出さず、押下でRangeへ。行高は維持。「マスクの種類」「混ぜ方」「縦横比」の見える見出しを追加。全体の制限は範囲操作ボタン直下のmask_controls先頭へ移し、モードで隠さない。Fullの削除範囲は描けることも明記。重複する線入力案内を削除し、効果操作ボタンは全て名前欄のすぐ下へ。
- カメラは空のチェック+「カメラ」の文字+非選択型の小さい開閉ボタン+削除。設定枠は選んだ設定の下に移す。無いときはsync_camera_uiで閉じる。選び直し/開く際だけ見出しへスクロールし、footer上端に区切り線を引く。ModalLayoutの高さ計算は維持。固定範囲の名前と削除は効果の行と同じ幅/位置。カメラzoomは小数3桁。
- overlay_metrics.xにpixels_per_pointを渡す。縁は論理約2px (外側0.5px平滑化) とし、200%で物理幅が2倍になる。FRAME_BYTESは1424、他のFrameの既存offsetは不変、出力のoverlay無効も不変。
- 書き出しの初期高さは620 (最大サイズで制限)。新規snapshotは `loop_anim_editing_flow_effect_dark` / `loop_anim_editing_flow_range_dark`。effect設定画像は固定行が両方存在し、add_fixed画像は両方ない状態へ分離。既存の設定群・mode群・Stage D群・確認群・書き出し群は今回の配置/文/高さの変更で更新見込み。画像は依頼者が生成/比較する。
- 検査は無効カメラの保存/独立aspect/再有効化、削除済みfreeze+古いGPU資源、修飾Enter/リピート、非選択の道具からRange、カメラ数値の可視性確認を追加/更新する。cargo・製品起動・git書き込み・他エージェント呼び出しは実施しない。
- 次版候補に残すもの: 他画面と共通のselectable_valueの見た目、ループ画面内のマスク配色切替、波紋の中心数の案内。

### 12-19 続きその5: 関連8件と幅の修正

- HEADはd8e2da408のまま、前回の実装・依頼者のfmtと画像更新が作業ツリーにある状態から続行。依頼者が更新したPNGは触らない。
- 無効カメラの単独footerテストだけがBackgroundで描かれており、own_popupのForeground popupと異なるOrderを親子にしようとしていた。製品と既存fixture同様、Foregroundのmodal_layerでfooterを描く。異なるOrderを強引につなぐ製品側の回避処理は追加しない。
- 行の名前幅を「全幅−128、最小48」と見積もると、実際のチェック・削除・↑↓の寸法と間隔を確保できず、ScrollAreaのcontent幅も広がっていた。共通settings_rowでチェックを置き、右から実際の↓・↑・削除を置いて、残りだけを名前に渡す。固定範囲は↑↓が無い分、名前を広げ、削除は行の右端に置く。設定の両Frameは内側の利用可能幅をmin_widthにして欄幅いっぱいにそろえる。
- zoomのfixed_decimals(3)は表示専用でなく、egui Slider::add_contentsのAlways clamp→set_value→SliderCore::roundedでもmax_decimalsに従い丸めていた。未操作の描画が1.1111112を1.111へ書き戻し、文書の履歴にも影響していた。custom_formatterによる表示のみ3桁へ変更し、保存値・編集精度は保つ。共通sliderの仕様は変えない。
- 処理中も編集の見出しは現在のモード入りのまま維持する。入力停止は既存の無効化した欄と処理状態表示で示す。mask_progressの2枚検査を選択中の効果/モードに対応する見出しへ直し、縦横比の問い合わせはComboBox役割に限定する。
- 追加回帰: settings_rows_and_both_groups_fit_the_same_column (326px欄の行部品と両Frame)、camera_display_decimals_do_not_mutate_an_untouched_pose (未操作8frameで値とchangedを検査)。既存のscrollbarの重なり検査、実Undoによる文書一致、処理中/受付frameの2枚とpopup/Esc検査も継続する。
- 新規画像は追加しない。settings群・editing_flow群と、同じパネルを使うmode/Stage D/確認群は幅・折返し・カメラ枠幅の変更を見込む。pending_noticeは修正した検査の実行後に生成/比較する。実装担当はcargo・製品起動・git書き込み・他エージェント呼び出しを行わない。


### 12-19 続きその6 (HEAD e03cc4eac)

- スクロール要求は `LoopAnimUiState::pending_settings_scroll: Option<SettingsScrollTarget>` が単独所有する (Selection/Camera)。本番のctx.dataによる要求と前回選択比較を撤去。行の名前/押し直し/追加/カメラを開く時だけ発行。Undo/Redo/削除では発行しない。履歴境界は保留を捨てる。通常本文では行処理後にtakeし、描く見出しが無くても消す。確認/処理中の無効な本文描画では消費せず保持する (既存のclone表示も同じ)。セッション終了とともに状態ごと破棄する。
- settings_headingはclip内に全体が見えていれば何もしない。見えていない時だけscroll_to_me(None)で必要量を移動。広い画面のプリセット等を上へ押し出さない。テスト専用のctx.dataは要求回数/移動必要性の観測だけに用いる。
- zoomのcustom_parserは表示文字列と同じ入力を元のf32の値へ戻し、差分はto_bitsで判定する。押してEnter/別の場所へ移動の両方で保存精度を維持。
- 縁のサンプル間隔もlogical 1px (=physical pixels_per_point px)へ。傾き・距離の単位をlogical pxへ統一。補間された急な境界で中心差分だけが傾きを過小評価する位置を一方向差分でも評価し、強い線の幅を保つ。OffscreenGpuのrender_scaledでScreenDescriptor.pixels_per_pointを1/2へ実際に変え、硬い境界とぼかし8pxの双方の物理幅を比較する。
- 塗る/消すのクリックとLaPaintAdd/Eraseはset_mask_paintへ。Range内の進行中ストロークは従来どおり保持し、捕捉済みの筆の操作はreleaseまで変えない。mask.rsの道具/対象変更でset_targetを重ねて呼ばない。
- 見出しは実際の編集対象から決める。Full元範囲は「全体に効いています (塗るには「手動」)」、手動は「動かす範囲を描く」、削除対象は「動かす範囲から除く」、固定範囲は「動かさない範囲を描く」。無効なら末尾に「 (無効)」。点入力のEffect案内は維持し、いずれも高さ不変の1行truncate。
- 固定の枠に「流れや揺れなどの変形を止めます。色・光・粒子は止まりません。」を追加。WGSLのmovingは変形/flowにのみ掛かり、color_light/particle_overには掛からないことを照合した。
- confirmation_dialogはEnterのegui event除去に加えclaim_local_keyでnative側も取る。row残幅はmax(0.)。無効の固定範囲が残る場合のPreview比較も既存の削除済み/Export比較へ追加する。
- 追加回帰: settings_scroll_is_owned_consumed_once_and_only_moves_when_hidden、disabled_panel_retains_pending_settings_scroll_until_enabled_draw、camera_zoom_focus_round_trips_preserve_bits_and_report_no_change、mask_edge_logical_width_scales_for_sharp_and_feathered_masks、effect_mode_erase_key_routes_canvas_to_mask_without_adding_points、edit_headings_follow_target_and_disabled_state。既存のcaptured_brush_mode_until_releaseも継続。
- 画像は広い画面の初期スクロール位置、Range/Full/無効/固定範囲の見出し、固定範囲の説明、200%の縁で変更見込み。新規snapshot名は増やさず、既存settings/編集2枚/mode/Stage D/確認/pending画像を依頼者が生成・比較する。実装担当はcargo/製品起動/git書き込み/他エージェント呼び出しを行わない。
- 次版候補: 名前欄の見出し、揺れの選択欄の見出し、footer「位置」の並び、Light書き出し入力欄の枠。


### 12-19 続きその7 (HEAD 896f58c5c)

- 拡大率のparserから表示一致時の特別扱いを撤去。vendor/egui/src/widgets/value_format.rsのNumericFormatはupdate_while_editing=trueが既定。drag_value.rs:533〜557のlost_focus再解析は!update_while_editingのときだけで、580〜608の編集時もresponse.changed()のときだけ解析する。従ってfocus往復用に編集開始値を別途保存する必要は無い。通常の有限数parserで実際に変更した文字を解釈し、zoom変更は引き続きto_bitsで判定。前回のparserは毎frameの1.2001を丸めた「1.200」と入力が一致すると変更を隠していた。
- 当初はマスクの種類/編集対象/有効状態に応じた見出しを提案したが、以下「続きその8」の統括判断で撤回。見出しの最終仕様はその8に従う。拡大率とP3の修正は維持する。
- 入力をmask.rsのeffective_target/道具欄とmask_edit/input.rsのmask_source_press/has_target分岐に照合した。手動/追加/削除の面があれば道具、それ以外のColorRange/Segmentationはsourceの取得/選択へ進むため、上の優先順と一致する。線形/円形は未初期化時に作成操作もあるが、筆で描くと断定せず中立の「設定」とする。
- confirmation_dialogのnative Enter取得もplain_only=falseにし、egui側と同じく修飾によらず受け取る。WGSLは常に中心差分以上となる片側差分のみへ整理し、見た目は変えない。includeされたtwo_view_input_tests.rsの末尾の複文を通常の書式へ。
- 追加回帰: camera_zoom_deleting_last_digit_applies_real_edit_and_restores_export_candidate (1.2001→別frameでBackspace→1.200、Enter/別の場所で確定、f32 bitsと1280候補)、edit_headings_share_mask_rules_for_effect_and_freeze (手動/Full/反転Full/除く面を持つFull/削除/カラー/追加/領域/輝度/線形、両選択対象と有効/無効)、confirmation_claims_modified_native_enter_only_for_its_viewport (Windowsの合成native edge、Ctrl/Shift/Alt/複合、repeat、main/numpad、他viewportと他キーを保持)。既存のフォーカス往復/未操作精度の検査は残す。
- 新規snapshotは追加しない。Full・固定範囲・カラー・領域・その他自動マスクの見出しが写る編集/確認/pending画像は変更見込み。縁の見た目は不変の見込み。実装担当はcargo/製品起動/git書き込み/他エージェント呼び出しを実施しない。


### 12-19 続きその8: 見出しは操作だけ (統括の判断、2026-12-19)

状態の組み合わせを減らすため、見出しは操作だけにした。マスクの状態を見出しで言い当てる以前の規則 (§その6/その7など) を、この判断で置き換える。

- Flow/SwayのEffect: 「編集: 流れの線を置く」。揺れも同じ文言に統一する。
- RippleのEffect: 「編集: 中心を置く」。
- それ以外 (Range、点を置かない効果、固定範囲、編集対象なし): 「編集: 範囲を編集」。
- `editing_heading()` は選択中の効果と既存CanvasModeだけを見て上の3つの静的文字列を返す。AnimMask・effective_target・反転・追加/削除・有効かどうかは調べず、「 (無効)」も付けない。高さ不変の1行truncateは維持。「全体」の描画制限の案内はマスクの種類の欄のそばの既存案内だけにする。
- `edit_headings_share_mask_rules_for_effect_and_freeze` は `editing_heading_uses_only_canvas_operation` と `range_heading_ignores_mask_kind_target_and_enabled_state` に置換。全効果のEffect/Rangeと無効状態、固定範囲の有無、範囲操作中の手動/全体/反転/除く範囲/カラー/領域/輝度/線形と各編集対象で見出しが状態を示さないことを確かめる。
- 続きその7の拡大率の通常parser・ビット比較・文字削除/フォーカス往復の回帰、修飾native Enter取得とテスト、片側差分のみのWGSL、includeテストの書式整理はそのまま維持する。
- 新規snapshot名は追加しない。編集中のRange・波紋Effect、確認背景とpendingの見出しに変更を見込む。依頼者が生成/比較する。cargo・製品起動・git書き込み・他エージェント呼び出しは実装担当では行わない。


### 12-19 続きその9: 線の見出し・空の案内・カメラの数値確定

- Flow/Sway の Effect の見出しを「編集: 線を置く」に統一する。揺れは根元の線を置くため、「流れの線」とは呼ばない。見出しはこれと「編集: 中心を置く」「編集: 範囲を編集」の3種類を維持する。
- 効果も固定範囲も無いときだけ、一覧の下に「まず「効果を追加」か「動かさない範囲を追加」で、動かすものを決めます。」を弱い文字で表示する。1行に切り詰め、全文はホバーで読める。追加後は消える。カメラだけが有る場合も画像上の編集対象は無いので表示する。
- 拡大率だけでなく位置 X/Y も camera_frame_controls の next.constrained(size, aspect) を通り、入力途中の値で他の座標まで詰めていた。始まり/途中の3数値欄すべてを update_while_editing(false) にする。文字の編集中は構成を変えず、Enter/フォーカス離脱で一度だけ制約と履歴を適用する。Slider の溝のドラッグは引き続き即時反映する。
- vendor/egui/src/widgets/drag_value.rs:533〜557 は false のときに離脱時の文字を再解析し、580〜608 も離脱時だけ適用する。そのため表示3桁の文字列と同じなら保持中の値を返す parser を付ける。編集中は値が変わらないので、この値は編集開始時の値のまま。1.2001→1.200 の打ち直しも最後に一度だけ解析される。変更の判定は to_bits。独自の編集状態は足さない。
- PanelSlider に既存の egui オプションの転送を追加し、既定は true のまま。この3欄だけが例外で、共有部品の他の数値欄の即時反映は変えない。coding-conventions.md の一般の即時反映規則に対し、相互に制約されるカメラの値は本依頼の確定時反映を優先する。
- 追加回帰: empty_edit_target_hint_disappears_after_adding_effect_or_freeze (実際の追加ボタンとメニュー)、camera_numeric_text_commits_once_without_intermediate_position_clamping (両方の枠の拡大率/位置 X/Y を別frameで1文字ずつ入力、途中の文書とrevisionが不変、確定1回と実際のUndo1回)。camera_zoom_deleting_last_digit_applies_real_edit_and_restores_export_candidate は途中不変/確定後1.2のbits/1280候補を検査する形へ更新。フォーカス往復の精度回帰は維持する。
- include の two_view_input_tests.rs は standalone rustfmt で書式をそろえる。新規snapshot名は足さず、既存の線を置く編集中の画像、空の状態の画像、カメラ数値欄が写る画像を更新対象とする。テスト/画像生成は依頼者が担当する。


### 12-19 続きその10: カメラの数値はmasterと同じ入力ごとの反映へ (統括の判断、2026-12-19)

- 続きその9で採用したカメラの数値欄の確定時反映を取りやめ、masterと同じ入力ごとの反映に戻す。確定の時点を変えると、閉じる・桁の打ち直しなどの新しい組み合わせが出たため、masterの形に戻した。続きその9のカメラ数値の確定待ち/表示一致parser/専用テストを、この判断で撤回する。新しい持ち越し状態やvendorの変更は足さない。
- 拡大率はその7の通常の有限数parserとto_bitsの変更判定、表示3桁に戻す。位置 X/Y は既存のknobに戻す。PanelSliderのupdate_while_editing転送は利用箇所が無くなるため削除。egui既定のtrueでは変更した文字だけを解析し、フォーカス離脱で表示の丸めを再適用しない (drag_value.rs:533〜557、580〜608)。未編集の精度は保持し、1.2003の表示「1.200」を打ち直した場合は通常の解析で1.2になる。
- 入力ごとの位置の詰め直しと文字ごとの履歴は従来の動作として残す。入力途中の位置を保つ改善はバックログ候補とし、今回は直さない。マニュアルのEnter/フォーカス離脱で反映する説明も撤去する。
- camera_zoom_retyping_displayed_precision_applies_real_edit を追加し、1.2001/1.2003から「1.200」への打ち直しをbitsで検査する。camera_zoom_focus_round_trips_preserve_bits_and_report_no_change (位置X/Yも含む)、camera_zoom_deleting_last_digit_applies_real_edit_and_restores_export_candidateは維持し、後者は入力ごとの反映を検査する形へ戻す。camera_numeric_text_commits_once_without_intermediate_position_clampingは仕様が成り立たなくなるため削除する。
- 空の案内は「まず効果か、動かさない範囲を追加します。」に短縮し、切り詰めず折り返す。追加によって消える既存テストは、実際の右の欄に近い幅310/326で検査する。
- 続きその8の過去の記録は「流れの線を置く」に復元する。「線を置く」への統一の記録は続きその9に残す。見出しの製品上の最終形はその9から変えない。cargo/製品起動/git書き込み/他エージェント呼び出しは実装担当では行わない。


### 利用者の確認後の追補 (2026-12-19)

- 設定の表示だけを排他にする。camera_settings_open=trueではカメラの枠だけ、falseではselected_layerの効果または固定範囲の枠だけを描く。カメラの行もsettings_rowの名前のボタンにそろえ、押し直してもカメラを表示する。行の選択や追加ではカメラ表示をやめる。削除/履歴などでカメラが無くなった場合は既存sync_camera_uiで閉じる。カメラの表示自体は構成の履歴には入れない。
- selected_layerとCanvasModeは変更しない。カメラの表示中でも絵の入力は最後の編集対象に効き、絵の見出しもその実際の操作を示す。カメラを表示したことを理由に範囲モードへ変えると入力と状態の組み合わせを増やすため、その方式は使わない。見出しへの一回のスクロール要求は既存の経路を使う。
- 補正パネルの表示色の行をdraw_mask_color_preset_controlsへ抽出し、ループのマスク種類の前にも置く。Appのlocal_adjust_mask_color_presetを可変参照で渡し、変更後の配色を同じ描画のEdit callbackへ渡す。文書/自動保存/LoopAnimUiStateには色を持たせない。確認/処理中は既存の無効UIの経路で同じ行を描く。
- 新規の表示/履歴/色の検査: camera_and_selected_settings_are_exclusive_and_share_app_palette、settings_remain_exclusive_after_camera_delete_undo_redo、shared_app_palette_reaches_next_edit_callback。新規snapshot: loop_anim_followup_camera_with_effect_dark、loop_anim_followup_mask_colors_dark。既存settings/mode/編集中/確認/pendingなど右の欄が写る画像は変更見込み。
- 最初のクリックは未特定。canvas_inputのPress捕捉→eguiのclick判定を伴うRelease→handle_canvas_inputで追加、という経路には、一点目だけ捨てる処理は見つからない。two_view_first_click_after_effect_button_and_after_line_confirmationを実際の二枚描画のharnessに追加し、Flow/Swayのモードボタン直後・線確定後・Rippleで、Press/Releaseを別frameにして検査する。修正前に落ちることをソースから説明できる段階ではなく、症状への特別扱いは入れない。入力中の点が0か1か、線ごとに起きるかの観察を依頼している。
- 流れの境界の診断: render.wgslのdirection=field*distance*short/work、sample_source(p-delta-direction*(f-.5))は画像外を端のtexel centerへclampする。右向きの場でf<.5の参照は右端の画素を伸ばす。帯の開始はx=1-half_pixel-direction.x*(.5-f)。distance=.080、正方形、単位場、他の変形なしでは端から最大4%+半texel (512pxなら約95.9%の位置) までで、写真の約90%とは一致しない。横方向に参照座標が端へ達する条件なので縦に近い帯になるが、まだらのetaは場所で変わるため常に直線とは限らない。
- noise2(p*8)のセル幅12.5%はタイルの貼り合わせではなく、smoothstep補間された連続ノイズ。流れの場は線へのGaussian重み、遠方の最近傍への切替、5tap平滑化と線形サンプル。複数の線があれば方向の切替も候補だが、一方向の線だけなら定数場でそれは起こらない。
- flow_patchy_edge_boundary_review_pngs_when_requestedは実際のbuild_flow_fieldとGPUを使い、距離.080/まだら/上半分のマスク/右向きの一本線を描く。LOOP_ANIM_REVIEW_PNG_DIRがあるときだけflow_patchy_edge_phase_0〜5.pngと同名_columns.csvを出す。位相は順に0/.125/.25/.375/.5/.75。海の各列の平均横差と、近傍4列との差の最大値/位置を出力し、画像由来の縞と余分な列の跳ねを比較できるようにする。未実行なので、写真と同じ境界が再現したとは扱わない。
- 境界の製品修正は保留。ミラーは伸ばしを消すが模様を折り返し、端で流れを弱める方式は伸ばしを抑えるが境目との速度差を作る。どちらも写真の原因が確定していない段階では採用しない。診断PNG/数値を依頼者が確認してから選ぶ。cargo/製品起動/git書き込み/別エージェントは実装担当では実行しない。


### 追補その2/その3: 診断の分解と線のドラッグ (2026-12-19)

- x=448の境界は依頼者が診断PNG/CSVで確認した (位相.25、列差23.4、他の列は最大約11)。一様な場なので、その診断の場は原因から除ける。hash4の隣接角が丸めで違うという仮説には反論があり、原因は未確定。hash/noiseの製品の式は変更しない。
- pipeline_with_sourceを切り出し、診断テストだけ別のWGSL文字列で描く。製品は従来と同じSHADERを渡す。phase=.25でeta/weight/total/f1,w1,f2,w2/二つの参照座標/最終色を出す。PNGとCSVはUNORM8 (値は0〜255、正規化値は255で割る)。CSVはy=64..249の各画素で、x=448の前後の値を比較する。座標はUNORM8なので画像外はクリップされるが、448付近は有効範囲にある。
- LOOP_ANIM_REVIEW_PNG_DIRに、従来のflow_patchy_edge_phase_0〜5.pngと_columns.csvに加え、flow_{patchy_mask,smooth_mask,patchy_full}_stage_{eta,weight,total,phase_weights,sample_1,sample_2,color}.{png,csv}、flow_stage_layout.txtを出す。smoothは診断シェーダのetaを0 (FlowBlend::Smooth相当)、fullは唯一の層のweightを1に置き換える。ほかの式/テクスチャ/位相は共通。生成と比較は依頼者のGPUで行う。
- 見分け方: etaの跳ねがsmoothで消えるなら位相オフセット側、weight/totalの跳ねがfullで消えるならマスク側。f1だけの0/1の折り返しは正常で、そのときw1が0になるかも見る。eta/weightが連続でも参照位置で飛ぶならdirection/delta、最終色だけならサンプリング/合成側を調べる。source/field/mask/work/composedは512角、cropは全面、層は1枚。448にテクスチャ端はない。snapshotのboundsは64角だがFlowの該当合成はboundsを読まない。測定前に境界の製品修正や成功基準のassertは入れない。
- 曲がった線の場は別件として修正。上端寄りのL字の線で、旧1e-6閾値から最近傍の向きに切り替える式は、同じfloat32式のNumPy補助計算で平滑化後の最大隣接差0.2828427。最小距離を引いてGaussianを正規化すると0.0380319。これはRustの実測ではない。最小距離を引く因子は分子/分母で相殺し、非空の線では最大重みが1になるので閾値分岐が不要になる。空の線は従来同様ゼロの場。curved_flow_field_has_no_far_nearest_tangent_jumpで実際のRust結果と最大差<0.08を検査する (旧式と新式の補助値の間で、新式に約2倍の余裕)。このL字の場の問題を、一本線のPNGの原因とは扱わない。
- 線の点が消える原因: canvas_inputはeguiのclick_countを解放時に渡すが、距離がmax_click_distを超えるとクリックでなくなり、handle_canvas_inputのclicked条件に入らなかった。Captureに押した位置を保持し、非クリックの解放でFlow/Swayだけ始点/終点を順に追加する。途中のMoveは追加しない。各点で画像内とMAX_PATH_POINTSを検査する。画像の余白内で始まる線入力も捕捉するが、編集領域外 (右欄やプレビュー) の押下は捕捉しない。
- クリックは従来どおり解放位置に1点、ダブルクリックは確定のまま。波紋は空所のクリックで中心追加/既存の中心をドラッグする従来動作を維持する。入力中の線の点はstate.pathなので、2回のクリックと同じく構成の履歴には入らず、確定時に構成を変更する。PointerScopeはEffectでもtool/targetを比較して変更時に取り消す。実害は確認しておらず、今回はこの寿命規則を変えない。
- two_view_line_drags_add_only_valid_endpoints_with_capacity_limitを追加。実際の二枚描画と入力経路で、閾値+2px/長いドラッグ/途中の点なし/片側が画像外/上限/クリック/ダブルクリックと、構成とrevision不変を確かめる。旧式は非クリックの解放でpathが0のままなので、このテストの2点の検査に失敗する。既存の最初のクリックのテストも維持する。
- settings_rows_and_both_groups_fit_the_same_columnは、カメラ表示中に効果の名前もあることを仮定していた。製品の排他表示が正しいため、効果を表示して幅を測った後にカメラを選び直し、カメラの幅と同じ欄に収まることを比較する形へ修正した。

### 追補その4: ノイズの格子点は整数hash (2026-12-19)

- 依頼者のGPU実測でnoise2由来のetaがx=448で最大184/255跳ね、eta=0で消え、weight/totalと全面マスクでは変わらなかったため、ノイズの格子点の作り方を修正する。特定のコンパイラの式変形そのものは未確認だが、浮動小数のdot/sin/fractの丸めに依存しない形を選ぶ。
- noise2は整数のセル座標とu32化したseedを既存cell_randomで混ぜ、noise4も整数の4次元セル座標をhash_u32で混ぜる。同じ角は両側から整数で同じ入力になり、上位24bitをf32へ変えるまで浮動小数の演算をしない。hash4は削除し、fbm2/fbmもこの変更を引き継ぐ。
- 既存flow_patchy_edge_boundary_review_pngs_when_requested内で、環境変数が無くてもseed=0/17/1023のetaを描き、マスク内の横/縦の隣接差を各16以下とする (修正前184、連続部分最大6に余裕)。画像とCSVは従来同様LOOP_ANIM_REVIEW_PNG_DIRがあるときだけ出力する。流れ(まだら)/ラインボイル/揺らぎの描画は変わるが、揺れ/粒子単独の式は今回変えない。


### 追補その5: 線の入力の所有と表示の整合 (2026-12-19)

- LineInputをUIの一つの状態として、Idle/AfterDrag/Pressed (押下時の画像座標、余白ならNone、次のdouble-click抑止) にまとめる。線の始点を解放時に再変換しない。ホイールズームや中ボタンパンを挟んでも始点を保持し、終点だけ解放時の変換を使う。中ボタンのビュー操作は主ボタンの解放を飲み込まない。確定/取消/対象変更/履歴の文脈変更でこの状態を消す。
- Captureは画面の点単位でmax_click_distを一度でも超えたかを保持し、距離超過だけをドラッグとする。時間だけ超えた長押しは1点、閾値を超えて戻った場合は2点。ドラッグの後の最初のクリックはeguiのcount=2でも点追加にし、ドラッグ前のクリックと線確定をつなげない。
- 通常の効果追加とプリセットが新しい層を選ぶ場合はshow_selected_settingsを共用し、カメラ設定の表示をやめる。SlowZoomなど選択を変えないものは現在の表示を保つ。
- 旧sin/dotのCPUノイズモデルと模様の検査を撤去し、Rustのseed折畳みの検査は残す。GPUのeta検査で各seedの列内の最大変動幅>64/255、seed間の平均絶対差>8/255を追加する。一定値/seed無視を検出するための余裕のある下限で、隣接差<=16の連続性検査と併用する。fbm2の11.7は、整数化後と同じ11と書く。
- 配色部品はMaskColorControlsLayoutの引数で選ぶ。Adjustmentは従来の「表示:」+右寄せ+逆順挿入、LoopAnimationは「マスクの色」+左寄せ+順順挿入。ボタンの色/枠/hoverと選択の中身は一つのまま。補正パネルは同じUI階層と同じ順序・寸法・ラベルで描き、見た目を変えない。ループの色の行が写るsnapshotだけを更新対象とする。
- 回帰: line_press_survives_view_changes_and_classifies_duration_and_motion (長押し/閾値を超えて戻る/ズーム/余白からズーム/中ボタンパン/Aクリック→ドラッグ→Aクリック)、layer_preset_switches_from_camera_to_new_layer_settings、mask_color_controls_layout_keeps_loop_buttons_near_the_label。GPU検査は既存flow_patchy_edge_boundary_review_pngs_when_requested内で常時実行する。実装担当はcargo/製品起動/git書き込み/他エージェントの呼び出しをしない。


### 追補その6: ライトの配色とセル乱数の成分分離 (2026-12-19)

- マスク色の共通部品はLoopAnimationかつライトのときだけ、不透明なbase色、テーマの文字色の数字/枠を使う。選択中は枠を2px、未選択は1pxにする。黄色も白文字にせず、WCAG比3:1以上を標準/強い文字設定と全3色の選択/未選択で検査する。Adjustmentとダークの分岐は白文字/既存alpha/既存の枠のまま。loop_anim_followup_mask_colors_lightを追加し、画像は依頼者が生成する。
- cell_randomはx→y→seed→streamの各段でhash_u32をかけてから次の成分を混ぜる。以前のhash(y)^hash(seed)がy==seedの行全体で消える問題を避ける。同じ入力の隣接タイル問い合わせが同じ値になる性質は保つ。flow_boundaryのGPU検査でy==seedの行をseed=0/11/17/1023で描き、行同士と同じ行の別seedの平均差を8/255超として、旧式なら同一になる行の縮退を検出する。CPUの式の写しは足さない。
- 乱数の変更が及ぶのは流れ(まだら)/ラインボイル/きらめき/粒子。noise4の揺らぎは今回のcell_randomを使わない。ほかのGPU検査は現行の乱数から位置/位相を求めるか、不変な合成/seed往復を比較している。粒子の単体合成probeだけは他の粒が重ならないという固定seedの仮定を撤去し、診断シェーダ内で対象cell/indexを一つに限定する。近傍探索とseedごとの模様はほかのGPU検査で引き続き確認する。
- 新規数値検査: loop_light_mask_color_buttons_have_three_to_one_contrast、dark_and_adjustment_mask_color_button_visuals_are_unchanged。cell_randomの検査は既存flow_patchy_edge_boundary_review_pngs_when_requested内で環境変数なしでも実行する。PNG/CSVの出力条件は変更しない。cargo/製品起動/git書き込み/他エージェントは実装担当では行わない。

### 追補その7: 解放の観測はdispatch時に記録 (2026-12-19)

- cross-drag double-clickのテストでrun_steps後のctx.inputを読むと、再passのbegin_passで消えたpointer_eventsを参照しうる。canvas_inputが実際にdispatchする解放のclick_count/dragged/buttonをcfg(test)の要求中だけ記録し、読み取りで記録を終了する。製品の入力判定は変更しない。
- case 5は最後のクリック直前に観測を開始し、描画後のrequest_discardを意図的に挟む。記録された解放がprimary/Some(2)/dragged=falseであることに続けて、path.len()==4と線が未確定であることを検査する。記録をpassごとに消さず、再pass後も入力処理が受け取った事実を検査する。


### 追補その8: 線のクリック列を一つにする (2026-12-19)

- 線の確定はeguiのグローバルなcount=2/3を参照しない。LineInputを直前のクリックの時刻/画面位置のOptionだけにし、Idle/AfterDrag/Pressedとsuppress_doubleを削除する。線が受け取った解放の時刻 (ctx.input.time) と距離をinput_optionsのmax_double_click_delay/max_click_distで比べる。距離超過のない長押しもクリックの1回目にする。ドラッグ/確定/取消/対象変更/履歴境界でクリック列を切り、トリプルクリックの3回目は新しい列の1回目にする。
- 押下時の画像座標はUIのクリック列とは別の寿命なので、既存Captureに移す。dispatchが押下を受理した時点の変換結果を返し、PointerOwnerが解放まで持つ。余白ならNone、ドラッグの終点だけ解放時の変換で解決する。中ボタンパン中も捕捉済みの線の解放は受け、他の入力を新しく開始する経路は従来どおり遮断する。波紋などはeguiのクリック判定を維持する。
- history_ui_boundaryでPointerOwner::cancelも呼び、Undo/Redoと同じframeに残る古い解放をdispatchしない。cancelは捕捉だけを落とし、追加のCancelサンプルは出さない。stroke/parameterは既存のapply_mask_cleanupで確定・片付ける。
- line_press_survives_view_changes_and_classifies_duration_and_motionのcase 5に、さらにAのクリックを足し、A/ドラッグ始点/終点/Aの4点の線1本で確定することを検査する。依頼者が入れた30frame待ちは保持する。two_view_line_drags_add_only_valid_endpoints_with_capacity_limitには通常のcount=3で次の線に1点入る検査を追加。undo_with_same_frame_release_retires_line_and_brush_captureは線/手動ブラシで押下→解放とCtrl+Zを同じframeに送り、構成・path・stroke・解放dispatchの後始末を検査する。handlerの既存検査も解放時刻を渡す形にそろえる。

### 追補その10: Undoと解放のテストの送信順を明示 (2026-12-19)

- 直前の「同じframe」という記載はテストの前提違いだった。egui_kittest 0.38.0のHarness::step (registryのsrc/lib.rs:389付近) はキューのイベント一件ごとにstep_implする。h.event(解放)→key_press_modifiers(Ctrl,Z)は、解放→ModifiersChanged→Z down→Z up→ModifiersChangedを別frameで送り、解放のdispatchはUndoより前。最終状態が正しくても「解放は一切dispatchしない」というassertは成立しない。
- 製品の入力処理は変えない。テストにframe/pass、解放/Undoキーの入力、前後のrevision、実際の解放dispatchを記録する。元のキュー順序の線/筆では解放がUndoより前であること、RawInput.eventsへ直接まとめた線ではUndoと解放が同じframeに入り、古い解放がdispatchされないことを検査する。筆はstroke中のUndoをcanvas_shortcutsの既存ガードが受けないため、解放後Undoの経路を検査する。
- Undo適用をrevisionとキー入力で確認してから、それ以後に古い解放が無いことを検査する。追加の移動とidle frameでもdoc/stroke/path/line_inputが復活しないことを検査する。失敗時の記録にはbrush/batchedを含め、経路と時刻を区別できるようにする。実装担当はcargo/GPUの実行をしていないので、実フレーム番号は依頼者のテスト出力で確認する。

### 追補その11: 線のクリック列の時刻と区切り (2026-12-19)

- 線の解放時刻はフレーム時刻ではなくpointer.button_edges()のEdgeTimeを運び、LineClick同士はEdgeTime::sinceで比較する。両端の入力時刻が分かる場合だけ実間隔を使い、不明な場合はeguiと同じくフレーム時刻へ戻る。Captureは押下のEdgeTimeも保持し、max_click_durationを超える長押しは前のクリックとつなげず、新しい列の1点目とする。
- ホイールズーム、中ボタン/Spaceのパン、スクラブズームを受理したら直前のクリック記録だけを消す。押下中のCapture.line_originは変更せず、始点は押したときの画像座標を保持する。画像外の単独クリックも列を切り、点を加えない。余白から始まるドラッグの有効な端点を加える規則と、波紋の入力は変えない。
- 同じRawInputに実時刻1秒差/0.2秒差の2解放を入れる検査、ズーム/パン後の同じ画面位置、余白の直外から直内、長いOSダブルクリック間隔の中の長押しの検査を追加する。描画の再pass後の入力を読むのではなく、実際の入力経路とpath/確定した線を検査する。
- 線の入力では、1フレームの中に複数の操作 (押す・離す・ショートカットなど) が重なる組み合わせは扱わず、「線を確定」のボタンでも確定できるため、ダブルクリックの判定に残る端の場合は直さない (統括決定、2026-12-19)。

### 線の入力の見せ方 (2026-12-19 夜 利用者確認後)

- 複数の線、ドラッグは2クリック相当、確定時にプレビューへ反映する規則は維持する。未確定の線を派生データへ渡す機構は追加せず、案内で反映時点を伝える。
- line_overlay_styleに見た目を集約する。入力中はedit色alpha255/線幅3pt/点半径3.5pt/最後の点6pt、確定済みはbase色alpha120/線幅1.25pt/点半径2pt。マスクの1/2/3の配色を使い、テーマのextreme_bg_colorとtext_colorで線幅+4/+2ptの二重の縁を描く (点も半径+2/+1pt)。確定済みの縁はgamma_multiply(0.45)で薄くする。線はeguiでGPUコールバックより後に描くので、kittestでも重ね描きが写る経路を使う。
- Flow/Sway共通のline_controlsを「画面で線を置く」と案内の直下に置き、入力中の点/確定本数/確定/案内/消去を一つの枠にまとめ、その後に効果のパラメーターを置く。波紋は変更しない。線を消す処理と履歴は従来どおり。
- MIN_PATH_POINTS以上で確定ボタンをselection.bg_fillとselection.stroke.colorにし、「確定でプレビューに反映します」を通常文字色で表示する。1点は「もう1点置くと確定できます」、0点は案内なし。CanvasModeでは出し分けないので、モードを変えても配置は変わらない。
- 回帰テスト: line_overlay_styles_distinguish_draft_committed_and_last_point、line_controls_precede_effect_parameters_and_show_draft_guidance。新規snapshot: loop_anim_line_draft_flow_dark (未確定3点+確定1本)、loop_anim_lines_committed_flow_dark (確定2本、入力中なし)。GPU資源を持つ既存harnessで編集の画面と右欄を一緒に描く。画像生成/ビルド/テストは依頼者が実施する。
- 既存のloop_anim_canvas_mode_flow_effect_dark/range_dark、loop_anim_editing_flow_effect_dark/range_dark、loop_anim_settings_effect_dark、loop_anim_followup_mask_colors_dark/light、およびFlow/Swayの設定を背面に描く確認/処理中のsnapshotは、枠と本数の追加・並び替えにより更新対象となる。

### 入力中の線をやめる手段 (2026-12-19 夜 追補)

- 点がある間だけ、確定の案内の下に「入力中の線をやめる」を表示する。確定済みを消す「線を消す」は区切り線の下に分け、名前を維持する。cancel_line_draftでpath/LineInput/線入力の左ボタン捕捉を消し、doc/履歴/確定済みの線は変更しない。
- Escの固定キー/IME/popup/実効La*の既存所有規則を維持し、筆の取消の次にFlow/SwayのEffectモードの点列を取り消す。取消後にegui/nativeをclaimし、多角形/図形/モーダルを閉じる操作へ流さない。
- line_draft_cancel_button_and_escape_preserve_committed_lines_and_historyでFlow/Swayのボタン/Escの4経路と履歴不変を検査し、既存line_controls_precede_effect_parameters_and_show_draft_guidanceに0点の非表示とボタン位置を追加する。
- 新規snapshotはloop_anim_line_empty_flow_dark (流れ、未確定0点・確定0本)。既存loop_anim_line_draft_flow_darkには取消ボタンを写し、loop_anim_lines_committed_flow_darkと合わせて3状態にする。画像生成とテスト実行は依頼者が行う。

### 線のドラッグ中の取消 (2026-12-19 夜 追補)

- 点がまだ0でも、EffectモードのFlow/Swayで左ボタンの線入力を捕捉中ならEscが線の取消を所有する。cancel_line_draftはPointerOwner::cancel_button(Primary)も使い、残ったCapture.line_originが解放時に点を再追加する経路を終わらせる。ボタンからも同じ関数を通す。
- 捕捉の破棄はボタンごとに行い、他ボタンの捕捉を消さない。左ボタンでもview_dragの所有中 (Spaceパン/スクラブズーム/AwaitRelease) は線の捕捉とは見なさず残す。余白のline_origin=Noneの線入力も捕捉中として扱う。Cancel/Releaseの追加サンプルは出さない。
- line_escape_retires_drag_capture_before_release_and_preserves_middle_panでFlow/Sway×既存点0/1×中ボタンパンなし/併用を、押下/移動/Esc/解放の別フレームで検査する。確定した線/doc/revision不変、解放後も点なし、中ボタンの継続と単独パン中Escの既存の閉じる挙動を検査する。line_draft_escape_does_not_retire_primary_space_pan_captureでSpaceパンの左ボタン捕捉も保つことを検査する。

### 線の枠の高さを固定 (2026-12-19 夜 追補)

- 点数で行が出入りしないよう、以前の「0点は案内なし・取消ボタンなし」を変更する。案内は常にBodyの1行 (truncate)、0点は弱い「確定済みの線だけを反映します」、1点は通常色「もう1点置くと確定できます」、2点以上は通常色「確定でプレビューに反映します」。取消ボタンも常時描いて0点だけ無効にする。確定ボタンの強調条件は変えない。取消を続けて押しても、下から消去ボタンが移動して来ない。
- 確定本数0では「線を消す」を無効にし、空の削除による履歴追加やRedo消去を防ぐ。既存line_controls_precede_effect_parameters_and_show_draft_guidanceをFlow/Sway×0/1/3点で最初のつまみのY座標が一致する検査へ更新し、disabled_clear_lines_preserves_redo_historyを追加する。3枚のline_* snapshotは案内/無効ボタンの追加と消去ボタンの無効状態の分が更新対象。マニュアルの#keysにも線の取消を追記する。
- Spaceパンのテストの準備だけを修正する。Windowsのkey_held_chordはeguiのkey_downでなく物理キーの保持を使うため、egui::Event::Keyだけではpan_heldがfalseだった。canvas_testsと同じSyntheticKeyCommandのDown/Upとadvance_test_synthetic_inputを使い、実際の保持とedgeを両方渡す。Spaceを何フレーム待つという条件は無い。short_spaceは0.5秒以内の短押し再生用で、パンを受理したときに消える。製品のSpaceパン処理は変えない。

### Spaceパンのfixtureの入力所有者 (2026-12-19 夜 追補)

- 物理保持の補正後もPanにならなかった原因は、clear_fixed_testsのharnessがAppを通さずdraw_sessionを呼び、各passのKeyboardOwnerを登録していなかったこと。canvas_tests::frame_input_with_keymapはModalを登録している。key_held_actionは所有者未登録ならkeymap_owner_blocks_shortcutsで拒否するため、physical_key_down=trueでもpan_held=falseになる。harnessの描画closureの先頭で毎pass Modalを登録する。Appの製品経路はkeyboard_owner_for_passが登録するので変更しない。
- 比較結果: focused_key_state_permitはviewportのfocusから発行され、テストにもSomeの検査を追加する。ViewHoldsは各frameのpointer_inputsでイベントのdispatchより先に一度読む。パンの受理はhandle_canvas_inputより前なので、線が先に押下を奪う分岐ではない。Spaceと押下を同じframeに詰めたり、待ちframeを足したりしても所有者未登録は解消しない。canvas_testsのcancel_allに対し、このharnessはarm_test_synthetic_inputで合成状態全体を初期化している。Spaceパン中のEscが左ボタン捕捉を残すという検査内容と、既存のDown/Up・別frameの操作順は維持する。

### 正式版の表記と生成操作の囲み (2026-12-19 夜 利用者決定)

- 利用者が12-18のβ表記の決定を改め、正式版として出す。タイトル/メニュー/公開文書からβと試験中・今後変更する旨の注意を削除する。案Bのほかの直しは維持する。過去の決定の記録は残して改定を追記し、この文書の冒頭4行目の過去の作業状況も維持する。
- 被写体/領域の生成操作は、スクロール末尾の独立した描画からmask_controls_with_actionsの状態案内の直後へ移す。panel_body_with_paletteのcallbackにMaskUiとMaskJobKindを渡し、生成要求は従来どおりmask_requestで返す。被写体の追加ファイルの有無、stroke中の生成禁止、camera_settings_open時の非表示を保つ。効果の種類によらず共用し、固定範囲にも同じ配置を使う。補正パネルはSubject/Segmentationのmatch内に操作があり、今回のようなパネル末尾への分離は無く変更しない。
- mask_job_actions_stay_inside_selected_settings_groupは効果/固定範囲×Subject/Regionsの4通りで枠内・反転より上の位置・領域のつまみ・生成要求を検査する。新規snapshot/testはloop_anim_subject_mask_actions_inside_settings_dark。既存mask_progressの入力拒否/被写体生成のテスト経路は維持する。
- タイトルの変更対象のsnapshotテスト: stage_d_snapshot_{flicker,sparkle,light_sweep,hue_cycle,particles}_{dark,light_200_percent}、stage_d_snapshot_preset_menu_dark、loop_anim_canvas_mode_flow_effect_dark/flow_range_dark/ripple_effect_dark、loop_anim_confirm_reset_dark/light、loop_anim_editing_flow_effect_dark/range_dark、loop_anim_line_empty_flow_dark、loop_anim_line_draft_flow_dark、loop_anim_lines_committed_flow_dark、mask_progress_snapshot_pending_notice_dark。右クリック項目の文字はpreferences_context_menu_layout_snapshot (preferences_context_menu_layoutのみ。既存open_with画像にはこの項目が写らない) とpreferences_context_menu_layout_narrow_pdf_page_snapshotにも反映する。右欄のみのfixed_rows画像と書き出しダイアログ単体の画像はLOOP_ANIM_TITLEを描かないため、β削除だけでは変更しない。

### 流れの参照位置の制限 (2026-12-19 夜 利用者決定: 案A)

- 現行式 (2026-12-20、利用者決定): perm(q)=moving(q)*mask_at(layer,q)、moving(q)=1-mask_at(freeze,q)*freeze_enabled。各位相の4つの画素中心でperm_kと色col_kを取り、双線形重みb_kでP_i=Σb_k*perm_k、N_i=Σb_k*perm_k*col_kを作る。c_i=N_i/P_i、r_i=clamp(P_i/max(perm(p),1e-6),0,1)、c0=sample_source(p-delta)として、c=Σw_i*(r_i*c_i+(1-r_i)*c0)。w1+w2=1の三角重みは割り直さない。P_i=0ならr_i=0でc0だけになる。シェーダ/CPUは同値のN_i/max(P_i,perm(p),1e-6)+(1-r_i)*c0を使い、0/0を避ける。従来のsumの1e-4閾値は廃止する。変位deltaの合成、送り先の層の重み、複数層の正規化は変更しない。
- 固定範囲や層の範囲外の色を使わないため、縁のすぐ近くでは背景の流れが少し弱まる。この性質は利用者へ説明済み。ぼかしの度合いも許可度に反映する。端の不足した画像を生成したり埋めたりする処理は足さない。
- Previewと書き出しのLoopAnimFrameRendererは同じrender.wgslとDrawResourcesのpipelineを使う。CPUのflow_phasesは空間マスク前の位相と三角重みの参照式として維持し、テスト専用flow_sample_weightsで位相色2つとc0の係数を表し、flow_source_sample/flow_phase_colorで4画素の集計と連続した補完の同じ式を表す。製品側の時間計算は従来どおりtimingに一元化する。
- GPU回帰はflow_never_pulls_frozen_colors_into_moving_background、flow_never_pulls_colors_from_outside_its_layer_mask、flow_uses_unshifted_color_when_both_source_positions_are_forbidden。64角の左半分は赤/右半分は青、流れの場は実際のbuild_flow_fieldで右向きに作る。距離.25/周期1/8位相は参照のずれが整数pxなので、境界の線形補間による混色と引き込みを区別できる。縁から3px以上右は赤<=2/青>=253、左の赤の保持、全画素のPreview/書き出しの一致を検査する。旧式の位相.25のx=35はx=31 (赤) と39 (青) を.5ずつ混ぜるため赤127.5となり失敗する。3番目は層の許可範囲をx=35だけにして、同じ位相の両参照が禁止される条件も検査する。
- CPU回帰flow_sample_permissions_renormalize_or_use_unshifted_fallbackは元の名前を維持し、固定/層の禁止、両方ゼロ、微小な許可度に対する連続したc0補完、一様0.5マスクでの係数不変を検査する。既存の継ぎ目/まだら/曲がった場のしきい値は変えない。flow_boundaryの全面マスク診断は、新しく増えた参照位置の許可も1に置き換え、従来の診断の意味を保つ。画像出力の環境変数の条件は維持する。この差分は流れの参照制限だけとして独立に取り消せる範囲にする。

### 案Aの参照補間と連続性 (2026-12-20)

- 狭いぼかし付き範囲でごく小さい許可度の色を100%にする問題を避け、参照位置/描画位置の許可度の比で無移動の色を補う。許可度が一様ならr_i=1なので、範囲全体を薄くしても位相の流れの強さは変わらない。
- 位相の色だけはsample_sourceの通常の線形補間を使わず、同じhalf_pixel clampと4画素中心を使ってtextureLoadで集計する。許可度0の画素は色の分子に入れない。流れの層1枚・位相1つにつき色4回+マスク8回 (moving/層) の読み取りとなる。二位相では色8回+マスク16回に、従来の描画位置の評価とc0の参照が加わる。Preview/書き出しは共通のWGSLのまま。
- flow_fractional_samples_do_not_pull_frozen_red_at_frames_9_10_11は1280角、左赤/右青、左を固定、ぼかし0、距離.125/周期3秒/2回/Smooth/30fpsの9・10・11フレームを使う。X=675を含め境から3px以上右を赤<=2/青>=253とし、CPU式と照合する。整数への縮小はしない。
- flow_feathered_50px_band_stays_blue_and_changes_continuouslyは1280角、X=615..664の青い帯だけ許可し、実際のevaluate_mask_with_cancelで12pxぼかしを掛け、deriveと同じUNORM丸めでアップロードする。同じ流れの10..13フレームを0.25フレーム刻みで描き、中央X=640/Y=640を赤<=32/青>=223、隣接時刻の各成分差<=12 (255の約4.7%) としCPU式とも照合する。旧式の赤/青の切替はこれらの上限を超える。GPU実行は依頼者が行う。
- 既存4件は維持。flow_four_texel_filter_rejects_forbidden_colors_and_fills_continuouslyで4画素がすべて禁止ならc0、禁止の赤画素の混入排除、許可度0..1の連続性を確認する。flow_uniform_half_permission_preserves_phase_motion_strengthはGPUでmask=.5の結果を(.5*元画像+.5*全体マスクの流れ)と比較する。既存の継ぎ目/まだら/曲がった場の閾値は変更しない。
- 許可度0の画素は位相の色から除かれるが、ぼかし部分には0より大きい許可度があり、c0も通常の線形補間を使うため、マニュアルは「引き込みにくくしています」とする。「1回に流れる移動」は「1周期で移動する距離」に直す。
- 割り切り (2026-12-20、統括の判断): ぼかし0の硬い境が描画の画素の間にあり、書き出しの大きさが作業と違うかカメラで参照位置がずれると、確定線0本 (変位0) でも境の1画素の明るさが流れの層の無効時と変わる (Astra の計算で黒白の境の約128→約191)。「範囲外の色を引き込まない」と「変位0で元の色に一致」が、補間に禁止画素を含む境の画素でだけ両立しにくいため、直さない。既定のぼかし12pxでは続けて変わる。
- v6.5の候補 (統括の案、未検証): 通常の補間色c0と禁止を除いた補間色N/Pを、参照位置のずれの大きさ (画素数) でmin(ずれ,1)の比で混ぜる。ずれ0で元の色に一致し、1画素以上では引き込まず、閾値での急な切り替えもない。
- v6.5の候補 (2026-12-20、利用者の試用から): 流れの向きの場は近い線の接線を幅σ=短辺の6%のガウスで重み付けした平均なので、2本の線の中ほどの狭い帯で向きが切り替わり、手描きの線の細かい曲がりも向きに出る。「1周期で流れる距離」を大きくすると、平行な縞がこの向きの差の分だけ曲がる。主な原因は「まだら」(場所ごとの位相のずれeta、距離に比例して縞が波打つ) で、利用者が「なめらか」で平行に動くと確かめたため、新しい流れの層の既定をFlowBlend::Smoothに変えた (2026-12-20 利用者の提案。未リリースのため移行なし、保存済みの下書き・構成は保存された値のまま)。場の平滑化や向きの統一はv6.5で検討する。
- v6.5の候補 (2026-12-20、利用者の試用から): 書き出しの公開 (MoveFileEx) が外のプログラムの一時的な使用中でos error 32になると、tempfileの後始末も同じ理由で失敗し、`.mvexport-*.part.*` がフォルダに残って一覧に動画として出る。利用者の判断で上書きの失敗そのものは現状仕様 (外のプログラムが原因)、残った一時ファイルの扱い (一覧から外す、次の書き出しで片付ける等) はv6.5で検討する。

### §1.1163 拡大率の文字入力中の中心 (2026-12-23、実装済み・独立レビュー ACCEPT・実機はサブ PC の Claude が確認)

- 文字ごとの即時反映と毎回の制約は維持する。拡大率の数値欄を編集中だけ、始まり/途中の枠のUI idごとに `CameraZoomTextEdit { base_center, last_written: CameraPose }` を保持する。入力前のposeが前回書いたposeと全成分のbitsで一致する間は元の中心から現在の拡大率へ制約し、Undo等で異なれば現在の中心を新しい基準にする。縦横比だけが変わりposeが同じでも、各書き込みには現在の縦横比を使う。
- 数値欄自身のResponseでfocusを判定し、離脱時は一時状態を消す。つまみを引いている間も数値欄はfocusを保つため、ポインターがつまみ側にあるpassの変化は文字入力とみなさない (編集中の数値欄の中のクリックは文字入力の一部)。拡大率の文字入力ではX/Yのknobを描く前に中心を制約し、入力したpassから表示値を文書にそろえる。`last_written` はこの拡大率の文字による書き込み時だけ更新し、同じ描画の後続のX/Y変更を取り込まない。溝と数値の横ドラッグ、位置X/Yのknobは既存の経路を保つ (§1.1221 で変更)。確定待ちに戻す案は即時反映を変えるため採らない。マニュアルには確定待ちの説明が無く、変更しない。
- 実パネルの回帰を追加: `camera_zoom_text_preserves_base_center_per_character_in_both_panel_frames`、`camera_zoom_text_blur_and_history_change_start_a_new_center_base`、`camera_zoom_text_uses_current_aspect_even_when_pose_bits_did_not_change`、`camera_zoom_rail_and_number_drags_keep_incremental_center_clamping`。両方の枠の1.3倍 (上限)/中心(.61,.39)から1.25を1文字ずつ入力し、途中の制約とX/Yのつまみの値、削除/打ち直し、Enterなしの設定切替、離脱、履歴のUndo、縦横比変更、両ドラッグを検査する。既存の1.2003打ち直しの回帰は維持。直す前の動きに戻すと、1文字ずつの入力・縦横比・同じpassのクリックの検査が落ちる (nextest)。
- 1文字ずつの入力では追加の整定frameを挟まず、その入力frameのX/Y表示値と文書を照合する。`camera_zoom_text_does_not_adopt_sibling_writes_as_its_last_written_pose` は、focusを保ったまま拡大率の文字とX/Yのaccessibility SetValueを1つのRawInputで同じ描画へ送り、次の文字入力がX/Y変更後の中心を基準にすることを両方の枠で検査する。宛先にはAccessKitの`locate()`で得るNodeId/TreeIdを使う。

### §1.1221 (1) 位置 X/Y の文字入力 (2026-12-23、v6.6 実装・テスト実行と実機は未確認)

- 原因は、位置のknobを描いた後の`constrained`が値を変え、次のpassで`DragValue::EditState.value`との不一致から入力中の文字を破棄すること。`CameraPose::center_ranges`に中心の範囲を集約し、拡大率の欄を処理した後の`next`から求める。マスクの`mask_pair_knob`を共通の`bounded_knob`に改名し、位置もsetter内で制限する。後段の`next.constrained`は残し、拡大率のドラッグによる制約も維持する。
- getterが制限後の保存値を返すため、egui自身の編集状態だけで入力文字を保持できる。新しい状態・id・一時データは足さず、文字ごとの文書への即時反映と、離脱時の通常表示を維持する。§1.1163の`CameraZoomTextEdit`の処理・コメントは変更しない。
- コード照合: `PanelSlider`とeguiの両コンストラクタは非整数の同じ既定設定を使う。`SliderClamping::Edits`でも書き込みの丸め、0〜1の溝、smart aim、数値の表示桁・ドラッグ速度、矢印キー、AccessKit SetValueは同じ経路を通る。表示時だけのsetter呼び出しは無くなる。範囲外への操作では、制限後の値を同じpassでgetterと溝の描画へ返す。
- テスト追加 (未実行): `camera_position_text_preserves_each_character_and_commits_on_enter_or_blur`、`camera_position_text_accepts_in_range_values_and_backspace_retyping`、`camera_position_text_external_undo_or_aspect_change_replaces_stale_text`、`camera_position_text_rail_and_number_drags_stop_at_center_bounds`。既存の§1.1163 fixtureで両方の枠×X/Yを検査する。先頭2件は修正を外すと入力文字と保存値の照合で落ちる想定 (比較実行は未実施)。既存の§1.1163・mask_pairテストは変更していない。
