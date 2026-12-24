# C1・C2b レビュー1への対応（試験未実行）

基準は C1 前の `4db69d951`。開放定数は空のまま。独立レビューの追加依頼、cargo の検査・試験・ビルド、実機起動、コミットは行わない。

| 指摘 | 実コードでの判断と変更 | 回帰試験 |
| --- | --- | --- |
| Astra P2-2、agy 1-1・1-3・2-1・2-3・2-4 | 確認。`RightDragCommand` に `AssignmentOrigin::Own/Legacy(OperationScreenId)` を保持。認識 owner の context を読み、共通欄は従来の画面で受付。自画面の欄だけ実行直前の画面照合と共有キー本体へ送る。raw ID は変換せず保持。ボタンも同じ origin 解決を使用 | owner resolution、parked owner、closed overview command、C2b recognized gesture の検査 |
| Astra P3-1、agy 1-2・2-2 | 確認。ジェスチャ行は各 `binding.action` と origin からラベルを生成。先頭一致の実行規則は維持。案内と結果トーストは同じ raw ID を使う | duplicate rows、legacy Key 非 None、継承された無効操作のトースト |
| Astra P2-1、agy 3-1・4-2 | root の先行排出を確認。追加画面の receiver を viewport identity で先に決定する。担当でない root は排出せず、担当の modal/text 拒否時に排出・破棄。現時点の focus を要求するのは画像のマウス配送と同じであり、キーの discrete permit には変更しない | pending atomic への記録→root→viewer の順序を PageOverview／Erase と受理／文字入力拒否で比較 |
| agy 4-1 | A3 にも同じ問題がある。`assigned_image_owner_allowed` は root `ctx` の `keyboard_owner_for_pass`、`keymap_owner_blocks_shortcuts`、popup を参照する。指定に従い A3 を変更せず、ページ一覧だけ別方式にもしない。root に残る編集フォーカスでパッドの Key 操作が拒否され得る制約は残る | パッド fixture の前面窓・Viewer 入力先は準備。root 所有者を無条件に無視する変更はしない |
| agy 4-4 | 確認。ページ一覧の実行本体が返す「変化なし」を Rejected にしない。実行可能集合の普通の利用不能もキー同様に無通知で終了 | 全操作比較、端の操作の本体共有 |
| Astra P2-3、agy 5-1 | 確認。A2/A3 の検査は接続表との一致、画像 Key の継承禁止、閉鎖時の候補禁止を別々に検査。C2b の接続も含む | assigned grid/image connection の既存2検査 |
| Astra P2-4、agy 5章 | 確認。96ページへの差し替え前に generation 更新。projection の96件を明示的に検査。C2b の新しい listing も generation 更新 | C1/C2b の全操作表 |
| Astra P2-5・P2-6、agy 5-2〜5-4 | 確認。active session を `build_active_context_for_test` で成立させてから overview を開く。実行対象を再び active にする。F11 は transition phase と target_borderless を比較し、video_in_window_mode とパッド入力先も揃える。C2b は App 全体の draft と context ごとの画像状態を区別する | mounted window のC1/C2b検査、F11/パッドを含む表 |
| Astra P3-2、agy 5-5・5-6 | 確認。戻るを列数減、進むを列数増に変更。4移動の repeat の正側を追加。前面メニューは実際の回転 Popup ID を使用 | forward precedence、positive navigation repeat、front menu、root→viewer |
| 長い表 | `b33338772` の `src/test_parts.rs` を同一内容で追加し、lib 宣言も同じにした。C1/C2b の大きな表は16分割 | 分割数から生成するため、行の欠落・重複は生じない。60秒以内は未計測 |

直さない事項: agy 3-2 の同時入力で進む未設定、3-3 の parked 戻る・進む、3-4 の推測、同フレームの入力回数を1回にまとめる規則は指定どおり維持する。画像にも同じ進む優先・未設定側を選ぶ規則があり、passive の右ドラッグ以外には新たな戻る・進むの持ち越し入口を作らない。
agy 4-3 の継承と画面固有欄の受付差は意図的な仕様で、前者は既存 ID のまま、後者だけキーと同じ受付にする。
agy 1-5 の接続状態自体は単位を進めるための変更として維持し、製品入力では origin で継承と区別する。

各試験は書いただけであり、コンパイル・成功・実機確認の記録ではない。Astra の detached 判定は **AGREE、ただし P2-2 は直すこと**。今回の修正に対する新しい判定はまだない。
