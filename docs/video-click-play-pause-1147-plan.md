# §1.1147 動画の画面のクリックで再生・停止する動きを設定で止める + 前面に出すクリックの扱いを直す

- 状態: 設計 (2026-12-18、ClaudeCode Opus 5.5)。実装は Codex (gpt-6.1-sol / high)、独立レビューは Astra (gpt-6.3-astra / high)。
- 発端: 5ch >>196「再生系画面での画面クリックが再生/停止になっているが、クリップインターバルがあったり画面のアクティブ化のために再生されたりと少し不便なため、クリック再生の無効化ができるといい」。利用者が 2026-12-18 に v6.4 へ入れると決定。
- バックログ: [next-release-backlog.md §1.1147](next-release-backlog.md)。

## 1. 今 (コードの読み)

### 1.1 クリックで再生・停止する入口

| 入口 | 場所 | 判定 |
| --- | --- | --- |
| native presenter (Windows の動画。フルスクリーン・窓の中・F12・複数ウィンドウ) | `src/app/native_video.rs` の `handle_native_video_mouse_button` 末尾。押下で `NativeVideoPointerDown::PlaybackClick` を記録し、離したとき 6 px 以内・500 ms 以内なら `handle_native_video_toggle_play_command` | VST3 の編集画面が見えている間 (`dsp_bridge.has_visible_editor()`)、右クリックメニュー表示中・閉じた直後、360 度・拡大のドラッグ中は除く。`event.double_click` (`WM_LBUTTONDBLCLK`) は捨てる |
| egui の動画 (native presenter を使わない経路、動画→音声モードなど) | `src/ui_fullscreen.rs` の `plan_fs_canvas_click` の `is_video` 分岐が `FsCanvasClickAction::ToggleVideo`、`apply_fs_canvas_click` で `player.toggle_play()` | タイル表示中・左右 25% のパネル帯は除く |

音楽の画面 (`GridItem::Audio` と動画→音声モード) は中央のタイムラインがクリックでシーク (`src/ui_music_timeline.rs`) で、操作バーの再生ボタン (`src/ui_music_panels.rs` の `MusicHudItem::Play`) は明示の操作。背景のクリックで再生・停止する経路は、実装担当がコードで全部挙げて確かめる (§5 の 1)。

### 1.2 報告の「間隔」

待ち時間は無い。2 回目の速いクリックは `WM_LBUTTONDBLCLK` になり捨てられるので、「止めてすぐもう一度クリックで再生」が効かない (推測。報告者には未確認)。今回の設定で「クリックでは操作しない」を選べば関係しなくなるので、ダブルクリックの扱いは変えない。

### 1.3 報告の「アクティブ化のために再生される」(リリース済みの不具合)

`src/video/native_window.rs` の presenter の `WM_MOUSEACTIVATE`:

- フルスクリーン (トップレベルの popup) は、非アクティブな窓へのクリックでだけ届くので、HTCLIENT 上の左クリックを無条件に `MA_ACTIVATEANDEAT` で捨てる。
- 窓の中の子窓 (`WS_CHILD`) は毎クリック届くので、`foreground_belongs_to_current_process_strict()` (前面の窓が **mIV のプロセス**か) が偽のときだけ捨てる。

前面が **mIV の別の窓** (複数ウィンドウモードの別の窓、F12 の別ウィンドウ、egui の別 viewport の窓など) のとき、子窓をクリックすると、前面の判定は「mIV」なので捨てられず、窓を前に出すと同時に再生・停止になる。問いは「この子窓が属するトップレベルの窓が、今アクティブか」なのに、プロセス単位で答えているのが原因。2026-05 の `4adf3fffd` から (リリース済み)。

タッチも同じ述語を使う: `src/video/native_window.rs` の presenter のタッチ処理が `native_touch_is_activation_tap(is_child, foreground_is_current_process, presenter_is_foreground)` (`src/video/native_touch.rs`) を呼び、子窓ではプロセス単位で「前に出すタップ」を判定する。タッチは本体のタップで再生・停止しない (操作部を出すだけ) が、前面が mIV の別の窓のとき、前に出すタップが操作バーのボタンに届き得る。

