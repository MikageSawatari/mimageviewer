# §1.1249 段 1 実装引継ぎ (2026-12-24)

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
KNOWN / ALLOWED は両方とも空。自己テストは故障 4 種、正常な窓の 2 種、累積差と、
受取後に追加した例外・報告集約・choices の検証を合わせて計 14 件。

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

- コンパイルと整形、`test(/dialog_stability/)` の全件実行。
- 2 画面条件で実際に表示される部品、押した数、見えていない部品数、最初の 4 フレームの大きさ。
- 失敗表に出る製品の動きと KNOWN 登録の要否。許容差は共通 0.5 pt のまま。
- nextest 並列で 1 分以内という時間目安。
- 設計 §3.7 の旧修正を外す 1 回限りの確認と、正本 §6 への実測記録。

設計の許容差・判定を緩めた点はない。初期選択済みの radio / selectable は別の値を先に押す。
コンボの先頭が初期値なら先頭 2 項目の順だけを入れ替え、最後に範囲指定を残せるようにした。
60 個の上限はマウスの押下回数ではなく、操作した部品の数で数える。
スクロール先、残りの理由、窓生成箇所の一覧は設計どおり段 2 の範囲。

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
