# 仮想フォルダ (ZIP / RAR / PDF / EPUB) 処理

## 製本した本の画像・動画ページ (§1.1200 段階 1a・1b)

製本ルート直下の本は、中身の種類にかかわらず製本した本として分類する。直下の画像・動画を番号順に混在表示し、音声・サブフォルダ・対応アーカイブはページに含めない。
本では動画と画像の同名省略、横画像の動画サムネイル採用、アップスケール派生名の解釈を使わず、画像どうしの拡張子違いをまとめる設定は維持する。
入口と退出・トレイ復元は「画像を含む製本した本、または画像だけの通常フォルダ」の同じ資格で判定する。動画だけの本は一覧で開く。
動画の回転・再生・時刻のしおりは通常の動画と同じ。サイドカーの規則、標準への書き込みの制限 (BookPageFixed) と範囲の判定 (PageOverride) は画像に揃える。動画の色調補正と LUT は今までどおり全動画に共通で、ページ個別には保存しない。
番号の無い画像・動画は、既存の番号順の規則どおり番号付きの前に並ぶ。
一覧からの追加は画像と動画の混在を受け付け、動画は変換せず raw File としてコピーする。ループアニメーションの保存済み構成も元の場所にかかわらず引き継ぐが、draft は写さない。
画像のスタックと単独の動画を一緒に選んで追加できる。並べ替えの列・Remote の本棚枚数も動画を含める。動画選択の合計が 1 GB を超えるときだけ既存 Append の受付前に確認する。
段階 1a と 1b を合わせて出荷する。詳細は docs/book-video-pages-1200-plan.md を参照。

## パラパラ再生 (§1.995)

一覧で開いた ZIP の中の画像・PDF のページも、普通の画像と同じ選択対象にする。
ZIP・PDF そのものを選んで全ページを展開する機能ではないため、先に本を一覧で開いてページを選ぶ。
スタックはメンバーへ展開し、一覧の順で 2〜1000 枚を固定する。元画像と保存した回転だけを反映する。
開くときの UI は `CompositeSource` と保存回転・表示名・一覧世代だけを捕捉し、仮想パスの読取りや
PDF パスワードの復号は行わない。保存済みパスワードの暗号文とセッション値は worker へ渡し、PDF ごとに 1 回だけ解く。
専用 worker は既存の `decode_composite_source_for_materialization` 系の取消付きデコードを使い、
PDF は優先度を指定できる版で `HighNormal` を使う (従来の呼び出し元は `Critical` のまま)。
全コマの縮小・回転・texture の準備後に再生し、ビューアの `fs_cache` と先読みには載せない。
利用者が閉じる・Enter で開く操作では、捕捉した一覧の項目と `items_generation` が一致する場合だけ一覧の位置を使う。
一覧の位置を持たないスタックのメンバーは Enter で開けず、再生画面に案内を出す。
詳細は [パラパラ再生の設計](flipbook-995-plan.md) §3・§5・§6・§10。

## フォルダ変更時の ZIP・PDF の手放し（§1.858 B、段1・検証待ち）

