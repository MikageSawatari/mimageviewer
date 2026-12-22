# AI 出力の崩れをログで見分ける計装 (§1.1128)

状態: 設計 (2026-12-17)。v6.4 で入れる。利用者の承認「入れてOKです。」(2026-12-17、統括経由)。

## 1. 目的と範囲

5ch >>175 / >>182 の報告 (DirectML、高画質、ノイズ除去あり、MangaJaNai 白黒モデル、カラー LUT) では、
AI 処理の結果がノイズになり、再起動するまで以後の画像もノイズになると報告されている (報告者の観測、
開発側は未再現)。コード上、DirectML の推論がエラーを返した場合は §1.1126 でセッションを捨てるが、
エラーを出さずに崩れた値を返した場合は、形と要素数の検査 (`checked_tile_output_tensor`) を通り、
ログにも通常どおり `Upscale complete` が出るだけで見分けられない。

この計装は、次に同じことが起きたとき **1 回のログで次の 3 点を見分ける** ためのもの。

1. 出力が崩れていたか (入力と比べて明らかに違うか)
2. どのセッション (作成番号) の何回目の実行からか
3. そのとき D3D12 device が外れていたか (`GetDeviceRemovedReason`)

**記録だけで挙動は変えない。** 崩れを見つけても、結果を捨てない・セッションを捨てない・再試行しない・
利用者へ通知しない (後続の [§1.1201](ai-failure-notice-1201-plan.md) で、組み込みモデルの明らかな失敗だけを知らせる)。設定項目も作らない (診断のため常に有効)。崩れの扱いを変えるのは、この記録で
原因が分かった後の別項目とする。

対象はタイル推論の共通経路 `run_tiled_pipeline` (`src/ai/upscale.rs`) だけ。アップスケール・
ノイズ除去 (`denoise.rs` が同じ経路を使う)・動画のアップスケール (`src/video/upscale/job.rs`)・
旧経路 (`app.rs` の別スレッド) が全部ここを通る。AI 着色 (Sana)・消しゴムは対象外。

## 2. タイルごとの出力検査

### 2.1 置き場所とスレッド

検査は blender スレッド (`run_tiled_pipeline` 内の `std::thread::scope` で起こすスレッド) の
`blend` の直前で行う。ここは推論スレッドと並行に動くので、GPU 推論の待ち時間に重なり、
推論スレッドの時間を延ばさない。入力は同じ scope にある `rgb` (`RgbImage`) を共有参照で読む。

`run_tiled_pipeline` の呼び出し元はすべて UI スレッドの外 (最終 AI の worker、動画アップスケールの
job、`app.rs` 旧経路の `std::thread::spawn`、ベンチ用 bin)。UI スレッドから同期に到達する経路は無い。

### 2.2 測る値 (1 タイル分)

入力はタイルの実データ領域 (`tile.x, tile.y, tile.w, tile.h`、余白の 0 埋めは除く)、出力は
`TileOutput` (crop 後の `tile.w*scale × tile.h*scale`、値は [0,255] の f32、RGB の 3 平面)。
輝度は `0.299R + 0.587G + 0.114B`。

- **cell_diff**: 入力を 8×8 画素のセル (端は余りのセル) に分け、各セルの平均輝度と、出力の対応する
  `8·scale × 8·scale` のセルの平均輝度の差の絶対値を、セル全体で平均したもの。明るさ・内容が
  入力から大きく外れた出力 (全面ノイズ、真っ黒、別の画像) で大きくなる。網点 (スクリーントーン) を
  なめらかな灰色にする正常な変化は 8×8 の平均ではほぼ消えるので、誤検出しにくい。
- **roughness**: 横に隣り合う画素の輝度差の絶対値の平均。出力 (`out_rough`) と入力 (`in_rough`) の
  両方で測る。正常な拡大・ノイズ除去では出力は入力よりなめらかになり、ノイズの出力では大きく荒くなる。
- **nan**: 出力の NaN の数 (`build_tile_output_into` の `clamp` は NaN を残す。+Inf は 255 になるので数えられない)。

### 2.3 崩れの判定

次のどれかに当たるタイルを「崩れの疑い」とする (定数は `src/ai/upscale/output_check.rs` に名前付きで置く)。

- `nan > 0`
- `cell_diff > 40.0`
- `out_rough > 24.0` かつ `out_rough > 2.5 * in_rough + 4.0`

しきい値は控えめにした初期値で、判定は記録の分け方 (§3 の追加の行と device の照会を出すか) にしか
使わない。誤検出・見逃しがあっても処理は変わらないので、後で実ログを見て直す。そのため完了の行には
疑いの有無にかかわらず最大値を必ず出す。

