# 夜間の組み合わせ実アプリ試験 (設計案)

2026-11-08 作成。状態: **設計確定 R3 (独立設計レビュー 3 回目で ACCEPT)・未実装**。設計担当 ClaudeCode Opus 5.5。
レビュー記録は §14。

> **2026-12-11 深夜から保留 (利用者決定)。** 実際に動いていたのは S1・S2a まで (11-10 / 11-29 のキットで同じ 1 本、約 67 秒) で、
> 結果を読む運用ができておらず、01:00〜07:00 の枠がほかのサブ PC の確認を止めていた。サブ PC の予約タスク「mIV Nightly S1」は無効にした
> (削除はしない。`C:\miv-combo\` も残す)。ブランチ `nightly-s1a-exit-evidence` は master に入れずに残す。
> 再開の条件: 生成器 (S2b) に取りかかれる余裕ができ、朝の結果を読む担当を決められること。再開するときはタスクを有効に戻し、
> キットを master から作り直す (§15)。実機の確認は、変更ごとにサブ PC・サブ PC2 へ頼む形を基本にする。

## 1. 目的

「mIV は不安定」という声がある。機能が多く、設定 × 開く内容 × 操作順の組み合わせを
出荷前にほとんど試せていないことが原因の一つと考える。単体テスト・headless の複数
viewport テスト (第 1 層)・承認つき実アプリ smoke (第 2 層、[ui-smoke](ui-smoke-automation-plan.md))
は「決めた筋書き」しか通らない。

この設計は、**利用者の操作や承認なしに**、隔離した使い捨て環境で次を夜間に繰り返す仕組みを作る。

1. 設定・内容・操作の組み合わせを機械的に作って実アプリで流す
2. 落ちた・固まった・不変条件が破れたものを集め、同じ原因ごとにまとめる
3. 再現する手順を予算内で縮めて、朝に一覧で渡す

見つけた不具合の修正は、従来どおり通常の開発手順 (設計・Codex 実装・独立レビュー) で行う。
この仕組みは**見つけるところまで**を受け持つ。[複数ウィンドウ試験](multiwindow-scenario-test-plan.md)
の T2 (pairwise の組み合わせ) の一部を実アプリ側で受け持つが、T2 全体の完了とは扱わない
(headless 側の完了順制御などは T2 に残る)。

## 2. 確認済みの前提

### 2.1 Claude Code の権限まわり (公式ドキュメント、2026-11-08 時点)

- Windows の CLI 版 Claude Code では画面操作 (computer use) を使えない。CLI 版は macOS 専用で、
  `claude -p` (無人実行) でも使えないと明記されている。Windows で使えるのは Desktop アプリ版だけで、
  アプリごとの承認が出る。確認なしで動くモードでこの承認が省かれるかは記載がない。
- `--permission-mode bypassPermissions` は Windows でも使える。公式は「隔離された環境
  (コンテナ・VM) でのみ使う」よう求めている。ネイティブ Windows では Bash のサンドボックスも無い。
- 以上から、**試験の実行ループに Claude を入れない**。実行は PowerShell と mIV 自身の
  `--test-script` だけで完結させ、Claude は朝の結果の整理 (§8) だけを受け持つ。

### 2.2 Windows Sandbox での無人実行 (サブ PC)

メイン PC には Windows Sandbox が無い (`WindowsSandbox.exe` 不在)。サブ PC (DESKTOP-4060TI) にはある。

| 日付 | 内容 | 結果 | 観測者 |
| --- | --- | --- | --- |
| 2026-11-07 | `C:\miv-sandbox\v500.ps1`: ホストのスクリプトが `.wsb` を起動 → Sandbox 内の LogonCommand がインストール・`explorer.exe` 経由で起動・process 列挙で監視・画面保存・ログ回収 → ホストへ結果を戻す | 人の操作なしで完走 (約 5 分半) | サブ PC 担当 (スクリプト出力) |
| 2026-11-08 | `C:\miv-sandbox\probe\`: LogonCommand から直接起動した PowerShell が、SendInput で**WinForms のフォーム**へクリックと文字入力。1 回目は Sandbox 窓を表示、2 回目はホストのスクリプトが窓を最小化 | 両方で入力が届いた。最小化中の画面保存も正常 (黒画面ではない)。約 50 秒 | サブ PC 担当 (スクリプト出力)、メイン PC の ClaudeCode が保存 PNG を確認 |
| 2026-11-08 | S0 キット (`scripts/combo/s0/`、ビルド 423c00109、vGPU Disable): ok / fail / env / timeout / crash の 5 ケース | 5 ケースとも期待どおりの判定 (§12 の S0 結果)。約 2 分半 | サブ PC 担当 (スクリプト出力、結果フォルダ) |
| 2026-11-08 | 同じキットを vGPU Enable で 2 回 | 2 回とも、mIV の起動の約 6 秒後に Sandbox の VM ごと落ちた (§4.6) | サブ PC 担当 (スクリプト出力・ホストの WER 記録・利用者が共有したエラーダイアログ) |

この 2 件から言えること (範囲はこれだけ):

- Sandbox 内の LogonCommand は**管理者として**動く (11-08 の画面保存で窓の題が `Administrator: Windows PowerShell`)。
- LogonCommand から直接起動した process では、入力 desktop は `Default`、WinForms の窓が前面になり、
  SendInput のクリックと文字入力が届いた。ホストの Sandbox 窓が最小化されていても続いた。
- mIV 自体は、vGPU Disable の Sandbox 内で `--test-script` を完走し、前面を取り、targeted action が通った
  (S0、サブ PC 担当の結果フォルダから)。runner と mIV は**昇格したまま**動いている (§5.2)。

### 2.3 mIV 側の自動操作の仕組み (コードから)

既存の `--test-script` (Rhai、[src/test_script.rs](../src/test_script.rs)) を実行器にする。要点:

- 起動: `--test-script <file.rhai> --test-evidence-dir <dir> --data-dir <dir>` と、開く場所の位置引数。
  `--settings-override <json>` で `Settings` の直列化済み項目を深い merge で上書きできる
  (allow-list なし、存在しない項目は exit 2)。単一起動の確認と常駐 listener は script 実行時に省かれる。
- 結果: exit code (0 成功 / 1 script 失敗・`wait_until` timeout / 2 環境失敗)、終了の正本
  `<--test-evidence-dir>/exit-record.json`、補助として `logs/mimageviewer.log` の
  `[test-script] finished` 行と `shutdown path=run-native-return` / `shutdown path=forced-watchdog` 行。
  **終了 watchdog は、終了処理が固まって強制終了したときも確定済みの script 結果を exit code にする**
  ([src/test_script.rs:5018](../src/test_script.rs))。exit code だけでは正常終了と区別できない。
  S1a では正常終了の補助ログを `finish_logs()` より前へ移し、正常終了 (`run-native-return`)・`run_native` の
  Err (`run-native-error`)・watchdog 強制終了 (`forced-watchdog`)・watchdog の spawn 失敗 (`watchdog-spawn-failed`)
  の各 `process::exit` 直前に、logger を介さず同期で終了記録を書く。schema 1 の記録は
  `schema`・`path`・`exit_code`・`finished_kind` (未確定なら null)・`trigger`・`pid`・`written_at_utc`
  (RFC 3339 UTC) を持つ。process 内の atomic と、一時ファイルから上書きしない原子的 rename で先勝ちにする。
  終了専用の owner は保存から `process::exit` までを覆い、競合する終了経路が先行する保存を中断しない。
  保存先は既存の screenshot evidence と同じ layout・reparse 検査を通した canonical directory だけを保持する。
  scripted run の Err は、既存の失敗記録・cleanup と main 境界の terminal・ログ終了・GUI 診断保存を終えてから
  同じ終了 owner へ渡す。script outcome code が 1 / 2 なら維持し、成功 (0) または未確定なら exit 2。
  終了コードだけを見る既存 runner にも失敗を伝えるためで、script の結果は書き換えず、成功後の Err は
  `finished_kind=Success` を残す。`run-native-error` の `trigger` は null、未確定の `finished_kind` も null とする。
  不許可の evidence dir には書かず exit 2 で終わる。
  書き込み失敗時は再試行せず元の exit code で終わり、欠落を成功にはしない。通常ビルドには適用しない。
- 操作語彙: `tap_key` / `hold_key`、`run_action(<KeyAction ini 名>)`、`click_widget` などの widget 操作、
  `select_root` / `select_window`、`root_history_input`、smoke 操作、native 動画の実マウス入力、clipboard 系。
  観測は `snapshot()` と `wait_until(述語, timeout)`。
- 待ちの意味 (レビューで確認): `run_action` が待つのは consumer への到達で、操作結果の公開ではない。
  `wait_until` は最新の公開値を読むので、操作前の値で即座に成り立つことがある。`select_window` は
  semantic action の対象を決めるだけで activation を起こさない。`tap_key` は別の synthetic routing を使い、
  呼び出しの完了は配送・解放の完了を意味しない。
- snapshot の限界 (レビューで確認): `pending_thumbs` は mounted な一覧の要求数と upload backlog の合計で、
  別窓ごとの列挙・復元・decode の完了を表さない。`paint_matches_current_page` は過去の描画証拠から立つので、
  設定やレイアウト変更の後の最新描画を保証しない。対象窓自身の error 表示を示す値は window snapshot に無い。
- `log()` は UI command として送られ、通常 logger (非同期・有界) へ渡る。落ちる直前の記録は残らないことがある。
- 制約: `import` / `eval` は無効 (script は 1 ファイルに連結する)。任意の path を開く命令は無い。
- 失敗の痕跡 (いずれも `--data-dir` 配下): `logs/panic.log` (セッションをまたいで追記・4 MiB で `.bak` へ
  rotate、`UI THREAD HANG suspected` もここ)、`logs/native-exception.log`、`logs/mimageviewer.log`、
  `logs/perf_events.jsonl`。**minidump は作らない**。
- 試験用ビルドは `prepare-portable-smoke.ps1 -TestScript` → `build-portable.ps1 -SmokeTestScript`。
  **portable の package では core が `mimageviewer.exe` に改名される** ([scripts/build-portable.ps1](../scripts/build-portable.ps1) の copies 表)。

## 3. 全体構成

```
メイン PC                               サブ PC (ホスト)                  Windows Sandbox (使い捨て)
-----------                             ----------------                  ---------------------------
試験用ビルドを作る ──(共有)──▶  タスクスケジューラ (夜間)  ──.wsb──▶  LogonCommand (管理者)
fixture pack を作る                      └ combo-host.ps1                    ├ WER LocalDumps と dump 置き場を設定
                                            ├ 回ごとに Sandbox を起動          └ runner を昇格なしで起動
朝: 結果を読む ◀──(共有)──────────   ├ 結果を回収                          combo-runner.ps1 (非昇格)
   ClaudeCode が整理 (§8)                  └ 時間枠の終わりで止める               ├ mIV を直接起動 (handle で exit を取る)
                                                                              ├ 判定 (§6) と痕跡の採取
                                                                              └ 再現確認・縮小 (§7)
```

- **1 回の Sandbox 起動 = 1 batch** (目安 60 分、上限を設定)。batch が終わると Sandbox は自分で
  シャットダウンし、ホストが結果を回収して次の batch を新しい Sandbox で始める。環境の汚れは
  batch 単位で必ず消える。
- Sandbox は同時に 1 つしか起動できない。並列化はしない。

## 4. 生成器: scenario の作り方

### 4.1 v1 の範囲

v1 は**静止画と本 (画像フォルダ・ZIP・PDF) を 1 つの窓で読む**範囲に限る。一覧 → フルスクリーン →
ページ送り・見開き・読み方向・拡大 → 一覧へ戻る、の骨格で成立させてから、別窓 (F12)・コレクション・
動画・音声へ段階的に広げる (S4)。動画・音声は「安定」の意味が静止画と違う (§6.1) ので、v1 では扱わない。

### 4.2 scenario の構成: 骨格 + 設定の組 + ランダムな後半

設定を覚えても、その設定が効く画面へ操作が届かなければ試したことにならない。そこで 1 本の scenario を
次の形にする。

1. **骨格**: 対象機能へ確実に届く短い固定の操作列 (例: 「PDF を開いてフルスクリーンで 3 ページ送る」)。
   骨格は機能ごとに数本だけ人が書く。
2. **設定**: その骨格で意味のある軸だけを、2 つずつの組 (pairwise) が漏れなく現れるように割り当てる。
3. **後半**: 骨格の後に、状態に応じて選ぶランダムな操作を 10〜30 step 足す (§4.4)。

集計では「生成した設定の組」と「実際に対象の状態へ届いて検査まで済んだ組」を分けて数える。

### 4.3 設定のカタログ

設定は**軸**のカタログ `scripts/combo/axes.toml` に書く。1 軸 = 利用者から見た 1 つの選択
(例: 見開き、読み方向、ビューワモード、サムネイル比率、AI 処理なし/軽量、キャッシュ方針、ファイル種類の表示)。
各値は settings-override の断片に対応させ、どの骨格で意味を持つかを書く。

- 毎晩、骨格ごとに対象軸の pairwise を seed つきの貪欲法で作る。既知の危ない組 (過去の不具合の組) は
  「必ず含める組」としてカタログに明記する。
- **カタログの検証は cargo test にする** (`settings_override` は `cfg(test)` でも compile される)。
  全断片と生成済みの設定行それぞれについて、本番と同じ `apply` を既定の `Settings` に当て、
  **再直列化した値が要求値と一致すること**まで確かめる。merge が成功するだけでは、既定値が `null` の
  `Option<構造体>` の中の誤記を serde が黙って既定値にしてしまうため。同じ設定パスを複数の軸が
  上書きする競合も検出する。
- 未リリースの設定・`serde(skip)` の項目は対象外 (上書きできない)。

### 4.4 step の契約と、状態に応じた選択

生成器は App の実行時状態を知らないので、後半の操作は script 内で選ぶ。各 step は次の項目を持つ。

| 項目 | 内容 |
| --- | --- |
| 論理対象 | 「root」「2 番目に開いた窓」のような生成順の名前。HWND や serial は記録しない。replay ごとに現在の窓・context に結び付け直す |
| 入力方式 | `run_action` / `tap_key` / `click_widget` などのどれか |
| 前提 | その操作を出してよい状態 (例: フルスクリーンで、次のページがある) |
| 操作 | 実際の呼び出し |
| 期待結果 | 操作後に成り立つべき状態 (例: ページ位置が 1 進む) |
| 完了の待ち | 操作後の**新しい**状態公開と、対象窓の新しい描画を待つ。キー操作は入力の解放まで待つ |
| 期限 | 完了の待ちの上限 |

- 後半では、step ごとに `snapshot()` から前提が成り立つ操作を集め、script 内の決定的な擬似乱数で 1 つ選ぶ。
- 実行した step は、**script worker が操作を送る前に**、専用の trace ファイルへ構造化した 1 行として書く
  (受理・結果は後続の行)。UI スレッドに保存待ちは入れない。trace の書き込みに失敗したら、その run は
  不成立として止める (回復はしない)。通常ログは補助の証拠にする。
- **再現と縮小は、この trace の線形の列で行う** (seed からの再生成に頼らない)。replay で前提が成り立たない
  step があれば、選び直したり黙って飛ばしたりせず「再現の前提不成立」とし、縮小の候補に採らない。
  worker の完了順・focus 取得・描画の順序は線形の列では固定できないので、これが replay の非決定性の
  主な原因になる。
- 1 本の長さは 20〜40 step、時間上限 3 分を目安にする。

### 4.5 内容 (fixture pack)

既存の fixture 生成器 (`scripts/ui-smoke/` と `scripts/ui-smoke/page-turn/` の Python、`testdata/`) を流用し、
メイン PC で 1 つの fixture pack にまとめる。中身は 1 つの root フォルダの下に、静止画フォルダ、
ZIP、PDF、RAR/CBR、sidecar つきフォルダ、画像だけのフォルダを並べたもの (動画・音声は S4)。
コレクション・★は `--seed-db` で data に入れる。

- 開く入口は「起動時の位置引数 = pack の root」とし、そこからの移動は一覧の操作で行う。
  任意 path を開く命令 (`open_path`) は、一覧操作でたどれない入口が必要になったときだけ足す。
- pack は SHA256 つきの版で配り、scenario に版を記録する。
- 書き込みを伴う操作 (★・タグ・並べ替えの保存) を含む scenario は、**試行ごとに pack を複製**して使う。

### 4.6 GPU の有無

**v1 は vGPU Disable だけで回す** (2026-11-08 の S0 の結果による)。Disable は WARP (ソフトウェア描画) になり、
GPU の弱い環境に近い。解像度・DPI・メモリは `.wsb` と Sandbox の既定で固定し、`machine.txt` に記録する。

vGPU Enable では、サブ PC で 2 回とも、mIV の起動の約 6 秒後に Sandbox の VM ごと落ちた。ホストの WER 記録
(Application id 1001、ContainerCrashDump) の引数は 2 回とも P1=0x3B (SYSTEM_SERVICE_EXCEPTION)・
P2=0xC0000005・P3=0xFFFFF80681FD3152 で、Sandbox 内の Windows のカーネルのアクセス違反と読める
(サブ PC 担当が WER 記録から読んだもの。dump は残っておらず、解析していない)。ホストのダイアログは
「仮想マシンまたはコンテナーが予期せず終了しました。(0x80370106)」(利用者が共有したスクリーンショット)。

- これは Sandbox 内のカーネル側 (GPU の準仮想化) の停止で、mIV の process の crash ではない。利用者の通常の
  環境 (実 GPU) の不具合を示すものではないので、mIV 側の不具合としては扱わない。
- GPU が有る経路の試験は v1 では行わない。必要になったら、GPU を割り当てた Hyper-V VM など別の器を S4 で
  検討する (Sandbox の vGPU は使わない)。
- 夜間に誤って Enable で回すと、毎回 batch が VM 停止で終わり痕跡も残らない。結果フォルダ名に vGPU の設定を
  入れ、ホスト側は VM の停止を `SANDBOX GONE`、WER の guest crash を `GUEST KERNEL CRASH` と報告する
  (S0 キットで実装済み。夜間の実行器にも引き継ぐ)。

## 5. 実行器

### 5.1 ホスト側 (サブ PC): `combo-host.ps1`

- タスクスケジューラから起動する。ログオン条件 (「ユーザーがログオンしているときのみ」か否か) は S0 で
  ロック中・RDP 切断中の動作を確かめてから決める。
- 時間枠 (例 01:00〜07:00) の終わりは**全実行の期限**とする。残り時間が batch の上限より短ければ
  新しい batch を始めない。batch の中でも、runner は終了処理と痕跡回収の余裕を残して新しい試行を止める。
- batch ごとに: 共有から試験用ビルドと fixture pack を Sandbox 用フォルダへ置く → `.wsb` を起動 →
  終了印を待つ (上限つき) → 結果を共有へ戻す。上限を超えたら Sandbox を止めて「batch timeout」と記録し、
  次へ進む。再試行の仕組みは作らない。

### 5.2 Sandbox 内: LogonCommand と `combo-runner.ps1`

- `.wsb` の mapped folder は 2 つに分ける: 入力 (ビルド・pack・runner) は **read-only**、出力は batch 専用の
  書き込み先。clipboard の共有 (`ClipboardRedirection`) とネットワークは無効にする。
- LogonCommand (管理者) が行うのは次の 2 つだけ。
  1. WER LocalDumps を、**実際に起動する basename `mimageviewer.exe`** について設定する。保存先は guest 内の
     固定フォルダとし、非昇格の process が書ける ACL を付ける。DumpType・DumpCount も決める。
  2. runner を起動する。S0 では `explorer.exe` 経由で起動したが、runner は**昇格したまま**だった
     (`IsInRole(Administrator)=True`。Sandbox の利用者 `WDAGUtilityAccount` は分割 token を持たないと読める)。
     v1 はこの状態を受け入れ、mIV も昇格した process として試す。実際の利用者 (通常は非昇格) との違いは
     UIPI・ファイルの権限エラーの経路が試されない点で、昇格に依存しそうな不具合が出たときに、Sandbox 内に
     標準利用者を作って起動する案を検討する (状態の組み合わせを増やさないため、v1 では作らない)。
- runner は mIV を**自分で直接起動**し、その process handle から exit code を取る (explorer の終了値は使わない)。
- 実 PC で誤って動かさないための境界は、固定の使い捨て path・ビルドの manifest と hash の照合・
  reparse point の拒否とする。利用者名 `WDAGUtilityAccount` とキットの印の確認は補助にする。
- **試行 (mIV の起動 1 回) ごとに**新しい data と evidence の領域を作る。panic.log とその `.bak`、dump は
  その試行に帰属させる。
- 異常終了 (crash・timeout・強制終了) の後は、その batch の残りの試行をやめて batch を終える。残った子
  process・clipboard などを復元する仕組みは作らず、再現確認と縮小は次の新しい Sandbox で行う。
- 既存の `ui-smoke.ps1` はそのままは流用しない (exe と data の場所が固定、承認 flag 前提、Sandbox を
  想定していない)。起動引数・痕跡の保存形式・timeout 時の exact PID kill など共通にできる部分は、
  関数として切り出して両方から使う。

### 5.3 受け渡し

RDP 無しで動くよう、受け渡しは共有フォルダにする。案: サブ PC に共有 `miv-combo` (中に `drop\` と `results\`) を作り、
メイン PC が `drop\` へ書き、`results\` を読む。共有の作り方は利用者の環境判断 (§11 Q4)。

## 6. 判定 (何を不具合とみなすか)

### 6.1 「安定」の定義と、そのために足す観測

「全部の裏の処理が止まった」ではなく、**その step の対象と媒体に必要な完了**を安定とする。
v1 (静止画・本) では: 対象 context の一覧の列挙が終わっている、現在ページの読み込みと upload が終わっている、
対象窓の最新の描画が「操作後の状態」に対応している、synthetic input が解放されている。

今の snapshot ではこれを判定できない (§2.3)。そこで **S2 の前に**、`test-script` feature 限定・読み取り専用の
観測を足す (製品の処理は変えない)。

- context ごとの item 数と、対象操作を妨げている pending の理由 (既存の `ContextAsyncOwner` / `ContextRef`
  を使って棚卸しする)
- 状態の公開と描画を対応付ける revision (操作の受理で進み、描画がどの revision の状態を描いたかを記録する)。
  設定・レイアウトの変更も revision を進める
- synthetic input が解放済みか、対象窓の実際の focus と foreground
- 対象窓自身の loading / error / 終端の状態

snapshot のために mount・drain・追加の repaint をしない。製品の状態を複製しない。この追加は製品コードの
変更なので、通常どおり設計レビュー・Codex 実装・独立レビューを経る。

revision の契約は次に限る (S2a の設計レビューの条件):

- 操作の受理で進む通番は、「操作後の観測である」ことを保証する barrier にだけ使う。
- 描画の内容・設定・レイアウトが現在の状態と一致するかは、**実際にその描画を作った元の証拠**
  (どの resource を、どの状態から作ったか) で判定する。既存の描画証拠の考え方
  ([src/test_script.rs](../src/test_script.rs) の paint provenance) と同じく、出所を現在の状態から逆算しない。
- 古い合成画像・凍結した描画を再利用したときに、それへ新しい revision を付け直してはならない。
- v1 (S2a) は描画の幾何 (zoom・fit・回転の配置) が要求どおりかを比べない。確かめるのは「操作の後に、表示面で
  最終的に選ばれた現在のページの内容 (またはそのエラー表示) を描いた」ことまで
  ([nightly-s2a-observation-design.md](nightly-s2a-observation-design.md) §3.4・§3.5)。幾何の比較は S4 で足す。

### 6.2 不変条件 (script 内、各 step の完了の待ちの後)

| 記号 | 内容 |
| --- | --- |
| C1 | 完了の待ちが期限内に終わる (終わらなければ「収束しない」として失敗) |
| C2 | step の期待結果が成り立つ |
| C3 | 開いた窓は、描くか自分の窓のエラー表示まで消えない。「開く」step が期待した窓を台帳に載せ、閉じる・エラーになるまで追う (消えた窓は snapshot に出てこないので、台帳との突き合わせで見つける) |
| C4 | (別窓を扱う S4 から) 既存の activation 経路を通す明示的な focus 操作の後、各窓の**新しい**描画を待ってから比べ、窓の切り替えだけで描画が変わらない。比べるのは内容・頂点・UV・可視 clip で、正当に変わる texture ID は除く |

最後に全部を閉じて終わる step を置く。

### 6.3 試行の判定 (runner)

判定は**上から順に**当てはめ、最初に当たったものにする。下の行が上の行を上書きすることはない。

| 順 | 結果 | 条件 |
| --- | --- | --- |
| 1 | 異常終了 | WER dump がある、または exit code が 0 / 1 / 2 以外 (例 `0xC0000005`)。exit code の原値を保存する。dump が採れていなくても、この行に入る |
| 2 | 失敗 | 新しい panic 記録、`UI THREAD HANG suspected`、外部 timeout による kill、exit 1 |
| 3 | 終了処理の固まり | 1・2 に当たらず、終了の証跡が強制終了 (`forced-watchdog`) を示す (script が成功・環境失敗・未確定のいずれでも)。script の成否は理由に残し、別の欄に記録する |
| 4 | 環境失敗 | exit 2、または 1〜3 に当たらず終了の証跡が欠けている。不具合とは別に数え、率が高ければ実行器の不調として報告する |
| 5 | 成功 | 1〜4 のどれにも当たらず、`finished kind=Success`・exit 0・正常終了の証跡の 3 つがそろう |

この順序は既存の ReleaseChecks の判定 ([Support.ps1](../scripts/ui-smoke/release-checks/Support.ps1)) と同じ考え方
(診断上の失敗を成功より優先し、証跡の欠落で既知の異常を環境失敗へ書き換えない)。判定器は非対話のテストで、
各行と行どうしが重なる組み合わせ (例: 成功の 3 条件と新しい panic 記録が同時にある) を確かめる。

S1a の判定器は [scripts/combo/Judge.ps1](../scripts/combo/Judge.ps1)。dot-source 後、試行ごとに新しく作った
data / evidence / dump の各 directory と、原の exit code・runner による kill の有無を `Get-ComboRunFacts`
へ渡し、返された facts を `Get-ComboVerdict -Facts` で判定する。結果は `Verdict`・`Reasons` (配列)・`ExitCode`。
runner の timeout kill の終了コードは native crash の根拠から除く (dump があれば Crash が優先)。
終了記録の欠落・不正 JSON / schema・想定外の path、成功条件の不一致は、上位の異常が無ければ Environment。
記録内の `finished_kind=Success`・exit 0・`run-native-return` の組を成功条件に使う。
`run-native-error` は有効な終了 path だが成功にはしない。上位の Crash / Failure に該当しなければ Environment。
panic は [共通 parser](../scripts/panic-log-functions.ps1) で `.bak` と本体を読み、既知も Failure、`fixed` の再発は
理由に regression と記録する。使い捨て data 前提なので、既存 profile の過去ログを渡してはならない。
非対話の確認は `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\combo\test-judge.ps1`。

S1a で分かった実行上の制約 (コードから):

- evidence の保存先 (`--test-evidence-dir`) は、**ビルド時のリポジトリの path** (`CARGO_MANIFEST_DIR`) の
  `target\ui-smoke-runs\<run>` 直下、または release-check の `target\ui-smoke\runs\<run>\<case>` に限られる
  ([src/test_script/evidence_path.rs](../src/test_script/evidence_path.rs))。外れると screenshot も終了記録も書かれない。
  Sandbox 内にはそのリポジトリが無いので、runner は Sandbox 内に同じ path (例 `C:\home\mimageviewer\target\ui-smoke-runs\`)
  を作って使う。Sandbox は使い捨てなので、この path を作ることに害はない。
- `run_native` の Err が `main` の返す Err で exit 1 になる S1a の取りこぼしは、`run-native-error` 経路で修正する。
  runner start 失敗・native init の Err・evidence dir 検査拒否を、実アプリを起動しない子プロセス回帰で検査する。
  `run_native` より前の RuntimePin / CLI 等の早期終了は、この終了記録の対象外のまま。

- `panic.log` の既知のもの (`docs/panic-acknowledged.tsv`) も成功には読み替えない。「既知」として分けて数え、
  修正済み (`fixed`) の記録が再び出たら退行として扱う。
- `native-exception.log` は単独では失敗にしない (first-chance 例外は正常系でも出る)。失敗時の手がかりとして保存する。
- `UI THREAD HANG suspected` は main 窓の `IsHungAppWindow` 等に頼る「疑い」の証拠で、すべての停滞は拾えない。
  外部の期限による kill を併用する。

### 6.4 期限

期限は「遅い」を不具合と誤判定しない値にする (GPU 無しの batch は長くする)。性能の退行は対象外 (§10)。

### 6.5 署名: 集計用と縮小用を分ける

- **集計用の署名**: 同じ原因らしいものを数えるための粗い署名。panic は発生場所 (file:line)、native crash は
  dump の例外コードと module+offset、不変条件違反は C 番号と直前の操作名、固まりは止まっていた直前の操作名。
- **縮小で「同じ失敗」と認める条件**: 集計用の署名に加えて、対象 (論理対象と媒体)・違反の中身 (期待値と実際の値)・
  前提がすべて成り立っていたこと、の一致を求める。粗い署名だけで ddmin を進めると、別の原因の失敗へ縮んでしまうため。

## 7. 再現確認と縮小

失敗した scenario は、次の新しい Sandbox の batch で次を行う。**時間の配分は先に固定する**:
1 晩の時間のうち再現確認と縮小に使うのは最大 1/3 とし、1 つの署名あたりは最大 15 分・試行 10 回までとする。
この予算には、再現確認・候補の再確認・異常終了のたびに起こる Sandbox の起動と回収の時間も含める。
batch をまたぐので、予算の残りはホスト側 (`combo-host.ps1`) が持って管理する。残りは新しい scenario の探索に使う。

1. **再現確認**: trace の線形の列をそのまま最大 3 回流す。対象の操作まで前提が成り立って届いた試行だけを
   「有効な試行」として数える。有効な試行で 1 回でも同じ失敗 (§6.5) になれば「再現あり」。有効な試行が 3 回あって
   どれも再現しなければ「1 回だけ」として別欄に載せ、縮小しない (同じ署名が別の夜にまた出たら再現確認をやり直す)。
   前提不成立・環境失敗・予算切れしか得られなかった場合は、再現しなかった証拠にはしない。「再現判定不能」として
   元の証拠を残す (自動の再試行は足さない)。
2. **操作の縮小**: 骨格を残し、後半の step を ddmin で削る。
3. **設定の縮小**: 軸の単位で既定値に戻し、落ちなくなる軸だけを残す。戻した後の設定がカタログ上有効かも確かめる。
4. 結果を `minimal.rhai` + `settings-override.json` として保存し、手元でも同じ形式で再実行できるようにする。

ddmin の結果は「最短」ではなく、「予算内で得た、所定の削除ではもう再現しなくなる列」である。
予算に達したら、その時点で一番短いものを出す。

1 晩の本数の見込み: 6 時間で 1 本平均 2〜3 分なら、探索に使えるのは 80〜120 本程度。実測して見直す。

## 8. 朝の報告と Claude の役割

- 結果は `results/<日付>/` に、`summary.json` (試行数、成功・失敗・終了処理の固まり・環境失敗の数、
  集計用署名ごとの件数、生成した設定の組と検査まで届いた組の数) と、失敗ごとのフォルダ
  (trace・縮小済み script・設定・ログ・画面・dump) で置く。
- 朝、メイン PC の ClaudeCode が `summary.json` と新しい署名を読み、短い報告を作る: 新しく見つかった署名、
  増えた・消えた署名、原因の当たり (該当コードの参照)、バックログ案。読むだけなので確認なしのモードは要らない
  (Desktop の定時タスクか、利用者が会話で頼む)。
- バックログへの登録・修正の着手は利用者の判断を経てから行う。
- 修正の確認は「その署名が消えた」だけでは足りない。縮小済み script を流し、**必要な操作と不変条件の検査まで
  完走して成功した**ことを確かめる (前提不成立や途中終了で署名が出なかっただけの場合を除くため)。
- 報告の事実は出どころを書く (CLAUDE.md「観測の出どころを落とさない」)。この仕組みの観測者は
  「夜間試験 (Sandbox、ビルド <SHA>)」と書く。

## 9. 保留: Claude による探索試験

決められた語彙では届かない操作を Claude が画面を見ながら試す案 (Sandbox 内で Claude Code CLI を
`bypassPermissions` で動かし、自前の MCP で画面保存・クリック・キー入力を渡す) は、**今回の範囲から外し、
別の設計と別の承認で扱う**。レビューで次の問題が挙がった。

- 「MCP の対象を mIV の窓に限る」だけでは、Claude が使える shell・ファイル操作全体は制限できない。
- mapped folder への書き込みは Sandbox を捨てた後もホストに残る。clipboard も既定では共有される。
- 認証トークンを汎用の受け渡し場所に置けない。置き場所・権限・破棄・外向き通信の範囲を決める必要がある。

決定的な試験 (§4〜§8) が回り始めてから、必要性と費用を見て判断する。

## 10. 範囲外

- 性能の退行 (遅くなった) の検出。期限は誤判定を防ぐためだけに使う。perf の比較は既存の ReleaseChecks に任せる。
- 見た目の正しさ (色・配置)。スナップショット比較は既存の `ui_snapshot` に任せる。
- mIV Remote、MCP、ネットワークを使う機能、AI モデルのダウンロード。Sandbox のネットワークは無効にする。
- 利用者の実データ・実設定での試験。
- 操作の重なり (前の操作が終わる前に次を出す)。v1 では各 step の完了を待つ。試したくなったら、
  重なりを明示した操作語彙として別に足す。

## 11. 利用者に決めてもらうこと

**2026-11-08 利用者決定: Q1〜Q4 はすべて下の「設計の案」どおり。** Q1 の許可の範囲は
[実行確認の規則](interactive-release-verification.md) の「例外: サブ PC の Windows Sandbox 内の夜間試験」と
CLAUDE.md「実機検証と設定データの保護」に記録した。Q3 は案 A (手動で置く) から始める。

| # | 内容 | 設計の案 |
| --- | --- | --- |
| Q1 | [実行確認の規則](interactive-release-verification.md) は実アプリ試験に毎回の承認を求めている (理由: 利用者の PC の前面・入力を奪う)。**サブ PC の Windows Sandbox 内**に限り、常設で実行してよいか | S0 で mIV を起動する前に決める。許可の範囲は「サブ PC・Sandbox 内・試験用 portable ビルド・使い捨ての path・決めた時間枠」に限り、同文書と CLAUDE.md の起動の規則の例外として追記する |
| Q2 | 実行する時間帯 | サブ PC を使わない夜間 (例 01:00〜07:00) |
| Q3 | 試験するビルドの渡し方 | 案 A: master に入れた区切りで試験用ビルドを作って共有に置く (手動、確実)。案 B: メイン PC で毎晩 master を専用 worktree からビルドして置く (メイン PC を夜も起動しておく必要あり)。まず A で始める |
| Q4 | 受け渡しの共有フォルダ | サブ PC に共有を作る (§5.3) |

## 12. 段階

| 段 | 内容 | 終わりの条件 |
| --- | --- | --- |
| S0 | 環境の確認 (下の一覧)。Q1 の後に行う | 結果を本書に記録。ロック・切断中に動かない場合は、自動ログオンした常時接続のセッションか Hyper-V VM へ切り替える案を検討する |
| S1a | 終了の証跡の修正 (`test-script` 限定): 正常終了と強制終了を、logger の終了順と矛盾しない方法で保存する (例: evidence dir への同期の小さな終了ファイル)。あわせて §6.3 の判定器と、その非対話テスト | 正常終了・強制終了・証跡欠落を runner が区別でき、判定器のテストが通る。証跡の欠落を成功へ読み替える修正にはしない |
| S1 | 最小の一周: 既存の `multi-window-stills.rhai` 1 本を、その専用の fixture と settings override ごと (`ui-smoke.ps1` の該当部分を流用して) タスクスケジューラ → Sandbox → 結果回収で流す。汎用の pack は渡さない (この script は root の 2 項目と特定の見開き設定を前提にしている) | 人の操作なしに 1 晩で結果が戻り、§6.3 の判定が付く |
| S2a | `test-script` 限定の観測の追加 (§6.1) と、script worker 側の trace (§4.4) | 製品コードの変更として設計レビュー・実装・独立レビューを通る |
| S2b | 生成器 v1: 骨格・設定カタログと pairwise・後半の選択・step の契約・C1〜C3・試行の判定・署名・`summary.json`。カタログ検証の cargo test | 1 晩に流れ、失敗が署名ごとにまとまり、届いた組の数が出る |
| S3 | 再現確認と縮小 | 再現した失敗に縮小済みの script と設定が付く |
| S4 | 範囲を広げる (F12 別窓と C4、コレクション、動画・音声とその「安定」の定義、`click_widget` の対象、GPU 軸) | 段ごとに語彙を足し、その語彙を使う scenario が流れる |

S0 の確認項目:

1. サブ PC の利用者セッションがロック中・RDP 切断中に、タスクスケジューラから Sandbox を起動でき、中で入力が届くか
2. runner と mIV の実際の token (昇格の有無・integrity level)・session・desktop・foreground の記録
3. 試験用ビルドが Sandbox 内で `--test-script` を完走するか (vGPU 有・無)。exit 0 / 1 / 2 と timeout がそれぞれ
   runner に正しく返るか (わざと失敗・環境失敗にする小さな script で確かめる)
4. 正常終了 (`run-native-return`) と強制終了 (`forced-watchdog`) を runner が区別できるか
5. わざと落とす試験用の操作で、WER dump が作られ、ホストまで回収できるか (ネットワーク無効の条件で)
6. runner が Sandbox の外では起動を拒否するか (固定 path・manifest・reparse の検査)
7. 共有フォルダでの受け渡し (RDP 無し)

#### S0 の結果 (2026-11-08、サブ PC、ビルド 423c00109 + キット 0b6541e94)

観測者はすべてサブ PC 担当 (スクリプト出力と、メイン PC へ戻した結果フォルダ `C:\miv-sandbox\s0-kit\results\`)。
時間枠の外だったので、サブ PC 担当が利用者に確認してから実行した。

| 項目 | 結果 |
| --- | --- |
| 1 ロック・切断中の起動 | **未確認**。RDP 接続中に手でホストのスクリプトを起動しただけ。タスクスケジューラの登録は S1 で行う |
| 2 token・desktop・前面 | runner と mIV は `WDAGUtilityAccount`、session 1、入力 desktop `Default`、昇格したまま (§5.2)。ok ケースで mIV の窓が起動 2 秒後に前面になり、targeted action (`select_root` の `target_mode=targeted`) が通った |
| 3 完走と終了コード | vGPU Disable: ok → exit 0 / Success、fail → exit 1 / Failure、env (未知の設定キー) → exit 2 / Environment、timeout (45 秒で runner が kill) → Failure。いずれも期待どおり。vGPU Enable は VM ごと落ちた (§4.6) |
| 4 正常終了と強制終了の区別 | 正常終了の `exit-record.json` (`path=run-native-return`・`finished_kind`) は ok と fail で残った。env は exit-record が無く (起動前の環境失敗)、判定器は Environment にした。終了 watchdog の強制終了 (`forced-watchdog`) は Sandbox では起こしておらず、S1a の子 process テストで確かめた範囲だけ |
| 5 WER dump | 代役の `mimageviewer.exe` (アクセス違反で落ちる .NET の exe) で dump 1 個 (約 880 KB) が作られ、ネットワーク無効のまま mapped folder 経由でホストへ戻った。判定器は Crash |
| 6 Sandbox の外での拒否 | **未確認** (コードの検査のみ。実 PC で runner を動かす試験はしない方針) |
| 7 共有フォルダでの受け渡し | **未確認**。S0 は RDP のドライブ共有 (`\\tsclient\C`) で受け渡した。共有の作成 (`scripts/combo/setup-subpc-share.ps1`) は利用者がサブ PC で行う |

S0 で直したこと: crash の代役のコンパイルで `/out:` が 2 つの引数に割れていた。VM ごと落ちた回に痕跡が
残らなかったので、Sandbox 内の 2 秒おきの生存記録 (`heartbeat.txt`、mIV の応答の有無・ログの写し) と、
ホスト側の VM 停止 (`vmmemWindowsSandbox` の消失) と WER の guest crash の報告を足した。
なお ok ケースの終了間際に、runner を起動した `cmd.exe` の窓が前面になった。S1 では runner の窓を最小化で起動する。

#### S1 の結果 (2026-11-08、サブ PC、キット 0007ee6cf + ビルド 423c00109)

観測者はサブ PC 担当 (ホスト出力・report.txt・タスクの状態) と、メイン PC へ戻した結果フォルダ
`C:\miv-sandbox\nightly-results\20261108-182629-796-Disable-38bf1ce4\` を ClaudeCode が読んだもの。
時間枠の外の昼間に `-RunNow` で 1 回。実行とタスク登録は、サブ PC の利用者がそれぞれ了承した。

- batch `completed`、ホストの exit 0、約 62 秒。試行 `multi-window-stills` は Success
  (`exit-record.json` は `run-native-return`・`Success`、script のログは開始 0.6 秒から done 6.4 秒まで)。
- 入力 desktop の preflight は一致 (thread・input・前面窓の desktop がすべて `Default`)。
- `wsb.exe` はサブ PC にあり、`logon.txt` を見た後の `wsb list` で今回の ID を 1 つに確定し、後始末で
  `wsb stop --id` を 1 回出した (exit 0)。実行後に `vmmemWindowsSandbox` と窓の process は残っていない。
- mIV のログの警告は更新確認の DNS 失敗だけ (ネットワーク無効のため、想定どおり)。`native-exception.log` は
  起動時の見出し行だけで、例外の記録は無い。
- タスク `mIV Nightly S1` を登録 (毎日 01:05、Interactive、IgnoreNew、上限 5 時間 55 分)。

夜間の実行 (タスク、人の操作なし。観測者はサブ PC 担当の Status・report.txt と、メイン PC へ戻した結果フォルダを
ClaudeCode が読んだもの):

| 回 | 結果フォルダ | 結果 |
| --- | --- | --- |
| 2026-11-09 01:05 | `20261109-010502-545-Disable-3d11b5e5` | batch `completed`、試行 Success (`run-native-return`)、約 67 秒、dump 0。ログの警告は更新確認の DNS 失敗だけ |
| 2026-11-10 01:05 | `20261110-010502-571-Disable-c5bdc4aa` | 同上 (約 67 秒)。タスクの LastTaskResult 0 |

§12 の S1 の終わりの条件 (人の操作なしに 1 晩で結果が戻り、§6.3 の判定が付く) は、サブ PC の
`C:\miv-combo\results` までは満たした。メイン PC への受け渡しは、共有がまだ無いのでサブ PC 担当が RDP の
ドライブ共有でコピーしている。利用者は 11-10 の回で Sandbox が開いてすぐ閉じるのを見ており、試行 1 本の
正常終了 (約 1 分) と合う。

**未確認**: ロック中・RDP 切断中の 01:05 の実行 (S0 の項目 1)。2 晩とも 01:05 の時点でサブ PC はログイン中
だった (利用者の記憶)。タスクスケジューラの履歴は無効のままにしている。

#### キットの作り直し (2026-11-29、master への追従後)

§15 の手順で作った。ソースとビルドはどちらも `ad6dac26f` (夜間用ブランチに master 7b4e6af92 まで取り込んだもの、
`source_dirty=false`)。

| 項目 | 値 |
| --- | --- |
| キット | `C:\miv-sandbox\nightly-kit-20261129-ad6dac26f` (メイン PC) |
| `kit.json` の SHA-256 | `C47F82081F1F96AA6E653013B4CDA0FE49CE010402244E858C376AD3E0896F4E` |
| `kit.json` の一覧 | 654 ファイル (`kit.json` を含めて 655、589.5 MB) |
| core の SHA-256 | `d9530bc9e400e19573e4eb58c5df2a16201b29db81d72935c08fe6e4b7e60506` |

サブ PC への配置と、翌晩の結果の確認は統括が行う (**未確認**)。

#### キットの作り直し (2026-12-01、v5.10.0 公開と S2a の master 取り込みの後)

S2a (`nightly-s1a-exit-evidence` 607634879) を master へ取り込んだので、§15 の手順 1 は不要になり、master の作業ツリーから作った。
ソースとビルドはどちらも master `45670e775` (`source_dirty=false`、`build.source_head` 一致)。取り込み後の lib 全件は、
既定で 22,370 件成功。test-script 版は 22,554 件中 1 件だけ失敗した (§1.447 の既知のページめくりのテストで、単独では成功)。

| 項目 | 値 |
| --- | --- |
| キット | `C:\miv-sandbox\nightly-kit-20261201-45670e775` (メイン PC) |
| `kit.json` の SHA-256 | `9F182A7EEE0C352883BB3799F648673F46BF87A0AC2BD625D958EEC6F1AFA777` |
| `kit.json` の一覧 | 654 ファイル (`kit.json` を含めて 655、591.4 MB) |
| core の SHA-256 | `e7b0220ad2963ab326d6dd7a19db444b6e5a1e64ee11e549215701c7169249b6` (`build\mimageviewer.exe`) |

`scripts\combo\` の 3 ファイル (`Nightly.ps1`・`combo-host.ps1`・`register-nightly-task.ps1`) は、前のキットと改行コードだけが違う
(前は LF、今回は CRLF。中身は同じ)。

配置 (2026-12-01 14:5x、観測者: サブ PC の Claude、結果は `C:\home\mimageviewer-subpc\nightly-kit-1201\results\`): robocopy 655 ファイル (終了コード 1)、`kit.json` の SHA-256 一致、入れ替え前の `Nightly.ps1` の `Assert-ComboKit` で `ok` (654 ファイル)、ホストの 3 本を新しいキットのものへ入れ替え (前の 3 本は `C:\miv-combo\deploy-20261201\host-before\`)、drop の先頭が新しいキット、Sandbox なし。タスクは Ready、NextRunTime 12-02 01:05。前のキット (`ad6dac26f`) での 11-30 と 12-01 の 01:05 の回は、どちらも Batch completed・Trial 001-multi-window-stills が Success (12-01 00:17 に手で起動した outside-window の回が 1 件ある)。新しいキットでの初回 (12-02 01:05) の結果の確認は統括が行う (**未確認**)。

## 13. 設計の簡素化について (CLAUDE.md の方針)

- **組み合わせを減らす**: 環境は batch ごとに必ず捨て、試行ごとに data を作り直す。異常終了の後は batch ごと
  終えて新しい Sandbox で続ける (残った process や clipboard を戻す仕組みを作らない)。scenario の中では操作を
  1 つずつ出し、完了を待ってから次を出す。v1 は静止画と本・1 窓に限る。
- **まれな失敗は割り切る**: 実行器の失敗 (Sandbox が起動しない、受け渡しの失敗、batch の timeout、trace の
  書き込み失敗) は、ログを残して次の batch か翌晩へ進むだけにする。再試行・途中状態の保存・失敗の種類分けは
  作らない。失うのは 1 晩分の試験結果だけで、利用者のデータは関わらない。
- 再現確認 (§7) は「不具合の判定」のための仕組みで、実行器の失敗を回復する仕組みではない。

## 14. レビュー記録

### 14.1 独立設計レビュー 1 回目 (2026-11-08、GPT-6.1 Sol / xhigh、対象 9b273097a)

指摘 12 件 (P1 4・P2 7・P3 1)。ClaudeCode が該当コードを読み、すべて妥当と判断して R2 に反映した。

| # | 指摘 | 反映先 |
| --- | --- | --- |
| P1-1 | 終了 watchdog の強制終了も exit 0 になり成功と誤判定する | §2.3、§6.3 (3 条件の成功、終了処理の固まりの欄)、S0-4 |
| P1-2 | 共通の安定判定は今の snapshot では作れない | §2.3、§6.1 (`test-script` 限定の観測を足す)、S2a |
| P1-3 | step の前提だけでは replay が固まらない。完了の待ちと前提不成立の扱いが要る | §4.4 (step の契約、論理対象、前提不成立) |
| P1-4 | 探索試験の bypass と mapped folder にホストを守る境界が無い | §9 (保留・別設計)、§5.2 (read-only 入力・clipboard 無効) |
| P2-5 | WER の対象名が portable の `mimageviewer.exe` と合わない | §2.3、§5.2、S0-5 |
| P2-6 | 非昇格起動と mIV の入力成立は probe で確かめていない | §2.2 (観測範囲の訂正)、§5.2、S0-2 |
| P2-7 | `log()` では落ちる直前の step が残らない | §2.3、§4.4 (worker 側の trace) |
| P2-8 | C3・C4 は現存窓を調べるだけでは成り立たない | §6.2 (台帳、明示 focus と新しい描画) |
| P2-9 | 設定の pairwise を機能の組み合わせの被覆と数えてしまう | §4.2 (骨格 + 設定 + 後半、届いた組を別に集計)、§1 (T2 全体の完了と扱わない) |
| P2-10 | 縮小の採用条件と時間配分が弱い | §6.5 (署名を分ける)、§7 (予算の固定、本数の見込み)、§8 (修正確認の条件) |
| P2-11 | data-dir の作り直しだけでは replay の初期状態が揃わない | §5.2 (試行ごとの領域、異常終了で batch を終える)、§4.5 (書き込みのある pack は複製)、§6.3 (既知 panic・HANG の扱い) |
| P3-12 | カタログ検証は merge 成功だけでは誤記を見逃す | §4.3 (再直列化の一致、競合検出) |

レビューが挙げた設計者への質問への回答: v1 は静止画と本・1 窓 (§4.1)。S0 に token・終了コード・強制終了・
dump・実行場所の拒否を追加した (§12)。時間枠の終わりは全実行の期限 (§5.1)。Q1 は S0 の mIV 起動前に決める (§11)。
§9 は範囲外にした。

### 14.2 独立設計レビュー 2 回目 (2026-11-08、同じ Sol セッション、対象 09b2928ee)

判定 **ACCEPT WITH CHANGES**。前回 12 件は 9 件解消・3 件部分解消。骨格 + pairwise + 後半、試行ごとの data、
異常終了後の Sandbox 廃棄の構造に新たな P1/P2 は無し。S0 の準備・環境調査は開始可能 (製品の起動は Q1 の後)、
ただし現行バイナリのまま S1 の成功判定へ進むのは不可、とされた。新しい指摘 4 件は ClaudeCode がコードで確認し
R3 に反映した。

| # | 指摘 | 反映先 |
| --- | --- | --- |
| P1 | 正常終了の `run-native-return` 行は `finish_logs()` の後に書かれ、保存されない (前回レビューでも見落とし) | §2.3、§12 S1a (終了の証跡の修正を S1 の前提に) |
| P2 | §6.3 が native crash の終了コードを取りこぼし、条件も重なる | §6.3 (判定の優先順、原値の保存、重なりの非対話テスト) |
| P2 | 受理の revision と描画内容の revision を同一視しない | §6.1 (revision の契約、S2a の条件) |
| P2 | 前提不成立を「再現しなかった」に数えられる。予算に Sandbox の起動・回収を含める | §7 (有効な試行、再現判定不能、ホストの予算管理) |

あわせて、S1 は `multi-window-stills.rhai` 専用の fixture と override を使うよう §12 に書いた。

### 14.3 独立設計レビュー 3 回目 (2026-11-08、同じ Sol セッション、対象 dc9ca489e)

判定 **ACCEPT**。2 回目の 4 件はすべて設計上解消、R3 の編集による新たな P1/P2 は無し。進め方は
「Q1 の了承後に S0、S1a の完了後に S1」で妥当。S2a は別途の独立設計レビューが必要。

### 14.4 S1 の実装レビュー (2026-11-08、実装 GPT-6.1 Sol / high、レビュー 別の GPT-6.1 Sol / xhigh)

指示書は [nightly-s1-first-loop-brief.md](nightly-s1-first-loop-brief.md)、手順は [nightly-s1-runbook.md](nightly-s1-runbook.md)。

| 回 | 対象 | 判定 | 主な指摘と対応 |
| --- | --- | --- | --- |
| 1 | cdd85748e | REJECT | P1 timeout で窓だけ止め VM が残り得る → guest の自己停止 + 所有した ID への `wsb stop` 1 回。P2 タスク引数の末尾 `\` → Windows の引数規則で引用 |
| 2 | 82b020c02 | REJECT | P1 `wsb list` の差分だけでは手で開いた Sandbox を止め得る → 今回の guest が書いた `logon.txt` を見てから ID を確定、所有未確認なら何も止めない。P2 guest の期限を 1 つに・自己停止は常に batch-timeout・後始末 5 分を枠内に確保 |
| 3 | b1a435f4f | REJECT | P2 後から開いた別 Sandbox の窓を閉じ得る → 所有確認時の PID と StartTime が一致する窓だけ閉じる |
| 4 | 65ee50d04 | ACCEPT | — |
| 5 | 0007ee6cf | ACCEPT | ACCEPT 後に ClaudeCode が runbook のキット作成を実行して見つけた、PS 5.1 の param 既定値で `$PSScriptRoot` が空になる件の修正。同型の穴が host・guest の起動経路に無いことも確認 |

所有未確認で Sandbox が残った場合に翌晩が `sandbox-busy` になるのは、利用者が手で開いた Sandbox を壊さないための
許容した結果として報告だけにする。Sandbox・タスクの実機の動作はサブ PC の 1 周で確かめる (未確認)。

### 14.5 master への追従 (2026-11-29、統括の子セッション。修正 GPT-6.1 Sol / high、レビュー 別の GPT-6.1 Sol / xhigh)

夜間用ブランチが master から 2429 コミット遅れていたので、`git merge master` (40a761d50、master 117af6c7c) で追従した。
衝突は 5 ファイル 14 か所で、両方の変更を残した: `App::update` の末尾は master の
`publish_main_drop_geometry`・`end_root_input_gate_pass` の後に S2a の `publish_tail`、`key_input.rs` は master の
`Arc<Mutex<PreparedSyntheticFrame>>` と `SyntheticRoutingTarget` に `released_ops` を載せ、`TestScriptSnapshot`・
`RunnerBridge` は master の `gamepad` と S2a の観測の欄を併記、全画面描画は S2a の `finish_draw` の後に master の
`record_fs_scroll_drawn_unit`。そのうえで master の API の変化に合わせ、test-script とテストのコードだけを直した。

| 回 | 対象 | 判定 | 主な指摘と対応 |
| --- | --- | --- | --- |
| 1 | 40a761d50 | ACCEPT WITH CHANGES | P1 単独の横長ページを回転して見開きの組に変わるとき、需要キーが変わらず旧い単ページの描画で完了と認めた → 需要キーに、組み立て済みの見開き構成のページ集合を入れる (読み取り専用の `peek_spread_display_composition_for_anchor`)。P2 RawInput が受け付けていない Up でも完了を通知した → op を同じ batch の Up と routing 先 (hwnd + viewport) に結び付け、受け付けて投入した後に 1 回だけ通知。P2 crop 枠のある見開きで content の観測が枠の mesh を見て記録されない → 画像の mesh の直後に観測 |
| 2 | 910d43c14 | ACCEPT | なし。既存のモード切替の回帰テストは、master がキーの後に同じ pass で組み直す (`FsKeyPageTransition::Rebased`、117af6c7c にもある) ので、op の pass で新しい構成が描かれ認定される形に改めた。レビューはこの理由を確認した |

既定ビルドへの漏れは無い (レビューの確認)。detached については「structural / not a symptom patch」に同意を得た。
master の script のゲームパッド入力と clipboard の貼り付け (`down_for_target`) は S2a の op 番号を持たないが、
S2b の生成器がまだ無いので S2a では許容とした。さらに後から入った master (7b4e6af92、lib テスト 3 件の修正を含む) を
取り込み (4e06c1674)、`viewer_context_audit` の A4 が `ContextRef::test_script_stability` を未承認の API として
止めたので、master の前例 (`video_seek_strip_test_script_snapshot`) と同じく許可リストへ足した (dbb9a0d25)。
本体 lib の全件は既定 22261 件・`--features test-script` 22445 件とも成功。画面に窓が出る段階 3
(page-turn-smoke・ui-smoke) は省略し、夜間 S1 の結果で代える (統括の判断)。

## 15. キットの更新 (リリースごとに master から作り直す)

夜間試験は、キットに入れた試験用ビルドを試す。キットが古いままだと、出荷する版ではなく
古い版を毎晩試し続けることになる (2026-11-29 時点でキットは 11-08 のビルド 423c00109 のままで、
master から 2429 コミット遅れていた)。そこでキットは次のときに作り直す。

| 項目 | 内容 |
| --- | --- |
| 担当 | 統括 (ClaudeCode Opus 5.5)。作業は子セッションに任せてよい。サブ PC への配置はサブ PC 担当 |
| 時期 | (1) リリースを公開した後、そのリリースのタグのコミットから。(2) test-script の観測・runner・判定器の変更が master へ入ったとき |
| 元にするソース | master (または (1) ではリリースのタグ)。S2a が master に入るまでは、夜間用ブランチ `nightly-s1a-exit-evidence` に先に master を取り込み、取り込んだ HEAD から作る |

手順 (メイン PC、どれもアプリを起動しない):

1. 夜間用の worktree (`G:\home\mimageviewer-nightly`) で `git merge master` を行う。S2a が master に
   入った後はこの手順は不要で、master の worktree から作る。衝突を解いた結果は独立レビュー (GPT-6.1 Sol / xhigh)
   にかけ、本体 lib の全件を既定と `--features test-script` の両方で流す
   (`run-heavy.ps1 -FullTest -Command ".\scripts\test-lib-full.ps1"` と `... -Features test-script`)。
2. `vendor/` を master の worktree (`C:\home\mimageviewer\vendor`) と揃える。build.rs が不足を名指しで止める。
3. 試験用の package を作る: `run-heavy.ps1` 経由で `.\scripts\prepare-portable-smoke.ps1 -TestScript`。
   `target\portable-smoke-package\.test-script-build.json` の flavor が `portable-test-script` になる。
4. コミット済みで未変更のツリーからキットを作る:

   ```powershell
   powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\combo\stage-nightly-kit.ps1 -Destination C:\miv-sandbox\nightly-kit-<YYYYMMDD>-<短いSHA>
   ```

   名前には作成日と元のコミットの短い SHA を入れる。`kit.json` の `source_dirty=false` と、
   `build.source_head` が元のコミットと一致することを確かめる。
5. `kit.json` の SHA-256 とファイル数を、サブ PC 担当への依頼と本書 §12 に記録する。

サブ PC 側 (サブ PC 担当、昼間に):

1. キットを `\\tsclient\C` 経由で `C:\miv-combo\drop\<キットの名前>` へコピーし、`kit.json` の一覧と
   SHA-256 を照合する。ホストは `drop` の直下で最終更新が最新のキットを選び、最新が不正なら古いものへ戻らない
   ([runbook](nightly-s1-runbook.md#結果の読み方))。コピーの途中でタスクを動かさない。
2. `C:\miv-combo\host` の 3 ファイル (`Nightly.ps1`・`combo-host.ps1`・`register-nightly-task.ps1`) が
   新しいキットの `scripts\combo\` と違えば、ホストが止まっている昼間に 3 つを同時に入れ替える。
3. 古いキットは消さずに残す (前のキットへ戻すときは、新しいキットを drop の外へ移す)。
4. 手で開いた Sandbox が残っていないことを確かめる (残っていると夜間が `sandbox-busy` で始まらない)。

翌朝、§8 のとおり結果を読む。新しいキットで 1 晩 Success が戻ることが、作り直しの完了の条件。
