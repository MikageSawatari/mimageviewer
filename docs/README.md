# docs/ — ドキュメント索引

修正作業の前に、関連するドキュメントを読んで全体設計を把握すること。

## 設計ドキュメント (これから作業する前に)

**迷ったらまず [architecture-overview.md](architecture-overview.md) から。**
**動き (仕様) を決めるときは、先に [behavior-principles.md](behavior-principles.md) (判断基準) を読む。**

| ドキュメント | 読むべきタイミング |
| --- | --- |
| [editor-files-1460-plan.md](editor-files-1460-plan.md) | §1.1460 段 1 の設計 (未実装)。PSD・PSB・.clip・.kra・.ora の完成の絵を普通の画像と同じように見せる。書庫と Susie の扱い、上限、色、縮小版の知らせ |
| [editor-files-1460-research.md](editor-files-1460-research.md) | §1.1460 PSD・CLIP STUDIO の .clip など、画像エディタのファイルを見る機能の調査 (未実装)。形式ごとの難しさ、ライブラリとライセンス、段階と手間、競合 |
| [model-files-1461-research.md](model-files-1461-research.md) | §1.1461 VRM・.blend・GLB など、3D のファイルを見る機能の調査 (未実装)。描き方の比較 (自前 wgpu / Rust の部品 / WebView2 + three-vrm)、段階と手間、競合 |
| [addon-removal-1445-plan.md](addon-removal-1445-plan.md) | §1.1445 追加モデル・編集用パック・TensorRT 部品・動画の途中データ等の削除と再導入。把握しているファイルだけを削除する共通処理、退避、リンク、予約削除の順序 |
| [input-assignment-unify-1212-plan.md](input-assignment-unify-1212-plan.md) | §1.1212 キー・マウス・ジェスチャ・リング・パッドX+方向の全10画面共通化。候補と実行、3タブの設定、矢印優先、右クリックとの共通操作、互換性と更新履歴案。画面の対応は [ui-parity.md](input-assignment-1212/ui-parity.md)、修正記録は [stage5-fixes.md](input-assignment-1212/stage5-fixes.md)・[stage7-fixes.md](input-assignment-1212/stage7-fixes.md) |
| [row-stars-1403-1404.md](row-stars-1403-1404.md) | §1.1403・§1.1404 削除・名前の変更の後に、ほかの行の★と回転を保つ。行の番号で持つ値の持ち主、当たった行だけの読み直し、読み取りに失敗した時、残る制限 |
| [seekbar-wheel-1263-plan.md](seekbar-wheel-1263-plan.md) | §1.1263 動画・音楽のシークバーの上のホイールで、カーソルを左右に動かす。受ける順番、端での止め方、窓のスレッドへの渡し方、設定 |
| [result-reading-1411.md](result-reading-1411.md) | §1.1411 Ctrl+G と Everything の結果から開いた時に、直前のフォルダ・本の読書位置と内容の識別を記録しない。判定の場所、変えていない一覧 |
| [slideshow-shuffle-plan.md](slideshow-shuffle-plan.md) | §1.1198 スライドショーの一覧順 / ランダム。静止画の派生列、context 所有、巡の成立時の採用、設定・本の除外・手動送り・先読み・Collection の契約 |
| [audio-effects-bypass-1142-plan.md](audio-effects-bypass-1142-plan.md) | 音響調整の保存しない一時オフ、ローカル pump の reset と FX 操作 |
| [ai-tag-search-scaling-1022-plan.md](ai-tag-search-scaling-1022-plan.md) | §1.1022 大量の AI タグ検索。見えるタグの索引・単一常駐 worker・snapshot と data_version の更新条件・同値試験・合成 DB の計測 |
| [reference-board-975-plan.md](reference-board-975-plan.md) | §1.975 資料ボード。画像をフレームレスの窓でデスクトップに置き、ワークスペースとして保存・切り替える。他アプリ (PureRef・Snipaste・PixPin ほか) の調査、専用スレッドのネイティブ窓 (egui viewport・detached とは別)、取り込み時の複製の保存 (`ref_board.db`)、非破壊の切り抜き、配置 / 固定モード、利用者への質問。設計段階・未実装 |
| [cvd-simulation-plan.md](cvd-simulation-plan.md) | §1.931 色覚の多様性の見え方シミュレーション。他ソフトの実装の調査 (変換モデル・線形 RGB・程度・表示だけか補正か)、LUT プリセット案との比較、推奨の表示だけの校正 (描く surface ごとの最後の pass)、利用者の判断事項。設計段階・未実装 |
| [folder-manual-order-plan.md](folder-manual-order-plan.md) | §1.911 フォルダごとの手動順。単一 DB actor と記録索引、context 所有状態、物理一覧の resolver、ソート UI とリセット、サムネイルの並べ替えドラッグ、Remote の読取専用表示。実装記録は各段の小節 |
| [operation-script-plan.md](operation-script-plan.md) | §1.363 操作のスクリプト。段1〜5実装（段5は実装済み、自動検証・独立実装レビュー・設計担当の検収・実機は未確認）。環境設定の下書きと初回確認、単一FIFOのLoad/Open/Reset、状態表示と公開マニュアル。イベント可は同期32＋open限定2、動画の再生・ループ・全シーク9操作は不可。段4は関連253テスト成功・独立レビューACCEPT、費用の実測と実機は未実施。段5の確定設計は§4.1.1、段4の詳細は§16。§18はF12の画像窓の手動スロット対応、所有passと通知面の照合。今回差分のRustビルド・テストと実機は未実施 |
| [drive-tabs-793-plan.md](drive-tabs-793-plan.md) | §1.793 ツールバーのドライブ欄 (ドライブ別の最後の場所を常設ボタンから開く)。A/B の記録から導くドライブの集合、キー操作と共有するドライブ移動の worker 解決、置き場所・右クリック・利用者判断。設計段階、未実装 |
| [folder-tree-dnd-plan.md](folder-tree-dnd-plan.md) | §1.464 ツリー行への D&D と右クリック貼り付け、§1.821 一覧ドロップ。表示済み pass の形・ROOT OLE target・既定操作のボリューム確認・共有受付と転送 owner。generic Shell image と target description を使用。実装記録と未実施の検証は §14〜15 |
| [grid-folder-drop-and-handle-release-plan.md](grid-folder-drop-and-handle-release-plan.md) | §1.858 B・2 / §1.860 (v5.7.0 予定、設計中)。移動・名前の変更・削除の前に mIV が持つ ZIP / PDF の handle を手放す「変更の囲い」、一覧の実フォルダのセルへのドロップ、外部からのドラッグ中の落とし先の強調と説明のバッジ |
| [hover-805-measurement.md](hover-805-measurement.md) | 5ch 報告 805 の環境設定・操作カスタマイズのホバー計測。GPUを使わない ignored harness、dialog_frame perf event、dialog-frames集計と観測限界 |
| [hover-809-gpu-work-measurement.md](hover-809-gpu-work-measurement.md) | §1.809 のテスト専用A/B計測とC見積もり。primitive完全一致率、offscreen GPU pass費用、present未測定の限界と省略条件のソース棚卸し |
| [clear-history-actions.md](clear-history-actions.md) | 検索欄の入力履歴・閲覧履歴の全件消去をキー／リングへ割り当てる操作。共有処理・保存・確認・検証 |
| [metadata-panel-spread-target-plan.md](metadata-panel-spread-target-plan.md) | §1.712 情報タブの左右ページ選択。編集／読書位置から独立したcontext所有、全ページ情報の対象、末尾補助表紙と初期化規則、検証 |
| [list-order-book-navigation-plan.md](list-order-book-navigation-plan.md) | §1.444 一覧の表示順で前後の本へ移る操作。凍結列の context 所有・都度位置解決・既存 fullscreen 採用経路・検証記録 |
| [search-result-navigation-682-688-plan.md](search-result-navigation-682-688-plan.md) | §1.682 Everything の一覧順移動と §1.688 検索中の明示移動。追補 §12 の本・コレクション・フォルダを開く全入口、成功時だけの検索終了・失敗/取消保持、入口監査と検証記録 |
| [search-filter-behavior-overview.md](search-filter-behavior-overview.md) | §1.1080 の土台。Ctrl+F/S/G/T・Everything・絞り込みバー・★フィルタ・内容の区分について、結果から本・フォルダへ入った後の条件・移動・戻りの今の挙動 (2026-12-13 のコード読み) と、そろっていない点・決めること |
| [section445-stepped-slider-input.md](section445-stepped-slider-input.md) | §1.445、GPUメモリ上限などの手入力。eguiの編集状態とstep丸めの原因、共通修正、兄弟欄とheadless回帰・検証記録 |
| [section443-font-color-fix.md](section443-font-color-fix.md) | §1.443、単色 EBDT 字形のカラー誤判定。epaint 0.37 の vendor 差分、実フォント・mesh 回帰と検証記録 |
| [gpu-init-fallback-plan.md](gpu-init-fallback-plan.md) | §1.448 GPU 初期化と§12の§1.429 surface設定失敗。`--gpu-backend`、DX12 の FXC 固定、初回 device 作成だけの DX12 → Vulkan 有限選択、試行別診断と起動中だけの Error 保存。報告環境の原因や改善は未確認 |
| [render-init-failure-report-plan.md](render-init-failure-report-plan.md) | §1.428 run_nativeのErr終了。watchdog休止・原因連鎖の記録・cleanup・終了flush後のnative通知、script自動実行時の表示抑止と検証記録。初回rootのsurface設定失敗は§1.429でErrへ接続し、起動後のsurface失敗とuncaptured-error handlerは従来のpanicを維持 |
| [detached-snapshot-reader-plan.md](detached-snapshot-reader-plan.md) | 2026-10-15利用者採択はC1だけ。独立reader／promote後の受動更新を停止、能動Operation／BookAppend系の由来は要求・保留・完了・restartまで既存cause型で保持。整理完了もOperationへ接続。関連970件成功、fmt・通常／portable check成功。full一回は音声pumpの1件失敗・単独では成功、vendor gate未実施。実装・検証記録は§9。linked中は変更なし。案Aは履歴・source／main-owner境界だけ参照、C2／C3は今回対象外 |
| [dev-policy.md](dev-policy.md) | **設計・不具合修正・保存データの変更・報告の方針の全文**。CLAUDE.md と AGENTS.md の要約の正本。不具合修正の原則、状態の組み合わせを減らす、まれな失敗の割り切り、退行の相談、観測の出どころ、リリース済みデータの移行、detached の凍結 |
| [model-roles.md](model-roles.md) | 担当とレビューの分担の正本 (ClaudeCode・Codex・agy)。モデルと effort、引き継ぎ、レビューの粒度、決めた経緯 |
| [claude-code-notes.md](claude-code-notes.md) | ツール呼び出しが生テキストで漏れた時の対応と、「CLAUDE.md の〜節」の行き先の表 |
| [coding-conventions.md](coding-conventions.md) | CLAUDE.md から分けたコーディング規約の全文。UI・ダイアログ・パネル・IME・スクロール・配色・並行処理・UI スレッドの I/O・グリフ・外部ツール向けテキストを触るとき |
| [native-dependencies.md](native-dependencies.md) | CLAUDE.md から分けたネイティブ依存物の管理。vendor/ の復旧、PDFium・ONNX Runtime・Susie・FFmpeg・LibRaw・VST3 bridge の更新やビルド |
| [release-checklist.md](release-checklist.md) | **リリース手順チェックリストの正本**と配布形態。リリース作業を始めるときに最初に全部読む |
| [codex-cli-usage.md](codex-cli-usage.md) | Codex CLI でレビュー・実装を依頼するときの手順 (resume・stdin・出力の受け取り) |
| [agy-cli-usage.md](agy-cli-usage.md) | Antigravity CLI (agy、Gemini) を補助の担当として呼ぶ手順 (読み取り専用の許可設定・worktree と sandbox・会話の継続・使用量・規約)、AGENTS.md の 24,000 バイト上限、役割分担の案 (未決定) |
| [test-build-memory-plan.md](test-build-memory-plan.md) | 全体テストのビルドのメモリ対策 (§1.908 統合テストを `tests/integration.rs` の 1 crate に、§1.910 test-full の同時数上限 8、§1.909 は採らない)。計測の方法と結果、`--test <name>` から `--test integration <name>::` への読み替え |
| [development-build-and-test-native.md](development-build-and-test-native.md) | Windows ネイティブ挙動の実機確認用バイナリと、検証起動時の設定データ保護 |
| [git-workflow.md](git-workflow.md) | 整形・コミット・共有作業ツリー・worktree 撤去の運用 |
| [forum-reply-policy.md](forum-reply-policy.md) | 利用者報告の調査・返信。5ch の直接取得を禁止する原則と、利用者が新着を確認して明示依頼する特定の Codex 会話だけの例外 |
| [v5-integration.md](v5-integration.md) | v5 系の統合順、merge 衝突の解消、統合後の検証と引き渡しの記録。master は v4 系に維持 |
| [public-wording-policies.md](public-wording-policies.md) | 公開文書の表記ポリシー (外部ダウンローダ・モザイク関連) と、コード修正時のドキュメント同時更新 |
| [tag-storage-and-xmp.md](tag-storage-and-xmp.md) | タグ / レーティングの保存先、ファイルへ XMP を書く経路と ExifTool 検証 |
| [remote-debugging.md](remote-debugging.md) | mIV Remote の不具合調査。サーバ側ログの場所と読み方 |
| [project-reference.md](project-reference.md) | 技術スタック・ファイル構成・対応形式・性能メモ・スクリーンショット素材の切り出し |
| [section353-zip-refresh-location-plan.md](section353-zip-refresh-location-plan.md) | §1.353 ZIP の更新位置。facet帰路・起動復元を修正、回帰9件追加、独立最終ACCEPT。targeted618実行／596件・vendor54件・fmt・通常／portable check・最新dev成功。full一回exit101の失敗48件を全補完、再実行なし |
| [section375-operation-reconcile-plan.md](section375-operation-reconcile-plan.md) | §1.375 R10、LISTrev13独立設計ACCEPT・実装／独立コードレビュー／自動検証完了。前回／今回の走査の行signature一致時だけinstall・世代・thumb再要求を省く。自動sidecar取込なし、未反映DB値／外部sidecarは明示更新・開き直しで反映。fork記録・§1.314・mainのdirty／cutoffを維持（独立readerの受動購読はC1追補で停止）。targeted406実行／391件、fmt・通常／portable check・最新dev成功。full最終13,531成功／失敗0／ignored63。初回3失敗と修正・性能測定は§8.2、実機確認待ち |
| [section373-book-append-undo-plan.md](section373-book-append-undo-plan.md) | §1.373 R7実装・独立ACCEPT、通常rescanの選択復元退行も修正済み（§7.10）。同じAppend workerで画像作成前に八storeを初期化し、copy report値のcache採用を撤去。ごみ箱Undo・UndoAppend限定排他は維持。Refresh cursorは受理済みhydrationで一度だけ優先解決し、★固定の物理子の復元資格と起動復元資格を分離。最終targeted279実行／237件、fmt・通常／portable check・確認用build成功。full最終完走一回は13,493成功／0失敗／既存ignored63件。追加findingによる中断一回は成功証拠に含めない |
| [everything-search-plan.md](everything-search-plan.md) | §1.374 Everythingファイル名検索。Stage1履歴と§14の実装台帳、直接IPCの公式wire根拠、単一Search owner/完了採用/main modal、raw10,000件、Root/PhysicalChild帰路、Ctrl+R、PDF prerequisite。実装中・自動gate/独立レビュー/実機確認待ち |
| [async-log-writer-plan.md](async-log-writer-plan.md) | §1.356 通常／perfの同期ログI/OによるUI・stderr reader停止。単一writer、有界queue・欠落、重要診断、終了flush、診断ZIP workerの完了barrier、解析gateの保存証明／判定不能。2026-10-09利用者決定済み・実装／検証記録 |
| [log-privacy-1372-plan.md](log-privacy-1372-plan.md) | §1.1372 ログにファイル名・フォルダ名などを書かない設計 (段 A〜C は v6.11 の master に入った)。専用のマクロで、引数を型ごとに、そのまま書くか番号にするかを決める。ログの置き場所・古いログ・zip・子 process・Remote の扱い |
| [details-name-color-plan.md](details-name-color-plan.md) | 詳細一覧の名前色。フォルダ黄系・六分類、標準カスタム/強め固定、選択/チェック共通色、切り取り不透明と設定保存・検証 |
| [raw-libraw-plan.md](raw-libraw-plan.md) | RAW の内蔵現像、プレビュー差し替え・編集 gate・Remote・設定・配布を触るとき |
| [libraw-source-distribution.md](libraw-source-distribution.md) | LibRaw の対応ソース・checksum・notice の準備と公開手順 |
| [ime-process-keys-plan.md](ime-process-keys-plan.md) | IME 処理済みキーの根本修正。I1 共有化、I2 の経緯・Google / MS-IME の先行実機記録、300ms grace 撤去、focus 所有、egui 本家 #7967 との整合と移植検証 |
| [architecture-overview.md](architecture-overview.md) | 全体像の把握。レイヤー構造・モジュールマップ・永続化ストア一覧 |
| [book-key-migration-plan.md](book-key-migration-plan.md) | §1.272/§1.273 本の並べ替え・移動/コピー・改名・削除と中央 DB の追従、§1.245 しおり番号の正本。設計 v4、§3.10 で実装中の判断を決定。単一 owner、FS 前の静止、STORES 方針列、移行元優先、service 内の本移動参照解除。別窓・Snapshot は作り直さず、旧 path 再照合の限界は §3.10。全件テスト・レビュー追補は §8.7、D2c は §8.8、削除 purge と XMP ★ import の取消境界は §8.9 |
| [book-composition-plan.md](book-composition-plan.md) | §1.242 本の構成。B1採択設計とB2実装・検証の正本。方向・表紙・順序・hidden・ページ指定を保存し、通常builderで組を自動生成。旧units移行なし。Remoteの制限範囲・表示許可・位置・転送・出力・editor行高の受入条件を含む。旧G履歴は保持。画像folderは対象外でStored ZIPへ変換する。次のリリース向けnext-bookで開発 |
| [image-folder-to-zip-plan.md](image-folder-to-zip-plan.md) | §1.242 の独立した画像folder→Stored ZIP変換の設計R3（対象7346683c6、独立レビューACCEPTは利用者報告）、実装中。画像タグのZIP本体集約、XMP評価補充、favorite表示状態FIFO、取消/完了選択、既存再帰範囲。2026-10-12利用者決定でCollectionは元参照を保持し、型拡張・容量検査・複製を除外。同名3択と旧ON→本表示/旧OFF→両方表示は決定済み |
| [search-thumb-parent-catalog-plan.md](search-thumb-parent-catalog-plan.md) | §1.741 検索・★一覧・履歴など複数の親を並べる一覧で作ったピンなしの画像・ZIP・PDF の表紙を、親フォルダの通常 catalog に通常キー・通常署名で置く。検索は他の一覧の pool を借りず自分の pool を持つ。設計確定 (r5 ACCEPT)・実装未着手 |
| [thumbnail-request-lifecycle-plan.md](thumbnail-request-lifecycle-plan.md) | §1.360 サムネイル要求とCPU画像の単一owner、保存/画像両終端、request ID相関、動画のidle/repaint/進捗投影、tray両測定、回帰・検証証拠 |
| [thumbnail-keep-owner-1118-plan.md](thumbnail-keep-owner-1118-plan.md) | §1.1118 サムネイル保持帯 (grid band) の所有者を投影中の context が main かの 1 判定にそろえる (連動の窓で一覧を捨てない)、fork 前のページ一覧の close、fork した子の複製は既存の動き |
| [section327-startup-window-flicker-investigation.md](section327-startup-window-flicker-investigation.md) | §1.327 起動時の白窓、native診断の採取・観測限界、利用者ログで確認した最大化起動の原因、採用したnormal表示後の一度だけの最大化 (§8)。大規模backend案 (§7) は将来候補 |
| [notification-duration-policy.md](notification-duration-policy.md) | §1.402 成功通知の簡潔化と時間の全体設定。単一時間ポリシー、typedな種類、固定秒数/nativeの適用・例外と呼出元棚卸し |
| [display-mirror-1039-plan.md](display-mirror-1039-plan.md) | 画像・動画の表示専用の左右反転。段1の状態・幾何・動画合成・操作・凍結画像の境界と実装台帳 |
| [display-pipeline.md](display-pipeline.md) | サムネイル表示・フルスクリーン描画を触るとき。**補正/AI/回転の適用順の決定版** |
| [section403-front-popup-input-investigation.md](section403-front-popup-input-investigation.md) | §1.403 予定の調査。静止画の前面 UI / layer / input gate と raw consumer の到達表、3件の実描画再現テスト、所有単位の所見。未修正 |
| [audio-output-1114-plan.md](audio-output-1114-plan.md) | §1.1114 音声の出力先 (機器の選択・WASAPI 排他・ASIO)。出力機器の単一所有者 `audio-device` スレッド、開いた stream のレートを運ぶ ticket、起動時に決めるレート (出力も mIV Sound も終了まで同じ、設定の変更は再起動で反映)、失敗の戻り方、ASIO SDK の規約調査と契約の手順。設計 ACCEPT (独立設計レビュー r5、2026-12-16)。実装は統括の指示待ち |
| [audio-close-drain-1351-plan.md](audio-close-drain-1351-plan.md) | §1.1351 動画を閉じるとき、機器のバッファに残った前の音を無音で流し切ってから止める。原因 (コードと再現テスト)、無音の数え方、待つ場所 (`audio-device` の `Release`)、使い勝手の変化 |
| [exit-relaunch-1425-plan.md](exit-relaunch-1425-plan.md) | §1.1425 終了の片付け中に起動された時、終わるのを待ってから窓を出す。単一起動の 3 状態 (いない・動いている・片付け中)、起動の 4 つの入口、終了側の順番、版の混在とインストーラ |
| [audio-standby-1408-plan.md](audio-standby-1408-plan.md) | §1.1408 音声の出力 (共有・WASAPI 排他) を、閉じた後も 3 秒だけ無音で動かして次へ使い回す。物理の出力の持ち主 (`audio-device` の台帳)、書き込み元の差し替え、場面ごとの動き、動き出しの待ちと停止の判定を分ける直し |
| [audio-album-art-plan.md](audio-album-art-plan.md) | **§1.347 利用者実機確認の成功記録、共有設定を「表示 → サムネイル」へ移設・動画と音声の画像省略一致を確認 (§22)、Remote受付証明/ZIP RAW継続の修正・検証と取消保証の文書訂正 (§21)、bounded Rust gateの受入証拠 (§20)、前実装検証 (§19)、FFmpeg gate失敗履歴 (§15)**。動画と共通の同名 sidecar と MP3 埋め込み画像を本体・Remote の一覧に表示する仕様・実装と検証記録。既存設定・画像行省略・出所と更新、3 択の音声表示マーク、Rust APIC 読取の依存比較・割当前上限と新 gate、再生時割当の別観測、終端状態、catalog、IPC 版、2026-10-08 利用者訂正 (手動 pin は範囲外) |
| [final-cover-spread-plan.md](final-cover-spread-plan.md) | 末尾に表紙を添える見開きの実装・検証記録。本体・連結読み・Remoteで共有する描画構成、読書位置と表示役割の分離、全体/本別設定 |
| [stem-separation-1406-plan.md](stem-separation-1406-plan.md) | §1.1406 曲や動画の音をパートに分け、パートごとに音量を変えて聴く機能の設計 (未実装)。使い方、モデルの取得と再配布の条件、残す音、再生のどこで混ぜるか、準備の持ち主。計測は [stem-separation-1406-research.md](stem-separation-1406-research.md) |
| [one-page-step-plan.md](one-page-step-plan.md) | §1.796 見開きのまま1ページ送り。保存しないcontextごとの起点、構成ありの本の受付、表示単位への反映、受理済み切替での退役、演出中の保留と検証記録 |
| [spread-shift-memory-plan.md](spread-shift-memory-plan.md) | §1.364 R3、D2/D2bの履歴と§11.6の2026-10-11利用者決定。D1の永続root/相対payload移行は維持し、D2cでopen-contextのroot追従・同本pending-open直列化を撤去。§11.7で独立resume fence、§11.8でretained調整保持とscope epoch、§11.9で書込み前import取消の変更なしleaseを規定。D3はRemoteのfull-scope保存基点解決・完全応答parity・acquire/SetSpread fenceと共有C1–C12 fixture。masterで確認した既存budget制限と変換書庫のlogical base keyを保持。検証記録は§11.10、G3 consumerは未統合 |
| [spread-shift-contract-fixtures.md](spread-shift-contract-fixtures.md) | §1.364 D3のE→G3共有C1–C12 fixtureとnext-bookのconsumer接続。E供給時点の履歴、G3のadmission/restore/builder/mode-only検証、G4で接続するeditor C7/C9を区別する |
| [section218-singleton-spread-placement.md](section218-singleton-spread-placement.md) | §1.218見開き端の単ページ配置。実装・自動検証・独立レビュー・確認build完了、本体・Remoteの利用者確認済み。ページ構成を変えない配置、全体/本別設定、連結読み・Remote・保持画像の共通geometry |
| [spread-endpoint-and-blank-pages-plan.md](spread-endpoint-and-blank-pages-plan.md) | §1.239先頭/末尾の配置分離と§1.240端近くの実ページ単独表示。旧設定移行、白い空き slot の描画、Remote・多窓検証、将来の本構成との境界 |
| [async-architecture.md](async-architecture.md) | 並列処理・キャンセル・キャッシュ競合を触るとき。ワーカー一覧とテンプレ。動画 packet/control channel、bridge 内 per-slot VST GUI thread、Normalize scan lifecycle を含む |
| [similar-index-incremental-reconcile-plan.md](similar-index-incremental-reconcile-plan.md) | 類似索引の全件反復を解消する独立ブランチの設計・実装計画。watch 差分、収束条件、scope prune、検索 snapshot 公開と synthetic 検証 |
| [similar-index-flaky-startup-marker-investigation.md](similar-index-flaky-startup-marker-investigation.md) | startup marker テストの負荷時失敗。base 公開の error 5 を自然再現し、同一 manager の構成変更による loader 競合も決定的に確認。調査時点の方針候補・証跡を記録。修正は後継owner計画の実装記録を参照 |
| [similar-index-array-owner-plan.md](similar-index-array-owner-plan.md) | §1.404 の採択設計と実装・検証記録。store ごとの単一配列 owner、load/refresh/compaction/prune の直列化、ack・query scope・shutdown と再オープン、回復入口・診断・受入条件。実装済み、gate結果は§16 |
| [similar-index-startup-and-delta-optimization-plan.md](similar-index-startup-and-delta-optimization-plan.md) | 起動FS確認の分類別計測と、更新時DB整理のscope限定化・メモリ案比較。実装・性能検証記録 |
| [similar-book-query-limit-plan.md](similar-book-query-limit-plan.md) | **完了 (2026-09-19、利用者が実機で確認)**。ページ数上限 3,000 / 候補の総ページ予算 10,000。旧 §1.254 「この本と重なる本」が大きな画像フォルダで終わらない件の正本。perf ログ・索引 DB・読み取り専用ベンチの実測 (所要時間は候補の本の総ページ数で決まる)、対称のページ数上限 + 仕事量の予算、「索引を更新中です」表示の削除、再測定手順 |
| [section228-similar-container-preopen-plan.md](section228-similar-container-preopen-plan.md) | §1.228 起動時と「今すぐ確認」で変更がないZIP/PDFの再列挙を省略する条件。Initial / UserCheck の再利用、修復Full・差分更新の維持と検証記録 |
| [section223-compare-wipe-guidance.md](section223-compare-wipe-guidance.md) | §1.223 比較ワイプ境界の常時表示とCtrl中の非表示。既存の比較セッションへの操作状態統合、準備中と終了時の契約 |
| [section164-force-new-crop-frame.md](section164-force-new-crop-frame.md) | §1.164 修飾キーによる切り取り枠の新規作成。開始時の操作決定、Spaceパン優先、キー割り当てと入力所有の維持 |
| [section221-context-menu-layout.md](section221-context-menu-layout.md) | §1.221 右クリック専用設定ページ、表示場面の確認と項目・区切り線の編集。静的項目と動的固定枠の分離、設定互換性、共通メニュー解決と検証記録 |
| [section220-cut-item-appearance.md](section220-cut-item-appearance.md) | §1.220 切り取り中の実項目表示。クリップボードの所有・通知・貼り付け結果、Explorer形式の読取と、半透明の一覧内容・ハサミ表示の描画境界 |
| [clipboard-capture-plan.md](clipboard-capture-plan.md) | **設計確定 (第 8 版)・S1 実装中**。クリップボード取り込み。コピーした画像の自動保存と、コピーしたページ HTML の画像を選んで保存する機能。専用 listener、右下の非アクティブ小窓、参照元の規則、ファイル名とスタック、段階と検証 |
| [browser-to-miv-plan.md](browser-to-miv-plan.md) | **§1.818 調査・設計 (2026-11-20 に段 2 を表示領域に重ねる形へ書き直し、判断事項は利用者が決定。段 1 単独では出さず段 2 から作る。実装は未着手)**。ブラウザで見ている画像を mIV で開いて 3D 写真・アップスケールで見る・保存する。受け渡し方式の比較、X・pixiv の規約とChrome拡張の配布の一次情報、段 1 (取り込みの小窓の [見る]) と段 2 (拡張「mIV で見る」、ブラウザの表示領域に mIV の窓を重ね「ブラウザ閲覧」フォルダへ保存) の骨子 |
| [browser-view-single-page-plan.md](browser-view-single-page-plan.md) | **§1.870 設計 (2026-11-23、実装は未着手)**。ブラウザから開いた画像が保存先の別の画像と見開きになる件。保存先のフォルダはページ構成の既定を単ページにする案 (窓の経路に触れない) と、退けた案 |
| [container-index-startup-optimization-plan.md](container-index-startup-optimization-plan.md) | コンテナ索引の起動・watch更新に共通するDB直下置換SQLの範囲限定。小規模修正の設計・検証記録 |
| [ui-responsiveness.md](ui-responsiveness.md) | UI スレッド同期 I/O で UI を止めないための設計方針。**新機能追加前にチェックリスト §4 を必ず見る** |
| [section801-close-navigation-investigation.md](section801-close-navigation-investigation.md) | §1.801、AI高画質化中に本を閉じた際のpre-scan待ち。同期到達先の棚卸し、型付き小区間とロック取得待ちの計装、fake handler検証。利用者事象の原因は未確定・修正は未実装 |
| [startup-diagnostics-plan.md](startup-diagnostics-plan.md) | §1.241 常時起動timeline、実PRESENT、5秒Indexer overlay、単一採用、狭いwatchdog。Phase Aと§1.335統合後の初期フォルダPhase Bの境界は§10 |
| [ai-crash-655-investigation.md](ai-crash-655-investigation.md) | §1.482の調査・確定設計・段階実装。終了印/次回通知、活動中checkpoint、panic/native/device-lost、現役ORT失敗の即時通知と安全なコピー。段A〜D実装済み・実機未確認。段A〜Cは独立ACCEPT、段Dは検証・受入中 |
| [preferences-layout-guidelines.md](preferences-layout-guidelines.md) | 環境設定 UI のページ構成、配置、レスポンシブレイアウトを触るとき |
| [v3.7.0-input-and-still-seek-plan.md](v3.7.0-input-and-still-seek-plan.md) | v3.7.0 の動画ホイール・マウスボタン割り当て、段階別シーク秒数、詳細表示起点の不具合と静止画サムネイル列5段階の実装計画 |
| [release-check-automation-plan.md](release-check-automation-plan.md) | **2026-10-11利用者採用、2026-11-21からサブPC向けキット経路を追加**。ReleaseChecks suite（隔離seed、5 idle、cached／uncached perf）、§11のキット作成・前面事前確認・結果受け取り、証拠・閾値・foreground条件・採用run記録。手動／実データ確認も維持 |
| [subpc-release-checks-brief.md](subpc-release-checks-brief.md) | 公開前にサブ PC で ReleaseChecks を流すときの依頼文の雛形 (キットのコピー、前面の事前確認、ターミナル パネルからの本番、結果の戻し方) |
| [idle-health-check.md](idle-health-check.md) | ReleaseChecks suiteを正規手順とする静止／背面／動画ピン／tray読込中・完了後の条件と判定値。従来の手動scriptはfallback／診断 |
| [nightly-combination-test-plan.md](nightly-combination-test-plan.md) | **設計R3・独立設計レビューACCEPT・Q1〜Q4決定済み（2026-11-08）・S0/S1a着手**。サブPCのWindows Sandboxで、設定（pairwise）×内容×操作の組み合わせを夜間に無人で流す試験。Sandbox内の無人入力の確認記録、生成器・判定・縮小・朝の報告、Claudeの役割、利用者判断事項 |
| [nightly-s1-runbook.md](nightly-s1-runbook.md) | S1 のスクリプト構成・非対話テスト・キット作成とコピー・サブ PC の初回実行／タスク登録・結果の読み方。Sandbox と夜間タスクの実機観測は別途 |
| [ui-smoke-automation-plan.md](ui-smoke-automation-plan.md) | §1.197 の実アプリ自動検証。診断portable、複数窓PDF、静止画pointer、動画の実OSマウス入力の段階と検証範囲 |
| [interactive-release-verification.md](interactive-release-verification.md) | 実アプリ起動・操作テストはリリース前等の検証枠で、内容・所要時間を示し利用者の明示了承後に実行する運用 |
| [v3.7.0-priority-work.md](v3.7.0-priority-work.md) | §1.198 / §1.197 / §1.195 のコード照合、担当移行、設計判断、実行済み検証の台帳 |
| [next-version-development.md](next-version-development.md) | v3.7.0 後の開発台帳。延期した動画マウスシークと画像・本の余白背景色の範囲、担当、検証条件 |
| [post-v3.8.0-priority-work.md](post-v3.8.0-priority-work.md) | v3.8.0公開後の優先修正。§1.208動画音声モード、§1.209サイドカー取り込み、類似索引改善、CIの担当・不変条件・検収判断 |
| [post-v3.10.0-development.md](post-v3.10.0-development.md) | v3.10.0後の修正・sort・コレクション開発順と、不在中の隔離検証 |
| [folder-tree-sort-plan.md](folder-tree-sort-plan.md) | §2.25 ツリー専用の並び順と、展開・現在位置を保持するworker再列挙の設計。§2.24の一覧サイズ順に先行 |
| [folder-tree-children-indicator-plan.md](folder-tree-children-indicator-plan.md) | §1.941 左ツリーで子フォルダの有無を見分ける。描画範囲の閉じた行だけを早期終了で確認し、矢印を node の列挙から導く。親の列挙の採用で確かめ直す鮮度・展開優先・同時数・資格照合と設計レビュー r1〜r5 |
| [folder-tree-refresh-plan.md](folder-tree-refresh-plan.md) | §1.686 外部変更とツリー再照合。§9.5の一覧受理通知＋再参加を採用し、展開枝監視は見送り。typed node所有・完全membership・表示中断/復帰・scroll保持と§10の検証記録 |
| [collection-spec-proposal.md](collection-spec-proposal.md) | §1.118 名前付きコレクションの初期仕様案と、その後の利用者判断の記録。現在の操作仕様はマニュアル、実装状態は実装計画 §23 を参照 |
| [collection-implementation-plan.md](collection-implementation-plan.md) | コレクションの保存・管理UI・一覧・再生・Remoteを触るとき。actorと各画面の所有境界、出荷前修正の実装・検収台帳 |
| [collection-missing-bulk-remove-851-plan.md](collection-missing-bulk-remove-851-plan.md) | §1.851 見つからない登録の一括解除。対象判定・全登録の件数・メニューと右クリック・確認・origin context の受付検査 |
| [collection-return-investigation.md](collection-return-investigation.md) | 2026-10-30 X投稿の「本から戻ると違う場所」。v4.10.0相当のheadless試験で帰り先・選択を保ったスクロールずれを再現。>>661との関係と20件の証跡 |
| [folder-history-location-plan.md](folder-history-location-plan.md) | **Stage B 実装・自動 gate 完了**。§1.280 / §1.281 / §1.282 の Rating・Collection子の表示位置とフォルダ履歴、A/B・detached の所有境界、Rating 一覧ソート保存の設計・検証台帳。実アプリ smoke は未実行 |
| [file-type-visibility-plan.md](file-type-visibility-plan.md) | **実装済み・独立レビュー指摘修正と自動検証済み（利用者決定2026-10-08/09、実機確認待ち）**。§1.345の全体ファイル種類設定、全一覧producer・代表画像・本判定・Remoteの共通ポリシー、旧変換cache通知、本内ブックマークのcontext所有と検証記録。§1.339の履歴再入場facet退避の独立した根治設計。bf509352dの独立レビュー承認を記録 |
| [startup-restore-target-plan.md](startup-restore-target-plan.md) | §1.335「前回終了した場所」の明示一覧所有、物理／本／Drive の復元範囲、旧データの初回移行、ZIP 内階層、一覧復帰要求の受理境界と回帰検証。実機確認は未実施 |
| [collection-rereview-fixes-20260921.md](collection-rereview-fixes-20260921.md) | v4.0.0再レビューの追加修正。指摘の妥当性、直列の実装範囲、バックアップ・復旧・待機要求の設計合意と検証記録 |
| [collection-migration-journal-recovery.md](collection-migration-journal-recovery.md) | M-2/M-1 の復旧記録保護。読込失敗時の物理変更の事前停止、旧記録保持、再読込・終了と名前変更 scope の所有境界 |
| [collection-playback-plan.md](collection-playback-plan.md) | Phase 4のPC向けCtrl+上下、通常next / prev、slideshow、三媒体EOFを最新prepared順へ接続した所有設計と検収記録 |
| [collection-remote-plan.md](collection-remote-plan.md) | Phase 5の認証済みRemote一覧・閲覧、server-side latest navigation、session / route owner、path・budget・終了順の実装・検収記録 |
| [post-v3.9.0-sequential-work.md](post-v3.9.0-sequential-work.md) | v3.9.0後の直列開発。§1.115再確認から依存更新・UI改善を経て§1.220までの順序と完了管理 |
| [dependency-update-20260912.md](dependency-update-20260912.md) | PDFium 8044更新とFFmpeg現行維持の理由、ライセンス、非対話試験、確認buildの内包照合 |
| [dependency-update-20261028.md](dependency-update-20261028.md) | 依存物更新 段A/B/C。Rust・通常crate・PDFium 8125・LibRaw 0.22.3、ort rc.15 / ORT DirectML 1.24.4、tantivy 0.27.0の版・資産照合・旧索引互換・検証と保留事項 |
| [dependency-update-20261110.md](dependency-update-20261110.md) | §1.754 PDFium 8138 更新。取得手順・資産と DLL の hash、8125 との差 (ヘッダ・ライセンス同一)、上流の変更点、検証の範囲 |
| [dependency-update-20261224.md](dependency-update-20261224.md) | §1.1270 PDFium 8230 と通常 crate の更新 (v6.7)。資産の hash、Rust 標準ライブラリの表記のまとめ方、公開済みの指摘の確認、未確認の項目 |
| [msstore-startup-hang-vcrt-investigation-20260915.md](msstore-startup-hang-vcrt-investigation-20260915.md) | §1.241 VC++ ランタイムの無い Windows で起動が終わらない (Store 審査却下) の原因。onnxruntime.dll の依存、ort の失敗経路のデッドロック、Sandbox での陽性対照と修正候補 |
| [section241-ort-vcrt-startup-fix-plan.md](section241-ort-vcrt-startup-fix-plan.md) | §1.241 の修正設計と検収記録。upstream ort backport、process 共通 AI runtime owner、app-local Microsoft VC runtime、TensorRT typed failure、全 PE 配布 gate |
| [sidecar-first-visit-investigation-20260912.md](sidecar-first-visit-investigation-20260912.md) | §1.226 初訪問の旧XMPタグ読み取り待ちの調査と自動取り込み廃止。現在のタグDB・一般XMP・サイドカー復元を維持する境界 |
| [sidecar-confirmation-reuse-plan.md](sidecar-confirmation-reuse-plan.md) | Ctrl+上下・再訪時の保存設定確認を高速化する設計と計測。外部変更・同期記録・書き込み完了の確認を維持した解析結果の再利用、メモリ上限と検証記録 |
| [section115-revalidation-plan.md](section115-revalidation-plan.md) | §1.115最大化別窓の再確認。現backendの表示順、利用者の確認結果、完了判断と独立残件 |
| [next-version-mouse-seek-plan.md](next-version-mouse-seek-plan.md) | 戻る・進むボタンの二重シークと長押し差異の入力元調査、限定診断、再導入条件 |
| [next-version-background-color-plan.md](next-version-background-color-plan.md) | 画像・本の余白色と透過画像内背景を分離する設計、回転・別窓・連結の描画契約 |
| [tray-residency-cpu-spin-investigation.md](tray-residency-cpu-spin-investigation.md) | v2.10.0 のトレイ格納後 main-thread CPU spin の計装結果、producer / consumer、eframe scheduler 根本修正 |
| [virtual-folders.md](virtual-folders.md) | ZIP/PDF 関連を触るとき。**通常画像との分岐チェックリスト** |
| [epub-cover-thumbnail-794-plan.md](epub-cover-thumbnail-794-plan.md) | **§1.794 設計中**。未変換の EPUB の本のタイルに、変換 worker の `cover` モードで選んだ表紙画像を出す (変換済みは今までどおり PDF の先頭ページ)。表紙の選び方・音声ジャケットのカタログ行の流用・規模の見積もり |
| [container-type-icon-plan.md](container-type-icon-plan.md) | §1.697 一覧のフォルダ・書庫・PDF を代表画像ではなく種類アイコンで表示する設定。対象の種類と一覧、要求を省く範囲と省かない利用者、描画の状態置き換え、OFF 時は現在の一覧の NoArt を Pending へ戻す |
| [folder-representative-plan.md](folder-representative-plan.md) | §1.275/§1.276 のフォルダ自動代表。候補順、ZIP/PDF の既存 cache 再利用、catalog revision と選定 proof、pin key の互換性 |
| [folder-representative-idle-archive-plan.md](folder-representative-idle-archive-plan.md) | **§1.398 設計案・独立レビュー前・未実装**。表示周辺の ZIP/PDF idle 作成、優先・取消・context 所有、確定否定の永続化と再探索、移行・回帰・性能検証 |
| [ai-idle-release-1308-plan.md](ai-idle-release-1308-plan.md) | **§1.1308 実装済み・実機の計測は合格 (v6.7)**。AI を 5 分使わないとき、またはタスクトレイに入れたときに、AI モデルと TensorRT の worker を GPU メモリから外す仕組み。利用の時刻の持ち主、使用中の保護、Remote の結果の世代の引き継ぎ |
| [video-gpu-idle-release-1311-plan.md](video-gpu-idle-release-1311-plan.md) | **設計 / 未実装** (§1.1311)。動画を閉じて 5 分、またはトレイに入れた時に、使い回し用の面を手放して `Flush` を呼び、GPU メモリを返す |
| [favorites-idle-prepare-1268-plan.md](favorites-idle-prepare-1268-plan.md) | **§1.1268 設計・利用者の判断は決定済み・未実装**。お気に入りダイアログの 2 列化、空き時間のサムネイル・AI タグ・AI 説明文の所有者と開始/停止条件、候補の取り出し、段の分け方、利用者の決定、消すときの画面の文言 |
| [file-list-base-1268-plan.md](file-list-base-1268-plan.md) | **§1.1268 段 T・実装済み (ブランチだけ、未出荷、実機未確認)**。アイテム索引・サムネイル・AI タグ・AI 説明文が共用する、変更の監視とファイル一覧。索引からの移行、持ち主の決め方、フォルダを歩く条件、索引の載せ替え、段の比較 |
| [session-end-1448-plan.md](session-end-1448-plan.md) | **§1.1448 実装済み・テスト未実施**。Windows のサインアウト・シャットダウンを、普通の終了と同じ道につなぐ |
| [tray-autostart-1417-plan.md](tray-autostart-1417-plan.md) | **§1.1417 段 A 実装・検証待ち**。Windows の起動時に窓を見せずトレイで始める設定。最初の表示の決定、起動時の一覧を開く時点、登録の正本、試作で測る項目 |
| [tray-once-1442-plan.md](tray-once-1442-plan.md) | **§1.1442・§1.1447 実装済み、実機の確認待ち**。タスクトレイの常駐をオフ → オンにしても右クリックメニューが効くように、スレッド・メニュー・登録を 1 回だけ作る |
| [archive-page-load-scheduler-plan.md](archive-page-load-scheduler-plan.md) | **設計合意済み・未実装**。書庫の高速ページ送りが詰まる問題 (§1.174) の正本。ページ読み込みの受付・待機・実行・取消中・終了を上限つきで所有する `FsPageLoadScheduler`、ZIP 中央目次の再利用、アニメーション通知の分離 |
| [pdf-page-count-cache-plan.md](pdf-page-count-cache-plan.md) | PDF ページ数キャッシュ、worker 境界、失敗時の扱いを触るとき |
| [preset-and-adjustment.md](preset-and-adjustment.md) | 補正・プリセット・AI キャッシュを触るとき。**無効化ルールの早見表** |
| [ai-colorize-1020-plan.md](ai-colorize-1020-plan.md) / [ai-colorize-v6-plan.md](ai-colorize-v6-plan.md) | AI 着色の正本。Sana の基礎設計と、LUT・Sana・V6 色差・V6 RGB の 4 方式、モデル別サービス・受付・出力 lease・共有取得画面。A・B は独立レビュー受入済み、C は文言・文書の実装完了（コンパイル・snapshot 検証は統括待ち） |
| [spread-adjust-shortcut-959-plan.md](spread-adjust-shortcut-959-plan.md) | §1.959。見開きで補正のショートカット (U・N・T・スロット・Q など) を表示中の 2 ページに同じ変更で適用する規則。対象のページと書き先の層の決め方、トースト、Undo 1 件、パネル・リングピッカー・本のページの例外 |
| [adjustment-scope-selector-plan.md](adjustment-scope-selector-plan.md) | **設計合意済み・未実装**。補正スコープを「このページの個別設定 > その場所の標準」の 2 段へ再設計する計画。お気に入りごとの `□ お気に入り用標準設定を使う` (既定 OFF、ON/OFF の実体は `favorite_params` 行の有無)、標準（共通）/ 標準（お気に入り「xxx」）の名称、`Ctrl+Alt+数字` の書き込み先統一と `Ctrl+Alt+-` 追加、表示トリムとの語彙・見た目統一。永続データ変更なし・移行不要 |
| [view-trim-source-book-1396-plan.md](view-trim-source-book-1396-plan.md) | §1.1396 検索・コレクション等の表示トリム。元の本の鍵、App 共通の本別設定表、保存・配布と世代、★固定解除。変換済み外側 ZIP のブックマークの既存のパス問題は別項目 (§8.1)。実機確認は未実施 |
| [ai-processing-size-threshold-plan.md](ai-processing-size-threshold-plan.md) | AI 処理の入力サイズ閾値、縮小規則、テスト要件を触るとき |
| [ai-failure-notice-1201-plan.md](ai-failure-notice-1201-plan.md) | §1.1201 AI 補正の明らかな失敗の通知。厳しい出力判定・起動中に 1 回の報告生成・一覧での表示と明示コピー |
| [web-remote-plan.md](web-remote-plan.md) | **v3.0.0 で出荷**。リモート閲覧の正本。本体 / remote service / Web UI の 3 プロセス構成、IPC protocol と版管理、Tailscale + PIN の認証境界、表示所有権の cutover、閲覧できる範囲と操作できない範囲。リモートを触るときは最初にここを読む |
| [web-remote-video-streaming-plan.md](web-remote-video-streaming-plan.md) | リモートの動画 / 音声。PC 側トランスコード + HLS 配信、画質 mode、seek と再接続 |
| [web-remote-left-panel-plan.md](web-remote-left-panel-plan.md) | リモートの左パネル (場所 / 検索 / タグ / お気に入り / 本棚) の範囲と、本体一覧との差 |
| [web-remote-ai-plan.md](web-remote-ai-plan.md) | **段 3b-0〜3b-2 実装・実機確認済み。JPEG 転送 / 端末別画質 mode は実装済み・実機確認待ち**。remote AI アップスケール / デノイズの PC modal 排他、共有 canonical decoder、接続取得 / 切断 drain barrier、App 所有 singleton Runtime、stable remote key、HTTP job、Web UI、画面消灯復帰、VRAM、撤退条件 |
| [local-vlm-caption-plan.md](local-vlm-caption-plan.md) | ローカル AI 説明文の正本。V1-3 の独立レビュー済み設計は §21.7。V1-3b の worker 内包・protocol 2・source identity・分割モデル取得・GPU 判定・初回案内・設定ページの実装と検証記録は §21.8。作成ジョブ (V1-3c) の受付・進捗・中止と検証記録は §21.9。実モデルの公開、表紙 (V1-4)、検索/MCP は別段階 |
| [video-caption-1154-research.md](video-caption-1154-research.md) | 動画の説明文と、言い回しに強い検索の調査と設計案 (§1.1154、着手は未定) |
| [local-asr-transcript-plan.md](local-asr-transcript-plan.md) | ローカル文字起こし (whisper、動画・音声) の計画。worker・client・GPU・モデル取得の [区切り1](local-asr-t1-chunk1-report.md)、作成ジョブ・DB等の [区切り2](local-asr-t1-chunk2-report.md)、表示cache・動画/音楽panelの [区切り3](local-asr-t1-chunk3-report.md)。MCP・検索は後続 |
| [local-vlm-v0-procedure.md](local-vlm-v0-procedure.md) | **手順の下書き (2026-11-02、未実行)**。ローカル AI 説明文の V0。Qwen3.5-4B/9B と Gemma 4 E4B の比較、VLM・AI 補正・表示用テクスチャの VRAM を同じ物差しで計測、利用者による目隠しの品質比較、4B 固定と U1 の判断基準 |
| [mcp-integration-plan.md](mcp-integration-plan.md) | AI 連携 (MCP)。stdio の別 exe と本体の agent lane (Remote IPC とは別の pipe・版)、Remote 操作権との関係、安全性。§44 は動画・音声の埋め込み情報、画像・動画の投稿情報、横の JSON/TXT の独立許可、catalog 保存。§1.957 は実装済み・検証待ちで、記録と未実施事項は §44.17 |
| [mcp-guide-settings-plan.md](mcp-guide-settings-plan.md) | **設計 (2026-11-21)、実装は未着手**。§1.843 MCP で使い方の案内と、設定の確認・変更。マニュアルを MCP exe に同梱して引かせる tool、今開いている場所、環境設定の読み書き (環境設定の OK と同じ確定処理を通す)、お気に入りの登録と索引。許可はチェック欄 2 つ (既定オフ)。書き出し・取り込みの表にある設定は AI が読めて変えられる。第 2 段はキー割り当て、第 3 段は mIV Sound。公開文書の書き換え案を含む |
| [mcp-sound-catalog-value-audit.md](mcp-sound-catalog-value-audit.md) | §1.843 第 3 段の sound_effects 全数値鍵の保存形式・表示換算・JS/DSP 範囲の照合記録 (§21.4.1.1) |
| [ask-ai-help-plan.md](ask-ai-help-plan.md) | **実装済み (2026-11-25、ブランチ ask-ai-894、実機は未確認)**。§1.894 ヘルプメニューの「AI で調べる」。MCP 登録済みの AI アプリ (Claude Desktop・ChatGPT の Codex) を案内の文入りで開く (登録したアプリの分だけ)。登録済みのアプリが無いときだけ、Web の AI (案内の文をコピーして入口を開く) と AI 連携の始め方へのリンク。登録の検出は worker、Shell は external-open worker、固定 ID のサブメニュー |
| [local-adjust-testing.md](local-adjust-testing.md) | 部分補正レイヤーの回帰テスト、合成順、キャッシュ無効化を検証するとき |
| [search-architecture.md](search-architecture.md) | 検索 / インデクサ / タグを触るとき。**Ctrl+S/F/G/R の経路、Everythingの共通Search ownership、インデクサパイプライン + DB 責任分離** |
| [search-input-history-plan.md](search-input-history-plan.md) | §1.756 検索欄の入力履歴。4 種類各 20 件、確定・実行済み語での離脱、設定の保存・オフと全件消去、フォルダバーと共有する▼・IME-safe な固定キー、ログ・Remote・MCP の非公開境界。実装中 |
| [history-row-delete-plan.md](history-row-delete-plan.md) | §1.1074 入力欄の履歴 (フォルダバー・検索欄) を各行の × で 1 件ずつ消す。部品は消す行を返すだけで持ち主 (A/B のフォルダ履歴・検索の入力履歴) が値で消す。Shift+Delete の扱い。設計案 |
| [search-consistency-1032-1033-plan.md](search-consistency-1032-1033-plan.md) | §1.1032・§1.1033 検索の入力・確定・開閉をそろえる方針案。Ctrl+F/S/G/T/R の今の動きの比較表、開始時点 (入力ごと/止まってから/Enter) をそろえる案 A〜C、入力を消すボタン・再押下の規則、§1.1028 後の worker で作る入力候補と部分一致。利用者の判断待ち・未実装 |
| [search-from-item-plan.md](search-from-item-plan.md) | §1.690「名前で検索」。M1〜M8 が一覧1項目から既存3検索欄へ名前を入れる仕様・名前規則・受付・Enterまで待機する所有設計。付録Aは後の拡張案 |
| [name-part-1000-plan.md](name-part-1000-plan.md) | §1.1000「名前の一部を使う…」。読み取り専用の名前の全文選択・任意範囲・語ボタン、既存3検索欄への入力だけの受け渡し、コピー、既存タグダイアログで利用者が確定する単一対象の受け渡し。対象制限・モーダルと選択の所有・既定未割り当ての GridUseNamePart |
| [name-index-write-failure-plan.md](name-index-write-failure-plan.md) | §1.369 名前／コンテナ索引の書込失敗。レビュー反映・実装と検証記録。同じDBの起動中1回の通知／予約、通常UIへの配送、Full/watch/clearの共通出口、無害なno-opの維持 |
| [page-adjustment-owner-plan.md](page-adjustment-owner-plan.md) | §1.372 検索再配置中の補正Undo／draftの保存先。設計R2反映・実装／自動検証／確認用build完了。安定target、context所有draft、共有Undo受理順と最新受付済み文書、終了配送と§1.371 cursor ownerとの関係 |
| [item-kind-capability-matrix.md](item-kind-capability-matrix.md) | **★ / タグ / 削除 / コピー / 外部ツール / 検索が `GridItem` の種別ごとにどう振る舞うかの現状表**。セルは 対応 / 拒否 / コンテナへ寄せる / **無反応** の 4 値。仮想ページ (ZipImage / PdfPage) を扱う機能を足すときは先にここを見る |
| [folder-check-selection-plan.md](folder-check-selection-plan.md) | **§1.732 (実装中)**。どの一覧でもフォルダをチェック選択・Ctrl+A の対象にする設計。選べる判定の一本化 (ドライブ一覧だけ除外)、削除の確認・本へ追加・合計サイズの変更点、選択を使う各操作のフォルダの扱いの一覧 |
| [top-level-grid-view.md](top-level-grid-view.md) | 検索・★固定・サブ展開・スマートフォルダ等の最上位一覧 ownership / 復元 snapshot と、スマートフォルダ root / scoped drill の不変条件 |
| [section257-smart-folder-navigation.md](section257-smart-folder-navigation.md) | スマートフォルダからの PDF 読み込み取消と親復帰位置の不具合。お気に入り表示設定の適用先、root/物理子の所有境界と回帰検証 |
| [fullscreen-folder-sidecar-transition-investigation-20260913.md](fullscreen-folder-sidecar-transition-investigation-20260913.md) | §1.233 サイドカー復元の非同期待機と画像フォルダ移動の表示保持。v3.9.0退行のログ・所有境界・修正検証 |
| [fullscreen-navigation-consistency.md](fullscreen-navigation-consistency.md) | フルスクリーン / 検索結果 / 動画タイルをまたぐ Ctrl+↑↓・境界ヒント・前後移動の統一仕様メモ |
| [keymap-spec.md](keymap-spec.md) + [key-customization-impl-plan.md](key-customization-impl-plan.md) + [key-command-catalog-plan.md](key-command-catalog-plan.md) | キーボード操作 / ショートカット / `consume_key` / `key_pressed` / native VK 判定 / コマンドカタログ化を触るとき。新しいキー操作は keymap 対応要否を必ず確認 |
| [grid-background-double-click-plan.md](grid-background-double-click-plan.md) | §1.298 の決定仕様と実装記録。既定OFFの余白double-click、描画領域に一致するletterbox／label／badge、クリック対の単一所有、バー／dialog／touch、選択解除と一覧種類。2026-10-08追加決定を記録、未回答質問なし |
| [touch-pointer-owner-1430-plan.md](touch-pointer-owner-1430-plan.md) | §1.1430 指がポインタを所有する間のマウス位置通知の抑止、所有交代時の押下終端、native 押下の時刻と座標、変換・一覧・閲覧の回帰試験 |
| [touch-support-plan.md](touch-support-plan.md) | **仕様確定 / Phase 2 + Step 3d まで実装済み**。タブレット PC のタッチ操作対応。静止画 / 本フルスクリーンは左右タップのページ送り、中央タップの上下クロームと左右パネルハンドル、2 本指ズーム / パン、中央タップを学習するまでの初回オーバーレイヘルプを配線済み。サムネイル一覧は行スナップを維持した 1 本指スクロール、進行方向への release 確定、2 本指ピンチによる列数変更を配線済み。選択済みセルの再タップ open は利用者判断で見送り。動画 / 音楽のタッチ操作は Phase 3。3 領域タップ + 中央クローム + anchor-fraction スクロール + ピンチの設計とフェーズ別工数。タッチ / ポインタ入力を触るときに読む |

