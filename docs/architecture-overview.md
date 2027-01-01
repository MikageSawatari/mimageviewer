# アーキテクチャ概観

## 空き時間の用意

App の所有者は共通のファイル一覧を使い、サムネイルキャッシュ・AI タグ・AI 説明文の保存先へ種類ごとの処理を行う。画面は種類ごとの Remaining と最新の計数を参照し、一覧を持つ場所の状態は書き手が管理する。容量見積もりと削除案内のための一覧の読み取りは worker で行う。AI タグ・AI 説明文の削除案内は削除件数を数える既存 worker が作成済みの確定キーで調べる。モデルの有無は画面を開いた時と取得・削除の通知後の裏の照会で active.json の有無を確認し、照合結果は所有者から読む。

## 製本ページの元の場所 (§1.1345 段階 1〜3、実装済み・検証待ち)

`book_page_origin` がデータフォルダの `book_page_origin.db` と `PageOrigin` を所有する。
`BookAppendPage` は追加素材と `BookPageOrigin` を組にし、すべての追加入口が記録・本ページからのコピー・
記録なしを明示する。追加 worker は各ページの作成前に古い行の削除と記録を同一 transaction で行い、
変換 cache ZIP の元書庫への解決も worker 内で行う。DB は最初の記録まで作らない。
記録の失敗は追加を止めず、専用の集計で完了通知に一度だけ添える。