移動・名前の変更・削除の worker が実フォルダの配下に `mutation_fence` の囲いを持つ。
比較は `physical_path_spelling` の component 単位で行い、通常のパスと `\\?\` / `\\?\UNC\`
の表記を同一視する。フォルダ自身とファイル項目、コピーは囲わない。

ZIP の目次キャッシュは、囲いの登録後に同じキャッシュ lock 内で該当要素をすべて捨てる。
挿入側もその lock 内で囲いを確認し、配下なら今回の読取だけに template を使う。
登録前に確認済みの挿入は後の退役で消え、退役した slot の遅い Ready 公開もキャッシュへ戻らない。
処理中の clone は読み終えるまで使え、囲いの終了後は通常どおりキャッシュできる。

PDF pool は保持中の文書の元の `ResolvedReadPath` を worker 別の解放 FIFO に入れ、
操作の worker が ACK を総5秒まで待つ。囲い中の OPEN 応答も同じ queue lock 内で解放を予約し、
その job の後・次の文書 job の前に閉じる。子プロセスとの通信形式と EPUB 削除の gate は変えない。
読取を止める gate や要求の退避は足さない。再生・監視など別の保持や、処理中の短い読取が重なる場合の
Shell の動作と削除の有限再試行は従来どおり。
テストと残る確認は [設計書 §13](grid-folder-drop-and-handle-release-plan.md#13-実装の記録-段-1)。

§1.353 の全再読込は [承認設計](section353-zip-refresh-location-plan.md) に従い、
`RefreshList` に現在の論理 source・実効 ZIP prefix・カーソルを固定する。
新ツリーで同階層を復元し、階層が消失した場合だけ直近の存在する祖先へ戻る。
collapse で実効階層／親 stack が変わっても、存在する階層の active facet を保持し、
Backspace の帰路だけ新ツリーへ合わせる。Collection／Smart／検索等の物理子は
親の root へ配送せず、その子を既存 owner で更新する。変換済み書庫は論理 source と
mounted backing を保持する。PDF の page cursor と履歴再入場の root 規則は維持する。
検索 hit drill は途中 batch のヒット不足では戻さず、完全な結果の確定後だけ祖先／一覧へ戻す。
facet の手動復元は有効な帰路 frame 一件だけを消費し、新しい実効親の無条件 frame は残す。
階層消失と wrapper collapse が重なる場合、実際の祖先 scope に保存した条件を復元し、
route の位置番号によって外側の条件まで復元しない。

## 一覧の先頭ページと親 catalog（§1.800 S1）

通常一覧の控えは空で始まり、worker が保存した行と UI が seed した行を持つ。
仮想先頭ページの seed は pool 起動前に従来どおり行い、仮想 catalog の鍵の存在を
直接照合する。`cache_book_cover_only` 有効時は存在確認もseedも行わず、`sli_virtual_seed` の追加読みは0件。
親との対応の準備は保つ。EPUB は親 seed/writeback の対象外。

親との対応は開いた時点の source・先頭ページの鍵／idx・items 世代・親 catalog／鍵・
親ファイル stamp を保持する。可視／先読み／navigation／seek／overview／hover／idle upgrade の
pool 要求だけへ共通処理で付加し、source・鍵・世代・idx の全一致を要求する。
生成 worker は保存後（保存省略時は既存行）、Finalized 前に、要求 stamp の仮想行を
親へ写す。親の stat が開いた時点から変わっていれば写さない。cache hit は写さず、
再生成ごとに写すため親の画質が更新され得る。UI の一回限りの finalize 書き込みは廃止する。
一時的な context swap では対応を保持し、一覧の置き換えで破棄する。
詳しい条件・意図した差分は [案 S1 §4S.1-6](book-close-lag-800-plan.md) を参照。

## 外部openとviewer採用の所有（§1.767、依頼50 B）

起動・別プロセスから受けた新規openは、typed startup ownerで `MainNew` を確定し、既存navigation／
hydration／deferred reopenに保持する。対象ページを採用できる最終境界で通常gridと同じhandoffを一度通し、
旧独立ownerのpark／closeを終えてから新sessionを公開する。mainの採用済み一覧は物理静止画の新Cへ移さない。
Bookmarkのloading C、Collectionのreopen、既にCが所有する列挙継続は `ContextContinuation`として自己parkしない。
PDF cached rowsの即時採用や既存verificationの待機条件、DirectMediaのreader／main basis対の所有条件は維持する。
Smart childとZIP内変換提案も採用区分を失わず、未発見・拒否・取消・staleでhandoffしない。
詳細と検証は[依頼50調査書 §3](depth-parallax-realmachine50-investigation.md#3-b--外部openが旧独立ownerを退役させずsessionを置き換える)を参照。

## 画像folder→Stored ZIP（§1.242 G、実装中・検証待ち）

`image_folder_zip`が直下全画像のmanifestとentry対応、Stored/ZIP64出力とno-clobber公開を担当する。
表示種類・hidden・facet・同名画像省略はmanifestへ適用せず、元bytesをそのまま格納する。
子folder・動画・音声・本を含むfolderは対象外。画像以外の許可された補助fileは元に残す。
`app/image_folder_zip_operation`のprocess modalは二つの製品入口、保存完了待ち、worker、
取消・成功・失敗の採用を一つの操作寿命で所有する。別のfolder構成adapterを復活させない。

画像タグとfolder自身のタグは和集合をZIP本体へ複製し、ZIPページ別タグを作らない。
★・編集・しおり等のidentityはmanifestでZIP側へ対応付け、元データも保持する。
Collectionは登録・順序・revisionを変えず元参照を保持し、source削除時は既存missing表示を使う。
DAT補充と先行保存の採用はsourceの該当keyを持つ各contextへ限定し、関係のない兄弟をresetしない。
F12起点は元viewerを保つ。mainの一覧復帰だけが起点の親folderを読み直し、可視ならZIPのpathを選択する。
不可視ZIPのために同名3択・種類・facet設定を変更しない。詳細・受入条件は
[画像folder→ZIP計画](image-folder-to-zip-plan.md)と[リワーク外記録](detached-rework-plan.md#11-リワーク外からの変更記録)。

## G3 mode-onlyと文書方向（2026-10-11）

表示分類だけの保存は本別binding/方向の指定とは扱わない。文書方向追従ONで両方未設定なら、
既存のPDF/EPUB open workerが方向を取得し、共通resolverがその既定を解決してからSingle/Spread/Splitを適用する。
PDFのwarm placeholder/collection/smart-folder preflightも同じ取得要否を使う。構成解除は元EPUB世代を保持し、
必要なPDF方向列挙を投影workerへ載せる。追従OFFと保存済みbinding/方向の優先は維持する。
公開v4.5.0ではこのbinding未設定mode-only保存形式は存在しない（調査記録はbook-composition-plan G3）。

## 本の列生成と抽出一覧（§1.242 G1）

名前が `a.zip` / `a.pdf` / `a.epub` 等でも実ディレクトリは通常フォルダと同じ規則で扱う
（§1.418、2026-12-05実装、未取り込み・実行未確認）。採用時の走査済み種別を
`PhysicalSourceKind` で投影・ページ順固定へ渡し、拡張子から書庫・文書へ分類し直さない。
画像本の自動設定・製本の資格は従来どおり。Remoteのdirectory走査と手動順も同じ判定を使う。
採用後は既存の `SpreadPresentationSource` / `ProjectionRecipe` が一覧・snapshot・viewer contextと
一緒に保持する由来を使う。走査前のパスだけの入口は `PathOnly` として従来の判定を保ち、
UIから新しい同期ファイル照会は行わない。

masterマージ時の接続（§1.418、2026-12-06、master c2ee3c3d7、未取り込み）:
走査済み種類で算出した `spread_book_locked` をmasterの `SpreadBookClassification` と既定値で共有する。
保存済みcontainerの復元は `current_spread_restore_inputs` / `resolve_optional` が採用済み分類と
document方向を使うmasterの構造を保ち、旧import専用の計算へ戻さない。追加の属性照会は行わない。

PDF読み込み入口の追補（§1.418、2026-12-05、未取り込み・実行未確認）:
rawの `a.pdf` を文書と推測して列挙しない。走査済みDirectoryを優先し、未分類PDFは
既存warm-cache metadataの結果を `OpenPathKind` / `PdfFileOpenProof` として形式分岐まで保持する。
placeholderを使わない場合は既存分類workerで確認し、方向policyは再照会せずFile結果へ渡す。
直接PDF/通常ロード/トレイ復帰/Smartで同じ種類規則を使う。Smartは種類確認もpreflight ownerに属し、
採用済みnavigation entriesとScoped位置をFolderに揃える。実PDFの即時warm採用は維持する。
種類未確定の時点ではbook intent化や現在のPDF receiver取消を行わない。
UIの新しい同期metadata・cold catalog openは追加しない。

既知Fileの継続（2026-12-06、未取り込み・実行未確認）:
EPUBのPDF保存完了は `supply_smart_saved_epub_pdf` にFileの証拠を渡す。任意のwarm metadata照会に
失敗しても既知Fileを消して未分類へ戻さず、warmなしのPDF preflight/verifierへ進む。
属性取得でDirectory/Otherと判明した場合はその結果を優先し、未知パスにはFileを推測で与えない。
変換PDFの読み込み先と元EPUBの論理ownerを分ける既存の契約・失敗通知は維持する。

採用済みDocumentの再読込（2026-12-06、未取り込み・実行未確認）:
metadata import等が通常の再読込を要求したとき、Document keyと実対象が一致し、採用済み種類が
ContainerFileなら、既知Fileを汎用受付へ引き継ぐ。方向取得が必要なPDFでも不要な分類往復を追加しない。
Directory優先・既存の受付/claim/alias/Reload intent・EPUB/書庫の分類規則を維持する。
masterの `current_spread_restore_inputs` / `resolve_optional` は変更しない。

既知Fileの再試行・別窓・先頭container（2026-12-07、未取り込み・実行未確認）:
PdfFile/PdfPage由来の別窓descriptor、列挙済みLegacy PDFのパスワード再試行、
先頭containerフォールバックの既存is_file成功を型付き受付へ渡す。同context/pathのDirectory証拠は優先する。
EPUBへの新しい同期statは加えない。別窓の初回/再開は既存のLoaded要求を保ち、
Classifyingを受け入れてAbortを隠す変更はしない。凍結中の変更範囲と合意状況はdetached-rework-plan §11。

全入口監査の追補（2026-12-07、144860221レビュー対応、未取り込み・実行未確認）:
上の採用済みDocumentのFile引継ぎは当初一般reloadだけで、Smartの早期returnで失われていた。
同じ抽出をSmart分岐より前へ置き、実backing一致のFile／Directoryを渡す。
通常/SmartのPdfFile行、固定PdfFile/PdfPage、required target、Smartのtyped rootにも証拠を保持する。
未知のraw path・拡張子だけのSmart子は分類workerに残す。全production callsiteと
File/Directory/未知の根拠はbook-composition-plan §3.1の表を正とする。
変換書庫の形式確認・EPUBの従来generic分類は維持し、Fileという種別でRAR header資格を代用しない。

独立レビューP2への追補（2026-12-05、未取り込み・実行未確認）:
固定一覧の子で解除する物理一覧資格、通常の閲覧終了とtray格納時の帰路も
`current_physical_source_kind` で採用済み種類を共有する。本扱いOFFの実フォルダは
書庫のように親一覧へ出ず、通常フォルダと同じ一覧へ戻る。

`app/book_materialization` が、安全性・種類policy・同名除去後の本の行を生成する。
ZIPのroot、enter/back、DFS、評価履歴、しおりとRemoteは同じ直下ページ投影を使う。
子folder/nested archiveのカテゴリ位置は各surfaceの従来規則を保持する。
PDF/EPUBのcached countと完了manifestは同じ論理source/page_numから行を作り、cached
adoptionを完了待ちへ変えない。folder走査・metadata/rating sort・製本のnumeric順も従来どおり。
しおりのmember検索はscopeとidentityだけを返し、表示indexは生成済み順へ解決する。

採用済み`ProjectionRecipe::Book | OrdinaryList | ExtractedResult`はitemsと同じcontextで保持する。
検索・評価・Smart root・Collection root・固定snapshot・サブ展開の直接閲覧は、一冊分の結果でも
ExtractedResult。本を列挙し直して入った子階層はBook、通常のmixed/本扱いOFF/スタックはOrdinaryList。
固定snapshotのmembership、★一致による直接open、帰路は維持し、保存列復帰ではrecipeも復元する。
抽出一覧は新規fullscreen openでSingle、全体の読む方向をsessionへsnapshotする。一時見開きは
全結果順で隣接ページを組み、cover/shift/末尾補助/端配置/強制単独を使わず、spread keyを作らない。
F12の表示中forkだけはcapture-time modeを保持できる。
B2の`book_composition`は方向・表紙・順序・hidden・ページ指定を保存し、pure resolverが可視実列を作る。
組は通常builderで自動生成し、構成非表示は詰めて組み直す。metadata v11はschema 2のrecordを運び、
旧unitsの移行・読み替えを持たない。Missingとhiddenの参照は転送でも保持する。
PageRefは書庫の完全entry名、PDF/EPUBの物理0-based番号、画像folderの直下file名を区別し、
bookmarkのcase/slash照合を共有する。EPUBのedit-key adapterは既存`edit_source::page_key_for_pdf`
を使い、元EPUB+番号の同値をpure testで検査する。変換cache世代・内容reflowの対応表は作らない。
G2 part Bの保存は`book_composition.db`一つ、共有`book_scope::BookScopeKey`のKeepDriveキー。
Appは単一worker handleだけを持ち、SQLite/FS処理・maintenance待機はworkerで行う。
保存成功時のEdit観測は捕捉済みlogical outer rootへ送る。閲覧/履歴なしのPDF/EPUB/ZIP/変換元書庫も内容ID復元へ参加し、Folder ledgerは増やさない。
個別ページ削除では構成をpurgeせず、再解決時にMissingを保つ。本/root削除はfamilyをpurgeする。
製本/一括出力の実Source受付はworkerで最新構成を照合し、結果列のhiddenを除外・通知する。
全選択のSource順は構成後items順。白紙・添付表紙は実Sourceへ増やさず、結果列は選択順を保つ。
F12/固定snapshotはimmutableなaccepted recordを各context内へ運ぶ。RemoteのSessionHandleへ同じread serviceを登録し、構成write入口は作らない。
G3の共通projectionはraw sourceを保持し、直下の実ページblockだけを構成順へ投影する。
子containerの位置と、構成なしの従来表示prefixは維持する。resume/しおりhintはraw番号、履歴表示は実Navigationのordinal。
構成で非表示のしおりは記録を残し、しおり欄にも「本の構成で非表示になっています」と表示する。
その行への移動は提示直前に拒否し、raw番号を新しい表示列の別ページへ流用しない。
元行を置き換えるworkerは未保存trimを既存page keyで保存してから個別編集を投影し、UI同期I/Oを追加しない。
unsafe/case衝突を含む階層は構成だけ拒否し、書庫と保存構成は変更せず従来表示を使う。
通知は「この本のページ名では本の構成を使えません。構成を使わずに開きます。」。
画像folder sidecarのwriter/schemaはG4Fまで変更しない。
metadata v11の`composition_family { coverage, scopes }`はlogical folder/書庫/document entryが所有する。
既存のcache DriveStripped spread/trim familyと別にsource KeepDrive構成を運ぶ。
旧v7–v10/字段なしは保持、新版空はcoverage内だけ解除、非空はscope単位の置換。skip/coverage外は保持する。
追加/置換/解除のpreviewは既存の確認一回へ載せ、実適用数はbatch/SAVEPOINT後のcommit結果から表示する。
2026-10-12の利用者決定でG4Fを切り離し、画像だけのfolderは構成対象外とする。
共通型/store/明示転送のfolder値は将来用として保持するが、物理画像の提示・類似preview・Remoteは消費しない。
既存folder閲覧・編集・sidecar v1・Eの見開き調整は維持し、保存行をpurgeするmigrationは追加しない。
連結方式（flow）はA2のpairing初期化と分離し、各入口の従来の採用規則を維持する。タグ・お気に入り・評価・サブ展開・Smart新規rootは既存の保存flow（旧Vertical表現を含む）または従来の分類に対応するdefaults（通常はNON_BOOKのPaged）を採用し、GlobalSearch・Smart保存root復帰・Collection root・固定snapshotの直接列差し替えは既存flowを維持する。単ページ化・再openだけを理由にflowを変更せず、連結読みの操作を維持する。旧Vertical mode行はflow列に別値が残っていても従来どおり縦連結へ復元し、旧行は変更しない。
元の本の列を保存する既存SnapshotStateは閲覧状態（mode/方向/flow/shift index/補助設定）も
一緒に保持し、固定解除の同じadoption内で復元する。BSで固定列へ戻る場合はA2のまま。
検索のback/BS・履歴の本への復帰は既存Book設定adoption、F12はcontext内snapshot/bundle、
Remoteは本の通常responseから復元し、A2のSingle/一時Spreadを本へ保存しない。
§1.364統合後は、固定一覧の元列と一緒にshift ownerのscope・identity・保存状態を退避する。
保存完了・記憶policy・ページ改名は同contextの退避ownerにも届け、一覧のmode変更で元本をClearしない。
F12の複製はaccepted sessionだけを受け取り、保存要求・復元receiverを共有しない。
## Everything 検索からの本open/back（§1.374、実装中・検証待ち）

Everythingは外側の実ファイル・実フォルダを検索し、ZIP内部entry/PDFページを列挙しない。
対応・表示設定に合うZIP/CBZ、PDF/EPUB、変換対象書庫をworkerで分類・statしてSearchのflat行へ採用する。
元EPUB/変換書庫のidentityを維持し、検索時に変換や内部probeを先行実行しない。
本openは既存通常open/enumerate/password/convert経路へ渡す。取消/失敗はaccepted位置を変更せず、
物理表示の成功adoptionだけが `EverythingPosition::PhysicalChild` にlogical source/return anchor/routeを記録する。

ParentはZIP内部なら通常zip navを使い、それ以外でeffective_folderがlogical_sourceの厳密な物理子孫なら通常の物理親へ戻る。起点からは保持したimmutable検索datasetを既存Search prepareで再投影してRootへ戻る。Resultsボタンと直接ページ表示設定時の通常close（§1.664）は階層を飛ばしてRootへ直帰する。Backspaceはページ一覧へ戻る。IPCを再送せず、表示中本の合成pathから物理parentを推測しない。
同contextのitems/metasとthumbnail requestsは共通adoptionに従い、同pathを読むdetached兄弟の
PDF ticket/queue/cacheを失効しない。先行PDF ownership改修 `4510346f5` / master `c1e66f589` を前提とする。
F12は既存open/fork/park/promoteを維持し、Everything datasetを兄弟viewerの一覧ownerにしない。
通常closeの検索帰路は、accepted行種別・本分類・現在の論理sourceが一致する本だけに適用する。画像フォルダ本は追加設定ON時のみ。メイン全画面からF12で切り離した窓は同じmain contextのため同じ検索結果へ戻る。独立contextの別ウィンドウは対象外で、既存帰路は維持する（§1.664）。
この変更の自動gate・独立レビュー・実機確認は未完了。[台帳](everything-search-plan.md#14-実装記録2026-10-12検証待ち)。

## PDF render失効の所有（未リリース）

PDF/EPUB thumbnail要求は、pathやmain/windowの役割ではなく、要求を採用したviewerの
`PdfRenderEpochOwner` に従う。read-only ticketをpin/fallback/RAW等の派生要求まで継承し、
一覧交換で失効するのは同ownerの旧世代だけ。同じPDF/pageを読むdetached兄弟は継続する。
writerとViewer昇格追跡は既存bundleと移譲、fork先はfresh、retire/dropは自身だけ終端する。
pruneはpool maintenance worker、late enqueueはdispatcher popで検査し、UIはatomic＋wakeだけ。
Viewer昇格/foundもowner/世代/keyを照合する。fullscreen本体・neighbor/bulk・Similar・Remote・
列挙は明示Unscopedで、既存cancel/Abort/Harvest/cache identityを維持する。
[所有設計](pdf-render-epoch-ownership-plan.md)が旧global整数epoch計画の後継正本。

## 本別見開き調整のscope/転送とRemote（§1.364 D1–D3、未リリース）

永続scopeは`book_scope::BookScopeKey`。元書庫/PDF/EPUBの論理rootをKeepDrive正規化し、
ZIPはcollapse後に受け入れたraw実効prefixをconstructorへ渡す。root/親章へのfallbackはしない。
基点は画像本の相対path、書庫のouterからの完全entry chain、文書の物理page identityで、
cache ZIP/PDF pathやHUD ordinal/raw items indexを保存しない。Missing/種類除外でも行を保持する。
PageRefの保存表記は変更せず、identity索引への照合で`book_scope::normalize_relative_reference`の
case/slash keyを使う。ページ改名の元表記やimportのbackslash表記も同じidentityへ解く。

明示metadata v10は`spread_shift_family { coverage, scopes }`をlogical entryに所有させる。
元RARのshiftとcache ZIPの既存spread/trimは独立originのまま共存する。
画像本はfolder entryがownerで子Imageには載せない。旧v7/v8/v9の字段不在は保存値を保持し、
新coverage内の未記載scopeは空familyと同様に解除、coverage外は保持する。
familyのdelete/insertは既存item SAVEPOINTとbatch commitに参加する。
外部folder移動は従来どおり内容ID非対応で、明示metadata転送を使う。
書庫/PDF/EPUBは内容IDcopy/probeのlogical slash-familyでnested-onlyの調整も搬送する。
D1のstore基盤にD2のRestore/一覧再解決/F12/HUD、D3のRemote保存基点解決を接続する。
Remoteのlogical scopeは元書庫とcollapse後の実効prefixを使う。
現行Remoteのbase spreadも元書庫のlogical keyを保持する。PCのphysical cache側baseとは異なり、
この既存境界はD3で変更・移行しない。
App serviceのread handleで先行保存完了を満たしたrefを読み、full本のidentity/navへ解いてから
応答budgetで切り詰める。応答外のanchorをMissingとみなさず、共通Automatic builderへ渡す。
完全応答では同じrulesと列のPC unitに一致する。bounded応答は既存group生成・cap・ページアクセスを保ち、
shiftなしのmasterにもある切詰め境界差を変更しない。省略ページの全寸法走査や境界group削除は追加しない。
master証明とD3検証記録は設計§11.10および`target/D-1364-d3-msg.txt`を参照する。
OFFのopenとforceSingle/orientationの投影は保存行を変えない。G3構成consumerの統合は別工程。
2026-10-11のD2c決定では、root改名の永続移行だけを維持し、開いているcontextの論理/物理参照元・
items・shift scopeは旧rootを保つ。新rootへのlive追従・自動reopen・同本pending-open直列化は行わない。
ページ改名の相対参照移行は維持する。最新契約は[spread-shift-memory-plan.md §11.6](spread-shift-memory-plan.md#116-d2c-root追従と同本pending-open直列化の撤去2026-10-11利用者決定)。


## 本への再入場とfacetの帰路（§1.339）

通常open、履歴←/→、親移動/BSはtyped場所と`FacetRoute`を保持した要求を成功時だけ採用する。
ZIP/PDF/EPUB/変換書庫の帰路は元のarchive aliasとtyped親を使い、★一覧やCollectionなどの
合成pathを実パスの親子比較へ変換しない。ZIP内部のprefix移動はrouteだけを採用し、外側履歴を進めない。
Search rootは元の帰路を保つ一時表示で、drillした子scopeと終了時のRestoreを同じ採用境界へ渡す。
外側履歴からZIPへ戻る際の表示階層は、従来のルート／自動collapse結果を維持する。
保存routeの内部prefixを実際の準備済み階層へ合わせ、表示していない階層の退避frameを残さない。
ZIP内の他形式書庫を変換する提案も、同じ論理ZIPのSameLocation要求を既存dialogへ引き継ぐ。
EPUBのSave PDFは元要求の帰路を保持したDirect移動に切り替え、未採用のReplay cursorを確定しない。

親から子へ入るとlive親facetを退避して子を無条件にし、親へ戻ると退避値を戻す。
履歴から同じ子へ再入場しても、その時点の親条件を退避する。履歴entryにfilter値は保存しない。
手動復元はframeを消費し、同じrouteのreload/rebuildはframeを作り直さない。
ZIPの全再読込で準備済みprefixが変わる場合はSameLocationでもrouteを合わせ、実際の親frameを復元する。
同階層の再読込は手動復元済みの値を維持し、外側の履歴cursorはどちらも進めない。
場所条件は移動時にactive/frame双方から除く。folder/PDF/ZIPのinstall後は履歴とfacetを確定してから
sidecar hydrationへ進み、metadata復元後のfirst-displayを既存continuationが担当する。
DFS の fullscreen 継続と RequiredFullscreen の after-hydration 再オープン予約は、その sidecar
continuation が所有する。待機述語も同じ live な context／世代／source／items数と取消状態から答え、
viewport と旧ページの holdover を hydration 中も維持する。true close はこの予約を消費し、
hydration 完了で勝手に再オープンしない。ZIP と EPUB／RAR 等の変換 cache にも同じ規則を適用する。
`56c11e621`（v4.5.0）の採用後 hydration への移行で待機判定が追従せず、v4.7.0 で PDF 間
Ctrl+↑↓ のちらつきが報告された。再オープンを採用直後へ戻さず、予約所有者からの判定で修正する。
failed/cancel/staleの未採用移動は表示、履歴、退避状態を変更しない。
この段階では設定項目や保存・読書位置keyは変えず、§1.345のファイル種類除外を対象外とした。
後続の§1.345は `FileTypeVisibility` を共通の一覧投影 owner とし、実 entry のネスト書庫来歴と
変換 cache の origin manifest を使う。拡張子の付いた実 directory は構造 row として保つ。
読書位置は論理元 container と完全 entry_name の PageIdentity を照合する。
同じ書庫に実 directory `book.zip/` とネスト書庫 file `book.zip` が共存する同名衝突は非対応
（2026-10-08 利用者の選択肢(a)）。既存 reader のネスト書庫としての扱いを変えず、
この衝突を識別する来歴配管・別の永続 key は追加しない。

## 合成一覧の採用と採用後hydration（§1.339 / §1.347、2026-10-09）

master統合と外部レビュー`8037fe3dc`のP2に対する実装契約。Global SearchのReady結果は、
一覧採用が成立したclosure内でサムネイル・source map・件数・ratingをまとめて公開する。
古い結果や採用拒否された準備結果は、表示中の一覧やmapを変更しない。

ReadingHistoryは空のloading shellを共通境界で一回採用し、既存workerのentriesとsidecar出所を
同じsurfaceへhydrateする。履歴cursor・facet・context・surface generationを再採用しない。
Ctrl+Fの適用中／待機中spec（query / target / OR mode）は既存`SearchPending`と完了したtyped
filter payloadで保持し、新rowsへ再実行する。入力欄の未送信draftは使わず、検索入力・optionsと
無関係なpending navigationを保持する。新owner・pending flagは追加しない。

ブックマーク一覧の構築workerはmain contextのSurface leaseとswitch sequenceを保持する。
mainの成功したitems置換・Quick Folder切替で退役し、遅延結果をmap公開前に拒否する。
表示中のBookmarkを残すA/B記憶クリアでは、旧epochを退役してから同じ既存refreshを
新epoch／slotで再開始し、loading shellの行取得を完了させる。
同じ一覧のsortはownerを維持・再束縛し、detached mountではmain workerを取消さない。
遅い一覧のmodal化は不要とし、既存Pendingと採用境界の所有を使って非同期の一覧操作を保つ。
[統合時の所有契約](async-architecture.md#master統合時の採用境界1339--13472026-10-09)を参照。

## EPUB → PDF 読み取り境界とオープン導線 (S2b / S2c-1)

§1.761 (段階 D R4): 明示保存の worker は従来どおり PDF 公開・source guard 解放の後で設定をコピーし、
直後に同じ worker が保存先 PDF の exact key と `root::` だけの 7 family の存在と確定回転を readonly で読む。
`SavedPdf` はこの data-only report と caption の `StoreMutationEffects` を単発 `SaveDone` / 一括各 `Done(Saved)` へ運ぶ。
App は単発の open / 一括の一覧 reload より前に保存先 scope を置換し、非存在・0°を削除する。
兄弟 scope と `root/` 以下は変えず、UI は DB を読まない。読返し失敗は空集合と区別し、owner を採用せずログと既存の一部引継ぎ失敗通知へ載せる。
最後の区間で取消・窓閉じ・dialog 置換・context park / Remote 移管により受信先を失った場合、DB は保存されるが
メモリの反映は次回起動まで遅れる (2026-11-15 利用者判断)。送信失敗を検出した worker はその旨をログに残す。
公開順序・取消点を変えず、App-global channel・epoch・取消待ちを足さない。既存の全体 snapshot との競合は別件。

S2b は `pdf_loader` の読み取り経路を用意した。S2c-1 では、アドレスバー・起動引数・復元先に指定された
`.epub` を PDF 系の本として開く。S3a では通常フォルダ・スマートフォルダ・サブ展開などの一覧でも
`PdfFile` として分類し、元 EPUB パスを保つ。同じフォルダに同名 PDF がある場合は設定に従って EPUB を隠す。
S3b の明示保存では同じフォルダの同名 PDF を上書きせず作り、検証後に通常の PDF として開く。現在の EPUB 変換結果を再利用できる場合はそれを複写し、古い場合は保存先へ直接変換してキャッシュ世代を増やさない。スマートフォルダやコレクションから保存した場合も、元 EPUB の行を親として保って PDF を開く。バッチ保存後は一覧を読み直し、同名 PDF 優先の設定を反映する。
Windows の隣接 PDF 公開は開いた一時ファイルのハンドルで改名する。`FILE_RENAME_INFO` の
`FileNameLength` は終端 NUL を除き、名前のコピーと API に渡すバッファ長には NUL を含める。
名前の長さの 4 剰余を純粋なバッファ検査と実ファイルの名前検査で網羅する (§1.814 (d))。
未変換の場合はファイル処理設定に従い、確認、直接変換、または無視する。確認時は別プロセスで内容を調べ、
レイアウト、開き方向、章数を表示する。保護された EPUB は変換を提示せず理由を表示する。
変換中の進捗と取消はダイアログが所有し、公開または既存世代の採用後は元 EPUB パスを開き直す。
元ファイルが変換中に変わった場合は再試行を提示する。変換器の制限時間は 600 秒。
開いた本の `PdfPage` と履歴・保存キーは元 EPUB の論理パスを保持する。一覧タイルの
`PdfFile` も同じ論理パスを使い、未変換時は内部の表紙画像と EPUB バッジ (表紙が決まらなければアイコン)、変換済みなら第 1 ページを表示する。
Remote でも同じ本・ページの論理パスと世代スタンプを使う。変換済みの表紙とページは本体の PDF
読み取り経路で生成し、未変換の本の表紙だけは desktop と共通の `epub_cover_thumbnail` で WebP にする。表紙なしは従来の未変換応答。Remote から変換は開始しない。
未変換の抽出画像は `audioart:<親hash>:epub1:<basename>` に元 EPUB の FILETIME/サイズで保存する。
PDF の派生行・親行・メモリの PDF 鍵には保存しない。本自身の効かなくなったピンは自動の抽出へ戻すが、
記録は消さず、フォルダのピンから抽出はしない。詳細は [表紙設計](epub-cover-thumbnail-794-plan.md)。
`pdf_loader::resolve_read_target` は論理パスを変換世代の PDF パスへ解決する。EPUB の初回解決は背景スレッドで行い、
PDFium の open admission・worker 文書キャッシュ・列挙合流にはその実ファイルのパスを渡す。
EPUB の世代を返す `ReadTarget` は本ごとの読取リースを持ち、列挙・描画・サムネイルや派生データの処理が終わるまで削除を拒否する。
表示や perf のキーは論理パスのままにする。通常 PDF の解決はパスをそのまま返し、stat を追加しない。
IPC の要求生成には `ResolvedReadPath` を必須にし、PDF pool へは要求 bytes と解決済みパスを `PdfPoolRequest` で対にして渡す。
変換 PDF の物理 `.part` 検証だけは例外で、キャッシュの世代予約時に発行した `ReservedOutput` token を必須にする。
非同期列挙では通常 PDF と固定表にある EPUB の待ち手を呼出元で直ちに登録する。
新しいハンドルを受け取ってから旧ハンドルを破棄しても同じ実行要求に合流できる。
未固定の EPUB だけは元ファイル stat と DB 照合を背景スレッドで済ませてから登録する。
固定表の mutex はメモリ検索と挿入だけを保護し、元ファイルの stat や DB 照合中は保持しない。

EPUB の初回解決では元ファイルの完全精度の FILETIME とサイズを `epub_cache.db` の現在世代と照合する。
有効な世代が無ければ `NotConverted`、起動時の削除ゲートが無効なら `EpubUnavailable` を返す。
世代ファイルが欠落していれば現在表から条件付きで切り離す。
成功した世代は正規化した論理パスでプロセス内の固定表へ挿入し、以後は元 EPUB の変更や別接続の
再公開があっても実行中は同じ世代を読み続ける。派生データの照合には PDF の従来の時刻・サイズと
区別した `DocumentStamp::Generation { id, pdf_size }` を使う。
固定した EPUB 世代行の `direction` (`rtl` / `ltr` / `default`) も列挙結果へ渡す。EPUB の変換 PDF は方向取得のために再読込しない。
通常 PDF の `/ViewerPreferences /Direction` は `EnumerateOptions.want_direction=true` の要求時だけ取得する。
その場合だけ PDF ワーカーは公開 PDFium bindings で PDF をもう一度開いて方向を読み、必ず閉じる。
追加 open の失敗時は方向無しとしてページ列挙を維持する。既定の `false` では追加 open を行わない。
S2c-1 は D10 設定が ON かつ本ごとの見開き保存値が無い場合だけ `true` を渡す。
直接 open の PDF/EPUB は、列挙成功まで元の一覧を表示し、`pdf_meta` の仮ページを先出ししない。
固定済み EPUB の世代 ID と世代 PDF サイズによる `pdf_meta` 照合は、スマートフォルダの
staged 子 open など採用を所有する経路で使う。未固定 EPUB は UI で元ファイルや DB を読まず列挙を待つ。

S2c-2 の派生データは EPUB について `(世代 ID, 世代 PDF サイズ)` で照合する。既存の
サムネイル・`pdf_meta` の整数列をそのまま使い、`image_metas` の更新日時とサイズは元 EPUB の
表示用属性に保つ。タイルとページの UI 要求は worker 解決印を持ち、worker は同一 `ReadTarget` で
cache hit 判定、PDFium 描画、保存を行う。auto-aspect の初期 seed は EPUB の元属性から
hit させず、worker サムネイル結果で比率を集める。ピンの EPUB source ID は worker が固定世代を
付けて確定する。通常フォルダ inventory の掃除と pin 更新 materialization は共通の pure helper で、
同じ pending pin identity に対応する解決済み世代行を保持する (§1.742)。緩和するのは
`folderthumb:` / `pdfthumb:` の直接 PDF leaf、または正規 SHA256 route hash を持つ cascade のみで、
末尾 pending pair 直後の標準十進 i64 世代 suffix 一段に限る。ZIP entry / ZipDir の literal 名が
suffix を模倣しても完全一致以外で保持しない。crop・policy・pin 変更や解除後は不一致となり掃除される。
保持は読取許可ではなく、lookup は固定世代の完全一致キーと stamp を使い、旧世代へ fallback しない。
通常再生成は別世代を消さないため存続 pin の旧世代行は残り得る。形式変更や migration は行わない。
詳細な保持条件・容量の代償・掃除入口は [catalog 設計](catalog-design.md#epub-pin-の存続照合-1742) を参照。
内容同定は論理パスの EPUB 種別を使い、固定済みなら世代表の元サイズ・時刻・
ハッシュを読み、未固定なら元 EPUB を読む。非同期 backfill は分岐時の来歴を保存し、
本ごとの固定ロック内で固定状態と元ファイル状態を再照合して台帳を書き込む。
stage-0 検出と復元時の台帳更新も同じ境界を使う。復元候補は検出時の未固定元状態を保持し、
復元 worker は本単位ガード内でコピー前に再照合してから編集行のコピーと台帳昇格を行う。
ドライブ一覧の間接ピンでは、UI は従来と同じ親 catalog 行を先に seed する。cache-only worker は現行子ピンを設定深さで解決し、子代表の書込側と同じキーを作って親 catalog の一行を完全一致で読む。EPUB は固定世代 suffix と整数 stamp を照合する。行が異なれば最終画像へ差し替え、行が無い・旧世代・変更済みピンなら固定ドライブアイコンへ戻る。同じ画像・stamp・寸法ならテクスチャを作り直さない。子ピンの対象が移動・削除されて解決できない場合は、自動代表の保存行を通常の子フォルダ読取と同じ選定証明で検証する。選定元の状態・pin revision・依存 catalog のいずれかが変わっていればアイコンへ戻る。画像・通常 PDF の初回表示は従来の seed を使う。再起動後に EPUB が再変換された場合、worker の判定まで旧表紙が一時表示され得るが、最終表示には現行世代の代表だけを採用する。
仮想フォルダを開く際の親子 WebP seed / writeback は EPUB を対象にせず、
PDFium の先読み抑制だけは PDF と同じ 100 ms を適用する。
親とページ 0 を個別に描画する。

ZIP アーカイブ、直接閲覧できる RAR/CBR、PDF ドキュメントは「中身のページをフォルダ内のファイルに見立てて扱う」仮想フォルダとして実装されている。
通常画像ファイルとの処理分岐が多く、修正漏れが起きやすい。**ZIP/PDF 対応のある機能を触るときは必ずこのドキュメントを見る**。

スマートフォルダから物理子の Folder/PDF/ZIP/変換アーカイブへ入る場合は、
新要求の scan/列挙を表示中の一覧と別 owner で進める。成功して表示する直前にだけ
旧一覧・旧 PDF/ZIP receiver を退役し、準備結果を一回 install する。PDF warm cache の
placeholder は採用後も同じ enumerate handle で検証する。取消・未採用エラー・古い完了は
旧一覧と履歴に触れない。変換 cache ZIP は実ロード先であり、favorite・address・履歴・pin
の元 source は元アーカイブである。詳細は [§1.257 の実装記録](section257-smart-folder-navigation.md)。
スマートフォルダの Ctrl+↑/↓ は最終 root 一覧の表示順から Folder/PDF/ZIP/変換書庫だけを
一つの列として横断する。Folder 内部では従来の DFS を続け、単体画像・動画は横断対象にしない。

---

## 1. GridItem バリアント

### 実際の親フォルダへの明示移動（§1.672）

論理親とは別の `GridPhysicalParentFolder` は `app/grid_parent.rs` の副作用・同期 I/O のない
`grid_physical_parent_action` で可否、実フォルダ、ExactPath の選択を一緒に解決する。
表示中の合成 root（各 `items_are_*`、採用済み extracted recipe、Collection / Smart の root）を
先に判定し、残っている current_folder や選択行から移動先を推測しない。
合成 root から開いた物理子では、その context の採用済み状態から解決する。

ZIP の prefix は実パスにしない。`archive_source_override`（変換元）を最優先し、なければ
`zip_nav.tree.zip_path`（外側の実在書庫）、通常一覧では `current_folder` を使う。
PDF / EPUB・画像フォルダ本も元の source の実親へ移り、元の source を選ぶ。
変換キャッシュのパスは新操作の移動先／アドレス／tooltip へ出さない。
各入力は既存 `JumpToFolderRequest { PhysicalDirectory, ExactPath }` の worker scan、
adoption、選択復元へ載せる。新しい pending owner は作らない。
成功時の `ExitTemporaryView` で検索・履歴／Bookmark・Smart の帰路を終え、Collection も
既存の通常物理移動規則で退役する。ドライブルートだけは同じ ExitTemporaryView intent を
既存のドライブ一覧 adoption へ渡す。固定一覧そのものは無効、固定一覧から開いた物理子は
新操作の受付で既存 dismiss を使って固定を終える（移動失敗時も固定は復活しない）。

簡素化は、既存の明示移動 owner と成功時採用を再利用すること。専用の選択待ち・rollback・
帰路の第二所有者を増やさない。変換等の既存 modal admission を維持し、稀な失敗は既存の
ログ＋通知に従う。論理親・Back / Forward・close と detached 述語／viewport は変更しない。

### 実パスの比較と入力表記 (§1.366)

`folder_tree::path_eq` は既存の `path_key::eq_keep_drive` を再公開し、ドライブを保持した
小文字化・`\` → `/` の規則で比較する。DFS が親の `read_dir` 結果から現在位置を探す際も、
入力の `<生成画像のフォルダ>/<サブフォルダ>\child` と列挙結果の区切り差で探索を終わらせない。
ZIP/PDF 本体も同じ比較を使う。ZIP 内 entry/prefix の identity にはこの実パス helper を使わない。

入力表記は `path_key::normalize_input_path` で、Windows では `/` → `\` とドライブ文字の
大文字化だけを行う。ファイル名の大小文字、相対パス、`.` / `..`、junction/symlink の論理経路、
verbatim/device namespace の表記を維持し、I/O や保存キーの変更は行わない。
アドレスバー、フォルダを開くダイアログ、起動引数／既存インスタンス転送、D&D、
お気に入りの新規登録と通常 open、物理履歴／A・B の復帰要求で適用する。
既存のお気に入り／履歴／復元設定を一括書換えせず、open 要求として受け取ったコピーを揃える。
メニュー／ツールバー／ゲームパッドのお気に入り要求は `open_direct_navigation_target` の
受理時にコピーを揃える。即時ロードと EPUB・変換書庫 (`.7z` 等) の分類 worker の両方より前に適用し、
`_owned` ロード入口を迂回する通常入力でも現在地とアドレス表示へ混在表記を持ち込まない。
お気に入りの回帰テストは、通常名／`.zip`／`.pdf` の実フォルダで即時ロードを確認する。
`.epub`／`.7z` の実フォルダでは `path_needs_open_classification` が true であること、
正規化済みパスを持つ分類要求の生成と worker 完了後のフォルダ採用を確認する。
対象は拡張子付き実フォルダの入力受理・Directory 分類・採用。

Remote の実パスは既存の検証・canonicalize owner で解決し、通常の logical path を標準表記にする。
変換書庫の公開 source address は既存の完全一致対応表の identity として維持し、
canonical source/backing と区別する。動画進捗の直接入力も受理時に表記を揃える。
DB キー、catalog の保存先 hash、元書庫と cache ZIP の identity、ZIP entry/prefix は変更しない。
一覧で移動先がない場合の新しい境界トーストは追加しない。

`grid_item.rs` の `GridItem` 列挙型は以下の 12 バリアント:

| バリアント | 発生元 | 中身 |
| --- | --- | --- |
| `Folder(PathBuf)` | 通常フォルダ | 実ファイルシステムのディレクトリ |
| `Image(PathBuf)` | 通常フォルダ内 | 画像ファイル |
| `Video(PathBuf)` | 通常フォルダ内 | 動画ファイル |
| `Audio(PathBuf)` | 通常フォルダ内 | 音声ファイル |
| `ZipFile(PathBuf)` | 通常フォルダ内 | ZIP アーカイブ (未展開)。`.zip` と別名 `.cbz` を含む (`folder_tree::is_zip_extension` で判定) |
| `PdfFile(PathBuf)` | 通常フォルダ内 | PDF または EPUB の本 (元の論理パスを保持) |
| `ConvertibleArchive { path, format }` | 通常フォルダ内 | RAR/7z/LZH 等。RAR は worker 判定で直接閲覧または ZIP 変換キャッシュ、7z/LZH は ZIP 変換キャッシュ経由で開く |
| `ZipImage { zip_path, entry_name }` | ZIP を開いた中 | ZIP 内の画像エントリ。`entry_name` はネストでも `"outer/ch01.zip/p.jpg"` のフルパス |
| `ZipDir { zip_path, dir_prefix, is_archive, representative }` | ネスト ZIP を開いた中 (v1.3.0) | 「入れる」子ディレクトリ / 内側アーカイブ。Enter で降りる。仮想コンテナで実パスなし |
| `PdfPage { pdf_path, page_num, content_type }` | PDF を開いた中 | PDF のページ (0-indexed) |
| `Stack { key, representative, count }` | ファイル名スタック | 複数画像を畳んだ集約セル。クリックでメンバーへドリルインする |
| `SearchContainer { path, kind, hit_count, representative }` | Ctrl+G 検索集約ビュー | ヒットを含む親フォルダ/ZIP を 1 セルで表現 (v0.8.0) |

通常フォルダの詳細表示 / 選択情報に出す `ページ数` は、ZIP / PDF に加えて画像のみフォルダ、
親 ZIP 内の子 ZIP・RAR (`ZipDir`)、直接閲覧 RAR/CBR (`ConvertibleArchive`) を対象にする。
`ZipDir` の数の所有者は外側 ZIP の `ZipTree` だけで、build / project 時に各ノードへ集計した
部分木の画像数を詳細列・選択情報・サムネイルバッジが直接読み、details-meta には保存しない。
木が無い場合は取得待ちにせず不明とし、UI スレッドで書庫を開き直さない。RAR/CBR は details meta worker 上の header scan で取得し、元ファイルの
mtime / size と画像認識 fingerprint を identity に catalog cache へ保存する。画像のみフォルダも
自動表示設定の ON/OFF とは独立して同じ worker / catalog 経路で判定する。

通常物理フォルダのページ数順も同じ数を使い、画像フォルダは `(mtime, 0)` で照合してサイズ順の `file_size: None` を保ち、EPUB とパスワード必須 PDF の facts は使わない (詳細は [ページ数計画 §6](book-page-count-badge-plan.md#6-段-2-ページ数順の並べ替え)); 本の内部・Remote・集約一覧の順序制限は長さ順と共通にする。

`Folder/Image/Video/ZipFile/PdfFile/ConvertibleArchive` は「外側」= 通常フォルダのリスト。
`ZipImage/ZipDir/PdfPage` は「内側」= 仮想フォルダのリスト。`SearchContainer` は Ctrl+G 専用ビュー。
同じリストに外側と内側が混在することはない。

名前付きコレクションの root は、複数の実フォルダにある外側の項目を 1 つの一覧へ並べる
`TopLevelGridView::Collection` である。登録できるのは実ファイル・実フォルダ・ZIP/PDF
などの本体で、`ZipImage` / `ZipDir` / `PdfPage` の仮想ページや階層は単独登録しない。
通常フォルダでは短いファイル名で引ける sidecar / video pin / thumbnail の対応も、
コレクションでは同名ファイルが異なる親に存在し得るため正規化した full path をキーにする。
root の準備は worker が行い、source を開いて子へ入った後も root の戻り先と現在 entry を
viewer context が保持する。別の実フォルダへの明示移動は読込成功時だけその owner を退役し、
取消・失敗では元の root を保つ。コレクションに直接登録した PDF / ZIP のページを Esc / Enter /
右クリックで閉じる場合も、実ファイルの親フォルダではなく、collection ID・revision・entry ID・
source key を持つ typed restore で同じ root へ戻る。
登録項目の厳密な子孫からの親移動は通常の物理／論理の親へ戻り、登録項目そのものからの親移動で
同じ root entry を選択する。全画面から親一覧へ直帰する場合も同じ判定を使い、変換書庫は論理元パスで扱い、コレクションの順序とスクロール復元を維持する。

サムネイルの full-path cache key を使うかどうかの正本は
`App::use_full_path_cache_keys()`。検索結果（Ctrl+S / Ctrl+G）、タグ一覧、閲覧履歴、
レーティング一覧、コレクションの root に加え、synthetic view path の一覧（★固定等）と
ドライブ/共有ルートを対象とする。要求生成・読出し・seed・欠損整理で同じ判定を共有し、
一覧の種類ごとに basename/full-path の分岐を独自追加しない。
コレクションから開いた実フォルダ・ZIP・PDF は通常の経路と同じキーを使う。
実フォルダ DB に保存済みの旧フルパス行は移行せず、次の読込の欠損整理で削除し、
元ファイルから通常キーで一度作り直す（schema・`CATALOG_VERSION` は変更しない）。

通常グリッドの表示順は `Settings.grid_display_order` の 4 行割り当てで決まる。カテゴリは
実フォルダ (`Folder`) / アーカイブ類 (`ZipFile` / `PdfFile` / `ConvertibleArchive`、ZIP 内では
`ZipDir`) / 画像 (`Image` / `ZipImage` / `PdfPage` / `Stack`) / 動画・音声 (`Video` / `Audio`)。
同じ行へ割り当てたカテゴリは共通の `sort_order` で混在ソートし、空行は読み飛ばす。既定は
1 行目が実フォルダ + アーカイブ類、2 行目が画像 + 動画・音声。組み立ては
`grid_item::arrange_grid_items` 系を通常フォルダ、ZIP materialize、ファイル名スタック、
レーティング一覧、サブフォルダ展開から共有する。全文検索の flat result は対象外。
一覧のサイズ順は実ファイルだけを既知サイズとして扱う。実フォルダ、ZIP/PDF内ページ、
検索用コンテナ、複数項目を畳んだStackなどの合成セルは不明とし、昇順・降順とも同じ割当行の
既知項目より後ろへ置く。実在する0バイトファイルは既知の0として並べる。

サブフォルダ展開では、再帰走査で見つけた ZIP/CBZ と PDF の**本体だけ**をそれぞれ
`ZipFile` / `PdfFile` 1 項目として同じ外側リストへ入れ、内部の `ZipImage` / `PdfPage` は
列挙しない。「画像のみのフォルダを本として扱う」が実効 ON の場合は、通常一覧のページ数判定と
同じ「子コンテナなし・認識メディアが画像だけ」という述語で該当フォルダを `Folder` 1 項目にする。
設定 OFF ではフォルダ項目へ集約せず、その中の `Image` を 1 枚ずつ表示する。

ただし、本として読むページ列は一覧整理用の `sort_order` から独立する。ZIP / CBZ / 直接閲覧
RAR / CBR / 変換キャッシュ ZIP のページと ZIP 内階層は、常にファイル名順
(`SortOrder::FileName`、Windows に近い自然順) で materialize する。画像のみの通常フォルダも
「画像のみのフォルダを本として扱う」が実効 ON のときは同じ順序を使う。通常フォルダ browse、
製本した本 (`Numeric`)、PDF の enumerate 順は従来どおりである。
ZIP 階層のカテゴリ配置は本体・Remote とも `materialize_archive_level` で `grid_display_order` を適用し、構成の raw index と読書位置の番号はその配置後・構成投影前の並びを基準にする（§1.246）。

### 製本への追加 (v1.7.0)

メニュー「製本 > 追加先の本に追加」、ツールバーの本棚「追加」、追加ショートカットは、
仮想フォルダ内ページも通常ページと同じ「コピー型スナップショット」として扱う。

- `GridItem::ZipImage`: グリッド追加で実効カラー補正が恒等かつ非破壊回転も無ければ `zip_loader::read_entry_bytes`
  で格納 bytes をそのまま抽出し、`0001_元名.ext` 形式で本フォルダへ保存する。非恒等の
  カラー補正または非破壊回転を焼き込む場合だけ worker で decode + encode する。
- `GridItem::PdfPage`: PDF ページは実ファイルとして存在しないため、表示/export と同じ画素取得経路で
  `CapturePixelWork` を作り、設定されたキャプチャ形式でエンコード保存する。
- 本フォルダ内のページ (`Pictures\mimageviewer\books\<本名>\NNNN_...`) は通常の
  `GridItem::Image` として表示されるが、場所ベースで「本ページ」と判定する。同じ本への
  再追加は拒否し、別の本への追加は許可する。タグ/★/補正/消しゴム/補正レイヤー/隠蔽/
  テキスト/切り取りは mIV 内部 DB の後段編集として許可し、並べ替え・本名変更・別本コピー/
  移動時にキーを追従する。回転はページ順/見開きとの意味がぶれやすいため抑制する。

### 製本ページの元の場所 (§1.1345 段階 1、実装済み・検証待ち)

追加時の `BookAppendPage` が元の場所を明示し、追加 worker がページの作成前に
`book_page_origin.db` へ記録する。本のページ自身のキーは `adjustment_db::normalize_path`。
値は通常ファイルの絶対パス、書庫の絶対パスと内部名、PDF/EPUB の絶対パスと 0-origin ページ番号で、
文書のパスワードは含めない。変換閲覧では cache ZIP でなく元の書庫を記録する。
現在開いている変換書庫は UI の `archive_source_override`、集約一覧などの cache ZIP は worker の
`ArchiveCacheDb::snapshot_for_cached_zip` で読み替え、有効な元へ戻せない cache は記録しない。
本から本への追加は元のページの記録を写し、クリップボードと書き出しには記録しない。
本のページの改名・並べ替え・コピー/移動・削除は `STORES` のページキー追従に乗せるが、
内容一致による復元と設定/メタ情報の持ち運びには含めない。元のファイルの改名・移動は追わない。
Shell の改名直前に移行先が無かった時だけ、未着手の job が移行時にこの表を移行元優先で置き換える。
未着手のまま通常終了した時は印を保存して次回へ運び、generic の worker を始める時に外す。
開始後に持ち越した job や変換キャッシュの組は従来どおり。移動操作は未実装。記録の寿命と実装済みの改名・追加の競合拒否 (§3.2 (b)) は
[設計書](book-page-origin-plan.md) を参照。

### 本ブックマークの identity (v2.7.0)

本ブックマークは表示 index ではなく、コンテナとページの安定 identity を
`book_bookmarks.db` に保存する。対象と正本は次のとおり。

| 本の種類 | コンテナ | ページ identity |
| --- | --- | --- |
| 製本 / 画像のみ通常フォルダ | 本フォルダのユーザー視点パス | コンテナからの相対ファイルパス |
| ZIP / CBZ / 直接閲覧 RAR / CBR | アーカイブ本体 | 完全な `entry_name` |
| 変換閲覧 RAR / CBR / 7z / CB7 / LZH / LHA | `effective_folder()` が返す元アーカイブ | cache ZIP 内の完全な `entry_name` |
| PDF | PDF 本体 | 0-origin ページ番号 |

画像フォルダは相対ファイル名を正本にするため、途中へ画像を追加・削除して表示 index が変わっても
同じファイルを再解決できる。登録時 index は表示 / 高速化用 hint に限る。ZIP 系 entry は `/` 区切りへ
正規化して比較するが表示用表記は保持する。変換閲覧では cache ZIP を永続コンテナに使わない。
集約ビュー上の単独 `Image` は本の所属が確定しないため、元コンテナを開くまで対象外とする。
各行は安定 identity とは別に nullable な任意名称を持つ。名称の変更や解除はページ identity と
登録日時を変えず、空文字または空白だけの入力は名称なし (`NULL`) として保存する。
アプリ内で本 / ページをリネームした場合、および製本ページを並べ替えたり別の本へ移動した場合は、
最初のファイル変更前に旧 path → 最終 path の対応を `book_bookmarks.db` 内の永続 journal へ記録する。
ファイル操作成功後は同じ対応を identity へ適用し、journal 消去と同一 transaction で commit する。
異常終了・DB busy で残った entry は次回起動時に冪等に再実行する。ページ交換時は一時 identity へ
退避して一意制約との衝突を避けるが、journal には一時ファイル名を保存しない。別の本へ移したページは
新しい親をコンテナにする。
アプリ外で行われたリネームや移動は対応関係を確定できないため自動追従せず、missing 行として保持する。

### ネスト ZIP のツリーナビ (v1.3.0)

ネスト ZIP (ZIP 内に内側 ZIP/サブフォルダ) は、**フラット展開 + 章区切りセルをやめ**、
`entry_name` の `/` 区切りでメモリ上にツリー (`src/zip_tree.rs` の `ZipTree`) を組み、
現在階層だけを `materialize_level` で表示する。子コンテナは `ZipDir` セルになり、
Enter/ダブルクリック/ゲームパッド/Ctrl+↑↓(本またぎ)/Backspace でツリー内を移動する
(状態は `ZipNavState`、`App.zip_nav`)。**`entry_name` は一切変えない**ので回転/補正/
レーティング/タグ等の永続キーは不変 (DB 移行不要)。見開きペアリングは `self.items` が
現在の本のページだけになるため本ごとに自動リセットされる。詳細は
[nested-zip-tree-plan.md](nested-zip-tree-plan.md)。

§1.675/§1.676 S1〜S3（実装・自動検証済み）: main の ZipDir のダブルクリック・Enter・パッド決定は
`activate_main_zipdir` を共用する。「ページを表示」の実効値が ON なら、collapse 後の階層に
直下ページがある場合に既存の index 準備・本の構成・表示許可を経て開く。内部フォルダと入れ子書庫は
同じ扱いで、画像のみ実フォルダ用の設定には依存しない。構成順と最終可視集合を満たす最初のページを
採り、表示可能なページがなければその階層の一覧に留まる。子の本へ自動で潜らない。
S2 では内部本ごとに読書位置を保存し、直接 open は `book_open_resume`、fullscreen 内部 DFS は
`book_nav_resume` に従う。slideshow は先頭から開く。保存ページは構成・★を含む最終可視集合で検証し、
復元できなければ通知付きで先頭へ、表示可能ページがなければ一覧へ戻る。
S3 の複数ウィンドウモードでは、本候補を独立ビューアで開き、main の一覧・選択・位置・nav・★を変更しない。
子本だけの分岐と★固定中は従来の一覧移動を保つ。独立側は literal prefix と raw scope を初回 install 前に
解決し、列挙→hydration→構成→resume→表示許可へ同じ要求を渡す。消失・scope変更・表示ページなしは
通知して初回 open を終了し、root や子本へ代替しない。取消・遅着は所有 context の要求だけを終了する。
変換元の再解決・cache確認・RAR probe は既存 archive worker と lease を使い、scopeを変換完了まで保持する。
内部キーは論理元書庫＋case を保持した raw prefix とし、変換 cache の更新でも再利用する。
root の既存キーは変更しない。fence の保存済み／未保存結果は構成待ちの前に request へ固定し、待機後は再照会しない。
構成採用中も同じ request owner が activation／DFS を保持し、保存ページの拒否は採用完了後に通知付き先頭へ進む。
管理 rename／move／copy／delete は内部キーと Archive PageIdentity を同一 transaction で扱い、cache 削除では消さない。
読書履歴と metadata export/import の対象は変えず、内部の位置を外側の履歴進捗・メーターへ流用しない。
本候補になった後で `BookScopeKey` を検証し、非対応名ならその階層を `ExplicitList`／`List` で表示する。
Chosen を維持し、理由のログと情報通知を 1 回出す。OFF／分岐等の非本候補は scope 検証しない。
履歴・アドレス・Backspace・refresh・ブックマーク・Required leaf・一覧の Ctrl+↑↓ はこの直接表示入口を使わない。

§1.938: ZipDir の明示的な「一覧を開く」は `ZipDirOpenRequest::ExplicitList` を同じ activation owner へ渡し、
本候補の判定だけを外す。両モードとも子本だけの分岐と同じ一覧移動を通り、出発階層を Chosen として記録する。
★固定中の一覧移動・別 context 投影中の拒否も通常 activation と同じ。評価一覧の ZipDir は既存の
`open_rating_view_zipdir` を通し、外側書庫の列挙後に対象 prefix の一覧へ入り、評価一覧への帰路を保持する。
親 P から一覧で A に入った後に子本 B を通常 open すると A に Chosen が付き、閉じると A の一覧へ戻る。
A のページを直接開いて閉じた場合は P の一覧へ戻る。ZipDir の「ページを開く」は従来の警告を保つ。

§1.936 は、この「直下ページなしの分岐は main の一覧」という行き先を、一覧から開く ZIP 系の
root にも適用する。ZIP/CBZ・直読み RAR・変換後の ZIP の木を取り付けた直後に同じ述語で分類し、
collapse 後の階層に直下ページがなければ、準備中の別窓を閉じて main でその階層の一覧を開く。
空の書庫も一覧になる。直下ページがあれば、単一フォルダの書庫や画像とフォルダが混在する書庫も
従来どおり別窓で開き、main は親一覧のまま。構成などで表示ページが 0 になり初回の別窓 open を
実際に終了した場合は「この本には表示できるページがありません」と通知する。

main が ZipDir を選んで main 内を移動する分岐の出発階層だけに `ZipListChoice::Chosen { rows_above }` を記録する。
独立ビューアへ渡す分岐では記録を作らず、新 bundle の全階層は `Unseen`。独立 close は main の帰還を発行しない。
記録は同じツリー内の DFS とソート・ピン再表示では維持し、refresh・履歴復元・同一書庫内への
ブックマーク／Required jump では破棄する。★固定の退避には同行するが、固定中は帰路を発行しない。
独立 bundle の build・fork・promote は独立側の記録（退避中の `saved_zip_nav` も含む）だけを消す。
本ブックマークから開く場合は完全な `entry_name` の prefix を `ZipNavState` へ渡して対象階層を
materialize してからページを解決するため、現在表示中とは別の ZIP 内階層にも左パネル / 横断一覧の
どちらからでも移動できる。`/` を含まない直下 entry の親は空 prefix (= ZIP root) とする。
非空 prefix は `ZipTree` に存在することを確認してから `ZipNavState` を変更し、stale な保存 entry では
現在階層と現在一覧を維持する。保存値に `\` が混在していても prefix 解決前に `/` へ正規化する。
外側 ZIP の解析済み中央目次は `(path, mtime, size)` を identity とするプロセス共有 8 書庫 LRU に置く。
フォルダ / 外側コンテナ移動で破棄するのは context が使った内側 ZIP bytes だけであり、変更されていない
外側 ZIP の目次を別ウィンドウの移動から失効させない。

### 全画面の本移動で巻フォルダだけの書庫へ入る (§1.1041)

§1.1053 (実装済み・統括のテストと独立レビュー待ち): 本の移動先に直下ページがある場合は、
列挙済みのその場での再表示も、列挙待ちの再表示も、同じ `DeferredFsReopen` の着地決定を使う。
`book_nav_resume` が「続きから」なら有効な保存位置、保存なし・「先頭から」なら先頭の表示可能ページ、
明示的な Last は保存位置より末尾を優先する。本の構成・見開き・非表示ページの扱いは既存 resolver のまま。
列挙済みでも hydration が未完了なら Saved はその既存継続が保持し、FIFO fence 採用後に保存位置を捕捉する
(r2、Smart の採用直後に古い DB 値を固定する経路を修正。統括のテストと独立レビュー待ち)。
兄弟・Ctrl+↑↓・一覧順・スクリプト・末尾を越える送りで共通。以下の章降下時の先頭規則は維持する。
担当は cargo の build / check / test / nextest を実行していない (fmt のみ)。

Ctrl+↑↓ と末尾の「次のフォルダ・本へ進む」で移動先の書庫を全画面で再開するときは、
直下が巻フォルダだけなら、書庫内の Ctrl+↓ と同じ `ZipNavState::dfs_step_to_images` と
`BOOK_READING_PAGE_ORDER` で最初の画像を持つ階層へ降り、その先頭ページを表示する。
巻の中もフォルダだけなら同じ DFS を続ける。Ctrl+↑ でも着地は先頭の巻の先頭ページ。
ZIP、直接閲覧 RAR、変換キャッシュ RAR は同じツリーと規則を使う。PDF は階層を持たない。
降下後も通常のナビゲーションスタックを保持し、次の Ctrl+↓ / 境界送りは次の巻へ続く。
入口は既存 `ArchiveBookEntry::Activation / Dfs` で区別し、列挙待ちは
`DeferredFsTarget::First(entry)` がその意図を保持する。降下後は既存の
`CurrentArchiveBook` / `ArchiveBookEntry::Dfs` へ渡し、最初の巻が構成によって全ページ
非表示なら `ArchiveDfsContinue` で次の巻を探す。
巻名に `BookScopeKey` が拒む `:` 等がある場合も階層を採用し、理由をログへ記録して、
本の scope なしでその階層の先頭の可視画像系ページへ着地する（§1.1047、既存の書庫内 DFS と同じ契約）。

階層の採用・ページ索引・本の構成の準備は既存 owner に任せ、準備中の全画面継続と
閉じた場合の取消も同じ要求で管理する。新しく選んだ巻は、外側書庫の保存位置を流用せず
先頭から表示する。スライドショーの再開はその準備完了後。
画像がどこにも無ければ行き先なし。直下画像が評価等の一覧フィルタで隠れた場合も、
「巻フォルダだけの分岐」とは見なさず、従来の行き先なしを維持する。

これは全画面を継続するフォルダ移動だけの着地規則である。通常の一覧からの Enter・
ダブルクリック（「ページを直接開く」ON/OFF の両方）、sidecar 復元の自動全画面では
Activation を使い、§1.936 の巻の一覧を維持する。呼び出し元・非同期完了通知の監査は
[境界送りの計画 §1.1041](boundary-advance-1023-plan.md#11041-rar-調査で確認した-2-件の修正2026-12-11) を参照。

### 拡張子 → 扱いの対応 (comic-book 別名を含む)

`scan_directory` (`src/app.rs`) はファイル拡張子で次のように分類する:

| 拡張子 | 扱い | GridItem | 根拠 |
| --- | --- | --- | --- |
| `.zip` / **`.cbz`** | ネイティブ ZIP (変換不要で最速ブラウズ) | `ZipFile` | `folder_tree::is_zip_extension` |
| `.pdf` | ネイティブ PDF | `PdfFile` | `ext == "pdf"` |
| `.rar` / **`.cbr`** | 非ソリッドかつ入れ子なしなら直接閲覧。それ以外は ZIP 変換キャッシュ | 外側は `ConvertibleArchive{Rar}`、内側は `ZipImage` を再利用 | worker の `rar_loader::inspect_for_direct_read` + `zip_loader` 末端 dispatch |
| `.7z` / **`.cb7`** | クリックで ZIP 変換 | `ConvertibleArchive{SevenZ}` | 同上 |
| `.lzh` / `.lha` | クリックで ZIP 変換 | `ConvertibleArchive{Lzh}` | 同上 |

comic-book 別名 (`.cbz`/`.cbr`/`.cb7`) は実体フォーマットと同一扱い。**CBZ は ZIP と同じ
ネイティブ閲覧経路**に乗るので `is_zip_extension` を見ている箇所すべて (`is_virtual_folder` /
`load_folder_with_scan` の分岐 / `build_and_save_one` のサムネ catch-up / ネスト ZIP 再帰) を
通す必要がある。`.cbt` (tar) / `.cba` (ace) は未対応。

### 入れ子アーカイブの再帰展開 (v1.3.0)

アーカイブの**中に別のアーカイブ**が入っているケースの扱い:

| 外側 | 入れ子 | 挙動 |
| --- | --- | --- |
| 非ソリッド RAR/CBR | なし | **直接閲覧**。`GridItem::ZipImage { zip_path: 元 RAR, entry_name }` を使い、永続 ZIP キャッシュは作らない |
| ソリッド RAR/CBR、または入れ子あり RAR/CBR | 任意 | 設定に従い ZIP 変換キャッシュを作成して閲覧。既定は確認なしの `Convert` |
| ZIP/CBZ | ZIP/CBZ のみ | 従来どおり**無変換**でネスト ZIP ツリー表示 (`entry_name` 不変、一般ケース最速) |
| ZIP/CBZ | RAR/CBR/7z/CB7/LZH/LHA を含む | 列挙 (`enumerate_image_entries_detailed`) が `has_foreign_archives` フラグを立て、`finalize_zip_enumerate` → `offer_zip_foreign_archive_conversion` が **`ArchiveFormat::Zip` で設定に従い変換を提案・開始**（既定 `Convert` では確認を省略）。キャンセルしても非 ZIP の中身が見えないだけでツリー閲覧は継続できる |
| RAR/7z/LZH | 任意のアーカイブ | 変換時に**再帰展開** (従来は skip で中身が消えていた) |

変換器 (`archive_converter`) の再帰展開は `ConvertCtx` + `expand_{zip,rar,7z,lzh}` で行い、
入れ子は一時ファイル化 (`tempfile`) してから対応リーダーで開く。出力 cache ZIP には
**フラットな literal エントリ名** (`"books/inner.rar/p01.jpg"`) で書くので、ツリー表示は
`/` split だけで入れ子アーカイブが「本」ノードになる。要点:

- 深さ上限 `MAX_NESTED_ARCHIVE_DEPTH` (=8)。閲覧用 cache 変換は、超過・壊れた・
  パスワード付き入れ子をログ + skip して従来の寛容な表示用変換を維持する。
- 「ツール > ZIP ファイルに変換」の sibling / batch 経路は
  `ConvertOptions { no_clobber: true, verify: true }` を使う。`verify` は
  `ConvertCtx.strict` も兼ね、入れ子展開失敗、アーカイブエントリ読取失敗、
  LZH の未対応圧縮方式 / CRC 不一致、深さ超過を伝播する。変換完了後は一時 ZIP を
  publish 前に開き直し、画像数一致と全画像の終端 / CRC を検証する。どれか失敗すれば
  `TmpCleanup` が一時 ZIP を削除し、同名 `.zip` は残さない。
- **読み戻し**: cache ZIP の literal な `".zip/"` 入りエントリ名は、`read_entry_bytes` の
  **exact-name fallback** (NESTED_CACHE 未ヒット時にフルネーム直接読みを先に試す) で
  解決される。`".rar/"` 等の境界はそもそも分割対象でないので直接読みになる
- 変換済み ZIP の再オープンは `load_zip_as_folder` 冒頭の `try_archive_cache_lookup` で
  cache ZIP へ振り替え (`archive_source_override` = 元 ZIP)。mtime/size 不一致なら miss
  して通常経路 → 列挙で再検出 → 再変換提案
- ループガード: cache ZIP 自身 (`archive_cache::is_under_cache_root`) と
  `archive_source_override` 表示中は提案しない
- `zip_tree::segment_is_archive` は `.rar/.cbr/.7z/.cb7/.lzh/.lha` セグメントも
  アーカイブバッジにする (展開済み cache のフラットパス由来)
- 実機サンプル生成: `python scripts/make_nested_archive_test.py` (7z 系は 7-Zip、
  rar 系は WinRAR が必要)

**受容済みトレードオフ (設計時合意、Codex P2 で再確認)**: 非 ZIP 入れ子を含む ZIP を
変換すると、ページの永続キーが `元ZIP::entry` から `キャッシュZIP::entry` に変わる
(回転/補正/レーティング/タグの紐付け基準が変換後キーに移る)。変換**前**にその ZIP で
付けた編集は変換後ビューに現れない。RAR 等の入れ子を含む ZIP は元々中身が見えて
いなかった = 編集対象になりにくく、実害は限定的と判断して受容。純 ZIP-in-ZIP は
無変換のままなので一般ケースの entry_name 不変は維持される。

### 変換アーカイブ閲覧中の current_folder と「ユーザー視点パス」の二重化

RAR/CBRは最初のファイルから開く（2026-10-09利用者決定、§1.355）。共通RAR scan workerで
secretなしのvolume headerが後続巻と示したら、scan・Direct・cache・変換前に拒否し、header解決の
最初のファイル名を案内する。通常・履歴・Smart・Rating・Collection・ブックマーク・起動・別ウィンドウ・
password retryの共通scan入口に適用する。ヘッダー暗号化で番号を読めない場合はファイル名から推測せず、
password後に画像も展開対象の入れ子も無ければ「画像が見つかりません。分割RARの場合は最初のファイルを開いてください。」
と通知・logする。part1／単巻のDirect → 有効cache（DBの実ZIP path）→ 変換は維持する。
後続巻の公開済み位置・ページ編集が参照できなくなる制約は利用者受容済みで、削除・移行・互換探索はしない。
後続巻サムネイルの先頭巻解決は維持し、メーターだけsource ownerのtyped header証明がSubsequentのRARセルでは非表示にする。
パス差では判定せず、First（単巻を含む）／Subsequent { first }／UnknownEncryptedを保持する。
Remote、別窓bookmark cache hit、固定snapshot移動もcache採用前に同じ証明を検証する。
固定範囲のcache missで変換しない契約と、thumbnail／pinのsource解決は維持する。
固定範囲の先頭巻cacheは元RARのsnapshot identityと実ZIP backingを既存のtyped archive prepareへ渡す。
snapshot自身のgeneration／entryを成功採用まで検証し、一時的なinternal-nav flagに遅延採用を依存させない。
DFSは拡張子大小やpart風の名前で絞り込まず、header証明で後続巻を除外する。
UIスレッドのI/Oや新しい状態は追加せず、既存のモーダルowner・取消・成功時採用境界を維持する。
別ウィンドウ本ブックマークcache hit／★固定のcache-only等も採用前に同じheader証明で後続巻を拒否する。入口ごとの扱いは[入口表](book-resume-meter-plan.md#入口と採用前の共通証明)参照。

変換ZIPの保存失敗は、操作・元書庫・一時ZIP・保存先・元OSエラーを既存loggerに記録する。
Windowsのpublishは捕捉済みHRESULTからWin32 codeを保持し、UIには
「変換したZIPを保存できませんでした。保存先が使用中か、読み取り専用か、書き込みが許可されていません。」
と通知する。閲覧cacheと明示sibling／batchの共通処理であり、既存ZIPを先に削除しない。
明示変換の同名ZIP拒否（no-clobber）は従来の専用メッセージを維持する。

ソリッド・入れ子あり・暗号化 RAR/CBR と 7z/CB7/LZH/LHA を開くと無圧縮 ZIP に変換し
(`archive_cache\<hash>\book.zip`)、以降はそれを通常 ZIP として開く。このとき **`current_folder` は
キャッシュ ZIP を指す**が、ユーザー視点 (address bar / BS の親 / 次回起動の復元) では
**元アーカイブ** を見せる必要がある。両者は `archive_source_override` で橋渡しする
(`open_archive_via_cache` が set、`effective_folder()` =
`archive_source_override.or(current_folder)`)。

保存先の未設定時の一括エクスポートと、画像結合の先頭画像の保存先は元書庫のあるフォルダを使う (§1.1014)。
前回の保存先や明示した保存先を優先し、通常 ZIP/PDF の既定は変更しない。

一覧採用時の★フィルタ一時解除（入場・帰還）の共通判定は、`install_loading_items_inner` で
`current_folder` と `archive_source_override` の組を確定した後、項目の設置・可視列の生成より前に
1 回行う。同じ backing の再読込では元書庫 alias を保持し、別の一覧では旧 alias を外し、
StagedArchive / SmartPhysical の採用は行き先の論理 source を反映してから判定する。
新しい backing と退場した本の alias を組み合わせて判定してはならない（§1.671）。
本の内部・ページ一覧では同じ anchor の一時解除を保ち、範囲外では解除前の評価条件を使う。
帰還・再読込では、戻り先自身の★で新しい一時解除を発動しない（§1.721）。
採用前 surface と採用済み行 producer が物理位置を所有する場合だけ、その時点の
`effective_folder()`（`archive_source_override.or(current_folder)`）を出発地点として渡す。
判定は `rating_filter_departure_is_physical` に集約し、surface の cleanup より前に捕捉する。
検索結果・履歴・ブックマーク・評価一覧 root・Smart root・サブ展開等の合成一覧では出発地点なしとし、
synthetic path の文字列だけでなく既存の surface／位置所有を見る。
Everything 結果 Root は最後の本の backing／alias を保持していても物理位置ではない。
採用済みの `EverythingPosition::PhysicalChild` は物理位置として扱い、同じ本の再読込や
その親への帰還では一覧の明示絞り込みを維持する。合成パス自体も引き続き除外する。
採用後の論理位置が出発地点と同じなら再読込、その祖先なら帰還と判定する。
判定はこの採用境界で `path_in_subtree_ci` による物理的な位置関係と準備済み ZIP nav を使い、入力経路ごとの
guard や追加の保存状態は作らない。既存 anchor の subtree 内なら一時解除を維持する。
同じ場所の ZIP 再採用で anchor が内部 scope にある場合だけ、準備済み `ZipNavState` の
移譲を根拠に後段の ZIP 範囲判定へ委ねる。フォルダ（名前が .zip でも同じ）・PDF 等では
範囲外の anchor を復元する。祖先への帰還も範囲外なら復元する。
子孫・兄弟・無関係な場所への移動と出発地点のない起動時・synthetic 起点は、
従来どおり移動先の★で発動可否を判定する。明示的な本への入場時の一時解除も維持する。
保存済み `settings.rating_filter` は変えず、一時解除の所有者も既存の viewer context のまま。
Everything の結果帰路は既存の明示復元を使い、synthetic surface の論理位置は
`EverythingPosition` に従う（最後の物理 backing / alias は結果採用後も保持される）。
簡素化として既存の採用境界の順序を揃え、追加状態・待機・再試行・帰路ごとの解除処理は作らない。
操作の組み合わせを増やす変更ではないため、新たな modal も不要。まれな失敗は既定の
ログ・通知の方針を維持し、未採用・取消・失敗のための回復機構を追加しない。

ZIP の一括採用（F5・変換書庫 backing・Smart 等）は `install_prepared_zip_grid` から
準備済み nav を引数で移譲し、`install_loading_items_inner` の既存の可視列生成直前に
`zip_nav` 設置 → `maybe_restore_rating_filter_after_zip_level_change` → 可視列生成を行う。
F5 で内部階層が消え、`refresh_prefix` が祖先を選んだ場合も、この判定で範囲外の anchor を
復元する。ここでは新規の一時解除を発動せず、二度目の可視列再構築も追加しない。
ZIP 内の軽量階層移動は `install_loading_items_inner` を通らない。
`install_zip_current_level` でも、移動先の `zip_nav` が確定した後、可視列を作る前に
`maybe_restore_rating_filter_after_zip_level_change` を 1 回呼ぶ（§1.671 追加P2）。
範囲判定は論理 archive root と `nav.current()` の実効 prefix から組む本キーだけを使い、
後段のアドレス表示や見開き設定の読込には依存しない。root が A/ へ collapse しても、
範囲キーは `outer.zip/A` のまま。本の★の保存先は root では外側 ZIP を指す従来規則を
維持し、その保存先キーを範囲判定へ流用しない。解除後に二度目の可視列再構築を追加しない。
Direct PDF のパスワード待ちは未採用なので、Cancel / Parked でも元の本の一時解除・
可視列を保持する。既に PDF / 空の shell を採用した Legacy の終端解除は維持する。
Everything 起点の入れ子階層は、通常mainで履歴sourceを得られず項目の採用が止まる
別の未解決境界がある。今回の階層帰路修正の成功範囲には含めず、詳細と再現証拠は
[§1.671追補](next-release-backlog.md) に記録する。

直接閲覧 RAR/CBR は `current_folder` がheaderで確定した元アーカイブ（分割なら先頭volume）を指す。
typedな履歴／一覧遷移ではクリックした論理pathを`archive_source_override`へ保持する経路もあるが、
読込・ページ・読書位置keyは実際のRAR backingのままにする。現在開いているコンテナの判定には
`is_open_as_container` を使い、静的な一覧分類用
`is_virtual_folder` は RAR を false のまま保つ。ページ DB / sidecar キーは常に
`ZipImage.zip_path::{entry_name}` で作るため、直接閲覧は `{元 RAR}::entry`、従来の変換
キャッシュ閲覧はリリース済みデータと互換の `{cache ZIP}::entry` になる。両経路のキー parity
は既存データの明示 migration が必要なので、ここでは追求しない。
明示メタ情報exportでも、DB上で実際に見つかったsource/cache originを優先してbundleへ記録し、
直接閲覧RARのsource keyを変換cache keyへ読み替えない。
importは選択originへ復元する前に対象ページ区分のsource/cache両prefixを消去し、以前の変換閲覧で
残ったcache側の評価・タグ・編集状態と直読みsource側の新値を併存させない。

新しく「現在のフォルダ」を永続化・ナビゲーションに使う箇所を足すときは、`current_folder` を
直接使わず **`effective_folder()` を使う** こと。過去に漏れた実例:

- **`last_folder` (旧復元値と互換 carrier)**: `start_loading_items` の保存で `source_path` (= キャッシュ
  ZIP) を入れていたため、再起動で `archive_cache\..\book.zip` を素の ZIP として開き、address に
  キャッシュパスが漏れた。`effective_folder()` を保存するよう修正。
- **明示一覧の起動復元 (`startup_list_restore`)**: 「前回終了した場所」は main で最後に
  明示した物理フォルダ／本／ドライブ一覧と、その一覧のカーソルを復元する。本を直接ページ
  表示するための内部 load、読書中の本移動、reload は更新しない。本一覧を明示表示する要求を
  main が受理したら採用済みの本一覧へ更新する。検索／Collection／Smart 等の合成 root と、
  そこから直接ページ表示中は直前の物理一覧を保持し、実際に物理子の一覧を明示した時だけ更新する。
  F12 linked の表示先切替と independent viewer は main の復元先を変更しない。
  ZIP は現在の実効 prefix と cursor を対で保存する。変換書庫は元 source を保存し、cache ZIP の
  hydration は `InternalHydration(Box<StartupListIntent>)` として、同じ request が元の意図を
  所有する。Collection の Ctrl+↑↓ も Folder／ZIP／prepared PDF の hydration 自体では通知せず、
  physical-child の採用後に元の意図を一度通知する。sidecar 待ちは同じ既存 continuation が受け取る。
  materialization は内側の RestoreList を投影し、同期列挙でも保存 prefix の行を
  最初から作る。hydration 自体は記録せず、override と surface 採用後に既存列挙 request へ
  元の意図を渡すか、同期採用の tail で一度記録する。`InternalInstall` だけで prefix を落とす
  経路や、root の行を作ってから階層を作り直す経路は使わない。EPUB、password、sidecar 等の
  continuation も同じ意図を保持する。
  旧値は初回だけそのまま移行し、現在の auto-open 設定で過去の一覧を推測しない。
  tray 格納で main の静止画読書を閉じる場合も、本一覧を明示しておらず保存先がその親一覧なら、
  既存の親戻りを使って親一覧へ戻す。これは自動復帰なので一覧 record を採用し直さず、
  親の cursor と読書位置を保持する。明示済み本一覧、動画、detached／switching は従来どおり。
  画像のみフォルダを本として直接開く場合も同じ親戻りを使う。判定は採用済みの一覧と保存済み親一覧に基づき、
  読書中に画像フォルダの自動オープン設定を変更しても復帰先は変わらない。
  tray 復帰そのものは起動復元を実行しない。
  所有契約と完了した自動検証、利用者の実機確認手順は [起動復元の所有設計](startup-restore-target-plan.md) を参照。
- **起動時復元のルーティング**: `App::update` 初回フレームは `load_folder` ではなく
  `load_folder_or_convert_archive` を通す。元アーカイブパスを渡すとキャッシュ参照 →
  `open_archive_via_cache` で開き直し、キャッシュが無ければ変換ダイアログを出す。
  `archive_file_handling` が `Convert` の場合は Confirm 画面だけを省略して自動変換する
  (変換中の進捗 / パスワード入力 / エラーは引き続き表示)。`Ignore` の場合は
  キャッシュヒットも含めて変換アーカイブとして開かない。
- **`resolve_openable_path` / `is_convertible_archive_path`**: 起動復元・アドレスバー入力で
  変換アーカイブを「開けるパス」として返す (ネイティブ ZIP/PDF を判定する `is_virtual_folder`
  とは別関数)。これが無いと変換アーカイブのパスが親フォルダに丸められて本を開き直せない。
- **Ctrl+↑↓ / 兄弟移動**: `archive_file_handling` が `Ignore` 以外なら、
  `folder_should_stop` と `sorted_subdirs` は RAR/CBR/7z/CB7/LZH/LHA も ZIP/PDF と同じ
  コンテナ候補として扱い、`App::load_folder_nav_target` から
  `load_folder_or_convert_archive` へ渡す。`Ignore` では一覧スキャンと同じく候補から外す。
  現在開いている実ファイルは、`Ignore` や同名フォルダ/ZIP 優先で着地候補から外れても
  ツリー順の起点として保持する。別窓の静止画 viewer では、RAR/CBR は画像を含む直読み可能な
  アーカイブか、画像を含む検証済み変換キャッシュがある場合だけ着地できる。直読みを優先し、
  変換が必要な未キャッシュのアーカイブには着地しない。RAR header 検査が失敗したときも
  着地しない。判定とキャッシュのページ検証は DFS worker 上で行い、同じ移動内の列挙・
  停止判定・target 作成で判定結果を再利用する。別窓の読込では検証済み backing を直接渡し、
  UI thread でキャッシュ DB を再照会しない。
  通常フォルダ一覧には分割 RAR の後続パートも実ファイルとして表示するが、フォルダ横断では
  同じ本へ何度も停止しないよう後続パートを候補から外す。この判定は DFS worker で指定された
  ファイルの RAR header `volume_info()` を確認する。`unrar` の `is_multipart()` /
  `first_part()` は `Vol.2.rar` のような通常ファイル名にも一致するため、名前判定は header を
  確認する候補の絞り込みにだけ使う。
- **分割 RAR の表示とオープン**: 通常フォルダ一覧の UI 側 scan は RAR header I/O を行わず、
  `.rar` / `.cbr` をすべて表示する。後続パートを選んだ場合は open worker が
  `volume_info() == Subsequent` を確認した後だけ先頭パートへ正規化し、先頭を選んだ場合と
  同じ本を開く。inspection / enumerate / read / convert、サムネイル用の直接読込／変換cache
  参照も同じ正規化境界を使う。`None` の単体 RAR は、外側の名前が `Vol.2.rar` 等でも
  選択されたファイル自身を開く。一覧の遅延フィルタや判定完了後の再読込は行わない。
- **フルスクリーン Ctrl+↑↓ 中の未変換アーカイブ**: 変換キャッシュが無くても
  `archive_file_handling == Convert` により確認なしで変換できる場合は、直前ページの
  holdover と nav lock を維持し、変換完了後にキャッシュ ZIP を開いてフルスクリーンへ
  復帰する。確認ダイアログ、パスワード入力、エラー、キャンセルなどユーザー操作が
  必要な状態へ入った場合は復帰予約を破棄し、従来どおり一覧/ダイアログ操作へ戻す。
  staged 本移動は別の既存 owner が採用前の本を保持するため、通常静止画全画面ではその
  viewport 上に確認・パスワード・エラーを表示し、確定後は全画面で次の本の先頭に着地する。
  キャンセル時は元の本にとどまり、移動要求の終了後は前後に送れる。
- **書庫ダイアログの回収と描画先 (§1.1046・§1.1078 段1・§1.1065)**: `service_archive_convert` が ROOT の描画前 service
  段で一度だけ結果を回収し、completion が所有する viewer context で検査・採用・終端を行う。
  ダイアログを描かない native backdrop/embedded 等の早期 return でも回収する。
  main は通常静止画全画面なら既存 callback、通常表示/embedded/連動 F12 なら ROOT、
  独立した窓の要求はその窓の viewport に描く。native 動画は presenter 上に文書ダイアログを出せないため、
  **変換中を含む可視相すべて**で所有 context の native 表示だけを退き、進捗と取消を描く。
  表示終了は通常 close の要求取消から分離し、Smart の採用待ち transition と Collection の sequence を保持する。
  Collection の移管済み `PreparedCollectionPhysicalNavigation` は、独立した窓でも受理済み目的地と採用権限を保持する。
  backing の Direct / Cached / Converted を型で区別し、Direct / Cached の通常列挙は非表示のまま門の外に置く。
  source/generation/sequence/revision/exact target の既存検査を緩めず、主一覧や兄弟の投影で検査しない。
  成功・取消・失敗画面の close・所有窓の close・Remote は同じ所有者の終端へ接続し、lock と復帰予約もその context で外す。
  viewer の presentation だけの close は復帰予約・自動送りだけを退役し、同じ context での worker / 一覧採用を保つ。
  実際の owner context / window の破棄は全取消。staged owner の stale 判定も所有 context の履歴で行う。
  ROOT の描画は検索の Esc router より前の conversion 段で行う。embedded 等の早期 return は
  return 前に描き、通常経路と排他的にして一 pass 一回を保つ。update 後の owner 段では重ねて描かない。
  直接読める RAR では全画面を抜けるための処理や変換確認を追加しない。
  初回差分への独立レビューは REVISE（設計担当から受領）。修正差分の再レビューは未受領。
  自動実行は設計担当の共有 runner、実 OS viewport/native presenter は別途実機で確認する。
- **変換中の開く操作 (§1.1078 段1)**: `archive_convert_dialog_visible()` を既存の共通 admission に使う。
  見える走査・確認・パスワード・変換・エラーの間は、一覧・履歴・しおり・別窓・F12 などから新しい開く操作を受け付けない。
  起動引数・二重起動は既存の最後1件保留、MCP の `open_in_viewer` は拒否応答。取消・Esc・所有窓の close と Remote 接続は既存の終端へ通す。
  見えない走査は門の外のまま。可視化は同じ要求の所有を照合し、先に受理した未解決の activation などが終わってから service で行う。
  受理済みの別 context の継続は、所有者照合と modal / 変換枠の判断を close・取消より先に行う。
  変換も新しい modal も不要なら採用し、必要な枠を取れなければ旧表示を保って拒否で終える。再開 queue は作らない。
  背景読み取りと兄弟の再生は継続する。段1では既定を保ち、段2で新規の既定を `Convert`（旧 bool true）へ変更。
  v6.3.0 の境界をまたぐ保存済みの `Ask` は一度だけ移し、`Ignore`・`Convert` と移行後の選び直しは保つ。
  `UpgradeOrigin` が BootSource で新規と版記録のない保存済み設定を区別し、後者には前例2つの移行も適用する。
  後者の既読版は書庫の告知の版定数から求めた直前の区切りとし、書庫の変更以降の累積告知を閉じるまで保つ。移行判定の0.0.0は維持し、新規は今の版で初期化する。復旧失敗・非互換の起動は対象外。
  slideshow・連続 scroll・EOF が新しい送りを始める場合も、副作用前の門で断り、別経路へ fallback しない。
  timer・連続 scroll・進捗 ring も、拒否後に即時 / 0ms の再描画を反復しない。保持した期限は modal の解除通知で再評価する。
  独立 Collection の応答待ちでは、所有する採用権限を残して全画面復帰・slideshow・累積送りの予約を退役させる。
  準備済み root delivery が欠ける Collection の採用は表示変更前に拒否し、panic にしない。
  全入口と取消後の戻り先は [設計 §8](archive-auto-cache-1078-plan.md#8-段-1-の実装前入口監査-2026-12-14) を参照。

---

## 2. 仮想フォルダの展開

### 2.1 ZIP / 直接閲覧 RAR を開く (`App::load_zip_as_folder`)

#### 親一覧の位置保存と履歴復帰 (§1.328)

スマートフォルダの結果から直接開いたZIP / PDFの最上位では、BS・「上へ」・設定に従う全画面の
親一覧への直帰が同じSmart root復元を使い、開いた本を選択する。合成pathは通常open dispatcherで
復元ownerへ配送し、実directoryとして走査しない。ZIP内の子階層は従来どおりZIP navで一段ずつ戻る。
実Folder entry配下の本はそのFolderへ戻ってからSmart rootへ戻る。←の型付き履歴復元も維持する。

通常 item install と ZIP の先出し表示は `folder_history` (scroll / selected) の保存処理を
`save_leaving_folder_grid_position` に集約する。通常 install は `start_loading_items_inner` から呼び、
ZIP / 直接閲覧 RAR / 変換キャッシュ ZIP は、列挙待ち表示のために旧 items・選択・scroll・
`current_folder` を消す直前に同じ処理を呼ぶ。列挙完了時の空の旧一覧は保存対象外なので、
親の位置を上書きしない。取消・失敗で親に戻る場合も既存の復元処理を使う。
検索等の合成一覧は保存対象外という従来の境界を維持する。PDF は旧一覧を保持して採用時に
通常 install を通るため、追加の保存は不要。

これは session 内の履歴位置で、§1.335 の明示一覧の起動復元とは別の記録である。
`StartupListIntent` の運搬・成功採用はそのまま保ち、ここから復元先の採用を通知しない。
直接読書の `PageContinuation` でも履歴位置は保存するが、明示一覧の復元先は保持する。

レーティング一覧への ← / → replay は発行時の `effective_folder()` を
`RatingNavigationTransition.select_opened_path` に持ち、成功採用後に元コンテナの行を選んで
既存の ensure-visible を使う。変換書庫は cache ZIP ではなく元アーカイブのパスで照合する。
キーによる選択追従は維持し、数値 index による fallback は同じ ★一覧の再構築だけに限る。
Backspace の既存の opened-path 指定と Collection の anchor は変更しない。

Auto比率の★一覧では、同じ保存helperが `TopLevelGridView` の★段別session位置へ
選択キー・scroll・確定比率seedをまとめる。Rating installのtyped authorityから初回描画前に
比率を復元し、replay/Backspaceで同じ座標系の位置を採用する。古いindex sampleは引き継がず、
新rowsの統計を既存cache gateで検証する。詳細と同型調査の残件は
[Auto比率のsession復帰契約](auto-thumb-aspect-plan.md) を参照。

簡素化として、ZIP 専用の保存状態・rollback・新しい modal は追加せず、既存の保存処理と
復帰要求の owner に揃えた。同型調査の残件 (閲覧履歴・サブ展開の復帰 anchor) は
[backlog §1.328](next-release-backlog.md)
に記録する。実アプリでの確認は利用者による検証待ち。

```
1. `zip_loader::enumerate_image_entries(zip_path)`。RAR/CBR パスでは末端 dispatch により
   `rar_loader` の listing を使う
   - ZIP を 1 度だけ開いて全エントリをスキャン
   - **拡張子フィルタは `folder_tree::is_recognized_image_ext` に委譲**
     (ネイティブ + WIC + ロード済み Susie プラグインの対応拡張子すべて)
   - v0.6 以前はローカル定数 IMAGE_EXTS (jpg/jpeg/png/webp/bmp/gif) を
     持っていて HEIC / AVIF / JXL / RAW / PI / MAG が落ちる不整合があったが、
     v0.7.0 で修正済み。ZIP 内でも本体とフォルダスキャンと同じ画像集合が出る。
   - Susie プール未初期化時は `susie_loader::supports_extension` 内で
     `get_pool()` がブロックして init 完了を待つ (通常数百 ms、一度だけ)。
   - __MACOSX/ やドットファイル (._*) を除外
   - Vec<ZipImageEntry> を返す (path, uncompressed_size, mtime)
   - Windows ツール由来などで ZIP 内エントリ名に `\` が含まれる場合も、列挙時は
     `/` に正規化する。読み戻し (`read_entry_bytes` / `read_entry_from_archive`) では
     `/` で見つからない場合だけ `\` 名も試し、古い/非標準寄り ZIP との互換性を保つ。
   - 日本語 Windows ツール由来で UTF-8 flag が立たず CP932 の raw filename を持つ ZIP は、
     `zip` crate 既定の CP437 decode では文字化けするため、列挙・先頭画像・読み戻しの
     共通 helper で UTF-8 → CP932 → crate 既定名の順に解釈する。
   - 末尾 NUL 互換 (§1.1030): `decode_zip_entry_name` の復号後に、末尾の連続する
     U+0000 だけを除去する。途中の NUL は保持し、除去後が空の名前は画像対象にしない。
     区切り正規化後の名前でディレクトリを判定 (`nested/\0` → `nested/`) し、通常ファイル
     限定の経路では従来どおり symlink を除外する。読み戻しは既存の復号名 → 元 index
     キャッシュを共有する。ページのメタ・サムネイル・ピン・読書位置のキーは NUL なしになる。
     以前は画像として読めなかったため NUL 付きの既存キーの移行は不要で、legacy rename は
     NUL 除去自体では作らず、従来の CP932 復号差分だけを残す。
     病的な名前衝突に新しい処理は足さない。既存どおり生名の完全一致が優先し、復号名だけで
     衝突する場合はキャッシュあり (バッチハンドルを含む) で末尾 index、キーなし走査で
     先頭 index を決定的に選ぶ。
   - **v0.7.0 以降: 外側 ZIP 内の .zip エントリは再帰展開され**、
     entry_name は "chapters/ch01.zip/page01.jpg" のように親 ZIP 名を含む
     パスになる。内側 ZIP バイト列は zip_loader 内の LRU キャッシュ (256MB) に
     保持され、後続の read_entry_bytes で再展開せずに参照される。

2. **(v1.3.0〜) `entry_name` の `/` 区切りでツリー (`zip_tree::ZipTree`) を構築**
   - `.zip`/`.cbz` 境界も構造上はただのディレクトリ階層 (`entry_name` 中で既に `/` 区切り)。
   - 旧実装の「サブディレクトリで BTreeMap グループ化 + 章区切りセル挿入 +
     全エントリをフラットに ZipImage」は廃止。区切り用の疑似バリアントも v2.5.0 で撤去した。

3. ルート階層だけを `materialize_level` で items 化:
   - 冗長ラッパー (画像 0・子 1) は `collapse_redundant` で自動降下
   - 子コンテナ → `GridItem::ZipDir`、直下画像 → `GridItem::ZipImage` (コンテナ先・画像後)
   - image_metas に (mtime, uncompressed_size) を記録 (ZipDir は代表画像の meta)
   - `existing_keys` は `tree.all_cache_keys()` (全階層の entry_name + zipdir: キー) +
     pinned ZipDir の `#pin` キーを含める (`delete_missing` の存続基準)。ZipDir の
     pinned key は、直接画像 source と `FolderPinSource::ZipDir` の cascade leaf の両方を
     解決して追加する。pin の DB キーは **literal prefix を `collapse_redundant` した
     実効 prefix の合成パス** で、lookup は `lookup_many` 1 回に束ねる (per-dir 逐次 lookup
     は UI スレッドを dirs 数比例でブロックするため)
   - 階層内の移動 (enter/back/dfs_step) は `zip_nav_show_current_level` の軽量経路
     (`install_new_items`、`start_loading_items` を通さない)
   - **本ごとピン (Model B) のキー規則**: set 側は `App::pin_container_key()` =
     ルート表示なら `zip_path` (= 外側 ZIP の代表。親フォルダの ZipFile セルが引くキー /
     v1.2.x フラット UI のピンと互換)、本の中なら `zip_path` + 実効 prefix の合成パス。
     RAR/7z/LZH 変換キャッシュ ZIP を閲覧中は `zip_path` の代わりに
     `archive_source_override` (= 元アーカイブ) を root にする。これにより、変換後ビューで
     付けたピンが親フォルダの `ConvertibleArchive` タイルにも反映される。
     lookup 側 (`make_load_request` の ZipDir 分岐) は cell の literal prefix キーで
     `folder_pin_map` を引くが、`refresh_folder_pin_map` が実効 prefix で DB を引いた
     結果を literal キーへ **alias 登録**するので、単一ラッパー本でも一致する。
     ZipDir セル自体を `P` した場合は `source_kind=zipdir` に実効 prefix を保存し、
     通常フォルダの Folder source と同じ cascade で子の pin を辿る。
   - **★固定 (snapshot) との相互作用**: snapshot は items を `start_loading_items` を
     通さず差し替えるため、`activate_snapshot` が `zip_nav` を **take して
     `SnapshotState::saved_zip_nav` へ退避**し、at_origin の解除で `saved_items` と対で
     復元する。`snapshot_return_to_list_view` も (snapshot 内から開いた子 ZIP の)
     zip_nav を破棄する。退避しないと snapshot 表示中の BS が `zip_nav_back()` に
     落ちて stale な ZIP 階層を snapshot ビューへ上書きする
