# §1.970 アプリのアイコンの色を選べるようにする — 設計

- 状態: 設計 第 3 版 (2026-12-03、ブランチ `claude/app-icon-color-970`)。独立レビュー R1 (第 1 版 d1a8f7db6)・R2 (第 2 版 f93e42d0a) の指摘を反映 (§12)。
  R3 で ACCEPT (736d32e74)。利用者の判断 (統括経由、2026-12-03): U1 = 7 色、U2 = AppUserModelID を付ける、U3・U4 = 設計の推奨のまま。実装中。
- 担当: 設計 = ClaudeCode Opus 5.5、実装 = Codex GPT-6.1 Sol / high、独立レビュー = 別の GPT-6.1 Sol / xhigh。
- 出どころの書き方: 「コード」= この repo のコードを読んだもの、「MS 文書」= Microsoft Learn の該当ページ、
  「未確認」= 実機で誰も見ていないもの。**エージェントは製品を起動していないので、実行時の見え方はすべて未確認**。

## 1. 目的と範囲

アイコンの「mIV」の文字・影・角丸はそのままに、背景のグラデーションの 2 色だけを、7 色ほどから選べるようにする。
既定は今のピンクのまま。**選んだ色は次回の起動から使う** (§4.6 で理由)。

| 場所 | 変える | 方法 (§4) |
| --- | --- | --- |
| mIV の窓 (メイン・全画面・F12 の別窓など core の窓すべて) のタイトルバー・Alt+Tab・タスクバーのボタン | 変える | 起動時の色の絵を、今と同じ eframe の経路で窓に渡す |
| 通知領域 (トレイ) の常駐アイコン | 変える | 起動時の色の絵を、今と同じ経路でトレイに渡す |
| 起動中の窓から「タスクバーにピン留めする」で作るピン | **ピン留めした時点で動いている mIV の色**になる見込み | AppUserModelID と窓の `System.AppUserModel.Relaunch*` |
| スタートメニュー・デスクトップのショートカット (インストーラが作るもの) | 絵は変えない。§1.1262 で変更: ピンクの ID だけ付ける (§4.7) | インストーラの `[Icons]` |
| exe そのもののアイコン (エクスプローラーで見える) | 変えない | ビルド時に埋め込み、署名後に書き換えない |
| 音響調整 (mIV Sound) の窓・ミュージックビデオのエディタ・mIV Remote の Web 画面 | 変えない | 別の実行体・別の画面。範囲外 |

## 2. 前提の確認 (着手時に分かったこと)

### 2.1 今のアイコン (コード)

- 絵の正本は `tools/make_icon.py` (Pillow で 256/128/64/48/32/16 px を描き `assets/icon.ico` へ保存)。
  背景は左上 `#ff60c0` → 右下 `#d63384` の斜めグラデーション、角丸、白い「mIV」(Arial Bold、大きさの 40%)、
  48 px 以上だけ黒 alpha 70 の影。**今の `assets/icon.ico` の全フレームと `assets/icon.png` は、このスクリプトの出力と
  画素単位で一致する** (2026-12-03、ClaudeCode が比較)。したがって色違いは同じスクリプトの 2 色を変えるだけで作れる。
- 窓のアイコン (コード):
  - `src/lib.rs` の `load_icon()` が `assets/icon.png` (256 px) を RGBA にし、メインの viewport の `with_icon` に渡す。
    設定は `load_icon` より前に読まれ、`--settings-override` も適用済み (`src/lib.rs` の `Settings::load_with_meta` →
    `settings_override::apply` → `load_icon`)。
  - eframe は起動時に `AppTitleIconSetter` で、その絵を `GetActiveWindow()` の窓へ `WM_SETICON` (大小) する。
    設定できるまで毎フレーム試し、一度設定したら終わる (`vendor/eframe/src/native/app_icon.rs`)。
    アイコンを指定しないと egui の既定のアイコンになる (`vendor/eframe/src/native/epi_integration.rs`)。
  - 子の viewport は、builder にアイコンが無ければ親の builder のアイコンを引き継ぐ
    (`vendor/eframe/src/native/wgpu_integration.rs` の viewport 作成)。全画面・F12 の別窓などはこれでピンクになっている。
- トレイ (コード): `src/tray_integration.rs` が `tray::load_embedded_icon_rgba()` (同じ PNG) を RGBA にしてトレイを作る。
- exe のアイコン (コード): core は `build.rs`、launcher は `crates/launcher/build.rs` が winresource の `set_icon`
  (ID 1) で `assets/icon.ico` を埋め込む。

### 2.2 配布形態と、窓を持つプロセス (コード)

| 形態 | 利用者が起動する exe | 窓を持つプロセス |
| --- | --- | --- |
| インストーラ版 | `Program Files\mImageViewer\mimageviewer.exe` (launcher) | `%APPDATA%\mimageviewer\runtime\<版>\mimageviewer-core.exe` |
| 単体 exe 版 | 置いた場所の `mimageviewer.exe` (launcher) | 同上 |
| ポータブル版 | フォルダの `mimageviewer.exe` (= core 本体、portable feature) | 同じ exe |
| Microsoft Store 版 | **インストーラ版と同じ `mImageViewer_setup.exe` を EXE として掲載** (MSIX ではない。release-checklist 手順 19) | インストーラ版と同じ |

- launcher は core に `MIV_LAUNCHER_EXE_PATH` で自分の場所を渡す。`explorer_integration::app_executable_path()` が
  「launcher があればそれ、無ければ自分」を返す (SendTo の登録と同じ解決)。
