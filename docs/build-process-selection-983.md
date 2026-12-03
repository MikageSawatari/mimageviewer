# 配布ビルドが止めるプロセスの選び方 (§1.983)

- 状態: 設計 (2026-12-03)。独立レビュー待ち。
- 対象: `scripts/build-process-policy.ps1`、`scripts/build-release.ps1`、`scripts/build-dist.ps1`、
  `scripts/build-portable.ps1`、`scripts/build-release.sh`、`scripts/test-build-process-policy.ps1`。
- きっかけ: 利用者要望 (2026-12-03)「ビルド中使えないのは少し不便、改善を後で検討したい」。
  バックログ [§1.983](next-release-backlog.md)。
- 時期: v5.12.0 の公開 (2026-12-03 19 時頃) までは master に入れず、メイン PC でビルドのスクリプトを試走しない (統括の指示)。

## 1. 目的

配布ビルド (`build-dist.ps1`) の間も、利用者がインストール版の mIV を使えるようにする。
そのために、ビルドのスクリプトが**止める・止まる理由にする**プロセスを、
「このビルドが作る・置き換えるもの」に絞る。開始時の確認 (`build-dist.ps1`) と、後の段階の強制終了
(`build-release.ps1`・`build-portable.ps1`) は、同じ関数で同じ集合を選ぶ。

## 2. 今の作り (master f66902181)

| スクリプト | 対象の名前 | 選び方 |
| --- | --- | --- |
| `build-dist.ps1` 開始時の確認 (115〜155 行) | 8 つの正確な名前 | `mimageviewer`・`-mcp`・`-browser-host` は出力の場所と一致するときだけ。**`-core`・`-remote`・`-epub-pdf`・`-vst3-host`・`-susie32` は場所を問わず数え、1 つでもあれば止まる** |
| `build-release.ps1` 強制終了 (149〜251 行) | 同じ 8 つ | 上の 3 つは出力の場所のときだけ。残りの 5 つは、パスが読めない・リポジトリの下・**`%APPDATA%\mimageviewer\` の下**のどれかなら強制終了。`-PreserveRuntime` では同じ集合があれば止まる |
| `build-portable.ps1` (357〜418 行) | 同じ 8 つ | 強制終了はリポジトリの下と出力の場所だけ。**`-PreserveRuntime` の確認は 5 つを場所を問わず数える** |
| `build-release.sh` (62〜97 行) | 同じ 8 つ | 上の 3 つは出力の場所のときだけ。**残りの 5 つは `taskkill //IM <名前> //F` で場所を問わず強制終了** |

