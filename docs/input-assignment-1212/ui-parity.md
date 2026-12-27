# 操作カスタマイズの移動先 (§1.1212 B)

**検証の状況 (2026-12-26)**: 下の各節の「未検証」「未実行」「未実施」は、その節を書いた時点の記録である。今の結果は次のとおり。

| 内容 | 版 | 結果 |
| --- | --- | --- |
| 操作カスタマイズの試験 | a61c5914a | 260 件すべて成功 (メイン PC) |
| 窓の大きさ・配置の共通検査 (§1.1249) と操作カスタマイズ | e01c551c9 | 760 件すべて成功 (§1.1249 の担当の報告、メイン PC) |
| 見本画像の試験 | a61c5914a | 365 件すべて成功。画像は 80c68a7d1 で更新 |
| 実機 | a58d813ff | サブ PC 2 の確認で指摘 2 件 (窓が広がる、「形を追加」の薄い文字)。その後の直しは実機では未確認 |

対象は旧6タブ、設定の内側4タブ、割り当て編集、描き取り。
保存先は既存の PreferencesState の下書き。外枠の OK、キャンセル、破棄確認は共通。
キーとマウス側は同じ操作でも別々に編集する。

統合時の引き継ぎ: D1 の素の矢印は「矢印の移動の代わりに働きます」という通常色の知らせ、
実際の重なりは警告として区別する。D2 の8操作は分類・候補・操作一覧に含め、既存操作の
右クリックメニュー名も両ビューで検索できる。先頭の移動先表は c 側と同じ内容を保持した。
外枠は `MeasuredFooter` で実測し、操作一覧と編集欄だけがそれぞれスクロールする。
計測は下書きを参照するだけで、復帰ボタンの変更は表示側から返した意図を一度だけ適用する。
旧スクリプトIDは全体用、旧コレクションIDは従来の共有キー行に表示する。
画面別スクリプトのキー80行は別々に残す。編集欄は内容を測らず、上限288ポイント（未検証）と、一覧5行を残した高さの小さい方で固定する。内容が少なくても空白を保ち、多い場合は枠内だけをスクロールする。未選択時も同じ編集枠を予約して案内を表示する。確認も同じ枠へ置く。

`menu_names_and_legacy_favorite_name_find_current_command_rows` と
`d2_eight_new_actions_have_catalog_candidates_categories_and_one_owner` は新しい一覧・候補を通す。
`arrow_owner_1212_notice_tests` は実際のキー編集の文言と色を検査する。
`hover808_page_render_refreshes_cache_on_next_frame` は新しい一覧へ移し、
旧 `section1202_operation_edit_reopens_above_parent_and_receives_close` は
`section1202_inline_operation_editor_reopens_inside_parent_and_receives_input` へ移した。
これらの試験・画像生成・コンパイルは未実施。

第1段修正では、キーの編集終了・取り込み先と文字欄へのフォーカス移動・個別ジェスチャ候補の許可・
重複行の個別削除と後続の確認・3キー満杯時の復帰・修飾キー専用操作の図を、
`stage1_actual_*` の実ダイアログ試験で追加検査する。
描き取りの子窓については `section1202_actual_gesture_recorder_reopens_above_parent_and_receives_close`
で親を押したフレームの前面表示、親停止、再表示とタイトルバーからの終了を検査する。
これらは未実行。発売済みのジェスチャの順番・重複を保ち、解除対象の行だけを外す。

| 今できること | 新しい場所 |
| --- | --- |
| コマンド一覧: 操作名・説明・場所の検索 | 操作から探す / 検索 |
| コマンド一覧: キー名の検索・検索をクリア | 操作から探す / キー欄・クリア |
| コマンド一覧: 場所の絞り込み | 操作から探す / 画面 |
| コマンド一覧: 割り当てありだけ | 操作から探す / 割り当てのあるものだけ |
| キー・マウス・ジェスチャ・リングの割り当てを一覧で確認 | 操作から探す / 表の各列 |
| リングだけにある操作 | 操作から探す / 同じ表。入力から決める / 候補 |
| 操作名の詳細・競合の警告 | 操作から探す / 行の詳細・キー編集 |
| キーボード: 全体共通・一覧・閲覧共通・評価・画像・動画・編集の場所 | 入力から決める / キーボード / 場所 |
| キーボード: 1操作3個までのキー | 操作から探す / 操作を選択 / キーの行 / キーを追加 |
| キーボード: 文字でキーを入力 | 同上 / キー1～3 |
| キーボード: 実際に押して取り込む・Escで取り込みだけ中止 | 同上 / 押して入力 |
| キーボード: 修飾キーを押し続ける操作 | 同上 / 修飾キーの選択 |
| キーボード: キーを押して入力の側から選ぶ | 入力から決める / キーボード / 押して選ぶ |
| キーボード: 主キー・ナビゲーション・テンキーの図 | 入力から決める / キーボード / 図から選ぶ。操作から探す / キー編集 |
| キーボード: 図のCtrl・Shift・Alt | 同上 / 図の修飾キー |
| キーボード: 割り当てのないキーにも追加 | 入力から決める / キーボード / キーに追加する操作 |
| キーボード: 選択キーの全操作を場所ごとに表示 | 入力から決める / キーボード / このキーに入っている操作 (すべて) |
| キーボード: 選択キーから個別に外す | 同上 / 対象操作の × |
| キーボード: 満杯の3欄から置換行を選ぶ | 同上 / インラインのキー編集 / このキーに置換 |
| キーボード: 競合・予約キーの説明、保存は許す | 操作から探す / キー編集。入力から決める / 候補・キー編集 |
| キーボード: この操作だけ既定に戻す | 操作から探す / この操作のキーを既定に戻す |
| キーボード: 全キーを既定に戻す | 動きの設定 / 初期値 |
| マウス: 戻る・進む・ホイールクリックを3画面別に変更 | 入力から決める / 各ボタン / 画面ごとの設定 |
| マウス: 「なし」で解除 | 同上 / 候補の先頭「なし」。操作から探す / × |
| マウス: 画面のボタン既定値に戻す | 入力から決める / 下部右端 / 選んだ入力を全部の画面で既定に戻す |
| リング: 8方向を一覧・画像・動画で別々に変更 | 入力から決める / リングの方向 / 画面ごとの設定 |
| リング: 操作の説明・現在の値 | 同上 / 画面の行・共通候補 |
| リング: 操作側から方向を追加・外す | 操作から探す / リング (右ドラッグとパッド X+方向で共通) |
| リング: 既定に戻す | 入力から決める / 選んだ方向を全部の画面で既定に戻す |
| ジェスチャ: 一覧・画像・動画の登録済みの形 | 入力から決める / ジェスチャの各行 |
| ジェスチャ: 編集画面で共通の登録 | 入力から決める / 編集画面で共通のジェスチャ (画面別とは独立) |
| ジェスチャ: 描いて追加・操作を指定 | 入力から決める / ジェスチャを追加 / 描き取り後の候補。操作から探す / 描いて追加 |
| ジェスチャ: 描き直す | 入力から決める / 形の描き直し・順番・削除 / 描き直し |
| ジェスチャ: 順番を上下に変更 | 同上 / 上へ・下へ |
| ジェスチャ: 個別に削除 | 同上 / 削除 |
| ジェスチャ: 重複警告・先頭が働く | 同上 / 重複の警告。描き取りにも既存の重複表示 |
| ジェスチャ: 同じ形の操作を3画面まとめて変更 | 入力から決める / 同じ形に同じ操作を入れる / 変更の予告 |
| 描き取り: 4ストロークまで・連続方向の圧縮・線の表示 | 既存の小さい描き取りダイアログ |
| 描き取り: 追加・更新・やり直し・閉じる | 同上 |
| ゲームパッド: 固定ボタン・スティック・十字・トリガーの図と説明 | 入力から決める / ゲームパッドの固定ボタン / 各画面の図 |
| ゲームパッド: X+方向の操作を編集 | 入力から決める / 右ドラッグのリングと共通 |
| ゲームパッド: 無効時の案内 | 入力から決める / 固定ボタン・リング |
| 設定 / 動作: リングの案内 | 動きの設定 / 動作の案内 |
| 設定 / 動作: ジェスチャの登録一覧・入力中の案内 | 同上 |
| 設定 / 動作: ジェスチャ実行後の通知 | 同上 |
| 設定 / 右ドラッグ: 3画面と編集共通の用途 | 動きの設定 / 右ドラッグと右クリック |
| 設定 / 右クリック: 画像・動画の短押し | 同上 |
| 設定 / 右ドラッグ: 一覧で開始時にファイルを選ぶ | 同上 |
| 設定 / マウスボタン: 左クリックの2方式 | 動きの設定 / 左クリックと動画のホイール |
| 設定 / マウスボタン: 動画の通常ホイール・通常とAltの秒数 | 同上 (保存先・意味を変更しない) |
| 設定 / ゲームパッド: 操作の有効無効 | 動きの設定 / ゲームパッド |
| 共有ファイルの読み書き・世代との比較・取り込み | 動きの設定 / 共有ファイルの読み書き・比較 → 既存の共有画面 |
| 操作の設定全体を既定に戻す | 動きの設定 / 操作の設定をすべて既定に戻す (既存Bundleの既定値) |
| OKで下書きを確定・保存 | 外枠の OK |
| キャンセル・×、変更があれば破棄の確認 | 既存の外枠・破棄確認 |
| IME入力中と確認ダイアログ中のキー取り込み遮断 | 既存の外枠から同じ遮断判定を渡す |

## スクリプトのキー

各スロットには全体用・一覧用・画像用・動画用の4操作を残す。名前が同じでも保存IDで別の行を選ぶ。
「操作から探す」の操作行、または「入力から決める」のキー候補の場所で個別に選べる。
20個すべてに同じ経路があり、押し続ける操作の候補には混ぜない。

