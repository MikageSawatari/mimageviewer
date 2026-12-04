# 本照会 R1 / R5 / R6 の実装引き継ぎ

最新の実機追補: [パネル・帯・履歴・音声診断](duplicate-detection-feedback-20260909.md)。実装/独立レビュー/全体 gate（7941 件）/portable 更新済み。音声途切れは継続報告があり、診断ログでの原因特定と新版実機確認が残る。以下は統合前を含む経過記録。

前回: [v3.7.0 統合記録](duplicate-detection-merge-v370-20260909.md)。マージ・独立レビュー・全体 gate（7929 件）・portable 更新済み。以下の 7789 件と v3.6.0 成果物は統合前の記録。利用者実機確認は引き続き未完了。

2026-09-08。最新の利用者指定によりB着手から、親 Astra / medium が設計・進行、Sol / xhigh が実装・テスト、別の Sol / xhigh が独立レビューを担当する。
本書は [レビュー修正記録](duplicate-detection-review-fixes-20260907.md) に蓄積した現合意を整理したもの。
Bの独立sameTX engineはbf7e7f3c9で保存し、14件回帰・独立Solレビュー済み。Cの製品caller接続も独立Sol承認・関連38件成功・source checkpoint済み。実本5頁/400頁の独立oracleは成功、実engine cold/warm n3とCPU/peak pilotも記録済み。実行中の非同期取消compositionは4件と独立Solレビューで検証済み。通常4条件のcold/warm各20標本、大規模UIのrelease補助測定、特殊大規模/世代更新8条件の各3標本も完了。検証版への採用を承認し、最終gate（main7789成功）とportable更新・24files照合も完了。利用者実機は未完了。
撤回した案を再採用せず、矛盾は実装前に根拠とともに親へ戻す。**製品への接続・大規模条件・最終全体gateを検証し、ポータブル検証版を更新済み。利用者実機の受入は未完了**。
R4 の全体テスト・portable 作成と更新照合が完了し、独立owner/executorの第1区切りは3109b60e6で保存済み。
需要状態と完了通知もbe0075dc1で保存済み。22件成功後、通知fixtureだけ同期を補強し対象1件が成功した。独立coreレビュー通過。
global dispatch gateはad2130581、専用readonly reader第1区切りは5e0d2bd1b、配列追随・ZIP effective orderは69f33e6a9、MIH kernel単独は2ffe3b60e、再列挙classifier単独は44f256253で保存済み。各狭域回帰・製品check・独立レビュー成功。疎result/UIはAの3fd01996fで実装・回帰・画像レビュー済み。B/Cで本検索計算と製品query callerを接続済み。性能と最終配布前検証も完了し、利用者実機確認を残す。

## 修正対象と維持する性質

- R1: PDQ 半径32の一致は推移的でない。候補側の common 調査を省くと、判定不能な本を「同じ」と過大評価する。
- R5: 256ページの hit 上限は、8冊を超える common の証拠にならない。
- R6: 配列・SQLite・ページ順を異なる時点から組み合わせない。
- 単体画像の検索と cache は維持し、本照会だけを変更する。表示機能の削除、ページ間引き、hit 打切りは行わない。
- 利用者は音声途切れの解消を確認済み。高負荷の全走査を単純に復活させない。既存の低優先度実行を維持する。
- 通常設定と既存 portable の DB・配列を再生成・初期化しない。実データ計測は read-only または一貫した検証用 backup を使う。
- §9.2 の横断一覧、master への逆統合、push は今回の範囲外。

## 実装の区切りと責任

1. viewer client と公平な実行所有: `SimilarPanelState` → `App::query_similar_book` → manager / worker。
2. 一つの read transaction で完結する DB reader と配列追随。
3. worker が所有する厳密半径検索 MIH。
4. common / 候補発見 / 分類と alignment / ページ帯、および oracle・負荷検証。

各区切りで主要前提を既存コードと照合し、独立レビューと狭域回帰を入れる。
新 worker が取消・終了まで接続される前に製品の呼出先を切り替えない。
DB は commit 結果を値で返し、scheduler が通知する。DB から query owner へ依存させない。
worker から manager への強参照循環や、Connection と Transaction の自己参照構造を作らない。
同じファイルは Sol だけが編集し、親は設計文書を担当する。

## 公平な要求所有

- global の実行 worker は1件。既存の viewer bundle 内 `SimilarPanelState` が `BookQueryClient` を所有する。
- client ごとに要求ID、desired / requested / completed、取消、完成結果、最新待機1件を所有する。
  完成済みの同一要求を毎 frame 再投入しない。同一本を要求する2窓も別 client。
- 待機は FIFO / round-robin。同一要求の poll は順番を変えず、soft refresh の最初の投入は列末尾。
  既存の待機 refresh があれば最新1件へその場で集約し、連続更新で順番を毎回移動させない。
- client の origin 変更・撤回・drop はその client だけを取消す。park / raw swap は client を失効させない。
- 完了・失敗・取消の終了回収後は、UI polling を待たず次 client を実行する。
- `query_book(client, container_key)` 相当へ接続する。公開 API の引数になる client は opaque な公開型にできることを確認する。
- Cの独立Sol preflightでcrate-private aliasを公開引数にする不整合を検出。similar_indexの公開SimilarBookQueryClient wrapper（内部はBookQueryClient<Arc<BookQuery>>）とpublic Default/newへ訂正する。汎用executorは非公開のままに保つ。
- `current_item == None` / NotBook の早期 return でも当該 client の要求を撤回する。
- 起点は本の key。Item 用 `begin_origin` のページ key 変更を、そのまま本照会の取消キーにしない。
- 既存 `last_ready` は ItemQuery 用。本の直前結果が既に保持されているという前提を置かない。

scope / store / shutdown と要求 origin の変更は hard invalidation。
同一 store の配列更新・compaction は soft stale とし、整合した実行中 TX の結果を一度公開し、refresh を集約する。
同じ hard identity の旧 Ready は refresh の待機・実行中にも取得できるよう保持する。
`requested` は実行中 ID を維持し、soft 更新は wanted と待機だけを更新する。完了採用は実行 ID と
hard identity の一致で判断し、wanted ID 一致を要求して実行結果を捨てない。
A実行＋B待機中の連続soft更新では、Aの結果を採用した後、UIpollを待たずB→A refreshへ進む。
hard origin/scope/store更新はReadyを即退役し、A→B→Aでも旧完了が復活しない要求世代を使う。
現 `BookQueryState::Idle` 代入を一律置換せず、`configure`、scope、run 終端、配列公開の意味で分類する。
第1区切りの接続では現 `Arc<Mutex<BookQueryState>>` を置き換える。次を明示してから切り替える。

- 現 scheduler shutdown は index cancel だけなので、manager Drop から新 book owner の停止・wake・終了回収を接続する。
  Drop は signal/cancel/wake までとし、UIで join・DB待ちをしない。worker側の停止と資源解放を回帰で観測する。
- `retain_loaded_snapshot_during_run` は roots configure による hard、`publish_snapshot_if_current` と
  run の正常終端は soft。`start_memory_load` の Ready / Missing / Failed 公開も待機 worker を起こす。
- `SimilarPanelState` は true close でも drop されない。実 close で当該 client を明示撤回し、
  bundle park / raw swap では保持する。client Drop だけを close の取消条件にしない。
- park でも使う `invalidate_similar_preview` へ本照会の取消を混ぜない。
- scheduler は現 state lock 中に旧 owner へ到達する。新 owner の lock から scheduler / memory / DB を
  取りに戻らず、通知・dispatch は guard 解放後に行う。

先に opaque client・公平 owner・executor の終了/取消を回帰で確認し、次に manager / scheduler 通知と
viewer 撤回を一緒に接続する。旧分類器を一時的に executor へ移す段階は R1/R5/R6 の判定修正完了とは扱わない。
先行 module は `src/similar_book_query.rs` を想定し、独立レビューで次の境界を合意した。

- client は移譲可能・非Clone。初回登録のWeakとexecutor identityを照合し、別managerへの投入で旧登録を残さない。
- 実行権は global `Running(client_id, request_id, cancel)` だけを正本とし、client側はそのidentityを参照する。
- Condvarはlock下で状態述語を再確認するloop。未起動・常駐idle・job実行を区別し、lazy spawn失敗もterminal化する。
- 受付/停止はworker lifecycle enumから導き、shutdown boolを重ねない。clientの未投入/待機/実行ID参照も
  単一phaseへまとめ、未bind/登録済みは一つのbinding enumとする。completedはrefreshと共存する独立結果cache。
- refresh世代はownerが通知受付時に単調発行する。外部DB/配列連番をIDとして渡さず、遅延通知で
  global世代や新規clientのdesiredが後退しない。DB/TX/配列の世代選択はruntimeの別契約とする。
- shutdownは受付拒否・待機退役・実行取消・wakeを行い、job終了後にworker-local資源をdropする。
- reader/MIHを将来のworker-local runtimeへ置けるAPIとし、client/待機jobに巨大snapshotやmanager強参照を捕捉しない。

純mock段階で公平性・supersede・withdraw/drop・失敗後dispatch・shutdown回収を検証する。
旧query計算にはまだ取消点がないため、通知・viewer lifecycle・取消可能な実計算を揃えた後を製品caller切替の完成境界とする。

### manager接続のconstructor所有（先行source監査済み）

現executor constructorはfactory/probeを呼ばずlazyである。SimilarIndexSchedulerをArc::new_cyclicで構成し、
schedulerだけがBookQueryExecutorを所有、factory/gate/runtimeにはWeak<Scheduler>を保存する最小接続が可能と独立coreが確認した。
managerの旧book ArcMutexは撤去してscheduler.book_queryへ委譲する。Weak upgradeは一時参照だけにし、
runtime fieldやidle中へArc<Scheduler>を保持しない。後付けOnceLock配線や第二ownerを作らない。
managerDropの既存scheduler.shutdownからexecutorの明示shutdownを呼び、indexerがschedulerを保持中でもqueryを即取消する。
明示shutdownとDropは同じinner.shutdownへ委譲し、scheduler/state/active_cancel guard解放後に通知する。
現inner.shutdownはcompletedを保持するため、この接続時は同じshutdown正本で完成結果も退役させる。
実store変更は同TXの観測結果を持ち帰り、TX/DB/memory/scope/scheduler guard解放後にknown storeを更新してhardを一度通知する。
known storeのUnobserved/Knownはscheduler/executor寿命へ束縛し、runtimeだけに置かない。
store Xの別client Readyを保持→runtime panic→DB Y→新runtime Unknownという反例では、runtime-local ownerだとXの結果が退役しない。
scheduler側の単一ownerで短時間更新し、guard解放後に実store変化だけglobal hardを通知する。
普通のruntime再起動だけで全clientを無用に失効させず、manager新規作成ではUnobservedから始める。
factoryの既存Fn() APIを拡張しなくても、runtimeがWeak schedulerを一時upgradeしてそのbook executorへ通知できる。
具体な実装とshutdown/strong-cycle回帰はcaller接続時に行う。先行owner/kernel単独commitの完成には含めない。
CのfactoryはWeak schedulerとEngineSlot::Vacantを持つ軽量adapterを返す。DB openはworkerのexecuteで行い、
成功時だけReady(engine)としてreader/MIHを再利用する。DB無しNoneは当該NotIndexed、実open errorは当該Failedとし、
両方ともVacantを保つ。factory Errへ載せるとgeneric executorがFIFOを消してFailedに固定され、soft更新も受けなくなるためである。
この境界は親・独立coreが確認した。実soft更新による次要求で再試行し、dispatch signalだけやUI毎frameのopen retryへ置換しない。
最小回帰はDB無し→NotIndexed→DB作成/soft通知→自動Ready、およびopen error後も別clientが進むこと。
Missing/Failed gate→Runと、実worker_running時のNotIndexed→Preparing表示投影は既合意の意味を維持する。
### caller接続の追加監査と要求範囲の再評価

