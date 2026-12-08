# Sana Colorize 追加モデルの作成

段 A のオフライン作成・検証用の道具です。Python 3 標準ライブラリだけを使い、
ネットワーク・ONNX Runtime・GPU は使いません。モデル本体はリポジトリに追加しません。

配布元は `masterofaudio2077/sana-manga-coloring-onnx-int8` の
`4ce79a17ba0d7d18936c6f444ad072ddb79a51d7` です。元モデルのリビジョンは
`f2ac5248c547f37df8846e6f774771b8b992b0e6`。`model_manifest.py` が入力7ファイルの
サイズと SHA-256、`directml_patches.json` が5グラフの変更箇所と変更後SHA-256を固定しています。
研究フォルダの元ファイル・`*.dml.onnx` の実ファイルを CPU で照合した値です。

```powershell
python tools/sana_colorize_model/build_sana_colorize_addon.py `
  --source C:\home\mimageviewer-research\colorize-2026-12\compare\models\sana `
  --output target\sana-colorize-addon
python tools/sana_colorize_model/build_sana_colorize_addon.py `
  --verify-assets target\sana-colorize-addon
```

入力フォルダから `encode.onnx`, `encode.onnx.data`, `head.onnx`, `blocks.onnx`,
`out.onnx`, `decode.onnx`, `decode.onnx.data` だけを読みます。入力ファイルは変更しません。
出力先は新規または空の実ディレクトリに限ります。祖先を含むリンク・reparse point を拒否します。
入力のサイズとハッシュを全て検証した後にコピーし、指定された Reshape の `allowzero`
属性値の1バイトを 1 から 0 に変えます。属性の前後の protobuf バイト列も確認します。
変更後の全ファイルを固定値と照合するので、別モデルへの一般的な変換には使えません。
外部データの名前と重みは変えません。既存の `*.dml.onnx` を直接コピーする経路はありません。

完成物はモデル7個、`LICENSE`（Apache-2.0全文）、`NOTICE`、
`sana-colorize-model-index.json` の10個です。モデル7個の合計は2,700,453,130 bytes。
モデルIDは `sana-colorize-v1-int8-dml`、schemaは1、license文字列は `Apache-2.0`。
indexの9ファイルは固定の名前と種類、`parts=[]`、1ファイル2GiB-1以下、合計3GiB以下です。
`LICENSE` と `NOTICE` の改行はチェックアウト時のCRLFにかかわらずLFで出力します。
`--verify-assets` は index の契約だけでなく完成モデル・LICENSEの固定ハッシュとNOTICE本文も確認します。

隔離した明示的な data-dir に配置するには、mImageViewerを閉じてから次を実行します。
既存の追加モデルディレクトリは上書きしません。コピー先もサイズとSHA-256を再確認し、
全ファイルを配置した最後に `INSTALL_OK` と `active.json` を作ります。

```powershell
.\scripts\install-local-sana-colorize-addon.ps1 `
  -Source .\target\sana-colorize-addon -DataDir .\target\sana-test-data
```

アプリ内の起動時確認はインデックス・マーカー・サイズだけです。取得後と削除予約からの再追加は
全 SHA-256 を確認します。削除は `REMOVE_PENDING` で予約し、次のGUI起動の専用ワーカーが実施します。
この道具はアプリ起動・通常プロファイルの変更・Releaseへのアップロードを行いません。
公開は利用者の了承後に公開担当が `sana-colorize-model-v1` prerelease（latestにしない）で行い、
公開済み資産は上書きしません。

```powershell
python -m unittest discover -s tools/sana_colorize_model -p 'test_*.py' -v
```

テストは小さな偽のONNX protobufと外部データだけを生成します。実モデルやGPUは不要です。
変更バイト・固定ハッシュ・不正index・重複・上限・改変・未完了パック・リンク拒否を確認します。
Windowsでsymlink作成権限がなければ、その1件だけskipします。
NOTICEに記載したとおり、学習画像の出どころは公開されておらず、色はAIの推定です。

## 段 A の Rust 検証の引き継ぎ

初回実装後、設計担当からコンパイル成功・新規警告なし・CPUテスト51件成功の報告がありました。
以下のレビュー修正後のコードは未ビルド・未テストです。設計担当の共有runnerで、
本体libの nextest filter `test(/sana_colorize/)` を `-j 12` 以下で実行してください。
GPUを使わない確認だけなら `test(/sana_colorize/) & !test(/gpu_tests/)`、
GPU試験だけなら `test(/sana_colorize::session::gpu_tests::/)` です。
既存経路への追加箇所には `test(/^ai::runtime::directml::tests::/)`、
`test(/model_footprint/)`、`test(/^addon::/)`、`test(/^cache_maintenance::/)` も関係します。
GPUは既存のgpu groupと共有runnerの `-Gpu` の規則を使ってください。

- `MIV_SANA_MODEL_DIR`: 研究フォルダの `compare\models\sana`。無ければGPU試験はskip。
- `MIV_SANA_DUMP_DIR`: 省略時は研究フォルダの `ort-trial\dump75_512x736_dml_int8`。
- `MIV_SANA_MODEL_SUFFIX`: 研究モデルは省略時 `dml.onnx`。完成パックの試験は `onnx`。
- `MIV_SANA_PLACEMENT_LOG=1`: ORTの詳細配置ログを通常ログへ出す診断。

GPU試験は一時data-dirを使い、元モデル・dumpは読み取りだけです。
`bw.f32` と `noise.f32` をそのまま与え、cache OFF/ONをそれぞれ `rgb.f32` / `rgb_cache.f32` と
画素平均差0.001未満で比較します。ORTの実行プロファイルからグラフ別のprovider/op件数もログへ出し、
Conv/MatMulInteger等の重い演算がCPUで走った場合は失敗にします。
初回コードのGPU試験は設計担当が実行し、両dumpとの画素平均差0、cacheありでfull=8・skipped=12と報告しました。
MatMulIntegerToFloat・Conv・MatMul・LayerNormalization等の重い演算は全てDirectMLでした。
一部の小さなノード（headのGelu・decodeのEinsum等を含む）にはDirectMLのkernelが無いため、
`session.disable_cpu_ep_fallback` は付けません。CPUだけのセッションは作らず、DirectMLのEP内での小さなCPUノードは許容します。

タグの順序は `params.json` / `meta.json` に語彙が無いため、同じ配布元の `data.py` の
`FIELDS` と `<null>` を先頭に足す `TAGS` を照合しました。比較ツールの日本語表と全項目一致しています。
入力寸法はPythonのties-to-even丸めと最小32を採用し、計画指定の `min(..., 1.0)` と面積平均縮小を使います。
入力digestの寸法はu64 little-endian、推論鍵は指定のサンプラー文字列・モデルID・タグ5バイト・digestを直結してSHA-256です。

受付setterはUIで待ちません。先に受付を停止して待ち行列を取り消し、実行中はstep境界で終端にします。
off-UIでの静止待ちには `wait_idle_blocking`、Appのbarrierには `pending_count` と共通の活動counterを使います。
workerは正常終了・panicの両方で終了guardが受付をWorkerStoppedとして閉じ、残ったticketをCancelledにして通知します。再起動・再試行はありません。
混ぜ具合0%も合成式どおりbaseのBT.709輝度から無彩色を作り、元のカラーをそのまま返しません。
結果キャッシュの全削除は保存・容量退去と同じI/O mutexを取り、途中で消えたファイルを個別に飛ばして続行します。
Appの計画・表示・UI・ColorizeParams・Remote barrierへの接続は段B/Cで行います。