| スロット | 全体用 | 一覧用 | 画像用 | 動画用 |
| --- | --- | --- | --- | --- |
| 1 | ScriptSlot1 | GridScriptSlot1 | FsImageScriptSlot1 | FsVideoScriptSlot1 |
| 2 | ScriptSlot2 | GridScriptSlot2 | FsImageScriptSlot2 | FsVideoScriptSlot2 |
| 3 | ScriptSlot3 | GridScriptSlot3 | FsImageScriptSlot3 | FsVideoScriptSlot3 |
| 4 | ScriptSlot4 | GridScriptSlot4 | FsImageScriptSlot4 | FsVideoScriptSlot4 |
| 5 | ScriptSlot5 | GridScriptSlot5 | FsImageScriptSlot5 | FsVideoScriptSlot5 |
| 6 | ScriptSlot6 | GridScriptSlot6 | FsImageScriptSlot6 | FsVideoScriptSlot6 |
| 7 | ScriptSlot7 | GridScriptSlot7 | FsImageScriptSlot7 | FsVideoScriptSlot7 |
| 8 | ScriptSlot8 | GridScriptSlot8 | FsImageScriptSlot8 | FsVideoScriptSlot8 |
| 9 | ScriptSlot9 | GridScriptSlot9 | FsImageScriptSlot9 | FsVideoScriptSlot9 |
| 10 | ScriptSlot10 | GridScriptSlot10 | FsImageScriptSlot10 | FsVideoScriptSlot10 |
| 11 | ScriptSlot11 | GridScriptSlot11 | FsImageScriptSlot11 | FsVideoScriptSlot11 |
| 12 | ScriptSlot12 | GridScriptSlot12 | FsImageScriptSlot12 | FsVideoScriptSlot12 |
| 13 | ScriptSlot13 | GridScriptSlot13 | FsImageScriptSlot13 | FsVideoScriptSlot13 |
| 14 | ScriptSlot14 | GridScriptSlot14 | FsImageScriptSlot14 | FsVideoScriptSlot14 |
| 15 | ScriptSlot15 | GridScriptSlot15 | FsImageScriptSlot15 | FsVideoScriptSlot15 |
| 16 | ScriptSlot16 | GridScriptSlot16 | FsImageScriptSlot16 | FsVideoScriptSlot16 |
| 17 | ScriptSlot17 | GridScriptSlot17 | FsImageScriptSlot17 | FsVideoScriptSlot17 |
| 18 | ScriptSlot18 | GridScriptSlot18 | FsImageScriptSlot18 | FsVideoScriptSlot18 |
| 19 | ScriptSlot19 | GridScriptSlot19 | FsImageScriptSlot19 | FsVideoScriptSlot19 |
| 20 | ScriptSlot20 | GridScriptSlot20 | FsImageScriptSlot20 | FsVideoScriptSlot20 |

## 検査の移動

- `command_filter_assigned_dark` と `command_chords_catalog_dark` の旧画面の画像検査を削除し、
  `tests/ui_snapshot.rs` の `operation_customize_*` 20シナリオへ置き換える。チェックボックスとキー編集の性質の検査は残す。
- 別ダイアログのタイトルの検査を削除する。操作行の選択後は下部のインライン編集になるため。
- 左クリックのOK・保存・再読込とキャンセルの検査は「動きの設定」から同じラジオへ進む。
- ホバー計測のキーボードの入口は「入力から決める / キーボード」へ移す。
- 旧一覧の描画・行計算・幅キャッシュは`cfg(test)`からも削除する。検査は新しい描画とby_operation / modelを使う。
  キー文字幅は現在のキー枠を実際に描いて検査する。削除・移行の対応は末尾の表に記録する。
- アクセシビリティのホバー検査は、全行のノード生成から、仮想化で実際に描いた行の説明と遅延生成を検査する形へ移す。

## 今回の検証範囲

実装指示に従い cargo check / test / build / nextest、実機の操作、PNG生成、独立レビューは実行しない。
追加した検査と画像シナリオは未実行。最後に cargo fmt を1回だけ実行する。

## 図に合わせた配置の更新

- 操作側の絞り込みは1行目が検索・キー・クリア、2行目が画面・分類・入力・割り当てあり。
  キーの保存場所の選択をここから除き、実行できる画面で絞る。保存場所は行のhoverとキー編集に示す。
- 操作行は全面で選択し、縞と選択色を付ける。編集はキー・ボタン・ジェスチャ・リングの4行。
  追加はキーの編集欄と、ボタン・形・方向の各メニューへ移す。入れ替えの確認中は編集欄を確認表に差し替える。
- 入力側の左枠は固定幅、右枠は残りの幅。各枠の縦スクロールは1つだけとし、候補は外枠のclipで仮想化する。
  狭幅は入力の選択欄を上に出す。キーボードでも左枠を残し、図だけ横スクロールを使う。
- 入力側のまとめる行も画面の行も、選択中の行全体を塗る。選んだ入力の既定への復帰はOKと同じ下部行の右端。
- 2つのタブの画面とキー欄は独立。タブ変更では取り込み・描き取り・確認待ちを取り消す。
- キーの既定への復帰は、実効値が既定と一致すれば上書き記録を削除する。
  継承のないジェスチャの×は行を削除し、継承画面の明示的な「なし」は残す。
- 全体の既定への復帰は下書きの既存Bundleの範囲を維持し、確認を経て行う。
  対象はキー・ボタン・ジェスチャ・リング・操作の動作設定・追加画面。メニューは既存の確定時の所有規則に従う。
- 既存19定義に重なりの場面を1つ追加して20定義とし、見本の状態を新しい配置で描く。
  cargoの検査・ビルド・画像生成・実機は今回の指示で実行しない。

## 描画不変・クリア・位置合わせの修正

- 動きの設定の右ドラッグ・右クリック短押しは、表示用の値から利用者が別の値を選んだ場合だけ書き込む。
  ガイド表示、左クリック、動画ホイールと秒数、ゲームパッド、共有・初期値の部品も確認し、
  チェック・選択・押下のない描画では設定を書き換えない。秒数は既存の範囲外値を描画時に丸めない。
  `drawing_each_tab_preserves_settings_and_cancel_closes_without_discard` は既定と旧リング有効・右ドラッグ4か所未設定の
  2状態で、3タブそれぞれの設定JSON不変と、未編集キャンセルが捨てる確認なしで閉じることを検査する。
  `bulk_reset_requires_confirmation_and_cancel_does_not_edit` は変更していない。
- クリアは検索・キーの文字だけを消す。前の「チェックも戻す仕様に変更済み」という記述は誤りだったため訂正した。
  `clear_restores_every_operation_filter` は `clear_empties_only_the_search_texts` に改名し、
  画面・分類・入力・割り当てありを保つ検査に直した。
- 一覧への位置合わせは要求をそのフレームで消費し、選択行が絞り込みで隠れていても要求を残さない。
  表示領域はScrollAreaの最小64とそろえ、行高・間隔・件数から求めた末尾以内へオフセットを制限する。
  行からの重複する `scroll_to_me` は削除した。
  `revealing_last_operation_settles_and_keeps_the_last_row_visible` と
  `hidden_selection_consumes_reveal_and_leaves_the_list_scrollable` で実ダイアログの収束・末尾・ホイールを検査する。
  `painted_row_stride_last_row_and_header_alignment` は範囲外の固定値を末尾の位置へ変え、行間隔・末尾の選択・列のそろいの検査を残す。
- キー候補の状態は `CandidateState::Assigned` / `NeedsReplacement` とし、文言は `label()` で取得する。
  クリックの判定は型で行い、既存の候補3通りの実画面検査を維持する。
- キー文字列検査の許可は、消えた案内「例: F11 / Numpad9」の1項目だけ削除した。
  今回の製品コードには固定キー名の文字列を追加していない。
- この修正のテスト実行・コンパイル・PNG生成は未実施。cargoは全編集後のfmt1回だけとする。

## 画像確認後の修正 (fixB-3)

- 行と見出しは同じ列計算とpainter描画を使う。Ui::putを使わず、行送りは行高とitem spacingの和。
  一覧のキーは個別の枠、画面未指定では操作名の横に場所を示す。
- 編集は全幅の3列を明示配置する。値と×を折り返しの単位にし、題・場所・キーの既定への復帰を上に置く。
  クリアはリリース版と同じく検索・キーの文字だけを消し、画面・分類・入力・割り当てありは残す。
  「重なりだけ表示」「相手を開く」は別の操作で、引き続きすべての絞り込みを外す。
- 確認は両タブで同じ部品に差し替える。変更表だけスクロールし、確定と取消は下に固定する。
  入力側では左枠を残して無効にし、右枠を確認だけにする。狭幅では入力の選択欄を無効にする。
- 入力側は約250の左枠。画面の行と候補は左寄せ、左枠の短い値だけ右寄せ。
  条件は弱い文字で示し、まとめる場合は画面別の条件をhoverへ出す。
- 製品と画像用fixtureは既定の窓サイズ・本文の高さ・スクロールのスタイルを共用する。
  明るい場面は描画中に配色を適用し、Lightであることを検査する。20場面を定義し、既存PNGは変更しない。
- 閉じたキー編集欄・別の操作行・別の入力への変更は取り込みを取消す。
  保存・読み直し・共有モーダル後の取り込み再開の検査は残す。

## 残りの配置と名前の調整 (fixB-4)

- 分類欄は「分類: 本とコレクション」のgalleyから幅を取る。操作側の検索は1行目の残り幅、キーは150、クリアは右端。画面・入力・分類は2行目で省略しない幅を取る。
  絞り込みと候補検索の部品は同じ高さの領域で縦中央にそろえる。
- セルは文字・弱い文字・右寄せの弱い文字・個別のキー枠を型で指定する。場所や条件も補助文として別に渡す。
  選択中は補助文と枠線もselectionの文字色を使う。見出しはstrongの色と下線で区別する。
- 操作一覧のマウス・ジェスチャ・リングは入力と画面の一覧を保持する。画面を絞ったときはその画面の値だけ、絞らないときは同じ入力をまとめて画面名を添える。
  リング欄では方向だけを表示し、全体の値はhoverに残す。編集欄の追加部品は固定列、長い値は値の列内で折り返す。