インストール版の mIV は、ランチャー (`{app}\mimageviewer.exe`) が `%APPDATA%\mimageviewer\runtime\<版>\` に
core・remote・EPUB worker などを展開し、core をそこから起動する (`crates/launcher/src/main.rs:1-9`・`532-539`)。
VST3 bridge は `%APPDATA%\mimageviewer\vst3\hosts\<内容のハッシュ>\` (`src/video/dsp/extract.rs:99-120`)、
Susie worker は `%APPDATA%\mimageviewer\mimageviewer-susie32.exe` (`src/susie_loader.rs:44`・`1007`) で、
どちらも版で分かれない。そのため今は、インストール版の mIV が動いていると `build-dist.ps1` が開始時に止まり、
`build-release.ps1` を単体で回すと保存していない状態ごと強制終了される。

インストール版の mIV は `target` の下のファイルを開かないので、`cargo clean` とビルドそのものの邪魔にはならない。

## 3. 過去の事故と、守る性質

| # | 事故・理由 | 守る性質 | この変更での扱い |
| --- | --- | --- | --- |
| P1 | v2.8.0 の公開中、`mimageviewer*` の前方一致が Cargo のテストハーネス (`target\debug\deps\mimageviewer-<hash>.exe`) に当たり、別セッションの `cargo test` を強制終了した (`ba631afad`、2026-07-31) | 対象は 8 つの正確な名前だけ | 変えない。共通の関数で、名前の一致を最初の条件にする |
| P2 | リポジトリのランチャーで試すと、APPDATA に展開した core と補助が古いまま残る (`37b057e9c`、2026-05-03 に APPDATA の core・bridge を強制終了の対象に追加)。古い bridge は IPC がずれて動画再生が激重になった (2026-05-14、`docs/native-dependencies.md`) | 新しく作った版を起動したとき、同じ版の古い core が使われない。古い bridge が新しい core に使われない | bridge は今は内容のハッシュごとのフォルダに展開し、古い host を上書きも流用もしない (`src/video/dsp/extract.rs:99-120`)。古い bridge が動いていても新しい core は使わない。core は**リポジトリの版と同じ版のフォルダ**で動くものを今までどおり止める (§4.3) |
| P3 | 動いている exe は `cargo clean` で消せず (os error 5)、リンクで上書きできない (LNK1104) | リポジトリの下のプロセスと、出力の場所で動くランチャー・MCP・browser host は、開始時に数え、強制終了の対象にする | 変えない |
| P4 | AI アプリが使っているランチャー・MCP を閉じない | ランチャー・MCP・browser host は出力の場所と一致するときだけ | 変えない |
| P5 | エディタは保存していない編集を持つ | エディタは強制終了しない (`Assert-MivMusicvideoBuildOutputsIdle`) | 変えない |
| P6 | 開始時の確認は、長いテストの後に止まらないためのもの (`build-dist.ps1:105-111`) | 開始時の確認は、後の段階が止めるものと同じ集合を数える | 共通の関数で揃える (§5) |

## 4. 見分け方の検討

### 4.1 親プロセス (core には使えない)

ランチャーは core を起動し、core がランタイムの貸し出しを受け取った合図 (event) を待って終了する
(`crates/launcher/src/main.rs:342-350`、`src/runtime_locks.rs:257-272` の `Handoff::wait`)。
起動後の core の親はもう無く、親の PID は別のプロセスに再利用され得る。core の親でランチャーの場所を見ることはできない。

補助のプロセス (VST3 bridge・Susie worker) は core の子で、core が動いている間は親が生きている。
親の PID と作成時刻 (親が子より後に作られていれば再利用) で、どの core の子かは判定できる (§4.3)。

### 4.2 core の環境変数 (不採用)

ランチャーは core に `MIV_LAUNCHER_EXE_PATH` を渡す (`crates/launcher/src/main.rs:316-318`)。
別のプロセスの環境変数を読むには PEB を読む必要があり (NtQueryInformationProcess と ReadProcessMemory)、
32 bit の Susie worker も混ざる。PowerShell で書く量と壊れやすさに見合わないので使わない。

### 4.3 展開先の版 (採用)

ランタイムのフォルダは `%APPDATA%\mimageviewer\runtime\<VERSION>`、`VERSION` は launcher の
`CARGO_PKG_VERSION` = ワークスペースの版 (`Cargo.toml` の `[workspace.package] version`)。

- core・remote・EPUB worker: 実行ファイルのフォルダが `runtime\<リポジトリの版>` と一致するものだけを対象にする。
  これより古い版 (ふだんのインストール版) は止めない。
- VST3 bridge・Susie worker (版で分かれない場所): 親が対象に選ばれたプロセスか、親がもういない
  (親の PID の行が無い、または親の作成時刻が子より後) ときだけ対象にする。親が生きていて対象でない
  (インストール版の core) ときは止めない。親のいない補助は、どの core にも使われていないので止めてよい。

**見分けられない場合**: インストール版がリポジトリと同じ版のとき (公開前の候補をインストールした後に作り直すとき)。
このときは今と同じく対象にする (`build-dist.ps1` は開始時に止まり、`build-release.ps1` は強制終了する)。
インストーラはこのリポジトリの前回の出力のランチャーを入れるので、中身もこのビルドが置き換えるものと同じで、
区別する手掛かりが無い。置き換え前の版を使い続けて確認を誤らないためにも、閉じてもらうのが正しい。
ふだんの配布ビルドの開始時は、インストール版は前の版なので、この場合に当たらない。

### 4.4 動かしておくものの扱い

対象から外した APPDATA の mIV (インストール版など) が動いたままだと、ビルドの後に
`target\release\mimageviewer.exe` を起動しても、同じ data dir の単一起動の仕組みで、動いている方が前に出る
(`crates/launcher/src/main.rs:227-233` の `try_activate_existing`)。強制終了はせず、`build-release.ps1` の最後に
「次のプロセスは止めていない。作った版を試すなら先に閉じる」と PID とパスを表示する。

## 5. 新しい選び方

`scripts/build-process-policy.ps1` に 2 つの関数を足す (読み込むだけでは何も起きない、を保つ)。

- `Get-MivProcessSnapshot`: `Get-CimInstance Win32_Process` を 1 回呼び、全プロセスの
  `Name` (`.exe` を除く)・`ProcessId`・`ParentProcessId`・`CreationDate`・`ExecutablePath` を返す。
  問い合わせが失敗したらスクリプトを止める (別の取り方へ切り替えない)。
- `Select-MivBuildProcesses`: スナップショットと文脈 (リポジトリの root、出力の場所の一覧、ランタイムのフォルダ、
  APPDATA の root) を受け取り、対象のプロセスと理由を返す。外の状態を読まない純粋な関数にし、テストはこれを直接呼ぶ。

判定 (上から順に):

1. 名前が 8 つの正確な名前のどれでもない → 対象外 (P1)。
2. `mimageviewer`・`mimageviewer-mcp`・`mimageviewer-browser-host` → パスが出力の場所のどれかと一致するときだけ対象。パス不明は対象外 (P4、今と同じ)。
3. 残りの 5 つでパス不明 (管理者権限のプロセスなど) → 対象 (今の `build-release.ps1` と同じ。リポジトリのものか確かめられず、P3 を外せない)。
4. リポジトリの下 → 対象 (P3)。
5. `mimageviewer-core`・`-remote`・`-epub-pdf` で、実行ファイルのフォルダがランタイムのフォルダと一致 → 対象 (§4.3)。ランタイムのフォルダを渡さない呼び出しでは使わない。
6. `mimageviewer-vst3-host`・`-susie32` で、APPDATA の root の下にあり、親が 3〜5 で選ばれた、または親がいない → 対象 (§4.3)。APPDATA の root を渡さない呼び出しでは使わない。
7. それ以外 → 対象外。APPDATA の root の下にあるものは「動かしておくもの」として返す (§4.4 の表示用)。

パスの比較は `GetFullPath` のあと大文字小文字を区別せずに行い、リポジトリの下は `<root>\` の前方一致、
ランタイムは親フォルダの一致 (`runtime\5.12.0x` を `5.12.0` と取り違えない) とする。

### 呼び出し側

| スクリプト | 渡すもの | 使い方 |
| --- | --- | --- |
| `build-release.ps1` | 出力 3 つ、ランタイム `runtime\<版>`、APPDATA root | 対象を強制終了 (taskkill の予備も同じ PID だけ)。`-PreserveRuntime` では対象があれば止まる。最後に「動かしておくもの」を表示 |
| `build-dist.ps1` 開始時 | 今の出力の一覧 (release・target-portable・dist のパッケージ)、ランタイム、APPDATA root | 対象があれば止まる。`build-release.ps1` と `build-portable.ps1` が後で止めるものの和と同じになる |
| `build-portable.ps1` | 今の出力の一覧だけ (ランタイム・APPDATA root は渡さない) | 強制終了と `-PreserveRuntime` の確認の両方に同じ集合を使う |
| `build-release.sh` | `build-release.ps1` と同じ | PowerShell で対象の PID を問い合わせ、その PID だけを `taskkill //PID` する。名前だけの `taskkill //IM` を外す |

