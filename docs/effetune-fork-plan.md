# 音響調整の派生版 (Mixwright の mIV 用別名ビルド) 計画

状態: **第 8 版 (2026-10-27)。§16 の試作結果を受けて移行の手順 (§5.2〜§5.5) を改めた。独立設計レビュー 8 回目で ACCEPT (§15.8)**。第 6 版は 2026-10-24 に ACCEPT (§15)。
F1 (派生版リポジトリ) は 2026-10-25 に完了 (`G:\home\miv-sound` の `miv` ブランチ `ba7f2aa`、独立レビュー ACCEPT、ctest 111/111。GitHub への公開は置き場の確認待ち)。
F2 の lockfile の試作で §5.2 の前提 (a) が文字どおりには成り立たなかった (§16)。利用者が手直し案 (§16.3 の 1・2) を選んだ (2026-10-27、§11)。
Coordinator は ClaudeCode。実装は Codex (GPT-6.1 Sol / high)、独立レビューは別の Sol / xhigh (AGENTS.md)。

## 0. 目的と利用者の決定

mIV は v4.3.0 から EffeTune Mixwright (VST3、MIT、作者 Frieve-A) を**無改変で同梱**し、音響調整として使っている。
これを、**mIV が自分でビルドする改変版を、別の名前で配る**形に変える。

利用者の決定 (2026-10-24):

- 理由は二つ。作者の負担を減らす (mIV の要望や問い合わせを作者へ持ち込まない)。mIV 独自の拡張 (歌詞など) を作者の対応を待たずに入れる。
  ビルドの手間が増えるのは構わない。
- **名称・クラス ID・保存先をすべて変える**。設定・プリセット・WebView の保存領域を APPDATA から mIV のデータフォルダへ移し、
  **ポータブル版でも音響調整を使えるようにする**。
- 利用者の目に入る「EffeTune」の語はなるべく消す。**著作権表示とクレジットは残す** (MIT の条件と礼儀)。
  コード内部の名前と通知 ID は変えない。
- マニュアルも作り直す (mIV で使えない機能を外し、名前を直す)。
- 作者には、方針を変えるときに一度だけ短く知らせる (2026-09-29 に了承を得たのは「無改変の同梱」だったため)。送るのは利用者。

作者の立場 (2026-09-17、利用者が共有): MIT に従えば改変・配布は自由で断りは不要。ただし「EffeTune」を冠した製品名は避けてほしい。

製品名は **mIV Sound** (2026-10-24 利用者決定、§11)。本書で `<NAME>` と書いたところは mIV Sound を指す。

## 1. 今の形で起きている問題 (コード読み。実機では未確認)

1. **DAW 用の Mixwright と保存先を共有する**。mIV のユーザー VST の一覧は `%COMMONPROGRAMFILES%\VST3` などを走査し、
   パスで区別する (`src/video/dsp/scanner.rs`)。DAW 用に Mixwright を入れた人は、それをユーザー VST にも追加でき、
   音響調整の同梱版と同時に動く。クラス ID が同じでも別プロセスなので、それ自体は衝突しない。しかし次を共有する。
   - Mixwright の設定・プリセット・SFZ の参照: `%APPDATA%\Frieve\EffeTunePlugin\{config.json, effetune_presets.json,
     effetune_plugin_presets.json, sfz-references.json}`。デスクトップ版の `%APPDATA%\effetune` があればプリセットはそちら
     (上流 `src/bridge/config_store.cpp:26-39`、`preset_store.cpp:40-66`、`plugin_processor.h:556`)。
   - WebView の保存領域 (Visualizer のプリセットと画像、Room EQ の測定、IR、UI の状態): CHOC の `getUserDataFolder`
     (`third_party/choc/choc/gui/choc_WebView.h:2052-2073`) が `%APPDATA%\<host exe 名>` に決める。ユーザー VST 用と
     音響調整用の host は同じ `mimageviewer-vst3-host.exe` (`src/video/dsp/extract.rs:115`、`src/video/dsp/mod.rs:1066`, `:1204`)。
   版が違えば (例: DAW 用が v0.15、同梱が v0.14) 互いのデータを正しく読めないおそれがあり、同時に書けば後から書いた方が勝つ。
2. **mIV の不具合が作者の製品のデータに及ぶ**。上の共有先は作者の DAW 用・デスクトップ版のデータでもある。
3. **ポータブル版で使えない**。上の保存先が APPDATA に固定されている (`SHGetFolderPath`) ため、ポータブル版では音響調整を
   無効にしている (`docs/effetune-integration-plan.md` §10.1)。
4. **上流 v0.15.0 の Counter が mIV では曲の位置にならない**。v0.15.0 の Visualizer Counter は ProcessContext の
   `projectTimeSamples` と `sampleRate`・`kPlaying` を表示に使う (上流 `plugin_processor.cpp:2610-2648`、
   `tools/build-ui-assets.mjs:374-389`)。mIV の host は処理サンプル数を入れ、常に kPlaying、シークで 0 に戻す
   (`crates/vst3-host/src/plugin_loader.cpp:1289-1303`, `:2408-2409`)。Counter は「最後のシークからの経過」になる。

## 2. 名前とクレジット

### 2.1 製品名 (利用者が選ぶ)

条件: 「EffeTune」「Mixwright」(どちらも作者の製品名) を含めない。mIV の機能名「音響調整」と結び付く。英数字で短い
(バンドル名・フォルダ名・WebView のフォルダ名になる)。

| 候補 | バンドル名 | 所感 |
| --- | --- | --- |
| **mIV Sound** (推奨) | `mIV Sound.vst3` | 短く、mIV の一部だと分かる。音響調整の英語表記にも使える |
| mIV Audio Studio | `mIV Audio Studio.vst3` | 機能の広さ (エフェクト・Visualizer) は伝わるが長い |
| mIV Sound Tuner | `mIV Sound Tuner.vst3` | 「調整」に近いが、Tune が EffeTune を連想させる |

画面上の日本語の呼び名は今どおり「音響調整」とし、プラグインの窓のタイトルや About には `<NAME>` を出す。

### 2.2 置き換える範囲

| 種類 | 場所 (調査で確認) | 方針 |
| --- | --- | --- |
| バンドル・DLL 名 | 上流 `CMakeLists.txt:44-52` の `EFFETUNE_PLUGIN_PACKAGE_NAME`、`src/plugin/CMakeLists.txt:20-22`, `:59` | `<NAME>` |
| 工場情報 (host に見える) | `src/plugin/factory.cpp:11-22` (vendor "Frieve"、URL、クラス名 "EffeTune Mixwright") | vendor = "mImageViewer"、URL = mIV のサイト、クラス名 = `<NAME>`。作者の製品と取り違えさせない |
| 版 | `src/plugin/version.h`、`CMakeLists.txt:3`、`src/engine/pipeline_model.h:103` (状態に書く appVersion) | 上流の版・派生版の表示用の版・数値の版の 3 種類に分ける (§7.2) |
| 画面の表記 | `tools/build-ui-assets.mjs:8` の `productName` と `applyProductBranding()` (`:44-48`、HTML・About・locale 10 言語)、初回の案内 (`:9-26`)、`ui-shim/vst-bootstrap.js` (About・ヘルプ・GitHub のリンク `:315-338`, `:383-400`, `:713-763`)、native の文言 (`webview_host.cpp:99-111`, `:210`、`native_file_dialog.cpp:67-71`、`message_router.cpp:662`, `:687`) | `productName` を `<NAME>` にし、既存の置換の仕組みに乗せる。ヘルプのリンクは mIV のマニュアルへ。GitHub のリンクは外すか上流へのクレジットにする |
| 検証の固定値 | `tools/verify-ui-assets.mjs:108-168`, `:299-302`, `:353-357`、`tests/webview/webview_smoke.cpp:530-545`, `:2045`, `:2057`、`tests/CMakeLists.txt:218-243` | 名前と同時に直す |
| 上流のまま残る文言 | 上流の JS の約 25 か所 (`ui-manager.js:400` "Starting EffeTune…" など)。多くはデスクトップ版の機能用 | 画面に出るものだけ置換に加える。出ないものは残す (差分を増やさない) |
| mIV 側 | host の窓タイトル `L"EffeTune"` (`plugin_loader.cpp:526`)、`host_icon.rc:21`, `:25` の FileDescription / ProductName "EffeTune (mImageViewer)"、設定画面・検索 (`preferences/pages.rs:8424`, `:8427`、`search_index.rs:1323-1351`)、`version_highlights.rs`、About (`about.rs:106-120`, `:208`)、利用者向けの理由文 (`effetune/mod.rs:61`) | 「音響調整」または `<NAME>`。host の文字列は音響調整用の host とユーザー VST 用の host が同じ exe なので、窓タイトルだけを変え、FileDescription は中立な「mImageViewer audio host」などにする |

**変えないもの** (利用者に見えない、または変えると互換が切れる):

- 通知 ID `EffeTune.NowPlaying` (`plugin_processor.cpp:476`、mIV `now_playing_notify.cpp:33`)、エラー符号 `EFFETUNE-UI-*`、
  コードの関数名・ファイル名、localStorage と IndexedDB のキー、Visualizer のフォント ID (`visualizer-model.js:56-58`。レイアウトに保存される)。
- WebView の origin `https://effetune-mixwright.localhost/` (`webview_host.cpp:35-39`)。§5 の移行で保存領域をフォルダごと写すので、
  origin が同じでないと移したデータが見えない。
- プリセットとバックアップのファイル拡張子 `.effetune_preset` / `.effetune_backup`。DAW 用・デスクトップ版のプリセットを読み込む互換を保つ。
  既定のファイル名だけ `<NAME>` にする。
- mIV の設定の名前 (`effetune_*`、`ToolbarSectionId::EffeTune` の serde 名 `src/settings.rs:1820`)。変えると保存済みの設定が消える。
- mIV 内部の状態ファイル `data_dir/effetune/mixwright-state.json` (`src/effetune/mod.rs:1113-1117`, `:1378-1380`)。

### 2.3 クレジット (残す)

- 同梱の通知 (`THIRD-PARTY-NOTICES.txt` など) に、上流の二つの著作権表示と、MIT の許諾文・免責文をそのまま残す (About のクレジットだけでは代わりにならない):
  Mixwright `LICENSE` (Copyright (c) 2026, Yoshiyuki Kobayashi) と EffeTune `external/effetune/LICENSE` (Copyright (c) 2025-2026)。
  先頭行の製品名だけ `<NAME>` にし、直後に「EffeTune Mixwright (Frieve) を元にした改変版」と書く。
- プラグインの About と、画面下の「(C) Frieve 2025, 2026」(`effetune.html:344`、`electron-integration.js:417`) は残し、
  「Based on EffeTune / EffeTune Mixwright by Frieve」を添える。
- mIV の About、マニュアル、製品ページ、privacy.html に同じクレジットを書く。作者のサイト・GitHub への紹介は今のマニュアルの方針
  (`project_effetune_manual` の決定) を引き継ぐ。
- アイコン画像 (`images/icon_64x64.png`) は作者のものなので、mIV の音響調整のアイコン (`generate-effetune-icon.py` の音符) に差し替える。

## 3. クラス ID

- 出荷用の `kProcessorId` (`src/plugin/plugin_ids.h:14`、`72A0F755-…`) を新しい ID にする。SingleComponentEffect なので 1 つだけ。
  検証用の `A74D1C62-…` (`EFFETUNE_AUTOMATION_HOST_GATE_FIXTURE`) も、派生版用に別の ID にする。
- mIV はクラス ID を見ていない。host は工場の中の最初の `kVstAudioEffectClass` を選び (`plugin_loader.cpp:964-969`, `:1077-1080`)、
  保存済みの状態はファイルの中身をそのまま渡す (`src/effetune/mod.rs:1677-1769`)。状態の形式 (StateCodec、`formatVersion:1`) を
  変えなければ、出荷済みの `mixwright-state.json` はそのまま読める見込み。**派生版の最初の段階で、出荷済みの状態ファイルを
  派生版に読ませる自動テストを置いて確かめる**。
- Mac 用のバンドル ID (`src/plugin/CMakeLists.txt:106-123`) も派生版のものに変える (mIV は Windows 専用だが、上流のビルド定義を壊さないため)。

## 4. 保存先

### 4.1 新しい配置

```text
<data_dir>\effetune\
  mixwright-state.json          (既存。名前は変えない)
  plugin\                       (新設: 旧 %APPDATA%\Frieve\EffeTunePlugin と %APPDATA%\effetune の役)
    config.json  effetune_presets.json  effetune_plugin_presets.json  sfz-references.json (+ .lock / .tmp)
  webview\                      (新設: 旧 %APPDATA%\mimageviewer-vst3-host.exe の役。WebView2 の user data folder)
  migration-v1.done / migration-v1.not-applicable   (§5 の移行の判断の印)
```

`<data_dir>` は通常版が `%APPDATA%\mimageviewer`、ポータブル版が `<exe_dir>\data` (`src/data_dir.rs:321-323`)。
`--data-dir` で隔離したときもそこに入る。

F4 の検討材料（製品コードは未変更）: WebView の IndexedDB の `MANIFEST-000001` までで、
末尾の区切りを除く data_dir の UTF-16 長に116単位が加わり、data_dir が144単位なら全体が260単位になる。
深い場所のポータブル版などでは移行時・通常使用時とも超え得る。長いファイル番号や他の内部パスの余裕も必要。
`crates/launcher/src/effetune_bundle.rs` の `check_publish_path_length` は配布 bundle の世代公開時に260以上を拒否するが、
この利用者ごとの WebView 保存領域は対象外。検証用 probe だけは短い実行先と起動前の予算検査を使う（`tools/webview2-lockfile-probe/README.md`）。

### 4.2 受け渡し方法

- mIV は音響調整の bridge を起動するとき、**その bridge の環境変数に `MIV_SOUND_DATA_DIR=<data_dir>\effetune`** を設定する
  (ユーザー VST 用の bridge には設定しない)。名前は製品名の決定後に確定する。
- 派生版は次の 3 か所でこの値を使う。
  1. `ConfigStore::resolvePath()` (`config_store.cpp:26`): `<dir>\plugin\config.json`。SFZ の参照はこのフォルダに従う (`plugin_processor.h:556`)。
  2. `PresetStore::resolvePresetPath()` (`preset_store.cpp:40-66`): `<dir>\plugin\...`。デスクトップ版の `%APPDATA%\effetune` を使う分岐は消す。
  3. WebView2 の user data folder: CHOC の生成器 `tools/build-choc-webview-header.mjs` に置換を 1 つ足し、`Options` に
     `userDataFolder` を加えて `getUserDataFolder()` より優先させる。`webview_host.cpp:647-713` で `<dir>\webview` を渡す。
  設定・プリセット・SFZ のストアはプラグインのコンストラクタ (`plugin_processor.cpp:353-354`、`plugin_processor.h:554-556`) で作られ、
  host の context が届く `initialize(context)` より前に場所が決まる (SfzLibrary は作り直せない)。WebView は `initialize()` の中 (`:398-401`) で
  すぐに作られる。どちらにも間に合い、作り直しも要らないので、環境変数が一番単純で確実。
- **環境変数が無いときは起動に失敗させる** (エラーとして mIV に返す)。APPDATA へ黙って戻ると §1 の問題が戻る。
  派生版は DAW で使うことを想定しない。
- `WEBVIEW2_USER_DATA_FOLDER` (プロセス全体の環境変数) は使わない。同じ host の中の他の WebView にも効いてしまう。
- 逆に、`WEBVIEW2_USER_DATA_FOLDER` が設定されていると WebView2 は API の引数よりそれを優先する。派生版はこれが空でなければ起動に失敗させる
  (F1 の独立レビュー P2、2026-10-24)。同じく引数より優先される管理者のレジストリのポリシーは扱わない (まれな設定として割り切り)。
- 派生版は WebView の破棄で `ICoreWebView2Controller::Close()` を呼ぶ (上流の CHOC は呼ばずに解放していた。生成器の置換で足す)。
  WebView2 を閉じきらずにプロセスが終わると、残った msedgewebview2.exe が 0x80000003 で落ちてエラーのダイアログが出る (2026-10-24 利用者指摘、テストで発生)。
  派生版のテストは、加えてその保存領域の WebView2 のプロセスがすべて終わるのを待ってから終える。

### 4.3 検討して採らなかった案

- **プラグインの隣にある設定ファイルで場所を伝える**: 配布物の中身が利用者ごとに変わり、hash 検査と合わない。
- **IPC の新しい命令で場所を伝える**: 上の通りコンストラクタの時点で必要なので間に合わない。

## 5. 出荷済みのデータの移行

v4.3.0〜v4.8.0 の利用者が音響調整で作ったデータは、保存先を変えると派生版から見えなくなる。CLAUDE.md の
「利用者が作ったデータが失われる」場合に当たるので、**最初に一度だけ写す**。出荷済みの同梱版は v4.3〜v4.5 が Mixwright v0.12、
v4.6〜v4.7.1 が v0.13、v4.8 が v0.14 で、Windows の WebView の origin はどれも同じ (第 1 回レビューで確認)。
旧版のプラグインの設定・プリセット・WebView は、mIV のデータフォルダに関係なく APPDATA の共通の場所にあった (§1-1)。

### 5.1 対象と判断の印

判断は `<data_dir>\effetune\` の中の**印**で行い、フォルダが空かどうかでは判断しない
(既存の利用者は `mixwright-state.json` を持っているので「空」にならない。第 1 回レビュー P1)。

- `migration-v1.done`: 写し終えた。
- `migration-v1.not-applicable`: 対象外。
- どちらも無い: 未判断。

対象かどうか (第 2 回レビュー P2 を受けて改めた):

| データフォルダ | 判断 |
| --- | --- |
| 通常のデータフォルダ (`%APPDATA%\mimageviewer`) | 写す元 (§5.3) が 1 つでもあれば対象。無ければ対象外 |
| `--data-dir` の別のフォルダ | **`mixwright-state.json` があれば対象** (そのフォルダで音響調整を使っていた = 旧版の共通の場所のデータを使っていた)。無ければ対象外 (新しく作った検証用のフォルダへ普段のデータを流し込まない) |
| ポータブル版 | 対象外 (これまで音響調整を使えなかった) |

対象のフォルダが複数あれば、それぞれが同じ共通の場所から写す (旧版ではどれも同じデータを共有していたので、それぞれが同じ状態から始まる)。

印が無い限り、**派生版を起動しない**。新しい保存先 (`plugin\`、`webview\`) を移行の前に作らせないため
(先に作られると、次の起動で写す先に新しいデータが混ざる。第 1 回レビュー P1)。
印だけを確定点とするため、印が無い `plugin\` / `webview\` は中断した移行の残りとして、次の起動で消してから写し直す（2026-10-27 ClaudeCode 判断）。
派生版は未起動でユーザー VST にも新保存先を渡さないので、その残りに新しい利用者データはなく、`mixwright-state.json` など他のファイルには触れない。

### 5.2 いつ・どの順で

- mIV の起動時に、ユーザー VST の起動 (`src/app.rs:31590` 付近) と音響調整の起動の**両方より前**に、移行の判断と実行を 1 回だけ行う。
  worker で行い、UI スレッドでは行わない。移行が終わるまで、ユーザー VST と音響調整の起動はこの結果を待つ
  (旧 WebView 領域はユーザー VST 用の host も使うので、自分の host を起こす前に写す。第 1 回レビュー P2)。
- **写す間の書き込みを、書き込む側の境界で止める** (第 2〜4 回レビュー P2)。写す元は二種類あり、書き込む側が違う。
  - **プラグインの JSON ファイル** (§5.3 の上 2 行): 書き込むのは旧版のプラグイン (別のデータフォルダの旧版 mIV、DAW 用の Mixwright も含む)。
    どれも一時ファイルへ書いてから置き換える (上流 `config_store.cpp:72-93`、`preset_store.cpp:129-148` の MoveFileEx)。したがってファイル単位では
    「古い中身」か「新しい中身」のどちらかしか読めない。**ファイルごとに写し、写した先を JSON として読めることを確かめる**。読めなければ失敗 (§5.4)。
    ファイル同士の一致は求めない (旧版でも別々に保存されている)。DAW を止める必要はない。
  - **WebView の保存領域** (§5.3 の 3 行目): 書き込むのは、その領域を使う **WebView2 のブラウザプロセス** (`msedgewebview2.exe`) だけ。host が終了しても
    ブラウザプロセスが残って書き続けることがある (上流の破棄はブラウザの終了を待たない `choc_WebView.h:1548`。mIV でも親の終了後に残った実例がある
    `docs/effetune-integration-plan.md:826`)。プロセスの有無や更新時刻の比較では、書き込みが無いことの根拠にならない (第 4 回レビュー P2)。
    ブラウザプロセスは、使っている間は保存領域の `EBWebView\lockfile` を開いている (Chromium の ProcessSingleton)。ただし試作 (§16) で、
    **終了の途中で lockfile を手放し、その後も数十 ms はブラウザプロセスと crashpad handler が残る**ことが分かった。そこで (第 7 版、利用者決定 2026-10-27):
    1. 写す前に、mIV が `%APPDATA%\mimageviewer-vst3-host.exe\EBWebView\lockfile` を**他から開けない形 (共有なし) で開く**。開けなければ、
       その保存領域を使っているブラウザプロセスがある (別の mIV、残っている WebView2) ので、写さない (§5.4)。
       ファイルが無ければ、閉じたときに消える形 (FILE_FLAG_DELETE_ON_CLOSE) で作って開く (原本に跡を残さない)。
       押さえている間は、新しいブラウザプロセスがこの保存領域で起動しようとしても lockfile を取れずに失敗する (§16.2 で実測。別の mIV のプラグインの画面が
       その間だけ開けない。その mIV は開き直せば使える)。
    2. **押さえたまま、その保存領域を使うプロセスがすべて終わるまで待つ**。対象は `msedgewebview2.exe` のうち、コマンドラインの `--user-data-dir` が
       `<旧 WebView 領域>\EBWebView` と完全一致するもの (ブラウザ・子プロセス・crashpad handler のすべて。パスは大文字小文字と区切り文字を正規化して比べる)。
       §1.710 では、§5.2a の全条件で旧 host の残した browser 本体と確認できた候補だけ、待つ前に終了要求を出す。
       判定できないものも含め、終了待ち・再列挙と共通の 5 秒上限は維持する。
       コマンドラインを読めない `msedgewebview2.exe` は、**別の利用者のプロセスと確認できたもの (トークンの利用者 SID が自分と違う) だけを除外**する。
       それ以外 (終了処理中の STATUS_PROCESS_IS_TERMINATING を含め、持ち主が分からないもの) は、移行元のものかもしれないとして、取得したハンドルで
       終了を待つ (上限は下と共通)。ハンドルも取れなければ §5.4 の失敗にする (第 7 回レビュー P2。終わりかけの移行元が読み取りだけ失敗する場合に、
       待たずに写さないため)。
       lockfile を押さえている間は、その保存領域を使う**新しいブラウザの起動が成功しない** (§16.2)。ただし起動の試み自体は止められず、試みたプロセスは
       Crashpad・メトリクスを書いてから失敗する (§16.2。それらは写さない、§5.3)。待つ相手が必ず減るとは言えないので、待ちは**上限 5 秒で打ち切り**、
       超えたら §5.4 の失敗として扱う (第 7 回レビュー P3)。普段は数十 ms で終わる。
       §5.2 の前の版で「プロセスの有無は根拠にしない」としたのは、lockfile を押さえずにプロセスを見ても、見た直後に新しいブラウザがその保存領域を
       使い始められるため。lockfile を押さえた後は、新しくその保存領域を使い始めるブラウザは現れないので、これに当たらない。
    3. 写す。**`EBWebView\lockfile` そのものは写さない** (共有なしで開いているので、写そうとすると自分でも開けない。写した先では WebView2 が作り直す。
       第 5 回レビュー P2)。**Crashpad・メトリクスのファイルも写さない** (§5.3)。
    4. 写し終えたら閉じる。
    この手順の前提 (押さえている間は起動できず、写す元のプロファイルを壊さない。lockfile と Crashpad・メトリクスを除いて写した先で起動でき、データを読める) は
    F2 の最初の試作で確かめた (§16)。
- **旧 WebView 領域 (`%APPDATA%\mimageviewer-vst3-host.exe`) が無い場合**は、WebView の部分を飛ばし、JSON ファイルの移行だけで完了 (`migration-v1.done`)
  にする。写す元に lockfile のためのフォルダを作らない (初めて mIV を使う DAW の利用者などで、毎回失敗し続けないように。第 5 回レビュー P2)。
- 自分以外の mIV の本体 (`mimageviewer-core.exe`、ポータブル版の `mimageviewer.exe`) と `mimageviewer-vst3-host.exe` が動いているかは、
  写すかどうかの根拠にはしない (上の lockfile と、押さえた後の WebView2 のプロセスの終了待ちが根拠)。通知の文で「すべて終了」を案内するためにだけ、ログに残す。
- プロセス間の待ち合わせ (mutex など) は作らない。旧版の mIV はそれに従わないが、lockfile には従う (WebView2 自身の仕組みなので)。

### 5.2a 旧 host が残した browser 本体の回収 (§1.710、2026-11-05)

利用者の PC で、親 host が既に存在しない `msedgewebview2.exe` の browser 本体 (PID 55360) が
2026-11-02 から残り、共有 5 秒の待ちで移行が失敗していた。設計担当が利用者のログを読み、
利用者はその PID を終了して再起動すると引き継げた。開発テスト由来の可能性は推定であり、
実装担当は実機再現をしていない。製品 host の強制終了でも子が残り得ることは終了コード経路で確認した。

**lockfile の排他取得後だけ**、待つ候補から次の全条件を満たす browser 本体を回収する。

- 現利用者と同じ SID、既存の規則で旧 UDF が完全一致。
- コマンドラインの `--webview-exe-name=mimageviewer-vst3-host.exe` が一致し、`--type` 指定が無い。
- 親の不在、親の生成時刻が子より後 (PID 再利用)、親の実行ファイル名が host と異なる、のいずれか。
  親が生存する同名 host、必要な SID / コマンドライン / 親の情報を取得できないものは回収しない。

候補 PID で終了時に開き直さず、実体の識別と親情報を読んだ同じ保持 handle に対して
`TerminateProcess` を実行する。終了権限が取れない場合も従来の待ちを続ける。
終了要求を出した事実と PID をログへ残し、その後の共有 5 秒の待ちと再列挙は維持する。
期限切れは同じ保持 handle の 0 ms 確認で終了済みを除き、typed な失敗に残った PID を載せる。
確認対象が全て終了済みなら PID のない一般の期限失敗とする。従来の「mIV とトレイ常駐をすべて終了」の通知へ
`msedgewebview2.exe` と PID の案内を足す。印やコピーの失敗処理、原本の保護は変えない。

ここで終了してよい根拠は、旧 UDF の lockfile を移行が排他保持しており、その領域の現役利用と
新規 browser の起動が抑止され、かつ mIV host の browser 本体が親を失ったことを確認できる点である。
別 SID、別 UDF、別 exe-name、renderer / utility / crashpad、同名 host が生存するもの、不明なものを
終了対象へ広げない。プロセス一覧の PID だけや「全 msedgewebview2」を終了する方式は採らない。
§5.5 の「ホストの強制終了は行わない」は旧データ素材作り・実物 WebView2 受入試験の制約として維持する。
製品での限定回収の自動試験は backend の差し替えで行い、実 WebView2 の強制終了や実データを使わない。

### 5.2b host とその子の終了所有 (§1.711、2026-11-05 設計のみ・実装停止)

§1.781 の診断ログは実装済み (2026-11-20): 既存の host 強制終了直前に理由・host PID・環境・Shutdown 経過 ms・WebView2 の子と孫の PID/親 PID を1行に残す。
Application ログ (id 1000) の障害プロセス ID と `webview2=[子PID<-親PID,...]` を照合するためであり、終了順序・待機・所有は変更しない。
行の形式・取得失敗時の表記と未実行の検証は [バックログ](next-release-backlog.md) §1.781 を参照。

**結論**: 下記は実装前に書いた候補設計。独立レビューで通常利用の所有衝突が見つかったため、
利用者が許可した「既存の終了順序と衝突する場合は設計のみ」の扱いで実装を停止した。
host の起動・終了コードや `job_process` は変更しない。以下の「する」は候補案であり現行動作ではない。

- **対象と所有者**: EffeTune / mIV Sound 専用 host とユーザー VST 用 host の両方を、
  1 Bridge = 1 個の `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job に入れる。Bridge が
  `job_process::JobChild` を所有する。既存 VLM worker / EPUB 変換器と同じ
  `job_process::spawn` で停止状態のプロセスを作り、Job に割り当ててから再開する。
  通常の `Command::spawn` の後で割り当てる方式は、その前に WebView2 が生まれる隙間があるので採らない。
