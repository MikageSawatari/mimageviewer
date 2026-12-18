# §1.926 隔離ベンチマークの受け渡しと A/B 計測

この手順は [設計 §4 段 0・§9](upscale-speed-926-plan.md) の比較用。メイン PC で計測キットを作り、
何も作業していないサブ PC (RTX 4060 Ti 16GB) とサブ PC2 (RTX 3080 Laptop) で実行する。
数値は**同じ機械の A と B だけ**を比べる。メイン PC の GPU の時間や、別の機械の時間を改善率に使わない。

## 前提

- A・B は段 0 の `--data-dir` 隔離に対応する release の `bench_ai.exe` と `mimageviewer-core.exe`。
  A は段 1 の前、B は段 1 の後のソースを使う。段 0 より前の既存バイナリは使わない。
- ビルド担当が同じ設定で作った信頼できる成果物を、A・B 別々のフォルダに用意する。
  キット作成スクリプトはビルド・ダウンロード・実行をしない。指定するコミットはビルド担当が確認した完全な ID。
  スクリプトがソースとバイナリの対応や release 設定を証明するものではない。
- 各成果物の exe の隣に FFmpeg の 6 本 (`avcodec-61.dll`、`avformat-61.dll`、`avutil-59.dll`、
  `avfilter-10.dll`、`swscale-8.dll`、`swresample-5.dll`) と VC runtime の 4 本
  (`msvcp140.dll`、`msvcp140_1.dll`、`vcruntime140.dll`、`vcruntime140_1.dll`) を置く。
  `build.rs` のとおり FFmpeg は exe の読み込み時に必要。キットには指定成果物フォルダ直下の DLL を全部コピーし、
  推移的な依存 DLL も同じ組に保つ。無関係な DLL がある通常の作業フォルダを指定しない。
- コピー元のモデル・TensorRT pack・任意のエンジンキャッシュは読み取りだけに使う。
  通常の設定 DB やログはコピーしない。キットにも結果にも `%APPDATA%` 配下を指定できない。
  再解析ポイント (junction / symlink) を経由するコピーは拒否する。
- サブ PC 上のキットと結果は**同じ NTFS ボリューム**へ置く。runner はボリュームの識別子とファイルシステムを
  実行前に照合し、別ボリューム・NTFS 以外・取得失敗なら停止する。実体コピーへの切り替えはしない。
  TensorRT pack のファイルだけに NTFS ハードリンクを使い、models とそれ以外は実体コピーする。
  ディレクトリ自体は各実行の実体を作る。
  junction や symbolic link は使わない。
- スクリプトは PowerShell 5.1 用の ASCII。この文書はリポジトリ内の UTF-8 BOM なし。
  PowerShell で読むときは `Get-Content -Encoding UTF8` を使う。

## メイン PC: キットを作る

ビルド済み成果物を指定する。次のコミット ID は実際の A・B の値に置き換える。

```powershell
$kitArgs = @{
    ArtifactA = 'C:\miv-bench-926\release-A'
    ArtifactB = 'C:\miv-bench-926\release-B'
    SourceCommitA = '<full-source-commit-A>'
    SourceCommitB = '<full-source-commit-B>'
    Images = @('C:\bench-images\photo.png', 'C:\bench-images\alpha.png')
}
.\scripts\make-upscale-bench-kit.ps1 @kitArgs
```

