# §1.1094 段 B の実装と引継ぎ (2026-12-15)

最新の差分は末尾の「入力判断の共通化・第2段」。着手時HEADは`4d971ec25`、作業ツリーは変更なし。
第1段の関連851件成功は統括の実行結果。第2段のRustビルド・テストは統括待ちで、実装担当はcargo・コミットを行わない。
以下のB2／B3／第1段の節は各時点の記録として保持する。

B2 は統括が HEAD `f09e81d6e` としてコミットし、関連435件成功を報告した。
以下の既存節はB2当時の記録。今回のB3の範囲・変更・未実行の検証は末尾の「B3の実装」に記す。
B3の着手時は同HEADで変更なし。実装担当はcargo・アプリ起動・コミット・ブランチ切替を行わない。


対象は B2 指示書と [正本の設計](sns-animation-tool-plan.md) §5・§9・§12・§13・§16。
専用ツリー `G:\home\mimageviewer-loopanim1094`、`feat/loop-anim-1094`、着手時 HEAD `80ce1cd8f`。
着手時の作業ツリーに変更は無かった。cargo・アプリ起動・コミット・ブランチ切替は実行していない。
変更ファイルを直接 `rustfmt --edition 2024` で整形した。今回差分のビルド・Rust テスト・GPU テスト・PNG の生成と目視は統括へ引き継ぐ。
統括から `Context::style()` の E0599 が報告され、今回 `ui.visuals()` の色を渡す形へ修正した。
以下はソース上の実装記録であり、実行時の観測ではない。

前回保留した3点は、今回の統括の設計判断に沿って実装を更新した。追加判断待ちは無い。今回差分の実行検証は統括待ち。
段 B3・C・D・F の実装や、それらのダミー型／空関数は追加していない。

## 変更ファイル

- `src/ui_loop_anim.rs`、`src/ui_loop_anim/mask.rs` (新規)、`src/ui_loop_anim/tests.rs`、`src/ui_loop_anim/mask_tests.rs` (新規)
- `src/loop_anim/history.rs` (新規)、`src/loop_anim/mod.rs`、`src/loop_anim/derive.rs`、`src/loop_anim/render.rs`、`src/loop_anim/render.wgsl`
- `src/mask_edit/mod.rs`、`src/app/tests/typing/inventory.rs`
- `docs/sns-animation-tool-stage-b-implementation.md` (本書・新規)、`docs/sns-animation-tool-plan.md`、`docs/keymap-spec.md`
- `docs/README.md`、`docs/architecture-overview.md`、`docs/async-architecture.md`、`docs/ui-responsiveness.md`、`docs/preset-and-adjustment.md`

## 今回の継続差分で変更したファイル

- `src/ui_loop_anim.rs`、`src/ui_loop_anim/mask.rs`、`src/ui_loop_anim/mask_tests.rs`
- `src/loop_anim/derive.rs`、`src/loop_anim/render.rs`、`src/loop_anim/render.wgsl`
- `docs/sns-animation-tool-stage-b-implementation.md`、`docs/sns-animation-tool-plan.md`、`docs/keymap-spec.md`
- `docs/README.md`、`docs/architecture-overview.md`、`docs/async-architecture.md`、`docs/ui-responsiveness.md`、`docs/preset-and-adjustment.md`

## 所有と画面

- App の `Option<LoopAnimSession>`、ROOT のモーダル、`close_loop_anim(reason)` は継続。
  B2 の phase は `Loading` / `Editing`。素材準備・初回 upload・失敗は Loading の内側で区別する。
- 右の固定ヘッダと下の固定操作行は ScrollArea の外。本文の親領域を明示確保する。
  操作行は再生・位置・秒数、枠プレビュー・縦横比、寸法／秒数の 3 行。
- 効果の一覧は表示 ON/OFF・選択・上下移動・削除。名前は `ime_focus::show_singleline`。
  動かさない範囲とカメラは固定行で、並べ替えに含めない。カメラの数値操作は段 A を継続。
- 全体・手動・線形・円形・輝度・カラー・被写体・領域を表示する。
  被写体／領域の処理は B3。手動の追加／削除は B1 の対象選択をそのまま利用する。
  反転・拡張・ぼかしの順序と既定 12px は変更しない。
- 作業画像全体と入力は一つの `canvas_from_work` で変換する。現在の位相のカメラ枠を重ねる。
  枠プレビュー中は道具の入力を止める。マスク表示は既定 ON。再生を続けながら描ける経路を持つ。
- 「マスクを編集」を OFF にすると、段 A の流れ／揺れの線と波紋中心を操作する。
  下地・プリセット・書き出し／リセットの入口は増やしていない。

## 道具の振る舞いの表

照合元は `src/ui_adjustment_panel.rs` の `handle_local_adjust_canvas_input`、
`handle_local_adjust_canvas_pointer`、`finish_local_adjust_canvas_gesture`、
`paint_local_adjust_mask_tool_segment`、`apply_local_adjust_gradient_drag`。
このファイルは変更していない。消しゴム／隠蔽の入力も変更していない。

共通の対象選択は `effective_local_mask_edit_target`。
Raster / RasterVector は本体、Full は削除側を明示した場合だけ、その他は明示した追加／削除側だけ。
書き込み対象は `local_adjust_prepare_target_raster_vector_mask` で準備する。
作業文書から adapter へ配列の Arc を移して戻すため、線分ごとに参照を複製して COW を発生させない。

| 道具 | 押す・動かす・離す | 修飾キー・閉じ方・取り消し | 編集するもの |
| --- | --- | --- | --- |
| 筆 | 押下で始め、線分を補間、離して確定 | Shift+wheel で半径。途中の Esc は取消。focus 喪失・道具切替・実際の close は確定 | 対象の alpha |
| 境界筆 | 押下点の RGB を seed として線分を塗る | Ctrl で通常筆へ切替。境界を含める設定、色差・境界・暗い線・隙間の設定を持つ | 対象の alpha |
| 隙間補完 | 押下から補間し、線分の開始前の alpha を参照する | 消す側は通常筆。確定／取消は筆と同じ | 対象の alpha |
| バケツ | 押下で 1 回。画像の色 (既定)／描いたマスク、全体／隣接／長方形／楕円／円 | 色差・漏れ止め・はみ出し・穴の比率は B1 関数へ渡す。確定操作内で同期実行する | alpha のみ。既存の図形は変更しない |
| 囲み | 押下で開始、移動と release の座標を集め、3 点以上で閉じて塗る | 途中の Esc は捨てる。release / focus 喪失 / 道具切替 / close の確定内で同期塗りつぶし | 対象の alpha |
| 多角形 | 押下で頂点を追加。始点付近・右押下・LaConfirmPolygon で閉じる | Ctrl で線へ吸着。Esc で頂点列を破棄 | 対象の alpha。塗りつぶしは同期 |
| 直線・縦線・横線・矩形・楕円 | 押下→ドラッグ→release で B1 の `make_local_adjust_shape` を追加 | 退化図形は追加しない。塗る／消すは ShapeOp。作成直後の図形を選択 | 対象の shapes |
| 選択 | 選択中のハンドルを先に判定し、その後ろの図形から本体を判定。空の所で選択解除 | `vector_edit` で移動・端点・太さ・サイズ・回転。Shift のスナップ／等比、Alt の中心固定。LaDeleteShape で削除 | 対象の shapes |
| 図形以外の道具で選択済みハンドルを押す | 選択中のハンドルだけは、その道具のまま微調整する | 選択以外へ道具を切り替えると選択解除。選択へ入る場合は自動選択を保持 | 対象の shapes |
| 1px 拡張／縮小 | ボタン 1 回で同期実行 | 図形はそのまま。結果に差がある場合だけ 1 手 | 対象の alpha |
| 線形・円形 | 14pt のハンドルを捕捉。線形は終点→始点、円形は外 X→外 Y→内 X→内 Y→中心の順 | 半径間に 0.001 の間隔を保つ。動かしたハンドルは即時表示、評価済みマスクは確定後に worker が更新 | 元の gradient |
| カラー | 手動の追加／削除を開いていないとき、画像の押下で色を拾う | 補正レイヤーと同じく round した位置の Color32 の RGB を使う | 元の ColorRange |

筆の通常の書き換えとプレビュー評価は変更矩形だけ。隙間補完だけは既存関数が全 plane の scratch を
作るため、B2 専用の `paint_local_adjust_alpha_gap_fill_line_bounded` を追加した。
線分の矩形と gap 探索の halo だけを複製し、同じ stamp 関数を呼ぶ。
補正レイヤーは従来の自由関数を呼び続ける。全 plane 版との同値検査は追加したが未実行。

## stroke・履歴・非同期

- stroke は `before` / `work` / `layer` / `stroke_preview` と、捕捉した対象・道具の入力を持つ。
  work は開始時の 1 回だけ作り、alpha は最初の書き込みで COW。各線分では同じ work 配列へ書く。
- `evaluate_mask_before_expand_rect` へ current work を渡し、元のマスク→追加／削除→反転を評価する。
  拡張・ぼかしは確定後の派生 worker。GPU の resident / applied はドラッグでは書き換えない。
- 独立 R8 texture は採用済みマスクから GPU copy で初期化し、定数なら GPU clear する。
  ドラッグ中の CPU からの upload は変更矩形だけ。callback はレイヤーごとの別 texture を同時に読む。編集中の層だけは work の preview を優先する。
- 確定で変更があれば before を履歴へ積み、doc を採用し revision を増やす。
  取消は work を捨てる。変わらない筆は履歴にも worker 要求にもならない。
- 履歴は 50 手と 512 MiB。現 doc と共有する plane を除き、履歴内の共有 plane は pointer で重複を除く。
  alpha・被写体の元 alpha・領域ラベルを数える。Redo 側も含めて古い手から削る。
- バケツ・囲み／多角形・1px 処理は統括の判断により、補正レイヤーと同じく UI で同期実行する。
  `loop_anim/mask_edit` に operation・ms・changed を記録する。短命 CPU worker、channel、待機状態、局所モーダルは削除。
  囲みも close の入口で同じ `finish` を同期実行してから doc を採用するため、閉じた後に結果が落ちる経路は無い。
- 保留は `BTreeMap<SlotId, (revision, Arc<StrokePreview>)>`。派生の target が必要な revision 以上であり、
  その層の mask / field / uniforms がすべて resident と一致したときだけ、その層を外す。
  他の層の upload や global applied を待たない。定数マスクは uniform の適用で判定する。
  同じ層で次の筆を始めた場合は、保留から GPU copy して別の work preview を作り、Esc で元の保留へ戻せる。
- **設計からの調整**: §8 の preview 1枚という予算記述を、保留最大9枚＋編集中1枚に修正し、実会計・作業寸法選択の両方へ反映した (統括判断)。
- マスク評価・場の計算は引き続き 1 本の派生 worker、実行 1 件＋待ち最新 1 件。
  gradient／vector のドラッグ中は輪郭だけ更新し、確定で要求を出す (統括が設計どおりと判断)。
  面処理の同期化で job の寿命・キャンセル・結果の照合自体を無くした。まれな失敗はログ＋通知で、再試行・多段回復は追加しない。

## キー