- 古い版の `runtime\<版>\` は、起動後に `src/runtime_cleanup.rs` が条件付きで消す。

**バックログの前提の訂正**: §1.970 には「Microsoft Store 版のスタート・ピン留めのアイコンはパッケージの定義で固定」と
あるが、Store 版は MSIX ではなくインストーラ版と同じものなので、**Store 版もインストーラ版と同じに扱える**
(環境設定に Store 版だけの注意書きは要らない)。

### 2.3 ピン留めの仕組み (MS 文書)

- `System.AppUserModel.RelaunchCommand`・`RelaunchDisplayNameResource`・`RelaunchIconResource` は、
  **窓に明示の `System.AppUserModel.ID` (AppUserModelID) があるときだけ使われる**。無ければ無視され、
  窓は持ち主のプロセスの一部としてまとめられ、ピン留めされる。
- `RelaunchCommand` と `RelaunchDisplayNameResource` は必ず組で設定する。`RelaunchIconResource` は任意。
- `RelaunchIconResource` の形式は `"<path>,-<resource id>"` (`-` が必須、`@` を付けない)。
- 関連する property は **ID より先に**設定する (ID を設定したときにタスクバーが更新を受けるため。`System.AppUserModel.ID` のページ)。
- 窓の property は、窓を閉じる前に `VT_EMPTY` を設定して外す。`SetValue` で即座に反映され `Commit` は不要。
- 窓ごとの ID で、プロセスの ID が無いと、共通のファイルダイアログはその ID を推定できず、最近使ったファイルの登録を
  アプリが自分で行う必要がある (appids のページ。R1 の指摘)。**プロセスの ID を設定すればこの問題は起きない**。
- ピン留め後に property を変えたとき既存のピンが変わるか、ピンのアイコンのキャッシュについては文書に記述が無い (未確認)。
  → 依頼 B で観測した (§2.5)。同じ ID のショートカットが一度できると、Windows はそれを使い続ける。

### 2.4 今のピン留めの不具合の疑い (コードからの推定、未確認)

明示の AppUserModelID が無いので、起動中の mIV の窓をピン留めすると、Windows は窓の持ち主の exe、
つまり `runtime\<版>\mimageviewer-core.exe` をピン留めすると考えられる。すると、更新で `runtime\<旧版>\` が消えると
そのピンは壊れ、ピンから起動すると launcher を通らない見込み。本設計ではピンが launcher を指すので、更新で壊れなくなる見込み。
**今の挙動は実機で確かめてから扱いを決める** (§10 の依頼 A)。依頼 A の結果が出るまで、「今のピンが失うものは小さい」は判断材料にしない。

**依頼 A の結果** (2026-12-03、観測者 = サブ PC2 の Claude、右クリックの操作は利用者が手で行った。インストール済みの v5.7.0。
統括経由。詳細はサブ PC2 の `C:\miv-test-v5\icon970\notes.md` と `shots\`):

- 起動中の窓からのピン: TargetPath = `%APPDATA%\mimageviewer\runtime\5.7.0\mimageviewer-core.exe`、WorkingDirectory も同じフォルダ、
  Arguments は空、IconLocation は `,0`、AppUserModelID は空。このピンから起動すると core の親は explorer.exe で、launcher を通らない
  (データは通常の `%APPDATA%`)。→ 上の推定のうち「core を指す」「launcher を通らない」は観測で確かめられた。
- スタートメニューからのピン: TargetPath = `C:\Program Files\mImageViewer\mimageviewer.exe`、AppUserModelID は空。起動すると、ピンの
  ボタンとは別に 2 つ目のボタンが出て、1 つにまとまらない。→ §4.5・§4.7 の「今と同じく別のボタン」は今の挙動として確かめられた。
  §1.1262 で変更: これは以前の版の観測。ID 追加後はピンクのボタンとまとまる見込みで、今回の実機は未確認 (§4.7)。
- 確かめていないこと: 古い runtime が消えたときにピンが実際に壊れるか (runtime に触らない決まりのため)。コードでは
  `runtime_cleanup` が古い版のフォルダを消すので、壊れる見込みは変わらない (未確認)。
- 利用者の判断 U2「付ける」は、この結果とも合っている (統括)。

### 2.5 依頼 B の結果 (色で ID を分けない第 1 実装、キット bc6221afc)

観測者 = サブ PC2 の Claude、右クリックの操作は利用者。2026-12-04、既定の `%APPDATA%`。統括経由。記録は
`C:\home\mimageviewer-subpc\icon970\results-B\` (notes.md・shots・ピンの記録)。

- **§4.5 の採用の条件 (1)〜(3) は満たした**: A3 (ピンの `.lnk` は launcher・引数なし・ID `MikageSawatari.mImageViewer`・IconLocation
  `<launcher>,-1`)、B2・B3 (全画面・別ウィンドウでボタンの増減もアイコンの変化もない)、B4 (別ウィンドウが前面でのピン留めも同じ `.lnk`)。
  よって子の窓を表示しない状態で作る構造への切り替えはしない。
- ピンの `.lnk` は `User Pinned\TaskBar` ではなく `User Pinned\ImplicitAppShortcuts\<ID ごとのフォルダ>\mImageViewer.lnk` に作られる。
- **この `.lnk` はピンを外しても残り、付け直しても作り直されずに使われる** (B4・C7。作成時刻は A2 のまま、IconLocation `,-1`)。
- この `.lnk` があると、タスクバーのボタンは**ピンが無いときもその絵**になる (C7b2: グリーンで起動中、ピンを外してもピンク)。
  窓のタイトルバー・Alt+Tab・別ウィンドウはグリーン (C4〜C6)。
- `.lnk` を別の場所へ移してエクスプローラーを再起動すると、ピンの無いボタンはグリーンになり、ピン留めで新しい `.lnk` が
  IconLocation `,-2002` (グリーン) で作られた (C7b5c)。移しただけで再起動しない間はピン留め自体ができなかった (C7b4)。
- 結論: Windows が窓の Relaunch の property を読むのは、その ID のショートカットを初めて作るときだけ。ID が色をまたいで同じだと、
  一度ピン留めした利用者のタスクバーは最初の色のまま変わらず、「ピン留めし直す」案内も効かない。→ §4.4 で色ごとに ID を分けた (U2 の変更、§11)。
- mIV のログにアイコンの設定の失敗は無かった (logs-c7)。

### 2.6 依頼 C の結果 (色ごとの ID の実装、キット 10d53b349)

観測者 = サブ PC2 の Claude、右クリックの操作は利用者。2026-12-04、既定の `%APPDATA%`。統括経由。記録は
`C:\home\mimageviewer-subpc\icon970\results-C\` (notes.md・shots・ピンの記録)。準備で依頼 B の版が残した `.lnk` 2 つを退避し、
エクスプローラーを 1 回再起動した (依頼 B の版はピンクの ID にグリーンの絵の `.lnk` を残していたため。この状態は未出荷の版でしかできない)。

- **全項目が期待どおり**。依頼 B で起きた「ピン留めしても前の色のまま」は起きなかった。エクスプローラーの再起動は準備の 1 回だけ。
- A2: ピンクでピン留め → 新しい `.lnk` (ID `MikageSawatari.mImageViewer`、IconLocation `,-1`、引数なし)。ボタンは 1 つ。
- B2〜B4: グリーンにして起動し直すと、窓・Alt+Tab は緑、ピンクのピンとは別に緑の起動中のボタンが出て 2 つになった。別ウィンドウを開いても緑のボタンは 1 つのまま。
- C2・C3: 前の色のピンを外して緑のボタンをピン留め → 新しい `.lnk` (ID `MikageSawatari.mImageViewer.Green`、IconLocation `,-2002`)。緑のピンから起動すると 1 つにまとまった。
- D1・D2: ピンクに戻すと、緑のピンとは別にピンクのボタンが出た。ピン留めし直すと新しい `.lnk` は作られず、A2 の `.lnk` (`,-1`) が使われた (ID と絵が 1 対 1 なので食い違わない)。
- 確かめられなかったこと: 右クリックのメニューの項目名、設定 DB の色の値 (読んでいない)。

## 3. 色と絵

- 見本: 共有メモ `icon-color-970\icon-color-candidates-970.png` (暗い背景・明るい背景に 16/24/32/48 px の実寸と 6 倍)、
  `icon-color-overview-970.png`。生成スクリプトは同じフォルダの `make_sheet.py`。
- 案 (左上 → 右下)。白い文字との明暗比は中間色で 2.9〜8.3 (今のピンクは 3.5)。

| キー | 名前 | 色 | 向き |
| --- | --- | --- | --- |
| `pink` | ピンク (既定) | `#ff60c0` → `#d63384` | 今のまま |
| `sky` | スカイブルー | `#4aa3ff` → `#1e66d8` | 暗いタスクバー |
| `green` | グリーン | `#36be76` → `#138149` | 暗いタスクバー |
| `orange` | オレンジ | `#ff8f3a` → `#d8530f` | 暗いタスクバー |
| `navy` | ネイビー | `#4a63d8` → `#22318f` | 明るいタスクバー |
| `teal` | ティール | `#1e9d94` → `#0b5f5c` | 明るいタスクバー |
| `graphite` | グラファイト | `#636b78` → `#2e333c` | 明るいタスクバー |
| (予備) `purple` / `red` | パープル / レッド | `#a56bff` → `#6d34d6` / `#f0555a` → `#b92a35` | — |

