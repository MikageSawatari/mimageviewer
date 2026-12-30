# 検索アーキテクチャ

mimageviewer の検索システム (Ctrl+S / Ctrl+F / Ctrl+G / Ctrl+R + タグ機能) の全体像。
修正作業の前に必ず読むこと。実装詳細・個別の仕様選択の掘り下げは
[archive/search-metadata/search-expansion-design.md](archive/search-metadata/search-expansion-design.md) と
[archive/search-metadata/tag-feature.md](archive/search-metadata/tag-feature.md) を参照。

---

## 1. 全体像

### 1.1 4 つの検索モード

既存の検索は「コンテナを探す」「アイテムを探す」「今いる場所を絞る」の 3 軸に整理し、
Everythingは別の名前索引から同じSearch surfaceへ結果を供給する。既存検索の設計の意図と全体方針は
[search-container-item-redesign.md](search-container-item-redesign.md) が正典。

| ショートカット | 呼称 | 用途 | スコープ | 実装経路 |
| --- | --- | --- | --- | --- |
| **Ctrl+S** | コンテナ検索 | フォルダ / ZIP / PDF を名前で横断検索 | お気に入り配下 (再帰) | コンテナ索引 `search_index.db` (SQLite LIKE) |
| **Ctrl+F** | 現在地フィルタ | 現グリッドの表示中アイテムを名前 / メタ情報で絞り込み | 現在グリッド (非再帰・索引なし) | worker 上の on-demand 判定 |
| **Ctrl+G** | アイテム検索 | 画像 / PDF / EPUB / 動画 / 音声と、説明文がある書庫・フォルダの本を名前 / メタ情報で横断検索 | お気に入り配下 (再帰) | アイテム索引 (Tantivy bigram) 候補絞り込み + STORED 原文 post-filter の streaming |
| **Ctrl+R** | Everything ファイル名検索 | Everything の構文で実フォルダと対応する実ファイルを探す | Everything の索引範囲（お気に入り外も含む） | worker-only の直接 QUERY2 IPC → 完成dataset → 共通Search prepare/adopt |

- **動画はコンテナ索引 (Ctrl+S) の対象外** — 動画はアイテムなので Ctrl+G で扱う。
- **音声はコンテナ索引 (Ctrl+S) の対象外** — 音声はアイテムなので Ctrl+G でファイル名と保存済み文字起こしを扱う。
- **ZIP は原則として Ctrl+S で扱う**。保存済みの AI 説明文がある書庫・フォルダの本は
  Ctrl+G のアイテム索引にも載せる (U17、§4.6)。ZIP 内画像のメタ検索はどのモードでも行わない。
- **製本ルート (`Settings.book_root` / 既定 `Pictures\mimageviewer\books`) は
  Ctrl+S/Ctrl+G の自動索引対象外** — 本ページはコピー済みスナップショットで、並べ替え時に
  大量リネームが発生するため二重索引と watcher チャーンを避ける。初期スキャンでは既存の
  残留行を削除候補に落とし、watcher 差分では本棚配下の投入をスキップする。
- **Ctrl+F は索引を使わない** — 現グリッドの表示中アイテム (構造アイテム含む) を
  その場で判定する。構造アイテム (Folder / ZIP / PDF) もファイル名で一貫して
  絞り込む (§5.2)。

4 つの有効セッションは排他とする。ツールバーへ固定した入力欄は独立に表示できる。Ctrl+G/R は同じ検索ownerのsource切替。
従来経路の回帰ガードは
`src/app.rs::phase_c_key_tests`。

### 1.2 クエリ構文 (Ctrl+S / Ctrl+F / Ctrl+G 共通)

[src/search_query.rs](../src/search_query.rs) が担当:

- 空白区切りでトークン化 (AND 結合が既定)
- `"..."` でフレーズ (括られた内部はそのまま連続マッチ)
- `-word` で NOT (除外)
- `□OR` トグルで include トークンを OR 結合に切替 (NOT は常に AND)
- 正規化は [src/search_norm.rs](../src/search_norm.rs) の
  `normalize_for_match` (= `to_lowercase`)。**ingest 側・クエリ側・post-filter 側で
  必ずこの 1 関数を通す**。片方だけ NFKC を入れると偽ヒット / 検索漏れが出る。

最小クエリ長 (Ctrl+G 専用。Ctrl+F / Ctrl+S には適用しない、§1.229):

- 通常の include 語が 1 文字なら、他に長い語があっても拒否する (2026-10-19 利用者決定)。
  bigram 照会の構築前に判定し、post-filter だけの 1 文字検索は行わない。
- CJK を 1 文字でも含む語は 2 文字以上、その他 (英数字・記号等) は 3 文字以上なら
  単独で候補を絞れる長さとする。長さは語ごとに空白を除いて数える。
- 非 CJK 2 文字語は、**AND で上記の長さを満たす include 語が 1 つ以上あるときだけ**許可する。
  `EOS R5` は両語の部分一致で、順序・隣接・同一ソースを要求しない。`r5` 単独や `sd ai` は拒否。
  OR は各語の従来の検査を維持し、`EOS R5` を拒否する (短い語で候補が広がるため)。
- `global_search::QueryTermLength` で索引照会不可 / 長い語との併用が必要 / 十分な長さを区別し、
  `RejectReason::TooShort` に拒否した語をすべて保持してメッセージへ出す。
  除外語は検査対象外。タグ候補への橋渡しの `#a` 等の免除と、フレーズの連続一致は維持する。
- NOT-only (正トークン 0) は **Ctrl+G では拒否** (全件 scan になるため)。Ctrl+F は
  対象件数が小さいので許可。

2 文字語も既存の `build_bigram_and_query` にそのまま渡し、1 個の bigram を top-level Must の
子照会へ入れる。全語を既存 post-filter でも再確認するため、候補を広げずに絞り込める。
検査は純粋な語分類だけで完結し、非同期状態・待機や専用の照会経路を追加しない。

Ctrl+R はこのparser、正規化、最小文字数、OR toggle、FTS post-filterを通さず、
非空queryをそのままEverythingへ明示送信する。自動`ext:`追記も行わない。
folder/非対応形式を含むraw先頭10,000件の後で、対応形式・表示種類・EPUB/変換書庫設定を適用する。

#### 1.2.1 Everything の共通Search所有（§1.374、未リリース）

`GlobalSearchState` はdraft側の `SearchSource`、未採用要求の `SearchProducer`、表示中の
`SearchAccepted` を分ける。Metadata/Everythingのproducerは一つのpending欄で排他にし、
完成行を `SearchProjection` として既存の `SearchPageEditPrepare` へ渡す。
`SubmittedEverything` のquery/run、main context、items generation、送信時policyを照合し、
旧完了や別contextの結果を採用しない。draftを編集/別sourceへ切り替えても、未実行の条件が
採用済み一覧の出所を上書きしない。取得中は取消可能なmain modalで組合せを制限する。