独立UI監査で、current_item=Noneはmetadata panelのOption::mapでhelper自体を呼ばず、非対象itemは
App helperでNotBookへ早期returnすることを確認した。可視Similarでこれらを受理する際は明示withdrawする。
DB計算の完成結果NotBookは別で、同一起点の完成結果として保持する。
通常true closeとfinish_fs_navigation_sequenceのViewerExitedは明示withdrawし、had_navigation_ownerの有無へ依存させない。
旧ページを維持するscan失敗/Supersededは保持する。retire/build abortのpayload Dropは当該clientだけを退役する最後の保証。
manager早期return前にbinding/desiredを更新する。

hidden/Info中の物理viewer起点を常時追従する案は、元R1/R5/R6への追加要求だったため、親と独立coreが範囲を再評価した。
要求originは**そのclientが最後に実際に受理したqueryの本**とする。非表示中の旧本完走は同じ論理要求の完了である。
再表示の実queryでは既存shown_items.first()による最新keyを先に受理し、hard照合した戻り値だけを描く。
これで別本のReadyを公開せず、非表示の全contextへshown-origin監視を追加する必要はない。

現在のresolve_spread_pairはcache miss/recheckでrotation_db.get_manyへ到達し、全AtRest巡回へ広げると同期IOを増やす。
旧layoutやSingleへのfallbackは起点の意味を変える。これらを新しい監視用に拡張・代用する案は採らない。
物理item代入の瞬間からworker内部cacheの旧完了writeを禁止することも、最後に受理した要求を所有する契約には不要。

ただし現executorの全client soft再投入をそのまま残すと、非表示中も索引更新のたびに仕事を作り、元挙動よりCPUを増やす。
独立coreと次の需要型を合意した（第1sliceへの追加実装・UI需要境界の監査は後続）。

- container_key OptionをDemand::{Withdrawn, Active{key}, Retained{key}}へ置換し、hidden boolを重ねない。
- Retainedは既実行/既待機1件と完成cacheを保持する。softはdesired世代だけ更新し、新規enqueueしない。
  Retainedのfinishもrefreshをenqueueしない。既待機のFIFO位置は変えない。
- Active復帰は実queryで最新keyを受理してから行う。visible通知だけで古いkeyを再投入しない。
  同keyなら旧Readyを取得しながら最新refresh1件を要求、新keyならhard切替する。
- hard scope/storeはRetainedを含め既仕事取消・cache退役。置換jobはActiveだけをenqueueする。
- trueclose/dropは需要に関係なく即withdraw。park/raw swap/AtRestへの格納は実UI非表示と同義ではないため、
  それだけで需要状態を変更しない。client identity/cache/既受付仕事はbundleとともに保持する。
  一方、実際にfrozen表示へ移る意味的passive化では旧panel判定が再実行されないためRetainedが必要。
  既存transition_detached_window_stateでto=Parked/ParkedLive確定後、window_idの既存bindingから
  当該clientへ到達してretainする。Closing経由もあるためfrom=Active限定にはしない。binding無しはno-op、
  mounted clientへのfallbackはしない。Active/Resuming遷移だけでは需要を復帰させない。
  snapshot失敗前にも走るreset_detached_pause_foreground_modesへ便乗しない。predicate/viewport/placementは
  変更せず、接続時にdetached plan§11へ意味的遷移と所有境界を記録する。
- 実panel/tab/windowの需要変更はIO不要のretain操作へつなぐ。描画されないframeを即非表示と誤認しない。
  独立UI監査で、draw_metadata_panel_innerの実visibility false・tabs後Info、fullscreenの実panel選択blockが
  metadataを抑止した場合、通常panel blockを通らないnative presenter委譲分岐をRetained入口として確認した。
  音声/編集/分析/panoramaも実panel選択判断に合流する。native overlayへclient/commandを持ち込まない。
  未描画frame/park/raw swap/一時borderless移行/startupの一時returnは無変更とする。
- closeボタン後も同passのqueryまで流れる現経路に注意。tabs処理後・shown-origin解決前に現在の
  fs_info_panelと既存visibility条件を再確認し、閉じた後の新query/Active復帰を防ぐ。
  非需要時の同pass描画を維持する場合、同identityの既completed参照だけを許し、受付を起こさない。

旧Ready保持中は現UIのPreparing限定request_repaint_after(200ms)が走らない。
soft完了やworker致命失敗をlock解放後にUIへ通知する境界（依存注入notifier等）、またはrefresh状態の返却を
adapterで接続し、操作待ちにならず新しい結果が表示されることを確認する。独立UIのsource監査では、
ROOTへの一度のrequest_repaint_of(ROOT)がactive viewer更新→所有bundle mount→show_viewport_immediateの
同期callbackを通り、可視detached本パネルにも届く。passive detachedはfrozen snapshotのみで別通知は不要。
generic executorへFnを注入し、App/manager層でctx cloneを捕捉する。完成/致命失敗の公開とlock解放後に呼び、
古いviewport IDや追加timer/loopを持たない。この経路はsource監査済みで、実行検証は後続。
第1sliceの純executorへegui型を持ち込む必要はない。
### 未ロード時の受付と実storeの識別

草稿でOriginへraw store_idを必須にすると、現Unloaded/LoadingでPreparingを返す受付と衝突する。
親・独立coreはclient要求を本key、requestのhard identityをowner内部のopaque環境世代へ分ける方針を承認した。
第1区切りへraw DB型を入れず、初期ロード中もdesired/FIFOを保持する。memory Ready/Missing/Failedの通知で
再開または終端化するadapterは第2区切りで接続する。UIでDBを開いたり、ゼロstore IDを未確定sentinelにしない。

実store IDはruntimeが同TXで観測し、未確定/確定は型で表す。
配列のstore不一致はsnapshot候補の棄却と同TX memory-only fallbackであり、既知の実DB store変更と区別する。
shared base X・DB Yの反例では、Yを実storeとして確定後に旧base Xを見るたびhard世代を進めてはならない。
それを行うとYの要求を永久に取消す。実DB storeの変更時だけhard失効し、配列選択はruntimeの整合条件で処理する。
### 初期ロード待ちとglobal dispatch gate（第2区切り前提）

独立core監査により、Preparingをcompleted terminalとして保存する案は採らない。
初期A/BのFIFOを消費してから単にwakeすると再dispatchされず、Deferredを末尾へ戻す案も順序変更とlost wakeを招く。
推奨境界はglobal gateとowner通知ticket。owner lock下でticket/FIFO/shutdownを読む→guard解放→readiness probe→
ownerを再lockしticket不変なら待機、変更済みなら再probe。待機中はFIFOを消費しない。
publisherは正本を更新し全guardを解放してからticket更新/wakeする。probe直後・wait直前のReady通知も取り逃さない。

Memory Unloaded/Loadingでもloaderの開始・進行義務がある間は待つ。表示用IndexProgress::RunningはDB open/repair後に
立つため、開始義務の判定にはscheduler worker_running等の実所有を照合する。probeからfallback loaderを始めない。
初期open中にBookQueryFallbackが先行してMissingを公開すると、Unloaded限定の後続loader開始を妨げる反例がある。

indexer終端後にもUnloadedでproducer不在なら、無条件の待機では進行しない。
この限定終端では共有snapshotなしで照会可能として、同TX read-only readerとmemory-only fallbackへ進む方針。
実DB無しはNotIndexed、読取失敗はFailedへ終端し、queryからmutable load_or_rebuild/pruneを始めない。
具体的なMemory/scheduler状態射影は実装担当が着手前に検証し、暫定案の全Unloaded待機を再採用しない。

通知はload Ready/Missing/Failed公開だけでなく、load spawn失敗、index worker正常/取消/失敗終端、
finish_workerのDB open失敗等、spawn_worker失敗、scope configureのretain/unloadにも必要である。
memory epoch更新とprogress/state確定を済ませ、scheduler/state→book ownerのnested通知を全guard解放後へ移す。
旧epochのload結果を捨てる場合、旧結果として通知せず、その原因のscope変更側が再評価を通知する。
FIFO保持、probe直後のReady通知、Unloadedでのindexer失敗終端、待機中hard cancel/dropを回帰で確認する。
実コードの追加照合により、Missing/Failedをglobal gateのCompleteへ直接写像する案は撤回した。
start_memory_loadはUnloaded以外で開始せず、array_update_loopもReady以外の配列を更新しない。
ItemQueryFallbackが初期DB openより先にMissingを公開すると、indexerがDBを作成しても共有memoryにMissingが残り得る。
Failedには派生baseの読込/保存失敗も含まれ、いずれも現在DBの不存在・読取失敗の証拠ではない。

独立coreと合意した製品射影は次のとおり。

| memory状態 | dispatch |
| --- | --- |
| Ready | Run。共有snapshotは候補としてTX整合を検証する |
| Loading | Wait。実loaderの完了・失敗・epoch変更通知で再評価する |
| Unloaded、実loader開始義務あり | Wait。表示用Runningではなくschedulerの実所有を読む |
| Unloaded、producer不在 | Run。共有snapshotなしで同TX内のmemory-only fallbackを使う |
| Missing / Failed | worker_runningにかかわらずRun。共有snapshotなしでDBを読み、実不存在はNotIndexed、実読取失敗はFailed |

表示互換はcompletedと返却値を分ける。実NotIndexedをownerに保持し、有効keyかつ実scheduler稼働中の返却時だけPreparingへ投影する。
Preparingをterminalとして保存したり、毎frame再投入したりしない。実Ready・実読取Failed・OFF対象のNotIndexedは補正しない。
これは独立coreが承認した後続adapter接続の契約であり、先行generic gateはまだ製品UIを変更しない。

共有loaderの再試行設計や単体画像検索は、この本照会の区切りで変更しない。
runの正常/取消/失敗終端、finish_worker、spawn失敗はsoft失効とgate ticketを直接通知する。
request_array_refreshだけではMissing/Failed時にpublishが起きず、private readerの完成結果も再計算されないため、代用しない。