- **見本で分かったこと**: 16 px は今のピンクも含めてどの色でも「mIV」が潰れ気味 (フォント 6 px。今のデザインの性質で、
  色による差は小さい)。24・32 px は読める。16〜32 px は今と同じく影なし (影は 48 px 以上だけ)。
- **決定 (U1、利用者 2026-12-03、統括経由)**: 表の 7 色 (ピンク・スカイブルー・グリーン・オレンジ・ネイビー・ティール・グラファイト)。
  予備のパープル・レッドは入れない。ID は表の順に pink = 1、sky = 2001 … graphite = 2006。

### 3.1 アイコンの作り方

- `tools/make_icon.py` を、色の表を持つ形に広げる。`pink` の出力は今の `assets/icon.ico`・`assets/icon.png` と
  **バイト単位で同じ**であることを `--check` で検査する (Pillow の版で変わったら検査が止まる)。
- 色違いは `assets/app-icons/miv-<キー>.ico` (exe の資源用、フレームは今の `icon.ico` と同じ 256/128/64/48/32/16) と
  `assets/app-icons/miv-<キー>.png` (256 px、窓・トレイ・環境設定の見本用。今の `icon.png` と同じ作り) に保存し、コミットする。
  描き方は同じなので、色以外の違いは出ない。pink は今の `icon.ico`・`icon.png` をそのまま使い、複製を作らない。
- `--check` は全色を作り直して、コミット済みのものと一致するかを見る (`scripts/generate-effetune-icon.py` の `--check` と同じ考え方)。
  build.rs の `rerun-if-changed` に足す。

## 4. 設計

### 4.1 設定

- `Settings` に `app_icon_color: AppIconColor` を足す。`#[serde(default)]`、既定は `Pink`。
- 未知の値は、既存の `#[serde(other)]` の形で既定のピンクとして読み、ほかの設定を巻き込まない。新しい版の DB を古い版で
  開くときの版の検査 (`src/settings_db.rs`) はそのまま保つ。
- 新しい項目で、リリース済みのデータの意味は変えないので、移行は要らない (serde の既定値で足りる)。
- 置き場所: 環境設定 > 全般 の「テーマ」「文字のコントラスト」の後に「アプリのアイコンの色」。
  色ごとの見本 (§3.1 の PNG を縮小して表示) を並べて 1 つ選ぶ。別の絵は持たない。
- 説明文 (案。実機確認の後で確定):
  - 「mIV の窓・タスクバー・通知領域のアイコンの色を選びます。次回の起動から変わります。」
  - 「色を変えて mIV を再起動すると、タスクバーでは前の色のピン留めとは別のボタンになります。前の色のピン留めを外し、
    起動中のボタンを右クリックしてピン留めし直してください。」(2026-12-04、§4.4 の色ごとの ID に合わせて改めた。第 1 版の
    「ピン留めを外して、もう一度ピン留めしてください」は §2.5 のとおり効かなかった)
  - 「スタートメニュー・デスクトップのショートカットと、エクスプローラーで見える mimageviewer.exe のアイコンは変わりません。」
  - 設定の値と今動いている色が違うときは、「今の窓は起動したときの色 (〇〇) です」と添える。
- 設定の書き出し: **書き出しの対象にする** (`ui_theme` と同じ扱いの好みの設定)。`settings_transfer.rs` の分類表と
  `Stage1Value` の選択肢に足し、`all_settings_fields_are_classified` などの件数を 1 つずつ増やす (全体 +1、書き出し +1)。
  並行のブランチも件数を変えているので、取り込みの順で数え直す。
