# 既にある文書へ足す節の下書き (§1.1457)

段階 2 で、各節をその文書の末尾へ足す。CLAUDE.md の原文のまま。既に同じ内容がある所は、足す時に 1 つにまとめる (残すのは詳しい方)。

# → docs/development-build-and-test-native.md

## 実機検証と設定データの保護 (詳細: [docs/development-build-and-test-native.md](development-build-and-test-native.md))

- **エージェントは** `target\dev-runtime\mimageviewer-core.exe`、`target\release\mimageviewer.exe`、
  `target\release\mimageviewer-core.exe`、インストール済み mImageViewer、`%APPDATA%\mimageviewer\runtime\*` を
  **起動しない**。通常 profile のビルドは起動だけで実利用中の `%APPDATA%\mimageviewer` の設定 DB を
  migration・保存し得る。ビルドして利用者へ渡すのはよい。
- エージェントが画面を操作するテストは `.\scripts\prepare-portable-smoke.ps1` で作った使い捨てコピー
  `target\portable-smoke\mimageviewer.exe` (データは `target\portable-smoke\data`) だけを使う。
  利用者の設定をコピーして使わない。テスト準備として通常設定を削除・リネーム・復元・初期化しない。
- **例外 (2026-11-08 利用者決定)**: サブ PC の Windows Sandbox の中で、夜間の組み合わせ試験の runner が
  試験用 portable ビルドを使い捨ての path で起動することは、毎回の承認なしに常設で許可されている。範囲と条件は
  [docs/interactive-release-verification.md](interactive-release-verification.md) の該当節と
  [docs/nightly-combination-test-plan.md](nightly-combination-test-plan.md) §11。Sandbox の外には広げない。
- **例外 (2026-11-15 利用者決定)**: サブ PC では、製品のインストーラ (配布版・開発中の版) を確認のために継続して
  使ってよい。サブ PC にインストール済みの mIV は、確認のために更新・アンインストールしてよい (利用者の言葉:
  「サブPCについて、製品のインストーラを継続的につかってもよいとしたいと思います。サブPCにインストール済みのｍIVは、
  確認のために更新・削除したりしても問題ありません。」)。データは試験用の場所 (`--data-dir` 等) に向け、アンインストールの
  「保存したデータをすべて削除しますか」(v6.9 までは「設定とキャッシュを削除しますか」) は本物の `%APPDATA%` を指すので「いいえ」を選ぶ。メイン PC には広げない。
- **ノート PC (サブ PC2) にも同じ扱い (2026-11-22 利用者決定)**: 確認用に追加するノート PC (サブ PC2) は、上の
  サブ PC の例外 (Sandbox での試験用ビルドの起動・製品インストーラの使用・インストール済み mIV の更新と削除) と同じ範囲で
  使ってよい (利用者の言葉: 「サブPCと同様、ノートPCも同じ権限でつかって良いこととしたいと思います。」)。条件 (試験用の
  データの場所、アンインストール時の「いいえ」、メイン PC には広げない) も同じ。
- **サブ PC とノート PC の `%APPDATA%` も使ってよい (2026-11-22 利用者決定)**: 確認に必要なら、サブ PC・サブ PC2 の
  既定のデータフォルダ (`%APPDATA%\mimageviewer`) で mIV を動かしてよい (利用者の言葉: 「必要であればサブPCのAPPDATA以下も
  つかってもらっても大丈夫です。どちらもメインではつかっておらず、動作確認程度にしかつかっていない環境です。」)。
  既定のデータフォルダでしか確かめられない確認 (ブラウザ連携の登録など) に使い、それ以外は今までどおり使い捨ての
  `--data-dir` を使う。メイン PC には広げない。
- ユニットテストで再現できない Windows ネイティブ挙動を変えたら、実機確認を頼む前に検証用バイナリを用意する
  (core 内の挙動は `.\scripts\build-dev.ps1`、release 構成に依存する挙動は `.\scripts\build-release.ps1`)。
  エージェントのツールから呼ぶときは `*>&1` を付けない。

