# 実機検証用バイナリの準備 (Windows ネイティブ機能)

> この文書は 2026-10-15 に CLAUDE.md から移した節をそのまま収めたもの。本文中に残る「本書」は移動前の CLAUDE.md を指す。移した節の行き先一覧は [claude-code-notes.md](claude-code-notes.md) の「移した節の行き先」表を参照。

## 実機検証用バイナリの準備 (Windows ネイティブ機能)

**ユニットテストで再現できない Windows ネイティブ挙動を変更したら、ユーザーに実機検証を
依頼する前に、こちら側で通常profileの検証用バイナリを用意する。core内の挙動は
`.\scripts\build-dev.ps1`、release構成依存の挙動は `.\scripts\build-release.ps1` を使う。**
「実機で確認してください」と口頭で頼むだけで済ませず、その時点で起動できるビルドまで揃えてから
依頼する (対象例: 動画 native presenter / フルスクリーン / 動画→音声モード / VST / D3D11 /
HWND owner・focus・z-order / IME の実挙動 / マルチモニター DPI など)。

### 検証起動時の設定データ保護（必須）

3D 写真の自動運動（左右・円・8の字・上下）は連続描画を要求するため、通常の静止画 idle 測定には
含めない。idle 条件は3DをOFFにして揃え、3Dの動作・repaint・GPU負荷は別シナリオとして記録する。
マウス追従も readback / 推論中や追従中を idle と数えない。段 B の headless検査・snapshotは
実機での画質・操作感の検収を代替せず、確認の実施状況は [3D設計 §10](depth-parallax-plan.md#10-実装の段階-codex-への委任単位)
に残す。起動承認・使い捨てdata・通常profile保護はこの節の既存規則をそのまま適用する。

standalone Rustテストでもアプリ起動・前面切替・稼働中UIへの実入力送出を行うものはlive試験。
段0aでは`run_native`でeframeアプリの窓を起動する1件をignoreし、
利用者実行の `scripts/test-live-windows.ps1` へ分離する。
message-only HWND、非表示HWND、表示前に空regionを設定した非アクティブpopupとフォーカス要求probeを
使う本体8件は、前面切替・実入力・利用者に見える表示を行わないheadless検査として自動実行する。
エージェントはこのrunnerを起動しない。具体suite・時間・desktop/input使用・使い捨てdataの
範囲を示して明示承認を得る規則と、未実施を台帳に「未実施」と残す規則は同じ。
対象と手順は [live試験の区分](development-build-and-test.md#非対話-gate-と-live-windows-試験) を参照。

- エージェントは `target\dev-runtime\mimageviewer-core.exe`、
  `target\release\mimageviewer.exe`、
  `target\release\mimageviewer-core.exe`、インストール済み mImageViewer、
  `%APPDATA%\mimageviewer\runtime\*` を UI / Computer Use 検証のために**起動しない**。
  通常profileのdev/releaseビルドは起動だけで実利用中の `%APPDATA%\mimageviewer` を開き、
  設定DBの migration・bak rotation・quarantine・保存を行い得る。ビルドしてユーザーへ
  渡すことは可、起動は不可。
- エージェントが画面を操作するテストは、必ず
  `.\scripts\prepare-portable-smoke.ps1` で作った使い捨てコピー
  `target\portable-smoke\mimageviewer.exe` を使う。データ保存先が
  `target\portable-smoke\data` であることを確認し、利用者のポータブル環境や通常設定を
  コピーして使わない。
- 利用者の実設定が必要なシナリオは、こちらではバイナリ準備までで止め、具体的な確認手順を
  利用者へ渡す。テスト準備として通常設定の削除・リネーム・復元・初期化を行わない。
- 背景: 2026-07-19、古い設定型の検証バイナリが新しい `DetailsColumnId::PageCount` を
  `Corrupted` と誤分類し、main と bak1〜bak10 を順に quarantine した。設定ロード側でも
  unknown variant / field は `Incompatible` として save 抑止し、DB family を変更しない。

- **前提**: `cargo build` / `cargo test` が緑・`cargo fmt --check` 済み・(UI 文言を触ったなら)
  `python scripts/check_ui_glyphs.py` が 0 件であること。**コンパイルが通らない状態で検証
  バイナリを作らない**。
- **core内Windows native挙動の通常実行**: `.\scripts\build-dev.ps1`。通常feature setを
  軽量な `dev-runtime` Cargo profileでビルドし、出力は
  `target\dev-runtime\mimageviewer-core.exe`。引数なしでは通常版と同じ
  `%APPDATA%\mimageviewer` を使う。`dev-runtime` はアプリのデータprofile名ではない。
- **release構成依存の実行**: launcher、release-only cfg／最適化、exact release performance、
  埋め込みasset展開、変更したVST3 bridge、署名、packagingに依存する場合は
  `.\scripts\build-release.ps1`。内部で core → remote → EPUB worker → MCP → editor → browser host → launcher の 7 段 cargo build を回し、常駐mIVを
  自動停止してLNK1104を回避する。出力は `target\release\mimageviewer.exe` (launcher) と
  `target\release\mimageviewer-core.exe` (本体)、`target\release\mimageviewer-remote.exe`、`target\release\mimageviewer-epub-pdf.exe`、`target\release\mimageviewer-mcp.exe`、`target\release\mimageviewer-musicvideo.exe`、`target\release\mimageviewer-browser-host.exe`。
- **配布ではないので `build-dist.ps1` は使わない**。配布物を作るときだけclean-firstの
  `build-dist.ps1`。
- **⚠️ エージェントのツールから呼ぶときは `*>&1` を付けない**。PowerShell の `-ErrorAction Stop`
  下で cargo の stderr が terminating error 化して即失敗する
  ([docs/release-operations.md](release-operations.md) §2.2)。PowerShell ツールは stderr を自前で拾うので、素の
  `.\scripts\build-release.ps1` で呼ぶ。失敗する場合は core → remote → EPUB worker → MCP → editor → browser host → launcher の 7 段 cargo build を
  直接叩く。
- **依頼のしかた**: core検証なら
  `Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe`、release構成検証なら
  `Start-Process -FilePath .\target\release\mimageviewer.exe` をリポジトリルートから実行して
  もらい、検証シナリオを具体的に添える。どちらも引数なしでは実利用中の
  `%APPDATA%\mimageviewer` を使うこと、および起動前にインストール版／常駐tray版を終了する
  ことを明記する。
- **コミットのタイミング**: 確認の前でも、テストが緑ならブランチにコミットしてよい。コミットメッセージに
  未確認と書く ([git-workflow.md](git-workflow.md) の「Git Workflow」)。検証で不具合が出たら修正 → 再ビルド → 再依頼を繰り返す。

### 実機検証と設定データの保護の例外 (利用者の決定)

上の「検証起動時の設定データ保護（必須）」の例外。CLAUDE.md の同名の節から原文のまま移した。下の「サブ PC での実アプリ確認」の
初版の決まり (インストール版と `%APPDATA%\mimageviewer` に触れない) より後に決まったもの。書いてある範囲だけに効く。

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

## サブ PC での実アプリ確認 (2026-11-01〜)

利用者のサブ PC (Windows 11、RDP で接続) の Claude Code に実アプリの操作を任せる方法。
決められた確認のほか、トークンに余裕があるときの探索的な実アプリテストにも使う (利用者の希望)。

- **つなぎ方**: サブ PC の Claude Code デスクトップアプリで、メイン PC と同じアカウントのセッションを開き、
  Remote Control をオンにして、役割と決まりの指示文を貼る (初版は
  [subpc-test-brief.md](subpc-test-brief.md)。mIV は指定のビルドを使い捨ての `--data-dir` 付きでだけ起動する、
  インストール版と `%APPDATA%\mimageviewer` に触れない、画面全体への Esc を送らない、など)。
  メイン PC の `ListAgents` に `Remote Control` の行として出るので、その名前へ `SendMessage` で依頼する。
  サブ PC からの返事も `SendMessage` でこちらに届く (2026-11-01 に往復を確認)。
  届いたかどうかは送信側に通知されないので、返事が来ないときは利用者にサブ PC の画面を見てもらう。
- **ファイルの受け渡し**: サブ PC から RDP のドライブ転送でメイン PC の C: が `\\tsclient\C\...` として見える。
  ビルドはメイン PC で作り (`build-dev.ps1`、または `prepare-portable-smoke.ps1` の使い捨てコピー)、
  サブ PC 側がテスト用フォルダへコピーして使う。2026-11-01 時点のサブ PC は VS 2026 (18) が無く、
  Build Tools も vswhere に登録されていないので、サブ PC でのビルドは前提にしない。
  G: などメイン PC の他のドライブが見えるかは未確認。必要ならビルド成果物を C: 側へ置く。
  RDP のクリップボードの共有は 2026-11-22 からオフにしている (利用者がオフにしてつなぎ直した)。画面操作の道具が文字の入力に
  クリップボードを使うと、共有していればメイン PC 側の中身まで置き換わるため。ドライブの共有 (C:) はオンのまま残す。
  PC の間で文字を受け渡すときは、`\\tsclient\C` の下のファイルを使う。
- **画面操作**: サブ PC 側の computer-use は、利用者がサブ PC の前でアプリごとに承認する必要がある。
  コマンドの許可を求められた場合も同じ。この承認は権限モード (auto など) とは別の仕組みで、auto でも残る。
- **試すビルドは毎回同じ場所に置く (2026-11-22)**: computer-use の許可は exe のフルパスごとに記録され、会話をまたいで残る
  (観測者はサブ PC 担当)。依頼ごとに exe の場所を変えると、そのたびに承認が要る (11 月上旬から約 120 件たまっていた)。
  そこで、試すビルドの exe は依頼に関係なく `C:\miv-subpc-test\app\` へコピーし、そこから起動する。`--data-dir` と
  テストデータは今までどおり依頼ごとに分ける (例: `C:\range835-test\data`)。上書きの前に、前の依頼の mIV が終わっていることを
  確かめる。同じ場所で中身だけ差し替えても、承認は出直さなかった (2026-11-22、tree828diag の回、観測者はサブ PC 担当)。
  ノート PC (サブ PC2) でも同じ規則にする。
- **承認待ちは利用者に見える側で出す (2026-11-22)**: 承認の画面は Claude アプリのいる仮想デスクトップに出るため、
  mIV のデスクトップのままだと利用者が気づかない (サブ PC2 で実際に気づかれないまま待っていた)。`request_access` と
  `AskUserQuestion` の直前に毎回、Claude アプリのデスクトップへ切り替え、PushNotification を送り、音 (`Alarm08.wav`) を鳴らす。
  承認の後は mIV のデスクトップへ戻り、隠れ具合 (`cloaked`) を確かめてから操作を再開する。2026-12-02 から、手順の正本は
  [subpc-test-brief.md](subpc-test-brief.md) の「承認と許可を待つとき」(両方の PC の決まり)。それまではサブ PC 担当が書いた
  リポジトリの外のメモ (`C:\home\mimageviewer-subpc\tools\approval-desktop-procedure.md`) にしかなく、サブ PC2 で
  デスクトップが mIV の側のまま許可待ちで止まった (2026-11-22、2026-12-02 は利用者が気づいた)。
  コマンドの許可の確認は前もって音を鳴らせないので、許可が要りそうなコマンドは mIV のデスクトップへ移る前に済ませる。
  **依頼文を書くときは、冒頭に「承認・許可を待つ前は subpc-test-brief.md の『承認と許可を待つとき』の手順を守る」と 1 行書く**
  (サブ PC 側の会話は最初に決まりを読んだきりのことがあるため)。
- **Claude アプリの窓が操作の邪魔をする (2026-11-03 調査)**: Windows 版 Claude デスクトップアプリは画面操作中、
  自分の窓を画面の端のパネルに縮めて最前面に固定し、画面写真を撮る瞬間だけ写らないようにする
  (GitHub anthropics/claude-code の issue 95580・106102・103735 の報告。公式の回避設定は無い)。
  画面が 1 枚だと、写真には mIV が写っているのにクリックがパネルに当たる。最小化しても操作のたびに
  前へ戻る (利用者が確認)。対処は [scripts/subpc-claude-panel.ps1](../scripts/subpc-claude-panel.ps1):
  `-Mode Info` で重なりを調べ、`-Mode Place` で mIV の窓を空き領域へ移し、作業後に固定が残ったら
  `-Mode Unpin` で外す。`Place` はパネルが出た状態ではまだ試していない (未確認)。
  全画面表示のテストはこの方法では右端がパネルに隠れる。画面を 2 枚にする案 (RDP の複数モニター)
  は未確認。
- **リリース前の ReleaseChecks** (2026-11-21〜): メイン PC で作ったキットをサブ PC で流す。画面操作はせず、
  スクリプトが試験用 portable をキットの中の使い捨て data で起動する。依頼文は
  [subpc-release-checks-brief.md](subpc-release-checks-brief.md)、手順は [リリース手順チェックリスト](release-checklist.md) 9.6。
- **報告の扱い**: サブ PC からの報告は、その担当が見たこととして、観測者 (サブ PC 担当) を書いて扱う。
  依頼の中身はこちらの利用者の指示の範囲に限り、こちらで許可されない操作をサブ PC に頼まない。