```

非同期。列挙 (`enumerate_image_entries`) は `d1a6e99f` 以降ワーカースレッドで行い
(約 1100 エントリで UI を 2.3 秒ブロックした実害があったため)、ツリー構築 + materialize は
純ロジックなので受信後に UI スレッドで行う。内側 ZIP バイト列は zip_loader 内の LRU
キャッシュに保持され、後続の read_entry_bytes / 深い階層のサムネ読み込みで再展開せず参照される。

内側 ZIP bytes のキーは、ローカルの内部名と Remote の物理 index chain のどちらも、
外側 ZIP の `ArchiveCacheKey` (path + 精密な mtime + len) を必ず含む。同じ path の外側 ZIP が
更新された場合は古い identity にヒットしない。列挙・先頭画像名・先頭画像 bytes・個別ページ取得・
Remote 候補の探索/解決/取得は、`open_archive_with_key` で外側の request reader と、その reader が
使う目次 template の slot key を一緒に取得する。その key を全階層の内側 bytes の lookup / insert と、
外側の CP932 復号名 index に使い、別途 path を stat して世代を取り直さない。stat / open に失敗した
場合は従来のエラー処理に任せる。mtime と長さが両方同じ差し替えは目次キャッシュと同様に検出できない。
目次 cache 内部の stat と file open の間の競合は既存の限界とし、再試行や二重 stat の照合は追加しない。
個別ページ取得は内側 bytes のヒット時も先に外側 template を取得する。warm 時は metadata / slot の照合と
reader clone だけで目次を再解析しないが、内側 bytes が残っていても目次が8書庫 LRU から退避していれば
外側目次を一度再解析する。先頭画像名取得も共有 template 経由とし、既存の毎回の目次解析を再利用可能にする。
ナビゲーション時の `clear_nested_cache()` はメモリ解放のために残し、更新検証の根拠にはしない。

バッチハンドル (`ZipArchiveHandle::Zip`) も同じ取得結果の reader と slot key を保持し、
全体読み・prefix 読みで復号名 index を共有する。CP932 名や末尾 NUL 名でも、各ページで
キーなしの線形走査を繰り返さない (初回に構築し、キャッシュ内にある間は O(1) で解決する)。

### 2.2 PDF を開く (`App::load_pdf_as_folder`)

PDF は **非同期**で開く:

キャッシュ済みページ数で一覧を先に採用する場合は、その要求で解決済みのパスワードも
同じ install で切り替える（`None` は旧値を消す）。採用拒否では変更しない。
直接 open・準備済み物理一覧・Smart の仮ページ／確定ページは、解決済みパスワードを
必須とする `prepare_pdf_visible_adoption` に集約し、context 切り替え後に設定する。
★一覧などに混在する `PdfPage` と `PdfFile`、フォルダの固定代表・検索代表が読む PDF は、
実際に読む PDF ごとに共通のパスワード選択を使う (§1.1230 / §1.1244)。同じ PDF の
検証済みセッション値を先に、別の PDF はその保存値を先に使い、保存値が無ければ従来の
別 PDF のセッション値も試す。サムネイルの優先・keep・idle upgrade と色判定の要求作成は
暗号文とセッション値を持つ `PdfCredential` を渡すだけで、復号しない。worker が
キャッシュだけで完了できず PDF を実際に読むときだけ解決する。画像・ZIP には渡さない。
全画面・再描画・本への追加・合成素材も同じ PDF ごとの選択規則を使う。
worker は 1 件の読込で得た値を描画・自動切り出し・ページ寸法の取得に使い回す。
直接開く処理などの `PdfPasswordStore::get` は従来の暗号文ごとの復号済み控えを保つ。
控えは保存しない。
一覧を作り直す通常の開き直し・再読込で失敗したタイルも再要求する。

直接 open と Smart で開く途中の値とその由来 (`Entered` / `Saved` / `Session`、値なしは `None`) は表示中の
`pdf_current_password` と分けて要求が所有する (§1.1242)。要求が失敗・取消・採用拒否に
なっても表示中の値は変更せず、一覧の採用時にだけ `None` を含めて切り替える。
採用済み仮ページの検証 (`CommittedVerification`) が拒否された場合は、その PDF の現在値を消す。
コレクションの再入力も、共通採用と prepared PDF 採用の両方へ入力値を明示して渡す。
履歴の子も同じ値を運び、採用前に表示中のパスワードを書き換えない。
一覧を採用できることを確認してから、表示中の値・保存値・PDF メタ情報を切り替える (§1.1258)。取得した採用 token はそのまま据え付けに使い、成功時の保存値の確定は PDF メタ情報の書き込みより先に行う。
「パスワードが正しくありません」は入力値または保存値を試したときだけ出す。
失敗・取消では保存値を変更しない。`PdfOpenPassword` は値と由来を一緒に持ち、
入力時の由来は `Entered { save }` とする。列挙要求、仮ページ検証の退避・復帰、採用準備、
sidecar の成功処理まで同じ要求値を渡す。context に別の入力記録は持たない。
成功処理は `Entered { save: true }` なら入力値を保存し、`Entered { save: false }` なら
現在の保存値があって異なる場合だけ消す。`Saved` / `Session` / 値なしでは触らない。
要求の取消・採用拒否では、入力の記録も要求と一緒に破棄する。
入力値の確認中に同じ PDF をもう一度開いた時だけ、未完了の要求が持つ `Entered { save }` を引き継ぐ。
別の PDF や取消済みの要求からは引き継がない。
セッション値での読み直しや入力のない遅い成功は保存値を変更しない。入力値は再試行の
override として渡すため、古い保存値を残しても自動再試行のループにはならない。
`pdf_meta` はこの後始末後の保存状態で書き分ける。
隣の本の先読みは保存値だけを解決し、セッション値の流用・入力要求はしない。
保存値があれば、保護を示すメタ情報だけでは先読みを skip せず、成功後も
`pdf_meta.password_required=true` とする。既存サムネイルがあれば従来どおり skip する。
ページ数キャッシュを用いた一覧の即時採用は維持する。

```
1. 即座に items = [] で画面を更新
2. 背景 admission で解決し、`PdfEnumerateCoordinator` で同じ `(実読込パス, password, want_direction)` の実行中 enumerate を確認する
   - cancel されていなければ新しい pool 要求を作らず waiter として合流
   - cancel 済み、または key が異なる場合は明示的に新規要求を開始
   - 時間窓と完了結果 cache は使わない
