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
- 設定の書き出し・取り込みと MCP の `get_settings` / `set_settings`: `src/settings_transfer.rs` の表に `@prefs("動画の画面のクリックで再生 / 一時停止する", "video/click-play-pause", |_, _| true, plain, plain)` で登録する (`video_hw_decode` と同じ形)。MCP の設定表 (`docs/mcp-guide-settings-plan.md` の key と anchor の表) にも 1 行。
- HUD・キーには出さない。`KeyAction` も足さない (常に切り替える性質の設定ではなく、マウスの固定入力の可否。理由を `docs/keymap-spec.md` に書く)。

### 3.1 置き場所の判断 (採らなかった案)

- **「閲覧中の左クリック」(`FullscreenPrimaryClickMode`) を広げる案**: 採らない。この列挙は画像の「ページを送る / ダブルクリックで閉じる」で、動画に当てはまる値が無い (動画のダブルクリックは今は何もしない)。値を足すと画像と動画の組み合わせ (4 通り) を 1 つの列挙で表すことになる。また、この設定は操作カスタマイズの書き出し・取り込み (`src/operation_customize_share.rs`)・環境設定の 3 者の突き合わせ (`src/ui_dialogs/preferences.rs` の `initial_fullscreen_primary_click` と `prepare_preferences_edited_settings_for_commit`)・MCP の `set_operations` の配線を持ち、同じ配線を新しい値にも足すことになる。動画の設定は普通の `Settings` の bool なら、既存の環境設定の保存と `settings_transfer` の 1 行で書き出し・取り込み・MCP まで通る (CLAUDE.md の「既存機能と同じ経路に揃える」)。
- **操作カスタマイズ → マウスボタンに同じチェックボックスも置く案**: 採らない。2 か所に描くと、操作カスタマイズの書き出しに入るかどうかが置き場所で食い違う。説明文から動画の設定へ案内する。

## 4. 挙動

### 4.1 設定 OFF のとき

- native: 離したときの判定で、`click_like` かつ設定 ON のときだけ `handle_native_video_toggle_play_command` を呼ぶ。押下の記録 (`PlaybackClick`) は今のまま作る (止めるのは離したときの判定の 1 か所だけにし、押下側の分岐を増やさない)。設定は離したときに読む (設定の変更は環境設定の OK で確定するので、押してから離すまでに変わる組み合わせは扱わない)。
- egui: `plan_fs_canvas_click` の `is_video` 分岐で、設定 OFF なら `ToggleVideo` を作らず `FsCanvasClickAction::None` を返す。画像のページ送り (`PageSide`) の分岐へは落とさない。
- 音楽の画面: §5 の 1 で背景のクリックで再生・停止する経路が見つかれば、同じ設定で止める。タイムラインのクリックのシークは変えない。

### 4.2 変えないもの

操作バーの再生ボタン (動画・音楽)、Space / Enter などのキー、リング・マウスジェスチャ・ゲームパッド・操作スクリプトの再生 / 一時停止、マウスボタンに割り当てた操作、タッチのタップ、タイル表示のクリック、360 度・拡大のドラッグ、右クリックメニューを閉じるクリック、ダブルクリック (今も何もしない)、mIV Remote の操作 (Remote 側の画面が持つ)。

## 5. 前面に出すクリックの直し方

1 つの判定にまとめる: presenter の窓 `hwnd` について「`GetForegroundWindow()` が NULL でなく、`GetAncestor(hwnd, GA_ROOT)` と等しい」を `presenter_root_is_foreground(hwnd)` として `src/video/native_window.rs` に置く。

- `WM_MOUSEACTIVATE`: 子窓は `eat = want_eat && !presenter_root_is_foreground(hwnd)`。トップレベル (popup) は今のまま (無条件に捨てる。実際に壊れているのは子窓だけなので、popup の判定は変えない)。
- タッチ: `native_touch_is_activation_tap` / `native_touch_should_request_focus_claim` の子窓の引数を「プロセスが前面か」から「自分のルートが前面か」に替える (関数の引数名も替え、同じ意味を 2 つの綴りで持たない)。popup 側の `presenter_is_foreground` は今のまま。
- NULL (他のアプリから戻る途中) は「前面でない」→ 捨てる、で今と同じ。前面が自分のルートのときの普通のクリックは捨てない、で今と同じ。変わるのは「前面が mIV の別のトップレベルの窓」のときだけ (捨てる = 前に出すだけで再生・停止しない)。egui 側の判定 (窓単位) と同じになる。
- 判定はメッセージを受けたときに毎回読み、HWND を覚えておかない (状態を足さない)。
- 実装担当が確かめること: (a) 窓の中の動画の HUD の窓 (`WS_EX_NOACTIVATE`) が前面になり得ないこと、なり得るならルートとの関係。(b) `foreground_belongs_to_current_process_strict` のほかの呼び出し元 (同じ問いに使っていないか。違う問いならそのまま)。(c) F12 の別ウィンドウと複数ウィンドウモードの窓で、presenter が子窓になる場合とトップレベルになる場合。
- 採らなかった案: 前の前面の窓を覚えておいて比べる (egui 側の `fs_prev_foreground_hwnd` と同じ形) — `WM_MOUSEACTIVATE` の時点の前面は OS が保証する値なので、覚える状態は要らない。プロセス判定に「別の窓なら」の例外を足す — 同じ問いに述語が 2 つになる。