egui 側 (`ui_fullscreen.rs` の前面のクリックの判定) は、カーソルの下の窓のルート (`GetAncestor(.., GA_ROOT)`) と前面の窓を比べて「フォーカスを戻すクリック」を決めている (窓単位)。native の子窓だけがプロセス単位で、ずれている。

## 2. 方針

1. 設定を 1 つ足す: **「動画の画面のクリックで再生 / 一時停止する」** (既定 ON = 今のまま)。OFF のとき §1.1 の 2 か所で再生・停止しない。
2. 前面に出すクリックの判定を、子窓でも**窓単位**にする (設定とは別に直す。既定のままでも効く)。

## 3. 設定

- フィールド: `Settings::video_click_toggles_playback: bool`、`#[serde(default = "default_true")]`。旧設定に無いときは ON (今の挙動)。新しいキーなので移行は不要 (旧版は未知のキーを読まない)。`#[serde(default)]` だけにすると旧設定で OFF になるので使わない。
- 置き場所: 環境設定 → **動画** → 「再生」の段に、チェックボックス「動画の画面のクリックで再生 / 一時停止する」(anchor `video/click-play-pause`)。説明 1 行: 「OFF にすると、画面のクリックでは再生 / 一時停止しません。操作バーの再生ボタン、キー、リング、ゲームパッドはそのまま使えます。」
- 操作カスタマイズ → マウスボタンの「閲覧中の左クリック」の説明 (「動画・編集中・360 度表示のクリックと、タッチのタップは変わりません。」) に、「動画のクリックは 環境設定 → 動画 で変えられます。」を足す。
- 設定の書き出し・取り込みと MCP の `get_settings` / `set_settings`: `src/settings_transfer.rs` の **`prefs_export`** に `video_click_toggles_playback: bool => @prefs("動画の画面のクリックで再生 / 一時停止する", "video/click-play-pause", |_, _| true, plain, plain);` で登録する。`video_hw_decode` は `exclude` の中の `@prefs` (MCP だけで、書き出しの対象外) なので、その形は使わない (Astra 設計レビュー 1 回目 P1-2)。`prefs_export` なら書き出し・取り込み・`capture_stage1`・`stage1_validate` (MCP) に共通で展開される。
- ほかに登録が要る箇所 (Astra 1 回目 P2-4): `src/settings.rs` の `Default` (true)、環境設定の検索の索引 (`src/ui_dialogs/preferences/search_index.rs`、動画のページに新しい anchor と検索語)、`settings_transfer.rs` の非既定値の fixture と件数の網羅テスト、`settings_transfer/stage1.rs` の件数、操作カスタマイズ → マウスボタンの説明文を変えることで変わる既存のスナップショット (`src/ui_dialogs/preferences.rs` のテスト)。`preferences_snapshot` は clone なので個別の登録は要らない。
- 旧**設定ファイル**にキーが無いときは ON。旧**書き出しファイル**にキーが無いときは、取り込み先の今の値を保つ (既存の転送の規則)。MCP の設定表 (`docs/mcp-guide-settings-plan.md` の key と anchor の表) にも 1 行。
- HUD・キーには出さない。`KeyAction` も足さない (常に切り替える性質の設定ではなく、マウスの固定入力の可否。理由を `docs/keymap-spec.md` に書く)。

### 3.1 置き場所の判断 (採らなかった案)

- **「閲覧中の左クリック」(`FullscreenPrimaryClickMode`) を広げる案**: 採らない。この列挙は画像の「ページを送る / ダブルクリックで閉じる」で、動画に当てはまる値が無い (動画のダブルクリックは今は何もしない)。値を足すと画像と動画の組み合わせ (4 通り) を 1 つの列挙で表すことになる。また、この設定は操作カスタマイズの書き出し・取り込み (`src/operation_customize_share.rs`)・環境設定の 3 者の突き合わせ (`src/ui_dialogs/preferences.rs` の `initial_fullscreen_primary_click` と `prepare_preferences_edited_settings_for_commit`)・MCP の `set_operations` の配線を持ち、同じ配線を新しい値にも足すことになる。動画の設定は普通の `Settings` の bool なら、既存の環境設定の保存と `settings_transfer` の 1 行で書き出し・取り込み・MCP まで通る (CLAUDE.md の「既存機能と同じ経路に揃える」)。
- **操作カスタマイズ → マウスボタンに同じチェックボックスも置く案**: 採らない。2 か所に描くと、操作カスタマイズの書き出しに入るかどうかが置き場所で食い違う。説明文から動画の設定へ案内する。