- 確認は両タブとも枠内に表示する。短い表では直下に確認ボタンを置き、長い表だけスクロールする。
  変わらない画面も同じ3列の表に載せ、同じ設定なら「変わりません (同じ操作です)」とする。確認待ちではOKを無効にする。
- 候補の読み上げ名は「画面に割り当てる: 操作」または「まとめて割り当てる: 操作」。条件は名前へ混ぜない。
  分類列を広げ、左見出しは「リング / パッド X+方向」「ジェスチャ」、画面別の表は「画面 | 操作」にそろえる。
- 分類は「ウィンドウ」。RightDragContextの共通labelは操作設定外の表示にも使われるため保ち、この画面の表示と読み上げだけ「編集画面」にする。
- PNGは変更せず、撮影定義は既存19場面に重なりの1場面を加えて20場面にする。galleyの幅・省略の有無・縦中央の位置、選択色、確認中のOKを描画する検査を追加する。cargoによるコンパイルとテストは今回も実行しない。

## 確認からの取消と検査API

- 入れ替え確認中のEscは「やめる」と同じく確認だけを取消す。設定画面は残し、下書きとliveの割り当てを変更しない。確認がなければ何もしない。
  子の破棄確認・設定の読み書き画面・IME・キー取り込み・ジェスチャ描画が前面にある間は、その画面のEscを優先する。
  キャンセルと窓の閉じるボタンは既存の閉じる経路を使い、下書きに別の変更があれば破棄確認を出す。確認待ちの割り当ては適用しない。
- 実際のダイアログを描画する検査で、Esc後の確認・OK・割り当て、変更の有無によるキャンセル、子の破棄確認のEsc、前面の入力による保護を確かめる。
- このツリーのCargo.lockはegui / egui_kittest 0.38.0、kittest 0.5.0。検査のContextは`global_style()`を使う。
  vendor/egui、vendor/epaintとregistryの該当版で、Context・Ui・Galley・ScrollArea・HarnessBuilder・Harness・Nodeとラベル検索のマクロが持つ定義と引数を照合する。
  APIのソース照合は、未実行のコンパイル・テストの代わりにはしない。

## 現在の画像との差分を直す変更

- 絞り込みは2行。案内は「操作の名前で検索」「キーで絞り込む」。案内と選択値のgalleyが省略されない検査を残す。
- タブ本文は製品と撮影用の両方で必要な高さを必ず確保する。確認枠は内容の高さを使い、OK・キャンセルは確認の前後で移動しない。両タブ・小さい窓・200%の検査を追加する。
- まとめる行の候補の現在値はcommonを使う。異なる場合は選択なし、すべてなしの場合は「なし」が現在値。3通りの表示と、画像と同じ候補を選び直した場合の一括適用を検査する。
- 確認の列比率は0.18 / 0.34 / 0.48。変更しない理由は型で保持し、短い確認専用文と全文hoverを分ける。候補の理由は変更しない。Unavailableの11種類と同じ操作の計12種類について省略を検査する。
- 右の見出し・確認・既定復帰では「ジェスチャ 形」と表示する。左一覧と操作側の値は形だけ。キー候補の場所は欄の内側に前置きを含め、説明は「一覧の空き位置から」にそろえる。

### キーの知らせの移行と旧一覧の廃止

- 絞り込みの2段目に、固定幅の「重なりだけ表示 (N)」を常設する。0件は無効、1件以上は警告色。幅に応じた折り返しは件数や状態で変えない。押すと検索・キー・画面・分類・割り当てありを解除し、重なりのフィルターにする。
- 重なるキーの枠・文字はwarn色。選択中は文字をselection色に保つ。行の読み上げ名とhoverにも相手を含める。
  キー行の下と入力側の現在値には種類・相手を示し、種類のhelpは従来のものを共用する。「相手を開く」は選択・編集欄を移し、絞り込みを解除して対象行まで送る。
- raw_overridden_actionsは新画面が実際に使う。壊れたキー文字列や空の上書きも「キーを変更済み」に含める。hoverで変更済みを示し、既定への復帰は上書きがある場合だけ有効にする。
- 入力側のキー候補は「割り当て済み」「置き換えが必要」を場所とともに補助文に出す。前者のクリックは変更しない。後者は既存の3枠編集へ進み、空きがある場合は補助文を増やさない。
- 候補から直接適用できない長押し等のキー制約は、現在のキー編集へ渡して検証する。共有される入力は最初の1行だけでなく該当する各操作行へ投影し、詳細説明の検索語も検索対象に残す。
- **まとまり順にする。探すのは検索・分類・画面の絞り込みで行う。** 自然順には戻さない。
- 撮影定義は20件。operation_conflict_darkを追加する。PNGは編集・生成しない。

旧一覧の行・キャッシュ・幅の型、旧一覧/旧編集の描画と参照用計算、自然順比較、旧タブ/ターゲットの検査専用variant、単体フェーズ計測を本体・cfg(test)から削除する。
製品経路をたどり、現在のキー編集で使うassignment_summary/幅計算、キーボード図・tooltip、キー編集/取り込み、ジェスチャ記録、共有と実行の処理は残す。
raw_overridden_actions、競合の種類/helpも新しい製品経路から使う。テスト専用の旧一覧計算は残さない。

実ダイアログの回帰検査はreal_dialog_conflict_banner_filter_and_peer_navigation、real_dialog_raw_overrides_filter_and_default_button、real_dialog_key_candidates_report_assigned_replace_and_free。
明暗・選択の警告色はconflict_chip_text_and_frame_use_theme_warning_without_losing_selection_text、全スロットの文脈はcurrent_script_slots_select_exact_context_through_real_candidatesで調べる。

### 削除・移行したテスト

aは新しい製品経路での検査へ移行、bは同じ検査へ統合、cは廃止画面固有の検査を廃止する。

| 旧テスト | 区分 | 代わりの検査・理由 |
|---|---|---|
| `command_assignment_1095_all_context_long_label_wraps_inside_inset` | c | 旧インセット/旧編集タブの幅専用。新しい省略・全文説明はcurrent_rows_keep_lazy_tooltips_and_accessible_full_descriptionsで検査 |
| `operation_labels_sort_numbers_naturally` | c | 自然順は採らずまとまり順にする決定。current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshotが新しい順序を固定 |
| `source_chord_candidates_match_shared_operation_and_key_filters` | a | real_dialog_key_candidates_report_assigned_replace_and_free + real_dialog_assigned_checkbox_and_key_search_are_read_only。2つのビューの検索所有者は独立  + current_filters_combine_each_context_name_with_case_insensitive_key_text。文脈ごとの名前と大小文字を無視するキー検索・不一致も追加 |
| `script_939_source_chord_candidates_identify_all_slot_contexts_and_select_exact_action` | a | current_script_slots_select_exact_context_through_real_candidates（20×4文脈・tooltipも確認） |
| `script_939_edit_candidates_lists_and_keyboard_tooltips_keep_each_actual_context` | a | zoom_candidates_keep_all_six_actual_contexts_and_tooltips。旧試験はスクリプトではなく6文脈のズーム。誤った移行先を訂正し、候補と一覧・tooltipを検査 |
| `script_939_screen_slots_use_scoped_key_rows_and_preserve_global_ring_rows` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources + current_script_slots_select_exact_context_through_real_candidates |
| `script_slot_ring_assignments_share_global_key_rows_and_descriptions` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources + current_script_slots_select_exact_context_through_real_candidates  + current_native_alias_contracts_keep_contexts_and_shared_descriptions。対応先の固定期待・対象外・20/44種と共有説明も再確認 |
| `saved_group_ring_assignments_share_key_rows_and_descriptions` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources + current_script_slots_select_exact_context_through_real_candidates  + current_native_alias_contracts_keep_contexts_and_shared_descriptions。対応先の固定期待・対象外・20/44種と共有説明も再確認 |
| `page_overview_toggle_name_survives_compaction_and_selects_the_shared_operation` | a | current_page_overview_row_keeps_toggle_name_description_and_search_aliases |
| `operation_labels_keep_drive_commands_contiguous_with_zip_pdf_commands` | c | 自然順は採らずまとまり順にする決定。current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshotが新しい順序を固定 |
| `settings_dialog_key_actions_map_to_grid_ring_actions` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources（全キー/非キー操作・ボタン/リング/ジェスチャ・保存値不変）  + current_native_alias_contracts_keep_contexts_and_shared_descriptions。対応先の固定期待・対象外・20/44種と共有説明も再確認 |
| `copy_key_actions_map_to_matching_ring_contexts` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources（全キー/非キー操作・ボタン/リング/ジェスチャ・保存値不変）  + current_native_alias_contracts_keep_contexts_and_shared_descriptions。対応先の固定期待・対象外・20/44種と共有説明も再確認 |
| `command_assignment_filter_keeps_defaults_and_added_keys_but_removes_unassigned` | a | real_dialog_assigned_checkbox_and_key_search_are_read_only + current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshot |
| `command_assignment_filter_preserves_row_order_and_combines_context_name_and_key_search` | a | real_dialog_assigned_checkbox_and_key_search_are_read_only + current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshot  + current_filters_combine_each_context_name_with_case_insensitive_key_text。文脈ごとの名前と大小文字を無視するキー検索・不一致も追加 |
| `command_assignment_filter_keeps_each_input_source_and_shared_pad_when_ring_is_disabled` | a | current_input_sources_remain_visible_when_ring_pad_or_gesture_mode_is_disabled。非アクティブでも保存された値を表示する |
| `command_assignment_filter_gesture_mode_updates_rows_and_cache` | a | current_input_sources_remain_visible_when_ring_pad_or_gesture_mode_is_disabled。非アクティブでも保存された値を表示する |
| `command_assignment_filter_gamepad_enabled_updates_rows_and_cache` | a | current_input_sources_remain_visible_when_ring_pad_or_gesture_mode_is_disabled。非アクティブでも保存された値を表示する |
| `command_assignment_filter_cache_rebuilds_only_after_filter_or_assignments_change` | a | current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshot。フィルターはキャッシュ外で評価する |
| `command_assignment_filter_keyboard_ignores_non_key_assignments` | a | real_dialog_assigned_checkbox_and_key_search_are_read_only + current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshot |
| `command_assignment_filter_checkbox_changes_overview_rows_without_editing_settings` | a | real_dialog_assigned_checkbox_and_key_search_are_read_only + current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshot |
| `command_assignment_filter_clear_preserves_checkbox_and_candidates_ignore_assignment_filter` | a | clear_empties_only_the_search_texts + real_dialog_key_candidates_report_assigned_replace_and_free。クリアは検索・キーの文字だけを消し、画面・分類・入力・割り当てありを維持する |
| `hover811_rows_match_original_overview_and_list_for_all_contexts_and_filters` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources + real_dialog_assigned_checkbox_and_key_search_are_read_only（旧計算との比較を廃止）  + current_filters_combine_each_context_name_with_case_insensitive_key_text。文脈ごとの名前と大小文字を無視するキー検索・不一致も追加 |
| `hover811_rows_rebuild_for_each_input_and_preserve_mid_frame_snapshot` | a | current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshot。フィルターはキャッシュ外で評価する 。旧snapshotが保たれることに加え、検索で生成し直さないことと既定に戻した後の新snapshotを追加 |
| `hover811_width_reuses_and_tracks_actual_font_selection_spacing_and_alignment` | c | 削除した旧列幅キャッシュ/スタンプ固有。新描画の文字幅はcurrent_key_chips_keep_all_five_long_chords_on_one_line |
| `hover811_width_tracks_pixels_fonts_definitions_and_text_options_without_rebuilding_rows` | c | 削除した旧列幅キャッシュ/スタンプ固有。新描画の文字幅はcurrent_key_chips_keep_all_five_long_chords_on_one_line |
| `hover811_row_tooltips_are_lazy_and_accesskit_preserves_every_description` | a | current_rows_keep_lazy_tooltips_and_accessible_full_descriptions |
| `hover808_page_render_refreshes_cache_on_next_frame` | b | hover808_cache_reuses_unchanged_and_tracks_assignment_reset_and_direct_edits + real_dialog_key_candidates_report_assigned_replace_and_free |
| `command_chords_keep_one_line_and_reserve_measured_column_width` | a | current_key_chips_keep_all_five_long_chords_on_one_line（同じ5本の長いキーを実描画） |
| `video_seek_key_actions_map_to_matching_video_ring_actions_only` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources（全キー/非キー操作・ボタン/リング/ジェスチャ・保存値不変）  + current_native_alias_contracts_keep_contexts_and_shared_descriptions。対応先の固定期待・対象外・20/44種と共有説明も再確認 |
| `video_seek_assignment_is_visible_in_physical_mouse_ui` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources（全キー/非キー操作・ボタン/リング/ジェスチャ・保存値不変） |
| `spread_step_key_rows_map_both_directions_to_image_assignments` | a | current_catalog_projects_every_native_key_binding_and_all_input_sources（全キー/非キー操作・ボタン/リング/ジェスチャ・保存値不変）  + current_native_alias_contracts_keep_contexts_and_shared_descriptions。対応先の固定期待・対象外・20/44種と共有説明も再確認 |

