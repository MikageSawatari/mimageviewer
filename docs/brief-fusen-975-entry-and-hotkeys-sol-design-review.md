**判定: ACCEPT WITH CHANGES**

§2の起動条件・保存・メニュー・通知の説明は、おおむね現行コードと一致します。ただし、以下は実装前に確定が必要です。確認中に追加された `a6eba9ef2` の§3.9も読みました。

1. **P2: 案Aの「消えたことをDwmFlushで確認する」は成立しません。**  
   [指示書:130](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-entry-and-hotkeys.md:130)

   `DwmFlush`が待つのは呼出元の未処理DirectX更新で、セッション全体の描画完了ではありません。最小化後の画面がDesktop Duplicationの取得フレームに反映された保証には使えません。`IsIconic`による論理的な最小化確認とも別です。[MicrosoftのDwmFlush契約](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmflush)

   **直し方:** 今回は案Bを推します。案Cは§1の「ツールから全操作」に反します。案Aを採るなら、最小化と取得フレームの対応を保証する別の設計が必要です。DwmFlush自体が禁止のdelayというわけではありませんが、「1回待てば消える」の代用にはできません。App／boardスレッドに同期の描画待ちを追加する点も避けるべきです。

2. **P2: 旧形式の一律初期化は、既存の明示的な割当も消します。**  
   [指示書:61](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-entry-and-hotkeys.md:61)、[hotkey_preferences.rs:49](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/hotkey_preferences.rs:49)

   試用版には実際の利用者の設定があります。「新しい既定値を全部無効にする」という決定だけでは、保存済みの割当を消す承認までは確認できません。READMEへの記載だけで済ませるのは避けてください。

   **直し方:** 有効な旧文字列を `{enabled:true,key:旧値}`、旧`none`を「無効＋候補キー」へ一段だけ読み替える案を推します。既存割当もリセットする利用者承認があるなら、その決定を§9に記録すれば十分です。大きな移行機構は不要です。

3. **P2: 初回案内の一度だけ判定と保存の受け渡しが未定義です。**  
   [指示書:103](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-entry-and-hotkeys.md:103)、[board_state.rs:1321](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:1321)、[settings.rs:12067](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/settings.rs:12067)

   Appの印を更新するまでに複数のAddedが届く場合を決める必要があります。また、`Settings::save()`は非同期要求ではなく、ロック・バックアップ処理・SQLite保存を同期実行します。通知pollから呼ぶと新しいUIスレッドI/Oになります。

   **直し方:** boardからは、reducerが処理した成功Addedの事実だけをAppへ送ります。Appを案内済み判定の唯一の所有者とし、印をRAM上で直ちに立て、一度だけ案内を要求してください。永続化は、既存の設定書込みとの直列化を守るworker経路で行います。boardにも別の既出フラグを持たせたり、保存完了待ち・再試行を足したりする必要はありません。

4. **P2: 初回案内の印が、環境設定のOKで巻き戻ります。**  
   [指示書:104](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-entry-and-hotkeys.md:104)、[preferences.rs:3689](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ui_dialogs/preferences.rs:3689)、[preferences.rs:2989](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ui_dialogs/preferences.rs:2989)

   環境設定はSettings全体のコピーを編集し、OKで置き換えます。先に受理した画像のAddedが環境設定中に完了すると、live側の印をtrueにしても、後のOKでコピー内のfalseへ戻る経路があります。

   **直し方:** 印を利用者の編集対象から外し、設定確定時には最新のlive値を保持してください。独立画面のdraftもSettings全体ではなく、`RefBoardHotkeys`だけを持つ形にします。環境設定を表示中にAddedが完了する回帰テストが必要です。

5. **P3: 現在の登録結果には「失敗理由」がありません。draftへの表示も区別が必要です。**  
   [指示書:80](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-entry-and-hotkeys.md:80)、[service.rs:107](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/service.rs:107)、[preferences.rs:4965](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ui_dialogs/preferences.rs:4965)

   snapshotが保持するのは`Option<bool>`だけで、Win32のエラーコードはログにしかありません。また、現在の表示をそのまま移すと、候補キーを変更した行に、以前の確定済みキーの失敗が表示されます。

   **直し方:** 理由を表示するなら、登録時のエラーコードをsnapshotへ保持します。結果は操作と試行したキーに対応付け、draftが異なる場合は「変更後はOKで登録」等と区別してください。編集途中では登録せず、OK後の結果をsnapshotから受け取る形で十分です。

