# §1.1122 段3: サブPC 2台の速度・GPUメモリ計測

[設計 §6.2・§7 Q3/Q4](trt-all-standard-1122-plan.md) の判断材料を集める。
高速汎用 (`realesr_general_v3`) と写真 (2倍、`nomosuni_2x`) を、サブPC (RTX 4060 Ti) と
サブPC2 (RTX 3080 Laptop) で同じキット・画像・手順により測る。メインPCでは測らない。
同じ機械の TensorRT と DirectML だけを比較する。高速汎用を採用するかは結果を設計担当へ返して判断する。

既存の [キットとrunnerの手順](upscale-speed-926-bench.md) を併用する。
今回は A/B とも同じビルドで、A/B/A/B は繰り返しの標本である。
製品GUIは起動しない。各bench実行は新しい隔離data dirを使い、通常の `%APPDATA%` は使わない。
junction / symlink を経由しない。TensorRT packだけに使う既存runnerのNTFSハードリンクは従来どおり。

## メインPC: 設計担当がキットを準備する

ビルドは別工程で完了させる。この手順のスクリプトはビルドしない。
ビルドしたフォルダと完全なソースコミットIDの対応を設計担当が確認する。
空のartifactフォルダを新しく作り、次の12ファイルだけを実体コピーする。
通常のビルドフォルダをそのまま `-ArtifactA/B` に指定しない。

```powershell
$built = 'C:\miv-work\verified-release'
$artifact = 'D:\miv-trt-1122\artifact-same-build' # Must not exist.
$names = @(
    'bench_ai.exe', 'mimageviewer-core.exe',
    'avcodec-61.dll', 'avformat-61.dll', 'avutil-59.dll',
    'avfilter-10.dll', 'swscale-8.dll', 'swresample-5.dll',
    'msvcp140.dll', 'msvcp140_1.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'
)
if (Test-Path -LiteralPath $artifact) { throw 'Artifact folder already exists.' }
New-Item -ItemType Directory -Path $artifact | Out-Null
foreach ($name in $names) {
    Copy-Item -LiteralPath (Join-Path $built $name) -Destination $artifact
}
```

コピー元・先には再解析ポイントがないことを確認する。キット作成側も各入力の再解析ポイントを拒否する。
`ModelsPath` は標準モデルと既存runnerが事前検査する旧高画質4本を含む作業用の実体コピーを指定する。
通常プロファイルのmodelsは指定しない。

`AddonsPath` は取得済み高画質パックを含む作業用の `addons` フォルダを指定する。
作業用のaddonsには今回必要な `hq-models` だけを入れる。他の追加パックは入れない。
`nomosuni_2x` は `models` の同名ファイルを使わず、取得済みパックからだけ解決する。
隔離dataの `addons/hq-models/active.json` と `packs/<model_id>/INSTALL_OK`、
`hq-model-index.json`、indexに記載されたモデル・LICENSE・NOTICEを、構造を保って用意する。
作成側はカタログとの一致とファイルサイズを製品の `resolve(FileSizes)` に合わせて確認し、
不成立ならキットを作らない。転送用manifestはコピーしたaddons全ファイルのSHA-256も記録する。
入力は他の資産と同じく読取り専用で、APPDATA内の入力も許容するが、この手順では作業用コピーを使う。
追加モデルを入れ忘れた既存キットは後から編集せず、新しい出力先へ作り直す。

`TensorRtPath` / `EnginesPath` は、配布のr2を `probe_trt_pack` で取得・検証した**隔離data dir**の
`tensorrt` と `tensorrt-engines` を明示する。probeの準備は設計担当の別工程で、
[配布手順](tensorrt-pack-distribution.md) に従う。`INSTALL_OK` が `engine_set: 2` の環境を用意する。
既定引数の `%APPDATA%` を使わない。メインPCで測定用benchを動かさない。

次の4枚は実際の固定入力に置き換える。うち**ちょうど1枚が1920×1080**であること。
残りは設計担当が選んだ入力を使い、両サブPCに同じキットを渡す。manifestに画像のSHA-256が残る。