既定の出力先は `C:\miv-bench-926\kit-<UTC日時>`。`-OutputPath` で変更できるが、既存フォルダは上書きしない。
`-ModelsPath`、`-TensorRtPath`、`-EnginesPath` の既定値はそれぞれ
開発原本の `vendor/models`、`%APPDATA%\mimageviewer\tensorrt`、`%APPDATA%\mimageviewer\tensorrt-engines`。
models と pack は必須、エンジンキャッシュは存在すればコピーする。別の保存先なら各パラメータで指定する。
取得済み高画質パックからだけ解決するモデル (例: `nomosuni_2x`) には `-AddonsPath <addonsフォルダ>` も指定する。未指定時のキット構成は従来どおり。
§1.1051 以降、旧高画質4本は開発原本かキットの写しを使い、実プロファイルの models は指定しない。
キット作成前に4本の大きさ・SHA-256 を照合する。共通の事前検査の道具と登録表もキットに入れる。
独立 CLI は明示 data_dir で開始時1回だけ旧4本の検証を行い、記録をその data_dir に作る。
各実行へ template-data/models を写して `--data-dir` を渡す既存の `run-upscale-bench-ab.ps1` は変更不要。
初回検証の時間を、推論だけの時間と区別して測定する。
高画質 overlay を作る `run-upscale-ui-ab.ps1` も開始前に template-data/models を検査する。
検査の道具はキット内を優先し、リポジトリからの実行時はそのリポジトリを使う。
別置きなら `-HqAssetsRoot <道具入りのキットまたはリポジトリ>` で指定する (`EvidenceRepo` にソースがあるとは仮定しない)。
モデルと pack の版・ハードウェア互換設定は A・B で同じにする。
元 PC のエンジンが対象 GPU で使えるとは限らない。非互換・不足があれば結果の初回準備とログを確認し、
エンジンの作成やフォールバックが起きた測定を通常のキャッシュ済み速度と混ぜない。

キットには次を含む。

```text
kit-<timestamp>\
  artifacts\A\bench_ai.exe, mimageviewer-core.exe, *.dll
  artifacts\B\bench_ai.exe, mimageviewer-core.exe, *.dll
  template-data\models\
  template-data\tensorrt\
  template-data\tensorrt-engines\  (存在したときだけ)
  images\                       (指定したときだけ)
  run-upscale-bench-ab.ps1
  upscale-speed-926-bench.md
  kit-manifest.json
  kit-manifest.sha256
```

モデル・pack・エンジンは共有テンプレートに一組だけ置く。manifest はコピーした全ファイルのパス・サイズ・SHA-256、
A・B のソースコミット、コピー元、ビルド設定の申告値を記録する。表示された manifest の SHA-256 も受け渡し記録に残す。
ハッシュは転送時の破損や意図しない変更を検出するためのもの。未知の提供元の exe を安全にする仕組みではない。

## サブ PC / サブ PC2: ローカルへコピーする

RDP のドライブ共有 `\\tsclient\C` で、キット全体をサブ PC のローカルディスクへコピーする。
コピー先に同名のキットが無いことを確認する。

```powershell
$kitName = 'kit-20261128-120000' # Replace with the actual kit name.
New-Item -ItemType Directory -Path C:\miv-bench-926 -Force | Out-Null
Copy-Item -LiteralPath (Join-Path '\\tsclient\C\miv-bench-926' $kitName) -Destination C:\miv-bench-926 -Recurse
Set-Location (Join-Path C:\miv-bench-926 $kitName)
```

`\\tsclient\C` 上からは実行しない。runner はローカルのキットだけを受け付け、実行前に manifest のハッシュと各ファイルを検証する。
入力ツリーに manifest 外のファイルが増えた場合も停止する。キットを変更したらメイン PC で作り直す。

重い処理を止め、ノート PC は AC 接続にする。RDP 接続の有無、ディスプレイ、電源プランなどを A・B で揃える。
runner は GPU 名・ドライバ、CPU・論理コア数、AC 状態、電源プラン、セッション名、スレッド関連環境変数を記録する。
自動取得できない条件 (GPU の電力モード、同時実行ソフト、RDP 条件など) は `-EnvironmentNote` に記録する。
サブ PC2 は AC 接続を取得できなければ開始しない。

## A/B/A/B を実行する

サブ PC の担当はターミナルから runner だけを実行する。画面操作や製品 GUI の起動はこの手順には含まない。
次は合成画像を使った小さい例。