版は `Cargo.toml` の最初の `version = "..."` (今の `build-dist.ps1` と同じ読み方) から取り、共通の関数
`Get-MivWorkspaceVersion` にまとめる。

### 今と変わるところ (全部)

- インストール版 (リポジトリと違う版) の core・remote・EPUB worker と、その子の bridge・Susie worker を、
  開始時に数えず、強制終了しない。これが目的。
- リポジトリのランチャーで前の版を動かしていた場合 (版を上げた後のビルド)、その core も止めない (§4.4 の表示で知らせる)。
- `build-portable.ps1` を単体で回したとき、パス不明の 5 つも強制終了する (今は止めず、`-PreserveRuntime` の確認だけ数えていた)。
  `build-dist.ps1` の中では直前の `build-release.ps1` が既に止めているので、配布ビルドの動きは変わらない。
- `build-release.sh` が場所を問わず名前で止めていたのをやめる。
- 古い bridge のキャッシュ (`%APPDATA%\mimageviewer\vst3\mimageviewer-vst3-host.exe` と `.sha256`) の削除は変えない。
  今の版はこの場所を使わず (§3 P2)、使用中で消せなければ警告だけで進む。

配布ビルドの署名・同梱物・テストの範囲は変えない。

## 6. 状態を減らす検討 (CLAUDE.md)