La* は App の実効 Keymap を参照する。新 KeyAction は無し。
popup→名前／数値／IME→子画面 (B3以降)→キャンバスの順で守る。
固定 Space / Esc と La* の重なりは実効 chord で調べ、キャンバスでは La* が勝つ。
LaSpacePan が Space のときだけは、短い押下の再生とドラッグのパンを両立する。
パン／スクラブズームは押下時に所有し、動きの途中に修飾を離しても描画へ渡さない。
マスクの pointer は raw event 順に捕捉し、release の直前の座標・修飾を含めて確定する。

元に戻すは `UndoLastAction` の実効割当、やり直しは既存の `EditHistoryKey::MetaRedo`
(固定 Ctrl+Y / Ctrl+Shift+Z)。名前や数値の編集中は欄の Undo を優先する。
段 A の数値欄 wrapper は保持。文字を打つ欄の inventory に効果名の除外理由を登録した。

## 今回の API 照合と設計判断の反映

- `overlay` は呼出し側の `ui.visuals().selection.stroke.color` を受け取る。新しい固定色は追加していない。
- 新しい画面とマスク入力・テストの Context / Ui / Painter / Response の呼出しを、vendor/egui の
  `context.rs` / `ui.rs` / `painter.rs` / `response.rs` と照合した。Context の clone は Clone derive。
  Button の selectable/truncate、TextEdit の char_limit/desired_width、Area・ComboBox・ScrollArea の
  builder も定義を照合した。同種の `Context::style()` 呼出しは残っていない。
- 前回の層をまたぐ保持、囲みの close 時確定は今回の差分で対応した。
  gradient／vector は輪郭だけ追従する方針を継続し、未完了扱いから外した。
- 被写体／領域と close 理由の表は B3、保存・書き出しは C。今回の追修正の Rust 型検査・実行結果は統括待ち。前の差分の結果は末尾に記録する。

## 検証の引継ぎ

追加／更新した対象:

- `loop_anim::history::tests::` — 50 手、Redo 分岐、現在と履歴の共有、履歴内の重複、byte 制限で古い手を削る。
  byte 制限は同じ関数の cap を縮小した fixture で検査し、512 MiB 超の実割当は行わない。
- `ui_loop_anim::mask_tests::` — 反転した手動、削除側を消す筆、派生を待たない 2 本、種類変更直後、
  無変更と取消、B1 の全 plane / 矩形 scratch の同値、実効割当と none。
  補正レイヤーの **実際のキャンバス handler** と、B2 の start/drag/finish adapter を、同じ
  press/move/release/右押下から比較する。対象選択、source、追加／削除、最終評価を比較する。
  バケツ・境界筆・隙間補完・囲み・多角形・全図形と選択ハンドル (Shift+Alt) を含む。
- `ui_loop_anim::tests::loop_anim_fixed_header_footer_and_scroll_body_fit_small_screen` —
  1093×614 と 546.5×307 (200% 相当)、固定部の矩形と実 wheel の末尾到達。
- `loop_anim::render::gpu_tests::stroke_preview_never_changes_resident_masks_or_export` と
  `next_stroke_copies_pending_preview_and_cancellation_keeps_previous_texture`。
  GPU は既存の gpu test group 専用モジュール内。

通常回帰の filter は `(test(/ui_loop_anim::/) | test(/loop_anim::history::/) | test(/loop_anim::derive::/) | test(/loop_anim::render::/)) & !test(/synchronous_mask_operations_2560x1440_report_comparable_timings/)`。
計測は下の専用 filter で1回だけ、他のテストと分けて `--nocapture` 付きで流す。
あわせて `ime_focus` の source audit と typing inventory、既存の補正レイヤー／mask_edit の回帰を流す。
検証バイナリは指示により作っていない。§1.1094 全体の受入・B3・C の検証計画は統括が扱う。

### 同期化・レイヤー別 preview 化で追加したテスト

- `ui_loop_anim::mask_tests::lasso_finish_is_synchronous_for_release_and_close`
- `ui_loop_anim::mask_tests::synchronous_mask_operations_2560x1440_report_comparable_timings`
- `loop_anim::derive::tests::stroke_previews_retire_per_layer_at_their_own_applied_revision`
- `loop_anim::derive::tests::constant_slot_preview_retires_on_uniforms_without_waiting_for_other_masks`
- `loop_anim::render::gpu_tests::multiple_layer_stroke_previews_are_sampled_together`

既存の `bitmap_tools_choose_the_same_target_and_result_as_released_canvas_input` は、囲みも同期 `finish` の
経路を通すように更新した。GPU の `stroke_preview_never_changes_resident_masks_or_export` と
`next_stroke_copies_pending_preview_and_cancellation_keeps_previous_texture` は複数スロットの API に更新した。
削除したテスト名は無い。worker 待機専用のテストは前回の差分にも無かった。

計測テストは 2560×1440 の bucket / lasso / polygon / expand_1px / shrink_1px をそれぞれ1回ずつ、
ループアニメの入口と補正レイヤーと同じ `mask_edit` 呼出しで測り、結果のマスクの同値も検査する。
同じ before plane の COW 条件を揃え、入力の準備は計測外に置いた。
`eprintln!` の `loop_animation=... ms, adjustment=... ms` を `--nocapture` で読む。時間の閾値では落とさない。
統括の実行で比較計測は成功し、両入口は同じ桁だった (下表)。実装担当は cargo を実行していない。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ui_loop_anim::mask_tests::synchronous_mask_operations_2560x1440_report_comparable_timings/)' --nocapture
```


### 統括の実行結果と5件の失敗への追修正 (2026-12-15)

統括から、コンパイル成功、関連433件中428件成功・5件失敗の報告を受けた。
比較計測は成功。数値は統括が観測した値で、今回の追修正後の結果ではない。

| 操作 | ループアニメ (ms) | 補正レイヤー (ms) |
| --- | ---: | ---: |
| bucket | 491 | 499 |
| lasso | 12.6 | 14.0 |
| polygon | 12.8 | 14.1 |
| expand_1px | 317 | 308 |
| shrink_1px | 298 | 291 |

追修正:

- 図形比較の旧fixtureは、補正レイヤーだけ画面座標を往復し、アニメ側は元のUV値を直接渡していた。
  f32の往復で `0.4` は `0.39999998` となり、図形の厳密比較に異なる入力を使っていた。
  両側へ同じraw pointer event列を通し、キャンバスからの座標変換・選択図形も比較する形に修正。
  source／override／評価結果の完全一致はそのまま。補正レイヤー本体は変更していない。
- 空文言の固定行チェックボックスに「動かさない範囲を使用」、IME対応の効果名欄に「効果の名前」を
  既存のaccessibility helperで付けた。アクセシビリティ検査は維持する。
- GPUの3件はfixtureの文書がID 0から始まるのに、previewのキーを固定のID 1／2にしていた。
  存在しないIDはuniformの対象にならず、採用済みの定数マスクが残る。
  そのためゼロで塗ったpreviewでも効果が残り、2枚目のpreviewを足しても結果が変わらなかった。
  実際の文書のIDからキーを作る形に修正。複数層GPUテストはID 41／7として表示順と束縛順も違わせた。
  色の期待値、取消時の同値、同時previewとresidentマスクの同値という検査は変えていない。
- callbackのuniform書換えを同じ関数へ切り出し、CPU回帰
  `loop_anim::render::tests::preview_uniforms_resolve_layer_ids_in_binding_order_after_reorder` を追加。
  map順のtexture binding、ID→文書内位置、並べ替え、削除済み層の残存binding、固定層、非表示を検査する。
  生産コードの束縛方式は同じで、削除済み層のpreviewが適用待ちで残る場合もbinding番号は詰めない。
- GPUの3件は適用・破棄経路を通らずcallbackを直接描画している。これらの失敗を適用判定の変更で
  回避しない。readbackはそのcallbackを描いたRGBA targetを読み、residentマスクや以前の出力を読まない。
  §5.2の独立previewとresident／export分離、層ごとの適用時破棄を維持する。

追加テスト名は上記CPU回帰1件。削除したテストは無し。既存5件を更新した。
追修正はcargo未実行。直接rustfmtによる整形と静的検査だけを実装担当が行い、型検査と再実行は統括へ渡す。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/bitmap_tools_choose_the_same_target_and_result_as_released_canvas_input|loop_anim_fixed_header_footer_and_scroll_body_fit_small_screen|preview_uniforms_resolve_layer_ids_in_binding_order_after_reorder|multiple_layer_stroke_previews_are_sampled_together|next_stroke_copies_pending_preview_and_cancellation_keeps_previous_texture|stroke_preview_never_changes_resident_masks_or_export/)'
```


### バケツの参照基準と色の点サンプルの一致 (2026-12-15)

次の統括の実行は434件中433件成功。Selectは一致し、残ったBucket/Baseの差を調査した。
`App`の既定は`ImageColor`だが`MaskUi`の既定だけが`DrawnMask`だった。
同じ`flood_fill_local_adjust_alpha_mask`へ違う`bucket_source`を渡し、画像の黒い仕切りを
使う分岐と既存マスクの壁だけを見る分岐に分かれていた。後者では画像の仕切りを越えて塗られる。
アニメ側の既定を補正レイヤーと同じ`ImageColor`に修正した。
画像は両側とも補正前の同じColorImage、seedは共通のnorm_to_pixel後にfloor、
色差はColor32のRGB各差の最大値が許容差以下、隣接は共通の4近傍scanline、
alphaと図形の壁の合成・塗り込みも同じ関数である。BucketFillのclampも呼出し側をそろえた。

兄弟の道具も照合した。通常筆・隙間補完・囲み・多角形・図形は同じ引数とB1関数を使う
(隙間補完の矩形scratch版は既存の全plane同値回帰あり)。半径・境界閾値のclampも合わせた。
境界筆のseedだけはアニメ側がfloor＋非乗算RGB、補正レイヤーがround＋Color32のRGBだった。
点サンプルを後者にそろえ、同じサンプル関数を使うカラー範囲のスポイトにも反映した。
補正レイヤーのcanvas入力は変更していない。

既存の`bitmap_tools_choose_the_same_target_and_result_as_released_canvas_input`を拡張:
通常筆も含め、Base／OverrideAdd／OverrideSubtractそれぞれで、バケツの両参照基準を
明示的に同じ設定で比較する。既定値の一致も別にassertする。
境界筆はopaqueと、floorとroundで色が変わる半透明のfixtureを同じhandlerで比較する。
後者では境界検出を抑え、seedの位置とRGBの違いを最終マスクで検出する。
全設定を両側に同じ値で渡し、source／override／評価後のalphaの完全一致という期待は維持した。
新規・削除したテスト名は無し。追修正はcargo未実行で、再実行は統括へ引き継ぐ。


### override の作成・無変更・確定と比較結果の集約 (2026-12-15)

統括の次の実行ではBucketは一致し、GapFillBrush／OverrideAddの、画素が変わらない操作で
アニメ側だけ空のSomeが残った。B1の準備関数が返す`preparation`をアニメのadapterが
捨てていたことが原因だった。補正レイヤーは`LocalAdjustCanvasEdit::from_edit`から
`CreatedButUnused`を返し、`mutate_local_adjust_layer_from_canvas_impl`の`resolve`で
作ったスロットだけNoneに戻す。既存のマスクの正規化は取り消さない。