```powershell
.\run-upscale-bench-ab.ps1 -MachineRole sub-pc -Observer 'sub-PC operator' `
    -EnvironmentNote 'AC; balanced power plan; RDP connected; no other GPU work' `
    -Models nmkd_siax_4x -Backends tensorrt,directml -Routes full,capped `
    -TargetMaxDim 2048 -Synthetic '208x117','897x1153:alpha' -Rounds 2 -Warmup 2 -Runs 5
```

サブ PC2 は `-MachineRole sub-pc2`、観測者は「サブ PC2 担当」に対応する名前にする。
`-Observer` は任意の文字列で、日本語も指定できる。上の英文は ASCII の実行例として示したもの。

通常の比較では写真、イラスト、漫画ページ、2048² 前後、透過、端の不完全タイル、小画像の固定入力を使う。
キットに入れた画像を使うときは `-Synthetic` を省く。外部のローカル画像を使うなら `-Images` に配列で指定する。
`-Images` と `-Synthetic` は併用できる。`-Synthetic` だけを指定したときはキット画像を自動追加しない。
合成画像は `幅x高さ` または `幅x高さ:alpha` で、透過の有無を含む同じ入力を A・B に渡す。

- `-Rounds 2` は各 backend・model・route の組について **A/B/A/B**。
  3 なら A/B/A/B/A/B。組ごとに交互に実行し、A 全件の後に B 全件を実行する形にはしない。
- `-Backends` は `tensorrt`、`directml`、`cpu`。既定は TensorRT と DirectML。
- `-Models` の既定は既存のアップスケール 5 モデルと `denoise_realplksr`。モデル別・倍率別に判断する。
- `-Routes full` は全面出力。`capped` は `--target-max-dim` を付ける。
  上限付きで縮小なし・縮小ありを確かめるには、入力とモデルの倍率に合わせて上限を変え、結果フォルダを分けて実行する。
- `-Warmup 2 -Runs 5` が既定。準備・初回の時間と warmup 後の測定を分けて読む。
  この runner は denoise + upscale や動画・UI 応答性の試験を代用しない。それらは別途の確認として残る。

各 A/B のプロセスごとに結果フォルダ内へ新しい `data` を作り、`--data-dir <絶対パス>` と
`--json <絶対パス>` を付ける。テンプレートの扱いは次のとおり。

| 場所 | 各実行への配置 | コードで確認した読み書き |
| --- | --- | --- |
| `models` の既存ファイル | 実体コピー | bench は毎回 `model_manager::ensure_models_extracted` を呼び、既存サイズが埋め込みモデルと違えば `std::fs::write` でその場で上書きする。ハードリンクではキットも変更されるため共有しない |
| `tensorrt` の pack ファイル | キットのファイルへのハードリンク | `tensorrt_pack` は `INSTALL_OK` を読み、`runtime::ensure_ort_initialized` は pack の DLL をロードする。bench は installer / builder を起動しない |
| `tensorrt-engines` | 実体コピー | `runtime::register_tensorrt_eps` は `<data_dir>/tensorrt-engines/<model>` を作り、TensorRT の engine cache を有効にする。実行時に生成・更新され得る |
| その他のテンプレートの場所 | 実体コピー | `runtime::ensure_ort_initialized` は data 直下に DirectML の ORT DLL を展開し得る。ログは `data_dir::logs_dir()` の `logs` へ書く。未知の場所も共有しない |

models は上書き・再展開されてもその実行の data だけが変わり、キットや別の実行のモデルは変わらない。
ハードリンクにするのは読み取りと DLL のロードだけに使う tensorrt pack に限る。
各プロセス終了後 (実行エラー時も)、**tensorrt のリンク元と各 data 内の名前だけ**を manifest のサイズ・SHA-256 と照合する。
pack ファイルの上書き・削除・置き換え・読み取り失敗があれば
`shared-assets-check.json` と実行記録の `shared_assets_unchanged=false`、結果直下の `integrity-failure.json` に残して停止する。
そのキットと後続の計測は使わず、結果を返してキットを作り直す。自動修復やコピーでの再実行はしない。
新しいモデルなどが生成される場合は、ディレクトリは共有していないためその実行の data 内だけに作られる。

A のエンジンキャッシュやログを次の B に引き継がない。runner は `%APPDATA%` へ書かず、通常の製品 GUI も起動しない。
失敗時は止まり、ログと使い捨てデータを残す。利用者提示の内訳では pack 約2.2 GB だけをキット内の一組で共有する。
各実行にはモデル約270 MB + エンジン約225 MB、合計約495 MB に加えて runtime DLL・ログ・生成ファイルの実体が必要になる。
実行数を N とすると、このコピー分は概ね `N × 495 MB` + runtime DLL・ログ・生成ファイルで、キット本体の容量は別に確保する。
実行数は `Models × Backends × Routes × Rounds × 2`。
配置と実行後のハッシュ照合の時間は bench 内の速度計測に含まない。

スクリプトの配置・照合だけを確かめるには `scripts/test-upscale-bench-data.ps1` を使う。
workspace 内の小さい使い捨てファイルでハードリンク・実体コピー・不一致検出を検査し、bench や製品は起動しない。

## 結果を戻して読む

結果は既定でキットの隣の `results-<UTC日時>`。`-ResultsPath` で新しいローカルフォルダを指定できる。
既存フォルダ、キットと重なる場所、`%APPDATA%` 配下は拒否する。
各実行に `bench.json`、`invocation.json`、`stdout.log`、`stderr.log`、親子のログを含む `data` を残し、
各実行の `shared-assets-check.json`、全体の `configuration.json`、`runs.json`、前後の `environment-*.json`、
元の manifest も保存する。共有ファイルの不一致時は `integrity-failure.json` を残す。
JSON には入力画像の SHA-256 と実際のコマンド引数も残す。

**結果フォルダ全体を `\\tsclient` へ再帰コピーすると、ハードリンクが実体へ展開されて容量が再び増える。**
受け渡しでは JSON・ログ・manifest を集めた軽いフォルダを作り、models / pack / engine / runtime DLL は送らない。
元の結果と使い捨て data はサブ PC に残す。必要なエンジンなどは、その実行を指定して別途戻す。

```powershell
$resultName = 'results-20261128-130000' # Replace with the actual result name.
$resultRoot = Join-Path C:\miv-bench-926 $resultName
$returnRoot = Join-Path C:\miv-bench-926 ($resultName + '-return')
New-Item -ItemType Directory -Path $returnRoot -ErrorAction Stop | Out-Null
Get-ChildItem -LiteralPath $resultRoot -File -Recurse | Where-Object {
    $relative = $_.FullName.Substring($resultRoot.Length + 1)
    $relative -notmatch '\\data\\(models|tensorrt|tensorrt-engines)\\' -and
        ($_.Extension -in @('.json', '.jsonl', '.log', '.sha256') -or $relative -match '\\data\\logs\\')
} | ForEach-Object {
    $dest = Join-Path $returnRoot $_.FullName.Substring($resultRoot.Length + 1)
    New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
    Copy-Item -LiteralPath $_.FullName -Destination $dest
}
Copy-Item -LiteralPath $returnRoot `
    -Destination '\\tsclient\C\miv-bench-926' -Recurse
```