- 環境設定の検索の索引 (`src/ui_dialogs/preferences/search_index.rs`) に項目を足す。
- 反映: 設定は保存するだけで、動いているプロセスには何もしない (環境設定の OK・MCP の `set_settings`・設定の取り込み・
  バックアップの復元のどれでも同じ)。次回の起動で `load_icon` の前に読まれる。

### 4.2 exe への埋め込み (ピン用)

- core (`build.rs`) と launcher (`crates/launcher/build.rs`) の両方に、色違いの ICO を
  `set_icon_with_id(path, "<ID>")` で**追加で**埋め込む。今の主アイコン (`assets/icon.ico`、ID 1) は変えない。
- ID は固定: `pink` = 1 (今の主アイコンをそのまま使う)、それ以外は 2001 から表の順に割り当てる。
  **一度出荷した色の ICO と ID は、UI の選択肢から外した後も両方の exe に残し、ID を変えない・再利用しない**
  (既存のピンが `"<launcher>,-2003"` のように ID で覚えるため)。ID と色の対応表は `AppIconColor` の 1 か所に書き、
  出荷済みの ID の一覧をテストで固定する。
- Windows は数値の ID が最も小さいアイコンを exe のアイコンにする (winresource の説明)。色違いは 2001 以降なので、
  exe のアイコンは ID 1 の今のピンクのまま。build.rs で主アイコンを最初に・最小の ID で足す順を保つ。
- **署名との関係**: 追加の資源はビルド時に入り、署名はその後なので、今の署名の手順は変わらない。起動中・インストール後に
  exe を書き換えることはしない (統括の指示「exe に埋め込んだアイコンは署名の都合で変えない」は、主アイコンを変えない・
  exe を後から書き換えない、の意味と解した。違えば指摘してほしい)。
- ファイルを書き出さない: ピンのアイコンを `%APPDATA%` などへ書いた `.ico` で指す案は、書き出しの非同期・失敗・データフォルダの
  削除でピンが壊れる、を抱えるので採らない。

### 4.3 起動時の色の持ち主

新しいモジュール `src/app_icon.rs` を、アイコンの色とシェルの情報の**唯一の持ち主**にする。

- `src/lib.rs` で設定を読み `--settings-override` を適用した後、`load_icon` の前に `app_icon::init_process(color, relaunch)` を
  **1 回だけ**呼ぶ。ここで決めた色 (「起動時の色」) と §4.5 の情報はプロセスの終わりまで変えない (`OnceLock`)。
  置き場所は `settings_override` の適用の直後 (R2 で確認: PDF・TRT のワーカー、TRT の smoke、転送だけの二重起動、独立した DComp の
  試験はそれより前に終わる)。通常の GUI へ進む `--play-test`・`--browser-view`・`--test-script` は初期化の対象にする (一括で除外しない)。
  テストでは本物のプロセスの ID や共有の `OnceLock` を変えず、初期化の判断・値の生成・ネイティブの呼び出しを差し替えて検査できる形にする。
- 窓: `load_icon` を `app_icon::process_icon_data()` (起動時の色の PNG を RGBA にしたもの) に置き換え、今と同じく
  メインの viewport の `with_icon` に渡す。eframe の `AppTitleIconSetter` と子の viewport の引き継ぎも今のまま使う。
  **書き手は今と同じ eframe の経路だけで、mIV 側から `WM_SETICON` は送らない**。pink のときは今と同じバイト列を渡すので、
  既定の利用者の見え方は変わらない。
- トレイ: `tray::load_embedded_icon_rgba()` を起動時の色の PNG から作るようにする。トレイを後から ON にしても、
  起動時の色を使う。実行中にトレイのアイコンを差し替える命令は足さない (R1 の P2-5 の待ちは起きない)。

### 4.4 AppUserModelID (プロセス)

`app_icon::init_process` の中で、窓を作る前に `SetCurrentProcessExplicitAppUserModelID` で次の ID を設定する。

- launcher から起動された (`MIV_LAUNCHER_EXE_PATH` がある) → 基本の ID は固定の `MikageSawatari.mImageViewer`。
  インストーラ版・Store 版・単体 exe 版は同じ ID。
- それ以外 (ポータブル版、開発中に core を直接起動) → `MikageSawatari.mImageViewer.P<exe の正規化したパスのハッシュ 8 桁>`。
  別の場所のポータブル版や開発用のビルドが、インストール版のピンへ混ざらないようにする。
- **起動時の色がピンク以外なら、基本の ID の後ろに色名を付ける** (2026-12-04 利用者決定、§2.5・§11 U2):
  `MikageSawatari.mImageViewer.Green`、ポータブル版は `MikageSawatari.mImageViewer.P<8 桁>.Green`。ピンクは基本の ID のまま。
  色名 (`Sky`・`Green`・`Orange`・`Navy`・`Teal`・`Graphite`) は色の表 (`app_icon_palette.rs`) の 1 か所に固定の文字列で持ち、
  資源 ID と同じく出荷後は変えない・再利用しない (ピンが ID で覚えるため)。
  - 理由: Windows は ID ごとにショートカットを 1 つ作って使い続ける (§2.5)。ID と色を 1 対 1 にすれば、ある ID のショートカットの絵は
    いつもその色で、色を変えたら新しい ID のショートカットが今の色で作られる。
  - 影響: 色を変えて起動し直すと、前の色のピンと起動中の窓は別のボタンになる。前の色のピンを外し、起動中のボタンをピン留めすれば
    新しい色のピンになる。前に使った色へ戻すと、その色のショートカットがまた使われる (絵はその色なので食い違わない)。ジャンプリストの
    「最近使ったもの」は色ごとに分かれる。既定のピンクの利用者には影響が無い。色を変えた人だけ、付け直すまでボタンが 2 つになる。
  - 採らなかった案: ID を分けずに「ピンの色は最初にピン留めしたときの色のまま」と割り切る (タスクバーで見分ける目的に届かない、
    変える手段が隠しフォルダの削除とエクスプローラーの再起動しかない)。mIV が `ImplicitAppShortcuts` の自分の `.lnk` を書き換える
    (文書に無い Windows の管理領域で、エクスプローラーが覚えている対応を更新する確かな手段が無い)。
