# §1.1249 段 1 実装引継ぎ (2026-12-24)

段2の範囲・除外・入口一覧は [段2実装引継ぎ](dialog-stability-stage2-implementation.md) を参照。
以下の15窓・17ケース・88 Pendingは段1時点の記録。段2でPending分類を撤去した。

正本は [設計 r3](dialog-stability-test-plan.md)。製品挙動・配色・文言・配置の変更はない。
実装者によるソース照合まで。コンパイル、テスト、整形、ビルド、commit、製品起動は依頼に従い未実施。
独立レビュー済みという記録ではない。

## 構成

`src/app/tests/dialog_stability/` の `mod.rs` は共用の `typing::fixture` と
`HeadlessEpiIntegration` を使う。`probe.rs` は最後の pass の矩形・AccessKit を読む。
Window と Modal の層を Area ID で探し、Modal の画面全体の暗幕を測定対象から除く。
`cases_a.rs` と `cases_b.rs` が操作・状態を定義する。

15 窓、17 App ケース。content_restore は長い一覧と短い操作用、video_upscale は
Probing からの切替と Configure からの操作用に分けた。
inventory は 114 理由を 15 ケースあり・10 窓ではない・1 GPU 必須・88 Pending に分類する。
Pending の上限 88 は表から計算せず定数に固定。ケース名の参照とソースの理由も照合する。
KNOWN は製品挙動 5 件と行アンカー 4 件の計 9 エントリ、ALLOWED は空。
自己テストは故障 4 種、正常な窓の 2 種、累積差、例外・報告集約・choices の検証に加え、
今回の名前・操作順・スクロール検証を含む。既存の自己テストを削除せず、今回の回帰検証を追加する。

## 開き方と安全の根拠

押す・押さない選択部品と監査箇所の行番号はケース定義の各コメントに記載。
通常の実行・確定・削除・適用・外部リンクのボタンは押さない。

| 窓 | 開き方 | 安全の境界 |
| --- | --- | --- |
| help_ask | `help_ask::test_window`、Idle → Working → 固定回答 | session を起動せず、空の質問を保つ。受信口の sender だけ Context に保持 |
| content_restore | テスト用 Prompt に UI 行を 80 / 2 行設定 | 実復元の候補は空。行の選択とコピー元だけを変更し、復元・閉じるを押さない |
| preferences | `for_trt_ui_test`、General。Parallelism と General を読み取り切替 | 設定下書きだけ。ExplorerIntegration は描かず、確定しない。テーマは Light |
| folder_targets | テスト用 Counting → Confirm | traversal / AI の入口を呼ばず、固定 summary と空の channel を使う |
| thumb_quality | `tq.show` と固定の小さな CPU sample | sample loader を起動せず、slider・preview・適用を操作しない |
| favorites_editor | 空のお気に入り一覧、固定 cache と生きた空の受信口 | refresh worker を起動せず、tray と indexer の動作を変えるチェックは押さない |
| smart_folder_editor | 一時領域を指す定義 1 件と rule を設定して manager を開く | grouping / rule の値だけ。開く・削除・確定を押さない |
| subfolder_expansion_dialog | 表示フラグを設定 | 深さ・種類・サイズ・日付と範囲部品は一時 profile の条件だけ。走査を実行しない |
| file_organize | `Selecting` に固定 source / destination | 一覧の開閉だけ。Shell の移動・コピーは押さない |
| tag_editor | 固定 TagDef を設定し `open_tag_editor` | 下書きのピン留めだけ。適用しない |
| metadata_transfer | テスト用 ExportOptions、固定の結果 | 再帰の値だけ。一時 profile の保存以外に処理せず、worker とファイル選択を起動しない |
| fav_add | 対象・名前・form を直接設定 | 索引の form boolean だけ。追加を押さない |
| first_setup | Light と未完了フラグ | AI / viewer は選択値だけ。System と Start を押さない |
| caption_delete | 空 channel の Counting → 固定 Confirm | DB 読取り・削除の入口を呼ばない |
| video_upscale | 空 channel の Probing → 固定 preflight の Configure | 倍率・圧縮率・上書き値だけ。調査・登録・動画処理は始めない |

## 統括側で未確認の項目

追加した固定予約の自己テストと preferences の検証エラー段階についても、今回の実行は未実施。

- コンパイルと整形、`test(/dialog_stability/)` の全件実行。
- 2 画面条件で実際に表示される部品、押した数、見えていない部品数、最初の 4 フレームの大きさ。
- 失敗表に出る製品の動きと KNOWN 登録の要否。許容差は共通 0.5 pt のまま。
- nextest 並列で 1 分以内という時間目安。
- 設計 §3.7 の旧修正を外す 1 回限りの確認と、正本 §6 への実測記録。