`with_target`の戻り値を「準備＋実際の編集結果」に合わせ、全呼出しが編集の有無を返す形にした。
`Created && !edited`だけをその場でNoneへ戻す。画素の全走査や旧画素の複製はこの判定に使わない。
終端の整理は`finish`で既存の`compact_local_adjust_manual_override`を呼び、
ドラッグ中の毎segmentや同期操作の後には呼ばない。内容判定はalphaに正の画素があるか、
図形が1つでもあるか。非加算の図形も意味を持つので保持する。

| 操作 | 新しいスロットを用意する条件 | 無変更時／確定時 |
| --- | --- | --- |
| 通常筆・境界筆・隙間補完 | 塗る場合だけ (消す場合は既存のみ) | 新設未使用は直ちにNone。既存の空は無変更なら保持。1画素でも編集した筆は確定時に空の両overrideを整理 |
| 囲み・多角形 | 塗る場合だけ | 新設未使用はNone。既存の空／編集で空になったスロットは保持 |
| バケツ (両基準) | 塗る場合だけ。描いたマスクを基準に存在しないoverrideを消す場合は準備なし | 新設未使用はNone。既存の空／消して空になったスロットは保持 |
| 1px拡張・縮小 | 補正レイヤーと同じく準備ではcreate=true | 新設しても空のままで効かなければNone。既存は空になっても保持 |
| 図形の作成 | 塗る／消すとも作成 | Subtract図形も内容なのでSomeを保持 |
| 図形のドラッグ | 既存のみ | 確定時に空の両overrideを整理 |
| 図形の削除 | 既存のみ | この同期操作では最後の図形を消して空になってもSomeを保持 |

`ui_adjustment_panel.rs`、共通の`mask_edit`と保存／Undo入口まで読んで条件を確認した。
補正レイヤーのキャンバス・保存・Undoの処理は変更していない。
追加回帰は`ui_loop_anim::mask_tests::override_slot_lifecycle_matches_released_canvas_seams`。
両overrideについて新設未使用の即時取消、既存空とNormalizedの保持、空への消し、
筆の終端整理と同期処理の保持、図形の内容を検査する。実行結果は統括待ち。

既存の`bitmap_tools_choose_the_same_target_and_result_as_released_canvas_input`では、
座標・選択・対象・source・override・評価後のalpha・操作の成否という比較内容を維持し、
比較箇所の即時assertを不一致の蓄積に変更した。全組合せを処理して最後に1回だけassertする。
各行にtool／target／比較名と左右の要約を出し、ラスタはSome／None・非0画素数・最大値・
寸法と図形を示す。選択や対象はOption等の値を示す。評価失敗も行として回収し、成功扱いにしない。
画素配列そのものは出さない。新設／削除したテストは上記の追加1件のみ。

今回の変更ファイルは`src/ui_loop_anim/mask.rs`、`src/ui_loop_anim/mask_tests.rs`、
本記録、設計書§23、README。直接rustfmt／静的検査のみ行い、cargoとコミットは実行していない。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/bitmap_tools_choose_the_same_target_and_result_as_released_canvas_input|override_slot_lifecycle_matches_released_canvas_seams|stroke_work_copies_once_and_preview_rect_matches_adoption|erased_empty_stroke_and_explicit_cancel|lasso_finish_is_synchronous/)'
```


## B3の実装 (2026-12-15、実行検証待ち)

### 状態とマスクの処理

- phaseはLoading／Editing／MaskJobPendingだけ。Pendingはkind・job・leaseと、編集状態と対象slotを所有する。
  対象と編集状態を子の画面が所有するため、編集・Undo・道具・カメラ・再生の操作は受け付けない。
- 被写体は`run_local_adjust_subject_segmentation`、領域は`build_local_adjust_region_segmentation`を直接呼ぶ。
  後者を`pub(crate)`にした1行以外、補正レイヤーの実装を変更していない。
  領域は画像全体の分割を行い、作成後の画像クリックでラベルを選ぶ／外す。
  色差・最小面積・境界条件はセッションのMaskUiから要求時にコピーし、補正側の設定を書き換えない。
- 被写体のleaseはUIの受付関数で`local_ai_activity_lease()`を取り、workerとPendingが同じArcを持つ。
  workerは処理を終えてleaseを返してから終端を送る。PendingのArcは終端回収まで残る。
  領域はAIではなくlease=None。素材準備も受付時にleaseを取り、source jobとworkerが終端まで持つ。
- 読み込み／処理中の複数のwidgetはvertical_centeredで並べる。vendor/eguiの
  centered_and_justifiedは「内側は1widgetだけ」という契約なので、キャンセルを足す際に同APIを使わない。
- Pendingでは処理の文言とキャンセルだけを表示。×は出さない。Escとキャンセルは取消を立て、
  成功した結果でも捨てて終端後にEditingへ戻す。キャンセルと完了が同じフレームに届く場合も、
  子画面の入力を先に処理してから終端を回収する。repeatでは繰り返さず、La*のEsc割当より子が先。
- 成功は選択していた効果 (固定する範囲も同じslot経路) のsourceだけを置き換え、Undo1手。
  反転・拡張・ぼかし・手動overrideは保持。失敗はログ＋理由の通知、Editingへ戻る。
  編集用追加ファイルが無い場合はボタンを無効にし、理由を表示する。

### 閉じる要求の経路を選んだ理由

既存の`root_lifecycle.rs`の`accept_*_root_close`の並びと、`root_tray_hide_modal_owner`を調べた。
後者だけの登録ではトレイ格納を拒否できても、通常終了前にstroke確定・取消を呼べない。
そのため設計どおり`accept_loop_anim_root_close(ctx, intent)`を同じ並びへ登録した。
専用のroot driver／viewport分岐や、終了を止めて後で再開する契約は追加していない。
受け口は常にfalse。トレイ格納は既存のmodal owner登録で窓を出したままにする。
既存の他モーダルのトレイ動作は変えていない。

| B3の段 | 利用者の×／Esc | WindowClose→トレイ格納／TrayHide | 通常のWindowClose／ApplicationQuit | Remote取得 |
| --- | --- | --- | --- | --- |
| Loading | ×なし、キャンセル／Escで採用せず閉じる | 状態を変えず窓を保持 | 取消して閉じ、終了を続ける | 取消してtailへ |
| Editing | stroke確定して閉じる (筆の途中のEscは従来どおり筆の取消) | strokeもそのまま継続 | stroke確定→取消→閉じ、終了を続ける | stroke確定→取消→tailへ |
| MaskJobPending | ×なし、キャンセル／Escで取消。終端を待ってEditingへ | 取消を立てず、そのまま継続 | 取消して閉じ、終了を続ける | 取消してtailへ |

WindowCloseが格納になるかは既存と同じ`minimize_to_tray_on_close && tray_controller.is_some()`。
ApplicationQuitはこの設定を無視し、トレイのquit flag／shutdown_requestedを読む既存入口を通る。
on_exitのclose呼出しは従来の冪等な最後の片付けとして残したが、終了前の処理は上記入口で済む。
closeの手順はstrokeとパラメータの確定→job取消→[Cで自動保存を足す位置のコメント]→閉じる。
自動保存・書き出し・DB・段D/Fの型や空関数は追加していない。

### Remoteと後片付け

`remote_ipc/ui.rs`に段Aで登録済みの`close_loop_anim(RemoteAcquired)`をそのまま使う。
Appの`loop_anim_tail: Option<LoopAnimTail>`へ閉じたSessionのBoxを移し、素材準備・推論・派生の
受信口、lease、gpuとpreviewのArcを終端まで所有する。jobをばらばらのpending欄へ分散しない。
素材準備も取消時に必ず終端を送り、派生は取消で最新待ちを落として、走っている終端だけを回収する。
UIでjoinしない。領域処理は既存関数の中を変更しないので、取消後も完了まで待って結果を捨てる。

`loop_anim_vram_bytes`は表示中とtailの両方を数え、既存の`VramSubsystem::LoopAnimation`の会計を
保つ。推論の終端が先ならleaseはその時に返し、派生が残る間はgpuのArcと会計を保持する。
tailはApp-global logic serviceでRemoteのbarrier判定より先に回収する。最小化・Remote制御中など、
この画面を描かない間も進む。残っている間は入口に「前の処理を終わらせています」を出す。
Remote制御中の理由は「リモート接続中は使えません」が先。page editの待ちは既存の
`has_page_edit_producers`を読むだけで、detachedの述語・viewport経路は変更していない。
通知は「リモート接続が始まったため、ループアニメーションを閉じました」だけ。保存済みとは言わない。

設計との差異は無し。tailはRemote取得時に使う。通常のcloseでは結果の受信口を捨て、
worker自身が持つleaseのArcを処理終了まで保持する。通常の閉じ直後の開き直しに待機を足さない。
素材／マスク／派生workerはWGPUの資源をサンプルせず、画像とdocのimmutableな入力を所有する。
終了を待たせる機構ではなく、取消後の結果を採用する経路もない。

IPCの要求・応答・状態メッセージは変更していない。`docs/web-remote-plan.md`の型と版の規則に従い、
`PROTOCOL_VERSION`は変更なし。Remote UIのclose呼出し自体も変更なし。

### B3の変更ファイルと検証の引継ぎ

- `src/ui_loop_anim.rs`、`src/ui_loop_anim/jobs.rs` (新規)、`src/ui_loop_anim/mask.rs`
- `src/app.rs`、`src/app/logic_service.rs`、`src/app/root_lifecycle.rs`、`src/tray_integration.rs`
- `src/loop_anim/source.rs`、`src/ui_adjustment_panel.rs` (領域関数の可視性だけ)
- `src/ui_loop_anim/lifecycle_tests.rs` (新規)、`src/ui_loop_anim/tests.rs` (既存fixtureの共有)
- `src/loop_anim/derive.rs`、`src/tray.rs` (いずれも追加はcfg(test)の制御可能な終端・取消時のdoc観測／quit fixtureだけ)
- 本記録、設計書§23、architecture-overview、async-architecture、keymap-spec、README

追加回帰 (未実行):

- CPU: Loadingの閉じる表、通常の×とトレイ／installerの終了flag、LoadingのEsc、
  1093×614／200%相当でキャンセルが画面内に収まり実クリックできること (kittest)、
  page editの待ちとRemote取得でのsource job移送、受付時lease・取消後も終端まで保持、領域クリック。
- `gpu_tests`: EditingとPendingの閉じる表、実際のroot Closeでstrokeが続く／確定する、
  Remoteの既存取得経路でpendingをtailへ移す、worker終端前後のlease・gpuの弱参照・VRAM subsystem会計、
  通常closeは取消時の派生要求のdocでstrokeの採用を観測 (受信口を捨ててもworkerのleaseは継続)、
  取消結果の不採用と正常結果のUndo1手、追加ファイル無し、AI初期化失敗からの復帰、
  領域workerのlease=NoneとUndo、LaToolBrush=Escでも子が先に取消 (完了が同時到着する場合も)。
- 実推論モデルやOS窓は起動しない。GPU依存のfixtureはすべて`gpu_tests`配下。
  実モデルの結果と実機のトレイ表示の確認は未実施。

実装担当はcargoを実行せず、直接rustfmt・diff検査・UIグリフ検査のみ行う。
型検査・追加テスト・既存の回帰の実行は統括へ渡す。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ui_loop_anim::lifecycle_tests::/)'
cargo nextest run -p mimageviewer --lib -E '(test(/ui_loop_anim::/) | test(/loop_anim::/) | test(/app::root_lifecycle::/) | test(/tray_integration::/)) & !test(/synchronous_mask_operations_2560x1440_report_comparable_timings/)'
```


