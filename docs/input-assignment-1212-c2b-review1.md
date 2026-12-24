# C2b レビュー1とパッド所有者の修正（試験未実行）

Astra・agy の両全文を読み、C1fix のコミット後のコードで確認した。開放定数は空のまま。
以下の試験は記述だけで、コンパイル・実行・実機確認の結果ではない。

| 指摘 | 確認・変更した場所 | 試験・維持した仕様 |
| --- | --- | --- |
| Astra P1-1 | `assigned_edit_action_tests.rs` のレイヤーを `Arc<Vec<_>>` とし、変更は `Arc::make_mut`、履歴には Vec の複製を渡す | 全操作表・LocalAdjust の Undo。図形・多角形頂点の準備は実コードどおり画像のピクセル座標 |
| Astra P1-2 | 存在しない Zoom の ID を実在する `ImagePixelGrid` / `ImageToggleMetadata` に変更 | 継承／明示なし／指定とジェスチャ2段の比較 |
| Astra P2-1 | `assigned_navigation.rs` の共通入口は配送の focus だけを要求。編集の Key の所有者・IME・履歴例外は `run_assigned_edit_action` に委ねる | FocusedUi での Erase／Conceal／Text Undo をキーと6入口で比較。従来 ID とページ一覧の受付条件は維持 |
| Astra P2-2 | 配送結果を返し、描画側は `FsKeyAction.mouse_nav` と既存の close owner、root は `mouse_ring_nav` と `apply_detached_close_batch` へ合流 | HistoryBack の移動先、一覧を閉じた後の再準備、F12 の close owner と Closed を検査。ページ一覧7 ID のキー変換をページ一覧だけに限定し、編集の旧 ID は既存入口へ送る |
| Astra P2-3 | `apply_fs_secondary_before_canvas` が自画面 LocalAdjust ジェスチャだけを同じ pass のローカル値へ分離。キャンバスの右押下後に実行 | 実ポインターの押下・移動・解放を同一／別 pass で認識させ、確定したマスク alpha・既存図形・Undo 段数、筆への切り替えを検査。共通欄は従来の実行順 |
| Astra P2-4 | `assigned_edit_screen` と実行入口で `page_edit_tools_owned_by_projected_context` を照合。owner 解決の順序は共通の `edit_screen_from_flags` を使う | foreground 編集窓を main へ一時投影しても、その窓の編集下書きを借りない。LocalAdjust は既存の context 内状態を読む |
| Astra P2-5 | main を通常画像、F12 を `build_active_context_for_test` で active な編集窓として準備。test 専用 builder の可視範囲を crate に拡大 | 対象のマスクと Undo／Redo が変わり、main のページ・元画像が変わらないことを比較。共有通知・道具設定を窓別データとみなさない |
| Astra P2-6 | プリセット実体・異なる Redo 注釈・実ストロークを準備し、通知を効果判定から除外。SNS 枠の座標も画像のピクセル単位へ修正 | 3ストロークの逐次 Undo、描画途中・プレビュー保持・repeat、実 Crop／SNS ハンドル、回転拒否、Text の子ダイアログ中／終了後を比較 |
| Astra P3-1 | 製品は変更しない | 消しゴム・隠蔽はジェスチャ有効時の右押下確定を既存どおり抑制。LocalAdjust だけが確定後に操作する。実機案は利用者が修正する |
| Astra P3-2 | 自画面のラベルは raw ID・origin・入力種別から同じ利用不可理由を作り、ガイドと解放後の通知で共有 | own の無効操作の表示一致。共通欄は従来の `ring_runtime_label_for_actions` をそのまま使用 |
| 既存の未接続2検査 | C1fix の接続表／継承拒否／閉鎖時候補禁止の検査を維持し、編集6種の Help の接続と EditRing の拒否を明示的に追加 | `assigned_action_tests.rs`、`assigned_image_action_tests.rs` |
| agy 3-2 の1 | 「なし」と受付拒否では後続キーを止めない。実行後も同じ面・対象ならキーを続ける。対象・世代・モーダル・既存ナビ状態の変化と移動／閉じる結果だけを既存の遷移へ返す | None／FocusedUi による拒否と独立した物理 Undo、実行された Undo と別の物理 Undo を同じ pass に届ける。`prepare_edit_key_pass` が preview 前処理を画面・viewport・pass ごとに1回にする |
| agy 4-1 | own origin は編集終了・他編集への変更後に捨てる。C1fix の origin を利用 | Text を閉じた後の EditMode 命令が Erase へ置き換わらないことを追加。共通欄は従来どおり |
| agy 4-2 の1 | 実行入口で既存 `resolve_fs_key_surface_route` の前面優先順を使用 | シーク Popup・範囲切り取りは背後の編集 Key を拒否。通常の一覧入口は編集中の入場を拒否するため同時成立しないことも検査 |
| agy 6-2・6-4・6-5・6-6 の4 | プリセット、`comic_docs` の実体比較、入力ロック、投入した inpaint worker の cancel と receiver 破棄を追加 | 長い表は既存 `test_parts` の16分割、パッド／描画状態の比較は8分割。60秒以内は未計測 |
| パッド所有者（A3・C1、agy 4-1） | `assigned_action.rs` と画像／egui media の受付が対象 viewport の既存 keyboard owner・IME・Popup を読む。ROOT の focus は非 ROOT の Key の判定に使わない。native は既存 overlay の text／modal 判定も維持 | 専用全画面と active F12、画像・一覧・egui 動画・音楽を ROOT の検索 focus／ボタン focus／Popup と組み合わせ、対象 text／Popup／アプリ modal での拒否も記述。対象への repaint を観測 |

パッドの共通 IME 受付も対象 viewport を選ぶ。埋め込み表示・一覧の対象が ROOT なら ROOT の IME を引き続き見る。
既存の per-viewport keyboard owner を読むだけで、新しい窓別記録・待ち・持ち越しは作らない。マウスと物理キーの viewport 判定は変更していない。

追加で、FnMut の pass クロージャが外側の右ドラッグ命令を move していた箇所を複製に直した（C1 の関連回帰試験も含む）。
SNS 編集中の `FsExport` はキー本体も汎用 Export を拒否する。ここは「通知が出たので効果あり」とせず、編集データと Export ダイアログが不変の拒否として独立に検査する。製品の受付は広げない。
消しゴム・隠蔽・Text の終了本体は既存の保存・終了を直接呼ぶ。終了時の確認を新設せず、既存の子ダイアログ／モーダルが入力を持っている間は拒否する。

直さないものは指定どおり：未設定の戻る・進む、固定 Ctrl+Z と割り当て Undo の違い、別入力を2操作として扱うこと、既存の共通欄の拒否、agy 6-3 の推測、Bucket の `fullscreen_idx`。フォルダ・本の移動本体と分岐には触れない。

コンパイル上の懸念は未検証である。特に追加した headless のポインター／別 viewport の準備と、共有型・cfg に依存する試験はコンパイルも実行もしていない。静的な型・可視範囲・所有権の読み直しと最後の fmt のみを行う。
受領した C2b の detached 判定は **AGREE**。今回の修正に対する再レビューの判定はない。
