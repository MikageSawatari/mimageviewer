# RingActionId ↔ KeyAction パリティ棚卸し

> ステータス: **棚卸し済み / 漏れ修正済み。KeyAction 化・固定・ring 専用に分類済み** (2026-06-25)。
> 目的: キー操作コマンドカタログ化 (`docs/key-command-catalog-plan.md`) の中で、
> 「リング/パッド/ジェスチャ (`RingActionId`) には登録したが、キーボード (`KeyAction`) には
> 登録し忘れた」操作を洗い出し、再発を防ぐための対応表。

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

## スクリプト操作の対応（§1.363 段1〜5）

| RingActionId | KeyAction | 文脈 | 保存ID |
| --- | --- | --- | --- |
| `ScriptSlot1..20` | `ScriptSlot1..20`（同じ番号） | Global / Press、既定キーなし | `script_slot_1`〜`script_slot_20` |

§1.939ではキー専用の `GridScriptSlot1..20` / `FsImageScriptSlot1..20` / `FsVideoScriptSlot1..20` を足す。
同番号を実行するが、RingActionIdは増やさず、上表のGlobalとの双方向対応を維持する。
Xリング・リング・ジェスチャ・マウスのスクリプトは、画面別に保存した既存のRingActionIdから番号を直接渡す。
`apply_ring_action_in_phase` → `script_slot_key_action` → 共通の `script_slot_number` → `apply_ring_script_slot` で、
スクリプト用の和音合成・再解決は行わない。キーの和音を送る外部入力は通常の3つのキー受付と同じ画面別解決を通る。

表示名は固定の「スクリプト操作 N」。`label` は環境設定のスロット一覧と右クリックだけに表示する。`script_slot_key_action` と
`for_script_slot_key_action` で双方向に対応し、操作カスタマイズでは同じキー操作の行にまとめる。
リング・ジェスチャ・マウス3ボタン・ゲームパッド X リングは一覧／画像FS／動画FSの候補として
保存できる。ページ一覧では実行不可。一覧の `apply_ring_action`、描画前の
`apply_ring_action_before_fullscreen_render`、全画面の所有pass末尾、動画・音声の共用実行とnative転送を接続済み。
通常native動画の右クリックからの実行は未対応。有効化と初回確認は環境設定のOKで確定する。
描画前後の呼出し元と段5の設定UI・ファイル処理の境界は設計書§4.1.1・§5.2を参照。
恒久テストは20個の番号、保存・復元、全割り当て文脈、既定の維持と双方向対応を検査する。

## コピー5種の対応（§1.477、2026-10-29）

**実装済み・実機未確認。** 次の5操作はGrid / ImageFullscreenの両方で候補とし、
キー / リング / ジェスチャ / マウスボタン / Xリングを共通実行経路へ通す。
動画・音声フルスクリーンには追加しない。

| RingActionId | Grid KeyAction | FsImage KeyAction | 保存ID |
| --- | --- | --- | --- |
| `CopyFiles` | `GridCopyFiles` | `FsCopyFiles` | `copy_files`（追加） |
| `ImageCopyPath` | `GridCopyPath` | `FsCopyPath` | `image_copy_path`（維持） |
| `ImageCopyFileName` | `GridCopyFileName` | `FsCopyFileName` | `image_copy_file_name`（維持） |
| `ImageCopyToClipboard` | `GridCopyImage` | `FsCopyImage` | `image_copy_to_clipboard`（維持） |
| `CopyEditedImage` | `GridCopyEditedImage` | `FsCopyEditedImage` | `copy_edited_image`（追加） |