## 入力判断の共通化・第1段

統括から伝えられた独立レビューのP2 3件を受けた、2段階のうちの第1段。
元の補正レイヤーの分岐を正とし、`930b6f90f`のソースから判断を抽出した。
ループアニメの3件を個別に先行修正する方法は採らず、まず補正レイヤーだけを共通判断へ接続する。
`src/ui_loop_anim.rs`と配下は変更していない。第2段の本番canvas経路の回帰も今回は追加しない。
今回差分のRustテスト・ビルドは未実行で、統括へ引き継ぐ。

### 抽出した関数と元の分岐との対応

関数は`src/mask_edit/input.rs`、表のテストは`src/mask_edit/input_tests.rs`。
Appを受け取らず、既存のTool/Target列挙値・マスク・当たり判定などの値から判断を返す。
`MaskPressInput`は1回の押下中だけの問い合わせの回答で、永続するAppの状態ではない。

| 元の補正レイヤーの分岐 | 共通関数 | 保持した条件・順序 |
| --- | --- | --- |
| pointerのprimary press | `mask_press_action` | 修復点pick→特定色pick→RGB pick→マスクのgradient handle→効果range作成→tilt handle→効果gradient handle→効果center→対象に応じた分岐 |
| 対象ありの押下 | 同上 | バケツは図形hit testより前。図形handleはSelect以外でも優先。本体はSelectだけがドラッグ。Selectで空振りなら選択解除。それ以外は道具開始へ |
| 道具ごとの開始 | `mask_tool_start` | 通常／境界／隙間補完の筆、囲み、多角形、5種類の図形、Select／Bucketの空処理。図形が編集受付後の再取得で消えた場合も、元どおり現在の道具へフォールスルー |
| 対象なしの押下 | `mask_source_press` | カラーのスポイト、領域の切替、未初期化の線形／円形の作成。道具に依存しない |
| gradient作成待ちの判定 | `mask_gradient_creation_pending` | 線形／円形の未初期化だけtrue。既存wrapperと全呼出元を保持 |
| パネルの対象切替 | `mask_target_switch_cleanup` | 変更時に確定→図形選択解除。点列と図形作成端点を消さない |
| パネル／shortcutの道具切替 | `mask_tool_switch_cleanup` | 変更時に確定→点列・作成端点の破棄。図形選択を外さない。同じ道具では確定しない |
| Space panを試す前の判定 | `mask_space_pan_allowed` | 筆・図形drag・gradient drag・図形start・点列がどれも無いときだけ。端点endだけではブロックしない |
| 捕捉済みpointerの配送 | `mask_pointer_capture` | 筆→gradient。downでなくても、捕捉があれば後続の押下へ渡さない |
| ドラッグ継続 | `mask_continuation` | 図形dragが先。対象あり＋down＋新規pressでないときだけ囲み／図形作成を継続。多角形は押下ごとの頂点追加のまま |
| 画像外の効果handle | `mask_outside_effect_handle_press` | primary pressかつ特定色／RGB／修復点pick無し。効果handleだけを扱う既存の外側条件はAppに保持 |
| gesture終了 | `mask_gesture_finish` | 図形drag確定が最優先→対象ありの囲み／図形端点をtake→筆・gradient確定。短い囲みでも点列をtakeし、未成立図形でも両端点をtakeする |
| 多角形の右押下／塗れる頂点数 | `mask_polygon_secondary_press` / `mask_polygon_can_fill` | Polygonの右押下は対象無しでも後続へ渡さない。対象ありなら3点未満でも点列をtake。塗りは3点以上。左押下の先頭点による閉じ方とrelease時の囲みも同じ頂点数条件 |
| 多角形の確定shortcut | `mask_polygon_confirm_allowed` | Polygonかつ3点以上のときだけ、既存のowner／対象取得と確定へ進む |
| 境界筆のCtrl | `mask_brush_tool` | 境界筆＋Ctrlだけ通常筆の描画へ。Ctrlの取得は既存FSのOS直読みのまま |
| FSの頂点戻し | `mask_polygon_vertex_undo_key` | 道具がPolygonかつ途中の点があるときだけ頂点戻しのキーを返す。FSが文書履歴より先にconsumeする。文書Redo／Undoのキーと順序は扱わない |

押下は`resolve_local_adjust_mask_press`が共通関数から必要なprobeを受け、元と同じ順で
既存hit testを呼ぶ。最初に当たった時点で後段を調べない。結果を得てから既存の編集処理を実行する。
図形・gradientの作成／drag、サンプルの取得、取消・保存・Undo・cursor・repaintの処理本体は元のまま。
元の順序や条件を変える必要がある箇所は見つかっていない。

対象と道具が同じフレームで変わる場合、対象側の確定→選択解除→道具側の確定→点列／端点破棄の
順（確定は2回呼ぶ）も維持した。新しい対象を代入してから対象切替の確定をし、道具は確定後に代入する。
アプリ全体の文書履歴は`undo_ops::handle_meta_undo_keys`が所有し、元の直接consume
（`MetaRedo`→`Action(UndoLastAction)`）を保持する。`mask_edit`は文書Undo／Redoを知らない。
FSでは頂点戻しが未一致のときだけ既存の文書履歴処理へ進む。
book append優先・tag worker待ち・Undo/Redoの適用順は変更していない。

### App側に残した箇所・第2段で表に照合する境界

| 箇所 | 残す理由と第2段で確認する内容 |
| --- | --- |
| `handle_local_adjust_canvas_input`の入口・blocked時のterminal Cancel、panel遮蔽、画像内外の座標変換、図形／gradient／effect hit testの幾何 | FSの表示transformとAppの現在レイヤーを読む。幾何の実装は移さず、押下ではprobeへの回答だけを渡す。画像外の効果radiusだけunclampedになる経路も保持 |
| hoverのcursor分岐 | 選択図形と実際のvector shapeを再取得してcursorを決める経路。Select図形→mask gradient→編集可能／pick→効果range作成→効果handleの順をApp側に残した。第2段の分岐対応表で別途照合する |
| Space pan／scrubの実効キー取得と`handle_overlay_space_pan_drag` | 入力の所有権、panの捕捉と移動はAppに依存する。共通化は既存gestureと競合しない条件まで |
| OSからのCtrl、キーボードpermit、native/eguiのconsume | FS viewportのstale Ctrlを混ぜない処理とキー所有権の実装を保持。共通判断には取得済みの値を渡す |
| 修復点／特定色／RGBのpick実行 | 効果固有のtarget・sample radius・設定更新・通知。優先順だけ共通化した |
| `begin_local_adjust_pointer_edit`前後のowner捕捉と図形の再検証 | 安定したページownerとbefore snapshotを必要とする。選択後の図形が無ければ道具開始へ落ちる順も維持 |
| `commit_local_adjust_pending_edits` / `fold_local_adjust_edit_state` | 純粋な振り分けではなく、キー→図形→gradient→筆の実保存と孤立beforeの掃除を順に実行する所有者。切替から呼ぶかの判断だけを共通化。関数本体は変更なし |
| `cancel_local_adjust_canvas_edit_from_shortcut` | ownerごとのbefore復元と遅延render取消。`had_edit`のOR中にtakeがあり、単に全欄を先読み／takeすると短絡評価の副作用が変わるため移さない。関数本体は変更なし |
| global meta Undoのキー順・book append／tag待ち、レイヤー再取得・保存・texture失効 | Appの共有履歴と非同期所有者に依存する。文書Redo→Undoのキー順も`undo_ops`側に保持し、共通判断へ出さない |

### 追加テスト・検証の引継ぎ

追加は`mask_edit::input::tests`の以下10件。既存テストの期待値・比較内容は変更せず、削除も無し。

- `press_app_picks_precede_all_mask_and_effect_handles_in_released_order`
- `press_requests_only_the_next_hit_test_and_stops_at_the_first_hit`
- `hidden_effect_handles_are_not_probed_and_bucket_precedes_vector_hit_testing`
- `vector_handles_bodies_misses_and_tool_starts_match_released_table`
- `no_edit_target_uses_color_region_or_gradient_creation_independently_of_tool`
- `target_and_tool_switch_cleanup_preserves_their_different_released_semantics`
- `space_pan_capture_and_outside_handle_press_match_released_gates`
- `continuation_and_release_preserve_vector_lasso_and_shape_priority`
- `polygon_close_fill_and_ctrl_edge_brush_follow_released_conditions`
- `polygon_vertex_undo_is_owned_only_with_pending_polygon_points`

全12道具、全対象の切替、pickの重複、handle probeの順、図形のbody／handle／空振り、
対象なしのカラー／領域／gradient、panを阻む保留、down／pressと点列／端点、Ctrl、
道具・途中の点の数による頂点Undoの所有を表で検査する。期待値は上記HEADの補正レイヤーの元の分岐から導いた。

静的確認では主要11分岐の編集処理本体の空白除去後のトークン一致と、確定・取消・foldの関数本体の
一致を変更前HEADと照合した。ループアニメのソースに差分が無いことも確認した。
直接rustfmtの整形とcheck、git diffの空白検査、UI glyph検査は成功した。cargo・アプリ起動・コミットは実行していない。
これらはRustのコンパイル／実行結果の代わりにはしない。

