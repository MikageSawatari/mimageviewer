# VST3 プラグイン統合設計 (v0.9.0)

> **現況ステータス (2026-07-26 コード確認)**
>
> - 1 chain = 1 bridge process。全 `PluginSlot` が最初の slot の `Arc<Bridge>` を共有し、
>   `DspBridge::process_block` の音声 IPC は chain 全体で 1 roundtrip。
> - chain 内 plugin crash は chain bridge 全体へ波及し得る。per-plugin process isolation はない。
> - shared memory / Win32 mapping は `src/video/dsp/bridge.rs`、chain/slot/audio entry は
>   `src/video/dsp/mod.rs`、Rust GUI owner は `src/video/dsp/gui.rs` に実装済み。
> - plugin editor は bridge 内で slot ごとに lazy 生成される STA thread を持つ。
> - PLAYING / preroll とも raw pending は 5 秒 cap で back-pressure を返す。
> - 後半の 2026-05 migration note は実装履歴。直近の手動検証状況は未確認。

## 1. ゴール (v0.9.0 スコープ)

動画音声に **VST3 プラグインのチェーン** (複数プラグインを直列接続) を挿入して、
加工後の音声をスピーカーに出力する。LUFS 測定 + EQ + コンプ等の組み合わせを想定。

初期の設計判断は、リポジトリ内の
[chain bridge 再設計履歴](archive/vst3/vst3-chain-bridge-redesign.md) と後段の migration note に残す:

- **C++ bridge プロセス** (= `mimageviewer-vst3-host.exe`) で VST3 SDK を扱う。
  Rust 本体とは stdin/stdout (制御) + shared memory + named event (音声)。
- **Phase 0b は完成済み**。`crates/vst3-host/` (C++) と
  `crates/vst3-host-tester/` (Rust 検証用 GUI) が動作確認済み。
- **v0.9.0 はチェーン (複数プラグイン) 対応**。chain 全体を 1 bridge 子プロセスで
  動かし、`audio-pump` は 1 回の IPC で chain 順処理を依頼する。プラグインクラッシュは
  chain bridge 全体へ波及し得る。
- **チェーン長の実用上限**: IPC は chain ごとに 1 roundtrip だが、bridge 内の plugin DSP
  処理時間は slot 数と plugin 負荷に依存する。固定個数ではなく audio budget / perf log で判断する。
- **デフォルト OFF**。利用者は少数想定。環境設定で ON にしたときに初回スキャン。
- **プラグインインスタンス永続化**。アプリ起動中ずっと bridge 群を握り、動画切替で
  再ロードしない (= EQ カーブや LUFS の積算が動画切替で消えない)。
- **プラグイン GUI はフルスクリーン再生中だけ最前面**。動画フルスクリーンが
  focus を持つ間は VST GUI host と bridge-owned plugin surface の両方を TOPMOST
  にし、Alt+Tab 等で他アプリへ切り替えたら NOTOPMOST に戻す。再度フルスクリーン
  に focus が戻ったら動画の上へ復帰する。

## Fullscreen focus handoff (2026-05)

VST editor windows are native windows owned by the bridge process. When a plugin
editor has focus, fullscreen keyboard shortcuts must stay inactive so the plugin
can receive keys. If the user clicks the fullscreen video/image area, mIV
reclaims focus for that native fullscreen window with `SetForegroundWindow` /
`SetActiveWindow` / `SetFocus` and also sends `ViewportCommand::Focus`. While
at least one VST editor window is actually visible (and not minimized), fullscreen
background clicks are treated as
focus-restoration clicks and suppressed until the primary button is released.
Playback control in that mode should use keyboard commands such as `Enter`,
which avoids accidentally toggling play/pause when the user's intent is to move
focus away from a plugin editor. If a key event is delivered to the main
viewport instead of the fullscreen viewport during this handoff, mIV forwards
the fullscreen shortcut keys through the same fullscreen key handler before the
main-grid shortcut gate can discard them. The VST3 manager panel itself is not
treated as a modal dialog for fullscreen media shortcuts, so video keys still
work while the panel is open.
The handoff check stores the previous frame's Win32 foreground HWND and compares
that value against the clicked fullscreen HWND rather than only trusting
`viewport().focused`, because cross-process owner windows can keep egui's focus
  flag true and a click can activate fullscreen before the click handler observes
  the foreground window.
The native Win32 focus call is only made when the previous/current foreground
state shows that fullscreen actually needs to reclaim focus, and the call is
rate-limited. Plain fullscreen clicks where `GetForegroundWindow()` already
matches the fullscreen HWND must not call `SetForegroundWindow`/`SetFocus`,
because repeated no-op focus calls can briefly stall the Windows input queue and
show up as simultaneous audio/video hitches.

### §1.901 実際の編集画面の可視性 (2026-12-05、未取り込み・実行未確認)

`ui_fullscreen.rs` と `app/native_video.rs` の背景クリックは、保存された一斉表示トグル
`settings.vst3_gui_visible` ではなく `DspBridge::has_visible_editor()` を読む。保存値は次の表示操作の既定として維持する。
既存 `EditorUiSnapshot` に全 slot の登録 container HWND→bridge PID を追加する。従来の `hwnds` / `hwnd_pids`
(表示要求中の editor の allowlist) は変えない。全登録集合も同じ inner lock 下で捕捉し、revision・候補の再照合後に一括公開する。
新規 attach は `ensure_slot_gui_attached_inner` が各 HWND を slot に保存した直後に公開する。
一括表示の完了まで待たないため、後続 slot の GUI サイズ問い合わせ/attach が未完了でも、表示済みの窓を読める。
公開時は既存の同期 IPC guard と inner lock を解放済みで、既存と同じ inner → 解放 → Win32 照会 → inner → snapshot write の順序を守る。
初回 attach は一括/個別表示と音響調整の既存 worker 上で処理し、入力側の処理量・lock 順序・IPC は増やさない。
追加分は新規 attach ごとの候補コピー/再照合と短い Arc 差し替え 1 回で、既存 HWND の表示切替や HUD raise hook は増やさない。snapshot write lock 下で Win32 照会や IPC は行わない。
入力側は短い read lock で Arc を clone した後、lock 外で `IsWindow`・PID 一致・`IsWindowVisible`・非最小化を照会する。
slot の表示要求を実際の可視性と見なさないため、非同期 show/hide の適用待ちや × の通知回収前も OS の状態を使う。
同期 IPC・ファイル I/O・DSP inner lock の取得・待機・新しい可視フラグは足さない。既存の通知と登録 HWND で足りるため C++ / protocol の変更は不要。

入口と寿命の棚卸し:
- 個別表示/非表示 (管理パネル・native HUD)、一括表示/非表示 (共有操作・全画面のパネル)、チェーンの復元は既存 DspBridge 経路で登録を更新する。
- × (`GuiUserHidden` / `pump_gui_signals`)、全画面終了、slot 削除、無効化/bridge 障害は既存の refresh / 空 snapshot 公開を使う。隠して保持中の HWND も登録には残す。
- `attach_slot_gui_hidden` と `set_gui_hwnd` も登録更新へ接続する。Remote の時計なし配信は `remote_ipc/ui.rs::remote_clockless_audio_processing` でローカルと同じ `self.dsp_bridge` を共有するため、そのユーザー VST の実際の窓も同じ判定対象になる。音響調整はユーザー VST と別 DspBridge を持つので、この判定へ混ぜない。
- 静止画と native 動画の背景入力だけが今回の consumer。キー・ゲームパッド・Remote の明示的なページ送り/再生操作には背景クリックの抑止を加えない。
- viewer context が変わっても同じユーザー VST chain の実際の窓を読む。detached の述語・viewport 経路や既存 foreground 判定は変更しない。