- 実行時の状態で変えない (決定的)。
- プロセスの ID にする理由 (R1 の P2-2・P2-3): ID が窓より先に決まるので、別窓が表示された後に ID を付けてタスクバーの
  ボタンが組み替わる、が起きない。共通のファイルダイアログも ID を推定できる。core の窓はもともと同じ exe なので
  1 つのボタンにまとまっており、まとまり方は変わらない。子プロセス (PDF のワーカー・音響調整の host・エディタなど) は
  ID を継がないので、今までどおり別に扱われる (mIV Sound は独立したボタン、の契約どおり)。
- 影響 (U2): 明示の ID の無い今までのピン (§2.4) と、ID を持たないスタートメニューのショートカットからのピンは、
  新しい版の窓と別のボタンになる見込み。タスクバーのジャンプリストの「最近使ったもの」があれば、ID が変わるので一度空になる見込み。
  依頼 A の結果を添えて利用者に判断をもらう。
  §1.1262 で変更: インストーラの起動用ショートカットにピンクの ID を付ける。上記は以前の設計の履歴 (§4.7、実機は未確認)。

### 4.5 ピン留め (窓の Relaunch の property)

§1.1262 で変更: インストーラのショートカットからのピンも、ピンクでは起動中のボタンとまとまる見込み。以前の「今と同じく別のボタン」は履歴として扱う (§4.7、今回の実機は未確認)。

ピンのアイコンを起動時の色にするには、窓ごとの Relaunch の property が要る (プロセスの ID だけでは、Windows は exe か、
同じ ID のショートカットをピン留めする)。

- 設定する値 (起動時に `init_process` で 1 回作り、変えない):

  | 順 | property | 値 |
  | --- | --- | --- |
  | 1 | `System.AppUserModel.RelaunchCommand` | `"<app_executable_path()>"` (引用符付き、引数なし) |
  | 2 | `System.AppUserModel.RelaunchDisplayNameResource` | `mImageViewer` (文字列。MUI 資源は持っていない) |
  | 3 | `System.AppUserModel.RelaunchIconResource` | `<app_executable_path()>,-<起動時の色の ID>` |
  | 4 | `System.AppUserModel.ID` | §4.4 と同じ値 (起動時の色を含む。**最後に**設定する) |

  RelaunchCommand に起動時の引数 (開いたファイル・`--data-dir` など) は付けない。ピンは「mIV を起動する」だけ。
- 設定する場所: vendor の eframe の native の窓の割り当ての listener (`vendor/eframe/src/native_window_input.rs`)。
  全 viewport (ROOT・immediate・deferred) の窓が作られたとき (登録時の再生を含む) に同期で install され、作り直し・閉じる・
  終了の前に retire される (R1 で確認: 作り直しは窓の解放前、GC は `Viewport::drop`、終了は全 lease を明示的に retire)。
  - 登録口は 1 つで、今は `key_input::NativeKeyInputListener` だけ。`src/lib.rs` で key_input と app_icon を束ねる listener を
    登録する。返し方と報告の決まり (R2 の P2-2):
    - install は key_input → app_icon の順に、それぞれ独立して実行する。app_icon の install は失敗を返さない (lease を必ず作る。
      property の設定に失敗した分は §5 のとおり app_icon が自分でログと通知を出す)。
    - key_input が成功したら、両方の lease を持つ束ねた lease を `Ok` で返す。
    - **key_input が失敗したら、app_icon の lease をその場で retire し (property を外す)、key_input の `Err` をそのまま返す**。
      eframe は今と同じく lease を保存せず同じログを出し、key_input も今と同じく自分の install の中で 1 回だけ報告する。
      束ねた listener は報告を足さない (重複が起きない)。key_input の失敗中にピンの情報が無くなるのは割り切る。
    - retire は app_icon → key_input の逆順。app_icon の retire は、設定に成功したかに関係なく 4 つすべてを `VT_EMPTY` にする
      (一部だけ設定した後に失敗しても、外す持ち主を失わない)。
  - app_icon の install: `SHGetPropertyStoreForWindow` で上の 4 つを順に `SetValue` する。retire: 4 つを `VT_EMPTY` にする
    (順は ID を先に外す)。HWND の一覧は持たない (実行中に設定し直すことが無いため)。ロックを持ったまま Shell を呼ばない。
  - listener の契約の文 (`native_window_input.rs` 冒頭の「native input resources の設置・撤去に限る」) を、
    「窓の割り当てに結び付いた native の資源 (入力・シェルの property)。アプリへ入らない・窓の寿命の操作を始めない」へ
    広げる (vendor の文書の 1 文の変更。コードは変えない)。
  - **表示後に property が付く経路 (R1・R2 の P2)**: メインの窓は、listener の登録時の再生で初回の表示より前に install される
    (R1 で確認)。全画面・F12 の別窓などの子の窓は、表示できる状態で作られ、surface の初期化を経てから install されるので、
    表示から property が付くまでの間がある (時間の上限は無い)。この間は、窓に Relaunch の情報が無く (ピン留めすると core を
    指す可能性がある)、property を付けた時点でタスクバーへ更新の通知が行く (同じ ID なので組み替わりは起きない見込みだが、未確認)。
    - **採用の条件** (依頼 B で確かめる): (1) メインの窓だけのときにピン留めしてできた `.lnk` の対象が launcher、引数なし、
      ID が §4.4 の値、IconLocation が `<launcher>,-<ID>` であること。(2) 全画面・F12 の別窓を開いたとき・閉じたときに、
      タスクバーのボタンが増えたり消えたり、アイコンが一瞬変わったりしないこと。(3) 別窓が前面のときにピン留めしても (1) と同じ
      `.lnk` になること。
    - 条件を満たさなければ、子の窓を表示しない状態で作り、install の後に表示する構造 (vendor の eframe の viewport 作成の変更) に
      切り替える。その場合は別の設計として独立レビューを受け、detached のルールの合意を取り直す。表示後の遅延・再設定・
      追加の repaint では塞がない。
    - 子の窓に property を付けない案 (メインの窓だけに付ける) は、メインの窓が隠れている (トレイ常駐中に別窓だけ出ている等) ときに
      ピン留めされる窓が子になり得るので採らない。