統括が流すnextest filter（`shape_undo_investigation_tests`は本番`handle_fs_key_input`も通る）:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/mask_edit::|undo_ops::/) | test(/ui_adjustment_panel::(local_adjust_segmentation_tests|local_adjust_canvas_edit_contract_tests|mask_bucket_1673_tests|click_timing_1679_tests|shape_undo_investigation_tests)::/) | test(/keymap::tests::.*(history|redo)|keyboard_input::tests::.*history/) | test(/overflow_same_pass_local_adjust_entry|edit_preview_hold_rejects_polygon/)'
```

変更ファイル: `src/mask_edit/{mod,input,input_tests}.rs`、`src/ui_adjustment_panel.rs`、
`src/ui_fullscreen.rs`、本記録、設計書§23、architecture-overview、
preset-and-adjustment、keymap-spec、README。`src/undo_ops.rs`は持ち主修正で変更前HEADと同じコードへ戻した。第2段のコード変更・検証・レビューは未実施。

統括の実行で、第1段の関連646件成功が報告された（以下の持ち主修正より前）。
統括の指示により、文書Undo／Redoのキーを返す`MaskHistoryKeys`と`document`を削除し、
`mask_polygon_vertex_undo_key`だけを残した。FS呼出しと表テスト・本一覧を合わせ、
頂点戻し→既存文書履歴の処理順は維持した。この追修正のRustテストは統括へ引き継ぐ。


## 入力判断の共通化・第2段 (2026-12-15、実行検証待ち)

第1段は統括から補正レイヤー側の関連851件成功、`4d971ec25`でのコミットが報告された。
第2段着手時の同HEADは作業ツリーに変更無し。今回のcargo・アプリ起動・コミット・ブランチ切替は行っていない。
以下はコード照合と実装の記録であり、追加したRustテストの成功やレビューの受領を意味しない。

### 共通判断への接続とP2の修正

- `mask::resolve_press`が`mask_press_action`からprobeを受け、mask gradient→対象ありBucket→shape→道具／sourceの順を共有する。
  修復点・特定色・RGBのpickと補正効果のhandleはfalse。shapeはvector_editのhandleと逆順body判定を使う。
  未初期化gradientの作成もsource actionで配送し、bucket／polygonからスポイト・handleを横取りしない。
- `Editing::mask_ui_changed`とLa tool shortcutは共通のtarget／tool cleanupへ接続した。
  対象変更時のselected_shapeを外し、toolだけの変更では選択を保持する。同一toolへのキーでは中断しない。
- pan開始・筆／gradient捕捉・囲み／図形／vectorの継続・Polygonのsecondary／最小点数／確定・Ctrl境界筆・頂点戻しも共通判断を呼ぶ。
  頂点戻しは文書履歴キーとtoolの変更より前。文書Redo／Undoのキーはセッション側が所有し、mask_editへ移さない。
- 共通`mask_gesture_end`と`mask_interruption_cleanup`を追加した。正常releaseは囲み／図形を確定する。
  中断は既に適用した筆・vector・gradientを確定し、未完の囲み／図形作成は捨てる。明示Escはworkの取消。
  座標無しreleaseをCancelにし、focusの途中の変化・修飾キー・最終move→releaseを補正側の順に合わせた。

### 第2段の分岐対応表 (b)

第1段の「App側に残した箇所」について、押下の各分岐・幾何・hover・終端・選択とキーの対応を列挙する。
「一致」は同じ入力での対象選択とmask結果の条件をコードで照合したことを示す。実行検証は統括待ち。
「対象外」は補正レイヤーの効果・FS・ページ／DB／global履歴の所有境界であり、対応する機能をループへ追加しない。

| 補正レイヤーの分岐 | 補正側 | ループ側 | 判定 | 対応と修正 |
| --- | --- | --- | --- | --- |
| Space／scrubの実効割当を読む | `src/ui_adjustment_panel.rs:12527` | `src/ui_loop_anim.rs:1725` | 一致 | LaSpacePan／LaScrubZoomHoldの実効key_held_action。保持・解除に従う。 |
| 描画中はSpace panを開始しない | `src/ui_adjustment_panel.rs:12531` | `src/ui_loop_anim.rs:1725` | 一致 | 筆・vector・gradient・図形start・点列を共通判断へ渡す。 |
| panelを押したときはcanvasを開始しない | `src/ui_adjustment_panel.rs:12515` | `src/ui_loop_anim.rs:1811` | 一致 | ROOTの固定canvas矩形と画像内判定で入口を分ける。FSパネルの寸法は使わない。 |
| 捕捉済みの筆が最優先 | `src/ui_adjustment_panel.rs:12562` | `src/ui_loop_anim/mask.rs:620` | 一致 | 共通mask_pointer_capture。押下時のtool／paint／seedを保持。 |
| 筆の移動／修飾キーで線分を追加 | `src/ui_adjustment_panel.rs:12580` | `src/ui_loop_anim/mask.rs:315` | 一致 | 半径は現在値。Ctrlだけ共通mask_brush_toolで通常筆へ切替。 |
| FS stale CtrlをOSから読む | `src/ui_adjustment_panel.rs:12555` | `src/ui_loop_anim.rs:1949` | 対象外（FS固有） | FSのOS直読みは補正側へ保持。ROOTセッションは順序付きイベントのCtrlを判断へ渡す。 |
| gradient捕捉は後続の道具へ渡さない | `src/ui_adjustment_panel.rs:12591` | `src/ui_loop_anim/mask.rs:600` | 一致 | 捕捉の優先順は共通。gradient／作成の式は補正側と同じ。 |
| 効果の円形radiusだけunclamped | `src/ui_adjustment_panel.rs:12598` | `src/ui_loop_anim/mask.rs:358` | 対象外 | ループに補正効果のradius handleは無い。 |
| vectorのdrag継続が先 | `src/ui_adjustment_panel.rs:12658` | `src/ui_loop_anim/mask.rs:607` | 一致 | vector_edit::apply_dragと同じ修飾キー、work-pixel座標。 |
| 囲み継続はdownかつ新規press以外 | `src/ui_adjustment_panel.rs:12673` | `src/ui_loop_anim/mask.rs:628` | 一致 | 共通判断。最初の頂点をpressで重ねて追加しない。 |
| 図形作成の端点更新も新規pressを除く | `src/ui_adjustment_panel.rs:12680` | `src/ui_loop_anim/mask.rs:631` | 一致 | 共通判断。正常releaseまで確定しない。 |
| 位置の無い入力を道具へ配送しない | `src/ui_adjustment_panel.rs:12691` | `src/ui_loop_anim.rs:1811` | 一致 | 位置無しreleaseは先にCancelへ変換する。 |
| 画像外ではマスクhandleを新規開始しない | `src/ui_adjustment_panel.rs:12699` | `src/ui_loop_anim.rs:1811` | 一致 | 捕捉済みmoveはclampして継続。画像外で新規pressは受けない。 |
| 画像外の補正効果handle | `src/ui_adjustment_panel.rs:12713` | `src/ui_loop_anim/mask.rs:358` | 対象外 | 該当する効果handleを持たない。 |
| Polygonのsecondaryは他の道具へ落とさない | `src/ui_adjustment_panel.rs:12759` | `src/ui_loop_anim.rs:1811` | 一致 | 対象ありなら3点未満でもtake、3点以上を同期fill。対象無しならtakeせず終了。 |
| RepairPick | `src/ui_adjustment_panel.rs:12781` | `src/ui_loop_anim/mask.rs:355` | 対象外 | 修復点のpick無し。 |
| SelectiveColorPick | `src/ui_adjustment_panel.rs:12804` | `src/ui_loop_anim/mask.rs:356` | 対象外 | 特定色効果のpick無し。 |
| RgbPick | `src/ui_adjustment_panel.rs:12829` | `src/ui_loop_anim/mask.rs:357` | 対象外 | 補正効果RGBのpick無し。 |
| mask gradient handleが道具より先 | `src/ui_adjustment_panel.rs:12876` | `src/ui_loop_anim/mask.rs:376` | 一致 | initializedを確認。線形はend→start、円形はouter X/Y→inner X/Y→center。 |
| EffectRangeCreation | `src/ui_adjustment_panel.rs:12897` | `src/ui_loop_anim/mask.rs:358` | 対象外 | 補正効果固有のhandle／作成はfalse。共通policyはprobeしない。 |
| TiltShiftHandle | `src/ui_adjustment_panel.rs:12915` | `src/ui_loop_anim/mask.rs:358` | 対象外 | 補正効果固有のhandle／作成はfalse。共通policyはprobeしない。 |
| EffectGradientHandle | `src/ui_adjustment_panel.rs:12934` | `src/ui_loop_anim/mask.rs:358` | 対象外 | 補正効果固有のhandle／作成はfalse。共通policyはprobeしない。 |
| EffectCenter | `src/ui_adjustment_panel.rs:12953` | `src/ui_loop_anim/mask.rs:358` | 対象外 | 補正効果固有のhandle／作成はfalse。共通policyはprobeしない。 |
| 対象ありBucketはvector hitより先 | `src/ui_adjustment_panel.rs:12974` | `src/ui_loop_anim.rs:1920` | 一致 | 共通policyによりmask gradientの後、shape probeの前。 |
| 選択済み図形のhandle→全図形のbody逆順 | `src/ui_adjustment_panel.rs:12024` | `src/ui_loop_anim/mask.rs:435` | 一致 | vector_editの同じlayout／hit_test／body判定。 |
| handleは全道具、bodyはSelectだけdrag | `src/ui_adjustment_panel.rs:12982` | `src/ui_loop_anim/mask.rs:538` | 一致 | mask_press_actionの結果だけで開始。Bucketの先行は保持。 |
| 図形を編集受付後に再取得する | `src/ui_adjustment_panel.rs:12994` | `src/ui_loop_anim/mask.rs:540` | 対象外（所有境界） | 補正側はページownerを取り再検証。ループは同じ不変docのArcから同期取得。間に文書変更は無い。 |
| Selectで空振りなら選択解除 | `src/ui_adjustment_panel.rs:13019` | `src/ui_loop_anim/mask.rs:553` | 一致 | 共通policy。別の対象の同indexへ持ち越さない。 |
| 筆の開始時にtool／paint／seedを捕捉 | `src/ui_adjustment_panel.rs:13037` | `src/ui_loop_anim/mask.rs:572` | 一致 | brush／edge／gapの開始分類はmask_tool_start。seedは境界筆だけ。 |
| 囲みの開始で最初の点を保持 | `src/ui_adjustment_panel.rs:13065` | `src/ui_loop_anim/mask.rs:561` | 一致 | 頂点を持つwork gesture。途中ではfillしない。 |
| 多角形候補点・Ctrl・先頭点による閉じ方 | `src/ui_adjustment_panel.rs:13075` | `src/ui_loop_anim/mask.rs:1198` | 一致 | 同じsnap／edge／ink／gapを渡し、閉じる最小点数も共通。 |
| 図形の開始・制約・作成 | `src/ui_adjustment_panel.rs:13105` | `src/ui_loop_anim/mask.rs:564` | 一致 | 正常release時に共通make_local_adjust_shape。previewも同じvector outline。 |
| 対象なしColorRangeは道具によらずスポイト | `src/ui_adjustment_panel.rs:13116` | `src/ui_loop_anim.rs:1969` | 一致 | round座標、Color32の格納RGB。mask_source_pressの結果で配送。 |
| 対象なしSegmentationはregionの印を変更 | `src/ui_adjustment_panel.rs:13141` | `src/ui_loop_anim.rs:1962` | 一致 | 同じ正規化座標とround。0ラベル／既存の同値は変更しない。 |
| 未初期化線形は道具によらず作成 | `src/ui_adjustment_panel.rs:13150` | `src/ui_loop_anim/mask.rs:536` | 一致 | pressをstart、現在値をendにしてinitialized。 |
| 未初期化円形は道具によらず作成 | `src/ui_adjustment_panel.rs:13167` | `src/ui_loop_anim/mask.rs:653` | 一致 | 中心はpress、半径hypotの下限0.001、内半径0.45と上限処理を一致。 |
| hover: Selectの図形cursorが先 | `src/ui_adjustment_panel.rs:13186` | `src/ui_loop_anim/mask.rs:494` | 一致 | 実shapeから共通cursor_icon_for。drag継続はGrabbing。 |
| hover: mask gradientはGrab | `src/ui_adjustment_panel.rs:13216` | `src/ui_loop_anim/mask.rs:499` | 一致 | 選択図形の次。 |
| hover: 編集対象／Color／Region／作成待ちはCrosshair | `src/ui_adjustment_panel.rs:13230` | `src/ui_loop_anim/mask.rs:503` | 一致 | 対象の有無とsource action。筆の円は筆系だけ。 |
| hover: 効果range／handle | `src/ui_adjustment_panel.rs:13256` | `src/ui_loop_anim/mask.rs:358` | 対象外 | 該当効果無し。 |
| release: vectorの確定が先 | `src/ui_adjustment_panel.rs:12453` | `src/ui_loop_anim/mask.rs:717` | 一致 | Releasedなら共通mask_gesture_finish、Interruptedなら構築をfillしない。 |
| release: 短い囲みでもtake、3点以上だけfill | `src/ui_adjustment_panel.rs:12468` | `src/ui_loop_anim/mask.rs:732` | 一致 | 未成立なら履歴無し。 |
| release: 両端点をtakeして図形作成 | `src/ui_adjustment_panel.rs:12476` | `src/ui_loop_anim/mask.rs:742` | 一致 | 退化図形はmake_local_adjust_shapeの結果に従う。 |
| 中断: appliedだけ確定し未完構築を捨てる | `src/ui_adjustment_panel.rs:15512` | `src/ui_loop_anim.rs:1811` | 一致 | PointerGone／focus喪失／座標無しrelease／道具変更／close。Escの取消と区別。 |
| 明示Esc: key編集は確定、pointer編集はbeforeへ | `src/ui_adjustment_panel.rs:11682` | `src/ui_loop_anim.rs:2390` | 一致 | ループは独立workを捨て、doc／revision／履歴と既存pending previewを保持。 |
| fold: 点列・端点・選択を外す | `src/ui_adjustment_panel.rs:12175` | `src/ui_loop_anim.rs:642` | 一致 | マスク編集OFFで共通cleanup(true)。Delete／Confirmもactiveで保護。 |
| 同じフレームの最終move→release | `src/app/canvas_gesture.rs:273` | `src/ui_loop_anim/canvas_input.rs:124` | 一致 | 正常releaseだけ最終位置を加えてから確定する。 |
| 座標無しreleaseはCancel | `src/app/canvas_gesture.rs:215` | `src/ui_loop_anim/canvas_input.rs:124` | 一致 | 最後の保存位置から架空のreleaseを作らない。 |
| focusはイベントの途中の変化を順に扱う | `src/app/canvas_gesture.rs:191` | `src/ui_loop_anim/canvas_input.rs:124` | 一致 | 最終raw_focusedだけで先行moveを捨てない。 |
| 押したownerが移動とreleaseを所有、同frameは1回 | `src/app/canvas_gesture.rs:157` | `src/ui_loop_anim/canvas_input.rs:124` | 一致 | 補正側はcontext/page/tool、ループはsession内slot/tool/target。 |
| 入力無しheld frameでも修飾キーを反映 | `src/app/canvas_gesture.rs:309` | `src/ui_loop_anim/canvas_input.rs:124` | 一致 | 共通の順序付きサンプルに合わせMove／Hoverを作る。 |
| 対象切替: 確定→選択解除、点列は保持 | `src/ui_adjustment_panel.rs:15400` | `src/ui_loop_anim.rs:638` | 一致 | 共通判断。図形indexを別planeへ持ち越さない。 |
| 道具切替: 変更時だけ確定→点列破棄、選択は保持 | `src/ui_adjustment_panel.rs:10937` | `src/ui_loop_anim.rs:2309` | 一致 | panelとLa shortcutを同じcleanupへ。同一toolでは打切らない。 |
| mask種類変更: source対象へ戻し選択解除 | `src/ui_adjustment_panel.rs:14073` | `src/ui_loop_anim.rs:1525` | 一致 | 共通effective_target(None)から新sourceの編集対象を得る。 |
| 塗る／消す: 進行中の筆はpress時のpaintを保持 | `src/ui_fullscreen.rs:39079` | `src/ui_loop_anim.rs:2320` | 一致 | ショートカットで筆を打ち切らない。囲み／図形作成はrelease時のpaint。 |
| region sourceの追加／解除ボタン | `src/ui_adjustment_panel.rs:8499` | `src/ui_loop_anim/mask.rs:1013` | 一致 | 元の範囲でも塗る／消すを表示する。 |
| 頂点戻しは文書Undoより先 | `src/ui_fullscreen.rs:39046` | `src/ui_loop_anim.rs:2293` | 一致 | toolと点数の判断は共有。未確定点を持つPolygonはpress保持中でも頂点戻しを先に消費。 |
| 文書Redo→実効割当Undo、permitはAppの所有 | `src/undo_ops.rs:376` | `src/ui_loop_anim.rs:2351` | 一致 | mask_editは文書キーを知らない。ループは設計§5.2に従いdrag中の文書履歴を拒否。 |
| Undo/Redoの点列・端点を捨て、layer選択を範囲内へ | `src/undo_ops.rs:202` | `src/ui_loop_anim.rs:649` | 一致 | ループはstable IDを検証し、消えたIDは旧indexをclamp。選択図形・path・捕捉も退役。 |
| ページownerとstable保存先の取得 | `src/ui_adjustment_panel.rs:12243` | `src/ui_loop_anim/mask.rs:569` | 対象外（所有境界） | ループはsessionのArc<Doc>とslotが所有者。ページ切替／DB保存は無い。 |
| 効果固有pickのsample radius／通知 | `src/ui_adjustment_panel.rs:12847` | `src/ui_loop_anim/mask.rs:357` | 対象外 | ループのカラー範囲スポイトは半径0。補正効果pickの更新と通知は対象外。 |
| global Undoのbook append／tag待ち | `src/undo_ops.rs:383` | `src/ui_loop_anim.rs:2379` | 対象外（所有境界） | 独立セッション履歴はApp-globalのbook/tagを変更しない。 |
| 実保存と孤立beforeの掃除 | `src/ui_adjustment_panel.rs:12140` | `src/ui_loop_anim.rs:753` | 対象外（所有境界） | ループのbefore/workは一つのstrokeが所有。孤立before欄とDB保存処理を追加しない。 |
| 入力blocked／AI・子画面の所有 | `src/ui_adjustment_panel.rs:12255` | `src/ui_loop_anim.rs:2285` | 対象外（状態所有） | ループはLoading／MaskJobPendingを型で分離。Editingのcanvas・キーへ配送しない。 |
| 現在の素材とmask寸法を揃えてから入力 | `src/ui_adjustment_panel.rs:12313` | `src/ui_loop_anim.rs:563` | 対象外（状態所有） | ループは素材準備後にEditingへ入り、work寸法はセッション中固定。各targetはB1のprepareを使う。 |
| keyboard所有権／popup／文字・数値・IME | `src/keyboard_input.rs:477` | `src/ui_loop_anim.rs:2282` | 一致 | Appの所有権とpermitを保ち、loopのpopup／文字・数値保護を先に判定。数値wrapperは変更しない。 |
| Space panの開始座標と絶対delta | `src/ui_fullscreen.rs:16818` | `src/ui_loop_anim.rs:1725` | 一致 | pressの座標とpanを捕捉し、現在位置との差を加える。押下前の移動をdeltaへ混ぜない。 |
| pan／scrubのchord解除とprimary所有 | `src/ui_fullscreen.rs:16799` | `src/ui_loop_anim.rs:1726` | 一致 | chord解除後は移動を止め、離上まで別の道具へ渡さない。Spaceの短い押下にも戻さない。 |
| scrubの閾値・倍率・pivot保存 | `src/ui_fullscreen.rs:17013` | `src/ui_loop_anim.rs:1726` | 一致（範囲はcanvas固有） | 4pt・100ptで2倍・押下点の固定を一致。FSのzoom owner／pan制限は対象外、work canvasの0.1〜16倍を保持。 |
| 旧Release／Cancel→新Pressを同一frameで処理 | `src/app/canvas_gesture.rs:327`・`src/ui_adjustment_panel.rs:12353` | `src/ui_loop_anim.rs:1811`・`src/ui_loop_anim/canvas_input.rs:124` | 一致（P2修正） | 終端は入力列の位置で旧payloadだけを確定／破棄。文書cleanupは捕捉を消さず、後続Pressを保持。pan／zoom／rippleにも同じ順を適用。 |
| view変更後のPressの画像内判定と捕捉 | `src/ui_adjustment_panel.rs:12346`・`src/ui_adjustment_panel.rs:12699` | `src/ui_loop_anim.rs:1737`・`src/ui_loop_anim/canvas_input.rs:124` | 差（ループ修正、補正側は後続課題） | collectで画像矩形を先取りせず、先行sample配送後の変換でPressを受理して捕捉。補正側のcollectはpanel除外だけだが、配送へ渡すtransformは固定。 |
| パン／ズームの保持キー | `src/ui_adjustment_panel.rs:12527` | `src/ui_loop_anim/canvas_input.rs:70` | 一致（設計担当の決定） | 補正側と同じフレーム単位の実効KeyHold。同一frameのキーedgeとpointerの前後は扱わない。まれな同居の順序を追うため物理slotの区別を再実装せず、状態の組合せを増やさない。 |

### preview・履歴・noticeの修正

- dirtyは同じstroke内の移動をunionし、event loopの後に1回だけsyncする。release／Cancelで
  strokeを終える場合はその直前にsyncし、終えた後は重ねてsyncしない。ドラッグ中の評価とtexture更新はdirty矩形のみ。
- previewの初期内容は有効な同層の保留からGPU copyする。保留が無いときは、`uploads.is_current(revision)`の
  residentだけをコピーする。未適用なら`stroke.before`の同層を`evaluate_mask`で全体評価して1回書く。
  矩形外は押下時の評価済みの値（拡張・ぼかし込み）を保持し、dirty矩形だけを現在のworkのbefore_expand値で更新する。
  全体評価は初期baseの補完だけで、毎フレームではない。統括指示の全体評価案をUIで行う実装を選んだため、
  初回のコストは未計測であり、`loop_anim/stroke_base`のpixels／msを記録して確認できるようにした。
- 非strokeのadoptでは、maskが変わった層または消えたslotのpending previewだけを外す。
  他の層の保留は継続し、各層の適用時に外す既存のretire条件も維持する。vector／gradient確定も旧pendingを外す。
- `LoopAnimPreview`はbind groupの再作成に使うDeviceハンドルを保持する。`Editing::refresh_previews`で
  採用・取消・Undo/Redo・削除・closeの時点で描画側のmapとbind groupも更新し、次の描画まで古いR8を持ち越さない。
  `stroke_vram_bytes`はstroke・pending・previewの全所有先をArcの同一性で重複除外して数える。
  Remoteのtailへ移す前に全stroke previewを外し、gpu／drawの会計は終端まで保つ。
- uniform未到着／effect無しの層は、continue前にmask selectorを`-1`（constant 0）へ初期化する。
  Freezeのuniform未到着も同じくmask無し。未書込slice 0や別層のmaskを表示しない。
- 文書Undo/Redo後に選択IDを検証し、消えたIDは旧indexを新layer数へclampする。
  点列・作成端点・選択図形・pointer捕捉・path／ripple drag／view dragを外し、GPU previewも退役させる。
- AI結果の採用成功時はnoticeを消す。筆の成功も既存バケツ／多角形の成功と同じ扱いにし、失敗理由を残さない。

### 比較して判断した3件

| 項目 | 補正レイヤーで確認したコード | 結果とループ側 |
| --- | --- | --- |
| regionの元の範囲の塗る／消す | `draw_local_mask_editor`のSegmentationは描画targetが無くても「追加／解除」を出す（上表の参照位置） | 同じ状態に「塗る／消す」を表示した |
| スライダー／handleの最終move＋release | canvas handleはbeforeを保持し`persist_local_adjust_canvas_drag`等で1手。補正レイヤー個別parameterは`apply_local_adjust_panel_actions`のupdate_layer→`set_local_adjust_layers_for_idx_with_undo`で各変更を記録し、全スライダー共通の1drag集約ではない | handleは1手へ一致。ループのスライダーは設計§5.2の1drag1手を保持し、保留beforeとreleaseの最終変更を同じ履歴に記録する。補正側のparameter履歴の粒度は変更していない |
| マスク編集OFF | 対応する補正editor終了は`fold_local_adjust_edit_state`が適用済みを確定し、点列・端点・選択を外す | 同じcleanupを行い、OFF中のLaConfirmPolygon／LaDeleteShapeによる変更も防止した |

### テストと静的確認

追加の回帰は本番`canvas`／`canvas_shortcuts`へegui入力を渡す。target／OFF／regionのwidgetも
実際の`mask::tool_panel`を描き、productionのcleanupとcanvasへ通す。テスト側にtool別の配送を置かない。
既存の`bitmap_tools_choose_the_same_target_and_result_as_released_canvas_input`も本番canvasへ変更した。
比較するsource／override／選択／effective target／評価結果と、全不一致を集めて最後にassertする形を維持する。
座標・開始／頂点／確定の観測も残す。GPUを使うため同テストを`mask_tests::gpu_tests`へ移した。
CPUのstroke COW・マスク評価・計測テストは維持し、fixtureの追加されたtool／paint欄だけを合わせた。

追加テスト（GPUはすべてgpu_testsモジュール内）:

`src/mask_edit/input_tests.rs`:

- `interrupted_gestures_keep_applied_edits_without_filling_outlines`
- `interruption_and_fold_clear_unfinished_geometry_after_committing`

`src/ui_loop_anim/canvas_tests.rs`:

- `target_switch_widget_clears_shape_before_actual_delete_and_drag`
- `mask_edit_off_widget_discards_outline_and_blocks_delete_and_confirm`
- `region_base_widget_exposes_paint_and_erase_like_released_editor`
- `actual_canvas_effect_handle_final_move_and_release_are_one_history_step`
- `actual_canvas_previews_are_released_before_remote_tail_retains_gpu`
- `actual_canvas_picker_and_gradient_handles_precede_bucket_and_polygon`
- `actual_canvas_polygon_ctrl_z_pops_vertex_before_document_history`
- `actual_canvas_paint_shortcut_keeps_captured_brush_mode_until_release`
- `actual_canvas_ctrl_edge_brush_uses_the_shared_normal_brush_decision`
- `actual_canvas_interruptions_discard_construction_but_commit_brush`
- `actual_canvas_unions_all_moves_before_one_dirty_upload`
- `actual_canvas_space_pan_uses_press_origin_and_stops_when_chord_is_released`
- `actual_modal_same_frame_space_pan_and_release_never_arms_playback`
- `actual_canvas_preview_starts_from_before_and_nonstroke_edits_retire_it`
- `actual_canvas_preview_keeps_before_feather_outside_the_dirty_rectangle`
- `actual_canvas_preview_accounting_and_escape_drop_only_live_work`
- `actual_canvas_undo_redo_reconciles_selected_slot_and_transient_ui`
- `successful_mask_job_clears_previous_cancel_or_failure_notice`

`src/loop_anim/render.rs`:

- `missing_uniform_or_effect_overlay_never_samples_slice_zero`

初期化したR8の実readbackを比較し、反転・worker未適用・非stroke変更・続けた筆・dirty外のfeatherを検査する。
会計は描画側だけが持つtextureも含め、Escは前のpendingを保持してlive workだけを外し、Remote tailでは
R8を外した後もgpu／drawの会計が残ることを検査する。strokeのsyncはtest用の矩形記録で回数とunion範囲を調べる。
Space panは押下前の移動を含めず、chord解除で止めること、同一frameのSpace押下＋pan＋離上で
再生へ誤配送しないことを検査する。WindowsのKeyHoldは既存のfake keyboardへ同じSpaceのedgeを渡す。

統括が流すfilter:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ui_loop_anim::|loop_anim::|mask_edit::/) | test(/ui_adjustment_panel::(local_adjust_segmentation_tests|local_adjust_canvas_edit_contract_tests|mask_bucket_1673_tests|click_timing_1679_tests|shape_undo_investigation_tests)::/)'
```