`everything_results` は対応候補だけをworkerでstatし、正規化した実path、mtime/size、sort metadataと
raw/除外/読取不能/重複/上限の件数をimmutable `EverythingDataset` に保持する。
Folder は拡張子によらず採用し、通常 scan と同じ mtime／size unknown の sort metadata を持つ。作業用・内部フォルダ、root、unsafe path、未対応形式、非表示種類は除外し、stat失敗をゼロstampに置き換えない。
同名collapseやsidecar探索で検索hitを別のファイルへ置換しない。通常sort/★/tag/編集準備は
共通workerで行い、UIは完成したitems/metasと副作用を一つのadoption closureでinstallする。
Everythingの動画pin WebPもprepare workerのreadonly DBで取得し、完成Arcマップを
動画thumbnail workerへ渡す。Folderの動画pin（cascadeを含む）は同じprepare workerの既存helperで、
検索自身の `__search_results__` catalog/cache mapへfull-path keyでseedする（§1.741）。
検索poolがあれば `SearchThumbnailOwner::Current`、poolなし/別一覧なら置換元identity付き
`Prepare` とし、workerが新しい検索catalogをopen/load_allしてからそのownerへcommitする。
再投影ごとにresourcesを渡し、ReadyではCurrentのidentityまたはPrepareの置換元identityを照合する。
交換済みなら既存prepare再試行で取り直し、元一覧や兄弟contextのcatalog/cacheへseedしない。
再試行時のresources再捕捉はMetadata/Everything共通で、cache clearによるadmission変更も同じ経路を通る。
採用時の`lookup_webps_many`やBLOB再取得は行わない。
pin変更stampが古ければ同じprepareで再準備する。Ctrl+Gの既存同期bulk lookupは確認済みだが、
EverythingのP2修正とは別件として残す（[対応範囲](everything-search-plan.md#16-p2-動画pinのworker準備2026-10-12)）。

採用済みEverythingの位置は `EverythingPosition::Root` / `PhysicalChild`。
§1.682 の一覧順移動では、Root の結果一覧から開いた時点の列を accepted run 付き scope で凍結する。
現在位置は `PhysicalChild.logical_source` の完全一致と現在の論理の場所の所属確認で求め、祖先の結果行から推定しない。
一覧順要求にだけ `EverythingChildAdmission::ListOrderRow { dataset_run, row }` を載せ、current origin・accepted run・
採用 path と row の physical key・dataset membership が一致する成功採用で logical_source/return_anchor を替え、route は保持する。
通常の `Descend` は従来どおり。Folder 行の採用後に中の書庫を開く場合も、その書庫 open は Descend とする。
列は 1 つで通常フォルダとは scope で分離し、再検索は新しい結果の採用で旧列が使えなくなる。
再送信・取消・失敗・source 切替だけでは accepted の旧列を維持する。比較は `physical_path_spelling` の key (I/O なし)。
実フォルダ・画像フォルダ本・ZIP/PDF/EPUB/変換書庫の main 物理表示が受理された境界だけでlogical source/return anchor/routeを保持し、
取消や失敗で未採用のchildへ進めない。結果へ戻ると保持datasetを共通prepareで再投影し、IPCを再送しない。
Parent（BS／grid 親／gamepad Back）は ZIP 内部を一段、それ以外は effective_folder が logical_source の厳密な物理子孫なら通常の物理親へ移動し、起点なら Root へ戻す。Results ボタンは階層を飛ばして Root へ戻す。
結果の採用では既存thumbnail lifecycleで `__search_results__` poolへ切り替え、元一覧のpoolを借りない。
pool catalog型/channel/queue/cancelは同じcontextで置換し、同じ検索のstreaming/再検索/sortでは維持する。
ピンなし画像/ZIP/PDF・EPUB表紙だけ要求単位で通常親catalogを使い、folder/pin/内部page等は検索Fixedを使う。
旧合成DB行はメモリから従来どおり読み、schema/hash変更やコピー/移行は行わない。
独立viewer openはmainをRootに残し、F12 fork/park/promoteではmain検索ownerを複製しない。
保存先・互換性の詳細は [§1.741設計](search-thumb-parent-catalog-plan.md) を参照。
PDF先行改修は `4510346f5`（master統合 `c1e66f589`）のcontext-owned render epochを前提とする。

Remote query endpoint/result共有、新しい永続設定/索引/検索履歴は追加しない。
取得/本からの帰路はRemote sessionの非Clone local-modal leaseでacquireと排他にする。
これは受付所有権だけの変更で、Remoteの公開phase・IPC protocol・Collection enumは変更しない。
query/result一覧はmIVの永続データ・診断ログへ残さず、通常open/tag/★/cacheの保存は既存契約を維持する。
自動gate、最新実装の独立レビュー、確認build、利用者の実Everything確認は未完了。
受入証拠は[Everything計画 §14](everything-search-plan.md#14-実装記録2026-10-12)へ集約する。

### 1.3 タグ機能との関係

タグビューの入力は `search_input_quiet::SearchInputQuietReservation` で300 msの入力停止を待ち、
IME変換中は保留して確定・取消後に待ち直す (§1.1032)。編集時に旧 `tag_view_pending` を取り消し受信口を捨てる。
`last_executed` は従来の実行identityとして保持し、`TagViewExecutionStatus` で採用済み・実行中・退役を区別する。
退役した語への打ち戻しも検索し、一覧と件数は次の採用まで残す。Enter・一覧▼・種類変更などの確定は予約を消費し、自動更新は保持する (§1.8)。
閲覧中の編集は予約も退役もしない。Ctrl+S・Ctrl+G も下の §1.8 と同じ規則を使う。
実装の設計と記録は [入力方針 §12](search-consistency-1032-1033-plan.md) に記す。
S/G/T の入力待ちの poll は描画内では行わず、共通の `poll_search_input_quiet_after_actions` で
その pass の編集・確定・Esc・一覧移動・ダイアログの処理後に各検索を 1 回調べる。
後続の条件変更や手動更新が先に予約を消費するため、期限との重なりで旧条件の要求は作らない。

[tag-catalog-redesign-plan.md](tag-catalog-redesign-plan.md) 参照。現行の mIV タグ正本は
`tags.db` で、Ctrl+G/Ctrl+F の全文検索ソースには混ぜない。`SourceKind::Tags` と
Tantivy `tags` STORED フィールドは旧schema互換用として残すが、旧タグ移行も撤去済みであり、
`SourceKind::ALL` / `SearchTarget::includes(Tags)` / ingest / Ctrl+F fallback からは外す。

「検索結果をタグで絞る」用途は、検索結果グリッドに対して facet タグフィルタを AND 合成する。
facet のタグ値は表示 `#タグ` ではなく、`tags.db` と同じ `tag_key` (NFKC + lowercase、`#` なし) を保持する。

### 1.4 AI モデル/生成ツール facet (v1.7.0)

スマートフィルタの「モデル」「生成ツール」は、Ctrl+G の Tantivy field ではなく現在グリッドの
遅延メタデータ facet として実装する。`png_metadata::AiMetadata` から session-local に
`model_names()` / `generation_tool()` を計算し、現在表示中のアイテム集合へ AND 合成する。
そのため `INDEX_VERSION` bump は不要で、モデル名の正規化規則は再構築なしに調整できる。

---

### 1.5 ツールバーの常設検索入力 (§1.409)

4欄はそれぞれ既定OFFの任意セクション。`ui_pinned_search` が単一入力・幅計測・描画操作、
`app/pinned_search` が受付・開始/切替・明示消去・Escを所有する。
入力/表示結果/終了先は `edit_owner / applied_owner / closable_owner` として既存stateから導く。
開始は `ensure_search_session` に集約する。Local / Everything は Submit、Container / Metadata は
閲覧中でなければ 300 ms の入力停止後、閲覧中は明示確定で検索する (§1.8)。表示/focusだけでは開始しない。
固定時のshortcutも既存受付を使い、その欄へフォーカスを移して全文を選択する。

G/Rは `metadata_draft / everything_draft` を個別に持ち、Metadata の stream・wish比較・再投影・採用は
実行を受け付けた run の query / filters、Everything採用はimmutable submittedを参照する。`SearchAccepted::Metadata { applied }` は
採用時のquery/filtersを保持し、source切替後もアドレスと適用表示の正本となる。
`applied`はOptionであり、正常Batch/正常Doneで成立を確認したrunの一覧採用時だけSomeを公開する。
未検証/拒否/失敗はNoneとし、成立した0件の結果と区別する。
終了/切替/install/Snapshotでは固定ONのdraftを保持し、外の「解除」が検索終了と対象draftの明示消去を行う。
欄内の「×」は入力だけを消す編集で、検索終了ではない (§1.8)。
Smart Folderの一覧退避は非固定のtemporary queryのみを所有し、固定Local draftをtake/復元しない。
非同期の再適用も検索条件と現在入力を分け、入力を上書きしない。
固定OFFの終了時消去は維持する。固定欄の解除/Escは適用結果の終了、未送信入力先から保持結果への復帰、
非active欄の順に所有確認する。一時バーのEscは「閉じる」と同じ共通検索終了・元一覧復帰とする。全バーのEscは描画前の入力ownerを捕捉し、描画後の単一routerが
消費する。初回未送信/取消後/PhysicalChildにもclosable ownerで終了先を持つ。
詳細な幅・フォーカス・簡素化の判断は [ツールバー計画 §2.5](toolbar-customization-plan.md#25-検索欄の個別固定-1409)。

### 1.6 一覧の項目の名前から検索欄を開く (§1.690)

メイン窓の一覧の「名前で検索」サブメニューと3つの Grid KeyAction は、
`SearchRequest { target, query }` を `App::open_search_with_text` へ渡す。
項目の名前・入口の可否・渡し先の通常ショートカットの開始可否を共有し、
既存の欄に名前を入れ、フォーカスと全選択を要求する。
メニューの可否判定だけは呼び出し元の右クリックメニューをモーダル判定から除外し、
名前を確定して自分のメニュー owner を閉じた後、通常の受付で実行する。
メニューの可否判定へキーの入力所有・IME 判定は流用しない。
新しい検索は Enter まで始めない。Metadata は `global_search.active` 中には受け付けず、
「検索を閉じてから使えます」と通知する。Metadata / Everything のどちらの検索セッションも
開いていないときだけ、下書きを先に名前で置き換えてから `ensure_search_session(Metadata)` を呼ぶ。
既存の `open_global_search` の保持された下書きで待機する分岐を使い、reset・デバウンスは呼ばない。
Local / Everything は `ensure_search_session` で欄を開いてから入力を代入する。
Local / Metadata だけ、全選択の一時印を入力欄 id・文字列・発行passに結び付ける。
対象欄の最初の描画で必ず印を取り出して消し、発行passかその次のpass・フォーカス要求または取得済み・
文字列一致・IME変換中でない場合だけ全選択する。Everything は既存の全選択を使い、印を作らない。
Metadata / Local は Metadata / Everything の検索セッション中（入力中・PhysicalChild を含む）には受け付けない。
新しい App 状態・worker・永続データは追加しない。詳細は [設計 M1〜M8](search-from-item-plan.md)。

### 1.7 名前の部分選択から検索・コピー・タグへ渡す (§1.1000)

一覧の「名前の一部を使う…」と既定未割り当ての `GridUseNamePart` は同じ入口を使い、
§1.6 と同じ対象判定・`item_search_name` の名前を使う。チェックあり・背景・ブックマーク一覧・
閲覧履歴・fullscreen・F12 別窓・PdfPage・Stack・欠落行は対象外。
メニューからは名前と対象を確定し、自分のメニュー owner を閉じてから開く。

`App::name_part_dialog: Option<NamePartDialog>` 一つが、開いた時点の名前・語の範囲・操作可否・
タグ対象 owner（index / items generation / collection context id）と文字選択を所有する。
モーダルとして背後の一覧・検索の操作を止め、操作はダイアログを閉じてから既存入口へ渡す。
検索3種の可否は自身を開く前に既存のメニュー用判定で取得し、実行時には通常の受付で再確認する。
`open_search_with_text` は選択文字の前後空白を除いた文字を受け取り、既存欄へ入力するだけで検索しない。
コピーは clipboard 出力だけ。「タグに使う」は対象 owner・現在の選択・チェック無しを確認し、
既存のタグダイアログへ入力を渡す。タグの作成・付与は利用者の確定まで行わず、
一覧でタグ対象にならない種別は開いた時点の既存 resolver で理由付き無効にする。

読み取り専用欄は最初に全文を選択する。操作が使う選択の正本はダイアログの文字範囲で、
欄にフォーカスがある描画後の `state.cursor.char_range()` だけから同期し、
フォーカスを失った描画では畳まれたカーソルで上書きしない。語ボタンは同じ選択を変更し、
その描画中に範囲と矢印キーを保護したフォーカスを欄へ要求し、次の入力を欄で受け取る。
名前は1行の横スクロール、語だけは高さ制限付き縦スクロールとし、操作・閉じるを押し出さない。
Esc・×・閉じるは無変更で閉じ、Enter は既定の操作を実行しない。
新しい worker・永続データ・検索の照会経路は追加しない。語の区切りと選択の規則は
[設計 §3](name-part-1000-plan.md#3-設計)を参照。

### 1.8 入力・確定・開閉の共通契約 (§1.1032)

正本は [入力方針 §12](search-consistency-1032-1033-plan.md) (補足は §12.9、§12.10 の順に優先)。

- Ctrl+S / Ctrl+G / Ctrl+T は `SearchInputQuietReservation` を検索ごとに1つ持ち、一時バーと固定欄で共有する。
  入力停止 300 ms 後に実行し、viewport の未終了の IME 変換中は発火させず、確定・取消の終端後から待ち直す。
  Enter・履歴▼の選択・一覧▼・種類 / 対象 / OR 等の変更は即時確定。Ctrl+F / Ctrl+R は従来どおり Submit のみ。
- S の編集は旧要求を取消して `Retired` にし、一覧と件数は次の採用まで保持する。退役した語への打ち戻しでも検索する。
  G の編集は旧結果と drill を通常の reset で破棄して予約する。空の語は S では空の一覧を採用し、G では検索を発行しない。
- main context の閲覧 (開き直し待ちを含む) があるときは、3検索とも下書きだけを編集する。予約・旧要求の退役・G の結果破棄を行わない。
  既存 `tag_view_edit_waits_for_submit()` の定義を変えず共用する。予約後の閲覧開始は予約を捨て、閲覧終了だけでは検索しない。
  明示確定後の閲覧の扱いは各検索の既存採用経路に任せる。使えない閲覧面で欄を有効にする変更はない。
- 受け付けた確定点は、同条件で実行不要な場合も予約を消費する。G の索引準備中だけは未受付として期限到来の予約を保持し、準備完了後に1回実行する。
  準備中の Enter で予約が無ければ期限到来の予約を作る。新しい timer / worker / retry は持たない。
- 閉じる・検索 / source の切替・実際の一覧移動の受付は予約を捨てる。共通の一覧置換境界は S の未採用要求も退役させ、
  子へ移動した後の遅着で上書きしない。S 自身の実行・採用は自分を退役させない。S / T の子からの戻りも予約を捨てる。
- 手動の更新は下書きを確定して予約を消費する。S / T の並べ替えも同じ。G の並べ替え・drill の戻りは保持済み hits と run の条件で再投影し、
  新しい検索にしない。同じ一覧の再投影は予約を保持する。Everything の submitted / dataset と既存の投影条件は変えない。
- AI タグの一覧の変化の検知、タグの改名・統合・cleanup 後の自動再検索だけは実行済みの条件を使い、下書きと予約を保持する。
  手動の更新と同じ入口で下書きを確定させない。T の `refresh_executed_tag_view()` も予約を消費しない。
  表示設定の明示変更による `auto_tag_display.rs` の `close_tag_view()` は別の入口であり、従来どおり終了する。
- G の query / filters は実行受付時の run を正本とし、下書きは次の受付だけに使う。stream・再投影・採用・`MetadataAppliedSpec` は run を読む。
  検索中表示も下書きの非空ではなく、予約・実行中 run・完了状態から導く。
- 5検索の shortcut と同じメニュー項目は、既に自分が編集 owner なら入場・戻り先移譲より前にフォーカス + 全選択だけで返す。
  一覧・結果・子からの戻り・予約・実行中要求を変更しない。自分の欄の入力中は同じ shortcut を受け付けない規則を保つ。
  タグのツールバー「検索」、語を指定する入口、ピン留めタグの同タグ再クリックによる終了は従来どおり。
- 一時4欄・固定4欄・タグ欄の計9欄に、共有部品の内側「×」(入力を消す) を置く。非空かつ利用可能な欄に表示し、
  viewport に未終了の IME 変換がある間は無効にする。文字 → × → 履歴▼の順に suffix の幅を確保する。
  × と ▼ は押せるとき、重ねると指の形のカーソルとアドレスバーのセルと同じ hover / 押下の背景を出す。
  ▼ は履歴を開いている間も hover の背景を保ち、アドレスバー右端の履歴 ▼ も指の形のカーソルを出す (§1.1048)。
  ▼ はアドレスバーと共通の三角描画、× は文字の描画範囲を使って suffix の中央に置く。入力判定とラベルは枠なし Button が持つ。
  × は下書きを空にして欄へフォーカスを戻す編集であり、Submit / 履歴選択 / 履歴の離脱記録とは排他。戻り先を変えない。
  外の終了ボタンは一時・タグ欄では「閉じる」、固定欄では「解除」。Esc の所有と履歴一覧の先閉じは従来どおり。

## 2. モジュールマップ

### 2.1 クエリ層 (UI スレッドが呼ぶ)

| モジュール | 役割 |
| --- | --- |
| [search_query.rs](../src/search_query.rs) | トークナイザ + AST + `matches` / `matches_with_mode` / `decide_partial` / `MatchMode` |
| [search_request.rs](../src/search_request.rs) | 検索欄の渡し先と文字列、項目種別ごとの名前生成、入力欄 id ごとの全選択の一時印 |
| [app/search_request.rs](../src/app/search_request.rs) | 名前で検索の共通受付と `open_search_with_text`。既存の検索欄へ入力だけを渡す |
| [search_norm.rs](../src/search_norm.rs) | `normalize_for_match(s) -> String` — Ctrl+S/F/Gのtoken検索で共有する唯一の正規化関数。Everythingのqueryは通さない |
| [global_search.rs](../src/global_search.rs) | Ctrl+G のクエリワーカー (streaming、Searcher snapshot 固定) |
| [global_search_ui.rs](../src/global_search_ui.rs) / [everything.rs](../src/global_search_ui/everything.rs) | Metadata/Everythingの単一Search owner、検索バー、共通prepare/adopt、物理childの帰路 |
| [everything_ipc.rs](../src/everything_ipc.rs) / [native.rs](../src/everything_ipc/native.rs) | bounded QUERY2 codecと不可視reply-window transport。UIから直接呼ばない |
| [everything_results.rs](../src/everything_results.rs) | worker内の対応形式分類・path検査・stat・immutable dataset。DB書込み/デコードなし |

Ctrl+S / Ctrl+F の UI は [ui_main.rs](../src/ui_main.rs) の
`render_favsearch_bar` / `render_search_bar`、実行部は [app.rs](../src/app.rs) の
`execute_favsearch` / `run_metadata_search`。

### 2.2 インデックス層 (バックグラウンド)

| モジュール | 役割 |
| --- | --- |
| [indexer_manager.rs](../src/indexer_manager.rs) | 全お気に入りの `SupervisorHandle` を束ね、Ctrl+G ワーカー spawn・進捗 snapshot・`sync_with_favorites`・App 終了時の停止を統括 |
| [file_list_runtime.rs](../src/file_list_runtime.rs) | 監視と一覧の場所を決め、場所ごとの worker と変更の配り先を持つ土台 (§1.1268) |
| [file_list_supervisor.rs](../src/file_list_supervisor.rs) | **場所ごとに 1 本**。notify-rs 監視 + 変更の反映 + フォルダを歩く処理。`file_list.db` を直して使う側へ知らせる |
| [file_list_migration.rs](../src/file_list_migration.rs) | 更新後の最初の起動で、`fts_meta.db` の行から一覧を写す |
| [index_list_feed.rs](../src/index_list_feed.rs) / [index_list_compare.rs](../src/index_list_compare.rs) | 土台からの知らせを受け、一覧と `fts_meta.db` を範囲で比べて ingest / delete へ渡す |
| [indexer_supervisor.rs](../src/indexer_supervisor.rs) | **1 お気に入り 1 本**。土台からの知らせの受信と差分 ingest、派生文の反映を統括 (メタ索引側)。監視もフォルダの走査もしない |
| [indexer_progress.rs](../src/indexer_progress.rs) | Supervisor → UI 用の `ProgressReporter` (Mutex で包まれた短文 `current_activity`) |
| [search_walker.rs](../src/search_walker.rs) | 1 フォルダずつ読む歩き方 (`ScanSession`) と、種類・除外・リンクの判定。Tantivy の path 集合は照合しない |
| [search_watcher.rs](../src/search_watcher.rs) | notify-rs `ReadDirectoryChangesW` ラッパ + 500ms debounce |
| [ingest_worker.rs](../src/ingest_worker.rs) | メタ抽出 + Tantivy buffer + バッチ commit + fts_meta 状態遷移 |
| [ingest_text.rs](../src/ingest_text.rs) | `PerSourceText` (filename / exif / xmp_tweet / png_prompt / pdf_meta / video_meta / sidecar、旧 tags はschema互換用) ビルダー |
| [external_metadata.rs](../src/external_metadata.rs) | 外部メタデータサイドカー (画像と同名 .json/.txt) の検出・値抽出・差分署名・逆引き (§4.10) |
| [name_index_supervisor.rs](../src/name_index_supervisor.rs) | Ctrl+S 用 **名前索引 supervisor** (初期バルク + notify-rs 追従) |
| [name_bulk_indexer.rs](../src/name_bulk_indexer.rs) | Ctrl+S 用 初期バルクスキャンの本体 |
| [io_semaphore.rs](../src/io_semaphore.rs) | `GlobalIoSemaphore` — UI / PDF / サムネ / インデクサ横断の I/O 同時実行制御 |

### 2.3 ストレージ層

| モジュール | 役割 |
| --- | --- |
| [fts_index.rs](../src/fts_index.rs) | Tantivy 0.27 ラッパ（[段Cのscore collector試作・索引生成条件の検討は検収待ち](dependency-update-20261028.md#stage-c-027-layout)）。`IndexDoc` / `Fields` / `QueryFilters` / `build_bigram_and_query` / `search_page` |
| [fts_meta.rs](../src/fts_meta.rs) | `fts_meta.db` (SQLite) ラッパ。ファイル単位の管理メタ (path / mtime / size / status=Ok\|Failed / index_generation)。検索原文は持たず Tantivy STORED に集約 |
| [file_list_db.rs](../src/file_list_db.rs) | 監視する場所にあるファイルの一覧 `file_list.db` と、場所ごとの完走印 (§1.1268) |
| [search_index_db.rs](../src/search_index_db.rs) | Ctrl+S 用 `search_index.db` (フォルダ / ZIP / PDF / 動画名) |

### 2.4 タグ機能

| モジュール | 役割 |
| --- | --- |
| [tags_db.rs](../src/tags_db.rs) | mIV タグ正本。`item_tags` / `tag_item_state` / `tag_meta` と `tag_key` 正規化 helper |
| [tag_ops.rs](../src/tag_ops.rs) | UI からのタグ操作ファサード。all-or-nothing 判定後に tags.db worker へ投入 |
| [tag_write_worker.rs](../src/tag_write_worker.rs) | UI → tags.db 更新 worker。通常タグ操作では XMP/Tantivy を更新しない |
| [xmp_writer.rs](../src/xmp_writer.rs) | XMP ratingなど現役metadataの書換 helper。旧XMPタグ移行用の呼び出しは廃止済み |

---

## 3. 永続化ストア

すべて `%APPDATA%/mimageviewer/` 配下。

| パス | 目的 | 書き手 | 注記 |
| --- | --- | --- | --- |
| `settings.json` | `FavoriteEntry { id, name, path, auto_index_{structure,metadata,thumbs} }` + `tags: Vec<TagDef>` | [settings.rs](../src/settings.rs) | UUID が欠けている行は起動時に発行し書き戻し |
| `search_index.db` | Ctrl+S 用フォルダ/ZIP/PDF/動画名 index (SQLite LIKE で引く) | `search_index_db.rs` | `indexed_by_auto` 列で手動/自動エントリを区別 |
| `fts_index/` | Tantivy index ディレクトリ (複数 segment ファイル + meta.json)。**INDEX_VERSION=5 以降は per-source `*_text` フィールドが STORED で原文を保持** | `fts_index.rs` → IngestSession | schema mismatch/missing/pending/semantic version 移行は共通 owner が SQLite inventory/scan印 reset + pending を durable commit してから旧 directory を wipe/create/open。新 reader まで成功後だけ pending clear。`tags` フィールドはschema互換用で検索/移行対象外 |
| `fts_meta.db` | `files(path PK, favorite_id, kind, mtime, size, indexed_at, index_version, index_generation, status)` + `index_state` — INDEX_VERSION=5 で `*_norm` 列群を撤去し管理メタ専用に縮小 | `fts_meta.rs` | v9→v10 では files 再作成・version bump・`tantivy_rebuild_pending=1` を同じ transaction で確定。新 Tantivy index の open 成功後だけ marker を消す |
| `file_list.db` | `folders` / `list_files` / `walked` / `state`。監視する場所にある画像・PDF・EPUB・動画・音声の一覧。お気に入りの列は持たない | `file_list_supervisor.rs` | 無くしても次の起動で 1 回歩けば戻る。索引の版の更新・作り直しでは消えない |
| `tags.db` | `item_tags(item_key, tag, tag_key, applied_at)` / `tag_item_state` / `tag_meta`。mIV タグの正本 | `tags_db.rs` / `tag_write_worker.rs` | `tag_key` は NFKC + lowercase + `#` なし。Tantivy/XMP移行の既存marker/source行は歴史値として保持。任意のタグsidecar backup import同期状態もここに置く |

**パスキー正規化**: Windows の大文字小文字非区別と区切り文字混在に備え、
fts_meta.db / Tantivy / 起動時 diff・Ctrl+F on-demand 判定の全経路で `normalize_path`
(= lowercase + `/` 区切り + ZIP 内エントリは `<zippath>\u{1F}<entry>`、
separator は `search_norm::ZIP_ENTRY_SEP` = U+001F Unit Separator) を通す。
新しい lookup 経路を追加するときも同じ正規化を通すこと。
`!` を separator に戻してはいけない (通常ファイル名と衝突する。INDEX_VERSION=4 で廃止)。

### EPUB 行の互換性 (S3a)

Ctrl+S の EPUB は既存の `search_index.db` の `PdfFile`、Ctrl+G の EPUB は既存の
`fts_meta.db` / Tantivy の `Pdf` として追加する。既存行・列・kind 値・索引の schema は
変えず、EPUB の追加では `fts_meta::INDEX_VERSION` は当時の 10 のままにした。11への変更はAI説明文（§4.11）、現在の12への変更は文字起こし（§4.12）による。
前方互換では新しい EPUB 行だけが増え、移行は不要。
「EPUB の処理」が「無視する」のとき、Ctrl+S は SQLite の `WHERE` で EPUB を除いてから
5,000 件の上限を適用する。Ctrl+G は検索ワーカーが EPUB のパスを STORED 原文取得前に
除き、残った結果だけを 10,000 件の上限に数える。EPUB は PDF と同じ kind で索引されるため、
Ctrl+G の kind 条件だけでは区別できない。

v4.1.0 へ戻すと、残っている Ctrl+G の `Pdf` 行は旧 `grid_item_from_fs_hit_path` で
**画像タイル**に再分類される。クリックすると画像としての読込に失敗するが、その前に
`open_fullscreen` が `record_book_resume` を呼ぶ。読書位置の記録が有効なら、検索元フォルダーの
保存済み位置を `book_resume.db` で上書きし得る。これは表示だけの差ではない。
Ctrl+S に `PdfFile` 行が残っている間は本タイルとして表示されるが、開くと旧版の `.pdf` 限定判定を
通らず通常ディレクトリ走査のエラーになる。

旧版の索引走査は通常 `.epub` を候補に含めないため、後続の差分処理で新しい EPUB 行を削除する
(Susie プラグインが `.epub` を画像拡張子として申告する構成では画像候補として残り得る)。
現行版へ戻した後は、`search_walker::walk_dir_recursive` が EPUB を `CandidateKind::Pdf` として集め、
DB に行が無ければ `scan` が `to_ingest` に入れ、`IngestSession::apply` が同じ `Pdf` kind で再登録する。
Ctrl+S も `name_bulk_indexer::classify_name_index_kind` が EPUB を `PdfFile` として次の走査で再登録する。
`INDEX_VERSION` を上げなくても復旧する。索引の再登録は対象のお気に入りの次の走査時であり、
利用者ごとの自動索引設定で走査が無効なら、その設定に従う。

---

## 4. インデクサパイプライン

### 4.1 アイテム索引 (Ctrl+G 用)

画像 / PDF / 動画 / 音声を、ファイル名・タグ・EXIF・AI プロンプト等で横断検索する
ための索引。Ctrl+G が使う。Ctrl+F (現在地フィルタ) はこの索引を使わず、
表示中アイテムを on-demand に判定する (§5.2)。

索引作成の `ingest_text::build_per_source_for_file_counted` は、jpg/jpeg/jfif/png の
XMP・AI メタ・EXIF を Ctrl+F pass 2 と同じ計数付き path reader で読む。JPEG は SOS 前の
メタ領域、PNG はチャンク見出しと text payload を読み、画像データは seek する。AI reader は
拡張子の入口制限を保ち、PNG signature なら PNG text、それ以外は rexif の JPEG/TIFF 判定へ渡す。
そのため `.jpg` の中身が PNG、`.png` の中身が JPEG でも、索引と Ctrl+F の両方で AI メタを拾う。
TIFF/MP4/MOV/M4V の XMP/AI は従来どおり先頭 2MB を bytes 版へ渡す
(入力の 2MB 上限を変更しない。現行の共有 XMP bytes reader の fallback 探索自体は 512KB)。TIFF EXIF の全体読みと、WebP 等の他形式を
XMP/AI 用に読まない方針は維持する。非計数の入口もこの計数版へ委譲する。
新しい共有読取構造・非同期状態は追加せず、既存 ingest worker / I/O permit 内で行う。

EPUB は Ctrl+S / Ctrl+G とも元ファイル名を検索対象にし、検索結果と同定には元 EPUB の
パスを保持する (`IndexDoc.path` 等)。パスの親ディレクトリ名は検索語にしない。
`ingest_worker::build_doc_for_pdf` は EPUB を
拡張子で明示的に分岐し、未変換・変換済みのどちらでも生成 PDF の Info 辞書を呼ばない。
EPUB 内のタイトル・著者も索引しない。取込失敗として記録・ログ出力せず、通常の `Pdf` 行を
登録する。Ctrl+F も EPUB はファイル名と保存済みの AI 説明を検索する。EPUB 内部のタイトル・
著者は検索せず、生成 PDF の Info 辞書も読まない。

```
App 起動
  └─ IndexerManager::new
       ├─ FtsMetaDb を open
       ├─ pending 無しの場合だけ旧 Tantivy を非破壊 probe (read/parse error は missing と扱わない)
       ├─ pending / missing / stale なら SQLite の files reset + scanned_once clear + pending=1 を先に durable commit
       ├─ probe handle を drop、旧 fts_index を wipe、新 index/reader を create/open
       ├─ 成功後だけ rebuild pending を clear (pending 有りでは旧 index の probe/open をしない)
       ├─ manager worker で起動時 reconciliation (§4.3) と所有範囲外 cleanup
       └─ cleanup 完了後、一番外側の場所ごとに土台の worker (file_list_supervisor) を、
            アイテム索引が有効なお気に入りごとに IndexerSupervisor を始める

土台の worker (場所ごとに 1 本、以降ずっと常駐):
  1. FsWatcher 起動 (notify-rs + 500ms debounce)
  2. 指紋が合う完走印があり、設定が「確認しない」なら歩かない。それ以外は場所を 1 回歩く
  3. 1 フォルダ読むごとに file_list.db を直し、起点を 1 つ読み終えるごとに使う側へ知らせる
  4. 以降は変更の知らせで一覧を直し、索引と別バージョン索引の登録へ配る

IndexerSupervisor (お気に入りごとに 1 本。フォルダは歩かない):
  1. 開始の判断を受ける。歩かない起動なら、一覧と fts_meta を比べる
  2. 歩き終えた範囲・変わったフォルダは、その範囲だけ一覧と fts_meta を比べる
         一覧にあり索引にない・値が違う → ingest
         索引にあり一覧にない → 実際のファイルを確かめ、無いときだけ delete
  3. 1 件の変更は apply_single_change で反映する
  4. IngestSession::run …… Tantivy First 書き込み順序 (§4.2)
  5. App drop で全員 cancel。join は合計 4 秒まで、超過時は detach

IngestSession の writer は IndexerManager が保有する dispatcher 経由で共有する
(Tantivy の writer は Index あたり 1 本制約)。通常タグ操作は tags.db のみを更新し、
Tantivy writer には触れない。
```

監視・フォルダを歩く処理・ファイル一覧は §1.1268 で土台へ移した。場所の決め方、歩く条件、
一覧と索引の比べ方、索引からの移行の正本は
[ファイル一覧の設計](file-list-base-1268-plan.md)。索引の版の更新や作り直しでは、中身は
全部読み直すが、一覧がそろっていればフォルダは歩き直さない。

AI 説明文は画像・PDF・EPUB と、説明文がある書庫・フォルダの本の ingest 時に
`CaptionDb::open_read_only` の接続から読む。
`status = ok` の説明文・画像内の文字・検索語だけを `ai_caption_text` に入れる。
接続が無かった場合は次の反映・走査開始時に開き直す。動画・音声には説明文を付けない。
反映待ちを読むのは公開済みのreadonly接続を確保できた回だけとする。未公開・open失敗の回は
pendingを読まずACKもしない。直後に初回作成がcommitされても、書き手の世代更新を次の起床で拾う。
説明文・文字起こしのcommitは共有の `derived_text_epoch` を進め、各supervisorは自分の既処理世代と比較する。
起動時 (初回走査省略時も)・全件走査後・世代変化時に、自分の `OwnedRange` の反映待ちを
DB から有界 batch で読み、既存候補作成・ingest/delete 経路へ渡す。索引 commit 成功後だけ
読み取った `(item_key, rev, removed)` と一致する印を消す。反映途中の書き込みは次世代に残る。
DB読取失敗時は説明文なしで文書作成を続けるが、反映済みの印は消さない。既に反映済みの文書を
通常watch/scanが空欄へ置き換えた場合も修復できるよう、既存reporterで次起動の再構築を予約する。
DB未作成では予約せず、次の走査・反映の開始で接続を試みる。
反映待ちの正本は `ai_caption.db` の trigger が付ける印であり、命令 channel やメモリ上の queue に依存しない。
説明文がある書庫・フォルダの本も同じ反映経路を使い、追加・削除の候補判定を走査・watcherと共有する (§4.6)。

土台は 1 フォルダを読むごとに、直下の行をその場で直す。read_dir 失敗、iterator の entry error、
file_type / 特殊エントリ分類 / metadata 取得失敗、深さ制限のどれかがあったフォルダでは、
見つかった行の追加・更新だけを行い、行を消さない。存在しない root も read_dir 失敗なので、
既存の行を残す。起点ごとの完全性・件数・診断を索引へ渡し、索引は持ち分に重なる起点を集計する。
不完全な起点があっても、読めた範囲の比較は行う。
通常の取消は成功や再構築予約へ進まない。比較の読取失敗は、一覧・索引のメタ情報・派生文の DB を
型で分ける。索引と派生文の失敗だけを共通 reporter の log/通知/pending へ進め、一覧だけの失敗は
ログと失敗結果にとどめる。一覧に書けない・開けない失敗は、起動ごとに 1 回だけ別の通知を出し、
索引の再構築は予約しない。
`fts_meta.scanned_once` は、持ち分全体の読取と比較が完全に成功した `FullScanOutcome::Complete`
でだけ立てる。§1.1268 以降、歩くかどうかの判断には使わず、一覧への移行のときに読む。

お気に入り編集は、FTS の `FullScanOutcome` と名前索引の `NameFullScanOutcome` を表示する。
監視開始/初回表示の完了フラグが true でも、最後の Full が Failed なら「作成失敗」、
FTS の Incomplete は「確認未完了」、Stopped/Cancelled は「確認中止」と表示する。
新しい Full の実行中は「スキャン中」、正常完走と正常な起動確認省略は従来の「監視中」。
外側/重複のお気に入りも実効所有者集合の失敗を表示する。FTS の共有 maintenance snapshot は
次回起動再構築の予約、または予約自体の失敗をダイアログ全体に残す。UI は SQL/I/O/待機をしない。
名前索引の DB 更新／削除失敗は、Full／watcher／clear の共通出口から
`SearchIndexDb` 所有の通知と既存の次回起動再構築印へ送る（§1.369）。
同じ DB インスタンスの起動中に予約試行と通知をそれぞれ1回に限り、各失敗のログは残す。
完走印だけの保存失敗は専用通知のみ。未変更、削除0行、取消、FS 不完全観測は再構築へ送らない。
watcher の成功件数は必要な親更新・subtree 走査・prune が完了した場合だけ増やす。
名前通知は起動オーバーレイ中・非表示・最小化中に保持し、通常 UI へ復帰したとき5秒表示する。
UI の drain は通知専用 mutex だけを取り、SQLite／同期 I/O／worker 待機を行わない。
停止後の保持・全出口・回帰と検証記録は [名前索引の書込失敗計画](name-index-write-failure-plan.md) を参照。

metadata の所有範囲は `metadata_ownership` が純関数で決める。最深 root が所有し、
同じ正規化 root は UUID 文字列順の最小値で決着する。共通除外と内側の所有 root を
差し引いた複数の SQL 区間だけを、一覧と索引の比較で使う。Ctrl+G のお気に入り絞り込みと
編集画面の件数も、選択 root 内の実効所有 UUID 集合を共有する。総件数は ID ごとの和。

構成変更は `metadata_reconfiguration` worker が旧新 root の推移的な重複グループを
cancel → join → cleanup → spawn の順に処理する。処理中 snapshot は固定し、
後続要求は最新の1つに集約する。ID の OFF・削除・root 変更は Tantivy ID-term purge、
それ以外は新所有範囲外の path cleanup を行う。共通除外の拡大は raw STRING `path` の
範囲 query で Tantivy-only 文書も削除し、commit/reload の後に同じ SQLite 範囲を削除する。
similar の構成も同じ固定 snapshot から worker が反映し、App の未確定要求を先行反映しない。
cleanup は旧 ingest と同じ Background
FIFO に置き、commit/reload 成功後に SQLite を削除する。失敗時は再試行せず既存
rebuild pending を立てて通知し、次回起動で `files` と Tantivy の両方を作り直す。
起動時 cleanup で消した行は、続く一覧との比較で「一覧にあり索引にない」として入り直す。フォルダは歩き直さない。
起動時の owner 照会は `path, favorite_id` の2列だけを covering index で読む。
行ごとに所有判定し、削除対象 path と現所有 root だけを保持する。perf には読取と判定の
時間・走査件数・収集した削除対象 path の最大件数を出す（プロセス全体のメモリ量ではない）。

#### 終了応答性と有界 shutdown

`skip_offline_change_scan` (既定 false) は起動時にフォルダを歩くのを省く設定。
お気に入り編集と、環境設定の「ライブラリ > 検索インデックス」で変更する。
土台の `file_list.db` の `walked` に場所の完走印があり、指紋 (場所・共通の除外・一覧の版・
Susie を含む走査拡張子) が一致する場合だけ省く。省いた起動でも、一覧と索引の比較は行う。
watcher は従来どおり動き、overflow・回復・手動確認は省かない。
印を持つのは場所の worker だけで、未完了の仕事がある間は DB に印を置かない。
設定の変更では、変えた所と重なる組の印を消し、その組の場所を 1 回ずつ歩く
(条件の表は [ファイル一覧の設計](file-list-base-1268-plan.md) §6)。
`fts_meta.scanned_once` も同じ条件で書き続ける。INDEX_VERSION を含む指紋が違うときは、管理行や
全文文書を変更する前に印を消し、同じ指紋の取消・失敗では以前の印を残す。
「お気に入り > 編集」の [今すぐ確認] は metadata-only Full、名前索引 Full、全 root の similar
UserCheck 1回を非同期に要求する。similar は起動時と同じ metadata 照合で Complete の無変更
ZIP / PDF を開かない実 Full で、起動時省略には入らない。MustOpen の修復要求と合流したときは
そちらを優先する。初期化中は metadata/similar だけを1回分予約し、利用不能時は
理由を通知して名前索引だけを確認する。一時停止中は再開後に実行する。

大量削除では watcher overflow の full rescan、または debounce 済みイベント列が
delete ingest を集中させる。走査 / ingest のループcheckだけでは、共有I/O permit取得と
writer dispatcherのreply待ちが無期限だったため、cancelを観測できずApp dropのjoinを塞いだ。

v2.3.0第12弾では次を不変条件とする。

- 場所の worker は 1 フォルダごと、一覧と索引の比較と delete / ingest loop は各まとまりに cancel checkpoint を置く。
- I/O permitとdispatcher replyは50ms timeoutでcancelを再確認する。cancel後は未flush batchを
  submitせず、受信済みを含むwatcher queueも捨てる。
- IndexerManager dropはmanager-wide 4秒 deadlineでjoinし、未完了handleはdetachする。
  final commitとdispatcherの最終Dropはbackground finalizerがbest-effortで担当する。
- submit済みbatchがcancel後にTantivyだけへ反映されても、SQLiteを先行更新しない
  Tantivy Firstを維持する。一覧と SQLite の比較は追加・変更・削除候補を再投入するが、
  SQLite の署名が変わらない Ok 行に対応する全文文書の欠落は検出できない。
  [今すぐ確認] も同じ比較の経路であり、Tantivy の全欠落を補修する保証はない。

### 4.2 書き込みプロトコル (Tantivy First, INDEX_VERSION=6)

`fts_meta.db` (SQLite) と Tantivy index は別ストレージ。INDEX_VERSION=6 から
**Tantivy First** に統一: Tantivy commit と reader reload が成功した後にだけ SQLite を
更新する。SQLite の `status` は `Ok` / `Failed` の 2 値だけで、Pending / Tombstone
の中継状態は廃止した。検索 post-filter (`fts_meta` への SQLite SELECT) も廃止。

#### Upsert (ingest)

```
(1) IndexDoc を構築 (メタ抽出 + norms 生成、SQLite には触れない)
(2) Tantivy writer に delete(path) + add_document を push (バッファに積む)
(3) バッチ境界 (100 件 or 5 秒) で IndexWriter::commit() + reader reload
(4) commit + reload 成功後に fts_meta.db UPSERT status=Ok, index_generation += 1
    (失敗は共通 reporter の log + 通知 + durable rebuild pending へ)
```

#### Delete

```
(1) Tantivy writer に delete_term(path) を push
(2) バッチ境界で commit + reader reload
(3) commit + reload 成功後に fts_meta.db DELETE
    (失敗は共通 reporter へ。次回起動に両ストアを共通順序で再構築)
```

#### クラッシュからの復旧

| クラッシュ位置 | Tantivy | SQLite | 復旧経路 |
|---|---|---|---|
| (1) 前 / (2) 前 | 古い | 古い | FS/SQLite 署名に差があれば Full が候補化 |
| (3) commit 中 | 古い or 新 | 古い | FS/SQLite 署名に差があれば再 ingest。捕捉した永続化失敗は pending へ |
| (3) と (4) の間 | 新 | 古い | 署名に差があれば再 ingest。同じ署名の既存 Ok との不一致は Full だけで検出できない |
| (4) 後 | 新 | 新 | OK |

中間状態 (Tantivy だけ新) で検索結果が一瞬古い text を返し得るが、削除直後の
削除済みファイルが結果に出るのと同じ "短い窓" として許容する (実害はサムネイル
読み込み失敗で気付ける)。

Full は一覧 (`file_list.db`) ↔ SQLite を照合し、Tantivy 全 path を照合しない。「3-way diff」は追加・変更・削除の
3分類を指した旧呼称で、3ストアの整合保証ではない。既存 Ok の更新時に delete だけが可視化され、
commit/reload に失敗すると、SQLite の古い Ok が残って Full で欠落を検出できない場合がある。
捕捉した commit/reload/SQLite apply/cleanup と実行由来の自動 merge 永続化失敗は共通 reporter へ
集約し、log + 通知 + 次回起動再構築を予約する。この session で wipe/reopen や自動 Full retry はしない。
build failure、取消、writer kill による未実行 task は永続化失敗と区別する。
プロセスの abrupt termination は通知や marker の完了を保証しない。count 点検も全整合の証明ではない。

### 4.3 起動時 reconciliation

`IndexerManager::new` のストア open と、非同期 manager worker の startup cleanup を区別する。
worker は `Runtime::start` で spawn され、manager constructor / IndexerInit result送信 / overlay解除は
worker 完了を待たない。worker の supervisor spawn 前に次を実行する:

- `status=Failed` の行 → Tantivy delete_term + SQLite delete_paths
  (legacy v5 DB から migrate された Pending/Tombstone もここに集約される)
- pending/版移行/missing/schema mismatch の再構築は worker 開始前の
  `open_stores_with_rebuild_sync` が所有する。先に SQLite transaction で `files` と全 scan 印を
  reset、pending=1 を durable commit し、旧 handle を dropしてから wipe/create/openする。
  pending があれば旧 meta.json/.managed.json が壊れていても probe せずこの経路へ進む。
  NotFound 以外の wipe error では create/open せず終了し、open 成功後だけ marker を消す。
  SQLite read/parse error を missing に倒したり、保存 DB を消したりしない。

所有範囲外の掃除も含め、manager worker 内で reconciliation の完了後に supervisor を
起動する。UI は待たず、Tantivy の書き込みは単一 dispatcher が所有する。

Failed 行の照会は `status != 0 AND +favorite_id IN (...)` とし、favorite の索引を
候補から外して部分索引 `idx_files_status` を使う。`idx_files_fav_path` の追加後も、
正常行まで読む広い favorite 検索に切り替わらないことを EXPLAIN 回帰で確認する。
単一 favorite 版も同じ規則にする。UUID は TEXT として bind する。
所有範囲外の照会は `idx_files_fav_path` の covering scan を行単位で読み、削除する path と
現在の所有 root だけを保持する。全行の `(path, favorite_id)` 配列を作らない。
読取完了・connection lock 解放後に既存の削除を実行し、途中の読取失敗では部分削除しない。
`metadata_out_of_range_cleanup` の `owner_rows` は走査件数、`peak_collected_rows` は
収集した削除対象 path の最大件数、`query_ms` は行読取と所有判定を合わせた時間。
正常行だけなら収集件数は0となる。

この整理は `skip_offline_change_scan` ON でも省かない。Failed 行を掃除した root の印を消し、
所有者の付け替えが必要な root は、削除と同じ SQLite transaction で印を消す。
消した行は、続く一覧との比較で入り直す (フォルダは歩き直さない)。変更が無い起動整理は印を保持する。Tantivy の新規作成・
schema 再構築・rebuild pending でも全印を消し、同じ起動で古い印を再利用しない。

VACUUM 等の housekeeping は起動経路から外し、全 supervisor が初期 scan を完了して
idle になった最初のフレームで `spawn_housekeeping` から別スレッドで走らせる。

起動 count 点検は既存 metadata manager worker で常時実行する。feature gate は無い。
既存 owner covering scan の行数を再利用し、全 files の `status != 0` を部分 index で数え、
`ok_rows = owner_rows - not_ok_rows` と loaded Searcher の `num_docs()` (生存文書数) を比較する。
worker 内の固定構成、cleanup delete/commit・Failed reconciliation・supervisor spawn 前の snapshot を使う。
追加全件走査/index/migration/commit/reload、UI の SQL や completion barrier はない。
`live_docs < ok_rows` は欠落疑いで通知/pendingへ進む。逆は「件数不足を検出しなかった」だけで、
Tantivy-only/重複が欠落を相殺できる。Failed が大量なら count の費用も増える。
2026-10-11、利用者承認の軽量A/Bを設計リードが実施し、起動費用の差をノイズと判断して採用した。
条件・原記録・限界は [FTS 整合計画 §7.4](fts-integrity-plan.md#74-起動点検の採用判断-2026-10-11)。
perf の `fts_integrity_check` と既存起動 event は維持し、旧 feature 判別属性は常に true とする。

### 4.4 コンテナ索引 (Ctrl+S 用)

アイテム索引とは別系統。フォルダ / ZIP / PDF を「名前で探せるコンテナ」として
登録する:

```
NameIndexSupervisor (1 正規化 root 1 本):
  1. name_bulk_indexer::run_bulk_name_index  …… 単一の深さ優先走査で各フォルダを read_dir 1 回
  2. SearchIndexDb::upsert_children_if_changed で直下集合を比較し、変化したフォルダだけ置換
  3. FsWatcher でイベント受信 → name_index_supervisor::apply_single_change が
     try_exists() ベースで判定し、新規ディレクトリなら subtree 再帰 upsert、
     削除なら ancestor chain prune + delete_subtree を実行 (詳細は §4.5)
```

フル走査では直下行の `path / display_path / display_name / kind / mtime` が同じなら
トランザクションを開かず書き込みを省く。進捗の分母は前回の DB フォルダ行数 + root を
目安とし、行が無いときは件数だけを表示する。完了時は同じ `favorite_root` のうち、
今回一覧を完全に観測した親フォルダ集合に含まれず、かつ `updated_at < scan_start_stamp`
の行だけを削除する。比較と削除は同じ DB lock 内で行い、不変の既存行と走査開始後の
別書き手の行を保持する。訪問集合は DB と同じ列挙パスの正規化 key を使い、循環検出の
canonical key とは分離する。除外・存在しない root は訪問集合に入らない。
取消・不完全観測・DB 更新失敗の場合は prune せず、不完全なフォルダは置換もしない。
watcher の部分走査は既存の `upsert_children` と stamp による subtree prune を維持する。

`NameIndexManager` が起動・編集の共通経路を所有し、root ごとに停止・join・clear・起動を
直列化する。同じ root を使う structure 有効のお気に入りが残る間は clear しない。
UUID ごとの進捗は現在の root の monitor へ解決する。clear は名前行と `scanned_once` の印を
同じ transaction で消す。印は root・共通除外・名前索引の版を含む指紋で照合し、設定 ON の
一致時だけ watcher 起動後の初回 Full を省く。完全な Full だけが印を更新する。
Ctrl+S の現行絞り込みは OFF の root も含み、集合が空なら全 root を検索するため、
clear 失敗を放置すると古い結果が出る。失敗時は名前 DB の次回起動 rebuild 印を立て、
次の writable open で名前行と印を同じ transaction で削除する。

- アイテム索引側と違い書き込み先が SQLite 単独なので複数お気に入りの supervisor は
  真の並列で動ける (Tantivy writer 単一制約がない)。
- 画像個別は扱わない (画像の名前はアイテム索引 / Ctrl+G 側で拾う)。
- **動画はコンテナ索引の対象外** — 動画はコンテナではなくアイテムなので、
  `classify_name_index_kind` は動画拡張子に対して `None` を返し、`SearchIndexDb` の
  `kind` 列にも `VideoFile` を書かない。`search()` は `kind=None` ("すべて") でも
  クエリ側で `VideoFile` を弾くので、旧バージョンが書いた行が残っていても
  Ctrl+S 結果には出ない (docs/search-container-item-redesign.md §4.2 / task#4)。

### 4.5 FsWatcher と debounce、`apply_single_change` の挙動

[search_watcher.rs](../src/search_watcher.rs):

- notify-rs `ReadDirectoryChangesW` を `RecursiveMode::Recursive` で張る
- 500ms ウィンドウで同一 path のイベントをまとめ、`DebouncedChange` に畳む
- rename は Windows で `Modify(Name(From))` + `Modify(Name(To))` として届くため
  `absorb_event` が From を `ChangeKind::Remove`、To を `ChangeKind::Upsert` に
  分ける (単一の `Modify(_) → Upsert` にすると rename 元が削除されず残る)。

#### `apply_single_change` の判定経路 (v0.9.x B4 改訂、Codex レビュー反映)

旧実装は「changed_path の **親フォルダ** を `read_dir` して `upsert_children`」
の 1 経路だけだった。これだと:

- 起動後に深いサブツリーをコピー / 移動した場合、watcher overflow や個別イベント
  欠落で「上位イベントだけ届く」と深い ZIP/PDF/動画が索引に入らない (Codex P1)
- 深い `marker.zip` の Remove イベントだけ届くと、`new_top/mid/deep` の Folder 行が
  stale 残留する (`upsert_children` の DELETE は親直下しか触らない)
- `read_dir(parent)` の `Err` を「親まるごと削除」と即断していたため、アクセス拒否 /
  一時ロック / NAS 切断で正当な行が消える事故が起き得る

これを以下の経路に再設計:

1. **favorite 境界チェック**: `changed_path` が `favorite_root` 配下でなければ no-op
2. **`changed_path.try_exists()` を唯一の削除判定にする** (`kind` はヒント / ログ用):
   - **`Ok(false)`** → ancestor chain を辿り、`favorite_root` 手前まで親を順に確認。
     `Ok(false)` で繋がる連鎖の **最も浅い missing 祖先** を `delete_subtree` の対象に
     (`new_top` 全部消えたなら `new_top` 自体を一発 prune)。
     `changed_path == favorite_root` で `Ok(false)` のときは `clear_for_favorite` で全消し
   - **`Ok(true)`** → `scan_start = next_write_stamp()` を **最初に** 取得 (post-scan
     prune が `changed_path` 自身を stale と誤判定しないため)。
     `changed_path != favorite_root` なら parent refresh
     (`upsert_children` で sibling 整合)。`is_dir()` なら `run_subtree_scan` で
     `changed_path` から再帰的に各フォルダ直下を `upsert_children`。scan が
     `SubtreeScanOutcome::Completed` の場合のみ `prune_stale_under_subtree` を呼び、
     fast delete → recreate (子孫が減る) ケースの stale 孫行を掃除する。
     `changed_path == favorite_root` のときは parent refresh を **skip**
     (`favorite_root.parent()` は favorite 配下外なので、そこを upsert すると sibling
     フォルダを fav の行として誤投入する事故になる)
   - **`Err(e)`** → アクセス拒否 / 一時ロック / NAS 切断などの曖昧状態。
     `crate::logger::log` に warn を残し、**破壊的 cleanup も再帰 upsert も
     一切走らせない**。次回 watcher イベント / Full の FS ↔ SQLite 差分で候補に戻る場合がある。
     同じ署名の Ok に対応する全文欠落は保証しない。捕捉した永続化失敗は pending へ進む。
     `skip_offline_change_scan` ON で初回 Full を省略した起動は拾い直さず、[今すぐ確認] で確認する

3. **subtree scan の不完全観測時は post-scan prune を skip**:
   `run_subtree_scan` は cancel / read_dir error / upsert error を `SubtreeScanOutcome::Cancelled`
   または `SubtreeScanOutcome::Errored` で返す。`Completed` 以外では `prune_stale_under_subtree`
   は実行されない (フル scan が `cancelled` 時に prune skip するのと同じポリシー)

`SearchIndexDb` 側の関連メソッド ([src/search_index_db.rs](../src/search_index_db.rs)):

- `delete_subtree(favorite_root, root_path)`: `root_path` 自身と配下を `favorite_root`
  スコープで一括削除。境界判定は `LIKE` を使わず `subtree_bounds()` ヘルパで構築した
  trailing-slash 付き prefix を `substr` 比較するので、path に `%` `_` 等の wildcard 文字が
  含まれていても誤削除されない。
- `prune_stale_under_subtree(favorite_root, root_path, cutoff)`: 同じ境界判定 +
  `updated_at < cutoff` を AND。subtree scope の stale 行のみ削除。`Completed` outcome の
  ときだけ呼ぶ (不完全観測で正当な行を消さないため)。

SMB / NAS では `ReadDirectoryChangesW` が発火しないケースがあるので、将来は
ポーリング fallback を足す想定 (§7.2)。現状は手動再構築ダイアログで代用。

### 4.6 ZIP 対応のスコープ

**ZIP は原則としてコンテナ索引 (Ctrl+S) で名前を探す。** 案 B1 への例外として、
保存済みの AI 説明文がある書庫・フォルダの本は、Ctrl+G にも本として載せる
(U17、[説明文計画 §21.15.3](local-vlm-caption-plan.md#21153-v2b-説明文のある本を索引と結果に出す))。

V2bの検証記録と未確認事項は説明文計画 §21.17 に集約する。ZIP内画像の対象範囲は従来どおり。

- ZIP/CBZ・RAR/CBR・7z/CB7・LZH/LHA とフォルダの本: `ai_caption.db` に
  `status = ok` の行がある場合だけ `Book` 候補を作る。走査・反映・watcherは共通の判定を使う。
  全件走査は `OwnedRange` 内の `ok` キーを一度に読み、workerでディレクトリを先に判定する。
  文書は名前と説明文・画像内の文字・検索語を持ち、種類は書庫が `Zip`、フォルダが `Folder`。
  説明文がない・失敗行だけの場合は載せず、既存の文書と `fts_meta` 行も消す。
  古い署名の `ok` 行は検索に残し、PDF/EPUBは説明文の有無によらず載せる。
- `GlobalHit` はSTOREDの種類を保持する。Flat/Drillでは本として項目化し、直接のフォルダ本は
  実フォルダを開く。Drillで検索の枝と同じパスなら枝を優先する。Aggregatedでは本を親フォルダの
  件数に含め、代表画像には新しい書庫・フォルダの結果を使わない (既存PDF/EPUB代表は維持)。
- 種類「書庫・フォルダの本」は `Zip` と `Folder` に絞る。「対応アーカイブを無視する」は
  検索開始時の `SearchScope` に捕捉し、RAR/7z/LZHを件数上限より前に除く。ZIP/CBZとフォルダは残す。
  表示種類・EPUB無視も保存済みの種類で判定するので、拡張子に見える名前のフォルダを除かない。
- MCP `search_items` も保存済みの種類から Archive / Folder を返す。検索対象から `AiCaption` を
  候補検索・後置照合とも除く既存境界は維持するため、本は名前で一致した場合に返す。
  非検索の `get_item_info` とライブラリ行も RAR/7z/LZH を Archive に分類する。
- ZIP 内画像: **どのモードでもメタ検索しない**。アイテム索引は ingest せず、
  Ctrl+F も ZIP 表示中はファイル名フィルタのみ (§5.2、同 §4.1.2)。ZIP は seek
  不可でエントリごとの伸張コストが高く、生成画像を ZIP 保管する需要も低いため。
- `fts_index` schema の `zip_entry` フィールドや `global_search_ui` の
  `split_zip_hit_path` / `build_drilled_zip_items` は将来 ZIP 内アイテム ingest を
  行う場合の足場として残してあるが、現状の経路からは到達しない。
- ZIP 内画像のメタ検索が必要になったら、walker の ZIP 内列挙 + ZIP 専用 ingest
  context を伴う独立した後続プロジェクトで扱う。

### 4.7 PDF 対応のスコープ

- PDF ファイル本体: ファイル名 + PDFium document info (Title / Author / Subject /
  Keywords) のみ。`pdf_meta_text` フィールドへ。
- **本文テキストは v1 で対象外**。OCR 付き PDF (マンガのルビ等) は 1 ページ数 KB
  規模で bigram 索引を肥大化させ、誤認識ノイズで偽ヒットが増える。opt-in で
  別 index (`pdf_fts_index/`) に分離する案は v1.x 以降に残す。

### 4.8 動画対応のスコープ

- 動画ファイル本体: ファイル名 + FFmpeg が読めるコンテナメタデータ (title /
  artist / URL / description / comment / chapter title 等) を `video_meta_text` へ。
- 動画タグ: 現行の mIV タグは `tags.db` 正本。旧 `<video.ext>.xmp` の
  旧 `dc:subject` タグの取込経路は撤去済みで、Ctrl+F / Ctrl+G の検索ソースにも含めない。
- フレーム内容 / 音声文字起こし / チャプター以外の本文抽出は対象外。動画再生や
  サムネイル抽出とは独立した低頻度のメタ読み取りだけを行う。

### 4.8.1 音声対応のスコープ

- 音声ファイル本体: 共通 `folder_tree::is_audio_ext` が認識する拡張子を対象に、
  ファイル名だけを `name` へ登録する。ID3 等の曲名・アーティスト・アルバム情報は将来機能。
- `kind` は既存の Tantivy `STRING | STORED` フィールドへ `audio` を追加するだけで、schema は
  変わらない。`INDEX_VERSION` は bump せず、既存ユーザーの音声は次回 supervisor 初期 scan の
  FS ↔ SQLite 差分で「FS にあり DB になし」として自然に追加される。
- watcher 差分も同じ共通拡張子判定を使い、新規追加・rename・更新を `CandidateKind::Audio` として
  ingest する。結果は Flat / DrilledInto の共通 materialize で `GridItem::Audio` へ変換する。

### 4.9 タグ書き込みと旧タグ移行

[tag_write_worker.rs](../src/tag_write_worker.rs) は UI からの Toggle / Add / Remove /
Clear 要求を serial に処理し、`tags.db` だけを更新する。通常タグ操作では XMP /
Tantivy / Ctrl+S 名前索引へ投影しないため、全文検索 commit 待ちや stale snapshot
競合は発生しない。

旧 `dc:subject` 由来の Tantivy STORED `tags` を起動時に `tags.db` へ一括コピーする
処理は、2026-10-06の利用者決定で専用readerとともに撤去済み。v1.4.0以降で取り込み済みの
catalogは保持し、v1.0〜v1.3から直接更新する旧タグは取り込まない。ファイルXMPも変更しない。
既存の `tag_meta.legacy_tantivy_imported` / `tag_item_state.source='tantivy_migration'` は
歴史値として保持し、markerの読取・書換・削除は行わない。

フォルダ表示時に未索引ファイルのXMP `dc:subject`を読む自動seedは、v1.0救済終了について
2026-09-12に利用者了承を得て撤去した。手動の「旧XMPタグを取り込む／取り込んで削除」も
2026-08-30に撤去済みであり、未移行のXMP `#` タグを新たに `tags.db` へ取り込む経路はない。
既存の `item_tags` / `tag_item_state`（`source='xmp_legacy'`を含む）は走査・削除せず保持する。
一般XMP metadata、rating、非`#`の `dc:subject` を扱う現役機能には影響しない。

### 4.10 外部メタデータサイドカー (画像のみ、INDEX_VERSION=8)

画像と **同名のサイドカーファイル** (`<画像名>.json` / `<画像名>.txt`) の内容を、**読み取り専用の
フリーテキスト** として `sidecar_text` フィールドへ索引する。詳細設計は
[sidecar-metadata-ingest.md](sidecar-metadata-ingest.md)。

- **mIV タグ (`tags`, `#xxx`) とは別系統**。サイドカーからタグ抽出はせず、`#` も付けない。
  検索対象フィルタの「サイドカー」(`SourceKind::Sidecar`) と「タグ」(`SourceKind::Tags`) は独立。
- **抽出**: JSON は再帰してリーフ **値のみ** 連結 (キー名は索引しない)。TXT は全文。
  `external_metadata::read_search_text` → `normalize_for_match` → `ingest_text` step 5。
- **検出**: `<full>.json` → `<full>.txt` → `<stem>.json` → `<stem>.txt` の優先順位で最初の 1 つ。
  サイズ上限 2MB、連結上限 256KB、壊れ JSON は空に倒す。
- **差分検出**: 土台の一覧と索引の supervisor は画像候補の **差分用署名** に
  `diff_mtime = max(画像 mtime, サイドカー mtime)` と
  `diff_size = 画像 size + サイドカー fingerprint` (ファイル名 + size の安定ハッシュ、無しは 0) を
  織り込む (`CandidateFile.diff_mtime` / `diff_size`)。これでサイドカーの追加・編集・削除に加え、
  優先順位プローブの結果が別ファイルに変わったケース (同 mtime/size でも) も FS ↔ SQLite 差分で検出される。
  Tantivy doc の `mtime` は画像本体のまま (日付ソートがサイドカー編集時刻に引きずられない)。
- **監視追従**: `.json`/`.txt` の変更イベントは `indexer_supervisor::apply_single_change` が
  `external_metadata::images_for_sidecar` で兄弟画像へ逆引きして再 ingest に変換する
  (Remove なら `sidecar_text` がクリアされる)。
- **Ctrl+F**: `run_metadata_search` の Pass 2 で FS 画像のみ on-demand 読みして hay に含める。
- **設定**: 専用 ON/OFF は持たない。アイテム索引 (`auto_index_metadata`) に追従し、OFF 化は
  `purge_favorite_metadata` で `sidecar_text` ごと消える。
- **動画 / ZIP 内 / PDF ページは対象外** (動画は既存 `.xmp` サイドカーの mIV タグ経路を維持)。

### 4.11 AI 生成メタデータと保存済み AI 説明文 (INDEX_VERSION=11)

2026-11-04 受入 D: 同じ未公開の版11に、Tantivyの`display_path`（STOREDのみ）を含める。
`IndexDoc.path`・Tantivyの`path` term・`fts_meta`・caption DBの照合キーは従来どおり正規化する。
`display_path`は`CandidateFile.abs_path`の元の大小文字を保存し、`search_page`はこの値を
表示/open用の結果pathとして返す。名前・メタ情報の正規化、検索条件、照合キーは変えない。
必須STORED fieldのschema検査にも加え、開発途中の旧版11は既存の共通ownerで再構築する。
版12・移行処理・UIでのstatや文字列の大小文字推測は追加しない。

watcher・サイドカー逆引き・caption reflection（画像・PDF/EPUBも含む）は、共通の
`build_candidate_from_path`がworker操作所有の`ExistingPathCasingCache`で実在する
同じ論理pathの表記を復元する。通知やsidecar stemの表記を実ファイルの表記とみなさない。
通常FS列挙は実pathを保持し、caption DBのkeyから候補を作るFullの本追加は一覧との比較の側で復元する。
再レビュー追補: Windowsは`canonicalize`を使わず、各logical componentの名前を
`FindFirstFileW`のexact probeで得る。directory symlink/junction aliasをリンク先へ置換しない。
成功prefixのexact PathBufを最大4096件cacheし、watch 1イベント・caption反映500件・
Fullの本追加500件ごとにfreshにする。タグ/評価一覧・Remoteタグもworker/requestの寿命で共有する。
共有親の解決後は未解決leafにつきexact probe 1回、同じpathはcache hitとなる。
directory全列挙を追加せず、OS内部の所要時間がO(1)とは保証しない。UI同期I/Oは追加しない。
case-sensitive directoryの既存救済、8.3等のlogical identity、照合keyは変えない。
Flat/DrillのGridItem・開く操作は結果pathを保持し、履歴・ブックマークへ渡す元pathも
そこから導く。キーを作る境界だけがnormalizeする。旧ZIP memberの比較もkeyへ正規化する。
集約の`containers`は正規化した親pathをキー、`ContainerHit.path`を表示/open用の値として
分離する。mtime完了も同じキーへ適用する。Drillの包含・相対位置・直下子の集約・件数・
DFS・戻る/次の本・facet帰路は、正規化キーで同一性とcomponent境界を確認し、
表示用pathのcomponentから相対部分を取り出す。大小文字や区切りだけが異なる同じ場所を
別の集約へ分けたり、Drillの対象から落としたりしない。I/Oは追加しない。
`acceptance_d_display_spellings_share_container_and_drill_keys`は同じ場所の大小文字違いを
混在させ、集約2件・Drill3行・子の件数2件・ページ2件・DFS2箇所を検査する。
`acceptance_d_search_preserves_physical_path_casing_for_scan_and_reflection`が、実ファイルの
画像・フォルダ本・説明文のあるZIP本をFullとcaption反映の両方で検索する。
`acceptance_d_sidecar_watch_preserves_physical_path_casing`は大小文字の異なるfull形式の
サイドカー追加・削除と画像の小文字通知から再投入し、検索結果の元の表記を検査する。

版の履歴:
- **10**: 生成前テンプレートを検索へ入れない typed provenance による再構築。
- **11**: `ai_caption_text` (bigram + STORED) を追加。`SourceKind::AiCaption`・
  `PerSourceText`・必須 schema 検査を揃え、既存の共通再構築 owner で索引を全件作り直す。
  再構築中は Ctrl+G の結果が一時的に欠ける。

`ai_caption.db` の `status = ok` の行を `ingest_text::caption_search_text` で
説明文・画像内の文字・検索語の空白区切りへまとめ、他のソースと同じ正規化を行う。
作成時と署名が違う古い説明文も検索対象に残す。モデルの有無は表示・検索に影響しない。
保存元 DB の更新・削除・キー移行を索引へ反映する所有境界は §4.1、Ctrl+F は §5.2 を参照。
MCP `search_items` は `AiCaption` / `Transcript` の各許可がOFFなら、そのソースをqueryと後置絞り込みの両方から除外する。

PNG の tEXt/iTXt/zTXt と JPEG/JFIF の EXIF UserComment に埋め込まれた生成メタデータを
`png_prompt_text` フィールドへ正規化して入れる。実装は
[png_metadata.rs](../src/png_metadata.rs) に集約し、メタデータパネル、Ctrl+F、Ctrl+G
の 3 経路で同じ判別器を使う。

- `prompt` が JSON object の場合は ComfyUI として扱う。
- ComfyUI の KSampler topology は positive / negative を別々に辿る。CLIPTextEncode の直接 literal と、
  fixture で契約を固定した `PrimitiveNode.value` / output 0 だけを解決済みプロンプトにする。
  変換ノード経由の文字列は出所付きの未解決入力として保持し、メタデータパネルでは既定閉じの
  「未解決の入力」に表示する。任意ノードの `populated_text` 等をキー名だけで解決済みにしない。
- 検索本文は解決済み positive を優先する。無い場合は同居する A1111 形式 `parameters` の positive
  だけを代替にし、それも無い場合だけ、8 KiB / 64 行以内でテンプレート構文を含まない未解決 positive
  を検索へ採用する。`{word}` と `(word:1.2)` は強調表現として残し、`{a|b}` と `__name__` は除外する。
  Negative は検索へ入れず、topology 外の link は収集しない。
- ComfyUI と認識したファイルの `parameters` は parse 成否にかかわらず consumed とし、生チャンクや
  Negative が後段から再混入しないようにする。未消費チャンクも 1 chunk 16 KiB を超えたら索引しない。
- `parameters` が JSON object の場合は SwarmUI / Fooocus 系などの生成メタデータとして
  先に分岐し、未知の生成 JSON は生 JSON をプロンプト扱いしない。
- NovelAI は `Description` 分岐より前に判別し、`Comment.uc` などの Negative を
  検索対象へ戻さない。
- JPEG/JFIF の EXIF UserComment が AI 生成メタデータとして解釈できた場合は、
  `exif_text` 側から UserComment を除外して二重取り込みと Negative 混入を避ける。
- 検索テキスト構築は静的な AI キー一覧ではなく、判別器が実際に消費したキー
  (`consumed_keys`) を素通し除外に使う。新フォーマット追加時のキー追加漏れで
  Negative が混入する事故を防ぐため。
- path / bytes / メタデータパネル / Ctrl+F / Ctrl+G は `detect_and_parse_outcome` を共通境界にする。
  PNG の path scanner は IDAT payload を seek して後置 text chunk も読む。
  ingest も同じ path reader を使い、全体読みを行わず後置 text を保持する (§4.1)。
- ingest は perf log 有効時、文書ごとの `stored_text_bytes` event に STORED 原文の総 byte 数と
  `png_prompt_bytes` を記録する。巨大テンプレートが索引へ残っていないことを再索引後に確認できる。

---

### 4.12 保存済み文字起こしと派生テキストの反映（INDEX_VERSION=12）

`SourceKind::Transcript`（表示名「文字起こし」）と `transcript_text`（bigram + STORED）を追加した。
「すべての対象」にも含める。動画・音声のingest workerが `transcript.db` のstatus=okの区間本文を
空白で結び、他の原文と同じ正規化をして保存する。署名・設定版が古い行も検索対象、failed・行なしは空とする。
v11からの初回起動は既存のversion gateで管理行とTantivyを作り直し、scan markerも消して全件走査する。

反映の正本は `derived_text` と `STORES`。descriptorの `derived_text` が索引通知、`display_cache` が表示の失効を決め、
DB名の条件分岐は増やさない。metadata transferの変更集計も同じdescriptor一覧を使う。
共通のAtomicU64とsupervisorごとのseenを保ち、起動・全件走査後・通知時に同じ反映処理で両ストアを巡回する。
各ストアの `indexed=0` と削除印を所有範囲で読み、再ingestとcommit/reload後に読んだkey/revだけをackする。
説明文の本候補解決・ピンだけの表示失効・reader公開前のack禁止は維持する。

Ctrl+Fは現在地の背景workerで同じストア一覧・本文変換を使う。文字起こしはFS上のVideo/Audioだけに加え、
ファイル名とのAND・除外語も同じ照合で判定する。UIでDBを開かず、検索のための音声復号もしない。
MCP `search_items` はadmission snapshotのai_captions/transcriptsが許すソースだけを候補収集と最終照合へ渡す。
文字起こしで当たっても通常のItemで返し、IPC型と版は変えない。
ingestの `derived_text_read` perf eventにはストア・本文byte数・読取時間・成否を記録する。

## 5. クエリ実行パス

### 5.1 Ctrl+S — コンテナ (フォルダ / ZIP / PDF) 名検索

```
UI (render_favsearch_bar)
  → execute_favsearch (spawn worker thread)
    → SearchIndexDb::search_with_epub(query, favorite_roots, kind, mode, include_epub)
         SQL: SELECT ... FROM entries WHERE
              include 群を mode に応じて AND / OR 結合した LIKE
              AND exclude 群の NOT LIKE
              AND favorite_root IN (...)
              AND 種別フィルタ:
                  kind=Some(k) なら kind = ?
                  kind=None    なら kind <> VideoFile
              AND EPUB を無視する場合は PdfFile の .epub パスを除外
         ORDER BY display_name LIMIT 5000
  → poll_favsearch が結果を受け取り GridItem::Folder/ZipFile/PdfFile に展開
```

- `kind` 引数は Ctrl+S バーの「種別」ドロップダウン (すべて / フォルダ / ZIP / PDF)。
- 動画はコンテナ索引の対象外 (§4.4)。`kind=None` ("すべて") でもクエリ側で
  `VideoFile` を弾くので、旧バージョン由来の VideoFile 行が残っていても結果に出ない。
- バインド順は include → exclude → favorite_roots → kind。

§1.708 / §1.1032: 入力変更は §1.8 の予約へ渡し、Enterは待たずに検索確定と結果一覧への移動として受け取る。
一時/常設欄とfocus予約中の入力は共通Submit ownerへ渡す。確定した同viewportのegui/native Enterを
同時消費して、TextEditのfocus解放後に同じbackend frameのlayout再passでGridOpenSelectedへ漏らさない。
TextInput ownerが所有した同viewportのnative入力群は同時に終端し、R等の文字・clipboard・native-onlyキーも
再passでgridへ再所属させない。非text ownerのボタンはEnterだけを消費し、兄弟viewportと次frameは維持する。
一時欄のfocus_requestも既存Main shortcut scopeのPendingFocus ownerへ純投影し、一般S3 gateを変更しない。
RootでもMainWindow/Fullscreen viewer中は未表示のMain予約を投影せず、Submitも受け付けない。
既存surface判定を共用し、DetachedWindowでMainが使える場合の予約は維持する。
同queryでも子表示からSubmitすれば、既存navigationを退役させてroot結果へ戻す。
2026-11-05追補: 検索結果の物理child採用・G hit-only drill採用・direct viewer新規入場は、
発行元の入力focus予約だけを成功境界で終端する。検索session/query/draft/accepted datasetは保持し、
Submitのegui/native入力消費を呼ばない。Metadata/Everything共用latchは現在のedit owner一致時だけ
終端し、typed予約はROOT＋発行元widget IDを照合する。他widget/viewport/別contextの予約は保持する。
同routeの後着batch/再投影や既存viewerのページ移動では、新しく発行した入力予約を終了しない。
子で再び入力を開いた明示Submitの仕様、失敗/取消/stale時の元入力は維持する。
F/G/Tの確定も同じ所有規則を使い、IME/他widget focus・予約を優先する。

Tantivy は通さない。SQLite LIKE の方が対象件数 (フォルダ構造の粒度) に対して
速く、実装もシンプル。

### 5.2 Ctrl+F — 現在地フィルタ (現グリッドの表示中アイテムのみ)

§1.705（2026-11-04利用者決定）: Ctrl+F中は空のバーも含めて履歴の←/→・Alt+←/→を許可する。
場所▼・ツリーと同じ一覧採用境界で絞り込みを終了し、行き先の全件を表示する。
Local欄に実focusがある場合も、一時/常設欄の既知widgetから限定permitを発行し、
既存History KeyActionの実効Alt（Ctrlなし）chordだけを受理する。IME・文字編集用割当は入力欄を優先する。
履歴入力の受付と表示は`history_nav_availability()`へ集約し、Ctrl+G/S/T・EverythingとSnapshotは
従来どおり拒否する。キー・ring/gamepadの拒否にはInfo、ボタンにはdisabled tooltipで理由を示す。
2026-11-05追補: 履歴Replayの成功採用後は、Smartのparked Visible rootをmoveした場合も
Local filter/pending/編集予約を終了し、filterを外した場合だけ可視列と色scopeを再投影する。
通常の親戻り・検索closeのRestore・SameLocation再prepareはこの履歴規則に含めない。
Ctrl+↑↓/兄弟移動、親移動、A/B切替は検索内の専用経路や作業場所所有にも関わるため、
今回の履歴仕様変更に含めず既存仕様を維持する（判断はbacklog §1.705）。

§1.706: タイトルは`TopLevelGridSurface`の網羅matchで場所を選び、Ctrl+S/T/G・Everythingは
アドレス欄と同じ純粋なlocation labelを使う。アドレス欄の編集中draftをタイトルへ流さない。
新しいsurfaceにはタイトルの分岐も必要となる。

2026-11-04 受入 A: 一覧全体を採用する `install_loading_items_inner` は、旧一覧の
`search_filter`・origin・未完了検索を終了してから `rebuild_visible_indices` を行う。
入力の固定表示／終了時消去の規則は維持する。実フォルダ（履歴・再読込を含む）、
PDF/EPUB、書庫初回、検索結果はこの境界を共有する。ZIP内階層、検索の再投影、
Collection の別入口も解除後に可視列を作り、snapshot復帰は対応するitemsとfilterを対で戻す。
独立レビュー追補: 終了順序だけで十分として世代を見送った判断を撤回する。
Collection再採用で未完了要求が残る経路があり、入口ごとのcancel網羅に依存していた。
`LocalSearchRequest`が提出済み条件と一覧identity（viewer context ID＋既存items_generation）を
一体で所有し、workerの結果にも同じ要求を添える。`poll_search`は現在のidentityとの一致を
確認してからXMP・filter・cursorを変更し、不一致の要求と結果を破棄する。
Collection再採用は旧要求を終了し、新しい一覧の採用完了後に同じ提出済み条件で再検索する。
未提出の入力欄を条件として採用しない。新たな世代カウンタやpending状態は追加しない。
確定済みfilterの同一項目への明示remap・itemsとfilterを対で戻すsnapshotの契約は維持する。
回帰: `acceptance_a_list_replacement_retires_local_filter_before_visibility`。

再レビュー追補: 提出済みのquery/target/AND・ORを所有するのは不変な
`LocalSearchSubmission`のみ。製品での生成は`execute_search`の1か所に集約する。
pending/result/filter/一覧採用intentは同じArcを運び、入力欄の`search_query`と混ぜない。
`LocalSearchReplay`はそのArc（未提出ならNone）と表示用draftを分けた一時handoffである。
Smart prepare開始時の検索取消・String捕捉を撤去し、旧一覧が可視な間は検索を維持する。
再prepare/reject判定を通過した実採用直前にpending/filterと最新draftを捕捉し、
一覧installerで旧要求を終了してから再実行する。staged Refreshも同じ条件で捕捉し、
別SmartへのDirect入場は旧Localを引き継がない。close済みの欄は再開しない。
準備中の編集だけなら旧条件、Enterなら新しい条件を採用する。pinned draftは現在値を維持する。

再実行入口の全監査（HEAD `a53adaeaf`）:

| 経路 | 捕捉・再適用の扱い |
| --- | --- |
| Smart sort/metadata prepare | 旧draft代入3か所と早期cancelを廃止し、採用直前のtyped replayへ統一 |
| Smart staged Refresh / Localを開いたままのSmart復帰 | 検証済み採用の直前でcapture。既存open-onlyは未提出として扱う |
| サブ展開install | draftだけの捕捉をtyped replayへ置換 |
| 非物理Folder reload分岐 | draftだけの捕捉をtyped replayへ置換。現行の物理判定・早期returnでは到達しない分岐も監査対象に含めた |
| 物理reload（履歴・F5等のRefreshList） | 既存StartupListIntentのArcとsearch_draft分離を維持 |
| ZIP pin更新 | 既存filterを保持し、pendingの提出済みArcを再実行 |
| 閲覧履歴hydration | 採用前に提出済みArcを捕捉して再実行 |
| Collection再採用 | pendingの提出済みArcを再実行、確定filterはstable entry IDでremap |

製品の条件生成は修正前2か所→修正後1か所。明示受付は固定欄Submit、通常欄Enter、
検索対象変更、AND/OR変更の4入口で、従来の受付仕様を維持する。
旧draft再生成helperの製品呼出しは明示submit 1＋自動2で、helperを廃止した。
Smartのdraft→再適用String代入3か所と空String sentinelも廃止し、
snapshotのlabel/draft保存（実行を伴わない）と提出済みfilterの対応復元は維持する。
回帰は`review2_a_smart_sort_captures_submitted_conditions_from_the_sort_entry`が実sort入口から
完成・pending・未提出・固定/非固定・準備中Enter/close・再prepare・staged Refreshを通し、
`review2_a_subfolder_install_reuses_submission_and_keeps_unsubmitted_draft`が実install入口を通す。

受入 E: PDF/EPUBのページ内は従来どおり現在地フィルタ対象外。
`pinned_search_availability(Local)`をmenu・固定欄・shortcutで共有し、menuはdisabled tooltip、
既存`GlobalLocalSearch`の発火は理由をInfo通知する。空に見えるbarを開いて即閉じる導線をなくす。

```
UI (render_search_bar)
  → run_metadata_search(tokens, items, xmp_cache, fts_meta, pdf_passwords,
                        target, mode, cancel)
    worker で readonly CaptionDb を 1 回開き、対象項目の ok 行を HashMap へ読む
       (AiCaption を対象に含むとき。Image / Folder / ZipFile / ConvertibleArchive / PdfFile)
    Pass 1 (構造アイテム + ZIP 内画像、名前照合中心):
       - Folder / ZipFile / ConvertibleArchive … ファイル名 (basename) + 保存済み AI 説明
       - PdfFile … まずファイル名 + 保存済み AI 説明、必要なら PDF document info も見る
         (target が PDF メタを含むとき。get_document_info の IPC、
          保存済みパスワードは pdf_passwords から、PDF 境界でのみ cancel)
       - ZipImage … ファイル名のみ (ZIP を開いてメタを読む経路は持たない)
    Pass 2 (Image / Video、on-demand メタ):
       - Image は保存済み AI 説明も同じ combined hay に含める
       - target に応じて必要なメタだけ読む (PNG tEXt / JPEG EXIF UserComment AI メタ / EXIF / XMP /
         動画コンテナメタ / dc:subject)
       - 専用 `rayon::ThreadPool` の 8 並列。背景索引用 `ActivityGate` には載せない
       - XMP cache miss は正規化 path ごとの `OnceLock` で 1 回だけ読み、
         同じ path が items に重複しても addition は 1 key だけ返す
    → 検索中は item 単位の done/total を SearchPending の atomic snapshot に反映
    → 合格 idx を HashSet<usize> に反映 (search_filter)
```

- **構造アイテムも一貫して絞り込む**: フォルダ / ZIP / 対応アーカイブ / PDF・EPUB も
  ファイル名と保存済みの AI 説明で判定し、PDF は document info も含める。
  「AI 説明」単独でも本が残る。EXIF 等、その項目が持たない次元だけの指定なら非表示になる。
  スマートフォルダ等の一覧でも同じ worker を通り、説明文を検索する。子や本の中身は走査しない。
  DB の open/SELECT は Pass 1 前に worker で完了し、Pass 2 の並列処理は文字列 snapshot だけを読む。
  開けない・読めないときはログを残し、その説明文なしで評価する。UI では DB を読まない。
- **PDF/EPUB のページ表示中は現在地フィルタ対象外** (`grid_is_pdf_pages`):
  メニューを無効化し、ツールチップに「本のページ表示中は現在地を絞り込めません」を示す。
  ショートカットは既存KeyAction経由で同じ理由を短く通知する。
  ページ一覧への移動時に既存の検索バーを閉じる処理も維持する。
- **ZIP 表示中は検索対象をファイル名に固定** (`grid_is_zip_entries`): ZIP 内
  画像のメタ検索は行わない (§4.6)。
- 検索中表示は処理済み item 数 / 総 item 数を出す。1 item 内のメタ読み取り中は、その item が完了するまで
  数字は進まない。
- **PNG の path/bytes 経路は同じ `Read + Seek` チャンク走査を使う**。path は
  `File`、ZIP 等の bytes は `Cursor<&[u8]>` を渡し、署名と各 chunk header、
  `tEXt` / `zTXt` / `iTXt` payload だけを読む。IDAT 等は payload + CRC を
  seek するため、IDAT 後方の text も拾いつつ画像データ本体を読まない。
- **JPEG EXIF は marker header だけを辿り、SOS/EOI 前の prefix を
  `rexif::parse_buffer` に渡す**。prefix 上限は 16 MiB。破損 marker / 上限超過は
  EXIF 無しとし、全体読みへ fallback しない。TIFF は任意 offset の IFD を保つため
  magic で明示分岐した全体読みを維持する。
- cancel は各 Pass 2 item の開始前に確認する。既に開始した最大 8 件は完了を待ち、
  そこまでの match を従来どおり部分結果として返す。
- 件数バッジは可視マッチ全体を「X/Y 件」で数える。
- フィルタが効いている元フォルダでは BS / Alt+↑ / アドレスバーの ⬆ による
  親移動を no-op / disabled にする。検索結果から子フォルダへ入った後は既存どおり
  `search_filter` が解除されるため、BS で元フォルダへ戻れる。

**インデックスを使わない理由**: 対象が表示中の数十〜数千件に限定されるので、
on-demand で必要なソースだけを読む方が (a) 検索漏れゼロ、(b)「今見えている
一覧」だけに閉じられる、(c) 実装が単純。重い読み取りは worker スレッド上で
行い、UI スレッドでは実行しない。詳細は
[search-container-item-redesign.md](search-container-item-redesign.md) §4.1。

`--perf-log` では `search.metadata_filter_done` を 1 検索 1 件記録する。
`pass1_ms` / `pass2_ms` / `total_ms`、`items_total` / `items_scanned` /
`pass2_items`、`pass2_file_reads`、`bytes_read`、`matches`、`cancelled` を
含む。FFmpeg が内部で読む正確なバイト数は取得できないため、該当件数は
`unmeasured_video_reads` に分離する。
`python scripts/analyze_perf.py <log> metadata-search` で検索ごとの値と中央値を表示できる。

### 5.3 Ctrl+G — グローバルメタ検索 (streaming)

```
UI (global_search_ui::render_global_search_bar)
  → IndexerManager::spawn_search(query, filters, mode)
    → global_search::run (別スレッド)

  [worker] スレッド内ループ:
    0. クエリ検証 (mode ごとの最小長、1 文字語拒否、NOT-only 禁止。§1.2)
    1. 正トークンを bigram 分解し build_bigram_and_query で BooleanQuery を構築
       - include: target フィールド (filename/exif/xmp_tweet/png_prompt/pdf_meta/video_meta/sidecar/ai_caption/transcript)
         ごとの OR を各トークンの子クエリにし、mode=AND なら top-level Must で、
         mode=OR なら Should 群を 1 Must にまとめる
       - favorite_id / kind は Must (exact term の OR)
    2. FtsIndex::searcher() で Searcher snapshot を固定 (ページング中の
       重複・抜け防止: commit が走っても snapshot は古い seg を見続ける)
    3. TopDocs::with_limit(PAGE_SIZE=500).and_offset(offset) をループ:
       a. Tantivy 候補 (path, addr, score) を取得
       b. EPUB を無視する場合は .epub パスを除外 (valid 件数には数えない)
       c. doc_text_for_target で同じ Tantivy snapshot から STORED 原文を引く
          (target で取り出すフィールドを切り替え)
       d. search_query::matches_with_mode で post-filter (phrase / NOT / AND/OR 判定)
       e. 1 candidate page ごとに Batch 送信 (path と累計 scanned / valid を streaming)。
          post-filter で全滅した page も空 Batch として進捗を送る
       f. 累計 valid_hits が HARD_MAX=10_000 到達で TruncatedAtMax 終了
       g. 候補使い切りで Complete、cancel で Cancelled
    4. Done 送信

  [UI] 毎フレーム:
    → worker は Batch / Done / Error の送信成功後、egui 非依存 callback で ROOT viewport を起こす
    → poll_global_search が try_recv ループで Batch を受信
    → 検索中は ActivityGate を bump し続け、背景インデクサの walker/ingest を
      次の処理単位で待機させる
    → push_grid_item_pending で items + thumbnails をセット拡張
    → rebuild_global_search_items が現在のビューに合わせて items を再構築:
        - Flat (一覧)      … 全ヒットを画像 / PDF / 動画として平坦に並べる
        - Aggregated (集約) … ContainerHit ごとに SearchContainer へ集計
        - DrilledInto       … 集約からコンテナを 1 つ開いた階層内絞込
      ビューは GlobalSearchState の drill / aggregate / aggregate_auto から
      導出される。ヒット数が閾値を超えると一覧 → 集約へ自動切替する
      (ユーザーが結果を操作した後はロックして勝手に切り替えない)。
    → 1 frame の drain 上限到達または rating lookup 後に event が残り得るときだけ即時 repaint。
      通常の待機中は worker wake を主経路とし、1 秒 backstop を毎 pass 再武装する
```

検索中はアドレス欄へヒット件数と累計確認件数を 3 桁区切りで表示し、結果が空の間は
グリッド中央にも `検索中… 412,000 件を確認 (ヒット 3 件)` の形で表示する。完了後は
確認件数を外し、従来どおり確定件数だけに戻す。候補総数の分母は実索引での事前 Count が
200 ms 以内と確認できていないため持たず、索引再構築を伴わない累計値だけを使う。

Ctrl+F / Ctrl+G 共通の `TARGET_CHOICES` は「AI 説明」を持ち、「すべての対象」にも含める。
MCP の `search_items` は `SearchTarget::Only(SourceKind::ALL から許可のない AiCaption / Transcript を除く)` を
`SearchScope.target` に捕捉し、同じ対象を bigram query と `doc_text_for_target` の後置絞り込みに使う。
説明文だけにある語で MCP の結果が増えたり、NOT 語で結果が減ったりしない。

検索結果はフォルダバー履歴の ←/→ 復帰対象にしない。検索は透明な一時オーバーレイであり、
検索中の移動は back/forward stack に記録せず、検索中は履歴ボタン自体を無効化する。
検索を抜けると `global_search.active = false` にしてクエリと結果 state を破棄し、検索前の
場所へ履歴を変更せず復帰する。したがって `search_results_synthetic_path()` を履歴から
ディスパッチして検索結果を再構築する経路は持たない。

**post-filter が必須な理由**: Tantivy の `NgramTokenizer` は token position を
常に 0 で吐く仕様。bigram だけでは phrase `"海辺 夕焼け"` と AND の連続部分一致を
正しく判別できず、偽陽性が出る。post-filter で `normalize_for_match` 済みの原文に
対して phrase / NOT / AND を再評価することで 偽陽性を 0 にする。NOT は
Tantivy に渡すと position=0 由来で誤判定するため **post-filter 側でだけ** 評価する。

---

## 6. 設計上の主要な選択理由

### 6.1 なぜ Tantivy + bigram (NgramTokenizer 2/2) か

| 選択肢 | 不採用の理由 |
| --- | --- |
| SQLite LIKE (Ctrl+S と同方式) | 大規模 (数十万件) では線形劣化。日本語の部分一致で index が効かない |
| SQLite FTS5 unicode61 | CJK を単語区切りできない |
| SQLite FTS5 trigram | 標準 trigram は CJK で 3 文字未満がヒットしない。書き込みも遅い |
| Tantivy + Lindera (形態素解析) | 辞書 13 MB 追加。AI プロンプトの英語混在や新語 (stable-diffusion, lora 等) を分割ミスする |
| **Tantivy + bigram (採用)** | 2 文字以上なら必ず拾える。AI 画像メタ / EXIF / タグなど未知語だらけのコーパスに強い |

副次効果として「1 文字検索は仕様上禁止 (bigram の最小単位)」がユーザ体感と一致する。

### 6.2 なぜ DB を 3 つに分けるか

| DB | 担当 | 分離の根拠 |
| --- | --- | --- |
| `search_index.db` | Ctrl+S (フォルダ/ZIP/PDF/動画名) | 既存の手動 index 生成と互換。粒度が荒く SQLite LIKE で十分。書き込み先が SQLite 単独なので 複数 supervisor が真並列で動ける |
| `fts_index/` (Tantivy) | bigram 候補絞り込み + 検索原文 (`*_text` STORED) | Lucene 系 segment 構造。bigram 索引 + post-filter 用原文を集約することでクエリ経路から SQLite を外している |
| `fts_meta.db` (SQLite) | ファイル管理メタ (path / mtime / size / status=Ok\|Failed / index_generation) | 一覧との差分の lookup と inventory。Ok は全文文書の現存証明ではない。起動時 reconciliation で Failed 行を整理し、続く比較で取り込み直す |

検索原文を Tantivy に集約しているのは、Ctrl+G の post-filter ループから SQLite SELECT を
外して Mutex contention を消すため (INDEX_VERSION=6)。`fts_meta.db` を完全廃止しないのは、
ファイル単位の差分検出 (一覧との照合) と起動時 reconciliation で SQL の集合演算を
使えると実装が単純になるから。

### 6.3 なぜ Tantivy First 書き込み順序 (§4.2) か

fts_meta.db と Tantivy の書き込みは別ストレージなので、片方だけ成功してクラッシュ
すると検索結果に古い doc が残る or 正しい doc が出ないケースが発生する。
INDEX_VERSION=6 は **Tantivy commit + reader reload 成功後にだけ SQLite を更新する**
(Tantivy First) ことで、新規 Ok の先行公開を防ぐ。既存 Ok の更新・削除時に古い行と全文文書が
不一致になる failure window は残るため、捕捉した永続化失敗は共通 reporter の pending へ進む。
一覧との比較は「一覧にあり + DB なし」や署名差を再 ingest するが、同じ署名の Ok に対応する全文欠落を
保証付きで検出する経路ではない。Tantivy commit は fsync を伴い高コストなので、
100 件 / 5 秒のバッチ境界で commit し、その境界で SQLite を upsert / delete する。

### 6.4 なぜ Searcher snapshot を固定するか

Ctrl+G は `TopDocs::with_limit(500).and_offset(offset)` でページングするので、
ループ中に ingest worker が commit して `IndexReader` が reload すると、同じ doc が
2 ページ目に再出現したり 逆に飛ばされたりする。ワーカー開始時に 1 つの
`Searcher` を固定してループ全体を同じ snapshot で処理することでこれを回避する。
代償として「検索中に追加された doc はその検索結果に出ない」が、次の入力 /
filter 変更で再クエリされれば反映されるので実用上問題ない。

### 6.5 なぜ FavoriteEntry に UUID を持たせるか

お気に入りの path を DB キーにすると、表示名変更・ドライブ文字付替え・ZIP 内
エントリ正規化で lookup が空振りする事故が起きる。`FavoriteEntry.id: Uuid`
(serde で欠落していれば起動時に v4 発行 + settings.json 書き戻し) を Tantivy /
fts_meta.db の `favorite_id` に使うことで、表示名変更は index 保持のまま通せる。

root path 変更 (別ディレクトリへの付替え) は別扱い: 旧 path の全 doc を
Tantivy delete + SQLite delete してから新 path の場所を 1 回歩いて入れ直す (一括 path
更新はパス正規化 / ZIP 境界の事故が多いので採らない)。お気に入り編集
ダイアログで path 変更時に確認を出す。

### 6.6 なぜ名前索引とメタ索引を別 Supervisor にするか

| 観点 | 名前索引 | メタ索引 |
| --- | --- | --- |
| 書き込み先 | SQLite 単独 | SQLite + Tantivy (二段) |
| 処理量 / 粒度 | フォルダ単位 (数百〜数千) | 画像単位 (数万〜数十万) |
| Tantivy writer 制約 | なし | Index あたり 1 本 |
| 並列度 | 複数お気に入りで真並列 | writer Mutex を共有するので serialize |
| メンテ頻度 | upsert_children (INSERT OR REPLACE) で即反映 | バッチ commit 必須 |

性質が大きく違うので分離。Ctrl+S だけ使うユーザ (メタ索引 OFF) は軽量な
`NameIndexSupervisor` だけが常駐する。

### 6.7 なぜ `GlobalIoSemaphore` を挟むか

PDF ワーカー 3 本 / サムネイルワーカー / インデクサ (walker + ingest) が
同時に HDD をシークすると UI スクロールが 1 秒級につまる。全 I/O 経路を
優先度付き semaphore に通し、High (UI 表示中) > Normal (PDF / サムネ背景) >
Low (インデクサ) の優先順で permit を配る。

飢餓ポリシーは「UI 応答性最優先」に振っている: ユーザがアクティブに操作して
いる間 Low は止まる。アイドル時 (入力なし数秒) に Low が進む。`AC 電源時のみ
インデックス` 設定で補強。

Ctrl+G の query worker は Tantivy 読み取りなので writer 優先キューには乗らない。
ただし UI からの検索はインタラクティブ操作なので、検索中は App 側が
`ActivityGate` を継続的に bump し、背景インデクサを walker/ingest の次 checkpoint
で待たせる。これにより「入力後 1 秒でインデクサが再開し、初回ヒット表示と競合する」
揺れを抑える。

### 6.8 なぜ `try_lock + sleep` を使わないか

過去に PDF ワーカープールでこのパターンを使っていて、Critical 要求が 10 秒
ブロックされる飢餓事故が発生した。Mutex 待ち中に fresh arrival が割り込んで
Mutex を横取りし、先に待ち始めたスレッドが秒単位で待たされる。

代わりに `Mutex + Condvar で保護した優先度キュー + 専用ディスパッチャ` 構造を
使う。実装テンプレは [pdf_loader.rs](../src/pdf_loader.rs) の
`PdfWorkerPool` / `run_dispatcher`、[io_semaphore.rs](../src/io_semaphore.rs)。
詳細は [async-architecture.md §5.5](async-architecture.md)。

### 6.9 旧タグが `dc:subject` + `#プレフィックス` だった理由

| 選択肢 | 不採用の理由 |
| --- | --- |
| 独自 XMP 名前空間 | 他ソフト (Lightroom / Bridge / Windows Explorer) から見えない |
| Exif XPKeywords | JPEG / TIFF 限定。PNG / WebP で使えない |
| `dc:subject` に素の文字列 | 他ソフト由来のタグと mIV 独自タグが区別できず、一括削除で他ソフトのデータを壊す |
| **`dc:subject` に `#xxx` (採用)** | 業界標準プロパティで他ソフトからも見える。`#` で mIV 管理タグを識別し他ソフト由来を保護 |

現行仕様では通常タグは `tags.db` 正本で、`dc:subject` への書き込みや Ctrl+G
検索投影は行わない。旧タグの取込経路もすべて撤去済みで、この節はv1.0当時の背景メモ。

詳細は [archive/search-metadata/tag-feature.md](archive/search-metadata/tag-feature.md) 参照。

---

## 7. キャンセル・I/O 規約

### 7.1 キャンセルシグナル

| 対象 | 発火元 | シグナル |
| --- | --- | --- |
| Ctrl+G ワーカー | UI (閲覧外の入力変更 / 明示確定 / バー閉じ / folder 切替。閲覧中の下書き編集は除く) | `GlobalSearchHandle.cancel: Arc<AtomicBool>`。Handle drop でも自動で立つ |
| Ctrl+F ワーカー | UI (同上) | `SearchPending.cancel` |
| Ctrl+S ワーカー | UI (閲覧外の入力変更 / 明示確定 / バー閉じ / 一覧置換の受付。閲覧中の下書き編集は除く) | `FavSearchPending.cancel` |
| IndexerSupervisor (全体) | `IndexerManager::sync_with_favorites` で auto_index_metadata=false に変更、または App drop | `SupervisorHandle.stop()` → cancel + watcher drop + thread join (最大 ~250ms) |
| NameIndexSupervisor | 同上 | 同構造 |
| Ingest / Walker 内部 | supervisor cancel | 各ループの checkpoint で `Ordering::Relaxed` read |
| tag_write_worker | App drop | 送信側が `None` を送る + cancel |

#### Indexer固有の停止境界

IndexerSupervisorはevent受信直後にもcancelを再確認する。したがってStopとwatcher eventが
同時readyでもcancel後のeventをapplyしない。GlobalIoSemaphoreの待機と
FtsWriterDispatcherのbatch応答待ちは50msごとにcancel可能であり、現在実行中のOS I/Oや
Tantivy commit自体を強制中断はしない。そこで上位のIndexerManagerが全体4秒でjoinを打ち切り、
プロセス終了時間を有界にする二層構造とする。

### 7.2 I/O セマフォの優先度マップ

| 呼び出し元 | 優先度 | permit 数 |
| --- | --- | --- |
| UI スレッドのサムネ即時ロード / FS 読み取り | High | 無制限 (semaphore は通さない。UI は専用パス) |
| PDF ワーカー (critical) / サムネイル priority ジョブ | High | 多め |
| PDF ワーカー (normal) / サムネイル通常ジョブ | Normal | 中程度 |
| 名前索引 / ファイル一覧の走査 / メタ索引 ingest | Low | 速度プロファイルで 1 / 2 / 4 |

### 7.3 UI スレッドから禁止の同期 I/O

[ui-responsiveness.md §4](ui-responsiveness.md) のチェックリストを遵守する。
検索経路では特に:

- Tantivy `search()` → 必ず別スレッド (global_search::run)
- `fts_meta.db` の IN 句 SELECT → **例外的に Ctrl+F の同期経路で呼ぶ**:
  表示中 path 数が数千上限 + prepared statement なので実測 数 ms 程度
  (500 path で 9ms 程度)。数万超になったら worker 化を検討
- `notify::Watcher::new()` → 場所 worker・名前索引 supervisor の開始と、監視の張り直しのときのみ
- `std::fs::read_dir` → 場所 worker・名前索引 supervisor などの裏のスレッドのみ。UI からは呼ばない

### 7.4 検索ビュー切替時の戻り先所有権

§1.688: 場所ジャンプ（キー・リング・ジェスチャ・マウスボタン・ゲームパッド、場所リスト、場所▼の整理先を含む）は、
検索の有無によらず `AddressBarNav::LocationJump(LocationJumpTarget)` で運び、dispatch 時に ★固定・取得中 modal・
検索 3 owner の active を判定する。検索中なら `Direct(ExitTemporaryView)` の既存採用境界で成功時だけ
3 owner を `_without_restore` で閉じる。実フォルダ・本棚・ドライブ・ドライブ一覧・閲覧履歴・評価一覧で同じ契約を使う。
失敗・取消・stale は結果・選択・入力を保持する。終了時の pending 破棄で遅着完了の上書きを防ぎ、履歴には検索前の場所を残す。
追補 §9: ツールバーのお気に入り（ボタン列・ドロップダウン）とピン留め本も、検索 3 owner のどれかが active なら
同じ ExitTemporaryView の physical jump へ渡す。無効な行き先・scan 失敗・取消では検索結果と選択を保持する。
検索外は従来の Direct を使い、Ctrl+F の先閉じと既存の入力優先順位は維持する。
追補 §10: アドレス欄の Enter（空欄 → DriveList、「本棚」「本棚 > 名前」、解決したパス）は、
dispatch 時に検索 3 owner のどれかが active なら成功時終了の場所ジャンプへ渡す。
利用者によるフォルダペインのクリック・Enter・ゲームパッド操作は、受付時に検索が active なら
`ExitTemporaryView` の scan を使い、受付後の検索開始では既存の surface-switch 退役処理で取り消す。
検索外の Direct / DriveList / PaneNavigation と、内部の `start_folder_pane_open` の呼び出しは従来どおり。
成功後は検索 owner を閉じるので Esc で結果へは戻れず、履歴 Back は検索前の場所へ戻る。
失敗・取消・stale は結果と選択を保持する。
追補 §11 は §9・§10 で残した例外を改訂し、メニューバー・キー・リング・ジェスチャ・マウスボタン・
ゲームパッドのお気に入り（番号・前後移動・一覧）もツールバーと同じ受付・成功時終了へそろえる。
メニューバーの本棚は `LocationJumpTarget::BooksRoot` を使う。いずれも失敗・取消・stale では結果と選択を保ち、
検索外の挙動と入力優先順位は変えない。成功後の Esc は結果を復元せず、履歴 Back は検索前の場所へ戻る。
フォルダペインにフォーカスがある Enter は検索の有無によらずペインが消費し、一覧の結果を開かない。
アドレス欄で移れる親もないパス（存在しないドライブ等）を確定した場合は移動せず通知する。
存在しない子パスから既存の親へ移る従来の解決は維持し、その移動が成功したときだけ検索を終了する。
追補 §12: 検索中に保存済みの本・コレクションを明示して開く操作も成功時終了へそろえる。
本棚ルート、追加先の本/コレクション、管理順の番号・前後、ツールバーの固定項目、管理画面の「開く」を含み、
キー・メニュー・リング・ジェスチャ・マウスボタン・ゲームパッドの同等入口で同じ契約を使う。
成功後は検索を残した擬似子にせず通常の本/コレクション表示とし、履歴 Back は検索前の場所へ戻る。
失敗・取消・stale は結果と選択を保持し、検索外の挙動は維持する。検索結果の行を開くことや検索内の帰路は対象外。
`GlobalOpenFolder` / `FileOpenFolder` のダイアログからの移動も検索中だけ同じ明示 jump へ渡し、検索なしは旧 Direct を維持する。
saved-group の source は Plain の既存 lease と Search の受付時 `MainListNavigation` を一つの enum で所有する。
Search は `ExitTemporaryView`・source proof・switch sequence を本/collection の prepare と成功採用まで輸送し、
poll/ready/adopt の照合で同じ表示の epoch-only stale も拒否する。Plain の cached collection open と loader は維持する。
検索内の子の要求を検証する route と、検索終了後の Back に記録する route は目的が異なる。
前者は捕捉した child route を維持し、後者は `Direct(ExitTemporaryView)` の成功採用時だけ元 location と一致する
return origin の非 empty な保存 route を使う。保存が無い/empty のときだけ元 location の root route を導く。
navigation の捕捉値を書き換えず、Plain/他 purpose の履歴規則を変えない。
Collection の新しい検索終了分岐は Snapshot owner 中には入らず、既存の Snapshot 退役順と fallback を優先する。
通常は Snapshot 開始時に live search が閉じるが、旧来の混在 state の残存フラグだけで Search 分岐を選ばない。
§12.3 改訂1 では、検索中の `ExitTemporaryView` の成功採用を「読み取りだけの current 照合・source 履歴捕捉 →
既存の出発 context 移譲 → main に残った context の検索退役・facet/rows/履歴採用」の順へそろえる。
移譲済みの事実は採用内の局所の型で installer へ渡し、二重移譲と採用中要求の取消を避ける。
Collection の採用直前 locked 検査で拒否された場合は移譲・検索退役・採用へ進まず、検索/rows/履歴を保持する。
bundle 所有の Metadata / Everything 等は移譲先に保持する。Ctrl+S / Ctrl+T の `favsearch` / `tag_view` owner と pending が
App 共有で bundle に無い点は既存の欠けとして今回未対応で、既存 Plain open との同等性を確認対象とする。
App field・bundle field・registry 本体・detached 述語・viewport は変更せず、検索なし/他 purpose と
Smart root の `Direct(Navigation)` の既存順序も維持する。実装・検証の証跡は設計書 §8.14、合意した範囲は §12.3 を参照。
§1.682 の Everything 一覧順移動は検索を閉じず、結果への帰路だけを成功採用した移動先行へ揃える。
両項目の詳細は [検索結果ナビゲーション設計](search-result-navigation-682-688-plan.md) を参照。

Ctrl+F / S / G / T、検索由来Snapshot、スマートフォルダは同じ最上位一覧を所有する。
これらを直接切り替える入口では、既存ビューを通常closeして元一覧を再構築してはならない。
`dismiss_*_without_restore` / `dismiss_snapshot_without_restore` / pending smartのoriginから
`TopLevelGridRestore`を取得し、次の検索またはsmartへ直接移譲する。これにより検索結果用synthetic
pathをsaved folderへ保存せず、smart / サブ展開の復元workerを開始直後にcancelする競合も防ぐ。
Ctrl+Fだけは一覧内filterなので、移譲されたcontextを復元し、非同期prepare中に入力された最新queryを
完成一覧へ再適用する。

戻り先は実フォルダに限らない。ドライブ一覧・閲覧履歴・レーティング一覧などのsynthetic pathは
`dispatch_synthetic_folder_history_target`と同じ専用経路で復元し、`load_folder`へ渡さない。
レーティング一覧はpathだけでは星数を表現できないため、`TopLevelGridRestore`が星数も保持する。
スマートフォルダはpathだけではroot / scoped drill、entry表示順、現在地、親stackを表現できないため、
`SmartFolderViewState`をそのまま保持する。検索・検索由来Snapshotを閉じると、開いていた子階層まで
同じsnapshotから復元する。詳細は [top-level-grid-view.md](top-level-grid-view.md) を参照。

---

## 8. テストと計装

### 8.1 統合テスト

- [tests/search_metadata_e2e.rs](../tests/search_metadata_e2e.rs) — メタ索引 E2E
  (PNG tEXt / AI メタ → ingest → Tantivy → post-filter、notify-rs での追加 / 削除 / rename 追従)
- [tests/search_name_e2e.rs](../tests/search_name_e2e.rs) — 名前索引 E2E
  (初期バルク + watcher による新規フォルダ / ZIP 追加 + 並列動作)
- [tests/common/mod.rs](../tests/common/mod.rs) — `FixtureRoot` / `start_indexer_at` /
  `wait_for_search_hits` 等のハーネス
  - native format の E2E は fixture 作成時に Susie を無効として一度だけ初期化する。
    アプリの `susie-init` を実行しない統合テストでも、走査指紋 / 未知拡張子の判定が
    本番用 `get_pool()` の 5 秒 fallback に依存しないようにする。各テストの DB、writer、
    I/O semaphore、activity gate は引き続き独立で、テストを直列化しない。
  - 初回待ちは `initial_scan_done` の terminal に加え typed な Full 成功を確認する。
    ingest flush は commit + reader reload を同期完了するので、成功した初回走査の後に
    reader の遅延 reload を待つ必要はない。watcher 更新は従来どおり非同期の反映を待つ。
    timeout には supervisor の有無、before-walk / walk-or-ingest、進捗・結果・診断、
    manager の再構成状態、Susie pool の有無、reader の可視件数を出す。
- `src/app.rs::phase_c_key_tests` — 検索バーの相互排他 (Ctrl+F/S/G が常に ≤1 active)
- `src/app/tests.rs::smart_folder_transition_tests` — 検索→検索、検索由来Snapshot→検索、
  pending smart→検索 / 別smartの`TopLevelGridRestore`移譲、Ctrl+F query再適用、ドライブ一覧・
  閲覧履歴・レーティング一覧（直接 / Snapshot経由）への検索終了時復元、スマートフォルダの
  scoped drill と検索 / Snapshot / 履歴の往復

進行中の Phase C (フルスタック egui_kittest ハーネス) は
[search-test-plan.md](search-test-plan.md) 参照。

### 8.2 ベンチマーク

- [docs/archive/search-metadata/search-bench-results.md](archive/search-metadata/search-bench-results.md) — Tantivy + bigram のプロトタイプ
  計測結果。50 万件 HARD_MAX 到達でも total 161ms、typical 10〜50ms、SQLite
  post-filter 500 件バッチ 9ms。

### 8.3 perf 計装

`--perf-log` で `perf_events.jsonl` を出力。検索 / インデクサ用の category は
`global_search` / `ingest` / `walker`。`scripts/analyze_perf.py` で解析。

お気に入りごとの `index/initial_scan_done` (`index_kind=fts`) には
`metadata_bytes_read` と `metadata_files_read` を含める。前者はその初回スキャンでの
XMP・AI・EXIF・先頭 2MB・外部 JSON/TXT サイドカーの計数 API の合計バイト数。
再読したバイトも足し、seek した範囲、属性取得、説明文 DB、FFmpeg / PDFium の I/O は含めない。
後者は 1 バイト以上の計数対象を読んだ ingest 候補数 (サイドカーを含めて候補 1 件につき 1)。
メタ無しでも実読込があれば数え、読込 0 の候補は数えない。初回走査省略時は両方 0。
初回フルスキャンの `apply` だけが対象で、説明文の反映待ち処理は含めない。
監視差分・手動再走査で初回値は更新せず、per-file イベントも追加しない。

---

## 9. 修正時のチェックリスト

1. **正規化の一貫性**: 新しい path lookup 経路を追加したら必ず `normalize_path`
   を通す (大文字小文字 / 区切り文字 / ZIP エントリ形式)。`normalize_for_match`
   (テキスト側) も同様。
2. **Tantivy writer は 1 本**: 新しい書き込み経路 (別 worker) を足すなら
   `FtsWriterDispatcher` を共有する。独自に `fts.writer()` を呼ぶと `LockBusy`
   で全 upsert が無効化される。
3. **Supervisor の drop 順序**: App drop 時は supervisor・場所 worker → FsWatcher → tempdir
   の順で閉じる。Windows で「使用中のファイルを削除できない」エラーを避ける。
4. **Tantivy First の書き込み順序を崩さない**: ingest の順序 (IndexDoc 構築 →
   Tantivy batch commit + reader reload → SQLite upsert_meta_ok / delete_paths) は順番入替・
   削減しない。永続化 failure は共通 reporter の log/通知/pendingへ接続する。
   Full は FS ↔ SQLite 差分なので全文欠落の万能修復ではない。runtime で wipe/reopen しない。
   再構築は SQLite reset/scan印 clear/pending durable → handle drop → wipe/create/open → pending clear の順。
5. **新しい SourceKind / IndexKind を追加するなら**: `fts_index::Fields` /
   `IndexDoc` / `fts_meta::files` テーブル / `PerSourceText` / UI の
   `TargetChoice` / `KIND_CHOICES` / `search_page` のすべてに反映する。
   `INDEX_VERSION` を bump して強制再構築。
6. **UI スレッド同期 I/O の新規追加**: [ui-responsiveness.md §4](ui-responsiveness.md)
   チェックリストを通す。特に notify-rs / Tantivy / 大量 fts_meta SELECT は
   worker 化を検討。
7. **ドキュメント同時更新**: モジュール追加 → `architecture-overview.md` の
   モジュール表 / 永続化ストア表。ワーカー追加 → `async-architecture.md` の
   ワーカー表。仕様変更 → `spec.md` と `htdocs/mimageviewer/manual/`。
   この `search-architecture.md` 自体もクエリ経路 / パイプラインが変わったら更新する。

---

## 10. 関連ドキュメント

| ドキュメント | 内容 |
| --- | --- |
| [archive/search-metadata/search-expansion-design.md](archive/search-metadata/search-expansion-design.md) | 個別の仕様選択の詳細 (Tantivy スキーマ設計、ZIP ingest の負荷制御、UI drill-down 集約ロジック、streaming プロトコル等) |
| [archive/search-metadata/tag-feature.md](archive/search-metadata/tag-feature.md) | タグ機能のデータモデル (XMP dc:subject 仕様) + UI フロー + 書き込みプロトコル |
| [archive/search-metadata/search-bench-results.md](archive/search-metadata/search-bench-results.md) | Tantivy + bigram のプロトタイプ計測結果 (50 万件規模まで) |
| [search-test-plan.md](search-test-plan.md) | 検索 / notify-rs / キー操作の自動テスト整備計画 (Phase A/B/C) |
| [architecture-overview.md](architecture-overview.md) | リポジトリ全体のモジュールマップ・永続化ストア一覧 |
| [async-architecture.md](async-architecture.md) | ワーカー一覧・キャンセル規約・`try_lock+sleep` 禁止パターン |
| [ui-responsiveness.md](ui-responsiveness.md) | UI スレッド同期 I/O のチェックリスト (新機能追加前に §4 を必ず見る) |