## 4. 挙動

### 4.1 設定 OFF のとき

- native: 離したときの判定で、`click_like` かつ設定 ON のときだけ `handle_native_video_toggle_play_command` を呼ぶ。押下の記録 (`PlaybackClick`) は今のまま作る (止めるのは離したときの判定の 1 か所だけにし、押下側の分岐を増やさない)。設定は離したときに読む (設定の変更は環境設定の OK で確定するので、押してから離すまでに変わる組み合わせは扱わない)。
- egui: `plan_fs_canvas_click` の `is_video` 分岐で、設定 OFF なら `ToggleVideo` を作らず `FsCanvasClickAction::None` を返す (分岐の早期 return を保ち、画像のページ送り `PageSide` へは落とさない)。egui-winit はタッチから左ボタンの押下・離しも作るので、egui の動画ではタップも今は `ToggleVideo` になる。**設定 OFF はこのタップにも効かせる** (「画面のクリック・タップで再生 / 一時停止しない」)。タッチ由来かを見分けて分ける案は、入力の相関の仕組みを読み足すことになり、OFF を選ぶ利用者にとって分ける利点も無いので採らない (Astra 1 回目 P2-3 への判断)。native の動画のタッチは今も本体のタップで再生・停止しない (操作部を出す・左右のシーク) ので変わらない。
- 音楽の画面: Astra 1 回目の確認で、背景のクリックで再生・停止する入口は §1.1 の 2 か所で全部 (動画→音声モードは `FsFrameState.is_video` が true なので egui の分岐に入る)。純粋な音声 (`GridItem::Audio`) の既存の planner の経路 (`PageSide` になり得る) は今回変えない。タイムラインのクリックのシーク・操作バーの再生ボタンも変えない。

### 4.2 変えないもの

操作バーの再生ボタン (動画・音楽)、Space / Enter などのキー、リング・マウスジェスチャ・ゲームパッド・操作スクリプトの再生 / 一時停止、マウスボタンに割り当てた操作、native の動画のタッチ、タイル表示のクリック (`TileSeek`)、360 度・拡大のドラッグ、右クリックメニューを閉じるクリック、ダブルクリック (native は今も何もしない、egui は変形の解除)、ParkedLive の窓の左クリック (その窓へ戻る要求)、mIV Remote の操作 (Remote 側の画面が持つ)。

## 5. 前面に出すクリックの直し方

### 5.1 ParkedLive の復帰との関係 (Astra 1 回目 P1-1)

F12・複数ウィンドウの受け身の窓で動き続けている動画 (ParkedLive) は、presenter の左ボタンの押下を App が受けて、離しでその窓へ戻る要求 (`queue_native_video_parked_live_activation_request`、`src/app/native_video.rs` の `native_video_parked_live_input_window_id` の分岐) に変える。再生・停止には行かない。この窓の受け付けの所有者は detached の入力の表 (`src/key_input.rs` の `native_detached_targets`、種類 `NativeDetachedInputTargetKind::ParkedLive`) で、親の `ClientBoundary` は ParkedLive を外している (`src/app/detached_activation.rs`)。このクリックを `MA_ACTIVATEANDEAT` で捨てると、窓は OS の上で前面になっても viewer の context が切り替わらない。最初の案 (子窓は「ルートが前面でなければ捨てる」だけ) はこれを壊すので取り下げた。

### 5.2 直し方

子窓の HTCLIENT の左クリックの `WM_MOUSEACTIVATE` を、受けた時点の事実だけで次のように決める:

1. presenter のホスト (detached の入力の表に登録されたトップレベルの窓) が **detached の入力の表に受け身の受け付け先 (Parked / ParkedLive) として登録されている**とき: 今のまま捨てない (`MA_ACTIVATE`)。受け身の窓の最初のクリックは既存の所有者が「戻る」に変える。
2. それ以外で、`GetForegroundWindow()` が NULL でなく `GetAncestor(hwnd, GA_ROOT)` と等しいとき: 捨てない (今の普通のクリック)。
3. それ以外 (前面が NULL・他のアプリ・**mIV の別のトップレベルの窓**): 捨てる (`MA_ACTIVATEANDEAT`)。変わるのは「前面が mIV の別の窓で、この窓が受け身の受け付け先でない」ときだけ。