静的確認は変更Rustのstandalone `rustfmt --check`、`git diff --check`、UI glyph検査が成功した。
既存の共通判断17関数の本体と補正レイヤー／FS／undo_opsのソースが未変更であることも確認した。
第1段の補正側851件成功はそのHEADの証拠として保持する。第2段の初回実行は統括から
1741件中1739件成功、Space panの追加2件失敗が報告された。以下のテスト準備修正後の再実行と
大きなwork画像での初期base評価時間は統括待ち。cargo・製品起動・コミットは実行していない。
独立レビューを受けたとは記録しない。detachedの述語・viewport経路・RemoteのIPC型と版は変更していない。


### 第2段・Space panテストの準備修正 (2026-12-15)

- 初回失敗2件は、本番のSpace panの差ではなく、`canvas_tests::space_level`が疑似キーをenqueueするだけで
  timelineをarmせず、foreground HWND／viewportも登録していなかったことが原因。
  `key_input.rs:2857`はdisarmedなら処理せず、WindowsのKeyHoldが読む物理Spaceはfalseのままだった。
- 両テストの開始時に`arm_test_synthetic_input`を追加した。補正側の既存
  `click_timing_1679_tests.rs:880`と同じ準備。helperには、edgeを反映した直後の物理Spaceが
  要求した押下／離上と一致するassertを加えた。pan量・stroke無し・再生しない期待値は変更していない。
