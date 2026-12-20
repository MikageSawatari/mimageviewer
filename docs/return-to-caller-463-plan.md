# §1.463 外部アプリから開いた閲覧を閉じたら、一覧を前に出さず元のアプリへ戻る — 設計

状態: **設計の第 9 版 (2026-12-14)。独立レビュー第 9 回 ACCEPT。利用者は今の案 (閉じたらメインも戻す) を採り、§14 の Q1〜Q8 はすべて決まった (Q5 は動画・音声も最初の版に入れる)。§5.3 の窓の入れ替えでの引き継ぎは、detached 憲法 §2 に照らして構造的な修正である旨に、独立レビューと統括が合意し、detached-rework-plan §11 に記録した (2026-12-14)。実装は未着手**。v6.3 向け。
担当: 設計 ClaudeCode Opus 5.5 / high。実装 Codex GPT-6.1 Sol / high。独立レビュー GPT-6.1 Sol / xhigh (実装者と別)。
作業ブランチ: `feat/return-to-caller-463` (worktree `G:\home\mimageviewer-return463`、ローカル `master` の `a4f32e914` から)。
関係する文書: [browser-to-miv-plan.md](browser-to-miv-plan.md) (ブラウザ連携の設計、§9・§13)、[browser-to-miv-impl-plan.md](browser-to-miv-impl-plan.md) (実装の段階 2〜5)、[detached-rework-plan.md](detached-rework-plan.md) §2・§11、[next-release-backlog.md](next-release-backlog.md) §1.463。

この文書のコードの行番号は `a4f32e914` のもの。実行時の挙動について、設計担当自身の観測は無い。観測は出どころを書く。Win32 の前面化・z-order の主張は、コードと Microsoft の仕様からの見込みで、実機では確かめていない。

## 1. 要望と今の動き

### 1.1 要望 (5ch)

- 旧スレ >>477 (2026-09-28): 別のソフトから mIV を呼び出し、画像を閉じた後はサムネイル一覧を前に残さず、元のソフトへ戻りたい。>>479 で、トレイ常駐を使って閲覧の終了時に窓を隠す案を検討すると回答した。
- 新スレ >>153 (2026-12-13): 他のアプリからパスを渡したら、一覧を通らずにビューアで直接表示したい。表示中・閉じた後も一覧へ戻さず、起動済みの mIV へ渡す形が理想。
- 新スレ >>155・>>156 (報告者の報告): 画像のパスを渡すと、どちらの「本の表示モード」の設定でもビューアで開く。zip のパスを渡すと、「開くとき、ページ一覧を表示」ではページ一覧になり、「開くとき、ページを表示」にするとビューアで開いた。
- >>157・>>158 (5ch 担当の回答): 単体の画像は設定に関係なくビューアで開く作り。zip・PDF・フォルダは本の表示モードに従う。表示の設定とは別に、直接ビューアで開いて一覧を前に出さない呼び出し方を検討する。

### 1.2 今の作り (コード読み)

- **単体の画像・動画・音声は常に全画面で開く** (`startup_file_should_open_fullscreen`、[startup_ops.rs:3140](../src/app/startup_ops.rs))。>>156 の報告はこの作りと一致する。>>155 の「画像で一覧になった」は、報告者が >>156 で zip のときの話として言い直している (5ch の書き込みの読み。報告者には追加の確認を頼まない)。
- **書庫・PDF・フォルダは「本の表示モード」に従う** (`startup_openable_should_auto_fullscreen`、同 3147。`effective_auto_fullscreen_zip_pdf`・`auto_fullscreen_image_folders_enabled`、[settings.rs:10626](../src/settings.rs))。フォルダは、自動表示の予約の後も下流で設定と画像本の判定を見る ([app.rs:33788](../src/app.rs)・[app.rs:35552](../src/app.rs)・[app.rs:41838](../src/app.rs)・[app.rs:42132](../src/app.rs))。
- **起動済みの mIV への通常の受け渡しは、メインの窓を前に出す**。2 重起動の open-path pipe と activation event がメインを前面化し、全画面を閉じると一覧へ戻る。
- **ブラウザ連携の仕組みは、メインを前に出さない** (v6.0 系で出荷)。
  - 専用の pipe `mImageViewerBrowserView_v1` と `--browser-view <位置> -- <パス>` ([crates/browser-view-ipc/src/lib.rs](../crates/browser-view-ipc/src/lib.rs))。activation event を立てず、launcher が `AllowSetForegroundWindow` で前面化の権限を core へ渡す。
  - 要求の意図 `ViewerOpenIntent::BrowserOverlay { placement }` ([external_open.rs:49](../src/app/external_open.rs)) を、受付・解決・一覧の復元待ち・表示の確定まで運ぶ。
  - 表示先は常に別窓。フル機能では一覧と連動する窓 (F12 の窓と同じ種類) を作り、複数ウィンドウでは新しい独立窓を作る (`prepare_browser_overlay_open`、[browser_presentation.rs:69](../src/app/browser_presentation.rs))。窓の用途 `DetachedWindowPurpose::BrowserView` を作るときに決めて窓に持たせる (`DetachedWindowSeed::for_adoption`、同 21)。
  - 利用者が閉じたときはメインへフォーカスを送らない (`DetachedCloseFocus::Skip`、[detached_close.rs:25](../src/app/detached_close.rs))。位置は保存しない。F12 は拒否して知らせる。窓は常に枠付きで作る。
  - トレイ・最小化から受けたときは、メインと保持中の窓の表示を全部戻し、前面化だけを新しい窓に限る (`restore_for_browser_overlay`、`MainRestorePolicy::PreserveForeground`)。
  - 対象は静止画だけ (`viewer_item_supports_detached_still`、定義は [app.rs:70367](../src/app.rs)、表示先の決定での使用は [app.rs:78115](../src/app.rs))。別窓そのものは動画・音声も表示できる (`viewer_item_supports_session`、[app.rs:70063](../src/app.rs))。
- **トレイ常駐は既定で OFF** (`minimize_to_tray_on_close`、既定 false、[settings.rs:9355](../src/settings.rs))。トレイのアイコンは設定が ON のときだけある。
- **変換の確認・パスワードの入力は、要求を持つ context の窓に出る。状態を持つ context と、確認を描く窓は別に決まる** (独立レビュー第 6 回 P3・第 7 回 P1)。RAR の変換の確認 ([archive_convert.rs:1536](../src/ui_dialogs/archive_convert.rs)) は App 共通の状態を ROOT の service で処理する ([archive_convert.rs:1010](../src/ui_dialogs/archive_convert.rs)) が、描画先は `archive_convert_dialog_viewport()` ([update_phases.rs:2202](../src/app/update_phases.rs)) が決める。メインの context が通常の全画面 (埋め込みでない) を保持しているときは、その全画面の viewport に描く ([ui_fullscreen.rs:32532](../src/ui_fullscreen.rs))。EPUB の変換の確認 ([epub_convert.rs:852](../src/ui_dialogs/epub_convert.rs))・PDF のパスワードも、メインの context の通常の全画面ではその viewport の callback が描き、それ以外は ROOT が描く ([update_phases.rs:2229](../src/app/update_phases.rs) の条件)。独立した物理 context にある要求の確認は、その窓に出る ([ui_fullscreen.rs:28893](../src/ui_fullscreen.rs)・[viewer_context_registry.rs:3092](../src/app/viewer_context_registry.rs))。どれも最初のページを開く前。

### 1.3 足りないもの

1. ブラウザ連携の引数は位置が必須で、一般向けに案内していない。
2. 書庫・PDF・フォルダを渡しても、ブラウザ連携の経路は通らない (ブラウザは画像しか渡さない)。フォルダは下流の設定の判定も外す必要がある。
3. 閉じた後、メインの窓が残る。トレイ・最小化から戻したメイン、未起動から起動したメインは表示されたままで、元のアプリより前に来る余地がある。フォーカスを送らないだけでは、Windows が次に前へ出す窓をメインにする余地を消せない。

## 2. 方針の要約

- **新しい一般向けの引数を 1 つ足す** (仮の名前 `--view`、§3)。付けたときだけ効く。付けない起動・関連付け・D&D・2 重起動の挙動は今のまま。
- 中身は**ブラウザ連携の要求と同じ経路**に載せる。要求の意図を一般化し、受信したときの `ExternalViewReceived { placement: Option<..> }` と、App が採用した後の `ExternalView { placement, main_return: MainReturn }` を型で分ける。ブラウザの要求は `placement: Some` の場合にする。新しい受付・pipe・窓の種類は作らない。
- **メインを戻す先 (`MainReturn`) は、App が要求を採用した 1 か所 (§4.1 の 3) で決め、同じ要求 ID のまま `ExternalViewReceived` から `ExternalView` へ変換する**。以後は要求 → 採用 → 窓の seed → 窓の持ち物 → 閉じる値 (`DetachedCloseOwner`) と値で運ぶ (§6.3)。閉じた後に問い合わせ直さない。
- 書庫・PDF・画像だけのフォルダは、**本の表示モードに関係なくページを開く** (§5.2)。表示の窓を作れずに一覧で終わったときは、メインを前に出す (§5.4)。
- 動画・音声も同じ別窓で開き、閉じたら同じ規則で戻す (§5.3、Q5 の決定)。

## 3. 引数の形

```
mimageviewer.exe --view "C:\path\to\image.jpg"
mimageviewer.exe --view -- "C:\path\to\--odd-name.jpg"
```

- `--view <パス>`。パスは 1 つだけ。`--view -- <パス>` も受ける (パスが `--` で始まるときのため)。どちらも、`--view` の後にパス以外を置かない。
- 相対パスは、呼び出した側のプロセス (launcher・core) の作業フォルダで絶対パスにしてから送る (今の `parse_cli` と同じ)。
- 位置の指定は一般向けには無い。窓は F12 の別ウィンドウと同じ保存位置で開く (§5.1)。
- `--browser-view <位置> -- <パス>` は内部の引数のまま残し、形を変えない (中継 exe が使っている)。
- `--view` と `--browser-view` を同時に書いたら、引数の誤りとして起動を止める (今の `--browser-view` の誤りと同じ扱い)。
- `--data-dir` など、ほかの既存の引数と並べてよい。共有 crate の `option_takes_value` に `--view` を足し、launcher ([main.rs:761](../crates/launcher/src/main.rs)) と core ([lib.rs:2796](../src/lib.rs)) の既存の option-value の表も同じにそろえる。既存の引数の値としての `--view` (例: `--perf-log-path --view`) や、`--` の後のフラグに見えるファイル名を `--view` と誤解しない。
- 共有 crate `mimageviewer-browser-view-ipc` が CLI の解析を 1 か所で持つ。crate の名前は変えない (中身が外部からの表示一般になることはコメントに書く)。
- wire: `Request.placement` を `Option<Placement>` にする。`PROTOCOL_VERSION` を 2 に上げる。launcher と core は同じ版でしか話さない今の決まり (application_version の照合) はそのまま。古い core が起動しているときは、今と同じく「mIV を再起動してください」で終わる。`main_return` は wire に載せない (core が受付で決める)。

**利用者に決めてもらう点**: 引数の名前 (§14 Q1)。

## 4. 経路

### 4.1 起動済み

1. launcher が `--view` を読み、mutex で起動済みと判断したら、既存の browser の pipe へ 1 回だけ接続する。server PID を取り、`AllowSetForegroundWindow(pid)` の後に要求を送る (`browser_view::try_existing`、定義 [crates/launcher/src/browser_view.rs:16](../crates/launcher/src/browser_view.rs)、呼び出し [main.rs:222](../crates/launcher/src/main.rs))。
2. core の listener が受けた直後に `ActivationOpenPath::received` を呼び、`ExternalViewReceived { placement: None }` の要求として既存の activation チャネルへ入れる。activation event は立てない。
3. **採用の確定点**: `start_startup_open_request_with_navigation` ([startup_ops.rs](../src/app/startup_ops.rs)) の中で、拒否 (Remote・構成エディタ)・再保留 (文書モーダル 677 付近、EPUB の削除中の lease の拒否 735 付近) をすべて通り、**lease の取得に成功した後、既存の要求の退役 (`admit_explicit_main_open_request`、776 付近) を始める前**に、`main_return` を決めて `ExternalViewReceived` を同じ要求 ID の `ExternalView` へ変換する。下流へ渡す owner (`StartupOpenPathOwner`) の要求値も、変換した値にそろえる。
   - `poll_activation_open_paths` の最新 1 件の選別では決めない (その後にも再保留があり、古いメインの状態が残るため。独立レビュー第 2 回 P2-4)。
   - 再保留でチャネルへ戻す要求は `ExternalViewReceived` のまま戻す。最新 1 件で置き換えられた要求は、変換されないまま捨てられる。
   - `ViewerOpenRequest` は `Copy` の値なので、共有のものへの書き込みではなく、値の変換として扱う。下流 (seed・閉じる処理) が `ExternalViewReceived` を受けたら実装の誤りとし、テストで検査する。
   - 未起動 (`InitialStartup`) も同じ確定点を通り、そこで `NotRunning` に決める。
4. 受付は 2 重起動と同じ (Remote の操作中・構成エディタ中の拒否、文書モーダル中の保留、最新 1 件、★固定の範囲外の拒否)。拒否のときの前面化はブラウザ連携の表 (impl-plan 段階 4) と同じ。拒否は知らせが要るので、メインを前に出す。

### 4.2 未起動

- launcher は元の引数のまま core を起動する。core は CLI から同じ意図 (`ExternalViewReceived`) を `InitialStartup` の持ち主に持たせる (今の `--browser-view` と同じ、[lib.rs:1481](../src/lib.rs))。採用の確定点 (§4.1 の 3) で `main_return` を `NotRunning` にする。
- メインの窓は通常の起動どおり表示され、その上に表示の窓が開く (ブラウザ連携の §13 Q16 と同じ)。メインを出さずに起動する形は、起動時の表示の経路を変えるので作らない。閉じた後のメインの扱いは §6.3。
- サブ PC の観測 (今のブラウザ連携 v6.1 系、観測はサブ PC 担当、2026-12-14): 未起動から開くと、メインが 0.3 秒前面になった後、表示の窓が前面になった。閉じた後はメインが前面に残った。閉じた後の前面は §6.3 (Q2) でメインを隠す・アクティブにしない最小化にすれば前面の候補から外れる見込み (未確認、§6.2)。**起動時の 0.3 秒の前面は、利用者の判断で今回は足さない** (起動の経路を変えるため)。

