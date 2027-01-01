# リリース手順チェックリストと配布形態

> この文書は 2026-10-15 に CLAUDE.md から移した節をそのまま収めたもの。本文中に残る「本書」は移動前の CLAUDE.md を指す。移した節の行き先一覧は [claude-code-notes.md](claude-code-notes.md) の「移した節の行き先」表を参照。

## Distribution

§1.1051: 高画質専用の x4plus・Anime 6B・NMKD-Siax・DeJPG は本体・installer・portable に含めず、
追加取得へ移す。vendor 原本は開発用に残す。旧 `models\` の同じファイルはその場で使い、
消さない・動かさない・上書きしない。高画質モデルの資産は下の Phase 5 で別途公開する。
§1.1072 の追加モデルと同時の初出荷を条件とする (登録表計画 §7.3)。

mIV Sound の名称・クレジット・保存先・初回移行・公開文書は [派生版計画 §2・§4・§5・§10](effetune-fork-plan.md) が正本。
公開前に `python scripts/gen-effetune-docs.py --check`、`python scripts/test_gen_effetune_docs.py`、
`python scripts/check_site_cards.py` と、htdocs コミット後の sitemap 再生成・検査を行う。
説明書は版番号なしの `manual/sound/` に上書きし、目次を含む公開ページに版を表示しない (§1.905)。版は `SOURCE.md` との照合に使い、版だけの更新では生成物・URL・転送規則は不変。
固定 URL への移行時は残存版ディレクトリ・旧生成物を明示的に除き、旧 URL からの1回の301と同時反映する。
F3・F4 統合後のポータブル文言・Counter・説明書の照合記録は同計画 §19 を参照。

3 つの配布形態がある (v1.1.0 以降):

| 配布形態 | ファイル名 | 中身 / 性質 | data 保存先 | 管理者権限 |
| --- | --- | --- | --- | --- |
| **単体exe版** (旧称「ポータブル版」) | `mimageviewer.exe` | launcher。core + remote service + EPUB converter + MCP adapter + music-video editor + browser host + FFmpeg DLL + VC runtime + mIV Sound bundle を `include_bytes!` 内包、起動時に APPDATA へ展開して spawn | `%APPDATA%\mimageviewer` | 不要 |
| **インストーラ版** | `mImageViewer_setup.exe` | Inno Setup 出力 | `%APPDATA%\mimageviewer` | **要 (UAC)** |
| **ポータブル版** (v1.1.0 新) | `mImageViewer_portable_v<VER>.zip` | loose-deps。署名済み VST3 host・mIV Sound (プラグイン PE も署名)・CRT 等を同梱、展開ゼロ | `<exe_dir>\data` (ユーザー VST 独自保存は除く) | 不要 |

> ⚠ **用語**: `mimageviewer.exe` (launcher 単体 exe) は APPDATA を使うので「ポータブル版」と
> **呼ばない**。「単体exe版 / オールインワン版」と呼ぶ。「ポータブル」は loose-deps zip 専用。

- **mikage.to**: インストーラ版 + 単体exe版 + ポータブル版 zip の 3 つを提供
- **窓の杜**: インストーラ (.exe) を zip にまとめて申請
- **Vector**: インストーラ (.exe) + `installer/readme.txt` (利用者向け説明書) を zip にまとめて申請。
  readme 同梱を Vector が要件化しているため、単体 exe やインストーラ単独での申請は不可。
- **インストーラ**: Inno Setup 6（`installer/mimageviewer.iss`）
- **配布ビルド**: `.\scripts\build-dist.ps1` (全体テスト → clean → core → remote → EPUB worker → MCP → editor → browser host → launcher → ISCC → portable を 1 コマンド、
  stale 配布物を構造的に防ぐ)。開発中の素早い反復だけ `.\scripts\build-release.ps1` 単体を使う
  (配布用の clean／全体テストゲートがないので配布物には使わない)。
- **出力先固定**: build-release／build-dist／build-portable／build-dev は開始前に実際の Cargo 実行場所・環境で `cargo metadata --format-version 1 --no-deps --offline` の `target_directory` と `build_directory` を固定出力先と照合し、不一致と `CARGO_BUILD_TARGET` を `-PreserveRuntime` に関係なく拒否する（`build_directory` 未出力時は `target_directory` と同じ扱い、portable 自身の固定 `--target-dir` は維持、設定ファイルの `build.target` は検査対象外）。
- **出力**: `installer/Output/mImageViewer_setup.exe`
- **Vector 申請用 zip**: `mImageViewer_installer_v<VERSION>.zip` に `mImageViewer_setup.exe` と
  `installer/readme.txt` を同梱する (v1.1.0 で `mImageViewer_v<VERSION>.zip` から改名。ポータブル
  zip と接尾辞 `_installer_` / `_portable_` で区別する。**リリース済みの過去版は遡って改名しない**)。
  readme の内容 (動作環境・連絡先・インストール手順・取り扱い種別) は Vector のファイル掲載基準
  (https://www.vector.co.jp/for_authors/upload/standard.html) を満たしていること。
- **ポータブル版ビルド**: 配布時は build-dist.ps1 が内部で `.\scripts\build-portable.ps1` を呼ぶ。
  `cargo build --release --bin mimageviewer-core --features portable --target-dir target-portable` と
  `cargo build --release -p mimageviewer-remote --bin mimageviewer-remote --features embedded-web-assets --target-dir target-portable`
  と `cargo build --release -p epub-pdf-worker --bin mimageviewer-epub-pdf --target-dir target-portable`
  と `cargo build --release -p mimageviewer-mcp --bin mimageviewer-mcp --target-dir target-portable`
  と `cargo build --release -p musicvideo-editor --bin mimageviewer-musicvideo --target-dir target-portable`
  (非portable core を上書きしないよう専用 target dir に分離) → loose 同梱フォルダ +
  `dist\mImageViewer_portable_v<VER>.zip` を生成する。`portable` feature で native 依存
  (pdfium / onnxruntime / susie / vst3-host / VLM worker / モデル) を埋め込まず exe 隣から解決し、`data_dir` を
  `<exe_dir>\data` に向ける。launcher は使わず core を `mimageviewer.exe` にリネームし、
  remote service・EPUB converter・`mimageviewer-mcp.exe`・music-video editor・`mimageviewer-browser-host.exe`・`mimageviewer-vlm.exe` をその隣へ同梱。
  browser host は署名して同梱するが、ポータブル版はブラウザ連携を登録できない (登録は既定のデータフォルダの mIV だけ)。
  VST3 host と mIV Sound bundle は v5 から署名して同梱する。配置は
  `<exe_dir>\effetune\mIV Sound.vst3`、host 用 CRT 4 本は `<exe_dir>\vcrt`。
  音響調整のボタン・設定・検索・About・自動表示・再生情報とユーザー VST を有効にする。
  mIV Sound の保存先は `data/effetune`、旧 APPDATA の共有データは移行しない。
  任意のユーザー VST が独自に APPDATA 等を使うことはある。
  設計・保守方針 (CI guard 等) は [docs/portable-build-plan.md](portable-build-plan.md)。
  `portable` feature の cfg 分岐は `scripts/test-full.ps1` の `cargo check --locked --bin mimageviewer-core --features portable` が番人。
  test-full は既存テストの前に clippy → rustc warning の増加検査 (`test-script` 付きの本体とリポジトリ内 path 依存) → portable check の順で確認する。
  warning 検査には Python 3.10 以降が必要。`scripts/warning-baseline.txt` の初期生成・明示的に受け入れた警告の更新は
  `python scripts/check_rust_warnings.py --update` で行い、差分を確認して保持理由をコミットに残す
  ([git-workflow.md](git-workflow.md#formatting))。警告を減らしただけなら全体テストは止めない。
- **mIV Sound 配布境界**: 単体exe版／インストーラ版／ポータブル版は承認済み VERSION とbundle全体を
  `third_party/miv-sound/<ver>/manifest.sha256` に固定し、署名前とlauncher build時に欠落・追加・
  改変を拒否する。署名stageは固定target配下だけ許可し、PEのchecksum／証明書以外は原本と同一、
  指定発行元の有効署名があることも検証する。未署名の開発buildはraw原本の完全一致が必要。
  launcherは `runtime/<version>/effetune/<hash12>-<generation>/mIV Sound.vst3/` に
  検証済み世代を一度だけ公開する。公開処理は既存・使用中treeの移動、置換、削除をしない。**atomicなのは
  完全な世代を指す小さなcurrent pointerの更新**であり、treeのin-place修復ではない。
  正常時は一覧・サイズ・更新時刻・作成時刻stampだけを検査し、全量再hashとwrite lockを避ける。
  不一致は別世代を全hash検証して公開する。core の起動後の runtime 清掃 worker が、current と
  使用中の固定世代以外を best-effort 削除する。各coreが世代shared leaseを保持し、
  清掃はcandidateのexclusive leaseと版の公開lockを削除完了まで保持する。
  lease／抽出／公開lockは削除tree外の `runtime/.locks/` に固定して削除しない。
  publisherは外側lock→既存 `.effetune.lock` の順に両方を取得して旧launcherとも直列化する。
  ロック未対応旧coreもprocess画像で確認し、同版の別coreが動く間は全旧世代を保持する。
  公開用 OS lock が busy、current が不明、
  core の固定世代が未確定・未知の配置なら世代清掃を見送り、初期化は待たせない。
  hash12はcontent SHA256先頭12桁（stampはfull hashを比較）。公開前に最深fileのUTF-16長を確認し、
  260以上なら明示理由で拒否する。publisher busyはworkerのOS lockを最大60秒待ってpointerを再確認する。
  repair不能／timeoutでもcoreは起動し、理由と実際に拒否した世代をenvで渡してUnavailableにする。
  音響調整ボタンで既存load workerから再確認し、拒否世代とは別の公開済み世代だけ採用する。
  成功時も選択したgenerationをenvで渡し、coreはそのpathを一度解決して固定する。
  メタデータを保持した内容改変は既存asset shortcutと同様に検出範囲外。
  通知原文とmanifestは `third_party/miv-sound/<ver>/` に追跡し、`.gitattributes -text`で
  checkout時の改行変換を防ぐ。
- **CRT 境界**: `.cargo/config.toml` で mIV 自身の x86_64 exe と Susie ワーカー (i686) は
  `+crt-static` を維持する。一方、Microsoft build の ONNX Runtime は動的 VC runtime を import
  するため、公式 VC/Redist 由来の x64 4本を全配布 exe の隣へ app-local 配置する。
  EffeTune pluginも動的VC runtimeをimportする。hostは
  `data_dir/vst3/hosts/<host+CRT SHA256>/mimageviewer-vst3-host.exe`、同梱CRTは非検索subdir `vcrt/`。
  hostはCRTを一組で選ぶ。System32の全4本が存在・版数読取可能で各DLLのfile versionが
  同梱版以上なら全4本System32、それ以外は全4本同梱。選択後に依存順で絶対pathからpreloadし、
  途中のsource切替はしない。選択元と両版数をlogへ記録する。shared host直下に固定CRTを置かず、抽出は一致bytesを
  書き換えず、成功だけcacheして失敗の再試行を許す。portableはこの抽出経路を使わない。
  `scripts/check-vcrt-pe-dependencies.ps1` が全配布 PE の machine / import closure と、CRT・ORT の
  Microsoft 署名、CRT の同一版・最低版・manifest hash を検査する。未知の `msvcp*` /
  `vcruntime*` / `concrt*` import は gate failure とし、追加 DLL を場当たり的に配布しない。
  app-local CRT は Windows Update で更新されないため、toolchain / native dependency 更新時に
  `vendor/vcrt/provenance.json` と実体を一体で見直す。
- **VLM worker の配布境界**: 通常版は `vendor/vlm-worker/mimageviewer-vlm.exe` を core に内包し、
  ポータブル版は exe の隣に置く。release / portable は内包・コピー前に `build-vlm-worker.ps1` を呼び、
  現ソースに一致する worker は再利用し、不足・不一致なら再ビルドする。`-SkipBuild` でも identity を照合する。
  release は vendor worker を core 内包前に署名し、portable はコピー後の `$portablePe` に含めて署名・検証する。
  両方の PE gate に含め、`VLM-WORKER-LICENSE.txt` は本体の全文表示と portable の loose file に保持する。
  モデルは内包せず追加ダウンロードとする。復旧・固定ソース・SDK の前提は [native-dependencies.md](native-dependencies.md#ローカル-ai-説明文-worker)。
- **設定保存先**: インストーラ版・単体exe版は `%APPDATA%\mimageviewer`、
  ポータブル版は `<exe_dir>\data` (書込不可なら APPDATA へフォールバックせずエラー起動拒否)。

### 派生版への切替の前提（F2a）

固定値の正本は `config/miv-sound.rs`。手順は [mIV Sound のビルド](miv-sound-build.md)。
候補IDを指定した自動検証・実機確認・独立レビューの後、同じ候補を明示承認する。
ctest を省いた候補は、その候補の ctest 成功記録を付けるまで承認できない。
配布ビルドは承認 manifest を照合するだけで生成しない。旧 Mixwright 原本は配布入力にしない。
F2b の移行、F3 の公開文書、F4 のポータブル有効化が揃うまで、この切替を公開しない。
F4 の plugin DLL 署名も既存の署名差分検査を通す。公開前には host と plugin DLL を VirusTotal で確認し、
Google/Microsoft の検出があれば公開を止める（送信の都度、利用者の了承を得る）。

### ブラウザ連携：本体を先に公開するとき

本体の公開と、拡張のストア公開は別工程とする。拡張が未公開の間は次を確認する。

- 日本語のマニュアルと、`privacy.html` の日本語・英語の両方の節を確認する。マニュアルの `browser-integration.html#install-extension` が「公開準備中」で、未公開のストア URL や、今すぐ利用できると読める案内を載せていない。本体の環境設定からのリンク先が存在する。英語マニュアルの新設は要求しない。
- `privacy.html` の日英両方に、Chrome／Edge の HKCU の2キー、`%APPDATA%\mimageviewer\browser-host`、画像の既定保存先と変更、解除・アンインストールで消す範囲と残る画像、別アカウントでの解除の注意を記載している。本体自身が画像サイトへ接続すると誤記していない。
- 拡張の通信・Cookie・参照元・redirect・座標記録の開示を公開前の必須作業として残す。「ネットワーク通信はない」など、機能全体への断定で説明を省略していない。
- 製品ページの「安心して使えます」と privacy の内容が矛盾しない。拡張の紹介カードはストア公開前には追加しない。
- 段階7の登録・設定画面の独立レビューと、必要な本体の自動検証を別途完了する。文書の構文・リンク確認を、製品の実機確認やレビュー成功として扱わない。

拡張の ZIP 作成・ストア公開の工程は次の節。本体の版ごとに拡張を提出する必要はない。

### ブラウザ拡張の ZIP（Chrome / Edge）

拡張は `browser-extension/` の単一ソースから作る。`manifest.json` の `version` は mIV 本体と独立し、
拡張の収録ファイルを変更してストアへ更新を提出するときだけ進める。本体だけのリリースで拡張の版を上げたり、
同じ拡張を提出し直したりしない。初回を含む公開・提出は利用者がストアのアカウントで行う。