単純化: 一括表示トグルを各 close 時に書き戻す方法は保存値の意味を変え、非同期の表示待ちも表せないため採らない。
既存 snapshot の窓登録と OS の可視状態を使い、別の pending / rollback / 再試行の状態を持たない。
`vst_visible_901_*` は両実ハンドラの保存値 true / false × 実可視 0 / 1、窓なし、OS hide / destroy、PID 不一致、複数窓・別 chain と登録削除を検査する。
`vst_visible_901_show_all_publishes_first_editor_before_later_attach_finishes` は実際の一括表示/attach 経路を通し、後続 slot の問い合わせと attach をそれぞれ保留した間も最初の窓が登録済み・可視で、照会後に lock が残らないことを検査する (fixture からの snapshot 公開なし)。
既存 §1.899 / §1.906 の F2 fixture も空 region・非 activation の editor 窓で実可視を明示する。ビルド・テスト・実機は設計担当へ引き継ぐ。

## HUD overlay HWND と VST 前後関係 (v0.9.0+ 後期、CP1-8)

VST editor は presenter HWND の owned + TOPMOST だが、Windows の owner rule で
owned は owner より常に手前。そのため presenter HWND の DComp tree に描画していた
HUD バー / シークバー / hover thumbnail は VST GUI の裏に潜っていた。

解決策として、HUD overlay を独立 top-level HWND `HudOverlayWindow` として presenter
HWND と同じ owner (= presenter HWND) の sibling 配置にし、VST GUI と並ぶ z-order
group に入れる。両方 `WS_EX_TOPMOST`、HUD を後勝ちで `HWND_TOPMOST` に再アサート
することで VST より前に出す。構造・要求経路・許可判定の正本は
[video-architecture.md](video-architecture.md) の「HUD overlay HWND」節
（「Z-order 再アサート」「Region 計算とアクティベーション検出」）を参照。

**Z-order ポリシー (= HUD raise burst)**:

VST z-order が変動する各経路 (`set_all_guis_topmost` / `set_all_guis_visible_blocking`
/ `set_all_guis_app_active` / `send_chain_z_order` / `show_slot_gui` (sync/async) /
`hide_slot_gui` / `user_hide_slot_gui` / `remove_plugin` / `disable_with_reason`) の
末尾で `DspBridge::fire_hud_raise_hook` が `AtomicBool` latest-value latch を set → App
`update` が `swap(false)` で coalesce し、fullscreen 中の `VideoPlayer::request_hud_raise()`
を 1 回呼ぶ → bounded render command と pump control を経て、pump が
**即時/16ms/50ms の short retry burst** で `SetWindowPos(hud, HWND_TOPMOST)` を呼ぶ。
非同期 VST IPC の z-order 反映を拾うための retry 設計。

加えて render の **50ms 周期 cursor polling** が pump の latest observation を評価する。
`cursor_input_owned` が true で、cursor が presenter client rect 内かつ activation zone
(= 画面上下端の hover 検出帯) 内にある場合、同じ raise burst を要求する。
VST 側に入力所有がある領域では、この polling による HUD 復帰は保証されない。

HUD wndproc の `WM_WINDOWPOSCHANGING` は、`SWP_NOZORDER` がなく、`hwndInsertAfter` が
`HWND_TOP` / `HWND_TOPMOST` の場合に `RequestRaiseHud` を流す best-effort safety net。
`SWP_NOZORDER` 付きの geometry 通知では要求を生成せず、`DefWindowProcW` は従来どおり呼ぶ。
移動・サイズ変更のない HUD 自前 raise のみに `SWP_NOSENDCHANGING` を付け、自己通知から
次の burst が再予約されることを防ぐ。geometry／DPI／ShowWindow／presenter／VST の操作には広げない。
外部由来の通知・VST hook・hover polling、foreground／transition permit／window epoch の
判定と上記 burst は維持する。これは不要な HUD 前面化の繰り返しの修正であり、点滅との因果は未確定。

**Raise skip 条件 (allowlist 判定、`foreground_allows_hud_raise`)**:

各 raise burst deadline 実行直前に `NativeWindowHost::try_raise_hud_to_top()` を通って
allowlist チェックする (= command / event / polling のすべての raise 経路で同じ判定)。
**foreground HWND** を以下で判定:

- **許可**: `presenter HWND` / `HUD HWND` / `main HWND` の既知 mIV HWND 3 つ、または
  `EditorUiSnapshot.hwnds` (= 現在 visible な editor container HWND) に含まれる HWND
  (`GA_ROOT` で正規化、`IsWindow` + `IsWindowVisible` で stale 排除)
- **skip**:
  - file dialog 等 plugin 外の top-level: foreground 自身も `GA_ROOT` も editor allowlist に
    無いので不一致で skip。
  - editor が foreground のまま出る右クリックメニュー / 独自 popup: `GetLastActivePopup(editor)`
    が editor 自身以外を返した場合に skip (= **best-effort**、すべての plugin 実装で
    last-active-popup が正しく返るとは限らない。検証で取りこぼしが出た場合は将来的に
    `EnumWindows` で bridge process の visible top-level を列挙する fallback を追加する想定
    だが、現状は `GetLastActivePopup` のみ実装)。
  - mIV の設定ダイアログ等の未登録 mIV HWND、別 process foreground: 既知 HWND と
    editor allowlist の両方に該当しないので skip。

**`GA_ROOTOWNER` は使わない** — editor を owner にする modal popup を辿ると editor 本体に
戻るため誤許可リスクがある。`GA_ROOT` までで止める。

`foreground_belongs_to_miv_or_bridge` は editor の HWND→PID 登録と bridge PID 集合を
同じ snapshot から読み、共通の `foreground_ui_group` 分類を使う。登録 editor と bridge の
別 popup は区別する。HUD raise の `foreground_allows_hud_raise` は editor HWND allowlist を
使い、foreground 分類と raise 許可の判定目的を分ける。

**`current_gui_owner_hwnd` の fullscreen 強制**:

`DspBridge::fullscreen_owner_hwnd: AtomicU64` を fullscreen 中だけ presenter HWND に
セットする。`current_gui_owner_hwnd` はこの値を最優先で返すことで、cursor 依存の
`WindowFromPoint` 経路よりも先に presenter HWND を確定させる (= cursor が VST 上にあると
HUD HWND を `WindowFromPoint` が拾って VST が HUD owned になり、目的逆転するのを防ぐ)。
HUD HWND は `set_hud_hwnd` で別系統に登録し、**`current_gui_owner_hwnd` の候補からは
絶対に出ない**。

**editor UI snapshot の更新タイミングと公開順序**:

`EditorUiSnapshot` は全登録 editor HWND→bridge PID 対応、可視 editor HWND の集合とその PID 対応、稼働中 bridge PID の
集合を一つの不変値に持つ。共有先は `Arc<RwLock<Arc<EditorUiSnapshot>>>`。slot add / show /
hide / user_hidden / remove / bridge disconnect / 一括 visibility 変更で
`refresh_editor_hwnds_snapshot()` が再構築する。editor 集合には `gui_visible == true` かつ
`IsWindow` で生存する HWND だけを含める (`gui_hwnd` は hidden 後も残る)。

