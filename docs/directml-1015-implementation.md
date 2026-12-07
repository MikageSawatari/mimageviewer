# §1.1015 再頒布用 DirectML の同梱 — 実装の引き継ぎ

2026-12-07、`directml-1015`、起点 `023323daa`。
初回実装時点では、独立レビュー、Rust のコンパイル・テスト、配布ビルド、実機確認は未実施。
統括が初回実装を `7219c9cac` としてコミット済み。独立レビューの P2 対応は末尾の追補を参照。
利用者の指示により cargo のビルド・テスト、製品 exe の起動、ネットワーク利用、コミットは行っていない。
コミットは統括が行う。`privacy.html` と製品ページ `index.html` は変更していない。

## 変更ファイルと理由

| ファイル | 変更 |
| --- | --- |
| `src/ai/runtime.rs` | DirectML.dll を非 portable core に内包。ORT と同じ `dir` に既存の hash サイドカー方式で展開してから読み込む。portable は exe 隣の存在を確認。CPU と TRT fallback も同じ前処理を共有 |
| `src/ai/directml_distribution_tests.rs` (新規) | DLL を読み込まず、実際の初期化前処理の展開先・サイドカー・再書込み省略・手置き DLL の置換を確認する 3 テスト。`TestDataDirGuard` の一時領域だけを使う |
| `src/ai/directml.rs` | `gpu_tests` に読み込み元の子プロセステストを追加。同梱あり／なしを別プロセスで登録し、`GetModuleHandleW` / `GetModuleFileNameW` の実パスを比較 |
| `src/app/tests/ai_runtime_fixture.rs` | 初期化しない App fixture が DirectML.dll も展開しないことを追加確認 |
| `src/native_assets.rs` | portable の配置規則のコメントに DirectML を追加 |
| `build.rs` | DLL とライセンス・第三者通知を必須 vendor 一覧へ追加。不足時は `bash scripts/setup-ort.sh` を案内 |
| `scripts/setup-ort.sh` | Microsoft.AI.DirectML 1.15.4 の固定 URL・SHA512 を追加。照合後に x64 DLL と通知 2 本を配置し、`DIRECTML_VERSION` を記録 |
| `scripts/bootstrap-vendor.sh` | onnxruntime.dll だけで skip せず、DirectML・通知・版ファイルを含む全セットの存在を検査 |
| `scripts/build-portable.ps1` | DLL と通知 2 本を同梱。DirectML は署名対象へ加えず、Microsoft 署名を保持するコメントへ更新 |
| `scripts/build-release.ps1` | Microsoft 署名を保持する除外のコメントを更新。既存の vendor/ort ディレクトリ全体の PE gate が DirectML も列挙する |
| `scripts/check-vcrt-pe-dependencies.ps1` | DirectML.dll を onnxruntime*.dll と同じ Microsoft 署名検査へ接続 |
| `scripts/check-dependency-updates.ps1` | Microsoft.AI.DirectML の NuGet stable 更新確認を追加。現在版は `vendor/ort/DIRECTML_VERSION` |
| `installer/mimageviewer.iss` | DirectML のライセンスと第三者通知をインストール先へ配置 |
| `src/ui_dialogs/about.rs` | サードパーティ一覧と通知 2 本の全文表示を追加。既存の実ダイアログの headless テストに表示・展開を追加 |
| `installer/readme.txt` / `installer/readme_portable.txt` | OS の DLL に依存する説明から同梱版を使う説明へ変更し、通知ファイルを案内 |
| `docs/native-dependencies.md` | 版・配置・優先順位・更新・署名・ライセンス・既存 hash 方式の制約を記録 |
| `docs/next-release-backlog.md` | §1.1015 を実装済み・レビューとテスト待ちへ変更 |
| この文書 (新規) | 統括への検証・公開文言の引き継ぎ |

git 管理外の既存資産 3 本は改変していない。`vendor/ort/DIRECTML_VERSION` に `1.15.4` を
記録した (setup スクリプトは実行していない)。別の作業ツリーへ取り込むときも DLL・通知 2 本・
版ファイルの実体が必要。DLL の SHA256 はローカルで指示書の値と一致した。
core には生 DLL 18,527,776 バイトが追加される。exe の実際の増分は未ビルドのため未測定。
配布・launcher のコードとスクリプトでは、今回引き上げる必要がある exe サイズ上限は見つからなかった。