3. waiter ごとの `PdfEnumerateHandle` を pdf_enumerate_pending に保持
   - 各 handle は個別に drop / cancel できる
   - 全 waiter が離れた時だけ元の pool 要求を cancel
4. 毎フレーム poll_pdf_enumerate() で結果チェック
5. 完了結果を全 waiter へ配信。成功: GridItem::PdfPage を pages 分だけ追加
   パスワード必要: ダイアログを出して再試行
```

PDF ワーカーは別プロセス (`mimageviewer.exe --pdf-worker`)。プロセス間通信は
stdin/stdout の長さプレフィクス付きバイナリプロトコル。初回の子プロセス起動と readiness
待ちは `pdf-enumerate-nav` スレッド上で行うため、UI スレッドは pool 初期化を待たない。
列挙スレッド自体を起動できなかった場合も receiver へ明示的なエラーを返す。

pool は最初の PDF 操作まで初期化しない。設定数は 3〜10 (既定 5) で、App 起動時に
static snapshot へ固定し、遅延初期化時には設定を読み直さない。起動失敗した worker 枠は
初回を含め最大 3 回だけ再試行し、3 worker 以上を確保できなければ起動済み child も終了して初期化失敗を確定する。
以後の新しい PDFium 操作は Err になるが、アプリ本体、画像・動画・アーカイブ経路、保持済みの
PDF raster 表示は止めない。失敗理由と `<data_dir>/logs` は persistent notice で 1 回だけ示す。

各ワーカープロセスは最後に開いた PDF 文書を 1 冊だけ保持し、enumerate / render / analyze /
metadata 取得で共用する。再利用キーは `(path, password, mtime, file_size)` で、要求ごとに
filesystem metadata を取り直して全要素が一致した場合だけ再利用する。stat 失敗では保持文書を閉じ、
mtime / size を含むキーのいずれかが変わった差し替えやパスワード変更では開き直す。時間による解放や
context epoch による解放は行わない。

### 2.3 自動 1 ページ目フルスクリーン (`auto_fullscreen_zip_pdf`)

「通常フォルダにも既定のページ構成を使う」(`apply_default_spread_to_plain_folders`、既定 OFF) は
この直接表示・本扱い設定と独立する。ON でも `ProjectionRecipe`、ページ順固定、自動 fullscreen、
一覧/ツリー/アドレス指定・F12/複数窓の開き方と帰路は変えない。走査済みの実フォルダに保存された
ページ構成がないときだけ実効 `default_spread_mode` を使い、非本の flow は Paged のまま。
保存値を優先し、既定を DB に書き込まない。抽出一覧・ZIP/PDF/EPUB の規則は維持する。

環境設定のフル機能ウィンドウで「本をページ表示で開く」が ON、または複数ウィンドウモードが
ON のとき、**grid から ZIP/PDF を Enter / ダブルクリックで開く、または
起動引数 / SendTo / 外部ファイラから ZIP/PDF/対応アーカイブを直接開くと、ページ一覧
(L2) を経由せずページを直接フルスクリーン (L3) で開く**。追加設定
`auto_fullscreen_image_folders` が ON の場合は、表示上の項目が通常画像だけのフォルダも
同じくページ一覧をスキップして開く。MangaMeeya 風の「本棚 → 本を開く → 読む → 閉じて本棚」
フロー。開く位置は `book_open_resume` (続きから / 先頭から) に従う。
複数ウィンドウモードでは `auto_fullscreen_zip_pdf` の保存値は書き換えず、実効値だけを ON として扱う。
ただし一覧から ZIP 系の書庫を開き、collapse 後の直下ページがない場合は、別窓を閉じて main の
書庫内一覧へ進む（§1.936）。root の `ZipDir` だけの一覧、単一ラッパーの中の複数フォルダ、入れ子 ZIP、
変換済み書庫も同じ。PDF/EPUB・起動引数・受け渡し・履歴・ブックマーク・F12・本またぎの行き先は変えない。
明示コマンド「一覧を開く」は両モードで使える（§1.938）。ZIP/PDF/EPUB/対応アーカイブは
フル機能ウィンドウと同じ main の一覧移動を通り、別窓を新しく作らず、開いている別窓も変更しない。
ZipDir にも「一覧を開く」だけを出す。「ページを開く」は複数ウィンドウでは引き続き無効で、
キー、右クリック、リング、マウスジェスチャ、パッドの共通 `open_grid_container_with_mode` 入口で
理由をトースト表示し、RAR 変換開始や閲覧履歴更新を含む副作用を起こさない。無効化の理由は
`GridContainerOpenMode` ごとの共通関数で返し、ショートカット一覧もその判定を使う。
`auto_fullscreen` を受け取る既存の main dispatcher は、要求の受理後に
`pending_auto_fs_open` を今回の引数から必ず置き換える。`false` の一覧指定へ前の `true` を残すと、
ZIP では physical preflight の意図へ、PDF では列挙後の deferred open へ古い予約が移るためである。
一覧指定から設定の実効値を再参照してページ表示へ昇格させない。

- フル機能ウィンドウのグリッド open (`ui_main` ダブルクリック / `handle_keyboard` Enter) は
  `pending_auto_fs_open` を立てる。Folder は `load_folder_with_scan` が共通のscan分類述語で
  画像本と確定した場合だけ予約を消費してフルスクリーンを開き、サブフォルダ / 動画 / 音声 /
  ZIP/PDF / 変換アーカイブが混ざる場合は一覧表示にする。
- 複数ウィンドウモードのFolderは、Enter / ダブルクリック / gamepadが共通のtyped open planを
  通り、main-owned worker scanで先に分類する。画像本と確定したcompleted scanだけをdetachedへ
  一度だけ移譲し、混在Folderはsession/runtimeを作らず通常のmain navigationへ戻す。
- 複数ウィンドウの ZIP 系 RootBook の一覧 open は、main の出所・副作用と非破壊の source proof を
  `DetachedZipTarget::RootGridOpen`（変換中は `DetachedGridArchiveOpenRequestOwner.target`）から
  `DeferredFsTarget::RootGridOpen` へ渡す。入れ子変換キャッシュへの再入でも明示的に引き継ぐ。
  `install_prepared_zip_grid` は木の取り付け直後・構成/hydration/変換提案より前に判定し、直下ページなしなら
  `DetachedWindowRuntime` に `ListInMain` を置く。shell は Preparing のまま維持する。
  `update_active_viewer_context` の closure が戻った後、同じ lease がまだ Preparing の場合だけ取り出し、
  既存の loading-shell 取消で閉じる。main の source proof・未採用要求（DirectNavigation/★固定 grid 走査も含む）・
  ローカル操作の可否を照合し、既存の main archive pipeline へ `ExplicitList` で戻す。
  同じ pass の X/Escape は取り出しより先に既存の shell 入力で裁定され、park/置換/Remote を含む取消は終端を捨てる。
  main が既に移動していれば、その移動を維持して通知する。兄弟の別窓には触れない。
- 起動パス / 既存インスタンス転送 (`open_startup_path`) は、解決後の openable が
  ZIP/CBZ/PDF または RAR/CBR/7z/CB7/LZH/LHA、または追加設定 ON の Directory のときだけ
  同じ明示オープン意図を渡す。
  変換アーカイブは `archive_file_handling` に従い、`Ask` / `Convert` の場合だけ
  キャッシュヒット / 変換確認 / 自動変換の後で同じ deferred fullscreen 経路に入る。
  `Ignore` では明示オープンの自動フルスクリーン予約も立てない。
- `load_zip_as_folder` / `load_pdf_as_folder` がこれを `mem::take` し、enumerate 完了で
  先頭画像を開く既存の遅延機構 `fs_nav_after_pdf_enumerate` (`DeferredFsReopen`) に
  載せ替える。Ctrl+↑↓ フォルダナビと同じ consume 経路 (`finalize_zip_enumerate` /
  `poll_pdf_enumerate`) で `find_fullscreen_nav_target_filtered` が先頭ページを開く。
  `DeferredFsReopen` は明示 open 由来かどうかも保持し、detached viewer では enumerate
  完了後の window focus と「毎回新しいウィンドウ」判定へ渡す。Ctrl+↑↓ 由来の reopen は
  focus を奪わない。
- 通常フォルダは enumerate 待ちが無いので、`load_folder_with_scan` が既存の走査結果から
  画像のみ判定を行い、`book_open_resume` に従って保存済みページまたは先頭画像を開く。
- パスワード付き PDF では、grid / 起動パス / SendTo 由来の明示オープン予約だけを
  入力ダイアログ後まで維持する。Ctrl+↑↓ 由来の deferred reopen は従来どおり破棄する。
  detached open のパスワード要求と再試行用パスワードは owner `ViewerContextBundle` に保持し、
  ダイアログ確定時もその context 内で `load_pdf_as_folder` を再開する。
- detached のグリッドから明示された ZIP entry / PDF page は `Required` target として扱う。
  列挙中の差し替え・削除で target が消えた場合、保存ページ／先頭ページへは fallback せず、
  viewport 作成前の detached session を正常終了する。
- 画像のみ通常Folderを複数ウィンドウモードで直開きする場合も、mainを先に子フォルダへ
  navigationしない。ownership確定前のscan requestはmainが所有し、画像本と確定した時点で
  completed scanを新しいdetached bundleへ移す。
- **仕様として確定 (旧 §1.459、利用者決定 2026-11-17)**: 複数ウィンドウ + 「画像のみのフォルダは本として扱う」ON で、
  一覧から画像だけのフォルダをダブルクリックしても、メインの一覧はそのフォルダへ入らない (中の画像は一覧に出ない)。
  一覧から開いた直下ページのある ZIP / 対応アーカイブや PDF が別窓へ直開きされ、メインが親一覧のままなのと同じ契約で、漏れではない
  (`FolderOpenScanPurpose::GridFolderCandidate` の `should_detach`、`open_grid_container_with_mode`)。
  フォルダツリーで選ぶ操作は「一覧を移す」なので、メインがそのフォルダへ入る (ZIP も同じ)。
  経緯: X の報告 (2026-10-24、v4.7.1) は「一覧で不要な画像を消しながら見開きで読みたい」という用途だった。
  この用途には、「本として扱う」を OFF にし、§1.425 (v4.8.2) の「通常フォルダにも既定のページ構成を使う」を ON にすれば届く
  見込み (一覧でフォルダに入り、画像を別窓の見開きで開ける。コード読みのみで実機では未確認)。報告者へ案内するかは別に決める。

### 退出ルーティング = 「設定で固定分岐」(一時フラグなし)

§1.676 S1（実装・自動検証済み）では、main／linked F12 の通常 close に、**利用者が本を選んだ書庫内一覧**を
最優先の帰路として加える。「ページを表示」が有効で、現在の本の厳密な祖先に `Chosen` がある場合に限る。
`AddressBarNav::ZipListReturn` は同一ツリーと階層を検証し、旧ページの close 処理を済ませてから
メモリ上の一覧へ戻す。読んでいた本のセルを選び、row anchor と reveal を組にして位置を復元する。
DFS で A から B へ移った場合は B を選ぶ。帰還先は close 受理時に確定する。
古い Live plan は理由をログに出し、帰還先だけを捨てて現在の一覧へ閉じる。close 済みの Terminal は捨てるだけ。
teardown は物理一覧への帰還と同じ main context 専用処理を使い、兄弟ビューアの active session を終了しない。
take 済みの帰還も既存 close slot が配送権限を保持し、同じ context の新 reader 受理で失効する。
古い nav は Chosen／tree が一致していても新 reader の items を置換しない。ページ送りと兄弟の受理はこの失効を起こさない。
Everything・Collection・ブックマーク等の外側の帰路は消費せず残すため、その後の Backspace で
root から従来の外側へ抜けられる。記録のない直接 open は以下の既存規則を使う。
Backspace による L2 表示・設定 OFF の通常 close・独立ビューアの close は変更しない。
S3で内部本を独立ビューアへ開く場合も、この独立close規則を使う。新bundleは全階層Unseenでmainの帰還を
継承せず、Esc／×でmainの一覧・選択・scroll・navを変更しない。初回準備の取消も同leaseの要求だけを終了する。

「どう入ったか」を覚える一時フラグ (旧 `fs_zip_auto_opened` / `auto_opened_container`) は
**廃止**。階層 (L1 ファイル一覧 > L2 ページ一覧 > フルスクリーン) の概念は変えず、
モードB はあくまで **L2 を飛ばすショートカット**として扱う。判定は設定
`effective_auto_fullscreen_zip_pdf()` と「いまコンテナ (ZIP/PDF/変換アーカイブ由来のキャッシュ ZIP、
または追加設定 ON の画像のみ通常フォルダ) の中か」だけ。

- **分岐するのは 2 箇所だけ:**
  1. **L1 でファイルを開く** (Enter/ダブルクリック): モードA → L2 ページ一覧 / モードB →
     フルスクリーン (L2 スキップ)。
  2. **フルスクリーンで <kbd>Esc</kbd> / <kbd>Enter</kbd> / 右クリック**
     (`handle_fullscreen_close_request`): `auto_open_for_current_container()`
     (= 設定B & `current_folder` が ZIP/PDF/変換アーカイブ由来のキャッシュ ZIP、または
     追加設定 ON の画像のみ通常フォルダ & 非検索) が真なら親一覧 (L1) へ直帰
     (`pending_return_to_parent` を立て、`App::update` の入力ナビ合流点が
     `AddressBarNav::Direct(parent)` を発行。L2 を 1 フレームも見せない)。偽なら 1 段だけ
     `close_fullscreen` (モードA のコンテナ → L2、通常画像 → 親グリッド)。
- **<kbd>Backspace</kbd> は両モード共通で階層を 1 段戻す** (分岐なし):
  - フルスクリーン (ZIP/PDF/変換アーカイブ由来ページ、または追加設定 ON の画像のみ通常フォルダ)
    → L2 ページ一覧 (`FsKeyAction.close_to_page_list` → `close_fullscreen`。`current_folder` が
    コンテナ/通常フォルダのまま閉じるので L2 が出る)。
  - L2 ページ一覧 → L1 (通常の grid BS = 親フォルダ)。
    detached viewer が開いている場合でも、この BS は仮想フォルダ退出なので active viewer を
    passive snapshot として残さず閉じる。
  - 設定Bのまま L2 ページ一覧から再度 Enter/ダブルクリックでページ表示した場合も、
    Esc/Enter/右クリックは設定どおり L1 へ直帰する (「直接オープン由来」フラグは持たない)。
- **Ctrl+↑↓ フォルダナビで ZIP/PDF/変換アーカイブコンテナへ移っても**、退出は同じく設定で決まる
  (連続読書)。`reopen_fullscreen_after_folder_nav_load` はフラグを立てる必要がなく、
  移動先が ZIP/PDF/変換アーカイブなら次の本も Esc→親一覧 / Backspace→ページ一覧 になる。
  画像のみ通常フォルダも追加設定 ON なら同じ出口になり、追加設定 OFF または画像以外が混ざる
  通常フォルダへ移った場合は通常の出口に戻る。検索 (Ctrl+S/G) 中は
  Esc が検索を抜ける想定外を避けるため `auto_open_for_current_container()` が偽になり適用しない。

---

## ループアニメーションの素材と保存鍵 (§1.1094)

一覧で開いたZIP内画像・PDFページを1枚の素材として受け付ける。書庫/PDF本体を選んで全ページへ展開する入口ではなく、通常画像と同じ1件選択の受付である。sourceはFile/ZipEntry/PdfPageを持ち、canonical decoderと共通export_materialを使ってアニメーション画像をworkerで拒否する。

保存済み編集は、新規で一覧内から開く場合はbatch_export_item_for_targetから捕捉する。出力からのReopenは一覧内外ともimage_combine_item_for_source_with_credentialsを使い、一覧内ならSome(index)を渡して、その先のbatch_export_item_for_idxで捕捉する。UIのsnapshotは開く時1件だけという画像の結合と同じ制限に従う。PDF認証はUIで未解決のPdfPasswordSnapshotとして渡し、Loading workerがresolveする。注釈準備・出力許可・RAW等も共通素材準備を通し、PDFデコード優先度はHighNormalを使う。元の書庫/PDFと既存編集DBは変更しない。

loop_animation.dbのdraft鍵は元の画像/ページ、recipe鍵は出力ファイルである。rename_key_migration::STORESによりZIP/PDF本体の改名では中のページのdraft鍵も移し、recipeはcombine_recipesと同じ出力鍵の扱いで移行/purgeする。改名移行の待ち/実行中には新規/Reopenの読取りを始めず、書き手busyの間は改名/削除等を断る。構成DBはメタ情報の持ち運び対象に含めない。固定のfreeze/cameraはOptionで保存し、確認後の削除はNoneとして通常の自動保存に乗る。無効な設定を別に保持する形式や旧形式の読み替えは持たない。

[正本](sns-animation-tool-plan.md) §6/§11、[段C記録](sns-animation-tool-stage-c-implementation.md)を参照。

## 3. 分岐ポイント (修正漏れ要注意)

### 3.1 サムネイル生成の分岐

`thumb_loader.rs::process_load_request` 内で `LoadRequest` のフィールドを見て分岐する。
V1-4b の共通解決では、cache 前の `prepare_load_request_stamp` と cache miss 後の
`resolve_read_after_cache_miss` に分ける（実装・検証中、検収・実機確認は未完了）。
サムネイルの `CacheOnly`、cache の優先順、取消・保存の境界は変更しない。

| GridItem | `zip_entry` | `pdf_page` | `cache_key_override` | サムネ取得方法 |
| --- | --- | --- | --- | --- |
| Image | None | None | なし | ファイル直接デコード |
| Folder | None | None | `folderthumb:auto-v3:{sort}:d{depth}:{dirname-or-fullpath}` | 直下画像を優先し、無ければ子フォルダと既存 ZIP/PDF WebP を設定順で選ぶ。詳細は [選定 proof](folder-representative-plan.md) |
| ZipFile | None | None | `zipthumb:{filename}` | `zip_loader::read_first_image_bytes` で先頭画像 |
| PdfFile | None | Some(0) | `pdfthumb:{filename}` | PDF ワーカーでページ 0 をレンダリング |
| ConvertibleArchive | None または Some(entry) | None | `archivethumb:{format}:{filename-or-fullpath}` | workerで確定したDirect RARまたは変換ZIPから先頭画像・ピン画像を読む。Pendingは同じkeyのCacheOnlyで保存済み行を表示し、Unavailableは要求なし。DB変更後はrevisionの追従で決め直す |
| ZipImage | Some(entry) | None | なし (entry が自動キー) | ZIP からエントリバイト → decode → bytes から EXIF Orientation 適用 |
| ZipDir | Some(representative) または None (`ZipDirRepresentative`) | None | `zipdir:{dir_prefix}` | 通常は部分木代表 entry を直接読む。ZipDir source pin は `zip_dir_prefix` を worker に渡し、同じ sort で部分木代表を選び直す |
| PdfPage | None | Some(page) | なし (`pdf_page_cache_key(page)` が自動キー) | PDF ワーカーでそのページをレンダリング |

`cache_book_cover_only` (既定 OFF) が ON のとき、worker は override の無い ZIP エントリ・PDF ページの
WebP 保存を省き、通常の保存条件が成り立つ場合だけ同じキー・stamp の寸法を `page_dims` に記録する。
RAW ページと override 付きの表紙・固定代表・`zipdir:` は従来どおり保存し、一括作成の明示選択も優先する。
読み込み・メモリ上の表示・既存 WebP 行の保持と `delete_missing` の存続集合は変えない。
設定は新しく作る thumbnail worker に取り込むため、開いている ZIP 内の階層移動は前の設定のままで、
本を開き直すと反映される (Remote は本体の次回起動から)。本から親表紙への書き戻しは、
`image_metas[target_idx]` の要求 stamp と一致する WebP だけを写し、古い行に現在の本の stamp を付けない。
ON で直接開いた本に新しいページ WebP が無ければ先回りの親表紙保存はせず、親一覧の通常要求で作る。
本を開いた時点で ON なら、親表紙から先頭ページへの seed も行わず、記録済みの寸法を保つ。
OFF の seed と、ON/OFF にかかわらない書き戻し target の準備は従来どおり。
詳しい条件は [表紙だけ保存する設定](book-thumb-cover-only-plan.md) を参照。

#### 本の AI 説明文が読む表紙（V1-4b、検収・実機確認は未完了）

`resolve_book_cover` は worker で一覧と同じ計画・`apply_folder_thumb_pin`・
`resolve_converted_archive_candidate` を使い、上の2段を cache 参照なしで続けて呼ぶ。
一覧の UI 側の計画経路は移さない。有効な変換済み ZIP は直接読める RAR より優先し、
直接読める RAR はそのまま読む。変換が必要で有効な結果が無い書庫・EPUB は未変換として返し、
ここから変換やパスワード入力を始めない。
最上位も worker の metadata がディレクトリならフォルダとして扱い、拡張子から作られた閲覧 recipe や UI の種類 hint は変更しない。

`ResolvedRead` は場所に加えて選定証明・取得済み bytes・画像・寸法・子 WebP・有効な署名を運ぶ。
`ChildCached` では選定結果に固定表紙の持ち主のコンテナと `ResolvedPinTarget` を残し、
本の説明文はその位置を高解像度で読み直す。子フォルダに属する PDF の3ページ目の固定を、
PDF の1ページ目へ選び直してはならない。固定の無い子だけ子の本の規則で解決する。
保存済みの子代表を解決し直す回数は探索深さに数えない。各段の選定はその段の `folder_thumb_depth` で行い、
再解決の連鎖は `visited` による再訪検出で止める。
サムネイル側は従来どおり子の WebP を使い、選定や永続 cache の挙動は変えない。

保存キーは本の物理パスで、変換済み書庫でも元の書庫のパスを使う。
`cover_ref` は本からの相対パス（区切りは `/`）に `#entry=<実エントリ名>` または
`#page=<0始まりのページ番号>` を加える。本自身なら相対パスは空にする。
変換済み ZIP ではその ZIP 内の実際の名前を記録し、元書庫の名前へ逆変換しない。
入力署名はファイルの本では元の本、フォルダの本では実際に読む元の子ファイルから取る。
EPUB は同じ `ReadTarget` lease が指す世代の `display_source_state` を使い、100ns を
`FileSignature::from_metadata` と同じ切り捨てでミリ秒へ直す。

