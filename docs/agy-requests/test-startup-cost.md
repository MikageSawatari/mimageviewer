# agy への依頼: テスト 1 件ごとの起動の固定費 (1 段目: 提案だけ)

2026-12-09 作成。計測は [test-speed-report.md の「テスト 1 件ごとの起動の固定費（2026-12-09）」](../test-speed-report.md)。
呼び出しは統括が行う。この文書の「依頼文」の節から下を、そのまま agy に渡す。

## 統括向けメモ (agy には渡さない)

- 呼び方は [agy-cli-usage.md §3.4](../agy-cli-usage.md) のとおり。`gemini-4-neon-high`、`--mode plan --sandbox`、
  `scripts/agy/readonly-settings.json` に git-common-dir の読み取りと、コマンドを全部拒否する `command(*)` を足す (§13 と同じ形)。
  `--print-timeout 900s`、stdin は閉じる。
- 作業ツリーは計測の節が入っているブランチ `claude/test-startup-cost` (`G:\home\mimageviewer-teststartup`)。
  master に入った後なら master の作業ツリーでよい。
- 前後に `agy usage` を記録する。範囲はファイル単位で閉じてあり、`src/app.rs` は 1 か所の前後だけなので、
  §15 (5 時間枠 4%) に近い費用を見込む。
- 指摘は、統括がコードと計測で真偽を確かめてから扱う。製品の挙動が変わる案 (製品の exe の DLL の読み込み方、
  GL の backend を外すこと) は、採る前に利用者へ相談する (CLAUDE.md「通常の使い方が不便になる変更は、着手前に利用者へ相談する」)。

## 依頼文

あなたは mImageViewer (mIV、Windows 専用の Rust 製画像ビューア) の開発の補助として、テストの実行時間の
最適化案を出す。**今回は 1 段目で、提案だけを書く。ファイルを変更しない。実装しない。**

### 守ること

- 読み取り専用。ファイルを書かない。シェルのコマンドは使えない (cargo・git・dumpbin を含め、すべて拒否される)。
  ファイルの読み取りと検索の道具だけで調べる。パイプも使わない。
- 読む範囲は下の「読んでよいファイル」に閉じる。呼び出し元を探してリポジトリ全体を検索しない。範囲の外が
  気になったら読まずに「未読の範囲」として挙げる。
- 製品の exe (`mimageviewer-core.exe`、`mimageviewer.exe`) やテストを起動しない。
- 空きメモリなどの実行時の状態で挙動を変える案は出さない (挙動は設定とビルドで決まるようにする方針)。
- 推測と、コードで確かめたことを分けて書く。コードで確かめたことには `path:line` を付ける。

### 背景と計測結果 (統括が計測済み)

本体 lib テストは cargo-nextest で 1 件ずつ別プロセスに分けて流している (約 2.4 万件、12 並列、全件で約 17〜18 分、
nextest の部分は 1,065 秒)。どのテストにも付く「起動の固定費」を、既存のテスト実行体 (約 900MB、debug の test profile)
で計測した。詳細は `docs/test-speed-report.md` の「テスト 1 件ごとの起動の固定費（2026-12-09）」の節にある (この節だけ読めばよい)。要点:

1. 中身が空のテスト 1 件の起動〜終了は、直列で中央値 84ms、12 並列で 121ms。lib 全件の junit では同じテストが 0.137 秒。
   最小の exe は 8ms、libtest だけで 2.44 万件のテストを持つ exe は 11ms、900MB の実行体の写像は約 1.5ms なので、
   テストの中身・libtest・実行体の大きさはほぼ効いていない。読み取り I/O は 0。
2. **最大の要因: `opengl32.dll` を読み込んでいるだけで、プロセスの終了に約 51ms かかる** (直列。12 並列でも約 43ms)。
   終了を `TerminateProcess` で飛ばすと消える。ばらつきが小さく (53.06〜58.64ms)、決まった長さの待ちに見える。
   テスト実行体は `opengl32.dll` から `wgl*` の 5 関数を通常の import で取り込んでいる。Cargo.lock 上は
   `wgpu-hal` → `glow`・`glutin_wgl_sys` と、`eframe` → `glutin` → `glutin_wgl_sys` の 2 経路。
   本体の `Cargo.toml` は `wgpu = "30"` (既定 feature に `gles` がある) と `eframe` の `glow` feature を有効にしている。
   製品の release の exe も同じく `opengl32.dll` を通常の import で持つ (`dumpbin` で確認)。