## 読み込み経路の棚卸し

| プロセス・経路 | 確認結果 |
| --- | --- |
| GUI core の AI (拡大・ノイズ除去・消しゴム・タグ・検出・深度等) | 共通 `AiRuntimeInitOwner` → `AiRuntime` → `ensure_ort_initialized`。今回の前処理を通る。UI thread に新たな I/O は足していない |
| mIV Remote | DirectML の実行は本体の共有 runtime に要求する。別の ORT 初期化は見つからなかった |
| `--tensorrt-infer-worker` | `trt_worker_runtime::run_infer_worker` が同じ `AiRuntime::new_with_backend(TensorRt)` を使う。pack 不在／DLL 読み込み失敗なら同じ前処理へ合流。その後 effective が TRT でなければ既存どおりエラー終了し、親の DirectML 経路で処理する |
| `--tensorrt-build` / `tensorrt_builder` | 同じ `AiRuntime` を使用。独自の DirectML 展開は不要 |
| `bench_ai` (footprint を含む)、`probe_birefnet`、`compare_alpha_upscale`、`build_mangajanai_trt` | 独立した開発用プロセスだが同じ `AiRuntime` を使用するため、今回の規則に揃う |
| `build_trt_pack` と TensorRT pack の ORT | 配布 pack の組み立て／TRT 専用 DLL 群。DirectML を追加しない |
| `crates/*` (VLM、Susie、launcher、VST host 等) | 独自の ORT / DirectML 読み込みは見つからなかった。VLM/ASR は llama.cpp・whisper.cpp・ggml + Vulkan で、DirectML を使用しない |
| Rust の vendor ORT 直接ロードテスト | `runtime::tests`、`directml::gpu_tests`、`ort_logging::gpu_tests`、`upscale/model_lease_tests`、`upscale/mangajanai_cpu_tests`。vendor/ort を読み、同じ場所に今回の DirectML がある。CPU 専用テストは DML EP を登録しない |
| `scripts/autotag-eval/run_tagger.py` | 製品の外の Python 評価用ツール。`import onnxruntime` と `DmlExecutionProvider` を使う。Python 環境に導入した wheel の ORT を使い、mIV の vendor DLL を読む経路ではない。同梱 DLL の読み込み経路は変えず、後述の追補で Python API による telemetry 停止を追加 |

TRT pack の ORT 読み込みに成功した後の environment build 失敗は、もともとエラーを返す。
指示書の「失敗して DirectML に落ちる」は pack 不在／`ort::init_from` 失敗の範囲。
成功後は DLL がプロセスに固定されるため、この既存の境界を変えていない。

## 統括が実行する検証

追加テストの filter は `test(directml_distribution)` (非 portable の展開 3 件 + GPU の製品初期化 1 件 + ローダーの読み込み元 1 件)。
GPU テストの正式名は
`ai::runtime::directml::gpu_tests::directml_distribution_loads_ort_companion_before_system32`。
既存の `gpu_tests` prefix と `assert_gpu_test_group()` を使用し、子も所属情報を継承する。
System32 の登録失敗は旧版 DLL でも起こり得るため、そのケースはロード元を必須確認し、
同梱版ではロード元に加えて登録成功を必須とする。子が終了して DLL の lock が解けてから親で一時フォルダを削除する。

run-heavy の現行引数を読み取り確認した。以下は実行していないコマンド案。
runner の子プロセスごとに終了コードを確認し、順に実行する。

```powershell
$runner = 'C:\Users\mikag\AppData\Local\miv-locks\run-heavy.ps1'
$work = 'G:\home\mimageviewer-directml1015'

powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/check' -WorkDir $work -Command 'cargo check -p mimageviewer --bin mimageviewer-core'
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/check-portable' -WorkDir $work -Command 'cargo check -p mimageviewer --bin mimageviewer-core --features portable'
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/focused' -WorkDir $work -Gpu -Command "cargo nextest run -p mimageviewer --lib --no-fail-fast -E 'test(directml_distribution) | test(ai::runtime::directml::) | test(ui_dialogs::about::tests::) | test(app::tests::ai_runtime_fixture::)'"
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/portable' -WorkDir $work -Gpu -Command "cargo nextest run -p mimageviewer --lib --features portable --no-fail-fast -E 'test(ai::runtime::directml::) | test(ui_dialogs::about::tests::) | test(app::tests::ai_runtime_fixture::)'"
```