- 1 の問い合わせは、タッチがすでに使っている所有者 (`sink.detached_activation_host` の `Bound { allocation, .. }` と、`key_input` の `installed_hwnds` の該当の登録) を読むだけの関数を `src/key_input.rs` に 1 つ足す (書き換えない。状態を足さない)。タッチの `begin_native_media_touch` が見ている種類と同じものを読む。
- トップレベル (popup) は今のまま (無条件に捨てる)。実際に壊れているのは子窓だけなので、popup の判定は変えない。
- タッチ: `native_touch_is_activation_tap` / `native_touch_should_request_focus_claim` の子窓の引数を「プロセスが前面か」から 2・3 と同じ「自分のルートが前面か」に替える (引数名も替え、同じ意味を 2 つの綴りで持たない)。受け身の窓のタッチはすでに `NativeMediaTouchRoute::ActivateOnly` が所有するので 1 に当たる分岐は要らない。タッチは `WM_POINTERDOWN` の時点で前面を読むので、マウスと同じ時点の値である保証は無い (実機確認の項目に残す)。
- 判定はメッセージを受けたときに毎回読み、HWND や前の前面を覚えておかない。
- 窓の構成 (Astra 1 回目の確認): F12・複数ウィンドウは `DetachedViewerChild`、通常の窓は `MainWindowChild`、全画面は `FullscreenBorderless`。独立の HUD の窓は全画面だけで `WS_EX_NOACTIVATE`・`MA_NOACTIVATE`。VST3 の編集画面は別プロセス (今も捨てる)。自分のルートが前面の普通のクリックを新しい判定が捨てる根拠は見つからない (実機の前面の遷移は未確認)。
- 採らなかった案: (a) 前の前面を覚えて比べる (egui 側の `fs_prev_foreground_hwnd` の形) — `WM_MOUSEACTIVATE` の時点の前面は OS が渡す値で足りる。(b) 捨てずに押下へ「前に出すクリック」の印を付けて App で判定する — 押下を受ける操作バーの部品 (overlay の `primary_clicked`) まで印を見る必要が出て、入口が増える。(c) detached を全部外す — 窓の中の動画 (メインの窓) と同じ不具合が detached の能動の窓にも残る。

### 5.3 detached viewer リワーク中のルール

F12 の別ウィンドウ・複数ウィンドウの presenter の入力の受け付けに触れる。CLAUDE.md の「Detached viewer リワーク中のルール」に従い、(1) 着手前に `docs/detached-rework-plan.md` §2 を読む (2) 設計レビューで「症状パッチではなく構造的修正である」ことに Astra の合意を取る (3) `docs/detached-rework-plan.md` §11 に記録する。分類は BA-7 (入力が属する窓 = 所有者の判定をプロセスで代用していた。受け身の窓の受け付けは既存の所有者に残す)。HWND の捕捉の仕方 (BA-1) は変えない (自分の HWND からルートを引くだけ)。delay・retry・guard・追加の repaint は足さない。

## 6. 状態の組み合わせ (CLAUDE.md の簡素化の方針)

- 新しい状態は設定の bool 1 つ。押下の記録・前面の判定に新しい状態を足さない (受け身の受け付け先かは既存の detached の入力の表を読むだけ)。
- egui の動画のタップをクリックと分けず、同じ設定で止める (見分ける仕組みを足さない)。
- 設定は離したときに読むだけで、押下中の変更などの組み合わせは扱わない。
- 前面の判定は 1 つの関数にまとめ、マウスとタッチで同じものを使う。
- まれな失敗は割り切り (ログ + 通知)。この変更に新しい失敗の経路は無い。

## 7. テスト (handler-level。旧コードで落ちるものを含める)