- **環境と IPC**: 既存 `BridgeEnvironment::apply` の子環境を維持し、ユーザー VST から
  `MIV_SOUND_DATA_DIR`、音響調整から `WEBVIEW2_USER_DATA_FOLDER` を除く。親環境は変えない。
  private pipe / handle list の共通実装を使い、stdin/stdout/stderr の IPC は変えない。
- **強制終了の境界**: Bridge Drop の `Child::kill` と exit fence の `terminate_now` を
  Job 全体の終了へ置き換える。前者の host 終了待ちは従来どおり保つ。Job handle は子に継承せず、
  pump thread にも持たせない。通常の mIV 終了では最後の Bridge の Drop、mIV 自体の異常終了では
  OS による handle close により子孫も終了する。host 内の親 watchdog は変更しない。
- **正常終了**: Shutdown コマンドと既存の host 終了待ちを変えず、プラグインが WebView controller を
  Close して正常終了する機会を保つ。Job は強制終了・所有者消滅時の process tree の寿命を保証する。
- **host 単体のクラッシュ**: host が落ちただけでは Bridge が所有する Job は閉じないため、子が一時的に
  残ることはある。Bridge を破棄する時点、または mIV の終了時に Job が終了させる。
  §1.710 の移行回収は旧 `%APPDATA%\mimageviewer-vst3-host.exe\EBWebView` 専用であり、
  新しい `<data_dir>\effetune\webview` を走査・回収しない。新領域で controller 作成を再試行する前に
  古い Bridge が破棄されていなければ ERROR_BUSY の可能性は残る。ここへ任意 UDF のプロセス探索や
  再試行機構を広げず、Job の Bridge 所有で後始末を限定する。
- **単純化と失敗**: 新しい watchdog・子 PID 台帳・終了待ち worker は追加せず、既存の Job 所有を再利用する。
  Job 生成・割当失敗は host 起動失敗として返し、Job の外で起動を続けない。まれな失敗は既定の
  ログ + 通知で割り切り、保存データの削除や回復ループは作らない。
- **検証**: 一時フォルダだけを使う非対話 fixture で host 相当の親から子を作り、Bridge の
  `terminate_now` / Drop / 正常 shutdown 後の Drop を通じて保持した親子 handle の終了を確認する。
  実 WebView2 を起こす GUI 試験・製品起動とは区別する。独立レビュー用の設計と実装証跡を残す。

#### 独立レビューで確認した衝突と再開条件

2026-11-05、GPT-6.1 Sol / xhigh の独立レビューと実装担当のコード照合で確認した。
実 WebView2 を起動した再現結果ではなく、既存コードと公式の process model からの判断である。

- `src/single_instance.rs` の `ProcessNames::for_data_dir` は `--data-dir` ごとに mutex を分ける。
  別のデータフォルダの通常版を並行利用できる。
- `src/video/dsp/extract.rs::prepare_bridge` はユーザー VST の既存 WebView データを保つため
  host の basename を固定しており、§5.3 の旧共通 UDF を複数 host が使い得る。
  [Microsoft の UDF 仕様](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/user-data-folder)
  と [process model](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-model) は、
  同じ UDF の browser process を別 host でも共有するとしている。
- 後発 host が browser を共有しても、browser の Job 所有は最初の host に残る。
  先発の VST 無効化・mIV 終了で先発 Bridge の Job を終了すると、後発で利用中の画面まで終了させ得る。
  後発 Job には共有 browser が入らず、残留防止も全 host では保証できない。
  [Job の公式仕様](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) の
  子の所属と Job 全体終了をそのまま使った結果であり、まれな故障の回復問題ではない。
- mIV Sound の `<data_dir>\effetune\webview` だけならこの反例を避けられるが、両方の host を
  対象とする依頼の一部だけを無断で実装しない。ユーザー VST の UDF を分離して既存データの共有・参照を
  変えることも、正常終了で Job の kill を外すことも、解決として採用しない。
- 再開には、UDF の利用者と process tree の所有をどう一致させるかを設計担当が決め、通常利用の
  データ共有・別インスタンスの画面を保つことについて独立レビューを受ける必要がある。
  親子 fixture だけではこの共有反例を検証できないため、単純な Job 終了試験を成功扱いで残さない。
  §1.710 は **旧 lockfile を排他保持できた後だけ**回収するため、現役 browser がその lockfile を
  保持している間は回収経路へ入らず、この Job 所有の衝突は生じない。

### 5.3 何をどこから

写す元は「旧版のプラグインが使っていた共通の場所」(`%APPDATA%` 配下)。どのデータフォルダの移行でも同じ場所から写す。