既定は従来の `GridCopyFiles` = Ctrl+Cだけで、追加の割り当てはない。
旧3操作も固定allowlistからKeyAction対応済みへ移す。既存保存IDの意味は変えない。
対象解決・非対応条件は [キー仕様](keymap-spec.md#コピー操作の割り当て1477) を参照。

## 背景

`RingActionId` (126 variant, `src/ring_shortcut.rs`) と `KeyAction` (`src/keymap.rs`)
を意味対応で突き合わせたところ、一部の操作が **ring/パッドには割り当てられるのにキーボードには
割り当てられない**状態だった。キー側はハードコードの生キー処理で取り残されており、

- コマンド一覧 (操作カスタマイズ) に出ない
- キー再割り当てできない
- **競合検出が効かない** (内蔵動作と二重発火しても警告が出ない)

という不具合になる。ユーザー報告の Backspace (親フォルダ) / F11 (最大化・ウィンドウ切替) が該当。

## 凡例

- ✅ 対応する `KeyAction` あり (キーボード割当・競合検出 OK)
- ❌ **漏れ**。キー側ハードコードで割当不可・競合検出不可 → `KeyAction` 化する
- ⚠️ `KeyAction` 無し。**要判断** (キー割当を出すか、固定/クリップボード/ring 専用として docs 明記か)
- ⚪ 設計上 ring/パッド専用 (場所ジャンプ等。キー化不要)
- 固定: キーボード入力としては予約・OS/Shell 連携・マウス専用などの理由で keymap 対象外

## 初回棚卸し時の集計 (2026-06-25、actionable 124 / `None`・`Unknown` 除く)

以下の件数は初回棚卸しの記録。後続追加を含む現在の分類はソースの恒久テストを正とし、
コピー操作の現行対応は上の§1.477を参照する。

| 判定 | 件数 |
|---|---|
| ✅ 対応済み | 112 |
| 固定 (理由付き) | 7 |
| ⚪ ring 専用 (意図的) | 5 |
| ❌ / ⚠️ 未処理 | 0 |

## ✅ 漏れ修正済み

| RingActionId | 追加する KeyAction | 既定キー | 現状ハードコード |
|---|---|---|---|
| `ToggleWindowMode` | `FsToggleWindowMode` | F11 | `src/ui_fullscreen.rs` (`toggle_still_window_mode`) + `src/app/native_video.rs:5210` (VK 0x7A) |
| `ToggleMaximize` | `GridToggleMaximize` | F11 | `src/app.rs:18571` (`consume_key(F11)` → `toggle_main_window_maximized`) |
| `GridParentFolder` | `GridParentFolder` | Backspace | `src/app.rs:18492` (`key_pressed(Backspace)`) |

native 動画 presenter の F11 は別スレッドで VK 直読みのため、`HelpShowContextShortcuts` と同じ
global chord snapshot 方式 (`install_global_native_video_shortcuts` /
`native_video_context_shortcuts_help_key_down` の同型) で effective chord を公開済み。

## ✅ / 固定 / ⚪ triage 済み

| RingActionId | 現状のキー処理 | 推奨 | 判断 |
|---|---|---|---|
| `TreeFolderPrev` / `TreeFolderNext` | Ctrl+↑↓ 生処理 (`src/app.rs`) | **KeyAction 化**推奨 (Backspace/F11 と同じ問題) | ✅ `GridTreeFolderPrev` / `GridTreeFolderNext` として KeyAction 化。既定 Ctrl+↑ / Ctrl+↓ |
| `SiblingFolderPrev` / `SiblingFolderNext` | グリッド側 Ctrl+PageUp/PageDown 生処理。FS は `FsSiblingPrev/Next` ✅ | KeyAction 化 or 固定明記 | ✅ グリッド側を `GridSiblingFolderPrev` / `GridSiblingFolderNext` として KeyAction 化。既定 Ctrl+PageUp / Ctrl+PageDown |
| `GridHistoryBack` / `GridHistoryForward` | Alt+←/→ + マウス戻る/進むボタン | KeyAction 化 | ✅ `GridHistoryBack` / `GridHistoryForward` として KeyAction 化。既定 Alt+← / Alt+→。マウス戻る/進むボタンは別のマウス割り当てとして同じ履歴経路へ流す |
| `GridMoveFirst` / `GridMoveLast` | Home / End | 既存 KeyAction 経路を共有 | ✅ `GridMoveFirst` / `GridMoveLast` として、リング / ジェスチャ / マウスボタンからもサムネイル・詳細表示の先頭 / 末尾へ選択移動できる |
| `GridOrganizeFiles` | 既存の整理先選択画面 | 既存入口を共有 | ✅ `GridOrganizeFiles`。Gridだけ、選択画面を開くまで。新しい既定割り当てなし |
| `ImageFitModeCycle` | 0 / Numpad0 | 既存循環を共有 | ✅ `FsFitModeCycle`。画像FSだけ、編集モードは抑止。新しい既定割り当てなし |
| `OpenPreferences` | 設定メニュー「環境設定…」 | KeyAction 化 | ✅ `GridOpenPreferences` として KeyAction 化。既定キーなし、Grid 文脈だけでリング / ジェスチャ / マウスボタン / X+方向にも割り当て可能 |
| `OpenOperationCustomize` | 設定メニュー「操作カスタマイズ…」 | KeyAction 化 | ✅ `GridOpenOperationCustomize` として KeyAction 化。既定キーなし、Grid 文脈だけでリング / ジェスチャ / マウスボタン / X+方向にも割り当て可能 |
| `ClearRecentFolders` | フォルダバー設定「最近開いたフォルダ履歴をクリア」 | KeyAction 化 | ✅ `GridClearRecentFolders` として KeyAction 化。既定キーなし、Grid 文脈だけで共有のクリア・保存・通知入口を実行する |
| `ClearQuickFolderSlots` | フォルダバー設定「A/B の記憶した場所と一覧位置をクリア」 | KeyAction 化 | ✅ `GridClearQuickFolderSlots` として KeyAction 化。既定キーなし、Grid 文脈だけで共有のクリア・保存・通知入口を実行する。永続名は互換維持 |
| `ImageHome` / `ImageEnd` | Home/End 生処理 | KeyAction 化 | ✅ `FsJumpFirst` / `FsJumpLast` として KeyAction 化。既定 Home / End。画像 / 動画フルスクリーン共通 |
| `ImageCopyToClipboard` | ring/マウス/パッドから画像をコピー | KeyAction化（§1.477） | ✅ `GridCopyImage` / `FsCopyImage`。メニューと同じ元画像コピーを実行する |
| `ImageCopyPath` / `ImageCopyFileName` | ring/マウス/パッドからパス / ファイル名をコピー | KeyAction化（§1.477） | ✅ `GridCopyPath` / `FsCopyPath`、`GridCopyFileName` / `FsCopyFileName`。旧保存IDを維持する |
| `ImageOpenFolder` | ring/マウス/パッドと `FsOpenFolderInExplorer` から共通のExplorer起動へ送る | KeyAction 化 or ring 専用明記 | ✅ `FsOpenFolderInExplorer`、既定なし。既存 `image_open_folder` 保存IDを維持 |
| `GridToggleSnapshotLock` | `GridToggleSnapshotLock` | KeyAction 化 | 既定なし。既存 ID・リング本体を共有 (D3) |

## ✅ 対応済み (参考)

ウィンドウ/本/コレクション: `CloseFullscreen`→`FsClose`/`VideoCloseFullscreen`、`ToggleDetachedViewer`→`ToggleDetachedViewerMode`、`AddToBook`→`Grid/Fs/VideoAddToActiveBook`、`AddToCollection`→`Grid/Fs/VideoAddToCollectionTarget`、
`PinRepresentativeThumb`→`GridPin`。
グリッド: `GridToggleDetails`→`GridToggleDetailsView`、`GridToggleCheck`、`GridSelectAll`、`GridOpenSelectedAsPage/List`、`GridMoveFirst/Last`、`GridColumnCount1..10`、`ClearRecentFolders`→`GridClearRecentFolders`、`ClearQuickFolderSlots`→`GridClearQuickFolderSlots`。
画像 FS: `ImageRotateLeft/Right`→`FsRotateCcw/FsRotateCw`、`ImageCapture`→`FsCapture`、
`ImageToggleMetadata`→`FsToggleMetadata`、`ImageSlideshow`→`FsSlideshow`、`ImagePixelGrid`→`FsPixelGrid`、
`ImageBackgroundCycle`→`FsBgCycle`、`ImageComparePin`→`FsCompareToggle`(比較系・近似)、
`ImageSpreadShiftLeft/Right/Prev/Next`→`FsSpreadShiftLeft/Right/Prev/Next`、
`ImageSpreadStepPrev/Next`→`FsSpreadStepPrev/Next`（読み順固定、既定なし、画像 FS）、
`ImageZoomMode` は一発のズーム切替（`FsZoomMode` のKeyHoldとは独立）。
動画 FS: `VideoCapture/Mute/Loop/Bookmark/MarkerPrev/MarkerNext/TileMode/ExternalPlayer` は同名 `KeyAction` あり。

v3.7.0 の段階別シーク: `VideoSeekBackSmall/ForwardSmall/BackMedium/ForwardMedium/BackLarge/ForwardLarge`
は RingActionId / KeyAction の両方へ対応する。小・大の既存 KeyAction ID と既定キーは維持し、
中の KeyAction は既定割り当てなし。修飾なし左右キーと左右タップは従来の固定入力を保ち、
中シークの設定秒数を使う。リング・マウスジェスチャ・ゲームパッド・キーの各経路が同じ小 / 中 / 大設定を参照する。
物理 Back / Forward / Middle ボタンにも6シークを割り当てられる。ブラウザーキーとOS AppCommandの
同一押下は既存の共有入口で扱う。詳細は `next-version-mouse-seek-plan.md` §9。
既に保存された `RingActionId` は serialized validity として保持し、sanitize / 保存で `None` に変えない。
通常ホイールの「前後ファイル / 音量」選択は動画・音声の専用マウス設定であり、
RingActionId や新しい固定キー操作を増やすものではない。

## 保持操作の除外とring側に残る操作

`FsScrubZoomHold` / `EraseScrubZoomHold` / `ConcealScrubZoomHold` / `CropScrubZoomHold` /
`TextScrubZoomHold` / `LaScrubZoomHold` はホールド中の primary ドラッグを伴うキーボード専用操作。
一発実行の RingActionId は追加しない。逆方向の棚卸しへの除外登録は不要。

`FsZoomIn` / `FsZoomOut` は画像の押下操作として `Key(..)` からも選べる。
`CycleFavorite` / `GridToggleSnapshotLock` は D3 で KeyAction に対応した。
`ImageOpenFolder` は `FsOpenFolderInExplorer` と対応し、従来の保存IDを維持する。
`ImageZoomMode` は一発切り替えで、押し続ける `FsZoomMode` と同じ操作として扱わない。

`OpenFavorite1..20` / `OpenDriveC..Z` /
`OpenLocationDriveList・ReadingHistory・Rating1..5・BooksRoot・Desktop・Pictures・Downloads` は
当初 ring/パッド専用候補だったが、ユーザー要望により Grid 文脈の KeyAction として追加済み。

## 恒久チェックの提案

この棚卸しを腐らせないため、`RingActionId` と `KeyAction` の対応をテスト化する
(既存の `enum_variant_names_from_source` と同じ作法)。
「ring にあってキー側で扱う想定なのに `KeyAction` が無い」を検出し、⚪/固定は allowlist で除外する。
これでジェスチャ/パッド側だけ足してキー側を忘れる再発を機械的に防げる。

D3 は既存リング8種類に KeyAction を11個追加。名前は設計書 §19 のまま、既定キーなし。「お気に入りを選ぶ」は選択画面を開く。画像の一発ズームは `FsZoomModeToggle`。保持する `FsZoomMode` は独立したまま。


| D3 の既存 ID | キーの対応 (既定なし) |
| --- | --- |
| `minimize_window` | `GridMinimizeWindow` / `FsMinimizeWindow` |
| `close_main_window` | `GridCloseMainWindow` |
| `quit_application` | `GridQuitApplication` / `FsQuitApplication` |
| `grid_toggle_snapshot_lock` | `GridToggleSnapshotLock` |
| `grid_scroll_top` | `GridScrollTop` |
| `grid_scroll_bottom` | `GridScrollBottom` |
| `image_zoom_mode` | `FsZoomModeToggle` |
| `cycle_favorite` | `GridOpenFavoritePicker` / `FsOpenFavoritePicker` |
