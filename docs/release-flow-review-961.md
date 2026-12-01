# リリースの手順の無駄と二重の確認の見直し (§1.961)

- 状態: 設計 (2026-12-02)。設計担当 ClaudeCode Opus 5.5。独立レビューは Codex GPT-6.1 Sol / xhigh (別の会話)。
- 目的: v5.10.1 の公開作業 (2026-12-01) で見えた、無駄な作業・二重の確認・環境によって失敗する点を数え上げ、
  (a) v5.11.0 (12-03 の夜に配布ビルド) の前に入れても安全なもの と (b) v5.12.0 以降に回すもの に分ける。
- 製品の変更ではない。配布ビルド (`build-dist.ps1`) の動き、署名、同梱物、全体テストの範囲は (a) では変えない。
- 確認を減らす案は、守っていたものが別の段で守られていることを示せるものだけにする。
  示せないものは減らさず、(b) に「そのために要る仕組み」として回す。

## 1. 数え上げ

出どころ: §1.961 の統括の記録、`docs/release-verification-records.md` の v5.10.1 の節、
`.git/hooks/pre-push` (リポジトリの外にだけある)、`scripts/build-dist.ps1`・`test-full.ps1`・`test-lib-full.ps1`、
`C:\Users\mikag\AppData\Local\miv-locks\run-heavy.ps1`、`crates/launcher/build.rs`。

### R1. push の前の検査が、push する中身ではなく作業場所を検査する

- 事実 (コード): `.git/hooks/pre-push` は、git が標準入力で渡す ref の一覧を読まず (cargo には `</dev/null` を渡して
  git-lfs へ残している)、`git push` を実行した作業場所で `cargo fmt --all --check`・`cargo clippy --all-targets`・
  `cargo check --bin mimageviewer-core --features portable` を流す。push する commit がその作業場所の HEAD と違っても気づかない。
- v5.10.1: タグ `v5.10.1` (`af1692a72`、ブランチの worktree) を本体の作業場所 (master) から push しようとし、master を検査した。
  裏で master の全件テストが動いていて、同じ `target` の取り合いで長くかかった。最後は利用者の了承で `PUSH_SKIP_CHECKS=1`。
- 守っていたもの (hook の冒頭のコメントと経緯): 整形の崩れ (CI の `cargo fmt --all --check` と同じもの)、clippy の deny 級の lint、
  `portable` feature の cfg 分岐がコンパイルできること (`docs/portable-build-plan.md`。普段のビルドでは通らないため)。
- 問題は「二重」より先に、**別の中身を検査して成功と言う**こと。push する commit が作業場所と違えば、検査は何も守っていない。

### R2. 本体のフォルダの中の worktree (`.claude\worktrees\`) で `cargo fmt --all` が必ず失敗する

- 事実 (このセッションで実行): `cargo fmt --all --check` が
  `current package believes it's in a workspace when it's not: current: ...\.claude\worktrees\<名前>\crates\unrar-patched\Cargo.toml / workspace: C:\home\mimageviewer\Cargo.toml` で止まる。
  `cargo fmt --check` (`--all` なし、pre-commit が使う形) は通る。
- 原因 (cargo の workspace の探し方): `crates/unrar-patched` は worktree の `Cargo.toml` の `exclude` にあるので、cargo はさらに上の
  フォルダを探し、本体の `C:\home\mimageviewer\Cargo.toml` を見つける。そちらの `members` にも `exclude` にも入っていないので失敗する。
  `--all` は path 依存も整形するので `unrar-patched` の `cargo metadata` が走り、ここで止まる。
  `vendor/*` は `[patch]` 経由で `--all` の対象にならないか、自前の `[workspace]` を持つ (`vendor/egui` など 5 つ) ので起きない。
- 影響: push の前の検査 (R1) がこの worktree からは必ず落ちる。リリースの手順 Phase 2 6.5 の「手元で `cargo fmt --all --check`」も
  この worktree では流せない。v5.10.1 では、ビルドの入力 `2eba61b19` の後に `tests/test_tile_blend.rs` の整形の崩れが見つかり、
  整形だけのコミット `af1692a72` を足してからタグを付けた (タグとビルドの入力が 1 ファイルずれた)。