| 写す元 | 写す先 | 規則 |
| --- | --- | --- |
| `%APPDATA%\Frieve\EffeTunePlugin\config.json`、`sfz-references.json` | `<data_dir>\effetune\plugin\` | あるものだけ |
| プリセット `effetune_presets.json`、`effetune_plugin_presets.json` | 同上 | **旧コードと同じ規則で 1 つのフォルダを選ぶ**: `%APPDATA%\effetune` フォルダが存在すればそこ、無ければ `%APPDATA%\Frieve\EffeTunePlugin` (上流 `src/bridge/preset_store.cpp:40-66`)。2 つのフォルダを混ぜない (第 1 回レビュー P2) |
| `%APPDATA%\mimageviewer-vst3-host.exe\` の中身全体 (WebView2 の user data folder) | `<data_dir>\effetune\webview\` | origin を変えないので、Visualizer のプリセットと画像 (IndexedDB)、IR (OPFS)、測定 (IndexedDB)、UI の状態 (localStorage) がそのまま読める (§16 で 3 種類の保存を確認)。**除くもの**: `EBWebView\lockfile`、`EBWebView\Crashpad\`、`EBWebView\CrashpadMetrics.pma`、`EBWebView\CrashpadMetrics-active.pma`、`EBWebView\BrowserMetrics\`、`EBWebView\DeferredBrowserMetrics\`、`EBWebView\EBWebViewMetrics\` (障害報告とメトリクスの記録で、利用者のデータではなく WebView2 が作り直す。起動の抑止の間にも書き換わるので写しても意味がない。§16.2)。除く対象はこの一覧の完全一致だけにし、パターンで広げない |

原本は消さない・変えない。ユーザー VST の他のプラグインのデータも WebView 領域に入っているが、まとめて写しても害はない。

### 5.4 写さなかったとき・失敗したとき

- 次のどれかの場合は、印を置かず、写しかけたものを消して、
  - 旧 WebView 領域があるのに、その `EBWebView\lockfile` を共有なしで開けなかった (使用中)。
  - lockfile を押さえた後、その保存領域を使う WebView2 のプロセスが 5 秒以内に終わらなかった (§5.2 の 2)。
  - 写す途中で失敗した (読めない・書けない)。
  - 写した先の JSON ファイルを JSON として読めなかった。
  **その起動では音響調整を使えない状態にする**。通知の文:「音響調整のデータを引き継げませんでした。この mImageViewer も含め、
  トレイに常駐しているものもすべて終了してから、1 つだけ起動してください」(第 3 回レビュー P2。すでに起動している mIV を残したまま起動し直すと、
  既存の窓が前面に出るだけで移行はやり直されない。`src/lib.rs:1297`、`src/tray.rs:3`)。ログに理由 (動いていたプロセス、失敗した段) を残す。ユーザー VST は旧 WebView 領域を使えるので起動してよい。
  §1.710 以降、終了待ちの期限切れで残存を確認した場合は、この通知へ `msedgewebview2.exe` と PID、タスク マネージャーでの確認案内を加える (§5.2a)。
- 次の起動で再び試す。再試行の繰り返しや部分的な取り込みは作らない。まれな失敗は割り切り (CLAUDE.md)。原本が残るので、利用者のデータは失われない。
- 通常終了・強制終了・電源断でも終了待ちは加えず、印の無いコピーは次回に破棄して原本から写し直す。残りを消せない場合も移行失敗とし、印は全コピー・検査が済んだ最後にだけ置く。

### 5.5 確かめること (F2 の受け入れ条件)

- **移行処理は、写す元の根と写す先を引数で受け取る関数にする**。通常の入口は `%APPDATA%` と `<data_dir>\effetune` を渡す。
  自動テストは、合成した旧データ (設定・2 つのフォルダのどちらかにあるプリセット・SFZ の参照・ダミーの WebView 領域) で、§5.1 の判断表・§5.3 の規則・
  §5.4 の後始末を確かめる。
- **フォルダを写して読めることの確認**: 写す元の根を仮の `%APPDATA%` にして検証用の入口 (test-script 用の引数。通常の利用者の入口とは分ける) で
  別の隔離した data-dir へ移行し、派生版でユーザープリセット・Visualizer の画像とプリセット・IR・測定を読み込み、保存し直し、mIV を再起動しても残っていることを
  確かめる。素材は次の項目で作る。エージェントは隔離した data-dir でだけ確認用ビルドを操作する。
- **旧版の保存データを読めることの確認** (第 4 回レビュー P2。保存先の変更と v0.15 への更新を同時に出すので、移行の受け入れに含める):
  - 旧版のプラグインは `--data-dir` を指定しても APPDATA に書く (上流 `config_store.cpp:26`、`preset_store.cpp:40`。第 2 回レビュー P1) ので、
    利用者の普段のデータを汚さない形で旧データを作る。この作業環境の Windows Sandbox では WebView2 が動かない記録がある
    (`docs/effetune-integration-plan.md:507`。第 3 回レビュー P2) ので Sandbox は使わない。
  - **旧版の素材を作る検証用ビルド** (第 5 回レビュー P1): 旧版のプラグインは、設定画面を操作しなくても、初回の案内を始めた時点で
    `onboardingTourShown` を `config.json` に保存する (上流 `external/effetune/js/ui/onboarding-tour.js:23`, `:93`、`ui-shim/vst-bootstrap.js:425`。
    v0.14 にもある)。host の名前を変えても、この保存先は分けられない。そこで、**上流 v0.14.0 のソースに、F1 と同じ保存先の差し替え (§4.2 の 3 か所) と、WebView の破棄で
    コントローラの `Close()` を呼ぶ修正 (F1 と同じ CHOC の生成器の置換) だけを入れた検証用のビルド**を作る (Close() が無いと、素材作りの終了時にも
    WebView2 が残ってエラーのダイアログが出る経路が残る。第 7 回レビュー P2)。`G:\home\effetune-mixwright-trial` の worktree に版ごとの検証用ブランチを切る (v0.14 は `miv-v014-material`、
    worktree `G:\home\effetune-mixwright-v014-material` (2026-12-27 に撤去、ブランチは残す)、fb59044、ctest 111/111。手順と旧版の比較は同ブランチの `docs/miv-material.md`)。
    保存先の環境変数は `MIV_SOUND_MATERIAL_DIR` (mIV がユーザー VST の bridge から `MIV_SOUND_DATA_DIR` を除くので、ユーザー VST として読み込めるよう別の名前にした)。
    クラス ID とバンドル名は検証用のものに変える (出荷版と取り違えないため)。保存の形 (シリアライズ) は旧版のまま。
    このビルドを隔離した data-dir の確認用ビルドで動かし、設定・プリセット・SFZ の参照・Visualizer・IR・測定をすべて隔離した場所に作る。利用者の
    `%APPDATA%` には書かない。作ったものを旧版の配置 (`Frieve\EffeTunePlugin\`、`mimageviewer-vst3-host.exe\`) に並べて素材にする。配布はしない。
  - **JSON ファイル側の形の確認**: 上流 v0.12・v0.13・v0.14 のソースの保存の形 (ConfigStore・PresetStore・SfzLibrary と UI 側のプリセットの形) を v0.15 と比べ、
    違いがあれば、その版の形の fixture を合成して、派生版が読み込み・保存し直せることを自動テストで確かめる。
  - **v0.12・v0.13**: 保存を受け持つ上流のコード (`visualizer-preset-store.js`、`visualizer-model.js` の正規化、測定の `dataStorage.js`、
    IR の `opfs-ir-library-backend.js`、`user-data-backup`、上の JSON の 3 つ) を v0.14 と比べ、変わっていなければ v0.14 の素材で代える。変わっていれば、
    その版のタグに同じ差し替えを入れた検証用のビルドで素材を作る。各版で実機の操作を繰り返すことは求めない。
- **移行処理の自動テスト** (合成した旧データ) に、旧 WebView 領域が無い場合 (JSON だけで完了)、lockfile と Crashpad・メトリクス (§5.3 の一覧) を除いて写すこと、
  §5.4 の各失敗で写しかけたものが消えることを含める。プロセスの終了待ちは、プロセスの列挙と待ちを差し替えられる形にして、
  「該当プロセスなし」「終わりかけのプロセスが待ちの間に終わる」「終了処理中で読めない」「移行元のものだが読み取りに失敗し、まだ終了していない」
  「別の利用者と確認できたプロセス」「ハンドルも取れない」「5 秒を超える」を自動テストで確かめる。
- **実物の WebView2 での確認**: 試作 (`tools/webview2-lockfile-probe/`) の手順に、本実装の移行関数を呼ぶ経路を足し、旧 WebView 領域を使うブラウザを
  正常終了させながら移行して、写した先で 3 種類の保存を読めることを確かめる。WebView2 を作る確認は、すべての終了経路でコントローラを閉じ、
  その保存領域のプロセスの終了を待ってから終える (閉じきらずに終えるとエラーのダイアログが出る。2026-10-24 利用者指摘)。ホストの強制終了は行わない。
  lockfile を押さえた後に、別のホストが同じ旧 WebView 領域で起動を試みて、終了待ち・コピーと重なる場合も含める (起動は失敗し、写した先に
  Crashpad・メトリクスが入らず、写す元のプロファイルが変わらないこと。第 7 回レビュー P3)。

### 5.6 DAW・デスクトップ版との共有がなくなること

- 移行の後に DAW 側やデスクトップ版で作ったプリセットは、mIV に自動では出てこない。行き来はプリセットの書き出し・読み込み
  (拡張子は互換のまま) で行う。これはリリース済みの挙動の変更 (日常の操作が増える)。
- 2026-10-24 に ClaudeCode が利用者へ「DAW やデスクトップ版とのプリセット共有はなくなる。リリース済みの挙動の変更なので、
  マニュアルと更新履歴に書く」と説明し、利用者は保存先を分ける方針で進めると回答した (§11 に記録)。更新履歴・マニュアル・privacy.html に書く。

### 5.7 F2b-1 の実装と検証の入口

- `src/effetune/migration.rs`: `MigrationRequest` の source_root・destination・mode を受け取る一度だけの移行。
  印の判定、JSON のファイル単位コピーと検証、プリセットの一方のフォルダ選択、WebView の正確な除外、
  作成したコピーの後始末と、印が無い前回の plugin/webview の破棄・写し直しを所有する。印のある移行先には触れない。
  原本を保護するため reparse point と移行元・先の重なりを拒否する。
- `src/effetune/migration/windows.rs`: 既存 lockfile の非破壊・共有なし open、無い lockfile の create_new /
  delete-on-close、Toolhelp でのプロセス列挙、コマンドラインと利用者 SID の照会、保持ハンドルによる共有5秒の終了待ち。
  mIV/host の一覧は診断だけに使い、移行可否の根拠にはしない。
- `src/effetune/startup.rs` の `StartupMigration` が App ごとに一度だけ worker を開始し、UI は channel の終端結果だけを採用する。
  `HostStartupGate` はその判断を background の bridge にも公開する。未判断中は両方を禁止し、成功後は両方、失敗後はユーザー VST だけを許す。
  `App::start_audio_plugins_after_migration` は結果の採用後だけ呼ぶ。再試行は次の起動。
  `App::audio_plugin_startup_pending` が移行・ユーザー VST・音響調整の起動待ちを一か所で投影し、ローカルと Remote の開始が共有する。
  Remote は既存の開始/DSP 予算内で待ち、ユーザー VST が既に不要な場合の扱いと、予算切れの未準備段の除外は維持する。
- `src/effetune/mod.rs` の `sound_data_root` は選択された data-dir から絶対の `effetune` 根を作り、移行と bridge の環境変数で共有する。
  相対の `--data-dir` でも同じ場所を渡す。`data_dir::get()` 自体の意味や設定スキーマは変えず、解決は worker で行う。
- 起動入口の点検: 自動ロードは `kick_off_vst3_startup_load`、設定適用・プリセット変更は
  `kick_off_vst3_chain_rebuild_impl`、音響調整の手動・自動・再読込は `EffetuneController::start_load` に集まる。
  未判断中の VST 設定変更は保存した最新設定だけを終端 continuation が読み込む。専用の操作キューは作らず、組み合わせを減らす。
  設定画面のスキャンは同じ gate で実行ボタンを無効にする。`DspBridge::enable` と `add_plugin_with_load_timeout` も gate を検査する。
  ローカル再生と Remote は同じ App の bridge / 音響調整 slot を共有し、独自に host を起こさない。
  終端の結果から後続 loader が始まらない場合も、保留した動画・音声を既存の context ごとの再開経路へ返す。
  sidecar 復旧中はこの結果採用・初回表示の再開を保留する。
- 検証用 build（`test-script` feature）だけに `--miv-sound-migration-source <仮APPDATA>` を設ける。
  明示した隔離 `--data-dir` が必要で、通常の APPDATA / mIV データと重なる指定を拒否する。
  `src/effetune/startup/path_identity.rs` が実在祖先を解決し、verbatim・短縮名・junction 等の別名も通常データとして照合する。
  `--miv-sound-migrate-only` は App・設定・WebView2 を作る前に本実装の移行だけを実行し、結果を JSONL で返す。
  `--miv-sound-migration-checkpoints` はこの単独検証専用。lock 保持中の競合試験に使い、待ち切れは移行失敗として扱う。
  元ブラウザの終了待ちの実測は、PID と close-file を対で渡す専用引数を使う。helper が本実装の lock 取得直前に正常終了を要求し、
  元 PID のハンドルで取得時・本実装の PID 別 wait 前後を観測する。この区間は出力も checkpoint 停止も挟まず、wait の終端で証拠を出す。
  競合ホストの起動とは別の隔離先で一回ずつ確認し、元ブラウザの生存と wait の証拠がなければ PASS にしない（未確認は INCONCLUSIVE）。
  GUI の検証入口でも §5.1 の別フォルダの判断は維持するため、取り込みの確認には旧版の検証素材から得た
  `effetune/mixwright-state.json` を隔離 data-dir に用意する（普段の設定・保存データを検査用に流用しない）。
  汎用 WebView2 probe の migrate-only は、プラグインを起動しないので合成した使用済みの印だけを用意する。
- 合成データと差し替え backend の回帰は `src/effetune/migration/tests.rs`、App の入口は
  `src/app/tests/audio_plugin_migration.rs`。実物の WebView2 は
  [probe の本実装検証手順](../tools/webview2-lockfile-probe/README.md#production-migration) で、ClaudeCode が外で実行する。
  合成テストは実物の保存・再読込や旧版プラグインのデータ互換の受け入れを代替しない。
  まれな失敗は割り切り（ログ＋通知）。原本と既存の保存済み状態は残す。
- 旧版素材のビルドと素材作りの手順は、§5.5 の素材用ブランチ (`G:\home\effetune-mixwright-trial` の worktree) の `docs/miv-material.md`。

終了は従来の経路を維持する。確定前のコピーは次回の移行開始時に破棄する（§5.1/§5.4）。
印の直前で中断したコピーからの再開、既存の mIV 状態の保持、使用中の残りを消せない失敗を自動テストで扱う。

旧版素材の範囲（F2b-1 のソース比較）:

- v0.12.0〜v0.15.0 の `src/bridge/config_store.cpp` と `preset_store.cpp` は同一。
  SFZ は v0.12 には無く、v0.13 の参照に v0.14 で任意の bankPaths/importedAt が加わり、v0.15 は同じ。
  派生版の `docs/json-storage-compatibility.md` と JSON 保存互換テストがこの読み込み・再保存を扱う。
  mIV のコピー処理は形式を書き換えない。
- WebView の保存器では `visualizer-preset-store.js` と測定の `dataStorage.js` が全版同一。
  IR は v0.12→v0.13 で保存先の名前空間の指定が加わるが、既定の `ir-library` と形式は同じ。
  一方 `visualizer-model.js` の正規化は各版で変わっており、Notes の旧パラメーター、アナログメーターの既定値や
  新しい種類の追加がある。したがって、§5.5 の「変わっていなければ v0.14 の素材で代える」を旧版全体へ適用できない。
  v0.12/v0.13 も、同じ差し替えを入れた版ごとの素材用ブランチ (§5.5) で素材を作る。素材生成と読み戻しの実物確認は別途必要。
- 本実装を使う汎用 WebView2 コピー試験は、旧プラグインが生成した Visualizer・IR・測定の実素材の受け入れを代替しない。
  この段の合成検証の成功だけで §5.5 全体を完了としない。

## 6. ポータブル版での有効化

- 配布物: 署名済みの `mimageviewer-vst3-host.exe` と、**プラグインの DLL に署名した** `<NAME>.vst3` をポータブル版の zip に入れる
  (`scripts/build-portable.ps1:430-450`、署名 `:514` 以降。2026-10-27 利用者決定)。ポータブル版は exe・DLL がそのまま見えるので、過去に未署名の host が
  ランサムウェアに誤判定されて zip がブラウザにブロックされた (v2.0.0、`docs/portable-build-plan.md:343`)。そのため両方に署名する。
  プラグインの DLL の署名は、インストーラ版と同じ配布の段 (`scripts/effetune-distribution.ps1:57` の「署名だけが変わった」検査) を通す。
- 公開前の確認: ポータブル版の新しい exe・DLL (少なくとも host とプラグインの DLL) を VirusTotal で確かめ、Google・Microsoft が検出したら公開を止める。
  手順をリリースのチェックリスト (`docs/release-checklist.md`) に足す。VirusTotal へのアップロードは外部への送信なので、そのたびに利用者の了承を得る。
  署名で評価は上がるが誤判定されない保証にはならず、ビルドし直すたびにハッシュが変わって判定もやり直しになるため。
  bundle は `resolve_bundle_at` の portable 分岐 (`src/effetune/mod.rs:686-690`) が読む平らな配置 `<exe_dir>\effetune\<NAME>.vst3`。
  host が入るとユーザー VST もポータブル版で使えるようになる (`src/video/dsp/mod.rs:42-52`)。
- 外す制限: `ToolbarSectionId::EffeTune.available_in_build()` (`src/settings.rs:1840-1846`)、設定画面と検索の cfg
  (`preferences/pages.rs:8299-8316`, `:8421-8485`, `:8627-8637`、`search_index.rs:1319-1351`)、About (`about.rs:102-126`, `:206-215`, `:319`)、
  `version_highlights.rs`、`try_auto_open` (`effetune/mod.rs:1208-1212`)、`app.rs` の自動表示の cfg、Now Playing の `available` (`effetune/mod.rs:1015`)。
  一覧は実装の最初に全部数え直す。
- ポータブル版は launcher を通らないので、世代の公開 (`runtime/<ver>/effetune/`) は無い。平らな配置のまま使う。
- WebView2 Runtime が必要な点は通常版と同じ。
- 音響調整は APPDATA を使わなくなるが、ポータブル版で使えるようになるユーザー VST (利用者が入れた任意のプラグイン) が APPDATA を使わないとは言えない。
  マニュアル・privacy.html ではそう書き分ける。
- privacy.html・製品ページ・マニュアルの「ポータブル版では使えない」を直す (`docs/portable-build-plan.md` も)。

## 7. 派生版のソースとビルド

### 7.1 ソースの置き場

- 上流の `effetune-mixwright` を元にした git リポジトリを `G:\home\miv-sound` (名前は製品名に合わせる) に作る。
  `upstream` に作者のリポジトリ、作業ブランチ `miv` に mIV の変更を積む。上流の新しいタグを取り込むときは merge する。
- 変更は小さく保つ。名前・クラス ID・保存先・Counter を外すこと (§8)・(後の段階で) 位置と歌詞の受け取り。上流の流儀
  (`tools/build-ui-assets.mjs` の置換と、外れたらビルドを止める検査) に合わせる。
- ソースを公開するか (例: GitHub に置く) は利用者が決める (§11)。MIT は公開を求めないが、改変版を配るなら公開しておくと
  問い合わせに答えやすい。

### 7.2 版の三つの表し方

| 用途 | 例 | 置き場所 |
| --- | --- | --- |
| 上流の版 | `0.15.0` (タグは `v0.15.0`) | `PROVENANCE.md` にタグの文字列のまま記録する。更新の検査 (`scripts/check-dependency-updates.ps1:170`, `:270` は文字列の完全一致) は、記録したタグと上流の最新タグを、どちらも先頭の `v` を取り除いてから比べる (第 2 回レビュー P3) |
| 派生版の表示用の版 | `0.15.0-miv.1` | `version.h` の文字列 (`EFFETUNE_PLUGIN_VERSION_STR`)、工場情報の版、画面の版、`third_party/miv-sound/<ver>/VERSION` |
| 数値の版 | `0.15.0.1` | `CMakeLists.txt:3` の `project(VERSION ...)` (数値しか受け付けない)、PE の版情報 |

状態に書く `appVersion` (`src/engine/pipeline_model.h:103`) はコンストラクタで上書きされ (上流 `plugin_processor.cpp:345`)、codec の互換判定には使われない
(上流 `state_codec.cpp:410`、第 1 回レビューで確認) ので、表示用の版でよい。

### 7.3 ビルド・確認・承認を分ける

第 1 回レビュー P2 を受け、「1 回のビルド成果物を確かめてから、その成果物だけを承認する」順にする。

1. **ビルド**: 派生版のリポジトリの ASCII の `build-miv.bat` (試作の `build-trial.bat` を元に、configure の `/wd4458` を含む) で configure → build → ctest。
   `scripts/build-miv-sound.ps1` (mIV 側、ASCII) は `build-miv.bat --no-test` で configure・build を行い、
   構成と登録テストを記録してから同じ preset の ctest を呼ぶ。候補ごとの置き場を作る (第 2・3 回レビュー P2):

   ```text
   target\miv-sound-candidates\<候補 ID>\
     artifact\          配布の入力そのもの: VERSION と <NAME>.vst3 の全体 (今の vendor/effetune-mixwright と同じ形)
     candidate.json     候補 ID、artifact の一覧 (相対パスと hash。manifest と同じ形)、出どころの記録
   ```

   候補 ID は `artifact\` の一覧の hash。`candidate.json` は `artifact\` の外に置くので自己参照にならない。`VERSION` はビルドの時に作って `artifact\` に入れる。
   置き場は候補ごとに別なので、後のビルドが前の候補を上書きしない。
   **未コミットの差分や submodule のずれがあれば止める**。出どころとして記録するのは、派生版の commit、上流のタグと commit、
   submodule の commit、CMake の構成 (preset と渡した `-D` の値)、道具の版 (MSVC・CMake・Node・vst3sdk の pin)。
   構成は preset ファイルと CMakeCache の全型付き値も含めて保存する。`ctest -N --show-only=json-v1` の登録テスト一覧
   (名前・実行コマンド・属性) と preset が選ぶ一覧も `candidate.json` に保存し、preset が全登録テストを選ぶことを検査する。
   `-SkipCTest` は候補だけ作る。`-TestCandidate` は構成・登録一覧・ソース・出力を照合し、再ビルドせず ctest を行う。
   ctest 前後で同一であり、全件成功した場合だけ、候補 ID・構成と一覧の hash・ログ hash に結び付く成功記録を作る。
2. **確認**: 候補 ID を指定して `build-dev.ps1` の確認用ビルドに `artifact\` を置き (候補 ID を受け取る引数を足す。置くときに一覧と中身が一致することを確かめる)、
   自動テストと実機確認をし、独立レビューを通す。確認の記録には候補 ID を書く。
3. **承認**: `scripts/build-miv-sound.ps1 -Approve -Candidate <候補 ID>` が、`artifact\` の中身を一覧と照合し (一致しなければ止める)、
   一覧から `third_party/miv-sound/<ver>/manifest.sha256` を作り、`PROVENANCE.md`・`VERSION`・通知 3 本を置き、**`artifact\` の中身だけ**を `vendor/miv-sound/` へ写す
   (今のファイル集合の検査が余分なファイルを拒むため、`candidate.json` は写さない)。承認物そのものを
   `C:\home\mimageviewer_vendor_backup\miv-sound-<ver>\` に保存する。承認はこの明示の操作のときだけ行う。
   承認時も source/build tree の構成・登録一覧を候補と再照合し、その構成と一覧に結び付いた ctest 成功記録を必須とする。
   構成・登録一覧の記録がない旧候補は承認せず、現行手順でビルドから作り直す。
4. **配布ビルド**: `build-release.ps1` / `build-dist.ps1` は、今と同じく承認済みの manifest と照合するだけで、**manifest を作り直さない**
   (今の `scripts/effetune-distribution.ps1:46` が承認 manifest の作り直しを禁じているのと同じ考え)。

再現ビルドでバイトまで一致することは求めない (DLL に時刻が入り得る)。承認した成果物そのものを保存しておく。

### 7.4 配布の検査の作り替え

- `third_party/miv-sound/<ver>/`: `VERSION`、`manifest.sha256`、通知 3 本 (上流の著作権表示・許諾文・免責文をそのまま含む。§2.3)、`PROVENANCE.md`。
- 検査の仕組み (ファイル集合・hash・署名だけの変化・stage・世代の公開・パス長) はそのまま使い、固定値 (バンドル名・版・manifest の場所) を
  **一か所の定義から読む**ようにする。調査とレビューで見つかった固定値の場所:
  - `scripts/effetune-distribution.ps1:37`, `:41`, `:52`, `:94-95`, `:123`, `:129-135`, `:187`
  - `scripts/build-dev.ps1:137`、`scripts/build-release.ps1:105`, `:316`、`scripts/build-dist.ps1:220`
  - `crates/launcher/build_effetune.rs:12-17`, `:23`, `:37`, `:43`, `:61`、`build_effetune_source.rs:11`, `:75`, `:78`, `:173`、
    `crates/launcher/src/main.rs:922` 付近 (テスト)、`crates/launcher/src/effetune_bundle.rs` のテスト (`:386`, `:481`)
  - `src/effetune/mod.rs:23`、`src/runtime_cleanup.rs:166` (固定中のバンドルの認識条件)、`src/ui_dialogs/about.rs:103-126`, `:599-606`
  - `scripts/test-effetune-distribution.ps1`、`scripts/check-dependency-updates.ps1:268-273`、`scripts/gen-effetune-docs.py:29`, `:608-611`, `:762`
  - `installer/readme.txt`、`htdocs/mimageviewer/.htaccess:27`、テスト (`src/video/dsp/bridge.rs:1734`, `:2023`、`src/app/tests.rs:9320`、
    `crates/vst3-host/tests/path_boundaries.cpp:84-152`)
- **改行の保護**: `.gitattributes` は今、旧通知のパスと旧マニュアルのパスだけを守っている (`.gitattributes:26`, `:31`)。新しいパス
  (`third_party/miv-sound/**` の `-text`、新しいマニュアルの HTML の LF) を同時に足す。足さないと Windows の checkout で通知のバイト一致や
  生成物の検査が壊れる (第 1 回レビュー P2)。
- 古い世代の掃除: 削除の候補は世代の名前で列挙するので (`src/runtime_cleanup.rs:184`)、バンドル名ごとの掃除の経路を増やす必要はない。
  `:166` は「今固定しているバンドルを認識する」条件なので、新しい名前に合わせる (第 1 回レビューで補正)。

### 7.5 上流への追従

- 方針は「**常に派生版**」(利用者決定)。上流の新しい版は、価値がある変更のときに取り込む。mIV のリリース前に
  `scripts/check-dependency-updates.ps1` で上流の版 (`PROVENANCE.md` の上流の版と比べる) を確かめる。
- 取り込みの手順: 上流のタグを merge → 置換の検査が外れていないか確かめる → 7.3 の 1〜3 → マニュアルを生成し直す。

## 8. Counter (上流 v0.15.0 の新機能) の扱い

- 上流 v0.15.0 の Visualizer Counter は、ProcessContext の `projectTimeSamples` / `sampleRate` / `kPlaying` を表示に使う (§1-4)。
  mIV の host は処理サンプル数を入れているので、そのままでは曲の位置にならない。
- 初版の計画では、ブロックごとの曲の位置を共有メモリで渡して ProcessContext に入れる案を書いた。第 1 回レビューで、
  時間伸縮・ユーザー VST・入力リミッターの後の位置、1 回の処理要求の分割、予熱・リセット時の無音の押し出し・EOS の tail、
  一時停止中の先読み (処理位置と聞こえる位置が違う) で、どれも正しく扱うには定義が多いと指摘された (P2-5〜7)。
- **決定 (初版を改める)**: 派生版の最初のリリースでは、**Counter を外す**。上流がプラグイン版で Lyrics を外しているのと同じ方法で、
  Visualizer の追加メニューから Counter を、内蔵プリセットから Counter Gallery を外す。さらに、生成器が差し替える `counters()`
  (上流 `tools/build-ui-assets.mjs:374-389`) を**位置を渡さない形 (空の Map) にする**。メニューとプリセットを外すだけでは、取り込んだレイアウトや
  保存済みのレイアウトの Counter が ProcessContext の誤った位置を表示し続ける (第 2 回レビュー P2)。値が無いときは renderer が 0 を表示する
  (上流 `external/effetune/js/visualizer/visualizer-renderer.js:162`)。Counter の型と編集の機能は残す。生成物の検査
  (`tools/verify-ui-assets.mjs:387` 付近) と上流のテストも合わせて直す。ProcessContext と共有メモリには手を入れない。
- 曲の位置は §9 の段階で、歌詞の試作で作った「再生時計の位置を通知で送る仕組み」(方式 A) を入れ、**Counter と歌詞の両方に使う**。
  Counter が示すのは「聞こえている曲の位置」(再生表示の位置) とする。方式 A は一時停止・シーク・速度・曲の切り替えを時計の状態として
  1 か所で拾うので、ProcessContext に位置を入れる案より扱う組み合わせが少ない (CLAUDE.md「設計の簡素化」)。
- そのとき派生版の `build-ui-assets.mjs` の `counters()` の差し替え (上流 `:374-389`) を、ホストの位置を読む形に変える。

## 9. 位置と歌詞の受け取り (後の段階)

- 派生版の最初のリリースの後に行う。派生版なので、作者に頼まずに mIV が入れられる。
- 試作 (`G:\home\mimageviewer-lyrics` ブランチ `effetune-lyrics-trial`、2026-10-24 に master v4.8.0 を merge 済み。
  `G:\home\effetune-mixwright-trial` ブランチ `miv-lyrics-trial`) の方式 A を派生版のリポジトリへ移し、Counter (§8) と歌詞の両方に使う。
- 試作の測定 (`docs/effetune-lyrics-trial-plan.md` §13: オフセット 0 で歌詞が音より約 58 ms 早い、原因は cpal より後の出力側) から、
  出力側の遅れを位置に含める補正が論点になる。
- 歌詞を入れたら、上流の Lyrics 項目と Lyric Stage を派生版で表示する。

## 10. マニュアル・製品ページ・公開文書

### 10.1 プラグインのマニュアル (上流の日本語ドキュメントを元に生成)

- `scripts/gen-effetune-docs.py` を派生版向けに直す。
  - 表記: `chrome()` (`:550-595`) の「音響調整 (EffeTune)」「EffeTune 説明書」などを `<NAME>` / 「音響調整」に。本文の「EffeTune」は
    全体の置換の段 (`apply_overrides` の後) で `<NAME>` にする。上流へのクレジットの文 (冒頭と license ページ) は残す。
  - 外す章: mIV で使えない機能 (内蔵プレーヤー、音楽ライブラリ、LAN リモート操作、MCP、ブラウザ拡張、CUE、コントローラー割り当ての再生操作、
    デスクトップ版だけの設定)。ページ単位は `selection.json` の `include:false`、節単位は既存の `remove_section` の規則で書く。
    規則は一回だけ一致することを要求するので、上流が変わればビルドが止まって知らせる (今の仕組み)。
  - `SOURCE.md` の「submodule of EffeTune Mixwright <ver>」の照合 (`:608-611`) を派生版の版に合わせる。
- URL (2026-11-08、§1.737): 版番号なしの `manual/sound/` 直下に固定し、index.html を目次そのものにする。
  目次も含め、公開ページには版を表示しない (§1.905)。旧 `manual/effetune/<ver>/`・`manual/sound/<ver>/` と旧 EffeTune 入口は
  `.htaccess` で1回の301により同名の固定 URL へ送る。現行生成物一覧に無いパスは目次へ送り、
  固定 URL の消えたページも目次へ送る。ファイル存在検査は使わないため、サーバに残った旧ファイルにも効く。
  版だけの更新では目次を含む生成物・URL・生成ブロックは変わらない。移行時の残存版ディレクトリは
  明示的に削除し、通常の版更新では固定パスの内容を上書きする。
- テスト `scripts/test_gen_effetune_docs.py` を合わせて直す。

### 10.2 mIV のマニュアル・製品ページ・その他

- `manual/effetune.html` (音響調整のページ): 名前、保存先の節 (`:176-195` の APPDATA の記述)、ポータブル版の記述 (`:143`)、DAW との共有の変化、クレジット。
- 26 ページのサイドバーのリンク「音響調整 (EffeTune)」→「音響調整」。`index.html` (`:1200-1201`, `:1424-1431`)、`privacy.html`
  (「端末内に保存されるデータ」`:141-183`, `:325-364`。APPDATA に書かなくなる点、ポータブル版)、`manual/settings.html` (`:1160-1166`)、
  `manual/music.html`・`video.html`、`installer/readme.txt`。
- 更新履歴 (CHANGELOG・`manual/changelog.html`) は公開時に書く。過去の版の記述は書き換えない。
- 設計文書: `docs/effetune-integration-plan.md` (§0, §5.1, §7, §10, §10.1〜10.6, §17.4, §17.5)、`docs/effetune-now-playing-plan.md` §1、
  `docs/release-checklist.md`、`docs/release-operations.md`、`docs/native-dependencies.md`、`docs/portable-build-plan.md`、
  `docs/effetune-docs-overrides/README.md`。それぞれ本書を正本として参照させる。

## 11. 利用者に決めてもらうこと

決定済み (2026-10-24):

- 派生版にする。名称・クラス ID・保存先をすべて変え、保存先を mIV のデータフォルダへ移す。ポータブル版でも使えるようにする。
- **DAW・デスクトップ版とのプリセット共有がなくなること**: ClaudeCode が「プリセット共有はなくなる。リリース済みの挙動の変更なので、
  マニュアルと更新履歴に書く」と説明し、利用者は「その方針で進めたい」と回答した。行き来は書き出し・読み込みで行う (§5.6)。
- 利用者に見える EffeTune の語は消し、著作権表示とクレジットは残す。マニュアルを作り直す。作者へは一度だけ連絡する。

2026-10-27 の回答: **移行は §16.3 の手直し案 1・2 で進める** (lockfile を押さえた後に該当する WebView2 のプロセスの終了を待つ、Crashpad・メトリクスを写さない)。
設計書に反映して独立設計レビューを通してから本実装へ。
同日の回答: **mIV Sound は mIV 本体へ内蔵せず、VST3 の形のまま**にする (内蔵は修正量が大きく、プロセスの分離も失うため)。
**プラグインの DLL にも署名し、host と一緒にポータブル版へ同梱する** (§6)。公開前に VirusTotal で確かめる。

2026-10-24 の回答 (設計レビューの ACCEPT の後に聞いた):

1. **製品名は mIV Sound** (バンドル名 `mIV Sound.vst3`)。画面上の日本語の呼び名は今どおり「音響調整」。
2. **派生版のソースを GitHub で公開する**。リポジトリ名は `miv-sound` を想定し、置き場 (アカウント) は F1 で利用者に確かめる。
3. **ポータブル版での有効化 (§6) を、名前を変える最初のリリースに入れる**。段階 F4 も F1〜F3 と同じリリースに入れる。
4. プリセットのファイル拡張子 `.effetune_preset` / `.effetune_backup` は互換のため残す (推奨どおり)。
5. マニュアルの URL は新しい名前 (`manual/sound/<ver>/`) に移し、古い URL から 301 で転送する (推奨どおり)。

## 12. 段階

F2a の候補ビルド・確認・承認の手順は [mIV Sound のビルド](miv-sound-build.md)。
F2a は §7.3〜7.4、bridge 環境と表記までで、§5 の移行本体は F2b。
固定値は `config/miv-sound.rs` に集約する。`-SkipCTest` の候補は未承認のまま保持し、
`-TestCandidate -Candidate <ID>` で同じ出力の ctest 成功記録を作ってから承認する。
F3 で公開説明書を mIV Sound 向けに更新した。§1.737 で URL は `manual/sound/` に固定した。
`v` 付きの `VERSION` は `SOURCE.md` との照合に使い、目次を含む公開ページには表示しない (§1.905)。元の上流資料の版は `DOCS_VERSION` として分ける。
生成器・公開文書・F4 の照合待ちは末尾の「F3 の実装記録」を参照。
F2a はコミット済み（`e5731ca69`、`28f706c8a`）。実際の候補ビルドと ctest 111/111 は外部で確認済みだが、
その旧候補には新しい構成・登録テストの記録が無いため承認には使わない。承認・release launcher は未完了。
F2b-1 の移行本体・起動ゲート・検証入口は実装済み（§5.7）。実物の WebView2 と旧版素材による受け入れは別途行う。

| 段階 | 内容 | 担当 |
| --- | --- | --- |
| F1 | 派生版リポジトリ (v0.15.0 元): 名前・クラス ID・3 種類の版・保存先の環境変数・WebView の user data folder・クレジットと通知・アイコン・Counter を外す (§8)、上流のテストの更新、出荷済みの状態ファイルを読むテスト、`build-miv.bat` | Codex (派生版リポジトリ) |
| F2 | mIV: ビルド・確認・承認の手順 (§7.3)、配布の検査の作り替えと固定値の一本化・`.gitattributes` (§7.4)、bridge の環境変数、移行 (§5、受け入れ条件 §5.5)、host の窓タイトル・FileDescription、About・設定画面の表記 | Codex (mIV の worktree) |
| F3 | マニュアルの生成器と公開文書 (§10) | Codex |
| F4 | ポータブル版での有効化 (§6) | Codex。v5 に含める (§11 の回答 3)。実装・検証は §17 |
| F5 | 作者への連絡 (§13)。mIV Sound にすることは利用者が連絡済み。次の連絡は v5 のリリース後 (2026-11-04 利用者決定)。派生版のソースは `https://github.com/MikageSawatari/miv-sound` として v5 のリリース直前に公開し、GitHub のフォーク表示と README でフォーク元を明示する。mIV Sound の画面の GitHub のリンクはこのリポジトリを指す (0.15.0-miv.4)。**2026-11-08: v5.0.0 公開の報告メールを利用者が送信済み** (公開日・リポジトリの場所・クレジットの扱い・問い合わせは mIV 側で受けることを伝えた)。送る前に、フォークの説明欄を上流から引き継いだ「EffeTune for DAW」から「mIV Sound: mImageViewer の音響調整 (EffeTune Mixwright の派生版)」へ変えた | 利用者 (済) |
| 後 | 位置と歌詞の受け取り (§9)。Counter をそこで戻す | 別計画 |

F1〜F4 は同じリリースに入れる (名前が変わるのが一度で済むように。F4 は §11 の回答 3)。各段階は独立レビューを通す。F1 と F2 は触るリポジトリが違うので並行できる。
F2 は F1 の候補の成果物 (§7.3 の 1) を確認用ビルドに置いてつなぐ。

## 13. 作者への連絡文の下書き (送るのは利用者。内容は事実の確認後に直す)

> Frieve 様
>
> mImageViewer の作者のみかげです。以前は EffeTune Mixwright の同梱についてご了承いただき、ありがとうございました。
>
> 今後、mImageViewer では Mixwright を元にした改変版を、別の名前 (`<NAME>`) で mImageViewer 側がビルドして同梱する形に変えます。
> 名前・識別子・データの保存先を分け、DAW やデスクトップ版の EffeTune とデータを共有しないようにします。
> 著作権表示と、EffeTune / EffeTune Mixwright を元にしていることのクレジットは、アプリ・マニュアル・同梱の通知に残します。
> 改変版についてのお問い合わせは mImageViewer 側で受け、Frieve 様にご負担をおかけしないようにします。
>
> 曲情報 (Now Playing) の受け渡しの仕組みは、引き続き使わせていただきます。今後ともよろしくお願いいたします。

## 14. 単純化の検討 (CLAUDE.md「設計の簡素化」)

1. **内部の名前を変えない**: 採用。通知 ID・キー・origin・ファイル拡張子・mIV の設定名・状態ファイル名をそのままにし、
   互換と上流への追従の手間を減らす (§2.2)。
2. **保存先は環境変数 1 つで渡す**: 採用。IPC の命令や設定ファイルの受け渡しを作らない (§4.2)。
3. **移行は印で判断し、終わるまで派生版を起動しない**: 採用 (第 1 回レビュー P1 を受けて改めた)。新旧のデータが混ざる組み合わせを作らない。
   失敗したらその起動では音響調整を使わず、次の起動でやり直す。DAW 側との同期や差分の取り込みは作らない (§5)。
   終了保留や別の所有記録は設けず、印を唯一の確定点とし、印の無い plugin/webview は次回に捨てて写し直す（2026-10-27 ClaudeCode 判断）。派生版の起動前なので利用者の新データは混ざらない。
4. **移行の対象は「音響調整を使った記録があるか」で決める**: 採用 (第 2 回レビュー P2 を受けて改めた)。新しい検証用のフォルダとポータブル版を外し、
   以前から別のデータフォルダを使っていた利用者は引き継ぐ (§5.1)。
5. **移行の間の排他は、書き込む側がもともと持っている境界を使う**: 採用 (第 2〜4 回レビュー P2)。JSON ファイルは旧版の一時ファイル置き換えで
   ファイル単位に整合するので、写した先の検査だけで足りる。WebView の保存領域はブラウザプロセスの lockfile を押さえる。mIV 独自のプロセス間の
   待ち合わせは作らない (旧版が従わない)。試作 (§16) で lockfile はブラウザの終了の少し前に手放されると分かったので、押さえた後に、その保存領域を使う
   WebView2 のプロセスが終わるのを待つ (押さえている間は新しいブラウザがその保存領域を使い始められない。起動の試みは止められないので、待ちは上限 5 秒で打ち切る)。Crashpad・メトリクスは写さない (第 7 版)。
6. **環境変数が無ければ失敗させる**: 採用。APPDATA への黙った戻り先を持たない (§4.2)。
7. **ビルド・確認・承認を分け、再現ビルドでの一致は求めない**: 採用。確認した成果物そのものを承認・保存する (§7.3)。
8. **Counter を最初のリリースでは外す**: 採用 (第 1 回レビュー P2-5〜7 を受けて改めた)。ProcessContext に位置を入れる案は、
   時間伸縮・分割・予熱・無音の押し出し・EOS・一時停止の先読みの組み合わせが多い。位置は後の段階で方式 A の 1 つの仕組みにまとめ、
   Counter と歌詞の両方に使う (§8, §9)。
9. **ポータブル版も平らな配置**: 採用。世代の公開をポータブル版に持ち込まない (§6)。

まれな失敗 (移行の書き込み失敗、承認物の破損など) は割り切り (ログ + 通知、移行は次回の起動で再試行)。

## 15. レビュー記録

### 15.1 第 1 回独立設計レビュー (2026-10-24、GPT-6.1 Sol / xhigh、read-only)

対象は初版 (a12b420c8)。Codex SID `01a16d0e-0324-71d3-95b8-eb48c03cab13`。判定 **REJECT**。保存先の分離と環境変数の採用は成立。
移行の条件と曲の位置の扱いに、通常の操作で破綻する経路があるという理由。ClaudeCode が根拠を読み、すべて妥当と判断して第 2 版に反映した。

| 指摘 | 内容 | 反映先 |
| --- | --- | --- |
| P1 | 「新しい場所が空」の判断では既存の利用者が対象外になり、移行を先送りした後に新しい保存先が使われると移行できなくなる | §5.1 (印で判断、移行が終わるまで派生版を起動しない)、§14-3 |
| P2 | 移行をユーザー VST の起動より前に置く仕組みが無い。別の data-dir の mIV が旧 WebView 領域を使っている場合。隔離フォルダへの取り込み | §5.1 (通常のデータフォルダだけ)、§5.2 (両方の起動より前に 1 回、host のプロセスが動いていれば写さない) |
| P2 | プリセットの移行元の選び方が旧コード (フォルダがあればそちら) と違う | §5.3 |
| P2 | origin が同じというだけでは、IndexedDB・OPFS の移行が成り立つ証拠にならない | §5.5 (使い捨ての旧プロファイルでの受け入れ確認) |
| P2 | `raw.pts_secs` では音響調整の入力の位置にならない (時間伸縮・ユーザー VST・リミッター・分割) | §8 (Counter を外し、ProcessContext の案をやめる) |
| P2 | 予熱・リセット時の無音・EOS の tail も ProcessContext を作る | 同上 |
| P2 | 一時停止中も先読みで処理が進むので、最後の処理位置は聞こえる位置ではない | 同上、§8 (Counter は聞こえる位置。方式 A で後に入れる) |
| P2 | ビルドと承認の境界が曖昧。未コミットの差分や構成の記録 | §7.3 (ビルド・確認・承認を分ける、dirty なら止める、構成を記録) |
| P2 | 固定値の一覧の漏れと、`.gitattributes` の改行の保護 | §7.4 |
| P2 | 版を 1 種類にすると `project(VERSION)` と更新の検査が壊れる | §7.2 (3 種類に分ける) |
| P2 | DAW との共有がなくなることを、相談済みとして記録していない | §5.6、§11 (2026-10-24 の説明と回答を記録) |

ほかに確認された前提: 環境変数はコンストラクタと `initialize()` に間に合う (ただし `initialize(context)` には host の context が渡るので、
§4.2 の説明を補正した)。通常の同期転送は 1 組の値で対応できる。クラス ID を変えても状態の復元は妨げない。通常の永続の書き込みは 3 か所の
保存先の変更で捕まえられる (バックアップの一時退避は利用者が選んだ出力先の隣、automation trace は明示の環境変数の指定先)。MIT の通知は
著作権表示に加えて許諾文と免責文を残す必要がある。ポータブル版の平らな配置は既存の resolver と合う。ただし、利用者が入れた任意の
ユーザー VST が APPDATA を使わないとは言えない (§6 に追記)。

### 15.2 第 2 回独立設計レビュー (2026-10-24、同じ SID で継続)

対象は第 2 版 (0cf697485)。判定 **REJECT**。前回の空フォルダの判断・プリセットの移行元・固定値と改行の保護・共有がなくなる件の記録は解消。
ProcessContext の案を外したことで前回の P2-5〜7 は対象外になり、Counter を外す方法は上流の構造で成り立つと確認された。ビルド・確認・承認の分離と
版の 3 種類も適切とされた。ClaudeCode が根拠を読み、残りの 6 件をすべて妥当と判断して第 3 版に反映した。

| 指摘 | 内容 | 反映先 |
| --- | --- | --- |
| P1 | 旧版のプラグインは `--data-dir` を指定しても APPDATA に書くので、§5.5 の旧プロファイルを隔離した mIV で作ることはできない | §5.5 (移行処理を引数で受ける関数にする、本物の旧データは Windows Sandbox で作る、検証用の入口を通常の入口と分ける) |
| P2 | 以前から別のデータフォルダを使っていた利用者を一律に対象外にすると、プリセットなどを失う | §5.1 (状態ファイルがあれば対象)、§14-4 |
| P2 | プロセスを確かめてから写し始めるまでの間に、別の mIV が host を起動できる。新しい host も同じ exe 名なので区別できない | §5.2 (写す前と後に確かめ、途中で起動したものがあれば捨てる。条件はほかの mIV をすべて終了すること)、§5.4 (通知の文)、§14-5 |
| P2 | メニューとプリセットから外すだけでは、保存済みのレイアウトの Counter が誤った位置を表示する | §8 (`counters()` を空にする) |
| P2 | 候補の置き場が固定パスなので、確認した候補と承認する候補が同じだと固定できない | §7.3 (候補 ID と候補ごとの置き場、承認時の照合) |
| P3 | 上流のタグの `v` の有無で、更新の検査が常に差分になる | §7.2 |

### 15.3 第 3 回独立設計レビュー (2026-10-24、同じ SID で継続)

対象は第 3 版 (8a0072878)。判定 **REJECT**。§5.1 の判断表 (状態ファイルによる判定は実装と合う)、Counter を空にすること、上流の版の比較、
候補 ID による同一性の考え方は解消と確認された。ClaudeCode が根拠を読み、残りの 4 件をすべて妥当と判断して第 4 版に反映した。

| 指摘 | 内容 | 反映先 |
| --- | --- | --- |
| P2 | 写す前後 2 回のプロセスの確認では、写している間に起動して書き、終了したものを見逃す。ポータブル版の本体名 `mimageviewer.exe` が確認から漏れている | §5.2 (写す元の一覧・大きさ・更新時刻を前後で比べる。ポータブル版の本体も確認する)、§14-5 |
| P2 | 通知が「ほかの mIV」だけを挙げ、移行に失敗した mIV 自身やトレイ常駐を終了させないと、起動し直しても移行が始まらない | §5.4 (通知の文) |
| P2 | この作業環境の Windows Sandbox では WebView2 が動かない記録があり、旧データを作れない | §5.5 (素材は派生版を隔離して作り、旧版の配置に並べ替えて写す元にする) |
| P2 | 候補 ID の計算の対象と、管理ファイル・VERSION の境界が決まっていない | §7.3 (`artifact\` と `candidate.json` を分ける。vendor へは `artifact\` だけを写す) |

### 15.4 第 4 回独立設計レビュー (2026-10-24、同じ SID で継続)

対象は第 4 版 (cf8c021ba)。判定 **REJECT**。通知の文と候補の置き方は解消。§5.1 の判断表と Counter を外すことに新しい問題は無い。
ClaudeCode が根拠を読み、残りの 2 件を妥当と判断して第 5 版に反映した。同じ論点 (写す間の書き込み) が 3 回続いたので、
CLAUDE.md の「設計の簡素化」に従い、検出ではなく書き込む側の境界で止める形に改めた。

| 指摘 | 内容 | 反映先 |
| --- | --- | --- |
| P2 | 一覧・大きさ・更新時刻の比較では、開いたまま書くファイルや同じ大きさの上書きを見逃す。host の終了後も WebView2 のブラウザプロセスが残って書くことがある | §5.2 (JSON は一時ファイル置き換えでファイル単位に整合する。WebView はブラウザプロセスの lockfile を押さえる。F2 の最初に試作で確かめる)、§14-5 |
| P2 | 派生版で作った素材では、旧版の保存データを読めるかは確かめられない。保存先の変更と v0.15 への更新を同時に出すので受け入れから外せない | §5.5 (フォルダを写す確認と旧データを読む確認を分ける。v0.14 のバンドルを名前を変えた host で動かして WebView の素材を作る。JSON は各版の形の fixture。v0.12・v0.13 は保存のコードの比較) |

### 15.5 第 5 回独立設計レビュー (2026-10-24、同じ SID で継続)

対象は第 5 版 (cb98efde9)。判定 **REJECT**。書き込む側の境界で止める方針、JSON をファイル単位で扱うこと、試作が成り立たなければ止めて相談すること、
フォルダを写す確認と旧データを読む確認を分けることは妥当と確認された。lockfile の振る舞いはレビューでは実測していない (F2 の試作で確かめる)。
ClaudeCode が根拠を読み、4 件を妥当と判断して第 6 版に反映した。

| 指摘 | 内容 | 反映先 |
| --- | --- | --- |
| P1 | 旧版は設定画面を操作しなくても初回の案内で `config.json` を保存するので、host の名前を変えるだけでは利用者の APPDATA に書く | §5.5 (v0.14.0 のソースに保存先の差し替えだけを入れた検証用のビルドで素材を作る) |
| P2 | 共有なしで開いた lockfile を、フォルダを写すときに自分で開けない | §5.2 (lockfile は写さない。写した先の起動まで試作で確かめる) |
| P2 | 旧 WebView 領域が無い利用者は lockfile を作れず、毎回失敗する | §5.2 (WebView の部分を飛ばして JSON だけで完了)、§5.5 (自動テスト) |
| P3 | §5.4 に、やめたプロセスの検出の失敗条件が残っている | §5.4 |

### 15.6 第 6 回独立設計レビュー (2026-10-24、同じ SID で継続)

対象は第 6 版。**新しい指摘なし、判定 ACCEPT**。前回の 4 件は解消。v0.14 でも保存先は ConfigStore と PresetStore が決め、SFZ の参照は ConfigStore の
親フォルダに従うので、保存先だけを差し替えて旧版のシリアライズを保つ素材作りは成り立つ (v0.14 のタグでも照合)。lockfile の保持と起動の抑止は
静的レビューでは実証していないが、F2 の最初の試作で写した先の起動まで確かめ、成り立たなければ止めて相談する条件が明確なので、未解消の指摘ではなく
実装時に確かめる前提として扱える、との判断。F1 と「F2 の最初の lockfile の試作」から実装に進めてよい。移行の本実装は試作が受け入れ条件を満たしてから。

### 15.7 第 7 回独立設計レビュー (2026-10-27、同じ SID で継続)

対象は第 7 版 (df6899bc3)。判定 **REJECT**。5 秒の上限、失敗時に印を置かないこと、JSON だけで完了する分岐、除く一覧は妥当と確認された。
ClaudeCode が根拠を読み、3 件を妥当と判断して第 8 版に反映した。あわせて利用者の決定 (プラグインの DLL にも署名してポータブル版へ同梱、§6・§11) も反映した。

| 指摘 | 内容 | 反映先 |
| --- | --- | --- |
| P2 | コマンドラインを読めないことだけでは移行元と無関係と言えない。終わりかけの移行元が読み取りだけ失敗すると、待たずに写す | §5.2 の 2 (別の利用者と確認できたものだけ除外、持ち主不明はハンドルで待つ、取れなければ失敗)、§5.5 |
| P2 | 旧版の素材用ビルドも Close() を呼ばないので、素材作りの終了時に残留・ダイアログの経路が残る | §5.5 (素材用ビルドに Close() の修正も入れる) |
| P3 | lockfile が止めるのは起動の成功だけで、起動の試みは止めない。「待つ相手は減る一方」は試作の範囲を超える断定 | §5.2 の 2 (根拠を限定し、上限で打ち切る記述に揃える)、§5.5 (押さえている間の起動の試みを含める) |

### 15.8 第 8 回独立設計レビュー (2026-10-27、同じ SID で継続)

対象は第 8 版 (806dc6b1c)。**判定 ACCEPT**。前回の P2 2 件は解消。§6 の追記 (プラグインの DLL の署名と VirusTotal の確認) に設計上の問題は無い
(既存の検査が承認原本との差を署名部分に限り、署名者も確かめる。PE の判定は拡張子に依存しない)。残った P3 1 件 (§14-5 と §16.3 の要約に
「待つ相手は増えない」が残っていた) は同日に直した。実物による移行の確認と署名・公開の検査は、実装後の受け入れ事項。

## 16. F2 の最初の試作: WebView2 の lockfile (2026-10-24〜25)

§5.2 の停止条件に当たる結果が出たので、移行の本実装には進まず、利用者に相談する。

### 16.1 方法

- 道具: `tools/webview2-lockfile-probe/` (使い捨ての C++ の WebView2 ホストと PowerShell の手順。製品コードとは別)。実装 = Codex (Sol / high、SID `01a16e01-7efb-7871-8db6-5c97137cacde`)、
  実行 = ClaudeCode (WebView2 は Codex のサンドボックスでは動かないため、サンドボックスの外で)。
- 保存領域は `target\webview2-lockfile-probe\run-*\` の使い捨てのフォルダだけ。利用者の `%APPDATA%` の保存領域には触れていない。
- origin は mIV と同じ `https://effetune-mixwright.localhost/` で、上流と同じ `WebResourceRequested` でページを返す。WebView2 Runtime 155.0.4283.62。
- ホストは、すべての終了経路でコントローラを `Close()` し、その保存領域 (`--user-data-dir=<udf>\EBWebView` の完全一致) の msedgewebview2.exe がすべて終わるのを待ってから終わる
  (利用者の指摘: 閉じきらずに終えると msedgewebview2.exe が 0x80000003 で落ち、エラーのダイアログが出る)。この形にした最終の実行では、前後の WerFault と Application ログ (id 1000/1001) は 0。
- 最終の記録: `target\webview2-lockfile-probe\run-20261024-152814-035-53632\results.md` (正常終了 5 回、起動の抑止 2 種類 × 3 回、写して読む 1 回)。
  ホストを強制終了する観測は 3 回目の実行 (`run-20261024-140853-682-71368`) の 1 回だけ。ダイアログの原因になるので、それ以降は行っていない。

### 16.2 結果

| 確かめること (§5.2) | 結果 |
| --- | --- |
| (a) ブラウザプロセスが生きている間は、lockfile を共有なしで開けない | **文字どおりには不成立**。ブラウザプロセスは終了の途中で lockfile を手放し、その後 **約 8〜12 ms 生きている** (正常終了 5 回とも。強制終了の 1 回も同じ形)。crashpad handler はさらに約 22〜28 ms 後まで残る。lockfile を手放した時点で、network service・storage service・GPU・renderer はすべて終わっていた |
| (a') lockfile を取れた後に、保存領域の中身が変わるか | 終了の直前まで localStorage・IndexedDB・OPFS に書き続けた上で、lockfile を取れた瞬間と全プロセス終了後を比べた。変わったのは `EBWebView\CrashpadMetrics-active.pma` だけ。**プロファイル (`EBWebView\Default\` 以下、`Local State` など) の変化は 5 回とも無し**。lockfile を押さえている間に新しいプロセスは現れなかった |
| (b) 押さえている間は WebView2 の起動が失敗し、写す元を壊さない | 起動は約 0.2 秒で `0x800700AA` (ERROR_BUSY) で失敗し、固まらない (既存の lockfile・作って開いた lockfile の両方、各 3 回)。**プロファイルは変わらない**。ただし失敗するまでの間に、Crashpad・メトリクスのファイル (`CrashpadMetrics*.pma`、`DeferredBrowserMetrics\*.pma`、`EBWebViewMetrics\*.pma`) が追加・更新される。これらの読み取り・コピーで共有違反は起きなかった |
| (c) lockfile を除いて写した先で起動でき、データを読める | **成立**。写した先で localStorage・IndexedDB・OPFS をすべて読め、写す元も引き続き使えた |
| lockfile の後始末 | 正常終了の後に lockfile は残らない。`CREATE_NEW` + `FILE_FLAG_DELETE_ON_CLOSE` で作って開いた lockfile は、閉じた後に残らない |

限界: 1 台・1 つの Runtime の版での有限回の観測で、Chromium の終了順が将来変わらない保証にはならない。

### 16.3 設計への影響と手直し案 (2026-10-27 利用者決定: 1・2 とも採用、§5.2〜§5.5 に反映)

- 写す間の書き込みを lockfile だけで止める、という §5.2 の根拠は文字どおりには成り立たない。lockfile を取れても、終わりかけのブラウザプロセスと crashpad handler が
  数十 ms 残る。今回の観測では、その間にプロファイルへの書き込みは無く、変わるのは Crashpad・メトリクスのファイルだけだった。
- 手直し案 (ClaudeCode の提案。利用者が採用し、第 7 版の §5.2〜§5.5 に反映。独立設計レビューを経てから本実装に進む):
  1. lockfile を押さえた後、**その保存領域を使うプロセス (`--user-data-dir` の完全一致) がすべて終わるまで待ってから写す** (上限付き。超えたら §5.4 の失敗)。
     lockfile を押さえている間は新しいブラウザが起動できないので、待つ対象は増えない (今回の観測でも増えなかった)。これで「終わりかけのプロセスが写す間に書く」組み合わせが消える。
     (第 7 回レビュー P3 で訂正: lockfile が止めるのは新しいブラウザがその保存領域を使い始めることだけで、起動の試みは止めない。待ちは上限 5 秒で打ち切る。§5.2 が正本)
     §5.2 で「プロセスの有無は根拠にしない」としたのは、lockfile を押さえずにプロセスを見ても、確かめた直後に新しいプロセスが起動できるため。lockfile を押さえた後の待ちはこれに当たらない。
  2. **Crashpad・メトリクスのファイルは写さない** (上の 4 種類と `Crashpad\`)。障害報告用の記録で、WebView2 が作り直す。起動の抑止の間にも変わるので、写すと写した先と写す元がずれる。
- 1・2 とも、移行の手順を少し足すだけで、扱う状態の組み合わせは増えない (CLAUDE.md「設計の簡素化」)。

### 16.4 本実装の移行の実物確認 (2026-10-27、F2b-1)

- 道具: `tools/webview2-lockfile-probe/run-migration.ps1`。検証用ビルド (build-dev -TestScript、候補 `dcdfa794…`) の移行専用の入口
  (`--miv-sound-migrate-only`、偽の APPDATA と隔離 data-dir) で製品の移行処理を動かす。実行は ClaudeCode (サンドボックスの外)。
  記録: `target\wm\aa8de268`、`4f6cc980`、`703e2167` (3 回)。利用者の `%APPDATA%` は変わらず、WerFault は 0。
- 3 回とも成り立ったこと:
  - 移行元のブラウザが終了の途中 (lockfile を手放した後も生きている) のときに本実装が lockfile を取り、そのプロセスの終了をハンドルで待ってから写した
    (例: 取得 273 ms、PID の待ち 288→290 ms、全体の待ち終了 312 ms)。
  - 写した 178 ファイルは移行元と一致し、写した先で localStorage・IndexedDB・OPFS を読めた (開き直しても同じ)。移行元のプロファイルは変わらなかった。
  - 押さえている間 (待ちの間・写す間) に別のホストが同じ移行元で起動を試みると、約 0.14 秒で 0x800700AA で失敗し、応答は止まらず、移行元は変わらず、
    写した先に除く一覧のファイルは入らなかった。
- 道具の判定は 3 回とも INCONCLUSIVE。理由は、起動を試みた別のホストのブラウザプロセスが、一覧の取得より先に失敗して消えるため、
  「待ち・コピーと同時に生きていた」ことをプロセスの一覧では一度も捉えられなかったこと。§5.5 が求める性質 (起動は失敗する、写す元を壊さない、
  写した先に Crashpad・メトリクスが入らない) は満たしているので、ClaudeCode はこの受け入れ条件を満たしたと判断し、独立レビュー (F2b-1 の担当) も妥当と確認した。
- 移行先のパスの長さ: 実物確認の最初の実行 (`run-migration-20261026-185550-453-24436`) は道具のフォルダが深く、IndexedDB の保存先が 260 文字を超えて失敗した。
  2 回目 (`target\wm\73d4d473`) は、短くしたルートを試作のホストの安全装置が「使い捨てのルートの外」として拒んだ (道具の不備、2424f124e で修正)。製品では
  `<data_dir>` の長さ + 116 文字が必要になる (深いフォルダに置いたポータブル版で超え得る。F4 で扱う)。


## 17. F4 の実装記録 (2026-11-03、未コミット)

設計担当 ClaudeCode からの §6 の実装依頼。公開文書は別 worktree の F3 が所有するので編集しない。
製品の起動・WebView2 を使う試験・署名・外部送信・コミットは行わない。

### 17.1 実装前の制限棚卸しと保存先

HEAD `ea813e726` のソースを対象に再検索し、次を確認した。

| 場所 | 元の制限と F4 の変更 |
| --- | --- |
| `settings.rs` | `ToolbarSectionId::EffeTune` のビルド可否 1 か所。portable でも表示候補・描画を許す |
| `preferences/pages.rs` | 設定ページの anchor 4 か所と描画 helper 4 か所の cfg を外す。portable の空実装 4 か所も撤去 |
| `preferences/search_index.rs` | 設定検索の登録 4 か所の cfg を外す |
| `about.rs` | credit helper・notice 定数・一覧・credit 呼出・notice 全文の 5 か所の cfg を外す |
| `version_highlights.rs` | 音響調整の告知 3 か所の cfg を外す |
| `effetune/mod.rs` | Now Playing の available を true にし、`try_auto_open` の portable 拒否を外す |
| `app.rs` | auto suppression の portable 強制と自動表示採用ループの portable 除外を外す |
| `build.rs` | notice 検査と host コピー元必須の portable 除外を外す |
| `build-portable.ps1` | host 非同梱の定義・コメントを撤去。bundle・host 用 CRT を同梱し署名と検査へ接続 |
| `ui_main.rs` の回帰 | toolbar の非表示期待 3 か所と preparation retry の portable 除外 1 か所を変更。行分けの描画位置も両 flavor で確認 |
| 関連回帰 | 設定保存/適用・検索・toolbar 順・About credit/notice・自動表示・Now Playing・fake host delivery・snapshot の portable 除外／拒否期待を変更 |

`vst3_supported()` は既に portable で host の存在を調べ、設定・スキャン・検索の VST 項目はその能力を使う。
別の portable cfg は無いので、その経路自体は変更しない。host 同梱によりユーザー VST も使える。
欠落時の設定画面の案内は、旧「ポータブル版では利用できません」から、host 欠落と zip 再展開の案内へ修正する。
残した cfg は loose/埋込み・launcher 世代公開/pin・通常版抽出・通常版キャッシュ清掃等の配置方式の差であり、機能の非表示ではない。
新しい状態や非同期遷移は加えず、既存の単一 controller・host startup gate・自動表示の機会管理を両 flavor で共有する。

移行は §5.1 の表で **portable は対象外** と決定済み。`startup::production_request` は `MigrationMode::Portable` を渡し、
既存の migration は旧 APPDATA をコピーせず `data/effetune/migration-v1.not-applicable` を置く。
この方針とコードは維持する。`sound_data_root` と音響調整専用 bridge の `MIV_SOUND_DATA_DIR` は選択された
`data_dir/effetune` を使い、plugin/WebView の保存はその配下。ユーザー VST 用 bridge にはこの環境変数を渡さない。
任意のユーザー VST の APPDATA 等への独自保存は保証の対象外。

### 17.2 配布物と検査

- host は現ソースとの identity を build/copy 前に検査し、exe 隣へ置いて loose PE の署名対象にする。
- mIV Sound は承認 manifest `third_party/miv-sound/0.15.0-miv.2/manifest.sha256` と照合した原本だけから
  `target/effetune-dist-source` を作る。通常版と同じ署名処理と「署名だけが変わった」検査を通し、
  `effetune/{VERSION,mIV Sound.vst3/}` へ配置する。追加・欠落・改変を配布先の集合と stage の hash 照合で拒否する。
- host の `preload_vcrt` は `exe 隣/vcrt` と System32 の一組を選ぶ。公式 CRT 4 本を `vcrt/` に同梱し、
  他の exe 用のルート CRT 4 本も維持する。PE gate は host とプラグインを再帰列挙し、host 用4本の署名・版・hash も必須検査する。
- 配布署名は既存どおり `build-dist.ps1` が既定 ON、直接 `build-portable.ps1` では `-Sign`。
  署名なしの開発用パッケージでも承認原本とコピーの完全一致検査は通す。
- `release-checklist.md` Phase 3 に、最終署名済み host／プラグイン DLL 等の VirusTotal 確認を追加。
  送信ごとに利用者了承を得て、Google/Microsoft の検出があれば公開停止。今回アップロードはしていない。

### 17.3 F3 と統合するときに直す公開文書 (F4 では未編集)

- `htdocs/mimageviewer/index.html`: mIV Sound／VST3 host 非同梱の説明 (現時点 1451 行)。
- `htdocs/mimageviewer/privacy.html`: 音響調整が portable では使えない説明 (207 行)、新保存先と任意のユーザー VST の独自保存の書き分け。
- `htdocs/mimageviewer/manual/effetune.html`: portable で利用不可 (146 行)。F3 の新 sound マニュアルへ引き継ぐ。
- `htdocs/mimageviewer/manual/settings.html`: portable で音響調整の設定を隠す説明 (1201・1213 行)、自動表示等の対応。
- `installer/readme_portable.txt`: 比較表の VST3 非対応 (34 行)・利用不可 (36〜38 行) と「システム領域には一切書き込まない」(22〜23 行) の断言。
- `installer/readme.txt`: 新保存先・配布物／credit の説明と portable の記述を F3 と照合する。
- `htdocs/mimageviewer/manual/changelog.html` の v4.3.0 (323 行) は当時の portable 非対応という履歴。
  過去の事実は保持し、v5 の更新説明で有効化を示す。

### 17.4 検証

実行結果をこの節に追記する。製品/UI 実機、署名あり配布、VirusTotal は未実施。
§4.1 の深い data-dir の WebView 内部パス長は既存の検討事項。今回長パス保存の実機証拠はなく、通常の bundle 公開時の
パス長 gate と同じ検証済みとは扱わない。


現時点の自動検証 (対象は HEAD `ea813e726` からの未コミット F4 差分、`CARGO_BUILD_JOBS=6`、`MSBUILDDISABLENODEREUSE=1`):

- `cargo fmt` (引数なし) と `cargo fmt --check`: 成功。
- 通常／`--features portable` の `cargo check -p mimageviewer --bin mimageviewer-core`: 成功。
- `cargo test -p mimageviewer-mcp`: 68 件中 66 成功、2 失敗。追加 BOM 回帰は成功。
  失敗は既存の `real_pipe_cancel_reaches_core_while_stdio_stdout_is_blocked` と
  `real_pipe_receives_cancel_while_hello_or_tool_response_is_withheld`。いずれも fixture の named pipe client open が
  sandbox の `raw_os_error=Some(5)` (アクセス拒否) で失敗しており、BOM／製品の不具合とは判定しない。外部で再実行が必要。
- `scripts/test-effetune-distribution.ps1`: 成功。portable コピーの成功と改変／余分なファイル／欠落の拒否を追加。
- `check-vcrt-pe-dependencies.ps1 -SelfTest`: 成功。`check_ui_glyphs.py`: 危険な字形 0。
- vendor host の source identity と mIV Sound 原本の承認 manifest 照合: 成功 (0.15.0-miv.2)。
- `cargo nextest run -p mimageviewer --lib -E 'test(/effetune|portable|vst3/)' --no-fail-fast --no-tests fail`:
  201/201 成功、16,106 skipped、実行6.569秒 (コンパイル3分31秒)。`target/f4-related.log`。
  この後の変更は host 欠落時の案内とコメント・整形・同義のテスト整理だけ。関連経路の成功証拠は有効。
- 引数なし `scripts/test-focused.ps1`: 共有ファイル／docs／scripts を検出し exit 2。テスト実行 0 であり成功扱いにしない。
  `target/f4-focused-selection.log`。限定した -Path と広い gate を別に記録する。

- portable 関連＋About＋version highlights の初回: 236 件中 230 成功、6 失敗 (`target/f4-related-portable.log`)。
  toolbar 3 件の旧非表示期待を更新し、フォント未設定の portable 設定 fixture に製品と同じ日本語フォントを設定した。
  世代再公開テスト 1 件は portable で存在しない経路が前提なので、通常版の配置方式のテストとして cfg を明示した。
  代わりに flat bundle の既存解決テストは portable でも維持する。
  VST picker 1 件は実行体隣に host が無く機能が正しく無効化されたため、検証済み vendor host と公式 `vcrt/` を
  `target/debug/deps/` に配置して portable の配布条件を満たす (ファイル配置だけで起動しない)。
  以降の portable 関連回帰・snapshot はこの配置条件で実行する。テストのために製品の能力判定を迂回しない。

- portable 再検証: `target/f4-related-portable-final.log`、236/236 成功、16,040 skipped、実行7.661秒。
  前項6件の各原因を是正した同じフィルタであり、失敗テストの黙った除外・retryは行わない。
  世代公開経路を対象外とした1件に代わり、既存の toolbar retry UI のテストも portable で実行する。
- `cargo test -p mimageviewer --test ui_snapshot effetune --features portable`: 5/5 成功、231 filtered、
  `target/f4-ui-portable.log`。既存の明暗設定3枚・toolbar tooltip2枚と一致し、PNGの更新なし。
  About の明暗/狭幅2枚は上の236件に含む。設定3枚とAbout2枚を目視し、折り返し後も全文が収まることを確認した。
- `build-portable.ps1 -KeepRunning` (`-Sign` なし): cargo exit 101、`target/f4-build-portable.log`。
  VLM は現ソースの既存成果物を再利用、VST3 host identity も成功したが、専用 target-portable の cold build で
  `turbojpeg-sys 1.2.0` の `cmake --build ... --target install --config Release --parallel 6` が exit 1。
  package/stage/copy/PE gate/zip 作成へは到達せず、検証用 portable binary と zip は未生成。
  同じ CMake build を診断出力で一度だけ確認した (`target/f4-turbojpeg-diagnostic.log`、exit 1)。
  MSBuild の INSTALL/ResolveProjectReferences と ALL_BUILD が失敗と記録される一方、末尾は警告0・エラー0で、
  このログだけでは具体的な失敗原因を特定できない。アクセス拒否と断定しない。ソース／ビルド設定を回避変更せず、
  設計担当が sandbox 外で同じ署名なしビルドを実行し、zip 内の以下を確認する。

  ```text
  mimageviewer-vst3-host.exe
  effetune/VERSION
  effetune/mIV Sound.vst3/Contents/x86_64-win/mIV Sound.vst3
  effetune/mIV Sound.vst3/Contents/Resources/... (通知と全リソース)
  vcrt/{msvcp140.dll,msvcp140_1.dll,vcruntime140.dll,vcruntime140_1.dll}
  {msvcp140.dll,msvcp140_1.dll,vcruntime140.dll,vcruntime140_1.dll} (ルートにも維持)
  ```

  上は期待する配置であり、今回 zip の実物を検証した一覧ではない。
  外部での再実行は `.\scripts\build-portable.ps1 -KeepRunning`、配布用の署名ありは既存の
  `.\scripts\build-dist.ps1 -PreserveRuntime` の署名ゲートから行う。

- `test-focused.ps1 -Path @('src/ui_dialogs/about.rs','src/version_highlights.rs','src/ui_main.rs') -Features pack-build-tools`:
  通常構成で About 7/7、version highlights 28/28、ui_main 387/387 成功 (計422件)。
  `target/f4-focused-final.log` と各 `target/test-focused/runs/` の command/JUnit/stdout/stderr。
- 最終 `cargo fmt --check`・`check_ui_glyphs.py`・`git diff --check`: exit 0、危険な字形0。
  `target/f4-{fmt,glyph,diff}-final.log`。
- zip build が依存の CMake で停止するため、実 asset の配布配置だけを独立に確認した。
  承認済み vendor の host・bundle・CRT (ルート4本＋vcrt/4本) を `target/f4-portable-static-layout/` に配置し、
  `Assert-MivEffetunePortablePackage` による全ファイル集合/hash照合が成功。
  `check-vcrt-pe-dependencies.ps1 -InputPaths <この配置> -RequireCompanionRuntime` も成功 (canonical runtime4本、PE10本)。
  証拠は `target/f4-portable-static-pe.json`。さらに `vcrt/msvcp140_1.dll` だけを一時的に外し、
  ルートの同名DLLがあっても `runtime file is missing: .../vcrt/msvcp140_1.dll` で拒否することを確認し、元の同じDLLを戻した。
  製品の起動・プラグインのロードはしていない。この検査は core／他の companion／zip 全体／署名ありの配布を代替しない。

- 最終 `test-full.ps1 -SuppressCrashDialogs`: workspace の nextest は18,278件を完走し、
  18,273成功・5失敗・ignored77、実行1004.958秒、exit100。`target/f4-full.log`、
  `target/f4-full-workspace-junit.xml` (他の default profile の実行で上書きされないよう保存)。
  失敗の4件は実named pipe のアクセス拒否 (OS error5):
  `agent_ipc::pipe::tests::shutdown_interrupts_an_idle_connected_reader_without_retry`、
  `agent_ipc::tests::stdio_exe_uses_real_core_fixture_handlers`、上記MCPの2件。
  もう1件は今回未変更の `ui_adjustment_panel::local_adjust_segmentation_tests::full_mask_with_large_subtract_preview_completes_quickly` で、
  100ms未満の閾値に対し100.2774ms。全体終了後に同じtest/pack-build-toolsでこの1件だけを
  `--test-threads 1 --retries 0` で一度確認し成功 (`target/f4-mask-isolated.log`)。
  単独成功で全体の失敗を消さず、閾値・製品コードの変更や自動retryはしていない。
  workspace段が非ゼロのため、後続のworkspace doctestとstandalone vendor graphは未実行。全体gateは未達として引き継ぐ。
- full の通常構成 `ui_snapshot` は236/236成功 (JUnitでも確認)。音響調整の5枚もすべて成功し、PNG更新なし。
- 追加の `cargo test -p mimageviewer --test ui_snapshot toolbar --features portable`: 6/6成功、
  230 filtered、`target/f4-ui-toolbar-portable.log`。portable のtoolbar画像も既存と一致し、PNG更新なし。

- 最終ソースで通常／portable の core check を再確認し、両方 exit0。
  `target/f4-check-final.log` (19.59秒)、`target/f4-check-portable-final.log` (18.49秒)。

### 17.5 引き継ぎ

未コミットのまま ClaudeCode の設計／独立レビュー・受け入れへ渡す。
残るのは sandbox 外での named pipe 4件の確認、全体gateの未実行段、依存のnative build失敗を解消した
portable zip実物の生成・内容確認、署名あり配布とVirusTotal (送信ごとの了承)、WebView2を含む実機確認。
今回の変更用の確認binary/zipはnative依存のbuild失敗により用意できていない。古い通常版や別flavorのbinaryで代用しない。
深いdata-dirのWebView保存領域の長パスの実機証拠も未取得 (§4.1)。公開文書は §17.3 の一覧を F3 と統合する。


実機確認では、音響調整ボタン・設定検索・About の表示、動画の初回自動表示、Now Playing、
ユーザー VST のスキャン／追加を確認する。mIV Sound のプリセットと WebView の設定を保存して再起動し、
`data/effetune/{plugin,webview}` に残り、旧共有 APPDATA を取り込まないことを確認する。
エージェントが操作する場合は既存の使い捨て portable／明示了承の検証枠に従い、今回の依頼から起動を推測しない。

## 18. F3 の実装記録 (2026-11-03)

対象: `sound-f3`（`v5-integration` の `ea813e726` から分岐）。実装・執筆は Codex、設計・検収は ClaudeCode。
文書と Python 生成器だけの作業。Rust のビルド・テスト、製品の起動、コミットは行っていない。

### 18.1 生成器と公開文書

- `scripts/gen-effetune-docs.py` は `config/miv-sound.rs` の `VERSION` に `v` を付けた版を公開 URL に使う。
  現在は `manual/sound/v0.15.0-miv.2/`。上流資料の版 `DOCS_VERSION=v0.15.0` とは分け、
  snapshot の `SOURCE.md` の `mIV Sound` / `Docs version` とそれぞれ照合する。
  `DOCS_VERSION` の F3 待ちコメントと、生成器・説明書更新手順の F3 待ち記述を更新した。
- 本文・title・description は完全一致の訂正を適用した後で EffeTune → mIV Sound に置換する。
  上流のクレジットは後から付け、EffeTune / EffeTune Mixwright、Frieve、MIT を残す。LICENSE の全文は不変。
  URL 共有の送り先は上流の Web アプリであり、「mIV Sound Web アプリ」と誤記しないよう訂正文を調整した。
- 日本語 snapshot `c506bbab8a3dcd75bc5049ebb9b92572b526c557` の全 Markdown・LICENSE・4画像を
  `G:\home\miv-sound\external\effetune` とバイト照合し、一致した。原文と画像は変更せず、現在版の `SOURCE.md` の対応情報だけ更新した。
- `selection.json` の完全な採否台帳と README の見出し選別を維持する。内蔵プレーヤー、音楽ライブラリ、
  LAN リモート操作、MCP、ブラウザ拡張、CUE、デスクトップだけの設定は取り込まない。
  コントローラーの再生操作説明を除き、エフェクト・自動化・全体バイパス・A/B・プリセット操作を残した。
- Counter の追加操作と Counter Gallery を除いた。原文には Counter の専用見出しがないため、完全一致の
  段落に開始見出しを、続く Lyrics に終了境界となる見出しを足し、既存の `remove_section` で Counter の全設定を一括削除した。
  各アンカーは従来どおり一意一致を要求し、削除後のフラグメントも検査する。
- Lyrics / Lyric Stage と Cinema Strip の歌詞を説明し、LRC・埋め込み歌詞の優先順位、再生への追従、Remote では
  歌詞非表示、行クリックでシークしないことを反映した。初回の mIV Original、起動時の「前回の表示 (デフォルト)」、
  新規 Volume の 0 dB も反映した。実 UI は参照先の mIV と派生版のコード・日本語 locale で確認した。
- `manual/effetune.html`、settings・music・video・目次、製品ページ、privacy 日英、installer/readme を更新した。
  mIV data_dir 内の保存、旧共通先から一度だけコピーして原本を残すこと、DAW / デスクトップ版との自動共有をせず
  バックアップで書き出し・読み込みすることを説明する。ユーザー VST の独自の保存先とは区別した。
  旧 `effetune.html` は外部リンク・検索とプラグインのヘルプを維持するため改名しない。
- マニュアル33ページのサイドバーを「音響調整」と `sound/index.html` に変更した。
  利用者の「更新履歴は変えない」を優先し、`manual/changelog.html` はサイドバーを含め変更していない。
  その旧説明書リンクは301で到達する。`CHANGELOG.md` と過去の版の実装・検証記録も書き換えていない。
- integration-plan（§0・§5.1・§7・§10〜10.6・§17.4〜17.5）、now-playing-plan §1、release-checklist、
  release-operations、native-dependencies、portable-build-plan、overrides/README に本計画を正本として参照させた。
  過去の無改変版の記録と現在の手順を区別した。

### 18.2 URL と検証

- 新生成物は133 HTML（カテゴリ・ガイド・目次・license 20、個別エフェクト113）＋4画像＝137ファイルと入口1本。
  `.gitattributes` に `sound/**/*.html` の LF 指定を追加した。
- 旧 `manual/effetune/v0.15.0/` の133 HTML＋4画像の全137ファイルに同名の新転送先があることを確認して、
  入口1本と合わせ138生成ファイルを撤去した。ディレクトリ・ファイルの再解析ポイントと生成印を確認し、未知のものは削除しなかった。
- `.htaccess` の生成ブロックは301の規則3本（旧 EffeTune の全版、旧入口、Sound の他版）。
  旧公開138 URL（HTML134・画像4）と、旧ディレクトリ入口の末尾 `/` 有無を扱う。
  他版にも同じ規則を適用し、同名ファイルが無ければ現在の目次へ送る。現在の Sound 版や案内ページには転送を掛けない。
  `--check` は旧 Sound 版に加え、旧 `manual/effetune/` の残存も拒否する。生成器は自動削除しない。
- `python scripts/test_gen_effetune_docs.py`: **33件成功**。版の別々の照合、クレジットと原文保持、
  歌詞・既定・保存先・Counter 除去、全生成ファイルと旧版の転送、旧ディレクトリ残存拒否を含む。
- `python scripts/gen-effetune-docs.py --check`: **137ファイル＋入口＋301が一致**。
- 公開マニュアル全体・製品ページ・privacy の **206ページ、相対リンクと画像等7,893件、欠落0**。
  変更しない更新履歴の旧リンク1件も301で到達する。フラグメントも照合した。
- `python scripts/check_site_cards.py`: **52枚、超過0**。
- `python scripts/gen-sitemap-xml.py` で再生成し、`--check`: **216 URL 一致**。旧生成 URL は含まれない。
- `git diff --check`: **成功**。更新履歴2ファイルの差分はない。
- 独立レビュー（GPT-6.1 Sol / xhigh）は、起動時表示の設定場所が「表示」ではなく「起動」であると指摘した。
  案内ページ・override・生成ページを訂正し、生成回帰に追加した。ほかの実質的指摘はなかった。
  Apache 実サーバへの公開・HTTP応答の実測は行わず、規則のパターンと条件を模擬して検証した。

### 18.3 F4 の取り込み時に揃える箇所（F3 ではポータブルの記述を維持）

| 場所 | F4 後の照合内容 |
| --- | --- |
| `manual/effetune.html#open`、`#storage` | 「ポータブル版では音響調整を利用できません」を外す段階で、`data/effetune/` と初回移行の対象外条件を説明する |
| `manual/settings.html` の動画・音声 / 音響調整の3段落 | 入力ピーク保護、タスクバー、最小化中表示の「ポータブル版には表示されません」を UI・検索の解禁と合わせる。自動表示設定の適用範囲も確認する |
| `privacy.html` 日英の mIV Sound 保存先の info-box | 音響調整の利用不可を直し、ポータブルは `data/effetune/`、追加したユーザー VST の保存先・通信は別であることを説明する |
| 製品ページ `index.html` のダウンロード比較表 | VST3 プラグインのポータブル「非対応」を同梱 host と実際の機能に合わせる |
| 同ページの mIV Sound / VST3 SDK クレジット | 「単体exe版・インストーラ版」の範囲と「ポータブル版は mIV Sound と VST3 ホストを同梱しません」を通知全文の同梱と合わせる |
| `docs/effetune-integration-plan.md` §7・§10.1・§17.5 | 旧版の非同梱理由・決定の履歴を保ち、現行 F4 仕様への案内を更新する |
| `docs/release-checklist.md` Distribution、Phase 2 の署名・配布検査 | host / bundle 非同梱・UI 非表示の境界、ポータブルの APPDATA 不使用の範囲を合わせ、§6 の署名・VirusTotal（送信ごとに了承）の確認を加える |
| `docs/release-operations.md` のポータブル誤検出と非同梱の節 | 過去の未署名 host の事故を履歴として残し、署名した host と plugin の再同梱の現行手順を示す |
| `docs/portable-build-plan.md` §2・§4.7・§4.8・§8・§9 | 配布レイアウト、host 非同梱・自動無効化、診断 smoke の制限、確認項目と APPDATA 不使用の範囲を合わせる |