### 4.3 core どうしの競合

launcher が未起動と判断して core を起動した後、core が mutex を取る前に別のインスタンスが起動した場合は、今の browser の分岐 ([lib.rs:1667](../src/lib.rs) 付近) と同じく新しい pipe へ渡して終える。旧 pipe・activation event・別の core の起動へ進まない。`--view` もこの分岐を通る。

## 5. 表示先と対象

### 5.1 表示先 (ブラウザ連携と同じ)

| ビューアモード | 表示先 |
|---|---|
| フル機能 (既定) | 一覧と連動する別窓 (F12 の窓と同じ種類)。F12 の設定が OFF でも、この要求は別窓で開く。前の連動窓は「外部の要求による置き換え」で閉じる |
| 複数ウィンドウ | 新しい独立窓。前の窓は残る。ただし動画・音声を開くときは、今の規則どおり保持中のメディアの窓 (`ParkedLive`) を `Replaced` で閉じる ([app.rs:78112](../src/app.rs)・[app.rs:72967](../src/app.rs))。複数のデコーダーを保持する仕組みは足さない (独立レビュー第 8 回 P2-3) |

- **位置**: 位置の指定が無いので、F12 の別ウィンドウの保存位置で開く (`install_detached_window_seed` に `placement: None` を渡し、既存の通常の seed に任せる。新しい位置の保存先を作らない)。
- **位置の保存** (2026-12-21、§1.1168 の利用者決定で改訂): 位置の指定が無い `--view` は、大きさ・位置・最大化の状態を F12 の窓と同じ保存先へ保存する。指定のあるブラウザ連携の窓は保存しない。12-14 の「保存しない」決定 (§14 Q4) を改め、新しい保存先は作らない。
- **枠**: ブラウザの要求と同じく、常に枠付きで作る (F11 を引き継がない)。窓の中で F11 は使える。独立レビュー第 1 回 P2-5 で、F11 の状態は旧窓の終了と新しい窓の初期化で消えるため「F12 の窓の F11 を引き継ぐ」には新しい捕捉と受け渡しが要ると分かった。今回は持たない。**利用者に決めてもらう点** (§14 Q3)。
- F12 はこの窓では使えない (ブラウザの窓と同じ拒否)。知らせの文言は「外部から開いた窓では F12 は使えません」に改め、ブラウザの窓も同じ文言にする (§8)。
- 編集の道具の可否は既存どおり (フル機能の連動窓では使える、複数ウィンドウの窓では使えない)。
- フル機能では、メインの一覧はそのファイルのフォルダ (本ならその本) へ移る。これは今の 2 重起動の受け渡しとブラウザ連携と同じ。

### 5.2 単体の画像・書庫・PDF・フォルダ

| 渡したもの | 開き方 |
|---|---|
| 単体の画像 (静止画・アニメーション画像・RAW) | その画像を表示の窓で開く。前後の移動は親フォルダの兄弟 (今の直接指定と同じ) |
| 書庫 (ZIP・RAR・7z など)・PDF・EPUB | **本の表示モードに関係なく、ページを表示の窓で開く**。開くページは今の「続きから」の決まりどおり。変換の確認・パスワードの入力は §5.5 |
| フォルダ | 今の自動表示と同じ**画像本の判定** (`scanned_folder_is_image_book`) に当たるときだけ、本の表示モードに関係なくページを表示の窓で開く。当たらないときは一覧で終わる (§5.4) |

- **強制の表示は、通常の設定による自動表示と分けて、要求の持ち主から求める**。今の `auto_fullscreen` (予約の bool) は「設定または要求による表示」をまとめた値として残し、下流でフォルダの設定を見る 4 か所 (§1.2) は、要求の意図が `ExternalView` なら設定の判定を飛ばす (画像本の判定は残す)。4 か所のうち navigation を持たない関数 (35552 付近の実体化、42132 付近の準備など) には、呼び出し側が navigation の要求から求めた方針 (「設定による」/「要求による」の 2 値の型) を明示の引数で渡す。App に「次の 1 回だけ」の印を新しく置かない。通常の要求・しおりの判定は変えない。
- **対象の決め方 (2026-12-14、段 B の実装で 5 か所目が見つかった後に規則で書き直した)**: 「4 か所」は数え上げではなく例。**採用した外部の要求が最初のページの表示に届くまでの経路の上で、フォルダの自動表示の設定 (`auto_fullscreen_image_folders_enabled` など) または本の表示モードの設定を見る箇所はすべて**、同じ表示方針 (2 値の型) で設定の判定を飛ばす (画像本の判定は残す)。5 か所目はスマートフォルダの一覧の中の実フォルダ (`smart_folder.rs` の `adopt_smart_child_ready`。`--view` で渡すと要求の採用を保ったまま届く)。要求が通らない経路 (一覧の UI の表示・Remote・初回設定など) の同じ設定の参照は対象外で、変えない。実装担当は、対象にした箇所と対象外にした箇所を一覧で報告し、規則で分けられる箇所では止まらない。
- 本の読み込み・続きからの位置・RAR / EPUB の変換の後の最初のページの表示まで、要求の採用 (`ViewerOpenAdoption`) を運ぶ。独立レビュー第 1 回のコード読みでは、RAR は navigation を保った段階の経路 ([app.rs:33677](../src/app.rs)・[app.rs:41562](../src/app.rs))、PDF は復元の持ち主から採用を取り ([app.rs:46146](../src/app.rs))、EPUB は変換後へ復元の値を渡し ([epub_convert.rs:748](../src/ui_dialogs/epub_convert.rs))、最初のページの表示 ([app.rs:46624](../src/app.rs)) へつながる。テストはこの実経路を通し、要求 ID まで照合する。届かない経路があれば、実装担当は止めて設計担当へ返す (新しい持ち主・印を足して埋めない)。

### 5.3 動画・音声 (Q5: 最初の版に入れる)

利用者の判断 (2026-12-14、統括経由): 動画・音声も「閉じたら元のアプリへ戻る」を最初の版に入れる (「動作が揃ってないと不具合にしか見えない」)。§1.1093 は §1.463 に統合して取り下げ。

**表示先**: 外部の要求で渡されたものが動画・音声 (`GridItem::Video` / `GridItem::Audio`) なら、静止画と同じく別窓 (`ViewerPresentation::DetachedWindow`) で開く。別窓が動画・音声を表示する仕組みは今もある (`viewer_item_supports_session` が Video・Audio を含む、[app.rs:70063](../src/app.rs)。動画は別窓の子の native presenter `NativeVideoPlacement::DetachedViewerChild`、音声は egui の別窓、[app.rs:70083](../src/app.rs))。連動の窓か独立の窓かは、今の設定の決まり (`effective_media_in_media_window`、[settings.rs:10639](../src/settings.rs)) のままにする。新しい表示の仕組みは作らない。

**振り分けの境界** (第 6 版までの「通常の要求へ変換する」2 か所を改める):
1. 一覧の項目を開く経路: `open_fullscreen_with_metadata_boundary_inner` ([app.rs:78743](../src/app.rs)) の先頭で、採用の要求が `ExternalView` なら、表示先の判定 (`requested_viewer_presentation_for_open`、[app.rs:76898](../src/app.rs)) で、静止画に限らず `viewer_item_supports_session(idx)` に当たる項目を `DetachedWindow` にする (今のブラウザの分岐 `browser_linked_viewer_session() && viewer_item_supports_detached_still(idx)` を、要求の意図から求める形に一般化する。App に印は置かない)。**表示先の確定 ([app.rs:78115](../src/app.rs) の `browser_overlay` の分岐。静止画の条件がある) も同じく `viewer_item_supports_session` に一般化する** (独立レビュー第 7 回 P2。変換を外すだけでは、動画・音声は設定による通常の表示先へ進む)。`viewer_item_supports_session` に当たらない項目だけ、第 6 版どおり通常の要求 (`ViewerOpenIntent::Preferences`) へ変換する (要求 ID・origin・選択の方針を保ち、変換の時点で 1 回だけ `MainRestorePolicy::Activate`)。
2. 隠し拡張子の DirectMedia: `install_direct_media_reader_for_open` ([startup_ops.rs:2739](../src/app/startup_ops.rs)) で、準備済みのデータの `GridItem` ([startup_ops.rs:189](../src/app/startup_ops.rs)) に同じ規則を当てる。
- 上の 3 か所 (表示先の判定・表示先の確定・DirectMedia) のほかに、静止画を前提にした外部用の分岐が見つかったら、実装担当は止めて設計担当へ返す。
- 外部用の準備 `prepare_browser_overlay_open` ([app.rs:78816](../src/app.rs)) が動画・音声の項目でも成り立つか (旧い読み手の置き換え・選択の受け渡し) は、実装担当がコードで確かめる。静止画専用の前提があれば、止めて設計担当へ返す (動画用の印や分岐を足して埋めない)。
- 本の続きからのページが動画・音声のときも、1 の規則で別窓に開く。

**同じ窓の中での行き来**: 窓の用途と戻す先は、窓 (runtime) が続く限りその窓のもの。
- **今の移動の制限は変えない** (独立レビュー第 8 回 P2-2): 独立した静止画の窓 (複数ウィンドウの窓など) から動画・音声への移動は、今も受付で拒否して知らせる (`should_block_detached_independent_still_navigation_to_video`、[app.rs:76849](../src/app.rs)・[ui_fullscreen.rs:47876](../src/ui_fullscreen.rs))。外部から開いた窓でもこの拒否は保つ。静止画から動画・音声へ移れるのは連動の窓 (フル機能) だけで、そのときは同じ runtime のまま。動画・音声を直接渡したときは、最初から別窓で動画・音声を開くので、この制限に当たらない。マニュアルには書かない (今と同じ挙動で、戻る動きに関わらないため)。中身が静止画・動画・音声のどれかでは変えない (独立レビュー第 3 回 P1-2)。
- **音声モード** (動画の ♪ / Z): 同じ窓の中の状態 (`video_audio_mode`) で、窓・runtime・ID を変えない (別窓での音声モードは今も同じ窓で音楽の表示に切り替わる、[native_video.rs:14902](../src/app/native_video.rs) のコメントと既存のテスト `detached_video_audio_mode_f11_toggles_borderless_without_unhiding_presenter`)。音声モードの間は native presenter を隠し、閉じる操作は egui の別窓の閉じる経路 (§6.3) を通る。メインの側の再生へ移る経路は無い (コード読み)。新しい扱いは要らず、テストで固定する。
- **native の動画の閉じる値**: 閉じる値 (`DetachedCloseOwner`) は native の動画の退役まで型付きの理由を運んでいるが、外側へは返していない (独立レビュー第 4 回 P2-3)。native の閉じるイベント・Esc は `handle_fullscreen_close_request_immediate` を呼び ([native_video.rs:6813](../src/app/native_video.rs)・同 7144・同 13341)、共通処理 ([app.rs:89524](../src/app.rs)・同 89570) は閉じる値を退役に使うが、戻り値は閉じる値を持たない outcome だけ ([close_return.rs:24](../src/app/close_return.rs))。表示の遷移中の `DeferredTerminalClose` の結果も閉じたかどうかだけ ([native_video.rs:3219](../src/app/native_video.rs))。そこで、この共通の入口と terminal effect の結果から**閉じる値を返し**、native のイベント処理と投影の外側まで運んで §6.3 の 4 の判定に渡す。安定した表示と遷移中の両方でテストする。
- **独立のメディアの窓から静止画への入れ替え** ([app.rs:78335](../src/app.rs) `exchange_independent_media_window_for_still`): フル機能で動画の窓の設定が ON (複数ウィンドウでない) のとき、独立のメディアの窓で静止画へ移ると、旧い窓の session を閉じ、新しい ID の窓を作る (条件は [app.rs:78296](../src/app.rs) 付近。**複数ウィンドウでは入れ替えず、同じ ID・runtime のまま静止画へ移る**、[detached_media_exchange_tests.rs:269](../src/app/detached_media_exchange_tests.rs)。独立レビュー第 8 回 P3)。今は新しい窓の runtime を seed なしで作るので、用途は `Normal` になる (`DetachedWindowManager::entry_mut`、[detached_window_manager.rs:365](../src/app/detached_window_manager.rs))。**この入れ替えで、旧い窓の用途と戻す先を、新しい窓の作成の seed として渡す** (位置と枠の状態を同じ関数の中で旧い窓から読み、新しい窓へ書いているのと同じ形、[app.rs:78349](../src/app.rs)〜78391)。旧い窓の runtime の**今の値** `(purpose, main_return)` を退役の前に読み (採用の確定点で `Keep` に下がった値もそのまま運び、責任を復活させない)、新しい ID の作成で `install_detached_window_seed` (`DetachedWindowSeed` に `purpose`・`main_return`) を通す。
  - **作成の順序を構造で決める** (統括の合意の条件。`create_with_purpose` は `or_insert_with` なので、新しい ID の runtime が先に `entry_mut` を通る呼び出し (`transition_detached_window_state`・`update_detached_window_runtime_flags`・`set_detached_window_runtime_placement`・`reset_active_detached_viewport_runtime_for_new_window` の中の host の操作など) で `Normal` として作られていると、渡した値は黙って捨てられる。独立レビュー第 8 回も同じ点を指摘):
    1. 入れ替えでは、新しい ID を取った直後 ([app.rs:78380](../src/app.rs) の `replace_mounted_detached_window_binding` の直後)、ほかの runtime の操作より前の 1 か所で、seed を使って runtime を作る。
    2. 用途付きの作成の入口 (`create_with_purpose` と seed を入れる関数) は、**同じ ID の runtime がすでにあり、用途・戻す先が渡した値と食い違うとき、黙って捨てずに型の付いた失敗を返す** (呼び出し側は debug で assert、release ではログ)。順序の誤りはテストで必ず見つかる。今の通常の作成の経路 ([app.rs:71118](../src/app.rs)・[app.rs:73603](../src/app.rs)) もこの入口を通るので、同じ検査が掛かる (今の経路で食い違いが出たら、実装担当は止めて返す)。閉じ方は `User` でないので、入れ替えでメインは戻さない。ブラウザの用途も同じ規則で運ぶ (用途は窓の作成の属性で、入れ替えは作成なので)。
  - §6.3 の 2 の「窓の持ち物の値を変えるのは、作るときと `Keep` に下げるときの 2 か所だけ」は保たれる (入れ替えは新しい窓を作るとき)。値の持ち主は旧い窓から新しい窓へ 1 つのまま移り、同時に 2 つの窓が責任を持つことは無い (旧い窓の runtime はこの関数の中で消える、[app.rs:78370](../src/app.rs))。