headless_preferences_hover_measurementは残し、現在のダイアログ全体の測定を使う。削除した旧command_listのphase_breakdown/breakdownだけの測定ループは廃止する。
コンパイル・テスト・画像の再生成は今回の指示により実行しない。API/呼び出し元の静的確認は、未実施の実行検証の代わりにはしない。

## 19531098f のサブPC結果への修正・移行表の再照合

### 3ddf142db 後のID・表示行の修正

- 一覧のStateを読むIDは `make_persistent_id(IdSalt::new("operation_virtual_rows"))` とし、
  ScrollAreaのID生成と一致させた。部品の状態を外から読む箇所は単位Bでここだけ。
  縦横ScrollArea・CollapsingHeader・ComboBoxも検索したが、ほかに同じ外部読み出しはない。
  table_rowのmake_persistent_idは直接ui.interactへ渡すIDなので変更しない。
- row_ownerに「画面＋操作が表示される行」を集約。画面に有効なrow_key、旧版の
  ring_bindings_for_key_actionの画面と操作の組、独立のリング行の順に1つへ決める。
  一覧投影・リング行の抑止・詳細の割り当て先・画面絞り込み・候補の分類とキー表示で共用する。
  対応表は初回だけ作る。非対応の保存済み値も他画面のキー行へ誤表示せず、独立行と理由を残す。
- ImageZoomModeだけは保持操作FsZoomModeと統合しない（設計§3/§6）。
  current_catalog_projects_every_native_key_binding_and_all_input_sourcesの期待を独立リング行へ直し、
  FsZoomModeの行にマウス・リング・ジェスチャが入らないことも毎バッチ検査する。
- 新規検査: operation_scrollbar_drag_keeps_its_position_on_following_frames（実際のバーをドラッグ）、
  every_selectable_screen_action_has_exactly_one_catalog_row（全10画面×選択可能な操作を固有の形へまとめて書き、
  1回のbuildで実際の投影行がちょうど1つか検査、60秒上限）、
  shared_collection_and_copy_assignments_have_only_their_semantic_owner（3画面の共有操作とコピーの誤帰属）。
- 失敗5件の後続assertも確認した。hidden_selectionは8フレームのtooltip静止待ち後のホイール位置、
  revealing_lastは末尾の可視性と詳細の開閉・減件後の範囲、real_dialog_conflictは相手へ移った後の選択行、
  current_native_alias_contractsは20/44操作の共有説明と3画面投影・重複なし、current_catalogは全バッチの
  入力投影と保存値不変・保持ズーム行の空欄を維持する。前者3件の期待は変更していない。
  修正後のコンパイル・試験実行・60秒以内の実測は未実施。

4d2316584後の表示調整: 操作詳細の全内容高を選択・幅・割り当て・キー編集の開閉ごとに1回測り、
初回だけ240を使う。表示領域の高さを測定値へ戻さず、最低2行の一覧と固定のフッターを保つ。
1093×614と論理960×540・200%の回帰は
`measured_editor_gives_unused_height_to_list_and_keeps_footer_at_small_sizes`。
キーのページは件数1行＋操作1行ずつとし、種類だけ同じ行に表示、固定側の名前は重複を除いて残す。
`keyboard_overlap_summary_keeps_five_operation_rows_and_fixed_peer_name`で5操作・削除・固定側・重なりなしを検査する。
種類と説明は「画面」で統一し、詳細は「キー: 種類 — 相手」の形にする。
`conflict_wording_and_details_use_screen_terms_without_duplicate_prefixes`が文字を直接比較する。
詳細末尾の案内は普通の大きさの弱い色とし、`editor_assignment_guidance_uses_body_font_and_weak_color`で描画を検査する。
これらの試験の実行とPNG生成・比較は未実施。

- 上の削除・移行表31行は、a7b7b903bの削除diffと現在の検査本文を1件ずつ再照合した。
  cの5行は旧レイアウト/幅キャッシュ/自然順固有（新しい順序・省略・全文説明の検査は残す）。
  a/bの26行は表の製品経路で調べる。ズーム6文脈、対応先の固定期待と対象外、全キー文脈の検索、
  既定への復帰後のsnapshotに不足があり、表に記した検査を追加・拡張した。
  クリアの文字2欄以外を保つ検査はclear_empties_only_the_search_texts、候補が割り当てあり絞り込みに
  影響されない検査はreal_dialog_key_candidates_report_assigned_replace_and_free。
- スクロール原因: ScrollAreaのnative経路はbeginで前フレームのmax_offsetを使ってphysics.stepし、
  endで今回のcontent_size-inner_rectへ更新する。詳細欄の開閉は240の差を作る。
  数値例として100行・行高28+間隔3なら内容高3097、表示高420の上限2677。
  表示高180へ縮めて正しい末尾2917を指定しても、beginの旧上限を240超える。
  逆の拡大や絞り込みの減件でも、保持offsetが新しい上限を超える。
  この例は計算値であり、サブPCの窓のinner高の実測ではない。
- 操作一覧は既存ExternalVerticalScrollを使用。余白0・実内容高を渡し、beginが実inner高から
  今回の上限を求めてphysicsより先にclampする。revealはSet、通常はSync。
  短い一覧の高さは内容高に合わせ、以前のauto_shrinkの配置を維持する。
  revealing_last_operation_settles_and_keeps_the_last_row_visibleに詳細の開閉・減件と
  offset/content/inner高の範囲検査を追加。runの上限4は変更しない。
- 入力側は候補を外側1本のScrollAreaへ配置するvirtual_rowsで、明示offsetやreveal計算はない。
  今回、入力側の可変高ScrollAreaそのものの一般的な縮小時の挙動は変更していない（実行確認未実施）。
- ホイール直後のtooltip静止待ちには該当2試験だけrun_steps(8)を明示（既定step_dt=0.25秒で2秒）。
  runの全体上限は変えない。製品のtooltipは変更しない。
- buildの入力投影は旧式で行数R×欄数L回row_keyを呼び、その中でもキー全件Kを走査していた。
  R=K=687、10画面×11欄なら約5192万回のキー比較が、欄ごと1回への移動で約7.6万回になる。
  canonicalも行×画面で1回、行の静的カタログは再利用する。msは実行禁止のため未計測。
  catalog試験は重ならない物理欄をまとめ、App/端末探索を繰り返さず全ケースを検査する。
  実行時にbuild回数・最遅build・試験全体の時間を出力する。60秒以内の実測は未確認。
- テスト用stateは製品のfor_commitで作り、割り当て試験に不要なGPU/addon/デバイス探索を省く。
  3タブ×2設定の描画・キャンセルは同じApp/Harnessを再利用し、各ケースの下書きは作り直す。
  無効モードの6通りの検査は維持する。
- preferences_context_menu_layout_default_and_minimum_width_fit_and_controls_work と
  preferences_context_menu_layout_fractional_scale_fit_and_controls_work は、右クリックメニュー編集の
  rendererと720/最小幅・倍率1/1.4の検査で、操作カスタマイズの描画を呼ばない。今回の対象外として変更しない。