refresh は `DspBridgeInner` の lock 下で revision と候補を取得し、lock 外で `IsWindow` を
検査して次の不変値を作る。再度 inner lock 下で revision・editor 候補・bridge PID 候補を
検証し、一回の短い write lock で Arc を差し替える。古い refresh は公開しない。
`disable_with_reason` は同じ inner lock 下で revision を進め、空 snapshot を公開する。
reader は短い read lock で Arc を clone し、lock を離してから Windows API や別 lock を使う。
公開中の reader は swap の完了を待って完全な snapshot で分類し、`try_read` の失敗分岐はない。
inner lock を保持して `IsWindow` や `hud_raise_hook` は呼ばない。

**フォールバック**: 環境変数 `MIV_HUD_OVERLAY=0` で HUD 経路を無効化できる。HUD HWND 作らず、
従来通り egui overlay を presenter HWND の DComp tree に attach する経路 (= CP8 以前と等価)。
万が一の regression の retreat 用。

## Editor chrome resize rules (2026-05)

The bridge-owned VST editor surface uses a custom dark title area above the
plugin child HWND. The title area includes a left-side power button that toggles
the slot bypass state through the same Rust `DspBridge::set_bypass` path used by
the VST3 playback panel, so the setting is persisted in `settings.db` and the
normal PDC auto-bypass guard still applies. The right side shows the current
plugin-reported latency as a separate `ms` readout next to the close button; the
readout is repainted when the bridge observes `kLatencyChanged`. The right-side
close button hides only that plugin editor and marks the slot `user_hidden=true`.

When the user resizes the outer editor frame, the bridge
first asks `IPlugView::checkSizeConstraint` and snaps the outer frame back to
the plugin-approved client size before calling `IPlugView::onSize`. Plugin
initiated `IPlugFrame::resizeView` calls are accepted unless a native
WM_ENTERSIZEMOVE resize session is actively in progress; a stale WM_SIZE
timestamp alone is not enough to suppress them, because many editors implement
their own resize handle inside the plugin view. Resize-path redraws only
invalidate the affected HWNDs and let the normal message pump repaint them; they
do not use synchronous `RDW_UPDATENOW`, which can make native resize drags wait
for plugin relayout/paint work on every mouse step.

## 2. 全体構成 (chain bridge 移行後 = v0.9.0 現行)

⚠️ **2026-05 に「1 bridge per plugin」→「1 bridge per chain」へ移行済**。本書末尾の
「2026-05 chain bridge note」セクションは plan として書かれているが、実装は完了して
いる ([archive/vst3/vst3-chain-bridge-redesign.md](archive/vst3/vst3-chain-bridge-redesign.md) も同じ)。
以下の図は移行後の現状。

```
mimageviewer-core.exe (Rust)
├─ DspBridge (ユーザー VST 共有 singleton, src/video/dsp/mod.rs)
│   ├─ Vec<PluginSlot>          ← チェーン (順番が音声適用順)
│   │   ├─ Slot[0]: bridge: Arc<Bridge> ──┐
│   │   ├─ Slot[1]: bridge: Arc<Bridge> ──┤  全 slot が同じ Arc を共有
│   │   └─ ...                            ┘  (= 1 bridge プロセスが全プラグインを host)
│   └─ active_slot_count (atomic): bypass=false の Loaded 個数
├─ DspProcessingCoordinator (src/video/dsp/coordinator.rs)
│   └─ ローカル pump / リモート (session, generation) の host 操作をブロック単位で調停
├─ src/video/audio.rs: audio-pump thread が local DspBridge::process_block を呼ぶ。
│   bridges を Arc::ptr_eq で dedup するため、N 個のプラグインがあっても
│   IPC roundtrip は **1 回だけ** (= bridge 内部で chain 順に処理して 1 回で返す)
├─ src/video/dsp/gui.rs: プラグイン GUI ホスト (Win32 子ウィンドウ)
│   - フルスクリーン中は WS_EX_TOPMOST で動画の手前に維持
│   - 各スロットが個別の HWND を持つが、すべて同じ bridge プロセス内で生成される
└─ Settings (settings.db、SQLite):
    - vst3_enabled: bool (default false)
    - vst3_plugins: Vec<Vst3PluginEntry>  ← チェーン定義
    -   .path: String
    -   .bypass: bool
    -   .state: Option<Base64<...>>  (= IComponent::getState chunk)
    -   .user_hidden: bool
    -   .gui_pos / .gui_size: Option<...>
    - vst3_gui_visible: bool  (再生中パネルの全体表示状態)
    - vst3_panel_pos: Option<[f32; 2]> (再生中パネル位置)
    - vst3_chain_slots: 10 個のチェーンプリセット

bridge 子プロセス (chain bridge):
vendor/vst3-host/mimageviewer-vst3-host.exe (C++ bridge)
├─ **1 プロセス = 1 チェーン全体** (= mIV プロセスとは隔離されている、
│   ただしチェーン内のプラグインクラッシュは bridge 全体を落とす可能性あり)
├─ stdin/stdout: 制御 (length-prefixed JSON: open_audio_pipe / add_plugin_to_chain
│   / remove_plugin / move_plugin / set_bypass / show_gui / query_state / restore_state)
├─ Shared memory: 2 本の SPSC ring (in/out, f32 stereo)
│   bridge 内部の audio_loop が `input → loader[0] → loader[1] → ... → output` で
│   in-place chain 処理する (= 中間バッファは bridge 側のメモリ)
└─ Named events: sig_in / sig_out で同期

include_bytes! でメイン exe に埋め込み、初回 enable 時に
%APPDATA%\mimageviewer\vst3\hosts\<host+CRT SHA256>\mimageviewer-vst3-host.exe へ展開
(PDFium / Susie ワーカー / FFmpeg DLL と同パターン)
```