設計の許容差・判定を緩めた点はない。初期選択済みの radio / selectable は別の値を先に押す。
コンボの先頭が初期値なら先頭 2 項目の順だけを入れ替え、最後に範囲指定を残せるようにした。
60 個の上限はマウスの押下回数ではなく、操作した部品の数で数える。
残りの理由、未宣言のスクロール先、窓生成箇所の一覧は段 2 の範囲。

上記のスクロール先の扱いは、以下のサブ PC 結果への対応で、宣言済み部品について段 1 に前倒しした。

## 受取後の修正

例外はケース・決まり・部品の完全一致または `*` と、任意の screen で照合する。
移動量・操作・バックログ番号は説明文字列のみ。ALLOWED の `*` は失敗にする。
報告表は同じケース・画面・決まり・部品を集約し、最初のフレームと操作、各座標の符号つき最大絶対差、
重複を除いた発生フレーム数を表示する。window を先頭に、部品は初出順に 5 個と残りの個数を出す。
例外照合と成否の判定には省略前の全件を使う。

Click / Combo は 2 画面全体で表示・状態変更を伴う操作の実績が必要。
NotShown は理由が必須で、一度でも見えれば失敗。現在の共用 fixture は similar-index を
有効にしているため、fav_add の別バージョン索引は Click を維持して実績を要求する。
phase ごとの操作有無は `exercise_choices` で宣言し、ケース名による分岐を廃止した。
今回もコンパイル・テスト・fmt・commit は未実施。

### 固定予約と下行の検証文 (追加依頼、コード読みのみ)

環境設定の通常の下行は48ptの固定予約を超えない構成で、旧方式へ戻しても伸びが出ないという見込みと整合する。
下行は非折返しの horizontal、検証文は改行なし、標準構成の縦予約は概ね「20pt + ボタン行高」。
実際の点数・文字幅は今回計測していない。詳細と条件は正本 §3.7 の追加節を参照。

`selftest_footer.rs` に旧固定予約と実際の MeasuredFooter を描く2件を追加。
同じ probe の規則1、固定基準・60フレームと独立 Response 矩形で、故障と正常を比較する。
preferences は下書きの整理先を保存してから相対パス1件へ変更し、検証文とOK無効を確認、
その後、元の整理先へ戻す。両段階で窓・OK・キャンセルの位置と静止60フレームを検査する。
Phase に `idle_frames` と `expect_disabled` を追加し、既存の段階は静止の追加検査なしを維持した。
製品コードは変更していない。実行結果は設計担当が後で記録する。

## サブ PC の実行結果への対応

サブ PC の実行記録 `C:\home\mimageviewer-subpc\build-results\t1249\err.log` を読み、
以前の 181 件中 169 成功・12 失敗への対応を行った。その後の版 (382b06d55) のサブ PC の結果は
187 件実行・181 成功・6 失敗。いずれも今回の変更後の実行結果ではない。
原因の説明にソース上の相違は見つからなかった。

- 故障 selftest の `fixed_size` は非リサイズ窓の実サイズを伸ばせていなかった。
  中身の領域確保で伸ばし、毎フレーム Window/Checkbox/Footer の直接の `Response.rect` を別途保存。
  故障が実際に起きた差を先に assert し、その差と probe の窓・部品・Finding の差を 0.5pt 以内で照合する。
  Stable は独立矩形も不変とする。
- Label の AccessKit は `label` ではなく `value` に文字を持つ場合がある。
  `labelled_by` のリンク先では両方を読み、無名コンボは値を含まない固定名と全行の出現番号を使う。
  ComboBox 自身の hover 用 label が現在値と同じなら固定名として使わない。
  content_restore の 2 コンボもこの名前に更新した。
- 部品の追跡は ID・種類・文字、次に種類・文字・出現番号の順に解決する。
  元の文字が見えない部品を含めて存在しない場合に限り、ID・種類による追跡へ進む。
  折りたたみ後に同じ ID が別の部品へ割り当てられる場合を区別する。
- `Keymap::empty()` は既定ショートカットまで消すものではなかった。
  fav_add の文言を実装と同じ有効キー名の組立てに合わせ、Ctrl+S/Ctrl+G を含めて照合する。
- 操作候補は直前の候補集合になかった新規表示・有効化された部品を優先する。
  ページ表示を有効にした直後のチェックを、ページ一覧へ戻す前に操作する自己テストを追加。
  選択済み部品を後回しにしているときは、隠れた未選択部品へのスクロールも先に行う。
- 最後の pass の clipped 部品も別の `Snapshot.invisible` に保存し、選択部品の名前・出現番号を保持する。
  対象へ AccessKit の ScrollIntoView を送り、4 フレーム後にその位置の基準で静止・ホバー・操作を続ける。
  コンボの popup 内の隠れた項目も送ってから選ぶ。