1. native: `handle_native_video_mouse_button` に押下・離しを渡し、設定 OFF で再生状態が変わらず、押下の記録 (`native_video_pointer_down`) が解放される。ON で今どおり変わる。OFF でも明示の再生コマンド (`VideoPlayPause` のキー・操作バーのコマンド) は効く。`src/app/native_video/context_menu_tests.rs` の既存の形 (`PressTimeForTest`) を使う。
2. egui: `src/ui_fullscreen/double_click_close_tests.rs` の実 handler (`Canvas::merge`) を使い、動画の本体・動画→音声モードの背景・純粋な音声の画面で、OFF のとき再生状態が変わらず、ページも送らない (`PageSide` に落ちない)。ON で今どおり。`plan_fs_canvas_click` 単体の `canvas_move_745_video_keeps_legacy_playback_click_action` の形も OFF の版を足す。
3. 設定: 旧設定 (キーが無い) を読むと ON、書き出し・取り込みで false が往復する、旧書き出しファイル (キー無し) の取り込みで今の値が保たれる、MCP の `set_settings` で変えられる (`settings_transfer` の網羅テストに乗せる)。環境設定の検索で新しい項目が見つかる。
4. 前面の判定: `WM_MOUSEACTIVATE` の処理が実際に呼ぶ判定を、(子窓か, HTCLIENT か, 左か, 前面, ルート, 受け身の受け付け先か) を受ける純粋な関数に抜き出し、本番の wndproc がその関数を呼ぶ形にする。(a) 前面 NULL → 捨てる (b) 前面 = 自分のルート → 捨てない (c) 前面 = 同じプロセスの別の窓 → 捨てる (**旧コードで落ちる**) (d) 他のアプリ → 捨てる (e) 受け身の受け付け先 → 前面が別の窓でも捨てない (f) 右・中ボタン・非クライアント領域は今どおり (g) popup は今どおり。タッチの `native_touch_is_activation_tap` / `native_touch_should_request_focus_claim` も同じ前面の場合分け。
5. ParkedLive: 受け身の窓への最初の左クリック (押下・離し) で、戻る要求がちょうど 1 件、再生の変更が 0 件 (既存の `src/app/tests.rs` の ParkedLive の down/up のテストより上流、前面の判定を通す形で。上流から通せない部分は 4 の (e) で固定する)。
6. 環境設定の動画のページ (新しいチェックボックス) と操作カスタマイズ → マウスボタン (説明文) のスナップショットを更新・追加する。

## 8. 文書

- マニュアル: `htdocs/mimageviewer/manual/video.html` の操作表「画面クリック」の行に「環境設定 → 動画 で止められます」、前面に出すクリックの説明 (別のウィンドウから戻るクリックは再生 / 一時停止しない)。`manual/settings.html` の動画の設定と操作カスタマイズ → マウスボタンの説明。音楽 (`music.html`) は §5 の 1 で背景のクリックの経路があった場合だけ。
- 設計文書: `docs/video-architecture.md` の `WM_MOUSEACTIVATE` の節 (子窓の判定を窓単位に)、`docs/keymap-spec.md` の動画の「マウス左クリック」の行 (設定と、`KeyAction` を足さない理由)、`docs/spec.md` の設定の表、`docs/mcp-guide-settings-plan.md` の表、`docs/detached-rework-plan.md` §11。
- 製品ページのカードは変えない (小さな設定の追加)。

## 9. レビュー記録

- 設計レビュー 1 回目 (Astra gpt-6.3-astra / high、2026-12-18、dd97c9f8b): 要再設計。P1-1 受け身の窓 (ParkedLive) の復帰クリックを捨てると戻れなくなる → §5.1・§5.2 で受け身の受け付け先は今のまま残す形に改めた。P1-2 `video_hw_decode` の形 (`exclude` の `@prefs`) では書き出しに入らない → `prefs_export` に登録 (§3)。P2-3 egui の動画のタップも `ToggleVideo` になる → OFF はタップにも効かせると判断 (§4.1)。P2-4 登録の漏れ → §3 に列挙。P2-5 前面の判定のテストが本番の判定を通らない → §7 の 4・5。P3 (ダブルクリック・タッチの記述の精度) → §4.2。detached の合意: 1 回目の案全体には不合意 (`GA_ROOT` による同定自体は構造的と評価)、受け身の窓の復帰を既存の経路に残す設計なら合意できる、とのこと → 2 回目で確認する。