### 18.4 判断と検収上の注意

- URL の版は派生版の `VERSION`、上流資料の版は `DOCS_VERSION` と分けた。同じ上流版でも派生版の
  挙動が変わるためで、対応を `SOURCE.md` に明示して付け替えを検査する。案内ページ自体の URL は維持した。
- Counter は今回の F3 指示どおり除去した。一方、参照先 `G:\home\miv-sound` の Counter 関連コードは
  独立レビュー中に並行更新されていた。将来の Counter 復帰・候補版変更は設計担当が採否を確定してから文書と版を揃える。
  この作業は外部リポジトリを変更しておらず、並行更新を承認済み `0.15.0-miv.2` の仕様として採用していない。
- F4 を反映していないこの差分を最終公開文書とせず、§18.3 を統合時に照合する。更新履歴の執筆と公開は設計担当へ引き継ぐ。


## 19. F3・F4 の統合と 0.15.0-miv.3 の文書

2026-11-03。対象は `v5-integration`、開始時 HEAD `55015b2e6`。
文書と Python 生成器・生成回帰のみの執筆作業。mIV Sound の参照は `8059d68` の
`README.md`・`docs/host-now-playing.md` と生成器・上流 UI の文字列。
`config/miv-sound.rs` の `VERSION = "0.15.0-miv.3"` は設計担当の作業中の変更として読み取り、編集していない。

