# UI スレッドの応答性 (Ctrl+↑↓ 連打が引っかからないために)

## 空き時間の用意

お気に入りの画面は所有者と一覧の書き手の種類ごとの最新状態を参照する。容量の見積もりは画面を開いた時・選択や範囲の変更時・一覧が Ready になった時、サムネイル削除の案内は画面を開いた時に、読み取り専用のファイル一覧を別の worker で読む。AI タグ・AI 説明文の削除の案内は既存の計数 worker が作成済みの確定キーを調べる。モデルの有無は画面を開いた時と取得・削除通知後に裏の照会で 1 ファイルの metadata を確認する。UI から DB や画像フォルダを読まず、古い見積もりを捨てる。モデルの照合と推論は空き時間の worker で行う。

## マニュアルの検索と答え (§1.1124、検証待ち)

段 B の worker の解決・起動・hello・load・complete と引用検証も session thread で行う。
UI は既存 poll_vlm_setup による GPU/モデルの判定結果と session の通知だけを採用する。
窓を開かない経路からヘルプの判定・推論は始めない。kill handle は hello より前に共通
WorkerLifetime に公開し、閉じる際に UI で join やプロセスの終了待ちは行わない。
質問・抜粋・答えはログや perf に渡さない。まれな失敗は通知と場所の検索へ戻す扱いで、再試行しない。

`help-session` は窓を開いたときだけ起動する thread 一本。BM25 の表の初回作成と検索を所有し、
表は process の OnceLock で再利用する。UI は入力・単一要求の送信と描画時の try_recv だけで、表を引かない。
通知のたびに ROOT の repaint を要求し、閉じると終了の印と送信口の破棄で終える。UI は join しない。
`help/index_begin`・`index_end`・`search` は作成時間・検索時間・文字数だけを記録し、質問や本文を渡さない。
初回に窓を開くまでは表を作らず、GPU 判定・モデル走査・プロセス起動も行わない。

## 持ち込みアップスケールの登録 (§1.1073 段3、実装済み・検証待ち)

環境設定の「アップスケールのモデル」が唯一のファイル受付で、既存と同じ OS ファイル選択の後は
worker がコピー・SHA-256・上限付き protobuf 走査・CPU の一時セッションと検査推論・登録表保存を行う。
管理のモーダルで一度に一件に絞り、UI は進捗と結果だけを受け取る。登録中にほかの設定操作を重ねる状態は作らない。
追加・名前の変更・削除は即確定で、環境設定の OK/キャンセルを待たない。名前の変更・論理削除の保存も worker へ送る。
コピー/走査は取消を確認する。検査推論の取消は推論の終端で結果を捨てる場合があり、UI は完了待ちや join をしない。

起動時の登録表読み込みと staging/削除済み/孤児の掃除は UI の後の worker に置く。
持ち込みを直接または枠から参照する要求だけを Preparing とし、final AI key を作らず既存の再評価へ戻す。
同梱・取得モデルだけの要求はこの準備を待たない。読み込み中は追加・名前の変更・削除を受け付けない。
描画・押せる条件・Remote の選択肢はメモリ上の snapshot を参照し、パス確認や毎回の hash はしない。
実行時のファイルサイズ/更新時刻の照合は worker のセッション準備時に行う。
配布元を信頼できるモデルが対象で、検査/推論の隔離やメモリ・時間の上限は保証しない。
Rust コンパイル・自動テスト・UI スナップショットと実機での応答性確認は未実施。
契約は [モデル登録設計 §6.5.1](upscale-model-registry-plan.md)、runner 引き継ぎは
[段3実装記録](user-upscale-model-stage3-implementation.md) を参照。

## フォルダサムネイルの 4 枚表示（§1.873）