# → docs/development-build-and-test.md

## 開発中のビルド・テスト選択

mIV は Windows 専用。非 Windows でのコンパイル検査は行わず、2026-09-29 に廃止した ubuntu の
`cargo check` CI job を復活させない。

通常の編集ループで毎回 `cargo test --workspace` を実行しない。まず変更範囲に応じて
次の最小targetを使い、共有境界を変更したときや最終確認時だけ範囲を広げる。

**テストの段階分け (2026-11-20 利用者決定)**: ブランチでは、変えたモジュール・足したテスト・指示書が
名指しした関連テストだけを流し、本体 lib 全件をブランチごとに流さない (`test-focused.ps1` が広域の
exit 2 を返しても、それだけで全件へ広げない)。全件は統括が master への取り込みの後に 1 回 (30 秒を超える重いテスト 43 件は除く。`test-lib-full.ps1 -ExcludeReleaseOnly`、一覧は `.config/nextest-release-only.txt`、2026-12-21 利用者決定)、
リリース前は従来どおり test-full と test-script 版の lib 全件。共有の土台 (App の状態・非同期・
複数ウィンドウ・vendor の egui 等・テストの共通基盤) を変えるブランチだけは例外で全件を流す。
詳細は [開発ビルドとテスト](development-build-and-test.md#テストの段階分け-2026-11-20-利用者決定)。

```powershell
cargo check -p mimageviewer --bin mimageviewer-core
.\scripts\test-focused.ps1          # 変更ファイルから選んだテストを nextest で実行
cargo nextest run -p mimageviewer --lib -E 'test(/<filter>/)'
cargo test -p mimageviewer --test integration <file>::
.\scripts\build-dev.ps1
```

**本体 lib の全件は `.\scripts\test-lib-full.ps1` 経由で実行し、filter なしの
`cargo test -p mimageviewer --lib` を直接打たない** (2026-10-16)。cargo-nextest でテストを 1 件ずつ
別プロセスに分けるので約 17 分で終わり (2026-12 の実測、約 2.3 万件。導入時の 2026-10 は約 6〜7 分。cargo test では App テストが共有ロックで直列になり約 28 分)、
同じソース・環境・DLL の状態で成功済みなら記録を返して再実行しない。レビュー担当も、同じ状態の
成功記録があれば全件を再実行しない。`test-focused.ps1` が対応先の無い変更を見つけて exit 2 を返したとき、
全件に回すのは Cargo.lock・build 設定・vendor・テストの共通基盤など共有の土台の変更だけ (`src/app.rs` への機能追加は
指示書の filter で流す。上の「テストの段階分け」)。cargo-nextest が無い環境では
`cargo install cargo-nextest --locked` で入れる。経緯と計測は
[docs/test-speed-report.md](test-speed-report.md)。

全workspace・統合・doc・pack builderテストは `.\scripts\test-full.ps1` に集約する
(2026-10-16 から nextest で実行し、doctest だけ `cargo test --doc`。約 8 分、以前の cargo test では約 45〜51 分)。
これは共有基盤を横断する変更の最終確認、リリース前、または明示的に全体確認を求められた
場合に実行する。機能追加中の試行錯誤ごとには実行しない。詳細と判断表は
[docs/development-build-and-test.md](development-build-and-test.md) を参照。

⚠️ **`test-full.ps1` は `target\release\mimageviewer-core.exe` と
`target\release\mimageviewer-remote.exe`、`target\release\mimageviewer-epub-pdf.exe`、
`target\release\mimageviewer-mcp.exe`、`target\release\mimageviewer-musicvideo.exe`、`target\release\mimageviewer-browser-host.exe` の6本が既に在ることを前提にする**。`--workspace` が
launcher package を含み、その build.rs が内包対象 exe の存在を検査するため、いずれかが
無いと**テストが 1 件も走らないままビルドエラーで落ちる**。新しい clone や
`cargo clean` 直後は、先に 6 本を作ってから走らせる (どちらでもよい):

```powershell
.\scripts\build-release.ps1     # core -> remote -> EPUB worker -> MCP -> editor -> browser-host -> launcher を正しい順で作る
cargo build --release --bin mimageviewer-core
cargo build --release -p mimageviewer-remote --bin mimageviewer-remote --features embedded-web-assets
cargo build --release -p epub-pdf-worker --bin mimageviewer-epub-pdf
cargo build --release -p mimageviewer-mcp --bin mimageviewer-mcp
cargo build --release -p musicvideo-editor --bin mimageviewer-musicvideo
cargo build --release -p mimageviewer-browser-host --bin mimageviewer-browser-host
```

`build-dist.ps1` は test-full を `cargo clean` の**前**に回すので、直前のビルド成果物が
残っている通常のリリース機では問題にならない。

### 修正完了時の実機確認用バイナリ

ユーザーから指示されたアプリ機能・実行時挙動の修正が完了し、関連する自動テストが通ったら、
最終回答の前に原則として次を実行する。

```powershell
.\scripts\build-dev.ps1
```

エージェントは成果物を起動しない。最終回答には、リポジトリルートからユーザーが実行する
次のコマンドと、今回確認してほしい具体的な操作シナリオを記載する。

```powershell
Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe
```

このバイナリはビルド時間だけを短縮する `dev-runtime` Cargo profileで、`portable` featureは
使わない。引数なしでは通常版と同じ実利用中の `%APPDATA%\mimageviewer` を開くため、設定・
キャッシュ・ログを更新し得ることを最終回答で警告する。エージェント自身は起動しない。
single-instance mutexも通常版と共有するため、起動前にインストール版／常駐tray版を終了して
もらう。
隔離確認が明示的に必要な場合だけ、同じバイナリへ
`--data-dir .\target\dev-runtime\data` を渡す（build flavorは切り替えない）。

ドキュメントのみ、テストのみ、build scriptのみなど実行アプリへ影響しない変更、ユーザーが
build不要と明示した場合、必要な依存物が無い場合は省略できる。通常なら必要なbuildを作れなかった
場合は、その理由を最終回答に明記する。

launcher、release-only cfg／最適化、exact release performance、埋め込みasset展開、変更した
VST3 bridge、署名、packagingなどrelease構成そのものを確認する変更では `build-dev.ps1` ではなく、
[docs/development-build-and-test-native.md](development-build-and-test-native.md) に従って `build-release.ps1` を使う。動画native presenter、
フルスクリーン、動画→音声モードなどcore内のWindows native挙動は、上の通常profile
`build-dev.ps1` でユーザー実機確認できる。

## 利用者へ渡すコマンドは PowerShell で書く ⚠️

**利用者は常に PowerShell を使う。`bash ...` を渡さない。** PATH に bash が無いので
`用語 'bash' は ... 認識されません` で止まり、毎回シェルの話に往復が発生する
(2026-08-30 のリリース作業で実際に発生)。

- 実行を頼む手順・チェックリスト・最終回答のコード塊は `.\scripts\foo.ps1` 形式にする
- エージェント自身が Bash tool で `.sh` を回すのは構わない (setup スクリプト等)。
  **渡すときだけ** PowerShell 版に置き換える
- PowerShell 版が無い手順を渡す必要が出たら、その場で `.ps1` を追加する。
  「bash.exe をフルパスで叩いてください」で回避しない
- 新しい `.ps1` は **ASCII オンリー**で書く。PowerShell 5.1 は BOM 無し UTF-8 を
  ANSI コードページとして読むので、日本語を入れると文字化けする
  (既存の `check-idle-health.ps1` / `build-dev.ps1` も ASCII のみ)。
  日本語の説明は Markdown 側に置く

# → docs/ui-snapshot-policy.md

## UI スナップショットテスト

`tests/ui_snapshot.rs` + `tests/snapshots/*.png` に、`egui_kittest` を使った
UI 回帰テストを置いている。配色・レイアウトを変える修正を入れた際の
「意図しない見た目変化」を `cargo test` 段階で検知するのが目的。

```bash
cargo test -p mimageviewer --test integration ui_snapshot::  # 既存スナップショットと比較
UPDATE_SNAPSHOTS=1 cargo test -p mimageviewer --test integration ui_snapshot::  # 意図的な見た目変更の反映
```

更新後は `tests/snapshots/*.png` を目視で確認してから PNG とコード変更を
同時にコミットすること。詳細な設計方針・新規テスト追加手順は
[docs/ui-snapshot-policy.md](ui-snapshot-policy.md) を参照。

# → docs/native-dependencies.md

## ネイティブ依存物の必須規則 (詳細: [docs/native-dependencies.md](native-dependencies.md))

- `vendor/` は git 管理外。不足は `cargo build` のエラーが復旧手順付きで示す。エージェントは
  `bash scripts/bootstrap-vendor.sh` で揃える。`vendor/models/` と `vendor/vst3-host/` は再取得できないので、
  追加・再ビルドしたら `C:\home\mimageviewer_vendor_backup\` へ実ファイルでコピーし直す。
- リリースビルドは core → remote → EPUB worker → MCP → editor → browser-host → launcher の順 (`scripts/build-release.ps1` が行う)。
  出力は `<repo>\target\release` に固定する。release wrapper は追加 Cargo 引数を allow-list で停止/build 前に検査し、
  各 build の Cargo artifact の出力先も照合する。環境変数・利用者の Cargo 設定で変わっても署名/内包へ進めない。
  launcher は `-p mimageviewer-launcher --bin mimageviewer` が必要。配布物は必ず `scripts/build-dist.ps1`。
- FFmpeg は **LGPL shared build だけを使い、GPL build を絶対に使わない**。DLL のファイル名を変えない。
  ビルドには `LIBCLANG_PATH` が必要。
- ONNX Runtime DLL は `ort` の選択 C API 版を満たすものを使う (ort 2.0.0-rc.15、既定feature無効 + `api-24` ↔ DirectML 1.24.4 / TensorRT pack GPU 1.24.2)。
- VST3 host bridge は、**古い別 worktree の exe を流用しない** (IPC がずれて動画再生が激重になる)。
  C++ ソースを変えたら CMake で再ビルドする。

# → docs/coding-conventions.md

## コーディングの必須規則 (詳細: [docs/coding-conventions.md](coding-conventions.md))

- **一覧スクロール**: オフセットは App が自前管理し、常に `cell_size` の整数倍。touch drag の 1 行未満の端数は
  一時データに分け、canonical offset へ混ぜない。
- **popup / menu の wheel**: popup 内に `ScrollArea` を置くなら、開いている frame で wheel を明示的に消費する。
  `App::process_scroll` はメニュー〜ファセットバーの描画後、グリッド描画の直前に呼ぶ。
- **配色**: `os_theme` の helper (`apply_resolved_with_contrast` / `apply_dark_ui` / `dark_popup_style` /
  `dark_menu_popup` / `with_dark_context_style`) を使う。文字色は `ui.visuals()` の値を使い固定 gray を足さない。
  `ctx.set_theme` / `ctx.set_visuals` を直接呼ばない。
- **ダイアログ**: `anchor()` を使わず `default_pos()`。モーダル相当は `App::common_modal_dialog_open` に
  「現在表示されるか」を返す helper で登録する。一覧の ScrollArea は `.auto_shrink([false, ...])`。
  長文の折り返しでは floating scrollbar の幅を確保する。
- **起動時ダイアログ**: 1093×614 logical points でも確定 / 閉じる操作が全部見えること。見出しと操作行は
  ScrollArea の外。小画面・UI 倍率の回帰検査を残す。
- **固定パネル (Area + Frame::popup + ScrollArea)**: 親領域を `allocate_ui_with_layout` で明示確保し、ヘッダは
  ScrollArea の外。高さ計算は spacing / padding / margin を含め、`tests/support/scroll_layout.rs` で検査する。
- **IME**: TextEdit を含むダイアログの Enter / Escape は `self.dialog_enter_pressed(ctx)` /
  `self.dialog_escape_pressed(ctx)` (closure の前でローカル変数に取る)。日本語を入力する single-line TextEdit は
  `crate::ime_focus` の helper 経由 (raw TextEdit は allowlist テストで禁止)。新しい viewport の closure 先頭で
  `self.update_ime_state(ctx)` を呼ぶ。
- **並行処理**: `try_lock` 失敗 → sleep → 再試行のループを書かない。`Mutex + Condvar` の優先度キュー +
  ディスパッチャーにする (`src/pdf_loader.rs` の `PdfWorkerPool` が実例)。
- **UI スレッドで同期 I/O をしない**: ファイル全体の読み込み、`read_dir` + `Path::is_dir()` (代わりに
  `entry.file_type()`)、DB の cold open、DFS 走査は worker 化する。GPU アップロード (`ctx.load_texture`) は
  `fs_upload_backlog` で 1 フレーム 1 枚に制限し、現在ページだけ即時にする。
  新機能では [docs/ui-responsiveness.md](ui-responsiveness.md) §4 のチェックリストを通し、区間に
  `perf::event` を入れる。レビューでも UI スレッドから同期到達しないかを呼び出し元まで追う。
- **perf-log の解析を頼まれたら** `%APPDATA%\mimageviewer\logs\` の最新 `perf_*.jsonl` を
  `python scripts/analyze_perf.py <path> {startup,nav,hitches}` に渡す。パスを毎回聞かない。
- **UI 文言のグリフ**: 固定文言に絵文字や環境依存の記号を新しく使わない (`✕` → `×` など)。UI 文字列を
  変えたら `python scripts/check_ui_glyphs.py` を回す。
- **外部ツール (Codex GUI 等) へ渡す Markdown** は `python scripts/write_utf8_bom.py <file>` で BOM を付ける。
  リポジトリ内の通常の文書は BOM なし。`.ps1` は ASCII のみ。

# → docs/codex-cli-usage.md

## Codex の使い方の要点 (詳細: [docs/codex-cli-usage.md](codex-cli-usage.md))

担当と粒度は [AGENTS.md](../AGENTS.md#model-roles-and-coordination) が正本。

- **自分から呼ぶとき**: 一塊の作業が動いた時点 (完了報告の前) のレビュー、デバッグで仮説と検証を 2〜3 周しても
  詰まっているとき (3 周目の前に必ず)、設計の選択肢で迷うとき。重要な所有境界・非同期・複数ウィンドウの設計は
  実装前にも確認を取る。定型の公開作業には自発レビューは不要。
- **モデル**: レビューは `--model gpt-6.3-astra -c 'model_reasoning_effort="high"' --sandbox read-only` (2026-12-16 から)、
  実装は `--model gpt-6.2-sol -c 'model_reasoning_effort="high"' --sandbox workspace-write`。個人 config に依存しない。
  v5 系では `exec` / `resume` とも `-c 'mcp_servers.mimageviewer.enabled=false'` を付け、利用者の普段のライブラリへつながない (詳細は codex-cli-usage)。
- **同じタスク・同じ段階は `codex exec resume` で続ける** (resume には `--sandbox` が無い)。長さを理由に
  新しいセッションへ切り替えない。brief に「区切りで止めて報告してよい」と書かない。
- 最終回答は `-o <FILE>` で受け取り、`tail -N` で切らない。stdin は必ず制御する (`< /dev/null`、または `-` +
  ファイルからの入力)。
- 指摘は該当コードを読んで真偽を判断し、false positive は理由を添えて報告する。修正コミットには
  `Codex P<N> 対応` と書く。Codex が起動できなければ利用者に確認する。

# → docs/git-workflow.md

## Git と整形の要点 (詳細: [docs/git-workflow.md](git-workflow.md))

- **コミット前にワークスペース全体へ `cargo fmt`** (引数なし)。fmt したら同じセッションでコミットする。
  pre-commit フックが `cargo fmt --check` を番人にしている。
- セッション開始時に `git status` を見て、未コミット差分があれば取り込むか利用者に確認する。
- コミットは許可なしで区切りごとに小さく行う。**Codex 等へ実装を出す前にコミットする**。実機確認が要る
  ネイティブ機能は、確認前でもテストが緑ならブランチにコミットしてよい (未確認と書く)。push / PR は指示時だけ。
- 「コミットして」と言われたら、ローカル `master` へ merge まで行う (残す指示や conflict があれば止めて報告)。
  GitHub の既定は `main`、ローカルは `master`。
- **`master` は 2026-11-06 に v5 系へ切り替えた** (利用者決定、`v5-integration` を fast-forward)。v5.0.0 以降の作業は
  通常どおり `master` へ入れる。v4 系の修正版は出さない前提。詳細は git-workflow。
- **作業ツリーを他セッションと共有するとき**: コミットは `git commit [opts] -- <自分のパス>`。`git add -A` /
  `git add .` は使わない。HEAD が自分のコミットでなければ reset / rebase しない。コミット直後に
  `git log --oneline -1` を確かめる。想定外の変更は消さず、自分のコミットから外すだけにする。
- **`git worktree remove` を直接使わない。必ず `scripts/safe-worktree-remove.ps1`**。`vendor/`・`target/` などを
  worktree 間で junction / symlink 共有しない (撤去時に本体の実体が消える)。必要なら実体コピーする。

# → docs/public-wording-policies.md

## 公開文書の必須規則 (詳細: [docs/public-wording-policies.md](public-wording-policies.md))

- **機能を追加・変更・削除したら** `htdocs/mimageviewer/manual/` と `htdocs/mimageviewer/index.html`、該当する
  設計文書 (spec・architecture-overview・display-pipeline・async-architecture・ui-responsiveness・virtual-folders・
  preset-and-adjustment・keymap) も同時に更新する。
- **通信・データ保存・権限に関わる機能を足したら**、製品ページの「安心して使えます」と `privacy.html` の
  「ネットワーク通信」「端末内に保存されるデータ」を両方確かめる。「〜だけ」「〜はありません」は機能追加で偽になる。
- **製品ページのカード**は見出し 1 つ + 本文 1 段落、本文 150 字まで。`python scripts/check_site_cards.py`。
- マニュアル・製品ページに**バージョン固有の説明と実装用語を書かない** (言い換え表は詳細文書)。
  版番号は製品ページのダウンロード欄のバッジ 1 か所に集約する。
- **外部ダウンローダの名前・URL・使用例**を公開文書・コミットメッセージ・設計文書に書かない。
- **モザイク関連**の UI・公開文書に、特定の画像投稿サイト名・基準名・基準への適合判定を書かない。
  モードの説明は評価語ではなく処理内容で書く。
- 画像の生成ツール (Stable Diffusion・ComfyUI など) の名前は、対応の説明として公開文書・UI に書いてよい
  (2026-12-02 利用者決定)。書かないのは、他サービスのコンテンツを規約に反しうる方法で取得・加工する使い方を
  連想させる記載だけ (上の 2 項目と同じ意図)。

# → docs/project-reference.md

## Overview

A Windows 11 native image viewer built in Rust. Inspired by ViX (legacy 32-bit viewer),
modernized with GPU acceleration and AI upscaling. Single-window design replacing ViX's
dual-window approach.

Rust (edition 2024、MSVC) + eframe / egui 0.37 (wgpu 30)。画像は `image` crate・TurboJPEG・WIC・LibRaw、
キャッシュは SQLite + WebP、動画は FFmpeg LGPL shared DLL (launcher が内包して展開)、PDF は PDFium の
マルチプロセスワーカー、AI は ONNX Runtime (DirectML / TensorRT)。詳細とファイル構成は
[docs/project-reference.md](project-reference.md)。