- 引数の無いピンの起動は、launcher → core の通常の起動 (単一インスタンスの扱いを含む) になる。

### 4.6 状態の組み合わせを減らす検討 (CLAUDE.md 2026-09-28)

- **次回起動から反映を採る** (第 1 版の「すぐ反映」から変更)。すぐ反映するには、窓のアイコンの書き手を eframe から
  取り上げて全窓へ送り直すか (R1 の P1: eframe が起動時に上書きする、子の窓は表示後に届く)、全 viewport の builder に
  毎フレームアイコンを渡す必要があり、トレイへの送信の待ち (R1 の P2-5)、取り込みの OK/Cancel、MCP からの変更が絡む。
  色はめったに変えない設定なので、再起動を求める代わりに、これらの経路と状態をすべて無くす。
- 書き手は今のまま (eframe の経路、トレイの作成時)。mIV 側の新しい書き手はシェルの property だけで、それも起動時に決めた
  値を窓の寿命に合わせて付け外しするだけ。
- 色ごとの `.ico` をデータフォルダへ書き出す案は採らない (§4.2)。
- ピンク以外を選んだときだけ ID を付ける案は、設定で窓のまとまり方が変わる組み合わせを作るので採らない。

### 4.7 インストーラ版のショートカット — ID だけ付ける (§1.1262、2026-12-24 利用者決定)

スタートメニュー・デスクトップの起動用ショートカットに、既定のピンクの AppUserModelID
(`MikageSawatari.mImageViewer`) を付ける。アンインストール用には付けない。アイコンの絵は書き換えない。

- 絵を書き換えない理由: インストーラは管理者権限で全利用者の場所 (`{group}`・`{autodesktop}`) に作る。
  利用者ごとの設定で書き換えるには昇格が要り、ほかの利用者の見え方も変わる。更新のたびに作り直されるので戻る。
  単体 exe 版・ポータブル版にはこのショートカットは無い。
- 以前は ID も見送った: 起動中の窓からピン留めすると、Windows が窓の Relaunch の property より、同じ ID の
  ピンクのショートカットを優先し、色付きのピンがピンクになる恐れがあった。依頼 B では Windows 自身の
  `ImplicitAppShortcuts` が窓の property より優先された (§2.5)。当時は MS の推奨から外す製品上の選択だった。
- §1.1262 で変更: その後 §4.4 で色ごとに ID を分けたため、ピンクの ID のショートカットがピンクなのは食い違いにならない。
  ピンクでは、スタートメニュー・デスクトップからのピンも起動中のボタンとまとまる見込み。
- 残る制限 (見込み): 既にあるピンは外して留め直す必要がある。ピンク以外の色ではショートカットからのピンと
  起動中の mIV は別のボタンになるため、起動中の mIV のボタンからピン留めする。
- 今回の変更の実機は未確認。スタートメニュー・デスクトップからのピン、上書き更新、起動中の窓からのピン、色の変更を実機で調べる。

### 4.8 変わらないもの

exe のアイコン、インストーラ・アンインストールの一覧のアイコン、Store の掲載のアイコン、音響調整 (mIV Sound) の窓
(別プロセス、音符付きのアイコン)、ミュージックビデオのエディタ、mIV Remote の Web 画面のアイコン、製品サイトの配色。

## 5. まれな失敗

まれな失敗は割り切り (ログ + 通知)。`SetCurrentProcessExplicitAppUserModelID`・`SHGetPropertyStoreForWindow`・`SetValue` が
失敗したら、ログに残し、プロセスで 1 回だけ既存の通知の経路で「タスクバーのピン留め用の情報を設定できませんでした」と出す。
窓とトレイは表示を続ける。再試行・回復の状態は足さない。

## 6. detached viewer リワークとの関係

窓の割り当ての listener (viewport の native 経路) に触れるので、CLAUDE.md の「Detached viewer リワーク中のルール」に従う。
本件は窓ごとの症状への対処ではなく、全 viewport の割り当てと同じ寿命でシェルの property を持つ構造の追加である。
独立レビューでこの主張への合意を取り、`docs/detached-rework-plan.md` に触れた範囲を記録する。

- **合意の記録**: R2 (GPT-6.1 Sol / xhigh、2026-12-03) は「症状パッチではなく構造的な修正である」ことに同意した。理由は、
  property の所有期間を既存の native allocation の lease に結び付け、作り直し・閉じる・終了を同じ retire の経路へ揃えるため。
  窓の位置による探索・時間待ち・追加の repaint・detached だけの状態は増えない。ClaudeCode も同じ理由で同意する。
  対象範囲: `vendor/eframe/src/native_window_input.rs` の契約の文、`src/lib.rs` の listener の登録、`src/app_icon.rs` の install/retire。
  §4.5 の切り替え (子の窓を表示しない状態で作る) に進む場合は、この合意の対象外で、取り直す。
  依頼 B で §4.5 の条件を満たしたので、切り替えはしない (§2.5)。2026-12-04 の色ごとの ID (§4.4) は、property に入れる ID の値が
  起動時の色で変わるだけで、listener・lease・retire の経路と窓の作り方は変えない (合意の対象範囲は同じ。実装レビュー I2 で確かめる)。
listener の束ね方は入力の土台に触れるので、**共有の土台の変更**として本体 lib の全件と、key_input と複数窓のシナリオの
テストを流す (development-build-and-test.md)。

## 7. テスト

- `AppIconColor`: ID の対応表と出荷済み ID の一覧 (固定)、キー、既定 = pink、serde の往復、未知値 → pink (ほかの項目が残る)。
- 設定の書き出し: 分類表・`Stage1Value` の選択肢に入っていること、`all_settings_fields_are_classified` などの件数、書き出し →
  取り込みの往復。
- 起動時の色: `--settings-override` で色を変えたとき、`init_process` に渡る色がその値であること (lib.rs の順序)。
  色を変えた設定を保存しても、動いているプロセスの色・property は変わらないこと。