### generic gate先行区切りの実装合意

BookQueryDispatchGate<T>はRun / Wait / Complete(BookQueryTerminal<T>)を返し、製品DB型を持たない。
Weak通知口からownerのdispatch ticketを更新してwakeする。FIFO先頭はprobe前に消費せず、owner lock外でprobeし、
再lock後にticket・head・lifecycleを再照合する。Waitは同じ述語でCondvar待機し、Completeはruntimeなしで先頭要求を終端する。
Runが確定するまではruntime factoryも実行しない。worker localは未初期化/利用可/再生成待ちを単一enumで表し、製品callerはまだ切り替えない。

独立coreの条件: head比較はclient IDだけでなくkey/hard generationも含めるか、hard/origin変更側でticketを進める。
同clientのA→B→Aやglobal hardを取り逃さず、同じ要求の毎framepollではticketを進めない。
signalだけではComplete済み結果のfreshnessは更新されない。MissingをComplete(NotIndexed)にした後、Ready公開がwakeだけだと旧結果が残る。
soft_refresh / hard_invalidateは失効とdispatch ticketの更新を同じowner lock下で行い、製品publisherもこの統合通知を使う。
soft更新とsignalを別呼び出しにして、その間の古いprobe Completeを新refresh世代として保存してはならない。
古いComplete probeを停止→soft更新→再probeでRunとなる回帰を含める。signal単独は待機解除専用である。
Runはsnapshot permitを保持しないため、runtimeの再captureでLoading/UnloadedになっていてもPreparingをterminalへ保存しない。
hard取消なら破棄し、まだ有効なRunなら同TX read-onlyとmemory-only fallbackで実terminalまで進める。

回帰対象は待機中A/BのFIFO保持、probe直後の通知、Complete後の次client、wait中hard/withdraw/drop/shutdown、
Run前factory/executeが0、lazy化後のruntime init失敗・job panicからの再構築である。
初回gate回帰は28成功。独立レビューでruntimeのOption＋restart boolを単一enumへ直し、probeを停止する3回帰の失敗時回収を補強した。最終tests3も28成功、check成功、独立再レビュー承認。
probe停止中のsignal/soft/ABA操作は別threadで行い、bounded返却結果を保存してから必ずprobeを解放し、回収後にassertする。
将来probeをowner lock中へ戻す誤修正があっても、テスト自体を停止させない。

## 同一 SQLite read transaction

専用の read-only 接続を worker local に持つ。schema 更新を行う `SimilarDb::open_at` は照会 reader に使わない。
DB不在と権限・破損・schema/read errorは区別し、is_file=falseやCannotOpenを一律NotIndexedへ畳まない。
既存 SQL は private な `&Connection` helper へ共有し、旧 public wrapper の挙動を維持する。
`BookReadSnapshot` は reader の transaction 期間だけを借用する。

捕捉した配列・scope・要求から read TX を開始し、同 TX で store_id と変更連番を取得する。
BEGIN DEFERREDだけでは読取snapshotは固定されず、最初のmetadata SELECTで固定される。
先行実装はsimilar_db内のSQL helper共有・専用reader・with_snapshot要求scopeまでとし、MIH/classifier/manager callerは接続しない。
編集範囲はsrc/similar_db.rsとCargo.tomlのhooks featureに限定した。similar_search_arrayの非永続fallbackとZIP comparator/effective orderは次区切りであり、このreader保存の完了へ含めない。
変更連番 `read_seq` は履歴 prune 後も残る `sqlite_sequence` を読み、履歴の `MAX(seq)` で代用しない。
配列を同 TX の連番まで delta 追随してから、起点・候補・common・ページ帯をすべて同じ時点で解決する。
対象の identity、revision、signature、quality、Complete 状態、hash version、scope、page-order version も混在させない。

- store 不一致、履歴欠落、配列が TX より先なら、同 TX 内でメモリ上だけの compact base を作る。
- 本照会から persistent `load_or_rebuild` / rebuild / prune を呼ばない。
- `ItemChangeBatch` 自体に store_id はないため、別途 store を照合する。
- ページ順修復は item_change を増やさない。`worker_loop` → `repair_page_order_if_stale` →
  `renumber_container_pages` の commit 成功を `NoChange / Committed` 相当で通知する。
- 修復対象 container が0でも order-version の commit があり得る。件数0を理由に通知を省略しない。
- 同じ変更連番でも修復後の要求IDを更新し、起点・候補・common のページ順を同じ version へ揃える。

### 専用SQL readerの取消境界

ローカルrusqlite 0.31とbundled SQLiteの独立調査に基づき、hooks featureのprogress_handlerを専用readerへ付ける方針。
Arc<AtomicBool>をAcquireで読み、追加の監視workerや共有writerへのhandler登録は行わない。
get_interrupt_handleだけではidle時のinterruptが次SQLへ持ち越されず、flag確認からSQL開始までの取消を取り逃す。

handler closureはConnectionが所有する。要求ごとのRAIIでerror/panicも含め解除し、旧cancel tokenを次要求へ残さない。
statement/Rowsの終了、hook解除、readTX rollbackのborrow/drop順を具体的な実装で確認する。
SQLITE_INTERRUPT/OperationInterruptedは当該cancel=trueなら取消、falseならFailedとして原因を保持する。
SQL外のRustループには別途取消点が必要である。

SQLiteのbusy待機はprogress handlerやinterrupt flagを見ない経路があるため、即取消の保証とはしない。
新readerは接続既定の5秒を明示する案とし、schema移行用writerの180秒は流用しない。最終待ち時間と実測はreader採用時に記録する。
busy handler用の別所有構造や監視workerは先行gate区切りには追加しない。
隔離DBで長時間SELECT中の取消、同Connection次要求成功、error/panic後の解除、別writer非干渉を検証する。

### ページ順修復が失敗・未完了の場合

実装前の再照合で、現repairは失敗をlogして続行するため、旧versionを同TXで読むだけでは
古いZIP順のalignment/ページ帯を正しくできないと判明した。親・独立coreは次のprivate正規化を承認した。

- stored order versionが現行と異なる場合（旧/将来versionとも）、Complete ZIPだけを対象にする。
- 同TXの全item_id/item_keyを取得し、既存renumberと同じprefix除去・compare_book_pagesで採番する。
  hash/quality/index Noneを落とす前の全key集合を使い、その後に照会適格行へordinalを対応付ける。
  旧hash行が間にある実index0,2を、filter後の0,1へ詰めない。
- writer修復とreader private採番で全key SQL・純order helperを共有し、comparatorは引数で渡す。
  DBからscheduler/UIへ依存させない。mapは必要な対象ZIPごとにTX内共有し、全corpusの文字列表を常駐化しない。
- origin/candidateのVec自体をeffective ordinal順へ並べ直し、resolve_pages_by_item_id由来の辺にも
  同じmapを適用する。alignmentだけ新順、origin_page_keys/stripや対応辺だけ旧順という混在を作らない。
- DBのpage_index/version/item_changeを変更しない。現行versionはstored ordinal、PDF/physical順は従来どおり。
  将来versionを永続的に下げず、実行中viewerの現行順だけをprivateに導く。
- metadata読取失敗はquery Failedへ伝播する。恒久Preparing・旧順のReady・queryからの永続修復は行わない。

ZIP移動先はitem keyのentry名、帯clickはother_targetを使うので、private ordinalで別entryへ移動しない。
writer修復成功commitの通知（0containersを含む）は引き続き行い、失敗を成功通知へ変えない。
修復前後の結果/strip一致、旧hashの穴、quality0、index Noneと正しいentryへの移動先を回帰で確認する。
### 配列追随・ZIP orderの第2区切りの実装合意

編集担当はSol、対象src/similar_db.rsとsrc/similar_search_array.rs。comparatorは注入するためsimilar_indexの実callerはまだ変更しない。
BookReadSnapshotのmetadataに対し、private/shared候補はstore一致かつbase.seq <= snapshot.seq <= read_seqだけを適格とする。
(base.seq,snapshot.seq)降順、完全tieだけ既存MIHが保持するBaseArrayとのArc identityを優先し、出自だけでは順位を変えない。
equal-seqはArcを再利用し、選択したsnapshotのseqから同TX batchで追随する。

最高rank候補が履歴不足なら、低rankへ後退せず、元合意どおり同TX全適格行から非永続base(read_seq)を構築する。
shared(base100,seq100)/private(base0,seq200)/TX201、history151..201では下位候補なら追随可能だが、
再構築も正確であり、より新しいbaseへ前進させる方針を維持する。この反例は結果・seq・非永続性の回帰に置く。
future/store不一致/no候補/apply不整合も同TX fallbackとし、Cancelled/DB read errorは履歴不足へ変換せず伝播する。
候補列、既存delta map複製、change適用、大きなrecords変換は周期的に取消を確認し、前後の確認だけにしない。

全ZIP key SQLとprefix除去/pure stable sortをwriter/private readerで共有する。
通常の正規化ZIP keyではcompare_book_pagesが元文字列まで比較し、異なるUNIQUE keyの完全Equalは生じない。
任意comparator/旧keyに備え、同点時は現在の保存済みページ順を保持するため全key取得をORDER BY page_index,item_idで明示する。
現item_container_idx(container_key,page_index)があるため、旧ORDERなしSQLをrowid順と断定してitem_idだけへ固定しない。
新しいitem_key二次比較は足さず、stable comparator sortを維持する。

stored order != currentのComplete ZIPだけ、hash/quality/page_index filter前の全key集合から必要な本ごとのrequest-local mapを作る。
book Vecとresolve edge双方へeffective ordinalを適用し、book Vecも新ordinal順に並べる。旧hash等の穴を詰めず、移動先keyを保持する。
期待値は既存writer renumber後と比較する。load_book_pagesはindex None行も返し、writerは全keyへSome ordinalを付けるため、
current hashのNone行はprivate map後に適格化し得る。旧hash行は取得対象外でもordinal穴を予約する。
永続DBのversion/page_index/item_change、similar.baseは書き換えない。MIH本体・generic owner・製品callerはこの区切りで接続しない。

## worker 専有の MIH と世代選択

当初から2026-12のStage Bまでは、PDQ 256bit を16bit×16に分割する。1 block は距離2以内（137 bucket）、残り15 block は距離1以内
（各17 bucket）、計392 bucket を読む。どこにも入らない署名は距離が最低33なので半径32を漏らさない。
最後に全256bitの距離を検証し、row を重複排除する。これは近似・sampling ではない。

### 2026-12 Stage C: ブロック記述子と距離別の走査

`MihLayout` / `MihBlock` の定数記述子でbit開始位置・幅・探索半径とslot開始位置を持つ。
初版では総行数`2^21`をしきい値にしたが、2026-12のP2対応で以下の配列容量比較に置き換えた。
`base_layout` はbaseの総行数Nと、索引化するquality>0の行数N_eだけで選ぶ。
N_eは新しいbaseを構築する前にmetadataだけを1回走査して数え、1024行ごとと終端に取消を確認する。
supersededは索引化後のmaskなのでN_eから減らさない。同じbaseの完成索引を再利用する場合は数え直さない。
比較式は`base_layout`のdoc commentに集約し、容量計算はchecked / u64で行う。