- 製品側の ScrollArea 観測用フックは撤去する。`RawWidgetRect.parent_id` と矩形で所属と移動を判定し、
  対象自身を含む親の鎖から、切り取られたコンテナで左上が動いたものを移動の根として求める。
  各部品の親の鎖にその根が 1 つもなければスクロール前の比較から外さない。
  窓の外形・動かなかった祖先・隣接領域も比較する。スクロール後の内部も新基準で全件比較する。
  同じ検査位置の静止とホバーを繰り返さないキーは、切り取られたコンテナの窓に対する相対位置。
  phase の切替で記録を区切り、製品の offset や ScrollArea 状態の記録入口に依存しない。
  同じ入れ物の相対位置が共通している場合、切り取られた行の追加・削除だけでは位置を増やさない。
- Row アンカーを追加し、folder_targets の中止→タグを付ける、metadata_transfer の
  エクスポート→キャンセル→閉じる、およびエクスポート→閉じるの基準を比較する。
  各段階の前の押せる部品の中心が、次のどの押せる部品に重なるかを表に出す (成否には使わない)。
- metadata_transfer は rx/handle が無い固定 Running を作るテスト入口で、設定→実行中→結果にした。
  Running は再描画するだけで、worker、ファイル、DB 処理を起動しない。
- KNOWN は下表のサブ PC の実測値・判断待ちバックログを保持する。
  subfolder の日付は当初コードからの見込みだったが、下記 t1249d の利用者提供ログで更新した。
  完全一致の部品名のみで、`*` は使っていない。動きが出なければ stale として失敗する。
- `choices` と `ready` の失敗行は省略しない。

| ケース・部品 | 1600×900 @1 | 1093×614 @1.5 | 操作 |
| --- | --- | --- | --- |
| file_organize / 対象の一覧 | dy ±14.00, dw 0 | dy ±13.34, dw 0 | 一覧の開閉（開くと負、閉じると正） |
| folder_targets / window | dy -31, dh +63 | dy -30.7, dh +62.0 | Confirm |
| folder_targets / 中止 → タグを付ける | dy +45 | dy +44.0 | Confirm |
| metadata_transfer / window | dy +19, dh -37.2 | dy +18.7, dh -37.6 | synthetic export running |
| metadata_transfer / エクスポート → キャンセル | dy -4.8 | dy -5.8 | synthetic export running |
| metadata_transfer / キャンセル → 閉じる | dy -37.2 | dy -37.6 | synthetic export result |
| metadata_transfer / エクスポート → 閉じる | dy -40 | dy -40.7 | synthetic export result |
| subfolder_expansion_dialog / ComboBox:サイズ:#0 | 範囲指定 dy -28.00, dw -2.44；すべて dy +28.00, dw 0 | 範囲指定 dy -27.34, dw -2.44；すべて dy +27.34, dw 0 | 範囲指定とすべてへの戻し |
| subfolder_expansion_dialog / ComboBox:日付:#0 | 日数 dy -14.00, dw 0；期間へ dy -14.00, dw +84.75；すべて dy +28.00, dw -28.88 | 同左（t1249d実測） | 日数を指定 → 期間を指定 → すべて |

サイズ・日付は押した部品そのものが動く。中央に置く `egui::Modal` の中身がサイズでは 2 行、
日付では 1 行または 2 行増え、増えた高さの半分だけ上へ動く。製品を修正せず、
完全一致の部品名で §1.1249 (利用者の判断待ち) に登録する。

未確認: 最新変更後のコンパイル・実行・時間、各 KNOWN の stale の有無、
実ダイアログでのスクロール・新規有効化部品の操作完走。実装者は実行せず、製品不具合の修正もしていない。

### 利用者提供 t1249d の settled 記録と隠れた部品の順序（2026-12-24）

`C:/home/mimageviewer-subpc/build-results/t1249d/settled.txt` を読み、上表のサイズ・日付・
ファイル整理先を、落ち着いた時点の部品の移動量で更新した。利用者がサブPCで実行したログの記録であり、
今回の実装者による再実行や、最新差分が成功したという記録ではない。日付の2回目の -14 は日数指定から
期間指定への増分で、元の状態から累積 -28。戻す操作の幅 -28.88 は、直前の期間表示の幅からの差である。

`known.rs` の量は説明文だけを更新した。ケース・決まり・部品名・screenによる例外照合、stale検査、
共通0.5ptの許容差は変えていない。移動量を照合条件へ追加していない。

最新の順序修正では、候補の優先度を visible と hidden で共通にする。新しく有効になった部品は
visible、hiddenの順、その後は未押下visible、未押下hidden、選択済みの順とする。
操作直前の全enabled候補の名前を比較に使い、スクロールだけではその集合を更新しない。
`selftest_order.rs` に、Aで画面外のBが有効になる場合と、新たに追加される場合をそれぞれ追加した。
共通の優先関数で、Bを消す／無効にする既存visibleのCよりBを先に選び、ScrollIntoView後に
Bの選択状態が実際に変わってからCを押すことを確かめる。追加自己テストの実行は未実施。