### R3. 新しい worktree では、配布ビルドの前に release のビルドがもう 1 回要る

- 事実 (コード): `crates/launcher/build.rs` は、どの profile でも `target/release/` の 6 本 (core・remote・EPUB worker・MCP・
  音楽ビデオエディタ・browser host) を `include_bytes!` の元にし、無ければ止まる。`test-full.ps1` は `--workspace` で launcher を含むので、
  6 本が無いとテストが 1 件も走らない。`build-dist.ps1` は test-full を `cargo clean` の前に流し、その後で 6 本と launcher を作り直す。
- v5.10.1: 新しい worktree で先に `build-release.ps1 -SkipVst3Bridge` (20:09〜20:31) を流した。
- 無駄の大きさ: 依存の crate の release ビルドは、どちらにしても 1 回要る (先に作れば build-dist の分が速くなる) ので無駄ではない。
  無駄は、mIV 自身の package の release のコンパイル 1 回分と、`build-release.ps1` が行う VST3 の確認・VLM worker の確認・launcher・
  mIV Sound の staging。
- launcher のテストは内包する exe の中身を見ない (内包物は前回の release の残りでもテストは同じ)。内包物の新しさは、
  build-dist の clean と作り直しが守っている (`docs/release-operations.md` §2.1)。

### R4. test-script 版の lib 全件と、build-dist の全体テストの重なり

- 事実: build-dist の全体テストは既定の feature。test-script 版の lib 全件 (`test-lib-full.ps1 -Features test-script`) は別に流す
  (release-checklist 9.8)。test-script は `eframe` の待ちの証跡の hook を入れ、本体 lib の既定のテストも test-script の構成で流れ直す。
  v5.10.1 では合計で約 1 時間。
- 守っていたもの: test-script の構成でだけ落ちるテスト (§1.392、2026-10 に 2 件が気づかれずに落ちていた)。
  既定の構成のテストは、出荷するバイナリの構成なので外せない。
- 減らすには、test-script の構成で「既定の構成と違う結果になり得るテスト」を機械的に選ぶ仕組みが要る。今は無い。

### R5. run-heavy で流したテストが成功しても、終了の表示が `exit=1` になる

- 事実 (このセッションで、run-heavy の該当部分と同じ形の小さなスクリプトで確かめた):
  `-Command` の文字列の中に `exit` があると、`& ([scriptblock]::Create($Command))` の中の `exit` が run-heavy 自体を終わらせる。
  `$code` は代入されないまま `finally` が走り、`[run-heavy] end ... exit=1` (初期値) と表示する。**プロセスの終了コードは
  コマンドの `exit` の値** (成功なら 0) で、表示だけが食い違う。
- もう 1 つの形: コマンドの中で `$ErrorActionPreference = 'Stop'` にして native のコマンドの stderr を `2>&1` で受けると、
  stderr の行が例外になり、`catch` で本当に 1 になる。
- v5.10.1 の白黒漫画モデルのテストがどちらだったかは、コマンドの文字列が残っていないので**未確認**。

### R6. viewer context の監査が 3 回流れる

- 事実 (コード): release-checklist Phase 2 6.5 は、手元で `cargo test --locked -p viewer_context_audit` と
  `cargo run --locked -p viewer_context_audit` を流すよう書いている。`test-lib-full.ps1` と `test-full.ps1` も、テストの前に
  `Invoke-MivViewerContextAudit` (`scripts/test-tools-common.ps1`) で同じ 2 つを同じ引数で流し、失敗なら非ゼロで止まる。
- 経緯: v5.6.0 は公開後の CI で、v5.9.0 は公開前の手元の実行で、監査の許可リストの漏れが見つかった。CI は main への push でしか
  流れないので、公開前に手元で流す、というのが 6.5 の趣旨。

### R7. タグと main を別々に push すると、push の前の検査が 2 回流れる

