# 代表81件の出力とKNOWN

出所は **メイン PC の出力 (8b086bd47 の代表81件)**。
`target/ds/sample.log` をUTF-8として読み、圧縮された失敗表だけでなく、
`unregistered-components` の全identityと `hover-hit` を確認した。
テスト・ビルド・整形・コミット・製品起動は実行していない。

## 注釈窓のhover

`text_add_annotation` のrule 2で、両画面とも32 identityが未登録として出力された。
`hover-hit` は1600×900で `[542.9,536.0]` と `[531.0,533.5]`、
小画面で `[289.5,392.3]` と `[277.7,389.5]` が `Button:赤#0` に命中したことを示す。
前者は窓内の格子点、後者はボタン中心。frame 73/74と171/172の計4frameである。

`ui_text.rs:1933–1937` は選択色のボタンに明示stroke 2を設定する。
`vendor/egui/src/theme/default_style.rs:54–70` は標準hover strokeを先にinner marginから引き、
`vendor/egui/src/widgets/button.rs:354–355` が後から明示strokeへ置換する。
`vendor/egui/src/containers/frame.rs:361–364` と
`vendor/egui/src/atomics/container_atom.rs:255–257` では、そのmarginが実寸に含まれる。
これによりhoverで行の高さが変わり、その行を含む親と下の部品へ伝わる。
以前の `dialog-stability-stage2-implementation.md` で未確定としていた命中先は、今回のログで赤と確認できた。

### 数値を確認できた6 identity

以下は両画面とも先頭frame 73、peak `[dx,dy,dw,dh]=[0,0,0,-1]`、影響4frame。
各identityにposition上限0、size上限1を登録した。
ワイルドカードや窓全体を理由とする包括許可はない。

| identity | position | size |
| --- | ---: | ---: |
| `window` | 0 | 1 |
| `GenericContainer:#0` | 0 | 1 |
| `GenericContainer:#1` | 0 | 1 |
| `GenericContainer:#2` | 0 | 1 |
| `GenericContainer:#5` | 0 | 1 |
| `GenericContainer:#6` | 0 | 1 |

### identityのみ確認できた26部品

次の全名は両画面の `unregistered-components` にある。
圧縮表では「ほか26個」となり、identityごとのdeltaがないため、position/size上限はまだ登録していない。
親の高さ変化だけから葉の位置変化とサイズ変化を推定して許可しない。

- `Button:キャンセル#0`, `Button:ピンク#0`, `Button:太#0`, `Button:極太#0`
- `Button:標準#0`, `Button:橙#0`, `Button:細#0`, `Button:緑#0`
- `Button:赤#0`, `Button:追加#0`, `Button:青#0`, `Button:黄#0`
- `ColorWell:Color#0`
- `GenericContainer:#9`, `GenericContainer:#10`, `GenericContainer:#11`, `GenericContainer:#12`
- `GenericContainer:#13`, `GenericContainer:#14`, `GenericContainer:#15`, `GenericContainer:#16`, `GenericContainer:#17`
- `Label:(3.0 px)#0`, `Label:カスタム:#0`, `Label:線太さ#0`
- `Window:注釈を追加#0`

この26 identityは未登録の失敗として残す。
`known::classify` に注釈の未登録findingのscreen/rule/identity別peak集約を加えた。
次回は `unregistered-peak` が各identityの4軸を1行ずつ出し、圧縮表で数値が隠れない。
各軸の最大絶対変位とその符号を保つため、1行の4値は別frameに由来する場合がある。
これを実測資料として、残りの部品のposition/size上限を別々に決める。

## コマンド窓のopening

`operation_customize_commands` は1093×614@1.5でwindow幅が923.3→924.0、
delta `[0,0,0.65625,0]` をframe 3から記録した。ログの影響frame数は4。
`opening[4]` は後半3状態が924.0で、初期幅の変化が確認できる。

`preferences.rs::show_operation_customize_dialog` は既定幅900とsafe sizeでWindowを作り、
`preferences/pages.rs::page_command_overview` は製品全行を5列Gridで描く。
egui Gridの前pass列幅と実際の必要幅の更新は幅変化の候補だが、
このログに列ごとの幅はなく、0.65625の発生箇所をソースだけでは特定できていない。
したがってこのopening変化はKNOWN未登録のままとした。
分割後の小画面用idle/hover/actionsケースについても、原因未確認の上限は追加しない。

## 流し直しの結果 (af1ae8744、メイン PC)

113 件のうち 108 件成功、5 件失敗。失敗は上の 2 つの動きだけだった。残る 26 個の部品の量が出たので、すべて KNOWN に入れた。
選択中の「赤」のボタンにポインタを置くと、そのボタンの高さが 2 縮む。線太さの行は上へ 2、「追加」「キャンセル」は上へ 1 動き、窓の高さは 1 縮む。
コマンド一覧の幅 0.65625 は 150% の画面で 1 画素分。小さい画面の 4 件すべてで同じ量が出たので、原因の行は未特定と書いて KNOWN に入れた。