- `make_icon.py --check`: pink が今の `icon.ico`・`icon.png` と一致、全色がコミット済みと一致。
- app_icon: ID の規則 (launcher 有り → 固定、無し → パスのハッシュ。同じパスなら同じ値)、RelaunchCommand の引用符、
  RelaunchIconResource の形式、install で 4 つを**この順で**設定し retire で外すこと (差し替え可能な sink で数える。本物のシェルは
  触らない)。
- 束ねた listener: ROOT の再生、子の作成、作り直し、閉じる、終了、同じ HWND の再利用で、key_input の install/retire の順・結果が
  今と同じであること。成功・失敗の組み合わせごとに、返り値 (`Ok`/`Err` とその文)、retire の回数、ログ・通知の回数を検査する:
  両方成功 / app_icon の property だけ失敗 (lease は残り、retire で外す、通知はプロセスで 1 回) / key_input が失敗 (app_icon は
  その場で retire、`Err` は key_input の文のまま、key_input の報告は 1 回、束ねた側の報告は 0 回)。既存の key_input と複数窓の
  シナリオのテストを流す。
- トレイ: 色 A で起動 → 設定を B に保存 → トレイを OFF/ON しても A であること。
- 完成した exe の資源: release の core・launcher・ポータブル版の exe に ID 1 と全色の ID の icon group があることを
  `LoadLibraryExW(LOAD_LIBRARY_AS_IMAGE_RESOURCE)` で読んで確かめる検査を作り、`build-dist.ps1` の最後の PE の検査に足す。
- 環境設定 > 全般 の UI スナップショット (`tests/ui_snapshot.rs`) を追加・更新する。

## 8. 文書の更新

- `htdocs/mimageviewer/manual/settings.html` (全般) に項目と注意書き。FAQ に「ピン留めの色が変わらない」を足すかは実機確認の後で決める。
- `docs/spec.md` (設定の一覧)、`docs/architecture-overview.md` のモジュールマップに `app_icon`、`docs/detached-rework-plan.md` に §6 の記録。
- `docs/next-release-backlog.md` §1.970 の状態と、Store 版の前提の訂正。CHANGELOG は統括の取り込みのときに。

## 9. 実装の順序

1. `tools/make_icon.py` の拡張と ICO・PNG の生成・コミット (色の決定後)。
2. `AppIconColor`・設定・書き出しの分類・検索の索引・環境設定の UI。
3. build.rs と launcher の build.rs への埋め込み、完成した exe の資源の検査。
4. `app_icon` (`init_process`、プロセスの ID、窓の property の install/retire) と束ねた listener、`load_icon` とトレイの置き換え。
5. テスト・文書。実機確認用は `build-dev.ps1` ではなく、launcher を含む `build-release.ps1` (資源と RelaunchCommand が launcher に
   依存するため。development-build-and-test-native.md)。

## 10. 実機確認 (サブ PC への依頼)

- **依頼 A (今すぐできる、実装の前)**: 共有メモ `icon-color-970\subpc-brief-970-A.md`。v5.12.0 のインストーラ版で、
  起動中の窓からのピンと、スタートメニューからのピンが何を指し、起動中の窓と同じボタンになるかを記録する。
- **依頼 B (実装の後、release の launcher と core で)**: §4.5 の採用の条件 (1)〜(3) を最初に確かめる (見える色だけでなく、できた
  `.lnk` の対象・引数・ID・IconLocation を記録する)。続けて、色を変えて再起動したときの窓・全画面・F12 の別窓・Alt+Tab・タスクバー・
  トレイ、別窓の初回の表示と作り直し、ピン留め → 色の変更 → 再起動でピンが変わらないこと・ピン留めし直しで変わること、
  版を上げたインストーラの後もピンから起動できること、ポータブル版のピン、混在 DPI のモニター間の移動、mIV Sound が独立した
  ボタンのままであること、ファイルを開くダイアログを使った後のジャンプリスト。結果は §2.5。
- **依頼 C (色ごとの ID の実装の後)**: 共有メモ `icon-color-970\subpc-brief-970-C.md`。ピン留め → 色を変えて再起動すると別のボタンになる →
  前の色のピンを外して付け直すと新しい色のピンになる → 前に使った色へ戻すとその色のピンになる、と `.lnk` の中身を確かめる。
- **確かめないまま残るもの**: Store 版からインストールした mIV のピン留め。依頼 A〜C のどれでも確かめていない (Store 版はインストーラ版と
  同じ setup.exe の掲載なので、インストーラ版と同じになる見込み。未確認)。ほかに、版を上げたインストーラの後のピン、混在 DPI、ポータブル版の zip そのもの。

## 11. 利用者への確認事項

- U1: 採用する色 (§3) — **決定: 7 色 (2026-12-03)**。
- U2: プロセスに AppUserModelID を付ける (§4.4)。リリース済みの挙動が変わる (今までのピンが新しい版の窓と別のボタンになる見込み、
  ジャンプリストの最近使ったものが一度空になる見込み) ので、**実装の前に統括経由で利用者に相談する** (統括の指示 2026-12-03)。
  依頼 A の結果があれば添える。付けない場合、ピンの色は実現できない (ピンは今と同じく exe のピンク)。
  **決定: 付ける** (利用者 2026-12-03、統括経由。利用者の言葉「色を付けたいので、アプリのIDをつける形でお願いします」。
  付けた場合の影響を伝えたうえでの判断)。更新後の初回の「重要な変更点」(`version_highlights` の `must_read`) と更新履歴に、
  ピン留めし直しが要ることを書く (文案は共有メモ `icon-color-970\release-notes-draft-970.md`、`TABLE` への追記は統括の公開作業)。
  **変更: 色ごとに ID を分ける** (利用者 2026-12-04、統括経由。利用者の言葉「案 1 (色ごとに ID)」)。依頼 B で、ID が色をまたいで同じだと
  一度ピン留めした人のタスクバーの色が変わらないことが分かったため (§2.5)。ピンクは基本の ID のまま、ほかの色は後ろに色名 (§4.4)。
  影響 (色を変えた人は付け直すまでボタンが 2 つ、ジャンプリストが色ごと) を伝えたうえでの判断。
