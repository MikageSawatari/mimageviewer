# Antigravity CLI (agy) の使い方 (補助の担当)

Google の Antigravity CLI (`agy`、Gemini 4 Neon など) を、Codex と並ぶ補助の担当として呼ぶときの手順。
2026-12-04 に、統括 (ClaudeCode Opus 5.5) の依頼で準備した。

- **役割はまだ決まっていない。** 利用者が決めるまで、正式な担当は [AGENTS.md の Model Roles And Coordination](../AGENTS.md#model-roles-and-coordination)
  と CLAUDE.md「開発・公開担当とレビューの既定」のとおり (Gemini は入っていない)。この文書の
  [役割分担の案](#役割分担の案-未決定) は案であり、決定事項ではない。
- 独立レビュー (GPT-6.1 Sol / xhigh) の代わりに agy のレビューを使わない。
- オプションは agy 1.5.23 の `agy --help` / `agy help <サブコマンド>` と公式文書
  (https://antigravity.google/docs/) で確かめた。版が変わったら `agy --help` で確かめ直す。

## 1. 環境

- 本体: `C:\Users\mikag\AppData\Local\agy\bin\agy.exe` (PATH に入っている)。
- 認証: 利用者の Google AI Pro で OAuth (`~/.gemini/settings.json` の `oauth-personal`)。
  認証情報のファイル (`~/.gemini/google_accounts.json` など) は開かない・送らない。
- モデル: `agy models` で一覧。`gemini-4-neon-{low,medium,high,xhigh}`、`gemini-4-carbon-*`、
  `gemini-4-hydrogen-*`、Claude Opus / Sonnet 5.5 などが出る (2026-12-04)。
- MCP: `agy mcp list` は「No MCP servers configured」(2026-12-04)。Codex と同じく、利用者の
  普段の mIV ライブラリへつなぐ `mimageviewer` MCP を agy に登録しない。

## 2. agy が読む指示ファイルと AGENTS.md の大きさ

- agy が自動で読むのは、ワークスペースの `AGENTS.md`・`GEMINI.md`・`.agents/rules/*.md` と
  `~/.gemini/` の全体ルールだけ。**`CLAUDE.md` は読まない** (https://antigravity.google/docs/rules.md)。
  必要な CLAUDE.md の節や設計文書は、プロンプトで名指しして読ませる (Codex と同じ扱い)。
- 1 ファイル 24,000 バイトの上限があり、超えた分は切り捨てられる。全体ルールと常時ルールの合計にも
  20,000 トークンの枠がある (同文書「Size limits and token budgets」)。
- 2026-12-04 の時点で AGENTS.md は作業ツリー上 26,158 バイト (CRLF) あり、agy には
  `<truncated 2161 bytes>` として末尾の「Documentation And Release Notes」「Git」の節が届いていなかった。

### 決めたこと: AGENTS.md を縮める (案 a)

| 案 | 長所 | 短所 |
| --- | --- | --- |
| (a) AGENTS.md を 24,000 バイト未満に縮め、詳細は既存の文書への参照に置き換える | agy にも Codex にも同じ規則が全部届く。指示の正本が 1 つのまま | Codex の入口を書き換えるので、内容を落とさない確認が要る |
| (b) agy 用の短いルールを `.agents/rules/` に置く | AGENTS.md に触らない | AGENTS.md の切れは残る (agy は AGENTS.md も読むので、切れた末尾は届かないまま)。同じ規則を 2 か所に書くことになり、片方だけ更新されてずれる |

(a) を選んだ。(b) では問題 (AGENTS.md の末尾が届かない) が解消せず、規則の二重管理も生む。
(a) は文言を詰めただけで、規則は削っていない。長い手順の節 (「Verification Build Handoff」
「Verification Builds (Windows native features)」) は、要点を残して詳細を
[development-build-and-test-native.md](development-build-and-test-native.md)・
[interactive-release-verification.md](interactive-release-verification.md)・
[release-checklist.md](release-checklist.md) への参照にした (どれも既に同じ内容を持つ)。
CLAUDE.md の消えた節を指していた参照 (文書の同時更新、ネイティブ依存物、リリース手順、git の手順) は、
移動先の文書へ直接つないだ。

- 縮めた後の大きさ: 22,278 バイト (CRLF の作業ツリー換算。LF で 21,942 バイト)。縮めた版は、別のエージェントに
  旧版と箇条ごとに照合させ、意味が変わった 6 か所 (「可能な範囲で」「明示的に必要な場合だけ」など) を元に戻した。
- 確かめ方: agy に AGENTS.md の最後の `## ` 見出しを答えさせ、`## Git` と最後の箇条書きの冒頭、
  切り捨ての印が無いことを確かめた (2026-12-04、gemini-4-neon-medium)。
- 今後: AGENTS.md の冒頭に「作業ツリー上 23,000 バイト未満に保つ」(agy の上限より 1,000 バイト手前)と書いた。大きさは CRLF で数える
  (リポジトリの中身は LF だが、`core.autocrlf=true` で作業ツリーは CRLF になり、agy はそれを読む)。
  PowerShell なら `(Get-Item AGENTS.md).Length`。

## 3. 読み取り専用で呼ぶ (レビュー・調査)

### 3.1 大事な前提: `--mode plan` は読み取り専用を強制しない

- `--mode plan` はプロンプトの先頭に `/plan` を付けるだけで、ファイル変更を止める仕組みではない
  (https://antigravity.google/docs/cli/modes.md)。会話一覧の題名も `/plan ...` になる。
- `-p` (headless) では、許可を求める操作は自動で拒否される (soft-deny)。**実行は続き、exit 0 で終わり**、
  stderr に拒否された操作が出る。JSON 出力では `denied_actions` に入る。最後の操作が拒否されると
  `response` が空のまま終わることがある (下の試行記録)。
- `--mode` を付けない `-p` は、使える環境では `auto` になり、ワークスペースの編集を自動で行う
  (https://antigravity.google/docs/cli/headless.md)。**読み取り専用で呼ぶときは必ず許可の設定を渡す。**

### 3.2 許可の設定: `scripts/agy/readonly-settings.json`

`--settings <JSON またはファイル>` で、その回だけの設定を渡せる (`agy --help`。保存されない)。
リポジトリに読み取り専用の設定を置いた:

- 許可: 読み取りの git サブコマンド (`show`・`log`・`diff`・`grep`・`blame`・`status`・`ls-files`・
  `ls-tree`・`rev-parse`・`cat-file`) だけ。
- 拒否 (拒否は許可より優先): ファイルの書き込み全部 (`write_file(*)`)、ファイルを書く・外部の
  プログラムを起動する git のオプション (`--output`・`--open-files-in-pager`/`-O`・`--ext-diff`・
  `--textconv`)、cargo、ネットワーク (`read_url`・`execute_url`)、MCP。
- Windows のシェル (agy は PowerShell で実行する) では、コマンドの許可は 1 行全体の一致になるので、
  `command(regex:...)` で書いている (https://antigravity.google/docs/permissions.md)。
  パイプでつないだ別のコマンド (`| Select-String` など) は許可されず拒否される。ワークスペース内の
  ファイルは agy 自身の読み取り・検索の道具で読める。
- ワークスペース外の読み取りは既定で「確認」なので、headless では拒否される。利用者の私的なファイルを
  読ませないため、許可を広げない。

### 3.3 `--sandbox` と worktree

- `--sandbox` はコマンドを OS の制限付き環境で動かす (Windows 11 24H2 以降の 2026 年 8 月の更新以降が要る。
  https://antigravity.google/docs/sandbox.md)。このメイン PC では有効に働いている (2026-12-04 の試行で、
  sandbox の有無で結果が変わった)。
- **worktree では sandbox の中から git が動かない。** worktree の `.git` が指す親リポジトリの
  `.git` (`C:\home\mimageviewer\.git`) がワークスペースの外にあるため、
  `fatal: not a git repository: C:/home/mimageviewer/.git/worktrees/<名前>` で止まる。
  `read_file(<git-common-dir>)` を許可に足すと、そこが読み取り専用で見えるようになり動く。
  下の呼び方はこれを自動で足している。

### 3.4 呼び方 (Bash ツールから)

```bash
# リポジトリ (または worktree) のルートで実行する。
S=<scratchpad>   # 出力の置き場。/tmp は他のセッションと共有なので使わない
COMMON=$(git rev-parse --path-format=absolute --git-common-dir)
python - "$S/agy-settings.json" "$COMMON" <<'EOF'
import json, sys
s = json.load(open("scripts/agy/readonly-settings.json", encoding="utf-8"))
s["permissions"]["allow"].append(f"read_file({sys.argv[2]})")
json.dump(s, open(sys.argv[1], "w", encoding="utf-8"), indent=2)
EOF
agy -p "$(cat "$S/prompt.txt")" \
  --model gemini-4-neon-high --mode plan --sandbox \
  --settings "$S/agy-settings.json" \
  --output-format json --print-timeout 900s \
  < /dev/null > "$S/agy-out.json" 2> "$S/agy-out.err"
git status --short   # 何も変わっていないことを確かめる
```

- **stdin は必ず閉じる** (`< /dev/null`)。`--input-format stream-json` を使うとき以外、stdin から
  読ませない。プロンプトはファイルに書いてから `"$(cat ...)"` で渡す (バッククォートや `$` を含むため)。
- `--print-timeout`: 既定は 0 (終わるまで待つ)。レビューは 5 分を超えることがある (下の試行記録) ので、
  900s 程度にする。Bash ツール側のタイムアウトもそれより長くする。
- `--effort low|medium|high|xhigh|max` もあるが、モデル名に `-high` などが付いているので通常は使わない。
- プロンプトに書くこと: 読み取り専用であること、ファイルを変えないこと、cargo・ビルド・テスト・
  git の読み取り以外のコマンドを実行しないこと、パイプを使わないこと、作業ツリーが対象のコミットより
  古いなら `git show <コミット>:<パス>` で読むこと、出力の形式 (重大度・`file:line`・失敗の筋道・確信度・
  最後に `VERDICT:` の 1 行)。読ませたい CLAUDE.md の節や設計文書は名前で指定する。

### 3.5 出力の受け取り方

- `--output-format json` で、最後に 1 つの JSON が出る: `conversation_id`・`status`・`response`
  (最終回答の本文)・`duration_seconds`・`num_turns`・`usage` (`input_tokens`・`output_tokens`・
  `thinking_tokens`・`cache_read_tokens`・`total_tokens`)・拒否があれば `denied_actions`。
- 本文は UTF-8 で読む。日本語の Windows の Python で `print` すると cp932 で落ちるので、
  `PYTHONIOENCODING=utf-8` を付けるか、ファイルに書き出してから読む。
  ```bash
  PYTHONIOENCODING=utf-8 python -c "import json,sys; d=json.load(open(sys.argv[1],encoding='utf-8')); print(d['response'])" "$S/agy-out.json"
  ```
- `response` が空で `denied_actions` があれば、許可外の操作で止まっている。stderr に拒否された
  操作が出る。続きは 4 節のとおり同じ会話で「コマンドを実行せずに結論を書いて」と頼む。
- `tail` などで切らずに全文を読む。指摘は Codex のときと同じく該当コードを読んで真偽を判断する。

## 4. 会話の続け方と使用量

- `-p` は毎回新しい会話になる。続けるときは `--conversation <conversation_id>` (`-r`・`--resume` も同じ)。
  `-c` / `--continue` は「直近の会話」なので、他のセッションも agy を使っていると別の会話に
  つながり得る。**ID を指定する。**
- 毎回新しく呼ぶと、最初の回はプロンプトのキャッシュが効かず、使用量が多くなる。GitHub issue
  [google-antigravity/antigravity-cli#1411](https://github.com/google-antigravity/antigravity-cli/issues/1411)
  (2026-11-04、未解決) で、`-p` の 1 回あたりの消費が対話より 2.5〜7.2 倍という報告があり、
  担当者 (2026-11-06) は、キャッシュの読み取りは重みが軽いこと、新しい会話は冷えたキャッシュから
  始まること、別プロセスでの `--conversation` 継続にも起動の負担があることを説明し、
  1 つのプロセスを開いたまま `--input-format stream-json --output-format stream-json` で続けるか、
  `--conversation` で続けることを勧めている。
- mIV での使い方: 同じタスクの同じ段階 (指摘への質問、修正後の再確認) は `--conversation` で続ける。
  関係のない別のタスクは新しい会話にする。stream-json の常駐は、人が見ていない連続実行に
  なりやすいので使わない。
- 古い会話は `agy conversations list` で見られる (`clean`・`compact` もある)。

### 使用量の見方

- `agy usage` (`--json` もある) で、「Gemini Models」と「Claude and GPT models」それぞれの
  5 時間枠・週の枠の残りと、戻る時刻 (UTC) が出る。
- 大きな依頼の前後に `agy usage` を記録し、減り方を報告に書く。5 時間枠が少ないときは、
  急がない依頼を見送る。

## 5. 規約と私的なデータ

- 第三者の記事によると、2026-12-01 の規約改定で、改変していない agy を他のツールから headless
  (`agy -p`) で呼ぶことは認められた。#1411 の担当者の回答 (2026-11-06) も、個人の 1 アカウントでの
  `agy -p` を正式に支える立場。規約の原文はまだ確かめていない。
- 禁止されている (と同じ記事が伝える) こと: 認証情報を agy の外で使う、複数人で共有する、
  1 台で複数のアカウントを同時に使う、**人のいない高頻度の自動実行**。
  - mIV では、agy の呼び出しは統括または利用者が依頼ごとに 1 回ずつ行う。ループ・スケジュール
    (`/loop`・cron・夜間の自動試験など) から agy を呼ばない。
- 個人向けプランで送ったコードが学習に使われるかは確かめていない (未確認)。
- **利用者の私的なファイルを送らない。** プロンプトに入れない・読ませないもの: `%APPDATA%\mimageviewer`
  の設定・DB・ログ (perf ログ・remote ログを含む。パスやファイル名に私的な情報が入る)、利用者の画像・
  動画・本、5ch などの報告者とのやり取りの個人情報、`~/.gemini` の認証情報。性能の調査で数値が要るときは、
  統括が集計した数値だけを渡す。
- agy に cargo・ビルド・テストを実行させない (重い処理は `run-heavy.ps1` 経由で統括が回す決まりがあり、
  読み取り専用の設定でも拒否している)。製品の exe を起動させない (AGENTS.md の規則が agy にも届く)。

## 6. 試行記録 (2026-12-04)

| 試し | モデル | 時間 | 結果 |
| --- | --- | --- | --- |
| 接続の確認 (統括) | neon-medium | 18 秒 | 成功。5 時間枠・週の枠とも約 1% |
| AGENTS.md の最後の見出し (縮めた後) | neon-medium | 16 秒 | `## Git` まで届き、切り捨ての印なし |
| `dc776208e` (§1.990) のレビュー 1 回目 | neon-high | 319 秒 | git の読み取りを多数行った後、パイプ付きのコマンド (`git ls-tree ... \| Select-String ...`) が拒否され、`response` が空のまま exit 0 |
| 同じ会話の続き (`--conversation`) | neon-high | 83 秒 | 拒否されたコマンドを答え、コマンドなしで最終レビューを出した |
| 許可の確認 | neon-low | 各 15〜20 秒 | `git diff --output=...` は拒否、`git log` は許可。worktree では sandbox の中で git が止まり、`read_file(<git-common-dir>)` で解消 |

- 使用量: レビュー 1 回目で「Gemini Models」の 5 時間枠が 99% → 95%、週の枠が 99% → 98%。
  続きの回は表示上変わらず (95%・98%)。1 回目は `cache_read_tokens` 129 万・`input_tokens` 14 万、
  続きの回の増分は `input_tokens` 約 2,900・`cache_read_tokens` 約 14 万で、続きはほぼキャッシュから読まれた。
  この日の試行全体 (上の表の全部) で、5 時間枠は 100% → 93%、週の枠は 100% → 98%。
- 読み取りだけで終わったか: 作業ツリーに変更は出なかった (`git status --short` で確認)。
  ファイルの書き込みは許可の設定で拒否している。
- 指摘の質: 3 件 (P2 2 件・P3 1 件)、判定 CHANGES_REQUESTED。統括側 (この文書の作成者) で次をコードと文書で確かめた。
  - P2: `walk_snapshot_roots` を使う前面の処理のうち、サブ展開 (`src/app/subfolder_expansion.rs:628`)
    とスマートフォルダ (`src/app/smart_folder.rs:5627`) は今も `Some(activity_gate)` を渡している。
    サブ展開の設計書 `docs/subfolder-expansion-view-plan.md` (§1.990 時点の 547〜548 行) は
    「`ActivityGate` は付けない」と書いており、コードと食い違っている。これはコミットが新しく入れた
    不具合ではなく、元からの同型の経路。§1.990 の独立レビュー (ACCEPT) の記録には出ていない指摘。
    利用者に効く遅れかは未確認 (実行時の観測はない)。
  - P3: 数えるのに 1 秒を超えるとき、索引の処理が再開して I/O を取り合う。コミット前からある状態で、
    agy 自身も退行ではないとしている。
  - 回帰テストの評価 (旧コードで 60 秒のゲートにより 10 秒の期限を超えて落ちる) は妥当な読み。

## 7. 試行記録 (2026-12-05、設計の意見)

- 依頼: §1.788 (raw click の判定) の設計の意見。読む範囲を 3 つ (設計書の 2 区間、helper の 400 行、egui の pointer の判定) に絞り、
  Astra の結論は伏せて独立に聞いた。neon-high、`--mode plan --sandbox`、読み取り専用の設定、worktree (G:) で実行。
- 時間 344 秒、`total_tokens` 約 12 万 (`input_tokens` 約 7.9 万、出力 4.2 万うち思考 4.1 万、`cache_read_tokens` 約 7.4 万)。
  「Gemini Models」の 5 時間枠 100% → 97%、週の枠 97% → 96%。拒否された操作なし。作業ツリーの変更なし。
- 結果: 結論は Astra (gpt-6-astra / medium) と同じ方向 (vendor/egui で押下の所有とクリックの資格を一元化)。
  Astra に無かった案 (vendor 不変で解放点だけで判定) と、入力の列つきの回帰テスト 3 本を出した。
  統括が引用 2 か所 (`src/ui_helpers.rs:133`、`vendor/egui/src/input_state/mod.rs:1117-1125`) をコードで確かめ、正しかった。
  ほかの引用は未確認。要点は [next-release-backlog.md §1.788](next-release-backlog.md) に記録した。
- 気づいた点: 1,500 字の上限に詰め込んだため、略語の多い密な文になった (読みやすさのために上限は 2,500 字程度でよい)。
  課題文にすでに「r2〜r5 で毎回食い違いが出た」と書いてあったので、結論の方向は課題文から推せた面がある。
  独立性を見るなら、統括が答えを知っている問いで、答えにつながる経緯を伏せて試す。

## 役割分担の案 (未決定)

利用者の意向 (2026-12-04): まずは補助的なところと、Neon が得意とする最適化の周りを試したい。
今の役割 (AGENTS.md) と重ならないように、次の形を案とする。**決めるのは利用者。**

| 用途 | 案 | 今の担当との関係 |
| --- | --- | --- |
| 第 3 の意見のレビュー | 独立レビュー (Sol / xhigh) の後、または並行して、**読み取り専用で広く見る観点**を頼む。特に「同型の経路・呼び出し元を全部挙げる」「設計書とコードの食い違いを探す」。結果は統括が真偽を確かめてから扱う | Sol の独立レビューの代わりにしない。Astra (見解相違・難しい構造設計の追加確認) とは、頼む問いが違う: Astra は 1 つの絞った論点の判断、agy は広い洗い出し |
| 補助のタスク | 読み取りの調査 (呼び出し元の洗い出し、関係する文書の特定、変更範囲の見積もり)、文書の下書きの確認 | 実装・設計の決定はしない |
| 速度面のコーディング (最適化) | 下の段階で試す | 実装の担当は今の Sol のまま。agy の変更も Sol の独立レビューを通す |

### 最適化を試すときの進め方 (案)

利用者の質問「機能の箇所を絞って高速化を指示してみるのがよいか」への案: **よい。ただし最初は
読み取り専用の「調査と提案」から始め、絞り方を次のようにする。**

1. **対象を 1 つの処理に絞る** (例: 特定のフォルダの読み込み、サムネイルの生成の 1 段、検索の 1 経路)。
   「mIV を速くして」のような広い依頼はしない。
2. **測れる目標を先に決める。** 既存の perf の区間 (`perf::event`) や計測テストで、どこに何ミリ秒
   かかっているかを統括が先に示す (利用者の perf ログそのものは渡さず、集計した数値だけを渡す)。
3. **1 段目は提案だけ** (読み取り専用)。agy が改善案と根拠 (どの区間がどれだけ縮む見込みか、守るべき
   不変条件) を出し、統括が採否を決める。
4. **2 段目で実装を任せるなら**、専用の worktree で `--mode accept-edits` と、書き込みを
   その worktree に限った許可の設定を用意する (この準備ではまだ作っていない)。ビルド・テストは
   agy にさせず、統括が `run-heavy.ps1` 経由で回す。変更は Sol / xhigh の独立レビューを通す。
5. 性能の改善でも、AGENTS.md の規則 (UI スレッドに同期 I/O を足さない、既存の挙動を削らない) と
   [ui-responsiveness.md](ui-responsiveness.md) §4 のチェックリストは同じ。空きメモリなど実行時の状態で
   挙動を変える最適化は、利用者の方針 (設定で挙動が決まることを優先) に反するので、提案の段階で外すよう
   指示に書く。結果の比較は同じ条件の計測で行う。

任せない領域 (案): リリース作業、detached viewer のリワーク、永続データのスキーマ変更、
人のいない繰り返し実行。

## 8. 試行記録 (2026-12-05 深夜、最適化の 1 段目: サムネイル比率の自動選択の待ち)

- 依頼: 利用者の「フォルダ移動から比率の自動切り替えまで約 1 秒待つ」の短縮案。統括が利用者のログを集計した数値だけを渡した
  (フォルダ名・ログ本体は渡していない): 初回訪問の切り替え 75 回、中央値 1.25 秒、山は約 0.5 秒と約 1.25 秒。
- 1 回目: 16 秒で、シェルのコマンド (grep と見られる) が読み取り専用の設定で拒否され、`response` が空で終わった。
  同じ会話の続きで「コマンドを使わず読み取りだけで」と頼み、286 秒で回答 (`total_tokens` 約 16 万、`cache_read_tokens` 約 50 万)。
  2 回合わせて「Gemini Models」の 5 時間枠 97% → 94%、週の枠 96% → 94%。作業ツリーの変更なし。
  → 依頼文に最初から「シェルのコマンドは使えない、読み取り用のツールだけで」と書く。
- 結果 (コード読み、実行の観測なし): 0.5 秒の山は「フォルダ移動の操作自体が入力 idle 500ms ゲートを始動」+ 直後の +8 サンプルで
  streak 成立、1.25 秒の山は 500ms + streak 750ms (読み込みが速い・小さいフォルダほど +8 に届かず遅い山に落ちる)。
  通常一覧で移動直後の catalog が 0 件なのは §1.800 S1 以後の仕様どおり。統括が `bump_input_seq` (`src/app.rs`) が
  `last_input_at` を更新すること、通常一覧の `HashMap::new()`、`auto_aspect_thumbnails_terminal` をコードで確かめた。
- 提案: 案 1 移動前の入力を idle ゲートから外す / 案 2 (推奨) 案 1 + 初回未確定のときだけ、全件そろっていれば streak を免除し、
  そろっていなければ 200ms / +4 に短縮 (確定後は 750ms / +8 と移動後の入力の 500ms を維持) / 案 3 定数の一律短縮 (既存の
  anti-flapping を弱めるので非推奨と agy 自身が明記)。採否は利用者の判断待ち。原文は統括の scratchpad (agy-aspect-out2.json)。

## 9. 試行記録 (2026-12-06、過去問: 答えの分かっている不具合をヒントなしで調べる)

- 目的: 利用者の依頼で、採点できる形で agy の調査力を測る。題材は付箋ボード §1.975 の「範囲を取り込む」が全画面真っ黒になる件
  (利用者が試用版で報告。設計担当と Sol が原因を特定し、e14f739c7 で修正済み)。
- 答えを見せない準備: 修正前の 5ae870d3f を `git archive` で `src`・`docs`・`Cargo.toml`・`AGENTS.md` だけ書き出し
  (`G:\home\mimageviewer-agyexam-975`、git の履歴なし。修正の語 `LastPresentTime` が含まれないことを確かめた)。
  設定はコマンドを全部拒否 (`command(*)`)、書き込み・ネットワーク・MCP も拒否。渡したのは症状と環境 (3 画面・縦置きあり・毎回) だけ。
- 費用: 359 秒、`total_tokens` 約 32 万 (入力 約 28.5 万・出力 約 3.5 万)、`cache_read_tokens` 約 250 万。拒否された操作なし。
- 採点 (答え: `DuplicateOutput` 直後の最初の `AcquireNextFrame` は `LastPresentTime == 0` で中身が全ゼロ。中身の入ったフレームを
  期限付きで待ち、空のフレームは読まずに解放し、期限切れは取得失敗にする):
  - 原因: 正解。`capture_acquire.rs` の該当行を挙げ、`DXGI_OUTDUPL_FRAME_INFO` を読んでいないこと、Alpha を 255 で上書きするので
    全ゼロが不透明の黒になること、オーバーレイと保存の両方が同じ `bgra` を読むので「両方黒」になることまでコードで示した。確信度「高」。
  - 直し方: 修正とほぼ同じ (期限付きで待つ・空フレームは解放・期限切れは `Err` で黒を保存しない)。
  - 確かめ方: DXGI を使わずにテストできる形に切り出す案と、待機中の取消でも `ReleaseFrame` を漏らさないテストを挙げた。
    後者は実装の独立レビューで Sol が P2 として指摘した点そのもの。
  - 弱い点: 「Win11 + NVIDIA で広く知られている」は根拠を示していない一般論。ほかの候補 (保護コンテンツ・HDR) は可能性が低い理由と
    切り分け方を添えて並べており、言い切ってはいない。推測とコードで確かめたことを分けて書いていた。
- 統括の評価: 調査 (原因の特定と直し方の設計) は、この題材では Sol と同じ水準。次は実装の試しに進むかを利用者が判断する。

## 10. 比較: grok CLI に同じ過去問 (2026-12-06)

- 目的: 利用者が Grok for builders への申し込みを検討するにあたり、Grok の能力を §9 と同じ題材・同じ文面で測る。
- 準備: §9 と同じく修正前の 5ae870d3f を `git archive` で `G:\home\mimageviewer-grokexam-975` に書き出し (履歴なし、
  `LastPresentTime` を含まないことを確認)。終わったら削除した。
- 起動 (grok CLI 1.0.104、`grok-4.7`):
  `grok --prompt-file <file> -m grok-4.7 --permission-mode dontAsk --allow Read --allow Grep --deny Bash --deny Edit
  --deny WebFetch --deny WebSearch --deny MCPTool --disable-web-search --no-memory --sandbox enabled --output-format json < /dev/null`。
  - `-p` (`--single`) と `--prompt-file` は同時に使えない (使うと引数エラーで即終了)。ファイルから渡すときは `--prompt-file` だけ。
  - **Windows では `--sandbox` が効かない** (`sandbox could not be applied: this build has no sandbox enforcement for this platform`)。
    読み取り専用を守っているのは `--allow` / `--deny` の規則だけ。今回は拒否に当たった操作も無かった。
- 費用: 538 秒、13 回のモデル呼び出し。入力 約 9.8 万・キャッシュ読み 約 64.5 万・出力 約 3.3 万 (うち推論 約 2.8 万)。
  CLI が報告する API 換算の費用は 0.72 USD。
- 採点 (答えは §9 と同じ):
  - 原因: 正解。出力ごとに `AcquireNextFrame` を 1 回だけ呼び `DXGI_OUTDUPL_FRAME_INFO` を捨てていること、`AccumulatedFrames == 0` /
    `LastPresentTime == 0` のフレームを画像として使っていること、Alpha を 255 にするので全ゼロが不透明の黒になること、オーバーレイと
    保存が同じバッファなので両方黒になること、取得失敗の経路では付箋が増えないので「黒が `Ok` で通った」ことまでコードで示した。確信度「高」。
  - 直し方: 核は修正と同じ (フレーム情報を読み、空なら解放して期限付きで取り直し、期限切れは `Err`)。加えて `ReleaseFrame` を
    CPU 処理より前にする案 (妥当)。一方で、dirty rect が空なら捨てる・BGR が全ゼロなら `Err` にする・HDR 用に `DuplicateOutput1`
    へ替える、は今回の修正には不要な追加で、全ゼロ判定は本当に黒い画面を失敗にする (本人もそう書いている)。
  - 確かめ方: DXGI なしでテストできる純粋関数への切り出しと、出力ごとのフレーム情報の記録を挙げた。agy が挙げた「待機中の取消でも
    `ReleaseFrame` を漏らさない」(Sol の P2) には触れていない。
  - 弱い点: 「NVIDIA の複数・回転出力では毎回頭がゼロ」「この API ではよく報告がある」は根拠のない一般論 (agy と同じ型の弱点)。
    「静かなデスクトップでは最初の `S_OK` がポインタ更新だけ」も推測。推測とコードで確かめたことは分けて書いていた。
- 統括の評価: 原因の特定は agy・Sol と同じ水準。直し方は余計な追加が多く、レビューの論点の先取りは agy のほうが良かった。
  時間は agy の約 1.5 倍。1 題だけの比較なので、能力差の結論は出さない。

## 11. 試行記録 (2026-12-06、実装の試し: §1.988 AI 連携の許可保存を UI スレッドから外す)

- 目的: 利用者の判断 (「実装も試す」) で、agy に実装を 1 件まるごと任せる。題材は §1.988 (§1.957 の独立レビューの P2 から起こした
  不具合)。v5.14.0 の公開前は master へ入れない。
- 準備: 専用の worktree `G:\home\mimageviewer-epubcover794` にブランチ `agy-988` を master fe4108734 から作った。設定は §6 と同じ
  読み取り中心に、worktree 内の編集だけを許可 (cargo・git の書き込み・ネットワーク・MCP は拒否)。ビルドとテストは統括が
  run-heavy 経由で流し、独立レビューは Codex (Sol/xhigh) が行った。
- 経過 (3 往復):
  1. 初回 (約 18 分): 11 ファイル・約 960 行 (8f754a634)。既存の `save_browser_integration_worker` に揃えた 9 キーの部分保存 worker と、
     メモリ上の live 値を作り、テスト 6 件を足した。**一度もビルドせずに書いたのに、コンパイルは一度で通り、新しい warning なし、
     関連テスト 563 件成功。** 独立レビューは REVISE、P1 1 件: live が None のとき live のロックを放してから SQLite を読むので、
     その間に許可を狭めると狭める前の許可が MCP の応答の再照合を通る。
  2. P1 の修正 (570 秒): 許可の正本を DB を開いた時点で必ず初期化するメモリ上の 1 か所に寄せ、SQLite への読み戻しを無くした
     (cc93ece89)。初期化の経路 7 種を列挙して報告した。再びコンパイル一度で通り、関連 992 件成功。レビューは P1 解消、
     ただし P2: 足した回帰テストが旧実装に戻しても通る (hook の位置が live を読む前で、競合の順序を作れていない)。
     統括が気にした「許可の値だけが壊れていると設定 DB 全体が開けなくなる」は、Sol が修正前から同じ挙動だと確かめ、退行ではなかった。
  3. テストの修正 (614 秒): SQLite のロックを握ったまま読み取りを呼び、期限内に終わらなければ失敗する形に書き直し、hook を消した
     (d8e897c58)。関連 993 件成功。レビューは **ACCEPT** (P3 1 件: 2 秒の期限はスケジューリングの遅れでも落ち得る。flaky の証拠はなし)。
- 採点:
  - 良い点: 既存の仕組みに揃える判断、採らなかった案と理由の説明、まれな失敗の割り切り (CLAUDE.md) の適用、初期化経路の列挙が
    正確だった。**コンパイルを一度も見ずに 3 回とも通した**。指摘を受けた後の直し方は構造的で、症状を隠す修正はしなかった。
  - 弱い点: 並行処理の競合 (ロックの切れ目) を初回に見落とした。回帰テストは「修正後に通る」ことだけを確かめ、「修正前に落ちる」ことを
    確かめていなかった (2 回目)。どちらも独立レビューで見つかった。
- 統括の評価: 実装の 1 件として、独立レビュー込みで使える水準。ただし Sol の独立レビューは省けない (2 回とも実害のある指摘)。
  ビルドとテストを統括が流す往復が要るので、急ぎの作業より、期限に余裕のある修正に向く。

## 12. 試行記録 (2026-12-06〜07、実装の第 3 の意見: §1.916 a2+a1)

- 目的: 利用者の依頼 (「再生開始時のちらつきは以前も苦労したところ。agy の評価も兼ねて第 3 の意見を」)。題材は §1.916
  (一覧から 4K 動画を全画面で開くと黒くなる) の a2 (隠れた presenter に最初のフレームを描いてから公開) と a1 (GPU の準備の前倒し)
  の実装 2907c7633。Sol (xhigh) の独立レビューは REVISE を出し済みで、その指摘 (P1〜P4) と判定は agy に伏せた。
- 呼び方: §3.4 のとおり (`gemini-4-neon-high`・`--mode plan`・`--sandbox`・`readonly-settings.json` + git-common-dir の読み取り)。
  作業ツリーでは並行して Codex が修正中だったので、対象は `git show 2907c7633:<パス>` / `git diff 717d012d5 2907c7633` で読ませた。
  渡したのは目的・a1/a2 の設計の要約・関連ファイルの場所・重点 (同型の経路の列挙、設計文書とコードの食い違い) だけ。
- 費用: 872 秒 (約 14.5 分)、`total_tokens` 約 36 万 (入力 約 30.5 万・出力 約 5.1 万、うち推論 約 4.1 万)、
  `cache_read_tokens` 約 650 万。5 時間枠 100% → 91%、週の枠 84% → 81%。拒否された操作なし。作業ツリーは変更なし。
  出力は約 5,400 字で、頼んだ 2,500 字程度を大きく超えた。判定は REVISE。
- Sol の指摘との突き合わせ:
  - agy も見つけた: 最初のフレームの提示失敗だけが出力全体の停止になる (Sol P2)、テストが本番の公開処理を通っていない (Sol P4)。
  - agy が見落とした: 公開前の早期終了で GPU フレームが presenter の後始末より先に解放される drop 順 (Sol P1。agy は逆に
    「drop 順も破綻していない」と書いた)、起動中に届いた表示状態の command (pose・回転など) を反映せずに 1 枚目を描く (Sol P2 を
    設計担当が一般化したもの)。
- agy だけの指摘 (5 件、設計担当がコードで確かめ、すべて事実。修正に取り込んだ):
  1. prime〜公開の間に次の動画へ送られると、旧 source の公開が共有の `first_presented` を立て、App が新しい動画を「準備完了」と見る窓ができる。
  2. 同じ間に seek されると、古い serial・pts で clock の anchor を書き戻し得る (1 と合わせて「公開時に古ければ受領を捨てる」1 つの規則に)。
  3. 非表示で始まる open でも hidden の窓へ present し、フレームの状態だけ「見えている」になる (復帰時の再提示が飛ぶ)。
  4. overlay の事前準備の失敗が、従来の「overlay 無しで再生を続ける」から出力全体の停止に変わった。
  5. prime 中の cancel が正常終了でなくエラー扱い (fault のログ・init_error) になる。
- 設計担当の見立て: 同じ対象で、Sol と agy の指摘の重なりは 2 件だけで、残りは互いに相手が見落とした点だった。agy は
  「起動中に割り込む操作 (source 切り替え・seek・cancel・非表示)」と「変更前の失敗時の挙動との差」の列挙に強く、Sol は所有・解放順と
  command の扱いに強かった。agy の誤り (drop 順を問題なしとした) が 1 件ある。非同期・ライフサイクルの重い変更では、Sol の独立レビューに
  agy を足す価値がこの題材ではあった。費用は 5 時間枠の約 1 割と約 15 分。出力の長さの上限は守られない前提で受け取る。

## 13. 試行記録 (2026-12-07、冗長なコードの洗い出し: 複数ウィンドウ周り)

- 依頼: 利用者の「冗長なコードの改善が得意と聞いた。一番複雑な複数ウィンドウ周りで改善案を出せるか」を受けて、読み取り専用の調査と提案だけを頼んだ。
  対象は detached viewer の中心 9 ファイル (`detached_window_manager`・`presentation_transition`・`viewer_session`・`viewer_context_registry`・
  `detached_placement`・`detached_activation`・`detached_activation_gesture`・`viewport_retirement`・`detached_window_geometry`、約 2.8 万行) と、
  それを呼ぶ `app.rs`・`ui_fullscreen.rs` の該当箇所。detached-rework-plan §2 (憲法) に反する案・既存の挙動を削る案・テストを弱める案は除外させた。
- 設定: §3.4 の読み取り専用に、コマンドを全部拒否 (`command(*)`) を足した。neon-high、`--mode plan --sandbox`、master 310ef9a66 の作業ツリー。
- 費用: 513 秒、`total_tokens` 約 74 万 (入力 約 70 万・出力 約 4 万)、`cache_read_tokens` 約 346 万。拒否された操作なし。作業ツリーの変更なし。
  「Gemini Models」の 5 時間枠 100% → 71%、週の枠 82% → 74% (これまでの試行で最も重い。対象が大きいため)。
- 結果: 改善候補 10 件 (すべて「挙動の変化なし」の主張)、「複雑に見えるが必要なもの」5 件、全体の所感。原文は
  `C:\home\mimageviewer-research\agy-multiwindow-simplify-2026-12-07.md` (リポジトリ外)。
- 統括の照合 (コードで確かめたもの。実行時の観測なし):
  - 候補 5 の前半: `PresentationTransitionOwner::dispatch` が `TerminalClose` 系を先に処理して return し、`reduce_presentation_transition` の
    呼び出し元は dispatch だけなので、`reduce_abort_transition` の `TerminalClose` 系 2 分岐は到達しない。正しい。
  - 候補 4: `ids().into_iter().find(|id| detached_image_window_viewport_id(*id) == viewport_id)` の形が `detached_placement.rs`・
    `viewport_retirement.rs`・`app.rs` (capture_current_detached_viewport_registration) に重複している。正しい。
  - 候補 2: `DetachedActivationDispatch` が `command` と `activation` の 2 つの `Option` を持つ。正しい (両方 Some にならないことは未照合)。
  - 候補 8 の一部: `detached_window_state_for_show_label` が `label == "passive"` の文字列一致で分岐している。正しい。
  - そのほかの候補 (1・3・6・7・9・10) と行番号は未照合。
- 気づいた点: 1 回で 5 時間枠の約 3 割を使う。広い対象の洗い出しは、対象を 2〜3 ファイルずつに分けたほうが費用を読みやすい。
  採るかどうか・実装するかは利用者の判断待ち (v5.15.0 の公開後)。

## 14. 試行記録 (2026-12-07、続けて 2 件: AI アップスケールの次の一手・キー操作の重複)

- 利用者の依頼 (「トークンを使い切るまで調査を与えたい」) で、読み取り専用の調査を 1 件ずつ順に流した (同時には流していない)。設定は §13 と同じ。
- **AI アップスケールの次の一手**: 441 秒、`total_tokens` 約 60 万。5 時間枠 71% → 62%、週の枠 74% → 72%。原文は
  `C:\home\mimageviewer-research\agy-upscale-next-2026-12-07.md` (リポジトリ外)。
  - 候補 8 件。大半は [perf-candidates-2026-12-agy.md](perf-candidates-2026-12-agy.md) (12-06 の同種の調査) と重なるが、
    今回は [upscale-speed-926-plan.md](upscale-speed-926-plan.md) §12・§13 の計測値と結び付けて、推奨順を「表示の引っかかりは大きいテクスチャの
    UI スレッド外での作成・転送、1 枚の時間は CPU 側の変換・finalize・透過のアルファ処理・worker 入力のコピー」とした。
  - 統括の照合: `TILE_OVERLAP = 32` (`src/ai/upscale.rs`)、透過画像のアルファを推論の前に Lanczos3 で直列に縮尺していること、
    worker が入力の共有メモリを `to_vec()` で毎回複製していること (`src/ai/trt_worker_runtime.rs`) は正しい。
    一方、「`accum` 4 配列を単一スレッドで 0 初期化している」は弱い: `vec![0.0f32; n]` は 0 で確保する経路 (calloc 相当) を使うので、
    実際の書き込みは起きない見込み (未計測)。`vec![Color32::TRANSPARENT; n]` の方は要素ごとの書き込みになり得る。
- **キー操作の重複**: 624 秒動いたところで 5 時間枠を使い切り (`RESOURCE_EXHAUSTED`、429)、回答なしで終わった。`total_tokens` 約 93 万、
  `cache_read_tokens` 約 755 万。5 時間枠 62% → 0%、週の枠 72% → 55%。`app.rs`・`ui_fullscreen.rs` の検索で読む量が膨らんだと見られる。
  会話 ID は `14fc101f-e61b-4457-95a2-baaf6fe5b451`。続けるなら、枠が戻った後に `--conversation` で「これ以上読まずに結論を書いて」と頼む。
- **キー操作の重複の続き (2026-12-08、利用者の依頼「agyの5時間枠復活したので、前回の続きを進められますか？」)**: 同じ会話を `--conversation` で続け、
  「これ以上読まずに結論を、未読の範囲は列挙」と頼んだ。追加の読み取りなしで回答 (5 時間枠 100% → 95%、週の枠 56% → 55%、
  この回の `total_tokens` 約 134 万は会話全体の累計とみられる)。全文は [keymap-redundancy-candidates-2026-12-agy.md](keymap-redundancy-candidates-2026-12-agy.md)。
  - 不具合の候補 6 件・改善候補 8 件 (すべて挙動の変化なしと主張)・必要な複雑さ 4 件・未確認の範囲 (`app.rs` のキー処理本体、
    `ui_adjustment_panel.rs`、各ダイアログ等)。
  - 統括の照合 (12-08): 候補 2「`LaToolBucket` の消費側が無い」は**誤り** (`src/ui_adjustment_panel.rs` 13279 行で消費。agy 自身も未読の範囲として確信度を中にしていた)。
    候補 1「テキスト注釈の Delete / Backspace が keymap を通らず egui の `consume_key` だけ」は正しい (`src/ui_text.rs` 2340 行付近、兄弟の消しゴム・隠す・補正レイヤーは `KeyAction`)。
    候補 5「補正レイヤーの `?` 一覧に、割り当て変更できる Delete が固定の行として残る」も正しい (`src/ui_dialogs/context_shortcuts.rs` 262 行付近)。
    候補 3 (別ウィンドウの動画の Enter) は detached の凍結ルールに当たるので、着手するならプラン §2 に沿って扱う。ほかは未照合。
- **環境設定ダイアログの重複 (2026-12-08、上と同じ依頼の続き)**: 12-07 に用意して未実行だった依頼文を、出力 4,000 字・「読み切れなければ読んだ範囲で結論、未読を列挙」に変えて実行。
  435 秒、5 時間枠 95% → 85%、週の枠 55% → 52%、`total_tokens` 約 67 万。対象ファイルを閉じたので、本体コードは読み切った (テストは指示どおり未読)。
  全文は [preferences-redundancy-candidates-2026-12-agy.md](preferences-redundancy-candidates-2026-12-agy.md)。不具合の候補 5 件・改善候補 8 件・相談が要る案 2 件。
  統括の照合: 候補 1 (操作カスタマイズで変えたゲームパッドの有効・全画面のクリック動作が、開いたままの環境設定の OK で巻き戻る可能性) は、引き継ぎの一覧に 2 項目が無いことを確認。
  候補 4 (検索のジャンプ先のアンカーが 2 か所で重複) も確認。ほかは未照合。回答の冒頭に途中経過の行が 12 行混ざった (出力の形の指示に無い)。
- 学んだこと: 10 万行級の `app.rs`・`ui_fullscreen.rs` の呼び出し元まで含めると、1 件で 5 時間枠の 3〜6 割を使う。
  呼び出し元の検索を許す調査は、対象の行数で費用を見積もれない。範囲をファイル単位で閉じる (呼び出し元は統括が先に列挙して渡す) ほうがよい。

## 15. 試行記録 (2026-12-08 夜、第 3 の意見: §1.1022 タグ検索の索引と単一 worker)

- 利用者の依頼「agyの5時間枠が回復しています。続きのタスクがあれば依頼できますか？」。v5.16.0 に入る非同期の変更 (a3233c71f、本体の差分約 2,000 行) を、Sol の結果を伏せて頼んだ。
- 範囲をファイル単位で閉じた: 設計書・`search_service.rs`・`tag_view.rs`・`auto_tags.rs` の差分とその周辺、`app.rs` は差分の行の前後 40 行まで。呼び出し元の自由検索は禁じ、範囲外は「未読の範囲」として列挙させた。まれな失敗の回復は対象外と書いた。出力 3,000 字。
- 420 秒、`total_tokens` 約 15 万。5 時間枠 100% → 96%、週の枠 52% → 51%。§14 の 1 件 3〜6 割に比べて大幅に軽い。出力は上限内で、途中経過の行は混ざらなかった。
- 結果 (VERDICT: CHANGES): 指摘 5 件。統括の照合:
  - P2「共有 service と viewer context ごとの pending の非対称」は**誤り**。`tag_view_pending` は App に 1 つで swap の対象外 (agy 自身も確信度を中とし、未読の範囲に挙げていた)。
  - P2「インポートの待ちを取り消した後の再検索で古い worker を手放し、インポートし直しがそれを待たない」は**筋道が正しい**。ただし索引の組み立ては終了の合図を見るので、起きるのは中断点の無い区間にいるときだけ。
  - P3「AI タグ付けの commit 中の連続入力で索引を 2 回組み立てる」は設計どおり。
  - P3「異常終了の後に自動で作り直す (設計書は作り直さないと書く)」と P3「`IndexedAutoItem::words` が書くだけ」は**正しい**。
  - 事実だった 3 件はどれも Sol のレビューに無く、agy だけの発見。利用者の判断で v5.16.0 の後に直す ([next-release-backlog.md](next-release-backlog.md) §1.1026)。
- 学んだこと: 範囲を閉じた第 3 の意見は、5 時間枠 4% で Sol に無い事実を 3 件出した。未読の範囲に依存する指摘は確信度が下がり、誤りもそこから出た。範囲を閉じるときは、所有の前提 (例: その状態がウィンドウごとか App に 1 つか) を依頼文に書いておくと誤りを防げる。

## 16. 試行記録 (2026-12-09 夜、第 3 の意見: §1.1020 AI 着色の見開きの着色順 abf0a1bfd)

- 依頼: 利用者の「着色の第 3 の意見」。Sol (xhigh) の結果は伏せた。範囲は差分 8 ファイル + 定義用に `src/final_composite.rs` 1 本。neon-high、`--mode plan --sandbox`、読み取り専用の設定、colorize の worktree (G:) で `git show` / `git diff` だけで読ませた。
- 費用: 約 12 分。5 時間枠 4%、週の枠 1%。出力は約 4,000 字 (上限 2,500 字の指定を超えた)。
- 結果: VERDICT: REVISE。P1 1 件・P2 3 件・P3 1 件。着色の担当 (colorize-1020) がコードで確かめ、**5 件とも事実**。false positive は無し。
- Sol との突き合わせ (担当の報告): Sol と同じ 1 件 (pages の並びだけで同じ表示単位と判定し、本の切り替えで古い世代を使い回す)。一部同じ 2 件 (P1: Sol は連結読みの 1 例だけを挙げ、「Display→Display で値を保つ」という一般の原因として挙げたのは agy だけ。テスト: 描画後に手で同期する 1 本は Sol も指摘、ほかの 3 本は agy だけ)。agy だけ 3 件 (単ページの昇格が rank 1 を先に起こす、連結読みの段の高さ差、修正前でも通るテスト)。Sol だけ 0 件。
- 学んだこと: 「表示が変わる操作の途中に割り込むもの」を観点として列挙して渡すと、操作ごとの具体例 (単ページ→見開き、1 ページずらし、連結読みのスクロール、構成確定前のフォールバック、別 context) を一般の原因に結びつけて出した。§12・§15 と同じく、非同期の順序の変更では Sol に agy を足す価値がある。修正前に落ちるかのテストの検査も、今回は agy の方が細かかった。

## 17. 試行記録 (2026-12-09 夜、性能のアイデア出し: §1.1034 タグビューの索引の組み立て)

- 依頼: 利用者の「1034 のさらなる高速化アイディア」。範囲は設計書 (3d9a0ce0a)・`src/auto_tags.rs`・`src/tag_view/search_service.rs` の 3 本。提案だけ。neon-high、`--mode plan --sandbox`、読み取り専用の設定、tag-index の worktree (G:) で `git show` で読ませた。
- 結果 (tag-index-1034 の担当がコードと DB で照合、044f8f608 に反映):
  - 事実で段 A に取り込み: 1-1 (term_id の連番を使った直接引きの表、辞書による非表示を語ごとに 1 回。ただし区分のしきい値の前計算はハッシュを含まないので採らない)、1-2 (4 列だけの専用の読み取りと BLOB の借用。読む列数は 15 列中 11 列が不要で、agy の「11 列取得」は数え違い。498 MB・664 MB の見積もりは正しい)、1-4 (外した語の表が空なら照会しない、キーを 1 本の文字列に。CSR は効果が小さく採らない)、計測の抜け (冷えた/温まった状態、区間の内訳、EXPLAIN、検索の段ごとの時間、SQLite のページキャッシュ) はすべて正しい。
  - 一部誤り: 1-3 (`ORDER BY item_key` がランダムな引きか外部の並べ替えを起こす) は過大。EXPLAIN は索引の SCAN で、キー順と rowid 順もほぼ揃っていた。
  - 誤り: 2-2 (タグビューを開いた時点で組み立てを始める) は今の動作そのもの。空の検索語でも開いた時点で人気の表のために索引を組み立てている (`execute_tag_view` の経路)。agy は範囲外の呼び出し元を読んでいないため見落とした。2-1 (手のタグの結果を先に返す) は状態が増えるので採らない。
- 費用: 5 時間枠・週の枠とも数 % (正確な値は未記録)。出力は約 4,500 字 (上限 2,500 字の指定を超えた)。
- 学んだこと: 範囲を閉じたアイデア出しは、コードの行に紐づいた具体的な案 (前計算・列の削減・複写の削減) を出し、その多くが事実だった。範囲の外の呼び出し元に依存する案 (2-2) は、今の動作の取り違えになりやすい。§15 と同じく、範囲外に依存する主張は確信度を下げて読む。

## 18. 試行記録 (2026-12-09 深夜、最適化の 1 段目: テスト 1 件ごとの起動の固定費)

- 依頼: 利用者の決定 (12-05) どおり、統括側の計測 (`docs/test-speed-report.md` の 2026-12-09 の節、ブランチ `claude/test-startup-cost` 0e2e5b6bf) を添え、`docs/agy-requests/test-startup-cost.md` の依頼文をそのまま渡した。コマンドは全部拒否 (`command(*)`)、提案だけ。
- 費用: 5 時間枠 3% (94→91%)、週の枠は 48% のまま。出力は約 4,500 字 (上限 2,500 字の指定を超えた)。
- 案: 1 位 = `eframe` の `glow` と `wgpu` の `gles` を外して `opengl32.dll` を import から除く (製品は `wgpu_backend_policy.rs` で DX12/Vulkan だけを使い GL を使わない、と根拠付き。直す所は `App::on_exit` の `_gl` 引数)。2 位 = `build.rs` が既に判別しているプロファイル名を使い、`debug` のときだけ `cargo:rustc-link-arg=/DELAYLOAD:` で FFmpeg 6 本ほかを遅延読み込みにする (lib の単体テストに効き、release と dev-runtime は変えない。統括の計測で残っていた「lib の単体テストにだけ付ける方法が無い」への答え)。`TerminateProcess` は対症療法として不採用。
- 統括の確認 (一部): 製品のコードに `eframe::glow` の参照は無く、`glow` は Cargo.toml の feature 指定だけ。案の真偽の残り (`cargo tree -e features` での `gles` の有効化元、データ import の有無) は実装の前に確かめる。
- 学んだこと: 計測済みの数字と制約 (試して駄目だった方法) を添えると、制約の抜け道 (プロファイル名での分岐) を出してきた。