通常版のhost／CRTは内容hash別ディレクトリへ抽出する。CRT4本は非検索subdir `vcrt/` に置き、
System32の全4本が存在・版数読取可能で各DLLのfile versionが同梱版以上なら全4本System32、
他は全4本同梱を選び、依存順に絶対pathでpreloadする。選択元と両版数をlogへ記録する。既存host／CRTを
上書きせず、抽出成功だけcacheする。portableのhost非同梱は維持する。
Windows SDK hosting moduleは `crates/vst3-host/src/sdk/` のMIT原文付きcopyを使い、IPCのUTF-8
pathを明示的にUTF-16へ変換してwide APIでload／探索する。ACP manifestは変更しない。
directory checkはNotFound以外のerrorを報告して停止し、Win32へnative backslash pathを渡す。
2026-10-03 v4.3.0 release checkではEffeTuneのmissing-assets画面を調査し、pluginから観測できる
load pathを `loader_path_from_utf8` に統一した。通常Win32絶対形式 (`C:\...` / `\\server\share\...`) の
長さがMAX_PATH (260、NULを除くUTF-16単位) 未満で同一pathを保持できる場合だけ通常形式にする。
Codex P2/P3 対応では、通常候補を `GetFullPathNameW` に通して再拡張し、検査済み拡張pathとの
完全一致を要求する (UNC namespace markerだけ大小文字を区別しない)。正規化差分／失敗、260以上、
通常形式を持たないdevice namespaceは `\\?\` / `\\?\UNC\` 等の元の拡張形式を維持する。
さらに各componentの末尾dot／spaceとDOS device名 (`CON` / `NUL` / `PRN` / `AUX`、
`COM1`〜`COM9` / `LPT1`〜`LPT9`、superscript 1/2/3、`CONIN$` / `CONOUT$`、
大小文字・拡張子付きも含む) は拡張形式を維持する。`GetFullPathNameW` 単独ではdevice名や
一部の途中component末尾spaceが変わらず、file APIが別の対象へ解釈するための保守的な除外である。
これによりplugin binary／CRTの検査とloadで対象が変わることを防ぐ。
入力のforward slashはbackslashへ正規化し、日本語・emojiとstrict UTF-8変換を維持する。
host内の探索・bundle検査・resource検査は従来どおり拡張形式を使う。EffeTuneはlauncherが
最深file pathの260以上を公開前に拒否するため、通常のAPPDATA配下ではplugin binaryは通常形式でloadする。
上記の同一性例外を含む祖先pathでは短くても拡張形式を維持し、asset解決の制限が残り得る。

非製品の専用DLLによる回帰テストで、`LoadLibraryW` の拡張pathを `GetModuleFileNameW` がそのまま返すこと、
存在するassetに `/css/effetune.css` を付加すると通常pathの `GetFileAttributesW` は成功し、拡張pathは
ERROR_INVALID_NAME (123) になることを確認した。EffeTune PEは両APIをimportし、fallback HTMLと
forward slash付きasset名を含む。ただしplugin内部のasset root組立てと実機UI復旧は推定／未確認であり、
signed v4.3.0の完全bundleから音響調整を開くrelease確認を必要とする。製品／pluginはこの調査では起動しない。

path境界の監査範囲:

- package／legacy DLL load (`src/sdk/module_win32.cpp`) は最終binary pathへ上記規則を適用。
- CRT preload (`src/vcrt_preload.cpp`) もpluginがmodule filenameを観測可能なので同じ規則を適用。
  選択元・依存順・System32限定の依存検索は維持する。
- probe／通常load／chain追加はすべて `Module::create` を通る。
- `IHostApplication` はhost名と空のmessage／attribute listを返すのみ。component／controllerのinitialize、
  factory host context、editor attachにはpathを渡さない。state／presetは `MemoryStream` のopaque bytesでpath属性なし。
- module discovery／`Module::getPath`、moduleinfo、bundle validation、snapshot／PNGはhost側の情報でpluginへ渡さない。
  IPC shared-memory名もfilesystem pathではない。その他のplugin向けbundle／resource path APIは実装していない。

`ctest --test-dir crates/vst3-host/build -C Release --verbose` は `vst3-path-boundaries` を実行し、
日本語＋emoji、短いlocal／UNC、slash正規化、259／260境界、長いlocal／UNC、strict変換、
末尾dot／space、DOS device名のcomponent／file名、通常pathのround-trip、UNC／unc／UnC、
専用DLLの短い通常／拡張loadと長い拡張loadを検査する。`gui_visibility.cpp` はbuild時のstatic_assert検査。
host PE内のsourcehash markerを現在のCMakeLists／include／src／testsと照合する。releaseは古いAPPDATA等の
hostをimportせず、現vendor hostが一致しなければCMakeで再buildする。bare cargo releaseにも同じgateがある。
state／presetデータはopaque bytesでありhostによるnarrow pathファイル操作はない。
IPC JSONのpath decoderはescape／Unicode surrogateを扱う。日本語APPDATA、ユーザーVST path、
state保存・復元の実機確認は承認済み手動検証で行う。

音声処理 entry は `DspBridge::process_block` だけである。per-plugin bridge 時代の
`chain_process` と ping-pong scratch buffer は削除済み。

時計なしリモート配信は、起動時に読み込んだユーザー VST と音響調整の bridge をローカル再生と共有する。
旧方式のセッション専用 bridge は、Mixwright の状態復元後に WebView がパイプラインを組み直す間、
配信の冒頭数秒が EQ なしになるため廃止した。`DspProcessingCoordinator` は
`Local { pump_instance, epoch }` と `Remote { session, generation }` の札を管理する。
新しい所有者は実行中の音声ブロックが終わるのを worker 上で待ち、結果を返す reset を経てから札を得る。
許可は raw 音声の取り出しから 2 段の処理、出力の確定まで保持する。札を失ったローカル pump は
host を呼ばず素通しで処理し、再取得時は一時停止のまま再 seek して古いキューを消す。
リモートの段は受け付け時に独立して採用し、未準備や失敗の段は warning とともに外す。
host 数はユーザー VST と音響調整で通常最大 2、配信中も増えない。

## 3. ディレクトリ / モジュールマップ

| パス | 役割 | 状態 |
| --- | --- | --- |
| `crates/vst3-host/` (C++) | VST3 ホスト bridge (Phase 0b 済) | 既存 |
| `crates/vst3-host-tester/` (Rust) | 単独検証用 GUI (Phase 0b 済) | 既存 (リリース exe には含めない) |
| `vendor/vst3sdk/` | Steinberg VST3 SDK (MIT, gitignore) | 既存 |
| `vendor/vst3-host/mimageviewer-vst3-host.exe` | bridge ビルド成果物 | 既存 |
| `src/video/dsp/mod.rs` | DspBridge 公開 API、chain/slot 管理、`process_block` | 実装済み |
| `src/video/dsp/bridge.rs` | bridge 子プロセス、制御 IPC、shared memory + SPSC ring / Win32 mapping | 実装済み |
| `src/video/dsp/scanner.rs` | VST3 plugin scan (`%COMMONPROGRAMFILES%\VST3\` 等) | 実装済み |
| `src/video/dsp/gui.rs` | プラグイン GUI 用の Win32 親ウィンドウ管理 | 実装済み |
| `src/video/dsp/extract.rs` | bridge exe の APPDATA 展開 (PDFium pattern) | 実装済み |
| `src/settings.rs` | VST3 設定 (`vst3_enabled`, `vst3_plugins`, `vst3_gui_visible`, `vst3_panel_pos`, `vst3_chain_slots`) | 拡張 |
| `src/ui_dialogs/preferences.rs` | 環境設定→VST3 プラグインページ | 拡張 |
| `src/ui_dialogs/vst3_manager.rs` | 動画再生中の VST3 プレイバックパネル | 実装済み |
| `src/video/audio.rs` | pump thread に DspBridge 経由処理を挿入 | 拡張 |
| `src/app.rs` | DspBridge を保持し、起動時ロード / 終了時 snapshot を行う | 拡張 |
| `build.rs` | `vendor/vst3-host/mimageviewer-vst3-host.exe` 存在チェック (PDFium と同様) | 拡張 |

## 4. 音声経路への結線

現状 (master の v0.8 系):
```
decoder → audio_rx → audio-pump thread → AudioBuffer (Mutex) → cpal RT → 出力
```

VST3 enable 時:
```
decoder → audio_rx → audio-pump thread:
   if vst3_enabled && bridge.is_loaded():
       bridge.process_block(frame.samples) → frame.samples
   if video_volume > 0dB:
       apply manual preamp boost            → frame.samples
   if VST3 active or manual boost active:
       safety_limiter(frame.samples)        → frame.samples
   AudioBuffer に push
                → cpal RT → 出力 (変更なし)
