# §1.1319 段3 (関連テスト・画像は成功、実機は未確認)

- screen/state.rs: 親のTab・Input・表示キー、窓のActionPick・RightDrag・Confirm::Change、GestureUseとKeyPurposeを追加。開閉はSmallWindowだけ。
- screen/input.rs: 左の入力一覧・固定順の形の和・画面別の表・キーボードと固定パッドのページ。タブを移っても親の選択と絞り込みを残す。左の要約はキャッシュ作成時に計算し、見えない行は文字を描かない。
- screen/action_pick.rs: 4つの用途をUseで持つ操作選択。既存build_rowsの統合・受理結果を開く時に取り、検索用文字と現在のキーを行に持つ。番号付きは系列にまとめ、結果で番号を選ぶ。書き込みはchangeのみ。
- screen/input_windows.rs: 新しい形・全保存先の描き直し・削除/復帰後の選択・右ドラッグ4値の下書き・確認の差。
- screen/windows.rs: 既存のModalの所有者・結果と決定の予約へ新しい用途を追加。ConfirmはEnterで決めない。窓の中から窓は開かない。
- screen/assignment.rs・input_add.rs: 画像/ページ一覧の連動判定と文言を共用。未選択時は継承扱い、チェックは最長幅で確保。追加窓では引き継ぎの結果行を重ねない。
- screen/key_pick.rs: Inspectは保存せず表示キーへ返す。操作へ追加と同じ図を使い、重なりの結果はActionPickのキー用途でも共用。Inspectの解析は既存parse_operation_chord (修飾キーのみも読める)、書き込みは従来の操作ごとの解析。
- screen/table.rs: 個数と番号一覧のhoverに変更。IME設置はフレームから除き試験/画像の器へ移す。
- screen/tests_stage3.rs: 15本の試験。タブと未保存形、操作窓4用途の取消と局所的な決定、3サイズの窓と決定行、注記の表、連動表示4ケース、全保存先の描き直しと「なし」、衝突拒否・削除後の選択、現在候補の順・番号、キーの全相手と3個制限、右ドラッグの一括。construction/runtime/typingの一覧も追加。
- tests/ui_snapshot.rs: operation_screen_input_ の合成設定30場面を登録。画像ファイルは生成しない。

決めたこと: Inspectは既存のキー選択状態を使い、purposeで書き込みから区別する。ActionPickの候補の列は固定比率、一覧は見える行だけ描く。配色と文の省略は段2の部品を使う。Appには接続しない。ビルド・試験・画像生成は未実施。

既存試験の変更: operation_screen_family_empty_counts_and_gesture_result_lines_are_painted は「番号」から「個」へ表示の期待だけを変更。その他はIME設置を器へ移し、GestureDrawの用途とRevealの型を明示した。取消や配置の検査は維持。

操作選択の番号付き候補は検索中も1系列1行で、番号の切り替えは結果の欄に置く。親の操作一覧は§3どおり検索時に番号別の行になる。新旧の切り替え・動きの設定・Appへの状態追加は段4へ残す。実際のWindows IME、ビルド、試験、画像生成・見た目の確認は未実施。

## 段3画像後の配置修正

1. ActionPick本文の外側スクロールを除き、候補だけが残りの高さを使う。検索・分類・画面・理由切替は横並び。現在・継承・なしを同じ表へ統合し、None候補を除外。見出しと行の幅を共用。
2. 追加先は基本3画面と追加画面の2段。自然幅のチェックとし、ボタン窓の高さに段数を含める。
3. キーボードは4列とリンクの操作名。追加はキー名の行。
4–6. 4区分の多数値と例外の要約、入力行の名前、右領域の幅、同じタブ部品、表上の余白を修正。
7–9. 描き直しの使用先をまとめ、形を含む見出し、表の下の削除補足、右ドラッグ窓の常設注意と無効リングを修正。
10. controlsの図の中身だけを共有関数へ抽出。旧いラッパーの見出し・説明・枠は保持し、新しい側は外して3区分を展開。

失敗7件の切り分け: family_empty_countsは試験の誤り (警告を含むgalleyの末尾を数としていた)。action_pick_numberは番号の選択肢に明示名を付け、popup描画後に押す。2本のnote試験はLabelを操作名で検索した試験の誤りで、描画値と矩形で取得。all_new_windowは製品の誤り (画面ComboBoxの名前なし)。confirm_right_drag_and_inspectはリンクの操作に読み上げ名を付けて取得。four_usesは仮想行を検索で絞り、製品のキー候補の検索語にも表示名を含める。いずれも割り当て・取消・配置の検査を残す。ビルド・試験・画像生成は未実施。

追加の配置試験: operation_screen_input_picker_list_uses_remaining_height_and_has_one_none、operation_screen_input_button_choices_fit_below_two_screen_rows、operation_screen_input_mode_summary_includes_four_contexts_and_grid_wins_ties、operation_screen_input_redraw_and_confirmation_titles_name_the_shape、operation_screen_input_keyboard_columns_share_header_origins。編集画面も使える時は、2段目の追加画面群を必要な分だけ折り返す。候補のスクロール位置は窓の下書きに持ち、開き直しの初期値を0にする。

## 段3の最終調整

- mod.rs / input.rs: 左は右730と間隔を残す幅を260〜380で制限。入力名は最長名の実測幅、値は残りで全文を描く。右ドラッグの値は区分単位で折り返す。
- input.rs: キーボード行はボタンの実高を確保。「外す」の見出しを除き、操作とキーを含む読み上げ名へ。未使用キーは空表を描かず案内だけを出す。重なりは「 - 」と「、」の後を折り返し位置にし、単独で幅を超える文字は省略と全文hover。
- action_pick.rs: 分類・画面・チェックを測り、残りの幅を検索へ。部品の高さ32を先に取り、上下の中心をそろえる。
- tests_stage3.rs: 既存の列位置試験は外すボタン同士の位置・非重複も見る。3サイズの全文描画・右幅、未使用キーの案内を追加。利用者による3件の期待修正とstate.offset()は維持。cargo fmtのみ実行し、ビルド・試験・画像生成は未実施。

## 検証 (2026-12-27)

上の各節の「未実施」は、それぞれを書いた時点の状態。コミット直前の作業ツリーで次を流した。

- 関連テスト一式 (nextest): 3085件すべて成功 (709秒)。
- 画像比較 (`operation_`・`input_back_screens`・`input_gestures`・`preferences`): すべて成功。更新・追加した画像は設計担当が目で見て、代表の6枚を統括が了承。
- 新しい画面はまだAppから呼ばれない。実際のWindowsの入力・IMEは未確認。