必要なら通常の `setup-test-dlls.ps1` を検証環境の手順で先に流す。GPU の登録テストを
直接の `cargo test` で実行せず、nextest の gpu group と runner の `-Gpu` を使う。
共通初期化／配布の変更なので、関連検証後の lib 全件は正規の `scripts/test-lib-full.ps1`、
最終 workspace/vendor/doctest gate は `scripts/test-full.ps1`。同じソース・条件の成功台帳があれば再利用する。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/lib-full' -WorkDir $work -FullTest -Gpu -Command '.\scripts\test-lib-full.ps1'
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/full' -WorkDir $work -FullTest -Gpu -Command '.\scripts\test-full.ps1'
```

コンパイル／テスト成功後の確認用 build は統括が行う。今回の埋め込みは launcher・配布物にも
関係するため、最終的には release／portable の双方を build し、既存の PE gate で
DirectML.dll の Microsoft 署名、同梱ファイル、通知を確認する。製品の起動はこの実装作業では行っていない。

## 公開ページの現行記述 (編集していない)

- `htdocs/mimageviewer/index.html`: 標準の画像 AI は DirectML を使い、DirectX 12 対応 GPU を
  使う説明がある。AI 補正・消しゴム・画像種別判別・説明文・タグ・深度の計算は PC 内で行い、
  そのために画像や表紙を外へアップロードしない。更新確認と自分で選んだ機能が通信し、
  画像・動画・音声を開発者へ送らない。広告・アクセス解析ツールはなく、利用状況やクラッシュ情報を
  開発者へ自動送信しない。設定・履歴・タグ・評価・全文索引は PC 内保存。WebView2 の
  Microsoft への更新照会、地図へ GPS を渡す操作、AI アプリが許可された情報を提供元へ送る
  場合、Everything の検索語のローカル履歴も注記している。
- `htdocs/mimageviewer/privacy.html`: DirectML 固有の記述は無い。開発者は個人情報・利用状況を
  受け取らず、PC 上で処理・保存する方針。通信節は GitHub での更新確認、利用者が選ぶ追加モデル・
  高速化コンポーネントの取得、Google マップ、ユーザー VST、Headphone EQ の測定データ取得、
  WebView2 更新照会、AI アプリ連携、リモート閲覧、ブラウザ拡張などを説明する。
  AI の拡大・説明文・タグ・文字起こし・深度計算のために画像・画像内の文字・音声を送信しないとする。
  保存節は APPDATA／portable の data 以下の設定・履歴・キャッシュ・モデル・AI 説明文・タグ・
  文字起こし・ログ・起動診断等と、一部の実行用ファイルや削除時の扱いを列挙している。
  新しく展開する DirectML.dll と hash サイドカーの固有名は列挙されていない。
- 同梱 LICENSE の §2(a) は、ソフトが利用者と利用状況の情報を収集し Microsoft へ送る場合があり、
  すべての場面を opt-out できるとはしていない。同じ §2(a) は、アプリの利用者からデータを
  収集する機能を使う場合、適切な通知を含め、適用法令に従うことを求め、Microsoft の
  privacy statement (`https://aka.ms/privacy`) を案内している。§2(b) は Microsoft が
  個人データの processor / subprocessor となる範囲の GDPR 上の約束についての条項。
  これはライセンスの条項で、今回の DLL の実際の通信の観測結果ではない。
  初回実装時の製品 `build_ort_environment` は `builder.build()` を呼び、telemetry 設定は未変更だった。
  後述の追補で製品・テスト・開発ツールの ORT telemetry を停止する設定へ変更した。
  これは DirectML 自体の収集や、すべての通信の不在を確認した証拠ではない。
  実挙動、必要な通知、現行の通信・保存の説明の調整は統括の判断待ち。

## スナップショットと残る前提

見た目が変わるのは「バージョン情報」のサードパーティ一覧 (1 行追加) と DirectML の通知全文の
折りたたみ 2 項目。既存の RAW / AVIF / AI worker / mIV Sound / タグモデルの PNG は個別 fixture を
描くため、今回直接の更新対象は見つからなかった。全体画面や DirectML 全文を記録する場合は
新しい撮影範囲になる。PNG は変更・生成していない。既存の実ダイアログ headless テストを拡張したので、
統括が表示・折りたたみと既存通知への到達を確認する。

