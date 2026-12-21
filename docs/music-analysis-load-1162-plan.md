# 音声を開いたときの解析の負荷を下げる (§1.1162) 設計

状態: B1 実装済み・Astra ACCEPT。B2 (案 (2)・(3)) は利用者決定 (b)「既定は1本 (b) でお願いします」に従って実装した (2026-12-20)。

## 1. 観測と経路

- 観測 (5ch >>208): 音声ファイルの再生の最初だけ PC のファンが強く回る。負荷の数値はそこまで高くない。動画では起きない。
- 経路 (コードから): 音楽ビューを開くと `ensure_music_analysis` (`src/app.rs`) が `run_music_analysis` を
  1 本の背景スレッドで起動する。中身は順に
  1. probe (ヘッダだけ)
  2. 全曲を 48 kHz stereo f32 へ progressive デコード。途中で timeline の partial 解析を全長の 50% まで数回
  3. 最終の timeline 解析 (`analyze_stereo_timeline_cancellable`、0.01 秒の bin)
  4. `music_bass::run`: 曲全体に HarmNet を 20 ms ごとに掛ける。20 秒の区間に分け、
     `min(4, available_parallelism)` 本の BELOW_NORMAL スレッドで並列 (docs/music-keyboard-harmnet-plan.md §13 B3・B4)
- in-memory LRU (`music_analysis_lru`、6 曲) に当たったときは 3 を省くが、2 (下段スペクトラムに全尺 PCM が要る) と
  4 (B6 で「キャッシュしない」と決めた) は毎回走る。
- 既存の計測 (harmnet-plan §13.8・§13.9、合成音、core だけ、4 worker): ベースの計算は 180 秒で 1.9〜2.8 秒、
  60 分で 37〜42 秒。CPU 時間はおよそその 4 倍 (3 分の曲で 8〜11 CPU 秒)。デコードと timeline の時間は測っていなかった。
- 鍵盤の再生中の推論 (`ui_music_spectrum`) と動画の通常再生はこの経路を通らない。音声だけで起き、最初の数秒に集中する、
  という報告の形に合う (コードの読み。実機の負荷は §3 で測る)。

## 2. 守ること

- 鍵盤・ベース・調の表示の**結果**を変えない。区間は独立に計算し、結果の結合は 1 か所 (`BassPublisher`) なので、
  スレッドの本数や計算の順番を変えても、最後に出る値は同じ (区間ごとの助走は B4 のまま)。変わり得るのは「埋まるまでの時間」だけ。
- 実行時の状態 (空きコア・負荷・電源) で挙動を変えない。本数や有無は設定で決まる形にする。
- LRU はメモリだけで、永続データではない (旧 `audio_analysis.db` は廃止済み)。形を変えても移行は要らない。

## 3. 計測 (直す前と後)

計装 (617b0b939): perf ログの cat `music_analysis`。`ensure` (lru_hit)、`probe`、`decode_done` (ms・partial_count・partial_ms)、
`timeline_final` / `skip_analyze`、`bass_start` (threads・segments)、`bass_done` (ms・busy_ms・publications)、`end` (total_ms・stage)。
run_id で 1 回の解析をまとめる。

サブ PC の台本 (`C:\home\mimageviewer-subpc\music1162\brief-music1162-A.md`): 4 分 mp3 → 4 分 flac → 4 分 mp3 に戻る (LRU に当たる)
→ 10 分 mp3。1 秒ごとに CPU の使用率・クロック・mIV の CPU 時間を CSV に取る。ファンの音は聞けないので、使用率とクロックで代える。