最大 4 枚の縮小デコード・EXIF／保存回転・合成・RGBA WebP 保存は既存の thumbnail heavy-I/O worker の中で行う。代表選定の直下画像一覧を再利用し、新しい走査や書庫／PDF の読み出しは足さない。キャッシュヒットの worker では既存 proof に加えて元ディレクトリと最大 4 枚の stamp、読み取り専用の回転 DB、実効の本棚を照合する。UI の採用直前・保持復元・回転変更では同じ純粋関数へメモリ上の設定値と回転値だけを渡し、同期 I/O・既定の本棚の解決・待機を追加しない。`thumb/folder_grid_compose` の decode/compose/encode 時間と、`thumb/folder_proof_validate` の composite/slots_ms/rotation_ms で費用を計測する。設定変更は既存の一覧再読込へ接続する。受け入れ性能のシナリオと計測待ちは [設計 §9](folder-grid-preview-873-plan.md#9-計装と性能の受け入れ) を参照。

## AI 連携の動画・音声・横のファイル (§1.957、実装済み・検証待ち)

メタ情報・XMP・JSON/TXT の読み取り、FFmpeg open、catalog の照会と保存は既存 agent 読み取り worker 内で行う。
権限チェックの変更はメモリ上の設定と `SettingsDb` の軽量な live 許可へ即時反映し、SQLite への永続化は単一 worker (`agent-permission-save`) へ逃がす (§1.988、§4 参照)。UI からファイルの存在確認や解析、同期保存を始めない。
横のファイルの許可が OFF なら worker 側でも検出しない。完成行ごとの publish と既存の応答期限を使い、
UI へ同期 fallback・追加の join・待機を持ち込まない。I/O permit は Normal、1 件の予算は要求の残り時間にも従う。
`agent/media_tags` は件数・cache hit / read / failure・合計時間だけを記録し、ファイル名や本文は残さない。
性能値・UI snapshot・実機の受入は未実施。正本は [MCP 設計 §44](mcp-integration-plan.md) を参照。

## 魚眼ズームの写しと出力 (§1.917)

画面素材の写しは共有 `ColorMipCopier` のGPU blit/mip生成だけで、UIではreadback/poll(Wait)を行わない。
写しの確保・encode・submitを含むCPU時間を `plane_view/color_copy` へ記録する。
見開きも左右の素材を縮小せず個別に写し、`slot` と各写しの `bytes` を同じイベントへ記録する。
全スロットの登録を確かめてから写す。登録待ちの間は両方の前素材の配置枠が一致する場合だけ再利用し、
それ以外は見開き全体を2Dで描く。待機ループや合成用の追加passは設けない。
キャプチャ・コピー・Ctrl+Eの既存workerが描画・readbackを行い、`plane_view/export_draw` / `readback` を記録する。
perf extrasは有効時だけ作る。UIに新しいファイル読込・走査・CPUデコード・GPU待機は追加しない。
通常のrenderer登録待ちは所有viewportの次pass要求だけで進める。snapshotが素材をArcで保持し、workerはlive Appを参照しない。
見開きのsnapshotは左右のArcと組の不変bind groupを保持する。単ページは同じ写しを両bindingへ結ぶ。
実行時間・VRAMの実測と実機の受入は未実施。

## 外部リンクと起動先・場所のフォルダ走査（§1.861・§1.853、実装・検証待ち）

URL・外部プレイヤー・ツイート・Google マップの Shell 呼び出しは、COM STA を初期化した短命の
`external-open-*` worker に置く。UI は HTTP(S) の検査と投入だけを行い、終了時も join しない。
マップと AI アプリの失敗、Web の AI のコピー結果を App 共通の受信口へ返し、early return 前の root poll で警告・トーストを出す。
`ext/open_end` の分類は予約キー `kind` と衝突しない `target_kind` に記録する。

起動引数・activation・agent・main のブックマークと既定の場所は、既存 `startup-open-resolve` が解決から
実フォルダの走査まで担当し、UI は分類済みの `pre_scan` を採用する。拡張子が ZIP/PDF/EPUB に見える実フォルダも含む。
走査設定はツリーと共通の `FolderScanPolicy` に控える。採用前の設定・Susie 公開拡張子世代の不一致や走査中の
世代変更では、pending を取り出さず受信口だけ差し替え、解決済み payload を保持して走査だけ続ける。
要求の受付・履歴・取消・lease・診断・走査開始時刻は取り直さない。spawn 失敗・切断で UI の同期 fallback は行わない。
既定の場所も typed input として同じ resolver に載せ、明示初期起動先からの fallback は一度だけとする。
Remote 取得では明示入力だけ延期し、既定の場所は既存の返却時の一覧優先・空なら既定先という分岐に戻す。

§1.418の未分類PDF入口は、既存warm placeholder経路のrequested-file metadataを前段で再利用する。
cache hitだけでなくmiss時もDirectory/Fileの証拠を保持し、同じ要求で再statしない。
placeholder不可ならUIで新しいmetadata照会をせず、通常ロードは既存open-path分類worker、
Smartは既存preflight owner内の種類確認workerに載せる。算出済み方向policyも型で渡しDB読取を重複しない。
拒否できるmodal/owner/snapshot条件は照会前に確認する。catalogはwarm hitのみで、cold openはしない。
実PDFの最初のframeでのwarm placeholder採用は変えず、未分類時も表示中のPDFは採用成功まで保持する。

§1.418の未解決境界（2026-12-06、製品変更保留）:
方向追従ON・保存済み方向なし・File証拠なしのPDFは、r4前には無かった分類worker→UIの往復を
列挙前に追加している。実在Fileでも起こり、warm表示を維持したことだけで退行なしとは判断できない。
既知Fileの伝播と、未知パスの種類確定を既存PDF workerへ統合する案をbook-composition-plan §3.1に記録する。
新しいUI同期I/OやFileの推測で解消せず、今回のfixture修正と分けて設計担当へ報告する。

入力停止・待機表示・同じブックマークの期限免除は `main_startup_scan_elapsed()` から読む。
main の走査中だけ旧一覧の項目入力を止め、500 ms 後に既存の移動待ち表示を出す。解決中と兄弟 context は止めない。
400 ms のパス確認通知は解決中だけとし、走査とその継続はブックマークの45秒の解決期限に数えない。
検索外の `dispatch_location_jump` / `dispatch_address_input` の Physical も既存 `DirectNavigation` worker に載せる。
§1.853 の C・D・E は、`load_folder_with_scan_claimed_with_search_origin` の唯一の未走査分岐で
main の既定を worker へ反転した。フォルダを開く・親移動・コレクションの物理元・ダイアログ・本棚・
検索の戻り／兄弟移動・合成一覧からの退出・ZIP 作成後の親・「元の場所へ」も、同じ呼び出しの引数を
`DirectNavigationContinuation` に保持し、走査済みの同じ呼び出しで採用する。受付と test-script の要求数は一度だけ。
走査の前後と採用前の policy／Susie 世代の照合は起動 resolver と共有し、不一致は同じ要求の受信口だけを交換する。
実フォルダの読み直しは mtime が無い場合も既存の staged preflight を使う。
フォルダを開く効果と検索の積み上げは採用時だけ確定し、合成一覧の表示状態も退出の採用まで保つ。
待ちの間の一覧のキーは捨て、移動の入力は後勝ちにする（2026-11-26 利用者決定）。
全画面から親へ戻る C5 は同じ worker を使い、全画面のまま `CloseReturn` sequence で待つ。
読み込み中の表示は出さず、ページ送り・ジャンプ・スクロールは断る。拡大・回転・★は現在のページへ適用する。
完了は通常の末尾に加え embedded／native の全画面の合流点でも回収する。
同期の例外は理由付きの TrayClose・変換キャッシュの読直し・PlayTest・ReleaseCheck。
★固定の物理フォルダ移動は §1.913 で worker 化し、`SnapshotLeafOpen` を撤去した（自動検証は未実施）。
main 以外の context は従来の同期経路を維持する。★固定の葉を開いて再開する続きは後継の §1.913 で実装した。
C5・検索の戻り・合成一覧の退出は §1.853 の対象である。
`nav/startup_resolve_scan` に解決・走査時間と件数・source/outcome を記録する。Rust 検証・実機計測は未実施。
詳細は [設計書 §1・§3・§6](ui-sync-853-plan.md)。C・D・E のコンパイル・自動テスト・実機計測は未実施。
貼り付け (§1.859) の worker 化は本書 §4 と同設計書 §2 を参照。

ヘルプの「AI で調べる」（§1.894）の型付き AI アプリ URL と、AI 連携の窓の Codex 設定も同じ
`external-open-*` worker に乗せる。Web の AI はその worker 内で、画像コピーと共有する世代照合付きの
テキスト書き込みを終え、結果を App の共通受信口へ送ってから開く。UI は世代の予約だけで mutex を待たない。
登録検出はサブメニュー描画から AI 連携の窓と共通の worker を始め、結果の採用も描画時の `try_recv` だけで行う。
追加部分の自動検証と実行時の挙動は未確認。共有 runner とサブ PC で確認予定。

## 操作スクリプトの準備（§1.363 段1〜5）

起動時・設定ON時の本文読み込み、コンパイル、`slots()` の評価と、Open/Resetのファイル操作は
Appのloader所有の単一FIFO workerで行う。読み込みも同じ列へ入れ、書き換えとその後のReloadの順序を保つ。
AppのROOT passは要求投入と全状態での結果drain、Loading世代の照合、失敗通知だけを行う。
環境設定のページはメモリ上の状態・最大20スロット・on_event有無を毎frame写して表示する。
存在確認・create_new・読み書き・エディタ起動・コンパイルをUIへ持ち込まず、完了待ち・終了join・ファイル監視はしない。
有効化・初回確認は環境設定の下書き→OKで確定し、2つの子モーダルの間は親の入力・窓操作を止める。
状態の写しの変換と並びの検査は保持済みの値だけを使う。段5の自動検証・独立レビュー・実機は未確認。
ファイル処理の所有・順序・世代・終了は[非同期設計](async-architecture.md)を参照。

段2aの入力受付は `App::run_script_slot` に集約する。読み込み済みASTだけをUIで評価し、
段1の上限内で返した並びを同じフレームで既存キーと共用の実行関数へ渡す。
状態の写しと対象の比較は在メモリ値だけを読み、レーティング・タグ・回転のcache missでDBを読まない。
見開き・分割の境界が採用済み構成から確定しない場合は `()` を渡す。
`script/run` は所要ms・Rhai操作数・評価結果を記録する。新しい待機・pending・周期起床は作らない。

段3の動画・音声も同じ実行境界を使う。状態の写しはキャッシュ中のplayerの再生状態・時計・
取得済みinfoの長さだけを読み、読み込み中の長さは未確定とする。nativeの入力可否は既存overlayの
snapshotを読む。操作は既存のキー実行関数と保存・シーク・キャプチャworker受付を共有し、
新しい同期I/O・デコード・GPUアップロード・待ち・常設のpendingを追加しない。

段4のr11〜r13イベントは、一覧ROOT・viewer所有pass・native ROOTでキーより前に検出する。
OFF／on_event無しは利用資格・native playerのsnapshot・識別の収集を行わない。main専用baseline・ROOT frame番号・
直近10実行時刻はbundle外で、別context・利用不可のpassからは更新しない。状態が変わらないframeにも検出済み番号を記録する。
イベント識別はtyped item由来の入れ物と共用scalar、強いcomposition Arcのみ。reader order列・Search条件・展開rootsを
毎frame複製しない。同じcomposition allocationはO(1)、別allocationの時だけ意味の全件比較を行い、等しくても新Arcへ
基準を進める。prepared rotationsのCOWで外側Arcが変わった場合も1回は意味の比較が必要。
`script/event_detect` は利用資格通過後の識別構築と比較のms・eventsを記録し、Rhai評価・操作の時間は含まない。
イベントがある時だけ既存snapshot（navigation列の複製を含む）を作って評価し、全件validate後に共用のAを実行、同frameで
識別を取り直す。r12のOpenOnly2操作は検出集合のopenを事前検査し、openを含まない遅れPageからの再実行を許さない。新しい識別や追跡状態は足さない。
rolling 1秒10起動の超過はそのframe分を捨て、後で再生しない。検出に新しいI/O・decode・GPU upload・待ちは無い。
実行はr13の利用者決定により、既存キーと同じsettings.save/spread_db同期更新をUIスレッドのI/O禁止の例外として保つ。
イベントからの呼び出しは1秒10回まで、1回の並びは最大16操作。保存の回数と費用は返された操作の並びによる。
イベントからもキーと同じ保存の費用を払い、重い保存環境では短い引っかかりが起こり得る。保存経路をworkerへ移す変更は行わない。
`script/event_execute`はsnapshot・Rhai評価を含め、全件validate前から操作（同期保存を含む）と同frame取り直し完了までのms/actionsを記録する。
actionsは実dispatcherへの呼出し回数（拒否された呼出しを含む・未実行suffixを除く）で、評価/validation拒否は0。
途中rejectも取り直し後に終端を記録する。無効時は追加timerのInstantを取得せず、検出無し/上限dropでは区間を出さない。
r13の動画9操作（再生/ループ/全シーク）はEOF/次採用を促進し得るため不可。後方3種もEOFから再生を始めるため、条件を増やさず一律不可とする設計担当の決定を反映した。
残る動画4操作はMute/VolumeUp/VolumeDown/SeekStripToggle（音楽のStripは既存非対応）。
既存の段2b要求照合は従来のO(N)識別を維持し、scalar生成だけ共用する。旧release計測（指示書共有cf1fce276、5万件）は
構築1.1〜2.2ms（p95最大3.4ms）、保持heap概算約15MB、比較1〜1.5msで、イベント検出へその列を持ち込まない根拠である。
既存ignored `perf_operation_script_page_identity` に5万件の変更なしevent識別の構築＋比較（μs）の行を追加した。
ClaudeCodeの791529cf1 release計測では、変更なしevent識別が中央値0.8〜0.9μs・p95最大2.1μs。設計担当共有では初回はテストのimport誤りでコンパイルできず、importのみ修正後に8377e5fb7で関連252テスト成功。
r13の後、47fdcb264で関連253テスト成功（設計担当がrun-heavyで実行）、独立実装レビューは3回目でACCEPT。event_execute費用の実測・実機は未実施。入れ物表、A監査、テスト依頼は
[操作スクリプト計画§16](operation-script-plan.md#operation-script-stage4) を参照。

## スタック用スクリプトのファイル操作（§1.843）

環境設定の「スクリプトを開く」「既定に戻す」は `filename_stack_script` の enqueue API だけを呼ぶ。
AI の照合付き書き込みと共通の単一 FIFO worker が、ファイルの作成・置き換え・エディタ起動を受付順に行う。
UI はファイル I/O・共有の書き手の完了待ち・完了監視を行わず、新しいモーダル状態も持たない。
AI 側の読取り・コンパイル・結果待ちは agent worker に留める。開く操作は worker で COM STA を初期化する
既存の `open_with::shell_execute_open` を表示ありで使う。反映はスタック表示の開き直し・フォルダ再読込を使い、
表示中のスタックのライブ再構成や専用 repaint は足さない。

## 本のページ数バッジとページ数順 (§1.883)

サムネイルのページ数は可視 + 先読み範囲だけを既存 details-meta worker で数え、
既存 catalog の記録を再利用する。UI は最後のメモリ値を読むだけで I/O をしない。
判定設定の fingerprint と EPUB の一覧世代は取り直しだけに使い、その間も最後の値を表示する。
Susie のプール差し替えではページ数を取得・証明する旧 session を破棄して NotRequested に戻し、完了の証明は立てない。
ページ数の identity は公開済みのソート済み拡張子 `Arc<[String]>` と revision を同時に読み、設定を借用して
計算する。毎 poll で pool 本体の Arc・設定のコピー・拡張子のコピーやソートを作らず、旧 pool の最後の参照を
UI が解放して終了待ちを引き受ける経路を作らない。worker 用の設定コピーは session 開始時だけ作る。
長さ・AI 等だけの session は無関係な identity 変化で再計画せず、可視バッジや選択情報のページ数を
途中追加した session は、その依存を pending に保持して照合する (§1.1036 実装レビュー r1 対応、検証待ち)。
RAR と画像フォルダの走査にも job の取消を伝える。
ZipDir の数は build / project 時に集計済みの ZipTree ノードが所有し、UI では prefix の深さだけで読む。
ZipDir は取得需要にも worker target にも含めない。
ページ数順は表示設定と独立した全件要件を既存 worker / proof へ渡し、取得後も自動整列せず更新・再選択で並べ直す。
catalog facts は必要な worker 走査だけで長さと同じ read-only 接続から読み、UI は stamp / fingerprint の合うメモリまたは準備済み snapshot だけを使う。
`details_meta/load_done`・`load_cancelled` の種類別ページ数件数と cache hit・失敗・ms、
200 ms 以上の `page_count_slow` と `listing/page_count_facts` で費用を確認できる。
段 2 の実測・cargo 検証は設計担当の実施待ち。

## 一覧の動画・音声長さ順と絞り込み (§1.762)

一覧は分かっている長さだけで直ちに並べ、長さの取得を待たない。後着の長さで自動では
並べ直さず、利用者の更新・長さ順の再選択・開き直しで採用する。長さ順の選択・再選択は
worker 走査へ通す。catalog の一括読み取りは、共通・live・保存済みお気に入りのどれかが
長さ順である可能性がある要求だけ worker で行い、UI 同期走査や materialize から DB を開かない。

全動画・音声の長さとAI絞り込み用のメタデータ (§1.835) は、既存 details-meta worker が
表示集合に依らず一覧全体から取得する。可視 Normal / 画面外 Low の優先度を維持し、
表示集合の外では全体要件に含まれる長さ／AIだけを取得する。長さだけの要求でAI・日時・寸法・
ページ数を増やさず、AIだけの要求で動画probeを増やさない。各メニューに進捗と停止 / 再開を表示する。
一覧世代・件数と要件の証明が揃うまで、未証明の条件だけを素通しにする。停止中も証明済みの条件は保つ。
facet変更は表示集合を作り直し、自動更新の監視や一覧全体の読み直しを起こさない。
条件を緩めて新たに現れる行の通常列は、既存の表示集合走査内で未充足を検出し、既存の予算付き
AllRequirementsで補充する。全体proof・cache・停止状態を保持し、追加のUI全走査・I/O・App状態は作らない。
条件の縮小と完了後のrebuildでは不要な再開を立てない。
読み込みのモーダル化は一覧の即時表示と
通常操作を妨げるため採らず、自動整列をしないことで選択保護や再整列待ちの状態を増やさない。

## ドライブ移動の worker 解決とツールバーのドライブ欄（§1.793）

`GridOpenCurrentDriveRoot` / `GridOpenDriveC..Z` / `GridSwitchDriveC..Z` とツールバーのドライブ欄は、UI では A/B のメモリの記録だけから要求を作り、行き先の `resolve_openable_path_detailed` は短命の `drive-jump-resolve` worker で行う。解決後は種類 (ディレクトリ / コンテナ) を保ったまま、検索の外は `DirectoryScanRoute::Worker`、検索中は種類つきの検索を抜ける移動へ渡す。ディレクトリは完了から worker 走査開始まで UI の stat／走査を行わない。要求は主一覧の要求の一覧 (`MainListRequestOwner::DriveJump`) に参加し、後の受付で退く。ドライブ欄の描画は記録のキーを読むだけで、ドライブ列挙・存在確認・ボリューム名の取得をしない。計測は `nav/drive_jump_resolve` (ms・request_kind・outcome)。

コンテナを開く既存経路全体から UI I/O を除いたわけではない。通常 PDF は、`prepared_pages == None && allow_placeholder` のときに呼ぶ `peek_pdf_meta_cache` が UI で `metadata` を1回行う。warm catalog／メタキャッシュの hit 判定より前なので **warm miss でも発生**し、prepared-pages 経路や placeholder を許可しない場合は省く。EPUB の pinned stamp 経路とは異なり、全 PDF／EPUB 入口に共通する stat ではない。SmartFolder の PDF preflight にも placeholder を許可したときの同じ照会が残る。

通常の主一覧 ZIP は staged preflight の worker で変換キャッシュ検証と列挙を行う。ただし列挙後の UI の `prepare_zip_grid_with_nav` には、pin DB と内部ディレクトリのキーがある場合の SQLite SELECT が残り、内部 `ZipDir` pin (`zip_rel` が空) の cascade 解決では `metadata` も行う (内部 `ZipEntry` pin はこの stat を省く)。また、SmartFolder の非 RAR 変換書庫など `try_archive_cache_lookup` を UI から通る既存経路では、cache DB があれば元ファイルの `metadata` と DB 照会を行う。取得行の stamp 一致時はキャッシュ ZIP の `exists`、不一致時は古いキャッシュファイルの削除、有効性に応じた DB の DELETE／最終アクセス UPDATE も残る。通常の staged preflight はキャッシュ検証を worker で行い、prepared／proven な ZIP の受け渡しは再照会を省くため、全 ZIP 入口で UI の cache lookup が発生するという意味ではない。

これらは環境次第で UI が止まり得る既知の制限で、今回は修正しない。実機での停止時間は未測定。条件とソースの対応は [drive-tabs-793-plan.md](drive-tabs-793-plan.md) §2.3 を参照。

## 静止画 scaler の先行作成と待ちの計装（§1.776 案 B-B）

初回通常 present 後に、設定済みの NIS / Anime4K を低優先度 worker で作る。
`gpu/scaler_prebuild` は `phase=begin/end`、`scaler_kind=nis/anime4k`、`trigger=startup`、
`ms`、終了時の `result=ready/failed/already` を記録する。JSONL の `kind` は event 名の予約欄なので、
種類には `scaler_kind` を使う。
初回 context 取得時の既存 `lanczos_regenerate` / `final_prepare_native_submitted` は
`pipeline_source=prebuilt/waited/inline` と `pipeline_wait_ms` を持つ。
Anime4K の取得は `resampler_create_ms`、NIS は `pipeline_create_ms` に含み、待ち時間を合計へ二重加算しない。
共有済みの取得では過去の作成内訳を今回の作成として転載しない。

作成中に全画面が来た場合は残りを同期的に待つ（利用者が指定した動作）。
通常の queue 操作との競合は ignored GPU 計測 `measure_776b_anime4k_ui_queue_overlap` で調べる。
背景作成と実 API 呼出しの時刻区間を照合し、終了をまたぐ呼出しも最大値から除外しない。
計測結果と限界は [B-B 実装記録](impl-776b-prebuild-result.md)。

## 全画面の帰路から走査開始までの待ちの計装（§1.801）

`nav/close_nav_stage` はmainのclose帰路消費・即時applyに限り、型付きの小区間と早期returnの理由を記録する。
`sync/lock_wait` は取得まで5 ms以上のときだけ資源名・operationを記録する。
`lf_scan.ms` はloader入口からの時間ではなく、`load_folder_end.ms` の開始点も実走査直前である。
AIの `upscale_end` も画素正規化・結果送信の前なので、UI再開時刻だけで推論lock待ちと断定しない。
候補の到達表、計装条件、headless検証と限界は [調査記録](section801-close-navigation-investigation.md)。原因修正は未実装。

## ★固定の次のフォルダの事前走査（§1.913、実装・検証待ち）

main の物理フォルダ entry は、既存 pane pending の `SnapshotEntryOpen` が source proof と
`SnapshotEntryMove` を所有して worker へ渡す。完了は通常 nav の末尾・embedded の early return・native の背景で回収する。
全画面は採用まで前の表示単位を保持し、要求 ID 付き `SnapshotEntry` sequence で対象変更を止める。
採用時だけ Ordinary の FolderItems に戻し、同じ読込本体へ `Some(scan)` を渡す。一覧の待ちは既存の場所移動の入力制限と 500 ms の表示を使う。
採用では modal・main navigation・snapshot の世代と entry・sequence の鍵・走査 policy を照合し、policy 不一致だけ同じ要求で再走査する。
移動元の PDF の CommittedVerification は、この要求または C5 が移動元を保持する間だけ保留する。
true close は worker を退役して ViewerExited、失敗・取消・置換は鍵の一致する sequence だけ Superseded で終える。
失敗・異常切断はログと既存の通知で終え、再試行や UI 同期走査への fallback は行わない。
受付で ROOT Focus を出さず、main focus guard の keep 条件は変えない。main 以外・ZIP/PDF・現在 items の直接 open は従来どおり。
計測は `nav/folder_open_scan` の `purpose=snapshot-entry` と `origin/after/slideshow/rescan`、採用は `nav/lf_scan` の `pre_scanned=true`。
詳細と静的確認・未実施の検証は [設計書 §7](snapshot-move-worker-scan-913-plan.md#7-記録) を参照。

## 直接移動のフォルダ事前走査（§1.805）

main 一覧のお気に入り・アドレス欄 Enter (検索外)・最近開いたフォルダのメニューを対象とし、
拒否判定と owner 受理を済ませてから、既存の folder open worker にフィールドなしの
`DirectNavigation` を渡す。元 navigation を保持し、完了は通常 nav 裁定から ExplicitList・
Navigation owner の pre-scan 付き読込へ戻す。走査済みパスの再分類を省く変更は撤回し、
ツリー・GridFolderCandidate の従来の完了経路を維持する。
走査待ちは旧一覧を表示し、項目入力を履歴移動待ちと同じ gate で止める。移動入力は後勝ちとし、
通常 nav 裁定では、拒否された後続でも走査待ちを取り消す (r10、ツリーと同じ規則)。
裁定を通らない受理された後続も、claim 成功時の owner_context が main のとき、および共通退役
(retained が Pane の場合も含む) で DirectNavigation を退役する。
DFS 新規受付と saved-group の既知の拒否判定後の受付では DirectNavigation だけを取り消し、
ツリーの待ちの扱いは変えない。直接移動の受付では DFS・累積・所有 sequence を退役する。
Esc・スタック切替キーを止めるのは直接移動の走査待ち専用の停止理由だけとし、他の停止理由は変えない。
待機表示だけに 500 ms の猶予を置く。対象入口は全画面予約を作らないので、予約の移送・消去は加えない。
worker の `nav/folder_open_scan` と採用側の `nav/lf_scan` (`pre_scanned=true`) を分けて計測する。
利用者ログの最大約590 msが調査の起点であり、この変更後の実機計測は未実施。
一覧フォルダ・親への移動・コレクション物理元・フォルダを開くダイアログ・コンテキストメニューの
同期走査は維持する。即時全画面close経路・`load_folder` 系・detached も対象外。
詳細は [設計書](direct-navigation-worker-scan-plan.md) を参照。
§1.853 で検索外の場所移動・特殊な場所のアドレス入力の Physical にも同じ経路を拡張した (上記)。

## 本を閉じるときの catalog 全行読み込みの撤去（§1.800 S1）

通常一覧の `resume_loading_items_after_sidecar` は空の控えを作り、画像 BLOB の
`load_all` を UI で行わない。DB 未ヒットの読みはサムネイル worker が鍵1件で行う。
`sli_catalog_prepare` は控えの用意だけを計測し、`entries` も控えの件数を表す。
合成一覧の準備済みの写しと、未準備の合成一覧（★一覧など）の従来の UI `load_all` は維持する。
この既存I/Oをworkerへ移すことは本件の範囲外。少数行のドライブ一覧も変更しない。

既存 seed を worker へ移す案は、ピン更新・pool 再作成・正本の更新との順序を複雑にするため採らない。
seed は従来の位置・順序を維持し、照合用に仮想先頭ページ1件と動画ピン対象ごとの DB 読みを加える。
仮想seedが無効なら存在確認を省く。動画seed照合はstamp・WebP・coverだけを読み、存在確認・
`load_one` とともにSQLの `prepare_cached` を使って繰返しprepareの費用を省く。
`sli_virtual_seed` / `sli_video_pin_seed` は時間と追加読み件数 `reads` を記録する。
この既存同期ループ自体の worker 化は別課題。catalog が空でピンが多い場合も含めて
全行読み込み＋seed の合計を比較する。UI の writeback は撤去し、worker の
`virtual_writeback` に `ms` と `copied` を出す。

## 本棚順の即時表示と保存（§1.683）

上下操作はメモリのrowsだけを交換する。順序ファイルのbounded read、JSON検証、フォルダ/ページ数列挙、内容digestと集合の再照合、temp保存・flush/sync・atomic replaceは製本workerで行う。UIは単一receiverを非blockingでpollし、最新の完全表示を次の一件へ集約する。idleの周期I/O・周期repaintは増やさない。管理行は可視行だけ描画し、本identityでwidgetを維持する。[所有・失敗契約](book-order-plan.md)。

ShelfOrderのpollは描画ではなくFull/LogicOnly共通logic serviceに置く。既存本Appendでは本棚全体を走査せず、追加先の処理とメモリ上の件数差分を維持する。新規本Appendの順保守に必要な事前観測は直下名・順序tokenだけとし、全本のページ数取得は作成後の完成一覧で一度だけ行う。

UI スレッドをブロックしないための設計方針と、2026-04 の Ctrl+↑↓ 引っかかり調査で
得られた知見をまとめたもの。新しい機能を追加するとき、先に**この文書の §4 チェックリスト**
を通すこと。UI 同期 I/O は一度入れると気付きにくく、直すときは大きなリファクタになる。

**関連**:
- [async-architecture.md](async-architecture.md) §5 よくある事故パターン (並列処理のアンチパターン)
- [async-architecture.md](async-architecture.md) §7 perf.rs 計装の使い方

§1.241 Phase AではIndexer初期化の全面overlayを5秒に制限し、以降は通常UIに
「検索の準備中」を表示する。同じworkerの遅い結果は外側root pollで一度だけ採用する。
Ctrl+Gは最新入力を保持して準備完了後に既存debounceへ戻り、Ctrl+S/F、タグ、
smart folder、collection、Remoteは各serviceの既存readinessを保つ。
overlayの段階名と経過時間は常時timelineのmemory snapshotを使う。
初期フォルダの同期解決・走査は§1.335統合後のPhase Bで移すため、Phase Aだけでは
その同期停止を解消したとは扱わない。GPU driver内の停止も診断だけで、backend fallbackは別設計。

---

## 3D 写真の書き出し（2026-11-07、段 C）

設定画面と進行画面は単一モーダル操作。UI は resident texture の Arc・表示幾何・設定を
凍結し、既存 core と同じ OS 保存ダイアログで出力先を選ぶ。保存ダイアログ以外の待機は
UI へ持ち込まない。オフスクリーン GPU 描画・同期読み戻し・GIF/APNG/H.264 encode・
mux・ファイル公開は `depth-export` worker に置き、画面用 uniform は共有しない。
進行と終端は worker が repaint を通知し、UI の常時 poll / timer / 待機は不要。
モーダル中は3D自動運動の連続 repaint も停止する。取消は atomic flag、UI では join しない。
実機での画質・所要時間・保存ダイアログの操作感は自動テストとは別に確認する。

## ブラウザ連携の準備・登録・保存先操作（§1.818）

`App::browser_integration` が process-global の単一 owner を持つ。UI は設定の snapshot と操作を渡し、環境は worker で取得する。
`try_recv` で非 blocking poll して状態を描く。既知フォルダの照会、資格・exe の確認、
保存先の祖先／junction の解決、copy/hash、manifest・registry、世代の整理、フォルダ picker／
フォルダを開く処理は worker で行う。場所▼も解決済み保存先だけを使い、描画中に存在確認しない。

同時に受け付ける操作は一件。処理中の追加操作は断り、完了は設定画面の寿命から独立した
root の process-global poll で early return 前に回収する。worker は完了時に ROOT の repaint を要求し、
UI の待機・busy loop・常時 repaint は追加しない。登録結果を live Settings へ採用後、
worker の2キー transaction で保存し、UI から同期の全体設定保存を新たに呼ばない。

通常の終了は root の既存継続で非同期に待ち、結果を採用・保存してから再開する。
OFF の読み取り準備は通常終了・最終 fence の待機対象にせず、ON の起動時更新だけを待つ。
フォルダ picker も同じ worker が持つため、終了受付で一律に同期受信する方式は採らない。
通常の受付を迂回した最終 on_exit だけは、既発行 worker の receiver を回収して live Settings を
確定する。既存の終了保存より前の所有境界の fence であり、描画中に registry／FS の同期作業を
移す例外ではない。通常のポーリングや描画に待機・時間窓・再試行は追加しない。
この最終 fence は ChooseFolder の picker も同期受信し得る。受付迂回との組み合わせは
まれな終了の割り切りとして扱い、追加の仕組みは設けない。

native messaging の受信・画像保存・MOTW・launcher の終了待ちは別プロセスの中継 exe、
専用 pipe の接続・通信は listener / peer worker が担う。App は保存済みファイルを既存の
非同期 open と復元 owner で開き、ブラウザの取得や通信完了を UI スレッドで待たない。
所有・停止の詳細は [非同期アーキテクチャ](async-architecture.md)、実装と未確認事項は
[実装計画](browser-to-miv-impl-plan.md) を参照する。

## 書庫変換のモーダルと所有（§1.1078 段1・§1.1065）

`ArchiveConvertState` は App 全体で一つのまま、見える走査・確認・パスワード・変換・エラーの間は
`archive_convert_dialog_visible()` を開く操作の共通の門に使う。直読み判定や確認省略時の見えない走査は
門の外に置き、入口ごとの連続送り・置換の扱いを保つ。独立 Collection の Direct / Cached の通常列挙も新 modal にしない。
可視化は所有者の照合と先に受理された競合候補の
終端を同じ UI service で確かめて行い、worker・resolver を UI で待たない。非表示の待機を時間で解く処理も作らない。
先に受理した別 context の継続は、照合と枠の判断を全画面の close や旧要求の取消より先に行う。
変換も新しい modal も不要ならその context へ採用し、必要な枠を取れなければ表示を保った拒否の終端にする。
進捗と取消は所有する窓へ描き、native 動画の表示は可視相すべてでその所有 context だけ退く。
サムネイルなどの背景読み取り、兄弟の動画・音声再生は止めない。再読込による採用要求は読取専用の観測と区別する。
timer・連続 scroll・EOF による新しい送りも、holdover や予約を変更する前に共通の門で断る。
timer・連続 scroll・進捗 ring は、拒否中の即時 / 0ms の再描画も止める。期限は保持し、可視書庫 modal の解除境界で
ROOT を一回起こし、既存の実 viewer 更新で再開する。時間待ちの polling は追加しない。
既に描画 holdover を取った snapshot entry が門で拒否された場合は、既存 §1.913 の終端でその holdover を解放し、
再生中なら通常の slideshow 期限を一度予約し直す。入口で止めた timer が毎 pass 期限を動かす処理とは区別する。
独立 Collection の確認・password・error の応答待ちでは、採用権限を保ち、全画面復帰と累積送りの予約を退役させる。
viewer の presentation を閉じるときも同じ復帰権限だけを退役し、worker と一覧採用は同じ context に残す。
owner context / window 自体の破棄では全取消し、兄弟の close や履歴の投影で別 context の要求を退役させない。
既存の scan / convert worker と mpsc を使い、同期 I/O・待機・新しい queue は足さない。
仕様と入口監査は [書庫変換の設計 §4・§8](archive-auto-cache-1078-plan.md)。段1では設定の既定 `Ask` を変えない。

## 1. 原則: UI スレッドで避けるべき処理

`App::update` から直接 (あるいは呼び出し先から同期的に) 呼ばれるコードで、以下はすべて
**必ずバックグラウンドスレッド化する**。ユーザー体感で 16ms (60fps) 以上のフリーズを
生む可能性があるものは例外なく対象。

| 処理 | 実測コスト | 対策パターン |
| --- | --- | --- |
| ファイルを開いて中身を読む (`std::fs::read`, `File::open` + `read_to_end`) | 5MB JPEG で 50-200ms、20MP PNG で 100-500ms | 専用 worker thread + mpsc::Receiver |
| `xmp_reader::read_tweet_info(path)` (JPEG/PNG は full-file 読み) | 20MP JPEG で 100ms+ | `start_metadata_load` 経由でバックグラウンド |
| `png_metadata::extract_metadata(path)` | 数 ms だが PNG のみ | 上と同じ worker に束ねる |
| 画像デコード (`image::load_from_memory`) | 5MB で 200-800ms | `start_fs_load` worker |
| SQLite DB の open (`CatalogDb::open`) | cold で 30-150ms、warm で 1-5ms | 通常パスは OK。異常時は LRU キャッシュ検討 |
| `ctx.load_texture` (GPU アップロード) | 20MP RGBA で 26-58ms、1 フレームに複数来ると合算 | `fs_upload_backlog` にステージして 1 枚/frame |
| `std::fs::read_dir` + **`Path::is_dir()` / `Path::is_file()`** per-entry | Windows では per-entry で `GetFileAttributes` syscall。500 ファイルで 500-1000ms | `DirEntry::file_type()` を使う (`FindFirstFile` のキャッシュ再利用) |
| DFS フォルダ走査 (`navigate_folder_with_skip`) | HDD で 20-300ms、最悪 1s+ | 常に別スレッド (`spawn_folder_nav`) |
| SQLite の名前/コンテナ検索 (Ctrl+S、FTS クエリ) | インデックス小なら数 ms、大なら 100ms+ | `execute_favsearch` がバックグラウンド化 |
| Tantivy の全文検索 (Ctrl+G) | 文書数・検索条件・I/O に依存 | `global_search` の専用 worker が検索・ページ取得を実行 |
| Windows Shell の `IContextMenu::QueryContextMenu` | シェル拡張が多い環境で 1.2〜1.4 秒 | 右クリック直後には呼ばず、既定では「Windows のメニュー」の `WM_INITMENUPOPUP` まで遅延する。同階層へ併記する設定では従来どおり同期コストを受け入れる |

### 1.1 Windows 固有: `Path::is_dir` は syscall、`DirEntry::file_type` はキャッシュ

`std::fs::read_dir` は内部で `FindFirstFile` / `FindNextFile` を呼び、各エントリの
`WIN32_FIND_DATA` (ファイル属性・サイズ・時刻) を取得している。

- **`entry.file_type()` / `entry.metadata()`**: FindFirstFile の結果を再利用する。
  追加 syscall なし。O(1)。
- **`entry.path().is_dir()` / `.is_file()`**: 新たに `GetFileAttributes` を発行する。
  per-entry で syscall が増えるため、数百エントリで数百 ms のブロックになる。

2026-04 の事件: 対策 B (DFS で scan_directory 事前実行) を入れた直後、AI 画像 200 枚の
フォルダで DFS + scan に **970ms** かかるようになった。原因は `scan_directory` 内で
`p.is_dir()` を per-entry で呼んでいたこと (実装者の無意識、Rust では自然な書き方)。
`entry.file_type()` に置換したところ **85ms** に短縮。

**ルール**: `read_dir` の中で is_dir / is_file / metadata を使うときは必ず DirEntry 経由。
Path 経由のヘルパーは使わない。

---

## 1.2 遅いフレームを壁時計だけで割らない — 計算と待ちは別物

**`Instant` は「実行した時間」ではなく「経過した時間」を測る。** スレッドがロックや
アロケータを待っている間も進むので、壁時計だけを段に分けていくと、**待ち時間は必ずどこかの
段に付いて回る**。そこに重い処理が無くても、である。

`App::thread_cycles_now()` (`QueryThreadCycleTime`) は**そのスレッドが実際に実行した
サイクル数**を返す。壁時計と並べると区別がつく:

- `cycles / ms` がマシンのクロック相当 → **計算している**。関数を軽くする話
- クロックの一部しか出ない → **待っている**。関数をいくら分割しても見つからない

### 2026-09-05 の実例 — これを 8 段階遅れて気付いた

「ページ送り中に 1 秒に 1 回ほど短く止まる」という報告を、壁時計だけで
`App::update` → fullscreen render → land_target → wrapper → page turn decision →
`ensure_passthrough_rendition` → `build_pixels` と **8 段階**割った。分割は毎回正しく
1 か所へ収束したのに、**その関数には 15ms も使う処理が無かった** (サンプル上限 16,384、
ソートではなく `select_nth`、96% の呼び出しは何も生成しない)。

サイクル数を並べた瞬間に分かった:

| フレームの壁時計 | 実行速度 |
| --- | ---: |
| 5ms 未満 | 96.8% |
| 20〜60ms | 14.8% |
| 60ms 超 | **8.4%** |

**79ms のフレームで実際に計算していたのは約 6.6ms 分**だった。さらに同じ関数の中を
3 つに割ると、**確保を伴う 2 区間が 12%、その間の演算だけが 98%**。数マイクロ秒しか
離れていない区間で差が出たので、システム負荷でもスケジューリングでもなく
**アロケータの待ち**と確定した。

原因は Windows のプロセスヒープ。**大きい確保 (LFH の閾値 ~16KB 超) はグローバルロック付きの
汎用パス**を通り、デコードワーカーが MB 単位で確保・解放する裏で UI スレッドが待たされていた。
Rust に GC は無く、`Vec` の確保はそのまま `HeapAlloc` へ行く。

対処は 2 段階:

1. **上限が決まっているバッファを使い回す** (`colorize::mono_tone_axis` の thread-local scratch)。
   その区間は 12.2% → 95.6% busy。ただし**待ちは隣の段へ移動した** — 共有ロックの典型。
2. **`mimalloc` を `#[global_allocator]` にする** (`src/lib.rs`)。スレッドごとの領域を持つので
   競合が構造的に消える。**フレームの待ち 63% → 5%**、5ms 未満のフレーム 91.5% → 99.0%、
   60ms 超 0.22% → 0.02%。全バケットが 96〜98% busy になった。

**教訓**: 遅いフレームを見つけたら、割り始める前に **1 回だけサイクル数を測る**。
「計算しているのか、待っているのか」で打つ手が全く違う。

### 恒久的に使える計装

perf ログ有効時のみ動作し、無効時は時計を読まない:

- EPUB の本を開く時間は `epub_open.begin` から同じ論理キーの `epub_open.first_display` まで。
  後者の `placeholder=true/false` で固定済み世代のページ数 cache 先出しと列挙待ちを分ける。
  stamp 解決・管理画面の DB 一覧と削除予約は worker に置き、UI の `image_metas` は表示専用。
  列挙完了後の EPUB `pdf_meta` 保存も `epub-pdf-meta` worker が行い、UI は cold catalog を開かない。
  EPUB のフォルダ代表ピンも UI で stat せず、要求には worker 解決印だけを付ける。

- `frame.begin` の `prev_update_ms` / `prev_update_cycles_per_ms` — フレーム全体の実行率
- `frame.begin` の `prev_update_start_t` / `prev_update_end_t` — 前フレームのouter update実区間。
  既存の終端Instantと経過msを使い、時計読取を増やさない。frame.beginはupdateの途中なので
  そのtを開始時刻とみなさない。旧ログの開始推定は近似として表示する。
- `frame.begin` の `prev_outside_ms` — eframe の描画と present (= 自分のコードの外)
- `ui.update_breakdown` (23 段) / `ui.fs_render_breakdown` (56 段) — 各段の `_ms` と `_cycles`
- `ui.other_worker_polls_breakdown` — OtherWorkerPolls が **50 ms 以上**のときだけ、
  `n` / `start_t` / `end_t` / total と details_meta、search_debounce、global_search_events、
  prepared_adoption、tag_prewarm（結果 poll と検索結果への prewarm）、video_pin_fetch、other の
  `_ms` / `_cycles` を記録する。子区間へ入る間は親の計測を止めるため、各段は排他的で加算可能。
  全体の開始・終了は既存update recorderのmarkを共有し、外枠用のcycles syscallを増やさない。
  空の結果pollや期限前のdebounceでは区間を開始せず、軽い確認時間はotherに含める。
- `log.slow_io` — 通常 / perf logger の mutex 待ちまたは保持が **50 ms 以上**のときだけ、
  `logger` / `operation` / 呼出元 `call_site` / 実行 `tid`、`start_t` / `acquired_t` / `end_t`、
  `wait_ms` / `hold_ms` / `write_ms` / `flush_ms` / `auxiliary_ms` を記録する。
  auxiliary は通常 logger では rotation、perf logger では診断キュー出力の時間。
  write / flush / auxiliary は hold の内訳であり、hold へ再加算しない。
  `holder_tid` / `holder_site` は待ち開始時の best-effort atomic snapshot（不在・更新中なら null）。
  長い待ちの途中で保持者が交代し得るため、同じ区間の保持側イベントとも照合する。
  mutex 解放後に128件の固定配列へ登録し、後続の perf event / flush が再帰しない raw write
  経路で出力する。登録・取り出しはそれぞれキューの `try_lock` を一度だけ試し、競合時に待たない。
  登録競合・満杯等の欠落は `log.diagnostic_dropped.count` に出る。取り出し競合では記録を保持して
  次回へ回す。キューのguardはJSON構築・ファイル書込の前に解放する。
  `t` は出力時刻でなく計測終了時刻なので JSONL の行順は時刻順とは限らない。
  終了・永久停止など後続の書込がない場合は未出力記録が残り得る。
- `thumb.load_phases` — 従来イベントに `offer_raster` / `stats` / `normal_log` / `perf_log` の
  `_ms` と計測区間の `start_t` / `end_t` を追加し、排他的合計から `unaccounted_ms` を求める。
  cyclesは各小区間でなくload全体の `total_ms` / `total_cycles` の対で測り、成功時の追加OS計測を
  2回に抑える。未計測の候補別 `_cycles` は省略し、ゼロで埋めない（旧ログの値は解析器で読める）。
  `prefill_db_ms` は offer_raster 内の類似索引 DB mutex + SQL の内訳で、二重に引かない。
  catalog mutex + SQL は既存 `cache_save_ms` 内。decode 内の render / orientation も引き続き内訳扱い。
  RAW half 現像の後続要求では `decode_ms` も再投入後の worker 区間内だけを測る。
  先行する executor 待機・half 現像時間は `raw_async_decode_ms` に分離し、
  `total_ms` / `total_cycles` / `unaccounted_ms` に含めない。解析器は区間外の参考値として表示し、
  その値から worker の重複区間を広げない。キャッシュ保存判断・既存統計の decode 時間は変更しない。

`python scripts/analyze_perf.py <path> hitches --ms 500` は遅い update の `n` で UI 内訳を対応させ、
明示区間または `t-total_ms` の重なりから logger / thumbnail を表示し、全カテゴリの時刻空白も出す。
`frame.begin.prev_update_ms` のouter App::update全体と、`ui.update_breakdown` のinner update_frame
段別内訳を同じnで併記し、innerが短くてもouterが閾値以上なら報告する。末尾perf書込等はinnerの外。
次のframe.beginがない末尾フレーム等ではouter未計測と示し、innerを全体とみなさない。
通常ログの長い hold/write/flush と複数 tid の wait が一致すれば共用 logger 待ちの根拠になる。
UI の tag/pin だけ長ければ同期 DB 経路を調べる。低 cycles と全体の空白だけでは paging と断定せず、
未計測時間が残る場合は OS trace の待機スタック・disk I/O・hard fault を併用する。
process memory の毎フレーム sample は追加していない（page-fault 種別の確定には OS trace が必要）。

**待ちを疑うときは `_ms` と `_cycles` を必ず対で読む。**

---

## 2. 非同期 I/O の実装テンプレ

§1.482段Dの即時AI失敗通知は既存の結果poll内で現役jobを検証し、固定分類・数値だけから短い本文を一度作る。UIで詳細ログの読取り、ORT/DXGI照会、保存、worker待機を行わない。hover表示と明示コピーは既存toastのactionで処理し、新しいmodal、監視thread、再試行や周期起床を追加しない。

### FTS 起動整理と失敗表示 (§1.367)

metadata manager worker の所有範囲 cleanup/Failed reconciliation は supervisor spawn 前に行うが、
`IndexerManager::new`、IndexerInit の result送信、overlay解除、Ctrl+G の manager 準備完了は
その worker の完了を待たない。UI は manager の在メモリ maintenance snapshot と typed Full outcome
だけで失敗/次回再構築を表示する。描画・toast確認のために SQLite pending の読取、SQL、I/O、
wait/retry を追加しない。トレイで toast を見逃してもお気に入り編集で予約状態を確認できる。

起動 count 点検は常時実行し、feature gate は撤去した。利用者承認の軽量A/Bを設計リードが
実施し、観測した起動費用の差はノイズと判断して採用した。[採用記録 §7.4](fts-integrity-plan.md#74-起動点検の採用判断-2026-10-11)
に条件・結果・未測定範囲を残す。worker配置や単発fixtureだけで全環境の「追加費用ゼロ」とは
扱わない。他 workerとのCPU/I/O競合やFailed大量時の費用は残り、perf eventで追跡する。
点検completionを待つ起動 barrier を足さない。

EPUB の事前確認と変換もこの境界を使う。`EpubConvertState` が取消 token と結果 receiver を持ち、
UI は `try_recv` で確認・進捗・完了を受け取る。`inspect` と `convert` の起動、元 EPUB の読み込み、
WebView2、PDFium 検証、キャッシュ公開はすべて背景スレッドで行う。ダイアログの閉鎖、別のオープン要求、
アプリ終了では token を取り消し、Job に属する変換器を停止する。制限時間は 600 秒。

```rust
// (1) App に pending 状態を追加
pub(crate) struct XxxPending {
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<XxxResult>,
    // 必要なら identifier (idx, key, seq) を追加
}

pub struct App {
    pub(crate) xxx_pending: Option<XxxPending>,
    // ...
}

// (2) 起動: 既存 pending を cancel、スレッド spawn、結果を後で受ける
pub(crate) fn start_xxx(&mut self, ...) {
    if let Some(p) = self.xxx_pending.take() {
        p.cancel.store(true, Ordering::Relaxed);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_w = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();
    // snapshot すべきデータは Clone してスレッドへ渡す
    let input_snapshot = self.some_data.clone();
    std::thread::Builder::new()
        .name("xxx-worker".to_string())
        .spawn(move || {
            // 重要: 途中で cancel チェック。タイトなループ内に入れる
            if cancel_w.load(Ordering::Relaxed) { return; }
            let result = run_xxx(&input_snapshot, &cancel_w);
            if cancel_w.load(Ordering::Relaxed) { return; }
            let _ = tx.send(result);
        })
        .ok();
    self.xxx_pending = Some(XxxPending { cancel, rx });
}

// (3) UI スレッドで毎フレーム poll
pub(crate) fn poll_xxx(&mut self) {
    let Some(p) = self.xxx_pending.as_ref() else { return };
    match p.rx.try_recv() {
        Ok(result) => {
            // キャッシュに merge (キー単位の insert、全クリアはしない)
            self.xxx_pending = None;
        }
        Err(mpsc::TryRecvError::Empty) => {}
        Err(mpsc::TryRecvError::Disconnected) => {
            self.xxx_pending = None;
        }
    }
}

// (4) update() の終端付近で poll + 次フレーム要求
self.poll_xxx();
if self.xxx_pending.is_some() {
    ctx.request_repaint(); // egui は dirty がないと sleep するので明示要求
}

// (5) フォルダ切替・コンテキスト無効化で cancel
if let Some(p) = self.xxx_pending.take() {
    p.cancel.store(true, Ordering::Relaxed);
}
```

### 2.1 edit materialization worker

local-adjust / conceal の表示用 materialization は、このテンプレに従う短命 worker である。
UI スレッドは source snapshot と DB path / page key を要求へ詰め、`local-adjust-render` /
`conceal-materialize` を起動するだけにする。worker 側で lazy DB read、JSON / deflate decode、
mask resize / raster、CPU compose までを行い、UI 側は `try_recv`、generation / key 検証、
GPU upload だけを担当する。通常の local / conceal pending map は viewer context と一緒に
swap / park / drop され、同じ idx の再要求は古い worker を cancel して最新 1 本へ置き換える。

GPU upload は `last_edit_materialize_upload_frame` を共通予算にして **1 フレーム 1 枚**に
制限する。複数結果が ready でも残りは pending に保持して repaint を要求し、表示中ページの
ready result を先に選ぶ。この予算には local / conceal 本体だけでなく、layer bypass preview、
prefix preview、CPU 完成済み `edit_result` の lazy texture 化も含む。

`--perf-log` の構造化イベントは cat=&quot;edit_materialize&quot; で、`kind` と `stage` は次の組合せ:

| `kind` | `stage` | 計測範囲 |
| --- | --- | --- |
| `db_read` | `local` / `conceal` | SQLite の read-only open とページ payload 取得 |
| `decode` | `local_json` | local-adjust の `layers_json` deserialize |
| `decode` | `conceal_deflate_json` | DB payload の展開・deserialize (作業用マスクの寸法決定は `conceal_enter`、比較は `conceal_compare` と `conceal_compare_decode`、保存は `conceal_save` に記録) |
| `raster` | `local_mask_resize` / `conceal` | local mask の source 寸法合わせ、conceal shape rasterize |
| `compose` | `local` / `conceal` | source 解像度での各 edit 合成 |
| `upload` | `local` / `conceal` / `local_bypass_preview` / `local_prefix_preview` / `edit_result` | UI スレッドでの `load_texture` |

各イベントは対象 `key` / `seq` と `ms` も持つ。`upload` だけが UI thread stage であり、
DB / decode / raster / compose の長さと分けて追跡する。

### 2.1.1 外部受け渡し実体化 worker

外部ツールへ ZIP / PDF page や加工済み画像を渡す materializer も同じ境界を使う。
§1.329 の対象列挙・Stack 展開・ページ編集 snapshot は UI から読むため、単一の Preparing owner が
1 frame 最大 128 entry / 経過 2ms の cursor に分割する。modal を全件構築より先に開始し、
一覧 index / 所有 context / items generation / typed source identity を保つ。RealFile のページ探索を
せず、旧内部入口の source map も一度だけ分割して作る。LUT / AI 材料などの不変 snapshot は
要求内で共有し、各対象から一覧全走査や巨大 clone を繰り返さない。単一対象の予算超過は perf で検出する。
準備中は所有 context の mutation / close と明示 cancel / supersede で破棄し、別 context を巻き込まない。
具体的 source の確定後はナビ移動で取消さず、明示 cancel / 新要求 / 終了の既存 generation 契約を維持する。
ファイル metadata、補正 DB の read-only open / SELECT、ZIP read、decode、合成、encode、リストの
検証・作成・行単位書込み・flush / close、外部起動は `external-tool-materialize` worker に閉じる。
元動画だけを渡す場合もリスト API が directory 初期化を worker で済ませ、UI で I/O を行わない。
UI は atomic progress と completion channel を poll する。worker は実体化後、UI が同じ frame の
進捗 modal の Cancel / Esc を先に処理し、frame tail で materializer generation を検証して
launch ACK を返すまで待つ。進捗表示後に積まれた新要求は次 frame の checkpoint まで ACK しない。
ACK 後はキャンセル操作を表示しない。準備 cursor と worker の待ちを UI の sleep / try_lock で代用しない。
一時 directory の起動時孤児回収と終了時削除も専用 worker で行い、UI から `read_dir` / 再帰削除を呼ばない。

§1.975 P0 では、素材の読み込みと画素の出力を `materializer::EditRenderer` へ分離する。
worker が `EditRenderer::new(Option<RawDecodeContext>)` で作り、補正 DB 群を初回に read-only で開く。
`render` は `MaterializeSource`、任意の `MaterializePageEdits`、PDF 長辺、RAW 明るさ、cancel と
呼び出し側の継続確認関数を受け、`ColorImage` と AI 結果を返す。単ページと見開きが対象で、
`VideoFrame` は拒否する。一時ファイル・cache・generation・起動 ACK は持たない。
外部ツールでは `MaterializeSession` がこの部品を所有し、cache 判定前の編集読み込みと、
stamp / decode で共有する EPUB read target の寿命を従来どおり保つ内部経路を使う。
DB / フォント読み込みの継続確認位置は変えず、従来の `check_current` を呼び出し側から渡す。
付箋ボードの App / UI / worker からの呼び出しと、既存 clipboard 経路の載せ替えは P0 に含めない。

P2c-2 では App の付箋入口をメモリだけの `materialize_settings_snapshots(stage)` と既存の素材記述子の構築へ接続した。
外部ツールの `materialize_request_snapshots` は未準備の見開きから同期回転 DB 参照へ進むため、付箋からは呼ばない。
付箋は `bake_stage_clipboard`、外部ツールは従来の `bake_stage_external_tool` を使い、既存捕捉の結果を保つ。
付箋の全画面受付は描画済みレイアウトか検証済みの見開きキャッシュだけで組を決め、
未準備なら「表示の準備ができてから付箋にしてください」と断る。単ページへ暗黙に切り替えず、
ナビ/見開きキャッシュの構築・回転の DB 読み出しは行わない。Grid 受付も全画面の組を解決しない。
UI は source・有効補正・AI/LUT 等を捕捉するだけで、保存済み編集・crop・フォントは準備 worker が読む。
一覧・画像閲覧の受付位置と既存コピーは変更せず、新しい DB 読み込みやデコードを UI へ追加しない。
メニュー/管理画面を開く際の `EnsureStarted` は起動の要求だけで完了を待たず、一覧は board の snapshot と repaint で更新する。
設計担当の初版の関連840件・スナップショット成功は利用者から報告済み。
独立レビュー P2 対応ではキャッシュ未準備の拒否・準備済み/描画済みの組・DB 読取回数の回帰を追加したが、修正後のビルド・テストは未実行。

### 2.1.2 AI runtime 初期化 owner

DirectML用DLLの展開と `ort::init_from` は `AiRuntimeInitOwner` の専用 worker が一度だけ実行する。
App / Remote / external materializer は同じ owner の `Ready(Arc<AiRuntime>)` / `Failed(Arc<AiError>)`
terminalだけを使い、UI threadでは待たない。background requestの待機はCondvarとrequest cancel /
generation確認を組み合わせ、request終了時は初期化完了を待たずに抜ける。worker spawn failure / panicも
Failedをpublishして全waiterを起こすため、Initializingを永久状態にしない。

final AIの表示要求はInitializing中に暫定合成を保持するが、owner completionのrepaint後、job無しの
暫定cacheを必ず再評価する。Readyなら元の一回要求をqueueし、Failedなら通常合成をcompleteへ昇格する。
owner外constructorやUI側の同期fallbackを足してはならない。

### 2.2 キャンセルの置き場所

3 箇所で cancel できるようにするのが基本:

1. **新規起動時**: 新しい `start_xxx()` で古い pending を cancel (連打時は最新だけ活かす)
2. **コンテキスト終了時**: `close_fullscreen` / `start_loading_items` (フォルダ切替) で
   対応する pending を cancel (無効化されたインデックスで結果が書き戻されない)
3. **ループ内早期離脱**: worker の長いループ内で `cancel.load(Ordering::Relaxed)` を
   定期チェック (タイルデコード / マッチング等の per-item ループ内に入れる)

### 2.3 キャッシュへのマージルール

worker が途中で新しいエントリを読んだ場合、結果を UI に返して `cache.insert` させる。
`cache.entry(k).or_insert(v)` で「既存キーは上書きしない」にすることで、並行する別の
worker や UI 側の優先書き込みを尊重できる。例: [execute_search](../src/app.rs) の
`xmp_additions` マージ。

### 2.4 latest-value 永続化 writer

状態全体の小さな snapshot を頻繁に保存する場合は、要求ごとの短命 worker ではなく単一 writer を
使う。UI は正本状態から完全 snapshot を作って共有 latest slot を置換し、worker は I/O 中に届いた
中間値を捨てて最新値だけを次に書く。書き出しを 1 本へ直列化することで、古い内容が新しい内容の
後から完了して上書きすることを防ぐ。各 snapshot に単調 revision を付け、終了時だけ最新 revision の
完了まで Condvar で flush する。通常の `App::update` は slot 置換と notify だけを行う。

実例はリネーム移行ジャーナル (`RenameMigrationJournalWriter`)。内容の正本は App の in-flight + FIFO
queue + boot-retry のままで、worker は JSON の write / remove / rename だけを担う。起動時 load は、
前セッションの回復 entry を新規 enqueue の保存で消さない順序が必要なため、最初の enqueue / poll
前に同期で 1 回だけ行う。非同期 load に変える場合は Loaded になるまで enqueue と移行開始の両方を
保留する typed state が必要であり、保存だけを先行させてはならない。

---

### 2.5 静止画シーク回転 reader の所有境界

`RotationCache` は既存の item-index 回転 map と `StillSeekRotationsPending { cancel, rx,
generation, requests }` を一緒に持つ。`ViewerContextBundle` は従来の `rotation_cache` の
交換・退避経路をそのまま使い、fork の clone は確定値だけをコピーして pending を共有しない。
detached の述語・viewport routing・ジェスチャ・サムネイル要求の ownership は変更しない。

- 新しい取得範囲は古い pending を cancel する。同じ範囲を待つ frame は再起動しない。
- 列/preview が要求を持たなくなるとき、fullscreen 終了、items 差し替え、回転値の失効、
  metadata import による cache 置換、owner の drop で対応する pending を cancel する。
- worker は open 前・ページごとの SELECT 前・結果送信前に cancel を確認する。
- poll は items generation を照合し、`entry.or_insert` 相当で新しい UI の回転を優先する。
  他 context の cache・token は触らない。結果到着時に起点 viewport を wake し、UI は待機しない。

`--perf-log` の `still_seek.rotation_read` は worker の DB open + read 時間 (`ms`)、件数、
失敗有無を持つ。保存回転が未確定の表示と見開き依存は [display-pipeline.md §1.6](display-pipeline.md#16-静止画シーク列プレビューの保存回転) を参照。

**操作時の設定保存は今回の明示的な例外として残す。** 列の開閉・バー/列固定の
`settings.save()` は毎 frame ではなく、設定が変わる操作時だけ呼ばれる。
2026-09-07、隔離した設定 DB + お気に入り上限 100 件で実 API を 51 回測定した結果は、
初回（世代バックアップ込み）8.319ms、以後 50 回の中央値 2.111ms / p95 3.206ms / 最大 6.176ms。
測定コマンドは `cargo test -p mimageviewer --lib still_seek_settings_save_measurement -- --ignored --nocapture`。
これはこの環境の測定であり、低速ディスクでの上限保証ではない。全設定 snapshot の保存・
最初の user save の世代管理を共有しているため、列の操作だけを非同期にすると他の同期保存より
古い snapshot が後着する可能性がある。頻度と測定値を根拠に今回は維持し、非同期化する場合は
全 Settings writer の順序保証をまとめて扱う。「描画時の回転 read は非同期」と、
「設定変更操作まで含めて一切同期 I/O がない」は区別する。

動画の音量 wheel と速度 wheel は、限定的な例外として1イベントごとに同期保存する。
連続入力の保存をまとめるのは、両方を合わせた後続の改善で扱う。

### 2.5a 入力欄の履歴を 1 件ずつ消す操作の保存 (§1.1074)

履歴の各行の × による削除は、UI スレッドの同期 I/O を避ける原則に対する限定した例外とする。
`App::remove_recent_folder_entry` / `App::remove_search_input_history_entry` は、実際に一覧が変わった
ときだけ `settings.save_checked()` を 1 回呼ぶ。フォルダは先に `sync_quick_folder_settings()` で
表示側の変更を設定へ反映する。既存の全件クリア (`execute_clear_recent_folders` /
`execute_clear_search_input_history`) と同じ経路・保存順序を使う。

利用者の × の押下に限り、毎 frame の描画やキーのリピートでは保存しない。削除だけを worker へ移すと
他の Settings の保存との順序が食い違うため、この操作の同期保存を認める。低速ディスクでの上限保証や
設定保存全般の同期 I/O を認めるものではない。非同期化するなら Settings writer 全体の順序保証と
まとめて扱う。設計は [history-row-delete-plan.md §5.3](history-row-delete-plan.md) を参照。

### 2.6 外部再走査: 実サブフォルダの mtime だけでは一覧を差し替えない (v4.3.0)

利用者報告 (2026-10-01、[バックログ §1.314](next-release-backlog.md#1314-サブフォルダ内の一時ファイル作成削除で親一覧がちらつく--最小設計で修正-2026-10-01)):
ダウンローダーがサブフォルダ内の `.part` を作成・削除すると、親のグリッドが繰り返し更新される。
設計担当のコード調査では、NTFS が子フォルダ自身の mtime を更新し、親の NonRecursive watch →
`poll_current_folder_watch` → worker 再走査 → `apply_external_rescan` の内容シグネチャ比較が
`load_folder_with_scan` を呼び、全サムネイルを Pending に戻してキャッシュを破棄する経路が原因。

`signature_from_scan` は既存の全 stamp hash と、実 `GridItem::Folder` の mtime だけを除く
listing hash を単一の `FolderScanSignature` に持つ。外部再走査では worker が scan と signature
を一緒に返し、UI は既存の owner / generation / 削除中 / 失敗 / current folder 判定後に比較する。
path・種類・ファイル mtime / size・ZIP / PDF / EPUB / 変換書庫の stamp が同じなら、適用済みの
signature と親フォルダ mtime だけを進めて終了する。items / items generation / image_metas /
サムネイル / sort / 遅延 metadata / cache は触らない。それ以外は既存の全面 reload を使い、
main viewer 中は既存 `folder_refresh_pending` に先送りする。無視した走査は既存 pending を消さない。
Resumed の親 mtime ふるい、通知時のふるい bypass、走査中通知の再予約も維持する。

利用者が受け入れた仕様: 一覧を開いている間、実サブフォルダの「更新日時」列・tooltip・日付 sort は
一覧を開いた時点の値を維持する。代表サムネ要求もその時点の stamp を使うので、画面外からの再要求は
同じ cache row を参照する。再利用可能な cache hit では、子フォルダの mtime 変化だけを理由に
再選定しない。既存の proof 失効／cache miss／idle 品質 upgrade による再生成は維持する。
開き直し／「最新の情報に更新」では従来どおり最新の mtime と代表を取得する。
無視した走査の後でもファイル追加などの実変更は listing hash 差分で reload する。

簡素化の判断 (利用者、2026-10-01): per-listing session で自動代表を固定する B1 は実装しない。
代表は PC の各ビュー・aggregate・Remote・idle upgrade・pin seeds の共有 cached product であり、
一覧ごとの選択には共有状態が必要となる。旧 `v430-folder-refresh` の独立レビューでは組み合わせごとに
新しい P2 が出続けた。mtime だけの再走査を無視する最小設計で、開いている一覧の代表も安定するため、
session state／catalog／Remote・IPC の変更を避ける。

次の版の設計変更 (利用者2026-10-13夜、R10・LISTrev13独立設計レビューACCEPT・実装／自動検証完了、2026-10-14):
[§1.375 R10](section375-operation-reconcile-plan.md) は前回／今回の走査の行signature
（名前・種類・サイズ・更新日時・投影後順序）をworkerで比較し、一致時だけinstall・世代更新・
install起因thumb再要求を省く。UIは元context・source・世代・投影条件と前回記録の有効性を確認する。
全表示snapshot・DB metadata共有storage・UI全件clone・追加同期I/Oを使わない。
Delete成功行の除去は同じownerの前回記録へ反映し、非表示候補の繰上げは今回走査の差分として扱う。
購読・dirty／cutoff・rescan・記録を元contextに閉じ、forkは記録を継承して新ownerへ束縛し、
R10当時は独立購読を登録後scanで始めた。2026-10-15の[C1追補](detached-snapshot-reader-plan.md)では
非main readerの受動購読を開始せず、promote時もwatch／受動scanを既存workerへ退役する。
main／linkedの観測と兄弟のdirty／要求は維持し、能動Operation／BookAppend系の終端・保留は残す。
sidecar stampと別context／RemoteのDB反映資格は判定外。自動更新ではsidecarを取込まず、
未反映のDB値・外部sidecarは明示GridReload／開き直しで反映する。defer→一覧復帰・restart・
Resumedでも自動originを保持し、その直後の明示更新／通常openは設定どおり取込む対照試験を行う。
実Folder mtime-onlyの観測値と表示metadata・sort・代表要求stampの分離（§1.314）は維持する。
代表選択保持・cache key／payload変更・旧cache移行は撤回し、CPU／GPU eviction・予算・
画像／保存両終端・request ID相関を変更しない。install省略中は現在の画像と要求が残るが、
通常のeviction後再読込・idle upgrade等で代表は変わってよい。手動pin設定は解除しない。
1万／10万行でUI／worker時間・割当量・install回数、Delete後の描画／scroll時の同期DB query数を
測定済み。opt-level=2の100k行初回記録はmedian 8.353／max 10.949 ms、worker比較0.717 ms。
Equal UI pollはdebug 0.551 ms、Delete後のheadless描画／scrollの同期DB read差分0回。
constructor単体・headless測定であり実アプリの最大frameを示さない。自動gateと最新dev成功、
実機確認待ち。詳しい条件・全結果は設計書§8.2へ残し、旧方式の結果をR10の受入証拠に流用しない。

## 3. GPU テクスチャアップロード

3D 写真（段 B、2026-11-07、実装・独立レビュー中）は元画像全量を CPU へ戻さない。
表示 source を GPU で blit / mip生成し、504×504と長辺最大1536のガイドだけを
bounded readbackする。UI は `map_async` と `PollType::Poll` / 非blocking receiverだけを使い、
待機・decode・推論・ファイルI/Oを加えない。readback完了後の bounded画素コピーと、
worker結果の小さい `R16Float` uploadだけをUIで行い、深度mapの採用・uploadは1 frame最大1件とする。
ReadingBackは可視viewportだけ継続repaint、推論完了はworkerが要求元viewportを起こす。
自動運動は可視中に再描画し、マウス追従は収束後に止める。通常sourceの再準備は既存の
final/edit/upload ownerへ戻し、3D専用のdecode/upload列を増やさない。
深度待ち（素材NotYetを含む）は2Dを保ったまま非モーダルの状態箱で知らせる。150msの提示gateは
仕事の生存判定に使わず、gate到達用の遅延wakeと、箱が見える間だけの33msバー再描画を持つ。
Ready / Failed / OFF、およびhidden / minimizedでは箱由来の再描画を予約しない。
Dの取消・ページ送りは既存の要求ownerに任せ、同期の初期化待ち・推論待ちを追加しない。
検証の完了状況は [3D設計 §10](depth-parallax-plan.md#10-実装の段階-codex-への委任単位) を参照。

`ctx.load_texture(name, ColorImage, options)` は UI スレッドで同期実行され、内部で
wgpu の queue.write_texture が走る。20MP RGBA (78MB) で 26-58ms かかる。

### 3.1 ペーシングパターン

フルスクリーン prefetch は 1 フレームに 10 枚以上の画像を完了させることがあり、
これらを UI スレッドで連続アップロードすると UI が 500ms+ 固まる (2026-04 実測: 535ms)。

対策:
1. worker はデコード結果を `FsLoadResult` で送る (この時点では ColorImage、GPU 未アップ)
2. UI は完了を `fs_upload_backlog: Vec<(idx, FsLoadResult, seq)>` にステージ
3. 1 フレームにつき **最大 1 枚**だけ `ctx.load_texture` する
4. 現在 `fullscreen_idx` に対応するエントリは即時アップロード (表示遅延ゼロ)
5. backlog が残っていれば `ctx.request_repaint()` で次フレーム継続

v2.13.0 で一度削除したページ送り通過表示は、2026-08-12 にページ単位表示の physical held
level を owner として再実装した。単一ページ / 見開きとも ready な色忠実低解像度 rendition を
描く間は full decode / final effect / AI producer と `fs_upload_backlog` の回収を保留する。
rendition が無く materialized source を描く間は target 自身の producer / consumer だけを同じ
pacing 下で許可し、target 外の先読みを保留する。release 後は current display unit を通常
materialized path へ戻す。要件・計測不変条件は
[display-pipeline.md §2.5](display-pipeline.md#25-ページ送り中の表示規則-実装の正本) を正本とする。

静止画の `DISPLAY_IMAGE_TEXTURE_OPTIONS` は level 0 upload の直後に vendored `egui-wgpu` の
render pass で mip chain も生成する。CPU resize や I/O は増えないが、GPU upload slot 1 件あたりの
仕事量と VRAM は増える（完全な chain は level 0 の約 1/3 追加）。したがって mipmap 対象を同じ
`fs_upload_backlog` のペーシング下に置き、サムネイルや animated frame へは広げない。
wipe/diff比較はpair生成時、360度パノラマはbase upload時だけ同じGPU生成を行う。比較callbackは
現在の1組だけを保持し、再準備時には旧組を新規確保前にdropする。右下のピン表示はpin workerが
72x54以下へ縮小した専用textureを使い、UI threadでフル解像度textureを追加uploadしない。
360のsettle overlayは画面解像度相当なので1 mipのままにする。連結読みのtexel上限は完全なmip chainと
同時保持するerase / local-adjust / conceal / edit / final composite / comic / adjustment textureを
TextureIdで重複排除して見積もり、補正レイヤーの比較previewも同じkeep-set evictionへ追従させる。

### 3.2 サムネイルアップロードは8枚/frameを維持

サムネイルの `load_texture` はGPU uploadを伴うため、既存の上限8枚/frameを維持する。
上限超過のColorImageはcontext-localな `ThumbnailRequests` が要求と一緒に所有し、
sourceのFinalizedが先に届いても画像の採用/破棄まで再enqueueを許可しない（§1.360）。
表示がEvictedまたはLoaded高画質化中でも同じ契約であり、backlogを増やして予算を迂回しない。
新しい同期I/O・decode・待機・timerは足さず、keep外動画retry全件の毎frame走査もしない。

---

## 4. 新機能追加時のチェックリスト

§1.1122 段2cのTensorRT更新案内はlifecycleの `builtin_engine_set()` だけを読む。
空なら `request_builtin_engine_set()` を頼み、判定が届くまで案内を出さない。
成功後のパック使用量は `trt-pack-sizes` が、UIで捕捉したパスを背景で数えて受信口へ返す。
環境設定は非待機で結果を採用し、閉じる・削除で受信口を捨てる。終了threadの取得結果だけを回収し、
UIで `INSTALL_OK`・エンジンの再確認や進捗待ちをしない。既存の環境設定初期化時の同期走査は本項の範囲外。

音声出力の一覧は `audio-device` の Enumerate へ要求し、環境設定は結果を非同期で受け取る。
現在の R の表示は公開済みの値だけを読み、UI で確定待ちをしない。service 内からの R 参照も待機しない。

動作レート R の解決は設定確定後に FIFO へ送るだけとし、UI は待たない。
R の公開を待つのは bridge の読み込み worker。demux は出力の初回結果だけを期限付きで待つ。機器への問い合わせは `audio-device` に閉じ込める。

§1.1114 の共有・排他音声出力は `audio-device` の FIFO で機器の解決・形式取得・開閉を行う。
UI は要求を作って送るだけで待たず、demux が初回の確定を待つ。終了は source の短い buffer lock で即時失効し、
物理 stream の drop / join と、その前に無音を流し切る待ち (§1.1351) は service に任せる。warm-up の150msは受信期限として扱い、後続要求を止めない。
`audio_out` の device_request / device_open / output_ready / output_revoke と、要求 ID に結び付けた
実サンプル消費の最初・最後の時刻で、待ち行列・open・解放と曲間を区別する。
排他は service が `audio-exclusive` を起動し、COM/client の取得から解放までその描画スレッドで行う。
音声 event と停止 event の有界待ちを使い、UI は停止・join を行わない。形式・レートの問い合わせは Enumerate 内で行い、
環境設定は受信済みの候補だけを表示する。`device_format` に backend・R・形式・endpoint・fallback の理由を残し、
排他の `stream_open` / `stream_end` も要求 ID と結び付ける。機器操作中は AudioBuffer の lock を持たない。

§1.1051 の HQ モデルの判定・旧原本の必要な hash は UI 前の起動段に置く。
検証未完了は保存値を変えず、起動後1回の通知にする。独立した開発 CLI (bench/compare/TRT smoke) は明示 data_dir で開始時1回だけ同じ段を通す。
以後のパス解決はモデルを読む worker / CLI だけがメタデータと小さい manifest を読む。
App 共通の `HqSetup` は起動段で導いた受付 bool と共通 addon worker の完了を保持し、描画・モード受付はメモリ値だけを見る。検証未完了も受付可とし、モデル解決で既存の失敗に任せる。
取得・照合・配置は既存 `ModelAddon` worker。UI でモデル I/O・hash・join をせず、長い取得も閲覧を止めない。
モードの確定と保存は既存の初回設定・環境設定・Settings 保存経路を使い、取得完了だけでは mode を変更しない。
未取得の test-script overlay は起動段で拒否する。実機の応答性・Rust 検証は設計担当待ち。

GPU メモリ不足の通知 (§1.1058 段 B) は、推論の guard が数える件数で遅延起動する `gpu-pressure` 1 本が選択 GPU の LUID を指定して DXGI を標本化し、件数 0 の 3 秒後に自分で終了する。標本の 1 秒待ちと終了猶予は Condvar、UI は起動中 1 回のトーストの判定だけで atomic を読み、DXGI・D3D12・PDH の問い合わせや終了 join を行わない。サムネイル列と重なる左下の警告行は採らない。監視自身の panic は捕捉して監視を無効化し、判定解除とログ 1 回だけで終える。Mutex・Condvar の毒化は無視し、推論側の guard に panic を波及させない。

AI 着色 (§1.1020) の UI は導入 snapshot・利用可否・ticket の非待機の `state()` を読み、設定値を捕捉するだけにする。
モデルのファイル確認・取得・全 hash 検証・削除はアドオン worker、`cache/ai-colorize/` の読書き・可逆 WebP 変換・容量退去・全削除は
worker の共通 I/O mutex の内側で行う。`lookup_disk` を UI から呼ばない。`SanaInput` の輝度抽出・レベル補正・縮小・hash は
edit 境界の worker で一度だけ行い、表示 ensure から原寸画像を同期処理しない。
5 グラフの DirectML セッション作成・解放と 20 step の推論は専用 `ai-colorize-worker` が所有し、UI の受付変更は終わりを待たない。

`DisplayAdjust` の書き出し・編集コピー・実体化などは既存 worker が `wait_admission_blocking` で Checking の確定を待ち、
Blocking ticket で着色の結果か終端を待つ。どちらも Condvar と既存 cancel の確認を使い、UI へ完了待ちや join を持ち込まない。
操作全体の session lease はサービス内で即座に有効になり、次の UI frame を待たない。非モーダルの編集コピー・本への追加はその操作性を維持する。
導入完了の poll・受付/wanted の導出は `service_app_logic` に置き、画面や全窓の可視性に受付の確定を依存させない。

表示中は AI 着色以外を済ませた白黒の final を使い、仕上げの CPU 合成は既存 final-effect worker、texture 登録は通常表示/先読みの既存予算を通す。
通過 rendition だけは、有効な Applied のメモリ結果をサムネイル寸法で同期合成する既存の軽量経路を使い、推論やディスク読取りを開始しない。
`ai_colorize/infer`・`cache`・`session_load`・`admission` と `finish`・`display_wait`・`ready_to_finish` を記録する。
仕上げの観測には `finish_scan` (走査 entry 数・鍵照合数・開始数・ms) もあり、完了待ちの時間と UI 側の探索費用を分けて判断する。
実測・レビュー・実機確認の進行は [AI 着色計画](ai-colorize-1020-plan.md) の記録を参照。

場所欄の階層ボタン (§1.999) は、場所のパス文字列と既存の一覧・列挙要求の種別だけから描き、UI ではフォルダ列挙・属性取得をしない。矢印のメニューやサブメニューを開いたときだけ短命の `breadcrumb-scan` worker が Ctrl+→ と共通の候補判定と隠し属性の除外を使って列挙する。左端のドライブの ▶（§1.1035）も同じ worker 上で `known_folders::available_drives()` を取得し、`Drives` の要求と `Dir(root)` の子の要求を型で分け、UI ではドライブの応答を待たない。UI は `try_recv` と可視行だけの `ScrollArea::show_rows` で結果を描き、読み込み中・失敗・空を表示する。ROOT の描画末尾でその描画に無かったメニューの要求を取り消し、全画面・モーダル等で場所欄を描かない場合も残さない。古い結果はキャッシュせず、閉じると捨て、worker の完了や join を待たない。`nav/breadcrumb_list` に件数・ms・成否・取消・深さ、`nav/breadcrumb_open` に移動の入口を記録する。設計と検証状況は [場所の階層ボタン](breadcrumb-999-plan.md) を参照。

AI 連携 (MCP) の許可の保存 (§1.988、実装済み・検証待ち) は、`commit_agent_permissions` でメモリ上の `Settings` と `SettingsDb::live_agent_permission` (SQLite ロックと分離したメモリ専用ロック) を即時更新し、次の MCP 要求と実行中応答の再照合へ新しい許可と epoch をすぐ反映する。SQLite への書き込みは `App` がダイアログ寿命から独立して所有する単一 worker (`AgentPermissionSaver`、`agent-permission-save` スレッド、`Mutex + Condvar` の最新値スロット) へ委譲し、UI スレッドでの同期 I/O・`SettingsDb::inner` 待ち・`SETTINGS_WRITE_GATE` 待ち・終了時 join を行わない。worker は `save_browser_integration_worker` と同じ枠組みの `save_agent_permission_worker` 経由で `SETTINGS_WRITE_GATE` を取り、後続変更や終了で古くなった要求をゲート内でスキップしてから 9 キーだけを 1 transaction で保存する (`SAVE_GENERATION` は進めず、初回バックアップと保存抑止方針を維持)。終了時は `Settings::save()` より前に saver を閉じて旧要求の上書きを防ぐ。まれな書き込み失敗・worker 切断はログと警告トーストのみで終え、再試行・自動ロールバック・UI 同期 fallback は行わない (ダイアログを閉じた後も root の poll で通知を拾う)。`agent/permission_save` に所要 `ms` と成否 `ok` を記録する。コンパイル・自動テスト・実機計測は統括での確認待ち。

左ツリーの子フォルダの有無 (§1.941) は、描画範囲の key と現在の行集合の照合、node 状態からの矢印の導出だけを UI に置く。
閉じた行の確認は既存の `folder-pane-scan` thread で `read_dir` + `entry.file_type()` を使い、表示される子を 1 つ見つけたら打ち切る。
entry 上限・同時 2 本 (生存 thread 数)・demand 優先・範囲外での取消で負荷を抑え、採用は node 1 つの書き換え
(空の完全な列挙だけ従来の prune。prune は key の前方一致で子孫だけを処理)。`folder_pane/probe_enqueue`・`probe_settled` を記録する。
詳細と採用時間の計測は [設計](folder-tree-children-indicator-plan.md)。

パラパラ再生 (§1.995) の UI は既存の一覧・選択・回転・保存済みパスワードの暗号文を捕捉するだけで、
ファイル・DB の読取りや DPAPI 復号を行わない。数え上げと対象作成は同じ選択走査を使い、
スマートフォルダの離脱行を除き、対象が 1000 件を超えたら打ち切る。対象外を含むチェック全件の
並べ替えはせず、対象の index だけを並べる。メニューの可否は選択の持ち主ごとに一度だけ数える。
開くときだけ既存の VRAM 会計から予算を計算し、一覧のサムネイルを追い出さず全コマを保持する。
ファイル・ZIP・PDF の読取り、PDF ごとに一度のパスワード復号、デコード・縮小・回転は最大 4 本の専用 worker に置く。
PDF は既存 pool の `HighNormal` を使う。結果 channel は容量 8 とし、送信ごとに ROOT の repaint を要求する。
UI は非 blocking で受信し、texture の登録は `cumulative_frame_nr` が同じ出力フレーム全体で
32 MiB / 8 枚まで (最初の 1 枚だけ bytes の上限を超えても登録する)、mipmap なしとする。
全コマの準備後は時刻による位置計算と texture 1 枚の描画だけで再生する。
閉じると取消を通知して channel・texture を捨て、worker を待たない。設定は既存の保存経路を使う。
`flipbook/admission`・`open`・`decode`・`upload`・`ready`・`close` に件数・寸法・成否・時間を記録する。
`upload` は出力フレーム番号も記録する。`load_texture` は GPU 配送の前の delta 登録なので、
準備中の出力フレームの所要時間と照合して upload の実行費用を判断する。
詳細は [設計 §6・§13](flipbook-995-plan.md#6-準備-読み込みと-gpu-へのアップロード)。

AI 拡大 (§23) の UI は、モデルの材料・runtime owner・活動 lease をメモリから写すだけで、
ファイル / DB の I/O・モデル読込み・推論・完了待ちはしない。専用 worker 1 本が原画像を読み、
AI 拡大してから表示面・コマごとの予算へ縮める。既存の容量 8 の channel と texture 登録予算を使い、
添字ごとに置き換えるため、VRAM の一時的な重なりはその出力フレームで登録した量まで
(8 枚 / 32 MiB、最初の 1 枚の例外)。今回の準備の成否で失敗コマを外し、表示していたコマの位置は純粋な計算で対応付ける。
`flipbook/ai_prepare` にコマ数・拡大した数・拡大しなかった数・ms・完了 / 取消 / 失敗を最後に 1 件記録する。
AI 拡大と AI 書き出しの残り時間は、UI で経過時間と進捗から既存 helper を使って計算する。
書き出しも AI の読み込みは 1 本で、拡大した画素をキャンバスへ収める処理は worker 内に置く。

パラパラ再生の MP4 / GIF 書き出し (§22) は既存の `DepthExportWorkers` が所有し、
UI は設定と job の投入・非 blocking の進捗受信・取消の通知だけを行う。
この経路の UI スレッドの同期 I/O は「変更...」で開く OS のフォルダ選択画面だけとする (§24)。
保存先の解決とファイル名の例は、各コマに捕捉した見えている元パス・名前の文字列だけで作る。
設定は `settings.flipbook_export_options` を直接更新し、既存の終了時・トレイ退避時の保存に乗せる。
書き出しの画面から `settings.save()` は呼ばない。フォルダの作成、元ファイルと保存先の実体パスの照合、
更新日時の取得、スキップの判定、連番を含む最終保存先の決定も worker 内で行う。
画像・ZIP・PDF の再読込み、PDF パスワードの復号、回転・Lanczos3 での寸法合わせ・
余白色への合成、エンコード、一時ファイルと保存先の置換は worker 内で行う。
元画像の読み込みと保存回転は再生と共通の関数を使い、再生の縮小してから回転する順番と画素は保つ。
読み込みは最大 4 本、エンコーダへ渡し終えた次のステップから 8 ステップまでとし、
scoped thread がすべて終わってから終端イベントを送る。UI では join や完了待ちをしない。
書き出しの画面は再生画面の中のモーダルとし、書き出し中の再生設定変更や別の画像を開く操作を受け付けない。
`flipbook/export` に形式・寸法・ステップ数・所要 ms・保存した bytes を終わりに 1 件記録する。
詳細は [設計 §22](flipbook-995-plan.md#22-書き出し-sns-への投稿向け2026-12-05-追加)。

§1.951 段2の GPU 表示は `DisplayProbe` の OnceLock::get と AtomicBool の要求受付だけを UI に置く。
DXGI 列挙・D3D12 device の生成／UMA 照会・ASR の child inventory は短命 worker で行い、
完了後の repaint で表示する。モデルの目安は固定表の書式化だけで、計測やファイル I/O はしない。
`enrich_for_display` の primary vendor 同期照会を外し、TensorRT の判定は同じ関数を worker から呼ぶ。
プロセス固定の取得なので close/reopen では取消・再取得せず、UI の待機・join・周期 poll は追加しない。
`ai/gpu_display_probe` に取得時間・成功を記録する。実行時の応答性・GPU 実機確認は未実施。

tags.db の初回書込み前バックアップ（§1.935）は、読み取り専用の別接続の snapshot 固定だけを
呼出元で行い、全ページのコピーと世代回しを低優先度の短命 worker へ渡す。
import の毎 frame の判定は registry の `try_lock` で競合・in-flight を busy として返し、
sleep や完了待ちは行わない。バックアップ時間は既存の接続解放の5秒期限に含めない。
`db_backup/start`・`end` に開始・終了、所要 ms・コピーの bytes・結果を記録する。
UI からの既存書込み経路では snapshot 固定の短い同期 I/O は残る。コピー全体は UI に載せない。
詳細は [設計](db-backup-async-design.md)。コンパイル・自動テスト・実行時の計測は共有 runner での確認待ち。

マスクの自動検出（§1.914 段 2、実装・検証状況は §23）は同梱 YuNet と追加の Ultralytics detect / segment を使い、モデルの準備・前処理・推論・後処理を検出 worker に置く。
検出器一覧の `read_dir`（各 entry は `file_type()` を使う）・json・ONNX メタデータと形の読み取りは別の一覧 worker に置く。
CPU・最適化なしの一時 Session は worker 内で作って閉じ、動的分類数の確認推論もそこでだけ行う。
一覧の結果は App 共通の owner に保持し、UI は「読み込み中」の表示と受信だけを行う。フォルダの作成と Explorer 起動も worker。
UI が捕捉するソース画素は Arc の clone だけとし、受信は `try_recv`、取消はフラグで行って完了を待たない。
結果の図形追加と輪郭パッチの範囲書き込み、Undo の複製と表示用マスクの更新は既存の手描き 1 操作と同じ経路で、検出 1 回につき 1 回だけ行う。
パッチのための画像全体走査を足さず、補正レイヤーの `alpha_mut()` はパッチのループ外で 1 回だけ呼ぶ。
再合成・補完・保存も各ツールの既存 worker を使い、消しゴムの検出完了では補完を始めない。
推論層の計装に加え、`mask_detect/start`・`mask_detect/apply` と共有の `mask/texture_rebuild` を記録する。
開始・セッション準備・推論・後処理・追加は共通の `trace_label`（呼出元のツール名）で追う。
`ai/external_session_prepare` は worker 内のファイル照合・独立 lock 待ち・cache 取得 / load を計り、推論 callback は含めない。
`cache=hit/loaded` で取得と新規 load を区別し、準備失敗も記録する。検出層は label の値を解釈しない。
補正レイヤーの既存 `mask_preview_rebuild` も継続する。大画像での反映費用と実機の応答性は未測定。
Ultralytics は `ai/detect_ultralytics_preprocess`・`_inference`・`_postprocess` に形式・入力サイズ・件数・ms と共通 label を記録する。
詳細と未実施の検証は [自動検出計画 §6.1・§7.4・§10・§23](auto-conceal-detection-plan.md) を参照。

画像の結合 (§1.904 stage B) はbatchと同じsnapshotの1件関数・6ms予算を使い、準備失敗を対象ごとに保持する。
既知のsnapshot同期読込 (§1.177) を広げず、decode・合成・縮小・フォント計測・描画・encode・保存は専用workerへ置く。
プレビューは長辺1600px以内、generation一致の結果を1回だけtextureへ送る。設定・並びの変更はRenderを間引き、素材は読み直さない。
明示操作のプリセット保存は既存のsave_checkedと同じ扱い。layout / preview_load / preview_render / item / encodeのperfイベントを置く。
今回の実行測定・コンパイル・自動検証は共有runnerへ引き継ぐ。


§1.362 段 A の一括エクスポートは、出力先の作成・正規化・衝突判定、元の日時、
デコード・編集合成・リサイズ・メタデータ検査・エンコード・書き込みを既存の専用workerに置く。
UI準備に足した情報はsource_dir/source_extのパス・文字列演算だけ。
既存の6ms予算で読む編集snapshot、保存先初期候補のis_dir確認、開始操作のsettings.saveは既存経路を維持する。
新しい待機・UIのファイル読込・デコード・GPU操作は追加しない。
取消tokenはデコードと合成へ引き継ぎ、書込前に確認する。`export_batch/prepare` と
`export_batch/item` に準備、各処理区間、寸法・形式・結果を記録する。
終了結果のpollは非blockingで、警告付き終了を保持しても一覧更新は終端採用時の1回だけ。
自動検証・実機操作・性能測定は未実施で、設計担当の共有runnerへ引き継ぐ。

段 B の透かしも同じ一括 worker が所有する。フォント・ロゴは開始時に 1 回読み、
ロゴのデコード、アルファを考慮した縮小、文字描画と straight RGBA 合成は UI から呼ばない。
同寸法のロゴは直前の縮小結果を再利用し、`export_batch/item` の `watermark_ms` に合成区間を記録する。
素材読み込みは `export_batch/prepare` の時間に含む。UI の拡張子確認は文字列演算だけで、
存在確認の metadata は短命 `export-logo-check` スレッドに置く。ダイアログの `logo_check` は
確認ごとの専用 receiver を 1 つだけ持ち、選び直しや閉じる操作で旧 receiver を捨てる。
UI は try_recv だけで採用し、確認中も開始可能。画像の実読込は worker が開始時に行う。
段 B のコンパイル・自動テスト・実機確認は未実行。共有 runner での検証に引き継ぐ。

段 C のプリセット呼び出しは `BatchExportOptions` の clone だけで、画像の透かしなら
既存の `begin_logo_check` で確認ごとの receiver を置き換える。保存・削除の明示操作だけは
設計書 §8 のとおり既存の設定保存経路 `Settings::save_checked()` を同期で呼ぶ。
専用の書き込み worker や待機は追加せず、失敗はログと通知に残しメモリ上の変更を保持する。
段 C のコンパイル・自動テスト・snapshot PNG の生成は共有 runner へ引き継ぐ (実装担当では未実行)。

Ctrl+S / Ctrl+T（案 C）の最終列に対応する読書位置索引は検索workerで準備し、
`search / page_identity_prepare` に `surface`・`items`・`ms` を記録する。
Ctrl+S空クエリの空列だけは定数サイズの準備を同期実行する。完成結果の条件一致を確認し、
限定された検索recipeの採用時に公開するため、索引準備だけを理由に検索欄を無効化しない。
物理一覧のhydration/input gateは維持する。契約は[async-architecture.md](async-architecture.md)参照。
タグ結果一覧で欄を空にした場合も、条件照合済みの空の列・索引を既存の再検索採用で公開する。
検索前の一覧はその場で読み直さず、Esc / × で閉じたときに復元する。初回や子の一覧での空欄は一覧を変えない。
設計担当が関連テストを実行予定。実機・性能測定は未確認。実装担当は依頼によりcargo検証を実行していない。

§1.464 のツリー D&D は ROOT の表示済み pass の形と在メモリの受付情報だけで判定し、callback はファイルシステムに触らない。ボリューム照会・実体パス検証・転送は Shell worker に置く。
本棚パスの `book_root_path()` は既定で同期の既知フォルダ解決へ到達するため、毎 pass の述語・行の形・「貼り付け」の有効判定には含めない。利用者決定により、転送の投入時とツリーの「貼り付け」を押した時だけ、既存の操作境界と同じ関数を一回呼んで本棚自身・配下を拒否する。起動前 pin・resolver の共有・受付の保留は作らない。Ctrl+V は既存の `current_favorite_target()` で確認済みなので共通貼り付け関数から繰り返さない。
ツリーの右クリック「貼り付け」・一覧の Ctrl+V・一覧メニューの「貼り付け」は `start_shell_paste` に集約し、Shell の bind・query・`InvokeCommand` を常駐 `shell-paste` STA thread へ投入する。`OleInitialize` とメッセージポンプを保ち、呼び出しが戻った後も Shell の転送 proxy が使う apartment を生かす。UI は初期化・呼び出し・終了を待たない。worker が Shell に渡す時点のクリップボードを使い、読み取り・照合はしない。貼り付け中の追加要求と整理・D&D 転送の受付、mIV 自身のファイルの切り取り・コピーは通知して断る。画像・テキストのコピー、外部アプリのクリップボード変更は止めない。完了は転送完了ではなく動詞の呼び出しの完了で、root poll で修飾キーを同期し、失敗時は自分の番号の選択要求だけを取り下げる。ツリーの形式照会は従来どおりメニューを開いた時だけ行う。[設計 §2・§5.13](ui-sync-853-plan.md) と [ツリー設計 §7](folder-tree-dnd-plan.md) を参照。コンパイル・Rust テスト・実 Shell 検証は未実施。

Shell 貼り付け完了時の前面の返却は独立レビューの P2-1・P2-2 を受けて外し、R3-3 は未修正。
root owner が main でも操作の由来は示せず、`InvokeCommand` の戻りも Shell UI 終了・転送完了の証拠にはならない。
`0a065beed`・`e0036a17a` の復帰判定は試して外した案で、現在は前面を変えない診断だけを持つ。
main HWND は bind と invocation の owner に渡すが、サブ PC 担当の Claude の perf ログでは戻り時にも
`focused:false` で約 0.9 秒戻らなかった。理由は未特定で、(a) 進捗窓が残る、(b) main が disabled、(c) その他を
サブ PC の再確認で判別してから構造的な直し方を決める。[設計 §5.13](ui-sync-853-plan.md) を参照。
perf 有効時だけ、本物の `InvokeCommand` 直前と戻り直後 (計測出力・menu 破棄より前) に読み取り、
`shell_paste/foreground_after_invoke` へ開始時の前面、終了時の前面/root owner のクラス名と根が main か、
visible/enabled・process/thread 比較・前面 NULL かを一行で出す。未呼び出し時の診断 event は無い。
`shell_paste/end` の `focus_return` は削除し、R3-2 の `outcome=invoked|failed|start_failed|disconnected` は維持する。
`invoked` は呼び出し成功のみで転送の成否・中止を含まない。今回のコンパイル・テスト・レビュー・実機確認は未実施。

文字起こし表示（T1区切り3）のDB SELECTと署名取得は単一readerで行い、UI/presenterは不変のsnapshotとArc本文だけを使う。
再生原点は既存decoderから取得し、描画で再probeしない。nativeとmusicは可変高一覧rendererを共有する。
Fenwick索引で可視行を探し、その行だけ全文をlayoutする。高さの変更はpass末尾にまとめて採用し、
幅/fontの変更でもmanual anchorとpauseを維持する。source/tab/panel閉鎖では一時状態を破棄する。
job状態・appliedの変化だけでDBを再読込せず、本文Arcも保持する。nativeの同値snapshotは再送しない。
`transcript/display_render` のms・全行数・layout行数と、明示実行用の5,000行perf testで描画を計測できる。

文字起こし（T1区切り2）の受付は保持済み一覧からパスを捕捉するだけ。GPU列挙、モデル検査/取得、
FFmpeg probe/変換、文字起こしDB参照・署名再確認・保存、
削除件数の集計とtransactionは背景workerで行う。取得/削除/作成のroot pollはtry_recvだけを使い、
UIではjoin・pipe待ち・ファイル存在確認をしない。音声トラックの選択は再生と共通のメモリ値を受付時に捕捉し、
workerのprobe後に共通resolverへ渡す。変換と推論は別threadのpipe背圧で接続する。
中止はcancelとkillを通知し、commit済み保存と終了の通知を残してownerを終える。
作成の小窓は閉じても継続するmodeless。窓/1本の推論・抽出・保存にはperf eventを置く。
抽出だけのdevbinでの測定は、実機UIの応答性を測った証拠とは区別する。

表紙の手動範囲（§1.764）の準備は、論理コンテナ・明示ページ・設定値と既存 handle だけを UI で捕捉する。
ピン解決・stat・書庫列挙・既定本棚パスの解決・画像 decode/縮小を一つの `cover-crop-prepare` worker で行う。
準備全体を perf event で計測し、完了時に repaint、UI は非blocking poll と世代照合だけを行う。
閉じた modal の結果は破棄し、UI で worker を待たない。回転はメモリのページ角度 owner だけを引く。
保存は既存のピン書込み経路を使い、同一transaction内でsourceを先にUPSERTし、範囲・束縛を別UPDATEで書く。
失敗はログとトーストで通知する。
自動切り出しも同じ準備 worker 内で行う。UI では ON/OFF・既定綴じ方向と編集 preview DB の handle だけを捕捉する。
固定ページの有効な preview 照合、近傍ページの寸法先読み、高さ256の raster 解析は worker の仕事である。
判定用decode（JPEGは高さ1024以上の最小DCT倍率、PDFは高さ1024、その他は全体）はworker・範囲画面・評価器で共有する。
workerは4方向の範囲と全体画素を一度作って運び、UIは在メモリの保存回転を引いて純粋な `auto_crop_view` で範囲を選ぶ。
画像フォルダの判定は専用設定ON時だけ、代表選択で読んだ一覧から最大8枚×256KiBの寸法をworkerで取る（再走査なし）。
撮影情報による写真の判定もworker・範囲画面の準備スレッドで同じhelperを使い、既存のデコードのEXIF解析を再利用する。本文の写真比率による見送りはしない。UI側へ新しいI/Oや判定を持ち込まない。
本文の保存回転変更（§1.773、表紙計画§29）ではUIは変更keys・typed source・設定値・既存handleだけを捕捉する。
本/代表の照合、catalogヘッダ読取、厳密キー削除、workerのmemory除去は短命workerに置き、全cache再帰scan・画像decode・親のための子生成を足さない。
SQL中はmap/queue lockを持たない。新しい要求抑止やmodalを作らず、処理中は既存textureを保つ。
Appが完了通知を非blockingで受けた後、対象のmemoryとowner別の要求・CPU待ち・textureだけを退避する。通知のslot・catalog・keyは同じ行の一組で照合し、UIで保存先を問い合わせない。ZIP・変換書庫の失効単位は外側書庫とし、pinの実効prefixで絞らない。
通知は元contextの移動/parkで捨てず、本・代表別のUIセッション番号を進める。新しい常駐actor・retry timer・終了待合せは設けない。
保持Loadedは採用時の番号をcloneし、snapshot / Smart / direct-sourceの状態を全て戻してから在メモリ照合する。
Smartはsaved aspect samples代入後に照合し、最終Loadedにsamplesを整える。復元時のDB読取・decode・全context clearはしない。
自動keyはv4/v4fへ更新するだけで、本文proofや素材codec/schemaの変更はしない。旧v3/v3fを移行せず、K2のv1互換を保つ。
親への専用通知は追加せず、次の通常読取が既存catalog revisionで再選択する。子が保存される前、Off/Auto非保存時の別代表/無しは受入れた制約とする。
ZIP は最大8×256KBの先頭読み、PDF/EPUB は代表と同じ password・`ReadTarget` の `PageSizes` を使う。
直接読むRAR/CBR（§1.778）は同じthumbnail heavy I/O workerの1仕事の中で、ZIPと共通の選択helperから最大8枚を選ぶ。
一覧のunpacked_sizeだけで1枚32MiB・合計64MiB以内の集合を決め、1回のopenで対象だけ展開し、entryごとにcancelを確認する。
範囲画面の準備thread・評価器も同じsamplerを使い、UIのI/O・別jobによる後追い差し替え・待機状態は増やさない。
`thumb/auto_cover_sample`でformat、selected、read、skipped_limit、bytes、list_ms、read_ms、outcomeを記録する。
`thumb/auto_cover_crop`にはsample_msとcancelled/read-failedのreasonを含める。キャッシュhit時は標本を読まず、このsample eventも出さない。
判定したAutomatic素材の保存閾値には標本読み取り・判定用decode・判定の実測時間を加える。閾値や常時保存の形式規則は維持する。
低位の読み取り境界でデータ破損とOS読取失敗・cancelを分類し、中断はcatalogへ保存しない。
ReadFailedは切らない画をSourcePixelsで送り、既存の非保存Finalizedで終える。PDFのHarvestOnCancelは完了した結果を捨てない。
通常のサムネイル生成では cache miss の時だけ判定し、`CacheOnly` や idle の周期起床に解析を足さない。
設定変更の反映には既存の種類表示変更と同じ一覧読み直しを使い、専用の live rebuild 状態を追加しない。

AI 説明文の削除（§1.730）は UI で既存一覧の対象を捕捉するだけとし、説明文 DB の open、
存在・status の集計、単一 transaction の DELETE を worker 上に置く。root は完了 channel を
非blocking poll し、worker 完了時だけ repaint を要求する。全 phase を同じ可視 modal にし、
集計の取消は rx を捨てるだけ、削除中は閉じない。描画・押せない条件に DB 参照を持ち込まず、終了時も worker を待たない。

§1.482 段A〜Cの前回終了通知は、資料のread/open/metadata/置換/整理・serialize・DXGI照会を専用writerで行う。Appは不変本文を非blockingで一度受け取り、起動overlay/非表示/最小化中に消費せず、表示と明示コピーだけを行う。AI等の実活動中はworker側だけで約1秒を目標にcheckpointを保存し、idleの周期起床・診断専用の周期repaintは追加しない。native前回資料の確保も今回のrotationより前にworkerで行う。device-lost callbackはdeviceごとの単一atomicへのCASだけで、通常root maintenance/活動/終端処理からworkerが観測・保存する。panicだけは既存hookの詳細処理より前に、事前open済みの専用sinkへ固定bufferで単発raw書込みを行う（同期WriteFileの完了時間は保証できず、通常UIへ流用しない）。main最終境界だけが共通終了deadlineまで保存完了を待ち、その後に制御エラーのnative通知を出す。

本の AI 説明文（V1-4b）は、UI で種類と実パス、設定と読み取り用ハンドルだけを捕捉する。
固定表紙のたどり、変換済み書庫の判定、フォルダ代表選定、EPUB 世代と署名、書庫エントリ・PDF ページの
読み取りは作成／表示の worker 上で行う。一覧の既存の計画作成経路は移さない。
表示は本の行がある場合だけ表紙を解決し、同じ本を表示し続けるフレームでは要求やパスワードの複製を繰り返さない。
§1.717の現在回転の照合も同じworkerで行い、UIに回転DBの読取りを追加しない。回転変更は変更キーだけを通知し、
表示workerが解決した画像／表紙の依存キーと照合する。無関係な読み込みや値を失効させない。
固定表紙・動画の固定表紙の変更／解除、取り込みの thumbnail_pins、対応ストアの実変更完了で共有表示 cache を全消去する。
ジョブは自動変換もパスワード問い合わせも行わず、通常操作へ新しいモーダルを挟まない。実機の応答性は未測定。

ローカル AI 説明文のモデル導入 (V1-3b) は、`VlmAddon` の初回 scan・HTTP・ハッシュ・連結・配置・削除と、
worker exe の内容別展開・GPU 検査を背景 thread に置く。設定ページは cached view のみを読み、
root frame が非blocking poll で完了を採用する。取消／削除の worker 完了までは次操作を拒否し、UI で join しない。
取得窓を閉じても App の owner は残る。起動時の自動取得や実機 perf 測定の実施を意味しない。

作成ジョブ (V1-3c) は UI 上の一覧項目をパスへ凍結するだけで、ファイルのmetadata・既存説明文・回転DBの参照、
canonical decode、縮小、VLMプロセスの起動／モデル読込／推論、署名を再確認しての保存はjob workerへ置く。
App が待ち行列・`Running` / `Stopping`・次の1件の送信・終了判断を単独所有し、workerには1件ずつ渡す。
中止を押したフレームで受付を閉じ、今の1件が終わってから保存せず停止する。`Finish` は処理中の1件が無くなってから送り、
完了通知まではownerを解放しない。進捗と結果は非blocking pollで受け取り、worker側からrepaintを要求する。
進捗窓はmainだけのmodelessで閲覧を止めない。App終了時は共有kill handleで即時停止し、UIでjoinしない。
読み込み・推論・保存には `perf::event` を置く。実モデルの速度や実機の応答性を検証済みとするものではない。

説明文の表示 (V1-4a) はbundle外のApp共有 `CaptionDisplayCache` を読み、UIは要求channelへの送信と
rootの非blocking pollだけを行う。必要時に起動する単一workerが1件のread-only SELECTとstatを行い、
DBを作らず読み取りtransactionを持ち越さない。表示開始・再入場時に署名を取り直すが、同じ表示中は
毎フレーム送らず、読み直し中は既存の値を表示する。既存のcontext別メタデータworkerへ処理を足さない。
cacheは最大512件、上限時は全消去。ジョブの1件完了はそのキーだけ、取り込み・STORES操作・
本への追記の直接削除・一覧再読み込みは全消去し、古い結果は `epoch`／`gen` で採用しない。
workerの1件（SELECTとstat）を `perf::event` で計装し、完了時だけrepaintを要求する。
終了時はchannelを閉じるだけでUIはjoinしない。これは設計上の境界の記録であり、実機の応答性の測定結果ではない。

注釈fontの先回り（§1.602）はNext頁の計画でメモリ上の需要だけを判断し、列挙・font読取・parseを`comic-font-load` workerへ置く。
App共有ownerの受信口は1つ。root pollは非blockingで採用し、workerの完了時にroot再描画を要求する。
`comic / font_load`に所要ms・要求key数・読込key数・結果を記録する。同期表示はworkerを待たず、不足時は受信口を捨てて既存の同期経路を維持する。
ピッカーの列挙所有者や段階Bのsnapshot／font充足判定は変えず、新しいUI同期I/O・待ち・めくり省略を足さない。

紙めくり D3（2026-10-19）は一般 final の CPU 処理と表示 clamp を既存 final-effect worker へ置く。
投機 CPU permit は実終了まで1件、結果予約は context 1 unit／全体2 unit／1GiB。表示要求は投機枠を
待たず、検証済み CpuReady の引取りまたは同期 takeover を行う。未実体化の編集・comic は従来経路を維持する。
非共有 final 登録と Native prewarm は native wgpu ROOT の全 retry 後の最終 output hook に限定し、
演出の live dispatch／当該 frame の演出活動と排他、App 共通で新規投機 allocation は outer frame 当たり1件。
通常 producer や source／AI 先読みを止めてこの枠へ合わせない。
Native canonical 収集・再照合は既存 installed topology の証拠／索引と resident metadata だけを読み、
cold DB 回転 read・余白検出・全頁走査／slideshow 列の再構築を追加しない。証拠不足なら投機を見送る。
CPU需要用resolverに残っていた全頁走査・mixed slideshow列再構築は、D3-5で既存unit owner内の派生cacheへ移す。
coldだけ現reader order／visible基準との整合と索引を作り、warmはscalar／Arc identity／逆索引で読む。
需要縮小、visible token／receipt置換、別owner追加で解消せず、共通adoptionでROOT直接経路も覆う。
準備・登録・配送 submit・Native submit は GPU 実完了とは区別する。解析は
`python scripts/analyze_perf.py <perf.jsonl> page-turn-d3`、完了範囲・残る停止と正式 gate 未実施は
[page-turn 計画 §27.17.17](page-turn-animation-plan.md) を参照。

§1.405は全live Nextのfinal/Native成立後だけPreviousを補完する。ROOT最終hookからのCPU開始は
resident-only Previousの最大1件に限定し、Next通常producer位置は維持する。通常UI/input/permission/
decode/materialization/DB/font読取へ再入しない。Previousのkeep包含は既存索引とwhole-unit追加規則で証明する。
Next CPUの実予約不足時だけ、予約表最大2 unitからparkedも訪問して低優先の完成結果を回収し、一度だけ再試行する。
実計算中のpermit/予約、Current/Next共有素材、表示昇格、legacy、Unknown、held/receipt/batchは保護する。
Previous Nativeはsmoothing/旧source/容量規則すべての既存entry除去ゼロを、claim等より前と実行入口で検査する。
新しい全頁・全registry走査、待機、timer、repaintは追加しない。詳細と検証状況は[計画 §27.17.21](page-turn-animation-plan.md)。

本の構成editor（§1.242 G4、next-book）はsource列挙/保存前fingerprint/保存待ち/thumbnail decodeを
workerへ置く。純粋UIは元ページ・unit・変更previewをvirtualizedで描き、可視thumbnail要求は最大24件。
全ページの名前・参照map・hidden状態をframeごとに作り直さず、draft変更時のviewを再利用する。
thumbnail結果はeditor寿命のownerへだけ採用し、背景viewerのqueue/cacheへ要求を混在させない。
この設計説明は実測結果の代わりではなく、実行証拠は[本の構成計画](book-composition-plan.md)の検証記録を参照する。

機能追加・変更で以下を触るときは、この順で確認する。

- [ ] **file I/O (read, open, metadata, `Path::exists` / `try_exists`)**: UI スレッドから呼ぶなら 1ms 以下に収まるか?
      超えるなら worker thread に出す。
- [ ] **`read_dir` ループ内で `path.is_dir()` / `is_file()` を使っていないか**: Windows で
      遅い。`entry.file_type()` を使う。
- [ ] **SQLite クエリ**: キャッシュヒット時は OK だが、cold open や大量 SELECT は
      worker thread に出す。
- [ ] **`ctx.load_texture`**: 1 フレームに 1 回程度か? 複数来る場合はペーシング必要。
- [ ] **UI context 依存の大量 CPU 処理** (文字レイアウト等): worker へ移せない場合は 1 frame の
      件数上限を持つ state transition に分割し、全件 exact へ収束させる。sample 化で既存機能を
      近似へ変えない。入力世代・表示順・font/style/DPI 変更時は古い state を破棄する。
- [ ] **画像デコード / XMP / EXIF 読み取り**: 絶対に worker thread。
      既存 `fs_pending` / `metadata_pending` に乗せられないか確認。
      索引作成の JPEG/PNG は Ctrl+F pass 2 と同じ path reader で画像本体を seek し、
      見出しと必要なメタだけを読む。既存 ingest worker と I/O permit 内で行い、UI 同期 I/O は追加しない。
      初回の読込量は `index/initial_scan_done` の `metadata_bytes_read` / `metadata_files_read` で確認する
      ([計数対象と除外範囲](search-architecture.md#83-perf-計装))。実フォルダの時間短縮は未測定。
- [ ] **cancel パス**: フォルダ切替 / close_fullscreen / 新リクエスト投入時、
      古い pending を cancel できるか。
- [ ] **perf 計装**: 該当区間に perf::event を追加 (`--perf-log` 計測できるように)。
      `if crate::perf::is_enabled()` の外ガード必須 (extras の JSON 構築を避ける)。
- [ ] **測定**: 追加後に実機で `--perf-log` を取り、`python scripts/analyze_perf.py
      <path> nav hitches` で悪化してないか確認。

`egui::Context::request_repaint_after` の遅延要求は 1 pass だけで、別の即時 repaint が先に入ると
次の pass 開始時に失われる。deadline / debounce / backstop の owner は期限に達するまで毎 pass
残り時間を再要求し、入力イベント時の 1 回だけの呼び出しに起床責任を持たせない。

**既知例外: 場所▼の選択解決（2026-10-06 利用者決定、§1.263 follow-up）**。
整理先・QuickLocation・drive は、従来の Desktop / drive と同じ menu callback 内の
`resolve_folder_bar_nav_path` → `AddressBarNav::Direct` で同期解決する。到達不能なネットワーク先は
OS が諦めるまで UI をブロックし得る。この制約は利用者が明示的に了承した。
非同期・モーダル案で後続移動、先行検索、入力／背景完了の境界についてレビュー指摘が繰り返され、
利用者は元の単純な同期経路へ戻す判断をした。実機での停止時間や応答を観測した主張ではない。
登録先の存在確認は選択時だけに行い、menu 描画や Remote Home の整理先生成には追加しない。
他の処理にこの例外を広げない。判断と検証記録は `file-organize-destinations-plan.md` §13 を参照。

**場所▼の候補解決は開いたときの1回だけ（2026-11-04、§1.704 P2対応）**。
既知フォルダの `SHGetKnownFolderPath` / `is_dir()`、`available_drives()` と本棚の既定パス解決は、
開いたときに同期で行い、開いている間は同じ結果を描く。開閉判定は両方とも実際のegui popup IDを使い、
閉じた結果を次回オープンへ持ち越さない。毎フレームの再解決は禁止する。初回解決の停止時間は保証せず、
今回の利用者指示ではworker化・新しい非同期状態を追加しない。
表示設定・整理先・本棚パスの変更は次回オープンで反映する。整理先の描画は設定値だけで存在確認をしない。
クリップボード保存先の描画は既存workerの在メモリ結果だけを参照し、開いている間の完了表示を維持する。
ゲームパッドの場所一覧は既にopen時に生成してpickerに保持し、Remote Homeは要求ごとの専用workerで生成する。
経路監査・回帰・検証結果は `next-release-backlog.md` §1.704 を参照。

### 4.1 オーバーレイパネルの ScrollArea

`egui::Area + Frame::popup + ScrollArea` でフルスクリーン左パネルを作る場合は、
本文が少ないパネルと多いパネルで方針を分ける。

- 消しゴムのように本文が収まりやすいパネルは、`ScrollArea::max_height(...)` と
  `auto_shrink([false, true])` で「収まるときは内容サイズ、足りないときだけスクロール」にする。
  この場合、パネル上クリック判定は前フレームで実際に描画された `Frame` の rect を使い、
  見えない下側まで入力を吸わないようにする。
- 画像補正のように常時長いパネルは、ヘッダを固定し、本文 `ScrollArea` の親領域を明示確保する。
  さらに左余白とスクロールバー分の右余白を別に取り、ボタンやスライダーがバーに重ならない幅で配置する。

隠蔽加工・消しゴムの静止画編集では、通常のキャンバス描画を理由に毎 pass の repaint を要求しない
（§1.921）。`render_fullscreen_viewport` の両モードの通常描画分岐と `draw_erase_panel` 末尾にあった
無条件要求が、入力なしでも次の pass を作っていた。入力イベントがブラシ位置・ドラッグ・パネル操作を、
既存の pending の poll・結果採用（local／conceal は待機中 50 ms）と消しゴム worker の完了通知が
素材準備・合成を、`draw_bucket_region_flash` が有限の点滅をそれぞれ起こす。新しい poll や timer は足さない。
見開きから単ページへの移行など、overlay を描かない既存の遷移分岐は維持する。
補正レイヤーの通常描画分岐には同型の無条件要求がない。空の各編集パネルとパネルなし、隠蔽の静止ポインタを
ROOT＋immediate fullscreen の非対話 backend テストで比較する。新規テストの実行と実機の idle 計測は未実施。

`ui/fs_viewport_breakdown` は従来どおり全画面描画が 8 ms を超えた場合に出し、描画した `viewport`、
編集モード、当該 viewport の `prev_frame_causes`（`file:line reason`）を含む。
原因は fullscreen closure 内で採取する。`Context` の clone は viewport stack を共有するため、
`show_viewport_immediate` の後では ROOT の原因を読むことになる。採取・JSON 構築は perf 有効時だけ行う。
ROOT の `tail_repaint` が空でも、子 viewport の要求がない証明にはならない。
Area の可視履歴は egui の `Memory::areas` が viewport ごとに持つため、ROOT と全画面を交互に描くことだけでは
初回可視判定を繰り返さない。Area の有限 fade、tooltip の待ち、ScrollArea の慣性・バー変化、
viewport command による明示要求、egui-winit の OS 入力起床は、無条件要求と区別してログを読む。

### 4.2 意図的な例外: native ファイル D&D のモーダルブロック

ドラッグ操作の OLE モーダル区間は残る。非同期を選択して Drop から早期復帰する target では、
その後の転送完了を待たない。非対応 target の同期処理と開始前の Shell 解決コストも残る。

ファイル D&D 送出 (`src/file_drag.rs::start_file_drag`) は `SHDoDragDrop` を UI STA から
呼び、実行中は `App::update` が戻らない。意図的な例外は OLE モーダル区間であり、
ドロップ後の長いコピー待ち全体を不可避とはしない。送出 object の
`IDataObjectAsyncCapability` で非同期を交渉し、復帰後は通常の winit message loop で
STA 宛ての COM 呼び出しを配送する。source 側へ独自 pump・転送完了待ち・周期 repaint は足さない。
詳細は `file-drag-drop-design.md` §6.2 / §12。実行は従来どおり `update` 末尾
(frame_total 計測の後) に置き、通常の file_drag ログへ所要時間と InOperation を残す。

### 4.3 大量一覧の target 構築も分割し、scroll では再走査しない

2026-07-30 の実機報告では、50 万件のスマートフォルダを詳細表示した状態で scroll を始めると
約 0.5 秒 UI が停止した。遅延列 worker 自体は非同期だったが、起動前の
`App::start_details_meta_load` が UI thread で表示順 50 万件を clone し、要件判定・cache lookup・
target clone を全件に行っていた。さらに可視優先範囲が移るたび worker を cancel / respawn し、
この O(N) 構築を繰り返していた。

詳細遅延メタでは次の不変条件を使う。

- `DetailsMetaPendingPhase::Planning` が表示順 cursor と構築済み target を所有し、UI thread は
  **1 frame 最大 4,096 件**だけ進める。50 万件なら 1 frame に 50 万件ではなく最大 4,096 件、
  全 session では 50 万件を一度だけ exact に走査する。
- scroll は対象集合 revision を変えず、100ms idle gate 後に現在の可視 target（通常は約 175 件以下）
  だけを既存 worker の priority channel へ送る。target plan の cursor は 0 へ戻さない。
- worker は idx ごとの取得済み field 集合を持つ。同じ target の二重 I/O は避ける一方、画面外で
  作成日時を取得後に可視化されてページ数が追加要求された場合は、未取得 field だけを処理する。
- items generation、表示集合 / filter revision、列要件の変更では旧 plan / worker を cancel して
  新しい session を作る。表示順が planning 中に変わった場合も旧 cursor を別順序へ流用しない。
- `--perf-log` では `details_meta.target_scan_slice`（slice 件数 / 累計 / ms）、
  `target_scan_done`（session 総件数 / slice 数 / wall ms）、`priority_update`（可視 target 件数）を
  記録する。scroll のたびに `target_scan_done.items=500000` が増えていないことを確認する。

### 4.4 コレクションの区間計測

§1.668の親catalogは全件prepareで開かず、可視要求を処理する既存thumbnail worker内で遅延open/
個別lookup/保存/closeする。UIの共通受付は元項目の親identityとepochだけを固定する。
lookupは既存DBのROだけとし、不存在は存在確認でmiss。保存targetが実測policy/forceで保存を
選んだ後だけRWを開く。非保存Autoのためのmkdir/schema初期化は行わない。
`collection.thumb_catalog_open` / `thumb_catalog_lookup` のmsとhit、既存thumb encode/save区間で確認する。
UIへcold openや最後の接続closeを持ち込まない。所有・上限は [catalog設計](catalog-design.md) を参照。

ナビゲーション preflight の PDF 列挙は前面の要求として既存の Critical 列挙・合流を使う。
v4.2.0 の staged 化で背景用 Normal に流れていたため、旧本の HighNormal サムネイルを
待つ退行があった。同期待ちは preflight worker 上だけで行い、結果／取消通知の channel
select で待ち手単位に離脱する。background 列挙の優先度や pool の admission caps は変えない。
詳細は [非同期構成](async-architecture.md) の PDF 列挙を参照。

`--perf-log` の `cat="collection"` は、Grid / 管理画面 / Remote の `actor_rtt`、
Grid `prepare` の `stage=classify/sidecar_scan/pin_db/identity`、UI `install`、
navigation の `preflight`、import / export、source migration を記録する。
記録された区間では `collection_id` / revision、Grid の surface generation または navigation の
intent sequence で関連する操作を照合する。navigation の再試行は同じ intent sequence の
複数 attempt になるため、時刻と worker thread も合わせて見る。`ms` は各区間の経過時間、
`entries` / `candidates` / `parents` / `mappings`
は区間ごとの仕事量である。`outcome` で成功、取消、stale、失敗を分ける。source path 一覧は
記録しない。Remote `actor_rtt` の `reply_ok` は actor 応答の成功であり、revision の採用結果は
`remote_exact` を見る。completion の無い `navigation_begin` は取消・破棄などの可能性があり、
成功や滞留と断定しない。比較時は同じ操作・同程度の件数と cold/warm 条件で各 `ms` を見る。

---

### ループアニメーション (§1.1094、正本§13)

入口は選択走査を2件目で打ち切り、スタックを展開しない。UIは既存snapshot APIで開く時1件だけ保存済み編集を捕捉する。この同期読み込みは画像の結合と同じ§1.177の既知の制限で、snapshotの捕捉と読み出しを分ける共通化は持たない。PDF認証は保存済みの暗号文と、すでに開いているPDFのセッション認証情報をsnapshotへ捕捉し、workerでresolveする。UIでは保存済みパスワードを復号しない。

新しいloop_animation.dbのopen/読み書き、素材のmetadata、デコード・注釈準備・編集合成・縮小・hash、maskの派生評価・場、エンコード/公開/recipe保存/索引読込みはworkerが行う。UIは非待機poll・編集・世代の採用・GPU upload・paint callbackを行い、join/sleep/再試行を入れない。本棚パスは書き出しWindowを開く時だけ解決してDialogへ保持し、毎フレーム解決しない。

筆の画素コピーは開始時1回。円/線分の矩形だけ編集し、previewは同じdirtyのunionを1フレーム1回評価・部分uploadする。隙間補完は探索halo込みのscratchへ限定する。previewの初期内容はstroke.beforeの同じ層に一致させ、resident/appliedはドラッグ中に変更しない。層別pendingを保持し、GPUの参照を重複除外して会計する。バケツ/囲み/多角形/1px処理は補正レイヤーと同じ同期処理で、perf区間と2560×1440の比較計測テストを置く。拡張/ぼかし/場は派生worker、gradient/vectorドラッグは輪郭だけを更新する。

状態/通知は固定1行帯、本文は固定領域内のScrollAreaとする。popupのwheel所有はパネル先頭で1回確定し、終了した所有者のpendingはloop専用Pluginのinput_hookで新RawInputの取込み前に破棄する。popup内の平滑スクロールは保持し、本文やcanvasへの流入を防ぐ。失敗時はログと通知で扱い、再試行や復帰状態を増やさない。

計装はloop_anim/open・derive・upload・frame・export、stroke_rect、mask_editの面処理を使う。[正本](sns-animation-tool-plan.md)と[段B](sns-animation-tool-stage-b-implementation.md)・[段C](sns-animation-tool-stage-c-implementation.md)・[段D](sns-animation-tool-stage-d-implementation.md)の記録を参照。過去の「未検証」印は統括によるA〜Dの関連テスト/独立レビュー完了報告に伴い整理した。実機の見た目・既定値の利用者判断は確認用ビルド2で扱う。

## 5. 既知のパターン: Ctrl+↑↓ 引っかかり (2026-04 解決済み)

ユーザー報告: 「Ctrl+↑↓ を長押ししていると時々引っかかる」。最大 535ms のフレームギャップ、
100ms超のヒッチが 28 回/102 秒観測された。

### 5.1 特定された原因 (優先度順)

| # | 症状 | 原因 | 対策 | 実装場所 |
|---|---|---|---|---|
| A | 20MP JPEG prefetch 15 枚が UI スレッドで連続 GPU アップロード (1秒に 478ms 占有) | 1 フレーム 1 枚ペーシング、現在ページのみ即時 | `fs_upload_backlog` | [src/app.rs `poll_prefetch`](../src/app.rs) |
| B | `load_folder` の `read_dir` + per-entry metadata が UI スレッドで 100-200ms | DFS スレッドで事前スキャンして結果を渡す | `ScannedDir` / `load_folder_with_scan` | [src/app.rs `spawn_folder_nav`, `scan_directory`](../src/app.rs) |
| B' | B で移した `scan_directory` が `p.is_dir()` per-entry 呼びで 970ms | `entry.file_type()` に置換 | - | [src/app.rs](../src/app.rs), [src/folder_tree.rs `sorted_subdirs`](../src/folder_tree.rs) |
| B'' | お気に入り等の直接移動で UI の同期走査が最大約590 ms（利用者ログ） | main のお気に入り・アドレス欄 Enter・最近開いたフォルダだけを共通 worker へ移し、通常 nav 裁定で pre-scan 採用 | `FolderOpenScanPurpose::DirectNavigation` | [設計書](direct-navigation-worker-scan-plan.md) |
| D | Ctrl+F / Ctrl+S 検索が UI スレッドで XMP/PNG メタ + SQLite を同期実行 | 検索ごと worker thread、結果 merge | `SearchPending` / `FavSearchPending` | [src/app.rs `execute_search`, `execute_favsearch`](../src/app.rs) |
| E | `ensure_metadata_loaded` が `open_fullscreen` のたびに AI/EXIF/XMP を UI スレッドで同期読み (20MP JPEG で 100ms+) | 1 worker で 3 パーサーを順次実行、結果をキャッシュ merge | `MetadataLoadPending` | [src/app.rs `start_metadata_load`, `run_metadata_load`](../src/app.rs) |

`ScannedDir` のworker handoffは `Result` を保持する。ネットワーク切断や権限エラー時に
`read_dir` 失敗を空フォルダへ変換してUIへinstallすると、表示が空になるだけでなく
`catalog.delete_missing()` が有効なサムネイル行を削除するため、失敗結果はloadへ適用しない。

### 5.2 効果 (measurement)

| 指標 | Original | 最終 | 改善率 |
|---|---|---|---|
| 33ms超ヒッチ | 360 | **104** | -71% |
| **100ms超ヒッチ** | **28** | **7** (うち 6 件は起動後 5 秒以内の wgpu ウォームアップ) | -75% |
| 定常時の最大ヒッチ | 535ms | 109ms (DFS 連続消化) | -80% |
| `input → apply_end` p99 | 156ms | **58ms** | -63% |
| `input → apply_end` max | 255ms | **70ms** | -73% |
| `lf_scan` (UI) max | 179ms | **0.4ms** | -99.8% |
| `dfs_scan` max | - | **85ms** (B' 前は 970ms) | -91% vs B' 前 |

**体感**: ユーザー確認「ほぼほぼ引っかかりがなくなり、快適」。

---

## 6. 起動時間の内訳 (2026-04 計測)

§1.1028 の AI タグ保存形式の更新は、この過去の計測には含まれない。
設定読込後・App/worker/受け口の生成前に旧表の有無を判定し、普段の起動は判定だけで終える。
初回の退避・変換・VACUUM は専用 worker が行い、1 秒を超えたら起動スレッドが Win32 の進捗窓を表示して
メッセージを回す。起動の完了は worker の終了後とし、egui の UI スレッドへ同期 I/O や待機を足さない。
パネル・一覧・タグビューの読み取りは既存 worker 内で新しい列を解く。
試作の変換時間と計測の限界、実装後の一覧の実経路の計測条件は [設計 §1・§4・§9](ai-tag-store-1028-plan.md) を参照。

`startup.*` perf イベントによる main() 入口から初回フレームまでのブレークダウン。

| フェーズ | ms | 累計 ms | 制御 |
|---|---|---|---|
| data_dir_init | 0.0 | 3.2 | 自前 |
| models_extract (AI ONNX 展開) | 0.3 | 3.6 | 自前 (サイズ一致でスキップ) |
| susie_worker_extract (32bit ワーカー展開) | 0.3 | 3.8 | 自前 (同上) |
| settings_load (JSON パース) | 0.3 | 4.2 | 自前 |
| load_icon (icon.png パース) | 0.4 | 4.6 | 自前 |
| before_run_native | 0.0 | 4.7 | 自前 |
| **creator_enter (`eframe::run_native` 内部)** | **666.8** | **671.5** | **eframe (winit + wgpu)** |
| setup_fonts (Windows system font 読込) | 4.1 | 675.6 | 自前 |
| apply_theme | 0.0 | 675.6 | 自前 |
| app_default (App 構造体初期化) | 3.0 | 678.6 | 自前 |
| creator_exit | 0.0 | 678.6 | 自前 |
| first_frame (初回 update()) | 4.4 | **683.0** | egui/自前 |

**この計測環境での結論**: 起動時間の **98% は eframe (winit + wgpu) の初期化** (ウィンドウ生成、wgpu Instance
/Adapter/Device/Queue、シェーダーコンパイル)。自前コードは合計 **12ms** と既に最適化済み。

正常環境の定常起動を短縮するためにアプリ側を変える費用対効果は低い。2026-09-15にはVC runtimeの無い
clean Windowsで、初回frameの同期ORT初期化がload failure後に停止する別経路を確認した。この経路は
§2.1.2のprocess共通worker ownerとupstream error-path backportへ移し、UIの応答性を初期化成否から分離した。

### 6.1 起動後の追加ウォームアップ

first_frame (683ms) 後、ユーザー操作可能になるまで更に ~300ms の wgpu パイプライン
JIT コンパイル + 初回テクスチャアップロードがある。`t=0.988s` に thumb.ready が大量到着。
これも wgpu 固有の挙動で、アプリ側の対処は不要。

---

### 6.2 core の起動メモリ診断 (§1.322)

perf 有効時の `process_memory` イベントは、core 自身の
`GetProcessMemoryInfo` / `PROCESS_MEMORY_COUNTERS_EX` を次の byte 値で記録する。
launcher や PDF / Susie / VST / TensorRT 子プロセスのメモリは合算しない。

| 属性 | Win32 の値 / 意味 |
| --- | --- |
| `private_bytes` | `PrivateUsage`、core の private commit |
| `working_set_bytes` | `WorkingSetSize`、現在の working set |
| `peak_working_set_bytes` | `PeakWorkingSetSize`、プロセス起動以来の peak working set |
| `pagefile_bytes` | `PagefileUsage`、commit charge (実際の pagefile 上の使用量とは異なる) |

成功レコードには `pid`、`stage`、`kind` (`milestone` / `begin` / `end` / `sample`) と、
既存共通属性 `t` (core 起動から秒) が付く。取得失敗は `kind=query_failed`、`stage` と
Win32 `error` で記録する。
`session.start` は既存の core `pid` に加え、`wall_unix_ms` (UTC Unix milliseconds) と
その取得時点の相対秒 `wall_t` を記録する。`memory` 解析器は
`wall_unix_ms + (sample.t - wall_t) * 1000` から各 sample の UTC を表示する。
perf 有効化が遅れても session の `t` を起動時刻とみなさない。
`GetProcessTimes` が成功すれば `process_start_unix_ms` (OS のプロセス作成時刻) も付く。
共通 `t=0` は core の `run()` 入口で取得した Instant で、OS の StartTime や launcher 起動時刻とは異なる。
壁時計との対応は session で1回取得するため、採取中に OS 時計を変更しない。
時刻属性のない旧ログは従来どおり相対時刻だけ表示する。
既存の全 `startup.*` イベント (モデル / Susie worker 展開、設定読込、DB、first_frame など)
でメモリを 1 回取得する。AI runtime init worker、Susie init、PDF pool spawn、
EffeTune bundle resolve / load には begin/end が付く。これらの span は開始が core 起動後
60 秒未満の場合だけ採取し、end は完了時に記録する (失敗・早期 return も含む)。
UI 上の milestone は 1 回のメモリ情報取得だけで、列挙や待機を追加しない。

perf 有効化時の baseline と、専用 `startup-memory-sampler` thread による約 1 秒周期の
sample も記録する。周期の基準は perf 有効化時ではなく core 起動時で、60 秒で thread は終了。
遅れた tick をまとめて出す catch-up や repaint はない。perf 無効時は thread を作らず、
追加の時計読み・メモリ API 呼出しも行わない。Span と共通 helper で既存の初期化順を維持し、
ログのための待機状態や launcher との受け渡しは追加していない。
sampler は強制 flush を行わない。既存の `App::update` 内の約1秒ごとの flush で通常は
ディスクへ出力し、UI 更新のない間はバッファに残りうる。正常終了時は UI ループと既存の
shutdown 処理が終わった共通経路で1回 flush し、全カテゴリの末尾を保存する。
強制終了・クラッシュ時の保存は保証しない。

初回起動を採取するには、起動前に単体 exe に `--perf-log` を付ける。
launcher の `cmd.args(&user_args)` が core へ転送することをコードで確認した。
保存設定の性能ログ ON はモデル / Susie worker 展開と設定読込の後に適用されるため、
初回の全区間の採取には使えない。launcher の展開は core がまだ存在しない段階で行われ、
core の private bytes に含まれない。WER の P1 が core だった利用者記録の調査対象も core に限定する。

```powershell
# 利用者が初回環境で単体 exe を起動する
.\mimageviewer.exe --perf-log
# launcher の展開完了後、core が起動してから別の PowerShell で記録する
# PDF ワーカーも同じ core exe なので、プロセス名では選ばない。perf ログの session start の PID で確定する
$Perf = "$env:APPDATA\mimageviewer\logs\v2\perf_events.jsonl"
$Session = Get-Content $Perf -Encoding utf8 | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.cat -eq 'session' -and $_.kind -eq 'start' } | Select-Object -Last 1
$Core = Get-Process -Id $Session.pid
$CoreStart = $Core.StartTime
$Core | Select-Object Id, @{Name='StartTimeUtc'; Expression={$_.StartTime.ToUniversalTime().ToString('o')}}
# core の StartTime から少なくとも60秒待ち、アプリを正常終了してログを回収する
# launcher 起動から60秒では、展開にかかった時間だけ core の採取区間が短くなる
Get-WinEvent -FilterHashtable @{LogName='Application'; ProviderName='Windows Error Reporting'; Id=1001; StartTime=$CoreStart} |
    Select-Object @{Name='TimeCreatedUtc'; Expression={$_.TimeCreated.ToUniversalTime().ToString('o')}}, Id, Message
python scripts\analyze_perf.py $Perf memory  # UTC / 相対秒 / PID / MiB / stage を時刻順に表示
python scripts\analyze_perf.py $Perf startup
```

core の PID / StartTime と JSONL の session を同一実行として照合し、WER 1001 の
`TimeCreated` (UTC)・本文 (P1 / RADAR_PRE_LEAK_64) を保存する。WER が出なかった場合もその旨を記録する。
launcher 起動からの利用者観測の秒数を、そのまま JSONL の `t` に当てはめない。

この計装は原因の特定やメモリリークの判定自体を行うものではない。
利用者の Sandbox 再採取と WER 時刻との照合は未実施。

## 7. 測定手順

起動時 + ナビゲーションを計測する標準手順。

```powershell
# 1. --perf-log を付けて起動
# (release ビルドで測る時は --log も付ける)
.\target\release\mimageviewer.exe --perf-log

# 2. 起動直後 3-5 秒待つ (wgpu ウォームアップ)
# 3. Ctrl+↑ / Ctrl+↓ を長押し、大きなフォルダを移動
# 4. Ctrl+F, Ctrl+S で検索も試す
# 5. アプリを終了

# 6. 分析
python scripts\analyze_perf.py $Perf startup   # 起動時間ブレークダウン
python scripts\analyze_perf.py $Perf nav       # Ctrl+↑↓ 区間別統計
python scripts\analyze_perf.py $Perf pre-grid  # グリッド直前のバー/ペイン/scroll 内訳
python scripts\analyze_perf.py $Perf collection # collection read lease の相関・時間分布
python scripts\analyze_perf.py $Perf hitches --ms 100  # 100ms 超フレームギャップ
python scripts\analyze_perf.py $Perf dump <seq>  # 特定 input_seq のイベント列
```

### 7.0 ログの配送と保存完了（§1.356）

UI／stderr reader／workerの `logger::log` / `perf::event` は自身のtimestamp／tid付きで
有界journalへ非blocking受付する。通常／perfのopen・write・flush・rotationは単一writerの仕事。
UIから `flush()` を呼んでも待機しない。通常writerは到着batchを直ちにflush、perfだけ250ms周期。
これにより、ログ保存先の停止がUIやchild stderr排出へ伝播する所有lockを除いた。
OS側のwrite stall原因は未確定で、Storeの起動問題全体の修正保証ではない。

保存完了が必要な診断ZIPは、Appの単一ownerからworkerを起動し、完了barrierを最大2秒待つ。
UIは保存中／結果のpollだけ。過去dropは証拠不完全と知らせZIPを保存し、今回要求印drop・
timeout・必須snapshotの読取り失敗は通知して失敗。解析gateもcheckpointなしをPASSにしない。
panic.log／UI hang watchdogは直接writeのまま。終了時だけ一般／startup writer合計2秒待つ。
[設計・利用者決定](async-log-writer-plan.md)を参照。

### 7.1 `pre_grid` 区間の内訳

`App::update` の `t_toolbar_input` 直後から `t_pre_grid` 直前までは、perf 有効時に
`cat="ui"`, `kind="pre_grid_breakdown"` をメイン UI フレームごとに 1 件出す。`n` は
フレーム番号、`total_ms` はこの区間全体で、内訳は次の属性に入る。

| 属性 | 対象処理 |
| --- | --- |
| `search_bar_ms` | `render_search_bar` |
| `favsearch_bar_ms` | `render_favsearch_bar` |
| `global_search_bar_ms` | `render_global_search_bar` |
| `tag_view_bar_ms` | `render_tag_view_bar` |
| `facet_filter_bar_ms` | `render_facet_filter_bar` |
| `details_lazy_status_bar_ms` | `render_details_lazy_status_bar` |
| `selection_info_bar_ms` | `render_selection_info_bar` |
| `folder_pane_ms` | `render_folder_pane` |
| `checked_selection_overlay_ms` | `render_checked_selection_overlay` |
| `details_column_menu_check_ms` | 詳細列コンテキストメニューの open 判定 |
| `popup_wheel_suppression_ms` | `suppress_popup_wheel_before_grid` の条件判定と実行 |
| `folder_pane_scroll_guard_ms` | フォルダペイン hover によるグリッド scroll 抑止判定 |
| `process_scroll_ms` | `process_scroll` の条件判定と実行 |
| `stack_reconcile_ms` | `stack_reconcile_after_fullscreen_close` |

条件分岐の状態は `details_column_menu_open`, `popup_wheel_suppression_ran`,
`folder_pane_blocks_grid_scroll`, `process_scroll_ran` で判別できる。通常ログの SLOW FRAME には
perf 有効時だけ内訳上位 2 件を `pg_top=folder_pane:12.3ms,scroll:2.1ms` のように付記する。

```powershell
python scripts\analyze_perf.py $Perf pre-grid
python scripts\analyze_perf.py $Perf pre-grid --min-ms 8
```

`pre-grid` は各属性の mean / p50 / p95 / max / 全 `total_ms` に対する比率と、遅い
10 フレームの上位 2 項目を出す。既存 SLOW FRAME 行の `pre_grid` は `t_keep` から
`t_pre_grid` までの広い値であり、このイベントの `total_ms` はその末尾にある
`t_toolbar_input` から `t_pre_grid` まで（既存 `ui.slow_frame_breakdown.bars_ms` 相当）である。

計測開始と各境界の `Instant::now()` は `crate::perf::is_enabled()` が true の場合だけ実行する。
false のときは recorder を作らず、イベント属性の `Vec` や通常ログの `pg_top` 文字列も作らない。

### 7.2 判定基準

問題なしとみなせる目安 (2026-04 実測を基準):

- `input → apply_end` p99 < 80ms, max < 150ms (起動後)
- 100ms超ヒッチ: 起動後 5 秒経過後は 0 に近い (定常時 0-2 件)
- `lf_scan` (UI) p99 < 1ms (事前スキャン経路が機能していること)
- `sli_*` 各区間 p99 < 10ms
- `dfs_scan` p95 < 50ms (対策 B' が効いていること)

悪化した場合は `hitches` の直前 nav イベントで原因区間を特定し、§4 チェックリストを通す。

### 7.3 静止中・背面表示中の健全性

`hitches` は遅いフレームを探すため、短い処理を高速で再投入して CPU 1 コアとログを消費する
ループは別検査にする。release verification binary を `--perf-log` 付きで起動し、PowerShell
側から CPU time / wall time とログ増加を測りながら `analyze_perf.py idle-health` を実行する。

```powershell
.\scripts\check-idle-health.ps1 -Scenario static-foreground
.\scripts\check-idle-health.ps1 -NoLaunch -Scenario static-background
.\scripts\check-idle-health.ps1 -NoLaunch -Scenario video-pin-background
```

測定中の入力、update rate、repaint reason streak、同一 work 反復、CPU、ログ増加のいずれかが
上限を超えると exit 1。詳細手順・閾値・シナリオは
[idle-health-check.md](idle-health-check.md) を参照する。新しい polling / retry / idle work を
追加するときは、同じ安定状態を複数回評価して最終的に work 0 へ収束する単体テストも追加する。

### 7.4 UI フォント設定

v2.7.0 の UI フォント設定では、`fontdb::Database::load_system_fonts`、font file 読み込み、
TTC/OTC face ごとの glyph coverage 判定、`ab_glyph` プレビュー生成、egui font definitions の
準備をすべて worker で行う。UI スレッドで許可するのは、完了 channel の `try_recv`、小さい
プレビューの `load_texture`、準備済み定義の `Context::set_fonts` だけ。縦位置 slider は
150ms debounce し、連続ドラッグ中に大型 CJK font data の読み込み worker を増殖させない。

### 7.5 mIV Remote ページ生成の段別計測

`--perf-log` では通常ページ要求の生成経路を `cat=remote_page` / `kind=stage` として記録する。
`stage` は `resolve / source / compose / trim / resize / jpeg / total` の順である。Auto 見開きの
相手ページ取得は、現在ページの `source` と混ぜず `trim` に含める。相手の bbox 解決と raw raster
取得を表示トリム固有コストとして分離し、PDF の現在ページ取得時間を `pdf.pool_recv.rtt_ms` と
突き合わせられるようにするためである。

各イベントは `ms`、`wait_ms`、`active_others`（開始時に同じ段を実行中だった他要求数）、
`active_total`、`pixels / bytes`、`output_pixels / output_bytes`、`outcome`、source / priority、
`job_id` と任意の `display_request_id` を持つ。`outcome=composite_cache_hit` の source / compose は
実処理を省略した印で、所要時間集計から除外する。早期 return / cancel / error は RAII guard により
`outcome=aborted` を残し、段の active counter も必ず減る。

画素・byte の基準は、resolve が source file bytes（解像度確定前なので pixels=0）、source / compose /
trim が RGBA、resize が入力 RGBA と出力 RGBA、jpeg が入力 RGB と出力 JPEG bytes、total が最終
JPEG の画素数と bytes である。`wait_ms` は各段で明示的に取得する `ContainerEngine` の cache / DB
handle mutex と、resolve 中の共有 `SettingsDb` inner mutex の待ち時間合計で、段の実行時間 `ms` とは
別に読む。PDF worker queue の待ちは従来どおり
`pdf.pool_dispatch.wait_ms` が正本であり、remote の `source.wait_ms` へ二重計上しない。

```powershell
python scripts/analyze_perf.py <perf_events.jsonl> remote-page
```

この集計は段ごとの p50 / p90、ms/MP、`active_others` 別の p50 / p90、lock wait の p50 / p90 / max
を表示する。同時本数とともに `ms` が伸び、`wait_ms` も伸びる場合は lock 直列化を疑う。
`wait_ms` がほぼ 0 のまま `ms` だけ伸びる場合は CPU またはメモリ帯域の競合を疑う。

PDF worker process の Render では、性能ログが有効な要求だけ、既存画像レスポンスの直後に固定長の
計測フレームを返す。`pdf.pool_recv` は従来の `rtt_ms` を変えず、次を追加で記録する。

- `worker_open_ms`: cache miss 時の `load_pdf_from_file`。cache hit は 0
- `worker_page_ms`: `doc.pages().get()`、page content 解析、ページ寸法取得
- `worker_render_ms`: `render_with_config` のみ（document open と page 解析を含まない）
- `doc_reused`: worker の直前 1 冊 document cache を再利用したか
- `worker_serialize_ms`: RGBA 化と既存画像レスポンス `Vec<u8>` の組立
- `worker_write_ms`: 画像フレームの `[4B len] + payload + flush` 完了まで
- `parent_read_ms`: 親の最初の応答 read が完了してから画像フレーム全体を読み終えるまで。
  最初の read が待った render 時間を読み取り時間へ混ぜない
- `response_bytes`、`worker_wire_bytes`、`worker_write_calls`、`worker_flush_calls`:
  worker の画像 payload / framing と、`StdoutLock` の外側で観測した Write 呼出回数
- `parent_wire_bytes`、`parent_read_calls`: 画像フレームだけを `BufReader` 経由で返した
  byte / Read 呼出回数。`parent_pipe_bytes`、`parent_pipe_read_calls` はその内側の
  `ChildStdout.read` を数え、次の小さい計測フレームを先読みした場合は byte 数が大きくなり得る

write と read は同じ pipe 転送区間を両端から測るため加算しない。
`critical_path_ms = worker_open_ms + worker_page_ms + worker_render_ms + worker_serialize_ms + max(worker_write_ms, parent_read_ms)`
とし、`timing_consistent` は計測フレームを取得でき、かつこの値が `rtt_ms` 以下のときだけ true。
残りは `unaccounted_ms`（queue/dispatch、request write、response parse/copy 等）に残す。
`metrics_available=false` では計測値を 0 として扱い、計測フレームの異常で受信済み画像を破棄しない。

---

### 7.6 全画面の描画の計測順（§1.968）

`FsRenderPerfStage` の enum・`ALL`・`EVENT_FIELDS` は、静止画の実行順でそろえる。
先頭は `FrameStart → NativeVideoBackdrop → StatePrecompute → ViewportPreparation →
HarvestPageDims → ReconcileFullscreenPageSlice → FsPageTurnDecisionForFrame →
PageTurnTargetLoadAndPrefetchWindow → PollPrefetch → ViewportRender`、以降は描画内訳の出力、
表示状態、ナビゲーションの排他的内訳、境界ヒント、再描画要求、末尾の順。
`*_ms` / `*_cycles` の欄名は変更しない。

記録境界は「同じ記録器で各段は高々1回、`ALL` の順へ前進のみ、飛ばし可」。
`mark_at` と `mark_navigation_at` は共通の `advance_stage` で debug 検査する。
動画の早期 return は `FrameStart` から準備の5段へ進み、中間の viewport 準備3段はゼロのまま。
各 mark は直前の mark からの差分だけを記録し、飛ばした段へ時間を配らない。
finish は従来どおり次の活動区間へ return までの残りを1回だけ入れ、後続はゼロとする。
全段の末尾まで記録済みなら残りは `unaccounted`。ナビゲーションの親子は従来の排他的残差を維持する。

`0d1b1f99f` (2026-10-11、§1.341 段1) が準備の5段を viewport 内へ移したとき、
定義順が旧順のまま残った。静止画では `FrameStart` の次の `NativeVideoBackdrop` が
旧定義の `HarvestPageDims` と食い違う。Rebased の3経路に加え、egui の immediate viewport は
`ctx.run_ui` の再レイアウトで同じ closure を複数回実行でき、こちらも準備を再記録する。
最初の準備にだけ `Option<&mut FsRenderPerfRecorder>` を `take` で渡すことで、
同じ描画の後続 pass と Rebased の再準備は記録器を受け取らず、時間は `ViewportRender` に入る。
描画や入力の機能を制限する案は採らず、計測の借用の寿命だけで組み合わせを減らした。
App のフィールド・viewport の所有や生成・入力処理は変更しない。

source inspection による同型入口・終了経路の確認（実行確認ではない）:

| 記録器 / 呼び出し箇所 | 結果・理由 |
| --- | --- |
| `render_fullscreen_viewport_with_root_input` の直接 mark 10箇所 | `FrameStart`、`NativeVideoBackdrop`、`StatePrecompute`、`ViewportPreparation`、`ViewportRender`、`FsViewportBreakdownEmit`、`ViewportShownStateUpdate`、`FsBoundaryHint`、`HandleFsRepaint`、`Tail`。静止画の順を定義へ反映。idx 無しは最初の mark 前、動画は準備後、path 変更/終了は closure 後に finish。snapshot 無しは記録器を破棄する既存経路で、逆順/再利用はない |
| `prepare_viewer_target_for_frame` の mark 5箇所 | `HarvestPageDims`、`ReconcileFullscreenPageSlice`、`FsPageTurnDecisionForFrame`、`PageTurnTargetLoadAndPrefetchWindow`、`PollPrefetch`。動画の直接呼び出し1箇所、静止画は `prepare_paged_viewer_frame` から。Rebased の3箇所は `None`、最初の準備入口も借用を一度だけ消費し、複数 pass の再記録を修正 |
| `FsRenderPerfRecorder::mark_at` / `mark_navigation_at` | 製品側の直接入口は各1箇所 (`mark` / `finish_fs_navigation_perf_with`)。前者は上の15箇所から。後者は順序つき41段の一括記録で、共通の前進検査へ変更。cycles は同じ段へ各1回の対応値を設定 |
| `handle_fs_navigation_with_render_perf` の finish 4箇所 | fast swap・collection の受理・連続 slideshow の進行で finish 後に return、通常末尾も1回。modal・page-turn defer 等の早期 return は記録器の作成前なのでナビゲーション段を飛ばす。外側の `FsBoundaryHint` までの差分に含まれ、二重計上しない。入れ子の open/page-decision は別の加算型記録器を使い、親の一括記録を再入しない |
| `UpdatePerfRecorder` | `update_frame` のローカル所有。23段の mark は22箇所と `service_initial_worker_results` 内1箇所で定義順。起動 overlay・全画面/動画/帰路の早期終了は finish 後 return、残りを次の区間へ1回だけ記録。子の全画面描画は別記録器、egui の外側の再 pass では新しい記録器を作る。変更不要 |
| `PreGridPerfRecorder` | `render_main_bars` 内9段、戻った直後の5段。条件分岐は仕事だけを飛ばし mark は飛ばさない。14段を1回ずつ通って finish、入れ子/再入への引き渡しなし。変更不要 |
| `PollPrefetchPerfRecorder` | 前提と違い、順序検査/next_stage は存在しない。top-level/fullscreen/rebase の呼び出しごとに別のローカル記録器。drain・upload・`build_static_fs_cache_entry` の往復は直前の mark との差分を `+=` する設計で、同じ区間を再加算しない。変更不要 |
| その他 / テストの直接呼び出し | `rg 'ALL.get\(self.next_stage\)|next_stage' src` で段順検査を持つのは上の FsRender・Update・PreGrid。FsOpen・FsNavigation・FsPageTurnDecision・PassthroughRendition は span の加算型でこの厳密順検査を持たない。既存単体テストの `mark_at` は明示した時刻の前進列、navigation の1テストは41段を一度だけ一括記録。追加テストの重複/逆順だけが意図的な違反 |

回帰テストは `src/ui_fullscreen/fs_render_perf_tests.rs` (`cargo nextest run -p mimageviewer --lib -E 'test(/fs_render_perf_1968_/)'`)。
記録器の単体テスト (静止画の順・動画の飛ばし・navigation の一括・重複と逆順の debug panic) と、perf を有効にして合成の静止画を
描く App のテスト 2 件 (ページ一覧からの Rebased の再準備、immediate viewport の 2 pass) を置く。perf は process 全体で有効になるので、
nextest の 1 テスト 1 プロセスを前提に独立したモジュールにしている。

## 7a. 既知の同期 I/O 残課題 (v0.8.2 以降で worker 化)

v0.8.1 で Codex レビューが指摘したが、通常運用での体感影響が小さいため当面据え置いている
同期 I/O 経路。環境 (ネットワーク/外付け/AV heavy) によっては体感停止を起こすため、
まとまったリファクタ時に worker 化する。

- **archive cache hit 判定** — [src/ui_dialogs/archive_convert.rs `try_archive_cache_lookup`](../src/ui_dialogs/archive_convert.rs)
  - `std::fs::metadata(src)` + `ArchiveCacheDb::lookup()` (SQLite SELECT + cache ZIP の
    `exists()`、stale 時は `remove_file()`) を UI スレッドで実行。
  - 発火点は `ConvertibleArchive` (RAR/7z/LZH) を Enter / ダブルクリックする瞬間のみで、
    通常閲覧・サムネイル処理のホットパスではない。ローカルでは 1ms 以下。
  - 直すなら `ArchiveConvertPhase::CheckingCache` を追加して worker で lookup、結果で
    cache 即開 / 変換確認へ分岐する形が素直。
- **sidecar import** — [src/app.rs `import_sidecar_to_dbs`](../src/app.rs) から呼ぶ
  `SidecarFile::load()` + `import_to_dbs()`
  - フォルダ切替時に `read_to_string` + JSON パース + DB へのインポートを UI スレッドで走らせる。
    mtime fast-path で通常は読まずに戻るが、外部更新後・移行後の 1 回は必ず読む。
  - 実測 (2026-08-26、733.9MB の旧形式サイドカー) で読み 0.8 秒。**移行後は 0.6MB** なので
    通常運用では問題にならない。worker 化は [next-release-backlog.md](next-release-backlog.md)
    §1.126 の残り。

Codex P3 (confidence 0.76-0.78)。§4 チェックリスト違反なので新しい同期 I/O を
足すときの悪例として参照してよい。

**sidecar flush は 2026-08-26 に解決済み。**`SidecarWriter` (専用スレッド 1 本) へ
内容を渡すだけになった。フォルダ切替が旧 flush の完了を待つ必要は無い —— まだ
届いていない内容は writer の pending に残り、`SidecarFile::load` がディスクより先に
そちらを見るため。詳細は [preset-and-adjustment.md](preset-and-adjustment.md) §9.3.2。

**「渡すだけ」は 2026-08-29 まで嘘だった。**渡す・pending から読み直す・worker が
書き出す、の 3 か所がそれぞれ `items` map 全体を deep clone していた。map の中身には
`local_adjust_layers` の `Vec<f32>` マスクが**画像原寸で**入る (24MP で 1 面 96 MB、
codec の document budget は保持データだけで最大 1 GiB を許す) ため、フォルダ切替・
編集終了・10 分周期・トレイ退避の**積む操作そのもの**が数百 MB の copy になっていた。
`items` を `Arc<BTreeMap<..>>` にし、書き換えを `Arc::make_mut` に通す copy-on-write へ
変更 (レビュー R-14)。複製が起きるのは「writer がまだ前の snapshot を持っている間に
書き換えた」ときだけで、そのときも 1 回。**新しくサイドカーへフィールドを足すときは、
UI スレッドが渡すのは `Arc` 1 個だけである性質を壊さないこと。**

### フォルダオープン時の巨大 local_adjust JSON 読み (2026-06 解決済み)

`h:\home\mimageviewer_old\testimage` の cold open 調査で、`sli_local_adjust_db` が
約 2.5 秒を占めるケースを確認した。原因は `local_adjust.db` の `layers_json` が
1 ページ数十 MB まで肥大化している状態で、グリッドの `局` バッジ表示のためだけに
`load_layers_by_prefix` が JSON 本体まで一括取得・deserialize していたこと。

対策として、`load_folder` / `rehydrate_page_edit_state_for_current_items` は
現在 `items` の page key に対して `page_path IN (...)` の exact lookup だけを行い、
`local_adjust_pages` を復元する。`page_path` は PRIMARY KEY なので追加 index は不要。
実際の `layers_json` は、フルスクリーン表示、補正レイヤーパネル、エクスポート準備など
該当ページの実体が必要になった時点で 1 ページ分だけ要求する。UI スレッドでは読まず、
`local-adjust-render` worker が `LocalAdjustDb` を read-only で開いて JSON を取得・deserializeし、
mask resize と compose まで済ませる。UI は §2.1 の pending を poll して検証済み結果だけを
1 フレーム 1 枚で upload する。

### 全検索 (Ctrl+G) の大量件数時スパイク

上記 2 件が「UI スレッドでの同期 I/O」なのに対し、こちらは「UI スレッドでの O(N) 計算」。
100 件程度では見えないが、横断お気に入り + 大量ヒットで顕在化する。

- **container mtime populate (Newer/Older ソート確定時)** — [src/global_search_ui.rs `ensure_container_mtime_populated`](../src/global_search_ui.rs)
  - ストリーミング中はスキップ済み (Codex 既往対応) だが、`done` になった時の 1 回だけ
    全コンテナに `std::fs::metadata()` を同期実行する。HDD / ネットワーク + 数百コンテナ
    だと 100-500ms ブロックする。
  - 直すなら (a) 検索 index の stored field に mtime を持たせて metadata 呼び出し自体を
    無くす、または (b) populate を worker 化して「取得中は path 順で暫定表示 → 完了時に
    再ソート」にする。(a) は index schema 変更が要るので重い。
- **cross-container nav list 構築** — [src/global_search_ui.rs `build_cross_container_nav_list`, `collect_hit_folders_dfs`](../src/global_search_ui.rs)
  - `collect_hit_folders_dfs` が全ヒットを走査するので、container 数 C × hit 数 H × depth。
    しかも fullscreen Ctrl+→/← は画像が見つかるまで `global_search_ctrl_nav` をループ
    する ([src/global_search_ui.rs `global_search_ctrl_nav_fullscreen`](../src/global_search_ui.rs))
    ため、Folder 枝ばかりの候補を跨いで進むたびに nav list を再構築する。
  - 直すなら `GlobalSearchState` に `nav_list_cache: Option<Vec<NavEntry>>` を持たせ、
    `containers` / `all_hits` / `sort_mode` / `done` が変わったら invalidate。あるいは
    `all_hits` を container_root ごとに前処理して単一 pass で全 nav list を作る。

どちらも Codex P3 (confidence 0.82-0.86)。v0.8.1 の即ブロッカーではないが「大量件数でも
UI を止めない」方針の未達項目として残す。

---

## 8. 関連コード (landmark)

| 役割 | 場所 |
|---|---|
| perf::event 基盤 + init | [src/perf.rs](../src/perf.rs) |
| `fs_upload_backlog` ペーシング | [src/app.rs `poll_prefetch`](../src/app.rs) |
| `scan_directory` (DirEntry::file_type 版) | [src/app.rs `scan_directory`](../src/app.rs) |
| DFS 事前スキャン | [src/app.rs `spawn_folder_nav`](../src/app.rs) |
| バックグラウンド Ctrl+F 検索 | [src/app.rs `execute_search`, `run_metadata_search`](../src/app.rs) |
| バックグラウンド Ctrl+S お気に入り検索 | [src/app.rs `execute_favsearch`, `poll_favsearch`](../src/app.rs) |
| バックグラウンドメタデータ読み | [src/app.rs `start_metadata_load`, `run_metadata_load`](../src/app.rs) |
| 起動時間計装 | [src/main.rs `emit_startup`](../src/main.rs), [src/app.rs `startup.first_frame`](../src/app.rs) |
| 解析スクリプト | [scripts/analyze_perf.py](../scripts/analyze_perf.py) |

---

## 9. hidden viewport の常時維持を避ける (2026-05-10 追加)

`ctx.show_viewport_immediate(...with_visible(false), ...)` を「次回表示のちらつき防止」目的で
毎フレーム呼ぶと、hidden viewport の維持コストが他フレーム作業を圧迫する。2026-05-10 の
perf log では `fullscreen_viewport_ms` が 30-70ms/frame を占めており、`keep_fullscreen_viewport_alive`
内の inactive hidden viewport 維持が主要候補だった (修正後は `keep_fullscreen_viewport_ms` /
`render_fullscreen_viewport_ms` / `ensure_native_video_front_ms` の分割計装で確認可能)。
非アクティブ時には呼ばないこと。終了直後 1 フレームだけ `Visible(false)` cmd 送信用に
show_viewport_immediate を呼ぶ用法は OK。

再入場時のちらつき対策は、アイドル時 keep_alive ではなく表示直前の hidden 生成で行う。
`render_fullscreen_viewport` は新規 viewport を `with_visible(false)` で作成し、作成後に
`DWMWA_TRANSITIONS_FORCEDISABLED` を適用してから `Visible(true)` を送る。これにより
1x1 → フルサイズの DWM 遷移や初期 white client の露出を抑えつつ、非アクティブ時の
viewport 維持コストを戻さない。

静止画の F11 ウィンドウ内表示切替では、`render_fullscreen_viewport` の実行中に
`native_video_in_window_active` が反転する。`App::update` は render 前後の embedded 判定を
OR してグリッド描画を抑止し、viewport → embedded では main 側へ画像を描いてから古い
fullscreen viewport を hidden にする。これにより背面の一覧が一瞬露出するのを避ける。
embedded → viewport では専用 viewport が OS 側で前面に出るまで main 側が通常グリッドへ
戻らないよう、短い `still_fullscreen_viewport_enter_suppress_until` 期間だけ黒地 +
holdover 画像を描く。これは既存テクスチャ参照の描画だけで、hidden viewport の常時維持や
同期ロードは増やさない。

**関連ルール**: `keep_fullscreen_viewport_alive` 実行後に `close_fullscreen` する経路で、
同フレーム内に fullscreen を再 open しない場合は明示的に `ctx.request_repaint()` を呼ぶ。
修正後の keep_alive はアイドル時ゼロコスト早期 return するため、cleanup 用の次フレームを
偶発的な input/focus repaint に依存させてはいけない。

**統一安全網**: `App::update` 末尾で `if self.fs_viewport_shown && self.fullscreen_idx.is_none()`
が true なら `ctx.request_repaint()` を呼ぶ。これにより `close_fullscreen` が update 内の
どこで呼ばれても次フレームで cleanup が確実に走る。個別 call site の `request_repaint` 追加は
意図表明としての価値はあるが、漏れたケースもこの安全網が拾う。

---

## 10. Overlay panel layout (Area + Frame::popup + ScrollArea)

フルスクリーン上の固定パネルを `egui::Area::fixed_pos` + `Frame::popup` +
`ScrollArea` で作る場合、`ScrollArea::max_height` だけではパネルが下端まで伸びる
保証にならない。egui 0.33 の `ScrollArea` は、最初に親 `Ui` の
`available_rect_before_wrap()` と `max_height` の小さい方を使うため、`Area` /
`Frame::popup` の自動サイズ文脈ではコンテンツ高に引きずられることがある。

下端近くまで伸びるパネルでは、ScrollArea の直前に親領域を明示確保する:

```rust
let body_height = (full_rect.max.y - ui.cursor().top() - PANEL_BOTTOM_MARGIN)
    .max(PANEL_MIN_BODY_H);
ui.allocate_ui_with_layout(
    egui::vec2(PANEL_W, body_height),
    egui::Layout::top_down(egui::Align::LEFT),
    |ui| {
        ui.set_min_height(body_height);
        egui::ScrollArea::vertical()
            .max_height(body_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // panel body
            });
    },
);
```

ヘッダ (タイトル、プレビュー、閉じるボタン) は ScrollArea の外に置く。これにより
縦スクロールバーが閉じるボタンと重ならず、ヘッダもスクロールしない。
パネルクリック吸収用の sink rect と、キャンバス操作を抑制する panel rect は、
可視パネルが伸びた高さに合わせて動的に作る。固定 1000px のような値は 1440p /
4K / 縦長ウィンドウで下端まで届かない。

内容量に合わせてコンパクトにしたいパネルでは、前フレームの
`ScrollAreaOutput::content_size.y` を保存し、その値を次フレームの確保高さに使う。
この場合も、親領域を確保してから `ScrollArea` を置く点は同じ。

---

## 11. hidden / トレイ常駐中の repaint 契約 (2026-08-03)

Windows の非表示 HWND は通常の `RedrawRequested` を返さない。したがって repaint scheduler は
「要求時刻が来たら `ControlFlow::Poll` にして OS redraw を待つ」という可視 window 用の契約を
そのまま hidden / minimized window に適用してはならない。eframe 0.33.3 のこの欠陥が、
トレイ格納後に `App::update` は止まっているのに main thread が 1 コアを占有する原因だった。
計装と producer / consumer の詳細は
[tray-residency-cpu-spin-investigation.md](tray-residency-cpu-spin-investigation.md) を参照する。

このプロジェクトの契約は次のとおり。

- visible window は従来どおり `request_redraw` → OS `RedrawRequested` → `run_ui_and_paint` で消化する。
- invisible / minimized window の期限到来 repaint は vendored eframe が直接 `run_ui_and_paint` して
  消化する。hidden window に対して `ControlFlow::Poll` は設定しない。
- hidden 中にアプリが要求した repaint は最短 100 ms に制限する。direct pass 後は既存時刻と
  `now + 100 ms` の最大値だけを採用し、即時要求を後ろへ送る一方、先の予定を早めない。既存要求の
  無い still / paused tray resident に heartbeat を作らない。
- Pending thumbnail、worker completion、fullscreen cleanup など個々の producer に
  `tray_active` guard を追加しない。producer を黙らせると復帰時の完成通知や viewport command を
  失うため、consumer である scheduler 側を正しくする。
- active resident media だけは既存 tray thread の bounded 50 ms `WM_PAINT` bridge を使う。
  scheduler direct pass と bridge callback は同じ winit main thread 上で直列化され、全 update 入口が
  bridge の単一 pending claim を ack する。EOF resolver / typed handoff まで wake projection を維持
  するため、動画・音楽の EOF / 次トラック遷移は scheduler の 100 ms 下限ではなく 50 ms 粒度で
  進む。open / restore / quit / external activation の wake 経路も変更しない。
- hidden 時の `sleep`、無条件 `Wait`、repaint 全消去は CPU を薄めるだけ、または正当な wake を
  失うため禁止する。

この契約は root / fullscreen / detached の全 native window に共通だが、detached viewer の
predicate、viewport identity、host / presenter ownership は変更しない。event-loop scheduler を
変更した場合は `cargo test -p mimageviewer --lib` に加え、vendored eframe の hidden repaint unit test と
`check-idle-health.ps1 -Scenario tray-residency` を実行する。
