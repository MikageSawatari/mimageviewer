# 代表81件後の時間分割（未実行）

出どころ: メイン PC の出力 (8b086bd47 の代表81件)。sample.logはUTF-8。
修正後の実測ではない。cargo・テスト・fmt・commit・製品起動は未実施。

## 1コマの重さ

commandsのmeasuredは大3935、小3661、hidden最大5054。製品は一覧全行を描く。
検査側にもstableの各部品ごとのfindと逆方向find、movementの全件照合、
clipped containerごとの子孫探索に二乗処理があった。
比較呼出の間だけ使う借用索引へ置換し、照合順・重複IDの先勝ち・非表示名によるfallback禁止・
EPSILON・件数・出力順を維持する。Snapshotに永続cacheは足さない。
静止時に不要な部品名のformatをやめ、movementは全変化を数えて表示する5件だけ整形する。
captureのtransform/content_rect取得は各部品ごとから各layer1回へ、祖先集合化はO(ND)へ。
Foregroundが既に測った本体layerなら同じSnapshotを再利用する。
改善率、製品描画と検査の実時間比率は未測定であり、製品が原因だと断定しない。

## 担当

commands/keyboardをそれぞれ、大/小画面 × idle/hover/survey/actionsの8件にする。
元の名前は大画面idle。その他は `_large_hover`、`_large_survey`、`_large_actions`、
`_small_idle`、`_small_hover`、`_small_survey`、`_small_actions`。

- idle: 従来の最初の3位置で各60描画。
- hover: 同じ3位置、35格子・3代表部品・窓外の各2描画。
- survey: 操作前の代表全43行への送りと外側比較、一覧のcensus。
- actions: 元と同じ末尾位置へ送ってから全操作、操作後の代表全行への送りと外側比較。
  押下後の静止比較は残す。操作後の代表数は製品の現在の下書きから取り直す。

idle/hoverで3位置を確かめた後の全行ナビゲーションはsurveyが担当し、delegatedに全名を出す。
各実行は新しいAppを作り、使い回さない。両画面は全担当の和に必ず残る。
`execution::validate`は両画面×4担当が各1件、position_checksとの整合、choicesの一致を検査し、
既存のCase.declaration_errorsと `dialog_stability_case_declarations` へ集約する。
各actionsケースはその画面で全宣言のactivatedを要求する。

## 見込み秒

commandsの実測は大idle27.775/hover31.920/press6.859/scroll46.428、
小idle18.773/hover24.215/press5.731/scroll36.716。
scroll380コマは操作前43行215コマ、操作後32行160コマと操作中の送り5コマに対応する。
以下は旧フレーム単価をそのまま使い、二乗処理の改善率をゼロとして試算したもの。
setup/openは各件に大3.916、小2.135秒を加算する。
idle/hoverでは縦方向に完全に見えている行への無移動の送りをsurveyへ委ね、最初の位置と次の2移動先を調べる。
各送り5コマ、計10コマを見込む。全行への送りと外側比較はsurveyで維持する。

| 対象 | 大idle | 大hover | 大survey | 大actions | 小idle | 小hover | 小survey | 小actions |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| commands | 約32.9 | 約37.1 | 約30.2 | 約31.5 | 約21.9 | 約27.3 | 約22.9 | 約24.3 |
| keyboard（同じ送り数・単価を仮定） | 約32.9 | 約37.1 | 約30.2 | 約36.4 | 約21.9 | 約27.3 | 約22.9 | 約30.3 |

keyboardは成功したためsample.logにtiming内訳が無く、全体162.4秒だけが観測値。
keyboard行数・同一位置の代表数・修正後の単価は未測定。表はcommandsの送り数を仮定し、
keyboardは最大12押し/画面・pressコマ0.065秒から見積もった条件付きの値である。
60秒以内を確認済みとはしない。完全可視の行でも送りを繰り返す旧方式のままでは大hoverが約62秒に達し得るため、
無移動の送りをsurveyの担当へまとめた。最適化の効果を仮定せず、修正後のtimingで担当ごとに確認する必要がある。