- コンパイル・テスト・実行時間・画像比較は未実施。PNGとvendorは変更しない。

第2段 F〜N: 画面単位の復帰は入力側の画面選択後、0件のジェスチャ管理は左の「ジェスチャの追加・画面別設定」。編集共通は常設。キー候補のキー名検索とクリアを復帰した。共有は未確定変更中に無効とし、親を閉じて既存復元画面へ進む。画面別スクリプト行は共有行への移動を示す。ドラッグスクロール・対象ごとのID・描き取り先頭の形メニューを復帰。実ダイアログ回帰は stage2_* の10件、実行と画像の撮り直しは未実施。

第3段: operation_video_dark / input_back_screens_dark / input_gestures_long_dark を画像用シナリオへ追加。本物と画像とホバー計測の本文・足元は operation_customize::contents を共有する。キーの列・重なり行・編集欄の高さを見直し、リング全体表示と候補上部の理由メニューを追加。8動作の保存・旧版整理・右ドラッグ認識の試験、全場面の3サイズ幅試験、保存後の3入力の一意性試験を追加。いずれも未実行、画像生成も未実施。

第4段: 既存ジェスチャの「なし」は行を残し、×のみ削除。描き取り後の操作未選択は設定へ保存しない。フィルタ値と候補対象の終了経路を統一。キーの図は書きかけを検証し、消失通知は件数と本文内一覧に分離。旧試験の排他所有・親停止・行名・外枠高・編集可能性を更新し、案内文字の実寸非重複検査と真のホバー全文検査を追加。試験・画像生成は未実施。


第5段（3回目レビュー、未検証）: 登録行専用のAssignmentと描き取り後のDrawnを廃止した。候補は選択中の入力＋画面だけで書き込み先を決め、検索・分類で別の先頭行へ切り替わる組合せをなくす。管理行の「操作を選ぶ」は左の形と画面の選択に移り、右上の通常候補を折り畳み外へ出す。後続の重複行は「先の行が使われるため働きません」と表示し、移動・削除だけを残す。編集共通も形を含むInputで同じ扱い。操作「なし」の描き直しは無効と理由のホバーに変更する。

描き取り完了では設定へ書かず、描いた形を選択する。未登録形は選択中だけ左に「操作を選んでください」と表示し、別入力で消える。候補、既定復帰、案内は描いた形へ向く。既存形は選ぶだけで重複を増やさず、複数画面の描き取りは通常の全部の画面の経路へ移る。キーの途中入力は終了処理で検証・下書きへ反映してから移り、誤りなら留まるが、候補検索で形や画面は変わらない。

相手への移動後は元の編集欄を描かず、新しいキー編集を保つ。図からの追加は欄の書き換え前に検証し、失敗時は書きかけを保持する。無効候補の全文説明は無効部品用ホバーで表示する。図の説明は編集中か通常時かで切り替える。形優先の省略はジェスチャ案内だけとし、通常のnativeピッカー・お気に入り等は発売済みの16／32文字上限へ戻した。

試験の置換対応は設計書「単位 B 第5段」の表に記録。stage5_* の実部品・入力イベントによる試験とnative描画試験を追加し、キー検索・相手移動・共有ファイルの旧版互換を強化した。コンパイル・試験・画像比較は依頼者による検証待ち。

第7段: ジェスチャ管理の画面選択へ名前を付け、無効な同族コマンドの二重表示を除いた。操作の読み上げは詳細と非空の割り当てを合わせる。リングの8方向は固定幅の2列へ変更。編集欄は自然高へ縮めて一覧へ空きを返す。入力切替時の未登録表示を次の描画で更新する。番号ごとの製品／試験の判断はstage7-fixes.md。kittestの検査と描画上限は維持。試験・画像比較は未実施。

### §1.1249 操作後の配置を固定 (2026-12-25、実装・試験未実行)

- パッドの3群は1群268ポイントを基準に3・2・1列にする。ボタンは群の幅内へ縮める。
- 候補は入力と画面（まとめて設定・編集共通を含む）が変わったときの現在値を一度だけ先頭へ出す。対象と先頭候補をViewの1つの値で保持し、設定の更新で作り直す候補キャッシュには入れない。同じ対象の再選択、候補の変更、確認の承認・取消、検索・分類の変更では並びを更新せず、「今の設定」と選択色だけを更新する。絞り込みから外れれば隠し、戻せば元の先頭へ戻す。対象の変更・窓の開き直しで捕まえ直す。「なし」・画面ごとに違う・元の動作では先頭候補を持たない。現在値はUIの識別子にも含めない。
- 画面別の復帰行は高さ28ポイントで常設し、画面未選択・編集のリングは理由付きの無効表示にする。
- 編集欄の上限288ポイント（未検証）は見出し・キー・警告1行・画面・マウス・ジェスチャ・リング・案内を想定した予算。900×860の既定窓（画面の余白で制限）では選択直後の内容を収め、小さい画面では0.65と一覧5行の式を保つ。高さの実測と再描画による収束は廃止。行を押したときは一覧を送らず、相手を開くなど別の入口からの選択移動だけを最小量で送る。
- 記録のエラーと重複は1行、先行行の優先警告は1行にまとめ、計2行を常設する。長文は省略し全文をhoverと読み上げへ渡す。
- `measured_editor_gives_unused_height_to_list_and_keeps_footer_at_small_sizes` は内容高の収束・余りの返却が仕様でなくなったため削除し、`fixed_editor_keeps_pressed_controls_list_and_footer_in_place` に置換した。`stage3_closed_editor_reserves_its_real_scroll_chrome` はスクロール不要の前提を廃止し、`fixed_editor_keeps_a_nonnegative_viewport_with_no_assignment_screens` に変更した。一覧末尾・幅の既存試験は保持した。
- Rustの検査・試験・UI画像の更新・実機確認・独立レビューは未実施。追加したrect試験の結果は未確認。

2026-12-25 統括の変更決定により、上記の候補順は対象選択時の現在値だけを先頭へ出して固定する形へ変更。rect比較、絞り込みの往復、画面の往復、なしからの選択、窓の再作成、確認の承認・取消、編集共通を含む対象の区別と継承の試験を追加・更新した。試験・ビルド・実機・独立レビューは未実施。

### §1.1249 2回目の配置修正 (2026-12-25、未検証)

- 全設定の復帰確認は下端への追記をやめ、破棄確認と共通のモーダル・Esc受付を使う。既存のreset_confirmだけで表示を所有し、親の操作と共通モーダル判定を止める。Enterは破棄確認と同じ。
- 操作側のキー欄を開くと、その直下へキー1〜3、注意書き、キーボード図、選んだキーの追加、重なり一覧を出す。上の見出しと重なる説明は省く。入力側は共通関数の見出し・欄・ボタンを続けて描く。
- 編集枠は上限288ポイント（未検証）。キー編集の適用・既定・閉じると通知、入れ替え確認の完了ボタンは枠の下端に予約し、表や入力のスクロールから外す。どちらもないときは行を取らない。枠と一覧の寸法は変えない。
- 適用後に描画されない保存通知を削除。記録窓の空の通知は領域だけ取り、hover・読み上げ名を付けない。画面未選択と編集のリングの復帰理由を分け、復帰ボタンは文の幅と一定の高さで描く。
- パッド案内は段組みと3群の描画を小さな関数に分け、挙動を保つ。回帰試験を追加・更新したが、コンパイル・試験・画像更新・実機・独立レビューは未実施。

### 操作カスタマイズの名前と検索の調整 (2026-12-25、未検証)

- 入力そのものが変わったときだけ候補の検索2欄と分類を消す。画面だけの変更・同じ入力の再選択では保ち、candidate_contextは維持する。
- 設定画面内の操作名はrow_owner::labelへ集約し、持ち主のキー操作の短い名前、持ち主がなければ従来のリング名を使う。検索では新旧両方を受け、リング・メニュー・AIの操作名は変えない。
- 候補キャッシュの作成時に選べない行も含めた重複名を調べ、重複する行だけ場所を条件・理由より先に添える。行は統合しない。
- リング専用行の場所は実際に受け付ける画面から作り、一覧と編集見出しで共有する。「お気に入りを選ぶ」のリング専用行は編集画面の登録候補を表し、画像のキー行とは別。実行条件は変更しない。
- 編集画面名は切り取り（識別名cropは維持）。消しゴム・隠蔽加工の右クリック確定の説明は既存判定を共有して切り替える。補正レイヤーは設計どおりジェスチャ設定中も右クリック確定が有効なため、その説明を残す。
- 試験は追加・更新したが未実行。名前の重複数の総当たり比較も未実行であり、増加なしの検証結果はまだない。

### 関連試験の失敗に基づく追補 (2026-12-25、未検証)

- 編集高は min(288, max(使える高さ − 一覧5行 − すき間, 使える高さ × 0.65))。内容では変えず、小さい窓のキー欄を確保する。操作側の確認本文は外側のスクロールだけを使い、続けて描く入力側だけが本文高を制限する。
- 記録窓の警告は空でも表示時でも、切り上げた同じ行高の領域へ描く。
- 候補キャッシュの行が表示名・検索用小文字文字列・重複時の場所・読み上げ名を持つ。検索中に全候補の名前を作り直さず、場所のHashMapは持たない。キー操作名はrow_owner::key_labelを使う。
- ジェスチャ時の右クリック説明は「消しゴム・隠蔽加工では使わない」とし、補正レイヤーと区別する。受け付ける画面のない保存済み行は従来の文脈名を表示する。
- 復帰確認の試験は実際の親窓を使い、書き出し時刻だけを比較から除外する。gamepad_enabledの復帰も同じ試験で確認する。まとめて設定後の値が画面ごとに異なる場合は選択印を期待しない。パッドの見本用場面は本体と同様に縦スクロール内へ置く。
- コンパイル・試験・見本画像の更新・実機確認・独立レビューは未実施。

### サブPC2の表示・検索追補 (2026-12-25、未検証)

