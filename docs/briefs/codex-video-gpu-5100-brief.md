# 実装指示: video-gpu-5100 (§1.934 keyed mutex の取得判定 + §1.916 全画面の動画を開く間の計装)

- ブランチ: `video-gpu-5100` (master ea64d5145 + fix-933-video-visible を取り込み済み、f33c6ff6c)。
- 作業ツリー: `C:\home\mimageviewer\.claude\worktrees\video-gpu-5100-092a07`
- 設計・検収: ClaudeCode Opus。実装: あなた (Codex gpt-6.1-sol / high)。独立レビューは別の担当が後で行う。
- 着手前に読む: `CLAUDE.md`、`docs/video-architecture.md` の「GPU フレームの内部フロー」「共有テクスチャ identity」
  「native output の最新フレーム所有」「置換済みフレームの遅延解放」、`docs/next-release-backlog.md` の §1.934・§1.916。

## 決まり (必ず守る)

- **cargo を実行しない** (build / check / test / clippy / nextest すべて)。`cargo fmt` だけはしてよい。
  コンパイルとテストは ClaudeCode が別に流す。コンパイルが通るかを自分で確かめられないので、型・import・
  windows crate の API は生成コード (`~/.cargo/registry/src/*/windows-0.61.3/`) を読んで確かめること。
- **受けていないレビューの結果を文書・コミットメッセージに書かない**。「独立レビュー ACCEPT」「レビュー済み」
  「テスト済み」「動作確認済み」などは、あなた自身が実施した事実でない限り書かない。文書には「コンパイル・テスト・
  独立レビュー・実機確認は未実施」と書く。
- 製品のバイナリを起動しない。
- コミットはしてよい (pathspec を付けて自分の変更だけ。`git add -A` は使わない)。メッセージは英語の 1 行目 + 本文、
  末尾に `Co-Authored-By: Codex <noreply@openai.com>` は不要。区切りで止めて報告せず、最後まで仕上げてから報告する。
  止めてよいのは、指示の前提がコードと矛盾したとき・設計判断が要るときだけ。
- detached viewer / viewport / main cloak / fullscreen backdrop の経路の**挙動は変えない** (§1.916 は計装だけ)。

## §1.934: AcquireSync の WAIT_TIMEOUT / WAIT_ABANDONED を成功として扱わない

### 確認済みの前提 (ClaudeCode がコードで確認)

- windows 0.61.3 の `IDXGIKeyedMutex::AcquireSync` は `(vtable.AcquireSync)(...).ok()`。windows-result 0.3.4 の
  `HRESULT::ok()` は `self.0 >= 0` を `Ok(())` にする。DXGI の AcquireSync は WAIT_ABANDONED (0x80) と
  WAIT_TIMEOUT (0x102) を正の値で返すので、どちらも `Ok(())` になり、呼び出し側は取得できたと誤認する。
- 呼び出し箇所 (これで全部。`rg AcquireSync src` で確かめること):
  1. `src/video/gpu_renderer/d3d11_device.rs` `recover_shared_output_keyed_mutex` の `AcquireSync(1, 0)`。
     timeout でも成功扱いになり、持っていない mutex に `ReleaseSync(0)` を呼び、`released_to_reader=false` にする。
  2. 同 `acquire_shared_output` の `AcquireSync(0, 0)` 3 か所。timeout でも `acquired_for_write=true` になり、
     書き込みの所有を持たないまま producer が共有出力へ書き込む。
  3. 同 `acquire_shared_output` の新しい slot の `AcquireSync(0, 100)`。
  4. `src/video/native_presenter/render_core.rs` `acquire_source_keyed_mutex` の `AcquireSync(1, 10)`。
     timeout でも guard を作ってコピーに進み、後の `ReleaseSync(1)` が失敗する。

### 作るもの

1. keyed mutex の取得を 1 か所にまとめる helper を作る (置き場所は `src/video/gpu_renderer/` の新しいモジュールを推奨。
   native_presenter からも使える可視性にする)。
   - 結果は型で表す。例: `enum KeyedMutexAcquire { Acquired, TimedOut, Abandoned, UnexpectedSuccessCode(i32) }` を
     `Result<KeyedMutexAcquire, windows::core::Error>` で返す。`Acquired` は S_OK (0) のときだけ。負の HRESULT は Err。
   - 取得は windows crate の `AcquireSync` を使わず、vtable を直接呼んで生の HRESULT を受け取る
     (`(windows_core::Interface::vtable(mutex).AcquireSync)(windows_core::Interface::as_raw(mutex), key, ms)`)。
     生成コードの形を確かめてから書く。
   - HRESULT から結果への分類は純関数に分け、単体テストする (S_OK / 0x80 / 0x102 / その他の正の値 / E_FAIL など負の値)。
   - 「取れたか」を問う述語は helper 側の 1 つだけにする (呼び出し側で `is_ok()` を使わない)。
