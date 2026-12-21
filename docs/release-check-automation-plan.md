# リリース前 idle health / perf smoke 自動化計画

**現行状態（2026-11-21）: 毎リリースのReleaseChecks suiteを、次回から公開前にサブPCのキットで実行する。**
ソース・git・cargoの無いサブPC向けの作成・事前確認・結果受け取りは [§11](#relcheck-subpc-kit)。
以下のrepository経路も維持する。2026-10-11には利用者がsuiteを毎リリースの正規手順として採用した。
`45a2be935` の了承済み確認runはPASS_WITH_WARNINGS／exit 0（PASS 7、警告付きPASS 2）。
採用証跡・foreground再試行と残す手動範囲は [§10](#10-phase-4-確認と正規手順の採用2026-10-11) に記録する。
以下の設計・blocker修正時の「未実行／利用者待ち」は各時点の履歴であり、現在の採用状態ではない。

2026-10-09、line F の Step 1（設計案、未実装・未実行）。`next-qa` / `840c309ec` の
文書・ソースを参照した。backlog [§1.361 / §1.197](next-release-backlog.md) を、この検証範囲について
一つの手順へまとめる。§1.197 全体の複数窓・native 入力自動化を完成扱いにはしない。
`f9d095bec` の独立レビュー REVISE（P2 2件）を受け、tray の source / backlog 成立証拠と
外部 sampler の時刻変換を追補した。§8 の3点は2026-10-09の利用者回答により決定済み。

正本は [CLAUDE.md](../CLAUDE.md) の Phase 2 9.6 / 9.7、設定データ保護、実機検証用バイナリの準備、
[idle-health-check.md](idle-health-check.md)、[release-operations.md](release-operations.md)。
既存の [ui-smoke 設計](ui-smoke-automation-plan.md) と [実行了承の運用](interactive-release-verification.md) を継承する。
v4.4.0 / v4.5.0 の [検証記録](release-verification-records.md) は過去の利用者測定であり、
本案の fixture / 診断 portable の測定値ではない。

## 1. 目的・境界・簡素化

repository経路の入口は次のとおり。利用者がrepository rootのPowerShellで実行する。

```powershell
.\scripts\ui-smoke.ps1 -Scenario ReleaseChecks -InteractiveApproved
# 同一ソースの診断ビルドが確認できる場合だけ -SkipBuild を追加
```

診断portable build → 生成 → seed準備 → idle 5 ケース → perf の cached / uncached 2 ケース → 複数ウィンドウの idle 2 ケース → 終了 → 解析 →
貼り付け用 Markdown まで実行し、途中の Enter や利用者の操作は不要にする。
FFmpeg CLIがPATHに必要。他アプリ窓を最小化し、build待ちを含め終了までPCに触れない。
同一ソースの診断artifactが検証できる場合だけ `-SkipBuild` を追加する。
suite採用は起動了承ではなく、§7の明示了承・隔離data・通常profile起動禁止を維持する。
既存の runner に suite を追加し、汎用 E2E framework、独自 input backend、別のキャッシュ管理器は作らない。

**一度に一つの scenario / 一つの App process** とし、ケース間は完全終了して、停止済みの生成データを
同じ絶対パスへ戻して再起動する。cache / pin の準備に必要な再起動も既存経路で行う。
live 設定変更、ケースの並列化、失敗ケースの自動 retry / resume は採用しない。
これでキャッシュ汚染・foreground 競合・途中取消の組み合わせを消す。失敗時は証跡を残して止め、
新しい使い捨て run でやり直す。製品の loading や索引をモーダル化・遅延化して再現を作ることはしない。

line A が所有する **§1.360 の要求寿命 / tray 再投入修正と `modifier_probe` の入力誤集計修正** は依存。
F は `analyze_perf.py` の入力件数ロジックを変更しない。A の統合前も診断はできるが、
既知 FAIL を suite の成功へ読み替えない。実装時に analyzer の所有を調整し、F の変更は perf verdict 部分だけにする。
§1.175 の ui_snapshot / lib 実行体アクセス違反、§1.334 / §1.294 の full-suite flake は F の後続作業で、
本計画の実装・検証範囲外。既存の full gate をこの smoke で置き換えない。

## 2. 再利用する部品と不足する継ぎ目

| 部品 | 再利用 / 必要な変更（後続実装） |
| --- | --- |
| `prepare-portable-smoke.ps1 -TestScript` | `portable,test-script` の release 診断コピー、exact exe/data、marker、manifest / hash、reparse 拒否。元 package の `data` はコピーしない |
| `ui-smoke.ps1` / Rhai | fixture 準備、deadline、target 選択、receipt / snapshot、ログ・artifact 保存、失敗 / 環境不成立。`Idle198Convergence` の静止区間と外部 lifetime sample も参考にする |
| `--settings-override` | test-script 限定、明示 `--data-dir` 必須。tray ON、窓 / 列 / 比率、fixture 内だけの索引 root、起動場所等を JSON で固定する |
| `check-idle-health.ps1` | CPU / wall time、ログ増加、PID / command line、foreground と窓列挙、threshold 読取、統合 verdict を再利用。現状はログ先が APPDATA 固定、解析境界も OS StartTime 基準なので、そのまま呼ばない（§4で変換を定義） |
| `analyze_perf.py idle-health` / `hitches` | idle 判定と frame n / 計測区間の相関を再利用。後続で `perf-smoke` verdict / JSON 出力を追加し、既存 CLI は維持する |
| 不足 API | root の native close 要求、close 時点の loading 証跡、tray 終了経路への要求、正常経路による動画代表 pin、検索用文字入力 / 結果完了の観測。test-script 限定で最小追加する |

`check-idle-health.ps1` には明示的な隔離測定モード（案: `-PortableSmoke`）を追加する。
`-ProcessId` / `-SkipPrompt` と併用して既に runner が起動した exact PID のみを測り、
exe と data / logs を `target\portable-smoke` 内へ固定する。通常手動モードは維持するが、
新 suite は normal-profile launch / APPDATA log / latest-process 検出へ fallback しない。
tray の二つの case ID は report 上で区別し、既存 analyzer の `tray-residency` 判定を共有する。

## 3. 隔離と生成 fixture

起動は `target\portable-smoke\mimageviewer.exe` だけ、引数に
`--data-dir <repo>\target\portable-smoke\data --perf-log --test-script ... --settings-override ...` を必ず付ける。
起動前の marker / manifest / source fingerprint / hash 照合に加え、起動後の data-dir 記録、
`session.start.pid`、Win32 command line / executable path と runner の PID / start time を照合する。
一致が取れなければ環境不成立。空の perf 窓の PASS は既存の完全 sleep 証拠条件を維持する。

利用者の `%APPDATA%`、既存 portable の設定・索引・キャッシュ・媒体は読取元にもしない。
稼働中の tray app の停止 / activation / open-path 送信 / 設定変更をしない。
現在の scripted run は通常 instance listener を避け、通常起動の namespace も data_dir 由来。
suite は global instance event を使わず exact PID / root HWND だけを操作する。
診断ビルド経路（`-SmokeTestScript`）は既存 viewer の停止をしない。通常の `build-release.ps1` を
suite 内で呼ぶと常駐版を停止し得るため呼ばない。別の smoke が動いていれば置換せず拒否する。
後始末で終了させる対象も、この run が所有する process / helper に限定する。

fixture generator は既存 PNG generator と同梱 FFmpeg を使い、次を作る（件数は初期案）。
全 path は使い捨て tree 内、manifest に件数・寸法・hash・期待結果・recipe version を記録する。

| fixture | 構成・成立証拠 |
| --- | --- |
| static | 884×444 の byte-distinct 画像を含む画像フォルダ。明示的 Portrait3x4（auto=false）。窓・列数は DPI の表 `scripts/release_check_geometry.json` から選ぶ (144 DPI: 1328×900 / 7 列、96 DPI: 1420×900 / 5 列、2026-11-22〜)。実要求が 374px 付近になる条件を記録する。DPI で変わるので設定値だけで成立としない |
| many-folders | 512 サブフォルダ、各 4 画像以上、keep 範囲だけでも 8 枚の upload 予算を超える配置。相異なる画像で生成し、初期 `lf_scan` とフォルダ代表サムネの負荷を持つ。枚数だけでは backlog 発生の証拠にせず、tray は§4の実観測を必須にする |
| cached / uncached | 同じ構成の別 subtree。cached は正常ロード・保存・終了後の cache 読取を確認。uncached は準備時に開かず、当該キーの cache が無いことと初回 `from_cache=false` を確認。tray 用はさらに保存省略・close直前の cache 不在・格納後 source 再生成を必須にする（§4） |
| video-pin | 640×360 の短い無音生成動画を child folder の代表に正常 pin 経路で固定。保存完了して App を再起動し、親のタイルが cache から読み直されたことを確認する。動画再生は始めない |
| navigation / search | 順序の決まった画像フォルダを 6 個以上。生成 PNG の対応 metadata に固定検索語を入れ、fixture だけを索引して Ctrl+G の期待結果集合を作る。現行 indexer で生成し DB / Tantivy を手書きしない |

cache と pin の seed は現在の App / catalog の書込 API を通す。必要な test-only 呼出は正常 producer を
呼ぶだけとし、worker completion を偽造しない。検索 seed は現行索引で scan 完了・期待語の hit を確認する。
uncached の folder thumb を索引側で先に生成しないよう、thumbnail 自動索引は OFF、検索 root は検索 fixture だけ。
一般の索引 readiness は有効のまま、`index.initial_scan_settled` を待つ。

生成した seed profile は App 完全終了後にのみ保存 / 複製し、ケースごとに同じ data / fixture 絶対パスで使う。
DB の WAL を動作中にコピーしたり、path を移して cache の有効性を推測したりしない。
script の exit 0 だけでは正常終了の証拠にしない。tray ON では script 終了時の root Close が
再び格納され得るため、測定後は既存 tray「終了」の処理へ test-only 要求を通し、on_exit / flush と
process 終了を確認する。forced-watchdog / runner 強制終了は後始末であり、seed / exit 試験を PASS にしない。
未読 subtree は case ごとに独立させる。生成不能・pin / index の準備 timeout は環境不成立として理由を残す。
fixture の root と全親の絶対パス・reparse を確認してからコピー / 削除し、既存の非空 tree を無条件で消さない。

## 4. idle シナリオと窓操作

| case ID | 操作と測定前の証拠 |
| --- | --- |
| `static-foreground` | cached static を開き完了、exact root が前面で静止 |
| `static-background` | 同じ static 条件を runner 所有の無害な別窓の背面へ移す。測定中の foreground PID は App 以外 |
| `video-pin-background` | 再起動後に親を開き、pin タイルを keep 内に置いて背面へ。TargetKey、当該キーの cached work、idle upgrade 評価を記録 |
| `tray-close-while-loading` | 保存省略を固定した未キャッシュ many-folders を開き、当該世代の要求開始を確認して root へ close。実際の格納時に未完了 work があることと、下記 source / backlog 証拠を必須にする |
| `tray-close-after-loading` | 別の保存省略を固定した未キャッシュ many-folders を開き、ロード完了後も対象キーの cache が無いことを確認して root へ close。格納後の source 再生成 / backlog 証拠を必須にし、cache 読込では代替しない |

### §1.1165: 複数ウィンドウの静止画 idle (2026-12-21)

修正前 (2026-12-20、master `cf91a20cd`、各30秒・入力なし) は、
画像の窓が前面982 frame、一覧が前面982 frame、画像の窓2つ983 frame、tail reason はすべて
`fs_viewport_cleanup` だった。修正後 (2026-12-21、master `86ebae706`) は同じ手順ですべて0 frame。
操作・前面の窓・CPU と GPU の値はサブ PC の Claude の観測、フレーム数はサブ PC の perf ログをメイン PC で数え直したもの。
従来の単一ウィンドウのケースではこの退行を拾えないため、以下の2ケースを追加する。

| case ID | 手順・前面の対象 |
| --- | --- |
| `multiwindow-image-foreground` | 停止済みseedを復元し、overlayで `detached_viewer_enabled=true` と `detached_viewer_open_images_in_window=true`。生成staticフォルダで通常のHome / Enterを送り、先頭の静止画を画像窓1つに開く。現在のページの `paints` と `page_ready` を待ち、画像窓自身の前面化を `host_styles` のHWNDで確認する |
| `multiwindow-list-foreground` | 同じ準備を別sessionで行い、画像窓を残す。`select_root()` 後の `run_action("GridMoveFirst")` が既存の対象アクションのFocus経路を通ってrootへ前面を戻し、rootのHWNDと `focused` を確認する |

両ケースは既存 `release_check_pause` の前に、既存snapshot / traceでrootと画像窓の識別を記録する。
台本内で前面を確定してからpauseへ入り、ready後のrunnerはPID・公開rootとの一致と各HWNDの所有PID・実foregroundを照合するだけにする。
新2ケースもrunnerの初期root前面化を使う。ただし `Get-ReleaseCheckWindowSample` の `foreground_pid` が
対象mIVのPIDなら、どの窓であっても前面には触らず取得済みとする。mIV以外が前面のときだけ
`Invoke-ReleaseCheckInitialForeground` で公開rootを前面化する。両経路でroot所有PIDとgeometryを検証する。
画像を開く前の `run_action("GridMoveFirst"); focused();` は残し、同一プロセス内でrootへFocusを確定してから
Home / Enterへ進む。runnerはmIVが前面になった後の画像窓への移行を妨げず、前面化の対象を探す列挙や別窓の選び直しはしない。
判定直後にmIVが前面を得るごく短い競合は、まれな失敗として止めて報告する扱いとし、追加の回復処理は作らない。
既存7ケースの初期前面化・20秒の上限は変更せず、新たな待機・再試行・完了markerは追加しない。
detachedにはroot専用の `draw/pages` を要求せず、context・世代・page index・item identityが一致する最終画像の `paints` を使う。
5秒warmup / 15秒測定・`idle_health_thresholds.json` はstatic-foregroundと同じ。
測定区間の全外部sample (開始・終了を含む) でexact PID / 対象HWNDの前面を要求し、両窓の生存・可視・非最小化・応答も確認する。
前面が取れなければ既存どおり止めて記録し、自動retryを追加しない。
測定中はWin32の読取だけで、入力・snapshot要求・repaint・ログmarkerを送らない。
`window-targets.json`、samplerとcase結果にroot / imageのPID・HWND・viewportを残し、case結果とMarkdownに
測定区間の `ui.tail_repaint` reason件数を出す。frame数は既存のプロセス全体の `frame/begin` 全件を使い、viewportで絞らない。
Rust / test-script API の追加は不要で、製品コードも変更しない。

非対話回帰は両ケース別々に32 frame/s・`fs_viewport_cleanup` の合成ログでFAIL、描画0で成功を要求する。
完全sleepでperf eventも0の場合は既存仕様のPASS_WITH_WARNINGS / exit 0であり、この警告も保持する。
対象と違う窓が前面ならSKIPPED (独立した性能FAILがあればFAILを維持)。
実比較はサブPCで修正前 `29759d83d` の診断artifact + 新scriptsのキット (§11の別コミット指定) と、
masterの修正版artifact + 同じscriptsのキットをそれぞれ使う。全件を流し、末尾 (`perf-uncached` の後) の
image-foreground → list-foregroundで前者FAIL・後者成功、reason内訳・framesを確認する。ケース選択引数は追加しない。
画像前面ケースが正常終了し、case結果の環境エラーが空で性能FAIL (exit 1) の場合だけ一覧前面へ続ける。
idle結果の `failure_kinds` は `failures` と同じ順序・件数で、`performance` (CPU・ログ増加・描画頻度・
reason連続・同一work反復)、`measurement` (入力混入・必要ログや測定成立証拠の欠落)、
`unclassified` (分類情報のない外部FAIL) を保存する。全件が `performance` のときだけ継続する。
入力混入と性能違反の併発、必要ログの欠け、分類欠落でも停止する。既存verdict・exit code・閾値は変えない。
環境エラーを伴うFAIL・SKIPPED・異常終了では停止し、画像前面のFAILはsuite結果に残す。
実機比較 (2026-12-21、サブ PC DESKTOP-4060TI、RDP セッション・1920×1200・DPI 96)。キットを流したのはサブ PC の Claude
(ターミナル パネルから、mIV の画面への入力なし)。判定と数値は各 run の `summary.json` (メイン PC で読み直した):

| キット (artifact の source) | run | 全体 | 新 2 ケース | 既存 7 ケース |
| --- | --- | --- | --- | --- |
| 修正前 `29759d83d` | `release-checks-20261221-140424-fb79e323` | FAIL / exit 1 | 両方 FAIL。`failure_kinds` はすべて `performance`、環境エラーなし。各 480 frame / 15 秒 (31.99/s)、tail reason は全件 `fs_viewport_cleanup` (14.97 秒連続)、app ログ +78,307 / +77,648 B、perf ログ +9.37 / +9.32 MB | PASS (perf-cached・perf-uncached は PASS_WITH_WARNINGS) |
| 修正後 `daf80a15c` | `release-checks-20261221-141944-b31013f2` | PASS_WITH_WARNINGS / exit 0 | 両方 PASS。0 frame、tail reason なし、app ログ +0 B、perf ログ +3,266 / +3,489 B | 同上 (警告は修正前と同じ内容) |

画像前面ケースの性能 FAIL の後に一覧前面ケースへ続く規則も、修正前のキットで実際に通った。
両キットとも scripts は `869507c95`。結果は `C:\home\mimageviewer-subpc\relcheck\<kit-id>-results\` にある。
mIV の窓の見た目・手動確認項目 (実タイトルバー [×]・IME・DPI など) は確かめていない。

簡素化: 2つの前面状態を1session内で切り替える案は採らず、既存のケースごとの終了・seed復元を使う。
live設定変更やresume状態を増やさず、同じ画像窓1つの構成を独立に作る。

### `[×]` と同じ経路にする

現状の `always_on_top_smoke("hide_to_tray")` は `src/app.rs` で **直接 `hide_to_tray()`** を呼ぶ。
実際の `[×]` は `maybe_intercept_close()` → 設定 / tray / modal 判定 → `CancelClose` → `hide_to_tray()`。
GPU 解放等の格納本体は同じだが、入口は同じではない。この既存 API だけで「実 `[×]` 検証済み」とは書かない。

suite は登録済み exact root HWND へ **`WM_CLOSE` を一度だけ post** し、winit の close event と
`maybe_intercept_close()` を通す（OS のタイトルバー hit-test 自体は対象外）。`SW_HIDE` の直呼び、
最小化、`Visible(false)` では代用しない。test-only の証跡には close 受理 / tray hide の sequence、
folder path / generation とその時点の未完了要求・backlog・完了条件を残す。
読込完了は `items_len > 0 && pending_thumbs == 0` だけでは足りない。A が直す要求所有者と
UI backlog の終端、初期 enqueue / 採用済み状態まで合わせ、keep 内の現ロードが完了したことを確かめる。
while-loading は close **送信時ではなく受理・格納時**に未完了であることを確認する。
既に完了していたらそのケースは環境不成立。固定 sleep、worker の遅延、再現できるまで retry は使わない。

### tray の source 再生成と backlog 成立証拠

通常ロードで `CacheDecision` が保存を選ぶと、初回が `from_cache=false` でも格納による GPU 解放後は
cache hit へ変わる。`thumb_loader.rs` の通常 cache hit は画像を送って return し、source 生成の
`Finalized` を通らない。これを§1.360の再現成功に数えない。
tray 2ケースだけは起動時 overlay で既存の `cache_policy=off` を指定し、通常の保存判定を通して
保存を省略する。static / video-pin / perf の overlay には適用しない。`force_cache` がこの設定を
上書きする要求は対象にせず、判定・worker・upload 予算を test-only に変更して再現を作らない。

両 tray ケースについて、同じ対象キー / idx / items generation と要求を相関させ、次を必須にする。

1. source 要求の実保存判定 `qa/source.should_save=false`、close直前（受理・格納境界）の catalog / cache_map
   両方で有効な対象 cache が無いことを、読取専用の証拠で確認する。while-loading の未完了要求は
   保存判定到達後の証拠も照合する。初回の cache miss だけでは代替しない。
2. 格納後、GPU 解放で対象が再要求され、`from_cache=false` の source 生成と `Finalized` が
   実際に発生したことを確認する。格納前の decode / Finalized や格納後の cache hit では成立しない。
3. その **同じ要求の画像が UI の `texture_backlog` に残った状態で、UI が `Finalized` を受け取った**
   証拠を必須にする。read-only test-script 計装で受理時の要求・画像 backlog・状態と frame を記録し、
   A の要求寿命と対応付ける。worker の送信時刻や keep 内の枚数だけでは代替しない。

cache が作られた、source 再生成がない、Finalized 受理時に当該画像が backlog にない等の場合は
再現条件不足として SKIPPED / 環境不成立。idle 値が低くても PASS にしない。
成立した後の旧版で同一要求の再投入反復、修正版で収束を確認する。**読み込み中／完了後をそれぞれ
独立に旧版 FAIL・修正版 PASS** の比較証拠を残し、一方の成功で他方を代替しない。
設計時には手順の採用条件としていたが、2026-10-11の利用者判断で手順採用を実施し、
この比較証拠は別項目として残す（§10）。
通常フローの速度を変えず両版で同じ read-only 計装・fixture / overlay を使う。

### foreground と無操作区間

v4.4.0 のキー系 SKIPPED を踏まえ、Focus / `SetForegroundWindow` の要求成功だけで判断しない。
既存 Idle198 の上限 20 秒を使い、入力前に exact root HWND / PID と実 foreground を照合する。
OS が前面を許可しなければ SKIPPED（環境不成立）、強制的な focus 制限解除や別窓へのキー送信はしない。
背面用には runner 所有の無害な窓を使い、ユーザーの他アプリを操作しない。
static 前面 / 背面は開始・終了の PID を必須とし、既存 lifetime sampler 同様に測定中も外部から確認する。
tray は既存の helper 除外つき top-level 列挙を使い、両境界で total ≥1 / visible=0、プロセス存続を必須にする。

準備完了 marker の後、Rhai worker は無入力の `sleep` に入る。`sleep` / snapshot 読取自体は UI を起こさないが、
`RunnerBridge::send`、`wait_until` の完了通知、保持キー、script 終了は repaint を要求し得る。
測定中はこれらも capture / ログ marker 送信も行わず、外部 sampler だけが動く。
既定 5 秒 warmup + 15 秒測定に余裕を付けた一つの sleep 区間を確保し、その中に実測窓が入ったことを検証する。
script が早く終了 / 区間を外れた場合は環境不成立。tray の終了も測定後に行う。

### 外部測定境界を perf の時刻へ変換する

perf の `t=0` は core `run()` 入口の `Instant` であり、OS の `Process.StartTime` とは異なる。
PID 一致だけでは両者の測定窓は一致しない。対象 session の `session.start.wall_unix_ms`（UTC Unix ms）と
`wall_t`（その壁時計取得時の perf 相対秒）を一組の anchor とし、外部 sampler の CPU / ログ増加を
採る開始・終了境界の UTC Unix ms `B` を、次の同じ式で analyzer の `--start-t` / `--end-t` へ渡す。

```text
perf_t(B) = session.wall_t + (B - session.wall_unix_ms) / 1000
```

`session.start.t` を anchor の代わりにせず、`Process.StartTime` は process 同一性確認にだけ使う。
sampler report には外部開始・終了 UTC、anchor、変換後 start_t / end_t と Stopwatch の実測 wall 秒を保存する。
Rhai の sleep 開始・終了境界も worker 側で記録し、UTC なら同じ式で perf 時刻へ変換する。
**sleep区間内に変換後の測定区間全体が含まれること**を確認し、warmup・終了通知・終了操作を混入させない。
境界の通知到着時刻を実際の sleep 境界に置き換えず、測定中の marker 送信も増やさない。
anchor 欠落 / 不正、session 不一致、時刻逆転、包含不成立は環境不成立とし、OS StartTime へ fallback しない。
測定中の壁時計変更は不可。外部 UTC の差と Stopwatch の経過が時計精度を超えて食い違う場合も保留する。

回帰検査には、OS の作成時刻から core `t=0` まで **7秒の非ゼロ差**、さらに perf 初期化時の
`wall_t=5.25` を持つ合成ログを使う。anchor の壁時計は OS 作成時刻+12.25秒、外部測定境界は
OS作成時刻+17秒 / +32秒とし、変換後は `[10,25]` になることを確認する。
CPU / ログ増加の外部窓に対応して、t=11 / 24 の work は含め、t=26 の終了 input は除外する。
誤った OS 経過秒 `[17,32]` では前者を落とし後者を混入させるので、この差を検査する。
同じ変換で sleep 区間への包含、anchor 欠落、非包含の拒否も検査し、StartTime の7秒ずれを使った
誤った判定が通らないことを保証する。

判定は `idle_health_thresholds.json` を唯一の正本とする。CPU 目標 .05 / 上限 .10、
update 目標 2/s / 上限 10/s、reason streak ≤2s、同一 work ≤3、input=0、
通常 / perf log 増加 ≤16KiB / 256KiB（15秒）を変更しない。
index settle の既定上限は 180 秒。現行 sampler は timeout を warning にして測るが、
生成 fixture suite では準備未完了として保留し、背景の索引負荷を idle regression と誤判定しない。
video-pin は最新 folder-load 以降の work 証拠に加え cached 読取を求め、upgrade 評価未確認の warning は
自動 suite の完了証拠不足として保留する。ピン直後 `from_cache=false` の状態を PASS にしない。
**2026-10-11採用時にCLAUDE 9.7とidle正本の表記を統一**。対象workは必須とし、
`idle_upgrade_enqueue` **または** `idle_upgrade_ineligible` を評価証跡とする。
手動analyzerの評価未確認はwarning、正規suiteはcached読取と評価証跡の不足を環境不成立として止める。
ineligibleだけを唯一の成立証拠にはしない。

## 5. perf smoke の操作・自動判定

cached / uncached を別 session で同じ台本で測る。起動の初期 many-folders load もログに含める。
many-folders subtree 内の **256個の異なる画像 folder を各1回開き、世代・場所・keep 完了を待つ** →
画像 navigation folder を開く → **Ctrl+Down を 5 回、各入力の receipt / 世代・場所の変化を待つ** →
Ctrl+G を開き固定語を入力 → debounce / 検索終了と期待 hit 集合を確認 → 通常終了。
hold repeat の回数を 5 回と見なさない。default keymap を seed に固定して通常 keymap consumer を通す。
現在 `hold_key` は Down + ctrl を扱えるが、synthetic key enum に G がなく、汎用検索文字入力 API も未整備。
後続で G の chord と text event の最小配送 / 消費証跡、検索の読み取り専用観測を追加する。
`run_action("GlobalMetadataSearch")` だけでは Ctrl+G 入力の確認に読み替えない。
egui / key_input 注入は通常 handler を検査するが、実 OS キーボード・IME の配送試験ではない。

追加 analyzer は JSONL の行順ではなく session PID、frame n、t と既存 `hitches` の outer / inner update
区間で結び付ける。連続 `frame.begin` の **100ms 超 gap を全件**出し、同時に update 自体の
100ms 超も検査する。最後の update は inner 計測で補い、outer が無いことを明記する。

| 分類（上から優先） | 根拠と扱い |
| --- | --- |
| `known-startup-first-frame` | **frame 1→2 の gap だけ、100ms超かつ500ms以下**。frame 1 の startup-overlay early-return を下記証跡で確認し、gap 全体が最初の測定操作より前にある場合だけ認定する。update 自体の100ms超は免除しない。利用者了承2026-10-11、実時間・区間・上限を release-record に別記 |
| `known-startup-scan` | 最初の起動 folder-load 区間の同 frame で `lf_scan >100ms` が update の主成分。t が小さいだけでは認定しない。v4.5.0 の tail=`none` / scan 572ms も拾う。件数・gap / update 最大・scan 内訳を別記 |
| `known-first-ai` | 明示した初回 AI 操作区間で `request_repaint_after_ai_upscale` と同 frame の fullscreen viewport >100ms が主成分で、初回 AI 開始の証拠が揃うもの。後続 AI、証拠不足、同期 I/O の別段は対象外。GPU 競合という原因までは断定しない |
| `normal-sleep` / `normal-idle-upgrade-wake` | 上記 / 遅い update がなく、直前 frame の tail が `none`、または idle upgrade の予定遅延 wake。gap は sleep 込みなので正常。tail を結合できない場合は正常にしない |
| `normal-proven-wait` | idle upgrade の予定より20ms超早い起床だけ。test-script版の `eventloop.wait` 証跡で、直前update終了〜次update開始の W に正の待機を確認する。期限以後を差し引き、W内の非待機時間が**合計20ms以下**、begin間gapから採用待機を引いた残りが100ms以下の場合だけ正常。待機そのものを証明するため起床源は制限しない |
| `unexplained` | それ以外の 100ms 超 gap / update。`request_repaint` 中の停止、未知の遅延 wake、同型でも通常操作中の scan、AI の反復停止を含め FAIL |

`normal-proven-wait` は利用者決定2026-10-24の「証明された待機だけを認める」基準。
Wの終端は次フレームの更新開始（次々frameの `prev_update_start_t`、最終frameはinner計測）で、
更新途中の `frame.begin.t` は使わない。`wait_start_t` / `wait_end_t` / `requested_resume_t` は
`perf::program_start()` 起点の丸めない秒。期限があれば採用区間をそこで切り詰め、
start >= requested_resume の期限切れWaitUntilは採用しない。callback介入のある記録も採用しない。
待機記録の欠損フィールド・不正値・null時刻（期限なしのnullは有効）・重複・重なり・順序逆転、
または採用候補と任意frameのupdate区間との重複があれば証明に使わない。
wait記録の順序はログ内の順序で検査し、並べ直して修復しない。
全ApplicationHandler callback入口（new_events以外）をstampし、待機開始以後のcallbackがあれば
`callback_during_wait=true` とする。resizeのinline描画やupdateを伴わない処理もこれで除外する。
Windowsの待機開始時刻はwinit 0.30.13がAboutToWait返却直後に取る実装に依存する。
合計非待機20msは今回の新規則であり、既存の予定時刻±20msとは別の判定。
`normal-sleep` と予定どおりの `normal-idle-upgrade-wake` は待機証跡を使わず従来どおり。
遅い起床も従来どおりで、旧バイナリなど待機記録がないrunへのfallbackは設けない。

**利用者決定2026-10-11**: Phase 4 の frame 1→2 に共通する約130–230msの停止は、
最初の startup-overlay update の後、測定操作の前にある既知の起動停止として許容する。
調査記録は `nv/F4h` と `target/F-phase4-results-2026-10-11.md`。原因の断定や一般の起動免除にはしない。
`known-startup-first-frame` の上限は余裕を持たせた **500ms** とし、超過は `unexplained` / FAIL に残す。
既存ログの frame 1 tail が `early_return=true` / `request_repaint` / `delay_ms=0`、pre-grid がなく、
outer update が100ms以下であること、同区間に一意の `startup.first_frame` があることを確認する。
他の early-return と区別するため、一意の `startup.indexer_manager_new` の計測開始が
frame 1 update 内（開始側のms丸め許容1ms）にあり、丸めない完了 `end_t` が update 終了より厳密に後であることも要求する。
`end_t` のない旧ログだけは完了 `t` が update 終了より1ms超後であることを要求する。非数値の `end_t` や `end_t > t + 0.0005`（1ms丸めの上限）の矛盾は既知と判定しない。
`t` は完了後に別途採時するため、worker の中断で `end_t` より遅れる時間差には上限を設けない。
最初の測定操作は folder-load / navigation / search / 明示 first-AI の有効区間の最小 start_t とし、
gap 終了がそれより厳密に前であることを要求する。初期 command-line folder load は起動区間。
証跡が欠ける場合、frame 2以降、測定操作開始以降、更新自体の停止には新カテゴリを適用しない。
既存の分類、drawn分母、全 raw pre-grid、100ms超更新の判定は変更しない。
`slow update <n> lacks stage breakdown` が再発した場合は、frame・更新時間・区間を
release-record の環境注記に明記し、従来の証拠不足／環境不成立と PASS 禁止を維持する。

主成分は遅い update の計測時間の過半を占める段とする。既知形の中に別の100ms超の段がある場合は
unexplained も残す。既知形自体も warning とし、増悪は最大値と旧 run 比較で責任者へ報告する。
gap と update の同一停止を二重に
件数加算しないよう frame と区間を出力し、両指標の件数を別々に表示する。
tail=`none` を理由に長い UI update を捨てない。`diagnostic_dropped`、session 不一致、欠損 / 壊れたログ、
必要な tail / breakdown / 操作証跡がない場合は環境不成立として PASS を禁止する。

| 指標 | 閾値（利用者決定2026-10-09、サンプル数は下記暫定） |
| --- | --- |
| unexplained 100ms 超 | 0 件を必須。既知形は別報告し、一般の免除にしない |
| 描画 frame の <16ms 比率 | **直前 frame の tail が厳密に `request_repaint` の gap だけ**を分母にする。n、<16ms 件数、比率、p95 / max を cached / uncached 別に出す。全 frame 比率は gate にしない |
| 比率の閾値 | 初期は **97%以上を目標、未満は WARNのみ**。v4.4.0 / 4.5.0 の98.4 / 98.0%は別条件であり baseline に流用しない。固定 fixture / 同じ PC で各3回測定後、cached / uncached 別の hard gate を決める |
| `pre_grid.total_ms` | session 全サンプルの **p95 ≤0.5ms を必須**、超過は FAIL (2026-12-14 に 0.3ms から緩めた。RDP 越しのサブ PC では、同じキットでも日によって 0.17〜0.37ms で揺れるため。この関門が見つけたい同期 I/O の退行はミリ秒単位で増える)。p50 / p95 / max、遅い段と frame を出す。既知 startup を含む raw 値を保存し、除外して閾値を通さない |

分母 0 / 有効サンプル不足は PASS にしない。暫定で描画 n≥200 を目安にし、Phase 2 で fixture と
台本の自然なサンプル数を確認して固定する。Phase 4 の実行では従来台本が44個に留まったため、
fixture v4 は上記256個の実 folder-load を cached / uncached に追加する。200の最低数、
厳密な tail 分母、初期 startup・全 raw pre_grid は維持する。idle に repaint を足して水増ししない。
AI は基本台本に含まれないため `known-first-ai=0 / AI未実施` を明記する。
利用者決定により、AI / GPU 経路を変更する版だけ同じ入口の明示オプション（案: `-IncludeFirstAi`）で、
生成静止画の初回 AI を追加する。
モデル / backend / pack と準備時間を記録し、モデル unavailable を正常形に数えない。

## 6. 結果・検証記録への出力

各 case は PASS / FAIL / SKIPPED（環境不成立）を出す。全必須 case と証拠が揃ったときだけ suite PASS。
警告は `PASS_WITH_WARNINGS` として残す。終了コードは 0=完了（警告は別表示）、1=製品 / 性能 FAIL、
2=未完了 / 環境不成立。FAIL と SKIPPED が混在すれば 1、内訳は消さない。
既知形の報告は自動 verdict に添えるが、出荷許可ではない。waiver はリリース責任者 / 利用者が別に判断する。

`target/ui-smoke/runs/<run-id>/` の既存 evidence 保存に、fixture / seed recipe、設定 overlay、
各 session の perf / app log、sampler JSON、case JSON、`summary.json` と `release-record.md` を追加する。
App の session evidence は厳密に `target/ui-smoke/runs/<run-id>/<case>/` とし、
Rust の `test_script/evidence_path.rs` が screenshot と release fixture のパス契約を所有する。
既存の単独 scenario は `target/ui-smoke-runs/<run-id>/` を維持する。いずれも repository ごとの
固定 root・固定階層数を要求し、traversal と全祖先の reparse point を canonicalize 前に拒否する。
canonicalize 後も同じ root・階層数を照合し、Win32 の末尾 dot／space 等による別階層への alias を許可しない。
run-id と case、対象 SHA / dirty fingerprint、exe hash / feature / profile、OS / CPU / GPU / DPI、窓サイズ、
閾値 version、操作証跡、tray の保存省略 / cache 不在 / source再生成 / Finalized-backlog 相関、
外部 / perf 時刻と sleep 包含結果を残す。再起動の log rotation 前に保存する。release-record は正本文書へ自動追記しない。
**次のブロックは出力書式の例で、実測結果ではない。**

```markdown
- **release-check automation (隔離診断 portable、<実施者>、<日時>)**: <suite verdict>。
  source <SHA / dirty fingerprint>、artifact <exe SHA256>、release + portable,test-script、fixture <version>。
  環境 <OS / CPU / GPU / DPI / 窓>、run <証跡へのパス>、了承範囲 <suite / AI有無>。
- **idle health**: static-foreground <判定 CPU / update / streak / same-work / input / log増加>、
  static-background <同上>、video-pin-background <同上 + TargetKey / cached / upgrade証跡>、
  tray-close-while-loading <同上 + close受理時未完了 / 保存省略・cache不在・格納後source・Finalized-backlog / total-visible開始終了>、
  tray-close-after-loading <同上 + close受理時完了 / 保存省略・cache不在・格納後source・Finalized-backlog / total-visible開始終了>、
  multiwindow-image-foreground <同上 + root / image PID・HWND・viewport / tail reason内訳>、
  multiwindow-list-foreground <同上 + root / image PID・HWND・viewport / tail reason内訳> (実行順はperfの後)。
  warmup / measure <秒>、index settle <結果>、閾値 <version>、SKIPPED / warning <理由>。
  sampler UTC境界 <開始終了> / session clock anchor <wall_unix_ms, wall_t> /
  perf測定窓 <start_t, end_t> / sleep包含 <結果>、tray旧版FAIL・修正版PASS <両ケースの証跡>。
- **perf smoke cached / uncached**: <各判定>、folder open / Ctrl+Down x5 / Ctrl+G結果 / exit <証跡>。
  各 total frames <n>、drawn <16ms <k>/<n> (<%>) / p95 <ms> / max <ms>、
  pre_grid total p50 / p95 / max <ms>。100ms超 gaps <n> / updates <n>、
  normal-sleep <n>、idle-upgrade wake <n>、known-startup-first-frame <frame 1→2 / gap実時間 / 区間 / 上限500ms / 最初の操作t>、
  normal-proven-wait <n / 各frame・gap ms・wake ms・予定遅延ms・採用待機ms・非待機ms・記録数・終了cause>、
  known-startup-scan <n / 最大 / lf_scan>、
  known-first-ai <n / 最大 / viewport / backend、または未実施>、unexplained <n / 詳細パス>。
  環境注記 <slow update lacks stage breakdown があれば frame / 更新時間 / 区間、環境不成立を維持>。
- **手動確認**: 実データ規模 <未実施 / 利用者の結果>、実[×] / tray復帰 <結果>、
  当該版のnative描画・IME・DPI等 <必要な経路 / 結果>。診断portableを配布coreの実測とは扱わない。
```

## 7. 手動で残すもの・エージェント実行

利用者の普段の大量フォルダ / HDD / network / 既存索引・キャッシュでの傾向は生成 fixture だけでは
代表できない。利用者決定により、UI / I/O 経路を変更する版だけ、普段のフォルダで短い確認を残す。
通常ビルドは利用者自身が起動し、生成 suite と実データの結果を別に記録する。
実タイトルバー `[×]` と tray icon からの復帰、窓位置・サイズの復元は native hit-test / Shell 操作の確認として残す。
当該版で変更した実 IME、native video scanout、音声、multi-monitor DPI 等は、対象経路の既存必須検証を維持する。
本 suite の自動化成功を、これらや他の §1.197 scenario、full gate の成功へ読み替えない。
diagnostic feature の overhead / portable 非同梱（VST / EffeTune）もあり、配布版の厳密性能・包装検証とは区別する。

**隔離 data の起動はエージェント実行可**。ただし実 PC の前面・入力を使うため、既存の実行了承を維持する。
suite が具体化した後、7 idle ケース・2 perf ケース、repository経路の見込み **seed込み7〜10分（初回buildは別）**、
窓切替・synthetic キー・root WM_CLOSE、使い捨て保存先、AI 追加の有無を示し、対象 run の明示了承後だけ
`-InteractiveApproved` を付ける。今回の設計依頼は実行了承ではなく、アプリは起動しない。
ビルド / 媒体fixture生成 / 解析テストは非対話で進められる。cache / pin / index の App seed 作成は
同じ実行了承の対象に含め、了承前に起動しない。`test-full.ps1` / 配布 build に自動連結しない。
エージェントは normal-profile executable を起動せず、実設定が必要なら利用者へ build と手順を渡す。
サブPCのキット経路はseed込みの本番約12分、事前確認約1分で計約13分 (コピーとメインPCのbuildは別)。
両経路とも複数ウィンドウ2ケース追加で従来の見込みに約2分を加えた概算で、実測所要時間ではない。

## 8. 段階と利用者決定

1. **設計確定（今回）**: 本書を design lead と独立 reviewer へ渡す。A との所有境界、tray の入口と完了条件、
   閾値・手動範囲を合意する。コード変更・コミット・実アプリ実行はしない。
2. **fixture / 判定器を非対話で実装**: generator / seed 検証、analyzer JSON / verdict と sampler の隔離モード。
   v4.5.0 型の tail=none + scan、正常 sleep、初回AI / 反復AI、未知 gap、欠損ログ、比率の分母、
   p95 境界、非ゼロのOS作成時刻差と `wall_t`、測定窓 / sleep包含を合成ログで回帰検査。
   path 拒否・approval guard・exact PID は fake テスト。
3. **台本を接続**: 最小の test-only close / pin / G + text / read-only 証跡、suite の逐次実行と記録出力。
   **Phase 3b は A が master に統合された後**に行い、A の request ID / read-only 投影へ接続して
   loading 受理条件、保存省略 / cache不在 / 格納後source / Finalized-image-queue と終端を照合する。
   feature 有無の compile / 焦点テスト、完了独立レビューを実施。
4. **了承済み検証枠で採用**: 各 case 3 回で成立率 / 実測閾値と所要時間を確認し、既知回帰 fixture が
   trayの読み込み中／完了後それぞれで旧版 FAIL / 修正版 PASS を出す証拠を取る
   （同じ read-only test-only 計装・fixture / overlay、製品挙動は変更しない）。
   foreground 不成立はそのまま記録。採用後に CLAUDE Phase 2、idle 正本、運用・索引を更新する。
   **2026-10-11の利用者判断で正規手順への採用と文書更新を実施。実測・残る比較証拠は§10。**

**利用者決定（2026-10-09）**: 当初の3質問は、すべて推奨案を採用する回答を受領した。

- **比率の hard gate**: 初期は WARNのみ。固定 fixture / 同じ PC の各3回測定後に
  cached / uncached 別の hard 値を決める。pre_grid p95 >0.3ms (2026-12-14 から >0.5ms) と未知100ms超の gap は初期から FAIL。
- **AI の範囲**: 基本 suite から分離し、AI / GPU 経路変更版だけ明示追加する。
  モデル・pack 準備を毎回の idle 検査の前提にしない。
- **手動実データ確認**: UI / I/O 経路変更版だけ普段のフォルダで短い確認を残す。
  通常ビルドの起動は利用者自身、生成 suite と実データの結果は別に記録する。

回答済みの3点について再確認は不要。設計受理時点では実装・実アプリ検証は開始していない。
その後の実装指示と今回の範囲は §9 に記録する。

## 9. Phase 2 / 3 の実装（2026-10-09）

利用者の追加指示で Phase 2 / 3 を実装する。Phase 4 の実アプリ起動・採用測定は今回の対象外。

- `scripts/ui-smoke/generate_release_checks_fixture.py` が固定形の画像・動画・索引用画像、
  overlay、manifest を生成／検証する。cache / pin / index は了承済み seed session の通常 producer が作る。
  媒体生成は PATH 上の FFmpeg CLI を使い、実行体 hash と引数を manifest に記録する。
  アプリ同梱の FFmpeg は DLL のため CLI と区別し、CLI 不在は環境不成立とする。
- `scripts/release_check_analysis.py` が clock-anchor 変換、成立証拠、perf / idle verdict、
  suite JSON と貼付用 `release-record.md` を出す。`analyze_perf.py` への変更は新 subcommand の接続だけ。
  初期 many-folder は停止済み DB の読み取り専用 `pre-launch-cache.json` と起動前 diagnostic arm で相関させる。
  早期 return の tail は test-only の egui scheduler 読み取りで補い、未知の delayed repaint を正常扱いしない。
- `scripts/ui-smoke/release-checks/{Run,Sampler,Support}.ps1` と `release-checks.rhai` が
  exact portable artifact / PID / HWND を検査し、seed の完全終了・復元を挟んで逐次実行する。
  path / desktop / lock / artifact 不成立は SKIPPED / 2。App の ScriptFailure / 1 は FAIL / 1 として
  元の process exit code と失敗ログの場所を保持し、後続の環境・保存エラーで上書きしない。
  強制終了は正常完了証拠に含めない。

**レビュー修正と Phase 3b（A の master 統合後）**:

- tray の close / hide、格納後の同一 request の source 生成・保存省略、画像 queue に要求が残った
  `Finalized` の全成立証拠を、UTC anchor で変換した**計測開始時刻まで**に要求する。
  計測中・計測終了後の Observe が起こした処理、時刻証拠なしは SKIPPED とする。
- F の TLS 採番、`ThumbMsg.diagnostic_id`、backlog 再構築時の引き継ぎ、旧 `texture_backlog` の
  診断参照・独自 Finalized observer は撤去する。loader / queue に別の所有者や代替 ID を追加しない。
  Analyzer は read-only JSON 投影の `request_id`、key / idx / generation、source / save、
  `image_backlog_contains_request` を検査する契約を維持する（この field は実画像 queue の所属を表す）。
- A の `ThumbnailRequestId` と typed request owner が master に統合された後、その正本 ID と
  read-only 投影で request begin / evaluated_display_px、source / cache origin、保存判定、loading 状態、
  `Finalized` 時点の実画像 queue 所属を接続する。F の現行 terminal / requested 観測もそこで見直す。
  測定開始前に成立を待つ worker と無操作 sleep の境界を整合させ、同じ ID の正例・別 ID / late 証拠の
  負例を再検証する。新たな所有 state や UI-thread I/O は作らない。
- Phase 3b 接続前は tray close hook が EnvironmentFailure / 2 を返し、static の requested_px と
  uncached の source 証明も未接続だった。下記の接続後も、欠損証拠を免除せず、Phase 4 の実測なしに
  suite を PASS／採用済みとは記録しない。
- 診断用 G は `cfg(any(test, feature="test-script"))` で variant と全 match arm を限定する。

実行窓の明示了承後の入口は `scripts/ui-smoke.ps1 -Scenario ReleaseChecks -InteractiveApproved`。
AI / GPU 経路変更版だけ `-IncludeFirstAi` を追加する。出力は各 run の `summary.json` と `release-record.md`。
通常 data、既存常駐版の停止、release-verification-records 正本への自動追記は行わない。

非対話検証は Python の analyzer / fixture / preflight 回帰、`scripts/test-release-check-safety.ps1`、
Rust の diagnostic / recipe / payload 焦点テストと feature 有無の check。検証証跡の引き継ぎ先は
`target/F-1361-impl-msg.txt`。tray 2ケースの旧版 FAIL / 修正版 PASS、固定 PC 各3回の成立率・閾値、
実 foreground は Phase 4 に残す。

### Phase 3b 接続（2026-10-10、master 0a5bf3689 後）

- A の `ThumbnailRequestId::Registered(u64)` をそのまま使う。`ThumbnailRequests` の test-only
  `diagnostic_projection` は ID / idx / generation を照合し、既存 Phase と実画像 queue の所属、
  worker 終端待ちを読むだけ。追加の request 所有 state、TLS 採番、`diagnostic_id`、旧 backlog 観測はない。
- worker の cache 判定前に `qa/request_begin` と実際の `evaluated_display_px` を記録する。
  source 生成の通常保存判定位置で `qa/source` の origin / `should_save` / `force_cache` を記録する。
  cache receipt と Finalized は ROOT が正本 owner に受理した結果だけを記録し、Finalized の queue 所属は
  受理直前の同一 ID の投影を使う。outer item の key を導出できない経路は証拠を捏造しない。
- tray close は loading mode と正本の worker activity を確認し、実 `WM_CLOSE` を送る。
  その後の準備待ちでは Observe を許すが、close / hide / 同一 ID の格納後 worker begin / source-save skip /
  Finalized 実画像 queue 所属がすべて成立するまで `ready.json` を出さない。成立後の一つの idle sleep では
  Observe / UI command を送らない。外部計測開始への UTC anchor 変換による deadline 判定も維持する。
- §1.360 の passive `modifier_probe` は master の idle 集計を再利用し、入力集計コードには変更を加えない。
  §1.356 の配送 gate に合わせて perf 判定は正常終了後の保存済み shutdown checkpoint を使う。
  sampler は外部 CPU / log / window の測定と時計変換のみを担当し、稼働中に配送未確定の perf 判定をしない。
  欠損配送は SKIPPED / 2、独立に観測済みの失敗は環境不成立を併記しても FAIL / 1 を維持する。
- tray fixture は perf fixture と分離した `release-checks-v2`。各 mode に **600 subfolder × 1枚の
  400×300 PNG、10列、Cache Off** を用意する。停止時の読み取り専用 preflight に tray 親 catalog 2個を追加し、
  close 直前は kept target の cache 不在を再確認する。perf の 512×4、static / navigation / video / search は維持する。
  PNG 内容は既存の決定的 encoder を使用する。A の実機記録
  `C:\home\mimageviewer-nexttray\target\A-1360-agent-hwcheck.md` はこの小画像形状で旧版 FAIL / 修正版 PASS
  （両 mode）、6000×4000 では非再現を確認済みだが、F suite での再確認は Phase 4 に残す。

非対話検証は analyzer / 既存 perf / fixture / preflight Python、safety fake、正本 projection と tray barrier の
feature 有無の Rust 焦点テスト、normal / portable check、full lib、fmt / diff check。
引き継ぎ先は `target/F-1361-3b-msg.txt`。新規ファイルは test-only の
`src/test_script/release_checks/tray_witness.rs`。アプリ起動・Phase 4・commit はこの接続作業に含めない。

### Phase 4 初回起動の blocker 修正（2026-10-11）

- 了承済みの初回隔離 run `release-checks-20261010-151540-f99fc454` は seed 起動で停止。
  Run の `<run-id>/<case>` と screenshot の旧 `ui-smoke-runs` 直下 guard が不一致だった。
  上記の固定パス契約に集約し、ReleaseChecks の階層は維持する。任意の descendant は許可しない。
- Run の既存 process handle 保持修正は維持。`ui-smoke.ps1` の準備／解析 helper、初回起動
  （button-helper 起動を含む）、AlwaysOnTop 再起動にも終了前の handle 保持を適用する。
  再起動の null ExitCode を整数 0 へ変換して成功と扱わない。
- 常駐版と共有する Remote pipe の起動拒否は環境注記として
  [検証記録](release-verification-records.md) に残す。
  この suite の入力・証拠は Remote IPC に依存しない。pipe 変更、retry、常駐版停止は追加しない。
- 今回は非対話の safety fake、Python analyzer／fixture／preflight、焦点 Rust、fmt、
  normal／portable check のみ。アプリ起動、ui-smoke、commit、独立レビューは行わない。
  初回 run を成功へ読み替えず、修正後の Phase 4 実測・採用確認は未実施。
  修正差分と検証証拠の引き継ぎ先は `target/F-phase4-fix-msg.txt`。

### Phase 4 seed の root 選択修正（2026-10-11）

- 利用者実行の `154647-a89c39d2` は最初の snapshot より先に `select_root`、
  `160117-cd52b366` は窓の公開後・identity の公開前に選択して失敗した。
  `160307-9c1116e4` は root に detached 専用の `host_incarnation` を要求して timeout。
  timeout 診断には実 root owner が既に存在し、27 frame の後に約29秒静止していた。
- root identity は main context serial / HWND / backend token。`host_incarnation` は常に absent。
  serializer の `host_ready` は `select_root` が使う実 identity の存在を表すので、
  全 case 共通の開始待機を `root_selectable(snapshot)`（root かつ host_ready）へ合わせる。
  snapshot の受動待機だけでよく、bootstrap repaint、偽 incarnation、identity の検証緩和は不要。
- `idle198-convergence.rhai` も同じ host_ready 契約を使う。`always-on-top.rhai` は選択前に
  操作・capture を行うため、即時 select の startup race の参考にはならない。
- 実 serializer による root / identity 未公開 / stale scalar / detached の回帰と、
  遅延公開まで wake せず実 recipe の bootstrap と select_root を実行する headless 回帰を追加。
  Rust の製品 plumbing と窓公開経路は変更しない。

後続の静的確認（実アプリの完走証拠ではない）:

| 対象 | 公開・待機の経路 |
| --- | --- |
| 共通 index settle | 選択後の Observe は fresh owner 検証と UI queue の wake を行い、実 index 状態を読む |
| seed cache / video pin / search | Open 後の Observe で folder / loading / index を待ち、通常 pin producer の保存を確認。Ctrl+G の受理と TextEdit focus 後に text event を送り、検索の query / done / searching / hits を確認 |
| static 2件 / video-pin-background | 同じ Open / settle を使い、pause 前に実 readiness を確認 |
| tray 2件 | close 前の実 loading / cache 不在と exact PID/HWND を確認。非表示後も update の早期 return より前に UI request が処理され、既存 request ID witness が成立するまで Observe を行う |
| perf 2件 | startup の many-folder を再 open せず、ready 後に navigation の実 Ctrl+Down と generation/path の変化を待つ。検索も seed と同じ通常入力経路 |
| optional first-ai | root 選択から通常 fullscreen を開き、表示済みの専用 host identity を待ってその viewport へ AI action を送る。Root 選択で Observe し、実 ready / backend を観測後、保存した同じ全画面 identity へ `FsClose`、Root 選択へ戻す。選択自体は Focus を送らない。必須8 sessionとは別の了承範囲。§1.483 修正後の実アプリ確認は未実行 |
| idle / evidence / exit | `ready.json` 後は既存の単一 interrupt wait と sampler 完了待ちだけで、Observe・UI command を送らない。計測完了後に evidence を読むための wake と通常 tray Quit を行う |

非対話検証と診断 portable の再準備は `target/F-phase4-fix2-msg.txt` へ記録する。
修正後の実 suite 完走・採用は利用者実行待ち。アプリ起動、ui-smoke、commit は行わない。

### §1.483 optional first-ai の入力宛先修正（2026-11-11）

状態: **実装済み・実アプリでの ReleaseChecks 未実行**。
ClaudeCode が読んだ v4.10.0 / v5.1.0 の run ログでは、AI action が `owner=root` へ Focus を
要求し、製品の main focus guard が全画面を閉じていた。実装担当も v5.1.0 の保存ログとコードを
照合した。first-ai が実 suite で PASS した証跡はまだない。

test-script に専用の `MainFullscreen` identity（main context serial・viewport ID・HWND・
backend token）を追加する。main が mounted、専用全画面 host が表示済みで、active detached や
detached 切替中ではない場合だけ公開する。`is_fullscreen` だけでは操作を始めず、実 backend
witness の公開も待つ。既存の focus 取得・actual pass owner 照合・stale 拒否をそのまま使い、
製品 guard と detached の述語／activation は変えない。

AI action と `FsClose` は最初に保存した同じ identity へ送る。両 action の ACK 後は Root を
選択する。Observe・evidence・quit の Root 要求を維持し、選択時には Focus を送らない。
途中で閉じた／再生成された host へ宛先を付け替えず、既存の明示失敗にする。
一般 Rhai API は増やさず、この台本内で既存の選択関数を使う。

簡素化: Root の意味を「現在の入力 viewport」へ変える案は既存の root 宛て操作を曖昧にするため
採らない。LegacyImplicit への退避・Focus を抑える特例 bool・guard 緩和も採らない。
新しい pending state や回復経路は追加しない。まれな失敗は既定の割り切り方針による。
非対話回帰で Focus 先、Root／fullscreen／Detached の排他、close／host 置換の stale、
AI／close 後の Root 復帰と capture を検査する。実アプリ／ui-smoke は今回起動しない。

実装担当の非対話検証（`fix-483-first-ai` の未コミット差分、2026-11-11）:

- `MSBUILDDISABLENODEREUSE=1`、`CARGO_BUILD_JOBS=1` で core check は
  `--features test-script` 有り／無しとも exit 0。
  [feature 有り](../target/483-check-test-script-retry.log)／[通常](../target/483-check-normal.log)。
- `cargo nextest run -p mimageviewer --lib --features test-script -E 'test(/main_fullscreen/) | test(/first_ai_actions/)'`:
  9 passed／exit 0（追加7件と既存2件）。[ログ](../target/483-tests-new-retry.log)。
  初回は8 passed／1 failed／exit 100。追加テストの child viewport の `RawInput.viewports` 登録漏れを
  修正した結果であり、製品実装は変更していない。[初回ログ](../target/483-tests-new.log)。
- `cargo nextest run -p mimageviewer --lib --features test-script -E 'test(/test_script/)'`:
  180 passed／exit 0。App adapter と既存 Detached 宛て回帰を含む。[ログ](../target/483-tests-test-script.log)。
- workspace 全体の `cargo fmt`（引数なし）、`cargo fmt --check`、`git diff --check` は exit 0。
- 初回 feature check は turbojpeg の MSBuild 並列24で exit 101（Rust 本体の検査に未到達）。
  同じ生成 project の単一ノード build が exit 0 となった後に上記 check を実行した。
  [初回ログ](../target/483-check-test-script.log)。製品／build 設定ファイルの回避変更はない。
- 独立 Sol / xhigh は設計・実装・fixture 修正を ACCEPT。lib 全件 gate は ClaudeCode 担当として未実行。
  通常 profile の確認 binary は test-script 専用変更の確認には使わず、今回 build-dev は実行していない。

### Phase 4 seed の pin 再ロード待機修正（2026-10-11）

- 利用者実行の `163355-92a422cd` は root 選択を通過し、193.566秒で video-pin 親の
  readiness timeout。line 38 の旧条件は、現在フォルダが生成親と一致し、keep の terminal
  状態／通常要求の終了／startup open 終了／初期索引終了が揃うことだった。
  failure screenshot は親へ移らず、pin 済み `video-child/pin-source.mp4` を表示している。
- Shell は3.962秒に動画サムネを生成し、4.012秒に通常 folder pin を保存、4.035秒には
  `src=pin` の再ロードを完了している。`qa/seed` の video-pin 保存証跡もある。
  `release_check_pin` は FFmpeg の capture → WebP encode → VideoPinDb 保存を成功確認してから
  folder pin を要求するため、この停止原因は生成動画／Shell の非対応や FFmpeg DLL 不足ではない。
  timeout 延長、fixture の代替画像、pin／cache 証拠の緩和は不要。
- pin の保存完了と、次の一覧操作を受理できる状態は異なる。通常 update の
  `consume_folder_thumb_pin_dirty` が子を再ロードし、sidecar 復元を開始する。
  その間の親 Open は `prepare_visible_install` の DocumentOpenBusy 拒否で採用されず、
  旧診断 API は void の `load_folder` 呼出し後に成功応答を返していた。
  親の sidecar／watch 開始はログにない。headless 回帰では同じ通常 consumer と物理 Open の
  採用拒否、復元完了後の成功を再現する。通常の生成フォルダは path classification を使わない。
- test-script 限定の `interaction_ready` は既存の一覧準備 owner、sidecar、document modal、
  folder refresh、folder/video pin dirty、当該 context の pin refresh を read-only に投影する。
  状態 owner の追加、dirty の診断側 drain、製品の再ロード変更は行わない。
  seed は pin 保存後に子の loading／index／interaction 完了を待ってから親を開く。
  Open は通常入口の admission 結果も確認し、拒否を成功応答にしない。

後続の静的確認（実 suite の完走証拠ではない）:

- 共通準備、全 Open 後の settle、検索完了、seed 保存と静止開始は interaction 完了も必須。
  cached seed は従来の kept target／catalog 証拠、動画 case は再起動後の cache read を維持する。
- tray は thumbnail 完了と interaction 完了を分離する。while-loading は通常要求が残る
  ready な一覧を閉じ、前の一覧が loading complete でも分類中には早期失敗／close しない。
  exact HWND/PID、cache 不在、close 世代、同一 request の source／cache／finalized 証拠は維持。
- perf は startup many-folder を再 open せず、Ctrl+Down 後に path／generation と復元完了を待つ。
  Ctrl+G と検索入力も直前の復元が完了した一覧から実行する。optional first-ai の追加 Open 後も
  loading／index／interaction 完了を待ってから通常 fullscreen／AI action へ進む。
- 実 seed branch を評価する回帰で、検索 helper 内の `SEARCH_TERM` が本 runner の Rhai 評価では
  未定義になることも確認した。生成定数への暗黙アクセスをやめ、seed／perf の呼出しから
  検索語と期待 hits を引数で渡す。query／実 hits の証拠と analyzer の一致検証は維持する。
- Observe による wake は ready.json より前の準備だけ。既存 pause／sampler の計測窓では
  command、Observe、repaint を追加しない。利用者報告では今回の foreground 干渉はなかった。

非対話検証と Rust 変更による診断 portable の再準備は `target/F-phase4-fix3-msg.txt` へ記録する。
アプリ／ui-smoke は実行せず、修正後の実 suite 完走は利用者実行待ち。

### Phase 4 static layout と sampler cadence 修正（2026-10-11）

利用者実行 `release-checks-20261010-171936-a4a68144` で seed-profile は PASS。
static-foreground は実 requested_px=281 と lifetime coverage 不足で SKIPPED。元の証跡・判定は保持する。

- DPI 証跡は 144（150%）。overlay は窓 1328×900 / 7 列だが Landscape16x9 だった。
  `compute_cell_size` はセル幅を floor、セル高を aspect 比で round し、`compute_display_px` は
  セル長辺×DPI を ceil する。この run の 281px は幅約187論理px×1.5 と一致する。
  元の§1.198の条件は縦長3:4で、同じ幅ならセル高249論理px×1.5 → 374px。
  fixture の static 前面・背面と seed-static を明示的 Portrait3x4 に揃える。
  281px から期待値を作り直すと整数decode回帰の条件を失うため、374±8 の実要求証明と
  request ID / key / generation の相関は維持する。違うDPI等で範囲外なら引き続き環境不成立。
  2026-11-22: サブ PC (96 DPI) で実要求 256 になったため、static と seed-static の窓・列数を DPI の表から選ぶ形にした (§11 の 3 回目)。
  表に無い DPI、作業領域に収まらない窓、前面と背面の大きさの不一致は、mIV の起動前に環境不成立にする。
- seed-profile は seed-static overlay で全 cache を通常 producer から作る。復元 profile に残る
  Always が runtime へ漏れないよう、static / video-pin / perf には Auto を明示する。
  tray 2ケースは既存の Off / 10列 / Landscape16x9 を維持し、perf も既存の7列 / Landscape16x9。
  cached と uncached の別ルート、停止後のcache有無証明、pin / 検索の証拠は維持する。
  fixture recipe を v3 にし、settings と manifest の検証・hash で変更内容を記録する。
- 測定UTC窓は 1791652840039–1791652855258。先頭サンプルは開始+19ms、末尾は終了+3ms。
  clock.json の session anchor 変換と35秒 worker sleep 内の包含も PASS であり、端点や時計変換の
  不具合ではない。14サンプルの途中の間隔が1147–1367msに達し、1100ms上限を超えた。
  sampler の250ms sleepに毎回の Get-CimInstance が加わっていた。
- sampler は最初に完全照合した process handle を保持し、測定中はその生存とnative HWNDを
  約250msごとに観測する。PIDの再取得はせず、開始前・終了後には同じ process へexe / start time /
  command line / data-dir の完全照合を行う。CPU / log 終点を終了後WMI照会より前に採る。
  最終sleepは残り測定時間で制限し、端点をnativeサンプルで挟む。アプリへの入力・repaintは追加しない。
  5 idleケースがこのsamplerを共有し、perfケースはsamplerを使わず従来のperf区間を使う。
- analyzer の100ms端点許容と1100ms最大間隔は変更しない。最大gapをmetricへ残し、端点不足と
  cadence不足の診断を分ける。今回の全サンプルは対象rootをforegroundとしており、利用者も
  foreground干渉なしと報告した。SKIPPEDをユーザー操作のせいとは扱わない。

非対話のfake sampler回帰で1.2秒WMI遅延を再現し、測定窓からの分離・handle保持・終了拒否・
既観測FAILの保持を確認する。非対話検証は `target/F-phase4-fix4-msg.txt` に記録する。
Rust変更はなく、診断portableは再buildしない。実アプリ／ui-smokeは実行せず、修正後の実測は利用者実行待ち。

### Phase 4 背面用窓への foreground handoff 修正（2026-10-11）

利用者実行 `release-checks-20261010-173802-495b0aad` は seed-profile と static-foreground が PASS。
static-background は SKIPPED。期待した背面用窓は runner PID 148312 が作った WinForms Form、
HWND 165683580。一方、約15秒の61サンプルすべては mIV PID 39676 / root HWND 57811440 を
foreground としていた。測定中に他アプリへ移った証跡はなく、利用者も他のGUI操作なしと報告した。

- runner は既に mIV をforegroundにした後で Form.Show / Activate を呼び、その成功を検証せず
  sampler を開始していた。Activate は非アクティブな呼出し元ではタイトル点滅になる場合があり、
  foreground移行を保証しない（[Microsoft の Form.Activate 仕様](https://learn.microsoft.com/en-us/dotnet/api/system.windows.forms.form.activate?view=netframework-4.8.1)）。
  旧runはAPI戻り値や準備時の実foregroundを保存していないため、拒否の厳密な時点は確定できない。
  ただし背面状態が成立したと見なして測定を始めた準備経路の欠陥は確認できる。
- Rhai recipe にrunner自身のPIDを生成リテラルとして渡す。static-background / video-pin-background
  の pause 準備で、現在のforegroundが観測済みのexact root HWND / app PIDであることを検査し、
  app側のRhai workerからrunnerのPIDだけへ AllowSetForegroundWindow を呼ぶ。
  [Microsoft の権限引渡しAPI](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-allowsetforegroundwindow)
  を使い、0 / 自PID / ASFW_ANYを拒否する。許可証拠をready.jsonとqa/foreground_grantへ保存する。
  セッションの固定exe/data/output検査とroot owner照合は維持する。
- runner はgrantのapp PID / root HWND / runner PID、実Form HWNDのownerを照合した後で
  Show / SetForegroundWindow を実行し、実foregroundのPID / HWNDがそのFormと一致した場合だけ
  samplerを起動する。背景準備のnative snapshotはbackground-ready.jsonへ保存する。
  保存済みgrantは現在のforegroundの証明にはならないため、ShowとSetForegroundWindowの各直前に
  現在のPID／HWNDを再取得し、exact rootまたは当該runner Formと一致する場合だけ操作する。
  別PID、同PIDの別窓、foregroundなしは環境不成立として止める。Show前の不一致は両操作を行わず、
  Show後に失われた場合もactivationを行わない。この再検証は測定開始前だけに限定する。
  OS拒否・別窓・別PIDなら引き続き環境不成立。ユーザー窓の操作、input queue接続、global grant、
  focus制限解除、測定中の再foreground化やretryは追加しない。
- samplerのUTC窓は1791653975685–1791653990687、Stopwatchは15.0046447秒で正常だった。
  completion.jsonには実sleep境界1791653965762–1791654000764も存在する。旧samplerは
  lifetime条件検証でthrowしたため、それを読み込む前にcatchへ移り、clock.jsonも生成しなかった。
  「UTC/sleep/Stopwatch boundaries」診断は独立した時計故障ではなく、保存を打ち切った結果。
  window条件の失敗を残したまま実completionを読み、clock変換・包含証拠を保存する。
  有効な時計だけでSKIPPEDをPASSへ変えず、独立に観測したCPU/logのFAILも維持する。
- video-pin-background は同じhandoffとrunner-owned HWNDの寿命検証を使う。両trayはgrantを
  行わず、既存のclose/witness/非表示lifetime条件を使うが、失敗時も独立した時計証拠を残す。
  perf 2ケースは背景窓・samplerを使わず、前ケースのFormを破棄して停止済みseedを復元し、
  新しいrootのforeground確認から始める。static-foregroundの条件・374±8の証明は変更しない。

native権限引渡しはready/sleepより前だけに行い、測定中のObserve / UI command / repaintは追加しない。
非対話fakeでgrant/owner/activation/実foregroundの拒否、およびwindow失敗と時計証拠の独立保存を検査する。
検証とRust変更に伴う診断portable再buildは `target/F-phase4-fix5-msg.txt` に記録する。
アプリ／ui-smokeは実行しない。修正後の実suite完走は利用者実行待ち。

### Phase 4 perf workload と cache seed layout 修正（2026-10-11）

利用者実行 `release-checks-20261010-180259-2c6143fc` は seed と5 idle全件 PASS。
perf-cached は実行約2.4秒で、Ctrl+Down x5の各 press/release・`input/grid_ctrl_nav`・DFS/apply、
Ctrl+G と固定検索語の Text 配送、期待hit集合・通常on_exit は成立していた。操作省略ではない。

- 初期 cached parent の generation=1 は245 target、cache_read=105、source=140。
  全 cache を Portrait3x4 の seed-static 一つで準備したため、横長 perf の keep 範囲を満たさなかった。
  fixture v4 の seed は `seed-profile`（Portrait/static、pin、index/search）と `seed-perf-cached`
  （Landscape、cached parent・navigation・追加load全フォルダー）に分ける。同じ隔離dataを引き継ぎ、
  各sessionの通常終了・flush・全意図folderのdurable seedを検査する。後者の停止済みcopyだけをcaseに復元する。
  static runtime は引き続きPortrait、video/perfはAuto、trayはOffを明示し、uncached/trayをseedで開かない。
- 既存512 child folderのうち先頭256個を各1回開く workload を両perf sessionに追加する。
  新しいダミーmedia、待ち時間による水増し、強制repaint、key repeatは使わない。
  各Openは既存通常load consumerを通し、read-only世代・場所・keep終端を待つ。
  stopped preflight に全load catalogを含め、cache/sourceをfull key・generation・request beginで各folder証明する。
  cachedは最初のproducerが実cache_readであることを要求し、後のwarm readで最初のsource missを隠さない。
  uncachedは別subtree・復元profileで各folderを一度だけ開き、warm再openへ変質させない。
  Ctrl+Down x5とCtrl+G/Text/期待hit集合・通常終了の要求は維持する。analyzerは256個の経路・世代・区間と
  全folder provenanceを追加検査し、描画n≥200、厳密な分母、raw pre_grid、全startup frameのgateを維持する。
- frame 1→2 の gap は丸め済みJSONL時刻で127ms（frame_gap計装126.666ms）、
  outer update 1.169ms、outside 126.197ms。最初のframeはindexer startup overlayの早期return、
  次frameは通常updateへ進んでいた。eframeの初回paint/native visibility確定・次frame配送を含む区間だが、
  この証拠だけではrenderer/OS待ちの内訳や根本原因を特定できない。`lf_scan`主成分や初回AIの証明が無く、
  既知分類には移さない。追加workloadで希釈・切り捨てず、再現すれば引き続き製品／性能FAILとする。
- perf-cachedが通常終了した後の性能判定FAIL（exit 1）でも、独立した復元profileでperf-uncachedの証拠を採る。
  cachedのFAILはcasesとsuite verdictに残す。環境だけのSKIPPED、異常process終了、先行idleの失敗は従来どおり停止する。

非対話検証・診断portable再buildの記録は `target/F-phase4-fix6-msg.txt` と
`target/F-phase4-fix6-evidence/`。アプリ／ui-smokeは実行せず、修正台本の自然な描画数と実suite完走は利用者実行待ち。

### Phase 4 停止済み catalog の WAL 読取とログ帰属修正（2026-10-11）

利用者実行 `release-checks-20261010-184021-8289cf9d` は seed-profile と seed-perf-cached が PASS。
後者の263 catalog（parent 1、navigation 6、load 256）のうち、parent は本体DBに245件、
261 catalog は各4件を保存済みだった。最後の `cached/folder-0256` は本体DBが0件、
53,592 byte のWALに正常commit済みの4件が残っていた。SQLiteによるWALを含む読取で4件を確認した。
通常on_exit・process終了を待ってからprofileをコピーする順序は正しく、早いコピーやseed漏れではない。
commitの永続化と本体DBへのcheckpointは別であり、process終了だけでは全catalogのcheckpointを保証しない。

- preflightの非空WAL一律拒否を修正する。停止済みDBとWALを使い捨てscratchへコピーし、
  SQLite自身の通常のWAL読取で保存済みキーを取得する。SHMはscratch内で再構築し、
  source profile／元の証跡のDB・WAL・SHMは一切変更しない。WALなしは従来のimmutable読取を維持する。
  不正・途中までのWAL形式は環境不成立として止める。stopped assertion、exact data path、
  marker、fixture path、reparse／traversal拒否は維持し、キーの生成やcache missの免除は行わない。
- static-foregroundはpreflightで止まり、一度も起動していなかった。そのlogはseed-perf-cachedと
  hashが完全一致する。case directoryの再利用ではなく、起動前にactiveDirを割り当てたためfinallyが
  復元profileのseed logを誤って保存していた。ログ帰属は実際のStart-Process成功後からarchive完了までに限定する。
  起動直後の失敗でも旧logを混入させないよう、次の起動直前に既にarchive済みのruntime log 2ファイルだけを
  隔離dataから取り除く。seedの元証跡、停止済みcopy、設定／cacheは変更しない。
  preflight stdout／stderrをcase内へ保存し、具体的な失敗理由をsuiteの環境不成立へ引き継ぐ。
- 5 idle、cached／uncached perfは毎回同じ停止済みseedを復元し、起動前に全528 folderのproofを読む。
  最後のcached WALを含む全256 loadと6 navigationの保存済みキー、および未読uncached／trayの不在を維持する。
  各caseの通常終了・archiveは復元より先で、起動後の失敗は当該caseのログだけを保存する。
  全キー・request／generation・最初のcache/source producer、tray backlog、測定境界、描画数、gap gateは変更しない。

実行済みの非対話検証と引き継ぎは `target/F-phase4-fix7-msg.txt` と `target/F-phase4-fix7-evidence/`。
Rustソースは変更しておらず、診断portableの再buildは行わない。アプリ／ui-smokeは実行していない。

## 10. Phase 4 確認と正規手順の採用（2026-10-11）

利用者が了承済みの確認runと4回の夜間runを踏まえ、ReleaseChecks suiteを採用すると明示した。
本節は保存済み証跡の確認と文書反映であり、新しいアプリ起動や再測定ではない。
CLAUDE Phase 2 9.6／9.7、idle正本、release運用、build/test手順、README索引、AGENTSの入口を
正規suiteへ揃えた。手動 `perf_smoke.ps1`／`perf_smoke.sh`／`check-idle-health.ps1` はfallback／診断に残す。

### 採用の実行証跡

各runは `target/ui-smoke/runs/` 配下。表のverdictは当時保存した `summary.json` の値を保持する。
夜間runの旧FAILを、分類変更後のPASSとして上書きしない。

| run directory | 保存済みsuite verdict／exit | case内訳と成立状況 |
| --- | --- | --- |
| `release-checks-20261010-185441-f521e6cd` | FAIL／1 | PASS 7（2 seed＋5 idle）、perf 2件FAIL。理由はframe 1→2の未知startup gapのみ |
| `release-checks-20261010-190214-b8bfc979` | FAIL／1 | 同上。seed／5 idleは全PASS、perfのFAIL理由は同じstartup gapのみ |
| `release-checks-20261010-190911-5db88aed` | FAIL／1 | 同上。seed／5 idleは全PASS、perfのFAIL理由は同じstartup gapのみ |
| `release-checks-20261010-193002-05e9ee9d` | FAIL／1 | 同上のstartup gap FAIL。追加でperf-uncachedに `slow update 154 lacks stage breakdown` の環境注記あり（122.071ms、分類変更後も証拠不足を保留） |
| `release-checks-20261011-021214-981a5c43` | FAIL／1 | seed-profileで `exact root foreground was not acquired`。seed FAIL 1／suite-preparation SKIPPED 1、後続未実施 |
| `release-checks-20261011-022136-2ae15cb6` | **PASS_WITH_WARNINGS／0（suite完了）** | **PASS 7、PASS_WITH_WARNINGS 2**。2 seed＋5 idle全PASS、両perfも完了。警告は `known-startup-first-frame` だけ、FAIL／環境エラーなし |

確認runのソースは `45a2be93586c7d4e2a833c461f0739b268d96c78`、
診断core SHA256は `69bf851fce892eca8b2bb1de136a43cf684387bf94c51681c1ac8f058f333e76`、
source fingerprintは `df0120b7cdfd11427522c1b331f4137ace8930f683ed47b3da7367cc19ebd3b5`。
release＋portable,test-script、fixture `release-checks-v4`、window 1328×900、idle case DPI 144（150%）。
CPU Intel Core Ultra 9 285、GPU Intel Graphics／NVIDIA GeForce RTX 4090、Windows 10.0.26300.0。
各perfは256/256 folder-load、Ctrl+Down 5/5、固定検索完了、未知100ms超0件、100ms超update 0件。
cachedはdrawn 300/301が16ms未満（99.67%）、raw pre-grid p95 0.08957ms、
uncachedは301/302（99.67%）、p95 0.09633ms。既知startup gapはcached **109ms**、uncached **125ms**、
いずれも測定操作前のframe 1→2、§5の500ms上限内。段別内訳不足はこの確認runでは再発していない。
この同一PC／fixtureの測定を他環境のbaselineやdrawn比率のhard gateにはしない。

### foreground失敗後の再試行

`021214-981a5c43` は利用者報告で約7.5分のbuild中に他窓が前面にあり、seed-profileのexact rootを
取得できず停止した。失敗runのverdict・logを保持し、後続caseを実施済み扱いにしない。
同一ソースの診断artifactを使い、環境を整えて利用者が `-SkipBuild` 付きの新run
`022136-2ae15cb6` を実行した。自動retryやforeground保護の解除による成功ではない。
今後は開始前に他アプリ窓を最小化し、build待ちを含め完了までPCに触れないことを正規手順に明記する。

### 採用の範囲と維持する条件

今回の利用者判断は、毎リリースのidle／perf確認手順としての採用。
§8 step 4で求めたtray両ケースの**同一suite fixture／計装による旧版FAIL・修正版PASS比較**は、
これらのrunがすべて修正版なので新たに確認したとは書かない。§9の過去の再現記録と区別し、
追加の比較証拠は別途残す。採用を出荷許可、配布版の厳密性能、full gateや§1.197全体の完了に読み替えない。
UI／I/O変更版の実データ、実タイトルバー[×]／tray復帰、変更したnative入力・IME・DPI等の
手動確認は§7のまま。AI／GPU変更版は `-IncludeFirstAi` を明示し、未実施を記録する。
閾値・証跡必須条件は緩和しない。foreground失敗や段別内訳不足を隠さず、FAIL／SKIPPED／警告を残す。
エージェントの明示実行了承、normal-profile起動禁止、使い捨てportableと実設定保護も維持する。

<a id="relcheck-subpc-kit"></a>

## 11. サブPC向けキット（2026-11-21）

利用者決定 (2026-11-21): 次回から、公開前に ReleaseChecks をサブ PC で流す。メイン PC では診断 portable の
build (約 7.5 分) の直後に計測が急に始まり、その間 PC に触れなくなるため。運用の手順は
[リリース手順チェックリスト](release-checklist.md) 9.6、サブ PC への依頼文は [雛形](subpc-release-checks-brief.md)。
本節はキットの仕組みと、照合で何を担保しているかの正本。サブ PC で流すことは手順の決定であって常設の実行了承ではなく、
毎回の了承は [実行確認](interactive-release-verification.md) の「サブ PC のキットで流す ReleaseChecks」に従う。

### 簡素化の検討

- **サブ PC ではビルドしない**。サブ PC には git・cargo・ソースツリーが無い (VS / Build Tools も無い)。
  build はメイン PC で済ませ、検証済みの成果物と scripts を 1 つのフォルダ (キット) にまとめて渡す。
  サブ PC 側の手順は「コピー → 事前確認 → 本番 → 結果を戻す」の 1 本道にし、途中の分岐を作らない。
- **suite は作り直さない**。キットの root を repository root と同じ形 (`scripts\`、`target\portable-smoke-package\`) にし、
  今の `ui-smoke.ps1 -Scenario ReleaseChecks` をそのまま `-FromKit` 付きで流す。変わるのは
  「期待するソース指紋をどこから得るか」と「FFmpeg の場所」と「build しない」の 3 点だけ。
  閾値・9 ケース (7 idle + 2 perf)・タイムアウト・seed 復元・marker / exe hash / PID / HWND / foreground の照合は同じ。
- **再試行・回復の仕組みは足さない**。コピーの途中の失敗・照合の不一致・前面が取れない、はどれも止めて報告する。
  キットは作り直せばよい (まれな失敗は割り切り、CLAUDE.md の既定)。

### ソース指紋をサブ PC でどう照合するか

repository 経路は `build-portable.ps1` の `Get-MivSourceFingerprint` (git で列挙したソースの SHA-256) を計算し、
診断 artifact の `.test-script-build.json` の値と照合する。サブ PC では計算できないので、次の 2 段で担保する。

1. **作成時 (メイン PC、`New-ReleaseCheckKit.ps1`)**: artifact を作ったソースツリー (`-ArtifactRepo`、既定はこの repository) で
   実際に指紋を計算し、package の manifest と 5 本の exe の hash を `Assert-SmokeBuildManifest` で照合する。
   古い artifact ならここで止まる。指紋の対象のソース、取り込む `scripts/build-portable.ps1`、キットに入れる `scripts/` は、
   すべてコミット済み・clean を求める (未コミットの変更を含むキットは作らない)。
   指紋の元の一覧 (`path<TAB>sha256` の行) を `source-fingerprint-records.txt` に書く。このファイルのバイト列の SHA-256 が指紋そのもの。
2. **実行時 (サブ PC、`Assert-ReleaseCheckKit`)**: `release-check-kit.json` に記録した全ファイルの相対 path・SHA-256・size と、
   実際のキットの中身を完全一致で照合する (欠け・余分・改変のどれも拒否)。json 自体の hash は `release-check-kit.sha256`、
   records の hash は json の指紋、package の manifest は json に写した manifest と照合する。キットの root に `.git` があれば拒否する
   (repository で `-FromKit` を使って git の照合を飛ばさないため)。

これは取り違え (古いキット・別のソースの artifact・途中で書き換わったファイル) を防ぐためのもので、改ざんに対する署名ではない。
作成時に表示した json の SHA-256 を依頼文とリリース記録に写し、サブ PC ではコピー後にその値を確かめる。

照合の時点: `Run.ps1` の preflight (build・fixture 生成・run フォルダ作成より前) と prepare の後に全量照合。
各セッションの前は今までどおり artifact の照合 (marker・manifest・5 本の exe の hash) をする。
sampler は測定準備の 35 秒の待ちの中で動くので、kit モードでは全量を再ハッシュせず、json・records・package manifest の軽い照合だけにする。

実行時に作られるもの (`target\portable-smoke\`、`target\ui-smoke\`) は照合から外す。Python の `__pycache__` / `*.pyc` は外さず、
あれば拒否する (検証していないバイトコードが読み込まれ得るため)。suite は `PYTHONDONTWRITEBYTECODE=1` で動かし、生成させない。

### キットの中身

```
<kit>\release-check-kit.json          kit_id、作成日時、scripts と artifact のコミット、指紋、artifact manifest、FFmpeg の版、全ファイルの一覧
<kit>\release-check-kit.sha256        上の json の SHA-256
<kit>\source-fingerprint-records.txt  指紋の元の一覧 (LF 区切り、UTF-8 BOM なし、末尾改行なし)
<kit>\scripts\...                     コミット済みの scripts 一式 (__pycache__ を除く)
<kit>\target\portable-smoke-package\  診断 portable (data を除く)
<kit>\tools\ffmpeg\                   fixture 生成用の FFmpeg CLI (メイン PC の PATH のもの、同じフォルダの DLL も)
```

既定の出力先は `C:\home\mimageviewer-subpc\relcheck\relcheck-<artifact の HEAD 先頭 9 桁>-<UTC 日時>\`。
scripts と artifact のコミットは別にできる (例: 公開済みタグの artifact を、後から足した scripts で流す)。その場合は両方が記録に出る。

### キットを置く場所 (ビルドした root と同じ path)

試験用ビルド (`test-script`) は、`--test-evidence-dir` が「**ビルドしたときの repository root** の
`target\ui-smoke\runs\<run>\<case>`」であることを確かめる (`src/test_script/release_checks.rs` の `isolated_context` が
`env!("CARGO_MANIFEST_DIR")` を `evidence_path::validate_directory` に渡す)。そのため診断 artifact は、
ビルドした場所と同じ絶対 path の root に置かれたときだけ動く。違う path では seed-profile が
`evidence directory must be below <ビルドした root>\target\ui-smoke\runs` で exit 2 になる
(2026-11-21 の初回実行で、サブ PC 担当が観測。下の「実行記録」)。

対処 (製品コードは変えない):

- 診断 portable は、両方の PC に作れる中立の path の専用 worktree **`C:\miv-relcheck\root`** でビルドする。
  サブ PC は C: しか無く、`C:\home\mimageviewer` はサブ PC 担当の作業フォルダとして使用中なので、メイン PC の
  repository と同じ path は使えない (2026-11-21、サブ PC 担当の回答)。
- キットの json に `artifact.build_root` (ビルドした root) を記録し、作成時に exe へその path が埋め込まれていることを確かめる。
  この検査は exe のバイト列への部分一致で、`...\root` と `...\root-v550` のような前方一致の取り違えは見分けない
  (独立レビューの指摘)。起きるのは、別の worktree でビルドした package を手でコピーして持ち込んだときだけで、そのときも
  本番が証拠フォルダの検査で止まるだけで誤った計測にはならないので、仕組みは足さない (まれな失敗は割り切り)。
  手順では、診断 portable を別の worktree からコピーしないことを決まりにする。
- サブ PC ではキットを `build_root` と同じ path に置く。`Run.ps1 -FromKit`・sampler・`Test-SubPcEnvironment.ps1` は
  キットの root が `build_root` と一致しなければ、mIV を起動する前に止まる (`Assert-ReleaseCheckKitRunRoot`)。
  メイン PC の保管場所 (`C:\home\mimageviewer-subpc\relcheck\<kit-id>\`) と結果の受け取りには、この一致を求めない。

検討して採らなかった案: 試験用ビルドの検査を「実行中の exe の場所から root を求める」形に変える
(`validate_layout` は既に exe の位置から `target` を求めている)。キットをどこにでも置けるようになり、専用 worktree も要らなくなるが、
試験用の安全検査を変える Rust の変更で、公開済みの版 (v5.5.0 のタグのソース) には使えない。必要になったら別項目で検討する。

### サブ PC: 事前確認と本番

`Test-SubPcEnvironment.ps1` は mIV を起動せず、キット照合・Python 3.10 以上・キットの FFmpeg・入力 desktop の一致 (`CheckDesktop`) を確かめ、
suite と同じ前面の操作を使い捨ての窓 2 つで再現する: runner が子プロセスの窓を `SetForegroundWindow` で前面にし、
子が runner に `AllowSetForegroundWindow` を出した後、runner の窓を `Set-ReleaseCheckBackgroundForeground` で前面にする。
キー入力・マウス入力は送らない。結果 (READY / NOT_READY、RDP セッションか、画面、DPI、GPU、観測した前面の PID / HWND / class) を
`target\ui-smoke\env-probe.json` に書く。READY = exit 0、NOT_READY = exit 2。

メイン PC では、ClaudeCode のツールの裏のプロセスから流した suite は前面を取れずに止まり、ターミナル パネルから流すと成り立った
(2026-11-17 の記録)。サブ PC でも事前確認と本番はターミナル パネルから流す。画面操作をしないので、サブ PC の
「mIV と Claude アプリを別の仮想デスクトップに置く」決まり (画面操作のときにパネルと重ならないため) は使わない。

前面の条件がサブ PC の RDP セッションで成り立つかは、初回の事前確認の結果で記録する (下の「実行記録」)。
成り立たないときは回避策を足さずに止め、観測をもとに代わりの経路 (サブ PC の前で利用者がターミナルから流す、など) を利用者と決める。

### メイン PC: 結果の受け取り (読み取りだけ)

サブ PC から run フォルダを `C:\home\mimageviewer-subpc\relcheck\<kit-id>-results\` へ戻してもらい (キットの中へは足さない)、

```powershell
.\scripts\relcheck-kit\Receive-ReleaseCheckResult.ps1 -Kit C:\home\mimageviewer-subpc\relcheck\<kit-id> -Result C:\home\mimageviewer-subpc\relcheck\<kit-id>-results\<run-id>
```

キットが作成時のままであること、`suite-input.json` と `summary.json` の kit ID・manifest hash・core hash・指紋がキットと一致すること、
verdict と終了コードの対応、`release-record.md` の中身が `summary.json` から生成し直したものと一致すること (別 run の記録の取り違え) を確かめる。終了コードは summary の 0 (PASS / PASS_WITH_WARNINGS)・
1 (FAIL)・2 (SKIPPED) をそのまま返し、受け取りの不成立 (キット違い・JSON の欠け) は 3。再解析・再実行はしない。

### 数値の扱い

`release-record.md` の「実行:」の行に、実行場所 (サブ PC のキット / repository)・キット ID・画面・RDP セッションかが出る。
サブ PC (RTX 4060 Ti、1920×1080、RDP セッション) の値は、サブ PC の記録どうしでだけ比べ、メイン PC の記録とは比べない。
閾値と判定はどちらも同じで、サブ PC 向けに緩めない。

### 実行記録

実行時の観測は、どれもサブ PC 担当 (Remote Control の「mImageViewer 実機確認」セッション) の報告による。
メイン PC 側で確かめたのは、戻ったファイルの中身と照合スクリプトの結果。

**1 回目 (2026-11-21、キット `relcheck-36d603f3e-20261121-072741`、artifact v5.5.0 `36d603f3e`、scripts `6cdca2e7f`)**
利用者の了承 2026-11-21 19:51 (事前確認 1 回と本番 1 回、再試行なし)。

- 事前確認: READY (exit 0)。RDP セッション、画面 1920×1080、96 dpi、GPU は Microsoft Remote Display Adapter / NVIDIA GeForce RTX 4060 Ti、
  CPU i5-13600T、Python 3.13.5、キットの FFmpeg 9.0.2。ターミナル パネルから流し、子の窓は 1 回目の試行で前面になり、runner の窓へも前面が戻った。
  → サブ PC の RDP セッションでも、ターミナル パネルから流せば前面の条件は成り立つ。
- 本番: SKIPPED (exit 2、約 1 分)。seed-profile が `error: evidence directory must be below G:\home\mimageviewer-relcheck-v550\target\ui-smoke\runs`
  で exit 2 になり、7 ケースは走っていない。原因は上の「キットを置く場所」(キットを `C:\miv-relcheck\<kit-id>` に置いていた)。
- 戻った run `release-checks-20261121-105500-f3e36aec` を、そのキットの `Receive-ReleaseCheckResult.ps1` で照合: `Verdict: SKIPPED`、exit 2
  (キット・summary・記録の対応は成立)。
- 手順との違い: ターミナル パネルのツールでは `$LASTEXITCODE` を打てず、担当が終了コードを表示する wrapper をキットの外に置いて流した。
  → キットに `Run-SubPcProbe.cmd` / `Run-SubPcSuite.cmd` を入れた。

**2 回目 (2026-11-21、キット `relcheck-36d603f3e-20261121-112513`、`C:\miv-relcheck\root` に配置、scripts `8911483c8`)**
利用者の了承 2026-11-21 22:11 (事前確認 1 回と本番 1 回、再試行なし)。

- 事前確認: NOT_READY (exit 2)。キット・Python・FFmpeg・desktop の照合はすべて成立。子の窓への `SetForegroundWindow` が 20 秒 (180 回) 通らず、
  前面は pid 988 (dwm) の class `Ghost` の窓のままだった。サブ PC 担当の見立て: 応答しなくなった「設定」アプリ (SystemSettings、Responding=False) の
  身代わりの Ghost 窓が前面に居座った (確かめてはいない)。本番は流していない。
- 事前確認が、mIV を起動する前に前面の不成立を見つけて止めた (設計どおり)。前面を奪う窓が残っているときは、その窓を閉じるかどうかを
  利用者が決めてから流し直す。エージェントが利用者の起動したアプリを閉じない。

**2 回目の流し直し (2026-11-21 22:32、同じキット)**
利用者の了承 2026-11-21 22:27 (「閉じて流し直す」)。「設定」を閉じる操作はサブ PC 担当のセッションの権限の判定で拒否され、実行していない。
利用者がサブ PC の画面を見て「設定」の窓は出ていないと確かめた後、閉じずに事前確認から続けた。

- 事前確認: READY (exit 0)。「設定」は応答なしのまま残っていたが、前面はタスクバー (explorer) で、子の窓は 95 回目 (約 10.5 秒) で前面になった。
- 本番: SKIPPED (exit 2)。seed-profile の mIV は正常に終了 (exit 0) したが、seed の検査が `seed search expected hit set not proven` で止めた。7 ケースは走っていない。
  戻った run `release-checks-20261121-133240-8c61f7c7` は `Receive-ReleaseCheckResult.ps1` で SKIPPED / exit 2 と照合。
- 原因 (設計担当がコードで確認): メタデータ検索は結果の束を評価値の付与の worker に回してから一覧に入れ、完了の印 `done` は束とは別の
  `Done` イベントで先に立つ。製品側は「付与済みの束 = 送った束」を完了の条件にしている (`reconcile_completed_drill`) が、
  試験用の観測 (`src/app/release_checks.rs` の `search_done` / `search_searching`) と台本 (`release-checks.rhai` の `search`) はそれを見ていない。
  台本は完了の印の直後の空の一覧を読み取った (証拠: 台本の読み取りは 4.046 秒で 0 件、同じ回の seed の記録は 4.108 秒で 3 件)。
  起きるのは誤った SKIPPED だけで、誤った PASS にはならない。メイン PC では worker が速く、表に出ていなかったと見ている (未確認)。
- ここまでで、サブ PC での置き場所・前面・Python・FFmpeg・seed の起動と正常終了は成立した。

**検索の完了判定の修正 (2026-11-22、`30dbcfc43`)**
統括の判断: 待ち時間の上乗せではなく、製品の完了条件をそのまま観測に出して台本が待つ。v5.5.0 は流し直さず、v5.5.1 の ReleaseChecks で代える。

- `reconcile_completed_drill` の前提を `GlobalSearchState::metadata_results_settled()` に切り出し (挙動不変)、観測の `search_results_settled` として出した。
  台本の `search()` と seed の記録はそれを待つ。perf の 2 ケースも同じ `search()` を通る。View の準備要求 (`in_flight`) は含めない
  (一覧の中身ではなく表示の準備のため)。ほかに検索の完了を `done` だけで見る台本・解析は無かった。
- テストは hold で `Done` の後・最後の `RatedBatch` の前を作り、settled が偽で一覧が空、採用後に真で埋まることを確かめる。
  Sol / xhigh の独立レビューは ACCEPT (製品の条件が前と同じ意味であることを含む)。
- 診断 artifact は、配布ビルドの入力 `aa6f06685` にこの修正を載せた `c54ecfd7e` から作る (`C:\miv-relcheck\root`、detached)。
  違いは test-script feature の中の観測と台本、それに製品の完了条件の関数への切り出し。配布物には切り出しを含まない。

**3 回目 (2026-11-22 07:07、キット `relcheck-c54ecfd7e-20261121-171651`、artifact `c54ecfd7e`、scripts `30dbcfc43`)**
利用者の了承 2026-11-21 22:33 (事前確認 1 回と本番 1 回、再試行なし)。夜間試験の時間枠を避けて 07:00 以降に送った。

- 事前確認: READY (exit 0)。前面化は 1 回目で成功 (272 ms)。
- 本番: SKIPPED (exit 2、約 3 分)。seed-profile・seed-perf-cached は PASS (検索の 3 件も入り、上の修正が効いた)。static-foreground が
  `static actual requested pixels outside 374±8 regression range [366,382]` (実要求 256) で環境不成立になり、後の 6 ケースは走っていない。
  戻った run `release-checks-20261121-220921-45d79cbd` は `Receive-ReleaseCheckResult.ps1` で SKIPPED / exit 2 と照合。
- 原因 (設計担当がコードで確認): 374 は 150% DPI (144) で、窓 1328×900・7 列・縦長 3:4 のセル 187×249 論理 px × 1.5 から来る値
  (上の §1.198 の節)。サブ PC は 96 DPI なので 249 になり、`compute_display_px` の下限 256 に切り上げられた。
  DPI に依存する判定は static の前面・背面の 2 ケースだけ。

**static の窓・列数を DPI の表から選ぶ修正 (2026-11-22、`ba843eaec` + `8f580f973`)**
統括の判断: 374±8 の判定と 884×444 の画像を使う条件は変えず、表に無い DPI は今どおり環境不成立。製品コードに触れない。

- 表 `scripts/release_check_geometry.json` (読むのは `release_check_geometry.py`・fixture の生成・Run.ps1・Support.ps1・解析):
  144 DPI は 1328×900・7 列 (今までと同じ)、96 DPI は 1420×900・5 列。96 DPI の値の根拠: `compute_cell_size` の avail_w は
  CentralPanel の左右の余白 8 論理 px ずつを引いた幅で、スクロールバーの配置前に計算される。floor((1420 − 16) / 5) = 280、
  高さ round(280 × 4/3) = 373 → 要求 373 px。144 DPI の 1328 幅・7 列で 187 → 374 になるのと同じ計算。
- 事前確認 (`Test-SubPcEnvironment.ps1`) と Run.ps1 の preflight で、mIV の起動前に次を確かめ、外れたら環境不成立:
  表に DPI があること、製品が `--window-size` のときに窓を置く位置 (論理 60,40、`src/lib.rs`) と装飾込みの外形の矩形が
  作業領域 (タスクバーを除く) に収まること、static の前面と背面が表の同じ行を使うこと。
  実行時と背面化の後 (Sampler.ps1) も、実際の窓の DPI・client size・矩形を照合する。
- Sol / xhigh の独立レビュー: 1 回目は起動位置を考慮していない P2 で REVISE、直した後は ACCEPT。
- 診断 artifact は作り直していない。source fingerprint の対象 (`src`・`crates`・`vendor`・`assets`・`Cargo.*` 等) に `scripts/` は入らず、
  台本と fixture の生成は実行時にキットの `scripts\` から読むので、作り直しても `c54ecfd7e` と同じになるため。
  キットだけを作り直した: `relcheck-c54ecfd7e-20261121-225440` (manifest SHA-256 `bd459b91b993811938f7e97a6894909308e6ed64fd9c567d65fe190b0ef38c3f`、
  scripts `8f580f973`、artifact `c54ecfd7e`)。流し直しは利用者の了承待ち。

**4 回目 (2026-11-22 09:23、キット `relcheck-c54ecfd7e-20261121-225440`、artifact `c54ecfd7e`、scripts `8f580f973`)**
利用者の了承 2026-11-22 09:20 頃 (「ReleaseCheckをサブPCで実行をお願いします。」、事前確認 1 回と本番 1 回)。

- 事前確認: READY (exit 0)。96 DPI の行 (1420×900・5 列) を選び、装飾込みの外形 [60,40,1496,979] は作業領域 [0,0,1920,1032] に収まった。
  前面化は 1 回目で成功 (275 ms)。
- 本番: FAIL (exit 1、約 1.5 分)。seed-profile の台本が `environment: exact root foreground was not acquired` で止まり、
  7 ケースは走っていない。戻った run `release-checks-20261122-002308-42a02bd8` は `Receive-ReleaseCheckResult.ps1` で FAIL / exit 1 と照合。
- 表の修正は効いていた: seed の static の overlay は `display_px = 373` (3 回目は 256)。窓の client 1420×900・DPI 96 も表どおり。
- ログから分かること (mIV のログ): 1.51 秒の focus 要求の時点では前面 (`has_focus=true`)。runner も前面を確かめてから先へ進んだ。
  video-pin の操作は 3.68 秒まで進み、続く `search()` の最初の `focused()` で、root の `focused` が 20 秒間偽のままだった。
  その間に前面を取った窓は、mIV のログにも runner の記録にも残っていない (seed のあいだ runner は前面を記録しない)。
  サブ PC 担当が並行して動かしていたのは、ファイルの有無を 15 秒ごとに見る待機の命令だけ (3 回目も同じで、そのときは seed が通った)。
- 試験側の問題 (設計担当がコードで確認): 上の「foreground と無操作区間」の節は、前面が取れないときを SKIPPED (環境不成立) と決めている。
  ところが台本の `fail("environment: ...")` は、test-script の runtime では ScriptFailure (exit 1) になる。
  Rhai から EnvironmentFailure (exit 2) を出す手段が無く、`Support.ps1` の `New-ReleaseCheckProcessExitResult` は exit 1 を FAIL にする。
  そのため、環境の不成立が FAIL として数えられた。製品の不具合を示す記録ではない。

**前面の窓の記録と、前面の待ちの失敗の分類 (2026-11-22、`9a7b711b4`)**
統括の判断: 環境不成立 (exit 2) にするのは、失敗した時点の前面が mIV 以外のプロセスだと runner の記録で示せる場合だけ。
root の `focused` が偽のままになる原因は mIV 自身のこともある (mIV の別の窓・popup・ダイアログが前面を取った、mIV が応答しなくなった)。
何でも環境不成立にすると、製品の退行が SKIPPED に隠れる。分け方は台本の文言ではなく runner の証拠で決める。前面の取り直しはしない。

- 台本の前面の待ち (`focused()` と、Ctrl+G の後に検索欄がフォーカスを得る待ち) は、失敗すると test-script の関数が
  `foreground-wait-failure.json` (pid・root の HWND・待ちの種類・待ちの開始と失敗の unix ms) を書き、今までどおり ScriptFailure (exit 1) で終わる。
  前面に依存しない 3 か所 (検索の完了・索引の完了・perf の開始フォルダの照合) は、記録があっても FAIL のまま
  (文言の `environment:` も外した。前面が他のプロセスでも、これらが終わらないのは前面のせいではないため)。
- runner は各セッションの主ループで `foreground-timeline.jsonl` に前面の窓を書く (変化したときと 500 ms ごと)。1 行に、前面の HWND・pid・
  exe 名・class、mIV の子孫プロセスか、Ghost 窓なら元の窓 (`HungWindowFromGhostWindow`) の pid・exe 名、mIV の root の生存・可視・最小化・
  応答 (`IsHungAppWindow`)。窓のタイトルは取らない (公開される記録に利用者の他アプリのタイトルを載せないため。`GetWindowText` は
  WM_GETTEXT を送るので使わない)。測定区間 (sampler の内側) では書かない。
- 分類は `scripts/release_check_foreground.py` の 1 か所だけ。process exit 1 で `foreground-wait-failure.json` があるときに限って判定し、
  次の全部が成り立つときだけ SKIPPED (exit 2) にする:
  - 記録の pid と root の HWND が、試験対象の mIV と一致する。
  - 待ちの開始より前と失敗より後の行で区間の両端を挟み、行の間隔がどこも 1500 ms 以下。
  - その区間の全部の行で、前面が mIV の pid でも、その子孫でも、root でもない。Ghost 窓なら持ち主が dwm で、元の窓が mIV・子孫・root でない。
  - 全部の行で mIV の root が生きていて、見えていて、最小化でなく、応答している。
  - どれか 1 つでも外れる、記録が読めない、前面の持ち主を特定できない、のどれでも FAIL (exit 1)。
  判定の理由・区間・行数・前面の exe 名と class は、そのケースの失敗の文として `release-record.md` にそのまま出る。
  実プロセスの exit 1 も証拠に残す。
- runner が最初の前面を 20 秒取れない場合 (`Exact root foreground unavailable within 20 seconds.`) は、今までどおり suite-preparation の
  SKIPPED。今回は変えていない。
- サブ PC での手順: 本番のあいだ、サブ PC 担当は待機の命令 (ファイルの有無を一定間隔で見る等) も流さない。終わりはターミナル パネルの
  表示を 1 回読むだけにする (4 回目で前面を奪ったのがこの命令だという証拠は無く、見立て)。
- Sol / xhigh の独立レビュー: 指摘なしで ACCEPT (製品の退行を SKIPPED に隠さない観点を含む)。
- 診断 artifact は `src/` に触れたので作り直した: `aa6f06685` + `30dbcfc43` + `9a7b711b4` の `src/` の変更 = `99c0eea48`
  (`C:\miv-relcheck\root`、detached)。配布物との違いは test-script feature の中の観測・記録・台本と、製品の完了条件の関数への切り出し (挙動不変)。

**5 回目 (2026-11-22 11:37、キット `relcheck-99c0eea48-20261122-014708`、artifact `99c0eea48`、scripts `161000679`)**
利用者の了承 2026-11-22 10:51 頃 (「サブPCでは先程の834を今実行中のようです。その後にできればとおもいます。」、事前確認 1 回と本番 1 回)。
サブ PC 担当は本番のあいだ、シェルの命令を流さず、ターミナル パネルを読むだけにした。

- 事前確認: READY (exit 0)。前面化は 1 回目で成功 (273 ms)。
- 本番: FAIL (exit 1)。seed-profile・seed-perf-cached・static-foreground は PASS (static-foreground の要求 373 px、CPU 0.0104 コア、
  idle の frames 0)。5 番目の static-background が、待機の入口 (`release_check_pause`) で止まった。そこでは、背面用の窓へ前面を渡す前提として
  前面 = root を確かめる。ところが `environment: exact root foreground / runner grant identity mismatch` で ScriptFailure になった。後の 5 ケースは未実行。
  戻った run `release-checks-20261122-023742-299451f6` は `Receive-ReleaseCheckResult.ps1` で FAIL / exit 1 と照合。
- 前面の記録から分かること (`static-background/foreground-timeline.jsonl`): 起動後 1.03 秒の行では、前面は mIV の root (class `Window Class`)。
  1.58 秒の行から失敗まで、前面は同じ mIV のプロセスの `Winit Thread Event Target` の窓。mIV 以外のプロセスが前面を取った行は無い。
  分類は規則どおり FAIL。static-foreground でも、測定の後 (起動後約 38 秒、終了の手前) に同じ窓へ前面が移っている。
- 試験側の欠陥 (設計担当が記録とコードで確認): runner は root を `Process.MainWindowHandle` で見ている。記録の `root_hwnd` の列は、
  静止画の 2 ケースとも `Winit Thread Event Target` の窓 (winit が作る、見える扱いの layered popup) を指していた。
  そのため記録の root の状態の列は、本当の root ではなく別の窓のもの。runner の最初の前面化 (`SetForegroundWindow(MainWindowHandle)`) も、
  同じ取り違えの影響を受けうる。
- 前面が mIV の中で root から別の窓へ移った理由は、まだ分からない (mIV のログに前面の操作の記録は無い)。4 回目の seed の失敗と
  同じ原因かも分からない (4 回目には前面の記録が無い)。

**runner の root の特定の修正 (2026-11-22、`3f60030ce`)**
統括の判断: runner の root は、試験対象の mIV が test-script から知らせる HWND を使う。メイン PC で mIV の窓を出す試験はまだしない。

- 見立て (設計担当がコードで確認。前面化の宛先そのものの記録は無く、推定): winit 0.30.13 はスレッドの event target 窓を
  `WS_EX_NOACTIVATE|WS_EX_TRANSPARENT|WS_EX_LAYERED|WS_EX_TOOLWINDOW` で作り、style を `WS_VISIBLE|WS_POPUP` にする。持ち主は無い。
  .NET Framework の `Process.MainWindowHandle` は、持ち主が無く見えている最初の top-level 窓を選び、`Refresh()` のたびに選び直す。
  そのため、この窓を返すことがある。runner は前面を確かめるまで `SetForegroundWindow(MainWindowHandle)` を繰り返すので、
  event target 窓へ前面化を要求していた時間がありえる。winit の `focus_window` / `force_window_active` は本物の窓を対象にしていて、
  mIV のコードにこの窓へ前面を動かす処理は見当たらない (製品側の原因は見つかっていない)。4 回目の seed の失敗も同じ経路だった可能性があるが、
  記録が無く確かめられない。
- 修正: 台本が `select_root()` の直後 (最初の索引待ちより前) に `release_check_publish_root()` で `root-window.json` (pid・root の HWND) を
  原子的に書く。値は test-script が選んだ root (context 0) の identity から取る。runner は、これが出るまで前面化をしない。
  出たら pid と HWND の持ち主を照合し、その HWND だけを前面化・幾何の照合・前面の記録・sampler に使う。
  ready.json の root と食い違えば FAIL (試験対象が root を取り替えた場合を環境不成立に隠さない)。ReleaseChecks の経路から `MainWindowHandle` は無くなった。
  公開前の記録の行は root=0 で、分類では SKIPPED の材料にならない。
- 同じ使い方は `scripts/ui-smoke.ps1` (1916 行付近) と `scripts/page-turn-smoke.ps1` (174 行付近) にも残っている。ReleaseChecks の範囲外なので直していない。
- Sol / xhigh の独立レビュー: 指摘なしで ACCEPT。前面化の宛先そのものは旧記録では直接証明できない、という注記つき。
- 診断 artifact を作り直した: `99c0eea48` + `3f60030ce` の `src/` の変更 = `fd6f3abf4` (`C:\miv-relcheck\root`、detached)。

**6 回目 (2026-11-22 13:28、キット `relcheck-fd6f3abf4-20261122-035048`、artifact `fd6f3abf4`、scripts `e908d672f`)**
利用者の了承 2026-11-22 12:57 頃 (「サブPCは今何かのテストを進めているようです。空き次第ReleaseCheckも流して問題ありません。」、事前確認 1 回と本番 1 回)。
サブ PC 担当は本番のあいだ、シェルの命令を流さず、ターミナル パネルを読むだけにした。

- 事前確認: READY (exit 0)。前面化は 1 回目で成功 (179 ms)。
- 本番: **PASS_WITH_WARNINGS** (exit 0)。9 ケースの内訳は次のとおり。
  - seed-profile・seed-perf-cached: PASS。
  - static-foreground: PASS (要求 373 px、CPU 0.0031 コア、frames 0)。
  - static-background: PASS (CPU 0.0052 コア、frames 0)。
  - video-pin-background: PASS (CPU 0.0010 コア)。
  - tray の 2 つ: PASS (frames 4)。
  - perf-cached・perf-uncached: PASS_WITH_WARNINGS。読み込み 256/256、Ctrl+Down 5/5、unexplained 0。
  - 警告は 2 つで、どちらも判定を変えない WARN。1 つは起動の最初の frame の gap (461・451 ms、上限 500 ms、利用者了承 2026-10-11)。
    もう 1 つは drawn <16 ms の割合 0% (p95 32〜33 ms)。後者は RDP の描画の間隔によると見ている (確かめてはいない)。
  - 戻った run `release-checks-20261122-042738-1a29230b` は `Receive-ReleaseCheckResult.ps1` で PASS_WITH_WARNINGS / exit 0 と照合。
- 前面の記録 (設計担当が戻ったファイルで確認): 9 ケースとも、記録の root の列は `root-window.json` で知らされた HWND (公開前の行は 0)。
  前面は `claude.exe` か mIV の root (`Window Class`) だけで、`Winit Thread Event Target` が前面になった行は 1 つも無い。
  5 回目までの「runner が MainWindowHandle で内部の窓へ前面化を要求した」という見立てと矛盾しない (直接の証明ではない)。
- サブ PC の数値は、サブ PC の記録どうしでだけ比べる (RTX 4060 Ti、1920×1080、96 DPI、RDP)。