- U3: 色は次回の起動から変わる (§4.6) — **決定: 推奨のまま (2026-12-03)**。
- U4: スタートメニュー・デスクトップのショートカットは変えない (§4.7) — **決定: 推奨のまま (2026-12-03)**。
  §1.1262 で変更 (2026-12-24 利用者決定): 絵は変えず、起動用の 2 つにピンクの ID だけ付ける (§4.7、実機は未確認)。

## 12. レビュー記録

### R1 (2026-12-03、GPT-6.1 Sol / xhigh、第 1 版 d1a8f7db6)

| 指摘 | 対応 |
| --- | --- |
| P1 メインの `with_icon` を外すと eframe が既定のアイコンで上書きする | 採用。書き手を今の eframe の経路のままにし、mIV から `WM_SETICON` を送らない (§4.3) |
| P2 子の窓は表示後に listener へ届く、listener の契約は入力に限る | ID をプロセスで先に決めて組み替わりを無くす (§4.4)。property は表示後でもよいことを明記し、契約の文を広げる (§4.5) |
| P2 窓だけの ID は共通ダイアログ・ショートカットに影響、プロセスの ID を再評価 | 採用。プロセスの ID にした (§4.4)。ショートカットへの ID は付けない理由を §4.7 に分けて書いた。依頼 A にスタートメニューからのピンを足した |
| P2 property の順序 (ID を最後) | 採用 (§4.5 の表、§7) |
| P2 トレイの送信が UI を待たせ得る | 次回起動から反映にして、実行中の送信を無くした (§4.3・§4.6) |
| P2 検証の範囲 (release の資源、listener の寿命、起動時の初期化、サブ PC の項目) | 採用 (§6・§7・§9・§10) |
| P3 外した色の資源も残す | 採用 (§4.2) |
| P3 まれな失敗に通知 | 採用 (§5) |
| 文書: spec.md・検索の索引・`Stage1Value` | 採用 (§4.1・§8) |

### R2 (2026-12-03、同じセッション、第 2 版 f93e42d0a) — 判定: 要修正 (P1 なし)

| 指摘 | 対応 |
| --- | --- |
| P2 表示後の property 設定の影響を「色だけ・ちらつき無し」と断言できない | 断言を撤回し未確認にした。採用の条件と、満たさないときの切り替え先 (表示しない状態で作る構造) を §4.5 に書き、依頼 B で `.lnk` の中身まで確かめる |
| P2 束ねた listener の失敗時の返し方・報告 | §4.5 に決まりを書いた (key_input 失敗時は app_icon をその場で retire して同じ `Err`。報告の重複なし)。§7 に組み合わせごとの検査 |
| 初期化の置き場所、`--test-script` を除外しない、差し替え可能な形 | §4.3 に追記 |
| トレイの回帰 (色 A で起動 → B を保存 → トレイ OFF/ON でも A) | §7 に追記 |
| detached のルール: 構造的な修正であることに同意 | §6 に合意と対象範囲を記録 |
| ショートカットに ID を付けないことは MS の推奨から外す製品上の選択 | §4.7 のとおり。U2・依頼 A の結果で利用者の判断をもらう |

### 実装レビュー I1 (2026-12-04、GPT-6.1 Sol / xhigh、実装者とは別のセッション、対象 e4de31ea3..c5b4d0d63) — 判定: ACCEPT with fixes (P1 なし)

- P2: 新しいスナップショット 2 件の基準 PNG が未収録 → 設計担当が生成・目視して収録 (7ef1d5fd6)。
- §6 の detached の規則: 「症状パッチではなく構造的な変更である」ことに同意 (property の寿命を既存の native allocation の lease に結び付け、
  作り直し・閉じる・終了で共通の retire を使う。detached 専用の状態・HWND の探索・待機・再試行・追加の repaint は増えていない)。
  子の窓の表示後に property が付く間の §4.5 の採用条件は実機で未確認 (依頼 B)。
- テスト (設計担当が共有の実行枠で実行): 関連の lib 797 件・統合 (スナップショット 2 件・settings_integration) 成功。本体 lib 全件は
  22,995 件中 3 件失敗。うち 1 件 (ai::runtime::directml の route テスト) は master の 9230201b1 で直った既知の食い違いで、このブランチの
  分岐点より後の修正 (今回と無関係)。2 件は全体設定に項目が増えてチェック欄がテストの画面の外へ出たもので、クリック前に見える位置へ
  移す形でテストを直した (bc6221afc)。環境設定とアイコンの色のテスト 322 件は直した後に成功。

### 実装レビュー I2 (2026-12-04、GPT-6.1 Sol / xhigh、実装者とは別の新しいセッション、対象 2cd4e681c..81d8f37c2、色ごとの ID) — 判定: ACCEPT with fixes (P1 なし)

- P2: 説明文を変えたのにスナップショットの基準 PNG 2 枚が古い文言のまま → 設計担当が作り直して目視し、通常の比較を通して収録 (ee93fd17f、Codex P2 対応)。
- §6 の detached の規則: 今回は起動時に作る ID の値だけの変更で、listener・lease・retire と窓の作成・表示・作り直しの経路は変わらないので、
  I1 の「症状パッチではなく構造的な変更」という合意の範囲に収まることに同意。
- 問題なしとされた点: ID の規則 (ピンクは今の ID、ほかは固定の色名、ポータブルは `.P<8 桁>` の後)、ID と絵が起動時の同じ色から 1 回だけ作られ
  トレイ・子の窓で設定を読み直さないこと、ID の形式 (最大 46 文字、空白なし)、文言、テスト (全 14 通りの固定値・重複なし・process と窓の一致)、§2.5 の観測者の記録。
- テスト (設計担当が共有の実行枠で実行): 関連の lib 411 件 (アイコン・環境設定・設定の書き出し・トレイ)、統合 7 件 (スナップショット 2 件・settings_integration) 成功。
  変更は `src/app_icon.rs`・`app_icon_palette.rs` と説明文に閉じ、共有の土台に触れないので、本体 lib 全件は流していない (テストの段階分け)。