3. **2 番目: 起動時の DLL の読み込みで約 24ms。** delay load の DLL は 1 本も無い。FFmpeg 6 本 (`avutil-59` など) の
   読み込みが合計約 19ms、システム DLL は 1 本 0.5〜1.6ms (`dcomp`・`dxgi`・`d3d11`・`d3d12`・`d3dcompiler_47`・
   `comctl32`・`comdlg32`・`pdh`・`setupapi`・`userenv`・`propsys`・`uxtheme`・`dwmapi` など)。このうち
   `dxgi`・`d3d12`・`d3d11`・`dcomp`・`d3dcompiler_47`・`comdlg32`・`userenv`・`PSAPI` は 1 関数しか使っていない。
4. 全件への影響の見積もり (推定): `opengl32` の終了で 12 並列の全件の約 90 秒 (約 8%)。起動時の DLL を全部
   無くせた場合の上限が約 50 秒。
5. 遅延読み込みについて統括が小さな exe で確かめたこと:
   - リンカは `rust-lld` (`.cargo/config.toml`)。`-C link-arg=/DELAYLOAD:x.dll` と `delayimp.lib` で、import library
     経由の `#[link]` と `raw-dylib` の両方で delay load の表が作られ、呼び出しも解決した。過去の失敗の記録
     (`src/video/ffmpeg_loader.rs` 冒頭、`build.rs` の注釈) は link.exe 時代のもの。
   - `cargo:rustc-link-arg-tests` は統合テスト (`tests/`) の実行体にだけ効き、**lib の単体テスト実行体には効かない**。
   - `#[cfg(test)]` の static を `.drectve` 節に置いて `/DELAYLOAD` を渡す方法は、`rust-lld` が拒否する
     (`/DELAYLOAD: is not allowed in .drectve`)。
   - つまり「lib の単体テスト実行体にだけ」遅延読み込みを付ける方法は、まだ見つかっていない。
     `cargo:rustc-link-arg` (全 target) にすると、製品の exe の読み込み方も変わる。

### 読んでよいファイル

- `docs/test-speed-report.md` の上の節だけ
- `Cargo.toml` (依存の feature、`[dev-dependencies]`、`[profile.*]`)、`.cargo/config.toml`、`build.rs`
- `vendor/eframe/Cargo.toml`、`vendor/eframe/src/epi.rs` (`Renderer` の既定値)、`vendor/egui-wgpu/Cargo.toml`
- `src/wgpu_backend_policy.rs`、`src/lib.rs` の `let options = eframe::NativeOptions {` の前後 30 行
  (2026-12-09 の master で 2114 行)、`src/app.rs` の `fn on_exit` の前後 15 行 (同 109408 行。`eframe::glow::Context` を
  引数に取る箇所。`src/app.rs` は 10 万行を超えるので、この範囲の外は読まない)
- `src/video/ffmpeg_loader.rs`
- 実行の仕組みを知るためだけに: `.config/nextest.toml`、`scripts/test-lib-full.ps1`、`scripts/test-tools-common.ps1` の
  `Invoke-MivNextest`

### 答えてほしいこと

1. **`opengl32.dll` の終了の待ちを、テストのプロセスから無くす案。** 少なくとも次を比べる:
   (a) `opengl32.dll` を import table から外す (`eframe` の `glow` feature と `wgpu` の `gles` を外すなど)。
   コンパイルが通らなくなる箇所、製品の描画の経路への影響 (GL の backend を製品が使っているか)、
   feature の統合 (ほかの依存が `wgpu` の既定 feature を有効にしていないか。Cargo.lock には feature が無いので、
   確かめ方を書く) を挙げる。
   (b) `opengl32.dll` を遅延読み込みにする。上の 5. の制約の中で、どの target に付けられるか。
   (c) ほかの方法があれば。
2. **起動時の DLL の読み込みを減らす案。** 遅延読み込みにしてよい DLL と、してはいけない DLL
   (データの import、`kernel32`・`ntdll`・`api-ms-win-*`・`bcryptprimitives` など std や allocator が
   起動直後に使うもの) を分ける。FFmpeg を遅延読み込みにした場合に、`src/video/ffmpeg_loader.rs` が前提に
   している「DLL が無ければ exe の読み込み自体が失敗する」が崩れる点の扱いも書く。
3. 各案について: 見込める短縮 (上の数値から)、変えるファイル、守るべき不変条件、製品の挙動が変わるか
   (変わるなら利用者への相談が要る)、効果の確かめ方 (統括が `dumpbin /dependents` と、今回と同じ計測で比べる前提)。

### 出力の形

- 日本語で **2,500 字程度**。途中経過は書かず、最終回答だけ。
- 案ごとに: 推奨順位、内容、見込み、変えるファイル、リスク、確かめ方、確信度 (高・中・低)。
- 最後に「未読の範囲」(読まなかったが結論に関わりそうなもの) を列挙する。