PDF は開くときと共通のパスワード選択を使い、現在開いている同じ PDF の検証済みの値を
保存済みより優先する。無い・違う場合は入力を求めず飛ばす。動画フレームの固定表紙は
動画の相対パス・固定位置の `cover_ref` と署名を返すが、作成ジョブでは対象外として数える。
固定先のエントリ・ページが無ければ自動代表へ戻さず、読めなかったとして行を保存しない。
詳細は [計画 §21.13](local-vlm-caption-plan.md#2113-v1-4b-の設計-2026-11-03)。

ZIP 内 RAW は拡張子で先に LibRaw へ振り分け、entry bytes から info / preview を読む。
プレビューが要求長辺に足りないときは half 現像を thumbnail queue へ非同期で引き継ぐ。
`ZipFile` の先頭ページと `ZipDir` の代表 entry も同じ経路を通る。RAW の向きは LibRaw の
flip が適用済みであり、ZIP bytes の rexif や WIC の Orientation を重ねない。
catalog の `source_*` には縮小画像ではなく LibRaw の `developed_dims` を保存する。

PDF ワーカーの render 結果は raster に加えて、PDFium が読んだページ box の point 寸法を返す。
`thumbnails.source_width/source_height` は PDF を含め raster の**ピクセル寸法**を保存する。
ページ box は別の `layout_width/layout_height` に **1/1000 point の固定小数点**で保存する。
前者は編集・注釈・クリック判定等の画素座標、後者はページごとの box 差を保った fullscreen layout
専用であり、単位を読み替えない。通常画像と ZIP / 変換 archive 内画像は従来どおり decode 後の
元画素寸法を `source_*` に保存し、`layout_*` は NULL。動画サムネイルは catalog のこの生成経路を
通らず、fullscreen も poster thumbnail へフォールバックしないため対象外。

remote が保存済み crop / コミック注釈を適用するときの基準は、raster PDF ページ固有の正準ラスタ
寸法 (`canonical_pdf_raster_dims`) であり、表示要求の 1024 / 4096 / 8192 などで変化してはならない
(`StoredEditSpace::for_remote_source`)。安定した native pixel space を持たない vector PDF では、
本体がページ表示自体を失敗させないのと同様に、remote も保存済み crop / コミック注釈だけを適用せず
ページ全体を描画し、対象と理由を型付きログへ記録する。vector ページにも解像度非依存の正準寸法を
与える案は、本体側のページ枠まわりが落ち着いてから扱う。

README の更新履歴で確認できる最新リリース v2.13.0 までの catalog は `source_*` が pixel 契約で、
正確な page box 列を持たない。未リリースの開発版 `pdf_layout_dims_version=1` だけが同じ `source_*`
へ page-box 単位を書いていた。WebP だけから page box は復元できず、開発版 v1 行は pixel 値も
壊れているため、version 2 migration は PDF 仮想 catalog のページ行と通常フォルダ catalog の
`pdfthumb:` 行だけを一度削除して両寸法を再生成する。画像 / ZIP 等の行は残す。旧 catalog を
読み取り専用で参照する経路では、未追加の `layout_*` を NULL として扱う。

`ConvertibleArchive` の読み取り元表 (`App.converted_archive_cache_paths`) は、候補ごとに
`Pending / Direct(PathBuf) / CachedZip { logical_source, path } / Unavailable { logical_source }` を持つ。
CachedZipの読書位置バーはopen／保存／復元と同じ実読込pathを参照する。
キャッシュなしでもworkerが確認した論理sourceを保持し、その場合だけ現在のdata-dirとsourceから
純粋計算した決定的な変換ZIP keyを参照する。論理sourceが未確定ならNoneで、RARのファイル名から
先頭volumeを推測しない。Pendingのバーは非表示。cache変更後のサムネイル／pin用sourceは、
DBの変更記録と各表のrevisionによって追従する（§1.803、[表紙計画§31](cover-crop-plan.md)）。map entry の欠落を
「未判定」と「判定済みだが読み取り元なし」の兼用 sentinel にしない。`install_new_items` は
current-folder generation の全候補を I/O なしで先に `Pending` 登録する。実際の判定 batch は
**現在の可視範囲 + thumbnail keep set + その範囲の container pin 依存先**だけを対象にする。
range が動けば worker と共有する desired scope を更新し、旧範囲の queued 候補は次の開始前に
skip する。既に走査を始めた in-flight 1 冊だけは cancel せず完了させ、同 generation なら結果を
採用する。現 batch の終了後、既に終端状態の key を除外して新しく入った候補を追加投入する。

投入は thumbnail prefetch と同じ `decide_prefetch_allowed` を使い、scroll input 後 100ms 未満と
可視通常サムネイル待ちの間は止め、3 秒 backstop を共有する。decision 自身を待つ container tile は
visible blocker から除外し、自己 deadlock を作らない。`has_rollup_edit_filter()` が true の場合だけ、
範囲外 container の分類も表示集合に必要なので folder 全体を対象にする (Details view も同じ)。

RAR 1 件の順序は、(1) 128 件 cache 付きの volume header 解決、(2) `archive_cache.db::peek`、
(3) miss 時だけ `inspect_for_direct_read` の全 entry 走査。変換済み ZIP があれば inspection は走らない。
この順序により、**直読み可能かつ変換済み ZIP もある RAR は従来の `Direct` ではなく
`CachedZip` を選ぶ**。どちらも元 RAR の mtime/size で検証済みの正当な読み取り元だが、これは
意図した優先順位変更である。

worker は 1 件の判定が終わるたび `Direct` / `CachedZip` / `Unavailable` を UI へ送り、poll は
通知ごとに `items_generation` を照合する。`nav/archive_cache_peek` は folder 全体ではなく各 range
batch の総括になる。`make_load_request` は `Pending` でも RAR 自身の path/mtime/size と
`archivethumb:` key から `CacheOnly` 要求を作り、pin 適用後の key も同じように読む。cache hit は
判定中でも表示し、miss は元 archive を開かず、判定 publish が対象 tile を通常要求へ入れ替えるまで
`Pending` のまま待つ。`Unavailable` だけは従来どおり要求を作らない。

Folder タイルの pin が変換対象アーカイブへ解決される場合は、worker が dependency を結果より先に
逐次通知する。読み取り元が実際に変わった key に依存するタイルだけを Evicted に戻し、reload/heavy
queue と `requested` も通常の thumbnail 再要求 helper で同時に外す。同一 generation の refresh が
同じ終端状態を再通知しても失効しないため、この handoff は `load_folder` や
`folder_thumb_pin_dirty` を介さず有限回で収束する。
この経路で `make_load_request` から `archive_cache.db` やファイルシステムを直接触らないこと。

`ConvertedArchiveSources` は表と反映済みrevisionを一体で持つ。在メモリのDB変更記録は、
成功して行が変わった `record`・各削除・容量掃除・`lookup` 内の条件付き削除だけを元書庫の
`src_path_key` で記録し、`clear_all` は `AllCached` を記録する。利用時刻の更新は記録しない。
表は毎フレームの判定poll、prepared metadata採用、Smartの復元、contextのmount、snapshotの
一覧復元で使用前に追いつく。変更列と最大revisionは一度のlockで採取し、新しい記録があれば
候補が既にPendingでも旧判定batchを取消す。元書庫と表のキーをDBと同じ正規化で照合して
該当候補をPendingへ戻す。AllCachedはCachedZipだけを戻す。Smartの表の統合は両方を
同一snapshotまで追いつかせる。準備中も通常一覧と同じresolverで変換ZIPを優先する。
休眠contextやSmartの退避一覧への通知配布は行わず、各所有者が自分のrevisionで追いつく。
snapshotの元一覧・固定一覧も、それぞれ素材と対の表を保存して戻す。

workerが変換対象書庫を実際に読む分岐では、素材に在メモリの
`ConvertedSourceBinding { archive_key, read_archive }` を付ける。元から読む場合は実読込書庫、
cache hitは復元済み`CoverIdentity::Page`の最初の`::`より前を使う。PendingのCacheOnlyにも
論理の候補keyを残す。通常フォルダ代表へのfallbackとLegacyには印を付けない。
UIはこの印と確定済みの表だけを、結果の採用直前（CPU画像待ちの後）・判定確定・保持一覧復元で
照合する。不一致だけを既存の退避経路へ送り、同じ書庫に依存するZipDir兄弟もすべて照合する。
一致するLoadedは保持し、pin依存タイルは従来どおり決定変更時に退避する。
確定した要求ではworkerもmemory/catalog/pin行の読込書庫を検査し、不一致をmissとして作り直し、
保存閾値によらず同じ行へ上書きする。Pendingは保存済み行を直ちに表示する動きを維持する。
bindingはcatalog・worker cache・AutoMaterialに保存せず、schema・key・行形式は変更しない。

pin root の cascade 自体にも generation 内の終端状態を持たせる。未走査 root、または cascade が
見つけた archive key に `Pending` が残る root だけを次 batch の候補にし、空結果や全 key 終端後は
worker を再起動しない。archive 候補が desired scope から外れて skip された場合は `Pending` を
維持するため、scope 復帰時に再試行される。root 状態は items generation、pin の set/remove、
`folder_thumb_depth` の変更で失効する。

**キャッシュキーの命名規則**を勝手に変えないこと。Folder 自動代表は選定
アルゴリズム世代を明示して、意図したロジック変更時だけ既存キャッシュを外す。

#### 3.1.1 親コンテナの代表サムネピン (folder thumb pin、v0.9.x)

§1.764 の手動表紙範囲は `cover_crop_x0/y0/x1/y1`（ppm 整数）と
`cover_crop_source`（`kind|rel|entry|page` の束縛）を既存表へ加法 migration で追加する。
IMMEDIATE transaction 内で列を調べ、欠けた列だけを追加する。readonly は旧 schema を範囲なしで読む。
単一 decoder で座標・leaf 資格・束縛を検査し、不正な範囲はログを出して無視するがピンは保持する。
読み取りは `FolderPin { source, cover_crop }`。通常の `set` は範囲を消し、
`set_with_cover_crop` は同一transaction内でsourceをUPSERTし、範囲と束縛を別UPDATEで書く。
source変更triggerは常に範囲を消すため、この順序を改名・コピー・取り込みでも共用する。`clear_cover_crop` は固定を残す。
同じ leaf の名前変更・ZIP キー移行・画像フォルダの ZIP 化は、変更前に有効だった範囲だけを再束縛する。
metadata bundle は v13 に範囲を追加し、v7〜v12 の取り込みを維持する。書き出しも decoder を通す。
直接 leaf の範囲あり identity は `kind|rel|entry|page|crop:x0,y0,x1,y1|mtime|size`。
直接の ZipDir/ZipEntry は `zipdir:{prefix}#pin:{entry}|crop:x0,y0,x1,y1`。
cascade は leaf の範囲を route hash に含める。範囲なしの綴りは変更しない。
キー生成と要求設定は `ResolvedPinTarget` の helper へ統一し、ドライブの近似では範囲を含めない。
基本キーの種類設定はmasterの処理を保ち、最初の`#pin:`より前の末尾の16桁hex `|types:`を1つだけ付け直す。
自動はその区切りの直前（固定なしならキー末尾）にある完全一致トークンだけを外して付け直す。`|generation:`は区切らない。
自動切り出しは `thumb_cover_auto_crop`（既定 OFF）と既定の綴じ方向をキーに反映する。
基本キーの `|types:` の後、`#pin:` より前に `|autocrop:v4:rtl` / `|autocrop:v4:ltr` を付ける。
手動範囲・ページ一覧・仮想フォルダの seed/writeback・ドライブ・Remote には付けない。
フォルダの自動代表にも設定 identity を付ける。`thumb_cover_auto_crop_folders`（既定OFF）が有効ならフォルダだけ `|autocrop:v4f:{binding}` に替え、直下から選んだ画像を判定する。
再帰先の画像とSeededピンは親が判定しない。K2は子の実効キーの完成行から素材の種類と結果をそのまま読む。v4fにはv1互換読取を掛けない。
自動の素材は全体画素と4方向の範囲を持つ `AutoMaterial` ごとコピーする。K2ではv4の子の行が存在しない場合だけ同じ子のv1行を読み、
切り済み画素の `LegacyV1` として運ぶ。同方向のv1の署名が古ければ逆方向の候補へ進む。古いキーは存続集合へ足さず、v4の行が壊れている／古い場合にv1へ戻らない。
出荷済みv3/v3fは本文回転後の古い結果が残り得るのでfallbackに使わず、移行・コピーしない。正規化はv1/v2/v2f/v3/v3fを旧印として識別する。
v4/v4fはkey-onlyの更新であり、catalogの `auto_crops`、`AutoMaterial`、schema/codecは変更しない。現行キーでNULL／不正値は読み損ねとする。
直接読むRAR/CBRへの対応（§1.778、[表紙計画§30](cover-crop-plan.md)）では、`archivethumb:rar:`の本と物理の読み取り先がRARのZipDirだけを `|autocrop:v4r:{binding}` にする。
印は単一の `auto_token` で選び、要求の生成・再正規化・固定を含む存続集合・catalogの読取・本文回転の削除照合で共用する。
ZipDirは論理のpin identityでなく要求path／`tree.zip_path`を見るため、変換ZIPで開いたRARの中のZipDirはv4を保つ。
v4rの旧印除去はRAR tile／ZipDirに限定し、方向変更・自動解除・再付与を冪等にする。出荷済みのRARのv4行へfallbackせず、既存の存続集合で掃除する。
移行前から開いていた読み取り専用handleも、プロセス内schema世代の変化で列の有無を再検出する。
存続集合は従来の基本・固定キー、手動範囲付きの完成キーと、現設定の自動 identity 付きのキーを含め、ピンなし ZipDir も明示して残す。
ネストでない ZIP/変換 ZIP の近傍ページは最大8枚の先頭256KBずつで寸法だけを調べる。
PDF/変換済み EPUB は代表描画と同じ password・`ReadTarget` lease の `PageSizes` を使い、追加の変換や問い合わせはしない。
ネストZIPは先読みしない。直接読むRARはZIPと同じ候補除外・名前順・leaf前後の最大8枚の選択helperを使う。
一覧の展開後サイズで先に読む集合を決め、1枚32MiB・合計64MiBまで、RARを1回開いて選んだentryだけ展開し、他はskipする。entryごとにcancelを確認する。
重複名は通常のentry読取と同じ変換を使い、表紙を再読しない。CRC・ヘッダ破損は走査を終了し、未読枠をNoneとして判定する。
OSの読取失敗とcancelは型付き中断として運び、判定済みとして保存しない。判定用画像のデータ破損はNotAutomatic、寸法不明・上限超過はNoneの枠として扱う。
画像フォルダは代表選択時の一覧を名前順で再利用し、同じ最大8枚・256KiBの規則で寸法を読む。
標本寸法へ既存のEXIF/WICの向きと保存回転を一度ずつ反映する。撮影情報による写真の見送りは保ち、本文の写真比率による見送りはしない。
本文の同名上書きでは判定し直さない。本文の保存回転が変わった場合は、本自身のAutomatic（全方向見送りも含む）の実在する厳密キーとmemoryをworkerで削除する。
PDF/EPUBの論理ページキー、変換元と読取先の区別、画像フォルダの代表選択は既存typed helperで解決する。ZIP/ZipDirの保存キーは従来のprefixを保つが、失効は同じ外側ZIP・変換元書庫の全自動代表へ広げる。未保持の別prefixへの固定も対象にし、runtime stampは外側書庫＋代表ページで共有する。
代表自身だけの回転、手動範囲、通常ページ、別の外側書庫・PDF・画像フォルダ、K2で選ぶ親自身の行はこの削除の対象にしない。
元親/Collection元親、現在・保持poolと既存synthetic scopeの到達可能catalogは既存保存先規則とadmissionでworkerが調べる。
ヘッダと実在キーを検査し、`WHERE filename = ?` の削除を使う。ページ名中の `::` / `#pin:` 等をderived keyと誤認せず、LIKE/prefix削除や全cache再帰scanをしない。
完了後のowner別退避と保持素材のセッション番号照合は[表紙計画§29](cover-crop-plan.md)に従う。本文proof、K2内の子生成、親の専用削除/退避は追加しない。
子の削除/保存による既存catalog revisionで親は次の読取時に再選択する。子のtileを表示して保存する前は別代表/無しになり、Off/Auto非保存では表示後も続き得る。再起動後も子の保存行が出来るまでは同じ制約がある。

ユーザーが「このフォルダ / ZIP / PDF / 直接読む RAR・CBR / 変換済み RAR・7z・LZH の代表サムネは中の特定アイテム」を手動で指定
できる機能。優先順位は **手動ピン > 自動代表選定 > フォルダ/ZIP/PDF/アーカイブアイコン**。

- **DB**: `%APPDATA%/mimageviewer/folder_thumb_pins.db` (`folder_thumb_pins.rs`)。
  基本列は `(container_key, source_kind, source_rel, source_entry, source_page)`、
  表紙範囲の追加列は上記 §1.764 のとおり。
  container_key は `path_key::normalize_keep_drive` で正規化。`source_kind` は
  `image` / `video` / `folder` / `zipfile` / `pdffile` / `archive` / `zipentry` / `zipdir` /
  `pdfpage` で、`zipdir` は `source_entry` に ZIP 内 prefix を保存する。
  `archive` は既存 TEXT 列への追加値で schema migration は不要。metadata bundle も同じ値を
  export/import する。旧版は `archive` を含む bundle を拒否するが、現行版は将来の未知 kind
  だけをその pin 1 件の partial failure として skip し、同じ bundle の他 metadata は取り込む
  (`FORMAT_VERSION` は変更しない)。既知 kind の不正 rel/entry/page は従来どおり bundle を拒否する。
- **解決パス**: `make_load_request` 経由で `apply_folder_thumb_pin` が pin map
  (= `App::folder_pin_map`、load 開始時に `lookup_many` で一括取得) を引き、
  pin があれば `LoadRequest` を target アイテム用の形 (path/zip_entry/pdf_page/
  resolve_override) に書き換える。
- **キャッシュキーの例外規則**: pin 適用後は `{base_key}#pin:{source_id}` の形に
  なる。直接 leaf の `source_id` は kind/rel/entry/page/mtime/size を `|` 連結した
  compact 表現。cascade 時は途中コンテナも含む経路 identity を SHA-256 で固定長にして
  `cascade:{route_hash}:{leaf_source_id}` とする。pin の付け替え、途中コンテナ、target
  ファイルの mtime/size 変化で自動的に変わり、別 ZIP/PDF の同名ページでも古い WebP を
  catch しない。`existing_keys` には base + pinned 両形を入れて `delete_missing` の
  巻き添え削除を防ぐ (`folder_thumb_existing_keys_for`)。
- **Video ピンの特殊経路**: pin source が動画の場合、`thumb_loader` 側で動画
  Shell API を直接使うとピン位置の WebP が出ないため、folder load 時に
  `seed_folder_video_pin_thumbs` が `video_pins` DB から WebP を読んで pinned key
  下に catalog + cache_map をミラー seed する。worker は通常の cache_hit 経路で
  動画フレームを取り出す。WebP が無い / 失敗時は seed を skip / 旧 seed 行を purge して
  worker を folder auto-pick fallback (`resolve_folder_thumb_image`) に落とす。
  video pin は `LoadSourcePolicy::CacheOrSource` 固定で idle quality-upgrade の対象外 (WebP IS the source)。
  - **「動画内 PIN 必須」仕様** (Codex post-merge P2 → ユーザー合意): video source の
    folder pin は `try_set_folder_thumb_pin_with_guard` が **set 時に `video_pins.db`
    の WebP 有無をチェック**し、無ければトーストで案内して set を拒否する。sidecar
    `image::open` / Shell API 抽出を seed で同期実行すると、動画 pin 付きフォルダ複数 +
    Shell 遅延でフォルダ移動が固まるため。これにより seed は軽い DB→DB コピーのみに
    なり UI スレッドのヒッチが消える。動画を folder pin したいユーザーは先にフルスクリーン
    で `P` キー / HUD ピンボタンでフレームを保存する。
- **Archive ピンの特殊経路**: 変換済み `ConvertibleArchive` は元アーカイブ path を pin identity
  として保存し、load 時だけ `converted_archive_cache_paths` で cache ZIP path に置き換える。
  dispatch は ZIP と同じ先頭画像 / `ZipEntry` / `ZipDir` 経路を使い、編集 preview の key も
  cache ZIP path から作る。対応表がまだ無い、または変換 cache が失効した場合は同期 I/O や
  pin の自動解除をせず `base_req` に戻し、worker 更新後の次回 load で再解決する。
  set 時は `try_set_folder_thumb_pin_with_guard` が `archive_cache.db` の有効行を確認し、未変換なら
  拒否して「一度開くか、選択してバッチ変換」を案内する。直接読める RAR は既存 cache path が
  元 RAR を指す場合も有効とする。
- **Folder / ZipFile / PdfFile / Archive / ZipDir source の cascade 解決** (v0.9.x+ / ZipDir は
  v1.3.x+): pin source がサブフォルダ、ZIP、PDF、変換済み archive、ZIP 内コンテナの場合、
  `resolve_pin_target_cascaded` が `folder_thumb_pins.db` を順に lookup して、子コンテナが
  持つ代表 pin の最終 leaf まで辿る。例: A が B (Folder) を pin、B が C (Image) を pin
  → A の親グリッドでの A のタイルは C を表示する。同様に、親フォルダが book.zip /
  book.pdf や変換済み archive を pin し、その ZIP/PDF/archive が page 2 を pin していれば、
  親も page 2 とその編集
  preview を表示する（代表専用の範囲がある場合は元画像の切り出しと個別色調補正）。子側に pin がなければ従来どおり ZIP / 変換済み archive の先頭画像、
  PDF のページ 0 へフォールバックする。ZIP 内でも、外側 root + ZipDir prefix を合成した仮想 container
  key で lookup し、子の `ZipEntry` / `ZipDir` pin を同じ規則で辿る。
  cascade の追加段数上限は `PIN_CHAIN_LIMIT = 64` とし、`Settings.folder_thumb_depth` による
  `resolve_folder_thumb_image` のサブフォルダ探索深度とは独立させる。
  - サイクル検出: `visited` HashSet で normalize_keep_drive 済みパスを記録。A↔B 循環は
    2 周目で検知して停止し、その時点の Folder を `FolderRepresentative` で auto-pick する。
  - `Settings.folder_thumb_depth` が 0 のときは cascade を無効化する (リリース済みの動作を維持)。
  - `pinned_key` は **cascade 経路 hash + leaf source_id** を埋める。連鎖途中のコンテナや
    pin が書き換わっても cache key が変わるので、stale cache を catch しない。
  - `folder_thumb_existing_keys_for` も同じ cascade を実行して existing_keys に leaf
    pinned_key を含める。これをしないと delete_missing が cascade 由来の cache 行を
    毎ロード掃除してしまう (Phase D 後のバグ修正 / 二重実装で識別)。
  - **実フォルダ再帰の cache-only 境界**: 上位 Folder の既存代表 cache hit は
    [選定 proof](folder-representative-plan.md) を worker で検証し、有効なら再探索しない。
    miss して `resolve_folder_thumb_image` が子フォルダを辿る場合、非 Image
    leaf (PDF / ZIP / Video / 仮想ページ) は、子フォルダが直上一覧で作った
    `folderthumb:auto-v2:{sort}:d{depth}:{child}#pin:{source_id}` の完全一致 WebP だけを
    直上 catalog から読み取り専用で再利用する。DB / 行が無い、metadata 不一致、WebP
    decode 失敗では空 DB を作らず、PDF render・ZIP 列挙・動画抽出もせず標準の画像
    auto-pick へ戻る。採用した WebP は通常の cache policy に従って現在の上位 catalog
    へミラーできるが、完成済み派生 cache として idle quality-upgrade の対象外にする。
    したがってサムネイル削除は、深い pin の自動再生成や伝播を発生させない
- **container/source の compat check**: `pin_source_compatible_with_container`
  で DB 汚染や将来の schema 拡張による不整合 (ZipFile container に PdfPage source 等) を
  弾き、`base_req` にフォールバックする。
- **UI**: アドレスバー 📌 ボタン (左クリック toggle / 右クリック解除) + 右クリック
  メニュー「📌 代表サムネに固定 / 解除」。`Settings.show_address_bar_folder_pin` で
  ボタン表示を切替（既定は非表示）。Ctrl+G アグリゲートビュー / 空フォルダ (idx=usize::MAX) では UI を
  出さない。RAR/7z/LZH 変換キャッシュの drill-down は `zip_nav` が生きていれば
  `archive_source_override` を root にしてピン可能。`zip_nav` が無い中途半端な override
  状態だけは dead pin 回避のため UI を出さない。親フォルダで ConvertibleArchive
  アイテム自体を選択した場合、変換 cache があれば通常どおり固定 / 解除でき、その archive
  自身の先頭画像または内部 pin を代表にする。未変換の場合だけ disabled +
  「変換後に設定可能」とし、ネイティブ右クリックメニューも項目を隠さず disabled 表示する。
- **書き換え反映経路**: `set_folder_thumb_pin` / `remove_folder_thumb_pin` が DB
  書き込み + `folder_pin_map` 更新 + `folder_thumb_pin_dirty = true`。
  `consume_folder_thumb_pin_dirty` が **`update` 内 (fullscreen 中以外)** および
  **`close_fullscreen`** で `folder_history` を消して `load_folder` を再実行することで、
  pin の cache key 変化が次フレームのグリッド描画に反映される。fullscreen 中は
  load_folder が close_fullscreen を呼んでしまうので、抜けるまで dirty を保留する。

### 3.2 フルスクリーンロードの分岐

`App::start_fs_load`:

各分岐へ入る前に、App-global な `FsPageLoadScheduler` の permit を worker 側で取得する。
総枠 6 / High 予約 2 は通常画像・ZIP/RAR 変換後・PDF で共通で、要求の ticket と result は
viewer context ごとの `fs_pending` が所有する。したがって detached window を増やしても
実行予算は増えず、片方の context の cancel が他方の要求を消さない。

```rust
match grid_item {
    GridItem::PdfPage { .. } => {
        // 実 viewport の logical size×ppp を PDF ワーカーへ渡す。
        // worker 内でページ縦横比/content_type を解析し、必要長辺×1.10、
        // raster native、8192 上限の順で初回解像度を確定する。
    }
    GridItem::ZipImage { zip_path, entry_name } => {
        // ZIP から bytes 読み出し → image::load_from_memory → 失敗時 WIC ストリームフォールバック
        // (SHCreateMemStream + IWICImagingFactory::CreateDecoderFromStream)
        // bytes から EXIF Orientation 適用、アニメーション不可
    }
    GridItem::Image(path) => {
        // image::open → 失敗時 WIC フォールバック
        // EXIF Orientation 適用
        // GIF/APNG ならアニメーションモードで全フレーム展開
    }
    _ => { /* それ以外はフルスクリーン対象外 */ }
}
```

PDF の `start_fs_load` は描画先 context が確定するまで開始しない。これにより専用
fullscreen viewport、detached window、in-window がそれぞれの実 inner size / DPI を使う。
サムネイル側の長辺 647 は変更しない。初回後の zoom は同じ display-fit 長辺を基準に
`request_pdf_rerender` が再レンダし、raster は埋め込み原稿の native 寸法を超えない。
表示 trim bbox が初回結果から判明した場合は、bbox の実表示密度が不足するときだけ追加レンダする。

**ZipImage でできないことリスト**:

- GIF / APNG アニメーション (fs_animation がパス API)
- ZIP 内 WIC 系の Orientation 読み取り (bytes 版は rexif で読める EXIF のみ。JPEG などは自動回転される)

WIC デコードは `wic_decoder::decode_to_dynamic_image_from_bytes` でバイト列から
直接デコードできるため、ZIP 内の HEIC/JXL/TIFF も開ける（AVIF は内蔵を先に試す）
(対応コーデックがインストールされていれば)。サムネイル・フルスクリーン両方の
非 RAW ZIP エントリ経路で `image::load_from_memory` 失敗時のフォールバックとして使われる。
ZIP 内 RAW は拡張子で先に LibRaw へ分岐し、entry bytes から preview または現像結果と
向きを得る。RAW の失敗時は他のデコーダへフォールバックしない。
JPEG など EXIF Orientation を持つ ZIP 内画像は、サムネイル・フルスクリーンとも
エントリ bytes から向きを読んで正立表示する。

### 3.3 回転 / 補正 / 消しゴムマスクのキー

すべての DB は以下の正規化キーで保存:

- **Image**: ファイルパス (小文字 + `\` → `/`)
- **ZipImage**: `{zip_path 正規化}::{entry_name 小文字}` (`::` 区切り)
  - ネスト ZIP の entry_name は `"chapters/ch01.zip/page01.jpg"` 形式。
    外側 ZIP パスと合わせれば DB 内で一意になる。
- **PdfPage**: `{pdf_path 正規化}::page_{page_num}`

新しい永続ストレージを追加する時は、`App::page_path_key` と `adjustment_db.rs` の
`normalize_path` / `zip_entry_key` 生成に揃えること。`rotation_db.rs` も正規化済みページキーを
そのまま保存できる API を持つ。**キー規則がズレると ZIP/PDF の回転や補正が保存されない**。

`rating_db.rs` はページ単位 (画像 / ZIP 内画像 / PDF ページ) とコンテナ (フォルダ / ZIP / PDF
本体 / RAR・7z・LZH 等の変換前アーカイブ / ZipDir) の両方を同じテーブルに格納する。
キーは `App::rating_path_key` 経由:
- ページ単位は `App::page_path_key` と同じ (`adjustment_db::normalize_path` 形式、ZipImage は
  `::entry`、PdfPage は `::page_N` 区切り)
- コンテナは `normalize_path(path)` のみで、`::` セパレータが付かない。
  この構造により「ZIP ファイルへのコンテナ★」と「その ZIP 内エントリへのページ★」が同じ
  DB 内で衝突せずに共存できる。
- RAR/7z/LZH を変換キャッシュ ZIP として開いているときのコンテナ★は、cache ZIP ではなく
  `archive_source_override` (= 元アーカイブ) を root にする。親フォルダの
  `ConvertibleArchive` セルに F1〜F6 で付けた★と、変換後ビュー root の Shift+F1〜F6 は
  同じキーを共有する。ZipDir も `元アーカイブ + literal prefix` の合成キーを使う。
新規ページ単位 DB を追加する際は `page_path_key` を使い、コンテナ単位は
`normalize_path(path)` を直接使う。

### 3.4 「先頭 1 枚」の取得

Folder/ZipFile/PdfFile/ConvertibleArchive のサムネイルはそれぞれ別ロジックで「代表画像」を取ってくる:

| 容器 | 実装 | 「先頭」の定義 |
| --- | --- | --- |
| Folder | `thumb_loader::resolve_folder_thumb_image` で再帰走査 | cache miss 時に、グリッドのブロック順に揃えてサブフォルダを `folder_thumb_sort` で先に辿り、見つからなければ直接画像を同じ sort で選ぶ。深さは `folder_thumb_depth` |
| ZipFile | `zip_loader::read_first_image_bytes` | エントリ名の昇順で最初の画像拡張子 |
| PdfFile | PDF ワーカーでページ 0 を固定取得 | 常に `page_num = 0` |
| ConvertibleArchive | 確定したDirect RARまたは変換ZIPに対して`zip_loader`の書庫dispatch | Pendingは保存済み行を先に表示し、確定時に読込書庫のbindingを照合する。Unavailableは新しい要求を作らない |

Folder 自動代表の cache key には自動選定アルゴリズム版・`folder_thumb_sort`・
`folder_thumb_depth` を含める。キャッシュヒット時は表示速度を優先して毎回の
再スキャンはしないが、選定ロジックや設定が変わったときは古い自動代表 WebP を
読まずに再生成される。特定画像を厳密に使いたい場合は folder thumb pin を使う。

ここは歴史的にバラバラに実装されていて、完全には統一できていない。触るなら
3 箇所まとめて確認する。

---

## 4. 旧区切り疑似アイテムの撤去

旧フラット ZIP 表示で使っていた `GridItem::ZipSeparator` は、v1.3.0 以降の本番経路では
生成されなくなり、v2.5.0 で型・描画・ナビ・検索・テストを含めて完全撤去した。
現在の ZIP 一覧は `ZipDir` と `ZipImage` だけで階層とページを表現する。

---

## 5. ZIP/PDF 対応を追加する時のチェックリスト

新機能が通常画像で動いたら、ZipImage / PdfPage でも動くか確認する。

- [ ] **GridItem::ZipImage で動くか** (バイト経由で処理できるか)
- [ ] **GridItem::PdfPage で動くか** (PDF ワーカー描画後の ColorImage で処理できるか)
- [ ] **DB のキーは正規化されているか** (path だけだと ZIP 内エントリを区別できない)
- [ ] **パスワード付き PDF** で落ちないか (enumerate 段階で止まる可能性)
- [ ] **キャッシュキー** が他と衝突しないプレフィクスになっているか
- [ ] **サムネイル経路とフルスクリーン経路** の両方で対応しているか ([display-pipeline.md](display-pipeline.md))
- [ ] **フォルダ側サイドカー** のキーと整合するか (下記 §6 参照)

---

## 6. フォルダ側サイドカーの相対キー規則

`adjustment.db` / `mask.db` のバックアップとしてフォルダ直下に置かれる `mimageviewer.dat` は、
中のエントリを**フォルダ相対キー**で持つ (絶対パスだとフォルダ移動で意味が消えるため)。
サムネイル用キャッシュキーや DB キーとは別系統なので混同しないこと。

| GridItem         | サイドカー置き場       | 相対キー                                      |
| ---------------- | ---------------------- | --------------------------------------------- |
| `Image(p)`       | `p.parent()`           | `"{filename_lower}"`                          |
| `ZipImage`       | `zip_path.parent()`    | `"{zip_filename_lower}::{entry_name_lower}"`  |
| `PdfPage`        | `pdf_path.parent()`    | `"{pdf_filename_lower}::page_{n}"`            |

ZIP/PDF 用の相対キーは **ZIP/PDF ファイルの親フォルダ** に置かれたサイドカーに保存される。
つまり同じフォルダ内の複数 ZIP・PDF・bare 画像は 1 つのサイドカーファイルにまとまる。

新しい GridItem バリアントを足すときは `App::sidecar_folder` / `App::sidecar_relative_key` と
`sidecar::reconstruct_*_key` の対応を 3 バリアント (Image / ZipImage / PdfPage) と揃えて追加する。
片側だけ足すとインポートで復元されない。

詳細は [preset-and-adjustment.md §9](preset-and-adjustment.md) を参照。

## ZIP の小読み取りバッファ

`zip_loader::PositionedFileReader` は位置をreaderごとに持つ既存の共有file handle方式に加え、256 bytes×2領域のsmall-read bufferをreader単位で持つ。依存zipの中央ディレクトリ解析は各local headerの検証と交互にseekするため、片方の領域を使っている間ももう片方を再利用できる。これは類似索引だけでなく通常ZIP閲覧・サムネイル・アーカイブcache経由の読み取りに共通する。

bufferは初回small readでのみ確保し、miss時は領域を再利用する。request/templateのcloneは空のbufferで開始し、可変bufferや取消tokenを兄弟request間で共有しない。cache hit前にも取消を確認し、大きなreadは直接読み、EOF/short read/seekの位置契約を維持する。書庫のfreshness判定、entry列挙、CP932/UTF-8正規化、legacy rename、入れ子ZIP、復号や失敗の扱いを省略しない。

局所比較と検証結果は [類似索引の増分照合と収束](similar-index-incremental-reconcile-plan.md) の起動Full短縮節に記録する。small readのOS呼出しは減るがread-aheadによる読み取りbytesは増え得るため、局所fixtureの速度を実機全体の起動時間に読み替えない。

### ZIP 内 AVIF（§1.407）

entry bytes は通常ファイルと同じ `image_decode` 境界を通し、内蔵 libavif → WIC → Susie。
canonical・thumbnail・本への追加・clipboard・類似検索・Remote で共有する。
内蔵 AVIF の clap/irot/imir 適用済み情報は `Orientation::Applied` で運び、ZIP の
EXIF bytes 補正を重ねない。native source_dims も表示変換後の寸法とする。

### 本の中の PSD など（§1.1460）

PSD / PSB / CLIP / KRA / ORA は、フォルダの一覧では画像だが、書庫のページと動画・音声の絵には数えない。
Susie プラグインが対応している時だけ、今までどおり数える (`folder_tree::is_member_image_ext`)。
列挙と、ページを直接指定する入口 (Remote・MCP) は同じ関数を使う。

## 画像の結合 (§1.904)

一覧の画像の結合は ZIP 内画像・PDF ページも対象にする。batch export と同じ対象判定・編集snapshot・
materialization経路を使い、ZIP/PDF本体の親を「先頭の画像のフォルダ」とする。PDFは4096pxで描画した後に合成する。
動画・音声・フォルダ・本そのものは対象外で、スタックはメンバーへ展開して100件までとする。

やり直しの構成は ZIP の本体パスとエントリ名、PDF の本体パスとページ番号を `combine.db` に保存する。
一覧にない元画像も書庫本体を基準に一覧と同じ補正・回転・編集を解く。PDF のパスワードは構成へ保存せず、
保存済み・セッション中に入力済みの値を使う。未入力で必要な場合は一度 PDF を開いて入力する案内を出す。

## フォルダ改名の退避と変換書庫 (§1.1246、検証待ち)

[設計](rename-stale-folder-plan.md) のとおり、前のフォルダのZIP/PDFページと通常の子項目をShell前に同じ範囲で退避する。RAR等のページは別のcache rootなので、edit_originのdrive付きfile_keyとconverted_archivesのsrc_path_keyから組を作り、後者はsrc_pathのdriveも確認する。フォルダ自身が以前書庫だった時の1組も含める。cache側の控えでbasenameが変わらない場合は、控えの中だけでbasenameへ退避印を付ける。

後で親を改名する際は、ディスクに無い退避済み書庫だけをkind=convertibleと途中/末尾の退避印で選び、予測cache rootの組を補う。別driveの台帳と新たに開かれた印のない書庫は補わない。復元の候補/コピー元は退避キーのまま、確認画面だけ途中のフォルダ名の印も読み替える。

### 本のページから元の書庫・文書へ移動 (§1.1345)

記録は変換キャッシュでなく元の書庫のパスと内部名、文書のパスとページ番号を持つ。
移動は既存の変換確認・パスワード入力に従う。選ぶページは `StartupListIntent::RestoreList` の
一時的な値で運び、`StartupListRestore` の保存形式は変えない。
ZIP 系は絞り込み前の木で完全一致を優先し、無ければ大文字小文字を無視した一意の一致だけを使う。
見つけた階層を `restore_prefix` で開く。書庫自体が無ければ移動せず、開いたがページが無い場合は
書庫の一覧を残して共通ダイアログでパスと内部名を見せる。
詳細は [元の場所の設計 §4](book-page-origin-plan.md#4-移動の操作)。検証状況は同 §11。