- **窓そのものが終わる** (別窓でない表示への移行で旧 session を終える [app.rs:78195](../src/app.rs)) ときは、閉じ方が `User` でない終わり方として扱い、戻さない。後を継ぐ表示は通常のもの。

**detached 憲法 §2 との照合 (入れ替えでの引き継ぎ)**: 症状パッチではなく構造的な修正である、と主張する。
- 壊れている前提: 「窓の用途は作成の属性」(`create_with_purpose` のコメント「Purpose belongs to creation, never to host replacement, park or F11」、[detached_window_manager.rs:370](../src/app/detached_window_manager.rs)) なのに、入れ替えは新しい窓の作成でありながら作成の seed を渡していない。そのため、同じ利用者の閲覧の続きが、ID の交換だけで別の用途の窓になる。直し方は、作成の入口 (seed) に、作成の属性を正しく渡すこと。
- §2 の 3: App に新しい bool / Option を足さない。値は `DetachedWindowRuntime` と seed にある (§6.3 の 2)。
- §2 の 4: 位置の新しい保存先・同期経路を作らない。位置は今の経路のまま。
- §2 の 5・6: 時間窓・ヒューリスティックを使わない。判定は入れ替えの関数の中の、同じ所有境界の事実 (旧い窓の runtime) だけ。
- §2 の 7: 触る範囲は `exchange_independent_media_window_for_still` と seed の型だけ。
- ClaudeCode・Codex の双方のレビューで合意を取り、合意の後、実装の前に detached-rework-plan §11 へ記録する。

**マニュアル**: 「外部から開いた画像・動画・音声・本を閉じると、元のアプリへ戻る」。動画・音声を対象外とする文言は書かない。

### 5.4 表示の窓を作れずに一覧で終わるとき

画像本に当たらないフォルダ・空の本・表示できる画像の無い本・変換の確認の取り消しなどで、**採用した**外部の要求が表示の窓を作らずに終わったときは、**メインを前に出す** (`MainRestorePolicy::Activate`、既存の受付の拒否と同じ考え方)。利用者が結果を見られるようにするため。前に出す操作は、既存の拒否のときの helper (`foreground_browser_open_refusal` と同じ `activate_main_window` + トレイからなら `sync_after_restore`) を使い、トレイからでも表示と同期を戻す。戻す先の値はその要求と一緒に捨てる。

**要求を伴う終端の結果** (独立レビュー第 2 回 P1-3): `StartupOpenApplyOutcome::Opened` は表示の完了ではなく、非同期の読み込み・変換への引き渡しも含む ([startup_ops.rs:1408](../src/app/startup_ops.rs) は渡したところで戻る)。そこで、要求を持つ既存の continuation を**消費する境界**から、その要求を伴う終端の結果を返す。

| 終端 | 今の形 | 直し方 |
|---|---|---|
| 解決の完了 (開けない・拒否) | `StartupOpenApplyOutcome::{NotOpenable, Refused}`。loader の拒否もこの outcome で返り、完了側 ([startup_ops.rs:1422](../src/app/startup_ops.rs)・[startup_ops.rs:2363](../src/app/startup_ops.rs)) はログだけで前に出さない (受付の段の拒否だけが `foreground_browser_open_refusal` を通る) | 完了側で、owner の要求が `ExternalView` なら `NotOpenable`・`Refused` の両方で前に出す。受付の段で前に出した拒否と重ならないことをテストで固定する |
| 書庫・PDF の後回しの open | `DeferredFsReopen` (要求を含む) を消費して `DeferredFsOpenOutcome` だけを返し、`handle_deferred_fs_open_outcome` ([app.rs:46734](../src/app.rs)) は要求を知らない | 消費する側で `(DeferredFsOpenOutcome, ViewerOpenAdoption)` を返し、`ArchiveBookList`・`ArchiveDfsNoPage`・`LastBookUnavailable` のうち一覧に着くもので、要求が `ExternalView` なら前に出す |
| フォルダで開けるページが無い | 自動表示の分岐 ([app.rs:49951](../src/app.rs) 付近) の `else` が一覧に着く | 同じ分岐が持っている `viewer_adoption` で判定して前に出す |
| 画像本でないフォルダ | 自動表示に進まず一覧に着く (§5.2 の方針の型が「要求による」なのに表示しない) | 同じ実体化の処理で、方針の型と要求から前に出す |
| 変換の確認の取り消し | RAR・EPUB の変換の状態が取り消しで終わる | 変換の状態が持つ要求で判定して前に出す |
| 開けるページが無い (通常の後回しの open) | `DeferredFsOpenOutcome::NoPlayableItem` ([app.rs:46586](../src/app.rs) で返し、消費は [app.rs:46765](../src/app.rs)) | 後回しの open の行と同じく、要求を伴う結果で前に出す |
| PDF のパスワードの取り消し | 要求を `take()` して戻す・取り消す別の経路 ([app.rs:47672](../src/app.rs)) | 取り出した要求で判定して前に出す |

- **古い要求の置き換え・取り消しは終端ではない**: 新しい要求に置き換えられた (最新 1 件、`admit_explicit_main_open_request` による退役) 要求の continuation は、退役の経路で捨てられ、上の終端の結果を通らない。前に出さない。
- 上の表のどれにも当たらない着地点が見つかったら、実装担当は止めて設計担当へ返す (印を足して埋めない)。

### 5.5 メインの context の確認が出るとき (RAR の変換・EPUB の変換・パスワード)

- メインの context が持つ確認は、ROOT か、メインの context が保持する通常の全画面の viewport に出る (§1.2)。トレイ・最小化のままでは確認が見えず進めない。そこで、**メインが持つ確認の状態へ遷移する時点で、メインがトレイに隠れている・最小化されているなら、要求の種類を問わずメインを前に出す** (`MainRestorePolicy::Activate`、トレイからは表示と同期も戻す。独立レビュー第 5 回 P1-2)。外部の要求に限らないのは、外部の窓を閉じてメインを戻した後に、一覧の操作 (お気に入り・履歴などからの移動、[app.rs:28947](../src/app.rs)・[app.rs:40349](../src/app.rs)) の非同期の preflight・scan の先で確認が出る経路があるため。要求の一覧の述語や新しい保留の状態は要らない。
- **前に出すのは、確認を描く窓** (独立レビュー第 7 回 P1。状態を持つ context がメインでも、描画先が ROOT とは限らない)。
  - 描画先は既存の表示先の決定から求める: RAR は `archive_convert_dialog_viewport()` ([update_phases.rs:2202](../src/app/update_phases.rs))、EPUB・PDF は [update_phases.rs:2231](../src/app/update_phases.rs) の条件 (専用の viewer の viewport の callback が描くか、ROOT が描くか)。この 2 つを、表示先の判定を書き写さない 1 つの問い合わせ (「メインの context の確認を描く viewport」) にまとめ、描画と前面化の両方から使う。
  - 描画先が ROOT: メインを前に出す (`MainRestorePolicy::Activate`。トレイからは表示と同期も戻す)。
  - 描画先が全画面の viewport: トレイからは既存のトレイからの復帰 (表示を全部戻す) を通したうえで、全画面の viewport に復帰の命令 (`Minimized(false)`・`Visible(true)`・`Focus`) を出す。**命令を出す部分は `restore_fullscreen_focus_from_main` ([app.rs:77941](../src/app.rs)) から共通の関数に抜き出し、確認の遷移からはその関数を直接 1 回呼ぶ**。`restore_fullscreen_focus_from_main` の 250ms の debounce ([app.rs:77959](../src/app.rs)) と、video の遷移中の z-order の回復の判定は、main focus の回復の側だけに残す (独立レビュー第 8 回 P1。debounce の中だと、遷移 1 回につき 1 回の前面化が捨てられ、再描画では取り戻せない)。新しい保留・タイマーは作らない。**ROOT へ Focus を送らない** (main focus guard が全画面を閉じ得る、[app.rs:70204](../src/app.rs)。閉じると確認の先の移動が終わる)。ROOT 用の helper を無条件に当てない。
  - `archive_convert_dialog_viewport()` が `None` のとき (native の動画の全画面が有効、[update_phases.rs:2208](../src/app/update_phases.rs)): `None` は閉じる処理を始めた証拠ではない (独立レビュー第 8 回 P3)。RAR の前面化は、同じ frame の `service_archive_convert` → `prepare_archive_convert_dialog_presentation` ([update_phases.rs:2165](../src/app/update_phases.rs)) の**後**に行う。prepare が content だけの終了 (`close_native_presentation_for_archive_dialog`、[app.rs:89796](../src/app.rs) 付近) を通した後なので、そこで描画先を求め直し、ROOT ならメインを前に出す。遷移を見つけた service から、prepare の後の前面化へは、戻り値 (「確認の待ちへ移った」) で渡し、App に保留を置かない。EPUB・PDF も、同じ問い合わせで描画先を求めた後に前に出す。
  - 既存の全画面の前面化の経路で届かない形が見つかったら、実装担当は止めて設計担当へ返す (前面化の新しい経路を足して埋めない)。
  - **今の挙動の変更**: 今は、確認の前に利用者が mIV を最小化・トレイへ隠すと、確認は隠れたメインに出て、利用者が戻すまで見えない。これが、確認の時点でメインが前に出るように変わる。**利用者に決めてもらう点** (§14 Q8)。
- 入口は、毎フレーム呼ばれる描画 (`show_*_dialog`) ではなく、**状態の遷移**にする (独立レビュー第 2 回 P1-3)。
  入口の表 (独立レビュー第 6 回 P1-1・P2 で、所有 context と「実際に応答を待つ状態」を明記した):

  | 確認 | 入口 (遷移) | 所有 context | 応答を待つ状態か |
  |---|---|---|---|
  | RAR の変換の確認 | scan の結果から `Confirm` へ移るところ ([archive_convert.rs:1752](../src/ui_dialogs/archive_convert.rs) 付近) | いつもメイン (App 共通の状態、ROOT の service、[archive_convert.rs:1010](../src/ui_dialogs/archive_convert.rs))。変換後の表示先が独立窓でも対象 | `suppress_confirm` (確認なしで自動で変換) のときは `Confirm` を一時的に通るだけで待たない ([archive_convert.rs:1752](../src/ui_dialogs/archive_convert.rs) の `start_convert_after_poll`)。**このときは前に出さない** |
  | RAR のパスワード | scan の `PasswordRequired` ([archive_convert.rs:1760](../src/ui_dialogs/archive_convert.rs) 付近)、変換・兄弟の変換の後の `PasswordRequired` ([archive_convert.rs:1835](../src/ui_dialogs/archive_convert.rs))、誤ったパスワードの再入力 | いつもメイン | いつも待つ。**自動で変換する設定でも前に出す** |
  | EPUB の変換の確認 | 検査の結果から `Confirm` へ移るところ ([epub_convert.rs:785](../src/ui_dialogs/epub_convert.rs) 付近) | 要求を持つ context。メインのときだけ対象 | 確認を出す設定のときだけ待つ。確認なしで変換する設定では前に出さない |
  | PDF のパスワード (直接の open) | `pdf_password_request` を格納するところ ([app.rs:47388](../src/app.rs))。戻すための採用は `PdfPasswordRequestOwner::Direct` の restore | 要求を格納した context。メインのときだけ対象 | 待つ |
  | PDF のパスワード (段階の物理の経路) | [app.rs:41408](../src/app.rs)。今の要求 ID と段階を照合する | 同上 | 待つ |
  | PDF のパスワード (コレクションの移動) | `AwaitingPdfPassword` へ移るところ ([collection_navigation.rs:4389](../src/app/collection_navigation.rs))、検証後の再入力 ([collection_navigation.rs:3306](../src/app/collection_navigation.rs))、コレクションの open ([app.rs:41090](../src/app.rs)) | 同上 | 待つ |
  | PDF のパスワード (Smart Folder) | child preflight が `PdfPassword` の phase へ移るところ ([smart_folder.rs:5275](../src/app/smart_folder.rs))。`pdf_password_request` を作らず、専用の phase を共通のダイアログが表示する ([smart_folder.rs:2006](../src/app/smart_folder.rs)・[update_phases.rs:2253](../src/app/update_phases.rs)) ので、`pdf_password_request` の代入だけでは届かない | メイン (Smart Folder の遷移は App が持つ) | 待つ |

  - **判定は、要求・phase を格納・処理している context がメインかどうか**。独立した物理 context で EPUB の確認・PDF のパスワードが出るときは、メインを前に出さない (その窓に出るため)。描画の `ctx` が ROOT か、要求が外部のものか、では代用しない (独立レビュー第 6 回 P2)。
  - どれも、要求の種類ではなく、遷移の時点のメインの状態 (トレイに隠れている・最小化) で前に出すかを決める。遷移 1 回につき 1 回だけ。描画の繰り返しでは前に出さない。
  - 上の表にない、メインが持つ確認・パスワードの入口が見つかったら、実装担当は止めて設計担当へ返す。
- 確認なしで自動で変換する設定では、確認を出さないので前に出さない (トレイ・最小化のまま変換し、表示の窓で開く)。ただし、パスワードの要求はこの設定でも前に出す (上の表)。
- 確認の後に表示の窓を開いたときも、戻す先 (受付で決めた値) は変えない。閉じたら受付の前の状態へ戻す。確認のために前に出したメインも、トレイ・最小化だった場合は戻す。
- 確認を取り消したときは §5.4 (一覧で終わる)。メインはすでに前に出ているので、そこでの前面化は重ねて害が無い。

## 6. 閉じたとき

### 6.1 フォーカス

- 利用者が閉じたとき (Esc・×・閉じるキー・右クリックの「閉じる」など、`ViewerCloseCause::User`) は、メインへフォーカスを送らない (今の `DetachedCloseFocus::Skip`)。
- 次に前に出る窓は Windows が決める。mIV から元のアプリの窓を探して前に出す処理は作らない (呼び出し元の窓を特定する確かな手段が無く、Windows の前面化の制限にも当たる)。

