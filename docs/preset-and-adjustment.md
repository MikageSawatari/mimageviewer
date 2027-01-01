# 補正プリセット・AI キャッシュ設計

AI 推論で device の喪失を観測した場合は、その所有者の古いセッションを解放し、次の要求で作り直す。
失敗した要求の再試行は追加せず、デノイズの device 喪失後は拡大へ進まない (TensorRT のタイル単位の DirectML 切り替えは維持する)。

## 持ち込みアップスケールの参照と寿命 (§1.1073 段3、実装済み・検証待ち)

段3の契約は [モデル登録設計 §6.5.1](upscale-model-registry-plan.md) を優先する。
`UpscaleModelRef::{Builtin, User}` が要求・選択結果・`PreparedModel`・セッションの鍵と lease/LRU・
`AiResultInfo`・Remote の選択肢と結果照合・前回実行診断の識別を共有する。
保存値は `user:<32桁の小文字16進>`。`ModelKind` と既存の静的文字列は維持し、持ち込みの表示名は要求の写しから得る。
高画質モードだけで使え、DirectML/CPU の通常拡大の組へ参加する。TensorRT IPC・自動選択・動画の選択には入れない。

登録表の owner は取得状態・枠・持ち込みを別々に更新し、他の部分を保持して一つの不変 snapshot を公開する。
持ち込みの登録表の読み込み中は、直接指定と参照する枠の final AI key を確定せず待つ。
同梱・取得モデルだけの要求はこの読み込みを待たない。未登録・削除済みの ID は、保存値を残した正常な no-op と注記になる。
設定だけを別の PC に移した場合も同じで、登録情報とモデル本体は設定の書き出しに含めない。

追加・名前/メモの変更は既存の AI 結果を破棄しない。名前とメモは `selection_digest` に入れず、
直接指定はそのモデルの利用可否・倍率・タイル、枠は規則と参照するモデルの利用可否を鍵に含める。
削除だけは既存 `apply_ai_size_limit_change` と同じ全 context の失効を使い、保持・PDF 保持・final composite・
連結読みの完了判定と古い要求の遅い完了を失効させる。実体化・Remote も受付時の同じ写しの digest で区別する。
論理削除後も古い写しで受付済みの処理はファイルを使えるようにし、物理削除は次回起動の登録表公開前に worker で行う。
再登録は同じ内容でも新しい ID となり、旧参照は復活しない。

Rust コンパイル・自動テスト・UI スナップショット・実機確認はこの段の文書更新では実施していない。
実装/検証の引き継ぎは [段3の実装記録](user-upscale-model-stage3-implementation.md) を参照。

## 2 倍の写真モデルの利用可否 (§1.1072)

`nomosuni_2x` は取得した高画質の組だけに含まれる。手元の旧4本の検証では使えない。
App は §1.1051 の `StartupCheck` と取得完了を `Admission` に一度だけ投影し、
共通の `UpscaleSelectionOwner` に取得した組の有無を公開する。新しいディスク走査は加えない。
明示選択と枠は同じ写しで解決し、高画質で未取得なら `NotDownloaded`、軽量なら `ModeRestricted` の正常 no-op。
明示選択にも `selection_digest` を付け、枠には参照先の利用可否を既存の digest に含める。
表示・保持・PDF保持・実体化・Remote native cache・Remote完了照合は同じ写しの digest を使う。
取得完了は既存のサイズ上限変更と同じ全context失効処理を通る。旧4本・自動の直接要求の digest は引き続き None。
メインの環境設定でモデルを選ぶと既存の取得画面を開く。全画面の選択では値を保存して未取得の注記で環境設定へ案内し、取得画面は開かない。環境設定は下書き→OKの保存、取り込みも同じ境界を維持する。
詳細・検証待ちの範囲は [実装引き継ぎ](nomosuni-1072-implementation.md) を参照。

## 色覚シミュレーションは表示だけ (§1.931)

静止画のフィルタ欄に、全窓共通の「色覚シミュレーション (表示のみ)」を置く。
型と程度は Settings に記憶し、ON/OFF は App の実行時状態だけに保持して起動時は必ず OFF にする。
`AdjustParams`・プリセット・補正 DB・キャッシュ世代には入れない。
補正や拡縮の後、surface を OS へ渡す直前だけ変換し、保存・書き出し・コピー・capture には含めない。
環境設定 OK は live の型・程度を引き継ぎ、設定の持ち運び表では環境設定外の表示状態として除外する。
色の区別の見え方は個人差があるため目安として扱う。
仕様・実装と検証状況は [色覚シミュレーション設計書](cvd-simulation-plan.md) を参照。

画像補正 (adjustment) と AI アップスケール/デノイズ/Inpaint は、複数レイヤーのキャッシュと優先順位の決定ロジックで
成り立っている。「補正したら元に戻った」「AI 結果が一瞬消える」といった不具合は、ここの無効化ルールの間違いから起きる。

§1.372: 通常ページ補正のdragと部分補正のdraft／選択レイヤーはviewer contextに属する。
一覧再配置後の確定・Undo／Redoは開始時のpage keyへ保存する。同keyの別contextで新規編集を
始めるときは、保存待ちも含む最新受付済み文書をbeforeにする。UIの値変更は操作した
パラメーターだけをその文書へ適用し、旧パネルの全文で先行変更を置換しない。
未完の線／ラッソは兄弟contextの履歴操作では保持し、そのcontextのUndo受理や終了で取消す。
同一ページのpointer/key同時入力の既存終端は本件で変更しない。
[所有・履歴・保存の契約](page-adjustment-owner-plan.md)を参照。

§1.1321: 複数ウィンドウの表示モード変更後、exact-key snapshot の無い物理一覧だけを
既存の同期経路で再取得する。通常補正のドラッグ中は改名時と同じ保留処理を使う。
snapshot のある一覧は値を保持し、既存の書き込み stamp による worker の差分反映に任せる。
合成パスの一覧は切り替え時に再取得しない。
貼り付け・リセットの層と切り取りは全窓へ反映し、同じページの切り取りドラッグは
元の値を書き戻さず終了する。未完の投げ縄・矩形の点列は次の入力で最新文書を使う。
保存済みの層が未読込なら、描画済みの絵を残したまま編集用の文書を遅延読み込みする。
読み込み状態は窓ごとの Requested / Unreadable だけとし、断るたびに案内する。
JSON 不正・SQL 失敗では原本と key を残す。読めない層は「編集内容をリセット…」で
補正レイヤーだけを選んで消せる。隠蔽など別種類の結果ではこの状態を解除しない。

行の丸ごとの入れ替えは `item_rows.rs::replace_item_rows` に集める。
順序は、旧行でドラッグと表示範囲の保存を終える → 番号で持つ値・読み込み状態・snapshot を捨てる
→ 行を替えて世代を進め、明示した `Carry` を入れる → 編集の持ち主と保存待ちの値を新行へ映す、の 4 段。
引き継ぎの指定が無い時も、同じ番号に同じ `page_key` が残る行だけは、補正・切り取り・表示範囲・各編集の有無を残す。
読み手は値が無いことを「編集なし」と受け取るため、読み直さない呼び出し元があっても保存済みの編集を無いものにしない。
番号が変わった行と別のページになった行の値は捨て、呼び出し元の読み直しに任せる。検索の一覧を用意済みの値なしで作り直す時は、
`schedule_row_page_edit_prepare` で値を持ったまま裏で読み直し、別窓の変更も受け取れる状態に戻す。
最初の読み込み中に編集を受け付けた時は読み直す。切り取り・SNS 分割の枠をドラッグしている間は、読み終わっても採用を待つ。補正レイヤーの本体は有無から読み直せるので残さない。
保存待ちは引き継ぎや DB の読み直しより優先する。作品の構成は付け替えた文書と選択レイヤーを、
親スマートフォルダは保持した値を引き継ぎ、子の文書と選択レイヤーは引き継がない。
末尾の追加・切り取りは専用入口で `items` と `PageEditSnapshot.order` を一緒に更新し、
既存行の番号と呼び出し元の世代更新を保つ。切り取りは、切った番号の編集の値も捨てる。実機未確認。

---

## 1. スコープ (v2.9.0 で 2 段化)

補正パラメータは **2 段の解決 + 10 個の全設定スロット + 4 個のカラー化専用スロット**
で構成される:

```
段                    保存先
────────────────────────────────────────────────
この画像の個別設定    adjustment.db の page_params テーブル
その場所の標準設定    settings.json の global_preset          ... 「標準（共通）」
                      adjustment.db の favorite_params テーブル ... 「標準（お気に入り「x」）」
本のページの標準      無補正固定 (保存・変更しない)             ... 「標準（本の無補正）」

保存スロット 0〜9     settings.json の preset_slots  (独立)
カラー化スロット 1〜4 settings.json の colorize_preset_slots (独立)
```

書ける標準は共通・お気に入りの 2 種類。本棚のすぐ下のフォルダの画像は、本のページとして固定の無補正を標準に使う。
AdjustmentStandard::Writable(scope) と BookPageFixed で区別し、書き込みは AdjustmentStandardScope だけを受け取る。

`favorite_params` に行があるお気に入りだけが独自の場所を
持ち (= ON)、行が無いお気に入りは透過して外側の場所へ落ちる (= OFF、既定)。
**行の存在そのものが ON フラグ**なので、内容が無補正や global と同一でも
「冗長だから」と行を間引いてはならない (間引くと ON が黙って OFF に変わる)。
正本は [adjustment-scope-selector-plan.md](adjustment-scope-selector-plan.md)。

旧 (v0.5.0〜v0.6.0 開発版) の「フォルダ単位 4 プリセット + ページ→プリセット idx」方式は廃止した。
未リリース機能だったため DB マイグレーションは行わず、`AdjustmentDb::open()` が
旧テーブル `presets` / `page_presets` を `DROP TABLE IF EXISTS` で破棄し、
新しい `page_params(page_path TEXT PK, params_json TEXT)` を作成する。

v0.8.1 で「お気に入り単位の標準 (favorite_params)」を追加した。フォルダ単位より粗く・
グローバルより細かい中間層で、用途別 (スキャン画像 / AI 生成 / カメラ写真 / Twitter DL など)
に既定を切り替えたい要件に応える。

### 1.1 有効パラメータの決定

表示時のページ `idx` の有効パラメータは 2 段で決まる。本のページでは下記の場所の標準を固定の無補正とする:

```
effective =
    adjustment_page_params.get(idx)
      ?? adjustment_favorite_params.get(nearest_ON_favorite_id_of(container(idx)))
      ?? settings.global_preset
```

値の優先順位そのものは `final_composite::resolve_effective_params(page, location, global)` が
共有する。`App::effective_params(idx)` は App adapter としてページ個別値を渡し、現在地標準は
closure (`App::location_default_adjust_params(idx)`) として渡す。**ページ個別があるときに
お気に入り探索を起こさないのは性能契約**で、この関数は毎フレーム呼ばれ、探索は `PathBuf`
確保と祖先走査を伴う。お気に入り層のルックアップには
`App::active_favorite_default_id_for_idx(idx)` を使う。これは
**祖先お気に入りのうち `adjustment_favorite_params` に行を持つ (= ON) 最深のもの**
(パス最長一致) を返す。ネスト登録 (例: `G:\pics` と `G:\pics\AI` が両方登録) では、
両方 ON なら `G:\pics\AI` が勝ち、`G:\pics\AI` が OFF なら透過して `G:\pics` が効く。

`App::current_favorite_id_for_idx(idx)` は別物で、**ON/OFF を問わない最も近い祖先**を返す。
補正パネルが「今どのお気に入り配下にいるか」(= 分離チェックボックスの対象) を知るために使う。
`App::find_nearest_favorite(container_path)` はナビゲーション用途と共用なのでどちらとも独立。

ZIP/PDF を開いている最中は `container(idx)` が ZIP/PDF 本体のパスになるため、
「AI 生成画像」お気に入り配下の ZIP 内ページにもそのお気に入り標準が自動適用される。

`adjustment_page_params: HashMap<usize, AdjustParams>` はフォルダ/ZIP/PDF ロード時に
`AdjustmentDb::load_page_params(prefix)` で一括読込される。
★固定 (snapshot) の activate / deactivate / list 復帰のように `load_folder` を通さずに
`items` を差し替える経路では、`App::rehydrate_page_edit_state_for_current_items(prefix)`
が同じ clear + DB ロードを行って idx-keyed 状態 (この `adjustment_page_params` に加え
`local_adjust_pages` (バッジ用 key 集合) / `local_adjust_page_layers` (遅延ロード済み JSON cache) /
`local_adjust_selected_layers` /
`export_crop_page_settings` / `export_crop_pages` / `mask_pages` / `conceal_pages`) を新しい
idx へ hydrate し直す。これをやらないと差し替え前 idx の補正・マスクが別ページに乗る
(Codex P1 2026-06-05)。補正レイヤーはフォルダロード / rehydrate 時点では
`local_adjust.db` の `page_path` exact lookup (`IN`) で `local_adjust_pages` だけを復元し、
巨大な `layers_json` はフルスクリーン表示 / 補正レイヤーパネルに入ったタイミングで
1 ページ分だけ遅延要求する。DB read / JSON deserialize は UI thread では行わず、
`local-adjust-render` worker が `LocalAdjustDb` を read-only で開いて mask resize / compose まで
完了させる。
**`load_folder` 側の hydration を変えたら同関数も揃えること**。
ただし **cross-folder 検索 (Ctrl+S/Ctrl+G) 由来 snapshot は `App::clear_page_edit_state()`
で clear のみ** (= subset が cross-folder で単一 prefix hydrate できず、検索 view は元々
ページ編集 overlay を出さない)。Ctrl+F (単一フォルダ構造フィルタ) は検索ではないので
rehydrate 側。`clear_page_edit_state()` 単独は上記 idx-keyed セットの正準 clear で、
`replace_search_view_items` (Ctrl+G 結果差し替え) からも呼ばれる。
サブフォルダ展開とコレクションは §1.268 Phase A 以降、prepare worker が実ページ key の
exact lookup と index 投影を作り、受理済み世代へ install する。両ビューの初回 install は
合成パスの prefix rehydrate に依存しない。以後の切替・復元は Phase A2 の対象。
Ctrl+G・閲覧履歴・レーティング一覧は
`virtual-list-page-edits-plan.md` Phase B の対象。
content-identity restore 完了時は `is_physical_folder_listing()` が true のときだけ、rename 完了と
同じ `current_folder` prefix から同関数で rehydrate する。完了待ち中に検索・snapshot 等へ
移った場合は clear のみに倒し、cross-folder view へ overlay を漏らさない。
`adjustment_favorite_params: HashMap<Uuid, AdjustParams>` は **起動時に 1 回**
(`App::hydrate_adjustment_favorite_params`) 全件ロードされ、
`settings.favorites` に存在しない orphan 行は `prune_favorite_params` で掃除される。
ただし設定を読めずに既定の設定で起動した時 (`settings_boot_problem_source` が `Some`) は、お気に入りの一覧が本物でないので
掃除しない。同じ DB の「表示の状態」(`hydrate_favorite_view_states`) も同じ (§1.1462)。お気に入りが空かどうかでは判断しない。

### リングピッカーの表示エフェクトのプレビュー (§1.962)

PostFilter のプレビューは確定と同じ `picker.owner` を `with_owner_viewer_context` で取り付け、
その中で anchor を照合してから基準ページの一つの層へ書く。所有 context が無ければ書かない。
最初の書き込み直前の値を `RingPickerState` に保持する。
個別・お気に入りは行の非存在も区別する。確定しない終了 (手動移動・一覧採用・stale・sidecar restore・通常終了・トレイ退避)
では書く前の層へ戻し、Undo は作らない。共通標準は、途中の別設定の保存に混入した可能性もあるため
復元値を `settings.save()` する。確定も同じ復元を通してから通常の保存と Undo 1 件を行い、
元と同じ値での確定ではプレビューだけで作った個別項目を残さない。

一時の補正状態を全読取経路へ追加する案は、`effective_params`・キャッシュ鍵・見開き相方などへ
変更が広がるため採らず、一つの層の元の値だけを持つ。見開き専用の復元は不要。
ページ個別は context 所有なので、所有 context 内で、捕捉した index のページキーが一致するときだけ
戻す。手動移動はページ変更前、一覧採用は元の一覧がある境界で終了する。stale が別キーを指す場合は
新しい一覧の clear / hydration 済みの個別値を保持する。共通標準は context 交換の対象外で、
所有 context が無くても復元する。お気に入り標準も App 共有なので、所有 context が無くても
捕捉したお気に入り ID の元の値へ戻し、元の行が無かった場合は remove する。
そのお気に入り ID 自体が削除済みなら何もしない。
`on_exit_inner` の最初と `hide_to_tray` の受付直後は、共有の `finish_ring_picker_before_persistence`
から所有 context を考慮した未確定終端を通す。終了前の bridge 等の保存や GPU 解放より前に
プレビューを戻し、後続の設定保存へ未確定の値を混ぜない。
まれな保存失敗は既存のログ・通知に委ね、新しい回復処理は足さない。

#### 独立レビュー P2-1: 別の補正編集の受付 (利用者の判断で割り切り、2026-12-02)

利用者の判断 (2026-12-02、「1 割り切る」) により、この組み合わせは塞がない。残る影響: ピッカーを開いたままキーボード・マウスなどで補正を変え、そのあとピッカーを確定せずに閉じると、その間の変更もプレビュー前の層へ戻る。また、その変更の Undo の変更前の値にプレビューの値が混ざる。以下は判断に使った棚卸し。

別の補正編集がプレビュー値を読む前にピッカーを終了する必要がある。共有の保存・Undo 関数での
終端は遅い (呼出元で実効値やスコープを取得済み)。入口の棚卸しは次のとおり。

| 入口 | 共有の保存・Undo 境界だけでは足りない理由 |
| --- | --- |
| `shortcut_adjust.rs`: `apply_adjust_shortcut_edit` (U/N/T・直接モデル/エフェクト・カラー化等) | `capture_adjust_full` より前に `effective_params` を読む |
| 同: `apply_slot_to_shortcut_pages`、`apply_slot_to_default_scope_for`、`copy_global_default_to_favorite_for`、`clear_shortcut_page_params` | スロット・標準・個別解除は別入口。個別の存在や標準を呼出元でも読む |
| `ui_adjustment_panel.rs`: `draw_adjustment_panel` → `apply_adjustment_panel_edit_frame` | 描画前に標準/実効値を複製。スライダーの初回・ドラッグ中・release・非ドラッグ編集は別処理で、全てが `capture_adjust_full` を通るわけではない |
| 同: `apply_current_params_to_standard`、`create_favorite_specific_default`、`request_favorite_specific_default_clear`、`load_slot_from_panel`、スロット保存ダイアログの受付 | 標準の作成/解除、現在値のコピー、スロット読込/保存も独立。コピーする値を先に捕捉する経路がある |
| `app.rs` のグリッドの `GridAdjustSlot*` / `GridClearAdjust`、見開き補正コピー | フルスクリーンの補正キー共通処理とは別入口 |
| `undo_ops.rs`: `apply_meta_undo` / `apply_meta_redo` | 通常の補正キー・パネル・`capture_adjust_full` を経由しない |
| `remote_ipc/ui.rs`: `persist_remote_adjustment` | target の標準/実効値を取得して差分を作ってから `capture_adjust_full_for_target` を呼ぶ (Remote の占有切替とは別に確認が必要) |

少数の既存受付で全経路を塞げる構造ではないため、キーの一部だけを終端する修正は入れていない。
代案は、**ゲームパッド以外の操作を受けたら未確定終端する**という入力側の契約に広げること。
候補は root の `input_update_begin` (キー・ポインター処理と UI 描画より前) と、fullscreen の
viewport ごとの入力開始 (`update_ime_state` / `begin_page_turn_viewer_frame` の近傍、補正パネル描画より前)。
KeyAction だけなら `input_main_grid_shortcuts` / `handle_fs_key_input_with_operation` に置けるが、
それだけではパネル・メニュー・マウス操作を塞げない。native のキー、IME、同一入力の複数 pass、
script/Remote の非ポインター入口の適用範囲も含め、設計担当の決定後に入力側で実装する。
ピッカー自身の PostFilter プレビュー・確定は終了対象にしない (自身の保存と Undo を成立させるため)。

PostFilter 以外のプレビュー配送は今回変更していない。見開き・読む方向・合わせ方は現在 mount 中の
`fullscreen_idx` で呼ばれ、同一 anchor の別 context に届く同型の候補がある。動画行も現在の player を
使う経路がある。★行は保存先の安定キーを持つが表示への反映は現在 context であり、別途の配送監査対象。

### 1.2 自動個別化

補正パネルのスライダーや AI モデル選択を操作した瞬間に、その変更を含む
`AdjustParams` が「現在のページ個別パラメータ」として書き込まれる
(`App::set_page_params(idx, params)`)。スコープ切替という明示操作は存在しない。

`set_page_params` は **「個別パラメータが `effective_default_for_idx(idx)` (= お気に入り標準
があればそれ、なければグローバル) と完全一致」** したときだけ個別レコードを削除する
(フォールバックでその標準が使われるため保存不要)。v0.8.1 以前はグローバル
との等価比較だったが、お気に入り標準が登場したのでそこに切り替えた。

旧バージョンは `is_removable()` (= identity かつ AI 未使用) で削除判定していたが、
**「グローバルが AI ON、特定ページだけ AI OFF」のような上書き** を保存した直後に
個別が消えてしまい、ユーザの意図 (デノイズ OFF など) が反映されない不具合があった。
同じ原理で、「お気に入り標準が AI ON、特定ページだけ AI OFF」も `effective_default_for_idx`
との等価比較によって保存される。DB 側 (`AdjustmentDb::set_page_params`) の
`is_removable` 判定は廃止済みで、呼び出し側 (`App::set_page_params`) で
削除/保存の振り分けを行う構造になっている。

§1.176 の一括操作では、この判定と変更前の実効値・表示位置を先に計画し、
`AdjustmentDb::apply_page_param_writes` で set/delete を混在させて1トランザクションにする。
1件版も同じ計画・保存・runtime反映を合成する。書き込み epoch は対象の page key だけに限定する。
DB拒否時は区間全体をrollbackし、従来どおりruntimeを更新するが、sidecarと他contextへの
accepted publishは進めない。失敗は区間で1回ログ・通知し、再試行や回復処理は追加しない。
スロット一括適用・選択解除・標準一致のprune・Undo/Redoの連続Page区間がこの経路を使う。
UndoのGlobal→Favorite→Page、Redoの既存順序とPage区間ごとのpublish境界は維持する。

### 1.3 スコープ選択とアクションボタン

パネル上部は **2 行ラジオ** で、スライダーの書き込み先を選ぶ (v2.9.0)。

```
◉ 標準（共通）  または  標準（お気に入り「{name}」）
     □ このお気に入り用に標準を分ける      ← 何らかのお気に入り配下のときだけ表示
◯ このページ
```

- 上段ラベルは **書き込み対象** (`active_favorite_default_id_for_idx`) で決まる。
  OFF のお気に入り配下では「標準（共通）」になる
- `{name}` は `ui_helpers::truncate_name(name, 7)` で 7 文字に切り詰める
  (258px 実測。7 文字 = 252px、8 文字 = 265px)
- 初期選択は個別設定の有無から導出。**「個別設定がある ⟹ 選択は『このページ』」を
  不変条件として張る** ので、`Ctrl+数字` や Undo で後から個別設定が生まれても追従する
- 選択はページの鍵 (補正の保存と同じ `page_key_for_grid_item`) で覚え、別のページに移ると
  個別設定の有無から初期値を導出する。一覧の番号では覚えない (§1.982)。同じページの番号が
  削除などで変わっても選択を保つ。記憶は viewer context ごとに独立し、★固定などの一覧載せ替えでの
  既存の記憶消去は維持する。鍵のない項目は記憶せず、描画ごとに初期値を導出する
- 「このページ」→「標準」への切替は、その場でこのページの個別設定を解除する
  (`clear_page_params`、`capture_adjust_full` で Undo 可)
- チェックボックスの対象は `current_favorite_id_for_idx` (= ON/OFF を問わない最寄り)。
  ON にすると `effective_default_for_idx` を種に `favorite_params` の行を作る
  (見た目が変わらない)。OFF は、行の内容が「消したあとに落ちる先の標準」と
  違うときだけ確認ダイアログを出す
- §1.1268 段 A1 ではお気に入り編集からも同じ UUID 一覧の作成・解除処理を使う。
  確認の必要な解除は対象全体を固定し、確定後に 1 操作で反映する。
  複数の標準を変更する場合はすべての標準値を更新した後で個別補正の冗長判定を行う。Undo/Redo でも Favorite 区間をまとめ、既存の層間の順は維持する。

ボタンは以下の固定順。「全画像を標準に揃える」の位置は選択で変えない:

| ボタン | 表示条件 | 動作 |
| --- | --- | --- |
| 共通の標準からコピー | 書き込み先が Favorite | 共通標準をお気に入りの標準へ複製 |
| このフォルダの全画像を標準に揃える | 常時・常に有効 | 一覧の全画像の個別設定を解除。DB で消えた行数を通知し、0 行なら「個別設定のある画像はありません」 |
| 個別設定を解除 [Q] | 「このページ」選択時 | 現ページの個別設定を解除 |
| 現在の設定値を標準に反映 | 「このページ」選択時・書ける標準のみ | 実効値を標準へ保存し、同値になった個別設定を既存 prune で畳む |
| フォルダ全画像をこのページに揃える | 「このページ」選択時・末尾に間隔を置く | ページごとに effective_default_for_idx と比較し、同値なら delete、違えば set。保存層の前後から実際に書いた・消した行数を通知 |
| すべてリセット | スライダー下 | 選択した書き先を無補正に戻す。本の固定の標準では無効 |

本のページでも「標準」を選ぶと個別設定を解除できる。標準選択中は値を表示するだけで、補正値の操作・リセット・
スロットの読み込みだけを無効にする。タブ切替、色覚シミュレーション、縮小時のなめらかさ、各スロットへの保存は使える。
本棚の設定による判定の理由と「このページ」で補正する説明を表示する。
一括保存は §1.974 の apply_page_param_writes 1 トランザクション、DB → runtime、DB の前後を正とする Undo を維持する。
計画には同期の個別 DB 読み取りを追加せず、AI 失効・サイドカー・公開もページごとの set/delete に合わせる。
対象なしは NothingToDo、受付拒否は Refused。保存失敗・読めない原本・拒否では完了通知を出さない。

同じ ON/OFF は、お気に入り編集ダイアログ
([favorites_editor.rs](../src/ui_dialogs/favorites_editor.rs)) の「標準設定を分ける」にもあり、複数のお気に入りをまとめて変えられる。
そちらは「現在のページ」の文脈が無いので、ON の種と OFF 時の比較先はどちらも
`settings.global_preset` を使う。

ドラッグ中の書き込みは、ページ個別と同じく **in-memory のみ** で、release で 1 回だけ
永続化する (`AdjustmentStandardDragSession`)。`copy_params_to_global` は
`settings.save()` を、`set_favorite_default` は DB UPSERT と `clear_all_color_caches()` を
伴うため、毎フレーム呼んではならない。ドラッグ開始時にスコープを焼き付けるので、
ドラッグ中に UI 状態が変わっても行き先はぶれない。

### 1.4 保存スロット

10 個の名前付きスロット。フルスクリーンで `Ctrl+1〜9` / `Ctrl+0` を押すと
`App::apply_slot_to_current_page(slot_idx)` が呼ばれ、該当スロットのパラメータを
**現在のページ個別設定として書き込む** (= そのページを個別化する)。

`Ctrl+Alt+1〜9` / `Ctrl+Alt+0` は、同じスロットを **その場所の標準へ読み込む**。
書き込み先はパネルのラジオ上段と同じ規則 (`active_favorite_default_id_for_idx`、
無ければ global) で決まるので、**OFF のお気に入り配下では共通の標準へ書く**
(= 黙って行を作って ON にしてしまわない)。置き換えたうえで対象ページの個別設定を解除する。
見開き Double のキー操作は表示中の 2 ページに働く (§1.959、[spread-adjust-shortcut-959-plan.md](spread-adjust-shortcut-959-plan.md))。補正パネルのスロット名ボタンは L/R 対象に従う。
この操作は標準側の更新と個別解除を 1 件の Undo として記録する。
本のページが基準の Ctrl+Alt+数字 / Ctrl+Alt+- は、何も書かず警告し Undo を積まない。
見開きの相手だけが本のページなら相手を除外する。値のキーと Ctrl+数字 は個別へ書き、
実効値が変わった本のページがあるときだけ「（本のページは個別に設定）」を通知へ付ける (Q は対象外)。

`Ctrl+Alt+-` (`FsAdjustCopyGlobalDefaultToFavorite`) は「共通の標準をこの場所の
お気に入り標準へ複製」する。書き込み先が共通の標準のときは no-op + トースト。
パネルの「共通の標準からコピー」ボタンと同じヘルパーを共有する。

> 旧来は `Shift+0〜9` だったが、egui の logical-key 方式ではキーボード配列によって
> Shift+数字が記号 (`!"#$%&'()` など) に置き換わり `Key::Num1` 等にマッチしないため
> Ctrl 修飾に変更した (JIS 配列の Shift+0 は文字を生成しないため特に致命的だった)。

補正パネルの保存スロット欄 (`💾` ボタン) で現在のパラメータをスロットに保存できる。
カラー化タブ内の 4 スロットは `ColorizeParams` だけを保存するため、呼び出しても色調・AI・
ポストフィルタを上書きしない。カラー化専用スロットはカラー化タブの末尾に置き、
「カラー化設定保存スロット」の見出しと、1〜4 のロード／保存ボタン行を分けて表示する。
全設定を扱う共通欄は、専用欄と区別して「画像補正保存スロット」と表示する。

動画補正は画像用とは独立した 10 個の名前付きスロット (`Settings::video_preset_slots`) を持つ。
native presenter の画像補正パネル末尾に読込行と保存行を表示し、読込は空スロットを disabled にする。
`Ctrl+1〜9` / `Ctrl+0` は映像が見えている間だけ動画補正スロットを読み込む。presenter が
隠れた通常の音声モードでは発火しないが、VST GUI 表示で presenter が再表示されている間は発火する。
保存はパネルのボタンだけから行う。読み込んだ明るさ・コントラスト・ガンマ・彩度・色温度・
レベル補正・Creative LUT は viewer-wide な `Settings::video_adjustments` を置き換え、
再生中の presenter へ即時同期する。可視 presenter が一時停止中なら現在の frame を 1 回だけ
再提示して画面にも即時反映し、hidden presenter / 音声のみでは表示復帰時の初回 present へ
反映を遅延する。ページ個別記憶は持たない。

補正パネルは、上から「見開き対象／適用中スコープ」「フォルダ・お気に入り・グローバル操作」
「色調／AI／カラー化／フィルタのサブタブ」「すべてリセット」「全設定保存スロット」の順。
サブタブは中央の設定部分だけを切り替え、スコープ表示と共通操作はどのタブでも残す。
フィルタタブはグループ見出し付きの縦 Radio で全候補を表示する。

### 1.5 見開き表示中の左右独立補正 + コピー

`adjustment.db` の `page_params` はもともと「画像 / ZIP エントリ / PDF ページ」単位で
独立しているため、見開き Double 表示中の左右ページは別々の `AdjustParams` を持てる。
補正パネルは見開き Double のときだけヘッダー直下に **L/R セレクタ + コピーボタン** を出し、
編集対象の切替と片側→もう片側への転写を 1 パネルで完結させる。

| 要素 | 仕様 |
| --- | --- |
| L/R セレクタ | 「左ページ」「右ページ」の 2 ボタン (selectable_label)。`adjust_spread_target: Option<AdjustSpreadTarget>` の None は未選択で、**表示中の組から読む順の最初のページ (左→右なら左、右→左なら右)** を都度導く。末尾の表紙補助表示では配置指定にかかわらず Navigation の実ページを選ぶ。左右ボタンを押すと Some でその画面上の側を明示選択し、同じページに留まる間と連続読みの通常の seek・再アンカーでは保持する。ページ単位の送り・ずらしの受付・open_fullscreen・モード変更・読む向き同期では None に戻す。Single (単ページ / 表紙単独 / 横長単独) のときは表示しない |
| L/R 基準 | **画面上の左右で固定** (LTR/RTL 不変)。消しゴム `EraseSpreadCtx` の慣習と統一 |
| 編集対象解決 | `resolve_visible_spread_edit_pages(fs_root_idx)` が、同じ役割付きページ列から画面上のペアと `AdjustSpreadTarget::reading_start` による開始側を返す。描画済みレイアウトは対象 idx を Navigation として含むときだけ採用し、それ以外は現在の構成を使う。補正パネル / 補正レイヤーパネル / スロット適用は明示選択があればその側、なければ開始側を使う。編集入口は同じ列の開始側を使う。以降のスライダー読み書き / 個別化 / Undo はすべて `target_idx` 経由 (= 単ページ経路と同一) |
| コピーボタン | 「← コピー」(右→左) と「コピー →」(左→右) の対称配置。`App::copy_spread_adjust(src, dst)` を呼ぶ |
| 同一判定 | `effective_params(left) == effective_params(right)` (実効値の `==`)。一致しているときは両コピーボタン disabled (= 「揃っている」状態が UI から自明) |

実アプリでの確認 (§1.458、2026-10-28、観測者 ClaudeCode。隔離データ・dev-runtime ビルドを computer-use で操作): 右→左の見開きで補正パネルを開くと「右ページ」が選ばれ、「左ページ」を選んでから次の見開きへ送ると「右ページ」に戻った。左→右と末尾の表紙補助表示は実アプリでは未確認 (自動テストのみ)。

#### コピー操作の中身

`copy_spread_adjust(src, dst)` は `effective_params(src)` (3 層解決後) を `set_page_params(dst, ...)`
で書く。`set_page_params` 内部の `matches_default` 比較で、dst の標準 (お気に入り標準 or
グローバル) と一致するなら page_params エントリは作られず、カスケード解決に任せる挙動が
自動で得られる (= DB エントリが無駄に増えない)。書き換えは `capture_adjust_full` で囲んで
あるので Undo に乗る。AI 設定 (upscale_model / denoise_model) が変わるなら
dst の final pipeline cache / pending を落として final AI を再実行させる。

#### 見開き描画と補正適用の隠れた前提 (実装メモ)

これまで `adjustment_active = self.adjustment_mode && !is_spread_double` でパネル全体が
disabled だった頃は顕在化していなかった 2 点を併せて修正している:

- 見開き左右ページも `resolve_fs_processed_texture` を通して `final_composite_cache` を
  取得する。これがないと片側だけ final pipeline が走らず、スライダー変更や final AI 完了が
  見開きに反映されない。
- final composite は各ページ idx ごとに `edit_result_cache` から lazy 生成するため、
  見開きの右ページも描画時に同じ経路で色調補正・final AI・スマートシャープ・カラー化・
  Creative LUT・post_filter が適用される。

#### 「両ページ同時編集」を入れない理由

設計初期は「両ページ」モードを検討したが、左右が異なる状態で「両ページ」を選んだ瞬間に
片方の補正値がもう片方で上書きされる破壊的操作が避けられず、デフォルト選択
(同一なら両ページ / 異なれば左) のロジックも暗黙的になりやすい。代わりに
「読む順の最初のページから始まる + 揃えたいときはコピーボタン」という明示的 UI に絞った。
両ページ同値の運用要望は **お気に入り標準 (favorite_params) で代替できる** ため、
今回は意図的にスコープ外。

---

## ループアニメーションと補正レイヤーの境界 (§1.1094)

アニメーションの文書・mask・履歴・保存DBは専用セッションが所有し、補正文書や補正DBへ書かない。素材は共通export_materialにより保存済み編集を反映する。local-adjust-core::MaskSpecと評価関数を共有し、元mask→手動追加/削除→反転→拡張→ぼかしの順を保つ。補正側の不透明度は既存wrapperに残る。

App非依存のf32 alpha編集・対象選択・図形変換をmask_edit/vector_editから呼び、押下優先順、対象/道具切替時の後始末、捕捉・継続・終端、polygon頂点Undoの判断はmask_edit::inputを両側が使う。App/Sessionが状態の読み書き・文書履歴・保存を持つ。未完の囲み/図形作成は正常releaseだけで採用し、中断時は適用済み筆/vector/gradientを確定する。編集OFFは点列/選択を外す。消しゴム・隠蔽のキャンバス入力は変更しない。

全体・手動・線形・円形・輝度・カラーに加えて、被写体は既存subject推論、領域は既存非AI分割を使う。バケツ/囲み/多角形/1px処理は補正レイヤーと同じ同期処理。strokeと層別GPU previewは専用編集状態が所有し、resident/appliedとは分離する。編集対象の元の範囲はmanualならBase、それ以外はNoneで表す。固定のfreeze/cameraは有無だけを持ち、チェックOFFで削除する。初期値から変更があればConfirmClearFixedで確認し、確定だけを1 Undoにする。通常の効果層のenabledとは意味が異なり、無効中の設定やマスクの保持状態を持たない。

loop_anim::presetsの8種は既存層を残して上へ追加する。最大8層を超える組全体は拒否し、カメラは1つを置き換える。新しい層に合うmask対象を選び、呼吸のsubject結果はプリセット追加と同じ1 Undoに含める。アドオンなしの呼吸は全体maskのまま案内し、水面は独立した2つの空manual maskを作り、編集表示/Brushへ戻す。利用者によるプリセット保存は持たず、補正のプリセットDBとは共有しない。名称・つまみ・見た目の利用者確認は確認用ビルド2で扱う。