```

時計なしリモート配信では time stretch と cpal 出力を持たず、
`decode/resample → fixed normalize gain → shared user VST → shared 音響調整 → safety limiter → AAC` とする。
normalize/VST/limiter の前後関係と PDC/lookahead 補正はローカル再生と同じである。

設計判断:

- **plugin process は audio-pump thread で実行する**。cpal RT スレッドではない。
  bridge IPC roundtrip (~1-2ms) を AudioBuffer の processed depth (100ms) で吸収する。
- **VST3 チェーン後段と手動音量 boost には安全 limiter を入れる**。ユーザーが limiter
  プラグインを末尾に挿していない場合、および動画音量を 0dB 超にした場合の保険で、
  5ms lookahead / 0dBFS ceiling / 100ms release の固定 sample-peak limiter とする。
  true-peak limiter ではないため inter-sample peak は完全保証しないが、視聴時の hard
  clip 保険として扱う。VST3 が無効、active plugin が無く、音量も 0dB 以下の場合は
  完全に bypass する。ピークインジケータは「ceiling に触れた瞬間」ではなく、ゲイン
  リダクション量が 1dB 以上に達したときだけ点灯する (詳細は
  [video-architecture.md](video-architecture.md) のリミッター節)。
- **enable=false なら処理ゼロオーバーヘッド**。frame をそのまま push。
- **bridge unload 中も音声は流れる**。ロード前は plugin pass-through (= 何もしない)。
- **block size は decoder のフレームサイズに依存しない**。bridge 側で variable
  block size を扱える (Phase 0b で実装済)。

bridge IPC のレイテンシ実測 (Phase 0b):
- `set_event` + `wait_event` 1 周: 1-2ms (Windows context switch)
- 100ms buffer に対して十分小さい。realtime 維持可能。

## 5. プラグイン GUI ホスティング

EffeTune 専用 bridge は `GuiOwnerPolicy::Unowned`。owner=0 を維持し、音響調整の
タスクバー表示設定は既定ON。専用frameはnative caption / system menu / minimizeを持ち、
ON/OFFとも通常captionとWS_EX_APPWINDOWを保ち、host GUI threadのITaskbarListでtaskbar項目だけを
切り替える。EffeTuneは音符を重ねた専用iconを使う。mIV全体のAppUserModelIDやpinは変更しない。
`main_hwnd` は DPI / 最小化参照であり owner ではない。ユーザー VST の `Auto`、fullscreen の
owner / TOPMOST / focus handoff は従来どおり。EffeTune は owner 変更 IPC と app-active relay の対象外。
表示希望と一時非表示理由 (`Minimized` / `RemoteSession`) は host の `GuiVisibility` に集約し、
最後の理由が解除されたときだけ元の表示希望を復元する。詳細とボタンの foreground 判定は
[EffeTune 計画 §4](effetune-integration-plan.md#4-ウィンドウ) を参照。

host protocol v4 は `show_gui` の明示的 `unowned` と `main_hwnd`、
`sync_gui_main_visibility`、`set_gui_remote_session`、`activate_gui` を追加した。
owner=0 は明示的な Unowned だけで許可し、旧 host が新しい表示規則を無視することを
hello/ready の版照合で防ぐ。C++ 変更後は host を再ビルドする必要がある。

v5 は EffeTune の専用 suppression-source mapping と `set_gui_visibility_checked` /
`gui_visibility_result` を追加した。表示・前面化は GUI thread で発行時の permit を照合して確定し、
pipe 書き込みでは Rust の表示情報を更新しない。表示／非表示の結果と native close は同じ FIFO
signal で処理する。mapping は最小化・Remote の正本を運ぶだけで、表示希望の持ち主は host のまま。

v6 は EffeTune 専用の `set_now_playing` を追加した。本体・独立tester・C++ host の
hello/ready を6に揃え、旧v5を拒否する。typed Rust command は `cmd` を先頭にserializeし、
`effetune-host-control` worker が送る。返信eventは発行しない。
host の stdin reader はこのpayloadを汎用JSONキューへ積まず、slot incarnationとrevisionで
順序を判定する有界mailboxへ渡す（実行中一件＋最新pending一件、未実行wake一件）。
plugin UI thread で `IConnectionPoint::notify` に完全snapshotを渡し、同じcomponent/controllerへ
二重通知しない。画像はdecode後8,388,608 bytes、base64文字列11,184,812文字、frame32 MiBを
それぞれ別に制限する。通常拒否はlogのみ、実行開始済みnotifyの5秒hangは専用host終了へ
収束し、Rustの既存HostLostで素通し・一度の案内・自動再起動無しとなる。ユーザーVSTは別host。
metadata owner、画像worker、Local/Remote終端と詳細試験は
[Now Playing 計画](effetune-now-playing-plan.md) を参照。

§1.378のframe付きClose/通常矩形とtaskbar制御は互換性を変えるため、protocolをv7へ上げる。
core・host・独立testerはhello/readyで旧v6を拒否する。probeもcoreと同じready-version検査を使う。
source identityは成果物一致を検証する別のgateであり、protocol互換性判定の代わりにしない。
`show_gui.show_in_taskbar`は一般VSTでfalse、EffeTuneはhost-control workerの最新設定を継承する。
`set_gui_taskbar { slot_id, value }`は同じGUI threadで現在frameを更新し、再attachしない。
再表示・TaskbarButtonCreatedでOFFを再適用し、hidden/suppressed frameへ項目を追加しない。
OFFの最小化およびiconicからOFFへの変更は既存user-hideに揃え、音響調整ボタンで戻す。
ONの最小化/復元はnative経路のまま。Hide/破棄は明示追加したtaskbar項目を削除する。
`gui_attached.normal_rect`、`gui_normal_rect { slot_id, container_hwnd, normal_rect }`、
`gui_user_hidden`内の同じframe/通常矩形はvirtual-screen物理pxのimmutable payload。
hostがWINDOWPLACEMENTをTOOLWINDOW有無に応じてscreen座標へ正規化してから公開する。
coreはbridge/slot/current HWNDを照合し、同じFIFOで矩形を先に適用してからCloseを処理する。
EffeTuneのボタンHide・native Close・終了保存は完了snapshotをdrainして読むだけでWin32再読/IPC待機しない。
一般VSTのGetWindowRect保存は維持する。iconic状態はOSが所有し、coreに別boolを置かない。
pluginへのchild layout/`onSize`/最終寸法の更新はhost GUI threadの通常client確認入口へ揃える。
iconic中のDPI/host/plugin resizeは復元用通常配置だけを更新し、pluginの寸法は通常復元後に通知する。
Close後のSW_SHOWNAやRemote抑止解除はiconicを保つため、そこでは通知せず、SW_RESTORE/通常WM_SIZEで
確定したallocationを使う。hidden-but-normalのattach/resizeは維持し、一般VSTのresizeView受領も同じ境界で検査する。
操作と座標系の契約は[EffeTune計画 §17](effetune-integration-plan.md)を参照。

要件:
- アプリ起動中ずっとプラグイン GUI を表示しておける
- 動画再生中のホバーバーから VST3 プレイバックパネルを開き、チェーン全体の
  ON/OFF、個別 GUI 表示、bypass を操作できる
- プラグインの追加・削除・並べ替えは環境設定→VST3 プラグインページで行う
- 閉じた plugin GUI は `user_hidden` として保存し、次回の全体表示で勝手に復活させない

実装:
- bridge プロセス側で `IPlugView::attached(hwnd)` で親ウィンドウに接続
  (Phase 0b で動作確認済)
- ホスト側 (Rust) は `winit` ではなく **CreateWindowExW で独立 HWND** を作成
  (eframe のメインビューポートとは別ウィンドウ)
- `SetParent` はクロスプロセスでも動作する (= bridge が hwnd 値を受け取って
  自プロセス内で `IPlugView::attached(hwnd)` を呼ぶ)
- リサイズ追従 / DPI 対応は Phase 0b で完成済 (`tester/src/plugin_gui.rs` 参照)
- 全体表示は snapshot した z-order を尊重し、`DeferWindowPos` でまとめて表示する。
  個別に閉じた GUI は `user_hidden=true` になり、全体表示から除外する。

## 6. 設定永続化

`settings.db` (SQLite) に以下を保存する。2026-05 の SQLite 移行後、`vst3_plugins` /
`vst3_chain_slots` は専用テーブル (`vst3_plugins` / `vst3_chain_slots`) に正規化され、
それ以外のスカラ設定は `settings_kv` テーブルに JSON 値として格納される
([settings-sqlite-migration.md](settings-sqlite-migration.md) 参照)。論理的なスキーマは
従来の JSON と同一なので、以下は等価な JSON 表現として記載する:

```json
{
  "vst3_enabled": false,
  "vst3_plugins": [
    {
      "path": "C:/Program Files/Common Files/VST3/Pro-Q 4.vst3",
      "bypass": false,
      "state": "<base64 of IComponent::getState() chunk>",
      "user_hidden": false,
      "gui_pos": null,
      "gui_size": null
    }
  ],
  "vst3_gui_visible": false,
  "vst3_video_compact": false,
  "vst3_panel_pos": null,
  "vst3_chain_slots": {
    "slots": [
      {
        "name": "Slot 1",
        "plugins": [ /* same schema as vst3_plugins */ ],
        "gui_visible": true,
        "video_compact": false
      }
    ]
  }
}
```

- `vst3_enabled`: 環境設定→VST3 プラグイン「VST3 プラグイン処理を有効にする」
- `vst3_plugins`: チェーン定義。配列順に音声を通す
- `state`: プラグイン側の現在状態 (= EQ カーブ等)。
  bridge から `query_state` コマンドで取得し、settings 保存時に更新。
  読み込み時に bridge へ `restore_state` で復元。
- `user_hidden`: ユーザーが個別に閉じた GUI を、全体表示で再表示しないためのフラグ。
  再生中 VST3 パネルでは個別 GUI の表示状態を Bitwig 風の小さなウィンドウ枠アイコンで示し、
  表示中はオレンジ、非表示は灰色で描画する。
- `gui_pos` / `gui_size`: plugin GUI の位置とサイズ。復元時に現在のモニター作業領域外なら
  最近傍モニター内へ戻す。
- `vst3_gui_visible`: 再生中パネルからの全体表示状態
- `vst3_video_compact`: 再生中パネルの動画フル / 右上 1/4 表示状態
- `vst3_panel_pos`: 再生中 VST3 パネル自体の位置。ドラッグ終了時に保存し、解像度や
  モニター構成変更で画面外になる場合は表示時に overlay 内へ clamp する。
- `vst3_chain_slots`: 再生中パネルから保存・読込する 10 個のチェーンスロット。
  各 slot は `vst3_plugins` と同じ plugin entry 配列を持つため、plugin bypass、
  `user_hidden`、state chunk、GUI 位置/サイズ、動画表示モードをまとめて復元できる。
  2026-05-03 follow-up: Save snapshots the current per-plugin GUI visibility
  into `user_hidden` when global VST GUI visibility is on. Load restores global
  GUI visibility only after all plugins have been added, and the manager panel
  uses `vst3_plugins` as disabled placeholder rows while the bridge rebuilds so
  the plugin list count stays stable.
  A later 2026-05-03 follow-up also feeds saved `gui_size` into the initial
  editor attach path as the host outer size. The bridge skips the immediate
  `getSize()` resize-back in that case, so plugins that do not persist editor
  size internally still reopen at the saved size.

bridge プロトコル拡張 (= Phase 0b に追加):

```
親 → bridge:
  {"cmd":"query_state"}
  {"cmd":"restore_state","state":"<base64>"}