- 補正側は`ui_adjustment_panel.rs:12527`でLaSpacePanの実効KeyHoldを読み、`:12532`から
  view handlerへ渡す。`ui_fullscreen.rs:16818`で押下位置を保持し、`:16822`で移動差を適用する。
  同一frameのpress→move→releaseも`app/canvas_gesture.rs:259`で最終Move→Releaseへ配送するため、
  Spaceを保持したままの60×30ptのpanというテストの前提は一致する。本番のcanvasは変更しなかった。
- 今回の追修正は`canvas_tests.rs`と本記録だけ。再実行は統括が担当し、成功とはまだ記録しない。


### 552d718f3へのP2・終端と次のstrokeの所有 (2026-12-15)

統括がコードで通常利用の不具合と確認した指摘に対応した。今回のコンパイル／テストは統括待ち。

- 原因は、順序付き入力の後にもフレーム全体の`released`でstrokeを終えていたことと、
  Cancelの文書cleanupが、入力解析済みの新Pressの捕捉まで消していたこと。
  `apply_mask_cleanup`は文書の確定・点列等の後始末だけを行い、captureの終端はtransportが所有する。
  明示Escのwork取消は従来の別入口で、その時点のworkと捕捉を外す。
- 補正側は`canvas_gesture.rs:327`のテストがCancel→Pressと次frameのReleaseを検査し、
  `ui_adjustment_panel.rs:12353`のループが各sampleの位置でdispatch／finishを呼ぶ。
  ループ側も同じく列内のRelease／Cancelで旧workを終え、後続のPressから新workを開始する。
  フレーム全体の離上によるstrokeの確定は撤去した。
- transportは主／中ボタンをそれぞれ捕捉し、マスクだけでなくviewと効果handleも同じ順で配送する。
  scopeはslot・tool・target・mask編集ON/OFF。変更した古いscopeは新Pressより前にCancelを返す。
  明示イベントの無いfocus喪失・ボタン保持消失も、transportの境界／列末のCancelとして扱う。
  既に適用した筆は確定し、未完の囲み／図形作成は破棄する。

同型のフレーム全体の判定の棚卸し:

| 箇所 | 元の問題 | 修正／判断 |
| --- | --- | --- |
| maskのstroke末尾 | any-releaseが新strokeにも作用 | Release／Cancelの位置で処理。末尾の一括finishを撤去 |
| Space pan・中ボタンpan・scrub zoom | any-releaseで新しいview dragも解除。最初のpress座標とframe末尾座標を混在 | 同じtransportのbutton別Press／Move／Release／Cancelへ接続。viewは自分のbuttonのsampleでだけ更新／終了 |
| ripple center handle | pressed／releasedの集約から最終位置を渡し、新しいhandleの開始と古い終端を混在 | `CanvasInput`はframe全体でなく1sampleずつ生成し、各離上でparameter履歴を確定 |
| Flow／Sway／Rippleのクリック | responseのclicked／double_clickedとframe最後のpointerを組み合わせる | vendor eguiの`released_buttons_with_click_counts`から各releaseのclickを取り、当該sampleの座標で処理。独自click timerは置かない |
| focus／!held | フレーム外の保持喪失も必要 | transportがCancelを返す。残るcanvas末尾の現在level参照はパネルparameter履歴の終了だけで、stroke／viewを終えない |
| wheel・cursor・frame stamp | wheel量と現在modifier、cursorの押下表示、同一frameの二重処理防止 | stroke終端を決めるものではないため維持。cursorのany-pressは表示だけ |

本番canvas経路の回帰を6件追加した。最初の2件は筆・囲み・矩形それぞれで、
同じ入力を同一frameに束ねた場合とframeを分けた場合の全文書・評価mask・Undoを比較する。

- `actual_canvas_release_then_press_keeps_each_stroke_and_capture`
- `actual_canvas_positionless_cancel_then_press_keeps_each_stroke_and_capture`
- `actual_canvas_old_terminal_keeps_the_next_ripple_handle_drag`
- `actual_canvas_effect_click_uses_its_release_not_the_next_press`
- `actual_canvas_old_terminal_keeps_the_next_pan_or_zoom`
- `actual_canvas_frame_external_focus_or_button_loss_interrupts_current_payload`

補正側のsource・共通判断の関数は変更しない。cargo・コミット・ブランチ切替は行っていない。


### 626bd051fへのP2・Press受理時の座標系 (2026-12-15)

この節の保持キーedge追跡は当時の実装記録。現行では下の1107935c3への設計判断により撤去した。

統括が通常利用の不具合と確認した指摘に対応した。今回のcargo／コミット／ブランチ切替は行わず、
追加テストのコンパイルと実行は統括待ち。過去の検証成功の範囲を今回の差分へ拡張しない。