- 働かない設定は「理由 (画像と同じ設定: 名前)」「理由 (編集画面で共通の設定: 名前)」「理由 (設定: 名前)」の1文にする。働く場合の説明と、画像から引き継がない戻る・進むの意味は維持する。unavailable_messageは理由だけを返し、もう1つの参照先by_operation::buildは有無だけを判定する。
- 入力側の候補キャッシュの検索語には、表示名・従来の名前・検索別名に加えて持ち主のキー操作の説明を含める。「チェック可能」「全チェック」の両方で、両タブに「表示中を全チェック」が出ることを試験へ追加した。
- 編集高の一覧5行側は、一覧と枠のすき間も差し引く。0.65側と内容に依存しない高さの規則は維持する。
- コンパイル・試験・画像更新・実機・独立レビューは未実施。

### まとめて設定の候補の綴りと名前 (2026-12-25、未検証)

- まとめて設定だけは、各PRIMARY画面で選べるcanonical値の組をキャッシュ作成時に比較する。重なる画面で同じ値かつ範囲が包含される場合だけ狭い行を落とし、同じ範囲なら先の行を残す。選べない行と、互いに固有の画面を持つ操作は保持する。同じ対応付けを現在値の印・先頭固定にも使う。
- まとめて設定の表示名・場所・分類・検索は、画像で選べれば画像、そうでなければPRIMARYの最初の選べる画面を基準にする。どこでも選べない場合は画像。row_owner::label_screenを候補・まとめた現在値・確認表示で共有する。
- 候補名の総当たり検査は製品と同じ生成関数を使い、選べる行の名前と場所を合わせたaccessible名の一意性を検査する。許容件数・例外は置かない。試験・ビルド・画像更新・独立レビューは未実施。
- まとめて設定では、元のinventoryで理由だけの行でもPRIMARYのどこかで選べれば統合対象とし、適用範囲が同じなら選べる行を優先する。全画面・全入力で、選べる行どうしと選べる行・選べない行のaccessible名の重複を例外なしで検査する。順序試験も生成済みのaccessible名を使う。
- 設定画面の表示名は、その画面に持ち主がなければPRIMARY順で持ち主を補って揃える。持ち主・場所・実行・保存は変更せず、検索には従来のlabel_for_contextも残す。履歴の戻る・進むの各画面・まとめて設定・左列と新旧名検索の試験を追加した（未実行）。


### 候補統合の保存互換性と入力待ちの幅 (2026-12-25、未検証)

- 統合は候補キャッシュだけで行い、解決・保存・共有読込の経路は変えない。旧ID4操作について旧形式と共有読込後の変更なしOK、解決結果、画面ごとに異なる場合の選択印なしを試験に追加した。OK・共有読込のcanonicalizeは18ca6161bにも存在し、今回の旧IDから別の綴りへの変換は行わない。
- 4組を名指しし、ボタン・リング・ジェスチャで残す行が落とす行の全画面を含むことを試験に追加した。「押して入力」「入力待ち...」は現在のフォントで広い方の幅と小ボタンの余白を共通の最小幅にする。入力待ち・取消・解除通知・誤りで隣の部品と下端ボタンが動かないことを大小2サイズ・倍率1.0/1.5/2.0で検査する。試験は未実行。

- 未検証: 本文中のキー入力取消が下段計測後に誤りを立て、下段の追加通知行で窓が伸びていた。下段通知はOK・キャンセルと右端ボタンの間の共通1行枠へ移し、省略表示・全文hover/読み上げとする。キー編集枠の通知を固定行へ移しただけでは窓全体の高さは保証できなかったため、下段も状態によらない高さにした。入力取得の結果は取得・取消・拒否の型で分け、取消は同じ文のnoticeとし、誤りにしない。大小2サイズ・倍率1/1.5/2の実窓の計測高・描画高と各矩形を検査する試験を追加した（未実行）。

- 未検証: 操作から探すの画面チェックはキー・キー編集・重なりの警告より下、マウスのボタンの直前へ移し、「マウス・ジェスチャ・リングを割り当てる画面:」とした。キーの範囲は見出し右の場所であり、チェック変更後にマウス以降の対象を複製する。全体共通の台本への案内行では無効な画面チェックを出さない。キー編集・重なりの相手への移動で描画を抜ける際は同じフレームで描き直しを求める。警告の増減で動くのは警告より下だけで、移動量は警告ブロックの描画高と行間の増減分。大小2サイズの順序・幅・キー維持・固定箇所の矩形の試験を追加した（未実行）。未検証の追補: キー編集中の画面チェック変更はキーの入力文字・編集中の操作・入力待ち・誤り・通知を保持し、チェック行の位置も保つ。対象画面だけを変え、キー以外の編集は従来どおりclose_editで閉じる。

- 未検証: 操作から探すは未選択・検索結果0行でも編集枠を常に予約し、未選択の枠に「操作を選ぶと、ここで割り当てを変えられます」を表示する。高さは選択や確認に依存しない同じ式で決める。行クリックでは一覧を送らず、そのフレーム内で編集欄を描く。相手を開くなど外部からの選択移動のrevealは維持する。実窓で上・中央・下・一部だけ見える行のクリック、検索・クリア・0行、相手への移動を検査する試験を追加した（未実行）。一覧0行の専用案内は元からないため、空の表を維持し、文は増やさない。

- 未検証: 既定窓は900×860ポイント（画面上下32ずつの余白で制限）。編集枠の上限は288ポイントとし、増えた高さは一覧へ回す。旧既定窓の枠は約264ポイントだが、枠上下14・見出し32・キー32・警告28・画面チェック2段44・マウス32・ジェスチャ32・リングの折返し44・案内24の計282ポイントを見込み、288へ切り上げた。キー編集中や割り当てが多い場合は従来どおり枠内をスクロールする。0.65と一覧5行の式は維持し、小さい画面の高さ配分は変えない。標準の行高28＋間隔4で、完全に見える行は1600×900/1400×900が9行、1920×1200が9行、1093×614が3行、960×540@2が2行の計算見込み。試験は追加したが未実行。

- 未検証: 編集行の割合幅に折り返す見出しを置くと、文字幅の画素切り上げが親へ伝わって窓を約0.4広げていた。共通のpixel_widthで見出し列を切り上げ、値列を残りから切り下げ、追加列・列間も画素にそろえて合計を予算内に収める。同じ構造のパッドの段組みと折り返すラベルも切り下げる。入力側の左右列も右列の説明が折り返すため同じ関数で列幅をそろえる。truncateや固定矩形に描く一覧・表・入力側のキー/リング行は変更しない。実窓7条件×4種類の矩形完全一致と、幅500〜900の端数を含む細かい幅・倍率1/1.25/1.5/1.75/2で中身の幅を検査する試験を追加した（未実行）。追補（未検証）: バーを差し引いたScrollAreaの内幅とFrameの余白・線を引いた内幅にも端数が残るため、共通のalign_wrapping_contentで文字を置く前に切り下げる。動きの設定、入力側の左右と狭幅表示、編集枠・未選択枠の内側、確認、誤りの詳細、追加メニュー、パッドの図に適用した。キー編集・ページ一覧の説明も同じ整列済みの本文内に置く。操作一覧・候補・画面別の表は固定矩形の描画、キーボード図は横スクロールで幅を受け持つため変更しない。外側の窓・枠・ScrollAreaやclipは変更せず、各内幅の切り下げは1画素未満。試験の検査は緩めていない。

- 未検証: 操作から探すで画面の絞り込みがないとき、PRIMARYの既定チェックから、受け付ける全入力の実行条件がAnimationまたはMusicOnlyの画面を除く（全部なくなる場合は維持）。画像を明示した絞り込みや手動チェック、保存済みの割り当て・キー・実行は変えない。VideoOnly・VideoFileは通常の動画で働くため残す。確認表の変更後にはAlways以外のCondition::message()を操作名に添え、読み上げにも含める。今の操作と変わらない行、固定の高さ・列幅・1行省略は維持する。table_row自体には吹き出し処理がないため追加しない。全操作の既定先比較で除外組がVideoPlayPause×Image、UndoLastAction×Videoだけであることと、ボタン追加の確認・手動チェックの試験を追加した（未実行）。
- 未検証: 操作から探すの「ボタンを追加」「形を追加」「方向を追加」は、入力名と薄い現在値を同じ行幅いっぱいのボタンへまとめ、右の文字を押しても選べるようにした。全文hoverと既存の読み上げ名を維持する。開いている間だけ現在の対象でProposalを作り、変更がない行は理由（割り当て済み・既存の使えない理由）を先頭に表示して無効にする。proposeと割り当て条件は維持。menu_buttonは2実装箇所（追加3種類の共通箇所、対象外の説明一覧）、ComboBoxは9実装箇所、候補表は2種類を調査し、ほかに右の文字だけが押せない/押すと何もせず閉じる同型の行は見つからなかった。7組合せの左右クリック、確認待ち・割り当て済み、大小画面のメニュー範囲を検査する試験を追加した（未実行）。 追補（未検証）: 追加行に使える幅を最小幅として渡す指定を外し、メニューの自然幅計測とjustified配置で「描いて追加…」を含む全行の幅をそろえ、3種類の一覧の自然幅・押したボタンとの左端一致・12コマの矩形安定性・長い一覧のバー予約を検査する試験を追加した（未実行）。

- 未検証: solidバーの表示途中の端数と、galley_cacheが折り返し幅を整数ポイントへ丸める経路を操作カスタマイズだけで止める。専用floatingバーは元の予約20・太さ10・不透明度1を保ち、縦ScrollAreaは閉じたバーの場所も常に引いてから中身を置く。編集の確認は同じ予約を共用し二重に引かない。追加メニューは予約対象外、横のキーボード図も対象外。point_widthで列と本文を整数ポイントへ丸める。Context直接・既定アニメーション・不均一時刻の実窓試験と、バー有無で本文幅が同じ試験を追加した（未実行）。詳細はdialog-stability-test-plan.md「窓が最大 1 ポイント広がる仕組み (§1.1277 用)」。 追補（未検証）: 入力側の左列は中身250にバー予約幅を足して従来の本文幅を保ち、右列は残り幅とし、幅720・721・740の5種類の入力と既定行の省略がないことを検査する試験を追加した（未実行）。


