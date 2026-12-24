# §1.1212 C2b — 編集6画面の対象操作

`action_screens` の編集画面の配列から Press を機械的に抽出した71組（編集専用63操作）。
実表・canonical・選択可否との照合は `assigned_c2b_table_covers_63_editor_press_actions`。
キー本体、入力比較、状態境界の試験は追加しただけで未実行。
共通の操作は現行の実表にある Help、LocalAdjust の Undo、SNS 分割の Export を対象とする。
ズーム・F11 など、実表に編集画面を持たない既存 ID の意味と経路は変更しない。
リング／パッドの X+方向は `EditRing` のまま。開放定数は空。

実機案 E1〜E12 は未実施。3ストロークの逐次 Undo、描画中の頂点／履歴、
ジェスチャ2段、補正レイヤーの確定後配送、文字／IME・モーダル、画面変更の棄却と
mounted window の分離を回帰試験に記述した。レビュー1修正で、実ポインターによる補正レイヤーの
同一／別 pass の右押下→ジェスチャ、筆のストローク、Crop／SNS のハンドルも追加した。
500ms の中ボタン判定、確認ダイアログの見え方は既存固定入力の試験と実機案を併用する。
実機案は完了記録ではなく、デスクトップを使う確認もまだ許可・実行していない。

補正レイヤーの Bucket はキャンバスのキー受付位置を維持し、本体だけを共有する。
固定 Ctrl+Z の多角形頂点戻しとキー割り当ての Undo は区別する。
割り当てた UndoLastAction は、固定 Ctrl+Z を合成せず、メタ履歴の本体を呼ぶ。
SNS の汎用 FsExport はキー本体も編集ガードで拒否する。比較試験でも編集効果として数えず、
データと Export ダイアログの不変を検査する。通知だけを成功条件にしない。

| Screen | KeyAction | Body |
| --- | --- | --- |
| `LocalAdjust` | `UndoLastAction` | `shared editor operation` |
| `Erase` | `HelpShowContextShortcuts` | `shared editor operation` |
| `Conceal` | `HelpShowContextShortcuts` | `shared editor operation` |
| `Crop` | `HelpShowContextShortcuts` | `shared editor operation` |
| `SnsSplit` | `HelpShowContextShortcuts` | `shared editor operation` |
| `Text` | `HelpShowContextShortcuts` | `shared editor operation` |
| `LocalAdjust` | `HelpShowContextShortcuts` | `shared editor operation` |
| `SnsSplit` | `FsExport` | `apply_sns_split_key_action` |
| `Erase` | `EraseConfirm` | `apply_erase_key_action` |
| `Erase` | `EraseConfirmPolygon` | `apply_erase_key_action` |
| `Erase` | `EraseRedo` | `apply_erase_key_action` |
| `Erase` | `EraseUndo` | `apply_erase_key_action` |
| `Erase` | `EraseDeleteShape` | `apply_erase_key_action` |
| `Erase` | `EraseToolSelect` | `apply_erase_key_action` |
| `Erase` | `EraseToolBrush` | `apply_erase_key_action` |
| `Erase` | `EraseToolBucket` | `apply_erase_key_action` |
| `Erase` | `EraseToolLasso` | `apply_erase_key_action` |
| `Erase` | `EraseToolPolygon` | `apply_erase_key_action` |
| `Erase` | `EraseToolVLine` | `apply_erase_key_action` |
| `Erase` | `EraseToolHLine` | `apply_erase_key_action` |
| `Erase` | `EraseToolLine` | `apply_erase_key_action` |
| `Erase` | `EraseToolRect` | `apply_erase_key_action` |
| `Erase` | `EraseToolEllipse` | `apply_erase_key_action` |
| `Erase` | `ErasePaintMode` | `apply_erase_key_action` |
| `Erase` | `EraseEraseMode` | `apply_erase_key_action` |
| `Conceal` | `ConcealExit` | `apply_conceal_key_action` |
| `Conceal` | `ConcealConfirmPolygon` | `apply_conceal_key_action` |
| `Conceal` | `ConcealRedo` | `apply_conceal_key_action` |
| `Conceal` | `ConcealUndo` | `apply_conceal_key_action` |
| `Conceal` | `ConcealDeleteShape` | `apply_conceal_key_action` |
| `Conceal` | `ConcealPixelGrid` | `apply_conceal_key_action` |
| `Conceal` | `ConcealTypeCycle` | `apply_conceal_key_action` |
| `Conceal` | `ConcealPreset1` | `apply_conceal_key_action` |
| `Conceal` | `ConcealPreset2` | `apply_conceal_key_action` |
| `Conceal` | `ConcealPreset3` | `apply_conceal_key_action` |
| `Conceal` | `ConcealPreset4` | `apply_conceal_key_action` |
| `Conceal` | `ConcealPaintMode` | `apply_conceal_key_action` |
| `Conceal` | `ConcealEraseMode` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolSelect` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolBrush` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolBucket` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolLasso` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolPolygon` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolLine` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolVLine` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolHLine` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolRect` | `apply_conceal_key_action` |
| `Conceal` | `ConcealToolEllipse` | `apply_conceal_key_action` |
| `Crop` | `CropExecute` | `apply_crop_key_action` |
| `SnsSplit` | `SnsSplitExecute` | `apply_sns_split_key_action` |
| `Text` | `TextConfirm` | `apply_text_key_action` |
| `Text` | `TextRedo` | `apply_text_key_action` |
| `Text` | `TextUndo` | `apply_text_key_action` |
| `LocalAdjust` | `LaShowSource` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaShowMask` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaPaintAdd` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaPaintErase` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolBrush` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolBucket` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolEdgeBrush` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolGapFill` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolLasso` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolPolygon` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolSelect` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolLine` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolVLine` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolHLine` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolRect` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaToolEllipse` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaConfirmPolygon` | `apply_local_adjust_key_action` |
| `LocalAdjust` | `LaDeleteShape` | `apply_local_adjust_key_action` |
