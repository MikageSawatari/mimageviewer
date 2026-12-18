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
- 変えない (§2)。推論を受け付けた frame・`MaskJobPending`・書き出しの設定・書き出し中・完了は、今の 1 枚の止めた画面・スピナーのまま。`preview_size_tests.rs` も変わらない。ただし callback の構造体が変わるので、止めた画面 (`exporting.rs:193〜196,444〜473`) は `CanvasView::Preview`・overlay `None` で描く。`with_editing` の overlay の引数を消すなら、書き出しの開始と `edit.poll` の呼び出しも合わせる (第 2 回 P3-2)。
- 子の画面から戻った直後のホイール (第 2 回 P2-2): 子の画面の間は `pointer_inputs` を呼ばないので、`PointerOwner.position` に古い編集の枠の座標が残る。戻った後、移動の event なしでホイールだけ来ると、古い座標でズームや筆の半径の変更が通り得る。キャンバスへ入力を配送しない frame でも、pointer の最後の位置だけは `PointerOwner` に反映する (または戻るときに古い位置を無効にして取り直す)。ふつうの編集の frame の raw event の順の処理は今のまま。

## 8. 再生
- 段 ① の「開いたら再生」のまま。編集の画面は効果を掛けないので、再生中でもマスクを塗れる。再生中は今どおり毎 frame 描き直す。

## 9. 「マスクを編集」「マスクを表示」を無くし、入力の持ち主を 1 つに決める (利用者決定 12-18)
理由: 2 枚並びでは、プレビューがいつも効果だけを、編集の画面がいつもマスク・線・枠を出すので、表示の切り替えは要らない。「マスクを編集」のオン / オフは、点の入力とマスクの入力がぶつかるのを分けるための状態だったが、これを選んでいるものから決めれば、`active` × `show` × 選んだ効果 の組み合わせが消える (CLAUDE.md「状態の組み合わせを減らす」)。今の感想「マスクを追加しようとしてもチェックが入っておらず、編集の始め方が分からない」(§1.7 の B2・B3) も、状態ごと無くなる。

- `MaskUi::active` と `MaskUi::show` (`src/ui_loop_anim/mask.rs:34〜40`) を消す。チェック (`mask.rs:1024〜1025`) も消す。これらは UI の一時状態で、保存はしていない想定 (保存していたら、読むときに読み飛ばす。この機能は未リリースなので移行は要らない)。
- 点を置く効果: 流れ・揺れ・波紋 (`handle_canvas_input` が扱う 3 つ)。それ以外の層と動かさない範囲では、キャンバスの入力はいつもマスクの入力。
- 点を置く効果の層を選んでいるときだけ、入力の切り替え `CanvasMode { Effect, Range }` を使う (`LoopAnimUiState` に 1 つ)。パネルの、選んだ層の欄の先頭に 2 択のボタンで出す: 流れ・揺れは「線を置く | 範囲を編集」、波紋は「中心を置く | 範囲を編集」(「塗る」だと、範囲が全体のままでは塗れないのに塗れると読めるため。第 1 回 P1-2)。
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
- 選ぶものと `CanvasMode` を変えるのは、1 つの遷移の関数 `set_canvas_target(edit, state, layer: Option<u32>, mode)` だけにする (第 1 回 P1-1・P2-1)。一覧で選ぶ・効果を足す・層を消す・プリセット・Undo / Redo で選び直す (`history_ui_boundary`、今は `state.selected_layer` に直接書いている `:933〜965`)・2 択のボタン・道具のボタン・`LaTool*` のキー・推論の成功は、全部これを通す。
- 決め方:
  - 選ぶ層の ID が実際に変わったら、層の種類にかかわらず `CanvasMode::Effect` にする (点を置かない層では `canvas_input_owner` がいつも Mask を返すので、種類を調べなくてよい。パネルで足した層は `next` にしか無いことがあるため、種類を調べない形にする。第 2 回 P2-1)。同じ層が残る (Undo / Redo で選択が変わらない、同じ層の押し直し) なら今のモードを保つ。ただし履歴の境界の未確定入力・一時 texture の整理は今どおり行う。
  - リセット (`opening.rs:511〜523` の `select_layer(None)`) もこの関数を通す。選択 ID が変わらない対象の消失 (選んでいる動かさない範囲を外す) は今の `retire_removed_mask_target` のまま (`clear_fixed_tests.rs:563〜595,913〜928` の約束を保つ。第 2 回 P3-1)。「ゆっくり寄る」(`applied.selected_layer == None`) は今の選択を保つ意味なので、`stage_d.rs:274` の `if let Some(id)` を保ち、`None` を渡さない。
  - 2 択のボタン: 押した方。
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
  - 流れの層を選ぶと Effect で、クリックで点が置ける。「範囲を編集」で Mask。
  - 範囲が全体のままの流れの層で「範囲を編集」・`LaToolBrush` を押しても画像は変わらず、案内が出る。手動の範囲なら筆で塗れる (全体と手動を分けて検査)。
  - 選ばれている筆を押し直すと Range になる。
  - 流れ・揺れ・波紋以外の層・動かさない範囲ではいつも Mask。流れ・揺れ・波紋の 3 つとも、選んだら Effect に初めから戻る。Range の状態から流れ・揺れ・波紋を新しく足すと Effect (第 2 回 P2-1・P3-3)。リセットの後。動かさない範囲が無いときは画像を変えない。
  - Undo / Redo: 流れの層 A があり、波紋の層 B を足して「範囲を編集」にしてから足したのを Undo → A が選び直され Effect になる。同じ層が残る Undo / Redo ではモードが変わらない。同じ層の押し直し・削除・追加も分けて検査 (`canvas_tests.rs:1971〜2004` を広げる)。
  - 後始末: Mask → Effect で未確定の多角形が消え、Effect → Mask で確定前の点が消える。波紋の中心をドラッグ中に `LaToolBrush` を押すと、ドラッグが終わり、後の Release が筆に届かない。同じ frame に古い Release → 新しい Press が来ても混ざらない。
  - ふつうの推論の採用で Range、呼吸の推論・取消・失敗では変わらない。水面の 1 層目を塗って 2 層目を選び、そのまま塗れる。
