# §1.970 アプリのアイコンの色を選べるようにする — 設計

- 状態: 設計 (2026-12-03、ブランチ `claude/app-icon-color-970`)。色は利用者の選択待ち。独立レビュー前。
- 担当: 設計 = ClaudeCode Opus 5.5、実装 = Codex GPT-6.1 Sol / high、独立レビュー = 別の GPT-6.1 Sol / xhigh。
- 出どころの書き方: 「コード」= この repo のコードを読んだもの、「MS 文書」= Microsoft Learn の該当ページ、
  「未確認」= 実機で誰も見ていないもの。**エージェントは製品を起動していないので、実行時の見え方はすべて未確認**。

## 1. 目的と範囲

アイコンの「mIV」の文字・影・角丸はそのままに、背景のグラデーションの 2 色だけを、7 色ほどから選べるようにする。
既定は今のピンクのまま。

対象:

| 場所 | 変える | 方法 (§4) |
| --- | --- | --- |
| mIV の窓 (メイン・全画面・F12 の別窓など、core の窓すべて) のタイトルバー・Alt+Tab・ピン留めしていないタスクバーのボタン | 変える | 窓ごとに `WM_SETICON` |
| 通知領域 (トレイ) の常駐アイコン | 変える | tray-icon の `set_icon` |
| 起動中の窓から「タスクバーにピン留めする」で作るピン | **ピン留めした時点の色**になる | 窓の `System.AppUserModel.Relaunch*` |
| スタートメニュー・デスクトップのショートカット (インストーラが作るもの) | 変えない (§4.7) | — |
| exe そのもののアイコン (エクスプローラーで見える) | 変えない | ビルド時に埋め込み、署名後に書き換えない |
| 音響調整 (mIV Sound) の窓・ミュージックビデオのエディタ・mIV Remote の Web 画面 | 変えない | 別の実行体・別の画面。範囲外 |

## 2. 前提の確認 (着手時に分かったこと)

### 2.1 今のアイコン (コード)

- 絵の正本は `tools/make_icon.py` (Pillow で 256/128/64/48/32/16 px を描き `assets/icon.ico` へ保存)。
  背景は左上 `#ff60c0` → 右下 `#d63384` の斜めグラデーション、角丸、白い「mIV」(Arial Bold、大きさの 40%)、
  48 px 以上だけ黒 alpha 70 の影。**今の `assets/icon.ico` の全フレームと `assets/icon.png` は、このスクリプトの出力と
  画素単位で一致する** (2026-12-03、ClaudeCode が比較)。したがって色違いは同じスクリプトの 2 色を変えるだけで作れる。
- 窓のアイコン: `src/lib.rs` の `load_icon()` が `assets/icon.png` (256 px) を RGBA にして、メインの viewport の
  `ViewportBuilder::with_icon` に渡す。**F12 の別窓・全画面の窓などほかの viewport はアイコンを指定していない**
  (`ViewportBuilder::default()` の 13 か所)。
- トレイ: `src/tray.rs` の `load_embedded_icon_rgba()` が同じ PNG を RGBA にして `TrayIconBuilder::with_icon` に渡す。
  トレイは専用スレッドで動き、`TrayCommand` のチャネルで操作する (`set_tooltip` が先例)。
- exe のアイコン: core は `build.rs`、launcher は `crates/launcher/build.rs` が winresource で `assets/icon.ico` を埋め込む。

### 2.2 配布形態と、窓を持つプロセス (コード)

| 形態 | 利用者が起動する exe | 窓を持つプロセス |
| --- | --- | --- |
| インストーラ版 | `Program Files\mImageViewer\mimageviewer.exe` (launcher) | `%APPDATA%\mimageviewer\runtime\<版>\mimageviewer-core.exe` |
| 単体 exe 版 | 置いた場所の `mimageviewer.exe` (launcher) | 同上 |
| ポータブル版 | フォルダの `mimageviewer.exe` (= core 本体、portable feature) | 同じ exe |
| Microsoft Store 版 | **インストーラ版と同じ `mImageViewer_setup.exe` を EXE として掲載** (MSIX ではない。release-checklist 手順 19) | インストーラ版と同じ |