```text
13block: (16,515,072 + 1) × 4 + 13 × N_e × 4
変更前: ( 1,048,576 + 1) × 4 + 16 × N_e × 4 + 4 × N
```

13blockの値が変更前以下のときだけ、21bit×7（各r=2）＋19bit×1・18bit×5（各r=1）を使う。
それ以外は16bit×16とする。変更前の値には旧base_marksの総行数N×4byteを含め、
構築中だけのcounts表やdeltaはこの定常配列比較には含めない。
同値な条件は`12 × N_e + 4 × N ≧ 61,865,984byte`で、全行quality>0なら
**3,866,624行ちょうど**から13blockを選ぶ（1行少なければ16block）。
例えば総行数2^21・N_e=3なら16block、N=N_e=4,662,417なら13blockとなる。
データの行数だけで決め、実行時の負荷・空きメモリでは選ばない。どちらも厳密半径32の結果は同じ。
均等寄りの代案は採らず、指定の幅を使う。容量条件を満たす範囲での性能は未実測。
両記述子とも連続・重複なしの256bit分割、半径0〜2、Σ(r+1)≧33をテストとdebug_assertで確認する。
LSB-firstの最大4byte切出しを使い、byte / u64境界をまたぐ18〜21bitも同じ規則で扱う。
記述子はメモリ上の派生索引専用で、similar.baseの形式は変更しない。

deltaは有効行（Liveかつquality>0）があるときだけ16bit×16で構築する。
有効行がなければ`delta_postings = None`で、offset表もpostingsも作らずbucket走査もしない。
有効行確認は1024行ごとと終端に取消を確認する。空deltaでも終端の取消確認は残す。
baseの完成後にdelta構築が取消された場合は従来どおりBaseOnlyを保持する。

構築のslot表は1本（slot数＋1のu32配列）だけとする。
計数→その場でexclusive prefix sum→各slotのcursorとして充填→右へ1要素ずらして開始位置を復元する。
計数・prefix・充填・復元は各1024行/slotと各段の終端で取消を確認し、未完成の表は公開しない。
行数・bucket計数・posting総数とcursorのchecked演算、TooManyRows / TooManyPostings / BucketOverflowは維持する。
countsとoffsetsの併存、別cursor配列はない。旧deltaをdropしてから新deltaを構築する所有境界も維持する。
計数と充填はblockを外側、行を内側の昇順に走査し、ランダムなslot表へのアクセスを1block分（最大8MiB）に収める。
各slotは1blockだけに属し、slot内の行の昇順は従来の行優先と同じなので、offsets / rowsの内容は変わらない。
eligibleは最初のblockだけで数え、各blockの1024行ごとと各段の終端で取消を確認する。行数比例の一時配列は増やさない。

各postings内の走査を全blockの距離0→r≧1の全blockの距離1→r=2の全blockの距離2へ変える。
同距離では記述子のblock順、bucket内では元のrow順とし、base完走後にdeltaを走査する。
全256bit距離とsuperseded確認後、各block距離dがそのblock半径以内となる組のうち
辞書順で最初の`(d, block番号)`だけがrowを報告する（`first_matching_block`）。
この判定はhitだけで行い、marks / scratchを復活させない。署名の重複は別rowとして残す。
Stage Bまで維持していたhit順はここで変わる。

自己確認では、`resolve_signature_books` / `resolve_hit_chunk` のcommonは同TX内の適格性・品質・scope・
有効page_indexを通った異なる本が9冊あるという集合の性質である。
RareはExhausted後の最後のchunkまで解決し、BTreeMapで本ごとに`min(件数,3)`を保持する。
候補発見はそのキー順で行うため、正常データの結論・候補順・予算はhit到着順に依存しない。
HitFactMemoの上限とpage-order resolverのFIFOは再計算の有無だけに作用する。
同一性・revision・PDQ・距離のInvariant検査は省かず、DB不整合では検出箇所/早期Stopとの前後関係が
変わり得る。取消・SQL等の失敗時刻は成功結果の順序非依存性とは別である。

自己計算（実測ではない）ではN=N_e=4,662,417、一様なblock値、deltaなしの場合、
13blockは1,739 bucket、平均posting数は21/19/18bitの各bucketで約2.223 / 8.893 / 17.786行、
検索あたり約5,478 posting（旧約27,888の19.64%）となる。
slot数16,515,072、offsetsは66,060,292byte（63.000MiB）、rowsは242,445,684byte（231.214MiB）。
構築中のMIH配列peakは両者の和308,505,976byte（294.214MiB）で、定常と同じ大きさ。
選択の比較対象である変更前のoffsets＋16block postings＋base_marksは321,238,664byte（306.357MiB）で、
13blockは12,732,688byte（12.143MiB）少ないため、この件数では容量条件を満たす。
baseの48byte/行とsuperseded maskを足すと532,884,800byte（508.199MiB）。
allocator・DB・engineのmemo・他ownerの旧base・delta等はこの値に含めず、プロセスpeakは設計担当が測る。
従来16×16のoffsets単体は4,194,308byte（約4MiB）、旧構築中のcountsとの合計が約8MiBである。
この段のcargo（fmtを含む）・テスト・ベンチ・検証版ビルドは実装担当では未実行で、共有runnerへ引き継ぐ。

#### Stage Cの回帰と引き継ぎ

追加したテスト（すべて`src/similar_book_mih.rs`内、未実行）:

- `book_mih_descriptors_and_bit_extraction`: 記述子の条件、全256単bitと乱数の切出し（旧`book_mih_descriptors_threshold_and_bit_extraction`から選択境界を下記へ分離）。
- `book_mih_base_layout_legacy_capacity_boundary_and_checked_overflow`: 全行有効およびquality0混在時の容量が等しい境界、総行数/有効行数が1行不足、quality0が多い条件、466万件の選択、checked容量計算のoverflow。
- `book_mih_base_layout_counts_quality_and_cancels_before_publication`: quality>0の行数を数え、追加走査の各1024行/終端で取消し、旧base退役と未完成索引の非公開、再試行のhit一致。
- `book_mih_base_layout_reuses_completed_base_without_recounting`: 同じbaseの完成索引と同じsnapshotの再利用で追加の計数走査をしない。
- `book_mih_large_radius32_unique_rescue_at_every_block_bit_and_distance33_excluded`: 13blockの各bitを起点に唯一の救済blockを作り、距離32の256行だけを報告し、対の距離33を除外。
- `book_mih_scan_visits_all_distance_zero_before_one_before_two`: 後方blockの距離0/1が先頭blockの距離2より前に報告される。
- `book_mih_empty_or_ineligible_delta_has_no_postings_or_bucket_scan`: 空・削除/quality0だけのdeltaはNoneで追加bucket走査なし。有効deltaは常に小記述子。
- `book_mih_cancel_each_build_phase_never_publishes_partial_postings`: 両記述子の計数/prefix/充填/復元と復元終端で取消し、Emptyを保持。
- `book_mih_cancel_each_delta_build_phase_retains_only_completed_base`: 両base記述子でdelta各構築段を取消し、同baseの完成postingsだけを保持、再試行の全hitを総当たり照合。

更新したテスト（旧名に`book_mih`がないものはprefixを追加）:

- `book_mih_order_stop_and_brute_force_match_with_random_base_delta`: 旧`book_mih_order_and_stop_match_marks_reference_with_random_base_delta`。両記述子・delta有無・重複署名・superseded・quality0・削除・複数半径で独立marks参照とStop順を照合し、完走の集合/各row一回をbyte単位距離の総当たりで照合。
- `book_mih_exact_radius32_matches_brute_force_and_excludes_distance33`: 旧fixtureを両記述子で実行。
- `book_mih_same_base_reuses_base_postings_and_cancelled_delta_leaves_base_only`: 両記述子で再利用と取消。
- `book_mih_different_base_same_seq_is_dropped_before_cancelled_rebuild`: 両記述子で旧baseの退役。
- `book_mih_base_build_cancellation_never_publishes_partial_postings`: 両記述子で計数中の取消。
- `book_mih_cancelled_scan_retries_without_missing_or_duplicate_base_delta_hits`: 両記述子でbase/delta途中の取消と再試行。
- `book_mih_duplicate_bucket_probes_emit_each_row_once`: filter用の改名のみ。