この受け渡し用フォルダを返し、観測者を「サブ PC 担当」「サブ PC2 担当」と明記する。
比較担当は次を確認する。

1. 親と worker の実データパスが当該実行の `data` と一致し、TensorRT の場合は worker の隔離確認が成功していること。
   `shared_assets_unchanged=true` で、`integrity-failure.json` がないことも確認する。
2. 寸法とアルファを含む出力ハッシュが A/B で一致すること。各回のハッシュの揺れも確認する。
   段 1 の正当性の判定は CPU の完全一致テストを正とし、GPU ハッシュは実機の補助証拠とする。
3. 実際の route とフォールバックの有無、準備・warmup の扱い、`MIV_TRT_BENCH_LOOP`、スレッド数が揃っていること。
   TensorRT として要求しても DirectML に落ちた値は TensorRT の改善率に入れない。
4. 同じ機械・モデル・入力・route・上限・backend ごとに A/B の中央値と最小〜最大 (または四分位) を出す。
   異なる倍率や異なる機械の値を合算しない。runner 自体は速度差の自動判定をしない。
5. `unaccounted_ms` が符号付きで出ており、絶対値が全体の 3% 以下か確認する。
   不一致、フォールバック、計装の不足があれば、速度の結論を保留して JSON とログを開発担当へ返す。