- launcher は core に `MIV_LAUNCHER_EXE_PATH` で自分の場所を渡す。`explorer_integration::app_executable_path()` が
  「launcher があればそれ、無ければ自分」を返す (SendTo の登録と同じ解決)。
- 古い版の `runtime\<版>\` は、起動後に `src/runtime_cleanup.rs` が消す。

**バックログの前提の訂正**: §1.970 には「Microsoft Store 版のスタート・ピン留めのアイコンはパッケージの定義で固定」と
あるが、Store 版は MSIX ではなくインストーラ版と同じものなので、**Store 版もインストーラ版と同じに扱える**
(環境設定に Store 版だけの注意書きは要らない)。

### 2.3 ピン留めの仕組み (MS 文書)

- `System.AppUserModel.RelaunchCommand`・`RelaunchDisplayNameResource`・`RelaunchIconResource` は、
  **窓に明示の `System.AppUserModel.ID` (AppUserModelID) が設定されているときだけ使われる**。無ければ無視され、
  窓は持ち主のプロセスの一部としてまとめられ、ピン留めされる。
- `RelaunchCommand` と `RelaunchDisplayNameResource` は必ず組で設定する (片方だけだと両方使われない)。
  `RelaunchIconResource` は任意 (無ければ RelaunchCommand の対象のアイコン)。
- `RelaunchIconResource` の形式は `"<path>,-<resource id>"` (`-` が必須、`@` を付けない)、または `.ico` を
  `"<path>,0"`。
- 窓の property は、窓を閉じる前に `VT_EMPTY` を設定して外す (外さないと資源が返らない)。`SetValue` で即座に
  反映され `Commit` は不要。
- ピン留め後に property を変えたとき既存のピンが変わるか、ピンのアイコンのキャッシュについては文書に記述が無い
  (§1.970 の「ピン留め後に色を変えてもピン留め済みのボタンは変わらない」は統括の理解。未確認)。

### 2.4 今のピン留めの不具合の疑い (コードからの推定、未確認)

明示の AppUserModelID が無いので、起動中の mIV の窓を「タスクバーにピン留めする」と、Windows は窓の持ち主の
exe、つまり `runtime\<版>\mimageviewer-core.exe` をピン留めすると考えられる (スタートメニューのショートカットは
launcher を指していて対応しない)。すると:

- 更新で `runtime\<旧版>\` が消えると、そのピンは壊れる (起動できない、またはアイコンが消える) 見込み。
- ピンから起動すると launcher を通らず core を直接起動する。

本設計で窓に AppUserModelID と RelaunchCommand (launcher の場所) を設定すると、ピンは launcher を指し、
更新で壊れなくなる見込み。**今の挙動は実機で確かめてから扱いを決める** (§10 の依頼 A)。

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
- 採用する色は利用者が決める (U1)。

### 3.1 アイコンの作り方

- `tools/make_icon.py` を、色の表を持つ形に広げる。`pink` の出力は今の `assets/icon.ico` と**バイト単位で同じ**であること
  を `--check` で検査する (Pillow の版で変わったら検査が止まる)。
- 色違いは `assets/app-icons/miv-<キー>.ico` に保存し、コミットする。フレームの大きさは今の `icon.ico` と同じ
  (256/128/64/48/32/16)。描き方も同じなので、色以外の違いは出ない。
- `--check` は全色の ICO を作り直して、コミット済みのものと一致するかを見る (`scripts/generate-effetune-icon.py`
  の `--check` と同じ考え方)。build.rs の `rerun-if-changed` に足す。

## 4. 設計

### 4.1 設定

- `Settings` に `app_icon_color: AppIconColor` を足す。`#[serde(default)]`、既定は `Pink`。
- 未知の値 (後の版で足した色を古い版で読む、など) は、**ほかの設定を巻き込まずに既定のピンクとして読む**
  (今の設定の読み込みで enum の未知値がどう扱われるかを実装者が確かめ、必要なら `deserialize_with` を足す)。