bridge → 親:
  {"event":"state","state":"<base64>"}
```

### mIV Sound の AI 編集用 host コマンド (protocol v9、区切り 2)

agent IPC版9の `SoundChain` は本体の既存FIFO serviceを経由して以下のhostコマンドへ接続する。
agent IPCの版とhost protocolの版は独立で、hostの状態所有者・コマンド契約は区切り4でも変えない。

`sound_lock` / `sound_unlock` / `sound_get` / `sound_replace_locked` /
`sound_undo_locked` / `sound_preset_commit` は、専用 `MIV_SOUND_DATA_DIR` を持つ
`mIV Sound` の先頭 slot だけに対応する。制御 thread は `post_async` で slot の GUI thread に
渡し、処理の末尾にコマンドと同名の event と `slot_id`・`request_id` を返す。汎用 VST の
`restore_state`、音声 thread の state fence、`setProcessing(false)` は使わない。

GUI thread の `SoundLock` が、ロックの印・0 から始まる世代・取り消しの 1 世代・プリセットの
番を一つの session として所有する。ロック開始は `Locked`、解除は `Released` / `AlreadyReleased`、
取得は `State`、置き換えは `Replaced`、取り消しは `Undone`、保存は `Committed`。
拒否は `Busy` / `Unlocked` / `Changed` / `Rejected` / `NothingToUndo`。
共通の応答は `lock: string | null`・`generation`・`guard: {epoch} | "absent" | null` を持ち、
`State` だけ base64 の `state` を持つ。`guard: null` は番を持てない状態を表し、状態の取得や
編集は続けられるがプリセットの保存は拒否する。利用者の解除・host 終了時は
`sound_lock_released { slot_id, lock, by: "user" | "host_exit" }` を送る。

ロック中は `plugin_host` を `EnableWindow(FALSE)` にし、container の上辺中央に専用の子窓と
実ボタン「ロックを解除」を重ねる。画面の allocation は変えない。文字とボタンは使用する
フォントで DPI に合わせて実測し、resize・DPI 変更・後から作る窓へ反映する。
画面へのクリックは帯を一度点滅させる。Tab / Enter / Space は native BUTTON の操作として扱い、
アプリのキーマップに新しい操作は追加しない。WebView2 の入力が実際に止まることは実機確認待ち。

プリセットの番は環境変数から決めた `plugin/effetune_presets.json` を
`GENERIC_READ` / `FILE_SHARE_READ` で開く。内容の読取・JSON の構成・一時ファイルの書込は本体 worker が
担当し、GUI thread は番の epoch / ファイルの不在を照合し、固定の
`effetune_presets.json.miv-mcp.tmp` から置き換え、番を開き直す。GUI thread は内容を読まず、hash も計算しない。

`GuiTaskQueue::dispatch_outer` は、外側の `DispatchMessageW` (native button の dialog 処理を含む) から
戻るたびに残りの仕事を drain する。入れ子のファイル選択 loop が thread message を捨て、以後に通知が
来なくても、入れ子から戻れば進む。入れ子の loop の途中では drain しない。

`vst3-sound-lock-boundaries` は偽の component 境界、使い捨てファイルの Win32 handle、非表示の inert HWND と
入れ子の message loop を使う回帰テスト。製品・プラグイン・利用者の profile は使わない。
この区切りの実装担当は CMake / Cargo / テスト・製品起動を実行していない。ビルド・自動検証と
成果物の identity / vendor 更新は設計担当の共有 runner へ引き継ぐ。

## 7. 動画切替時の挙動

ユーザー要望: 動画再生のたびにプラグインを再初期化しない。

設計:
- bridge プロセスは **アプリ起動から終了まで生存**
- プラグインは settings の plugin_path に対して **1 度だけロード**
- 動画切替時:
  - decoder 再初期化 (既存処理) → 新 sample_rate / channels が決まる
  - **sample_rate が変わったら** bridge に `setup_processing` 再呼び出し
    (= プラグインの state は維持、IO config だけ再構成)
  - sample_rate が同じなら何もしない
  - `audio-pump` は新しい動画の最初の有効 audio frame でも `reset_plugins_sync`
    を実行する。bridge / plugin instance は動画間で永続するため、前動画の
    VST delay-line や shared-memory out ring の残りを次動画の冒頭へ漏らさない。
- プラグイン側の **lookahead / latency は state を維持**したまま継続

実装メモ: VST3 仕様では `IAudioProcessor::setupProcessing()` を再呼び出す前に
`setActive(false)` が必要。state は `getState/setState` で chunk 化して保存・復元
する (= setActive(false) でも内部状態は揺るがない仕様)。

## 8. 実装状況と残作業

| 項目 | 状態 |
| --- | --- |
| bridge exe 埋め込み + APPDATA 展開 | 完了 |
| 複数プラグインチェーン | 完了 |
| 環境設定→VST3 プラグインページ | 完了 |
| audio-pump からの `DspBridge::process_block` | 完了 |
| plugin GUI ホスト / z-order / user_hidden | 完了 |
| plugin state 保存 / 復元 | 完了 |
| PDC 最小補正 / safety limiter | 完了 |
| peak / gain reduction / OVER 表示 | 未実装 |
| SSL Meter Pro 等の右クリックメニュー即閉じ対策 | 未実装 |
| raw_pending back-pressure | 完了。PLAYING / preroll とも 5 秒 cap で intake を非破壊停止し、bounded queue 経由で demux へ逆圧を返す |
| PDC 実機検証 (mIV Test Latency 等) | 検証待ち |

## 9. ライセンス対応

VST3 SDK 3.8.1 (MIT、3.8.0 から MIT 化) を採用しているため、**追加の法務作業なし**。

- bridge プロセスソース (`crates/vst3-host/`): MIT (mIV と同じ)
- bridge ビルド成果物: MIT
- Steinberg の MIT 著作権表示を環境設定→ヘルプの「ソフトウェア情報」と
  `installer/readme.txt` に追記する (FFmpeg LGPL 通知と同じ場所)
- **VST トレードマーク (ロゴ) は使わない**。「VST3 プラグインをサポート」テキスト表記のみ。

## 10. 既知のリスク / 未確定事項

1. **商用プラグイン互換性**: Phase 0b で Pro-Q 4 の動作確認は済。LUFS 系
   (Youlean LM2 等) も同じ pattern で動くはずだが未検証。リリース前に
   1-2 個追加検証する
2. **プラグイン GUI を別ウィンドウで開いたまま動画フルスクリーンに入る挙動**:
   フルスクリーン中は topmost で手前に維持する。通常表示中は通常ウィンドウとして扱う。
3. **state 保存タイミング**: 設定保存時に bridge に query_state して同期
   取得すると UI スレッドがブロックするため、終了時 / VST3 OFF / chain rebuild 前に
   worker で snapshot する。
4. **DPI 異モニター跨ぎ**: Phase 0b で Per-Monitor v2 対応済だが、
   実機で 4K + FHD 跨ぎリサイズを再確認する

## 11. 配布物への影響

- host exeのサイズはR2 buildで826,880 bytes。coreがhostとfallback CRT4本を内包し、launcherがそのcoreを内包する。サイズ／SHA256は各検証buildで記録する。
- `mimageviewer-core.exe`: 既存に bridge exe を `include_bytes!` で内包
- 初回 VST3 enable 時 (= デフォルトでは展開されない) に
  `%APPDATA%\mimageviewer\vst3\hosts\<host+CRT SHA256>\mimageviewer-vst3-host.exe` を展開
- **bridge exe を埋め込む位置はメイン exe (= core)**。launcher は変更不要。

## 12. リリース前チェックリスト追加項目

CLAUDE.md の「リリース手順チェックリスト」に追記:

- [ ] `bash scripts/setup-vst3-sdk.sh` 完了済 (vendor/vst3sdk/)
- [ ] `cmake --build crates/vst3-host/build --config Release` 完了済
      (vendor/vst3-host/mimageviewer-vst3-host.exe が更新されている)
- [ ] Pro-Q 4 等の商用プラグインで音声経路を実機確認
- [ ] 動画再生中の VST3 パネルから全体表示 / 個別 GUI / bypass が操作できること
- [ ] settings.db に `vst3_plugins[].state` が保存され、再起動で復元されること
- [ ] safety limiter 有効時に過大出力が 0dBFS ceiling 以下に抑えられること
# 2026-05 chain bridge migration (実装済)

⚠️ 旧版「1 bridge per plugin」→「1 bridge per chain」への移行は v0.9.0 リリース前
までに完了している。本節は経緯記録として残す。詳細は
[archive/vst3/vst3-chain-bridge-redesign.md](archive/vst3/vst3-chain-bridge-redesign.md) を参照。

実装上の確認ポイント:
- `src/video/dsp/mod.rs::add_plugin` で `inner.slots.first()` が存在するなら
  `first.bridge.clone()` を再利用、無ければ `Bridge::spawn` で新規 bridge を作る
  → 全 PluginSlot は同じ Arc<Bridge> を共有
- `process_block` は active bridges を `Arc::ptr_eq` で dedup するため、N プラグインでも
  IPC roundtrip は **1 回**
- bridge 内の audio_loop が in-place で chain を回す (input → loader[0] → ... → output)
- 当時残っていた `chain_process` は、その後 `scratch_a` / `scratch_b` とともに削除済み

GUI thread separation: 各 plugin editor は bridge プロセス内で **per-slot STA
thread** として動かす (Bitwig-style owner/z-order 構造)。これにより一つのプラグインの
重い描画が他のプラグインの editor message pump を blocking しない。

## 2026-05 startup load policy

VST3 startup chain loading runs on a dedicated `vst3-startup-load` worker, not
inside the blocking startup-init path. This keeps image browsing responsive when
the user starts mIV only to view images or thumbnails.

If the user opens a video while the startup VST3 chain is still loading, the
fullscreen video open is deferred. The fullscreen viewport stays black and shows
the current VST3 startup progress text in the center. When the worker completes,
the deferred video open resumes automatically.

The worker still performs the same bridge enable and sequential `add_plugin`
calls as the previous startup path. Loading is intentionally sequential for now
because the Rust-side startup protocol sends one command at a time; the bridge's
per-slot GUI/load threads make future batch or parallel loading possible without
changing the fullscreen waiting behavior.

## 2026-05 fixed-size editor restore policy

Some fixed-size VST3 editors (`IPlugView::canResize() == false`) still call
`IPlugFrame::resizeView` during `attached()` or the first `onSize()` to request
their natural editor size. When mIV is restoring a user-saved outer editor shell
size, that plugin request must not resize the host-owned shell back to the
natural size. During the initial restored attach for fixed-size plugins, the
bridge forwards `onSize()` to the plugin but temporarily suppresses the host
HWND `SetWindowPos` side effect from `resizeView`. After the restored attach
settles, host resizing is re-enabled so explicit plugin/user resize paths keep
their existing behavior.

## 2026-05 native fullscreen HUD and scan progress

The native fullscreen video HUD only shows its `VST` top-bar button when
`settings.vst3_enabled` is true. When VST3 processing is disabled, fullscreen
playback does not advertise the VST3 playback panel because the button cannot
open a useful plugin GUI workspace.

The native DComp fullscreen path does not render the legacy egui fullscreen
viewport, so the playback VST3 panel is mirrored into the native overlay as a
self-drawn panel. The UI thread sends a small snapshot of bridge slot state,
chain-slot labels, latency/bypass flags, and compact-video mode to the presenter;
button clicks come back as native overlay events and are handled by the same
`DspBridge` actions used by the legacy playback panel. While native fullscreen
is active, GUI close/bypass signals are still pumped on the UI thread so plugin
window state stays synchronized with settings.

Compact video mode is applied by the native presenter itself: the DComp video
visual is transformed into the upper-right quarter while the black background
remains full-screen. Presenter teardown is signaled from the UI thread but the
thread join runs on a helper thread, so rapid video switching cannot freeze
`App::update` if Win32 window creation/destruction stalls.

The Preferences VST3 scanner reports probe progress over the scan worker
channel. The UI drains progress messages and shows the current `(done/total)`
count, plus the plugin currently being probed, while the bridge subprocess probe
continues off the UI thread.

---

## 抽象化の現状と既知の負債

### 現行評価 (2026-07-26 コード確認)

| 境界 | 現況 | 残る負債 |
| --- | --- | --- |
| C++ chain bridge | VST3 SDK、chain audio loop、per-slot STA editor thread を process 内へ隔離 | 1 plugin crash が chain bridge 全体へ波及し得る。editor thread / owner / popup lifecycle は plugin 実装差の影響を受ける |
| `dsp/bridge.rs` | 制御 IPC、shared memory、named event、process lifetime を所有 | protocol、mapping、child lifecycle が同じ層にあり、failure classification を横断して扱う必要がある |
| `DspBridge` / `dsp/mod.rs` | chain mutation、slot state、GUI/z-order、bridge enable/disable、state persistence、PDC、audio hot path を統合 | 責務の混在が最大の負債。`with_slot_bridge` は `inner` mutex を保持したまま caller closure を実行するため、closure の処理時間規約が型で固定されない |
| `process_block` | chain bridge の snapshot を取り、IPC 中は `inner` mutex を解放 | audio hot path と UI の add/remove/bypass が同じ owner に集まり、snapshot / mutation 境界の回帰監査が必要 |
| Rust GUI owner | mIV 側 host、topmost、HUD/VST z-order policy を管理 | bridge-owned editor surface と mIV-owned host/HUD の teardown policy が複数層にまたがる |

行数は恒久評価に使わず、責務と lock/process/thread ownership を分割判断の基準にする。

### v0.9.0 リリース時点の評価 (historical snapshot)

VST3 統合の責務分割は概ね妥当だが、`dsp/mod.rs` への詰め込みすぎが目立つ。

#### 当時のレイヤ評価

| レイヤ | 状態 | 評価 |
|---|---|---|
| C++ bridge process (`crates/vst3-host/`) | ✅ 良好 | VST3 SDK との接続、GUI thread の分離、ProcessContext / setupProcessing の規格準拠が C++ 側に閉じている |
| Rust ↔ bridge IPC (`dsp/bridge.rs`, 1033 行) | ✅ 良好 | length-prefixed JSON + shared memory + named events の 3 つに分離。ShmHeader / Cmd / Event の型が 1 ファイル内で完結 |
| Plugin scanner (`dsp/scanner.rs`, 291 行) | ✅ 良好 | 単一責務 |
| Bridge exe extract (`dsp/extract.rs`, 30 行) | ✅ 良好 | PDFium / Susie ワーカーと同パターンで小さく完結 |
| GUI host (`dsp/gui.rs`, 1164 行) | ⚠️ 肥大気味 | Win32 メッセージループ + monitor work area 計算 + window コマンド (resize / topmost / show / z-order snapshot) が同居。コマンドカテゴリで分割可能だが、現状でも責務は単一 (= 「GUI ウィンドウの所有と命令遂行」) |
| `DspBridge` (`dsp/mod.rs`, 2102 行 ⚠️ 巨大) | ⚠️⚠️ **肥大化** | 後述 |

#### 当時の `dsp/mod.rs` 負債詳細

`impl DspBridge` ブロック単独で 1850+ 行ある (= 207 行〜2059 行)。これに以下の責務が
集約されている:

1. **チェーン管理** (`add_plugin` / `remove_plugin` / `move_plugin` / `set_bypass`)
2. **GUI 表示制御** (`show_slot_gui` / `set_all_guis_visible` / `set_all_guis_topmost` /
   `set_app_active` / z-order snapshot 復元)
3. **bridge プロセス制御** (`enable` / `disable` / `disable_with_reason` /
   `session_disabled_reason` 管理 / poisoned bridge handling)
4. **Audio 処理エントリ** (`process_block` / `chain_process` / `recalc_active_count`)
5. **State 永続化** (`query_all_states` / `apply_saved_states`)
6. **PDC / latency** (`total_latency_samples` / `latency_changed` イベント)
7. **`PluginSlot` 構造体** (60 フィールド級、`gui_*`, `desired_window_*`,
   `gui_resize_session_*` 等)

自然な分割案 (Phase 10+):

```
dsp/mod.rs  (2102)
├── dsp/mod.rs          # DspBridge struct + 公開 API + 一部の小 fn (~400)
├── dsp/slot.rs         # PluginSlot struct + impl + 関連 helper (~500)
├── dsp/chain.rs        # add_plugin / remove_plugin / move_plugin / set_bypass (~400)
├── dsp/gui_ops.rs      # show_slot_gui / 全表示・topmost / z-order snapshot (~500)
├── dsp/state_io.rs     # query_all_states / apply_saved_states (~150)
└── dsp/audio_io.rs     # process_block + chain_process (~150)
```

**ただし `dsp/mod.rs` は内部状態 (`DspBridgeInner`) を Mutex 越しに共有しているため、
分割するなら `DspBridgeInner` を `pub(super)` で残し、各サブモジュールから lock する
形になる**。これは技術的には可能だが、現状で動作している Mutex 規約 (= 「inner を
保持したまま IPC を呼ばない」「scratch を `std::mem::take` で外に出してから call」等)
を機械的にサブモジュール越しに維持するコストが分割の利益を上回る可能性がある。

**現状判断: Phase 10+ で「新機能を追加するときに、追加箇所が `dsp/mod.rs` に向かう
ようなら先に分割する」という機会的リファクタにする**。リリース直前に投機的に分けない。

#### 当時の抽象化リーク評価

特になし。Rust 側 (`DspBridge` / `PluginSlot`) は VST3 SDK の型を一切知らず、bridge
プロセスとの IPC プロトコル (`Cmd` / `Event`) だけを介して操作している。VST3 SDK の
プラットフォーム差異 (Mac / Linux 対応の見送り、IPlugView / IPlugFrame 等) は C++ bridge
の中に閉じている。

#### 当時の計画的負債 (解消済み)

- `chain_process` と `scratch_a` / `scratch_b` は削除済み。
- `PluginSlot` も当時の 60-field 級構造から縮小済み。現在の負債は前記の責務 / lock 境界を正とする。

音響調整の一時オフはプラグインごとの bypass を変更しない、保存しないローカル出力の操作。[§1.1142 の設計](audio-effects-bypass-1142-plan.md)を参照。