```powershell
$commit = '<full-source-commit-of-the-built-binaries>'
$kit = 'D:\miv-trt-1122\kit-r2' # New folder, outside C:.
$isolated = 'D:\miv-trt-1122\probe-r2-data'
$kitArgs = @{
    ArtifactA = $artifact
    ArtifactB = $artifact
    SourceCommitA = $commit
    SourceCommitB = $commit
    ModelsPath = 'D:\miv-trt-1122\models-copy'
    AddonsPath = (Join-Path $isolated 'addons')
    TensorRtPath = (Join-Path $isolated 'tensorrt')
    EnginesPath = (Join-Path $isolated 'tensorrt-engines')
    Images = @(
        'D:\bench-images\photo-1920x1080.png',
        'D:\bench-images\illustration.png',
        'D:\bench-images\comic.png',
        'D:\bench-images\alpha.png'
    )
    OutputPath = $kit
    BuildDescription = 'verified release; same build A/B; TRT r2 engine_set 2'
}
.\scripts\make-upscale-bench-kit.ps1 @kitArgs
$tools = 'D:\miv-trt-1122\tools'
New-Item -ItemType Directory -Path $tools -Force | Out-Null
Copy-Item -LiteralPath .\scripts\run-trt-1122-bench.ps1 -Destination $tools
Copy-Item -LiteralPath .\docs\trt-1122-speed-bench.md -Destination $tools
```

`kit-manifest.sha256` の値と実際のコミットIDを受け渡し記録に残す。
ラッパーとこの文書はキットの**外**のtoolsフォルダに置いて一緒に渡す。キットには後から追加しない。
ラッパーはmanifest記載のA/Bの元フォルダ・コミットの一致とA側artifactのB側ハッシュ一致も確認する。
ソースとexeの対応や最適化設定の証明は設計担当が行う。

## サブPC / サブPC2: ローカルで実行する

RDPの共有から、キット全体とtoolsを未使用のローカルフォルダへ実体コピーする。
以下はメインPCのD:を共有した例。`\\tsclient` 上から直接実行しない。

```powershell
$local = 'D:\miv-trt-1122' # Use a local NTFS volume with enough free space.
if (Test-Path -LiteralPath $local) { throw 'Choose a new local folder.' }
New-Item -ItemType Directory -Path $local | Out-Null
Copy-Item -LiteralPath '\\tsclient\D\miv-trt-1122\kit-r2' -Destination $local -Recurse
Copy-Item -LiteralPath '\\tsclient\D\miv-trt-1122\tools' -Destination $local -Recurse
```

重い処理と他のGPU処理を止め、ノートPCはACに接続する。RDP、画面、電源プラン、GPU電力設定などを揃え、
条件を `EnvironmentNote` に記す。ラッパーは検証済みrunnerの `Get-EnvironmentRecord` で、
最初の登録確認より前にAC状態を調べ、`environment-before-registration.json` に保存する。
サブPC2で `online` を確認できなければ、登録確認も速度計測も始めず止まる。後続runnerのAC検査も残す。
既にキットのbench/workerが動いている場合は開始しない。
結果先は新しいフォルダにし、キットと同じNTFSボリュームに置く。容量はモデル・engineの各実行用コピーと
生成物が26プロセス分 (登録確認2＋速度16＋VRAM8) 必要になるため、既存手順の容量見積もりに
**26 × addonsフォルダの実サイズ**と、対象モデルの生成物分の余裕を加える。
addonsが約220 MBなら、実行用のコピーだけで追加約5.7 GBになる。キット自体にもaddons一組分が必要。

Windows PowerShell 5.1で、サブPCは次を実行する。

```powershell
& 'D:\miv-trt-1122\tools\run-trt-1122-bench.ps1' `
    -KitPath 'D:\miv-trt-1122\kit-r2' `
    -ResultsRoot 'D:\miv-trt-1122\results-sub-pc-01' `
    -MachineRole sub-pc -Observer 'sub-PC operator' `
    -EnvironmentNote 'AC; balanced; RDP connected; no other GPU work'
```