- 新しい項目で、リリース済みのデータの意味は変えないので、移行は要らない (serde の既定値で足りる)。
- 置き場所: 環境設定 > 全般 の「テーマ」「文字のコントラスト」の後に「アプリのアイコンの色」。
  色ごとの見本 (32 px 程度) を並べて 1 つ選ぶ。見本の絵は §3.1 の ICO と同じ絵から作り、別の絵を持たない。
- 説明文 (案。実機確認の後で確定):
  - 「mIV の窓・タスクバー・通知領域のアイコンの色を変えます。」
  - 「タスクバーにピン留めしたボタンは、ピン留めしたときの色のままです。色を変えたら、mIV を起動した状態で
    タスクバーのボタンを右クリックし、ピン留めを外してから、もう一度ピン留めしてください。」
  - 「スタートメニュー・デスクトップのショートカットと、エクスプローラーで見える mimageviewer.exe のアイコンは
    変わりません。」
- 設定の書き出し: **書き出しの対象にする** (`ui_theme` と同じ扱いの好みの設定。PC ごとの事情に依存しない)。
  `settings_transfer.rs` の分類表に足し、`all_settings_fields_are_classified` の件数を 1 つずつ増やす
  (全体 +1、書き出し +1)。並行のブランチも件数を変えているので、取り込みの順で数え直す。
- MCP の `set_settings` と設定の取り込みは、環境設定の OK と同じ `apply_preferences_dialog` を通る (コード:
  `src/app/agent_settings.rs`)。反映の入口はここ 1 か所にする (§4.4)。

### 4.2 exe への埋め込み

- core (`build.rs`) と launcher (`crates/launcher/build.rs`) の両方に、色違いの ICO を
  `set_icon_with_id(path, "<ID>")` で**追加で**埋め込む。今の主アイコン (`assets/icon.ico`、ID 1) は変えない。
  exe のアイコン (エクスプローラーでの見え方) は今のまま。
- ID は固定: `pink` = 1 (今の主アイコンをそのまま使う)、それ以外は 2001 から表の順に割り当て、
  **一度出荷した ID は変えない・再利用しない** (ピンが `"<launcher>,-2003"` のように ID で覚えるため)。
  色を後で外しても ID は欠番にする。ID と色の対応表は `AppIconColor` の 1 か所に書き、テストで固定する。
- Windows は数値の ID が最も小さいアイコンを exe のアイコンにする (winresource の説明)。色違いは 2001 以降なので、
  exe のアイコンは ID 1 の今のピンクのまま。build.rs で主アイコンを最初に・最小の ID で足す順を保つ。
- **署名との関係**: 追加の資源はビルド時に入り、署名はその後なので、今の署名の手順は変わらない。
  起動中・インストール後に exe を書き換えることはしない (統括の指示「exe に埋め込んだアイコンは署名の都合で変えない」は、
  主アイコンを変えない・exe を後から書き換えない、の意味と解した。違えば指摘してほしい)。
- ファイルを書き出さない: ピンのアイコンを `%APPDATA%` などへ書いた `.ico` で指す案もあるが、書き出しの非同期・
  失敗・データフォルダの削除でピンが壊れる、を抱えるので採らない。exe の資源なら I/O が無く、更新後も同じ場所・同じ ID で読める。

### 4.3 窓のアイコンとシェルの情報の持ち主

新しいモジュール `src/app_icon.rs` (Windows 専用部分は `cfg(windows)`) を、窓のアイコンとシェルの情報の**唯一の持ち主**にする。

