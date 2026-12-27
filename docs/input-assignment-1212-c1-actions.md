# §1.1212 C1 — ページ一覧の対象操作

`action_screens` が PageOverview を含む Press・user-facing の操作を、画面別 canonical 後の
`assigned_route` で選べるものに絞る。有限のキー優先表から下表を機械的に出力し、
`assigned_c1_document_matches_route_table` が実表との一致を検査する（未実行）。
既存 ID の7操作も、明示した欄からは同じページ一覧のキー本体を実行する。

全操作共通: ページ一覧の session・stamp・context が現在のもの、文字入力・IME・モーダル等が
キーを所有していないこと。実行可能集合でさらに絞る。通常操作の Browser repeat は捨て、
既存の4移動だけキーと同じく受ける。フォルダ・本移動の受付・実行本体は変更していない。
画像の設定の継承では既存7 ID だけを許し、Key は継承しない。

| KeyAction | canonical 後の保存 ID | 本体 |
| --- | --- | --- |
| `HelpShowContextShortcuts` | `key:HelpShowContextShortcuts` | `execute_page_overview_key_action` |
| `FsPageOverviewToggle` | `image_page_overview` | `execute_page_overview_key_action` |
| `FsToggleWindowMode` | `toggle_window_mode` | `execute_page_overview_key_action` |
| `ToggleDetachedViewerMode` | `toggle_detached_viewer` | `execute_page_overview_key_action` |
| `ToggleAlwaysOnTop` | `key:ToggleAlwaysOnTop` | `execute_page_overview_key_action` |
| `ToggleOtherMediaPlayback` | `key:ToggleOtherMediaPlayback` | `execute_page_overview_key_action` |
| `ViewCvdSimToggle` | `key:ViewCvdSimToggle` | `execute_page_overview_key_action` |
| `ViewCvdSimCycle` | `key:ViewCvdSimCycle` | `execute_page_overview_key_action` |
| `ViewCvdSimProtan` | `key:ViewCvdSimProtan` | `execute_page_overview_key_action` |
| `ViewCvdSimDeutan` | `key:ViewCvdSimDeutan` | `execute_page_overview_key_action` |
| `ViewCvdSimTritan` | `key:ViewCvdSimTritan` | `execute_page_overview_key_action` |
| `ViewCvdSimAchromat` | `key:ViewCvdSimAchromat` | `execute_page_overview_key_action` |
| `FsCtrlNavPrev` | `tree_folder_prev` | `execute_page_overview_key_action` |
| `FsCtrlNavNext` | `tree_folder_next` | `execute_page_overview_key_action` |
| `FsSiblingPrev` | `sibling_folder_prev` | `execute_page_overview_key_action` |
| `FsSiblingNext` | `sibling_folder_next` | `execute_page_overview_key_action` |
| `FsPageOverviewConfirm` | `key:FsPageOverviewConfirm` | `execute_page_overview_key_action` |
| `FsPageOverviewPagePrev` | `key:FsPageOverviewPagePrev` | `execute_page_overview_key_action` |
| `FsPageOverviewPageNext` | `key:FsPageOverviewPageNext` | `execute_page_overview_key_action` |
| `FsPageOverviewFirst` | `key:FsPageOverviewFirst` | `execute_page_overview_key_action` |
| `FsPageOverviewLast` | `key:FsPageOverviewLast` | `execute_page_overview_key_action` |
| `FsPageOverviewColumnsLess` | `key:FsPageOverviewColumnsLess` | `execute_page_overview_key_action` |
| `FsPageOverviewColumnsMore` | `key:FsPageOverviewColumnsMore` | `execute_page_overview_key_action` |