### 2.4 費用

1 タイルにつき入力と出力をそれぞれ 1 回なめるだけ (セル平均と隣接差を同じ走査で取る)。出力は
blend が既に 1 回なめているのと同じ量。測った時間は `TileTiming.output_check_ms` (blender 側、
`blend_ms` と同じく推論スレッドの合計には足さない) と、perf の `upscale_finalize` の
`output_check_ms_sum` に出す。開発側の目安は `#[ignore]` の計測テストで 256 px タイル × 4 倍を測って
記録する (§6)。

## 3. ログの形

### 3.1 完了の行 (毎回)

既存の `[AI] Upscale complete: {N} tiles, {S}x scale` の後ろに足す (先頭は変えない)。

```
[AI] Upscale complete: 12 tiles, 4x scale, route=dml, session=#3 runs=41..52, output_check: suspect=0/12 max_cell_diff=1.8 max_rough=6.2/5.9 nan=0 model=mangajanai_4x_1200p
```

- `route`: 最後に使った経路 (`dml` / `trt` / `trt_fallback_dml`)。
- `session=#<作成番号> runs=<最初のタイルの実行番号>..<最後のタイルの実行番号>`: ローカル DirectML
  (CPU を含む mIV 本体内の ORT) のセッションだけ。TRT worker の経路では `session=trt`。
  途中で TRT から DirectML へ落ちた場合は DirectML 側の値を出す。
- `max_rough=<out_rough>/<in_rough>`: out_rough が最大のタイルの組。
- `model`: 完了行・疑いの行とも保存用 ID (`as_saved()`、ユーザーモデルは `user:<hex ID>`) を使い、空白やカンマを含めない。

### 3.2 崩れの疑いの行 (疑いがあった要求だけ、1 要求 1 行)

```
[AI] ai_output_suspect: model=MangaJaNai..., route=dml, tiles=12/12 first_tile=0, max_cell_diff=87.3, max_rough=84.0/3.1, nan=0, session=#3 runs=41..52, suspect_session=#3 run=41, device_removed_reason=0x887A0006 DXGI_ERROR_DEVICE_HUNG
```

`ai_output_suspect` は型付きの理由の名前として固定し、grep で探せるようにする。
`suspect_session` は最初の疑いタイル自身のセッション (`#<番号> run=<実行番号>` または `trt`)。
複数セッションが混じっても、照会対象のセッションが分かる。従来の `session` は完了行と同じ最後のセッション範囲を保つ。
`device_removed_reason` は §5 の照会結果。照会しない経路では `not_queried(trt)` / `not_queried(cpu)`。
登録先が `None` の本体内 TensorRT 等は `not_queried(no_directml_target)` と記録し、CPU と区別する。

## 4. セッションの作成番号と実行回数

- `ModelSession` に `serial: u64` (プロセス全体の `AtomicU64` から作成時に払い出す、1 始まり) と
  `runs: u64` (このセッションでの実行回数) を持たせる。組み込みモデルと登録ユーザーモデルは
  同じ `sessions` ストアにある。検出器・タグ付け用の `external_sessions` は対象外で、番号も消費しない。
- `runs` は `with_session_inner` で、同じロックを持ったまま `f` を呼ぶ
  直前に 1 増やす。番号は閉包の外へ別の lookup で取らず、同じロック区間から渡す (取り違えない)。
- 渡し方 (閉包の引数を増やすか、`InferBreakdown` に詰めて返すか) は実装で決めてよいが、
  タイル推論以外の呼び出し元 (着色・消しゴム等) の挙動は変えない。
- §1.1126 で捨てて作り直したセッションは新しい作成番号になるので、ログで作り直しの前後が分かる。

## 5. GetDeviceRemovedReason

- 疑いがあった要求の完了時に 1 回だけ、ローカル DirectML 経路 (`dml` / `trt_fallback_dml`) のときに
  照会する。照会は推論スレッドの上で、セッションのロックの外で行う (UI スレッドではない)。
- 対象のアダプタは疑いを出したセッション自身の作成時の登録先を使う。登録先は identity と共に
  実行と同じロック内からタイルの記録へ渡し、最新の `LAST_ROUTE` は参照しない。
  複数の登録先が混じった要求では、最初に疑いが出たタイルの登録先を選ぶ。
  TRT のタイルだけが疑いなら、後続が DirectML へ切り替わっていても照会しない。
  Selected は `SELECTED_ADAPTER` の LUID。OrtDefault の経路では
  `EnumAdapters1(0)`。`EnumAdapterByLuid` → `D3D12CreateDevice` (D3D12 の device はアダプタごとに
  プロセスで 1 つなので、既存の device が返る) → `GetDeviceRemovedReason`。