- 選ぶのは 1 回のスナップショットと 1 つの関数だけ。開始時と後の段階で別の条件を書かない (今の不揃いの原因)。
- 止めた後に残ったものを再試行で追いかけない (今の taskkill の予備と、ファイルの解放待ちはそのまま)。
- CIM の問い合わせが失敗したら止める。`Get-Process` への切り替えはしない (まれな失敗は割り切る)。
- 同じ版のインストール版を見分ける仕組み (環境変数の読み取り、印のファイル) は足さない (§4.2・§4.3)。

## 7. テスト

`scripts/test-build-process-policy.ps1` に足す (製品も実プロセスの停止も使わない、今の方針のまま)。

1. **インストール版が動いていても止めない**: リポジトリの版 5.12.0。Program Files のランチャーはもういない。
   `runtime\5.11.0` の core・remote・EPUB worker、親がその core の bridge (`vst3\hosts\<hash>\`) と Susie worker。
   → `build-release.ps1` の選び方で 0 件・`-PreserveRuntime` で止まらない、`build-dist.ps1` の開始時の確認を通る、
   `build-portable.ps1` の両方の形で 0 件。各スクリプトの実際の判定の文を AST で取り出して実行する (今のテストと同じ方法)。
2. **リポジトリのランチャーで動かした同じ版は止める**: `runtime\5.12.0` の core と、親がその core の bridge → 対象。
3. **親のいない補助**: 親の行が無い bridge、親の作成時刻が子より後の Susie worker → 対象。
4. **同じ版のインストール版**: `runtime\5.12.0` の core → 対象 (§4.3 の限界を固定する)。
5. **境界**: `runtime\5.12.0x\`、`runtime\5.12.0\sub\`、大文字小文字の違い、リポジトリの root と同じ前方の別フォルダ (`<root>-other\`)。
6. **P1**: `mimageviewer-71bf8e8db12abd65` などのテストハーネスの名前はリポジトリの下でも対象外。
7. **パス不明**: 5 つは対象、ランチャー・MCP・browser host は対象外。
8. **表示**: 「動かしておくもの」に 1 のプロセスが並ぶ。
9. **スナップショット**: `Get-MivProcessSnapshot` を実際に呼び、このテスト自身 (`$PID`) の行があり、
   `ParentProcessId`・`CreationDate`・`ExecutablePath` が埋まっていることを確かめる (子プロセスは起動しない)。
10. **`build-release.sh`**: 今のモックの形で、問い合わせた PID だけを止め、名前だけの `taskkill //IM` が残っていないこと。

実際の `build-dist.ps1`・`build-release.ps1` の試走は、v5.12.0 の公開の後に統括が時期を決める。

## 8. 文書

- `docs/release-operations.md` の §1 (エージェントからの配布ビルド) の近くに、止める対象と見分けられない場合 (§4.3) を書く。
- 各スクリプトの冒頭の説明と、`build-dist.ps1` の開始時のエラー文 (「Close it」) を新しい条件に合わせる。
- バックログ §1.983 の状態を更新する。