**閉じる経路の表** (段 A の実装で、共通の入口 `handle_fullscreen_close_request(_immediate)` を通らない閉じ方が見つかったため加えた、2026-12-14):

| 経路 | 今の処理 | 扱い |
|---|---|---|
| Esc・閉じるキー・右クリックの「閉じる」・native の × / 閉じるイベント (安定した表示) | 共通の入口 ([app.rs:89524](../src/app.rs)) | `User`。閉じる値を外側へ返す (§5.3) |
| 動画の差し替えの待ち (source swap) の間の native の × / `CloseFullscreen` ([native_video.rs:3633](../src/app/native_video.rs) 付近) | 世代の検査の後、ParkedLive なら待ちを捨てて窓を閉じない。そうでなければ `close_fullscreen_to_page_list` ([startup_list_restore.rs:435](../src/app/startup_list_restore.rs)) | `User`。**世代の検査・ParkedLive の扱い・一覧への帰路は変えず**、ParkedLive でない終了だけ、終了の前に共通の入口と同じ閉じる値 (`projected_detached_close_owner(ViewerCloseCause::User)`) を取り、drain の結果として外側へ返す |
| egui の動画の面 (音声モード・音楽の表示など) の `VideoCloseFullscreen` ([native_video.rs:12962](../src/app/native_video.rs) 付近の `EguiVideo`) | `close_fullscreen_to_page_list` | `User`。上と同じく、終了の前に閉じる値を取り外側へ返す |
| 一覧へ戻る (BS の `close_to_page_list` [ui_fullscreen.rs:49444](../src/ui_fullscreen.rs)、`FsBackToList` [native_video.rs:13501](../src/app/native_video.rs)) | `close_fullscreen_to_page_list` | **戻さない** (利用者は一覧を求めている)。閉じる値を外側へ返さない。受けたときにメインの表示は戻っている (§1.2 の `restore_for_browser_overlay`) ので、一覧は見える。前面化も足さない (今のブラウザ連携と同じ) |
| 準備の失敗・decoder の待ちのタイムアウト・presenter が閉じた ([native_video.rs:2671](../src/app/native_video.rs)・2759・4083・4146) | 知らせを出して `close_fullscreen` (ParkedLive は後で閉じる) | `User` でない。戻さない (まれな失敗の割り切り。知らせは今のまま) |

| ゲームパッドのリングの「閉じる」(`RingActionId::CloseFullscreen`、[gamepad_input.rs:9791](../src/app/gamepad_input.rs) 付近) | `close_fullscreen_to_page_list` | `User`。一覧への帰路を保ち、閉じる値を外側へ返す |
| 閲覧を閉じて別の場所へ移る操作 (ゲームパッドのお気に入りの picker・slot・保存したグループ、[gamepad_input.rs:6219](../src/app/gamepad_input.rs)・8692・9078 付近。キーボード・メニューからの同じ種類の移動も含む) | 閲覧を閉じて移動先を開く | **戻さない** (一覧へ戻ると同じ。移動先を隠さない)。閉じる値を外側へ返さない |

**分類の規則** (表の各行はこの規則の当てはめ。表にない経路もこの規則で分ける):
- **閲覧を閉じるだけの操作** (どの入力からでも: キー・マウス・× ・右クリック・ゲームパッド・native の窓のイベント) は `User` で、閉じる値を外側へ返し、§6.3 で戻す。
- **閲覧を閉じて一覧や別の場所 (フォルダ・お気に入り・グループ・本の一覧など) を見せる操作**は、戻さない。閉じる値を外側へ返さない。
- **失敗・タイムアウト・置き換え・設定の変更・Remote・終了**による終わり方は `User` でなく、戻さない。
- この 3 つのどれにも当たらない経路が見つかったときだけ、実装担当は止めて設計担当へ返す (印を足して埋めない)。

### 6.2 保証する範囲

| 受けたときのメイン | 閉じた後に前に出る見込み (未確認) |
|---|---|
| トレイ・最小化・未起動 | メインを §6.3 で戻すので、メインは z-order に残らない。元のアプリが前に出る見込み |
| 表示中 (常に最前面でない) | メインはそのまま。開いたときにメインは前面化していないので、元のアプリが前に出る見込み |
| 表示中 (常に最前面) | メインは元のアプリより前に残る (topmost は非アクティブでも通常の窓より上、[lib.rs:2016](../src/lib.rs))。保証しない。マニュアルに書く |
| 確認 (§5.5) でメインを操作した後、表示中だった | メインが元のアプリより前に来ることがある。保証しない |

サブ PC の確認で、この表の各行の前面の窓を見る (§12.3)。

**今のブラウザ連携での観測** (v6.1 系、観測はサブ PC 担当 DESKTOP-4060TI、2026-12-14。写真と前面の窓の記録が一致。メインはエクスプローラーの窓に完全に隠れる位置で、A〜C の「後ろ」は記録 (visible / minimized) から読んだもの。トレイのアイコンの写真は無い): Esc で閉じた後に前面に出たのは、表示中・最小化・トレイでエクスプローラー、未起動で mIV のメイン。最小化・トレイから開いたメインは、閉じた後も表示されたまま残った (これを Q6 で直す)。トレイでは開いている間メインがエクスプローラーより前にあったが、閉じた後の前面はエクスプローラーだった。前面は重なり順でなく、それまでの前面の履歴で決まっている見込み。未起動でメインが前面に残ったのは、起動時にメインが前面を持っていたためと見ており、閉じるときにメインを隠す・アクティブにしない最小化にすれば (§6.3 の 5・6) 前面の候補から外れる見込み (未確認)。

### 6.3 メインを戻す先

`MainReturn` は、受付 (§4.1 の 3、未起動は §4.2) で次の表から決める。

| 受けたときのメイン | `MainReturn` | 閉じたとき |
|---|---|---|
| トレイ (隠れている) | `Tray` | トレイへ戻す (既存の `hide_to_tray`)。条件は下 |
| 最小化 | `Minimize` | アクティブにしない最小化 |
| 表示中 | `Keep` | そのまま |
| 未起動 (この要求で起動した) | `NotRunning` | 推奨: トレイ常駐が ON なら `Tray` と同じ、OFF なら `Minimize` と同じ。**利用者に決めてもらう点** (§14 Q2) |

**値の決め方と運び方 (所有の契約)**

1. **戻す責任は、最後に採用した要求とその窓の 1 つだけが持つ** (第 5 版、独立レビュー第 4 回 P1-1・P1-2 から)。採用の確定点 (§4.1 の 3) を、どの要求 (外部・通常の 2 重起動・関連付け・しおり・Agent など、確定点を通るすべての明示の open) でも次のように扱う。
   - 外部の要求なら: 責任を持つ外部の窓 (値が `Keep` でない窓) が開いていれば、その値を新しい要求へ移す。無ければメインの今の状態から決める。
   - **しおりは、最初の open を受理した入口で責任を外す** (独立レビュー第 5 回 P1-1)。しおりのクリックは既存の要求を退役させて ([app.rs:59232](../src/app.rs))、分類・本の資格の確認 (`Qualifying`、[app.rs:59374](../src/app.rs)・[app.rs:59838](../src/app.rs)) を非同期に待ってから共通の resolver へ進む。確定点で外すのでは、待ちの間に外部の窓を閉じられる。後から共通の resolver に入るのはその要求の続きで、そこではもう一度は外さない (外しても値は `Keep` のままで害は無いが、入口を 1 つにする)。
   - Agent の `Open` は共通の入口 ([startup_ops.rs:386](../src/app/startup_ops.rs)) を通るので、確定点で外れる。Remote は取得のときに既存の窓を `RemoteAcquire` で閉じる ([ui.rs:1214](../src/remote_ipc/ui.rs)) ので、別の入口は要らない。お気に入り・タグ・検索・履歴など、一覧の操作は 7 の制限で扱い、その先で出る確認は §5.5 で前に出す。
   - どちらの要求でも: それまで責任を持っていた窓の値を `Keep` に下げる (責任を外す)。窓の用途 (外部から開いた窓であること・F12 の拒否・フォーカスを送らない) は変えない。
   - これで、責任を持つ窓を閉じるとき、それより新しい採用済みの要求は無い (あれば責任はそちらへ移っている)。読み込み・確認・sidecar の待ちの途中の要求が後からメインを必要とする組み合わせは起きない。持ち主の列挙も要らない。
   - 窓を作る前の要求から次の要求への引き継ぎは、要求の値を読み直さない。窓を作る前の外部の要求 B を外部の要求 C で置き換えたときは、C はメインの今の状態から決める。B がまだメインを戻していなければ (トレイ・最小化のまま) C も同じ値になる。B が確認のためにメインを前に出した後なら、C は `Keep` になり、閉じた後もメインは表示されたまま残る。制限としてマニュアルに書く。
2. 値は要求の意図に入り、要求と一緒に採用 (`ViewerOpenAdoption`、`after_main_preparation()` を含む) → 窓の seed (`DetachedWindowSeed`) → 窓の持ち物 (`DetachedWindowRuntime`) と運ぶ。窓の持ち物の値を変えるのは、作るとき (seed から) と、採用の確定点で `Keep` に下げるとき (1) の 2 か所だけ。隠し拡張子の画像のように旧窓を閉じてから新しい窓を作る経路 ([startup_ops.rs:2747](../src/app/startup_ops.rs)・[app.rs:49303](../src/app.rs)) でも、値は要求の側にあるので途切れない。
3. 閉じるときは、窓の持ち物が消える前に、既存の `DetachedCloseOwner` (用途と閉じ方を運ぶ値) へ `main_return` も写す。finalizer で窓の持ち物を探し直さない。
4. **判定は閉じる処理の外側で 1 回だけ**。1 回の閉じる操作で閉じた窓 (一括の終了なら全部) が退役した後、detached の context の投影 (`with_active_viewer_context`) を抜けてから、次の条件で 1 回だけメインを操作する。active・passive の終了の結果は値として外側へ返し、App に新しい pending を置かない。
   - 閉じ方が `User` (置き換え・設定の変更・Remote の取得・アプリの終了では戻さない)。
   - 閉じた窓の中に責任を持つ窓 (値が `Keep` でない) がある。通常の窓が混ざる一括の終了でも、責任を持つ窓が閉じたなら戻す (残る窓があれば 5 で最小化になる)。一括の終了では、閉じる値を集約してから、戻す操作と、通常の窓の既存のメインへの Focus ([ui_fullscreen.rs:26277](../src/ui_fullscreen.rs)・[app.rs:73332](../src/app.rs)) のどちらか一方だけを行う。**戻す batch では通常の Focus を出さない** (独立レビュー第 5 回 P2-3)。
   - **メインに、利用者の応答を待つモーダルが出ていない**。判定は、投影を抜けたメインの**既存の共通のモーダル判定**を、メニューと sidecar の復元を除いて使う: `modal_dialog_block_reason_filtered(false, false)` ([app.rs:25572](../src/app.rs)) に、表の外にある省略の一覧のダイアログ (`omitted_entries_dialog_visible`、[app.rs:81741](../src/app.rs)) を合わせたもの。`common_modal_dialog_open` ([app.rs:25430](../src/app.rs)) は同じ表をメニュー・sidecar の復元込みで引く。sidecar の復元 (`sidecar_restore_active`) は一覧の読み込みの続きで、利用者の応答を待たないので除く (含めると、読み込みの間は戻さなくなる)。同じ組み合わせを引く既存の helper `main_chrome_pointer_blocked_except_sidecar_restore` ([app.rs:25559](../src/app.rs)) は、ポインタを止める問いのためのものなので流用せず、「メインが利用者の応答を待っているか」を問う helper を 1 つ置く。中身は上の 2 つを引くだけで、確認の列挙を書き写さない。この表は RAR の変換 (`archive_convert_dialog_visible`)・EPUB の変換・PDF のパスワード・サブ展開と Smart Folder の 10 万件以上の「続行／中止」の確認 ([subfolder_expansion.rs:2238](../src/app/subfolder_expansion.rs)・[smart_folder.rs:10509](../src/app/smart_folder.rs)) を既に含む ([app.rs:25707](../src/app.rs) 付近)。第 6 版まで使っていた `document_open_modal_admission_blocked` ([app.rs:47535](../src/app.rs)) は、RAR と大量の結果の確認を含まないのでやめる (独立レビュー第 6 回 P1-2)。新しい状態や確認の列挙は足さない。表がほかのモーダル (書き出し・削除の確認など) の間も真になるが、その間も戻さないのは安全側なのでそのまま使う。外部の要求か通常の要求かを問わない (独立レビュー第 3 回 P1-1。外部の窓 A を開いている間に、通常のパス指定で B の確認が出ているときに A を閉じても、確認中のメインを隠さない)。待ち・戻す予約は作らず、そのときは戻さない。
   - 値は責任を持つ窓のもの (1 により 1 つだけ)。
5. **トレイへ戻す条件** (独立レビュー第 2 回で、窓の ID の境目を持つ案から改めた): `hide_to_tray` はメインだけでなく、保持中の窓 (active・passive・ParkedLive) と、ID を持たないメインのメディアの面 (メイン・全画面の native presenter、[native_window.rs:1172](../src/video/native_window.rs)・[app.rs:72547](../src/app.rs)) も隠す ([tray_integration.rs:311](../src/tray_integration.rs))。外部から開いている間に開いた通常の窓まで隠さないための区別 (採番の境目・採番されない面の区別) は持たず、次の単純な条件にする。
   - **閉じた後に、mIV の表示の窓 (detached の runtime を持つ窓すべて、ParkedLive を含む) も、メインのメディアの再生 (音声モードを含む。今のトレイ退避が保持するメディアの session) も残っていないときだけ、トレイへ戻す**。残っているときは、トレイへ戻さず最小化にする。残っている窓は表示されたまま。
   - 条件は既存の状態から求める。一致する単独の既存の述語は無い (独立レビュー第 3 回のコード読み)。runtime の一覧に、トレイ退避が使う `fs_cache_has_video` と各 native の pending の判定 ([tray_integration.rs:457](../src/tray_integration.rs) 付近) を合わせた共通の問い合わせへ抜き出し、トレイ退避とこの判定の両方から使う (状態は足さない)。`should_close_fullscreen_for_tray` の否定は使わない (何も開いていないときにも false を返すため)。
   - 費用: トレイで音楽の窓などを保持したまま外部から開いたときは、閉じるとメインは最小化になり、受ける前に隠れていた音楽の窓も表示されたまま残る (§6.4・Q6)。
   - トレイ常駐の設定が受けた後に OFF になっていたら (トレイのアイコンが無い)、最小化にする。