[正本](sns-animation-tool-plan.md)、[段Bの分岐対応表](sns-animation-tool-stage-b-implementation.md#第2段の分岐対応表-b)、[段D記録](sns-animation-tool-stage-d-implementation.md)を参照。

## 2. AdjustParams の中身

`manga_upscale: Option<String>` は白黒漫画モデルの重ね方。`None` は使わないで倍率も持たず、
`mono:auto` / `mono:2x` / `mono:4x` / `all:auto` / `all:2x` / `all:4x` の6通り。
省略された既存JSONはNone、未知値は保持して使わない扱い。通常の `upscale_model` の値と一覧は変えない。
`manga_mono_tolerance: u8` は補正ごとの「色味の許容量」（既定12、1〜64）。カラー化とは独立し、読み込み時は範囲内に丸める。
モノクロのみでスライダーを表示し、worker の判定と結果の鍵に使う。すべてのページ・重ね方なしでは鍵から除外する。
保存は既定値を省略し、重ね方なしでは非既定の値も出力せず、比較・既定判定も従来のままにする。
スロット・お気に入り・標準・個別設定と変更項目の伝播では他の補正値と同じ扱い。
パネルと全画面のキーは共通受付を通し、未導入なら取得画面を出すだけで値を変更しない。
導入完了後も自動適用せず、再選択する。倍率は有効なときだけ表示し、高画質モードで選べる。
使えないページの注記と実モデル名はworkerの `AiResultInfo` を表示し、保存設定から求め直さない。
詳細は [MangaJaNai設計](mangajanai-925-plan.md) §5〜§6。

§1.950 R4: 白黒漫画モデルのセッションは `acquire_model` の要求 lease と同じロック内の LRU で通常 2 個まで保持する。
全候補が使用中なら一時的な超過を許し、返却時に外す。通常モデルは数えず、カラーと白黒の交互処理でも保持する。
画素の保持キャッシュのヒットでは新しいセッションを取得しない。今回追加分のコンパイル・テスト・実測は未実施。

`adjustment.rs::AdjustParams`:

- `brightness`, `contrast`, `gamma`, `saturation` (色情報の定番)
- `temperature` (±100。色温度。±0 以外だと f32 パイプライン必須)
- `black_point`, `white_point`, `midtone` (トーンカーブのレベル補正)
- `auto_mode`: `None` / `Auto` / `MangaCleanup` (自動補正モード)
- AI 関連: `upscale_model`, `denoise_model` (`Option<String>`)
- **カラー化**: `colorize: ColorizeParams` (近モノクロ判定、階調パレット、
  スクリーントーン濃淡変換。final pipeline 専用)
- **Creative LUT**: `creative_lut: CreativeLutSelection` (環境設定で登録した 3D `.cube` の
  ID と適用量。入力色空間変換ではなく、最終的なルックを変える表示用 LUT)
- **ポストフィルタ**: `post_filter: PostFilter` (レトロ系表示エフェクト、色調補正の後に適用)
- **シャープ化**: `smart_sharpen: u8` (0 = OFF, 1..=100。最終表示段スマートシャープの強度。
  final pipeline 専用でサムネイルには反映しない。§2.7 と
  [archive/editing/final-smart-sharpen-plan.md](archive/editing/final-smart-sharpen-plan.md) を参照)

AI 関連フィールドは「ページ / お気に入り / グローバルに保存された希望設定」であり、
実際に走るモデル範囲はアプリ全体設定 `Settings::ai_feature_mode` でさらに制限される。
`Disabled` ではアップスケール / ノイズ除去を実行しない。`Light` ではアップスケールを
`Real-ESR General V3` と `Real-CUGAN 4x` のみに制限し、ノイズ除去は実行しない。
`HighQuality` では全アップスケールモデルとノイズ除去を許可する。モード変更時も
`AdjustParams` 自体は破棄しないため、低負荷モードから高画質へ戻すと保存済みの
モデル指定が再び有効になる。

§1.1051: 高画質は追加モデルの旧 4 本が使える場合だけ確定する。起動時の同期段で
取得した組を先に、検証記録とメタデータが一致した手元の `models_dir()` の組を次に解決し、混ぜない。
旧モデルの SHA-256 は初回とメタデータ変更時だけ起動段で取り、UI は結果を保持する。
初回設定の AI モードは下書きとし、開始まで実設定へ書かない。環境設定・設定取り込みの OK では
未導入の高画質だけを保留し取得画面を開く (他項目は確定)。MCP は要求全体を拒否して取得しない。
保存値が高画質で旧 4 本が欠落・不一致の場合だけ G3 で軽量へ保存し、起動後 1 回知らせる。
読み取り・記録書き込みの失敗による検証未完了は保存値を保ち、この起動中は旧4本を利用不可として次回再検証の通知を1回出す。
この一時的な不変条件の例外では、拡大要求の既存のモデル読込み失敗の扱いを使う。
検証未完了は全てのモード受付で使える扱いとし、取得の案内・画面は出さない。App は取得元や三値の判定を持たず、起動段から渡された受付 bool だけで判定する。
取得完了でモードを自動変更せず、利用者の「高画質にする」で既存のモード変更処理を通す。
`UpscaleSelectionSnapshot` の旧 4 本は、この不変条件と既存の mode 判定を使い、利用可否の別の鍵を足さない。
詳細は [正本](model-bundle-slim-1051-plan.md) §5〜§7。

### 2.1 適用順序

色調そのものは `adjustment.rs::apply_adjustments_fast` で次の順に適用する:

```
Levels (黒点/白点/中間調) → Gamma → Brightness/Contrast → Saturation → Temperature
```

- `temperature == 0` なら u8→u8 LUT で高速処理
- `temperature != 0` なら f32 パイプライン (やや遅い)
- v1.1.0 以降のフルスクリーン通常表示では、source 解像度の edit 結果
  (`edit_result_cache`) に色調補正を掛け、その後に final AI、スマートシャープ
  (`smart_sharpen`、§2.7)、カラー化、Creative LUT、最後に `post_filter::apply` を掛けて
  `final_composite_cache` に格納する。

### 2.2 カラー化

`ColorizeParams` はモノクロ系画像の専用着色設定で、画像補正パネルの「カラー化」タブから編集する。
ページ / お気に入り / グローバル / フォルダ一括適用は他の `AdjustParams` と同じスコープを使う。
カラー化だけを保存・呼び出しできるユーザースロットを 4 個持ち、既存の補正スロット 10 個にも
`AdjustParams` の一部として含まれる。カラー化自体の初期値は OFF。有効化したときは
`MonochromeOnly` が初期選択となる。

方式は `ColorizeMethod::Lut / Ai / LightV6Chroma / LightV6Rgb` (既定 Lut) の 4 つ。
LUT は階調へ色を割り当て、Sana は推定色差を合成、V6 色差は原画の線・濃淡を保って色差を合成、V6 RGB は AI が塗った色と陰影を使い、原画の細い線や文字をできるだけ残す。V6 RGB の 0% ではカラー化前の画像のままとなる。
混ぜ具合 `ai_mix` は Sana・V6 色差が 0〜200%、V6 RGB が 0〜100% (既定 100%)。
RGB の表示・方式切替では保存済みの 100% 超を変更せず、利用者の編集時だけ更新する。
`ai_tags` は Sana 専用の雰囲気・時間帯・光・彩度・配色の 5 項目 (既定はすべて「おまかせ」)。
同じ `ColorizeParams` として個別・標準・補正スロット・カラー化専用スロットへ保存する。方式を切り替えても他方の値を保持する。
近モノクロの適用判定は 4 方式で共通。LUT のパレット・濃さ・トーン変換の設定は AI の推論には使わない。
実判定の `ColorizeApplicability` (適用可否と p95) は summary override または final composite の判定から timing → entry へ渡す。
パネルは現在の key に一致する entry の p95 だけを読み、画素を再走査しない。AllImages / Disabled の p95 は None とする。

AI の入力 `SanaInput` は worker が raw → 消しゴム → 補正レイヤー → 隠蔽加工の edit 結果から一度だけ作る。
入力 kind `LightV6` は BT.601・濃淡補正なし・正方形 512・専用 digest。独立 runner / サービスと専用アドオンを App / UI / 出力経路へ接続済み。
共通入口 `compose_ai` は従来の色差合成と、`compose_rgb` (共有 Pillow BOX 係数による浮動小数縮小と双線形補間でモデルの色・陰影と下地の高周波輝度を合成して細部をできるだけ残す。両軸とも下地がモデル寸法以下なら細部の転写は行わず、モデルが消した線は残らない場合がある。alpha 維持、mix は 100% が上限。§1.1167) を選ぶ。
Sana は BT.709 輝度を上下 0.5% のレベル補正で正規化し、短辺 512 / 長辺 1536 以内を基準に 32 の倍数へ面積縮小する。
色調補正や final AI の後から作り直さず、final AI・保持 cache・PDF 復元にも同じ入力を持ち回る。
最終段ではスマートシャープ後の下地に `compose_ai` で色差または RGB を合成し、alpha を保って Creative LUT → post_filter を通す。
Sana・V6 色差の混ぜ具合 0% は下地の輝度を使った白黒、V6 RGB の 0% は下地と同一になる。色は AI の推定であり、作品の正しい配色の復元を保証しない。

Sana は高画質モード・導入済み追加モデル・DirectML が必要。CPU だけのセッションは作らず、TensorRT 選択中も DirectML を使う。
V6 は軽量・高画質モードで動く。導入済みになってから DisplayProbe の結果を待ち、Ready なら DirectML、Unavailable なら CPU を runner 構築時に固定する。
書き出し lease は操作ごと・モデルごとに最大 1 個。共通 setup が取得・削除の対象モデルを持ち、Running 中の別モデル要求を通知して拒否する。
利用不可・推論失敗は AI 着色なしで終端し、LUT で代用しない。Remote は着色せず、方式・混ぜ具合・タグの保存値を維持する。
表示は NonBlocking、`BakeStage::DisplayAdjust` の書き出し・編集コピー・実体化は worker で Blocking とし、
使えなかったページは既存の完了通知へ「AI 着色なし N 件」を足す。`Edits / Ai` の出力にはカラー化を含めない。
モデルの導入・受付・セッション寿命は [非同期設計](async-architecture.md)、表示の待ち・仕上げ・フェードは
[表示パイプライン §2.3](display-pipeline.md#23-表示テクスチャの優先順位-決定版)、正本と検証状況は [Sana 計画](ai-colorize-1020-plan.md)・[4 方式の拡張計画](ai-colorize-v6-plan.md)。

以下のパレット・濃さ・スクリーントーン濃淡変換は LUT 方式の処理である。

- 標準パレット: `Legacy4Color` / `LegacySkin`。旧疑似カラーフィルタと同じ 256-entry LUT。
- カスタムパレット: 2〜10 個の「RGB 色 + 強さ」制御点。隣接点の平均強度から区間長を求め、
  強度比を通る二次補間で 256-entry LUT を生成する。
- カラー化プリセットの直下に、暗部→明部の入力グレースケールと、現在のパレット・制御点・
  強さ・「元画像の明るさを保持」を反映したカラー化結果を 2 本の階調バーで常時プレビューする。
  画像固有の輝度分布を必要とする「濃さを整える」と、近傍画素を必要とする
  スクリーントーン濃淡変換は 1 次元バーの対象外。
- 元画像の明るさを保持: LUT 色の BT.709 chroma を使い、入力輝度をどの程度再現するかを
  0〜100% で指定する。新規設定の初期値は 100%。旧ポストフィルタから移行した設定は
  見た目を維持するため 0% を明示する。
- 近モノクロ判定: サンプル RGB の主成分軸に 95% 以上の画素が収まるかで判定する。
  単純な RGB 差だけではないため、黒インクから黄ばんだ紙色へ伸びる一方向の色分布も許容する。
  UI の「色味の許容量」は主軸からの距離閾値を調整する。
- 濃さを整える: 着色対象と判定した画像だけについて、輝度ヒストグラムの上下 0.5% 点を
  黒点／白点とする自動レベル補正を行い、元輝度から補正後輝度へ寄せる強度を 0〜100% で指定する。
  初期値は 0%（補正なし）。有効範囲が 16 階調未満のほぼ単色な画像ではノイズ増幅を避けて
  補正しない。`MonochromeOnly` で対象外になったカラー画像には一切適用しない。

処理順は近モノクロ判定 → 濃さを整える → スクリーントーン濃淡変換 → 階調 LUT 着色。
スクリーントーン濃淡変換は補正後の輝度に対して行う。`検出スケール` は長辺 2048px を基準に
0.1〜4.0 を 0.1 刻みで指定し、初期値は 1.0。実際の画素半径は処理画像の長辺に比例させるため、
final AI のアップスケール結果へ処理する場合も、アップスケール前と同じ絵柄上の範囲を狙う。
実効半径は最大 64px に制限する。1px 未満の実効半径は元輝度と半径 1px の結果を補間するため、
0.1 から連続的に弱く掛けられる。周期判定や文字・線画保護の領域マスクは、トーンと線画の
境界だけが未変換の縁として残るため使用しない。復元候補は画像全体へ「変換の強さ」で直接合成する。
`Fast` は50ms級の処理を優先し、実効スケールを最寄り整数へ丸めた縮小平均画像へ3x3平均を1回適用し、
全解像度へ再拡大せず最終着色ループから直接参照する。1px 未満だけは元輝度から連続的に補間する。
`Gaussian` の小数半径は従来どおり floor / ceil の結果を補間するが、隣接半径で第1 box blur が
同一になる組み合わせはその結果を共有し、補間後の画素値を変えずに重複処理を省く。
全方式とも、LUT index 決定後の輝度保持RGBを256段階で事前計算して画素ごとの色空間演算を省く。
丸め前の輝度で毎回計算する旧経路との差は各RGBチャンネル最大1階調。

| 方式 | 処理 |
| --- | --- |
| `Off` | 元画素の輝度をそのまま LUT へ入力 |
| `Fast` / UI「高速」 | 縮小平均 + 低解像度3x3平均。スケールを整数化し、再拡大を省く高速経路 |
| `LocalMean` / UI「弱」 | 指定半径の局所平均を1回適用。網点を軽くなじませる |
| `Gaussian` / UI「強」 | 局所平均を3回重ねてガウス分布を近似。より広く滑らかに濃淡化 |

旧設定の `EdgePreserving` / `MultiScale` は読み込み時に `Gaussian` へ移行する。比較用素材は
`samples/tone-algorithm-comparison/01_source.png` にあり、長辺 2048px、検出スケール 1.0、
変換の強さ 100% で「弱」「強」を切り替えると差を確認できる。

カラー化とトーン変換は大画像で重くなるため、`final_effect_pending` のページ／viewer context
単位 worker で処理する。環境設定の「AI・カラー化の先読み」で指定した前後枚数について、
ページ送りは従来どおり全候補を使う。連結読みでは候補を `fs_vertical_cache_keep_set` との積に絞り、
共有 pool 由来の実テクスチャ使用量が LOW 未満のときだけ worker を起動する。LOW 以上では遠方の投機的生成を
止めるが、厳密可視範囲の前後 1 ユニットに置く準備帯は LOW 水位をバイパスする。準備帯は
texel トリムの退去候補からも除外し、遠方の raw を代わりに落とす。可視ページは表示経路から
従来どおり水位をバイパスして生成する。対象ページは `final_composite_cache` まで 1 枚ずつ背景生成する。
ページ単位の見開きでは、読み順先頭を現在ページとして相方が前方 1 枚目に入る。新規設定の
既定は後方 2 / 前方 3 で、表紙なしの通常見開きなら直前・直後の表示単位を両ページとも対象にできる。
v3.7.0 への更新では旧既定の前方 2 だけを一度 3 へ移行し、保存済みの後方値は変更しない。
LUT 方式の先読み開始時は白黒の provisional texture を
GPU upload せず、完成結果だけを upload するため、完成済みページへの移動では白黒→カラーの
差し替えを挟まない。先読み中の同じページを表示した場合は worker を
cancel / 再起動せず表示用へ昇格し、ページ単位表示では対象 unit が揃うまで直前の表示 unit を
holdover する。カラー化待ちのページは
生画像やサムネイルへフォールバックしない。ページ入場そのものでは完成済み final composite や
進行中 worker を無効化せず、設定変更、AI 結果到着、cache eviction のときだけ不要な背景 worker を
cancel する。`FinalCompositeKey` と items 世代が一致する完了結果だけを採用する。
`--perf-log` の `fs.final_effect_worker` はカラー化判定／適用、前後の補正段、CPU画像準備、
texture登録を分けて記録し、`scripts/analyze_perf.py <log> colorize` で解像度・方式別に集計できる。
先読みを開始しなかった場合は `fs.final_effect_prefetch_blocked` に keep-set 外または LOW 水位超過の
理由と現在 texel 数を記録し、同じ idx・理由は 1 秒に 1 回へ間引く。
GPU上限内の完成 `Arc<ColorImage>` は `egui::ImageData` へ同じ `Arc` を渡し、texture登録前の
全画素cloneを行わない。上限超過時だけ `clamp_for_gpu` の縮小結果を新しい `Arc` にする。
ページ単位表示では holdover を `SpreadDisplayUnit` と同じ粒度で持ち、単ページは 1 枚、見開きは
画面順の左右 2 枚を 1 つの typed state として保持する。新しい見開きの両ページが揃うまでは旧見開き
全体を出し続け、片側だけ先に差し替えない。PDF の Z ズーム再描画などで表示中ページの source が
高解像度版へ差し替わる場合も、差し替え直前の現在表示ユニットを display-only holdover として保持する。
旧世代の live cache は通常どおり無効化し、新 source の final composite が完成した時点で置き換える。
AI 待ちの `complete=false` カラー化結果が先にできた場合も表示可能な final-effect 適用済み
texture として unit の準備完了に使える。同じ unit の source reload が後から起きる場合は、
差し替え直前の unit（この incomplete texture を含む）を次の holdover として保持する。
フォルダ横断の nav lock は raw / thumbnail や
`complete=false` の到着だけでは解放せず、`complete=true` の final composite を待つ。
連結読みでは単一の nav holdover を使わず、keep-set 内のページごとに直前の表示済み
カラー化 texture と items 世代を保持する。PDF の再読込や AI 再合成中もそのページだけは
旧表示を続け、`complete=true` の差し替え先を GPU 登録した後に解放する。AI 着色済みの旧素材は、新素材の着色が Pending の間は保持する
(詳細は [表示パイプライン §2.3](display-pipeline.md#23-表示テクスチャの優先順位-決定版))。ページが keep-set を
外れた場合は raw / final cache と同時に破棄し、表示枚数が多い場合も VRAM 上限を迂回しない。
サムネイル自体には適用しない。

表示側の final-effect gate は、`AllImages`、または `MonochromeOnly` で edit result が実際に
近モノクロと判定されたページをカラー化待ちにする。判定用には主成分軸からの p95 直交残差を
source / 編集世代を含む `EditResultKey` と組にして memo 化し、許容値変更時は同じ要約を再利用する。
producer は既にある `edit_result_cache` だけを読み、編集合成を新規生成しない。色調補正が
非 identity の場合、memo miss、edit result 不在、key 不一致はいずれも白黒露出を避けるため
待機扱いとする。final AI は入力の近モノクロ性を反転させない復元・拡大処理として扱う。
カラー化対象外のカラーページでも Creative LUT が有効なら LUT 未適用フレームを出さないため
待機し、post_filter 単独は同期合成なので待機対象へ加えない。詳細な fallback 契約と 1 frame の計算上限は
[display-pipeline.md §2.3](display-pipeline.md) を参照。

### 2.2.1 Creative 3D LUT

環境設定の「表示 > LUT」で組み込みプリセットまたは `LUT_3D_SIZE` を持つユーザー `.cube` を
管理し、画像補正パネルの「フィルタ」でページごとに選択する。組み込みプリセットは
「ウォームフィルム」「クールフェード」「シネマティック (Teal & Orange)」「ヴィンテージ」
「モノクロフィルム」の 5 種類で、既存ユーザーの Settings にも `sanitize` 時に安定 UUID で
自動追加する。17³ table をアプリ内で生成するため外部ファイルへ依存せず、登録解除はできない。

ユーザー LUT の登録情報は表示名・UUID・登録元ファイルのパスを Settings に保存し、検証済みの
ファイル本体を `<data_dir>/luts/<UUID>.cube` へコピーする。通常版では
`%APPDATA%/mimageviewer/luts`、portable / `--data-dir` では各データディレクトリ配下になる。
実行時は管理コピーを優先して読み込むため、登録後に元ファイルを移動・削除しても利用できる。
旧バージョンが外部パスだけを保存した登録は `creative-lut-managed-copy` worker が管理コピーへ
移行する。組み込み table の生成、ユーザーファイルの読み込みと parse は
`creative-lut-loader` worker で行い、UI thread では完成済みの immutable table だけを参照する。
ユーザー LUT の初期表示名はファイル stem を使う。
DaVinci Resolve が複数ファイルへ同じ `TITLE "Generated by Resolve"` を書くケースがあるため、
`.cube` 内の TITLE は初期表示名に使わない。旧 importer が保存したこの汎用名は Settings の
`sanitize` 時にファイル stem へ自動修復し、ユーザーが変更した表示名は維持する。

環境設定での新規登録は `creative-lut-import` worker がサイズ上限確認、UTF-8 / 3D LUT parse、
管理コピーの作成を同じ処理内で行う。環境設定の一時 Settings とファイル所有権は
`CreativeLutTransaction` がまとめて管理し、キャンセルではその画面で作成した管理コピーを削除、
OK では新規コピーを確定して登録解除分だけを削除する。登録解除は元ファイルを削除しない。

LUT はカラー化の後、既存ポストフィルタの前に適用し、元画素との混合量を 0〜100% で指定できる。
サムネイルには反映しない。これは Log / HLG などを表示色へ変換する入力 LUT ではなく、すでに
通常表示できる画像へルックを加える Creative LUT 専用である。1D LUT は登録時に拒否する。
静止画・動画の選択 popup は最大 420 pt 高とし、多数の LUT をスクロール選択できる。静止画の
補正パネルはアプリの Light / Dark 設定にかかわらず暗色固定なので、ComboBox の popup style と
内部 widget にも暗色 Visuals を明示的に適用する。

旧 JSON の `post_filter = pseudo_color4` / `pseudo_color_skin` は読み込み時に
`ColorizeParams` へ変換し、旧挙動維持のため移行時だけ `AllImages` にする。旧キーマップ名と
ゲームパッドリング入口は互換エイリアスとして新しい標準カラー化へルーティングする。

### 2.3 ポストフィルタ (PostFilter enum)

レトロ系 (CRT ブラウン管風・機種別減色・複合) と写真系 (カラーグレーディング・アナログ・絵画風・実用)、
を扱う表示エフェクト。疑似カラーは専用カラー化へ移動した:

| グループ | バリアント | 内容 |
| --- | --- | --- |
| 基本 | `None` | フィルタなし (LINEAR サンプラー、デフォルト) |
| 基本 | `Nearest` | ピクセル補完なし (NEAREST サンプラーのみ、CPU 変換は clone) |
| 基本 | `UpscaleSharp` | 拡大時だけ NIS。等倍は元 texture、縮小は Lanczos3。CPU 変換は clone |
| 基本 | `UpscaleAnime` | 拡大時だけ Anime4K。等倍は元 texture、縮小は Lanczos3。CPU 変換は clone |
| 基本 | `UpscalePixelArt` | 拡大時だけ pixel-AA。等倍は元 texture、縮小は Lanczos3。CPU 変換は clone |
| CRT | `CrtSimple` | sin² スキャンライン + RGB アパーチャマスク + 微 glow |
| CRT | `CrtFull` | CrtSimple + 樽型歪み + 強 phosphor glow |
| CRT | `CrtArcade` | 太スキャンライン + 濃マスク + 高輝度 |
| 減色 (色数昇順) | `Dither1bit` | 2 階調 Bayer ディザ |
| 減色 | `GameBoy` | 緑系 4 階調 (固定) |
| 減色 | `Pc98` | PC-98 アナログモード (適応 16 色、`palette_gen::generate` で median cut) |
| 減色 | `GameGear` | ゲームギア (12bit → 32 色適応) |
| 減色 | `Famicom` | NES 固定 ~52 色ハードパレット |
| 減色 | `MegaDrive` | メガドライブ (9bit → 61 色適応、3bit/ch の階段階調) |
| 減色 | `Msx2Plus` | MSX2+ SCREEN 8 (256 色固定 GRB 3:3:2) |
| 減色 | `Sfc` | スーパーファミコン (15bit → 256 色適応) |
| 複合 | `ComboFamicomCrt` | Famicom 固定 + CRT Simple |
| 複合 | `ComboPc98Crt` | PC-98 適応 + CRT Simple |
| 複合 | `ComboMsx2PlusCrt` | MSX2+ 固定 + CRT Simple |
| 複合 | `ComboMegaDriveCrt` | メガドライブ適応 + CRT Simple |
| 複合 | `ComboSfcCrt` | スーパーファミコン適応 + CRT Simple |
| カラーグレーディング | `Sepia` | 古写真風の暖色モノクロ (Microsoft 係数マトリクス) |
| カラーグレーディング | `MonoNeutral` / `MonoCool` / `MonoWarm` | ITU-R BT.601 輝度モノクロ、冷/暖ティント版 |
| カラーグレーディング | `WarmTone` / `CoolTone` | 全体 +R/-B、-R/+B の温度補正 |
| カラーグレーディング | `TealOrange` | 影=青緑 / ハイライト=橙、シネマ調 + 彩度 +12% |
| カラーグレーディング | `KodakPortra` | 落ち着いた彩度 + 肌色 tweak + lift 5 のフィルム調 |
| カラーグレーディング | `FujiVelvia` | 青緑チャンネルゲイン + S 字 + 彩度 +35% |
| カラーグレーディング | `BleachBypass` | 彩度 -55% + S 字 0.55 の銀残しシネマ調 |
| カラーグレーディング | `CrossProcess` | 影=青緑 / ハイライト=黄、彩度 +25% |
| カラーグレーディング | `Vintage` | lift + 赤寄りシャドウ + 黄色ハイライト + 彩度 -20% |
| アナログ | `FilmGrain` | 暗部強めの粒状ノイズ (wang-hash 由来の決定論ノイズ) |
| アナログ | `Vignette` | 対角正規化距離^2 で周辺を最大 -45% 減光 |
| アナログ | `LightLeak` | 左上から対角減衰、暖色 (240,150,80) の Screen ブレンド |
| アナログ | `SoftFocus` | 明部抽出 + 分離可能ボックスブラー 11-tap + Screen blend |
| 絵画風 | `Halftone` | 6×6 セルの輝度平均 + 距離判定ドット、2 階調グレー |
| 絵画風 | `OilPaint` | 7×7 Kuwahara フィルタ (4 象限の輝度分散最小領域の平均色) |
| 絵画風 | `Sketch` | Sobel 3×3 + 強度反転グレー |
| 実用 | `Sharpen` | 5-tap 分離可能ブラーのアンシャープマスク (amount 0.6) |

**複合プリセットの方針**: **非液晶機種 (CRT TV / モニタ接続が標準)** とブラウン管フィルタを
セットにして、実機の視聴体験に近づける。GameBoy / ゲームギアは LCD なので CRT 合成は除外。

**写真系の alpha 保持**: 全フィルタが元ピクセルの alpha を `from_rgba_unmultiplied` で伝播する。
透過 PNG / WebP / GIF を通しても透過部分が不透明化しない。CRT 系は bilinear で alpha も補間
(`BilinearYCtx::sample_rgba`)、減色系・写真系は元ピクセルから単純継承。

### 標準カラー化LUTの設計方針 (`post_filter::pseudocolor`)

モノクロ漫画ビューア「マンガミーヤ」で使われていた **GiCoCu (AviSynth + GIMP トーンカーブ)
由来の「疑似四色刷り」** を再現したもの。元データは GIMP `.cur` カーブファイル (5ch ×
制御点形式) で、合成 (value) カーブを先に適用してから R/G/B カーブを当てる。実装では
**輝度 (0..255) → RGB の最終 256-entry LUT** にオフラインで畳み込んだ定数 (`C4_*` / `SKIN_*`)
を持ち、ピクセル輝度 (`pixel_lum_f32`) を index に LUT を引くだけ (`#[rustfmt::skip]` の固定表)。

- `Legacy4Color` = `4color4.cur` (影=青 / 明部=橙のクアッドトーン)
- `LegacySkin` = `c4.cur` (中間〜明部を肌色寄りの暖色に着色)
- 専用カラー化は既定で近モノクロ画像だけへ適用する。「すべての画像」を選ぶと従来どおり
  カラー入力も輝度化して duotone 的に着色する。
- 退行ガード: `post_filter::tests::pseudocolor_maps_known_gray_values` が代表点の RGB を固定
  (LUT 破損・取り違えの検知用。下記「忠実度」のとおり GiCoCu 厳密出力との一致は主張しない)。

#### どの `.cur` が「正」か (新形式に寄せない理由)

当時のコミュニティ運用では、**「疑似四色刷り "旧形式" アルファ補正付き.cur」を `4color4.cur`
にリネームして使う**のが定番だった (MangaMeeya スレ)。
**"新形式" / "新形式アルファ" は無色化・フリーズの不具合が報告され避けられていた**版である。
したがって本実装の `Legacy4Color` = `4color4.cur` (= 旧形式アルファ補正付きのリネーム) が
**再現の正**であり、"新形式" の数値に寄せる修正は再現性をむしろ損なう。レビューで「新形式に
合わせるべき / 別形式と値が違う」という指摘が来ても、上記理由で**意図的に旧形式を採用**している。

#### 忠実度 — 「制御点に忠実な再現 (近似)」

LUT は元 `.cur` の制御点を **Catmull-Rom 補間**して 256-entry 化したもの。GiCoCu 本体や
GIMP の厳密なカーブ補間とは数レベル差が出うる (= 制御点には忠実だが補間は近似)。**byte-exact な
一致は設計目標ではない**。完全一致を狙う場合は GiCoCu / `ColorCurveOp` の補間アルゴリズムを
移植して再生成する必要があるが、視覚差は小さく現状は近似で運用する。

#### 出所と再生成 (provenance / 監査)

LUT 生成スクリプトと元 `.cur` は `dist/manga_pseudocolor/` にあるが **git 管理外**なので、
クリーン checkout から監査・再生成できるよう、元 `.cur` の制御点と出所を以下に転記する。

- **取得元 (GitHub、いずれも `# GIMP Curves File` の旧形式・公開ソース)**:
  - `4color4.cur` … `nalltama/RAIV` の `cur/4color4.cur` (GitHub 上 564B / LF。原本の
    旧形式アルファ補正付きは ~570B / CRLF = 改行差のみで同一)。
    再構成コピー sha256 `58e84a95ed1994a792208073fa33c1c1179e0dea7bf0b2efd7fa4971c4cee52b`。
  - `c4.cur` … `umjammer/vavi-image-sandbox` の `src/test/resources/c4.cur`。
    再構成コピー sha256 `00082a9fd873d820be3e4b8900c48f44a13b7a1917ef781e8eed8a65a26ccb1f`。
- **`4color4.cur` の制御点** (5 行 = value / R / G / B / alpha、`-1 -1` は未使用点):

  ```
  # GIMP Curves File
  0 0 -1 -1 31 11 -1 -1 63 37 -1 -1 95 80 -1 -1 127 129 -1 -1 159 179 -1 -1 191 222 -1 -1 223 246 -1 -1 255 255
  0 0 -1 -1 31 33 -1 -1 63 55 -1 -1 95 40 -1 -1 127 79 -1 -1 159 160 -1 -1 191 193 -1 -1 223 225 -1 -1 255 255
  0 0 -1 -1 31 65 -1 -1 63 57 -1 -1 95 86 -1 -1 127 114 -1 -1 159 99 -1 -1 191 114 -1 -1 223 181 -1 -1 255 255
  0 0 -1 -1 31 61 -1 -1 63 138 -1 -1 95 118 -1 -1 127 109 -1 -1 159 64 -1 -1 191 38 -1 -1 223 117 -1 -1 255 255
  0 0 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 255 255
  ```

- **`c4.cur` の制御点**:

  ```
  # GIMP Curves File
  0 0 -1 -1 -1 -1 47 11 60 18 -1 -1 98 54 -1 -1 132 101 -1 -1 -1 -1 -1 -1 185 151 212 180 -1 -1 247 222 255 255
  0 0 16 15 -1 -1 -1 -1 68 65 -1 -1 102 125 121 216 132 247 -1 -1 157 255 183 255 -1 -1 -1 -1 223 255 -1 -1 255 255
  0 0 16 18 33 33 -1 -1 63 64 -1 -1 93 91 109 103 125 140 140 163 155 180 173 202 201 229 214 238 231 248 245 253 255 255
  0 0 19 26 33 42 53 62 -1 -1 74 72 95 95 119 119 -1 -1 137 138 155 156 175 177 195 206 -1 -1 217 227 234 241 255 255
  0 0 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 -1 255 255
  ```

- **再生成手順**: 上記制御点を value→R/G/B の順に Catmull-Rom 補間 (端点は複製) して
  gray(0..255)→RGB の 256-entry LUT を作り、`mod pseudocolor` の `C4_*` / `SKIN_*` に焼く。
  `dist/manga_pseudocolor/gen_rust_lut.py` (+ `analyze_cur.py`) がこの処理を行う。
- **ライセンス的位置づけ**: `.cur` は数値カーブデータ (制御点の羅列) で著作物性は低い。出所は
  上記公開リポジトリ。テスト/検証に使ったモノクロ原画はリポジトリには含めない。

### 減色の分類: 固定 vs 適応

- **固定パレット** (GameBoy/Famicom/MSX2+/Dither1bit): ハードウェア仕様で定義された色セットをそのまま使う。
  実機の挙動を再現するが、パレットに無い色味 (例: NES の肌色) は画像によって大きく変化する。
- **適応パレット** (PC-98/ゲームギア/メガドライブ/SFC): 実機では各ゲームが画像に合わせて色を選んで
  いた機種。median cut で画像から最適な N 色を抽出し、ハードウェアの bit 深度に
  `quantize_channel_bits` で丸める。`palette_gen::generate` がサンプル 50k 制限で median cut を行う。

### CRT 系の設計方針

**明るさ均等化**: 3 プリセットとも `brightness_boost = 1 / (scan_atten × mask_atten)` を
適用し、フィルタなしとほぼ同じ輝度になるよう補正。スキャンライン・マスクの輝度低下を
ブーストで相殺する (実機 CRT のビーム出力と同等の考え方)。CrtArcade のみ +10% で高輝度に。

**パターンの滑らかさ**: sin² falloff のスキャンライン + sin² 分布の RGB アパーチャ +
bilinear 補間ソースサンプリング + 水平ブラー (h_blur) で、「硬い矩形ピクセル」ではなく
アナログ CRT 特有の「柔らかく滲む phosphor ドット」感を出す。

**出力解像度**: 適応アップスケール (長辺 1024px 以下 → 4x / 2048px 以下 → 2x / 超 → 1x)、
出力長辺 4096px ハードキャップ。減色系はソース解像度を維持。

### サンプラー選択

- `PostFilter::Nearest` のみ `TextureOptions::NEAREST` でアップロード
- その他 (CRT/減色/複合を含む静止画) は linear + linear mipmap でアップロード。縮小時のモアレを防ぎ、CRT の phosphor
  感を出すため。NEAREST だと CRT 結果を画面スケールに合わせる際に周期的黒線が出る。
- `PostFilter::UpscaleSharp` / `UpscaleAnime` / `UpscalePixelArt` は CPU post-filter では加工せず、
  最終 paint の物理倍率が 1.0 を超えるときだけ、それぞれ GPU の NIS / Anime4K / pixel-AA branch へ
  入る。1.0 以下の sampler / Lanczos3 縮小は標準と同じ。

**設定 DB のダウングレード互換**: `Settings::global_preset` と 10 個の `preset_slots` を保存するとき、
`UpscaleSharp` / `UpscaleAnime` / `UpscalePixelArt` はそれぞれ専用 bool carrier へ退避し、
旧版が読む `PostFilter` field には `None` を書く。
現行版は読み込み後の sanitize で carrier から復元する。`adjustment.db`、sidecar、metadata transfer は
行単位の JSON なのでこの全体保護 stash の対象外であり、未知 variant を旧版が開くとその 1 件だけが落ちる。

**縮小表示と旧設定の互換**: 手動回避策だった `Downscale2x` / `Downscale4x` は撤去済みで、
保存済み設定に含まれる場合は `PostFilter::None` として読み込む。通常静止画の縮小は最終合成後の
level 0 を表示サイズへ Lanczos3 で直接リサンプルする。フィルタタブの全表示共通設定
「縮小時のなめらかさ」は 0〜100%・10% 刻み（既定 0%）で、Lanczos3 の支持幅を blur
1.00〜1.30 の範囲だけで調整する。値を変えると viewer context の Lanczos 出力 cache は
無効化するが、補正・AI・サムネイル cache や source texture の再 upload は行わない。
v2.10.0 の `image_mipmap_moire_reduction_enabled` / `image_mipmap_lod_bias` は読込時に無視する。
mip chain generator は wipe/diff 比較と 360 度パノラマのために残す。実装詳細は
[dot-by-dot-and-downscale-plan.md](dot-by-dot-and-downscale-plan.md) を参照。

**並列化**: `rayon::par_chunks_mut` で行単位に並列処理。4K 画像でも 4080ms 程度。

### 2.4 カラー化・Creative LUT・ポストフィルタの一時バイパス

消しゴム / 隠蔽加工 / 分析モード中は `App::post_filter_bypassed: bool` が `true` になり、
final composite の `params_hash` から `colorize` / `creative_lut` / `post_filter` を外す。
モード解除時に false に戻し、
該当 idx の final pipeline cache だけをクリアして最終表示エフェクト適用状態で再生成させる。
これは編集時の見やすさだけの切替なので、source 解像度の edit cache や
`input_generation` は進めない。

- **消しゴム**: 減色プリセット (GameBoy 4 色など) が有効だと境界が潰れてマスクを精密に塗れないため
  編集表示だけカラー化・Creative LUT・post-filter を外す。MI-GAN の preview / apply / auto-apply /
  ensure-result 入力も source 解像度の edit pipeline から取り、post-filter や final AI の
  解像度変更には引きずられない。
- **分析**: ヒストグラムは `fs_cache` の生ピクセルから計算されるため、表示だけを生に揃える

`AdjustParams` には:
- `is_identity()` = 色調 identity **かつ** カラー化無効 **かつ**
  Creative LUT 無効 **かつ** `post_filter == None` **かつ** `smart_sharpen == 0`
- `is_color_identity()` = 色調 identity のみ (バイパス中の早期 return 判定用)

### 2.5 元画像プレビュー

元画像表示に割り当てた修飾キー (既定は右 Ctrl) を押している間だけ、補正 / ポストフィルタ / AI アップスケール・デノイズ /
消しゴム補完結果 / 隠蔽加工を表示選択から外し、元画像を一時表示する。これは「比較用の描画 override」
であり、`edit_result_cache` / final pipeline cache の無効化、DB 書き換え、AI ジョブの停止は
行わない。この操作は操作カスタマイズで変更または無効化できる。表示元は常に raw 専用の `fs_cache` で、消しゴム補完済みページでも
`erase_base_cache` は参照しない。

### 2.6 Auto モード

- **Auto**: ヒストグラムの 0.5/99.5 パーセンタイルでレベル補正
- **MangaCleanup**: 紙/インク検出 → グレースケール → S 字カーブ → γ=0.85 → コントラスト ≥15

### 2.7 最終表示段スマートシャープ (`smart_sharpen`、v1.3.0)

設計の出所は [archive/editing/final-smart-sharpen-plan.md](archive/editing/final-smart-sharpen-plan.md)。

- **UI**: 補正パネルのポストフィルタの上に `シャープ化 0..=100` の 1 本スライダー。
  詳細パラメータ (半径 / 輪郭しきい値 / ハロー抑制) は出さない。
- **内部マッピング**: `adjustment::smart_sharpen_params_for_strength` が強度から
  `local_adjust_core::SmartSharpenParams` を生成 (アンカー 0/25/50/75/100 の線形補間。
  100 = amount 2.0 / 半径 3.0 = 計算式の clamp 上限。当初は 30/60/100 配置で最大
  amount 1.25 だったが控えめだったため、未リリースのうちに上へ拡張した。
  目安: 25 弱め / 50 標準 / 75 強め / 100 最大)。
  本体は `local_adjust_core::apply_smart_sharpen_rgba` (補正レイヤーの
  `LocalEffect::SmartSharpen` と同じ計算式、rayon 行並列、radius は 3.0 に clamp)。
- **AI アップスケール実行時のスキップ (固定動作、設定なし)**:
  アップスケールモデルの出力は既に輪郭強調済みのことが多く、二重シャープで見た目が
  悪化しやすいため、アップスケール出力には**常に掛けない**。パネルにはサイズ上限の
  無効表示と同じ形式で「（AI アップスケール実行時は適用されません）」の注記を出す。
  当初はチェックボックス (`smart_sharpen_skip_after_ai`、既定 ON) で切替可能にして
  いたが、「強度 0 のとき意味を持たないフラグが個別設定 (補バッジ / DB 行) として
  残る」問題が、保存時正規化 (チェックが勝手に戻る) とも disabled 化 (操作不能) とも
  UX が両立せず、固定動作に変更した (2026-06-10 ユーザー判断。AI 後に追いシャープ
  したい要望が出たら別途検討)。判定は
  「設定が AI ON か」ではなく **合成ベースが upscaler 経由の AI 結果か**。
  `final_ai_cache` / retained entry の `used_upscale` を参照するため、render-to-target で
  出力サイズが入力と同じになった場合も正しくスキップできる。したがって:
  - デノイズのみの AI 結果 (サイズ不変) には通常どおり掛かる
  - サイズ上限 (`ai_upscale_size_limit`、長辺 x 短辺) で AI がスキップされた
    ページにも掛かる
  - final composite の AI 未完了中の暫定合成 (complete=false、非 AI 画像) には掛かり、AI 完了時の
    再合成で外れる (= complete フラグの再合成機構にそのまま乗る)
  - legacy の `apply_sync_adjustment` / `adjustment_cache` 経路にはスマートシャープを
    焼き込まない。final composite 完了までの暫定表示用 cache に upscaler 実行有無の
    判定を持ち込まず、final composite 側だけで適用する
- **適用位置**: final pipeline の
  `色調補正 → final AI → スマートシャープ → カラー化 → Creative LUT → post_filter`。
  AI 入力には掛けないので、強度変更で final AI は再実行されない
  (`hash_adjust_final_params` には乗るが `hash_adjust_color_ai_params` には乗せない)。
  単ページ書き換え経路 (スライダー / T キーのポストフィルタ循環 / スロット適用 /
  見開き L/R コピー) は `App::clear_caches_for_param_change(idx, old, new)` で差分を
  分類し、「final 専用項目 (post_filter / smart_sharpen) だけの変更」なら
  `clear_final_stage_only_caches` で `final_ai_cache` / pending を保持する (§4 の表参照)。
  bulk 系 (全画像に適用 / 標準にする / お気に入り標準) は従来どおり
  `clear_all_color_caches` で final AI ごと全クリアされる (既知の過剰クリア。
  ワンショット操作なので許容)。
- **サムネ無効化の色調 gate**: `set_page_params` / `clear_page_params` は
  `color_settings_eq` (brightness..midtone + auto_mode) が変わるときだけ
  `thumb_adjust_tex` を落とす。ページ個別スライダードラッグ release は
  `thumb_adjust_drag_color_dirty` (ドラッグ中に色調が動いたときだけ立つ) で
  対象ページキーと参照元を共有するセルだけを失効させる。
  シャープ化 / post_filter のみの変更・ドラッグではサムネ補正を再生成しない。
- **サムネイル非反映**: `is_color_identity()` には参加しないため、`thumb_adjust_tex` の
  生成判定・内容に影響しない。
- **post_filter バイパス (消しゴム / 隠蔽 / 分析) 中も final composite では適用したまま**
  (色調補正と同じ扱い)。legacy `adjustment_cache` には焼き込まず、消しゴム / MI-GAN /
  補正レイヤーの入力は source 解像度の edit pipeline から取るので、シャープ結果が
  編集系の入力へ混入することはない。
- **キャプチャ (Ctrl+S / カメラボタン)**: `prepare_capture_pixel_job` が final composite pixels を取得して
  `capture::run_pixel_job` へ渡すため、表示どおりに反映される。capture worker は
  AdjustParams / AI / final filter を再実行せず、出力専用の conceal / crop / rotation のみを扱う。
- **Ctrl+E / 編集を反映した画像をコピー**: source と編集 snapshot を worker で再合成し、
  選択した段が `DisplayAdjust` のときに共通 compositor がスマートシャープを適用する。
  表示 cache は使わない。既存の「画像をクリップボードにコピー」は向きと回転のみのまま。
- **alpha**: unmultiplied RGBA に展開して RGB のみ強調 → 再 premultiply。透明部に
  hidden RGB を作らない (`adjustment::apply_final_smart_sharpen`)。
- **360 パノラマ settle**: settle 再レンダリングはシャープ化を再現しないため、
  `smart_sharpen != 0` のページは post_filter と同様 settle Disabled。

---

## 3. キャッシュ構造 (フルスクリーン時)

§1.1073 段2: `SelectSlot` の要求は App 共通 `UpscaleSelectionOwner` の Ready な
`Arc<UpscaleSelectionSnapshot>` を受付で取り、要求に関係する規則とモデル利用可否の
`selection_digest` を `AiSizeLimitKey` と同じ層に持つ。表示の color/AI hash、通常の保持、
PDF の FinalAi 保持、実体化 fingerprint、Remote native cache、Remote 完了時 identity が
同じ写しの値を使う。`None` / `Auto` / 同梱モデルは digest を足さず、既存の hash 列を保つ。
準備中は final AI key を作らず、表示合成も暫定のままとする。
PDF の選択寸法はラスタの native、ベクターは元のポイント値から 300 dpi 相当で求める。
`PageDimsCache` と保持メタデータにその寸法を残し、丸め済みの catalog layout や表示ラスタから復元しない。

| キャッシュ | 型 | 内容 |
| --- | --- | --- |
| `fs_cache` | `HashMap<idx, FsCacheEntry>` | 生デコード結果。Static / Animated / Failed |
| `erase_result_cache` | `HashMap<EraseResultKey, EraseResultCacheEntry>` | 消しゴム MI-GAN 確定結果。`idx + input_generation + erase_mask_generation` で識別 |
| `local_adjust_cache` | `HashMap<LocalAdjustResultKey, LocalAdjustCacheEntry>` | 補正レイヤー合成画素と任意のtexture。`idx + input_generation + erase_mask_generation + local_adjust_generation` で識別 |
| `conceal_cache` | `HashMap<idx, ConcealCacheEntry>` | 隠蔽加工合成画素と任意のtexture。現在の隠蔽世代を照合する |
| `edit_result_cache` | `HashMap<EditResultKey, EditResultEntry>` | `raw -> erase -> local_adjust -> conceal` の source 解像度 edit 結果。AdjustParams / AI / post_filter / crop は含めない |
| `final_ai_cache` | `HashMap<FinalAiKey, FinalAiEntry>` | 色調補正後の edit 結果へ AI アップスケール / デノイズを適用した結果。`FinalAiEntry` は `pixels` と smart sharpen 判定用の `used_upscale` を持つ |
| `retained_final_ai_cache` | `HashMap<RetainedFinalAiKey, RetainedFinalAiEntry>` | fullscreen session をまたいで保持する final AI entry。`metadata_cache_key(idx) + edit_size + color_ai_hash + bg` で識別し、PDF retained page cache と合算した枚数 / MiB の LRU で退去。PDF display job は session close / keep-set eviction 時に最大 1 件だけ retained store 目的で完走を許可できる |
| PDF retained page cache | `HashMap<item_key, Raster \| FinalAi>` | PDF ページ専用の保持スロット。PDF レンダリング後は `Raster`、final AI 完了後は同じスロットを `FinalAi` に昇格するため、同一ページのラスタ結果とAI結果を二重保持しない。`FinalAi` は `pixels` と `used_upscale` を保持する。容量は `retained_final_ai_cache` と同じ設定枠に合算する。`FinalAi` hit 時は raw PDF レンダリングを待たずに final composite を直接復元できる |
| `final_composite_cache` | `HashMap<FinalCompositeKey, FinalCompositeEntry>` | edit 結果に AdjustParams の色調、final AI、スマートシャープ、カラー化、Creative LUT、post_filter を適用した通常表示用テクスチャ |
| Sana のメモリ結果 | サービス共有の 64 件 LRU | `AiColorizeKey` → モデル寸法の RGB 結果。viewer context や表示の世代には属さない |
| Sana のディスク結果 | `<data_dir>/cache/ai-colorize/` の可逆 WebP、上限 1 GiB | メモリと同じ内容アドレス。読み書き・容量退去・全削除は worker I/O と共通 mutex で直列化 |

AI 着色の推論結果の鍵は `sampler ID + model ID + 5 タグ + SanaInput の寸法と輝度の digest`。
混ぜ具合・色調補正・拡大モデル・post_filter・受付 revision は含まないため、これらが変わっても推論結果を再利用できる。
表示の `FinalCompositeKey` は従来の条件に加え、方式が AI の場合だけ利用可否 `(kind, revision)` を含む。
SanaInput を持たない final AI を AI 方式で再利用しないよう、final AI の色調/AI ハッシュには AI 方式の入力保持ビットを含める
(カラー化の入切によらず方式が Ai の間は立てる)。タグ・混ぜ具合はこの final AI ハッシュには含めない。
`FinalCompositeEntry.complete` は AI 着色以外の完成、`EntryAiColorize` は着色の終端を別に表す。
Pending は ticket と色差合成前の base を持ち、仕上げは base から Creative LUT・post_filter まで作り直すので、
edit / final AI cache の退去に依存しない。画素出力・注釈下地・3D 写真の入力は `complete && 着色が終端` を必要とする。

着色失敗の通知済み状態は `EntryAiColorize::Failed { reason, notified }` の `Cell<bool>` が持つ。
先読み中に失敗した項目や最初から Failed として採用した項目も、所有 context の表示単位に入ったときに一度通知する。
通知前に現在の補正キー・カラー化有効・AI 方式・バイパスなしを照合し、遷移直後・final effect の採用後・表示時は同じ通知関数を通す。
`poll_final_effects` もキャッシュへの採用後にこの関数を呼び、先読みとして起動したかどうかで通知を判定しない。
既存のキャッシュ走査でも表示単位の未通知 Failed を観測し、連結読みの非アンカーや完成済み注釈の再利用で promote を通らないページを含める。処理開始・昇格の対象は変えない。
通知済みの値は編集準備の snapshot 往復でも保持し、同じ項目の継続表示・再表示で重複させない。
別 context のキャッシュ項目とは独立し、退去後に新しく作った項目は再通知してよい。サービスの失敗記録と再試行の条件は変更しない (§1.1057)。

描画時 ([display-pipeline.md](display-pipeline.md) を参照) は:

```
final_composite_cache > edit_result_cache > fs_cache
```

が通常表示の基本。erase / local_adjust / conceal の編集中だけ、各 UI が source 解像度の
プレビュー (`erase_preview_cache`, `local_adjust_cache`, `conceal_cache` など) を
一時的に表示する。
隠蔽加工のプレビュー合成は `current_conceal_source_pixels` で
`local_adjust > erase_result > fs_cache` を毎回解決する。
`conceal_base_cache` は隠蔽モード入場時ソースの退避で、編集中ページの現行ソースを
一時的に取得できない場合のフォールバックとしてだけ使う。AI アップスケール完了などで
final 表示解像度が変わっても、source 解像度の edit cache とマスク寸法は変えない。

### 保存済み編集が届くまでの変更受付 (§1.1367)

タグ検索の worker は一覧と保存済み編集をまとめて準備する。受取時に書き込み世代が古ければ
既存の非同期読み直しに渡す。仮の場所を持つ一覧へ編集が渡されなかった場合も、行の正確なキーで読み直す。
`page_edit_snapshot.is_none() && page_edit_reconcile_pending.is_some()` の間 (Failed の再試行待ちを含む) は、
表示中 context の保存済み値がまだ無い。`admit_saved_page_edits` を共通の受付判定とし、
切り取りの開始・保存、補正の変更・解除・スライダー・スロット・標準への反映・一括操作、
編集内容のコピー／貼り付けを断る。ページの補正の Undo／Redo は履歴を取り出す前に判定する。
判定は、表示中の値から新しい値を作る操作の入口に置く。完成した値を受け取る書き込み
(`set_favorite_default`・`clear_favorite_default`・`copy_params_to_global`・ドラッグ終了時の
`set_page_params_for_target`) には置かない。お気に入りの削除・リモートからの標準の変更・
終わったドラッグの値を落とさないため。
始まっているドラッグ (補正のスライダー・切り取りの枠) は、読み込んだ値から始まった完成した値なので、待ちの間でも確定して保存する。
一括編集の判定は、今 mount 中のウィンドウではなく、編集を始めたウィンドウ (`owner_context_id`) の値で行う。
ゲームパッドのピッカーは待ちの間も開ける (★・表示方向は使える)。「表示エフェクト」「AI」の行は、選択を変える前に断り、
保存した値が届いた時に、まだ変えていない行を読み直す (`refresh_open_picker_adjustment_values`)。
補正スロット・カラー化スロットへの保存も、「このページ」の値を使う時は断る。
表示トリムは、1 辺を変えてもページの値全体を保存するので、同じ判定で断る。編集の入口はツールバーのボタンと
左パネルのタブの 2 つなので、ボタンで開く時 (`apply_view_trim_mode_toggle`) に加えて、両方が通る
`draw_view_trim_controls` の値の確定前にも置く。開いたまま読み直しが始まった時も後者が受ける。
パネルは毎フレーム今の値から作り直すので、読み直しの後は、開いた時の値ではなく読み直した値が土台になる。
元画像を待っている自動検出は、読み直しが始まったら取り消す。閉じる操作は断らない。
キー・リング・右クリック・外部操作に表示トリムを変える入口は無く、リモートは本全体の設定だけを書く。
案内は「保存した編集を読み込んでいます。終わってから編集してください」とし、スライダー入力の
繰り返しで同じ通知を毎フレーム作り直さない。新しい待機フラグや回復処理は持たない。
表示・移動・★・タグ・回転は継続でき、他の context の受付には影響させない (K1・K4)。
既存の非同期読み直しが受理した後は、保存済みの値を起点に通常の編集へ進む。

### 3.1 edit pipeline の適用タイミング

`App::ensure_edit_result_pixels(ctx, idx)` が必要に応じて以下を lazy に解決し、
`edit_result_cache` に載せる:

1. `fs_cache` の raw pixels
2. 消しゴムマスクがあれば `erase_result_cache`
3. 補正レイヤーがあれば `local_adjust_cache`
4. 隠蔽マスク / プレビューがあれば `conceal_cache`

この段階では色調補正 / final AI / スマートシャープ / カラー化 / Creative LUT /
post_filter を一切適用しない。色調スライダーの
drag 中でも `edit_result_cache` は再利用されるため、マスクやブラシ stroke の重い再計算が走らない。

local / conceal の DB load、decode、raster、compose は非同期境界である。
`assemble_edit_result_pixels` は必要な materialization を起動するが、UI thread では待たない。
active local の現在世代 pixels、または必要な conceal result がまだ無ければ `None` を返し、
未完成の入力から `edit_result_cache` を作らない。`ensure_final_composite_texture` も edit result の
`None` をそのまま伝播し、不完全な final assembly を開始しない。

**次unitの編集準備とCPU-only段cache（§28段階B、2026-10-28〜29、実装済み・検証結果は別記）**

ON／pagedの現unit提示後、Nextの局所補正・隠蔽・final・注釈を同じkeyの一つのworkerで準備する。
入力が完成eraseならMI-GAN／黒背景合成を再適用せず、after-AIは結果の`used_upscale`で後段を解く。
注釈はclamp前のfinal正本を下地にし、finalと注釈それぞれをTriangle clampする。
全照合後に段・edit・final・対応comicを一括公開し、final正本と`comic_cache.base`は同じArcを持つ。
font不足・空docのcold読取りも正常結果であり、`comic_docs`の欠けているkeyへだけ採用する。
既存doc／finalをfont不足だけで上書き・削除せず、画像なし結果は予約を解放する。

Bの公開では`local_adjust_cache`／`conceal_cache`へtextureなしのCPU-only entryを入れられる。
実体化済みはexact画素と現在入力に対する層の寸法正規化で判定し、texture不足でproducerを再起動しない。
`current_*_material`はtextureを持つ描画可能な素材だけを副作用なしで返す。
局所補正／隠蔽の編集表示やfinal不在時に段textureが必要なら、明示的な表示ensureが既存画素だけを1 frame 1枚uploadする。
このuploadは画素・keyを変えず、上段を失効させない。Ctrl+Eの段gateも画素を見てCPU-onlyで満たせる。
CPU-only段entryを新規公開するのはBだけで、既存producerは従来どおりtexture付きで公開する。

正規化したlocal層の採用は`adopt_materialized_local_layers`で層・presence・選択・prepared snapshotの整合だけを更新する。
local世代を進めず、利用者producerを取り消さず、兄弟contextへpublicationしない。
同じkeyの段の一括採用では既存の上段失効helperを呼ばず、利用者の実編集・source・params変更による失効は維持する。
表示入口はBを非blocking受信し、Computingなら取消して通常経路へ戻し、CpuReady／Registeringなら作成済みhandleごと引き取る。
Ctrl+Eを含む編集の入場・切替・original待ち再開・ResumeはBを取り消してから既存ownerへ渡す。
新しい待機や演出省略は加えない。設計・実装記録は[紙めくり計画§28.5](page-turn-animation-plan.md)、
検証結果と残件は`target/pageturn-1461/implementation-report-b.md`を参照する。

表示 resolver は pending 中だけ下位レイヤーへフォールバックする。local 編集中は
`erase_result_cache > fs_cache`、conceal は active local の完成を待ってから合成し、local を飛ばして
erase / raw 上へ conceal を載せない。通常表示で edit / final が未完成なら raw 表示へ落ち、worker
完了後に最新 generation の上位 cache へ差し替える。capture / export はこの表示用下位レイヤーを
完成 edit result として保存せず、必要な materialization 完了後に再開する。

**crop は表示パイプラインに含めない** (通常表示は crop 外を暗くする overlay のみで、
画像そのものは切り取らない)。実際の切り出しは Ctrl+S コピー / Ctrl+E 書き出しの最終段で
`App::export_crop_rect_for_pixels` を使い、final composite (AI アップスケール後で source と
サイズが違いうる) のピクセル座標へ crop 矩形をスケールして適用する。`CropSettings` は矩形と
その矩形を作成したラスタの `source_size` を一体で持ち、`export_crop.db` の
`source_width` / `source_height`、sidecar JSON、編集内容コピー / 貼り付け、メタデータ転送の
すべてで同じ基準寸法を運ぶ。PDF のズーム再レンダや AI 処理で現在のラスタ寸法が変わっても、
保存済み基準寸法から対象ラスタへ X/Y 比率で変換するため、選択領域の意味は変わらない。

v2.13.0 以前の `export_crop.db` 行と旧 sidecar / メタデータ bundle には基準寸法が無い。
DB open 時に nullable の 2 列を加える加法 migration を行い、旧行は最初に利用できたラスタ寸法を
基準として採用して中央 DB と sidecar へ書き戻す。過去にどの解像度で作成したかは復元不能なので、
最初の採用前だけは旧来どおりそのラスタを基準とみなす。この採用時に矩形が全面へ clamp されても、
読み出し側の `is_full` では削除せず、利用者が明示的に設定した行を保持する。新規操作で現在ラスタの
全面を指定した場合だけ「crop なし」として正規化する。

大きさを補う保存は、表示・書き出し・編集内容コピーで共通の条件付き更新 1 つに集める (§1.1322)。
読んだ範囲と比率が今も同じで、大きさの無い行だけを更新し、別窓の変更や削除を戻さない。
`mimageviewer.dat` には、いつも DB の今の値のうち基準の大きさがあるものを写す。
本への追加の裏の処理は DB だけを更新するため、表示側の更新が 0 行だった時は DB を一度読んで写す。DB の未知の比率キーは書き換えない。

§1.640（2026-12-16、実装済み・関連テスト成功・実機未確認）: 製本・一括書き出し等の共通 compositor は、
旧形式 crop をデコード後・AI 前の寸法で補完して、補完できた値だけを DB へ書き戻す。矩形が収まらず補完を断った場合は DB の既存行を保持する。
切り出し時だけ `scaled_to` で AI 後の画像へ変換する。Ctrl+E の予測も AI 前の寸法を
`ExportPageComposite` で明示して渡し、同じ基準で計算する（予測は書き戻さない）。
一度きりの `crop_override` の規則は変えない。DB の形式・値の意味は変更せず、今後の補完値だけを正す。
既に AI 後の寸法で補完された行には由来の印がなく、正常な基準寸法付きの行と区別できないため、
推測による既存行の移行・再補完は行わない。

同項の PDF 注釈は今回未修正。注釈は絶対 px 座標で、`comic.db` と sidecar が保存するオブジェクト列には
作成時の基準寸法がない。表示時は viewport に応じた PDF ラスタ寸法を基準とし、Raster の場合も
native 寸法は描画の上限なので、未表示ページで native 寸法を取得するだけでは作成時の寸法を保証できない。
`comic_source_dims` がない書き出しは固定長辺のデコード寸法を基準とするため、表示時と異なれば位置・大きさがずれる。
確実な修正には注釈の作成基準寸法を保存・復元する設計が必要で、DB／sidecar／メタデータ転送の形式と
作成寸法不明の既存行の扱いを含め、設計担当の判断に残す。書き出し側だけで正しい寸法を得る一般解はない。

露出頻度の履歴として、高倍率 PDF 再レンダは 2026-06-21 の `1eca5cee` で入り、2026-07-30 の
`fba512e2` で初回 PDF ラスタも 4096px 固定から viewport / DPI / fit 基準へ変わったため、同一ページで
異なるラスタ寸法を扱う機会が増えた。2026-08-12 の `1b5fff92`〜`7dbb2f39` は page layout geometry と
raster pixel geometry の分離・表示補正であり、再レンダ要求頻度そのものは増やしていない。

したがって crop の変更は `edit_result_cache` / final cache を無効化しない
(無効化すると crop ドラッグのたびに
AI を無駄に再実行してしまう)。

#### crop ドラッグの所有と終了（2026-10-22）

`ExportCropDrag` / `ExportCropCreateDrag` は、開始時の正確な `Option<CropSettings>`（crop なしも含む）、
その authoring 寸法、対象 idx と既存 `PageEditOwner` を持つ。表示中にスケールした設定を元の設定の代用にしない。
終了理由を `OverlayDragEnd` にまとめ、その `finish()` の match だけで
`OverlayDragFinish::Commit` / `Cancel` の二つへ分類する。操作ごとの一覧は
[keymap-spec.md の終了操作表](keymap-spec.md#crop--sns-枠ドラッグの終了操作)を参照。
確定は現在値を既存 DB / sidecar / preview 無効化経路へ一度だけ渡す。
取り消しはメモリ・存在集合・prepared 投影を開始前へ戻し、DB / sidecar / preview へ書かない。
preview snapshot や items の入替 / remap より先に取り消し、別世代の同じ idx へ復元しない。
別 context の一時 mount は終了ではなく、兄弟の preview / 終了処理ではドラッグを消費しない。
F12 は既存の overlay edit policy で受け付けず、detached の述語 / viewport 経路は変更しない。

本の構造操作の開始は `OverlayDragEnd::BookStructure` → `Cancel` とする。
`poll_book_structural_op` の冒頭で、既存の owner context mount API を使って crop／SNS のドラッグを取り消す。
入力 handler 内や操作開始の各入口に取消しを分散せず、構造操作の単一 owner が、Requested の FS 開始前と
Running の結果採用前の両方で終了を保証する。modal によりキー・パネルが呼ばれない場合も同じ扱いとなる。
取消しは DB に書かず、操作が終わってもボタン保持・移動・release から古いドラッグを再開しない。
入力側は構造 owner の存在中、キー・パネル・raw pointer を止め、poll 前の release も確定に変換しない。
SNS に master の専用ガードは無かったが、構造操作中は全編集の新規受付を止める方針に合わせて同じ制限を適用した。
crop ドラッグ中の構造操作要求を拒否する master の既存受付判定は維持する。取消しの対象は構造 owner が
実際に存在するときの未確定ドラッグであり、拒否された要求や read-only の context mount では取り消さない。
bool／pending は足さず、開始時取消しとの二重所有にもしていない。

操作中の Escape をモード終了より先に扱うのは、消しゴムの多角形 / 選択解除と補正レイヤーの編集中操作解除に合わせるため。
開始 frame 番号も drag に捕捉し、同じ press を layout の複数 pass で処理した場合と次の press とを区別する。
これは操作 identity の照合であり、時間窓や「一定時間待つ」判定ではない。
物理ボタンの確認は Windows の左右ボタン入替に従う。タッチ継続中は物理マウスの up を
タッチの終了とみなさず、egui の logical primary / touch 終了を使う。
ドラッグが無い Escape は従来どおりモードを終了する。パネルの終了は未確定ドラッグを取り消す。
一方、`CropExecute`（既定 Ctrl+E）は `execute_export_crop` から現在のドラッグを先に確定・保存し、
取消を伴う `reset_export_crop_mode` を経由せずにモードを終了して書き出す。
設計の簡素化として、既存 foreground editor の終了と preview 境界に集約した。短いマウス操作を modal にして
閲覧や既存の切替を制限する案は採らず、終了理由ごとの bool / pending / 別の保存 owner は足さない。

SNS 分割も `SnsSplitDrag.base` の全 layout と `PageEditOwner` を保持し、同じ二つの終端へ通す。
ドラッグ中の Escape は枠だけ戻してモードを維持する。枠をパネル上へ運んでも継続し、release で確定する。
`SnsSplitExecute` とパネルの書き出しボタンは、共通の実行関数で現在のドラッグを先に確定してから枠列を採取する。
出力準備成功時は `complete_sns_split_mode` で確定終了し、取消の `reset_sns_split_mode` を経由しない。
出力準備が失敗したときは確定済みの現在の枠でモードを維持する。
SNS の枠 geometry は元々セッション内だけであり crop と同じ DB 不一致は無いが、以前は入力拒否時に drag だけ
消して途中の layout が残る穴があったため、同じ終了所有へそろえた。

実アプリ確認（2026-10-23、`52b06df46` 相当の検証ビルド、ClaudeCode の隔離環境での操作。利用者の許可を得て
実マウス入力で操作）: 3000×4000 画像で左上の角をドラッグして離すと X680 Y652 W2320 H3348 が `export_crop.db` に保存された。
右辺をドラッグ中（W1178）に Escape を押すと W2320 に戻り、そのまま離しても変わらず、切り取りモードは残り、DB も不変だった。
右辺をドラッグ中に Ctrl+E を押すと、書き出しダイアログの出力サイズが「そのまま (1179×3349)」で、DB も新しい右端へ保存された
（ダイアログはキャンセルで閉じ、ファイルは書き出していない）。ドラッグしていないときの Escape では従来どおりモードを抜けた。
SNS 分割、タッチ / ペン、リモートデスクトップ、ウィンドウ外で離す場合は自動テストのみ。

### 3.2 final pipeline の適用タイミング

AI のタイル合成は request 内の blender が順に行う。TensorRT は最大 4 本の request 専用 raw buffer を
推論スレッドと blender の間で循環させ、blender の 1 本の変換先を使い回す。DirectML の変換は従来どおり
推論スレッドで行う。blend と最後の Color32 化だけは専用の共通 Rayon pool で行の帯を並列化する。
本数は `max(1, min(4, 論理コア数 / 2))`、タイルの加算順・透過の再結合・後段の適用順は維持する。
専用 pool の作成失敗はログと一度の通知で知らせ、同じ式を直列で続ける。UI に同期処理・待ちを追加しない。
blender は blend の直前に、タイルの出力を入力と比べる診断だけの検査 (8×8 セルの平均輝度の差・隣接画素差・NaN) を行い、
完了の行に結果とセッションの作成番号・実行回数を足す。崩れの疑いがあった要求だけ `ai_output_suspect` の行を出し、
ローカル DirectML 経路では `GetDeviceRemovedReason` を記録する。結果・セッションは変えない。詳細は [出力の崩れの計装](ai-output-suspect-1128-plan.md)。
組み込みモデルの出力に明らかな崩れが半数以上のタイルで見つかったときは、一覧で「AI 補正の結果について」を起動中に 1 回だけ表示する。
報告文は環境の照会を別スレッドで行って固定し、利用者が押したときだけコピーする。画像・キャッシュ・セッションは変えない。詳細は [失敗を知らせる設計](ai-failure-notice-1201-plan.md)。

`App::ensure_final_composite_texture(ctx, idx)` が `edit_result_cache` を入力にして:

1. 色調補正 (`apply_adjustments_fast`)
2. final AI アップスケール / デノイズ (`final_ai_pending` → `final_ai_cache`)
3. スマートシャープ (`apply_final_smart_sharpen`、`smart_sharpen != 0` のときだけ。§2.7)
4. カラー化 (`colorize::apply_applicable_with_cancel`)
5. Creative LUT (`creative_lut::apply_to_color_image`)
6. post_filter (`post_filter::apply`)
7. GPU upload (`final_composite_cache`)

の順で最終表示を作る。AI 未完了中は色調補正済み (+シャープ化済み) の画像を暫定表示し、
AI 完了時は未完了の final composite を表示用に残したまま AI 後の画像へ掛け直して再合成する。
再合成結果は同じ `FinalCompositeKey` へ `insert` され、暫定 entry を上書きするため、キャッシュ
欠落による黒画面を挟まない。`complete=false` は表示だけに利用でき、コピー / 書き出しと nav lock
解除は従来どおり `complete=true` を待つ。
両保持キャッシュのキーは従来どおり。entry と AI job が `RetainedSourceStamp` を持ち、
参照時は両方が既知で異なるときだけ再利用しない。片方が不明なら従来どおり再利用する。
stamp は一覧情報だけから作り、ZIP ページは外側 ZIP の更新時刻、画像・PDF は更新時刻と大きさ。
`None`・`Some((0, 0))` と、作成日時を持つブックマーク一覧（そのスナップショットを含む）は不明。
追加の I/O は行わない。AI は開始時の stamp を保存し、同じページに現在の既知 stamp の結果が
あれば、異なる既知 stamp の遅い結果で置き換えない。RAW の `raw_source` と明るさも維持する。
検索の ZIP 絞り込み一覧とブックマーク一覧だけで閲覧した場合は従来どおり古い絵が出ることがある。
検索一覧の見直しは §1.1080 に委ねる。時刻は秒単位なので同じ秒（画像・PDF はさらに同サイズ）の
変更は見分けず、一覧を読み直すまでは古い値を使う。
割り切り (独立レビューの P2 2 件、どちらも出荷済みの動きより悪くならない):
ブックマーク一覧から検索を開いて作ったスナップショットは、戻り先がブックマークなので不明として扱う。
また、古い job が別ページの表示中に届くと、同じページの新しい結果を置き換えることがある。
この場合も古い絵は出ず、次に開いたときに計算し直すだけなので、採用順序の仕組みは足さない。

`final_ai_cache` が miss しても `retained_final_ai_cache` が hit した場合は、その entry を
`final_ai_cache` に戻してから同じ合成経路に入る。保持 LRU は `close_fullscreen()` や
keep-set eviction では消さず、AI 入力が変わる編集 (`clear_final_pipeline_caches_for_idx`)
や AI 機能モード / サイズ上限変更で破棄する。fullscreen close / reopen や PDF の表示解像度更新に伴う
同じ item の `fs_cache` 再ロードは `bump_input_generation_for_fs_cache_reload` で live cache だけを
無効化し、保持 LRU は残す。ページ単位表示のカラー化済み unit なら、無効化前の単ページ / 見開き
texture 群は対象 unit の新しい final composite が揃うまで display-only holdover として使う。PDF ページは
`retained_final_ai_cache` へ重複保存せず、PDF 専用の
ページ保持スロットで `Raster` と `FinalAi` を同じ容量枠として扱う。PDF レンダリング後は
`Raster` を保持し、final AI 完了後は同じ item_key のスロットを `FinalAi` に昇格して
ラスタ結果を解放する。PDF ページ保持スロットと通常の保持AIは、同じ設定値
(`retained_final_ai_cache_max_entries` / `retained_final_ai_cache_max_mib`) の合算 LRU で
退去する。`FinalAi` が現在の `edit_size + color_ai_hash + bg` と一致する場合は、`fs_cache` の
raw PDF pixels を待たずに final composite を直接復元する。PDF ページの display
final AI は、完了前に live 表示セッションから外れても retained key と retained epoch を job に
持たせておき、最大 1 件だけ cancel せず完走させられる。この orphan result は保持スロットにだけ
store し、idx ベースの live `final_ai_cache` には戻さない。外部変更や AI 設定変更で retained
epoch が進んでいた結果は store 時に捨てる。保持 LRU の `store` / `hit` / `miss` /
`skip` / `evict` / `clear` は通常ログ (`mimageviewer.log`) に出るため、同じページへ
戻ったときに推論再実行ではなく保持結果の復元だったか、または保持前に破棄されたかを
後から確認できる。PDF ページ保持スロットは `[PDF] Retained page ...` としてログに出る。

### 3.3 サムネイル補正

サムネイルは `thumb_pixels` から色調補正のみを同期適用し、`thumb_adjust_tex` に保持する。
環境設定の編集プレビューキャッシュが有効なら、erase / local_adjust / conceal / crop 済みの下地と、
crop 済み comic 注釈ラスターレイヤーを分離して読み込む。色調補正は下地だけへ表示時に適用し、
その後で注釈を合成する。post_filter と final AI はサムネでは実行しない。スライダー drag 中は
補正サムネ生成を止め、release 後に visible 優先で再生成する。

### 3.4 補正レイヤーの適用タイミング

補正レイヤーは `local-adjust-core` を使う CPU 処理で、効果によっては重いため別スレッドで適用する。
入力は `erase_result_cache > fs_cache` の順で解決し、
結果を `local_adjust_cache` に格納する。消しゴムマスクが存在するが現在世代の
`erase_result_cache` がまだ無い場合は、古い補正レイヤー結果を表示せず、消しゴム結果の生成を待つ。
フォルダロード / グリッド表示では `local_adjust_pages` の存在判定だけを使い、
`layers_json` の実体はフルスクリーン表示、補正レイヤーパネル、エクスポート準備など実際に
必要になったページだけ `local-adjust-render` worker で読む。worker が DB read / JSON decode /
mask resize / compose を行い、UI は現在の `items_generation` と `LocalAdjustResultKey` に一致する
完成結果だけを 1 フレーム 1 枚で upload する。

生成中または stale の間は、下位レイヤの画像をそのまま表示する。これにより補正レイヤーの古い結果が
一瞬残ることを避け、非同期完了後に最新の `local_adjust_cache` へ差し替える。サムネイルには
補正レイヤーを反映しない。
手描きブラシ stroke 中は in-memory レイヤーだけを即時更新し、重い worker 再合成は 150ms の
idle まで遅延する。release 時は遅延をキャンセルして 1 回だけ generation を進める。

初期 UI はフルスクリーン左パネルのヘッダーにある「補正レイヤー」アイコンから開く。
ヘッダーの編集入口は左から `消しゴム -> 補正レイヤー -> 隠蔽加工 -> エクスポート` の順で、
補正レイヤーは消しゴム / 隠蔽加工と同じ右上 `×` 付きの独立左パネルを開き、
`local_adjust_lab` と同じく右側に選択レイヤー用のツール / マスク / 効果パラメータパネルを並べる。
通常 F12 の linked 別ウィンドウではこの編集入口を従来どおり使えるが、
「画像/動画を別ウィンドウで開く」設定で開いた always-new 窓では編集入口を無効化する。
全体補正 / ポストフィルタ / AI 表示設定は表示調整として引き続き利用できる。
パネルには効果ピッカー検索、全 `LocalEffect` のパラメータ UI、効果コピー/ペースト/リセット、
マスク種別切替、グラデーション/カラー範囲/手描きマスク編集を置く。プレビューは自動反映のため
手動プレビュー用アイコンは置かない。3D LUT の `.cube` 読み込みは UI スレッドで読まず、
`local-adjust-lut-load` worker で読み込んで完了時にレイヤーへ反映する。

`LocalAdjustmentLayer` の永続 schema では、画像ピクセル単位の長さパラメータを
必ず `_px` で終わるフィールド名にする。編集内容を異なる画像サイズへ貼り付ける際は、
`edit_bundle` がこの接尾辞をスキーマ契約として検出・拡縮する。正規化座標、比率、角度には
`_px` を使わない。変換時はラスターマスクの画素配列と 3D LUT table だけを
`serde_json::Value` 往復から一時退避し、メタデータの `_px` 変換後に復元・再サンプルする。

画像上のキャンバス操作は以下を扱う:

補正・消しゴム・隠蔽キャンバスの pointer 入力境界は
`app/canvas_gesture.rs` の共通 gesture owner を通す（§1.679）。所有 viewport の
press / move / release を配送順に消費し、page key・viewer context・
モード／ツール（補正では layer／書込先も含む）が変わった押下を再所属させない。
単発操作は各 press の座標で1回、筆／図形／ハンドルは release 座標まで更新してから
既存の確定経路へ渡す。同じ pass の短いクリック・複数クリックも同じ契約で扱い、
discard による再評価で編集を二重適用しない。同じページを表示し続ける一覧の再配置では、
既存の page-edit owner と同じく gesture を継続し、items 世代だけで押下を失効させない。
PointerGone／focus loss 等の Cancel は共通 dispatcher から編集 payload と一時的な
Space パン／左右ドラッグズームへ配送する。ズームのキー解放後の primary release 待ちも
同じ終端経路で畳み、最後に反映した表示位置・倍率は保持する。
保存／Undo／下流 cache の経路は変えない。

- `LinearGradient` / `RadialGradient`: 画像上ドラッグで開始/終了点または中心/半径を更新する。
- `ColorRange`: 画像クリックで対象 RGB を拾う。
- `SelectiveColor` と各種 RGB パラメータ: 効果 UI のスポイトボタンから画像クリックで色を拾う。
- `Repair`: 基準色は指定半径の不透明画素を平均してスポイトで拾う。`Clone` では
  コピー元 / 塗り先基準点をそれぞれ画像上のクリックで指定し、固定オフセットを作る。
- 位置を持つ効果 (`TiltShift` / `RadialBlur` / `LensFlare` / `Spotlight` など): 位置ハンドル表示中に画像上のハンドルをドラッグする。
- 手描きマスク: `RasterVector` はベースマスクを直接編集し、その他のマスクでは追加/削除マスクを明示的に開いたときだけブラシ入力が有効になる。ドラッグ中は in-memory 更新、release 時に DB 保存する。

#### 修復／塗り効果 (v2.5.0)

`LocalEffect::Repair` は必ず解決済みマスクとレイヤ不透明度の範囲内だけへ適用する。
汎用効果の「マスク適用 前 / 後」切替によって修復結果がマスク外へ逃げない。
修復レイヤーではマスクの `ぼかし境界` を `境界なじませ` と表示し、修復元の探索 / パッチ配置には
ぼかす前のマスク、最終合成にはぼかしたマスクを使う。これにより境界をなじませても生成テクスチャや
参照元は変化しない。なじませ幅を外側へ確保したい場合は、先に `拡張/縮小` で修復範囲を広げる。

- `Solid`: スポイト色の RGB へ置き換える。
- `PreserveLuminance`: スポイト色の色相 / 彩度と入力画素の HSL 輝度を組み合わせる。
- `Surrounding`: マスク外の小パッチを境界から内側へ選択 / 複写し、重なり領域を連続ウェイトで
  合成してパッチ境界の段差を抑えた後、周囲の平均色とコントラストへ寄せる。処理品質は候補数、
  `RepairPatchSize` はパッチ寸法を独立して切り替える。`Auto` (既定) は従来どおり品質に応じた
  10〜14px、`Standard` は 24px、`Large` は 48px。`seed` で別候補を再現可能にする。
- `Clone`: 正規化座標で保存したコピー元 / 塗り先基準点の差をマスク全体へ適用し、入力画像を
  bilinear sample する。

周囲修復とクローンの重い処理は既存の `local-adjust-render` worker 内で行う。品質で候補数を上限付きにし、
一定タイルごとに cancel flag と進捗を確認する。専用の AI session や別のピクセルキャッシュは持たず、既存の
`local_adjust_generation` / `local_adjust_cache` の無効化境界に従う。

補正レイヤー設定があるページには `局` バッジを表示する。環境設定の「編集結果をサムネイル一覧に
保持する」が有効なら、フルスクリーン編集を閉じた時点または別ページへ移動する直前の
`edit_result_cache` とテキスト／スタンプの注釈ラスターレイヤーへ同じ crop を適用し、下地 WebP と
lossless 注釈 WebP に分けて編集プレビューキャッシュへ非同期保存する。表示時は下地へだけ色調補正を
掛けた後で注釈を合成し、fullscreen と同じ処理順にする。final AI / スマートシャープ /
カラー化 / Creative LUT / post-filter は含めない。

§1.1219 (2026-12-26): 保存対象は現在の見開きの両ページ。
全画面でないときは保存対象なし。編集ツールで単ページへ倒している間は、所有 context の
pivot のうち現在ページを含む組だけを使い、該当しなければ表示中の組／単ページへ戻す。
表示中の組は保持中のレイアウト／読み取り専用の構成を参照し、不明なら現在ページだけにする。
保存用 snapshot の切り取りも常駐値から求め、組の再構築や DB 読み書きを起こさない。
旧形式の切り取りは正準寸法を基準に計算するだけで保存せず、寸法が不明なら従来どおり焼き込まない。
ツール終了時も組を戻す前に保存し、ローカル補正は確定を先に行う。編集なし／結果未常駐の
ページは Skip で既存プレビューを保持する。共通ツールの pivot を別 context へ流用しない。
共通の最新有無にある補正レイヤー／消しゴム／隠蔽／切り取りが context のページ集合に無ければ、
古い編集状態として保存を Skip する。既存プレビューは消さず、逆向きの差は判定に使わない。
取り込みの実行中も、対象外のページの保存は止めない (消してから共通の有無へ反映するまでの間は §1.1327)。
共通集合に注釈があるのに文書自体が未読込なら Skip し、空の文書 (明示削除) は通常どおり扱う。
サイドカー復元は実際に増えた mask / conceal / local-adjust / crop / comic のページだけを
commit worker から FIFO 削除し、ACK 後に復元結果を渡す。adjusted だけの追加はプレビューを残し、
全 context の通常ページの補正済みテクスチャと固定代表を既存の補正更新経路で失効する。
取り込み前の全件削除は行わない。
worker の結果が不明な停止だけは全件 clear ACK 後に復旧する。DB 形式は変えない。

編集プレビューの各 DB row は、item key の SHA-256 directory にある下地 WebP と全注釈 layer WebP を
単独所有する。内容 identity 復元で別 item key へ row を複製するときも WebP を新 directory へ複製し、
row 内の path を付け替える。2 row が同じ WebP を共有してはならない。source files が不完全な row は
復元先へ作らず、元画像を次に表示したときの通常再生成へ委ねる。

Ctrl+E とキャプチャ保存は、補正レイヤーが有効なページでは `local_adjust_cache` が揃ってから
実行する。表示中の暫定フォールバック画像をそのまま保存しない。

---

## 4. キャッシュ無効化ルール (早見表)

選択の枠は環境設定の下書きで編集し、OK のときだけ共通 owner の写しを公開する。
確定時は `apply_ai_size_limit_change` と同じ経路で投影中・非投影 context の final AI / pending /
failed / composite と共通の AI 保持を失効させる。PDF の Raster 保持は残す。
受け付け済みの要求が持つ写しは書き換えない。別枠・表示用の名前だけの変更は
要求の digest に影響せず、実体化の同じ内容の再利用を妨げない。

白黒漫画モデルの重ね方が有効な場合、導入状態の種別を共通color/AIハッシュと実体化指紋に含める。
導入・削除予約で鍵が変わり、別contextを直接リセットしない。「使わない」の場合は導入状態を含めない。
結果の実モデル名・注記はlive/LRU/PDF保持とともに保持し、再表示時も同じ情報を使う。

AI 着色の結果は内容アドレスで失効しない。以下は表示・編集の派生 cache の無効化表であり、Sana のメモリ/ディスク結果を
同時に消す指示ではない。編集の内容・タグが変われば別の推論鍵を使い、同じ入力に戻れば以前の結果を再利用する。
受付の変化は final composite の revision を進めて古い Pending を stale にするが、色の結果は保持する。
容量退去・既存のキャッシュ全削除は保存結果を削除できる。実体化の指紋は AI 方式の DisplayAdjust だけ確定した利用可否の kind を含み、
Ready で受付確定後に着色なしとなった出力は今回の受け渡しを完了しても再利用 cache へ登録しない (見開きは片側でも該当すれば登録しない)。

**これを間違えると高確率でバグる**。変更する前に必ず以下を確認:

| 変更された内容 | `edit_result_cache` | `final_ai_cache` / `final_composite_cache` | `thumb_adjust_tex` | pending |
| --- | --- | --- | --- | --- |
| 色系パラメータ変更* (ページ個別) | 残す | 該当 idx の final cache をクリア。AI 着色済みの composite だけは、推論結果の供給元として残す (表示の current にはしない。[ai-colorize-1020-plan.md](ai-colorize-1020-plan.md) §15.8) | 該当 idx のみクリア | final AI は該当 idx をキャンセル |
| **final 専用項目 (ポストフィルタ / シャープ化) のみ変更** (ページ個別。パネル / T キー循環 / スロット / 見開きコピー) | 残す | 該当 idx の final **composite** のみクリア (`clear_final_stage_only_caches`)。**final AI cache / pending は保持** (AI 入力不変、Codex P1/P3 2026-06-10) | 触らない (サムネ非対象、`is_color_identity` にも不参加) | final AI は触らない |
| AI 着色のタグ・混ぜ具合のみ変更 | 残す | 該当 idx の final composite を再生成。final AI は保持。Sana の結果は内容アドレスで失効せず、タグ変更は別鍵、混ぜ具合は同じ結果を再合成 | 触らない | 該当 final-effect を取消し、entry の ticket を解放。共有推論は他の購読者がいれば継続 |
| AI 着色の利用可否・受付変更 | 残す | AI 方式の final composite の `(kind, revision)` が変化。旧 Pending を再利用しない。Sana の結果は保持 | 触らない | サービスが受付を止め、待ち行列・実行中を既存の取消境界で終端 |
| AI モデル変更 (ページ個別) | 残す | 該当 idx の final cache / pending / failed をクリア | 触らない (サムネ非対象) | final AI をキャンセル |
| 消しゴム/隠蔽加工/分析モードの入出 (`post_filter_bypassed` 切替) | 残す | 該当 idx の final cache のみクリア (`input_generation` は進めない) | 触らない | final AI は該当 idx をキャンセル |
| 保存スロット読込 → 現ページに適用 | 残す | `clear_caches_for_param_change` で差分分類 (シャープのみなら final AI 保持) | 色調が変わるときだけ該当 idx をクリア | AI 設定が変われば final AI キャンセル |
| 「全画像に適用」 / 「全画像から削除」 | 残す | final cache を対象範囲でクリア | **全クリア** | AI 設定が変わる idx の final AI をキャンセル |
| 「標準にする」 (global_preset 更新) | 残す | final cache を継承ページ中心にクリア | **全クリア** | AI 設定が変わる idx の final AI をキャンセル |
| 「個別設定を解除」 (Ctrl+Backspace) | 残す | 該当 idx の final cache をクリア | 該当 idx のみクリア | AI 設定が変われば final AI キャンセル |
| スライダードラッグ中 | 残す | 毎フレーム final composite のみ再生成 | **抑制** (描画時 `adjusted_tex = None`) | edit 系 pending は触らない |
| スライダー release (true→false 遷移) | 残す | (変化なし) | ページ個別で色調が動いた場合はそのページキーと参照する編集プレビューセルだけ失効 (`thumb_adjust_drag_color_dirty`)。標準の変更は通常の一括失効。シャープ化のみのドラッグでは温存 | — |
| フォルダ切替 | 全クリア | 全クリア | **全クリア** + `thumb_pixels` も全クリア | pending をキャンセル |
| keep_range / 連結読み keep-set からの eviction (texel は共有 pool 由来の HIGH 超過で発火し LOW まで退去) | 該当 idx の edit/final を evict | 該当 idx の final を evict | 該当 idx のみクリア + `thumb_pixels` も drop | keep-set 外の final-effect / final AI pending を cancel |
| 回転変更 | **クリアしない** (描画時の GPU 行列で回転) | **クリアしない** (同左) | **クリアしない** | — |
| 消しゴムマスク変更 | 該当 idx をクリア | 該当 idx をクリア | 永続編集 preview を非同期削除し、完了通知で該当サムネイルも Evicted。編集終了時に再生成 | erase/local/conceal/final pending をキャンセル |
| 補正レイヤー変更 | 該当 idx をクリア | 該当 idx をクリア | 永続編集 preview を非同期削除し、完了通知で該当サムネイルも Evicted。編集終了時に再生成 | local / downstream conceal / final pending をキャンセル |
| 隠蔽加工変更 | 該当 idx をクリア | 該当 idx をクリア | 永続編集 preview を非同期削除し、完了通知で該当サムネイルも Evicted。編集終了時に再生成 | conceal materialization / final pending をキャンセル |
| crop 変更 | **クリアしない** (表示は overlay のみ) | **クリアしない** | 永続 edit preview WebP のみ非同期削除し、編集終了後に crop 済み preview を再生成 | **触らない** (AI を無駄にキャンセルしない) |

*「色系」= brightness/contrast/gamma/saturation/temperature/levels/auto_mode
(ポストフィルタ / シャープ化は final 専用項目で、単独変更なら上記の
`clear_final_stage_only_caches` 行の扱い。色系と同時に変わった場合は色系変更として扱う)

`retained_final_ai_cache` は、上表で `final_ai_cache` をクリアする idx 単位の変更では同じ
ページキーの entry を削除する。`clear_all_final_pipeline_caches()` は fullscreen close /
folder nav close でも呼ばれるため保持 LRU には触らない。AI 機能モードや通常／ノイズ除去／白黒漫画の処理サイズ上限の
ように全体の実行判定が変わる設定変更では、保持 LRU も全クリアする。サイズ上限の変更では §7 のとおり非投影 context の final 資源も失効させる。フォーカス復帰などで
現在フォルダの実ディスク内容変更を signature 差分として検出した場合も、同じ path / 同じ
画像寸法の上書き差し替えで旧 AI pixels を流用しないよう保持 LRU を全クリアする。
`poll_prefetch` の raw decode 取り込みは `fs_cache` の再構築なので、live cache
(`edit_result_cache` / `final_ai_cache` / `final_composite_cache`) は旧世代分を捨てるが、
session またぎの retained final AI は残す。

`FinalAiResult::Ready` の取り込みはパラメータ変更や世代更新による cache invalidation ではない。
同じ edit key の AI 待ち `final_composite_cache` entry は削除せず、進行中の旧 final-effect job
だけを cancel する。次の `ensure_final_composite_texture` が AI pixels から同一 key の完成 job を
開始し、その間は既存の incomplete texture を表示へ返す。完成時は同一 key を上書きする。

消しゴムマスク変更時は `erase_mask_generation[idx]` を進め、`erase_result_cache` と
`local_adjust_cache` / `conceal_cache[idx]` / `edit_result_cache` / final cache を stale 化する。
`fs_cache` は下位入力として保持し、MI-GAN 結果と補正レイヤー結果だけを再生成する。

補正レイヤー変更時は `local_adjust_generation[idx]` を進め、`local_adjust_cache` と
下流の `conceal_cache[idx]` / `edit_result_cache` / final cache を stale 化する。
`erase_result_cache` は
下位入力として保持する。生成中または stale 中は下位入力を表示し、完了後に
`local_adjust_cache` へ差し替える。

### EPUB の明示 PDF 保存後の採用 (§1.761、段階 D R4)

単発・一括で共通の保存 worker が、公開後のコピー直後に保存先 PDF の exact / `root::` scope の
回転・補正・部分補正・消しゴム・隠蔽・注釈・切り取りの存在と確定角度を readonly で読み返す。
マスク bitmap や注釈 JSON 本文は UI へ運ばず、report の存在集合・角度を open / reload 前に scope 置換する。
非存在・0°の旧 owner 値は削除し、兄弟の scope と `root/` は保持する。回転は既存の
`update_rotation_page_owner`、read-once の回転・注釈 cache と編集 preview は content-identity の
scoped cache 失効を使う。caption の完了印は `apply_content_identity_store_mutations` で通知・表示失効する。
親セルの `thumb_edit_preview_keys` は 7 family の存在と独立しているため、空の読み返し結果でも保存先 scope の preview を失効する。
読み返しに失敗してもコピー自体で確定した caption の通知・表示失効は適用し、7 family の owner は変更しない。
読返しが失敗した場合は owner の集合を変えず、ログと一部引継ぎ失敗の通知を出す。
最後のコピー・読返し中に受信先が無くなった場合の RAM 反映遅れは、利用者判断により次回起動まで割り切る。
順序制御用の新しい channel / epoch / 取消待ちは作らず、既存の全体 snapshot との競合は別件として残す。

### 4.0.1 補正レイヤー文書の所有権と保存

補正レイヤー文書 (`Vec<LocalAdjustmentLayer>`) は 1 レイヤーごとに画像原寸の
`Vec<f32>` マスクを持つ。24MP なら 1 枚 96MB で、`manual_override` の add / subtract を
足すと 1 レイヤーで最大 3 枚になる。そのため**値ではなく共有所有で持ち回る**:

- 型は `local_adjust_core::LocalAdjustmentLayers` (= `Arc<Vec<LocalAdjustmentLayer>>`)。
  `App::local_adjust_page_layers` / `SidecarEntry::local_adjust_layers` /
  `LocalAdjustmentChange` (Undo) / `PageEditBundle` / `BakedEditSnapshot` すべて同じ型。
- **書き手だけが `Arc::make_mut` で実複製を払う。**読むだけの経路 (保存・Undo の
  スナップショット・サイドカーミラー・描画 worker への受け渡し) は参照カウントの複製で済む。
  `SidecarFile::items` (`df245720`) と同じ形。
- **複製する前に「本当に書き換えるか」を判定する。**マップが常に 1 つ握っているので
  `Arc::make_mut` は必ず実複製になる。`compact_local_adjust_manual_override_in` は
  落とすものがあるときだけ複製する。
- サイドカー JSON と `local_adjust.db` の形式は**素の配列のまま**
  (`serde` の `rc` feature が `Arc<T>` を `T` として直列化する)。出荷済みのディスク形式で、
  フォルダ移動時の復元がここを読む。

保存 (`App::set_local_adjust_layers_for_idx`) は**メモリと presence を進めて worker へ
積むだけ**で戻る。直列化 (q8 量子化 → deflate → base64) と SQLite 書き込みは
`local_adjust_write_worker` が行う。マスク系スライダーのドラッグ中は
`Slider::changed()` が毎フレーム真になるため、この経路は**ストローク単位ではなく
フレーム単位**で走る点に注意 (同じ page key は最新 generation だけ書く)。

サイドカーへのミラーは、正本が受理した (`EditStoreOutcome::Committed`) ときだけ
`App::apply_local_adjust_write_completion` が行う。**この順序が R-26 の境界**で、
崩すと利用者に何も出ないまま編集が消える。詳細と、非同期化で新しく必要になった 3 点
(ミラー先座標の固定 / key 付け替え前の drain / 終了時の書き切り) は
[async-architecture.md §5.7](async-architecture.md) を参照。

### 4.1 ヘルパー関数

`App` には final pipeline 用の無効化ヘルパーがある:

```rust
fn clear_edit_result_caches_for_idx(&mut self, idx: usize)
    // source 解像度 edit result と、その下流 final pipeline をクリア

fn clear_final_pipeline_caches_for_idx(&mut self, idx: usize)
    // final_ai_pending / final_ai_cache / final_ai_failed / final_composite_cache を idx 単位でクリア

fn clear_final_stage_only_caches(&mut self, idx: usize)
    // final composite (+ post_filter 用 legacy adjustment_cache / comic) のみクリア、final AI は保持。
    // post_filter / smart_sharpen のような final 専用項目だけが変わったとき用
    // (clear_caches_for_param_change が differs_only_in_final_stage で振り分ける)。
    // 色調の変更でも同じ clear を使い、続けて final AI とサムネ補正を落とす
    // (differs_only_after_colorize_input)

fn clear_all_final_pipeline_caches(&mut self)
    // final AI pending をキャンセルし、final AI / final composite を全クリア
```

AdjustParams / AI / post_filter だけが変わる操作は `clear_final_pipeline_caches_for_idx`、
edit 系 (erase / local_adjust / conceal) が変わる操作は `clear_edit_result_caches_for_idx`
を使う。final cache は edit cache の下流なので、edit 側を落とすと final 側も必ず落ちる。
crop は表示パイプライン外 (save 時のみ適用) なので、crop 変更ではこれらを呼ばない。

`set_page_params` / `clear_page_params` / `apply_params_to_all_pages` /
`clear_all_page_params` / `copy_params_to_global` の実装内でも、必要に応じて
final pipeline cache と `thumb_adjust_tex` をクリアしている (全クリア vs 部分クリア)。
詳細はソース参照。

特に `clear_page_params(idx)` は、削除後の effective params を見て
**old.ai_settings_eq(new) が false なら** その `idx` の final AI cache /
failed / pending をクリアする。これがないと
「個別で AI OFF にしていたページから個別を解除しても、グローバルの AI が
再実行されない」という不具合になる (実際、`ui_fullscreen.rs` から
`Ctrl+Backspace` で解除した直後に上記不具合が発生していた)。

同じ考え方を bulk / global / favorite 系にも横展開している:
- `apply_params_to_all_pages(params)`: 書換前の各 idx の effective params と
  `params` を `ai_settings_eq` で比較し、一致しない idx だけ final AI cache を落とす。
- `clear_all_page_params()`: 個別削除後の effective params は `effective_default_for_idx`
  (お気に入り標準 or global_preset) になるため、書換前の effective params とその標準を
  比較して差がある idx だけ落とす。
- `copy_params_to_global(params)`: 旧 global と新 `params` を比較し、AI 設定が
  変わった場合のみ「個別 / お気に入り標準のどちらも持たない (= global 継承) 画像ページ」を
  対象に落とす。個別やお気に入り標準を持つページは effective params が変わらないので触らない。
- `set_favorite_default(fav_id, params)`: 旧そのお気に入り標準 (無ければ global) と新 `params`
  を比較し、AI 設定が変わった場合のみ「そのお気に入り傘下かつ個別を持たないページ」を対象に落とす。
- `apply_favorite_defaults_after_admission` (値 `None`): 削除後は global にフォールバックするため、旧そのお気に入り
  標準と global を比較して差がある場合、同じ対象範囲で落とす。

---

### 4.2 編集を反映した画像のクリップボードコピー

「編集を反映した画像をコピー」は `Settings::bake_stage_clipboard`（既定 `DisplayAdjust`）までを、
Ctrl+E と同じ `CompositeSource` + `BakedEditSnapshot` → `books::compose_export_entry` で worker 合成する。
表示済みページは canonical 寸法を含む snapshot を使い、未表示の一覧ページは一括書き出しと同じ snapshot を使う。
見開きはページごとに合成してから結合し、倍率による拡大縮小をせず `jpeg_matte` で透過を平らにする。
worker 用 snapshot の `crop_legacy_writeback` は `None` とし、コピー完了が編集 DB・sidecar を更新しない。
既存の「画像をクリップボードにコピー」（向きと回転のみ）と、表示画素を使うキャプチャコピーは別経路のまま残す。
詳細は [clipboard-edited-copy-plan.md](clipboard-edited-copy-plan.md)。

## 5. 消しゴム (Erase) との関係

保存済みの注釈・消しゴムのマスク・隠蔽加工の行を読めない場合は、空として扱わず、
案内を出して編集ツールを開かない。表示で読めなかった行もリセット用のキーを残す。
隠蔽加工の図形 JSON だけが壊れた場合は、読める塗りを従来どおり表示し、編集への入場は断る。
別の種類だけのリセットでも、空の表示キャッシュで読めない注釈を置き換えず、その画像の処理を失敗として行を残す。
作り直す場合は「編集内容をリセット…」で「注釈」「消しゴム」「モザイク」の該当する種類を選ぶ。
消しゴム・隠蔽加工・テキストのツールで開いているページには、別ウィンドウからも貼り付け・まとめて貼り付け・リセットを始めない。
補正レイヤーは下書きを確定してから適用し、切り取りは受け付けた値を届けるので、開いたままでも始められる。
切り取りのパネルは、届いた値の比率に表示だけを合わせる。矩形を作り直して保存するのは、利用者が比率を選び直した時だけ。
対象は前面の viewer context の page key で確認する。別の画像やツールを閉じた後の操作は従来どおり。


製本追加の headless bake (`BookPageSource::Composited` / `BakedEditSnapshot`) も同じ早期
erase 契約を使う。UI thread で `mask.db` の bitmap + shapes と AI runtime/model manager を
snapshot し、book worker が raw decode を必要なら黒で不透明化してから保存マスクをラスタライズし、
MI-GAN を再推論する。erase 完了後にだけ local_adjust → conceal → adjustment の下流を合成するため、
erase mask があるページを未消去 base のまま部分焼き込みすることはない。製本では global AI
upscale / denoise に加えて、表示専用の smart sharpen / colorize / Creative LUT /
post-filter も除外する。
MI-GAN が利用できず diffusion fallback になった場合は処理を継続し、追加完了トーストで通知する。

`ui_erase.rs` と `mask_db.rs` で実装された消しゴム機能は、補正パイプラインと連携している:

```
生画像 (fs_cache)
    │
    ├─ mask_db (消しゴムマスク) ─▶ MI-GAN で inpaint ─▶ erase_result_cache
    │                                                       │
    ▼                                                       ▼
local_adjust_cache ─▶ conceal_cache ─▶ edit_result_cache
                                           │
                                           ▼
                         色調補正 ─▶ final AI ─▶ smart sharpen ─▶ colorize
                                                        │
                                                        ▼
                                      Creative LUT ─▶ post_filter ─▶ final_composite_cache ─▶ 画面
                                                                       │
                                                                       ▼
                                     (Ctrl+S) crop で切り出し ─▶ 保存
                                           │
                                           └─ (編集 preview) 下地／注釈へ crop
                                                                  ├─▶ 下地 WebP
                                                                  └─▶ 注釈 lossless WebP
```

crop はフルスクリーン通常表示には反映されず (crop 外を暗くする overlay のみ)、保存 / 書き出し時に
出力画素を切り出す最終段として働く。Ctrl+E と編集反映コピーは上図の表示 cache を使わず、
source + 編集 snapshot を worker で再合成して最後に crop を適用する (§4.2)。
編集プレビューでは edit-result と各注釈レイヤーを同じ
矩形で切り出すため、一覧のサムネイルとアスペクト比には反映される。

`fs_cache` は raw decode 専用で、消しゴム確定結果を書き戻さない。マスクが存在する画像は
表示時に `ensure_erase_result_texture` が source 解像度の raw 入力
(`fs_cache`) と保存マスクから inpaint を非同期起動し、
結果を `erase_result_cache` に載せる。入力またはマスクが変わると generation key が変わり、
古い MI-GAN 結果は採用されない。

§1.719（2026-11-05）: 通常表示に先立つsource受理でも`auto_apply_saved_mask`が同じCommit
ownerへ接続する。Original（素材取得）も通常ロードもRAW現像も、現在keyの完成結果／pendingが
なければ一度開始する。保存マスクの読取・リサイズ・図形展開・黒背景合成・色調判定は既存workerへ渡す。
実体化完了は`MaterializeForEntry`として同じ入力の完成finalを保持し、通常source reloadでの
世代更新・マスク実編集時の失効は従来どおり。開始されない理由はsource受理時の型付きログへ残す。
局所補正・隠蔽・注釈のNext準備はロード目的を見ず、必要なerase完成後に進む（紙めくり計画§28.8）。

補完の進捗表示と完了トーストの発行は、そのジョブを所有する viewer context の実描画ページ列 `fullscreen_page_layout`（見開きは両面、連結読みは可視ページ）に限定する。提示許可 Checking 中の旧単ページ保持もこの列を使い、空の列を現在位置や計算上の見開きで補わない。
先読みページの処理・キャッシュ・ログは継続し、途中のページ移動は通知時点の表示で判定するため追加の可視性状態やモーダル化は不要（まれな失敗は既定の割り切り）。

### MI-GAN の原寸入力と段階補完 (v2.5.0)

消しゴム編集中は目のボタン、または既定の `Tab`（`ErasePreviewHold`）を押している間、
現在のマスクを補完した結果を保存せずにプレビューする（モザイクは除外）。両入力は一つの
開始遷移を共有し、保持中は再投入しない。両方離すと編集表示へ戻る。描画・図形編集の途中で
押したキーでは開始せず、操作完了後に押し直す。キーは操作カスタマイズで変更・解除できる。

MI-GAN の入力は 512x512 固定だが、512px 未満の mask bbox + context を縦横別倍率で
引き伸ばさない。画像が各軸 512px 以上なら、bbox 周囲を画像内で原寸 512px 以上まで広げ、
512px 未満の画像だけを中央 letterbox して余白を hole として扱う。マスク画素は mask channel と
同じ source index の RGB を必ず 0 にするため、原画像の被写体画素は推論入力へ渡さない。

マスクは実在する非マスク画素からの 4-neighbor 距離を求め、48px ごとの帯に分けて外側から
段階的に補完する。画像外周そのものは既知画素とはみなさない。各段では未修復領域全体を
MI-GAN 入力上の hole とし、現在の帯だけを結果へ採用する。確定済みの帯は次段で既知画素として
使うため、大きい単一 hole の中央を周囲情報なしで一度に生成しない。保存形式は従来どおり
bitmap + shapes の 1 マスクで、段階は派生処理なので DB / sidecar へ保存しない。

段階補完はマスクの深さに応じて複数回の推論になるため、処理中は一時トーストとは別に
`AI補完中 3/12（タイル 2/4）` のような持続ステータスを表示する。パス / タイルの更新間も
インジケーターを動かし、preview / commit / 保存済みマスクの自動再生成の全経路を対象にする。
推論時間のばらつきが大きいため、残り時間は表示しない。

### MI-GAN 補完結果の色調合わせ

補完ジョブの開始時に元画像を 1 回だけ標本化し、`colorize::mono_tone_axis` で RGB の平均、
主成分軸、軸からの p95 残差を求める。カラー化の近モノクロ判定も同じ要約を使うが、判定に使う
`erase_inpaint_mono_tolerance` は消しゴム専用設定 (1..=64、既定 12) とし、カラー化の
`mono_tolerance` とは連動させない。軸を求められない極小・低分散画像や、残差が許容値を超える
カラー画像では補完色を変更しない。
値は `settings.db` に保存するが、対象画像ごとに調整しやすいよう環境設定ではなく消しゴムツール
パネル上部の「色調の許容」で操作する。

MI-GAN の各段で確定するマスク画素は、推論結果の Rec.709 明度を保ったまま元画像の平均と
主成分軸が作る色の線上へ移す。これによりグレー原稿はグレー、一定の紙色を持つ原稿はその色調の
まま次段の文脈にも渡る。0..255 を超える成分はクランプする。周囲画素の平均で埋める diffusion
fallback はこの処理の対象外とする。

設定変更時は進行中の補完を破棄し、`erase_result_cache` と下流 cache、永続編集プレビューを
無効化する。remote composite / pre-final-AI fingerprint にも、消しゴムマスクがある場合だけ
許容値を含める。この生成規約変更前の焼き込みを一覧へ残さないため、編集プレビューキャッシュは
format v6 で一度再生成する。

### 透過画像の扱い (黒で不透明化)

MI-GAN は RGB 専用で alpha を扱えない。透過 PNG / WebP 等は透明部が premultiplied RGB=0
(= 黒) で格納されるため、そのまま渡すとモデルが透明部を「黒」として補完入力に使い、補完結果も
黒くなる。混乱を避けるため、消しゴム作業ベースは**黒で不透明化**して統一する:

- `App::black_flatten_if_transparent` (`ui_erase.rs`): 1 画素でも alpha<255 があれば、
  premultiplied RGB を保ったまま alpha=255 にした不透明コピーを返す (= 黒背景への合成と等価。
  全不透明なら `None` で no-op)。
- 適用点は 2 つ: `enter_erase_mode` の `erase_base_cache` 初回保存 (表示 =
  `ensure_erase_base_texture`) と、`resolve_erase_input_pixels` 系の返り値 (preview / apply /
  auto-apply / ensure-result の全 MI-GAN 入力)。これで**表示も入力も出力も黒不透明で揃う
  (WYSIWYG)**。
- AI アップスケール ON/OFF は final pipeline のみを変える。消しゴム入場時の
  `erase_mask_size` は source 解像度の raw / erase 入力に固定され、アップスケール切替で
  マスク寸法は変わらない。
- AI アップスケール ON の透過画像でも、消しゴム用の入力は final AI の bg 付き cache を
  参照しない。透過 source は黒で不透明化して MI-GAN に渡す。
- `fs_cache` の透明原本は無変更。マスクを 1 つも作らずに消しゴムを抜ければ通常表示は `fs_cache`
  に戻るので、**元の透明画像がそのまま保持される** (= 加工しなければ破壊しない)。
- 結果として MI-GAN と diffusion フォールバックの出力 alpha も一致する (P3-8 の非一貫も解消)。

### 5.1 マスクのデータ構造 (ビットマップ + ベクタ)

マスクは 2 つのレイヤで構成される:

- **ビットマップ** (`Vec<bool>`): 筆 (Brush) / バケツ (Bucket) / 囲み (Lasso) での操作が直接ラスタライズされる。
  mask_db の `mask_data` 列 (1bit/pixel + deflate 圧縮) に保存。
- **ベクタ** (`Vec<Shape>`): 直線 / 縦線 / 横線 / 矩形 / 楕円はオブジェクトとして保存される。
  各 Shape は `op = add | subtract` を持つ。描画モードで作った Shape は `add`、
  消去モードで作った Shape は `subtract` として保存される。mask_db の `vectors` 列
  (JSON) に保存。

消しゴム / 隠蔽加工 / 補正レイヤーの手動マスクには「1px拡張」「1px縮小」があり、
3x3 近傍の max / min でビットマップ本体だけを破壊的に編集する。ベクタ Shape は
この操作では変更せず、合成時に編集後のビットマップ下地へ従来どおり重ねる。

3 面のバケツは画像上の明示クリックで 1 回だけ実行する。「範囲の基準」は「画像の色」(既定) /
「描いたマスク」で、各ツールの `App` セッション内だけに保持する。「画像の色」はクリック画素との
最大チャンネル差が許容値以下の画素を対象とする。「描いたマスク」は合成済みマスクが書込値と
異なる画素を対象とする。消しゴム / 隠蔽加工はビットマップに Shape を作成順で加算 / 減算した結果、
補正レイヤーは現在の書込み対象の alpha を `>= 0.5` で 2 値化して Shape を合成した結果を参照する。
補正レイヤーの追加 / 削除マスク編集中は対象そのものを使い、他のマスクやレイヤーの反転フラグを
参照しない。描画時は既存マスク、消去時はマスクのない部分が壁になる。クリック画素が既に書込値と
同じならマスクと履歴を変えず理由を表示する。閉じていない範囲は画像端まで到達し得る。
「描いたマスク」では色差許容値だけを無効化し、値は保持する。設定 DB / プリセットは変えない。
両基準とも同じ領域決定処理を使う。「塗る範囲」は全体 / 隣接のみ / 長方形 /
楕円 / 円の 5 択で、図形 3 モードは背景の外部接続を 8 近傍で判定し、region 面積に対する
個々の穴の比率が「隙間の許容」以下のものだけを埋める (0..=50%、既定 10%、0 は穴埋めなし)。
長方形は原寸のクリック位置で断面を 0.5 度刻みに測る。最短断面を基本としつつ、クリック位置が
角寄りでも辺に沿う候補を失わないよう角度幅の局所最小も残し、その幅を固定して両方向へ追跡する。
T 字や交差による幅程度までの短い広がりは通過し、幅より外側への接続が幅程度以上続く場合は
広い接続先の手前で止める。角度候補間では追跡できた長方形の面積が最大のものを選ぶ。
楕円 / 円はクリック位置を含み領域内に収まる最大面積の指定図形へ整形する。楕円モードでは同じ
クリック位置の円候補も原寸で比較し、円モードより小さい面積を返さない。重なり部分のクリックで
複数候補が成立する場合は面積が大きい方を選ぶ。**意図した挙動 (2026-08-21 利用者判断)** として、
楕円 / 円はクリック位置を含み region に収まる最大面積を優先するため、細い部分でつながった先の
広い region まで楕円が伸びる場合がある。「画像の色」で狭めたいときは「隙間の許容」と「色差の許容値」を下げる
(両方 0 で意図どおりの範囲になることを確認済み)。図形が退化して成立しない場合はマスクを変えず、整形前の選択範囲を黄色で
約 1 秒表示して漏れ止めなどの見直しを案内する (色差許容値は「画像の色」のみ)。
漏れ止めは全体以外で有効。「はみ出し」は全 5 モードで 0..=8px (既定 1.0px) を共有し、図形では
確定図形の半径を広げる。全体 / 隣接のみでは漏れ止めまで含めて確定した region から指定距離以内を
色差条件で再制限せず描画 / 消去対象へ加える。0px では距離計算を行わず従来 region と完全に一致する。
適用順は「領域決定 → はみ出し → ビットマップ書き込み」。隙間の許容は図形 3 モードだけで有効。
色サンプル元は消しゴムが `erase_base_cache`、
補正レイヤーが `current_local_adjust_source_pixels`、隠蔽加工が
`current_conceal_source_pixels`。「画像の色」では Shape を塗り範囲の障壁にしない。
どちらの基準も書き換えるのはビットマップ / alpha 本体だけで、Shape は変更しない。
そのため `subtract` Shape 内を塗っても合成時に再び抜け、`add` Shape 自体はバケツで消せない。
Shape による描画 / 消去は両基準とも残る。
1 回の適用は Undo 1 手とし、保存形式は変えない。補正レイヤーは境界筆と同じ
`local_adjust_edge_brush_tolerance` を共用し、色差の基準を 1 つに保つ。

MI-GAN / diffusion に渡す最終マスクと、オーバーレイ描画に使うマスクは、
**毎回ビットマップとベクタを合成した結果 (`composite_mask`)**。
合成順序は「ビットマップ下地 → ベクタ Shape を作成順に適用」で固定。
`add` Shape はマスクを足し、`subtract` Shape はそれ以前のビットマップ/Shape 結果を
削り取る。消去モードで矩形や楕円を重ねても、既存 Shape 自体は削除されない。
ビットマップが空でも、ベクタが残っていればエントリは保存されたままになる
(`mask_db.set` の削除判定は「ビットマップ全 false **かつ** ベクタ空」)。

サイドカー (`mimageviewer.dat`) の `SidecarMask` も `vectors` フィールド (JSON 配列)
を持ち、中央 DB と同じ形式でミラーされる。

### 5.2 ベクタオブジェクトの編集

**選択ツール (`S` キー、または左パネル「選択」ボタン)** に切り替えてベクタ本体をクリックすると選択状態になり:

- 未選択のベクタも編集用アウトラインで表示する。`add` は橙、`subtract` は水色の枠で示す
  (合成マスク上では `subtract` が透明になるため、存在確認用の補助表示として別レイヤーに描く)
- ドラッグ: 平行移動 (Pan)
- 直線の両端: 端点ドラッグで始点/終点の位置変更
- 直線の中点付近の菱形ハンドル: 太さ変更
- 矩形/楕円の角・辺ハンドル: サイズ変更、回転ハンドル: 回転
- `Shift`+ハンドル: 端点角度 / 回転角スナップ、矩形/楕円の角リサイズを等比化
- `Alt`+ハンドル: 矩形/楕円を中心固定でリサイズ
- `Del`: 選択オブジェクトを削除
- `Esc`: 選択中は選択解除、未選択なら消しゴムは補完して終了、隠蔽加工は DB 保存して終了
- 他ツールに切り替えると自動で選択解除。ただし描画直後に `S` で選択ツールへ入る場合は、
  自動選択された Shape をそのまま保持してハンドル編集に移れる

描画系ツールでは任意のベクタ選択は行わない。ただし直近に描いた自動選択 Shape の
ハンドル上をクリックした場合だけ、そのツールのまま微調整できる。

消しゴム / 隠蔽加工 / 補正レイヤーでは、筆系ツールを選びキャンバス上で `Shift+ホイール` を
回すと筆半径を変更する。1 ノッチは約 1.1 倍 / 1.1 分の 1 とし、小さい側でも最低 1px 動かして
各パネルスライダーの範囲へクランプする。補正レイヤーでは通常筆、境界筆、隙間補完が同じ半径を使う。
この入力は筆系ツールかつキャンバス上のときだけ消費し、筆以外やパネル上では従来のホイール経路へ
残す。Ctrl+ドラッグやその他のホイールで筆サイズ・線幅・縦横線の傾きは変えない。
消しゴム / 隠蔽加工の画像上の通常ホイールと `Ctrl+ホイール` は表示ズーム、パネル上の通常ホイールは
パネルスクロールに使う。線のサイズはパネルスライダー、作成後の形状調整は選択ツールのハンドルで行う。

### 5.3 マスク全体の平行移動・回転

選択が無い状態で矢印キー / `[` / `]` を押すと、**ビットマップとベクタすべてをまとめて**変換する。
偶数ページのスキャンゴミ補正で、位置/角度を微調整してから F7/F8 で再適用する用途。

| キー | 動作 |
| --- | --- |
| 矢印 | 1 px 平行移動 |
| Ctrl+矢印 | 10 px 平行移動 |
| `[` / `]` | ±0.1° 回転 (中心回り) |
| Ctrl+`[` / `]` | ±1° 回転 |

倍率キーは平行移動・回転とも **Ctrl** に統一している。`[` / `]` は Shift+ が
論理キー `{` / `}` に化けて `Key::OpenBracket` / `CloseBracket` にマッチしない
(JIS・US 共通) ため Ctrl にせざるを得ず、矢印キーの方も揃えた。

ビットマップは nearest-neighbor で回転するため、累積回転で若干劣化する (割り切り)。
ベクタは端点を厳密に回転させるので劣化しない。画像外にシフトした部分はクリップ。

### 5.4 マスクスロットと F7〜F10 クイック適用

スロット 1/2 に「現在のマスク (ビットマップ + ベクタ)」を保存できる
(`__slot_1` / `__slot_2` のキーで mask_db に格納)。

- 消しゴムモード内の「ロード」ボタン: 現在のマスク/ベクタを**スロットの内容で差し替える** (上書き)。
  直前の状態は Ctrl+Z で戻せる。OR マージにすると偶数/奇数ページを取り違えたときに
  旧マスクが残って過剰マスクになるため、差し替え仕様にしている (2026-04 仕様)。
- **フルスクリーン表示中の F7/F8**: `apply_slot_in_viewing_mode` — 消しゴムスロットの内容で現ページの
  マスクを**差し替えて** DB へ保存し、MI-GAN で inpaint → `erase_result_cache` に格納する。
  `fs_cache` は raw のまま維持し、generation key で古い inpaint 結果を stale 化する。
  消しゴムモードに入らずワンキーで適用できる経路。既存マスクがあっても上書きなので、
  別スロットを再 F7/F8 するだけで直せる。
- **グリッド画面での F7/F8**: `apply_slot_to_selection` — チェック中のサムネイル (なければ選択
  中 1 枚) にスロットを一括で配布。inpaint はその場で走らせず、**各ページを次回フルスクリーンで
  開いたときに `auto_apply_saved_mask` で自動適用**される。DB への書き込みはスロットの元サイズ
  のまま行い、読み出し側で `get_full` が画像サイズに合わせてリスケールする。
- **フルスクリーン表示中の F9/F10**: `apply_conceal_slot_in_viewing_mode` — 隠蔽スロットの内容で
  現ページの隠蔽マスクを差し替えて DB へ保存し、`conceal_cache` を破棄する。隠蔽加工は
  表示パイプラインで合成されるため worker は起動しない。
- **グリッド画面での F9/F10**: `apply_conceal_slot_to_selection` — チェック中のサムネイル
  (なければ選択中 1 枚) に隠蔽スロットを一括で配布する。
- **Shift+F7/F8 / Shift+F9/F10**: 対象ページから適用済みの消しゴム / 隠蔽マスクを削除する。
  スロットそのものは削除しない。

### 5.5 マスク保有ページのバッジ

サムネイル左上に、ページ個別補正の青「補」バッジと並んで、消しゴムマスクがあるページには
オレンジ系の「消」バッジが表示される。

判定用の `App::mask_pages: HashSet<usize>` をフォルダロード時に `mask_db::load_mask_keys` で
一括取得する (スロットキー `__slot_*` は除外)。`save_mask_with_sidecar` /
`delete_mask_with_sidecar` / `apply_slot_to_selection` の書き込み経路でこの集合も
同時に更新する。

---

## 6. 新しい補正項目を追加する時

チェックリスト:

- [ ] `AdjustParams` に新フィールド追加 (デフォルト値は「効果なし」)
- [ ] `apply_adjustments_fast` の適用順序を決めてその中に挟む
- [ ] LUT で済むか、f32 パイプラインが必要かを判断 (必要なら `temperature != 0` 判定に合流)
- [ ] UI パネル (`ui_adjustment_panel.rs::draw_sliders`) にスライダー追加
- [ ] 変更検出は `draw_sliders` が `(changed, dragging)` を返すので追加対応不要
- [ ] `AdjustParams` の JSON シリアライズ互換性を確認 (`#[serde(default)]` 等)
- [ ] **サムネイルにも色調として乗る**: `apply_adjustments_fast` に相乗りするため、
  色系であれば `thumb_adjust_tex` 経由で自動適用される。`is_color_identity()` の
  判定に参加するよう、新フィールドのデフォルトは「効果なし」にしておくこと
  (そうでないとサムネが常時再生成される)。
- [ ] **final pipeline 専用の項目** (smart_sharpen / colorize / Creative LUT /
  post_filter のようにサムネへ乗せない
  もの) は逆に `is_color_identity()` へ参加させず、`is_identity()` と
  `hash_adjust_final_params` にだけ追加する (§2.7 のシャープ化が実例)。

---

## 7. AI モジュールの構成

§1.1073 段2 (実装担当の自己確認、コンパイル・テストは設計担当待ち):
`ai::upscale_slots` が5枠の `Size` / `ImageType`、共通 owner、Ready/Preparing の受付、
要求ごとの不変の写しと正準寸法を持つ。保存値は `select:1`〜`select:5` を追加するだけで、
`AdjustParams.upscale_model: Option<String>` は変えない。範囲外・壊れた文字列は Unknown のまま保存する。
有効番号の空枠、拡大しない指定、未登録・モード対象外のモデルは `upscale_unselected` を持つ正常な no-op。
ページの情報欄は `AiResultInfo::note()`、通知は別の `toast_note()` を使う。
通常の no-op は注記だけとし、選択の通知は未取得・スクリプト失敗だけに限定する。
白黒漫画の従来の通知は維持する。HUD の矢印の右は枠の拡大結果だけを示し、ノイズ除去は別に併記する。
選択は色調補正後の worker だけで行い、白黒漫画の重ね・実入力のサイズ上限を先に適用する。
画像タイプは Auto と同じ画素・判別関数を使うので、経路や見開きの左右で結果が違い得る。

§1.1073 段1: `ai::model_catalog` が通常の拡大5種とDeJPGの登録表を持ち、ID・表示名・倍率・精度・
バックエンド別タイル・置き場・モード・常駐の組・TensorRT対象・メニュー順を共有する。
白黒漫画14種の正本は `mangajanai_addon::MODELS` のまま。
保存形式は `Option<String>` を維持し、`AdjustParams::upscale_request()` が
`UpscaleRequest::{None, Auto, Model, Unknown}` に変換する。未知値は保存したまま要求なしとして扱う。
`PreparedModel` は解決済みパス・倍率・タイル・入出力精度を値で保持し、推論はIDから引き直さない。
タイル出力は両バックエンドで `[1, 3, T×s, T×s]`・精度・要素数を厳密に検査する。
既存の保存文字列・モデル選択・キャッシュ鍵の入力は変えない。

§1.969: `Settings.manga_upscale_size_limit` は直接の `AiProcessSizeLimit` で、欠落時は 4096 x 2048 未満。
白黒漫画の実効上限は通常と白黒漫画の上限の長辺・短辺それぞれの最大値。
画素なしの受付は重ね方・機能モード・導入 snapshot を共通の純関数へ渡し、高画質かつ導入済み／確認中なら実効上限を使う。
確認中はサイズによる終端より先に準備中にする。worker の確定では実際に白黒漫画モデルを選んだページだけ実効上限を使い、
カラーや通常モデルへの代替では通常の上限へ戻す。上限外も理由を持つ正常な Ready として live／retained に保持し、先読みの再投入を止める。
ノイズ除去の上限は独立のまま。パノラマの AI による停止は、確定で拡大もノイズ除去も無い場合だけ解除する。
PDF の原寸描き直し・ズーム・±10% の収束は重ね方によらず通常の上限を使う。保存済み `edit_size` による PDF 保持結果の適合契約も維持する。
共通 color/AI・最終合成のハッシュ、実体化の指紋、Remote の内部鍵と完了 identity には要求に関係する上限だけを入れる。
通常・ノイズ除去・白黒漫画のどの上限の変更でも `apply_ai_size_limit_change` で全 context の final AI・失敗・未完了・最終合成を破棄する。
表示中の別窓も非投影中は bundle を直接失効させ、最終効果・注釈の未完了には取り消しを通知してから捨てる。
共有の保持 AI は全体で1回だけ破棄する。原本／編集の worker、位置・回転・パン・連結読みの橋渡し、表示の採用規則は変えない。
詳しくは [確定設計 §12](mangajanai-925-plan.md#122-規則)。

MangaJaNai の TensorRT エンジンは別の追加アドオンで管理する (§1.948)。モデルの snapshot の型・比較・generation は維持し、
エンジンの snapshot と組にした `MangaAdmitted` を通常表示・先読みの enqueue 前、本と実体化の admit 完了、Remote の model epoch 計算前に固定する。
エンジンが Checking の場合は待たず DirectML。エンジン状態を `hash_adjust_color_ai_params` には含めず、Remote は既存の経路の世代を epoch に反映する。
倍率とタイルは具体モデルの契約から決める。MangaJaNai の 14 種だけは DirectML・CPU・TensorRT 共通で 2 倍が 512、4 倍が 256、重なりは 32 のまま。
worker 用の事前の DirectML セッション・倍率検出推論は不要で、
local/fallback のときだけ同じ受付時の ONNX を読む。詳しくは [§1.948 §4・§11](mangajanai-trt-948-plan.md) を参照。

`ai::upscale_selection` がMangaJaNaiの論理選択・受付・具体モデルの解決を一元化する。
`mangajanai_addon` のGUI所有workerから受付時Snapshotを取得し、画素が必要な判定は色調補正後のworkerで行う。
`ui_mangajanai` の選択部品は選択の要求を返し、Appの共通受付が未導入なら取得画面へ渡す。
許容量の編集はカラー化と共通の部品を使い、変更・dragging を既存の補正編集経路へ渡す。
`MangaSetup` は取得画面のownerだけを保持し、選択を保留・再実行しない。リモートは表示専用で、値の編集では保存値を保持する。

§1.977: `AdjustParams.manga_levels_strength: u8` は濃淡の自動補正（0〜100%、既定100）。
許容量と異なりMono/Allの両方で有効。欠けた保存値は100、読み込みは上限100へ丸め、保存時は既定を省略する。
重ね方なし・未知値の強さは休眠し、保存・比較・出力用paramsでは既定へ正規化する。既存の補正JSONを読み替えるためDBの作り直しは不要。
`ai_settings_eq` と最終段だけの変更の判定、`AdjustmentParameterEdit`、共通ハッシュ、prepared editの採用照合、
保持AI/PDF、実体化指紋、Remoteのnative/合成/完了照合とsupersessionまで同じ実効値を使う。
App・本・Remoteの確定paramsから `FinalAiExecutionRequest` に渡し、`execute_selected_final_ai` の読込済み白黒漫画モデルへ渡す直前、
背景合成・デノイズ後に1回だけ補正する。0はRGBを維持し、1以上は輝度を強さで混ぜてR=G=Bにする（範囲16未満でも灰色化）。
カラー化と基準点の計算を共有し、標本は元画像の透明度16以上だけ。カラー化の計算・出力、モデルの判定位置と失敗/取消の規則は変えない。
UIの変更・draggingは既存の保存/Undo経路に渡す。Remoteはpublic wireに追加せず、PC側の設定へ公開項目の差分を重ねて強さを保持する。
詳細と実装・未実施の検証は [MangaJaNai設計 §13](mangajanai-925-plan.md#13-白黒漫画モデルの濃淡の自動補正-19772026-12-03-設計v5120-向け)。

`src/ai/` 以下:

| ファイル | 役割 |
| --- | --- |
| `runtime.rs` | ONNX Runtime (ort) + DirectML EP の初期化、セッションキャッシュ |
| `model_catalog.rs` | 通常の拡大5種とDeJPGの固定の性質・置き場を一元化 |
| `user_upscale_registry.rs` / `user_upscale_registry/` | 持ち込みモデルの登録情報、コピー・検査・保存・論理削除と起動時の掃除 (§1.1073 段3、検証待ち) |
| `model_manager.rs` | exe 埋め込みモデルを `%APPDATA%/mimageviewer/models/` に展開 |
| `upscale.rs` | タイル分割 + オーバーラップブレンド (2x/4x モデル) |
| `denoise.rs` | 1x ノイズ除去 (タイル推論は upscale を流用) |
| `ui_erase.rs` | MI-GAN によるマスク領域 inpaint (`InpaintMiGan` モデルを直接 `with_session` で呼び出し)。見開き中央ギャップ補完は精度不足で削除済み (タグ `v0.6.0-with-spread-inpaint` 参照) |
| `classify.rs` | 画像種別分類 (ヒューリスティクス、Illustration/Comic/RealLife) |
| `detect.rs` | 同梱 YuNet と BYO の Ultralytics detect / segment の前処理・推論・箱と輪郭パッチの読み取り。ツールを知らない検出層 |
| `detector_catalog.rs` | worker 内の検出器一覧・json と ONNX のメタデータの検査。App 共通の一覧と、検出時の不変な要求に渡す情報 |

固定のモデルは `ModelKind`、持ち込みを含む実行の識別は `UpscaleModelRef` を使う (§1.1073 段3)。
セッションは最初の推論時に遅延生成され、不要なものを共通の lease/LRU で解放する (runtime.rs)。

自動検出（§1.914）は `ModelKind` を増やさず、同梱 YuNet と BYO を `AiRuntime` の外部モデル表で扱う。
鍵はパス・ファイルサイズ・更新時刻、FIFO 最大 2 件、DirectML / CPU で TensorRT は登録しない。
一覧読み取り専用の CPU・最適化なし Session は別に作って閉じ、表に入れない。図形と輪郭パッチの追加は
消しゴム・隠蔽加工・補正レイヤーの既存の 1 編集へまとめ、該当ページだけの失効を使う。補正と表示の適用順は変えない。
実装・未実施の検証は [自動検出計画 §23](auto-conceal-detection-plan.md) を参照。

---

## 8. UI / UX メモ

### 8.1 ページ切替時のトースト

`open_fullscreen(idx)` 時、`adjustment_page_params` に該当 idx が含まれていれば
右上に `ページ補正適用` トーストを 1.2 秒表示する
(`FEEDBACK_TOAST_DURATION`, `ui_fullscreen.rs:46`)。

### 8.2 サムネイルの補正済みバッジ

グリッド表示で個別補正があるページの左上に青い「補」バッジを表示する
(`draw_cell` の `has_page_override` フラグ)。

### 8.3 フルスクリーン左ホバーパネル

フルスクリーンの左端 / 上端 / 右端ホバーで開く左パネルに、
`画像補正 / 表示トリム / ブックマーク` の 3 タブを置く。選択タブは `Settings::fullscreen_left_panel_tab`
へ保存し、次回起動後も同じタブで開く。上部ホバーバーには画像補正専用の 🎨 ボタンを置かない。

縦・横の連結読みでもこの 3 タブを利用できる。補正対象はシークバーとページ番号表示が示す
現在ページを基準に決まり、見開きユニットでは `adjust_spread_target` で選択した左または右の
片側だけを対象にする。左パネルを開いている間は対象ページを枠線で示す。

U / N / T、Ctrl+数字、Ctrl+Alt+数字、Ctrl+Backspace の補正系ショートカットも連結読みで
利用できる。見開きユニットでは、補正パネルと違い、表示中の 2 ページの両方に同じ変更を書く
(§1.959、[spread-adjust-shortcut-959-plan.md](spread-adjust-shortcut-959-plan.md))。消しゴム、補正レイヤー、隠蔽加工、
切り取り、テキスト注釈、エクスポートの加工機能はページ単位モード専用で、連結読み中は
「ページ単位モードでのみ使用できます」と表示して無効化する。

### 8.4 補正レイヤー編集時の表示補助

補正レイヤーパネルでは、`元画像 [Q]` と `マスク [W]` トグルを `local_adjust_lab`
と同じ位置に置く。`Q` は補正レイヤー直前の入力画像 (消しゴム結果があればそれを含む)、
`W` は選択中レイヤーのマスクを表示する。`Ctrl` 押下中は一時的に元画像表示、
`Ctrl+Shift` 押下中は選択中レイヤーだけを除外した補正結果を非同期に生成して表示する。
生成中は補正レイヤー直前の入力画像を表示し、完了後に差し替える。`Alt` 押下中は
マスク表示状態を一時反転する。

画像上の位置ハンドルを持つ効果は、中心点だけでなく効果範囲のガイドも描画する。
半径系・光源系はリングや光源範囲を表示し、TiltShift は焦点幅とぼかし境界の
ハンドルを画像上で直接ドラッグできる。TiltShift の範囲作成モードでは、
画像上のドラッグで初期範囲を作成する。
`ColorFill` / `ColorOverlay` の線形・円形グラデーションも効果位置ハンドルの対象で、
線形は開始・終了ハンドル、円形は中心・半径ハンドルを表示する。角度だけで保持している
線形グラデーションは表示時に端点へ変換し、端点をドラッグした時点でカスタム端点指定へ
切り替える。半径ハンドルは大きい半径で画像外に出ても掴めるよう、半径ドラッグだけは
画像外の正規化座標を許可する。

補正レイヤーの独立パネルと効果パラメータの popup / combo box は常に dark theme で描画する。
egui の popup は別レイヤーで生成されるため、パネルの `Visuals::dark()` だけでなく
`ThemePreference::Dark` も一時的に適用する。

---

## 8.X 画像補正 / 補正レイヤーの Undo / Redo (v0.8.1+)

改名・本のページ移動後は、UndoStack が Undo / Redo のパスを同時に付け替える。
完全一致・配下 (`/`)・書庫内 (`::`) を対象に最長の旧パスを優先し、入れ替えも二重適用しない。
旧パスに該当せず新パスだけに該当する履歴と、削除済み対象の履歴は、その項目だけ除く。
大文字小文字だけの改名は綴りを更新して保持する。保存座標を確定できない項目は除く。
未確定のタグ履歴にも、受付後の改名・削除を発生順に適用してから積む。
整理の Move は、操作後に worker が元の場所から消えたと確認した依頼元の履歴だけを除く。
同じ名前へのコピー・書き出しの上書きでは、タグ・★・編集記録がそのパスに残るため履歴も保持する。
名前変更の DB 引き継ぎ中は履歴を保持して Undo / Redo を受け付けず、案内を表示する。
一覧や入力によらず同じ対象へ戻す (K1)。既存の一覧再採用による履歴クリアは維持する。

`Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) でフルスクリーン中の画像補正操作と補正レイヤー操作を取り消せる。
履歴は [`crate::undo_stack::UndoStack`](../src/undo_stack.rs) に積まれ、
レーティング・タグの Undo と同じスタックを共有する。通常補正は `UndoEntry::Adjustment`、
補正レイヤーは `UndoEntry::LocalAdjustment` として記録する。

### 取り消し対象

- 左パネルの全スライダー / ラジオ / コンボボックス / リセット↩ボタン (= `set_page_params` 経由のページ個別更新)
- アクションボタン: 「お気に入り標準にする / 解除」「標準にする」「個別設定を解除」
  (= `set_favorite_default` / `apply_favorite_defaults_after_admission` / `copy_params_to_global` /
  `clear_page_params` 経由)
- ホットキー: U / Shift+U / Alt+U (アップスケール循環)、N (デノイズトグル)、
  T / Shift+T / Alt+T (ポストフィルタ循環)、Q / Ctrl+Backspace (個別解除)
- 保存スロット適用: Ctrl+1〜9 / Ctrl+0、左パネルのスロットボタン
- 補正レイヤー: レイヤー追加/削除/全削除、ON/OFF、効果パラメータ編集、
  効果コピー/ペースト/リセット、LUT 読み込み、カラー/グラデーション/位置ハンドル/手描きマスクのキャンバス操作

### スコープ表現 ([`AdjustUndoScope`](../src/undo_stack.rs))

```rust
enum AdjustUndoScope {
    Page(usize),       // キー取得不可のlegacy退避先
    PageKey(PageAdjustmentTarget), // 通常のページ補正。適用ごとに現一覧で解決
    Favorite(Uuid),    // adjustment_favorite_params[uuid]
    Global,            // settings.global_preset
}

struct AdjustmentChange {
    scope: AdjustUndoScope,
    before: Option<AdjustParams>,  // None = エントリ無し (Page / Favorite のみ)
    after: Option<AdjustParams>,
}

struct LocalAdjustmentChange {
    idx: usize,
    before: Vec<LocalAdjustmentLayer>, // empty = 補正レイヤーなし
    after: Vec<LocalAdjustmentLayer>,
}
```

現行の通常補正Undoは既に `PageKey` を使用し、一覧外のページも元の安定キーへ復元する。
「全画像を揃える」は同じ保存トランザクションで確定した前後の値も記録し、索引にまだ投影されていない個別設定も Undo で戻す。
対象キー集合は変更値と別に保持し、保存値が変わらないキーも含めてメモリの差分を重ねて記録しない (復元するのは実効値)。
一方、補正レイヤーUndoの `idx` と編集中セッションの対象には再配置時の所有問題が残る。
§1.372の [編集owner設計案](page-adjustment-owner-plan.md) はその差を明記している。
同案は設計レビュー待ちであり、local Undo／draftの新設計を実装済みとは扱わない。

`Global` スコープは常に `Some` (`settings.global_preset` は Optional ではない)。
`Page` / `Favorite` の `None` は「そのスコープにエントリが存在しない =
下層 (Favorite default / Global) にフォールバック」を表す。

### 適用ロジック (`apply_adjustment_changes_in_order`)

連続する `Page` / `PageKey` を同じ区間へ集め、`restore_page_params_for_targets` で
計画・DB保存・runtime反映・accepted publishを行う。`Page(Some)` は通常の
スライダー / スロット適用と同じ `clear_caches_for_param_change(old, new)` も通す。
1件の `set_page_params` 単体は軽量な表示キャッシュ無効化までを担当し、
final pipeline / AI cache の差分分類は従来どおり呼び出し側責務。

`Page(None)` は1件の解除と同じruntime反映、お気に入りとグローバルは
`set_favorite_default` / `apply_favorite_defaults_after_admission` / `copy_params_to_global` を使う。
これらの経路は通常操作と同じ副作用に乗せ、Undo 用に別の永続化経路を作らない。

補正レイヤーは `apply_local_adjustment_change_to_app` で `before` / `after` の
`Vec<LocalAdjustmentLayer>` を `set_local_adjust_layers_for_idx` へ戻す。これにより
`local_adjust.db` 更新、`local_adjust_pages` バッジ集合、`local_adjust_generation` bump、
`local_adjust_cache` / 下流 `conceal_cache` の無効化が通常操作と同じ経路で走る。

### スライダードラッグの取り扱い (drag-release granularity)

旧実装はスライダードラッグ中に毎フレーム `set_page_params` を呼んでいたため、
60 frames/sec の DB UPSERT + サイドカー XMP 書き込み + キャッシュクリアが発生して
いた。Undo 機能と一緒に以下のように改修:

- `App::adjustment_drag_session: Option<AdjustmentDragSession>` を追加
- 状態遷移:
  - drag 開始フレーム (`prev_dragging=false && curr_dragging=true`):
    `before = adjustment_page_params.get(&fs_idx).cloned()` をスナップショットして
    session を立てる。
  - drag 中 (`is_dragging=true`): `adjustment_page_params[fs_idx] = edit_params`
    だけ更新 (DB / サイドカー書き込みなし)。色調キャッシュは毎フレームクリアして
    リアルタイムプレビューは維持。
  - drag 終了フレーム (`prev_dragging=true && curr_dragging=false`): session を
    `take()` し、`set_page_params` を **1 回だけ** 呼んで永続化 + Undo エントリを 1 件
    プッシュ。
- 非ドラッグ変更 (ラジオ / コンボ / リセット↩ボタン) は drag セッション無視で
  即時 `set_page_params` + Undo プッシュ (1 操作 = 1 エントリ)。

これにより、CRT エミュレーションのような細かい調整も「1 つ前に戻す」が直感的に
効く + DB 負荷も大幅減 (60 writes/sec → 1 write/release)。

### 履歴クリア境界

`App::clear_meta_undo` で undo / redo 両方を破棄。呼び出し箇所:

- `load_folder` (フォルダ移動)
- `open_fullscreen` (グリッド → フルスクリーン、フルスクリーン中の画像移動)
- `close_fullscreen` (フルスクリーン → グリッド)
- `enter_erase_mode` / `reset_erase_mode` (消しゴムモード遷移)

消しゴムモード中は `erase_undo_stack` (バイトマップスナップショット) が
`Ctrl+Z` を担当するため、行き来の境界で履歴をクリアして文脈を分離する。

`clear_meta_undo` は `adjustment_drag_session` も `None` にリセットするので、
ドラッグ中に境界を跨いでも進行中セッションが残骸として残らない。
補正レイヤーのキャンバスドラッグ / 手描きブラシは開始前レイヤー配列を
`local_adjust_canvas_drag_before_layers` / `local_adjust_mask_brush_before_layers` に保持し、
release 時に 1 Undo として確定する。モード終了・フォルダ切替・360 モード開始では
これらの一時状態も破棄する。

### 副作用に乗る点

- `set_page_params` の **「ページ個別が effective_default と一致するなら個別を削除」**
  正規化は Undo 経路でも有効。`before` に `Some(p)` で記録された値を再適用しても、
  もし `p` が現在の effective_default と一致するなら個別エントリは作られず削除される。
  この振る舞いは normal 操作と同じなので一貫性がある。
- `set_favorite_default` / `apply_favorite_defaults_after_admission` は内部で「冗長になった個別を削除」
  処理を行う (Codex P2 対応)。Undo で巻き戻したときも同じロジックが走るので、
  状態は always 正しい不変条件を保つ。

---

## 9. フォルダ側サイドカーバックアップ

ページ個別補正 (`adjustment.db`) と消しゴムマスク (`mask.db`) は、中央 DB だけだと
「フォルダを別ドライブへ移動するとパスキーが無効化されて設定が失われる」という弱点がある。
これを補うため、各ユーザーフォルダ直下に `mimageviewer.dat` (Hidden+System 属性の JSON)
をバックアップとして配置する。

### 9.1 ミラーの原則

- **中央 DB が authoritative**。サイドカーはあくまでバックアップ。
- **すべての書き込みはミラー**: DB 更新と同じタイミングでメモリ上のサイドカー表現
  (`App::sidecars`) を更新し dirty フラグを立てる。
- crop の `export_crop` は矩形だけでなく作成時ラスタの `source_size` も含めてミラーし、
  フォルダ移動後や PDF の別解像度レンダでも同じ領域を復元する。
- **実ディスク書き込みのタイミング**:
  1. フォルダ切替時 (`start_loading_items` 冒頭で `flush_all_sidecars`)
  2. アプリ正常終了時 (`on_exit` 内)
  3. 5 秒アイドル時 (毎フレーム `flush_idle_sidecars` で `is_dirty && now - last_change >= 5s` を判定)
- **読み込み**: `start_loading_items` 内で `import_sidecar_to_dbs` が走り、中央 DB に無い
  エントリだけサイドカーからインポートする (冪等)。

### 9.2 キー規則

サイドカー内のエントリはフォルダ**相対**キーで保存する (絶対パスにすると移動で意味が消えるため):

| GridItem         | サイドカー置き場       | 相対キー                                      |
| ---------------- | ---------------------- | --------------------------------------------- |
| `Image(p)`       | `p.parent()`           | `"{filename_lower}"`                          |
| `ZipImage`       | `zip_path.parent()`    | `"{zip_filename_lower}::{entry_name_lower}"`  |
| `PdfPage`        | `pdf_path.parent()`    | `"{pdf_filename_lower}::page_{n}"`            |

これらは `App::page_path_key` が返す絶対 DB キーと 1:1 で対応する。ヘルパー:

- `App::sidecar_folder(idx)` → 置き場
- `App::sidecar_relative_key(idx)` → 相対キー
- `sidecar::reconstruct_image_key(folder, rel)` / `reconstruct_virtual_key(folder, rel)` → 絶対 DB キー再構成

**キーの整合性はユニットテストで担保**。`adjustment_db::normalize_path` の挙動と揃っていないと
インポートで復元されない。

### 9.3 マスクの格納形式 (packed)

**画素ごとの値を JSON の数値配列で書かない。**[`crates/local-adjust-core/src/mask_codec.rs`](../crates/local-adjust-core/src/mask_codec.rs)
が `"<tag>:<count>:<base64(deflate(bytes))>"` へ詰める。

| 対象 | tag | バイト |
| --- | --- | --- |
| 被覆率 (`f32` 0..=1): `RasterMask` / `RasterVectorMask` / `SubjectMask` の `alpha`・`source_alpha` | `q8z` | 1 画素 1 バイト (`round(a * 255)`) |
| 領域ラベル (`u32`): `RegionMask.labels` | `u32z` | 1 画素 4 バイト (little-endian) |

`serde` のフィールド属性なので、**このレイヤー配列を持つ全ストアが同時にこの形式になる**
(`local_adjust.db` / `mimageviewer.dat` / 編集 bundle / メタデータ移送)。同じ知識を
4 か所へ書かないための配置。

- **量子化は 8bit**。ブラシは 0.0 / 1.0 しか書かないので 1bit でも無損失だが、
  `SubjectMask` はマッティングモデルの出力で連続値。1 つの符号化で両方を担うので、
  ぼかした境界が残るほうを選ぶ。2 値データなら deflate が潰すので容量差も出ない。
- `<count>` は要素数。deflate は途中で切れた入力を黙って受け入れて短い列を返すので、
  これが無いと書きかけのファイルがここでは通り、後段の添字アクセスで壊れる。

**旧形式 (v1.1.0〜v3.2.0) の読み込みと移行**:

- デコーダは数値配列も受け付ける (エンコーダだけが新しい)。旧形式を読むと
  `mask_codec::legacy_decode_count()` が進む。
- `SidecarFile::load` は count の変化を見て dirty を立て、次の書き出しで置き換える。
- `local_adjust_db::repack_legacy_masks` が起動時 worker で全行を走査し、旧形式だった
  行だけを書き戻したうえで VACUUM する。書き戻しは「読んだ内容から 1 バイトも
  変わっていない」ことを条件にするので、その間の保存を潰さない。
- 実測 (2026-08-26、利用者の実データ):

  | | 前 | 後 | 時間 |
  | --- | --- | --- | --- |
  | `local_adjust.db` (82 行 / 最大 1 行 93MB) | 959.0 MB | 2.7 MB | 5.2 s (worker) |
  | `d:\home\scan\comic\mimageviewer.dat` (415 items) | 733.9 MB | 0.6 MB | 読み 0.8s / 書き 0.3s |

  移行後の DB を元の DB と突き合わせて検証済み: 82 行・**1 億 5200 万個**の alpha を
  比較して最大誤差 0.00196 = **量子化 1 段の半分**ちょうど (= 丸め以外の変化なし)。
  ここで 0 でない値が出ていることが、実データに連続値のマスクが実在する証拠でもある
  —— 1bit を選んでいたら壊していた。検証スクリプトは
  `MIV_REPACK_DRY_RUN` / `MIV_SIDECAR_DRY_RUN` のテストと合わせて使う。

### 9.3.1 マスクの書き込みタイミング

消しゴムマスクは書き込みコストが大きい (1bit/pixel pack + deflate + JSON 埋め込み) ため、
**消しゴムモードの確定点でのみ** 書く:

1. `ESC` 終了 (ui_erase.rs の ESC ハンドラ内 `save_mask_with_sidecar`)
2. `E` 補完実行 (ui_erase.rs `execute_erase_inpaint` 内 `save_mask_with_sidecar`)
3. 「マスク全削除」ボタン (ui_erase.rs 内 `delete_mask_with_sidecar`)

ストローク毎の書き込みは行わない。中央 DB もサイドカーも同じタイミングでしか書かない。

隠蔽加工はモード終了・見開きの編集対象の切替で `finish_conceal_edit_for_current` を呼び、
テキスト注釈は既存の変更後 700 ms の debounce・モード終了・編集対象の切替で保存する。
§1.1449 からはアプリ終了 (Windows のサインアウトを含む) でも、前面の context が持つ編集中の
ページを、保存済みの記録と比較して変更があれば同じ確定処理で一度保存する (K1・K4)。隠蔽加工は塗りと図形を作業用寸法で合成した結果が空で、足す図形が一つも無い時に DB とサイドカーの項目を削除する。足す図形は異なる出力寸法で描かれることがあるため、合成が空でも保存する。テキスト注釈は空なら項目を削除する。
§1.1453 では隠蔽加工の作業用マスクの寸法を入場時に決める。記録がなければ編集元画像の寸法、
記録があれば元の縦横比を保つ整数倍 (長辺の比を四捨五入、最低 1、拡大後の長辺は 8192 以下) とする。
編集中に画像の解像度が変わっても作業用マスク・図形・Undo の寸法を保つ。
モード終了・見開き切替・アプリ終了のいずれも、保存済みの記録を作業用寸法に展開して比較し、
同じなら DB・サイドカーに書かない。変更した場合は作業用寸法で保存する。
見開きの左右が同じ編集キーなら作業用データを寸法ごと引き継ぎ、変更を保存したら両ページの印とキャッシュへ反映する。

表示・書き出しでは共通の合成関数を使う (K1)。画像とマスクの寸法が同じ時は、マスクに図形を合成した結果をそのまま使う (v6.9 と同じ)。
寸法が違う時 (拡大・縮小・縦横比の違いとも) は塗りを重なる出力画素へ転写し、保存順に図形を合成する。足す図形は、元の図形に少しでも触れる画素と、v6.9 の出力寸法へ変換した図形の走査描画で塗る画素をともに塗る。消す図形は、元の図形に画素全体が入り、かつ v6.9 の走査描画でも消える画素だけを消す。
元の図形との判定は出力画素をマスク座標へ移して f64 で行う (四角・線の頂点は f32 で求めるので、長辺 8192 までで 0.001 画素未満の計算誤差を除く)。v6.9 の PC 表示・書き出しの整数最近傍による塗りと図形の合成範囲を含む。旧リモートなどの f32 最近傍による境目の丸め誤差は引き継がない。空の合成結果でも記録があれば印を保持する。
編集時の筆・線・移動量等は入場時の画像画素を基準にする。新しい線の太さは画像の法線方向の倍率で換算し、マスクと入場時の画像の寸法が違う時の足す線は作業用マスク上で最低 2.0 画素とする。長さ 0 の直線は確定しない (横線・縦線はクリックでも全幅・全高に描く)。既存の細い図形はハンドルの下限で勝手に大きくしない。画像色バケツと自動検出は画像寸法から作業用寸法へ転写し、自動検出のパッチは塗られた画素に重なる作業用画素だけを直接塗る。
バケツによる消去は範囲に全体が含まれる画素だけを対象にする。描いたマスクのバケツは作業用寸法で動く。
スロットからの読み込みは入場と同じ整数倍の規則で寸法を決め、Undo/Redo は寸法も復元する。
編集のコピー・貼り付けは隠蔽加工の保存済み寸法を保持する。重ね表示は画像より大きいマスクを画像寸法にして、
部分更新も全体と同じ範囲の規則で作る。

**割り切り (統括了承):** 拡大して保存した PDF の再編集では配列・Undo が拡大時と同程度になり、サブ PC で性能を測る。
整数倍への丸めでは画像画素より最大 1.5 倍、長辺の上限付近では約 2 倍粗くなることがある。
縦横比の違う記録ではハンドルの当たり判定に縦横倍率の平均を使う。
小さく消した図形の穴は縮小表示や書き出しで埋まり得る。寸法が違う時、境目は元の図形と v6.9 の走査描画の範囲の外側に出力の最大約 1 画素広がることがある。編集時の走査描画で図形の数値の外まで塗られていた画素は、拡大時にはその分が塗られないことがある (v6.9 と同じ)。
元ファイルが小さくなってもマスク寸法は保持し、過去に欠けて保存された塗りは戻せない。
永続編集プレビューの版は上げず、旧プレビューは該当ページの編集結果が次に作り直されるまで残る。
更新履歴案: PDF などで解像度を変えて隠蔽加工を編集すると、細い塗りが欠けることがある問題を修正。
小さい解像度で表示・書き出しするときは、隠蔽範囲の境目が外側へ約 1 画素広がることがある。

編集中の定期保存は追加しない。消しゴムの未適用分は従来どおり破棄する。
トレイ退避ではこの終了時の確定処理を行わない。

### 9.3.2 サイドカーの書き出しは非同期 (`SidecarWriter`)

ディスクへ書くのは専用スレッド 1 本だけ。UI スレッドは `SidecarFile::queue_flush()` で
内容を渡して即座に戻る。

- **まだ届いていない内容は writer の pending に残り、`SidecarFile::load` がディスクより
  先にそれを見る**。これが read-after-write の成立条件なので、pending は
  プロセス内に 1 つ (`sidecar::WRITER`)。context ごとに分けない。
- 書いている最中に積み直された場合、完了処理は seq が一致するときだけ pending を外す。
  外してしまうと、次の job が走るまでの間だけ読み手が 1 つ前の内容を見る。
- 失敗したフォルダ (読み取り専用メディア等) は writer が folder 単位で覚え、以降積まない。
  `SidecarFile::disabled` は別概念 (**ディスク上の内容を上書きしてはいけない** = パース
  失敗・新しいバージョンが書いたファイル)。
- **待つのは終了経路だけ** (`PersistScope::ProcessIsStopping`)。待つ理由は「このあと
  プロセスが止まるので、積んだだけの書き込みが失われる」ことだけなので、トレイ退避のように
  プロセスが動き続ける経路では待たない (writer も読み手も生きたままで、読み手は pending を
  先に見る)。削除移行のように結果を報告する必要がある経路は `flush_blocking()`。
- UI スレッドが払うのは `items` の clone だけ。マスクはメモリ上では `Vec<f32>` のままなので
  これはゼロコストではない —— 実測で **415 items / 31.5M 画素の最大ケースが 38ms**
  (元の同期 flush は 6059ms)。`Arc<SidecarEntry>` にすればほぼ 0 にできるが、
  flush の契機は限られている (毎フレームではない) のでこの数字なら見合わない。

書き出しの契機:

| 契機 | 実装 |
| --- | --- |
| 編集ツールを抜けた | `App::flush_sidecars_when_page_edit_ends` (`page_edit_tool_owns_canvas` が true → false) |
| フォルダ切替 | `start_loading_items` の `flush_all_sidecars` |
| アプリ終了 | `persist_window_state_and_flush(ProcessIsStopping)` (+ 待つ) |
| トレイ退避 | `persist_window_state_and_flush(ProcessKeepsRunning)` (積むだけ) |
| 定期 (`PERIODIC_FLUSH_INTERVAL` = 10 分) | `App::flush_periodic_sidecars` |

定期フラッシュは**クラッシュ・電源断でしか使われない保険**なので頻度は低くてよい。
判定は「dirty になった時刻」からの経過で行う。最後の変更時刻から測ると、編集を
続けている限り一度も書かれない。

### 9.4 空になったファイル

サイドカーエントリは `{adjust?, mask?}` 構造。`adjust` と `mask` が両方 `None` になると
`items` マップから削除する。`items` が空のまま flush されると **ファイル自体を `remove_file`**
する (消しゴムマスクも全削除しないと空にはならないので、ユーザの明示的操作が前提)。
ファイル削除失敗は黙って無視。

### 9.5 設定トグル (`sidecar_backup_enabled`)

`Preferences > フォルダ > 設定のバックアップ` に配置。デフォルト ON。
OFF にすると **読み書き両方スキップ** (既存 `.dat` は削除しない)。単一の分岐点 (`App::sidecar_mut`
が `None` を返す) で済むので、デバッグ面でのコストは最小。

同じ `mimageviewer.dat` には、タグ用の任意バックアップ (`tag_sidecar_backup_enabled`、既定 OFF) も
同居できる。タグは `tags.db` が正本で、読み込み gate と sync 状態は補正・マスク系とは独立して管理する。
フォルダ自身のタグは sidecar へは書かず、`tags.db` と世代バックアップのみで保持する。

### 9.6 エラーハンドリング

読み取り専用メディアや権限不足で IO が失敗した場合:
- ログに 1 行書いて無視
- writer が folder 単位で失敗を覚え、以降そのフォルダへは積まない (ログ汚染防止)
- アプリ再起動でリセット

ユーザへのダイアログ表示はしない (視聴体験の邪魔になるため)。

### 9.7 テスト

サイドカーの動作は 3 層で自動テスト済み:

- **単体テスト**: `src/sidecar.rs` の `#[cfg(test)] mod tests` に 9 件
  (set/remove、空→削除、JSON ラウンドトリップ、キー再構成など)
- **統合テスト**: [tests/sidecar_import.rs](../tests/sidecar_import.rs) に 12 件
  - **フォルダ移動シナリオ**: 空 DB + サイドカー → DB に復元
  - 中央 DB が authoritative (既存エントリが上書きされない)
  - 部分的重複時の正しいスキップ/インポート振り分け
  - ZIP / PDF エントリのキー整合 (`adjustment_db::normalize_path` と一致)
  - サイドカー無しの no-op
  - 将来バージョンの `.dat` をインポートしない
  - 書き込み不能パスで panic しない
  - Hidden+System 属性付きファイルの再読込・上書き
- **手動 E2E**: フルスクリーン UI 経由での編集→フォルダ移動→復元までは
  [docs/e2e-smoke-test.md](e2e-smoke-test.md) を参照。

統合テストは `cargo test -p mimageviewer --test integration sidecar_import::` で 1 秒程度で走る。
GUI 起動を含まないため CI でも実行可能。テストの多くは
`AdjustmentDb::open_at` / `MaskDb::open_at` で一時 DB を作って隔離している
(デフォルトの `open()` は `%APPDATA%` を使うのでテスト用途には不向き)。