- キー: 持ち主が Effect のとき `LaConfirmPolygon`・`LaDeleteShape`・多角形の点の Undo が働かない。`LaShowMask` を Esc に割り当てて押しても閉じない。
- 子の画面 (書き出しの設定) から Esc で戻った直後、移動の event なしでホイールだけが届いても、古い位置でズーム・半径の変更が起きない (ポインタがプレビューの側にあるとき)。
- VRAM の上限 (`DRAW_BYTES * 3`) と `draw_bytes()` (`* 2`)。
- 止めた画面・推論の待ち・書き出しの大きさ (`preview_size_tests.rs`) は変わらない。
- `export_view`・`mask.active`・`mask.show` を前提にしていた検査は、新しい仕様に合わせて直す。
- スナップショットはループアニメーションの分 (`stage_d_tests.rs`・`export_dialog/tests.rs`、`docs/ui-snapshot-policy.md:542〜544`)。今のパネルの fixture はキャンバスを描かないので、2 枚並びの確認は上の GPU と入力の検査で行う。

## 11. 状態の組み合わせ (CLAUDE.md)
- `export_view`・`mask.active`・`mask.show` の 3 つの bool (8 通り × 選んだ効果) が消える。新しく足す状態は `CanvasMode` の 2 値 1 つで、意味を持つのは点を置く効果の層を選んでいるときだけ。入力の持ち主は `canvas_input_owner` 1 つで決まる。`CanvasView` (編集 / プレビュー) は描くときの引数で、状態としては持たない。

## 段 ③: 操作の案内 (2026-12-19)

- `Editing` の2枚を描いた後、それぞれの枠の左上に「編集」「プレビュー」を painter だけで重ねる。弱い文字色とテーマの窓背景の半透明色を使い、枠で clip する。入力領域・入力の持ち主・選択の遷移・GPU の資源は変えない。推論受付後や子の phase の1枚には出さない。
- 流れ・揺れ・波紋の2択ボタン直下に、Effect のときだけクリックによる点／中心の置き方を表示する。Range とそれ以外の効果には表示しない。操作自体は変更しない。
- 水面の通知は塗る案内を先頭にし、プリセット名と追加した効果の説明を続ける。100% の空パネルの Fits／バーなしと、スクロールバーの内余白を含む予約幅の直接検査も補強する。
- 回帰を追加したが、この作業では利用者の指定により cargo・製品起動・PNG 生成／更新・独立レビューは実施しない。既存の段 D の PNG は点を置かない効果のパネルとプリセットメニュー、書き出しの PNG は子の画面なので、今回の見出し／案内による変更は見込まない。2枚全体・流れ／揺れ／波紋の新しい画面の目視と必要な PNG の追加は引き継ぐ。

## 12. 第 1 回の設計レビューへの対応
| 指摘 | 対応 |
| --- | --- |
| P1-1 Undo / Redo の選び直しが初期化を通らない | 選ぶもの・モードを変えるのを遷移の関数 1 つにし、`history_ui_boundary` も通す。同じ層が残るときは保つ (§9、§10) |
| P1-2 「範囲を塗る」で既定の層は塗れない | 名前を「範囲を編集」に、全体のときの案内、道具の `.clicked()`、全体と手動を分けた検査 (§9、§10) |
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