サブPC2は `-MachineRole sub-pc2` とし、結果先・観測者・環境メモもその機械の値に変える。
パスは絶対ローカルドライブパスを使う。APPDATA配下、既存結果先、キットと重なる結果先、
再解析ポイントは拒否する。NTFSの識別は検証済みrunnerの既存helperと同じ検査を使う。

所要時間は**未計測**。登録確認2プロセス (各1920×1080・warmup 0＋runs 1)、
速度16プロセス (各4枚×warmup 1＋runs 3)、VRAM 8プロセス (各1枚×runs 1) と、
実行ごとのデータコピー・ハッシュ照合がある。初回engine準備やディスク性能で変わるので、
推測の分数は書かない。初回実測後は機械名・条件・開始終了時刻とともに所要時間を受け渡し記録に追記する。

完了後は終了コードと `summary.md` 冒頭を確認する。失敗した結果も残して返す。
既存手順と同じく、軽い返却用フォルダを作る。summaryのMarkdown/JSON、CSV、メモリJSONと、
runnerのJSON・ログ・manifestを含める。models / pack / engine / runtime DLLは返さない。
ハードリンクを含む結果全体を共有へ再帰コピーすると実体に展開されるため、行わない。
**元の結果と隔離dataはサブPCに残す**。必要なengineは実行を指定して別途戻す。

```powershell
$resultRoot = 'D:\miv-trt-1122\results-sub-pc-01' # Replace for sub-pc2.
$returnRoot = $resultRoot + '-return' # New folder.
New-Item -ItemType Directory -Path $returnRoot -ErrorAction Stop | Out-Null
Get-ChildItem -LiteralPath $resultRoot -File -Recurse | Where-Object {
    $relative = $_.FullName.Substring($resultRoot.Length + 1)
    $relative -notmatch '\\data\\(models|tensorrt|tensorrt-engines)\\' -and
        ($_.Extension -in @('.md', '.csv', '.json', '.jsonl', '.log', '.sha256') -or
         $relative -match '\\data\\logs\\')
} | ForEach-Object {
    $dest = Join-Path $returnRoot $_.FullName.Substring($resultRoot.Length + 1)
    New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
    Copy-Item -LiteralPath $_.FullName -Destination $dest
}
Copy-Item -LiteralPath $returnRoot -Destination '\\tsclient\D\miv-trt-1122' -Recurse
```

同名の結果へ再実行せず、再測定には新しい `ResultsRoot` を指定する。

結果先は短いパスにする。隔離dataの中のengineのパスは長く、Windowsの上限 (260字) を超えるとengineを読めず、
TensorRTがengineを作ろうとして失敗しDirectMLへ切り替わる (2026-12-18、メインPCの試験の結果先で268字になり起きた)。
`C:\miv-trt-1122\results-sub-pc-03` の形なら約247字。

## 結果 (2026-12-18)

kit-r4 (ビルドは1bd59ad94、エンジンは `trt-pack-v3-r2` の配布zipのもの)。観測: サブPC = sub-PC Claude
(RTX 4060 Ti、ドライバ610.88、電源プランはバランス)、サブPC2 = sub-PC2 Claude (RTX 3080 Laptop、ドライバ572.70、電源接続)。
どちらもPASS (速さ64行・GPUメモリ8実行とも有効、TensorRTから別の経路への切り替えは0件)。

定常の中央値 (ms、比 = DirectML ÷ TensorRT):

| モデル | 画像 | サブPC TRT | サブPC DML | 比 | サブPC2 TRT | サブPC2 DML | 比 |
|---|---|---:|---:|---:|---:|---:|---:|
| 高速汎用 | 1280x720 | 345 | 589 | 1.71 | 320 | 530 | 1.66 |
| 高速汎用 | 960x600 | 239 | 397 | 1.66 | 222 | 363 | 1.63 |
| 高速汎用 | 1920x1080 | 671 | 1156 | 1.72 | 715 | 1073 | 1.50 |
| 高速汎用 | 300x200 | 49 | 88 | 1.79 | 50 | 78 | 1.57 |
| 写真 (2倍) | 1280x720 | 702 | 1658 | 2.36 | 860 | 1880 | 2.18 |
| 写真 (2倍) | 960x600 | 440 | 1005 | 2.28 | 538 | 1129 | 2.10 |
| 写真 (2倍) | 1920x1080 | 1320 | 3509 | 2.66 | 1610 | 3958 | 2.46 |
| 写真 (2倍) | 300x200 | 60 | 169 | 2.82 | 74 | 189 | 2.57 |