この文書は手順の実装説明であり、サブ PC の実行結果や速度改善の確認記録ではない。

## UI 応答性の A/B (設計書 §4 段 1 の 7)

速度のベンチとは別に、AI アップスケールとサムネイル生成が同時に動く状態で、UI の更新間隔・ページ送り・
キャンセルの効きを A (段 0) と B (段 1) で比べる。サブ PC2 で行う。手での画面操作は使わない。

- ビルド: A (`e767c3b56`) と B (`56ce0b61f`) の `mimageviewer-core.exe` を `release --features test-script` で作る
  (`--settings-override` と `--test-script` はこの feature だけにある)。証跡フォルダはビルドした
  `CARGO_MANIFEST_DIR` の `target\ui-smoke-runs\<run>` でなければならないので、runner の `-EvidenceRepo` を
  その path に合わせる (既定はこのブランチの worktree)。
- キット `kit-926-ui`: `artifacts\A`・`artifacts\B` (core と FFmpeg・VC ランタイムの DLL)、
  [scripts/run-upscale-ui-ab.ps1](../scripts/run-upscale-ui-ab.ps1)、
  [scripts/ui-smoke/upscale-926-responsiveness.rhai](../scripts/ui-smoke/upscale-926-responsiveness.rhai)。
  models・TensorRT pack・エンジンは速度のキットの `kit-926-s1\template-data` を `-TemplatePath` で使う
  (pack はハードリンク、ほかは実体コピー。各回の後にデータごと消す)。
- 試験用の画像は runner が初回に作る (乱数の種 926): AI の対象 `a00`〜`a09` (1920×1440 JPEG、AI の上限 2048 未満) と、
  サムネイル生成を続けさせる `b0000`〜 (6000×4500 PNG、既定 320 枚、`fixture2`)。サムネイルは表示範囲の分だけ作られるので、
  `grid_cols` 20 と `--window-size 1800x1000` で約 200 セルを表示させる (最初の版は 2400×1800 で、47 セルが数秒で終わり AI と重ならなかった)。
- シナリオ: 毎回新しい `--data-dir` (サムネイルは未生成)、設定の上書きで AI アップスケールを有効にし (フルスクリーンの AI は `ai_upscale_enabled` ではなく
  補正プリセットの `upscale_model` で決まるので `global_preset.upscale_model` を指定する。最初の版はこれが無く AI が動かなかった)、
  TensorRT は `realcugan_4x`、DirectML は `realesr_general_v3` を指定する。先頭をフルスクリーンで開き、
  8 秒待つ → 0.6 秒おきに 6 回ページを送る → 10 秒待つ。段の区切りは perf ログの `test_script`/`step` に残る。
- runner は各回の perf ログの `upscale_begin` を数え、0 なら前提が崩れたとして止める。
- 順番: `-Smoke` で B を 1 回試してから、warmup 1 回と、各 backend の A/B を 2 巡回す (計 9 回)。
- 解析 (メイン PC): `python scripts/analyze_upscale_ui_ab.py <返却フォルダ>`。区切りの間のフレーム間隔、
  `prev_update_ms`、ページ送りから最初の `upscale_cancel` までの時間、サムネイルの `decode_end` 数を回ごとに出し、
  A/B の中央値を並べる。