### 19.1 ポータブル版の説明統一

- §17.3・§18.3 の一覧を照合し、製品ページの比較表・同梱クレジット、privacy 日英、
  `manual/effetune.html` の開き方・保存先、`manual/settings.html` の音響調整設定を更新した。
  音響調整とユーザー VST を利用でき、設定・検索・自動表示も通常版と共通であることに揃えた。
- 音響調整は exe 隣の `data/effetune/{plugin,webview}` に保存し、旧共有 APPDATA からは
  引き継がない。通常版の初回コピーとは区別した。ユーザー VST が独自に APPDATA 等へ保存する
  動作は mIV から止められないことを明記した。privacy の通信節も各プラグインの動作と区別した。
- `installer/readme_portable.txt` の非対応表記を撤去し、同梱ファイル・ライセンス・利用条件を追加。
  「システム領域には一切書き込まない」「フォルダ削除で完全に消える」は、一時ファイル、
  本棚や書き出した作品、ユーザー VST の独自保存、AI アプリ側の登録と両立しないため範囲を訂正した。
  通信を列挙した「だけ」も、ブラウザ起動・VST・リモート配信を踏まえて訂正した。
- `installer/readme.txt` とルート README も保存・引き継ぎ・削除範囲を照合した。
  `effetune-integration-plan.md` §7・§10.1・§17.5 には現行の F4 仕様を示し、当時の非同梱決定・
  実装試験の記録は履歴として残した。release-checklist、release-operations、portable-build-plan の
  現行手順・参照先も合わせた。F4 ですでに更新された配布レイアウト・署名・診断 smoke・検査手順は維持した。
