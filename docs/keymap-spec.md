# キー / マウス操作仕様 (静止画 vs 動画)

## 別ウィンドウも含む音楽・動画の再生 / 一時停止 (§1.1336)

`ToggleOtherMediaPlayback` は Global / Press / 既定 Shift+Space。
この操作に利用者の上書きがなく、他の操作の上書きに同じキーがあれば既定を譲り、未割り当てになる。画面の違いは問わない。
他の割り当てを外すと既定に戻る。この操作自身への明示割り当ては従来の先判定優先に従う。
`YIELDING_DEFAULT_ACTIONS` と `resolve_yielding_defaults` がキーマップ生成時に一度だけ解決し、入力・表示・競合・ヘルプ・AI・native に共用する。
元の上書きは保持し、譲った結果を変更済み扱いや空の設定として保存しない。他の既定キーの規則は変えない。
操作カスタマイズでほかの操作にこのキーを足す時は、今の持ち主の名前に「(このキーは外れます)」を付ける (基準 K2)。
足す前と足した後の有効なキーを比べて決め、この操作だけを名指しした判定は持たない (`KeyPreview.relinquished_owners`)。
一覧・静止画・音楽・native 動画・別ウィンドウから同じ操作を受け付ける。
文字入力・IME・モーダルの入力所有は既存の Global 操作に従い、キーリピートでは切り替えない。
マウスボタン・ジェスチャ・リングも共通の操作候補から割り当てられる。

その都度、既存の Local now-playing owner の生きた再生器を優先する。
無ければ viewer_context_ids 順で最初の再生意図あり (intent_playing)、その次に最初の一時停止中を対象とする。
準備・バッファ待ちでも再生意図があれば再生中として扱う。
閉鎖中・退役済み・shutdown/エラーの再生器は除外し、対象が無ければ何もしない。
最終 EOF でも再生器が生きていれば対象に含め、その窓の再生キーと同じく先頭から再生する (K1)。
with_viewer_context 内で既存の toggle command を使い、音量測定待ちも同じ扱いにする。
対象の窓を前面へ出さず、押した窓の選択・表示・閲覧位置は変えない。対象を記憶する状態は追加しない。
Local owner は音響調整の利用に依存せず一時停止中も残り、最終 EOF・shutdown・エラー・所有再生器の消滅で解除される。
音楽ビューの音量測定・ブックマーク改名・一括登録中は、保存位置クリアと同じ判定で全入力からの実行を止める。
別 viewport への割り当て実行は、色覚シミュレーションと同じく配送先の入力所有を優先する。

## 操作の割り当ての共通仕様 (§1.1212)

`src/assigned_route.rs` の `NEW_ASSIGNMENT_SCREENS` は全10画面を開いている。
候補・保存可能性・実行先は `assigned_route` で別々に判定し、`KeyAction` の押下操作を
マウス3ボタン・ジェスチャ・リング（パッドX+方向と共用）へ公開する。押し続ける18操作はキー専用。
編集6画面ではリング不可。終了・メインウィンドウを閉じる・フィット循環の3操作は編集画面で新規選択不可。
ページ一覧と編集画面の上書きは `RingShortcutSettings.screens` が所有する。継承・明示的なNone・指定操作を区別する。
既存IDの意味・既定値は維持し、対応する既存IDがない押下操作は `RingActionId::Key`（`key:<ini名>`）で保存する。
UI は `preferences/operation_customize/` の「操作から探す」「入力から決める」「動きの設定」。
まとめて設定は一覧・画像・動画への個別書込で、継承層を増やさない。実行入口は
`app/assigned_action.rs::run_assigned_action`。入力を認識した時点の画面と所有者に対してキーと同じ本体を実行する。
ジェスチャ上限は8動作。詳細は [統合設計](input-assignment-unify-1212-plan.md) §3〜§7・§15・§16。
この追記はコードの照合であり、コンパイル・試験・独立レビュー・実機確認の完了を示さない。

## 右クリックメニューと共通の操作 (§1.1212 D2)

エクスプローラ、一覧の二つの場所移動、編集内容のコピー・貼り付けを KeyAction へ追加した。既定キーは無い。
メニューと同じ対象・可否を使い、メニューの非表示設定はキーを無効にしない。画像のエクスプローラ割り当ては従来の `image_open_folder` で保存する。
一覧の固定 Ctrl+V は Shift・Alt を問わず先に検出し、入力を後へ残す。Ctrl+V、Ctrl+Shift+V、Ctrl+Alt+V を編集内容の貼り付け等へ割り当てると、固定の貼り付けと割り当ての両方が動き得る。従来の受付・消費順を維持する。

## 閲覧中の固定矢印と割り当て (§1.1212 D1)

画像・アニメーション画像・egui動画・native動画・音楽では、修飾なし矢印を今受け取る
実効キー操作があるとき、その操作を優先する。受け取った後で対象なし等により何もしない場合も固定へ流さない。
状態条件と所有者条件を分け、先読みの押し続け判定は状態条件だけを見る。
スクラブズームは `scrub_canvas` が成立すれば左ボタンを待つ持ち主になる。
nativeの連打は初回と同じ優先順で選び、連打不可の操作ならBlockedで終え、後の操作や固定シークへ流さない。
FocusedUi、文字入力、IME、モーダルの実入力の受付は従来どおり。Shift+矢印・RTL・タイル・一覧・ページ一覧・編集の微調整は維持する。
生の競合結果は閉じる段階の判定用に維持する。表示用の警告だけを画面・方向で分け、置換する矢印には編集欄で案内を出す。

## スライドショーの順番 (§1.1198)

環境設定と全画面の「…」→「スライドショー」に「順番: 一覧順 / ランダム」を置く。
頻繁な切替を想定せず「…」から変更できるため、新しい `KeyAction` や既定キーは追加しない。
ランダム再生中の静止画からの矢印・Home/End・ホイールなどは同じ派生列を前後する。
並べ替えた列の間は見開き設定でも1枚ずつ。S等とSpaceでの停止は全画面内の未着地ページ移動も取り消して今の画像のまま元の表示へ戻る。別フォルダへの移動は取り消さない。本の中は従来のページ順と見開きを維持する。
動画・音声など列の外からの移動は一覧順のまま。詳細は [設計](slideshow-shuffle-plan.md) を参照。

## マニュアルに質問する (§1.1124 段 A、検証待ち)

`GridHelpAskManual` は Grid / Press、既定キーなし。ヘルプメニューの `HelpAskManual` と同じ root 専用受付を使う。
フルスクリーン・別窓での閲覧中、モーダル表示中、受付済みの開く処理の途中、Remote の操作権がある間は開かない。
表示名は `help_ask::MENU_LABEL` に集約し、段 A の公開時の名称を一か所で変更できる。
窓の入力欄の Enter と「質問する」は一つの送信受付へ進み、確定後は finish_text_input_submit を呼ぶ。
リンク・閉じるにフォーカスがある Enter は質問にしない。Enter/Escape は IME helper と最上位 modal 判定に従う。
これら窓内の確定・終了はダイアログ固有の入力で、別の KeyAction は作らない。

## 前の本を末尾から開く (§1.1040)

`FsSiblingPrevLast` (前の兄弟フォルダを末尾から開く) と `FsListOrderPrevLast`
(一覧の表示順で前の本を末尾から開く) は `FsImage` / `Press` / 既定なし。
`SinglePerFrame` とし、新しい押下だけを受け付け、OS repeat では実行しない。
通常の兄弟・Ctrl・一覧順の `EachPhysicalPress` と連打時の受付規則は変更しない。
enum / `ALL_ACTIONS` / ini 名 / 説明 / context / trigger / default と、操作カスタマイズ・画像の `?` ヘルプ・
検索の操作 inventory・`keymap.ini.default` の `[FsImage]` を一致させる。
動画・音声・ページ一覧には追加しない。画像のマウスボタン・ジェスチャ・リング・パッドX+方向には
`Key(FsSiblingPrevLast)` / `Key(FsListOrderPrevLast)` を直接割り当てられる。

兄弟末尾は物理兄弟とタグ結果からの一覧順委譲だけ、一覧順末尾は既存 ListOrder の範囲だけを受け付ける。
Collection / Smart / ★固定の snapshot には Last を運ばず、対応しない場所では通知して移動しない。
移動先は本を開いて End を押したときと同じ位置 (横長分割は末尾画像の前半) とする。
保存した読書位置は Last の着地に使わず、hydration の読取受付と保存済み見開き調整の復元は維持する。
branch-only ZIP は直下画像を持つ最後の巻を選び、その巻が全非表示なら通知して終える。
許可を調べるために前の巻へ戻ったり、別の本や先頭へ代替着地したりしない。

操作スクリプトでは、既存 `FsListOrderPrev/Next` と新2操作を `C, IMAGE` として許可する。
イベント不可、B/C 合計1回、並びの最後、既存移動との競合拒否は維持する。
詳細は [操作スクリプト計画 §22](operation-script-plan.md)。

## 固定 Esc の入力所有 (§1.723)

全画面・編集モードの固定 Esc は、従来どおり egui の `matches_logically(NONE)` で判定する。
Shift / Alt の有無だけを無視し、Ctrl / Command 付きは対象外。固定 Esc を消費したら、
`consume_fixed_escape(ctx, viewport)` が同じ viewport の native KeySlot の押下・repeat も
同条件で claim し、後段の Undo・FsBackToList などへ同じ押下を渡さない。
egui で消費できない場合は native を claim しない。release・他のキー・兄弟 viewport は残す。
既存の IME・文字入力・modal・raw-key permit と consumer の処理順は変更しない。
予約キーの衝突警告と画面別の予約表示も同じ論理条件を使い、Shift+Esc / Alt+Esc を警告する。
他のキーの完全一致は維持する。ダイアログ・注釈の文字入力・IME 用の Esc はこの変更の対象外。
静止画の全画面では、パス開始時に開いていた回転メニューが Esc（egui / native）を所有してメニューだけを閉じ、次の Esc で全画面を閉じる。回転・ズーム等の既存キーと、ほかのメニューの扱いは維持する（§1.1013）。
ROOT に届く転送入力も、受信パスの入力前に記録した表示先 viewport の popup を参照する。別 viewport の閉鎖は既存の全画面登録情報に型付き要求を1つ保持し、表示先パスの早期 close 判定より前に消費する。要求は登録情報の退役・置換で破棄し、表示先にも届く Esc の twin は同じ popup 所有で消費する。

## パラパラ再生 (§1.995)

一覧の「パラパラ再生...」は `GridFlipbook` (ini: `grid_flipbook`) の Grid / Press 操作で、
既定のキーはない。操作カスタマイズで割り当てられる。一覧の右クリックとツールメニューからも開く。
選んだ画像・ZIP 内画像・PDF ページと、スタックを展開したメンバーを対象にし、2〜1000 枚で利用できる。
ビューア表示中・一覧の準備中・Remote がローカル操作を止めている間は開けない。

再生中の操作はモーダルの中だけで意味を持つ局所入力なので、入口以外は `KeyAction` の対象外とする。

| 固定入力 | 動作 |
| --- | --- |
| Space、絵の上のクリック | 再生 / 一時停止 |
| ← / → | 一時停止してコマ戻し / コマ送り |
| Home / End | 一時停止して先頭 / 末尾へ |
| ↑ / ↓ | 速さを 1 段上げる / 下げる |
| 絵の領域のホイール | 一時停止して、上でコマ戻し、下でコマ送り |
| Enter | 今表示している画像で止め、一覧の世代と項目を確認してビューアで開く。開けない場合は再生画面に案内を出す |
| Esc | 閉じる。初めの準備中はキャンセル、元に戻している間は閉じる |
| 「AI 拡大」のクリック | 全コマを AI 拡大して再生。OFF は元の画像へ戻す。ボタンだけの局所操作で、既定キー・KeyAction は追加しない |
| AI 拡大中の Esc /「キャンセル」 | AI 拡大をやめ、元の画像で作り直して一時停止に戻る。再生画面は閉じない |
| 書き出しの画面の Esc | 設定・完了・失敗の画面だけを閉じる。進捗画面では書き出しをキャンセルし、終わりの通知を待つ |

コンボボックスなどのポップアップと、キーボードのフォーカスを持つ widget を優先する。
ポップアップ中の Esc はポップアップだけを閉じ、操作バー・ポップアップ上のホイールはコマを動かさない。
Space・Enter・Esc は新しい押下だけで実行し、キーリピートは消費だけする。矢印・Home / End はリピートでも操作できる。
ポップアップを操作している間は操作バーを表示し続け、閉じた後も表示期限を 2 秒延長する。
受け付けたキーは egui / native の両経路で消費し、Enter / Esc で閉じるフレームにも背面へ漏らさない。
アプリ全体のモーダルのため、開いている間は別窓も操作できない。Remote の操作権の取得とアプリ終了でも閉じる。
停止は直前の確定した出力フレームの画像を保持する。Esc・×で閉じると同じ一覧世代の項目へカーソルを戻すが、チェックは変えない。
操作バーの「書き出し…」には既定のキーを付けず、書き出しの画面も固定入力として `KeyAction` の対象外にする。
開くと再生を一時停止し、画面が開いている間は背面の再生操作を受け付けない。Enter に開始・確定の操作は割り当てない。
Esc は egui / native の両経路で消費し、discard による同じ出力フレームの再描画でも再生画面へ漏らさない。
取消が保存の確定に間に合わなかった場合は、成功の通知に従って保存した結果を表示する。
AI 拡大・元に戻す準備中は、再生・コマ送り・スライダー・速さ・モード・順番・書き出しを受け付けない。
AI 拡大中の Esc も egui / native の両経路で消費し、discard の再 pass で再生画面を閉じない。
詳細は [パラパラ再生の設計](flipbook-995-plan.md) §7〜§10・§14・§22.9・§23.7。

## ループアニメーション (§1.1094)

