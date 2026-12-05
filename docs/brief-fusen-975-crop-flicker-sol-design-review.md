# Sol の設計レビュー原文 (切り抜きドラッグのちらつき、2026-12-05、xhigh)

判定: **ACCEPT WITH CHANGES**。描画をまとめる方向は妥当ですが、flush点を「driveが空になった時だけ」とする設計は修正が必要です。

§2.1の経路は確認できました。[board_input.rs:385](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_input.rs:385)から、ApplyView→Redraw→即時draw／Commit、続いてSetWindow→Redraw→draw／Commitになります。該当描画経路は試用版eed75c30bとHEADで同じです。**不整合な中間描画の存在は確定していますが、利用者の報告との因果関係は未確認**です。C編集の通常の枠ドラッグには、この2回描画の形はありません。

- **P2 — メニューへ入る前にもflushが必要です。**  
  [指示書:63](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-crop-flicker.md:63)、[board_driver.rs:993](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_driver.rs:993)  
  gesture取消の描画をdirtyへ回した後、OpenMenuでTrackPopupMenuへ入ると、外側のdriveは終了しません。取消済みの窓に、取消前の画像がメニュー中ずっと残り得ます。  
  **直し方:** メニューへ入る直前を描画確定の境界に加える。flushの同期結果・失敗を処理してからOpenMenuを再開してください。メニュー内の再入driveもflushできる形を保ち、外側のdrive終了だけを待つdepth／drivingフラグは追加しないでください。

- **P2 — 初回描画を遅らせると、Showが先行します。**  
  [item_host.rs:213](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/item_host.rs:213)、[item_window.rs:153](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/item_window.rs:153)  
  現在はCreate内で初期描画を終えてからShowします。Createの描画も単純にdirtyへ移すと、未描画の窓を先に表示することになります。  
  **直し方:** 初回Show直前にも必要な初期描画・Commitを保証する。Show／Position／topmost再適用の既存順序は維持してください。「drive一回につき一回」ではなく、**描画確定の境界ごとに一回**と定義すれば、Show待ちの新しい状態を増やさずに済みます。

- **P2 — flushも既存executorの再入防止・結果回収を通す必要があります。**  
  [指示書:74](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-crop-flicker.md:74)、[board_driver.rs:472](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_driver.rs:472)  
  現在、`executing`、HostFailure回収、effect-resultの先行処理は`execute`にあります。drive末尾で直接hostをflushすると、この仕組みから外れます。  
  **直し方:** 通常のflushは専用Actionなどで共通executorを通す。engineの借用を解放し、`executing=true`で描画し、同期結果とHostFailureを回収する。結果が新しいdirtyを作った場合は処理を続け、安定してから戻してください。stop／panic／cleanupでは未描画分を無理に描かず、破棄対象のdirtyを消します。既存の再構築経路以外の再試行は不要です。

- **P3 — 同型の入口と呼出経路の表を補正してください。**  
  [board_state.rs:1644](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:1644)、[board_state.rs:1939](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:1939)  
  表にはResetCrop、ResetActualSize、DPIによるC編集取消も追加してください。SetBorderと同じ束の画像更新が重なる場合も集約対象です。  
  また、実際の型名は`WindowModel`です。`material`はDriverのAction／sync_materials経由で実行され、`refresh_windows`自体は矩形・画面の照会だけで、hostの描画opsを実行しません。Driver外の直接host操作はcleanupのCloseAllItemsで、ここでは描画せず破棄します。

§3.2は**今回は見送り**を推奨します。まず確定している中間描画を除き、既存perfでsurface作成時間と見え方を確認する方が変更を分離できます。VirtualSurfaceのResizeは内容を新しい境界まで保持するAPIですが、Win32矩形との同期を保証するものではありません。余裕容量方式は、容量とclient寸法の管理を増やします。[Resizeの仕様](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositionvirtualsurface-resize)

§3.3の不採用も妥当です。ただし、surface上限超過だけを根拠にはできません。現行の`SurfacePlan`は既に描画面を上限へ縮めています。主な理由は、一時的な全画像HWNDによってhit test・DPI・表示形状の規則が増え、開始・終了時のずれも残る点です。

§7には、次を確定事項として書く案を推奨します。

1. **dirtyの所有者はhostの描画側一つ。** 保持するのはItemIdだけとし、flush時に最新のview／preview／borderと適用済みの物理寸法を読む。CloseItem・CloseAllItems・ResetRendererで対応分を破棄する。
2. **確定点は通常のキュー排出後、メニュー突入前、初回Show前。** 初期表示は例外として明記し、既存のZ操作順序を変えない。WM_PAINTやタイマーによる追加flushは作らない。
3. **通常flushは共通executorを通す。** 同期DPI結果と描画失敗を回収し、新しい効果を処理してから終了する。WndProcからengine／hostを借り直さない契約は維持する。
4. **描画とCommitを分離する。** 各dirty項目を一回ずつ描き、全surfaceのEndDraw後に、共有DComp deviceへ一回Commitする。同じdeviceの保留変更は一つのトランザクションになるため、この境界にそろえるのが自然です。[Commitの仕様](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositiondevice-commit)
5. **surface方式・gesture・座標・capture・保存規則は変更しない。** Win32矩形とDCompの同時反映までは保証しない。
6. **テストは本番Driverと共有する描画集約処理を通す。** effect列の検査だけでなく、flush時の実際の描画snapshotとCommit順を記録する。

追加テストでは、表の各入口に加え、メニュー開始時点で取消後の絵になっていること、初回描画→Showの順、material完了、複数Move、同期DPI、flush中の再入、描画失敗の既存経路、dirty後のClose／stopを検査してください。即時描画へ戻すと、中間snapshotまたは描画回数で落ちる構成が必要です。

ファイル変更・cargo実行は行っていません。