- 公開 HTML・配布 readme・README 全体を再検索し、現行の音響調整/VST の portable 非対応説明と
  miv.2 へのリンクが残っていないことを確認した。過去の `manual/changelog.html` と `CHANGELOG.md` は変更していない。

### 19.2 Counter と生成説明書

- §8 の初期除外案・§18 の F3 時点の除外記録に対し、利用者が指定した mIV Sound `8059d68`
  (`0.15.0-miv.3`) の復帰仕様を文書へ反映した。ホストの実装変更や新たな実機同期測定は行っていない。
- `visualizer.json` の Counter 節削除・Counter Gallery 削除・プリセット数を7にする訂正を撤去し、
  追加一覧、専用見出しと全表示設定、Counter Gallery と8種類の説明を戻した。
  Counter は歌詞と同じ mIV の再生位置を使い、歌詞なしの曲でも動く。一時停止で止まり、
  シーク・速度・曲の切替・ループに追従する。停止・Remote 等の位置なしは0、クリックでリセットもシークもしない。
  番号は00。上流の内蔵プレーヤー・外部入力用経過時間・DAW の project time を動作説明に流用しない。
- 採否台帳・overrides/README・生成回帰を更新し、生成器の目次と mIV の案内ページから Counter 節へリンクした。
  上流 snapshot の本文・LICENSE・画像は不変で、現在の `c506bbab/SOURCE.md` の対応版だけ miv.3 に更新した。
  ほかの snapshot の SOURCE.md は過去版の由来なので変更していない。
- `manual/sound/v0.15.0-miv.3/` に133 HTML＋4画像を生成。miv.2 の137生成ファイルは、
  絶対パス・再解析ポイント不在・生成印・ファイル集合・画像一致を確認して削除した。
  miv.2 専用の転送は追加していない。既存の他版向け共通規則は維持し、旧 `manual/effetune/v0.15.0/` と
  旧入口の301を miv.3 へ変更。入口・サイドバー・相互リンク・canonical・sitemap も揃えた。
- テストの一時出力は `target/effetune-docs-tests` から作業ツリー直下の専用一時フォルダへ移し、終了時に削除する。
  今回の設計担当の候補ビルドと `target/` を共有しない。

### 19.3 検証と引き継ぎ

- `python scripts/test_gen_effetune_docs.py`: **33件成功**。Counter の仕様・全設定・Gallery・追加一覧、
  版の別照合、生成物一致、旧公開137ファイルと入口・他版の301・現在版の転送ループ不在を含む。
  最初の実行は Gallery 復帰後も「7種類」を期待する既存1件が失敗し、8種類へ更新後に全件成功した。
- `python scripts/gen-effetune-docs.py --check`: **137ファイル＋入口＋301が一致**。
- 公開マニュアル全体・製品ページ・privacy の **206ページ、相対リンク・画像等7,897件、欠落0**。
  フラグメントを照合し、更新履歴に残る旧説明書リンク1件も実際の `.htaccess` の規則を用いて解決した。
  Apache 実サーバの HTTP 応答は未測定。
- `python scripts/check_site_cards.py`: **52枚、超過0**。
- `python scripts/gen-sitemap-xml.py` で再生成し、`--check`: **216 URL 一致**。miv.2 の URL は残っていない。
- `git diff --check`: **成功**。UI 名は mIV の `preferences/pages.rs`・検索文字列、
  mIV Sound の生成器と日本語 locale で確認した。
- Rust/cargo のビルド・テスト、製品の起動、署名・候補承認・公開・コミットは行っていない。
  `target/` と実際の `config/miv-sound.rs` は編集していない。候補のビルド・承認とコミットは設計担当へ引き継ぐ。

### 19.4 0.15.0-miv.4 と公開ソースへのリンク (2026-11-04)

対象は `v5-integration`、開始時 HEAD `83a50d7c4`。利用者が指定した mIV Sound `499ef51`
(`0.15.0-miv.4`) のリポジトリ公開とリンク変更に合わせた、文書と Python 生成器・生成回帰だけの更新。
`config/miv-sound.rs` の未コミットの版更新は設計担当の変更としてそのまま利用し、編集していない。

- `c506bbab/SOURCE.md` の対応版を miv.4 に更新し、派生版のソース公開先
  <https://github.com/MikageSawatari/miv-sound> を追記した。上流説明書は同じ v0.15.0 で、
  原文・LICENSE・画像と、過去 snapshot の SOURCE.md は変更していない。
- 生成器で `manual/sound/v0.15.0-miv.4/` に133 HTML＋4画像を作り直した。
  miv.3 の137ファイルは、絶対パス・再解析ポイント不在・追跡ファイル集合・HEAD との一致・生成印・
  画像一致を確認して削除した。未公開の miv.3 専用転送は追加せず、既存の他版向け共通規則を維持した。
  旧 `manual/effetune/v0.15.0/` からの301、入口、canonical、案内ページの相互リンクとサイトマップを miv.4 に揃えた。
  サイドバーは既存の版非依存入口 `sound/index.html` を維持し、生成ページ内のリンクも検証した。
- `manual/effetune.html` に「mIV Sound のソース」を追加し、EffeTune / EffeTune Mixwright の GitHub は
  「元にしたソフト」として残した。生成説明書には派生版ソースへのリンクを転載注記に追加した。
  原作・作者・MIT のクレジットと原文ドキュメントへのリンク、ライセンス全文は維持する。
  生成本文に Mixwright をこの派生版のリポジトリとして指す箇所はなかった。
- 製品ページの mIV Sound クレジットと、privacy の日英の派生版・保存先説明にもソース公開先を追記した。
  カード本文や通信・保存動作の説明は変更していない。overrides/README の現行版と更新手順の説明も揃えた。
- `python scripts/test_gen_effetune_docs.py`: **33件成功**。現行版の生成物一致、旧版との対応違いの拒否、
  派生版ソースと上流原文リンクの併存、旧 EffeTune・Sound 各版の301と現行版の転送ループ不在を確認した。
- `python scripts/gen-effetune-docs.py --check`: **137ファイル＋入口＋301が一致**。
  `python scripts/gen-sitemap-xml.py` で再生成後、`--check`: **216 URL 一致**。
  公開ツリーとサイトマップに miv.3 の URL は残っていない。
- 公開マニュアル全体・製品ページ・privacy の **206ページ、相対リンク・画像等7,897件、欠落0**。
  フラグメントも照合し、更新履歴に残る旧説明書リンク1件は実際の `.htaccess` の規則で解決した。
  Apache 実サーバの HTTP 応答は未測定。
- `python scripts/check_site_cards.py`: **52枚、超過0**。`git diff --check`: **成功**。
  cargo のビルド・テスト、製品起動、コミット・公開は行っていない。`target/` と実際の
  `config/miv-sound.rs` には触れず、候補のビルド・承認は設計担当へ引き継ぐ。

## 20. 0.17.0-miv.1 への更新 (2026-11-11)

対象は `feat-755-miv-sound`。説明書・生成器・生成回帰だけを更新した。
設計担当が更新済みの `config/miv-sound.rs` はそのまま利用し、編集していない。

- 新しい snapshot は `5ffca1b31e8a74ada7140aefd0c9c9fe4b7740da`。
  Mixwright v0.17.0 release `60c7629f8bc6e848995bca4d9dd754f8600c069a` の
  `external/effetune` に対応し、`SOURCE.md` に派生版 `0.17.0-miv.1` と説明書 `v0.17.0` を記録した。
  日本語原文30ファイルは参照先の上流作業ツリーとバイト一致し、LICENSE・4画像は旧 snapshot と一致した。
  上流原文と旧 snapshot は変更していない。
- `mastering-presets.md` は、同梱の System Presets > Mastering を使う再生音の調整として採用。
  10種類のチェーンと音量調整・制限事項は残し、オフライン出力の設定とファイル処理の手順・書き出し案内は外した。
  README の新しいリンクも、選び方と入力レベルの説明に訂正した。
- 一致しなくなった4規則のうち、SoundFont の取込、Visualizer の追加一覧、共通プリセット数を新原文へ移した。
  容量上限を変えた後の再取込指示は上流から消えたため、その旧補正を削除し、新しいサンプルキャッシュの説明を採用した。
  SoundFont の登録・原本参照・バックアップ範囲は維持し、SF2/SF3 にも表記を広げた。
- SoundFont Note Player の改名後も `others-sfz-note-player.html` を維持する。
  空の旧アンカーを安全に変換してから h2 へ移し、ID の重複を除いた。
  mIV の `plugin_loader.cpp` は MIDI 音符イベントを渡さないため、SoundFont Player の節を見出し選別で除外し、
  一覧と案内文、検索用 title / description も完全一致の規則で外した。選別で外れるカテゴリ導入は一覧前へ戻した。
  `replace_metadata` を追加し、本文と同様に欠落・不一致・重複の訂正を拒否する。
- Visualizer の追加一覧から Video / Playback Control / Seek Bar / Track Information を除き、
  再生操作・外観設定のまとまりは、完全一致で節境界を作って `remove_section` で除外した。
  AirPlay の時計・ネットワーク曲情報、MIDI/WRD/MusicXML歌詞、MIDI色と拍の説明も除外・訂正した。
  MIDI の表示節は「ホストから音符・イベントを受け取らない」と明記した注記へ置き換えた。
  Groove Lounge / Listening Room / MIDI Monitor は選べるレイアウトとして残し、再生操作やMIDI再生の説明を訂正した。
  Lyrics / Counter、Drums / Key / Chord と音声解析の新機能は残した。
  DAW の別クラス Mixwright Instrument を案内する原文は今回の snapshot にはなく、生成回帰で混入を検査する。
- `manual/sound/` に134 HTML＋4画像を再生成。既存の固定 URL・旧版301を維持し、新ガイドだけを追加した。
  sitemap は217 URLへ再生成した。指定の公開5ファイルと `native-dependencies.md` に更新対象の `0.15.0` 表記はなかった。
- 検証: `test_gen_effetune_docs.py` **40件成功**、生成器 `--check` **138ファイル＋301一致**、
  sitemap `--check` **217 URL一致**、`check_site_cards.py` **53枚・超過0**、
  `check_ui_glyphs.py` **問題0**、`git diff --check` **成功**。
  新しい除外・採用、旧 URL、メタ情報の一意一致、旧 snapshot の版付け替え拒否を回帰検査に含めた。
  cargo のビルド・テスト、製品の起動、コミットは行っていない。`target/`・`vendor/` には触れていない。
  本体の候補ビルド・承認と、コミット後の sitemap の日付確定は設計担当へ引き継ぐ。

### 20.1 独立レビューの P3 訂正 (2026-11-12)

- `analyzer.json` の `scope_heading_id` と完全一致の HTML 訂正で、Note Spectrogram の新しい
  「制限事項」を `note-spectrogram-limitations`、Rhythm Analyzer の既存節を従来の `制限事項` にした。
  同名見出し追加による自動採番のずれを補正し、旧フラグメントがテンポ・拍の制限事項を指すことを回帰検査に追加した。
- `7e38bde18` の旧生成 HTML 全133ページを `git show` で比較し、既存644 IDに欠落がないことを確認した。
  ほかに変更された既存 ID はなかった。`sfz-note-player` は同じ音源機能の公開 ID として維持し、表示名だけが改名されている。
  新規の `mastering-presets.html` は旧版に対応ページがない。
- MIDI Monitor の「ホストから受け取った内容」を「mImageViewer で再生中の曲の情報と再生位置、21:9では歌詞」へ訂正した。
  `now_playing_notify.cpp` の曲名・アルバム・アーティスト・歌詞と再生位置の通知を照合した。
  新しい補正文も確認し、MIDI節の注記をデータ受け渡しの説明から、演奏情報を表示しないという利用者向けの説明へ揃えた。
- 生成 HTML 3ページを再生成。`test_gen_effetune_docs.py` **41件成功**、生成器 `--check` **138ファイル＋301一致**、
  `check_site_cards.py` **53枚・超過0**、`git diff --check` **成功**。
  sitemap・上流 snapshot・`target/`・`vendor/` は変更せず、コミットは行っていない。

### 20.2 派生版の取り込みと候補 (2026-11-12、設計担当)

- 派生版 `G:\home\miv-sound` のブランチ `miv-0.17`: 上流 v0.17.0 (`60c7629`) の merge `992f200`、
  独立レビュー (GPT-6.1 Sol / xhigh) の P2 修正 `459a5dc`。再レビューは ACCEPT。
  衝突は 11 ファイル 20 箇所。派生版の名称・クラス ID・保存先・歌詞と再生時計・Last view・mIV Original は維持した。
- 上流 v0.17.0 で増えた **Instrument クラス (`kInstrumentId`) は登録しない**。mIV はエフェクトだけを使い、
  派生版は上流のクラス ID・製品名を出さない (§3)。内部の音源処理はコンパイルしたまま残す。
- mIV の host は MIDI を渡さない (イベントバスを有効にせず、空のイベント一覧を渡す)。そのため
  Visualizer の MIDI 表示は、実際に MIDI が届いた後にだけ使う (上流は SoundFont Player がパイプラインにあるだけで
  MIDI 表示に切り替え、mIV Original の Notes が空になっていた。レビュー P2)。MIDI で鳴らす SoundFont Player は
  追加一覧と検索から外し、保存済みのパイプラインからは読み込める。SoundFont Note Player (旧 SFZ Note Player) は使える。
- 上流の Space キーの転送 (`vst_forwardHostSpace`) は残す。mIV の host の子窓は既定の処理に渡すだけで、
  再生は切り替わらない (0.15.0-miv.7 でもプラグインの窓の Space は何もしなかった)。mIV の再生へつなぐのは別の機能追加。
- 候補 `93c07e961a200f901ad4f8df6335c20bf99b1c3a1da4f5a8f403a5fccc4c55ca`: ctest 138/138 成功。
  1 回目の ctest では `effetune_plugin_processing_lifecycle_tests` が高負荷で 300 秒のタイムアウトになった。
  原因は、高負荷のときテスト終了時に WebView2 のブラウザプロセス (6 本) が残り、テストがその終了を待ち続けること。
  0.15.0-miv.7 の同じテストでも同じ負荷 (6 本同時) で 6 本中 4 本が止まる既存の問題で、今回の退行ではない。
  製品で窓を閉じた後にブラウザプロセスが残るかは未調査 (別項目の候補)。

### 20.3 旧名の段の見出しの修正 (2026-11-13、設計担当)

- サブ PC 担当の実機確認 (依頼 37、候補 `93c07e96…55ca`) で、0.15.0-miv.7 で追加した「SFZ Note Player」の段は
  新しい部品として動いたが、見出しが旧名のまま残り、保存し直しても直らなかった。旧名だとその段の「?」
  (説明書を開く) も効かない (0.15 では開いた)。上流の復元処理 (`applySerializedState`) が保存名をそのまま
  `plugin.name` に入れる、上流の素の挙動 (コード調査)。
- 修正は派生版 `e96bd95`。`tools/build-ui-assets.mjs` で、部品を作るときの旧名→新名の読み替え
  (`resolvePluginName`) を復元の 2 か所 (短い形式・長い形式) にも通す。上流のファイルは変えない。
  ほかの復元経路 (起動時・元に戻す・プリセット・貼り付け・A/B の複製・mIV Sound の状態からの復元) は
  すべてこの処理を通る。
- 状態ファイルは、ホストが状態を読み込んだ直後の組み直しで、使用中のパイプラインの段が新しい名前で
  保存される。使っていない A/B の片側は同期されるまで旧名のまま残ることがあるが、読み込めば見出しは新しい名前になる。
- **前の版へ戻したときの扱い (判断)**: 修正後の 0.17 で保存すると、引き継いだ段も新しい名前で保存され、
  0.15.0-miv.7 へ戻すとその段は作れない (起動時に「一部のエフェクトを使えない」として外れる)。
  独立レビュー (GPT-6.1 Sol / xhigh) の P2。修正前の 0.17 は旧名を書き戻していたので、偶然 0.15 でも読めていた。
  ただし 0.17 で新しく追加した SoundFont Note Player の段は、修正の有無にかかわらず 0.15 では読めない。
  派生版の保存互換の文書 (`json-storage-compatibility.md` の「再保存と旧版への持ち戻しで変わる点」6) も、
  新しいエフェクトを旧版が実行できることまでは保証していない。表示名と保存名を分けて旧版向けの名前を
  書き続けると、同じ部品に 2 つの名前を持つ状態が増えるので採らない。すべての段を同じ規則
  (0.17 で保存した SoundFont Note Player の段は 0.15 では読めない) にそろえる。
  **利用者決定 (2026-11-14、統括経由)**: 推奨どおり。すべての段を新しい名前で保存し、0.15 へ戻したときの互換は保証しない。
- **ユーザープリセットの段名 (仕様)**: ユーザープリセット (`effetune_presets.json`) に旧名で保存された段は、
  プリセットを読み込むだけではファイル上の名前が旧名のまま残る。読み込んだ段の見出しは新しい名前になり、
  動作も変わらないので、ファイルの書き換えはしない (サブ PC 担当の実機確認、依頼 37b)。
- サブ PC 担当の実機確認 (依頼 37b、候補 `a4bb8a04…9a91d`) で、旧名の段は開いた直後・プリセット読み込み後・再起動後の
  いずれも「SoundFont Note Player」と表示され、「?」も開き、状態ファイルも新しい名前になった。
  利用者の採用判断 (2026-11-14、統括経由) を受けて、この候補を 0.17.0-miv.1 として承認した。

## 21. 0.19.0-miv.1 への更新 (2026-11-26)

対象は `deps-903`（backlog §1.903）。この作業は説明書・公開文書・生成器と生成回帰の更新。
設計担当による `config/miv-sound.rs` の VERSION / UPSTREAM_TAG の変更を保持し、DOCS_VERSION を `v0.19.0` にした。

- 上流範囲は EffeTune Mixwright `v0.17.0` → `v0.19.0`（release `855ca5a9c931cfc67055c0f4aed77f157a0f7b38`）。
  派生版 `G:\home\miv-sound` の `miv-0.19` は merge `42c7d49`、後続修正 `346c8b0`。
  `external/effetune` は `0ffa5c709ed1f1c99e5c94149ccd45c15e501e9d`（EffeTune 2.19.0）。
  同commitの日本語原文・LICENSE・4画像を新 snapshot `third_party/effetune-docs/0ffa5c70/` に保存し、旧 snapshot は保持する。
  SOURCE.md に Mixwright release・submodule commit・mIV Sound `0.19.0-miv.1`・Docs version `v0.19.0` を記録した。
- **利用者決定 (2026-11-26、統括経由)**:
  1. 歌詞は派生版の方式を維持し、利用者から見える変更は行わない。
  2. **Headphone EQ は AutoEQ ダウンロードを含めて同梱する**。検索欄の初回フォーカスで
     `https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results/INDEX.md`、機種選択またはAutoEQリンク読込で測定CSVを取得する。
     本文なしのGETで、検索語は端末内で照合する。音声・設定・端末内のファイル名や内容は送らない。
     IPアドレスと通常のブラウザー要求情報（User-Agent、プラグインのlocal pageのOrigin / Referer）は通信先に伝わる。
     他のリポジトリ／サイトのリンクは拒否し、ローカル測定ファイルの読込も維持する。
  3. **Distortion Correction は追加候補から隠す**。必要な測定ページとマイクをmIV Soundは同梱しない。
     保存済みのものは読み込めるが「Measurement not available」と表示する。**Live Audio Send / Receive は引き続き除去する**。
     SoundFont Player の従来の扱いは維持する。
  4. **0.19 → 0.17 のダウングレード互換は保証しない**。15Band PEQにMaster gain (`mg`) が追加された。
     Master gainを変更したインスタンスに0.17の単体エフェクトプリセットを適用すると、現在のMaster gainが残る。
     この上流挙動・制限を採用し、旧プリセットの適用時にMaster gainをリセットする独自処理は加えない。
- 歌詞のmerge衝突では、上流の `EffeTune.NowPlayingLyrics` と ProcessContext による時計を派生版から除いた。
  mIVのbridgeのProcessContextはメディアの再生位置ではないため、従来の派生版の歌詞・時計を維持する。
  mIV host と `vst3-host` は変更しない。
- WebView CSP の外部接続許可の追加先はAutoEQだけ。文字列は
  `connect-src 'self' blob: https://raw.githubusercontent.com/jaakkopasanen/AutoEq/;`。
  `headphone_eq.js` の一覧fetch・CSV fetch・検索処理と `tools/build-ui-assets.mjs` のCSP・URL制限・placeholderを再確認した。
- 生成説明書はHeadphone EQを追加し、15Band PEQのMasterとPreamp読込を反映する。
  Distortion Correction・Live Audio Receive / Send、独立版のブラウザ曲情報・測定画面からのコピー操作は除外・訂正する。
  SoundFont Note Playerの旧公開URL、歌詞・Counter、既存フラグメントを維持する。
  privacyの日英に通信の契機・取得先・送信内容と、測定カーブの保存を追記する。
  製品ページの「安心して使えます」は今回も成立するため、カードは変更しない。
- 派生版の後続修正 (設計担当の実ビルドで判明): `801ca2a` (WebView smoke の `--distortion-measurement` の引数を派生版の解析へ戻す)。
- 候補: `b903e76a6b68f785aa3a96cb2b6b88eda34323305a918565bf65607d9f5e7334` (派生版 `801ca2a`、`scripts/build-miv-sound.ps1`、設計担当)。
- ctest: 139 件すべて成功 (同じ候補、設計担当が run-heavy 経由で実行)。
- 独立レビュー (gpt-6.1-sol / xhigh): 1 回目 REJECT (P1 lifecycle テストの残った assertion、P2 15Band PEQ の旧プリセット (上の 4 で受け入れ)、
  P3 CSP の置換が replace-once でない)。修正後の 2 回目は派生版の修正と本書・説明書・privacy を対象にし、説明書の目次の版番号の指摘
  (公開文書の規則と §1.737 の既存設計の食い違い、v5.7.0 から出荷済み) を別件に分けて ACCEPT。
- サブ PC の実機確認 (サブ PC 担当の観測、`C:\home\mimageviewer-subpc\deps903\results\notes.md`): A〜G は期待どおり。
  音を耳で聞く確認と一部の表示は未確認。観測のうち次の 2 つは設計担当がコードで仕様と判定した。
  Headphone EQ の目標名「<測定名> target」は、AutoEQ の CSV の target 列 (同じ測定元・測定機材の目標) を読む上流の作り。
  p37 を開いてレイテンシが 2 倍になったのは、U.Preset 一覧のダブルクリックがプリセットを置き換えず、Section 付きで
  末尾に追加するため (上流の `preset-manager.js`、0.17 から無変更)。SoundFont Note Player が 2 段になり、3967→7934 サンプルになった。