6. **最小化の操作と順序**: egui の `ViewportCommand::Minimized` は winit で `SW_MINIMIZE` になり、次の窓をアクティブにする (独立レビュー第 1 回 P2-4)。メインの HWND へ `SW_SHOWMINNOACTIVE` を使う既存の native の呼び口 (`window_activation.rs` / `tray.rs` の helper に寄せる) で最小化する。**メインの操作 (最小化・トレイへの退避) は、同じ閉じる処理の中で、投影を抜けた後、表示の窓の egui の top-level の host (OS の窓) が消える前に行う**。同じ別窓の中の動画は子の窓 ([app.rs:76941](../src/app.rs)) で、その子の窓の破棄とは区別する。独立レビュー第 2 回のコード読み: `approve_viewport_retirement` はその場で窓を消さず、通常の UI の経路では外側の run が終わるまで承認を保つ ([context.rs:3673](../vendor/egui/src/context.rs)・[context.rs:1275](../vendor/egui/src/context.rs))。OS の × の経路では、App の close hook が返った直後に backend が承認を消費する ([viewport_lifecycle.rs:126](../vendor/eframe/src/native/viewport_lifecycle.rs)・同 140)。そのため × では「同じ close dispatch の中で、投影を抜け、hook を返す前」にメインを操作する。Esc などの UI の経路では、同じ run の中で投影を抜けた後に操作する。消えた後だと、Windows が先にメインをアクティブにする余地がある。順序はテストで固定する。
7. 開いている間に利用者がメインの一覧で操作しても (一覧から開く・フォルダを移る・読み込みを始めるなど、採用の確定点を通らない操作)、閉じたら決めた状態へ戻す。その操作の結果 (読み込みの途中の一覧を含む) も、トレイ・最小化に一緒に戻る。「その間に触ったか」を追う状態は作らない (§10)。マニュアルに「外部から開いた窓を閉じると、mIV は開く前の状態 (トレイ・最小化) へ戻ります。開いている間に mIV の一覧で操作していても戻ります」と書く。メインで確認・パスワードを待っている間は 4 の条件で戻さない。2 重起動・しおりなどの明示の open は 1 で責任を外すので、その結果は隠れない。
8. まれな失敗 (最小化・トレイへの退避の Win32 の失敗) は割り切り (ログ、メインはそのまま)。

### 6.4 ブラウザ連携への影響

ブラウザの要求も同じ規則にする (`main_return` を持つ)。今のブラウザの窓では、トレイ・最小化から開いた後、閉じてもメインが表示されたまま残る。これが「元の状態へ戻る」に変わる。トレイで音楽の窓などを保持していたときは、トレイへは戻さず最小化になる (§6.3 の 5)。リリース済みの挙動の変更なので、**利用者に決めてもらう点** (§14 Q6)。推奨は「ブラウザも同じにする」(用途ごとに分けると状態が増え、ブラウザの利用者にも同じ不便がある)。

## 7. 開いている間の追加の要求・複数窓

- 開いている間に次の `--view` (またはブラウザの要求) が届いたら、ブラウザの要求の置き換えの規則と同じにする。フル機能では前の連動窓を閉じて新しい窓を作る。複数ウィンドウでは新しい窓を足す (動画・音声を開くときは、保持中のメディアの窓を今の規則どおり `Replaced` で閉じる、§5.1)。戻す先は §6.3 の 1 で引き継ぐ。
- 置き換えで閉じた旧窓は、閉じ方が置き換え (`BrowserReplacement`) なので戻さない。新しい窓が値を持つ。
- `--view` なしのパスの 2 重起動が届いたら、今と同じくメインを前に出す。採用の確定点で、外部から開いた窓の戻す責任を外す (§6.3 の 1)。その後その窓を閉じてもメインは戻らない。**引数なしの 2 重起動**は採用の確定点を通らず、メインを前に出すだけ ([single_instance.rs:788](../src/single_instance.rs)) なので、§6.3 の 7 の「一覧での操作」と同じ扱い (責任は外れず、外部の窓を閉じるとメインは戻る)。
- 外部から開いた窓で、別の本・フォルダへ移動したとき (Ctrl+↑↓ など) は、窓の用途と戻す先はそのまま。

## 8. 既定の挙動を変えないこと

- `--view` を付けない起動・2 重起動・関連付け・D&D・しおり・Remote の開く要求は、今のまま。**外部から開いた窓が開いている間に**これらが届いた場合も、今の動き (メインを前に出す等) から変えない。採用の確定点を通るものは、外部から開いた窓の戻す責任を外す (§6.3 の 1)。結果がトレイ・最小化に隠れることは無い。
- **例外 (今の挙動の変更)**: メインがトレイ・最小化のときに、メインが持つ確認・パスワードの入力 (§5.5 の表) が出ると、要求の種類を問わずメインを前に出す。利用者の決定による (§14 Q8、独立レビュー第 6 回 P3)。
- 変わるもの (ブラウザ連携):
  - F12 の拒否の文言 (「ブラウザから開いた窓では」→「外部から開いた窓では」)。
  - §6.4 (戻す先)。利用者の決定による。
- 変わらないもの (ブラウザ連携): 位置・枠・置き換え・単ページの決まり・受付。
- 永続データは変えない (新しい設定は、§14 Q7 で利用者が設定を足すと決めた場合だけ。その場合も既定は OFF で、既存の設定ファイルの移行は不要)。

## 9. ショートカットと関連付けからの使い方

- **ファイラーなどの「外部アプリで開く」設定**: 実行ファイルに mIV (`mimageviewer.exe`)、引数に `--view "%1"` のような形を書く (書き方はアプリごとに違う)。マニュアルに一般的な例を書き、特定のファイラーの名前は書かない。
- **ショートカット**: リンク先を `"...\mimageviewer.exe" --view` にしたショートカットへ、ファイルを 1 つドロップすると開く (Windows はドロップしたパスを引数の最後に足す)。2 つ以上ドロップすると引数の誤り。
- **関連付け**: mIV のインストーラは関連付けを登録しない。Windows の「既定のアプリ」で選んだ関連付けは `"%1"` だけで起動し、利用者が引数を足せない。関連付けから開いたときも同じ動きにしたい場合は、設定を足すしかない (「パスを指定して開いたとき、閉じたら元のアプリへ戻る」、既定 OFF)。設定は通常の起動の意味を変えるので、今回は入れない案を推奨する。**利用者に決めてもらう点** (§14 Q7)。
- 新しいキー操作は無い (`KeyAction` の追加は無し)。F12 の拒否は既存の `ToggleDetachedViewerMode` の共通入口の判定を使う。

## 10. 状態の組み合わせを減らす検討 (CLAUDE.md)

- **新しい窓の種類を作らない**: ブラウザの窓の用途 1 つに寄せ、違いは要求の位置の有無だけ。分けると終了方針の表と F12 の拒否・置き換えの規則が倍になる。採用。
- **戻す先は受付の 1 か所で決める値**: 閉じたときにメインの状態を問い合わせ直す形や、「開いている間にメインを触ったか」を追う形は採らない。触ったかの追跡は、フォーカスの出入り・Remote・トレイの操作と組み合わさり、取りこぼしの余地が大きい。決まった値に戻すほうが説明もしやすい。採用。
- **値は要求の側に置く**: 窓の持ち物だけに置くと、旧窓を閉じてから新しい窓を作る経路で値の持ち主が途切れる (独立レビュー第 1 回 P1-2)。要求の意図に入れて、既存の運び方に乗せる。採用。
- **トレイへ戻すのは、ほかに何も残らないときだけ**: 受けた後に開いた窓だけを区別する採番の境目 (第 2 版の案) は、採番を通らないメディアの面・準備中のメディアの持ち主の区別が要る (独立レビュー第 2 回 P2-5)。残っていれば最小化にする単純な条件にした。費用は、トレイで音楽の窓を保持していた場合に、その窓が表示されたまま残ること。採用。
- **「進行中の要求」の述語を持たない**: 第 3 版では窓を作る前の外部の要求を既存の持ち主から求める述語を置いたが、持ち主が広く、有効な持ち主だけを数える契約も要った (独立レビュー第 3 回 P2-3)。第 4 版は述語をやめて既存の準備の復帰に任せたが、`MainPrepared` の経路と通常の要求の読み込みで成り立たなかった (第 4 回 P1-1・P1-2)。第 5 版は**責任を最後に採用した要求 1 つに置き、採用のたびに前の窓の責任を外す**形にした。責任を持つ窓を閉じるとき、それより新しい要求は無いので、途中の要求との組み合わせそのものが無くなる。費用は §6.3 の 1 の制限 (確認の後に別の外部の要求で置き換えると、閉じた後もメインが残る) と、§6.3 の 7 (一覧での操作の結果も戻る)。採用。
- **用途は窓が続く限り変えない**: 中身が動画になっても用途を移す仕組みは作らない。独立のメディアの窓の入れ替えは新しい窓の作成なので、作成の seed として運ぶ (§5.3)。窓そのものが終わったら外部の扱いも終える。採用。
- **確認はメインを前に出すだけ**: 確認の間もトレイ・最小化を保つ仕組み (確認を別の窓に出すなど) は作らない。確認は利用者の操作が要るモーダルなので、前に出すのが自然。採用。
- **F11 を引き継がない**: 引き継ぐには旧窓の終了前の捕捉と、閉じた後も残す保存先が要る。採用 (Q3 で利用者が求めれば後の項目)。
- **未起動のときにメインを出さずに起動する形は採らない**: 起動時の表示の経路に新しい分岐が要る。閉じたときに戻す形で、閉じた後の見た目は同じになる。起動の直後にメインが一瞬見えるのは残る (ブラウザ連携の Q16 と同じ)。
- **動画・音声を外す**: 第 7 版までは外していたが、利用者の判断 (Q5) で入れた。閉じ方の経路 (native の動画の閉じる値) は外部の窓の中で動画へ移る場合のために元から要り、増えるのは振り分けと入れ替えでの引き継ぎだけ (§5.3)。
- **関連付けの設定を足さない (推奨)**: 設定を足すと、通常の起動の受け渡しにも用途の分岐が入る (§9)。
- まれな失敗は割り切り (ログ + 通知)。

## 11. detached 憲法 §2 との照合

この項目は、別窓の用途・終了方針・前面化に触れる。症状パッチではなく、既存の所有の境界への構造的な接続であることを、設計担当と独立レビュー (Codex) の双方で合意し、[detached-rework-plan.md](detached-rework-plan.md) §11 に記録する (実装レビューで合意を取る)。

- §2-3 (App に detached の bool / Option を足さない): 戻す先は要求の意図 → 採用 → seed → `DetachedWindowRuntime` → `DetachedCloseOwner` と値で運ぶ。強制の表示も要求の意図から求める。App の field は足さない。
- §2-4 (placement の新しい保存先を作らない): 位置は既存の seed と保存位置だけ。保存の方針も既存の表。
- §2-5 (時間窓を使わない): 戻す操作は閉じる処理の値と順序で決め、待ち時間・猶予を使わない。
- §2-1・§2-2: rect 一致の捕捉・host_lost には触れない。
- §2-7: 範囲は §13 のファイル。ほかの不具合は報告だけにする。
- §2-8: 既存の detached のテスト・`browser818_*` のテストを削除・弱化しない。期待を改めるのは §12.2 に列挙したものだけ。
- **独立のメディアの窓の入れ替えでの引き継ぎ** (§5.3): 凍結中の入れ替えの経路 (`exchange_independent_media_window_for_still`) に触れる。構造的な修正である主張と §2 の各項との照合は §5.3 に書いた。設計担当・独立レビュー・統括の合意を取り、合意の後、**実装の前に** detached-rework-plan §11 へ記録する。

## 12. テスト

### 12.1 足すテスト (filter `section1463_`)