- `initial_transform`によるcollect時の画像内判定を撤去した。transportを
  `canvas_input.rs`へ移し、1sampleを配送し終えてから次のraw eventを扱うcallbackへ変更した。
  Pressのcanvas内／画像内判定・view開始判断は配送側だけが行う。受理したPressについてだけ、
  callbackの戻りでtransportが捕捉を作る。拒否したPressの後に画像内へMoveしても描き始めない。
- transportのPointerOwnerは処理中だけUIから借り出し、成功／Errにかかわらず戻す。
  Cancel／Releaseは旧payloadと旧捕捉だけを終え、新しいPressを先に解析・捕捉しない。
  前回の終端の1sample単位の確定と、フレーム外のfocus／!heldによるCancelは維持した。
- wheelも順序付きsampleへ移した。所有判定はその位置までのポインタ座標、倍率／筆径は
  当該eventのmodifiersとdeltaで決める。前のPressを後ろのwheelで拒否することもない。
  受け付けたwheelの直後には保持中のポインタを新座標系で再投影し、frameを分けた場合と同じ継続を配送する。
  単位換算・軸変換は既存`wheel_input::project_wheel_event`を共用し、同関数は可視性だけを広げた。
  消費は受け付けたraw wheelのordinalだけで、後の別位置のwheelをまとめて消費しない。
- LaSpacePan／LaScrubZoomHoldのframe末尾の保持状態を先取りする箇所も修正した。
  実効chordと既存native key levelから始め、観測されたキーのedgeを巻き戻してから順に反映する。
  固定の短いSpaceが既に消費したegui Keyも、KeyHoldの状態観測に限ってraw列から使う。
  キーの再割当／解除と修飾キーを尊重し、キー操作そのものを二重実行しない。
  eguiで物理キーを一意に区別できない割当（独立したkeypad等）は変換で同一視せず、既存nativeのlevelを保つ。
  既存scrub比較テストのpointer eventも、疑似キーボードのCtrl保持と一致するmodifiersへ修正した。
  比較内容・期待値は変えていない。

同型の判定の棚卸し:

| 判定 | 結果 |
| --- | --- |
| Press／secondaryの画像内判定とcapture | 当該sampleまでのpan／zoomを使う配送側へ一本化 |
| 図形・gradientのhit、色・region・bucketの座標 | 配送時の変換と最新docから判定。collect側の画像判定を通さない |
| pan／scrubの開始・継続・終了 | 前のsampleを適用したstateから判定。保持キーは補正側と同じframe単位の実効KeyHold（下の設計判断で変更） |
| wheelのhover所有・倍率・Shift筆径 | frame末尾のhover／modifiers／合計deltaの先取りを廃止し、各event位置で適用 |
| wheel変更中の筆・囲み・handleの継続 | wheel適用直後の同じ保持位置を再投影。batchの分け方で余分なMoveが入る差を無くした |
| slot／tool／target／編集ON・export・popup・文字入力のowner | UI／shortcut側の受付境界で決まり、このcanvas配送中には切り替わらない。画像幾何の先取りとは別で維持 |
| focusと現在のbutton level | 明示イベントを順に処理し、イベント無しの喪失は列末Cancel。新Pressへ旧終端を使わない |
| 描画用のcamera位相・最終transform・cursor／frame stamp | 描画と同frameの二重処理防止の値。後続Pressの開始可否には使わない |

補正側の調査（変更無し）:

- `app/canvas_gesture.rs:145`は全sampleをcollectしてから返すが、補正側が渡す`can_start`は
  `ui_adjustment_panel.rs:12346`のpanel／toolsの除外だけ。画像矩形を理由に捕捉自体を落とす
  今回のループの欠陥は、この入口には無い。
- 一方、`:12353`からの配送は同じ`&DisplayedImageTransform`を全sampleへ渡し、
  `:12532`のSpace panはAppのpanを変更するが、そのtransformは作り直さない。
  `:12699`の画像内判定・正規化は渡されたtransformを使うため、配送中のview変更を
  次の座標変換へ反映できない同型の制約がある。Space保持も各sampleで現在のnative levelを読む。
  補正側は今回変更せず、配送中のview変換を更新する後続課題として報告する。
  保持キーは補正側と同じ意味論にそろえる設計決定となり、edge順序を追う後続課題にはしない。
  この記録はsource照合の結果で、補正側の実行による再現を主張しない。

本番canvasの回帰を5件追加した。最初の4件は筆・囲み・矩形でframeをまとめた場合と分けた場合の
全文書・評価mask・Undo手数（いずれも1手）を比較し、次frameのMove／Releaseまで届くことを検査する。
縮小時の押下位置が旧画像外・変更後の画像内であることもassertする。逆順wheelは逆の内外をassertする。

- `actual_canvas_middle_pan_then_press_uses_current_image_and_capture`
- `actual_canvas_space_pan_then_press_uses_current_image_and_capture`
- `actual_canvas_wheel_zoom_then_press_matches_separate_frames`
- `actual_canvas_press_before_wheel_zoom_keeps_its_original_admission`
- `actual_canvas_press_outside_moved_image_never_captures_a_later_move`

統括が流すfilter（前回の終端回帰と共通wheelも含む）:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ui_loop_anim::|loop_anim::|mask_edit::|wheel_input::|app::canvas_gesture::/)'
```

静的確認: 変更Rustのstandalone rustfmt check・git diff check・UI glyph検査が成功した。
今回のRustコンパイル／回帰テストは未実行で、成功とは記録しない。


### 1107935c3へのP2-1／P2-2・保持キーの意味論を補正側へ統一 (2026-12-15)

設計担当からの明示決定に従い、保持チョードの独自なedge追跡を撤去した。
キーedgeとpointer押下が同じ約16msのframeに同居する順序は扱わない。
補正レイヤーと同じ判断にそろえ、物理slotの区別を再実装したり状態の組合せを増やしたりしないため。
これはテストを通すための期待値の緩和ではなく、設計担当が採択した入力の意味論である。

- `ViewKeys`・`KeyName::from_egui`による上書き／巻き戻し・chordの独自照合・保持キーのためのraw Key復元を削除。
  `PointerOwner`に保持キーのためだけに残していたmodifiersも削除した。
- `ViewHolds::read`は`focused_key_state_permit`と`Keymap::key_held_action`を使い、
  `LaSpacePan`／`LaScrubZoomHold`の実効値を1frameに1回読む。
  `ui_adjustment_panel.rs:12527`／`:12535`と同じhelperなので、再割当・解除・修飾・物理slotの区別はkeymapが所有する。
  Num2／Numpad2、Enter／NumpadEnterをeguiの論理Keyで同一視しない。
- pointerのPress／Move／Release／Cancel、wheelの順序配送と、最新transformで受理してからcaptureを作る部分は維持。
  `ModifiersChanged`による筆／vectorの入力修飾も維持する。保持チョードの追跡とは別の既存の描画入力である。

回帰（すべて本番canvas／canvas_shortcuts経路）:

- `actual_canvas_rebound_pan_distinguishes_top_row_and_keypad_digits`
- `actual_canvas_rebound_scrub_distinguishes_top_row_and_keypad_digits`
- `actual_canvas_rebound_pan_distinguishes_main_and_keypad_enter`

実効keymapを2／Numpad2（scrubはCtrl付き）へ変更し、各bindingについて一致する物理slotと
一致しない双子のslotを両方向で保持する。egui側には同じNum2／Enterの論理Keyを渡す。
論理edgeをPressの前後どちらに置いても、frameの物理KeyHoldに従ってpan／zoomまたは描画になることを検査する。
その後のMove／Release、maskの有無、文書Undoの手数まで確認する。Enter系も既存のviewport別Returnラッチを設定する。

疑似入力は補正側のテストと同じ`lock_test_input`→`arm_test_synthetic_input`→synthetic down／advanceで準備する。
既存の疑似navigation enumに数字の双子を表す項目が無かったため、`Num2`／`Numpad2`／`NumpadEnter`を
`#[cfg(test)]`限定で加え、VK／scan code／extendedから既存の物理slotを作る。製品のsynthetic入力APIは拡張しない。
Returnラッチは既存の`set_test_frame_for_viewport`／`set_test_return_key_state`を使う。実キーボードは読まない。

既存の同一／別frame比較の前提変更:

| テスト | 変更した入力の準備 | 保持する検査 |
| --- | --- | --- |
| `actual_canvas_space_pan_then_press_uses_current_image_and_capture` | Space保持中の最終Moveを先のframeで反映し、Space解除も専用frameへ分離。その後のMouse Release→新Pressを同一／別frameで比較。疑似keyboardはglobalなので両比較側の移動完了後に解除する | 最新画像内のPressの捕捉、次frameのMove／Release、全文書・mask一致、Undo各1手 |
| `actual_canvas_space_pan_uses_press_origin_and_stops_when_chord_is_released` | 2回目のSpace押下／解除もpointerとは別frameへ分離 | 原点からのpan量、解除後に移動しないこと、描画しないこと |
| `actual_modal_same_frame_space_pan_and_release_never_arms_playback` | Space保持を前のframeで確立し、pointerのPress→Move→Releaseを同一frameへまとめる | pan量60×30pt、短いSpace再生へ渡さないこと、mask不変 |

中ボタン・wheelの比較と、前回までの旧終端→新strokeの比較は変更しない。
補正レイヤー・keymapの本番実装は未変更。今回のcargo／コミット／ブランチ切替は行わず、Rustテスト実行は統括待ち。

統括が流すfilter:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ui_loop_anim::|keymap::|key_input::|app::canvas_gesture::/)'
```

静的確認: standalone rustfmt check・git diff check・UI glyph検査が成功。保持キーの再構成コードが無く、
補正レイヤー本体・keymap本体が未変更であることを確認した。cargoは実行していない。

コンパイル指摘への追補: vendor egui 0.37に無いRawInput.modifiersを外し、各runの先頭へ
ModifiersChangedを渡した。Key／PointerButtonのmodifiersと疑似物理Ctrlも保持し、期待値は未変更。
canvasの未使用response束縛はallocate_exact_sizeのRectだけを受け取る形へ整理した。
変更したcanvasテストのRawInput／Key／PointerButton／離上／wheelのfieldと、Context／Uiの利用APIをvendor定義と照合した。


### lib全件の一覧カーソル監査・UIのレイヤー選択名 (2026-12-15)

統括のlib全件実行で、一覧カーソルの所有者監査が`LoopAnimUiState::select_layer`の
`self.selected`への書き込みを誤検知した。allowlistは変えず、フィールドを意味に合わせて
`selected_layer: Option<u32>`へ改名し、初期化・選択切替・Undo後の選択補正・canvas・mask UI・job・テストを追従した。
`Some(id)`は効果レイヤーのstable ID、`None`は動かさない範囲。保存形式・選択動作は変更しない。
`loop_anim`のRegionMaskの`selected`（領域ごとの選択フラグ）とmask編集対象のローカル変数は別物なので維持した。
補正側・一覧カーソルの監査／allowlistは未変更。ループ側に一覧監査対象の直接書き込み／可変借用が残らないことを確認する。
cargo・コミット・ブランチ切替は行わず、Rustテスト実行は統括が担当する。

静的確認: 一覧カーソル監査と同じmutation／caller／allowlist条件をPythonでsrc全体へ適用し、
違反0件を確認した。Rustの監査テストそのものは実行していない。