- 承認: 利用者の採用判断 (2026-11-26、統括経由。耳で聞く確認は未実施と明記して確認) を受け、候補 `b903e76a…7334` を
  `-Approve` した (0.19.0-miv.1、`third_party/miv-sound/0.19.0-miv.1/`、バックアップ `C:\home\mimageviewer_vendor_backup\miv-sound-0.19.0-miv.1\`)。
  派生版 `miv-0.19` は未 push (公開作業のときに push する)。
  2 回目の独立レビューまでの作業ではRust/C++のビルド・テスト、製品起動、コミットは行っていない。
- 文書の検証: `test_gen_effetune_docs.py` **44件成功**、生成器 `--check` **139ファイル＋301一致**、
  sitemap `--check` **220 URL一致**、`check_site_cards.py` **53枚・超過0**、`git diff --check` **成功**。
  既存134 HTMLの650 IDに欠落なし。新snapshotの日本語原文30ファイル・LICENSE・4画像は参照元とバイト一致。
  変更したテキストはUTF-8 BOMなし・改行混在なし。コミット後のsitemapの日付確定は設計担当へ引き継ぐ。

## 22. 上流の VST 3 の読み込み (デスクトップ版 v2.21.0) の扱い (2026-12-10 決定)

- 調査 (担当セッションがコードと差分を読んだもの、ビルド・実行は無し): `C:\home\mimageviewer-research\effetune-021\survey.md` (repo の外)。
- 上流のデスクトップ版 v2.21.0 の「インストール済みの VST 3 を処理の流れに入れる」機能は、Electron の main (`electron/plugin-host-*.cjs`) とネイティブ音声エンジンが起こす別プロセス (`native/audio-engine/plugin-host/`) で作られている。プラグイン版 (Mixwright、mIV Sound の直接の上流) の画面には入口 (`window.electronAPI.pluginHostV1`) が無く、0.21.0 へ上げても mIV Sound で VST 3 は使えるようにならない。
- mIV は同じ役割をユーザー VST チェーン (`crates/vst3-host` の bridge) で持っている。違いは順序だけ (mIV は「ユーザー VST → mIV Sound」で固定)。
- **利用者の決定 (2026-12-10): 今のまま** (利用者の言葉「今のままで」)。上流のホストを派生版へ移植しない。ユーザー VST の前後の位置の設定も、今は起票しない。
- 0.21.0 への更新 (Just Intonation・Headphone EQ の複数測定の合成・IR Reverb の安定化・診断情報の保存) は VST とは別件。試し merge で 14 ファイル 25 か所の衝突、手間は §21 と同程度。入れる版は未定 (v6.1 以降)。

## 23. 0.24.0-miv.1 への更新 (2026-12-25 着手、旧 backlog §1.1271)

状態 (2026-12-29): 0.24.0-miv.3 (23.17) は v6.8.0 で公開済み (派生版の枝 `miv-0.24`)。0.24.0-miv.4 (23.18) を承認し、v6.9 で出す。派生版の枝 `v69-spectrum-1376` は未 push。

23.1〜23.7 は、着手時に設計担当がソースと差分を読んだ結果 (2026-12-25、ビルド・実行・計測の前)。その後の結果は 23.9 以降。

### 23.1 範囲と試し merge

- 上流 `v0.19.0` → `v0.24.0` (`6046e6f`)。57 ファイル、+7,531 / -792。`external/effetune` は `87c8771a` (EffeTune 2.24.0、`dsp-v0.24.0`)、choc は `80dac825`。
- `miv-0.19` への試し merge は **17 ファイル・40 か所**の衝突 (0.23.0 は 17 ファイル・39 か所)。
  名称・版だけのもの 6 か所、テスト 18 か所、画面の生成と検査 (`tools/`) 8 か所、残り 8 か所が処理の中身。
  中身で重いのは次の 3 つ。
  1. `plugin_processor.cpp`: 上流が初期化を `initializeCore` / `startEditorRuntime` / `serviceControl` に分けた。派生版の保存先の検査と、WebView2 を作る前に行う初回起動の判定の順を保つ。
  2. `tools/build-ui-assets.mjs`: 上流が起動・音楽再生・Headphone EQ の置換を書き直した。
  3. 歌詞: 上流の `EffeTune.NowPlayingLyrics` が広がった (`docs/host-lyrics.md`)。派生版の方式を保つ (§21 の決定 1)。

### 23.2 上流の変更のうち mIV に効くもの

| 版 | 変更 | mIV での扱い |
| --- | --- | --- |
| 0.20 | Rhythm Analyzer と Visualizer がホストの拍に従う | **そのまま入れると壊れる** (23.3) |
| 0.20 | 効果を足し引きしても IR Reverb の残響が切れない。診断情報の保存 | 取り込む。診断情報の文言とファイル名は mIV Sound にする |
| 0.21 | Just Intonation。Headphone EQ で複数の測定を合成 | 取り込む。通信先は AutoEQ だけのまま |
| 0.22 | FIR Crossover の短いフィルタ。Channel Divider の大きな音の修正。歌詞のふりがな。一覧のキーボード操作 | 取り込む。派生版の歌詞も上流の `parseLrc` を通るので、`漢字(かんじ)`・`漢字[かんじ]`・`漢字《かんじ》` の LRC でふりがなが付く見込み (画面では未確認) |
| 0.23 | Swing・Mode Swap・Speaker Virtualizer・Room Tuning Reverb | 取り込む。Room Tuning Reverb は 23.6 の判断待ち |
| 0.24 | F0 Saturation・Harmonic EQ・Pitch Correction・Tuning Meter・3D 表示 7 種・Speaker Virtualizer のサラウンド配置 | 取り込む。サラウンド配置は mIV では使えない (23.5) |
| 0.21〜 | macOS の Audio Unit | mIV には関係なし (Windows だけ) |

- **EffeTune 本体 v2.24.0 の解析の改善は 0.24.0 に入っている。** 参照先が本体 v2.24.0 と同じ commit で、音程 (HarmNet)・和音と調・楽器・拍の重みと処理がどれも 0.19.0 から変わっている。ドラムの重みは、出力ファイルの形式だけが変わった。

### 23.3 拍の誤り (必ず直す)

- mIV の `crates/vst3-host/src/plugin_loader.cpp` は、どのプラグインにも「再生中・120 BPM・拍の位置あり」を常に渡す (アナライザを止めないための値で、曲のテンポではない)。
- 0.19.0 の画面はこの値を拍として使っていなかった。0.20 以降の Rhythm Analyzer・Visualizer の拍の表示と、0.23 の Swing は、ホストの拍があるとそれに従う。そのままでは、どの曲も 120 BPM の拍として扱う。
- 直し方: 派生版の処理の入口 1 か所で、ProcessContext のテンポ・拍の位置・小節・拍子を無効として扱う。Swing と表示は、音から拍を検出する経路になる。ユーザーの VST に渡す値は変えない (`plugin_loader.cpp` は変更しない)。
- 理由と戻し方: 無効にするのは、mIV が曲の本当のテンポと拍の位置を知らず、固定値を渡しているため。上流の「ホストの拍に従う」機能そのものに問題があるのではない。
  mIV が本当の拍を渡せるようになったら、派生版のこの 1 か所を外せば上流の動きに戻る。同じ理由を派生版のコードのコメントにも書く。

### 23.4 遅れ・互換・大きさ・ライセンス

- **遅れ** (上流のソースと説明書): Swing 280 ms、Pitch Correction と Mode Swap 約 250 ms、F0 Saturation 約 220〜228 ms、Just Intonation 約 125 ms、Harmonic EQ 約 100〜109 ms。
  どれも VST3 の標準の仕組みで遅れを知らせ、mIV は既存の経路 (`latency_changed` → PDC) で映像を合わせる。mIV の上限は、ユーザー VST と合わせて 2 秒。上の 6 種を 1 つずつ全部重ねても約 1.3 秒。
  実際に映像と合うかは実機で確かめる。
- **保存済みの設定**: 既存の 117 種の効果 (742 項目) を `params.json` で比べ、削除は無い。範囲の変更は Cassette Artifacts の Wow/Flutter (上限 1% → 3%、今までの値はそのまま有効) の 1 件、項目の追加は Note Spectrogram 2・MultiChannel Panel 1・SoundFont Player 2。自動化の対応に版番号が足されたが、mIV は自動化を使わない。0.24 で足した効果を 0.19 で読めないのは、これまでの更新と同じ扱い (§21 の決定 4)。
- **MCP** (`sound_chain`・`sound_effects`): 一覧は `scripts/generate-sound-effects.mjs` が承認済みの配布物から作る。作り直せば新しい効果が載る。通信の形は変えない。
- **大きさ**: 上流の Windows 版の zip は 16.9 MB → 19.5 MB (+2.5 MB)。mIV の配布物の増え方は候補のビルド後に測る。
- **ライセンス**: Speaker Virtualizer が SADIE II の頭部伝達関数 (Apache License 2.0) を使う。上流の `THIRD-PARTY-NOTICES.txt` には記載が無いので、派生版の通知と mIV のライセンス表示へ全文を足す。
- **CPU**: 音の処理全体が AVX2・FMA を使うようになった。mIV は 0.19 の時点から AVX2・FMA の無い CPU では mIV Sound を起動しないので、動作条件は変わらない。

### 23.5 チャンネル数

- mIV はどの曲・動画も 2 チャンネルにしてから音響調整へ渡す (`src/video/audio.rs`、`plugin_loader.cpp`)。Speaker Virtualizer は 2.0 (ステレオ) だけ働き、5.1・7.1 などの配置を選ぶと素通しになる。
- サラウンドで使えるようにするには、mIV のデコードから出力までを多チャンネルにする別の作業が要る。

### 23.6 利用者に決めてもらったこと (2026-12-25 に決定。結果は 23.12)

3 つとも決まった: 1 はステレオだけ、2 は候補から隠す、3 は案 A。以下は聞く前の案。

1. Speaker Virtualizer のサラウンド配置: この更新では「ステレオだけ」とし、説明書にそう書く案を推奨。
2. Room Tuning Reverb: 使うには EffeTune のデスクトップ版で部屋の測定・生成をして、バックアップで移す必要がある。mIV だけでは使えないので、Distortion Correction と同じく追加の候補から隠す案を推奨 (保存済みのものは読める)。
3. 既定のビジュアライザー: 案の画像ができてから聞く。既定のまま使っている人の表示は保存されない作りなので (`visualizer-view.js` の `initialize` は変更があるまで書き込まない)、一覧の先頭を差し替えれば、変更していない人だけが新しい表示になる。

### 23.7 音楽の画面の解析 (backlog §1.1304、版は未定。この作業では実装も計測もしない)

- mIV の鍵盤は DSP 0.13.0 の HarmNet L (重み 188 KB) を Rust へ移植したもの。0.24.0 の HarmNet は構造が違い (畳み込み 3 層 → 8 層、隠れ層 48 → 64、音の始まりと終わりの出力が追加)、重みだけの差し替えはできない。推論を移植し直し、数値の一致・速度・助走を確かめ直す作業になる。
- 大きさ: HarmNet 376 KB、和音と調 166 KB、楽器 249 KB、拍 266 KB。ライセンスは上流の MIT。学習データの一覧に MAESTRO など、非商用の条件が付くものが含まれるので、採用の前に条件を確かめる。
- 精度がどれだけ良くなるかは、上流の数値も手元の計測も無い (未確認)。先に、同じ曲で新旧を比べる小さな計測をするのがよい。

### 23.8 サブ PC で確かめる項目 (2026-12-25〜26 に実施。依頼文は `C:\home\mimageviewer-subpc\sound1271\`)

結果は 23.14・23.15 と `release-verification-records.md` の v6.8.0。次の点は、報告に結果が無いか、確かめていない:

- 音を耳で聞く確認 (Speaker Virtualizer のオン・オフの違いを含む)。
- 遅れを持つ効果を再生中に入・切したときの、映像とのずれ。
- Counter が聞こえる音と合うか。
- 再生中にプリセットを読み込んだときの音の途切れ (足す・外す・オンとオフ・A/B の切り替えは、途切れ 0 件)。

以下は依頼したときの項目。

遅れを持つ効果と映像のずれ。拍手や画面の切り替わりなど、音と絵の合う瞬間がはっきりした動画を使い、効果なしの状態を基準に比べる。

| 効果の組み合わせ | 見込みの遅れ | 通常の再生 | シークの直後 | 一時停止からの再開 | 再生中の入・切 |
| --- | --- | --- | --- | --- | --- |
| 効果なし (基準) | 0 | 見る | 見る | 見る | - |
| Swing | 280 ms | 見る | 見る | 見る | 見る |
| Pitch Correction | 約 250 ms | 見る | 見る | 見る | 見る |
| Swing + Pitch Correction | 約 530 ms | 見る | 見る | 見る | 見る |
| 6 種を 1 つずつ (23.4) | 約 1.3 秒 | 見る | 見る | 見る | - |
| 合計が 2 秒を超える重ね方 | 2 秒超 | 上限の知らせが出て、音響調整の前の音で再生が続くこと | - | - | - |

- 画面の歌詞と Counter も、聞こえる音と合うかを同じ条件で見る。
- 120 BPM でない曲で、Swing と Rhythm Analyzer が 120 BPM と表示しないこと (23.3)。
- LRC のふりがなが歌詞に付くこと。
- 再生中にエフェクトを足す・外す・プリセットを読み込むとき、音が途切れないこと。出荷済みの 0.19.0-miv.1 と同じ操作で聞き比べる (23.9)。
- 既定の表示 (23.12)。どれも使い捨ての `--data-dir` で行う。
  - 新しいデータで Visualizer を開くと、3D の mIV Original が出て、歌詞・代表画像が鍵盤と重ならない。横長・縦長の窓でも見る。
  - 0.19.0-miv.1 で一度も変えずに使ったデータを引き継ぐと、3D の mIV Original に替わる。
  - 0.19.0-miv.1 で mIV Original を選び直したデータ、アイテムを動かしたデータ、「mIV Original」と名付けて自分で保存したデータを引き継ぐと、どれも前の表示のまま。1 つめは一覧で mIV Original 2D に選択の印が付く。
  - 一覧で mIV Original → mIV Original 2D → mIV Original と選び直せて、再起動しても最後の表示が残る。
- 3D が使えないときの文。WebView2 の 3D を止めた状態で開き、「mIV Original 2D」を勧める文が出て、2D を選べば普通に使えること。
- Speaker Virtualizer の Layout を開くと 2.0 だけが並ぶこと。ヘッドホンで、オン・オフの違いが聞こえること。追加の一覧と検索に Room Tuning Reverb が出ないこと。
- 3D 表示の負荷は 23.11。

### 23.9 取り込みの結果 (2026-12-25)

- 派生版 `miv-0.24` に取り込みをコミットした (`4cf27ce`)。実装は Codex。設計担当が、派生版 0.19 の変更 (`v0.19.0..miv-0.19`) の行ごとに、0.24 でも残っているかを突き合わせた。
  無くなっていたのは、版名、上流の書き直しに合わせて形を変えた置換、上流が消したテストだけ。
- 独立レビュー 2 件 (どちらも読み取りだけ)。
  - GPT-6.1 Sol / xhigh (全体): ACCEPT。Headphone EQ の「検索の文字とローカルのファイルを送らない」テストが抜けていると指摘があり、戻した。
  - GPT-6.3 Astra / high (音声処理の並行動作と保存データ): REJECT、P1 1 件・P2 1 件。
- **P1 (直した)**: 上流は 0.20 から、エフェクトの足し引きなどの組み直しに重なった音のブロックを無音にする。0.19 までは効果を掛ける前の音をそのまま出していた。
  mIV では音楽を流しながら効果を変えるのが普通の使い方なので、派生版は 0.19 と同じ動き (元の音を出し、つなぎ目をぼかす) に戻した。`process()` で、コメントに理由を書いた (`ab20017`)。
  上流がこう変えた理由は、上流のコミットに書かれていない。音切れの頻度と聞こえ方は計測していない。直した差分は GPT-6.3 Astra / high が再確認して ACCEPT (2026-12-25)。
- **P2 (上流のまま受け入れる)**: Cassette Artifacts の基準の遅れが 3.5 ms → 10 ms になった。Wow/Flutter を 3% まで広げるために上流が変えたもの。
  左右の片方だけ、または並列の経路で使っている保存済みの設定では、音の重なり方が変わる。全体に掛ける普通の使い方では、音の出だしが 6.5 ms 遅れるだけ。
- 入力のないブラウザー側の省電力の制御は、上流のように一律に止めず、0.19 と同じく有効のままにした。マイクの取得は「入力なし」の指定で防いでいる。止めると、隠れた状態で作られた画面の表示が止まったままになる経路がある (Sol も同じ判断)。

- 既定の表示と隠す効果 (23.12) は `99f9f35`。実装は Codex。GPT-6.1 Sol / xhigh の独立レビューは ACCEPT、P2 2 件は `c190cd9` で直した。
  - Speaker Virtualizer の Layout で、2.0 以外が「選べない行」として残っていた。上流の一覧は自前で行を描き、`option.hidden` を見ないため。行を消し、WebView のテストで画面に出る行を数えるようにした。
  - WebView のテストの期待値が、8 チャンネルまで選べた前の仕様のままだった。
  - 表示中に WebGL が失われた間は、案内が出ずに復帰を待つ。上流と同じ。2D への切り替えはできるので、このまま受け入れる。
- 確認の状況 (2026-12-25 16:57): 派生版 `c190cd9` の候補 `aad722f08a6a98e5b9d9899126e2b2c4775d0bb464334a2ac1cfe5fac07b8c9c` で ctest 149 件すべて成功 (541 秒)。mIV の中ではまだ誰も動かしていない。
- **承認 (2026-12-25)**: 上の候補を 0.24.0-miv.1 として承認した。`vendor/miv-sound`・控え `mimageviewer_vendor_backup\miv-sound-0.24.0-miv.1`・候補の 679 ファイルのハッシュが一致。サブ PC の確認で直す所が出たら、同じ番号で上書きせず 0.24.0-miv.2 にする。
- MCP の効果の一覧は 114 種 → 122 種。減った効果・項目は無い。上流の `loadDefinition()` (Speaker Virtualizer が起動時に定数を読む仕組み) を生成スクリプトで待つようにした。隠した効果が載らないことと、Layout が 2.0 だけなことは `src/sound_effects_tests.rs` で固定した。
- 説明書は GPT-6.1 Sol / xhigh の独立レビューで ACCEPT。P2 3 件 (使えないチャンネル選択の案内、Mac・iPhone の段落、「診断情報…」の説明漏れ) は直し、戻らないように検査を足した。
- 大きさ: 展開した状態で 31.6 MB → 37.1 MB (584 → 678 ファイル)、圧縮して 14.1 MB → 16.5 MB。

### 23.10 既定のビジュアライザーの案 (2026-12-25、利用者が案 A を選んだ。23.12)

以下は、選んでもらう前に示した案。

画像: `C:\home\mimageviewer\target\review-images\1271\`。一覧は `list-scene1.png`・`list-scene2.png`、原寸 (1600×900) は `scene1-1m02s`・`scene2-2m31s`、ジャケットと歌詞が無い曲は `no-artwork-no-lyrics`。
同じ曲 (利用者の自作曲 Resonant Chord) の同じ場面。歌詞は見本の文で、実際の歌詞ではない。

描いたのは、派生版が参照する EffeTune 2.24.0 のウェブ版 (表示の部品は mIV Sound と同じ)。画面の無い Chromium で描いた。**mIV の中で動かした画像ではない。**

| 案 | 内容 | 3D の部品 | 長所 | 短所 |
| --- | --- | --- | --- | --- |
| A 鍵盤の谷 (推薦) | 画面いっぱいの曲がった鍵盤へ音が流れ込む。左上にジャケットと曲名、右上にスペクトラム、下に歌詞 | 1 | 今の「鍵盤と流れる音」を主役にしたもので、変化が一目で分かる。歌詞が他と重ならない | ジャケットが小さくなる |
| B 音の山並み | スペクトラムの 5 秒分が山並みになる。下に今と同じ 2D の鍵盤 | 1 | 音の変化が大きく見える | 鍵盤の上を流れる音が短い |
| C 今の配置のまま立体 | 今の枠と並びのまま、鍵盤とスペクトラムだけ 3D | 2 | 今の表示に慣れた人が迷わない。ジャケットが大きい | 歌詞がスペクトラムに重なる (今と同じ)。変化は小さめ |
| D ジャケットを囲む輪 | ジャケットの周りを輪のスペクトラムが囲む。下に 3D の鍵盤 | 2 | 見た目の印象が強い | ジャケットの無い曲で輪の中が空く |

- 選ばれた案を 5 つの縦横比 (16:9・21:9・4:3・1:1・9:16) で作り、同じ方法で画像を確かめてから入れる。
- 既存の人の扱い (この案のとおりに決まった。23.12): 表示を変えたことのない人は新しい表示に切り替わり、「mIV Original」はプリセットの 2 番目に残す案を推薦。変えて保存した表示は、どちらの案でも上書きしない。
- 3D を使えない環境では、3D の部品の場所に知らせが出る。今の日本語の文は、mIV Sound に無い設定 (ハードウェア アクセラレーション) を案内するので、選ばれた案を入れるときに直す。

### 23.11 3D 表示の負荷 (2026-12-25 にサブ PC・サブ PC2 で計測)

計画:

- 目的: 新しい既定が、今の表示と比べて動画の再生や操作を重くしないかを見る。
- 比べる表示: (1) mIV Sound の画面を閉じる、(2) 今の mIV Original、(3) 選ばれた案。時間があれば残りの案。
- 場面: (a) 音楽だけ、(b) 1080p60 の動画、(c) 4K60 の動画。動画とビジュアライザーを両方見える位置に並べる。ビジュアライザーは、普通の大きさと画面いっぱいの 2 通り。
- 測るもの: 1 条件 60 秒 (始めの 10 秒は捨てる。道具は依頼文のフォルダの `tools\load1271.ps1`)。GPU 使用率と GPU メモリ (Windows の性能カウンター、mIV 本体・VST3 host・WebView2 のプロセスごと)、CPU 使用率、動画のコマ落ち (mIV の perf ログ)、音切れの有無 (聞く)。条件の順を入れ替えて 2 回。
- 画質の設定は既定の「自動」。描画が間に合わないと自動で画質を下げる作りなので、下がったかどうかも画像で残す。
- 目安 (これを超えたら既定にする前に相談する): 動画のコマ落ちが (2) より増える、音切れが出る、サブ PC2 (ノート PC) で GPU 使用率が (2) より 20 ポイント以上増える。
  対策の順は、光のにじみ (`bloom`) を下げる → 奥行きの秒数 (`ts`) を短くする → 3D の部品を 1 つにする。

**ノート PC (サブ PC2) の結果** (観測: サブ PC2 の Claude、計数器と perf ログ。原文は `sound1271\results\subpc2\report.md`)

条件: 0.24.0-miv.1 の試験版。RTX 3080 Laptop GPU、Ryzen 9 5900HX、1920×1200・100%、電源につないだまま・静音の設定。RDP で見ていて、画面の更新は毎秒 32 回。Adobe Desktop Service が 1 コア分をずっと使っていた。各 60 秒を 2 回ずつ、計 30 回。

| 場面と大きさ | GPU 全体 (%) 2D → 3D | WebView の CPU (1 コア = 100) 2D → 3D | 動画のコマ数 (毎秒) 2D → 3D |
| --- | --- | --- | --- |
| 音楽・普通 | 18.7 / 18.5 → 18.8 / 19 | 20.7 / 21 → 10.9 / 11 | - |
| 音楽・大 | 19.6 / 19.8 → 20.1 / 20.2 | 21.3 / 20.6 → 11 / 11 | - |
| 1080p60・普通 | 28.1 / 28.1 → 28 / 28 | 20.9 / 20.7 → 10.9 / 11.2 | 31.5 / 31.3 → 31.4 / 31.4 |
| 1080p60・大 | 28.4 / 28.5 → 28.6 / 29.1 | 22.9 / 20.8 → 10.9 / 10.3 | 31.4 / 31.9 → 31.4 / 31.5 |
| 4K60・普通 | 67.8 / 67.9 → 67.4 / 67 | 21.1 / 21.8 → 10.3 / 11 | 31.5 / 31.4 → 31.4 / 31.1 |
| 4K60・大 | 66.6 / 67 → 67.5 / 67.9 | 20.6 / 20.3 → 10.4 / 9.7 | 31.5 / 31.5 → 31.5 / 31.3 |

- 3D の GPU の増え方は 1 ポイント未満で、目安の 20 ポイントに届かない。WebView の CPU は 3D のほうが約半分。音切れの計数は 30 回とも 0 (音は聞いていない)。
- **限界**: 動画のコマ数は画面の更新の毎秒約 32 回で頭打ちなので、60 コマで見たときに 3D でコマ落ちが増えるかは分からない。測る間は画面を見ていないので、カクつきも目では確かめていない。実際の画面 (165 Hz) では測っていない。
- 「画面を閉じる」は、閉じても描き続ける不具合 (23.13) の前の版で測ったので、基準には使えない。直した後の値は `release-verification-records.md` の v6.8.0 (サブ PC)。
- 測る前後の写真では、画質が下がった様子は見えなかった。

サブ PC の結果は 23.15 の H。こちらもコマ数は毎秒 31〜31.9 で頭打ちだった。

### 23.12 決まったこと: 既定の表示・隠す効果・Speaker Virtualizer (2026-12-25 利用者の返事、統括経由)

**既定のビジュアライザーは案 A。** 新しい A を「mIV Original」、今までの表示を「mIV Original 2D」とする。

- **名前を入れ替えても、保存したものは変わらない** (上流 `visualizer-preset-store.js`・`visualizer-view.js` を読んだ結果)。
  - 今の表示の保存: 名前ではなく、配置の中身がそのまま IndexedDB `effetune-visualizer` の `current/layout` に入る。「mIV Original」を一覧から選び直した人や、少しでも編集した人は、今までの 2D の配置がそのまま出る。
  - 自分で名前を付けた表示: 同じ DB の `presets` に、名前をキーにして中身が入る。同梱のプリセットとは別の一覧で、「mIV Original」と名付けていても上書きも取り違えも起きない。
  - 同梱のプリセットの識別子 `縦横比/名前` は、一覧を開いている間だけ使い、保存しない。どれが選ばれているかの印は配置の中身を比べて付ける。2D の JSON を 1 バイトも変えなければ、2D を使っている人の印は「mIV Original 2D」に付く。
  - 共有リンク・バックアップも配置の中身を持つ。mIV 本体・MCP にこの名前で照合する所は無い。
- したがって内部の識別子を別に作る必要は無い。守る条件は「2D の JSON を変えない」こと。ファイルは `miv-original-2d.json` へ名前だけ変え、テストで固定する。
- 新しい A は `miv-original.json`。5 つの縦横比で作り、一覧の先頭に A、次に 2D を置く。

**表示を変えたことのない人は新しい A に切り替え、2D は一覧から選べる形で残す** (2026-12-25、統括が利用者の返事をそう読んで伝えた。違う返事が来たら直す)。

- 「変えたことがない」は、**保存した今の表示があるかどうか**で見分ける (`current/layout`。上流の `loadCurrent()`)。配置の中身は比べない。
  - 保存が無い: 一覧の先頭 (A) を出す。開いただけでは保存しないので、選ぶか編集するまでこの状態が続く。
  - 保存が有る: 中身が今までの既定と全く同じでも、その配置を出す。一覧から「mIV Original」を選び直した人や、変えてから元に戻した人は 2D のまま。
  - 中身の一致で見分けないのは、2D を自分で選んだ人の表示まで替えてしまうため。
- 保存した表示が壊れて読めないときは、既定に置き換えず、上流と同じく知らせを出す。保存は書き換えない。
- テスト (`tests/esm/vst-upstream-ui.test.mjs`) で、保存が無ければ A、2D や編集した配置を保存した人はその配置のままで、起動時に保存へ書き込まないこと、自分で「mIV Original」と名付けた表示が残ることを確かめる。

**使えない機能は一覧に出さない。**

- Room Tuning Reverb を、SoundFont Player・Distortion Correction と同じ方法で追加の候補から外す。登録は残すので、保存済みのものは読める。MCP の効果の一覧からも外す。
- Speaker Virtualizer は出す。配置の欄は 2.0 だけを選べるようにする。上流にも、ブラウザー拡張版で 2.0 だけにする分岐があり、生成時の置換 3 か所で済むので、マニュアルだけの対応にはしない。
  - 値の検査は変えない。EffeTune で作った 5.1 などの設定を読んでも値は保たれ、欄にはその配置が表示される。選び直せるのは 2.0 だけ。
  - 2.0 で働かない項目 (Surround・Rear・Height の角度と LFE) は、灰色のまま並べずに隠す。
  - 5.1 などの設定を読んだときの知らせは「Audio Configuration で出力数を増やす」と、mIV に無い操作を案内するので、2.0 を選ぶ案内に変える。

**3D を使えないときの知らせ**は、mIV に無い設定を案内しないよう、「mIV Original 2D」などの 3D を使わないプリセットを選ぶ文に変える (10 言語)。

### 23.13 窓を閉じても描き続ける件 (§1.1307。2026-12-25 に派生版で直し、2026-12-26 にサブ PC で確認)

- 観測 (サブ PC2 の Claude): mIV Sound の窓を × で閉じても、WebView の CPU が直前の表示のまま (2D 約 21、3D 約 10。1 コア = 100)。音楽・1080p60・4K60 の各 2 回、計 6 回とも同じ。最小化中と v6.6.0 では測っていない。
- 原因 (コード): mIV の host は外側の窓を `SW_HIDE` で隠すだけで、中のエディターは壊さない (`plugin_loader.cpp` の `user_hide_gui` / `show_gui_surface`)。choc の子窓は自分に `WM_SHOWWINDOW` が来たときだけ WebView2 の `put_IsVisible` を呼ぶが、Windows は親を隠しても子へこの合図を送らない。派生版は用意ができたときに `TRUE` を 1 回送るだけで、`FALSE` を送る所が無い。ページは `document.hidden` が偽のままなので描き続ける。
- **今回の更新で入ったものではない。** host と `src/video/dsp`・`src/effetune` は v6.6.0 から差分なし。0.19.0-miv.1 の `webview_host.cpp`・choc・`visualizer-view.js` も同じ作り。
- 最小化も同じ経路。mIV 本体の最小化 (既定では一緒に隠す)、Remote の占有中、mIV Sound の窓だけの最小化のどれでも合図は届かない。
- 直し方の案 A (推薦): 派生版の `webview_host.cpp` で、エディターが載っている一番外の窓の表示・非表示・最小化を見て、WebView2 の表示状態を合わせる。host は変えない。ページ側は上流の `document.hidden` の処理 (描画と解析の停止、歌詞の時計の取り直し、保存の書き出し) がそのまま働く。
- 案 B (控え): ビジュアライザーにだけ「隠れた」と知らせる。ほかの処理は止まらず安全だが、残りの描画と毎秒 60 回の問い合わせは続く。
- 案 A で確かめること: 隠れたページではブラウザーがタイマーを遅らせる。音の本体は C++ 側で動くが、`setState` (MCP の適用、保存の読み戻し) の後はページの読み直しが音の組み直しに要り、サンプルレートの変更後の合わせ直しもページのタイマーで拾う。閉じて 5 分以上たった状態で、この 2 つが遅れないかを測る。遅れるなら案 B にする。
- 見た目の変化: 開き直した直後、流れる音やスペクトラムの山並みは空から始まる (今は裏で溜めた分が出る)。

**計測の結果と、案 A への追加 (2026-12-25)**

派生版の `--hidden-timing` (`43691a4`) で、今の製品コードのページを隠して測った (観測: このセッションのテスト。製品は動かしていない)。

| 状態 | 設定の読み直し → 組み直し | サンプルレートの変更 → 組み直し |
| --- | --- | --- |
| 見えている | 約 1.1 秒 | 0.02 秒以下 |
| 隠して 2 秒後 | 約 1.3 秒 | 0〜0.7 秒 |
| 隠して 6 分後 | 3.9〜4.2 秒 | 37〜53 秒 |

- 長く隠れたページのタイマーをブラウザーが間引くため、案 A をそのままでは採らない。
- 足した規則は 1 つ: **窓が見える、または native がページの組み直しを待っている間は「見える」と伝える。** 待ちは `stateReplacementPending_` と、最後に受け入れた組み直しの世代が今の host context のものかで決める。判定が外れても、今までどおり描き続けるだけ。
- 採らなかった案: 隠れている間 native から 250 ms ごとに問い合わせを促す (サンプルレートの変更には効くが、読み直しの 4 秒は残る)。ビジュアライザーだけ止める案 B (ほかの画面の描画が残る)。

**直した結果 (2026-12-25)**: 派生版 `66b9dbe` (実装は Codex GPT-6.1 Sol / high)。

- 同じ計測で、隠して 6 分後のサンプルレートの変更は 0.02〜0.03 秒、読み直しは 0.5〜0.7 秒。見えているときと同じ。
- 関連テスト 11 件と、実際の WebView2 を使う `effetune_webview_smoke` が成功。§23.14 の歌詞とボタンの列の直しも含む。ctest の全件は 0.24.0-miv.2 を作るときに流す。
- 独立レビュー (別の会話の GPT-6.1 Sol / xhigh) は ACCEPT。P1・P2 なし。Windows が choc の子窓へ直接送る `WM_SHOWWINDOW` と、`DefSubclassProc` の中での再入は、テストで再現していない (コードを読んで問題なしと判断)。
- mIV の中でも、窓を閉じる・最小化すると CPU / GPU が下がった (サブ PC の Claude、2026-12-26、0.24.0-miv.2。値は `release-verification-records.md` の v6.8.0)。
  閉じて 5 分以上たった後に AI から設定を変えたときの反映の早さは、mIV の中では未確認。

### 23.14 サブ PC の確認で見つかった点 (sound1271 A・B、2026-12-25)

観測はサブ PC の Claude (画面の写真)。原因はコードと計算による。

- **3D の歌詞でふりがなの上と次の行の下が切れる**: 0.24.0-miv.1 で作った既定の表示の誤り。上流は、ふりがながあると 1 行を文字の 2.12 倍の高さで描く。16:9 では 2 行で 143 px 要るのに、枠は 104 px だった。枠を広げ、行間を 1.25 → 1.05 にし、鍵盤を少し上げて直す。2D の表示は変えない。直した値の見本は `C:\home\mimageviewer\target\review-images\1271\lyrics-fix\` (上流のウェブ版を画面の無い Chromium で描いたもの。mIV の中の画像ではない)。
- **窓が狭いと上のボタンが重なる・押せない**: 0.24 での退行。上流 0.24.0 が選択欄の幅の既定を 200 px にし、Upsampling / Phase / Quality の 3 つが 66〜90 px から広がった。`.vst-os-control select` を `width: auto` に戻す。列を折り返さず右に寄せる作りは 0.19 も同じなので、幅 800 では 0.19 と同じく題名に少し重なり得る。
- **診断情報の「Processing failure episodes: 1 / The DSP was not ready; dry audio was used.」**: 起動した直後、ページが最初の音の組み立てを送る前に音声が流れると、1 続きにつき 1 回数える作り。0.19 も同じ条件で数える。今回の 1 回がいつ起きたかの記録は無く、起動直後のものというのは推定。今回は変えない。

### 23.15 サブ PC の確認の残り (sound1271 C〜I、2026-12-25)

観測はサブ PC の Claude (画面・録音・計数器)。版は 0.24.0-miv.1。原文は受け渡しフォルダの `sound1271\results\subpc\report.md`。落ちる・固まる・無音は見ていない。

- C 増えた効果・D テンポ・G 3D を使えないとき: 期待どおり。
- E 音と映像のずれ: 中央の値は、同じ操作で効果なしのときとの差が 18 ms 以内。`both-resume` の最初の 1 回だけ -18 ms で、測り直しでは出ていない。
- F 音の途切れ: 操作による途切れは新旧とも 0 件。曲が終わって頭へ戻るときに、新 129 ms・旧 128 ms。
- H 負荷: 使えるのは CPU と GPU の値だけ。`shown_fps` は 30 回とも 31〜31.9 で頭打ちなので、「3D にしても動画のコマ数が減らない」とは言えない (RDP の更新の上限というのは推測)。WebView の CPU は 3D 11.7〜14、2D 21.2〜28.6、窓を閉じた回は 10.8〜24.2 (1 コアを 100 とした値) で、閉じても下がらない (§23.13 の直しの前の版)。途中で再生先が ADAM から SHARP HDMI に変わり、Adobe Desktop Service が 1 コアを使い続けていた。
- I 遅れの上限: Swing 7 個 (1.96 秒) まで音が出て、8 個目 (2.24 秒) で音響調整が止まり、曲は続いた。

**上限を超えて止まると、窓を開いてからの構成の変更が失われる** (I で観測。§1.1310 で直した: [sound-latency-limit-plan.md](sound-latency-limit-plan.md))

- コード: 構成を `mixwright-state.json` に書くのは、読み込み直後・窓を閉じたとき・AI からの変更・mIV の終了時だけ。`EffetuneController::fail` は保存せずに bridge を外すので、その後の終了時の保存も動かない。
- ログ: 止まった回の保存は起動直後の 1 回 (774 バイト) だけで、停止の後にも終了時にも保存の行が無い。次の起動で読んだものも 774 バイト。
- 0.24 からの動きではない。v6.6.0 と今のブランチで `src/effetune` と `src/video/audio.rs` に差は無く、v4.3.0 にも同じ上限と同じ `fail` がある。0.19 の効果でも届く (Bass Management の Linear / 32768 は 48 kHz で 1 個 344 ms、6 個で超える)。0.24 は 1 個 280 ms の Swing などが増え、届きやすくなった。
- コードだけから言えること (未確認): 何も再生せずに上限を超える構成を作って窓を閉じると、その構成は保存される。次からは再生を始めるたびに止まり、直すには mIV を起動し直して、再生の前に窓を開いて効果を減らすことになる。
- 停止の時点で保存するだけでは、上限を超えた構成が残り、上の状態になる。直すなら、上限を超えている間は音響調整の前の音を流して知らせ、窓と構成は残し、減らしたら戻す形がよい。変えるのは mIV 側だけで、派生版は変わらない。

### 23.16 0.24.0-miv.2 (2026-12-26)

miv.1 に、窓を閉じている間は描画を止める直し (§1.1307)、3D の既定の表示の歌詞の枠、上のボタンの列の幅、agy の指摘による直しを加えた版。

- **agy の独立レビュー** (gemini-4-neon-high、派生版 `66b9dbe` までの差分): ACCEPT、P2 3 件・P3 2 件。設計担当がコードで確かめた。
  - 隠す合図を WebView2 へ送っている途中で「表示された」の合図が割り込むと、古い「隠れた」という記録が後から上書きされ、真っ白のまま残り得る (P2)。事実。記録を先に書く順序に変えた。直す前のコードで落ちるテスト (`webview_visibility_tests` #16) を足した。実際の WebView2 でこの割り込みが起きるかは未確認。
  - Room Tuning Reverb を候補に出さないテストが、外す処理を消しても通る (P2)。事実。テストの一覧に実物の名前を入れた。
  - 親の窓だけを隠すと真っ白のまま (P2)。mIV では起きない。`plugin_loader.cpp` は外側の窓だけを出し入れする。変えない。
  - 上流に言語が増えると 3D の案内文の生成が壊れる (P3)。英語の文で補うようにした。
  - 読み直しの順序と、合図の送り先が無い場合 (P3)。終わりの間際だけの話なので変えない。
- 派生版のコミット: 直し `4c3b9f1`、版番号 `04afc85` (枝 `miv-0.24`、未 push)。
- 候補 `e641b5d56f3a3a58cbb4e58c1eb5446f3fc939882c006b33078d2fed49cf9459`、ctest 150 件すべて成功 (427 秒)。
- **承認 (2026-12-26 00:42)**: `vendor/miv-sound`・控え `C:\home\mimageviewer_vendor_backup\miv-sound-0.24.0-miv.2`・候補の 679 ファイルが一致。全ファイルの sha256 の一覧 (パス順) の sha256 は `cf850c37557955aacb4598e183c5feffceb9488b912d71fd22bece556a5dad33`。一覧は `third_party/miv-sound/0.24.0-miv.2/manifest.sha256`。miv.1 の控えは前後で変わっていない。
- 効果の一覧は 122 種のまま (版番号と入力のハッシュだけが変わった)。説明書の中身は変わらない。
- **サブ PC の確認 (サブ PC の Claude、2026-12-26)**: 窓を閉じた・最小化したときの負荷、出し直し、4 つの形の歌詞は期待どおり。狭い窓のボタンだけ違い、23.17 で直した。結果は `release-verification-records.md` の v6.8.0。

### 23.17 0.24.0-miv.3 (2026-12-26)

miv.2 に、狭い窓で上のボタンが題と重なる直しだけを足した版。

- **見えたこと (サブ PC の Claude の写真)**: 窓の幅 776・800 の Visualizer の表示で、上のボタンが「mIV Sound」の文字と印に重なる。同じ幅の Effect Pipeline の表示では、横に送らないと Visualizer・Quality・歯車が見えない。
- **原因**: 上流の CSS は、題の幅を見ずにボタンの列を右端へ置く (`.header-buttons` の `position: absolute`)。計算では、画面の幅が約 864 を下回ると重なる。Effect Pipeline の表示は中身が窓より広いので、右端が窓の外になる。v6.6.0 の版も同じ置き方で、同じ幅で重なる計算になる (v6.6.0 の実物では誰も見ていない)。
- **直し**: 画面の幅が 900 以下のとき、ボタンの列を題の下の行に左寄せで置き、Visualizer の表示の高さをそのぶん減らす。派生版の `ui-shim/vst-bootstrap.js` の CSS だけで、上流のファイルは変えていない。900 より広く、中身より狭い窓の Effect Pipeline では、今までどおり横に送る。
- **テスト**: 実際の WebView2 を使う `effetune_webview_smoke` に、幅 760・800・900・960・1120 と 2 つの表示の組み合わせを足した。直す前は失敗し (最初の幅 760 の Effect Pipeline で止まる)、直した後は成功。
- **独立レビュー**: GPT-6.1 Sol / xhigh ACCEPT、agy (gemini-4-neon-high) ACCEPT。P1・P2 なし。Visualizer の表示の高さはテストに入れていない (P3)。写真で見る。
- 派生版のコミット: 直し `5827f71`、版番号 `a6bf688` (枝 `miv-0.24`、未 push)。
- 候補 `8641a46a71625cd940f9fe88b74586b3d951e29f0dfa0c9c41e034c8dfec453a`、ctest 150 件すべて成功 (356 秒)。
- **サブ PC の確認 (サブ PC の Claude、2026-12-26)**: 幅 776・800・900 では両方の表示でボタンの列が題の下に収まり、違う所なし。結果は `release-verification-records.md` の v6.8.0。
- **承認 (2026-12-26 10:49)**: `vendor/miv-sound`・控え `C:\home\mimageviewer_vendor_backup\miv-sound-0.24.0-miv.3`・候補の 679 ファイルが一致。一覧は `third_party/miv-sound/0.24.0-miv.3/manifest.sha256`。miv.1 と miv.2 の控えは前後で変わっていない。
- **確認で気づいた 2 点は上流の元の動きで、直さない** (コードの読み。前の版の実物では見ていない):
  - 幅 776 の「Edit」の表示で「全体表示」「画質」が 2 行に折り返す。どちらの文字にも折り返しを止める指定が無く、編集の欄は幅が決まっていて縮む。今回の CSS は欄の幅を変えない。
  - Effect Pipeline を出したまま窓を広げると、左の Effects の一覧が閉じる。大きさが変わるたびに、一覧と 1 列分 (1064) の幅が並んで入るかを調べ、入らなければ閉じる上流の処理。計算に使うのは画面と一覧などの幅だけで、ボタンの列は使わない。今回の CSS が効かない 930→1120 でも同じように閉じた。

### 23.18 0.24.0-miv.4 (2026-12-29、§1.1376、v6.9 向け)

miv.3 に、スペクトラムの段の線の濃さがそろわない点の直しだけを足した版。

- **見えたこと (利用者)**: 3D の「mIV Original」で、スペクトラムの線がそろわない。利用者は直す前後の試作の画像を見て、下の 3 つとも直すと決めた (2026-12-28、統括経由)。
- **原因と直し** (`external/effetune` は変えない。`tools/build-ui-assets.mjs` が互いに独立した 3 つの塊で置き換える。上流へは送っていない):
  1. 部品の効果が不透明度だけでも、絵を 65% (画質が下がると 35%) に縮めて戻していた。不透明度だけなら縮めずに、元の絵をそのまま使う。ぼかしなどが一緒に付いた部品は今までどおり。
  2. 棒と段の線を小数の位置に描いていた。整数の位置にそろえる (`ui-shim/spectrum-bars.js`)。1 段が小さすぎて線を引くと 3 ピクセルを切るときは、段の線を描かない。Spectrum Analyzer 本体も同じ描き方になる。
  3. 部品を小数の位置に置いていた。スペクトラムだけ、左上を整数の位置にする。
- **画像**: 5 つの縦横比 × 倍率 100・125・150・200% と、Spectrum Analyzer 本体の前後。`C:\home\mimageviewer\target\review-images\1376\after\`。画面の無い Chromium でウェブ版を描いたもので、mIV の中の表示ではない。どの組み合わせも線の濃さがそろう。本体は棒の高さが同じで、150% では線が 1.5 ピクセルから 2 ピクセルになる。
- **残る限界**: 窓の大きさによっては、絵の大きさと表示の大きさが 1 ピクセル違い、線の濃さにわずかな差が残る。上流の元の動きで、今回は直していない。
- **テスト**: `tests/esm/spectrum-pixel-grid.test.mjs` (91 件、ctest の `spectrum_pixel_grid_tests`)。
- **独立レビュー**: GPT-6.1 Sol / xhigh は REJECT (P2 1 件: 棒の本数より幅が狭いと消える棒がある) → 直して再確認で ACCEPT。agy (gemini-4-neon-high) は REJECT (P2 2 件: 表示の範囲より小さい音の棒の色が下の端に漏れる、0 dB で棒が頂点の印より線 1 本分高い)。どちらも直し、Sol の再確認の範囲に入れた。agy の P3 (置き換えの目印を長くする) は、目印が 2 か所になるとビルドが止まるので入れない。
- 派生版のコミット: 直し `9f09569`・`ca86203`・`a82a6b7`、版番号 `bb6789c` (枝 `v69-spectrum-1376`、`miv-0.24` の `a6bf688` から。未 push)。
- 候補 `f4aa77d85ed12ac0e3dc85b427cb9c2aa71ec6295ae4119690d64dee55e1a5c1` (`a82a6b7` からのビルド)、ctest 151 件すべて成功 (564 秒)。
- **負荷 (サブ PC2 の Claude が計測、2026-12-29、miv.3 と miv.4、有効な 2 回ずつの平均)**: 取り込みの目安は「mIV Original」と「mIV Original 2D」で 1 コマの描画時間の増えが 1 割以内で、どちらも収まった。表示はどれも前後とも 32 fps。

  | 画面 | 画質 | miv.3 (ms) | miv.4 (ms) | 差 |
  | --- | --- | --- | --- | --- |
  | mIV Original (3D) | 高 | 1.682 | 1.559 | -7.3% |
  | mIV Original (3D) | 低 | 1.615 | 1.501 | -7.1% |
  | mIV Original 2D | 高 | 3.213 | 3.373 | +5.0% |
  | mIV Original 2D | 低 | 3.117 | 3.284 | +5.4% |
  | スペクトラム 12 個 (試験用) | 高 | 6.684 | 7.080 | +5.9% |
  | スペクトラム 12 個 (試験用) | 低 | 6.290 | 7.328 | +16.5% |

  - 12 個並べた画面の低画質は約 1 ms 増えた。目安の対象ではない。低画質では、今まで 35% に縮めていた絵を元の大きさで描くようになった分と考えられる (コードからの推測で、確かめていない)。
  - 回どうしの差も同じくらいあるので、5〜7% ははっきりした差とは言い切れない。測定中に窓が隠れた 2 回は平均から外し、測り直した。
  - WebView の GPU 使用率は 3D が 5.4→5.9% (高)・4.8→5.3% (低)、2D が 5.3→5.6% (高・低とも)、12 個は 9.3→7.4% (高)・9.2→7.6% (低)。
  - 写真では、帯の間の線が miv.3 では濃い所と見えない所があり、miv.4 では縦も横も同じ濃さに見えた (拡大率 100%、サブ PC2 の Claude)。
  - 条件: RTX 3080 Laptop、静音モード、1920x1200・100%、リモートデスクトップ経由。確かめていないのは、音と、動きのなめらかさの見た目の差。報告は `C:\home\mimageviewer-subpc\sound1376\results\subpc2\report.md`。
- **承認 (2026-12-29 09:11)**: `vendor/miv-sound`・控え `C:\home\mimageviewer_vendor_backup\miv-sound-0.24.0-miv.4`・候補の 679 ファイルが一致。一覧は `third_party/miv-sound/0.24.0-miv.4/manifest.sha256`。miv.1〜miv.3 の控えは前後で変わっていない。
- 効果の一覧は 122 種のまま (版番号と入力のハッシュだけが変わった)。説明書の中身は変わらない。