## 仕様・機能

| ドキュメント | 内容 |
| --- | --- |
| [spec.md](spec.md) | アプリ全体の仕様書 (設定項目・機能一覧) |
| [sns-animation-tool-plan.md](sns-animation-tool-plan.md) / [段 A](sns-animation-tool-stage-a-implementation.md) / [段 B](sns-animation-tool-stage-b-implementation.md) / [段 C](sns-animation-tool-stage-c-implementation.md) / [段 D](sns-animation-tool-stage-d-implementation.md) / [段 E（正本§28）](sns-animation-tool-plan.md#28-段-e-の差分2026-12-17) | §1.1094 ループアニメーションの設計と実装記録。A〜Dは統括による関連テスト/独立レビュー完了（HEAD 182a63ae7）。Eは利用者向け文書と設計文書の統合。色と光4種・粒子・8プリセットの名称/値/見た目は確認用ビルド2の利用者確認で扱い、深度は別段 |
| [loop-animation-ui-redesign-plan.md](loop-animation-ui-redesign-plan.md) | §1.1094 ループアニメーションの画面の作り直しの設計 (2 枚並び・窓・プリセットの置き換え・効果ごとの範囲)。v6.4 は正式版として公開 (2026-12-19 利用者決定、§5 の案 B の直しは維持)、作り直しは v6.4 の後 |
| [loop-animation-two-view-plan.md](loop-animation-two-view-plan.md) | §1.1094 v6.4 向けの編集の画面とプレビューの 2 枚並び、「マスクを編集」「マスクを表示」の削除と入力の持ち主の一本化 (作り直しの設計の §2.2 の切り出し) |
| [music-video-export-plan.md](music-video-export-plan.md) | **実装中**。音楽ビデオの共有シーンモデル、CPU ラスタライザ、MP4 書き出し、共有編集 UI、プロジェクト JSON と音付きプレビューの正本 |
| [music-video-handoff-20260907.md](music-video-handoff-20260907.md) | **2026-09-07 引き継ぎ監査**。コードと過去報告の照合、保存・Undo の未解決事項、検証範囲、P4 前の設計課題、Astra / Sol への担当移行 |
| [brief-musicvideo-edit-integrity.md](brief-musicvideo-edit-integrity.md) | **実装・独立レビュー完了、実機未確認**。保存要求・素材と Undo・歌詞の行編集・選択状態の所有境界、受入条件、設計判断と検証記録 |
| [settings-export-import-plan.md](settings-export-import-plan.md) | **§1.317 実装済み (レビュー前)**。環境設定の持ち運び、全458フィールドの分類 (144対象 / 314除外、音響調整タスクバー設定追加後)、形式 v1、draft → 既存 OK、単一転送 job、利用者承認と検証計画。既存 OK の §1.305 / §1.295 は今回未修正 |
| [comic-integration-plan.md](comic-integration-plan.md) | comic DB、注釈 overlay、編集・書き出しパイプラインの統合契約 |
| [conceal-feature-plan.md](conceal-feature-plan.md) | 隠蔽加工の形状、保存、合成、キャッシュ無効化の現行仕様 |
| [auto-conceal-detection-plan.md](auto-conceal-detection-plan.md) | §1.914 消しゴム・隠蔽加工・補正レイヤー共通のマスク自動検出。同梱 YuNet と BYO の Ultralytics detect / segment、App 共通の一覧 worker、要求の検出器情報の複製、図形と輪郭パッチ。段 2 の実装・未実施検証は §23、公開モデルの表とライセンス調査は §8・§17 |
| [depth-parallax-plan.md](depth-parallax-plan.md) | **設計・実装前レビュー待ち** (ブランチ `depth-parallax`)。「3D 写真」モード: 表示中テクスチャから深度を推定し視差シェーダで描く、パネル・マウス追従・GIF / APNG / MP4 書き出し、モデルの追加ダウンロード |
| [depth-parallax-research.md](depth-parallax-research.md) | 3D 写真の調査とスパイク結果。既存製品の手法、モデルのライセンス、描画方式、所要時間・VRAM・fp16 化の計測 |
| [model-bundle-slim-1051-plan.md](model-bundle-slim-1051-plan.md) | **§1.1051 v6.3 実装の REVISE 指摘を修正、Rust 再検証・再レビュー待ち**。[実装と runner 引き継ぎ](model-bundle-slim-1051-implementation.md)。提供された LICENSE 原文を固定照合し、7資産を手元で生成・照合済み (未公開)。高画質モードでだけ使うモデル 4 つ (x4plus・Anime 6B・NMKD-Siax・DeJPG) を同梱から外し、高画質を選んだときに追加モデルとして取得する。配布物ごとの減る量 (実測・計算)、高画質モードの 1 か所で未導入を扱う設計、前の版の手元のモデルをその場で使う設計、オフラインの PC へ追加取得のもの全部 (10 種) を移す手順 (§7.6) |
| [mangajanai-925-plan.md](mangajanai-925-plan.md) | **§1.925 調査・設計 (2026-11-28、R5: 配布方式を利用者が決定)、実装は未着手**。漫画向け MangaJaNai (CC BY-NC 4.0、V1 の公開時は CC BY-NC-SA 4.0) を AI アップスケールに追加する。ほかの追加モデルと同じく mIV の GitHub Releases に無変更のファイルを置き、ライセンスは来歴を併記する。非営利条件・変更の表示の整理、Release の資産と公開作業、実ファイルで確かめる点、「倍率は手動・元の高さで自動」の選び方、DirectML だけの初版、未導入時・リモート・キー操作の扱い |
| [panorama-360-view-plan.md](panorama-360-view-plan.md) | **コード実装済み・実素材／実機性能の手動確認は記録上未確認**。360° パノラマ表示、GPano crop、mipmap、settle refinement、fullscreen 合成の現行仕様と設計経緯 |
| [fullscreen-left-panel-lock-plan.md](fullscreen-left-panel-lock-plan.md) | **設計案 (§1.1148、未実装)**。全画面の左の欄 (画像補正・ジャンプ・ブックマーク) の固定。右の欄の固定 (上の文書の §6.6) を左へ広げる |
| [fullscreen-side-panel-mode-plan.md](fullscreen-side-panel-mode-plan.md) | **実装済み・手動実機確認は記録上未確認**。静止画・動画・音楽で共通のサイドパネル表示モード仕様 |
| [fullscreen-locked-chrome-suppression-plan.md](fullscreen-locked-chrome-suppression-plan.md) | §1.344 の決定仕様と実装記録。F11 の正確な表示先から導く実効ロック、native 動画・F12・描画/予約/hit の共通契約。2026-10-08に利用者判断・構造合意済み |
| [fullscreen-specified-scale-plan.md](fullscreen-specified-scale-plan.md) | §1.342 の決定仕様と実装記録（2026-10-10の利用者改訂まで反映）。初期幅・高さ80％、表示領域％ / logical point相当のpx、AI前原寸の共通最大倍率（既定5倍）・OFF値保持・PDF需要の収束、連結の中央pair基準、favorite保存 / 共通値転送 |
| [rename-stale-destination-plan.md](rename-stale-destination-plan.md) | **実装済み (v6.6.0)**。§1.1227 名前の変更で、変更先に残っていた別のファイルの★・タグ・編集と入れ替わる件。残った行を別の名前へよけてから移し、`mimageviewer.dat` の行も付け替える |
| [rename-stale-folder-plan.md](rename-stale-folder-plan.md) | **実装済み・検証待ち (v6.9)**。§1.1246 (1) フォルダと本の名前の変更で、行き先の名前に残っていた前の記録と入れ替わる件。§1.1227 の「よけてから移す」をフォルダへ広げる |
| [collection-rename-merge-plan.md](collection-rename-merge-plan.md) | **§1.1228、実装済み (実機では未確認)**。名前の変更で、付け替え先と同じ参照がコレクションに残っているとき、1 つにまとめる。重なりで全体を断らず、起動のたびに失敗を繰り返さない |
| [converted-archive-rename-keys-plan.md](converted-archive-rename-keys-plan.md) | §1.886 RAR・7z など変換して開く書庫を mIV の中で改名・移動したとき、変換キャッシュ ZIP のパスをキーにした行 (読書位置・ページの編集など) も同じ transaction で移す。改名の worker が配下を FS から列挙して journal に記録、移行 job がストアごとに `cache(old)` → `cache(new)` を移す |
| [edit-content-identity-plan.md](edit-content-identity-plan.md) | **Phase 1 実装済み・実機確認済み (A1〜A6)**。OS 側でファイルを移動・コピーしたときに、内容ハッシュで編集内容 (補正 / 消しゴム / モザイク / 注釈 / トリミング / ★ / タグ) を再結合して復元する機能。size → 先頭 64KB → 全体の 3 段照合、`rename_key_migration::STORES` 駆動の batch copy、変換アーカイブの 4 面キー、モーダル確認ウィンドウ |
| [next-release-backlog.md](next-release-backlog.md) | **次リリース検討バックログ**。いま着手できる未対応の P2/P3、ユーザー要望、依存ライブラリ更新、リリース手順の未解決点だけを恒久管理。完了した項目はこのファイルから削除する |
| [book-resume-meter-plan.md](book-resume-meter-plan.md) | 本・動画・音声のサムネイルの前回位置。記録時のHUD位置/総数と既存再生位置/長さ、常に左→右、writer移行・全行map、下端帯、Remoteも検証済み読み順で記録、通常削除競合の合意済み割り切り |
| [backlog-on-hold.md](backlog-on-hold.md) | **保留・着手待ちバックログ**。判断待ち / 再現・確認待ち / 見送り。動かせるようになったら節ごと上へ戻す |
| [release-verification-records.md](release-verification-records.md) | **リリース前確認の記録**。版ごとに実際に取った perf smoke / idle health / bench / 依存確認の測定値。次に何かが遅くなったときの比較対象。手順の正本は CLAUDE.md と release-operations.md |
| [detached-viewer-implementation-plan.md](detached-viewer-implementation-plan.md) | 画像・動画別ウィンドウの設計・実装履歴。冒頭 §§1〜2 は初期 v1 案、§3.0 は現行モード、§11 以降は CUT 前 pin 案を含む履歴 |
| [detached-viewer-lifecycle-redesign-proposal.md](detached-viewer-lifecycle-redesign-proposal.md) | **historical diagnosis + 現況表**。BA-1〜BA-7 の初期診断と、解消 / 部分解消 / 未解消の現在地。進捗の正本は `detached-rework-plan.md` §9 |
| [detached-viewer-keepalive-design.md](detached-viewer-keepalive-design.md) | keep-alive の不変条件、target 設計、K0〜K3 の現況。K0 完了、K1 未完、K2/K3 部分完了で、single render entry は未実装 |
| [detached-viewer-smoke-checklist.md](detached-viewer-smoke-checklist.md) | K0 詳細 smoke の補助チェックリスト。現行 registry ログ (`registered host` / `hwnd_adopted_*`) に対応。リリース全体は ship checklist を正とする |
| [detached-rework-plan.md](detached-rework-plan.md) | **detached viewport リワーク正本**。§9 が唯一の現況表。R2b は部分完了、R3 は実質完了、R4 は未完 |
| [detached-book-page-overview-plan.md](detached-book-page-overview-plan.md) | **§1.340 R5双方合意、PDF／EPUB接続と最終修正は独立ACCEPT、自動検証補完済み**。既定Oの通常fullscreen／メイン内／detachedページ一覧、通常ページ移動・Grid同期、active／passive所有、bounded demandと取消。§1.377の既存owner-scoped APIへ接続。full 1回の環境／fixture／回帰修正と補完実数、確認buildは§20。構成白紙adapterは§1.242未統合、実機受入は未完了。先行履歴は§17／§19 |
| [detached-rework-ship-checklist.md](detached-rework-ship-checklist.md) | 現行リワーク出荷前 smoke matrix (F/W/V/P/R 系)。独立静止画窓の Ctrl 物理フォルダ移動と configurable 右クリックを含む |
| [details-view-and-filter-plan.md](details-view-and-filter-plan.md) | **Ph1〜Ph4 + Ph5 画像/動画/作成日時遅延列まで実装済み**。ファイル選択画面の詳細表示モード (サムネ無しで名前/サイズ/日付＋★/タグ/編集フラグを行表示) ＋ Excel オートフィルタ風スマートフィルタの設計。現状は列セクションの詳細切替、右クリック列表示メニュー、`details_order` による列ヘッダ 3 トグルソート、種類/拡張子/場所/★/タグ/日付/サイズ/状態の共通 `FacetFilter`、遅延列 worker / 進捗表示、作成日時列、画像解像度列、長さ/動画解像度/コーデック列まで実装済み (長さ・コーデックは音声も対応)。場所は元ファイル/元コンテナの親フォルダで、製本フォルダは `本棚 > 本名` 表記。場所条件は移動で解除される非永続の一時条件。EXIF/PDF/アーカイブ系の追加遅延列は後続 |
| [page-count-facet-1036-plan.md](page-count-facet-1036-plan.md) | §1.1036 ページ数の絞り込み。6 区分と範囲指定、長さと共有の全件取得・証明、判定設定と PDF 資格情報の鮮度、設定の一回補完。実装記録は §15、コンパイル・試験・計測・PNG は設計担当の runner で検証待ち |
| [file-organize-destinations-plan.md](file-organize-destinations-plan.md) | **実装済み (レビュー前)**。固定整理先の登録、Shell によるコピー・移動と実機確認 |
| [shell-file-operations-context-menu-plan.md](shell-file-operations-context-menu-plan.md) | **一部実装済み**。Windows Shell の `IFileOperation` とネイティブ右クリックメニューへ寄せるファイル整理機能の実装計画。A/B クイックフォルダ、実/仮想項目の native 右クリックメニュー、rename、delete-to-recycle は実装済み。copy/move/drop の `IFileOperation` 化は後続 |
| [context-menu-unification-plan.md](context-menu-unification-plan.md) | **Phase A/B 実装済み**。実項目・仮想項目で共通の native 右クリックメニュー、mIV 項目の単一定義、混在選択の拒否、Windows 項目の遅延サブメニューと併記設定の正本 |
| [key-customization-impl-plan.md](key-customization-impl-plan.md) | **実装済みメモ**。簡易版 (旧テキスト ini / GUI なし / 競合は警告のみ) の手順書と実装判断。現在の正本は `Settings.keymap` で、旧 `keymap.ini` は初回起動時に settings.db へ移行して `keymap.ini.imported*.bak` へ退避する。`src/keymap.rs` の型・`keymap.ini.default` 生成・旧 ini 仕様 (`Action.1` 形式)・exact match ヘルパー・native 動画転送対応・エッジケース規則・`KeyAction` インベントリ (付録 A)・キー変換ホワイトリスト (付録 B) |
| [keymap-manual-test-checklist.md](keymap-manual-test-checklist.md) | Win32 key edge queue / 日本語キーボード固有キー / テンキー分離 / native 動画経路を触ったときの手動検証チェックリスト。`MIV_KEY_DEBUG=1` のログ・オーバーレイ確認手順もここに集約 |
| [key-command-catalog-plan.md](key-command-catalog-plan.md) | **Phase 6 menu layout editor まで実装済み / ClaudeCode レビュー済み。native 動画 overlay ヘルプ重なり補正もレビュー済み。v2.2.0 重要変更点 entry 追加済み / ClaudeCode レビュー済み。旧 `keymap.ini` → `Settings.keymap` 一回移行済み。設定メニュー「操作カスタマイズ」独立ダイアログ移設 + 統合割り当て編集ダイアログ改善、場所系 / ページジャンプ KeyAction 追加済み、Enter / Backspace / Home / End / PageUp / PageDown の閲覧ナビ KeyAction 化スライス実装中**。簡易 keymap の次段階として、デフォルト未割り当て操作もコマンド設定から割り当て可能にする計画。Phase 1〜4 で既定未割り当て、競合 warning、グリッド F7-F10、フルスクリーン縦方向 resolver を段階実装。Phase 5 でツール / メニュー / hover / native 動画 overlay / ★ tooltip の shortcut 表記を keymap 追従に変更。Phase 7 では active scope から実 shortcut label を取り出す基盤と、各文脈のコンテキストヘルプ、`HelpShowContextShortcuts` によるヘルプキー自体の keymap 化まで実装済み。Phase 6 では `MenuCommandId` / `MenuCommandSpec` / `TopMenuId` の基盤、全 top menu の固定ラベル leaf 項目 catalog 化、parent 別 catalog iterator、enum ⇄ `ALL` drift テスト、stable name 文字列ベースの `MenuLayoutSettings` と resolver、`Settings.menu_layout` 永続化、固定 leaf 項目 / 空 top menu の表示 ON/OFF、top menu order とメニュー内 command order の描画接続、環境設定「表示 → メニュー構成」での固定 leaf 項目の表示 / 非表示と順序編集まで実装済み。動的ブロックは既存アンカーに残す。Esc / 修飾なし矢印は予約警告 |
| [ring-keyaction-parity.md](ring-keyaction-parity.md) | RingActionId と KeyAction の対応棚卸し。リング / パッド / ジェスチャ側だけに操作を足してキーボード側の KeyAction 化を忘れないための恒久チェック表。`src/keymap.rs` の parity テストと合わせて更新する |
| [operation-customize-share-plan.md](operation-customize-share-plan.md) | **実装済み** (バックログ §4.6 の正本)。操作カスタマイズ (keymap / ring_shortcuts / menu_layout の 3 点セット) を `.mivkeys.json` にエクスポート / インポート (置換のみ) して共有し、標準 / 現在 / 前世代との差分を表表示し、`settings.db` 世代 (bak1..bak10) から操作カスタマイズだけを再起動なしでライブ取り込みする機能。既存「設定の復元」ダイアログをタブ化 (`設定の復元` / `操作カスタマイズ`) して集約。スキーマ非変更 (世代を読むだけ + ファイル入出力 + 純関数差分) |
| [file-drag-drop-design.md](file-drag-drop-design.md) | グリッドから外部へのファイル D&D コピー。§12 は §1.288 の非同期転送 (Shell 委譲ラッパー / STA / 寿命 / 終了時の仕様)、設計レビュー条件と検証記録。§1.464 の ROOT 受け取り・内部転送は folder-tree-dnd-plan と照合し、§5〜6・§11 の送受信境界を読む |
| [subfolder-expansion-view-plan.md](subfolder-expansion-view-plan.md) | **実装済み (2026-07-20 更新)**。現在フォルダ以下の画像/動画、ZIP/PDF 本体、設定上の画像フォルダ本を snapshot 一覧化する `サブ展開` ビュー。全体/フォルダ単位ソート、10万件以上の続行確認、キャンセル可能な非同期表示準備、既存の詳細表示/★/タグ/場所 facet との連携を記載。ZIP/PDF/変換アーカイブ内部は対象外 |
| [ring-shortcut-plan.md](ring-shortcut-plan.md) | マウス右ドラッグ (リング / ジェスチャ) / ゲームパッド X リングショートカット + パッド専用ピッカーパネルの設計。右ドラッグ mode は 4 文脈ごとに `未使用` / `リングショートカット` / `マウスジェスチャ` を保存し、設定メニュー「操作カスタマイズ」から右ドラッグ mode / リング / マウスジェスチャ / マウス進む・戻る / ゲームパッド X+方向リングを編集する。ゲームパッド固定ボタン単体は既定動作固定。マウスジェスチャ追加は実際の右ドラッグ軌跡を記録する |
| [auto-thumb-aspect-plan.md](auto-thumb-aspect-plan.md) | サムネイル比率の自動選択 (`thumb_aspect_auto`) の設計と実装計画。`log(ratio)` の中央値 → 最近接バケット方式 + 6 段ゲート (min_samples / 連勝継続 / cooldown / 切替上限 / 入力 idle / log 距離マージン)。実装済み (2026-05、`src/auto_aspect.rs`) |
| [reading-history-plan.md](reading-history-plan.md) | 最近読んだフォルダ / ZIP / PDF を「閲覧履歴」として専用ビューに集める機能の実装メモ。記録対象は `Image` / `ZipImage` / `PdfPage` をフルスクリーンで開いた時、動画は除外。Ctrl+S コンテナ検索は対象、Ctrl+G アイテム検索とタグビューは対象外。変換アーカイブはキャッシュ ZIP ではなく元 RAR/7z/LZH を保存する。MVP 実装済み (2026-06、`src/reading_history_db.rs`) |
| [star-lock-snapshot-design.md](star-lock-snapshot-design.md) | **実装済み**。★固定一覧の snapshot、復元、最上位一覧 ownership の設計 |
| [local-adjustment-layer-v1.1.0-plan.md](local-adjustment-layer-v1.1.0-plan.md) | **実装済み**。全体補正と部分補正レイヤー、生成マスク、合成順、保存・無効化境界の設計 |
| [local-adjust-filter-candidates.md](local-adjust-filter-candidates.md) | 補正レイヤーへ追加していくフィルタ候補リスト。イラスト用途を主眼に、効果選択 UI 方針、優先度、実装難易度、詳細設計を整理 |
| [annotation-shapes-plan.md](annotation-shapes-plan.md) | **Stage 1〜4 実装済み (v1 完了、2026-07-13)**。テキスト注釈ツールへの注釈図形追加: 赤枠 (長方形/角丸/楕円)・注釈矢印 (Arrow フィールド加法拡張)・蛍光マーカー/下線 (**乗算、z 順セグメント合成・1 オブジェクト 1 モード・マーカーは枠線なし**)・番号バッジ (自動採番)・カーソルスタンプ (オリジナル SVG)。市場調査 (14 ツール) 付き。互換方針 = enum バリアント追加禁止・`#[serde(default)]` フィールド加法のみ。クリック設置で統一・新規 KeyAction なし |
| [annotation-align-distribute-plan.md](annotation-align-distribute-plan.md) | **v2.5.0 実装済み (2026-07-17)**。テキスト注釈の Ctrl/Shift 複数選択、矩形選択、グループ移動、6 方向整列、中心間隔／端の隙間による縦横均等配置、端・中央・等間隔スマートガイド。canonical source pixel 座標と既存 comic undo/save を維持 |
| [vertical-text-opentype-plan.md](vertical-text-opentype-plan.md) | 縦書き OpenType、約物、縦中横、レイアウトの現行設計 |
| [editing-add-on-download-spec.md](editing-add-on-download-spec.md) | **実装済み**。編集用追加パックのダウンロード、検証、保存先、manifest、ライセンス表示、TensorRT pack との分離方針を定める仕様 |
| [portable-build-plan.md](portable-build-plan.md) | **実装済み (v1.1.0+)**。loose-deps ポータブル版、`portable` feature、data-dir 分離、パッケージングと CI guard の設計・保守方針 |
| [comic-lab-validation-checklist.md](comic-lab-validation-checklist.md) | `tools/comic_lab` / `crates/comic-core` の実機検証チェックリスト。縦書き約物、IME、フォント、しっぽ、装飾、メッセージウィンドウ、本体統合時の P0 を整理 |
| [comic-lab-sample-text.md](comic-lab-sample-text.md) | comic ラボの縦書き・約物・IME・装飾を再現確認する標準サンプル文 |
| [music-lab-validation-checklist.md](music-lab-validation-checklist.md) | `tools/music_lab` / `crates/music-core` の実機検証チェックリスト。長尺ロード、自動再生、timeline 部分描画、spectrum analyzer、音切れ計測、本体統合時の置き換え境界を整理 |
| [compile-book-plan.md](compile-book-plan.md) | **v1.7.0 初期実装済み / 操作感調整前**。「製本」機能 = 複数の本/フォルダからページだけを集めて任意順に並べた束を作る。NeeView の参照型プレイリストと違いコピー型スナップショット (元削除に強い)。確定事項: 束=番号付き画像だけの純フォルダ (マーカー/サイドカー無し)・ページ順はゼロ埋め4桁連番ファイル名が正本 (Explorer/zip で順序自明)、1冊上限9999ページ、編集中はメモリ順序・専用モード退出時に遅延リネームフラッシュ (1000ページ最悪0.6秒実測)、置き場所は全ビルド `Pictures\mimageviewer\books` 既定・設定可 (portable も Pictures、capture既定は不変)、本の識別=場所ベース (ルート直下フォルダ)、**本フォルダは索引対象外+お気に入り登録対象外+ソート番号順固定** (大量リネーム時の索引チャーン回避、中はCtrl+F/ツールバーでin-memory絞り込み)、**本ページは焼き込み済み画像を正本にしつつ mIV 内部DBのタグ/★/補正/消しゴム/補正レイヤー/隠蔽/注釈/切り取りは後段で許可** (外部サイドカー無し、グローバル/お気に入り補正は継承しない、回転は抑制)、**並べ替えは専用モード** (小サムネ+ホバー拡大、shell ドラッグアウト回避)。複製は無加工コピー最優先 (グリッド追加では無補正なら通常画像/ZIP 内画像を再エンコードしない。PDF/動画/焼き込みのみエンコード)。追加トリガはグリッド(カーソル/選択)・画像・動画フレーム・クリップボード画像を追加先の本へ。既存 export/capture/コピー/グリッド流用。**追補 (2026-06-19, §11, 設計のみ): クイック追加=本のピン留め (`show_shortcut` 流用)・重複 skip+トースト（未実装の旧案。現行は再追加） / 登録済みバッジ (`book_membership_db`, パスベース provenance) / ツールバー本棚の折りたたみ・プルダウン表示。** |
| [book-page-origin-plan.md](book-page-origin-plan.md) | **記録は実装済み (独立レビュー前)、移動は未実装 (§1.1345)**。本へ追加したページの元の場所を mIV のデータ側へ記録し、本の一覧から元のファイルや ZIP・PDF の中のページへ移動する。入口ごとに何を記録するか、本の並べ替え・移動・削除での扱い、コレクションの「元の場所へ移動」との揃え方 |
| [book-delete-recycle-1446-plan.md](book-delete-recycle-1446-plan.md) | §1.1446「製本の管理」の本の削除を、一覧の削除と同じ経路でごみ箱へ入れる。改名の段を外した理由、確認の文、失敗の扱い |
| [book-video-pages-1200-plan.md](book-video-pages-1200-plan.md) | **段階 1 実装済み (実機未確認)、段階 3 はこれから**。§1.1200 本棚の本に動画も置けるようにする。動画を画像と同じ番号付きのページにする案、「ページ = 画像」を前提にした所の一覧、前の版との互換、段階の分け方 |
| [toolbar-customization-plan.md](toolbar-customization-plan.md) | **実装済み (v2.0.0)**。ツールバーのセクション統一モデル + カスタマイズ refactor。全セクション (お気に入り/タグ/本棚/列/比率/ソート…) を 1 コンポーネントに揃え、**項目 左クリック=副作用なし (開く/ビュー) / 右クリック=副作用あり (追加/付与)**、表示形式 (展開/折りたたみ/プルダウン) を一般化、セクションの表示ON/OFF・順序 (ドラッグ並べ替え)・設定を**右クリック/⚙ に集約**して環境設定のツールバーページを撤去。順序はデータ駆動 (`ToolbarSectionId` の永続 Vec、`details_column_order` と同型)。詳細ヘッダー右クリックの idiom 流用。**①②整理機能より先行**。一度に完成形を目指す |
| [version-highlights-plan.md](version-highlights-plan.md) | 更新後の「重要な変更点」をオフラインの埋め込みデータから累積表示する仕組み。§1.232では `whats_new_acknowledged_version` から未読を選び、利用者が閉じたときだけ保存する。起動時に欠落項目を移行・保存。3モードのビューア表示中は、初回設定・マウス移行案内・ネットワーク通知とともに描画とモーダル判定を保留する。ヘルプ再表示は現行版以下の最新 entry。選択純関数・状態遷移・実DB・snapshot・`--whatsnew-from` で検証。無効化設定なし |
| [listing-shuffle-sort-plan.md](listing-shuffle-sort-plan.md) | 一覧の並べ替えの「シャッフル」(ランダム順)。種の持ち方、順位の計算、順が変わる・変わらない場面、対象の一覧 |
| [viewer-drop-open-plan.md](viewer-drop-open-plan.md) | 閲覧中の画面へファイルを落として開く。受け付けない時、受け口の登録、開けるかを先に調べる理由、動画の窓 |
| [filename-stack-plan.md](filename-stack-plan.md) | **実装済み (v2.0.0)**。ファイル名 prefix (末尾の区切り文字の前、既定 `_`) でフォルダ内画像を仮想スタックに畳む表示モード。pixiv/danbooru の「1 投稿=複数ファイル」を 1 サムネにまとめる。全グループを仮想スタック化 (単独=1 ページ) し、Ctrl+↑↓=スタック間 / ↑↓=スタック内のフルスクリーン二段ナビ。`ZipDir`/`SearchContainer` 仮想アイテム・Ctrl+G ドリル・`materialize` 見開きリセット・`start_loading_items` を流用、非破壊。②製本のピン本へスタック単位コピーと連携 |
| [filename-stack-scripting-plan.md](filename-stack-scripting-plan.md) | **実装済み (2026-06-21)**。スタックの分類ルールをユーザー定義 Rhai スクリプトで書ける拡張。契約 = メンバー列→同長キー配列の純関数 `group(files)` (**画像のみ**を渡す。各要素は `name/stem/ext/mtime/size`。動画は常に単独なので渡さず `is_video` も非公開)。`regex_is_match`/`regex_capture`/`regex_replace`/`argsort_int` を公開、操作上限つきサンドボックス。既定は内蔵カスケード (mXD/末尾連番/先頭連番/連写、all-match + 汎用は distinct≥2)。`<data_dir>/stack_rules.rhai` で上書き可、失敗時は組み込み既定へフォールバック。設定 `stack_script_enabled`、UI = 環境設定「フォルダ・ファイル」、ヘルプ = manual/stack.html |
| [rating-list-view-plan.md](rating-list-view-plan.md) | **Phase 1 実装済み (2026-06-23)、戻る導線追加済み (2026-07-05)**。場所▼ と ファイル メニューに ★1〜★5 を足し、選んだ★の付いたアイテム/コンテナを場所横断でフラット一覧する仮想ビュー。閲覧履歴/タグビューを雛形に `items_are_rating_view` を追加。**時刻ソートのため `rating.db` に `rated_at_ms` + `source_path` + `kind` + 仮想アイテム復元メタを後方互換追加** (リリース済み DB)。★設定時刻ソートはビュー固有 (表示中だけソートに追加、グローバル SortOrder は不変)。キー→GridItem 復元は新規行は kind/meta 直読み・旧行は parse+stat 推定。結果から開いたコンテナは `rating_view_nav_stack` でレーティング一覧へ戻る |
| [color-search-plan.md](color-search-plan.md) | **Phase 1/2 + Phase 3 実装済み (2026-06-23 起案 → Codex/ClaudeCode レビュー → オンデマンド方式へ転換)**。Eagle 風のカラー検索 (画像色で絞り込み)。**永続化しない**: 画像色フィルタを使う瞬間に現在の表示の画像アイテムを Ctrl+F 風にスキャン (在メモリ・進捗+キャンセル) してパレット抽出。画素入手は通常画像が cache_map(WebP)→必要時デコード後に縮小/サンプリング、ZIP/PDF 親代表だけが cache_map(WebP)→catalog(WebP、pin を含む代表キーの個別読取)→必要時生成 (JPEG は DCT で縮小 decode 可、PNG/WebP/WIC はフル decode になり得る) のフォールバック。抽出は量子化+知覚マージ+再割当で 8 色、照合は CIELAB ΔE76 + ratio_floor。色/許容変更は必要時に自動で一時スキャンを開始し、スキャン後は在メモリ再フィルタのみ。スキーマ/マイグレーション/設定追加なし。今回リリースは通常フォルダ / ZIP / PDF 表示限定で、Ctrl+G/タグ/お気に入り検索など集約ビュー開放は後続。メタデータパネルのスウォッチ表示、クリック起動、perf 計装、大量時確認 UI、Eagle 風ピッカー (SV/Hue、プリセット、HEX/RGB/HSL)、マニュアル/製品ページ更新まで実装済み。画面スポイトは実機で UI 応答と入力透過のリスクが大きかったため削除済み |
| [nested-zip-tree-plan.md](nested-zip-tree-plan.md) | **実装済み**。`ZipTree` / `ZipDir` によるネスト ZIP のツリーナビ、階層 materialize、サムネイルとナビゲーションの設計契約 |
| [rar-direct-read-plan.md](rar-direct-read-plan.md) | **実装済み (実 RAR の最終 smoke 対象)**。非ソリッド RAR/CBR の直読みと、ソリッド・入れ子・他形式を ZIP cache 変換へ委譲する routing 仕様 |
| [external-tool-launch-plan.md](external-tool-launch-plan.md) | **P0/P1/P2a/P2b/P2c/P3 実装済み (2026-09-01、P3 は実機確認待ち)、P4 以降は未実装**。backlog §1.117 の正本。導線は登録した全ツールを平坦に出す右クリックと、既定キーなしの Grid 専用固定スロット / ピッカーの 2 つ。ツールバーとメニューバーの直接起動は一度実装後に撤去した。フォルダー背景・コンテナー項目から現在のフォルダー / 本 1 件を渡す入口を持ち、複数対象は既定 `Each`、ツール別の確認 5 件 / 上限 10 件で扱う。変換アーカイブは元パスを使い、1 コンテナーに定まらない集約ビュー背景と仮想ページは拒否する。外部ツール起動を引数テンプレート / 作業フォルダー / 複数選択 / **ZIP・PDF 内ページの一時実体化** / **動画の現在フレーム**まで広げる設計で、**仮想パスをそのまま渡す方針は採らない**。一時ファイルは NeeView 同型のプロセス単位ディレクトリ + 終了時削除 + 起動時の孤児回収 |
| [external-tool-file-list-plan.md](external-tool-file-list-plan.md) | §1.329 の決定済み仕様。起動ごとの UTF-8 BOM なし / CRLF リスト、実体化 worker と一時成果物の所有、index を保持したフレーム分割準備、取消・限界・検証 |
| [single-export-thumbnail-plan.md](single-export-thumbnail-plan.md) | §1.888 1 枚の書き出しの EXIF IFD1 除去、PNG Raw profile の共通処理、残る縮小画像の警告。export-888 で実装済み・master 未統合・実機未確認。設計・実装の独立レビュー ACCEPT。44dcac70f は共有 runner の lib (`save_with_metadata::` / `export_batch::tests::` / `ui_dialogs::export_batch::tests::` / `export_dialog::`) 139 件と `export_integration` 23 件が成功 |
| [batch-export-plan.md](batch-export-plan.md) | **§1.362 段 A〜C のコード・回帰テスト追加、段 C のコンパイル・自動検証未実行**。グリッド選択の一括エクスポート (Ctrl+E) の出力選択・文字/画像の透かし・ロゴ確認と上書き保護、保存形式のプリセット。プリセットは設定一式の値を保存・呼び出し・削除し、設定の持ち運びから除外する |
| [image-combine-plan.md](image-combine-plan.md) | §1.904 画像の結合。配置・ラベル・描画、専用worker・ダイアログ・一覧入口・設定とプリセット・保存通知。stage Cはcombine.dbへの構成保存・索引・やり直し・置き換え |
| [flipbook-995-plan.md](flipbook-995-plan.md) | §1.995 パラパラ再生。選択した 2〜1000 枚の画像・ZIP 内画像・PDF ページ・スタックメンバーを全コマ準備して再生する。時刻による位置計算、止めた画像の保持、GPU 予算・worker・固定入力・アプリ全体のモーダル。§22 は MP4 / GIF 書き出し。§23 は AI 拡大の切り替え、既存の準備での作り直し・コマ除外後の位置・活動 lease・AI 書き出し・予想の残り時間 |
| [sns-split-export-plan.md](sns-split-export-plan.md) | **P1〜P6 実装済み (2026-09-01)**。1 枚の絵を X / Instagram のカルーセル投稿用に 2〜20 枚へ切り分けて書き出す。`CropSettings` / `export_crop.db` には保存しない**一度きりのモード**として分離し、グループ矩形の操作だけを既存の `CropRect` と共有する。比率固定リサイズは反対辺 / 反対角を固定する共通挙動。**X の隙間を実測** (PC ブラウザ 1.588% / iOS アプリ 1.869% / モバイル Web 2.652%、隙間の絶対値は環境ごとに違う) し、枠幅比 **1.7% 固定**を採用。投稿先は X (3:4 / 1.7%) と Instagram (4:5 / 0%) の 2 択のみ。書き出しはパネルボタンから `ExportEntry` に crop を足し、既存の 1 スナップショット→N ファイル経路へ載せる。2x2 グリッドと縦並びは非対象 |
| [clipboard-edited-copy-plan.md](clipboard-edited-copy-plan.md) | **§1.261 実装済み・レビュー前 (2026-10-28)**。右クリック「編集を反映した画像をコピー」。Ctrl+E と同じ source + 編集 snapshot の worker 合成を、焼き込み段の設定 (`bake_stage_clipboard`) まで通して CF_DIB へ置く。既存の「画像をクリップボードにコピー」は残す。job は 1 本、mIV 世代と OS のクリップボード世代で後のコピーを上書きしない |

## 設計メモ (特定領域の詳細)

| ドキュメント | 内容 |
| --- | --- |
| [fullscreen-in-page-scroll-plan.md](fullscreen-in-page-scroll-plan.md) | §1.474 ページ内スクロールと N 字 / Z 字移動の基礎設計・実装記録。描画済み表示単位の照合、入力所有、clamp と循環防止 |
| [fullscreen-scroll-page-turn-plan.md](fullscreen-scroll-page-turn-plan.md) | §1.823〜§1.826 の拡張設計。滑らかな移動、端からのスクロール＋ページ送りと型付き着地、ホイールのズーム、N 字 / Z 字の移動量設定 |
| [fullscreen-n-scroll-wrap-step-plan.md](fullscreen-n-scroll-wrap-step-plan.md) | §1.850 N 字 / Z 字で列 / 段を替える量を読み進める量と別に決める設定の設計。5ch >>857 の切り分け (座標列の単体テスト) |
| [fullscreen-double-click-close-plan.md](fullscreen-double-click-close-plan.md) | §1.471 閲覧中の左クリックを「クリックでページを送る (既定)」と「クリックでは送らず、ダブルクリックで閉じる」から選ぶ設計。閉じる候補の 1 ビットと離し単位の数え方、ResetTransform との優先、タッチ・動画・編集・360 は対象外、閉じる経路は右クリック短押しと共有 |
| [page-turn-slide-plan.md](page-turn-slide-plan.md) | §1.772 ページめくりの演出に「スライド」を加える設計。演出の状態は増やさず projection の recipe だけを分ける、移動量と初期可視、HUD の 3 択とキーの扱い。所有の正本は [page-turn-animation-plan.md](page-turn-animation-plan.md) |
| [fullscreen-drag-pan-bound-plan.md](fullscreen-drag-pan-bound-plan.md) | §1.834 閲覧中のキャンバスのドラッグ移動を画像の端までに制限する設定。既定OFF、描画済み表示単位・白紙の相方・可視性と物理ピクセルの丸め、適用する面と入力の契約 |
| [catalog-design.md](catalog-design.md) | サムネイルキャッシュ DB の設計 |
| [book-thumb-cover-only-plan.md](book-thumb-cover-only-plan.md) | §1.452 本の中のページは寸法だけ記録し表紙だけ保存する設定、`page_dims` 表、書き戻しの stamp 条件 |
| [dct-scale-plan.md](dct-scale-plan.md) | TurboJPEG の DCT スケールデコードによるサムネ生成高速化。倍率選択と、圧縮入力サイズによるフォールバック条件 |
| [scroll-visibility-priority-plan.md](scroll-visibility-priority-plan.md) | スクロール停止後に可視サムネのジョブを優先レーンへ昇格させる仕組みと perf 計装 |
| [prefetch-suppression-during-scroll-plan.md](prefetch-suppression-during-scroll-plan.md) | スクロール中 / 可視待ち中に prefetch を enqueue しない判定と、永久 stall を防ぐ backstop |
| [duplicate-detection-plan.md](duplicate-detection-plan.md) | 表示中の画像と同じ絵の別バージョンを見つけ、その保存場所へ移動する機能の設計・実測・実装記録。`similar.db` には PDQ-256 を保存する。単体画像検索は線形走査、本照会の厳密 MIH と同一 TX 化は後続のレビュー修正記録を参照する。白ページ等は品質値で判定不能として区別し、画像の削除や残す版の判断は行わない |
| [similar-image-search-research.md](similar-image-search-research.md) | 上の前段の調査メモ。類似画像検索 / 重複検出。他ツール (hydrus / digiKam / XnView MP / Eagle / Komga / Immich) の機能と用途、perceptual hash と埋め込みのアルゴリズム比較、100 万件規模の実測 (索引不要という結論)、mIV へ載せる場合の保存先・スコープ・UI 案 |
| [dpi-multimonitor-issue.md](dpi-multimonitor-issue.md) | マルチモニター DPI 問題の調査記録 |
| [pdf-issues.md](pdf-issues.md) | PDF サポートの既知問題 |
| [pdf-render-epoch-ownership-plan.md](pdf-render-epoch-ownership-plan.md) | PDF render失効・優先昇格のviewer-context所有。非Clone writer、immutable ticket、非同期prune、registry移譲、同path/pageの兄弟回帰（未リリース） |
| [pdf-pool-context-epoch-plan.md](pdf-pool-context-epoch-plan.md) | 旧global整数context epoch導入時の履歴。現行契約はviewer-context所有計画 |
| [pdf-pool-harvest-on-cancel-plan.md](pdf-pool-harvest-on-cancel-plan.md) | cancel 時に in-flight の PDF レンダ結果を回収してキャッシュ保存する `CancelWaitPolicy` |
| [screenshot-howto.md](screenshot-howto.md) | 製品ページ用スクリーンショット手順 |
| [e2e-smoke-test.md](e2e-smoke-test.md) | E2E スモークテストのチェックリスト |
| [release-operations.md](release-operations.md) | **リリース運用メモ**。[release-checklist.md](release-checklist.md)「リリース手順チェックリスト」の補助。過去リリースで踏んだ落とし穴・判断基準・復旧手順 (stale core cache / 署名セッション切れ / タグ再打ち直し / FFmpeg LGPL ソース同一性 / ポータブル AV 誤検知 / 通常設定を使わない隔離 UI 検証 / 配布チャネル別の注意) を集約。別セッション / Codex への引き継ぎ用 |
| [store-certification-notes.md](store-certification-notes.md) | **Microsoft Store の「認定の注意事項」の文**。版番号を書かない形で、申請のたびにそのまま貼る。 |
| [development-build-and-test.md](development-build-and-test.md) | 開発中の `cargo check` / 絞り込みテスト / 軽量 core ビルドと、リリース前の全体テストゲートの使い分け |
| [test-video-generation.md](test-video-generation.md) | `testimage/movie/test_*fps_*p_sync.mp4` (FFmpeg testsrc2 + sine ビープ) の再生成手順 |
| [ui-snapshot-policy.md](ui-snapshot-policy.md) | egui_kittest によるスナップショットテストの運用方針 |
| [ui-review-checklist.md](ui-review-checklist.md) | UI を変えたブランチのレビューで、画像を初見で読ませる手順と、切り替え・効く範囲・重ね表示のチェックリスト |
| [ui-rules.md](ui-rules.md) | **2026-12-31 決定 (§1.1456)**。マウスの操作 (開くと付けるの分け方)・ダイアログの形 (大きさ・動かす・暗さ・Esc と Enter・ボタン)・共通の部品の決まりと、真似る手本の一覧。新しい画面を作る時・作り直す時・レビューの時に読む |
| [ui-rules-inventory.md](ui-rules-inventory.md) | ui-rules.md の付録。2026-12-31 時点の窓 175 か所・マウスの動き・共通の部品の洗い出し (コードの読み) |
| [ui-rules-proposal-1456.md](ui-rules-proposal-1456.md) | §1.1456 の利用者への質問と答え、CLAUDE.md・指示書・レビューへの入れ方、機械で見張るもの、定期の見回りの案 |
| [dialog-stability-test-plan.md](dialog-stability-test-plan.md) | §1.1249 ダイアログが勝手に伸びる・動くのをまとめて拾う共通の検査。決まり、ケースの書き方、安全の決まり、例外と既知の不具合の扱い |
| [dialog-stability-fix-1277.md](dialog-stability-fix-1277.md) | §1.1277 中央の窓の配置、部品と操作行の固定、初回サイズと倍率変更時の復元の設計 |
| [ui-snapshot-gpu-investigation.md](ui-snapshot-gpu-investigation.md) | §1.175 の GPU test executable AV / 停滞調査。WGL 初期化で捕捉した AV、CDB 採取ハーネス、共有 GPU fixture の未確定な修正候補 |
| [startup-dialog-small-screen.md](startup-dialog-small-screen.md) | §1.241の小画面初回設定対策。起動時通知/復元経路の監査と1093×614 / 1366×728の描画回帰 |
| [downscale-moire-lod-plan.md](downscale-moire-lod-plan.md) | 静止画縮小時のモアレ原因と、vendored `egui-wgpu` による opt-in GPU mipmap、旧手動縮小フィルタの互換撤去方針 |
| [reset-view-1391.md](reset-view-1391.md) | §1.1391 画像・動画で共通の表示リセット操作の設計 |
| [keymap-spec.md](keymap-spec.md) | キー / マウス操作仕様。フルスクリーン横断の詳細は [fullscreen-navigation-consistency.md](fullscreen-navigation-consistency.md) も参照 |
| [search-test-plan.md](search-test-plan.md) | 検索・notify-rs 監視・キー操作の自動テスト整備計画 |
| [search-container-item-redesign.md](search-container-item-redesign.md) | 検索を「コンテナ検索 (Ctrl+S) / アイテム検索 (Ctrl+G)」モデルへ整理する再設計案。Ctrl+G 一覧/集約ビュー・動画索引除外・mtime 追加・Ctrl+F の構造アイテム絞り込み |
| [global-search-progress-and-prompt-provenance-plan.md](global-search-progress-and-prompt-provenance-plan.md) | **§1.252 / §1.253 とも実装・自動検証・独立レビュー済み**。Ctrl+G の走査件数表示・デバウンス起床の再武装・検索中の描画間引き (§1.252) と、ComfyUI のワイルドカードテンプレートを索引しない typed provenance + INDEX_VERSION 10 の durable 再構築 (§1.253)。perf ログと索引実測 (58 GB / 79 万件) の出どころ付き |
| [tag-catalog-redesign-plan.md](tag-catalog-redesign-plan.md) | `tags.db`、タグ facet、メタデータ転送を含む現行タグ機能の正本 |
| [auto-tagging-946-plan.md](auto-tagging-946-plan.md) | §1.946 AI による自動タグ付けの正本 (モデルの比較・日本語の語彙・`tags.db` の自動の印、AT1a〜AT1d の実装・レビュー記録)。フォルダ対象・進捗の後続仕様は §1.978 |
| [auto-tag-listing-refresh-1038-plan.md](auto-tag-listing-refresh-1038-plan.md) | §1.1038 一覧の AI タグの読み直し。読み込み中の受信口の保持と後続 1 回への集約、色の適用済み状態の保持、採用費用の計測。実装記録と未実行の検証は §8 |
| [auto-tag-folder-978-plan.md](auto-tag-folder-978-plan.md) | §1.978 実装済み。設計・実装とも独立レビュー ACCEPT、本体 lib 全件成功、実機確認は未実施。AI タグ付け・AI 説明文の共有集計・確認、本は表紙だけ・普通のフォルダは再帰、子の実キーへの削除範囲展開、進捗窓の再表示・閉じる・実測の残り時間。§10 が runner 引継ぎ。§1.978a と §1.979 は別作業 |
| [auto-tag-wait-979-plan.md](auto-tag-wait-979-plan.md) | §1.979 実装済み。AI タグ付け・AI 説明文で、App がキューの持ち主のまま最大 32 件を先に worker へ送る窓 (1 件ごとに UI のフレームを待たない)。worker の 1 件ごとの処理と待ちの計測 (通常ログの timing の行)。設計・実装とも独立レビュー ACCEPT、サブ PC の計測は直す前 §2.4・直した後 §2.5 (作る件の待ち ほぼ 0、流し直し 約 25〜40 倍速) |
| [sidecar-metadata-ingest.md](sidecar-metadata-ingest.md) | サイドカー経由のメタデータ取り込み。**`tags.db` 移行前の記述が残っており内容更新待ち**。現行のタグ正本は上の tag-catalog-redesign-plan.md |
| [video-architecture.md](video-architecture.md) | 動画サブシステムの恒久正本。D3D11VA + native presenter、channel/pacing、current module responsibility、ownership 負債を記載。行数 snapshot は監査記録へ分離 |
| [music-click-1211-plan.md](music-click-1211-plan.md) | §1.1211 音楽画面 (音声ファイル・動画→音声モード) の鍵盤・スペクトラム・余白のクリックを再生 / 一時停止にする。クリックの意味の決め方と、バー・パネル・ポップアップの押下の所有 |
| [media-window-reuse-1407-plan.md](media-window-reuse-1407-plan.md) | **設計、未実装**。§1.1407 「動画・音声は別ウィンドウで再生」が ON の時、一覧から別の動画・音楽を開いても窓を作り直さず、中身だけ差し替える |
| [video-click-play-pause-1147-plan.md](video-click-play-pause-1147-plan.md) | 動画の画面のクリックで再生 / 一時停止する設定 (§1.1147)。窓の中の動画で前面に出すクリックが再生・停止になる件 (前面の判定がプロセス単位) の検討と、別の項目に分けた理由 |
| [activate-click-1149-plan.md](activate-click-1149-plan.md) | 窓の中の動画を前面に出すクリックで再生・停止まで切り替わる件 (§1.1149)。前面の判定を窓単位にし、捨てた前面化クリックを事実として App へ渡して ParkedLive の復帰を App が答える |
| [video-secondary-monitor-flicker-investigation.md](video-secondary-monitor-flicker-investigation.md) | 5ch >>557〜567のサブモニター点滅調査。回答済み条件、表示面サイズと配置、非表示Win32 probeで確認したHUD前面化の自己通知、次版向け限定修正・診断の対策案と受け入れ条件 |
| [video-zoom-pan-plan.md](video-zoom-pan-plan.md) | **実装済み・Windows 実機確認待ち**。通常動画を V で拡大・パンするモード。純粋な source 矩形、入力所有、native presenter の表示領域 surface と各 resample shader の契約 |
| [brief-seek-thumbnail-measurement.md](brief-seek-thumbnail-measurement.md) | シークバーのプレビュー待ち時間の実測。4K AV1 での seek / decode / scale 内訳と、「シーク時のズレ許容 (秒)」の既定値・効果を決めた根拠 |
| [video-upscale-shader-plan.md](video-upscale-shader-plan.md) | **設計確定 / 未実装**。動画の拡大縮小を DWM/DComp から mIV のシェーダへ移す設計。表示解像度サーフェス、Phase A (Lanczos3/NIS/ニアレスト+縮小) と Phase B (Anime4K)、変種の一般化、実測によるモデル選択、切替で固まらせない不変条件 |
| [rtx-vsr-1401-plan.md](rtx-vsr-1401-plan.md) | **設計 / 未実装** (§1.1401)。動画の拡大方法に「RTX VSR（NVIDIA）」を足す設計。presenter の中で BGRA のまま VideoProcessor に渡す形、使う条件を 1 か所で決めて外れたら「標準」に落とす形、試験で確かめた前提 |
| [playback-speed-design.md](playback-speed-design.md) | 動画倍速再生機能の仕様。Signalsmith Stretch、音声 PTS/PDC/queue 秒数、native-only 速度 HUD、検証計画 |
| [ffmpeg-lgpl-source-distribution.md](ffmpeg-lgpl-source-distribution.md) | FFmpeg LGPLv3-or-later build の配布時チェックリスト、対応ソース、同梱外部ライブラリの確認メモ |
| [licensing-tensorrt.md](licensing-tensorrt.md) | TensorRT 対応のライセンス、再配布境界、確認事項 |
| [tensorrt-worker-design.md](tensorrt-worker-design.md) | TensorRT worker / IPC / fallback の現行設計 |
| [tensorrt-worker-lifecycle-plan.md](tensorrt-worker-lifecycle-plan.md) | **§1.243 実装・自動 gate・独立 completion review・unsigned release build完了、隔離 TensorRT 実機再検証待ち**。決定的起動失敗、全 AI producer、retry、pool identity、backend / pack / exit を単一 typed lifecycle owner へ統合 |
| [tensorrt-pack-distribution.md](tensorrt-pack-distribution.md) | TensorRT pack の作成・検証・配布 runbook |
| [tensorrt-pack-release-notes.md](tensorrt-pack-release-notes.md) | TensorRT pack 配布時のリリース本文の正本 |
| [ai-first-request-950-plan.md](ai-first-request-950-plan.md) | **§1.950 R4**。初回 TRT 待機・本体 DirectML の GPU 選択は実装済みで設計担当が関連 lib 362 件と実 GPU テストの成功を報告。ORT 警告のログと白黒漫画モデルの要求 lease・通常 2 個の LRU を追加実装、今回分のコンパイル・テスト・ログ量とメモリ実測は未実施。v5.10.1 用に v5.10.0 タグから分岐 |
| [upscale-model-registry-plan.md](upscale-model-registry-plan.md) | **§1.1073 設計 (2026-12-13)、段1実装・自動テスト確認待ち**。AI アップスケールのモデルの登録表 (同梱・取得・持ち込み)、条件・スクリプトで選ぶ「選択の型」の枠、持ち込み ONNX の対応条件と検査、キャッシュの鍵・Remote・MCP・TensorRT への波及、段階と規模 |
| [upscale-speed-926-plan.md](upscale-speed-926-plan.md) | **§1.926 段 0 (縮小版) + 段 1 を実装。段 1 のビルド・テスト・計測は未確認**。AI アップスケールの時間の内訳、perf の区間と符号付き残差、request の raw buffer と blender、AI 用 CPU pool、CPU 完全一致テスト、同一機械での速度比較の条件。段 2〜4・作者への問い合わせは行わない |
| [upscale-speed-926-bench.md](upscale-speed-926-bench.md) | §1.926 の隔離計測キット作成、サブ PC / サブ PC2 への受け渡し、使い捨て data dir による A/B/A/B、JSON・ログ・出力ハッシュの比較手順 |
| [ffmpeg-lgpl-current-report.txt](ffmpeg-lgpl-current-report.txt) | 現在の同梱 FFmpeg DLL から抽出した版、ライセンス、configure flags、GPL 混入検査の監査記録。依存更新時に `collect-ffmpeg-lgpl-info.ps1` で再生成する |
| [video-engine-redesign.md](video-engine-redesign.md) | エンジンの現行仕様 + 初期設計案 / 採否履歴。現行は `Arc<Mutex<EngineActor>>` + UI tick drain。未採用の `TransportController` / 専用 actor thread は将来候補として隔離 |
| [audio-normalize-scan-bench.md](audio-normalize-scan-bench.md) | 音量ノーマライズ初回スキャン待ち時間の実測用 CLI (`normalize_scan_bench`) と、HDD 上の動画で逐次 / 並列スキャンを比較するときの読み方 |
| [effetune-integration-plan.md](effetune-integration-plan.md) | 音響調整 (EffeTune Mixwright) の独立DSP段・GUI・状態保存・Remote共有と配布契約。§10は全bundle同梱・署名・CRT配置とportable非同梱、§17はタスクバー表示設定・native caption・通常矩形配送。§17.10は実機確認後の専用音符icon、ボタン入力の寿命、OFFでも通常captionを維持するShell登録と検証台帳。§17.11は最小化中のplugin allocation禁止とprotocol v7互換性判定、§17.12は利用者決定の表示・前面化専用ボタンと前面判定/Hide経路の撤去 |
| [effetune-fork-plan.md](effetune-fork-plan.md) | 音響調整の派生版 (Mixwright を mIV 用の別名でビルドして配る) の計画。名前とクレジット、クラス ID、保存先を mIV のデータフォルダへ移す方法と出荷済みデータの移行、ポータブル版での有効化、派生版のソースとビルド・配布の検査、ProcessContext に曲の位置を入れる修正、マニュアルの作り直し、作者への連絡 |
| [sound-latency-limit-plan.md](sound-latency-limit-plan.md) | 音響調整とユーザー VST の遅れの合計が 2 秒の上限を超えたとき、停止せずに素通しにして構成と窓を残す設計 (§1.1310)。reset の扱い、Remote、知らせの文、テスト |
| [vst3-auto-bypass-host-plan.md](vst3-auto-bypass-host-plan.md) | 遅れの上限で自動オフにしたユーザー VST3 を VST3 host にも伝える設計 (§1.1316)。送るのは画面のスレッドだけ、入口の一覧、テスト |
| [miv-sound-build.md](miv-sound-build.md) | mIV Sound の候補ビルド・確認・明示承認の手順、候補 ID と構成・登録テストに結び付く ctest 記録、Cargo の候補指定、配布原本・バックアップ、F2b との境界 |
| [effetune-lyrics-trial-plan.md](effetune-lyrics-trial-plan.md) | 音響調整の Visualizer 歌詞 (Lyrics) をホストから渡す試作。同期方式の比較 (再生時計の通知 / ProcessContext)、mIV と Mixwright 試作ブランチの変更、確認手順。作者への相談前の検証用で配布しない |
| [music-integration-plan.md](music-integration-plan.md) | **主要 Inc 実装完了**。`VideoPlayer` 再利用による音声再生、音楽ビュー、ブックマーク、VST3、動画→音声モードの統合契約と継続保守事項 |
| [vst3-integration.md](vst3-integration.md) | VST3 統合 — 1 chain = 1 C++ bridge、音声 IPC 1 roundtrip、bridge 内 per-slot STA editor、Rust chain/GUI/persistence/audio hot-path ownership と現行負債 |
| [settings-sqlite-migration.md](settings-sqlite-migration.md) | 設定永続化を `settings.json` から `settings.db` (SQLite) に移行する spec。transient NotFound による設定消失事故の構造的解消、将来版の未知設定値を `Incompatible` として無変更・save 抑止にする downgrade 保護、VST3 BLOB の dirty-skip による I/O 浪費解消。4 ラウンドの Codex review 反映済み |
| [settings-recovery-234-231-plan.md](settings-recovery-234-231-plan.md) | §1.234 / §1.231 設定復元・完全リセット時の接続所有と終了処理、バックアップの来歴・互換版の分離、隔離検証の設計と記録 |

## 進行中のレビュー

- [duplicate-detection-feedback-20260909.md](duplicate-detection-feedback-20260909.md) — v3.7.0 dupe 実機追補。固定パネルの遅延表示、帯セル比較、類似専用履歴、音声途切れの診断。
- [duplicate-detection-merge-v370-20260909.md](duplicate-detection-merge-v370-20260909.md) — v3.7.0 master の統合、未コミット変更保持、独立レビュー、全体 gate、portable 更新と手動確認待ち。
- [duplicate-detection-handoff-review-20260907.md](duplicate-detection-handoff-review-20260907.md) — `duplicate-detection` の引き継ぎ監査。実装状況、独立レビュー指摘、検証証跡、Astra/Sol体制への移行と統合条件。
- [duplicate-detection-review-fixes-20260907.md](duplicate-detection-review-fixes-20260907.md) — R1〜R9の修正計画。所有境界、実装前検証、独立レビュー、既存データを保持するportable検証。
- [duplicate-detection-book-query-review-fixes.md](duplicate-detection-book-query-review-fixes.md) — 本照会R1/R5/R6の実装・採用検証。viewer別の要求、同一read transaction、厳密MIH、再列挙による対応付けと疎な表示結果は接続済み。実本oracle・途中取消・通常/大規模負荷・UI補助測定を検証済み。最終全体gateとportable更新も完了し、利用者実機確認待ち。
- [review-v4.0.0/README.md](review-v4.0.0/README.md) — v4.0.0 (コレクション) 出荷前レビューの最終報告。Fable 統括 + Opus 5 領域監査 (UI 整合性 / UI スレッド / 状態所有 / Remote / 文書)。利用者報告のソート不整合の根本原因と修正設計、横断テーマ T1〜T7、競合比較、修正順序、実機確認シナリオ。
- [review-v2.8.1/README.md](review-v2.8.1/README.md) — v2.8.1 前の全体点検。領域別の
  docs↔コード整合監査の結果 (不一致 / リファクタ候補 / バグ) と、文書ごとの信頼度。
  **文書を現行仕様として読む前に、ここで該当文書の信頼度を確認すること。**

## 完了した作業の記録

完了した計画、brief、findings、レビュー、過去リリースの記録は
[archive/README.md](archive/README.md) から領域別に辿れます。現行仕様の正本としては扱わず、
設計判断や検収経緯を調べるときに参照してください。

---

## ドキュメント更新ルール

コード修正時は以下も同時に更新する (CLAUDE.md の指示に従う):

- 機能追加・変更・削除 → `spec.md` と `htdocs/mimageviewer/` を更新
- 設計レベルの変更 (キャッシュ構造・ワーカー構成・新しい永続ストレージなど)
  → 該当する設計ドキュメント (上記の「設計ドキュメント」セクション) を更新

**設計を変えたのに設計ドキュメントを放置しない**。このドキュメントが腐ると、
将来の自分 (または AI) が同じ罠を踏む。