6. **P3: §3.9の早期returnでは、独立設定画面への入口まで消えます。**  
   [指示書:179](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-entry-and-hotkeys.md:179)、[ui_dialogs/ref_board.rs:70](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ui_dialogs/ref_board.rs:70)

   現在の「読み込み中／使用不可」のreturnを列生成前に残すと、「付箋ボードの設定…」も表示されません。独立した設定操作はboardの利用可否に依存させる必要がありません。

   **直し方:** 設定項目は常に生成し、board操作部分だけを読み込み中／使用不可表示に置き換えてください。

§9には、次を確定事項として書くことを提案します。

- **保存:** `enabled`と候補キーを分離する。runtimeの`Hotkeys::default()`は全部`None`、候補の既定値は保存用設定側で持つ。旧形式の扱いは指摘2の決定を記録する。「不正なkeyは保持」と「壊れたentryは既定へ戻す」の境界も明記し、一つの不正entryで他の操作やSettings全体を初期化しない。
- **起動:** 現行条件を維持する。なお、ツールは操作選択時より早い「サブメニューを開いた時」に`EnsureStarted`を送っています。直接の設定画面を開くだけなら起動不要です。一度始まったboardを、全キー無効になったためDormantへ戻す処理も追加しません。
- **メニュー:** §3.9の共通定義を採用する。登録結果はsnapshot内にあるため、別のキー集合を渡さず、snapshotから導出する。撤去するのは生成した選択キーであり、ボード名の文字`&`は保持する。Win32用の`&&`エスケープも残す。
- **独立画面:** draftは`RefBoardHotkeys`だけ。OKで共通の設定確定処理を通し、保存と`ApplyHotkeys`を要求する。キャンセルでは両方とも実行しない。環境設定・MCP・設定復元からの変更も、既存の適用経路を維持する。取り込み実装前は、その行を無効表示とし、OSへの登録も行わない。
- **OpenMain:** `None / Manager / Settings`の要求を一つの所有枠で持つ。現在の「公開→activate→menu ownerのhide」、同じ可視標本での消費、トレイ後処理より先の`PreserveForeground`を維持する。同じ画面への再要求でdraftを作り直さず、別モーダル・Remoteでは消費して拒否する。hide・終了・復元失敗の取消を両画面へ適用し、動画の技術的cloakでは取り消さない。
- **初回案内:** 成功Addedを対象とし、Loaded・失敗・Duplicatedでは出さない方針を明記する。案aを推します。既存の通知入力を変更せずに済みますが、§3.6.1にある利用者確認を済ませてから確定扱いにしてください。案内文は`notices.rs`で一元管理し、native通知とtoastへ二重表示しない。
- **取り込み:** 案Bを推し、利用者確認事項として記録する。既に決定された「取得してからメニューを開く」はホットキーのnativeメニューに適用し、ツール入口は選択後の取得として明確に区別する。Settings／Manager等を選んだ場合も、先取りした画素をメニュー終了で解放する。
- **detached:** rootの`main_hwnd`だけをApp所有の経路で操作するなら、detached述語やviewport変更は不要です。ただし`hide_to_tray`は他の保持窓も扱うため代用できません。全thread窓へのDWM属性変更も流用しないこと。案Bなら、この追加境界自体を避けられます。
- **見るだけ案内:** 現行コードは初回限定ではなく、ViewOnly適用時に通知します。今回が文言変更なら頻度を維持し、基本経路をツール／トレイ、補足を登録成功したキーにします。古い「環境設定の付箋ボード」という案内も更新します。

テストには、保存済み割当の扱い、無効entryの候補保持、未実装キーの未登録、draftと登録結果の食い違い、連続AddedとApp処理の遅延、環境設定OKによる印の巻戻り、OpenMain両種類のhide／modal／cloak／全画面経路、ボード名に`&`を含む場合を追加してください。最小化やDWMの成立をfakeの呼出順だけで証明した扱いにはできません。

ファイル変更・cargo実行は行っていません。