`rename_key_migration::STORES` の 1 行で本ページの改名・並べ替え・コピー/移動・削除・追加取り消しと
孤児整理へ参加する。`KeepDrive`・`Follow`・`OptionalInLegacySchema` とし、本ページのコピーは行うが、
内容一致の復元は行わない。設定・メタ情報の持ち運びにも含めない。
Shell の改名直前に移行先が無かった時だけ、未着手の job が元の場所の表を移行元優先で置き換える。
この印は未着手のまま通常終了した時は保存して次回へ運び、generic の worker を始める時に外す。
ほかの表・既存の移行先・開始後に持ち越した job・変換キャッシュの組は従来の移行先優先を保つ。
本のページからの移動は `DriveJump` が worker で記録の1行と元の有無を解決し、受付済みの移動の continuation として開く。
書庫の選択は `StartupListIntent::RestoreList` が運び、保存する設定の型は変えない。
元のファイルの不在はコレクションと共通の `ui_dialogs::origin_missing` へ渡し、一覧を維持する。
書庫・文書を開けたがページが無い場合は、開いた一覧の上に同じダイアログを出す。
段階 2・3 のテストとレビューの結果は対象のコミットと一緒に §11・§9.5 に書く。実機確認は未実施。名前の変更と追加の競合を断る §3.2 (b) は利用者決定の範囲で実装済み。
段階 1 のテストとレビューは [設計書 §10](book-page-origin-plan.md#10-段階-1-の実装の記録)、段階 2・3 は [§11](book-page-origin-plan.md#11-段階-23-の実装の記録) を参照。

## マニュアルの場所を探す窓 (§1.1124 段 A、検証待ち)

`crates/help-index` が HTML の切り出し・別名照合・静的型・BM25 を共有する。
HTML の依存は feature `build` だけ。本体と MCP の build.rs が同じ生成器を呼び、
マニュアルのディレクトリを監視する。本体だけが別名 JSON を照合し、MCP は空の別名を渡す。
MCP の AND 検索・取得の規則は維持する。評価用 JSON は `export-help-index` が切り出し結果から直接出す。

App の `help_ask` が root のモーダルと session の寿命を所有する。検索表は初回の session thread で作り、
OnceLock に保持する。Configure/Ready は一度、質問は一つずつ。閉じると共通 WorkerLifetime に終了を要求し、
送信口、その後 Remote LocalModalLease を落とす。UI は join しない。
受付済みの開く処理がある間は開かず、表示中は共通モーダルと文書オープンの両判定で新規受付を止める。
履歴・設定・DB は追加しない。

段 B の実装 (検証待ち) では、App が作成中・作成予約・パック変更を先に確認し、該当しない窓だけ
既存 VlmSetup の GPU 判定とモデル走査を始める。結果は poll_vlm_setup から HelpPreparation に渡す。
session thread が ChatWorkerClient と text-only の `--chat-serve` を所有し、検索語、検索、抜粋、
JSON の答え、引用検証を直列に行う。指示文と組み立ては `help_ask_chat.rs` に集約する。
入力超過・生成上限・JSON の不正はその質問だけ段 A に戻す。通信・相関・時間切れ・fatal は
client を終了し、その窓を段 A に固定する。DirectML のセッションには触れない。

## 持ち込みアップスケールの登録表 (§1.1073 段3、実装済み・検証待ち)

`ai::user_upscale_registry` が持ち込み ONNX の登録情報と管理ファイルの寿命を担う。
`models/user-upscale/registry.json` は設定 DB と独立した schema 1 の正本で、モデルは
`models/user-upscale/<id>/model.onnx`、検査中の写しは `staging/` へ置く。
設定の書き出しは登録表やモデル本体を含めず、ページ・標準・プリセット・枠に残る `user:<id>` だけを保存する。
別PCの未登録ID・論理削除済みIDは保存値を保持した正常な no-op と注記にする。再登録で旧参照は戻らない。

App 共通の `UpscaleSelectionOwner` は取得状態・枠・持ち込みの部分を独立して更新し、一つの不変 snapshot へ合成する。
起動後の worker が登録表全体の検証と掃除を行う間、持ち込みを参照する要求だけが Preparing として鍵の確定を待つ。
読めない登録表は原本とファイルを保持して変更を止め、通知する。削除済み/孤児の掃除には進まない。
管理は単一のモーダルで、コピー・検査・保存を worker に置き、追加・名前の変更・削除をその場で確定する。
既存の環境設定の下書きや OK/キャンセルには戻さない。

`UpscaleModelRef::{Builtin, User}` を要求・解決結果・準備済みモデル・セッション鍵/lease/LRU・結果情報・
Remote の選択肢/結果照合・前回実行診断で共有し、`ModelKind` の固定表は保つ。
持ち込みは高画質のみ、通常拡大の本体 DirectML/CPU と同じ常駐の組で使い、TRT IPC・自動選択・動画には渡さない。
追加・名前/メモ変更では AI 結果を破棄せず、削除だけ既存の全 context 失効と世代照合に乗せる。
論理削除しても旧 snapshot の受付済み処理はファイルを使える。ファイルは次回起動の公開前に worker が消す。
登録検査は信頼できる配布元のモデルの互換性を対象にし、別プロセス隔離やメモリ/実行時間の上限は設けない。
詳細は [モデル登録設計 §6.5.1](upscale-model-registry-plan.md)、未実施の Rust・UI スナップショットと
runner の引き継ぎは [段3実装記録](user-upscale-model-stage3-implementation.md) を参照。

## AI 着色 (§1.1020)

`ai::sana_colorize` が編集直後の輝度入力の内容アドレス、5 項目のタグ、決定的な Sana v1 サンプラー、alpha と規則 1 の輝度を保ち、明部の暗化を最大 64 階調・暗部の明化を最大 16 階調許す色差合成を持つ (段 I)。
App の process 共通 holder はモデルごとに独立した `SanaColorizeService` を持つ。Sana の単一 worker は 5 つの動的寸法 DirectML セッションを専有し、既存の `ModelSessions` の LRU には入れない。
V6 の `light_v6` runner は導入済みかつ DisplayProbe の結果が確定した後に構築し、DirectML / CPU をプロセス中は固定する。
V6 色差と RGB は同じ推論 key を使い、`compose_ai` の合成種別で出力を分ける。受付・priority owner・失敗通知・セッション寿命はモデルごと、App の finish 上限は共通。
専用の `light_v6_colorize_addon` は固定パックの検証・snapshot・次回起動時の削除を所有する。4 方式のパネルと、対象モデルを持つ単一の取得画面へ接続済み。
受付・revision・待ち行列・相乗りを同じ所有者で確定し、終端結果は ticket が保持する。結果の再利用は 64 件のメモリ LRU と
`cache/ai-colorize/` の可逆 WebP (上限 1 GiB) で行う。既存キャッシュ全削除の I/O worker はこの保存結果も削除する。
全削除と保存・容量退去は共通の I/O mutex で直列化し、走査・退去中に外部で消えたファイルだけを飛ばして続ける。
`sana_colorize_addon` が追加モデルの不変 snapshot と起動時確認・取得後の全 hash 検証・次回起動時の削除を所有する。

`app/sana_colorize` は共有サービスの受付を導出し、context 所有の final entry と既存 pending map で着色の仕上げを進める。
セッションは worker が最後の推論終了または着色有効・Ready の表示単位の変化から固定 60 秒、依頼も書き出し lease も無ければ解放し、全画面の開閉には依存しない。
`complete` と着色の終端を分け、遅れたページは他の最終段を済ませた白黒を描き、表示中の仕上げ完了時だけフェードする。
旧カラー保持・画素出力の終端待ち・代役とパノラマの画素同一性もこの状態を使う。導入画面・補正パネル・設定への接続を持つ。
`DisplayAdjust` の書き出し・編集コピー・実体化・本への追加は worker で受付の確定と着色を待ち、操作全体のモデルごとの lease (最大 1 個ずつ) がセッションを保持する。未使用モデルや、実体化済みファイルの cache hit で合成を省略するだけの操作では取得しない。推論結果 cache の hit で合成する経路はこの例外に含めない。
App の logic service は描画が止まっていても導入完了と受付を進め、Remote barrier は受付停止後の待ち件数と活動 lease を数える。
Remote 自体は AI 着色を行わず保存値を保持する。設計・実装記録と検証状況は [Sana 計画](ai-colorize-1020-plan.md)・[V6 と 4 方式の計画](ai-colorize-v6-plan.md)、配布物の作成は
[Sana 作成ツール](../tools/sana_colorize_model/README.md)・[V6 作成ツール](../tools/light_v6_model/README.md) を参照。

## 動画アップスケールの失敗・復号・作業データの所有 (§1.984 / §1.1001)

`video::upscale::paths` が manifest のファイル名による作業フォルダの所有判定を一元化する。
完了・中止・明示削除と開始前／登録前の worker が同じ判定を使い、内容の同一性検査とは分ける。
登録画面は出力の存在・所有競合を含む preflight の snapshot だけを読む。
`SequentialVideoInput` は、最初の JPEG の SOF の高さと開始時のコンテナの高さを比べて補完の資格を一度だけ決める。
フレームのインターレースの印は使わず、読取不能・高さ不明・2フィールドの入力では補完しない。
直前のプログレッシブ MJPEG を `av_frame_ref` で保持し、内蔵 `mjpeg` の
先頭成功後の送信 `InvalidData` だけを1枚の複製へ変える。実行内の補完枚数を通知し、永続項目は足さない。
AI 初期化を含む失敗の文言は既存の `failure_detail` に残す。
別の元動画を実行中で出力先が同じ場合、削除要求はキューの変更前に拒否する。
詳細と未実行テストの引き継ぎは [動画アップスケール計画 §12](video-upscale-plan-drift-994.md)。

## 未変換 EPUB の表紙 (§1.794)

`epub_cover_thumbnail` は未変換の本の自動タイルと Remote 表紙だけを生成する。
EPUB の選択は変換 worker の `cover`、JPEG/PNG の上限付きデコードは音声と共有の
`embedded_picture`、保存は既存 catalog の `audioart:` 名前空間を使う。
変換済みの PDF 経路・利用者のピンや編集記録は維持する。
[設計・検証待ち](epub-cover-thumbnail-794-plan.md) を参照。

## AI 連携の動画・音声・画像メタ情報 (§1.957、実装済み・検証待ち)

コンテナ辞書の読み取りを `media_tags` へ集約し、再生の右パネルと AI 連携が共有する。
`media_tag_text::FileTagText` はファイル由来の FFmpeg 辞書を生バイトで読む入口で、format・全 stream・全 chapter の値から CP932 の根拠を調べ、歌詞を含む全読み手で同じ判定を使う。
UTF-8 の Latin-1 誤指定の復元と、根拠のあるファイルでの弱い CP932 項目の復元を行い、開いた Input ごとに作って保持・キャッシュしない。
wrapper の未検証 UTF-8 変換を避け、呼び出し元のキー優先順・空白規則は保つ。
全文索引はキー定数だけを共有して文字列の組み立てを維持し、検索の対象は広げない。
`agent_ipc/media.rs::MediaRequest` が要求開始時の cache dir / admission と単一の `CatalogState` を所有し、
既存 agent worker 内で最大 1 接続の catalog 照会・保存を行う。行の鍵はドライブを残した絶対パス。
長さ・寸法・コーデックは details probe と開いた Input から作る関数を共有する。
画像の XMP・横のファイルは要求ごとに上限付きで読み、動画の XMP は埋め込み情報と同じ cache payload に持つ。
`agent_show_sidecars` は既定 OFF・自動転送対象外の独立許可で、snapshot / epoch と即時保存に参加する。
GPS は画像・動画の撮影位置の投影を制御し、横のファイルの許可とは独立する。新しい UI worker・App 状態は作らない。
IPC は版 10 の追加欄で、版 9 の fixture を維持する。実装と未実施の検証は [MCP 設計 §44](mcp-integration-plan.md) を参照。

## AI の GPU・モデルの目安の表示 (§1.951 段2、検証待ち)

`ai::runtime::directml` は既存の選択 OnceLock を表示とセッション作成で共有する。
表示 worker だけが選択済み LUID から D3D12 device を実際に作り、UMA を問い合わせて解放する。
専用・共有メモリは DXGI の選択結果に保持し、UMA 失敗は種類不明として選択・登録経路に影響させない。
直近に成功した DirectML セッション作成の登録経路だけを AtomicI64 に保存し、キャッシュ再利用では更新しない。
`ai::display_probe::DisplayProbe` は process lifetime の OnceLock と AtomicBool を所有し、UI は get のみ。
`ai::backend_display` は既存の primary vendor 判定と ASR の選択を別々の表示 worker で取得する。
`ai::model_footprint` の固定表を、補正パネル・環境設定・追加モデルの取得画面で共有する。
Sana 着色は `directml_adapter_display()` が Unavailable なら受付を Closed(DirectMlUnavailable) にするため、probe の結果を利用可否の判定に使う。V6 着色は Ready / Unavailable を DirectML / CPU の実行先の初回確定に使う。V6 は導入済みで必要なときに logic service から probe を要求し、結果は読み取り専用とする。設計・未確認事項は [GPU 表示計画](ai-model-info-951-plan.md)・[V6 計画](ai-colorize-v6-plan.md) を参照。

## AI の要求経路 (§1.950、検証待ち)

TensorRT worker の要求は `WorkerRequest { seq, command }`、応答は `@miv-trt-resp ` を付けた JSON 行で、
要求の連番を応答へ返す (起動時は 0)。枠のない stdout 行は雑音としてログへ流す。
通信・時間切れ・形式・連番・出力の形の違反と `DeviceLost` は同じ入口で worker を破棄し、
共有メモリを読む前に出力の要素数・容量・要求のタイル契約を検証する。
次の worker は別名の共有メモリを持つ。タイル単位の DirectML 切り替えと連続失敗の上限は維持する。
詳細は [応答ずれ・device 喪失設計](ai-worker-desync-and-device-loss-1125-1126-plan.md)。
エラーを出さずに崩れた出力は、タイルごとの診断の検査と `ai_output_suspect` のログで見分ける (記録だけ)。
詳細は [出力の崩れの計装](ai-output-suspect-1128-plan.md)。

§1.1051: `hq_model_addon` が高画質モデルの固定 hash 契約と組単位のパス解決を持つ。
起動時はモデル展開直後・設定読込み前にメタデータ判定と必要な旧モデルの一度の hash を済ませる。
起動判定は使える/欠落・不一致/検証未完了の3通り。設定読込み後・IPC 開始前に欠落・不一致だけ G3 を保存する。
検証未完了は保存値を保持し、この起動の旧4本を利用不可とし、ログと1回の再検証案内に留める。`ui_dialogs/hq_model_addon` は結果と共通 `ModelAddon` worker の
完了を受け取るだけ。App 共通 logic service が取得を poll し、UI は同期ファイル I/O を行わない。
取得物の index 等の読み取り失敗も検証未完了。App が持つのは受付 bool (使える/検証未完了なら true) と通知だけで、検証未完了では各入口を受け付け取得へ誘導せず、モデルの解決は None とする。
`ModelManager` は各 worker / CLI の要求時に再解決し、子の起動後に完了した取得も次の LoadModel で使う。
独立した開発 CLI (bench/compare/TRT smoke) は明示 data_dir のときだけ開始時に1回旧モデルを検証できる。GUI の TRT 子は hash・記録作成をしない。

§1.1073 段2では `ai::upscale_slots::UpscaleSelectionOwner` を App 共通に一つ置く。
5枠のかんたん設定、登録表と利用可否を不変の Arc にまとめ、`SelectSlot` の受付・要求鍵・
worker での評価が同じ写しを見る。PDF の選択寸法は描画解像度と分離して保持する。
環境設定の OK は写しを更新し、既存のサイズ上限変更の経路で全 context の AI 派生キャッシュを捨てる。
Remote は同じ枠を選べ、結果の拡大なしも完了として返す。MCP は枠を読めるが、枠を含む書き込み要求は全体を拒否する。
設定の書き出し・取り込みでは枠を移せる。コンパイル・テスト・実機確認は未実施。

具体モデルごとの `PreparedModel` が解決済みパスと TRT / 本体の経路、本体の `ModelLease` を保持し、共通のタイル処理へ渡す。
App に 1 つの `AiUseTracker` (`src/idle_release.rs` の `UseTracker` の別名) が AI の利用の有無と最後の利用の終わりを持ち、5 分使わないかトレイに入れると、
使っていないモデルと TensorRT worker を専用の thread が外す ([設計](ai-idle-release-1308-plan.md))。
§1.1073 段1では `ai::model_catalog` に通常の拡大5種とDeJPGの性質を集約し、保存文字列を
`UpscaleRequest::{None, Auto, Model, Unknown}` として解釈する。`PreparedModel` が倍率・タイル・
入出力精度も値で保持し、推論中にIDから引き直さない。既存の選択・保存形式・キャッシュ鍵は維持する。
初回の TRT 起動待ちと取り消しは既存 lifecycle owner が担い、UI は待たない。
本体の DirectML は DXGI の性能優先候補をプロセスで一度選ぶ。
白黒漫画モデルは要求の lease で保護し、同じセッション用ロック内の LRU で通常 2 個まで保持する。
§1.952 で同じ所有構造を通常拡大にも広げ、独立した組で既定 3 個まで保持する。環境設定で 1〜5 個に変更でき、
確定時は共有 atomic の更新だけを行い、解放は次の取得・返却へ任せる。TensorRT worker も同じ表を別に数え、LoadModel で上限を受け取る。
自動タグはジョブの受信終了後にタグ付けモデルの外部キャッシュだけを解放する (実装済み、未テスト)。
被写体マスクは共有キャッシュを使わず、runtime の専用ロックで一回の作成・推論・破棄を囲む。
UI のモデルパス更新は推論用ロックを取らず、通常の拡大等は別の sessions ロックで処理できる (§1.952 §3.4、実装済み・未テスト)。
ORT の警告以上は非同期の通常ログへ記録し、ワーカーのログは本体へ転送しない。
受入条件と実機確認は [設計 R4](ai-first-request-950-plan.md)、非同期境界は
[非同期設計](async-architecture.md) を参照。前段の関連 lib 362 件と実 GPU の LUID 照合は設計担当が成功を報告。
今回追加した警告ログ・セッション保持数の変更は、コンパイル・テスト・実測とも未実施。

## 白黒漫画モデル (§1.925)

`mangajanai_addon` はApp共通の追加モデルownerで、確認中・導入済み・未導入・削除予約の不変Snapshotを公開する。
`ai::upscale_selection` が画素なしの受付とworkerでの具体化を持つ。UIはSnapshotと結果情報だけを読み、I/O・パス確認・画素走査をしない。
`ui_mangajanai` は共通の選択部品・モデルと注記・クレジット、`ui_dialogs::mangajanai_addon::MangaSetup` は取得画面と開いたowner contextを持つ。
取得画面の所有は選択要求の保留ではない。導入後の自動適用はせず、もう一度選ぶ。
描画先は既存 `depth_dialog_owner_surface` の導出を共用し、独立viewerのmodal保護も深度モデルと同じ入口を使う。
既存のviewport生成・切替・context mount・採用条件は変えない。詳細は [設計 §11](mangajanai-925-plan.md#11-実装の記録)。

Windows のボタン入力は vendor egui-winit のプロセス共通時計・wndproc 呼出単位の証跡から egui の `EdgeTime` へ運ぶ。
egui・一覧・ツリーは両端の入力時刻が分かる組だけ実入力の間隔を使い、処理待ちをクリックの時間へ混ぜない ([設計 §16](fullscreen-double-click-close-plan.md))。

## マスクの自動検出（§1.914 段 2、実装・検証状況は §23）

同梱 YuNet と利用者が置く Ultralytics detect / segment の ONNX を、消しゴム・隠蔽加工・補正レイヤーの共通ダイアログから使う。
`ai::detector_catalog` は `<data_dir>\detectors\` の直下ファイルと 1 階層の `model.onnx`、任意の json を読む。
一覧は App 共通の単一 owner に持ち、viewer context の bundle には入れない。専用 worker がランタイム準備を待ち、
CPU・最適化なしの一時 Session でメタデータと入出力を読む。この Session は外部モデルの cache に入れない。
App の `Box<MaskDetectState>` が共通の一覧と投影中の `Box<MaskDetectContextState>` を持つ。
後者の待ち・設定窓・2 ツールの session だけを bundle と交換し、一覧は動かさない。保存する設定も
`Settings.mask_detect` の Box に置き、App に増える inline は x64 で計 16 バイトとする。
検出の待ちは viewer context ごとに 1 つだけ置き、`MaskDetectRequest` が開始時の対象・世代・画素を所有する。
要求は使う検出器のパス・サイズ・更新時刻・形式・分類・閾値・入力サイズも複製し、一覧の再読込では変えない。
`app/mask_detect.rs` の worker は選んだ検出器を順に実行し、BYO は要求のファイル identity を確認してから
`AiRuntime` の外部モデル経路（DirectML / CPU、FIFO 最大 2 件、TensorRT なし）で推論する。
UI は対象の一致を確かめ、箱の図形と輪郭パッチを各ツールの既存の Undo・保存・cache 失効経路へ 1 操作として渡す。
補正レイヤーは `PageEditOwner` と開始時の文書も照合する。表示の合成順とマスクの永続データ形式は変えない。
ダイアログは embedded を含む fullscreen の closure だけで描き、ROOT との二重描画を避ける。
詳細と未実施の検証は [自動検出計画 §5〜§7・§9・§23](auto-conceal-detection-plan.md) を参照。

## 操作のスクリプト（§1.363 段1〜5・§17・§1.927 段1）

§1.945 の入れ物の評価は `app/container_rating.rs` のキー付き状態で保持し、viewer context の bundle と交換する。
メイン・前面独立 viewer の poll が読み取り worker を起こす。snapshot は session と一致するキーの確定値だけを読み、DB に到達しない。
取得・置換・fork・停止の契約は [実装記録 §20](operation-script-plan.md#20-入れ物全体の評価を読む-19452026-12-03) に記録する (第2段は未検証)。

`operation_script` がサンドボックス、状態の写し、スロット・戻り値の解釈、操作の許可表と並びの検査を持つ。
§17.2/17.3では画像の3D・スライドショーを手動の種別Aへ追加し、キーの各処理位置に残す純粋判定と
既存トグル本体を共有する。新しい非同期ownerは作らない。6つの状態追加は入力面と再生器に応じたメモリ値だけ。
App共通の `OperationScriptLoader` は、無効／読み込み中／使える／失敗を一つの値で保持し、viewer contextのbundleには含めない。
段5と§17.5ではloader所有の遅延起動する単一FIFO workerへ、Load / Open / Reset / AI読み取り / AI書き込みを受け付け順に投入する。
Loadは欠落時の雛形作成・本文読み込み・コンパイル・`slots()` 評価、Openは欠落時の作成とエディタ起動、
Resetは既定本文への安全な置き換えを担う。Resetの後に投入したLoadが古い本文を読む競合を除く。
ROOTは読み込み状態に関係なく受け口を毎フレームdrainする。通常のLoadは現在のLoading世代だけ採用する。
AI書き込みは受付時に状態・世代を変えず、OFF以外では現世代を捕捉する。照合・コンパイル・slots評価・置き換えが
成功した本文だけを別の結果種別AiWriteで同じ受け口へ返し、現世代かつReady / Failedなら採用する。
Loading中の受付は先行Load結果の後に届く。拒否・失敗はloaderへ結果を送らず、状態も採用本文も変えない。
後のReload / OFF / 再ONは世代を進め、古いAiWriteの採用を失効させる。OFF中は保存だけで有効化時のLoadが読む。
OFFは世代を進め、workerと受け口を保持する。Open/Reset失敗は全状態でログと通知にする。
UIはI/O・完了待ち・終了joinをせず、loader破棄で送り口を閉じる。受理済み要求は処理後に終わるが、プロセス終了時の完了は保証しない。
コンパイル済みの値はヒープに保持し、`rhai/sync` によりASTをworkerから渡す。
環境設定のOperationScriptページは、下書きの有効化と初回確認をOKで一緒に確定する唯一の書き手。
ファイルボタンは即時投入し、再読み込みだけは確定済みenabledで可否を決める。状態はメモリからページへ写し、
スロットの番号・label・関数名とon_eventの有無を示す。labelはここ及び右クリックのみで、操作カスタマイズ名は固定。
設定転送・AI設定変更はこの2設定を対象外とする。
段2aでは `app::operation_script_runtime` が入力面に基づく利用資格・在メモリの状態の写し・同期実行を所有し、
`operation_script_grid` と画像の全画面の共用実行関数へ検査済みの操作を順に渡す。
§18では既存のcontext・runtimeのlinked/purpose・窓のActive・表示先遷移から都度作る
`ScriptViewerPlacement` と起動種別で、メインcontextに結び付いたF12画像窓のスロットだけを許す。
viewer面のイベントはフレーム番号の消費前に止め、並行するメイン一覧の検出を保つ。
App・bundle・detached runtimeの状態は増やさない。描画内要求はpass開始・収集時・実行時の表示先を照合する。
通知は本文長・設定倍率と種類を保ち、発行時にviewerが開いていればviewerへ、閉じた後は一覧へ限定する。
描画面と配送先は分け、スクリプトのviewer通知はnative配送とegui保持を両立する発行時の
`FeedbackToastDelivery::MirrorViewer` を指定する。通常APIの `SurfaceDefault` は変えず、一覧通知はnativeへ渡さない。
対象の型付き識別・チェック集合は呼出し内のローカル値として比較し、後処理の要る結果を既存の呼出し元へ返す。
一覧の全入口と全画面の描画前の入口を接続している。段2bの描画内入口は、スロットと受信時の識別を
所有passローカルの `FsScriptFrame` へ返し、メニューと表示設定の適用後に所有viewportのctxで実行する。
結果は `FsKeyAction::merge_script_action` で既存の移動要求へ合流し、既存dispatcherで1回処理する。
Closedは既に終了した結果としてdispatcherを通さず、Rebasedは番号だけ取り直す。
保留wheelの適用順は維持し、保留と同じフレームのスクリプト要求・適用内のスクリプトは通知して拒否する。
段3では `execute_video_key_action` が解決済みKeyActionの動画・音声操作を共有する。
nativeは実行完了の受付可否だけを返し、eguiの動画・音楽は既存の `FsKeyAction` を返す。
nativeのキー・Browserキー・マウス・リングはその場で実行し、音楽表示は描画の所有passの経路を保つ。
native overlayの文字入力は保持済みの入力snapshotで判断し、動画の状態欄はplayerの保持値だけを読む。
通常native動画の右クリックメニューの実行は設計担当の判断で段3から外し、共通モデルと選択後のスロット返却を保持する。
ROOT にフォーカスがある全画面のキーは ROOT の pass で実行する。§1.897 で共有 Context の転送を撤去し、演出中は専用の終了キーを描画前、残りを描画後に同じ ROOT handler で処理する。
描画は `FullscreenViewerPassOutcome` で受付を返し、終了・経路変更・移動の受付時は ROOT の後段を省く。残りの ROOT の押下の排出は update の 1 か所 (テキスト入力・モーダルを除外、離しは保持)。
App/bundle の状態と detached の述語・viewport 配送は変えない。実装・未検証の記録は [設計](page-turn-root-keys-897-plan.md) を参照。
段4では `operation_script_runtime::events` がmain専用のbaseline・ROOT frame番号・rolling実行上限をbundle外で所有する。
一覧ROOT、egui viewerの所有pass、native ROOTでキーより前に1frame1回検出し、利用資格を満たす時だけ評価する。
入れ物は表示項目のtyped identityから導出し、pageは段2bと共用するscalarとstrong composition Arcを比較する。
段2bの要求照合はreader orderを含む従来のO(N)を保つ。イベントは全件検査済みAだけをslotと同じ実行関数へ渡し、
同frameの再snapshotを基準にする。r12の方向/合わせ方は検出側のopenを含む回だけ許し、イベント集合を並び全体の事前検査へ渡す。
段4は47fdcb264で関連253テスト成功（設計担当が実行）、独立実装レビュー3回目でACCEPT。既存release識別計測も実施済み。段5は実装済み。自動検証・独立実装レビュー・設計担当の検収と、event_execute費用の実測・実機は未確認。
r13は再生/ループ/全シーク9操作をイベント不可にし、共用実行の同期保存は利用者の例外決定で保つ。
`script/event_execute`が評価・検査・全操作と同frame取り直しの費用を記録する。後方3種の追加除外と残る動画4操作の監査は計画§16に記す。
詳細は [設計](operation-script-plan.md)。

§1.997の境界読取は`ui_fullscreen/operation_script_page_state.rs`で手動送りと連結描画を分ける。
最後に完了した連結描画の単位位置・端boolは既存の`FullscreenPageLayout`が所有する。
所有者・位置・倍率・viewportなどの軽量な値だけを照合し、ページ側の変更は次の描画で反映する1フレームの遅れを許容する。
記録と読取の追加費用・保持量はページ数によらずO(1)で、`begin/clear`で描画とともに退役する。
Native demandのresident読取、viewer contextやviewportの配送は変更しない。定義と未実施の検証は設計§21.1を参照。

## 魚眼ズームと写真の板の傾け (PlaneView)

- `plane_view.rs`: レンズの設定型、単ページ/slice・左右のページと役割を持つ表示単位anchor、純粋なホイール遷移、魚眼と遠近のCPU参照式、四元数の傾き、パン/レンズ/傾けの排他的なドラッグ所有型。
- `plane_view/spread.rs`: 2D/魚眼/覆う計算共通の値だけの見開き配置、実際の背、支持範囲と固定のQ構成。単ページと見開きの覆う入力・描画時の素材記録はそれぞれenumで1つの所有者に集約する。
- `app/plane_view.rs`: 共通の入口/継続照合、傾けの所有と最初の非ゼロ移動による入場、素材採用、描画snapshot、出力要求、表示所有者交代時のDepth/PlaneView退役。
- `plane_view_wgpu.rs` / `plane_view_wgpu/export.rs`: 共通WGSL、format別pipeline、不変素材、callback別uniform、workerでのoffscreen描画とreadback。
- `gpu_color_copy.rs`: DepthとPlaneView共用のblit/mip生成。context共通の可変素材slotは置かない。
  見開きの左右の写しは縮小せず個別に保持し、組のbind groupはframe snapshotが所有する。
  表示単位のidentity拡張で非表示中のApp/contextまで大きくしないよう、`FsExclusiveView::PlaneView`の既存payloadをBoxに置く。
  contextの退避項目、detachedの述語・viewport・配送・終了経路は増やさない。

状態は既存 `FsExclusiveView` のvariant。detachedの配送とviewportは拡張せず、既存ownerの中で完結する。
キャプチャ/コピー/書き出しの既存workerへ不変snapshotを渡し、GPU待機をUIへ持ち込まない。
[正本と実装記録](fisheye-plane-view-plan.md)を参照。

## ブラウザ閲覧の保存先のページ構成（§1.870）

`browser_view_policy` は保存先の根と実フォルダの走査元情報だけで対象を判定する。
既定の根は `run()` が UI / Remote reader の起動前に一度解決し、判定側は保持値だけを読む。
実フォルダの保存キーは viewer context と snapshot の表示状態に属し、swap / fork で引き継ぐ。
対象のページ構成は読み込み時に NON_BOOK とし、表示操作では保存行とお気に入り既定を変えない。
Remote は検証 worker の実フォルダ情報を内部 queue で運び、UI 保存の振り分け前に断る。
wire と永続形式、detached の述語・viewport・窓の寿命は変更しない。
詳細は [採択設計と実装記録](browser-view-single-page-plan.md)。

## ヘルプの「AI で調べる」（§1.894）

`app/ask_ai` はヘルプのサブメニューを描く間だけ登録検出の結果を `try_recv` で採用し、
5 秒間隔・実行中は重ねない条件で、AI 連携の窓と共通の検出 worker を始める。
`external_links` は型付き `AiAppLink` の固定 URL（新しい会話と Codex の設定）も既存の外部リンク worker で開く。
Web の AI は同じ worker で案内の文をコピーし、共通の App 受信口へ結果を送ってからページを開く。
画像コピーと共有する書き込み手順が、OpenClipboard 後・EmptyClipboard 前に mIV と OS の世代を照合する。
項目は登録済みのアプリの分だけ出し、1 つでもあれば Web の AI と始め方は出さない (利用者の決定)。
関連の自動テストは通過、実行時の挙動は未確認 (サブ PC で確認予定)。
詳細は [設計書](ask-ai-help-plan.md)。

## AI による使い方案内と設定・お気に入りの変更（§1.843）

`crates/mcp-server` はビルド時にマニュアルの本文を埋め込み、`search_help` / `get_help` を
本体への接続なしで処理する。閲覧中の場所・設定値は `agent_ipc` から本体の UI 所有状態を読む。
`agent_show_current_view` / `agent_allow_settings` は既定 OFF で、Read レベル以上と個別のチェックで許可する。
`settings_transfer` の項目表を設定の取得・検査・変更行に共有し、`app/agent_settings` は
`admit_agent_settings_write` で受け付けた後、表示専用の初期化を省いた下書きを共通の確定本体
`commit_preferences_dialog` へ直接渡す。UI は受付つきの `apply_preferences_dialog` を使い、MCP は受付を繰り返さない。
`app/agent_favorite` はフォルダの検査を worker に任せ、ダイアログと共有の `fav_add` の確定処理を通す。
変更の応答は確定前に予算を検査し、通知と「AI による変更」に記録する。AI が外部ツールを起動する経路は持たない。
`operation_customize_agent` は App に依存しない割り当ての投影・検査・bundle 更新を持ち、
`app/agent_operations` は設定と共有する許可・受付を検査して `apply_operation_customize_bundle` へ渡す。
キーとリングの対応表は `ring_shortcut::ring_bindings_for_key_action` を窓と共有する。
画面名・表示名・同時に効く scope は keymap の `OPERATION_SCREENS` 一表で所有し、重なり判定と画面の投影が同じ表を読む。
矢印のヘルプ・保持用の `arrow_action_state_allowed` は表示状態だけを読み、ダイアログ・選択ピッカー・フォーカスの拒否は実入力の所有者側で行う。
シーク一覧の媒体・編集・分析の条件は `fullscreen_seek_overlay_state_allowed` に共有し、通常の受付はこれにダイアログの拒否を加える。
操作の要求内では override 名を一度ずつ解釈する索引を作り、実効キー・変更前後の値・置換位置に共有する。
`agent/get_operations`・`agent/set_operations` は許可検査から応答までの `duration_ms`、`agent/set_operations_commit` は既存確定経路の時間を記録する。
`agent-ipc::bound_page_rows` は設定と操作の単行・ページ合計予算を共通化し、所属を保ったまま大きい行を省く。
IPC 版は 10（§1.957 のメタ情報を追加、直前の版9の凍結fixtureを保持）。`SoundChain` は版9で追加した。スタック用スクリプトの本文は、同じ設定許可の `stack_script` で読み書きする。
本文の取得・検査は agent worker、AI の照合付き書き込みと環境設定の「既定に戻す」「スクリプトを開く」は
`filename_stack_script` の単一 FIFO worker に集約する。ボタンは enqueue だけで、UI は I/O・完了待ち・監視を行わない。
書き込みは本文全体の SHA-256 を照合し、変更行とログには本文を出さず行数だけを残す。
表示中のスタックは再構成せず、開き直し・フォルダ再読込時に新しい本文を使う。
操作スクリプトは同じ設定許可の `operation_script` で本文を読み書きするが、有効化と初回確認は利用者だけが行う。
UIで受付とFIFO投入を一緒に行い、loader所有の列と結果採用規約を使う（上の操作スクリプト節）。
応答のenabled・読み込み状態は受付時点の写しで、返したSHA-256の本文の採用結果ではない。
`sound_effects` は同梱のエフェクト一覧を本体に接続せず返す。`sound_chain` は同じ設定許可で
`agent_ipc/sound_chain` → UIでの受付 → `EffetuneController::submit_sound` → `CaptureQueue` の既存FIFOへ渡す。
hostのGUI threadだけがロック・世代・同じロック内のundo・プリセットの番を所有する。
状態の正本と保存先はmIV Soundの既存状態のまま。本体UIでbridge往復やプリセットI/Oを行わない。
詳細は[設計と区切りごとの検証記録](mcp-guide-settings-plan.md)を参照。

## 3Dスライドショーの準備と提示（§1.771）

`app/depth_view.rs` が描画の素材を `DepthViewState.current_material` へ記録し、同じcontextの
`DepthSettled` と照合して提示・失敗の事実を読む。`depth_parallax.rs` のNext枠は1件だけを所有し、
完了先は既存LRU、途中の要求は送り先 / key / 未取消を照合して現ページへ引き継ぐ。
`app/depth_progress.rs` は既存load / edit / final / AI / depthの実producerをread-onlyで分類し、
未発行や終端を待たない。D3 Nextの有効条件は既存final_prepareへ集約し、独立の生成経路を作らない。
所有描画の可視性を運ぶ `SlideshowTimerPass` で3Dの起算・送りを制御する。詳細は [設計](depth-slideshow-plan.md)。

## ローカル文字起こし（T1 区切り3）

VLM worker と同じ exe の ASR 役割が、whisper.cpp v1.9.5 を llama.cpp の ggml 上で使う。
`ai::worker_transport` / `ai::worker_gpu` が実行ファイル・framing・起動・列挙を共有し、
`ai::asr_worker` と既存の VLM client は独立したプロセスと状態を所有する。
`asr_addon` は共通の `addon::ModelAddon` に ASR の index 契約と保存先を与える。
Appの単一 `TranscriptJob` が受付とRunning/Stoppingを所有し、`transcript_job_worker` が
FFmpegの逐次抽出・ASR pipeの並列送受信・後処理・署名再確認を伴う保存を実行する。
`transcript.db` は1本1行の独立storeで、STORES経由の改名・削除・復元とmetadata転送に参加する。
表示cacheの種類はstore descriptorで宣言し、確定した変更でApp共通の `TranscriptDisplayCache` を消す。
単一readerがDB/署名を読み、世代照合後のArc区間を共通snapshotにまとめる。
native動画の左3タブ、音楽ビューの左2タブは `transcript_panel` の全文折返し一覧を共有し、右には状態1行だけを出す。
本文とjob案内は別に保持し、実再生のapplied trackから別trackを導く。panelのscroll/followは各sessionが所有する。
抽出は自身のInputの `MediaTimeline` でメディア時刻0へそろえ、保存・強調・seekで同じ時刻を使う。
表示側の原点変換や原点待ちは持たず、既存seekの範囲制限を共用する。
MCP・検索は後続。
[計画](local-asr-transcript-plan.md)、[区切り1](local-asr-t1-chunk1-report.md)、
[区切り2](local-asr-t1-chunk2-report.md)、[区切り3](local-asr-t1-chunk3-report.md) を参照。

## 製本した本の管理順（§1.683）

`book_order`が本棚直下の`mimageviewer.book-order.json`を読み、名前順または手動順を解決する。既存の本・設定の保存形式は維持する。`app/book_shelf`はApp共通のroot/選択epoch/表示revision付きsnapshotと型付き読込・保存・未保存phaseを所有し、番号・固定集合・追加先候補を同じrowsから導く。Remoteは共通reader/resolverで保存済み順を読む。順序読取異常は名前順＋書込停止で原本を保持する。閲覧contextのitems・cache・generation・channelは変更しない。[設計と検証](book-order-plan.md)。

## 一覧の永続サムネイルと保存先の所有（§1.668、§1.741）

§1.800 S1 では通常一覧の `cache_map` は全行の写しでなく、保存・seed した行の控え。
Fixed の未ヒットは worker が DB を引き、DB hit を控えに登録しない。合成一覧は準備済みの写しを使い、
★一覧など未準備の合成一覧は従来の UI `load_all` と初期見本探索を維持する。
ドライブ一覧も維持する。PDF/ZIP の親との対応は context 所有の Box を pool 要求へ渡し、
保存後の worker が stamp を照合して親へ写す（[詳細](book-close-lag-800-plan.md#4s-案-s1-の設計-採用r9-の指摘を受けて-r10-で改訂2026-11-17)）。

`thumb_loader/catalog_provider.rs` の `ThumbnailCatalogProvider` はpoolの固定catalogと
`LazyCatalogs` を所有する。共通受付で `RequestCatalog` (Fixed / Parent / CollectionSourceParent)
と `CatalogWork` のadmissionを一つに決め、workerが個別lookup/saveする。
Collection元親と通常親の種類・path・cache dir・admission・RO/RWを区別し、poolごと合計16 slotのLRUを使う。
lookupは既存DBをROで開くだけで、typedな保存targetがpolicy/実測で保存を選んだ後だけRWを開く。
PC Collection rootは§1.668のdrive/UNC保持namespaceとfull-path行を維持し、`collection.db` は変更しない。
寿命は元フォルダ単位で、参照解除では消さない。

§1.741では検索・★・履歴等の `MultiParent` 一覧にあるピンなしの画像・ZIP・PDF/EPUB表紙を、
通常親catalogの通常キー/workerで確定したobserved stampで保存する。メモリは一覧自身の要求キー/要求stampを
使い、メモリhitにはstatを足さない。親DB hitも同じメモリへ戻し、ParentのPDFメタ補完は保存targetのRWを使う。
通常folder/ZIP/PDF内/Collection PhysicalSourceはFixed、folder行/pin/変換書庫/Stack/内部page/集約行は従来の保存先。
音声・動画・Remoteは専用経路を維持する。

Ctrl+G/Ctrl+Rは元一覧のpoolを借りず、`__search_results__` のpool/catalog/cache_mapを所有する。
準備はCurrentかPrepare（置換元identity付き）を一つの契約とし、Everythingのfolder video-pin seedも
検索ownerへcommitする。Readyでidentityを照合し、同じ検索内のrebuildではpoolを作り直さない。
channel/queue/cancelとpool catalogの型は同じviewer contextで移譲・退役し、兄弟contextを失効させない。
旧schema/hash/行は維持し、合成DBの旧行はメモリから読む。コピー/一括移行は行わず、新規生成・idle再生成だけを共有する。
接続/削除familyは [catalog設計](catalog-design.md)、ownerと保存先の契約は [§1.741設計](search-thumb-parent-catalog-plan.md) を参照。

## 前回 GUI 終了の診断と現役AI失敗の通知（§1.482 段A〜D）

`previous_run_diagnostics` は main 所有の終了状態と専用 writer を持ち、通常 GUI の first admission 後だけ開始する。`GuiRunSession` は single-instance guard を最終保存まで保持する。前回資料の読取り・活動中のAI/GPU checkpoint・置換保存・保持整理はworker、UIは不変な許可項目本文を非blockingで受け取る。panicの小sinkは今回参照の保存後に公開し、nativeはrun相関、device-lostは専用atomic latchからworkerで記録する。`ui_previous_run_notice`は本文の表示と明示コピーを担当する。現役DisplayのORT Failedは既存の結果採用/失敗key寿命で一度だけ所有contextへError feedbackを出し、固定分類と数値だけの詳細をhover・明示コピーへ渡す。通常/startupログと終了状態の保存後に、必要な制御エラーのnative通知を行う。設定DBへの項目追加・回復処理はない。採取・保存範囲と制約は [設計](ai-crash-655-investigation.md#確定設計-2026-10-30) を参照。

## 単一起動と終了中の再起動 (§1.1425)

launcher と core は `crates/browser-view-ipc` の `instance` module を共有する。
mutex と activate event の有無で Absent / Running / Exiting を区別し、
終了処理中は 50 ms ごとに再判定する (期限 10 秒)。
launcher は Absent なら元の引数で core を起動し、Running なら既存の転送経路を使う。
`--data-dir` 指定時は core が判定する。core は二重起動の mutex handle を即座に閉じ、
Absent なら同じ期限の中で取り直す。core の probe 失敗は既存 mutex を検出済みなので Running として
既存の転送経路を使い、理由を起動診断に記録する。launcher・core とも待機した場合は、期限切れも含め
待機時間を `instance_wait_ms` に一度記録する。
`App::on_exit` の最初で activate / shutdown の待ち受けに停止を知らせ、待ち受けスレッドが event を閉じる。
mutex は `GuiRunSession` が main の最後まで保持する。
[終了中の再起動計画](exit-relaunch-1425-plan.md)。

## 通常フォルダ・Everything・タグ結果一覧の表示順ナビゲーション (§1.444、§1.682、§1.802)

`app/list_order_navigation` は、main の通常フォルダ一覧、Everything Root、またはタグビューの結果そのものから本を開く受付時の本の行だけを
`ListOrderSnapshot` として凍結する。`ViewerContextBundle` が 1 つの列・取得元 context id・
`Folder` / `Everything { run }` / `Tag { run }` scope を持つ。Everything の run は accepted dataset、
Tag の run は結果一覧を出す実行ごとの番号で、BS による結果再検索でも進む。結果から入ったフォルダ内では列を取り直さない。
現在位置は通常フォルダなら表示中の論理 source、Everything なら `PhysicalChild.logical_source` の完全一致と
現在の場所の所属確認で導く。一覧順の要求だけが移動先行を search origin に載せ、成功採用で検索側の帰路基準を揃える。
Tag は `nav_stack.first()` の根の行との完全一致と、現在の場所がその行自身または Folder 行の配下であることから導く。
降下の上限でも根を残し、成功採用時だけ帰路を移動先の行へ置き換える。結果へ BS で戻ると抜けてきた行を完全なパスで選ぶ。
fork の子には渡さず、promote 後の旧 main は id の照合で使えない。
`FolderNavMode::ListOrder` の行き先選択だけを worker に足し、停止判定・事前走査・採用・本の再表示は
既存のフォルダナビゲーションと共有する。`fullscreen` により Grid / Fullscreen と同じ着地を選び、
既存の `FsListOrderPrev/Next` は Fullscreen のまま。タグの本では Ctrl+↑↓ と Ctrl+PageUp/Down を一覧・全画面とも
この結果順へ向け、結果一覧そのものでは移動しない。結果の根の行が無ければ物理順へ切り替えない。
準備・採用待ち中の追加入力は拒否し、累積しない。[仕様と検証](list-order-book-navigation-plan.md)、
[タグ結果順の受付・帰路](tag-view-result-order-navigation-802-plan.md)。
検索中の場所ジャンプ（§1.688）は対象入口を型付き要求へ揃え、dispatch 時の admission 後、既存の
`ExitTemporaryView` の成功採用境界で検索を終了する。[検索結果ナビゲーション設計](search-result-navigation-682-688-plan.md)。
追補 §9・§10 はツールバーのお気に入り・ピン留め本、アドレス欄の Enter、利用者のフォルダペイン操作も
成功時終了へそろえる。アドレス欄は dispatch 時、ペインは受付時に検索 owner を判定し、内部の pane scan は変更しない。
検索外の経路は維持し、検索中の移動成功後は結果を復元せず、履歴 Back は検索前の場所へ戻る。
追補 §11 は §9・§10 で残した例外を改訂し、メニューバー・キー・リング・ゲームパッド等の全お気に入り入口を
ツールバーと同じ受付・成功時終了へそろえる。メニューバーの本棚も `LocationJumpTarget::BooksRoot` へ渡す。
失敗・取消・stale では結果と選択を保つ。ペインの Enter は検索の有無によらずフォーカス所有に従い、一覧へ漏らさない。
アドレス欄で移れる親もない場合は通知し、存在しない子から既存の親へ移る従来の解決は維持する。
追補 §12 は保存済みの本・コレクションを開く入口も対象にする。追加先・管理順の番号/前後・固定ボタン・管理画面からの
明示 open は、検索中なら移動先の成功採用で検索を終え、失敗・取消・stale は検索結果と選択を保持する。
検索外の既存 open・待機/取消・番号解決・本棚順は維持する。検索結果の行から本やフォルダを開く操作は検索を継続する。
ファイルメニュー/`GlobalOpenFolder` の「フォルダを開く」も、検索中だけ同じ成功時終了へ渡し、検索なしは旧 Direct を維持する。
saved-group は source を `Plain(既存lease)` / `Search(受付時MainListNavigation)` の単一 owner とし、
Search の surface proof/switch sequence を poll・ready・adopt まで照合する。Book は既存 prepared scan、Collection は
既存 History prepare に同じ要求を渡し、既存の成功採用だけが検索を退役する。
検索内の子から明示移動する要求は currentness 用の child route を保ち、成功採用時にだけ履歴記録用の検索前 route を導く。
一致する return origin の保存 route を保ち、保存が空/無い場合だけ元 location の root へ正規化する。
§12.3 改訂1 の所有境界修正では、検索中の `ExitTemporaryView` の成功採用で既存の出発 context 移譲を
検索退役・facet/rows の採用より先に通す。移譲済みの事実は採用内の局所の型で installer へ渡し、
非冪等な移譲を二重に呼ばない。source 履歴は移譲前に捕捉し、移譲後に旧 context の proof を再検証しない。
Collection の採用直前 locked 検査と同じ binding の `NotNeeded`、検索なし/他 purpose の順序は維持する。
App field・bundle field・registry 本体・detached 述語・viewport は変更しない。bundle 所有の Metadata / Everything 等は
移譲先へ保持するが、App 共有の `favsearch` / `tag_view` owner が bundle に無い既存の欠けは今回未対応である。
Smart root の `Direct(Navigation)` の既存順序は変更しない。実装・検証記録とこの範囲の詳細は設計書 §8.14・§12.3 を参照。

## 本のitems生成境界（§1.242 G1）

`app/book_materialization`に既存ZIP階層、PDF/EPUB page row、folder listingの生成を集約する。
source enumeration、policy、raw manifest、cache/lease、既存PreparedPageIdentityIndexとadoptionは
従来のownerを保つ。ZIPは直下ページblockだけがsurface間で一致し、子containerの位置は従来どおり。
B2の`book_composition`はpure record・可視実列resolver・ページ指定編集を提供する。
保存するのは方向・表紙on/off・順序・hidden・ページoverrideだけで、組は通常の共通builderから派生する。
G2 part Bは単一workerの`book_composition.db`、lifecycle、metadata v11転送とread登録を追加する。
G3はraw manifestと保存構成からworkerで共通projectionと回転入力を作る。items・identity index・回転・構成binding・着地・facet列を採用してから提示許可を作る。回転memoのcold時も採用済projectionのページキー別入力を使い、UIでRotationDbを読まない。
G4の`app/book_composition_editor`はprocess共通の操作ownerと送信済みsave ticketを持ち、
draft/phase/viewは一つのViewerContextBundleに所属する。一時mount/兄弟描画ではownerを移さない。
`book_composition/editor`は純粋draft・undo/redo、`ui_composition_editor`はI/Oなしの
virtualized一覧と固定操作行を担当する。source準備/保存前照合は専用worker、thumbnailはeditor寿命の
独立worker/channel/cancelへ分け、背景viewerのitems/cache/queueを変更しない。
結果生成はsession workerが最新generationだけを採用し、編集中のundo/redoを止めない。
main「製本」menuとHUD overflowの入口は同じ開始受付へ通す。後者はキーより前のroot surface受付と
Eのframe-local wheel ownerを使う。保存完了ownerは各窓のreloadと共有resume intentの一回writeを分ける。
送信済保存票は所有窓の退役後もmetadata preview/import/exportとGeneric改名の開始を保護し、
同じ完了ownerの採用後だけmaintenanceへ進む。folder sidecar restoreの従来開始条件は変更しない。
§1.242はnext-bookで開発中、2026-10-13利用者決定の次のrelease向け。G4Fは2026-10-12に切り離し、
画像だけのfolderは構成対象外。folder閲覧・個別編集・sidecar v1は維持する。
画像folderのZIP変換は、process単位の `app/image_folder_zip_operation` が一つのmodalとRemote admission leaseを所有する。
先に受理した保存票・writerの完了を採用してから、既存sidecar/tag resourcesを単一workerへ移す。
`image_folder_zip_job` が既存FIFO/service owner経由で利用者データを複製し、Stored出力をno-clobber公開する。
元folderの補充だけをgeneration/key限定のbounded refreshで採用し、F12起点では元の閲覧を維持する。
一覧を持つ起点だけ親一覧を更新し、可視なZIPを選択する。Collectionは元の画像を指したまま。
親の受付済みpane scan ownerはoperationのParentScanへ移譲し、通常frameと応答を共有しない。
成功scanの実directory判定をprepared adoptionへ渡し、選択/完了票は既存hydration continuationが所有する。
監視reloadはmodal中の既存pendingへ留め、source補充refreshは集約面も含めitem/page keyで対象を決める。
取消・稀な失敗では元データを巻き戻さず、destination公開と複製を止める。詳細は [画像folder→ZIP設計](image-folder-to-zip-plan.md)。
共通model/storeのfolder値は保持するが、物理画像の提示・類似preview・Remoteはその構成行を消費しない。
Eのfolder scope/shiftは引き続き使用し、構成管理の表示や操作拒否へ流用しない。
G5は別stage。
明示targetは番号の採用前にidentityを捕捉し、表示候補だけをcontext所有の非同期permission ownerへ渡す。
列挙待ちの再開要求はsource完了境界が所有し、完了後の構成待ちだけ提示許可ownerへ移す。
構成pollは未完成のsource要求を消費せず、採用時にscope/context/旧世代を照合して継続する。
required HiddenもMissingと同じ所有context限定の初回open終端へ通し、detached session/runtimeを終了する。
mode-onlyは休眠bindingと表示分類を分離して読取り、方向列・親表紙・文書由来の既定を解決した後で分類を適用する。
構成解除・PC再入場・Remote再入場は同じ純粋resolverからmodeと方向を受け取り、Singleにも方向を保持する。
EPUBの解除はsourceが保持するReadTarget/世代leaseの方向、PDFは投影workerの列挙結果を使う。
通常のAutomatic再採用は構成解除causeを発行せず、snapshot復帰のsession shiftを保持する。
Checking/Hiddenはcached textureも描画に使わず、抽出結果の行生成/thumbnailに構成lookupを追加しない。
類似候補の長押しプレビューは既存preview ownerで候補のidentityをservice FIFOへ渡し、
workerで受け取った許可tokenをtexture採用前に照合する。連結でも通常の可視unit受付を共有する。
投影前の未保存trimと通常trim保存・reset、Remoteのtrim変更は同じservice FIFOへ送り、既存view_trim.dbへ保存する。
Remoteは要求ownerがworkerの保存結果を受け取ってから成功を返し、既存の左右連動切替と応答値を維持する。
キュー受付から完了まで既存Edit ledgerのguardを保持し、古い投影workerによる新しい編集の上書きを防ぐ。
保存キー`BookScopeKey`はラインEの所有であり、
このmodelはキーを定義せず、参照種類/直下階層の検証用`PageDomain`だけを受け取る。

itemsの採用時に排他的な`ProjectionRecipe`を確定する。抽出結果かどうかを現在のanchorや
synthetic pathから推定しない。recipeはViewerContextBundleのmount/forkとsnapshot保存列へ登録し、
物理本へのdrillと抽出rootへの復帰を区別する。A2の表示種別は既存spread/continuous ownerが担い、
新規openはSingle、一時表示の方向はsession snapshot、表示設定DBには結果用keyを生成しない。
連結方式（flow）はA2のpairing初期化と分離し、各入口の従来の採用規則を維持する。タグ・お気に入り・評価・サブ展開・Smart新規rootは既存の保存flow（旧Vertical表現を含む）または従来の分類に対応するdefaults（通常はNON_BOOKのPaged）を採用し、GlobalSearch・Smart保存root復帰・Collection root・固定snapshotの直接列差し替えは既存flowを維持する。単ページ化・再openだけを理由にflowを変更せず、連結読みの操作を維持する。旧Vertical mode行はflow列に別値が残っていても従来どおり縦連結へ復元し、旧行は変更しない。
元の本の列を保存する既存SnapshotStateは閲覧状態（mode/方向/flow/shift index/補助設定）も
一緒に保持し、固定解除の同じadoption内で復元する。BSで固定列へ戻る場合はA2のまま。
検索のback/BS・履歴の本への復帰は既存Book設定adoption、F12はcontext内snapshot/bundle、
Remoteは本の通常responseから復元し、A2のSingle/一時Spreadを本へ保存しない。


## 独立readerの終了境界（§1.670）

mainの帰還権限はmain contextだけが所有する。独立bundleのbuild/forkはoriginやcontinuationを
複製・移譲せず、独立closeは自身の資源とviewport登録を退役させるだけで完結する。
mainの既存Live/Terminal/pendingの消費はmain自身の既存消費点に限る。
bookmarkの非同期open request/target/leaseはresolverとreaderが保持し、mainは独立close待ちのOpeningを持たない。
App-global resolverの完了採用・取消・変換完了のcurrentnessはleaseが指す要求所有contextを読む。
同じ投影中のBuildingは投影値、他ownerはread-only ContextRefを使い、mainのbookmark表示状態へ依存しない。
未分離のmain所有メディア窓・linked F12・main standaloneの帰路は従来どおり。

## Everything検索の所有（§1.374）

Everything ファイル名検索（§1.374、実装中・検証待ち）は `everything_ipc`
（pure codec / Windows不可視reply-window transport）と`everything_results`
（対応形式/pathの検査とworker stat）を追加し、一覧のownerは既存 `GlobalSearchState` と
`TopLevelGridView::Search` に置く。`SearchSource`、排他的pending `SearchProducer`、
accepted `SearchAccepted` / `EverythingPosition` がdraft・取得中・表示中の位置を区別する。
`SearchPageEditPrepare` がimmutable datasetからsort/★/tag/編集情報を準備し、既存adoptionへ渡す。
通常thumbnailのpool lifecycle・物理本open/back・F12 fork/park/promoteを利用する。
検索のthumbnail poolは§1.741の `__search_results__` ownerへ置き換え、別のitems/prepare機構を追加しない。
Everything本体/SDK DLLは同梱せず、同PCで起動中の既定clientへ直接IPCする。
IPCのHWND/send/pump/packetは検索ごとの`everything-ipc` runが一括所有し、検索prepare workerは
完了event/取消eventで待つ。native sendが遅くても取消は先に返し、旧runは有限deadlineで自然退役する。
[遅いsendと取消の契約](everything-search-plan.md#17-wm_copydataの遅い送信と取消2026-10-12)。
raw10,000件・明示送信・完了後一括採用・mainの取消可能modalを使う。
Everything 専用DB/schema/Remote APIは追加せず、result一覧は永続化しない。query/result一覧は診断ログへ保存しない。
検索語の永続化は §1.756 の共通入力履歴に従う（下記）。
PDF共有poolの失効は先行改修 `4510346f5` / master `c1e66f589` のviewer-context ownerを使う。
最新実装の独立レビューと自動/実機検証の受入は未完了。
[仕様・履歴・検証台帳](everything-search-plan.md#14-実装記録2026-10-12検証待ち)。

## 検索入力履歴と履歴欄の所有（§1.756）

`Settings.search_input_history` が `PinnedSearchKind` ごとに最近 20 件を持ち、常設欄と一時バーで共有する。
保存可否は `save_search_input_history`（既定 true）。通常の settings.db 保存へ載せ、新しいファイル・I/O・workerは足さない。
環境設定の OK は live の履歴を引き継ぎ、オフなら現行履歴を空にする。設定の持ち運びでは履歴本体を除外する。
世代バックアップは復旧用途として維持し、消去前の語が残ることを公開文書へ明記する。

`ui_history_field` は IME helper を通す TextEdit に▼を内蔵する共有部品で、検索欄とフォルダアドレス欄が使う。
× と ▼ は押せるとき、重ねると指の形のカーソルとアドレスバーのセルと同じ hover / 押下の背景を出す。
▼ は履歴を開いている間も hover の背景を保ち、アドレスバー右端の履歴 ▼ も指の形のカーソルを出す (§1.1048)。
▼ はアドレスバーと共通の三角描画、× は文字の描画範囲を使って suffix の中央に置く。入力判定とラベルは枠なし Button が持つ。
viewport ごとの単一 `HistoryPopupState` が owner・選択位置・描画 pass を所有し、egui Popup と状態を二重化しない。
部品は一覧の表示と選択だけを扱い、保存・検索実行・フォルダ移動は各呼び出し側が所有する。
未フォーカス欄の▼はAppの既存pending focus claimに接続し、部品内に別の予約は持たない。
IME helperが予約を描画前の実フォーカスへ渡し、本体facadeが同じ入力ownerのphaseを更新する。
明示的な確定では実フォーカスと同viewport/widgetの復帰契約をIME側で一緒に終了する。
検索履歴の記録は共通 submit の受付と、App update の一箇所で直前 pass の検索入力フォーカスから判定する通常離脱だけ。
非同期結果の到着や個々の欄の lost_focus では記録しない。ログ・Remote・MCPの出力境界には履歴を公開しない。
詳細は [入力履歴の設計](search-input-history-plan.md)。

§1.768 の単一行編集メニューは、IME と同じ Context pre-input 境界で捕捉した viewport / pass / retained popup ID を共用する。
親の eligibility と対象メニューの claim は同じ snapshot を読み、helper 到達時の Memory や描画済み popup から所有者を再推測しない。
既に開いていたメニューを Esc で閉じた場合だけ、履歴と共通の下位処理で egui/native の対応キーを claim する。
同フレームに開いて閉じたメニューは親へ Esc を残し、次 pass へ所有状態を持ち越さない。
App の pending field、worker、永続設定は追加しない。

## PDF render epochのviewer-context所有（§1.377）

未リリースPDF-EPOCH-OWNERSHIP: PDF renderの失効権限は非Cloneの
`PdfRenderEpochOwner` としてApp投影/ViewerContextBundleが一つずつ所有する。
worker/Jobはimmutable ticketだけを持ち、失効とViewer優先昇格はそのowner/要求世代に限定する。
registryの値移譲はidentityを保持し、forkはfresh owner。共有pool内maintenanceがpruneを担当し、
UIはatomic＋非blocking wakeだけ。fullscreen本体・独立backgroundは明示Unscoped。
[後継設計](pdf-render-epoch-ownership-plan.md)。

mimageviewer 全体の構造を俯瞰するための入口ドキュメント。**修正作業の前に必ず目を通すこと**。
個別の詳細は下の「関連ドキュメント」にある専用ページに任せる。

一覧の種類・拡張子の採否は `file_type_visibility` が一つのpure policyとして所有する。
一覧producerは同名除去・本判定・集約・代表選定より前にこのpolicyを適用し、facetは
その後の表示条件として組み合わせる。PCは準備workerにimmutable snapshotを渡し、
Remoteは次の一覧・読出し要求から最新設定を使う。読書位置の論理ページidentity mapは
既存sidecar hydration ownerまたは各一覧producerのworkerで最終行順と対で準備し、
各viewer contextで所有する。退避した親一覧・Collection root・固定一覧にも同じimmutable
対応表を保持し、行削除は共有する論理identityを再探索せず整数slotだけを変換する。
本内ブックマークの投影rows・container/採用済みpolicy key・typed request・編集draftも
既存ViewerContextBundleが所有する。共有DB actorの応答は既存context tableで要求元へ
配送し、worker結果はそのcontextの世代と採用済みpolicyで採用する。通常のmount/depositは
保持し、登録変更は同じ本を投影するownerを失効させる。異なるpolicyの兄弟reader間で
要求を共有・置換しない。変換書庫の再読込は受入済みの物理cacheと既存Collection/Rating
return ownerを保持する。共有open admissionの種類判定だけは、同じcontextが保持する
current_folderと元書庫overrideの対応から論理sourceを使う。元書庫がなくても既存のF5
cache再読込を維持し、別のpathや兄弟contextへaliasを適用しない。
集約一覧の`ArchiveVisibilityProjection`は元書庫参照と物理cache参照を型で区別する。
元書庫のcurrentnessを確認するのは前者だけで、後者の実在memberは実cacheのmanifest／
legacy規則が可視性を所有する。物理パスの通常／Windows verbatim表記は`path_key`の
I/Oなしhelperで比較し、`archive_cache::is_under_cache_root`とcache対応表の照合で共有する。
代表ページとRAW先読みはこのcache-root判定を使い、既存DBキーと公開addressは保持する。
来歴と状態遷移の正本は [表示するファイル種類](file-type-visibility-plan.md)。
動画・音声の補助画像は表示行とは独立した`AuxiliaryMediaCandidates`として既存走査で保持する。
sourceの種類採否と派生動画判定後、producer既存のsort／走査順で採用し、画像種類の非表示で
採用候補を変えない。候補metadataを既存signatureへ含め、追加I/Oやcontext ownerを作らない。

実Folderの自動観測は、前回走査の軽い行記録、購読、dirty／cutoff、走査中要求を
同じViewerContextBundleで所有する。既存rescan workerで種類採否・同名除去・順序を投影して
前回記録と比較し、一致なら一覧install・世代更新・install起因のthumbnail再要求を省く。
採用時はcontext／exact source／一覧世代／投影条件／記録revisionを照合する。
投影keyは行記録と決定的なgroup表示の条件を識別し、後段の表示投影であるfacetを含めない (§1.835)。
facet変更をまたぐEqualは現表示を保持し、Differentの通常一覧採用は現在のfacetで表示集合を作る。
forkはimmutableな行記録だけを継承し、購読・dirty・要求を共有しない。
自動originは既存RefreshList intentからhydrationまで運び、sidecar取込だけを外す。
明示GridReload／通常openは従来の取込とreloadを行う。
契約と受入記録は [§1.375 R10](section375-operation-reconcile-plan.md)。

長さ・AIモデル／生成ツールの絞り込みに必要なメタデータは、既存details-meta ownerが`items`全体を
走査する。context所有の`listing_meta_scan_proof`は一覧世代・件数と、完了した長さ／AIの要件を保持し、
一致する証明が満たす条件だけを適用する。停止は未証明要件の取得を止め、有効な証明を保持する。
通常列の充足は全体証明と区別する。表示集合の拡大で新たな行の通常列が必要なら、既存rebuild内で検出し、
停止とpendingの既存契約を守って予算付きAllRequirementsで補充する。追加の状態やownerは持たない。
fork先は空、元contextはcacheと証明を保持し、所有分類・viewport経路は変えない。
詳細は [§1.835設計](facet-projection-key-835-plan.md) と [長さ取得の契約](media-duration-sort-filter-plan.md#5-未取得の長さ)。


検索索引の所有判定は `metadata_ownership`、metadata の構成変更は
`metadata_reconfiguration`、名前索引の root 所有は `name_index_manager` に集約する。
UI は snapshot 提出と進捗参照を行い、停止・join・DB cleanup は各 manager worker が担う。
アイテム索引と別バージョン索引の監視、フォルダを歩く処理、ファイル一覧 `file_list.db` は、
お気に入りごとではなく一番外側の場所ごとの worker (`file_list_runtime` / `file_list_supervisor`) が所有する
(§1.1268、[設計](file-list-base-1268-plan.md))。アイテム索引は、一覧と `fts_meta.db` を比べて追いつく。
起動確認の省略には、アイテム索引は `file_list.db` の場所ごとの `walked`、名前索引は `search_index.db` の root 単位の
`scanned_once`、別バージョン索引は `similar.db` の有効 root 集合全体で1つの `scanned_once` を使う。
`fts_meta.db` の `scanned_once` は、一覧への移行のときに読む。

live一覧のcursor／Shift起点は `App::move_grid_cursor(target, GridCursorIntent)` が所有する。
入力callerは明示Move/Extendまたは受理no-opのExplicitKeep、自動採用callerはAutomaticを
必ず指定する。明示入力は同context・一覧のrating履歴、pending復帰、ring内Grid originの
復帰権限を失効させてからcursorを公開する。クリックpolicyはローカルコピーから行先を
計算し、このownerへ渡す。identity remap／contextの値転送は対を保つ既存非navigation経路。
詳細と全caller分類は [評価filterのfullscreen整合](rating-filter-fullscreen-plan.md)。

ページ補正の編集内容・選択レイヤー・gestureは `ViewerContextBundle` が所有する。
`PageEditOwner` の安定した `PageAdjustmentTarget` が保存先を決め、items番号は描画投影だけに使う。
同一覧の採用時にownerのslotを再解決し、入力中はその小さなslot集合へdraftを投影する。
App共有のUndoへ次操作を受理する前に全contextの完了済み保留を確定する。
local writerの最新受付済み全文を新規runのbeforeに使い、completionはrequestごとのoriginへ配送する。
localの受付／最新成功完了は同keyのidle contextへsnapshot presenceとshared pending由来の
volatileを反映する。非resident ownerも対象とし、同keyの未確定draftは上書きしない。
通常Pageも受付成功を同keyの全contextへbatch反映し、parked代表サムネの更新通知を
表示中contextだけで消費せず、既存退去境界で全所有contextへ配送する。
通常終了は全contextの要求配送→既存writer停止→completion mirror→sidecar flushの順。
詳細は [ページ補正の所有設計](page-adjustment-owner-plan.md)。

---

### 閲覧中のページ一覧 (§1.340、2026-10-27 独立レビューP2追補・指定自動検証済み)

`PageOverviewState::Closed | Open(PageOverviewSession)` は `ViewerContextBundle` が所有し、
mount / deposit で状態と incarnation を移譲する。独立 fork は Closed で開始し、
items／読み順の置換と terminal teardown は当該 owner の一覧を閉じる。
`PreparedPageIdentityIndex` が既存一覧の準備境界で実ページの identity／表示名を持つ
immutable metadata を作り、`ViewerNavigationCaches` が現在の実ページ列との projection を共有する。
通常 fullscreen、メイン内閲覧、F12連動窓、独立窓は同じ描画・入力・ページ着地の境界を使う。
passive は `StillImage | PageOverview` の投影を持ち、全実ページ metadata の Arc と
可視近傍の bounded texture だけを保持する。全ページ画像の生成や別の navigation owner は作らない。
新規入場とSelectは既存`page_overview_available()`にまとめた
`fs_navigation_sequence_blocks_new_target()`／`page_turn_barrier_active()`を共用する。
animationのON／OFFに依存せず、受理済み移動が未提示の間は入場を拒否する。
受理済み移動と既存continuationの完了を維持し、利用者が完了後に
O／HUD／ring／padをもう一度操作する。全入口は`open_page_overview_for_viewer`→`open_page_overview`へ
通し、保留・replay・新しい取消ownerを追加しない。2026-10-27の新coordinator手順2
（同期完了なし→入場拒否）を独立レビューP2-1で通常の表示待ちにも拡張し、旧選択肢2の即退役は不採用。
新しいpredicate・pending・replay・取消は作らない。既存前面操作のキー優先順と、共通入場受理時の
chrome終了はP2-2で揃える。`dismiss_fs_transient_menu_state()`はApp boolのspread／fit／panoramaと
overflowを終了し、通常closeと受理入場が共用する。次キー／HUDのoverflow-only終了は
`dismiss_fs_overflow_panel()`で維持する。egui Popupは所有viewportの`Memory::end_pass`で自然に退役し、
明示的な全viewport closeを足さない。physical streamとinfo lock、拒否入場のchromeを保持する。
front captureは`fs_front_menu_presented`とoverflow rectに限り、通常adjustment／metadata／infoは含めない。
tag pickerとoverlay編集の既存入場拒否、TextEdit／IMEのkeyboard ownerは維持し、durable panelや
hover tooltipの寿命を一括resetで置き換えない。
追補後の指定自動検証は同§25.7で成功。新差分の独立再レビューはcoordinatorへ引き継ぐ。

PDF／EPUBの要求・昇格も、master取込み後に§1.377の既存 `PdfRenderEpochOwner`／ticket、
`promote_viewer_pdf_keys`／`PdfVisiblePromotionState` へ接続済み。別の要求ownerは作らない。
接続・最終修正の独立レビューはACCEPT。full 1回で見つかった環境／fixture／回帰を補完済みで、実機受入は未完了。
これは2026-10-12〜13の検証履歴。§25.6の指定自動検証は統合commit `1c134703b`までの履歴で、
独立レビューP2追補後の成功証拠とはしない。
独立レビュー・full-lib・build-dev・実機確認はcoordinatorへ引き継ぐ。
2026-10-27のmaster統合では構成採用後の可視実items順とhiddenを反映し、
白紙補助annotationは`None`のまま未接続とする。
Selectは既存のstamp／binding／items・projection revision／incarnation／stable identity／active資格を
すべて照合した時点で受理し、Closed→既存landing一回へ進む。即時・Checking後許可・後着拒否・
同期拒否は通常navigation ownerへ任せ、一覧の再open／待機／追加pending／受付証明は作らない。
LatestSeekは既存seek／jumpと同じく新curl対象外。選択先flatの実表示受理後のD3先読みも
既存`prefetch_next_final_unit`資格を使い、一覧専用policyを設けない。
masterのphysical placementは既存client-size変換とUI scale正規化を使い、front pointerは
CentralPanelで一度captureしてprimary終端／一覧／通常canvasが同frameの値を共有する。
[R5・統合契約と今回の記録§25](detached-book-page-overview-plan.md#25-2026-10-27-master統合記録)。

### 音声サムネイル (§1.347、2026-10-08)

`audio_album_art` は先頭 ID3v2 タグ限定の bounded PIC/APIC reader、`audio_thumbnail` は worker stat・選定・decode・catalog を共通化する。動画の同名 sidecar discovery / 設定を Audio に拡張し、一覧出所は既存 `video_thumb_overrides` に統一する。Local / Remote は共通 I/O owner と catalog admission を使い、再生 decoder は変更しない。Remote IPC は統合版 v70（§1.345 v68＋master v67）、永続コレクションも snapshot / navigation 準備で thumbnail address を確定する。Web の NoArt / Failed は DOM 外の一覧 owner が持ち、明示 refresh で epoch と HTTP URL を更新する。[詳細設計](audio-album-art-plan.md)。


## 1. レイヤー構造

```
┌──────────────────────────────────────────────────────────────┐
│  UI 層 (eframe + egui, wgpu バックエンド)                     │
│   - メインビューポート: グリッド (ui_main.rs)                 │
│   - フルスクリーンビューポート (ui_fullscreen.rs)              │
│   - オーバーレイ: 補正 / 分析 / 消しゴム / 隠蔽 / メタデータパネル │
│   - ダイアログ群 (ui_dialogs/、Ctrl+E は export_dialog.rs)      │
└───────────────┬──────────────────────────────────────────────┘
                │ App の public メソッド経由で状態を更新
┌───────────────▼──────────────────────────────────────────────┐
│  アプリ状態層 (src/app.rs の App 構造体)                       │
│   - items / thumbnails / fullscreen_idx …                     │
│   - 各種キュー (reload_queue, heavy_io_queue)                  │
│   - 各種キャッシュ (fs_cache, edit_result_cache, final_composite_…) │
│   - 通信チャネル (tx/rx, cancel_token, scroll_hint)            │
└───────────────┬──────────────────────────────────────────────┘
                │ LoadRequest を push / ワーカースレッド spawn
┌───────────────▼──────────────────────────────────────────────┐
│  非同期ワーカー層                                              │
│   - サムネイルワーカー (通常/重 I/O の 2 系統)                 │
│   - RAW 現像 executor (App 共有、優先度付き 1〜10 threads)     │
│   - フルスクリーンロードスレッド (1 画像ごとに spawn)          │
│   - PDF ワーカープロセス (--pdf-worker、設定 3〜10、既定 5)     │
│   - EPUB → PDF 変換プロセス (1 冊につき 1 子プロセス)          │
│   - 外部受け渡し実体化ワーカー (ZIP/PDF/編集焼き込み + 起動)   │
│   - Susie 32bit ワーカープロセス (mimageviewer-susie32.exe × N)│
│   - TRT エンジンビルダー (--tensorrt-build サブプロセス、初回1回)│
│   - TRT 推論ワーカー (--tensorrt-infer-worker サブプロセス × 1)│
│   - AI 推論スレッド (ort + DirectML、TRT は別プロセス経由)     │
│   - VST3 host bridge (ユーザー VST と音響調整で最大 ×2)    │
│     [docs/vst3-integration.md](vst3-integration.md)            │
│   - 動画サムネイルスレッド, フォルダナビゲーション, etc.       │
└───────────────┬──────────────────────────────────────────────┘
                │ デコード結果を mpsc で返す
┌───────────────▼──────────────────────────────────────────────┐
│  データソース                                                  │
│   - ファイルシステム (画像 / ZIP / PDF)                        │
│   - image crate + turbojpeg (JPEG) + WIC (HEIC/AVIF/JXL/TIFF)  │
│   - LibRaw (RAW の preview / half / Full)                      │
│   - PDFium (pdfium-render、別プロセス)                         │
│   - SQLite DB 群 (catalog / rotation / adjustment / mask /     │
│     conceal / spread / pdf_passwords)                          │
│   - ONNX モデル (upscale / denoise / inpaint / classify)       │
└──────────────────────────────────────────────────────────────┘
```

**鉄則**: 上位レイヤーから下位レイヤーへの呼び出しは OK。逆方向（ワーカーが UI を直接触るなど）は禁止。
ワーカーから UI への通知は必ず mpsc チャネルで行う。

本追加の直後一回取消（[§1.373、R7実装・検証中](section373-book-append-undo-plan.md#77-r7-metadata初期化をファイル公開前へ移す設計担当決定2026-10-13)）も、
実行中のownerは既存の `book_op_pending: Option<BookOpPending>` 一つだけ。
`BookOpIntent::Append` がoperation ID・source context・受付revision・対象folderを捕捉し、
ファイル追加、edit/semantic metadata copy、必要な一覧refreshの終端まで同じ要求を保持する。
本rootや追加先の後続変更は元の出力先を付け替えず、受付時にreceiptを失効させrevisionを進める。
処理の遅い成功が古いrevisionのreceiptを復活させることはない。
R7では同じAppend workerが各destinationの八metadata storeを同期初期化し、commit／epoch終端後に
画像を作成する。ファイルの出現が公開点で、後続ユーザー編集は常に初期化より後になる。
copy reportの値でcontext cacheを上書きせず、global存在集合は既存stable readerで現在DBから
worker再取得し、既存Append receiverが対象keyだけ更新する。context値・draftは変更しない。

source contextは取消receiptの資格を決める。refreshの一覧採用資格は別に、各受け手の
`BookAppendRefresh.adoption_owner`・items世代・folder・scan設定と同一operationへの所属で決める。
同じ本を表示する別contextも既存のscan/refresh ownerで更新し、一覧採用先へreceiptを移さない。
受付済みのmetadata copyや自分のrefreshだけをoperation同一性で区別し、通常のsource置換や
後続mutationは失効境界を通す。追加中の対象folderの自動観測はAppend終端へ配送するR4方針であり、
別のpending receiver、Undo中bool、refresh再開ownerは設けない。

`UndoAppend` は同じ本操作ownerでworkerの検証・ごみ箱移動・成功pathのmetadata purge・UI終端を保持する。
新しいローカルmutation／Remote書込みのBusyはこのintentだけを条件とし、既存のSourceMutationや
本改名・削除中の通常タグ／評価の受付は変更しない。Ctrl+Zは `UndoLastAction` からreceiptを先に扱い、
処理中・不一致による拒否でも同じ入力を古いmetadata Undoへ渡さない。ファイル取消をmetadataの
`UndoStack`へ積まず、追加のRedoも作らない。検証・Shell操作・DB purgeはworker上で行う。

F11中の固定chrome一時抑制は `ui_helpers::{ViewerChromeSurface, ResolvedViewerChrome}` の純投影で解く。
保存ロックはSettings / viewer contextが所有し、eguiの正確なwindow bindingとnative coreのplacement・既存host identityが
実際の表示先を所有する。nativeのraw policyとhost factを一つのsnapshotで運び、適用先でdraw / layout / hitを揃える。
独自のplacement遷移・世代・復元stateは設けない。詳細は [決定仕様](fullscreen-locked-chrome-suppression-plan.md)。

指定サイズfit（§1.342）は `fullscreen_specified_scale` の純粋計算を各 viewer の幾何へ渡す。
canonical aspect と AI 前の物理原寸を分けた型付き descriptor を live / frozen / capture が共有し、
PDF は検証済みページ metadata から固定原寸を解く。描画 raster は sampling にだけ採用し、
fit 基準へ戻さない。連結の基準 unit と PDF の絶対需要比較は既存 viewer bundle と一緒に
移送する。共通指定値と favorite 専用値は既存 overlay / 保存 worker を使い、欠落継承だけで
専用値を書き込まない。実装・検証状況は [指定サイズfit計画 §15](fullscreen-specified-scale-plan.md#15-実装接続と検証結果2026-10-09) を参照。

紙めくり（§1.341、2026-10-11）はA0の実機不合格を受け、R7設計のStage 1を実装する。
`ui_fullscreen/page_turn.rs` の `PageTurnPresentation` を既存 viewer bundleで所有し、
各頁のnormal geometryとlayoutの背を `page_turn_animation.rs` のpure book-leaf projectionへ渡す。
通常prepareの全unitをflat/leafのどちらか一度だけ同passへ提出する。部分leaf receiptは頁ごとの
可視性だけを表し、ready/navigation完了にはcanonical flatの採用を必要とする。割込み時の
一つの解決済み操作は同じpresenterのCompletingで保持し、close→採用通知/commit→fresh snapshotの
共通境界へ渡す。commit後の媒体/描画owner変更は旧canvas/footerを終了して既存経路へ戻す。
navigation/load admission、配送先とstable operation ID、F12の既存動画拒否は通常ownerを維持する。
旧素材のleaseは実draw batchまで保持し、App共有のweak一覧はparked/in-flightを含むVRAM会計だけを担う。
既定OFF、時間は利用者評価用の仮値。次の次の版へ延期し、実装の独立完了レビュー・実機/性能受入れは別gate。
範囲と検証の正本は [紙めくり計画 §19](page-turn-animation-plan.md#19-stage-1--通常頁の実装と早期motion評価2026-10-11)。

---

## 2. モジュールマップ

`app_icon.rs` は起動時に設定（テスト用 override 適用後）の色・RGBA・プロセスの ID・Relaunch の値を一度だけ保持する。
窓の property は native allocation の lease と同じ寿命を持ち、入力 listener と束ねた install は入力→icon、retire は icon→入力の順。
入力 install の失敗は元の Err をそのまま返し、icon の lease を直ちに retire する。icon の失敗はログとプロセスで一度の通知に留め、
App の通常 update で通知を drain する。設定保存時の再設定や HWND の独自一覧は持たない。
パレットと永続的な資源 ID は `app_icon_palette.rs` の一表を本体・core build・launcher build で共有する。
完成した core・launcher・portable の icon group は `scripts/check-app-icon-resources.ps1` が起動せず検査する。
実装のコンパイル・テスト・実機検証は未実施。構造と実機の採用条件は [設計](app-icon-color-970-plan.md) を参照。

§1.165 B1（2026-10-21、実装・自動検証済み・独立レビュー受入可・ClaudeCode の隔離環境で実アプリ確認済み、利用者の実機確認は未）は crop 済みの編集 preview を
部分素材として扱う。収録範囲は生成時の実整数 pixel bounds から求めて preview と同時保存し、
現在 crop から復元しない。一覧は crop 後の比率を使い、部分素材のページ構成・座標基準には
crop 前の正規寸法を供給する。正規座標の元寸法、実 raster 寸法、PDF page-box の layout 寸法は別物である。
PDF の既知 page-box cache 値も preview の独立 nullable layout 列へ同時保存し、preview hit から
復元する。旧行／通常画像は `None`。layout のための追加 PDF IPC や preview の待機を加えない。
正準座標の `CanonicalPageDimensions` と100%表示の `DisplayOriginalDimensions` を分ける。
通常完成素材はGPU clamp後／AI後の実texture、部分代役は生成時のcrop前rasterを100%基準にし、
`FullscreenFitInput::Raster` でcapture／replayへ保持する。crop samplerの丸めは幾何へ逆流させない。
見開きの左右構成と指定方式の基準は共通のレイアウト寸法境界から選び、片側だけ crop の場合も
通常 thumbnail の texel 数を外側の構成へ使わない。既存4方式の全面素材の単ページ sizing は保つ。
指定倍率の通常rasterだけは単ページ・見開き・連結読みで同じA/O resolverへ統一する。
本画像未到着時の100%基準は生成由来のcrop前raster、またはproducer共通のGPU clamp予測値であり、
source寸法が判明している場合はthumbnail実寸やclamp前の正準座標寸法を流用しない。
通常の旧catalog行でsource寸法が無い場合は、従来のsampler契約を受理時に明示して指定倍率にも保持する。
PDF Known素材（全域収録を含む）のlegacy参照寸法はcoverageの全体座標から受理し、page-box layout単位と分ける。
AI後もAI前raster基準を維持する。
100%と方式別layoutの所有者は素材自身の `MaterialDisplayBasis` とする。producer selectorは
handleとdescriptorを持つResourceを返し、保持presentationの選択はPayloadとして別に行う。
Loaded／派生cache／通過素材／消しゴム下地から保持・captureまでdescriptorを継承し、
fit時のidx探索やtexture IDからのproducer逆引きは行わない。Single／Spread／Continuousの
旧4方式の契約差と指定A/Oは一つの不変descriptorから射影し、live fit設定は含めない。
Unknown の旧行は一覧で保持する一方、現在 crop ありの
fullscreen／通過／animation には共通 typed policy で使わない。詳細は
[表示パイプライン §1.3.1／§2.1.1](display-pipeline.md#131-非破壊編集プレビューキャッシュ)。

素材の由来は `ThumbnailState::Loaded`／CPU 下地から既存の `FullscreenPaintResource`、
`FullscreenPresentationResource`、paint payload へ値として継承する。共有純粋 helper
`source_region_texture_quad` が coverage・表示要求・素材内 native ROI を合成し、全画像 transform
上の頂点と texture UV を返す。ページ全体の下地と `PageMaterial::PartialTexture` の画像 domain を
分けて、通常描画／紙めくり／passive snapshot 再描画／navigator／ルーペ／パノラマ navigator／
保持素材復元へ接続する。capture 済み素材を現在の thumbnail metadata で置換しない。
既存 resource owner に載せることで新しい idx 別 map、preview 失効の同期化、全 context reset、
専用 worker を増やさない。まれな保存失敗は既定の割り切りとし、多段の復旧処理を追加しない。

### コア

#### GPU 初期化と診断（§1.448）

`wgpu_backend_policy.rs` が `--gpu-backend auto|dx12|vulkan` の要求を一か所で解析し、
Instance の backends と順序付き候補を決める。`auto` は surface 対応の最初の DX12、最初の Vulkan の最大2候補。
vendor `egui-wgpu` の `native_adapter_candidates` は、App 作成前の `request_device` 失敗時だけ次候補へ進む。
各 API は一回だけで、明示指定・surface/pipeline/描画の失敗・実行中の device lost・panic は再試行しない。
既存の単一 `native_adapter_selector` は candidates が無い場合の経路として残す。
成功した API は永続化しない。root GUI と動画 HUD の別 DX12 Instance はともに FXC を明示する。

`gpu_startup_diagnostics.rs` が要求、候補、各試行の確定結果と採用後の root 状態を所有する。
Instance 初期化前から最初の `RootPresented` までに限り、logger は `wgpu_hal` / `wgpu_core` /
`gpu_allocator` の crate 直下・子 module の Error を既存の非同期 writer へ渡す。
別スレッドの Error はログだけに残し、root 初期化スレッドの現在試行にだけ上限付きの行を帰属させる。
`request_device` の結果ごとに診断を確定し、次候補へ持ち越さない。`End(false)` だけで致命的失敗とは判断しない。
Err 復帰時は cleanup 前に収集を止め、`run_native_failure.rs` へ snapshot を渡す。
GPU 情報・ドライバー・段階・エラー行・試行履歴と条件付きの別 API 案内を既存通知へ加え、
ログと `terminal()` 前の起動記録へ保存する。原因の断定ではなく起動互換性と診断を改善する変更である。
詳細・案内条件・対象外は [GPU 初期化計画](gpu-init-fallback-plan.md)。

| モジュール | 役割 |
| --- | --- |
| `https_client.rs` | HTTPS の共有 TLS 設定と証明書エラーの分類。証明書の信頼と失効の判定を Windows に委ね、各取得 worker の通信設定を保つ |
| `main.rs` | `windows_subsystem` 属性と `mimageviewer::run()` 呼び出しだけを持つ薄い実行ファイル入口 |
| `lib.rs` | アプリの単一 crate root。全モジュール宣言、logger / eframe 起動、worker サブコマンド分岐を所有し、unit test・integration test・実行ファイルで同じコンパイル結果を共有する |
| `idle_release.rs` | `UseTracker` / `UseLease` / `JobHold`、最後の利用から 5 分の判定と解放 thread を共通化する。AI と共有動画 GPU は別の tracker を持つ |
| `run_native_failure.rs` | `run_native` 復帰後の単一終了境界。watchdog休止、失敗分類・原因連鎖の記録、既存cleanup、terminal・flush後のnative通知を順序付ける。自動script実行のErrは通知を抑止し、main境界で診断保存後に終了記録とexit 2（確定済みの1 / 2は維持）へ接続する。scriptの結果は保持し、成功後のErrも終了コードでは失敗とする。詳細は [描画失敗の報告設計](render-init-failure-report-plan.md) |
| `app.rs` | `App` 構造体と `eframe::App` 実装。非描画の`logic`と、root Uiを受ける`ui`へ状態遷移を接続する |
| `folder_order.rs` / `folder_order/listing.rs` | `folder_order.db` の単一 FIFO actor、読込前の索引準備と追記専用の記録索引、全順と inventory の合成、移行元優先の改名、物理一覧の共通 eligibility / resolver / context 所有状態を持つ。Remote と Agent IPC の worker も共有 handle を使う |
| `app/folder_manual_order.rs` | 手動／通常／リセット／保存の共通遷移、書込完了の context と revision 照合、手動適用時だけの投影キー拡張。状態は items と対で Box のまま viewer bundle と snapshot を移り、fork は独立した写しを持つ |
| `app/folder_order_drag.rs` | サムネイル一覧の手動並べ替え。開始時の identity・可視選択・context・世代・revision・表示条件を固定し、変更時は取消す。挿入位置・挿入線・端数を保持する row 単位の外部スクロールを処理し、成功時は既存 sort refresh へ渡す。未確定操作は egui temporary data が所有し、App の inline field を増やさない |
| `app/canvas_gesture.rs` | 補正・消しゴム・隠蔽 canvas の順序付き pointer transport。所有 viewport の press/move/release と frame 内の一度だけの消費を扱い、文書・Undo・保存は各編集 owner へ渡す（§1.679） |
| `app/update_phases.rs` | service・input・render・post-renderの既存順序を所有。表示採用とGPU uploadはUI側へ残す |
| `app/assigned_action.rs` | 割り当て済み操作の実行入口。一覧・画像・動画・音楽・ページ一覧・編集6種のキーと本体を共有し、移動先・閉じる結果・描画所有者用の `FsKeyAction`・拒否理由を返す。パッドの Key は対象 viewport の既存 TextEdit focus・IME・Popup を読み、その viewport へ再描画を要求する。追加画面の欄・継承・なしは既存の `assigned_route::resolve` で解決する（開放定数は空） |
| `ui_fullscreen/assigned_edit_action.rs` | 受付時の編集画面を `AssignedSurface::Edit` に保持し、実行直前の画面変更と既存の foreground／projected 編集所有者を照合する。C2a の5本体と補正レイヤーの共有本体へ配送し、履歴の FocusedUi 例外・drag owner・pass ごとに1回の preview 前処理を共有する |
| `ui_fullscreen/assigned_navigation.rs` | 追加画面の戻る・進むの受付。Browser の排出前に receiver viewport を決める。移動・閉じる結果を既存の `FsKeyAction`／root の dispatcher へ返し、同じ面・対象の後続キーは処理する。右ドラッグは `AssignmentOrigin::Own/Legacy(OperationScreenId)` を認識時に保持。自画面 LocalAdjust のジェスチャだけ、同じ描画 pass のキャンバス処理後へローカル値で渡す |
| `ui_dialogs/context_menu/d2_action.rs` | メニューとキー・割り当ての対象計算・可否を共有し、エクスプローラの引数と編集内容の操作、調停前の場所移動要求を組み立てる |
| `app/assigned_video_action.rs` | native 動画の解決済み操作の本体・受付。物理キーの照合順は `native_video.rs` に残し、★・パネルも共有する |
| `app/prepared_edit.rs` | 紙めくり§28段階BのNext編集準備。局所補正・隠蔽・final・注釈をCPU workerで作り、既存`final_effect_pending`のComputing／CpuReady／Registeringで一括公開まで所有する。新しい待機ownerを持たず、表示引取りと編集入口の取消を同じ境界へ集約する。実装・検証進行中、結果は`target/pageturn-1461/implementation-report-b.md` |
| `app/close_return.rs` / `app/root_lifecycle.rs` | teardown前に捕捉したClose帰還を存続mainの既存navigation ownerへ移し、root Closeをlogic直後のbackend終了判定へ接続する |
| `crates/startup-diagnostics` | launcher/core共通の常時起動timeline。UIは固定容量のmemoryへ非blockingで公開し、独立writerがJSONLを保存する。UI heartbeatと独立した限定watchdog、同runの引継ぎ、保存先分類を所有する。詳細は [startup-diagnostics-plan.md](startup-diagnostics-plan.md) §3・§10 |
| `ui_startup.rs` | 起動stage/経過時間と「検索の準備中」の純粋描画。Indexerの5秒overlay上限・worker継続・単一採用はAppの `IndexerInit` が所有する |
| `raw_format.rs` | 23 種の RAW 拡張子の単一リスト。フォルダ列挙はこれを含み、WIC はこの集合を拒否する |
| `editor_format.rs` / `editor_file/{mod,psd,clip,zip_based}.rs` | 画像編集ソフトのファイル (PSD/PSB/CLIP/KRA/ORA) の拡張子の単一リストと、上限付きの読み取り。完成の絵・寸法・埋め込みの小さい絵を返す。本の中と動画・音声の絵は `folder_tree::is_member_image_ext` で分ける。設計は [editor-files-1460-plan.md](editor-files-1460-plan.md) |
| `details_name_colors.rs` | 詳細一覧の名前だけの六分類・設定・既定/カスタム色・コントラストを純粋に導出。I/Oや行状態cacheを持たず、選択/チェックは共通色、強めは固定色。設定UIと描画が背景・検査を共有する |
| `raw/{raw_decoder,executor,brightness}.rs` | LibRaw の安全な info / preview / Full・half 現像、固定明るさ処理、優先度と取消を持つ App 共有の現像 executor。RAW は各入口で他の画像デコーダより先に分岐する |
| `crates/libraw-sys` | vendored LibRaw との Windows FFI 境界と native build。非 Windows は safe API の Unsupported を返す |
| `cut_clipboard.rs` | Windows の現在の file clipboard を App 単位で観測し、実ファイル / 実フォルダの cut 表示 snapshot を所有する。message-only window の通知 thread と OLE reader threadを分離し、UI は正規化済み `Arc<HashSet>` を可視項目の実パスと照合するだけにする。mIV の cut data object は private token と Shell の完了 format を同じ reducer へ返し、古い通知・読取・callback が新しい clipboard を上書きしない。viewer context やファイル / DB には cut 状態を保存しない |
| `app/viewer_context_registry.rs` | main / detached / parked viewer context の唯一の bundle 保管先。`ViewerContextId`、`ContextResidence`、window binding の双方向表と、mount / build / fork / retire / promote の 5 transaction を所有する。`App` の viewer field 群は常に registry が選んだ 1 context の投影であり、active / parked は bundle の保管場所ではなく detached window runtime state が表す。窓 ID は App / bundle に保存せず、mounted binding（build 中は非公開の予約）から導出するため、一覧差し替えや表示終了で所有窓が変わらない |
| `app/vram_accounting.rs` | `App` が所有する全 GPU テクスチャキャッシュを、実寸・mip chain・`TextureId` 重複排除で横断集計する。サブシステム別会計、モード判定、共有予算の参照、1 秒間隔の perf 計装を担当する |
| `app/folder_scan.rs` | 通常実フォルダの列挙と、1 物理フォルダ内に限定した同名メディア / コンテナ正規化の所有者。動画 + sidecar 画像、実フォルダ + ZIP/PDF/対応アーカイブ、ZIP + 変換元アーカイブ、画像拡張子優先度の規則を通常一覧・サブ展開・スマートフォルダで共有する |
| `same_name_folder_book.rs` | 同名の実folder/本の「本を表示 / フォルダを表示 / 両方表示」を適格な候補へ適用するpure policy。通常一覧・Smart・サブ展開・Ctrl+↑↓/DFS・Remoteで共用し、再帰探索を刈らない。旧`skip_zip_if_folder_exists`のON→本表示/OFF→両方表示を、Settings・Remote subset・preferences transferの共通decoderで読み替える |
| `app/startup_list_restore.rs` | 「前回終了した場所」の明示一覧 record と唯一の reducer。main の採用済み物理一覧／本／Drive の適格性を投影し、明示一覧採用、既存一覧の表示要求受理、同じ一覧の cursor 捕捉を分ける。直接読書・内部 load・合成 root・F12 表示先切替・independent viewer は target を更新しない。既存 typed request が intent を運び、ZIP prefix を含む restore hydration は最初の materialization に渡す。詳細と検証状況は [起動復元の所有設計](startup-restore-target-plan.md) |
| `app/native_video.rs` | Windows native video presenter から戻る overlay event / key / mouse / marker / VST3 操作の App 側処理。native Touch は render overlay 内で完結し、App の legacy mouse 操作へは再注入しない |
| `app/playback_preparation.rs` | App 全体で 1 件の再生準備。viewer context・ファイル・トラックの照合、段ごとの仕事と再生再開の権利、終了理由に応じた片付け、進捗板の判定を所有する (§1.1406 段階 1c-1) |
| `app/book_preferred_rating.rs` | 「本を優先」する評価対象の解決を所有する。入力を受けた mounted viewer context の採用済み recipe と物理コンテナキーを I/O なしで照合し、本全体 / 表示アイテム / 照合不能を値で確定する。本キーは親一覧の本セルと同じで、保存・公開・Undo は既存 writer を共有する。detached 述語・viewport・context lifecycle は変更せず、新しい状態は持たない |
| `touch_input.rs` | 静止画 egui viewport と native video presenter が共有する、接点集合・所有・tap zone・pinch/pan/scroll の純粋な認識器 |
| `touch_debug.rs` | `MIV_TOUCH_DEBUG=1` の入力源診断。Win32 pointer/mouse source に加え、native presenter / HUD の stream 所有、座標変換、認識コマンド、promoted mouse 破棄を source 別に記録する |
| `app/recursive_snapshot_scan.rs` | 複数実フォルダを再帰列挙する snapshot view 共通 walker。cancel、深さ上限、reparse point 回避、重複 root 排除、`GlobalIoSemaphore` Normal priority、chunk sort を共有する。サブ展開・スマートフォルダ・AI のフォルダ対象件数は利用者が開いて待つ前面処理なので `ActivityGate` を受け取らず、背景インデクサ向けの idle 待ち・一時停止を適用しない。可視サムネイルの High I/O には譲る (§1.990 / §1.994) |
| `app/subfolder_expansion.rs` | 現在地以下の画像 / 動画、ZIP/PDF 本体、設定上の画像フォルダ本を平坦化する一時 snapshot view。画像フォルダ本は通常一覧と判定述語を共有し、設定 OFF では画像を個別項目に保つ。共通 walker で走査し、prepare worker で metadata・コンテナピン・表示順を構築する |
| `app/top_level_grid_view.rs` | 通常一覧、検索、★固定、サブ展開、スマートフォルダ、閲覧履歴、レーティング一覧が共有する最上位 grid surface の単一 ownership と完全な復元 snapshot。スマートフォルダでは root の表示順、現在 entry、entry 内 current / Backspace stack を所有する。既存の個別 active flag は描画互換用に残す |
| `app/smart_folder.rs` | 保存済みスマートフォルダの複数ルール / root 走査、フォルダ / 画像 / 動画 / 音声 / ZIP / PDF / 対応アーカイブ収集、物理フォルダ単位の同名正規化、ルール OR 条件適用、現在の全体ソート順と保存済みグループ化単位による prepare、snapshot 履歴復元、進捗 / cancel / stale generation 破棄を担当する。同名動画 sidecar は full-path key の snapshot として表示へ渡す。prepare worker は exact key の編集状態、変換アーカイブ対応、catalog、固定代表を一括準備し、UI install に同期 DB I/O を残さない。ソートだけの再構築は同一 snapshot generation の正規化 key 配列・採用 entry index・sparse metadata と共有 catalog cache を再利用し、DB を再照会しない。metadata DB の書込完了境界で revision を進め、古い cache / 完了結果は論理的に失効させる。巨大な旧 cache、revision / tombstone / generation / 表示定義の不一致で採用しない完成済みprepare結果、cancel時のpending receiver内に到着済み結果と大件数確認待ちsnapshotは、type-erased payloadとして専用 workerへ渡しUIスレッド外で破棄する。検索 / ★固定との相互排他は入口と worker 完了時の両方で検証し、検索結果・検索由来 Snapshot・進行中 smart から別の最上位ビューへ直行するときは復元なしで元 `TopLevelGridRestore` を原子的に移譲する。実フォルダ entry を開いた後の scope は `TopLevelGridView::SmartFolder` に残し、親移動と Ctrl+↑/↓ を entry root 内へ制限する。削除 tombstone は scan/prepare 世代と照合し、成功 snapshot 採用まで破棄しない。通常一覧のソート順・サムネイル / 詳細表示は定義へ保存も上書きもしない |
| `collection_store/{runtime,db,model,text,export_all}.rs` | `collection.db` の単一 actor と immutable snapshot。名前・参照・手動順 / 通常ソート / シャッフルを revision 付きで管理し、10,000 件の追加上限、起動時検証と実変更前の世代バックアップ、単一 read transaction の全件書き出しを所有する。UI は actor の結果を非同期で受ける |
| `ui_dialogs/collections.rs` / `app/collection_grid.rs` / `app/collection_navigation.rs` | 作成・追加・取り込み・書き出しの単一 UI operation、Collection root の表示と戻り先、最新有効順への navigation を分担する。準備と実 target の確認は worker に置き、別 viewer context の選択・スクロール・worker に触れない |
| `collection_store/prepare.rs` | PC と Remote が共有する prepared 順序・表示設定 key の判定と、物理参照の分類。PC の同 revision / 設定での再利用と Remote の session 内再利用を同じ契約へ揃え、実際の移動先は採用前に再確認する |
| `remote_ipc/persistent_collections.rs` | 認証済み Remote session に対して公開可能な永続コレクションを読み取り専用で準備し、route・媒体別位置・seek・path guard を検証する。session と明示更新を含む有界 cache は prepared / full wire facts に限り、実 target と認証は要求ごとに再確認する |
| `app/tests.rs` | `App` 周辺の unit test / App-level 状態機械テスト |
| `remote_ipc/collections.rs` | mIV Remote のドライブ一覧・閲覧履歴・ブックマーク・本棚・レーティング・スマートフォルダを既存 read model から構築する。collection 内の通常画像は実親フォルダごとに catalog を 1 回 read-only open して source dimensions を一括参照し、本体共通の見開き builder から address-based `page_groups` を返す。collection には永続 spread key を作らず、Remote session の指定と non-book 既定だけを解決する。 |
| `crates/remote-web/web/app.js` (collection reading) | コレクションの通常画像は親フォルダへ遷移せず取得済み一覧を viewer 文脈に保ち、core の address-based `page_groups` をコンテナと共通の install 経路へ渡す。コレクション画像 hash は種別・任意 ID・画像 path を保持し、再読込時は一覧を再評価して同じ画像を復元する。 |
| `remote_ipc/ai_job.rs` | mIV Remote AI の job registry、13 状態、ページ別 `Ready` / `NotApplicable` outcome、typed terminal、10 分 result / metadata 保持と tombstone、idempotent request identity、executor trait を所有する。job ごとの `RemoteAiJobLease` が `SessionOperation` を executor 終端まで保持して disconnect / supersede / background expiry の drain barrier に参加し、fake executor test が GPU 無しで lifecycle を固定する |
| `remote_ipc/service.rs` | 保存済み `remote_service_enabled` の即時切替、`tailscale serve --bg <port>` の明示操作、PIN hash を保つ全端末の認証失効、`mimageviewer-remote.exe` の所有を専用 worker に閉じ込める。UI thread は希望状態を channel へ送るだけで、認証ファイル I/O、外部コマンド、spawn / kill / wait を行わない。実行ファイルは core と同じディレクトリから解決し、同じ `--data-dir`、共有既定値から本体が決めた `--port`、管理用 marker を渡す。serve 設定成功時と全端末失効時は child 再起動で remote-web に新しい状態を読み直させる。stdout は Bearer token を含むため破棄し、stderr の起動失敗・版不一致だけを型付き診断へ変換する。core 自身が spawn した `Child` だけを終了し、外部起動プロセスは所有しない |
| `crates/remote-web/web/app.js` | mIV Remote SPA。`gridHash` ごとの scroll / 明示復元アンカーを 64 件 LRU で持つ。復元アンカーは未操作でも 0 を持つ操作カーソルと分離し、一覧 DOM の破棄時保存、親復帰、画像・動画 viewer のページ更新を同じ復元経路へ集約する。一覧の並べ替え候補・ラベル・現在値は core の `SortOrder` 応答だけから描画し、本として固定されたページ順や固定コレクションでは理由付きで操作を無効化する。画像 viewer / 補正 panel / 本単位の表示トリム panel に加え、「端末の設定」で選ぶ端末別の静止画画質（高品質 8192 / 標準 4096 / 軽量 2048 / 最軽量 1024）、同一 target の前方 3 / 後方 1 ページ先読み、server-owned AI model catalog の選択、現在の見開きだけの自動 AI 開始、phase / page / stage / tile 進捗、取消、foreground polling と backoff、background 停止、recoverable 復帰を所有する。画像 viewer は要求位置と描画位置を別値で持ち、タイトル・ページ番号・シークは要求位置から即時導出し、描画位置が追いつくまで暫定表示にする。ページと AI result は JPEG を decode し、完成 result は Ready ページをすべて decode してから見開き DOM を一度だけ差し替え、NotApplicable ページの元画像を保持する。単ページ・見開き・補正プレビュー・AI result は、core が画素生成境界で確定した response identity を blob 化・cache 格納・DOM 差替えより前に要求 identity と照合し、不一致を表示せず通常段 telemetry に両 identity を残して自動再取得しない |
| `crates/remote-web/web/document-double-tap.mjs` | 文書全体の browser double-tap pair 観測を単一 owner に集約する。`command-core.mjs` の時間差・距離による純粋な pair 判定を使うが、成立した 2 打目を含むどの `touchend` も止めない。button / link / input / 素の要素を分ける selector 表は持たず、移動 gesture と複数接点だけを pair 候補から外す。任意 callback には直前 tap からの時間・距離、認識有無、常に false の抑止・除外値、`cancelable` を固定形式で渡し、telemetry と相関 policy は app 側が所有する。browser zoom の制限は viewport meta が所有する |
| `crates/remote-web/web/service-worker.js` / `offline.html` | standalone 起動時の接続不能案内。保存対象は利用者画像を含まない案内 HTML 1 件だけ。top-level navigation を network-first で試し、通信失敗または 5xx のときだけ案内を返す。JS / CSS / 認証 / API / thumbnail は fetch handler の対象外で、既存 asset-token 更新通知とも分離する |
| `settings.rs` | 設定の永続化 API (`Settings::load` / `save`)。Phase 3 で SQLite 経路に切替 (= `settings_db::boot_settings_db` / `with_db_result` 経由)。旧 JSON 経路 (`try_load_with_recovery` / `rotate_backups` / `write_atomic` 等) は `#[allow(dead_code)]` で残置 (将来削除予定) |
| `context_menu_model.rs` / `ui_dialogs/context_menu.rs` / `native_context_menu.rs` | grid / fullscreen の右クリック項目を `MenuNode` の単一定義から構築し、通常は Win32 `HMENU`、構築失敗時だけ egui へ描画する。可否判定済み tree に `ContextMenuLayoutSettings` を適用し、stable ID を持つ静的 leaf だけを同一階層内で表示・並べ替え、直前の separator は内部で継承 / 表示 / 非表示を保持する。環境設定「右クリックメニュー」は固定の確認場面を同じbuilderへ通し、継承値を実際の表示 / 非表示として案内する。場面選択は保存せず、対象外・非表示の項目には表示可能な別場面もbuilder結果から示す。並べ替えは actual ID とnode payloadを一緒に移し、継承separatorは移動先slotのsection、明示separatorはitemへ追従する。外部ツール群、Open With submenu、関連付けアプリ群は元位置と内部順を保つ固定枠で、Windows Shell 群も従来どおり末尾に置く。未知 / 重複 / 親違い ID は無視し、新 ID は canonical 位置へ補完してから separator と空 submenu を正規化する。仮想項目と仮想混在選択は mIV 項目だけの native menu とし、実項目の Shell 項目は既定で末尾の「Windows のメニュー」へまとめる。`QueryContextMenu` はそのサブメニューの `WM_INITMENUPOPUP` まで遅延し、設定で従来の同階層表示へ戻せる。外部ツールは登録済みの全ツールを平坦に並べ、フォルダー背景とコンテナー項目では対象だけをコンテナー 1 件へ切り替える。ZIP / PDF page では一時ファイルを渡す tool を有効にし、`OriginalFile` の tool だけを理由付きの disabled 項目にする (隠さない)。native menu は同じ window subclass の `WM_MENUSELECT` から command ID を追跡して理由の tracking tooltip を出し、egui fallback も disabled hover で同じ理由を出す。実体化不能な項目を含む集合は部分実行せず全体を拒否する |
| `external_tool.rs` | 外部ツール登録モデル (`ExternalTool`、安定 `ExternalToolId`、起動型と対象ポリシー)、発火面 + checked + `current_grid_order()` の純 resolver、Grid 専用固定スロット、右クリック、表示時点 snapshot のピッカー、コンテナー背景を所有する。単一の準備 owner が一覧 index / 所有 context / items generation / typed source identity を保持し、表示順の列挙・Stack 展開・編集 snapshot を 1 frame 最大 128 entry / 2ms に分割する。RealFile はページ探索をせず、旧内部入口のページ照合も要求ごとの source map で O(M+N) にする。所有 context の変更・終了だけが準備を取消し、別 context を無効化しない。Stack / 見開き展開後の正確な件数で確認・上限を判定し、実体化は既存 worker が行う。具体的 source 確定後は明示 cancel / supersede と materializer generation の契約を維持し、frame tail の UI launch ACK 後だけ起動する。引数は先に分割し、`{files}` を N 個の `OsString`、`{file_list}` を起動ごとの固定形式リストのパスへ展開する。リストの検証・書込み・close は worker、成功時だけリストと参照メディアを process 所有へ移す。見開きは読み順の 2 件または左右 source / 編集 context の `MergedSpread`、動画 CurrentFrame は要求時点の提示済み PTS から実体化する。Executable + Batch の長さ検査と既存 Association / OsDefault の意味を維持する |
| `materializer.rs` | 外部プロセスや将来の D&D / file clipboard が使える汎用の実ファイル化境界。実画像 / ZIP entry / PDF page / 動画フレーム / `MergedSpread` と `TempEdited` / `TempOriginal` / `OriginalFile` から、元 path、元 bytes のコピー / 展開、または PNG を決める。**出力の形は編集の有無で変えない** (`TempEdited` は常に焼き、`TempOriginal` は常に元バイト列)。動画フレームは `video::screenshot::capture_frame` (クリップボードコピーと同じ helper) で worker 上に decode する。見開きは `MaterializePageEdits::Spread` の左右を worker 上で個別に decode・選択段まで合成してから結合する。補正 DB の read-only snapshot、`CompositeSource` + `BakedEditSnapshot`、PDF 長辺、AI を含む段選択を処理する。単ページは source / 出力 stamp と完全な編集 fingerprint で process 内再利用し、見開きは不完全な単一 stamp を作らず常に再合成する。`create_new` で atomic claim した request-owned RAII temp lease と process-owned reuse の分離、成功時 handoff、世代 cancel、dead-PID / 起動前から存在する現 PID 名の孤児回収、終了時 cleanup、basename sanitize と reparse point 非追従を所有する。リスト成果物は画像 cache key / stamp を持たず、API 自身で directory 初期化後に一意名を予約し、UTF-8 BOM なし・CRLF・厳密な絶対パスを行単位で書く。keep_temp は成功したメディアとリストの終了時削除に適用する |
| `content_identity.rs` / `content_identity/restore.rs` / `app/content_identity_detection.rs` / `app/content_identity_restore.rs` / `ui_dialogs/content_restore.rs` | 物理ファイルの size / 先頭 hash / 全体 hash 台帳と、通常の物理フォルダを開いたときだけ動く 3 段照合。schema 作成 / upgrade は `PRAGMA user_version` の単一 gate が担い、失敗は空 index でなく typed `Unusable` state + 利用者通知にする。`has_restorable_content` が復元元と検出 hash cache を分離し、段 0 の size 索引には復元元だけ、全 ledger key 集合には cache 行も載せる。folder-open backfill は 5 種の edit presence があり全 ledger key 集合に無い物理ファイルを容器単位で dedup し、`ViewingState` として記録する。backfill と段 1 / 2、metadata、SQLite は Low-priority worker に閉じ、folder 切替で cancel する。設定 OFF では検出と backfill の両方を開始せず、編集確定時の A1 記録だけは継続する。同一 size / mtime の再訪は cache hash を使ってファイルを読まない。検出結果は folder key + items generation で current 判定し、非モーダル復元ウィンドウが folder 単位で保持する。復元 worker は選択候補すべての mapping を集約して共通 `STORES` を 1 回だけ走査し、identity 更新と runtime state 読み出しも batch 化する。完了 report の sidecar mirror / presence / cache invalidation を UI owner へ適用し、物理フォルダが current のままなら rename と同じ `current_folder` prefix から idx-keyed page edit state を再 hydrate し、検索・snapshot 等へ遷移済みなら clear のみにする。`comic_docs` の no-row sentinel、`rotation_cache` の `None`、materialize 済み edit-preview thumbnail は実際の destination page key だけを未読 / 再要求へ戻す。同期 sidecar flush は行わない。ウィンドウ描画と背面入力 block は同じ fullscreen-aware 可視性述語を共有する |
| `ui_fonts.rs` / `ui_font_catalog.rs` | v2.7.0 UI フォント基盤。前者は日本語の正立した選択 face + 記号 / 絵文字 / CJK fallback、動画・音声の固定サイズ HUD label 用の既定 family を含む `FontDefinitions`、実メトリクス由来の縦位置補正、atlas resync 用 cache を所有する。fallbackの旧入力・旧clampを保ち、案Aで0.38のprimary基準線へfactor換算して0.37に近づける。2026-12-15夜の利用者決定により、0.38の丸め順序と縦約1pxの差を受け入れ、vendorのフォント互換経路・設定は持たない。COLR中心のラスタ計測や専用process cacheは持たず、既存のフォントI/Oと定義buildは `ui_fonts/font_definitions_build` で観測する。後者は worker からシステム font / TTC face を列挙し、日本語 coverage と upright style の判定、ユーザー font 取り込み、プレビュー raster を行う |
| `settings_db.rs` | 設定永続化 SQLite バックエンド (`%APPDATA%/mimageviewer/settings.db`)。spec §5 の起動決定木 (`boot_settings_db`)、世代バックアップ (`SettingsDb::rotate_backups` で `bak1..bak10`)、JSON migration (`migrate_from_settings_json`)、quarantine (`quarantine_db_files`)、save 抑止フラグ (`save_suppressed`) を提供。詳細は [docs/settings-sqlite-migration.md](settings-sqlite-migration.md) |
| `auto_aspect_cache.rs` | サムネイル比率 Auto モードのフォルダ別前回確定値キャッシュ (`%APPDATA%/mimageviewer/auto_aspect_cache.db`) と Collection ID 専用 table。Collection 側は App 全体のメモリ map と単一非同期 SQLite actor が読み書き・整理を所有し、root prepare の期限付き Get から初回実 rows 描画前に復元する。キャッシュ管理は両 table の件数・古い行・全件を合算し、個別フォルダ削除はフォルダ側だけを対象にする |
| `data_dir.rs` | build flavor の既定値と `--data-dir` からデータ保存先を一元解決する。設定読込後の起動案内向けに UNC を文字列判定し、Windows の割り当てドライブは `GetDriveTypeW` でネットワーク上かを判定する。案内を抑止した保存先との同値比較も所有する |
| `explorer_integration.rs` | Windows Explorer 連携。SendTo Known Folder (`FOLDERID_SendTo`) を解決し、ShellLink COM (`IShellLinkW` / `IPersistFile`) で per-user の `mImageViewer.lnk` を作成・削除・状態確認する。launcher から起動された core では `MIV_LAUNCHER_EXE_PATH` を優先して配布用 `mimageviewer.exe` を登録先にする |
| `keymap.rs` | キーボード割り当ての `KeyAction` / `Chord` / parser / Action 定義 / egui exact-match / native VK 判定 helper。現在の正本は `Settings.keymap` (`settings.db`) で、旧 `%APPDATA%/mimageviewer/keymap.ini` は初回起動時に 1 回だけ取り込んで `keymap.ini.imported*.bak` へ退避する。`keymap.ini.default` は Action 名と既定キーの参照として起動時に更新する。フレーム中にファイル I/O はしない |
| `key_input.rs` | Windows の subclass 済み HWND と `ViewportId` の単一 registry、送信元 HWND / viewport 付き `KeyEdge` queue、viewport 必須の consume / pressed / frame-state / Enter-held API を所有する。main は `ROOT`、fullscreen / detached は安定した viewer viewport ID を登録し、`WM_NCDESTROY` で対応と同じ HWND 由来の未処理 edge を同時に除去する。未登録 HWND は invariant 違反として記録し、互換側の `ROOT` だけへ配送する。テスト用の typed navigation timeline もここだけが所有し、ROOT input plugin で同じ materialization から viewport-routed `KeyEdge` と egui key event を fan-out する。level 読み取りは `PhysicalKeySlot` chokepoint を通し、timeline 非 armed 時は従来どおり OS 状態を返す |
| `keyboard_input.rs` | viewport pass 単位の `KeyboardOwner` / `TextInputPhase` / `TextInputClaim` / `ShortcutPermit`、FS 固定 Esc / 矢印用 `FullscreenRawKeyPermit`、typed text-input claim と id snapshot だけを受ける純粋な所有者決定、pass cache、既存 App / Keymap 判定への互換投影を所有する。不純な snapshot 収集は `App::keyboard_ownership_snapshot` だけが担い、draft state を所有権に使わない。helper-managed field の focus が begin-pass key 処理で一時消失した pass は `FocusRecovery` が shortcut より優先する。FS raw permit は TextInput 全 phase を拒否し、非テキスト `FocusedUi` はスライダーに矢印を奪われないよう許可する |
| `egui_focus_policy.rs` | 共有 `egui-ime` の全域 Tab policy を再エクスポートする本体の入口。最初の widget 登録前に focus traversal を常に取り消し、Tab event は keymap / TextEdit の owner に残す。本体の登録順・既存テスト・viewport ごとの IME 出力引継ぎは変更しない |
| `crates/egui-ime` | egui のみ依存する入力補正。各 Context の単一 plugin が viewport 別 composition を保持し、非空 Commit のない取消へ空 preedit を補う。viewport 消滅で当該状態を破棄し、focus 喪失で shortcut claim を終了しつつ取消の終端待ちを保持する。Windows の allow_ime が true のとき、egui-winit は Process press を遮断する。本家 0.34.0 #7967 の HashSet を物理キーごとの Hidden / Forwarded に置換し、配送済みは後続の Process repeat でも保持する。release は allow_ime にかかわらず状態を除去して Hidden のみ遮断、focus 喪失で全状態を消す。single-line helper、viewport / widget 別の次 pass 限りの retry、直前 pass の focus contract と read-only snapshot / pending event 最終状態の投影を所有する。focus 復帰は key ownership と分離し、pointer 無し・他 widget focus 無し・composing または Enter / Escape 無しで判定する。初回 focus 用の呼び出し側 latch は書き換えない。矢印 lock とホストが選ぶ全域 Tab policy も共有する。本体・エディタが同じ実装を使う。エディタの登録口は `musicvideo-ui::install_input_policy` で、ラボの `setup_egui` と headless Context が最初の pass 前に登録する。ホストの診断・keyboard owner・logger は知らない。設計・移植記録は [IME 計画](ime-process-keys-plan.md) |
| `ime_focus.rs` | 共有 `egui-ime` の本体向け facade。既存の helper 引数・戻り値と App / presenter の参照入口を維持し、helper 描画前の診断開始と描画後の widget 観測を接続する。focused または直前 pass で focused だった helper field の key press に、widget id、focus 前後、keyboard owner / phase、side-panel close call site を `[text-input-key]` へ記録する。文字マスク・Sensitive redaction、通常 record の process あたり 1 MiB 予算と異常 record の継続は本体が所有する。理由付き allowlist 以外の本体 raw TextEdit を unit test で禁止し、共有クレートも構築境界と fixture の件数を検査する。全域 Tab policy の登録、App の viewport 入口と owner 決定は従来の本体に残る |
| `assigned_route.rs` | KeyActionと既存RingActionIdの対応、全10画面の候補・保存・実行可否と理由、継承と画面別上書きの解決。パッドX+方向はリングと共用 |
| `app/assigned_action.rs` | `run_assigned_action` が割り当ての実行入口。押下元・表示先の所有者とrepeatを確かめ、画面ごとのキー本体へ配送し、移動や閉じる結果を同じpassの所有者へ返す。既存IDの実行経路も維持する |
| `operation_customize_share.rs` | 操作カスタマイズ (`keymap` / `ring_shortcuts` / 上部 `menu_layout` / 右クリック `context_menu_layout` / gamepad) の共有 JSON、未知項目の警告付き正規化、実効チョード単位の差分計算を担う純ロジック |
| `settings_transfer.rs` | 環境設定の持ち運び。全 Settings field の一つの分類 policy から転送対象 projection / 検証 / draft 適用を生成し、形式 v1 の JSON だけを処理する。App 内の環境設定・操作カスタマイズの大きな draft はそれぞれ Box に収納し、既存の寿命を保つ。設定の復元画面が一つの転送状態を所有し、worker は App / DB を持たない。確定済み設定を書き出し、取り込みは検証成功後に環境設定の draft へ反映し、既存 OK で確定する。分類・所有・既存 OK の限界は [settings-export-import-plan.md](settings-export-import-plan.md) |
| `settings_restore.rs` | 設定全体の世代復元に加え、過去世代を一時ディレクトリへ読み取り専用展開して操作カスタマイズだけを抽出し、取り込み前の `.mivkeys.json` 自動退避を管理 |
| `books.rs` | 製本機能と source-based headless compositor。製本ルート直下の通常フォルダを本として扱い、`0001_元名.ext` のページ保存、通常画像/ZIP 内画像の無加工コピー、補正/PDF/動画フレームの焼き込み追加、2 パス temp rename による並べ替えフラッシュを担当する。`CompositeSource` + `BakedEditSnapshot` の適用順、Ctrl+E の conceal / crop override、合成寸法予測は単枚・一括・製本・外部ツールで共有する |
| `book_order.rs` / `app/book_shelf.rs` | 本棚順のversion1 JSON、名前順/手動順resolver、上限付き読取と原子的保存、root存在/内容/所属集合の照合。App共通のroot/epoch/revision付きsnapshot、読込失敗終端、即時表示・単一latest writerと終了待ちを所有する。通常一覧・Remoteは同じresolverを使う |
| `book_append_undo.rs` / `app/book_append_undo.rs` | §1.373の追加出力receipt・本全体の構成と出力stampの照合・exact generated pathsだけのごみ箱取消を担当する。App側は既存BookOpPendingの受付／metadata copy／Undo終端へ接続し、後続mutationの受付revisionでreceipt資格を管理する。ごみ箱移動成功は各pathのPostDeleteItem結果で判定し、成功分だけ既存guarded purgeへ渡す |
| `app/book_append_refresh.rs` | §1.373 R4の自動観測配送と同一operationのrefresh annotation。source contextによる取消資格と、adoption owner・items世代・scan設定による一覧採用資格を分離し、既存folder scan / refreshのownerで完了結果を配送する |
| `clipboard_capture/` | App が process に 1 つ所有する画像・HTML の取り込み。`mod.rs` が不変設定・最新通知・検出時の HTML snapshot・typed event と手動要求を所有し、`native.rs` が listener / reader / 自動画像保存 worker、`popup.rs` が非アクティブ Win32 / GDI 小窓を担当する。`data.rs` は形式分類・上限付き画像デコード・ファイル名・保存公開・Zone.Identifier、`html.rs` は CF_HTML の context / fragment 分離と候補抽出、`fetch.rs` は App 所有 `CaptureFetchService` の固定 4 worker、session ごとの Agent / resolver / pool、原本ハッシュ・一時予算・背景保存・cleanup を所有する。既定保存先は起動後に背景解決し、通知は reader 上で 300 ms 合流して sequence / 世代を検査する。DIB 解釈は製本と共有し、寸法制限は取り込み入口だけで適用する。切り取り表示や viewer bundle から独立する。詳細は [clipboard-capture-plan.md](clipboard-capture-plan.md) |
| `ui_dialogs/clipboard_capture.rs` | App 所有の `CaptureSelection` と `Fetching` → `Saving` のモーダル。監視小窓・Ctrl+V の HTML snapshot を同じ受付へ集約し、現在の実フォルダ / 自動取り込みの月別フォルダを intent で区別する。原本内容による統合・最小サイズ・選択・取得失敗の表示・1 frame 最大 2 枚の texture upload・保存中の閉じる操作拒否を担当し、背景サービスの完了をメインのトーストへ返す。最小サイズは live Settings へ反映し、既存の設定保存境界で永続化する |
| `window_activation.rs` | トレイ・2 重起動・取り込み event を受理した App が共有するメイン HWND の前面化。小窓 thread は前面化しない。配置スロットの lock を外してから、非表示・通常の最小化・表示中を分けて復帰する。App の `sync_after_restore` と viewer の経路は既存の所有者に残す |
| 同上 (§1.1439) | トレイの終了とインストーラの shutdown event が `post_main_window_close` を共有する。非表示の場合は DWM cloak → `SW_SHOWNA` (最大化・最小化状態を保つ非前面化表示) → `WM_CLOSE` の順に処理し、通常の終了と設定保存へ合流する。表示中の場合は `WM_CLOSE` のみ。終了直前の状態読取り・保存を今の経路に揃える |
| `book_fs_journal.rs` | 製本の改名・並べ替え・別本移動を crash-safe な filesystem step plan として実行する。永続 temp 名、copy/move の SHA-256 identity、冪等な forward / rollback 判定を所有し、phase と進捗の SQLite 永続化は `book_bookmarks.rs` に委譲する |
| `reading_history_db.rs` | 閲覧履歴 (`%APPDATA%/mimageviewer/reading_history.db`)。ユーザーが開いた画像本 / 動画 / 音声を MRU として保持し、`reading-history-writer` で upsert / prune、メディア進捗更新、file metadata 補完を行う |
| `rename_key_migration.rs` | アプリ内リネーム後の path-keyed 永続データ移行と回復ジャーナル、および content-identity 復元用の非破壊 copy。rename / hard purge / copy は同じ `STORES` descriptor を正本とし、copy は `unique: true` のストアだけを `INSERT OR IGNORE` で複製する。copy の generic SQL は store 非依存のまま、`rating.source_path`、`reading_history.path`、edit-preview の所有 WebP + path 列を per-store fixup する。descriptor transaction の成功境界は path-keyed snapshot の共通 mutation effect も生成し、`edit_origin.file_key` の rewrite / delete 完了時は App が旧 content-identity index を Loading で gate して Low-priority cancellable worker から全件再読込する。未完了 rename 集合の正本は App の in-flight + FIFO queue + boot-retry に置き、ジャーナル書き出しは App-global の単一 latest-value worker が直列化する。起動時の初回 enqueue / poll 前だけ同期 load し、終了時は最新 revision の完了まで flush する |
| `metadata_cleanup.rs` | 明示操作の孤児メタデータ整理。`rename_key_migration::STORES` を正本に path-keyed DB を worker で走査。祖先の到達性は symlink_metadata と reparse 参照先の metadata で判定し、走査中だけフォルダ単位でキャッシュする。フォルダごと無くなった行は本棚内も含め選んだときだけ整理し、残る本のフォルダ・切断先・逆引き不能キーは保護する。製本の構造変更とは双方向に排他し、削除直前はキャッシュなしで同じ分類か再確認する。削除した Orphan はディスクと App のサイドカーからも除く。mIV 削除後の `delete_purge_journal.json` は従来どおり直上の親が到達可能な Orphan だけを共通 hard-purge で再試行する。読書位置は対象外 |
| `logger.rs` | ファイルロガー (`mimageviewer.log`)。常時記録 + 16 MiB ローテーション |
| `native_exception_log.rs` | Windows first-chance 例外を専用 sink へ best-effort 記録。起動時に open、handler は CAS・固定バッファ・core 整形・raw WriteFile 1回。ヒープ・Rust TLS・ロック・スタック取得なし |
| `diagnostics.rs` | 診断 zip 書き出し (`export_diagnostics_zip`)。logs ディレクトリのログ群 + システム情報をまとめてデスクトップに保存。環境設定「開発者」タブから呼ばれる |
| `stats.rs` | 読み込み統計の集計 |

ROOT/Main の §1.999 専用メニュー（候補とその submenu・祖先・階層表示の場所履歴）だけを、
パンくず module が retained popup ID と既存列挙要求から識別する。新しい所有 flag／registry は持たず、
snapshot の一時入力 `breadcrumb_popup_open` から既存 pass cache の `KeyboardOwner::MainPopup` に統合する。
Modal → TextInput → MainPopup → FocusedUi／ApplicationShortcut の順とし、実入力欄の確定・IME は維持する。
shortcut phase・共通 keymap・main raw 操作・
Everything／編集履歴の permit が同じ owner に従い、個別入口に popup flag を足さない。
ROOT embedded viewer と別 viewport の Fullscreen surface はこの分類から除き、閲覧側の既存 popup 規則を使う。
既存の main メニュー・dropdown・filter・入力欄 context menu も分類対象外とし、以前の操作を維持する。

2026-08-09 以降の `crates/remote-web/web/app.js` は、前方 3 / 後方 1 の要求解像度を維持したまま
先読みを同時最大 2 件にし、最大見開き 2 + 前方 3 + 後方 1 を 8 MiB/ページで保持できる
48 MiB 下限を持つ。DOM 適用境界は `page_display` telemetry に要求ページ、seek label、
候補 / 適用 HTTP request ID、非適用理由を path と session capability なしで記録する。

### グリッド / サムネイル / フルスクリーン

| モジュール | 役割 |
| --- | --- |
| `ui_main.rs` | メイン画面のグリッド描画とクリック/ドラッグ処理 |
| `thumb_overlay_layout.rs` | サムネイルの四隅badge・中央title・下端meterの純粋な計測/予約。§1.677の種類iconはセル枠左上(4,4)ptの24pt slotを最初に予約し、他の表示が避ける。既存markの縮小先も同moduleの純粋配置で決定する。同scaleでは全候補の最短距離から2*sqrt(2)/実効PPP以内を近距離として縦移動の小さい候補を優先し、1物理px程度の描画境界差で行が変わるのを抑える |
| `app/grid_paint.rs` / `ui_details_icon.rs` | 共通セル描画とhit領域、型別のベクター図形。種類iconの形を詳細一覧と共有し、小背景の4分類は並べ替えの`grid_item::display_kind`から導く。配色は`os_theme`、描画は渡された`Ui`の文字色を使う。画像fit・ロード要求・Remoteは変更しない |
| `ui_pinned_search.rs` / `app/pinned_search.rs` | 4種類の常設検索入力の幅・純粋描画と、既存検索への単一transaction・Esc router。結果/worker ownerは追加しない |
| `ui_dialogs/smart_folder_editor.rs` | 名前だけのスマートフォルダ作成、現在の実フォルダ + facet 条件をルールとして追加する確認 UI、ルール / グループ化単位の管理 UI。場所 / AI / 画像色など保存対象外の条件を明示する。管理中のテキストはローカル draft に保持し、フォーカス離脱・選択変更・ダイアログ操作の確定境界でだけ Settings 保存と対応 worker / snapshot の無効化を行う。終了・トレイ退避の共通保存境界では有効 draft を Settings へ確定するが worker は開始せず、トレイ復帰時だけ遅延した副作用を1回適用する |
| `ui_fullscreen.rs` | フルスクリーンビューポート (`show_viewport_immediate`)。描画テクスチャの優先順位はここで決定。見開きのcanonical `SpreadDisplayUnit`はpage列と形成理由（paired / 本当に相方がない / 横長境界 / 非ペア境界）を同じcache tokenで所有し、共通compositionだけが端の単ページ配置を解決する。paged、F12、連結読み、holdover、Remoteはtyped placementを消費し、縦横を再判定しない |
| `ui_fullscreen/in_page_scroll.rs` | 通常のページ単位表示の方向・N/Zスクロール。context 所有 `FullscreenPageLayout` の描画済み単位・幾何入力・実効倍率を照合し、既存pan制約を通した候補だけを書く。新しい持ち越し要求は作らず、遅延ホイールも受付時に照合済みの印を保持する。詳細は [§1.474の設計](fullscreen-in-page-scroll-plan.md) |
| `ui_fullscreen/assigned_image_action.rs` | 画像の割り当て操作とキーの共有本体・受付。既存の script-slot 経路を操作へ広げ、同じ pass の描画所有者で表示対象を照合して `FsKeyAction` に合流する |
| `ui_fullscreen/assigned_video_action.rs` | egui 動画・音楽の操作別受付と追加の共有本体。A3 の結果・表示識別・描画所有者への経路を共有する |
| `page_overview.rs` / `ui_page_overview.rs` | viewer所有のClosed／Open、実ページprojection、stamp、cursor／仮想行／RTLの純粋モデルと共通描画。描画はstamped commandを返し、I/Oやページ移動を実行しない |
| `app/page_overview.rs` / `app/detached_page_overview.rs` / `ui_fullscreen/page_overview.rs` | 一覧の適格性、root／detached入力所有、passive投影、bounded前面需要、既存LatestSeek着地を接続する。入力stampと実際のactive ownerを別々に検証する |
| `seek_ruler.rs` | 静止画 / 本のページ数と動画 / 音楽の duration から、トラック幅に収まる 1 / 2 / 5 系の目盛り位置と大小区分を生成する純ロジック。3 面の共通寸法・低コントラスト色も所有する |
| `page_dims.rs` | 一度判明したページ寸法を GPU texture の生存期間から分離して保持する generation 付き CPU cache。`ViewerContextBundle` 所有で、同じ idx の別 items へ寸法を誤適用しない |
| `source_coverage.rs` | §1.165 B1 の素材の収録範囲。`SourceCoverage::{FullSource, Known(EditPreviewGeometry), Unknown}` が通常素材・生成由来が既知の編集 preview・旧行を区別する。正規座標の元寸法、切り出し前 raster 寸法、実整数 pixel bounds を別に持ち、現在 crop と独立した UV を供給する。Unknown の代役可否は共通 typed policy 一か所で解決する |
| `fullscreen_specified_scale.rs` | `FullscreenFitInput` が legacy fit と指定値＋`FullscreenFitBasis` を型で区別する。A（canonical aspect）と O（AI 前の物理原寸）を正規化し、任意軸の％ / logical px、合成 unit の実効 gap、既存倍率制限と指定方式だけの自動 5 倍上限を純粋計算する。PDF の O は page metadata と既存 Original 長辺 / native cap から解き、現在 raster へ依存しない |
| `displayed_image_transform.rs` | identity に依存しない `DisplayedImageGeometry` が fit descriptor / scale limit / trim / 90 度・free rotation / 通常または Z の zoom-pan から paint・hit・UV rect、source↔screen 写像、total scale を一度に解決する。指定方式の `layout_full_image_rect` は A/O 由来の安定した fit 枠で、実 raster の縦横比丸めは枠内の contain と sampling へ閉じる。ページは `DisplayedImageTransform` が page idx を付け、類似候補はページへ偽装せず geometry を利用する。見開き端の単ページは `SingletonSpreadPlacement` と同じページ寸法の仮想 2-slot canvasをlayoutにだけ持ち、page/sourceを増やさず既存 4 方式・SpecifiedScale と Z を解く。`FullscreenPageLayout` は各 viewer の最後に描いた Single / Spread / Continuous の transform を paint 順で保持し、`ViewerContextBundle` とともに交換する。navigator・ルーペ・範囲コピーはその viewer の layout を参照する。見開き・連結読みの配置計算自体は `ui_fullscreen.rs` が担当する |
| `vendor/egui` | egui 0.37.0の判定済みpointer release列、viewport別IME中断、寿命を持つ承認済み退役commandを所有。連続clickは上流の距離6points条件を採用する。実discard再pass直前の生成済みdeltaを、Contextに対応する既存backend rendererへ一度だけ移譲する。原本記録と差分は`vendor/upstream-provenance.json`とcrate内`PATCHES.md`を参照 |
| `vendor/eframe` | eframe 0.37.0。非表示・最小化時のlogicとFull UI pass、surface描画を別判定にする。承認済み退役をpass外で完結し、immediate子を含むdeltaは既存共有rendererで描画またはresource消費する。`max_texture_side`同期など既存差分も保持。App/tray/detachedの終了判断は既存ownerへ残す。正式経路と回帰は[egui更新計画](egui-0.37-update-plan.md)と各`PATCHES.md`を参照 |
| `vendor/egui-wgpu` | §1.931 の `DisplayColorTransform` と `DisplayColorPass` を追加。本体 viewport と native 動画 overlay の最後で表示色だけを変換し、capture は変換前を読む ([設計と検証状況](cvd-simulation-plan.md))。egui-wgpu 0.37.0 / wgpu 30のmanaged textureにopt-in GPU mipmapを追加するローカルパッチ。`TextureOptions::mipmap_mode`指定時だけ完全なmip chainを生成し、静止画の論理`TextureHandle` / cache構造は変えない。map化deltaの同一texture内順序を保持し、旧set/partial→submission→後発freeを完結させる。`Rgba8Unorm`生成器は比較callbackと360度パノラマにも共用。WindowsではPainterが全viewportのHWNDにdevice上限の外寸制約を所有し、初回取り付けと迂回resizeで実窓を補正・client寸法を再取得する。外寸制約はconfigureへ渡す物理client寸法をdeviceのmax_texture_dimension_2d以下に保つための保守的な設計で、再configure／Lost再作成も同じ不変条件に従う。device要求上限の既定8192は変更しない（§1.395）。上流license本文をcrate内に保持する |
| `ui_fullscreen/draw_icons.rs` | フルスクリーン上部バー / 動画 HUD のボタン・アイコン描画 helper、ファイル情報文字列 builder |
| `export_dialog.rs` | Ctrl+E エクスポートのダイアログ状態・worker・ファイル名衝突回避。UI は source identity / 編集 snapshot / preset を固定し、元画像の decode、選択段までの合成、見開き結合、画像エンコード、メタデータ転記は worker が担当 |
| `edited_clipboard_copy.rs` | 編集を反映した画像のコピー。Ctrl+E と同じ source / 編集 snapshot から、専用の焼き込み段までの合成・見開き結合・matte・CF_DIB 書き込みを worker で行う。App 全体の pending 1 本で置き換えを所有し、完了は結果 channel と ROOT repaint で通知する（常時 timer なし）。書き込みは共通 writer の mIV 世代と OS クリップボード世代で後のコピーを保護し、worker は編集 DB / sidecar へ書かない |
| `ui_helpers.rs` | メニューバー、ツールバー、アドレスバー等の共通 UI |
| `grid_item.rs` | `GridItem` 列挙型と `ThumbnailState` (Pending/Loaded/Failed/Evicted)。`GridItem::Stack { key, representative, count }` (v2.0.0) はファイル名スタックの畳んだ集約セル (ZipDir と同じ仮想コンテナ扱い = pin/snapshot/file-op/checkable/rating 対象外)。`arrange_grid_items` は実フォルダ / アーカイブ類 / 画像 / 動画・音声の設定行を全グリッド構築経路へ適用する単一チョークポイント |
| `filename_stack.rs` | ファイル名 prefix スタック (v2.0.0) の純ロジック。`StackMember`/`StackGroup`/`StackView` + `group_media` (末尾区切り文字の前でグループ化、動画は単独固定) / `materialize_aggregated` (集約グリッド) / `materialize_flat` (フラット読書フルスクリーン) / flat-index 写像 / `stack_jump_target` (Shift+↓↑)。I/O 無しで unit test 容易 |
| `filename_stack_ui.rs` | 上記の App グルー (bin-only)。トグル / 集約⇔フラットのビュー切替 (`swap_stack_view_items`) / `stack_try_open_from_grid` (集約セル → フラットフルスクリーン) / `stack_reconcile_after_fullscreen_close` (閉じたら集約へ戻す)。集約構築は `load_folder_with_scan` hook 経由。詳細は [filename-stack-plan.md](filename-stack-plan.md) |
| `thumb_loader.rs` | サムネイル並列ロード (WebP キャッシュ生成含む)。Folder 自動代表の再帰探索では子の非 Image pin を元ソースから生成せず、直上 catalog に完全一致の pin WebP がある場合だけ上位へ伝播する。再利用 WebP は完成済み cache origin として idle source upgrade を抑止する |
| `catalog.rs` | フォルダ単位の SQLite catalog。サムネイル WebP、PDF メタデータ、ZIP / 画像のみフォルダのページ数、動画・音声の長さ / 解像度 / コーデック / 確定読取失敗 (`video_meta`) を保持する。ページ数 cache は種別・mtime・file size・判定設定 fingerprint の完全一致時だけ再利用する。fingerprint はフォルダ走査が使うネイティブ対応拡張子集合も含み、保存済みの拡張子優先度が変わらなくても形式追加時に再取得する。動画・音声は mtime / file size 一致で再利用し、取消 / timeout は保存しない。再帰 pin の cache-only lookup 用に、DB が存在するときだけ schema 変更なしで read-only open する経路を持つ |
| `folder_thumb_pins.rs` | 親コンテナ (Folder/ZipFile/PdfFile/ConvertibleArchive) の代表サムネ手動ピン DB (`%APPDATA%/mimageviewer/folder_thumb_pins.db`)。`apply_folder_thumb_pin` が cache key に `#pin:{source_id}` suffix を載せて pin の identity を表現し、子の Folder / ZIP / PDF / ZipDir が持つ代表 pin を最終 leaf まで連鎖解決する。cascade の source_id は経路 hash + leaf identity。固定 leaf が Image / ZipEntry / PdfPage なら canonical page key も親要求へ渡し、編集 preview を優先する。Video ピンは `seed_folder_video_pin_thumbs` で `video_pins` から WebP を catalog に seed する。RAR/7z/LZH 変換キャッシュ閲覧中は元アーカイブパスを root key にする |

### 仮想フォルダ (ZIP/PDF) / フォーマット

| モジュール | 役割 |
| --- | --- |
| `zip_loader.rs` | ZIP 内の画像列挙、エントリバイト取得、先頭画像抽出。ネスト ZIP (ZIP in ZIP) は再帰列挙し (表示は `zip_tree` でツリー化)、内側 ZIP バイト列は 256MB LRU キャッシュに保持。非 ZIP アーカイブ (RAR/7z/LZH) のエントリは `has_foreign_archives` フラグで検出して変換提案へつなぐ (v1.3.0)。読み戻しは literal フルネーム一致 → ネスト境界分割の順 (変換キャッシュのフラットエントリ対応)。画像判定は `folder_tree::is_recognized_image_ext` に委譲 (ネイティブ + WIC + Susie) |
| `canonical_image_loader.rs` | fullscreen と remote AI が共有する静止画 canonical decoder。通常 file / verified bytes / ZIP・CBZ entry（nested ZIP を含む）を typed source で受け、RAW は拡張子で先に LibRaw へ分岐し、その他は image crate → WIC → Susie の順に試す。ソース解決とデコードを分け、fullscreen の RAW Full 待機前には fs scheduler permit を返す。EXIF 適用、GIF/APNG/WebP の既存 Animated 分類、通常 static の 8192 clamp を一箇所に置く。panorama 用 native tee は呼び出し側の従来位置に残し、raster PDF は `pdf_loader` の canonical renderer が担当する |
| `pdf_loader.rs` | PDFium ワーカープロセスプール。ページ列挙・レンダリング。EPUB の世代解決と使用は本ごとの読取リースを保持し、キャッシュの即時削除と順序付ける |
| `pdf_passwords.rs` | PDF パスワードの DPAPI 暗号化永続化 |
| `wic_decoder.rs` | HEIC/AVIF/JXL/TIFF のデコード (Windows Imaging Component)。RAW 拡張子は path / bytes の入口で拒否する |
| `save_with_metadata.rs` | JPEG/PNG/WebP のエンコードと EXIF/XMP/PNG text/WebP metadata の転記。Ctrl+E エクスポートから呼ばれ、出力は `create_new` で上書きしない |
| `susie_loader.rs` | Susie 画像プラグイン (`.spi`) のワーカープロセスプール。PI/MAG/Q0/PIC/MAKI 等レトロ画像のデコードをルーティング。32bit ワーカー exe は本体に `include_bytes!` で埋め込み、初回起動時に `%APPDATA%\mimageviewer\mimageviewer-susie32.exe` へ自動展開。`PoolState` はソート済み拡張子と revision も同じロックで公開し、ページ数の認識 snapshot は `Arc<[String]>` のみを保持する。UI の identity 照合は pool 本体の所有権や終了待ちを引き受けない |
| `archive_converter.rs` | RAR / 7z / LZH / (非 ZIP 入れ子入り) ZIP → 無圧縮 ZIP 変換 (unrar / sevenz-rust2 / delharc / zip)。入れ子アーカイブは一時ファイル経由で再帰展開し (深さ上限 8)、`"inner.rar/p01.jpg"` 形式のフラットなエントリ名で出力する (v1.3.0)。RAR はパスワード付きにも対応するが、入力パスワード自体は保存しない。画像判定は `is_recognized_image_ext` 経由 (Susie 対応拡張子も含む)。閲覧用キャッシュの ZIP の更新日時は元書庫の更新日時に合わせる (§1.1397) |
| `archive_cache.rs` | 変換済み ZIP のマッピング DB (`%APPDATA%/mimageviewer/archive_cache.db`)。元ファイルパス + mtime + size で lookup、変換後 ZIP は `archive_cache/<hash[..2]>/<hash>/*.zip`。設定された容量上限がある場合は変換完了後に `last_access_at` の古い順で削除する。パスワード付き RAR 由来でもキャッシュ ZIP は暗号化されないため、管理 UI で `PW` と表示し削除可能にする。将来版/旧版由来の未知 `format` 行も `旧形式 / 不明` と raw format 値で表示し、同じ管理 UI から削除できる |
| `epub_cache.rs` | EPUB 専用ストア。`<data_dir>/epub_cache.db` の予約 ID・不変世代・現在・内部廃止世代の 4 表を持ち、PDF は `epub_cache/<hash[..2]>/<hash>/<stem>.g<ID>.pdf` に置く。管理画面の削除は背景 worker が PDF 文書を解放してその場で実行し、使用中の対象は残す。内部廃止世代と未完了予約の回収には起動時の `.alive` 削除ゲートを維持する。削除対象の root と各親ディレクトリをハンドルで検査して再解析ポイントを拒む。ZIP 変換キャッシュとは独立する |
| `epub_convert.rs` / `crates/epub-pdf-worker` | 背景スレッド専用 EPUB → PDF 変換ランナーと WebView2 子プロセス。core は自分の exe の隣から `mimageviewer-epub-pdf.exe` を探す (`MIV_EPUB_PDF_WORKER` で上書き可能)。書き込み共有を拒むハンドルから一時コピーと内容同定ハッシュを作り、子を suspended で起動して `KILL_ON_JOB_CLOSE` の Job Object に割り当てる。取消・異常終了で子プロセス群を止め、PDF 検証後に世代ファイルを上書きなしで公開して `epub_cache` に記録する。内部廃止世代は読込中に固定され、管理画面で物理削除に成功した世代は固定表から外す |
| `fs_animation.rs` | GIF / APNG / WebP アニメーションのフレーム展開 |
| `video_thumb.rs` | 動画サムネイル取得 (Windows Shell API) |
| `video/audio_device.rs` / `video/audio_device/running_rate.rs` / `video/audio_device/selection.rs` | 音声出力要求の状態、初回の確定・失効・喪失、物理 stream と機器列挙を所有する単一 FIFO。R を一度だけ公開し、service 内では待たない。Open ごとの方式・機器を固定し、保存機器が無い場合は音なしにする。環境設定は `ui_dialogs/preferences/audio_output.rs` で非同期に一覧を受け取る。排他形式・対応レートの問い合わせは機器を握らず Enumerate で行う |
| `video/audio_device/exclusive.rs` / `video/audio_device/exclusive/native.rs` | WASAPI 排他の形式候補・PCM 変換・種固定 int16 ディザ・alignment の手順と、COM/MMCSS/event を所有する描画スレッド。失敗時は同じ endpoint の共有へ戻し、再生中の喪失は出力要求を失効させる。停止・join は service が行う |
| `video/audio_device/connection.rs` | endpoint 解決後の台帳判定・source 初期化・共有への戻り・lease・喪失 callback の共通経路。本番と fake は物理 open だけを差し替える |
| `video/audio_device/ledger.rs` | service の endpoint ごとの共有本数・排他所有を管理する。既存 stream を奪わず、共有使用中の排他は初期化せず共有へ戻す。物理解放後に所有を除く |
| `video/audio_device/plugin_loading.rs` | VST3 起動時・チェーン作り直し・EffeTune の共通読み込み入口。worker が公開済み R を loader へ渡す。fake loader で実際のレート引数を検査する |
| `video/` | 動画インライン再生とリモート時計なし配信。`mod.rs` (VideoPlayer 公開 API) / `ffmpeg_loader.rs` (FFmpeg LGPL DLL が exe 同居しているか検証 — 展開は launcher が起動時に行い、ロードは Windows ローダが行う) / `decoder.rs` (avformat/avcodec/swscale デコード worker、`VideoDynamicState` で per-frame 状態を atomic 共有) / `audio.rs` (cpal/WASAPI 出力 + ring buffer + VST3 前段の time-stretch) / `clockless_transcode.rs` と `stream/session.rs` (再生時計から独立した H.264/AAC/fMP4 generation、App の共有 bridge と世代別 DSP 調停) / `stem_source.rs` (player ごとのパート再生状態・共有音量) / `stem_mix.rs` (pump 内の PCM 混合) / `audio_stretch.rs` (Signalsmith Stretch による pitch 維持の倍速音声処理) / `clock.rs` (AV マスタークロック)。FsCacheEntry::Video が VideoPlayer を所有し、remote headless player は metadata / thumbnail だけを提供する。`VideoInfo.dynamic` は decoder thread / native presenter thread / UI で共有し、右パネルの「フレーム表示」「デインターレース」を動的更新する |
| `video/native_touch.rs` | presenter / HUD HWND が共有する薄い `WM_POINTER` アダプタ。HWND ごとの bounded stream ownership、client-pixel→points 共通変換、source typed event、共有 `TouchRecognizer` への入力、先頭接点の pointer emulation、chrome command 写像を担当する。HUD source は OS hit-test を正本として geometry 再分類を行わず widget passthrough に固定する |
| `video/gpu_renderer/keyed_mutex.rs` | producer / presenter 共通の生 HRESULT 取得と分類。S_OK だけを keyed mutex の取得とし、正の WAIT_TIMEOUT / WAIT_ABANDONED は所有を与えない (§1.934)。コンパイル・テスト・独立レビュー・実機確認は未実施 |
| `video/native_startup_timeline.rs` | `run_native_video_output` の既存 `run_started` から初回提示までの段別時間・待ち理由・既存 Present metrics を1回だけログ / perfへ出す (§1.916)。表示・待ち・窓の所有判断は行わない。コンパイル・テスト・独立レビュー・実機確認は未実施 |
| `folder_tree.rs` | 深さ優先前順トラバーサル (Ctrl+↑↓ 用) |
| `panorama.rs` / `panorama_wgpu.rs` | 360 度パノラマビュー (Phase 1 + 1.5 + 2a)。`panorama.rs` は state / GPano XMP 検出 / 解像度ゲート / settle policy / CPU bilinear sampler / `render_settle_overlay`、`panorama_wgpu.rs` は equirect WGSL シェーダ + 8K base アップロード + settle overlay の alpha blend pipeline。詳細は [`docs/panorama-360-view-plan.md`](panorama-360-view-plan.md) |

動画のデインターレースは通常動画 HUD 上部の「…」から再生中にも変更できる (§1.660)。
`VideoPlayer` が open 時の値と decoder と共有する atomic 現在値を所有し、手動状態は両者の差から導出する。
全体設定へは保存せず、player の再作成で環境設定値へ戻る。setter が音声トラック変更と共通の
位置解決・再生 intent を使って seek し、EOF 停止中は値だけ変更する。App は既存の per-context
`fs_cache` と source epoch の経路で処理し、detached 固有の状態や受付境界を追加しない。

### 音楽ビュー / 音声再生 (v2.3.0)

音声ファイル (`GridItem::Audio`) は「映像なし動画」として `FsCacheEntry::Video` の headless
`VideoPlayer` で再生し、フルスクリーンには egui の音楽ビュー (DJ 風タイムライン +
スペクトラム) を描く。動画も HUD の ♪ / Z キーで「動画→音声モード」(presenter を hide して
音楽ビューで聴く hidden presenter 方式) にトグルできる。正本:
[music-integration-plan.md](music-integration-plan.md)、動画→音声モードは
[video-architecture.md](video-architecture.md) の該当節。

| モジュール | 役割 |
| --- | --- |
| `audio_decode.rs` | 音楽解析用の FFmpeg 音声デコード (48kHz stereo f32 固定)。全尺一括 + progressive 差分の 2 API。EOF で swresample の内部 delay を flush する (再生系の `video/decoder.rs` とは独立した解析専用デコーダ) |
| `crates/music-core` | 解析純ロジック (`analysis.rs` = タイムライン bin 化 + FFT/クロマ、`beat.rs` = BPM グリッド、`pitch` = 埋め込み重みを使う HarmNet L 基音推定、`timeline.rs` / `effects.rs`)。I/O なしで unit test 容易 |
| `src/stem/` | パート別の音量 (§1.1406) の音声取り出し・DirectML 推論・Opus 圧縮と展開。再生と `video/audio_resample_timeline.rs` の時間軸を共用し、歌だけ (段階 1a) と 4 パート (歌・ドラム・ベース・その他、段階 2a) の処理結果を圧縮したメモリ上のパートとして返す |
| `src/stem/store.rs` | §1.1406 段階 1b-1。圧縮パートの保存・照会・一覧・容量上限と削除を、初回要求で起動する単一 worker に集約する。鍵は正規化した元パス・更新日時・大きさ・音声トラック・分け方・モデル版・形式版。保存直前に元ファイルを再照合し、SHA-256 鍵のファイルを一時ファイルから公開して台帳へ記録する |
| `video/stem_source.rs` | トラック別の `Lookup` / `Ready` / `Original` と世代・要求番号の照合。共有 `StemMixLevels` は atomic の世代付き snapshot でオン/オフと実効音量を一操作として公開する (段階 1b-1) |
| `video/stem_mix.rs` | `StemMixer` は要求された時刻・出力レート・サンプル数で、メモリ内の Opus パートを展開し混合する。seek 時に 160 ms 手前から読み、必要なら混合後に swresample。オン/オフ 20 ms、実効音量 10 ms の直線補間。再生との接続は段階 1b-2 |
| `crates/music-core/src/stem.rs` | 44.1 kHz の STFT・複素マスク・逆 STFT・区間のストリーミングとクロスフェード・残差パート、および 4 パート用の 24 kHz 対数メルの純計算 |
| `ui_music_timeline.rs` | 音楽ビュー中央の行分割波形タイムライン。row raster worker + 行テクスチャキャッシュ (`TimelineTextureCache`、解析の版数 = `music_analysis_version` で再ラスタ判定)。行数は `TIMELINE_MAX_ROWS` でキャップ |
| `ui_music_spectrum.rs` | 下段 108band スペクトラム + 88 鍵の基音推定。専用 worker が共有 `MusicPcm` の窓を FFT し、HarmNet の状態を PCM 同一性・絶対フレーム番号で継続／助走する。棒グラフと確率は同じ結果チャネル (in-flight 1 件 coalesce)。音楽 PCM／spectrum は App 全体で 1 つ |
| `ui_music_panels.rs` | 音楽ビューの左右ホバーパネル (ブックマーク / ループ / 行秒数) と下 HUD (動画 native HUD とレイアウト一致) |
| `metadata_transfer.rs` / `ui_dialogs/metadata_transfer.rs` / `app/metadata_import_refresh.rs` | 実フォルダ単位の明示メタ情報移送。`mimageviewer.meta.miv` directory の原子的generation pointer + フォルダ単位JSON Lines shard、root-relative path・media kind・file size検証、再帰走査、評価 / タグ / ブックマーク / 見開き / 表示トリム / 回転 / 6種のページ編集 / 代表サムネ・動画ピンをworkerで移送する。変換済みRAR / 7z / LZH / nested-archive ZIPはsource container keyと環境固有cache ZIP page keyを相互変換する。export / preview / importはshardを逐次処理し、総項目数・総sidecarサイズの固定上限を持たない。importは15ストアをattached connectionへまとめ、外側transactionを256項目 / 64 MiB / 500 msで区切り、項目内SAVEPOINTで失敗を隔離する。UIは完全モーダルの確認・固定高進捗・キャンセルと未保存view-trimのメモリsnapshotだけを担当する。開始前にはmain / active detached / paused detachedのmetadata writerを静止・drainし、終了時にXMP rating readerをcontextごと再開する。DB更新中は既存cacheを安定snapshotとして保ち、終端時に影響contextのcompact keyを専用workerへ渡す。一括再取得したcacheは未タグの読込済みsentinelも含め、items世代照合後にcontextごと所有権を置換して表示集合とcontext所有rating readerを再構築する。旧XMPタグの自動seedは2026-09-12に撤去した。外部snapshot反映はApp-globalなfacet scope / suppressionを変更せず、bookmark presence更新も保持中の全contextへ在メモリ反映する |
| App の `music_*` 状態 | 解析ワーカー / `MusicPcm` / spectrum / timeline cache は **ViewerContextBundle に入れず global** (stage-audio §3.5: ParkedLive 音楽窓も同じ global を消費する)。表示ゲートの中央述語は `fs_music_view_active`、動画→音声モードの transient は `video_audio_mode` / `video_audio_vst` |

### マルチウィンドウ / detached viewer (F12)

⚠️ 構造リワーク中 (凍結ルールあり)。正本:
[detached-rework-plan.md](detached-rework-plan.md) (§2 憲法 = BA-1〜BA-7)。
音声メディア窓は [archive/detached/detached-rework-stage-audio.md](archive/detached/detached-rework-stage-audio.md)。

| モジュール / 概念 | 役割 |
| --- | --- |
| `ViewerContextBundle` (app.rs) | ビューア文脈の状態束。active detached (独立 / Book) と parked live 窓は bundle swap で mount/unmount する。現行仕様に pin はない。通常画像の always-new grid open も open 前に `DetachedPhysical` active bundle へ昇格し、main の検索・選択・スクロールから分離する。仮想一覧由来でも backing `items` は複製せず、通常フォルダは bundle-owned worker scan、ZIP/PDF は既存 enumerate worker で完全な物理一覧を構築し、対象 leaf を新しい物理 index へ解決する。folder-nav pending、PDF/ZIP enumerate、nav lock generation、遅延 nav intent、holdover texture、ページ寸法の generation 付き CPU cache も context-owned。thumb channel / cancel_token / ワーカーキュー / keep-range atomic の「ロード複合体」も per-context (v2.3.0、bundle Drop が worker pool を畳む)。swap前後のApp-global rating session差分は各context cacheへ同期するが、ownership交換自体はnavigationではないためfacet scope / suppressionを変更しない |
| detached open request state (app.rs) | 通常画像のscan、ZIP/PDF enumerate、protected PDFのpassword request・session password・保存予約、明示leafの`Required` targetをbundle内に保持する。グリッドのFolderはmain-owned worker scanで「候補」を先に分類し、画像本と確定したcompleted scanだけをdetached contextへ移譲する。混在Folderはsession/runtimeを作らず通常main navigationへ戻す。password dialogはowner bundleをmountして再開する。空／error／必須target消失でviewportが未生成でも共通terminal closeがsession finishとwindow runtime削除を行う。実フォルダscan errorは空一覧と区別し、catalogへ適用しない |
| `ViewerSession` (`app/viewer_session.rs`) | 退避中 bundle の表示先・同期 stamp・独立 detached 状態・window ID を一括所有する。現在表示中の session は当面 `App` の既存フィールドへマウントし、`swap_with_mounted` で5項目を同時交換する |
| `DetachedWindowManager` (`app/detached_window_manager.rs`) | 窓ごとの HWND / placement / 状態遷移 (`Opening/Active/Parked/ParkedLive/Resuming/Closing`) と activation intent を一元管理する。Parked静止画はcallbackの完結したclick/tap、non-clientは確定HWNDのnative input owner、mediaは既存native入力から離散要求を送り、rootの同じcommitで復帰する。level polling watcherは撤去。passive windowはwindow collection / frozen表示上の役割で、runtime state名ではない。`ViewerSession` の意味状態とは分離する |
| `dwm_transitions.rs` | DWM トランジション抑止・窓状態の観測・仮想デスクトップ移動。入力 HWND の所有は決めない |
| `eframe::native_window_input` / `key_input.rs` | backend の native allocation が root / child の HWND と viewport の唯一の正本。backend 所有 lease が key subclass・入力対応・未配送 native 入力を同期退役し、旧 WindowId の配送対応を撤去してから後継を公開する。App の detached host はこの対応を参照し、rect や列挙差分では同定しない |
| `app/native_video.rs` | F12 host migration / source-swap / 動画→音声モード enter/exit など、native 動画 presenter と detached 窓の接続層 |

★固定の `snapshot`、評価 filter の一時解除 anchor、Ctrl+S / Ctrl+G 由来の synthetic
subfolder restore payload は同じ `ViewerContextBundle` の mounted projection に属する。
live-media fork はこの三者を top-level surface と一緒に複製し、fresh / materialized physical
context は空から始める。snapshot が `items` を直接交換するときは、位置対応する
`thumbnails` / `image_metas` と Details の order / prewarm / metadata pending も同じ generation
境界で交換・失効・再構築する。

BA-1 の不変条件は geometry 非依存の HWND 所有である。依頼50 Cでは、
[v2.8.1 detached 監査](review-v2.8.1/s2-detached.md) で残っていた入力用 rect 選択も撤去する。
Wgpu / Glow の生成・再生成・GC・終了を同じ native allocation lease へ接続し、
logical viewport の RawInput / IME の保持とは寿命を分ける。immediate 生成の hook は
App に再入せず共有入力 owner だけを変更する。仮想デスクトップ同期など入力以外の rect 利用は残る。
App の host cache は backend lease の撤去で失効する Weak owner を参照し、同じ HWND 数値を再利用した別 allocation を区別する。

依頼50 Aのclient復帰は、egui-winitが実際にraw inputを追加する時点のParked input ownerへ結び付く。
Active時に蓄積した入力を新deferred callbackへ再所属させないため、opaqueなproof IDを非操作の
`Event::PointerInputProvenance`としてStartと同じ列に置く。callbackのgesture ownerだけが同ID／scopeを照合し、
完了したprimary click／long press／drag・単指touchをactivation intentへ送る。
復帰操作は終端まで消費してページ送り／パンへ再配送しない。State再生成時の保留RawInput・IME終端は一括clearせず保持する。
Windowsのegui-winit Stateは最後のCursorMovedの物理位置を保持し、CursorLeftではlogical位置だけを消す。
同座標再入でwinitがCursorMovedを省略しても、CursorEnteredで現在の実効倍率へ戻す。
新native allocationのStateは履歴なしで始まり、touchのlogical位置清掃や兄弟viewportと履歴を共有しない。
Stateがforwardした実mouse押下は、CursorLeft後の位置なしUpでも
`Event::PointerButtonReleased`で一度だけ終わる。古い座標のclickやhoverは作らず、
eguiの保持・observer・callbackと各command ownerのrelease順序を同じraw終端へ揃える。
releaseの位置資格はeguiのcanonical列に保持し、停止Response／drop／独自recognizerは
その実点だけを使う。位置なし終端は保持清掃だけで、操作認可の例外はParked復帰に限る。
受理済みdropと同frameの新heldは同一plugin内の別操作として扱い、互いの終端を流用しない。
caption buttonは解放時のhitとOSの選択確定を同native ownerで扱い、途中のmotionでは取り消さない。
vendorの入力診断Infoは専用の正確な2targetだけが製品の非同期通常sinkへ届く。
logical targetはその窓のregistrationの終端／Manager dropで退役し、native allocationの再生成では維持する。
既に egui に渡した synthetic Primary は通常入力境界で対象 button / widget の所有だけを一度取り消し、通常の click / drag 完了を発生させない。
synthetic keyもlogical registration／key単位で終端権限を持ち、physical Downへの移譲後は旧repeat／Upで保持を再取得・解除しない。

### 補正 / 編集 / AI

| モジュール | 役割 |
| --- | --- |
| `adjustment.rs` | `AdjustParams` (輝度/コントラスト/γ/彩度/色温度…)、LUT 適用、オート補正 |
| `ai/runtime.rs` | GUI process 全体で一つの `Arc<AiRuntimeInitOwner>` が DirectML runtime constructor を UI thread 外で一度だけ実行し、`Dormant / Initializing / Ready(Arc<AiRuntime>) / Failed(Arc<AiError>)` を所有する。App / Remote / materializer と各 AI worker はこの terminal snapshot または cancel-aware waiter だけを使う。spawn failure / panic も Failed を publish して全 waiter を起こし、process 内再試行や別 constructor を作らない。`ort` rc.12 は upstream `17ed727` の local backportで dynamic load 初期化失敗時の ORT API 再入を除去する |
| `ai/model_catalog.rs` | 通常の拡大5種とDeJPGの固定登録表。ID・表示名・倍率・精度・タイル・置き場・モード・常駐の組・TensorRT・メニューの対応を共有し、白黒漫画は既存の追加モデル表を使う |
| `ai/final_pipeline.rs` | fullscreen と remote AI が共有する effective upscale / denoise model 選択、native 寸法 size gate、model load、denoise → upscale 実行順の正本。任意の progress sink を受け、local は no-op、remote は model / tile phase を job progress へ投影する。model load failure 時の既存 fallback と cancel 境界を共有し、本体と remote の適用判定・出力順を分岐させない |
| `final_composite.rs` | 静止画のページ個別 > 現在地標準 > global 解決、`FinalCompositePlan`、tone → smart sharpen → colorize → Creative LUT → post_filter の共有 CPU executor。AI 着色の NonBlocking / Blocking / Finish と結果の状態を扱う。元画像・編集結果の materialize、final AI、cache / worker / GPU upload は App / remote adapter 側に残す |
| `ai/sana_colorize/` | 編集直後の SanaInput・内容アドレス・タグ・決定的な Sana v1 推論・色差合成。単一サービスが受付/revision・ticket・2 列の優先度キュー・5 グラフの DirectML セッション・メモリ/ディスク結果を所有する |
| `sana_colorize_addon.rs` | Sana の固定モデル pack の検証、導入 snapshot、取得・削除予約。追加モデルの保存先は `<data_dir>/addons/sana-colorize/` |
| `app/sana_colorize.rs` / `app/sana_colorize/` | App 共有の受付導出、context 所有 entry の仕上げ・照合・昇格、旧カラー保持、通常描画のフェード・画素同一性・計測 |
| `ui_sana_colorize.rs` | 補正パネルの方式・混ぜ具合・5 項目のタグと利用不可理由。値は既存 ColorizeParams と補正スコープ・スロットへ保存する |
| `ui_dialogs/sana_colorize_addon.rs` | 追加モデルの確認・取得画面と環境設定の導入状態・削除 UI。logic service の導入 poll と描画を分け、画面を閉じても受付の確定を進める |
| `adjustment_db.rs` | ページ個別補正・お気に入り標準補正と、お気に入り UUID ごとの表示状態を `adjustment.db` に永続化。表示状態は起動時に全件ロードし、削除済み UUID を prune する |
| `favorite_view_state.rs` | お気に入り別表示状態の 500ms debounce と SQLite 書き込み worker。メモリ正本は即時更新し、DB commit だけを UI thread 外で UUID ごとにまとめる。単一直列 queue が Set / Remove / Clear の順序を保証し、終了時は在庫を drain する |
| `edit_bundle.rs` | ページ個別補正、消しゴム、隠蔽加工、補正レイヤー、切り取り、注釈の 6 系統を `PageEditBundle` として snapshot 化し、対象寸法への変換と 6 DB の attached transaction による全置換を担う。空 bundle も同じ経路で各行を DELETE する |
| `edit_bundle_app.rs` | 単一ページの編集内容コピー / 貼り付けと、DB commit 成功後の sidecar、presence set、表示・比較・編集 preview cache、および置換前の対象ページ編集 Undo の無効化を担う App 接続層 |
| `edit_bundle_bulk.rs` | チェック優先・カーソル fallback の一括対象解決、貼り付け / 7 種リセットの確認・進捗・キャンセル、および対象ごとに `edit_bundle_app` の runtime commit を再利用する逐次適用を担う。回転だけは bundle 外として UI thread で `set_image_rotation` へ渡す |
| `rotation_db.rs` / `rotation_cache.rs` | 非破壊回転の SQLite 永続化と context 所有の回転 memo。静止画シークの未読値は pending reader が非同期取得し、cache と要求寿命を一緒に交換・失効・破棄する |
| `audio_normalize_db.rs` | 動画音量ノーマライズの per-file 測定値 (integrated LUFS / true peak / 算出ゲイン) の SQLite 永続化 |
| `rating_db.rs` | レーティング (★1〜5) の SQLite 永続化 |
| `ai_caption_db.rs` | ローカル AI 説明文の保存基盤。作成ジョブの保存役が worker thread 上で `BEGIN IMMEDIATE` 後に入力署名を照合し、成功／失敗の上書き規則を適用する。DB trigger が全体 revision と索引反映待ちを管理し、STORES 経由の改名・削除・復元にも適用する。表示 worker は DB を作らない読み取り専用 open を使う。検索接続は後段 |
| `caption_display_cache.rs` | bundle外の共有 `CaptionDisplayCache`、最大512件の保持と `epoch`／`gen`、専用の単一read-only SELECT＋画像署名／本の表紙照合workerを持つ。Appがroot pollと書き手・固定表紙の変更の採用点から接続する |
| `app/book_cover.rs` | 本の AI 説明文用の表紙解決。既存の一覧計画・固定表紙・変換 cache 候補とサムネイルの2段の解決をworkerから呼び、読む位置・`cover_ref`・元ファイルの署名と世代leaseを返す。未変換・パスワード不足・動画の表紙を値で区別し、変換や入力画面は起動しない |
| `owned_files.rs` | §1.1445 の共通削除・配置処理。根からの安全な相対パスとリンク検査、一覧の順でファイルを削除し空の親を整理、同じ版の入れ直しは旧ディレクトリを退避してから配置する。追加モデル・編集パック・TensorRT・動画の途中データ・自作拡大モデル・ブラウザ連携・メタデータ世代で利用 |
| `addon.rs` / `vlm_addon_download.rs` | VLM / 深度アドオン共通の schema・HTTP・分割結合・SHA-256・一時ファイルからの配置・取消・再開。`AddonKind` と App 所有の管理 owner が導入／取消／削除を完了通知まで排他にし、状態確認・HTTP・配置・削除は worker 上だけで行う。リンクの拒否は追加モデルの置き場所の根から下に限る (根そのものも拒否、データフォルダ・`addons` を含む根より上は許す。§1.1081)。起動時の確認失敗は未導入 (TRT は破損) とし、削除の印を確認した後の削除失敗だけを削除待ちにする |
| `vlm_addon.rs` / `depth_addon.rs` | 種別ごとの配布契約。VLM の GGUF / model ID / 4 ファイル検証と互換 API を残し、深度は固定 ONNX / LICENSE / NOTICE を検証。深度保存先は `<data_dir>/addons/depth/` |
| `depth_export.rs` / `depth_parallax_wgpu/export.rs` / `app/depth_export.rs` / `ui_depth_export.rs` | 3D写真のモーダル書き出し。操作 owner が表示素材・設定とRemote leaseを保持し、workerが画面と同じWGSLでGPU描画・読み戻し・GIF/APNG/映像だけのMP4出力を行う。進行通知で再描画し、一時ファイルは完了時だけ公開する |
| `anim_export.rs` | セッション非依存のMP4/GIFエンコード。ステップ→RGBA、寸法・時間、呼び出し側の並行数を受け、最大8ステップの順序付き読込とRename/Skip/Replace公開を所有する。パラパラ再生は最大4本（AI時1本）のまま使う |
| `export_material.rs` | App非依存のworker用素材準備。PDF注釈の座標基準を確定し、出力許可・RAW decode・保存済み編集snapshotの合成を既存順で行う。AI着色のexport leaseを素材準備の所有者の寿命まで保持する |
| `depth_estimation.rs` | 3D 写真の要求ごとの pending / cancel / reply と process 共通 worker。Condvar と最新 1 件の slot、context 別の supersession、共通 runtime の初期化待ち・固定 504² DA3 推論・要求元 viewport の repaint。段 A は viewer 状態未接続 |
| `depth_preprocess.rs` | worker 専用の視差正規化・bicubic・guided filter・長辺比例の膨張とぼかし・中央値。R16Float 用 f16 を返し、ガンマ・焦点は描画側へ残す |
| `ui_dialogs/depth_addon.rs` / `ui_dialogs/model_addon.rs` | App の導入状態 cache から深度の設定ページ・取得／削除 UI を描く。VLM とボタン・進捗を共用し、UI にファイル I/O を追加しない。深度・VLM・ASR・白黒漫画の取得は量の判明後、段階と量を一緒に受け取り、バーと下の段階行を常に描く |
| `ui_dialogs/vlm_addon.rs` | GPU 判定を必要時に一度だけ worker で実行し、設定ページへ cached view を渡す。初回の確認だけ modal、長い取得は modeless。取得成功時だけ操作時点の対象パスを作成ジョブへ一回渡す。設定からの導入だけではジョブを開始しない |
| `mask_db.rs` | 消しゴムマスクの SQLite 永続化 (1bit/pixel deflate 圧縮 + ベクタオブジェクト JSON) |
| `conceal_db.rs` | 隠蔽加工マスクの SQLite 永続化。`mask_db.rs` と同じビットマップ + ベクタ構造を使い、マスクスロットも管理 |
| `local-adjust-core` | 補正レイヤー合成 core。mIV 本体では消しゴム後・隠蔽加工前の非同期レイヤーとして使う |
| `local_adjust_db.rs` | 補正レイヤー配列をページ単位 JSON として `local_adjust.db` へ保存し、`mimageviewer.dat` に復元用バックアップをミラーする |
| `local_adjust_catalog.rs` | 補正レイヤー効果ピッカー用の効果一覧・検索・デフォルト効果生成 |
| `local_adjust_effect_ui.rs` | `local_adjust_lab` から移植した各 `LocalEffect` のパラメータ UI |
| `export_crop.rs` | 切り取り (crop) の矩形・アスペクト・矩形作成時の基準ラスタ寸法、ページ単位の切り出しと `export_crop.db` 永続化を所有する。通常表示は crop 外暗転 overlay のみで、実際の切り出しは Ctrl+S コピー / Ctrl+E 書き出しの最終段に行う。旧行の nullable 基準寸法は最初の利用可能ラスタで遅延移行する |
| `spread_db.rs` | フォルダ別のページ構成・連結方式・綴じ方向、末尾表紙補助、見開き端の単ページ配置を独立tableで永続化する。端の配置は `全体設定に従う / 配置する / 中央表示` の3状態で、既存spread rowをmaterializeしない（DB 名は互換のため `spread.db`） |
| `ai/` | ONNX Runtime (DirectML or TensorRT) によるアップスケール / デノイズ / Inpainting / 補正レイヤー被写体選択と、ヒューリスティックによる画像種別分類。`AiBackend` で multi-EP 対応、TRT 用に `tensorrt_pack` (DLL pack 検出) と `tensorrt_builder` (子プロセスエンジンビルダー) を持つ。TRT 推論はメインから別プロセスへ shm + JSON IPC でルーティング (`trt_worker_pool` / `trt_worker_proto` / `trt_worker_runtime` / `trt_worker_shm`)。`trt_worker_lifecycle` が process 共通の typed state、revision、retry budget、pool identity、request route、background reaper を所有し、通常表示 / prefetch / book / materializer / video / Remote を一つの demand gate へ合流させる。TensorRT 設定でも起動時には worker を自動起動せず、対象 AI 処理が必要になった最初のタイミングで遅延起動する。worker 起動失敗は protocol から owner と UI notice まで `ProcessSpawn / Transport / Timeout / Protocol / ParentSetup / RuntimeInit / CommandRejected` の型を保ち、最初の3種だけ exact episode で1回再試行する。決定的失敗は manual / backend / pack rearm まで terminal、推論中 death は最大3回だけ自動回復し、全要求は同じ pool identity の route lease を使う。runtime init rejection は元の DirectML fallback reason を保持して即時表示する。backend off / uninstall / exit は先に route を失効し、最後の lease 後の子 shutdown / wait を background reaper が行う。U²-Netp 被写体選択は小型モデルとして in-process CPU 強制ロードで使う |
| `png_metadata.rs` | PNG の tEXt/iTXt/zTXt に埋め込まれた AI メタデータ読み取り |
| `exif_reader.rs` | EXIF 読み取り (rexif)。構造タグの抑止と Exif 2.3x 拡張タグの日本語名マップを持つ |
| `exif_orientation.rs` | Orientation専用の有界なTIFF/JPEG読取と音声のIFD0 inline SHORT読取。全項目EXIF表示とは分離し、直接IFDの重複・重なりを展開しない（§1.354） |
| `xmp_reader.rs` | XMP 読み取り (quick-xml)。`xtw:*` 名前空間のツイート情報を抽出し「XMP ツイート情報」パネルに表示 |

アップスケールの CPU 側は、request ごとの blender が TRT 出力の変換とタイル合成を順に行う。
raw buffer は request 内で最大 4 本を循環させ、DML fallback では未使用分を退役する。DirectML は借用した
ORT 出力から推論スレッドで変換する既存経路を維持する。blend / finalize の排他的な行の帯だけを
遅延作成する共通 AI 用 Rayon pool (`max(1, min(4, 論理コア数 / 2))` 本) へ渡し、タイルの加算順は保つ。
詳細は [§1.926 の実装記録](upscale-speed-926-plan.md#stage1-implementation)。

#### ローカル AI 説明文の作成ジョブ (V1-3c / V1-4b)

§1.978 のフォルダ対象の拡張は実装済み (独立レビュー・自動検証は設計書の記録を参照)。
今回のビルド・テスト・fmt・PNG 生成・目視・実機確認は未実施で、[正本 §10](auto-tag-folder-978-plan.md#10-実装と-runner-への引継ぎ-2026-12-03) に引き継ぐ。
`app/folder_targets.rs` の App 共通 `FolderTargetRequest` が、AI タグ付け・AI 説明文の集計と確認を
`purpose` と `Counting / Confirm` の単一状態で所有する。共通 walker とサブ展開の分類を worker で使い、
本なら表紙だけ、それ以外は再帰した対象を直接対象と worker で結合・重複除去する。UI は対象の再走査をしない。
本棚の場所の解決も worker に置き、集計・確認の modal で移動や設定変更との組み合わせを作らない。
Drop で取消・受信口を破棄し join しない。完了後は各作成の既存受付へ渡し、進捗窓の表示とジョブの寿命を分ける。
削除はフォルダの DB 実キーへ集計 worker で展開して既存の削除・変更通知を共用する。
正本は [§1.978 設計 §3〜§5](auto-tag-folder-978-plan.md#3-設計)、非同期境界は
[非同期設計](async-architecture.md) を参照。以下の初期設計のフォルダ対象はこの改定を優先する。

本の表紙への拡張（V1-4b）は実装・検証中で、検収・実機確認は未完了。

`App::caption_job` が全 viewport 共通の単一ジョブを所有する。右クリックから既存の選択規則で
対象をパスへ凍結し、無選択・空白部分なら現在の一覧直下を対象にする。UI はファイルを読まず、
`CaptionTarget` の画像または本を渡す。選択した ZIP・PDF・EPUB・書庫・フォルダは本の対象、
無選択の直下対象は画像とファイルの本で、サブフォルダは含めない。仮想ページ・`ZipDir`・動画・音声は対象外として数える。
待ち行列・追加の受付・次の1件・ジョブの終了判断も App に集約し、worker が空キューを見て自律終了しない。
状態は `Running` / `Stopping`。App は送ったが結果を受け取っていない件を最大 32 件の窓 (`in_flight`) に持ち、
1 件ずつの往復で UI のフレームを待たないようにする (§1.979、[設計](auto-tag-wait-979-plan.md))。
`Finish` は `Running` → `Stopping` のとき 1 回だけ送る (最後の結果でキューも窓も空になったとき、または中止操作のとき)。
中止の後に届いた結果も採用し、`Finished` の時点で結果が届かなかった窓の残りだけを数えずに捨てる。worker 完了を非blocking poll で採用して初めて owner を解放する。

job worker は画像の署名・既存説明文を確認し、canonical decode → 非破壊回転 → 長辺1024pxまでの縮小 →
RGB8 → 別プロセスの推論 → 署名を再確認して保存、を1件ずつ行う。中止後の処理中結果は保存せず、
既に保存した分は残す。モデルはジョブ内で共用し、終了で子プロセスを閉じる。App 終了時は共有 kill handle で
即時停止して join しない。detached を閉じてもジョブは続き、モデルの削除はジョブ終了まで受け付けない。
詳細は [計画 §21.7.3](local-vlm-caption-plan.md#2173-v1-3c-作成ジョブ)。

本の `resolve_book_cover` は worker で既存の一覧計画・固定表紙・変換済み書庫の判定を使う。
`thumb_loader` から cache 前の `prepare_load_request_stamp` と miss 後の
`resolve_read_after_cache_miss` を切り出して共有し、一覧の計画は UI 側に残す。
`ResolvedRead` は読む場所・選定証明・取得済み bytes・画像・子 WebP・寸法・署名を運び、
EPUB は署名確定から描画まで同じ世代 lease を保持する。子の保存済み代表では固定の持ち主と
解決済みの位置を残して、同じページを高解像度で読む。サムネイルの cache／取消／保存規約は変えない。
保存済み代表の再解決回数は探索深さに数えず、各段の選定に同じ `folder_thumb_depth` を渡し、再訪した本で止める。
UI の種類 hint は最上位も worker の metadata で照合し、`album.pdf` のような実フォルダも子ファイルを署名の基準にする。
本の作成済み判定は `cover_ref`・署名・モデル・プロンプト版の一致を必要とし、保存キーは元の本のパスとする。
変換とパスワードのモーダルは起動せず、未変換・パスワード不足・動画の表紙・読み込み失敗を数える。
詳細は [計画 §21.13](local-vlm-caption-plan.md#2113-v1-4b-の設計-2026-11-03)。

#### ローカル AI 説明文の削除 (§1.730)

`ui_dialogs/caption_delete.rs` が App の単一 `caption_delete` 状態で集計・確認・削除を進める。
一覧の右クリックから作成と共通の対象を捕捉し、全 phase を同じ可視 modal にして作成・閲覧開始と排他にする。
worker が read-only 集計後、クリックで確認したキーを既存 DB の単一 Immediate transaction で削除する。
Enter では確定しない。既存 trigger の反映待ち、索引通知と共有表示 cache 全消去を再利用する。[計画 §6.8](local-vlm-caption-plan.md)。

#### ローカル AI 説明文の表示 (V1-4a / V1-4b)

`App::caption_display: CaptionDisplayCache` は `ViewerContextBundle` の外に一つだけ置く。
物理画像・本のキーごとに読み込み中／読み込み済みの行・現在の署名と表紙照合結果を最大512件保持し、
全消去の `epoch` とキーごとの `gen` で古い結果を棄却する。上限超過は全消去し、LRUは持たない。
専用の単一workerを必要時に起動し、read-only SELECTと画像のstatまたは本の表紙解決を行う。結果はrootの
`App::ui`で非blocking pollし、共通情報パネルの「AI 説明」欄に投影する。既存のcontext別
メタデータcache／workerには追加しない。表示への再入場時も読み直し、完了までは既存の値を表示する。
表示開始の判定はeguiのviewport＋panel IDごとの一時履歴（frame／key）で行い、bundleへ状態を足さない。

作成ジョブの1件完了では結果によらずそのキーを消す。取り込み、STORESの付け替え・コピー・
復元・削除・孤児整理、本への追記による直接削除はAppの完了採用点で全消去する。
一覧の再読み込みでも全消去する。固定表紙・動画固定表紙の変更／解除と、その DB 行が変わる取り込み・
STORES でも全消去する。STORES の通知は `caption_display_stale` で3 DBの実変更を表す。
署名・本の `cover_ref`・生成時と今の回転の不一致は保存済みの文を残して「古い」と案内し、モデルがなくても表示できる。
回転は作成／表示workerで読み、ZIP・PDF表紙にもAppと共通のページキーで適用する。回転変更は入力キー単位で共有cacheを失効させ、
未解決の要求も結果の依存キーで照合し、無関係な項目を保持する。[§1.717](local-vlm-caption-plan.md#caption-rotation-1717)。
本は「この本」の★と同じ `physical_container_rating_key`（変換済み書庫は元パス）で
「この本の AI 説明」に出す。表紙は表示開始時に一度だけ worker で解決し、読めないときは古いと警告しない。
動画の表紙への変更は作り直しを案内せず、作成できない旨を出す。ZIP内画像・PDFページ個別の説明は対象外。
detachedは既存の共通パネルを使い、述語・viewport・bundleの交換は変えない。Remoteの表示とIPCは対象外。
詳細は [画像の設計 §21.11.2](local-vlm-caption-plan.md#21112-v1-4a-画像の説明文の表示) と
[本の設計 §21.13](local-vlm-caption-plan.md#2113-v1-4b-の設計-2026-11-03)。

### ループアニメーション (§1.1094)

Appの`Option<LoopAnimSession>`がROOT内のモーダルを1つ所有し、未完了処理の後片付けは`Option<LoopAnimTail>`が1つ所有する。通常viewer・detachedの表示変換や既存の補正文書とは別の所有者である。

| モジュール | 責務 |
| --- | --- |
| `loop_anim/model`・`timing` | 最大8効果層、freeze/camera、マスク、出力設定、検査付きrecipe/draft JSON、周期と位相 |
| `loop_anim/source` / `export_material` | 画像の結合と同じ編集snapshotから素材を準備し、PDF認証解決・注釈・RAW・縮小・hashをworkerで処理 |
| `loop_anim/derive`（UploadStateを含む）・`render` | 文書全体の派生snapshot、世代/revisionの採用、GPU資源、プレビュー/書き出し共通WGSL |
| `loop_anim/history`・`autosave` | 50手/512 MiBの履歴、直前リセット1手の保護、採用後のdocの自動保存期限 |
| `loop_anim/store`（LoopAnimIndexを含む）・`draft_writer` | `loop_animation.db`の検査付き読み書き、プロセス寿命のSave/Delete/Read列、出力鍵の世代付き索引 |
| `loop_anim/export` / `anim_export`・`anim_export_ui` | 位相ごとのoffscreen描画、MP4/GIFの符号化と公開、公開後のrecipe保存、保存先/命名/警告の共通UI |
| `loop_anim/presets` | 8つの組み込みプリセットの文書操作。既存層を残して追加し、上限超過は組全体を拒否 |
| `ui_loop_anim`と子module | phase、開く/閉じる/リセット/書き出し/開き直し、固定パネル、選択、入力、popup、jobと結果適用 |
| `mask_edit::input` / `mask_edit` / `vector_edit` | 補正レイヤーと共有する入力判断、対象選択、alpha編集と図形変換 |

phaseはReading→必要時ChooseDraft→Loading→Editingを基本に、MaskJobPending・ConfirmReset・ConfirmClearFixed・ExportDialog・Exporting・ExportDoneを同じセッションへ含める。閉じる入口は`close_loop_anim`で、stroke確定→job取消→最終自動保存enqueue→閉鎖。トレイ格納では窓とstrokeを維持し、通常終了を止めない。Remote取得では未完了job・GPUのArc・lease・VRAM会計をtailへ移し、App-global pollが全終端を回収する。

固定のfreeze/cameraはOption<AnimMask>/Option<CameraMotion>で、有効な設定か未設定だけを持つ。CameraMotionはaspectと開始/途中のCameraPose（zoom/center）を正本とし、絶対矩形を保存しない。カメラがある間のUI/出力のaspectはcamera.aspectを読み、比の変更も文書履歴へ入る。Undo/Redoはaspectと両poseを一緒に戻す。カメラ無しではUIの選択値を使う。矩形への変換はmodel::camera_frameだけで、描画・書き出し・枠線・検査が共有する。保存poseはconstrainedと一致することを必須とし、編集側で制約し、検査では不一致を拒否する。描画時に黙って保存値を補正しない。出力候補と枠の表示寸法はwork_size/aspectの画素crop辺長と最大zoomから直接求め、矩形の丸め済みの幅を逆算しない。矩形からのzoom/aspect候補の逆算は無い。初期値は両poseのzoom=1.0/center=crop中心との完全一致。チェックOFFは削除で、初期値から変更がある場合だけConfirmClearFixed { edit, target }で確認する。取消は文書・履歴を変えず、削除確定はedit.adoptで1 Undoにする。無効な保持値という状態は持たない。リセットはNone/Noneへ戻し、SlowZoomはパラメーターのcameraを置換する。未リリースのJSONは新形式だけを読み、旧矩形形式の読み替え・DB移行を加えない。

確定doc、編集中stroke、採用済みGPUを分離する。筆はbefore/work/layer/stroke_previewを持ち、dirty矩形だけ評価・uploadする。保留previewは層別mapで保持し、その層の派生適用または非stroke編集で外す。履歴・削除・取消・closeはdraw側参照も外し、VRAM計上は重複を除く。ベクター/gradientのドラッグは輪郭を更新し、確定時に派生要求を出す。バケツ・囲み/多角形・1px処理は補正レイヤーと同じ同期処理である。

11効果のうち色と光4種は変位/流れと下地合成の後、粒子はその上、編集中マスクは最後に描く。色と光・粒子にはfreezeを掛けない。Layer160 bytes/Frame1376 bytesを維持し、seedは上下16bitを有限f32で渡す。きらめきの要求長さは独立に保存し、実際の支持範囲だけmin(length,grain)とする。追加の場/textureは持たない。

素材snapshotは開く時にUIで1件だけ取得する（画像の結合と同じ§1.177の既知の同期読み込み）。PDF復号と新DBのI/Oはworkerだけが行う。採用後の確定変更から1.5秒、またはcloseでdraft writerへ渡す。Reopenは出力recipeだけを読み、保存したwork_sizeで採用後に元画像のdraftを置き換える。

書き出しは`DepthExportWorkers::spawn_typed`とprocess ownerのjoinを共用し、並行数1で符号化する。通常/tailの結果は`apply_loop_anim_export_outcome`へ集め、公開済みrecipeの索引失効を適用してから資源を解放する。draft writerとsession/tailの未回収Exportingは共通`loop_anim_writes_pending`で書き手busyに数える。改名/削除/移行との順序は既存STORESと共通受付が所有する。

固定通知帯はスクロール外の1行、状態/noticeの有無で本文やpopupを動かさない。wheel所有はパネル先頭で1回決め、popup所有中は本文のmouse_wheelを無効にする。loop専用Pluginのinput_hookが、新RawInputの取込み前に終わった所有者のpendingだけを破棄する。共有keyboard policyのviewport/pass snapshotを参照し、他機能のpopupには作用しない。

正本は[設計書](sns-animation-tool-plan.md)、経緯と統括による検証記録は[段A](sns-animation-tool-stage-a-implementation.md)・[段B](sns-animation-tool-stage-b-implementation.md)・[段C](sns-animation-tool-stage-c-implementation.md)・[段D](sns-animation-tool-stage-d-implementation.md)を参照。A〜Dの実装と関連検証/独立レビューの完了は統括報告に基づく。名称・つまみ・プリセットの見た目の利用者確認は確認用ビルド2で扱う。

### UI オーバーレイ / ダイアログ

パラパラ再生 (§1.995) は `flipbook/model.rs` の時刻・並び・寸法・GPU 予算の純粋な計算と、
`flipbook/worker.rs` の専用読み込み worker、`ui_flipbook.rs` の ROOT 内オーバーレイに分ける。
App の `flipbook: Option<FlipbookSession>` が準備・再生・texture・取消を一つの寿命で所有する。
対象は開いた時点で固定し、元画像と保存回転だけを読み、既存の `fs_cache` や先読みは使わない。
最大 4 本の worker と容量 8 の channel で全コマを準備し、PDF の要求は `HighNormal`、
パスワードの復号は PDF ごとに worker で 1 回だけ行う。結果を送るたびに ROOT の repaint を要求する。
UI の texture 登録は出力フレームごとに 32 MiB / 8 枚まで (最初の 1 枚は例外) とし、mipmap は作らない。
共有 GPU pool の一覧モードの全画面側から既存の一覧以外の会計を引き、最大 1 GiB・下限 64 MiB の予算を決め、
準備・再生中の texture は `VramSubsystem::Flipbook` に計上する。閉じると専用 texture を解放する。
アプリ全体の共通モーダルと document-open admission に登録し、別窓も入力を受け付けない。
`close_flipbook(reason)` が利用者の閉鎖・ビューアを開く操作・準備失敗・Remote 取得・終了の後始末を集約する。
停止は直前の確定した出力フレームのコマを保持し、一覧へのカーソル復帰とビューアを開く操作は一覧世代を照合する。
書き出しは再生と同じ並びの純粋な計算を使い、MP4 / GIF として保存する。
`flipbook/export_model.rs` が出力の時間・寸法・警告を計算し、`flipbook/export_worker.rs` が読み込みとエンコードを担当する。
設定・進捗・結果は `ui_flipbook/export.rs` が描画し、`ui_flipbook.rs` が再生画面との入力境界を所有する。
準備結果の寸法 (縮小・保存回転の前、AI のときは拡大後) と PDF ページの区別をセッションに保持し、texture の寸法を出力寸法の基準にしない。
元画像の読み込みと保存回転は `flipbook/worker.rs` の `load_rotated_frame` を共有する。
再生は従来どおり予算で縮小してから回転し、書き出しは回転した後で出力キャンバスへ収める。
書き出しの job はセッションが持ち、既存の `DepthExportWorkers` が実行・取消・終了時の join を所有する。
読み込みは最大 4 本・先読み 8 ステップで worker の scope 内に収め、全読み込みの終了後に終端を通知する。
書き出しの画面は再生画面の中のモーダルとし、設定・進捗・取消待ち・結果を一つの状態で切り替える。
書き出しの設定は `settings.flipbook_export_options` だけが所有し、画面から直接更新する (§24)。
既存の終了時・トレイ退避時の保存に乗せ、画面から同期の設定保存は呼ばない。
各コマの spec が見えている元パスと名前の材料を保持し、除外後の先頭から保存先と名前を決める。
名前の展開と元ファイルの実体パス照合は画像エクスポートと共有する。
保存ファイルは `PartialOutput` で確定し、公開時の連番・スキップ・上書きを worker が扱う。
エンコードは `anim_export::encode_with_workers` に集約し、再生順・保存先・名前・UIはパラパラ再生側に残す。
`depth_export::spawn_typed<T>` は進捗と型付き結果を1本のchannelで返す。同じprocess ownerへ登録し、
既存の3D写真・パラパラ再生は既定型 `DepthExportSummary` と従来のメタデータ取得を保つ。
AI 拡大 (§23) はセッションの元画像 / AI 拡大の variant と、既存の準備に属する Open / Switch の目的で所有する。
開くたびに元画像から始め、全画面の自動 AI 拡大の ON/OFF とは連動しない。
切り替え中は再生操作を止め、専用 worker 1 本から本の AI runner を呼ぶ。runtime の準備待ちから実終了まで活動 lease を保持する。
テクスチャを添字ごとに置き換え、今回の pass の Ready / Failed で採否を決める。古いテクスチャの有無では判定しない。
失敗したコマを外した後は `model::remap_flipbook_frame` が旧添字と新しい並びを対応付け、止めた画像と cycle を保つ。
AI の出力寸法を `source_size` に保持し、書き出しも元画像から同じ AI 拡大を行う。通信・保存データは増やさない。
詳細は [パラパラ再生の設計](flipbook-995-plan.md)。

画像の結合 (§1.904) は `image_combine/` の options / layout / label / render / worker / store と、
`ui_dialogs/image_combine.rs` (設定欄・プリセット・やり直しは子モジュール) を使う。
App は `image_combine: Box<ImageCombineState>` の1ポインタを持ち、session・要求番号・索引・Tools メニューの判定用 snapshot
(テスト時の作業量カウンタも含む) をその中にまとめる。`image_combine.session` が
ReopenLoading / ReopenMissing / Dialog / Writing の単独所有者で、書き出し以外は共通モーダルと document-open admission の両方へ登録する。
専用スレッド1本が batch の編集snapshotを下見から出力まで保持し、共通 `ExportPending` へ Step / Completed / 終端を送る。
1件の準備は `export_material::prepare_export_material` と `ExportMaterializer::load` を呼び、
受け付けたsnapshotは保存時も再利用する。resolverのPDF認証取得は呼び出し側が渡せるが、
画像の結合は従来の `image_combine_pdf_password` を渡す。
`ExportOrigin::Combine` の終端・切断・完了後の閉じるは同じ finish handlerへ入り、sessionのtakeで1回だけ採用する。
保存通知の OpenInViewer は既存の明示パス activation へ渡す。前回値とプリセットは Settings 内にあり、
構成は worker が `combine.db` へ保存し、画像・フォルダ側サイドカー・設定の持ち運び・メタ情報転送には入れない。
各元画像の `composition_identity` 欄は必須とし、変換キャッシュのパスとは別に論理的な出力権限の識別子を保持する。
欄が欠けた構成は読み込まず、理由を通知してログに残し、DB の行は保持する。
元画像ごとの `annotation_space` は実際に使った snapshot の注釈座標基準を保存し、再読込で同じ基準を使う。
記録がなく正確に基準を得られない注釈付きベクター PDF は対象ごとの読込失敗にし、推定した寸法で合成しない。
`image_combine.index` は構成のある出力キーだけを持つ。書き出し完了・構成なしの再確認・STORES の変更確定後に
全件を非同期で読み直し、最新世代だけを採用する。右クリックのやり直し可否はこの索引から I/O なしで決める。
改名・移動は出力キーだけを引き継ぎ、削除は行を消す。構成内の元画像の絶対パスは変更しない。
やり直しは worker が構成と元画像の有無を読み、既存の編集snapshot規則で下見へ渡す。置き換えは形式・場所・名前を
元の出力へ固定し、元画像を上書きしない保護を経て書く。
メニューの可否は借用した選択とスタックの索引から101件で打ち切って数え、メニューの所有者に保持する。
対象キュー・ページキー・メンバーのパスは受付後に作る。操作の出力が監視によって先に一覧へ入った場合も、
共有のEqual再走査が一覧の所有条件を確認して既存の操作後選択ヘルパーへ渡す。


| モジュール | 役割 |
| --- | --- |
| `mask_edit/` | Appに依存しないf32 alpha編集・編集対象選択・図形変換。`input.rs`は押下の優先順・対象／道具の切替・継続／終了・頂点戻しの所有の純粋な判断。文書Redo／Undoのキー順は`undo_ops`が所有。入力判断の第2段で補正レイヤーとループ側を同じ判断へ接続（第2段は実行検証待ち） |
| `ui_adjustment_panel.rs` | 画像フルスクリーン左パネル。`画像補正 / 表示トリム / ブックマーク` の 3 タブを持つ。画像補正はプリセット切替・AI 設定・保存スロットを扱い、ヘッダーの 消しゴム / 補正レイヤー / 隠蔽加工 / 切り取り アイコンからそれぞれ `×` 付き独立左パネルを開く。ブックマークは現在の本のサムネイル一覧、ページ移動、DB 行削除を扱う。エクスポートアイコンは `Ctrl+E` と同じダイアログへ合流する。補正レイヤーは `local_adjust_lab` と同じ左パネル + 右ツールパネル構成で、効果 UI、マスク編集、U²-Netp 被写体生成、クラシック領域分割生成を UI thread 外の worker 経由で扱う |
| `ui_crop.rs` | 切り取り (crop) モードの独立左パネル。比率選択 / 有効化・解除 / 自動クロップ / X・Y・W・H 数値入力、crop 外暗転 overlay、ハンドルドラッグ、見開きから Single への pivot を扱う。実際の切り出しは capture / export の最終段 (`export_crop.rs`) |
| `ui_view_trim.rs` / `view_trim.rs` / `view_trim_db.rs` | 表示トリム (読みながら使う表示専用の余白カット)。フルスクリーン左ホバーパネルの `画像補正 / 表示トリム / ブックマーク` タブから、`トリムなし / 自動余白カット（本全体） / 手動設定` をラジオで選ぶ。`手動設定` のときだけスライダーの直上に `適用範囲：[本全体][このページ]` を出し、enabled なページ個別行の有無から選択を導出する。手動設定では単ページ / 見開き連動 / 見開き左右別の 0〜20% トリムを調整する。`draw_fs_image` / `draw_fs_spread` の fit 基準 bbox と描画 UV を変え、bbox 外は背景に落とす。見開き中央側のトリムは左右の見える端を gap に合わせて再配置し、操作判定は見える rect を使う。モード / 本全体設定は本キー、ページ個別設定は `page_path_key` で `view_trim.db` に保存する。表示解決は `idx` ごとにページ個別設定を優先し、無ければ本全体へ戻す。トリムなし / 自動余白カットはページ個別設定を参照しない。mIV Remote の Page worker は DB を read-only で開き、container address・物理表示 slot・見開き相手から同じキーと `None` / `Book` / `Page` / `Auto` の bbox を解決して、端末用 JPEG の resize 前だけ crop する。Remote の変更要求は既存要求ownerがreceiptを待ち、composition serviceのFIFO workerから既存 `ViewTrimDb` へ正規の `ViewTrimBookState` のまま保存し、core の clamp と共通 generation 無効化を通す。Remote からページ個別設定は作らない。Auto の見開き相手は待たず raw decode し、上下を本体と同じ規則で調停する。保存 / エクスポート / crop DB には影響しない |
| `book_bookmarks.rs` / `bookmark_browser.rs` | 本ページの安定 identity を `book_bookmarks.db` へ非同期保存し、既存 `video_bookmarks.db` と合わせた全メディア横断 read model を構築する。アプリ内の本 / ページのリネーム、製本ページの並べ替え・別本移動は旧 path → 新 path mapping を専用 transaction で identity へ反映する（missing 行保持のため共通 hard-purge store には含めない）。横断一覧は専用ダイアログを持たず `TopLevelGridSurface::Bookmarks` として通常の `App.items` / facet / details 表示へ載せ、ID・位置・登録日時・欠落状態を sidecar row に保持する。SQLite、存在確認、動画 WebP decode、ZIP / PDF 列挙、削除は worker 側で、ZIP / PDF の missing inventory は一覧構築中にコンテナ単位で共有する。削除は DB 行だけを対象にし、元メディアへ filesystem 操作を行わない。横断一覧から開く要求は単調増加 request ID と target identity を path resolver、RAR / 7z / LZH の `ArchiveConvertState`、viewer 待機まで運ぶ。元アーカイブ → 直接 RAR / 変換キャッシュ ZIP は owner 付き内部遷移とし、navigation / activation / cancel / disconnect / timeout は一致する owner と変換 receiver だけを終了して stale completion を表示へ適用しない |
| `app/view_trim_books.rs` | §1.1396 表示トリムの本別設定表を App が共有所有する。抜き出した一覧、ブックマーク、閲覧履歴はページ番号から元の本の exact / fallback キーを導出し、表・個別行・窓の保存待ちで描画と保存を解決する。画像の親フォルダ・PDF/EPUB の文書パスから正規化済みキーへの変換も表内で再利用する。通常の本の context 内設定は従来の経路を使う。構成 service の同じ FIFO で表を読み、専用書き込み世代を照合して採用する。`PendingViewTrimSave` は context bundle 内の保存待ちを保持する。変換済み外側 ZIP のブックマークの既存のパス問題は別項目 (§8.1)。実機確認は未実施 |
| `ui_analysis_panel.rs` | 画像分析パネル (右端オーバーレイ)。色情報・ヒストグラム |
| `ui_metadata_panel.rs` | 右情報パネル (AI メタデータ + EXIF + XMP ツイート情報 + 類似画像)。類似タブ・照会表示・サムネイル要求と完了channelは `ViewerContextBundle` が所有する。可視カードとhoverページ帯の需要だけを描画後に処理し、workerは4枠、GPU uploadは1フレーム1件、派生キャッシュは512件以内に保つ。要求IDと内容stampを照合して退避・取消後の古い完了を拒否する |
| `ui_erase.rs` | 消しゴムモード (筆 / 囲み / 直線 / 縦線 / 横線 / 矩形 / 楕円 → MI-GAN で inpaint) |
| `ui_conceal.rs` | 隠蔽加工モード (同じマスク編集 UI でモザイク / 塗りつぶし / ぼかしを合成) |
| `edit_preview.rs` | 消しゴム・隠蔽の結果プレビュー共通受付。キー保持の解放待ち、目ボタンとの合成、プレビュー中の primary stream 所有を担当。処理要求・cache・viewport 配送は各既存経路を使用 |
| `ui_dialogs/` | 環境設定・サムネイルキャッシュ管理・変換済みアーカイブ管理と EPUB 変換キャッシュ管理の独立したダイアログ (`archive_cache_manager.rs`)・アーカイブ変換ダイアログ (`archive_convert.rs`)・お気に入り編集・スライドショー設定・ネットワーク上のデータ保存先に関する起動案内等。アーカイブ変換は `ArchiveConvertState` が scan / password retry / convert 共通の cancel token と completion policy を所有し、state drop と競合 navigation で worker と receiver を同時に終了する。モーダル相当の表示状態は `App::common_modal_dialog_open` に集約し、`process_scroll` のポインタ直下 floating-layer guard と組み合わせてダイアログ内 wheel の背面グリッドへの伝播を防ぐ。TensorRT パック取得のような長時間ツール Window はモデルレスとし、表示中も閲覧を止めない |
| `native_name_dialog.rs` | 名前変更 / 新規フォルダ作成で共有する Windows 標準の単一行入力画面。メモリ上のダイアログテンプレートを同期モーダル表示し、IME・書記素編集・クリップボード・Undo を OS に委譲する。非 Windows では no-op stub |
| `ui_dialogs/preferences/operation_customize/` | 共通draft上の「操作から探す」「入力から決める」「動きの設定」。候補・画面別設定・まとめて設定の確認・キー重複表示・描き取りを担当。未確定変更がある間は共有画面への移動を止める |
| `ui_dialogs/preferences.rs` | 環境設定ダイアログの状態、App 連携、ツリー / ページ dispatch。環境設定と操作カスタマイズの draft は App が `Option<Box<PreferencesState>>` で所有し、ページ追加による App のスタックサイズ増大を避ける |
| `ui_dialogs/preferences/pages.rs` | 環境設定の各 `page_*` 描画関数 |
| `ui_susie_diagnostic.rs` | Susie プラグイン診断パネルの描画。環境設定の「ファイル処理 → Susie プラグイン」ページから切り出し、`PoolStatus` 各バリアントごとにメッセージ・配色を出し分け。`egui_kittest` のスナップショットテスト対象 |
| `changelog_markdown.rs` | 更新履歴 (GitHub release body) の Markdown サブセット描画。バージョン更新ダイアログ (`ui_dialogs/update_notice.rs`) から呼ばれ、見出し / 箇条書き / `**強調**` / `` `コード` `` / `<kbd>キー</kbd>` を整形。`egui_kittest` のスナップショットテスト対象 |
| `version_highlights.rs` (v2.0.0) | 更新後の「重要な変更点」(④)。exe 埋め込みテーブル + 純関数 `highlights_to_show` (またぎ累積、unit test) + 描画 `render`。ダイアログは `ui_dialogs/whats_new.rs`。`update_check` (更新前・ネット・全文) と別物で、更新後・オフライン・操作/既定変更の主要部分のみ。`whats_new_acknowledged_version` から未読を選び、利用者が閉じたときだけ保存。main の起動通知は `startup_notice_viewer_open` で3モードの閲覧中を保留し、描画とモーダル判定を同じ visible helper へ揃える。詳細は [変更点表示計画 §2](version-highlights-plan.md#2-トリガと既読記録-12322026-10-19) |

本のしおり DB の読み取り専用入口は、DB 未作成と `sqlite_master` に `book_bookmarks` 表がない状態を、どちらもしおり 0 件として扱う（書き手は表を作成してから保存する）。
表の確認は `book_bookmarks::open_readonly_at` に集約し、メタ情報転送・Remote・集約ビューで共有する。破損・ロックなど、ほかの SQL エラーはそのまま返す。

### 検索 / インデクサ / タグ

**全体像は [search-architecture.md](search-architecture.md) を参照**。

| モジュール | 役割 |
| --- | --- |
| `search_query.rs` | 検索クエリのトークナイザ + マッチャ (AND / OR / NOT / `"..."` フレーズ、`MatchMode`)。Ctrl+S/F/G共通、Everythingは通さない |
| `search_input_quiet.rs` | 検索欄共通の300 ms定数・時刻を外から渡す待ち予約。タグビューだけ予約を使用し、変換中は保留、確定・取消後に待ち直す。Ctrl+Gは定数だけ参照し既存動作を維持 |
| `search_request.rs` | 既存検索欄の渡し先と文字列、項目の名前生成、入力欄 id に結び付いた全選択の一時印。新しい永続データは持たない |
| `app/search_request.rs` | 一覧の「名前で検索」と3つの Grid KeyAction の共通受付・入力受け渡し。既存セッションを開き、Enterまで検索を実行しない |
| `search_norm.rs` | `normalize_for_match` — ingest / クエリ / post-filter で共有する唯一の正規化関数 (lowercase) |
| `search_index_db.rs` | Ctrl+S 用 `search_index.db` (お気に入り配下のフォルダ / ZIP / PDF / 動画名) |
| `fts_index.rs` | Tantivy 0.26 ラッパ。`IndexDoc` / `Fields` / `QueryFilters` / `build_bigram_and_query` / `search_page`。bigram tokenizer + lower_caser |
| `fts_meta.rs` | `fts_meta.db` (SQLite) ラッパ。ファイル単位の管理メタ (path / mtime / size / status=Ok\|Failed / index_generation)。検索原文は持たない (Tantivy STORED に集約) |
| `ingest_text.rs` | `PerSourceText` (filename / exif / xmp_tweet / png_prompt / pdf_meta / video_meta / sidecar / ai_caption / transcript、旧 tags は移行専用) のビルダー |
| `derived_text.rs` | `STORES` に登録した索引用の派生テキスト（AI 説明文・文字起こし）の読取、範囲内の反映待ちと revision 一致による確認を共用する。既存の索引 worker 上で使う |
| `ingest_worker.rs` | メタ抽出 + Tantivy buffer + バッチ commit + commit 成功フレームでのみ SQLite を更新 (Tantivy First 書き込み順序) |
| `indexer_manager.rs` | 索引の構成 worker への設定の提出、進捗の参照、Ctrl+G ワーカー spawn、App drop 時の停止を担う |
| `file_list_db.rs` | `file_list.db` (SQLite) ラッパ。監視する場所にあるファイルの一覧と、場所ごとの完走印 |
| `file_list_runtime.rs` | 監視と一覧の場所を決め、場所ごとの worker を所有し、変更を索引と別バージョン索引の登録へ配る |
| `file_list_supervisor.rs` | 場所単位の worker。FsWatcher + 変更の反映 + フォルダを歩く処理。一時停止と停止を 1 フォルダごとに見る |
| `file_list_migration.rs` | 更新後の最初の起動で `fts_meta.db` の行から一覧を写す |
| `index_list_feed.rs` / `index_list_compare.rs` | 土台の知らせの受信と、一覧と `fts_meta.db` の範囲の比較 |
| `indexer_supervisor.rs` | アイテム索引が有効なお気に入り単位の supervisor。土台の知らせを受けて比較・ingest・派生文の反映を担う |
| `indexer_progress.rs` | Supervisor → UI への進捗 `ProgressReporter` |
| `search_walker.rs` | 1 フォルダずつ読む歩き方と、種類・除外・リンクの判定 |
| `search_watcher.rs` | notify-rs `ReadDirectoryChangesW` ラッパ + 500ms debounce + rename 正規化 |
| `name_index_supervisor.rs` | Ctrl+S 用 名前索引 supervisor (初期バルク + notify-rs 追従) |
| `name_bulk_indexer.rs` | Ctrl+S 初期バルクスキャンの本体 |
| `global_search.rs` | Ctrl+G streaming クエリワーカー (Searcher snapshot 固定 + ページング post-filter) |
| `global_search_ui.rs` | Ctrl+G 検索バー + drill-down ビュー + Aggregated / DrilledInto 集約 |
| `similar_image.rs` / `similar_index.rs` | 画像・ZIP/PDFページの共通Proxy生成と、別バージョン索引のscheduler・非同期照会。お気に入り対象変更とwatcher通知を集約し、索引は全体16/同一volume8、操作中1/1、明示pause中0/0で走査する。本はstagingへ全ページを書いてからCompleteを原子的に公開する。索引中も公開済みsnapshotを保持し、storeの単一SimilarArrayOwnerがbase I/O・変更履歴適用・公開・pruneを直列処理する。単体照会はbase/deltaの線形検索後にSQLiteでorigin/hitのitem ID・revision・署名を検証し、origin key + query scope revision + publication revisionの最大6件cacheを使う。NotIndexedの完成結果と現在Running由来のPreparing表示は分ける。prefillとpurgeはscheduler存続中の同じDB ownerで直列化する。本照会のcommon判定・世代整合の未修正点は[レビュー修正計画](duplicate-detection-review-fixes-20260907.md)を参照 |
| `similar_array_owner.rs` | managerの固定data_dirごとに一つの検索配列owner。初期load/rebuild/refresh/compaction/replace・snapshot/revision採用・store照合後のhistory pruneを一つのworkerで所有する。構成変更でloadを取消さず、同store/seqの公開済み事実からackを返す。UIは要求と短い状態参照、shutdownはclose通知だけを行う。実I/O失敗は公開済み配列を保持して通知し、次回プロセス起動へ回す |
| `similar_search_array.rs` | SQLiteから派生する不変base/deltaとsuperseded mask。BaseArrayのメモリは署名32byte配列とmetadata16byte配列に分離し、合計48byte/行を保つ。MIHは同じbaseの署名だけを走査し、hit時だけidentityを読む。similar.baseは1行48byteのitem ID・PDQ・品質・revisionとheaderの適用済みseqを保存する。ロード時にstore ID、hash/proxy/形式version、行数・ファイル長・item ID順序、本文SHA-256を検証する。DBの最新状態への追随は、その後の変更履歴適用が担う。変更履歴をdeltaへ適用し、更新/削除されたbase行をmaskする。compactionは新baseを非同期構築してcutoff後のdeltaを保ち、利用中snapshotを変更しない。旧rowid/key hash方式のsimilar.compactは移行前の形式で、現行検索には使わない |
| `similar_db.rs` | 別バージョン検索の正本similar.db（schema 3）。明示AUTOINCREMENTのitem_id、revision、PDQ-256/品質、寸法・形式・保存場所を保持する。公開行の追加・署名更新・削除と同じtransactionでitem_changeへ変更連番を記録する。本のstaging/Complete公開、favorite OFFのpurge、prefill、ページ順修復を所有する。ページ順versionは変更履歴と別に管理される。base射影はCOUNTで確保したSoA BuilderへSQL行を直接詰め、BaseSearchRows（BaseArrayの公開名）を全件コピーなしで渡す |
| `io_semaphore.rs` | `GlobalIoSemaphore` — UI / PDF / サムネ / インデクサ横断の I/O 同時実行制御 (Low/Normal/High) |
| `tags_db.rs` | `%APPDATA%/mimageviewer/tags.db`。手のタグの `item_tags(item_key, tag, tag_key, applied_at)` / `tag_item_state` / `tag_meta` と、AI タグの `auto_tag_items` / `auto_tag_terms` / `auto_tag_hidden` を保存する mIV タグの正本。最初のタグ書き込み前に `tags.db.bak1`・`bak2` の 2 世代でローテート (`bak1` が 24 時間以内なら作らない。作れた後に旧版の `bak3..bak10` を消す)。設定 ON 時だけ `mimageviewer.dat` に実ファイルの手のタグをバックアップし、import 同期状態はタグ用に独立管理する |
| `auto_tags.rs` / `auto_tag_store.rs` / `tag_dictionary.rs` / `auto_tag_job.rs` | §1.946 AT1a/AT1b・§1.1028。`auto_tag_items.terms` に 1 ファイル 1 行で語の番号と f64 の点数を保存し、`auto_tag_terms` で英語名・区分を共有する。`auto_tag_hidden` と手のタグは独立し、唯一の読み取り層で許可・除外・しきい値・上限を適用する。日本語名は辞書だけで持つ。型付き活動がモデル取得待ち・作成・停止・完了・消去を所有。Grid/ツールメニュー、設定の AI タグ付け、進捗窓へ接続する。表示設定と辞書は共通の版を進める。詳細は [保存形式の設計](ai-tag-store-1028-plan.md)・[AT1b 引き継ぎ](autotag-946-at1b-handoff.md) |
| `auto_tag_display_cache.rs` / `auto_tag_panel.rs` / `app/auto_tag_display.rs` | メタ情報パネルの自動タグは App 共通の worker キャッシュで読む。本は元の本のキーで読み、表紙は署名・回転との比較にだけ使う。設定版・項目の読み取り世代が一致する結果だけ採用し、変更通知のキーだけを失効する。外す・戻す・消去はタグ writer の FIFO に入り自動専用の結果を返し、コピーだけ手のタグの受付・Undo・完了処理を使う |
| `tag_ops.rs` | UI からのタグ操作ファサード。6 種の実パス item を対象に all-or-nothing 付与/削除を決め、worker へ投入 |
| `tag_write_worker.rs` | UI → tags.db 更新 worker。通常タグ操作ではメディア本体 / XMP サイドカー / Tantivy へ書き込まない |
| `xmp_writer.rs` | XMP ratingなど現役metadataの書換 helper。旧XMPタグの自動seedと手動移行は廃止済み |

### その他

§1.946 AT1c は、タグビューと Remote/MCP の検索で手の層と自動の層の当て方を共通化し、
AND・時刻・重複除去・LIMIT を合わせて処理する。App が辞書・表示設定の不変 context を
`SharedReaders` / `CollectionEngine` へ公開し、MCP だけが要求の許可を私有の写しへ当てる。
`auto_tag_suggestions.rs` は入力補完の専用 worker と要求単位の receiver の寿命を所有する。
メタ情報転送 v15 は保存した作成記録・語・外した語を従来のファイル形式で運び、欠落・明示null・値ありを区別する。
書き出しは列を名前と区分へ戻して英語名順、取り込みは取り込み先 DB の語の番号を引き直す。
作成記録の無い語は捨て、外した語は残す。tags.db の初回変換は設定読込後・Collection actor/SharedReaders/Remote/MCP/App の生成前に
専用 worker が退避・変換・VACUUM を所有し、起動スレッドは進捗窓のメッセージを回す。変換失敗は通知して起動を終了する。
実装箇所・未実施の検証は [AT1c 引き継ぎ](autotag-946-at1c-handoff.md) を参照。

`crates/capture-file` (`mimageviewer-capture-file`) は取り込みのファイル名・日時と月・
出どころ URL・Mark of the Web を共有する軽量部品 (§1.818 段階1)。画像デコード・
clipboard API・egui・本体 crate に依存せず、PNG 保存と HTML 取り込みが同じ規則を使う。
ブラウザ連携の保存先と管理フォルダの重複判定も同部品に置き、設定画面の保存先操作・登録・中継 exe が共用する。
MOTW 書込みと保存先の祖先解決は worker 上でのみ行い、既存の保存形式・公開処理は変えない。

| モジュール | 役割 |
| --- | --- |
| `gpu_info.rs` | GPU 情報取得 (VRAM サイズ等)。取得失敗時の 4 GiB fallback を含む共有 pool の入力を提供する |
| `vram_budget.rs` | mImageViewer 全体の GPU メモリ予算の単一所有者。永続設定の割合から共有 pool を求め、一覧 / フルスクリーンの 80% / 20% 配分、RGBA8 bytes / texels 換算、HIGH / LOW 水位を導出する。0% は無制限として明示的に扱う |
| `monitor.rs` | モニター情報取得 (DPI 等) |
| `open_with.rs` | Windows の関連付けアプリ列挙と EXE 選択。列挙結果は実行パスではなく `IAssocHandler::GetName()` の handler ID として保持する。起動 worker 内で対象拡張子の handler を再列挙し、既存の Shell `IDataObject` 生成経路を介して `IAssocHandler::Invoke` を呼ぶ。利用者が明示選択した EXE だけを process spawn へ渡す |
| `file_drag.rs` / `file_drag/async_data_object.rs` | グリッドから外部へのファイル D&D 送出。Shell `IDataObject` を送出専用 STA 委譲ラッパーで保持し、`IDataObjectAsyncCapability` で非同期を交渉する。1ドラッグ1 owner、App へ完了を戻さず、終了時に転送を待たない。共有 Shell helper / クリップボード経路は従来どおり。`docs/file-drag-drop-design.md` §12 |
| `os_theme.rs` | Windows の「アプリ用の色」(レジストリ) を検出し、egui::Visuals へ適用。初回起動時に `Settings::ui_theme` の初期値を決める |

GPU テクスチャの利用許容量は `vram_budget.rs` の共有 pool だけから導出する。サムネイル側と
フルスクリーン側が物理 VRAM を別々に取得して独立上限を持つことは禁止し、AI 完了結果の保持
`Arc<ColorImage>` は GPU ではなく CPU メモリ用の独立 LRU とする。

---

## 3. データフロー (俯瞰)

詳細は [display-pipeline.md](display-pipeline.md) を参照。ここでは 1 画面分だけ:

```
ユーザー操作 (キー/マウス)
    │
    ▼
App::ui() 内の入力ハンドラ
    │  ├─ load_folder(path)         → フォルダ/ZIP/PDF 切替
    │  ├─ start_fs_load(idx)        → フルスクリーン画像ロード
    │  ├─ apply_rotation(idx)       → 回転の DB 更新
    │  └─ preset 切替 / 補正変更    → final pipeline cache クリア
    │
    ▼
各ワーカーに LoadRequest を投げる / テクスチャキャッシュを無効化
    │
    ▼
次フレームの poll_* / ensure_final_composite_*() 等で結果取り込み
    │
    ▼
ui_fullscreen.rs / ui_main.rs が「表示用テクスチャ」を選んで描画
    (final_composite_cache > edit_result_cache > fs_cache の優先順位)
```

**「どのテクスチャを表示するか」の決定ロジックは `ui_fullscreen.rs` に集中している**。
補正や AI を追加する時は、ここの選択順序を必ず確認すること。

---

## 4. 永続化ストア一覧

アプリ管理のストアは通常 `%APPDATA%/mimageviewer/` 配下 (data-dir の指定時はその場所)。
本の実体と利用者が指定して書き出すファイルは別の保存先を持つ。

`settings.db` の追加表 `video_audio_track_choices` は動画・音声ファイルごとの明示的な音声トラック選択を保持する。
再生位置の表とは独立し、`Settings::save()` 時に既知列だけを書き込む。

§1.335 の `startup_list_restore` は既存 Settings 全体保存の一つの record として `settings.db` に
置き、専用 DB／journal／別の pending 正本は作らない。明示一覧の target と対応 cursor を対で
保存し、旧 `last_folder` と cursor は初回だけ移行する。Preferences OK は live record を保持し、
設定 transfer は利用データとして除外する。新しい field の存在が移行済みの証拠になる。

| ファイル | 内容 | 書き込むモジュール |
| --- | --- | --- |
| `settings.db` (SQLite, 2026-05 移行) | アプリ全体設定・グローバルプリセット・保存スロット・お気に入り (`FavoriteEntry { id: Uuid, name, path, auto_index_{structure,metadata,thumbs,similar} }`)・タグ定義 (`Vec<TagDef>`)・VST3 chain 設定 (大型 BLOB)。**SQLite トランザクション + `VACUUM INTO` で `settings.db.bak1..bak10` に世代スナップショット**。`schema_meta.app_version` は open 時でなく正常な `save_full` の commit 時に更新し、各 snapshot の保存元版を保持する。物理的な Corrupted 検出時だけ `.corrupted-<ts>-<seq>` 3 セット (main + WAL + SHM) で quarantine、bak1→bak10 を新→古で試行し復旧する。保存元版が現バイナリより新しい、または未知の設定 enum / field がある場合は `IncompatibleSettings` とし、main と backup chain を変更せず save 抑止する。復元 UI は bak1..bak10 と `settings.db.preupgrade-v<old>` の保存元版・互換性を一覧表示する。**Transient I/O / Incompatible / 全復旧失敗時は `MAIN_UNREADABLE_THIS_SESSION` + `settings_db::SAVE_SUPPRESSED` で `Settings::save()` 完全 no-op 化**し、初回設定等を抑止して設定復元または終了の保護モーダルを表示する (= 残骸保護)。旧版の継続利用は他の永続DBまで読み取り専用にできないため許可しない。旧 `settings.json` は初回起動時に migration して `*.migrated-<ts>` にリネーム済み | `settings.rs` + `settings_db.rs` |
| `collection.db` / `collection.db.bak1..bak10` | 名前付きコレクションの定義・登録元パス・手動順・シャッフル設定。既存 DB は起動時に整合を確認し、そのsessionの最初の実変更前に一度世代バックアップを試行する。未編集の空DBは最初の成功変更後から対象とする。v1/未版管理DBのschema移行前はバックアップ必須で、失敗時は移行を止める。通常のバックアップ失敗は記録して変更を続ける。設定リセット・メタ情報の移行には含めない | `collection_store/{runtime,db}.rs` |
| `Pictures\mimageviewer\books\...` (既定、設定可) | 製本した本の実体。DB ではなく通常フォルダ + `0001_元名.ext` 画像ファイルのみ。`Settings.book_root` で変更でき、Ctrl+S/Ctrl+G の自動索引対象外 | `books.rs` + `ui_main.rs` + `ui_fullscreen.rs` |
| `<本棚ルート>/mimageviewer.book-order.json` | 本棚ごとのName/Manualと直下フォルダ名順。UTF-8 JSON version1、16MiB上限。欠落は名前順として読み替え、読むだけでは書かない。不正/未知版は名前順＋順序書込停止で原本を維持。設定DB・既存本の形式は変更しない | `book_order.rs`（製本workerと即時順保存worker） |
| `Settings.keymap` / `keymap.ini.default` | キーボード割り当て設定。GUI 編集の正本は `settings.db` 内の `Settings.keymap`。旧 `keymap.ini` が残っている環境では初回起動時に読み込み、同じ内容を `Settings.keymap` へ移してから `keymap.ini.imported*.bak` へリネームする。以後 `keymap.ini` は通常読み込み対象外。`keymap.ini.default` は現在バージョンの Action 名と既定キーを確認する参照ファイルとして更新される。競合は拒否せず warning として扱う | `keymap.rs` + `settings.rs` |
| 利用者指定の `preferences.mivprefs.json` (推奨名) | 現在の確定済み環境設定の移行可能な項目だけを持つ UTF-8 JSON、format_version=1。data-dir 外にも保存可。正本 DB・全設定バックアップではなく、利用データ・パス・接続・操作カスタマイズは含めない。設定の復元画面から取り込み、検証成功後に draft へ反映し既存 OK で保存 | `settings_transfer.rs` + `ui_dialogs/settings_restore.rs` + `ui_dialogs/preferences.rs` |
| `catalog.db` | フォルダ単位のサムネイル WebP キャッシュ (BLOB) + PDF メタデータ + ZIP / 画像のみフォルダのページ数 cache + 動画・音声の `video_meta`。ページ数・メディア情報の取得は既存詳細遅延 worker が `GlobalIoSemaphore` 配下で行い、cache 障害時は表示自体を失敗させず元ファイルから再取得する。§1.883 のページ数バッジも同経路・同じメモリ値を共有し、ZipDir だけは ZipTree が所有する事前集計値を直接読む | `catalog.rs` + `app/metadata_ops.rs` |
| `video_tile_thumbs.db` | 動画タイル / resume サムネイルの WebP と、粗い全尺波形の量子化 chunk。新しい波形 chunk は stream index を含む追加テーブルへ保存し、既定トラックだけ旧テーブルを互換読みする。path、stream index、動画 mtime / size、bin 幅・総 bin 数、format version の完全一致時だけ再利用し、窓解析と raster は保存しない。サムネイルキャッシュ管理のファイル単位・フォルダ単位・全件削除を共有する | `video/tile_thumb_cache.rs` + `video/seek_strip_wave.rs` |
| `content_identity.db` | 物理ファイルの size / 先頭 64 KiB hash / 全体 hash と、復元元か検出 cache だけかを表す `has_restorable_content`、復元辞退組を保持する。schema は `PRAGMA user_version` の単一入口で作成 / upgrade し、unversioned A1 行へ列を足す migration の default は復元元を表す `1`。期待 schema を用意できない session は typed `Unusable` とし、空台帳として処理を続けない | `content_identity.rs` + `app/content_identity_detection.rs` |
| `auto_aspect_cache.db` | Auto サムネイル比率のフォルダ別前回確定値と、UUID table に置く Collection root 別前回確定値。後続の実統計は既存ゲート (streak/cooldown 等) に従って補正する。Collection の DB I/O は単一 actor に限定し、prepare worker が最大 100 ms 待つ optional Get、UI はメモリ値だけを扱う。サムネイルキャッシュ管理の全件・期限整理は両 table を対象にする | `auto_aspect_cache.rs` + `app.rs` |
| `rotation.db` | 非破壊回転角 (0/90/180/270) | `rotation_db.rs` |
| `audio_normalize.db` | 動画ファイル単位のノーマライズ測定値 (integrated LUFS / true peak / 算出ゲイン)。主キー `(path_lower, file_size, mtime_ms, target_lufs_milli)`。環境設定 → 動画・音声 → 動画から全件クリア可能 | `audio_normalize_db.rs` |
| `stem_cache.db` / `stem_cache/` | §1.1406 の再生成可能な圧縮音声キャッシュ。台帳は WAL / synchronous=NORMAL。7 要素の鍵の SHA-256 名で元ファイル・トラック・分け方ごとに 1 ファイル、形式版付き header・パート別 u16 パケット長表・Opus パケットを little-endian で保存。最後に使った時が古い順に容量整理し、削除は台帳の行とそのファイルだけ | `stem/store.rs` |
| `rating.db` | レーティング (★1〜5、0 は未登録)。ページ単位 (画像/ZIP 内画像/PDF ページ) とコンテナ (フォルダ/ZIP/PDF 本体) を同一テーブルに格納。キー形式の違い (`::` の有無) で区別 | `rating_db.rs` |
| `ai_caption.db`（未リリース） | schema 1。物理項目キーごとの説明文・画像内の文字・検索語・入力署名を保存。rollback journal、trigger による全体 revision と削除記録。STORES は Follow／ページコピーなし、ページ追加先は作成前に初期化。説明文だけでは内容同一性の台帳を作らず、既存台帳のある項目だけ復元に便乗する | `ai_caption_db.rs` |
| `addons/vlm/` | 利用者の明示操作で取得するモデル。固定 GitHub Releases の一覧と分割・全体hashを検証し、`packs/<model_id>/`、`INSTALL_OK`、`active.json` で導入を管理する。モデル削除では `ai_caption.db` を消さない | `vlm_addon.rs` / `vlm_addon_download.rs` |
| `addons/depth/` | 3D 写真用モデル (fp16 DA3 Mono-Large、固定 504²) と LICENSE / NOTICE。VLM と同じ検証・配置契約で導入し、本体に重みを内包しない | `addon.rs` / `depth_addon.rs` |
| `vlm/workers/<hash>/mimageviewer-vlm.exe` | 通常版の内容別展開先。背景threadで配置する。portable はexe隣の同梱workerを使う。モデルの重みは本体へ内包しない。VLM / ASR 共通の展開では `vlm` の根から下のリンクを拒否し、データフォルダ自身とその祖先のリンクは許す (§1.1081) | `ai/vlm_worker_extract.rs` |
| `search_index.db` | Ctrl+S 用。お気に入り配下のフォルダ/ZIP/PDF/動画名索引 | `search_index_db.rs` |
| `fts_index/` | Ctrl+G 用 Tantivy index (複数 segment + meta.json)。bigram 候補絞り込み。旧 `tags` STORED は tags.db 移行専用 | `fts_index.rs` → `ingest_worker.rs` |
| `fts_meta.db` | ファイル単位の管理メタ (path / mtime / size / status=Ok\|Failed / index_generation)。検索原文は持たず Tantivy STORED に集約 | `fts_meta.rs` |
| `file_list.db` | 監視する場所にある画像・PDF・EPUB・動画・音声の一覧 (場所・種類・日時・大きさ) と、場所ごとの完走印。再作成できる | `file_list_db.rs` |
| `similar.db` / `similar.base` | 別バージョン検索用。`similar.db` が唯一の正本で、item ID・revision・PDQ-256・品質・寸法・保存場所とCompleteな本generation、変更履歴を保存する。`similar.base` は1行48byteの不変baseとheaderを持つ派生配列で、store ID・形式version・順序・SHAを検証する。`similar.compact` は旧形式で現行検索には使わない。追加・変更・削除は既存favorite watcherから差分照合を要求する | `similar_db.rs` + `similar_search_array.rs` + `similar_index.rs` |
| `adjustment.db` | ページ個別補正 (`page_params`)、お気に入り標準補正 (`favorite_params`)、お気に入り別表示状態 (`favorite_view_states`)。表示状態の行は独自状態を持つこと自体を表し、既存テーブルを変更せず追加テーブルとして共存する | `adjustment_db.rs` || `mask.db` | 消しゴムマスク (deflate 圧縮 1bit/pixel + ベクタオブジェクト JSON) | `mask_db.rs` |
| `conceal.db` | 隠蔽加工マスク (deflate 圧縮 1bit/pixel + ベクタオブジェクト JSON) とマスクスロット | `conceal_db.rs` |
| `local_adjust.db` | 補正レイヤーのページ単位 JSON。中央 DB が authoritative で、`mimageviewer.dat` の `local_adjust_layers` はフォルダ移動時の復元用バックアップ | `local_adjust_db.rs` + `sidecar.rs` |
| `export_crop.db` | 最後段 crop のページ単位矩形と、その座標を作成した基準ラスタ寸法 (`source_width` / `source_height`)。中央 DB が authoritative で、`mimageviewer.dat` の `export_crop` は同じ自己記述設定を持つフォルダ移動時の復元用バックアップ | `export_crop.rs` + `sidecar.rs` |
| `view_trim.db` | 表示専用トリム。`view_trim_books` に本ごとの基本適用モード / 本全体設定、`view_trim_pages` にページ個別設定を JSON で保存する。手動設定では enabled なページ行そのものが永続する「このページ」選択を表し、ページ表示時に本全体より優先される。出力用 crop とは独立し、コピー / 保存 / Ctrl+E には焼き込まない | `view_trim_db.rs` + `ui_view_trim.rs` |
| `combine.db` | 結合出力の正規化パスをキーに、設定・元画像の絶対パス・順序・ラベルを JSON で保持する。画像には埋め込まず、出力キーの改名・移動・削除は STORES で追従する。元画像のパスは引き継がない | `image_combine/store.rs` + `image_combine/worker.rs` |
| `comic.db` | Ctrl+T テキスト注釈のページ単位 JSON。吹き出し・テキスト・ウィンドウ・スタンプ配置の正本で、ユーザー画像スタンプは配置先の注釈に `Embedded` として埋め込む | `comic_db.rs` + `ui_text.rs` + `sidecar.rs` |
| `comic_user_stamps.db` | Ctrl+T スタンプピッカーのユーザー画像履歴。配置時の長辺 1024px 上限 PNG を再利用用 MRU として保持する。履歴から選んでも配置先には `Embedded` をコピーするため、履歴削除は既存注釈に影響しない | `comic_user_stamps.rs` + `ui_text.rs` |
| `spread.db` | フォルダ別表示モード (ページ構成、連結方式、綴じ方向、末尾表紙補助、見開き端の単ページ配置) | `spread_db.rs` |
| `spread_shift.db`（§1.364 D1–D3、未リリース） | 論理本scopeごとの相対PageRef。KeepDriveのroot＋実効ZIP prefix、一冊一行。schema v1。新規storeのためmigrationなし、不正schema/JSONは原本を保って書込停止。既存spread設定・resumeとは独立 | `book_scope.rs`、`spread_shift/{model,service,store}.rs`、`app/spread_shift_owner.rs` |
| `book_composition.db`（§1.242 G2、未リリース） | `book_compositions(book_key PRIMARY KEY, revision, schema_version, composition_json)`、schema 2。一行のJSONに検証domainと方向・表紙・順序・hidden・overrideを持つ。未公開旧units移行なし。KeepDrive共有BookScopeKey、local revision、単一writer・immutable snapshot・worker-only maintenance。新storeのmigrationなし。未知/破損は原本保持・書込停止。STORESのrename/purge/copy/probe/cleanup、内容ID Edit観測、明示metadata v11専用family、確認済み完全resetへ登録。Folder sidecarはG4F | `book_composition/{store,service}.rs` |
| `book_resume.db` | コンテナpathとraw items indexで位置を復元。記録時のHUD読み順ordinal/totalをnullable列に保存し、通常Folder/ZIP/PDF一覧の下端メーターに常に左から右へ表示。旧2列DBへのALTERと一覧全行読込は既存writerで実行。App共通メモリmapを記録受付時にも更新し、描画はmap参照のみ。動画/音声の同じ帯は既存video_resume_positionsと取得済みvideo_metaを読み、別の位置map/DB列は作らない。Remoteも構成投影・種類除外後の本の読み順でordinal/totalを記録 (PCの一時検索・フィルタ・詳細ソートは対象外、IPC不変) | `book_resume_db.rs`, `app/book_resume_meter.rs`, [設計・割り切り](book-resume-meter-plan.md) |
| `reading_history.db` | ユーザー操作で開いた画像フォルダ / ZIP / PDF / 変換アーカイブと動画・音声ファイルの MRU。既存 kind 文字列を維持し、`video` / `audio` と専用の `media_position_ms` / `media_duration_ms` を追加する。未知 kind は行ごと読み飛ばす。保持件数は 1..=1000 | `reading_history_db.rs` + `App::record_reading_history` |
| `folder_order.db` | フォルダ手動順の項目位置とフォルダ単位の active / revision。KeepDrive、schema 1。専用 actor が読取・保存・有効切替・リセット・改名を直列化する。PC の各一覧 producer と Remote / Agent IPC は worker から同じ handle で読む。STORES は削除 purge のみで、汎用改名・管理本保守・複写・孤児整理から除外 | `folder_order.rs`、[設計](folder-manual-order-plan.md) |
| `ref_board.db` (§1.975 P1a、テスト済み・App 未接続) | 付箋ボード・item の配置 / view / z・表示と操作の状態・lossless WebP の複製。schema 1、未リリースのため移行なし。単一 FIFO store worker が唯一の読み書き手で、ボード別の画像容量検査と全ボード基準の参照掃除を transaction 内で行う。未知版は原本保持、書き込み失敗後は変更停止・読み取り継続。App / UI / Settings にはまだ接続しない | `ref_board/{model,image_codec,store,store_worker}.rs`、[設計](reference-board-975-plan.md#14-永続データ) |
| `folder_thumb_pins.db` | 親コンテナ (Folder/ZipFile/PdfFile/ConvertibleArchive) の代表サムネ手動ピン。container_key 主キー (= normalize_keep_drive 済みパス) で 1 行 1 コンテナ、source は kind + container 相対 rel + (zipentry の) entry / (pdfpage の) page。`apply_folder_thumb_pin` と変換アーカイブの `archivethumb:*#pin:*` が cache key suffix `#pin:{source_id}` で identity を表現し、cascade 時は途中コンテナを含む経路 hash を source_id に加える | `folder_thumb_pins.rs` |
| `edit_preview_cache.db` | 非破壊編集結果を一覧へ戻す派生 preview の対応表 / LRU。page source の mtime + size と親代表用 container size、crop 後の一覧寸法を保持する。§1.165 B1 は released v6 を維持し nullable `source_coverage_json`／`layout_dims_json` / `metadata_content_hash` を加法追加する。旧行/WebP を残し、新生成は実 pixel bounds と正規座標/raster 寸法、独立したPDF page-box寸法を同じ upsert で保存する。WebP 本体は `edit_preview_cache/` 配下で、各 row が item-key hash directory の下地 + 注釈 layer を単独所有する | `edit_preview_cache.rs` + `source_coverage.rs` |
| `video_pins.db` | ユーザーがフルスクリーン HUD で指定した動画フレームの抽出 WebP。`(path, pin_pts_secs, thumb_webp, thumb_pts_secs)`。folder thumb pin の source が動画のときは `seed_folder_video_pin_thumbs` が起動時にこの WebP を catalog にミラー seed する。左ジャンプパネルのピン行もこの WebP を再利用する | `video_pins.rs` |
| `video_bookmarks.db` | 動画ブックマーク (pts / title / jump panel 用 WebP)。初回表示時に FFmpeg worker で取得したサムネを `thumb_webp` に保存し、次回以降は DB から復元する | `video_bookmarks.rs` |
| `video_chapter_thumbs.db` | 埋め込みチャプターの jump panel 用 WebP キャッシュ。path + file size + mtime + chapter start をキーにし、動画更新後は古いサムネを参照しない | `video_chapter_thumbs.rs` |
| `pdf_passwords` | PDF パスワード (DPAPI 暗号化) | `pdf_passwords.rs` |
| `pdfium.dll` | 初回起動時に exe から展開 | `lib.rs` (`run`) |
| `models/*.onnx` | 同梱の高速汎用・Real-CUGAN・MI-GAN・YuNet のみ初回に展開。旧高画質用 4 本は消さずその場で使用 | `ai/model_manager.rs` |
| `models/user-upscale/` | 持ち込みONNXのコピー・登録情報・検査中のstaging。論理削除後の物理削除は次回起動のworker。設定の持ち運び対象外 (§1.1073 段3、検証待ち) | `ai/user_upscale_registry.rs` / `ai/user_upscale_registry/` |
| `addons/hq-models/` | 高画質の固定バイト列の組。取得した pack を優先し、旧モデルは `local-verified.json` の期待値ID・絶対パス・サイズ・更新時刻・結果で認定する | `hq_model_addon.rs` |
| `logs/v2/mimageviewer.log` | **常時記録** (旧 `--log` ゲートは撤廃、`--log` 引数は no-op)。起動ごとに truncate し、前回分を `mimageviewer.log.prev` に退避。実行中は 16 MiB 超で `mimageviewer.log.bak` にローテーション。非blocking facade、単一writerが各batchを直ちにflush | `logger.rs` / `log_writer.rs` |
| `logs/v2/panic.log` | Rust panic フックが backtrace 付きで append。セッションを跨いで蓄積するため 4 MiB 超で `panic.log.bak` に 1 世代退避 | `lib.rs` (`append_panic_log_entry`) |
| `logs/native-exception.log` | Windows native first-chance 例外。起動時のみ1 MiB超で `.bak` へ1世代退避、256行/sessionで停止。sink初期化・VEH登録失敗はlogger初期化後に通常ログ＋既存診断ログ失敗トースト。記録とWER dumpは保証しない | `native_exception_log.rs` |
| `logs/v2/settings.log` | 設定復旧経路の永続診断ログ。**logger の初期化状態に依存しない独立 sink** なので起動ごく初期の復旧フェーズでも残る。SQLite open 時の primary code + extended code、bak 復旧の経路、quarantine、preupgrade snapshot、save 抑止のイベントが残る。再現が難しい設定リセット系報告の事後解析用 | `settings.rs` (`settings_diag_log`) + `settings_db.rs` (`log_diag`) |
| `logs/v2/perf_events.jsonl` | 構造化イベントログ (JSON Lines)。`--perf-log` 引数または環境設定「開発者」タブの「性能ログを記録する」が ON のときだけ生成。起動時と 1 GiB を超える行の書き込み前に rotate (現在 + `perf_events.1.jsonl` / `.2.jsonl` の 3 世代、合計最大約 3 GiB)。起動時に旧 `.3` / `.4` を削除。新世代の先頭は `perf/rotated` 行。単一writer、250ms周期flushと完了checkpoint (明示出力先は従来の単一ファイル) | `perf.rs` / `log_writer.rs` |
| デスクトップ `mImageViewer_diag_<日時>.zip` | 環境設定「開発者」→「ログを zip にする」で生成する診断 zip。workerの完了barrierで両ログの固定prefixを取得し、補助ログ + `system_info.txt` + `delivery_manifest.json` をまとめる。過去dropは証拠不完全と知らせ保存 | `diagnostics.rs` / `log_writer.rs` |

**パスキーの正規化**: Windows は大文字小文字非区別なので、すべての DB は **小文字化 + バックスラッシュ→スラッシュ** に正規化してから格納する。新しい DB を追加するときも同じ規約に従う (`rotation_db.rs` / `adjustment_db.rs` を参照)。

§1.364 D1の`BookScopeKey`/coverage codecは`book_scope.rs`が共通owner。
Gの意味分類`BookScope`はG3でconstructorへadaptする。shift保存はAppの単一workerだけが書き、
共通storeの移動・purge・cleanup・metadata転送は同workerのFIFOをfenceして接続を閉じるmaintenance leaseを使う。
EPUB保護が必要な処理は対象範囲を先に確保してからshift leaseを取得し、内側のcopy/purgeには
取得済みownerを渡す。同階層PDF保存の長い変換中は既存の本保護だけを維持する。
copy/probeの`LogicalBookFamily`は指定descriptorだけにroot exact＋境界付きslash範囲を有効にする。
相対payloadは本rootの改名で不変、製本の旧→最終ページmappingはworkerで更新し、scope外移動はMissing保持。
本管理のrename/delete成功は捕捉済みfolderを専用workerのroot移行/hard purgeへ登録する。
PageRefは保存表記を維持し、照合時だけ共通のcase/slash正規化を使う。
settings単体reset、履歴/resume/cache削除、自動sidecarにはshiftを混ぜない。
明示metadata v10のlogical `spread_shift_family`は物理cache由来の`container_state`とは別に搬送する。
D1はstore/完了契約と登録まで。D2の接続差分では`app/spread_shift_owner.rs`の
`ViewerSpreadShift`がscope、`ViewerShift::None | Ordinary | Book`、操作receipt、
fenced resume、identity/nav投影を一つのviewer ownerへ集約する。通常一覧のずらしはOrdinaryで
sessionだけ、本はPageRefと`SpreadShiftState`で扱う。旧raw anchor fieldは独立の正本にせず、
`spread_shift_anchor_idx()`が現在解決済みの投影だけを既存display-unit resolverへ渡す。
items削除・snapshotのslot変換はlive解決位置をremapし、identity/nav列が変わればPageRefを再解決する。
snapshot化ではdurable scopeを切り離し、その時点のnumeric pairingをOrdinaryのsession調整として保持する。
成功済みページ改名のmappingはpure helperで同じ本のlive PageRefへ反映する。
root改名のdurable移行はD1のworkerが所有し、mounted/at-restのlive ownerのscopeは旧rootを保持する。
新rootは改めて開いたcontextが使い、旧contextのSet/Clearを新rowへ読み替えない。

`ViewerContextBundle`がこのownerを交換・保持する。F12のcloneはその時のlive調整を複製し、
保存replyはcontext/items/operation sequenceとscopeが一致する操作ownerへだけ配送する。
at-rest ownerにも同じreceipt判定を使い、保存完了はページ移動や兄弟unitの失効を起こさない。
ON/OFFは全体設定の世代を進め、全ownerの現表示をsession扱いにし、ON化元のBookに
live調整がある場合だけ保存する。base spread setterの同期契約は維持し、成功後のQ3 resetだけを
shift Clearへ接続する。HUDと環境設定転送には全体boolを、metadata転送には本別PageRefを渡す。
この明示設定変更で`session_only`はretainedのpending receiverを取り消し、受入済みsessionを保つ。
表示済みの無関係な兄弟窓へ旧保存値を復元しない。fresh-openのCommon依存は世代不一致だけで
破棄せず、`refresh_pending_book_shift_memory_policy`が捕捉済みtarget/context/items/open/scopeと
元のresume cutoffを維持して、新settings世代・現在のshift受付cutoffで読取依存を再受付する。
再受付するのはshift依存だけで、元のresume receiverと取得済み結果は保持する。
maintenance epochの進行でも失効するのはshift recipeだけで、元のresume依存は保持する。
Commonはその固定読取点を満たして調整なしで初回採用を完了し、同期の非fence SELECTへ戻さない。
読取完了のCaptured/Expiredを型で区別し、失効を保存row不在と解釈しない。retainedの
受入済みsessionとprojectionは失効時に保持する。maintenance資格は対象scopeのstampで照合し、
別本のroot改名・変更なしlease・通常writeはそのscopeのreadを失効させない（設計§11.8）。
明示importの書込み前取消・エラーも一括失効にせず、maintenance ownerの再読込した実変更scopeへ
集約する。無関係なfresh Commonの捕捉済みsaved shiftはそのまま採用できる（設計§11.9）。
resumeのroot資格・キーは既存producerの`at_root()`・`current_folder`を共用する。
これは設定変更に伴う通常遷移であり、retryやまれな失敗の復旧ではない。

新規openのRestoreは既存`sidecar_restore::Common`の`ViewerBookRestore`として受け、最終identity/navへ
shiftを解決してから同じcontinuationの位置復元・first-displayへ進む。
retained ONの`begin_retained_shift_readoption`は受入済みidentity indexを再利用し、
読取待ちはbundle内の`ViewerSpreadShift.retained: RetainedReadoption::Idle | Reading`が所有する。
global Commonとは別contextの読取を併存させ、既存のtarget-context semantic gate
(`sidecar_restore_blocks_projected_context`)と復元dialogを対象窓だけに使う。兄弟窓の入力は止めない。
`ContextAsyncOwner::RetainedSpreadShift`が既存async inventoryでpollとcancel-on-parkを扱う。
parkはreceiverをdropして受入済みsessionを保ち、次の再採用がfresh cutoffを捕捉する。
forkは`fork_accepted`でaccepted layoutだけを複製し、receiverと元contextのwrite受付を引き継がない。
保存待ち/失敗の調整は新contextではsession扱いにする。OFFはlive調整をそのまま保持する。
fresh-openの`FencedResume`はopen continuationの初回採用完了時に終了し、後のsession内参照を固定しない。
retainedとimportの復元では
`adopt_shift_layout_without_navigation`が現在の実ページを含むunitへ正規化するだけで、
共有resume/historyを書かない。metadata importは捕捉FIFO読取をContextRequest workerで待ち、
context/items世代の採用判定後にcurrent scope + ON + Automaticの一致で調整を採用する。
shiftの読取対象はmanifestのsection flagではなく、import commitで実際に変更したscope集合に限る。
root改名では参照元・items・prepared identity index・pending load・addressとshift scopeを旧rootに保つ。
main一覧の旧path再読込・F12の旧items保持はmaster `02079f95d`の挙動を維持し、live追従や自動reopenを
加えない。同一本の未完了openを待つquery・製本管理の待機wrapperも置かず、受付済みopenは旧scopeを保つ。
D1の単一FIFOが受理済みshift write/read/root操作を整列する。旧contextのSet/Clearが旧keyを
再作成・解除し得る点は利用者了承済みの割り切りで、新rowへ書き換えない。
snapshotのanchor remapはfullscreenの有無によらずitems交換で行う。最新決定は設計§11.6。
OFFではそのshift読取結果を使わない。

D3のRemoteはApp所有serviceのread handleを`SessionHandle`へ登録し、ContainerEngine workerがcloneして使う。
shift専用のDB reader/writerは追加せず、保存済みlogical scope/relative PageRefをfull本のidentityへ解決し、
共通Automatic builderのoptional shiftへ渡す。完全応答では同じrulesと列のPC unitに一致する。
応答budgetで切り詰めてもfull-scopeの基点解決は維持するが、bounded group生成は既存の契約を保つ。
切詰め境界のgroup差はshiftなしのmasterでも存在し、既存cap・ページアクセスを変えず、
省略ページの全寸法走査や境界group削除を追加しない。Webは既存PageGroupをそのまま描く。
PCのviewer-local live調整を借用しない。記憶OFF・forceSingle・orientationも保存行を書き換えない。
acquireは受理済みshift/resumeの完了とsnapshot公開を既存取得continuationで待つ。
SetSpreadのbase setterは同期のまま、Q3のshift Clearだけをsequence-ownedな同request continuationで待ち、
commit成功後にwrite success/generation/group cacheを公開する。UI threadでDB完了をblockしない。
Remoteのnudge/記憶設定UIは増やさない。wire/address/slot/roleの契約を変えないためIPC v69・Web asset tokenを維持する。
変換書庫のRemote baseは元書庫のlogical keyを保持し、PCのcache側baseへの移行を行わない。
この既存差と切詰め境界のmaster証明・D3検証記録は設計§11.10と`target/D-1364-d3-msg.txt`を参照する。
D3時点ではG3は未統合だった。2026-10-11のG3は共有C1–C12を既存admission/restore ownerへ接続し、
strict IPC v70のmode-only入口を追加した。構成editor固有のC7/C9はG4で接続する。
本記述は実装の所有境界を示し、自動検証・独立完了レビュー・利用者確認の完了を主張しない。

### フォルダ側サイドカー (`mimageviewer.dat`)

`adjustment.db` (ページ個別補正)、`mask.db` (消しゴムマスク)、`conceal.db` (隠蔽加工マスク)、`local_adjust.db` (補正レイヤー)、`export_crop.db` (最後段 crop)、`comic.db` (Ctrl+T 注釈) のバックアップとして、各ユーザーフォルダの直下に `mimageviewer.dat` を置く (Hidden + System 属性付きの JSON)。中央 DB が authoritative で、フォルダを丸ごと別ドライブへ移動した際に中央のパスキーが無効化されるケースの復旧経路。設定トグル (`sidecar_backup_enabled`、デフォルト ON) で ON/OFF できる。補正レイヤーは各エントリの `local_adjust_layers` 配列、最後段 crop は矩形と基準ラスタ寸法を含む `export_crop`、Ctrl+T 注釈は `comic` として保存し、中央 DB に既存エントリがある場合はインポート時に上書きしない。書き込むモジュール: `sidecar.rs`。詳細は [preset-and-adjustment.md](preset-and-adjustment.md) §9 と [virtual-folders.md](virtual-folders.md) §6 を参照。

この自動 sidecar は日常的な編集バックアップであり、明示的な持ち運び用 manifest ではない。
設定が OFF でも `mimageviewer.meta.miv` の export / import は独立して動作する。

### 明示メタ情報転送 (`mimageviewer.meta.miv`)

形式 v12 は保存済み AI 説明文の `ok` 行を物理項目へ追加する（仮想ページ・失敗行は対象外）。
元の署名を保持して upsert し、欄が有効な記載項目の空は削除、未記載項目は保持する。
`ai_caption.db` も rollback journal の ATTACH transaction に参加し、commit 後の実変更数と
`ImportChangedSections.ai_captions` を後段の表示／索引への通知境界にする。
v7〜v11 は説明文を保持し、本の構成の導入版は v11 に固定する。

v2.7.0では安定化のためメニュー入口を一時非表示にしたが、v2.8.0の継続開発では
`metadata_transfer::UI_ENABLED`を有効化して再公開する。

`ファイル > メタ情報をエクスポート / インポート` は、自動バックアップの
`mimageviewer.dat` と独立した versioned bundle directory を実フォルダ直下へ作る。v7 は評価、
タグ（名前・適用時刻と空タグを含む決定状態）、サムネイル付き動画・音声ブックマーク /
本ブックマーク、見開き・表示トリム・回転、ページ補正 / マスク /
部分補正 / crop / 注釈、フォルダ代表サムネ・動画ピンを対象にする。crop は通常DB /
sidecarと同じ矩形と基準ラスタ寸法の組を保持する。ZIP / PDF のページ stateと ZIP 内の本 state は
物理コンテナ配下の相対キーで持つ。RAR / 7z / LZHと、入れ子非ZIPを含んで変換されたZIPは、
ページ側とコンテナ側で独立したoriginをmanifestの`virtual_key_base` / `container_key_base`へ保存する。
ページ情報はexport元のarchive cache DBで有効なsource/cache対応も確認し、cache ZIP側のページkeyを
相対化してimport先data directoryから決まるcache ZIP keyへ復元する。見開き・連結方式・綴じ方向と
本単位表示トリムは実行時の`nav.tree.zip_path`と同じく変換後cache ZIP基点なので、実際に検出した
source/cache originを移送先の決定的cache keyへ対応付ける。一方、代表サムネピンは
`zip_pin_root_path`由来の元アーカイブsource keyを維持する。この非対称は実行時DB key体系に合わせたものとする。
未リリースの開発ビルドだけが作成したv1〜v6 bundleは移行せず、v7〜v12を受け入れる。
前回の未コミット検証で作成されたv6も、必須fieldを黙って補わずversion gateで明示的に拒否する。
archive cache DB自体がない場合と対象行がない場合だけを未変換扱いにし、open / query失敗は
ページメタ情報を黙って欠落させないようexport全体のエラーにする。
cache ZIPと`converted_archives`行を管理画面削除・容量pruneで失っても、cache pathはsource pathと
data directoryから決定的に再生成できるため、source/cache両prefixを全ページメタ情報familyの
scope、および`spreads` / `view_trim_books`のコンテナscopeへ入れる。cache側だけに行が残る場合は
`ConvertedCache`として移送し、source/cache双方に行がある場合はページ・コンテナそれぞれのorigin内で
DB間の走査順による暗黙mergeをせず、対象アーカイブ付きの競合エラーにする。
この競合は同じアーカイブを直接閲覧と変換cache経由の両方で編集した可能性を利用者へ示し、
どちらかを推測して統合せずexport全体を中止する。
一方、直接閲覧RAR / CBRは`ConvertibleArchive`として列挙されてもsource RAR keyを参照するため、
いずれか一方でページ行を実際に検出した場合は、そのoriginを有効cache行や拡張子からの推測より
優先してmanifestの`virtual_key_base`へ保存する。

bundle は `mimageviewer.meta.miv/manifest.json` を現在generationの小さいpointerとし、
`generations/<id>/shards/<folder-hash>.jsonl` にrootと各サブフォルダの直下項目を1recordずつ
保存する。bundleは別環境へコピーするための成果物なので、WindowsのHidden + System属性を付けず、
旧ビルドが作成したbundleも再exportの公開時にこの2属性だけをbest-effortでクリアする。隠したままでは
ExplorerのCtrl+Aコピーや`xcopy`（`/H`なし）等でbundleだけが漏れ得るためである。mIV自身の通常一覧、
サブフォルダ展開、スマートフォルダ、フォルダペイン、検索・名前索引からの除外は
`mimageviewer.meta.miv`と一時directoryの名前に基づき、Windows属性や隠しファイル表示設定に依存しない。
日常バックアップの自動sidecar `mimageviewer.dat`は従来どおりHidden + System属性を維持する。
再帰exportはフォルダ境界をまたぐ4096物理項目ごとにDB scopeを作り、深さ優先で
逐次serializeするため、全項目や単一フォルダの全子要素を1つの`Vec`やJSONへ集めず、
総項目数と総bundleサイズに固定上限を設けない。防御上限は
manifest 1 MiB、shard header 256 KiB、単一物理項目record 256 MiBに限定する。
完成前generationはpointerから参照されず、全shardのflush / sync後に`manifest.json`だけを
原子的に置換する。キャンセル・書込失敗では既存pointerを維持し、公開済み内容を壊さない。
crashで残った未公開generationは、次回exportの開始時と公開成功後に現pointerのgenerationを
保護しながらbest-effortで回収する。

preview / importは各shardをbounded line readerで逐次読み、folder hash、direct-child配置、
shard / entry総数、record単位validationを検証する。importはDBを触る前に現generationの全shardを
streaming preflightし、重複pathはRAM上の全件`HashSet`ではなく一時SQLite indexで検出する。
各file recordにはsize / mtimeを保存するが、移送性能を優先してファイル内容digestは作らない。
importは相対path・entry kind・media kind・sizeが一致すれば同一項目として扱い、mtimeだけが変わる
コピーと、同一sizeで内容が変わったファイルのどちらにも適用する。media kindも明示し、
画像への時刻bookmark、音声へのvideo pin、
動画へのpage edit、通常fileへのvirtual pageなどの組み合わせをpreflightで拒否する。
移送先環境で拡張子から再導出したmedia kindとの差は項目単位で判定し、Susieプラグイン構成だけで
変動する`Image`と`OtherFile`間はそのまま適用する。それ以外の差はbundle全体を中断せず、該当項目だけを
`KindMismatch`としてスキップし、previewと完了結果へ件数を表示する。
Susieが静的テーブル上の動画 / 音声 / ZIP / PDF / 変換アーカイブ拡張子を画像として主張した場合は
`Image`とその静的種別の差になるため免除せず、件数表示付きの項目スキップへ倒す。実在する主要Susie
拡張子は静的テーブルと衝突せず、環境差だけで変動する通常形が`Image`と`OtherFile`間だからである。
2回目の走査では対象pathを再検証し、256物理項目 / 実record 64 MiB / 500 msのいずれかで
外側transactionをcommitする。各物理項目はSAVEPOINTで隔離し、1件の失敗が同じbatchの
他項目を巻き戻さない。走査途中のI/O・parse・validationエラーと明示キャンセルでは現在batchも
commitして部分完了結果を返す。プロセス異常終了時は現在batchだけがrollbackされ、完了済みbatchは
保持される。
manifestに記載された物理項目だけを上書きし、未記載項目を保持する。適用時は既存
`mimageviewer.dat` の mtime を編集 / タグ sidecar sync table に記録し、明示 import 後の
フォルダ再ロードで古い自動バックアップが欠落行を復活させないようにする。
ZIP / `ConvertibleArchive`のrating / tag / page-state familyは、manifestで選択されたoriginに
かかわらずsource pathと決定的cache pathの両prefixを同一DELETE文で消去してから、選択originへ
復元する。これにより直読みRARへ戻した後も旧cache値を表示・再exportしない。
`spreads` / `view_trim_books`も同様にsource/cache両コンテナprefixを消去してから
`container_key_base`で選択したoriginへrootとnested bookを復元する。`folder_thumb_pins`はこの削除対象へ
混ぜず、従来どおりsource keyだけを上書きする。
同一フォルダのsync upsertはsectionごとに1回へ集約し、file種別上存在し得ないDB familyは
削除・挿入処理自体を省く。family削除はpath indexを利用できるexact + range条件で行う。
dirty な自動 sidecar のserialize / temp書き込み / renameはimport workerの前処理で行い、
失敗時はDB更新を開始しない。項目の全15ストアはbundled SQLiteのATTACH上限を20へ拡張して
単一transactionへ参加させる。通常WALの`tags.db`はAppのidle connectionをworkerへ移して閉じる
だけでなく、App-globalなtag write workerの既存jobをdrainして保持接続の解放ACKを待ってから、
import中だけDELETE journalへ切り替える。解放要求中に到着したタグjobは捨てずにworker内へ保留し、
importの成功 / キャンセル / 失敗 / 開始失敗後に要求を下ろして、次jobの直前にWAL接続を遅延再open
して処理する。接続解放ACKには上限を設け、到達しなければimportを開始しない。他の参加DBを含め
WAL / MEMORY / OFFを検出した場合は
適用前に拒否し、SQLite super-journalによるbatch内の全参加DB atomicityを維持する。
manifest 由来の画像本の相対ページは provenance と canonical container を一覧から
metadata / thumbnail / fullscreen worker まで保持し、実 I/O では開いた同一ハンドルの
final path を再検証してから、そのハンドル由来の metadata / bytes だけを利用する。
archive member / nested container の identity は大小文字を区別せず、`\`を`/`へ統一してから
重複検査・DB書込へ共用する。import中は値単位の表示差分を送らず、既存UI cacheを安定snapshotとして
保持する。成功・キャンセル・部分成功の終端で変更sectionを1回だけ確定し、影響するmain /
detached / parked contextの現在項目キーを3 ms / 2048項目のフレーム予算でcompact snapshot化する。
専用refresh workerがrating / tag / page state / container state / pinをSQLiteからbatch取得し、
UIは要求構築時に焼き込んだViewerContextIdのresidenceがMounted / AtRestで、かつitems generationが
一致する完成cacheだけをswapする。Retiredへの遅延結果は正常な破棄、Unknownはidentity不変条件違反として
診断して破棄する。不一致時は
モーダルを維持して再snapshot・再取得する。bookmark / media cacheは影響contextごとに1回だけ
無効化し、全体page badge集合もworker生成snapshotへ置換する。folder pinのlookup identityは
通常ロードと共通化し、current folder / 現在のZIP本 / ZipDirのliteral-effective aliasを含める。
cache swap後のvisible/facet/details/selection再計算と代表サムネ再materializeは各contextをmount
している間に行う。pin refreshは通常ナビゲーションの`load_folder`を通さず、影響thumbnailだけを
evictし、不要になった`#pin:` catalog行の削除とvideo pin WebPのseedを同じcontextで行う。古いpin
snapshotを持つin-flight結果はcontext所有のthumbnail worker channel / queueを交換して到達不能にし、
items generation・fullscreen・media sessionを変更しない。video pinは現DBにWebPがない項目も再生成
対象へ含め、削除を通常フレーム抽出へ戻す。終端refreshはimport本体と別のcancel tokenを持ち、
App終了時はDB chunk間で中断する。
page state import時は永続edit preview cacheの破棄完了を非同期ACKで待ち、main / active detached /
paused detachedのmaterialized previewを失効させる。各contextではimport前後のどちらかに編集が
あるthumbnailも再要求するため、編集削除後の旧WebPを残さない。
再帰exportでjunction / symlink directoryを追わない場合は、除外数と先頭pathを完了画面へ表示する。
項目SAVEPOINT失敗は「一部未反映」として先頭path・理由を表示し、全件は常時
`mimageviewer.log`へ記録する。import本体はmanifest / preflight / DB open / target verify /
SQL apply / commit（合計・最大）の時間、終端refreshはcontext / item数と時間を同ログへ記録する。
PDFの仮想項目はruntime keyと同じ`page_<u32>`だけを許可し、評価のkind / page numberもkeyと
一致させる。export元DBのJSON化されたマスク・隠蔽図形などを厳密にparseし、破損値は空の状態へ
変換せずストア名と項目keyを伴うエラーにする。
性能ログを有効にした場合は同じ境界を`logs/v2/perf_events.jsonl`の`metadata_import`イベントにも残す。
進捗path欄は3行分を固定確保し、折り返しによってキャンセルbuttonの位置を動かさない。
実装と境界条件は `metadata_transfer.rs`、モーダルと writer drain は
`ui_dialogs/metadata_transfer.rs` が所有する。

---

## 5. Phase 区分 (現状)

| Phase | 内容 | 状況 |
| --- | --- | --- |
| 1 | コアビューワー (グリッド・フルスクリーン・設定永続化) | ✅ |
| 1.5 | サムネイルカタログ (SQLite + WebP) | ✅ |
| 2 | AI アップスケール / デノイズ / Inpaint (ONNX + DirectML) | ✅ (Real-ESRGAN/Real-CUGAN/NMKD-Siax, RealPLKSR, MI-GAN は消しゴムから利用) |
| 3 | お気に入り・ツールバー・ZIP・WIC・動画・アニメーション | ✅ |
| 3.5 | 画像補正プリセット (フォルダ別 4 種 + グローバル + 保存スロット 10) | ✅ |
| 3.6 | 消しゴム (Lasso/ブラシ → MI-GAN) | ✅ |

---

## 場所欄の階層ボタン（§1.999）

main の一覧画面の場所欄は `ui_main.rs` が既存の文字入力と階層ボタンを切り替え、
`ui_main/address_breadcrumb.rs` がパス分割・幅配分・候補メニューと短命列挙の寿命を所有する。
編集中の復帰条件は開始時の場所と一覧世代の一致とし、移動は既存の場所欄 Enter と同じ
MainWorker 経路へ渡す。新しい設定・DB・viewer context の共有状態は追加しない。
詳細は [設計書](breadcrumb-999-plan.md) を参照。

## 6. 関連ドキュメント

| ドキュメント | 読むべきタイミング |
| --- | --- |
| [display-pipeline.md](display-pipeline.md) | サムネイル表示やフルスクリーン描画を触るとき。**補正・AI・回転がどこで適用されるかの決定版** |
| [async-architecture.md](async-architecture.md) | 並列処理・キャンセル・キャッシュ競合を触るとき。ワーカー構成の一覧 |
| [virtual-folders.md](virtual-folders.md) | ZIP/PDF 関連を触るとき。**通常画像パスと分岐する箇所のチェックリスト** |
| [preset-and-adjustment.md](preset-and-adjustment.md) | 補正・プリセット・AI キャッシュを触るとき。無効化ルールの早見表 |
| [local-adjustment-layer-v1.1.0-plan.md](local-adjustment-layer-v1.1.0-plan.md) | 補正レイヤー / ローカル調整 / レイヤー合成を触るとき。本体統合タスクリストと cache 方針 |
| [local-adjust-filter-candidates.md](local-adjust-filter-candidates.md) | 補正レイヤー効果候補、効果ピッカー、効果追加方針を触るとき |
| [search-architecture.md](search-architecture.md) | 検索 / インデクサ / タグ関連を触るとき。**Ctrl+S/F/G の経路とインデクサパイプラインの全体像** |
| [music-integration-plan.md](music-integration-plan.md) | 音楽ビュー / 音声再生 / 動画→音声モードを触るとき (Inc 履歴含む正本) |
| [video-architecture.md](video-architecture.md) | 動画 HUD・native presenter・動画→音声モードを触るとき |
| [detached-rework-plan.md](detached-rework-plan.md) | detached viewer / F12 / 複数ウィンドウを触るとき。**§2 憲法 (BA-1〜7) 必読、凍結ルールあり** |
| [spec.md](spec.md) | 機能仕様・設定項目の正式な定義 |
| [catalog-design.md](catalog-design.md) | サムネイルキャッシュ DB の詳細設計 |
| [archive/performance-refactoring/thumbnail-memory-redesign.md](archive/performance-refactoring/thumbnail-memory-redesign.md) | サムネイルメモリ管理の背景経緯 |

A-B リピート (§1.1143、§1.1169 の始点・終点・解除の個別操作を含む) の状態遷移と実効ループの優先順位は `video/ab_repeat.rs`、
App の操作・連続再生との排他・共通境界 tick は `app/ab_repeat.rs` に置く。
一時状態は `VideoPlayer` が所有し、保存・Remote IPC・viewer のウィンドウ制御には追加しない。

---

## 7. 修正時のチェックリスト

1. **触る機能の doc を必ず先に読む** (上の表から該当ページを選ぶ)
2. **通常画像 / ZIPImage / PdfPage の 3 分岐を忘れない** — ZIP/PDF 対応漏れは頻出バグ
3. **サムネイル経路とフルスクリーン経路の両方で整合性を保つ** — 片方だけ修正すると表示が食い違う
4. **テクスチャキャッシュの無効化タイミング** — 補正・AI・回転を変更したら正しいキャッシュをクリアしているか確認 (`preset-and-adjustment.md`)
5. **ドキュメント同時更新** — [public-wording-policies.md](public-wording-policies.md) の「コード修正時のドキュメント同時更新」セクションに従う

§1.333の最後まで視聴した動画・音声は、Settingsの `video_watched_to_end` 集合とsettings.db同名の追加tableで記録する。既存再生位置表・再開動作は保持し、集合から本体一覧へ満タンを描く。詳細はbook-resume-meter-plan.md §11。


### 一時通知の時間ポリシー（§1.402）

`feedback.rs` が情報/警告/エラーの型と表示時間の倍率を所有する。
App の発行境界で寿命とnative fadeを確定して、既存 toast state と native transport へ渡す。
標準は従来の面別の時間・fadeを維持し、nativeのlinger/fadeの既存不一致は今回修正しない。
動画内部の発行元は種類を明示し、既存 NativeChromeSnapshot から選択値を読む。
設定は既存 settings.db KV の追加項目で、旧項目欠落時は標準へ移行する。
新しい worker・channel・detached context state は持たない。
[時間・例外・棚卸しの詳細](notification-duration-policy.md)。

## AVIF 内蔵デコード（§1.407）

`crates/libavif-sys` の C shim が libavif の構造体 ABI を閉じ込め、既存の静的
libavif / dav1d / libyuv をリンクする。safe Rust APIが予算検査・RGBA8確保・表示変換と
画素を確保しない寸法解析を所有し、core / Remote / EPUBで共用する。`avif_decoder` は本体のperf/ログ層。`image_decode` は形式選択と WIC 接続、使用デコーダと向き状態を共有する。
worker・queue・context owner・永続 schema は追加しない。

## 画像編集ソフトのファイル（§1.1460）

PSD / PSB / CLIP / KRA / ORA は AVIF と同じ `image_decode` の境界で読む。順は内蔵 → WIC → Susie →
埋め込みの小さい絵。4 段の順番・段の間の中止確認・読み取りの枠は `image_decode::chain` 1 か所が持ち、呼び出し元は段をつながない。
小さい絵を使った印は `Decoded.preview` から `FsCacheEntry::Static.preview` まで絵と一緒に運び、別の表や設定は持たない。
裏の処理が 3,200 万画素を超える絵を作る時と、64 MiB を超える入力をメモリーに写す時だけ、同時 2 枚までに絞る。全画面の表示は待たせない。

## App の低頻度状態の保持

`App` のインライン領域は `app::tests::history_transition_storage_keeps_app_stack_footprint_bounded` で上限110,000バイトを保つ。大きな低頻度状態は、描画や入力の hot な状態と混ぜず、既存ownerのままヒープに置く。
`export_dialog` と `book_reorder` はダイアログを開くときだけ `Option<Box<...>>` を作り、描画中の take／再挿入では同じBoxを保持する。書き出しは検証を通った開始時にだけ中身をworker要求へ移す。
`settings_restore_state` はApp生成時に一度だけBoxを確保する。非表示中の完了poll・取消・終了処理は維持し、状態のリセットはBoxの中身へ代入する。毎フレームの再確保や初期化の先送りは行わない。
§1.967 で、大きな状態 47 個を既存 owner のまま Box に移した (App は 109,960 → 約 60,500 バイト)。常に値がある `settings` や UI・連携の状態は App 生成時に一度だけ `Box` を確保し、全体の差し替え・`mem::take` は中身へ行う。`Option` の状態は要求の受付やダイアログを開くときだけ `Option<Box<...>>` を作り、取り出して戻すときは同じ Box を戻す。`ViewerContextBundle` と swap する状態は `Option` のものだけを対象とし (mount の fresh empty は None なので確保しない)、常に値がある bundle の状態と、毎フレーム値を作り直す状態 (`pending_fs_page_turn_ready` など 5 個) はインラインのまま残す。`history_transition_storage_keeps_app_stack_footprint_bounded` は 47 個がポインタ 1 個分であることも検査する。

## ブラウザ連携の登録（§1.818 段階7）

`browser_integration` は App の process-global owner。viewer context に載せず、起動時の準備・登録・解除・保存先変更を一件ずつ worker へ渡す。
UI は利用不可／準備中／利用可能／処理中の snapshot と、解決済み保存先だけを描く。完了は root update の早期 return より前に回収し、設定画面の閉鎖と独立させる。
登録世代を完成して固定 manifest を原子的に置換し、Chrome／Edge の HKCU に同じ manifest を登録する。掃除は exe の削除が通った世代だけ。reparse point はたどらない。
新規2設定の永続化は worker の2キー transaction。登録成功後に root の live 値・開いている設定 draft を合わせ、その後保存する。全体保存の `SAVE_GENERATION` は進めず、初回バックアップの claim と書込は従来の全体保存と共通の write gate で直列化する。
場所▼は main 専用の capture 行 renderer へ clipboard → browser の順で追加し、Remote の共有列挙は変えない。

登録を変更する資格（通常版・既定 data dir・明示 `--data-dir` なし・確認済み launcher）も worker で検査する。
利用不可の profile は既存登録へ触れない。Settings の2項目が正本で、管理フォルダの
`config.json`（`v`・launcher 絶対パス・保存先基底）はその投影。保存画像と管理世代の寿命を分ける。

## ブラウザからの表示要求と中継 exe（§1.818 段階2〜6）

`app/external_open.rs` の `ViewerOpenRequest` が相関 ID と `Preferences` / `ExternalViewReceived` / `ExternalView` の意図を持ち、
`ExplicitOpenPath`・startup/navigation owner・既存 `ViewerOpenAdoption` を通して表示確定まで運ぶ。
外部要求の採用時は `ExternalViewReceived` から `ExternalView` へ移し、`main_return` を確定しつつ位置の指定の有無 (`placement` の None / Some) を保つ。
明示選択は sidecar/composition 復元中も同じ要求が所有し、履歴のスクロール等の復元は維持する。
`app/browser_presentation.rs` は生成値 `DetachedWindowSeed` を既存の linked/loading/materialized 経路へ渡す。
用途 `Normal` / `BrowserView` は `DetachedWindowRuntime` の生成時に固定し、placement の新しい保存先は作らない。
終了開始前に `DetachedCloseOwner` が lease・用途・理由を捕捉するため、runtime 削除後も保存と focus を同じ値から決める。
BrowserView のうち位置の指定があるブラウザ連携の窓は位置を保存しない。指定の無い `--view` は Normal と同じ保存先へ大きさ・位置・最大化の状態を保存する (§1.1168)。生成時の `DetachedPlacementOrigin` を seed → runtime → close owner へ運び、host の再生成・park・F11・媒体交換でも保持する。BrowserView は利用者終了ではメインへ focus しない。F12 は対象 lease の用途で共通入口が拒否する。

`crates/browser-view-ipc` は GUI・設定・デコードに依存しない CLI / framing / Windows transport の共有部品。
同 crate の `instance` module で Running と判定した場合、launcher と core の二重起動競合の両方で専用経路を使い、
`single_instance/browser_view.rs` が
既存 activation channel へ要求を渡す。pipe の応答は版照合と channel 配送までで、App の受理結果ではない。
通常の activation event は立てず、版不一致等で通常経路へ fallback しない。

`crates/browser-host` の `mimageviewer-browser-host.exe` は一回の native message を受ける別プロセス。
許可した拡張 origin・上限・URL・画像形式・保存先を検査し、共有 capture-file の名前と MOTW で保存して
launcher へ `--browser-view <left,top,right,bottom,maximized> -- <path>` を渡す。ネットワーク取得も GUI も持たない。
登録世代は通常 runtime の掃除から独立する。ブラウザ拡張は別ブランチで実装済み・このブランチには未統合、ストアは未公開であり、
中継 exe の成功は表示の成功を保証しない。[仕様](spec.md#812-ブラウザ連携1818) と
[実装・検証状況](browser-to-miv-impl-plan.md) を参照。

§1.1212 D3: 既存リング8種類の11 KeyActionは `execute_ring_command_key_action` から canonical な既存 ID へ揃え、`apply_ring_action` の既存本体を呼ぶ。終了・閉じる・★固定・最小化を複製しない。お気に入り選択の固定キーは同じ PadAction consumer に配送し、新しい永続状態は持たない。native の選択キーも App の割り当て解決前に同じ consumer へ渡し、決定の移動は mouse_ring_nav へ返す。egui backdrop では native 転送・固定 Esc より先に消費する。presenter の Esc の先取りは維持する。

一覧のシャッフルは `Settings.listing_shuffle_seed` をアプリ全体で保持し、利用者の選択入口だけが
`choose_sort_order` で更新する。`ListingOrderRequest::Shuffle` が種を捕捉し、正規化したパスの順位を
`ListingRowKey` に入れて比較する。ページ順・コレクション独自のシャッフルは独立している。

## フォルダ改名先の残存記録 (§1.1246、検証待ち)

[フォルダ版設計](rename-stale-folder-plan.md) に従い、rename_key_migrationの退避範囲をStaleDestinationRange::{File,Folder}で共有する。退避中かどうかと範囲は別に扱い、Fileの区切りは::、Folderは/と::。通常のDestinationWinsと、本の管理の専用移行は保持する。別固定driveとの共有で全体を見送る場合も、drive付きのbook_page_originsだけはOriginsOnlyで退避する。

変換書庫の組はworkerがedit_originとconverted_archivesの範囲検索から作る。通常の親改名にはkind=convertibleかつ退避印のあるedit_originだけを補う。UIの失効は主rootの範囲とcache rootの集合で行い、控えの所有者は正規化した親mapで引く。Undo履歴の退避名への移し替えは行わない。