最初の1枚 (1280x720、TensorRTはworkerの起動を含む): 高速汎用は両機ともTRTとDMLがほぼ同じ (約1.1〜1.5秒)。
写真 (2倍) はTRTが約2.2〜2.4秒、DMLが約3.1〜3.6秒。
GPUメモリの標本の最大 (MiB、TRT / DML): 高速汎用はサブPC 319 / 263、サブPC2 369 / 275。写真 (2倍) はサブPC 273 / 337、サブPC2 323 / 360。
動画の書き出しそのものと、画面での体感は測っていない。利用者はこの結果で高速汎用もTensorRTに含めると決めた (設計書 §7 Q3)。

## 結果の読み方と限界

- 最初の登録確認より前に、A/B両方の必須exe2本ずつのmanifest登録・実在と、
  `template-data/models`・`template-data/tensorrt`・`template-data/addons/hq-models` の実ディレクトリの存在を確認する。
  ACを含む前提検査後に登録確認の関門を通す。キットのAの `bench_ai.exe` をモデルごとに
  `--backend tensorrt --legacy-direct-trt --ort-verbose --warmup 0 --runs 1` と1920×1080の1枚で実行する。
  A/Bの成果物は同じビルドなので、Aを各1回使う。この2実行の時間は速度・VRAMの集計に混ぜない。
  `registration/<model>/data` を新しく作り、既存runnerと同じhelperでmodelsとengineは実体コピー、
  tensorrt packだけを同じNTFS上のハードリンクにする。キットには追加しない。
  stdout/stderr、bench/invocation/registrationのJSON、共有資産の照合結果をその実行のフォルダに残す。
  stderrの `All nodes placed on [TensorrtExecutionProvider]` と、対象モデルのキット内engineに対応する
  `[TensorRT EP] DeSerialized ... .engine` を必須にする。他のproviderへの全ノード配置があれば不合格。
  bench JSONと、終了後に実際に取り直したengine一覧・SHA-256をどちらもキットと照合する。
  2モデルの関門が通らなければ、速度計測を開始せず終了コード1で止まる。
  **これで言えるのは、この機械でこのDLL・エンジン・EPの設定がTensorRTで動くこと。
  workerの中の登録の結果そのものは見ていない。** 製品コードは変更しない。
- `summary.md` は表、`summary.json` は生のcaller値・プロセス別統計・経路・エラーを含む。
  summaryのschemaは2。`registration` に関門の結果、`kit_comparison_valid` に共有資産の適格性を残す。
  runner出力は `timing/<連番>-<backend>-<model>-full-r<round>-<A|B>/bench.json` と
  `invocation.json`。benchのschemaは2で、トップの `backend` / `errors` / `records` を読む。
- §6.2の「1枚目」はTensorRTでは **`environment.worker_start_ms` ＋ `records[0].warmup_caller_ms[0]`**、
  DirectMLでは最初のwarmupだけ。workerの起動はwarmupより前なので、TensorRTに限り一度だけ加算する。
  JSONの `first_image_ms` が和、`worker_start_ms` / `first_warmup_ms` が内訳。表にも内訳を残す。
  プロセスごとの値を列記する。他の3枚のwarmupは既に初回ではないため、この欄は空になる。
  別途プロセス全体の起動前処理・デコード等を足した時間ではない。
- 「定常」は `records[].run_records[].caller_wall_ms` の中央値・最小・最大。
  画像ごとの全4プロセス×3回をまとめた値と、各プロセスの3回の値を両方記す。
  比は **DirectMLの中央値 ÷ TensorRTの中央値**。1より大きければTensorRTが速い。
  別の機械の数値どうしを割らない。1枚目と定常は分けて判断する。