### 使いやすさの評価の直し (2026-12-26、未検証)

- right_drag_statusを共通部品にし、入力の画面別表と候補の間、ジェスチャ管理と編集共通の先頭、操作側のジェスチャ・リング行の下へ置いた。実行側の一覧/画像とページ一覧/動画/編集の対応を照合。用途変更はset_right_drag_modeだけで、キー編集を閉じず、状態ごとの文とボタン幅は同じコマで両方を測って固定する。
- 右上の復帰は選んだ画面と入力1つだけ。reset_screen_inputを全画面のreset_inputからも共用し、管理の全復帰は維持。動きの設定の初期値へ画面選択（egui一時データ）とボタン3つ/リング8方向/ジェスチャ全部の復帰を追加した。
- 確認は両タブでconfirmationを共用し、短い表の直後に右寄せの完了ボタン、長い表では表だけスクロールする。操作側の確認の32ポイント予約を廃止し、キー編集の足元は維持。まとめたリングは見出し・各値・左の図のホバー/読み上げも対象3画面を使う。キーの場所表記だけを画面へ変更した。
- 既存試験は削除せず、stage2_f_screen_restore_keeps_other_screens_and_edit_commonとstable_screen_restore_reserves_the_disabled_rowは入力1つの復帰名に、input_changes_clear_candidate_filters_but_screen_changes_and_reselection_keep_themは方向の対象名に追従した。キー復帰と絞り込みの期待は画面の文言に追従。stage10_operation_gesture_none_is_painted_once_only_when_both_sources_are_emptyはジェスチャ行末を新しい用途案内の直前で検査し、空行を許容しない意図を維持した。
- 実窓の用途変更・対象画面・寸法・キャンセル・入力別復帰・まとめた復帰・大小の確認・まとめたリングの試験と、見本用4場面を追加（まとめたリングは既存のring場面を再利用）。コンパイル・試験・画像生成・実機確認・独立レビューは未実施。

- 追補（未検証）: 用途の切替警告だけの段を廃止し、通常は全状態の最大高を予約した状態文とボタンの2段、操作側は最大幅を予約した短い状態文とボタンの1段（狭ければ折返し）にした。画像の設定名はページ一覧が対象に含まれる間「画像・ページ一覧」。初期値は「画面ごとに戻す:」から選択欄と3ボタンを横並びにし、追加画面は元の動作への復帰名とした。一部だけ使える状態の表示・各ボタンの独立性・900×860窓のcompactの上端差を検査する試験を追加した（未実行）。


### 追加先の選択をメニューへ移動 (§21.8、未検証)

- 編集枠の画面チェックを廃止し、全表示画面の保存済み割り当てを入力ごとの行へ表示する。追加先の選択は3メニューで共有し、1画面だけなら固定、未選択なら警告と候補の無効表示。キーの編集中の値は変更しない。
- メニューは420ポイントの中身とバー/枠の予算を持ち、外側クリックで閉じる。選択と用途変更では閉じず、候補/描き取りだけ明示的に閉じる。用途案内は既存割り当て用と追加先用を分け、未選択の設定ボタンは非表示の場所だけ予約し、操作/読み上げの対象にしない。
- ux_target_の9試験、複数画面の編集枠と選択あり/なし/小画面のメニューの見本場面を追加。既存の自然幅試験は固定幅の仕様へ、画面チェック/警告/キー保持の試験はメニューと行の位置へ追従。dialog_stabilityの選択場面はメニュー内のチェックを実入力し、popupの矩形を比較する形へ移した。コンパイル・試験・画像生成・実機確認は未。


### 番号付き操作の集約と編集高 (§21.9、未検証)

- keymapのOperationFamily表14並び/230操作を正本とし、arrangeで操作一覧と入力/キー候補を同じ固定行高の行へ構成する。開いている並びはViewの集合1つだけで共有し、保存しない。検索/キー/割当あり/入力の絞り込みでは集約せず、画面・分類だけでは集約する。選択解除は集約前に判定し、相手移動と検索解除では並びを開く。
- 普段の編集高の上限は214（§1.1315）。キー追加中だけ一覧5行を残した残り（小画面65%の下限を維持）を枠へ渡す。キー編集を開く入口で選択行の表示要求を出す。通常の選択/確認/割当追加は高さを変えない。
- 21.8追補: 使えない未割当行は理由のみ。未選択候補の読み上げ名は最初のavailable画面。native Ringの場面を保持し、対象メニューは別ケース/登録へ分離した。
- 既存の番号を直接探す試験用stateとactual_dialogは並びを開いた初期条件にした。行数の試験は大画面10行以上/小画面の既存数、キー追加中の高さ検査は5行を残す式へ変更。表の漏れ・順序・メタデータ、実窓の開閉/検索/相手移動/候補/再開/設定不変、キー欄拡大と記録直後の案内の試験、見本8場面を追加。試験・コンパイル・画像・実機確認は未。
- 前提差: CandidateOrderは入力/画面を選んだときの操作を先頭に固定する既存設計で、後から変えた現在値を先頭に移さない。§21.9の先頭の文とは一致しないため、その並べ替え変更は保留する。21.10追補では捕まえた先頭だけを集約から外し、現在値は並びの中に保つ。閉じた並びは現在値を含むと選択色になる。


### キー入力の確定・記録先・重なりの相手 (§21.10、未検証)

- finish_key_editで離れる前のキー入力を検証して下書きへ反映する。OK・別操作・タブ・検索/絞り込み・キー追加の開閉・相手/共通操作の移動・キー解除・マウス等の追加/解除に共用し、入力側の対象変更/入力取得/図からの追加も同じ規則にする。変更なしでは上書きを増やさず、誤りは番号付きの欄へ一度フォーカスとスクロールを移す。「変更せずに閉じる」と既定復帰だけは入力を捨てる。draft_changedを破棄確認と共有可否で共用する。破棄確認を出すのは「キャンセル」と右上の×で、親のEscは今までどおり何もしない。
- 未登録の形は2行の選択ボタンで「操作を選んでください」と案内する。記録の窓は描く/描き直すと対象の全画面名を題名に出し、画面未選択は一覧・画像・動画のままにする。重複の案内は対象の画面名を添え、対象外は調べない。
- 重なりの行に「相手から外す」を追加した。相手が実際に持つキーだけを外し、自分のキー/入力欄と相手のほかのキーは維持する。固定キーや組み合わせの部分重複には出さない。結果は次の操作/変更まで同じ場所へ表示し、押したコマの一覧は既存の相手移動と同じ描き直しで更新する。
- 候補の番号付き操作は固定先頭だけを集約対象外にし、選んだ現在値は移動させない。両候補の集約行は場所・分類・キー割当数を表示し、集約行自身は数え直さない。重なりの囲みは操作一覧だけに描く。
- ux_keyedit_/ux_record_/ux_peer_と候補の位置/場所の実窓試験、重なりの前後/入力誤り/まとめた記録の見本場面を追加。既存試験の閉じる文言、未登録案内、暗黙の画像選択、共有判定名を変更した。dialog_stabilityの部品照合にも相手から外すを追加した。コンパイル・試験・画像生成・実機確認・レビューは未。


### §1.1315 の試験出力に沿った修正 (2026-12-26、未検証)

- 右ドラッグの切替は先に矩形を取って折り返し、案内の予約行・編集枠の本文/足元・記録窓の警告は親のカーソルを進めない子Uiへ描く。通常の編集高は214。大画面の一覧10行の検査は維持する。
- 押している間の操作はリングもHoldの理由を表示する。記録の完了では同じフレームの親を描き直す。確認表の距離は最後の変更なし行と継承先注記まで含めて検査する。ジェスチャ行の境界は次のリング見出しも使い、別の入力の状態文まで数えない。
- 検査は画面名・メニュー内チェック・分割された割り当て表示へ追従し、検索入力へ先にフォーカスする。集約行の登録は開閉の場面へ限定し、初期値の画面とキーの画面のComboBoxを操作対象に追加。キー編集の大小の高さ規則は別々に記す。ビルド・試験・画像生成は未実施。

- 前提差: 用途案内の無い空のジェスチャ行で、次のリング行の状態まで測っていた境界を修正した。小画面の一覧5行は現行の65%式と両立しないため、その追加検査は保留（既存3行/2行の検査は維持）。settings/input_gamepadの開閉は右ドラッグ部品の経路ではなく、今回の修正で解消した扱いにはしない。


### ux5 の試験出力に沿った修正 (2026-12-26、未検証)

- RowFamilyへ不出現を許す印を追加し、番号付き見出し・追加先・相手から外すだけに限定する。必須の開閉/対象メニュー/重なり場面との対応を単体試験にする。見えた行の分類・位置の規則は維持する。開閉は存在しない逆側の見出しを事前観測対象にせず、押した後の見出しと元への復帰で検査する。
- キー画面のComboBoxは全表示名の最大幅を予約し、操作の担当は既存executionのキーボード候補場面へ分ける。確認ボタンは横一行の高さの中で右寄せし、余り高さの中央へ下がらないようにする。
- 候補の画面別受理・記録先・途中キー入力の反映という既存仕様に試験を合わせ、仮想行は送って選ぶ。メニュー候補も送った後の行の矩形内を押す。キー編集の枠は編集中の固定と閉じた後の復帰を別々に扱う。ビルド・試験・画像生成は未実施。


### 見本画像の目視指摘への修正 (2026-12-26、未検証)

- 右ドラッグの切替は全ボタンの文字高と通常の上下余白から行高を決め、案内文字の行も同じ高さにする。段間・後続部品との間は通常のitem_spacingを使う。追加メニューの切替と描き取りだけ親のボタンの枠・地・余白へ戻し、候補のメニュー書式は維持する。使う画面の案内は左寄せとし、選択あり/なしで最初のチェックの位置をそろえる。
- キーの解析/検証の診断は画面側で全種類を日本語へ読み替え、欄の右・番号付きの下段通知・取得キーの拒否通知に共用する。元のkeymap解析・ini・AI・ログの診断は変更しない。不明な診断は「使えない書き方です」。
- ux_operation_statusは一覧に形と方向を各1つ設定し、右ドラッグはリングとする。見本では下のリングまで送り、ジェスチャの停止とリングの有効状態を同時に見せる。target_menusの3枚はSnapshotResultsを1つへ集約する。行間・中心・メニューの枠/左端・日本語診断・両状態の可視性の試験を追加。試験・ビルド・画像生成は未実施。