### 5.1 detached viewer リワーク中のルール

F12 の別ウィンドウ・複数ウィンドウの presenter の入力の受け付けに触れる。CLAUDE.md の「Detached viewer リワーク中のルール」に従い、(1) 着手前に `docs/detached-rework-plan.md` §2 を読む (2) 設計レビューで「症状パッチではなく構造的修正である」ことに Astra の合意を取る (3) `docs/detached-rework-plan.md` §11 に記録する。分類は BA-7 (入力が属する窓 = 所有者の判定をプロセスで代用していた)。HWND の捕捉の仕方 (BA-1) は変えない (自分の HWND からルートを引くだけ)。delay・retry・guard・追加の repaint は足さない。

## 6. 状態の組み合わせ (CLAUDE.md の簡素化の方針)

- 新しい状態は設定の bool 1 つ。押下の記録・前面の判定に新しい状態を足さない。
- 設定は離したときに読むだけで、押下中の変更などの組み合わせは扱わない。
- 前面の判定は 1 つの関数にまとめ、マウスとタッチで同じものを使う。
- まれな失敗は割り切り (ログ + 通知)。この変更に新しい失敗の経路は無い。

## 7. テスト (handler-level。旧コードで落ちるものを含める)

1. native: `handle_native_video_mouse_button` に押下・離しを渡し、設定 OFF で `handle_native_video_toggle_play_command` が走らない (再生状態が変わらない)、ON で今どおり変わる。`src/app/native_video/context_menu_tests.rs` の既存の形 (`PressTimeForTest`) を使う。
2. egui: `plan_fs_canvas_click` に動画の本体のクリックを渡し、OFF で `None` (`PageSide` でもない)、ON で `ToggleVideo`。`src/ui_fullscreen/initial_placement/tests/viewport_input/canvas_click.rs` の `canvas_move_745_video_keeps_legacy_playback_click_action` と同じ形。
3. 動画→音声モードと `GridItem::Audio` の画面で、OFF のとき背景のクリックで再生状態が変わらないこと (§5 の 1 で見つけた経路があればその経路で)。
4. 設定: 旧設定 (キーが無い) を読むと ON、`settings_transfer` の書き出し・取り込みで値が往復する、MCP の `set_settings` で変えられる (既存の `settings_transfer` の網羅テストに乗る形)。
5. 前面の判定: 判定を純粋な関数 (`is_child`, `foreground`, `root`) で書き、(a) 前面 NULL → 捨てる (b) 前面 = 自分のルート → 捨てない (c) 前面 = mIV の別の窓 → 捨てる (**旧コードで落ちる**) (d) popup は今どおり、をテストする。タッチの `native_touch_is_activation_tap` も同じ 4 通り。`src/test_native_focus.rs` の差し替えを使えるならそれで。
6. 環境設定の動画のページのスナップショット (`tests/ui_snapshot.rs`) を更新する (該当があれば)。

## 8. 文書

- マニュアル: `htdocs/mimageviewer/manual/video.html` の操作表「画面クリック」の行に「環境設定 → 動画 で止められます」、前面に出すクリックの説明 (別のウィンドウから戻るクリックは再生 / 一時停止しない)。`manual/settings.html` の動画の設定と操作カスタマイズ → マウスボタンの説明。音楽 (`music.html`) は §5 の 1 で背景のクリックの経路があった場合だけ。
- 設計文書: `docs/video-architecture.md` の `WM_MOUSEACTIVATE` の節 (子窓の判定を窓単位に)、`docs/keymap-spec.md` の動画の「マウス左クリック」の行 (設定と、`KeyAction` を足さない理由)、`docs/spec.md` の設定の表、`docs/mcp-guide-settings-plan.md` の表、`docs/detached-rework-plan.md` §11。
- 製品ページのカードは変えない (小さな設定の追加)。

## 9. レビュー記録

(設計レビュー・実装レビューの結果をここに追記する。)