- 経路の数はwarmupとruns双方の `tile_routes[].route` を数える。
  VRAM用benchも検査し、TensorRTで `trt` 以外が1件でもあれば先頭に失敗と書き終了コード1。
  benchの `errors` と各recordの `error`、runnerの失敗・欠落も結果を失敗にする。
  **`trt` はworkerへ回した経路であり、全ノードがTensorRTで動いた証明ではない**。
  worker内のCUDA/CPUへの切り替え、DirectML内のCPU実行は経路名だけでは判定できない。
  各data/logsの登録失敗・CPU切り替えの文言を検査し、検出した実行は `eligible=false` として
  集計・速度比から除外し、summary先頭で失敗を知らせる。ヒットしたファイル・行・本文をevidenceへ残す。
  既知の失敗ログがないこともノード配置の証明にはならず、通常のCPU補助ノードまで禁止する検査ではない。
  DirectMLの `Selected(...) registration/session initialization failed` と
  `GPU selection unavailable, using ORT default` も、意図したGPUを確認できないため比較から除外する。
  TensorRTは親の `mimageviewer.log` とworkerの `trt-worker.log`、DirectMLは親のログを個別に必須とする。
  空や空白だけのファイルは認めず、workerには対象モデル名の `[TRT-worker] LoadModel <model>:` の記録を要求する。
  登録確認のプロセス内実行にはworkerログを要求しない。
  各invocationの `shared_assets_unchanged` は明示的なbooleanのtrueを必須とする。
  false・欠落・型違いや共有資産の破損通知があれば、**そのキットの比較全体を無効**にする。
  既に作られた実行フォルダのinvocation.json自体が欠落・読取り不能・JSON解析不能の場合も、
  共有資産を未確認として比較全体を無効にする。
  関門の失敗により未開始でフォルダも存在しない実行は、共有資産の未確認とは区別する。
  全recordを不適格とし、速度比を出さず、VRAMの最大も消す。キットを再利用せず設計担当に返す。
  実行後の `environment.engine_cache.files` の相対名一覧とSHA-256は、キットの
  `template-data/tensorrt-engines` のmanifestと完全照合する。追加・欠落・変更・ハッシュ取得不能は失敗。
- VRAMは `vram/<backend>-<model>` で1920×1080だけを、warmup 0 / runs 1 / rounds 1 (A/B) で測る。
  `*-samples.csv` はUTC時刻・PID・exe名・bytes・実行パス・プロセス開始時刻・対応する実行のパス。
  `\GPU Process Memory(*)\Dedicated Usage` の `pid_<n>_...` を、キット内の
  `bench_ai.exe` / `mimageviewer-core.exe` の実行パスとPIDで照合する。
  PIDに複数インスタンスがあれば合算する。合計最大は同じ標本のbench＋workerの合計であり、
  各プロセスの最大の足し算ではない。A/Bを通したケースの最大と、PID・開始時刻別の最大を返す。
  A/Bはexeの所在・プロセス開始時刻・標本時刻をinvocationの開始/終了と照合して対応させる。
  A/BそれぞれでTensorRTはworker、DirectMLはbenchの**bytesが正の標本**を必須とする。
  4ケース×A/Bの8実行は、連番・backend・model・round・artifact・routeを照合し、
  invocation.jsonとbench.jsonの欠落や重複があれば失敗する。
  VRAM側のwarmupなし1回は `one_shot_caller_ms` (1回目のcaller時間) と表示し、**定常欄は空**。
  この値にはworkerの起動時間を加算せず、速度側の§6.2の「1枚目」と区別する。