1. 拡張を変更した場合、次の非対話テストを実行する。
   ```powershell
   node --test browser-extension/tests/worker.test.cjs
   .\scripts\test-package-browser-extension.ps1
   ```
2. 配布する ZIP を作る。
   ```powershell
   .\scripts\package-browser-extension.ps1
   ```
   出力は `target/browser-extension/` の次の 3 ファイル。

   - `mimageviewer-browser-extension-chrome-v<EXT_VERSION>.zip` (Chrome 用、key 入り)
   - `mimageviewer-browser-extension-edge-v<EXT_VERSION>.zip` (Edge の確認用、key 入り)
   - `mimageviewer-browser-extension-edge-v<EXT_VERSION>-store.zip` (Edge の提出用、key なし)

   スクリプトは、`store-keys.json` の公開鍵から SHA-256 の先頭 16 バイトを a〜p の ID に変換して指定 ID と照合し、
   ソース manifest が Chrome の公開鍵であることも検査する。Edge の確認用は生成する manifest の公開鍵だけを置き換える。
   Edge の提出用は確認用の manifest から key の 1 行だけを取り除き、正しい JSON で key 以外の全フィールドが同じことを検査する。
   ソース、テスト、鍵の控えを変更せず、manifest・worker・座標用 script・ja/en の messages・4 サイズの icon だけを収録する。
   ZIP の順序・時刻・圧縮設定は固定。テストは 3 種とも 2 回の ZIP のバイト一致、権限・翻訳・収録内容とソース不変を検査する。
   Edge の提出用は key がなく、確認用と比べて key 行以外の manifest のバイトと全フィールド、manifest 以外の収録物のバイトが同じことも検査する。
   `-OutputDirectory` はこの worktree の `target/browser-extension` 内だけ指定でき、junction 等への出力は拒否する。
3. **提出の前に、利用者のブラウザで通しの確認をする** (初回の提出と、拡張の動きを変えた更新のとき)。
   モック・ZIP の検査では、実際のブラウザでの動作は確かめられない。
   - 準備:
     - 普段のプロファイルは使わず、試験用のプロファイルを使う。
       Chrome は `chrome.exe --user-data-dir=C:\miv-test-v5\818\chrome-profile`、Edge は `msedge.exe --user-data-dir=C:\miv-test-v5\818\edge-profile` で起動する。
     - Edge は新しいプロファイルでも Windows のアカウントで自動的にサインインし、同期を始めることがある (2026-11-23、利用者の観測)。
       起動したら、拡張を読み込む前に「設定 → プロファイル → 同期」で同期をオフにする。同期で入った拡張機能や設定は、試験用のプロファイルでも削除・変更しない (普段の Edge に伝わる)。
       Chrome は自動でサインインしないが、ログインや同期を求められたら断る。
       利用者に渡す手引きの例は `C:\home\mimageviewer-subpc\browser818\store-check\guide-store-check.md`。
     - 拡張機能のページで「デベロッパー モード」を ON にし、手順 2 の key 入りの ZIP (Edge は `-store` の付かない確認用) を展開したフォルダを「パッケージ化されていない拡張機能を読み込む」で読み込む。
     - 拡張のフォルダを新しい版に差し替えたら、ブラウザを起動し直していても古い版のコードが動き続けることがある。Chrome は拡張機能のページで拡張の「再読み込み」を押し、Edge は拡張を削除してから読み込み直す (2026-11-23、0.2.1 の確認で利用者が観測)。
       Chrome には chrome 用、Edge には edge 用を読み込む。
     - 表示された拡張の ID がストアの ID (Chrome `fpppoodelfkddekjahhmalmmfdhbpdma` / Edge `dlcbdkekoppppebnhhncghhglkkccdhk`) と同じことを確かめる。
       違うと、mIV とつながらない。
     - mIV は公開版 (または候補) の通常版で、環境設定 →「起動と連携」→「ブラウザ連携」を登録する。
       保存先は試験用のフォルダ (例 `C:\miv-test-v5\818\images`) にする。
   - ローカルの試験ページで、先に全部見る:
     - `testpage\serve-test-page.ps1` で `http://127.0.0.1:8818/` を起動する。この PC の中だけで動き、受けた要求と Referer を表示する。
       試験ページ一式は §1.818 の確認で作った `testpage\` (index.html・img・サーバ)。
     - T1 (JPEG / PNG / WebP / GIF): 右クリック →「mIV で見る」で、ブラウザのページ部分に重なった mIV の窓で開く。
       初回は、サイトへのアクセス許可の確認が出る。mIV が起動していなければ起動する。
     - T2: 小さい画像から、リンク先の大きい画像 (2400×1800) が開く。
     - T3: 参照元が要る画像が開き、サーバの行に `Referer=http://127.0.0.1:8818/` が出る。
     - T4: 転送される画像が開く。`Get-Content -LiteralPath <保存したファイル> -Stream Zone.Identifier` で、
       `HostUrl` が転送後の `/img/redir-g.png`、`ReferrerUrl` が試験ページになっている。
     - T5: 文字や余白の右クリックには「mIV で見る」が出ない。
     - サイトの許可を断ったとき、処理中に別の画像を選んだときに、拡張のアイコンに知らせが出る。
     - mIV の窓を閉じる・Esc でブラウザへ戻れる。場所▼ の「ブラウザ閲覧」に、保存した月別フォルダが出る。
     - Edge では T1・T3・T4 だけを繰り返す。
   - 実サイトは 1 か所・1 枚だけ:
     - ログイン不要で全年齢の公開ページを使う (例: `https://commons.wikimedia.org/wiki/Main_Page`)。
     - ローカルで見た項目は繰り返さない。実サイトで新しく確かめるのは、HTTPS・CDN の転送・サイト独自のメニュー (Shift+右クリック) だけ。
   - 後片付け:
     - 保存した試験画像と、試験用のプロファイルのフォルダを削除する。
     - 登録を残すかどうかは利用者が決める。
     - 結果を記録し、NG があれば提出しない。
4. Chrome ウェブストアへは従来どおり key 入りの Chrome 用 ZIP、Microsoft Edge アドオンへは key なしの Edge 提出用 (`-store.zip`) を提出する。
   Edge の Partner Center が key 入りの manifest を拒否したため (2026-11-23、利用者の提出時の画面)。Chrome は key 入りで受け付けられた。
   ストアの説明・権限ごとの理由・プライバシーの開示は
   [ブラウザ連携の設計 §9.6・§9.10・§11](browser-to-miv-plan.md) に合わせる。
   拡張の更新も審査を伴うので、本体の公開と切り離して扱う。拡張と native host の通信の版 `v` を先に進めず、
   新しい mIV は公開済みの古い拡張と動くようにする。モック・ZIP の検査だけでブラウザでの動作確認済みとはしない。

## リリース手順チェックリスト

