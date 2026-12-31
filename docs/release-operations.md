# リリース運用メモ (past-release field notes)

このドキュメントは **[release-checklist.md](release-checklist.md)「リリース手順チェックリスト」の補助資料**。
チェックリスト本体 (Phase 0〜5) が「何を順にやるか」の正本で、ここは過去リリースで
実際に踏んだ **落とし穴・判断基準・復旧手順** を恒久メモとして 1 か所に集めたもの。
開発担当からClaudeCode Opusの公開タスクへ引き継ぐときの「地雷マップ」として使う。

- 正本 (手順そのもの): [release-checklist.md](release-checklist.md) の「## リリース手順チェックリスト」。
- 具体の確定値 (MS Store の Installer parameters・年齢区分・確定 URL 等) は
  [release-checklist.md](release-checklist.md) Phase 5 を参照。ここでは重複させない。
- このメモに個人情報・認証情報・証明書拇印・注文番号などは載せない
  (証明書 subject / 拇印は `scripts/sign-files.ps1` と環境変数に閉じる)。
- mIV Sound 説明ページの公開前は `python scripts/gen-effetune-docs.py --check` を通す。
  [派生版計画 §10](effetune-fork-plan.md#10-マニュアル製品ページ公開文書) が正本で、
  [版更新手順](effetune-integration-plan.md#105-説明ページの版を上げる手順-2026-10-12) に従い、
  版番号なしの `manual/sound/` の内容を更新し、htdocs コミット後に再生成した sitemap と同時公開する。
  目次を含む公開ページには版を表示しない (§1.905)。版は `SOURCE.md` との照合に使い、版だけの更新では生成物・URL・転送規則は変わらない。
  固定 URL への移行時は残存版ディレクトリ・旧生成物を明示的に除き、旧 URL から1回で固定 URL へ送る301も反映する。
  サーバにだけ残るファイルも現行生成物一覧による規則で転送する（ファイル存在検査は使わない）。
  名称と通知は派生版計画 §2、保存と一度だけのコピー移行は §4〜5、ポータブル取り込みは §6 と F3 実装記録を参照する。

---

## 開発と公開の担当・引き継ぎ

公開準備・公開作業はClaudeCode Opusが主導する (担当範囲は2026-09-09決定を継続)。
2026-12-23のモデル更新後は **ClaudeCode Opus 5.6 / high** が管理・設計・検収と公開を担当する。
開発の実装・テストは **GPT-6.2 Sol / high** (2026-12-29 から)、独立レビューは別担当の **GPT-6.3 Astra / high** とし (2026-12-16 から。小さな変更は GPT-6.1 Sol / xhigh)、
難しい設計・原因調査の追加確認に限り **GPT-6 Astra / medium** を使う。
モデル分担の正本は [model-roles.md](model-roles.md)。

- 公開担当の範囲はCLAUDE.mdのPhase 0〜5。更新履歴・版番号・告知用データの更新、
  リリースゲート、配布ビルド・署名、GitHub Release、サイト反映、配布チャネル申請を担当する。
  定型作業はOpusがチェックリストに沿って進め、Codexの親役や自動レビューは必須にしない。
- 開発側は対象branch/worktree・commit、含める変更、既知の問題、実施済み検証のログと
  適用条件、未実施の確認、成果物の所在をまとめて渡す。既存の検証台帳を参照し、
  担当変更だけを理由に再レビュー・再テスト・再ビルドしない。配布用の必須build/gateは実施する。
- 公開中に製品コードの不具合、依存更新、build・署名・配布スクリプトのロジック変更が
  必要になったら、Opusの設計・指示とSolの実装・独立レビューによる開発作業へ切り分ける。
  修正commitと必要なレビュー・検証結果を受け取って公開を再開する。
  版番号・更新履歴・告知用テーブル等の定型更新は公開担当の範囲。
- 既存のユーザー承認、署名・成果物確認、実アプリ検証の明示了承、実データ保護は維持する。
  対象差分・環境が変わった場合は [検証結果の再利用条件](development-build-and-test.md#検証の担当と結果の再利用)
  に従って必要な検証をやり直す。公開手順にない追加レビューを慣例で増やさない。

## 依存物の更新確認

リポジトリルートで `.\scripts\check-dependency-updates.ps1` を実行する。
Cargo.toml の `[patch.crates-io]` と変更記録を持つ直接 path 依存 (unrar 等) の版・変更記録、
PDFium / FFmpeg / LibRaw の既存 check、ONNX Runtime DirectML (NuGet)、EffeTune Mixwright、
VST3 SDK、Rust stable、VC++ ランタイムの版、`cargo update --dry-run` の更新可能件数と
主要なクレートを ASCII の Markdown 表で標準出力と `target/dependency-updates/YYYY-MM-DD.md` に出す。
README の mImageViewer patch 節も変更記録として扱う。

依存物のダウンロード・更新・インストールは行わず、Cargo.lock や vendor は変更しない。
書き込む成果物は日付別レポートのみ (同日再実行は上書き)。Cargo は問い合わせ用の registry
メタデータキャッシュを更新する場合がある。ネットワーク失敗は行ごとに `unavailable`、
bash が無ければ既存 check は `skipped (bash not found)`、VC++ の最新版は `manual check` とする。
Git for Windows の bash は標準配置、`git --exec-path` からの相対配置、`where.exe bash` の
順に探すため、PowerShell の PATH に無くても使える。Windows 配下の WSL bash は選ばない。
VST3 SDK は `vX.Y.Z_build_N` の版・build 番号を比較して最大のタグ 1 つだけを表示し、旧形式は除く。
通信不要の模擬応答テストは `.\scripts\test-check-dependency-updates.ps1` で実行できる。
`CARGO_NET_OFFLINE=true` の環境では Cargo の結果がローカルキャッシュに基づく旨を明記する。
終了コードは常に 0 で、更新の採否は人が判断する。月 1 回の自動実行もある。
更新を採用した場合は変更記録に従ってローカル変更を付け直し、個別の互換性・ライセンス・
リリース確認手順を続ける。

## 1. 全体の位置づけ

- **配布ビルドは `scripts/build-dist.ps1` 一発**。Rust 全体テスト → idle-health 解析テスト
  → clean → core → remote → EPUB worker → MCP → editor → launcher → ISCC (installer) → portable を 1 コマンドで実行し、
  テスト通過後に**ワークスペースパッケージを `cargo clean --release`**
  してから実コンパイルするので stale 出荷が構造的に起きない。署名は既定 ON。
- **通常の開発反復とcore内Windows native挙動の実機確認は
  `scripts/build-dev.ps1`** (core + remote + EPUB worker + MCP + editor、軽量Cargo profile、通常のAPPDATA profile、
  launcher省略用FFmpeg DLLだけloose配置)。launcher／release最適化／埋め込みasset／
  変更したVST3 bridgeなどrelease構成依存の確認だけ `scripts/build-release.ps1` 単体を使う
  (cleanなし・署名は `-Sign` 指定時のみ)。**どちらも配布物の生成には使わない**。
- ただし、エージェントは通常版の `target\release\mimageviewer*.exe` を起動しない。
  `target\dev-runtime\mimageviewer-core.exe` も同じ実設定を使うため起動しない。通常profileは
  起動確認だけでもmigration・bak rotation・quarantineが発生し得る。自動UI検証は
  `scripts\prepare-portable-smoke.ps1` が作る `target\portable-smoke\` の使い捨て
  ポータブル環境だけで行い、実設定が必要な確認はユーザーへ手順を渡す。

release wrapper の出力は `<repo>\target\release` に固定する。追加 Cargo 引数は process 停止/build 前に
allow-list で検査する (正確な一覧は `mcp-integration-plan.md` §15.8)。各 build は Cargo の
`compiler-artifact.executable` を固定出力と照合し、不一致なら署名/次の build/内包へ進めない。
環境変数・利用者の Cargo 設定による出力変更も、この実際の生成物の照合で検出する。
launcher/MCP は image path がその build の出力 exe と一致するものだけを停止・拒否する。
インストール先で AI アプリが使っている launcher/MCP と、path 不明のこの2名は対象外。
更新は core の終了要求後に launcher を退避して置き換え、AI アプリと使用中の launcher は閉じない。
アンインストールは従来どおり core の終了要求後に MCP marker を検査し、利用中/確認不能なら中止する
([次のリリースの課題](next-release-backlog.md) §1.789 A-1)。
単体 exe / portable を手で置き換える時も、AI アプリを先に終了する。

---

エージェントから配布ビルドする場合は `scripts/build-dist.ps1 -PreserveRuntime` を使う。
このビルドが置き換えるプロセスとの競合は停止せず拒否し、APPDATAのVST3キャッシュを保持する。
開始時の確認と子のrelease/portableビルドは共通の関数で対象を選ぶ。launcher・MCP・browser hostは
各ビルドの出力exeとの完全一致、それ以外の5名はリポジトリの下を対象にする。release/distではさらに
ワークスペースと同じ版の `%APPDATA%\mimageviewer\runtime\<版>` のcore・remote・EPUB workerと、
対象（リポジトリの下・同じ版のランタイム）を親に持つ、または親がもういないAPPDATAのVST3 host・Susie workerを対象にする。
別の版のインストール版とその補助は使い続けられる。同じ版のインストール版は見分けられないため対象となり、
先に閉じる必要がある。5名の実行パス、または補助の親子判定に必要な作成時刻が読めなければ、
何も止めずにPID・名前を挙げて失敗する。portable単体はAPPDATAのランタイム・補助を対象にしない。
releaseビルドの最後に、止めなかったAPPDATAのプロセスのPID・名前・パスを表示する。
作った `target\release\mimageviewer.exe` を試す前にそれらを閉じる。残っていると単一起動の仕組みで稼働中の版が前に出る。
必須テスト・clean・埋め込み前の署名順は維持する。子の `test-full.ps1` 内でのみ
クラッシュダイアログを抑止し、失敗の終了コードは保持する。
通常データを使うアプリの起動や実機操作は、このビルド指定に含まれない。
詳細は [開発ビルドとテスト](development-build-and-test.md) を参照。

## 2. ビルドの信頼性

### 2.1 stale core cache (最重要・過去に stale 出荷しかけた)

- **症状**: `cargo build --release --bin mimageviewer-core` が数秒 (例 0.5〜0.7s) で
  `Finished` と返し、`Compiling mimageviewer` 行を出さずに **古い core.exe を残す**。
  launcher はその core を `include_bytes!` で内包するので、最新コミットを含まない
  バイナリを配布しかける。
- **原因**: ポータブルビルドが同じ出力を別フレーバーで触り得ること、および cargo の
  release フィンガープリント / incremental の取りこぼし。**mtime は当てにならない**
  (cargo はキャッシュ品をコピーするだけのときも出力 mtime を「今」に更新する)。
- **確定対策**: **`build-dist.ps1` を使う** (冒頭で clean するので stale 不可能)。
  portable core は専用 `target-portable` dir に分離済みで、非 portable core を上書きしない。
- **診断用の手動復旧** (`build-release.ps1` が stale に見える原因を切り分ける場合のみ):
  - 「Compiling 行なしの数秒完了」を見たら疑う。**正常な full recompile は core で 3〜4 分**。
  - `cargo clean --release -p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor -p mimageviewer-browser-host -p mimageviewer-launcher`
    してから 7 段ビルドし、
    現行ソースから再コンパイルできることを確認する。
  - **文字列 grep で stale 判定しない** (消えたはずの UI 文字列が別箇所に正規に残っていて
    誤判定する。過去に実際に踏んだ)。
  - launcher の mtime > core / remote / EPUB worker / MCP / editor / browser-host の mtime はビルド順の参考にしかならず、内包物が現行ソース由来で
    あることの証明には使わない。
  - **この診断ビルドは出荷しない**。原因解消後、最終成果物は必ず `build-dist.ps1` を先頭から
    実行して clean → core → remote → EPUB worker → MCP → editor → browser-host → launcher → installer → portable を作り直す。

### 2.2 stderr trap — ビルドスクリプトに `*>&1` を付けない

- `build-release.ps1` は内部で `$ErrorActionPreference='Stop'` のまま `& cargo build` を呼ぶ。
  エージェントのツールから **`*>&1` でストリームをマージして呼ぶと**、cargo が進捗を
  stderr に書く最初の行が NativeCommandError として terminating 化し、**ビルドが即 exit 1
  で死ぬ**。
- **回避**: (A) スクリプトを素で `& scripts\build-release.ps1` (パイプ/マージなし) で呼ぶ、
  または (B) cargo 7 段を直接実行する。どちらも stderr をリダイレクトしない。

### 2.3 7 段ビルドの正しいコマンド (順序不変: core → remote → EPUB worker → MCP → editor → browser-host → launcher)

先頭の core／remote／EPUB worker／MCP／editor／browser-host の release exe 6 本が launcher の build.rs の前提となる。

署名時の補足: SimplySignログイン済みでも、制限された実行環境のsigntoolが
`No certificates were found that met all the given criteria`で失敗する場合がある。
v3.7.0では証明書一覧が見えていても非昇格の署名は失敗し、同一コマンドを承認済みの
昇格環境で実行すると成功した。ログイン切れや秘密鍵故障と即断せず、実行hostと権限条件を照合する。
証明書の選択条件を緩めたり、署名を省いたりしない。通常データ保持には`-PreserveRuntime`を維持する。

```
# 本体 (package "mimageviewer" 内の bin なので -p 不要)
cargo build --release --bin mimageviewer-core
# リモートサービス (同じ remote-ipc protocol source + 配布用 Web UI 資産内包)
cargo build --release -p mimageviewer-remote --bin mimageviewer-remote --features embedded-web-assets
# EPUB 変換器 (launcher が内包)
cargo build --release -p epub-pdf-worker --bin mimageviewer-epub-pdf
# MCP adapter (launcher が内包、console subsystem / CRT 静的リンク)
cargo build --release -p mimageviewer-mcp --bin mimageviewer-mcp
# 音楽ビデオエディタ (launcher が内包)
cargo build --release -p musicvideo-editor --bin mimageviewer-musicvideo
# ブラウザ連携の host (launcher が内包)
cargo build --release -p mimageviewer-browser-host --bin mimageviewer-browser-host
# ランチャー (bin "mimageviewer" は package "mimageviewer-launcher" 側にある)
cargo build --release -p mimageviewer-launcher --bin mimageviewer
```

- **bare `cargo build --release --bin mimageviewer` は失敗する**
  (`no bin target named mimageviewer in default-run packages`)。root package の bin は
  `mimageviewer-core` で、`mimageviewer` bin は launcher パッケージにあり、launcher は
  workspace default-members に入らないため。**必ず `-p mimageviewer-launcher` を付ける**。
  (Cargo.toml で code-verified。CLAUDE.md「FFmpeg LGPL DLL 管理」節の build 順序記述も
  2026-07-16 にこの `-p` 付き形へ修正済み。)
- VST3 ブリッジ (C++) を変えていなければ `build-dist.ps1 -SkipVst3Bridge` で cmake 再ビルドを省ける。
- エディタを署名する場合は launcher 内包前に署名する。portable は `target-portable` で同じ製品 bin を
  ビルドし、core の隣へ loose 同梱してから署名・zip 化する。通常／portable の clean と最終 PE gate にも
  エディタを含める。インストーラの配置対象は launcher のままなので `.iss` の変更は不要。
- エディタは未保存編集を持つため `Stop-Process` の対象にしない。出力先のエディタが稼働中なら保存・終了を
  求めてビルドを中止する（`-PreserveRuntime` の有無に関係なく、portable のフォルダ置換も保護する）。

### 2.4 MCP の配布経路の検証 (担当者が sandbox 外で実行)

`scripts/mcp_stdio_check.py` は指定した1 command だけを直接起動する。AI アプリの設定を読まず、
`initialize` → `notifications/initialized` → `tools/list` → 任意の `tools/call` の応答、標準入力を
閉じた後の終了コードと所要時間を JSON で報告する。エージェントは製品を起動しない。

launcher 単独は APPDATA と data dir の両方を一時的な検証先へ向ける。core は起動しないので、
`initialize` が成功し、`tools/list` が `miv_status` だけを含む成功応答を返し、`miv_status` を呼ぶと
「mIV が起動していません」の tool error を返すのが期待結果。その後、標準入力の EOF で標準出力・
標準エラーも EOF となり、終了コード 0 で自然終了することまで確認する (通信検査自体は成功)。

一般の JSON-RPC error 応答も応答一覧とエラー欄へ記録し、その時点で後続要求を止める。その場合も
強制終了せず、標準入力を閉じて両出力の EOF と自然終了のコードを確認する (client の終了コードは 1)。
期限超過や不正なプロトコルでは、検証対象を強制終了してその結果を報告する。

```powershell
$mcpCheckRoot = Join-Path $PWD 'target\mcp-launcher-check'
python -I .\scripts\mcp_stdio_check.py --env "APPDATA=$mcpCheckRoot\appdata" --call miv_status -- .\target\release\mimageviewer.exe --mcp --data-dir "$mcpCheckRoot\data"
```

tool の成功は別途了承した使い捨て portable core を動かした状態で、その data dir を指定して見る。
portable は launcher でなく同梱の adapter を直接指定する (`--mcp` は付けない)。

```powershell
python -I .\scripts\mcp_stdio_check.py --call miv_status -- .\target\portable-smoke\mimageviewer-mcp.exe --data-dir "$PWD\target\portable-smoke\data"
```

通常の `%APPDATA%\mimageviewer\runtime` が検証前後で変わらないこと、並行する2本の launcher の
片方を終えても MCP marker が残り、最後の終了で消えることも担当者が確認する。
AI アプリ利用中の更新は AI アプリと launcher を閉じずに成功すること、アンインストールは従来どおり
拒否されることを分けて確認する (§1.789 A-1)。製品ではない exe による隔離試験は
`scripts/test-installer-launcher-swap.ps1` を使う。RM 除外の確認はセッション開始・照会成功のログと、
除外なしの対照での launcher の正規 path の登録を必須とし、RM が動かない環境では成功扱いにしない。
Codex CLI は検証 client に使わない。

---

## 3. テストゲート

実アプリを起動・操作するperf/idle/page-turn/UI smokeは、非対話のテストゲートと分離する。
リリース前に対象と所要時間をまとめて利用者へ提示し、**明示了承後だけ実行**する。
会話中の「これから操作を控えて」という予告は了承の代わりにならない。
[実アプリ検証の実行確認](interactive-release-verification.md)を、CLAUDE.md Phase 2の
perf/idle検証および実アプリsmokeの実行前に適用する。必須検証を免除するものではない。
通常の開発・buildからの自動起動は行わず、未了承・未実施はリリース記録へ残す。

- **リリース直前に `scripts\test-full.ps1` を RUN する** (パイプ無し・real exit code を確認)。
  通常 workspace test に加え、`pack-build-tools` feature で単体テストを持つ補助 bin 2本も
  同じlib buildに含めて実行する。
  `build-dist.ps1` は clean 前にこのゲートを自動実行するため、通常は別実行不要。
  `-SkipRustTests` は同一ソースでテスト済みの署名・packaging 再試行にだけ使う。
  「コンパイルが通る」だけでは不十分 — **実行して初めて stale assertion が出る**
  (過去に統合テストの実行時 failure を push 直前に踏んだ)。
- `cargo test --bin mimageviewer-core` は `tests/` 配下の統合テストを**実行しない**。
  `test-full.ps1` の `cargo clippy --locked --all-targets` は tests/ を**コンパイルするだけで実行しない**。
- **`cargo test 2>&1 | tail -N` を使わない**: ① tail の exit 0 が cargo の失敗を隠す、
  ② cargo は最初に失敗したバイナリで停止するので tail には末尾しか出ない。
  background 実行 (real exit code が返る) + 全文確認で見る。
- **フレーク対策**: lib unittest に並列 / リソース感受性のフレークが複数ある
  (共有グローバル Win32 フレーム依存のキーマップテスト、多数同時オープンの索引テスト、
  transient なキャンセルテスト等)。いずれも単体では通る。高負荷時に別々のテストが順に
  落ちたら、個別に潰す前に対象を絞った nextest を1並列で確認する:
  `cargo nextest run -p mimageviewer --lib -E 'test(/<対象のテスト名>/)' --test-threads 1 --retries 0 --no-fail-fast --no-tests fail`。
  全体確認は上記の `scripts\test-full.ps1` を使い、統合テスト全体を `cargo test` で同じプロセスに入れない。
- stale テストは「設計が変わった (期待が古い)」のか「実バグ」かを切り分けてから直す。
- 単体テストと hitch 検査だけでは、短い work を高速で再投入する「速い無限ループ」を
  検出できない。**毎リリースの正規手順はReleaseChecks suite**（2026-10-11利用者採用）。
  **2026-11-21 から、公開前にサブ PC のキットで流す** (作成・依頼・照合の手順は
  [リリース手順チェックリスト](release-checklist.md) 9.6、キットの仕組みは
  [自動化計画 §11](release-check-automation-plan.md#relcheck-subpc-kit))。以下はメイン PC で流す場合の経路。
  利用者がrepository rootのPowerShellで次を実行する:

  ```powershell
  .\scripts\ui-smoke.ps1 -Scenario ReleaseChecks -InteractiveApproved
  ```

  build／隔離seed、5 idle（前面・背面・動画ピン・tray読込中／完了後）、cached／uncached perfを
  一つのrunで確認する。同一ソースの診断artifactが検証できる場合だけ `-SkipBuild` を追加する。
  FFmpeg CLIがPATHに必要。seed込み約5〜8分＋初回build（採用確認日のbuildは約7.5分）。
  **他アプリ窓を最小化し、build待ちを含め終了までPCに触れない**。foreground不成立は保存し、
  環境を整えた別runで再実行する。採用はエージェントへの起動了承ではなく、上記の明示了承と
  通常profile起動禁止・使い捨てportable／設定保護を維持する。full gate／buildへ自動連結しない。
  `target/ui-smoke/runs/<run-id>/summary.json`／`release-record.md` の全case・終了codeを確認する。
  0=PASS／PASS_WITH_WARNINGS、1=FAIL、2=SKIPPED／環境不成立。既知startup gap（frame 1→2、
  測定操作前のoverlay、上限500ms）は時間付きで別記し、他の停止や証拠不足を免除しない。
  手動 `perf_smoke.ps1`／`perf_smoke.sh`／`check-idle-health.ps1` はfallback／診断に残す。
  UI／I/O変更版の実データ、変更したnative入力／IME／DPI、実[×]／tray復帰、配布版の厳密性能は
  別に必要な確認を残す。手順・閾値は [idle-health-check.md](idle-health-check.md)、
  分類・採用証跡は [自動化計画](release-check-automation-plan.md) を参照する。

### 3.1 全 PE と app-local VC runtime gate

`build-dist.ps1` は installer と portable の生成後、DONE 表示前に
`scripts/check-vcrt-pe-dependencies.ps1` を実行する。release の launcher / core / remote / EPUB worker / MCP / editor、
installer wrapper、portable directory 配下、および埋め込み元 PDFium / DirectML ORT / FFmpeg /
Susie / VST host / EffeTune plugin PE (`.vst3` を含む) を検査対象にする。各 input の SHA-256、machine、linker version、direct imports は
`target/vcrt-pe-reports/` の JSON に残る。

Microsoft VC/Redist 由来の `msvcp140.dll` / `msvcp140_1.dll` / `vcruntime140.dll` /
`vcruntime140_1.dll` は `vendor/vcrt/provenance.json` が正本で、全4本同一版、最低14.44、x64、
manifest exact hash、Microsoft Authenticode Valid を必須とする。package 内コピーも canonical と
exact 一致させ、各配布 exe の隣に4本揃わなければ fail する。
EffeTune pluginの依存は `data_dir/vst3/hosts/<host+CRT SHA256>/mimageviewer-vst3-host.exe` の
processで解決する。同梱CRT4本は非検索subdir `vcrt/`。System32の全4本が存在・版数読取可能で
各DLLのfile versionが同梱版以上なら全4本System32、他は全4本同梱を選ぶ。選択元と両版数をlogへ記録し、
依存順に絶対pathからpreloadする。途中で混在させず、load不能なら理由を記録して停止する。
旧host／CRTの上書きはせず、同一bytesは再抽出しない。
直接起動テスト用にもCMakeが `vendor/vst3-host/vcrt/` へ公式CRT4本を配置する。
`build-dist.ps1` のfull gateはrelease buildより前なので、事前にCMake buildまたは
現ソース一致のhost＋CRTセットの復元を済ませる。exeだけを復元してfull gateへ進まない。
両scriptのテスト前preflightはhostを起動せず、CRT4本と公式正本の完全一致を検査する。
同梱CRTはWindows Updateで更新されないため、native dependency更新時に正本と実体を一体で更新する。

`onnxruntime*.dll` も Microsoft Authenticode Valid を必須にする。既知4名以外の `msvcp*` /
`vcruntime*` / `concrt*` import は依存 closure の再設計が必要なので fail とする。artifact の machine
条件は一律ではなく、通常 x64、Susie worker と Inno Setup bootstrapper は x86 を許容する。
Microsoft 署名済み CRT / ORT は mIV の署名処理へ渡さず、元署名を保持する。TensorRT pack は
setup、build、upload の各入口でも同じ gate を通し、`INSTALL_OK` 作成や公開より先に失敗させる。

---

## 4. コード署名 (v2.3.0 以降・全配布 PE)

- **前提**: 署名前に SimplySign Desktop を起動しログインしておく (クラウド鍵を仮想カードで
  提供、セッション期限あり)。証明書は Certum Open Source Code Signing。
- **自動事前チェック (2026-10-24)**: SimplySign のセッション認証が切れていても、証明書の公開情報は
  ストアに残ることがある。`Assert-MivSignReady` は証明書の存在確認に続き、**実行中の PowerShell host exe を
  毎回新しい一時ディレクトリへコピーして試し署名**する。原本や配布成果物は変更しない。
  タイムスタンプなしの署名を1回、RFC3161タイムスタンプ取得を最大3回（失敗間隔3秒）、`verify /pa` を行い、
  成否にかかわらず一時ディレクトリを削除する。
  鍵の署名失敗は `signing key is not usable`（SimplySignのログイン／セッション、SCardSvr／CSP、実行host・権限を確認）、
  タイムスタンプ失敗は `timestamp server not reachable`（表示URLのネットワーク／TSAを確認、変更は `MIV_SIGN_TS`）として、
  signtoolの診断出力とともに区別する。検証失敗も停止する。
  `build-dist.ps1`、`build-release.ps1 -Sign`、`build-portable.ps1 -Sign` は各入口でclean／build前に自動実行する。
  単独で事前確認する場合も、次の呼び出しだけでよい。

  ```powershell
  . (Join-Path (Resolve-Path 'scripts').Path 'sign-files.ps1')
  Assert-MivSignReady
  ```

  通常は数秒だが、過去にはsigntoolが5分以上進まなかった記録もあり、時間上限は保証しない
  （[v3.7.0の記録](v3.7.0-release-preparation.md)）。開始時に使える鍵が長時間のbuild中に使えなくなる場合は
  防げない。最終成果物の署名・検証は従来どおり必須で、証明書選択条件も変更しない。

- **落とし穴 2: `SCardSvr` と SimplySign の鶏卵問題** (v2.9.1 で 30 分溶かした)。症状は
  「No certificates」ではなく **`SignTool Error: The specified CSP could not be found.`**。
  証明書は前セッションのぶんがストアに残るので、以前の存在確認だけの事前チェックは通ってしまった。
  現在の `Assert-MivSignReady` は試し署名でこの失敗も検出する。
  - 原因: SimplySign の仮想リーダーは**ユーザーモードで `SCardSvr` に登録する**方式だが、
    `SCardSvr` の起動トリガーは「**物理**リーダーの DEVICE INTERFACE ARRIVAL」しかない。
    サービスが止まっていると登録できず、登録が無いのでサービスも起動しない。しかも
    `SCardSvr` はリーダー 0 件だと数分で自動停止するため、先に手動起動しても間に合わない。
  - **順序が重要**: ① 管理者 PowerShell で `Start-Service SCardSvr` → ② `Running` を確認したら
    **続けてすぐ** SimplySign Desktop を起動し直してログイン。仮想カードが登録されると
    サービスも起動したままになる。
  - 準備完了の判定はトレイ通知「SimplySign connected / Amount of cards available: 1」、
    または `certutil -scinfo` に Reader Name が出ること。
  - 毎回避けたければ `Set-Service SCardSvr -StartupType Automatic` (管理者)。
- **R2 host identity gate (2026-10-02)**: CMakeのsourcehash markerを現CMakeLists／include／src／testsと照合する。
  計算は `scripts/vst3-host-identity.ps1` をCMake／validatorで共有し、CRLFだけをLFへbyte正規化する。
  他byteは保持する。core.autocrlfによるcheckout差を無視し、実ソースの変更は検知する。
  `build-release`／`build-dist`の署名前・core埋込前・最終gateと非portable coreのbare cargo releaseでも必須。
  `-SkipVst3Bridge`／SDK欠落時は一致するvendor hostのみ再利用できる。APPDATA等からのcopy fallbackはない。
  一致しなければCMakeで再buildしSHA256／sizeを記録する。実host確認は承認済み手動検証へ分ける。
- **署名順序 (include_bytes! のため「埋め込み前」に内側から署名)**:
  vendor 埋め込み対象 (pdfium / susie32 / vst3-host / FFmpeg 6 DLL / staging の EffeTune plugin PE) → core + remote + EPUB worker + MCP + editor → launcher →
  setup.exe → portable の loose PE。この順を崩すと APPDATA 展開後のコピーが未署名になる。
  mIV Sound は `vendor/miv-sound/` を target staging にコピーしてから全 PE を署名する
  (plugin binary の `.vst3` も PE)。vendor 原本を変更せず、`MIMV_EFFETUNE_DIR` を staging に向け、
  `build-release.ps1` の launcher build と dependency gate が同じ署名済み実体を使う。
  署名前に `third_party/miv-sound/<ver>/manifest.sha256` の全ファイル名・SHA256を照合し、署名後stageは有効な指定発行元署名と
  PEのchecksum／証明書以外の一致を検査する。VERSIONと3通知原文も照合し、更新時は
  `third_party/miv-sound/<version>/` を明示承認で更新する。about の通知rootも同じ定義に従う。
  同梱名・版・root の正本は `config/miv-sound.rs`。候補IDのビルド→確認→承認、ctest記録、
  外部バックアップは [mIV Sound のビルド](miv-sound-build.md) を参照。配布ビルドでmanifestを作り直さない。
- **`onnxruntime*.dll` と app-local VC runtime 4本は Microsoft 署名済みなので再署名しない**。
  `*.onnx` は PE でないので対象外。
- `build-dist.ps1` は**署名を既定 ON** (`-NoSign` で回避)。実装は `scripts/sign-files.ps1`
  (証明書 subject は既定値、拇印固定は `$env:MIV_SIGN_SHA1`、TS 変更は `$env:MIV_SIGN_TS`)。
- **検証**: 最終成果物 (単体exe / setup.exe / portable の mimageviewer.exe) に
  `signtool verify /pa /v <exe>` を走らせ、証明書チェーンと **RFC3161 タイムスタンプ**を確認。
- **新証明書は SmartScreen 評価が未蓄積**なので、公開直後は「不明な発行元」警告が出る場合が
  ある (ダウンロード実績が貯まると解消)。

---

## 5. 依存物: FFmpeg LGPL ソース同一性

- **リリース前の FFmpeg 確認は同梱 DLL の `ProductVersion` を正とする**:

  ```powershell
  Get-ChildItem vendor\ffmpeg\bin\*.dll | % { $_.VersionInfo.ProductVersion }
  ```

- **`vendor/ffmpeg/VERSION`、`scripts/setup-ffmpeg.sh check`、実 DLL の `ProductVersion` を
  三者照合する**。`setup-ffmpeg.sh` は BtbN のローリング `latest` release を使わず、最新の
  `autobuild-*` release からコミット hash 込みの版付き資産だけを選ぶ。資産名に `-latest-` が
  入る場合はエラーで停止するため、`check` は版付き資産名どうしを比較する。
- `check` が新版を報告しても、リリース直前に無条件更新しない。更新するか次版へ見送るかを決め、
  更新した場合は VERSION の版・実 DLL の版・対応ソースを同じ commit に揃える。
- **やること**: サイトの `htdocs/mimageviewer/ffmpeg-<VER>-source.tar.xz` と index.html の
  LGPL 節を **実 DLL のバージョン**に合わせる。BtbN ビルドはタグの N コミット後
  (`-1-g<hash>`) のことがあるので、release tarball に加えて**該当コミット**も明記し、
  旧版向け tarball は残す。`scripts/collect-ffmpeg-lgpl-info.ps1` を流して
  `GPL leak check: OK` と `--enable-version3` を確認する
  (正本: [ffmpeg-lgpl-source-distribution.md](ffmpeg-lgpl-source-distribution.md))。
- アプリ内 LGPL 通知 (`src/ui_dialogs/about.rs`) と `installer/readme*.txt` は
  バージョンをハードコードせず mikage.to を参照する作りなので、**htdocs の更新だけで足り、
  この対応のための再ビルドは不要**。

---

## 6. GitHub Release

- **更新履歴は公開前に必ずユーザー承認を得る** (Phase 0)。機能名・説明の誤り、次期版扱いの
  項目混入はユーザーでないと判断できない。公開後修正はタグ打ち直しの手間を生む。
- **公開済みタグの打ち直しは例外操作**。ユーザー承認を得たうえで、まず
  `gh release view vX.Y.Z --json isDraft,isImmutable,tagName,url,assets` で状態と添付を記録する。
  `isImmutable=true` ならタグの変更・削除はできないので停止し、公開済み Release を触らない。
  - remote tag を先に削除すると Release が Draft に転落し URL が `untagged-...` 化し得るため、
    **remote delete はしない**。本プロジェクトの通常タグと同じ lightweight tag を正しい commit へ
    `git tag -f vX.Y.Z <correct-commit>` で移し、`git push --force origin refs/tags/vX.Y.Z` で同じ ref を更新する。
  - push 後は `git ls-remote --tags origin refs/tags/vX.Y.Z` と `gh release view vX.Y.Z` で commit、
    draft、tagName、添付4点が維持されたことを確認する。
  - すでに `untagged-...` / Draft へ落ちた場合は `gh release list --limit 100 --json tagName,isDraft`
    で **現在の tagName** を特定し、immutable でないことを確認してから
    `gh release edit <current-tagName> --tag vX.Y.Z --draft=false --latest` で再関連付けし、再度全項目を照合する。
- **アプリ内更新通知は body 先頭 8KB (UTF-8 バイト) で切られる** (`update_check.rs` の `BODY_CAP`)。
  CHANGELOG.md の該当セクションが 8KB を超える版は、**`docs/release-body-<version>.md` に 8KB 以内の
  短縮版を別途作り、それを Release body に使う** (目玉→主な改善→主なバグ修正の順で前方に重要
  項目を寄せる)。8KB 上限は受信側 (旧バイナリ) に焼かれているので、今版で `BODY_CAP` を
  上げても今回の通知には効かない (効くのは次版以降)。
- 添付は **4 成果物** (単体exe / setup.exe / installer_v<VER>.zip / portable_v<VER>.zip)。
  過去版と `gh release view v<前版> --json assets` で添付漏れを照合する。
- 公開後、別マシンから更新通知ダイアログの表示 (改行・見出し・リンク崩れ・末尾切れ) を目視確認。

---

## 7. ポータブル版の AV 誤検知

- **症状**: ポータブル zip のダウンロードが Chrome で「危険なダウンロードがブロックされました」
  (Google Safe Browsing の dangerous 判定) になる。
- **根本原因**: loose 同梱される **未署名の PE (特に C++ の VST3 ブリッジ) が ML ヒューリスティック
  でランサムウェア亜種に誤検知**される。単体exe版 / インストーラ版は依存を `include_bytes!` で
  内包し raw PE が露出しないので誤検知しない → **問題は portable (loose) 固有**。
- **恒久対策 = コード署名** (§4)。署名済みなら発行元実績で Google/Microsoft の判定が好転する。
  当時は VST3 ブリッジと EffeTune を portable へ同梱しないと決めた
  ([effetune-integration-plan.md](effetune-integration-plan.md) §10.1 の履歴)。
  現在は承認された F4 の方針に従い、署名済み host と全 PE を署名した mIV Sound を再同梱する。
  `build-portable.ps1` の承認原本・署名差分・CRT 検査を通し、公開前に release checklist の
  VirusTotal 検査（送信ごとに利用者了承）と Chrome での実ダウンロード確認を行う。
  保存先とユーザー VST の例外、公開文書の統合は [派生版計画 §17・§19](effetune-fork-plan.md) を参照。
  単体exe／インストーラでは
  launcher が VERSION を記録した全 bundle (v0.14.0 は462ファイル、VERSION込み入力463ファイル) を
  `runtime/<version>/effetune/<hash12>-<generation>/` へ全hash検証して公開し、
  atomic更新するのは小さなcurrent pointerだけ。既存・使用中treeは移動／削除／修復せず残す。
  hash12はcontent SHA256先頭12桁でstampにはfull hashを使う。最深fileのUTF-16長260以上は理由付きで拒否する。
  publisher busyは最大60秒待ってpointerを再確認する。coreには成功generationを渡して固定し、
  修復失敗／timeoutは理由と拒否世代を渡して起動継続。音響調整ボタンで別公開世代を再確認できる。
  正常時はstamp一覧・サイズ・更新時刻・作成時刻の一致を確認し、全量再hashとwrite lockを避ける。
  メタデータを保持した内容改変は既存asset shortcutと同様に検出範囲外。
- **検証**: ビルド後、**Chrome で実際に zip をダウンロード**してブロックされないことを確認する
  (VirusTotal のスコアはキャッシュラグがあるので最終確認は実 DL)。
- **運用知見** (AV ベンダーへの誤検知申請が必要になった場合):
  - **メール提出系 AV は「添付せず VT ハッシュ参照」が確実**。Gmail/Workspace は .exe を
    password zip でも添付ブロックする。
  - Browser 拡張の file_upload は任意パスを弾く (セッション共有ファイルのみ) → **ファイル添付・
    CAPTCHA・最終 SUBMIT はユーザーが手動、テキスト項目は Claude/Codex 入力**の分担になる。
  - Microsoft WDSI は Defender が検出していない (ローカル scan clean) なら対象外。

---

## 8. 配布チャネル (公開後 = Phase 5)

- **mikage.to**: `.\scripts\deploy-site.ps1 -Apply` で `htdocs/` を反映し (2026-11-02 から。手順はチェックリスト 16)、製品ページの版・「最終更新」日付・portable リンク URL
  (版を含む) を更新。ダウンロード欄に「Microsoft Store でも入手可能」副導線が残っていることを確認。
- **Vector**: `mImageViewer_installer_v<VER>.zip` (`mImageViewer_setup.exe` + `installer/readme.txt`)
  を申請。readme の版表記更新を忘れない。この zip は build-dist では作らないので
  `Compress-Archive` で別途作る。
- **窓の杜** (任意): 掲載実績は薄く見送りが多い。出す場合は自薦メールを送る
  (件名 `【掲載のお願い (vX.Y.Z)】mImageViewer — <一言フック>`、需要順に並べた本文)。
  **公開文書ポリシー厳守**: 特定の投稿サイト名 / 外部ダウンローダ名 / 成人向け修正基準名 /
  実装内部語を書かない。動作環境は現行 README に合わせる。
- **Microsoft Store** (区切りの良い版のみ・毎リリース不要): 既存ユーザーは mIV 自身の更新通知で
  自己更新するので、Store 更新は「新規 Store インストールの初期版を新しく保つ」ため。
  - **GitHub Release の DL URL は使えない** (302 リダイレクトで却下される)。署名済み setup.exe を
    **mikage.to の版付き直リンク**に配置し、`curl -sI` で `200 OK` (リダイレクトなし) と
    `Content-Length` 一致を確認する。**提出後はそのファイルを消さない・上書きしない**。
  - Partner Center の**各ページは「下書きの保存」を押す** (保存せず「次へ」だと入力が消える)。
    年齢区分末尾の **IARC 使用条件同意 + 成人確認チェックが必須** (見落としやすい)。
  - Package validation は「約 30 分」表示でも**実際は数時間〜翌朝**かかることがある。
  - 確定値 (Architecture / Language / App type / Installer parameters / 成功コード / 各 URL) は
    **CLAUDE.md Phase 5 を正**とする。ここには重複させない。
- **X 告知**: リリース完了報告のタイミングで **X 投稿用の告知案を提案**する。形式 (2 件のスレッド・
  1 件目にハッシュタグ `#mImageViewer`・文字数の上限なし) は [release-checklist.md](release-checklist.md) の手順 19.5 が正本。

---

## 9. 共有作業ツリーでのコミット注意

- リリースコミットは **pathspec commit** (`git commit -- <自分の意図したファイルだけ>`) にする。
  共有作業ツリー (同一 dir・同一 master) では別セッションの並行編集が `git diff` に混ざって見える。
- **「想定外の変更」を `git checkout HEAD -- <path>` で安易に差し戻さない**。別セッションの
  未コミット作業を破壊する (実害あり)。逸脱に見えるファイルは **commit から外すだけ**にとどめ、
  working tree からは消さない。判断が付かなければユーザーに確認する。

---

## 照合メモ (2026-07-16 時点で確認した不整合・要判断)

このドキュメント作成時に現行の CLAUDE.md / AGENTS.md / スクリプト / Cargo.toml と照合して
見つかった、**勝手に採用せずユーザー判断を仰ぐべき点**:

1. **【修正済み 2026-07-16】CLAUDE.md「FFmpeg LGPL DLL 管理」節の build 順序**が
   `cargo build --release --bin mimageviewer` (launcher) と bare 形で書かれていた。
   これは Cargo.toml 上 **失敗するコマンド** (launcher の bin は別パッケージ)。
   本書 §2.3 の `-p mimageviewer-launcher --bin mimageviewer` が正 (code-verified) で、
   CLAUDE.md 本文もこの `-p` 付き形へ修正済み。
   実際のリリースは build-dist.ps1 / build-release.ps1 経由なので実害は手動フォールバック時のみだった。
2. 各メモの frontmatter (description) に古い状態が残っているものがある
   (例: MS Store 調査メモの「未着手・方針未決」は本文では公開完了済み、ポータブルビルドの
   「未リリース」は v1.1.0 当時のもの)。本書は**本文の確定事実のみ**を採用した。