### 右ドラッグの3用途・有効表示・重なり (§21.11、未検証)

- 各区分の未使用・ジェスチャ・リングを選択色の付く3部品で表示し、追加メニューでも同じ設定を編集する。状態文と区分の場所は最大寸法で予約する。
- 表のジェスチャ・リングは現在の下書きから働くかを判定して部分ごとに薄く描き、理由をhoverと読み上げへ付ける。パッドで使えるリングは薄くしない。
- 重なりの説明はkey_statusに集約し、スクリプト2操作だけの先行操作は配送側のscript_slot_actionsを使う。第三の有効操作と固定キーがあれば断定しない。相手の最後のキーを外した知らせにも操作名を出す。
- ux_compact_right_drag_status_and_single_screen_button_share_one_row_in_default_window は ux_compact_right_drag_status_precedes_the_single_screen_choices_in_default_window へ改名。状態文と選択のかたまりという並びに合わせ、可視性と固定位置の検査は残す。用途の文言を参照する既存試験は3選択の名前へ変更した。
- ビルド・試験・見本画像の生成・実機確認は未実施。

### §21.11 の表示・関連試験の追補 (未検証)

- 空の割り当てセルの薄いハイフンを復帰。形は画面をまとめ、有効・無効が混ざる場合だけ2組に分け、理由も同じ理由の画面をまとめる。
- compactは最大幅を予約した状態文と最初の区分を同じ段に置く。重なりの説明は行の下へ移し、編集枠の上限を25増やして239とした。小さい窓の式と一覧10行・重なり1つの非スクロール検査は維持する。スクリプトの操作名には画面を添え、全体共通どうしでは先頭の画面名を付けない。
- 非稼働の見本は検索と割り当ての絞り込みで4行を見せ、混在する行を選択する。安定性検査は既存の入力側の部品分類を共用する。
- ux_compact_right_drag_status_precedes_the_single_screen_choices_in_default_windowをux_compact_right_drag_status_and_single_screen_button_share_one_row_in_default_windowへ戻し、同じ段に収まる検査を復帰。重複する用途選択は両方の状態と連動を検査し、未設定からの切替は実効値と用途以外の保存値を比べる。
- ビルド・Rust試験・画像生成は未実施。

### 相手の解除・右ドラッグの列・キーごとの競合文 (mov43、未検証)

相手から外した文は相手の名前・キー・残りを明記し折り返す。compactの設定は上の行の列幅を受け取り、値の列から1区分1段で選択と非稼働の短い状態を並べる。重なりの説明は操作とchordごとに保存し、編集中はプレビューの競合と同じKeymapから作る。勝者の断定をやめ優先順を説明する。未選択枠とマニュアルの案内も更新した。ビルド・Rust試験・実機確認・画像生成は未実施。

### 操作カスタマイズの作り直し・段 1 (2026-12-26、未検証)

- 正本は [redesign-1319.md](redesign-1319.md) §6・§6.1・§13。画面の切り替えはまだ行わない。
- 読み込み境界で保存先ごとに形を正規化し、保存順の先頭だけを残す。既存の操作の検証後、基本3画面・編集共通の「なし」を除く。追加画面の「なし」は残し、破棄した重複と空行の件数を保存先ごとにログへ出す。
- 右ドラッグの未設定は古いフラグから得た値に確定し、新しい既定値は未使用とする。欄が無い古いJSONの読み取りは未設定のまま受ける。編集画面のリングを未使用へ直す既存の例外は変えない。
- 共有の置き換え件数から重複・空行の破棄を除外。AIは重複を専用の理由で断り、基本3画面・編集共通の「なし」は行なしとして扱う。バックアップから操作設定だけを取り出す入口も同じ境界へ通す。
- 新しい `change` モジュールに保存値・変更差・形の書き換えと削除・全部の画面の既定復帰・キーの一括書き込みを置く。旧画面は既存の書き込みと重複行用の表示を使い続ける。右ドラッグ中の案内だけ固定順にし、行の所有元は並べる前に付ける。
- `redesign_1319_` の試験を追加。古い先頭優先の独立した照合、読み込み・移行・共有・AI・バックアップ・実際の保存、変更表、キーの原子的な変更、案内の順と所有元を対象とする。コンパイル・試験・実機は未実施。


### 操作カスタマイズの作り直し・段 2 (2026-12-26、未検証)

- 正本は [redesign-1319.md](redesign-1319.md) §2・§3・§4.4・§5・§5.1・§8・§11。新しい `screen` は試験・画像からだけ呼び、アプリの入口・旧画面・PreferencesState の状態は変えない。
- 全体の外枠、5つの絞り込みと仮想一覧、番号付きの1行と番号選択、詳細4区画を分ける。計算は既存の一覧・キー・受理表を共用し、書き込みは `change` に集める。画像・編集共通の保存元をまとめ、複数の保存先の解除だけ確認する。
- 小さい窓の所有者は `SmallWindow` の1つ。KeyPick (追加)、InputAdd (ボタン・方向)、GestureDraw (操作へ追加)、Confirm (解除・破棄) の下書きを各variantに閉じ込める。本文より先に結果と決定の場所を取り、IME・既存popup・取り込み・決定の順でキーを振り分ける。
- `operation_screen_` の実画面試験、`typing_operation_screen_fields`、`dialog_stability_operation_screen_modal_ownership`、`operation_screen_` の画像用の場面を追加。既存試験の期待・旧画面の場面は変更していない。ビルド・Rust試験・画像生成・実機は未実施。


### 段2の画像を受けた配置修正 (未検証)

新しい画面の左右を矩形と縦配置で分離し、余白・絞り込み・詳細・キー図・種類別の小さい窓を下絵に合わせる。決定ボタンは行うことの名前に変更。行数、区画とボタン、キーの全体、空白の占有率、不要なバーを検査する実画面試験と、選択後・明るい配色の画像場面を追加。旧画面は変更しない。コンパイル・試験・画像の再生成は未実施。

段2の再生成後の修正 (未検証): 詳細は同じ保存先を分裂させず理由ごとに分けて画面名を折り返し、表は入力だけを表示する。キー図の実寸・使用中色・中央配置、追加窓と描く窓の結果、IMEの所有者と開いたコマの帯の無効化を修正。理由別の×・結果の可視性・文字の枠内配置を検査する。ビルド・試験・画像再生成は未実施。

### 作り直し・段3 (未検証)

新しい側の入力タブ、画面別の表、操作選択の4用途、形の作成/描き直し/削除/復帰、右ドラッグの下書き、キーボードInspectと固定パッド図を追加。親の選択と絞り込みはタブで保持し、窓はSmallWindowだけ。画像/ページ一覧のチェックを共通の連動表示にし、番号付きの件数を「個」に変更。試験とoperation_screen_input_の合成設定の画像場面を追加。旧画面と実行側は変更しない。コンパイル・試験・画像生成は未実施。

### 作り直し・段4a (未検証)

設定タブを縦1本で追加し、右ドラッグは窓と表を共有。キー/全体の戻しをSmallWindowの確認へ統合し、共有は保存前の変更があれば無効。追加窓では画像とページ一覧の非連動・独自設定を明記。旧画面・旧試験・App入口は切り替えない。段4の仕分けはstage4.mdに候補と未照合を記録。ビルド・試験・画像生成は未実施。

段4aの画像後の修正 (未検証): 右ドラッグ表の列・見出し線、説明の大きさと無効時の文、区切りの余白、戻す範囲を調整。
確認表は最長の名前に列幅を合わせ、キーの空の既定は「なし」。移行用の印はキーの件数に数えず、全体を戻す範囲には残す。
旧側・設計担当のクリック補助・既存試験は保持。列と文の矩形、既定戻しの5試験を追加し、実行は未実施。

段4bの一部 (未検証、切り替え未実施): ドロップ受け口の遮断、キーボードの選択キーだけの優先説明、
重なりの種類のhover、操作行の詳しい説明と4種類の割り当ての読み上げを追加。
Appの入口と旧側はまだ残っているため、段4bの完了とは扱わない。未実施の一覧はstage4.md。

段4b-1 (未検証): Appをscreen::showへ接続。破棄確認はSmallWindowだけで持ち、外部の閉じる要求も同じ入口を通す。AppのIME/前面窓の受付を画面へ渡す。背景は既存の共通モーダル表と覆うAreaで止める。旧側の削除は次の段。ビルド・試験は未実施。

2回目の一部 (未検証): 専用の背景不可視化とキー消費を撤去。全体復帰からメニューを除外。計算をcatalog.rsへ移し、新画面は旧状態の仮作成をやめた。旧側全撤去は未完で、残存名はstage4.mdに記録。

段4b-3の製品撤去 (未検証): 旧画面6ファイルと旧状態・描画入口・重複の確認/編集の持ち主を削除。catalog/changeと共有描画補助を残し、新画面だけをAppから描く。環境設定のショートカットキャッシュと動画ホイール、MCPの受付と回答は維持する。ビルド・試験は未実施。


### 段4bの App 試験と名前の一覧 (2026-12-27、未検証)

小さい窓9種類を App の入口で描く安定性の場面へ置き換え、旧い幅専用の場面・許容を削除した。保存からDB・実効割り当て、外部更新、下の一覧の入力遮断、IME・前面の設定移行、記号キー、共有への移動、文字入力と日本語診断の試験を追加した。新しい4入力欄と窓の一覧を合わせた。試験・ビルドは未実施。

この節より前の旧い画面の試験名は移行の記録として残す。現行の場面・試験の対応は `redesign-1319-stage4.md` の「段4b・4回目」に記す。