**担当: ClaudeCode Opus 5.6 / high (担当範囲は2026-09-09決定、モデルは2026-12-23更新)。** Phase 0〜5の公開準備、
配布ビルド・署名、公開、配布チャネルへの反映を通して担当する。開発側から対象commitと
検証記録を受け取り、定型公開作業ごとのCodexレビューや親役の追加は不要。
製品コード等の修正が必要になった場合の境界は
[開発と公開の担当・引き継ぎ](release-operations.md#開発と公開の担当・引き継ぎ) を参照する。

リリース時は以下を漏れなく更新・作成すること。

**過去リリースで踏んだ落とし穴・判断基準・復旧手順は
[docs/release-operations.md](release-operations.md) に集約している。**
本チェックリストが手順の正本で、release-operations.md はその補助 (stale core cache /
署名セッション切れ / タグ再打ち直し / FFmpeg LGPL ソース同一性 / ポータブル AV 誤検知 /
配布チャネル別の注意など)。開発担当からClaudeCode Opusの公開タスクへ引き継ぐ際に一読する。

### Phase 0: 変更履歴の準備とユーザーレビュー (必ず最初)

更新履歴は `update_check.rs` 経由でアプリ内アップデート通知ダイアログにそのまま
表示される (= GitHub Releases の `body` がユーザーに読まれる)。誤字・内部用語の
混入・粗い表現があると公開後に取り返しが付かないので、以下の順で進める。

- **CHANGELOG.md の更新履歴セクション** にこのバージョンの新エントリを追加 (旧版と
  同じ `### vX.Y.Z (YYYY-MM-DD)` ヘッダ + 箇条書きフォーマット)。書き方は [public-wording-policies.md](public-wording-policies.md)
  の「マニュアル・製品ページの記述方針」に従う:
  - **見出しにリリース日を `(YYYY-MM-DD)` 形式で付ける** (他バージョンと揃える)。
    日付はそのリリースの GitHub タグ公開日 (= Phase 1 で製品ページの「最終更新」に
    書くのと同じ日)。`gen-changelog-html.py` がこの括弧内の日付をパースして
    マニュアルの更新履歴ページ (changelog.html) の見出しに併記するので、形式を崩さない
  - 内部実装語 (Tantivy / SQLite / 並行処理用語) は使わない
  - バージョン番号タグ (v0.8.2+ 等) は本文に書かない (見出しに 1 回だけ)
  - 過去のユーザー報告日付 / コミットハッシュは書かない
  - 「⚠️ 」プレフィックスは初回起動時に何かが起きる注意 (索引再構築等) に限定
  - 更新履歴は 2026-09 に README.md から `CHANGELOG.md` へ移した。README には書かない
    (README は概要・特長・ダウンロードを冒頭に置く入口で、更新履歴へはリンクだけ置く)
- **ユーザーに CHANGELOG.md の更新履歴を見せて承認を得る**。OK が出るまで Phase 1 へ
  進まない。
- (任意) GitHub Release 用 body は基本 CHANGELOG.md の該当セクションをそのまま
  コピペで OK。手作業で別途書き直さない (= 表記ゆれを生まない)。
- **⚠️ 8KB 上限チェック (大型リリースで必須)**: アプリ内更新通知は
  `update_check.rs` の `BODY_CAP = 8 * 1024` で **先頭 8KB (UTF-8 バイト)** に切られる。
  CHANGELOG.md の該当セクションが 8KB を超えると、後半の項目 (= 末尾に置きがちな新機能 /
  バグ修正) が通知に出ない。リリース前に必ずバイト数を測る:
  ```bash
  # 見出しは "### vX.Y.Z (YYYY-MM-DD)" 形式なので、版番号の後ろは空白か行末で区切る
  awk '/^### vX\.Y\.Z( |$)/{f=1} /^### v<前版>( |$)/{f=0} f' CHANGELOG.md | wc -c
  ```
  - **8KB 以内**: CHANGELOG.md のセクションをそのまま Release body に使う (上記)。
  - **8KB 超過**: CHANGELOG.md はフル版のまま残し、**`docs/release-body-<version>.md` に
    8KB 以内の短縮版を別途作成**する (BOM なし、Markdown。通知ダイアログは Markdown
    レンダリング対応なので見出し・箇条書き可)。短縮版は「目玉の新機能 → 主な改善 →
    主なバグ修正」の順で前方に重要項目を寄せ、全項目は CHANGELOG.md を参照する旨のリンクを
    冒頭に入れる。**この短縮版ファイルを Phase 4 の Release body に使う** (下記)。
    作成後 `wc -c docs/release-body-<version>.md` で 8192 以下を確認。
    - 注意: 8KB 上限は **更新を受け取る側 (= 旧バージョンのバイナリ)** に焼かれている
      ので、今リリースで `BODY_CAP` を上げても今回の通知には効かない (効くのは次版以降)。
      短縮版で回避するのが確実。
    - 実例: v1.0.0 (README セクション 17.5KB → [docs/archive/release/release-body-v1.0.0.md](archive/release/release-body-v1.0.0.md) 6KB)。

### Phase 1: バージョン番号・関連ファイル更新

承認を得た上で以下を更新:

1. `Cargo.toml` — バージョン番号
2. `installer/mimageviewer.iss` — `MyAppVersion`
3. `installer/readme.txt` — 先頭の版表記・更新履歴リンク (Vector 同梱用)
3.5. `installer/readme_portable.txt` — 先頭の版表記 (ポータブル版 zip 同梱用、v1.1.0+)
4. `htdocs/mimageviewer/index.html` — ダウンロードセクションのバージョン表記と
   **「最終更新: YYYY-MM-DD」の日付** (`.download-info` の `.meta` 行)。日付は今回の
   リリース日 (= GitHub Release 公開日と揃える) を記入する。
   **ポータブル版のダウンロードリンク URL もバージョンを含む** (`mImageViewer_portable_v<VER>.zip`)
   ので、バージョン表記と一緒に link href も更新すること (単体exe / setup.exe は非バージョン名で固定)。
   同じファイル冒頭の JSON-LD (`SoftwareApplication`) の **`softwareVersion` と `dateModified`** も
   揃えて更新する (`dateModified` は「最終更新」と同じ日付)。
4.5. **マニュアルの更新履歴ページを再生成** — Phase 0 で CHANGELOG.md の更新履歴セクションが
   承認されたら、`python scripts/gen-changelog-html.py` を実行して
   `htdocs/mimageviewer/manual/changelog.html` を作り直す。changelog.html は CHANGELOG.md の
   `## 更新履歴` から生成される**生成物**なので手で編集しない (編集すると次回再生成で消える)。
   生成後 `git diff` で最新版エントリが反映されていることを確認する。
5. `htdocs/mimageviewer/manual/index.html` — マニュアルのバージョン表記
5.5. **「重要な変更点」テーブルの追記** (操作・既定の変更があるリリースのみ) —
   [src/version_highlights.rs](../src/version_highlights.rs) の `TABLE` に今回バージョンの
   エントリ (`must_read` = 操作・既定の変更、`highlights` = 主な新機能) を追加する。
   更新後初回起動でユーザーに自動表示される (= ④ version-highlights、display-only、内部用語禁止)。
   操作・既定の変更が無いリリースでは追記不要。追記したら
   `cargo test --lib version_highlights::` でテーブルがパースできることを確認。
   あわせて「重要な変更点」の起動時ダイアログのスナップショット (`tests/snapshots/startup_whats_new_1093x614.png`・`_1366x728.png`) も変わるので、`UPDATE_SNAPSHOTS=1` で `ui_snapshot::startup_dialogs_small_viewport` だけを流して更新し、目で確かめて同じコミットに入れる (v5.15.0 で漏れ、build-dist の全体テストで止まった)。
   **暗い配色の 2 枚 (`startup_scale_parity_startup_whats_new_ui150_dark.png`・`_ui200_dark.png`) は本体 lib の別のテストなので、続けて**
   `cargo nextest run -p mimageviewer --lib -E 'test(/startup_scale_parity_startup_whats_new/)'` も `UPDATE_SNAPSHOTS=1` で流す (v6.6.0 で漏れ、同じく全体テストで止まった)。
   全体テストが途中の工程で失敗すると、後ろの工程 (doctest と vendor の egui 系) は流れない。直した後に `-SkipRustTests` で続けるなら、流れなかった工程を別に流す。
6. `htdocs/` 以下 — 新機能がマニュアル・製品ページに反映されていることを確認
   - 製品ページのカードの長さを `python scripts/check_site_cards.py` で検査する (「製品ページのカードは短く保つ」)。
   - マニュアルのページ内の目次が見出しと揃っているかを `python scripts/check_manual_toc.py` で検査する
     (目次のあるページで、見出しを足したのに目次へ載せていない・id が無い、を見つける。§1.1121)。
   - マニュアル左サイドバーを持つ通常ページ 40 ページでリンク一覧が揃っているか (2026-12-24 時点)
     `htdocs/mimageviewer/manual/` 配下で一括確認:
     ```bash
     cd htdocs/mimageviewer/manual && for f in *.html; do
       grep -q 'sidebar-section' "$f" || continue
       echo "=== $f ==="
       sed -n '/sidebar-section/,/<\/nav>/p' "$f" \
         | grep -E 'href="[a-z-]+\.html"' | wc -l
     done
     ```
     各ページが 40 以外 (= いずれかのページ名リンクが抜けている) なら同期を合わせる。
     ページを増減したらこの数も更新する (数そのものより、**全ページが同じ数で揃っている**ことが要件)。
     `tut-*.html` など `sidebar-section` を持たないチュートリアルページは別レイアウトなので対象外。
     新規の通常ページを追加した際はサイドバーを持つ全ページを更新すること
     (`changelog.html` のサイドバーは `gen-changelog-html.py` が `getting-started.html` から
     コピーするので、他の通常ページを更新してから再生成すれば自動で揃う)。
6.5. **既知の問題ページの棚卸し** — [htdocs/mimageviewer/manual/known-issues.html](../htdocs/mimageviewer/manual/known-issues.html)
   から、**この版で直した項目を削除する**。残す項目の記述が現行版で正しいかも見る
   (回避方法が変わっていないか)。**掲載が 0 件になったら「現時点で把握している不具合はありません。」
   と明記する** (見出しごと消さない。ページが空だと「更新が止まった」と読まれるため)。
   - 載せる基準: ①通常の操作で遭遇し得る ②不具合だと思う見た目をしている ③回避策があるか
     「環境のせいではない」と言える。次の版で直す予定の不具合も、公開中の版で起きる間は載せ、
     「次のバージョンで修正します。」と書く (版番号は書かない。直した版の公開時にこのステップで削除する)。
     backlog の大半は設計上の負債なので載せない。
   - **このステップを飛ばすとページが腐る**。以前ページを置いたときに放置されて消えた経緯がある。
6.6. **サイトマップを再生成** — htdocs の編集がすべて終わったら
   `python scripts/gen-sitemap-xml.py` を実行して `htdocs/sitemap.xml` を作り直し、
   出力に出た added / removed が意図どおりか確認してコミットする。sitemap.xml は
   **生成物**なので手で編集しない。`<lastmod>` は git の最終コミット日から取るため、
   **htdocs の編集をコミットした後に実行する** (未コミットのページは当日付になる)。
   `--check` を付けると書き換えずに、古ければ exit 1 で知らせる。
   - **このステップを飛ばすと sitemap が静かに腐る**。2026-09 の点検時、8/23 から
     37 ページが変わったのに `<lastmod>` が 1 つも動いておらず、`manual/external-tools.html`
     は追加されたまま一度も sitemap に入っていなかった。手順のどこからも参照されて
     いなかったので、腐る以外の道が無かった。
6.7. **「マニュアルに質問」の別名をマニュアルに合わせる** — マニュアルの編集がすべて終わったら
   `.\scripts\help-llm-eval\regen-aliases.ps1 -CheckOnly` を流す (開発機、GPU は使わない)。
   `0 stale, 0 missing` でなければ (`cargo check` が出す `help aliases: N stale, M missing` の警告と同じ)、ClaudeCode が開発機で
   run-heavy の `-Gpu` から `regen-aliases.ps1` を流して、ずれた節の別名だけを作り直し、表示される新旧の別名を見てから
   `crates/help-index/data/aliases-ja.json` をコミットする。ずれた節は別名なしで検索されるだけで、ビルドは止まらない。
   手順と経緯は [docs/help-llm-1124-product-plan.md](help-llm-1124-product-plan.md) §4.2 (v6.5 の準備で 35 節がずれていた)。

### Phase 2: 依存物の確認 + 性能回帰チェック

6.3. **依存物の更新確認**: `.\scripts\check-dependency-updates.ps1` を実行し、
   標準出力と `target/dependency-updates/<日付>.md` の一覧を見て、上げるかを判断する。
   問い合わせ専用で依存物の取得・変更・インストールは行わない。手を入れているクレートを
   上げるときは、表にある変更記録 (`PATCHES.md` / `MIV-PATCH.md` / README の patch 節等) に
   従って変更を付け直す。月 1 回の自動実行もある。既存の PDFium 等の個別手順も引き続き行う。
   詳細は [リリース運用メモ](release-operations.md#依存物の更新確認) を参照。
   この表には PDFium・FFmpeg・LibRaw の `setup-*.sh check` の結果も入るので、6.3 の表でその行の問い合わせが成功している
   (`unavailable`・`skipped`・`unexpected check output` でない) 項目は、7・10・10.1 の「更新の確認 (`check`)」を流し直さない。
   スクリプトは問い合わせの失敗でも exit 0 で終わるので、成功していない行はその項目の `check` を個別に流す。それぞれのライセンス・実体・同一性の確認は残す (§1.961)。
   パッチ版で省けるものは下の「パッチ版で省けるもの」。

6.4. (欠番) 普段使いの mIV の `panic.log` の棚卸しは、v6.9.0 を最後に省く (2026-12-29 利用者決定。公開前のテストとサブ PC の確認が増えたため)。
   異常終了の報告を調べるときは `scripts/check-panic-log.ps1` を今も使える。普段使いのログは、読む前に利用者に聞く。

6.5. **GitHub Actions の CI が緑であることを確認** (`gh run list --limit 5`)。
   赤なら原因を直してからリリース作業に入る。現在の job は `cargo fmt --check` と viewer context 監査の 2 本。
   **CI は main / master への push・PR・手動の実行で流れるが、master は公開まで push せず PR も通常は作らないので、公開前に手元で同じ 2 本を確かめる**:
   - `cargo fmt --all --check` を、**配布ビルドの入力の作業場所で**流す (`.claude\worktrees\` の中でも通る。v5.10.1 は通らなかったため
     整形の崩れがビルドの後に見つかり、タグとビルドの入力が 1 ファイルずれた。§1.961)。
   - viewer context 監査 (`cargo test --locked -p viewer_context_audit` + `cargo run --locked -p viewer_context_audit`) は、
     9.8 の `test-lib-full.ps1` は最初に、`test-full.ps1` は nextest の事前確認と clippy・警告の増加・portable check の後に、同じ 2 つを同じ引数で流す。失敗なら後続のテストへ進まずに止まる
     (`scripts/test-tools-common.ps1` の `Invoke-MivViewerContextAudit`)。9.8 は毎リリース必須なので、ここで別に流さなくてよい。
     9.8 より前に確かめたいときだけ手で流す。
   v5.6.0 は公開後の CI で、v5.9.0 は公開前の手元の実行で、監査の許可リストに未登録の API が見つかった。
   (ubuntu での非 Windows cfg の `cargo check` job は 2026-09-29 に廃止した。mIV は Windows 専用で、
   この job のための修正と、どこでも実行されない `cfg(not(windows))` 側のコードが増え続けていたため。
   非 Windows でコンパイルが通るかは今後は検査しないので、復活させない。)
   失敗ログの読み方: `gh run view <run-id> --log-failed` はビルド全体の warning も含むため、
   ファイルへ落として `error[E` で絞り込む (`-->` の行に実ファイル位置が出る)。
7. PDFium の更新確認（`bash scripts/setup-pdfium.sh check`）
   更新時は `python scripts/generate-pdfium-license.py` で内部部品を含む全文を作り直し、
   差分と `python scripts/generate-pdfium-license.py --check`、About の表記・全文を確認する。
   installer / portable に `PDFIUM-LICENSE.txt` の全文が入ることを確認する。
8. ONNX Runtime DLL の配置確認（`bash scripts/setup-ort.sh`、ort クレート更新時は必須）
9. Susie ワーカーの再ビルド（`bash scripts/setup-susie-worker.sh`）
10. FFmpeg LGPL shared build の更新確認（`bash scripts/setup-ffmpeg.sh check` はローリング資産を除外し、
    最新の版付き `autobuild-*` 資産と比較する）。major・minor・patch（省略時は 0）・コミット数を数値で比較し、
    手元が新しい場合も `Up to date.` とする。取得時も格下げは拒否し、比較不能なら失敗する。バージョンを上げる場合は
    `vendor/ffmpeg/VERSION`・実 DLL の `ProductVersion`・対応ソースを同じ commit に揃え、
    `src/video/ffmpeg_loader.rs` の DLL 名も一致するか確認。LGPL 通知の更新も忘れずに
    ([native-dependencies.md](native-dependencies.md) の「FFmpeg LGPL DLL 管理」節)
10.1. LibRaw の更新確認（エージェント用 `bash scripts/setup-libraw.sh check`）。
    リリース前に [docs/libraw-source-distribution.md](libraw-source-distribution.md) の SHA-256 と
    同梱版を照合し、LibRaw の対応ソースを mikage.to に配置する。installer / portable に
    `LIBRAW-LICENSE.txt` / `ZLIB-LICENSE.txt` / `LIBJPEG-TURBO-LICENSE.txt` が入ることも確認する。
10.2. AVIF 依存更新確認（エージェント用 `bash scripts/setup-libavif.sh check`）。
    `vendor/libavif/VERSION` と静的ライブラリの組合せを照合し、AVIF fixture gate を確認する。
    installer / portable に `LIBAVIF-LICENSE.txt` / `DAV1D-LICENSE.txt` /
    `LIBYUV-LICENSE.txt` の全文が入ることを確認する。
10.3. 同梱 AI モデルのライセンス全文・著作権表記を確認する。
    Real-ESRGAN realesr-general-x4v3 (BSD-3-Clause) / Real-CUGAN (MIT、改変版) / MI-GAN (MIT、改変版) の
    `AI-MODELS-LICENSE.txt` と YuNet の `YUNET-LICENSE.txt` が installer / portable に入り、
    アプリの「バージョン情報」からも全文を開けることを確認する (§1.1214)。
11. VST3 host bridge の確認 (v0.9.0+):
    - `vendor/vst3sdk/` が配置済み (`bash scripts/setup-vst3-sdk.sh`)
    - `vendor/vst3-host/mimageviewer-vst3-host.exe` が最新の C++ ソースでビルド済み
      (`cmake --build crates/vst3-host/build --config Release`)
    - 商用プラグイン (Pro-Q 4 等) で実機確認: 環境設定→動画タブで VST3 を ON →
      管理ウィンドウからプラグインをロード → 動画再生で音声がプラグインを通る /
      HUD の VST ボタンで GUI 開閉 (V キーショートカットは存在しない。VST ボタンは
      フル機能モードのメインウィンドウ・フルスクリーンのみ = detached では非表示)
    ※ `vendor/` 直下の必須ファイルは `build.rs` で起動時にチェックしており、
      不足していると `cargo build` が復旧手順付きで止まるようになっている。

9.5. **bench 回帰チェック** (検索周りに変更を入れたリリース、または Rust toolchain (`rust-toolchain.toml`) や tantivy を上げたリリースで実施):
   ```bash
   cargo run --release --features dev-tools --bin bench_search -- --docs 50000 --json /tmp/bench_new.json
   python scripts/check_bench_regression.py vendor/bench_baseline.json /tmp/bench_new.json
   ```
   - 経緯: backlog §1.424 (v4.8.1 で出荷後に削除。調査の全文は commit `94017f82e` の `docs/next-release-backlog.md`、要約は `vendor/tantivy/MIV-PATCH.md`) で Rust 1.95 以降の 2 語の AND の採点が遅くなったため、toolchain・tantivy 更新時も確認する。
   - toolchain・tantivy を上げたときは、bench に加えて製品本体の生成コードも確かめる (bench の bin と製品 exe で展開のされ方が違い、bench だけでは見落とすため)。
     `CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release --bin mimageviewer-core --target-dir target/core-sym` の後、
     `dumpbin /disasm:nobytes target/core-sym/release/mimageviewer-core.exe` で、`tantivy::query::intersection` の `Intersection` に対する `Scorer` 実装の `score` (型引数 `TermScorer` 版と `Box<dyn Scorer>` 版) と、MIV 改変の `score_out_of_line` を探し、
     `unpcklps`/`addps`/`divps` (左右 2 語を SIMD でまとめた形) が無いことを確かめる。
     `impl$N` の番号は上流の変更で変わる (0.26.2 は `impl$3`、0.27.0 は `impl$5`) ので、番号ではなく名前空間と型引数で探す。
     0.27.0 での照合の手順と結果は [依存物の更新記録 2026-10-28](dependency-update-20261028.md) の段 C を参照。
   - bench は、ほかの build / test が動いていない状態で測る。並行ビルドの負荷で、無関係の query まで +80% 以上ぶれた例がある (2026-10-28)。
   - 初回 (vendor/bench_baseline.json の queries が空) は `--save` で baseline を登録:
     `python scripts/check_bench_regression.py --save vendor/bench_baseline.json /tmp/bench_new.json`
   - 既存 baseline と比較して **+30% 超 かつ +1.0ms 超の劣化**で exit 1。原因を切り分けてから先に進む。
     Tantivy 等の依存更新で正当な変動なら `--save` で baseline を更新する。
     比率だけ超えたミリ秒未満のクエリは `NOISE` と表示されるだけで失敗にならない (計測ばらつきのほうが大きいため)。
   - 1 回きりの計測は外れ値を引く。失敗したら同じバイナリで 2〜3 回測り、JSON を並べて渡すと query ごとの最良値で判定する:
     `python scripts/check_bench_regression.py vendor/bench_baseline.json run1.json run2.json run3.json`。
     **ノイズと判断した場合に `--save` で baseline を上書きしない** (`--save` は 1 ファイルだけ受け付ける)。

9.6. **perf smoke** (正規手順は idle 7ケースと合わせた ReleaseChecks suite。毎リリース実施。
   **2026-11-21 から、公開前にサブ PC で流す**。利用者決定: メイン PC では build 直後に計測が急に始まり、
   その間 PC に触れなくなるため):
   **順番 (2026-12-22 利用者決定、v6.6.0 から)**: Phase 3 の配布ビルドを**先に**流し、この 9.6 (診断 portable・キット・サブ PC の本番) は
   利用者がインストーラ版を確かめている間に並行して進める。Phase 4 の公開は、利用者の確認と ReleaseChecks の両方がそろってから。
   利用者の言葉: 「ReleaseChecksで問題が見つかるより、インストーラ版で動作確認して問題が見つかるケースのほうが多いと感じていますし、リスクの多い方からやるのがよさそうです。」
   ReleaseChecks で問題が出たら、配布ビルドと診断 portable の両方を作り直す (利用者はこの手戻りを了承済み)。
   重い処理は 1 本ずつなので、配布ビルド (約 1 時間半) の後に診断 portable (約 25 分) が走る。診断 portable とキットは、配布ビルドの入力と同じコミットで作る。
   配布ビルドの途中で master にコミットしない (v6.5.0 では文書のコミットを 1 件積み、診断 portable とキットのコミットがずれた。ソースの照合値は一致していた)。
   1. **メイン PC で診断 portable とキットを作る** (計測も起動もしない)。診断 portable は、
      **専用の worktree `C:\miv-relcheck\root`** を配布ビルドの入力と同じコミットに合わせて、その中でビルドする。
      試験用ビルドは「証拠フォルダがビルドした repository root の下にあること」を確かめるので、サブ PC でもキットを
      **同じ path `C:\miv-relcheck\root`** に置く必要がある (サブ PC には C: しか無く、`C:\home\mimageviewer` は別の用途で使用中)。
      (a) 専用 worktree を用意する。無ければ `git worktree add --detach C:\miv-relcheck\root <コミット>` で作り、
      [git-workflow.md](git-workflow.md) の決まりどおり vendor を実体コピーする (junction 禁止)。既にあれば、コミットを合わせる。
      vendor の中身が変わった版では、ビルドのエラーが示すフォルダを `C:\home\mimageviewer\vendor\` からコピーし直す。
      ```powershell
      git -C C:\miv-relcheck\root checkout --detach <配布ビルドの入力のコミット>
      ```
      (b) 専用 worktree の中で診断 portable をビルドする (エージェントは `run-heavy.ps1` 経由。初回や大きな更新の後は全ビルド、以後は差分)。
      ```powershell
      cd C:\miv-relcheck\root
      .\scripts\prepare-portable-smoke.ps1 -TestScript
      ```
      (c) キットは、**キットのスクリプトを持つ repository (通常は `C:\home\mimageviewer`) から**作る。専用 worktree のコミットが
      キットのスクリプトより古い版 (v5.5.0 以前のタグなど) でも同じ手順で済む。
      ```powershell
      cd C:\home\mimageviewer
      .\scripts\relcheck-kit\New-ReleaseCheckKit.ps1 -ArtifactRepo C:\miv-relcheck\root
      ```
      キットは `C:\home\mimageviewer-subpc\relcheck\relcheck-<artifact の HEAD 先頭 9 桁>-<UTC 日時>\` にでき、
      最後に表示される `Kit manifest SHA-256` と `Run root on the sub-PC` を依頼文とリリース記録に写す。
      呼び出す側の `scripts/`、専用 worktree の指紋の対象のソースと `scripts/build-portable.ps1` が、コミット済みで clean でなければ止まる。
      診断 portable を別の worktree からコピーして持ち込まない (ビルドした root が違うと、本番が証拠フォルダの検査で止まる)。
   2. **統括がサブ PC 担当へ依頼する**。依頼文は [サブ PC の ReleaseChecks 依頼の雛形](subpc-release-checks-brief.md) から作る。
      ほかのサブ PC 依頼と重ねない。時間帯の制限は無く、夜でも頼んでよい (夜間試験は 2026-12-11 から保留)。送る前に、サブ PC 担当に「次の依頼を受けられるか」を聞き、
      前の依頼が終わっていることを確かめる。サブ PC 担当が `ListAgents` に出ない・送っても `not active` になるときは、
      Remote Control が切れている。つなぎ直しは利用者に頼む (2026-11-22 に一度あった)。メイン PC 側では RDP の接続を切らず、
      RDP の窓を最小化しない (サブ PC の画面描画と前面の判定が成り立たなくなる)。メイン PC の作業は続けてよい。
   3. **サブ PC 担当が流す** (雛形の手順): キットをサブ PC の `C:\miv-relcheck\root` へコピー (前のキットがあれば名前を変えて退避。
      違う path に置くと、事前確認と本番は mIV を起動する前に止まる) → **ターミナル パネルから**事前確認
      `Run-SubPcProbe.cmd` (mIV を起動せず、使い捨ての窓で前面・DPI の表・作業領域の条件を確かめる) が READY なら、
      同じパネルから本番 `Run-SubPcSuite.cmd` (どちらもキットの `scripts\relcheck-kit\`、最後に `EXIT=<値>` を出す) →
      run フォルダをメイン PC の `C:\home\mimageviewer-subpc\relcheck\<kit-id>-results\` へ戻す。サブPCのキットはseed込みの本番約12分＋事前確認約1分。コピーとメインPCのbuildは別。
      **本番のあいだ、サブ PC 担当はシェルの命令 (待機のループや sleep を含む) を流さず、ターミナル パネルを読むだけにする**
      (2026-11-22 の 4 回目は、待機の命令だけを動かしていた回で前面を失った。その後は流さない形で通っている)。
      NOT_READY・SKIPPED・FAIL は回避策を足さずに止め、観測を返してもらう。
      ターミナル パネルは長い出力の先頭を落とすので、ケースごとの結果は run フォルダの `summary.json` と `release-record.md` を正とする。
   4. **メイン PC で照合する** (読み取りだけ):
      ```powershell
      .\scripts\relcheck-kit\Receive-ReleaseCheckResult.ps1 -Kit C:\home\mimageviewer-subpc\relcheck\<kit-id> -Result C:\home\mimageviewer-subpc\relcheck\<kit-id>-results\<run-id>
      ```
      キットが作成時のままで、結果がそのキットの artifact で計測されたものなら、summary の verdict と終了コードをそのまま返す。
      `release-record.md` をリリース記録へ写す。キットの artifact のコミットが配布ビルドの入力と同じことも記録で確かめる
      (配布ビルドの入力が変わったら、キットを作り直して流し直す)。
   - **数値の比較**: サブ PC (RTX 4060 Ti、1920×1080、RDP セッション) の値は、サブ PC の記録どうしでだけ比べる。
     メイン PC (RTX 4090) の過去の記録とは比べない。閾値・判定は両方で同じ。`release-record.md` の「実行:」の行に
     実行場所・画面・RDP の有無が出る。サブ PC で初めて全ケースが通った記録は v5.5.1 用の run `release-checks-20261122-042738-1a29230b`
     (PASS_WITH_WARNINGS。perf の drawn <16 ms は 0%、p95 32〜33 ms で WARN。RDP の描画の間隔によると見ている、未確認)。
   - **前面の判定** ([自動化計画 §11](release-check-automation-plan.md#relcheck-subpc-kit)): runner は、試験対象の mIV が知らせる root の窓
     (`root-window.json`) だけを前面化・照合に使い、各ケースの `foreground-timeline.jsonl` に前面の窓を記録する。
     前面の待ちの失敗が SKIPPED になるのは、待ちの間ずっと mIV 以外のプロセスが前面で、mIV の root が正常だったと記録で示せる場合だけ。
     mIV の別の窓・子孫・応答なし・記録の欠けは FAIL (製品の退行を SKIPPED に隠さない)。
   - **サブ PC が使えないとき**は、利用者の了承を取って従来どおりメイン PC の repository root で流す
     (エージェントが流すときはターミナル パネルから。ツールの裏のプロセスからは前面を取れず止まる、2026-11-17):
     ```powershell
     .\scripts\ui-smoke.ps1 -Scenario ReleaseChecks -InteractiveApproved
     ```
     この経路は診断 portable の build から始まる。**開始前に他アプリの窓を最小化し、build 待ちを含め終了まで PC に触れない**。
     同一ソースの診断 artifact が検証できる場合だけ `-SkipBuild` を追加できる (stale artifact の利用や設定保護の省略を認めるフラグではない)。
     FFmpeg CLI (`ffmpeg.exe`) が PATH に必要。
   - どちらの経路も、生成fixture／隔離dataのseed、7 idle、cached／uncached perf、通常終了・
     証跡保存・解析まで逐次実行する。**9.7も同じ1回のsuiteで確認し、重複実行しない**。
     repository経路はseed込み約7〜10分、初回buildは別。サブPCのキットは上記の約13分。
     いずれも新しい2ケースで従来より約2分増の概算。AI追加は別途準備・実行時間を見積もる。
     exact rootのforeground取得、runner所有窓への背面移行、測定中の状態を検証する。
     foreground不成立時は記録を残して停止し、環境を整えた別runでやり直す。自動retryはしない。
   - 結果は `target/ui-smoke/runs/<run-id>/summary.json` と `release-record.md` (サブ PC ではキットの root の下)。
     全必須caseの証跡と終了codeを確認する。0=PASS／PASS_WITH_WARNINGS、1=FAIL、2=SKIPPED／環境不成立。
     警告はリリース記録に残し、FAIL／SKIPPEDをPASSに読み替えない。
     `known-startup-first-frame` は測定操作前のstartup-overlay frame 1→2 gapだけ、上限500ms。
     gap時間は別記され、超過や通常操作中の未知100ms超はFAIL。段別内訳不足も環境注記に残す。
   - cached／uncachedで256個の異なるfolder-load、Ctrl+Down x5、Ctrl+G固定検索を検証する。
     drawnは直前tailが厳密に `request_repaint` のgapだけ、暫定n≥200／<16ms比率97%はWARN目標、
     raw `pre_grid.total_ms` p95≤0.5msは必須 (2026-12-14 に 0.3ms から緩めた。理由は release-check-automation-plan の表)。通常sleepをhitchとして集計しない。
   - AI／GPU経路変更版では同じ入口に `-IncludeFirstAi` を明示追加する
     (サブ PC のキット経路での first-ai は未確認。初めて使うときは結果の first-ai の行を確かめる)。
     UI／I/O経路変更版では普段のフォルダの短い手動確認も別に残す。生成fixtureの成功を
     実データ・配布版の厳密性能・native入力／IMEの確認へ読み替えない。
   - サブ PC で流すことは、利用者がリリース前の手順として決めた (2026-11-21)。2026-12-16 から**常設の実行了承がある**:
     サブ PC・サブ PC2 の Remote Control のセッションがつながっていて、利用者から「今は使う」などの特別な指示が無ければ、
     統括は毎回の了承なしで依頼を送ってよい (利用者の言葉: 「ReleaseCheckやテストですが、許可なくサブPC・サブPC２で実行してOKのルールとしたいです。
     リモで起動中で、特別な指示がされてない限り実施OKとしてください」)。送ったら、対象のキット・見込み時間 (約 15 分) を利用者へ一言伝える
     ([実行確認](interactive-release-verification.md) の「サブ PC のキットで流す ReleaseChecks」)。
     依頼文には範囲 (事前確認 1 回と本番 1 回、サブ PC 担当は再試行しない) と、この常設の了承によることを書く。キット内の使い捨て data・試験用 portable だけを使う決まりは同じ。
   - メイン PC で流す場合、採用は実行了承ではない。エージェント実行は [実行確認](interactive-release-verification.md)
     に従い対象・所要時間・desktop入力・使い捨てdata・AI有無への明示了承後だけ行う。
     `-InteractiveApproved` は了承済みの実行assertion。normal-profile起動禁止と
     [development-build-and-test-native.md](development-build-and-test-native.md) の「検証起動時の設定データ保護」は維持し、利用者の通常設定をseedにコピーしない。
     full gate／buildへ自動連結しない。詳細・採用証跡は [自動化計画](release-check-automation-plan.md)。

   **手動fallback／診断** (利用者が通常releaseを起動。UI／I/O変更版の実データ確認にも使う):
   ```powershell
   .\scripts\perf_smoke.ps1
   ```
   - `--perf-log` 付きで mImageViewer を起動 → 手動で起動・Ctrl+↓ 連打・Ctrl+G 検索を実行
     → スクリプトが `analyze_perf.py hitches` で 16ms 超のフレーム間隔を集計。
   - **`hitches` の件数をそのまま合否にしない**。mIV は静止時に意図的に就寝するので、
     操作の合間の sleep がすべて「ヒッチ」として数えられる (実測: 通常操作 55 秒で 108 件、
     最大 16 秒)。判定は**大きいギャップ 1 件ずつ、直前の `ui.tail_repaint.action`** を見る:
     - `none` = repaint を要求していない (= 入力待ちで就寝) → **正常**
     - `request_repaint_after_idle_upgrade` の遅延 wake → 予定遅延との一致を確認した場合は**正常**
       （通常ビルドの手動 `perf_smoke` ログにはwait witnessがないため、予定より早い起床は `unexplained` のまま。
       test-script診断版の `normal-proven-wait` は自動化計画§5の待機証跡が揃う場合だけ）
     - 上記以外で 100ms を超える → UI スレッド同期 I/O 退行の疑い
       (docs/ui-responsiveness.md §4)
   - 遅いupdate自体はtail=`none`でも検査する。既知startup gapを認める場合も、
     自動化計画§5と同じ証跡・frame 1→2・測定操作前・500ms上限を確認し、時間を別記する。
   - ⚠️ **「16ms 未満が 97% 以上」を全フレームで測らない。** この比率は**正しい就寝を
     ヒッチとして数える**ので、短い / 暇なセッションほど悪く出る。実際 v3.3.1 の計測では、
     健全そのものの 11 秒セッションが 91.4% になり、v3.3.0 の 97.3% (4,708 フレーム) と
     並べると退行に見えた。**セッションの長さと内容が違う比率は比較に使えない。**
   - 比較してよいのは **直前が `request_repaint` の「実際に描いているフレーム」だけに
     絞った比率**。v3.3.1 のキャッシュ済みフォルダで 92.4% / p95 17ms / **最大 25ms**、
     動画サムネの多いフォルダで 75.6% / 最大 47ms (差はサムネイル処理そのもの)。
   - もう 1 つ見る値: `ui.pre_grid_breakdown` の `total_ms`。UI スレッドの各段の合計で、
     健全なら **p95 0.5ms 以下** (メイン PC ではふだん 0.1〜0.2ms、RDP 越しのサブ PC では 0.17〜0.37ms)。ここが膨らんでいれば同期 I/O 退行が濃厚で、
     どの段かも同じイベントの内訳で分かる。
   - **手動fallbackは先に `.\scripts\build-release.ps1` が要る** (`target\release` のcoreを起動する)。
     `build-dev.ps1` だけでは古いreleaseバイナリが動く。エージェントはこの通常profileを起動しない。
   - `scripts/perf_smoke.sh` は同じ内容の bash 版。中身は「FFmpeg DLL を target/release へ
     コピー → perf log を退避 → core を起動 → 終了後に解析」なので、手で分けて実行してもよい。

9.7. **idle health smoke** (毎リリース必須。静止中の高速 repaint / 再投入ループを検出):
   **正規手順は9.6のReleaseChecks suiteの同一run** (2026-11-21 から公開前にサブ PC のキットで流す)。static-foreground／static-background／
   video-pin-background／tray-close-while-loading／tray-close-after-loading／
   multiwindow-image-foreground／multiwindow-list-foregroundの7ケースをすべて確認する。
   複数ウィンドウは画像窓1つを開いたまま画像窓／一覧の前面をそれぞれ照合し、PID・HWND・viewportとreason内訳を残す。
   生成fixture・停止済みseed復元・cached読取・tray格納時の要求寿命・source／Finalized-image-backlog、
   exact PID／foreground／UTC測定境界を証明する。5秒warmup／15秒測定と既存閾値を維持する。
   背面はrunner所有の専用窓へ移行するため利用者が他窓へ切り替える必要はない。
   動画ピンは対象workとcached読取、`idle_upgrade_enqueue` **または** `idle_upgrade_ineligible` の
   評価証跡を求める。ineligibleだけを唯一の成立条件にしない。評価未確認はsuiteではSKIPPED／環境不成立。

   **手動fallback／原因診断** (以下はsuiteの正規コマンドではない。利用者が状態を準備する):
   手動の場合も事前に `build-release.ps1` で通常releaseをbuildする。起動は利用者のみとし、
   通常の実設定を開くことと設定保護のルールを確認する。
   ```powershell
   .\scripts\check-idle-health.ps1 -Scenario static-foreground
   .\scripts\check-idle-health.ps1 -NoLaunch -Scenario static-background
   .\scripts\check-idle-health.ps1 -NoLaunch -Scenario video-pin-background -TargetKey '<動画を代表画像に固定したフォルダのパス>'
   .\scripts\check-idle-health.ps1 -NoLaunch -Scenario tray-residency
   ```
   - 最初のコマンドが `mimageviewer-core.exe --perf-log` を起動する。各シナリオを準備して
     Enter を押す。前面シナリオは warmup 5 秒中にアプリへフォーカスを戻し、測定 15 秒の
     開始表示後は入力しない。背面シナリオは別ウィンドウを前面に保つ。
   - **3 番目は `-TargetKey` が必須** (無いと引数エラーで即停止する)。値は perf log の
     thumbnail key (フォルダタイルは `dir::<path>` 形式) への大文字小文字無視の部分一致。
     **ピン作成直後は成立しない** — 作りたてのサムネイルは `from_cache=false` でアイドル
     高画質化の候補にならないため、アプリ再起動後などキャッシュから読み直される状態で測る。
     該当フォルダを用意できない版では、このシナリオを飛ばした旨と理由をリリース記録に残す
     (アイドル高画質化パスに触れていない版なら妥当な waiver)。
   - CPU one-core ratio、update rate、repaint reason streak、同一 thumbnail work、通常 / perf
     ログ増加量のどれかが上限を超えたら exit 1。失敗を閾値緩和だけで通さず、
     `target/idle-health/*-perf.json` の原因と反復 key を確認する。
   - **4 番目はトレイ常駐が既定 OFF** なので、環境設定 →「タスクトレイ常駐」を ON にしてから
     `[×]` で閉じる。最小化では成立しない (Win32 は最小化したウィンドウも `IsWindowVisible` が
     真を返すため)。cache の無い Folder 代表を多数含む一覧で、**未完了要求が残る読込中**と
     **通常ロード / idle upgrade 完了後**の 2 ケースを両方必須とし、同じ
     `-Scenario tray-residency` を 2 回使う。前者は hide をまたぐ要求、後者は Loaded→Evicted の
     GPU 解放後の再取得を検査する。利用者 cache / 設定を消さず、各ケースに使い捨て fixture・
     隔離データまたは利用者が用意した cache 未作成の対象を使う。2 回目が cache hit のみなら
     source の画像 / 保存完了の二通知を検査したことにはならないので cache 状態を分けて記録する。
   - tray のケース名、対象、cache 状態、close 時の requested / backlog、hide から収束までの
     時系列と各 report をリリース記録に残す。close は測定窓外に置き、直後からの work / backlog
     経過も残す。warmup 5 秒 / 測定 15 秒、開始 / 終了の visible windows=0、PID / session と
     閾値は維持する。正当な初回 load が測定中に残れば準備条件と収束時点を記録し、収束後も
     同じケースで静止窓を測る。重複生成を warmup 延長で隠さない。読込中の時点を合わせにくい
     ことを理由に完了後ケースを無効扱いしない。active media は静止ケースに混ぜない。
   - `input.modifier_probe` のうち `trigger=heartbeat` / `keys=[]` / `wheel=false` が揃う
     受動 snapshot だけは操作件数から除く (focus と修飾キーの値は問わない)。key / wheel / 他の
     input、矛盾 heartbeat、欠損・未知形式は入力として FAIL。総 event 数と repaint / work の
     反復検査には snapshot を残す。
   - 手動scriptの `-Scenario` は上記4値だけを受け付ける。perf logのsession PIDと測定対象PIDが
     違えば失敗し、空の測定窓は同一session・ログ完全性を確認できた場合だけ完全sleepと扱う。
     動画ピンは最新folder-load以降の対象workが必須。`idle_upgrade_enqueue`／`idle_upgrade_ineligible`
     の両方が無い場合、手動analyzerは評価未確認をwarningにするので、cached状態を作り直して再測定する。
     正規suiteはcached読取と評価証跡の不足を環境不成立として止める。詳細はidle正本に従う。
   - ZIP / PDF / スマートフォルダ、AI、動画・音楽の非同期経路を変更した場合は、その処理が
     完了した静止状態も追加測定する。詳細は `docs/idle-health-check.md`。

9.8. **Rust 全体テストゲート**:
   ```powershell
   .\scripts\test-full.ps1
   ```
   - `cargo nextest run --workspace --features pack-build-tools` で、workspace全体のlib・bin・integrationと
     単体テストを持つ補助bin 2本を同じlib buildとして実行する。workspace外のvendor 5 crateも
     従来と同じgraph・featureで無filterのlib testを実行する。
   - nextest対象外のdoctestは `cargo test --workspace --features pack-build-tools --doc --no-fail-fast`
     を別段で必ず実行する。各段失敗で後段を止め、retryは0、既存ignored以外の全件を実行する。
     nextest未導入時は `cargo install cargo-nextest --locked` を案内して非ゼロ終了する。
     共通引数・vendor graphの詳細は [開発ビルドとテスト](development-build-and-test.md#リリースゲート) を参照。
   - `build-dist.ps1` が clean 前に自動実行するため、通常は配布ビルドとは別に実行不要。
   - `build-dist.ps1 -SkipRustTests` は、同一ソースが既にこのゲートを通過し、署名や
     packaging だけを再試行する場合に限る。ソース変更後の初回配布では使わない。
   - **`test-script` feature の lib テストも回す** (上の全体ゲートは既定 feature だけで、この feature の
     テストは入らない。2026-10 に 2 件が気づかれないまま落ちていた、backlog §1.392):
     ```powershell
     .\scripts\test-lib-full.ps1 -Features test-script
     ```
     リリース前は `-ExcludeReleaseOnly` を付けない (重いテストもここで流れる)。
     同じソース・環境で成功済みなら記録を返して再実行しない。失敗したら公開前に直す。
   - エージェントが run-heavy で流すときは、`test-lib-full.ps1`・`test-full.ps1`・`build-dist.ps1` (中で全体テストを流す) のどれも
     `-FullTest` を付ける。run-heavy は呼び出し側が付けたときだけ全件のロックを取る。
     `-Command` の中で `exit` を使わない (run-heavy の終わりの表示が `exit=1` のままになる。プロセスの終了コードは正しい。§1.961 R5)。
     終了コードは最後の native のコマンドの `$LASTEXITCODE` で返し、native のコマンドを複数並べるときは各段で `$LASTEXITCODE` を確かめる。
     `$ErrorActionPreference='Stop'` と native の `2>&1` を組み合わせない。
   - **新しい worktree で配布ビルドするとき**: `test-full.ps1` (build-dist の最初の段) は `target\release` に 6 本の exe を求める。
     `build-release.ps1` の代わりに [開発ビルドとテスト](development-build-and-test.md#リリースゲート) の 6 つの `cargo build --release` を
     run-heavy で 1 つずつ流してよい (launcher・mIV Sound の署名用 staging・VST3 の再ビルドを省ける。依存の crate の release ビルドは
     build-dist でもそのまま使う)。前提: worktree の `vendor/` は [git-workflow.md](git-workflow.md) の決まりどおり実体でそろえてある
     (launcher の build.rs は FFmpeg の DLL・CRT 4 本・承認済みの mIV Sound の原本も、core は VLM worker も、test-full の冒頭は
     VST3 host の CRT も求める)。どれかが失敗したらそこで止め、build.rs が示す復旧手順に従うか `build-release.ps1` を使う。
     6 本は全体テストのコンパイルにだけ使われ、配布物は build-dist の clean の後に作り直される。

### パッチ版で省けるもの (§1.961、2026-12-02)

パッチ版 = 前の版のタグから切ったブランチで、修正だけを入れ、依存を上げない版 (例: v5.10.1)。省いたら、省いたものと理由を
[リリース前確認の記録](release-verification-records.md) に書く。

- **省けるのは、上流に新しい版があるかの問い合わせだけ**: 6.3 (`check-dependency-updates.ps1`) と、7・10・10.1・10.2 の `check`、
  11 の VST3 SDK の版の確認。条件は `git diff --quiet v<前版> <配布ビルドの入力> -- Cargo.lock rust-toolchain.toml .cargo` が成功すること
  (依存を上げないので、上げるかの判断が要らない)。10.3 のライセンス本文確認は省略しない。
- **省けないもの**: 8 (ORT の配置)、9 (Susie ワーカーの再ビルド。build-dist は vendor の worker を作り直さないので、`crates/susie-worker` の
  修正が配布物に入るのはこの手順だけ)、11 の VST3 host が最新のソースでビルド済みであること、7・10・10.1・10.2・10.3 のライセンス・実体・
  同一性の確認、9.5 の bench (今の実施条件のまま。検索の修正は依存を変えずに性能を変え得る)、Phase 0 の承認、Phase 1 の版番号・
  更新履歴・既知の問題・サイトマップ、9.8 の 2 つのテスト、build-dist、署名の確認、Phase 4〜6。
- 12.6 (VirusTotal) は今の決まり (中身が変わったときだけ) のまま。9.6・9.7 (ReleaseChecks) を省けるのは、利用者が決めたときだけ。

### Phase 3: ビルド・配布成果物

v6.6.0 から、Phase 3 の配布ビルドは Phase 2 の 9.6 (ReleaseChecks) より先に流す (9.6 の「順番」)。

10. **配布ビルドは `.\scripts\build-dist.ps1` を使う** (1 コマンドで全体テスト → clean → core → remote → EPUB worker → MCP → editor → browser host → launcher → ISCC → portable)。
    - build-dist.ps1 は Rust 全体テストを通してから
      `cargo clean --release -p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor -p mimageviewer-browser-host -p mimageviewer-launcher`
      (+ `target-portable` の `-p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor -p mimageviewer-browser-host`) してから実コンパイルするので、
      cargo の偽 up-to-date 由来の **stale 配布物を構造的に防ぐ**
      ([docs/release-operations.md](release-operations.md) §2.1 参照)。内部で build-release.ps1 (常駐 mIV を自動停止して
      LNK1104 を回避) と build-portable.ps1 を子 PowerShell で呼び、各 `$LASTEXITCODE` を検査する。
    - VST3 bridge の C++ を変えていなければ `.\scripts\build-dist.ps1 -SkipVst3Bridge` (cmake 再ビルドを省く)。
    - release 出力は `<repo>\target\release` に固定。build-release は追加 Cargo 引数を停止/build 前に allow-list で検査する。
      各 build の Cargo artifact も固定出力と照合し、不一致なら署名/launcher build/内包へ進めない (環境変数/Cargo 設定も対象)。
      インストール先の launcher/MCP は停止せず、出力 exe と image path が一致するものだけを対象にする。
      installer の更新は core 終了後に launcher を退避して置き換え、AI アプリと使用中の launcher を閉じずに成功することを確認する。
      アンインストールは従来どおり MCP marker を確認し、利用中または確認不能なら中止する (§1.789 A-1)。
      単体 exe / portable の手動交換前も AI アプリを終了する。
    - **コード署名は build-dist.ps1 が既定で ON** (Certum Open Source Code Signing 証明書、SimplySign Desktop
      のクラウド鍵)。配布する全 PE に Authenticode 署名 + RFC3161 タイムスタンプを付ける: 単体exe (launcher) /
      core / remote / EPUB worker / MCP / editor / VLM worker / susie32 / vst3-host / pdfium / FFmpeg 6 DLL / EffeTune plugin (`.vst3` PE) / `mImageViewer_setup.exe` / portable の各 loose PE。
      **`include_bytes!` で埋め込む物は「埋め込み前」に署名する**
      (内側 vendor PE → core + remote + EPUB worker + MCP + editor → launcher → setup.exe の順)。
      EffeTune は vendor 原本ではなく target staging の全 PE を署名し、`MIMV_EFFETUNE_DIR` で
      launcher 埋め込み元を切り替える。`.vst3` の拡張子でも PE なら署名対象とする。
      でないと APPDATA へ展開されたコピーが未署名になり、AV 誤検知
      ([docs/release-operations.md](release-operations.md) §7) が
      再発する。`onnxruntime*.dll` は Microsoft 署名済みなので**再署名しない**、`*.onnx` は PE でないので対象外。
      **前提: 署名前に SimplySign Desktop を起動しログインしておく**。clean／build前の `Assert-MivSignReady` は
      証明書確認に加え、実行中のPowerShell host exeの一時コピーへ署名・タイムスタンプ取得・検証を行い、
      鍵が使えない失敗とTSAへ到達できない失敗を区別して停止する。一時コピーは失敗時も削除する。
      通常は数秒だがsigntoolが数分停止する場合もあり、build中のセッション切れまでは防げない
      （[署名の注意点](release-operations.md#4-コード署名-v230-以降全配布-pe)）。
      署名なしで配布物を作るなら `.\scripts\build-dist.ps1 -NoSign`。実装は `scripts\sign-files.ps1`
      (証明書選択は既定 subject `/n "Open Source Developer Taku Sano"`。証明書更新で拇印を固定したいときは
      `$env:MIV_SIGN_SHA1`、TS 変更は `$env:MIV_SIGN_TS`)。ポータブルも host と mIV Sound の全 PE を署名する。承認 manifest・署名だけの変更・配布コピー一致を検査する。
    - **通常の開発反復は `.\scripts\build-dev.ps1`**。通常feature set（portableなし）を
      `dev-runtime` profileで `target\dev-runtime` へ core + remote + EPUB worker + MCP + editor をビルドし、launcherなしで必要な
      FFmpeg DLLだけを変更時に配置する。引数なしの起動は通常版と同じ
      `%APPDATA%\mimageviewer` を使う。launcher／release最適化／埋め込みasset／変更したVST3
      bridgeまで含む実機確認は `.\scripts\build-release.ps1` (incremental・cleanなし、署名は
      既定OFF) を使う。どちらも stale 検出ガードは持たないので
      **配布物の生成には使わない** (必ず build-dist.ps1)。
    - portable core は専用 target dir `target-portable` に分離して焼くので、非portable の
      `target\release\mimageviewer-core.exe` を上書きしない (フレーバー混入防止)。
    - Vector 申請用 zip は build-dist.ps1 では作らない (下記 11 の手順で別途 `Compress-Archive`)。
11. 配布成果物を 4 種類用意する:
    - `mimageviewer.exe` (単体exe版、mikage.to のみ)
    - `mImageViewer_setup.exe` (インストーラ版、mikage.to・窓の杜・Vector 共通)
    - `mImageViewer_installer_v<VERSION>.zip` (Vector 申請用。`mImageViewer_setup.exe` +
      `installer/readme.txt` を同梱。v1.1.0 で `mImageViewer_v<VERSION>.zip` から改名)
    - `mImageViewer_portable_v<VERSION>.zip` (ポータブル版、mikage.to のみ。
      build-dist.ps1 が内部の `.\scripts\build-portable.ps1` 経由で生成。loose 同梱フォルダ全体を含む)

    単体exe (`target\release\mimageviewer.exe`) と `mImageViewer_setup.exe` も build-dist.ps1 が生成する。
    Vector zip は build-dist 後に `Compress-Archive mImageViewer_setup.exe, installer\readme.txt → dist\` で別途作る。
11.5. **ポータブル版 smoke** (v1.1.0+):
    - `dist\mImageViewer_portable_v<VER>\` を **C ドライブ以外の書込可フォルダ** (D:\ / USB 等) へ
      解凍し、`mimageviewer.exe` を起動 → PDF 表示 / 動画再生 / AI アップスケール / Susie の
      いずれかを 1 回ずつ確認。`<exe_dir>\data` が作られ APPDATA が触られないこと、
      インストール版をトレイ常駐させたまま起動しても両方独立に動く (mutex 分離) ことを確認。
      音響調整とユーザー VST、音響調整の保存先 `data/effetune` と旧 APPDATA を取り込まないことも確認する。
      任意のユーザー VST 自身の APPDATA 書き込みは保証の対象外。
      検証チェックリスト全項目は [docs/portable-build-plan.md](portable-build-plan.md) §8。
12. **全 PE / app-local VC runtime gate** — `build-dist.ps1` が installer / portable 完成後に
    `scripts/check-vcrt-pe-dependencies.ps1` を必須実行する。launcher / core / remote / EPUB worker / MCP / editor / installer、
    portable 配下、埋め込み元 PDFium / DirectML ORT / FFmpeg / Susie / VST host / VLM worker / EffeTune plugin PE を filesystem から
    列挙し、artifact 別 machine、direct import closure、全 input SHA-256 を report に残す。
    4 CRT は Microsoft 署名、manifest exact hash、全4本同一版かつ最低 14.44 を必須とし、
    `onnxruntime*.dll` も Microsoft 署名を必須にする。未知の VC runtime import、companion CRT 欠落、
    package copy の hash 不一致は配布停止。TRT pack は setup / build / upload の各入口で同じ gate を通す。
12.5. **コード署名の回帰チェック** — 配布成果物 (単体exe / setup.exe / portable の mimageviewer.exe) に
    `signtool verify /pa /v <exe>` を走らせ、`Open Source Developer Taku Sano` 名義の証明書チェーン
    (Certum Code Signing → Certum Trusted Network CA) と **RFC3161 タイムスタンプ**が付いていることを
    目視確認する。build-dist は署名時に検証も済ませているが、最終成果物で 1 度確認する。未署名・失効なら
    SimplySign Desktop のログイン状態を確認 (証明書は 1 年ごとに更新 → 更新時は `sign-files.ps1` の
    既定 subject が一致するか、または `$env:MIV_SIGN_SHA1` を新拇印に更新)。

12.6. **公開前のポータブル版 VirusTotal 検査 (v5 / mIV Sound F4)** — 最終の署名済み zip に入る
    新しい exe・DLL、少なくとも `mimageviewer-vst3-host.exe` と
    `effetune/mIV Sound.vst3/Contents/x86_64-win/mIV Sound.vst3` (DLL の PE) を確認する。
    **アップロードのたびに、送信するファイルと SHA-256 を示して利用者の明示了承を得る**。
    外部送信を自動実行せず、同じハッシュの既存結果があればまず参照する。
    Google または Microsoft が検出した場合は公開を止め、判定とハッシュを設計／公開担当へ報告する。
    ファイル別 hash・署名状態・検査 URL・確認日時・Google/Microsoft の判定を記録する。
    **検査するのは中身が変わったときだけ** (利用者決定 2026-11-13)。署名を外した本体が前回検査した版と同じなら、
    再署名でタイムスタンプが変わって hash が違っても検査を省き、「中身は前回検査の版と同じ (再署名のみ)」と記録する。
    中身が変わるのは、VST3 host を作り直したとき (C++ ソースや toolchain の変更、`-SkipVst3Bridge` なしの build で別の実体になったとき)、
    mIV Sound の版や bundle が変わったとき。迷ったら検査する。v5.0.0〜v5.2.0 の検査はすべて 0/71 で、
    誤検知の元は署名前の VST3 host だった ([リリース運用メモ](release-operations.md) §7)。

### Phase 4: GitHub Release 公開

13. ローカルで `git tag v<VERSION>` → `git push origin v<VERSION>` (GitHub `main` も同期)
    - タグと `main` を同じ commit に進めるときは、**1 回の push にまとめる** (`git push origin v<VERSION> master:main`)。
      push の前の検査 (`.git/hooks/pre-push`) は push 1 回につき 1 回走るので、分けると同じ中身を 2 回検査する。
    - push は、**push する commit を checkout した作業場所から**流す (配布ビルドの入力の作業場所など)。今の hook は `git push` を
      実行した作業場所を検査する。導入済みの hook ([git-workflow.md](git-workflow.md#formatting)) は、push する commit の木が作業場所の HEAD と
      違えば検査せずに止める (別の作業場所を検査していた v5.10.1 の経路を防ぐ)。
      push 前の検査は fmt と git-lfs だけなので、配布ビルド後に検査を省略する必要はない。
      clippy・警告の増加・portable の確認は、配布ビルドが先に呼ぶ `test-full.ps1` で行う。
14. GitHub Releases UI で新リリースを作成。**body の出所は Phase 0 で確定した版に従う**:
    - **通常 (CHANGELOG.md のセクションが 8KB 以内)**: CHANGELOG.md の該当 `### vX.Y.Z` セクション
      本文をそのままコピペ。
    - **短縮版を作った場合 (CHANGELOG.md のセクションが 8KB 超)**: Phase 0 で作成した
      `docs/release-body-<version>.md` の本文をコピペする (CHANGELOG.md のフル版ではなく
      **こちらを使う**)。短縮版が存在するかは `ls docs/release-body-<version>.md` で確認。
      別セッションで Phase 4 を実施する場合もこのファイルの有無で判断できる。
    - どちらの場合も、この body がアプリ内アップデート通知にそのまま表示される。
      **Phase 3 の配布成果物 4 種類すべて** を Assets として添付する:
      `mimageviewer.exe` (単体exe版) / `mImageViewer_setup.exe` (インストーラ版) /
      `mImageViewer_installer_v<VERSION>.zip` (Vector 申請用 zip) /
      `mImageViewer_portable_v<VERSION>.zip` (ポータブル版)。過去リリース (v1.5.0 等) は
      この 4 点を添付済みなので、`gh release view v<前版> --json assets` で添付漏れがないか
      照合する。
    - 実例: v1.0.0 は短縮版 [docs/archive/release/release-body-v1.0.0.md](archive/release/release-body-v1.0.0.md) を使用。
15. **表示崩れの確認は自動テストが持つ。目視は任意。**
    `changelog_markdown::tests::the_newest_changelog_entry_only_uses_markup_this_renderer_handles`
    が CHANGELOG.md の最新節を読み、更新通知ダイアログの描画器が解釈できない記法
    (リンク・画像・閉じ忘れた `**` など) が混ざっていないかを機械的に見る。
    `scripts/test-full.ps1` の本体 lib テストで毎回走るので、**公開前**に落ちる。
    - 以前はここを「公開後に別マシンで目視」としていたが、目視は体裁しか見られず、
      しかも公開してからでないと試せなかった (2026-08-30 に廃止)。
    - 短縮版を使った場合だけは、目玉の新機能が 8KB で切れていないかを別途見る
      (バイト数は Phase 0 で測っているので、通常は測定で足りる)。
    - 実際の見た目を見たいときは、公開後に**手元の 1 つ前のビルド**を起動すれば出る。
      別マシンは要らない。

### Phase 5: 配布チャネルへの反映・申請 (公開後)

GitHub Release 公開後、各配布チャネルへ反映・申請する。**Vector と MS Store は忘れやすいので、
リリースのたびに必ずこのリストを通し、ユーザーに作業を案内すること。**

16. **mikage.to へ反映** (2026-11-02 から ClaudeCode がスクリプトで行う):
    - 反映するのは `htdocs/mimageviewer/` (サーバの `/home/mikagewww/htdocs/mimageviewer`) とサイト直下の `sitemap.xml`。
      `htdocs/robots.txt` とサイト直下の `index.html` は普段更新しない (差分があればスクリプトが知らせるだけ。上げるときは `-IncludeRootFiles`)。
      ダウンロードの 3 つ (`mImageViewer_setup.exe` / `mimageviewer.exe` / `mImageViewer_portable_v<VER>.zip`) は、
      製品ページのボタンが GitHub の `releases/latest/download/…` を指しているので mikage.to には置かない。
      Store 用の setup.exe は手順 19 の R2。
    - `.\scripts\deploy-site.ps1` (差分の確認だけ) → `.\scripts\deploy-site.ps1 -Apply` (新しい・変わったファイルだけを上げ、
      サーバ側の SHA-256 を照合)。接続は `mikage@mikage.to` (SSH 鍵は利用者が設定済み)、公開フォルダは
      `/home/mikagewww/htdocs`。同じフォルダの他サイトには触れない。サーバにだけあるファイル (古い版の setup.exe・旧マニュアルなど) は消さない。
    - 上げたあと `python scripts\verify-site.py htdocs https://www.mikage.to` で公開 URL を照合する
      (`.htaccess` の 403 だけは想定どおり)。DL 3 点は `curl -sIL https://github.com/MikageSawatari/mimageviewer/releases/latest/download/<名前>` が
      200 でサイズ一致することを見る。
    - 製品ページ (`htdocs/mimageviewer/index.html`) のダウンロード欄・バージョン表記・「最終更新」
      日付を新版に更新。ダウンロード欄に **「Microsoft Store でも入手可能」バッジ** (`.btn-store`、
      リンク先 `https://apps.microsoft.com/detail/xp8jlwdwv5ls01`) が入っていることを確認。
17. **Vector 申請**: `mImageViewer_installer_v<VERSION>.zip` (`mImageViewer_setup.exe` +
    `installer/readme.txt`) を申請。readme の版表記更新を忘れずに (下の「Distribution」節参照)。
18. **窓の杜** (任意): これまで見送り実績が多い。掲載する場合はインストーラ zip を申請
    (過去の申請知見は [docs/release-operations.md](release-operations.md) §8 参照)。
19. **Microsoft Store 更新申請** (区切りの良い版で。毎リリース必須ではない):
    - **前提**: EXE/MSI 掲載は **Store が既存ユーザーを自動更新しない** (自動更新は MSIX のみ)。
      **既存ユーザーは mIV 自身の更新通知で自己更新**するので、Store 更新は「新規 Store インストール
      の初期版を新しく保つ」ためのもの。**毎リリースで出す必要はなく、区切りの良い版で更新すれば十分**。
    - **① 版付きの直リンクにインストーラを配置**: 署名済み `mImageViewer_setup.exe` を Cloudflare R2 の
      版付きパスに**直リンク**で置く (2026-11-01 から。AWS の転送料削減のため。Microsoft の検査用アクセスだけで月 100GB 超になる)。
      `.\scripts\upload-store-installer.ps1 -Version <VER>` が、上書きの拒否 → アップロード → 公開 URL の
      200・リダイレクトなし・サイズ → 配信された中身の sha256 の照合までを行う。URL は
      `https://dl.mikage.jp/mimageviewer/v<VER>/mImageViewer_setup.exe`。前提は AWS CLI のプロファイル `r2-mikage`
      (バケット `mikage-dl`、エンドポイント `https://eaf4c251474bb38fb026540b177c78d6.r2.cloudflarestorage.com`、
      region `auto`、`request_checksum_calculation` / `response_checksum_validation` = `when_required`。キーは利用者が入力)。
      v4.10.2 までの申請は `https://mikage.to/mimageviewer/download/v<VER>/mImageViewer_setup.exe` を使っていた。
      Store の登録が R2 の URL に切り替わって公開が終わるまで、mikage.to 側の古いファイルは消さない。
      - ⚠ **GitHub Release の URL は使えない** (実体 CDN へ 302 リダイレクトし、Store に
        「リダイレクトのないダウンロード URL を指定して」と却下される)。
      - ⚠ **非バージョン名の setup.exe (上書き運用) も使わない** (Store は提出後のバイナリ変更を
        許さないので、版でパスを分ける)。**提出後はそのファイルを消さない・上書きしない**
        (Store が再DLして再検証する)。
      - リダイレクト無しを確認: `curl -sI <URL>` が `200 OK` (301/302 が出ないこと)、
        `Content-Length` が署名済み setup.exe と一致すること。
    - **①.5 申請前にクリーンな Windows で起動を確かめる**: 署名済み setup.exe を Windows Sandbox (VC++ ランタイム無し) に
      同じサイレント引数で入れ、初回・2 回目の起動で窓が出て応答し続けることを見る (v3.6.0 / v4.1.0 は「起動中のまま」で却下された。
      サブ PC の手順は `C:\miv-sandbox\`、経緯はバックログ §1.241)。Sandbox では WebView2 が動かないので、音響調整と EPUB 変換の失敗は対象外
      ([EffeTune 計画 §10](effetune-integration-plan.md#10-決定済みの配布方針と残る対象外事項))。
      **確認が終わったら Sandbox を必ず閉じる** (`vmmemWindowsSandbox` が残っていないことを確かめる)。サブ PC の夜間試験は
      既存の Sandbox があると `sandbox-busy` で何もせずに終わる (v5.9.0 の確認で開いたままになり、2026-11-29 の回が走らなかった)。
      Sandbox の窓はサブ PC の Claude の画面操作では押せないので、閉じられないときは利用者に頼む。
    - **認定の注意事項**: EXE/MSI アプリは「プロパティ」ページの「認定の注意事項」(2,000 字) に書く (MSIX の「提出オプション」ではない)。文は [store-certification-notes.md](store-certification-notes.md) をそのまま貼る (版番号を書かない形)。
    - **② Partner Center で更新**: [partner.microsoft.com](https://partner.microsoft.com/) →
      mImageViewer → 「アプリを更新」→ **パッケージ**のパッケージ URL を新 URL に差し替え →
      **各ページで必ず「下書きの保存」** (保存せず「次へ」だと入力が消える) → 「すべて保存」→
      **Package validation を「実行」** (署名・サイレントインストール・リダイレクトを検証、~30分〜数時間) →
      合格を確認 → **送信**。
    - **③ 認定待ち**: 新規提出と同様 **約1〜3営業日**。合格でメール通知。年齢区分アンケートの回答が
      変わらなければ **IARC レーティングはそのまま引き継がれる** (mIV はローカルビューアなので通常不変)。
    - **確定値の控え** (変更なければ毎回同じ): Architecture=**x64** / Language=**ja** /
      App type=**EXE** / Installer parameters=**`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`** (2026-11-01 に `/SP-` を追加。同じファイルを R2 の URL へ移しただけでは Partner Center が「変更なし」として検証を再実行できないため、動きの変わらない引数を足して検証をやり直した) /
      Installation successful=**0** / プライバシーURL=`https://mikage.to/mimageviewer/privacy.html`。
      Microsoft Store ID=**`XP8JLWDWV5LS01`**、公開ページ=`https://apps.microsoft.com/detail/xp8jlwdwv5ls01`。
      コード署名は build-dist.ps1 が実施済み (Phase 3 / 「code signing」)。詳細な経緯・ハマりどころは
      [docs/release-operations.md](release-operations.md) §8 参照。

19.5. **X の告知案を出す** (毎リリース。投稿は利用者が行う):
    - 既定は 2 件のスレッド (2026-11-13 利用者決定)。各投稿の全文を別々のコードブロックで出す。
      - 1 件目: `mImageViewer vX.Y.Z を公開しました。` + 目玉 4 項目前後の箇条書き (・) + 空行 + `https://mikage.to/mimageviewer/` + 空行 + `#mImageViewer`
      - 2 件目 (1 件目への返信): 「ほかにも、〜、〜、などを入れています。」と残りの主な変更を 1 段落にまとめ + 空行 + `更新履歴: https://mikage.to/mimageviewer/manual/changelog.html`
    - **ハッシュタグ `#mImageViewer` を 1 件目に 1 つ付ける** (2026-12-09〜。バージョン情報の画面と製品ページで、感想や使い方の投稿を
      `#mImageViewer` に集めるお願いを始めたのに合わせた)。2 件目 (返信) には付けない。`#mIV` は別の話題と混ざるので使わない。
    - 文字数の上限は気にしない (アカウントがプレミアム、2026-11-17 利用者)。読みやすさで長さを決める。
    - 内部実装語を出さない。比較・対決調の書き方をしない。目玉機能には利用の場面を 2〜3 個添える。

#### 高画質モードの追加モデルの公開（初回・モデル更新時）

本体と独立した Release。タグ案は `hq-model-v1`、prerelease とし **latest にしない**。
版ごとの作業ではない。公開は統括と利用者が行い、この実装の作業では外部取得・公開を行わない。
§1.1072 の追加の公式モデルを最初の組に含める出荷条件を、登録表計画 §7.3 と突き合わせる。

1. [来歴の調査](hq-model-provenance.md) と [作成手順](../tools/hq_model/README.md) を読み、
   未確認の来歴・特に DeJPG の変更の有無と、提供された Real-ESRGAN の LICENSE 原文を確認する。
   既定の原文は `tools/hq_model/realesrgan-LICENSE.txt` (1,519 bytes、SHA-256 は builder の固定値)。著作権表示は Copyright (c) 2021, Xintao Wang。
2. `vendor/models` の固定原本と既定の LICENSE 全文から、空の出力先へ作る。原文も大きさと SHA-256 を照合する。
   ```powershell
   python tools/hq_model/build_hq_addon.py --output target/hq-addon
   python -m unittest discover -s tools/hq_model -p "test_*.py"
   python tools/hq_model/build_hq_addon.py --verify-assets target/hq-addon
   ```
   ONNX の変換・最適化・量子化は行わない。登録表の名前・大きさ・SHA-256 と一致しなければ作成は失敗する。
3. 現在の資産は 5 本の ONNX (`realesrgan_x4plus.onnx`、`realesrgan_x4plus_anime_6b.onnx`、`2xNomosUni_esrgan_multijpg_fp32_opset17.onnx`、
   `4x_NMKD-Siax_200k.onnx`、`dejpg_realplksr_otf.onnx`) と `hq-model-index.json`・`LICENSE`・`NOTICE` の 8 件 (2026-12-16 時点。§1.1072 で 2xNomosUni を足した)。
   LICENSE に BSD-3-Clause の著作権表示と全文が含まれること、NOTICE の作者・入手元・改名・
   ONNX 変換の説明と過去の変換の未確認範囲を確認する。追加モデルを足したら件数・資産も照合する。
4. 公開担当が利用者の了承を得て、上記 prerelease に資産すべてを添付する。
   取得先の正本は `src/addon.rs::AddonKind::HqModels` の `default_base_url()` / `index_name()`。
   公開後に別の空のフォルダへ全資産を取得し、同じ `--verify-assets` と index 自身の SHA-256・サイズを照合する。
5. 公開済みタグと資産を上書き・削除しない。変更が必要なら新しいタグで別 Release を作る。
   コードの表・取得先・LICENSE / NOTICE・公開文書の変更は開発へ戻す。
   旧 4 本だけの検証記録の期待値 ID は、取得物への行追加だけでは変えない。

#### 3D 写真の追加モデルの公開（初回・モデル更新時）

`depth-model-v1` は、AI 説明文の `vlm-model-v1` と同じく本体と独立した GitHub Release。
**版ごとの作業ではない。一度公開したモデルは残し、本体のリリースごとには作り直さない。**
3D 写真を含む本体の初回公開までに、以下の資産を取得できる状態にしておく。
この手順はモデルの作成・公開だけで、本体のビルドやアプリ起動は行わない。

1. [モデル作成手順](../tools/depth_model/README.md)の固定環境を用意し、
   SpatialHub の元の `da3mono_large.onnx` と外部 tensor ファイルをローカルに揃える。
   元モデルのカードは [depth-anything/DA3MONO-LARGE](https://huggingface.co/depth-anything/DA3MONO-LARGE)。
   元のモデル名・配布元・Apache-2.0 と変更内容は builder の `NOTICE` を正本にする。
2. repository root で次を実行する（Python 環境の準備は上記 README 参照）。
   ```powershell
   & .\target\depth-spike\venv\Scripts\python.exe tools/depth_model/build_depth_addon.py --input target/depth-spike/models/da3monol/da3mono_large.onnx --output target/depth-addon
   ```
   fp16 化・入力形の固定後のモデルと `depth-model-index.json`、`LICENSE`、`NOTICE` が生成される。
   元の fp32 モデルや検証用 oracle はアップロードしない。
3. 上記と同じPython環境で `python -m unittest discover -s tools/depth_model -p test_build_depth_addon.py` を通し、生成した index の
   各ファイルの bytes / SHA-256 が配布する実体と一致すること、LICENSE の全文と NOTICE の
   fp16 化・1 view / 504 × 504 固定・再学習なしの記載を確認する。
4. 公開担当が mImageViewer リポジトリの GitHub Release をタグ **`depth-model-v1`** で作り、次の **4 ファイル**を assets に添付する。
   `da3mono_large_fp16_504.onnx` / `depth-model-index.json` / `LICENSE` / `NOTICE`。
   **モデル用 Release を latest にしない**（本体の更新確認とダウンロード先を変えない）。
   公開後、`https://github.com/MikageSawatari/mimageviewer/releases/download/depth-model-v1/` の
   各ファイルが取得でき、取得したファイルの bytes / SHA-256 が index と一致することを照合する。
   取得元の正本は `src/addon.rs::AddonKind::Depth` の `default_base_url()` / `index_name()`。
5. モデル・変換条件・index を差し替えるときは **新しいタグ**（例: `depth-model-v2`）で別 Release を作る。
   公開済みタグ・assets を上書き・削除しない。旧本体の取得先として残す。
   新タグへの本体の取得先変更は開発側へ戻し、モデル ID・検証・LICENSE / NOTICE・公開文書との整合を確認してから本体を公開する。

#### 白黒漫画モデルの公開（初回・モデル更新時）

`mangajanai-model-v1` は本体と独立したGitHub Release。prereleaseとし、**latestにしない**。

- **公開済み (2026-11-29、利用者の了承を得て統括が実施)**: https://github.com/MikageSawatari/mimageviewer/releases/tag/mangajanai-model-v1 (18 資産。公開後に空の場所へ取り直し、`--verify-assets` と全ファイルの sha256 の一致を確認。latest は v5.9.0 のまま)。
版ごとの作業ではない。一度公開したモデルを残し、本体リリースごとに作り直さない。
公開は利用者の了承を得て公開担当が行う。この手順で製品バイナリは起動しない。

1. [資産作成の手順](../tools/mangajanai_model/README.md)に従い、作者の固定アーカイブと現在・タグ時点の2つのLICENSEを用意する。
   作者・入手元・sha256・ライセンスの来歴は [設計 §2.5・§4.3](mangajanai-925-plan.md) とbuilderの固定値を正本にする。
2. 空の出力先へ `python tools/mangajanai_model/build_mangajanai_addon.py --archive <元7z> --license <現在のLICENSE> --tag-license <タグ時点のLICENSE> --output target/mangajanai-addon` を実行する。
   14個のONNX・`mangajanai-model-index.json`・`LICENSE`・`LICENSE-1.0.0`・`NOTICE` の18資産を揃える。
   本体・ポータブルzip・Store配布物・TensorRTパックに含めない。
3. `python -m unittest discover -s tools/mangajanai_model -p test_build_mangajanai_addon.py` と
   `python tools/mangajanai_model/build_mangajanai_addon.py --verify-assets target/mangajanai-addon` を通す。
   元のONNXを変更していないこと、全ファイルのbytes/sha256、両LICENSEの全文、NOTICEの作者・来歴・入手元・変更なしの記載を確認する。
4. 公開担当がタグ `mangajanai-model-v1` のprereleaseを作り、18資産すべてを添付する。
   公開後、`releases/download/mangajanai-model-v1/` から別の空の場所へ取得し、indexを検証して各ファイルのbytes/sha256を照合する。
   取得先の正本は `src/addon.rs::AddonKind::MangaJaNai` の `default_base_url()` / `index_name()`。
5. 公開済みのタグ・資産は上書き・削除しない。変更が必要なら新しいタグで別Releaseを作り、
   本体の取得先・固定構成・クレジット・公開文書の変更を開発側へ戻す。

#### 標準モデルの TensorRT パック更新 (§1.1122)

- [ ] DLL の互換版は3のまま、`engine_set: 2` の標準7種・13ファイルを収録する。
  公開済み5種、DLL17本、ORTライセンスのバイト列を変えない。
- [ ] `NOTICE-models.txt` / `LICENSE-models.txt` を含む4文書、manifestと合わせて23資産。
  新規取得 約2.36 GB、更新 最大約151 MBの表示と配布物の実測を照合する。
  aboutと製品ページの帰属・変換の説明も照合する。
- [ ] 隔離した新規取得・旧5種からの更新・ファイル不足の修復・キャンセル・ゼロ取得と、
  環境設定の未保存編集を保つことを確認する。実機は承認済みの別セッションで行う。
- [ ] r2の作成・公開の具体手順は [配布手順 §4〜7](tensorrt-pack-distribution.md) に段3で記入する。
  公開担当が利用者の了承後に `trt-pack-v3-r2` をprerelease / latest=falseで公開する。
  旧 `trt-pack-v3` は変更せず、公開後は別の空の場所へmanifestとzipを取り直して照合する。
- [ ] `scripts/trim_dlls_v2.sh` のモデル一覧は旧6種のまま。今回はDLLを変えないので再trimしない。
  次にDLLを更新するときは標準7種で改めて確認する。

#### 白黒漫画モデルの TensorRT エンジンの公開（初回・エンジン更新時）

`mangajanai-trt-v1` は `mangajanai-model-v1` と別の GitHub Release。**prerelease とし、latest にしない**。
本体の版ごとには作り直さず、公開済みのモデル用 Release も変更しない。
Release の作成・公開は利用者の了承を得て公開担当 (ClaudeCode Opus) が行う。
この段の道具実装ではネットワーク送信・Release 作成・製品バイナリの起動を行わない。

1. [設計 §7.2・§7.3](mangajanai-trt-948-plan.md#7-段の分け方と計測) の関門と未確認項目を公開担当が確認する。
   出力の見え方の利用者確認、Ampere 実機、取得から表示までの確認を残したまま公開済みと扱わない。
2. [資産作成の手順](../tools/mangajanai_model/README.md#tensorrt-エンジンの配布資産) に従う。
   repository 外の隔離した `-TargetDir` / `-CacheDir` で setup し、開発専用の `build_mangajanai_trt` で全 14 種を作る。
   計測には別キャッシュを使い、配布候補を変更しない。builder resource DLL・取得キャッシュ・作業物・summary・ログを repository や配布物に含めない。
3. `python tools/mangajanai_model/build_mangajanai_trt_addon.py --engines <エンジン出力先> --license <現在のLICENSE> --tag-license <1.0.0のLICENSE> --output <新規または空の資産出力先>` を実行する。
   `--engines` 内の `build-summary.json` を照合し、14 engine / 14 profile / `LICENSE` / `LICENSE-1.0.0` / `NOTICE` /
   `mangajanai-trt-index.json` の **32 資産**を揃える (index 内は 31 ファイル)。ONNX・DLL・summary は添付しない。
   `python -I -m unittest discover -s .\tools\mangajanai_model -p test_build_mangajanai_trt_addon.py` と
   `python tools/mangajanai_model/build_mangajanai_trt_addon.py --verify-assets <資産出力先>` を通す。
   元 ONNX の固定値、engine/profile の固定対応表と bytes/sha256、pack v3 の版・FP16・各モデル行のタイル (2 倍 512 / 4 倍 256)・AMPERE_PLUS・opt level 3、
   両 LICENSE の全文と NOTICE の来歴・変換内容・元 ONNX の sha256 を確認する。
   summary 全体の `tile` は使わない。2 倍 512 で再生成した 7 エンジンの名前・profile・bytes/sha256 の設計担当による確認を終えてから次へ進む。
   NVIDIA については生成・実行に必要なパックの事実だけを書き、追加制限・`NOTICE-NVIDIA.txt` を含めない ([設計 §6](mangajanai-trt-948-plan.md#6-ライセンスと表示))。
4. **公開前に local HTTP から取得して表示する確認を行う**。下記の手順を使い、取得完了後の次の要求から再起動なしで TensorRT の対象になり、worker の準備後に使われることと、
   worker ログの使用 EP・engine/profile の前後の一覧と sha256、2 倍・4 倍の表示を確認する。
   この実行は対話確認のため、具体シナリオ・所要時間・入力使用・使い捨てデータの範囲を提示し、利用者の明示承認後に別途行う。
5. 公開担当が利用者の了承後にタグ `mangajanai-trt-v1` の prerelease を作り、検証した **32 資産すべて**を添付する。
   本体・ポータブル zip・Store 配布物・TensorRT 高速化パックへエンジンを混ぜない。
   取得先の正本は `src/addon.rs::AddonKind::MangaJaNaiTrt` の `default_base_url()` / `index_name()`。
6. 公開後、上記の URL 正本から全 32 資産を**別の空のディレクトリ**に取り直し、
   `python tools/mangajanai_model/build_mangajanai_trt_addon.py --verify-assets <再取得先>` を通す。
   index の bytes/sha256 と各資産を照合し、**index を含む全資産の sha256**を手元の公開元とも比較する。
   Release が prerelease で latest が本体のままであることも確認し、観測者と結果を記録する。
7. **公開済みタグ・資産は immutable とし、上書き・削除しない**。変更が要る場合は新しいタグで別 Release を作る。
   TensorRT パックの版を上げるときも作り直し、`model_id`・アプリの URL・固定対応表・信頼の起点 (index の bytes/sha256)・文書を開発側で揃えてから公開する。

公開前の local HTTP 手順 (ここでは手順を示すだけで、サーバーや製品は起動しない):

- 配信専用の空の親フォルダに、検証済みのモデル資産を `mangajanai-model`、エンジン資産を `mangajanai-trt` として配置する。
  builder resource、個人データ、作業ログを配信先に置かない。別の PowerShell で loopback だけに HTTP サーバーを立てる。

  ```powershell
  python -I -m http.server 8765 --bind 127.0.0.1 --directory '<配信専用の親フォルダ>'
  ```

- `debug_assertions` と portable を有効にした専用の試験ビルドを準備する。この手順はビルドだけで、製品を起動しない。

  ```powershell
  .\scripts\prepare-portable-smoke.ps1 -DebugAssertions
  ```

  出力は `target\portable-smoke-debug-assertions\mimageviewer.exe`、データは同じフォルダの `data`。
  この local HTTP 試験の別出力先は §1.948 の設計担当の指示 (2026-12-01、段 3 の独立レビューの P3 への対応)。通常の `portable-smoke` だけに限定する一般手順に対し、
  本手順で準備した専用の使い捨て portable に限る例外であり、対話確認の明示承認と実データ保護の要件は変えない。
  通常の `target\portable-smoke` とビルドキャッシュ・梱包先も分かれる。自動操作用の `test-script` も有効にする承認済みの試験では `-TestScript -DebugAssertions` とし、
  `target\portable-smoke-test-script-debug-assertions` を使う。`-FromKit` との併用は不可。
  `-SkipBuild` で再利用する場合も、この専用ビルドの manifest の source・features・profile・hash が一致することをスクリプトが検証する。
- 以下の起動は利用者の明示承認を得た対話確認の範囲内でのみ行う。インストール済み・トレイ常駐の mIV を閉じ、
  `src/addon.rs` の実際の上書き変数を起動元 PowerShell に設定する。起動した子プロセスへの継承後、`finally` で元の値に戻す。

  ```powershell
  $mangaModelUrlBefore = [Environment]::GetEnvironmentVariable('MIV_MANGAJANAI_MODEL_BASE_URL', 'Process')
  $mangaTrtUrlBefore = [Environment]::GetEnvironmentVariable('MIV_MANGAJANAI_TRT_MODEL_BASE_URL', 'Process')
  try {
      $env:MIV_MANGAJANAI_MODEL_BASE_URL = 'http://127.0.0.1:8765/mangajanai-model'
      $env:MIV_MANGAJANAI_TRT_MODEL_BASE_URL = 'http://127.0.0.1:8765/mangajanai-trt'
      Start-Process -FilePath .\target\portable-smoke-debug-assertions\mimageviewer.exe -ArgumentList '--perf-log'
  } finally {
      [Environment]::SetEnvironmentVariable('MIV_MANGAJANAI_MODEL_BASE_URL', $mangaModelUrlBefore, 'Process')
      [Environment]::SetEnvironmentVariable('MIV_MANGAJANAI_TRT_MODEL_BASE_URL', $mangaTrtUrlBefore, 'Process')
  }
  ```

  この 2 変数は **`debug_assertions` が有効なビルドだけ**が読む。通常の release / dev-runtime では無視される。
  本物の `%APPDATA%\mimageviewer` や利用者の設定・モデルをコピーして使わず、試験用の `data` だけで高速化パック v3 とモデルを追加し、
  その後に高速化用エンジンを取得する。HTTP アクセスログで `/mangajanai-model/mangajanai-model-index.json` と
  `/mangajanai-trt/mangajanai-trt-index.json` および各資産の GET が成功していることを確かめる。
- TensorRT パック v3 が有効な対応 GPU 上で、取得前の DirectML と取得完了後の TensorRT、2 倍・4 倍の出力を確認する。
  worker が未起動・起動中の要求も準備を待って TensorRT になり、起動失敗時だけ DirectML になることをログで区別する (§1.950)。
  待機中の要求を取り消せること、起動失敗時には待ち時間と理由がログに残ることも確認する。
  キャッシュ済みの表示だけで判定せず、新しい要求とログを使う。結果には実行者・GPU・ビルド条件・使用データフォルダを記録する。
  アプリ終了後、使い捨てフォルダのログを確認する (上書き URL の根拠は上の HTTP アクセスログ、使用経路の根拠は worker / perf ログを使う)。

  ```powershell
  Get-Content -LiteralPath .\target\portable-smoke-debug-assertions\data\logs\v2\mimageviewer.log -Encoding UTF8 -Tail 200
  Get-Content -LiteralPath .\target\portable-smoke-debug-assertions\data\logs\v2\trt-worker.log -Encoding UTF8 -Tail 200
  Select-String -LiteralPath .\target\portable-smoke-debug-assertions\data\logs\v2\perf_events.jsonl -Encoding UTF8 -Pattern '"route":"trt"|trt_fallback_dml'
  ```

  使用 EP・失敗の有無は worker ログと [設計 §7.3](mangajanai-trt-948-plan.md) の bench 証拠を突き合わせ、ログが無いことだけで成功としない。
  終了後はアプリを閉じ、HTTP サーバーを実行した PowerShell で `Ctrl+C` を押してサーバーを止め、両 PowerShell を閉じる。
  試験ログを確認結果とともに保存する。試験フォルダの削除は必須ではなく、本物の設定や別の portable へ削除コマンドを流用しない。

#### 文字起こしの追加モデルの公開（初回・モデル更新時）

`asr-model-v1` も `vlm-model-v1`・`depth-model-v1` と同じく本体と独立した GitHub Release (prerelease、latest にしない)。
**版ごとの作業ではない。一度公開したモデルは残し、本体のリリースごとには作り直さない。**

- **公開済み (2026-11-14、利用者の了承を得て統括が実施)**: https://github.com/MikageSawatari/mimageviewer/releases/tag/asr-model-v1
  (target `230228e25`)。資産 4 点 `ggml-large-v3-turbo-q5_0.bin` (574,041,195 bytes、SHA-256 `394221709cd5…ffa7e2`) /
  `asr-model-index.json` / `LICENSE` / `NOTICE`。GitHub 側の digest が手元 (`G:\home\asr-model-prep\release\asr-model-v1\`) と一致し、
  `releases/download/asr-model-v1/` から取得できることを確認済み。
- 作り方の正本は `scripts/asr-model/prepare_model_release.py` の冒頭 (公式 `large-v3-turbo.pt` → `convert-pt-to-ggml.py` →
  `whisper-quantize q5_0`、結果は評価で使ったファイルとバイト一致)。NOTICE は `scripts/asr-model/model-NOTICE.txt`。
  同 script が index を書き、空の出力フォルダに添付する 4 ファイルを揃える。
- 取得元の正本は `src/addon.rs` の ASR の `default_base_url()` / `index_name()`。
- モデル・変換条件・index を差し替えるときは **新しいタグ** (例: `asr-model-v2`) で別 Release を作り、公開済みのタグ・assets は上書き・削除しない。

#### パート別の音量の追加モデルの公開（初回・モデル更新時）

`stem-vocal-model-v1` (歌だけ) と `stem-four-model-v1` (4 パート) は、本体と独立した 2 つの GitHub Release。prerelease とし、**latest にしない**。
版ごとの作業ではない。手順は [tools/stem_model/README.md](../tools/stem_model/README.md)。

- **歌だけは公開済み (2026-12-31、利用者の了承「公開してよい」を得て統括が実施)**: https://github.com/MikageSawatari/mimageviewer/releases/tag/stem-vocal-model-v1
  (target `419c91c12`)。資産 4 点: `mel_band_roformer_vocals_fp16.onnx` (459,887,393 bytes、SHA-256 `c765251826d2…2da6bf56`) /
  `LICENSE` (1,213 bytes) / `NOTICE` (1,386 bytes) / `stem-vocal-model-index.json` (724 bytes)。GitHub 側の digest が手元と一致し、
  公開した場所から 4 点を取り直して `--verify-assets` が通ったことを統括が確認済み (12-31 10:34)。
  重みの許諾の根拠が、配布元のページの「license: mit」の 1 行だけであることは、了承の前に統括が利用者へ伝えた。
- **4 パートも公開済み (2027-01-01、利用者の了承「公開してよい」を得て統括が実施)**: https://github.com/MikageSawatari/mimageviewer/releases/tag/stem-four-model-v1
  (target `13876fd37`)。資産 5 点: `stem_fission_v1_small_fp16.onnx` (909,972,511 bytes、SHA-256 `4f1baa6320dd…2d82265a`) /
  `LICENSE` (1,109 bytes) / `LICENSE_PupuM2D` (1,098 bytes) / `NOTICE` (1,645 bytes) / `stem-four-model-index.json` (938 bytes)。
  GitHub 側の大きさと digest が手元の 5 点と一致することを、統括と担当がそれぞれ見た。
- 公開済みのタグ・資産は上書きも削除もしない。直す時は新しいタグ (`…-v2`) にし、`src/stem_addon.rs`・`src/addon.rs` の固定値も合わせる。

本体に「パート別の音量」を入れて出す前に、選べる分け方のモデルを取得できる状態にしておく。

#### AI タグ付けの追加モデルの公開（初回・モデル更新時）

`tagger-model-v1` も `vlm-model-v1`・`depth-model-v1` と同じく本体と独立した GitHub Release (prerelease、latest にしない)。
**版ごとの作業ではない。一度公開したモデルは残し、本体のリリースごとには作り直さない。**

- **公開済み (2026-12-02、利用者の了承を得て統括が実施)**: https://github.com/MikageSawatari/mimageviewer/releases/tag/tagger-model-v1
  (target `079658a16`)。資産 5 点: `haruka-tagger.onnx` (822,251,226 bytes、SHA-256 `b28b2297e3b1…74d2f5`) /
  `haruka-tagger_metadata.json` (12,733,242 bytes、SHA-256 `2cf9d93efb84…b3fe`) / `LICENSE` (Apache License 2.0、11,051 bytes) /
  `NOTICE` (1,573 bytes、SHA-256 `f89235ae453f…49abc`) / `tagger-model-index.json` (987 bytes)。GitHub 側の digest が手元
  (`G:\home\mimageviewer-autotag-assets\release\tagger-model-v1\`) と一致し、`releases/download/tagger-model-v1/` から
  モデルと index を取得できること (200・大きさの一致) を統括が確認済み。
- モデルは元のファイルを改変せずに配る (変換・再学習なし)。作り方の正本は `scripts/tagger-model/prepare_model_release.py` の冒頭
  (元のリポジトリの固定 revision のファイル 2 つ + Apache 2.0 の全文 + `scripts/tagger-model/model-NOTICE.txt`)。
  同 script が `src/tagger_addon.rs` に固定した大きさ・SHA-256 と照合し、index を書き、空の出力フォルダに添付する 5 ファイルを揃える。
- 取得元の正本は `src/addon.rs` の Tagger の `default_base_url()` / `index_name()`。
- モデル・index を差し替えるときは **新しいタグ** (例: `tagger-model-v2`) で別 Release を作り、公開済みのタグ・assets は上書き・削除しない。
  本体の固定値 (`src/tagger_addon.rs`)・クレジット・公開文書の変更を開発側へ戻す。

### Phase 6: 公開後の後始末 (毎リリース、2026-10-07 利用者指示)

GitHub Release の公開と Phase 5 の案内が済んだら、同じ作業の中で次を片付ける。放置するとビルドキャッシュは
数百 GB に膨らみ (2026-10-07 時点で本体 `target` 523 GB、worktree 12 個で計約 785 GB)、バックログは出荷済み項目で読みにくくなる。

20. **ビルドキャッシュの整理** (作り直せるので確認不要):
    - 本体 worktree の `target/*/incremental` (`debug` / `dev-runtime` / `release` / `dev-runtime-staging/*`) を削除する。
      配布物 (`target/release/mimageviewer*.exe`、`installer/Output/`、`dist/`) は Phase 4 の添付と Store 申請が済むまで消さない。
    - 古い番号のフォルダ (`target/debug/build/<パッケージ>/<16 桁の番号>/`) が溜まるので、`target/debug` は丸ごと消す (`cargo clean --profile dev`、2026-12-14 利用者指示)。Cargo 1.100 から依存クレートの rlib とテスト用の実行ファイル (本体は exe 約 0.9 GB + pdb 約 1.4 GB) がここに置かれ、依存物や機能の指定が変わるたびに新しい番号で増える。Cargo は古い番号を消さないので、2026-12-14 には 660 個・約 228 GB 溜まっていた。**日付で選んで消さない**: 使い続けている依存の出力も、作り直されない限り古い日付のまま残る。2026-12-14 に「3 日以上前」で消したら、実行中の lib 全件のリンクが rlib を見失って止まった (次のビルドで作り直されて戻る)。消した後の最初のテストは依存から作り直すので時間がかかる。`target/dev-runtime` も同じく丸ごと消してよい (利用者に渡す確認用 exe も消えるので、利用者の確認が済んでから)。
    - 撤去しない worktree も、しばらく使わないなら `target/` を削除してよい (次回ビルドが遅くなるだけ)。
    - 削除前後のサイズを報告する。
21. **完了した worktree の撤去** (元に戻せないので、候補一覧を利用者に見せて了承を得てから):
    - `git worktree list` の各 worktree について、HEAD が master に取り込み済みか (`git merge-base --is-ancestor`)、
      未コミット変更が無いかを確認して候補を出す。保留中の作業 (backlog-on-hold の検証ラボ等) と未統合ブランチは残す。
    - 撤去は必ず `scripts/safe-worktree-remove.ps1` 経由 ([git-workflow.md](git-workflow.md) の「worktree + Windows junction の地雷」節)。
    - **`Filename too long` で git が途中まで消して止まることがある** (2026-10-07、EffeTune bundle などの深いパス)。
      その場合 worktree の登録は外れ、フォルダの中身が一部残る。reparse point が無いことを
      `Get-ChildItem -Recurse -Attributes ReparsePoint` で確かめてから、`cmd /c rmdir /s /q "\\?\<フォルダ>"` で残りを消し、
      `git worktree prune` と `git branch -d` を行う。先に `target*` を同じ方法で消しておくと失敗しにくい。
      取り込み済みのブランチは `git branch -d` で消す。`.claude/worktrees/` 配下は Claude アプリが作ったものなので、
      アプリ側の片付け (`clean_up_worktrees`) を優先する。
22. **バックログの整理**: 今回出荷した項目を `docs/next-release-backlog.md` から削除し (経緯は git 履歴と
    CHANGELOG に残る)、出荷しなかった残件・見送りは見出しの状態を更新する。報告者に返信済みかどうかの記録は残す。
    削除した項目の一覧をコミットメッセージに書く。
23. **メモの更新**: `project_next_version_plan.md` 等の進行メモを「公開済み」に更新し、次の版の予定を書く。