設計担当の狭域filter（MIHの既存テストも含む）:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/similar_book_mih::tests::/)'
cargo nextest run -p mimageviewer --lib -E 'test(/similar_book/) | test(/similar_db/) | test(/dupe::book/)'
```

第2コマンドはエンジン・DB・本分類の回帰。整形・製品check・必要な共有runner gateと、
Stage B5との`similar_book_query_bench`のmetadata + outcomeの`result_sha256`照合は設計担当が実施する。
Stage Cでは成功照会のBookQueryStatsの件数の意味/値を変える意図はなく、経過時間は変わる。
ヒット順でcommonまでの訪問数・SQL chunk数・memo登録順は変わり得るが、これらの内部仕事量は結果ではない。
既存エンジンの結果期待値は変更していない。DB不整合・取消・失敗時の到達位置は同一性を保証しない。
前述の順序非依存性と容量計算は実装担当の自己確認であり、独立レビューは別途行う。

### Stage Bまでの所有・再利用契約（Stage Cの差分は上記）

- `DerivedBookSearch` 相当が不変 `SearchSnapshot` と base / delta の row index postings を所有する。
- PDQ record 全体を別コピーせず、base の共有 owner へ MIH の `OnceLock` 等を加えない。
- 2026-12 に BaseArray 自身を署名32byte配列と item_id/revision/quality の16byte配列へ分離した。
  定常の行データは合計48byteのまま（配列ごとのBox headerは1個増える）。MIHは署名を複製せず、
  距離計算・prefetch・初回訪問判定は署名配列のみを読み、visitorへ渡す直前だけmetadataを読む。
  deltaの形とsimilar.baseのv1/48byteレコード・header・checksumは変更しない。
  ファイル読込・compaction・SQLite読込はすべて直接SoAを構築する。BaseSearchRowsはBaseArrayの
  公開名を共有し、COUNTで確保したBuilderへSQL行を直接詰め、snapshotへ所有権を移す。
  全件AoS Vecとの一時併存はなく、同TX private baseも同じ経路を使う。SQLの行順・watermarkと
  行ごと/終端の取消確認を維持する。Rust APIの旧recordsフィールドはlen/record/iterへ置き換える。
- quality>0 の base を索引化し、superseded mask は quality0・削除を含む全置換へ適用する。
  delta は最終 Live かつ quality>0 だけを索引化する。
- 2026-12 に marks を廃止。半径内の row だけ、署名から前の block の探索半径
  （block 0 は2、他は1）に入っていなかったことを確認し、最初の訪問だけを報告する。
  base / delta は別々に扱い、Stage Bではhit の列・順序を維持した（Stage Cの順序は上記）。待機 client・UI は snapshot や巨大配列を保持しない。
- cache は派生検索1世代。旧 MIH を drop してから新世代を構築し、他機構が保持する base Arc も peak RAM に数える。
- 同 store で `base_seq <= snapshot_seq <= TX_seq` の候補から `(base_seq, snapshot_seq)` 降順で選び、
  tie は既存 MIH を再利用する。base の Arc identity も照合する。
- private base0/snapshot200 と shared base100/snapshot180、TX201なら shared を選んで追随する。
  未来の配列を巻き戻さない。履歴不足時に作った同 TX の memory base は再利用できる。
- 取消された未完成 MIH は破棄。完成 base MIH は origin / scope 変更後にも再利用できるが、結果は再利用しない。
  store 変更・shutdown は MIH も退役させる。
- scope と本の有効性は同 TX の解決で検査し、postings 自体へ scope を焼き付けない。

### MIH kernel着手前のAPI・再利用境界

独立UIレビューで試作と現SearchSnapshotを再照合した。実装前にSolが具体型/APIを提示し、次の条件を維持する。
同一BaseArrayのArc identityなら完成base postingsを保持し、新snapshot/mask/delta postingsへ更新する。
同じseqでも異なるArcのrow index互換を仮定しない。世代順位はsnapshot_for_book_readへ委譲する。
queryは全candidate Vec→全hit Vecを必須にせず、全256bit距離→superseded確認→署名による初回訪問判定の後にvisitor/bounded chunkへ渡す。
2026-12 の marks 廃止時（Stage B）は16bit×16とbucketの訪問順を維持した（Stage Cで上記記述子・順序へ変更）。距離は4個のu64のXOR/count_onesを共有し、
MIHは照会ごとにCPUのPOPCNTを判定して専用走査へ分岐する。未対応CPUは汎用走査を使い、全体のCPU要件は変えない。
bucket内の8件先の署名をchecked lookup経由でprefetchする（距離は1定数、性能効果は設計担当のベンチで確認）。
完走、用途上の途中終了、取消/失敗を区別する。commonは同TXで有効な異なる9冊を確認した後だけ途中終了できる。
候補発見の本別count3飽和は他候補の走査を打ち切る理由にならず、alignment列挙には流用しない。
取消点はbucket計数/prefix sum/postings充填/巨大bucket内部と各query bucketに置く。
2026-12 に marks と scratch および世代wrap clearを廃止したため、query取消で次queryに持ち越す訪問状態はない。
取消後の次queryでもbase/deltaのhitに欠落・重複がないことを回帰対象とする。
未完成indexは公開せず破棄し、同baseの完成postingsは保持する。別baseなら旧cacheをbuild右辺評価前にdropする。
旧delta/新delta、counts/cursors、他ownerの旧base Arc、新snapshotをpeakへ含める（marksは2026-12に廃止、Stage Cのcounts/cursorsは1本の表を兼用し、旧deltaは新構築前にdrop）。
row indexとposting offsetの範囲はcheckedで扱う。この境界監査は製品kernelの実装・測定完了を意味しない。
具体型は新similar_book_mih.rsのworker-local BookMihRuntimeとする。base/derivedの2Option案は、
derived-only不正状態を許すため撤回し、MihCacheState::{Empty,BaseOnly,Ready{base,derived}}へ統合した。
Ready生成口はprivate、base.arrayとderived.snapshot.baseのArc identityを確認する。
prepareは旧stateをmem::replaceで取り出し、旧derivedをdrop→同baseならBaseOnly保持／別baseなら旧baseもdrop→build。
delta構築成功後だけReadyとし、取消時は完成baseがあればBaseOnly、base未完成ならEmptyへ戻す。
MihHitはitem_id/revision/distance、visitorは用途Stopとerrorを返せ、query完走/Stop/Cancel/Visitor/Invariantを区別する。
この具体案は親・独立coreが着手前に承認した。Solが新moduleとlib宣言を専有編集し、R4の既存lib差分は保持する。
後続snapshot選択の入口はcached_snapshot_candidateとpreferred_baseのworker専用APIとする。
Ready候補はArc clone、BaseOnly候補は同Arc<BaseArray>＋empty delta＋zero mask(len.div_ceil(64)個のu64)＋base.applied_seq。
Readyだけ候補にする案は、private BaseOnlyしか残らない取消後に有効候補がなく、全base再構築で完成MIHを再利用できないため訂正した。
候補生成物は要求ローカルで、PDQ/postingsを複製せず、callerに別の巨大cacheを増やさない。
## common と候補集合

common は半径32内の **有効な異なる9冊**を同 TX で確認した場合だけ成立する。起点自身の冊数も含む。
起点と候補の全ページを対象にし、同署名の判定は TX 内で memo 化する。

候補発見は既存の意味を保ち、**non-common な起点ページからの近傍辺が3本以上**の本を選ぶ。
異なる起点ページが3枚という条件へ変えない。1起点×3候補、3起点×1候補の両方を残す。
各起点で hit row を重複排除し、本ごとの辺数は発見段階のみ3で飽和できる。
発見時には候補側 common で辺を落とさない。候補 common の確定後、従来の反復署名の多重度を扱う。
alignment では厳密な辺を再列挙できるようにし、発見用の飽和を流用しない。

## 密な alignment のメモリ境界

以下のclassifier単独実装は44f256253で小規模oracle・取消・独立レビューを確認した。本照会callerへの統合、最大規模の処理時間とpeak RAM、TX寿命、採用判断は未検証である。

旧 Fenwick の tie と A/B 向き、実 page index、距離、出力順を保つ。
例: X 対 XXX は A0-B2、X 対 XXXX は A0-B0。最短対角を任意に選ぶ実装へ変えない。

O(N) の対角 shortcut は、eligible な両列が同じ長さで、実 index が順序付き一意、各k番目同士が
半径32以内の完全な順序付き全単射に限る。長さ違い・欠落があれば通常経路へ戻す。
shortcut でも params・同一本・署名幅・実 index 重複の入力検査を省略せず、N=0、最低一致数、
coverage、Strong / Weak の分類は既存の計算を共有する。

密な通常経路は全 E 辺や全 parent を保持しない。A group ごとの Fenwick score / stable tail を
block 境界で checkpoint し、必要な block を replay して復元する。
global B 圧縮は実際に辺へ参加する B のみ。`(a,b,d)` 順、重複の最小距離、A group の全 query 後に
B 昇順 update、従来 tie を保つ。A/B を転置しない。
復元時の A は厳密に減るため、各 block の再生は高々1回とする。
目標メモリは `O(ceil(N/K)M + KM + N + M + output)`、辺は概ね2回走査＋checkpoint copy
（B集合発見は別）。呼出元で全 E の Vec を作ったままにしない。
最大1万×1万の同一署名は1億の真の辺になるため、正確性を維持したまま実測する。

### 独立レビューで補足したcheckpointの条件

checkpointはglobal圧縮Bの全Fenwick cellを、A groupの開始前に保存する。
cellはmatched・u64 distance_sum・stable tailを含み、tailはglobalの実(a,b)で識別する。
replay内の一時Vec offsetをblock外へ残さない。Kはpage_indexの数値幅でなく行group数で切る。
既存score比較はmatched最大→distance_sum最小だけで、tail IDを比較しない。完全同点を決める
update順とqueryのcell訪問順を維持する。同TXの(a,b,d)整列・同(a,b)最小距離への一意化を
決定的に再生成すればstable tailから前blockのnode/parentを復元できる。
小さいoracleにX対XXX/XXXX、辺無しB座標を挟む圧縮、距離優先、K境界を跨ぐparentを含める。
全E保持の除去はclassifierのcandidatesだけでなく、PreparedCorpus.near_pairsや各Aの全近傍memoにも適用する。

1万×1万、K約100ならcheckpoint約100万cellとblock約100万parentになる。
entryが24〜32bytesの場合の両者合計48〜64MBは設計上の概算であり、実layout・一時allocation・MIH/base・
候補行と全hitのページ帯を含むpeak RAMの実測値ではない。

同長の全同署名だけでは対角shortcutへ入り、一般dense経路の検証にならない。
pair-levelの追加反例はA=X×9999,Y、B=Y,X×9999、dist(X,Y)>32（quality等の適格条件を満たす）。
対角shortcutを使えず約1億辺がある一方、最大9999一致の解は(i,i+1), i=0..9998に一意である。
巨大な旧二乗oracleを実行せず、一般dense経路の厳密期待値・時間・memoryを検証できる。
### classifier入口の分離（単独実装・狭域検証済み、caller接続は後続）

独立coreはdupe/book.rsを再照合し、既存公開classify_pair/analyzeと旧Fenwickをoracleとして維持できると確認した。
新product用crate内入口は2冊の全page、同TXのcommon flags、a行単位の再列挙closureを受ける。
入力検証・除外後BookStats集計とBookPairのcoverage/relation/Undecidable確定を既存側と共有する。
distinctiveはquality適格かつnoncommonな各ページ数であり、同署名memoを使っても反復ページの多重度を畳まない。
再列挙closureはFnMut(a_index,visitor(b_index,distance))->Result相当、DB/MIH所有をproduct callerへ閉じる。
classifierは1a行だけsort/dedup最小距離を持ち、B集合発見・forward・checkpoint replayへ同じ入口を使う。
新経路からBookMatchSet.matched/BookCorpusBuilder.pages/PreparedCorpus.near_pairs/全candidates・predecessorの全E保持連鎖を外す。
旧全E経路は小規模oracleとして残せる。これはAPI境界の監査で、checkpointの実装・実測を完了したものではない。
具体preflightで、全Aを候補Cごとにkernel再照会するC*Nの負荷を避ける境界を追加した。
同TX/scope/品質条件の厳密noncommonな起点slotは、自身を含め最大8冊にしか近傍を持たない。
したがってdistinct(起点slot,他book)は全体で最大7N。discoveryは本別count3を飽和しても、
近傍を持つ起点slot集合への記録は最後まで続ける。同署名でも別slotを畳まない。
候補ごとの完全な昇順一意slot集合をalignmentのA group domainとし、集合外は真辺無しと証明済みとして省く。
candidate commonでdomain内の行が空になることは許容する。全Eを保持せず、samplingも行わない。
この上限と正確性は親・独立coreが確認した。密なdomain内の辺列挙時間は引き続き実測対象である。

当該sliceはdupe/book.rsのみとした。VerifiedBookPageはindex/quality/common/fixed [u8;32]を所有し、
PreparedBookSideは全page・distinctive slot列・stats・Paramsを一度準備して起点を全候補で共有する。
Paramsをsideに束縛し、pair両側の一致をO(1)で確認する。固定署名幅は型で保証し、旧公開APIの幅/入力検証は維持する。
新入口はdomain slotsとReenumeratedBookEdges::visit_a(a_slot,sink(b_slot,distance))を受ける。
side内slotと実page indexを区別し、source/domainのA/Bは旧book ID昇順へ正本化済みの入力を要求する。
逆順引数を黙ってswapしてdomainの意味を変えない。各A行だけ実B順sort/重複最小距離へ正規化する。
対角shortcutはB集合発見passより前に置く。検証済み同長distinctive列の各k対kが半径内なら一意の最大全対応を返せる。
先にB発見の全Eを走査すると1万同署名で1億辺を歩くためO(N)shortcutにならない。
source契約は全真辺の完全再列挙であり任意部分グラフではない。error/取消fixtureは非shortcut経路で検証する。
非shortcutはdomain A group数でblockを区切り、全Fenwick cellをcheckpoint、同group全query後のB順update、legacy tieを維持する。
取消/source error/incomplete Stop/invariantを分ける。共有finish_pairで全BookPair fieldを固定し、旧oracleと照合する。
この具体境界は親と独立coreが実装前に承認した。製品caller/疎な帯/discovery実装は後続。
実装後の独立レビューで3点を訂正した。global B発見は全辺のbをVecへ貯めてからdedupせず、
BTreeSetへ発見時unique化しO(M)だけ保持する。対角shortcutは完全A domainとの長さ・一致検査を
距離loopより前に置き、疎候補でC*Nの判定を復活させない。row visitor内でも周期取消を確認してStopし、
列挙後はCancelledをSourceStoppedより優先する。checkpointのstable tail・同A一括更新・旧tieの設計は維持する。
製品callerは従来BOOK_ORIGIN=1/BOOK_CANDIDATE=2なので、origin=Aと旧ID昇順を同時に満たせる。
alignment sourceはMIHを全蔵書へ繰り返し照会する必要がない。同TXで準備した候補のdistinctive全pageと、
domainの起点1pageを直接256bit比較すれば完全な真辺を列挙できると親・独立coreが確認した。
global common/discoveryはMIHで行い、alignmentだけこの直接列挙を使う具体案を次engine preflightへ渡す。
比較量は各passでΣ(domain数×候補distinctive数)。候補common/quality/radiusと実indexの穴を保持し、
直接loop内で取消とvisitor Stopを処理する。全Eのcacheを追加しない。global commonの冊数は実containerで数え、
固定book IDはpair方向だけに使う。構造的正確性の承認であり、実時間の採用判断は後続計測とする。
### 多候補の結果容量とページ帯consumer

A着手前の独立UI監査で、全Eを除去しても旧BookRelationHit.pagesの候補数C×起点全長Nが残ることを確認した。
独立した各起点署名に7別本×3同署名ページを対応させると、起点込み8冊なのでcommonでなく、候補発見の3辺を満たす。
N署名で7N候補が成立する。各pairはmatched1/Unrelatedでもqueryは全Ok結果を保持し、UIは部分的な重なりとして表示する。
候補truncateでは解決しない。以下の容量境界はAで型/consumerを実装・小oracleで確認し、実engineと大規模計測はB/C以降で確認する。

- effective ordinal順のorigin page keyとExcluded/Unmatched基底をimmutable Arcで1つ共有する。
- hitはorigin slot順の一致overrideだけを保持し、Strong/Weak、対応page/target/item key/mtime/sizeを含める。
- strip.len()は常に起点全長。target解決失敗でもStrong/Weakの一致overrideは残す。
- 結果容量をO(N+C+Σalignment)にする。build_page_stripで基底を候補ごとに作らない。

移行前のsummarize_page_stripは全hitで起点全長相当をfoldし、book行には可視判定/virtualizationがなかった。
strip領域確保後にclip判定して画面外の集計/paintを省略し、全候補・scroll領域・divider・見える操作を維持する。
同じ描画passで列幅ごとの基底集計を共有し、overrideから列の色rank最大と最初のtargetを合成する案を検証する。
色rankはStrong>Weak>Unmatched>Excluded。click代表は最強のmatchでなく、その列で最初にtargetを持つorigin slot。
列境界のstart=floor(cN/W), end=max(floor((c+1)N/W),start+1)を共有し、単純floor(slot*W/N)へ変えない。
N=5,W=3,slot1で所属が変わる反例がある。[移動]はorigin順の最初のtarget、▼は起点全長に対する位置を維持する。

小oracleはN=8、各署名7冊×3ページの56候補、各strip長8/alignment1、base8+override56。
旧dense表現との全field等価、長短の帯、列境界、Weakが先/Strongが後、targetなし一致、Excluded、移動/▼を確認する。
画面外にも全候補分の領域を保ち、集計回数が可視stripだけになる回帰を加える。
旧snapshot fixtureでは同一起点の先頭4ページが候補によりExcluded/Unmatchedと矛盾していたため、一貫したfixtureへ直し
意図したPNG差分として独立UIレビューを受ける。

これは容量/consumerの設計監査であり、分類器全体のpeak・最終UI性能を達成した証明ではない。
O(C)のlabel/行処理も残るので、多hitの実UI計測と合わせて採用判断する。
### 疎な帯の具体型案（独立UI source監査済み）

BookRelationsだけがArc<BookOrigin>を保持し、BookOrigin.pagesはkeyとBaseline::{Excluded,Unmatched}の全長Box sliceを持つ。
hitはorigin_slot順のBox<[BookPageMatch]>をoverridesとして保持する。構築境界でslot順・一意・範囲内を保証する。
一致descriptorはStrong/Weak、対応page/key/mtime/sizeを持ち、実targetだけは解決失敗を表すOptionを維持する。
各hitに同じArcを重ねず、短命BookStripView{origin,hit}で全長len/is_empty、getの借用projection、overrides、first_targetを提供する。
空のheavy BookPageMatchを全Nに作らず、仮想Index参照も要求しない。現在の添字consumerはgetへ移行する。
基底列集計はdraw_book_relationsの1pass×列数で共有し、最初の可視stripで生成する。永続App cacheを増やさない。
全長表示/区画/▼/hoverはview.len()で換算し、first_targetはorigin順を維持する。
UI snapshotの先頭4ページの基底矛盾を共通originへ直す。dense oracleはtest内だけに残し、strip列・移動fixtureと比較する。
workspaceのcrates/tools/testsにこの公開型の外部consumerは見つからず、field互換のための重複全長Vecは不要と判断した。
Solの着手前照合を経てA sliceとしてこの型・consumer移行を先行することを親が承認した。
編集はsimilar_index.rsの結果型/旧builder/fixture、ui_metadata_panel.rsのconsumer/fixture、該当snapshotに限定する。
旧query_book_readyも最終の疎型を生成するため、後続engineにdense表現を一時導入しない。
R2 stagedとR4既存差分を着手前checkpointで保持し、sourceとPNGの独立UIレビュー後に保存可能な差分境界を確認する。
順序はA:疎result/consumer、B:独立sameTX engine、C:readiness/通知/需要/真のcloseを含む最終adapter。
Cまで旧callerを新engineへ暫定接続せず、新workerの取消・終了を含めて呼出先を置換する。
Aは3fd01996fでsource/追加境界回帰/PNGの独立承認後に保存済み。既存R2/R4内容は保持し、R2 cached patchはblob IDだけ変わった新基準へ証跡付きで更新した。
旧builder内の候補ごとのorigin map再構築はBで共有化する。実engine7N oracleと大規模UI/engine性能はA単独の成功へ含めない。
## 同TX engineの具体preflight（A実装と並行して独立監査）

B sliceの案はSimilarBookQueryEngineがreadonly readerとBookMihRuntimeをworker localに所有するもの。
query入力はcontainer key・immutable roots・shared snapshot候補・取消。1つのwith_snapshot内で配列追随、
MIH prepare、同BookPageOrderResolverによるorigin/candidate/近傍identity確定、common/discovery/分類/疎結果生成を完結する。

処理順は親の再監査で訂正した。metadata→store差なら旧MIH clear→origin effective pages→NotBook/Featurelessの軽い判定を先に行い、
有効なoriginがある場合だけsnapshot追随/MIH prepareへ進める。先にprepareすると未登録/特徴なし本でも巨大private base fallbackを行い、
単一workerの後続を塞ぐため、旧queryのscan前終端を維持する。これは独立coreも承認した。
同TX内なので世代/順序整合は変わらない。早期終端もmetadataをCへ返し、実store変更を観測できる。同storeの完成MIHは保持する。
Rがnested Resultを保持し、closure外形はOk(body_result)を返せば、EngineErrorをSQLiteエラーに偽装せず既存reader APIへ接続できる。
外側BookReadErrorと内側EngineErrorは明示flattenする。metadataはbody結果と別に保持し、body失敗時もCが実storeを観測できるようにする。
readerはread-onlyなのでbody errorに対する外形commitは書込を公開せず、取消hook除去とtransaction解放を既存guardが所有する。

同TX signature memoはCommonまたはRare{実container,辺count1..3の最大8冊}とする。全近傍rowや全Eは保持しない。
MIH hitは固定小chunkだけをSQLへ解決し、identity/revision/距離/quality/Complete/hash/effective ordinal/scopeを確定後に冊数を数える。
9冊目確定時だけCommonでStopできる。MIH Exhausted後の最後のpartial chunkも必ずflushし、そこで9冊目に到達する場合もCommon。
Rareは全flush込みのExhaustedだけで確定する。error/取消/incomplete Stopで未完成memoを保存しない。
同署名の各origin slotには完成Rareを再適用し、count3後も完全domainの登録を続ける。
保持期間はorigin_memoを要求全体で共有し、candidate-only memoを1冊のPreparedSide/分類終了時に破棄する。
候補署名は先にorigin memoを参照し、未登録だけlocalへ保存する。総保持はO(U_origin + max U_candidate)、各Rare最大8冊。
候補間で再登場するcandidate-only署名の再計算は許容し、同TX・完成memoだけを使う正確性は保つ。時間への影響は実測対象。
この境界はB実装担当の現案にあり、新独立Solが2026-09-08に確認した。全候補の署名memoを要求終端まで累積しない。
以上のcandidate-only memoの保持期間・上界は当時の記録であり、2026-12のStage Aで置き換えた。
現在はorigin memoを先に参照し、そこにない候補署名のcommon判定だけを照会全体で1つの
`HashMap<[u8; 32], bool>`に保持する。候補ごとの分類終了では破棄せず、照会終了時に破棄する。
候補専用boolメモの件数は保持された候補の総ページ数以下で、候補ページ予算により抑えられる。
総保持の上界はO(U_origin + 保持された候補の総ページ数)であり、Rareの箱を全候補分保持する形ではない。
同レビューで別の保持経路を検出した。旧ZIP順のeffective_zip_ordersが触れた全冊分累積するため、Bで完成mapのordinal総数に上限を設ける。
具体予算は131,072 ordinalsかつ64 entries、FIFO退役とする。None/emptyもweight=max(1,len)で数え、長いcontainer keyの本数も制限する。
単独上限超のmapは使用中だけ保持し、cache上限と最大1冊の一時領域を区別する。1万頁×8冊のRareは予算内に収まる。
resolverは同TXの全署名で1個を共有する。signatureごと再生成する初稿は独立Solの指摘で訂正し、予算内の完成mapを再利用する。
raw identity/eligibility/quality/loose/scopeを先に検査し、必要な行だけeffective ordinalへ通す。9冊目確認後はchunk残りの順序補正を行わない。
同TX内の再計算なので候補数・正確性は不変。signatureごと全cache破棄する案は巨大ZIPの反復sortを招くため採らない。
cache予算の性能は後続測定で確認する。通常の1万ページ本が毎row再sortになる値は避け、単独上限超時の条件も記録する。

scope外・loose・適格ordinal無し等の仕様上除外と、同TX追随済みhitのrevision/署名不一致・不意のID消失を分ける。
後者はskipしてRareを返すと正確性が失われるためInvariant終端とする。shared候補のstore/seq不一致から同TX fallbackへ進む正常経路とは別である。
current resolverのitemごとSQL prepareは支配性を測定し、必要なら既存private SELECTのprepared statement共有を小さく行う。
巨大全row identity cacheや巨大IN句を追加しない。実runtime/callerへの接続はCで行い、B単独成功を製品採用完了と記録しない。
独立engine入口でもoriginのimmutable roots所属を検査し、対象外はOutcome::NotIndexedとする。
managerのhard取消だけに依存して、対象外originのFeatureless/Readyを計算しない。
MihHitのsignature:[u8;32]射影はB先行d9673f57fで追加済み。同距離の別署名を区別するengine側の照合は本体で接続する。
1hit/固定小chunkだけの値射影でDB rowとのexact署名一致を検査し、全PDQ配列や別の巨大lookup mapを複製しない。
kernel射影の回帰とMIH10件、raw resolver/reader6件はB先行で成功し、新独立Solが承認した。このAPI穴と修正案の着手前合意は親・旧独立coreによる。
追加のsource監査で、filtered resolve_pages_by_item_idのNoneを直ちにID消失Invariantにする前提を訂正した。
stage_item→complete_containerは旧hashを保存でき、item_changeはhash/stateを持たない。そのためcurrent base取得後に
旧hashページをstage/completeしseq追随すると、旧hash Live deltaがMIHに入りfiltered resolverは正常にNoneを返す。
これは通常の公開DB APIで構成できる反例であり、hash非適格と不意のID消失を区別するB専用APIが必要と独立coreが確認した。

B先行d9673f57fの専用hit resolverは同TXでitem IDのraw row＋LEFT JOIN container stateを読み、Missing / Present{row,eligibility}を返す。
eligibilityはEligible/HashMismatch/ContainerNotComplete等を区別し、raw rowを保持してrevision/署名検証を行えるようにする。
Eligibleだけを既存effective ZIP orderへ通し、current hash/index Noneがprivate採番で有効になる挙動も維持する。
既存load_search_item_by_id/public filtered wrapperは変更しない。小chunk内prepared statement共有で1ID1行を読み、巨大IN/全corpus cacheを追加しない。
Bの編集範囲にsimilar_db.rsの専用API/回帰を含め、実APIによる旧hash deltaと真のMissingの区別を検証する。
## 正確性 oracle と採用前の確認

旧256 hit打切り照会や、候補列を `zip` するだけの比較は oracle にしない。
独立した brute-force の同 TX common / 全候補 key 集合と突き合わせ、relation / matched / distinctive /
coverage / alignment / strip を起点・候補 key で対応付ける。

実本の pair certificate は A/B の全ページ（quality0と実 index も含む）と、true common を示す
各9冊の実 witness を含める。false common は corpus の部分集合で増えない。witness を再帰的に展開しない。
通常・短い実本で旧分類器と全 field を照合し、密な例は小さい入力で exhaustive oracle を使う。
最大1万ページの certificate を旧二乗計算へそのまま流さず、構造化した期待値・証明と性能計測を使う。

必須の回帰・計測:

- 非推移性32/32/64、2冊300ページ、quality0置換、削除・delta・境界32/33、全候補 key と全分類 field。
- 同 TX 中の更新・第三本追加、OFF後prune待ち、配列遅延・履歴欠落・store違い、ページ順修復。
- A/B交互poll・同一本2client・park中完了・別client drop・連続refresh・取消/失敗後の自動次dispatch。
- cold / warm p50・p95、総CPU、**peak RAM**、base/delta/65535件compactionと他owner保持分。
- 実400ページ、短い本、最大1万、no-hit、多hit、near-white、反復署名。既存400ページ/7候補の
  元ケースが特定できれば同条件も測る。1.69秒は目標であり、未測定の合格値にしない。
- 最終 `scripts/test-full.ps1` と関連検査後に portable を作成し、利用者に従来と同条件で音声途切れを確認してもらう。

試作v2は単署名 kernel の厳密集合と限定計測まで成功している。本照会全体、世代整合、公平性、peak RAM、
最大密度の alignment、音声を含む採用条件の成功とは扱わない。
試作と検証用入力の証跡は `target/review-fixes-bench-20260908/`、現合意の根拠・訂正履歴は元の修正記録を参照する。

### 採用測定の実行境界（独立core監査済み、測定は後続）

prototypeの再計測を実製品engineの計測に代用しない。明示した測定用DB/baseだけを読むopt-in harnessで、
通常App/launcher/APPDATA/profile初期化を通さず実engineを呼ぶ。cfg(test)=false、release opt-level3/ThinLTO/codegen16、
portable相当featureで測る案を採る。dev-runtimeのopt2/LTO off/64やignored unit testの値は補助値として区別する。
元の検証用backupを保持し、writer操作やdelta/compaction用データはさらに独立した測定用storeへ作る。
cargo/build/測定を直列にし、source/lock/binary/input/roots/case識別のhashと環境を固定してraw結果を保存する。
実callerと同じ低いworker thread priorityでengineを測定し、priorityも記録する。通常優先度の補助値を採用値へ混ぜない。

最小case群は実400ページ・短本・no-hit、品質ありnear-white/反復、多hit7N、1万対角shortcut、1万一般dense。
多hitは小N=8/56候補の全field oracleと性能用Nを区別する。世代更新は代表400条件へ現delta、delta65535、
compaction/newBase＋別ownerの旧Arc保持を横断させる。実型のallocation/保持を含め、component容量の足算だけでpeakを代用しない。

coldは新process/新engine cacheであり、OS disk cacheを冷やした意味ではない。warmも完成MIHを再利用して実queryを回し、
完成BookQuery cacheのhitを測らない。標本数・quantile方式・全raw値を保存してp50/p95/max・wall・総CPU(user+kernel)を記録する。
通常caseは各20標本を目安とし、巨大case等で標本を減らすときはnと限界を明記し、安定したp95を確認したと主張しない。
process working-set peakとprivate commit peakを別々に保存する。warmの生涯high-waterにはwarmupが含まれると記録し、
前後high-waterの差をwarm peak RAMと呼ばない。phase内sampled peakは補助値とする。

旧400ページ/7候補の元keyは記録上未特定。別の400本を同一条件や1.69秒の再現と称さず、特定できなければ比較不能と記録する。
engine単独計測後もCの実caller公平性/通知と最終portableの音声実機確認は別の未完了条件である。

### 計測 harness の事前合意（2026-09-08、独立 Sol）

実装は dev-tools 専用 facade/bin と既存 engine/base の小さな観測 API に限定する。製品照会の C 接続は既存 checkpoint を保持する。
全入力を canonical regular file として重複除去し、書込・置換を拒む共有 guard をすべて取得してから初回 SHA/長さと WAL/SHM 不在を確認する。
既存 writer が handle を保持する場合の guard 取得失敗、および guard 中の書換・置換拒否は一時 fixture で検証する。
終了時は engine/SQLite worker を drop+join し sampler を止めた後、guard 保持中に最終 SHA/長さと sidecar を再確認する。
JSONL 出力は入力・sidecar と同じファイルを開かないことを open 前に確認し、明示された新規出力を CreateNew で作る。
入力を誤って truncate する shell redirection を計測開始手順に使わない。元 backup を変更するケース生成も禁止する。
元backupのheaderをSQLiteを開かず読んだ結果、write/read version=2/2（WAL）、既存WAL=0B・SHM=32768Bだった。
readonly SQLite自身もWAL/SHMを作り得るため、元backup/sidecarは保持し、別の一貫したコピーだけをDELETE-modeへ整えて測定する。
guard-tests3は2成功/1失敗。sidecar不在のheader2/2 fixtureでも製品readerのreadonly query後にWALが再生成された（952行、同名logを保持）。
この反例に基づきguard後のraw header確認で1/1だけを受け付け、WAL2/2はengine open前に拒否する方針へ修正する。
main単純copyを一般に一貫性保証としない。main/WALを同時guardして空WALを確認するか、online backup等の整合した準備を記録する。

engine.query 区間の名称は query-core とし、DB open/base read/hash/worker・sampler handshake/digest/JSON 出力を含めない。
setup、warmup、overall は別に記録し、query-core の cold を lazy open 込みの製品 cold と同一視しない。
同じ canonical base を active/retained に指定した場合は一度だけ読み同一 Arc を共有する。retained は検索候補に追加しない。
byte/count/time は u64、sampling interval 0 は拒否。実際の dev-tools/portable feature と worker priority を記録する。
一時 fixture と独立 review が通った後、短本・代表400ページ各1標本で出力・priority・digest・入力不変・base再利用・観測負荷を確認する。
その結果を見て各3標本、通常20標本と残りの条件へ進む。少数 pilot は性能採用の最終判定ではない。

### 取消・UI 計測の最小境界（2026-09-08合意、取消は2026-09-09検証済み・UI未実行）

現7file harnessへ追加の取消/UI機構を混ぜない。経過時間だけでcancelする大入力はphase途中の証拠にならないため、
既存の取消load位置にinstance-local cfg(test) checkpoint/barrierを置く案を採る。MIH、body SQL、direct loop各1件で
実進行→別threadから同じtoken取消→inner Cancelled→同engine次query成功を観測し、probeは新しい取消分岐を作らない。
SQL raw-row loopで代用する場合はSQLite VM内interruptの証拠と称さない。実C runtimeまでの一体検証は代表1phaseだけで、
取消されたAの結果非公開とUI pollなしのB進行を追加する。全interleavingやbusy待機中の即時取消を保証する検証ではない。
2026-09-09に3engine phaseと実C代表の計4件を実装・検証し独立Sol承認。helperの無期限joinを期限付き結果受信へ直したfixed2を正本とする。詳細証跡はレビュー修正記録の取消composition節を参照。

大量候補UIは実draw_similar_panel/ScrollAreaを通すheadless release補助計測を別区切りで行う。
N=400/C=56と2800、N=10000/C=1を分け、top/middle/endのwall/thread CPU、row/visible strip/origin projectionを観測する。
現A実装でclip後に省略するのは帯のfold/paint/hoverであり、名称・要約・button・layoutの全候補走査は残る。
合成結果の準備はtimer外。絶対msをunit assertせずraw値を保存し、GPU/compositor/hover thumbnail/製品全体frame latencyの証拠とは区別する。

### 実本oracleの独立境界（2026-09-08、独立Sol確認、実装前）

計測CLIを変えず、測定後に別dev-tools verifierを同じguarded inputへ実行する案とする。
実engineを同じorigin/roots/baseで再実行して測定digestと一致させ、そのowned結果をfull certificate DTOへ射影する。
追加入口はdev-onlyなmetadata/origin全page/全hit key/BookPair全field/全overrideのDTOとguarded DB path程度に限定する。
DB bytesがguard下で不変なので、後続oracleの別readonly transactionも同一snapshot相当であり、製品query TXへcertificate hookを足さない。

oracleはMIH/stream classifier/製品strip builderを呼ばず、raw Complete/current-hash/scope内pageの直接SQLite走査とplain Hammingで検証する。
commonは異なる実9冊のpage witness（book/item ID/effective index/quality/signature/distance）、rareは全走査後の8冊以下を記録する。
originのrare辺数から独立した全候補key集合を作り、A/B全頁（quality0と実index/target metadata含む）とwitness unionをcertificateに保存する。
通常規模はlegacy public classify_pairでA/Bだけを分類し全BookPair fieldを照合する。analyzeで無関係なwitness間pairまで分類しない。
stripは簡単な独立mapでbaseline/override全fieldを照合する。witnessを再帰展開せず、subsetがfalse commonを増やさない性質を使う。
証明書全体の頁数/密度にも予算を設け、1万denseを旧二乗oracleへ流さず、生成規則/構造化alignment期待値で別検証する。

no-hit pilotのdigestは空候補集合の再現性であり、pair/stripの証明ではない。実hit通常本と3頁以上の実hit短本を別途1件ずつ選ぶ。
raw全corpusを巨大な所有Vecへ複製する必要性は認めず、走査/署名ごとの小さなwitness・count・候補保持を設計してから実装する。
具体ファイル境界、旧ZIP effective order/適格性の独立導出、資源予算は実装担当がAPIと照合して提示し、矛盾は親へ戻す。

具体preflightは5file（Cargo/lib・bench DTO/getter・新verifier lib/bin）で独立Sol承認、新規P1/P2なし。測定CLI/engine/lockは変えない。
common witnessのbook IDはcontainer_key単位で全signature共通、A/B=1/2を別のwitness本へ数え直さず、実row/距離/適格性とdistinct9冊を保存する。
raw certificateはquality0/indexNone/旧hashを理由付きで残す一方、legacy入力はcurrent-hashかつeffective index Someに限定しquality0は含める。
候補はactual hitからseedせずoriginの独立全scanで導出し、同署名の各origin pageの辺数も加算する。
初期予算は全case累積checkedで比較5B・候補64・certificate頁10k・stale1container100k・JSON64MiB。
legacyのeligible quality>=1 pages choose2は2Mまでとし、witness item/book dedup後かつ旧classifier呼出前に拒否する。
初稿50M案は旧HashSet<(usize,usize)>とNearPair Vecの同時保持が大きすぎるため親が却下した。
capはcandidate/page/DTO clone前とLimitedWriterのstreaming途中で効かせ、無制限JSONを生成した後のlen検査にしない。
全error/panicはengine/RO connection終了後のguard下final hashへ収束し、verifier workerも実測BelowNormalで実行する。
target canonicalize-or-raw fallbackは同じread-only規約を独立導出するが、外部filesystemまでDB guardで固定したとは主張せず、不一致は検証失敗とする。
この条件で実装着手を承認した。狭いfixtureと固定差分レビュー後にselected400の実certificateへ進み、測定とは別の証跡に保存する。

実装後の独立Solレビューでscope外stale ZIPをcap/sort前に除くP2を修正し、fixed2を承認した（追加E2Eを含む7件成功）。
2026-09-09、5頁/1候補と400頁/1候補の実本certificateで全候補・全pair・全strip・target導出が独立oracleと一致した。
同じguarded DB/baseの前後hash一致、実優先度=-1、既定予算内。正本はtarget/r1-book-query-real-certificates-20260909/manifest.json。
詳細値とビルド/入力/出力SHAはduplicate-detection-review-fixes-20260907.mdの「実本certificate完了」を参照する。
実本2件の正しさを確認した段階であり、20標本の性能採用・大規模特殊条件・途中取消・大量UI・最終gate/portableを完了したとは扱わない。

### 大規模fixtureと世代比較の具体境界（2026-09-09、独立Sol確認、未実行）

新たな製品dev-tools入口は増やさず、cfg(test) ignoredの生成・構造化期待値検証から実DB/base APIでfresh storeを作る。
生成後のDELETE形式・quick_check・hash固定を確認し、性能は既存の凍結release CLIで別実行する。生成テストの時間を採用性能値へ混ぜない。
既存immutable入力への書込は禁止し、guard下コピー先だけを変更する。出力は新規専用directoryとCreateNew、失敗したpartialも保持する。

- 7N: 256bitのaffine Boolean語f(x)=parity(a & x) xor b（a=0..255、b=0/1）512種から400種を選ぶ。
  異なる語のHamming距離は128または256でradius32から分離する。originの各署名1頁に対し固有7冊×各3頁を対応させる。
  同じ署名の実本数はorigin込み8冊なのでRare。全2800候補key・全BookPair field・stable alignment・override1/候補を構造期待として照合する。
- 1万対角: 2冊A=B=X×10000。一般dense: A=X×9999,Y、B=Y,X×9999、dist(X,Y)>32、品質適格、実2冊。
  後者は対角shortcutに入らず、矩形の規模は1億組。再列挙passもあるため総比較回数が1億ちょうどとは主張しない。
  一意の最適対応9999組(i,i+1)、relation/coverage/distinctive/strip全fieldを照合する。巨大な旧二乗oracleは呼ばない。
- near-white: 64×64 RGBAの白背景と中央1pixel黒を実proxy/PDQへ通し、生成したquality>0と反復署名同一を確認する。
  手動quality付与や特定PDQ値の仮定はしない。400反復頁×総8冊（7候補/全400対角）と別storeの総9冊（Common/候補0）を分ける。
- 世代比較: 実400条件のfresh copyで現snapshotを一度base化し、base.seq=9852を基準とする。
  異なるitemへの変更を加えて65535件と65536件の2条件を作り、API1回=seq1と仮定せずbase_seq/read_seq/seq差/delta.lenを検査する。
  463万件規模のbaseではthreshold=65536、should_compactはfalse→true。そのsnapshotからnewBaseを作りbase_seq=read_seq/delta0も確認する。
  元base.seq0→read_seq9852の現実条件は既存測定として別に保持する。新しい基準baseの測定を元条件と同一視しない。
  compaction後は既存CLIのretained-baseで旧実Arcを保持しquery peakを測る。compaction作成処理そのものの時間・peakを測ったとは扱わない。

ケース生成の具体ファイル境界とデータ保護は実装担当が既存APIに照合してから着手する。追加狭域と凍結差分の独立レビューを行う。
既存の成功済み小規模oracleは再実行せず、追加の構造期待を確認する。通常20標本の生値と巨大条件の標本数・限界を明記する。

具体preflightは既存4fileのcfg(test)だけで着手承認: ui_metadata_panel.rs（実draw/ScrollAreaと軽いthread-local観測）、
similar_book_engine.rs（7N/1万2shapeのactual DB/base/queryと構造期待）、similar_index.rs（実proxy/PDQのnear-white8冊/9冊）、
similar_search_array.rs（基準base化と65535/65536件・old base保持/new base publish）。lib/Cargo/DB製品helperを追加しない。
世代用のguard copy scriptも同じ固定差分でレビューする。sourceは既知prepared入力へ固定、copy script/testのfresh root作成所有を一本化する。
target配下というだけでportable-dev等既存dirを受け入れず、そのrunで新規作成し期待hash/store/seqを検査したcopyだけを変更する。祖先reparse/aliasも拒否する。
世代差分は実base由来の品質適格な分散署名を持つ新規loose itemを使う。MIHはquality>0を収録するため全件quality0で埋めた負荷試験にしない。
upsert_loose_itemはcontainer_key=Noneを前提とする。API呼出回数からdelta.lenやseq差を推定せず実値を確認する。
通常n20は完了。残るUI/fixtureは共通release test buildへまとめ、生成・engine測定・UI測定を直列にする。製品UI修正は測定結果と設計判断の後に限る。
UIはwarmup後の値に加え初回drawも補助値として保存し、短時間CPUの0をOS計時粒度と区別する。
UI予備コードはContext::defaultだけで日本語の製品フォントを適用していなかったため、親がrelease測定前に訂正を指示した。
sizingと各fresh Contextへui_fonts::configure_fontsをtimer外で適用する。この入口はUiFontSettings::defaultを使い、OS fontを読むが通常設定DBを初期化しない。
初回fresh Contextのdrawにはatlas/layout準備が含まれるため、アプリ全体の初回パネル表示時間と同一視しない。

fixed2（target/r1-scale-ui-fixtures-fixed2-20260909/manifest.json、SHA256 b4f7a3047d93f7a6c4c5cfa72555d95230aaac4f508c95ba044096b3d787a12f）は、
親が23 artifacts・4 source・R2 staged patchの一致を確認した。独立Solは構造を承認し、実行前の検証不足P2を2点指摘した。
1. 65535件時点はassert後に同じDBへ追加されるだけで、凍結CLIに渡す独立入力が残らない。
   全DB handleを閉じてDELETE/no-sidecarを確認し、その時点のDBとseq9852 baseをCreateNewで保存・hash固定してから元copyを65536件へ進める。
2. 全生成fixtureの最終DB/base/retained-baseにlen/SHA256がなく、生成後から測定前までの改変を照合できない。
   close/quick_check/sidecar確認後にmanifestへ記録し、wrapperが測定CLI起動前に照合して不一致を拒否する。採用済みCLIを変更しない。
これらは製品コードの不具合ではなく測定入力の保存・検証の不備である。進行中の共通release compileは中断せず証跡を残す。
修正後は保存/照合の増分だけを狭域確認・独立レビューし、成功済み通常n20や混在92件を繰り返さない。
UI sourceが不変ならbuild1の固定exeでrelease補助測定を一度行い、build2やfixture生成と同時に測定しない。
共通release test build1が25分超のため、追加のrelease test build2は行わない方針へ変更した（親/実装担当で合意）。
UI source不変のbuild1をUI補助値に使い、P2修正後のfixture生成・構造期待照合はdebug test、採用性能は凍結release CLIだけで取得する。
P2は入力保存/manifestのcfg(test)変更であり、製品engineの分岐を変えない。生成時間を性能値に含めず、検証区分をmanifestで明示する。
一般denseのdebug検証が長期化または失敗した場合だけ根拠を戻し、追加の試しビルドやrelease再ビルドを自動で始めない。