補正レイヤーとループアニメーションで共有するキャンバス入力では、`mask_edit::mask_polygon_vertex_undo_key`が
道具が多角形かつ未確定頂点があるときだけ、固定Ctrl+Zを頂点戻しとして消費する判断を返す。
文書Redo→文書Undoのキー順は`undo_ops`が所有する。FSは頂点戻しを先に処理し、未一致なら文書履歴へ進む。
FSの入力所有権・permit・native/egui両方の消費は既存App側に残す。Ctrl+Shift+Zは頂点戻しに一致せず
Redoへ進む。対象変更は保留の確定後に図形選択を外し、道具変更だけでは図形選択を外さない。
ループ側も同じ判断を使う。未確定Polygonの頂点戻しをtool変更・文書履歴より先に扱う。
ループは `canvas_input_owner` が Effect の間、LaDeleteShape／LaConfirmPolygon・多角形の頂点戻しで文書を変更しない。Mask の間だけマスク操作へ配送する。選択・CanvasMode の変更は `set_canvas_target` に集約し、持ち主または選択IDが変われば筆を確定し、未確定の多角形・図形選択・点・波紋ドラッグ・ビューのドラッグ・短押しSpaceを捨てる。選択IDが変われば種類によらずEffect、同じIDの履歴ではモードを保つ。
塗る／消すの変更は進行中の筆を打ち切らず、筆は押下時のpaintを離上まで保持する。
道具変更やfocus喪失は適用済みを確定し、未完の囲み／図形作成を捨てる。Escはworkの取消。
詳しくは[段Bの対応表](sns-animation-tool-stage-b-implementation.md#第2段の分岐対応表-b)を参照。

入口は一覧の右クリックだけ。新しい KeyAction は追加しない。
出力MP4/GIFの右クリックから構成を開く入口も持つが、キー操作は追加しない。
書き出しWindowはpopupと文字/数値/IMEを先に扱い、Esc/タイトル×/キャンセルでEditingへ戻る。
書き出し中のEscは取消要求だけで、終端まで画面を保持する。ExportDoneのEsc/×/閉じるはEditingへ戻る。
これらの子画面ではLa*へ配送しない。ExportDialogはSpace/Enter/Escを、Exporting・ExportDone・ConfirmReset・ConfirmClearFixedはSpace/Escをeguiとnativeの両配送で消費し、背面の再生・道具へ渡さない。後者はEnterを消費せず、専用のEnter確定操作を設けない。ConfirmClearFixedのEsc/×/「やめる」は削除取消でEditingへ戻り、背面のモーダルを閉じない。Spaceは背面の再生へ渡さない。

LaPaintAdd/Erase・LaToolBrush〜Ellipse・LaConfirmPolygon・LaDeleteShape・LaSpacePan・
LaScrubZoomHold は、App の実効 Keymap をそのまま使う。利用者の変更と `none` に従う。
LaTool* は押し直しも含め Range へ切り替える。LaShowMask は実効割当を消費するだけで表示を変えず、`fixed_key_overridden` にも残す（Escに割り当てても閉じない）。
元に戻すは `UndoLastAction` の実効割当。やり直しは既存アプリの固定 Ctrl+Y / Ctrl+Shift+Z。
筆／図形のドラッグ・ビューのドラッグ・ポインター保持中は履歴を操作しない。

固定入力は Space の短い押しと Esc の二つ。アプリ全体のモーダルの中だけの局所操作のため
KeyAction の対象外とする。popup→文字／数値／IME→子画面 (MaskJobPending・ConfirmReset・ConfirmClearFixed・書き出しWindow・Exporting・ExportDone)→キャンバスの順に入力を所有する。
キャンバスでは La* と重なった固定キーを実行しない。たとえば LaToolBrush=Esc なら筆を選び、
popup の中の Esc は popup が先に使う。Loading／MaskJobPending の取消は La* の割当で妨げない。
Space が LaSpacePan のときだけは、短い押下の再生と保持ドラッグのパンを両立する。
LaSpacePan を解除した場合、Space によるパンは無い。中ボタンは引き続き使える。

Space は押してから0.5秒以内、ポインターを5pt超動かさずに離したときだけ再生／停止する。
押下と離上の両方をEditingが所有した場合だけ有効。子画面では入力を消費してもshort_spaceを開始せず、子画面中に始まった押下の離上をEditingへ持ち越さない。
パンを捕捉した押下は、ポインターが原点へ戻っても再生へ渡さない。
パン／左右ズームは押下位置を基準にし、保持キーを離した後は移動を止め、ボタンの離上まで道具へ渡さない。
同frameのpointer・wheelは入力順に反映し、その後のPressは変更後の画像で判定する。
パン／ズームの保持キーは補正レイヤーと同じ、フレーム単位の実効KeyHoldを読む。
同frameのキーedgeとpointerの前後は扱わない。物理slotの区別を再実装せず、状態の組合せを増やさないため。
repeat は消費するだけで切り替えを繰り返さない。固定キーは egui / native の両配送から消費する。
Esc は筆の途中なら取消→流れ・揺れのEffectモードの入力中の線の取消→多角形の頂点列の取消→選択中の図形の選択解除→閉じる。線の取消は点または線入力の左ボタン捕捉があれば行い、点/LineInput/線入力の左ボタン捕捉を消してegui/nativeでclaimする。中ボタンやSpaceパン/スクラブズームの捕捉は残す。既存のモーダル内の局所取消なので固定キーのままとする。面処理の専用待機状態は持たない。
MaskJobPendingのEscは取消を立て、終端を待ってEditingへ戻る。同時に届いた結果も捨て、repeatで繰り返さない。
処理中は×を出さず、キャンセルだけを受け付ける。Space・La*・Undoは編集へ渡さない。
実際の閉じる入口は `close_loop_anim` のままとし、筆はそこで確定する。

ホイールでズーム、中ボタン／LaSpacePan の保持ドラッグでパン、LaScrubZoomHold の保持ドラッグで
左右ズーム。筆系の Shift+ホイールは既存の半径変更 helper を使う。
Editing は編集とプレビューの2枚。新しい押下・wheel・パン・左右ズームの開始は編集の枠内だけで受け付け、画像内判定より先に枠を判定する。捕捉済みのドラッグは枠外へ出ても継続する。プレビューは入力を受けない。子画面の間もpointerの最後の位置を更新し、戻った直後のwheelが古い編集位置を使わない。
名前は IME helper を使い、その編集中は La*・固定キー・画面の Undo を受け付けない。
数値の文字編集は `track_drag_value_focus` の wrapper へ登録する。描画前の所有を保持して、
Esc で数値の focus 契約が消えた後もモーダルを閉じず、Space は欄へ残す。
レールだけのフォーカスは数値の文字編集として扱わない。

設計からの調整と統括による検証の経緯は [段 B の記録](sns-animation-tool-stage-b-implementation.md) を参照。

wheelはパネル先頭で開始時のpopup所有を1回決め、popupが所有するパスは本文のmouse_wheelを無効にする。loop専用Pluginのinput_hookで、新RawInputの取込み前に終了したpopupのpendingだけを破棄する。通知の固定帯と固定scopeにより、派生状態の出入りで編集中の部品やpopupを動かさない。

## 付箋にする (§1.975 P2c-2)

`GridRefBoardPlaceImage` は Grid、`FsRefBoardPlaceImage` は FsImage の Press 操作で、
どちらも既定キーなし。一覧・画像閲覧の右クリック「付箋にする」と同じ受付を使う。
動画・音声・ページ一覧へは配送しない。一覧はカーソル位置の1枚（チェック中は対象外）、
画像閲覧は既存の編集済みコピーと同じ見開きの組を1枚に結合する。
編集モード・補正/解析パネル・対象ページの消しゴム補完中の拒否も既存コピーに合わせる。
焼き込む段は `bake_stage_clipboard`。F12 の操作は既存の mount 済み context から捕捉する。
表示・モードの Global 操作は追加せず、OS ホットキー、ツールの付箋ボード、トレイを使う。
名前の入力・管理画面の Enter / Escape は IME 対応のダイアログ内操作で KeyAction に加えない。
付箋自体の固定入力と通知・描画は P2b で接続する。実装・未実施の検証は
[付箋計画 §14.4](reference-board-975-plan.md#144-p2c-2-app-の-ui-接続-2026-12-03ビルドテスト独立レビュー未実施) を参照。

## AI の自動タグ付け (§1.946 AT1b)

`MenuCommandId::ToolsCreateAutoTags` はツールメニューの「AI でタグを付ける」。
`action: None` とし、KeyAction・既定キーは追加しない。
一覧の右クリックにも作成と範囲の消去を置く。範囲の消去は確認後の主ボタンクリックだけで確定し、
Enter では消さない。進捗窓の Escape は窓を閉じるだけで、処理の中止は「中止」で行う。

§1.978: 「AI でタグを付ける」の直後に、メニューだけの操作
`MenuCommandId::ToolsShowAutoTagProgress`（「AI のタグ付けの作成状況」）を置く。
`action: None` のまま KeyAction・既定キーを追加せず、メニューの表示・非表示・順序編集の対象にする。
`Running` / `Stopping` のときだけ有効で、窓だけを開き直す。
AI のタグ付け・AI 説明文で共有するフォルダの集計・確認モーダルは Escape でキャンセルし、
Enter では開始しない。固定のダイアログ内操作なので KeyAction 対象外。
両方の進捗窓の「閉じる」・×・Escape は表示だけを閉じる。
詳細は [フォルダ対象の設計](auto-tag-folder-978-plan.md) §3〜§5。

## 色覚シミュレーション（§1.931）

`ViewCvdSimToggle` は既定 Ctrl+Alt+V で、最後に選んだ型の表示を ON/OFF する。
`ViewCvdSimCycle` はオフ → 1 型 → 2 型 → 3 型 → 1 色覚 → オフと循環する。
`ViewCvdSimProtan` / `ViewCvdSimDeutan` / `ViewCvdSimTritan` / `ViewCvdSimAchromat` は
指定の型で ON にし、同じ型で ON ならオフにする。トグル以外の既定キーはなし。
すべて Global / Press で、キーの繰り返しでは切り替えない。一覧・静止画と音楽の全画面・
native 動画・ページ一覧で受け付け、IME・文字入力のフォーカス・モーダルでは抑止する。
文字の clipboard 命令（X/C/V）は egui-winit・native とも Alt（AltGr を含む）付きでは発行しない。Shift は許可し、egui-winit の専用 Cut/Copy/Paste キーと Windows の Shift+Delete / Ctrl+Insert / Shift+Insert は Alt の有無によらず従来どおり扱う。
起動時は必ずオフ。型と程度のみ保存し、画像の保存・書き出し・コピーには含めない。
詳細は [色覚シミュレーション設計](cvd-simulation-plan.md) を参照。

## 白黒漫画モデル (§1.925)

`FsMangaScopeCycle` / `FsMangaScaleCycle` は FsImage / Press、既定なし。
補正パネルと共通の `admit_manga_overlay` を通る。適用範囲は使わない→モノクロのみ→すべて→使わない。
有効化時は倍率自動、既に有効なら倍率を保つ。倍率は自動→2倍→4倍→自動、使わないときは通知だけ。
高画質以外のキー操作は値を保持して通知する。未導入は取得画面を出し、値を変えない。導入後も再操作が必要。
`FsAiModelReset` (既定 Alt+U、再割り当て可) は、高画質では通常モデルと重ね方を両方解除する。
低負荷では通常モデルの既存可否規則を保ってリセットし、重ね方を保持して通知。無効では両方保持する。
U / Shift+Uと通常モデルの直接選択は重ね方を変更しない。ゲームパッドの通常モデルのピッカー項目には追加しない。割り当てるX+方向リングでは画像の押下操作として選べる。
通常モデルの一覧は、使用中の選択の枠を「自動」の直下に番号順で含む。
U / Shift+U とゲームパッドの通常モデルのリングはこの共通の一覧を巡回し、空枠は省く。
枠への直接キーは追加しない。上記のピッカー対象外は白黒漫画の重ね方だけを指す。
取得画面のクリック・タイトル×はダイアログの固定操作で、KeyActionを追加しない。

## 魚眼ズームと写真の板の傾け

| Action | Context | Trigger | 既定 |
| --- | --- | --- | --- |
| `FsFisheyeIn` (魚眼で寄る) | FsImage | Press | なし |
| `FsFisheyeOut` (魚眼で離れる) | FsImage | Press | なし |
| `FsPlaneTiltReset` (写真の板の傾きを戻す) | FsImage | Press | なし |
| `FsResetView` (移動・ズーム・自由回転を元に戻す) | FsCommon | Press | なし |

「魚眼で寄る」「魚眼で離れる」は1押下で1ノッチ。キーから入るとレンズ中心はcanvas中央。
`FsPlaneTiltReset` は傾きだけを恒等へ戻す。魚眼のstrengthが0なら終了し、正なら魚眼を保つ。
PlaneViewでないときは何もしない。操作カスタマイズと操作APIで割り当て・解除できる。

| 固定入力 | 動作 | keymap対象外の理由 |
| --- | --- | --- |
| Ctrl+Shift+ホイール | 単ページ・見開きの静止画で、上へ回すと数ノッチに分けて画面を覆いながら倍率と歪みを強める。下へ回すと倍率・位置を保って歪みだけ弱める。最初のカーソル位置をレンズ中心に固定 | ポインター位置と連続量を使う操作 |
| 魚眼中のShift+左ドラッグ | レンズだけ動かす。押下時に所有を固定し、途中の修飾変更ではパン/回転へ渡さない | ポインター位置を使う連続操作 |
| Ctrl+Shift+左ドラッグ | 対象の単ページ・見開きの静止画を板のように傾ける。裏側まで回せ、レンズ中心の下の点を回転中心とする。押下時に所有を決め、離すまで修飾の変化でほかのドラッグへ渡さない | ポインター位置・移動方向・連続量を使う操作 |

傾けは魚眼に入る前から使える。最初の0でない移動でstrength 0のPlaneViewに入り、押した位置をレンズ中心とする。
傾けの所有は押下から解放まで保ち、途中で恒等姿勢を通っても継続する。離したときにstrength 0かつ恒等なら終了する。
魚眼のstrengthだけが0になっても傾きがあれば継続し、予測と実適用は同じ恒等・ドラッグ所有の情報で終了を判定する。
見開きの傾けはanchorの一致する見開きの素材記録がある押下だけで所有を取る。記録が無い仮配置では所有を取らない。
対象外の表示では既存の配送と可否を保ち、自由回転が有効な表示では自由回転、無効な表示では何もしない。
元画像ホールドの割り当て・解決は変えず、そのpassで2Dが選んだ元画像を魚眼でも使う。
魚眼はクリックの分類で変換ありとなり、修飾なしクリックと魚眼中に始めた左右タップではページを送らない。
中央タップ、ピンチ、パン、上下バーは継続する。入場前から続く接触は開始時の配送を保持する。
ダブルクリック・フィット変更・ページ/slice変更・表示所有者の交代で終了する。窓内F11とscoped mountは保持する。
ルーペ・ピクセルグリッド・ナビゲータは描かず、トグルは保持する。範囲コピーは拒否し、保存/画像コピー/書き出しは直近の描画snapshotを使う。
[操作・入口条件・終了経路の正本](fisheye-plane-view-plan.md)を参照。

§1.843: 設定の確認と変更を許可した AI は、`get_operations` でキー・リング・マウスボタン・ジェスチャーを確認し、`set_operations` で既存の操作カスタマイズ確定経路を通して変更できる。競合は窓と同じ警告で保存を止めず、空きの確認は所属文脈ではなく画面で絞る。固定の入力と既定キーは変えない。

一覧の「先頭」「末尾」ボタンは、リングと同じ `GridMoveFirst` / `GridMoveLast` の端移動を共有する（Shift による範囲拡張はしない）。

§1.851: コレクションメニューと、コレクション直下の見つからない項目の右クリックに
「見つからない項目をすべて外す…」を置く。件数とパスを確認してから登録をまとめて外す管理操作のため、
`MenuCommandId::CollectionsRemoveMissingCurrent` は `action: None` とし、KeyAction・既定キーは追加しない。
参照解除の確認ダイアログは、既存の `dialog_enter_pressed` / `dialog_escape_pressed` を通して
Enter で「外す」、Escape で「キャンセル」を受ける。IME 変換中とメニューを選んだ同じフレームの
Enter は確定に使わない。ダイアログの確定・取消入力なので keymap の対象外とする。
詳細は [見つからない項目の一括解除設計](collection-missing-bulk-remove-851-plan.md) を参照。

§1.476: main の閲覧中のタグ欄は、既存の固定 Enter 確定（`submit_tag_search_input`）で検索する。
IME 変換中は検索せず、変換確定後の Enter で確定する。TextEdit の確定操作なので KeyAction は追加しない。
一覧▼のタグ選択と種類変更も確定とし、閲覧無しでは入力停止 300 ms 後に検索する (§1.1032)。
Ctrl+S / Ctrl+G も同じ入力待ち・閲覧中の確定待ちを使い、IME 変換中は発火しない。確定・取消後に待ち直す。

**タグビューの本の移動（§1.802）**

メインのタグ結果から開いた本・フォルダでは、一覧の `GridTreeFolderPrev/Next`（既定 Ctrl+↑↓）と
`GridSiblingFolderPrev/Next`（既定 Ctrl+PageUp/Down）、全画面の `FsCtrlNavPrev/Next` と
`FsSiblingPrev/Next` が、どちらも本を開いた時点のタグ結果の絞り込み・並べ替え順で前後の本へ移る。
Tag scope の凍結列を使い、結果一覧そのものでは一覧の両操作とも何もしない。
結果の画像を直接全画面で見る場合や結果の行を特定できない場合は案内だけで、物理順へは移らない。
一覧では main の open・履歴移動・一覧更新・hydration などの要求が進行中なら拒否し、累積しない。
DirectNavigation の走査待ちだけは例外として受理し、既存の経路で退役する。全画面も既存の受付拒否を保つ。
ページ一覧からも位置が求まる場合だけ同じ移動を受け付け、求まらなければページ一覧を閉じない。
既存の KeyAction と実効キーを使い、新しい Action・既定キー・固定入力は追加しない。

`FsListOrderPrev/Next`（既定 Ctrl+Shift+↑↓）も Tag scope を使える。全画面専用であること、
全画面を保つ着地、準備中は拒否して累積しない契約は維持する。独立した別窓・F12 linked の
一覧順操作と、タグビューのスライドショーの次フォルダ移動は拡張しない。
一覧の BS でタグ結果へ戻ると再検索し、抜けてきた行を完全なパスで選ぶ。同名の行も取り違えない。
移動先行へ直接着地した場合は一覧の BS 1 回、Folder 行の中の書庫へ着いた場合は Folder 行を経由する。
全画面の BS は従来どおりページ一覧へ戻る操作で、その後の一覧の BS と区別する。
詳細は [タグビューの結果順ナビゲーション設計](tag-view-result-order-navigation-802-plan.md) を参照。

§1.791: 動画・音楽の相対シークとマーカー前後移動は再生／一時停止の意図を維持する。
engine EOF 後の位置移動と、`VideoSeekStart`（既定 W）の「最初から再生」は再生を始める。
既存の KeyAction・実効キー・固定矢印のルーティングは維持する。

2026-11-14: 「文字起こしを作る」「文字起こしの作成状況」はツールメニュー、
「文字起こしを作る」「文字起こしを削除」は一覧の右クリックから操作する。
長いバッチ処理を明示的に始める管理操作のため、既定のショートカットは設けない
（既存の AI 説明文と同じく MenuCommandSpec.action は None）。

2026-11-04 受入 E: `GlobalLocalSearch`（既定Ctrl+F）はPDF/EPUBのページ表示中には
現在地フィルタを開始せず、「本のページ表示中は現在地を絞り込めません」と短く通知する。
既存keymapによる発火・focus/IME/modalの受付規則を維持する。ファイルメニューの同項目は
無効化して同じ理由をtooltipへ出し、固定検索欄も同じ可否・文言を使う。

## スクリプト操作の割り当て（§1.363 段1〜5）

§1.939: `GridScriptSlot1..20` / `FsImageScriptSlot1..20` / `FsVideoScriptSlot1..20` を
Grid / FsImage / FsVideo に追加する。いずれも Press、既定キーなし、表示名は同じ「スクリプト操作 N」で、
同じ番号のスロットを実行する。Global の `ScriptSlot1..20` と保存済み設定は維持する。
既存の3つのキー受付位置で、その画面の組 → Global の組の順に問い合わせる。別画面の組は消費しない。
これはスクリプト同士の順序で、ほかの全操作に優先する意味ではない。nativeのVideoPlayPauseなど、既存の前段の操作は先に受け付ける。
ほかの操作と同じキーにすると画面・処理位置によって優先順が異なるため、重ならないキーを選ぶ。
操作カスタマイズの「キーから割り当て」では、場所が「すべて」または複数の編集モードなら候補名に実際の場所名を添える。
競合の操作名にも場所名を添え、一覧の場所欄は個々の編集モード名を示す。表示名が同じでも区別でき、ini名と保存内容は変えない。
egui の動画・音楽は既存 `fs_video_key_context_active` で FsVideo を選び、native の転送も FsVideo を含む。
同一画面内は Hard、Global と画面別の重複は ActiveOverlap の警告とし、設定の保存は妨げない。
編集・ページ一覧・IME・自動繰り返し・利用資格と F12 の所有経路は従来どおり。
リング等は既存の画面別 `RingActionId::ScriptSlotN` を使い、新しい RingActionId は足さない。
MCP は表示名ではなく一意な ini_name で指定する。画面別の取得は既存の context から導出する。
実装と未実施の検証は [操作スクリプト設計](operation-script-plan.md) §19 を参照。

`ScriptSlot1`〜`ScriptSlot20` は Global / Press の20操作で、表示名は
「スクリプト操作 N」。既定キーはすべてなし。操作カスタマイズでキーの変更・解除と、
一覧・画像フルスクリーン・動画フルスクリーンのリング／マウスジェスチャ／
戻る・進む・ホイールクリック／ゲームパッド X リングへの割り当てを保存できる。
`RingActionId::ScriptSlot1..20` は同じ番号の `KeyAction` に対応し、キー操作の行へ併記する。
保存IDは `script_slot_1`〜`script_slot_20`。新しい既定割り当ては設けない。

段2aでは一覧のキー・リング・ジェスチャ・マウスボタン・右クリックと、画像の全画面の描画前の
入口（ROOT予備キー経路・パッドXリング）を実行の中心へ接続する。キーは自動繰り返しで起動しない。
共通の利用資格でcontext・viewerの表示先・起動種別と、編集／ページ一覧／モーダル／文字入力／Remote／読み込み状態を判断する。
§1.927 段1では、メインcontextに結び付いた通常のF12画像窓がActiveのときもスロットを使える。
F12のviewer面ではイベントを検出しない。一覧の面でのスロット・イベントは継続する。
F12の動画／音声、独立窓・別context・BrowserView・開閉中／切り替え中の窓は拒否し、既存の割り当てと入力経路を保つ。
段2bでは全画面の通常・転送キー、戻る／進む／中ボタン、リング／ジェスチャ、右クリックの要求を
描画の所有者へ返し、メニューと表示設定の適用が済んだ所有pass末尾で実行する。
同じフレームの2つ目の要求、表示対象の変化、ページ一覧への切り替え、描画の終了、保留された
ホイールとの組み合わせは通知して破棄する。段3で動画・音声の共用実行関数とnative入力を接続する。
nativeのScriptSlotもGlobalの転送対象とし、VKの照合順を保ったまま非repeat押下だけを受ける。
Browserキーの押下所有とAppCommandの重複抑止は§1.864の既存経路を使う。
音楽表示には既存のキー処理がないキャプチャ・シークストリップ切替を追加しない。
コピーのスクリプト操作は、既存のKeyActionとキー受付の文脈に合わせ、画像・一覧だけを対象とする。
通常native動画の右クリックメニューの実行は段3の対象外とし、共通モデルの項目と選択後のスロット返却だけを保持する。
ROOT にフォーカスがある全画面のキーは ROOT の pass で扱う。§1.897 で共有 Context の子 pass への転送を撤去した。
演出中は専用の終了キーを描画前、残りを描画後に同じ ROOT handler で処理する。全画面の終了・移動の受付があるフレームは後段を省く。
残りの ROOT の押下の排出は update の 1 か所 (テキスト入力・モーダルの所有を除外、離しは保持)。実装・未検証の記録は [設計](page-turn-root-keys-897-plan.md) を参照。
ページ一覧の実行可能集合には含めない。操作カスタマイズの表示名は固定の「スクリプト操作 N」で、
読み込み結果に依存させない。`label` は環境設定「拡張と診断 → 操作のスクリプト」のスロット一覧と
右クリックメニューだけに表示する。有効化・初回確認は環境設定の下書き → OKで一緒に確定する。
初回確認と既定への復帰確認のEnter / Escapeは `dialog_enter_pressed` / `dialog_escape_pressed` を使う。
Enterでは既定確定せず子で消費し、Escapeでは子だけを取り消す。
環境設定の子モーダルの確定・取消のためkeymap対象外で、新しいKeyAction・既定キーは追加しない。
全体の設計は [操作のスクリプト](operation-script-plan.md) を参照。

`FsDepthParallax` と `FsSlideshow` は画像のスクリプトからも使える種別Aで、イベントからは不可。
キーのconsume・判定・実行の位置は保持し、3Dの動画／音楽抑止、スライドショーの音楽抑止と
360°抑止の純粋判定だけをスクリプトと共用する。本体は既存の `toggle_depth_parallax` /
`toggle_fullscreen_slideshow`。Sのconsume→D実行→360°判定→V実行→S実行の順序を変えず、
同frameのS＋V・D＋S、D後の表示抑止、重複割り当ての先勝ちも維持する。
新しいKeyAction・キー・リングの割り当ては追加しない (§17.2)。

## 3D 写真

`FsDepthParallax` は画像閲覧 (`FsImage`) の `Press` 操作、既定は
<kbd>D</kbd>。再度押すか右パネルの×で終了する。操作カスタマイズで変更・解除できる。
MainWindow / Fullscreen / DetachedWindow（枠なし全画面を含む）の単ページ静止画を対象とする。
複数ウィンドウモードの窓や独立した静止画 context でも使えるが、
プロセス全体で 1 context だけが 3D を所有できる。ほかの context が所有中なら入口で拒否し、
その context の状態は変更しない。動画・アニメーション・見開き・連結読み・
編集・紙めくり中では受け付けない。360度表示からは3Dへ切り替える。
3D中の360度切替は受け付けない。
3D中も既存のSキー (`FsSlideshow`)・上部の再生 / 停止ボタン・リングの `ImageSlideshow` を受け付ける。
上部の「…」は引き続き出さない。360度中のSキーと上部再生ボタンの抑止、リングの従来動作は維持する。
新しいKeyActionや割当は追加しない。先読みと起算の条件は [§1.771](depth-slideshow-plan.md) を参照。
F12 の ON / OFF による表示先切替と、main の F11 による MainWindow / Fullscreen 切替では
3Dを終了し、`FsDepthParallax` の実効キー（既定D）での再開を通知する。
別ウィンドウの窓内で F11 により通常表示 / 枠なし全画面を切り替えた場合は3Dを継続する。
F11 / F12 も既存の `FsToggleWindowMode` / `ToggleDetachedViewerMode` の実効キーを使う。
フル機能 + メディア別窓の独立 Video / Audio から静止画へ進むと、同じ context のまま
メディア窓 A を退役して静止画窓 B に交換する。B の画像送りでは3Dを継続する。
F12 は現在の独立性を継承せず、設定に従う表示先・独立性を一緒に確定する。
遅延 reopen 中に現在項目が無い場合も、残る binding の session に適用する。
独立 context が pause / park / fork / close などで live pass を失うときは3Dを終了し、
一時的な context mount では終了しない。
main 以外の独立 context から開いたモデル確認の Checking / Confirm と、書き出しの全 phase は、
共通 modal に加え、所有窓の OS close・他窓の activation・外部 open・自動送りを拒否する。
所有窓以外の OS close、main owner のモデル確認、環境設定由来のモデル案内には、この追加制限を広げない。
main 以外の独立 context に `active_detached_transition_outstanding()` がある間は、モデル確認・書き出しの modal を
開始する入口だけを通知付きで拒否する。導入済みモデルを使う通常の3D入場は、この条件では拒否しない。
モデル案内の Running / Done / Cancelled / Error は非 modal のまま。詳細は
[3D 写真設計](depth-parallax-plan.md) §6.4.3 を参照。
3D中も `FsBgCycle`（既定Shift+B）とリングの背景色サイクルを受け付ける。
透過画像だけで黒→白→市松（AIアップスケール中は黒/白）を循環し、3Dは終了しない。
書き出しダイアログを開いている間はモーダルのため受け付けない。
消しゴム・隠蔽加工・補正レイヤーの修飾なしDは、それぞれの編集文脈だけで使う。
I / Tab (`FsToggleMetadata`) と 3D 中の上部バーの設定パネルボタンは、同じ表示切替を行い設定に保存する。
非表示は次回の 3D 開始時も保たれ、折りたたみ状態とは独立する。表示中のボタンは押された色になる。
見出しの三角とパネルボタンのクリック / タップは固定のマウス操作で、新しい KeyAction は追加しない。
マウス追従は連続操作のためkeymapの対象外とする。
見出しの折りたたみ・展開はパネル上の部品へのマウス・タッチ操作なので `KeyAction` を持たない。
3D中のマウスのCtrl+左クリックは、その画面位置の深さを「止まる深さ」に入れる固定入力。
ポインター位置を必要とし、離散コマンドではないため `KeyAction` の対象外とする。
案内は「左Ctrl+クリック」とし、右Ctrlの既定 `FsOriginalPreviewHold` は元画像の一時表示を優先する。
元画像ホールド中は深さを変更せずページも送らない。変換のないときの修飾なしクリックとタッチのタップはページ送りを保つ。
3D 中も通常表示と同じ `fs_zoom` / `fs_pan` / `fs_free_rotation` を使い、既存キー・Ctrl+ホイール・ピンチ・
ドラッグ・Ctrl+ドラッグ・中ボタン・Ctrl+Space のスクラブ・ゲームパッドの通常ズームとパンを受け付ける。
拡大・パン・回転中の修飾なしマウスクリックはページを送らず、ダブルクリックで表示をリセットする。
Ctrl+クリックは変換中も止まる深さを選び、ドラッグと判定された場合だけ自由回転する。
はみ出す表示でのページ内スクロール・読み始めの初期位置も通常表示と共通。
フィット循環と上部メニューの抑止は維持し、ゲームパッドのピッカーのフィット行も変更不可とする。
Z の部分拡大ズームとナビゲータは引き続き休止する。新しい KeyAction・既定割り当ては追加しない。
詳細は [3D の表示変換](depth-view-transform-plan.md) §3 を参照。

3Dパネル下部の固定案内は、Ctrl+クリックの固定文言と、現在の
`keymap.chord_labels(KeyAction::FsToggleMetadata)` を ` / ` で結んだ
「パネルを隠す・出す」の行を表示する。既定は `I / Tab`、未割り当てなら後者の行を出さない。
Appが描画ごとに案内を作り、UI側はkeymapを参照しない。
キー、リングの `ImageToggleMetadata`、上部バーのボタンは共通の `App::toggle_depth_panel` を通り、
隠すたびに全割り当て（既定は `I / Tab`）か上部バーのボタンで再表示する案内を1回通知する。
未割り当てなら上部バーのボタンで再表示する案内だけにする。
表示へ戻すときと、非表示を記憶したまま 3D を開始するときは通知しない。

## 左右ドラッグによる連続ズーム

既定は Ctrl+Space を押しながら primary pointer（ペン／マウス左ボタン）で左右ドラッグ。
右で拡大、左で縮小し、押下位置を固定したまま開始時の倍率と pan から毎回計算する。
100 px で2倍／半分、開始しきい値は中ボタンドラッグと同じ4 px。
しきい値内では書き戻さず、直前の倍率と pan を保つ。通常・編集は0.1～50倍、
Z ズームは既存の0.05～16倍を維持する。360では入力だけを所有し視点は変更しない。

| Action | Context | Trigger | 既定 |
| --- | --- | --- | --- |
| `FsScrubZoomHold` | FsImage | KeyHold | Ctrl+Space |
| `EraseScrubZoomHold` | Erase | KeyHold | Ctrl+Space |
| `ConcealScrubZoomHold` | Conceal | KeyHold | Ctrl+Space |
| `CropScrubZoomHold` | Crop | KeyHold | Ctrl+Space |
| `TextScrubZoomHold` | Text | KeyHold | Ctrl+Space |
| `LaScrubZoomHold` | LocalAdjust | KeyHold | Ctrl+Space |

この6操作だけ `FullChord` policy を使い、通常キーと修飾キーの組合せを許可する。
従来の KeyHold は `SinglePlainKey` のまま。修飾は完全一致で、Ctrl+Space は
`FsSpaceCheck` を発火させない。Crop の Ctrl 併用パンも含め、共通 helper でズームを優先する。
描画・選択等のドラッグ中は開始しない。パネル上で開始せず、開始後はパネルを横切っても続く。
各モードの入力経路は共通 helper をパネル上の通常操作を拒否する判定より先に呼ぶ。
パネルの許可は `can_start` にだけ渡し、開始済みの Space パン／scrubby の継続・解放を遮断しない。
chord または primary を離すと倍率変更を終了し、通常・編集の PDF は最終倍率で再描画する。
chord を先に離した場合も primary を離すまで同じ押下を所有し、描画・クリックへ流さない。
通常閲覧は単ページ・見開き・縦横連結の静止画キャンバスが対象で、分析・動画・音声・音楽・ページ一覧は対象外。
分析モードはガイド操作との組合せを増やさず、従来のホイール／中ボタンズームを使う。
TextEdit／IME／modal／非アクティブ窓の既存入力所有を優先し、detached の配送経路は変更しない。
距離の単位は egui の論理座標 (UI 倍率 100% で画面 px と一致)。
実機確認 (観測者: ClaudeCode、2026-10-29、利用者の許可を得て操作。`--data-dir` で隔離したデータ、
keyzoom-1470 の dev-runtime ビルド 05:32): 閲覧中に押した点を固定したまま右で拡大・戻すと縮小し、
離した後のページ送りは起きなかった。消しゴムモードで左右ドラッグが縮小・拡大になり描画されず、
Space だけではパン。消しゴムの `ErasePreviewHold` は押している間だけ結果が出て、描画途中の押下は無効、
プレビュー中のドラッグは描かれなかった。ほかの 4 編集モード・切り抜きのパネル越し・見開き / 連結・
分析モードでの非動作・中ボタンの感触・キー変更は未確認。

右 Ctrl+Space では従来の `FsOriginalPreviewHold` も成立し、元画像表示を併用する。
入力方式によっては Ctrl+Space が入力の切り替えに使われるため、その場合は操作カスタマイズで別のキーへ変更する。
中ボタンと scrubby は種類・開始した面（閲覧／編集）・開始時の持ち主を持つ一つのドラッグ状態を共有し、同時開始しない。
閲覧と編集の入力処理は自分の面で開始した scrubby だけを継続・終了する。
面または `fs_zoom_owner()` が変わったら、値を書き戻さずに状態を破棄する。終了した primary は解放まで既存の抑止へ渡す。
組合せを減らすため、chord 解放後の再開・パンへの切替は設けず、同じ primary の終端まで所有する。

ページ一覧は「ページ一覧の表示切替」`FsPageOverviewToggle`（FsCommon / Press、既定 O）で開閉する。
操作カスタマイズの短い操作名、リング／ジェスチャ／マウスボタン／パッドの候補とガイド、HUDの案内も
同じ名称を使う。詳細説明は「O キーと同じ操作。もう一度実行すると一覧を閉じる」と案内する。
`image_page_overview` の保存IDと既存割り当ては維持する。「本をページ一覧で開く」や
「フルスクリーンを閉じて一覧へ戻る」とは別操作で、一覧中のヘルプ文脈名「本のページ一覧」は変更しない。
動画／音声／編集モードでは入場しない。S／Shift+S／Ctrl+S、Ctrl+O、編集の O は従来どおり。
受理済み移動が未提示の間はanimationのON／OFFにかかわらずOによる新規入場を受け付けない。
既存`fs_navigation_sequence_blocks_new_target()`と`page_turn_barrier_active()`を
既存`page_overview_available()`へ集約し、OpenとSelectで共用する。受理済み移動を保持し、
完了後にもう一度Oを押す。新しいpredicate・pending・replay・取消や一般lockの新案内は加えない。
HUD／リング／パッドも`open_page_overview_for_viewer`→`open_page_overview`の同じ受付へ通す。
入場要求の保留・自動再実行・新しい取消処理は作らない。Oの既存operation観測が通常flat完了へ
進める場合と、一覧入場の受付がownerを変更することは区別する（2026-10-27の新coordinator手順2、
一覧設計書§25.4）。旧選択肢2の即退役を採択した意味ではない。独立レビューP2追補の指定自動検証は同§25.7で成功し、
同§25.6の統合時の成功と区別する。

Oは既存のfocused Slideshow／overflowの「次のキーで閉じる」処理より後に判定する。
受理した共通一覧入場ではkeyboard／HUD／ring／gesture／padとも`dismiss_fs_transient_menu_state()`で
spread／fit／panoramaのboolとoverflowを終了し、physical streamを維持する。
keyboard次キーdismiss／HUD Close／HUD Overviewが共用するのはoverflowだけの`dismiss_fs_overflow_panel()`。
拒否されたring入場はchromeを残し、ring全体の一括resetと通常キーのdismiss規則の変更は行わない。
rotation／seek等のegui Popupは表示／keepされなければ所有viewportの`Memory::end_pass`で自然に退役する。
keyboardのseek ownerは従来どおりOを拒否し、非keyのring入場後はowner pass終端で自然に閉じる。
兄弟viewportへ影響する`Popup::close_all`やroot ctxへの明示popup closeは加えない。
context menu／modal／overlay編集／pickerの既存入場拒否と、info panelの永続lockは維持する。
fullscreen tag pickerも既存common modalに含む。通常adjustment panelは非focusedなら入場できる場合があるが、
front-menu captureには含まれず、focused TextEdit／IMEは既存keyboard ownerがOを止める。
metadata／infoのlock・明示表示・hoverと、非永続のhover tooltipは旧menu captureとして一括resetしない。
一覧中の scope は Global + FsCommon + FsPageOverview とし、FsImage／Rating は同時 active にしない。
一覧確定は `FsPageOverviewConfirm`（Enter）、画面送りは `FsPageOverviewPagePrev`／
`FsPageOverviewPageNext`（PageUp／PageDown）、先頭末尾は `FsPageOverviewFirst`／
`FsPageOverviewLast`（Home／End）、列数は `FsPageOverviewColumnsLess`／
`FsPageOverviewColumnsMore`（既定なし）。新規操作はすべて Press／no-repeat。

一覧の実行可能集合は `FS_PAGE_OVERVIEW_ACTION_PRIORITY` を正本とし、新規一覧操作、
`HelpShowContextShortcuts`、`FsToggleWindowMode`、`ToggleDetachedViewerMode`、
`ToggleAlwaysOnTop`、`FsCtrlNavPrev`／`FsCtrlNavNext`／`FsSiblingPrev`／`FsSiblingNext`
に限る。表示先と navigation の既存 gate でさらに絞り、独立静止画窓の F12 は含めない。
ヘルプ・ボタン・リング／ジェスチャ・パッドも同じ集合を使い、許可外の保存済み割当は実行しない。
`FsClose`／`FsBackToList`、背面の画像操作／評価／slideshow へ fallthrough しない。
一覧を取消した後は通常の割当へ戻る。

一覧のactive rendererも通常viewerと共通のpointer recognition／guide描画を通る。
右ドラッグring／gestureと中ボタン短押しは既存の認識・取消・primary suppressionを使い、
保存済み割当を上の有限集合へdispatchする。X長押しringは一覧中も案内を描き、
許可slot／「無効」slotのlabelとrelease時の実行gateを一致させる。
activeのlabelは現在ownerの集合、passiveのlabelはそのimmutable `overview.executable_actions`を使う。
集合・scope・新規Actionは増やさず、短右click／画像long-press menu、中ドラッグzoom、
通常ページ送り・wheel pan／zoomを一覧へ流さない。
TILE11の接続修正・検証記録は[一覧設計書§23](detached-book-page-overview-plan.md#23-一覧で省略された共通入力案内の接続tile112026-10-13)を参照する。

修飾なし矢印は一覧 cursor の固定ナビ、Esc は一覧取消の固定操作で keymap 対象外。
どちらも通常 viewer と共通の固定入力／IME-safe 契約を保ち、TextInput／IME／modal を優先する。
背景クリックでは取消しない。OS／タイトルバーの窓 close は従来の terminal close。
入力優先は modal・text・popup → 固定 Esc → ヘルプ → toggle → F11／F12／最前面 →
Ctrl／sibling navigation → Confirm → その他の一覧操作／固定 cursor とし、一つの edge を一度消費する。
toggle を Enter に割り当てると Confirm との競合を表示し、実行時は toggle だけで一回取消す。
潜在的な競合は一時的な modal／nav lock によって消さず、一覧の全許可集合で検査する。

## 見開きでの補正ショートカット（§1.959）

正本: [spread-adjust-shortcut-959-plan.md](spread-adjust-shortcut-959-plan.md)。画像フルスクリーンで補正の値を書く
ショートカット (`FsAiModelNext/Prev/Reset`・`FsAiModel*` 直接・`FsMangaScopeCycle`・`FsMangaScaleCycle`・
`FsDenoiseCycle`・`FsPostFilter*`・`FsAdjustSlot1..10`・`FsAdjustSlotDefault1..10`・
`FsAdjustCopyGlobalDefaultToFavorite`・`FsClearAdjust`) は、見開きで画面に 2 ページが出ているとき、
**表示中の 2 ページに同じ変更**を書く。対象のページは `App::shortcut_adjust_pages` だけが決める
(末尾の表紙補助表示・同じ idx・補正できない項目は除き、単ページ・表紙単独・横長単独は基準の 1 ページ)。
書き先は基準のページに合わせる (2026-12-02 利用者決定): 基準のページは今の単ページと同じ層
(`resolve_adjust_scope`) に書き、相手のページは、その後でもまだ行き先の値でなければ相手の個別設定に書く
(無ければ作る。相手の標準は書かない)。相手に書くのは操作が変える項目だけ (スロットの適用はスロットの値)。
循環の行き先は基準のページ (`fullscreen_idx`) の値から決める。Undo は 1 件。トーストは見開きのときだけ
「（見開きの 2 ページ…）」を足す。補正パネルの操作 (L/R セレクタで選んだ片側) と、ゲームパッドのリング
ピッカー (基準のページ) は対象外。
本のページが基準の Ctrl+Alt+数字 / Ctrl+Alt+- は標準が無補正固定のため警告して拒否し、見開きの相手だけが本のページなら相手の個別設定を保持する (§1.958)。

## 見開きのまま 1 ページ送り（§1.796）

| Action | Context | Trigger | 既定 |
| --- | --- | --- | --- |
| `FsSpreadStepPrev` | FsImage | Press | なし |
| `FsSpreadStepNext` | FsImage | Press | なし |

「見開きのまま 1 ページ戻る / 進む」は読み順固定。ページ単位の見開きでは表示単位の
先頭を nav 上で 1 つ移し、その起点で以降の組を作る。端では巡回せず何もしない。
単ページ・横長分割・連結読みでは `FsPagePrev/Next` と同じ解決を使う。
構成ありの本も対象とし、単独指定・白紙対向・表紙の境界を保つ。コレクション最上位は対象外。
既存の見開き調整と保存値は変更せず、通知・HUD は出さない。既定割当なしで
リング・マウスボタン・ジェスチャ・ゲームパッドの候補にも追加する。
通常送りでも起点を保ち、組の意味の受理済み変更と本の切替・編集への単ページ化・閉じる操作で退役する。
押下は既存の frame 単位 coalescing と operation attribution を使う。着地の演出は行わず、
演出中は解決済みの意図を既存の 1 件予算で持ち越す。正本は [設計 §3–5](one-page-step-plan.md)。

単一行入力の右クリックメニュー（§1.768）は、既に開いていたメニューを Esc で閉じた場合、
その viewport・delivery frame の egui / native Esc を共有 claim する。背面の検索終了や親 dialog の取消へ渡さない。
IME と共通の Context pre-input 境界で、RawInput の viewport・pass・Memory が保持する popup ID を一度捕捉する。
親の `app_escape_allowed` は所有者の有無、メニューの claim は同じ snapshot と対象 popup ID の一致を読む。
helper 到達時の Memory や `any_popup_open()` は再観測せず、途中の open / close / 別メニューへの切替で所有者を変えない。
同じ RawInput の右クリック release と Esc で初めて開いて閉じたメニューは claim せず、親が Esc を扱う。
この pass 内の描画によって親の先読み判断を変更せず、次の pass の新しい Esc は通常経路へ戻す。
IME 変換中はメニューの追加 claim を行わず、IME / TextEdit の処理を優先する。

## ページ内スクロールと指定順の移動（§1.474）

| Action | Context | Trigger | 既定 |
| --- | --- | --- | --- |
| `FsPageNScrollNext` | FsImage | Press（リピート可、SinglePerFrame） | K |
| `FsPageNScrollPrev` | FsImage | Press（リピート可、SinglePerFrame） | J |
| `FsPageScrollUp` / `Down` / `Left` / `Right` | FsImage | Press（リピート可、SinglePerFrame） | なし |
| `FsPageScrollOrTurnNext` / `FsPageScrollOrTurnPrev` | FsImage | Press（リピート可、SinglePerFrame） | なし |

通常のページ単位の静止画（単ページ・見開き・分割片側）で使う押下操作。
3D 写真の単ページも対象とする ([表示変換設計](depth-view-transform-plan.md) §3.5)。
前面 UI・TextInput・IME・modal・右クリックメニューの所有を優先し、連結・Z ズーム・360 度・
分析・比較・編集・範囲キャプチャ中は新 Action を消費しない。動画・音声の J / K は従来のマーカー移動。
画像のリング・ジェスチャ・マウスボタン・パッドX+方向にも割り当てられる。

修飾なし ↑↓ は共通設定で「ページ送り」（既定）/「ページ内スクロール」を選ぶ。
通常ホイールは独立した設定で、この2つに加え「スクロール＋ページ送り」/「ズーム」を選ぶ。
↑↓ は固定ナビゲーションのままで keymap 対象外とし、
文脈依存の置き換えを既存の固定入力 helper で行う。Shift+↑↓ はページ送り（スタック読書中は
従来のスタックジャンプ）、←→ は従来どおり。ホイールはマウス入力のため keymap 対象外。
ページ内スクロールでは縦成分を上下、Shift+ホイール・チルトの横成分を左右に使う。
Ctrl+ホイールはズーム、Alt+ホイールとシークバー上のホイールはページ送りのまま。
ズーム設定は修飾なしホイールを既存の Ctrl+ホイールと同じカーソル基準のズームへ通す。
Shift+ホイールはズーム設定でも何もしない。対象外の表示では従来経路を保つ。
egui の右クリックメニュー中は、上下キーのページ内スクロールと、ホイールのページ内スクロール・
スクロール＋ページ送り・ズームを消費して何もしない（新 Action の不消費とは区別する）。

↑↓・4 方向は表示領域の大きさに対するキーのスクロール量（既定16%）、ホイールは1ノッチの量
（既定20%）を連結読みと共用する。4 方向は画面基準で綴じ方向によらない。
はみ出さない軸は不動、端で停止し、手動前後移動ループが ON でもページは送らない。

K / J は「N 字スクロールの順序」の設定に従う次 / 前の1組。縦優先（N 字、既定）は下へ読み、
下端で読み方向へ1列進んで上端へ戻る。横優先（Z 字）は読み方向へ進み、横端で1段下がって
読み始め側へ戻る。前は逆順。1回の移動量は `fullscreen_n_scroll_step_percent`（10〜100%、
既定85%で端でなければ15%重ね）で指定し、主軸に使う。折り返しは列 / 段を替える移動量
（`fullscreen_n_scroll_wrap_step_percent`、未設定なら同じ値）を使う。100%は表示領域1つ分で、
端に近いときは残りの分だけ動く。主軸がはみ出さない場合も列 / 段を替える量で進む。最後の端では何もしない。
環境設定または全画面の「…」→「ページ内の読み順」で同じ全体設定を選び、本別には保存しない。
読み順の小パネルはホイール・シークバー・クリックによるページ送りでは保ち、キーでは既存パネルと
同じく閉じてからそのキーの操作を続ける。設定欄が所有するキーは設定欄へ渡す。
「ページ切替後の表示位置」を「読み始め」にすると先頭から読め、中央なら中央の位置から続ける。
新 Action は上下キー・ホイールの設定と独立する。指定順の次 / 前は既定 K / J で使え、
4 方向は任意キーを割り当てて使う。? ヘルプには現在の割り当てがある操作を表示する。

保存済み keymap に新 Action の override が無ければ既定 J / K を補い、同じ FsImage の既存割り当てとの
競合は従来の表示で知らせる。Press 同士は消費順、Press / KeyHold は両方が動く場合がある。
自動移行はせず、新 Action の割り当てを解除すればその既定キーを使わない。

スクロール後はパンと同じく単クリック送りを止め、ダブルクリックで表示を戻す。
元の自動位置または中央へ戻せば単クリック送りを再び使える。自動初期配置の基準は更新しない。
描画済み layout と今の表示単位・幾何・実効倍率を照合できない期間は消費のみとし、後へ持ち越さない。
倍率は raw の `fs_zoom` ではなく `fs_zoom_pan()` が描画へ渡す倍率（Noneなら1）で比較する。
スクロールで pan を書くときは `fs_zoom` も layout の実効倍率に揃え、near-fit の正規化による寸法変化を防ぐ。
見た目の倍率は変えない。同じ frame の Ctrl+ホイール・キー拡大後も実効倍率が異なればスクロールは行わず、次の新しい描画済み
layout から動かす。スクロールのために旧矩形を倍率投影せず、既存の手動パン・ズームの制約は変えない。
入力所有・幾何照合・クリック予測の詳細は [設計](fullscreen-in-page-scroll-plan.md) §2 を参照。

「スクロール＋ページ送り」（§1.824）は K / J と同じ順でページ内を進み、端へ着いた操作では止まる。
`FsPageScrollOrTurnNext/Prev` は消費結果から得た Press / Repeat を区別し、端からの新しい Press だけで
既存の `spread_page_nav(±1)` を発行する。長押しは端で止まり、押し直すと送る。画面に収まるページは1押しで送る。
ホイールは縦成分を下=次・上=前として使い、通常のホイール量で主軸を進む。主軸端での折り返しと
ページ送りは `|delta.y| > 0.5` の segment だけ。同じ frame でこの操作が pan を動かした後は送らない。
次へ送った先は読み始め、前へ送った先は読み終わりの角へ、はみ出す軸だけ配置する。
全体の初期位置設定は変更しない。照合できない間は送らず、現在単位の `LoadFailed` が確定した場合だけ端として扱う。
この例外が置き換えるのは描画済み単位の印だけで、面・items 世代・紙めくり演出中でないこと・
ページ送り待ちでないことは共通条件として維持する。演出中や送り待ちは失敗確定後も消費のみ。
送りと着地は `FsPageNavRequest` にまとめ、保留・再開もその要求に対応付ける。
本の構成確認・サイドカーに加え、コレクション直下の非同期送りも保持者が着地を持つ。
コレクションの蓄積は既存の一致条件に `page_landing` の一致を加え、同じ着地の歩数だけを足す。
異なる着地は既存の新しい意図として扱い、置き換え・破棄は保持者の既存規則に従う。
紙めくり演出中はこの操作が送りを作らないため、その継続には着地を追加しない。リング等の候補は増やさない。

「ページ内のスクロールを滑らかに動かす」（§1.823、既定OFF）は、上記のページ内移動全入口に適用する。
論理位置と端の判断は瞬時に更新し、見た目だけ0.2秒で補間する。タッチパッド、ドラッグ、ズーム、
ページ入場時の配置、連結読みは瞬時のまま。移動量・ホイール分類・着地・補間の正本は
[拡張設計 §2〜5](fullscreen-scroll-page-turn-plan.md) を参照。

## 手動の前後移動ループ（§1.400）

`fullscreen_manual_nav_wrap`（既定OFF）がONなら、既存の手動前後移動Actionは現在の閲覧順・
表示対象の端で折り返す。新しいKeyAction・既定キー・トグル操作は追加しない。
`FsNextImage` / `FsPrevImage` / 縦方向版 / `FsPageNext` / `FsPagePrev` と、動画・音声の
`VideoNextFile` / `VideoPrevFile`、同じ入口を通るホイール・クリック・HUD・マウス割り当て・
ゲームパッドに適用する。連結読みでは項目をまたぐ静止画単位の明示移動だけが対象。
単ページ / 分割の `FsSpreadShift*` と `ImageSpreadShift*` は既存のsource単位Delta移動として折り返す。
見開きでの同操作は組み合わせ調整なので対象外。

`FsJumpFirst` / `FsJumpLast`、`FsFixedJump*`、スタックジャンプ、シーク、Ctrl+↑↓ /
Ctrl+PageUp/PageDown、連結方向のスクロール、自動送りは変更しない。再割り当てしたキーでも
Actionの意味に従う。対象が1表示単位で動けなければ境界案内を保ち、折り返した場合は案内を出さない。
Remoteの固定操作は対象外。設定と着地規則は [手動前後移動ループ設計](manual-nav-wrap-plan.md) を参照。

## 保存済み位置の全件クリア（§1.394）

`ClearVideoMediaMemory` / `ClearBookResumePositions` は独立した Global / Press 操作で、
どちらも既定キーなし。操作カスタマイズの「全体共通」に表示する。確認ダイアログは付けない。
一覧、画像フルスクリーン、egui 動画・音声、native 動画の既存 `ToggleAlwaysOnTop` と同じ
Global の keymap helper を使う。文字入力・IME・モーダル・編集モードの入力所有を優先し、
native 転送対象にも登録する。detached の述語・viewport 配送は変更しない。

動画側は `Settings::clear_video_media_memory` に対象を集約し、環境設定の編集値とコマンドの
live 値を同じ関数で消す。対象は再生位置、視聴済み記録、音声トラック選択だけ。
コマンドは件数（各記録別）または空を発火面へ通知し、その場では同期保存しない。
記録時と同じく終了時等の既存保存機会に永続化する。環境設定は従来どおり OK で反映、
キャンセルでは破棄する。古い draft の OK も最新 live を merge し、消した記録を復活させない。

App 共通の `media_memory_clear_generation` をキー消去と環境設定 OK の消去で進める。
空の消去も世代境界とし、draft のボタン・変更比較・キャンセルでは進めない。
`MediaResumeUpdate` は採取時の世代を保持し、通常適用と teardown 適用の双方で照合する。
旧世代から再生位置・視聴済み・音声選択や resume thumbnail の要求を復活させない。
対象外の閲覧履歴 progress 更新は世代によらず従来どおり行う。

| 採取元 | 世代と適用時点 |
| --- | --- |
| `poll_video` 定期採取 | native キー処理より前の世代を保持し、処理後の適用で検査 |
| `save_all_video_resume_positions`（表示中・終了時の保存） | プレイヤー採取時の現在世代、同じ UI 呼出し内で適用 |
| `viewer_context_media_teardown_plan`（別窓の破棄・終了時保存） | App の現在世代を採取関数へ渡し、保持した plan の適用時にも検査 |
| `apply_remote_media_resume_update` | session 検証後の受信処理で現在世代を付け、直ちに適用 |
| 音声トラック確定 | poll の tick 直後、明示選択の Unchanged、Remote の選択記憶はいずれも採取した UI 呼出し内で即適用。旧更新を保持しない |

音楽ビューの早期受付も既存 `music_normalize_modal_active` を使い、その内側の
`normalize_scan_is_modal_for_current_player` を native と共有する。音楽のしおりモーダルも
受付を止める。文字入力・IME は各入力所有者に任せ、native に root の文字入力状態を混ぜない。

本側は既存 `clear_book_resume_async` の writer FIFO、追加後続変更の受付、`Delta::Clear`、
`last_book_resume` の解除、失敗時のメーター再読込を共有する。完了の件数・空・失敗は
環境設定の結果欄、コマンドは発火コンテキストと面を完了票に保持し、既存
`with_viewer_context` 内から発火元の既存トーストへ通知する。root poll時のmainや兄弟の
native overlayへ送らない。発火コンテキスト退役後の通知はログに残して破棄する。
egui の完了通知は既存の App 共通トーストを使い、同じ面の別窓へ切り替えた場合は
表示中の窓に出す。egui の窓を追跡する状態は追加しない。
先行 clear の完了票が未処理なら、キーと環境設定ボタンのどちらも「クリア中です」と通知して
再要求を拒否する。先行の件数・通知先・変更受付状態を保ち、待ち行列は作らない。
閲覧履歴・しおり・構成・見開き調整・タグ・評価・編集・最近のフォルダ・A/B の場所は消さない。
消去後も通常の閲覧・再生による新規記録を続ける。

設計の簡素化: 新しい保存 worker・待機状態・モーダルは追加せず既存の所有境界を再利用する。
動画は live の変更だけ、本は既存 FIFO の clear だけなので閲覧を追加で止める必要はない。
まれな失敗は割り切り（ログ + 通知 + 既存の本メーター再読込）。保存前の強制終了は
通常の再生位置記録と同じ扱いにする。

Remote は本体の同じ live media 記録と BookResumeWriter を読み書きする。
本の再開読取は writer の受付済み操作後を読む。操作権によるローカル入力の既存遮断と
旧 session の write 拒否を維持し、Remote 専用クリア・IPC・キャッシュ無効化は追加しない。

## 一覧の項目の名前で検索（§1.690）

| Action | Context | Trigger | 既定 |
| --- | --- | --- | --- |
| `GridSearchNameEverything` | Grid | Press | なし |
| `GridSearchNameMetadata` | Grid | Press | なし |
| `GridSearchNameLocal` | Grid | Press | なし |

操作カスタマイズで割り当てると、一覧のカーソル位置の1項目の名前を、それぞれ
Everything・アイテム検索・現在地の絞り込みの既存欄へ入れる。欄を開いて下書きを置き換え、
フォーカスを移して全選択する。入れただけでは検索せず、確定は既存の Enter、取消は既存の Esc。
各検索の OR・検索対象・絞り込みは保持する。名前は実体から作り、引用などの加工をしない。
ファイルは最後の拡張子を除き、フォルダ・ZipDir は名前をそのまま使う。

メイン窓の一覧だけで受け付け、ブックマーク一覧・閲覧履歴・チェックあり・背景・
フルスクリーン・別ウィンドウと、PdfPage・Stack・コレクションの欠落行は対象外。
既存の入力所有・IME・detached 前面・フォルダペイン判定を通した後に処理する。
渡し先はその検索の通常ショートカットと開始可否の判定を共有する。
Metadata / Local は Metadata / Everything の検索セッション中（入力中・結果表示中・PhysicalChild を含む）には
受け付けない。Metadata は「検索を閉じてから使えます」と通知し、未開設時だけ下書きを先に名前で
置き換えて既存の待機状態で開く。右クリックの「名前で検索」と同じ実行口を通す。
詳細は [名前で検索の設計 M1〜M6](search-from-item-plan.md#m1-範囲-利用者決定-2026-11-11)。

## 名前の一部を使う（§1.1000）

| Action / ini 名 | Context | Trigger | 既定 |
| --- | --- | --- | --- |
| `GridUseNamePart` | Grid | Press | なし |

表示名は「名前の一部を使う」。操作カスタマイズで割り当てると、一覧のカーソル位置の1項目を対象に、
右クリックの「名前の一部を使う…」と同じダイアログを開く。入口の判定と名前の規則は上の「名前で検索」と共有する。
ブックマーク一覧・閲覧履歴・チェックあり・背景・フルスクリーン・F12 別窓・PdfPage・Stack・欠落行は対象外。

ダイアログでは編集できない名前全体を初めに選び、任意の範囲や語のボタンから文字を選べる。
検索3種は既存欄への入力だけで、検索欄の Enter まで実行しない。コピーと「タグに使う」もボタンで選ぶ。
後者は右クリックした項目（キーならカーソル位置）を対象に既存のタグダイアログを開き、作成・付与は利用者が確定する。
開いている間は背後の一覧キーを受け付けない。Esc は変更せず閉じ、Enter は既定の操作を実行しない。
この Esc と Enter、および読み取り専用欄の文字選択・コピーはダイアログ内の局所入力なので keymap 対象外。
詳細は [名前の一部の設計](name-part-1000-plan.md) §3。

## コピー操作の割り当て（§1.477）

**状態: 実装済み・実機未確認 (2026-10-29)。** 一覧と画像フルスクリーンに、次の5操作を別々に持つ。
すべて `Press`。`GridCopyFiles` の既定 `Ctrl+C` と既存の保存IDを維持し、追加の既定割り当ては設けない。

| 操作 | Grid | FsImage | RingActionId（両文脈共通） |
| --- | --- | --- | --- |
| 実ファイル / 実フォルダのコピー | `GridCopyFiles` | `FsCopyFiles` | `CopyFiles` |
| パスをコピー | `GridCopyPath` | `FsCopyPath` | `ImageCopyPath` |
| ファイル名をコピー | `GridCopyFileName` | `FsCopyFileName` | `ImageCopyFileName` |
| 画像をクリップボードにコピー | `GridCopyImage` | `FsCopyImage` | `ImageCopyToClipboard` |
| 編集を反映した画像をコピー | `GridCopyEditedImage` | `FsCopyEditedImage` | `CopyEditedImage` |

リング / マウスジェスチャ / 戻る・進む・ホイールクリック / ゲームパッド X リングも同じ5操作を候補に出す。
旧 `image_copy_to_clipboard` / `image_copy_path` / `image_copy_file_name` は保存文字列と意味を維持する。
新IDは `copy_files` / `copy_edited_image`。動画・音声フルスクリーンには追加しない。

キーとリングは `execute_copy_key_action` から `context_menu_target` で対象を捕捉し、
`copy_subject` と共通modelの `item_copy_command` で適格性を解決して
`dispatch_native_grid_context_command` へ通す。メニューと対象解決・実行経路を共有する。
通常の一覧は選択中の1項目が対象。チェックがある場合、ファイルコピーは実パス集合、パスコピーはチェック済み
実項目のパスを改行で連結し、残る3操作は実行しない。仮想項目を含むチェック集合は既存の通知で拒否する。
画像フルスクリーンは `fullscreen_idx` が対象でチェック集合を使わない。
PDFのファイル名操作は既存のページ名コピー、Stackのパス操作は代表画像のパスコピーへ解決する。
既存の `GridCopyFiles` は仮想項目を拒否して通知し、それ以外の操作は対象のメニューに存在しなければ何もしない。

ブックマーク一覧は、専用メニューと同じく選択行の `source_path()`（本のフォルダ / ZIP / PDF本体）を
1件だけコピーし、チェック集合は無視する。ファイル名・元画像・編集反映画像の新規操作は何もしない。
ドライブ一覧の項目は右クリックメニューがないため新規4操作を実行しない。
両一覧とも既存の `GridCopyFiles`（Ctrl+C）の対象・動作は変更しない。
これは2026-10-29の利用者判断により、ブックマーク専用メニューの「パスをコピー」を共通dispatchへ通す設計で実装する。
`NativeGridContextMenuTarget.copy_subject` は `Item` / `BookmarkSource(PathBuf)` / `Unavailable` のいずれかを
target作成時に捕捉する。dispatchは保存したsourceをチェック集合より先に使い、後から現在の一覧を再判定しない。
特別扱いはGridの項目targetだけに適用し、フォルダ背景のメニューは変更しない。

一覧種別の監査結果（実装経路の照合。実機確認の結果ではない）:

| 一覧 | コピー対象の分類 |
| --- | --- |
| 通常フォルダ / 本扱いの画像フォルダ / ZIP・PDF・変換書庫内 / Stack・フラット | 通常の項目種別・チェック集合の規則を共有 |
| 全体・お気に入り・タグ検索 / レーティング / 固定一覧 / サブフォルダ展開 / スマートフォルダ | 通常の項目種別・チェック集合の規則を共有 |
| コレクションroot・実体あり・実体なし / 閲覧履歴 | 通常の項目種別・チェック集合の規則を共有し、各項目の既存の適格性を維持 |
| ブックマーク | 専用メニューのsource1件を捕捉。パス以外の新規3操作は対象外 |
| ドライブ一覧 | 項目メニューなし。新規4操作は対象外 |

類似画像の候補パネルのパスコピーは `App.items` / `selected` の項目操作ではないため、このGrid操作の範囲外。

元画像コピーは画像 / ZIP内画像が対象で、見開きでも基点の1枚だけに向きと回転を反映する。
編集反映コピーは画像 / ZIP内画像 / PDFページが対象。見開きは従来のCtrl+Eと同じく左右を結合し、
「書き出しの焼き込み」→「クリップボードへコピー」の段までを原寸で反映する。
編集中・補正パネル表示中・分析中などの既存の拒否条件は共通実行経路で維持する。

操作カスタマイズのキー列は、実フォントで測った最長chordの幅を確保し、1 chordを1行で表示する。
親からのwrap継承とキー列の実測不足による途中改行を解消する。親の縦スクロールを維持し、
横スクロールは追加しない。極端な狭幅では既存と同じく横方向をclipする。

### EXIF をテキストでコピー（§1.889）

`FsCopyExif` は `FsImage` / `Press`、既定キーなし。情報パネルの EXIF 見出しの
「Copy」と同じ整形・コピー・Viewer 面の通知を使う。対象は情報タブと共有する
`metadata_info_target_idx` が返す1ページで、見開きでは選んだ側、未選択なら読む順の先頭。
パネルを閉じても同じ組の選択は保ち、一覧のカーソル・チェック集合は使わない。
非表示タグは最新設定で除き、折りたたんだ節もコピーする。
未読込なら既存の非同期読込を要求して再実行を案内し、完了後の自動コピーは予約しない。
EXIF なし・全部非表示なら通知だけでクリップボードを変更しない。

既存コピー操作と同じ fullscreen 入力位置・gate で `consume_action_press` を使う。
TextEdit / IME / modal / ページ一覧などの入力所有を優先し、動画・音楽ビュー・
右クリックメニュー表示中は消費しない。受理した押下は初回・repeat ともその pass の
`Event::Copy` / `Event::Cut` を除き、ラベル選択のコピーによる上書きを防ぐ。
整形・コピー・通知・読み込み要求は初回だけ。TextEdit 中は通常のコピーを保つ。
一覧・リング・ジェスチャ・ゲームパッド・右クリックメニューには追加しない。
詳細と検証待ちは [EXIF コピー設計](exif-copy-plan.md) を参照。

## その他の個別操作

`VideoRotateCw` / `VideoRotateCcw` (§1.1039) は `FsVideo` / `Press`、既定キーは
それぞれ <kbd>R</kbd> / <kbd>Shift</kbd>+<kbd>R</kbd>。動画の再生画面を右 / 左に90度回転し、
ファイルごとに向きを覚える。native キー転送とヘルプ、全画面の右クリックメニューのキー表記は
実効割り当てに追従する。右クリックの表示・順序は既存の `RotateLeft` / `RotateRight` IDを共用する。
画像用 `FsRotateCw` / `FsRotateCcw` は `FsImage` 専用で、動画の入力を消費しない。
両文脈は同時に有効にならないため、Rの共用は競合しない。動画のLは従来どおりループ切替に使う。
回転時は通常動画の拡大表示をリセットする。シークバーのプレビュー・タイルサムネイルには反映しない。
native / egui とも新しい押下ごとに一度だけ回転し、キー保持中のリピートでは回転・保存しない。

`FsDisplayMirrorToggle` (§1.1039) は `FsCommon` / `Press`、既定キーなしの操作。
ini 名も `FsDisplayMirrorToggle`、説明は「画像・動画を左右反転して表示する」。
静止画・動画の閲覧と F12 の別ウィンドウで、保存しない全体の表示状態を切り替える。
操作カスタマイズから割り当てられ、native 動画のキー転送・ヘルプも実効割り当てに追従する。
IME・文字入力・モーダルの既存の抑止を守り、ページ一覧 (L2) では受け付けない。
静止画・動画の「…」と全画面の右クリックメニューでも同じ操作を実行できる。
メニューのチェックは要求した反転状態を示し、編集ツール・360 度・比較・魚眼・板の傾け・
3D 写真で一時的に反転しない間も ON のままとする。

静止画・動画の「その他の機能」の「別ウィンドウ表示」行は、`ToggleDetachedViewerMode` の
先頭 chord を表示し、F12 と同じ toggle を呼ぶ。割り当てが無ければ括弧を表示しない。
新しい `KeyAction` や既定キーは追加しない。別ウィンドウ内にも同じ行を表示し、
毎回新しい窓で開く独立静止画窓では、既存の F12 と同じ理由で行を無効にする。

外部から開いた窓 (`BrowserView`、ブラウザ連携 §1.818 と `--view` §1.463) を切り替える場合も同じ行を無効にする。
キー・メイン側・ゲームパッド等は共通の `toggle_detached_viewer_mode` で、切替対象の
window lease の用途から拒否し、設定は反転しない。警告には実効キーを表示する
(未割り当てなら操作名)。既定の警告は「外部から開いた窓では F12 は使えません」。
未割り当てでは「外部から開いた窓では別ウィンドウ表示の切り替えは使えません」とする。
別の Normal 窓を対象とする操作や F11 は制限しない。外部から開く窓は枠付きで開始する。
歴史的な段階3では型と拒否経路のみを追加し、BrowserView の生成は段階4で導入した。

`--view`・ブラウザ連携の窓では、Esc・×・閉じるキー・リングの「閉じる」等、閲覧だけを閉じる操作は
メインへ Focus を送らず、採用時のトレイ・最小化等へ戻す（§1.463）。一方 `FsBackToList`（既定 BS）等の
「一覧へ戻る」や、閲覧を閉じて別の場所を開く操作は戻さない。固定 Esc の編集終了・文字入力・IME・
モーダルの優先順は変えない。新しい KeyAction や既定キーは追加しない。

`FsPageTurnAnimationToggle` は `FsImage` / `Press`、既定キーなしの操作。
静止画フルスクリーンのページめくり演出のON/OFFを切り替えるKeyActionで、
操作カスタマイズでキーを割り当てられる。HUD行には割り当てた先頭chordを表示する。
通常窓/F12から環境設定と同じ全体設定 `page_turn_animation_enabled` を変更する。
ONに戻すと保存済みの動き（めくる／スライド）を使い、キーで種類は変えない。
HUDの行はOFF／めくる／スライドのサブメニューを開き、現在の値と先頭chordを表示する。
種類は頻度の低い好みの設定で、HUDと環境設定で選べるため、新しいKeyActionは追加しない。
メニューの並びは固定で、toolbar/HUDの表示項目カスタマイズ対象ではない。
動画・音楽には適用せず、新しい既定キーやリング操作は追加しない。

音楽ビュー上部の「…」→「音名の色」はマウス・タッチの固定入力で、keymap対象外。
低頻度の見た目の好み設定なので専用キーを追加しない。開いたメニューは次のキー押下で閉じ、
そのキー本来の操作を続ける。パネル内のホイール・Ctrl+ホイール・タッチ、および外側クリックで
閉じる入力は背面のタイムラインへ渡さず、閉じたフレームもその入力の所有を保つ。
パネル表示中に開始したドラッグやタッチは、キーで閉じた後もボタンの解放／接点の終了まで
パネル側が所有する。キー本来の操作は続け、新しく開始した操作は通常どおり受け付ける。

### 設定メニューの独立した連携窓

| MenuCommandId | 設定メニューの項目 | キー割り当て |
|---|---|---|
| `SettingsRemoteConnection` | リモート接続… | なし (メニュー専用) |
| `SettingsAgentIntegration` | AI 連携… | なし (メニュー専用) |

既定順は「リモート接続…」「AI 連携…」。両方ともメニューの表示/非表示と並べ替えの対象で、
独立した非modal窓を開く。AI連携の許可・縮小画像・撮影位置・AI説明文は変更時に確定し、環境設定のOK/キャンセルから独立する。
`KeyAction` は追加しないため、キーの参照ファイル `keymap.ini.default` には項目を足さない。

### 一覧の AI 説明文作成（メニュー専用）

一覧の右クリック「AI 説明文を作る」は `MenuCommand::CreateAiCaptions` から受け付ける。
メニューバー「ツール」にも同じ操作を置き、対象・受付判定・無効理由と実行入口を共用する。
`ContextMenuItemId::CreateAiCaptions` として表示・非表示と順序を設定できる。
一覧の既存の選択規則を使い、何も選んでいないとき・空白の右クリックでは現在のフォルダ直下を対象にする。
「ツール → AI 説明文の作成状況」はジョブがあるときだけ開け、無いときは理由付き無効表示。
進捗窓の×と固定Escは表示だけを閉じ、処理は続く。Escは非モーダル窓の入力としてIME・文字入力・
他のモーダル／popup・viewportと最前面の入力所有を優先する。
フルスクリーンの右クリックには表示しない。メニュー専用なので `KeyAction`・既定キー・`keymap.ini.default` の項目は追加しない。

### 通常メニューのツール統合（§1.715）

旧トップID `Convert` / `Video` は `Tools` へ統合する。新しいAI項目も `action: None` のメニュー専用。
既定順はタグ／ツール／設定。旧メニューの並び・非表示は捨て、Toolsを保存順のSettings直前（無ければ末尾）へ
全項目表示で挿入する。他メニューの設定と既存キー割当は維持し、keymap.iniはメニュー設定を持たない。
設定DBのJSON値・旧settings.json・操作設定共有JSONはMenuLayoutSettingsの共通読み込み境界で一度だけ整理し、
新しい形式で利用者が編集したToolsの順序・非表示は以後保持する。

## 音楽ビデオエディタの固定入力（P4f）

正本は [music-video-export-plan.md](music-video-export-plan.md) D10「設定・入力」。
2026-10-09 の利用者判断で、常用ツールではないエディタのキーのカスタマイズは当面実装しない。
エディタは別 exe で、本体の `Settings.keymap` を共有せず、次のショートカットは
`KeyAction` 外の固定入力とする。本体のキー割り当てを変更してもエディタには反映しない。

| キー | エディタでの操作 |
| --- | --- |
| `Ctrl+Z` | プロジェクト編集を元に戻す |
| `Ctrl+Y` | プロジェクト編集をやり直す |
| `Ctrl+Shift+Z` | プロジェクト編集をやり直す |

実装は `crates/musicvideo-ui/src/lib.rs` の `history_action_for_event` /
`apply_history_shortcut`。修飾キーは完全一致、押下の初回だけで、文字入力・IME・入力復帰が
キーを所有しているときはプロジェクト履歴へ渡さず入力欄へ任せる。
確認画面・MP4 書き出しなどで入力が無効なときも発火しない
（`EditorState::begin_frame_with_input_enabled`、エディタ `app.rs::process_editor_frame`）。
保存・開く・再生・レイヤー削除への専用キーは実装されておらず、画面のボタンを使う。
OS/テキスト欄のコピー・貼り付けや IME 確定等は上のアプリ操作一覧に含めない。

本体の右クリック「音楽ビデオを作成」（`MenuCommand::CreateMusicVideo`）は、
音声ファイル／音楽ビューに対するポインター操作の入口として追加したためキー割り当てを持たない。
既存の右クリックメニューは keymap 対象外という方針に従い、新しい `KeyAction` は追加しない。
`src/context_menu_model.rs::build_context_menu` と `src/ui_dialogs/context_menu.rs` の
`MenuCommand::CreateMusicVideo` 分岐が、音声対象から `start_musicvideo_editor` へ渡す。
利用者向けの一覧は [音楽ビデオの作成](../htdocs/mimageviewer/manual/music-video.html#shortcuts)。

## 構成のある本の表示キー（§1.242 B2）

`FsViewSpread` / `FsViewLandscapeSplit`は閲覧方法だけを切り替える。既定キーなしでカスタム割当の対象。
`FsSpreadSingle`も構成本ではmode-only。2026-10-14利用者決定Q31により、既存の見開きActionも
構成の方向・表紙と完全一致する場合はmode-onlyとして受け付ける。既定は
`FsSpreadLtr` = 2（左→右・表紙なし）、`FsSpreadLtrCover` = 3（左→右・表紙あり）、
`FsSpreadRtl` = 4（右→左・表紙なし）、`FsSpreadRtlCover` = 5（右→左・表紙あり）。NumPadも同じ。
Action名と既定割当は変更せず、再割当したキーにも同じ判定を適用する。
不一致は構成を変更せず、現在のkeymapで一致Actionに割り当てたキーとPCの構成編集を案内する。
一致Actionが未割当なら`FsViewSpread`の割当、それも未割当ならHUDの「見開き」を案内する。方向付き横長分割Action（既定8/9）、
読む方向切替、見開きずらしは引き続き共通受付で拒否する。Single/Splitの通常ページ送りfallbackは維持する。
本別mode欄だけを保存し、構成/方向/表紙/休眠shiftを書き換えない。構成なしの既存割当は維持する。
HUDの「見開き」は構成の方向と表紙に一致するActionの割当・選択状態を表示する。
「横長分割」のshortcutは`FsViewLandscapeSplit`のカスタム割当だけを表示し、旧8/9を案内しない。
hoverも有効なActionだけを案内する。固定Pad Selectは構成本では単ページと構成に一致する見開きを循環し、
pickerも同じ共通受付を使う。通常本の五種類の循環と抽出一覧の単ページ/見開き循環は維持する。
Remoteの既存`SetSpread`も最新構成の方向・表紙と一致する見開き要求だけをmode-onlyへ通す。
不一致はWebの固定キー2/3/4/5のうち一致するキーとPCの構成編集を案内する。
WebはPCのkeymapを参照せず、IPC形状・既定キーは変更しない。
`FsTogglePageAfterCoverAlone` / `FsToggleLastPageAlone`は通常本と同じ自動規則の本別値を変更できる。
端配置・末尾表紙も既存HUD/preferenceで変更し、構成record/revisionへ保存しない。

## 抽出一覧の表示キー（§1.242 G1）

検索・評価・スマートフォルダ・コレクション・★固定・サブ展開の結果を直接見るときは、
新規openで単ページに戻る。既存`FsSpreadLtr/Rtl`とcover付きは一時見開き、
`FsSpreadSplitLtr/Rtl`は一時横長分割として受け、読む方向は全体既定からのsession snapshotを使う。
`FsReadingDirectionToggle`と見開きずらしは無効。Single/Split時のずらしキーは従来のページ送りfallbackを保つ。
キー/リング/パッドは既存KeyActionと共通表示setterを通し、結果の表示設定を記憶しない。
新Action・既定割当は追加しない。通常の本・通常一覧の既存キーは変更しない。

`GridOrganizeFiles` はサムネイル一覧のカーソル項目／チェック済み項目の「ファイル整理先」を開く。
既定キーはなし。操作カスタマイズからキー、リング（マウス／パッド）、マウスジェスチャ、
戻る／進む／ホイールクリックへ割り当てられ、右クリックの同じ入口と対象解決を共有する。
`RingActionId::GridOrganizeFiles` は一覧（サムネイル／詳細）だけで有効。整理先選択画面を開くまでで、
直接の移動・コピーはしない。新しい既定割り当ては追加せず、既存の割り当ても保持する。
整理先画面内の矢印、Enter（明示選択済み操作のみ）、Escape はダイアログ専用で、IME 変換中は操作しない。

`RingActionId::ImageFitModeCycle` は `FsFitModeCycle` に対応し、画像フルスクリーンの
リング（マウス／パッド）、ジェスチャ、戻る／進む／ホイールクリックへ割り当てられる。
ページ全体 → 横幅フィット → 縦幅フィット → 100%原寸 → 指定サイズ → ページ全体の循環をキーと共有し、
単ページ／見開き／縦・横連結で使える。動画／音声、一覧、編集モード中は実行しない。
新しい既定割り当てはなし。既存の `0` / `Numpad0` と保存済み設定は変更しない。

2026-10-08 利用者決定 (§1.343): 環境設定のズーム/フィット付近にある
「フィット循環に含めるモード」で、上記の順序から循環対象を選ぶ。既定は全モード有効、
最低1つは有効。現在の方式が対象外なら通常順の最初の有効モードへ、1つだけならその方式へ
設定／維持する。キーとリング／ジェスチャ／マウス3ボタン／パッドリングは
`cycle_fullscreen_fit_mode` → `FullscreenFitMode::next_for_flow` の一つの循環処理を共有する。
ツールバーのフィットボタンは循環ボタンではなく直接選択メニューで、全モードを表示し続ける。
各モードを直接選ぶ新しい割り当て操作は追加しない。

保存は `fullscreen_fit_cycle_excluded: Vec<String>`（除外するstable ID、serde既定は空）。
新モードは、対象集合を変更済みの利用者にも、IDが明示的に除外されていなければ有効になる。
未知IDは保持し、現在の候補には影響させない。読込時に全候補が除外されていたら、通常順の
先頭（現在はページ全体）を有効に戻す。環境設定の転送に含め、全候補除外の転送値は拒否する。
包含一覧や「利用者が変更した」フラグを併設せず、既存の環境設定draftと循環ownerを再利用する。
§1.342 の「指定サイズ」は `SpecifiedScale` のstable IDで通常順のOriginalの次へ追加した。
既存4方式だけを除外した設定では指定サイズが有効に残る。`FutureScale`など未知IDを改名しない。
幅・高さが両方未指定でも選択方式は指定サイズのままで、循環候補から自動的に外さない。
追加のキーActionや既定割り当ては設けず、指定値の編集は環境設定または既存fitメニューで行う。

初回設定の Enter はダイアログ専用の固定操作で keymap 対象外。選択肢/リンクにフォーカスが
ないときは現在の設定で「開始」を確定する。フォーカス中はその widget の操作を優先し、
IME 変換中はダイアログを確定しない。Esc では初回設定を省略しない。

mimageviewer のフルスクリーン操作におけるキー / マウス アサインの整理。
画像 (静止画 / アニメーション GIF / PDF / ZIP 内画像) と動画でアサインが
異なる項目を一覧化し、整合性 / 不整合を明らかにする。

フルスクリーン境界ヒント、Ctrl+S/F/G 検索スコープ、動画タイルモードまで含めた
横断仕様と現状差分は [fullscreen-navigation-consistency.md](fullscreen-navigation-consistency.md)
を参照すること。

一部のキーボード操作は設定メニュー「操作カスタマイズ…」で上書きできる。設定の正本は
`Settings.keymap` (`settings.db`) で、旧 `%APPDATA%\mimageviewer\keymap.ini`
が残っている場合は初回起動時に 1 回だけ取り込んで
`keymap.ini.imported*.bak` へ退避する。Action 名・書式・固定扱いの入力は
[keymap.ini.default](keymap.ini.default) と、コマンド設定画面の表示を正とする。マウス、ゲームパッド、
OS/egui のclipboardイベント自体、D&D、IME 確定、右クリック操作そのものは keymap 対象外。
コピーの離散コマンドは[コピー操作の割り当て](#コピー操作の割り当て1477)として別に提供する。

`ToggleAlwaysOnTop` は Global / Press の操作で、既定キーはない。操作カスタマイズでキーを割り当てると、main・egui フルスクリーン・native 動画の発火面から同じ設定を切り替える。設定メニュー先頭のチェック項目からも操作でき、ON/OFF の通知は発火した面だけに表示する。

`UndoLastAction` は Global / Press、既定 `Ctrl+Z`。グリッド・画像ビューアでは、本への追加直後の
一回取消を先に扱い、有効な追加がなければ従来の評価・タグ・補正Undoへ進む。取消は今回作った
コピーだけをごみ箱へ移し、元ファイル・既存ページ・本フォルダを残す。追加のRedoはない。
後続の編集・ファイル操作・場所切替で失効する。選択・チェック・スクロールだけでは失効しない。
処理中または本の変更検出で取消を拒否した入力では、古いメタデータUndoを続けて実行しない。
消しゴム・隠蔽・テキスト等の編集専用Undoと、TextEdit / IME / ダイアログの入力所有を優先する。
メタデータRedoの `Ctrl+Y` / `Ctrl+Shift+Z` は固定入力のまま維持する。

編集の Undo / Redo は、ボタン・スライダー・チェックボックス・ラジオ・トグルなど通常の
非テキスト `FocusedUi` にも通す（§1.681）。パネル操作の focus だけで画像編集の履歴を
取り消せなくなるのを避けるためで、補正パネルに限らず main 一覧のメタUndoも同じ規則とする。
`EditHistoryKeyPermit` は、所有者によらず `Context::text_edit_focused()` が真なら発行しない。
TextEdit は常に自分の Undo を所有し、ROOT の modeless VST3 パネルが owner を `Modal` にしても
注釈本文・数値直接入力の履歴を画像編集が奪わない。この共通保護が旧テキスト注釈 handler の独自ガードを引き継ぐ。
それ以外は旧 keymap の許可範囲を狭めず、次の和集合として発行する。

| owner | 履歴キーの permit |
|---|---|
| `ApplicationShortcut` / `Modal` / `Unclaimed` / `TextInput::PendingFocus` | TextEdit 非フォーカスなら旧来どおり発行。popup の有無によらない |
| `TextInput::Focused` / `FocusRecovery` / `ImeComposing` | 旧来どおり発行しない |
| `FocusedUi` | 非テキストかつ、その viewport に egui popup が開いていないときだけ追加で発行 |
| `MainPopup`（§1.999） | TextInput が所有しない ROOT/Main のパンくずメニューだけを対象とし、発行しない。既存 popup と上記の旧 owner の規則は維持 |

実際の modal、入力配送先、離散入力の証明は従来どおり各呼び出し元の外側 gate が扱う。
ROOT で `Modal` と分類される非モーダル VST3 管理パネルは fullscreen の外側 gate では許可される。
キー配送後に focus を失った `Unclaimed` も、同 viewport の native edge があれば従来どおり処理する。
popup の存在だけを理由に、旧来通っていた `ApplicationShortcut` 等の履歴キーを止めない。
この permit は編集履歴の consume だけに使い、他の keymap 操作の
`FocusedUi` 抑止や固定 Esc / 矢印の raw-key permit は変えない。
`UndoLastAction` と編集モード専用 Undo / Redo は再割り当て・`none` を尊重する。
補正の多角形の頂点戻しは固定 Ctrl+Z の完全一致を保ち、専用 `PolygonVertexUndo` と
同じ permit / keymap consume で native KeySlot と egui の同一押下を一緒に消費する。
helper の `TextInput` claim に載らない TextEdit は `Context::text_edit_focused()`
（現在の focus ID の `TextEditState` の有無）で識別し、どの owner でも permit を出さない。
有効な DragValue は keyboard focus を得ると直ちに内部 TextEdit に切り替わるため、
数値直接入力もこの条件で保護される。state は永続化されるため、同じ ID に残る state でも
保守的に拒否する。owner 自体を `TextInput` に変更せず、他の shortcut の判定には波及させない。

`FocusedUi` の例外判定は `Popup::is_any_open`（描画前も有効な Memory）と
`any_popup_open`（今 pass）の両方を使い、ComboBox・egui メニュー・コンテキストメニューを除外する。
自前描画メニューは Ctrl+Z / Ctrl+Y を使わず、通常状態では従来から Undo を通すため除外しない。
FocusedUi だけを止める利益がなく、viewport 所属・native claim・音楽 HUD の ID へ配管を広げないためである。

ゲームパッド全体は `Settings::gamepad_enabled` で無効にできる (操作カスタマイズ →
設定 → ゲームパッド)。これは割り当ての変更ではなく**デバイスを読むかどうか**の設定で、
無効の間は `GamepadRuntime` が読み取りスレッドごと止まる。読み捨てるだけにすると、
スティックのずれで `request_repaint` が飛び続けて UI が起きたままになる。
マウスジェスチャ / リングフリックは対象外。

マウスとゲームパッドも原則 keymap 対象外だが、例外として、マウス右ドラッグの
フリック、マウス戻る / 進む / ホイールクリック、ゲームパッド <kbd>X</kbd> リングは
`Settings.ring_shortcuts` で厳選アクションだけを差し替えられる。
これは `KeyAction` / コマンド設定の完全カスタマイズではなく、マウス・ゲームパッド用の
固定入力レイヤーで扱う。
レーティングは専用の `[Rating]` グループ (`RatingItem1..5/Clear/StepUp/StepDown`、
`RatingContainer1..5/Clear/StepUp/StepDown`、`RatingBookPreferred1..5/Clear/StepUp/StepDown`) で、グリッド / 画像フルスクリーン / 動画フルスクリーンが
同じ割り当てを共有する。v2.2.0 からは物理キー寄りの `KeySlot` を正本にし、通常の数字キーとテンキー数字を別キーとして扱う。互換性のため、従来の数字キー既定操作は `1` と `Numpad1` のように両方を既定割り当てにする。
`StepUp/StepDown` は標準キーなし。未評価は操作時だけ ★3 を基準にし、上げると ★4、下げると ★2 を保存する。★5 から上げる / ★1 から下げる操作は書き込み・Undo を作らない。チェック済み項目は各自の現在値から一括で変化し、1 回の Undo で戻せる。コンテナ用は直接指定と同じく現在開いているフォルダ / ZIP / PDF 本体が対象。
「本を優先」の8操作はすべて標準キーなし。一覧ではアイテム用と同じく選択 / チェック項目を評価する。
画像閲覧・動画・音楽では、採用済み `ProjectionRecipe::Book` のときだけ開いている本全体を評価し、
通常一覧・抽出結果の閲覧では表示中のアイテムを評価する。本の★は親一覧の本のセルと同じ保存先を使う。
本の recipe と物理状態が一致しないときは書き込まず「この本は評価できません」と通知する。
既存アイテム用 / コンテナ用の対象規則と標準キーは変えない。詳細は [§1.417 の設計](book-preferred-rating-plan.md) を参照。
評価変更で表示条件から外れた場合、グリッド選択は現在の表示順、フルスクリーンは現在の読書順で次の残存対象、なければ前へ移る。読む順の「次」は RTL でも左右キーの向きで反転しない。ページがゼロなら現在の絞り込み済みページ一覧へ戻り、フィルタを解除しない。自動移動・一覧復帰で評価通知と評価 Undo を消さず、直後の `Ctrl+Z` は評価を戻して、同じ一覧・条件で対象となる元画像へ復帰する。通常の手動移動・close の履歴終了方針は維持する。
マウス / パッドのピッカーの★は保存済み live preview を維持し、その preview だけで離脱する既存行を終了まで残す。現在ページと各行の preview は維持するが、新しい検索 hit・件数・明示 sort は通常どおり更新する。終端で最終成功値の一件 Undo を記録し、次 / 前 / 現在一覧の移動を一度決める。新しい `KeyAction` は追加しない。所有・復帰不可・取消の詳細は [§1.371 の計画](rating-filter-fullscreen-plan.md) を参照。
本体 <kbd>Enter</kbd> と `NumpadEnter` も別スロットであり、押下操作、KeyHold、native 動画、
操作カスタマイズの「押して入力」の全経路で相互に発火しない。Windows では両者が
`VK_RETURN` を共有するため、Win32 `WM_KEYDOWN/WM_KEYUP` の extended bit を物理種別の
正本にする。egui 0.33 の `physical_key` は両者を同じ `egui::Key::Enter` へ畳むため、
この 2 スロットの照合には使わない。旧 `keymap.ini` と現行設定の表記は従来どおり
`Enter` / `NumpadEnter` で、migration や破壊的な表記変更は行わない。
frame-active な viewport (subclass 登録済み = Win32 キューを持つ) では、そのキューに該当 edge が
無いことが「押されていない」の答えになる。egui が畳んだイベントで代用しない。同じ物理押下の
egui イベントは main と fullscreen の両 viewport へ届く一方、Win32 edge は届いた側にしか無いため、
フォールバックすると edge の無い viewport が別スロットの押下を拾う (NumpadEnter でフルスクリーンが
閉じた)。対象は畳まれ先のスロット (`Enter` / `Num0`-`Num9`) に限る。
KeyHold が Win32 edge を消費したときは、同じ物理押下から egui が生成したイベントも同時に
claim する。2 つのキューは同じ押下を表すので、片方だけ消費すると残ったほうを次の読み手が拾う
(`NumpadEnter` を KeyHold へ割り当てると、egui が畳んだ `Key::Enter` を `FsClose` が拾って
表示が閉じていた)。照合に使う egui Key (`to_egui`) と、claim に使う「畳まれた先」は別物として扱う。
KeyHold の押下中状態も viewport に対応付いた Win32 ラッチだけを正本にする。新規 viewport の
subclass 登録前など、対象 viewport の送信元付きラッチを確認できないフレームでは、
`Enter` / `NumpadEnter` を未押下として扱い、物理種別と送信元 HWND を失う
`GetAsyncKeyState(VK_RETURN)` へフォールバックしない。固有 VK をそのまま識別に使える
その他の KeyHold は従来の OS 状態参照を維持する。
OS 予約ショートカット (例: Alt+F4 / Alt+Tab / Win キー系) は keymap では上書きできない。
`Esc` はモード脱出の固定入力。閲覧の修飾なし矢印ナビゲーションは、その押下を受け取る割り当てがないときに働く (§1.1212 D1)。
Enter / Backspace / Home / End / PageUp / PageDown などの閲覧操作は文脈ごとの `KeyAction`
として扱い、コマンド設定・競合検出・ヘルプ表示に載せる。OS クリップボードの貼り付けは固定入力レイヤーに残す。マウス3ボタンは操作カスタマイズで変更でき、
Explorerで開く操作も `GridOpenFolderInExplorer` / `FsOpenFolderInExplorer` に対応する。
パス・ファイル名・画像・編集反映画像のコピーは §1.477 のKeyActionを使う。
標準キーを持たないが割り当て可能な操作は `keymap.ini.default` に
`# Action = none` として列挙される。コマンド設定または旧 `keymap.ini` 移行でキー名を指定すると割り当てられ、
`Action = none` を明示した場合は無効化として扱う。
コレクションへの追加は `GridAddToCollectionTarget` / `FsAddToCollectionTarget` /
`VideoAddToCollectionTarget` の3つの文脈別Actionで、既定キーは空。Gridはチェック済み優先、
静止画FSは現在の実画像、動画・音声は現在の実ファイルを追加先コレクションへ渡す。
音声VSTプラグイン画面でのキー入力は既存のVST入力隔離が優先し、このActionを発火しない。
ZIP/PDF内ページは実ファイルに置き換えず拒否し、入力時に対象パスと追加先を捕捉する。
同じ追加操作は `RingActionId::AddToCollection` として、グリッド・画像フルスクリーン・
動画/音声フルスクリーンのリング、ジェスチャ、マウスボタンにも割り当てられる。
お気に入りの前後移動 / 1〜20 番を開く、現在位置のルートディレクトリを開く、
「ドライブ `C:\` のルートを開く」〜「ドライブ `Z:\` のルートを開く」、
「ドライブ `C:` の最後の場所へ切り替える」〜「ドライブ `Z:` の最後の場所へ切り替える」、場所▼の固定項目
(ドライブ一覧 / 閲覧履歴 / ★1〜★5 / 本棚フォルダ / デスクトップ / ピクチャ / ダウンロード)
、ピン留めタグ 1〜20 の付与/解除も標準キーなしのサムネイル一覧 Action として割り当てられる。設定名は
`GridFavorite...` / `GridOpenFavorite...` / `GridOpenCurrentDriveRoot` / `GridOpenDrive...` /
`GridSwitchDrive...` /
`GridOpenLocation...` / `GridTogglePinnedTag...` とし、競合判定とヘルプ表示でも `Grid` 文脈として扱う。
§1.688: ドライブ・現在ドライブ root・ドライブ切替・場所▼の固定項目と整理先の場所ジャンプは、
検索中も使える。キー・リング・ジェスチャ・マウスボタン・ゲームパッドの同等操作、ゲームパッドの場所リスト、
場所▼は `AddressBarNav::LocationJump` に揃え、dispatch 時に ★固定・Everything 取得中 modal・検索状態を判定する。
検索中は移動先の成功採用でだけ検索を終了し、失敗・取消では結果・選択・入力を保つ。履歴は検索前の場所へ戻る。
追補 §9 ではツールバーのお気に入り（ボタン列・ドロップダウン）とピン留め本も検索中の成功時終了へそろえる。
無効な行き先・scan 失敗・取消では結果と選択を保持し、検索外の Direct・Ctrl+F の先閉じ・優先順位は維持する。
追補 §10 によりアドレス欄の Enter（空欄・本棚・本棚内の名前・解決したパス）は dispatch 時、
利用者のフォルダペイン操作（クリック・Enter・ゲームパッド）は受付時に検索 active を判定し、成功時だけ検索を終了する。
失敗・取消・stale は結果と選択を保持する。成功後は Esc で結果へ戻らず、履歴 Back は検索前の場所へ戻る。
追補 §11 は §9・§10 の例外を改訂し、メニューバー・キー・リング・ジェスチャ・マウスボタン・ゲームパッドの
お気に入り（番号・前後移動・一覧）もツールバーと同じ受付・成功時終了へそろえる。
メニューバーの本棚は `LocationJumpTarget::BooksRoot` を使い、失敗・取消・stale では結果と選択を保持する。
ペインにフォーカスがある Enter は検索の有無によらずペインが消費し、一覧の「開く」へ渡さない。
検索外と内部の pane open、既存の入力優先順位は変更しない。新しいキー割当は追加しない。
追補 §12: 本・コレクションを明示して開く既存 Action（追加先・番号・管理順の前/次）と、メニュー・ツールバー・
固定ボタン・管理画面の同等入口も、検索中は成功採用でだけ検索を終了する。§1.733 のリング・ジェスチャ・
マウスボタン・ゲームパッド X リングも共通の saved-group 入口を使う。
失敗・取消・stale は結果と選択を保ち、検索なしの open・番号解決・待機/取消・割当は変えない。
成功後は通常の本/コレクション表示となり、Esc で検索結果へ戻れず、履歴 Back は検索前の場所へ戻る。
検索結果の行から本を開く操作は従来どおり検索を継続する。
`GlobalOpenFolder` / `MenuCommandId::FileOpenFolder` のダイアログからの移動も、検索中だけ同じ成功時終了へ渡す。
検索なしの旧 Direct、既定キー、ダイアログの入力確定/取消は変えない。
本とコレクションにも、1〜20 番を開く、前/次へ移動する、追加先を開く、管理画面を開く
`GridOpenBook1..20` / `GridBookPrev・Next` / `GridOpenActiveBook` / `GridManageBooks`、
`GridOpenCollection1..20` / `GridCollectionPrev・Next` / `GridOpenCollectionTarget` /
`GridManageCollections` を設ける。お気に入りの管理は `GridManageFavorites`。
いずれもグリッド文脈で既定キーは空。番号と前/次はツールバーの固定項目に限定せず、
管理一覧の全件（本は本棚の表示管理順、コレクションは管理順）を対象にする。前/次は端で循環し、
現在位置が一覧の項目でないときは次=先頭、前=末尾から始める。
番号と前/次の44操作は、`RingActionId::OpenCollection1..20` / `CollectionPrev・Next` /
`OpenBook1..20` / `BookPrev・Next` としてリング・マウスジェスチャ・ゲームパッド X リングにも
割り当てられる。候補名は既存の `KeyAction::description()` と共有する「コレクションNを開く」
「前/次のコレクションを開く」「本Nを開く」「前/次の本を開く」で、お気に入りの後に並ぶ。キー操作の行に各文脈の割り当てを併記し、
リング専用の重複行は作らない。既存の `KeyAction`・既定キー・`keymap.ini.default` は変更しない。
使える場面は一覧・画像フルスクリーン・動画フルスクリーンで、編集モードのジェスチャでも
お気に入りと同じく除外しない。戻る/進む/ホイールクリックのマウス3ボタンは一覧だけで、
ページ一覧中はすべて実行しない。管理画面と追加先を開く操作はキーのみとし、この44操作には含めない。
実行はキーと同じ `apply_saved_group_key_action` に集約する。全画面からは受付を判定してから
全画面を閉じきり、閉じた後のメイン一覧で要求を実行する。受付拒否・全画面の終了失敗時は要求を作らない。
独立 context の別ウィンドウは閉じずに拒否し、連動型 F12 は表示を閉じてメイン一覧で開く。
一覧更新中の受付もお気に入りと同じだが、更新中のホイールクリックは既存 handler が扱わないため発火しない。
実行順・保存ID・既存設定との互換性は [§1.733 設計](ring-saved-group-actions-plan.md) を参照。
本棚一覧またはコレクション一覧が未読込・更新中なら、1 回の入力で専用の待機ダイアログを開き、
一覧確定後に同じ要求を実行する。待機中は背面操作を止め、「中止」で要求だけを取り消す。
本は対象フォルダの事前走査が済んでから移動する。コレクションは、検索なしでは従来どおり新しい一覧の読み込み画面を
採用した時点で待機を終え、検索中は既存 History prepare の成功採用まで結果を保持する。
番号と前/次は読み込み後の管理順で決めるが、追加先を開く操作は
押下時点の追加先を維持し、待機中に設定が変わっても別の追加先へ飛ばない。
本棚の順の保存がない場合や順序を読めない場合は名前順を使う。本の番号・前/次・追加先候補・固定ボタンは同じ表示管理順から導く。「製本の管理」の各行 ↑ / ↓、今の順を固定、名前順に戻すは局所的なボタン操作で、専用の `KeyAction` や固定の矢印キー処理を追加しない。通常のwidgetフォーカス操作と名前欄のIME入力を維持する。
フォルダバーの「最近開いたフォルダ履歴をクリア」と
「A/B の記憶した場所と一覧位置をクリア」も、
`GridClearRecentFolders` / `GridClearQuickFolderSlots` として標準キーなしで割り当てられる。
外部ツール起動は `ExternalToolPicker`、固定スロットの `ExternalTool1..10`、
コンテナー用ピッカーの `ExternalToolForContainer` を、いずれも標準キーなしの `Grid` Action として扱う。
固定スロットは登録順の 1〜10 番に対応し、ツールを並べ替えると同じ Action が指すツールも変わる。
`ExternalToolPicker`／固定スロットはchecked優先、なければselectedの実フォルダを含む項目を渡す。
checked にフォルダ以外があれば実フォルダを除いて渡し、フォルダだけのcheckedならフォルダを渡す。
件数・確認・上限も除外後の対象で判定する（§1.732）。
実フォルダは選択したフォルダ自身のパスで、ZIP内directoryは対象外。`ExternalToolForContainer`の現在地1件という意味は変えない（§1.397）。
動的な Action は作らず、設定 UI では対応するスロット番号を明示する。
同時に有効になり得る Action へ同じキーを割り当てた場合や、予約扱いの
Escape / 修飾なし矢印キー、サムネイル一覧の <kbd>Shift</kbd>+矢印範囲選択へ割り当てた場合は
起動時に警告ログを出すが、設定自体は読み込み、現行 dispatch の優先順を変えない。
予約項目の表示名は `ReservedBindingKind::label()` が単独で所有し、UI の競合相手欄・警告ログの
どちらも同じ文字列を使う。判定はこの表示文字列ではなく `BindingConflict::reserved_kind` で行う。
名前自体に「解除不可」を含め、競合警告では固定側を解除できないこと、競合をなくすには利用者が
割り当てた側を変更 / 解除すること、競合したまま使う場合の優先関係は処理順で決まり画面ごとに
異なることを示す。`Enter` は予約扱いではないので固定キーの説明に含めない
(`enter_is_assignable_and_not_reserved` で固定)。
サムネイル一覧、通常の画像フルスクリーン、動画フルスクリーン、消しゴム / 隠蔽加工 / 切り取り / SNS 分割 / テキスト注釈 / 補正レイヤーモードでは、既定 <kbd>?</kbd> の `HelpShowContextShortcuts` で現在の文脈で使える
ショートカット一覧を表示する。keymap 化済み操作は現在のコマンド設定の実割り当てから
表示し、Esc / 修飾なし矢印など固定扱いの操作は固定キーとして補助表示する。
通常の画像フルスクリーンではさらに「タッチ操作」欄を表示し、中央タップのクローム切替、
左右タップのページ送り、2 本指のズーム / パンを再確認できる。動画では中央タップの HUD 切替と
左 / 右タップの中シークで戻る / 進むを表示する（既定 5 秒、設定で変更可能）。音楽にはこの欄を出さない。
キー未設定または明示無効化中の割り当て可能操作は、操作カスタマイズ画面で確認する。
`HelpShowContextShortcuts` もコマンド設定で変更でき、ヘルプ内の固定キー欄や native 動画 overlay の表示は変更後のキーを表示する。動画フルスクリーンは egui 経路と Windows native
動画 overlay の両方で対応する。既定の `?` は設定ファイル上も `?` と書けるが、内部的には `Shift+/` と同等に扱う。
消しゴム / 隠蔽加工パネルの描画・消去ボタンとツールボタンは、先頭 chord が
修飾なし単独キーの場合だけ `筆 [B]` のような compact 表示を実割り当てから作る。
修飾付き chord や未割り当ての場合、パネル上の compact キー表記は省略する。
メニューバーのフォルダを開く / 検索 / タグビュー項目など一部のメニュー表示と hover text は、
先頭 chord を `現在地フィルタ (Ctrl+F)` のように表示する。
★フィルタボタン / スマートフィルタ内の★項目 / フォルダバー右側のコンテナ★ tooltip も、
`RatingItem*` / `RatingContainer*` の実割り当てから `F1〜F6` / `Shift+F1〜F6` などの
表示を作る。これら既存の表示用 helper には `RatingBookPreferred*` の割り当てを混ぜない。
静止画フルスクリーンの上部ホバーバー tooltip と、表示モード / ズーム・フィット
popup の shortcut 表記は、`分析ツール [Shift+Z]` や `パネル表示 [I / Tab]`
のように実割り当てから作る。native 動画 overlay の top bar / bottom HUD / jump panel /
seek hover thumbnail も KeyAction 由来の shortcut 表記を実割り当てから作る。
グリッドの <kbd>Backspace</kbd> 親フォルダ移動、Enter / Home / End / PageUp / PageDown
ナビゲーション、グリッド / フルスクリーンの <kbd>F11</kbd> 系ウィンドウ切り替えも
keymap 対象にする。`Esc` とCtrl+ホイールは固定入力。閲覧の修飾なし矢印は受け取れる割り当てを優先する。

**動画→音声モード / 音楽ビュー**: 音声ファイル (`GridItem::Audio`) の再生と、動画再生中に映像を
消して音声だけ聴くモードは、どちらも `[FsVideo]` のキーをそのまま流用する。映像 ↔ 音声の切り替えは
`VideoToggleAudioMode` (既定 <kbd>Z</kbd>)。`VideoLoop` / `VideoBookmark` / `VideoMarkerPrev` /
`VideoMarkerNext` は音楽ビューでは音楽のループ / ブックマーク / ブックマーク移動へ翻訳される。
動画のシークストリップは `VideoSeekStripCycle` (既定 <kbd>Shift</kbd>+<kbd>S</kbd>) で
「なし → 場面 (周辺) → 場面 (全体) → 波形 (周辺) → 波形 (全体) → なし」の順に切り替える。
環境設定 (`Settings.video_seek_strip_cycle`) で外した表示は飛ばす。**外した表示も右下の
メニューからは選べる**ので、設定で到達不能な表示は作らない (全解除は読み込み時に
「場面 (周辺)」だけ有効へ正規化する)。`VideoSeekStripToggle` は
表示中なら閉じ、非表示なら上ドラッグと同じく最後に選んだサムネイル / 音声波形を復元する。
`VideoSeekStripNone` / `VideoSeekStripThumbnails` / `VideoSeekStripWaveform` は表示範囲
(周辺 / 全体) を保ったまま指定内容へ直接移る。
この追加 4 action に既定 chord はなく、ユーザーが `[FsVideo]` で任意に割り当てる。
長さ情報が無い、または場面 index が疎すぎて strip material unavailable と確定した動画では、
これら 5 action は film button / 上ドラッグと同じく設定状態を変更しない no-op とする。
動画専用の `VideoTileMode` / `VideoCapture` / `VideoFrameStep` / `VideoFrameJump` / `VideoPin` は音楽ビューでは無効
(キャプチャパレット / コマ送り UI を出さない)。`VideoAdjustSlot1..10` も映像が隠れている通常の
音声モードでは無効だが、VST GUI 表示で presenter が再表示され映像が見えている間は有効。
`[Rating]` グループは静止画・動画と同じく
音楽ビューでも使える。左右パネル表示モードの <kbd>I</kbd> / <kbd>Tab</kbd> は 3 面で同じ
`FsToggleMetadata` を使い、native 動画も effective chord を App 側へ転送する。

`KeyContext` が異なる Action には同じ物理キーを割り当ててよい。ただし `KeyContext` は
割り当て時の競合検査とヘルプ表示の契約であり、実行時の active context を自動判定しない。
静止画フルスクリーンの `FsSeekStripToggle` も同じ <kbd>Shift</kbd>+<kbd>S</kbd> を既定にし、
`still_seek_strip_visible` を切り替える。`FsImage` と `FsVideo` は同時に有効にならないため、
動画側の `VideoSeekStripCycle` とは競合しない。
したがって key edge を消費する call site は、**消費する前に現在の item / mode が自分の
context かを確認し、自分の所有でない edge を残す**責務を持つ。既定 <kbd>Z</kbd> を共有する
`FsZoomMode` (FsImage) と `VideoToggleAudioMode` (FsVideo) では、前者が Video / Audio を
先に除外してから `take_key_hold_edges` を呼ぶ。同じ FsImage context 内で現在だけ使えない状態
(連結表示、パノラマ、分析、編集、比較) は別であり、従来どおり FsImage 側が edge を消費して
no-op 理由または状態リセットを行う。

音声モードから戻る `VideoToggleAudioMode` の診断計装は、調査対象の
`action_peek` / Win32 viewport Z / 全 viewport Z / egui Z の成否だけをログ候補の
抑制条件にしてはならない。`[fs-key]` と同じ `fullscreen_shortcut_event_summary` が
`Z:down` を報告した frame も候補にし、さらに音声モード中は理由や Z 観測の有無に関係なく
最低 1 秒に 1 行を出す。停止中に通常 repaint が無くても heartbeat 時刻の repaint を予約する。
調査中の信号が全て false でも診断自体が黙らないことを不変条件とする。

動画フルスクリーンの `FsVideo` action は、native presenter がキーを所有する経路と、
focus handoff や detached 窓へ他アプリから戻った直後などに egui がキーを受ける経路の両方へ
届き得る。したがって `VideoToggleAudioMode` と `VideoAdjustSlot1..10` のように両面で成立する
操作は native / egui の双方に mapping を持たせる。slot action の順序付き一覧は
`VIDEO_ADJUST_SLOT_ACTIONS` を唯一の正本とし、片方の経路だけへ追加しない。

Windows の egui 経路では、KeySlot でショートカットを所有した押下を egui event queue からも
同時に除去する。ただし egui 0.33 は UI 実行前の `begin_pass` で <kbd>Tab</kbd> から focus
方向を確定するため、event 除去だけでは traversal を止められない。各 egui Context に登録した
`on_begin_pass` ポリシーが、TextEdit や IME の状態にかかわらず、すべての <kbd>Tab</kbd> の
focus 方向を最初の focusable widget 登録前に `FocusDirection::None` へ戻す。これは
「<kbd>Tab</kbd> はアプリ内の keyboard focus を一切移動しない」という固定ルールであり、
操作カスタマイズの対象外。event 自体はこの段階では残すため、<kbd>Tab</kbd> chord は引き続き
`FsToggleMetadata` などの `KeyAction` へ割り当て可能で、後段の Keymap が通常どおり consume
する。no-repeat の <kbd>Tab</kbd> は repeat event も発火させず除去する。
`wants_keyboard_input()` の gate はこの消費より先に維持し、TextEdit / IME やフォーカス中 UI が
キーボードを所有している間は KeySlot と egui event の双方を残す。
Windows の `allow_ime` が true のとき、IME が処理した `NamedKey::Process` の press / repeat は egui-winit が Key / Text /
clipboard event にしない。native presenter は `VK_PROCESSKEY` を egui key にしない。
本体 Win32 queue と native 生キー公開も 0xE5 の press / repeat を捨てるため、JIS 記号の
scan-code shortcut に IME 処理済みキーが一致することはない。
egui-winit は物理キーの押下を Hidden（press 未配送）/ Forwarded（配送済み）として所有し、Process repeat でも Forwarded を保持する。
本家 0.34.0 #7967 の HashSet との差分はこの型付き状態、allow_ime にかかわらない release の状態除去・Hidden のみ遮断、focus 喪失時の全消去。
Win32 queue / native 生キー経路の release と Ime event は残す。composition 中という理由で通常の Esc press は除去しない。
取消の `Disabled` / 空 `Commit` に非空 `Commit` が無い場合だけ、input plugin が
空の `Preedit("")` を補い、未確定文字を取り消す。アプリ操作の抑止は今 pass の Ime 列を
反映した後の composing だけで決まり、Commit 後の通常 Enter / Escape / shortcut は即座に通る。
composition state は viewport ごとに独立し、main / fullscreen / detached を共有する App Context と
native presenter Context の両方へ同じ plugin を登録する。viewport 消滅・focus 喪失は当該状態を終了する。
IME 中は Windows の Alt+文字を含むキー処理で TextEdit の focus が一時的に外れる場合があるため、
`ime_focus` が直前 pass の helper-managed field を 1 pass の `FocusRecovery` owner として保持する。
この owner は TextEdit の再描画前から keymap を抑止する。focus 復帰は別判定で、`lost_focus()`、
pointer 無しの key press、他 widget の focus 無し、かつ composing または Enter / Escape press 無しの場合だけ行う。
helper の retry は同条件（`lost_focus()` 以外）で次 pass 限り有効で、初回要求用の呼び出し側 latch には書かない。
pointer 入力や他 widget への focus 移動を優先する。アプリ全体の Tab traversal 無効化、IME field の
focus 保持、keymap の操作発火抑止は別責務であり、同じ event をそれぞれの ownership 境界で扱う。
Hover で出す side panel 内の helper-managed field が実際に focus を持つ間は、その field を次 pass
にも登録できるよう panel lifetime を keyboard focus でも維持する。これは focus を取り戻す処理ではなく、
pointer 等で focus が正当に移れば次 pass の通常 hover 判定へ戻る。1-pass
`FocusRecovery` の条件と上限は変更しない。

診断は通常 logger の `[text-input-key]` として恒久的に残す。helper field が focused または直前 pass で
focused だった各 key press について、前後の widget id / egui focus、id 変化、resolved keyboard owner / phase、
同 pass で左 side panel を閉じた call site を記録する。通常 record は process あたり 1 MiB で
抑止し、id / focus / owner / close の異常 record は上限後も記録する。文字 key と physical key は修飾キーの有無に
かかわらず `Char` にマスクする。パスワード等の機密 helper field は focus contract 自体が
diagnostic policy を所有し、`key` / `physical_key` / `modifiers` をすべて `Redacted` として、
field id / focus / owner / phase / close site と押下件数だけを残す。helper focus contract がない
pass は key event を走査しない。

開発者向けメモ: 新しいキーボード操作を追加・変更するときは、ユーザーから明示されて
いなくても keymap 対応要否を確認する。通常ショートカットは `KeyAction` に追加し、
`docs/key-customization-impl-plan.md` の「新しいキー操作を追加するとき」に従って
`docs/keymap.ini.default` まで更新する。固定扱いにする入力は、この文書の該当節に理由を残す。

## 同一フレームの物理押下数

Windows の `KeySlot` 経路は Win32 key-down edge をフレーム単位で取り込む。累積可能と
明示した離散操作では、同一フレームに同じ chord の non-repeat edge が複数届いても
**1 回の物理押下を 1 回の Action 発火として数える**。選択は
`KeyAction::press_multiplicity()` の `EachPhysicalPress` に集約し、呼び出し側は
`Keymap::consume_action_press_count()` が返す回数を既存の typed request / accumulator へ渡す。

`EachPhysicalPress` にできるのは、同じ方向へ 1 step ずつ進むように反復の意味が明確で、
順番どおりの複数実行が安全であり、下流に明示的な累積上限または準備中の受付拒否がある操作だけとする。累積する対象は
`FsCtrlNavPrev` / `FsCtrlNavNext` / `FsSiblingPrev` / `FsSiblingNext`。これらは既存の
folder navigation accumulator (`MAX_PENDING_NAV = 5`) を使う。
`FsListOrderPrev` / `FsListOrderNext` も物理押下を数えるが、準備中は既存の sequence / 表示待ち lock で
拒否し、累積しない。egui のキーリピートは Ctrl+↑↓ と同じく、物理押下が無いフレームでは最大 1 回にまとめる。
トグル、削除などの破壊的操作、
ダイアログ表示、設定変更、単発の保存処理は `SinglePerFrame` のままにし、同一フレームの
複数 edge を回数分発火させない。ページ送り系は、固定矢印入力、見開き単位、連結読みスクロール、
割合ジャンプで 1 step の意味が異なるため、共通の回数適用規則を定めるまでは対象外とする。

**ページ送りが `SinglePerFrame` であることの帰結** (2026-08-16 に外部の計測ツールでの挙動を
問われて確定): 高速な連打では **N 回押しても N ページ進むとは限らない**。同一フレームに届いた
複数 edge は全部消費されるが移動は 1 回で、未処理ぶんを次フレームへ持ち越さない (上記の
edge 寿命 1 フレーム) ため、超過分の押下は失われる。**失われるのは押下であってページではない**
—— 到達点が手前になるだけで、通り過ぎたページ番号が飛ぶことはない。実測は
[docs/display-pipeline.md](display-pipeline.md) §2.5.1.2 (60Hz で 554 押下 → 538 移動、
idx 遷移はすべて +1)。これは「ページ送りをキューに溜めない」という設計方針そのもので、
仕様として維持する (利用者確認 2026-08-16)。

キーリピート (`edge.repeat`) の意味は従来どおり。repeat 許可 Action でも、長い 1 フレームに
溜まった repeat edge は最大 1 回へまとめ、同じフレームに non-repeat edge があれば物理押下数を
優先する。no-repeat Action は repeat edge を消費するが発火させない。これにより、キーを離した後に
溜まった repeat 分だけナビゲーションが続く余韻を増やさない。

fullscreen のページ送り Action と固定矢印は page-turn 専用の typed consume result を使う。
前面メニューが配送元または全画面の配送先 viewport にある間は、固定矢印（Shift付きも含む）、
ページ送り・固定ジャンプ・先頭末尾・見開き位置ずらし／1ページ送り・スタック移動・
前後の本／フォルダ・連結スクロール・ページ内スクロールを消費前に拒否する。
同じ viewport のイベントはメニューに残し、ROOT経由では既存の handled により背面一覧へ流さない。
配送元のシークPopupは従来どおりhandler全体を早期returnする。ほかのメニューでは回転等の
非ナビゲーション操作を従来どおり処理する。Esc・FsClose・FsBackToListは変更しない。
result は first keydown / auto-repeat、matched chord、送信元 viewport、処理時点で chord がまだ
physical held か、または同一 frame の後続 key-up ですでに release 済みかを保持する。first keydown は
keydown + key-up が同一 frame に届く短い tap でも必ず 1 回発火する。発火させず consume-only にするのは
release 済み auto-repeat だけである。`fs_page_turn_input_held` は複数 level の OR で、blocker や
viewport routing でも false になるため、physical key-up の証拠としてこの判定には使わない。

edge の寿命は 1 フレームのままにする。Action が消費しなかった edge は次の `begin_frame()` で
破棄し、後のフレームへ持ち越さない。無制限の backlog を作って「押していないのに後から動く」
挙動を避けるため、`begin_frame()` の `frame.clear()` は維持する。

Windows の edge queue は HWND / viewport 単位で配送する。メイン HWND は `ViewportId::ROOT`、
fullscreen / detached の HWND はその `fullscreen_viewport_id()` と対応付け、subclass proc が edge を
投入した時点で送信元 HWND と viewport を `KeyEdge` へ焼き付ける。consume / pressed / frame-state /
Enter-held の各 API は対象 `ViewportId` を必須引数にし、別 viewport の edge は成立判定も消費も
しない。HWND の `WM_NCDESTROY` では対応とその HWND 由来の未処理 edge を同じ owner が除去するため、
再生成後の viewport へ stale edge を配送しない。未登録 HWND は全 viewport へ公開せず `ROOT` として
配送して診断ログへ記録する。メイン HWND は subclass が edge を publish できる前に `ROOT` 対応を
登録済みにすることを不変条件とする。

診断だけは `diagnostic_pressed_key_down_any_viewport` で current frame の全 edge を横断して
送信元 viewport を観測できる。この API は read-only であり、edge を consume せず、Action の
成立・dispatch・fallback 判定には使用しない。production の入力所有権は引き続き viewport 必須の
API だけが担う。非消費であることは queue-level test で固定する。

### 配送済み edge と現在レベルの ownership 境界

同一 viewport に stamped された key-down edge は、OS が配送した時点の input ownership を表す
離散 fact である。egui pass が処理されるまでに foreground が別 window へ移り、その pass の最終
`viewport().focused` が false になっていても、この edge は対象 viewport で消費・dispatch してよい。
一方、unfocused pass に generic egui key event だけが存在しても送信元 viewport の証拠にはならず、
stamped edge の代用にはしない。modal、TextInput、IME、および別 viewport owner の block はこの契約
より優先し、edge を背面の application shortcut へ漏らさない。

`GetAsyncKeyState`、egui の frame-final key/modifier level、held 判定などの現在レベル観測は、対象
viewport がその pass でも focused であることを示す `FocusedKeyStatePermit` がある場合だけ許可する。
page-turn の initial press は配送済み edge だけで成立するが、auto-repeat の navigation 昇格や
`still_held` はこの permit がなければ成立しない。focus 喪失時の KeyHold transient 取消は離散 edge の
dispatch 可否とは別の状態遷移であり、取消後の unfocused pass に届いた hold edge から state を再生成
しない。WM_APPCOMMAND、Browser Back/Forward pending、pointer Extra1/Extra2 など keyboard edge 以外の
入力はこの ownership 証拠を共有しないため、従来どおり処理時点の focus を要求する。

### テストの現在レベル入力（§1.814）

物理キーの現在レベルに到達するテストは、App を動かすスレッドで `lock_test_input()` を取り、
判定が終わるまで guard を保持する。実キーボードは読まない。既定は全キー解放で、押下は既存の
synthetic API で明示する。clear / reset 後も解放の既定値を保ち、timeline は自動で有効にしない。
ロック無しの読み取りは、別テストがロックを持つ場合も panic する。子スレッドで App を動かすなら
そのスレッド内で取得する。OS reader の配線自体を検査する場合だけ、`key_input` 内の private な
`physical_key_down_from_test_reader` へ偽の reader を明示的に注入する。実 OS を読む例外は設けない。
共通の `phase_c_support::AppTestEnv`（`AppTestEnvForTest` も同じ型）と履歴の `CaseEnv` は、
生成したスレッドで入力 guard を取得し、App の破棄・後処理が終わるまで保持する。同じスレッドの
明示 guard とは scope を共有するため、fixture の前後どちらで取得しても再ロックや reset は起きない。
最後の guard の破棄で初めて reset・解放する。App を駆動する子スレッドは自身で fixture を作り、
親はその間入力 guard を保持しない。取得順は入力 → data-dir lock、fixture の解放順はその逆とする。
固定 Ctrl+V も ROOT の配送済み key-down edge で受ける（§1.814 (g) の残件を解消）。
現在レベルや `GetAsyncKeyState` の transition bit は読まず、フレーム前に V が解放されても
non-repeat の押下を 1 回受ける。テストは同じ frame edge / synthetic timeline を使う。
実行は `key_input::claim_key_down_dispatch` が dispatch owner と `KeyOperationId` で一度だけ claim する。
claim は backend frame 内の再 pass でも保持し、edge は消費しない。次の backend frame で claim を破棄する。

## 固定入力 / KeyAction 対象外の整理

動画・音楽のシーク行上のホイール（§1.1263）は、ポインタの領域と連続回転に従属してカーソルそのものを動かす局所入力なので、KeyAction には追加しない。通常 / Shift / Ctrl（両方なら Ctrl 優先）の幅と向きだけを ring_shortcuts の設定から解決する。すべての修飾キーで通常の割り当てより先に消費し、ボタン押下・タッチ接触中も消費だけ行う。

2026-12-27 利用者決定: 既定を「上へ回すと右」から「下へ回すと右 (先の時刻)、上へ回すと左」に変更した。画像のシークバー上のホイールと、動画・音声の通常ホイールをシークにした場合はいずれも下回転で進むため、同じ操作は同じ動きにする判断基準 K1 にそろえる。5ch の要望「上で右」(MPC-BE と同じ) は設定で選べる。設定名・AI の設定名・true = 上へ回すと左の意味は変えず、UI と AI の候補は既定を先にする。未公開の設定なので移行は不要。

場所の階層ボタン（§1.999）の候補メニューと「…」の祖先メニューは、部品内の固定入力として扱う。
実フォルダ行の左クリック・Enter はその場所へ移動し、右矢印はサブメニューへ入る。
上下矢印は候補の移動で、仮想化された可視範囲の端ではスクロールと次行のフォーカスを
一緒に進める。場所欄への新しいグローバルキー操作は追加せず、Tab の全体方針も維持する。
pointer で開いたメニューは行がまだフォーカスを持たなくてもキーを所有する。
ROOT の Main surface は、保持中の popup ID が §1.999 の専用 ID（候補・祖先・階層表示の履歴）に
一致するときだけ pass owner `MainPopup` の候補にする。判定はパンくず module に集約する。
優先順位は Modal → TextInput（全 phase）→ MainPopup → FocusedUi → ApplicationShortcut／Unclaimed。
欄自身の Enter 確定・IME・編集キーは TextInput が所有する。非テキストのメニュー行が FocusedUi に
なっても raw 一覧キーを再開しないよう、MainPopup は FocusedUi より優先する。
一覧の shortcut phase、共通 keymap、raw 操作、clipboard、Everything の permit は同じ owner に従い、
Global 操作・Delete・チェック・検索・結合等も背面へ漏らさない。部品内の固定キー処理は継続する。
toolbar 描画で新しく開く場合は、3種類に共通の `show_owned_menu` が egui の open 適用直後・
内容描画前に同じ pass cache を MainPopup へ引き渡す（Modal／TextInput は維持）。
shortcut phase と Delete はその後なので、開くクリックと F12／Delete／Ctrl+A が同じ RawInput でも拒否する。
open＋Esc や選択＋キーで同じ pass に閉じた場合も、その pass の残りは所有し、次 pass は保持中 ID から判定し直す。
これは入力の順番をイベント単位に並べ替える仕組みではない。toolbar より前の root 一覧 handler
（矢印・通常の一覧キー・Undo 等）、clipboard、Everything の拒否通知は開く前の owner で先に処理される。
同じバッチでそこで成立した操作は取り消さない。旧入力欄の履歴も toolbar 内で初めて focus 予約を作るため、
この先行処理については同じ順序だった。保持済みのメニューなら pass 開始時から MainPopup で保護する。
この規則は §1.999 の候補（submenu を含む）・「…」・階層表示の場所履歴メニューだけに適用する。
TextInput が所有しないそれらのメニューが開いている間は Ctrl+O・F12・検索・Delete・一覧操作の shortcut を実行しない。項目のクリック／Enter・
メニュー内の矢印・Esc は維持し、閉鎖後の次 pass で通常の owner 判定へ戻る。
共通の `keymap_owner_blocks_shortcuts` が全 viewport の popup を再観測して一律に拒否することはしない。
ROOT に埋め込まれた閲覧画面を含め、閲覧中の popup は閲覧側のナビゲーション制限や seek-strip の
early return が所有する。回転メニュー等で従来許可している回転・ズーム・ページ概要のキーまで一律に止めない。
従来の入力欄に付いた履歴▼は独自 Area と既存の TextInput／予約契約を引き続き使う。
上部メニュー、既存の toolbar dropdown、facet／色、検索条件、入力欄の context menu は
MainPopup の対象外で、§1.999 前の shortcut と入力確定の規則を維持する。

付箋ボードのホットキーは既定ですべて無効。「設定 > 付箋ボードの設定…」で操作ごとに有効化する。
候補は Ctrl+Shift+Alt の Z (メニュー) / X (出す・隠す) / C (範囲の取り込み) / V (モード) / A (前のボード) / S (次のボード)。
範囲の取り込みは直接のホットキーと両メニューから開始する。直接のキーでは UI を出す前、
native メニューではメニューを開く前、ツールでは項目を選んだ後に画面を取る。
ツールからの取り込みには mIV の窓も写る。範囲の選択で避ける。
範囲の選択中は局所の固定入力として、左ドラッグで範囲を選び、Esc で取り消す。KeyAction へは追加しない。
ホットキーの native メニューとツールのサブメニューは同じ定義を使う。生成した &G / &A / &F / &H / &M / &B / &1〜&9 は使わず、
登録に成功した操作のキーだけを右側に表示する。ボード名の文字「&」は維持する。
設定・管理の画面を開くのはメニュー内の局所操作 (`MenuCommandId::SettingsRefBoard` など) で、KeyAction に新しい割当は追加しない。

付箋の「メモを書く… / メモを編集…」は右クリックメニューから開く。
Unicode EDIT の固定入力として、Ctrl+Enter / 欄外クリック / focus 喪失で確定、Esc で取消とする。
IME 変換中の Enter / Esc は EDIT に任せる。編集モーダルの局所入力なので KeyAction に追加しない。
Enter 単独は改行、上限は 1000 UTF-16 単位。確定時に空ならメモを消す。
欄外の確定クリックは対応する解放まで消費し、メニューやドラッグへ再利用しない。
項目メニューは reducer がメニュー用に受理した右押下と対応する解放だけで開く。
別の付箋で離した場合は解放先を対象とし、変更停止中もコピー用メニューの押下・解放は受け付ける。

付箋の書き込み中は Esc / 同じ道具の再押下 / 右クリックで終了する。文字の入力欄は 1 行・100 UTF-16 単位、Enter 単独 / 欄外押下 / focus 喪失で確定、Esc で取消、IME 変換中の Enter / Esc は EDIT の既定処理へ渡す。
専用 board スレッドの局所入力であり KeyAction は追加しない。丸・四角・文字・消しゴムと帯の詳細は [書き込みの設計](ref-board-marks-1113-plan.md) を参照。

付箋の Ctrl+辺・角の左ドラッグは、倍率と画像の位置を保って見せる範囲を変える固定入力とする。
押した時の Ctrl で種類を決め、途中で離しても継続する。内側の Ctrl+押しは移動のまま。
移動 / 拡大縮小 / Ctrl 切り抜きの Esc は取消。native HWND の連続 gesture と capture に従属するため KeyAction に追加しない。
動かせる間の hover は明暗の二重枠、端・角は「Ctrl+ドラッグ: 切り抜き」の即時ヒントを表示する。

代表サムネの手動範囲（§1.764）は利用者決定により、本のタイルと本の中のページ一覧の
右クリックメニューだけを入口とし、キー割り当てを追加しない。範囲のドラッグ・handle 操作は
専用 modal 内の連続入力。確定・取消の Enter/Escape は既存の IME-safe dialog helper を使う。

操作カスタマイズの一覧に出すものは、原則として `KeyAction` 化された離散ショートカットだけにする。
次の入力は OS / フォーカス中 UI / モード内ドラッグ状態に強く依存するため、現時点では固定入力として扱う。
固定入力へ同じキーを割り当てた場合は競合警告やヘルプで補助表示することはあるが、固定入力そのものは
コマンド設定で差し替えない。

| 分類 | 固定扱いの入力 | 理由 / 備考 |
|---|---|---|
| 一覧の動画プレビュー (§1.1079) | 動画のサムネイルにマウスを止めると音声なしで再生し、離すと止まる | ポインターが乗っていることそのものが入力なので `KeyAction` 対象外。環境設定 → 表示 → サムネイルで無効にできる |
| OS 予約 | <kbd>Alt</kbd>+<kbd>F4</kbd>、<kbd>Alt</kbd>+<kbd>Tab</kbd>、<kbd>Win</kbd> キー系など | Windows 側が先に処理する。mIV の keymap では上書きしない |
| 付箋ボードの OS 全体のホットキー（§1.975） | メニュー、付箋を出す / 隠す、範囲を取り込む、見るだけ / 動かせる、次 / 前のボード | mIV の外でも効く入力なので `KeyAction` / `KeyContext` へ追加せず、独立の「付箋ボードの設定…」で選ぶ。既定は全操作無効、無効でも候補キーを保持する。mIV の操作より優先し、重複・競合は検出しない。Ctrl / Shift / Alt のチェックとキーの一覧を使い、「押して入力」は使わない。詳細は [付箋ボードの設計 §9.3](reference-board-975-plan.md#93-os-全体のホットキー-利用者決定-2026-12-02) |
| 付箋の中の固定入力（§1.975 P2b-2 / P2b-3） | 左ドラッグ = 移動 / 辺・角で拡大縮小、左・右・中の押し = reducer の共通受付で有効化・前面化、中クリック = 実寸・不透明度100%、ホイール = カーソル中心の拡大縮小、Ctrl+ホイール = 不透明度、右ボタンを離す = 項目メニュー。矢印 / Shift+矢印 = 1 / 10物理px移動、1 / 2 = 左 / 右90度、3 / 4 = 左右 / 上下反転、C = 切り抜き、Ctrl+C = コピー、Ctrl+V = clipboard画像を新しい付箋にする、Delete = 外す。書き込みは帯 / 項目メニューで道具を選び、Esc / 同じ道具 / 右クリックで終了。文字欄は Enter 単独で確定、Esc で取消 (IME 変換中は EDIT に任せる)。切り抜き・書き込み中は編集対象だけ有効化・前面化可、他の付箋の項目メニューは受け付けない。切り抜きの Enter / 枠内左ダブルクリック = 確定、Esc = 取消 | 付箋は専用boardスレッドのnative HWNDで、egui / native videoのKeyAction配送を通らず、局所のGesture・capture・モードをreducerが所有するため固定入力とする。見るだけでは入力を受けない。Ctrl+Vも固定入力としてP2b-3で接続し、読み取りと最終受付はreducerのorigin付き効果/継続を通す。メインの「付箋にする」は従来どおりKeyAction。詳細は [付箋ボードの設計 §9.1](reference-board-975-plan.md#91-付箋の固定入力-動かせる状態) |
| keyboard focus 移動 | <kbd>Tab</kbd> traversal | 非テキスト widget へ focus が移って `wants_keyboard_input()` が true のまま残り、全 shortcut が停止した履歴と、TextEdit から 1 hop だけ移動する不統一を避けるため、アプリ全体で常に無効。Tab chord 自体は `KeyAction` へ割り当て可能 |
| フォーカスローカル UI | テキスト入力、IME 変換、コンボボックス、リスト、フォルダツリー、製本並べ替えダイアログ内の矢印 / Enter / Esc / PageUp / PageDown / Home / End など | その UI 部品の中だけで意味を持ち、グローバルショートカットとして外へ漏らさない |
| パラパラ再生（§1.995） | Space・クリック、矢印、Home / End、絵の領域のホイール、Enter / Esc、書き出しの画面の Esc、AI 拡大ボタン・AI 拡大中の Esc | 再生モーダル内だけの局所操作。入口の `GridFlipbook` だけを KeyAction にする。ポップアップ・フォーカス中 widget を優先し、処理したキーは egui / native の両経路で消費する。書き出しの画面の Esc は画面だけを閉じるか書き出しを取り消す。AI 拡大中の Esc は元に戻す準備を始め、再生画面を閉じない。アプリ全体のモーダルで背面へ漏らさない |
| 単一行入力の右クリックメニュー（§1.768） | 開いていたメニューの Esc = メニューだけ閉じる | `KeyAction` 対象外。IME を優先し、受理した Esc は修飾付きも同 viewport / delivery frame の egui・native で共有 claim。開く release と同時の Esc は親へ残す。二度目の新しい Esc は検索・dialog の従来経路へ届く |
| 検索欄・フォルダアドレス欄の履歴（§1.756） | 入力フォーカス中の修飾なし <kbd>↓</kbd> = 履歴を開き先頭を選択、開いている間の <kbd>↑</kbd>/<kbd>↓</kbd> = 端で止まる選択移動、<kbd>Enter</kbd>（NumpadEnter 含む）= 選択項目を確定、<kbd>Esc</kbd> = 一覧だけを閉じる | コンボボックスと同じ部品内操作なので `KeyAction` 対象外。IME 変換中は扱わず、入力欄を開いただけでは一覧を出さない。選択なしの Enter は一覧を閉じて通常の確定へ渡す。閉鎖中の ↑ / Esc も従来経路へ残す。未フォーカス欄の▼直後も、viewport/widget単位の既存フォーカス予約が↓・↑・Enterを所有する。消費した押下は egui/native で共有 claim し、背面の検索終了やショートカットへ漏らさない。履歴選択は検索の共通 submit（アドレス欄は既存の移動）へ排他的に渡す。詳細は [入力履歴の設計](search-input-history-plan.md) |
| 履歴の一覧の各行の × (§1.1074) | クリック・タップ・読み上げの起動で、その行だけを履歴から消す。一覧は閉じず、行の選択 (移動・検索) にもしない | 一覧の中のボタンの固定操作なので `KeyAction` 対象外。**行を消すキーは付けない** (利用者決定 2026-12-13)。Windows では Shift+Delete が egui へ `Event::Cut` だけで届き、入力欄の編集 (Ctrl+X) と区別できず、消し漏れがグリッドの `GridDelete` (ごみ箱へ移動) へ届き得るため。付ける場合は入力の生成元を含む別の設計とレビューを先に行う。[設計](history-row-delete-plan.md) §3.2 |
| 本の構成editor (G4、next-book) | 実ページのクリック、左のページ順ドラッグ・非表示、右のページ指定、各編集button、IME-safe な Enter = 保存 / Escape = キャンセル | 本HUD・本一覧右クリック・「本」menuから開く局所UI。新しい KeyAction は設けない。Enter はフォーカスwidgetがなく確認中でないときだけ保存し、Escape は確認を先に閉じる。保存 / 再読込中は取消を受け付けず、IME変換中は Enter / Escape の保存・取消を行わない。modal owner が背面の閲覧 / メタ情報 / ナビゲータ入力を止める。解除確認は明示buttonで行う。組の変更確認はなく、結果を直接表示し元に戻す/やり直すで修正する |
| 画像folder→ZIP変換 (G) | 「ZIP に変換」「取消」「閉じる」、IME-safe な Escape = 取消 / 閉じる | folder右クリックと構成対象外案内から開く局所UI。新しい KeyAction / global shortcut は設けない。変換は明示buttonで確定し、取消可能なphaseだけEscapeを受け付ける。保存確定以降は取消しない。process modal ownerがmain / fullscreen / detachedの背面操作と新しいopenを止める |
| 環境設定の持ち運び | 設定の復元の「環境設定を書き出し…」「環境設定を取り込み…」、説明 Modal の「書き出す」「ファイルを選ぶ」、取り込み後の環境設定の Enter / Escape | ダイアログ内だけのファイル操作で、新しい KeyAction は設けない。Enter / Escape は IME-safe な dialog helper を通す。環境設定表示中は新しい転送入口二つだけを無効化し、既存の復元操作は変更しない。取り込み完了時にも環境設定が開いていれば draft を変更せず通知する。転送 Modal の表示中は背後の環境設定へ Enter / Escape を渡さず、操作カスタマイズの「押して入力」も捕捉を停止する。待機状態と入力欄は保持し、Modal を閉じれば捕捉を再開する。通常の設定復元の表示だけでは捕捉を停止しない。転送 job 中は説明 Modal と設定復元の実行 / キャンセル / × / Enter / Escape を無効にし、メインの背面設定メニュー・ツールバーは既存の設定復元/common modal と説明 Modal で止める。別窓・fullscreen・native 動画への転送専用入力遮断は加えない。検証成功後の環境設定は既存 OK / キャンセルを使う。操作カスタマイズ自体は転送対象外で既存共有を使う |
| モーダル削除確認 | <kbd>Y</kbd> = 削除、<kbd>N</kbd> / <kbd>Esc</kbd> = キャンセル、<kbd>←</kbd> / <kbd>↑</kbd> = 削除を選択、<kbd>→</kbd> / <kbd>↓</kbd> = キャンセルを選択、<kbd>Enter</kbd> = 選択中を実行 | 破壊的操作の確認ダイアログだけで意味を持つフォーカスローカル入力のため keymap 対象外。ごみ箱へ移す確認は削除、完全削除の可能性がある確認はキャンセルを初期選択にする。表示中に各キーを消費して背面の KeyAction へ漏らさず、Enter は IME-safe helper で判定する。IME 変換中は Y / N / Esc / Enter の確認操作を行わない。Y / Enter の押し続けによる繰り返しは決定に使わない。完全削除の可能性を警告する初回描画では承認キーを消費し、削除ボタンを無効にする。キャンセルは受け付ける。削除前の大きさを数えている間は N / Esc またはキャンセルボタンを押した時点で中止し、Y / Enter / 矢印は消費する |
| 最低限の脱出 / 閲覧ナビ | <kbd>Esc</kbd>、修飾なし矢印キー | モード脱出とページ / 一覧移動の最後の手段として残す。静止画 FS では raw-key permit を要求し、TextInput の全 phase では editor に残す一方、非テキスト `FocusedUi` はスライダー等にページ矢印を奪われないよう通す。Enter / Backspace / Home / End / PageUp / PageDown などは文脈ごとの `KeyAction` 化対象 |
| 画像連結読みのドラッグ | 左ドラッグ = 連結方向スクロール、<kbd>Ctrl</kbd>+左ドラッグ = 軸固定を解除して直交方向にもパン | 連結レイアウト中だけの連続ポインター操作。離散コマンドではなく、ドラッグ中の各フレームの修飾状態で拘束を切り替えるため keymap 対象外。ダブルクリックの表示変形リセットも固定入力として扱う |
| 右ドラッグ中の取消 | リングショートカット / マウスジェスチャ中に左ボタンを押す | 進行中の右ボタン drag state に従属する取消入力であり、独立した離散コマンドではない。active grid / viewer では左ボタンの press と release を両方ともその取消に消費し、選択・項目を開く・動画の再生切替へ流さない。passive detached window では Windows の通常動作として release による窓の activate だけを残すが、viewer action には再利用しない。このため固定入力として `KeyAction` 対象外とする |
| UI 表示倍率 | egui 既定の <kbd>Ctrl</kbd>+<kbd>+</kbd> / <kbd>-</kbd> / <kbd>0</kbd> | `Settings.ui_scale_factor` と main Context の `zoom_factor` を単一の正本にするため、main / native presenter の両 egui Context で `zoom_with_keyboard=false`。表示倍率は設定メニュー「スケーリング」だけから変更し、KeyAction 対象外とする |
| サムネイル一覧の範囲選択 | <kbd>Shift</kbd>+矢印キー | グリッド選択カーソルの移動とチェック追加が一体になった固定操作。Grid 文脈で同じキーを割り当てた場合は予約キー警告を出す |
| Shell / クリップボード / D&D | Shell 貼り付け、Shell 右クリックメニュー、外部アプリへのドラッグ送出 | Windows Shell やクリップボードイベントの経路を優先するため、入力そのものはキーボードコマンドとは分ける。コピー5種とグリッドの切り取りはKeyActionとして割り当てでき、メニューの実行経路を共有する（§1.477） |
| 一覧の固定 Ctrl+V | Ctrl 必須、Shift / Alt 不問の貼り付け | ROOT の配送済み non-repeat key-down edge を残し、同じ operation の paste dispatch を backend frame 内で一度だけ claim する。pass 終端で unfocused でも配送済み edge は有効だが、TextInput / IME / modal / 別 owner の block を優先する。KeyAction / keymap.ini の対象外 |
| 編集ツール内のドラッグ状態 | 消しゴム / 隠蔽加工 / 補正レイヤーの選択後の矢印 / <kbd>Ctrl</kbd>+矢印、<kbd>[</kbd> / <kbd>]</kbd>、<kbd>Ctrl</kbd>+<kbd>[</kbd> / <kbd>]</kbd>、ハンドル操作中の <kbd>Shift</kbd> / <kbd>Alt</kbd>、テキスト注釈の四隅ハンドルドラッグ中の <kbd>Ctrl</kbd> / <kbd>Shift</kbd>、切り取り / テキスト注釈のドラッグやホイールなど | 選択中オブジェクト、ドラッグ中の形状、パネルフォーカスに依存するモード内操作。テキスト注釈の <kbd>Ctrl</kbd>（中心対称）と <kbd>Shift</kbd>（縦横比固定）は離散ショートカットではなく、マウスドラッグ中だけ幾何制約を切り替える修飾なので keymap 対象外。切り取りで既存枠より新規作成を優先する修飾だけは `CropForceCreateHold` として keymap 化する。フルスクリーンキャンバスでは egui の修飾状態が stale になり得るため、ドラッグ中に使う固定修飾は各フレームで OS から直接読む。操作カスタマイズ画面では消しゴム / 隠蔽 / 切り取り / テキスト / 補正レイヤーの通常コマンドを「編集モード」としてまとめる |
| マスク筆の半径 | 消しゴム / 隠蔽加工 / 補正レイヤーで、筆系ツール選択中のキャンバス上 <kbd>Shift</kbd>+ホイール | 1 ノッチごとに半径を約 1.1 倍 / 1.1 分の 1 とし、小さい側でも最低 1px 動かす。筆系ツールかつキャンバス上のときだけ消費し、筆以外やパネル上では従来のホイール経路へ残す。バックログ §4.1 の一般的な Shift / Alt+ホイールのペアバインド再設計はグリッド / 画像 / 動画を横断する別課題であり、今回は動画へ到達しない編集モード限定の固定入力なので `KeyAction` や `Settings.ring_shortcuts` の対象にしない |
| 360 度パノラマ / 通常動画の拡大・縮小表示中 | 360 は左ドラッグの yaw/pitch、ホイールの FOV、上バーの解除・投影方式・視点リセット。通常動画は左ドラッグの表示位置移動、ホイールの拡大縮小、上バーの解除・位置と倍率のリセット | 表示中だけの連続操作 / ボタンなので keymap 対象外。通常動画のホイールはシークストリップ、端パネル、モーダルの領域から奪わず、タッチのピンチは使わない。<kbd>V</kbd> の表示モード切替 (`FsPanorama`) は `FsCommon` の 1 Action で、360 候補ならパノラマ、それ以外の通常動画なら拡大・縮小表示を切り替える。<kbd>Shift</kbd>+<kbd>V</kbd> の投影方式順送り (`FsPanoramaProjection`) は 360 専用。どちらも画像 / 動画のコマンド設定から変更できる。視点・位置と倍率のリセットには `FsResetView` も割り当てられる |
| 動画の修飾なし左右 | <kbd>←</kbd> / <kbd>→</kbd> の中シーク（既定 5 秒）、およびタイル中の左右カーソル移動 | 修飾なし矢印は、受け取れる割り当てがなければ固定ナビゲーションとして働く。<kbd>Alt</kbd> 付き左右は固定シーク扱いにせず、割り当てた `KeyAction` を優先する。<kbd>Shift</kbd> / <kbd>Ctrl</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd> 付きの動画シーク / フレーム送りは `KeyAction` 化済み。段階別の秒数は Settings と共通 |
| 動画のタッチシーク | 物理的な左 / 右の単発タップ = 中シークで戻る / 進む（既定 5 秒） | 静止画と同じ位置分類と presenter / HUD の source ownership に依存する固定タッチ操作なので `TouchAction` を `KeyAction` に合流させず、実行時だけキーボードと同じ相対シーク helper を共有する。読み方向では反転せず、シーク時に HUD 表示状態を変えない |

補足: 画像分析モード起動の既定 <kbd>Shift</kbd>+<kbd>Z</kbd> は `FsImageAnalysis`、ルーペの
<kbd>Shift</kbd> 押しっぱなしは `FsLoupeHold`、元画像表示の右 <kbd>Ctrl</kbd> 押しっぱなしは
`FsOriginalPreviewHold`（比較中は両側を元画像へ切り替え、離すと加工版へ戻す）、360 度パノラマ / 通常動画拡大の切替に使う <kbd>V</kbd> は
`FsPanorama`、360 の投影方式の
順送り <kbd>Shift</kbd>+<kbd>V</kbd> は `FsPanoramaProjection` として `KeyAction` 化済み。
これらは固定入力ではなく、操作カスタマイズで変更または解除できる。

## グリッドビュー (フルスクリーン外) 共通

画像の結合は `GridCombineSelection` (ini: `grid_combine_selection`) の Grid / Press 操作で、既定のキーはない。
一覧のチェック優先・なければカーソルの画像を対象にし、右クリックとツールメニューと同じ受付を使う。
対象は1〜100件 (スタック展開後)、結合の操作中・export_pending中は理由を知らせて拒否する。
「結合をやり直す...」は `GridCombineReopen` (ini: `grid_combine_reopen`) の Grid / Press 操作で、既定のキーはない。
チェック優先・なければカーソルの1件の通常画像だけを対象にし、保存済みの構成を読み直す。右クリックでは索引にある画像だけ
(索引の読み込み前は1件の通常画像) に表示し、ツールメニューでは常に表示して使えない理由を添える。
結合・書き出しの操作中は新規結合と同じ受付で拒否する。
結合ダイアログでは Enter はテキスト欄の確定にだけ使い、書き出しはボタン操作のみ。Esc は IME / popup の所有を優先して閉じる。


`GridPhysicalParentFolder`（Grid / Press、既定キーなし）は「実際の親フォルダへ移動する」。
通常フォルダでは実親へ移って元フォルダを選び、ZIP の内部階層・PDF・変換書庫では
外側の元の本が置かれた実フォルダへ移って本を選ぶ。画像フォルダの本も元フォルダの親へ移る。
閲覧履歴・検索・タグ・★・Collection・Smart 等の結果一覧そのものでは無効だが、
そこから開いた実フォルダ・本の一覧では使用できる。ドライブルートではドライブ一覧へ移る。
実親への明示移動後は通常の一覧となり、次の論理親で古い結果一覧へ戻らない。
固定一覧から開いた本では、この新操作を受け付けると固定を解除してから実親へ移る。
固定した一覧そのものでは無効。既存の `GridParentFolder`（BS / Alt+↑）、Back / Forward、
全画面 close の帰路は変えない。
ボタン・キー・マウスボタン・リング・ジェスチャ・パッド割当は同じ純粋 resolver と
既存の明示移動受付を使う。割り当て候補だけ追加し、既定割当は増やさない。
フォルダバーの専用ボタンは既定非表示で、バー設定から個別に表示できる。

「親フォルダへ」(`GridParentFolder`) はキー、親ボタン、マウスボタン、リング/ジェスチャ、Padで
同じ一覧ownerの規則を使う。閲覧履歴の一覧では開く前の場所へ戻り、入口なしはドライブ一覧へ戻る。
本から閲覧履歴へ戻る操作と一覧から入口へ戻る操作は別で、ZIP内部は1階層ずつ戻る。
タグの結果rootでは全入力とも停止し、開いた子からはタグ検索内の帰路を戻る。
通常の履歴←/→ (`GridHistoryBack/Forward`) は別操作として1件移動を維持する。

Everything ファイル名検索は `GlobalEverythingSearch` / `Grid` / `Press`、既定
`Ctrl+R`。名前の Global は検索範囲を表し、fullscreen の Global scope へは登録しない。
main の一覧からだけ開き、text focus / IME（focus recovery を含む）/ modal / Remote lock
中には発火しない。画像・egui動画/音声・native動画/音声・detached viewer の検索起動には
使わず、native 転送 snapshot に含めない。画像 fullscreen の R 検出 probe は action の
dispatch ではない。`Ctrl+G/S/E` の既存割当は維持する。メニュー
`MenuCommandId::GlobalEverythingSearch`（ファイル → Everything ファイル名検索…）も
同じ受付へ接続し、caption は実効 keymap の先頭キーを表示する。操作カスタマイズでは
サムネイル一覧の操作として変更・解除できる。Everything の入力は明示送信とし、IME確定の
Enter では送信せず、確定後の Enter または「検索」で送信する。

§1.386: 可否条件は維持し、両メニューの無効時は理由を hover 表示する。拒否された実効Actionの
非repeat押下がmain ROOTのMain surfaceのapplication shortcut ownerに届いた場合だけ、MainWindow面に一時通知する。
Modal／文字入力／IME／focus recovery／他viewportのキーは通知も消費もしない。Remoteは現状Modal所有なので
hoverで理由を確認する。ROOT上でもFullscreen surfaceが所有するキーは既存viewer操作へ残す。
fullscreen/native側からROOTへの新しい転送は加えない。
通知はWin32 pendingを当該native frameへ取り込んだ直後の1か所で処理する。後段の実行dispatchでは
再通知せず、同じ押下のegui/native両キューを既存keymap helperで同時に消費する。

`GridColumnCount11..20` のリング・マウス割り当てを旧版から守るには、公開時にアプリ版番号を v4.1.0 より上げることが前提。`settings.db` は保存時の版番号が実行版より新しければ、旧版の起動時に読み込み前の `Incompatible` 判定で保存を止める。同じ v4.1.0 の開発ビルド間ではこの判定が働かず、旧版の `sanitize()` が未知のリング・マウス操作を `None` に置き換えて保存し得る。版番号の更新はリリース作業で行う。

| キー | 動作 |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>S</kbd> | コンテナ検索を開く。開いていれば欄へフォーカスを移して全文を選ぶ。Action: `GlobalFavSearch`。閲覧外は入力停止 300 ms 後、閲覧中は明示確定で検索する |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | 現在地フィルタを開く。開いていれば欄へフォーカスを移して全文を選ぶ。Action: `GlobalLocalSearch`。Enter で実行し、本のページ表示中は開始しない |
| <kbd>Ctrl</kbd>+<kbd>G</kbd> | アイテム検索を開く。開いていれば欄へフォーカスを移して全文を選ぶ。Action: `GlobalMetadataSearch`。閲覧外は入力停止 300 ms 後、Enter は即時。閲覧中は明示確定で検索する |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | main の一覧から Everything ファイル名検索バーを開く。開いていれば欄へフォーカスを移して全文を選ぶ。Action: `GlobalEverythingSearch`。閉じる操作は「閉じる」/Esc (固定欄は「解除」/Esc)。取得・準備中は取消可能なmainのモーダルを使い、完成した一覧だけを採用する |
| <kbd>?</kbd> (既定) | 現在のサムネイル一覧コンテキストで使えるショートカット一覧を表示する。Action: `HelpShowContextShortcuts`。keymap 化済み操作は現在読み込まれている割り当て済みのものを表示し、固定扱いのナビゲーションキーは別枠で表示する |
| <kbd>Backspace</kbd> | 親フォルダへ。Action: `GridParentFolder`。ドライブルート (`C:\` など) ではドライブ一覧へ戻り、元ドライブを選択状態にする。検索 (Ctrl+S / Ctrl+G) 中は検索仮想階層を 1 段ドリルアップ。Everything (Ctrl+R) 中は開いたフォルダ・本の内部を 1 段戻り、起点からは結果一覧へ戻る。検索の最上位 (集約ビュー / 結果一覧) では no-op。タグビュー (Ctrl+T) 中は、検索結果から開いたフォルダ / ZIP / PDF / 変換アーカイブを 1 段戻り、検索結果一覧では no-op (検索を閉じるには <kbd>Esc</kbd> / 検索バーの「閉じる」。固定欄は「解除」)。Ctrl+F フィルタ中は、フィルタを実行したフォルダだけ親移動を no-op にする。検索結果から子フォルダへ入った後は通常どおり親へ戻れる |
| <kbd>Enter</kbd> | 選択アイテムを開く。Action: `GridOpenSelected`。別ウィンドウセッションが同じ項目を既に表示中の場合は再オープンせず、必要に応じて別ウィンドウを前面化する |
| 既定キーなし (`GridRename`) | 選択中の実ファイル / 実フォルダ 1 項目の名前を変更する。複数チェック中は実行せず通知する。Grid 文脈だけで、画像 / 動画フルスクリーンには入れない |
| 既定キーなし (`GridReload`) | 現在の一覧を、その一覧種別の再読み込み / 再スキャン / 再クエリ経路で更新する。スマートフォルダ / サブ展開の走査中は二重起動せず、★固定中は何もしない。表示中のフォルダツリーペインも同時に再読み込みする |
| 既定キーなし (`GridOpenSelectedAsPage` / `GridOpenSelectedAsList`) | 選択中の ZIP/PDF/対応アーカイブを、全体設定に関係なく「ページを開く」または「一覧を開く」で明示的に開く。右クリックメニュー、リングショートカット、マウスジェスチャ候補にも同じ操作を出す。「一覧を開く」は両モードで main の一覧をその書庫内へ移す。書庫内フォルダ（ZipDir）の右クリックには「一覧を開く」だけを出し、キー等の同じ操作も使える。評価一覧の ZipDir は通常 activation と同じ専用経路を通る。「ページを開く」はフル機能ウィンドウ専用で、複数ウィンドウでは共通入口でトーストだけを出し、副作用を起こさない。現在コンテキストのショートカット一覧は同じ判定を使い、複数ウィンドウでも「一覧を開く」を表示する |
| 既定キーなし (`GridOpenPreferences` / `GridOpenOperationCustomize`) | 「環境設定」または「操作カスタマイズ」を開く。Grid 文脈だけで、キーボード、リング、マウスジェスチャ、マウスボタン、ゲームパッド X+方向へ割り当てられる。メインウィンドウ側のダイアログが見えない画像 / 動画フルスクリーンでは候補に出さず、発火もしない |
| 既定キーなし (`GridClearRecentFolders` / `GridClearQuickFolderSlots`) | フォルダバー設定メニューと同じく、最近開いたフォルダ履歴、または A/B の記憶した場所と起動中に記憶した全フォルダの一覧位置を確認なしでクリアし、設定へ保存して完了をトースト表示する。後者は現在の一覧も先頭へ戻す。Grid 文脈だけで、キーボード、リング、マウスジェスチャ、マウスボタン、ゲームパッド X+方向へ割り当てられる |
| 既定キーなし (`GridClearSearchInputHistory` / `GridClearReadingHistory`) | 検索欄の入力履歴、または閲覧履歴を環境設定と同じ処理で全件消去する Grid / Press 操作。検索入力履歴は確認なしで消してその場で設定を保存する。閲覧履歴は確認ダイアログの「クリア」または Enter で確定し、キャンセル・Escape では消さない。空なら確認や保存をせず通知だけ。リング、マウスジェスチャ、マウスボタン、ゲームパッド X+方向にも割り当てられる。文字入力・IME・モーダルの既存入力所有を維持する。[設計](clear-history-actions.md) |
| 右ドラッグ（設定時） | 操作カスタマイズで選んだリングショートカットまたはマウスジェスチャを実行する。「一覧: リングやジェスチャの操作を、右ドラッグを始めた所のファイルに行う」が ON の場合は、押下時点で開始セルを選択してから操作を開始する (OFF の場合は、選択中のファイルに行う)。チェック済みの複数選択は解除せず、空き位置から開始した場合は選択を変えない。短い右クリックは従来どおり release 時に対象セルを選び、メニューを開く |
| <kbd>Shift</kbd>+<kbd>Enter</kbd> | 選択中の動画を外部プレイヤーで開く。Action: `GridOpenExternalPlayer` |
| <kbd>Alt</kbd>+<kbd>↑</kbd> | 親フォルダへ。Action: `GridParentFolder` の別既定割り当て (<kbd>Backspace</kbd> と同じ。Explorer 慣習に合わせた代替ショートカット。ドライブルートではドライブ一覧へ戻る。Ctrl+F フィルタ元フォルダでは no-op) |
| <kbd>Alt</kbd>+<kbd>←</kbd> / <kbd>→</kbd> | フォルダ履歴を戻る / 進む。Action: `GridHistoryBack` / `GridHistoryForward` (フォルダバーの ←/→ と同じ。Ctrl+F の現在地フィルタ中・空のバーでも移動し（一時/常設Local欄に入力中もAlt・Ctrlなしの実効割当だけ許可、IMEと文字編集用割当は入力欄優先）、行き先の一覧採用時に絞り込みを終える。Ctrl+G/S/T・Everything の検索結果と★固定中は無効で、キーには理由をInfo通知、ボタンには無効表示と理由を示す。ドライブ一覧でも履歴 target があれば有効) |
| 既定キーなし (`GridOpenCurrentDriveRoot`) | 現在位置のルートディレクトリへ移動する。通常フォルダ、ZIP/PDF/変換アーカイブ内では `effective_folder()` のドライブ root / UNC share root を対象にする。検索中は成功採用で検索を終了する。★固定中・Everything 取得中は無効 |
| 既定キーなし (`GridOpenDriveC..Z`) | 対応する `C:\`〜`Z:\` のドライブルートを直接開く |
| 既定キーなし (`GridSwitchDriveC..Z`) | アクティブな A/B クイックフォルダスロットごとに覚えている、そのドライブの最後の場所へ切り替える。未訪問または最後の場所が存在しない場合は対象ドライブ root へフォールバックする。ツールバーのドライブ欄のボタンと同じ処理。§1.793 (v5.7.0) から、上の 3 種 (`GridOpenCurrentDriveRoot` / `GridOpenDriveC..Z` / `GridSwitchDriveC..Z`) はキー・リング・ゲームパッド・ツールバーのドライブ欄で 1 つのドライブ移動要求 (`src/app/drive_jump.rs`) を共有する。行き先の解決 (存在確認と最も近い親への落とし込み) は短命の worker で行い、ディレクトリへの移動は走査も worker で行う (検索の外は `DirectoryScanRoute::Worker`)。PDF・ZIP・変換書庫などコンテナを開くときの既存の UI 側の I/O (PDF のキャッシュ確認の metadata など) は残る。そのため一覧が変わるのは数フレーム後になる。全画面・linked F12 から押した場合は、移動の候補を作る前に全画面を閉じきるので (調停で負けた候補でも閉じたまま、以前と同じ)、存在しないドライブでは全画面が閉じた後に一覧で警告が出る。移動先の規則と警告文は以前と同じ。設計: [drive-tabs-793-plan.md](drive-tabs-793-plan.md)。 |
| <kbd>Ctrl</kbd>+<kbd>↑</kbd> | ツリー順で前のフォルダへ (DFS pre-order、画像なしフォルダは skip_limit までスキップ)。Action: `GridTreeFolderPrev`。検索中は前のヒットフォルダへ移動 (`global_search_ctrl_nav` / `favsearch_ctrl_nav`)。タグ結果から開いた本ではタグ結果順の前の本へ、結果一覧そのものでは何もしない。★固定 中は snapshot 内の前 entry へ。スマートフォルダでは Folder 内の DFS を維持し、端または root 直下の PDF/ZIP/変換書庫からは一覧表示順の前の Folder/本 entry へ（単体画像・動画は除外） |
| <kbd>Ctrl</kbd>+<kbd>↓</kbd> | ツリー順で次のフォルダへ (DFS pre-order)。Action: `GridTreeFolderNext`。検索中は次のヒットフォルダへ移動。タグ結果から開いた本ではタグ結果順の次の本へ、結果一覧そのものでは何もしない。★固定 中は snapshot 内の次 entry へ。スマートフォルダでは Folder 内の DFS を維持し、端または root 直下の PDF/ZIP/変換書庫からは一覧表示順の次の Folder/本 entry へ（単体画像・動画は除外） |
| <kbd>Ctrl</kbd>+<kbd>PageUp</kbd> / <kbd>PageDown</kbd> | 前 / 次の兄弟フォルダへ。Action: `GridSiblingFolderPrev` / `GridSiblingFolderNext`。タグ結果から開いた本では Ctrl+↑↓ と同じタグ結果順で前 / 次の本へ、結果一覧そのものでは何もしない。コレクション・スマートフォルダから開いた本では Ctrl+↑↓ と同じ由来順を使い、ZIP 内 DFS は飛ばす。ルート一覧そのものでは従来どおり無操作。それ以外は同じ親の直下だけを対象にし、空フォルダも skip せず、子や祖先の兄弟には入らない。ほかの検索中は無効。★固定 中は snapshot 内の前/次 image-like entry へ (Folder/Zip/Pdf entry は skip) |
| <kbd>Home</kbd> / <kbd>End</kbd> | サムネイル一覧の先頭 / 末尾へ移動する。Action: `GridMoveFirst` / `GridMoveLast` |
| <kbd>PageUp</kbd> / <kbd>PageDown</kbd> | サムネイル一覧を 1 ページ分前 / 次へ移動する。Action: `GridPagePrev` / `GridPageNext` |
| <kbd>F1</kbd>〜<kbd>F5</kbd> | レーティング 1〜5。ドライブ一覧中は無効 |
| <kbd>F6</kbd> | レーティング解除。ドライブ一覧中は無効 |
| <kbd>F7</kbd> / <kbd>F8</kbd> | 消しゴムマスクスロット 1 / 2 をチェック済み画像へ一括適用 (チェックがなければ選択中の 1 枚)。Action: `GridApplyErase1/2` |
| <kbd>F9</kbd> / <kbd>F10</kbd> | 隠蔽マスクスロット 1 / 2 をチェック済み画像へ一括適用 (チェックがなければ選択中の 1 枚)。Action: `GridApplyConceal1/2` |
| <kbd>Shift</kbd>+<kbd>F7</kbd> / <kbd>Shift</kbd>+<kbd>F8</kbd> | チェック済み画像 / 選択中画像から消しゴムマスクを削除。Action: `GridDeleteEraseMask` |
| <kbd>Shift</kbd>+<kbd>F9</kbd> / <kbd>Shift</kbd>+<kbd>F10</kbd> | チェック済み画像 / 選択中画像から隠蔽マスクを削除。Action: `GridDeleteConcealMask` |
| <kbd>P</kbd> | 選択中アイテムを現在のコンテナの代表サムネに固定 / 解除 (toggle、フォルダバー 📌 の左クリックと同等)。ZIP 内の ZipDir も通常フォルダと同じ cascade で子の pin に追従する。pin 不能アイテム / 検索アグリゲート / zip_nav のない変換キャッシュ状態では silent no-op。**動画フルスクリーンの P と合わせて P = Pin に統一** |
| <kbd>F</kbd> | 左側のフォルダツリーペインの表示 / 非表示を切り替える。表示時は現在フォルダへツリーカーソルを移す。非表示にする時、ツリーカーソルが別フォルダへ動いていれば <kbd>Enter</kbd> 相当でそのフォルダへ移動してグリッドへ戻る (動いていなければ単に閉じる) |
| 既定キーなし (`GridToggleStackMode`) | コマンド設定でキーを割り当てると、フォルダバーの「スタック」と同じスタック表示トグルを実行する。実フォルダまたはサブ展開ビューで有効 |
| 既定キーなし (`GridEnterFolderManualOrder`) | 「手動順に切り替え」。Grid / Press の操作で、メニュー・並び順のドロップダウンと同じ受付から現在の実フォルダを手動順へ切り替える。すでに手動順なら何もしない。対象外の一覧では切り替えない。スタック表示中はスタックを OFF にして手動順へ切り替える。並べ替えやリセットのキーは追加しない |
| 既定キーなし (`GridConvertEpubToPdf`) | コマンド設定でキーを割り当てると、選択中の EPUB を同じフォルダの PDF に変換する。複数選択にも対応 |
| <kbd>T</kbd> | 選択中アイテムへタグを付ける/外すダイアログを開く |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | タグビューを開く。開いていれば欄へフォーカスを移して全文を選ぶ。`tags.db` のタグから候補を表示し、選んだタグを持つフォルダ・画像・動画・音声・ZIP/PDF/対応アーカイブを検索結果グリッドに表示する。「すべての種類」プルダウンで画像・動画・音声など結果の種類を絞れる。フルスクリーン中はテキスト注釈モードの <kbd>Ctrl</kbd>+<kbd>T</kbd> を優先する |
| 既定キーなし (`GridTogglePinnedTag1..20`) | コマンド設定でキーを割り当てると、ピン留めタグ 1〜20 番を選択中またはチェック済みアイテムへ付与/解除する。ピン留めタグの番号は「ピン留めタグの管理」画面の番号列と同じ |
| 既定キーなし (`ExternalToolPicker` / `ExternalTool1..10` / `ExternalToolForContainer`) | `ExternalToolPicker` は登録済みツールの選択メニュー、固定スロット 1〜10 は登録順の N 番目のツールの直接起動、`ExternalToolForContainer` は現在のフォルダー / 本を渡すツール選択メニューを開く。すべて Grid 文脈の操作で、並べ替えると固定スロットとツールの対応も変わる |
| <kbd>X</kbd> | 選択中の画像 / ZIP 内画像 / PDF ページを比較スロットへピン留め / 同じ画像なら解除 |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | 選択中またはチェック済みの画像 / 動画ファイル / ZIP 内画像 / PDF ページを追加先の本へ追加する。画像のスタックと動画を一緒に選べる。画像のスタックは全メンバーを追加する。フォルダ・ZIP 本体・PDF 本体・変換前アーカイブは飛ばし、残りのページを追加して対象外数を通知する。対象外だけなら追加せず案内する。音声・追加先と同じ本のページが混在する場合は全体を拒否する。選択動画の合計が 1 GB を超えるときは開始前に確認する。動画再生中の Ctrl+B は従来どおり現在のコマを画像として追加する |
| <kbd>Space</kbd> | 選択中アイテムをチェック ON/OFF。実フォルダ / 画像 / 動画 / 音声 / ZIP・PDF 本体 / 変換前アーカイブ / ZIP 内画像 / PDF ページが対象。★・タグ・コレクション・検索結果・閲覧履歴などの一覧でも実フォルダを含む。ドライブ一覧と ZIP 内の仮想フォルダは対象外 |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> | 現在のフィルタで表示中のチェック可能な項目を全選択。実フォルダを含め Space と同じ判定を使う。ドライブ一覧は対象外。Action: `GridSelectAll` |
| <kbd>Alt</kbd>+<kbd>1</kbd>〜<kbd>9</kbd> / <kbd>Alt</kbd>+<kbd>0</kbd> | サムネイル列数を 1〜9 / 10 列に切り替え。詳細表示中はサムネイル表示へ戻してから列数を適用 |
| 既定キーなし (`GridColumnCount11..20`) | サムネイル列数を 11〜20 列に切り替え。操作カスタマイズで個別にキーを割り当てられる。詳細表示中はサムネイル表示へ戻してから列数を適用 |
| <kbd>Alt</kbd>+<kbd>-</kbd> | サムネイル表示 / 詳細表示を切り替え |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> / <kbd>X</kbd> | `GridCopyFiles` / `GridCutFiles`。チェック済み、または選択中の実ファイル / 実フォルダを Windows Shell のコピー / カット verb へ渡す。ZIP/PDF 内ページなど仮想項目が含まれる場合は実ファイルだけを部分コピーせず、トーストで通知して中止する。右クリック最上位の「コピー」「切り取り」も同じ対象解決と Shell 実行経路を使う |
| <kbd>Ctrl</kbd>+<kbd>V</kbd> | ファイル類 (仮想ファイルを含む) は従来の Shell 貼り付け、画像データは現在の実フォルダへ保存、HTML は含まれる画像の選択ダイアログを開く。それ以外は Shell 貼り付け。ZIP/PDF/検索結果グリッドなど、従来無効な一覧では無効。固定入力のまま、キー割り当ての対象外 |
| <kbd>Delete</kbd> | 通常一覧とコレクション内の物理 child では、チェック済みまたは選択中の実ファイル / 実フォルダを削除する (通常はゴミ箱。ZIP/PDF 内ページなど仮想項目は対象外)。実フォルダを含む削除は確認省略設定が ON でも必ず確認し、2 件以上ではフォルダ数も示す。ブックマーク一覧ではブックマーク行だけを削除する。コレクション直下では checked 優先、なければ selected の参照登録を「コレクションから外す」確認へ渡し、元ファイル / 元フォルダは変更しない |
| <kbd>F11</kbd> | メインウィンドウを最大化 ⇔ 元のサイズに復元する (`toggle_main_window_maximized` → `ViewportCommand::Maximized`)。Action: `GridToggleMaximize`。フルスクリーン中は F11 が window/全画面切替 (フルスクリーン共通表参照) なので、この最大化トグルは通常 (グリッド) 表示時のみ |
| 標準キーなし（リング / ジェスチャ / マウス / X リング専用） | `CloseMainWindow` はグリッド文脈だけで、メインウィンドウの [×] と同じ close request を送り、タスクトレイ常駐設定が有効ならトレイへ格納する。`QuitApplication` はグリッド / 画像フルスクリーン / 動画フルスクリーンで割り当て可能で、明示終了フラグを立て、常駐設定にかかわらず通常の保存・終了処理を通ってアプリを終了する。次回起動時は一覧へ戻る。画像 / 動画の `CloseFullscreen` とは別操作。通常キーへは割り当てず、操作カスタマイズのリング系候補として提供する |
| 標準キーなし（リング / ジェスチャ / マウス / X リング専用） | `GridScrollTop` / `GridScrollBottom` は、選択・チェック・最後に選択した画像を変えず、現在の一覧だけを先頭 / 末尾へスクロールする。`GridMoveFirst` / `GridMoveLast`（既定 Home / End）の選択移動とは別操作。実行時は pending intent を立て、サムネイル / 詳細表示の同フレームの行高と viewport から最大 offset が確定した後に適用する |
| <kbd>F12</kbd> | 画像・動画ビューアの別ウィンドウモード ON/OFF を切り替える。静止画 / ZIP画像 / PDFページは detached viewport、動画は同じ detached viewport の child native presenter で表示する |
| マウス左ドラッグ | グリッドのセルを掴んでエクスプローラ等へファイル D&D 送出 (コピー)。複数チェック選択時はその実パス群をまとめてドラッグ。フォルダ / ZIP・PDF 本体 / 変換前アーカイブも対象。ZIP/PDF 内画像 (仮想フォルダ) とドライブ一覧は対象外 |
| 一覧からツリー行／一覧のフォルダへの左ドラッグ | 通常の実フォルダ一覧のフォルダセル・詳細行もツリーと同じ転送先。内部は Ctrl でコピー、Shift で移動、修飾なしは同じルートなら移動を予告し、worker が別ボリュームならコピーへ下げる。Ctrl+Shift / Alt、自身・配下・同じ親への移動、混在仮想項目・PIDL 失敗は拒否。内部ドラッグ中は強調せず説明のバッジだけ |
| マウス戻る / 進む / ホイールクリック | `Settings.ring_shortcuts.mouse_buttons_grid` に従い、物理戻る / 進むボタンとホイールクリックを個別に割り当てる。新規環境と既定リセットは戻る / 進むがフォルダ履歴、ホイールクリックは未割り当て。既存環境は初回ダイアログで標準 / 従来どおりを選ぶまで、戻る / 進むのみ従来互換の Ctrl+↑ / Ctrl+↓ 相当 |
| エクスプローラ等からのドロップ | ファイルやフォルダをツリー行／通常の実フォルダ一覧のフォルダセル・詳細行へ落とすとそのフォルダへコピー。空白やフォルダ以外のセル (本・スタック集約等も含む) は現在表示中の実フォルダへコピー。Shift でもコピーだけ。外部ドラッグ中だけ落とし先の行／セルを強調し、空白は強調しない。前面レイヤーで外したフォルダセルは NONE とし、空白のコピーへ流さない。ZIP/PDF / 検索結果 / タグ等の空白へのコピーは既存の受付で拒否し、検索・タグ・コレクション等のフォルダは転送先にしない |
| グリッド空白の右クリック | 現在の実フォルダの Windows Shell 背景メニューを表示する。mIV 先頭項目の「貼り付け」および Shell 側の Paste はどちらも Shell `paste` verb を使い、新しいフォルダ作成やペースト後の一覧更新は表示中フォルダ watcher が拾う |

Ctrl+V はクリップボードを開かずに形式の有無で分岐し、生データの読み取り・解析・保存は worker で行う。
画像データが HTML より優先される。監視の OFF、Office の除外、自身の印、監視の重複抑止は手動操作に適用しない。
HTML の SourceURL が無い場合や画像候補が 0 件の場合は「取り込める画像がありません」と通知して終了し、Shell へ戻さない。
選択ダイアログは他のモーダル・移動準備・Remote 操作中には開かず、保存が終わるまでモーダルを保つ。

Windows では、Shell のコピー / 切り取り / 貼り付けや native context menu の
モーダル処理中に Ctrl/Shift/Alt の KeyUp が egui へ届かないことがある。そのため
mIV は各フレームの入力処理前と Shell 復帰直後に Win32 の実キー状態を読み、
`i.modifiers` / `raw.modifiers` を同期する。個別の `Event::Key` に記録された
modifiers はイベント発生時点の情報として残し、離散ショートカットの event 判定は
書き換えない。

一覧の矢印 / PageUp・Down / Home・End による通常移動は、移動先を次の Shift 選択の起点にする。
Shift を伴う一覧カーソル移動と Shift+クリックは起点を保持する（キーの範囲チェック加算は従来どおり）。
既定の Shift 派生は矢印キーだけで、PageUp・Down / Home・End の受付は既存の完全一致 keymap に従う。
全画面のページ送り・ジャンプと Esc で戻るカーソルも通常移動として起点を更新する。
これらは既存の固定 / KeyAction 派生動作の意味を揃える修正で、新 Action・割り当ては追加しない。
サムネイル / 詳細一覧と context 所有の詳細は [範囲選択の起点](spec.md#範囲選択の起点-13702026-10-11) を参照。

## フォルダツリーペイン

フォルダツリーペインはツールバーの `ツリー` ボタン、またはグリッド側の <kbd>F</kbd> で表示する左ペイン。ここで扱うツリーは実ファイルシステムのディレクトリのみで、ZIP / PDF / 変換アーカイブなどの仮想フォルダは表示しない。ZIP / PDF 表示中は、その親実フォルダを現在位置として同期する。

マウスのクリック・ダブルクリックは OS 標準のツリー操作に合わせた固定入力で、`KeyAction` には追加しない。
ツリー行・通常の実フォルダ一覧のフォルダセル／詳細行への D&D と、ツリーの右ボタンの「貼り付け」は固定入力。内部ドラッグの Ctrl はコピー、Shift は移動、修飾なしは同じルートなら移動を予告する (worker が別ボリュームならコピーへ下げる)。Ctrl+Shift / Alt は受け付けず、外部ドラッグは Shift でもコピーだけ。修飾キーは OLE が渡すドラッグ中の状態に従属し、独立した離散操作ではないため `KeyAction` の対象にしない。落とし先の強調は外部ドラッグ中だけで、内部ドラッグは説明のバッジだけを使う。自動展開・自動スクロールは行わない。ツリーの貼り付けは右クリックした行のパスを使い、Ctrl+V の既存の対象やキー受付を変更しない。
マウスで行の名前や ▶ / ▼ をクリックしたときは、その行を中央へ寄せない。キー操作では従来どおりカーソル行を中央へ寄せる。

ツリー内の矢印 / Enter / Esc は、テキスト入力やリストボックス操作と同じフォーカスローカルな固定入力として扱う。グローバルショートカットではないため `KeyAction` には追加しない。ツリー側にフォーカスがある間は、同じキーがグリッド選択移動やレーティング操作へ漏れないようグリッド側のキー処理を止める。

| キー | 動作 |
|---|---|
| <kbd>↑</kbd> / <kbd>↓</kbd> | 展開されているツリー行の中でカーソルを前 / 次へ移動 |
| <kbd>←</kbd> | カーソル行が展開中なら閉じる。閉じている場合は親フォルダへ移動 |
| <kbd>→</kbd> | カーソル行が閉じていれば展開。展開済みで子フォルダが読み込み済みなら先頭の子フォルダへ移動 |
| <kbd>Enter</kbd> | カーソル位置の実フォルダを右側ペインで開き、フォーカスをグリッド / 詳細一覧へ戻す |
| フォルダ名のクリック (マウス) | その実フォルダへ即時に移動する |
| 現在地のフォルダ名のクリック / タップ | メイン一覧がそのフォルダの通常の一覧を表示しているとき、一覧 (worker の同一場所の更新、カーソルと表示位置を保つ) とツリー (表示中の枝の非破壊の再照合) を更新する。ダブルクリックでは 1 回目だけが更新になり、2 回目は開閉。検索結果・ZIP / PDF の中・閲覧中・別の移動の保留中・モーダル中は更新せず、従来どおり focus と cursor だけを移す。▶ / ▼・矢印・Enter は更新しない。詳細は [folder-tree-refresh-plan.md](folder-tree-refresh-plan.md) §14 |
| フォルダ名のダブルクリック (マウス主ボタン) | 1 回目の位置と直前の離しからの時間で判定し、2 回目を押した瞬間に 1 回目の行への開閉を確定する。Windows で両端の実入力時刻が分かるときはその間隔を使い、描画処理の待ち時間は含めない。片方でも分からないときは従来の pass 時刻で測る。行がずれても対象は変えない。開閉の目標は 1 回目の表示状態の逆で、続く押下・離しでは移動を重ねず、開閉は 1 回だけ行う |
| タップ (タッチ) | 名前なら単クリックとしてその実フォルダへ移動し、▶ / ▼ なら通常の開閉を行う。ダブルタップによる名前の開閉は対象外 |
| グリッド側の <kbd>Esc</kbd> | フォルダツリー表示中、かつ検索バー・ダイアログ・フルスクリーンなどの優先処理がない場合、ツリー側へフォーカスを移す |

名前と ▶ / ▼ のマウス・タッチの主ボタン操作は入力列の順に認識し、同じ ROOT pass の描画側の適用点で、キー処理の後にその順序で適用する。ダブルクリックの実際の開閉もこの適用点で行い、▶ / ▼・矢印キーと共通の開閉処理を使う。1 回目の移動に伴うサイドカー復元中は、そのダブルクリックの続きによる開閉だけを受け付け、新しいクリックや ▶ / ▼ による操作は受け付けない。ほかのモーダル中も開閉しない。詳細は [folder-tree-refresh-plan.md](folder-tree-refresh-plan.md) §12.5 を参照。

★固定 (Snapshot Lock) 中はフォルダ間移動を禁止するため、フォルダツリーペイン全体を disabled とし、クリック / キー操作を受け付けない。
検索中の利用者によるペイン移動（クリック・Enter・ゲームパッド、カーソル移動後にペインを閉じる操作も含む）は、
成功採用時に検索を終了する。失敗・取消では検索結果と選択を残し、移動成功後の Esc は結果を復元しない。
履歴 Back は検索前の場所へ戻る。検索外の PaneNavigation と起動復元等の内部 scan は従来どおり。

## 製本 並べ替えダイアログ

製本の並べ替えダイアログ内の PageUp/PageDown/Home/End は、テキスト入力やリストボックス操作と同じフォーカスローカルな固定入力として扱う。グローバルショートカットではないため `KeyAction` には追加しない。カーソル表示と Space 選択は v1.7.0 初期版では持たず、キー操作はサムネイル一覧のスクロールだけを行う。

| キー | 動作 |
|---|---|
| <kbd>PageUp</kbd> / <kbd>PageDown</kbd> | サムネイル一覧を 1 画面弱、上 / 下へスクロール |
| <kbd>Home</kbd> / <kbd>End</kbd> | サムネイル一覧の先頭 / 末尾へスクロール。予約ナビゲーションとして固定扱い |

## フルスクリーン共通 (画像 / 動画とも)

| 入力 | 動作 |
|---|---|
| <kbd>Esc</kbd> | フルスクリーン解除。main／linked F12 でページ直接表示が有効な本を閉じるときは、**記録された選択元の内部一覧があれば最優先で戻り、現在読んでいる本の選択と一覧内の表示位置を復元**する。それがなければ既存の検索・閲覧履歴・コレクション等の専用帰路、または実親フォルダへ戻る。追加設定 `auto_fullscreen_image_folders` ON の画像のみ通常フォルダも既存の専用帰路／実親への退出に従う。ページ一覧設定では現在の本のページ一覧 (L2) へ戻る。独立ウィンドウの close はその窓だけを閉じ、main を変更しない。`handle_fullscreen_close_request` と既存 close continuation が配送する |
| <kbd>Enter</kbd> | (画像) フルスクリーン解除。Action: `FsClose`。グリッドで Enter / ダブルクリックで開く動作とトグル成立。一覧への戻り先と独立ウィンドウの close は Esc と同じ / (動画) 再生・一時停止トグル。Action: `VideoPlayPause` |
| <kbd>Space</kbd> | (画像) 選択 (チェック) トグル — スライドショー再生中なら停止 / (動画) 再生・一時停止トグル |
| <kbd>Backspace</kbd> | フルスクリーンを 1 段閉じてグリッドビューへ戻る。Action: `FsBackToList`。ZIP/PDF/変換アーカイブ内のページ、または追加設定 ON の画像のみ通常フォルダでは、そのコンテナ / フォルダのページ一覧 (L2) を表示。ページ直接表示時の Esc/Enter と異なり、選択元の内部一覧への帰還や親への退出は行わない |
| <kbd>Home</kbd> / <kbd>End</kbd> | フルスクリーン中の先頭 / 末尾の項目へ移動する。Action: `FsJumpFirst` / `FsJumpLast`。動画 native presenter 経路でも App 側へ転送する |
| <kbd>Ctrl</kbd>+<kbd>PageUp</kbd> / <kbd>PageDown</kbd> | 前 / 次の兄弟フォルダへ。タグ結果から開いた本では Ctrl+↑↓ と同じ結果順を使う。それ以外は同じ親の直下だけを対象にし、移動先に image-like があればフルスクリーンを維持して先頭 image-like を開く (ZIP / PDF / 変換アーカイブの本は「履歴と復元」の「移動」の値に従い、「続きから」なら保存位置を開く。§1.1053)。なければ一覧へ戻る。切り離した detached 窓 / always-new 窓では、メイン bundle との境界をまたがないため無効化し案内だけ出す |
| マウスホイール | 既定は前 / 次のファイル。通常のページ単位静止画では設定でページ内スクロールへ変更可能。縦/横連結モードでは連結方向へスクロール |
| マウス戻る / 進む / ホイールクリック | `Settings.ring_shortcuts.mouse_buttons_image` / `mouse_buttons_video` に従い、物理戻る / 進むボタンとホイールクリックを個別に割り当てる。画像フルスクリーンでは Home/End 相当の先頭 / 末尾移動、全画面ズームモードも候補に含む。ウィンドウ最小化は通常フルスクリーン / detached viewer / native video で利用でき、動画は最小化後も再生を継続する。画像 / 動画フルスクリーンのマウスボタンでも、ドライブ、お気に入り、本・コレクション、閲覧履歴、★一覧などの場所移動を選べる。動画の小 / 中 / 大シーク 6 操作は v3.7.0 で一旦候補・実行を抑止したが、次版の検証 build では利用者の明示指示により再公開する。保存済みの割り当ても同じ共有 resolver から実行する。presenter は自身の browser key 押下に伴う OS AppCommand を同じ押下として扱う ([次版計画 §9](next-version-mouse-seek-plan.md#9-browser-key-と-os-の-appcommand-の二重-18642026-11-25))。時間 debounce や scan 0 の一律破棄は行わない。保存値、キーボード、リング、マウスジェスチャ、ゲームパッド、左右タップのシークと通常ホイールの音量調整は従来どおり。新規環境と既定リセットは戻る / 進むがフォルダ履歴、ホイールクリックは未割り当て。従来どおりを選んだ既存環境は戻る / 進むのみ Ctrl+↑ / Ctrl+↓ 相当。ホイールクリックは 500ms 以内かつドラッグしきい値以下の短クリックだけ発火し、中ボタンドラッグズームとは分離する。全画面ズームモードへ割り当てた場合、Z キー長押し時の照準表示はスキップして現在のカーソル位置でズーム状態へ入る |
| マウス左クリック | (画像、既定) 未操作の表示では即座にページめくり。LTR では右半分クリックで次 / 左半分クリックで前、RTL では左右反転。利用者の移動・拡大・縮小・回転後は送らない。「読み始め」の自動配置だけでは停止しない。操作カスタマイズ → 動きの設定 → 左クリックと動画のホイールの「閲覧中の左クリック」で「クリックでは送らず、ダブルクリックで閉じる」を選ぶと、単クリックでは送らず、未操作の表示のダブルクリックで右クリック短押しの閉じる・Esc と同じ経路へ戻る。このモードでは、キャンバスへフォーカスを戻すクリックもダブルクリックに数える。フォーカス復帰の抑制中は、クリックを数えても HUD「…」を閉じる単クリックや 3D の Ctrl+クリックによる焦点指定は行わない。拡大・移動・回転した表示のダブルクリックはまず表示を戻す。連結読み・3D (Ctrl+クリック以外) も同じ規則。HUD・メニュー・ナビゲーター・サイドパネル・シークパネルの操作では閉じない。動画・編集・分析・360 度表示とタッチのタップは変わらない / (動画) 再生・一時停止トグル (環境設定 → 動画で OFF にできる。既定 ON) |
| マウス左ダブルクリック | ページ単位の通常画像表示では、利用者が動かした表示を fit・中央・回転なしへ戻し、そのクリックでは送らない。未操作の表示では既定のページ送りモードなら2回分のページ送り、ダブルクリックで閉じるモードなら閲覧を閉じる。クリック / ダブルクリックとも固定入力で keymap 対象外。2026-11-15 の利用者決定 (§1.745) で、パン・縮小後も単クリックを止める仕様へ変更。動画・連結読み・Z ズーム・比較などの専用操作は維持 (新モードの連結読みでは変形がなければ閉じる) |
| マウス右クリック短押し | `Settings.ring_shortcuts.short_right_click_image` / `short_right_click_video` に従い、画像 / 動画別に右クリックメニュー表示（既定）/ フルスクリーンを閉じる / 何もしないを実行する。静止画フルスクリーンの表示中の左右パネル上では、クリックとして成立した短押しをパネルのメニューへ渡し、この設定の操作を実行しない。パネル上から始めたリング / マウスジェスチャと、右ドラッグ無効時の長押しは従来どおり。右ドラッグのリング方向・登録ジェスチャが発火した場合は短押し操作を実行しない。グリッドは従来どおりメニュー、編集モードは編集操作を優先する固定入力で、この設定の対象外 |
| <kbd>F1</kbd>〜<kbd>F5</kbd> / <kbd>F6</kbd> | 表示中アイテムへレーティング 1〜5 / 解除 |
| <kbd>Shift</kbd>+<kbd>F1</kbd>〜<kbd>F5</kbd> / <kbd>Shift</kbd>+<kbd>F6</kbd> | 現在のコンテナへレーティング 1〜5 / 解除 |
| <kbd>F11</kbd> | ウィンドウ内表示 ⇔ 全画面表示 を切り替え (右上 × の左のトグルボタンと同等)。Action: `FsToggleWindowMode`。静止画は egui 経路 (`toggle_still_window_mode` = 設定 flip のみ)、動画は native presenter 経路 (`toggle_video_window_mode` = presenter rebuild)。Windows native 動画ウィンドウにフォーカスがある場合も現在の keymap 割り当てで App 側へ転送し、S キーの動画タイル表示中もタイル状態を維持したまま切り替える。別ウィンドウ表示中は、真の fullscreen API ではなく装飾なしでモニター全体を覆う仮想フルスクリーンをトグルする。消しゴムモード中は無効化 |
| <kbd>F12</kbd> | 画像・動画・音声ビューアの別ウィンドウモード ON/OFF を切り替える。Global action として keymap 対象。native 動画ウィンドウにフォーカスがある場合も App 側へ転送する。静止画のフルスクリーン編集モード中、IME 変換中、ダイアログ操作中は発火させない。設定「画像/動画を別ウィンドウで開く」が ON の間は、静止画 / ZIP画像 / PDFページでの F12 切替は無効化し、動画 / 音声表示中だけ現在のメディアをメイン / detached へ一時 migration する。F11 のウィンドウ内表示 / 全画面表示の選択は F12 とは独立して保持し、F12 OFF 時は直前の F11 状態へ戻る |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | (画像) 現在ページを追加先の本へ追加 / (動画) 現在の再生フレームを画像として追加先の本へ追加 |

閲覧中の左クリックは任意のコマンドを割り当てる操作ではなく、マウスの固定入力を二つの方式から選ぶ設定なので、`KeyAction` は追加しない。

「画像/動画を別ウィンドウで開く」設定で開いた always-new 窓では、消しゴム・隠蔽加工・テキスト注釈・切り取り・補正レイヤー・マスクスロット適用/削除などの編集系ショートカットを無効化する。通常 F12 の linked 別ウィンドウでは従来どおり有効。全体の色調補正、ポストフィルタ、パノラマ、分析などの表示系操作は連動なし窓でも有効。

静止画パネルの短押し所有は、左クリックと共通のサイドパネル矩形・ナビゲータ除外・Depth パネルの
判定を使う。短押しを確定した release ごとに egui のクリック判定を保持し、release の位置で照合する。
右情報パネルの可視性は、描画と同じ有効ロックを反映した `FullscreenInfoPanelState::visible` を
ホイールとクリックで共有する。ロックだけで表示しているパネル上の左クリックもページを送らない。
左右のパネルの固定 (鍵ボタン) は、右と同じくパネル見出しのボタンだけで切り替え、`KeyAction` は置かない
(§1.1148)。固定中の左パネルの上のホイールとクリックも右と同じく画像へ渡さない。
egui のクリック距離または時間の上限を超え、リング等ではまだ ShortTap になる入力は、設定した
短押し操作を実行する。画像上の左クリックでパネルの context menu を閉じると同時にページが送られ得る
既存の動作は変更しない。native 動画 presenter の右クリックも変更しない。

## フルスクリーン編集モード共通 (静止画)

消しゴム / 隠蔽加工 / 切り取り / テキスト注釈 / 補正レイヤーでは、ツール固有の描画・選択・ハンドル操作中でも、以下の閲覧操作を共通で使えるようにする。パネル上で開始した操作はパネル UI を優先し、画像上で開始した Space パンや中ボタンズームは途中でパネル上を横切っても継続する。

| 入力 | 動作 |
|---|---|
| <kbd>Space</kbd>+左ドラッグ | 一時パン。進行中の描画 / 図形 / crop / 注釈ドラッグは途中でパンへ切り替えず、現在の操作を完結させる |
| <kbd>Ctrl</kbd>+<kbd>Space</kbd>+左右ドラッグ | 押した位置を中心に右で拡大・左で縮小。描画・選択等のドラッグ中は開始しない |
| マウスホイール | 画像上ではズーム。スクロール可能なツールパネル上ではパネルスクロールを優先 |
| <kbd>Ctrl</kbd>+マウスホイール | ズーム。ツールパネル上でも同じ |
| ホイール押し込み+上下ドラッグ | 中ボタンドラッグズーム。パネル上で開始した場合は無視 |
| 元画像表示の割り当て (既定: 右 <kbd>Ctrl</kbd>) を押しっぱなし | 静止中は元画像表示。補正 / AI / 消しゴム / 補正レイヤー / 隠蔽 / 注釈を一時的に外す。ナビゲーションシーケンス進行中は前の表示単位の holdover が画面を所有して現ページが出ていないため、元画像ホールドを適用しない。Action: `FsOriginalPreviewHold`。補正レイヤーの <kbd>Ctrl</kbd>+<kbd>Shift</kbd> は選択レイヤーバイパス表示を優先 |

## ゲームパッド操作

ゲームパッドの固定ボタンは既定動作を使う。X+方向リングには画面で使える押下操作を割り当てられ、
削除・評価・チェック・エクスポートも選べる。マウス3ボタンとX+方向は操作カスタマイズの
「操作から探す」「入力から決める」で変更するが、
`keymap.ini` では扱わない。画像・動画フルスクリーンのリングには、キーボード側の
`FsToggleWindowMode` と同じウィンドウ / 全画面切替、<kbd>F12</kbd> 相当の別ウィンドウ ON/OFF、
ウィンドウ最小化も割り当てられる。

detached viewer とメイングリッドが同時に表示される場合、ゲームパッド全体と
<kbd>X</kbd> リングの現在コンテキストは OS の前面ウィンドウを優先して決める。
前面 HWND を一時的に確定できない場合だけ、最後にゲームパッドまたは割り当て済み
マウスボタンを操作した面へ追従する。マウス戻る / 進む / ホイールクリックはイベントを
受け取った面を発火面として固定し、メイングリッドからの操作が detached viewer の項目へ
誤って適用されないようにする。<kbd>X</kbd> の値ピッカーも発火面だけに表示する。中ボタンの
短クリック判定は開始面を保持し、同時表示中の別面に入力がないフレームで取り消さない。
これらは `KeyAction` ではなく固定入力レイヤーの責務である。

gilrs のゲームパッド入力は HWND / viewport へ配送されないグローバル入力なので、mIV 内の
文字入力面を排他的に選ばない。root viewport、操作対象 viewer viewport、独自 egui Context を持つ
native video / music overlay の `wants_keyboard_input` のいずれかが active なら、固定ゲームパッド
操作全体を止める。native overlay の状態は presenter から既存 output event bus の latest-value
snapshot として一方向 publish し、App から presenter Context を直接参照しない。

| 入力 | 動作 |
|---|---|
| 方向パッド / 左スティック | グリッドでは選択移動。詳細一覧では上下が 1 行移動、左右が表示行数ぶん前後にスキップ。画像ではページ送り。縦連結では上下がスクロール、左右がページ送り。横連結では左右がスクロール、上下がページ送り。左スティックは連結方向を連続スクロール。動画では左右がシーク / タイルカーソル移動、上下が前後ファイル移動 |
| <kbd>A</kbd> / <kbd>B</kbd> | 決定・開く・再生 / 戻る・閉じる。グリッドでの <kbd>B</kbd> は <kbd>Backspace</kbd> / <kbd>Alt</kbd>+<kbd>↑</kbd> と同じ親移動で、ドライブルートではドライブ一覧へ戻る |
| <kbd>LB</kbd> / <kbd>RB</kbd> | Ctrl+↑ / Ctrl+↓ と同じ前 / 次フォルダ移動 |
| <kbd>LT</kbd> / <kbd>RT</kbd> | グリッドでは連続スクロール、画像ではズームアウト / ズームイン、動画では連続シーク |
| 右スティック上下 | 画像フルスクリーンのズーム。LT/RT より速め |
| <kbd>Select</kbd> | グリッドでは場所リストを開き、ドライブ一覧 / 閲覧履歴 / 本棚フォルダ / 既知フォルダ / ドライブを上下で選んで <kbd>A</kbd> で移動する。画像フルスクリーンの通常本では見開きモードを巡回切り替え (単ページ / 見開き 左→右 / 左→右(表紙あり) / 右→左 / 右→左(表紙あり))。構成本では単ページと構成の方向・表紙に一致する見開き、抽出一覧では単ページと一時見開きを切り替える。動画フルスクリーンではブックマーク / チャプター / ピンの一覧を開き、上下で選んで <kbd>A</kbd> で移動する |
| <kbd>X</kbd>+方向パッド / 左スティック | リングショートカット。<kbd>X</kbd> を押しながら方向を選び、<kbd>X</kbd> を離すと現在コンテキスト (グリッド / 画像フルスクリーン / 動画フルスクリーン) のスロットに設定された一発アクションを実行する。左スティックは軽く触れた程度では方向確定せず無方向扱い。方向なしで離すと専用ピッカーパネルを開き、方向で行選択/値変更、<kbd>A</kbd> で一覧を開くか一覧項目を選択、<kbd>X</kbd> / <kbd>B</kbd> で確定して閉じる。<kbd>B</kbd> でリング選択もキャンセルできる。<kbd>X</kbd> リング中とピッカー表示中の方向入力は通常ナビゲーションへ流さない |
| <kbd>Y</kbd> | グリッドではフォルダツリーペインを開閉する。表示時は現在フォルダへツリーカーソルを移す。非表示にする時、ツリーカーソルが別フォルダへ動いていれば <kbd>A</kbd>/<kbd>Enter</kbd> 相当でそのフォルダへ移動してグリッドへ戻る (動いていなければ単に閉じる)。動画では S キー相当。画像では Y+左右で Ctrl+左右相当の見開き 1 ページずらし、Y+上下で Home/End 相当の先頭 / 末尾移動 |
| フォルダツリー表示中の方向パッド / 左スティック / <kbd>A</kbd> | ツリーカーソルを上下左右に移動し、<kbd>A</kbd> で選択フォルダを開く。決定後はツリーを自動で閉じ、グリッドへ戻る |
| <kbd>Y</kbd>+方向パッド左右 (動画) | J / K キーと同じ前 / 次のチャプター・ブックマーク・ピン移動 |
| <kbd>Start</kbd> | お気に入り／スマートフォルダ一覧を開く。左右でタブを切り替え、上下で選んで <kbd>A</kbd> で移動する。現在スマートフォルダを表示中ならそのタブから開き、件数が多い場合はスクロールバーで続きが分かる |

## キーによる段階ズーム（§1.470）

`FsZoomIn`（画像を拡大する）/ `FsZoomOut`（画像を縮小する）は `FsImage` / `Press`。
既定の拡大は `Period`（`.`）、`NumpadAdd`、縮小は `Comma`（`,`）、`NumpadSubtract`。
JIS / US とも隣り合う `,` / `.`（`<` / `>` のキー）を修飾なしで使う。テンキーの +/- も使える。
物理 KeySlot / Win32 VK が正本で、`Comma` は VK_OEM_COMMA（0xBC）、`Period` は VK_OEM_PERIOD（0xBE）。
2026-10-29 利用者の判断で `,` / `.` に変更（日本語配列で `;` と `-` が離れているため）。未出荷のため移行処理は追加しない。

利用者が `+` を割り当てる場合、JIS / US とも VK_OEM_PLUS（0xBB、`Semicolon`）の
Shift 押しを使う。修飾なしは JIS の `;` / US の `=`。表示専用の `display_name` は
`Shift+Semicolon` → `+`、`Ctrl+Shift+Semicolon` → `Ctrl++` とする。
settings.db / JSON の `settings_name` は既存の `Shift+;`（Ctrl 付きは `Ctrl+Shift+;`）を維持する。
chord 解析は既存の `Shift+;` / `Shift+Semicolon` に加え、表示形の `+` を受理する。
`Ctrl++` / `Alt++` / `Ctrl+Alt++` 等の末尾 `++` は、その修飾 + Shift + Semicolon として読む。
通常の `Ctrl+A` 等の区切りは維持し、編集欄の初期表示・「押して入力」の表示形も保存できる。
既定 chord 全件の表示往復に合わせ、右修飾キーの表示名（`右Ctrl` / `右Shift` / `右Alt`）も解析で受理する。
ini テンプレート / 参照ファイルの生成だけは、`;` / `#` を含む表記をコメント記号と衝突しない
KeySlot の別名へ置き換える。`+` / `;` を割り当てた場合は `Shift+Semicolon` / `Semicolon` と書き、旧 ini 取り込みでも
その別名を読む。現行キーでこの変換が必要なのは `Semicolon` だけで、`#` を出すキーはない。
修飾なしの JSON 保存表記も既存の `;` / `-` を維持する。表示形を入力しても保存・ini 出力表記は変えない。
修飾なし `Semicolon` の表示は従来の `;` を維持する。

1 回につき ×1.25 / ÷1.25。OS リピートを受け付け、同一フレームは各操作1回
（`SinglePerFrame`）へまとめる。マウス位置を使わず、画面の中央を基準にする。
書き先は既存 `fs_zoom_owner()` に従う。

| owner | 適用 |
| --- | --- |
| Image | `apply_touch_zoom_factor_about_pivot(factor, center, center)` で `fs_zoom` / `fs_pan`。`ZOOM_MIN`〜`ZOOM_MAX` と `set_fs_pan_from_input` の制約を共有。単ページ / 見開き / 縦横連結に適用 |
| Analysis | 同じ関数で `analysis_zoom` / `analysis_pan`。分析画像の表示中央を固定 |
| Panorama | `apply_panorama_touch_zoom` で FOV を変更 |
| ZoomMode | 照準中 / 確定中とも `adjust_fs_zoom_factor(±1.0)` で専用倍率だけを変更 |

Image / Analysis で変化したらそれぞれの倍率を `maybe_rerender_pdf` へ渡す。
上下限で変化しなければ何もしない。変化時だけ repaint を要求する。
Image / Analysis とも中心・pivot に同じ点（原点）を渡すと pan は倍率比で拡縮される。
ページ単位表示ではこれで表示中央が固定され、矩形の位置 / 寸法は計算に不要となる。
キー段では表示矩形・seek geometry を計算せず、root から配送された入力でも同じ結果となる。
設計の簡素化: キー段で完結させ、フレーム間 pending や専用の viewport 配送を増やさない。

連結読みの主軸位置は `fs_vertical_scroll` が所有するため、`fs_pan` だけを拡縮する現在の
キー / Ctrl+ホイール / ピンチでは表示中央がずれ得る。全ズーム入力に共通する既存課題として
今回の修正対象から外し、主軸位置・スクロール所有は変更しない。

動画 / 音声 / 音楽ビューでは consume しない。消しゴム / 隠蔽 / 切り取り / SNS 分割 /
テキスト注釈 / 補正レイヤーでは既存 `FsFitModeCycle` と同じ early return に従い実行しない。
比較表示は `FsFitModeCycle` と同様に通常キー段へ到達するので適用する。
ページ一覧中は実行可能集合に含めない。TextEdit / IME / modal / popup / 非アクティブ窓は
既存 helper の入力所有に従い、F12 / 複数窓も既存 viewer context の状態だけを変更する。
修飾キー長押しのルーペは Shift のレベルを別に読むため、`+` を割り当てた場合は押下中も既存の `Shift+S` 等と同様に反応する。

ヘルプと操作カスタマイズは全 Action の一覧から表示する。画像のリング・ジェスチャ・
マウスボタン・パッドX+方向にも割り当てられる。HUD / フィット popup のボタンは追加しない。
保存済み設定で新 Action の override がなければ既定が有効になる（`FsPageOverviewToggle` と同じ）。
他操作の保存済み割当を移動・削除せず、重複は既存の競合表示と handler の消費順に従う。
移行処理は追加しない。明示的な再割当 / `none` による解除は通常の置換規則を使う。

実機確認 (当時の既定 `;` / `-`。観測者: ClaudeCode、2026-10-29、利用者の許可を得て操作。`--data-dir` で隔離したデータ、
keyzoom-1470 の dev-runtime ビルド、JIS 配列): 1200×900 の PNG を画面に合わせた表示から開き、
スクリプトから送ったキーで画面の白枠の幅を測った。`;` 2 回で画面中央を軸に 1.25 倍ずつ拡大、`-` で 1 段縮小、
テンキーの + / - も同じ (1800 → 2250 → 1800 px)。テンキーの - 6 回で 471 px (0.8^6 倍) まで縮み、
下限は Ctrl+ホイールと同じ `ZOOM_MIN`。長押し・ZIP / PDF・見開き / 連結・編集モードと動画での非消費・
割り当て変更・US 配列は未確認。

## 画像 フルスクリーン

| キー | 動作 |
|---|---|
| <kbd>?</kbd> (既定) | 画像フルスクリーンで使えるショートカット一覧を表示する。Action: `HelpShowContextShortcuts`。keymap 化済み操作は現在読み込まれている割り当て済みのものを表示し、固定扱いのナビゲーションキーと、中央 / 左右タップ・2 本指ズーム / パンの「タッチ操作」は別枠で表示する |
| <kbd>I</kbd> / <kbd>Tab</kbd> | 左右パネルの表示モード (通常ホバー / クリック表示) を切り替える。Action: `FsToggleMetadata`。画像フルスクリーン、native 動画、egui 音楽ビューで共通。native 動画では effective chord を presenter から App へ転送する |
| <kbd>←</kbd> / <kbd>→</kbd> | 前 / 次のファイル (見開き中は前 / 次の見開き = 2 ページ送り)。左右の方向は環境設定で「ページ表示 / 読み方向に合わせる」（既定）または「シークバー方向に合わせる」を選べる。既定では1ページ表示も読み方向に従い、右→左では ← が次、→ が前になる。最後 / 最初の見開きでは、手動の前後移動ループがOFF、または折り返せる別の表示単位がない場合、1 回目の入力で境界案内を表示する。ループONで折り返せる場合は反対側の端へ移る |
| <kbd>↑</kbd> / <kbd>↓</kbd> | 既定は前 / 次のファイル。通常のページ単位の静止画では、環境設定でページ内の上下スクロールへ切り替えられる（端で停止し、ページを送らない）。縦連結では縦スクロール、横連結では前 / 次ファイル。スライドショー中も移動は再生を止めない |
| <kbd>Shift</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | 上下キーの設定によらず前 / 次ファイル。**ファイル名スタックのフラット読書中 (v2.0.0)** は「前 / 次のスタックの先頭画像へジャンプ」(= 今の投稿の残りをスキップ。`Shift+↑` はスタック途中なら現スタック先頭、先頭なら前スタック先頭)。端では no-op (次フォルダは <kbd>Ctrl</kbd>+<kbd>↓</kbd>)。スタックジャンプ部分の Action: `FsStackJumpPrev` / `FsStackJumpNext`。動画再生中は音量 (下表参照) |
| <kbd>K</kbd> / <kbd>J</kbd> | ページ内を指定の順（N 字 / Z 字）で次へ / 前へ。Action: `FsPageNScrollNext` / `FsPageNScrollPrev`。端で止まり、ページは送らない。4方向の `FsPageScrollUp/Down/Left/Right` は既定キーなしで任意割り当て可 |
| 既定キーなし (`FsPagePrev` / `FsPageNext`) | コマンド設定でキーを割り当てると、前 / 次のページへ移動する。矢印ナビゲーションは固定扱いのまま残しつつ、明示的にページ送りへ割り当てたい場合の Action |
| <kbd>Shift</kbd>+<kbd>←</kbd> / <kbd>→</kbd> | 現在の表示順で、環境設定の「ページジャンプ量」ぶん前 / 次へジャンプ。Action: `FsFixedJumpPrev` / `FsFixedJumpNext`。既定は全ページの 10%。固定ページ数にも切替可。見開き中は最低 2 ページ進む。左右の意味はページ表示の RTL で反転し、「カーソルキー左右の方向」の影響は受けない。動画は対象外 |
| <kbd>PageUp</kbd> / <kbd>PageDown</kbd> | 縦/横連結モードでは画面単位で連結方向へスクロール。通常のページ単位表示では、環境設定の「ページジャンプ量」ぶん前 / 次へジャンプする。Action: `FsFixedJumpPrevNoRtl` / `FsFixedJumpNextNoRtl`。こちらは PageUp/PageDown へ割り当てる用途のため RTL でも前 / 次の意味を反転しない。修飾なし矢印ナビゲーションは文脈依存の固定入力として残す一方、メタデータパネル・ページジャンプ・Home/End 先頭末尾移動など副作用が明確な操作は KeyAction 化して競合検出対象にする |
| <kbd>Ctrl</kbd>+<kbd>←</kbd> / <kbd>→</kbd> | 見開きの「1 ページずらし」(現在の表示ユニット先頭を軸に見開きを 1 ページぶんずらす。空白/欠落ページでの綴じずれ補正。端の no-op は保存しない)。適格な本では既定ONの全体記憶設定に従い、実際の内部アンカーのPageRefを`spread_shift.db`へ保存する。通常一覧と記憶OFFではセッション調整。`spread_db`のmodeは保存し直さない。Single / Split モードでは従来の前 / 次ページ移動。ページ表示が RTL なら左右の意味を反転し、「カーソルキー左右の方向」の影響は受けない。リング / マウス / パッド用の操作候補には、この左右版に加えて PageUp/PageDown と同じく RTL でも前 / 次を反転しない「前 / 次」版を用意する |
| <kbd>Ctrl</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | ツリー順で前 / 次のフォルダへ移動する。Action: `FsCtrlNavPrev` / `FsCtrlNavNext`。タグ結果から開いた本ではタグ結果順で前 / 次の本へ移る。結果の画像を直接見ているときは案内だけ。スマートフォルダでは Folder 内 DFS の端と root 直下の本から、一覧表示順の Folder/PDF/ZIP/変換書庫へ移る。独立 detached 静止画窓では main の検索・絞り込みを継承せず、窓自身の物理順で通常画像フォルダ / ZIP / CBZ / PDF へ移動する |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | 一覧の表示順で前 / 次の本を開く。Action: `FsListOrderPrev` / `FsListOrderNext` (`FsCommon` / Press / `EachPhysicalPress`)。最後に通常フォルダ / Everything / タグ結果一覧から本を開く操作を受け付けた時点の絞り込み・並べ替え順を使い、その一覧の中だけを移動する。Everything・Tag は同じ run の本で使用でき、成功採用で検索の帰路基準を移動先行へ揃える。サブフォルダへは降りない。全画面専用の受付・着地は維持する。使える範囲・停止条件は [一覧順ナビゲーション設計](list-order-book-navigation-plan.md) 参照 |
| <kbd>Ctrl</kbd>+<kbd>PageUp</kbd> / <kbd>PageDown</kbd> | 同じ親直下の前 / 次の兄弟フォルダへ移動する。Action: `FsSiblingPrev` / `FsSiblingNext`。タグ結果から開いた本では Ctrl+↑↓ と同じタグ結果順で前 / 次の本へ移る。結果の画像を直接見ているときは案内だけ。コレクション・スマートフォルダから開いた本では Ctrl+↑↓ と同じ由来順を使い、ZIP 内 DFS は飛ばす。CollectionRoot の直接画像・動画の全画面も同じ。独立 detached 静止画窓は Ctrl+↑↓ が Collection origin を使う場合は同じ順を使い、それ以外は窓自身の物理兄弟順を使う |
| <kbd>0</kbd> 〜 <kbd>7</kbd> | <kbd>1</kbd>〜<kbd>5</kbd>: ページ構成切替 (<kbd>1</kbd>: 単ページ / <kbd>2</kbd>: 見開き 左開き / <kbd>3</kbd>: 見開き 左開き+表紙単独 / <kbd>4</kbd>: 見開き 右開き / <kbd>5</kbd>: 見開き 右開き+表紙単独)。<kbd>6</kbd>: 連結方式をページ単位 → 縦連結 → 横連結で循環。<kbd>7</kbd>: 横方向 左→右 / 右→左を切替 (`FsReadingDirectionToggle`)。1ページ表示でも左右のクリック・タップ・パッドの前後が切り替わり、左右キーも既定では同じ向きになる。「シークバー方向に合わせる」を選んだ左右キーはシークバーに従う。<kbd>0</kbd>: ズーム/フィットをページ全体 → 横幅フィット → 縦幅フィット → 100%原寸 → 指定サイズで循環。余白カットは左パネルの表示トリムで設定する。見開き中は表紙あり/なしを保ったまま左開き / 右開きも連動して切り替える。ZIP の作品区切り表示上でも有効。ホバーバーの表示モード/フィットボタンからも切替可 |
| 既定キーなし (`FsTogglePageAfterCoverAlone` / `FsToggleLastPageAlone`) | 表紙あり見開きで、表紙の次 / 最終ページを白い相方付きで単独表示する本別設定を切り替える。全体設定に従う状態からは現在の実効値の反対を明示保存する。表紙なし見開き・単ページ・横長分割では値だけ変更し、表示には適用しない |

連結モード (縦連結 / 横連結) は画像 / ZIP 内画像 / PDF ページの通常閲覧用。360度パノラマ、分析、全画面ズーム、比較表示、消しゴム、隠蔽加工、テキスト注釈、補正レイヤーなどの編集・解析系モードはページ単位表示でのみ起動する。連結表示中にこれらのショートカットを押すと、`[機能名] ページ単位表示でのみ使用できます` と理由を画面表示する。
360 度パノラマ表示中は <kbd>E</kbd>、<kbd>Ctrl</kbd>+<kbd>G</kbd>、
<kbd>Ctrl</kbd>+<kbd>M</kbd>、<kbd>Ctrl</kbd>+<kbd>T</kbd> による画素編集モード入場を
共通の availability gate で抑止し、「360° ビュー中は画像編集モードを利用できません」と
理由を表示する。個々のキー分岐へ 360 判定を重複実装しない。
連結読みでは、連結方向と直交する矢印キー (縦連結の左右、横連結の上下) で前後へ移るとき、
途中の動画と音声を飛ばして次の静止画へ着地する。連結表示が静止画ページだけをつなぐため、
連結方向へスクロールして読むときの対象と揃える。ページ単位表示と、動画・音声を表示中の前後ファイル移動は変えない。
| <kbd>R</kbd> / <kbd>L</kbd> | 右 / 左 90° 回転 |
| <kbd>Z</kbd> (ホールド/短押し) | ZipPla 風 全画面ズームモード (v2.0.0)。**押している間**は OS カーソルを隠して画像全体を表示し、ズーム範囲の枠をマウスで移動・ホイールで枠サイズ (= 倍率) を変える。**離す**とカーソルを戻して枠の範囲を画面いっぱいに拡大し、以後マウス移動で表示範囲をパン (元画像範囲内のみ、余白なし)。**ズーム確定後のホイールは通常どおり前後ページ移動** (ZipPla 準拠)、倍率を変えたいときは <kbd>Ctrl</kbd>+ホイール。**もう一度 <kbd>Z</kbd> で元の表示へ戻る**。短押しでもその場でズーム。既定倍率は単ページ=cover (縦長で横幅目一杯) / 見開き=単ページ幅の約 1.2 倍。ズーム中は左右の補正/メタデータパネルを抑止し、パンは上下のホバー領域へ入る前に画像の上端・下端まで到達する (操作帯方式)。照準中もこの写像は変えない。PDF はズーム倍率で高解像度へ再レンダ、表示トリム中はトリム後範囲のみパン。前後ページへ移動してもズーム状態・倍率はセッション内で維持する。単ページ・見開きの通常閲覧で動作 (連結 / パノラマ / 動画 / 分析モードでは無効)。現行ルーペ (<kbd>M</kbd> / <kbd>Shift</kbd>) とは別物 |
| <kbd>Alt</kbd>+<kbd>N</kbd> | `FsNavigatorToggle`。ナビゲータの固定表示を切り替える。単ページ / 見開き / 比較表示 / 360 度パノラマで、縮小画像と現在の表示範囲を示す。左ドラッグは範囲指定ズーム（パノラマでは選択の高さを視野角にして中心を移動）、右ドラッグはパン、ダブルクリックはその位置を中央へ移動、ホイールはナビゲータ自体のサイズ変更。ヘッダーの四隅ボタンで配置を選ぶ。固定表示の状態・配置・サイズは保存する。全体可視時も表示し、画面が画像より広いときは枠を全体に保って画像を内側へ縮める。比較中は現在の Wipe / Diff / ピン表示と同じ全体合成を示す。連結読み・動画・編集 / 分析モードでは表示しない。ルーペとは用途が異なるため同時表示できる。既定 <kbd>Alt</kbd>+<kbd>N</kbd> は `FsImage` 文脈の既定 chord と衝突しない |
| ホイールクリックに全画面ズームモードを割り当て | 短クリックでズーム状態を ON/OFF する。Z キーの押下中照準表示は出さず、現在のカーソル位置でズーム状態へ入る。ズーム状態中は中ボタン押し込み + 上下ドラッグで倍率を変えられる |
| <kbd>Shift</kbd>+<kbd>Z</kbd> | 画像分析モード (旧 <kbd>Z</kbd>。Z を全画面ズームへ明け渡したため移動) |
| <kbd>S</kbd> | スライドショー 再生 / 停止。ホバーバーの ▶ / 一時停止ボタンも即時に開始 / 停止する。ページ送り間隔・連結読みスクロール設定・末尾動作は上部の「…」→「スライドショー」または環境設定で変更する。動画はスキップして継続。縦/横連結読み中は待機時間ごとに設定割合だけ短時間スクロールし、終端で通常の末尾動作へ合流する。フォルダ内移動 (矢印 / ホイール / クリック / Home / End) では止まらず、Ctrl+↑↓ のフォルダ移動・S・Space・Esc で止まる |
| <kbd>Shift</kbd>+<kbd>S</kbd> | `FsSeekStripToggle`。下部のサムネイル列を表示 / 非表示にする。フィルム状ボタンと上下ドラッグも同じ `still_seek_strip_visible` を切り替える |
| <kbd>M</kbd> | ルーペ トグル。360 度パノラマモード中とテキスト注釈モード中は表示しない。テキスト注釈モードに入ってもトグル状態は保持する |
| <kbd>G</kbd> | ピクセルグリッド表示 ON/OFF (ユーザーズームが等倍より拡大中、かつ高倍率時のみ画像ピクセル境界を表示) |
| <kbd>B</kbd> | `FsBookBookmark`。本として開いている画像フォルダ / 製本 / ZIP / PDF / 対応アーカイブの現在基準ページへブックマークを追加する。同じページは重複登録しない。本ではない単独画像では無効。編集サブモード中は筆ツール等の既存 `B` 操作を優先する |
| <kbd>Shift</kbd>+<kbd>B</kbd> | `FsBgCycle`。透過背景色サイクル (黒 → 白 → 市松)。AI アップスケール時は黒 ↔ 白の 2 段 (市松は出力に焼き込まれるため不可) + 背景変更時に `clear_adjustment_caches` を呼び背景別 `(idx,bg)` 結果を表示し直す (idx キーの派生キャッシュ取り違えによる固着防止)。透過 (alpha) の無い画像では無効化してトースト案内 |
| <kbd>E</kbd> | 消しゴムモード開始 / 確定 |
| <kbd>Ctrl</kbd>+<kbd>G</kbd> | 補正レイヤーモードを開始する。Action: `FsLocalAdjustMode`。画像フルスクリーンの操作カスタマイズ対象。モード終了は <kbd>Esc</kbd> |
| <kbd>Ctrl</kbd>+<kbd>1</kbd>〜<kbd>9</kbd> / <kbd>Ctrl</kbd>+<kbd>0</kbd> | 画像補正保存スロット 1〜10 を現在ページ (見開きでは表示中の 2 ページ、§1.959) の個別設定として読み込む。Action: `FsAdjustSlot1..10`。通常数字とテンキー数字の両方を既定割り当てにする |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>1</kbd>〜<kbd>9</kbd> / <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>0</kbd> | 画像補正保存スロット 1〜10 を**その場所の標準**へ読み込み、ページ個別設定 (見開きでは表示中の 2 ページ、§1.959) を解除する。「このお気に入り用に標準を分ける」が ON のお気に入り配下ならそのお気に入り標準、それ以外は共通の標準を更新する。Action: `FsAdjustSlotDefault1..10`。通常数字とテンキー数字の両方を既定割り当てにする |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>-</kbd> | 共通の標準の内容を、この場所のお気に入り標準へ複製する。書き込み先が共通の標準のときは no-op + トースト。Action: `FsAdjustCopyGlobalDefaultToFavorite`。上段の `-` とテンキーの `-` の両方を既定割り当てにする (JIS 配列の上段 `-` は実機確認が必要) |
| <kbd>Ctrl</kbd>+<kbd>M</kbd> | 隠蔽加工モード開始 / 終了 |
| <kbd>F7</kbd> / <kbd>F8</kbd> | 消しゴムマスクスロット 1 / 2 を現在ページに即適用 |
| <kbd>F9</kbd> / <kbd>F10</kbd> | 隠蔽マスクスロット 1 / 2 を現在ページに即適用 |
| <kbd>Shift</kbd>+<kbd>F7</kbd> / <kbd>Shift</kbd>+<kbd>F8</kbd> | 現在ページの消しゴムマスクを削除 |
| <kbd>Shift</kbd>+<kbd>F9</kbd> / <kbd>Shift</kbd>+<kbd>F10</kbd> | 現在ページの隠蔽マスクを削除 |
| <kbd>Ctrl</kbd>+<kbd>E</kbd> | 現在の表示結果を別ファイルへエクスポート |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd> | 画像パイプラインのデバッグ出力 (`%APPDATA%\mimageviewer\debug-pipeline\...` に段階別 PNG と manifest を保存) |
| <kbd>P</kbd> | 現在表示中アイテムを現在のコンテナの代表サムネに固定 / 解除 |
| <kbd>X</kbd> | 現在表示中を比較スロットへピン留め / 同じ画像なら解除 |
| <kbd>C</kbd> | 比較スロットのピン画像と現在画像をトグル表示 |
| <kbd>Shift</kbd>+<kbd>C</kbd> | Wipe 比較を ON/OFF (左=ピン、右=現在) |
| <kbd>Ctrl</kbd> (Wipe 境界を左ドラッグ中) | 押している間だけ境界線を隠す。ドラッグを継続したまま見え方を一時的に変える修飾であり、単独のキー操作ではないため keymap 対象外の固定入力とする。フルスクリーン viewport の stale な modifier event を避け、ドラッグ中の各フレームで OS の押下状態を読む |
| <kbd>Alt</kbd>+<kbd>C</kbd> | 差分比較を ON/OFF (RGB チャンネルごとの差分を色付きで強調表示) |
| <kbd>U</kbd> / <kbd>Shift</kbd>+<kbd>U</kbd> / <kbd>Alt</kbd>+<kbd>U</kbd> | AI モデル 次 / 前 / リセット。見開きでは表示中の 2 ページに同じ変更を書く (§1.959)。標準キーなしの `FsAiModelAuto` / `FsAiModelRealEsrganX4Plus` / `FsAiModelRealEsrganAnime6B` / `FsAiModelRealCugan4x` / `FsAiModelNmkdSiax4x` / `FsAiModelRealEsrGeneralV3` にキーを割り当てると、任意の AI モデルへ直接切り替えられる |
| <kbd>T</kbd> / <kbd>Shift</kbd>+<kbd>T</kbd> / <kbd>Alt</kbd>+<kbd>T</kbd> | ポストフィルタ 次 / 前 / 標準 (リセット)。標準キーなしの `FsPostFilterUpscaleSharp` / `FsPostFilterUpscaleAnime` / `FsPostFilterUpscalePixelArt` など `FsPostFilter...` 系 Action にキーを割り当てると、任意のポストフィルタへ直接切り替えられる |
| <kbd>V</kbd> | 360 度パノラマモード トグル (360 候補画像のみ) |
| <kbd>Ctrl</kbd>+<kbd>S</kbd> | 現在画像 / アニメーション現在フレーム / ZIP 内画像 / PDF ページをキャプチャ保存フォルダへ保存 |

### 押している間だけの操作

| 既定キー | Action | 動作 |
|---|---|---|
| <kbd>Shift</kbd> | `FsLoupeHold` | 押している間だけルーペを表示する。360 度パノラマモード中とテキスト注釈モード中は表示しない |
| <kbd>Alt</kbd> | `FsNavigatorHold` | 固定表示が OFF でも、押している間だけナビゲータを表示する。ナビゲータ上でドラッグを始めた後は、修飾キーを離してもドラッグ終了まで表示を保つ |
| 右 <kbd>Ctrl</kbd> | `FsOriginalPreviewHold` | 静止中に押している間だけ、補正 / AI / 消しゴム / 補正レイヤー / 隠蔽 / 注釈を外した元画像を表示する。ナビゲーションシーケンス進行中は適用しない |

3 操作とも同じ `ModifierHold` の仕組みを使い、操作カスタマイズで修飾キーを変更または割り当て解除できる。
`Ctrl` / `Shift` / `Alt` は左右どちら側でも成立し、`RightCtrl` / `RightShift` /
`RightAlt` は Windows では右側だけで成立する。左右を区別できない環境では、右側限定の指定も
対応する左右不問の修飾キー判定へ縮退する。左側限定は用意しない。

U / N / T、<kbd>Ctrl</kbd>+数字、<kbd>Ctrl</kbd>+<kbd>Alt</kbd>+数字、
<kbd>Ctrl</kbd>+<kbd>Backspace</kbd> の補正系操作は、ページ単位表示だけでなく縦・横の連結読みでも
利用できる。対象ページはシークバーが示す現在ページを基準に、各操作の既存の対象解決規則で
決まる。消しゴム、補正レイヤー、隠蔽加工、切り取り、テキスト注釈、エクスポートなどの
加工機能は引き続きページ単位表示に限定する。
連結表示中に加工・解析・全画面ズーム・比較表示・エクスポートのショートカットを押した場合は、無言で抑止せず、機能名とページ単位表示への切替が必要な理由を画面表示する。通知は単一の no-op 表示を更新するため、キーリピートでもキューには蓄積しない。

## 消しゴムモード

結果プレビューは `ErasePreviewHold`（Erase / KeyHold、既定 Tab）と目のボタンを OR で合成し、
既存の false → true 遷移で保存なし補完を 1 回だけ投入する。両方押しても再投入せず、両方離すと終了する。
キーの保持判定はパネル描画の外、キャンバスのドラッグ解放処理より前に行う。
多角形確定・取消・ツール切替が描画状態を消す前にも、共通 helper で拒否だけを先に確定する。
通常の保持開始はキャンバス側に残し、同時押下の描画を優先する。
入力の受付は `focused_key_state_permit` / keymap の TextEdit・IME・modal・非アクティブ窓の入力所有に従う。
legacy keymap helper は Modal を呼出元で止める契約なので、このキャンバス側のキー受付も
cached `KeyboardOwner::Modal` では保持・解放を観測しない。
筆・囲み・多角形・線・図形作成・ハンドル編集の進行中に押したキーは保持受付を拒否し、
描画終了後も押したままなら開始しない。Shift 等の修飾変更や入力所有の喪失を解放とみなさず、
permit のあるフレームで割当キー自体の解放を確認してから押し直す。キーを押すのと同時に描き始めた場合も描画を優先する。
プレビュー中は新しい描画・選択・図形操作を始められない。Space パンと Ctrl+Space の左右ドラッグズームは使える。
プレビュー中に押し始めた左ボタンでは、プレビューを解除しても描画を始めず、一度離して押し直す。
保持受付は Released / Held / BlockedUntilRelease の一つの状態とし、入場・退出で初期化する。
設計の簡素化: キーとボタンに別々の補完要求や worker を設けず、既存のプレビュー遷移を共用する。
目のボタンの hover、`?` ヘルプ、操作カスタマイズは実割り当てを表示する。
保持受付・目のボタンとの合成・キャンバス入力の抑止は隠蔽加工と `edit_preview` helper を共用する。

| 入力 | 動作 |
|---|---|
| <kbd>?</kbd> (既定) | 消しゴムモードで使えるショートカット一覧を表示する。Action: `HelpShowContextShortcuts`。keymap 化済み操作は現在読み込まれている割り当て済みのものを表示し、固定扱いの操作は別枠で表示する |
| <kbd>E</kbd> / <kbd>Esc</kbd> | 補完を実行して終了。選択中オブジェクトがあるときの <kbd>Esc</kbd> はまず選択解除 |
| <kbd>S</kbd> / <kbd>B</kbd> / <kbd>K</kbd> / <kbd>L</kbd> / <kbd>P</kbd> / <kbd>I</kbd> / <kbd>V</kbd> / <kbd>H</kbd> / <kbd>R</kbd> / <kbd>O</kbd> | 選択 / 筆 / バケツ / 囲み / 多角形 / 直線 / 縦線 / 横線 / 矩形 / 楕円ツール |
| <kbd>D</kbd> / <kbd>F</kbd> | 描画 / 消去モード切替 |
| <kbd>Space</kbd>+左ドラッグ | 一時パン |
| <kbd>Tab</kbd>（押している間） | 消しゴム適用後の結果プレビュー。Action: `ErasePreviewHold`。操作カスタマイズで変更・解除できる。描画ドラッグ中の押下は無効なので、終了後に押し直す |
| <kbd>Ctrl</kbd>+マウスホイール | ズーム。ツールパネル上でも同じ |
| マウスホイール | 画像上ではズーム。ツールパネル上ではパネルスクロール |
| 矢印 / <kbd>Ctrl</kbd>+矢印 | マスクまたは選択オブジェクトを 1px / 10px 移動 |
| <kbd>[</kbd> / <kbd>]</kbd>, <kbd>Ctrl</kbd>+<kbd>[</kbd> / <kbd>]</kbd> | マスクまたは選択オブジェクトを ±0.1° / ±1° 回転 |
| <kbd>Enter</kbd> | 多角形マスクの頂点列を確定。Action: `EraseConfirmPolygon` |
| <kbd>Shift</kbd>+ハンドル | 端点角度・回転角をスナップ、矩形/楕円の角リサイズを等比化 |
| <kbd>Alt</kbd>+ハンドル | 矩形/楕円を中心固定でリサイズ |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> | マスク編集 Undo |
| <kbd>Ctrl</kbd>+<kbd>Y</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> | マスク編集 Redo |
| <kbd>Del</kbd> | 選択中オブジェクトを削除 |

## 隠蔽加工モード

`ConcealPreviewHold`（Conceal / KeyHold、既定 Tab、変更・解除可）と目のボタンで結果をプレビューする。
消しゴムと同じ共通 helper を使い、描画中の押下を実際に離すまで拒否し、同時押下は描画を優先する。
プレビュー中の描画・選択・図形操作を止め、その間に押した左ボタンは離すまで描画へ渡さない。
Space パン／Ctrl+Space ズーム、TextEdit・IME・modal・非アクティブ窓の入力所有も消しゴムと同じ。
キー受付は所有 viewport のキャンバス解放処理より前、合成はパネルで行う。
キーによる描画終端・ツール切替の前には、消しゴムと同じく描画中の拒否だけを先に確定する。
`sync_conceal_preview_before_pipeline` は受付済みの保持と既存の目ボタン判定を合成してから
画像 pipeline へ渡す（消しゴム同様、canvas／panel で更新したキー状態は次の pipeline 解決で使う）。
隠蔽の描画・選択・ハンドル操作がポインタを所有している間は、目の矩形を通過しても
先読みを開始しない。既存の操作状態で判定し、多角形の次の点を待つ状態は含めない。
キーとパネルのツール切替は共通処理で旧ツールの途中状態を終える。退出・ページ切替と同じく、
描画済みの筆跡・図形の変形は残し、未確定の線・図形・投げ縄・多角形は破棄する。
ROOT のキー所有を子 viewport に流用せず、viewport 配送は変更しない。
切替ではマスク・設定・世代・cache を失効させず、既存の合成済み結果を再利用する。
設計の簡素化: 専用の処理要求や worker は追加せず、既存の目ボタンと表示経路を共用する。


| 入力 | 動作 |
|---|---|
| <kbd>?</kbd> (既定) | 隠蔽加工モードで使えるショートカット一覧を表示する。Action: `HelpShowContextShortcuts`。keymap 化済み操作は現在読み込まれている割り当て済みのものを表示し、固定扱いの操作は別枠で表示する |
| <kbd>Ctrl</kbd>+<kbd>M</kbd> | 隠蔽加工モード終了 |
| <kbd>Tab</kbd>（押している間） | 隠蔽加工後の結果プレビュー。Action: `ConcealPreviewHold`。操作カスタマイズで変更・解除できる。描画ドラッグ中は受け付けず、終了後に押し直す |
| <kbd>Esc</kbd> | 選択中オブジェクトがあるときは選択解除、なければ隠蔽加工モード終了 |
| <kbd>T</kbd> | 隠蔽タイプを順に切替 |
| <kbd>G</kbd> | ピクセルグリッド表示 ON/OFF (ユーザーズームが等倍より拡大中、かつ高倍率時のみ画像ピクセル境界を表示) |
| <kbd>1</kbd>〜<kbd>4</kbd> | プリセット 1〜4 を呼び出し |
| <kbd>D</kbd> / <kbd>F</kbd> | 描画 / 消去モード切替 |
| <kbd>S</kbd> | 選択ツール |
| <kbd>B</kbd> | 筆ツール |
| <kbd>K</kbd> | バケツツール |
| <kbd>L</kbd> | 囲みツール |
| <kbd>P</kbd> | 多角形ツール |
| <kbd>I</kbd> | 直線ツール |
| <kbd>V</kbd> | 縦線ツール |
| <kbd>H</kbd> | 横線ツール |
| <kbd>R</kbd> | 矩形ツール |
| <kbd>O</kbd> | 楕円ツール |
| <kbd>Space</kbd>+左ドラッグ | 一時パン |
| <kbd>Ctrl</kbd>+マウスホイール | ズーム。ツールパネル上でも同じ |
| マウスホイール | 画像上ではズーム。ツールパネル上ではパネルスクロール |
| 矢印 / <kbd>Ctrl</kbd>+矢印 | 選択オブジェクト、またはオブジェクト全体を 1px / 10px 移動 |
| <kbd>Shift</kbd>+ハンドル | 端点角度・回転角をスナップ、矩形/楕円の角リサイズを等比化 |
| <kbd>Alt</kbd>+ハンドル | 矩形/楕円を中心固定でリサイズ |
| <kbd>Enter</kbd> | 多角形マスクの頂点列を確定。Action: `ConcealConfirmPolygon` |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> | マスク編集 Undo |
| <kbd>Ctrl</kbd>+<kbd>Y</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> | マスク編集 Redo |
| <kbd>Del</kbd> | 選択中オブジェクトを削除 |

## 補正レイヤーモード

| 入力 | 動作 |
|---|---|
| <kbd>?</kbd> (既定) | 補正レイヤーモードで使えるショートカット一覧を表示する。Action: `HelpShowContextShortcuts`。keymap 化済み操作は現在読み込まれている割り当て済みのものを表示し、固定扱いの操作は別枠で表示する |
| <kbd>Q</kbd> | 補正レイヤー直前の元画像表示 ON/OFF |
| <kbd>W</kbd> | 選択中レイヤーのマスク表示 ON/OFF |
| <kbd>D</kbd> / <kbd>F</kbd> | 手動マスクの描画 / 消去モード切替 |
| <kbd>B</kbd> / <kbd>K</kbd> / <kbd>A</kbd> / <kbd>G</kbd> | 筆 / バケツ / 境界筆 / すき間塗りツール |
| <kbd>L</kbd> / <kbd>P</kbd> | 囲み / 多角形ツール |
| <kbd>S</kbd> | 選択ツール |
| <kbd>I</kbd> / <kbd>V</kbd> / <kbd>H</kbd> | 直線 / 縦線 / 横線ツール |
| <kbd>R</kbd> / <kbd>O</kbd> | 矩形 / 楕円ツール |
| <kbd>Space</kbd>+左ドラッグ | 一時パン |
| <kbd>Esc</kbd> | 編集中の図形操作を解除。解除対象がなければ補正レイヤーモード終了 |
| <kbd>Enter</kbd> | 多角形マスクの頂点列を確定。Action: `LaConfirmPolygon` |
| <kbd>Del</kbd> | 選択中の図形マスクを削除。Action: `LaDeleteShape` |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> | 多角形入力中は頂点を戻す。それ以外は補正レイヤー操作を Undo |
| <kbd>Ctrl</kbd>+<kbd>Y</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> | 補正レイヤー操作を Redo |
| 矢印 / <kbd>Ctrl</kbd>+矢印 | 選択中の図形マスクを 1px / 10px 移動 |
| <kbd>[</kbd> / <kbd>]</kbd>, <kbd>Ctrl</kbd>+<kbd>[</kbd> / <kbd>]</kbd> | 選択中の図形マスクを ±0.1° / ±1° 回転 |
| <kbd>Shift</kbd>+ハンドル | 端点角度・回転角をスナップ、矩形/楕円の角リサイズを等比化 |
| <kbd>Alt</kbd>+ハンドル | 矩形/楕円を中心固定でリサイズ |
| <kbd>Ctrl</kbd>+マウスホイール | ズーム。ツールパネル上でも同じ |
| マウスホイール | 画像上ではズーム。ツールパネル上ではパネルスクロール |

## 切り取りモード

| 入力 | 動作 |
|---|---|
| <kbd>?</kbd> (既定) | 切り取りモードで使えるショートカット一覧を表示する。Action: `HelpShowContextShortcuts`。keymap 化済み操作は現在読み込まれている割り当て済みのものを表示し、固定扱いの操作は別枠で表示する |
| <kbd>Ctrl</kbd>+<kbd>E</kbd> | ドラッグ中も現在の切り取り範囲を先に確定・保存し、現在の表示結果を別ファイルへエクスポートする。Action: `CropExecute` |
| <kbd>Esc</kbd> | 数値欄の入力中は未確定の文字入力だけを取り消し、反映済みの数値とモードは維持する。ドラッグ中は開始前の切り取り設定（crop なしも含む）へ戻し、保存せずドラッグだけを取り消す。モードは維持する。ドラッグしていなければ切り取りモードを終了する固定操作 |
| <kbd>Ctrl</kbd>+左ドラッグ | 既存の切り取り枠やハンドル上からでも、新しい切り取り範囲を作成する。Action: `CropForceCreateHold`。既定は <kbd>Ctrl</kbd> で、操作カスタマイズから変更・無効化できる |
| <kbd>Space</kbd>+左ドラッグ | 一時パン。`CropSpacePan` と `CropForceCreateHold` を同時に押した場合もパンを優先するが、`CropScrubZoomHold` が成立すると左右ドラッグズームを優先する。開始後に修飾キーを押す、または離しても、同じ左ドラッグを切り取り操作へ切り替えない |
| マウスドラッグ | 切り取り範囲を作成、移動、またはリサイズする。アスペクト固定時は、辺なら反対辺、角なら反対角を固定して拡大縮小する |
| <kbd>Ctrl</kbd>+マウスホイール | ズーム。ツールパネル上でも同じ |
| マウスホイール | 画像上ではズーム。ツールパネル上ではパネルスクロール |

## SNS 分割モード

| 入力 | 動作 |
|---|---|
| <kbd>?</kbd> (既定) | SNS 分割モードで使えるショートカット一覧を表示する。Action: `HelpShowContextShortcuts` |
| パネルの「分割して書き出す」 | ドラッグ中も現在の枠配置を先に確定して、エクスポートダイアログへ進む。画像が小さく選択枚数を配置できない間は無効 |
| `SnsSplitExecute` の利用者割り当て | パネルボタンと同じ書き出しを実行する。標準キーはなく、操作カスタマイズで割り当てられる |
| <kbd>Ctrl</kbd>+<kbd>E</kbd> | 通常の `FsExport`。SNS 分割中は書き出さず、パネルの「分割して書き出す」を案内する |
| <kbd>Esc</kbd> | 数値欄の入力中は未確定の文字入力だけを取り消し、反映済みの数値とモードは維持する。ドラッグ中は開始前の枠配置へ戻し、ドラッグだけを取り消す。モードは維持する。ドラッグしていなければ SNS 分割モードを終了する固定操作 |
| マウスドラッグ | 枠全体を移動するか、四隅・辺のハンドルで比率を保って拡大縮小する。辺なら反対辺、角なら反対角を固定する |
| マウスホイール / <kbd>Ctrl</kbd>+マウスホイール | 画像上ではズーム。パネル上ではスクロールまたはズーム |

### crop / SNS 枠ドラッグの終了操作

終了理由は `ui_crop::OverlayDragEnd`、確定／取消の対応はその `finish()` の match を正本にする。
終端は引き続き `OverlayDragFinish::{Commit, Cancel}` の二つだけ。

| 操作・境界 | 終了理由 | 終端 |
|---|---|---|
| primary release、focus を保持した窓外 release の物理ボタン up、欠落 release 後の次の press | `Released` | 確定 |
| `CropExecute`、`SnsSplitExecute`、SNS パネルの「分割して書き出す」、出力準備成功後のモード完了 | `Execute` | 現在値を先に確定して使う |
| ドラッグ中の Escape | `Escape` | 取り消してモードを維持 |
| パネルの終了、ページ移動、close、別ツール／補正モード、再入場、preview snapshot、恒久的な park | `ModeExit` | 取り消して既存の終了・切替を続ける |
| items／編集投影の入替、削除、世代・対象ページの変更 | `OwnerChanged` | 取り消し。別 owner へ復元しない |
| 本の構造操作の開始（構造 owner が存在する最初の poll、FS 開始・結果採用より前） | `BookStructure` | 全 context の所有ドラッグを取り消し。DB は保存せず、完了後も古いドラッグを再開しない |
| フォーカス喪失 | `FocusLost` | 取り消し |
| 右ボタン押下 | `SecondaryPress` | 取り消し |
| 前面 UI への primary 入力所有移譲 | `FrontUiClaim` | 取り消し |
| パネルの数値・比率・自動 crop、SNS の枚数・比率等の明示設定変更 | `SettingsChanged` | 旧ドラッグを取り消して明示設定を採用 |

crop の確定は現在の範囲を既存 DB／sidecar 保存経路へ一度だけ渡す。SNS の枠配置は従来どおり
セッション内の値で、確定した現在の枠列を export snapshot へ渡す。出力準備が失敗しても確定を取り消さない。
実行入口と取消を伴うモード終了入口を分け、書き出しを取消経路へ通さない。
別 context の一時 mount は終了操作ではなく、所有者を維持する。F12 は既存の overlay edit policy で受け付けない。
SNS 中の通常 `FsExport` は案内だけを表示し、枠の確定・取消やモード終了を行わない。
本の構造操作中は crop／SNS ともキー・パネル・raw pointer の新規入力を受け付けない。
取消しは `poll_book_structural_op` が単独で所有し、入力 handler が呼ばれなくても実行する。

## テキスト注釈モード

| 入力 | 動作 |
|---|---|
| <kbd>?</kbd> (既定) | テキスト注釈モードで使えるショートカット一覧を表示する。Action: `HelpShowContextShortcuts`。keymap 化済み操作は現在読み込まれている割り当て済みのものを表示し、固定扱いの操作は別枠で表示する。本文入力や検索欄などが keyboard focus を持つときは入力を優先する |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | テキスト注釈モードを確定または終了する |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> | テキスト注釈編集を Undo。本文入力欄が keyboard focus を持つときは TextEdit の Undo を優先する |
| <kbd>Ctrl</kbd>+<kbd>Y</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> | テキスト注釈編集を Redo。本文入力欄が keyboard focus を持つときは TextEdit の Redo を優先する |
| <kbd>Space</kbd>+左ドラッグ | 一時パン。注釈の移動中は現在のドラッグを継続する |
| <kbd>Esc</kbd> | 選択を解除する。未選択ならテキスト注釈モードを終了する。本文入力中は TextEdit / IME を優先する |
| <kbd>Del</kbd> / <kbd>Backspace</kbd> | 選択中の注釈を削除する。本文入力中はテキスト入力を優先する |
| ドラッグ | 画像上で注釈を選択、移動、またはハンドル編集する |
| <kbd>Alt</kbd>+ドラッグ | Alt を押している間だけ、注釈移動の吸着とスマートガイドを一時的に無効化する。マウスドラッグ中の一時 modifier なので keymap 対象外の固定操作。フルスクリーン viewport の modifier event が stale になる場合を避けるため OS の押下状態を使う |
| <kbd>Shift</kbd>+四隅ハンドル | ドラッグ開始時の縦横比を維持して拡大・縮小する。<kbd>Ctrl</kbd> と併用すると中心固定の等比リサイズ。番号バッジとスタンプは <kbd>Shift</kbd> なしでも常に縦横比を維持する |
| <kbd>Ctrl</kbd>+四隅ハンドル | ドラッグ開始時の中心を固定した対称リサイズ。<kbd>Shift</kbd> と併用可能 |
| マウスホイール / <kbd>Ctrl</kbd>+マウスホイール | 画像上ではズーム。パネル上ではスクロールまたはズーム |
| 中ボタン+上下ドラッグ | ドラッグ開始位置を中心にズームする |
| 元画像表示の割り当て (既定: 右 <kbd>Ctrl</kbd>) | 押している間だけテキスト注釈を外した元画像を表示する。Action: `FsOriginalPreviewHold`。操作カスタマイズで変更または解除できる |

## 動画 フルスクリーン (Phase 7.H 適用後)

| キー / 入力 | 動作 | 備考 |
|---|---|---|
| <kbd>Shift</kbd>+<kbd>L</kbd> | A-B リピートの A・B を決める / 解除する | Action: `VideoAbRepeat`。FsVideo / Press、自動繰り返しなし。動画・音楽の HUD「A-B」と共通。連続再生中は無効、A だけの状態も含め通常ループの切り替えは受けない。リングは対象外 |
| 既定なし | A-B リピートの始点 (A) を今の位置にする | Action: `VideoAbRepeatSetStart`。FsVideo / Press、自動繰り返しなし、リング等にも割り当て可能。既定なしの理由と規則は [動画設計 §1.1169](video-architecture.md#始点終点解除の個別の操作-11169) を参照 |
| 既定なし | A-B リピートの終点 (B) を今の位置にする | Action: `VideoAbRepeatSetEnd`。FsVideo / Press、自動繰り返しなし、リング等にも割り当て可能。既定なしの理由と規則は [動画設計 §1.1169](video-architecture.md#始点終点解除の個別の操作-11169) を参照 |
| 既定なし | A-B リピートを解除する | Action: `VideoAbRepeatClear`。FsVideo / Press、自動繰り返しなし、リング等にも割り当て可能。既定なしの理由と規則は [動画設計 §1.1169](video-architecture.md#始点終点解除の個別の操作-11169) を参照 |
| <kbd>]</kbd> | 再生速度を上げる | Action: `VideoSpeedUp`。FsVideo / Press、自動繰り返しなし。次の速度段階へ進み、上限で止まる |
| <kbd>[</kbd> | 再生速度を下げる | Action: `VideoSpeedDown`。FsVideo / Press、自動繰り返しなし。前の速度段階へ戻り、下限で止まる |
| 既定キーなし | 再生速度を少し上げる (0.05) | Action: `VideoSpeedFineUp`。FsVideo / Press、自動繰り返しなし。次の0.05刻みへ進み、上限で止まる |
| 既定キーなし | 再生速度を少し下げる (0.05) | Action: `VideoSpeedFineDown`。FsVideo / Press、自動繰り返しなし。前の0.05刻みへ戻り、下限で止まる |
| 既定キーなし | 再生速度を x1 に戻す | Action: `VideoSpeedReset`。FsVideo / Press、自動繰り返しなし |
| 既定キーなし | 決めた再生速度を順に切り替える | Action: `VideoSpeedCycle`。FsVideo / Press、自動繰り返しなし。環境設定「動画」の「速度の順送り」で選んだ値を小さい順に切り替え、最後から先頭へ戻る |
| <kbd>?</kbd> (既定) | 現在の動画フルスクリーンコンテキストで使えるショートカット一覧を表示 | Action: `HelpShowContextShortcuts`。egui 経路と Windows native 動画 overlay の両方で対応 |
| <kbd>Space</kbd> / <kbd>Enter</kbd> | 再生 / 一時停止トグル | Action: `VideoPlayPause`。動画 HUD 2 段化リデザイン (Phase 1) で Space を再生/停止に変更 (旧: 選択トグル)。チェックしたい場合は Esc で一覧へ戻る |
| 既定キーなし | 動画フルスクリーンを閉じて一覧へ戻る | Action: `VideoCloseFullscreen`。<kbd>Esc</kbd> は固定入力として残しつつ、操作カスタマイズで追加の閉じるキーを割り当てられる |
| <kbd>Backspace</kbd> | 一覧へ戻る | Action: `FsBackToList`。画像フルスクリーンと同じ。native presenter 経路でも App 側へ転送する |
| <kbd>Home</kbd> / <kbd>End</kbd> | 先頭 / 末尾の項目へ移動 | Action: `FsJumpFirst` / `FsJumpLast`。native presenter 経路でも App 側へ転送する |
| <kbd>Shift</kbd>+<kbd>Enter</kbd> | 外部プレイヤー起動 | Action: `VideoExternalPlayer` |
| <kbd>←</kbd> / <kbd>→</kbd> | 中シーク (既定 5 秒) | 修飾なし矢印は受け取れる割り当てを優先し、なければ中シーク。タイル中のカーソル移動は維持 |
| <kbd>Shift</kbd>+<kbd>←</kbd> / <kbd>→</kbd> | 小シーク (既定 1 秒) | Action: `VideoSeekBackSmall` / `VideoSeekForwardSmall` |
| 既定キーなし | 中シーク (既定 5 秒) | Action: `VideoSeekBackMedium` / `VideoSeekForwardMedium`。固定矢印以外にも割り当て可能 |
| <kbd>Ctrl</kbd>+<kbd>←</kbd> / <kbd>→</kbd> | 大シーク (既定 30 秒) | Action: `VideoSeekBackLarge` / `VideoSeekForwardLarge` |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>←</kbd> / <kbd>→</kbd> | 1 フレーム戻る / 進む | Action: `VideoFrameStepBack` / `VideoFrameStepForward` |
| 既定キーなし | 複数フレーム戻す / 進める (小・中・大) | Action: `VideoFrameJumpBackSmall/ForwardSmall`・`VideoFrameJumpBackMedium/ForwardMedium`・`VideoFrameJumpBackLarge/ForwardLarge`。FsVideo / Press、環境設定の数（既定 5・10・30、1〜300）で移動後に一時停止。操作カスタマイズで割り当てる。1 フレーム操作は維持 |
| <kbd>V</kbd> | 表示モードを切り替える | Action: `FsPanorama`。360 候補の動画では 360 度表示、それ以外の通常動画では拡大・縮小表示を ON / OFF にする。表示中はホイールでfit比10%〜1600%の範囲を拡大縮小し、左ドラッグで移動する。上バーには倍率とリセットボタンを表示し、項目を切り替えると表示モードを終了する |
| <kbd>T</kbd> | 動画の拡大方法を OS に任せる → 標準（補間あり）→ ニアレスト（補間なし）→ シャープ拡大 → アニメ塗り拡大の順に切り替える | Action: `VideoScaleFilterNext`。一時停止中も現在フレームへ即時反映し、設定へ保存する。反映完了後に右上へ選択を表示し、表示サイズの上限で適用できない場合は「OS に任せる」で表示することも併記する |
| 割り当てなし | 動画のアニメ塗り拡大の性能をもう一度測定する | Action: `VideoAnime4kRemeasure`。再生位置と現在表示を維持し、完了後だけモデルを再選択する |
| <kbd>Ctrl</kbd>+<kbd>1</kbd>〜<kbd>9</kbd> / <kbd>Ctrl</kbd>+<kbd>0</kbd> | 動画補正保存スロット 1〜10 を読み込む | Action: `VideoAdjustSlot1..10`。通常数字とテンキー数字の両方を既定割り当てにする。映像が隠れた通常の音声モードでは無効、VST GUI で映像が見えている間は有効 |
| <kbd>←</kbd> / <kbd>→</kbd> (タイル中) | タイルカーソルを前 / 次へ移動 | seek しない。現在位置より後の最初のタイルを時刻ラベル込みで強調表示 |
| <kbd>Ctrl</kbd>+<kbd>←</kbd> / <kbd>→</kbd> (タイル中) | タイルカーソルを 1 行分移動 | 列数分だけ前 / 次へ移動 |
| <kbd>Space</kbd> / <kbd>Enter</kbd> (タイル中) | タイルカーソル位置から再生 | S / Esc で閉じた場合は再生位置を変更しない |
| <kbd>P</kbd> (タイル中) | タイルカーソル位置のサムネイルを代表フレームとしてピン留め | マウス hover ではカーソルを動かさない。タイルクリックはその位置へ seek する。通常ホイールのシークを選んだ場合はタイルカーソルを動かさず相対シークする |
| <kbd>↑</kbd> / <kbd>↓</kbd> | **前 / 次のファイル** (画像と同じ) | Phase 7.H |
| 修飾なしマウスホイール | 前 / 次のファイル（既定）、音量調整、またはシーク | `Settings.ring_shortcuts.video_normal_wheel_action`。動画・音声共通で、環境設定「動画」または操作カスタマイズ「マウスボタン」から選択。シーク選択時は `video_normal_wheel_seek_secs` 秒だけ下で進み、上で戻る。パネル・モーダル・ストリップ、360度・拡大表示など既存の入力所有を優先する。マウス入力のため keymap.ini 対象外 |
| <kbd>Alt</kbd>+マウスホイール（Ctrl・Shift なし） | シーク選択時は別の秒数でシーク。それ以外は前 / 次のファイル | シーク選択時は `video_normal_wheel_alt_seek_secs` を使い、方向は修飾なしと同じ。ホイールの選択に付属するマウス入力の修飾であり、KeyAction にはしない。Shift・Ctrl を含むホイールは既存経路を維持（Shift 単独は native で前後移動、egui で何もしない。Shift+Alt は両方で前後移動） |
| <kbd>Shift</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | 音量を dB フェーダー目盛りの 1/4 幅で上下 | |
| <kbd>Ctrl</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | 現在コンテキストの前 / 次フォルダまたは検索結果へ移動 | native presenter 経路でも有効。タグ結果から開いた本はタグ結果順を使い、結果の動画を直接見ている場合は案内だけ。切り離した detached 窓 / always-new 窓ではメイン一覧を動かさず、案内だけ出す |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | 最後に通常フォルダ / Everything / タグ結果一覧から本を開く操作を受け付けた時点の、その一覧の表示順で前 / 次の本を開く | `FsListOrderPrev` / `FsListOrderNext`。native presenter でも同じ handler を使う。別窓・★固定中・保持した一覧に現在の本が無いときや scope 不一致なら案内だけ出し、準備中の追加入力は受け付けない。Everything・タグビューの帰路は成功採用した行へ揃える。native の repeat 受付は既存 Ctrl+↑↓ と同じく無視 |
| <kbd>Ctrl</kbd>+<kbd>PageUp</kbd> / <kbd>PageDown</kbd> | 前 / 次の兄弟フォルダへ | タグ結果から開いた本では Ctrl+↑↓ と同じ結果順。結果の動画を直接見ている場合は案内だけ。コレクション・スマートフォルダから開いた本では Ctrl+↑↓ と同じ由来順（ZIP 内 DFS は飛ばす）。それ以外は同じ親の直下だけを対象にし、空フォルダも skip しない。ほかの検索中は無効。detached は Ctrl+↑↓ が Collection origin を使う場合だけ同じ順を使い、それ以外の既存制約は維持する |
| <kbd>M</kbd> | ミュート トグル | |
| <kbd>Shift</kbd>+<kbd>M</kbd> | 音響調整の効果を一時的にオン・オフ | `VideoAudioEffectsToggle`、repeat は無視 |
| 既定キーなし | 音量ノーマライズをオン・オフする | `VideoNormalizeToggle`、repeat は無視 |
| 既定キーなし | パート別の音量をオン・オフする | `VideoPartVolumeToggle`、repeat は無視 |
| 既定キーなし | 次の再生可能な音声トラックへ循環 | Action: `VideoNextAudioTrack`。`[FsVideo]` で割り当て可能。動画 HUD と動画→音声モード HUD の「音声 N」からも直接選べる。1 本以下では何もしない |
| <kbd>L</kbd> | ループ再生 トグル | 連続再生 ON 中は無効化し、「連続再生中はループ無効」を表示。A-B リピート中も無効（A だけの状態を含む） |
| <kbd>R</kbd> / <kbd>Shift</kbd>+<kbd>R</kbd> | 右 / 左に90度回転 | Action: `VideoRotateCw` / `VideoRotateCcw`。向きをファイルごとに保存。通常動画の拡大表示はリセットする。シークプレビュー・タイルには反映しない |
| <kbd>B</kbd> | ブックマーク追加 (現在位置 🔖) | |
| <kbd>S</kbd> | タイルモード ON/OFF | |
| HUD 連続再生ボタン | オフ → 連続再生 → 連続再生 + ループを循環 | 連続再生中は通常ループと A-B を無効として扱う。A/B は保持して灰色で表示し、連続再生を切ると再び有効になる。アプリ再起動時は OFF |
| <kbd>Ctrl</kbd>+<kbd>S</kbd> | 現在フレームをキャプチャ保存フォルダへ保存 | v0.10 MVP。egui / native presenter 両経路で有効 |
| <kbd>X</kbd> / <kbd>C</kbd> / <kbd>Shift</kbd>+<kbd>C</kbd> / <kbd>Alt</kbd>+<kbd>C</kbd> | 比較ビュー対象外のため silent no-op | native presenter 経路でも passthrough しない |
| <kbd>P</kbd> | 現在再生位置をピン留め (= HUD 📌 ボタンと同等)。タイル中はタイルカーソル位置をピン留め | v0.9.x、グリッドの P (folder_thumb_pin toggle) と統一した「P = Pin」 |
| <kbd>F</kbd> | Perf / フレームレート オーバーレイ トグル | v0.9.x、以前は P。P を Pin に再割り当てしたため F (Frames) へ移動 |
| <kbd>Esc</kbd> (タイル中) | タイルモード解除 | |
| マウス左クリック / 左ドラッグ | 通常時は再生 / 一時停止トグル (環境設定 → 動画の「動画・音楽の画面のクリックで再生 / 一時停止する」で OFF にできる。既定 ON)。音楽画面 (音声ファイル・動画→音声モード) では、波形はクリック / ドラッグでシーク、鍵盤・スペクトラム・余白のクリックは同じ設定で再生 / 一時停止。ファイル移動はしない。通常動画の拡大・縮小表示中は表示位置を移動 | HUD / パネルを除く。100%未満は動画全体を表示領域内に保った範囲で移動できる |
| マウスホイール | 通常時は上記の通常ホイール設定に従う。通常動画の拡大・縮小表示中はfit比10%〜1600%で倍率を変更し、全倍率でポインタ位置を保つ | シークストリップ、端パネル、モーダルが所有する領域では拡大・縮小表示が奪わない。表示範囲の端では画像を失わない制約を優先する |
| <kbd>Ctrl</kbd>+ホイール (タイル中) | 列数切替 (4/6/10/16/20/26/30) | 上部バーの 3x3 / 5x5 アイコンボタンでも同じ操作可 |

再生速度のボタンは、修飾キーなしのホイールで1段ずつ変更し、ダブルクリックで x1 に戻す。
バーの速度ボタン上の Alt / Ctrl / Shift 付きホイールは既存操作へ渡す。「…」で開いた板と速度の選択欄は、
修飾に関係なくその欄が所有し、背後のシーク・音量・項目送りへ渡さない。板の速度ボタンは見えている部分だけで
修飾なしのホイールを受ける。音楽は板・速度選択を開いている間、欄の外でも通常ホイールを止める。
上へ回すと速く、下へ回すと遅くなり、0.5 / 3.0 の端で止まる。
`VideoSpeedUp` / `VideoSpeedDown` の既定 `]` / `[` は、既存の動画・共通・Global・Rating の既定と衝突しない対のキーを使う。
US / JIS とも刻印に対応する VK_OEM_6 / VK_OEM_4 と既存の scan code 判定を使う。
`VideoSpeedFineUp` / `VideoSpeedFineDown` / `VideoSpeedReset` / `VideoSpeedCycle` は既定なしとし、操作カスタマイズで割り当てる。
細かい上げ下げは従来の上げ下げと同じ画面・割り当て・受付条件で、操作した曲の今の速度から0.05の段へ進む。
ゲームパッドの速度選択欄の左右は今より上 / 下の最初の11段の値へ進み、端では反対側へ回る。
決定で開く一覧は11段、始めのカーソルは現在値に最も近い段とする (K1)。
順送りは環境設定「動画」の「速度の順送り」で選んだ速度を小さい順に進み、最後から先頭へ戻る。
速度キー6操作は動画・音楽で共通の適用・保存経路を使い、速度が変わったときだけ通知する。
動画・音楽 HUD のクリック・ホイールと細かい上げ下げもすぐ設定へ保存する。つまみは変更時に値を反映し、最後の変更から1秒後に保存する。

## 不整合の解消 (Phase 7.H 適用後)

| 入力 | 画像モード | 動画モード | 状態 |
|---|---|---|---|
| <kbd>↑</kbd> / <kbd>↓</kbd> | 前 / 次ファイル（既定）またはページ内スクロール | 前 / 次ファイル | 画像の通常ページ単位表示は §1.474 の設定で切替可 |
| マウスホイール | 前 / 次ファイル（既定）またはページ内スクロール | 前 / 次ファイル（既定）、音量、またはシーク | 媒体ごとのホイール設定に従う |
| <kbd>Ctrl</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | 前 / 次フォルダまたは検索結果 | 前 / 次フォルダまたは検索結果 | ✅ 揃った。切り離した detached / always-new では両方 no-op |
| <kbd>Shift</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | 上下キー設定によらず前 / 次ファイル。スタックのフラット読書中は前 / 次スタックへジャンプ (v2.0.0) | 音量を dB フェーダー目盛りの 1/4 幅で上下 | ⚠ 残った差異 (許容、動画プレイヤー慣例) |
| <kbd>←</kbd> / <kbd>→</kbd> | 前 / 次ファイル | 中シーク（既定 5 秒） | ⚠ 動画プレイヤー慣例 (mpv/VLC/YouTube) で許容 |
| マウス左クリック | ページめくり (既定) / 単クリックでは送らずダブルクリックで閉じる (選択可) | 再生 / 一時停止 (音楽画面の波形はシーク。環境設定 → 動画で OFF にできる。既定 ON) | ⚠ 動画プレイヤー慣例で許容 |

「動画・音楽の画面のクリックで再生 / 一時停止する」は、常に切り替える操作ではなく、マウスの固定入力の可否を選ぶ設定なので `KeyAction` は追加しない。素早い 2 回目も 1 回のクリックとして数え、ダブルクリックは 2 回切り替わって元の再生状態に戻る (§1.1292)。egui の動画と音楽画面 (音声ファイル・動画→音声モード) では、タッチから合成されたクリックにも同じ設定を適用する。音楽画面では「閲覧中の左クリック」の方式によらず同じ動きになる。上下の操作バー・表示中の左右パネル・開いているポップアップの上で押した左クリックは、その部品が離すまで所有し、再生 / 一時停止には使わない ([music-click-1211-plan.md](music-click-1211-plan.md) §3.2)。

## ★固定 (Snapshot Lock) 中の挙動

★ filter ツールバー右端の `[★固定]` ボタンで現在の絞り込み結果を一時 snapshot 化して
凍結する機能 (v1.1.0+、設計: [star-lock-snapshot-design.md](star-lock-snapshot-design.md))。
snapshot 中のキー操作は以下のように再定義される:

| 入力 | snapshot 中の挙動 |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> | snapshot 内の前/次 entry へ (= 混合 nav: Folder/Image/Video 全部対象、Folder entry は中の最初の image を fullscreen で開く) |
| <kbd>Ctrl</kbd>+<kbd>PageUp</kbd> / <kbd>PageDown</kbd> | snapshot 内の前/次 **image-like** entry のみへ (Folder/Zip/Pdf entry は skip) |
| スライドショー末尾 | snapshot 内の次 playable entry へ自動遷移 (= ★5 folder 巡回の主用途) |
| ★ filter ボタン | 操作可能、ただし top-level grid 表示は snapshot のまま凍結 (= captured folder の中身には作用する) |
| <kbd>Backspace</kbd> / <kbd>Alt</kbd>+<kbd>↑</kbd> / <kbd>Alt</kbd>+<kbd>←</kbd>/<kbd>→</kbd> / フォルダツリー / お気に入りクリック / フォルダパス入力 | 無効、toast「スナップショット中は他のフォルダに移動できません」 |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> / <kbd>Ctrl</kbd>+<kbd>S</kbd> / <kbd>Ctrl</kbd>+<kbd>G</kbd> / <kbd>Ctrl</kbd>+<kbd>T</kbd> | snapshot 自動解除 + 検索 mode 起動 (= scope mutual exclusion) |
| `[★固定]` ボタン再クリック | snapshot 解除 (= 元のフォルダ表示に戻る) |

§1.473の例外：固定中にファイルメニューから開いた閲覧履歴rootでは、BS/Alt+↑およびマウス・リングの
親操作が固定を終了し、入口payloadのcanonical originへ戻す。親ボタンは固定中disabledの既存制約を維持する。
同pathでも固定一覧と新しい閲覧履歴visitを区別する。固定一覧の完全な再採用は§1.486の別課題とする。

snapshot 末尾到達時は `FsBoundaryHint::NoImageFolder` で boundary hint を表示。

## 設計メモ

一覧のセル／余白のクリック対は `GridClickPairingState` が所有する。egui がクリックと判定した
primary release を raw の press・focus 順序と照合し、同じ UI pass の複数 release も個々に登録する。
同じ pass の2クリックでも選択だけで終えず、受理した対から既存のopen／親操作へ一度渡す。
各 release の修飾キーで選択を更新し、Explorer／Check方式と選択済み項目の再クリック設定を維持する。
egui の集約 double/triple flag をopen条件にせず、発火後の残りのクリックを次の対へ持ち越さない。
実装・回帰と観測範囲は [次版バックログ §1.680](next-release-backlog.md)。

一覧の余白ダブルクリック (§1.298) は環境設定 → 表示 → サムネイルの
「サムネイルの余白部分のダブルクリックで親フォルダへ移動」で有効にする（既定OFF）。
ON時のサムネイルでは、描いた画像矩形・ファイル名・アイコン・バッジ以外のセル内余白
（縦長／横長画像のletterbox、4ptの外周余白）とセル間・最終行より下の背景が対象。
画像・ラベルは選択／openを維持する。OFF時はセル全体が従来どおり項目領域。
詳細一覧は最終行より下の空白だけが対象で、行内の空列は項目領域のまま。
操作バー、dialog／popupは除外する。touch／ペンのdouble tapにも同じ設定を使う。
描画ownerの矩形をそのframeの入力判定へ渡し、押下と解放の所属を一つのpairing ownerで照合する。
同じセルの画像1打→letterbox1打も背景の対にはならない。
背景2打は同じ一覧世代・表示面・入力種別、OSのdouble-click時間と既存`max_click_dist`内でのみ対になる。
押下／解放の所属不一致、scroll／pinch／cancel、一覧変更や表示面切替で対を切る。
発火時は対を消費し、既存の選択解除を行ってからキー`GridParentFolder`と共有する親操作へ渡す。
Explorer方式では選択を解除し、Check方式では維持する。
ドライブルートはドライブ一覧へ戻り、検索・仮想一覧は既存キーの戻り方／no-opを保つ。
これは固定ポインター操作の専用設定であり、キーのchord割り当ては変更しない。
[決定と入力所有・セル種類・検証の詳細](grid-background-double-click-plan.md)を参照。

- 動画モードで ↑↓ をファイル移動に再アサインする方針は、旧 egui 経路では
  `handle_video_input` がプレーン ArrowUp/ArrowDown を consume せず後段へ流すことで
  実現していた。現行 Windows native presenter 経路では
  `app/native_video.rs::handle_native_video_key_event` が plain ↑↓ を直接
  `navigate_native_video_fullscreen` に流している。
- Ctrl+↑↓ も同じ思想で native key handler から
  `handle_fullscreen_ctrl_nav_context` へ流し、フォルダ / Ctrl+S / Ctrl+G の
  スコープ解決を画像系と共有する。
- **Shift+↑↓ のスタックジャンプ (v2.0.0) は 2026-06 の Phase 4 初期実装で
  `KeyAction::FsStackJumpPrev` / `FsStackJumpNext` 化した。** 同じ Shift+↑↓ は
  ① 非スタック時のプレーン ↑↓ エイリアス (ページ送り)、② 動画再生中の音量、
  ③ スタックのフラット読書中のスタックジャンプ、の 3 用途をコンテキストで出し分ける。
  `ui_fullscreen.rs` では動画の `VideoVolume*` / `VideoNextFile` / `VideoPrevFile`
  を先に扱い、非動画かつスタックフラット時だけ `FsStackJump*` を見る。これにより
  native 動画経路と App 側の縦方向 keymap 解決を近づけつつ、通常の Esc /
  plain 矢印ナビゲーションは、D1では受け取れる割り当てがない場合の固定動作として残す。Enter / Backspace / Home / End は
  文脈ごとの `KeyAction` として扱う。
- **ZipPla 風 全画面ズームは `KeyAction::FsZoomMode` (KeyHold トリガ、既定 <kbd>Z</kbd>) として扱う**。
  「押している間=照準 (枠表示) / 離す=ズーム確定 / ズーム中の押下=解除」というホールド + トグルの
  ハイブリッドだが、`KeyHold` アクション基盤 (Shift ルーペ `FsLoupeHold` / 編集モードの Space パンと
  同じ枠組み) に乗せてカスタマイズ可能にした。押下状態は `keymap.key_held_action` (OS 直読み =
  フルスクリーンビューポートで stale な egui key_down を回避) で取り、高速タップ (idle からの同
  フレーム押下+離し) は `keymap.take_key_hold_edges` で補完する。Windows では held と edge の
  両方を Win32 物理入力へ統一し、`Enter` / `NumpadEnter` は extended bit 別の押下ラッチを
  参照する。その他の固有 VK は従来どおり `GetAsyncKeyState` を使う (Codex P2)。
  状態 (`fs_zoom_active` / `fs_zoom_aiming` / `fs_zoom_factor`) は settings に保存せずアプリ
  セッション内のみ保持し、グリッドへ戻ると解除 (倍率は維持)。
- **画像分析モードは `FsAnalysis` → `FsImageAnalysis` へ改名し、既定 chord を <kbd>Shift</kbd>+<kbd>Z</kbd>
  へ移動**した (v2.0.0)。改名により、旧バージョンの `keymap.ini` に残る `FsAnalysis = …` の割当ては
  **未知アクションとして無視され**、全員が新既定 (Z=ズーム / Shift+Z=分析) へ移行する (旧 Z=分析の
  カスタムと固定ズームが衝突するのを避けるための clean break)。分析を別キーへ割り当てていた場合も
  新名 `FsImageAnalysis` で設定し直す。`FsZoomMode` と `FsImageAnalysis` はどちらも `keymap.ini` で
  カスタマイズ可能。
- 5/1/30 秒シークの粒度は動画プレイヤー一般の慣例 (mpv: ←→=5s, Shift+←→=1s,
  ←/→ alone in YouTube=5s, J/L=10s) を踏襲しつつ、modifier で粒度切替できる
  ようにした。v3.7.0 ではこの値を小 / 中 / 大の初期値として維持し、各段階の秒数を
  環境設定で変更できるようにする。
- 既に先頭 / 末尾に居て ←→ シークが動かない場合は、シークを発行せず
  「動画先頭です」「動画末尾です」のトーストを出す (詳細は
  [video-architecture.md](video-architecture.md) の seek HUD 節)。
- タイルモード中の ←→ は修飾キーの有無に関係なくタイルカーソル移動を優先する。
  Shift は無視し、Ctrl が含まれる場合だけ 1 行分移動にする。
- 音量は HUD 下部の dB フェーダーをマウスでドラッグして調整可能。
  キーボードでは Shift+↑↓ で -∞/-60/-40/-20/-10/-5/0/+6/+12/+18dB の
  目盛り間を 1/4 幅ずつ移動し、plain ↑↓ アサインは廃止 (= プレーン ↑↓ を
  ファイル移動に譲るため)。

### F11と固定表示の一時抑制 (§1.344)

環境設定の対象がONなら、既存 `FsToggleWindowMode` によるF11全画面の間だけ固定表示を自動表示へ投影する。
HUD・native VK・カスタム割り当て・初回fullscreenも同じ表示先契約。新しい固定キーやKeyActionは追加しない。
F12通常窓は抑制せず、その窓のF11拡大だけが対象。ナビゲータは既存 `FsNavigatorHold`（既定Alt）を使う。

## ツールバーに固定した検索欄 (§1.409)

既存 `GlobalFavSearch / GlobalLocalSearch / GlobalMetadataSearch / GlobalEverythingSearch` の
受付条件を維持し、対象の固定がONなら同じ欄へpending text-input focusで移す。
Ctrl+F / Ctrl+S / Ctrl+G / Ctrl+T / Ctrl+R とメニューの同じ項目は、開いていれば欄へフォーカス + 全選択だけを行う (§1.1032)。
固定OFFの一時バーも同じで、一覧・結果・子からの戻り・入力待ち予約・実行中要求を変えない。
自分の欄の入力中に同じ shortcut を受け付けない規則、ツールバーの「検索」と語指定の入口は維持する。
ピン留めタグの同じタグの再クリックは従来どおり閉じる。
新しいKeyActionは追加しない。Enter/EscはIME helperを通す固定の入力操作である。

Escは全検索バー描画後の単一routerが一度だけ消費する。modal/IME→描画前の検索入力owner→
適用結果または有効sessionの順。非active欄ではfocus解除だけ。検索終了時に固定欄のdraftは
保持し、Everything実行中は取消だけを行う。egui begin_passでfocusが消えたときは既存recoveryの
viewport/pass/pointer優先条件に従って入力Idを捕捉し、描画後のhas_focusで選び直さない。

固定OFFの一時バーのEscは、そのバーの「閉じる」と同じく共通検索sessionを終了して元一覧へ戻る。
固定欄の「解除」は検索を終えて入力も消す。9欄の内側の × は入力だけを消す編集で、欄へフォーカスを戻し、検索と戻り先は保つ。
viewport に未終了の IME 変換がある間は内側の × を無効にする。Enter / Esc / 履歴▼と同じ入力欄内の操作であり、新しい KeyAction は設けない。
別sourceの結果を残したまま未送信入力を閉じて入力先だけ戻す(b)は、固定欄に限る。
全OFFとG/Rの片方だけ固定の場合も、この入力ownerの区別を保つ。

## 音響調整の一時オフ (§1.1142)

| 文脈 | 操作 | 既定 |
| --- | --- | --- |
| 動画 フルスクリーン (`FsVideo`) | `VideoAudioEffectsToggle` | Shift+M |
| 動画 フルスクリーン (`FsVideo`) | `VideoNormalizeToggle` | なし |
| 動画 フルスクリーン (`FsVideo`) | `VideoPartVolumeToggle` | なし |

動画→音声モード / 音楽ビューでも同じ操作。native は repeat を除外し、egui は `consume_action_no_repeat` を使う。通常の操作スクリプトでは利用可、同期イベントには追加しない。音楽ではゲームパッドのリングにも割り当てられる。保存しない App 共通値でローカルの両効果段を通すかを切り替える。詳細は [設計](audio-effects-bypass-1142-plan.md)。

音楽の VST 表示中は Escape に加え `VideoAudioEffectsToggle`・`VideoNormalizeToggle`・`VideoPartVolumeToggle` をキーから許可し、repeat は無視する。マウス・リング等の入力受付範囲は音響調整と共通とする。

`VideoNormalizeToggle` は動画・音楽共通の FsVideo / Press 操作で、設定の現在値を反転する (K1)。操作カスタマイズでキー・マウス・ジェスチャ・リング（ゲームパッド X+方向と共用）に割り当てられる。Norm の小窓は開閉せず、測定済み・裏の測定中・未測定のいずれでもオンからオフにできる。測定の画面が表示されている間は、小窓からの切り替えは受け付けない。割り当てた操作では、オフへの切り替えだけを受け付ける。同じキーをほかの操作にも割り当てている時、動画の画面では通常の優先順位に従い、音楽の表示では受け付けない。切り替え時は「ノーマライズ: オン」「ノーマライズ: オフ」と通知する。操作スクリプトでは、オンで測定の画面が出て実行が止まることがあるため利用できない。

`VideoPartVolumeToggle` も FsVideo / Press、既定なしで、Norm と同じ入力経路・repeat・準備中のオフのみの受付に従う (K1)。Part の小窓は開閉しない。オンにできる条件は Part ボタンと共通で、取得確認は開かない。操作スクリプトには割り当てられない。

## 操作ヒントのキー表示 (§1.1145)

操作ヒントは実効 Keymap の先頭 Chord から作る。矢印を ←→↑↓ とし、
`ui_chord_label` は修飾とキーを + で結ぶ。`ui_key_parts` は各部を角括弧で囲み、
この短い表記だけ Backspace を BS とする。文字列を + で分割しない（+ キー自体も存在する）。
説明文の Ctrl+Backspace 等の名前は従来どおり保つ。
「個別設定を解除」だけは修飾なし単独キーを優先し、無ければ先頭を使う。
補正レイヤーの小さいボタンは既存の compact_action_label を使う。
未割り当てならキー部分を省き、キーを前提とする案内は文全体を省く。
Esc・修飾なし矢印・マウス修飾・ダイアログの Y/N は固定入力である。

全画面から一覧へ戻って空フォルダを越える案内は GridTreeFolderPrev/Next、
全画面でのツリー移動は FsCtrlNavPrev/Next を使う。
全画面に Alt+↑ の親移動は無いため、一覧へ戻って GridParentFolder を使う案内とする。

`src/keymap/shortcut_literal_tests.rs` は指定した 20 ファイルの本番文字列を走査する。
テストモジュールと cfg(test) 関数は波括弧を対応させて除き、後に続く製品コードは残す。
角括弧のキー・丸括弧の修飾キー・Ctrl/Shift/Alt+非空白・英数1文字+「 キー」、F1〜F24・PageUp/PageDown・Home/End・[X:説明] を検出し、
ファイル・リテラル全文・理由・期待件数の一覧と照合する（余った許可も失敗）。
単独の "G"、キー名だけを別々に連結する形、走査対象外ファイルは検出できない。
許可一覧は固定入力と、設定文法の例・診断用識別文字列だけを理由と件数付きで保持する。
共通の修飾を持つ複数操作の短い表記も Chord の部品から作り、割り当て変更・解除に追従する。

漏れ検査は cfg(test) または test を必須とする cfg(all(...)) の次の1項目だけを除外し、
セミコロン終端の mod/定数やブロック終端の関数/impl の後から製品コードの走査を再開する。
CRLF は LF に正規化して件数を照合する。見開きの既存 snapshot fixture の固定表記は明示的に許可する。

既定で文言が変わる意図した変更には、分析を閉じる Shift+Z、一覧へ戻って親移動する案内に加え、
前の AI モデル・前のフィルタ・フィルタのリセット通知で実際の操作キーを示す訂正
（Shift+U / Shift+T / Alt+T 等）を含む。従来の U / T だけの表記へは戻さない。

実機確認 (2026-12-18、サブ PC2 の Claude、master @ c458772b4): data-dir に置いた keymap.ini を初回起動で取り込み、
分析モードを Shift+Y、送りを Ctrl+Shift+J / K、保存を割り当てなしに替えた。取り込み、Shift+Z で開かず Shift+Y で開くこと、
「閉じる [Shift+Y]」、操作の一覧の最後の行「Shift+Y / 分析モード 切替」、動画の操作バーの「前のフレーム [Ctrl+Shift+J]」
「現在フレームをファイル保存」「次のフレーム [Ctrl+Shift+K]」は期待どおりと報告された (写真で文字を照合)。
変えたキーでの送りは未確認: サブ PC2 に常駐の Notion が Ctrl+Shift+K / J を横取りし、`[native-video-key]` には
Ctrl と Shift の行だけが残った (mIV 側の問題ではない)。送りのキーを A / D に替えた 2 回目 (同日、同じビルド) で、
説明「前のフレーム [A]」「次のフレーム [D]」、A / D での送り、既定の Ctrl+Shift+→ が `no_match` で進まないことが期待どおりと報告された。
補正パネルの「個別設定を解除」、フォルダの端の案内、通知などのほかの表示は、自動テストとスナップショットだけで確かめている。

## キー名に角括弧を含むラベルの表示

`format_shortcut_label(label, keys)` は、キー名（複数なら ` / ` 区切り）に `[` または `]` が
含まれる場合だけ `名前 (キー: キー名)` とする。それ以外は従来と同じ `名前 [キー名]`、
未割り当て・空なら名前だけ。キー名の組み立てと表示規則を所有するkeymapに置き、各描画面はこの規則を共有する。
キー単独の表示は `format_shortcut_key_token(keys)` を使い、`[キー名]` または `(キー: キー名)` とする。
`format_shortcut_label` もこのtokenを使う。説明を連結する呼び出し元は
`format_shortcut_key_token_with(keys, inner)` に判定用のキー名と包む文字列を別々に渡す。
「循環」・コロン形式の通知・評価の付与／解除・動画の拡大方式・AIモデルのスロット通知でも、
説明や利用者のモデル名の角括弧は判定に使わない（例: `[U:選択 1「写真 [高精細]」]`）。
本の見開き案内と境界案内はキー名だけを包むため、単独tokenを使う。

次は4つのラベルhelperの全製品呼び出し元。利用者が角括弧キーを割り当てると、対象の表示が変わり得る。

| 表示の場所 | 呼び出し元の関数 |
|---|---|
| 画像分析パネルの「閉じる」 | `ui_analysis_panel::App::draw_analysis_panel` (`ui_action_label`) |
| 隠蔽加工の処理タイプ・描画／消去・結果プレビュー、ツール名 | `ui_conceal::App::draw_conceal_panel`、`conceal_tool_label` (`ui_action_label` / `chord_list_bracket_label` / `compact_action_label`) |
| 消しゴムの描画／消去・結果プレビュー、ツール名 | `ui_erase::App::draw_erase_panel`、`erase_tool_label` (`chord_list_bracket_label` / `compact_action_label`) |
| 部分補正の元画像／マスク表示 | `ui_adjustment_panel::draw_local_adjust_display_controls` (`compact_action_label`) |
| 部分補正の手動マスクの描画／消去・ツール選択 | `ui_adjustment_panel::draw_local_manual_mask_tool_panel` (`compact_action_label`) |
| 本のブックマークパネルの現在ページ追加 | `ui_adjustment_panel::App::draw_bookmark_panel_body` (`chord_list_bracket_label`) |
| 音楽の上部バーの情報パネル | `ui_fullscreen::draw_music_top_chrome_surface` (`chord_list_bracket_label`) |
| 閲覧上部「…」のページ一覧・ナビゲータ・ページめくりアニメーション・画像分析・ピクセルグリッド・ルーペ固定・左右反転・別ウィンドウの項目名 | `ui_fullscreen::App::fullscreen_overflow_panel_view` (`first_chord_bracket_label`) |
| 閲覧上部バーの全画面／ウィンドウ切替・タイル・スライドショー・回転・情報パネル・360度・投影方式の吹き出し | `ui_fullscreen::App::draw_fs_hover_bar` (`first_chord_bracket_label` / `chord_list_bracket_label`) |

追加で発見した同形の組み立ても共通化した。

| 表示の場所 | 呼び出し元の関数 |
|---|---|
| native動画・音楽の下部ボタンの吹き出し（速度を含む） | `overlay_draw::native_label_with_shortcut`、`ui_music_panels::label_with_shortcut` |
| native動画ジャンプパネルのピン留め・ブックマーク | `overlay_draw::draw_native_jump_panel_body` → `native_label_with_shortcut` |
| native動画の前／次ファイルの吹き出し | `overlay_draw::draw_native_file_navigation_ui` → `native_label_with_shortcut` |
| native動画の上部「…」の別ウィンドウ表示・左右反転 | `overlay_draw::draw_native_more_popup` → `native_label_with_shortcut` |
| native動画の上部バーのウィンドウ切替・360度・投影・音声モード・サムネイル一覧・Perfグラフ | `overlay_draw::draw_native_top_bar` → `native_label_with_shortcut` |
| native動画のサムネイル一覧から動画に戻る | `overlay_draw::draw_native_top_bar_tile` → `native_label_with_shortcut` |
| native動画シークプレビューのピン留め・ブックマーク | `render_core::NativeEguiOverlayState::render_logical_once` → `native_label_with_shortcut` |
| 音楽の音量の吹き出し | `ui_music_panels::draw_music_falling_control` |
| FXの吹き出し、mIV Soundツールバーの復帰案内 | `video::audio::AudioEffectsHudState::tooltip`、`App::effetune_toolbar_tooltip` |
| 3D写真・3D写真の設定パネル・表示モード・連結方式／横方向の吹き出し、見開き選択欄と連結方式の行のキー表示 | `ui_fullscreen::App::draw_fs_hover_bar`、`draw_spread_mode_rows` |
| 閲覧の境界案内の「最初に戻る」「最後に移動」 | `ui_fullscreen::App::draw_boundary_hint` |
| ズーム／フィット選択欄の循環案内 | `ui_fullscreen::draw_fs_fit_popup` |
| 見開き切替の通知のキー表示 | `ui_fullscreen::App::apply_fullscreen_spread_mode` |
| フォルダーの評価の吹き出し・アドレスバーの前／次フォルダー案内 | `ui_main::folder_rating_tooltip`、`App::render_address_bar` |
| 評価の付与／解除の吹き出し | `ui_main::rating_tooltip` |
| 画像分析のグレースケール／グリッドのキー表示 | `ui_analysis_panel::App::draw_analysis_panel` |
| 補正パネルの「個別設定を解除」 | `ui_adjustment_panel::App::draw_adjustment_panel` → `Keymap::clear_adjust_label` |
| 補正パネルのAIノイズ除去・モデル／フィルタ循環案内 | `Keymap::ui_cycle_label` を使う `ui_adjustment_panel` の描画 |
| 閲覧のフィット方式・方向・連結方式・AI操作の通知 | `Keymap::ui_colon_label` を使う `ui_fullscreen` のキー処理と `try_cycle_fullscreen_fit_mode`、`apply_fullscreen_ai_model_selection`、`apply_fullscreen_post_filter_selection`、`apply_fullscreen_colorize_selection` |
| 動画の拡大方式の通知 | `video::format_video_scale_feedback_label` |

既定の角括弧キーは `VideoSpeedUp` と `VideoSpeedDown` だけであり、この変更で既定表示が変わるのは
動画・音楽の速度ボタンの吹き出しだけ。操作の一覧・`?` のヘルプは `CommandDisplayRow.shortcut_labels` の
キー列をそのまま表示し、この4つの包みhelperを通らないため、角括弧キーを再割り当てしてもこの書式変更の対象ではない。
`[キー: 操作]` のように説明を一緒に囲む通知も、角括弧キーではtokenの規則を使う。
FXの復帰案内は既に丸括弧の文中なので、角括弧キーの場合は「キー ] または操作バーの FX」とし、括弧を重ねない。
`ui_key_parts` は修飾キーと本体を別々のキーキャップとして示す書式なので対象外。
固定マウス操作の説明は変更しない。本の見開きの固定キー案内もtokenを使うが、固定値2〜5なので表示は変わらない。

§1.1069: 新しいキー操作は追加しない。両方向の本移動の設定ヒントと移動不能の補足は、FsCtrlNavPrev の実効割り当てから作り、未割り当てならキー部分を省く。


## リングの一発操作をキーに割り当てる (§1.1212 D3)

既定キーはすべて無し。Press として押したときに一度だけ働き、長押しの連打では再実行しない。

| 範囲 | ini 名 | 操作 |
| --- | --- | --- |
| Grid | `GridMinimizeWindow` | ウィンドウ最小化 |
| FsCommon | `FsMinimizeWindow` | ウィンドウ最小化 |
| Grid | `GridCloseMainWindow` | メインウィンドウを閉じる |
| Grid | `GridQuitApplication` | アプリを終了する |
| FsCommon | `FsQuitApplication` | アプリを終了する |
| Grid | `GridToggleSnapshotLock` | ★固定 |
| Grid | `GridScrollTop` | 一覧の先頭へスクロール |
| Grid | `GridScrollBottom` | 一覧の末尾へスクロール |
| Grid | `GridOpenFavoritePicker` | お気に入りを選ぶ (選択画面を開く) |
| FsCommon | `FsOpenFavoritePicker` | お気に入りを選ぶ (選択画面を開く) |
| FsImage | `FsZoomModeToggle` | 全画面ズームモード |

一覧・画像・動画 (egui/native)・音楽・音声モードの該当する画面で使う。ページ一覧・編集画面には追加しない。
キーとリングは既存の同じ実行関数を呼ぶ。閉じる／終了はトレイ常駐と保存を含む既存の要求経路を使う。
★固定の可否と理由は snapshot_button_disabled_reason の一箇所で判定する。
マウス・ジェスチャ・リングの保存は minimize_window 等の既存 ID のまま。FsZoomModeToggle は一回の切り替えで、保持する FsZoomMode とは別。

お気に入りの選択画面が開いている間だけ、修飾なしの上下で選択、左右でタブ切替、Enter で移動、Esc で閉じる。
この4種類はパッド用の選択画面を閉じる最低限の固定キーで、割り当てを変えると閉じられなくなるため変更の対象にしない。
選択画面を表示している窓だけが受け取り、割り当てや固定矢印より先に消費する。繰り返しも後方へ残さず、Enter/Esc とタブ切替の反復では働かない。
開く押下の残りは消費し、同じ Enter で決定しない。IME 変換中は受け取らない。マウス選択は追加しない。
native 動画でも、App に届いた修飾なしの上下左右・Enter・Esc は同じ選択処理へ渡す。決定の移動は既存の mouse_ring_nav へ返す。presenter が Esc をヘルプ・シーク表示・クリックで開いた左右パネルで先に使う場合は、それが先に閉じ、次の Esc でお気に入りの選択画面が閉じる。presenter の経路・状態は変更しない。egui 窓へ届いたキーも native 転送と固定 Esc より前に消費し、同じ押下を二重に扱わない。

## 操作カスタマイズの有効表示 (§21.11、未検証)

ジェスチャは画面の右ドラッグがジェスチャのときに働く。リングは画面の右ドラッグがリング、またはゲームパッドが有効なら働く。表の薄さと理由は現在の下書きから描き、登録・保存・実行の条件は変えない。重なりの勝者は断定せず、配送側の順を共有するスクリプト2操作だけの場合に限り画面ごとの先行操作を示す。

§1.1319: 設定に同一操作の同じキーが複数ある時は、実効キーの読み取りで2個目以降を無言で除く。保存済み文字列は、その操作のキーを書き換えるまで変更しない。キーを外す処理は、残った実効キーの再検査を行わない。


## 移動・ズーム・自由回転を元に戻す (§1.1391)

`FsResetView` は FsCommon / Press、既定キーなし、画像と動画の操作カスタマイズで共通 (K1)。
通常画像・見開き・連結・3D 写真・魚眼と傾き、分析モード、360 度画像、動画の拡大表示と 360 度表示の
リセットを、既存のダブルクリックや上バーと共用する。自動初期配置だけの場合は何もしない。
90 度回転・フィット・投影方式・連結の読書位置は保持する。
画像・分析・egui で描く通常動画の表示と 360 度のナビゲーターをドラッグ中（解放のコマを含む）は受け付けない。native の動画と 360 度の画面そのものはドラッグ中も受け付ける。メニューを開いている間の扱いは同じ画面のほかの表示操作（拡大・縮小など）と同じで、専用の判定は持たない。音楽・ページ一覧・編集・全画面ズームでは受け付けない。文字入力・IME・モーダルの扱いも共通の入力関門に従う。
既存操作の最後に受け、画像・動画ともキー反復は拒否する。操作スクリプトの許可表には含めない。
詳細は [reset-view-1391.md](reset-view-1391.md)。

## シークストリップ・音楽の波形の表示範囲 (§1.1297)

`VideoTimelineRangeNarrower` / `VideoTimelineRangeWider` は FsVideo / Press、既定キーなし、
操作カスタマイズの動画画面 / Always。音楽と動画の音声モードでは 1 行を短く / 長くし、
動画ではシークストリップの周辺範囲を狭く / 広くする。1 回につき 1 段、繰り返しは拒否する。
音楽は Ctrl+ホイールと同じ実行関数で、変わると「1 行 …」を通知し再生位置の行へ戻す (K1)。
文字入力・IME・モーダル・右クリックメニュー・ブックマーク窓・音量測定中は拒否する。音楽で VST の画面を表示中も行長は変更しない。
動画は場面・波形の周辺表示だけが対象で、閉じている・全体・別所有者・VST 表示中は拒否する (K2)。
有効な表示で端に達したときは値を変えず受理する。ホイールと同じ実行関数で HUD と表示を同期する。
スクリプトの許可表と RingActionId は増やさない。
同じキーを今ある操作と重ねたときは、native・egui とも最後に範囲操作を受け、今ある操作だけが動く (K1)。
既知の点として残す (統括の判断、2026-12-29): egui では、同じキーを今ある操作と範囲の操作 (または `FsPageJump*`) の
両方に付け、1 コマの間に「押す → 離す → 押す」が収まると、1 回目を今ある操作、2 回目を新しい操作が受けて両方動く
(`consume_action` は最初の押下だけを消費する)。native では 2 回とも今ある操作が受ける。egui で今ある操作どうしに
同じキーを付けた時も同じで、この変更で新しくできた違いではない。影響は範囲が 1 段変わる程度。

音楽の正本は `Settings.music_timeline_row_secs: u32`。欠落時は 30。
読み出しは `Settings::music_timeline_row_secs()` に集約し、10 / 15 / 30 / 60 / 120 以外は
30 秒で使うが保存値は直さない。唯一の入力 setter が変更時だけ再アンカーして 1 回保存する。
環境設定の古い draft に戻さず、設定の書き出しからは除外する。移行処理は設けない。
動画の保存は既存の `range_edited_at_save_generation` と終了時保存を保つ。

## 画像の複数ページ移動 (§1.1312)

`FsPageJumpBackSmall/ForwardSmall/BackMedium/ForwardMedium/BackLarge/ForwardLarge` は
画像だけの Press 操作、既定キーなし。方向と段は `KeyAction::page_jump()` で決める。
「進める」は右→左でも本の先へ動く (K2)。連結読みも対象。
Settings の `fullscreen_page_jump_{small,medium,large}_pages` は既定 10 / 100 / 500、
使用時に 1〜9999 へ丸める。読み込みでは保存値を直さず、大小を強制しない。
画像だけの列、見開き最低 2 枚、端で停止・端の知らせは既存のジャンプと共用する (K1)。
割合・固定枚数の既存 4 操作と上限 100 は維持する。今ある移動の操作と同時に届いたときは、今ある操作だけが動く。
キー反復・移動 ID・ページめくり待ち・スライドショーの扱いは FsFixedJumpNext と同じ。
スクリプトは B / IMAGE (末尾に 1 回だけ)、イベント不可。前面メニュー中の移動は拒否する。
設定の書き出し・読み込み・MCP も 1〜9999 を検査する。3 項目のアンカーは
`spread/page-jump-steps`。欄は最大表示の幅を固定し、動画の欄と幅計算を共用する。

## 本のページの元の場所 (§1.1345)

`GridJumpToFolder` は本棚の本を直接開いている一覧では「元の場所へ移動」として働く。
画像・動画の1件を対象とし、チェック中と全画面では出さない。右クリックと割り当てたキーは同じ入口を使う (K1)。
元の有無と記録は worker が調べ、記録なしと読み取り失敗は別の案内にする。
元が無ければコレクションと共通のダイアログでパスを見せ、移動しない。
ダイアログの Esc は閉じる固定入力、Enter は既定の実行を持たず、フォーカスされたボタンの egui 標準動作のみ。
検索結果等の「フォルダに移動」の意味と既定の割り当ては変えない。レーティング一覧、閲覧履歴、
スマートフォルダの最上位、サブフォルダ展開、ブックマーク一覧でも同じ右クリック項目を使える場合に
対応する `GridJumpToFolder` / `GridJumpToBookFolder` が効く。チェック選択中は対象外。
詳細は [設計 §4](book-page-origin-plan.md#4-移動の操作)。
