# 非同期・並列アーキテクチャ

閲覧画面へのドロップ (§1.1294) は専用 worker で開ける種類・存在を事前調査し、最新の受信口 1 件だけを保持する。待機中も毎フレーム共通の受付判定で破棄し、成功後だけ既存 Activation の準備へ渡す。

## パート別音量の圧縮音声キャッシュ (§1.1406 段階 1b-1)

段階 1c-2 後半では App の `StemControl` が照会の受け取り口を持つ。鍵の採取と台帳の照会は既存の `StemStore` に依頼し、プレイヤーの世代と照会番号で採否を決める。分離 worker は初回依頼まで起動せず、保留する仕事を一つに限定する。モデルを最後に使ってから 60 秒で降ろし、ローカル AI の借用は仕事を実行する間に持つ。完了結果の採用と保存依頼は別の処理で、GPU 呼び出しの終了を UI が join しない (実装のコンパイル・試験は未確認)。

照会のモデル確認、鍵、データの各段は答えが得られる限り同じ poll で進める。Stem の追加モデル検査はファイルの大きさを確認し、完了時に ROOT を起こす。GPU の表示用確認も既存の表示 probe の完了で再描画を頼む。照会待ちと Stem の仕事は、再生意図が停止になっている間もトレイの media update の対象に含める。

`StemStore` (`src/stem/store.rs`) は初回の要求で 1 本の `stem-store` worker を起動し、
`stem_cache.db` の接続と `stem_cache/` の操作をその worker だけが所有する。元ファイルの
鍵の取得、照会、保存、一覧、合計、選択削除、全削除を FIFO で実行する。元ファイルの有無は
調べない (つながらない NAS を待つ間、次の曲の照会が止まるため)。依頼ごとの receiver に答えを送り、渡された wake 関数を呼ぶ。
通常の呼出しは送信のみで、UI から同期 I/O を呼ばない。所有者の最終破棄時は
`CollectionAutoAspectCache` と同様に sender を閉じ、受理済みの要求を drain してから join する。
読み書き・台帳の障害はログを出し、結果を利用できないものとして答える。ログに元パスや曲名は含めない。

照会で得た `Arc<StemData>` は圧縮パケット全体をメモリに持つため、削除要求の後も利用できる。
`StemMixer` は呼出側スレッドで展開と混合を実行し、DB やファイルへアクセスしない。
再生への接続と準備の持ち主は後続段階で実装する。

## HTTPS の証明書確認 (§1.1368)

追加モデル・TensorRT・更新確認・クリップボード画像取得は `https_client` の共有 TLS 設定を使う。
設定の初期化と Windows による証明書の確認は既存の取得 worker の中で行い、UI では待たない。
失効の確認先に届かないときは、最長で約 10 秒余分に待つことがある。
更新確認だけはこの待ちを見込み、全体の期限を 10 秒から 25 秒へ広げる (接続待ちは 10 秒のまま)。
証明書の失敗では自動再試行せず、共通の案内文を返す (K1・K4)。更新確認の失敗の表示方針は維持する。
時間切れ・転送・プロキシ・名前解決・Range 再開・取り消しは各呼び出し側が引き続き所有する。
既存 worker 内の証明書ポリシーだけを共通化するため、新しい非同期状態やモーダル操作は追加しない。

## 空き時間の用意 (§1.1268 段 B〜D)

App 全体に `IdlePrepareOwner` を一つ持ち、索引管理が Ready になってから専用 worker を開始する。停止理由と札による受付の同一 mutex、確定一覧の通知、worker 終端の借用返却を使い、UI の待機と終了時の join は行わない。[設計 §4.11](favorites-idle-prepare-1268-plan.md#411-段-b3-の実装記録-2026-12-29)。

D1 では見直しの通知を対象種類・設定変更種類の集合と独立した印の和で持つ。作成とモデルの準備の許可ごとに取り消しの印を発行し、札・終了・設定変更・App の止める理由などを受けたら同じ mutex で立てる。照合中は実行中とし、取り消されたら候補を消費せずに次へつなぐ。GPU 使用率の確認は共用し、空きメモリで待つ種類は同じ判定で除外する。[設計 §4.14](favorites-idle-prepare-1268-plan.md)。

画面は所有者の種類ごとの最新値を参照する。場所の worker は Ready の記録後に Full を通知する。枚数見積もり・サムネイル削除案内は読み取り専用の一覧を専用 worker で読み、選択変更で古い答えを捨てる。AI タグ・AI 説明文の削除案内は既存の計数 worker で確定キーを調べ、確認画面に結果を渡す。モデルの照合・推論・解放は空き時間の worker で行う。AI 説明文の子プロセスは許可単位で取り消しと操作時刻を確認し、取り消した候補を残して子プロセスの終了後に静まったことを知らせる。通常のタグ・説明文表示は書き込み世代の変化を次の描画で取り込み、裏の保存だけによる説明文の読み直しでは完了時も再描画を要求しない。説明文の対象はお気に入りの設定から作る。モデル取得は通信・検証を終え、公開する直前に札を取って静まるのを待つ。削除は受け付け時に札を取り、同じ所有者にモデルの変更を知らせる。

## パラパラ再生から本への書き出し (§1.1200 段階 3b)

本の候補・現在の受付拒否・Append の予約をループアニメーションと共有する。
一時領域と生成ファイルの所有・同一性を確認する片付け・既存本への追加も共有し、構成保存はループアニメーション側だけに残す。
同じ worker がエンコードから本の最終名への配置まで行い、改名後のキャンセルは成功とする。
製本側で書き出し結果・通知を反映して最終パスとサイズを画面へ返し、続けて通常 Append の経路で編集情報・枚数・一覧の保留を反映する。
共有の追加結果には書き出し専用の送信口を持たせない。通常終了は取消要求と worker 終了までとし、確定済みページは次の起動時に読み直す。
画面が先に閉じても worker の送信口は残り、App 共通 service で製本の所有を終える。受信口の drop は既存の cancel を要求する。
通常フォルダ出力は製本へ登録しない。書き出し画面だけの本名は設定に保存せず、出荷済み ExportOptions の保存形式を維持する。
詳細は [段階3bの実装メモ](book-video-pages-1200-plan.md#16-段階-3b-の実装メモ)。

## ループアニメーションから本への書き出し (§1.1200 段階 3a)

書き出し開始時に既存 Append の受付・Undo 打ち切りを行い、`book_op_pending` へ登録する。
フォルダへの通常書き出しはこの所有者へ登録しない。本一覧は既存の本棚 snapshot と非同期の読み直しを使う。
エンコード・本への配置・構成保存は同じ worker で進める。data dir 配下の一時ファイルには構成を保存しない。
追加関数の `RecipeCopyWriter` が元の一時パスに構成が無いことを反映した後に、決定済みの最終パスへ `save_recipe` する。
キャンセルは本の中の最終名への改名を確定点とし、その後は構成保存まで成功として完了する。
構成保存だけの失敗では動画を残し、既存の構成保存失敗文を通知する。
結果の App 適用は製本側に集約し、表示中の書き出しと close/Remote 後の tail は適用済みの結果を受け取る。
LoopAnimExport は書き出し結果の反映・applied 配送を先に行い、追加結果は通常の Append 枝へ渡す。
編集情報の確定読み直し・一覧の読み直し・枚数は通常追加と共有し、由来から Undo と追加成功通知だけを抑止する。
書き出し由来では追加後の専用走査を始めず、既存 `retain_folder_refresh` へ渡す。
画面が開いている間は保留し、閉じた後に既存の一覧再読込で進める。利用者の追加の走査条件は維持する。
製本側の失敗通知を重ねない。トレイ中の表示側 Operation は通常のフォルダ出力と同じく復帰時に回収する。
書き出し由来の製本 poll は Remote 取得処理の後で行い、結果の通知を残す。
置き換えと新規 Naming は単一の要求 enum で排他的に確定する。
一時領域は排他的に作り、既知の出力だけを消して空のフォルダだけを remove_dir する。未知の残存物はログに残す。
生成直後の `BookFileIdentity` と削除時の同一性を既存 `remove_file_if_identity` で照合し、不一致・確認不能なら消さずログに残す。
本への一時的な受付拒否は App の現在の状態から毎フレーム投影し、画面に保存しない。
書き出し画面では `ensure_book_list_loaded` で既存の読込入口を進め、読込中・失敗・読込済み一覧を区別する。
書き出し画面の間に拒否される再読込は `retain_folder_refresh` へ渡し、閉じた後で反映する。
新しい製本操作種別・専用 Mutex・UI 待ちは作らない。詳しくは [実装メモ](book-video-pages-1200-plan.md#15-段階-3a-の実装メモ)。

## 本の動画ページのファイル操作 (§1.1200 段階 1a 前半)

既存の構造操作 worker が共通ページ列の統合・宛先検査・変わる動画の排他開閉検査を終えてから journal を準備する。
移動は「選択ページを元名から移動先の最終名へ → 残りを一度だけ番号付け → メタ情報の同時移行」。
識別が取れて同じボリュームと確認できる場合の直接改名にはファイル ID を記録し、復旧でも同じファイルと確認する。
識別やボリュームの確認ができない場合は従来の MoveFile を使う。逆操作・進捗保存の失敗後は巻き戻しを進めない。
適用中・巻き戻し中の journal が残る本は再起動まで変更・削除を拒否する。起動時に一度復旧し、失敗した行は理由と全現存パスをログに残して削除する。
通知は本のフォルダと一時ファイル最大3件、失敗した処理最大2件に限定し、残りは件数で示す。内部理由とジョブIDはログだけに残す。
filesystem_committed とその他の残存行は従来どおり保持してログだけに記録し、繰り返し通知しない。失敗後のファイル操作や再試行は追加しない。
コピーの元の本の確定順序は維持し、通常追加のファイルコピーは一時名へ書き終えてから最終名へ公開する。
本の削除は `BookStructuralOp` の worker 上で一覧と同じ `delete_worker` の本体へ元の本フォルダを `DeleteSourceScope::Tree` 1 件として渡す。Shell の削除成功後に記録を整理し、記録整理の持ち越しと削除した PDF パスワードのパスも App へ渡す。成功時に本棚の順序・追加先・ピン留めを更新する。削除失敗時は一覧と同じ警告を出す。v6.9.0 までの版の専用退避名に厳密に一致する名前は、場所を問わず既存の内部名述語で除く。
成功の UI 完了処理は、名前の変わった動画の旧パスの窓を既存経路で閉じてから、メモリの再生位置・見終わった印・音声トラックを
全件まとめて付け替える。コピー先・削除・追加の取り消しも動画の窓の終了保存の後に記録を消す。削除時の画像窓と、追加取消の従来の受付処理は維持する。新しい窓の状態や待機は追加しない。
変更動画のパス鍵の保存キャッシュは成功した worker が旧・新パス分を破棄する。UI 完了処理には SQLite を追加しない。

## 本への動画ファイル追加と構成の写し (§1.1200 段階 1b)

一覧の動画は既存 `BookPageSource::File` と同じ Append worker でコピーする。動画合計 1 GB 超だけ root の確認を経由し、
確認後も既存の製本操作所有者が受付を判断する。進捗・キャンセル・独立した append 待ちは追加しない。
`AppendMetadataWriter` は存在する `loop_animation.db` の接続を一度開き、各出力の公開前に raw File の構成を取得し、
宛先の旧構成を削除して複製する。元に構成が無い場合は空に置き換える。raw File 以外でも旧構成は削除する。
draft は写さず、構成中の元画像パスも書き換えない。元の本だけに限定する `source_edit_copy_path` とは別に raw File の元を渡し、
本間追加を含め構成の初期化は一度だけ行う。DB が無ければ新規作成しない。
commit 後の `StoreMutationEffects` を初回 `BookOpResult::Append` の完了で一度適用し、構成の索引を読み直す。
Append が Err で終了した場合も、一部のページと構成が既に公開されている可能性があるため既存の構成索引を失効させる。詳しい途中結果は追加しない。
Undo は既存の成功パス限定 purge を共有し、動画キャッシュの破棄と構成の索引失効も既存の完了処理へ返す。
コピーを一時名へ書いてから最終名へ公開する前半の FS 契約は変更しない。
動画アップスケールの開始は AI 準備が Ready になってから現在の本棚を一度判定する。本の中の項目は既存の失敗状態にして保存し、
警告を出さず次の呼び出しで後続項目へ進む。準備待ちのフレームでは本棚を解決せず、新しい受付状態は追加しない。

## ファイル改名の変更先退避 (§1.1227)

単体ファイルは `RenamePending` の `Parking` → `Shell` の順に進む。
UI 確定時に DB 段が残る移行元をドライブを省いたキーで照合し、worker は残存行を
読み取りだけで確認後、完全一致と `::` の行を「前の項目」へ移す。
書庫の章を持つ本の構成・見開きのずれだけは `/` 配下も移す。章の読書位置はドライブを保持するため、共有キーを残す場合も移す。
実物・別表記・固定ドライブの保護範囲を結果に含め、UI のメモリ失効も同じ範囲にする。
通常の移行の衝突規則と journal、フォルダ改名は変えない。

worker は未読親の `mimageviewer.dat` を読むだけ。UI は採用時点の読み込み済み内容を
優先して変更先の控えだけを改名し、既存 writer へ積んで直ちに Shell worker を始める。
待機中は対象の親と予測変換キャッシュの親の owner を一覧切り替えでも保持する。
バックアップ両 OFF では控えを読まず、書かず、削除しない。
準備 worker の起動失敗・異常終了では Shell を始めず、部分失敗は既存の警告とログに載せる。
計測は `rename/park_stale_destination`。移行完了後のタグ失効は対象範囲を外して各 context の
現在一覧を再取得し、XMP の先読みには触らない。詳細は [設計 v7](rename-stale-destination-plan.md)。
Shell 成功時に採用済みのメモリは、journal に保存しない job の印で完了時の再移行を省く。起動時の回復 job は従来どおり移行する。
タグは論理パスと変換キャッシュの範囲をまとめ、完了時に context ごとに一度だけ取得する。ドラッグ後の編集画面再構築では取得しない。

## AI 着色サービス (§1.1020)

App の process 共通 holder は Sana / LightV6 ごとに独立した `SanaColorizeService` を持つ。
各サービスが `Mutex + Condvar` の投入順の 1 列と常駐 worker 1 本を所有し、受付・revision・実行中・待ち件数・セッション寿命をモデル間で共有しない。
優先度は購読ごとの `SubscriptionPriority` が所有する。worker は次の取り出し境界で待ち依頼と生きた Weak ticket 購読を一度走査し、
Display の購読は「表示単位の世代 + 単位内の読む順の順位」を持つ。context 所有の `FinalCompositeCache` 内の持ち主だけが、
items 世代と完成した表示ページの並びを照合し、変わったときにプロセス共通の連番から世代を取得する。
新世代は残る Display ページを含む単位全体へ配り直し、同世代の値は保つ。表示セッション終了では持ち主を終了し、park / mount では保持する。
依頼ごとの生きた Display 購読のうち最優先の値を比較し、新世代を先、同世代では小さい順位を先、同値は投入順に選ぶ。
Display が無ければ Background を FIFO で選ぶ。サービスはページ番号や画面の左右を判断しない。
値の変更は列の移動や実行中の中断をせず、表示単位の購読 owner を所有サービス別に分け、それぞれ一度の queue mutex 境界で更新して worker を一度だけ起こす。購読 owner は 1 つのサービスだけに属するが、診断専用 owner はどのサービスにも属さず、サービスのキュー更新に混ぜない。
最終合成の pending・計画・ticket・未採用の結果・entry は同じ持ち主を引き継ぐ。mounted context は完成した表示計画からフレームごと 1 回、
自身の pending / cache だけを表示単位へ同期する。ページ送りは既存の見開き構成、連結読みは配置計画の `unit_id` (段) と構成由来の `reading_rank` を使い、
各ページの描画用 lookup 前に公開する。個別 lookup は優先度を変更しない。新規 job は未bindの持ち主を確定済みの世代・順位で初期化し、未確定ページは Background とする。
画面順の `presentation` と並行する `ContinuousReadingUnitSpec::reading_ranks` が構成の読む順を保持し、許可投影・index remap 後も各配置ページへ引き継ぐ。idx の大小は読む順として使わない。
優先度の Arc だけでは購読の生存を延ばさず、別 context の同じ鍵の購読を降格しない。
Sana のセッション読み込みは 512×768 のゼロ入力で 5 グラフを各 1 回慣らしてから成功し、慣らしも `session_load` の計測に含む。
同じ内容アドレスの要求を相乗りさせ、各購読者の ticket slot を `Weak` で持つ。slot の `OnceLock` に終端結果を公開し、
UI の `state()` は待たない。ticket を全て落とした要求は Sana の step 境界 / V6 の推論境界で放棄し、後の同鍵要求は新しい要求になる。
購読の優先度を更新しても列は動かさず、worker が次の取り出しで生きた購読の値を評価する。
終端は受付時に固定した Context/ViewportId へ repaint する。
サービスは context を書き換えず、停止中の context も entry の ticket から再開時に終端を読める。

受付は `Accepting(pack_root) / Suspended(Remote) / Closed(reason)`。App が AI 機能モード・
導入 snapshot・削除予約・DirectML 利用不可・Remote の状態からモデル別に導出する。Sana は高画質のみ、V6 は軽量・高画質で受け付ける。起動時は `Closed(Checking)`。
V6 は導入済みかつ必要なときだけ DisplayProbe を要求し、Checking 中はサービスを構築せず holder が Closed(Checking) を返す。
Ready なら DirectML、Unavailable なら CPU を runner 構築時に決め、プロセス中は変更しない。実行先は runner だけが持ち、Accepting には追加しない。
`set_admission` は同じキューロックで受付を止め、revision を進め、待ち行列を Cancelled にする。
実行中の ticket は Sana の step 境界 / V6 の推論境界まで Waiting を保ち、その境界で Cancelled になる。停止後の遅い submit は Rejected になり、
入力作成中の worker から新しい要求が入り込まない。表示の利用可否 `(kind, revision)` を final composite の鍵へ入れるため、
モードが元に戻っても旧 Cancelled entry は再利用されない。推論結果の内容アドレスには revision を入れない。
Sana の DirectML provider の作成失敗は起動中固定の Closed、モデル・推論の失敗は鍵ごとの Failed として記録し、同じ起動中に再試行しない。

セッションの作成・解放・推論とディスク I/O 中はキューロックを持たない。Sana の 5 グラフの動的寸法 DirectML セッションは専用 worker が所有し、CPU だけのセッションへの fallback はしない。V6 は別 worker が構築時に決めた実行先を使い、DirectML 作成失敗を CPU で再試行しない。
セッションの保持期限は各 worker だけが所有し、全画面の開閉や context の mount / park には依存しない。
`DisplayAdjust` の 6 系統 (単体・一括書き出し、外部ツール、画像結合、編集コピー、本への追加) は、操作全体で共通の `AiColorizeExportLeases` を持つ。
使用するモデルごとに最大 1 個の RAII `ExportLease` を最初の submit より前に取得し、最後の guard の返却で該当 worker を起こす。各ページでは取り直さず、未使用モデルには取得しない。
最後の推論終了または着色有効・Ready の表示単位の変化から固定 60 秒、新しい依頼が無く `export_leases==0` なら全セッションを解放する。
成功・失敗・取消のどの場合も推論の戻りで時計を更新する。App は完成した表示単位の世代が進んだときだけ `note_display_activity` を送り、
キャッシュ済みページを含めて延長する。同じ単位の repaint・lookup 自体・書き出し等の非表示経路では延長しない。
worker だけが保持時計を書き、キューと同じ mutex 内のセッション情報を見て通知を受け付ける。未ロード・受付停止中は無視する。
通知は時刻付きで合流させ、lease 0・実行中の要求なしの期限待ちだけを Condvar で起こす。worker は待ち・解放判定の前に同じ mutex の下で消費し、
後で届いた古い時刻で推論終了の時計を巻き戻さない。lease 中に処理を延期しても通知の時刻を用いる。同じモデルを使う全 context がそのセッションを共有するため、いずれの context の表示変化でも該当モデルの期限を延長する。
保存済みページだけを読み進めた後の再ロード (利用者の試用ログで約 5.4〜5.7 秒) を避けるための 2026-12-10 利用者決定 (§15.5)。
ロード成功後に推論前で取り消された場合はロード完了を起点にする。lease 返却では数え直さず、期限を過ぎていればその時点で解放する。
worker は依頼が無いとき、解放可能なセッションがあれば Condvar の期限待ち、なければ通常の通知待ちを使う。ポーリングはしない。
Closed または pack の変更では既存の取消境界後に旧セッションを即時に降ろす。Suspended の扱いは変えない。
lease は受付停止やアプリ終了を妨げず、UI で解放・join を待たない。

書き出し worker は `BookAiColorizeSnapshot::resolve` から `wait_admission_blocking` を呼び、受付自身の Condvar で Checking の終わりを待つ。
V6 のサービス未構築時は holder の provider 確定を待ち、その後受付を待つ。同じ確定値を実行と実体化指紋へ使う。着色は選択モデルのサービスの Background / Blocking ticket で待ち、
取消・拒否・失敗の終端ならそのページを AI 着色なしとして既存の件数通知へ載せる (操作自体の取消は既存の全体取消)。
再試行・受付の回復待ち・ページの書き直しはしない。編集コピーと本への追加も既存の非モーダル動作を保つ。

導入完了の poll と `reconcile_sana_colorize_service` は `service_app_logic` で `service_remote_session` より前に進める。
描画や取得画面の寿命に依存しないため、全窓をトレイへ隠しても Checking の確定と受付・解放が進む。
Remote barrier の開始境界も同じ reconcile を呼び、両モデルの受付を再導出する。利用可能なモデルは Suspended になり、モード制限・DirectML 利用不可・未導入・削除予約中などで利用できないモデルは、該当する Closed のままとする。構築済みサービスの `pending_count` (表示列・背景列・実行中) を合計する。
`LocalAiRemoteBarrierSnapshot` はこの件数と共通 `LocalAiActivityLease` を静止条件と診断へ含める。解除後も中央の導出に従う。

表示の仕上げは context の producer 境界で観測し、実行中の所有は既存 `final_effect_pending` だけに置く。
計画の `AiCompose` を Run / Finish まで保持し、`compose_ai` が Sana・V6 色差には色差合成、V6 RGB には RGB 合成を使う。App の finish 開始上限はモデル別に増やさず共通のまま。
代役 rendition の BuildPixels も同じ `compose_ai` を使い、V6 RGB は RGB 合成とする。
同じ key の Pending と base の Arc 同一性を採用条件にし、表示への昇格と既存の取消・upload admission を共有する。
詳細は [表示の完成度と仕上げ](display-pipeline.md#23-表示テクスチャの優先順位-決定版) を参照。
App の `on_exit_inner` と `Drop` は、書き出し worker がサービスの Arc や lease を保持していても `service.shutdown()` を明示的に呼び、操作全体の終了待ちを追加せずに受付を閉じる。
サービス破棄は停止を通知するだけで UI で join しない。worker の外側の終了 guard は正常終了・panic のどちらでも
受付を `Closed(WorkerStopped)` に固定し、残る要求の ticket を Cancelled にする。活動 lease は run の unwind/return で先に解放し、
guard が active と待ち行列を空にして Condvar と受付時の waker へ通知する。worker の再起動はしない。
詳細と実装・検証記録は [AI 着色計画 §4・§7](ai-colorize-1020-plan.md#4-推論) を参照。

## 大量の AI タグの検索（§1.1022、実装済み・runner 検証待ち）

`App::tag_view_search_service` の `TagViewSearchOwner` が最初の検索時に `TagViewSearchService` を起動し、
タグビューを閉じても App 終了または import の静止まで保持する (§1.1034 段 C)。持ち主は
`current = None | Running { service } | Failed(String)` と、import のために終了を頼んだ service の
`retired` を持つ。終了処理を除く各操作の先頭で現役 service の終了を観測し、異常終了なら `Failed` を保持する。
service は `Mutex<Option<Request>> + Condvar`
の差し替え可能な要求枠と単一 worker を所有する。実行中は最大1件、未処理は最大1件で、
未処理の置換時には古い送信側をその場で破棄する。App は前の pending を従来どおり取り消す。
§1.1032 のタグ欄の通常編集では、新しい要求を送る前に pending を取り消し受信口を捨てる。
共通の入力待ち予約はUI側だけが所有し、workerの要求枠・索引・取消規約は変えない。
閲覧中の編集は予約も退役もしない。実装と検証の記録は [入力方針 §11](search-consistency-1032-1033-plan.md#11-タグビューの入力待ちの実装記録-2026-12-09)。
起動失敗・submit 失敗・現役 receiver の切断は `Failed` とし、ログと `reject_message` で通知する。
`execute_tag_view` は `None` のときだけ作成し、`Failed` を自動再起動・再試行しない。

§1.1367: タグ検索は `PageEditAvailability::for_app` を要求に捕捉し、worker が
`prepare_while` で行の並びを確定してから、同じ items の正確なキーで保存済み編集を読む。
補正・切り取り・消しゴム・隠蔽加工・テキスト等を `PreparedTagViewResult.page_edits` に載せる。
取消は既存の request cancel を共用する。読み取り中の書き込みは None、読取失敗は1行のログと
None とし、検索結果自体は返す。`tag_view/search_ready` の `page_edits_ms` がこの読み取り時間。
UI は Some かつ `PAGE_EDIT_WRITES.accepts(stamp)` の結果だけを一覧と同時に採用する。
判定は、前の一覧の保存・片付けが終わった後の採用の時点で行う (片付けが書いた編集を古い値で隠さない)。
再検索では既存の保存・片付けを通し、未保存レイヤーの volatile overlay がある時だけ、補正レイヤーの有無を重ねる
(ほかの項目は worker の投影をそのまま使い、UI スレッドで全件を作り直さない)。
None または古い stamp は既存 `schedule_row_page_edit_prepare` へ渡し、古い編集を表示しない。
通常 loader の仮の場所でも、prepared edits と aggregate の両方が無ければ prefix 読みをせず
同じ予約へ進む。編集を最初から渡さない実フォルダ・ZIP・PDF・本の既存経路は維持する。
実フォルダのファイル名スタックのように、準備済みの編集を渡したのに採用の時点で古くなっていた一覧も、同じ予約へ進む
(prefix 読みへ落とすと、UI スレッドで DB を読む)。表示トリムだけは、準備済みの古い値を読み直しまで表示に使い、
読み直しで置き換える。古い値を土台にした保存は、待ちの間の変更を断ることで防ぐ
([変更受付](preset-and-adjustment.md))。テストは `filename_stack_ui` の `stack_grouping_1367`。
後から届いた値による全画面の失効は既存 `poll_page_edit_reconciliation` が所有し、専用の再描画経路は設けない。
最初の読み取りを待つ間に行がその場で動いて `items_generation` が進んだとき (行の入れ替えではないので予約は残る) は、
古い予約を捨てるだけにせず、今の行で予約し直す。捨てると、保存済みの値を持たない一覧で編集を受け付けてしまう。
`push_tail_item_row`・`truncate_item_rows` は世代も件数も変えないことがあるので、自分で予約し直す。
書き手が動いている間は、読んでも採用できないので `Building` のまま待つ (書き手の終了が再描画を起こす)。
待ちの間に一覧をスナップショットへ固定した時も、固定した行を正確なキーで読み直す。
テストは `prepared_search_adoption` の `tag_view_1367`。

§1.1396 の本別表示トリムは `App` の `ViewTrimBookTable` が所有する。起動時と、共通の DB
一括書き込みで `VIEW_TRIM_BOOK_WRITES` の世代が変わった時に、構成 service の保存と同じ FIFO へ読み取りを送る。
読み取りの前後で世代と書き込み中の件数を照合し、読み取り予約後に通常保存・配布されたキーは、既定値に戻す保存による削除も含めて
手元の変更を重ねて採用する。読み取り中は従来の表で表示し、抜き出した一覧の編集は新しい表の採用を待つ。
普通の一覧でも保存待ちが無く新しい表に該当行がある窓は、採用時に本設定を更新する。行が無い窓と保存待ちの窓の値は保持する。
改名・移動・削除・内容復元・取り込み・掃除・ZIP 化の共通書き込み、Remote の service 書き込み、
別 worker へ引き渡す保存待ちを専用世代で囲む。引き渡しは配布の時点から worker の書き込み完了または
保存待ちの復元まで guard を保持する。通常保存と切り離した保存待ちは構成 service の未書き込み値の登録も保持し、
書き込み完了・失敗・復元で登録を外す。Remote は worker で値を確定するため登録の対象外とする。
表の受信口は窓間で交換せず、★固定解除時に表が古ければ完全一致・書庫ルートの順に未書き込み値を調べ、
無ければ従来と同じ 1 本分の DB 読み取りを行う。実機確認は未実施。

worker は同じ data dir の `TagsDb::open_at` 接続1本と `AutoTagIndexCache` を持つ。
明示読み取り transaction 内で main の実表を読んで snapshot を固定し、
`PRAGMA main.data_version`、policy・settings_version の一致を確認して索引を再利用する。
不一致なら、同じ transaction 内で `auto_tag_terms` と外した語を読み、`auto_tag_items.terms` の
語の番号と f64 の点数を解いて共通可視判定を通し、`VisibleAutoTagIndex` を作り直す (§1.1028)。
語の一覧は接続をまたいで常駐させず、索引の寿命と更新条件は変えない。
手のタグの summaries・両層の照合・人気タグも同じ transaction 内で読み、分類の stat 前に閉じる。
data dir 変更時には接続を閉じ、索引を無条件に捨てる。data_version を接続間で比較しない。
リモート・MCP・入力補完は従来の索引なし API を使い、MCP の自動タグ拒否は SQL 前に判定する。

索引の組み立ては4096行ごとに service 終了だけを確認し、後続入力で作り直し続けることを防ぐ。
照合・両層の合成・分類・sidecar 探索・結果準備は要求取消と service 終了を確認し、取消結果を送らない。
App の Drop は pending を取消し、持ち主の `shutdown_all` で現役と `retired` の全 service に終了を通知する。
本番 UI は join しない。テストのみ全 worker の接続解放を待ち、`AppTestEnv` の保存先 override と
一時領域をその後で破棄する。panic を注入する試験は、失敗を観測して手放す worker の完了も fixture で待つ。
worker の異常終了でも終了印と未処理 sender の破棄を行い、以後の submit を拒否する。
メタ情報インポートは `quiesce_metadata_transfer_context_writers(true)` の `retire_for_import` で
最初に異常終了を観測し、現役 pending を取り消して service に終了を頼み、`retired` へ移して `current` を
`None` にする。tag writer の解放要求より前に `retired` 全件の `is_finished()` を確認し、残っていれば
busy を返す。UI の join・待機や期限・再試行は追加しない。
readers の resume では検索 service を触らず、その後の検索は `None` の場合だけ service と索引を作り直す。
import の待機取消後に新規検索を始めても古い worker は `retired` に残り、次の import もその終了を待つ。
import 中の自動再検索で接続が開くまれな場合は、既存の接続保持エラーで import が止まる扱いとする。
設計・計測方法と未実施の検証は [正本 §3・§4・§6](ai-tag-search-scaling-1022-plan.md) を参照。

## AI タグの保存形式の起動時更新 (§1.1028)

設定の読み込み後、Collection actor・SharedReaders・Remote/MCP の受け口・App/worker の生成より前に、
専用接続で旧表の有無を判定する。退避・1 transaction の変換・VACUUM は専用スレッド 1 本が所有する。
1 秒を超えた場合の進捗は atomic の段階と件数で渡し、起動スレッドは Win32 の進捗窓のメッセージを回す。
変換 worker の終了を受け取るまで次の起動段へ進まず、通常の UI や読み書きとの組み合わせを作らない。
退避・変換に失敗したら通知してその起動を終え、未変換 DB をほかの接続で開かない。
commit 後の checkpoint/VACUUM の失敗はログだけとし、再試行用の状態は持たない。
詳細は [保存形式の設計 §5・§6](ai-tag-store-1028-plan.md)。

## 動画アップスケールの削除と開始の直列化 (§1.1001)

中止後の処理は `VideoUpscaleAfterCancel` が所有し、明示削除では選択時のパスを保持する。
実行中の別の元動画と出力先が同じ削除は、キューの変更や worker の発行前に通知して拒否する。
実行中の元動画自身かその出力を選んだ場合は、従来どおり中止の完了を待って削除する。
明示削除・中止後の片付けは同じ `video_upscale_delete_pending` へ完了結果を返す。
worker が manifest／サイドカーの持ち主を読み、削除または保持の結果を送ってから再描画を要求する。
完了の未回収も含め pending が1件でもある間、次のタスクは開始しない。`queue.paused` は変えない。
登録の preflight も worker 内で出力の存在と所有競合を確定し、UI は snapshot だけを描く。
まれな読取／削除失敗はログと通知で扱い、再試行や回復用の状態は追加しない。
詳細は [動画アップスケール計画 §12](video-upscale-plan-drift-994.md)。

## 付箋ボードの実行時と worker (§1.975 P2c-1、今回のビルド・テスト・独立レビュー未実施)

`ref_board/store_worker.rs` の 1 本の FIFO actor が `ref_board.db` を開き、SQLite と画像の
縮小・hash・WebP 符号化 / 復号を行う。追加は transaction 内で容量と既存画像を調べ、拒否を符号化より先に行う。
要求ごとの reply channel へ型付きの応答を送った後、要求の wake callback を呼ぶ。
clone した `StoreClient` は共通の受付口だけを使い、`retire` は全送り口の受付停止だけを行う。
`StoreWorker` はプロセス外側が持つ join owner とし、UI 終了後の `shutdown_and_join` で
受け付け済みの要求をすべて処理する。応答回収を join の条件にしない。
書き込み失敗後は変更停止・読み取り継続、panic 後は利用不能の応答だけを返す。再試行・再起動はしない。
`lib.rs` の `RefBoardProcessOwner` が store を起動し、最初の summary 応答 callback が
保存済み Shown または有効なホットキーを条件に board を起動する。それ以外は最初の service コマンドで遅延起動する。
起動設定は owner に渡し、確定後の設定は `install_preferences_settings` から送る。
全キーが「なし」の未起動 service は設定を保持するだけで、board を起こさない。
board は Per-Monitor V2/STA の専用 USER32 owner。message-only 制御窓を作ってから HWND を公開し、
起床・store 応答は channel とその窓への PostMessageW を使う。reducer の状態を確定してから効果を実行し、
TrackPopupMenu/EndMenu を含む USER32 呼び出し中に reducer を借用しない。callback panic は付箋機能だけを停止する。
App は snapshot を読むだけで、通知を毎フレームログに残す (表示は P2c-2)。

遅延起動する準備 worker は一つの FIFO。`PlacementMaterial` を既存 `EditRenderer` に渡し、
取消世代の ensure_current と decode 用 cancel を共有する。準備結果は宛先を保ったまま board から store へ送り、
store の応答 callback が ACK を解放するまで次の結果を出さない。RGBA が無制限 channel に積み上がらない。
App の on_exit/Drop は service の retire (受付停止・準備取消) だけ。run_native の後で owner が
Shutdown を reducer に通して board を join、準備 worker を止めて join、store の受け付け済み書き込みを drain して join する。
準備取消と画像追加の store 受付は短い共有境界で直列化し、retire 後の準備結果は追加しない。
付箋窓の host は本段では空実装。公開 API と検証用 filter は [設計書 §14.3](reference-board-975-plan.md#143-p2c-1-の実装-2026-12-03ビルドテスト独立レビュー未実施) を参照。

P2b-0 の契約では、効果中の外部入力は FIFO へ保留し、その効果が同期的に生んだ window event は
次の外部入力と保存継続より前に一件ずつ適用する。表示用デコードは専用の応答経路と未回収一件の slot を持ち、
隠す/切り替えで表示世代を進めても古い応答の回収まで次を発行しない。コピーの clipboard 世代は採用時に予約する。
native-free の seam と未実行の検証 filter は [設計書 §14.5](reference-board-975-plan.md#145-p2b-0-契約の実装-2026-12-03ビルドテスト独立レビュー未実施) を参照。

P2b-1 の Windows 経路は `item_host` とハッシュ共有 D2D/DComp renderer に接続する。
window effect の翻訳は native-free の WindowModel/WindowOp、入力・描画再生成の判断は reducer が持つ。
失ったデバイスの再生成は同じ CloseAll/LoadBoard 境界で一回に限る。通知は App の可視状態 AtomicBool と
単一の文言 owner を使い、board の通知窓は同じ owner thread に置く。実装記録と未確認項目は
[設計書 §14.6](reference-board-975-plan.md#146-p2b-1-付箋の窓と描画-2026-12-03ビルドテスト独立レビュー未実施) を参照。

## フォルダサムネイルの 4 枚表示（§1.873）

既存の thumbnail heavy-I/O worker が、代表選定で得た同じディレクトリの並べ替え済み先頭最大 4 件を縮小デコードし、EXIF と保存回転を各枠へ反映して透明な 2×2 の 1 枚へ合成・保存する。RAW は埋め込みプレビューだけを使い、追加走査・書庫展開・PDF 描画・UI の同期 I/O は足さない。枠の失敗は空いた位置を保ち、全失敗または取消は保存しない。キャッシュでは既存 proof に加えて各枠・元ディレクトリ・回転・実効の本棚を照合する。回転 snapshot は画素と共に Loaded まで運び、UI はメモリのみで採用直前・保持復元・回転変更を照合し、古い画素を既存の破棄／再要求へ戻す。SourcePixels と Finalized の 2 つの終端、request ID・世代・予約・context の所有は既存経路を維持し、設定変更は一覧の読み直しに乗せる。Remote は要求時点の sort・深さ・layout・本棚設定・種類設定の snapshot を生成と inflight 同一性の両方に用いる。詳細は [設計](folder-grid-preview-873-plan.md)。

## AI 連携のメタ情報の読み取り (§1.957、実装済み・検証待ち)

`get_item_info` と `list_folder(media: true)` は既存 agent 読み取り worker を使う。
`MediaRequest` が要求開始時の cache dir / admission と単一 `CatalogState` を所有し、接続は同時最大 1 つ。
FFmpeg open の前に `GlobalIoSemaphore` の Normal を取る。permit 待ちを含む 1 件の予算は、両方とも
共通の `media::item_read_budget` で 10 秒と要求残り時間 − 1 秒の短い方にする (減算は 0 で飽和)。
`work::now` と semaphore の deadline callback で同じ期限を使う。
取消を permit 待ち・FFmpeg interrupt・XMP の候補/チャンク・ファイルの前後へ通し、worker 終端まで既存の同時実行枠を保持する。
一覧の基本順序確定後に完成行ごとに prefix と進む cursor を publish し、外側の 20 秒の応答期限で最後の prefix を返す。
完成行があり残り 1 秒になった場合は、新しい読み取りを始めず完成済み prefix を直ちに返す。
1 行目の前に残り時間が 1 秒以下ならメディアを開かず unavailable で進む。
保存の前と保存後の source stamp を照合し、変更時は media・動画 post・同じ probe の寸法の採否をまとめて決める。
キャッシュ削除で admission が退役した後は保存せず応答を継続する。UI へ I/O・FFmpeg・DB open・終了待ちを持ち込まない。
横のファイルの独立許可も既存 permission snapshot / epoch の受理時・送信直前の再照合に参加する。
上限・まれな失敗と未実施の検証は [MCP 設計 §44](mcp-integration-plan.md) を参照。

## 入れ物の評価の取得 (§1.945 第2段、検証待ち)

`ContainerRatingState` が表示 context のキー・確定値・読み取り receiver を一つで所有する。
メインの全画面早期 return 前と、前面の独立 viewer の metadata 回収直後だけで poll し、未取得の1キーを one-shot worker へ渡す。
worker は既存接続の DB パスを read-only で開き、未登録の0とエラーを区別して送り、ROOT の repaint を要求する。
snapshot は session → キーの一致する Ready の順で保持値だけを読む。Failed の同じキーは再試行せず、周期的な repaint や join はしない。
既知値の採用と無効化は receiver ごと状態を置き換え、古い結果を捨てる。swap・park・resume・promote は状態全体を保持する。
一時 mount では起動せず、fork は Ready のみ複製する。停止・破棄は receiver を捨て、worker の送信失敗は無視する。
詳細と未確認の検証は [操作スクリプト計画 §20](operation-script-plan.md#20-入れ物全体の評価を読む-19452026-12-03) を参照。

## AI の GPU 表示 (§1.951 段2、検証待ち)

`DisplayProbe<T>` はプロセス単位で結果の OnceLock と起動中の AtomicBool を持つ。
AI バックエンドのページから要求し、CAS に成功した一つの worker だけが取得する。
ページの起動口は `PreferencesState::gpu_display_starter`。テストの既定は無処理とし、
UI 回帰では偽の起動器だけを注入するので、描画から本物の D3D12 や ASR 子プロセスを起動しない。
DirectML は従来の選択 OnceLock を初期化／再利用した後、選んだ LUID の UMA を問い合わせる。
TensorRT の primary vendor 判定と ASR の `detect_gpu` は別々の probe を使うため、
ASR の child inventory の待ちで TensorRT の表示・選択が遅れない。
成功／失敗とも結果を固定してから起動中の印を落とし、要求元 Context に repaint を求める。
ページ移動・ダイアログの閉鎖では取り消さず、再表示も同じ結果／起動中の印を使う。
UI は結果取得・終了の待機や join をせず、未取得は「確認中」、失敗は確認不能と表示する。
再試行や定期照会はなく、`ai/gpu_display_probe` で取得時間と結果を記録する。
V6 着色はこの DirectML probe の結果も読み、導入済みで必要なときに logic service から要求する。Checking 中はサービス未構築、Ready / Unavailable により DirectML / CPU を構築時に固定する。他モデルの選択・セッション・既存 worker のジョブ寿命は変えない。[GPU 表示計画 §3・§6](ai-model-info-951-plan.md)・[V6 計画 §4.4](ai-colorize-v6-plan.md) を参照。

## tags.db の世代バックアップ（§1.935）

`tags_db` の path 共通 registry が初回 claim・snapshot 固定・短命 `tags.db-backup` worker の
spawn・in-flight 登録を同じ mutex 区間で所有する。コピーと世代回しは `db_backup` に置き、
worker は全接続を閉じてから in-flight を外す。最初の書込みはコピー完了を待たない。
import は既存 producer の drain 後に非 blocking で registry を確認し、backup 終了後にだけ
tag writer の接続解放と5秒の期限を始める。終了時・tag writer 内で join しない。
`tags.db.bak1` が 24 時間以内なら、claim だけして snapshot も worker も作らない (§1.1374)。
settings.db / collection.db は同期のまま。詳細は [正本の設計](db-backup-async-design.md)。

## 白黒漫画モデルの取得画面 (§1.925)

取得・走査・削除予約は既存 `MangaJaNaiAddon` のworkerが直列に所有する。
起動時は削除予約を先に処理し、予約が無ければ既存の導入完了の印・index・ファイルの有無と大きさだけで導入状態を確定する。
初回要求や環境設定の `request_scan` は起動中ならその完了を待つだけで、確定済みなら走査しない。
全ハッシュの確認は取得完了後・再追加・明示の `rescan()` に限る (2026-11-30 利用者決定)。
`MangaSetup` は画面と開いたviewer contextを保持する。未導入の確認画面に出す容量は、
別workerで共通 `addon::fetch_validated_index_for_kind` を呼び、検証済みindexの合計bytesだけをchannelで受け取る。
UIでHTTP・ファイルI/O・ハッシュ・パス確認をしない。閉じると取消を通知して受け口を捨て、完了を待たない。
モデル取得の進捗は非モーダル、確認中・取得確認・削除確認だけ既存共通modalに登録する。
削除予約後の再追加確認はネットワーク取得をせず、既存ownerの予約解除・再走査だけを開始する。
フォルダを開く操作も別workerで作成・Explorer起動を行う。エラーはログと通知で終え、新しい再試行・回復経路は作らない。
導入が完了しても選択操作は再開せず、再選択を案内する。詳細は [設計 §11](mangajanai-925-plan.md#11-実装の記録)。

## マスクの自動検出（§1.914 段 2、実装・検証状況は §23）

3 ツール共通の `MaskDetectPending` は viewer context ごとに 1 つで、開始時の対象を固定した要求・取消フラグ・受信口を所有する。
待ちの `Option<Box<MaskDetectPending>>` と設定窓・session は `Box<MaskDetectContextState>` にまとめ、
App の共通 `Box<MaskDetectState>` 内の投影先と bundle の間で、その Box だけを交換する。
catalog は共通状態に残し、context の破棄では自身の待ちだけを drop して取り消す。要求を inline で常駐させない。
`launch_mask_detect_worker` は本番とテストの推論注入で共有する。1 回ごとの worker が `local_ai_activity_lease()` を
ランタイム待ちから thread 終了まで保持し、検出器ごと・YuNet の各段の区切りで取消を調べる。
要求は一覧の `DetectorInfo` と選択・形・閾値も複製して固定する。検出 worker はファイルのサイズ・更新時刻を
外部モデル cache と同じ `ExternalModelKey` で照合し、変化があれば全体をエラーとして終える。途中結果の採用はしない。
検出器をまたぐ NMS はせず、箱・輪郭パッチ・分類ごとの件数をまとめて返す。
UI は `try_recv` で受け取り、context・page key・items 世代・ソースの Arc・ツールの編集対象が開始時と同じ場合だけ反映する。
補正レイヤーは最新受付済み文書とも照合する。ダイアログと待ちの間は同 context の新規入力をモーダルで止める。
モード終了・フォルダ切替・context の破棄では自身の待ちを捨てて取消し、UI で worker を join しない。
0 件・取消・不一致ではマスクと Undo を変えず、有効な結果の反映だけを既存の各ツールの 1 操作へ渡す。
呼出元が渡す不透明な `trace_label` を開始から結果の追加までの perf event に持たせ、ツール別に区間を追える。
外部セッションの準備計測はファイル照合・lock 待ち・cache 取得 / load までとし、推論 callback の前で閉じる。
検出器一覧は App 共通であり、context の移譲・破棄では交換しない。ダイアログを開く操作と再読込から一覧 worker を開始し、
UI は読み込み中を表示して `try_recv` で受信する。一覧 worker も活動 lease を保持し、ランタイム準備後に CPU・最適化なしの
一時 Session で調べて閉じる。動的な分類数が名前から決まらない場合だけ、その Session で灰色の 640×640 を 1 回推論する。
フォルダの作成・Explorer で開く処理も worker に置く。UI は I/O や worker の終了を待たない。
詳細と未実施の検証は [自動検出計画 §6・§7・§23](auto-conceal-detection-plan.md) を参照。

## 操作スクリプトのファイル処理（§1.363 段1〜5・§17）

App共通の `OperationScriptLoader` が単一FIFO worker・要求sender・結果receiverを所有し、viewer bundleへ入れない。
最初の要求で起動し、Load（generation付き）/ Open / Reset / AI読み取り / AI書き込みを受け付け順に処理する。読み込みも同じ列へ入れるため、
Reset直後のReloadは置換後の本文を読む。旧来の読み込みごとのthreadと雛形作成専用の経路は使わない。
Loadは無ければcreate_newで雛形作成 → 読む → compile → slots()評価、Openは同じ欠落時作成 → Shellのエディタ起動。
Load / Openは既存の本文も空ファイルも上書きしない。Resetは確認後に既定本文を書き、同じフォルダの一時ファイルから置換して元本文の先行削除を避ける。
ファイル監視・Reset完了後の自動reload・完了待ち・再試行状態は設けない。UIは要求を投入するだけ。

§17.5の `operation_script` は設定許可と既存の受付条件をUIで検査し、その場で同じFIFOへ投入する。
senderはApp/loaderだけが持ち、agent workerは仕事に入れた返信先を待つ。AI読み取りはNotFoundだけ雛形を返し、作成しない。
AI書き込みは同じ仕事の中で現在の本文のSHA-256照合 → compile / slots()評価 → Reset共用の置換を行う。
受付はloaderの状態・generationを変えず、OFF以外の現generationだけを捕捉する。
成功時だけコンパイル済みの本文を別種の結果AiWriteとしてLoadと同じreceiverへ返す。agentへの返信は別に返す。
AiWriteは現generationかつReady / Failedで採用する。Loading中の受付なら先行Loadの結果が先に届く。
拒否・失敗はloaderへ結果を返さず、稼働中の本文と状態を保つ。後のReload / OFF / 再ONがgenerationを進めたら採用しない。
OFF中の書き込みは採用せず、有効化時のLoadが保存本文を読む。書き込み後にLoadを追加投入する経路は作らない。
AI書き込みの後のResetも自動reloadしないため、稼働本文はAIの本文、ファイルは既定本文になり得る。
応答のenabled・読み込み状態は受付時点の写しであり、その応答のSHA-256の本文を採用した証明ではない。

ROOTのpollはDisabled / Loading / Ready / Failedに関係なく毎frame受け口をdrainする。
Load結果は現在のLoadingのgenerationと一致する時だけ採用する。古い結果を捨てた後もdrainを続けて最新結果を採る。
採用するLoad結果が失敗なら、その受信時に一度だけOpen/Resetと同じ経路でログと通知を出す。通知済みの状態は持たず、古い世代やOFF後の結果は通知しない。
OFFでは世代を進めてLoad採用資格を失わせるが、workerとreceiverは保持する。
Open / Resetの失敗はOFFや読み込み中でもログと通知にする。まれな失敗は復旧状態を増やさず通知で終える。
初回の有効化・起動時・Reloadとも、ファイル欠落は雛形を作って読む。雛形のon_eventも実行対象となる。

loaderをdropするとsenderが閉じる。workerは受理済み要求を処理してから終わるが、UIはjoinしない。
プロセス終了時に未処理の要求が終わることは保証しない。テストは注入したworkerの停止を解除し、終了を確認してから隔離先を片付ける。
テスト用loaderは使い捨ての保存先と差し替えのeditor起動を受け取り、製品の保存先・実エディタを使わない。
状態の写し・イベント基準は在メモリのみ。イベントの共用実行が既存のsettings/spread_db同期保存を呼ぶ点は、利用者の例外決定を保つ。
費用とイベント基準は[UI応答性](ui-responsiveness.md)、[設計§4.1.1](operation-script-plan.md)を参照。
段5は実装済み。自動検証・独立実装レビュー・設計担当の検収・実機確認は未実施。

## 起動 resolver の走査と外部 Shell 起動（§1.853・§1.861、実装・検証待ち）

§1.853 C・D・E は、main の実フォルダが未走査で共通 loader へ届く場合の既定を worker へ変更した。
`DirectNavigation(Box<DirectNavigationContinuation>)` が、その loader の引数・選択を捕捉した navigation・
フォルダ open の効果・検索の帰路・自動全画面予約を所有する。claim と要求の数え上げは受付で一度だけ行い、
通常の nav 裁定後、modal・native owner・navigation の現在性を再確認して、同じ loader を `Some(scan)` で再開する。
worker の結果が持つ policy と Susie の走査前後照合を resolver と共有する。不一致時は continuation・cancel token・
開始時刻を保持し、同じ pending の受信口だけを差し替える。失敗・切断はログと通知で終端し、再試行や UI fallback は行わない。
走査の判断は main の context／scope 述語に限定し、他 context の同期経路は変えない。
全画面の閉じ戻りは navigation が描画資源を持ち、要求固有の `CloseReturn` sequence を開始する。
通常 nav の末尾に届かない embedded／native 全画面でも同じ完了を回収し、採用で `ViewerExited`、不採用で `Superseded` とする。
詳細は [設計 §6 と実装記録](ui-sync-853-plan.md#617-実装の記録)。コンパイル・テスト・実機検証は未実施。

`startup-open-resolve` は既存 pending 一つで、明示の起動入力と既定の場所の typed input を扱う。
worker が known-folder 解決・祖先探索・分類・要求ファイルの準備を済ませ、main の Directory なら同じ cancel token で
走査と長さ・ページ数順の材料収集まで行う。ツリーと共有する `FolderScanPolicy` は在メモリ設定・ページ数の事実の fingerprint と Susie の pool revision を控える。
Susie は `PoolState` の pool と revision を同じ短い publication lock 内で公開し、旧 pool の終了は lock 外で行う。
worker は revision を走査の前後で照合する。root poll は設定不一致・混在結果を採らず、pending を take する前に
走査だけの worker を出して受信口を交換する。元の resolved payload、requested lease、owner/navigation、held activation、
cancel token、診断 span、走査の段階の開始時刻をすべて保持し、受付や解決を繰り返さない。
atomic 一つの走査開始時刻を `main_startup_scan_elapsed()` が main 投影・detached lease 不在とともに読む。
入力停止・500 ms の表示猶予・同じ bookmark request ID の期限免除はこの述語に揃える。
spawn 失敗と切断は共通のログ・通知による終端で、同期 fallback や既定先への再試行をしない。
解決不能な明示の InitialStartup から Default への既存の一度だけの fallback は維持する。
Default の Remote 取消では空の requested path を明示入力として延期せず、既存の返却時の分岐に任せる。
既存の取消・main 要求の後勝ちと、detached ブックマークの引き渡し経路を維持する。

外部 URL・player・tweet・map は `external_links::spawn_open` に集約する。短命の名前付き worker が COM STA を初期化して
Shell を呼び、UI は待たず、取消・join は持たない。一般の失敗はログのみ、マップと AI アプリの失敗、
Web の AI のコピー結果は App 共通の一つの受信口へ通知し ROOT を起床する。root は `poll_file_organize` の隣で早期 return 前に通知を採用する。
§1.894 の AI アプリ URL は型付きの固定先だけを許し、Web の AI は同じ worker 内でテキストを書いてから開く。
書き込みは画像コピーと mIV / OS の世代照合を共有し、通知は結果に応じた文言を使う。登録検出は窓とメニューで
spawn / 受信処理を共有するが、それぞれの受信口を所有する。追加部分の自動検証・実行時の挙動は未確認。サブ PC で確認予定。
`ext/open_end` (`target_kind`, `ms`, `ok`) と `nav/startup_resolve_scan` (`resolve_ms`, `scan_ms`, `folders`, `media`,
`outcome`, `source`) は perf 有効時だけ記録する。Rust 検証・実機計測は未実施。
[設計書 §1・§3](ui-sync-853-plan.md) を参照。

## Shell 貼り付けの常駐 STA（§1.859、実装・検証待ち）

App は `ShellPasteService` 一つと実行中要求一つを持つ。3 入口は `start_shell_paste` に揃え、
読み取りだけの拒否判定を済ませてから本への追加の追従変更を受付し、現在の実フォルダの選択要求だけを作る。
初回投入で起こす `shell-paste` thread は `OleInitialize` を一度行い、channel と event、
`MsgWaitForMultipleObjects` / メッセージポンプで要求と COM を扱う。bind → query → `InvokeCommand` をここで行い、
呼び出し後も thread を生かして OLE proxy を保つ。UI は初期化を待たず、終了時も join しない。
クリップボードの読み取り・照合はせず、Shell が実行する時点の内容を使う。

貼り付け中の二重投入、整理・D&D 転送の投入を断る。Ctrl+V と一覧メニューは整理の実行中も従来どおり受け付ける。
ファイルの切り取り・コピーは共通入口の先頭で、書き込みの予約と `begin_local_write` より前に断る。
完了受信は root の `poll_file_organize` の隣、early return 前で行い、修飾キーを OS に合わせる。
完了は動詞の呼び出しの完了であり、転送の完了は Shell が管理する。
bind の `CreateViewObject(hwnd)` と `CMINVOKECOMMANDINFO.hwnd` には main HWND を渡す。
通常は画面を閉じると Windows が owner へ activation を返すはずだが、サブ PC 担当の Claude の
perf ログ (master 38e8e43c5 の build-dev) では戻り時も `focused:false` で、約 0.9 秒
(2 回とも 890〜897 ms) 戻らなかった。理由は未特定で、R3-3 は未修正。
候補は (a) Shell の進捗窓が残る、(b) main がまだ disabled、(c) その他。

前面の強制返却は独立レビュー (別担当、GPT-6.1 Sol / xhigh、利用者から共有された REJECT) の
P2-1 (root owner が main でも操作の由来を示さず、native 動画の全画面窓等から奪い得る) と
P2-2 (呼び出しの戻りは Shell UI 終了・転送完了の証拠ではない) を受けて削除した。
`0a065beed` の process/thread/NULL 判定、`e0036a17a` の開始時の前面と root owner を加えた判定は
試して外した案で、現行経路に `SetForegroundWindow`・設定 API・復帰判定は無い。
サブ PC の再確認で下記の診断から (a)(b)(c) を判別してから構造的な直し方を決める。

perf 有効時だけ、本物の `invoke_canonical_verb` の `before_invoke` で開始時の前面が main かを読み、
`after_invoke` で戻り直後の読み取り専用診断を worker から一行の `shell_paste/foreground_after_invoke` に出す。
後者は呼び出しの成功・失敗どちらでも、エラーの整形・計測出力・menu 破棄より前に行う。
値は `started_from_main`、前面と root owner のクラス名 (`foreground_class`・`root_owner_class`)、
根が main か (`root_owner_is_main`)、`IsWindowVisible(fg)` (`foreground_visible`)、
`IsWindowEnabled(main)` (`main_enabled`)、同じ process/thread か (`same_process`・`same_thread`)、
前面 NULL か (`foreground_is_null`)。NULL の process/thread 比較は null。
perf 無効時は前面を問い合わせず、bind/query の失敗で未呼び出しなら前後の callback と診断 event は無い。
テストは実処理と共有する bind/query helper と `InvokeCommand` closure の最小 seam を通し、
前後一回ずつの順序と未呼び出し時の callback 不在を検査する (追加後のテスト実行は未実施)。

`ShellPasteCompletion` は呼び出し結果のみ。`PostOperationSelection` の番号は共通受付で発行し、
失敗時は一致する要求だけを取り下げる。後の新規フォルダ・別操作の選択要求は取り下げない。
`shell_paste/submit` の `origin`、`shell_paste/end` の `origin`・`ms`・`outcome` は perf 有効時だけ記録する。
end の `focus_return` は削除。R3-2 の outcome は typed enum の `invoked|failed|start_failed|disconnected` を維持する。
`invoked` は呼び出し成功だけで転送の成否・中止を含まない。Shell の paste 動詞からは中止を取得できず、
`IFileOperation` への置換は行わない。通常の呼び出し失敗はログ、開始失敗・切断はログと通知で終端する。
詳細は [設計書 §2・§5.13](ui-sync-853-plan.md)。今回のコンパイル・Rust テスト・独立レビュー・実機確認は未実施。

## 一括エクスポートの透かし（§1.362 段 B、検証待ち）

`ctrl-e-batch-export` worker は開始時に透かしのフォントまたはロゴを 1 回読む。
素材の読み込みに失敗した場合は全項目を同じ理由で失敗にし、出力を作らない。
画像の縮小結果は直前の寸法について 1 件だけ保持し、リサイズ後に straight RGBA へ合成して保存する。
ダイアログの `logo_check` はパスと `Pending(Receiver)` / Found / Missing / Unsupported の組を 1 つ持つ。
存在確認だけを短命 `export-logo-check` スレッドの metadata 1 回で行い、専用 channel で結果を返す。
確認の開始ごとに receiver を置き換え、閉じると破棄する。スレッドの join や UI の待機はしない。
worker は最後に実際の画像を読み、事前確認後の削除も全件失敗として扱う。

## フォルダ変更中の囲い（§1.858 B、段1・検証待ち）

`mutation_fence` はプロセス共通の登録簿を持つ。移動・名前の変更・削除の worker が、
実フォルダの配下を `begin` で登録し、`PerformOperations` と中断照会が戻るまで guard を持つ。
移動の検証で得た種類を実行まで引き継ぎ、ボリューム照合でコピーになった要求は囲わない。
名前の変更・削除の種類確認も worker 上で行う。ファイル自身とコピーは対象外。

登録簿の lock を離してから ZIP の目次キャッシュを退役させ、PDF pool の queue lock 内で
該当文書を保持する worker へ解放を予約する。PDF の ACK は操作の worker が総5秒まで待つ。
未初期化 pool は何もせず、期限切れ・切断はログを残して Shell へ進む。
同時に複数の囲いを持てて、guard の破棄は自分の登録だけを外す。

ZIP はキャッシュへの挿入時、PDF は OPEN 応答の採用時に囲いを確認する。
PDF の解放は worker 別 FIFO に入り、実行中 job の終了後、次の文書 job より先に処理する。
EPUB 削除の解放も同じ FIFO を使い、既存の gate と ACK の意味は保つ。
通常の読取要求の受付・実行・待ち行列は止めない。
再生・別窓・監視・短い読み込みの寿命は変えない。
詳細と未確認事項は [設計書 §13](grid-folder-drop-and-handle-release-plan.md#13-実装の記録-段-1)。

## 代表表紙の標本読み取りと中断（§1.778）

直接読むRAR/CBRの自動切り出しも既存thumbnail heavy I/O workerの1仕事で完了させる。
ZIPと共通の候補選択後、一覧サイズから最大8枚・1枚32MiB・合計64MiBの読む集合を先に決め、1回のprocessing走査で対象だけ展開する。
各entryでcancelを検査し、別jobでの後追い判定・要求抑止・再試行・待機状態は追加しない。
低位のZIP entry／画像folder open/read／unrar／判定decode／PDF PageSizes/renderは、データ破損とCancelled/ReadFailedを型で区別して上へ運ぶ。
Cancelledは既存取消完了へ、ReadFailedは今回用の切らないSourcePixelsから非保存Finalizedへ通し、catalogへ中断を固定しない。
PDFのHarvestOnCancelは完了済みの結果を保つ。範囲画面の準備threadと評価器も同じsamplerを使い、UIへI/Oを持ち込まない。
詳細・キー・互換・測定は [表紙計画§30](cover-crop-plan.md) を参照。

## 静止画 scaler の先行作成（§1.776 案 B-B）

App 所有の device 単位 `ScalerPipelineStore` が、不変な NIS / Anime4K パイプラインを共有する。
通常 UI の初回 present 後、root の1か所でメモリ上の preset・場所別標準を一度だけ判定する。
対象の種類ごとに低優先度の `miv-scaler-prebuild-<kind>` を最大1本起動する。
開始済みは種類ごとの Once、作成状態は `OnceLock<Option<Arc<…>>>` だけで表す。
設定変更、個別ページ設定、timer は起動契機にしない。

worker は device clone と store の Arc を保持し、renderer / App mutex は取得しない。
Validation・Internal・OutOfMemory の scope を同じスレッドで push し、逆順ですべて pop 後に結果を集約する。
失敗は None とログ、panic は未初期化のまま。どちらも背景 retry は行わない。
終了時に join せず、作成中は device clone が寿命を保つ。
全画面が先行作成中に来た場合だけ、利用者の指定どおり `get_or_init` で残りを待つ。
未着手・失敗時は従来と同じ直接作成で context の単一 slot を埋める。
出力 texture・uniform・bind group・cache entry は context 固有のまま、store は park / swap に含めない。
詳細と終端表は [表示パイプライン §2.4.1](display-pipeline.md#241-フルスクリーン静止画の-gpu-lanczos3-縮小標準拡大と選択式拡大)。

## 一覧 catalog の控えと先頭ページの書き戻し（§1.800 S1）

通常一覧は catalog を開いたときに `load_all` せず、空の `cache_map` で始める。
控えはこの一覧で保存・seed した行を保持し、未登録は DB の不在を意味しない。
Fixed worker も未ヒットの鍵を非退役 catalog から読むが、DB hit を控えへ登録しない。
Parent の観測・stamp 変換後の登録、collection の遅延所有、retired CacheOnly の読取継続は従来どおり。
合成一覧の準備済みの写しと、未準備の合成一覧（★一覧など）の UI `load_all` を維持する。
どちらも旧合成DBの行を控えから読め、初期縦横比の見本探索を行う。数行のドライブ一覧も従来どおり。

仮想フォルダ→動画ピンの seed は pool 起動前の UI の順序を保つ。完全な控えの代わりに
仮想先頭ページの存在、動画 seed の一致／削除を保存先 DB の鍵1件で照合する。
metadata のピン更新 worker は DB の行名から旧 variant の削除候補を得る。

PDF/ZIP の親との対応は context 所有の Box に保持し、pool 要求の共通付加処理で
source・鍵・items 世代・idx が一致した要求にだけ渡す。色フィルタ、独立プレビュー、Remote は対象外。
worker が元から生成した先頭ページの保存（省略を含む）後、Finalized 前に、開いた時点の
親 stamp と現在の stat が一致する場合だけ、要求 stamp の仮想 catalog 行を親へ写す。
RAW 現像継続も同じ対応を運ぶ。cache hit では写さず、再生成時は毎回写す。
context swap は対応を移し、一覧の置き換えは破棄する。永続 schema・鍵・保存内容は変えない。
採用設計・表紙失効との順序は [案 S1 §4S](book-close-lag-800-plan.md) を参照。

## 外部openの採用区分（§1.767、依頼50 B）

既存startup ownerが新規main採用／既存C継続を確定し、`MainListNavigation`から返された正本hydrationへ、
またsidecar exact request・composition・required／列挙reopenへ同じtyped値を運ぶ。
`Navigation`や要求処理の`Continuation` stageだけでviewerの由来を判定しない。
採用可能なrowが決まってから新規mainだけが通常gridのhandoffを一度通す。modal解除にcleanupを足さず、
既存の最後の1件保留から同じ採用へ戻す。PDF warmの即時行採用、既存worker／非同期待機は維持する。
明示leafは同じsidecar ownerのauto-folder page-choiceを置換し、二つの完了から別々にviewerを公開しない。
区分の確定・移譲箇所は[依頼50調査書 §3.3](depth-parallax-realmachine50-investigation.md#33-非active化と同型入口の監査)を参照。
## ローカル文字起こしの transport・作成・表示（T1 区切り3）

`ai::asr_worker` は `mimageviewer-vlm.exe --asr-serve` を Job Object 内で起動する。
VLM と共有するのは executable の取り出し、framing、子の起動と GPU 列挙だけで、
モデル・pipe・状態・停止権は各プロセスに所属する。GPU の使用可否は役割ごとに判定する。
ASR は software adapter を除いた最大専用メモリの GPU を選び、専用メモリ0も残す。
選択したLUIDをloadへ送り、workerは最新の列挙へLUIDで照合する。応答のLUIDも要求と照合し、
列挙順が変わっても選択したGPUのidentityを維持する。

`AsrWorkerClient::start` 後に kill handle を公開し、worker thread で hello/load を行う。
`split` 後の `AsrInput` は抽出 thread が begin/PCM/end を書き、`AsrOutput` は別 thread が
begin/progress/window/end を読む。PCM は1枠1MiBまで、結果の読み取り queue は容量1。
一方の endpoint の Drop または KillHandle でプロセスを止め、相手の pipe 待ちも解く。
モデルは複数の begin/end で保持する。中止命令、再起動、再試行、UI thread の待ちは追加しない。
採用するtoken本文の復元不能なUTF-8はworkerがその断片だけ捨て、不一致byteを再評価する。
正常な区間またぎの持越しは維持し、窓末尾の未完断片は捨てる。WindowとEndは捨てたbyte数・
断片数を持ち、clientは窓の合計と終端を照合する。作成workerが入力ごとにperfとログへ出し、DBには保存しない。
入力単位の失敗応答や読み捨て状態は持たない。抽出失敗時は本体が途中でendを送り、
返った窓を捨てれば同じモデルで次のbeginへ進める。
入力側の全sample数と終端durationも照合する。壊れたwireやGPU・モデル失敗は致命的なまま。
Appの単一 `TranscriptJob` が待ち行列とRunning/Stoppingを所有し、実行役には1件ずつ渡す。
中止は受付を閉じ、取消の印とkillを即時に伝える。保存commit済みのItemDoneとFinishedは
中止後も採用し、Finishedまではownerを解放しない。説明文ジョブとは別process・別状態で動く。
UIのイベント採用は1pass最大64件。上限まで処理してownerが残る場合だけ次passを予約し、
大量のProgressの後ろにある保存・終了通知も処理する。空queueと終端では追加予約しない。
モデル案内と削除の全phaseだけをmodalにし、長い作成と取得の進捗はmodelessで閲覧を止めない。

`transcript_job_worker` はprobe・署名・DB参照と保存を所有する。同じ入力のPCM抽出・pipe書込みは
scoped thread、窓の受信・後処理は実行役で並行する。joinするのは背景の実行役だけで、UIでは待たない。
FFmpegは既存のdecoder-open・音声一覧と選択関数を共用する。自身のInputから作る `MediaTimeline` が
音声PTSをメディア時刻へ変換し、`aresample=async=1:first_pts=0` で0からの先頭遅延を無音で埋め、
負のsampleを捨てる。正の開始時刻を持つMKVは原点0のためその先頭遅延を保持する。tempfileは作らない。
保存は `BEGIN IMMEDIATE` 内で署名を取り直してから行う。失敗で既存okを上書きしない。

`transcript.db` のtriggerがrev・indexed・削除印を管理する。STORESの表示cache記述から
説明文/文字起こしの失効印を作り、metadata転送も同じ完了採用点へ渡す。
App共通の `TranscriptDisplayCache` がこの印で失効する。遅延起動する単一readerが短いread-only SELECTとstatを行い、
rootはtry_recvとepoch/要求世代の照合だけを行う。clear/invalidate後は旧Arcを外してLoadingを配信する。
読み取り表示の再入場refreshだけでは既存値を消さず、兄弟panelの本文を維持する。cacheは32entry上限、joinはしない。
共通snapshotは保存本文、job所属、applied track、作成日をまとめる。区間・再生位置・seekは同じメディア時刻で、
snapshotに原点や原点待ちの状態は持たせない。
nativeのlatest-value commandはmarker同期から独立し、同じ値なら再送しない。
source swapで空にし、F12のrender core再生成ではsource側のsnapshotを復元する。
musicは同じbuilderとrendererを使い、panelの一時状態をnativeと共有しない。索引への反映はT2で接続する。
仕様は [ASR計画 §4〜6](local-asr-transcript-plan.md)、検証記録は
[区切り1](local-asr-t1-chunk1-report.md)・[区切り2](local-asr-t1-chunk2-report.md)・[区切り3](local-asr-t1-chunk3-report.md) を参照。

## 3D 写真の書き出し worker（2026-11-07、段 C）

`DepthExportWorkers::spawn_typed<T>` は進捗と `Finished(Result<T, String>)` / `Cancelled` を
同一の要求channelへ順に送る。型にかかわらず同じprocess ownerのworker一覧へ登録し、
受付・retire・終了時joinの所有関係を共有する。従来の `spawn` / `spawn_publishing` は
worker上で公開後のサイズを取得して `DepthExportSummary` を返すadapterで、UIの結果型は変えない。
パラパラ再生は `anim_export::encode_with_workers` へステップ→RGBAと並行数を渡す。
8ステップの受付上限、順序付き消費、子workerの取消とscope joinは切り出し前と同じ。
画像結合のworkerは `export_material` にPDF注釈準備・出力許可確認・decode/合成を委ね、
同じ編集snapshotとAI着色export leaseを下見から保存まで保持する。resolverのPDF認証取得の
差し替えはUIでsnapshotを捕捉する既存位置のままで、同期I/Oの呼び出しは増やさない。

`depth_export.rs` はモーダル操作ごとに `depth-export` thread を1本作る。App の単一
`depth_export::Operation` が設定画面→実行中→終端表示を所有し、表示素材・設定・回転・UV・
寸法・下地を凍結する。Remote の local-modal lease は設定画面を開く前に取得し、終端表示を
閉じるまで保持する。共通 modal と document-open admission の両方で割込みを止めるため、
navigation / supersession / rollback の組合せを追加しない。
パネルのクリックはframe内の意図とし、描画後の素材・ページ・一覧世代を照合して受付する。
保存時は最新のReady素材と描画snapshotを一組で捕捉し、設定画面中のresizeや背景の素材更新を
旧snapshotと混ぜない。ナビゲーションの共通受付はmanual／slideshowとも停止し、
main が所有するときの OS close は従来どおり取消へ通す。main 以外の独立 context が所有するときは、
modal の間だけ所有窓の OS close を拒否し、通常の body を描く表示先を保持する
([3D 写真設計](depth-parallax-plan.md) §6.4.3)。

worker は凍結した色・深度 Arc だけを読み、画面と同じ WGSL を専用 pipeline / uniform /
bind group で不透明な `Rgba8Unorm` へ描く。GPU submit / map / `poll(Wait)`、GIF/APNG の
量子化・圧縮、H.264/BT.709 変換・mux、ファイル I/O はすべて worker に置く。
フレームごとの進行と終端を要求専用 channel へ送り、その都度poll ownerのROOTを repaint する。
UI は非blockingで drain し、書き出し中の自動運動による連続 repaint は止める。

取消ボタン・進行窓×は cancel を立て、worker の一時ファイル回収後の終端まで操作 owner を
保持する。`DepthExportJob::Drop` も cancel を立て、UI では join しない。全形式で
`mvexport::PartialOutput` を使い、完了時だけ rename、取消・失敗・未完了 Drop で回収する。
正常終了時の回収権限は `run_native` 外の `DepthExportProcessOwner` が持つ。
App は受付clientだけを保持し、`on_exit` と App の Drop は受付停止・cancelのみ行う。
spawnとhandle登録を同じ短いmutex区間で行い、終了のdrainと競合しても取りこぼさない。
`finish_run_native` の既存cleanup先頭でhandleをlock外へ取り出してjoinするため、
UI receiverが先に破棄されても `PartialOutput` の回収までプロセスは終了しない。
完了済みthread handleは次の受付で待たずに破棄し、UIでjoinするreaperや終了deadlineは足さない。
失敗はログと通知のみで、自動 retry や途中状態の復元は追加しない。

## 3D 写真の bounded readback と要求所有（2026-11-07、段 B 実装・独立レビュー中）

context 所有の `DepthViewState` は `WaitingForStableTexture / ReadingBack / Estimating / Ready / Failed`
の一つを所有する。GPU は表示 source の色を blit し、504×504と長辺最大1536の二つだけを
map する。`map_async` の完了 channel と `PollType::Poll` を使い、UI で `poll(Wait)`・join・sleepしない。
読み戻し待ちの owning viewport は可視時に repaint を要求する。完了後は既存の
`depth-estimation` worker の最新 slot へ渡し、worker が要求元 viewport を起こす。

要求は context / request ID / TextureId / cancel に相関し、結果も同じ所有者で照合する。
source 切替・OFF・presentation変更・Dropは receiver/cancel と自分の GPU slot を退役する。
独立 context への表示所有の移動が成功して main の全画面が live pass を失うときも、main を mount して
同じ終了経路を通す。main 由来の Checking / Confirm の ModeEntry はその境界で失効させるが、
モデル確認 worker 自体と Preferences 由来の案内は維持する。埋め込み main と通常更新・scoped mount は終了しない
([3D 設計 §6.4.4](depth-parallax-plan.md))。
兄弟 context の状態・cache・要求を変更しない。現在色と4件の深度 LRU を所有し、
色・深度・readback buffer は既存 VRAM 会計へ渡す。推論は共有 AI runtime の直列契約を維持する。
状態・入口・実装レビューと検証結果の正本は [3D 設計 §10](depth-parallax-plan.md#10-実装の段階-codex-への委任単位)。

ランダム再生 (§1.1198) の `SlideshowShuffle` は再生中の viewer context が所有する。
派生列を既存のナビゲーション・先読みへ共有し、独立した worker / queue / 完了待ちは追加しない。
次の巡の `ShuffleRound` は既存の移動要求に運び、成立時に現セッションの種を照合して採用する。
並べ替えた列の利用者停止では、全画面内の未着地ページ移動を既存ownerから取り消す。退役だけでは移動を取り消さず、外側の移動の保持・継続を残す。park / fork / mount の所有契約は
[設計 §3](slideshow-shuffle-plan.md#3-context-と寿命) に従い、兄弟 context を失効しない。

3Dスライドショーの `DepthNextSlot` も同じcontextの `DepthViewState` が1件だけ所有する。
現ページの処理と素材照合を済ませてから次の要求を出し、現ページの新しい要求を優先する。
完了結果は既存LRUへ入れ、同じ送り先・素材key・未取消の要求だけを着地へ引き継ぐ。
停止・3D終了では枠のDropで取り消し、兄弟contextは変更しない。進行中の既存producerだけを
待つread-only分類と共通登録予算、所有描画後だけのタイマー評価は [§1.771](depth-slideshow-plan.md) に従う。

## AI タグ付け・AI 説明文のフォルダ対象（§1.978、実装済み）

今回のビルド・テスト・fmt・PNG 生成・目視・実機確認は未実施。[正本 §10](auto-tag-folder-978-plan.md#10-実装と-runner-への引継ぎ-2026-12-03) に引き継ぐ。

`app/folder_targets.rs` の `FolderTargetRequest` を App の `Option<Box<...>>` が 1 つだけ所有し、
`FolderTargetPurpose::AutoTag / Caption` と `FolderTargetState::Counting / Confirm` で入口・文言・渡し先を表す。
本棚の場所の解決、共通 walker と `classify_snapshot_directory` による走査・本の判定、直接対象との結合・重複除去は worker に置く。
UI は進捗と凍結済みの対象を poll し、数える間と確認中は共通 modal でほかの要求・移動・設定変更を遮断する。
キャンセル・終了・owner の Drop では取消を立てて受信口を捨て、UI は join しない。既存の作成ジョブは独立して続ける。
確認後は既存の受付を再確認して渡し、説明文のモデル準備完了時にも Remote 操作権を確かめる。

削除の集計 worker は、フォルダ自身と区切り付き前方一致に当たる DB の実キーを重複除去して返す。
その集合を既存の件数集計・確認・削除・変更通知へ渡し、子の削除件数と表示失効を一致させる。
自動タグの実削除は既存のタグ writer FIFO、説明文は既存の削除 worker・索引通知を使う。
進捗窓は既存ジョブの表示だけで、閉じても作業を止めず、再表示と10件以降の実測 ETA は永続化しない。
詳細と未実施の受入条件は [正本 §3〜§5](auto-tag-folder-978-plan.md#3-設計)。

## AI 説明文の削除（§1.730）

App の `caption_delete` が Counting / Confirm / Deleting を単独所有し、全 phase を同じ可視 modal にする。
集計 worker は read-only でキーと ok/failed 件数を返し、取消時は rx と状態を捨てて遅い結果を採用しない。
クリックで確認後、削除 worker が既存 DB の単一 `BEGIN IMMEDIATE` で削除し、その間は閉じられない。
完了は repaint と root の非blocking poll で採用する。UI で DB I/O や join はせず、作成との排他も維持する。
commit 後は既存の索引通知・表示 cache 全消去、失敗はログと通知だけを使う。[計画 §6.8](local-vlm-caption-plan.md)。

## 本棚順の単一writer（§1.683）

一覧・本の操作・順保存は既存の製本pending受信口を共有する。`app/book_shelf`は送信済みmode/identity列と最新表示snapshotを分け、一件の書込が終わって異なる最新値があれば一件だけ送る。古い成功はtokenだけ進め、表示は戻さない。ShelfOrderの受信・後続送信・lease解放・終了再開はroot close受理後の共通logic serviceが所有し、LogicOnlyでも進む。他の本結果の表示採用はFull側に残す。管理closeはownerを破棄せず、通常終了は受理済みbatchの終端を既存root lifecycleへ非同期接続する。最初の順操作は既存製本・Shell操作・未完了openと排他し、Remote local modal leaseをbatch終端まで保持する。作成/新規本へのAppend/管理改名/削除/transferは同じworkerで順を保守して完成snapshotを返す。既存本Appendは追加先だけを処理し件数差分を採用する。新規Appendの事前観測は直下名と順序tokenだけで、ページ数は列挙しない。全結果はroot/選択epochで採用し、Listは要求revisionも照合する。root切替は旧List受信口とその番号continuationだけを退役し、捕捉済みmutation workerは保持する。[設計](book-order-plan.md)。

## 前回終了の単一 writerと現役AI失敗の通知（§1.482 段A〜D）

`previous_run_diagnostics::GuiRunDiagnostics` は first admission 後に専用 worker を開始し、前回資料を読む→今回 Running を保存→main の終端を保存、の順序を所有する。AI等の実活動中だけ約1秒を目標にcheckpointを保存し、idleは周期起床なしでparkする。UI/App Drop では clean にせず、main 最終境界で共通2秒deadlineの残りだけを使う。結果と通知本文を返した `finish_run_native` の後、main が共通ログ・診断終端の保存を済ませてから native MessageBox を出す。初期化中の終了要求も同じ writer が直列化し、無期限 join/再試行/AI 完了待ちは追加しない。診断 lease の保有中は別 writer が資料を上書きしない。詳細は [確定設計](ai-crash-655-investigation.md#確定設計-2026-10-30)。

段Cでは、このworkerが前回identityに相関するnative例外をrotationより先に確保し、今回のpanic/native sinkを事前openする。panic hookの前段は固定buffer・単発raw書込み・再入skip・上限付きの別sinkで固定分類だけを残す。既存詳細ログには元本文を保持する。root device生成直後のcallbackは、そのdevice専用の理由atomicへ最初の異常をCASするだけであり、I/O・clock・wake・lock・wgpu再入を行わない。workerが活動中の採取時、既存root maintenanceからの起床時、終端時にlatchを読み、worker観測時刻を付けて別の上限付きファイルへ一度だけ保存する。即死して読む前なら記録できず、常駐監視や回復処理は追加しない。first-chance/捕捉panicも観測されるため、clean記録を覆したり終了原因と断定したりしない。

panic sinkの公開前に、今回のRunningとcurrent参照を保存する。公開後から初期化完了までのpanicも次回の参照から読める。checkpointとpanicは同じ初期QPC ticks/frequencyを保持し、準備時の時計対応付けや採取間の遅延加算を行わない。新しい同期I/O・gate待機・再試行をUIへ追加しない（初期化gateは限定libtest子processだけ）。

§1.1448 では Windows の終了を受けた印を `SessionEndingHandle` で共有し、writer を起こす。
実行中の状態判定は従来どおり `RUNNING` とし、writer は印を `SessionEnding` として直ちに保存する。
`ABANDONED` でも未保存の印を書いてから終わり、main の `ReturnedOk` / `ReturnedError` が通常どおり終端を上書きする。
次回起動で `SessionEnding` のままなら、同じ実行の panic または native 例外が、印の時刻以降に記録されている場合に前回終了の通知を出す。

段Dは既存final AIの結果採用境界だけに通知を追加する。enqueue時のDisplay/Prefetch用途と寸法をpendingが保持し、remove/Dropより前にjob ID・取消・現在のページ/世代/item/keyを確認する。有効なDisplay Failedの失敗key初回登録だけが所有contextのError feedbackを出す。retained orphan/先読み/別contextへの配送・既存の失敗key寿命・cancel/再試行方針は維持する。自由文は詳細ログのみに保持し、固定分類/既知の数値statusから作った本文をhoverと明示コピーへ渡す。actionに不変context IDを付けて別contextでの描画/コピーを防ぎ、新しいmodal、I/O、worker待ちや終了印への書込みは追加しない。

## 本の列生成の共通境界（§1.242 G1）

`app/book_materialization`は既存のsource準備結果からZIP/PDF/EPUB/folder行を投影する。
folder rating lookupは従来の準備worker経路を保ち、新しい列挙・待機・UI-thread I/Oは追加しない。
cached documentの早期adoption、password/EPUB取消、policy/generationによるstale reply拒否は
既存request ownerが担う。raw ZIP manifestと採用済みpolicyの表示列を混同しない。

完成itemsと`ProjectionRecipe`を同じ採用境界で公開し、以後は同じViewerContextBundleで所有する。
構成投影の回転入力は同じworkerで新itemsのindexへ準備する。UI採用はidentityでlive回転を移し、
新items・回転・binding・着地・facetを揃えてからpending targetの提示許可を生成する。
採用済みのページキー別回転入力はmemoのcold時にも使い、同期DB fallbackを構成表示へ持ち込まない。
回転失効は既存projection準備へ戻し、準備中の旧入力をlive memoへ書き戻さない。
固定snapshotは元一覧と固定一覧それぞれのrecipeを保存し、子の物理本を離れた復帰で対応する
保存列と同時に戻す。Smart rootも既存準備済みrootの復帰境界でExtractedResultを採用する。
read-only mount/fork/closeから兄弟のgeneration/queue/cancel/cacheを変更しない。
A2のmode切替は既存表示owner内のsession操作であり、新しいworker/store/失効通知は持たない。
連結方式（flow）はA2のpairing初期化と分離し、各入口の従来の採用規則を維持する。タグ・お気に入り・評価・サブ展開・Smart新規rootは既存の保存flow（旧Vertical表現を含む）または従来の分類に対応するdefaults（通常はNON_BOOKのPaged）を採用し、GlobalSearch・Smart保存root復帰・Collection root・固定snapshotの直接列差し替えは既存flowを維持する。単ページ化・再openだけを理由にflowを変更せず、連結読みの操作を維持する。旧Vertical mode行はflow列に別値が残っていても従来どおり縦連結へ復元し、旧行は変更しない。
元の本の列を保存する既存SnapshotStateは閲覧状態（mode/方向/flow/shift index/補助設定）も
一緒に保持し、固定解除の同じadoption内で復元する。BSで固定列へ戻る場合はA2のまま。
検索のback/BS・履歴の本への復帰は既存Book設定adoption、F12はcontext内snapshot/bundle、
Remoteは本の通常responseから復元し、A2のSingle/一時Spreadを本へ保存しない。



「どの処理がどのスレッド/プロセスで走るか」「どうやってキャンセルするか」「キャッシュ競合をどう避けるか」
の一覧。並列処理を追加・変更するときの設計テンプレートとして使う。

比較元画像ホールド（§1.79）は加工版と同じ単一 worker owner を使う。
`ComparePreparationState::PreparingOriginal { pair, pending }` は加工版 pair を描画可能なまま
元画像の再標本化・crop・回転・配置を worker で行う。完成状態だけを pair 内へ保持し、
全失効経路の `invalidate()` が pending を `Draining` へ移す。回収前に次の比較 worker を開始しない。
キー解放や PinnedNormal 非表示は worker を取り消さず、完成結果を同じ pair へ採用する。
元画素補充には既存の MaterialOnly ロードを使い、完成加工版を失効させない。
失敗はログ・通知1回で閉じ、同じ pair では再試行しない。詳細は [表示パイプライン](display-pipeline.md)。

---

## 紙めくりの入力leaseとpresentation素材（D2、2026-10-16）

§1.165 B1（2026-10-21、実装・自動検証済み・独立レビュー受入可・ClaudeCode の隔離環境で実アプリ確認済み、利用者の実機確認は未）は編集 preview の既存 worker が
切り出し前 raster と実 `pixel_bounds` から生成由来を作り、WebP 参照と同じ DB upsert で保存する。
released v6 の nullable coverage migration では旧行を保持する。crop DB の更新と preview Delete
の間を新しい待機や共有 transaction で同期させず、preview 自身の generation-time metadata を
thumbnail 応答／CPU 下地／既存 paint・presentation resource に継承する。
PDF page-box は既知の cache 値を coverage と独立の nullable layout 列へ同時保存し、preview hit
から復元する。通常画像／旧行は `None`。早期 preview のために追加の PDF IPC／待機は入れない。
読み込み側は現在 crop から範囲を再構成せず、旧 Unknown の表示可否だけを共通 typed policy で解く。
metadata は nullable `metadata_content_hash` により対応する WebP 生成物へ束縛する。
worker は cached_path の hash が不一致／束縛なしなら Unknown／layout None として読み、
旧 writer が新列を残して画像を上書きしても古い由来を採用しない。UI thread に I/O を追加しない。
thumbnailのworker受理では、source寸法・coverageと共通GPU clamp規則から不変の表示基準を
確定しLoadedへ保持する。派生workerのpending／結果、CPU下地、通過素材も実入力ownerの
`MaterialDisplayBasis` を継承する。selectorは素材のまま返し、保持後の退去でidxから寸法を
引き直さない。現在cropのUnknown利用許可は選択時に判定し、受理値へ固定しない。
旧catalog行の通常thumbnailでsource寸法が省略されている場合は、指定倍率も既存のsampler契約で
受理する。RAW旧行は受理済みRawInfoを使い、thumbnail先着時もRawInfo／preview受理境界で
live descriptorを再受理する。PDFと共通のpublish処理で、その変更に依存する通過素材だけを退役する。

snapshot capture・保持・再描画も同じ resource と由来を保持する。mount／park／promote の所有移譲、
context の要求世代／取消／channel、兄弟 context の cache は既存 owner のままである。
追加の idx map、全 context reset、失効 ACK 待機、専用 worker は作らない。まれな DB／保存失敗は
既定の割り切り（ログ＋既存通知・単純な作り直し）とする。幾何・互換契約は
[表示パイプライン §1.3.1／§2.1.1](display-pipeline.md#131-非破壊編集プレビューキャッシュ) を参照。

画像producerと通常GPU prepareの実行配置は従来どおりで、演出用workerや待機queueを作らない。
安定viewでは既存bindと共有するview比較と通常cache keyでNativeの需要一致を確認して出力を再利用する。
品質publication後の新sourceのresampleは従来どおりthaw後に始め、view/key変更時は通常prepareへ進む。
需要は保持transform・寸法で導出し、source再pinや追加の待機状態を作らない（plan §27.11.1）。
source不在でも同じview/key/coverage判定を通し、不成立は既存thumbnail/loadingへ戻す。
元画像等の表示modeも通常selectorと共有し、候補切れは既存no_page退役で終える（plan §27.11.4）。
resident-only acceptの一時Normal入力leaseは、通常prepareの生成・submit後に描画素材へ置き換える。
Native素材は`Arc<LanczosOutput>`の登録leaseだけを保持し、source handle/CPU pixelsを演出durationへ持ち越さない。
source自体を描くManagedは実ハンドルとmip policyを保持する。native IDだけの寿命代用はしない。
同じ素材をFlat/Turning/Completingと採用済みready/navigatorへ渡し、in-flight paint callbackが最終batchまで保持する。
receiptは実提出unitの内容bindingを値で持ち、遅延readyの内容変更をsource cacheに依存せず拒否する。
ON由来のOFF-Completingも同じ素材handoffを維持し、通常OFFではbinding snapshotを作らない。
取消/close/入力supersessionは既存contextの状態を退役させ、残るbatchのleaseだけが最後に解放される。
通常resident会計はcontext registryのmounted/at-rest/parked cacheを共通walkerで読むため、
presentationからsource参照を外しても兄弟の通常source会計は消えない。共有TextureIdは全体で重複排除する。
D2単独では通常OFF fast pathとaccepted_at clockを維持した。次版D4はONのTurning内だけを
AwaitingAcceptedOutput / Runningへ分離し、operation固有submission ledgerから初回採用curlの時刻を一回渡す。
output hookはoperation/destinationと既存終端を照合し、取消/close後に開始を復活させない。
準備待ち、専用tick/worker/queue、UI同期I/Oは追加しない。OFF・slideshow等の既存timerを維持する。
素材所有は[page-turn計画 §27.11](page-turn-animation-plan.md)、時計と検証は同§27.12を正本とする。

D3-1（2026-10-18）は既存 final-effect の receiver と context-local cache のまま、
`collect_final_prepare_results` と `adopt_final_prepare_results_before_lookup` に分離する。
採用可能な既存結果は呼出し内の一時 Vec で移譲し、未 admit の legacy rendition 仕事は元の receiver に残す。
この段階では新しい CpuReady owner・permit・容量予約・投機 worker は作らなかった。

D3-2 は同じ pending を `Computing | CpuReady` に拡張する。新 D3 の worker は App 共通の
実行 permit（1件）と出力予約（context 1 unit／全体2 unit／1GiB）を同時に取得してから開始する。
取消・receiver 除去・同期 takeover でも permit は実終了まで保持し、出力予約は channel と結果へ追随する。
返却は同じ資源 owner に登録した既存 service 宛先を非 blocking repaint で起こす。新しい要求 queue や heartbeat はない。
CPU-ready の採用は selector を呼ばず、要求時 identity と世代を照合して既存 final cache へ move する。
既存 legacy 表示/先読みの要求範囲と通常登録は維持し、これらを含む全 CPU 仕事が1件になるとは主張しない。
park は開始済み final-effect を保持し、新しい D3 開始を止める。詳細は [D3計画](page-turn-animation-plan.md) §27.17.13。

§28 段階 A（2026-10-28）は既存 D3 owner の入力を `AfterAi / ResidentEdited / Unedited` に分ける。
ResidentEdited は必要な全編集を反映済みの exact な最上位累積段だけを受け付け、下位 cache の
再生成を要求しない。全開始経路で現在入力の erase/local/conceal producer（受信済み未採用の
ready を含む）が無いことを確認し、待つ頁は continue して相方の準備を進める。
local/conceal の現在入力判定は採用側と共有する純粋 helper を使う。Next/Previous は同じ解決を使い、
要求 key と source_size は開始時に固定する。新しい stage producer・queue・pending は追加しない。
この段階に残った後発local寸法正規化による同key失効は、下記段階Bの一括公開・正規化採用境界で扱う。
入力・permission の再開・実表示復帰は selector 非依存の共通 service を通るが、単なる context mount は通さない。
app 共通 GPU 登録枠は ROOT の cumulative frame を使い、viewport/context swap/discard retry では返却しない。
通常 source/edit 登録を記録する基盤と実 TextureOptions による投機 admission を用い、D3-2 の CpuReady 登録で本番の投機 claim を行う。

D3-4(b) の Native 候補は既存 App 共通 frame owner に当該 pass の値だけを置く。
最終 hook は全 live Next final登録→Next Native→全Next成立を再照合し、成立後だけPreviousの登録/Native/
resident-only CPU開始へ進む（§1.405の限定拡張）。同じ canonical 入力を再照合してから
非生成 query・全 pool の出力＋一時 allocation 会計・backing 再検査・直前 claim の順で進む。
renderer lock を context 訪問／会計へ持ち越さず、通常 `fs_lanczos_cache`／submit／Native lease を使う。
park／mount／fork の新しい非同期 owner は作らず、cold metadata 準備も追加しない。

D3-5整理（2026-10-19）: Native canonical の完全性・位置検索は既存 installed topology の証拠／索引を使い、
未採用なら skip する。slideshow の nav/unit 列も収集・再照合から再構築しない。最新 callback の値は
既存 frame owner に置き、最終 hook の処理後に消費する。別 cache owner／queue／heartbeat は作らない。
source／AI の既存先読み要求範囲と producer は維持する。D3-5当時延期したD3-3の編集入力・comic準備は、
2026-10-28の利用者判断により下記§28段階Bで扱う。通常表示要求の従来経路は保持する。
横断監査と計測／未確認事項の正本は [page-turn 計画 §27.17.17](page-turn-animation-plan.md)。
CPU 需要用の従来 resolver に残っていた全頁走査・mixed slideshow 列再構築も、D3-5 で同じ既存
`SpreadDisplayUnitsCache` 内の派生 record へ移す。cold だけ導出し、warm は scalar／Arc identity と索引で読む。
共通adoption／producer／keepのprefixで同pass採用し、ROOT直接採用も覆う。visible token／units／証拠は変更せず、
同じ枝は既存索引を参照し、異なる枝だけ完全recordを持つ。forkのfresh owner、mount／park／promoteの移譲は維持する。

§28 段階B（2026-10-28〜29、実装済み・検証結果は別記）は`app/prepared_edit.rs`にNextの編集一式のCPU準備を置く。
`final_effect_pending`の排他的な`Computing / CpuReady / Registering`が要求・結果・登録途中textureを所有し、
別map／queue／readyフラグは作らない。UIで固定したcontext・item identity・世代・各key・params・入力Arc・canonical寸法から、
workerが局所補正（coldならDB読取りと寸法正規化）→隠蔽→final→注釈→各upload clampを行う。
現在入力のerase Commit、local／conceal／comic、該当LUT／segmentation producerと競合する頁は開始せず、相方へ進む。
Previousはresident-onlyのままで、BのためにMI-GANやfinal AIを開始しない。

共通投機permitと必要なcomic実走行枠は取消後もworker実終了まで保持する。CPU結果予約はallocation単位で共有Arcを重複計上せず、
channel／CpuReady／Registering／表示引取りを通じて公開・破棄まで保持する。context 1unit／全体2unit／1GiBは維持する。
font不足や空docでもcold doc解決は正常結果で、照合後に既存`comic_docs`の欠けているkeyだけへ採用する。
画像なし結果はGPU登録を待たず予約を解放し、font不足だけで画像jobを再spawnしない。

公開は全照合と注釈の除外可否を最初のmutation前に決め、段・edit・final・対応comicを一括採用する。
Registeringの新規textureはROOT共通枠で1枚ずつ作り、途中はpending内に私有して全contextのVRAMへ計上する。
共有handleは追加枠を使わない。登録残は次のROOT frameを要求し、OverBudgetでは結果を保持して再描画・再計算ループを作らない。
表示入口は非blocking受信後にComputingなら取消・公開権撤去、CpuReady／Registeringなら表示引取りとし、作成済みhandleを再利用する。
BはDisplayPreparedへ昇格しない。編集の入場・切替・original待ち再開・Resume・Ctrl+EはBを取り消して既存ownerへ渡し、
B完了から編集continuationを発火させない。

parkでは新jobを開始しないが、開始済みworker内部の全段は完走してよい。結果・予約・非公開textureは同ownerに残し、resume時に再照合する。
F12は同ownerを移し、forkはpending／receiver／取消tokenを共有しない。兄弟contextへ失効や正規化のpublicationを送らない。
新しい待機仕様はなく、めくりは受理時のresident素材を用いる。設計は[計画§28.5](page-turn-animation-plan.md)、
検証結果と残件は`target/pageturn-1461/implementation-report-b.md`を参照する。

## 音楽タイムラインのベース計算（鍵盤設計 §13）

`run_music_analysis` はデコード成功と取消なしを確認し、必要な `TimelineComplete` の送信後に
独立したベース計算を必要時に始める。§1.1162 (2026-12) で LRU に timeline と完了ベースの組を保持し、有効なベース付きヒットでは計算を省く。失敗／取消時の `MusicPcm::mark_complete`
を成功の印には使わない。pending のキーは `TimelineComplete.meta` で更新し、全区間計算済み `Bass` だけを既存LRUキーへ順序を変えず付ける。stale の最初のtimeline (途中・失敗・確定) でキャッシュ由来の旧ベースを外し、途中・失敗では旧キーも外す。PCMデコードは毎回行う。
§1.1162 B2: `music_bass_analysis` は既定 Light (1 本)、Fast (`min(4, available_parallelism)`)、Off (0 本)。ensure が開く時点の本数を worker に渡し、変更は次に開いた曲から有効。
Off はベース計算と LRU ベースの表示を省き、LRU の組・PCM・timeline は維持する (`bass_from_cache=false`、`skip_bass.reason=off`、`end.stage=bass_off`、`ensure.bass_mode` を記録)。
スコープ付きスレッドはこの設定の本数、
Windowsでは `THREAD_PRIORITY_BELOW_NORMAL`。atomicの次区間番号を取得し、20秒ごとの区間に
58フレームの助走を付け、各推論フレームで既存の取消トークンを確認する。

§1.1162 の perf 計装は `music_analysis` カテゴリで `ensure` / `probe` / `decode_done` /
`timeline_final` または `skip_analyze` / `bass_start`・`bass_done` または `skip_bass` / `end` を記録する (`ensure.bass_cached`、省略時 `end.stage=bass_cached`、`end.cancelled` は出口時点の cancel の bool 値)。
全段をプロセス内連番 `run_id`（seqにも使用）で相関し、partial解析時間とBassの区間計算時間の合計も測る。ファイルパスは記録しない。

区間workerは番号と区間の値だけをmpscで持ち主へ返す。持ち主が `TimelineBassTrack` へ結合して
計算済みの印を立て、全体のimmutable snapshotを `MusicAnalysisMsg::Bass` で公開する唯一の
公開者になる。送信間隔は最短250ms、最後の区間は必ず公開する。大きな配列のcloneは持ち主の
workerでのみ行う。UIはsource一致の内側で1 drainの最新Bassだけを採用し、Timelineと共通の
`music_analysis_version` を1回進める。row raster要求はBassのArcも共有し、計算済みbinだけで
リズム区間の投票を行う。未計算binの色は既定値のまま。結果と同じ票をtextureへ持たせ、
tooltipはその表示中textureの票を参照する。旧snapshotをUIで複製したり投票し直したりしない。

曲／適用済み音声トラックの変更・closeではBassを破棄し、park／復帰は同じsourceの状態を保持する。
スレッド生成のまれな失敗はログを残し、生成できた本数で続ける。再試行や回復機構は追加しない。
§1.1162 B1 から、全区間を計算し終えたベースはtimelineと組でLRUに載せ、開き直しでは計算しない (上の LRU の節)。

## 実Folderの自動観測（§1.375 R10）

前回走査の行記録、watch購読、dirty／cutoff、ExternalRescanPending、一覧復帰時の
FolderRefreshRequestは既存viewer bundleに属する。OS購読の登録と登録後の確認scan、
行投影・利用可能な精度のstamp取得・比較は既存rescan workerで実行する。
Equal応答は軽い行記録と観測値だけを返し、不要な走査・準備済み一覧はworkerで破棄する。
UIはowner／source／generation／投影条件／記録revision／購読epochを確認し、受理した
cutoffまでだけをackする。走査中に届いた後続通知は元ownerのdirtyと既存restartへ残す。
mainのpark／mountでは元購読と要求を保持する。C1追補ではfork先は記録だけを共有し、
独立readerの受動購読は開始しない。元mainの購読・dirtyは維持する。
旧記録の大きなpayloadは既存retirement workerへ渡す。

2026-10-15の[C1追補](detached-snapshot-reader-plan.md)により、受動観測資格はregistryのmain identityと
採用済みProjectionRecipeから決める。非main readerはpromote時にwatch／受動scanを退役し、
再mount／Resumed／restartでも復活させない。検索UIを閉じてもExtractedResultのitemsを物理scanで上書きしない。
能動Operation（整理・export・Delete）／BookAppend系の由来は既存causeで保持し、
旧購読proof付きscanは既存holdへ戻す。通常linkedの観測・最初のpromoteは維持する。

Differentは走査済み入力とworker準備済み投影を既存load／hydrationへ渡す。
自動originをdefer／restart／Resumedでも維持し、sidecar取込を行わない。
page identityと通常のDB hydrationは継続し、全体設定を一時変更しない。
Stackの二度目のhydrationには既存GroupingSourceとInternalHydrationで同じ取込policyを渡し、
既消費のcursor／Append receipt／local searchを再適用しない。
明示GridReload／通常openでは設定どおりsidecarを取り込む。
operation IDの自己通知照合、代表保持、cache形式変更、新しいpending ownerは追加しない。
自己Delete時のStack member／対応表と保持aggregateの準備も既存delete workerに属する。
purge lease解放後にStack candidateを読み、同じ削除終端でowner／世代／元view Arcを照合して
表示行除去と同時に受理する。背景Stack採用とclose reconcileはこの既存modalの終端まで延期する。
共有された兄弟view Arcは変更せず、UIの全件clone・sort・同期I/Oは増やさない。
初回Stack分類の入力変更では、元のtyped pendingの所有資格を確認して取消・workerへ退役させる。
通常Folderは観測不明から既存rescanで再準備し、サブ展開は現在行とsnapshot／tombstoneから
元のhydration intentを持つ既存分類入口へ戻す。成功ゼロは元要求を保持する。
詳細は [section375-operation-reconcile-plan.md](section375-operation-reconcile-plan.md)。

## EffeTuneのタスクバー設定・通常矩形（§1.378、未リリース）

§1.843 第3段の mIV Sound 編集は `CaptureQueue` の既存 FIFO worker を共有する。
agent IPC版9の `SoundChain` はUIで設定許可と既存の操作受付条件を検査し、受付済みのticketをagent workerが待つ。
受付後は許可変更で結果を失敗へ差し替えず、読み取りは送信直前に許可を照合する。新しいI/O用のworkerは増やさない。
`SoundRequest` の受付とロード完了の受け渡しは controller、文書検査・bridge 往復・プリセット I/O・変更後の保存は worker が所有する。
host 側の印・世代・undo・プリセット handle は GUI thread だけが所有し、音声 thread の fence を使わない。
応答期限で受信を終えても要求を取り消さず、遅い結果も通知・記録・保存する。host 終了では要求 ID の待機を Aborted で閉じる。
同時実行枠の `Permit` は応答処理と `SoundJob` が `Arc` で共有し、ロード待ちから保存・通知・記録の終端まで保持する。
未受付のUIキューは弱参照だけを持つ。claim/cancelの既存CASでclaimが勝つとworkerはUIの応答を待ち、その間にUIが強参照を取得する。
cancelが勝つと強参照はworker終了時に消え、未受付の要求がキューに残っても枠を占めない。取消済みの要求は後からclaimできない。
受付済みのジョブは `Pending`・取消・切断・EOFでは枠を空けず、ジョブの成功・失敗・拒否またはキュー破棄と応答処理の両方が終わると解放する。
寿命を既存ジョブに合わせることで、完了通知用の別workerや追加の完了待ち状態は作らない。他のtoolのPermit解放経路は維持する。
GUI の thread message は起床通知だけとし、入れ子の modal loop が通知を捨てても外側の DispatchMessage の帰りに残りの列を drain する。
実装はビルド・実行検証待ち。正本は [MCP 設計 §21](mcp-guide-settings-plan.md)。

Preferences OKと起動時は`effetune-host-control`へ設定を配送するだけで、UIはIPCを送信しない。
workerの一つの最新targetをRegisterBridgeで将来attachへ継承し、作成済みframeは同じhost GUI threadで
通常caption/exstyleを保ったままITaskbarListへAddTab/DeleteTabする。正当な表示/復元と
TaskbarButtonCreatedも同じGUI threadで現在の設定を適用する。
再attach、新しいvisibility owner、minimized bool、復帰queueは追加しない。
Shell Restoreも既存GuiVisibility permitを通し、Closeとtaskbar OFF時の最小化はuser-hideでDSPを維持する。
通常配置のwriterもhost GUI threadであり、WINDOWPLACEMENTをscreen物理pxに正規化した
immutable snapshotを初回attach・移動/resize完了・最小化前・Hide前に公開する。
native Closeは同じ通知にframe identityと通常矩形を載せ、coreはbridge/slot/current HWNDを照合して
矩形を適用してからuser-hidden処理を行う。checked Hideは通常矩形の公開後にACKを返す。
音響調整の全保存callerはFIFOの完成通知をdrainしてsnapshotを読むだけで、同期geometry取得や完了待機をしない。
pluginへのサイズ通知もhost GUI threadの通常client確認入口が所有する。iconic中は復元配置だけを更新し、
child layout/`onSize`/最終寸法を更新しない。SW_SHOWNAの再表示/Remote復帰はiconicを維持し得るため、
明示Restore/通常WM_SIZEでallocationが確定してから通知する。hidden normalの初回attachは維持する。
protocol v7のhello/readyで旧v6を拒否し、source identityとは独立にdebug buildでも互換性を検査する。
一般VSTの矩形保存、owner、custom chromeは維持する。まれな失敗はログ＋通知、前の有効値を保持し、retryを追加しない。
設計・実装台帳は[音響調整計画 §17](effetune-integration-plan.md)を参照。

2026-10-13の利用者決定で、音響調整ボタンは表示・前面化だけを行う（計画§17.12）。
mouse/keyboardとも既存host-control workerへManual Showを配送し、host GUI threadが表示/復元/activateする。
前面判定・ClickForeground入力捕捉・ボタン専用Hide/pending_hideは撤去し、UIは可視結果やIPC完了を待たない。
main subclassはmainの表示・最小化を既存GuiGateへ配送するだけにする。入力hookやvendor注釈はない。
×/Shellのuser-hide通知と正常矩形snapshotは従来どおり採用し、Close由来のcapture_on_hideとDSPは維持する。
ボタンの点灯はDSP EffectiveStateを示し、窓のvisibility ownerや開閉toggleにはしない。

## Everything の取得と共通Search採用（§1.374、未リリース）

`GlobalSearchState.pending` の `SearchProducer` がMetadata/Everythingを排他に所有し、
Everythingのrun/query/context/items generation/送信時policyと取消tokenを保持する。
送信時policyは同producer内の`Box<Settings>`に置き、未実行時のApp/bundleへ大きいSettingsを
インラインで持ち込まない。immutable snapshotの所有・移譲・freshness契約は同じである。
取得中はmain contextの取消可能modalに集約し、open/navigation/別queryの組合せを増やさない。
送信/本からの帰路のproducerは `SessionHandle::try_local_modal_lease()` の非Clone leaseも所有する。
Remote acquireと同じsession mutex・typed ownerで受付を排他にするため、事前のUI bool検査後に
Remoteが割り込む隙間を残さない。取消/失敗/採用/dropでleaseを解放する。
公開phaseはLocalのままで兄弟窓を止めず、Remote wire schema/APIに検索を追加しない。
`SearchPageEditPrepare` のworkerが `everything_ipc` を呼び、検索ごとのIPC runを開始する。
専用不可視reply window/send/packet/message pumpはIPC run一つのthread-affine RAII ownerが持ち、
egui/HWNDを流用しない。検索workerは完了event/取消eventをOSで待ち、取消時はnative sendやjoinを
待たず戻る。IPC runはそのbounded sendが終わるまでHWND/callback/送信bufferを保持して自然退役する。
caller threadを検索終了まで生かし、Everythingのcaller-thread監視と衝突しない。
完了は一件用channelで移譲し、取消済みcallerの遅い完了はIPC worker内で破棄する。第二の一覧ownerは作らない。

Win32送信失敗はworker内で、`SendMessageTimeoutW`直前にlast-errorを0へクリアし、
戻り値直後の`GetLastError`とmessage/status番号だけを通常の非blocking loggerへ記録する。
応答停止したclientへのversion照会失敗ではqueryを送らず、reply HWNDをRAIIで破棄する。
retry・IPC versionのfallbackは行わない。実clientの応答停止を調べる
手動のignored probeとfake HWND回帰は[調査記録](everything-search-plan.md#15-実everything-sendfailed調査2026-10-12)を参照。

statusは1秒/ABORTIFHUNG、queryはsend＋replyで合計60秒まで。
query sendはERRORONEXITで待ち、CPU/DB処理中にmessage pumpが止まることだけでは失敗にしない。
NOTIMEOUTIFNOTHUNG/BLOCKは使わない。caller全体にも65秒の上限（status4回＋query60秒＋cleanup）を置く。
timeout/hungはBusy案内、IPC HWND不在はclient起動案内へ分ける。Process.RespondingはIPC windowの応答証明にしない。
詳細と実機観測は[§17](everything-search-plan.md#17-wm_copydataの遅い送信と取消2026-10-12)を参照。
`WM_COPYDATA` callbackは16MiBの上限とrequest IDを
確認してowned bytesへコピーし、UTF-16/table/offset解釈と候補stat/DB準備はcallback外のworkerで行う。
queryは終端を含む32,768 UTF-16 unitsまで、raw件数は10,000、offsetは0でpagingしない。
取消/close/source切替/context retireは同じdrop/cancel境界へ通す。UIはworkerをjoinしない。
IPC runは取消を観測後、同じreply HWNDへ`nothing:`を一度だけ最大100msで送信して破棄し、返信や相手の停止を待たない。

validated replyは `EverythingDataset` に分類・statし、`SearchProjection::Everything` から既存prepareへ
渡す。sort/facet/編集metadataと完成items/metasを準備してから一回のadoptionで公開する。
Everythingの動画pinも同じworkerで、初期化済みVideoPinDbの実pathをreadonlyで開き、
`lookup_webps_many`のSQL/WebP BLOB取得を完了させる。完成metadataのArcマップを
`SearchVideoPins::Prepared`として既存動画thumbnail workerへ移譲する。空mapも完成payloadであり、
UIでDB再取得へfallbackしない。DB connection/書込権限はVideoPinDbが保持し、workerは
readonly sourceと変更revisionの読取publicationだけを持つ。更新/DB instance交換でstaleな
metadataは既存Search再準備へ戻す。BLOBをUIでclone/decodeせず、cancel/dropのpayload退役も既存ownerを使う。
既存Ctrl+Gの`SearchVideoPins::Existing`には同期bulk lookupが残ることをP2対応時に確認・報告した。
今回のEverything修正からは広げず、別件として扱う。
古いrun/context/generation/policyの完了は副作用を公開しない。sortや本からの帰路では保持datasetを
同じprepare workerで再利用し、Everythingへ問い合わせない。UIに新しいFS/DB/IPC待機を追加しない。
旧dataset/準備済みpayload/receiverの退役は既存smart-folder payload退役workerへ渡し、
10,000行の最終解放やworker joinをUIで行わない。I/O permit数も送信時settings snapshotに保持する。
IPCのversion/readiness/send/reply-copy/wait/parseは既存perf sinkへ件数・byte・時間だけを記録する。
classify/prepare/adoptはrun/context/件数・時間を記録し、queryや全結果pathは記録しない。
Everythingのprepareは初期化済みpin DB handleとtags DBの実pathを取得し、pin/タグ/変換書庫Pending状態を
workerで準備する。UIは既存prepared aggregate installとmap交換だけを行い、通常installの
`refresh_folder_pin_map` / `prewarm_grid_tags` の同期DB照会を通らない。TAG_WRITESとpin handle/revisionが
準備後に変われば、既存の通常write freshness再投影に戻す。新しい失敗回復やworker ownerは作らない。
同一datasetのsort/facetだけがrating membershipを移譲し、新queryの候補は新sourceとして採用する。
共通neighbor判定の旧/新集合交差はHashSetで行い、大量のdisjoint集合でUIの二乗探索をしない。

thumbnail channel/queue/cancel/generationは既存context ownerを維持し、一覧交換はmainのPDF ticketだけを
失効する。PDF prerequisiteは `4510346f5`（master `c1e66f589`、独立ACCEPT）であり、同pathのdetached兄弟へ
無関係な失効を出さない。Remoteへsource/query/listを公開せず、既存local-control lockを守る。
まれな失敗はlog＋通知、採用前の一覧保持で扱い、retry/recovery state/DB再作成は増やさない。
自動検証と既知のEOF timing failureの再確認は台帳に記録する。独立実装レビュー・実機確認は未完了。
[設計・検証台帳](everything-search-plan.md#14-実装記録2026-10-12)。

## PDF render の viewer-context 所有（PDF-EPOCH-OWNERSHIP、未リリース）

`App` のmounted投影と `ViewerContextBundle` が非Cloneの `PdfRenderEpochOwner` を
移譲する。通常・priority/seek・upgrade・色分類のUI admissionは
`LoadRequest.pdf_render_validity = Viewer(owner.snapshot())` を設定し、pin/RAW/EPUB等の
派生workerはimmutable ticketをcloneする。workerが現在の世代を取り直す経路はない。
一覧採用はそのcontextだけadvance、terminal/dropはそのownerだけretireする。
park/mount/promoteはwriterを保持し、fork先はfresh ownerとIdleの昇格追跡を持つ。

共有poolのNormal/HighNormal pruneは各job自身のticketを検査する。一覧失効のUI処理は
atomic publishと容量1の非blocking wakeだけで、pool初期化・queue lock・走査・reply・joinは
しない。pool内の一つのmaintenance workerがprune/reply/freeを行い、dispatcherはIPC前にも
同じpredicateを検査する。late enqueue/retireはInterrupted→既存Canceled終端になる。
in-flightのAbort/Harvest、request ID/items generationによる採用、共通source cache keyは維持する。

Viewerの優先昇格/foundはowner identity＋要求世代＋既存keyで照合する。
`PdfVisiblePromotionState` はticket/keys/retryを一つに保持してbundleと移譲する。
兄弟同keyでretryを終えず、同keyの新世代でも再評価する。fullscreen本体/独立background/
Similar/Remote/enumerateは明示Unscoped。fullscreen昇格もUnscoped同士だけを照合し、
Viewer seek thumbnailを含めない。lane cap/open admission/Remote IPC schemaは変更しない。
まれな失敗はログ＋通知、再試行・多段回復を追加しない。
[設計と回帰条件](pdf-render-epoch-ownership-plan.md)。

## 本別見開き調整の永続化基盤とviewer/Remote接続（§1.364 D1–D3、2026-10-11）

`SpreadShiftService`のUI handleは送信・immutable snapshot lookup・結果pollだけを行い、
一つのworkerが`spread_shift.db`の接続とSet/Clear/読取を所有する。受付sequenceはownerのFIFOへの受理後、
完了sequenceはtransaction終端後に公開する。通常warm読取にはDB round-tripを足さない。
`RestoreReceipt`はcontext/scope/items/settings世代とshift/resumeのadmitted cutoffを捕捉し、
pureな`RestoreReadDependencies`が両writerの固定した読取点の完了証明を照合して一回だけ返す。
基盤だけのD1に続き、D2の接続差分では`App::begin_book_shift_restore`が
`ViewerBookRestore { receipt, reads, resume_key, memory, cause }`を既存sidecar continuationへ渡す。
`poll_book_shift_restore`はcontext/scope/items/settings世代とmaintenance epochを照合し、
両writerの先行要求が完了した結果だけを一回採用する。保存済みPageRefを最終identity/navへ解決し、
位置はownerの`FencedResume`に保持して既存のresume consumerへ渡す。
epoch進行はshift recipeだけを不採用にする。独立resumeの元receiver・取得結果は保持して
同じCommonの完了境界で調整なしの初回採用を完了し、非fence SELECTや後着Recordの再読取へ戻さない。
完了結果は`CompletedShiftRead::Unrequested | Captured | Expired`で由来を保持する。
現epochのCapturedだけが保存rowの有無を証明し、既存viewer状態を更新する。
Expiredは初回captureの調整なし、retainedの受入済み調整・projection・commandをそのまま保つ。
再解決は次の通常retained再入場に任せ、失効をrow不在として採用しない。
root改名は永続storeだけを移し、受付済みopenの捕捉source/scope、receiver、continuationを変更しない。
同一本の未完了openを待つquery・製本管理の待機wrapperは設けない。open側にlive移行境界がなく、
shiftの受理済みwrite/read/root操作の順序はD1の単一FIFOが所有する（最新決定は設計§11.6）。
同open continuationの初回採用が終わった時点で`finish_fenced_book_resume`が依存を終了する。
後のsession内resume参照に初回の位置を使い続けず、従来の現在位置参照へ戻す。
新しい表示後restore callbackやDB待ちloopを作らず、既存warm PDF準備とbase setterの同期契約を保持する。

明示nudge/Clearはscopeと`ShiftOperation { context_id, items_generation, operation_sequence }`を
捕捉してserviceへ送り、`ViewerSpreadShift`の現在操作だけが同sequenceのreplyを採用する。
保存完了は`ShiftPersistence`の更新と通知だけで、ページ移動や兄弟窓のlive再解決を起こさない。
Appの一つのpollからmounted ownerまたはregistry内のat-rest bundleへ配送し、元ownerが
retiredでも保存済みの元scopeを別本へ読み替えない。OFFへ切り替えた後も送信済みwriteは完了させる。
ON/OFF時は既存live調整をsession扱いにし、ON化元のBookだけを保存する。
`session_only`はretainedのpending receiverを取り消して受入済みsessionを保持するため、
表示済みsiblingsへ旧保存値を後から適用しない。fresh-openのCommon依存は元のresume fenceを
捨てず、明示設定変更時だけ`refresh_pending_book_shift_memory_policy`で読取依存を再受付する。
捕捉済みtarget/context/items/open/scope・元のresume cutoffを維持し、settings世代とshift受付cutoff
だけを現値へ更新する。通常のpolicy遷移であり、retry・まれな失敗の復旧機構ではない。
この更新はshift依存だけを差し替え、初回resumeのreceiver・取得済み値を保持する。
resumeの資格とキーは記録producerの`at_root()`・`current_folder`を共用する。
保守lease中の通常Set/Clearも既存の保守後FIFOへ受理し、兄弟窓の操作を拒否しない。
maintenance資格はownerのimmutable scope stampとしてsnapshotと同時公開し、通常writeの
一時的なsnapshot移送でも保持する。診断用の保守回数と分離し、通常writeや変更なしleaseでは進めない。
root改名/purgeは明示された旧・新root family、外部更新は実変更scopeだけを失効させる。
ClearAllと影響不明のshift保守失敗はglobal fallback。scope lookupは対象keyの区切り境界だけを調べ、
map構築・COW・旧Arc解放はworkerでadmission lock外に置く。別本改名は無関係なreadを失効させない。
write replyはSet/Clear種別も保持し、元contextを閉じた後も対応した成功通知を出す。

新規openの`ViewerBookRestore`は従来どおりglobal `Common` continuationが所有する。
retained ONの`begin_retained_shift_readoption`は受入済みidentity indexを再利用し、
待機receiverをbundle内の`ViewerSpreadShift.retained: RetainedReadoption::Idle | Reading`へ入れる。
global Commonと別contextのretained readは併存できる。既存のtarget-context semantic gate
(`sidecar_restore_blocks_projected_context`)と`show_sidecar_restore_dialog`で対象窓だけを停止し、
無関係な兄弟窓の操作は維持する。全窓modalはreleased sibling input契約を削るため採らない。
既存async inventoryの`ContextAsyncOwner::RetainedSpreadShift`がpollとcancel-on-parkを持つ。
parkでreceiverをdropしてaccepted sessionを保ち、次のreadoptionはfresh cutoffを捕捉する。
forkは`fork_accepted`でaccepted layoutだけを複製し、receiver・元contextのwrite受付は引き継がない。
保存待ち/失敗の調整は新contextではsession扱いにし、元contextだけがwrite完了を受け取る。
OFFは何も再読取せずlive調整を保つ。retained/import採用は
`adopt_shift_layout_without_navigation`で現在の実ページを含むunitへ正規化し、
共有resume/historyへのbackground writeを作らない。
metadata importのContextRequestは受付時にscopeとFIFO読取を捕捉する。既存refresh workerが
その結果を待ち、context/items世代の採用後にcurrent scope + ON + Automaticを照合する。
shift未変更の区分は捕捉読取を待たず、OFFではshift結果を無視する。
成功済みページ改名のmappingはpure helperで同じ本のlive PageRefへ反映する。
root改名ではmounted/at-restの参照元・items・identity index・pending load・addressとshift scopeを
旧rootのまま保持する。永続側のroot移行・相対payload移行はD1のworker/FIFOが所有し、
新rootはそこから改めて開いたcontextが使う。旧contextの後続Set/Clearも捕捉済み旧keyへ送る。
旧keyを再作成・解除し得る点は利用者了承済みの割り切りとし、retryや新しい待機契約を追加しない。
本節は現在の実装差分の説明で、自動検証・独立完了レビュー合格を表すものではない。
Remote D3接続はApp serviceのread handleをSessionHandleへ登録する。
ContainerEngine workerはcloneしたhandleの完了証明付きsnapshot/FIFO読取を使い、専用DB接続を増やさない。
logical scopeとfull本のidentityで保存PageRefを解く。完全応答では同じrulesと列のPC Automatic unitに一致する。
response budgetの切詰め時も保存基点をfull scopeで解くが、bounded group生成とcap・ページアクセスは維持する。
shiftなしのmasterにもある切詰め境界差はD3の範囲外とし、追加の省略ページ寸法I/Oや境界group削除は行わない。
acquireは先行shift writeとresume writeの完了・snapshot公開を同じ取得continuationへ合流し、
UI threadで待たずreadyになってからFinishAcquireへ進む。Remoteのresume読取は既存UI request ownerから
BookResumeWriterのReadPositionAfterへ送り、同request continuationが固定読取点の結果を所有する。
既存SetSpreadのbase setterは同期のまま、記憶ONでQ3 Clearが必要ならrequest/sequence-ownedな
continuationがそのClear replyを待つ。実commit成功後にだけ成功応答・generation更新・group cache失効を行い、
元requestが終了しても送信済みwriteはserviceが所有する。memory OFF・forceSingle/orientationの投影はwriteを作らない。
G3は未統合で、C1–C12共有fixtureの供給はG側consumerの完了を表さない。
master比較とD3検証結果は設計§11.10および`target/D-1364-d3-msg.txt`で別に記録する。

既存`BookResumeWriter`に`ReadPositionAfter`と位置snapshotを追加した。外部準備workerの位置SELECTは、
transaction開始前にcutoffが完了し、前後の受付/完了watermarkが同一の時だけ証明可能。
証明できない時は同writerのFIFO読取を使う契約とし、Record/schema/meterの意味は保持する。
既存maintenance後のmeter Readも受付sequenceを進め、位置snapshotと完了sequenceを一体公開する。
未完了の再読込がある間はwarm/proven経路を使わず、保持済みの旧Arcも後続receiptを満たせない。

rename/copy/purge/cleanup/metadata workerは`maintenance_at(data_dir)`を一回取得する。
両保護が必要な共通取得順はEPUB guard/range → shift maintenance。対象範囲を先に確保し、
取得済みownerを内側のcopy/purgeへ渡して保護を再取得しない。解放はshift → EPUBの順。
EPUBの同階層PDF保存は既存の本leaseを維持し、末尾のmetadata copyだけshift leaseを取得する。
長い変換中にshift保守を占有しない。
Begin ACKは先行保存・成功Setの内容ID送信と接続closeの後。Endは再読込とepoch公開の後に待機readを返す。
待機readをEndより前のworker queueへ入れて相互待ちにしない。実変更scopeだけ通知する。
明示importは`Err`を一括失効へ変換しない。manifest/preflightの取消・エラーは書込み前で、
正常に再読込できる変更なしsnapshotのstampを維持する。確定batchを伴う取消・部分失敗も
Endの実変更scope差分へ集約し、読めず影響を確定できないsnapshotだけに既存global fallbackを使う。
phase追跡や新しい失敗分類は追加しない（設計§11.9）。
Setとimportのcommit済追加/置換は捕捉logical rootを既存recorderへEditとして送る。
取消importの確定batchもworkerが送るため、UI receiverの破棄で観測集合を失わない。

App終了は既存metadata workerを回収し、最終resumeをenqueueしてshift受付を閉じる。
`SpreadShiftProcessOwner`が`run_native`外で末尾までdrain/joinし、成功結果の内容ID送信までrecorderを保持する。
recorderの既存終了時hash取消契約は変えない。shift UI callbackにjoin/DB待機はない。
まれな失敗はlog＋通知＋原本保持。retry、再作成、多段回復を追加しない。

本管理のrename成功は捕捉source/target folderを専用workerのroot migrationへ、delete成功は
捕捉rootをhard purgeへ登録する。lease中もroot操作を同一ownerのread/countと共有する待機FIFOへ
受理して受付sequenceを進める。End/再読込後に順番に実行し、後続readは先行root操作の完了を待つ。
正常exitの受付closeは保守/起動待ちの位相とleaseの終了送信経路を保持し、受理済依存をdrainする。
root migrationは相対payload表記を維持する。汎用改名はdestination優先、本の構造操作は
要求の`PathMigrationCollision::SourceWins`により移行元優先とする（§1.272、下記）。
ページ一枚の削除では親scopeを消さない。

## 本の構造操作と path キーの移行（§1.272/§1.273、2026-10-21、関連自動検証済み）

`app/book_structural_op::BookStructuralOp` が並べ替えの保存・別本転送・本の改名/削除の
Requested/Runningと終端採用を所有する。待機中は UI frame で producer の静止を確認し、
受理済みの完了から続く保存・記録は通常経路で完了させる。新規入力の拒否と Remote lease は
受付側に置き、保存関数へ拒否条件を追加しない。producer 列挙と最終的な受付境界の記録は
[本のキー移行計画 §8](book-key-migration-plan.md#8-実装記録) を正本とする。

D2c（同計画 §3.10）の未採用 open は、全 context の既存 source/navigation owner と
受付済み fullscreen 継続を一つの admission 判定へ集め、構造要求を理由付きで拒否する。
同本・別本を区別せず、元の open が通常採用された後の再要求で進める。
採用済み session の retained 再照合や、通常表示の permission・decoder 読取とは区別する。

本のページ移動で scope 外へ出た構成参照・見開き基点は、本操作専用の service 要求が各 transaction 内で外す。
汎用移動の Missing 保持とは要求で区別する。完了時の表示 cache 更新は既存 reload の対象 main に限り、
独立別窓・Snapshot の items / accepted shift を直接作り直さず、cache を新キーへ付け替えない。
既存の通知による旧 path の再照合は従来どおり残る（同計画 §3.10）。

静止の `book_structural_writers_busy` は副作用を持たない。UI frame の明示 poll が parked を含む
受理済み XMP 読込結果を回収し、App 共通の `XmpRatingHydration` worker へ DB 処理を渡す。
未評価行だけを transaction で補充し、明示評価・クリアとの競合は path ごとの取消票と既存の
rating 世代で照合する。同じ取消票を XMP 読込受付から DB 完了・UI 採用まで持ち、
通常削除・本削除・追加 Undo・明示整理は purge 前に対象票を失効する。
削除 purge journal の再実行は受付済み票の snapshot を worker へ渡し、既存の孤児判定後に対象だけを失効する。
遅い読込は新しい票で再投入せず、取消済み import は DB transaction 内・UI 採用の両方で無作用となる。
有効な import は DB 完了だけでなく UI 採用まで静止条件に含める。
汎用改名・sidecar 復元は従来の狭い writer 条件を維持し、この新しい DB writer だけを追加する。

既存の製本 worker が FS 確定後に EPUB 範囲 → shift → composition の保守 lease を取り、
`rename_key_migration::migrate_book_paths_at` を呼ぶ。`STORES` の `book_policy` が
Follow・編集preview所有・service所有を宣言し、同一ストアを UI と worker の両方から移さない。
Follow は一つの transaction 内で全移行元を一時キーへ退避し、移行先の exact・`/`・`::` の
3 面を消してから最終キーへ移す。コピーは移動後のキーから従来の編集・★・タグ8種だけを写し、
写さないストアもコピー先を初期化する。resume identity・pin source_rel・ratings source_path は
その transaction で、preview のファイル配置と JSON 内 path はpreviewモジュールで更新する。
本削除は FS 前から持つ既存 guarded purge lease を通して同じ `STORES` を消す。

bookmark は既存 journal、shift/composition は各 service FIFO、collections は既存参照移行へ
完了採用から送る。UI の記憶内 presence/cache は DB を読まず付け替え・失効し、再準備へ戻す。
汎用改名と内容同一性復元の移行先優先は維持する。汎用改名のpreviewファイル配置は今回の対象外。
まれな失敗はログ＋通知で扱い、ストア完了印・自動再実行・新しいスキーマを追加しない。
この節はコードの実装方針の記録であり、自動検証・独立完了レビュー・実機確認の成功を表さない。


§1.241 Phase A: `crates/startup-diagnostics` の常時timelineはlauncher/coreの共通QPC基準と
run ID/PIDを持つ。呼出元は固定サイズeventとstage atomicsをpublishし、独立writerがJSONLを
保存する（UIからファイルwrite/flush/joinしない）。通常保存先は
`%LOCALAPPDATA%\mimageviewer\startup-logs\v2`、明示data-dir/portableは当該data内の
`logs\startup\v2`。network/UNC/mapped drive/reparse調査も専用workerが担当する。
独立watchdogは5/15/30秒で単一ownerの起動awaitを記録し、heartbeatに依存しない。
metadata watch登録とRemote返却後の初期target再dispatchはtimelineのみ。

`App::indexer_init` がNotStarted/Pending/Ready/Unavailableと結果receiverを一つに所有する。
rootの外側updateでstart/pollし、PendingはROOT wakeを持つ。5秒でoverlayを解除しても同じ
Pending/workerが続き、単一adoptionで現可視状態のthrottleと最新設定を反映する。
spawn/disconnectはUnavailable通知と既存Similar終端処理へ渡し、同期fallbackを行わない。
初期フォルダの同期loaderはPhase Bまで現状維持。詳しくは
[startup-diagnostics-plan.md](startup-diagnostics-plan.md) §10を参照。

## Ctrl+S / Ctrl+T の完成検索結果と hydration（案 C）

Ctrl+S の結果採用すべてと、Ctrl+T の初回・再検索は、検索 worker が
最終採用列と `Arc<PreparedPageIdentityIndex>` を一緒に返す。採否条件は
`file_type_visibility` と `epub_file_handling` の immutable snapshot であり、採用時に
一致しなければ列・索引・付随データをまとめて破棄して1行ログを残す。再実行は追加せず、
既存の検索終了・取消・設定 reload による置換へ任せる。

`PreparedSearchRows` は GridItem・image_metas・動画 slot・条件キー・索引を所有する。
Ctrl+S の results_paths と Ctrl+T の applied_times も同じ最終列から worker で作る。
採用側は列を再filter・並べ替えしない。pin lookup、existing_keys、サブフォルダ復帰状態、
video_thumb_overrides の既存処理はこの列を使う。

初回採用は既存 admission を通った同期 install から hydration に完成索引を渡す。
即時表示の契約は Favorite / Tag の `ExtractedResult(Search(...))`、完成結果の条件一致、
sidecar import 不要、logical override なし、`LegacyResumeSource::General` の全条件に限定する。
索引を公開して旧索引を `retire_smart_folder_payloads` へ退役させ、通常 owner と同じ
本以外の見開き調整初期化を行い、既存 `resume_loading_items_after_sidecar` tail を同期実行する。
検索結果は本scopeを持たないため本の復元readは不要で、quiescenceを始めないのでmetadata
readerの再開も行わない。入力 gate・sanitizer・待機 Modal は変更しない。

Ctrl+T 再検索は items と recipe の設定後に完成索引を直接公開し、viewer identity の転送前に
利用可能にする。ページ編集準備・動画更新は維持する。タグ結果一覧で欄を空にした場合も、
条件キーを照合して空の完成列・索引を同じ再検索経路で即時採用し、タグビューと入力を保つ。
開いた直後や子の一覧を表示中（`items_are_tag_view == false`）の空欄は一覧を変えない。
検索前のフォルダ・サブフォルダ展開の帰り先は空欄で消費せず、Esc / × で閉じたときに復元する。
空クエリでも一覧▼用のタグsummaries取得は維持し、候補検索・実パス分類は行わない。
Ctrl+S 空クエリだけは空の完成列をその場で用意して即時採用する。
物理フォルダや検索結果から開く ZIP/PDF の子一覧は、引き続き自身の hydration owner で
自身の索引を準備する。合成pathだけを条件に一般の非空一覧へ即時経路を広げない。

検索中の入力をmodalにして組み合わせを減らす案は、連続入力を止めるため採らない。
既存検索 worker 内で完成列と索引を確定し、新しい待機状態・再試行・repaint を追加しない。
索引準備は `search / page_identity_prepare` に surface・items・ms を記録する。
まれな失敗は既定のログ・通知方針に従う。
検証は設計担当が関連テストを実行予定。実機・性能測定は未確認。

## 主一覧の移動採用と採用後の復元（§1.339）

`MainListNavigation` がtyped宛先、帰路、要求別source proofと履歴操作を既存の
classification / Physical / Rating / Collection / Smartの要求owner間で引き継ぐ。
履歴entryは場所と`FacetRoute`だけを持ち、地点別filter値は保存しない。
待機中の←←/←→は同じ`FolderHistoryPlan`の仮cursorを進め、確定stackは変更しない。
toolbarの有効状態と宛先もこの仮cursorを投影する。採用・baseline検証は確定stackだけを参照する。
取消・失敗・staleは未採用要求を破棄するだけで、移動のrollback snapshotを復元しない。
独立したmain移動の受理時には、同じownerの旧分類・仮履歴・Rating要求等を退役させる。
要求を取り消しても旧replyへ採用権限を戻さず、別windowの読取要求にはこの退役を及ぼさない。

既存のsnapshot、catalog、source admission、EPUB leaseの検証を準備段階で完了し、
`adopt_main_list_navigation`でfacet route、location/items、履歴を同じUI呼出し中に一回採用する。
`FacetNavigationState`はAppのmain専用ownerで、context bundleには移さない。
rebuild/paint、detachedのread-only mount/swapは退避条件を変更しない。
active値は従来の`settings.facet_filter`で、設定・履歴DBのschema/keyは変えない。

採用後に既存sidecar continuationを開始し、復元後にselection、startup intent、folder/ZIPの
first-displayとdeferred fullscreenを仕上げる。sidecarのwarning/resumeでも履歴/facetを再採用しない。
新items世代を検証するhydration ownerと、採用前のsource proofは目的が異なる。
after-hydration のフルスクリーン再オープン予約（DFS の fullscreen 継続／RequiredFullscreen）も
sidecar continuation が所有し、待機述語は current context・世代・source・live/cancel・items数を
照合してその所有者から答える。任意の deferred page open に必要な旧 holdover の所有ゲートとは
分け、true close は予約だけを消費して一覧の hydration を継続する。
`56c11e621`（v4.5.0）で再オープンを採用直後から hydration 後へ移した際、この予約が待機判定から
漏れたため、v4.7.0 で PDF 間 Ctrl+↑↓ の viewport hide／ちらつきが報告された。
再オープンの時点は戻さず、ZIP・変換 cache を含む共通 continuation の待機と取消を補う。
row依存要求は既存items世代・revision証明を維持し、Smartのsurface leaseは同じownerの
PDF verification/Collection revision更新を許す。別context/path/同ID再openは許さない。
ブックマークのresolver/書庫要求はnative request IDとreturn targetを証明に使い、同じ要求中の
行再読込をitems世代だけで失効させない。要求を置換した旧取消は新requestに届かない。
検索の「フォルダへ移動」、ペイン移動、通常open、履歴宛先は、コピー済み入力だけで
採用するSurface要求として同query／同folderの行更新を許す。拡張子・入口名・移動先種類では証明を選ばない。
元のindex・行・準備snapshotを再参照する要求はRowとし、Rating／Collectionのnative row validatorを維持する。
分類→準備→採用は元の証明をmoveし、fullscreen scanも準備済みPhysical ownerへ引き継ぐ。
すべての証明は既存の`quick_folder_switch_sequence`を共通switch epochとして照合する。
Quick Folder再選択／同target A→B→A、検索entry・query切替・drill入力でepochを進め、
そのmain ownerの未採用要求を既存取消終端へ渡す。同じ検索の結果追加・PDF verification・Collection revision
更新ではepochを進めない。履歴／paneの独立要求は既存の共通退役入口を使い、連続Replayは元planを保持する。
Bookmarkはnative request ID/return targetも維持し、detachedのrequest/window leaseをmain退役の対象にしない。
SmartGridの分類はrow要求で、items世代と要求時pathの一致を検証してからrowのkindを読む。
Collectionの採用拒否・native取消完了も既存の要求終端を通し、所有するfullscreen lock/holdoverを解除する。
Collectionの自動再生・本をまたぐページ継続はRestoreとして同じ採用境界へ渡し、
外側の履歴cursorを進めない。payloadと元要求の準備後にだけroot/physical表示を交換する。
既存のinput gate・holdoverとwarm PDFの即時placeholder表示は維持する。
詳細と回帰一覧は[file-type-visibility-plan.md §9](file-type-visibility-plan.md#9-1339--履歴再入場のfacet退避を採用境界へ集約する)。

### source proof選択箇所の監査（2026-10-08）

**単一規則**: 後続の分類continuation／準備／採用が読む入力で決める。コピー済み宛先・effects・typed
restoreだけならSurface、現在の行/indexまたはsourceから取得したprepare snapshotを読むならRow。
Surfaceもswitch epochを省略しない。Bookmarkはコピー済み入力のnative request ID/targetを証明し、
同じ共通epochを照合する。native row/entry/revision証明は共通headerと別に厳密に検証する。
新しいpending・epoch field・rollbackを追加せず、既存sequenceとcancel/drop/終端ownerを再利用する。
分類のenum matchは排他的で、入口を追加するときにもこの依存規則を適用する。

以下は全`capture_main_list_navigation`と証明helperの製品呼出しを照合した一覧。
`#[cfg(test)]`のCollection prepared adapter／Smart fixture／sidecar fixtureは製品producerに数えない。

| 選択箇所／consumer | 証明と採用時に読む入力 |
| --- | --- |
| `app.rs::start_open_path_classification_owned` | Direct / DirectNavigation / DirectScanは下のowner helper。BookmarkRowはSurface（boxed rowを保持）。Physicalは下のintent helper、CollectionはSurface。SmartGrid / DetachedGridはRow（元indexからkind／pathを読む） |
| `app.rs::copied_open_source_proof` → `capture_physical_open_navigation`、`open_direct_navigation_target_classified`、PDF fallback | Navigation / QuickFolderSwitchとnative row ownerのないMainGridArchiveはSurface（path/effects）。Bookmarkはnative request ID。RatingPhysicalのRestoreはSurface（コピー済みchain／宛先）、Explicit／RefreshはRow＋native validator。CollectionGridPhysicalとSmart・Rating・Collection owner付きMainGridArchiveはRow＋native validator。DetachedGridArchiveの既存Row fallbackはmain採用producerではなく、実読込はwindow leaseのcontextで行う。suffixで分岐しない |
| `app.rs::dispatch_main_folder_history_input` | Surface（typed宛先・cursor plan）。宛先が通常Path／Rating／Collection／Smartでも同じ規則。連続Replayは元証明をmoveし、committed stack baselineも検証 |
| `app.rs::apply_collection_input_nav`、`collection_grid.rs::open_collection_grid_from_navigation` | Surface（コピー済みrestore/IDと新しいdestination shell）。帰路の記録自体はrow依存ではない |
| `app.rs::dispatch_synthetic_folder_history_target`、`adopt_synthetic_surface` | Surface（typed restore・準備済みdestination）。物理Pathのdispatchは元要求を渡し、再captureしない |
| `app.rs::start_collection_history_transition`、`start_rating_navigation` | Surface（copied target/root restore/starsとworker結果）。Collection destinationのsnapshot/revision検証は別に維持。Rating行からのphysical openとは区別する |
| `app.rs::physical_navigation_source_proof` → `start_physical_history_transition_with_dfs`／Physical分類adapter | Navigation / RequiredFullscreen / QuickFolder / CollectionNavigationはSurface（宛先とflags）。Ratingは上のintent別owner helper（RestoreはSurface、Explicit／RefreshはRow）、CollectionGridはRow＋native owner。MainGridArchiveは上のowner helper、Bookmarkはnative request。DFSはcount/mode/holdoverだけを保持し、source indexを読まない |
| `app.rs::restore_view_return_origin` | Surface（copied origin/route）。source indexを参照しない |
| `app.rs::offer_zip_foreign_archive_conversion` | Surface（copied ZIP pathとprepared replacement）。変換modalと元要求を保持 |
| `app.rs::zip_nav_show_current_level` | Row（現在のZIP tree/prefixから一覧をmaterialize）。非同期openのprepared ZIPとは区別する |
| `app.rs::open_bookmark_browser_row_classified` | Surface（コピー済みbrowser row）。resolver受付時にnative Bookmark requestへ移し、同じrequest ID/target/epochを保持 |
| `app.rs::copied_destination_source_proof` → context Jumpの同期／scan adapter | Surface（copied path・exact selection）。Collection由来のnative row/anchor validatorは別に維持 |
| `app.rs::start_folder_open_scan_with_restore` → pane / RequiredFullscreen / Jump | Surface（copied path・purpose・exact leaf）。RequiredFullscreenのscan完了は元navigationを準備済みPhysical ownerへmoveし、source teardownより前に検証・採用を準備 |
| 同scanのDirectNavigation（§1.805・§1.853 C/D/E） | main の未走査の共通点で呼び出しを continuation へ移す。Navigation／CollectionGridPhysical／RatingPhysical 等の owner、intent、効果、検索の帰路、捕捉済みの選択、全画面予約を保つ。通常 nav 裁定から同じ loader の pre-scan 採用へ戻り、claim は再実行しない。main 以外と理由付きの同期例外は従来経路 |
| 同scanのGridFolderCandidate／CurrentViewOrderRefresh | native Collection owner付きcandidateとorder refreshはRow（現row/revision／order snapshot）。通常candidateはSurface（copied path、scan結果でkind決定）。DetachedFolder / DetachedImageは共通main要求を作らずnative window leaseで処理 |
| `smart_folder.rs::capture_smart_list_navigation`、`begin_smart_physical_navigation_with_navigation`、`begin_smart_history_navigation` | Surface（copied destination/root payloadと安定したowner lease）。同owner PDF verification/Collection revisionは許可。SmartGridの分類で渡されたRowは置換しない |
| `collection_navigation.rs::enqueue_collection_navigation` | 共通headerはSurface（copied destination）、native requestはrow/entry ID/revision/anchorを厳密に照合。共通headerだけでnative検証を緩めない |
| Snapshot cache-only分類／採用 | Snapshot row証明（既存snapshot generation + key/kind/target）。viewerの画像metadata世代ではなく、採用時に読むsnapshot自身を検証する。元RARはtyped source、ZIPは既存ArchivePreflightingのbackingとし、成功採用まで同じ証明を保持 |
| `global_search_ui.rs::capture_search_view_adoption` | Row（search viewのprepare snapshotとsurvivor等）。**prepare要求の送信前**にcaptureし、非同期準備から採用まで保持。結果からのcopied-path openとは別owner |
| `subfolder_expansion.rs::capture_subfolder_expansion_adoption` | 初回／root-only scanはSurface（copied roots・除去path）。現snapshotの再install/除去/reused metadata・snapshot付きrestoreはRow（現items/cache由来のprepare snapshot）。scan→prepare→installは元証明をmove |
| `startup_ops.rs::start_startup_open_path_resolution_owned_with_navigation` → `start_startup_open_request_with_navigation` | Bookmark（native resolver request ID/target）。alias・page待ちでも同要求をmoveし、取消はexact IDで行う。通常startupはnative startup ownerで共通main要求を新規captureしない |
| copied detached archive／Bookmark読込 | main資格のないwindow contextへ渡し、native window lease＋request ID（そのwindowの切替epoch相当）を検証。common main headerを新規captureしない。コピー前に元indexを読むDetachedGrid分類は上のRow。main switch sequenceを別windowへpublishしない |

§1.818 の初回起動・activation・Agent の表示意図と相関 ID は `ExplicitOpenPath` → `StartupOpenPathOwner` → 既存の `ViewerOpenAdoption` で運ぶ。sidecar／composition の待機 owner が context・世代・対象 identity を検証し、有効な明示ファイル要求がある間は履歴より先に選択を所有する。要求の取消は同じ continuation を退役させ、別の pending フラグは作らない。

§1.805 r10では、走査済みパスの再分類を省く変更を撤回し、ツリー・GridFolderCandidateの完了経路を維持する。
§1.853 C/D/E ではその後の共通走査点で未走査の main 呼び出しを預けるため、
一覧フォルダ・親移動・Collection 物理元・フォルダを開くダイアログにも同じ owner を使う。
分類が既に走査した結果はそのまま既存の採用を通り、continuation の完了は再分類しない。

Surface取得不能時の既存Row fallbackは保持する（main以外にはmain採用資格がない）。
表にあるRow＋native validatorでは、共通のitems世代を外すこともnative revision/index検証を外すこともしない。

| 所有権の切替境界 | 退役／保持の規則 |
| --- | --- |
| `activate_quick_folder_slot`／`clear_quick_folder_slots` | `Current`分岐・「場所を忘れる」操作も含め先にepoch更新＋共通退役。A→B→Aや同slot再選択で旧replyを復活させない。未採用main Bookmark resolver/Resolvingはexact IDで終了。現在のreaderのAwaitingPage hydration/帰路とdetached leaseは保持 |
| pane／context Jump／RequiredFullscreen scanの受理 | 共通退役で旧分類・Physical/Rating/Smart/Collection・subfolderを終了し、受理したPane ownerだけ保持。main Bookmark resolverの既存exact取消も行う。scan完了で証明を再取得しない |
| 新規history／open／Rating／Collection／Smartの受理 | 既存の共通退役で受理phaseだけ保持。phase handoffは元navigationをmove。Replay逆入力で仮cursorが原点へ戻れば未採用要求を終了し、stackは不変 |
| 同期synthetic／Collection shellの入口、subfolder scan/prepare | 同じ共通退役へ接続。subfolder handoffはSubfolder ownerを保持し、未採用scan/install/confirmだけを取消。現表示のsnapshotは捨てない |
| `take_origin_for_search_entry`、query変更／明示reset、global drill/back | epoch更新＋main共通退役。Smartの帰路は先に次ownerへ移譲。Favorite/Tagは異なるquery（Tagはkindも）で切替。globalはquery resetを明示切替とする |
| 同queryの検索結果refresh／PDF verification／Collection revision／sidecar hydration | switchではない。検索worker/prepare wishは既存の世代で置換し、copied-destination要求のepochを更新しない。Row要求はsnapshotが変われば失効。committed warm verifierとsidecar採用後hydrationは既存ownerで仕上げる |
| main以外のwindow、Bookmark native phase | main退役を別contextへpublishしない。Bookmark resolver→分類→Physicalの同request IDはnative claim/終端で保持・置換し、main switchでdetached requestを取消さない |


### native validatorのrestore依存監査（2026-10-08）

共通証明とnative証明を両方、同じ「採用が何を読むか」で判定する。コピー済みRestoreでもnativeに
source items世代やsource地点のrevision／viewport hintまで一致させればSurfaceと矛盾する。
Restoreのsource意味identityは元の共通Surface証明が検証し、nativeにsource表示snapshotを重ねない。
committed PDFのpoll保留は出荷済みの状態削減策であり、
証明とは別のスケジューリング契約として維持する（coordinator決定、3729208d7 / 4640930d2）。

| native owner／validator | 行世代条件とrestoreの扱い |
| --- | --- |
| `rating_physical_load_owner_is_current` | Explicitとsource行順snapshotにも使うRefreshはsource items世代を照合。Restoreはコピー済みchain／宛先とload結果を使用する。BSもRestoreで、共通Direct履歴記録は維持。context／surface／slot／sequence／target pathは引き続き照合。source地点全体の一致はExplicit／Refreshだけに要求し、Restoreの意味identityは元の共通Surface証明に委ねる（Collection revision／viewport hintをsource所有証明に使わない） |
| `quick_folder_switch_owner_is_current` | コピー済みtarget slot/pathだけで行を読まないためsource items世代条件とそのfieldを除く。他のowner／sequence／path条件は維持。現行Quick採用は直接installでこのpredicateを通らないが、native claim契約も同じ規則に揃える |
| `collection_history_source_is_current`／`prepare_collection_history_child_session` | typed Collection／CollectionPhysical履歴は共通Surfaceと宛先catalog／revision／prepared snapshotを検証。source行世代の追加条件なし |
| `collection_grid_physical_load_owner_is_current` | Rootは現entryの明示activationなのでitems／entry／revisionを厳密検証。PhysicalSourceはposition／path／revisionでitems条件なし。typed履歴はこのsource-row ownerを生成しない |
| `collection_navigation_request_is_current`／manual continuation | indexed fullscreen／mediaとprepared entriesをindexで読むmanual continuationは行世代を維持。OuterGridのRootは既存のselected stable identity／installed-items条件を維持。PhysicalSourceは捕捉した`CollectionGridPhysicalLoadOwner`へ委譲し、origin anchor、positionのentry/source/path、現在の論理path、accepted revisionを照合する。行世代やwanted revisionの一致は要求しない。typed restoreと混同しない |
| `main_grid_archive_transition_is_current` | Smart／Rating／Collection native ownerに委譲。通常のcopied archiveには追加行世代条件なし。RatingGrid ownerはExplicitの現行行activation |
| `smart_folder_transition_request_is_current` | 元navigation／request ID／pathを照合。typed Smart restoreに独立した行世代条件なし。SmartGrid分類は元indexを読むのでRowを維持 |
| `bookmark_open_owner_is_current`／startup | request ID／target／window leaseを照合。restoreへsource行世代を追加しない |
| `detached_grid_archive_open_owner_is_current`／completion | request sequenceとpreparing window leaseを照合。copy後にsource行世代を追加しない。copy前のDetachedGrid分類はindex依存 |
| subfolder adoption | 元共通証明をmove。copied root scanはSurface、現snapshot／reused metadataを読むrestoreはRow。別native行世代条件を重ねない |

## 音声画像の worker 境界 (§1.347、2026-10-08)

Local は既存 heavy queue、Remote は既存 heavy worker から同じ bounded Rust PIC/APIC reader を使う。FFmpeg input / 再生 decoder / ActivityGate は抽出経路に入れない。全 Audio 抽出・decode は本体と Remote の共通 `GlobalIoSemaphore` の permit 内で行う。共有 owner は indexer profile の 1 / 2 / 4 上限変更と throttle を保持し、上限縮小時にも既存 holder を取り消さない。

sidecar 出所は既存一覧準備 worker の共通 discovery で返す。履歴は entries と source map を一つの準備結果として、context / items generation / navigation sequence が合う場合だけ採用する。合成一覧の明示 refresh も既存の世代所有 worker で出所を再取得する。追加 catalog I/O・schema・prune は worker 限定、削除は admission / lease の境界で Local と Remote を同時に退役させる。一般媒体のdetails / batch / smart / EPUB / Remoteの遅延catalog openも受付時の証明を保持し、削除完了後の新epochへ乗り換えない。SourceOnly Remoteページはcatalogを必須にしない。Remote AIのsource callbackと共有PDF検証も同じ受付証明を必須引数で保持する。ZIP内RAWのCacheOnlyだけは通常RAWと同じ既存cancelでDeleting終了を待ち、一回の既存DB読取専用lookupを許す (元のwrite証明は更新しない)。[所有契約・全Remote入口監査](audio-album-art-plan.md#21-921f1e457-再レビュー-remoteの受付証明とcacheonly継続-2026-10-08)。


## master統合時の採用境界（§1.339 / §1.347、2026-10-09）

両側の採用契約を照合し、状態を減らして統合する。通常フォルダのprepared payloadは
sidecarのVecと完全な音声inventoryを保持し、prepare中にmap変更やprune enqueueを行わない。
成功installで全keyを正規化する。`AudioArtPrune`は完全inventoryと受付時のcatalog admissionを
既存sidecar continuationに保持し、hydration後に起動した新items世代のworker queueへ送る。
continuationの退役で未送信pruneも破棄し、旧queueや兄弟contextへ送らない。
Ratingのsidecarも、受付証明を通過したinstallで設定する。

ReadingHistoryは空のloading shellを準備・token検証し、直接移動とReplayの全入口で
`adopt_main_list_navigation`を一度だけ通す。採用後にコピー済みhistory entriesを既存の
source discovery Pendingへ渡す。完了callbackは既存`install_new_items`とidx失効で同じsurfaceを
hydrateし、正規化sidecar、rows、rating、tags、videoの既存setupを適用する。
surface generation、context、history、facet、検索入力・optionsと無関係なpending navigationは保持する。
適用中または待機中のCtrl+Fは、空shellのindices／worker結果を採用し続けず、送信済みspec
（query / target / OR mode）を新rowsに対して再実行する。specは既存`SearchPending`と完了した
typed filter payloadが所有し、入力欄のdraftから復元しない。検索入力・optionsを上書きせず、
未実行の入力だけでは検索を開始しない。追加のownerやpending flagは設けない。
一覧navigationの完全なinstallerは再実行しない。上の2026-10-08記録にある履歴entriesとsource mapの
採用は、この採用済みshellへのhydrationを指す。

shellの既存native generation / context / switch sequence証明をhydrationにも保持し、
遅延・置換済み結果を捨てる。新しいnavigation owner、rollback、pending mapは作らない。
worker spawn / disconnectのまれな失敗は、採用済みの空shellでlog・通知し、rollbackしない。

### P2追補：非同期一覧結果の公開所有（2026-10-09）

外部レビュー`8037fe3dc`のP2に対し、利用者が了承した根因修正の実装契約を記録する。
Global SearchのReady結果は、サムネイル、source map、件数、ratingを含むすべての副作用を
採用が成立したclosure内で適用する。準備結果や拒否された結果から一覧mapへpublishしない。

ブックマーク一覧構築の既存`bookmark_browser_pending`をowned worker wrapperとし、
main contextの安定したSurface leaseとswitch sequenceを一緒に保持する。
mainの成功したitems置換とQuick Folder切替で退役し、遅延結果はmap公開前に拒否する。
表示中のBookmarkを残すA/B記憶クリアでは、旧epochを退役してから同じ既存refreshを
新epoch／slotで再開始し、loading shellの行取得を完了させる。
同じBookmark一覧のsortはownerを維持・再束縛し、detached contextのmountでmain要求を取消さない。
本を開くBookmark resolverのnative request所有とは区別する。

状態削減として、遅い一覧処理のmodal化も検討した。通常の一覧閲覧・移動を待たせる必要はなく、
既存Pendingと採用closureに要求の証明・送信済みspecを持たせて所有を閉じる。
新しいnavigation request、rollback、別pending mapを追加せず、既存の非同期操作を維持する。


## 未変換 EPUB の表紙サムネイル (§1.794)

`PdfFile(.epub)` の自動タイル要求だけを型付きの印で識別し、サムネイル worker が
`NotConverted` を得た場合に `epub_cover_thumbnail` を呼ぶ。変換済み・本の中のページ・
フォルダの自動代表は既存 PDF 経路を維持する。Remote の表紙も同じ生成器を使う。
本自身のピンの代替は `PinFallback::EpubBookCover` とし、固定ページの `NotConverted` から
共通の `process_epub_cover_request` へ直行する。通常 worker へ再投入して変換状態を解決し直さない。
途中で変換が公開されても、抽出画像が PDF page 0 に替わらない。Folder / 書庫の `Automatic` は
従来どおり再投入し、scope の再帰 union を維持する。共通抽出は PDF provider と `cache_map` を受け取らない。
キャッシュは元 EPUB の FILETIME/サイズによる `audioart:<hash>:epub1:<basename>` で、
画像と表紙なしを保存する。mp3 と epub の完全在庫で既存の掃除を行う。
DB lookup は I/O 許可の外、miss 後の子プロセス起動とデコードだけ既存プロセス共有
`GlobalIoSemaphore` の Normal を取得する。待機中・取得直後・起動直前・子の待機中に
取消と表示範囲を確認する。worker `cover` は上限付き ZIP 読み取り、JSON 受信は 32 MiB、
画像は 16 MiB、cover の Job はプロセスごとに 512 MiB、子は総 10 秒。
中央ディレクトリの解析は zip crate に任せ、EOCD の宣言件数の事前検査はしない。
解析後の一意名の件数は 200,000 までとし、重複名の解析の資源は Job と期限で抑える。
inspect・convert と既存の `job_process::spawn` はメモリ上限なしを維持する。
100 ms の `wait_slice` は満了しても子を残し、取消と総期限で
Job を終了する。従来の `wait` の満了時終了契約は維持する。
`embedded_picture` は音声と EPUB の JPEG/PNG 上限付きデコードを共有する。
成功は hit/新規とも `FinalCache`、回転・切り抜き・編集なし。`epub_cover/extract` に ms・結果・
画像 bytes、`epub_cover/cache` に hit/absence/miss を記録する。
一時失敗は保存せずログと画像なし終端。表紙なしタイルはキャッシュ削除後の開き直しで再抽出する。
詳細は [設計](epub-cover-thumbnail-794-plan.md)。コンパイル・テストは共有 runner で確認待ち。

## 場所の階層ボタンの候補列挙（§1.999）

`ui_main/address_breadcrumb.rs` の `BreadcrumbListings` は main の場所欄に開いている
メニューの鎖だけを所有する。各 dir の要求を短命 `breadcrumb-scan` thread に渡し、
`folder_tree::sorted_nav_candidates_listing` が Ctrl ナビと共通の候補判定・同名整理・
ソートに、一覧と同じ隠し項目の規則を適用する。UI は `try_recv` と表示だけを行う。
ROOT の `update_frame` 後の共通末尾で、今 pass に描かなかった dir を取消・破棄し、
全画面やモーダルなど場所欄を描かない pass では owner 全体を破棄する。終了時も join
しない。結果は次回の開き直しへ持ち越さず、設定は最初のメニューを開いた時点で捕捉する。
計装は `nav/breadcrumb_list` と `nav/breadcrumb_open`。実装・検証の区別は
[設計書](breadcrumb-999-plan.md) と [引き継ぎ](breadcrumb-999-handoff.md) に記録する。

## 1. ワーカー一覧

### フォルダツリーの再照合（§1.686）

`App::folder_pane` はmain chrome所有で、ViewerContextBundleのswap/fork対象外。
一覧の`poll_external_rescan`は既存proofを通った`accepted_now`のEqual/Differentだけ、捕捉したmain identityと実folder pathをpaneへ通知する。defer/失敗/stale/非mainは通知しない。
nodeは成功cacheと排他的な走査状態を持ち、private Receiverの寿命で応答を相関する。走査中の通知はFollowUp一件に合流し、旧完了を捨てて次を一度実行する。
選択rootと到達できる展開parentの参加/離脱、同一drive実選択、pane/main再表示、options変更は同じ需要経路へ入る。表示中断は実main chrome描画有無とROOT可視状態から導き、pane走査だけを取消・未確認化する。監視session/ticket/lease/command channel、周期scan、UI待ちは追加しない。
完全scanはentry/file_type/分類失敗・取消を成功にせず、hidden除外前membershipをworkerで準備する。親成功の子孫整理はcomponent境界で行い、消失枝のprivate応答を失効させる。旧cache/退役payloadのdropは既存rayonへ渡す。詳細と検証は[更新設計](folder-tree-refresh-plan.md#10-設計レビュー検証記録)。

| ワーカー | 所有・通信 | 責務 |
| --- | --- | --- |
| `folder-pane-scan` | pane nodeごとのprivate mpsc/cancel、1 pump開始4件・採用4件まで | 実directory直下列挙・分類・hidden投影・6sort・membershipをworkerで確定。Queued残存中もUIは各passで短いrepaintを要求。需要離脱/options/reload/表示中断/Dropで取消し、UIはjoinしない。失敗は旧cache+row警告+logで終端し、同表示機会のretryをしない |
| `folder-pane-scan` (子の有無の確認、§1.941) | 同じnode所有・private mpsc/cancel。描画範囲の閉じた行だけ、demandの走査が無いときに表示順で開始し、生存thread数で同時2本まで | 表示される子を1つ見つけたら打ち切り「子あり」、無ければ空の完全な列挙、entry上限超過は不明。採用はnode 1つの書き換え (空の完全な列挙だけ従来のprune・cursor修復)。描画範囲・現在のツリーから外れたら取消。鮮度は親の列挙の採用で確かめ直す。詳細は[子の有無の設計](folder-tree-children-indicator-plan.md) |

### 一覧の遅延catalogと検索pool（§1.668、§1.741）

追加threadなし。既存generic poolの `ThumbnailCatalogProvider` が固定catalogと `LazyCatalogs` を所有する。
共通UI enqueueはI/Oなしで `ThumbStorageScope` と要求を作った分岐から
`RequestCatalog` (Fixed / Parent / CollectionSourceParent) と受付時の `CatalogWork` を固定する。
SingleFolder（Collection PhysicalSourceを含む）は明示的にFixed、Collection rootは§1.668の元親namespace、
MultiParentのピンなし画像/ZIP/PDF・EPUB表紙だけParentを使う。folder/pin/変換書庫/Stack/内部page/集約行、
音声/動画/Remoteは従来経路。EPUB fallback/RAW deferred/PDF catch-upも元の要求先/admissionを継承する。
受付後の遅延ピン解決でParentの表紙がピン付きになれば、同じCatalogWorkを保持して一覧のFixedへ切り替える。
外側キーは受付時に捕捉し、Parentのまま異なるキーへ派生した要求はstat/親lookup前にassert/logで止める。
種類（Collection元親/通常親）・path・cache dir・admission・RO/RWを区別した合計16 slotのLRUは
slot取得だけをlockし、OnceLock初期化・open/lookup/保存/closeはworker、lock外で行う。
pool/要求は所有contextのqueue/cancelに従い、最後のArcはworkerでdropする。

Parentは既存EPUB世代解決の後、一覧自身のメモリを要求キー/要求stampで先に引き、hitならstatしない。
miss時だけ通常scanと同じobserved（EPUBは解決済みgeneration）で親DBをRO lookupし、RAW再開ではobservedを継承する。
親DB hitと生成・保存時にはメモリを要求キー/要求stampで更新する。SourceOnlyは両lookupを省き、
CacheOnlyはstat/生成/保存をしない。stat失敗時の親DBは要求stampによるRO lookupだけで、保存しない。
`ThumbnailSaveTarget` が既存Fixed接続か親・種類・pool・受付epochを一つに保持し、実測policy/forceで
保存が確定した後だけRWを開く。非保存AutoはDBを作らず、実行中要求はLRU外に最大2接続を保持し得る。
ParentのPDF保存とobserved署名のある親DB hitのcatch-upも同じtargetのRWを使い、ROを書込へ転用しない。
Parentのメモリhitはstat/DB open/catch-upを省き、stat失敗のRO hitも補完しない。Fixedの補完は従来どおり。
clearを跨いだ要求の保存を受付admissionで禁じ、CacheOnlyだけ旧メモリを使わず一回RO継続する。

検索に入るprepareは、検索poolなら `Current`、それ以外なら置換元identity付き `Prepare` を捕捉する。
Prepareのworkerが `__search_results__` をopen/load_allし、新ownerへEverythingのfolder video-pin seedをcommitする。
ReadyはCurrentのownerまたはPrepareの置換元identityを照合し、変化していれば既存prepare再試行へ戻す。
Metadata/Everything共通の再試行経路でresourcesを取り直し、owner交換・admission変更後も新しいReadyを採用する。
採用はそのcontextのpool catalog型/channel/queue/cancelを一緒に置換し、同じ検索内のstreaming/rebuildでは維持する。
検索を閉じた元一覧の通常reloadも維持し、兄弟contextのrows/cache/generation/queue/cancelや共有epochは変更しない。
旧合成DB行は従来のメモリで読み、移送・追加statをしない。schema/hashの変更や一括移行もない。
catalog open/lookup計装は種類をfieldで区別し、Parent statと既存encode/save計装も記録する。
配置/寿命/削除familyは [catalog設計](catalog-design.md)、契約は [§1.741設計](search-thumb-parent-catalog-plan.md) を参照。

クリップボードの既定保存先は、App 起動後に `clipboard-capture-destination` thread が
process ごとに一度だけ Shell で解決し、共有 owner に結果を公開する。監視・設定画面・場所▼は
同じ結果を参照し、UI はメモリ上の解決済み値だけを読む。未解決の間は設定に「確認中」を表示し、
場所▼の項目は出さない。保存 worker だけ Condvar で待ち、世代変更・stop の通知で旧要求の待機を解除する。
旧要求を破棄したら後続の明示保存先要求を処理し、待機後にも保存世代を再確認する。
起動時の一時ファイル掃除は保存先が解決済みの場合だけ行い、未解決なら見送る。再試行は行わない。
Shell 呼出中の終了は待たない。

取り込み reader は最後の通知から 300 ms 新しい通知がなくなるまで、既存の wake channel で待つ。
待機中の通知は最新の要求・通知時刻・設定スナップショットに合流し、stop・設定世代の変更で待機を解除する。
この待機は相手アプリの複数回の書き込みを妨げないためのもので、受理の根拠は引き続き 3 sequence と世代の一致に置く。
開く前に既知の形式 ID の availability を確認し、除外形式・自身の印・ファイル類・既知の Office 形式・
有効設定と種別ごとの基準 sequence を満たす画像・HTML がない内容を読み捨てる。
候補でも要求・形式確認前・形式確認後の sequence が一致する場合だけ開く。不一致は開かずに既存の読み直し判定へ渡す。
通知のない読み直しは sequence の観測時刻から 300 ms 待ち、最新通知優先・同じスナップショット・1 回の上限を維持する。
除外した観測も同じ sequence 照合を通し、受理した場合だけ重複ハッシュを消す。
履歴フラグの値と PowerPoint prefix は開いた後の判定に残す。詳細は設計書 §5.2 の 2a / 2b。

小窓 thread は前面化せず、typed event と repaint (非表示メインには `WM_PAINT` の post) だけを
App へ渡す。クリック送信時に通知を応答待ちへ移し、同じ通知の「開く」は一度だけ受け付ける。
App は受付判定後だけ前面化し、拒否時は小窓の文面を差し替える。
小窓の受付拒否にメインのトーストや表示切り替え、後で開く保留処理は使わない。

HTML 監視では、reader が Clipboard を閉じた後に CF_HTML を解析し、検出時の
`SelectionSnapshot` を最新 1 件として小窓へ渡す。小窓は「画像を選んで保存」の typed event だけを
App へ送る。App は一覧・modal・Remote・移動準備の受付判定後に前面化して開き、拒否は小窓へ返す。
選択ダイアログが開いている間は新たな HTML 検出を無視し、Clipboard を読み直さない。

手動 Ctrl+V は UI 上では `IsClipboardFormatAvailable` による形式分岐だけを行う。
短命の `clipboard-capture-manual` worker が生データ取得・解析・画像の直接保存を担当し、
HTML の場合は準備済み snapshot を App の同じダイアログ受付へ返す。監視の抑止は適用しない。

HTML の取得・保存は App 所有 `CaptureFetchService` の固定 4 worker が共通 queue の
`Startup` / `Start` / `Fetch` / `Save` job を処理する。session ごとに Agent・resolver・接続プールと
開始時に解決した不変のページ区分を閉じ込め、各 redirect 段で宛先・参照元・残り期限を検査する。
取得原本・サムネイル準備・一時ファイル I/O は worker 上で行い、UI は bounded channel を poll し、
1 frame 最大 2 枚だけ texture 化する。保存も同じ worker pool で行い、専用の追加保存 thread は作らない。
`Fetching` → `Saving` の modal が並行する opens / navigation / close を止め、完了はトーストへ返す。
最小サイズは live Settings の変更だけを UI で行い、既存の設定保存経路へ委譲する。
session 取消で通知・未開始仕事を失効させ、最後の fetch / save owner が解放された後に
短命 cleanup worker が `data-dir/tmp/clipboard-capture/<session id>` を削除する。
残った一時ルートはサービスの初期化 job で背景削除する。静止時に polling repaint を追加しない。

| ワーカー | 実装 | 個数 | 用途 |
| --- | --- | --- | --- |
| AI 説明文モデルの管理 (V1-3b) | App の `VlmSetup` → `VlmAddon`、短命 scan/install/remove thread と bounded channel | 同時に1処理 (GPU 検査は別に起動中1回) | 設定／明示要求から lazy scan と GPU 検査。HTTP は新規の小さな VLM 専用 transport。Range 再開、取得量の上限、部分 SHA-256、連結後 SHA-256 を検査し、staging → packs → INSTALL_OK → active.json の順に公開。取消／削除は完了採用まで受付を閉じる。取得窓の寿命と owner を分け、閉じても completion barrier を保持。UI は cached view と非blocking poll のみ、静止時の repaint は追加しない。成功時に凍結した対象を作成ジョブへ一回渡す |
| AI 説明文の作成ジョブ (V1-3c / V1-4b) | `App::caption_job` → job worker → VLM client、命令／結果channel | App全体で1本、対象は1件ずつ | App が待ち行列と `Running` / `Stopping` の唯一の owner。worker は `Item(CaptionTarget)` / `Finish` を受け、署名確認・本の表紙解決・既存行の判定・decode・回転・縮小・推論・保存を行い、1件ごとの結果と完了を返して `request_repaint` する。進捗窓はmainのみのmodeless。App は結果を受け取っていない件を最大32件の窓に持って先に送る (§1.979)。`Finish` は `Running` → `Stopping` で1回 (最後の結果でキューも窓も空、または中止)。中止後に届いた結果も採用し、`Finished` で届かなかった窓の残りは数えない。中止後の結果は保存しない。fatal・切断・時間切れ・DB失敗は停止と通知、再試行なし。詳細は下の §3.2.3 |
| 自動タグの作成ジョブ (§1.946 AT1a/AT1b) | `App::auto_tag` → `ai::auto_tag_job_worker`、命令／結果channel | App全体で1本、対象は1件ずつ | `PreparingModel` を含む型付き活動の間はメタ情報importと排他。説明文ジョブとは独立。workerは共有 `AiRuntimeInitOwner` と実終了までの `LocalAiActivityLease` を保持し、メタデータを一度読み、1件ごとに外部sessionを借りる。canonical入力とPDF描画は `ai::image_job_input` で共有し、Taggerの合成までalphaを保持。専用tags.db接続の `BEGIN IMMEDIATE` 後に署名を照合し、自動出力だけを入れ替え、hiddenは保持する。App は結果を受け取っていない件を最大32件の窓に持って先に送る (§1.979、1件ごとにUIのフレームを待たない)。中止はflagとFinishで実行中/命令待ちの両方を止め、terminalを回収するまでStoppingを保つ。中止後に届いた結果も採用する。改名writer待ちには参加せず、UIはjoinしない。作成入口・取得確認・進捗窓はAT1bで接続。Changed通知はパネルと候補を失効し、一覧への接続はAT1d |
| 自動タグの辞書 (§1.946 AT1a/AT1b) | `App::auto_tag_dictionary` → `AutoTagDisplayStartup`、短命workerと結果channel | 起動時と明示的な読み直し | JSON読取・検証・逆引き作成はworker上。読み直し中も既存の不変contextを保持し、結果採用時に共通の表示設定版を1回進める。同時に1件の読み直しは、完了時のしきい値・上限・名前の表示を保ったまま辞書を採用する。警告はroot pollから1回通知。設定変更と辞書更新は共通経路でパネル・候補を失効しタグビューを閉じる。自動の再検索はしない |
| 自動タグの表示 (§1.946 AT1b) | `App::auto_tag_display` → `AutoTagDisplayCache`、要求／結果channel | App共通lazy worker1本、最大512件 | DB・画像署名・表紙・回転はworkerで読む。元の本のキーと比較用の表紙を区別し、epoch・項目の要求世代・表示設定版を照合し、Changed通知のキーだけを失効する。別項目の保存では読み取りを捨てない。読み取り中の回転も対象キーで失効する。clearは説明文と同じ入口、STORESとChangedも接続。終了時はchannelを閉じ、UIはjoinしない |
| 自動タグの編集 (§1.946 AT1b) | 既存 `tag_write_worker` のFIFO | 手のタグと同じwriter1本 | HideAuto・RestoreAuto・RemoveAutoRangeはAUTO_TAG_WRITESだけを進め、自動専用channelで変更キーと消去終端を返す。CopyAutoToManualは要求時に手のタグ受付・Undo登録を済ませ、実行時に自動の行とhiddenを再確認しDeltaへ渡す。自動専用結果を手のcache・サイドカー・Undo・件数集計へ流さない。改名は両方の結果を回収するまで待つ |
| AI 説明文の表示 (V1-4a / V1-4b) | bundle外の `App::caption_display` → 説明文専用worker、要求／結果channel | App全体でlazy起動の1本、cache最大512件 | 物理画像・本の表示開始時にread-only SELECTと署名／表紙の解決を送り、root pollで `epoch`／`gen` が一致する結果だけ採用する。再入場の読み直し中は以前の値を表示し、同じ表示中は送り直さない。workerは完了時にrepaintを要求し、終了はchannelを閉じるだけでUIはjoinしない。詳細は下の §3.2.4 |
| 自動タグの一覧の表 (§1.946 AT1d、§1.1038) | `MainAutoTagListing` → `AutoTagListing`、要求／結果channel | Main 所有の lazy worker 1 本 | 一覧のキーを UI で 1 フレーム最大 2,048 件ずつ準備し、不変 `Arc` で渡す。DB の一括読みは worker 上。世代・件数・表示設定版と要求番号が一致した結果だけを採用する。同じ stamp の読み込み中は受信口を保ち、書き込み通知を既存の `Refresh::Queued` にため、結果採用後に後続 1 回を要求する。手動の書き込みは期限／32 件の条件を使い、読み込み中は時計の repaint を予約せず、worker が成功・失敗とも Main を起こす。空き時間の書き込みだけなら通常のフレームで直ちに要求し、完了時の repaint も行わない。読み込み中に手動の変更が届いたら、結果の poll より先に完了通知を有効にする。stamp 変更は置換し、表示設定版の変更は既存の一覧再ロードへ戻す。採用は色候補の再照合だけを予約し、適用済み signature と確認を保つ。表の交換 (旧表の破棄を含む) と公開の行数・時間を perf へ記録する。終了時は channel を閉じ、UI は join しない。詳細は [設計・実装記録](auto-tag-listing-refresh-1038-plan.md) |
| 自動タグの入力補完 (§1.946 AT1c) | `auto_tag_suggestions.rs` → 専用worker、要求／結果channel | App共通lazy worker1本 | 入力と表示設定版をキーに、不変の辞書contextで英語・日本語を照合する。キューの古い入力は読み始める前にまとめ、失効・入力変更・版変更では受信口を捨てる。同じ版の作成・外す・戻す・消去・取り込みも既存の候補失効経路を通る。到着前は手の候補だけ表示。UIのDB読み取りを増やさず、終了時はchannelを閉じる |
| ローカル AI 説明文の推論 | 別 exe `mimageviewer-vlm.exe --serve` + `ai::vlm_worker::VlmWorkerClient` + stdin writer / stdout reader / stderr logger | client ごとに子 1 本、要求は直列 1 件 | EPUB と共通の `job_process` が suspended 起動 → kill-on-close Job 割当 → resume を行い、HANDLE_LIST でその子の標準入出力だけを継承する。16MiB 上限の u32 LE 枠に JSON 長・JSON・RGB8 を格納する。ジョブスレッドだけが呼び、hello 30秒・load 120秒・初回caption 120秒・以降60秒で待つ。image_failure は続行、fatal/不正枠/切断/期限超過は Job を kill して client を退役し、再起動しない。通常の中止は現在の1件の完了後に shutdown、アプリ終了は共有 kill handle で即停止。UI で join しない。GPU の判定は --list-devices を必要時に worker スレッドで1回実行し、最大の専用 VRAM のアダプター・LUID・総量・Vulkan 対応を起動中だけ保持する。詳細は [計画 §21](local-vlm-caption-plan.md#213-v1-1-の設計) |
| HTML 画像の取得・選択保存 | `std::thread` (`clipboard-fetch-0`〜`3`) + bounded result channel、session 最終解放後の短命 `clipboard-fetch-cleanup` | App 所有サービスごとに固定 4 worker | 起動時の一時ルート清掃、ページ区分と session 固有 Agent の準備、上限付き取得・ヘッダ寸法検査・原本ハッシュ・縮小画像準備、選択済み原本の背景保存を共通 queue で処理する。ダイアログごとに原本予算 2 GiB、画像ごとに実読取 64 MiB。保存 worker は自動 intent だけ月別保存先の背景解決を待ち、手動 intent は現在の実フォルダ直下へ保存する。最後の fetch / save owner 解放後に一時フォルダを背景削除する |
| 手動クリップボード取り込み | `std::thread` (`clipboard-capture-manual`) | process ごとに最大 1 要求 | Ctrl+V の画像 / HTML 分岐から短命 worker を起動し、生データ取得後に Clipboard を閉じてから解析・画像保存を行う。HTML snapshot と画像保存の完了・失敗は typed event と repaint で App へ返す。監視の設定世代・除外・重複抑止を参照しない |
| クリップボード画像・HTML の自動監視 | message-only window STA (`clipboard-capture-listener`) + reader STA (`clipboard-capture-reader`) + bounded 保存 worker (`clipboard-capture-save`) + Win32 / GDI (`clipboard-capture-popup`) | App / process ごとに各 1 | 最初に監視を有効にしたときに非同期起動し、両 OFF でも App 終了まで保持。起動時の読取はしない。通知ごとに不変 `Arc` スナップショットと request serial / sequence / 通知時刻を latest slot へ置く。reader は要求・直前・直後の sequence と現在世代の一致だけを受理し、不一致なら最新要求優先、なければ同じスナップショットで 1 回だけ再読取。開く前の 300 ms の合流待ちと形式 availability の除外判定は上記のとおり。clipboard を開いている間は上限付き生バイトのコピーだけを行い、閉じてから分類・デコード・ハッシュ計算を行う。保存 queue は 1 件に制限し、保存開始前に世代を確認する。開始済みの保存は完了まで行い、古い世代の小窓は表示しない。設定変更で小窓を隠す。UI は typed event と repaint だけを受ける。終了時は listener へ shutdown を post できた場合だけ join し、外部呼出中の reader / 保存 worker は待たない。切り取り監視とは独立。詳細は [clipboard-capture-plan.md](clipboard-capture-plan.md) |
| 旧 runtime / EffeTune 世代清掃 | `std::thread` (`runtime-cleanup`、短命) | 起動ごとに最大1本、portable／App単体testでは生成しない | core のstartup完了かつ初回egui frame後、UIはdata-dirと固定bundle pathを渡すだけ。workerが他SemVer版／inactive世代をcanonical confinement・全tree reparse検査後にbest-effort削除する。workerでprocess画像を一度だけ列挙し、候補内の実行中画像／同版別coreによる旧世代を保守的に保持する。全cooperative lockを削除しないruntime/.locksの永久fileに置く。候補の使用中lockをexclusiveで一度だけ非blocking取得し、版の抽出／公開lockも削除完了まで保持する。coreはexe所属版のshared leaseをrun入口から保持し、世代解決とpinはegui構築前／既存retry workerで実行。旧publisher互換lockも外側publisherの後で併用する。launcherは版directory作成前にshared leaseを取り、保持したままcoreの引き渡しeventまたは終了をOS waitし、core側は待たない。未確定reader／未知layout／current異常／busyは清掃を見送る。失敗はlogのみ、次回起動へ回す。清掃のtimer・retry loop・UI通知・終了joinは無い。詳細は[配布計画§10.2](effetune-integration-plan.md#102-v430-の配布同梱-2026-10-01) |
| 合成ビューの pin 資産更新 (§1.313) | `std::thread` + 既存 `metadata_import_refresh::run` | viewer context ごとに最新要求 1 件 | `CurrentViewRefresh::Pins` が変更コンテナ／動画集合を所有。同一 items generation の先行範囲を統合し、FS metadata・cascade DB・catalog DELETE・video pin read／seed write を既存 metadata worker 内で完了し、live cache を変更せず private map を準備する。完了は egui を起こし、mounted context／generation と cache／catalog／policy identity が一致する結果だけを既存 metadata-pin 適用へ渡す。UI terminal は DB handle を持たず準備済みメモリだけを採用する。無関係な Loaded 資産を保持し、token 交換時は変更／未完了動画の producer を再開する。置換・世代切替・retired context・App drop で cancel。同世代の metadata import が pin materialization を置き換える場合も、準備済み対象要求を確定して旧 context owner を取消してから successor worker を開始する。取消する unpin の可視 container keys は既存の無効化対象集合へ引き継ぐ。pin 以外の import や対象外 context は退役させない。詳細は [pin-reload-audit.md](pin-reload-audit.md) |
| Windows file clipboard cut 観測 | message-only window STA (`cut-clipboard-listener`) + OLE reader STA (`cut-clipboard-reader`) | process ごとに各 1 | production install は UI を待たず `Starting` を返し、同じ backend generation の reader / listener `Ready` が揃った時だけ `Running` にする。起動中の通知・読取結果は順序を保って後から適用し、失敗時は `Disabled` へ収束する。listener は `WM_CLIPBOARDUPDATE` を sequence と単調 request serialで latest slotへ発行するだけで、OLE/clipboard I/Oを行わない。readerが `IDataObject` を自thread内で読み、path正規化と不変集合構築を完了してApp-global reducerへ返す。sequence変更時は旧表示をPendingへ失効し、競合中だけ上限付きbackoffで再取得する。SetData完了もprivate tokenで同じreducerへ入りrepaintを要求する。終了時はlistenerを解除・joinし、起動中または外部COM内で停止不能なthreadは無条件joinしない。testの既定backendはinertで、実clipboard/HWNDを作らない |
| 類似索引の検索配列 | `std::thread` (`similar-array-owner`) + 一つの state mutex / Condvar、要求ごとの ack channel | 有効 manager の固定 data_dir ごとに1本、未要求時はI/Oなしで休眠 | base load/rebuild/compaction/replace・snapshot/revision採用・history pruneを直列実行。後着refreshをpendingへ保持し、公開→到達ack→永続base cutoffまでprune。root/除外/passwordの変更でloadを捨てない。UIはensure/状態読取/close通知のみ。Faultedは公開済み配列を保持し再起動を案内、closeはUIでjoinしない。詳しくは[所有計画・検証記録](similar-index-array-owner-plan.md#16-実装記録) |
| 類似候補の長押し画像準備 | `std::thread` (`similar-preview`) + request専用mpsc/cancel | viewer ownerごとに実行中1件（取消drainを含む）＋最新待機1件 | `SimilarPanelState.preview` が要求・表示gesture・assetを所有し、既存viewer bundleと交換する。workerは毎pressのsource stamp確認と必要時の通常画像/ZIP/PDF decodeを行う。release/focus lossは表示だけを終了し、同じ要求の有効な遅延完了は隠れたcacheとして受ける。source/page/session変更やcloseは当該ownerを失効し、取消中に次workerを重ねない。ROOT updateがmounted/AtRest双方の終端をpollし、worker完了がROOTを一度起こす。UIはDB/ファイル待ちやdecodeを行わない。R4段階検証の現況は [レビュー修正記録](duplicate-detection-review-fixes-20260907.md) を参照 |
| サムネイル (通常) | `std::thread` + mpsc | `parallelism - 重I/O` | Image / ZipImage / PdfPage の軽いデコード + PdfFile のフォルダ代表画 (PDFium pool への IPC 待ちなのでメインプロセス内 CPU は消費しない。起動時に設定された PDFium pool の並列度を活かすためここに置く) |
| サムネイル (重 I/O) | `std::thread` + mpsc | 1〜2 (総数 ≤4 なら 1) | Folder / ZipFile の全体走査 (本物の同期 I/O。`fs::read_dir` 再帰探索 / ZIP セントラルディレクトリ読み込みなどメインプロセス内ブロッキング) |
| 製本並べ替えサムネイル | `std::thread` + mpsc | 最大 4 in-flight | 本の並べ替え専用ビューの焼き込み済みページを小サムネとして先行 decode。通常グリッドのキャッシュ/drag-out 経路とは分離し、UI 側は結果 backlog から `load_texture` を 1 フレーム 1 枚だけ実行する |
| 削除確認の容量計測 | `std::thread` (`delete-measure`) + mpsc + `AtomicBool` | 確認段階ごとに 1 本。取り消し済み worker は停止まで残り得る | `DeleteConfirmStage::Measuring` が受信と取り消しを所有し、複数対象にフォルダを含む通常確認か 101 件以上の通常確認の承認後（確認省略設定では 101 件以上なら最初から）に全対象を順に普通の親か判定し、実物の大きさをドライブの根ごとに集計する。親の判定は worker だけで行い、親フォルダごとにキャッシュする。リンク・recall/offline・読めない物は数えられない。走査は削除 worker と共通で、項目数の打ち切りは区切り側だけに使う。取り消しは結果より優先し、キャンセルボタンは押した時点で中止し、閉じる時に token を立てる。容量内か 100 件以下で数えられなかった場合は削除を始め、超過か 101 件以上で数えられなかった場合は同じ画面で改めて承認を求める。警告の初回描画では承認キーを消費し、削除ボタンを無効にする。詳細は [削除設計 §1.1451](book-delete-recycle-1446-plan.md)。 |
| 本の構造操作 | 既存の短命製本 worker + mpsc、App の `BookStructuralOp` | process 内の構造操作は受理から採用まで最大 1 | FS 前に受理済み producer の完了を UI frame で静止させる。FS 確定後の STORES 移行・preview ファイル配置・削除 purge まで同じ worker が所有し、完了採用は記憶内の失効と既存 service FIFO への移行要求を行う。専用 retry/journal/常駐 worker は追加しない。詳細・検証結果・保留事項は [本のキー移行計画](book-key-migration-plan.md) §8 |
| フルスクリーンロード | `std::thread` (使い捨て) | 1 枚ごとに spawn | フルサイズ画像デコード + アニメ展開 |
| RAW 現像 | App 共有 `RawDevelopExecutor` | 設定 1〜10、既定 3 | High / Normal / Background の優先度付き LibRaw Full / half 現像。RAW fullscreen worker は ZIP/verified bytes を fs scheduler permit 内で解決し、permit を返してから Full の結果 channel を待つ。fs ticket の cancel flag は permit 解放後も executor job と共有し、executor ticket は context-owned `fs_pending` が保持して prefetch → displayed の High 昇格と cancel を行う。UI drop は queued job を取消し、実行中 native call は join しない |
| 通常／perf log | `std::thread` (`log-writer`) | processごとに一つ | 全ファイルI/O・通常batch即flush・perf250ms flush、有界非blocking受付、drop summary、barrier／snapshot、終了合計2秒 |
| Windows の終了通知 (§1.1448) | `std::thread` (`mimv-session-end`) + 非表示トップレベル窓 (`mImageViewer.SessionEnd`) | 通常 GUI の最初の process に 1 本 | `WM_QUERYENDSESSION` は即座に許可。確定した `WM_ENDSESSION` で終了の印、単一起動 shutdown event の合図、最初の受信から最大 4.5 秒の待機を行う。取消ではログのみ。通常終了時に join しない |
| log排出確認 | `std::thread` (`log-delivery-control`) | perf有効processごとに一つ | current-user DACLとremote拒否の専用named pipe。完了ACKだけを返し、UIやRemote operationへ配送しない |
| 診断ZIP | `std::thread` (`diagnostics-export`) | Appに一要求 | Desktop解決・barrier待ち・snapshot読取り・圧縮・ZIP flushをworkerで実施。App終了は要求をretireしjoinしない |
| PDF ワーカー | **別プロセス** (`--pdf-worker`) + 各プロセス専用のディスパッチャースレッド | 設定 3〜10、既定 5 (うち 1 を Critical 予約) | PDFium は非スレッドセーフ → マルチプロセスで並列化。設定は App 起動時に static snapshot へ固定し、遅延初期化時には読み直さない。要求は JobQueue に enqueue。同時 open は 3 件 (背景は 2 件) に別途制限する (下表 `pdf_pool.queue` 参照) |
| PDF ページ列挙 | `std::thread` (`pdf-enumerate-nav`) + `PdfEnumerateCoordinator` | 実行中の `(実読込パス, password, want_direction)` ごとに 1 | 通常 PDF と固定済み EPUB は I/O 無しで読込パスを得て UI 呼出中に待ち手を登録する。新ハンドル受領後に旧ハンドルを捨てる App の handoff でも同じ要求に合流する。未固定 EPUB は背景スレッドで source stat・DB 照合・合流登録・要求エンコードを行う。固定表 mutex はメモリ検索だけを保護し、stat・DB 照合中は保持しない。PDF pool は列挙スレッドで遅延初期化する。登録前 cancel・spawn 失敗も receiver を完了させる。合流した全 waiter へ `PdfReadError` (`PasswordRequired` / `NotConverted` / `EpubUnavailable` / `Other`) を型を保ったまま配る。1 waiter の離脱では他を維持し、全 waiter が離れた時だけ source request を cancel する。EPUB の方向は世代行から、通常 PDF の方向は要求時だけ PDFium の追加 open から応答に載せる |
| PDF メタ catch-up / 隣接 prefetch | `std::thread` (常駐、`pdf-meta-catchup`) | 1 | `pdf_meta` テーブルへの背景書き込みを統括 (v1.0.0)。WebP cache hit で render_page を skip した PDF (= アップグレードユーザーの既存サムネ) の `pdf_meta` 補完 (`MetaOnly`、low lane) と、`load_pdf_as_folder` 直後の ±1 隣接 PDF の page 0 render + WebP 温め (`NeighborPrefetch`、high lane) を、`CatchupQueue` 経由でシリアル処理する。重複は pending HashSet で dedup、low → high の優先昇格あり |
| mIV Remote Page 最終合成 | 既存 `remote-ipc-worker-*` heavy lane 上で同期実行 | server ごとに 1〜2 本、うち prefetch 最大 1 | Page 要求ごとに committed な mask / local-adjust / conceal / page / favorite / global 補正 / comic / export-crop を DB から読み、raw decode 後の `ColorImage` を共有 edit-source executor、共有 `FinalCompositePlan`、comic、crop の順に通して turbojpeg q85 の JPEG にする。protocol v29 では container address、物理表示 slot、見開き相手 address も受け、既存 `view_trim.db` の read-only handle から `None` / `Book` / enabled `Page` / `Auto` を本体と同じ優先順位で解決し、最終合成 cache の後かつ resize / JPEG の前だけ表示 crop する。`Auto` は補正前 raw raster を走査し、`page_key + source mtime/size + target_px` の 64 件 LRU へ `None` も含めて保存する。見開きは自ページを先に登録し、相手 miss 時は待機せず同じ worker / cancel token で相手の full-page raw decode だけを行うため、heavy worker 1 本でも deadlock しない。したがって合成済み pixels LRU は表示トリム前を保持し、bbox を composite cache key に含めない。端末からの書き込みは後段。App の cache / `egui::Context` は触らず、remote が read-only DB handles、合成 cache、App-installed `RemoteAiExecutionBridge` 経由の singleton Runtime / ModelManager、合成済み pixels LRU (8 件 / 128 MiB)、stamp / parsed LUT cache、session operation cancel token を所有する。`ContainerEngine` は別 Runtime を持たない。worker 起動時に DB open が失敗した handle は Page ごとに再 open し、一過性失敗を latch しない。新しい prefetch と foreground は進行中 prefetch を cancel し、decode / edit / colorize / executor 境界が同じ token を見る。cache key は source stat、target_px、edit snapshot SHA-256、解決済み全補正と LUT entry を含む。target は端末別の画質設定（8192 / 4096 / 2048 / 1024、既定 4096）から決まり、先読みも同じ target で前方 3 / 後方 1 ページを直列取得する。staged MI-GAN を含むため Page IPC transport timeout は 10 分、各段時間は `remote_ipc: edit_materialize` / `remote_ipc: final_composite` log に出す。詳細は [web-remote-left-panel-plan.md](web-remote-left-panel-plan.md) の段 1 実装結果 |
| mIV Remote AI job | `RemoteAiJobRegistry` + job ごとの `std::thread` (`remote-ai-{job_id}`) + trait `RemoteAiExecutor` | 通常は client ごとに nonterminal 1 件。supersede 時だけ旧 executor の cancel ack まで一時重複し得るが、共有 `AiRuntime` が推論を直列化 | POST は 2 秒の admission 期限内に registry へ登録し、`WaitingForLocalDrain` から `SessionOperation` が active になった後だけ executor を dispatch する。`RemoteAiJobLease` が executor の終端 / cancel ack まで operation を保持するため、disconnect / supersede / background expiry は既存 drain barrier に参加する。state / recoverable / cancel / result の参照 IPC は operation を増やさず、terminal metadata と Finalizing 済み JPEG bytes を 10 分読める。executor は worker 側で source / edit / settings snapshot を取得し、共有 canonical decoder → MI-GAN → `ai/final_pipeline` → final composite → comic / crop → 1 回だけ resize / turbojpeg q85 encode の順に処理する。native AI LRU は local cache と分離するが、上限は既存 `retained_final_ai_cache_max_entries` / `_max_mib` を使う。公開直前に worker が snapshot を再取得し、不一致は `Superseded` として公開しない。見開きはページ別に `Ready` / `NotApplicable` を持ち、aggregate は全ページ対象外でも `Ready`、実行失敗だけ `Failed` とする。session presence は `Foreground` / `Detached { since }` の typed state で、nonterminal job 中の liveness timeout は PC ownership を維持したまま detached へ移り、同じ client の接触で foreground 復帰する。SPA は foreground 500 ms、通信失敗 1 / 2 / 5 s の state 取得だけを行い、background timer を止め、復帰時は recoverable を先に照会する。最終 activity から 10 分で `BackgroundExpired` cancel + drain に入る |
| mIV Remote service lifetime | `remote-service-owner` worker + owned child + stderr reader + remote の既存 IPC maintainer | opt-in 時に owned child 最大 1。外部起動分は所有しない | local-only / current-user-only の named pipe server は core 起動中常設する。設定ダイアログの OK は希望状態を channel へ送り、専用 worker が同じディレクトリの remote exe を開始・終了するため UI thread は spawn / kill / wait しない。子には同じ `--data-dir` と `--managed-by-core` を渡し、Bearer token を含む stdout は破棄する。通常終了は owner が owned child を kill / wait してから IPC server を閉じる。強制終了時は管理 marker を受けた remote だけが IPC 接続不能の累積 15 秒で自ら終了する。marker のない手動起動は 250 ms〜5 秒 backoff で無期限に再接続を待つ |
| Susie ワーカー | **別プロセス** (`mimageviewer-susie32.exe`、32bit ビルド) + ディスパッチャースレッド | 3 (設定で 1 に落とせる) | 32bit の Susie 画像プラグイン (`.spi`) をロードし IsSupported/GetPicture を呼び出す。プラグインクラッシュの隔離も兼ねる。`get_pool` の初期化待ちは待機開始から絶対期限 5 秒 (lib unit test は 100 ms)。早期 wake でも期限を延ばさず、init / reload / timeout fallback は pool 公開後に全 waiter へ通知する |
| AI runtime 初期化 | `std::thread` (`ai-runtime-init`) + `AiRuntimeInitOwner` の Mutex / Condvar | GUI process 全体で constructor 1 回 | App 構築後に worker を開始し、DLL 展開と `ort::init_from` を UI thread 外で行う。App / Remote / materializer は同じ `Arc` owner の `Ready` / `Failed` terminal だけを消費する。background consumer は request cancel / generation を見ながら Condvar を待ち、App の UI producer は毎 frame snapshot を poll する。初期化中の final AI は provisional composite を保持し、terminal repaint 後に job が無ければ Ready へ投入または Failed 完了へ再評価する。spawn failure / panic も Failed を publish し、owner 外 constructor と process 内 retry は行わない |
| AI 推論 (final pipeline) | `std::thread` (`final-ai-worker`, 常駐) + 優先度キュー (`AiJobQueue`) + 共有 mpsc | 1 | final AI (upscale/denoise) を `AiJob` キューから逐次処理。`AiRuntime` の sessions Mutex が全推論を直列化するため worker は 1 本で十分。**モデルロード (`acquire_model`) / 推論を worker スレッド上で実行し、UI スレッドは sessions ロックに触らない** (= per-job spawn だった旧設計の「UI THREAD HANG: 推論ロック飢餓」を解消、§3.2.1)。優先度は Display(表示中ページ, LIFO) → Prefetch(先読み, FIFO) |
| AI モデルの自動解放 | `std::thread` (`ai-idle-release`) + `AiUseTracker` (`UseTracker` の別名、`Mutex` + `Condvar`) | 0 or 1 (AI runtime の初期化を始めた時に 1 回) | AI を 5 分使わないか、トレイ格納の要求で、使っていない本体・外部モデルと TensorRT worker を外す。眠っている間は runtime の強い参照を持たず、owner の drop で終わる。詳細は 3.2.1 |
| 動画 GPU の自動解放 | `std::thread` (`video-idle-release`) + `UseTracker` (`Mutex` + `Condvar`) | 0 or 1 (共有 D3D11 device の作成時) | AI とは別の tracker。共有 GPU の最後の利用から 5 分で未使用の面を外して `Flush` する。使用中の面が残れば 5 分後に再度外す。眠っている間は device の強い参照を持たず、device の drop で起きて終わる |
| 動画 GPU のトレイ格納時解放 | `std::thread` (`video-tray-release`) | トレイ格納ごとに 1 本 | 再生中も未使用の面を外して `Flush` する。5 分の解放とは独立し、UI は D3D11 context の lock を待たない |
| パラパラ再生の AI 拡大 (§1.995 §23) | 専用の準備 / 書き出し worker から `BookAiSnapshot` runner を直接呼ぶ | AI の読み込みは 1 本 | UI は材料・共通 runtime owner・`LocalAiActivityLease` の写しを渡すだけ。lease は初期化待ちから worker の実終了まで保持する。auto の拡大だけを使い、既存の sessions Mutex で他の推論と直列化する。準備は止めたコマから一周し、AI 出力を表示面・予算に縮めて容量 8 の channel へ送る。取消は同じフラグを runtime 待ち・タイル境界で確認する。AI の失敗は `AiFailed` で準備を終了し、UI が元の画像の準備へ戻す。書き出しも原画像から拡大し直し、失敗は書き出し全体の失敗とする |
| 深度推論 (3D 写真・段 A) | `std::thread` (`depth-estimation`, 常駐) + `Mutex + Condvar` 最新 slot + 要求ごとの mpsc | 1 (process 共通) | 共通 runtime owner の取消可能な初期化待ち、固定 504² DA3 推論、guided 前処理・f16 化。pending Drop / 同 context の新要求で取消、別 context の active は保持。lease は実終了まで、結果は要求元 viewport へ repaint。viewer 接続は段 B |
| カラー化 / 最終エフェクト | `std::thread` (`miv-final-effect-{idx}` / `miv-final-effect-prefetch-{idx}`、要求ごとの短命 worker) + 個別 mpsc | 表示要求 + 背景先読み最大 1 本 | final AI / sharpen 後の `ColorImage` に、モノクロ系判定、スクリーントーン濃淡変換、階調カラー LUT、ポストフィルタを順に適用する。AI と共通の前後枚数を候補にし、ページ送りでは従来どおり、連結読みでは `fs_vertical_cache_keep_set` との積に絞り、実テクスチャ会計が共有 pool 由来の LOW 未満のときだけ遠方ページを先読みする。厳密可視の前後 1 ユニットの準備帯は LOW をバイパスして非表示ページを 1 枚ずつ先行処理し、色調補正・smart sharpen も worker 上で行う。可視ページの表示要求は水位をバイパスする。先読み／表示開始時とも無着色の provisional texture を upload せず、完成結果だけを `final_composite_cache` へ upload する。表示要求が先読み中の同じ key に来た場合は job を昇格して再利用し、同一 viewer のページ送りでは完成まで直前ページを holdover する。連結読みでは keep-set 内の各表示済みページがページ別 transition texture を持ち、raw source 差し替えや incomplete → complete 再合成で live final が一時的に消えても黒い読込表示へ戻さない。complete final の GPU 登録後に差し替え、keep-set 離脱時は旧 texture も破棄する。ページ入場だけでは完成 cache / pending を破棄しない。別 key の表示要求、設定変更、keep-set 除外、context close / drop では `Arc<AtomicBool>` を立て、`items_generation` と composite key が一致する結果だけを採用する。pending map とページ別 transition は viewer context の swap / park と一緒に所有権移動するため、別ウィンドウの要求や表示を誤って共有しない |
| edit materialization (local / conceal) | `std::thread` (`local-adjust-render` / `conceal-materialize`、要求ごとの短命 worker) + idx 別 mpsc | viewer context 内で idx ごとに最新 1 本。可視ページが複数なら別 idx は並行し得る | source 解像度 edit chain の lazy LocalAdjust DB / JSON load、mask resize、local compose、および Conceal DB read、deflate / JSON decode、shape raster、conceal compose を UI thread 外で行う。local と conceal は同じ `local_adjust_pending[idx]` slot を共有し、後段が必要な local 完了前に conceal を誤った下位 source へ合成しない。CPU 結果だけを返し、generation / key を UI 側で検証した後、共通予算で 1 フレーム 1 枚だけ GPU upload する。詳細は §3.2.2 |
| AI 消しゴム (MI-GAN inpaint) | `std::thread` (使い捨て) + mpsc | preview/commit ごと | erase ツールの補完推論 (`erase_inpaint_pending`、final pipeline とは別経路、§3.3) |
| Ctrl+E エクスポート | `std::thread` (`ctrl-e-export`) + mpsc | ダイアログ確定ごとに 1 本 | UI スレッドで固定した `CompositeSource` / `BakedEditSnapshot` / preset を使い、worker で decode・選択した焼き込み段までの合成・見開き結合・倍率変更と JPEG/PNG/WebP 保存を順番に実行する。表示 cache の画素は使わない。元画像メタデータ転記と `create_new` 書き込みも worker 側で実行し、キャンセルは各エントリ開始前に `Arc<AtomicBool>` を確認する |
| 画像の結合 | `std::thread` (`image-combine`) + mpsc | CombineSessionごとに1本 | UIは既存のbatch snapshot準備を6ms予算で送る。workerはsnapshot・合成寸法・小さな画像を保持し、最後のRender要求だけを描く。書き出しは同じsnapshotを再利用し、原寸画像は1枚ずつ処理する。取消は画像ごと・合成内・encode前・書込直前まで。書込開始後は完了を返し、combine.dbへ構成を保存する。置き換えは一括エクスポートと同じ書込・mtime処理を使う。Stepは成功件数へ加えず、終端と切断でsessionを解放する |
| 結合のやり直し・索引 | `std::thread` (`image-combine-reopen` / `combine-index`) + mpsc | 読込要求ごと | 再読込workerが構成・素材の存在・個別補正を読み、UIは一覧と共通の規則でsnapshotを準備する。ReopenLoading/ReopenMissingもモーダルで、Esc/×は待たずに受信口を破棄する。索引はキーだけの全件読込で、書込完了・STORES変更・行なしの再読込後に更新し、最新世代だけを採用する |
| 編集を反映した画像のコピー | `std::thread` (`clipboard-edited-copy`) + mpsc（`edited_clipboard_copy.rs`） | App 全体で pending 1 本 | Ctrl+E と共通の source / 編集 snapshot を専用設定の段まで合成し、見開き結合・matte・CF_DIB 書き込みを行う。新要求は旧 cancel を立てて結果 channel ごと置き換える。worker は終端まで AI activity lease を所有し、成功・失敗・取消の終端で結果送信後に ROOT repaint を要求する。常時 timer は置かない。要求側は writer mutex を待たず、書き込みは OpenClipboard 後・EmptyClipboard 前に mIV 世代と OS 世代を検査する。編集 DB / sidecar には書かない。詳細は [clipboard-edited-copy-plan.md](clipboard-edited-copy-plan.md) |
| 外部受け渡し準備 / 実体化 | UI の frame cursor + `std::thread` (`external-tool-materialize`) + mpsc | 単一 owner の Preparing → Confirmation → Materializing → Launching。cancel 済み旧 worker は drain 中のみ重なり得る | Preparing は一覧 index / context / items generation / typed source identity を保持し、表示順・Stack・編集 snapshot を 128 entry / 2ms に分割する。所有 context の mutation / close で準備を破棄し、別 context の変更は無関係。具体的 source が確定した後は明示 cancel / supersede の既存契約を維持する。worker は補正 DB read-only、ZIP read、source stat、画像 / PDF / 動画 frame decode、見開き・編集合成、encode、リスト生成、process / Shell Invoke を行う。実体化後は UI の frame tail の launch ACK を待つ。新規メディアとリストは `create_new` の request-owned RAII lease が持ち、起動成功時だけ process 所有へ一緒に移す。画像の cache hit は process-owned 借用、リストは cache key を作らず起動ごとの別名。keep_temp は双方の終了時削除に適用する。孤児回収 / 終了時 cleanup の短命 worker と reparse point 非追従を流用し、worker / 削除 timer を増やさない |
| 操作カスタマイズ共有 / 世代取り込み | `std::thread` (操作ごとの短命 worker) + mpsc | 「設定の復元」ダイアログ中に最大 1 本 | 過去世代 DB の一時コピーと読み込み、`.mivkeys.json` の読み書き、取り込み前の自動退避を UI スレッド外で行う。UI は native ファイルダイアログでパスを選び、50ms polling で結果を受け取ってから差分表示またはライブ適用する |
| サブ展開 snapshot | `std::thread` (`subfolder-expansion` / `subfolder-view-prepare`) + mpsc | 最大 1 scan + 1 prepare | 現在地以下の画像 / 動画、ZIP/PDF 本体、設定上の画像フォルダ本を共通 recursive snapshot walker で列挙する。ZIP/PDF 内部は開かない。`GlobalIoSemaphore` Normal priority を通すが、利用者が開いて待つ前面走査なので `ActivityGate` の idle 待ち・一時停止は適用しない (§1.994)。`Arc<AtomicBool>` で cancel、generation で stale 結果を破棄する。大量ソート、metadata 構築、コンテナピンの一括照会も worker 側で行う |
| スマートフォルダ snapshot | `std::thread` (`smart-folder-scan` / `smart-folder-prepare`) + mpsc | 最大 1 scan + 1 prepare | `GlobalIoSemaphore` Normal priority を通すが、利用者が開いて待つ前面走査なので `ActivityGate` の idle 待ち・一時停止は適用しない (§1.994)。保存済みの複数ルールを OR 結合し、ルールごとの実検索元 / 再帰指定からフォルダ / 画像 / 動画 / 音声 / ZIP / PDF / 対応アーカイブを列挙する。各 `read_dir` の候補へ通常一覧と同じ同名ファイル規則を物理フォルダ単位で適用してから保存条件を判定し、動画 sidecar は full-path key の snapshot で表示準備へ渡す。★ / タグ / 編集状態と一覧復元用の個別編集状態は prepare worker で exact-key batch 取得し、変換アーカイブ対応表、catalog、固定代表も同 worker で準備する。開始時に snapshot した現在の全体ソート順と定義固有のグループ化単位でフラット一覧を構築し、UI は同期 DB I/O をせず完成 snapshot だけを install する。削除は scan 開始世代以後の tombstone を成功 snapshot へ適用してから破棄し、全 source 失敗では保持する。★ / タグ / 編集状態・定義変更は再 prepare する。通常一覧のソート順・サムネイル / 詳細表示は上書きしない。定義変更・移動・終了時は cancel、generation と定義 snapshot の一致で stale 結果を拒否する。cancel時はreceiver内に到着済みの巨大な`Done`結果と大件数確認待ちsnapshotをpending所有者ごと専用drop workerへ移し、UIスレッドで破棄しない |
| 保存コレクションroot prepare / サムネイル | actor snapshot + `collection-grid-prepare` / `collection-navigation-prepare` worker + viewer bundle thumbnail pool + session専用video worker | viewer contextごとにprepare最大1、通常pool、video最大1 | exact collection revisionを物理sourceへ分類し、複数folderの動画sidecarを最大64 parentまで通常folder規則で列挙し、正規化full-path mapとvideo pinのread-only batchを同じ取消可能prepare結果に含める。worker は Auto 比率の eligible 件数を immutable scalar として確定し、サムネイル source は再利用用 retained `Arc` と今回表示用 live map の両方を worker 上で構築して UI へ move する。warm navigation でも live map の複製は preflight worker が行う。保持上限 64 MiB を超える pin payload は identity だけを残す `Oversized` とし、同revision移動でも全 prepare へ戻す。cancel時は途中mapをpublishしない。root installはbundleのitems generation / channel / cache / queueを更新して通常画像・container workerを再spawnする。video workerだけは`CollectionGridSession`専用cancelを持ち、refresh・surface退出・context dropで停止する。session dropは別synthetic surfaceが再利用するbundle共有pool tokenをcancelしない。watch更新とlatest再生root着地は同じprepare結果を使い、`ThumbMsg.items_gen`一致だけを採用する。Remote read-onlyは同じsidecar探索helperを使うが既存64-parent cap、順序、fallback、wireを変えない。 |
| 保存コレクション actor | `collection-store` 常駐 thread + bounded command channel | App 全体で 1 本 | `collection.db` の定義・参照・順序を直列更新し、revision watch を配信する。起動時は既存 DB を read-only 検証する。mutation は同じ actor で read-only prepare により NoOp / Reject / Write を確定し、各 session 最初の Write だけ transaction 外で WAL 込み世代 backup を試した後、短い transaction で revision / identity を再検証して適用する。revision 0 かつ空の未編集 DB は空 backup を作らず、最初の成功 Write 後に backup を arm する。通常 backup 失敗はログ後に変更を続けて再試行せず、v1 / unversioned の schema migration 前 backup 失敗は起動を止める。単一 read transaction の全件書き出し snapshot を worker へ渡し、UI thread は DB を直接読まない |
| 保存コレクション import / export | 短命 worker + mpsc + cancel token | ダイアログの単一操作 owner ごとに最大 1 | import は最大 32 MiB + 1 byte まで読み、非空 50,000 行を超えると全体拒否する。parser worker が immutable preview と accepted / invalid 件数を同時に確定し、UI は各 frame で全行を数え直さない。確認後は候補全件を分類してactorへ渡し、重複・検証・10,000件上限の最終判定はactorが行う。残り枠表示は説明値である。単件・全件書き出しは編集可否とは別のread admissionを使い、UI thread 外で有効順をUTF-8 BOM付きtextへ直列化する。全件は新規フォルダへ各ファイルを作った後、同じsnake_caseのsort wire名を使うBOM付き索引を最後に公開する。取消・close・遅い応答を同じ typed operation が退役させる |
| Collection Auto 比率 cache | `std::thread` (`collection-auto-aspect-cache`、常駐) + mpsc、root prepare worker からの期限付き Get | App 全体で DB actor 1 本。prepare Get は最大 100 ms | UUID 専用 table の Get / Upsert / Forget / Count / Clear / age-prune は単一 actor queue で処理する。Get、Upsert、Forget と管理操作の admission は短い送信 lock で直列化し、clear 前の遅着結果は epoch で、catalog / Delete 応答後の遅着 lookup・record は process-lifetime の retired UUID 集合で拒否する。Forget は対象 UUID だけを FIFO で削除し、別 Collection の row / map を維持する。App は ID→確定値のメモリ map を持ち、同一プロセスの再訪を即復元する。cache manager worker が Collection 応答と従来の folder table 操作を合算する。actor 不調でも folder/catalog/tile の整理を続け、合算件数を不明・結果を部分失敗として報告する。UI thread は UUID SQLite を読まない |
| content identity 台帳 | `std::thread` (`content-identity-recorder`、常駐) + mpsc | 1 | 編集・表示状態・★・タグの確定通知を受け、metadata、A1 の段 1 / 段 2 hash、`content_identity.db` 更新を UI thread 外で行う。検出設定とは独立して常に記録し、同一 `(file_key, size, hashed_mtime)` は再 hash しない |
| content identity 検出 | `std::thread` (`content-identity-index-load` / `content-identity-detect`) + mpsc | 設定 ON 時に index load 最大 1、開いた物理フォルダごとに detect 最大 1 | 起動時の台帳 snapshot を size 索引へ読み、通常の物理フォルダ走査完了後に段 0 を UI 側メモリだけで実施する。通過項目だけ `GlobalIoSemaphore` Low の detect worker が A1 の段 1 / 段 2 hash を再利用する。`STORES` 経由の rename / hard purge / orphan cleanup が `edit_origin` を commit した完了通知では旧 snapshot を Loading で即時 gate し、folder worker を cancel して Low priority で全件再読込する。再読込中の writer 完了行は queue へ merge し、段 0 に DB I/O を加えない。フォルダ切替 / 設定 OFF / App drop で cancel し、各 target 前、Low permit 待ち、各 read 前に token を確認する。結果は folder key + items generation + 現在の物理 surface を再検証してから A3 用候補へ保持する |
| content identity backfill | `std::thread` (`content-identity-backfill`) + mpsc | 設定 ON 時、開いた物理フォルダごとに最大 1 | 現在一覧の 5 種 edit presence と全 ledger key snapshot を UI 側メモリだけで突き合わせ、未記録の物理ファイルを ZIP / PDF 容器単位で dedup する。候補だけを `GlobalIoSemaphore` Low で metadata + hash + `ViewingState` 記録し、folder 切替 / 設定 OFF / App drop で cancel する。完了行は recorder と共有する global update channel に逐次送り、切替直前までに commit 済みの正当な global row を失わない。設定 OFF では worker 自体を作らず、編集確定時の常駐 recorder だけを継続する |
| content identity 復元 | `std::thread` (`content-identity-restore`) + mpsc | 復元確認 1 回につき最大 1 | 確認ウィンドウで選ばれた全候補の path mapping を worker 内で集約し、21 unique store の copy、復元先 identity の昇格、選外行の拒否記録、sidecar mirror / presence report の構築を batch 実行する。各処理段の接続を候補ごとに開き直さず、全 store が存在するテスト構成では候補 1 件 / 100 件とも合計 28 open。UI は 50ms polling で report を受け、in-memory owner と cache だけを更新する。sidecar の同期 flush は増やさない |
| 孤児メタデータ整理 | `std::thread` (`metadata-cleanup-scan` / `metadata-cleanup-delete`) + mpsc | 明示操作ごとに 1 本 | `rename_key_migration::STORES` の全行列挙と path 存在確認、確認後の DELETE を UI スレッド外で行う。`Arc<AtomicBool>` で行境界キャンセル、atomic 進捗、削除直前のオフライン再判定、descriptor 単位 transaction rollback を持つ |
| 削除 purge journal 再試行 | `std::thread` (`delete-purge-retry`) + mpsc | 最大 1 | Shell 削除成功後の hard purge が最終失敗した path を `delete_purge_journal.json` から読み、起動時 / 1 秒入力 idle 後 / 失敗時 10 秒 backoff 後にピンポイント再 purge。孤児整理と同じ親到達可能 + path 不在を再確認し、成功 entry だけ atomic に消し込む |
| リネーム移行 journal writer | `std::thread` (`rename-migration-journal`) + Mutex/Condvar | App-global 1 (初回保存時に lazy 起動) | App が組み立てる in-flight + FIFO queue + boot-retry の完全 snapshot を latest-value で置換し、単一 worker が順番に atomic 保存する。中間 snapshot は coalesce し、終了時は最新 revision まで flush する。起動時 load は回復 entry と新規 enqueue の順序を守るため初回 enqueue / poll 前の同期 1 回を維持する |
| 閲覧履歴 writer | `std::thread` (`reading-history-writer`) + mpsc | 1 | フルスクリーンで読んだ画像フォルダ / ZIP / PDF / 変換アーカイブを `reading_history.db` へ upsert / prune する。UI スレッドは履歴 entry を送るだけで、ファイルサイズ / mtime の `metadata()` 補完も writer 側で行う。キャンセルは持たず、App drop 時に tx close → queue drain → join |
| 本ブックマーク DB | `std::thread` (`book-bookmarks`) + mpsc | App-global 1 | `book_bookmarks.db` の追加 / コンテナ別一覧 / 全件一覧 / 削除 / path migration を直列処理する。製本 worker は最初のファイル変更前に、最終 path mapping と永続 temp 名・copy/move identity を含む filesystem plan を `Prepared` journal として保存する。`Applying` の step ごとに進捗を保存し、全 filesystem step 完了後の `FilesystemCommitted` だけ bookmark migration と journal 消去を同一 transaction で commit する。通常エラーは先に `RollingBack` を保存し、全 inverse step の成功を証明できた場合だけ journal を消す。起動時は `Prepared` を no-op 破棄し、`Applying` / `RollingBack` を実 filesystem 状態から冪等再開する。ただし同一プロセスで writer が生存中の job は active ownership registry で回復対象外にし、複数 service が実行中操作を crash 残存と誤認しない。DB busy / parse / I/O failure の entry と診断は消さず次回 retry に残す。UI は正規化前の表示値と identity を request で送り、result event からメモリ上の現在本一覧を更新する。SQLite open / schema 作成を含め UI スレッドでは行わない |
| 横断ブックマーク一覧 | `std::thread` (`bookmark-browser-build` / `bookmark-browser-delete`) + mpsc | 一覧再読込または削除ごとに最大 1 | `video_bookmarks.db` と `book_bookmarks.db` を共通 read model にまとめ、登録日時順ソートと元コンテナ / ページの存在確認を行う。動画・音声の種別判定、保存済み WebP の decode、ZIP entry / PDF page の確認も worker 側。結果は通常の `App.items` グリッドと同順の sidecar row として install し、保存済み WebP も通常のフレーム当たり texture upload 上限を通す。削除 worker は DB 行だけを削除し、元メディアへ filesystem 操作を行わない。UI は在メモリの media / book subtype filter と通常 facet だけを評価する |
| ブックマーク状態フィルタ | `std::thread` (`bookmark-presence-build`) + mpsc | 状態条件の初回使用または CRUD 後に最大 1 | 動画・音声 path、本 container / page identity の軽量集合だけを両 DB から読み、通常一覧へ渡す。行ごとのフィルタ判定は在メモリ。snapshot完了時はmain / active detached / paused detachedを順にmountし、各context所有の表示集合をDB I/Oなしで再計算する。スマートフォルダは既存 prepare worker 内で同じ snapshot を読み、UI スレッドから DB を開かない |
| サイドカー復元確認 / parse 再利用 | `std::thread` (`sidecar-restore-recheck`) + mpsc + `Arc<AtomicBool>` | App-global restore request ごとに最大 1 | `Quiescing` 後の strict flush / writer idle、全 bytes SHA-256、edit/tag marker、source revalidation を worker が所有する。同一 raw folder path・data directory・family・disk token の clean parse だけを `SidecarProbeReuseCache`（4 folder、単体 192 MiB、合計 256 MiB）から再利用する。正規化 folder key は marker 用で、`App.sidecars` の writable owner identity は raw `PathBuf` 完全一致。worker は pending/failed writer を最優先し、その後の長さまたは mtime 不一致だけを hash 前の miss にする。一致時は全 bytes hash と strict fallback を省略しない。warm hit が遅着・取消で未採用なら既存 proof を LRU 昇格なしで維持し、cold 未採用候補は publish しない。dirty/warning/failed は proof を失効し、大きな候補・退役 Arc は既存 payload drop worker へ渡す |
| 明示メタ情報転送 | `std::thread` (`metadata-export` / `metadata-import-preview` / `metadata-import` / `metadata-import-refresh`) + mpsc + `AtomicBool` | 完全モーダル中にimport本体と終端refreshを直列で最大 1 | `mimageviewer.meta.miv` の再帰列挙、JSON / media-kind / file-size検証・原子的exportと、評価 / タグ / ブックマーク / 見開き / 表示トリム / 回転 / ページ編集 / サムネピンDBのimportをUI thread外で行う。変換archiveはsource containerとcache ZIP pageのaliasをportable identityへ変換する。列挙は`read_dir`を逐次消費し、メタ情報DBは一時scope表とpath indexで列挙済み項目だけを読む。開始前にpending view-trimをメモリsnapshotとしてworkerへ渡す。main / active detached / paused detachedのXMP rating readerは取消し、既存metadata writer / rename migrationとともにdrainする。転送完了・開始失敗・待機cancel後はrating readerを全contextへ再生成する。dirtyな`mimageviewer.dat`群とAppのTagsDb connectionも所有権ごとimport workerへ移してflush / journal-mode handoff / 再openを行い、いずれかのflush失敗時はDB更新を開始しない。importは15ストアをattached connectionへまとめ、256項目 / 実record 64 MiB / 500 msの外側transactionと項目SAVEPOINTを使う。target照合はファイル本体を読まず相対path / kind / sizeを使う。family削除はindex range seek、sidecar syncはfolder / section単位、file種別外storeはskipする。異常終了では現在batch、項目エラーでは当該SAVEPOINTだけをrollbackし、明示cancelでは現在batchもcommitする。動画ピン変更はitem成功後もbatch内に留め、外側COMMIT成功分だけを`ImportSummary`の確定件数へ加える。UIが最初のImport結果を受理した時だけApp-globalなCollection thumbnail-source epochを進め、終端refreshの再試行では進めない。epochはprepare再利用keyに含め、全viewer contextのReady / Empty presentationと旧epochのPreparingだけを失効する。RequestNeeded / Snapshotのleaseとreceiver、Failed / Deleted、項目binding、物理child、player、navigation ownerは保持する。DB更新中は既存UI cacheを変更しない。終端時だけ影響viewer contextの現在キーとfolder-pin identityを3 ms / 2048項目ずつcompact snapshot化し、refresh workerがDBを一括再取得し、folder pin の FS／cascade／catalog／動画 seed の準備も共通 pin materialization 境界で行う。UI は準備済み private cache と scalar owner identity のみ受け取り、live cache を worker に変更させない。タグcacheは未タグキーも空Vecの読込済みsentinelとして含める。page-state importは永続edit-preview cacheのclear ACKを待ち、main / active detached / paused detachedへ失効を伝播し、旧/新編集状態の和に当たるmaterialized thumbnailを再要求する。UIは要求構築時に焼き込んだViewerContextIdのresidenceがMounted / AtRestで、かつitems generation一致後、各contextをmount中にcache swapとvisible/facet/details/selection再計算、およびXMP rating hydrationの再生成を行う。旧XMPタグ自動seedのworker・context owner・待機は2026-09-12に撤去した。mainも適用時のbindingではなく要求時のregistry.main()をidentityとして保持する。Retiredへの遅延結果はdebug記録だけで破棄し、Unknown / Building / Retiringは不変条件違反として診断して破棄する。外部snapshotによる表示再計算はApp-globalなfacet scope / suppressionを同期せず、不一致ならモーダル中に再取得する。video pin削除も全対象動画の再生成として表現する。終端refreshはimport本体と別cancel tokenを持ち、終了・破棄時はcontext/DB chunk境界で中断して巨大な途中結果をworker側でdropする。本体と終端refreshの段階時間は常時logと任意の構造化perf logへ記録する |
| テキスト注釈ベイク | `std::thread` (`comic-bake`) + mpsc | 閲覧時最大 2 | Ctrl+T 注釈を final composite 上へ焼き込む。閲覧時は stamp 画像の cache miss デコードも worker 側で行い、完了時に `comic_stamp_cache` へ merge する。編集中はライブ追従を優先し、プレビュー解像度で同期ベイクする |
| 音声出力 service / warm-up | `std::thread` (`audio-device`) + FIFO | プロセスに 1 本 | endpoint の解決・形式取得・物理 stream の作成と破棄・環境設定の Enumerate を所有する。共有・排他は設定の機器 ID または開く時点の既定 endpoint ID に固定する。Enumerate の排他形式問い合わせは機器を占有しない。R は一度だけ公開し、service 内からの参照は待機せず未公開ならその場で解決する。UI は公開済み R と一覧の受信結果だけを読む。warm-up も同じ所有者で開き、150ms の保持中も後続 Open を処理する。demux が初回の出力を待ち、UI は待たない。player の失効は FIFO を待たず source lock 内で行う。終わった要求の物理 stream は、無音のまま 3 秒待機させてから破棄し、その間に同じ機器・同じ方式の `Open` が来れば使い回す (§1.1408。期限は `recv_timeout` で待ち、`Release` は整理の合図だけ)。同じ機器を別の方式で開くときだけ、閉じてから 1.1 秒たつまでこのスレッドで待つ |
| WASAPI 排他の描画 | `std::thread` (`audio-exclusive`) + 音声 event / 停止 event | 排他 stream ごとに 1 本 | COM・endpoint/client の取得・alignment 再初期化・初回書き込み・開始・解放は描画スレッドで完結する。MMCSS Pro Audio。音声 event の待ちは最大 2 周期 + 200 ms、途絶・HRESULT の失敗は既存の出力喪失へ合流。service が停止 event と join を所有し、UI は待たない。service の endpoint 台帳は共有本数と排他の有無を数え、先行 player を止めずに新要求の方式を決める。物理 stream を解放してから台帳の所有を外す |
| 動画サムネイル | `std::thread` | 1 | Windows Shell API を逐次呼び出し |
| シークサムネイル | `std::thread` (`video-thumb`) | 動画 1 つにつき 1 本 | desktop / mIV Remote の seek hover preview と左 jump panel warmup のサムネイル抽出。要求ごとの許容値で実 PTS cache を range 検索し、backward seek の着地点が範囲内なら採用、範囲外なら target まで進める。pending / in-flight は typed latest-wins state が所有する。初回 cache miss で同じ動画ファイルを別 `Input` と長寿命の補助 video decoder で開く。HW decode 有効時は FFmpeg-owned D3D11VA を優先し、RGBA 生成は CPU readback + swscale。失敗時は worker 内で SW decode にフォールバックし、本編 fast-swap の `LIVE_VIDEO_DECODE_THREADS` には入れない |
| 動画シークストリップ画像 | `std::thread` (`video-seek-strip-thumbs`) | 開いている strip session につき最大 1 本 | サムネイルモードの索引解決、窓の SQLite/WebP 読み込み、未取得画像の抽出を latest-wins で行う。動画ごとに補助 decoder を長寿命化し、閉じる・動画切替・fullscreen 終了で session owner が cancel する。窓は 30 秒で未決着セルを typed timeout failure に確定し、UI / batch が同じ理由を表示する |
| 動画シークストリップ波形 | `std::thread` (`video-seek-strip-wave`) | 開いている strip session につき最大 1 本 | 完成済み全尺解析があれば設定した可視時間窓を切り出し、無ければ同じ動画を 1 回だけ開く範囲 audio decoder で可視窓 + 0.75 秒 pre-roll を解析する。可視幅は 5 秒〜180 分の段階値 (既定 3 分) で、最初の raster 後は通常 3 倍、最大 3600 秒の保持 raster を作る。波形モードかつ可視 span 10 分以上では、同じ decoder で中心優先の粗い全尺列を 60 秒 chunk ごとに埋める。列を作るとき `video_tile_thumbs.db` から file identity と scale が一致する全 chunk を 1 batch で読み、未取得 chunk の復号成功後だけ同じ DB へ保存する。失敗 chunk は永続化せず、foreground latest-wins と中心優先度、10 分の構築閾値は変えない。永続化するのは粗い列だけで、窓解析、RGBA raster、file identity / 窓 / bin 幅 / 物理幅をキーにした 8 件 LRU はプロセスメモリのまま。mode/span 等の設定変更は同じ resource session と worker/decoder を保持し、layout revision と request signature を更新する。旧 raster の表示用 Arc は新 first paint 到着まで session が保持する。HUD hidden 中は background 解析を pause し、新 request と未生成 worker の生成を visible 復帰まで延期する。presenter は RGBA texture upload だけを行う |
| 動画タイルサムネイル | `std::thread` (`video-tile-thumbs`) | S タイルモード 1 セッションにつき 1 本 | タイル表示用に N 個の絶対 PTS を順番に抽出する。キャッシュ hit 済み slot は FFmpeg open 前に埋め、残りだけ別 `Input` + 補助 video decoder で処理する。HW decode 有効時はシークサムネイルと同じ FFmpeg-owned D3D11VA を優先し、RGBA 生成は CPU readback + swscale。HW 初期化 / decode 失敗時は worker 内で SW decode にフォールバックし、本編 fast-swap の `LIVE_VIDEO_DECODE_THREADS` には入れない |
| 動画 demux | `std::thread` (`video-demux`、= `run_decoder` の本体) | 動画 1 つにつき 1 本 | FFmpeg `Input` の packet を `video_pkt_tx` (bounded=32) / `audio_pkt_tx` (bounded=64) へ振り分ける。packet channel は `Packet/Eof`、seek の `Flush` は各 bounded=8 の `video_ctl_tx` / `audio_ctl_tx` へ分離し、decode 側は control を優先受信する。seek 要求は demux thread が単独 pull。packet の serial は demux の処理済み世代で、存在する全 decode lane の Flush 送信受理後に進む。cancel を伴わない audio lane 切断時は routing を外し、映像があれば継続する。`AudioInactive` は engine event lane が満杯でも EOF 待機中に再送する。packet 送信待ち中の新 seek は旧 packet を捨てて loop に戻る。thread panic は `info_tx(Err)` + `DecoderEvent::Failed` に変換する |
| 動画 video decode | `std::thread` (`video-decode`、= `run_video_decode`) | 動画 1 つにつき 1 本 | `VideoPacketMsg::{Packet,Eof}` と別 channel の `VideoControlMsg::Flush` を受け、HW (D3D11VA + GPU blit) / SW (readback + swscale) で frame を生成して `video_tx` (bounded=8) へ送る。PLAYING の Full は drop 可、Loading/Buffering/Seeking の Full は pending frame を保持して cancel/seek-aware retry。Paused/Eof は park。mIV Remote video tap は decoded PTS / seek / preroll 確定後かつ GPU/CPU 分岐前で、D3D11 frame だけ producer 上で即時 SW download、SW frame は shallow-ref し、SW-only bounded queue へ `try_send` する。queue 内の decoder HW surface 上限は容量に関係なく 0、同期処理中は 1。満杯時は readback / ref 作成前に drop を計上する。stream scale / H.264 encode は将来の session worker 側 `VideoStreamEncoder` が行い、未接続時は一切走らない |
| mIV Remote headless video output | `std::thread` (`remote-headless-video-output`) | remote-owned video player につき 1 本 | native presenter を持たない remote player の `video_tx` を連続 drain し、通常出力 frame を GPU slot 返却後に破棄する。tap は decoder 側の別分岐なので配信用 frame は維持する。seek 世代ごとの最初の frame で `FirstFrameReady` を発火し、event queue が Full でも video drain を止めず再試行する。通常 player は起動せず presenter / UI receiver が従来どおり consumer。player cancel / shutdown / Drop で停止・join する。remote UI は Opening / Starting / Streaming の全状態で player を tick して engine event を drain する |
| 動画 audio decode | `std::thread` (`video-audio-decode`、= `run_audio_decode`) | 動画 1 つにつき 1 本 (音声無し動画では起動しない) | `AudioPacketMsg::{Packet,Eof}` と別 channel の `AudioControlMsg::Flush` を受け、avcodec decode + swresample で output device rate の f32 stereo に変換し、`audio_tx` (bounded=32) へ送る。device rate を取得できない場合だけ 48kHz fallback。解析用 `audio_decode.rs` の 48kHz 固定とは別。Paused/Eof は park、EOF は demux serial 付きで stale を拒否し、decoder delay を drain 後に AvClock の AudioEos を Decoded へ進める |
| 動画音声 pump | `std::thread` (`audio-pump`) | 動画 1 つにつき 1 本 | `audio_tx` のフレームを ring buffer に押し込む。入力切断時は raw / processed と AudioBookkeeping を破棄する。RT 出力は cpal。§1.1406 のパート混合は同じ pump 内で実行する。Norm とパートの答えを raw dequeue と同じ buffer lock 内で確定し、オンで Lookup の先頭は取り出さず BufferReady も発行しない。Ready の PCM 混合は buffer・表の lock 解放後、速度変更の前に行う。1.0x 以外では Signalsmith Stretch で pitch を維持し、normalize → 共有ユーザー VST → 共有音響調整 → safety limiter の順に処理する。札を持つ pump は raw dequeue から processed commit まで DSP permit を保持し、札のない pump は host を呼ばず素通し、受け取り中は raw dequeue を止める。音声トラック変更は seek serial を進め、旧ブロックを格納時に破棄する。通常 EOS のみ、実フレーム処理後に AudioDspTail を小ブロックで refill し、前段 limiter → 同じ EffeTune → 最終 limiter の保持音声を排出する。queue commit 後に AudioEos を Complete とし、native/非 native の EOF/loop はこれを待つ。seek/cancel/stop は排出しない |
| mIV Remote streaming generation | `std::thread` (`remote-stream-generation`) + `Mutex` / `Condvar` / bounded segment ring | 現 generation につき 1 本。process-wide resource lease が新旧の FFmpeg 使用を直列化 | `clockless_transcode` が独立した FFmpeg `Input`、decoder、H.264/AAC encoder、fMP4 segmenter/ring を所有する。選択音声 stream index を transcode と世代 worker の読み取り専用 Norm DB lookup に渡し、開始時の設定 snapshot で fixed gain を決める。音声は normalize → 共有ユーザー VST → 共有音響調整 → safety limiter の順。session ID は最初の worker より前に割り当て、世代 worker は `(session, generation)` の DSP token を取得し、旧 permit の終了後に handoff reset してから処理する。remote owner cancel、seek、画質・音声トラック変更、session drop は世代を終了し、FFmpeg teardown の join は別 worker に逃がす。通常 EOS は decoder/resampler drain 後、AAC finish 前に AudioDspTail を checkpoint/permit 下で排出する。cancel/seek/stop/source-limit は排出しない |
| mIV Remote 時計なし benchmark | 呼出側 worker + production と同じ `clockless_transcode` | benchmark ごとに 1 本 | production と同じ demux/decode/encode/mux 駆動部を dev-tools から呼ぶ。完成 segment が ring 上限に達したら `Condvar` で park し、cancel は各重処理境界で確認する |
| mIV Remote streaming IPC | `std::thread` (`remote-stream-ipc-0..3`) + bounded queue (32) | remote IPC server ごとに 4 本 | start/control/seek/playlist/segment/state/stop 専用 lane。start/state は共有 DSP 段の active slot と warning、選択音声トラックを返す。stream queue の飽和は Busy を即応答し、heavy / Home / write worker の枠を消費しない |
| パート別音量キャッシュ (§1.1406 段階 1b-1) | `std::thread` (`stem-store`) + mpsc | `StemStore` の初回要求から 1 本 | 鍵の取得・圧縮データの照会・保存・管理要求を直列化する。SQLite 接続、元ファイルのメタデータとキャッシュファイルの I/O は worker 専用。要求ごとに結果を送り wake を呼び、最終破棄は受理済み要求を drain して join する |
| Normalize 測定値 lookup | `std::thread` (`normalize-lookup`) + mpsc | player の stream ごとに最大 1 つの実行中 request | App は `VideoInfo.opened_audio_stream_index` または選択先 stream が確定してから worker を起動する。worker は独立の読み取り専用 DB 接続を持つ。結果は開始元 `ViewerContextId` ごとに振り分け、所有 context の poll でのみ path と表の epoch・request 番号・stream・目標 LUFS が完全一致する `Pending` に適用する。一覧再配置で `fs_idx` が変わっても request identity から現在の index を求める。context が閉じた結果は破棄する。live-media fork で player が新 context に移った場合は旧 request を epoch で失効させ、移動先から再発行する。pump はその stream の raw frame を解決まで保持する |
| Normalize 全尺 scan | `std::thread` (`normalize-scan`) + mpsc + `Arc<AtomicBool>` | App-global の再生準備最大 1 件 | `PlaybackPreparation` が viewer context ID / file path / fs_idx / stream index / 再生を戻す権利を所有し、段 `Normalize(NormalizeScan)` が cancel / atomic progress / receiver / target LUFS / 仮結果 / worker handle を所有する。player の context fork では owner ID も移し、一覧の番号変更は owner 一致時だけ追随する。600 秒で `Provisional` を送り、同じ worker が全尺 `Done` まで継続する。完了は所有 context の poll で受ける。通常の古い Done は stream 単位結果として DB に保存し得るが、動画・フォルダ移動で取り消された scan は receiver を破棄するため保存しない。すべての終了は `finish_preparation` に集約し、cancel token を立てて handle を破棄する。UI で join しない。 |
| 動画 native presenter | `std::thread` (`native-video-presenter`, Windows) | フルスクリーン動画 1 つにつき 1 本。ただし動画タイルモード中の動画→動画移動では `SwitchSource` で再利用 | 専用 HWND + D3D11 presenter + egui overlay を保持し、`video_rx` から受けた `VideoFrame` を表示する。`NativeVideoOutputCommand::SwitchSource` で source binding (`video_rx` / `AvClock` / engine event tx / duration / displayed_frame_seq) を差し替え、HWND と overlay を破棄せず次動画へ切り替える |
| VST3 host bridge | **別プロセス** (`mimageviewer-vst3-host.exe`、C++) | ユーザー VST と音響調整で最大 2 本。配信開始で増えない | 1 process が 1 chain 全体を host する。App の `DspProcessingCoordinator` がローカル pump とリモート世代の process/reset/flush をブロック単位で排他する。bridge 内部は audio loop + GUI message pump + stdin pump。詳細は [docs/vst3-integration.md](vst3-integration.md) |
| VST3 plugin GUI worker | bridge 内 per-slot STA thread (lazy) | editor を生成した slot ごと。表示した plugin 数まで増え得る | C++ bridge の plugin loader が slot ごとに STA message thread を lazy 生成し、bridge-owned editor surface と `IPlugView::attached()` を管理する。Rust 側に単一 `vst3-plugin-gui` thread はない |
| 動画音声 RT 出力 | `cpal::Stream` 内部スレッド | 動画 1 つにつき 1 本 | WASAPI Shared モード。コールバックで ring buffer から f32 stereo を pop し、**実消費サンプル数 (= `real_consumed`) 分のみ** `next_pts_secs` を進めて `AvClock::set_audio_pts` でマスタークロックを更新。silence 出力中 (= `real_consumed=0`) は pts 進行 skip。`!clock.is_playing()` (= 一時停止 / EOF) と `pump_seek_serial < clock_serial` (= pre-seek サンプル全消去) は早期 return。`AvClock::set_audio_pts` 側に defensive wall-rate cap (= `wall_dt + 5ms` で pts 進行を頭打ち) を保持し、buffer 非空 pre-fill burst の異常前進への保険にしている (Phase 9 後の cleanup refactor、詳細は [docs/video-engine-redesign.md](video-engine-redesign.md) の「Phase 9 後の Post-cleanup refactor」節) |
| 起動 / activation / 既定先の解決と走査 | `std::thread` (`startup-open-resolve`) | 既存 resolver pending ごとに最大 1 本 | 解決と main の実フォルダ走査を同じ worker で済ませ、UI は `pre_scan` を採用する (§1.853、上記)。400ms のパス確認通知は解決中だけ。設定不一致では同じ pending の受信口だけ交換して走査を続ける。明示 activation としおり行は共通の main 受付で先行の未採用要求を退役し、分類・走査・resolver の完了は継続として扱う（§1.419）。snapshot 中の activation は範囲判定まで先行要求を保留し、その間に開始した BookmarkRow 継続の resolver も同じ held 側へ置く。範囲内なら受付して load、拒否なら同じ receiver を再開し、しおりの各時計へ min(保留時間, その時計の経過時間) を補償する。独立 detached context のページ・動画待ちは取消しない。Remote 取得時は既存の旧 pending 終了を保ち、操作権を持つ間の二重起動パスはログ・toast とともに拒否して返却後へ持ち越さない |
| RAR / 7z / LZH / ZIP スキャン・変換 | `std::thread` (scan / convert ごとの使い捨て) + mpsc | `ArchiveConvertState` 1 件 | 直接 RAR 判定、画像 inventory、パスワード再試行、キャッシュ ZIP 変換を行う。閲覧RARのscanはsecretなしのheaderが後続巻と示したら`Rejected`で先頭ファイルを案内する。許可された先頭巻／単巻は`ArchiveScanOutcome::Direct` / `CachedZip` / `NeedsConversion`のどれか一つを返し、password後の0画像・入れ子なしも案内付き`Rejected`とする。UI側のclicked-volume cache lookup／`fallback_cached_zip`は持たず、Directに確定したRAR backingを履歴のZip-kind prepareでcacheへ再振替しない。`ArchiveConvertState.cancel` は事前 scan から変換完了までの単一 owner で、RAR / 7z / LZH / ZIP の各 entry 境界が同じ token を確認する。`OpenRequestOwner::Navigation` はarchive種別判定より前にvisible-open lifecycleを取得し、見えないarchive Aのscan中にarchive Bを受理した場合もAのtokenとreceiverを終了してからBのstateを作る。state drop、Esc / cancel、非表示相で受理された activation・競合 navigation・後続 bookmark、Remote 取得も同じ規約で古いworkerとlate resultを無効化する。可視相の間の新しい開く操作は共通 admission で断り、同じ所有者の終端は下記 §1.1078 の規約に従う。Remote 取得では閲覧を開く completion だけを終了し、閲覧を開かない sibling ZIP の出力は続ける。ブックマーク起点では`completion`がrequest IDとtarget identityも保持し、直接RARまたは元アーカイブ→キャッシュZIPのmount後に同じownerでページ待機へ進める。確認・パスワード・変換中は通常の45秒resolve timeoutを適用せず、完了はownerが現在値と一致する場合だけ表示へ適用する |
| EPUB → PDF 変換 (S2a、呼出元は S2b) | 背景 worker + 子プロセス + Job Object + mpsc | 変換 1 冊につき子プロセス 1 本 | `epub_convert` が書き込み排除した元ファイルから一時コピーを作る。子を suspended で生成し `KILL_ON_JOB_CLOSE` の Job に割り当ててから再開する。stdout の JSON 進捗は channel へ、stderr は別スレッドでログへ流す。cancel event または timeout で Job を停止し、一時フォルダと `.part` を回収する。公開前の PDF 検証器は必須注入で、S2b 接続時に PDFium を使う。成功時の世代ファイルは不変で、廃止分と未完了予約だけを `epub_cache` の次回起動ゲートで掃除し、完了予約行を削除する。ファイル削除は root と各親ディレクトリを再解析ポイントを辿らずに開いて確認した後、対象ハンドルから行う |
| フォルダ一覧の変換アーカイブ読み取り元判定 | `std::thread` (`archive-cache-peek`) + mpsc | viewer context / items generation ごとに最大 1 | 全候補を UI 側で `Pending` 登録するが、worker へは visible + keep + その item の pin 依存先だけを渡す。RAR は volume header 解決 → cache DB peek → miss 時だけ full inspection の順。候補ごとに `Direct` / `CachedZip` / `Unavailable` を逐次送信し、UI は通知ごとに `items_generation` を照合する。range 移動時は共有 scope を差し替え、既に開始済みの 1 冊だけを完了可として旧 range の queued 候補を skip する。現 batch 終了後に新 range の未解決候補を追加する。folder 切替・再読込・drop は cancel token を立てる。rollup edit filter 時だけ folder 全体 scope。batch 完了時は `nav/archive_cache_peek`、各候補は `nav/archive_cache_candidate` を記録する |
| フォルダナビゲーション | `std::thread` | 1 (常時 ≤ 1 本) | 深さ優先で次フォルダを検索。連打は `pending_folder_nav_steps` に累積され、完了ごとに連鎖実行する (並行 DFS による FS 競合を避ける) |
| 物理フォルダ open 事前走査 | `std::thread` + mpsc | viewer context ごとに最大 1 | フォルダペイン / detached open と、下記のmain専用DirectNavigation、mainの★固定移動 `SnapshotEntryOpen`（§1.913）、お気に入り表示状態の OFF・リセットでカテゴリ順または一覧ソートが変わった通常フォルダの再構築に使う。`FolderOpenScanPurpose` が用途を型で所有し、再構築は path と並び設定 snapshot が現在値に一致するときだけ pre-scan 付きロードへ戻す。別 navigation / 後続要求は同じ pending を cancel するため、UI スレッドで `read_dir` / metadata scan を追加しない |
| main 直接移動の事前走査（§1.805・§1.853 C/D/E、上記workerを共有） | `std::thread` + mpsc | 上記pendingと共有 | 未走査の main の既定。呼び出しの引数と予約は continuation が所有し、取消時に破棄する。旧一覧の項目入力・Esc・スタック切替キーは既存の DirectNavigationScan で止め、移動は後勝ち。他目的の pane／detached は巻き込まない。DFS・saved-group・共通退役と通常 nav の優先順位は維持。500 ms の待機表示（C5 の全画面は表示無し）。policy 不一致だけ同じ要求を再走査。`nav/folder_open_scan` は owner／intent／auto_fs／rescan を追加。失敗はログ＋通知 |
| メディア前後送り候補の存在確認 | 常駐 `std::thread` (`media-nav-resolver`) + mpsc mailbox | App-global 0 or 1 (初回要求時に lazy 起動) | EOF / 手動前後送り時、UI が bundle items から抽出した方向付き候補列の実ファイルだけを `Path::exists` で順次検証する。worker は受信時に mailbox を drain して最新 request だけを処理し、キャンセル不能な `Path::exists` 中の新要求も同じ 1 thread に滞留させる。結果は単調増加 request id が最新 pending と一致する場合だけ検討し、`items_generation` / owner window / 開始時 `fullscreen_idx` を context-local stale 条件とする。App-global `input_seq` の一致は owner なしの mounted context だけで要求し、ParkedLive では無関係な main 入力を stale 理由にしない。owner 不一致中は結果を受信せず保留する。EOF action を stale / superseded / context close・load / resolver 切断 / apply 拒否のいずれかで捨てる場合は、対応する `(fs_idx, seek_serial)` と現在値が一致するときだけ video / 動画音声モード / music 共通 dedup latch を解除して次 tick の再試行を許す。ZIP/PDF 仮想 entry は I/O せず候補に残す。App drop で request sender が drop され、in-flight I/O が戻った後に receiver disconnect で自然終了する (終了時 join なし)。 |
| ファイル名スタック分類 | `std::thread` (`stack-script`) + mpsc | スタックモード ON かつスクリプト有効時、フォルダ読込ごとに最大 1 本 | ユーザー定義 Rhai スクリプト ([`filename_stack_script`](../src/filename_stack_script.rs)) でフォルダ内画像のグループキーを算出する。重くなり得る (実測 10 万件 ~1 秒) ので UI スレッドから外す。通常フォルダを先に表示し、完了後 `poll_stack_script` が `start_loading_items` 経由で集約ビューへ差し替える。`StackScriptPending` の cancel + folder 一致で stale 判定、別フォルダ移動 / スタック OFF / 再ロードで cancel、失敗は組み込み既定へフォールバック。組み込み既定 (separator) ルールは軽量なので同期構築のまま。詳細 [filename-stack-scripting-plan.md](filename-stack-scripting-plan.md) |
| 音楽ビュー解析 | `std::thread` (`miv-music-analysis`) + 区間worker最大4本 + mpsc | 音楽sourceにつき解析owner 1本、デコード後のみ区間並列 | `run_music_analysis` がFFmpeg progressive decode、取消可能な部分／確定timeline解析、独立Bass計算を全てUI外で行う。`TimelineComplete`と完了Bassをin-memory LRU（path+applied stream+size+mtime）へ保存し、UIの楽観ヒットはworkerのfresh statで検証する。PCMはデコード開始前に空の追記式 `Arc<MusicPcm>` を送り、以降appendする。`RwLock`のreadによりtimeline／Bassの長い読取とspectrumの短い窓コピーを並行できる。メッセージは `MusicAnalysisMsg::{Probe,Pcm,Timeline,TimelineComplete,Bass}`。デコード成功・取消なし→必要なTimelineComplete送信→最大 `min(4,available_parallelism)` 本のBELOW_NORMAL区間workerによるBass計算（§1.1162: 有効なベース付きLRUヒットは省略）。各推論フレームで既存cancelを確認し、唯一の公開者である解析ownerが区間を結合し、全体snapshotを最短250ms間隔と完了時に公開する。UIは既存source一致内でdrainし最新Bassだけを採用、共有版数更新は1回。新source／closeでcancelとBass破棄、同じ音源のpark／復帰では保持。詳細は本書冒頭と鍵盤設計§13。 |
| 音楽ビュー row raster | `std::thread` (`miv-music-timeline-raster`) + mpsc | 音楽ビュー 1 つにつき 1 本 (`TimelineTextureCache`) | `TimelineAnalysis` から DJ 風波形タイムラインを **1 行 (row) ずつ** `egui::ColorImage` にラスタライズ。UI は request に `Arc<TimelineAnalysis>` を渡すだけ (行ウィンドウ切り出しは worker 側で zero-copy) で、結果は generation / row_version / key が現要求と一致するものだけを 1 フレーム 1 枚 `load_texture` する。旧 key / generation の結果は採用側で破棄。`ensure` (key 変更) / `clear` (ファイル変更・close) で worker を作り直す。詳細は [`src/ui_music_timeline.rs`](../src/ui_music_timeline.rs) |
| 音楽ビュー spectrum | `std::thread` (`miv-music-spectrum`) + mpsc | App 全体で 1 本 (`MusicSpectrumState`) | 常駐 `SpectrumAnalyzer` と `HarmNetTracker` を所有する。UI から `Arc<MusicPcm>` + `center_secs` を受け、棒グラフ／倍音比率は再生位置周辺 **±1 秒**を `copy_window` で短くコピーして `analyze_moving_window`、鍵盤中央は HarmNet L の基音確率から求める。tracker は PCM の `Arc::ptr_eq` と絶対フレーム番号で継続を判断し、別 PCM・後退・58 フレームを超える移動なら約 1 秒の助走から作り直す。20ms hop・160ms 先読みの推定を同じ要求の `SpectrumAnalysis` に入れ、既存の 1 本の結果チャネルで返す。助走／先読みの PCM は `copy_range` で取得し、デコード完了後の末尾より後は 0 埋め、未デコードの先端は未取得 (`pitch_probabilities: None`) とする。UI は確率未取得を入力 0 として残光を減衰し、一時停止中も直近の確率が `None` なら 16ms 間引きで再要求／repaint を予約する (有効な全 0 の `Some` と区別)。in-flight は高々 1 件で最新へ coalesce、曲全体の事前計算・保存や別 pending は追加しない。追記式 `MusicPcm` の `RwLock` により timeline の長い read と窓コピーの短い read を並行させる。新ファイル／close の既存 `clear` は worker ごと捨て、park／復帰は同じ PCM を保持する。棒グラフの窓も取れない間は空バンドと「解析中…」表示。詳細は [鍵盤の基音推定設計](music-keyboard-harmnet-plan.md) と [`src/ui_music_spectrum.rs`](../src/ui_music_spectrum.rs) |

§1.1406 段階 1c-1 では再生準備は Norm の 1 段のみ。段が終わった際の次の段の判定は
`next_preparation_step` に集約する。仮結果では準備を残したまま再生を戻す権利を使い切り、
その後の終了では再生を再開しない。プレイヤーを残す終了では先読みの停止を必ず解除する。
別の窓に譲る場合は所有 context に移って処理する。窓の撤去、終了時は cancel により終了し、
Remote 開始では再生を再開せず先読みを解除する。裏測定の `range_fill` は独立した仕事で、
再生準備の開始時に取り消す。worker の UI wake は従来のまま維持する。

| キャッシュ一括生成 | `rayon` | (ユーザー設定) | ダイアログから起動するバッチ処理 |
| EPUB 変換結果の管理 | `epub-cache-maint` + `mpsc` | 管理画面で最大 1 本 | 開く・再読込で現在の変換結果を DB から読み、選択・全件・元ファイル消失の削除は対象ごとにその場で実行する。本ごとの読取リースがあれば待たずに使用中として残し、無ければ排他的な削除境界を取る。PDF worker の文書解放だけ総 10 秒を上限に待ち、応答なしの対象は残して理由を返す。`App::epub_cache_maint_pending` が受信まで所有し、UI は一覧 snapshot と結果だけを描画する。内部廃止世代の起動時回収は残す。RAR/7z の容量集計とは別 DB・別 pending |

| EPUB のページ数メタ保存 | `epub-pdf-meta` | 列挙完了ごとに短命 1 本 | 非同期列挙が返した世代 stamp とページ数を親 catalog へ保存する。既存の warm catalog があれば共有し、cold open は worker が行う。旧世代の遅れた書込も stamp 不一致で再利用されない。通常 PDF の保存経路は従来どおり |
| Ctrl+F メタデータフィルター | `std::thread` (`metadata-search`) + request 専用 `rayon::ThreadPool` | 外側 1 本 + Pass 2 最大 8 本 | Pass 1 の構造項目は逐次、画像 / 動画の on-demand メタ読みだけ 8 並列。前面検索なので `ActivityGate` は使わない。cancel 後は未開始 item を止め、開始済み item の結果までを部分結果として返す。XMP cache miss は正規化 path ごとの `OnceLock` で重複排除 |
| ファイル一覧の場所 worker (§1.1268) | `std::thread` (常駐) | 入れ子を除いた一番外側の場所ごとに 1 本 | notify-rs の監視・変更の反映・フォルダを歩く処理・`file_list.db` への書き込み・完走印を所有する。1 フォルダ読むごとに停止と一時停止を見る。結果を索引の supervisor と別バージョン索引の登録へ配る。所有者は metadata 構成 worker だけ |
| メタ索引 supervisor (Ctrl+G 用) | `std::thread` (常駐) | 実効 ownership のお気に入りごとに 1 本 | 場所 worker からの知らせの受信 + 一覧との比較 + supervisor 内の逐次 ingest/apply を統括。監視とフォルダの走査は持たない。Tantivy writer は単一 `FtsWriterDispatcher` が所有し、commit/reload reply 成功後に SQLite を apply する。caller が reply を放棄しても永続化失敗は共有 reporter へ届く |
| メタ ingest/apply | supervisor スレッド内の逐次処理 | 各 supervisor に 1。速度プロファイルは共有 I/O permit を調整 | メタ抽出 + dispatcher への batch (100 件 or 5 秒) + commit/reload 成功後に fts_meta upsert_meta_ok / delete_paths (Tantivy First)。独立した 1/2/4 ingest worker は作らない |
| メタ構成/startup cleanup | `metadata_reconfiguration::Runtime` worker | manager に 1 | 固定構成の ownership cleanup/Failed reconciliation→場所 worker・supervisor spawn、索引から一覧への移行、構成変更の cancel/join/cleanup/spawn を所有。構成変更は、変えた所と重なる組だけを全部止めてから 1 回で作り直す。constructor/result送信/overlay解除は完了を待たない。起動 count 点検は常時実行し、cleanup 前の snapshot を使い、欠落疑いは log/通知/pending。UI は共有 maintenance view だけを読む |
| 一覧と索引の比較 | メタ索引 supervisor スレッド内の逐次処理 | 起動・歩き終えた範囲・変わったフォルダごとに 1 | `file_list.db` ↔ `fts_meta.db` を範囲で比べ、追加・変更・削除へ分ける。フォルダは読まず、消す直前にだけ実際のファイルを確かめる。Tantivy の path 全集合は照合しない |
| 場所の FsWatcher | `std::thread` (notify-rs 内部) | 場所 worker ごとに 1 本 | `ReadDirectoryChangesW` + 500ms debounce → `DebouncedChange` 送信 |
| 名前索引 supervisor (Ctrl+S 用) | `std::thread` (常駐) | 有効な正規化 root ごとに 1 本 (`auto_index_structure=true`) | manager が stop/join/clear/start を直列化し、完走印も同じ root の所有。印一致の起動は watcher 開始後の初回 Full だけ省く。手動 Full は owner mailbox で構成採用後・pause 再開後に実行 |
| Ctrl+G クエリワーカー | `std::thread` (使い捨て) | 1 入力ごとに spawn | Tantivy ページング (Searcher snapshot 固定) + token matching (post-filter で Tantivy STORED 原文を引く) + streaming 送信 |
| タグ書き込みワーカー | `std::thread` (常駐) | 1 | UI の Toggle / Add / Remove / Clear / SetTags を serial に処理し、**`tags.db` だけ**を更新する。メディア本体 / XMP / Tantivy には書かない (`docs/tag-catalog-redesign-plan.md` D13)。サイドカー `mimageviewer.dat` へのミラーは結果を受けた UI スレッド側が行う |
| 補正レイヤー書き込みワーカー | `std::thread` (常駐、最初の保存で遅延起動) | 1 | 補正レイヤー文書の直列化 (q8 量子化 → deflate → base64) + `local_adjust.db` 書き込み。24MP で 70.6ms、かつマスク系スライダーのドラッグ中は毎フレーム走っていた。**同じ page key は最新 generation だけ書く** (要求 1 件が原寸マスクを抱えるので、合体しないとキューにメモリが積み上がる)。サイドカー `mimageviewer.dat` へのミラーは、結果 (`EditStoreOutcome`) が `Committed` のときだけ UI スレッド側が行う (R-26、§5.7) |
| 編集内容の一括貼り付け / リセット | `std::thread` (`edit-bundle-bulk`) + bounded mpsc + `Arc<AtomicBool>` | 一括 job ごとに 1 本。回転だけのリセットは worker 0 本 | UI は在メモリ状態だけで対象と種類別件数を確定する。開始前に補正レイヤー producer と保存 worker の非同期 fence を待ち、後着の保存が一括 transaction を上書きしないようにする。worker は対象順に、未取得の通常画像 / ZIP 内画像 / raster PDF の寸法解決、貼り付け bundle の変換、リセット時に残す 6 DB 項目の strict 読み込み、対象 1 件ごとの attached transaction を行い、結果を 1 件ずつ返す。UI は成功結果だけ runtime / cache / sidecar へ反映し、必要なら同じ対象の回転を解除する。キャンセルは次の対象へ進む前に確認し、適用済み項目は保持する。プロセス終了時は次 item を止め、進行中 item の outcome を受信・反映してから join し、既存の sidecar flush へ渡す |
| タスクトレイ (§1.1442) | `std::thread` (常駐) | 0 or 1 (最初の設定 ON で起動、登録失敗またはプロセス終了まで) | `mimv-tray` スレッドで Menu・イベント handler を 1 度作り、`PeekMessageW` ポンプ (50ms 周期) で最新の表示希望・tooltip・pause を読み取る。ON/OFF は TrayIcon (隠し HWND) の生成・破棄のみ。`TrayIconEvent` / `MenuEvent` の handler から Win32 操作・pause / throttle の即時反映と `TrayEvent` の try_send。UI は毎回 pause を現在の状態へ合わせる |

音楽解析の進行中結果と spectrum PCM は `MusicAnalysisSource` (所有 viewer context、fs index、player、load sequence、path、`applied` stream index) に属する。所有 context が mount されたときだけ受信し、player または source が変わった結果は破棄する。live fork で同じ player / path / `applied` stream が ParkedLive に移る場合は source と進行中 worker の所有 context だけを移し、解析結果と PCM を保持する。旧 context の終了は移管済みの解析を消さない。トラック選択の確定前は旧 `applied` の表示を保ち、確定時に解析・PCM・row raster・spectrum を作り直す。波形の session / holdover は viewer bundle と一緒に移動し、worker 内 raster LRU と永続 chunk も `applied` stream index で分離する。永続 chunk は `video_wave_chunks_track` に新規保存し、既定トラックだけ旧 `video_wave_chunks` を互換読みする。

EPUB の開封待ちは各状態が論理パスと読取リースを一緒に所有する。分類候補、起動・二重起動通知・しおりのパス解決、staged 履歴、スマートフォルダの ChildPreflight / ChildReady、コレクションの採用待ち、PDF 列挙・パスワード・変換待ちから表示中・退避中の viewer context まで、引き継ぎは先に次の所有者へリースを共有してから旧状態を破棄する。`ReadTarget` の EPUB 世代はリースを必須とする型で、Remote の解決済み要求、PDF 列挙・描画・派生生成も使用終了まで保持する。所有者を後から走査する同期表は置かない。拡張子で EPUB と分かれば分類前に取得し、フォルダと判明した場合は解放する。UI の取得は待機や I/O を伴わず、背景読み手は削除が先行した場合にその終了後の世代を解決する。

保存コレクションの同revision navigationは viewer bundle の`Ready / Empty`が持つ準備済み順序・
sidecar / pin payloadを Collection ID、revision、display order、sidecar探索fingerprint、画像と動画の
重複規則、動画sidecar規則、pin mutation stamp の全 key 一致時だけ再利用し、移動候補と見開きslotの
実在はworkerで再確認する。いずれかの不一致または `Oversized` は全 prepare へ戻る。
動画pin WebP mapはvideo workerと`Arc`共有し、保持は64 MiBまで。超過時は全件prepareへ戻り、
内容を省略しない。Remoteの永続コレクションは単一engineを全IPC workerが共有するため、
認証済みsession ownerとrefresh epochで1件のprepared / full wire factsを所有し、
明示snapshot・session交代・revision / 設定変更で再構築する。actor watch、request lease、cancel、
target path guardはcache hitでも毎要求実行する。

**rayon は通常サムネイル生成には使っていない** (逐次ワーカーの方がキャンセル制御しやすいため)。

---

2026-08-09 以降、上表の「mIV Remote Page 最終合成」の同時実行欄と末尾の直列取得記述は
次の契約で読み替える。remote heavy worker は利用者設定の半分・最大 3 本、prefetch は
`min(heavy_workers - 1, 2)` 本で、foreground 用に常に 1 本を予約する。同時 prefetch は互いを
cancel しない。進行中 prefetch は対象 `RemoteAddress` と cancel token を組で登録し、foreground
は自ページと `render_context.spread_partner` に一致する prefetch を保持して、それ以外だけを
cancel する。Web 側も同時 2 件で、503
`ipc_busy` は pending 末尾へ戻して `Retry-After` 後に再開する。ただし Web の foreground が
進行中 prefetch へ相乗りした場合、その active entry は前景待機者数を持ち、先読み計画や別の
foreground は前景待機者がいる間その共有通信を cancel しない。foreground 自身の cancel は
共有 controller ではなく、その待機だけへ適用する。

動画シークストリップ画像 worker は通常の keyframe-only 高速経路を維持し、NoFrame / decode /
convert failure の素材だけ成功セルを維持したまま software full-frame + 1 raw index gap pre-roll へ
file-local fallback する。close / 動画切替 / fullscreen 終了の cancel owner は変わらない。

通常 PDF と固定済み EPUB の列挙は呼出元で合流登録し、新しい実行要求だけ `pdf-enumerate-nav` スレッドを起こす。未固定 EPUB の admission は専用の背景スレッドで source stat・DB 照合・登録・エンコードを行う。固定表 mutex はメモリ検索・挿入だけを保護し、stat・DB 照合中は保持しない。同じ実読込パスへの追加 waiter はスレッドを増やさない。

直接 open と Smart の PDF を開く途中のパスワードは `PdfOpenPassword` が値と由来 (`Entered` / `Saved` /
`Session`) を一緒に持ち、表示中の `pdf_current_password` は一覧の採用時だけ更新する
(§1.1242 / §1.1244)。列挙の失敗・取消・採用拒否で現セッションを失わず、入力値と保存値を
試した拒否だけを「正しくありません」と知らせる。由来は文言と成功時の保存処理を決める。
失敗・取消は保存行を変えない。入力値と保存指定は要求の `PdfOpenPassword` に
`Entered { save }` として保持する。列挙 pending、`retained_source`、採用準備と
`FirstDisplayAction::Pdf` が値を所有し、context の入力記録や退避・復元は設けない。
共通成功処理は `Entered { save: true }` を保存し、`Entered { save: false }` では
異なる保存値がある場合だけ消す。その他の由来では触らない。後段の `pdf_meta` はその状態を使う。
再入力は明示した override を使うため、古い保存値を残しても自動的に繰り返さない。
採用済み仮ページの検証失敗 (`CommittedVerification`) では、その PDF の現在値を消す。
隣の本の先読みは worker が保存値のみを解決し、成功時の `pdf_meta.password_required` は
保存値があれば `true` とする。保存値なしの負のメタ情報と、既存サムネイルによる skip は保つ。
入力待ちのモーダルは既存のままとし、ページ数キャッシュによる即時採用も維持する。
コレクションの再入力は `PdfPages` payload に入力値を添え、共通物理採用と prepared PDF の
両経路へ override を渡す。履歴の子も由来を保つ。採用前の現在値の書換えは行わない。
再生窓を独立させる採用でも、入力値は pending / FirstDisplayAction と一緒に採用先へ渡る。

ナビゲーション preflight（物理 staged／履歴、コレクション候補、PDF パスワード再開）の
PDF 列挙も、利用者が採用を待つため同じナビ用列挙（Critical）と実行中要求の合流を使う。
v4.2.0 の staged 化で背景用の同期列挙（Normal）を通るようになり、旧本の可視サムネイル
（HighNormal）を待つ退行が入っていた。背景の metadata／cache／Remote 等は Normal を維持する。
preflight worker は結果と取消通知を channel select で待ち、取消時はその待ち手の lease だけを
離脱させる。最後の待ち手だけが既存の source cancel を立てる。候補間で待ち手を持ち越さない。
登録で `Start` を得た admission は、起点の UI 待ち手が取り消されても共有 worker の起動責任を保つ。
起動を省略するのは、全待ち手の離脱で `source_cancel` が立った場合だけとし、合流済み待ち手を残して起動を捨てない。
read target は従来と同じ worker 解決・EPUB lease を使い、合流キーは
`(read_path, password, want_direction)` のまま。取消監視の polling や新しい優先度枠は追加しない。
既存の連続ナビを保つためモーダル化は行わず、列挙と取消の所有を既存 coordinator に揃える。
Critical 同士は既存レーンを共有するため、前面描画に対する専用の追加予約はない。

EPUB の最初の固定と内容同定台帳への書込は、本ごとの固定ロックで直列化する。backfill / stage-0 は worker 上で来歴確認から SQLite 更新まで保持する。復元は候補分岐時の未固定元状態を保持し、対象範囲lease内でコピー前に再照合して、編集行コピーと台帳昇格まで保持する。範囲外の本の固定は待たせない。rename / purge / restore copy の共通 STORES 更新は EPUB キーを含み得る対象パス範囲だけ lease を保持し、PDF・画像の exact key は待たせない。UI のピン要求作成では EPUB の stat をせず、worker で世代 stamp を解決する。元 EPUB が消えたピン要求は worker で通常のフォルダ代表要求へ戻る。ドライブ一覧の cache-only worker は seed の EPUB 出所と世代を比較する。

### 一覧全体の長さ・AIメタデータ取得

長さ順・長さ facet (§1.762) とAI facet (§1.835) は一覧全体の取得範囲とフィールド要件を分離し、
既存 `AllRequirements` session の `WholeListing` で`items`全体を走査する。
表示集合の外では`ListingMetaRequirements { duration, ai }`に含まれるフィールドだけを取得する。
長さだけの要求で AI・日時・画像寸法・ページ数を増やさず、AIだけの要求で動画probeを増やさない。
表示集合内の既存要件と選択情報の対象の例外は保つ。長さ順は物理フォルダだけで有効、facet はどの一覧でも有効。
要件は最後の Item と Finished の間も維持し、未充足要件がある間は可視近傍の `VisibleStage` に置き換えない。
画面内 Normal / 画面外 Low の既存 priority と `RetryLater` の同一覧世代での終端を維持する。

`listing_meta_scan_proof: Option<ListingMetaScanProof>` は viewer context の details bundle と同じ所有境界で保持する。
証明は計画開始時の一覧世代・件数・要件snapshotを持つ。全件sessionがFinished・メモリ充足で即時完了・
対象0件で完了し、(`items_generation`, `items.len()`)が現在と一致したときだけ記録する。
計画中に要件が減っても取得フィールドは開始時snapshotを維持し、現在の未充足要件が空でも
snapshotを持つ全体FinishedはReconcilingへ回さず、完了helperで証明を立てる。
同じ一覧の既存証明とは要件の和をとり、長さ／AIの取得済み要件を失わない。
取得中に対象が変わるか、未充足要件を取得中のsnapshotが含まなければ旧sessionを取り消して
`NotRequested`へ戻し、再計画する。段階取得は未充足要件が無くなってから許し、全体走査の
Finishedのsnapshotを証明へ渡す。全体要件がある間、利用者の停止は`Cancelled`を維持し、自動再開しない。
停止と選択情報の補助取得は有効な証明を消さない。AIメニューの初回要求も、有効なAI証明があれば
requestedの印だけを立て、停止状態を無効化しない。一覧installで証明を破棄し、対象変更は証明不一致から再計画する。
fork先はNone、park / mountはcacheと一緒に保持し、兄弟contextを変えない。
長さ／AIそれぞれが証明されるまでその条件だけを適用せず、証明によって判定可能になった完了時に表示集合を再構築する。

全体proofは通常列の完了を示さない。表示集合の拡大で新たな行の通常列が未充足なら、既存rebuild走査内の
local boolと昇順の旧集合を進むカーソルで線形に検出し、pending無し・ReadyからNotRequestedへ戻して
既存の予算付きAllRequirementsを使う。proof・cacheを保持し、pendingは既存の表示revision失効へ従う。
全体要件がある停止中は利用者の再開を待つ。全体要件が無く通常列だけの一覧は、評価・サイズ等の再投影で
CancelledからNotRequestedへ戻り自動再開する従来の挙動を保つ。Readyからの縮小や完了後の
rebuildでは不要な再開を立てず、通常列の完了時には既存rebuild_details_orderで並べ替える。
追加のApp状態・owner・UI全走査・I/Oは作らない (採用追補は[§1.835 §4.2.2-10](facet-projection-key-835-plan.md))。

一覧の長さ順は materialize 時の snapshot に固定し、長さの取得完了から自動では並べ直さない。
長さ順の選択・再選択は worker 再走査へ通し、catalog の一括 read-only lookup もそこで行う。
受理済み一覧の capabilities で非対応の一覧と Remote を名前順へ正規化する。

`poll_details_meta_load` の既存 details-meta worker に統合する。Thumbnail モードの
`thumb_show_media_duration` が ON なら、現在 viewer の `keep_set_sorted()` (可視 + 先読み) と
選択情報の対象 1 件から bounded stage を作る。範囲変更は既存 scroll idle gate 後に snapshot を
差し替え、`invalidate_details_meta_requirements` で旧 worker / revision を無効化する。
Thumbnail / Details の切替も同じ取消・revision 更新を通す。Thumbnail の範囲限定ジョブの
完了通知が、Details の全件取得を完了させることはない。
専用選択情報バー・ツールチップの要求は一覧の列とは独立して同じ計画に合流し、モード切替後も
選択項目を取得する。選択変更は画面外・画像等でも待たずに同じ stage へ反映する。
全件計画中は既存 target の要求項目を合流し、worker 実行中は既存優先キューへ追加する。
完了後の不足分は選択項目を含む bounded stage とし、全件走査の cursor を巻き戻さない。
AI ファセットの全件取得は維持し、長さ順・長さ facet の要件が無い場合は
メディア取得だけ可視近傍に絞る。AI 全件取得後も新しい範囲を同じ staged reconciliation で取得する。
既存 pending request の `DetailsMetaScanScope::{AllRequirements, VisibleStage}` が走査範囲を所有し、
完了済み AI scan の後続は可視近傍だけを計画する。初回 AI 要求は進行中の長さ stage を取り消して
全件要求へ戻す。長さだけの後続 stage は取得済み AI 候補を非準備状態へ戻さず、AI 集計 cache も
AI 値または source identity が変わった patch だけで無効化する。

worker は既存有界 catalog LRU / semaphore で `video_meta` を照会し、miss 時だけ FFmpeg probe を
行う。`DetailsMediaProbeOutcome::{Read, Unreadable, Interrupted}` が読取結果の所有者で、
`Read` / `Unreadable` だけ DB に保存する。FFmpeg のエラーを保持し、内容不正・利用可能な
stream 不在・非対応 codec / container だけを `Unreadable` とする。アクセス拒否・共有違反・
ファイル不在・一般 I/O エラー、取消、10 秒 timeout は `Interrupted` であり永続化しない。
メモリ内は `DetailsMediaMeta::{NotFetched, Read, Unreadable, RetryLater}` が状態と値を所有する。
`RetryLater` は試行時の既存 `items_generation` だけで取得済みと扱うため、同じ一覧で連続 probe
せず、フォルダの再 open では世代が変わって再取得できる。取消は既存 worker 取消終端へ進む。
UI は既存 `DetailsLazyMeta` を読むだけ。古い source identity の読取結果は公開前に破棄する。
catalog の詳細・aggregate lookup・簡素化判断は [catalog-design.md](catalog-design.md) を参照。

### 色スキャンの RAW half 現像

色スキャンは既存の専有 worker と scan cancel flag を所有し、通常 RAW・ZIP 内 RAW・
ZIP 自動/pin 代表を `process_load_request` の `RawThumbHandoff::DedicatedWorker` へ渡す。
プレビューの判定と half 現像はキャッシュ作成/画質サンプルと同じ worker 用 decoder、
実行枠は App 共通 `RawDevelopExecutor` の Background を使う。色 worker は他の permit を
保持せずに channel で待ち、executor の枠が返った後に縮小・保存・パレット抽出を行う。
50 ms の channel wait ごとに取消を観測し、自分の ticket を cancel して worker を終了する。
待機中の job は列から除去し、実行中の native call は join せず実終了まで枠を保持する。
`canceled` な thumbnail 結果は scan を取消し、空パレットを Item として公開しない。
既存 scan_id / scope signature / 代表 identity による適用境界と grid の RAW 所有状態は変更しない。

## 2. スレッド間通信

### サイドカー復元と編集プレビュー (§1.1219、2026-12-26)

`sidecar-restore-commit` は commit の確定差分から mask / conceal / local-adjust / crop /
comic の鍵の和を取り、送信専用 `EditPreviewInvalidator` で `DeleteImported` を既存 FIFO に送る。
プレビュー worker は行の DELETE を commit し、接続 mutex 内で epoch を進めてから lock を離す。
ファイルの後始末は best effort (失敗はログのみ) とし、通知→成功 ACK を送る。DB 失敗だけは Err。
commit worker が ACK を待ってから Running の結果を返し、UI は再開前に通知を回収する。
空差分は何も消さず、adjusted は固定代表の補正更新へ渡す。probe で編集取り込みが必要なら
サービス未取得時は開始しない。probe 後の sidecar 変更でサービス無しの編集差分が生じても
panic せず、既存の Warning として通知する。
通知の適用は mounted と at rest の全 context を既存 mount 境界で巡回する。鍵の集合に対し
各一覧・代表キーを一度ずつ走査し、対象番号を一括退去する。各読込キューの除外も一度だけ行う。
adjusted は通常ページの補正済みテクスチャと固定代表を全 context で失効する。
閉じる／ページ替えの保存時は、local-adjust / mask / conceal / crop の共通 page key 集合と
context の idx 集合で有無が食い違えば (追加・削除の両方向)、
`skip_stale_context_editing_state` を記録し、Save も Delete も送らない (§1.1334)。
CP932 ZIP のキー移行後は、物理一覧の DB hydration と、採用済みの有効な書き込み stamp を持つ
page-edit snapshot から、確認できたキーを共通集合へ追加する (削除はしない)。
local-adjust の保存待ち／volatile なキーは読み取りで補わず、新しいメモリ上の有無を優先する。
これにより取り込み前の別窓から古いプレビューが復活しない。反映後の保存は通常の判定へ戻る。
取り込みの実行中かどうかは判定に使わない。フォルダ単位で止めると対象外のページの保存まで失われるため。
削除 ACK から共通の有無への反映までに別窓が閉じる経路は §1.1327 に残る。
注釈は共通集合に鍵があって文書項目が未読込なら同じ Skip とし、空 Vec の明示削除は拒まない。
保存通知後の待ち直しは、要求への付加と共通の `thumbnail_edit_preview_key` 判定で
プレビューを頼む項目だけを待つ。編集の無いページは通常画像を残して待ちを終える。
手動代表画像を継ぐ親の明示キーは引き続き待つ。10 秒の期限と再描画間隔は変えない (K2・K5)。
旧 epoch の後着サムネイルは既存受理境界で拒否する。独立した preview-clear phase は持たない。
結果を返さない commit 停止だけは live / discarded とも復旧 worker が全件 clear の ACK を待つ。
UI thread の待機は追加しない。編集の commit 後、プレビュー削除の完了前に終了すると (トレイからの終了を含む)、
取り込んだページの古いプレビューが残り得る。v6.6.0 は取り込み前に全件を消していたので残らず、この点は前より悪い。
編集は失われず、全画面で開いて戻ると直る。これと削除失敗は既定のまれな失敗の扱いとし、
復旧状態・再試行を増やさない。既存のモーダル復元へ集約するため、新たな並行操作は許可しない。

### 2.1 共有アトミック

| 名前 | 型 | 書き手 | 読み手 | 用途 |
| --- | --- | --- | --- | --- |
| `cancel_token` | `Arc<AtomicBool>` | UI (フォルダ切替) | 全ワーカー | 停止シグナル |
| `scroll_hint` | `Arc<AtomicUsize>` | UI (スクロール) | サムネワーカー | 優先度計算の基準 |
| `keep_start_shared` / `keep_end_shared` | `Arc<AtomicUsize>` | UI | サムネワーカー | 範囲外の要求を破棄する境界 |
| `visible_end_shared` | `Arc<AtomicUsize>` | UI | サムネワーカー | 可視範囲の終端 (exclusive)。先読み forward 側の距離計算に使用 |
| `display_px_shared` | `Arc<AtomicU32>` | UI (設定変更) | サムネワーカー | 生成時の目標ピクセル数 |
| `cache_gen_done` | `Arc<AtomicUsize>` | キャッシュ生成 rayon | UI | 進捗カウンタ |
| `SupervisorHandle.cancel` | `Arc<AtomicBool>` | UI (お気に入り OFF, App drop) | メタ / 名前索引 supervisor | supervisor 全体の停止シグナル |
| `GlobalSearchHandle.cancel` | `Arc<AtomicBool>` | UI (クエリ変更, バー閉じ, folder 遷移, Handle drop) | Ctrl+G クエリワーカー | Tantivy ページングループの中断 |
| `ExternalMaterializePending.cancel` / `MaterializerInner.generation` | `Arc<AtomicBool>` / `AtomicU64` | UI (明示取消、新要求、終了) | `external-tool-materialize` worker | request cancel と materializer 世代を別々に検査し、無効化された結果から起動しない。所有 context の mutation / close は Preparing の locator を無効化するが、具体的 source 確定後のナビ移動は cancel しない |
| `MaterializeProgress.completed` | `AtomicUsize` | `external-tool-materialize` worker | UI | 完了 target 数。stage 文言は同 owner の小さな `Mutex<String>` で渡し、UI は 50ms repaint polling で進捗 modal を更新する |
| `tag_write_worker.shutdown` | `Arc<AtomicBool>` | App drop | タグ書き込みワーカー | 書込ループの停止 |
| `tag_write_worker.release_db_requested` / `.db_released` | `Arc<AtomicBool>` | UI (明示メタ情報 import) / worker | タグ書き込みワーカー | import が WAL → rollback journal へ切り替える間、worker に `TagsDb` 接続を手放させる要求と、その ACK |
| `ContentIdentityDetectionPending.cancel` | `Arc<AtomicBool>` | UI (フォルダ切替、設定 OFF、App drop) | content identity 検出 worker | Low permit 待ち、target 境界、段 1 / 2 の read 境界で検出を中断する |
| `ContentIdentityIndexLoadPending.cancel` | `Arc<AtomicBool>` | UI (台帳 snapshot 再失効、設定 OFF、App drop) | content identity index load worker | Low permit 待ちと台帳行境界で全件 snapshot 読込を中断し、cancel 後の結果を publish しない |
| `ContentIdentityBackfillPending.cancel` | `Arc<AtomicBool>` | UI (フォルダ切替、設定 OFF、App drop) | content identity backfill worker | Low permit 待ち、物理ファイル境界、hash chunk 境界で既存編集の遡り記録を中断する |
| `NativeVideoOutput.source_epoch` | `Arc<AtomicU64>` | UI / native presenter | UI / native presenter | native presenter 再利用時の stale event 防止。`SwitchSource` ごとに epoch を進め、presenter から UI へ送る `NativeVideoOutputEvent` に付与する。UI は現在の player epoch と一致しない event を破棄する |
| `NativeVideoOutput.faulted` | `Arc<AtomicBool>` | native render / window pump | UI / window pump | output lifetime の一方向故障印 (§1.135)。詳細ログ・init_error の lock より先に公開し、closed 公開前の source swap を拒否する。通知の take や source switch で下ろさず、通常 open の新 output だけが false から始まる。詳細は [動画ライフサイクル](video-architecture.md#ライフサイクル管理) |
| native output の `channel_fault` | `Arc<NativeChannelFaults>` (`AtomicU32`) | output／command／window／pump-control／lifecycle の各 route | window pump | セッション単位の route＋Full／Disconnected／poison を fetch_or で記録し、swap で snapshot を回収する。停止中の切断だけを正常扱いとする観測順は [動画設計 §1.1011](video-architecture.md) を参照。実装済み・関連テスト成功・実機未確認 |
| `VideoDynamicState.present_path` | `Arc<AtomicU8>` | native-video-presenter (= `record_present`) | UI (右パネル overlay 描画) | per-frame のプレゼン経路 (Pending / GPU / CPU)。`d3d11_shared` なら GPU、`cpu_upload` なら CPU を store。デインターレース ON で CPU 経路に落ちた場合の右パネル「フレーム表示」表示根拠 |
| `VideoDynamicState.deinterlace_status` | `Arc<AtomicU8>` | video-decode (`run_video_decode`) | UI (右パネル overlay 描画) | bwdif フィルタの動的状態 (Pending / Inactive / Active / Failed)。フィルタ初期化成功 → Active、失敗 → Failed、Auto モードで素材プログレッシブ判定 → Inactive、seek 直後 → Pending。Settings = Off は decode 開始時に Inactive |
| `VideoDynamicState.interlace_detected` | `Arc<AtomicBool>` | video-decode (`run_video_decode`) | UI (右パネル overlay 描画) | `stream_interlaced || frame_interlaced` の latched 検出。一度 true になったら同 source 再生中は維持 (= 微小な interlaced フレーム混入でも表示安定)。`VideoPlayer::open` ごとに新 Arc 生成で false 初期化 |
| `ActivityGate.paused` (v0.9) | `AtomicBool` | UI / tray thread | `wait_until_idle` を呼ぶ全ワーカー (walker / ingest / name_bulk_indexer) | true の間 wait ループが解除 or cancel まで抜けない。cancel は貫通 (終了時の固まり防止)。tray thread はクリック時に即時反映し、UI は常駐 ON・窓非表示・pause 設定 ON の積へ毎回合わせる。Ctrl+G 検索中は paused ではなく `bump()` を継続して、検索完了後に通常の quiet threshold で自然再開させる |
| `TrayController.display_request` (§1.1442) | `Arc<Mutex<TrayDisplayRequest>>` | UI | tray thread | アイコン表示希望と最新 tooltip。短いコピーの間だけ lock を持ち、Win32 / 部品操作は lock の外で行う |
| `TrayController.pause_checked` (§1.1442) | `Arc<AtomicBool>` | UI / tray thread | UI / tray thread | 一時停止の印の正本。UI の設定同期は store、クリックは fetch_xor。checkmark は tray thread がこの値へ合わせ、UI は ON の間だけ設定へ書き戻す |
| `resident_media_wake_enabled` / `resident_media_wake_pending` | `Arc<AtomicBool>` | App / tray thread | tray thread / App | enabled は既存 media owner の再生継続 projection。pending は posted `WM_PAINT` 1 件の claim で、tray thread は false→true を取れた場合だけ投函し、`App::update` 入口が false に戻す。可視化・enabled=false・投函失敗でも reset し、未消化 wake を高々 1 件に保つ |
| `GlobalIoSemaphore.throttled` (v0.9) | `Mutex` ガード | UI (ウィンドウ hide/show) | 全インデクサ worker | true の間、実効 permit=1 (in_use ≥ 1 なら新規 acquire 不可)。解除で `notify_all` |

**ルール**: アトミックは単発の値伝搬にのみ使う。リスト/辞書の共有は `Arc<Mutex<...>>` か mpsc。

### 2.2 チャネル

| 名前 | 方向 | 内容 |
| --- | --- | --- |
| `tx / rx` (App) | ワーカー → UI | `ThumbMsg` は idx / items_gen / request_id と typed payload を持つ。`SourcePixels` は画像側の採用/破棄と保存/保存省略の `Finalized` の両終端、終端 `Pixels` は採用/破棄、`ProvisionalPixels` はseed検証も待つ。`NoArt` / `Failed` / `Canceled` は画像なし終端。`AwaitingForeground { display_px }` はRAW half未submitの相関付き終端で、IDのない前面待ち需要slotを残し表示を変えない。context-localな `ThumbnailRequests` が予約とCPU画像を所有し、UI副作用より先に相関を検査する。通知契約をoriginや表示状態から推測しない |
| `fs_pending[idx].1` | フルスクリーンスレッド → UI | `FsLoadResult`: **DimsOnly / AnimationExpansionStarted (ともに非終端) / Static / Animated / Failed**。pending は `fs_cache` / `fs_early_dims` / `fs_upload_backlog` と同じ viewer-context-owned `items_generation` を保持する。`DimsOnly` はヘッダ解析直後に先行送信される原寸ヒントで、UI は同世代だけ `fs_early_dims` に積み fs_pending は維持する。`AnimationExpansionStarted` は GIF / APNG / Animated WebP と decoder が確認した時刻で、pending が保持して終端結果と一緒に upload backlog へ渡す。ページ離脱、cancel、世代変更では確認時刻を捨てる。終端結果も upload backlog と final cache の各着地点で同世代だけ採用し、不一致は通常ログへ記録して破棄する。詳細は [display-pipeline.md §2.2](display-pipeline.md) 参照 |
| `ai_upscale_pending[idx].1` | AI スレッド → UI | `UpscaleResult` |
| `final_effect_pending[key].rx` | カラー化 / 最終エフェクト worker → UI | 共有 executor の `FinalCompositeResult::Ready { pixels, elapsed_ms, timing }` / `Cancelled`。`timing` は色調補正、smart sharpen、カラー化判定／適用、Creative LUT、post filter の段階別時間を保持する。receiver は composite key、画像 index、`items_generation`、表示 / 先読み区分と同じ viewer context に保持し、stale 結果を texture cache へ公開しない。先読み結果も UI 側で完成 texture を 1 枚ずつ upload する |
| `local_adjust_pending[idx].rx` | local / conceal materialization worker → UI | `EditMaterializeResult`。request は `items_generation`、`input_seq` と、local なら `LocalAdjustResultKey`、conceal なら `EditResultKey` を持つ。pending map は `ViewerContextBundle` 所有で context の swap / park とともに移動し、bundle drop / clear では cancel token を立てる。受信時は pending request identity と現在の generation key の両方を検証してから cache へ公開する |
| `content_identity_detection_pending.rx` | content identity 検出 worker → UI | `DetectionResult`。候補、`has_restorable_content = 0` の検出 hash cache 行、`items_generation`、物理 folder key を持つ。cache 行は段 0 の復元元 index には入らず、同一 size / mtime の再訪では worker が保存済み hash を再利用してファイルを読まない。UI は設定 ON、同 generation、同 folder key、物理 Folder surface の全条件を再検証し、stale result を破棄する |
| `content_identity_backfill_pending.rx` | content identity backfill worker → UI | `BackfillResult`。完了した ledger 行と per-file error 数を持つ。各完了行は同時に recorder の global update channel へ送られるため、folder switch で pending owner を drop しても commit 済み row は次の index poll に残る |
| `content_identity_restore_pending.rx` | content identity 復元 worker → UI | `ContentRestoreReport`。batch copy 件数、拒否件数、エラー、復元先 identity 行、sidecar mirror、5 種の presence 差分を持つ。UI は report 到着後だけ既存 owner と cache invalidation を適用する |
| `export_pending.rx` | Ctrl+E エクスポート worker → UI | `ExportEvent`: `Started` / `Completed` / `Failed` / `Cancelled` / `AllDone`。UI は毎フレーム `try_recv` で進捗モーダルを更新し、エラーがあればモーダルを残す |
| 外部起動 owner の completion / launch-boundary channels | worker ↔ UI | completion は実体化と起動を 1 操作として集約した `ExternalLaunchCompletion` を返す。worker は実体化後に境界 channel で待ち、UI は同じ frame の Cancel / Esc を処理した tail で materializer generation を検査し `Launch` / `Cancel` を返す。進捗表示より後に積まれた要求は次 frame の checkpoint まで ACK せず、ACK 後はキャンセル操作を表示しない。UI は成否件数と関連付け handler の更新を受け、user-cancel 完了はトーストへ出さない。リスト生成失敗 / パス表現拒否は当該起動の失敗として通知し、`{files}` へ代替しない |
| `pdf_enumerate_pending` | PDF 列挙スレッド → UI | waiter ごとの `PdfEnumerateHandle` receiver。同じ `(path, password)` の実行中 request は結果を全 waiter へ fan-out し、cancel 済み request には合流せず新規 request として開始する |
| PDF ワーカー stdin/stdout | UI プロセス ↔ PDF ワーカープロセス | 長さプレフィクス付きバイナリプロトコル (Enumerate / Render / Shutdown) |
| Ctrl+G `SearchStreamEvent` | Ctrl+G ワーカー → UI | `Batch { hits, scanned_candidates, valid_hits }` / `Done { truncated, reason }` / `Error`。毎フレーム `try_recv` を MAX_EVENTS_PER_FRAME=8 までループ消費 |
| `DebouncedChange` (notify-rs) | FsWatcher → 場所 worker | 500ms ウィンドウで集約した変更イベント (`path`, `ChangeKind`) |
| `file_list_supervisor::Command` | 構成 worker・索引 supervisor → 場所 worker | 開始・全部の確認・1 か所の見直し。停止中も受け付け、歩く仕事は再開まで待たせる |
| `index_list_feed::Event` | 場所 worker → メタ索引 supervisor | 開始の判断・起点の読取結果・変更・部分の結果。索引の一時停止中は受信口で待つ |
| `SupervisorCommand` | UI (`IndexerManager`) → supervisor | 一時停止 / 再開 / フル再スキャン要求 |
| `SimilarIndexNotifier` | 場所 worker → 別バージョン索引 scheduler | 場所の `FsWatcher` の通知を、それを含む登録ごとに event sequence 付き dirty scope / Full へ合流する。scan / prefill commit 後の配列更新は同じ store の `SimilarArrayHandle` へ要求し、scheduler は公開済み store/seq の ack と job-current 確認後に Full 完了印を書く。構成変更は query scope を失効するが、store の初期ロードを再起動しない。更新中も公開済み snapshot で検索できる |
| `similar_index` bounded work queue | 別バージョン索引 coordinator → 16 scan worker | ルーズ画像 1 枚または本 1 冊を単位に、全体 16・ドライブ文字または UNC server/share ごと 8 まで実行する。操作中は既存 `ActivityGate` で 1 / 1 へ縮退し、cancel 時は未開始を捨てても in-flight 全件の終了を待ってから Cancelled を返す。本のページ処理と generation publish は 1 worker 内に閉じる |
| `local_adjust_write_handle` の job / result | UI ↔ 補正レイヤー書き込みワーカー | job = `LocalAdjustWriteJob { key, generation, layers }` (`layers` は `Arc` 共有なので積んでも複製しない)。result = `LocalAdjustWriteCompletion`: `Settled { key, generation, layers, outcome }` / `Superseded { key, generation }`。**`layers` を結果にも載せる**のは、UI がミラーする文書を「worker が実際に書いたもの」に固定するため (メモリから取り直すと、積んでから完了までの間に入った編集を写す)。`Superseded` は成功でも失敗でもないので、ミラーもトーストも出さない |
| `IndexerManager.writer` | 全 FTS 書き込み経路で共有 | `Arc<FtsWriterDispatcher>` — Tantivy は Index あたり writer 1 本制約。専用ディスパッチャースレッドが優先度キュー (Interactive > Background) でジョブを直列処理する。ingest と purge/cleanup は dispatcher に job を `submit` し、writer に直接触らない (§5.5)。通常の tag_write_worker は tags.db のみを更新し、この writer を使わない。 |

### 2.3 ワーカーキュー

| キュー | 型 | 内容 |
| --- | --- | --- |
| `reload_queue` | `Arc<Mutex<Vec<LoadRequest>>>` | 通常サムネイル要求 (Image/ZipImage/PdfPage に加え、PdfFile のフォルダ代表画も IPC 待ちのためここに振る)。PdfPage / PdfFile と固定代表・検索代表は最終読込パスの `PdfCredential` を保持する。優先・keep・idle upgrade・色判定とも UI の要求構築で復号せず、worker がキャッシュ未取得で PDF を実際に読む境界だけで解決し、その読込内の描画・自動切り出し・寸法取得で使い回す。非 PDF は資格情報なし。同じ PDF の検証済みセッション値、保存値、別 PDF のセッション値という既存の選択順を保つ。直接開く処理等の store の復号済み控えは従来どおりで、worker 要求間の新しい控えは設けない。**スクロール中 / visible 待ち中は `prefetch_allowed_now` gate で `req.priority=false` の prefetch enqueue が抑制され、queue 内の既存 prefetch も `q.retain` で prune される** (= PDF pool に prefetch が流れる前に止めて in-flight 占有を防ぐ、docs/prefetch-suppression-during-scroll-plan.md) |
| RAW half handoff (`raw_thumb_develop`) | viewer context ごとの `ItemsGenerationMap<RawThumbPending>` と既存 `reload_queue` | thumbnail worker は前面ならhalfをsubmitして `ThumbMsg` を送らず次の要求へ進む。Local非前面は `AwaitingForeground { display_px }` 一通知と `gen_done` +1で終端し、ticketを作らない。executor は現像枠を返してから画像付き `LoadRequest::RawHalfDeveloped` を queue へ戻し、thumbnail worker が縮小、cache、画像と finalized の 2 通、`gen_done` を担当する。同 idx の新旧 submission ID を照合し、旧完了が新 ticket を外さない。keep 範囲外、items generation、folder 変更、mounted context の pause/park、drop は ticket を cancel し canceled `ThumbMsg` を送る。queue 済み follow-up が keep 外で skip されても `gen_done` を進める |
| `heavy_io_queue` | `Arc<Mutex<Vec<LoadRequest>>>` | Folder/ZipFile/ConvertibleArchive/ZipDir 要求 (本物の同期 I/O または ZIP 内 prefix の代表解決)。Folder の再帰 pin 伝播で行う既存 catalog の read-only open / exact-row WebP lookup もここで実行し、UI スレッドへ SQLite cold open を持ち込まない。reload_queue と同じ prefetch suppression gate を共有 |
| `pdf_pool.queue` | `Arc<(Mutex<JobQueue>, Condvar)>` | PDF ワーカーへのレンダ/列挙要求。`critical` / `high_normal` / `normal` VecDeque + `normal_in_flight` + `workers_busy` + `in_flight_started_at: Vec<Option<Instant>>` (起動時の設定数で固定、worker_id index) を同一 Mutex で保護。起動失敗した worker_id は詰めないため、実際に起動した数ではなく設定数で Vec を確保する。dispatcher は `critical → high_normal → normal` の順で pop する。Critical は従来どおり lane cap の影響を受けない。**`CRITICAL_RESERVATION_ACTIVE` (v1.0.0 から常時 ON)** のとき HighNormal + Normal の in-flight は `max(worker_count - 1, 1)`、Normal の開始だけは `max(worker_count - 2, 1)` までに制限する。これにより最低 1 ワーカーを Critical 用に予約しつつ、Normal 先読みが積まれても HighNormal 用にさらに 1 枠を残す。正式 pool の設定範囲は 3〜10 で、3 / 4 / 10 worker 時も同じ式から HighNormal / Normal cap がそれぞれ 2 / 1、3 / 2、9 / 8 になる。1〜2 の clamp は純関数の防御性と旧構成の回帰テスト用で、初期化結果としては公開しない。HighNormal は `req.priority=true` の可視セルと、`promote_fullscreen_to_high_normal` で昇格した現在 PDF ページ用 (= 画面外先読みより先に処理)。**Viewer-context epoch**: App/bundleの非Clone writerがpublishし、各jobはimmutable owner/generation ticketに従う。UIはatomic＋容量1wakeだけ、pool内maintenanceがNormal/HighNormalをpruneし、popも同じstale predicateを使う。UnscopedとCritical laneはqueued prune対象外。**`CancelWaitPolicy::HarvestOnCancel`** (thumbnail PDF render の cache-savable 経路のみ) では cancel が立っても in-flight IPC の reply を待ち、PDFium が既に処理した render 結果を harvest して cache 保存に進ませる (= 再エントリ時の再 render 地獄を防ぐ)。`promote_to_high_normal` はスクロール後の現可視 PDF サムネを同じ HighNormal lane へ昇格する。 **Open admission gate (2026-08-21)**: lane cap とは別に、**同時に走る文書 open を 3 件 (うち背景 HighNormal/Normal が使えるのは 2 件) に制限する**。open はディスク律速、render は CPU 律速で性質が正反対なため、1 つの並列度で両方を縛らない。ワーカーが既に保持している文書への要求は open を必要としないので **枠を消費せず常に通る** (= ページ送りの定常状態は影響を受けない)。親は `worker_documents: Vec<Option<PdfDocumentIdentity>>` で各ワーカーの保持文書を追跡し、open が要る job は `MSG_OPEN` を 1 往復送ってから本要求を送る。**枠は MSG_OPEN の往復だけを覆い、render 中は保持しない**。さらに上位 lane に「どのワーカーも保持していない文書」の job が待っている間、下位 lane の open は開始しない (前面優先)。判定は `decide_open_admission` / `higher_priority_open_pending` / `decide_lane_dispatch` の純関数で、実行時の待ち時間やストレージ種別には適応させない。 |
| `CatchupQueue` (`thumb_loader.rs`) | `Arc<(Mutex<CatchupQueueState>, Condvar)>` | `pdf_meta` 背景書き込みキュー (v1.0.0)。`high: VecDeque<NeighborPrefetch>` (cap 16) + `low: VecDeque<MetaOnly>` (cap 256) + `pending: HashSet<PathBuf>` を同一 Mutex で保護。worker は high → low の順で pop。同 path が low にいる時に高優先が後から来ると **`high` 空き確認後に `low` から remove → `high` に push** で昇格する (lane が満杯のときだけ drop、lane 間は独立)。詳細は [docs/pdf-page-count-cache-plan.md の「最終形」セクション](pdf-page-count-cache-plan.md) |
| `AiJobQueue` (`app.rs`) | `Arc<(Mutex<AiJobQueueState>, Condvar)>` | final AI (upscale/denoise) ジョブ。`display: VecDeque` (表示中ページ, push_front=LIFO) + `prefetch: VecDeque` (先読み, push_back=FIFO) + `shutdown` を同一 Mutex で保護。`final-ai-worker` が `display → prefetch` の順で pop。enqueue 重複は呼び出し側 `final_ai_pending.contains_key` で dedup。cancel は `final_ai_pending[key].cancel` (Drop でも立つ) を worker が pop 時に確認し、立っていれば推論せず `Cancelled` を返す (= 高速ページ送りで keep_set 外になったジョブは GPU 推論が始まる前に止まる)。PDF の表示中 final AI だけは、保持 LRU に入れる価値が高いので session close / keep-set evict 時に最大 1 件まで `retained_final_ai_orphans` へ移し、live pending から外したまま完走を許可する |
| `texture_backlog` | ローカル Vec (App) | GPU アップロード未完の ColorImage。MAX_TEXTURES_PER_FRAME=8 超過分 |

#### 2.3.1 変換アーカイブ判定 batch の range 追従

RAR開封の共通scan workerは、secretなしのnative headerが後続巻と示した場合にscan・cache照会・
Direct採用・変換前にRejectedを返し、UIの既存Error phaseで最初のファイル名を案内する（§1.355、2026-10-09決定）。
passwordでvolume番号を確認できない場合は名前から推測せず、password後の0画像・入れ子なしのscan結果を
先頭ファイルを案内する通知・logにする。part1／単巻はDirect → DBの実CachedZip → 変換を維持する。
後続巻を先頭巻へ変更して開く／cacheを再利用する879802c44の閲覧経路は撤去する。
新しいpending・rollback・retryは設けず、モーダルscan／convert ownerのcancelと古い完了破棄を維持する。
保存失敗loggerの操作・src／tmp／dst・native code、平易な通知は維持する。
一覧thumbnail／pin sourceの先頭巻解決と失効は変更せず、メーターはsource ownerのtyped header証明で
header確認済み後続巻だけを隠す。cache-only入口も拒否の例外にはしない。
RarVolumeProof（First／Subsequent { first }／UnknownEncrypted）を既存のsource／startup resolve／
OpenPathClassification payloadで運び、Remote／DFSも同じworker-only probeを使う。
別窓bookmarkはstartup resolve完了で採用前に拒否し、snapshotは既存分類ownerのSnapshot証明と
snapshot世代／対象検証後にcache-only採用する。元RAR sourceとZIP backingを既存の
PhysicalHistoryTransition / ArchivePreflightingへ渡し、成功採用でも同じ証明を検証する。
一時的なsnapshot_internal_nav flagに非同期完了の許可を依存させない。UI callback／paintでheader I/Oをしない。
[入口表](book-resume-meter-plan.md#入口と採用前の共通証明)を参照。

`converted_archive_cache_paths` は items generation 開始時に全候補を `Pending` 登録するが、
`ConvertedArchiveCachePathsPending` worker へ渡すのは現在の可視範囲 + thumbnail keep set と、
その範囲内 item の folder-thumb pin 依存先だけである。range 変更は worker を cancel / respawn せず、
UI が共有 desired scope を差し替える。worker は pin root / archive 候補を 1 件開始する前に scope を
読み直すため、範囲外へ出た queued 候補は skip し、既に開始済みの in-flight 1 冊だけを完了させる。
その結果は同 generation なら採用し、現 batch 終了後に新 range の `Pending` key だけを次 batch へ渡す。
終端 key は再投入しない。

2026-10-08の利用者決定により、CachedZipとキャッシュなしのUnavailableは論理sourceを
同じtyped ownerに保持する（未確定ならNone）。メーターはload_pathの可用性ではなく、
Direct / CachedZipの実path、またはsource確定済みUnavailableだけは現在のdata-dirと
論理sourceから純粋計算した変換ZIP keyでBookResumeMetersを参照する。
キャッシュ削除後も保存済みのバーを表示し、Pending／未確定／設定OFFでは非表示。
分割RARの論理sourceはworkerのheader確認で確定し、描画中のI/Oやファイル名推測はしない。

§1.803では変換cacheの実変更を`ArchiveCacheDb`自身の在メモリ変更列へ記録する。
各`ConvertedArchiveSources`は表と反映済みrevisionを一緒に所有し、判定poll・prepared採用・
Smart復元・context mount・snapshot一覧復元で使用前に追いつく。新しい記録があれば、
候補が既にPendingでもそのownerの旧batchをcancelしreceiverを破棄する。
Sourceの記録は元書庫と表keyを照合して該当候補を、AllCachedはCachedZipだけをPendingへ戻す。
利用時刻だけのUPDATEや失敗した書き込みは通知しない。変更列と最大revisionは同じlockで採る。
Smartの表の統合では両方を同一snapshotへ進め、準備も通常一覧のcache優先resolverを使う。
AtRest / Retiring / Smart退避への通知配布は撤去し、表とbatchはcontextとともに移動する。
snapshotの元一覧・固定一覧も素材と表を対で戻す。復帰・swapは共有ストアへ変異を発行しない。
素材はworkerが実際に読んだ書庫のbindingを運び、CPU画像待ちの後の採用直前・判定確定・
保持一覧復元で確定sourceと照合する。§1.820 では同じ表の公開点で、利用可能な読み取り元 (`load_path()` がある状態) の公開 key に項目の書庫 key
または素材の binding が依存する idle upgrade 対象外の記憶も解除する。Legacy の binding が無い行を
項目で拾い、一致する Loaded の texture と無関係な印は保つ。Pending / Unavailable 中は印を維持し、毎フレームの再評価は足さない。
詳細は[表紙計画§31](cover-crop-plan.md)。

pin root の cascade 結果は `converted_archive_pin_root_states` に root 単位で保持する。root が batch
候補になるのは、同 generation / 同 `folder_thumb_depth` で未走査か、記録済み archive key にまだ
`Pending` がある場合だけ。cascade 後に desired scope から外れて archive 判定を skip した場合は、
root 回答と `Pending` key を残すため、scope 復帰時に archive 判定だけを再投入できる。空の cascade
結果と終端 key だけの結果は再投入しない。items generation、代表 pin の set/remove、cascade 深さ変更で
root 回答を失効し、深さが変わった in-flight batch も cancel する。

batch admission は `decide_prefetch_allowed` の scroll idle 100ms / visible-ready / 3秒 backstop を
再利用し、新しい debounce 時間を持たない。判定待ち container 自身は visible blocker へ数えると
cache-only miss と相互待ちになるため除外し、通常サムネイルの Pending だけを blocker とする。
ロールアップ編集 facet (`has_rollup_edit_filter`) のときだけ、一覧の分類を安定させるため folder 全体を
scope にする。Details view は thumbnail keep set を作らないが、この例外 batch は early return 前に
同じ gate で起動する。

フォルダ切替 / items 差し替えでは従来どおり cancel token を立て、通知ごとに `items_generation` を
照合する。scroll による scope 変更では cancel token を立てず、admission が Block 中でも desired
scope だけは更新する。worker は UI state を直接変更せず、候補結果と pin dependency を channel で
逐次通知する。

ワーカーが要求を取り出すときは **優先度 (priority フラグ) → 距離 → forward/backward** でソート。
距離計算は可視範囲の端からの歩数: backward は `scroll_hint - idx`, forward は `idx - visible_end + 1`
で、同距離では forward (次ページ方向) が先。`fs_cache` / AI のページ単位の予備経路も
`+1, -1, +2, -2, ...` の順 (forward 先) を使う (共通ヘルパ: `interleaved_prefetch_positions` と
raw item index へ引き直す `interleaved_prefetch_targets`)。ページ送りの AI 見開きは演出の入切に依らず
表示単位の位置で距離を比較し、同距離では次の単位、単位内は読む順にまとめて追加する。
現在単位の相方は予算を使わず、前後のページ予算を使い切るまで組を丸ごと追加するため境界で切り上がる。
詳細一覧の並べ替え中も前後方向は raw item index の大小ではなく表示順の位置で決める。

### 2.4 GlobalIoSemaphore (I/O 横断調停)

`src/io_semaphore.rs`。PDF ワーカー (設定 3〜10 プロセス、既定 5) / サムネイル背景ジョブ /
インデクサ (walker + ingest) が同時に HDD をシークすると UI スクロールがつまる。
これを防ぐため、**全ワーカー横断で同時 I/O 数を優先度付きで制限する**。

| 優先度 | 用途 |
| --- | --- |
| `High` | UI が今見ているフォルダ / ページ (UI 経路、PDF critical) |
| `Normal` | PDF 背景レンダ、通常サムネイル |
| `Low` | インデクサ (メタ / 名前、速度プロファイルで 1 / 2 / 4 permit) |

実装は `Mutex + Condvar` で自前 (`try_lock + sleep` 禁止、§5.5 参照)。permit の
drop で自動 release + `notify_all` で起床。spurious wakeup 耐性のため条件は
`while` ループで再確認。

cancel token を所有する worker は、permit 待ちにも `acquire_cancellable` を使う。
50ms の timeout は cancel 観測点であり、優先度順序と起床は通常の `acquire` と同じ
Condvar を使う。`None` は失敗ではなく取消終端として扱い、Item / Progress / Finished
などの成功・失敗イベントを送らず、型付きの取消理由を perf / log に残して終了する。

**飢餓ポリシー (明示)**: High が連続投入される間 Low は無制限に待つ。これは
UI 応答性最優先という方針の意図的な選択。アイドル 数秒で High キューが空き、
Low が進む。不足する場面は「AC 電源時のみインデックス」等の別機構で制御する。

---

## 3. キャンセル規約

### 3.1 フォルダ切替時

`load_folder()` が呼ばれたら:

1. 旧 `cancel_token` に `true` をセット
2. 新しい `cancel_token` を作って `Arc` を差し替え
3. 旧 mpsc 受信は drop (新しい tx/rx に置き換え)
4. 新しいワーカーを新トークン付きで spawn
5. 各種キャッシュ (`fs_cache`, `adjustment_cache`, `ai_upscale_cache`, `rotation_cache` …) をクリア

**旧プールを毎回捨てる**のが肝。同じプールを使い回さないので競合を気にしなくてよい。

### 3.1.5 フォルダナビゲーション (Ctrl+↑↓) のキャンセル + アキュームレート

Ctrl+↑/↓ はフォルダツリーを DFS で辿って次の「画像/動画/ZIP/PDF/変換アーカイブがあるフォルダ」を
見つけるが、キーリピート (30Hz) で連打すると、過去は毎プレスで新スレッドを spawn +
旧スレッドに cancel を投げる設計だった。ただし `navigate_folder_with_skip` 自体は
cancel を見ていなかったので、cancel 済みスレッドも DFS を最後まで走り切り、
並行 DFS が FS を奪い合って単発 DFS が 200ms → 1s 級に遅延する事故を起こしていた
(2026-04 セッションで実測、PDF だらけの scan フォルダで顕著)。

現在の挙動 (2026-04 修正後):

- `navigate_folder_with_skip` と `folder_should_stop` は `Option<&AtomicBool>` を受け取り、
  各 DFS ステップとディレクトリエントリ走査のたびに cancel をチェックする。旧スレッドは
  cancel 検出時点で `None` を返して即終了 → FS 競合が消える。
- `start_folder_nav` は in-flight 中の追加プレスを `pending_folder_nav_steps: i32` に
  累積する (forward=+1 / backward=-1)。**新スレッドは spawn しない**。
  累積は `±MAX_PENDING_NAV = 5` で飽和する (それ以上のプレスは捨てる) ので、
  キーを離した後に「離したのに動き続ける」違和感が出ない (drain は最長 ~500ms)。
- 現 nav が完了 → `apply_folder_nav_result` がモード別後処理 → `chain_folder_nav_if_pending`
  で累積が残っていれば 1 消費して次のステップ (新しい current からの DFS) を連鎖起動する。
- 連打中に別経路のナビ (click / favsearch / address / BS) が入ると累積はクリアされ、
  in-flight もキャンセルされる (`load_folder` → `start_loading_items` の既存処理)。

これにより 30 回連打は 30 ステップ分の DFS を逐次的に進める (並行ではなく直列)。
各 DFS 間で cancel チェックが入るので、途中で方向が反転しても即座に対応できる。

#### 3.1.5.1 モード別後処理 (grid / fullscreen / favsearch / smart folder)

Ctrl+↑↓ は複数の起点から発火し、DFS 完了時に異なる後処理が必要になる。同じ非同期
パイプラインで扱えるように `FolderNavMode` をキーにして後処理を分岐している:

| モード | 発火元 | DFS 完了時の処理 |
| --- | --- | --- |
| `Grid` | `navigate()` の Ctrl+↑↓ (通常グリッド) | `load_folder_nav_target(p)` のみ。RAR/7z/LZH などは変換ダイアログまたはキャッシュ経由で開く |
| `Fullscreen` | `handle_fs_navigation` の Ctrl+↑↓ (フルスクリーン中) | `close_fullscreen` → `load_folder_nav_target(p)` → `open_fullscreen(先頭 image-like idx)` |
| `ListOrder { snapshot, from_index }` | Ctrl+Shift+↑↓ | 通常フォルダ一覧の凍結した本の行を同じ停止条件で前後に探す。行き先の事前scan・採用・再openは Fullscreen と共有。sequence / 表示待ち中は拒否し、累積・乗り換えをしない |
| `Favsearch { root, fullscreen: false }` | `favsearch_ctrl_nav` (お気に入り検索中) | `is_under(p, root)` が真なら `load_folder_nav_target + nav_stack.push + update_favsearch_address`、偽なら `favsearch_navigate_sibling(±1)` |
| `Favsearch { root, fullscreen: true }` | フルスクリーン中の Ctrl+S スコープナビ | 上記に加えて `close_fullscreen` → `open_fullscreen(先頭 image-like idx)` でフルスクリーンを維持 |
| `SmartFolder { state, fullscreen }` | スマートフォルダ root / scoped drill / root 直下の本のグリッド、リング、ゲームパッド、フルスクリーン | Folder `entry_root` 内だけを DFS。端または root 直下の本からは、最終 root items 表示順の Folder/PDF/ZIP/変換書庫 entry へ移る（単体画像・動画は除外）。worker に渡した単一の型付き root 列と可視列が異なれば旧結果は採用しない。新しい Folder/PDF/ZIP は offscreen `SmartFolderTransition` で準備し、可視採用時に `SmartFolderViewState` と fullscreen 継続を一度だけ更新する |

実装上の要点:

- `FolderNavPending { cancel, rx, forward, mode }` が進行中 DFS の状態を持ち、
  `poll_folder_nav` が `FolderNavResult { path, forward, mode }` を返す。
- Windows の `ViewerContextBundle` は `FolderNavPending`、通常画像 open 用の typed
  `FolderPaneOpenPending`、`pending_folder_nav_steps`、`pending_folder_nav_mode`、
  `ViewerNavigationScope` を一式で所有する。main と
  `DetachedPhysical` の active independent 静止画窓は bundle swap で完全に分離され、
  bundle は viewer context registry の slot だけに保管される。active detached の結果は
  window binding から特定した context を registry transaction で mount 中の
  `update_active_detached_viewer_context` だけが poll / apply する。pause / Drop は
  cancel token を立て、遅延結果を sibling context へ持ち越さない。
- 仮想一覧から通常画像を detached open するときは、親フォルダの `read_dir` / metadata scan を
  `FolderOpenScanPurpose::DetachedImage { image_path }` として worker へ出す。完了後に
  pre-scan 付き `load_folder_with_scan` で完全な物理一覧を materialize し、保持した path を
  新しい index へ解決するため、main の検索部分集合や並び順を再利用しない。pending は
  active detached context の生存条件でもあり、遅いディスクやネットワークフォルダで scan が
  複数フレームにまたがっても session / runtime とともに保持する。明示 target は Windows の
  path identity で厳密に解決し、一覧に存在しなければ先頭へ fallback せず request を正常終了する。
- `apply_folder_nav_result` がモードに応じて分岐。Fullscreen ブランチで
  `close_fullscreen` を呼ぶが、そこは既に `folder_nav_pending = None` なので
  再帰的な自己キャンセルは起きない。
- DFS の結果が変換アーカイブファイルの場合は `load_folder_nav_target` が
  `load_folder_or_convert_archive` に振り分ける。変換確認ダイアログや無視結果では pending を解除し、
  その時点ではフルスクリーン再オープンや検索 nav_stack 更新を行わない。
- 連鎖ステップでも同じモードを引き継ぐ。`pending_folder_nav_mode` を現在 mount 中の
  viewer context に保持し、
  `chain_folder_nav_if_pending` がそれを参照して次の `spawn_folder_nav` に渡す。
- Favsearch モードでは起点フォルダが `nav_stack.last()` なので、連鎖時には
  `current_folder` ではなくスタックトップを使う。
- SmartFolder モードでは worker に渡した state snapshot だけで範囲を判定する。連鎖時は
  `TopLevelGridView` の最新 scoped current / entry index から mode を作り直し、古い entry へ戻らない。
- SmartFolder の新規 child は DFS 完了後も旧表示・旧 worker/pending を保持したまま別 request
  で Folder scan / PDF・ZIP 列挙 / 変換 alias を準備する。同 mode の追加 Ctrl 入力は
  typed continuation に累積し、可視採用後だけ fullscreen を再開して次の DFS に進む。
  ZIP/PDF だけの中間フォルダを経る二段目も同じ continuation を移す。Esc、別 mode、
  stale / error は exact request の lock と holdover だけを終える。旧可視 PDF/ZIP の検証結果は
  この新要求の fullscreen sequence を消費しない。詳細は
  [§1.257 の実装記録](section257-smart-folder-navigation.md)。
- SmartFolder root の offscreen scan/count/prepare/Ready は元一覧を背面に残して中央
  `egui::Modal` と共通入力 gate を使う。中止は表示時の exact transition ID のみを
  退役させ、古い worker 完了を無効にする。子の `ChildPreflight` は非モーダルのままにする。

モード境界のキャンセル:

- ユーザーが ESC / 右クリックでフルスクリーンを抜ける → `close_fullscreen` が
  走行中の Fullscreen モード nav を検出してキャンセル + pending クリア。
- Favsearch を閉じる (`close_favsearch`) や favsearch_back → `load_folder` 経由で
  `start_loading_items` が folder_nav_pending を一律キャンセル。
- モード違いで `start_folder_nav` が呼ばれた場合 (理論的エッジケース) は、
  旧 DFS をキャンセルしてから新モードで仕切り直す。

### 3.1.6 動画タイルモード中の動画→動画切替

Windows native presenter 有効時、動画タイルモード中にホイールで隣の動画へ移動する場合は
通常の fullscreen reopen 経路ではなく fast path を使う。

処理順序:

1. 旧 `VideoPlayer` から `NativeVideoOutput` を取り外す。
2. 新 `VideoPlayer` を `native_output_config=None` で構築する。
3. 新 player の `SwitchSourcePayload` を既存 `NativeVideoOutput` に送る。
4. 新 player に native output を attach し、`fs_cache[target_idx]` に入れる。
5. `fullscreen_idx` と overlay / metadata 同期を新 idx へ更新する。
6. 最後に旧 video entry を remove する。

旧 entry の remove を最後にする理由は、旧 decoder を先に drop すると presenter thread が
まだ旧 `video_rx` を見ている間に sender が close し、SwitchSource 到着まで disconnected
状態を経由するため。source binding を先に差し替えてから旧 player を shutdown する。

`video_tile_swap_pending` は新動画の `player.info()` 到着を待つ UI 側 pending state。
pending 中は追加ホイール入力を捨て、queue も delta 累積もしない。これは Ctrl+↑↓ の
ロックと同じく、ユーザーが操作を止めたあとに溜まった移動が遅れて発火しないようにするため。
`info()` が来たら新しい `VideoTileState` を構築し、来なければ既存 reopen 経路へ fallback する。

### 3.2 フルスクリーン / AI のキャンセル

1 枚ごとに `Arc<AtomicBool>` を `fs_pending[idx]` / `ai_upscale_pending[idx]` に持たせる。
要求を取り下げるときは個別にこのフラグを立てる。
ワーカーは大きな処理の合間 (タイル推論の各タイル、フレームデコード直後、など) でフラグを確認する。

### 3.2.1 final AI パイプライン (upscale/denoise) の単一ワーカー + 優先度キュー

§1.1073 段3 (実装済み・検証待ち): `UpscaleSelectionOwner` の公開は、取得状態・枠・持ち込み登録表の
部分更新を合成する。起動後の worker が `models/user-upscale/registry.json` の読み込みと掃除を行い、
持ち込み部分を Preparing から Ready へ進める。同梱・取得モデルだけの要求は待たせない。
持ち込みを直接/枠から指す要求は Preparing 中に no-op や失敗を確定せず、鍵を作らず待つ。
UI は完了の通知と不変 snapshot だけを扱い、worker の終了待ち・join・同期ファイル照合をしない。
管理は一度に一件のモーダルで組み合わせを減らし、コピー・hash・protobuf 走査・CPU 検査推論・
登録表の保存を worker に置く。追加・名前の変更・削除は環境設定の下書きと分離して、その操作で確定する。

読めない/壊れた登録表は原本とファイルを保持し、持ち込みの変更を止め一回通知する。
削除済み/孤児の物理削除は登録表全体の検証を通った起動だけで行う。削除を確定した起動ではファイルを消さず、
旧 snapshot を持つ先読み・書き出し・Remote の処理を継続できる。新規受付では正常な no-op とする。
削除は既存の全 context AI 派生キャッシュの失効と世代判定に乗せ、旧要求の遅い完了は採らない。
追加・名前/メモの変更ではキャッシュを破棄しない。セッションの `UpscaleModelRef` 鍵は本体の通常拡大の
lease/LRU に入り、持ち込みを TRT IPC や外部検出器の FIFO へ混ぜない。
登録検査と推論に隔離やメモリ/実行時間の上限は無く、出力の一辺2048の検査は互換性だけの境界。
設計は [§6.5.1](upscale-model-registry-plan.md)、未実施の Rust/スナップショットと runner の引き継ぎは
[段3実装記録](user-upscale-model-stage3-implementation.md) を参照。

§1.1073 段2: `UpscaleSelectionOwner` は App/process 共通で、context bundle へ移さない。
登録表・5枠・利用可否をまとめた一つの `Arc<UpscaleSelectionSnapshot>` を公開する。
`SelectSlot` の表示と先読みは Preparing 中に enqueue/key 確定をせず、暫定合成を完成扱いにしない。
公開時の repaint で既存受付へ入り直す。同梱だけの要求はこの準備を待たない。
本・書き出し・実体化・Remote の worker は `Condvar` の cancel 可能な待ちで Ready を取り、
鍵と選択材料を同じ写しから作る。実体化は材料を Ready へ固定して fingerprint と runner を共有する。
表示も enqueue する写しから hash を作り直して要求鍵との一致を確かめる。
Remote の完了時は受付時の期待 digest と現在の写しの digest を照合する。
PDF は画素とは別に native / 元のポイントからの300dpi相当の選択寸法を持つ。
段2の本番は設定のメモリ値から直ちに Ready。Preparing と取消はテストで強制する。
コンパイル・自動テスト・snapshot比較は設計担当の runner で未実施。

§1.950: 具体モデルの決定後、`PreparedModel { kind, path, route }` をモデルごとに作る。
§1.1073 段1では登録表から倍率・バックエンド別タイル・入出力精度もこの値に固定する。
TRT workerは既存の固定モデルのIPCを維持し、同じ登録表からworker側の準備時に契約を確定して出力を検査する。
既存の計測用タイル指定は親の契約と入力形の両方に反映し、workerにも値で渡す。持ち込みはこのIPCへ送らない。
TRT の初回起動中は AI 要求のスレッドだけが owner の Condvar で待ち、50ms ごとに取り消しを確認する。
取り消しを接続・失敗より優先し、起動自体は止めない。待ちは既存の ModelLoad 段階に含め、
各要求の待機終了時に時間・結果・理由を通常ログと `ai/trt_route_wait` に一度記録する。
TRT 経路では本体の GPU セッションも倍率検出の推論も作らない。倍率は登録表から準備時に固定した値を使い、
T51 のときだけ要求が保持するパスから本体のセッションを遅れて読み込む。動画の lease はフレーム単位。
保持結果と Remote のキャッシュのヒットは、モデル準備へ入る前に返す境界を維持する。
Remote native AI cache の検索用 generation は待機前の read-only snapshot、保存用 generation は
各 `PreparedModel` の取得経路から `FinalAiExecutionOutput.routes` へ運ぶ不変の値を使う。
待機後の Worker 結果を Eligible / Starting の DirectML generation で保存せず、完了時にも lifecycle を読み直さない。
T51 後も取得元の Worker identity を保持するため、同 revision の再起動中や新 pool には古い結果が当たらない。
モデルファイルのパス・更新時刻等は検索前に確定した identity を保持し、保存時に差し替えるのは経路だけ。
表示・retained・PDF retained・materializer は元画像・補正等の論理キーを使い、経路の瞬間値をキーへ追加しない。
本体の DirectML はプロセスで一度 DXGI の性能優先候補を選び、LUID で元のアダプタ番号へ対応させる。
選択 GPU の登録・初期化失敗時は新しい builder で既定を一度だけ試し、それも失敗なら CPU へ移る。
CPU 専用セッションはこの選択を呼ばない。

§1.950 R4 / §1.952: `acquire_model` が通常拡大・白黒漫画モデルの要求 lease を返す。`PreparedModel` から名前付きの
ローカル変数へ移し、全タイル・合成・仕上げまで保持する。T51 の取得結果も要求側に保持する。
同じセッション用 mutex の中で LRU と lease 数を管理し、新しいセッションを作る前に未使用のものを外す。
`ModelKind → SessionGroup` の共通表で通常拡大 5 種は既定 3 個、白黒漫画は 2 個に分けて数える。
通常拡大の上限は環境設定 `ai_upscale_resident_limit` (1〜5、既定 3、読み込み時に範囲内へ収める)。
App は起動時と環境設定の受理時に `AiRuntimeInitOwner::set_upscale_resident_limit` で atomic だけを書き換える。
同じ `Arc<AtomicU32>` を初期化 owner の lifecycle、本体の `ModelSessions`、稼働中・今後開始する TRT pool が共有する。
初期化前・初期化中の変更も同じ値へ届き、UI は sessions ロックを取らず、そこで解放しない。次の取得・返却の解放境界で参照する。
各組の未使用を LRU 順に上限−1 個まで drop してから作成し、全候補が使用中なら一時的な超過を許し、lease の返却時に再び外す。
ノイズ除去・消しゴム・深度は上限の無い組 `Retained` に属し、上限では外さないが、lease と使用中の印は同じように持つ。

§1.1308: 使っていないモデルは自動で外す。`AiUseTracker` (`src/idle_release.rs` の `UseTracker` の別名) が App に 1 つあり、進行中の利用の数と
最後の利用が終わった時刻と、連続する作業の数を持つ。`ModelLease`・外部モデルの呼び出し・一時セッション・`TrtWorkerLease`・TensorRT の起動の作業が
`AiUse` を持つので、入口での呼び忘れは起きない。最後の利用から 5 分、または `hide_to_tray` の要求 (1 回だけの前倒し) で、
`ai-idle-release` thread が本体 → 外部 → TensorRT worker の順に外す。UI スレッドは要求を出すだけで、sessions のロックを取らない。
時計は「使ってよいか」の許可ではない。使用中のものは pins と pool の参照数が守り、各資源の mutex を取った後に
`still_idle` を見直して、判定の後に新しい利用があれば残りを外さない。ロックの順は資源 → tracker だけ。
動画の拡大・一括の書き出し・製本への追加・外部ツールの実体化・AI タグ付け・見開きのコピーや付箋など連続する作業は、作業の側が
`AiJobHold` を 1 つ持ち、項目の間で外れないようにする。この印は最後の利用の時刻を変えないので、AI を使わない作業は 5 分を延ばさない。動画の一時停止中と、画像結合の指示待ちの間は返す。新しい一括処理を足すときも同じ形にする。
TensorRT worker は `Eligible` へ戻してプロセスごと終わらせ、次の要求で起動する。`resume_pool_id` で結果の世代を引き継ぐため、
Remote の計算済みの結果は無効にならない。異常終了・設定の変更・パックの新規の導入と削除では引き継がない
(不足しているエンジンを足す更新は、worker も世代もそのまま)。worker を外したときだけ、環境設定の表示のために再描画を 1 回頼む。
Sana / Light V6 は今までどおり自分の worker が 60 秒で外し、トレイの要求だけを受ける。
詳細は [設計](ai-idle-release-1308-plan.md)。
被写体マスク (`SubjectMatte`) は `run_transient_session` で一回だけ使い、共有の `sessions` に入れない。
専用の `subject_matte_lock` を worker が取り、取得後・作成前の取消確認 → 作成 → 推論 → 破棄まで同じ区間に保つ。
viewer context ごとに重なる要求もこの境界で直列化し、取消待機者は作成せず終了する。始めた推論は完了後に破棄する。
通常の sessions ロックは取らず、拡大・白黒漫画・他のモデルの寿命には触れない。
`acquire_model` / 明示 TRT・既存モデル取得の各共有入口は SubjectMatte をエラーで拒否する。
`refresh_subject_matte_path` はパス・表示用キャッシュの更新だけを行い、モデルの unload や推論用ロック取得はしない。
取得済みのパスは要求の実終了まで使い、次の要求から更新したパスを使う。被写体と他モデルが同時に動く場合の総 GPU メモリ上限は保証しない。
lease を返さない読み込みの入口は無い (§1.1308 で `load_model` / `load_model_cpu` を削除)。TensorRT ビルダーも `acquire_model` で warmup の終了まで保持する。
TensorRT worker も同じ表と上限を使い、本体とは別に数える。親の source cache hit にかかわらず Infer ごとに
実在確認と再取得を行い、各 Infer の終了まで保持する。動画の本体側 lease は従来どおり 1 フレームの全タイル・仕上げまで。
TRT の `LoadModel` は上限も送り、worker はモデルの準備前に自身の atomic へ適用する。親の source cache は最後に送った上限も保持し、
上限が変わった後は source が同じでも次の要求で `LoadModel` を送る。通常のタイルごとの冗長な LoadModel は増やさない。
worker のコマンドは Mutex で直列化し、`WorkerRequest { seq, command }` の連番と応答の `seq` を照合する。
起動の連番は 0、通常の要求は 1 から増やす。stdout はバイト列の行で読み、`@miv-trt-resp ` の枠付き行だけを
応答へ渡し、枠のない行 (空行・非 UTF-8 を含む) は長さを制限してログへ流す。
書込・flush・受信・時間切れ・解析・連番・応答形式の失敗は型付きの exchange 境界から同じ破棄入口を通す。
Infer の成功は checked 演算による容量と実入力寸法に合わせた `TileTensorContract` の形・要素数を検証してから共有メモリを読む。
`DeviceLost` も worker を破棄する。一致した `CommandRejected` は保持する。
退役 pool の共有メモリは新しい pool と別名なので、古い worker の遅延書込は次の要求へ届かない。
既存のタイル単位の DirectML 切り替え・再作成の上限と通知は維持する。

`AiRuntime` の device 喪失は共通述語で判定し、観測したセッション置き場のロック内で `device_epoch` を進める。
本体・外部モデルの各入口は自身のロック内で世代を同期し、pin と LRU を含む古いセッションを解放する。
観測元のロックを離した後にも両置き場を順に同期する。lease は使用時に世代を照合し、古い lease の返却は新しい pin を減らさない。
Sana は単一 worker が推論失敗直後に自身のセッションを解放する。所有者間の解放や再試行は追加しない。
詳細と回復の限界は [応答ずれ・device 喪失設計](ai-worker-desync-and-device-loss-1125-1126-plan.md) を参照。
外した際のログは `[AI] session evicted <kind> group=<group> (kept: ...)` に統一する。
CPU の倍率検証は直接作った CPU セッションを使うテスト専用入口に限る。
lease はセッションの callback の中で drop せず、drop 時のロックが poison でも中身を回収して返す。
保持結果と Remote のキャッシュのヒットでは取得を追加しない。
自動タグ worker は受信ループが実際に終わった後、`Finished` を送る前に `release_external_session(path)` で
タグ付けモデルの canonical path の行だけを外す。完了・チャネル切断・中止・処理失敗・イベント送信失敗を同じ出口へ通す。
項目間の `recv` 待ちでは外さず、取り消し中の同期推論も戻ってから外す。顔検出など他の外部モデルの行と FIFO 順序は保持する。
外部モデル全体の FIFO 上限 2 は変更しない。追加実装と未実施の検証は [§1.952](ai-session-limit-952-plan.md#10-実装の記録) を参照。
ORT の両初期化経路は共通の警告 logger を登録し、環境作成後のレベルを Warning にする。
callback は文字列を組み立てる前にレベルを除外し、既存の非同期ログへ送るだけで ORT 呼び直し・flush をしない。
ワーカーでは `trt-worker.log` に残し、本体へ転送しない。今回追加分のコンパイル・テスト・ログ量と実機メモリの実測は未実施。

タイル処理内では request ごとの blender がタイル順に合成する。§1.926 段 1 では TensorRT の生の出力を
request 内の最大 4 本の受け取りバッファで渡し、変換と blend を blender 側で行う。DirectML は借用した
ORT 出力から推論スレッドで変換する従来の形を維持する。送信は `sync_channel(2)`、返却は容量 4 の
待たない送信で、blender の失敗時には返却側も閉じて producer の空き待ちを解除する。
fallback では raw pool を退役し、DirectML のキューと不要な raw の保持を重ねない。
blender は blend の直前に診断だけの出力検査を行う (推論スレッドの時間には加えない)。崩れの疑いがあった要求だけ、
タイルの処理の後にセッションのロックの外で `GetDeviceRemovedReason` を 1 回照会してログへ残す。挙動は変えない。
詳細は [出力の崩れの計装](ai-output-suspect-1128-plan.md)。
blend / finalize の行の帯はプロセス共通の遅延作成する AI 用 Rayon pool で処理する。本数は
`max(1, min(4, 論理コア数 / 2))`、タイル間の加算順は直列のまま。UI・サムネイルの pool は使わない。
作成できないまれな失敗は一度だけログと既存の AI 通知 poll から Warning feedback を出し、直列で続ける。
詳細な所有・RAM 上限・計測区間は [実装記録](upscale-speed-926-plan.md#stage1-implementation) を参照。

現行の final AI 経路 (`maybe_start_final_ai` / `final_ai_pending` / `final_ai_cache`) は、
**ジョブごとに `std::thread::spawn` していた旧設計を `AiJobQueue` (単一ワーカー + 優先度
キュー) に置き換えてある**。背景は「フルスクリーンを高速にめくりながら 4x アップスケールを
連発すると UI が 15 秒級にフリーズ (`UI THREAD HANG`)」という実害 (2026-06 のクラッシュ
ログ)。原因は 2 つで、本キュー化で両方を断つ:

1. **UI スレッドが推論ロックを待っていた**: `AiRuntime` は `sessions: Mutex<HashMap<…,
   Session>>` を `session.run()` 実行中ずっと握る (= 全推論が単一 Mutex で直列化される)。
   旧 `maybe_start_final_ai` は **UI スレッド上で** `is_loaded` / `load_model` を呼んで
   いたため、推論 backlog がロックを握りっぱなしのとき UI スレッドが飢餓状態になっていた。
   → **モデルロード (`acquire_model`) と推論はすべて `final-ai-worker` 上で実行**し、UI
   スレッドはモデル「種別」決定 (`model_path` 存在チェックのみ、sessions 非接触) と
   enqueue だけを行う。`run_final_ai_job` / `ensure_model_loaded` が worker 側の実体。
2. **ジョブ滞留に上限が無かった**: 通過したページの display ジョブは止めず (キャッシュを
   埋める意図)、`maybe_start_final_ai` のゲートは「同じ idx の二重起動」しか防がないため、
   高速ページ送りで spawn 済みスレッドが無制限に積み上がっていた。→ 単一ワーカー +
   キューにすることで「実行は常に 1 件、残りはキューで待つ」になり、cancel 済みジョブは
   pop 時に推論せず `Cancelled` を返す。`evict_final_pipeline_cache` が keep_set 外の
   pending に cancel フラグを立てれば、GPU 推論が始まる前に捨てられる。

先読み窓の基礎は `ai_prefetch_plan` を final AI (拡大 / ノイズ除去)、着色と状態行で共有する。
着色の producer と状態行は `colorize_prefetch_plan` を使い、連結読みだけ既存の source keep-set (`fs_vertical_cache_keep_set`) に候補を絞る (§1.1226 (2))。
これにより実際に開始しない 3 ページ先の丸を残さない。連結読みの保持範囲や VRAM admission、ページ表示の前後枚数、拡大・ノイズ除去の窓は変えない。
段 H では演出 OFF の見開きもリリース済みの演出 ON と同じ単位計算にそろえた。通常の中央見開きでは既定の前 3 / 後 2 が
相方込み 5 候補から 7 候補になるが、以下の同時 1 ジョブの gate は変えない。演出 OFF の単ページは従来のページ計算のまま。
live の元画像・final AI・final composite は同じ AI 窓を加えた source keep-set で退去し、retained の件数 / MiB の上限とは別に扱う。
この変更は live cache に新しい byte 上限を設けるものではない。仕様根拠は [AI 着色計画 §15.6](ai-colorize-1020-plan.md)。

優先度とキャンセル規約:

- **優先度**: `fullscreen_idx == idx` の display ジョブは `display` lane に **push_front
  (LIFO)** で積む (= 最後に表示したページを最優先)。先読みは `prefetch` lane に
  **push_back (FIFO)**。worker は `display → prefetch` の順で pop。
- **キャンセル**: `final_ai_pending[key].cancel: Arc<AtomicBool>` を共有。
  `cancel_final_ai_for_idx` / `evict_final_pipeline_cache` / `clear_*` が立てる。
  `FinalAiPending` の Drop も cancel を立てる。worker は pop 直後とタイル境界
  (`upscale` / `denoise` 内) で確認する。
- **PDF retained orphan**: PDF ページの display ジョブは、`close_fullscreen()` や
  keep-set eviction で live 表示対象から外れても、保持 LRU が有効なら最大 1 件だけ
  `retained_final_ai_orphans` に `FinalAiKey + job_id` で移して cancel せず完走させる。
  これは「完了前キャンセルで retained LRU に入らない」問題を避けるための例外で、live
  `final_ai_cache` には戻さず job の stable item key で保持する（PDF は `retained_pdf_page_cache`）。
  job は開始時の `RetainedSourceStamp` を entry に渡す。キーには含めず、参照時に両方が既知で
  異なる場合だけ無視する。片方が不明なら従来どおり使う。現在の既知 stamp の entry は、
  同じページの異なる既知 stamp の遅い job で置き換えない。追加 I/O は行わず、一覧情報から
  ZIP は外側 ZIP の更新時刻、画像・PDF は更新時刻と大きさを使う。None・固定 (0, 0) と
  ブックマーク一覧の作成日時は不明。検索 ZIP 絞り込みとブックマーク一覧だけで閲覧すると、
  従来どおり古い絵が出る場合がある。更新時刻は秒単位で、一覧を読み直すまでは古い値を使う。
  外部変更や AI 設定変更で retained epoch が進んだ古い結果は store 時に捨てる。
- **結果回収**: 全ジョブ共有の単一 mpsc (`final_ai_rx`)。`poll_final_ai` が毎フレーム
  drain し、**pending に残っている key** または **retained orphan として追跡中の key** の
  結果だけを、どちらも `job_id` 一致を確認してから適用する。通常の取り消し済み key の結果は
  捨てる (= 旧 per-thread 設計で rx drop により失われていたのと同じ挙動。stale な
  `final_ai_cache` 挿入を防ぐ)。
- **同時起動ポリシー**: 先読みは `prefetch_final_ai` が `has_uncancelled_final_ai_pending`
  で gate するため、未キャンセル pending がある間は新しい先読みを enqueue しない
  (= キューに先読みが溜まりすぎない)。さらに先読みはフレーム内の描画より前に走るため、
  ページ単位表示で draw が素材生成を所有する場合だけ、表示されるページの
  `DisplayedFinalAiState::Waiting` があれば隣接ページの AI 入力要求・起動を待つ。
  所有条件は `paged_viewer_materialization_allowed`（overview session なし・表示許可あり・
  連結読みではない）で draw の target load / material resolve と共有する。
  prefetch は `paged_draw_materialization_demand` で既存の book permission と同じ
  `permitted_projection` を読み、許可後の表示ページだけを判定する。overview 中や表示不許可では
  draw が Waiting を進めないため、新しい gate を適用せず従来どおり先読みする。
  素材生成を所有する draw は source の `NeedsLoad` を要求し、`LoadPending` / `UploadPending` は
  既存 loader / upload の回収、素材到着後の AI 待ちは final ensure で進む。
  `LoadFailed` は `final_ai_job_state` が `Failed` と
  判定するため、壊れたページを表示し続けても隣接先読みを永久に止めない。
  `original_preview_active_for_frame` の描画と同じ観測値を `fs_display_stage` に渡し、
  `displayed_final_ai_state` で判定する。元画像・アニメーション・編集中など AI を起動しない
  表示段はこの待機を作らない。display ジョブはこの gate の対象外で即 enqueue。
  連結読みは draw が keep-set の一部だけを処理し、残りは先読みが供給するため、この新しい
  gate を適用しない。従来の動作を維持し、連結読みで U を押した際の起動順は今回の対象外。
- **保持結果の復元**: 通常画像・PDF とも、同じ key が live `final_ai_cache` にあれば
  retained lookup を繰り返さない。復元済み entry を維持し、再描画だけで保持 LRU の clock・
  hit ログ・retained hit に伴うキャンセルを反復させない。
  PDF 専用の `restore_retained_pdf_final_ai_composite` も live AI entry を再利用し、
  カラー化 / Creative LUT の同じ effect が pending の間はその既存 worker を維持する。

> 注: fullscreen session をまたぐ final AI pixels は `retained_final_ai_cache` で
> 枚数 + MiB の LRU 管理を行う。これは CPU 側の推論結果保持で、表示中の
> `final_ai_cache` / `final_composite_cache` や GPU テクスチャの keep-set eviction とは別層。
> PDF retained orphan はこの retained layer へ store するためだけの例外であり、表示中
> キャッシュ / GPU 常駐分を延命するものではない。残る課題は、表示中キャッシュ / GPU 常駐分の
> バイト予算と、高速ページ送り中の AI 起動デバウンスである。

### 深度推論 worker (3D 写真・段 A)

`depth_estimation.rs` の process 共通 `DepthWorker::shared()` が常駐 thread `depth-estimation` を
1 本だけ所有する。待機要求は `Mutex + Condvar` の slot 1 件 (最新が勝つ)。推論・画像処理・送信中は
queue mutex を保持しない。新要求は同 context の active 要求と旧 queued 要求を取り消し、
別 context の active 要求は変更しない。旧 queued の画像・receiver の送信側・lease は差替時に解放する。

`DepthPending` は `context + request_id + TextureId`、`Arc<AtomicBool>` と専用 receiver を持つ。
Drop で取消、結果の採用でも現在 context / key / request_id / cancel を照合するため、
同じ TextureId で再要求しても古い結果が届かない。共有結果 channel・待機件数 counter・retry sleep は使わない。
runtime は既存 `AiRuntimeInitOwner::wait_terminal_while` で取消を見ながら待つ。
App から受け取る `local_ai_activity_lease()` は queued / active の実寿命を覆い、取消後も ORT 実行中は保持する。
モデル I/O と session load、ImageNet 正規化、推論、`depth_preprocess` は worker 上だけで行う。
完了を専用 receiver へ送った後、要求元 viewport に `request_repaint_of` を出す。
perf の `depth/inference` / `depth/preprocess` は input_seq と request_id / context / ms を記録する。
失敗はログと要求の Err、次要求への自動 retry はしない。段 A では viewer 状態への組込はまだ行わない。

アドオン管理は `addon.rs` の `AddonKind` で VLM と深度の転送・分割結合・sha256・配置・取消・再開を共有する。
`DepthSetup` は App 所有の cached status と非blocking poll だけを UI に公開し、scan / HTTP / 削除は背景 thread。
深度 session の cold load 時だけ pack 全体を検証し、ロード済み session の要求では再度 hash しない。

### 3.2.2 edit materialization の ownership / generation / cancel / upload

通常の local-adjust / conceal materialization pending は `ViewerContextBundle` の
`local_adjust_pending: HashMap<idx, LocalAdjustRenderPending>` が所有する。active detached /
parked context を mount し直すと pending も cache と一緒に移り、別 context の read-only close が
sibling の要求を cancel または drain してはならない。context が破棄されれば pending の Drop で
cancel token が立つ。layer bypass / prefix preview の別 lane はこの context-owned map とは別物である。

結果採用は 2 段階で行う。まず receiver から来た request 全体が、同じ idx の現在 pending request
(request identity。`input_seq` を含む) と一致することを確認する。次に
`items_generation` が現在値と一致し、local は現在の `LocalAdjustResultKey`、conceal は現在の
`EditResultKey` と一致するときだけ cache へ insert / texture upload する。cancel が間に合わず
worker が完走しても、この検証で旧 folder、旧 input、旧 erase / local / conceal generation の
結果は公開されない。

cancel 境界は次の 3 箇所をそろえる:

1. **同じ idx の新要求**: slot を置き換える前に旧 pending の token を立てる。
2. **無効化 / context 終了**: input・mask・local・conceal generation の更新、folder / fullscreen
   lifecycle、context pause / drop で owner が該当 pending を cancel する。
3. **worker 内**: DB read / decode の境界、local layer / mask resize、conceal raster / compose など
   長い処理の途中でも token を確認して早期終了する。

worker は CPU pixels までを作り、`ctx.load_texture` は UI スレッドに残す。ただし
`last_edit_materialize_upload_frame` を App 全体の frame budget とし、local / conceal、layer bypass /
prefix preview、`edit_result` texture 化を合わせて **1 フレーム 1 枚**だけ upload する。ready result が
複数あれば表示中ページを優先し、残りは pending の `ready` に保持して repaint を要求する。
materialization 待ちの edit / final assembly は `None` を返し、未完成の上位レイヤーを作らない。

### 3.2.3 AI 説明文ジョブの受付と終了

V1-4b は本の表紙へ対象を広げる（実装・検証中、検収・実機確認は未完了）。
待ち行列は `CaptionTarget::{Image(path), Book { path, kind }}` とし、選択した物理本・
フォルダを追加できる。無選択・空白部分の直下対象は画像とファイルの本で、サブフォルダを含めない。
`ZipDir`・仮想ページ・動画・音声は対象外。受付と終了は下記の `Running` / `Stopping` を保つ。

本の worker は `BookCoverEnv` の設定・固定表紙 DB・変換 cache DB・パスワード材料で
`resolve_book_cover` を実行する。`ok` 行の `cover_ref`・入力署名・モデル・プロンプト版が
すべて一致するときだけ作成を飛ばす。本の物理パス、署名元のパスと署名、`cover_ref` を保存へ渡し、
保存時にも署名を再確認する。未変換とパスワード不足は別件数、動画の表紙は対象外、固定先欠落は
読み込み失敗として数え、これらの行は保存しない。未変換には一度開いて変換する案内を出す。
変換・パスワードのモーダルをジョブへ割り込ませず、既存の1件ずつの処理と中止を維持する。

待ち行列と終了判断は `App::caption_job` の同じ owner で直列に行う。`Running` 中の追加は待ち行列の
末尾へ足し、既に待っているパスの重複を除く。worker は次の命令を待ち、キューが空かどうかを判断しない。
App は worker へ送ったが結果を受け取っていない件を最大 32 件の窓 (`in_flight`) に持ち、結果を 1 件受け取るたびに補う
(§1.979、[設計](auto-tag-wait-979-plan.md))。重複除去は未送信の待ち行列とだけ照らす。
最後の結果で待ち行列も窓も空なら、同じフレームで `Stopping` にして受付を閉じ、`Finish` を送る。
中止操作では現在の推論が終わる前に `Stopping` へ移り、cancel の `AtomicBool` を立て、未送信分を捨て、`Finish` を送る
(窓に残った命令の後ろに並び、worker はそれらを `Cancelled` で返してから抜ける)。`Finish` は `Running` → `Stopping` のとき 1 回だけ。
処理中の結果は保存しない。中止の後に届いた結果も採用し、`Finished` の時点で届かなかった窓の残りだけを数えない。
`Stopping` 中は対象を追加せず、完了後に選び直してもらう。次ジョブ用の pending queue は持たない。
worker の完了通知を poll で採用するまで App の owner とモデル削除の排他を維持する。

画像の読み込み・回転DBの参照・推論・保存は job worker 内で行い、保存は `BEGIN IMMEDIATE` 後に
入力署名を再確認する。モデルの出力を保存する前に、前後の空白を除いた完全一致の検索語だけを重複除去する。
表示キャッシュの無効化はworkerの保存hookから行わず、App側の1件完了採用点から行う（§3.2.4）。
説明文DBへの保存が commit された終端では、索引用の共有世代番号も進める（§3.2.5）。
フォルダ移動・detachedのclose・Remote利用では止めない。App終了だけは共有kill handleで子を即時停止し、
UI threadでworkerをjoinしない。詳細と状態簡素化の判断は [計画 §21.7.3](local-vlm-caption-plan.md#2173-v1-3c-作成ジョブ)。

### 3.2.4 AI 説明文の共有表示キャッシュ

V1-4b の本対応は実装・検証中で、検収・実機確認は未完了。

`CaptionDisplayCache` は `ViewerContextBundle` に入れずApp共有とし、共通情報パネルから読む。
既存のcontext別メタデータcache・pending・読み込みworkerを変更せず、休眠中の窓も同じ値を参照する。
キーごとにPending（初回／以前の表示値を持つ再読み込み）／Loaded（行なしを含む）を持ち、全消去の `epoch` とキー別 `gen` を要求に付ける。
初回要求で単一workerを起動し、以後はchannelで待つ。DB未作成なら作らず行なしを返す。
1件ごとにread-only SELECTを行い、画像は現在のファイル署名、本は `BookCoverEnv` を使う
`resolve_book_cover` の `cover_ref` と署名で照合する。§1.717では現在の回転もworkerで読み、生成時の回転と共通照合する。読み取りtransactionを持ち越さない。
結果は `request_repaint` とchannelでrootへ渡し、`App::ui` の非blocking pollで世代照合して採用する。
DB失敗はログと行なしに留め、終了時はchannelを閉じてUIでjoinしない。

パネルで物理画像または本の表示を始めるたびに読み直し、完了までは既存の値を保つ。
本のキーは「この本」の★と共通の `physical_container_rating_key`（変換済み書庫は元パス）を使い、
共通パネルの「この本の AI 説明」に出す。表紙の解決は表示開始時に1回だけ worker で行う。
表示の再入場はeguiのviewport＋panel IDごとの一時履歴のframe／keyで判定し、bundleには持たせない。
同じキーの連続描画では再送せず、毎フレームのSELECT／statを避ける。表示再入場では読み込み中でも
genを進めて再送し、旧結果を捨てる。再読込中の以前の値と回転変更の記録はPendingの要求寿命に属する。
ZIP内画像・PDFページ個別の説明文、動画・音声では送らない。512件を超えたcacheは全消去する。
作成ジョブの `item_done` は結果によらずそのキーを失効させる。それ以外の書き手は、
`ImportChangedSections.ai_captions`／`thumbnail_pins`（動画の固定を含む）、
`StoreMutationEffects.caption_display_stale`、本への追記の直接削除summaryを
Appの完了点で採用して全消去する。`caption_display_stale` は説明文・フォルダ固定表紙・
動画固定表紙のいずれかの DB 行の実変更を表す。`set_folder_thumb_pin`／`remove_folder_thumb_pin`
そのものと動画固定表紙の変更・解除でも全消去し、呼出元で読み直しの印が消される経路も拾う。
一覧再読み込みも全消去する。
回転変更は、そのページキーを画像／表紙の入力に使う項目だけを失効させる。未解決のPendingには変更キーを記録し、
結果が返す入力キーに当たる場合だけ棄却する。全体世代を進めず、無関係な値・要求を保持する。
詳細は [§1.717](local-vlm-caption-plan.md#caption-rotation-1717) を参照。
消去より前の結果は `epoch`／`gen` の不一致で捨て、次のパネル描画で必要なキーだけ再要求する。
detachedの述語・viewport・context別cacheを変更せず、Remoteのパネル・IPCへは接続しない。
境界と簡素化の判断は [画像の設計 §21.11.2](local-vlm-caption-plan.md#21112-v1-4a-画像の説明文の表示) と
[本の設計 §21.13](local-vlm-caption-plan.md#2113-v1-4b-の設計-2026-11-03) を参照。

### 3.2.5 派生テキスト（説明文・文字起こし）の索引への反映

反映待ちの正本は各DBの `indexed = 0` と削除印（`caption_removed` / `transcript_removed`）。
`STORES` の `derived_text` が対象の一覧、`display_cache` が表示失効の宣言を持つ。
変更の集計・metadata transfer・復元・削除・改名は同じdescriptorから索引通知と表示の印を作る。
`derived_text` モジュールが両DBの読取とpending/ack SQLを共用し、ingestとCtrl+Fも同じ本文変換を使う。
`IndexerManager` が1つの `Arc<AtomicU64>`（`derived_text_epoch`）を所有し、再構成workerから
全 metadata supervisor へ同じ参照を渡す。送り手は内容のcommit後、Appの既存完了採用点から
世代を進めるだけで、UIスレッドのDB参照・管理役一覧への配布・容量付き通知channelを追加しない。
固定表紙だけの変更は世代を進めない。文字起こしの保存は中止後に届くcommit済み終端も同じ通知へ渡す。
managerが未準備の間の変更もDBの反映待ちに残る。
AppがReadyを採用するときにも世代を一度進め、background側の初回反映完了からUI採用までの
間にcommit終端を採用した場合を拾う。新たな待機状態や未処理フラグは持たない。

各supervisorは自分の `seen` だけを保持し、既存の最大1秒の起床で、読み始める前に取った世代と
比較する。反映後にその値を `seen` にするため、途中のcommitによる世代更新を消費しない。
metadata有効の管理役だけが、既存 `OwnedRange` のSQL区間内を最大500件ずつ読み、既存の
候補作成と `IngestSession::apply` によって再取込または削除する。取消・ActivityGate・I/O優先度・
バッチ・Tantivy First順序は既存経路を使う。反映済みの更新は索引commit/reloadとmetadata更新の
完了後、読んだ `(item_key, rev, removed)` に一致するものだけに行う。

初回走査の後（省略した場合も）と、手動・overflow・watch回復の全件走査の後にも反映する。
ingestのreadonly接続がDB未作成・初期化未完了で開けなかった場合は、次の走査・反映の開始時に開き直す。
反映待ちの読取は公開済みreaderを確保できた回だけに限る。未公開・open失敗の回はpendingを読まず、
ACKせず終了し、書き手のcommit後の世代更新を既存の次の起床で拾う。
初回構成の確定後、全お気に入りrootの外にある削除の印だけを一度整理する。metadata無効の
お気に入り内や共通除外内の印はこの整理で消さない。反映済み更新の失敗はログを残し、
次回起動・全件走査で拾い直す。説明文を読めない場合は文書作成を継続するが、applyの読取失敗件数が
あればACKしない。通常watch/scanが反映済みの説明文を空欄へ置き換えた場合も修復できるよう、
DB読取失敗は既存writer reporterのログ・通知・次起動再構築予約へ渡す。正常なDB未作成は区別し、
予約しない。既存の索引書込失敗も同じreporterの通知・再構築予約を維持する。

説明文がある書庫・フォルダの本も同じ候補作成・ingest/delete経路へ通す。
全件走査では `OwnedRange` 内の `ok` 行をまとめて取得し、workerでパスの実在と種類を判定する。
走査・反映・watcherは同じ本の候補判定を使い、説明文の削除後は文書とmetadata行を消す。
フォルダ名が `.json` / `.txt` で終わる場合も、watcherのサイドカー処理だけで終了させない。
結果にはSTOREDの種類を渡し、UIでフォルダ判定のstatを追加しない。新しいworker・通知queue・
説明文由来の本を識別する保持フラグは持たない。

Ctrl+Fは索引を使わず、検索workerがreadonly接続を1回開き、表示中の画像と本の `ok` 行を
読み込んでから既存の2 passで照合する。実装範囲と送り手の監査は
[説明文計画 §21.16](local-vlm-caption-plan.md#2116-v2a-実装記録)を参照。

### 3.3 フルスクリーン読み込みの優先度制御

`start_fs_load` はページごとに使い捨て worker を作るが、書庫読み出し・静止画デコード・
アニメーション展開・PDF レンダの開始前に、App-global な
`Arc<FsPageLoadScheduler>` から permit を取る。スケジューラは `Mutex + Condvar` と
RAII permit で、プロセス全体を総枠 6、Normal は最大 4 に制限する。残り 2 枠は
High (現在ページと表示中の見開き相方) 用で、表示判定は `App::page_is_displayed` に
集約する。

§1.674（2026-11-01）の連結表示は、許可済み layout consumer が厳密可視 source の
High / Normal を共通 load owner へ明示する。初回 PDF target も同 consumer が先に登録し、
現在ページ以外の可視 unit を待機中の取消から保護する。prepare/keep の通常先読み、
animation 全フレーム昇格の現在 unit 寿命、非表示 AI / 出力用要求の既存優先度は維持する。
結果・ticket・取消・upload backlog は既存 viewer context に所有させ、新しい要求 queue は作らない。
連結 PDF の解像度更新は実 paint geometry 由来の需要を既存 source/target/lane の pending / failure
owner へ調停し、完成 backlog 中は採用を待つ。画面外への取消後に同じ倍率へ戻っても、発行済み target
の記憶だけで再入場を止めない。新しい retry state / timer / repaint は追加しない。

要求自体は viewer context ごとの `fs_pending` が `FsPageLoadTicket` を所有する。
アニメーション (§1.1082) はfs_pendingの終端 `AnimatedStream` を受けたときだけ ticket を disarm せず、
同contextの upload backlog の頭へ、採用後は `FsCacheEntry::Animated.stream` へ移す。
stream は受信口・開始可否・総コマ数・進行表示の起点を一緒に所有し、End で ticket を disarm して消える。
背景serviceのTopLevel pollだけが1ストリームにつき1通を受け取り、Frameなら1枚登録する。
両pollで同じ冪等な寿命判定を行い、表示外の未完をFirstFrameOnlyへ戻す。取消・失敗の別の所有表は作らない。
退避時はそのcontextの頭とstreamを停止し、FullscreenDecodeのpending判定にも両方を含める。
ページめくり開始時は移動先の表示unitに属するstreamと頭を保持し、追記には既存backlogと同じadmissionを使う。
詳細は [アニメーション計画 §4](anim-webp-progressive-plan.md#4-受け渡しの形-段-1段-2-共通)。
段2のWebP/APNGは総数が分かれば2コマ目でStartを1回と2コマ目のFrameを受信口に積んでから頭を送り、残りのFrame、Endの順に送る (案S)。
開始の速度予測は使わず、受信側は各passで1通の規則を保つ。頭をTopLevelで採用した場合は先頭のStartで再生可能になり、
FullscreenViewportで採用した場合は次のTopLevelでStartを受ける。追いつかなければ末尾で待ち、コマを飛ばさない。
総数のあるstreamの進行表示は再生・一時停止によらずEndまで同じexpansion_started_atを使い、最初の150msの表示ゲートを引き継ぐ。
起点が表示外で捨てられていた既知総数のstreamはUIでの頭採用時刻head_created_atを使う。
表示集合の全ページのpending・backlog・streamの表示候補は起点のもっとも古いものを選び、同じなら現在ページ、idxの順にする。
GIFなど総数不明のstreamは開始後の末尾待ちが150msを超えたPlaying中だけ表示する従来の規則を保つ。
permitは頭の送信では返さず、同じ同期decode呼出の終端までworkerが保持する。
受信口の破棄でsendが失敗すればそこで終了する。頭を送った後のdecode失敗はFailedで閉じ、静止画への再decodeはしない。
総数不明のGIF/APNGは全コマを収集しStart先頭の送り方を維持する。通常canonical読取・Remoteは収集のまま。
頭の採用でcurrent_loadingが解除され隣の先読みが始まる既存述語は変更しない。
context の破棄、世代切り替え、書庫移動、close は既存の discard hook を通じて ticket を
cancel する。待機中なら permit を取らずに消え、実行中なら `Cancelling` のまま実終了まで
permit を保持する。cancel だけで枠を返さないため、取消済み worker を新規 worker が追い越して
実行数を膨らませない。

待機集合は `fs_pending` の ticket を映すだけで、別の要求所有キューを作らない。
通常の先読みは context の有限な prefetch window、直接シークは後述の latest-only、
順送りは既存の typed navigation sequence の受理境界で増加を止める。同じ idx の重複は
`fs_pending` の map key で合流する。

PDF 再レンダは同じ idx でも解像度が変わるため、`FsPendingValue::pdf_rerender` に
source key・target_px・PDF pool priority を載せる。`request_pdf_rerender_at_target` が
同じ source/target の生きた要求へ合流し、Critical が Normal 需要も満たす。
Normal → Critical は一度だけ置き換える。異なる source/target と取消済み ticket は置き換える。
identity の寿命は receiver / ticket と同じで、viewer bundle の交換にも一緒に付いていく。
snapshot の既存 cancel / 再ロードでも古い identity は残らない。第二の index や時間窓は作らない。

Normal の先読みが表示対象になった場合は同じ ticket を High に昇格し、待機順だけを変える。
順送りは `Sequential` として受理済み target を supersede せず、シークバー / Home / End 等の
直接移動は `LatestSeek` として同じ viewer の古い待機要求だけを開始前に落とす。実行中 worker
への割り込みや固定待ち時間は足さない。

cancel checkpoint は permit 取得直後、書庫読み出し完了後かつ decode 前、
GIF / APNG / Animated WebP の各 frame 境界にある。PDFium と Susie IPC は開始後に
中断可能であるように見せず、応答まで permit 内で待つ。待機数、実行数、取消中数、
cancel から実終了までの時間は `fs.scheduler_*` perf event で観測できる。

`update_prefetch_window` は今も「現在ページがロード中なら他の pending をキャンセルし、
先読みの新規開始も見送る」を続ける。**上限制御と役割が重なるが、S2 (書庫目次の再利用) が
入るまでは残す。** 2026-09-04 に「High 予約枠があれば不要」として撤去したところ実機計測で
悪化した (取消中が占める枠 5/6 → 6/6、`running` の中央値 0、ページ完成 p50 148ms → 396ms)。
書庫読み出しに中断の境目が無いため、**permit を取った先読みは 700ms 前後の中断不能な読み出しに
commit する**。巻き込みキャンセルはその commit の前に止めていた。中断不能区間を短くするのが先。
経緯は [archive-page-load-scheduler-plan.md](archive-page-load-scheduler-plan.md) §8.1。


ページ送りの unresolved rendition sequence 中も、worker の完成結果は同じ viewer context /
`items_generation` の `fs_upload_backlog` に集約する。UI 側の admission は paint source に
従う。ready rendition を描く `Deferred` では target を含む full-resolution work を保留する。
rendition が無く materialized source を描く `NavigationTargetMaterializationOnly` では、
現在の typed navigation target page set に属する producer、final-effect 回収、完成済み upload を
許可し、target 外の先読みだけを保留する。見開きの片側がすでに ready、もう片側が未ロード、
thumbnail も未準備という順序でも、target materialization が sequence 自身の抑止で止まらないための
所有境界である。mount / park / activate では `fullscreen_idx`、navigation sequence、
`fs_pending`、`fs_upload_backlog`、`items_generation` を同じ `ViewerContextBundle` として
交換し、sibling context の result を target 例外として消化しない。

AI アップスケール (`maybe_start_ai_upscale`) も同様: 同時実行は 1 枚のみで、現在画像が
来たら古い先読みをキャンセル。**ただしこれは旧 `ai_upscale_*` 経路 (`#[allow(dead_code)]`)
の記述。現行の final AI 経路は §3.2.1 の `AiJobQueue` (単一ワーカー + 優先度キュー) を使う。**

消しゴム MI-GAN (`ui_erase.rs`) は `erase_inpaint_pending[(idx, kind)]` で管理する。
`kind` は `Preview` / `Commit` の 2 種で、preview 押下が同じ idx の commit ジョブを
キャンセルしないように分離している。commit は投入時の `input_generation` と
`erase_mask_generation` を保持し、完了時は `fs_cache` ではなく
`erase_result_cache[EraseResultKey]` に書き戻す。入力やマスクが変わったときは該当
commit pending を cancel し、古い結果が表示レイヤへ昇格しないようにする。
worker は結果チャネルとは別の進捗チャネルで、モデル準備 / パス・タイル番号 / 合成 /
diffusion fallback を UI へ通知する。UI は pending が存在する間だけ持続ステータスを描き、
保存済みマスクの自動再生成を含めて、短時間トーストが消えた後も処理中であることを示す。

### 3.3.1 RAW fullscreen の要求所有権 (S3)

`RawPageStore` は viewer context ごとに preview / development の独立した型付き状態、items 世代、物理 source 指紋、要求 ID、結果 channel と需要集合を持つ。RAW の寸法・preview・development 結果はすべて `apply_result` で検証し、RAW の `fs_cache` はここだけが書く。物理 source がまだ worker で確定していない要求は `Resolving` として分離し、UI は stat / LibRaw / decode を実行しない。

実際に表示する全ページ (見開き相方・表紙補助・連結読み可視ページを含む) は High、表示順の先 2 / 前 1 は Normal。両者の和で取消を判定し、保持は既存 keep range とこの需要集合の和にする。`Preparing` は source 解決の scheduler ticket と最高優先度を保持し、D1 permit を解放してから executor へ submit する。ticket 発行前の取消・昇格も同じ owner に届く。ページ送りの admission は producer と upload の両方に適用する。

park は Requested preview を NotRequested に戻し Preparing / Submitted を取消すが、Done / Blocked は残す。mount / swap は結果 channel も交換し、drop / generation 更新は owning context の要求だけを取消す。idx 単位の破棄は `discard_fs_page`、snapshot 再構築は entry と owner の原子的 transfer を使う。

先読み・連結読み・ページ送り中の receiver 取消は `cancel_fs_page_load` に集約する。receiver と scheduler ticket を外すと同時に、未解決の source は破棄し、Requested preview は NotRequested に戻す。次の要求は新しい ID を持つため、遅れた info / preview は owner で拒否される。完了結果を upload backlog に渡す際の ticket disarm はこの取消とは分け、upload まで要求 ID を有効に保つ。

現像軸が Blocked の RAW は `raw_development_blocked` から処理不可と判定し、カラー化 / LUT の待機対象から外す。検証済み preview があれば加工せず表示し、既存の共通 readiness と実提示によってナビゲーションを終える。catalog rendition があっても同じ表示とし、専用 worker や lock 解除経路は追加しない。明るさ変更で Failed が Idle へ戻ると通常の色 gate が再評価される (計画 7.10 K)。

worker は info / preview / develop の前後、および executor が queued source を開くときに高精度 mtime と size を検証する。現在要求の typed `Stale` は RAW source transaction に進み、source を取り直す。古い要求の Stale は要求 ID で拒否する。明るさ変更も同じページ単位の入力・派生結果失効を使うが、preview と寸法の要求・backlog は残す。mounted / parked の双方を処理し、retained final AI は source 指紋 + 明るさの key と完了検証で失効させる。App-global retained epoch は進めないので、無関係な JPEG の AI 完了は保存できる。

現在ページの現像中だけ 100ms の repaint を要求し、queued / running / cancelling は `RawTicketState` で区別する。RAW source preparation と preview は既存の読み込み経路、完了は worker の repaint 通知で進む。

連結読みでも、表示可能な画素を待つ RAW の現像待ちは次フレームで進める処理の集合から外す。PreviewShown でもカラー化 / LUT の色忠実 rendition が必要で、catalog texture と画素のどちらかが未取得なら入力待ちに含める。両方が揃えば既存の 1 ページずつの処理 admission を維持し、thumbnail / 現像の完了通知で入力待ちから復帰する。通常画像の読み込みや処理待ちがあれば従来の 16ms、RAW 現像待ちだけなら現在ページの 100ms を使う。Running の進捗 0〜34 は source の open / unpack 区間なので「読み込み中」、処理区間の 35 以降は「現像中 NN%」とする。画面外の RAW Full 完了は source texture の bounded upload だけを行い、同期の色調補正・追加 texture 作成を開始しない。表示時の既存 final pipeline が処理を所有する。

### 3.4 サムネイルワーカーの STALE 取消と重複エンキュー抑制

Source生成結果には、実寸と別に`ThumbLoadOrigin::SourceGenerated { evaluated_display_px }`
で実際の生成要求サイズを付ける。Loadedまで同じoriginを保持し、同一要求の完了をidle側が
認識できるようにする（§1.198）。画像なしのcancel/error/finalizedからは完了を公開しない。
texture backlogは画像とoriginを一緒に保持し、旧items世代やkeep外の破棄結果を新しい画像へ
合成しない。contextの移動・forkでもLoaded画像のprovenanceとして扱い、App-globalな
完了フラグや別contextへの失効通知を追加しない。

§1.360では、表示状態とworker終端を混同していた `requested / pending_finalize /
texture_backlog` をcontext-localな `ThumbnailRequests` に集約した。sourceの予約は
**workerの保存/省略終端と、その要求の画像の採用/破棄の両方**まで残す。
Pending / Evicted / Loaded高画質化のどれでも同じで、8枚/frameの超過画像も同ownerに残る。
通知はitems generationとrequest IDを照合してから、texture・寸法・色代表へ触れる。
§1.800 の仮想先頭ページの親 writeback は、要求に結び付いた対応・stamp を worker が照合し、通知前に終える。
input_seqは操作計装であり、要求identityには使わない。

- lock下で実行前queueから除いた一致するIDは局所取消で終了する。
- 実行中 / backlog / 採用済保存中のkeep退出とGPU evictionはscope失効にしない。
  source画像だけの破棄ではFinalizedを待ち、終端後に既存需要へ戻る。
- cache / edit preview / Audio / video / 直接画像は終端 `Pixels` の採用/破棄で終了する。
  ドライブの暫定seedは `ProvisionalPixels` と検証終端/置換を同ownerで扱う。
- `NoArt` / `Failed` / `Canceled` は一致する要求の未採用画像も捨てて終了する。
  Canceledは既存Loadedを維持し、未LoadedをEvictedへ戻す。
- `CacheOnlyMiss` はID/gen相関付き一通知で画像なしの両終端を確定する。requestを除去し、
  同owner内にID/worker/画像のない `AwaitingArchiveJudgement` 需要slotだけ残す。
  このslotは再投入受付を抑制するがidle blocker/repaint/progressには数えない。
  keep出退やGPU解放では維持し、判定publish→既存reload/source更新/世代退役で除去する。
- RAW halfのLocal非前面は `AwaitingForeground { display_px }` 一通知でrequestを終端にし、
  同owner内にID/worker/画像のない `AwaitingForeground { deferred: Normal | Upgrade, display_px }` を残す。
  Normal/Upgradeの全入口が同じadmissionを通り、前面化・要求寸法変更、またはUpgrade待機の
  Loaded消失でだけ解除する。種別変更だけでは解除しない。前面は可視raw範囲またはinteractive需要で、
  idle upgradeも投入直後から同じpriorityを持つ。Request/Archive判定待ちは前面受付でも解除しない。
  表示を変えずidle blocker/repaint/progress/診断へ数えず、keep出退/GPU解放では維持する。
  source reload/remove/clear/世代退役/dropは除去する。Canceledは再試行可の取消でkeep内なら
  次frameに再要求されるため、前面待ちには使わない。
- items generation変更 / source失効 / channel交換 / context dropは旧namespaceを退役する。
  同一generation更新では予約を変えず、遅着通知が新ownerを解除することもない。
- tray hide / park のCPU画像破棄は同ownerの画像側終端を通す。restoreは既存需要再評価であり、
  保存待ちを取消済みと推測しない。mountはowner全体を移動、forkはin-flightを複製しない。

VideoBatch / DirectPixelsは通常要求の投影へ足さない。idle upgrade blockerと
requested repaint理由はNormal / Upgradeだけ、backlog理由は全種別の未採用画像、
動画待ち理由はkeep内VideoBatchの画像Awaiting / Queuedだけである。通常/upgrade進捗は
需要内の各種別だけを数え、通常peakから引くのは需要内NormalのQueued画像だけ。
keep外動画retryでupgrade・repaint・進捗を増減させない。VideoBatch / DirectPixelsの画像はkeep投影で
捨てず、既存Grid / Renditionのpoll消費policyで採用/破棄する。各frameでkeep外動画全件を走査しない。

STALE checkpointは従来どおりworker pop直後、ZIP/Folder heavy I/O resolve後、PDF render前。
取消は同request IDのCanceledを送り、ただのcontinueで予約を残さない。
RAW deferred callback/follow-upとEPUB fallbackも元のID・世代・操作sequence・immutable PDF render ticketを保つ。
[寿命計画・回帰・検証証拠](thumbnail-request-lifecycle-plan.md)。

静止画ページシークの列 / hover preview と閲覧中のページ一覧（§1.340）はグリッド保持帯から
遠いページを要求できるため、`keep_range` を広げず `still_seek_thumbnail_pages` の
bounded exact set を `keep_set` へ合流する。集合の名前は維持し、
`ensure_foreground_thumbnail_requests` が同一viewerのSeek／PageOverviewの一方だけを
前面consumerとして選ぶ。非表示stripの更新／clearはOpen中の一覧需要を撤回しない。
要求はpriorityとし、workerは同setのread-only shared projectionで上記3箇所のSTALE判定を行う。
これにより数万ページ先を指してもbboxの間を埋めない。

各描画フレームにstrip＋preview、または一覧の可視セル＋上下overscanへ需要を置換する。
一覧は可視順を先に保ち、新規enqueueを1 frame 32件／2msで区切る。全ページを生成しない。
`ensure_page_overview_requests` は通常画像／ZIP画像／`PdfPage` を同じ要求境界へ渡す。
PDF／変換済みEPUBは、master取込み後に§1.377の既存 `PdfRenderEpochOwner`／ticketと
`promote_viewer_pdf_keys`／`PdfVisiblePromotionState` へ接続済み。
同じowner・current要求世代・同keyだけを昇格・追跡し、遅着再評価も既存状態を使う。
別のcancel identity API、Unscopedへの迂回、新しいretry ownerは作らない。
一覧のcloseはこの前面需要の撤回であり、PDF render owner全体のadvance／retireではない。
需要置換／取消は既存のkeep投影を再計算し、相関付き局所queued pruneとRAW ticket取消へ渡す。
main context（一覧の毎フレームのbookkeepingを受けるcontext）では表示形態によらずGridの保持帯・
VRAM cap・ROOTのtouch余白を既存bookkeepingと同じ計算で保ち、独立窓のcontextにはGrid保持を足さない。
parkはbounded描画投影を採取後、Open metadataを保持して
当該contextのexact需要を撤回する。worker取得後の要求は保存終端まで既存ownerに残る。
PDF接続・最終修正の独立レビューはACCEPT、自動検証はfull 1回後のaffected範囲・vendor gateを補完済み。所有契約は
[一覧計画§18](detached-book-page-overview-plan.md#18-t2-pdf昇格は1377の既存owner-scoped-apiへ接続する2026-10-12決定)、検証実数・残工程は同書§20を参照する。

一覧Open／incarnationとprepared metadata／実ページprojectionは同じViewerContextBundleに属し、
mount／depositで移譲、forkはClosed、items／読み順の置換とteardownで当該ownerだけを閉じる。
passive描画はimmutable metadata全体と可視近傍のtextureを参照してstamped commandを返し、
context／items世代／読み順revision／一覧incarnationと、実行時のactual active ownerを検証する。
非active Selectを着地・再activation・再配送せずOpenを保持し、受理したSelectだけを通常の
LatestSeek navigationへ渡す。描画更新だけでforeground／raiseを要求しない。

同じ items 世代内のページ着地は集合を終了しない。単ページ / 見開きの通常着地と
縦 / 横連結読みは同じ寿命を持つ（一覧選択の受理ではoverviewを閉じてその需要を解除する）。
全消去は前面consumerの非表示／一覧取消、fullscreen 終了、
idx 空間の無効化、および `set_items_generation` での世代変更に限定する。
コンテナ差し替えも `install_new_items` の世代更新で旧集合を失効させる。
通常 worker の pop 後、heavy I/O 後、PDF レンダ前は、いずれも
`thumbnail_request_in_current_keep` で実要求と現在の共有集合を照合する。
集合と worker 可視 projection は viewer context ごとに所有し、mount では一緒に交換、
fork では独立した `RwLock` へ複製する。別 context の置換・失効・close は兄弟の集合に届かない。

**なぜ2シグナル方式か**: `load_one_cached` はdecode → SourcePixels → WebP encode / DB save /
cache_map更新 → Finalizedの順であり、保存省略時にもFinalizedを送る。
画像採用だけで予約を外すと保存中のcache missで同じdecodeが走り、Finalizedだけで外すと
upload待ち画像があるEvicted / Loaded-upgradeを再投入する。両終端を待つことで双方を防ぐ。

### 3.4.1 検索系のキャンセル規約

| ワーカー | 発火元 | シグナル |
| --- | --- | --- |
| Ctrl+G クエリワーカー (`global_search::run`) | クエリ変更 / フィルタ変更 / バー閉じ / folder 遷移 / `GlobalSearchHandle` drop | `Arc<AtomicBool>` を Tantivy ページングループ頭と post-filter ループ頭で check。pending/debounce 中は App が `ActivityGate::bump()` を継続し、背景インデクサの walker/ingest を次 checkpoint で待たせる |
| 場所 worker / IndexerSupervisor | 構成の変更で重なる組に入ったとき、App drop | 全停止対象へ先に cancel を通知し、join は構成 worker で行う。歩いている worker は、読んでいる 1 フォルダを終えた所で止まる。FsWatcher は場所ごとに 1 本だけ持つ |
| 別バージョン索引 scheduler | 対象 favorite/password の変更、watch gap、App drop | 通常 watcher 通知は event sequence 付き directory scope へまとめ、Full 開始後の変更を後続 Delta で照合する。設定変更・監視欠落の repair Full と purge は epoch/最終 keep-root 集合で所有し、未実行の削除義務を引き継ぐ。取消後も必要な pending job を選び直し、DB change sequence まで検索 snapshot が公開されてから完了とする。App drop は cancel を立て、UI thread で join しない。独立ブランチの検証状況は [増分照合計画](similar-index-incremental-reconcile-plan.md) |
| walker / ingest (supervisor 内部) | supervisor cancel | 各ループ checkpoint で `Ordering::Relaxed` read。大ファイル走査中も数百 ms 以内に抜ける |
| tag_write_worker | App drop | `None` 送信 + cancel フラグ。commit 後のループ先頭で check |

**Tantivy writer 共有ルール**: `IndexerManager.writer: Arc<FtsWriterDispatcher>` が
唯一の `IndexWriter` を所有する。ingest と purge/cleanup は共有 dispatcher へ submit する。
同じ Index に独自の writer を開くと `LockBusy` になるため、新しい FTS 書き込み経路も
dispatcher を使う。通常の tag_write_worker は tags.db のみを更新し、FTS を書き換えない。

#### Indexer shutdown の有界化 (v2.3.0 第12弾)

場所 worker の観測は、フォルダごと・起点ごとに完全かどうかを返す。
列挙・属性取得の失敗や深さ制限があったフォルダでは一覧の行を消さず、観測できた新規・変更だけを
反映する。通常の取消は、完走や再構築予約として扱わない。
索引側の SQL 読取失敗は共通 reporter へ進め、後着の cancel フラグやエラー文字列で通常取消へ
変換しない。一覧の DB の失敗は索引の再構築を予約せず、起動ごとに 1 回だけ別の通知を出す。
FS 観測だけの結果と、索引の Full 全体の typed な完了結果は分離する。S2 の停止は既存 cancel のまま。metadata manager worker が
重複グループの cancel・join・cleanup・spawn を固定 snapshot で直列化し、後続要求は
最新の1つに集約する。UI は軽量 control/view のみを持ち、再構成 worker が join handle
を唯一所有する。Shutdown は停止中の control にも到達し、spawn 採用と同じ短時間 lock
で直列化する。4秒の期限には worker 自身と worker 所有の handle を含む。
similar のお気に入り・PDF password 構成も、この worker が受理した固定 snapshot で反映する。
App は後続要求を similar へ先行反映せず、OFF→ON の集約時に既存 watch を維持する。
名前索引も正規化 root ごとの owner を manager worker に集約し、stop・clear・start の
順序を起動と編集で共有する。`scanned_once` は完全な Full の後だけ立て、clear/rebuild と同じ
transaction で消す。起動設定は最初の構成でだけ採用し、実行中の再構成は Full を維持する。

- App drop は全 supervisor に cancel を先行送信し、全 supervisor 合計 4 秒の
  manager-wide deadline までだけ join する。期限を超えた JoinHandle は detach し、
  プロセス終了を将来追加される長時間処理でも塞がない。
- 場所 worker は 1 フォルダごと、索引の比較と ingest は各まとまりのループで cancel を見る。
  GlobalIoSemaphore の permit 待ちと FtsWriterDispatcher の reply 待ちは50ms timeoutで再確認する。
  cancel 後の未flush batchはsubmitせず、受信済みを含む watcher queue も処理しない。
- final commit と dispatcher の最終所有は indexer-writer-finalizer へ移し、main thread は
  commit / queue drain / dispatcher join を待たない。submit済みbatchの応答をcancelで放棄しても、
  Tantivy First により SQLite側を先行更新しない。Full は FS ↔ SQLite の差分を再投入するが、
  同じ署名の既存 Ok に対応する全文文書の欠落は検出しない。捕捉した commit/reload/SQLite apply、
  cleanup と実行由来の自動 merge failure は共通 reporter の log+通知+durable pending へ進む。
  writer kill による未実行 merge task は実 I/O failure と区別する。detach/abrupt termination が
  全整合や marker 完了を保証するとはしない。runtime wipe/reopen、自動 Full retry は追加しない。

### 類似索引の配列と query の寿命（§1.404）

`SimilarArrayOwner` の生成権限は固定 data_dir の manager 初期化に限り、notifier / query / scan は
clone可能な handle だけを使う。旧 `similar-index-load` / `similar-array-update` / `similar-array-compact`
とその bool / memory epoch / CAS 公開は撤去した。scan writer / scheduler の config epoch・cancel・
ActivityGate・watch・purge・Full/Delta は従来の所有を維持する。

owner の一つの mutex が Published（snapshotとrevision）、要求合流、ack、Faulted / Closing / Closedを所有する。
ack は同 store / 到達 seq の公開事実だけで成功し、worker停止を複数lockから推測しない。
refresh は identity / batch を同一read TXで得る。pruneは既存IMMEDIATE write transactionでidentityを
照合し、置換と採用の完了後に永続baseのcutoffだけを削除する。後着commitは後続refreshへ残る。
空refreshは公開revisionを進めず、bookのsoft refreshも送らない。
UIのprogress読取はowner lock内でfailureだけを複製し、snapshotの参照を持ち出さない。
closeは公開snapshotをClosingへ移し、呼出元の旧状態に参照を残さずowner workerで退役する。

itemは `QueryScopeState` のimmutable roots / scope revision / 6件cacheとpublication revisionを照合する。
lock順は owner → query scope、query workerは受付時rootsを使い、遅い旧完了でcacheを再充填しない。
bookは共有snapshotの取得元とreadinessだけをownerへ替え、同一TXの私有fallback・MIH・limitsを維持する。
Missing / Faulted / worker異常終了もdispatchを通知し、Waitを追加UI入力なしで再評価する。

shutdownはscan cancel・book停止・owner close通知までで、UIからI/O / join / Condvar待機を行わない。
workerは実処理の帰還後に採用/未開始pruneを見送り、資源解放後にClosedを公開する。
同じdata_dirの擬似再オープンだけ、headless fixtureでscan joinとowner Closed receiptを待つ。
まれな実I/O障害はログ＋既存「更新未完了」への投影と再起動案内で止め、稼働中の自動再試行を行わない。

### 3.5 新ワーカー追加時のテンプレ

```rust
let cancel = Arc::clone(&self.cancel_token);  // フォルダ単位のキャンセル
let my_cancel = Arc::new(AtomicBool::new(false));  // 個別キャンセル (必要なら)
let tx = self.tx.clone();
std::thread::spawn(move || {
    // 大きな処理の合間で両方チェック
    if cancel.load(Relaxed) || my_cancel.load(Relaxed) {
        return;
    }
    // ... 処理 ...
    let _ = tx.send(result);
});
```

送信失敗 (受信側 drop) は無視する。フォルダ切替で既に捨てられているだけ。
`GlobalIoSemaphore` を使う cancel 可能 worker では、処理本体だけでなく permit 待ちも
`acquire_cancellable` で token を観測する。取消時は cache 書き戻しや結果送信へ進まず、
通常完了 / 処理失敗とは別の typed outcome にする。

---

## 4. GPU テクスチャ予算

### 4.1 keep_set ベースの退去 (display list vs filesystem list)

mImageViewer は 2 つのリストを使い分ける:

| 変数 | 役割 |
| --- | --- |
| `App::items: Vec<GridItem>` | **filesystem list** (ソース)。raw idx はフォルダセッション中 stable。 |
| `App::visible_indices: Vec<usize>` | **display list**。`items` への参照を ★フィルタ / 検索フィルタ通過後だけに絞ったもの。 |

**prefetch / eviction / retain 系のループは必ず display list (の部分列) を使う**。
`items` の raw idx 連続範囲 (`keep_start..keep_end`) を直接回してはいけない。
`visible_indices` が疎になっているとき (例: 1300 フォルダ中★5 のみ 3 件可視) に、
連続範囲を回すと非可視の 1000 件近くを prefetch キューに流し込んでしまう。

具体像:

- **`App::keep_range: (usize, usize)`** — グリッド保持帯（または明示的なナビゲーション
  対象）の bounding box。worker 側で atomic に読める
  `keep_start_shared` / `keep_end_shared` の値を供給する。静止画シークの遠隔 exact set
  はここへ合流せず、上記の shared projection で別に判定する。
  疎な keep_set に対しては「広め」の判定になるので、worker が稀に非可視 idx を
  掴んでしまうが、main thread 側で enqueue しなければほぼ発生しない。
- **`App::keep_set: HashSet<usize>`** — 実際に prefetch / 保持したい idx 集合。
  `visible_indices[vis_keep_start..vis_keep_end]` から毎フレーム構築する。
  enqueue / eviction / retain / idle upgrade / tag prewarm / 補正テクスチャの
  バックグラウンド処理はすべてこの `keep_set.contains(&i)` で判定する。
- **eviction は前回 keep_set との差分だけを処理する** — 同一 `items_generation` では
  `previous_keep_set - current_keep_set` の idx だけを `Evicted` にする。`items` 全件を
  毎フレーム走査すると、数百万件の一覧では可視セル描画が仮想化されていても UI thread が
  停止する。並べ替え等で Loaded を別 idx へ再利用する可能性があるため、items 世代ごとの
  初回だけ `thumbnail_eviction_generation` を使って全件照合する。

新しく「可視範囲の画像に対する背景処理」を追加する場合:

1. 反復対象は `self.keep_set.iter()` (必要なら `sorted` に clone してから)。退去処理は
   前回 keep_set との差分を使う。
2. `keep_start..keep_end` の range ループは絶対に書かない。
3. `rebuild_visible_indices()` は `keep_set` を直接触らない。次フレームの
   `update_keep_range_and_requests` が再計算する (フィルタ変更で疎になっても
   1 フレーム遅れで自然に収束する)。

### 4.2 通常ロードの流れ

- 可視範囲 + prev/next ページ分のみ GPU に保持 (`keep_set` の範囲)
- 範囲外に出た瞬間に `TextureHandle` を drop (eviction)
- `egui_ctx.load_texture` でアップロードするコマ数を MAX_TEXTURES_PER_FRAME=8 に制限
- 超過分は `texture_backlog` に積んで次フレーム以降に処理

### 4.3 共有 VRAM pool と会計

- `gpu_info.rs` で検出した VRAM に `gpu_memory_percent` を掛け、mImageViewer 全体で 1 つの
  pool を作る。検出失敗時は 4 GiB を仮定し、設定 0% は無制限として上限を作らない
- 一覧中はサムネイル 80% / フルスクリーン表示系 20%、フルスクリーン中は 20% / 80% とする。
  比率は内部定数であり、モード移行時に専用の全破棄は行わない
- 連結読みの HIGH はフルスクリーン配分 byte を RGBA8 の 4 byte/texel で割った値、LOW は
  HIGH の 75%。HIGH 超過でだけ trim を開始し、可視ページと準備帯を除く遠方 unit を LOW
  以下まで外す。無制限時は HIGH/LOW と trim/admission の両方を無効化する
- サムネイル保持帯はモード別のサムネイル配分を使い、ロード済み texture の実寸が上限を
  超えた場合に display list 上の区間を縮める。フルスクリーン中の中心は一覧のスクロール位置
  ではなく `fullscreen_idx` に追従する

`app/vram_accounting.rs` は `fs_cache` から表示系の各派生 cache、連結 transition、
`thumbnails` / `thumb_textures` / `thumb_adjust_tex` までを横断する。推定表示サイズではなく
`TextureHandle::size()` と登録時 options に対応する mip chain を使い、同じ `TextureId` は cache をまたいでも
1 回だけ数える。チェック柄・スタンプ・font preview など小さく有界な texture は対象外とする。

D3 の final は実登録 options の mip 有無を使い、Native 出力は RGBA8・mip なしで数える。
mounted だけでなく registry の at-rest／parked の通常cacheも共通walkerで加算する。
presentation の Native は出力だけをpinし、元sourceを重複pinしない。cache退去後も最後の実batch leaseが
生存する間は既存weak inventoryから会計し、弱参照自体は寿命を延ばさない。Native admissionは出力に加え
当該branchの実一時allocationも含める。offer前の専用pin予約・演出専用cacheは作らない。

`--perf-log` が有効な場合だけ、約 1 秒に 1 回 `gpu.vram_accounting` を記録する。イベントには
モード、全 texel/byte、共有 pool と両配分の上限、無制限フラグ、および subsystem ごとの
texel/byte を含める。会計のための I/O・decode・GPU readback は行わず、UI thread 上では既存の
handle metadata を走査するだけに限定する。

新しいテクスチャキャッシュを追加する時は、会計対象か小さく有界な対象外かを決め、対象なら
accountant と所有モードの配分へ登録すること。

---

## 5. よくある事故パターン

### 5.1 キャンセル忘れ

新機能を作った時、`cancel_token` を参照し忘れると、フォルダ切替後もゾンビとして動き続ける。
→ 最悪 mpsc が満杯になるか、UI に古い結果が届く。必ずテンプレに従う。

### 5.2 キャッシュの部分更新

「補正は変わったけど AI は変わってない」のような時、`adjustment_cache` だけクリアして
`ai_upscale_cache` を残す。両方同時に消すと AI の再実行 (数秒) が発生してユーザーを待たせる。
詳細は [preset-and-adjustment.md](preset-and-adjustment.md) の無効化ルール表。

### 5.2.1 items 差し替え / 削除時の世代 bump 忘れ

`items` / `thumbnails` / `image_metas` を書き換える全経路で `items_generation` の
bump + idx ベース状態の破棄を忘れずに行う。忘れると、進行中ワーカーが旧 idx 向けに
生成した `ThumbMsg` が新 items の同じ idx に着地して**サムネが化ける**。

現在の経路と使うヘルパー:

- **フォルダ切替**: `start_loading_items` → `install_new_items`
- **Ctrl+G 結果差し替え**: `replace_search_view_items` → `install_new_items` +
  `invalidate_idx_state_and_queues` + path-keyed cache clear
- **削除**: `start_delete_files` (ゴミ箱移動を別 thread で実行) → 完了時に
  `poll_delete_pending` が path から現在の idx を引き直して `remove_items_batch` を
  呼ぶ。`remove_items_batch` は降順 idx 配列を受け取り、items/thumbnails/image_metas の
  物理 shift + `items_generation` bump + `adjustment_page_params` / `mask_pages` /
  `search_filter` の O(K log K) idx shift + `invalidate_idx_state_and_queues` を行う。
  ゴミ箱移動は `delete_worker` が Windows Shell `IFileOperation` へ最大 100 件の
  `DeleteItem` を予約する。通常確認と `CapacityUnknown` は件数だけ (`ByCount`)、
  `OverCapacity`・`MayPermanent` は既知の容量上限の半分でも区切る (`BySize`)。後者では大きな対象・数えられない対象を単独で渡す。
  チャンクごとに `PerformOperations` を 1 回だけ呼ぶ。チャンク完了の
  `DeleteMsg::Batch` は recycle 進捗として即時通知する一方、Shell 成功 path と PDF candidate は
  worker 内へ蓄積し、全チャンク完了後 (途中 cancel なら recycle 済み成功分まで) に
  `rename_key_migration::STORES` の全 path-keyed SQLite 行を **1 回だけ** hard purge する。
  `Done` は purge / journal 永続化の後に送るため、UI の items 除去と presence set /
  rating・tag・rotation 等の in-memory clear は永続 purge より後になる。キー照合は exact +
  `<key>/` + `<key>::`。hash key の PDF password は保存行が 1 件以上ある場合だけ、削除前に
  worker が配下 PDF を列挙して hash を確定する。ストア不在 / 空なら read_dir 走査を丸ごと省く。
  第21弾では SQLite purge の exact を最大500 parameterの `IN` batchへまとめ、`<key>/` /
  `<key>::` は `col >= prefix AND col < next(prefix)` の BINARY index range scanへ変更した。
  `next(prefix)` は末尾 Unicode scalar を1つ進め、構築不能時だけ旧 `substr` 条件へfallbackする。
  対象列は既定 BINARY collationのPRIMARY KEY、複合PK先頭列、または明示path indexであり、
  keep-drive / drive-strippedの既存小文字化キーをそのまま境界に使う。1ストア1transactionと
  `Done`後送の順序は変えず、削除数×総行数の全表scanだけを除いた。
  UI 側は DB I/O を行わず、missing の観測からこの purge 経路は呼ばない。
  初回 + 3 回の purge 後もエラーが残れば path 単位で `delete_purge_journal.json` に永続化し、
  `delete-purge-retry` が起動時と後続 idle 時に同じ共通 purge を冪等再実行する。PDF password 用の
  削除前列挙 path も entry に保持する。sidecar backup は `flush()` 成功時だけ purge rows に数える。
  mIV 側の削除確認 / 進捗 UI を正とするため通常の Shell UI は抑制しつつ、
  ゴミ箱不可時の完全削除警告 (`FOF_WANTNUKEWARNING`) は残す。mIV 側キャンセルは
  チャンク間で判定する。Shell 側の中断は `GetAnyOperationsAborted` と削除後の
  存在確認でチャンク内の失敗として反映し、それだけでは未処理チャンクを捨てない。

新しい差し替え経路を増やすときは、必ず以下を揃える:

1. `items_generation` を必ず `bump_items_generation()` で bump (`install_new_items` も同 helper を使用)。
   これにより generation-stamped fullscreen state 4 種も同じ context 内で原子的に進む
2. `invalidate_idx_state_and_queues()` を呼ぶ — thumbnail request owner（CPU画像・両終端待ちを含む） / idle upgrade の idx memo /
   checked / keep_range / keep_set / keep_*_shared / idx-keyed
   HashMap 群 / in-flight pending (fs_pending / ai_upscale_pending) / reload_queue /
   heavy_io_queue を一括で片付ける
3. path-keyed キャッシュ (metadata_cache / exif_cache / xmp_cache / tags_cache) も
   items が総入れ替わりする経路ではリセット (部分削除ならリセット不要)
4. `items.remove` / `items.push` を直接書かない — 必ずヘルパー経由に通す。
   レビューでは `rg 'self\.items\.(remove|push|clear)'` で直接触っていないか確認する

この設計が崩れると 2026-04 に発生した「削除後に別 item のサムネが表示される」
「Ctrl+G 直後に重い ZIP/PDF decode が worker を占有して新結果のサムネが来ない」
といった再発しやすいバグが戻ってくる。

### 5.2.2 孤児メタデータ整理 worker

`metadata_cleanup.rs` はスキャン結果を候補 snapshot として UI へ返し、ユーザー確認後に別 worker で
削除する。候補条件は `try_exists() == Ok(false)` かつ物理実体の直上親が `is_dir()` の場合だけ。
切断ドライブ等で親ごと見えない行は `Protected` として残す。スキャン後にドライブ状態が変わる race を
避けるため DELETE 直前にも同じ判定と本棚除外を再実行する。cancel は scan では候補全体を破棄し、
delete では処理中 descriptor の transaction を rollback する。完了通知は削除済み exact key だけを
返し、UI 側は SQLite I/O をせず rating count / path cache / presence set を無効化・更新する。

削除 purge journal はこの全走査 UI を自動実行するものではない。Shell 削除成功済み path だけを
ピンポイント対象にし、`STORES` と `PathClassification::Orphan` の安全条件を共有する。再作成済みの
同名 path や親へ到達不能な path は新しいメタを誤削除しないよう journal に残して繰り延べる。

### 5.3 UI スレッドで重処理

読書位置メーターは既存 `BookResumeWriter` のFIFOでRecord / ReadAll / Clearを扱う。
起動時workerがordinal/totalのnullable2列を移行し、全行を1回読んでApp共通mapへ返す。UIはSQLiteを読まず、
受理したローカル/Remote記録とscope除去/Clearをmapと読込中差分へ適用する。
ReadAllのreceiverを差し替えることで古い結果を捨て、最新結果へ待機中差分を重ねる。
rename・purge retry・明示整理等の既存writer待機predicateにはBookResumeWriterの未処理数も含める。
DB変更完了後の再読込はrename/copy復元・明示整理・purge retryに接続する。
通常削除には新しい待機を足さず、mapの該当scopeを除去する。直前Recordとの短い競合で
存在しないpathの行が残ることは合意済み。移行失敗時はログ/不表示でraw復元を維持する。
内容identityのcopy復元にも開始前の延期機構はなく、確認済みの未開始要求を保持する新状態は
追加しない。直前の未処理Recordとの競合ではコピー先の位置・比率が古いままになることを
合意済みの割り切りとし、復元完了後のmap再読込は維持する。
§1.333の動画/音声も同じ下端帯を使う。位置はlive設定表、長さはsource照合済みのdetails-metaキャッシュを読む。
長さバッジまたは共通メーター設定がONなら既存の可視+近傍stageを起動し、設定変更も既存要件失効へ接続する。
別のworker/位置map/世代を作らず、描画はI/Oを行わない。
詳細は [book-resume-meter-plan.md](book-resume-meter-plan.md)。

`App::update` 内で CPU 重めの処理をすると fps が落ちる。
- 補正の LUT 計算: 軽いので同期 OK (`maybe_apply_adjustment`)
- AI 推論: 絶対に別スレッド
- 画像デコード: 絶対に別スレッド
- **GPU 上限超過画像のリサイズ**: 2026-04 に 7168×9216 の PNG をフルスクリーンで開くと
  UI が 10 秒近く固まる事故があった。`clamp_for_gpu(&ColorImage)` を UI スレッドで
  呼ぶと ColorImage → DynamicImage への premultiply 往復 (ピクセル毎ループ) と
  `resize_exact(Triangle)` が同期で走って 1 発 5 秒級になる。`start_fs_load` の
  worker 側で `clamp_dynamic_for_gpu(DynamicImage)` を先に掛ける方針に変更し、
  `fs_cache` / `ai_upscale_cache` / `adjustment_cache` の `Static.pixels` は
  **常に 8192px 以内** という不変条件に格上げした。UI スレッドの `clamp_for_gpu`
  は異常経路の安全網として残してあるが、通常パスでは `Cow::Borrowed` で返り
  リサイズは走らない。発動したらログに `clamp_for_gpu (UI-thread fallback)` が出る。
  詳細は [display-pipeline.md §2.2](display-pipeline.md) 参照。

**Ctrl+↑↓ / Ctrl+F / Ctrl+S / open_fullscreen の UI ブロック事件 (2026-04)**:
ファイル読込・SQLite・GPU アップロード・read_dir など、一見軽そうな処理が per-operation
で 100ms超ブロックする事例が複数判明した。対策と設計方針は
[ui-responsiveness.md](ui-responsiveness.md) にまとめてある。新機能追加前に
§4 チェックリストを必ず見ること。Windows 特有の罠として `Path::is_dir()` が
per-entry で `GetFileAttributes` syscall を呼ぶ件も記載。

### 5.4 PDF ワーカー / Susie ワーカーの想定外終了

PDF worker pool は最初の PDF 操作時に遅延初期化する。起動時は失敗した枠だけを初回を含め最大
3 回試行し、3 worker 以上を確保できた場合だけ pool を公開する。3 未満なら起動済み child も終了し、
`OnceLock` に失敗理由を確定して、以後の新しい PDFium 操作は Err を返す。アプリ本体と画像・動画・
アーカイブ閲覧は止めず、失敗理由は persistent notice で 1 回だけ通知する。

各 PDF worker process は PDFium と並べて直前 1 冊の document cache を所有する。enumerate / render /
analyze / metadata 取得はすべて同じ cache を通り、要求ごとに stat した
`(path, password, mtime, file_size)` が完全一致した場合だけ document を再利用する。stat 失敗では
保持 document を閉じ、古い内容を返さない。cache は 1 件固定で、時間窓や context epoch 解放は持たない。

一方、**起動成功後に PDF worker が想定外終了しても、現在は自動 respawn しない**。
dispatcher は stdin/stdout の切断をその要求の Err として返すだけで、worker 数も補充しない。
したがって、この節は PDF 側の起動後の自己回復を保証しない。respawn を追加する場合は、in-flight
request の再送可否、worker_count と lane cap の更新、終了・cancel との競合を別設計として扱う。

**Susie worker は自己回復する** (§1.120、2026-08-25)。スロットごとに以下を持つ:

- `DispatcherExit::WorkerLost` — transport が切れた dispatcher は**即座に退役**する。
  死んだ pipe を持ったまま共有キューから後続を取り続けると、失敗が即座に返る分だけ
  生きているワーカーより速く job を吸う。`InvalidData` は含めない (ワーカーは生きている)。
- `run_worker_slot` が backoff (200ms × 試行回数、上限 5 回) で同じスロットを作り直す。
  **再起動回数は連続失敗で数える** (`restart_count_after_loss`)。1 件でも応答を返せた
  ワーカーは働けていたので数え直す。累積で数えると、たまに落ちるプラグインでも
  使い続けるうちに必ず枯渇する。
- **クラッシュを起こした要求は再送しない。** その 1 件はエラーで返し、後続のためだけに
  補充する。落とした対象 (`crashers`) はプールの生存期間だけ記憶し、二度と投げない。
  これが無いと同じフォルダを開くたびに同じ画像でワーカーが死に続ける。
- 最後のスロットが閉じたら `fail_pending_jobs_no_workers` がキューを排出し、以降の
  enqueue も**積むのと同じロックの中で**断る。これが無いと UI が「読込中」で固着する。
- 諦めた理由は `SlotExit` として抜けた場所で確定させ、**最後のスロットが諦めたときだけ**
  one-shot notice を発行する (`should_notify_workers_gone`)。終了・再読み込みで畳んだ
  場合は出さない。枠が 1 つ減っただけでも出さない (残りが処理を続けられる間、利用者に
  できることが無い)。
- 集計 (`SusieWorkerHealth`) は起動できた枠数・生存枠数・作り直し回数・打ち切り数・
  落とした対象数・最後の失敗理由を持ち、環境設定の診断パネルと notice の両方がここだけを
  読む。**起動できなかった** (`WorkerSpawnFailed`) と**起動したが尽きた**
  (`WorkersExhausted`) を区別するために起動時の枠数を残す。

**Susie プラグインの並列実行に関する注意**: Susie 画像プラグインは 1990〜2000 年代の
レガシー規格で、並列実行 (特にプロセス跨ぎ) を想定していないプラグインが稀にある。
別プロセス隔離によりスレッド不安全性は解消されるが、以下は残る:

- 一時ファイル衝突 (固定名で temp を書くプラグイン)
- INI / レジストリの race 書き込み
- プラグインが間接ロードする外部 DLL にプロセス跨ぎのロックがある場合

対策として `Settings::susie_allow_parallel = false` でプールサイズを 1 に固定する
オプションを用意している。環境設定 → Susie プラグイン → 「プラグインを並列実行する」
チェックで切り替え可能。問題プラグインの切り分けはユーザー側に委ねる方針。

**Susie プール初期化の race (v0.7.0 修正済み)**: `susie_loader::supports_extension()`
は初期は `try_get_pool()` (プール未初期化時は None→false を返す) で判定していたが、
起動直後に Susie 対応拡張子を含む ZIP / フォルダを開くと、バックグラウンド init
スレッドの完了前に列挙が走って PI / MAG / Q0 などが無視されていた。
`get_pool()` (未初期化ならブロック) に切り替え、一度だけ数百 ms ブロックして
プールを取得する方式に変更。ネイティブ拡張子は `is_recognized_image_ext` 内の
`SUPPORTED_EXTENSIONS.contains` でショートサーキットされるためここに到達しない。
Susie を無効化していれば `get_pool()` は即座に empty プールを返すので無害。

**Susie プールキューの 2 レベル優先度**: `Job::priority` フィールドで可視セルかどうかを
区別し、`SusieWorkerPool::execute(req, hint, priority, cancel)` の `priority=true` 引数で
キュー先頭 (`push_front`)、`false` でキュー末尾 (`push_back`) に挿入する。

スクロール中の動作:
- 既に Susie キューに居座っていた古い (画面外) ジョブは末尾側
- 新しく投入された可視セルは先頭側 → ワーカーが次に pop する
- 結果として **画面外ジョブを待たずに可視セルが処理される**

priority 内の順序は LIFO (後着の push_front が先着を追い越す) になるが、可視範囲内で
あればどのセルから埋まっても体感上問題ないため許容。完全な FIFO 内優先度が必要に
なったら priority 用のサブキューを足すと良い。

`thumb_loader::process_load_request` から `req.priority` を `load_one_cached` に
渡し、その中の `decode_file` / `decode_bytes` 呼び出しに伝播。フルスクリーン読み込み
は常に priority=true (現在表示中の画像)。

**Susie 1 ジョブごとの計測ログ (環境変数で ON/OFF)**: 環境変数
`MIV_SUSIE_PERF_LOG=1` を設定して起動すると、各 Susie デコード呼び出しごとに
`mimageviewer.log` へ次の形式で計測ログを出す。サムネイル一括ロード時に
何が遅いか (キュー待ち / IPC 自体 / プラグイン処理) を切り分けるため。

```
susie: w0 OK  P ext=mag    queue=  0.4ms ipc=   12.3ms req=64B resp=512080B
```

- `w0` … ワーカー番号 (0..2)
- `queue` … `execute()` で enqueue された時刻 から ディスパッチャが pop した時刻
- `ipc` … `write_msg`+`read_msg` の合計 (32bit ifmag.spi 等のプラグイン処理時間も含む)
- `req`/`resp` … バイナリフレーム長
- `P`/`-` … priority フラグ (P=可視セル、-=背景ロード)

常時 ON だと数千件のサムネイルロードでログが膨大になるため、調査時のみ手動で
ON にする運用。GUI 設定には出していない。

### 5.5 try_lock + sleep ポーリングループ (禁止パターン)

「`Mutex` を `try_lock` して、失敗したら sleep して再試行」というループは、**複数スレッドが
同じ Mutex を奪い合う場面では飢餓 (starvation) を起こす**。10ms の sleep 中に fresh arrival が
割り込んで Mutex を横取りできるため、先に待ち始めたスレッドが秒単位で待たされる。

2026-04 に PDF ワーカープールで実際にこの現象が発生し、Critical 要求が 10 秒ブロックされた
(1 ワーカーに 62 件の連続ディスパッチが集中、他の 2 ワーカーは完全にアイドル)。

**代わりに使うべき設計**: **Mutex + Condvar で保護した優先度キュー + 専用ディスパッチャー
スレッド**。

```rust
// リソース要求側 (UI スレッド等)
fn execute(&self, job: Job) -> Result<R> {
    let (tx, rx) = mpsc::channel();
    {
        let (mtx, cv) = &*self.queue;
        let mut q = mtx.lock().unwrap();
        q.push(job);           // critical / normal などにソート
        cv.notify_one();       // ディスパッチャーを 1 つ起こす
    }
    // タイムアウト付き受信で cancel チェックを挟む
    rx.recv_timeout(Duration::from_millis(50))
}

// ディスパッチャースレッド (ワーカーごとに 1 本)
fn dispatcher(queue: Arc<(Mutex<JobQueue>, Condvar)>, resource: Resource) {
    loop {
        let job = {
            let (mtx, cv) = &*queue;
            let mut q = mtx.lock().unwrap();
            loop {
                if q.shutdown { return; }
                if let Some(j) = q.pop_with_priority() { break j; }
                q = cv.wait(q).unwrap();    // Condvar で起床
            }
        };
        // Mutex 外でリソースを使って処理
        let result = resource.process(job);
        let _ = job.reply.send(result);
    }
}
```

**この設計の利点**:
- 同一優先度内で **FIFO 公平性** (Condvar が queue に並んだ順で起こす)
- 10ms ポーリングの無駄なスピン消費がなくレイテンシも低い
- ワーカー選択が「先に空いた方の勝ち」ではなく「空いた瞬間に push されたジョブを pop」になる
- `shutdown` フラグと `notify_all()` だけで停止シグナルが全スレッドに伝わる
- cancel は pop 時と requester 側 (`recv_timeout` ループ) の両方でチェック可能

実装は `src/pdf_loader.rs` の `PdfWorkerPool` / `JobQueue` / `run_dispatcher` を参照。

**いつ try_lock を使って良いか**: 非ブロッキングな best-effort 取得 (「取れたら使う、取れなければ
今回は諦める」) のみ。`try_lock` の後に sleep して再試行する構造は避ける。

---

### 5.5.1 「同じ key の最新だけ」はチャネルでは作れない

大きな値を運ぶ書き込みワーカーで「同じ key は最新だけ書く」を実現するとき、
**チャネルへ積んでから取り出し時に古い方を捨てる形は合体になっていない**。
捨てるまでキューが全要求を抱えたままなので、要求 1 件が大きいほど積み上がる
(補正レイヤーは 24MP で 1 件 96MB)。

`local_adjust_write_worker` は `Mutex + Condvar` で保護したキューを持ち、
**key ごとに未処理の値を 1 つだけ**置く枠を別に持つ。同じ key の再要求はその枠を
差し替えるので、古い値はその瞬間に落ちる。並び順は最初に積まれた位置のまま動かさない。

### 5.5.2 残件カウンタで待ち合わせない

「積んだ数と終わった数が一致するまで結果を受け取る」形はロストウェイクアップを作る。
最後の結果を受け取った直後、ワーカーがカウンタを進める前にもう一度 `recv` すると、
空で接続済みのチャネルを永久に待つ (カウンタの更新では起きない)。**カウンタを
`send` の前に進めても後に進めても、どちらかの欠陥が残る**。

`drain_blocking` は**フェンスを 1 つ積んで ACK を待つ**。ワーカーはキューを順に
処理するので、ACK が返った時点でフェンスより前の要求はすべて終わっている。
**ワーカーが panic しても待ち手が起きること**が要件で、drop guard が残った
フェンスを落として `Disconnected` で起こす。

### 5.5.3 止まったワーカーへ黙って積まない

spawn 失敗と panic はどちらも「以後すべての書き込みが消える」に直結する。
ハンドルが `Some` のまま残り、`submit` が送信失敗を無視すると、UI は成功したつもりで
状態を進め続ける。`local_adjust_write_worker` は drop guard が生存フラグを落とし、
`submit` は生きていなければ**その場で `EditStoreOutcome::Failed` を返す**ので、
呼び出し側の失敗処理 (ミラーを書かない + 利用者へ伝える) がそのまま働く。

`rating_write_worker` / `tag_write_worker` は従来のフラグ + ポーリング方式のまま。
同型なので将来揃えてよいが、揃えていないこと自体は不具合ではない。

### 5.7 非同期にした保存で「開けなかった」を「書けた」にしない (R-26)

編集の正本 DB 書き込みは `EditStoreOutcome` (`Committed` / `Unavailable` / `Failed`)
を返す。**`Unavailable` を `Committed` と同じに扱わないこと。**presence を立てて
サイドカーへミラーすると、次回起動の `import_to_dbs` が「中央が authoritative」として
その サイドカーを捨て、**利用者にはエラーもトーストも出ないまま編集が消える**
(`b8cb3ce5`)。

保存を worker へ出すと**成否が後から返る**ので、同期版が持っていた
「書けたときだけミラーを書く」という順序がそのままでは成り立たない。補正レイヤーでは
判断を 1 か所 (`App::apply_local_adjust_write_completion`) に集約して保った:

| 結果 | サイドカーミラー | トースト | 画面 |
| --- | --- | --- | --- |
| `Committed` | **worker が書いた文書**を写す | なし | そのまま |
| `Unavailable` / `Failed` | 書かない | 出す | そのまま (やり直せる) |

**古い generation の完了も同じように処理する。**完了は key ごとに順に届くので、
受理された古い完了を「新しい要求が控えているから」と捨てると、その新しい要求が
失敗したときに**正本には古い内容があるのに sidecar には何も無い**状態で止まる。
記録を畳むのは最新の完了だけにする (古い完了で畳むと、後から届く最新の完了が
ミラー先を失う)。

非同期化で新しく必要になった点が 3 つある。**同じ形の保存を非同期にするときは
どれも要る**:

1. **ミラー先の座標は積む時点で固定する。**完了が返る頃には一覧 idx が別のページを
   指し得るので、そのとき解決し直すと無関係なページへ書く
   (`with_sidecar_coords_mut` がこの用途)。idx 依存の後続処理は
   `page_path_key(idx)` が同じ key を返すときだけ走らせる。
2. **別所有者から同 DB を変える前に、先行 producer の完了を採用する。**製本ページの
   key 付け替えは §1.272 で UI の直接書き込みから製本 worker へ移したが、FS 後に
   旧 key の保存が届くと別画像の情報を作り直してしまうため、FS 前の静止が必要。
   **共通の `rename_migration_writers_busy` に新しい producer も足すこと**。
   UI frame の「終わるまで始めない」形を使い、未回収の完了とそこから続く保存・記録も
   「終わっていない」に数える。受理済み完了を捨てたり、保存関数を拒否して静止扱いにしない。
3. **終了経路で在庫を書き切ってからサイドカーを flush する。**正本は worker が
   drain-on-shutdown で書き切るので編集自体は消えないが、飛ばすとサイドカー
   (フォルダ移動時の復元源) だけが古くなる。

### 5.6 タスクトレイ常駐 + インデクサ throttle / pause (v0.9)

「ビューワ特性上、使い終わったらアプリを閉じる」 → notify-rs が止まり、次回起動時に
初回スキャンが必要になる問題への対策。ウィンドウの `[×]` でプロセス終了する代わりに
タスクトレイへ格納し、notify-rs を継続走行させる。

- **エントリポイント**: `src/tray.rs` (常駐スレッド) + `src/tray_integration.rs` (App メソッド)
- **スレッドとアイコンの寿命 (§1.1442)**: `sync_tray_with_settings` は最初の ON に controller を作り、
  OFF/ON 後も同じ controller・Menu・イベント handler を使う。UI が置く最新値を 50ms pump で読み、
  アイコンの作成・破棄と表示の差分だけを適用する。試験用の Open/Quit だけを bounded channel の
  `try_send` で渡し、プロセス終了時は shutdown flag と join で終える。登録失敗は worker の終端とし、
  ON の間は警告と窓の復帰を行う。失敗後の再 ON では警告を出し、再登録にはプロセス再起動が必要。
  詳細は [§1.1442 の設計](tray-once-1442-plan.md)。
- **単一インスタンス保証**: `src/single_instance.rs` の `Global\mImageViewerInstance_v1`。
  `installer/launcher_swap.iss` の `SignalAppShutdown` は shutdown event があれば立て、
  mutex が消えるまで最大 5 秒待つ。
  §1.1425 では launcher と core が `crates/browser-view-ipc/src/instance.rs` の共通判定を使う。
  mutex が無ければ Absent、mutex と activate event があれば Running、mutex だけなら Exiting。
  Exiting は 50 ms ごとに再判定し、10 秒で知らせて終了する。core は二重起動の guard を即座に
  破棄し、Absent になれば mutex を取り直す。競合に負けた場合も同じ期限内で再判定する。
  core は既存 mutex を検出済みなので probe 失敗を Running とし、理由を起動診断に記録して既存の転送経路へ進む。
  launcher・core とも待機した場合は、期限切れも含め待機時間を `instance_wait_ms` に一度記録する。
  `App::on_exit` の最初で stop event を立て、待ち受けは stop を最優先 (次に activate、shutdown)
  として activate / shutdown event を閉じる。join と stop handle の解放は従来どおり App の破棄時、
  mutex の解放は main の最後。詳細は [終了中の再起動計画](exit-relaunch-1425-plan.md)。
- **Windows の終了 (§1.1448)**: `gui_diagnostics_admitted` の条件を満たす GUI 起動だけで
  `SetProcessShutdownParameters(0x300, 0)` を呼び、専用窓を始める。確定した終了通知は
  診断 writer に印を渡してから `process_names().shutdown_event` を新しいハンドルで開き、
  `SetEvent` 後に閉じる。既存の `shutdown_requested` → `WM_CLOSE` の道で終了する (K1・K5)。
  通常ログの初期化前に生じた通知・起動失敗は起動診断ログへ記録する。
  `on_exit_inner` は従来の書き込み元の締め、mIV Sound の窓の位置の取り込み、Remote 配信停止、
  DSP の新規受付停止を行い、再生位置・設定・編集・sidecar を保存する。その後 DSP の停止開始から
  2 秒の期限で既存処理の終了を待ち、静止した場合に mIV Sound の最終取得と VST3 の状態・窓位置取得、
  変更時の設定再保存、mIV Sound の最終取得の待機を行う。詳細は [終了の設計](session-end-1448-plan.md)。
- **ウィンドウ hide/show**: `App::maybe_intercept_close` が `viewport().close_requested()`
  を検出して `ViewportCommand::CancelClose` に差し替え、Win32 `ShowWindow(SW_HIDE)`
  で隠す。`ViewportCommand::Visible(false)` は eframe/winit の `App::update` を止め、
  トレイメニューから復帰できなくなるため使わない。トレイメニュー「開く」や
  トレイアイコン左クリックはトレイスレッド側から `ShowWindow(SW_SHOW)` +
  `SetForegroundWindow` を直接呼ぶ。
- **インデクサ throttle**: `hide_to_tray` から `IndexerManager::set_io_throttled(true)`。
  `GlobalIoSemaphore` の実効 permit を 1 に絞るため、ユーザーが選んだ速度プロファイル
  (Low/Medium/High) に関係なく常駐中は 1 permit 相当になる。`show_from_tray` で解除。
- **インデクサ pause (オプトイン)**: `sync_tray_activity` が常駐 ON・窓非表示・
  `pause_indexer_while_minimized = true` のときだけ `ActivityGate` を pause にし、tooltip も合わせる。
  トレイメニューのクリック時は即座に反映し、`poll_tray_events` は通知の有無によらず毎回、
  最新の設定・窓の状態へ合わせる。常駐 OFF の間も通知は drain し、一時停止の設定は書き戻さない。
  既存の `wait_until_idle` は paused 中ループブロックし、解除されると通常動作に戻る。
  **cancel は paused を貫通** させる (アプリ終了時に supervisor スレッドが固まらないため)。
- **media / viewport hide**: `hide_to_tray` は transport を変更せず、mounted `fs_cache`、active detached
  bundle、全 ParkedLive bundle、source-swap pending の native output へ FIFO の
  `SetWindowVisible(false)` を送る。presenter は typed `WindowHostState::Hidden` と consume-and-hold へ入り、
  decoder channel を drain して最新 frame を保持する。close を横取りした `App::update` は早期 return せず、
  active fullscreen/F12 と passive/ParkedLive viewport を同じ ID で登録したうえで `Visible(false)` にする。
  これにより egui host HWND とその WS_CHILD presenter を teardown しない。単体音楽は presenter 無しで同じ
  transport を継続し、元から paused / EOF ならその intent も維持する。
- **resident media wake の背圧**: hidden root HWND は通常 repaint で `App::update` を起こせないため、
  再生 intent / 連続 EOF 遷移中だけ tray thread が 50ms pump から posted `WM_PAINT` を送る。
  `resident_media_wake_pending` の false→true claim に成功した 1 件だけを許し、`App::update` 入口の
  ack まで次を投函しない。可視化・wake 不要化では pending を reset し、`PostMessageW` 失敗時は
  claim を戻して失敗状態への遷移時だけログを出す。
- **GPU リソース**: `App::release_gpu_resources` は media entry、稼働中 decoder/presenter lease、DComp/swap
  chain、最新 frame を保持する一方、mounted context の非 media `TextureHandle` と cache 所有の D3D11VA
  frames ref、idle shared output slot、video processor cache を解放する。detached session は既存 keepalive policy
  どおり active viewer cache も保持する。不可視中も decode は full rate で続くため CPU/GPU/電力コストを負う。
  VST3 bridge / plugin chain は停止しない。
- **media restore**: `sync_after_restore(ctx)` は retained viewport と visual presenter を Visible へ戻し、
  hold した最新 frame を present して既存 focus grace / focus restore を再適用する。Play / Pause / seek / recreate
  は送らない。復帰時の外部フォルダ変更と main-focus consumer は既存の detached / switching 述語を共有し、
  running / paused / EOF context と typed placement completion を閉じない。
- **UI heartbeat watchdog**: `App::update` は SW_HIDE 中に止まるため、`hide_to_tray` で
  watchdog を suspended にし、復帰時に resume する。これにより正常なトレイ常駐を
  `panic.log` の `UI THREAD HANG suspected` として記録し続けない。detached viewer
  session が開いている場合は、別 viewport / native presenter の event pump を継続するため
  heartbeat を suspend しない。

設計上の注意:
- notify-rs の crossbeam-channel (unbounded) は paused 中も受信し続けるので、溜まった
  イベントは復帰時にスパイク的に処理される (OS 側の `ReadDirectoryChangesW` リングバッファ
  overflow リスクは notify-rs が即ドレインするので増えない)。
- throttle 有効化で既存 permit holder は revoke しない (drop まで維持)。hide 直後に 1 permit
  分の処理が残るが、通常は数百 ms で収まる。
- トレイ常駐中の `quit_requested` は `[×]` 乗っ取りロジックを貫通させるため、先に立ててから
  `ViewportCommand::Close` を送る。

---

## 5.6 親コンテナ代表サムネピン (folder thumb pin) の UI スレッド経路

`folder_thumb_pins.db` のアクセスは **UI スレッド同期**で行うが、各操作は cheap な
single-row I/O に収めてあるため `cargo run --perf-log` でも hitches を起こさない。

| 操作 | スレッド | 頻度 | 内容 |
| --- | --- | --- | --- |
| `lookup_many` | UI (load_folder 内) | フォルダロード 1 回ごと | 親コンテナ N 件分のピンを 500 件 chunked IN クエリで一括取得し `App::folder_pin_map: HashMap` に格納。N=数百でも `<5ms` |
| `set` / `remove` | UI (アドレスバー 📌 / 右クリックメニュー) | ユーザー操作 1 回ごと | single-row INSERT/DELETE。`folder_thumb_pin_dirty = true` を立てるだけで再ロードは別経路 |
| `apply_folder_thumb_pin` の `pin_map.get(&key)` | UI (`make_load_request`) | 親コンテナアイテム 1 つにつき 1 回 | DB ヒットなし (HashMap lookup のみ)。pin source 解決時に **追加で 1 回 `std::fs::metadata`** (target ファイル) を取る点だけ注意 — Folder pin source でサブフォルダを再帰探索する場合は worker thread 側の `resolve_folder_thumb_image` に委譲する |
| `seed_folder_video_pin_thumbs` | UI (load_folder 内) | フォルダロード 1 回ごと | folder_pin_map の Video pin だけ走査 → `video_pins.db` lookup → 保存先 catalog の鍵1件と stamp・bytes・cover を比較 → 差分があるときだけ single-row UPSERT。書いた／消した行を控えにも反映。時間と追加読み件数を計測 |

**再ロードトリガ**: 書き換え反映は `App::consume_folder_thumb_pin_dirty` が
`folder_thumb_pin_dirty` を take して `load_folder` を呼ぶ。これは `App::update` の
`render_address_bar` 直後 (= fullscreen でないとき) と `close_fullscreen` の両方から
拾うので、UI クリックの 1 フレーム後にグリッドへ反映される (egui の auto repaint と
連動)。fullscreen 中は load_folder が close_fullscreen を呼ぶため、抜けるまで dirty を
保留する (Codex Phase D P2 指摘の対応)。

手動 pin が固定の Image / ZipEntry / PdfPage leaf へ解決された場合、親用
`LoadRequest` に leaf の canonical `edit_preview_key` も載せる。ZIP/PDF の親要求は
page size を持たないため、編集 preview 保存 worker が container size を別記録し、
thumbnail worker が `LoadRequest.path` を stat して container mtime + size で検証する。
UI thread に archive 列挙・追加 stat・edit preview DB lookup は置かない。Saved /
Invalidated 通知は per-context の `thumb_edit_preview_keys` を使い、直接ページと同じ leaf を
固定している親セルをまとめて evict / reload する。

**Codex Phase D P2 (drill-down dead pin) 対応**: `archive_source_override.is_some()`
(= RAR/7z/LZH の変換キャッシュ ZIP を drill-down 中) では UI 経路の `compute_folder_pin_
button_state` / `render_folder_pin_menu_entry` が `None`/false を返してエントリ自体を
出さない。キャッシュ ZIP に書いてもユーザーに到達しないため。

## 5.7 コレクション read lease

コレクション Grid、管理画面の catalog/snapshot、コレクション内移動、番号・前後操作の
catalog 待ちは `CollectionReadLease` を共通の要求所有者にする。lease は
`Dormant / Active / Paused / Terminal` の排他的状態で、request ID、
50 ms → 200 ms → 1 秒の admission backoff、phase、path-free の perf 相関情報を保持する。
同じ論理要求の `Starting`、`Busy`、revision 前進、再 prepare は clone が同じ内部状態を共有し、
描画頻度が高くても `next_poll_at` より前には actor request/worker を再生成しない。

進行中に watch が新しい revision を知らせた場合は同じ lease のまま必要 revision だけを
前進させる。同 revision の通知は coalesced demand を作らない。実エラー等で終端した後の
strictly newer revision と利用者の明示的な再試行は、別の論理 demand として新しい lease を持つ。
経過時間だけでは要求を終端せず、明示取消、owner の置換、context / surface / revision の不一致、
実エラー・切断・削除、shutdown の各境界だけが採用権を退役させる。表示済み catalog/snapshot、
履歴、actor の寿命は UI の要求所有と分離する。50 ms → 200 ms → 1 秒の backoff は
`RequestNeeded` の再 admission にだけ使い、受理済み actor/worker と runtime の完了 event は従来の
50 ms 間隔で観測する。UI の待機を理由に actor を `Failed` に変えたり、二つ目の actor を起動したりしない。

PDF パスワード入力だけは `Paused` へ移り、active-time 計測を進めず revision watch の wakeup は
専用の cancellation-owned thread が UI repaint を通知する。送信時は同じ request ID で `Active` へ
戻り、取消時は terminal にして既存のナビゲーションロック解放境界へ集約する。hide/tray と通常の
I/O 待ちは pause しない。DB 読取後の `AwaitingOuter` / manual continuation は read lease の
actor/worker 完了観測とは別の継続状態である。

通常の close-to-tray は close を受けたフレームの poll より前に、sidecar、Smart Folder、
SavedGroup、rename journal recovery の実表示モーダル所有を確認する。所有中は `CancelClose` だけを
送り、後半で terminal になっても同じフレームではメイン window を格納しない。明示的な tray Quit と
installer shutdown はこの遮断を迂回して通常終了する。

---

## 6. 参考 (実測値)

`docs/archive/performance-refactoring/bench-scroll-report.md` に詳細あり。要点:

- キャッシュヒット時のサムネ読み込み: 2〜3 ms/枚
- PDF レンダリング: 5 ワーカー並列 (うち 1 を Critical 予約) で Cold 1441ms → 10ms (2 枚目以降)
- JPEG デコード: turbojpeg + DCT scale (1/8〜1/1) でサムネ用 5-30MB カメラ JPEG を 2.5-6× 高速化 ([docs/dct-scale-plan.md](dct-scale-plan.md))。128MB 超は image crate / WIC にフォールバック
- キャンセル遅延: 最大 1 枚デコード分 (数百 ms)

---

## ループアニメーションのworker・lease・終了所有 (§1.1094)

UIは一つのセッションphaseを進め、workerの終端を非待機pollする。Loading・派生・MaskJobPending・Exportingの各jobには取消と終端があり、UIはjoin/sleepで待たない。ReadingはAI leaseを持たず、Loading/被写体/書き出しはUIで受付を確定した時点で活動leaseを取り、workerの終端まで保持する。領域分割は非AIなのでleaseを取らない。

- 素材: UIで開く時1件の編集snapshotを捕捉し、共通export_materialのworkerでPDF認証のresolve・注釈準備・出力許可・RAW/decode・合成・縮小・hashを行う。snapshotの既存同期読み込みは§1.177の制限で、追加のDB/I/OをUIへ持ち込まない。
- 派生: immutableなdoc全体のsnapshotをworkerで評価し、freezeはdoc.freezeがある場合だけ評価要求に含める。revision/世代の一致した結果を採用する。source/派生textureのupload枠は出力frame番号で共有し、再passで複数枚を載せない。viewerのfs_upload_backlogとは独立する。
- 筆/面: strokeはbefore/workと独立previewを持ち、UIでは円/線分のdirty矩形だけ編集・評価・uploadする。各層のpending previewはその層の新revision適用まで保持する。確定後の拡張/ぼかし/場は派生worker、バケツ/囲み/多角形/1px処理は補正レイヤーと同じ同期処理。gradient/vectorのドラッグは輪郭のみ更新する。
- 被写体/領域: MaskJobPendingがkind/job/対象/編集状態/leaseを所有する。キャンセルは取消を立てて終端を待ち、同時到着の成功も捨ててEditingへ戻る。正常採用は1 Undo、呼吸プリセットのsubject完了はExtendPresetにより追加時の1手へ含める。
- 色と光/粒子: 既存uniformと評価済みmaskだけを使う。きらめきはGPUで素材を読み、粒子はタイル/寿命/世代をWGSLで評価するため、新しい場・textureを派生workerへ足さない。

ConfirmClearFixedはConfirmResetと同じ採用後の編集状態を所有し、確認中も既存の派生poll・状態/通知帯・自動保存・close経路へ乗る。確認を開く/やめる操作は文書を変えず、削除確定の1回だけadoptし、自動保存対象とする。

AppのLoopAnimDraftWriterはセッションより長く生き、Save/Delete/Readを1本の列で処理する。同じ鍵の待ち命令は最新だけ、Readは待ち内容を優先して検査付きJSON境界を通す。ROOTのrepaint contextは起動時の引渡しで設定する。採用前は保存せず、採用後の確定変更から1.5秒かcloseでenqueueする。process ownerがrun_native後に書き切ってjoinし、UI側close/on_exit/DropはDB I/Oやjoinをしない。保存失敗はログと1回の通知で扱う。

ExportingはEditingと型付きOperationを所有する。UI側のexporting::Operationがallocation_bytes（描画先・readback bufferの予約量）を所有し、Session::vram_bytesが会計に含める。workerへ渡すLoopAnimExportRequestはfrozen doc/gpu・設定・device/queue等を持つが、予約量は持たない。受付で取得したAI活動leaseはArcでOperationとworker closureが共有し、workerはGPU/DB処理終了まで、UI側は終端回収まで保持する。offscreen描画→並行数1の共通anim_export→公開→recipe保存を1jobで行う。進捗と終端はDepthExportEvent<LoopAnimExportOutcome>の1channel、公開後の取消でPublishedをCancelledへ戻さない。通常/Remote tailともpoll_loop_anim_export→apply_loop_anim_export_outcomeを通り、索引失効を適用してから解放する。session/tailの未回収Exportingも書き手busyに含める。

Remote取得時はstroke確定・job取消・最終保存enqueueの後、未完了jobとGPU資源を1つのloop_anim_tailへ移す。全終端までleaseとVramSubsystem::LoopAnimationの会計を維持し、その間は再受付しない。App-global logicがRemote barrier前にpollする。通常終了では取消後に受信口を手放し、workerが独立に持つleaseとprocess ownerが終端/joinを担当する。

LoopAnimIndexは世代付きworkerで出力鍵を読み、通常/tailの書き出し終端を回収した後に失効を読み直す。失敗は以前の鍵集合を保ちログ/通知で扱う。新規/Reopenとも改名移行の待ち/実行中はRead前に受付を断る。Reopenはrecipeだけを読み、work_sizeを維持し、素材採用後にだけ元画像のdraftを置き換える。

[正本](sns-animation-tool-plan.md) §5/§6/§8/§10/§11/§13、[段B記録](sns-animation-tool-stage-b-implementation.md)、[段C記録](sns-animation-tool-stage-c-implementation.md)、[段D記録](sns-animation-tool-stage-d-implementation.md)を参照。A〜Dの関連検証と独立レビューの完了は統括報告に基づく。見た目の利用者確認は別に扱う。

## 7. パフォーマンス計装 (perf.rs)

「キー入力 → 画面表示」レイテンシを後から解析するための構造化イベントログ。
`logger.rs` (人間可読) と `perf.rs` (JSON Lines) はmemory facade。process内の一つの
`log-writer` が両ファイルのopen・write・flush・rotation・retentionを所有する。producerは
時刻・OS tidを自身で採取し、既存crossbeamの有界channelへ一度だけtry_sendする。
producer／writer間の共有Mutexは置かず、通常の受付競合では捨てない（実機確認後の利用者決定、2026-10-09）。
上限は262,144件／本文128MiB／1件1MiBで、発行予約・未処理batchも書込み完了まで会計に含む。
容量上限／oversizeはdrop-new。登録・cohort選択・cutoff・closeは一つのatomic所有者で確定し、
barrierを跨ぐ発行を拒否せず、終了はclose前に登録済みの発行も排出する。
`records_dropped` はsink／理由／差分・累計・発生時刻幅をwriterから直接保存する。
通常logは各到着batchを直ちにwrite・flush、perfだけdirty時250ms周期。`logger::flush` /
`perf::flush` はcoalesced非blocking要求であり、保存完了の保証ではない。

診断ZIPはAppの `ExportOwner` が一要求だけ所有し、workerが要求印・完了barrier・固定prefix
snapshotを取得してから圧縮する。過去のdropはmanifestと画面で証拠不完全を知らせ保存できる。
今回の要求印drop／barrier timeout／必須snapshot読取り失敗は作成失敗。UIはsubmit/pollのみ。

perf session.startはqueueから独立した初期化metadataとして先頭に保存。解析は同session・nonceの
`drain_checkpoint`、coverage、watermark、sink status、既知の欠落数、ACKのfile identity／byte offsetを
照合する。idle-health / hitches / scroll / startupは証明不明または欠落ありでCannotJudge／exit 2。
通常終了はruntime cleanup・startup terminal公開後に、一般writerとstartup writer合計2秒で待つ。
panic.log／UI watchdogは直接writeを維持し、startupとRemoteの独立ownerは統合しない。
詳細: [§1.356設計・決定](async-log-writer-plan.md)、[idle health](idle-health-check.md)。

### 7.1 有効化

- **CLI 引数**: `mimageviewer.exe --perf-log` を付けたときのみ ON
- **無効時のコスト**: `perf::is_enabled()` の Atomic 1 回読みのみで `perf::event` は即 return
- **出力先**: `%APPDATA%\mimageviewer\logs\v2\perf_events.jsonl`。起動時と 1 GiB を超える行の書き込み前に、単一 writer が close して世代交代する。現在 + `.1` / `.2` の 3 世代、合計最大約 3 GiB。起動時に旧 `.3` / `.4` を削除。実行中の新世代は `perf/rotated` 行で始まり、通常イベント・slow_io・checkpoint を途中で切らない。soak の明示出力先は従来どおり世代交代しない。詳細は [writer 設計 §15](async-log-writer-plan.md#15-性能ログの容量上限と3世代保持-11061)。

### 7.2 `input_seq` の伝搬規約

`App` が `input_seq: u64` を持ち、**ユーザー入力イベント発生時のみ** `bump_input_seq()` で +1 する。
フレーム境界では増えない。0 は「相関なし」として予約。

| 発火箇所 | 種別 | 備考 |
| --- | --- | --- |
| `ui_fullscreen.rs::render_fullscreen_viewport` | `fs_key` / `fs_wheel` / `fs_close_*` | nav_delta / wheel_nav / close が確定した直後 |
| `app.rs::handle_keyboard` | `grid_key` | カーソルキーで selected が変わった時 |
| `app.rs::process_scroll` | `grid_wheel` / `grid_cols` | スクロールオフセットまたは列数が変わった時 |
| `app.rs::open_fullscreen` | `fs_open` | フルスクリーン遷移 |

**ワーカーへの伝搬**: UI スレッドは enqueue 時点の `input_seq` をタスク構造体にコピーする。

- `thumb_loader::LoadRequest.input_seq` — サムネイルワーカー用
- フルスクリーン非同期ロード: `start_fs_load` が `perf_seq` をクロージャにムーブする
- AI アップスケール / 色調補正ジョブ: 同様にクロージャへ
- PDF ワーカー IPC は seq=0 (プロセス間相関は現状非対応)

### 7.3 イベント構造

```json
{"t":12.345,"tid":5,"cat":"fs","kind":"paint","key":"C:\\a.jpg","seq":42,"idx":3}
```

主なカテゴリ:

- `input`  — ユーザー入力 (seq が振られる唯一のカテゴリ)
- `frame`  — 毎フレーム begin。`n` はフレーム番号
- `fs`     — フルスクリーン画像: `load_begin` / `decode_begin` / `decode_end` / `ready` / `paint`。`final_effect_worker` は `worker_ms` に加えて `colorize_check_ms` / `colorize_apply_ms`、各補正段、`clamp_ms` / `load_texture_ms`、`colorize_applied`、方式・設定スケール・長辺換算後の実効スケール、`prefetch` / `complete` を記録する。完成済み final composite を drop 後 30 秒以内に同じ key で再生成した場合は `final_effect_recompute` に `idx` / `age_ms` / `drop_reason` / 窓内・累計件数を記録し、窓内 8 件超では 30 秒に 1 回だけ通常ログへ警告する。先読み admission の拒否は `final_effect_prefetch_blocked` に `idx` / `reason` (`not_in_keep_set` または `over_low_watermark`) / `loaded_texels` / `low_watermark` を記録する。同じ idx・理由は 1 秒に 1 回へ間引き、理由変更時は即時記録する
- `thumb`  — サムネイル: `enqueue` / `pick` / `skip` / `decode_begin` / `decode_end` / `ready`。アイドル高画質化の最終判定は `idle_upgrade_enqueue` / `idle_upgrade_ineligible` に `key` / `idx` / `items_gen` を載せ、同一状態の反復を検出できるようにする
- `pdf`    — PDF ワーカー IPC: `pool_send` / `pool_recv` / `enumerate_send`。render 成功時の
  `pool_recv` は `worker_open_ms`（cache miss の `load_pdf_from_file`）、`worker_page_ms`
  （page 取得・content 解析・寸法取得）、`worker_render_ms`（`render_with_config` のみ）、
  `doc_reused` を持つ。cache hit では `doc_reused=true` かつ `worker_open_ms=0`
- `ai`     — AI: `upscale_begin` / `upscale_tile` / `upscale_end` / `denoise_*` / `job_start` / `job_ready`
- `ui`     — UI フレーム: `tail_repaint` / `slow_frame_breakdown` / `pre_grid_breakdown`。
  `pre_grid_breakdown` は `n` / `total_ms` と、検索・お気に入り・タグ・ファセット・遅延状態・
  下部情報・フォルダペイン・選択 overlay・scroll routing・stack reconcile の各 `*_ms` を持つ
- `log` — 共用 logger の `slow_io`（wait / hold が50 ms以上のときのみ）と `diagnostic_dropped`。
  writerのwrite/flushとholder snapshotを有界メモリキューに記録し、`io_owner=writer`を付ける。
  後続perf書込で再帰なしに排出する。`ui.other_worker_polls_breakdown` と
  `thumb.load_phases` の追加区間も含む詳細・入れ子・時刻の読み方は
  [UI応答性の計装一覧](ui-responsiveness.md#恒久的に使える計装) を参照。
- `folder_pane` — 左フォルダツリーペイン: `scan_subfolders` (子ディレクトリ列挙の ms / 件数 / cancel)

### 7.4 解析

`scripts/analyze_perf.py` で集計。主要サブコマンド:

```bash
python scripts/analyze_perf.py <path>/perf_events.jsonl summary   # 件数/カテゴリ breakdown
python scripts/analyze_perf.py <path>/perf_events.jsonl latency   # seq → ready/paint ms
python scripts/analyze_perf.py <path>/perf_events.jsonl priority  # 優先度違反検出
python scripts/analyze_perf.py <path>/perf_events.jsonl thumbs    # decode 時間分布
python scripts/analyze_perf.py <path>/perf_events.jsonl colorize  # カラー化の解像度・方式別時間
python scripts/analyze_perf.py <path>/perf_events.jsonl pre-grid  # グリッド直前の要素別時間
python scripts/analyze_perf.py <path>/perf_events.jsonl collection # session/request_id 単位の collection read lease
python scripts/analyze_perf.py <path>/perf_events.jsonl dump 42   # 特定 seq の全イベント
python scripts/analyze_perf.py <path>/perf_events.jsonl timeline  # ガントチャート (matplotlib)
python scripts/analyze_perf.py <path>/perf_events.jsonl idle-health --start-t 10 --end-t 25
```

`collection` は明示 session 内の request ID だけを相関キーにし、owner と、付与後の
context/surface generation の整合を確認する。旧 collection event は段別時間、outcome、未相関数を
集計するだけで UUID や時刻から結び付けない。途中ログ、未知の終端、未完了要求は成功または固着と
断定せず、確定した要求だけを active/wall の p50/p95/max に含める。

### 7.5 アイドル健全性

`idle-health` は静止区間の `frame.begin` 件数、`ui.tail_repaint` reason の継続時間、同一
thumbnail work の反復を検査し、閾値超過で exit 1 を返す。アプリが正常に sleep すると
区間内 event が 0 件になるため、wall time はプロセス外から `--start-t` / `--end-t` で渡す。
空区間は既定では窓ずれとして失敗し、外部 sampler が perf log の `session.start.pid` と測定対象
PID・process creation・測定末尾までの同nonce checkpointとdrop zeroを確認した場合だけ
`--allow-sleeping-window` で明示的に許可する。保存未完了／証拠不完全はexit 2。
CPU time とログ増加量も含むリリース前手順は
[idle-health-check.md](idle-health-check.md) を参照する。

### 7.6 新ワーカー追加時のテンプレ

1. ワーカーに渡すタスク構造体に `input_seq: u64` フィールドを追加
2. UI スレッドの enqueue 箇所で `req.input_seq = self.input_seq` を設定
3. UI 側で `perf::event("<cat>", "enqueue", key, self.input_seq, &[...])` を emit
4. ワーカー側で `perf::event("<cat>", "begin"/"end", key, req.input_seq, &[...])` を emit
5. Ready 遷移 (texture upload 完了) で `perf::event("<cat>", "ready", ...)` を emit
6. `docs/async-architecture.md` のこの表にエントリを追加

### §1.337 再生成功からの EffeTune 自動表示

EngineActor の PlaybackStart が NewSource／UserPlay／ContinuousAdvance を所有し、Playing 確定時に
共有 GuiGate の5要因 atomic projection と viewer binding を採取する。normalize／seek／DSP／loop は内部継続である。
App は不適格な通知も消費し、現行 source／start ID／viewer を検査して既存 controller の Armed/Spent と
Loading／host-control queue へ合流する。AutoVideo permit は成功時 revision を host GUI 表示直前まで保持する。
設定OFF・root hide・全画面・最小化・Remote は各正本の境界で公開し、復帰でも古い permit は再利用しない。
成功した手動表示も古い AutoVideo を失効させる。自動表示は非アクティブとし、既存 Manual と表示済み窓の
visibility lifecycle、worker 数、owner=0 を維持する。

## §1.242 G2B 本の構成worker（未リリース）

`book_composition::BookCompositionService`はprocess所有の単一SQLite writer。
front handleはPrepare/Save/Remove/root rename/purge/page移行をFIFOへ送るだけで、I/Oやjoinをしない。
読み取りはimmutable Arc snapshotとscope token。viewerのAccepted recordはcontext bundle/snapshotへ所属し、
Prepare receiverはそのcontextだけが回収する。Remote SessionHandleは同じserviceのread経路を登録する。
構成serviceの通知drain/retained readは`eframe::App::update`の描画pass後、早期returnの外で処理する。
mounted `ContextAsyncOwner::BookCompositionRead`はPreparingだけでなくAutomatic/Acceptedのscopeも照合し、
専用fullscreenでも初回open・本切替・同scope更新の読取を開始する。
Prepare応答は採用直前のscope tokenと一致した時だけAccepted/Blockedへ移す。不一致なら最新Prepareへ
置換し、Preparingのまま既存context pollへ残す。変更通知を先に消化しても旧応答を採用しない。
Preparing中は既存pending workerと同じ50ms遅延repaintをROOTへ予約する。rootは退避contextの完了も
回収するため、専用viewportや一覧が静止していても利用者入力に依存しない。採用時は一度repaintし、
Accepted/Blockedの同token読取は起床を予約しない。新しいpending fieldやworker側UI ownerは作らない。
既存maintenance workerはEPUB→spread_shift→book_compositionの順でquiesceし、DB接続を解放してから共通rename/import/restore/cleanupを行う。
lease終了時のwriter再読込が実変更scopeだけを公開する。UI側でmaintenance待ちやDB/FS読取を追加しない。
終了時はcomposition writerをjoinしてから、保持されたcontent-identity recorderを所有するshift ownerを終了し、捕捉済みEdit観測を落とさない。
まれな失敗はログ＋通知。未知/破損は利用者作成recordを保持して書込停止し、新DBのmigration/recreate/自動retryを作らない。
B2の編集結果はsession専用workerで生成し、未送信draftは最新にまとめる。結果generationが最新のときだけ保存可能。
組生成には通常builderを使い、UI側にはI/Oと別pairing実装を置かない。
製本/一括出力の構成資格は実Sourceを受け付けるworkerで確定する。
出力runだけのarchive identity/scope索引を一回準備し、その後に最新service snapshot/tokenでhiddenを判定する。
別窓のimmutable raw treeと物理sourceを区別し、hiddenの変更は索引再利用時も最新値を使う。


### G4 editorの非同期owner（next-book、2026-10-11）

`CompositionEditorOperations`の単一ownerはcontext/scope/requestを相関し、
そのcontextの`CompositionEditorState`だけがPreparing/Editing/Saving/Reloadingを保持する。
sessionのLocal phase確認とowner/ticketの採用は既存lifecycle mutex内の短い受付で行う。
prepareのsource列挙、保存前fingerprint照合、writerの応答待ちは専用workerが担い、UI側はchannelを収穫する。
長い操作をmodalにすることで、別open/history/context切替や複数draftとのsupersessionを作らない。

Remote取得/窓closeが後から来ても、すでに送信したsave ticketの受取ownerはprocess側へ残す。
その一回の終端を既存Remote close barrierへ含め、draft dropだけで完了を捨てない。
metadata preview/import/exportとGeneric改名maintenanceも、同じticketの完了・採用まで開始を待つ。
previewには既存WaitingForWritersの型付き待ち先を使い、追加のpending ownerやUI待機を作らない。
G4Fは2026-10-12の利用者決定で切り離し。folder sidecar v1 restoreは構成maintenanceを使わず、開始条件を変更しない。
DB成功後のreloadは保存済みrecordを使用する。reload失敗の再操作は利用者へ案内し、DB成功を巻き戻さない。
捕捉した編集元のresume intentは保存完了ownerだけが一回記録し、兄弟/退避のreloadはresumeを追加記録しない。

`EditorThumbnails`はeditorのsource/policyを固定した独立worker。一回の可視要求は24件まで、
request/result channelは有界で、UIからの送信は非blocking。decode/回転DB読取はworkerで行い、
結果とtextureはeditorにだけ返す。policy除外・Missingはdecodeせず、editor closeでcancel/dropする。
元ページを表示するために、通常viewerのthumbnail queueをresetしたりhidden許可を書き換えたりしない。
viewのページ名/状態/unitの投影はdraft変更時に更新し、静止中のUI frameではcacheを読む。
詳細な受入条件・未実施の確認は[本の構成計画 G4](book-composition-plan.md)に記録する。

### master統合時の変換stateの格納（2026-10-14）

書庫／EPUB変換の既存stateは`Option<Box<State>>`で格納する。両側の機能追加を統合した
`App`のサイズが既存上限を超えたため、開始時の一回のallocationへ寄せる。
poll、context退避／復帰、変換終端は同じBoxを移し、owner、modal、receiver、lease、
取消・Dropの境界は変更しない。新しいpending stateや受付の排他は追加しない。
Appサイズ上限と通常stackでのcapture回帰を維持し、poll／context移譲のallocation保持も検査する。

### 書庫変換のモーダルと viewer context（§1.1078 段1・§1.1065）

`service_mounted_document_open_dialogs` は mounted context の書庫変換・EPUB 変換・
PDF password の窓を描く（§1.1259）。別ウィンドウの loading shell /
holdover / backstop / 本文で同じ入口を使い、書庫の描画先は既存の
`archive_convert_dialog_viewport()` に任せる。書庫は App に一つであり、
`ContextAsyncOwner` には登録しない。worker の結果回収は ROOT の
`service_archive_convert` に一回だけ残し、mounted 描画からは回収しない。

App 全体で一つの `ArchiveConvertState` が scan / password retry / conversion の worker と token を所有する。
completion は採用先の viewer context と受理済み要求を持ち、ROOT service はその所有 context で検査・採用・終端を行う。
独立 Collection は `PreparedCollectionPhysicalNavigation` の source・世代・sequence・revision・採用権限を最後まで運ぶ。
主一覧の投影で独立窓の stamp を検査せず、既存の最終採用検査は維持する。
backing の Direct / Cached / Converted も型で運び、Direct / Cached の列挙待ちを新しい modal にしない。
確認・password などの前面化も所有者へ配送し、独立窓の応答待ちで main をトレイや最小化から復帰させない。

`archive_convert_dialog_visible()` を開く操作の共通 admission に加え、可視の走査・確認・パスワード・変換・エラー中は新しい開く操作を拒む。
確認省略時や直読み判定中の非表示 Scanning は門の外で、既存の入口別の queue / 拒否 / 置換を保つ。
可視相を生成・遷移する前に、同じ UI service で所有者と先に受理された未解決の競合候補を照合する。
満たさなければ同じ要求の非表示待機相に留め、候補の受理・拒否の終端後に再判定する。時間待ちや再開 queue は作らない。
これにより、書庫完了が activation resolver を待ち、resolver が modal の解除を待つ循環を作らない。
snapshot 範囲外の activation の拒否は先行書庫を取消さない。

別 context の受理済み継続は request / context の照合 → 既存 modal と変換枠の保護 → 副作用の順。
変換や PDF の password など新しい modal が要る継続は、枠を取れなければ旧表示を保って拒否終端へ進む。
新しい modal が不要なら所有 context に採用する。`MainListRequestStage::Continuation` 単独を受理の証明にしない。
Smart の再読込・DFS・root/history prepare は grid wrapper を通らず変換の共通開始処理へ入るので、
Smart transition の置換による archive 取消より前にも同じ所有保護を適用する。
slideshow timer・連続 scroll・動画 / 音声 EOF も、新しく開く先を探す時点では新規受付である。
共通の門を holdover・sequence・EOF 消費・旧 resolver の破棄より前に確認し、拒否を別経路への fallback にしない。
slideshow timer・連続 scroll・進捗 ring の再描画予約も同じ門で止め、期限や表示は保持する。
可視書庫 modal の終端、password 再走査などの非表示相への遷移では、ROOT を一回起こし、既存の実 viewer 更新で期限を再評価する。
待つための timer や新しい pending は持たない。
描画 holdover を既に取得した snapshot helper caller の拒否は、既存 §1.913 の終端（holdover / lock の解放と再生中の通常期限の再設定）へ通す。
これは拒否された試行の終了であり、門の前で止めた timer の期限維持とは別の所有境界である。
hidden Book の permission / index 完了は、照合済み所有者の型付き証明を運ぶ継続として扱う。
独立 Collection が確認・password・error の応答待ちに入るときは、準備済み owner の採用権限を残し、
全画面復帰・slideshow・累積送りの権限を退役させる。確認を省略して変換へ進む場合の予約は保持する。
root delivery が欠ける Prepared owner は、独立・main staged・outer のどの採用でも履歴・表示の変更前に拒否し、panic にしない。

成功・取消・失敗画面の close・所有窓の close・Remote の終端は state を take してから completion に配送する。
通常の viewer presentation だけを閉じる場合は、同じ context の復帰予約（移管済み Collection の slideshow・累積送りも含む）だけを退役し、
worker と一覧採用の権限を保つ。実際の owner context / window の破棄では state 全体を取消す。
Collection は typed terminal で presentation 終了と要求取消を選び、content teardown 自体は要求を取り消さない。
close 用の slideshow 停止は timer / playback だけを終え、移管済み archive owner の一覧採用を保持する。
staged owner の stale 判定は completion の context と投影 context の一致を先に確認し、兄弟の履歴では判定しない。
新規 open / bookmark / gamepad / DFS の拒否は受付境界から logger と perf の `nav/document_open_modal_refused` に
入口・理由・操作側 context を記録する。modal の read-only 照会や timer の各 pass では出さず、拒否された要求の待機状態は作らない。
lock と復帰予約の解放は所有 context だけに作用する。Remote は閲覧を開く completion を取消し、SiblingZip の出力は継続する。
起動引数・二重起動の新しい要求は modal 解除後の最後1件保留を使い、MCP の開く要求は拒否で返す。
サムネイル等の背景読み取りと兄弟の再生は継続する。段1では設定の既定 `Ask` を変えない。
全入口・取消の相・戻り先は [設計 §8](archive-auto-cache-1078-plan.md#8-段-1-の実装前入口監査-2026-12-14) に記録する。

### 変換再開予約の所有と照会（§1.1067 r2、2026-12-13）

全画面再開を持つ変換は、EPUB の viewer-bundle 所有予約と書庫の context ID 付き予約を
`App::conversion_deferred_fullscreen_reopen` から借用して照会する。
nav / holdover の待機と viewer 生存はこの同じ所有の事実を使い、予約のコピーや寿命フラグを持たない。
成功時だけ変換 owner が列挙 owner へ移譲し、取消・true close は元の予約を消費する。
裸の変換画面の存在は全画面待機を意味しない。調査と未実行の回帰は `boundary-advance-1023-plan.md` §1.1067。


## 紙めくりD3-4(a)の配送観測（2026-10-18）

CPU worker/pending/permit/予約の所有はD3-2のまま。早期serviceは受信・検証・通常採用を続け、
非共有の新規投機GPU登録だけROOT最終outputへ移す。ON/pagedのLegacyPrefetchも同じ枠を使う。
既存frame ownerのpass観測と単調活動を使い、待機queueを増やさない。
TextureDelivery observerは既存queue提出後・renderer lock外・free前の診断だけを通知する。
通常UI/入力/permissionへの再入、追加submit、GPU完了ticketはない。詳細は[紙めくり計画](page-turn-animation-plan.md) §27.17.15を参照。

§1.405ではNext CPUの実予約拒否時だけ、BudgetState.units最大2 unitのmetadata snapshotからownerを特定する。
mutex外で`with_viewer_context_ref`/`with_viewer_context_state`によりparkedも訪問し、未昇格PreviousのCpuReady/
未受信channelを破棄する。一時値までdrop後、元Next/keyを再照合して一度だけ再試行する。
Current/Next共有素材・DisplayPrepared・legacy・Unknown・held/receipt/batchは保護し、実計算中のpermit/予約は終了まで保持する。
park単独では取消しない。最新callbackは位置別結果を一体で置換し、Previous Nativeは全削除規則の除去ゼロを検査する。
新しいqueue/ready latch/全頁・全registry走査や同期I/Oは追加しない。詳細と検証状況は[計画 §27.17.21](page-turn-animation-plan.md)。

## ブラウザ連携の登録 worker（§1.818 段階7）

`App::browser_integration` が単一の状態所有者。準備・登録・解除・保存先の検証／変更・フォルダ picker・フォルダを開く処理は worker に置き、UI は try_recv と snapshot の描画だけを行う。
root の既存 process-global poll 区間で完了を回収するので、環境設定を閉じた後や fullscreen の early return でも結果を落とさない。処理中の追加要求は拒否し、再試行・rollback・待ち行列は作らない。
登録の結果を live Settings へ採用してから別 worker で2項目を永続化する。この間も同じ owner の処理中状態を保つ。全体設定の古い snapshot は保存しない。設定ファイルから取り込んだ新規2項目も、OK 時に同じ owner を通す（既存の他項目の適用は維持）。
まれな失敗はログと通知で割り切る。保存失敗でも登録を巻き戻さず、通常の設定・画像・使用中の世代を破棄しない。

通常のプロセス終了は root lifecycle の他の owner と同じ継続へ接続する。登録 owner が
消費した `RootCloseIntent` を一つ保持し、登録を更新し得る準備・登録・解除・保存先操作・部分保存の終端まで
CancelClose して、live Settings の採用と保存後に共通の root 終了へ一度だけ戻す。
worker 完了済みでも root 未回収なら待機対象で、Quit を後の普通の Close で格下げしない。
トレイ退避は登録を待たず従来どおり行う。描画しない LogicOnly も同じ receipt poll を行う。
最終 `on_exit_inner` は迂回経路への fence として既発行 worker の結果を回収し、live へ採用してから
従来の全体保存へ進む。ここでは新しい登録・部分保存・再試行は始めない。
準備の `PreparationEffect::ReadOnly` / `MayUpdateRegistration` は worker 発行時の設定から確定する。
OFF の読み取り準備は終了継続を保持せず、最終 fence でも receiver を捨てて待たない。
復元モーダルが拒否した普通の Close は root の境界で継続を渡さず、後で再発行しない。
最終 fence は ChooseFolder の picker も受け取り得る。受付迂回と picker の組み合わせは
まれな終了の割り切り対象とし、新たな取消・回復の仕組みは追加しない。

## ブラウザ表示 pipe と一回の中継処理（§1.818 段階5〜6）

`ActivationListener` が browser listener と stop event を所有し、接続・読取・書込・応答後の EOF 待ちを
同じ stop で解除する。listener は次の待受を確保してから peer worker へ接続を移す。
`PeerWorkers` は応答後に EOF を待つ接続も含め最大4件を所有し、満杯なら新しい接続を切断する。
再試行・待ち行列は足さない。応答直後の切断で未読応答を捨てず、停止時は全 peer を解除・join する。
pipe の DACL は既存の current-user 制限を使い、portable / data-dir 別の名前空間も既存 single-instance 規則に合わせる。

listener は受信時点で Remote 所有と受信順を `ActivationOpenPath::received` に捕捉し、
`BrowserOverlay` の表示意図を同じ activation channel へ渡す。App の受理は既存 owner が後で判断する。
中継 exe は GUI とは別プロセスで保存・MOTW・launcher 終了待ちを行う。
成功応答の範囲は受け渡しまでで、App の採用完了を待つ channel は作らない。
ブラウザ拡張側の取得・中断状態は拡張の責務であり、本節の worker で代行しない。
拡張は別ブランチで実装済み・このブランチには未統合で、ストアは未公開。
§1.1417 の Windows 起動登録は App から 1 本の専用 worker に確認・変更・解除を順に送り、完了時に実際の登録値とエラーを ROOT へ返す。UI の同期レジストリ I/O・終了時 join は行わない。

## フォルダ改名の古い行の退避 (§1.1246、検証待ち)

[設計](rename-stale-folder-plan.md) の段1・2をファイルと共有する。Folderの確認後、変更先と重なるgeneric_pendingの実行中/待ちjobがあればRenamePhase::WaitingForMigrationで毎フレーム見直す。比較はドライブ・大小文字を省き、元と先の双方の上下を対象にする。Collectionだけの段とboot retryは待たない。RenamePendingは待つ間も元先のパスを保持し、追加の受け付け規則を変えない。既存FIFOの開始条件にrename_pendingを足さないため、待ち合いは作らない。

待ち終わってからメモリと控えの材料を取得する。DB・台帳・控えの読み込みは既存parking worker、本管理では既存の構造操作workerに置く。workerが返した控えはUIだけが改名/保存し、Folderの古い配下の読み込み済み控えは保存前に外す。本管理は実FS失敗でもparking結果を運び、動画等の引き継ぎより先に採用する。journal、再試行、追加の待機threadは増やさない。

## 本のページの元の場所への移動 (§1.1345)

既存 `DriveJumpPending` に本のページからの要求を載せる。受付時に履歴の出発点を捕捉し、worker が
`book_page_origin.db` の1行と元のファイル・書庫・親フォルダの有無を読む。UI はファイル・DB を読まず、
既存の一覧操作・本の構造操作の停止と置換・取消の境界を共用する。
コレクションでは既存 `JumpToPhysicalFolder` の worker が走査前に元の有無を調べる。
不在の採用にも既存の origin の現行性を確認し、共通のダイアログへパスだけを渡す。
まれな失敗はログと案内のみ。再試行や回復の仕組みは追加しない。
書庫・文書の選択は `RestoreList` の一時的な要求に含め、本の構成・PDF の確定を待って一度だけ終える。
詳細と未実施の検証は [設計書 §11](book-page-origin-plan.md#11-段階-23-の実装の記録)。