直す前 (ビルド A、617b0b939。観測者: サブ PC の Claude、2026-12-20。i5-13600T 14 コア / 20 論理、電源「バランス」、RDP 経由)。
段の時間は perf ログ、CPU は `cpu.csv` (1 秒ごと) から。結果は `C:\home\mimageviewer-subpc\music1162\results-A\`。

| 段 | 4 分 mp3 (初回) | 4 分 flac | 4 分 mp3 (2 回目、LRU に当たった) | 10 分 mp3 |
| --- | --- | --- | --- | --- |
| デコード (ms、partial を含む) | 252 | 428 | 220 | 969 |
| partial (回・ms) | 1・2 | 2・88 | 0・0 | 3・358 |
| timeline 最終 (ms) | 189 | 200 | 省いた | 462 |
| ベース (壁時計 ms / 4 スレッドの busy ms) | 3,687 / 14,579 | 3,640 / 14,408 | **3,750 / 14,934** | 9,871 / 37,286 |
| 解析の全体 (ms) | 4,130 | 4,269 | 3,971 | 11,302 |
| mIV の CPU (最大のコア数・1 コア以上の秒数) | 4.25・5 秒 | 4.24・5 秒 | 4.18・3 秒 | 4.42・11 秒 |

- 負荷のほぼすべてがベース (busy ms は各スレッドの経過時間の合計で、待ち時間も含む見積もり。それでも 9 割強)。デコードと timeline は 1 スレッドで 1 秒前後まで。
- LRU に当たった 2 回目もベースは初回と同じだけ走っていた (コードの読みのとおり)。
- 開いた直後の数秒、mIV が約 4 コアを使い、PC 全体の利用率は 20% 前後に見える。報告の「最初だけ」「数値はそこまで高くない」に形が合う。
  ファンの音は誰も聞いていない。クロックの値 (`ProcessorFrequency`) は 1800 MHz の定格のまま変わらず、`% Processor Performance` は待機中から約 200% だったので、
  この PC ではクロックの上がり方は読み取れなかった。
- 手順 5 の ↓↓ で素通りした b は、解析が起動していなかった (perf ログに run が無い)。

直した後 (ビルド B、4ecd61008。B1 + B2、環境設定は既定のまま = 少なめ・1 スレッド)。
- 観測者はサブ PC の Claude、2026-12-21。PC と電源の条件は A と同じ。何もしない間の全体の利用率は約 13% で、A は 15%。
- 台本は A と同じ (`brief-music1162-B.md`)。結果は `C:\home\mimageviewer-subpc\music1162\results-B\`。
- perf の値は 1162 担当 (ClaudeCode) が `perf_events.jsonl` を読んで照合した。

| 段 | 4 分 mp3 (初回) | 4 分 flac | 4 分 mp3 (2 回目、LRU に当たった) | 10 分 mp3 |
| --- | --- | --- | --- | --- |
| デコード (ms) | 240 | 436 | 244 | 692 |
| ベース (壁時計 ms / busy ms、スレッド数) | 13,722 / 13,721 (1) | 13,552 / 13,551 (1) | **省いた** (`skip_bass reason=cached`) | 34,166 / 34,165 (1) |
| 解析の全体 (ms) | 14,156 | 14,175 | 245 | 35,338 |
| mIV の CPU (最大のコア数・1 コア以上の秒数) | 1.31・14 秒 | 1.34・14 秒 | 0.65・0 秒 | 1.37・35 秒 |

- **最大の負荷**: mIV が使う最大は約 4.3 コアから約 1.3 コアに下がった。
- **開き直し**: LRU に当たった 2 回目は、ベースを計算し直さなくなった (B1)。
- **CPU 時間の合計**: ベースの busy の合計は A の 81.2 秒から B の 61.4 秒に減った。
  - 減った分は、2 回目を計算しないことと、1 スレッドで取り合いが無いこと (1 曲あたり 6〜8% 減)。
- **引き換え**: 1 コア前後の負荷が、ベースの推定が終わるまで続くようになった。4 分の曲で約 14 秒、10 分の曲で約 35 秒。
  - A では約 4 コアの山が数秒で終わっていた。
  - cpu.csv の 1 コア以上の秒数は、perf のベースの壁時計とほぼ同じ。
- **ベースの色**: 5 秒おきの写真では、全画面で見えている最初の約 3 分 30 秒の範囲が、a で 12〜17 秒、c で 10〜15 秒でそろった。
  - 1 スレッドでは先頭から順に埋まるので、曲の終わりほど遅い。終わりの部分は画面の外で、誰も見ていない。
- **再生**: 写真では再生の時刻が写真の間隔どおりに進み、止まる様子は無かった (サブ PC の Claude の観察)。
- **未確認**: 音が途切れたかどうかとファンの音は、誰も聞いていない。クロック (`freq_mhz`) は A と同じく 1800 MHz のままで、読み取れなかった。
- **台本との差**: 最初のダブルクリックが mIV に届かず (計測の PowerShell の窓が前面を取った)、何もしない区間が約 65 秒になった。各曲の区間には影響しない。

## 4. 直し方 (案、計測の後に決める)

(1) **LRU に当たったときはベースを計算し直さない**。LRU の値を timeline + 完了したベースの組にする。全区間がそろった
スナップショット (最後の publish) だけを載せる。当たったときは UI がベースも即座に置き、ワーカーはベースを省く。
ワーカーが fresh stat で食い違いを見つけた (stale) ときは今までどおり作り直す。ベースが未完のまま閉じた曲は、
timeline だけ載っているので次はベースだけ計算する。B6 (キャッシュしない) を改める。メモリはベース 1 フレーム 57 バイト
(50 フレーム/秒) で、timeline の bin (約 200 バイト、100 bin/秒) の約 14%。予算は bin の数のままにし、超過は 14% までと割り切る。
stale のときは最初の作り直しの timeline (途中・失敗・確定のどれでも) でキャッシュのベースを外す。途中・失敗では旧キーも外し、新しいキーは確定時の meta で付け直す。
- 効くのは同じ曲を開き直したときだけ。報告の「開くたびに」(別の曲を次々に開く) には効かない。

B1 は実装した (2026-12-20、ビルド・テストは設計担当へ引き継ぎ、未実行)。`MusicAnalysisCacheEntry` に組を保持し、
`music_analysis_lru_get` / `music_analysis_lru_insert_bounded` / `music_analysis_lru_insert` と App の同名メソッド、
`completed_music_analysis_for_seek_strip`、`ensure_music_analysis`、`run_music_analysis`、`poll_music_analysis` を変更した。
`music_analysis_lru_attach_bass` は全区間計算済みのベースだけを既存キーへ付け、LRU 順を変えない。
pending はキーとキャッシュ由来の印を持ち、stale の最初の `Timeline` / `TimelineComplete` で旧ベースを外す。新しい状態機構は追加せず既存 owner 内で完結する。

(2) **利用者決定 (b)、実装した**。ベースの推定は既定 1 スレッド (`MusicBassAnalysis::Light`)。
結果は同じで、遠くの色・調がそろうまでの時間だけ延びる。区間・助走・BELOW_NORMAL・結合と公開・取消は維持する。

(3) **利用者決定 (b)、実装した**。`Settings.music_bass_analysis` は `Light` (1 本、既定)、
`Fast` (`min(4, available_parallelism)`)、`Off` (0 本)。本数は `ensure_music_analysis` の起動時に設定と論理 CPU 数だけから決めて渡す。
旧設定の項目欠落は serde の既定で Light として読み、移行は不要。環境設定の「並列読み込み」に「音楽のベースと調の解析」を置く。
Off はデコード・timeline 解析を維持し、ベース計算と LRU ベースの表示を省く。LRU の組は消さず、`bass_from_cache=false`。
Off から戻した次の open は B1 と同じく、完了ベースのヒットなら表示、ベースなし・miss・stale なら計算する。
設定の書き出し・取り込みにも含める (機器固有として除外される PDF の同時処理数とは分類が異なる)。MCP は同じ並列読み込みの頁とアンカーを使う。
状態の組み合わせを減らすため、設定変更は表示中の曲に追従させず、次に開いた曲から既存の open 経路で反映する。
perf は `ensure.bass_mode`、選択本数の `bass_start.threads`、Off の `skip_bass.reason=off` / `end.stage=bass_off` を記録する。
ベース未計算は中立の灰色、調未計算は無色 (高さ 0) で、tooltip に進行中を示す文字はない。
Off でもベースの低域音量と波形・スペクトラムは従来どおり表示するため、解析中のまま残る専用表示は追加しない。

(4) (参考、採らない見込み) 再生位置に合わせて少しずつ計算する。負荷は均せるが、タイムラインの遠くが長く「ベースなし」の色のままになり、
調の表示も遅れる。状態 (再生位置・シーク・区間) の組み合わせも増える。

## 5. B2 のテスト (2026-12-20)

名前に `music_bass_threads_1162_` を含む: 設定の既定・旧設定・保存とマージ (`src/settings.rs`)、Off のワーカーがベースを送らない・
1 本と 4 本で最後の結果が同じ・Off で LRU のベースを表示しない (`src/app/music_bass.rs`)、環境設定の編集 → OK → 次に開いた曲の Off と検索
(`src/ui_dialogs/preferences.rs`)、書き出し・取り込みと MCP (`src/settings_transfer.rs`・`stage1.rs`・`src/app/agent_settings_tests.rs`)。
既存の `music_bass_lru_1162_perf_events_cover_each_stage` は 1 本 / 4 本 / Off の記録も確かめる。並列読み込みのページの画像 (`preferences_parallelism_pdf_count`) は新しい節を含めて描き直す。