- 結果は HRESULT の 16 進と既知の名前 (`S_OK`、`DXGI_ERROR_DEVICE_HUNG`、`DXGI_ERROR_DEVICE_REMOVED`、
  `DXGI_ERROR_DEVICE_RESET`、`DXGI_ERROR_DRIVER_INTERNAL_ERROR`、`DXGI_ERROR_INVALID_CALL`)。
  照会そのものが失敗したら API 名と HRESULT を含む
  `query_failed(D3D12CreateDevice 0x887A0005 DXGI_ERROR_DEVICE_REMOVED)` 等を出す。
  メッセージの CR/LF は除き、1 行に保つ。既に device が外れている場合は作成自体が失敗し、
  `GetDeviceRemovedReason` まで届かず HUNG / RESET 等の詳細理由を得られないことがある。
- 照会の後も device・セッションには何もしない (挙動を変えない)。
- テストでは実 GPU に触れないよう、照会関数を差し替えられるようにする (`#[cfg(test)]` の注入点)。
  実 GPU を使う確認を足すなら `gpu_tests` のグループに入れる。

## 6. テスト

`src/ai/upscale/output_check.rs` の純関数に対して (GPU 不要):

- 入力を最近傍で拡大した出力 (2 倍・4 倍) → 疑いなし、cell_diff ≈ 0
- 網点の入力 → 一様な灰色の出力 → 疑いなし (cell_diff が小さい)
- 白い入力 → 一様乱数のノイズ出力 → 疑いあり (roughness と cell_diff)
- 白い入力 → 真っ黒の出力 → 疑いあり (cell_diff)
- NaN を 1 つ含む出力 → 疑いあり (nan)
- 端の余りセル (幅・高さが 8 で割れないタイル) と scale=1 (ノイズ除去) で添字が範囲内

パイプライン側 (既存の注入点・テスト用の推論関数を使い、GPU 不要):

- 正常な出力では完了の行に `suspect=0/N` が出て、`ai_output_suspect` の行が出ない
- 崩れた出力を返す推論で `ai_output_suspect` の行が 1 要求 1 行だけ出て、注入した照会関数が 1 回だけ
  呼ばれ、結果の画像・`Result` は検査なしのときと同じ (挙動を変えない)
- TRT 経路の疑いでは照会しない (`not_queried(trt)`)
- `runs` が同じロック区間で増え、作り直したセッションは新しい `serial` になる

費用の計測: `#[ignore]` のテストで 256 px × 4 倍のタイルを 50 回検査して 1 タイルの平均 ms を表示する。
開発機で 1 回流して結果をこの文書に追記する。

計測結果 (2026-12-17、開発機、`ai_1128_measure_output_check`、合成の入力):

| ビルド | 1 タイルの平均 |
| --- | --- |
| `dev-runtime` (opt-level 2、製品の速さの目安) | 3.83 ms |
| テスト既定 (最適化なし) | 46.4 ms (参考。製品の速さではない) |

256 px を 4 倍したタイル (出力 1024²) での値。検査は blender で推論と並行に走り、既存の記録では TensorRT の
1 タイルは約 42 ms、blend は約 13 ms ([高速化の計画](upscale-speed-926-plan.md))。blender の合計は推論より短いので、
途中のタイルでは隠れる。壁時計に残るのは最後のタイルの検査の分 (1 要求あたり数 ms) だけと見込む。
実機の値は perf の `upscale_finalize.output_check_ms_sum` と `blend_wait_ms` で確かめられる (実機では未計測)。

## 7. 簡素化の検討

- 検査で崩れを見つけたら結果を捨てる・セッションを作り直す案は採らない。原因が未確定のまま挙動を
  変えると、誤検出で正常な結果を捨てる新しい不具合を作る。まず記録で原因を確かめる。
- 設定で切り替える案は採らない (診断の記録はいつも残ってほしい。費用が小さいことを §6 で確かめる)。
- 疑いの行・device の照会は 1 要求に 1 回にまとめ、タイルごとには出さない (ログを埋めない)。
- まれな失敗 (照会の失敗など) は既定の割り切り方針により、`query_failed` を記録するだけにする。

## 実装での差分

- §3.2 のログ例の HRESULT と名前の対応だけを補正した。`0x887A0005` は
  `DXGI_ERROR_DEVICE_REMOVED`、`DXGI_ERROR_DEVICE_HUNG` は `0x887A0006`。
  実装は実際の HRESULT に対応する名前を記録する。判定・処理の仕様変更はない。