- 標本は約250 ms間隔を目標とするが取得・列挙の負荷で延びる。**標本間隔より短い山や短命プロセスは取りこぼし得る**。
  CSVの時刻で実際の間隔を確認する。取得不能 (英語名のカウンターが使えない環境を含む) や
  対象PIDを一度も観測できなかった場合は失敗し、推測値は出さない。
  無効な標本と読取り全体の失敗は捨てて数え、有効な標本の採取と後続ケースを続ける。A/B各回の正の標本が0件なら失敗。
  回別に欠損のない正の読取りと部分欠損のある正の読取りを分けて表示し、前者が2件未満、または読取り失敗＋対象PIDの欠損を含む読取りが前者を超える回は `limited` とする。部分合計も最大値も観測できた下限の目安。
  通常の採取失敗では後続ケースを実行するが、共有資産の破損・検証不能ではその時点で残りを開始せず止める。失敗ケースは最大をnull、
  プロセス別最大を空にする。A/B別の最大もnullにし、途中標本はCSVにだけ残す。
  最初の採取診断は `first_read_error` に保持し、標本不足などの後続診断は `diagnostics` に追記する。
  標本不足で失敗したケースの `error` には対象プロセスと不足したA/Bのinvocationを残し、先行する診断で置き換えない。
  runnerの任意引数 `RunState` で開始前検査と共有資産使用中・検証済みの段階を返し、結果フォルダの有無から状態を推測しない。
  キット検査での不一致・検証不能は比較全体を無効にする。資産使用前のACなどの検査失敗も残りを止めて全体を失敗にするが、検証済みの速度結果は保持する。
  この区別には更新後の `run-upscale-bench-ab.ps1` が必要。同ファイルはキットのmanifestに含まれるため、既存キットを編集せず作り直す。
- 最後にキットのbench/workerが残っているかを記録する。残存を検出しても停止操作はしない。
  パス取得不能なら「不明」と理由を残す。残存していれば次の計測前に設計担当へ連絡する。
- 動画の書き出しも同じ `ai::upscale::upscale` を通るので、1920×1080の定常の時間を
  フレームあたりの目安にする。**デコード・エンコードは含まない**。
  **動画の書き出しの実際の連続処理は測っていない**。1920×1080の定常は目安であり、
  動画全体の実測時間の代わりにはしない。

この段階ではスクリプト本体・bench・GPU計測は実行していない。カウンター名や権限、
実機の観測間隔、実行時間は両サブPCでの実行時に確認する。

ログ検出は次のコードの文言を使う (修正1のコード読み時点)。

- `src/ai/runtime.rs:1631`: `TensorRT/CUDA EP registration failed`。
- `src/ai/directml.rs:738`: `DirectML session initialized: route=Cpu`。
- `src/ai/directml.rs:750`: `ORT default failed, falling back to CPU with fresh builder`。
- `src/ai/directml.rs:745`: `DirectML Selected(...) registration/session initialization failed`。
- `src/ai/directml.rs:517`: `DirectML GPU selection unavailable, using ORT default`。
- `src/ai/trt_worker_runtime.rs:583`: `[TRT-worker] LoadModel {kind_str}: {elapsed_ms} ms`。
- 依存 `ort-2.0.0-rc.15/src/ep/mod.rs:341`: `An error occurred when attempting to register` と
  `TensorrtExecutionProvider` / `CUDAExecutionProvider` / `DmlExecutionProvider` の組。
  同`:356`: `No execution providers from ... registered successfully; may fall back to CPU.`。

ネイティブORTコールバックの警告・エラーは `src/ai/ort_logging.rs:26` からdata/logsへ転送される。
一方、依存crateの登録失敗診断はtracing経由であり、現在のworkerのログには届かない。
検索式に文言があっても、この登録結果を検出できるとは扱わない。その不足を上のプロセス内の関門で確認する。

関門の文言はメインPCの**既存記録**
`G:\home\mimageviewer-trt1122-assets\s3\verify\verify.err.log` の3552–3553行
(高速汎用のprofile/engine)、3534行 (全ノードの配置)、4582行・4600–4601行 (写真2倍) で確認した。
`.profile` の読み込みだけではengineの読み込み確認にせず、キット内の期待する `.engine` のパスを照合する。
`src/bin/bench_ai.rs:672–675` がverboseのstderr出力、同709–725行がlegacy時にworkerを作らない分岐。
legacyは同じ `AiRuntime::new_with_backend(TensorRt)` と既存のEP登録・engine cache設定を使う。
この既存記録は文言の根拠であり、サブPCの性能計測値には使わない。