- 窓の一覧: vendor の eframe には、native の窓が作られたとき・作り直す/閉じる前に同期で呼ばれる
  `NativeWindowInputListener` がある (`vendor/eframe/src/native_window_input.rs`。`Viewport` の Drop で
  `retire()` が窓の破棄より先に走る)。今は `key_input::NativeKeyInputListener` だけが登録されている (登録口は 1 つ)。
  - `src/lib.rs` で、`key_input` の listener と `app_icon` の listener を束ねる小さな listener を登録する。
    install は key_input → app_icon の順、retire は逆順。**key_input の install の成否や挙動は変えない**
    (app_icon の失敗は key_input に影響させず、ログだけ)。vendor の eframe は変えない。
  - app_icon の install: その HWND を一覧に登録し、今の色のアイコンを `WM_SETICON` (ICON_BIG / ICON_SMALL) で設定し、
    §4.5 の property を設定する。retire: property を `VT_EMPTY` で外し、一覧から外す。
- アイコンの HICON: `LoadImageW(core の module, MAKEINTRESOURCE(ID), IMAGE_ICON, cx, cy, 0)` で、
  ICON_BIG は `GetSystemMetricsForDpi(SM_CXICON, 窓の DPI)`、ICON_SMALL は `SM_CXSMICON` の大きさで読む。
  (色, 大きさ) ごとに 1 つ作ってプロセス終了まで持つ (色 7 × 大きさ数個で上限がある)。DPI が変わっても作り直さない
  (Windows の拡大縮小に任せる。今の 256 px の縮小と同程度)。
- メインの viewport の `with_icon(load_icon())` は外し、窓のアイコンの書き手を app_icon の 1 つにする。
  listener は登録時に既存の窓へも install が再生される (`set_native_window_input_listener` の replay)。
  **確かめること**: メインの窓が見える前に install が走るか (走らないと、ピンク以外を選んだ人に起動直後だけ
  ピンクが見える)。実装者がコードで確かめ、見える場合は報告する (遅延や再設定で塞がない)。
- 実行中の色の変更: `apply_preferences_dialog` で `app_icon_color` が変わったとき、UI スレッドで
  `app_icon::set_color(color)` を呼ぶ。一覧の全 HWND に `WM_SETICON` と `RelaunchIconResource` を設定し直し、
  トレイへ `TrayCommand::SetIcon` を送る。資源から読むだけで I/O は無く、非同期にしない。
  新しく作られる窓は、install のときに今の色を読む。

**既定のピンクでも見え方が少し変わる**: 今の窓とトレイは 256 px の絵を Windows が縮小して使っている。本設計では
exe のアイコンと同じ 16/32 px 用の絵を使う (エクスプローラーやピンで見えている絵と同じ)。小さい大きさの線の太さが
わずかに変わり得る (U3)。

### 4.4 トレイ

- `TrayCommand::SetIcon(AppIconColor)` を足し、トレイのスレッドで `tray_icon::Icon::from_resource(ID, Some((cx, cy)))`
  (`SM_CXSMICON`) を作って `set_icon` する。起動時の `with_icon` も同じ関数で今の色から作る。
- `load_embedded_icon_rgba()` の呼び出し元を実装者が洗い、ほかに使っていなければ外す。

### 4.5 ピン留め (AppUserModelID と Relaunch の property)

窓の install のとき、`SHGetPropertyStoreForWindow` で次を設定する (MS 文書どおり ID を含む 4 つ。
`PreventPinning` は使わない)。

| property | 値 |
| --- | --- |
| `System.AppUserModel.ID` | 下の規則 |
| `System.AppUserModel.RelaunchCommand` | `"<app_executable_path()>"` (引用符付き、引数なし) |
| `System.AppUserModel.RelaunchDisplayNameResource` | `mImageViewer` (文字列。MUI 資源は持っていない) |
| `System.AppUserModel.RelaunchIconResource` | `<app_executable_path()>,-<ID>` (pink は `,-1`) |

- AppUserModelID の規則 (決定的。実行時の状態で変えない):
  - launcher から起動された (`MIV_LAUNCHER_EXE_PATH` がある) → 固定の `MikageSawatari.mImageViewer`。
    インストーラ版・Store 版・単体 exe 版は同じ ID になり、どこにある launcher から起動しても同じボタンにまとまる。
  - それ以外 (ポータブル版、開発中に core を直接起動) → `MikageSawatari.mImageViewer.P<exe の正規化したパスの
    ハッシュ 8 桁>`。別の場所のポータブル版や開発用のビルドが、インストール版のピンへ混ざらないようにする。