- 事実 (git): pre-push は 1 回の `git push` に 1 回走る。`git push origin vX.Y.Z` と `git push origin master:main` を分けると、
  同じ中身を 2 回検査する。1 回の `git push origin vX.Y.Z master:main` にまとめれば 1 回で済む。

### R8. パッチ版での省略の基準が手順書に無い

- 事実: v5.10.1 では、依存物の確認 (Phase 2 の 6.3・7〜11) と ReleaseChecks (9.6・9.7) を、記録に理由を書いて省いた
  (依存物は v5.10.0 と同じ、ReleaseChecks は利用者の判断)。手順書には省略の基準が無く、毎回その場で判断している。

### R9. 公開日の修正とタグの付け直し

- 事実: v5.10.1 は公開が当日の深夜になり、配布ビルドの後で CHANGELOG・製品ページ・changelog.html の日付を直した (`887b1e13c`)。
  MCP adapter は manual を内包する (`crates/mcp-server/build.rs`) ので、出荷した MCP の内包の changelog.html の日付と
  タグの中身が 1 行ずれる。表示への影響は日付 1 か所。
- 日付の決まり (「GitHub のタグの公開日」) は利用者が決めたもので、変えるかは利用者の判断。

### R10. hook の雛形がリポジトリに無い

- 事実: `pre-push` はリポジトリの外 (`C:\home\mimageviewer\.git\hooks\`、`core.hooksPath` がここを指す) にだけあり、
  変更の記録もレビューも無い。`pre-commit` は `docs/git-workflow.md` に再作成用の heredoc がある。

### R11. push の前の検査は run-heavy を通らない

- 事実: hook の cargo は、run-heavy の枠の外で走る。リリースの時期は全件テストと重なりやすく、R1 の取り合いの一因。

## 2. (a) v5.11.0 の配布ビルドの前に入れる

どれも配布ビルドの動き・署名・同梱物・全体テストの範囲を変えない。

### A1. `unrar-patched` に空の `[workspace]` を足す (R2)

- `crates/unrar-patched/Cargo.toml` の末尾に空の `[workspace]` を足し、`PATCHES.md` に理由を書く。
  `vendor/egui` などと同じ扱い。cargo は path 依存の `[workspace]` を、依存として使うときは見ない。
- 外側の `Cargo.toml` の `exclude` に `.claude` を足す案もあるが、効くのは本体の作業場所の `Cargo.toml` が新しくなってから。
  crate の側に書けば、その commit を持つどの worktree でも効く。
- 変わらないこと: `Cargo.lock` (変わらないことを確かめる)、ビルドされる `unrar` の中身 (manifest の変更で `unrar` が 1 回
  再コンパイルされるだけ)。配布ビルドは clean してから作るので、影響は再コンパイルの時間だけ。
- 確認: この worktree で `cargo fmt --all --check` が通る。`cargo metadata --format-version 1 --no-deps` の `workspace_members` が
  変わらない。`cargo check -p mimageviewer` が通る。

### A2. pre-push を「push する中身を検査する」形にし、雛形をリポジトリに置く (R1・R10)

- 雛形を `scripts/git-hooks/pre-push` に置く。`.gitattributes` で `text eol=lf` にする (sh は CRLF で動かない)。
  配る手段として `scripts/install-git-hooks.ps1` (ASCII のみ) を足す。`git rev-parse --git-path hooks` (`core.hooksPath` を反映する) へ
  写し、中身が違う既存の hook は `pre-push.bak-<日時>` に残す。worktree は hooks を共有するので、**入れた時点で全セッションに効く**。
  入れるのは統括が master へ取り込んだ後 (時期は統括が決める)。
- 新しい hook の判定 (標準入力の ref の一覧を読み、あとで git-lfs にそのまま渡す):
  1. 消す ref (local の sha が 0) と、commit を指さない ref (木や blob を指すタグ) は数えない。数える ref が無ければ cargo の検査を省く
     (検査する Rust の中身が無い)。
  2. 数える ref の commit の木 (`<sha>^{tree}`) がすべて、作業場所の `HEAD^{tree}` と同じなら、今までどおり 3 つの検査を流す。
     作業場所の未コミットの変更は今までどおり検査に含まれる (今の挙動を変えない)。
  3. 1 つでも違えば、**検査せずに止める** (exit 1)。何が違うか (ref・commit・HEAD) と、次の手を出す:
     その commit を checkout した作業場所から push する (A1 で `.claude\worktrees\` からも通る)、
     または中身が検査済みなら `PUSH_SKIP_CHECKS=1` で省く。
- 守るもの: 3 つの検査の中身は変えない。変わるのは「別の中身を検査して成功と言う」場合を止めることだけ。
  今まで通っていた push のうち止まるのは、作業場所の HEAD と違う commit を push する場合 (例: 機能のブランチの worktree から
  `master:main` を push する) だけで、その場合の今の検査は push する中身を守っていなかった。
- `PUSH_SKIP_CHECKS=1` の扱いは今のまま (cargo の検査だけを省き、git-lfs は必ず走る)。
- 検査: `scripts/test-git-hooks.ps1` を足す。一時の git リポジトリに雛形を入れ、`PATH` の先頭に偽の `cargo` と `git-lfs`
  (呼ばれた引数と標準入力を記録する sh) を置いて、次を確かめる。HEAD の push → 3 つが流れる / 別の commit のタグ → 止まり cargo は
  呼ばれない / 同じ木の別 commit (例: タグ) → 流れる / 消すだけ → cargo を呼ばない / `PUSH_SKIP_CHECKS=1` → cargo を呼ばない /
  どの場合も git-lfs に同じ ref の一覧が渡る / fmt が失敗すれば止まり後の検査を呼ばない。install のスクリプトの写し先と
  `.bak` の残し方も一時のフォルダで確かめる。`scripts/test-test-tools.ps1` と同じく非対話・製品を起動しない。

### A3. 手順書に書くこと (R3・R6・R7・R8・R5)

`docs/release-checklist.md` と `docs/release-operations.md` に足す。手順の順番と必須の段は変えない。

- **新しい worktree で配布ビルドするとき (R3)**: 全体テストに要るのは `target\release` の 6 本だけ。`build-release.ps1` ではなく
  `docs/development-build-and-test.md` の「リリースゲート」の 6 つの `cargo build --release` を run-heavy で流す
  (VST3 の確認・VLM worker・launcher・mIV Sound の staging を省ける)。依存の crate の release ビルドは build-dist でも使うので無駄にならない。
  mIV の package のコンパイルが 2 回になるのは (b) の B1 まで残る。6 本はテストのコンパイルにだけ使われ、配布物は build-dist の
  clean の後に作り直される (§2.1 の守りは変わらない)。
- **監査の重なり (R6)**: Phase 2 6.5 の viewer context 監査は、9.8 の `test-lib-full.ps1 -Features test-script` が最初に同じ 2 つを
  流して止まるので、9.8 を流す版では 6.5 は `cargo fmt --all --check` だけでよい。9.8 を流さない版はない (毎リリース必須) ので、
  監査が抜けることはない。`gh run list` による CI の確認は残す。
- **push は 1 回にまとめる (R7)**: タグと main を同じ commit に進めるときは `git push origin vX.Y.Z master:main` を 1 回で。
  push する commit を checkout した作業場所から流す (A2)。
- **整形は配布ビルドの前に (R2 の v5.10.1 の事例)**: Phase 2 6.5 の `cargo fmt --all --check` を、配布ビルドの入力の作業場所で
  流す (A1 で `.claude\worktrees\` でも通る)。タグとビルドの入力がずれる原因を 1 つ減らす。
- **パッチ版の省略の基準 (R8)**: 前の版のタグから切ったブランチで、修正だけを入れる版。次のときだけ省ける。省いたら理由を記録に書く。
  - 依存物の確認 (6.3・7〜11・9.5) — `git diff --quiet v<前版> <入力> -- Cargo.lock rust-toolchain.toml .cargo` が成功し、
    `vendor/` をその版のビルドから入れ替えていないとき。前の版の確認がそのまま有効 (依存を上げない版なので、上げるかの判断も要らない)。
  - VirusTotal (12.6) — 今の決まり (中身が変わったときだけ) のまま。
  - ReleaseChecks (9.6・9.7) — 省けるのは利用者が決めたときだけ (今の決まりのまま。基準は作らない)。
  - 省けないもの: Phase 0 の承認、Phase 1 の版番号・更新履歴・既知の問題・サイトマップ、panic.log の棚卸し (6.4)、
    9.8 の 2 つのテスト、build-dist、署名の確認、Phase 4〜6。
- **run-heavy のコマンドの書き方 (R5)**: `-Command` の中で `exit` を使わない (run-heavy の終了の表示が `exit=1` のままになる。
  プロセスの終了コードは正しい)。終了コードは最後の native のコマンドの `$LASTEXITCODE` で返す。`$ErrorActionPreference='Stop'` と
  native の `2>&1` を組み合わせない。

## 3. (b) v5.12.0 以降に回す

- **B1 (R3)**: launcher の `build.rs` で、release 以外の profile (テスト) は 6 本が無ければ空の内包物でコンパイルできるようにし、
  新しい worktree の事前の release ビルドを無くす。release の profile は今どおり 6 本を必須にする。launcher のテストが内包物の中身を
  見ないことを確かめてから。配布する launcher の build に触れるので、12-03 の前には入れない。
  (別案: test-full で launcher を `--exclude` し、build-dist の build-release の後で launcher だけテストする。全体テストの順と範囲が変わるので統括への相談が要る。)
- **B2 (R4)**: test-script 版の lib 全件を、test-script の構成で結果が変わり得るテスト (feature で切り替わる module・eframe の hook を
  通る App のテスト) に絞る。§1.392 で落ちた 2 件が絞った範囲に入ることを確かめる仕組みが先に要る。範囲を減らすので利用者の判断も要る。
- **B3 (R1 の続き)**: build-dist が成功の記録 (入力の木の hash・portable の実ビルドの成功) を残し、pre-push は同じ木の記録があれば
  `cargo check --features portable` を省く。今は hook が「その木で portable を実際にビルドした」ことを知る手段が無いので、(a) では省かない。
- **B4 (R11)**: pre-push の cargo を run-heavy の枠で流す (run-heavy は利用者の PC の固有の場所にあるので、あるときだけ使う)。
- **B5 (R5)**: run-heavy の表示を直す (`$code` の初期値を「未確定」にし、コマンドが `exit` で抜けたら「exit は command の終了コード」と
  表示する)。run-heavy は全セッションが使うので、変えるのは統括と時期を合わせて最後に。
- **B6 (R9)**: 公開日をいつ決めるか (配布ビルドの前に公開予定日で確定し、日付をまたいでも直さない、など)。利用者の判断。

## 4. 検討したが採らなかったもの

- タグだけの push では検査を全部省く: clippy の deny 級の lint は、タグの中身についてほかのどの段も見ていない
  (CI は fmt と監査だけ、build-dist は clippy を流さない)。省くと守りが消える。
- タグの中身を一時の worktree に出して検査する: cargo のキャッシュが無い場所で clippy と check を流すことになり、今より遅い。
  A2 の「その commit を checkout した作業場所から push する」で足りる。
- 監査 (R6) を 9.8 の側から外す: 9.8 の 2 つのスクリプトは、開発中にも単独で使う。外すと単独で使うときの守りが消える。

## 5. 状態の組み合わせ・まれな失敗

- hook の判定は「数える ref の木がすべて HEAD の木と同じか」の 1 つだけ。部分的に流す・ref ごとに流す、は作らない。
- まれな失敗 (一時のファイルが作れない、git の問い合わせが失敗する) は既定の割り切り: 検査できない理由を出して止める (exit 1)。
  利用者は `PUSH_SKIP_CHECKS=1` で進められる。