2. 4 か所の呼び出しをすべて helper に置き換える。取得できなかったとき (`Acquired` 以外) の扱い:
   - producer の回収 (1): 取れなければ何もしない (`ReleaseSync(0)` を呼ばない、`released_to_reader` を変えない) で
     false を返す。後は既存の `shared_output_acquire_timeout` の経路 (slot を返して次の slot / 待ちへ) に乗る。
   - producer の書き込み取得 (2): `Acquired` のときだけ `acquired_for_write`。それ以外は既存の timeout 経路。
     既存の perf event `shared_output_acquire_timeout` に、取れなかった理由 (timed_out / abandoned / unexpected / error)
     を 1 項目足す。
   - 新しい slot (3): `Acquired` 以外は既存のエラー経路 (`in_use=false`、`CloseHandle`、`Err`)。理由を文言に入れる。
   - presenter (4): `Acquired` 以外は `Err` を返す (guard を作らない、`ReleaseSync` を呼ばない)。既存の present 失敗の
     経路 (`run_native_video_output` はそのフレームを `native_reset_unpresented_frame` で返して再試行しない。保持フレームの
     再提示はログだけ) にそのまま乗せる。新しい再試行・待ち・回復の仕組みは足さない。
   - WAIT_ABANDONED は「取れなかった」として上と同じに扱う。slot の作り直し・追い出しなどの回復の仕組みは足さない
     (CLAUDE.md「まれな失敗は既定で割り切る」。ログ / perf に理由が残れば足りる)。
3. 回帰を防ぐテスト:
   - 分類の純関数の単体テスト。
   - ソース検査テスト: `src/` の中で helper のモジュール以外に `.AcquireSync(` が無いこと (既存のソース検査テストの書き方に
     合わせる。`render_core.rs` の `source.contains("self.mutex.ReleaseSync(1)")` のような既存テストを参考に)。
   - 実 GPU のテストを足せるなら足す: D3D11 device で KEYEDMUTEX 付きの共有テクスチャを作り、`AcquireSync(0)` →
     `ReleaseSync(1)` の後に helper で key 0 を 0ms で取ると `TimedOut` になること (WAIT_TIMEOUT が正の値で返る前提の
     実証)。既存の実 GPU テストの決まり (`.config/nextest.toml` の gpu test-group、`docs/gpu-test-groups.md`、
     `assert_gpu_test_group`) に従う。決まりに合わせられない場合は足さずに理由を報告する。
   - 既存のテスト (`d3d11_device.rs` の tests、`render_core.rs` のソース検査など) が helper への置き換えで壊れないように直す。
4. 文書: `docs/video-architecture.md` の「native output の最新フレーム所有」付近の keyed mutex の受け渡しの段落に、
   「取得は helper が S_OK のときだけ取得とする。timeout / abandoned は取得失敗で、producer は slot を使わず、
   presenter はそのフレームを提示しない (再試行しない)」を足す。コンパイル・テスト・独立レビューは未実施と書く。

## §1.916: 一覧から 4K 動画を全画面で開くときの黒い区間の内訳を名前付きで記録する (計装だけ)

### 分かっていること (サブ PC の Claude の記録 `C:\home\mimageviewer-subpc\v590b\results\notes.md` と同フォルダのログ。読んでよい)

- 黒い区間は、全画面の egui viewport の黒い backdrop (`ui_fullscreen.rs` の `CentralPanel` を BLACK で塗る所) が出てから、
  native presenter の窓が出て最初のフレームを描くまで。main は `main cloak=true` で隠されている。
- A-run1 のログ (`A-run1-log-89-94s.txt`): 91.594 cloak → 91.662 窓作成 (create_window 59ms) → 91.969 render initialized
  → 92.127 window shown (show_window 154ms) → 92.221 uncloak → 92.500 first present。
  render の `startup probe #1` は 92.445 (run_started から 475ms) で、そのとき `video_rx_len=8 first_presented=false
  source_queue_len=0 playing=false`。デコード済みのフレームが 8 枚届いているのに、render のループが最初の probe まで
  約 475ms 進んでいない (または最初の probe の前で止まっている)。この時間が何に使われたかはログに無い (未計装)。
- B のログ (`B-log-detached-124-215s.txt` の 125.29〜125.83 秒): 同じ形で、first present probe は elapsed_ms=217.8。

### 作るもの

1. `run_native_video_output` (`src/video/mod.rs`) の、`run_started` から最初の提示成功までの区間を名前付きの段で計る。
   - 段の候補 (コードを読んで実際の順序と待ちに合わせて決める): ループ前の準備の各呼び出し、最初のループ反復の開始、
     最初の `video_rx` 受信、最初の提示候補の選択、提示までの待ち (時計・可視状態・pacing など、待っている理由を型で)、
     `presenter.present` の時間 (既存の metrics の内訳 acquire / copy / Present を流用)。
   - 最初の提示成功のときに 1 行のログ `[native-video] startup timeline ...` と perf event を 1 回だけ出す。
     5 秒以内に提示できなかった場合も、その時点までの段を 1 回だけ出す (理由の型付き)。
   - 毎フレームの経路に計測を足さない (最初の提示までだけ。`Instant::now()` の取得程度に抑える)。
   - 既存の `first present probe` / `startup probe` と矛盾しないようにし、重複するなら既存の行に段を足す形でもよい。
2. 必要なら pump 側 (`native_window.rs` の `show_and_raise`) も、既存のログで区別できない待ちがあれば 1 行で名前を付ける。
   挙動は変えない。
3. 文書: `docs/video-architecture.md` の perf / ログの節に新しい行・event の項目と意味を足す。
   バックログの §1.916 には触れない (ClaudeCode が書く)。

## 報告

最後に、次を日本語で報告する。

- 変えたファイルと要点、コミットのハッシュ。
- §1.934 の各呼び出し箇所の取得失敗時の扱い (前後の比較)。
- §1.916 で足した段の一覧と、それぞれが何を計るか。
- 確かめられなかったこと (コンパイル・テストは未実施であること、windows crate の API で迷った点)。
- 指示の前提と食い違ったコード。