- 明示の ID を付けると、ピンはこの 4 つの property から作られる見込み。ピンは launcher (ポータブル版は自分) を指し、
  アイコンはピン留めした時点の色の資源を指す。
- 引数: RelaunchCommand に、起動時の引数 (開いたファイル・`--data-dir` など) は付けない。ピンは「mIV を起動する」だけ。
- core の窓はすべて同じ ID にする (今もすべて同じ core の exe なので 1 つのボタンにまとまっている。まとまり方は変えない)。
  プロセス全体の ID (`SetCurrentProcessExplicitAppUserModelID`) は設定しない (通知・ジャンプリストなど影響の範囲を広げない)。
- **今の利用者への影響** (U2): 明示の ID の無い今までのピン (§2.4 の `runtime\<版>\` の core を指すもの) は、
  新しい版の窓と別のボタンになる見込み。§2.4 のとおり今までのピンは更新のたびに壊れている疑いがあるので、
  失うものは小さいと見ているが、実機で確かめてから決める。新しい版でピン留めし直せば直る。
  スタートメニューからピン留めしたもの (launcher のショートカット) は、今も起動中の窓と別のボタンで、変わらない見込み。

### 4.6 状態の組み合わせを減らす検討 (CLAUDE.md 2026-09-28)

- 「次回起動時に反映」にする案: 実行中の変更の経路 (全窓への再設定・トレイへの送信) は無くなるが、新しく作る窓のために
  install で今の色を読む処理はどのみち要る。実行中の変更は資源から読み直して設定するだけで非同期も I/O も無く、
  入口も `apply_preferences_dialog` の 1 か所なので、**すぐ反映**を採る。
- 色ごとの `.ico` をデータフォルダへ書き出す案は、書き出しの完了待ち・失敗・削除を抱えるので採らない (§4.2)。
- 窓のアイコンの書き手は app_icon の 1 つ (メインの `with_icon` を外す)。窓の一覧は eframe の割り当ての寿命に従い、
  自前で窓の開閉を追わない。
- ピンク以外を選んだときだけ AppUserModelID を付ける案は、設定で窓のまとまり方が変わる組み合わせを作るので採らない。
  ID と Relaunch の property は色に関係なく常に付ける。

### 4.7 インストーラ版のショートカット — やらない

スタートメニュー・デスクトップのショートカットのアイコンを、選んだ色へ書き換えることはしない。

- インストーラは管理者権限で、全利用者の場所 (`{group}`・`{autodesktop}`) にショートカットを作る。利用者ごとの設定で
  全利用者のショートカットを書き換えるには昇格が要り、ほかの利用者の見え方も変わる。
- 更新のたびにインストーラが作り直すので、書き換えても次の更新で戻る。
- 単体 exe 版・ポータブル版にはショートカットが無く、形態で挙動が分かれる。
- ショートカットへ AppUserModelID を付けて、スタートメニューからのピンと起動中の窓を 1 つのボタンにまとめる改善は、
  ピンの色と別の話なので本件では行わない (必要なら別のバックログにする)。

### 4.8 変わらないもの

exe のアイコン、インストーラ・アンインストールの一覧のアイコン、Store の掲載のアイコン、音響調整 (mIV Sound) の窓
(別プロセス、音符付きのアイコン)、ミュージックビデオのエディタ、mIV Remote の Web 画面のアイコン、製品サイトの配色。

## 5. まれな失敗

まれな失敗は割り切り (ログ + 次の操作で設定し直し)。`LoadImageW`・`SHGetPropertyStoreForWindow`・`SetValue`・
トレイの `set_icon` が失敗したら、ログに残して、その窓・トレイは前のアイコンのまま続ける。再試行はしない。

## 6. detached viewer リワークとの関係

窓の割り当ての listener (viewport の native 経路) に触れるので、CLAUDE.md の「Detached viewer リワーク中のルール」に従う。
本件は窓ごとの症状への対処ではなく、全 viewport の割り当てと同じ寿命でアイコンとシェルの情報を持つ構造の追加である。
レビューでこの主張への合意を取り、`docs/detached-rework-plan.md` に触れた範囲を記録する。

## 7. テスト

- `AppIconColor`: ID の対応表 (固定)、キー、既定 = pink、serde の往復と未知値 → pink (ほかの項目が残ること)。
- 設定の書き出し: 分類表に入っていること、`all_settings_fields_are_classified` の件数、書き出し → 取り込みの往復。
- `apply_preferences_dialog`: 色が変わったときだけ app_icon へ 1 回通知する (handler-level。シェルへの書き込みは
  差し替え可能な sink で数える)。MCP の `set_settings` からも同じく通知されること。
- app_icon: AppUserModelID の規則 (launcher 有り → 固定、無し → パスのハッシュ。同じパスなら同じ値)、
  RelaunchCommand の引用符、RelaunchIconResource の形式、install で 4 つを設定し retire で 4 つを外すこと、
  束ねた listener で key_input の install/retire の順と結果が変わらないこと。いずれも差し替えの sink で検査し、
  本物のシェルや窓は触らない。
- `tools/make_icon.py --check`: pink が今の `icon.ico` と一致、全色がコミット済みと一致。
- 環境設定 > 全般 の UI スナップショット (`tests/ui_snapshot.rs`) を追加・更新する。
- 関連テストだけを流す (CLAUDE.md のテストの段階分け)。`src/lib.rs` の listener 登録は App 全体の共有の土台では
  ないが、key_input の入力経路に触れるので、key_input の既存テスト一式を流す。

## 8. 文書の更新

- `htdocs/mimageviewer/manual/settings.html` (全般) に項目と注意書き。FAQ に「ピン留めの色が変わらない」を足すかは
  実機確認の後で決める。
- `docs/architecture-overview.md` のモジュールマップに `app_icon`。`docs/detached-rework-plan.md` に §6 の記録。
- `docs/next-release-backlog.md` §1.970 の状態と、Store 版の前提の訂正。CHANGELOG は統括の取り込みのときに。

## 9. 実装の順序

1. `tools/make_icon.py` の拡張と ICO の生成・コミット (色の決定後)。
2. `AppIconColor`・設定・書き出しの分類・環境設定の UI。
3. build.rs と launcher の build.rs への埋め込み。
4. `app_icon` (HICON の持ち方、property、install/retire、set_color) と束ねた listener、メインの `with_icon` を外す。
5. トレイ。
6. テスト・文書・`build-dev.ps1`。

## 10. 実機確認 (サブ PC への依頼)

依頼文は共有メモ `icon-color-970\subpc-brief-970.md`。

- **依頼 A (今すぐできる、実装の前)**: v5.12.0 のインストーラ版で、起動中の窓からタスクバーにピン留めし、
  `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\` にできたショートカットの
  対象と AppUserModelID を記録する。§2.4 の推定 (core を指す) を確かめる。
- **依頼 B (実装の後)**: 色を変えたときの窓・Alt+Tab・タスクバー・トレイ、ピン留め → 再起動 → 色の変更 →
  ピンが変わらないこと、ピン留めし直しで変わること、更新 (版を上げたインストーラ) の後もピンから起動できること、
  ポータブル版のピン、DPI 150% での見え方。

## 11. 利用者への確認事項

- U1: 採用する色 (§3)。
- U2: 窓に明示の AppUserModelID を付ける (§4.5)。今までに起動中の窓からピン留めしたものは、新しい版でピン留めし直す
  必要がある見込み (依頼 A の結果を添えて聞く)。
- U3: 既定のピンクのままでも、窓とトレイの小さいアイコンが exe と同じ小さい大きさ用の絵になる (§4.3)。
- U4: スタートメニュー・デスクトップのショートカットは変えない (§4.7)。

## 12. レビュー記録

(独立レビューの結果をここに追記する)