指示の前提と異なる／未確定の点:

1. 共通 `extract_embedded_file` は、サイドカーがあれば記録 hash を信頼する。同サイズの DLL だけを
   手で交換し、埋め込み版と一致する古いサイドカーを残す場合、実ファイルの再ハッシュはしない。
   指示どおり共通関数をそのまま使い、サイドカー無し／別 hash の手置き DLL の置換をテスト化した。
   同関数の古い doc comment はサイズ比較だけの説明だが、実際には hash サイドカー方式になっている。
2. TRT の environment build 失敗は DirectML fallback の対象ではない (上記)。新しい回復処理は追加していない。
3. 報告者の OS の DirectML の版・原因・今回の変更での改善は未確認。統括の事前のロード元確認と、
   今回追加した未実行テストを混同しない。
4. Python 評価ツールは製品と異なる ORT 環境であり、mIV の DLL に置換していない。

## 初回実装担当の確認記録

- `cargo fmt` (引数なし): 成功、終了コード 0。
- `python scripts/check_ui_glyphs.py`: 成功、危険文字 0 件。
- 変更した `.ps1` 4 本: ASCII と PowerShell AST の構文検査が成功 (スクリプト本体は実行していない)。
- DLL の SHA256: 指示書の `9c9e6d82…b4e92da1` と一致。
- `git diff --check`: 整形後も空白エラーなし (LF → CRLF の Git の注意はある)。
- `bash -n scripts/setup-ort.sh` の構文検査を試みたが、Git Bash 自体が
  `CreateFileMapping ... Win32 error 5` で開始できなかった。setup も bootstrap も実行していない。
  両 shell スクリプトの構文確認と取得時の SHA512 検証は統括へ引き継ぐ (今回ネットワーク未使用)。
- cargo の check / build / test / nextest、製品起動、実機・スナップショット生成、独立レビューは未実施。

## 独立レビュー P2 対応の追補 (7219c9cac 後)

統括から、独立レビュー (Sol xhigh) が **ACCEPT WITH CHANGES**、指摘は P2 の 1 件との報告を受けた。
既存の読み込み元テストは自分で DLL をコピーして `ort::init_from` を呼び、展開テストも
前処理を直接呼んでいたため、製品の初期化入口から配置処理を外す退行を検出できなかった。
この追補で変更したのは `src/ai/directml.rs` のテストと本報告書だけ。製品コードは変更していない。
追補差分の再レビュー・コンパイル・テスト・意図的に展開を外す失敗確認は統括へ引き継ぐ。

追加テストの正式名:

```text
ai::runtime::directml::gpu_tests::directml_distribution_product_init_extracts_and_loads_data_dir_companion
```

- `#[cfg(not(feature = "portable"))]` の Windows テスト。埋め込み版の製品初期化を対象とする。
- 親は空の一時フォルダだけを作り、exact 子テストへ場所を渡す。DLL のコピーは一切しない。
  子の終了後、DLL の file lock が解けてから親がフォルダを削除する。
- 子は既存の `test_override_lock()` と `set_test_override(Some(...))` で `data_dir` を設定し、
  空フォルダであることと未初期化の `ORT_INIT`、未ロードの DirectML.dll を確認する。
  override はこの exact 子の終了まで維持し、本物の `%APPDATA%` へ向けない。
- 子が製品の `ensure_ort_initialized(AiBackend::DirectMl)` を呼ぶ。前処理関数や
  `ort::init_from` は直接呼ばない。ORT の選択パスもその一時 data-dir 内であることを確認する。
- 返された製品 environment を使い、製品の `session_builder` → `register(Target::Default)` を通す。
  CPU fallback は使わず、DirectML の登録成功を必須とする。
- 登録後に data-dir の DirectML.dll を読み、vendor/ort/DirectML.dll と全バイトを比較する。
  さらに `GetModuleHandleW` / `GetModuleFileNameW` で得た実際の読み込み元と、展開先の
  canonical path が一致することを確認する。
- `gpu_tests` 配下で親・子とも `assert_gpu_test_group()` を呼ぶ。nextest の所属環境変数は
  子へそのまま継承する。既存の同梱あり／System32 対照テストは変更せず残している。