- CLI: `--view <パス>`・`--view -- <パス>`・相対パス・Unicode・パス無し・余分な引数・`--browser-view` との同時指定・`--data-dir` との並び・既存の引数の値としての `--view`・`--` の後のフラグに見えるファイル名。launcher・core・共有 crate の 3 か所で同じ結果。
- wire: `placement: None` の往復。版 1 の要求を拒否する (版の照合)。
- 起動済み・未起動・core の競合で、それぞれ `ExternalView { placement: None }` が 1 回だけ届き、activation event を立てない。
- 受付: `main_return` が採用の時点で 1 回だけ決まる (保留の間は決まらない)。既存の外部の窓があれば値を引き継ぐ。
- 表示先: フル機能 (F12 ON・OFF)・複数ウィンドウで、画像・書庫・PDF・画像本のフォルダが表示の窓で開く。本の表示モードの両方の設定で同じ。用途、位置が保存位置になること、枠付きで作ること。
- 本: 続きからの位置で開く。実際の RAR の段階の経路・PDF・EPUB の変換の後まで、要求 ID が最初のページの表示まで一致する。
- 確認: トレイ・最小化から、未変換の RAR・EPUB・パスワード付きの PDF を渡すと、確認を出す時点でメインを前に出す。確認の後に開いた窓を閉じると、受付の前の状態へ戻す。確認を取り消すとメインは前に出たまま。
- 一覧で終わる: 画像本でないフォルダ・空の本でメインを前に出す (1 回だけ)。
- 閉じたとき: §6.3 の表の全行 (トレイ・最小化・表示中・未起動 × トレイ常駐 ON・OFF)。差し替えた Win32 の操作で、どの操作を何回、どの順 (表示の窓の native の窓が消える前) で呼んだかを数える (テストから desktop を操作しない)。
- 責任の移り方: 2 回目の外部の要求・フル機能の置き換え・隠し拡張子の画像の置き換え (`MainPrepared`)・複数ウィンドウの 2 つ目で、値が新しい要求へ移り、前の窓は `Keep` になる。前の窓を閉じても戻さない。新しい窓を閉じると戻す (前の窓が残れば最小化)。通常の 2 重起動・しおり・関連付けの採用で、外部の窓の責任が外れる。
- 閉じ方: `User` 以外 (置き換え・設定の変更・Remote・終了) では戻さない。通常の窓が混ざる一括の終了で責任を持つ窓が閉じたら戻し、そのとき通常の窓のメインへの Focus は出さない。責任を持つ窓が含まれない一括の終了では、今の Focus のまま。
- トレイへ戻す条件: ほかの表示の窓 (受付の後に開いた通常の窓・受けたときからの ParkedLive) やメインのメディアの再生が残ると、トレイへ戻さず最小化し、残った窓はそのまま (メディアの保持・sibling の資源・要求の世代が変わらない)。何も残らないときはトレイへ戻し、既存の退避と同じ保存が走る。
- 確認中のモーダル: 外部の窓 A を開いている間に、通常のパス指定 (B) と外部の要求 (B') のそれぞれで RAR / EPUB の確認・PDF のパスワードを出し、A を × で閉じると戻さない。B' の窓を開いて閉じると A の値へ戻す。B' を取り消すとメインは前に出たまま。
- 確認の入口 (§5.5 の表): 各行で、メインがトレイ・最小化のときに前面化が 1 回、表示中なら 0 回。独立した物理 context で EPUB の確認・PDF のパスワードを出すと 0 回。RAR を確認なしで自動で変換する設定で `Confirm` を一時的に通っても 0 回、その変換の後の `PasswordRequired` では 1 回。Smart Folder の child preflight のパスワード、コレクションの移動のパスワードと検証後の再入力で 1 回。
- 確認中の × (独立レビュー第 6 回 P1-2): サブ展開・Smart Folder の 10 万件以上の「続行／中止」の確認を出した後に責任を持つ窓 A を × で閉じると、メインを戻さない。
- 後から出る確認: 外部の窓 A を閉じてトレイ・最小化へ戻した後、お気に入り・履歴からの移動の preflight / RAR の scan の先で確認が出ると、メインを前に出す (A を閉じる前に一覧の操作を始め、その途中で A を閉じる順序を含む)。メインが表示中なら今と同じ (前面化の操作をしない)。
- しおり: 複数ウィンドウで外部の窓 A を開いたまま、しおりから書庫・PDF を開き、分類の待ち・本の資格の確認の待ちのそれぞれで A を閉じても戻さない。
- 途中の要求 (独立レビュー第 4 回の順序): 複数ウィンドウで、トレイから外部の窓 A を開いたまま隠し拡張子の画像 B を開き、B が `RequiredFullscreen` の待ちの間に A を閉じても戻さない (B が責任を持つ)。その後 B の窓が見え、閉じるとトレイへ戻す (A が残れば最小化)。A を開いている間に `--view` なしの 2 重起動で画像本でないフォルダ B を渡し、読み込みの間に A を閉じても戻さず、B の一覧が見える。
- 確認の後の置き換え: 確認で前に出したメインのまま別の外部の要求で置き換えると、新しい要求の値は `Keep`。
- 採用の確定点: 文書モーダル・EPUB の削除中の再保留を通った要求は、`ExternalViewReceived` のまま戻り、次の採用で値が決まる (古いメインの状態が残らない)。最新 1 件で置き換えられた要求からは前に出さない。
- 一覧の終端: 要求が置き換えられた後の空の本・画像本でないフォルダでは、古い要求から前に出さない。採用した要求の一覧の終端 (§5.4 の表の各行) では 1 回だけ前に出す。
- 閉じる順序: × の close hook の中で、投影を抜けた後・hook を返す前にメインを操作する。Esc では同じ run の中で操作する。差し替えた Win32 の操作と viewport の退役の承認の順序を記録して検査する。
- 動画・音声 (§5.3): 直接・隠し拡張子の DirectMedia・本の続きからのページの動画・音声が、フル機能 (動画の窓の設定 ON・OFF、F12 ON・OFF)・複数ウィンドウで別窓に開き、用途と戻す先を持つ。`viewer_item_supports_session` に当たらない項目は通常の要求へ変換され、要求 ID・origin・選択の方針が保たれ、メインを 1 回だけ前に出す。
- 動画の窓の閉じ方: native の閉じるイベント・Esc・閉じるキー、F11 中、表示の遷移中 (`DeferredTerminalClose`) のそれぞれで閉じる値が外側へ届き、§6.3 の表どおり戻す (native の動画の終了を差し替えた host で通す)。音声ファイルの窓と、動画の音声モードの間の Esc・× でも戻す。
- 外部の連動の窓 (フル機能) の中で静止画から動画・音声へ移って閉じると戻す (同じ runtime)。独立した静止画の窓 (複数ウィンドウ) からの動画・音声への移動は、今と同じく拒否して知らせ、窓の用途・戻す先は変わらない。
- 窓の入れ替え (フル機能・動画の窓の設定が ON): 独立のメディアの窓で動画・音声から静止画へ移ると、新しい ID の窓が旧い窓の用途と戻す先の今の値を持ち、旧い窓の runtime は消える (責任を持つ窓は 1 つ。`Keep` に下がっていた値は `Keep` のまま)。入れ替えではメインを操作しない。新しい窓を閉じると戻す。**ブラウザの用途と `--view` の用途の両方**で確かめる (統括の条件)。用途付きの作成の入口に、同じ ID の runtime が別の用途・戻す先で先にあると、型の付いた失敗が返る。
- 入れ替えない場合 (複数ウィンドウ): 独立のメディアの窓で動画・音声から静止画へ移っても、同じ ID・runtime のまま用途と戻す先を保ち、閉じると戻す。別窓でない表示への移行で旧 session が終わると、戻さない。
- 複数ウィンドウのメディアの置き換え (独立レビュー第 8 回 P2-3): 外部の動画 A を開いたまま外部のメディア B を開くと、A は `Replaced` で閉じて戻さず、B だけが戻す責任を持つ。B を閉じると戻す。

- 確認の前面化と debounce (独立レビュー第 8 回 P1): 直近の全画面の復帰から 250ms 以内でも、確認の遷移で、確認を描く viewport に復帰の命令を 1 回出し、ROOT に Focus を出さない。native の動画の全画面から RAR の確認へ移るときは、content だけの終了の後に ROOT を前に出す (同じ frame の prepare の後)。
- 確認の描画先 (独立レビュー第 7 回 P1): 通常の全画面を保持した本の移動で、全画面の viewport も最小化されている状態 (とトレイ) から RAR の確認・EPUB の確認・PDF のパスワードへ移ると、全画面の viewport を前に出して最小化を解き、ROOT へ Focus を送らず、移動が main focus guard で終わらない。描画先が ROOT の場合はメインを前に出す。
- 既定の挙動: 引数なしの起動・2 重起動、**外部から開いた窓が開いている状態での**通常のパス指定・D&D・しおり・Remote で、今の前面化と開き方が変わらない。
- F12 の拒否の文言。

### 12.2 期待を改める既存のテスト

- F12 の拒否の文言を見ている `browser818_toggle` 系 (実装担当が名前を列挙する)。
- §14 Q6 (ブラウザも同じにする) により、`browser818_presentation` 系のうちトレイ・最小化から受けた後の閉じ方を見ているもの。
- §5.3 (Q5) により、外部の窓の中の動画・独立のメディアの窓の入れ替え (`detached_media_exchange_tests` など) のうち、入れ替えの後の用途を見ているもの (実装担当が名前を列挙する)。
- 列挙した以外のテストが赤くなったら、実装担当は止めて設計担当へ返す。

### 12.3 実機で確かめること (サブ PC、統括から依頼)

- §6.2 の表の各行 (トレイ・最小化・表示中・常に最前面・未起動・確認の後) で、エクスプローラーのショートカットとファイラーの「外部アプリ」から `--view` で画像・zip・未変換の RAR を開き、閉じた後に前に出る窓。
- 複数ウィンドウ・混在 DPI。
- 動画・音声: 直接渡したとき、音声モードの間、独立のメディアの窓で動画から静止画へ移った後に閉じたときの前面の窓。
- 未起動の行を重点に見る (今のブラウザ連携ではメインが前面に残った、§6.2)。

## 13. 実装の範囲 (見込み)

- `crates/browser-view-ipc/src/lib.rs`: `--view` の解析、`Placement` の Option 化、版 2。
- `crates/launcher/src/main.rs`・`crates/launcher/src/browser_view.rs`: `--view` も同じ分岐へ。option-value の表。
- `src/lib.rs`: core の解析と競合の分岐。option-value の表。
- `src/single_instance/browser_view.rs`: 要求の意図。
- `src/app/external_open.rs`: `ViewerOpenIntent` の一般化と `MainReturn`。
- `src/app/startup_ops.rs`: 受付で `main_return` を決める処理、強制の表示、確認の前のメインの前面化。
- `src/app.rs`: 下流のフォルダの判定 4 か所、表示先の決定 (§5.3 の境界)、一覧で終わる着地点 (§5.4)、閉じる処理の外側の判定 (§6.3 の 4)。
- `src/app/browser_presentation.rs`: seed。
- `src/app/detached_window_manager.rs`: 用途 (作るときだけ) と、戻す責任の値 (作るときに seed から、採用の確定点・しおりの受理で `Keep` に下げる意味付きの API)。
- `src/app/detached_close.rs`: 閉じる値への写しと、閉じた後の判定。
- `src/app/viewport_retirement.rs`・`src/ui_fullscreen.rs`: × の close hook と passive の一括の終了から、終了の結果を値として外側へ返す接続。
- `src/app/native_video.rs`・`src/app/close_return.rs`・`src/app.rs` の `handle_fullscreen_close_request_immediate` (89524 付近): native の動画の閉じるイベント・Esc から、閉じる値を返し、native のイベント処理と投影の外側まで運ぶ接続 (§5.3)。
- `src/ui_dialogs/archive_convert.rs`・`src/ui_dialogs/epub_convert.rs`・`src/app/smart_folder.rs`・`src/app/collection_navigation.rs` (と `src/app.rs` の PDF のパスワードの入口): 確認を出す時点の前面化 (§5.5 の表)。所有 context の判定は `src/app/viewer_context_registry.rs` の既存の owner を読む。
- `src/app/update_phases.rs`: メインの context の確認を描く viewport の問い合わせ (§5.5)。`src/app.rs` の表示先の判定 (76898 付近)・表示先の確定 (78115 付近)・独立のメディアの窓の入れ替え (78335 付近)、`src/app/startup_ops.rs` の DirectMedia (§5.3)。
- `src/tray_integration.rs`・`src/window_activation.rs`・`src/tray.rs`: 既存の退避と、アクティブにしない最小化の呼び口。
- 文書: マニュアル (`htdocs/mimageviewer/manual/browser-integration.html` の近く、または `external-tools.html` に「ほかのアプリから mIV で開く」の節。§13.1)、`docs/spec.md` の起動の節、`docs/keymap-spec.md` (F12 の拒否の文言)、`docs/browser-to-miv-plan.md` (一般化の注記)、`htdocs/mimageviewer/manual/browser-integration.html` (閉じたら元の状態へ戻るに改める。Q6)、(`CHANGELOG.md` はブランチで書かない。更新履歴は版ごとに利用者の承認を取って統括がまとめる。§1.463 の案は shared notes の `return-463-v6.3-changelog-draft.md` に置く。2026-12-14 統括)、この文書、`detached-rework-plan.md` §11、バックログ。

段階: CLI・wire・表示先・閉じ方 (A) と、本・フォルダ・確認 (B) に分ける。A で単体の画像が通り、B で本を足す。各段に独立レビュー。**A は内部の検証の区切りで、公開は A と B がそろってから** (独立レビュー第 3 回 P2-5。A だけでは、同じ `--view` が書庫などで部分的にしか効かない)。A と B の間に段階専用の製品の分岐は作らない。

### 13.1 マニュアルの書き方

- 見出し: 「ほかのアプリから開いて、閉じたら元のアプリへ戻る」。
- 書くこと: 引数の書き方 (`--view "%1"` の例、ショートカットへのドロップ)、開き方 (画像・書庫・PDF・画像のフォルダは、本の表示モードに関係なくページを開く)、閉じた後の動き (§6.3 の表を利用者の言葉で。トレイ・最小化だった mIV は元に戻る、表示中なら残る)、効かない場合 (常に最前面、確認を操作した後)、開いている間にメインを触っても閉じたら元の状態へ戻ること。
- 閉じ方による違い (2026-12-14 統括の指定): 「× や Esc で閉じたときは元のアプリへ戻る。『一覧へ戻る』を選んだときは mIV の一覧が出る」と書く (§6.1 の分類の規則の利用者向けの言い方)。動画・音声を対象外とする文言は書かない (Q5 で最初の版に入れた)。
- 書かないこと: 特定のファイラーの名前、実装の用語 (detached・purpose など)、版番号。

## 14. 利用者に決めてもらう点

2026-12-14 朝、案は今の案に決まった (§16)。答え (統括経由): **Q1〜Q4・Q6・Q7・Q8 は推奨どおり**。Q6 はリリース済みの挙動の変更なので、マニュアルと更新履歴に書く (§13)。**Q5 は見積もりを見て、動画・音声も最初の版に入れる**と決まった (利用者の言葉は「動作が揃ってないと不具合にしか見えない」。§5.3。§1.1093 は §1.463 に統合して取り下げ)。起動時にメインが 0.3 秒前面になる件 (§4.2) は今回は足さない。

| # | 点 | 推奨 |
|---|---|---|
| Q1 | 引数の名前 | `--view`。ほかの候補: `--viewer`、`--open-viewer` |
| Q2 | 未起動から開いて閉じたときのメイン | トレイ常駐が ON ならトレイ、OFF なら最小化。ほかの案: 表示したまま (ブラウザ連携の今と同じ) / mIV を終了する |
| Q3 | 窓の見た目 | 常に枠付き (ブラウザと同じ)。窓の中で F11 は使える。F12 の窓の F11 を引き継ぐ形は、保存先が要るので後の項目 |
| Q4 | 窓を動かしたときの位置の保存 | 12-14 は「保存しない」を採択。**2026-12-21 改訂 (§1.1168): `--view` は F12 の窓の保存位置として、大きさ・位置・最大化の状態を覚える**。指定のあるブラウザ連携の窓は従来どおり保存しない |
| Q5 | 動画・音声 | **決定: 最初の版に入れる**。動画・音声のファイルを直接渡したときも別窓で開き、閉じたら元のアプリへ戻る。外部の窓の中で動画・音声へ移ったとき、音声モード、独立のメディアの窓の入れ替えの後も同じ (§5.3) |
| Q6 | ブラウザ連携の窓も「閉じたら元の状態へ戻す」にするか | する (リリース済みの挙動の変更)。トレイで音楽の窓などを保持していた場合は、トレイへ戻さず最小化にし、音楽の窓は表示されたまま残る |
| Q7 | 関連付けから開いたときも同じにする設定 | 今回は足さない。必要なら後の項目 |
| Q8 | メインがトレイ・最小化のときに、RAR・EPUB の変換の確認や PDF のパスワードの入力が出たら、メインを前に出すか (外部から開いたときに限らない。今は隠れたメインに出て、戻すまで見えない) | 出す |

## 15. 独立レビューの記録

### 第 1 回 (2026-12-14、GPT-6.1 Sol / xhigh、read-only、対象 `58905939e`) — REVISE

会話 `01a27006-7315-7033-8eff-1a417f0d9f37`。

| # | 重さ | 指摘 | 対応 |
|---|---|---|---|
| 1 | P1 | 変換の確認・パスワードはメインの窓に出るので、トレイ・最小化のままでは進めない | §5.5: 確認を出す時点で外部の要求ならメインを前に出す。戻す先は受付の値のまま。取り消しは §5.4 |
| 2 | P1 | 戻す先を窓の持ち物だけに置くと、生成前・置き換え中・退役後をつなげない。一括の終了・投影の中でのメインの操作も未定 | §6.3: 受付で決めて要求の意図に入れ、採用 → seed → 窓 → 閉じる値と運ぶ。判定は退役の後、投影を抜けてから 1 回 |
| 3 | P1 | `auto_fullscreen = true` だけではフォルダは設定から外れない (下流 4 か所) | §5.2: 下流の 4 か所で要求の意図から設定の判定を飛ばす。画像本の判定は残す。当たらなければ §5.4 |
| 4 | P2 | フォーカスを送らないだけでは z-order を保証できない。常に最前面・`SW_MINIMIZE` | §6.2 に保証の範囲の表。§6.3 の 6 で `SW_SHOWMINNOACTIVE` と順序 |
| 5 | P2 | F11 は旧窓の終了と新しい窓の初期化で消えるので、引き継ぎは成立しない | §5.1・Q3: 常に枠付きにする |
| 6 | P2 | 動画・音声を外すには、準備と seed より前に意図を外す境界が要る | §5.3: 表示先の決定で、準備と seed の前に通常の要求へ置き換える |
| 7 | P2 | `hide_to_tray` は後から開いた通常の窓も隠す | §6.3 の 5: 受付の時点の次の窓の ID より前の窓だけが残るときにトレイへ戻す。ほかは最小化。§6.4・Q6 に影響を書いた |

コードと合わない記述の訂正: §5.2 の `viewer_item_supports_detached_still` の行番号 (定義 70367)、§4.1 の `try_existing` の場所、§5.1 の F11、§6.3 の最小化。

### 第 2 回 (2026-12-14、同じ会話を継続、対象 `043aa9cbd`) — REVISE

第 1 回の 7 件の判定 (レビュー担当): 5 (F11) は解消。3 (フォルダ)・4 (z-order・最小化) は方針として解消。1・2・7 は部分解消、6 は未解消。

| # | 重さ | 指摘 | 対応 (第 3 版) |
|---|---|---|---|
| 1 | P1 | 次の外部の要求が確認待ちの間に、最後の外部の窓を閉じるとメインを隠す | §6.3 の 0・4: 進行中の外部の要求を既存の持ち主から求め、あれば戻さない。値の引き継ぎにも進行中の要求を含めた (1) |
| 2 | P1 | 通常の要求へ置き換える位置が外部用の準備より後。DirectMedia はさらに早い。窓の中で動画へ移ったときの終端が未定 | §5.3: `open_fullscreen_with_metadata_boundary_inner` の先頭と `install_direct_media_reader_for_open` の準備の前の 2 か所。窓が終わる・交換されたら外部の扱いを終える |
| 3 | P1 | 一覧の終端に要求を受け取る入口が無い。確認の前面化を描画に置けない | §5.4 の表: 消費する境界から要求を伴う終端の結果を返す。§5.5: 状態の遷移を入口に、遷移 1 回につき 1 回 |
| 4 | P2 | `main_return` を poll で決めると、その後の再保留で古い値が残る | §4.1 の 3: lease の取得の後、退役の前で、受信の型から採用の型へ同じ ID のまま変換する |
| 5 | P2 | 窓の ID の境目は、採番を通らないメディアの面を扱えない | §6.3 の 5: レビュー担当が挙げた単純な案を採り、何も残らないときだけトレイへ戻し、ほかは最小化 |

順序の補足 (レビュー担当のコード読み): native の窓が消える前の操作は実現できる。× では close hook の中で操作する (§6.3 の 6)。
コードと合わない記述の訂正: `presentation_open` は関数名ではなかった (§5.3 で実際の関数に改めた)。§5.2 の 4 か所のうち navigation を持たない関数には明示の引数で渡す。

第 2 回の 1 の対応 (進行中の外部の要求の述語) は、第 4 版でやめた (第 3 回の表の 1・3)。

### 第 3 回 (2026-12-14、同じ会話を継続、対象 `90400b5f9`) — REVISE

第 2 回の 5 件の判定 (レビュー担当): 4 (確定点) は解消。5 (採番されない面) は方針として解消。1・2・3 は部分解消。

| # | 重さ | 指摘 | 対応 (第 4 版) |
|---|---|---|---|
| 1 | P1 | 通常の要求の確認がメインに出ている間に外部の窓を閉じると、確認中のメインを隠す | §6.3 の 4: 既存の文書モーダルの判定が真の間は戻さない (外部・通常を問わない) |
| 2 | P1 | 同じ runtime・同じ ID のまま動画へ移る経路が未定 | §5.3: 用途は窓が続く限り変えない。同じ窓のまま閉じたら戻す (native の動画の終了も同じ閉じる値)。窓が終わったら外部の扱いを終える |
| 3 | P2 | 進行中の要求の持ち主の列挙が足りない (sidecar の継続・本の権限・PDF のパスワード)、有効な持ち主だけを数える契約が要る | 述語をやめた (§10)。確認中は 1 の文書モーダルで、読み込みの途中は既存の外部用の準備で足りる。費用は §6.3 の 1 の制限 |
| 4 | P2 | §5.4 の表に `NoPlayableItem`・PDF のパスワードの取り消しが無い。`Refused` は完了側で前に出していない | §5.4 の表に 2 行足し、解決の完了の行を直した |
| 5 | P2 | A だけを出荷する契約が未定 | §13: A は内部の検証の区切り、公開は A と B がそろってから |

補足 (レビュー担当のコード読み): PDF のパスワードへの遷移の入口は 3 か所ある (§5.5 に書いた)。「何も残らない」に一致する単独の述語は無く、トレイ退避の判定から共通の問い合わせを抜き出せる (§6.3 の 5 に書いた)。

### 第 4 回 (2026-12-14、同じ会話を継続、対象 `4e395a678`) — REVISE

第 3 回の 5 件の判定 (レビュー担当): 1・4・5 は解消。2 は用途の方針は解消、終了の接続が残る。3 は述語をやめる簡素化は妥当、代わりの復帰の保証が未解消。

| # | 重さ | 指摘 | 対応 (第 5 版) |
|---|---|---|---|
| 1 | P1 | 隠し拡張子の画像 B (`MainPrepared`) は、待ちの間に A を閉じてトレイへ戻すと、復帰を通らずに隠れた窓を作る | §6.3 の 1: 責任を最後に採用した要求 1 つに置き、採用のたびに前の窓の責任を外す。B の採用で A は `Keep` になり、A を閉じても戻さない |
| 2 | P1 | 通常の要求 B の読み込みの間に A を閉じると、B の一覧が隠れる | 同じく、通常の明示の open の採用でも A の責任を外す (レビュー担当が挙げた案)。§6.3 の 7・§8 に優先の関係を書いた |
| 3 | P2 | native の動画の User close は閉じる値を外側まで返していない | §5.3・§13: 共通の入口と terminal effect の結果から閉じる値を返す。§6.3 の 6 の「OS の窓」は egui の top-level の host と明記 |

補足 (レビュー担当のコード読み): `restore_for_browser_overlay` 自体はメイン・保持中の viewport・native presenter を戻す。§5.4 は既存の拒否の helper と同じ復帰・同期でトレイから前に出せる (§5.4 に書いた)。

### 第 5 回 (2026-12-14、同じ会話を継続、対象 `209991702`) — REVISE

第 4 回の 3 件の判定 (レビュー担当): 1・2 は解消、3 は設計上は解消。窓の持ち物の値を `Keep` に下げることは憲法 §2-3 に合う (作るときだけの契約は用途のもの)。

| # | 重さ | 指摘 | 対応 (第 6 版) |
|---|---|---|---|
| 1 | P1 | しおりは、最初の受理から確定点までに非同期の待ちがある | §6.3 の 1: しおりは最初の受理の入口で責任を外す |
| 2 | P1 | 一覧の操作の先で後から出る確認は、§6.3 の 7 では守れない | §5.5: メインが持つ確認へ移る時点で、隠れている・最小化されているメインを要求の種類を問わず前に出す。今の挙動の変更なので Q8 |
| 3 | P2 | 通常の窓が混ざる一括の終了で、既存の Focus と競合する | §6.3 の 4: 閉じる値を集約し、戻す batch では通常の Focus を出さない |
| P3 | — | 引数なしの 2 重起動には確定点が無い。§13 の「作るときだけ」が不一致 | §7・§13 を直した |

### 第 6 回 (2026-12-14、同じ会話を継続、対象 `da228e078`) — REVISE

しおり・一括の終了・P3 は解消、後から出る確認は部分解消との判定。

| # | 重さ | 指摘 | 対応 |
|---|---|---|---|
| 1 | P1 | PDF のパスワードの入口が 3 つでは尽きない (Smart Folder の child preflight・コレクションの移動・検証後の再入力)。Smart Folder は `pdf_password_request` を作らない | §5.5 を入口の表にし、3 つを足した。表にない入口は実装担当が止めて返す |
| 2 | P1 | `document_open_modal_admission_blocked` は、サブ展開・Smart Folder の 10 万件以上の確認を含まず、確認中のメインを隠せる | §6.3 の 4 を、メニューを除いた既存の共通のモーダル判定にした (RAR も含む)。§12 に確認中の × を足した |
| 3 | P2 | 入口の関数は独立 context と共有。RAR の自動変換は `Confirm` を一時的に通る。変換後のパスワードの要求も入口 | §5.5 の表に所有 context と待つかどうかの列を足し、判定は要求を持つ context がメインか、とした。自動変換の `Confirm` は前に出さず、パスワードは前に出す。§12 に回数のテストを足した |
| P3 | — | 「確認はメインの窓に出る」は無条件ではない。§8 に Q8 の例外が無い | §1.2・§5.5・§8 を直した |

第 6 回の指摘は、どれも §5.5 (確認の前面化) と §6.3 の 4 (確認中は戻さない) にある。どちらも §6.3 の「閉じたら戻す」から出た部分で、§16 の代案 A では、§6.3 の 4 が無くなり、§5.5 は外部の要求そのものの確認 (RAR・EPUB・PDF の直接の open) だけになる (Smart Folder・コレクションは外部から通らない)。

### 第 7 回 (2026-12-14、同じ会話を継続、対象 `f2367db34`) — REVISE

第 6 回の 3 件と P3 は解消、sidecar の除外と省略の一覧の追加は妥当との判定。

| # | 重さ | 指摘 | 対応 |
|---|---|---|---|
| 1 | P1 | メインの context の確認でも、描画先が通常の全画面の viewport のことがある (`archive_convert_dialog_viewport`)。ROOT の復帰だけでは届かず、ROOT への Focus は全画面を閉じ得る | §1.2・§5.5 を「状態を持つ context」と「確認の描画先」に分け、描画先の窓を前に出す契約にした。§12.1 に全画面を保持した本の移動のテストを足した |
| 2 | P2 | Q5 を採るなら、表示先の確定 (app.rs:78115) の静止画の条件も変える対象 | §5.3 の書き直しで、表示先の判定・確定・DirectMedia の 3 か所にした。ほかに見つかれば実装担当が返す |

第 7 回の後に、利用者の判断で Q5 を最初の版に入れた。§5.3 の書き直し (振り分け・音声モード・窓の入れ替えでの引き継ぎと、その構造的な修正の主張) は第 8 版で入れた。

### 第 8 回 (2026-12-14、同じ会話を継続、対象 `e6caf3a56`) — REVISE (§5.3 の構造的な修正の主張には合意)

第 7 回の P2 は解消、P1 の整理 (確認の描画先を前に出す) は妥当との判定。音声モードの読み (同じ窓・ID・runtime の中の状態で、egui 側から閉じる) は正しいとの判定。**§5.3 の入れ替えでの引き継ぎは構造的な修正である、に「合意する」** (明示の交換で新しい ID を作るときに今の runtime の作成の属性を seed として渡す修正で、同じ ID の host の交換や F11 で用途を書き換えるものではなく、§2-3〜6 に反しない)。条件は、旧い runtime の今の値を退役の前に取り、新しい ID の最初の runtime の作成より前に seed を入れること。統括も合意し、順序を構造で決めることを条件にした (§5.3)。

| # | 重さ | 指摘 | 対応 |
|---|---|---|---|
| 1 | P1 | `restore_fullscreen_focus_from_main` の 250ms の debounce が、遷移 1 回につき 1 回の前面化を捨て得る | 命令を出す部分を共通の関数に抜き出し、確認の遷移からは debounce なしで 1 回呼ぶ (§5.5)。§12.1 にテスト |
| 2 | P2 | 独立した静止画の窓から動画・音声への移動は、振り分けより手前で拒否される | 今の拒否を保ち、§5.3・§12.1 で連動の窓と分けた。マニュアルには書かない (今と同じ挙動で、戻る動きに関わらない) |
| 3 | P2 | 動画・音声を開くと保持中のメディアの窓を `Replaced` で閉じる。「前の窓は残る」に例外が要る | §5.1 に例外を書き、§12.1 に外部の動画 A → 外部のメディア B のテストを足した |
| P3 | — | 入れ替えは複数ウィンドウでは起きない。`None` は閉じる処理の開始の証拠ではない | §5.3 の条件を直し、§12.1 を入れ替える場合・入れ替えない場合に分けた。§5.5 で、RAR の前面化を prepare の後に固定した |

### 第 9 回 (2026-12-14、同じ会話を継続、対象 `8fe908400`) — ACCEPT

第 8 回の 5 件はすべて解消との判定。RAR の service から「応答を待つ確認へ移った」を返し、同じ frame の prepare の後に前に出す形に無理は無い。作成の入口の検査は通常の作成の経路 (`ensure_detached_viewer_window_id_with_seed` は既存の ID なら seed の前に戻る、loading context は seed を入れてから runtime を操作する) を壊さない。構造的な修正への合意は維持。新しい指摘は無い。

### 実装の独立レビュー (2026-12-14、GPT-6.1 Sol / xhigh、read-only)

| 段 | 会話 | 対象 | 結果 | 指摘と対応 |
|---|---|---|---|---|
| A | `01a27247-1642-7a31-b19d-e90367e87d16` | `450fc20b9` | REVISE | P2: egui 動画の閉じるキーの戻す値を `handle_video_input` が捨てていた → `698f06394` |
| A | 同上 | `698f06394` | REVISE | P2: 遷移中に閉じると同じバッチの後続キー (評価) が進み、評価変更の terminal close が閉じる値を消した → 受理の結果で `Closed` を返し、受理済みの terminal close がある context ではキー処理を始めない (`a153c4dcb`) |
| A | 同上 | `a153c4dcb` | ACCEPT | — |
| B | `01a272e9-af47-7403-a099-b97ea631147f` | `efc1cbc7c` | REVISE | P2: 画像も入れ子も無い書庫などで Error に移ると、描画先が前に出ず結果が隠れた → 書庫の Error の全 8 分岐・EPUB の Error / SaveError / Stale・PDF の読み込み失敗を応答待ちとして前に出し、閉じたら §5.4 の終端 (`8fd0addb6`) |
| B | 同上 | `8fd0addb6` | ACCEPT | — |

- 双方とも「症状パッチではなく構造的修正である」に合意。段 B のレビューは、表示方針を採用の時点で 1 回決めて要求に持たせる形 (統括の指摘) と、受理前・navigation の無い通常経路まで所有者をまとめない判断を「現行経路では許容できる」とした。
- 実装中の設計の追記: §6.1 にゲームパッドのリングの「閉じる」(戻す) と閲覧を閉じて別の場所へ移る操作 (戻さない) の 2 行と分類の規則 (`450fc20b9` に同梱)、§5.2 の「対象の決め方」(`9036c2555`、スマートフォルダの子が 5 か所目)、§13 / §13.1 の CHANGELOG と文言 (`03636ebdf`)。
- テスト (nextest、run-heavy、設計担当が実行): 段 A の関連範囲 2532/2532、段 B の影響範囲 4598/4598、browser-view-ipc と launcher 87/87、integration (ui_snapshot を含む) 505/505 (`efc1cbc7c`)。lib 全件は master への取り込みの後 (テストの段階分け)。実機の確認 (§12.3) は未実施。

## 16. 組み合わせそのものを減らす代案 (統括の依頼、2026-12-14)

独立レビューが第 1 回〜第 5 回まで続けて REVISE で、そのたびに扱う組み合わせ (途中の要求・一覧の操作・確認の窓・トレイ・最小化の戻し) が増えた。CLAUDE.md の「状態の組み合わせを減らす」に従い、組み合わせそのものを減らす案を 2 つ並べる。**採用は決めていない**。利用者には今の案 (第 6 版、§2〜§15) と並べて示した。**2026-12-14 朝、利用者は今の案を採った** (統括経由)。代案は判断の記録として残す。

増えた組み合わせの出どころは、ほぼすべて **「閉じたときにメインをトレイ・最小化へ戻す」** (§6.3) にある。戻す操作があるので、「戻してよいか」(確認の最中・ほかの要求の途中・一覧を触った後) と「戻す責任は誰にあるか」(引き継ぎ・Keep に下げる・しおりの入口・一括の終了) を決める必要が出た。代案 A はこの操作をやめる。代案 B は操作を残し、操作の前提が崩れる入力 (開いている間のメインの操作) を止める。

### 16.1 代案 A: 前に出さないことだけを約束し、メインは戻さない

**内容**: 外部から開いた窓は、今のブラウザ連携と同じ動きにする。受けたときにメインを前に出さず (トレイ・最小化からはブラウザ連携と同じく表示を戻し、前面化は新しい窓だけ)、閉じたときにメインを操作しない。トレイ・最小化へ戻すのは利用者 (今のブラウザ連携と同じ)。`MainReturn` を持たない。

**消える組み合わせ・仕組み**

- §6.3 の全体: 戻す責任の値と運び方、採用の確定点・しおりの入口で `Keep` に下げる処理、外部の要求どうしの引き継ぎ、一括の終了での閉じる値の集約と通常の Focus との排他、トレイへ戻す条件 (残る窓・メディアの共通の問い合わせ)、アクティブにしない最小化と host が消える前の順序、native の動画の閉じる値を外側へ返す接続。
- §6.3 の 4 の「メインにモーダルが出ているか」の判定と、§6.3 の 7 の制限 (一覧で触った結果もトレイへ戻る) と、その説明。
- §5.5 の大部分: 確認を出す前にメインを前に出すのは、外部の要求そのものの確認だけで足りる (受けたときにメインの表示は戻っている)。第 5 回 P1-2 の「戻した後に一覧の操作の先で確認が出る」経路は、戻さないので起きない。**Q8 は不要** (今の挙動のまま)。
- 第 6 回の P1-1 (Smart Folder・コレクションのパスワード) と P1-2 (確認中に戻さない判定) は、どちらもこの案では対象が無くなる。P2 のうち、外部の要求そのものの確認の所有 context・RAR の自動変換・変換後のパスワードは残る。
- §6.4 (ブラウザ連携の挙動の変更)。**Q6 は不要**。**Q2 も不要** (未起動から起動したメインは表示したまま。ブラウザ連携と同じ)。
- 閉じ方ごとの区別 (User・置き換え・Remote の取得・終了) は、今の `DetachedCloseFocus::Skip` の表のまま。新しい行は無い。

**残るもの**: 引数 `--view` (§3)、wire の版 2 と位置の Option 化、要求の意図の一般化 (位置の有無だけの違い)、書庫・PDF・画像本のフォルダの強制表示と下流 4 か所 (§5.2)、動画・音声の境界 (§5.3)、一覧で終わるときにメインを前に出す (§5.4)、F12 の拒否・置き換えの規則 (§7)、マニュアル。どれも今の案と同じ設計で、§6.3 とは独立している (後から §6.3 を足すときに作り直さない)。

**失うもの (>>153・>>477 に対して)**

| 受けたときのメイン | 今の案 | 代案 A (見込み、未確認) |
|---|---|---|
| 表示中 (常に最前面でない) | メインはそのまま (`Keep`) | **今の案と同じ**。差は無い |
| 表示中 (常に最前面) | 保証しない | 同じ |
| トレイ・最小化 | 閉じるとトレイ・最小化へ戻る | 閉じた後もメインは表示されたまま残る。受けたときに表示を戻したメインは z-order の上のほうにあるので、閉じた後に Windows がメインを前に出す余地がある (Win32 の z-order は実機未確認) |
| 未起動 | Q2 で決める | 閉じた後もメインは表示されたまま残る。同上 |

- >>153 の「一覧を通らずにビューアで直接表示」「起動済みの mIV へ渡す」「表示中に一覧を前に出さない」は満たす。「閉じた後も一覧へ戻さない」は、メインが表示中なら満たす見込み、トレイ・最小化・未起動だったときは満たさない可能性がある。
- >>477 (トレイ常駐で閉じたら隠す) は満たさない。
- 閉じた後の動きは今のブラウザ連携と同じなので、**今すぐサブ PC で確かめられる**: トレイ常駐・最小化の mIV に、ブラウザの「mIV で見る」で画像を開き、Esc で閉じたときに前に出る窓を見る。メインが前に出なければ、代案 A で >>153 を満たせる。出るなら、§6.3 (今の案の戻し) が要る、という判断の材料になる。

**段階として使う案**: 代案 A の範囲 (残るもの) を先に作って出し、閉じた後のメインの動きをサブ PC で見てから、§6.3 を後の項目として足すかを決める。§6.3 は足すだけで、A の部分を作り直さない。

### 16.2 代案 B: 外部から開いている間は、その窓をモーダルの扱いにする

**内容**: 外部から開いた窓が開いている間は、メインの窓の操作 (一覧・メニュー・しおり・お気に入り・タグ・検索・履歴など) を受け付けない。メインには「外部から開いた窓を表示中」と出し、その窓を閉じるボタンだけを置く。外から届く要求 (`--view` なしの 2 重起動・関連付け・Agent・Remote の取得) は、外部の窓を置き換えで閉じて (戻さない)、今の動きで進める。外部の窓は同時に 1 つだけ (複数ウィンドウの機能でも、次の `--view` は前の外部の窓を置き換える)。閉じたときのメインの戻しは今の案のまま (§6.3 の表)。

**消える組み合わせ・仕組み**

- §6.3 の 7 (開いている間の一覧の操作の結果もトレイへ戻る) と、その制限・説明。
- §5.5 の、一覧の操作の先で後から出る確認 (第 5 回 P1-2)。一覧の操作が始まらないので、確認を前に出すのは外部の要求そのものの確認だけになる。**Q8 は不要**。
- §6.3 の 1 のうち、しおりの入口で外す処理と、確定点で `Keep` に下げる処理: 外から届く要求は外部の窓を閉じてから進むので、責任を持つ窓と新しい要求が同時にある状態が無い。外部の窓どうしの引き継ぎ (置き換え) だけが残る。
- §6.3 の 4 の一括の終了での Focus との排他: 外部の窓は 1 つだけで、メインを操作できない間に通常の窓は増えない。ただし、受ける前から開いていた通常の窓 (複数ウィンドウの独立窓・動画の窓) は残るので、その窓を止めるか (下の「新しく要るもの」) によっては残る。

**残るもの**: 今の案の §3〜§5.4、§6.3 の表と戻す操作 (トレイへ戻す条件・アクティブにしない最小化・host が消える前の順序・native の動画の閉じる値)、§6.4 と Q2・Q6 (ブラウザも同じにするなら)。

**新しく要るもの**

- メインの窓の入力を止める仕組み。今のモーダル (`common_modal_dialog_open`・文書モーダルの判定) はメインの中のダイアログのためで、別窓の表示中にメインを止める形は無い。メインのキー・マウス・メニュー・トレイのメニューの入口を 1 つの判定にそろえる必要がある。
- 受ける前から開いていた別の窓 (複数ウィンドウの独立窓・動画の窓・音楽の窓) も止めるかの決定。止めるなら、凍結中の detached の入力の経路に新しい判定が入る (憲法 §2 の合意と §11 の記録が要る)。止めないなら、その窓からの open は確定点を通り、§6.3 の 1 の `Keep` に下げる処理が残る。
- Remote が表示の所有を取るとき・アプリの終了のときに外部の窓を閉じる経路 (既存の `RemoteAcquire`・終了の経路でよいかの確認)。

**失うもの (>>153・>>477 に対して)**

- >>153・>>477 は満たす (今の案と同じく、閉じたら戻す)。
- 見ている間にメインの一覧を使えない。フル機能の連動の窓で、一覧から別の画像を選ぶ・タグを付けるなどの操作ができない (外部の窓の中の送り・本の移動はできる)。外部から開く使い方では、見ている間にメインを触ることは少ない見込みだが、利用者の判断が要る。
- ブラウザ連携にも当てはめるなら、リリース済みの挙動の変更 (ブラウザで見ている間に mIV の一覧を使えなくなる)。CLAUDE.md の「通常の使い方が不便になる変更」に当たるので、利用者に相談する。`--view` だけに当てはめるなら、ブラウザの窓は今のまま (戻さない・止めない) にでき、Q6 は不要になるが、用途の違いが「位置の有無」だけでなくなる。

### 16.3 並べたときの違い

| 点 | 今の案 (第 6 版) | 代案 A | 代案 B |
|---|---|---|---|
| 直接ビューアで開く・起動済みへ渡す | 満たす | 満たす | 満たす |
| 閉じた後、メインが表示中だったとき | 元のアプリが前の見込み | 同じ | 同じ |
| 閉じた後、トレイ・最小化・未起動だったとき | トレイ・最小化へ戻す | メインが残る (前に出る余地、未確認) | トレイ・最小化へ戻す |
| 見ている間にメインを使う | 使える (閉じたら結果も戻る) | 使える | 使えない |
| ブラウザ連携の変更 | 戻すようになる (Q6) | 無し | 当てはめ方による |
| 利用者に決めてもらう点 | Q1〜Q8 | Q1・Q3・Q4・Q5・Q7 | Q1〜Q7 と「見ている間にメインを止めてよいか」 |
| 新しい仕組み | 戻す責任の値と運び方、戻してよいかの判定、確認の前面化 | 無し (ブラウザ連携の一般化だけ) | 戻す操作と、メインの入力を止める判定 |
| 凍結中の detached の経路に触れる範囲 | 閉じる経路・close hook・一括の終了 | 用途の一般化だけ | 今の案に加えて、ほかの窓の入力 (止める場合) |

**設計担当の所見**: 増えた組み合わせは、ほぼすべて §6.3 の「戻す」から出ている。代案 A は、メインが表示中の使い方では今の案と同じ結果で、差はトレイ・最小化・未起動のときだけ。その差がどれだけ出るかは、今のブラウザ連携でサブ PC から確かめられる。そこで、**代案 A を先に作り、閉じた後の動きを実機で見てから §6.3 を足すかを決める**順を勧めた。利用者の判断は今の案 (状態の行)。代案 B は >>477 まで満たすが、メインの入力を止める新しい仕組みが要り、見ている間にメインを使えない不便がある。