退行を検出する理由: テスト側は空のフォルダへ DLL を書かない。
`ensure_ort_initialized` の製品経路から DirectML.dll の展開を外すと、System32 で登録できた PC でも
`std::fs::read(data_dir/DirectML.dll).expect("product must extract DirectML.dll")` が失敗する。
System32 の版が登録できなければ、その前の登録成功の検査で失敗する。
展開されても別の DLL を読み込む退行なら、内容比較または読み込み元の照合で失敗する。
この説明はコード上の検出条件であり、変更を外した実行結果の報告ではない。

今回の 1 件だけの exact filter:

```text
test(=ai::runtime::directml::gpu_tests::directml_distribution_product_init_extracts_and_loads_data_dir_companion)
```

関連分の filter は引き続き `test(directml_distribution)`。通常構成では計 5 件、portable では
製品の展開ケースと展開だけの 3 件はコンパイル対象外になり、従来のローダー対照ケースが対象になる。
統括向けの未実行コマンド案 (前掲の `$runner` / `$work` を使用):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/review-p2' -WorkDir $work -Gpu -Command "cargo nextest run -p mimageviewer --lib --no-fail-fast -E 'test(=ai::runtime::directml::gpu_tests::directml_distribution_product_init_extracts_and_loads_data_dir_companion)'"
```

この追補でも cargo のビルド・テスト、製品起動、ネットワーク利用、コミットは行っていない。
Rust の整形には引数なしの `cargo fmt` のみを用い、結果は最終回答に記す。

## ORT telemetry 停止の追補 (5f660583c 後)

この節は `39d53d354` として統括がコミットした初回 telemetry 対応の記録。
**当初の棚卸し・検査は tools 配下を漏らしており、「開発ツールも無効化済み」は範囲が不正確だった。**
現行の完全な棚卸しと修正、4 件に拡張した検査は末尾の「tools 漏れの P2 対応」を参照する。

2026-12-07 の利用者決定「ONNX Runtimeのテレメトリ停止も今回一緒にお願いします」に対応する。
前段の P2 修正は統括が `5f660583c` としてコミット済み。初回 telemetry 対応の実装担当では
コンパイル・テスト・レビューを行っていない。`privacy.html` と製品ページは変更していない。

手元の Cargo registry の ort 2.0.0-rc.15 `src/environment.rs` を読み、
`EnvironmentBuilder` の非公開フィールドが既定で `telemetry: true`、
`with_telemetry(false)` を付けた `build()` が `DisableTelemetryEvents` を呼ぶことを確認した。
ネットワークでの資料取得や、ORT / 製品を読み込んでの実測は行っていない。

### 変更したファイル

| ファイル | 変更理由 |
| --- | --- |
| `src/ai/runtime.rs` | 共通の environment 生成口で必ず `with_telemetry(false).build()` を呼ぶ。AI モジュール内のテストからも使える `pub(super)` とし、既存の vendor API テストを同じ入口へ接続 |
| `src/ai/directml.rs` | vendor DLL を使うローダー対照・GPU 選択テスト 2 箇所も共通生成口へ接続。P2 の製品初期化テストは既に同じ入口を通るので変更不要 |
| `src/ai/ort_logging.rs` | 実モデルのログ量テストの environment を共通生成口へ接続。同じ `ort_logging::logger()` を共通口が設定する |
| `src/ai/upscale/model_lease_tests.rs` | CPU lease テストの environment を共通生成口へ接続 |
| `src/ai/upscale/mangajanai_cpu_tests.rs` | CPU モデル／TRT fallback テストの environment を共通生成口へ接続 |
| `src/ai/ort_environment_policy_tests.rs` (新規) | environment の生成箇所と false の適用を検査する CPU ソース契約テストと、その改変検査。Python 評価ツールの停止順も検査 |
| `scripts/autotag-eval/run_tagger.py` | 別環境の Python ORT も main の最初に `disable_telemetry_events()` を呼び、セッション生成前に停止 |
| `docs/native-dependencies.md` | ORT telemetry の方針、共通入口、テストの対象と限界を記録 |
| この報告書 | 生成経路・回帰テスト・統括への引き継ぎを追記 |

### environment の生成経路の列挙

| 経路 | 結果 |
| --- | --- |
| GUI の `AiRuntimeInitOwner` → `AiRuntime` | DirectML の `ensure_ort_initialized` → 共通生成口。CPU 用の検出器カタログ検査も同じ入口 |
| Remote / materializer / AI 各機能 | 本体の共有 runtime / environment を使い、新規の独自生成口は無い |
| `ensure_ort_initialized` の TensorRT pack | pack 用の `ort::init_from` 成功後も同じ共通生成口。pack 不在／読み込み失敗時の DirectML 経路も同じ |
| TRT 推論 worker (`trt_worker_runtime`) | `AiRuntime::new_with_backend(TensorRt)` を通り、上記と同じ |
| TRT builder (`tensorrt_builder`) | `AiRuntime::new_with_backend(TensorRt)` を通り、上記と同じ |
| 本体 src/bin の Rust 開発ツール `bench_ai` (footprint を含む)、`probe_birefnet`、`compare_alpha_upscale`、`build_mangajanai_trt` | 既存の `AiRuntime` 入口を通る。これらに独自の environment build は無い。tools の独立 crate は当初の対象外だった |
| `build_trt_pack` / `crates/*` | 独自の ORT environment 生成は見つからなかった。VLM/ASR は引き続き Vulkan / ggml 系 |
| vendor DLL 直接ロードテスト 6 箇所 | runtime の API24 テスト 1、DirectML GPU テスト 2、ORT ログ量テスト 1、CPU lease 1、MangaJaNai CPU 1。いずれも今回共通生成口へ揃えた |
| 動的ロード失敗テスト 2 箇所 | `ort::init_from` の失敗だけを検査し、environment の `build()` は呼ばない |
| scripts/autotag-eval/run_tagger.py (初回に対象とした Python 評価ツール) | Rust の共通口は使わない別プロセスだが、Python の停止 API を呼んでから `InferenceSession` を作る。手元の Python パッケージの `__init__.py` にこの API の export があることを読み取り確認。tools の Python は当初漏れていた |

初回に確認した Rust の environment 生成 8 箇所 (製品の DLL 選択 2 + テスト 6) は
共通生成口に集約したが、tools/local_adjust_lab の独立した 1 箇所が漏れていた。
EP や Session の builder は environment の生成とは区別する。
設定を無効化する API がエラーを返した場合も、既存の environment build 失敗として呼び出し元へ返し、
telemetry 有効のまま継続する回復処理は追加していない。

### テストの形式・限界と filter

非公開の telemetry bool や SDK の内部イベントを直接読むテストは追加していない。
既存の `diagnostic_entry_tests.rs` の流儀に合わせ、空白と行コメントを除いたソース契約と
その契約を意図的に改変するテストを使う。

- `src` / `crates` / `tests` / `examples` と root の `build.rs` を読み、ORT の生成 API と
  共通関数を使うファイル・参照数の棚卸しが一致することを検査する。vendor / target / build 等や
  link はたどらず、検査自身のソース中の例示文字列も対象外にする。
- builder 型と telemetry 設定の所有は共通関数 1 箇所に限定し、
  `builder.with_telemetry(false).build()` で環境を作ることを確認する。
- false の削除／true への変更、TRT pack の共通生成口の迂回、各 vendor テストの入口の迂回、
  未登録の生成箇所の追加を、契約関数が拒否することを検査する。
- Python は停止 API が main の先頭にあり、既存の唯一の `InferenceSession` より前に
  実行される構造を検査する。

これは現在の API 表記と接続を検査するもので、完全な Rust / Python の意味解析や、
SDK 内部の動作・実際の通信の計測ではない。別名 import、マクロ、低水準 C API 等へ
生成方法を変える場合は棚卸しと検査も更新する必要がある。
特に ORT の telemetry 停止と DirectML 自体のデータ収集条項は同一視しない。

当初追加した 3 件の filter は `test(ai::runtime::ort_environment_policy_tests::)`。
現行は次の追補で 4 件へ拡張し、最初のテストを改名した。同じ module filter で選択できる。
いずれも DLL・GPU・モデルを使わず、製品やデータフォルダを初期化しない。

```text
ai::runtime::ort_environment_policy_tests::all_ort_environments_disable_telemetry_through_shared_builder
ai::runtime::ort_environment_policy_tests::ort_telemetry_guard_rejects_opt_in_and_bypassed_builders
ai::runtime::ort_environment_policy_tests::python_ort_evaluation_disables_telemetry_before_sessions
```

統括向けの未実行コマンド案 (前掲の `$runner` / `$work` を使用):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/telemetry-policy' -WorkDir $work -Command "cargo nextest run -p mimageviewer --lib --no-fail-fast -E 'test(ai::runtime::ort_environment_policy_tests::)'"
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/telemetry-related' -WorkDir $work -Gpu -Command "cargo nextest run -p mimageviewer --lib --no-fail-fast -E 'test(directml_distribution) | test(vendor_ort_loads_api24_environment_session_and_f32_tensor) | test(ai::runtime::directml::) | test(ai::runtime::ort_logging::) | test(ai::upscale::model_lease_tests::) | test(ai::upscale::mangajanai_cpu_tests::)'"
```

portable の共通設定も同じなので、必要な portable check と回帰も統括が実行する。
この追補でもビルド・テスト・製品起動・ネットワーク利用・コミットは行っていない。
引数なしの `cargo fmt` の結果は最終回答に記す。

## tools 漏れの P2 対応 (39d53d354 後)

統括から、独立レビュー (Sol xhigh) は **ACCEPT WITH CHANGES**、指摘は tools 配下の
Rust / Python ORT の停止漏れ 1 件との報告を受けた。`5f660583c` の製品初期化テストの P2 は
閉じた判定との報告も受けた。この追補の再レビュー・コンパイル・テストはまだ行っていない。
前回の「開発ツールも無効化済み」という記録を、上記のとおり初回の限定した範囲の記録へ訂正した。

### 棚卸しと変更ファイル

root の Cargo.toml の workspace member はすべて root package、crates/、tools/ 配下にある。
走査範囲外にある別の member は無い。ORT の dependency 宣言は root package と
`tools/local_adjust_lab` だけだった。vendor・target・生成物を除き、ignore 対象も含めて
リポジトリ全体の Rust / Python ソースを検索した結果、Rust の生成口の追加漏れは
`tools/local_adjust_lab/src/main.rs::ensure_lab_ort_loaded` の 1 箇所。
ここは本体へ依存しない独立 crate のため、本体の helper を公開して依存を増やさず、
その crate の既存の生成口で `with_telemetry(false)` を指定する。

Rust の現行構成は、本体の共通生成口を通る 8 箇所 + 独立 lab の生成口 1 箇所。
本体側の dynamic load 失敗だけを確かめる 2 箇所は environment を作らない。
この追補では本体の製品コードと、閉じたと報告された製品初期化テストは変更していない。

Python は ORT を import する **8 ファイル・9 import・直接の InferenceSession 7 箇所**を確認した。
停止を main だけに限定せず、すべての import 直後で行う。クラスを別スクリプトから直接使う経路や、
遅延 import の入口も同じ設定になる。各 import 直後というソース契約に合わせ、既対応の
run_tagger.py の停止も main から import 直後へ移した。

| 変更ファイル | 経路・変更 |
| --- | --- |
| `tools/local_adjust_lab/src/main.rs` | 独立 Rust crate。ensure_lab_ort_loaded の唯一の build 前で telemetry を false にする |
| `tools/detector_probe/detector_probe.py` | optional ORT import 後に停止。YoloDetector の直接 session 1 箇所を覆う |
| `tools/mangajanai_model/compare_upscale.py` | Model constructor と main の 2 import の直後に停止。constructor の直接 session 1 箇所を覆う |
| `tools/depth_spike/run_compare.py` | module import 後に停止。Model の CPU probe と形別 session cache の直接生成 2 箇所を覆う |
| `tools/depth_spike/measure_vram.py` | module import 後に停止。自身に直接の session 生成は無く、run_compare の Model を使う |
| `tools/depth_spike/check_fp16.py` | module import 後に停止。自身に直接の session 生成は無く、run_compare の Model を使う |
| `tools/depth_spike/check_static.py` | module import 後に停止。固定形 session 1 箇所と run_compare 経由を覆う |
| `tools/depth_model/generate_fixtures.py` | model_oracle の遅延 import 直後に停止。直接 session 1 箇所を覆う |
| `scripts/autotag-eval/run_tagger.py` | 前回の停止を main から import 直後へ移動。直接 session 1 箇所 |
| `src/ai/ort_environment_policy_tests.rs` | Rust/Python の root からの走査、lab の生成口と Python 全 import の検査、各停止を外す改変検査 |
| `docs/native-dependencies.md` | 本体系列と独立 crate の 2 生成口、Python の対象範囲と検査範囲を更新 |
| この報告書 | 前回の範囲誤りを訂正し、全対象・未実施の検証を追記 |

### 検査が停止漏れを検出する理由と限界

走査対象を固定の src / crates / tests / examples から**リポジトリルート**へ変えた。
tools / scripts / root 直下、新しく追加される source root も含む。
`vendor` / `target` / `build` / `.git` / `node_modules` / `.venv` / `venv` /
`__pycache__` / `.pytest_cache` / `dist` / `generated` / `_build` / `out` / `outputs` と link は除外する。
検査自身の Rust ソースにある例示文字列も走査対象外。Rust 6 ファイルと Python 8 ファイルの
棚卸しに照合し、未登録の ORT 利用・生成箇所の追加を検査失敗にする。

- Rust は既存の本体の共通口への接続と false の適用に加え、lab の生成関数内で唯一の build が
  `.with_telemetry(false).build()` であることを検査する。lab の false を削除／true に置換する
  改変が、契約関数に拒否されるテストを追加した。
- Python はファイルごとの import 数・直接 session 数・停止数が一致し、各
  `import onnxruntime as ort` の直後に停止 API があることを検査する。
  compare_upscale の 2 import を含む全 9 停止を一つずつ削除する改変、telemetry の再有効化、
  未登録の tools スクリプトを追加する改変が拒否されることを検査する。
- ローカルの改変検査もまだ実行していない。「外すと落ちる」はこの契約のコード上の条件で、
  実際に変更を外して流した成功／失敗の報告ではない。

これらは空白と行コメントを除いた現在の API 表記・参照数・呼び出し位置の検査であり、
完全な Rust / Python の意味解析や全 call graph の検査ではない。import の別名、
macro / 動的 import、低水準 API などへ変更する場合は検査と棚卸しを更新する必要がある。
除外した依存物や生成物・リポジトリ外のコードの内部、SDK の内部動作、実際の通信は検証しない。
ORT の停止と DirectML / OS 全体の通信の不在は同一視しない。

### 統括が流す検証

filter は引き続き `test(ai::runtime::ort_environment_policy_tests::)`。現行の正式名は次の 4 件。
すべて DLL / GPU / モデルを読み込まないソース検査で、本物の profile は使わない。

```text
ai::runtime::ort_environment_policy_tests::all_ort_environments_disable_telemetry_at_reviewed_builders
ai::runtime::ort_environment_policy_tests::ort_telemetry_guard_rejects_opt_in_and_bypassed_builders
ai::runtime::ort_environment_policy_tests::python_ort_evaluation_disables_telemetry_before_sessions
ai::runtime::ort_environment_policy_tests::python_ort_telemetry_guard_rejects_removed_stops_and_new_sessions
```

独立 crate の Rust 変更のコンパイル確認は **`cargo check -p local_adjust_lab`** が必要。
本体の source guard が緑でも、この独立 crate をコンパイルした証拠にはならない。
以下は統括向けの未実行コマンド案 (前掲の `$runner` / `$work` を使用)。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/tools-policy' -WorkDir $work -Command "cargo nextest run -p mimageviewer --lib --no-fail-fast -E 'test(ai::runtime::ort_environment_policy_tests::)'"
powershell -NoProfile -ExecutionPolicy Bypass -File $runner -Owner 'directml-1015/local-adjust-lab' -WorkDir $work -Command 'cargo check -p local_adjust_lab'
```

この追補もビルド・テスト・製品起動・ネットワーク利用・コミットは実施しない。
Python の構文だけは ORT や対象スクリプトを import せず、標準ライブラリの AST parse で確認できる。
引数なしの `cargo fmt` と静的検査の結果は最終回答に記す。

2026-12-08 追補: 走査 root 以外で直下に `.git` (file / directory) を持つ別 checkout を除外し、root 直下の `target-*` も `.gitignore` に合わせ除外。submodule は無い (gitlink 0 件、`.gitmodules` なし)。
一時 fixture で root の保持・入れ子 checkout の除外と marker 除去後の走査、root の Cargo 出力先の除外を検査する 2 件を追加 (未実行)。filter は `test(ai::runtime::ort_environment_policy_tests::)` (現行 6 件)。
