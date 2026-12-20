# 音声を開いたときの解析の負荷を下げる (§1.1162) 設計

状態: 下書き (2026-12-20、ClaudeCode)。計測の前。数値の欄は計測の後に埋める。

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

| 段 | 4 分 mp3 (初回) | 4 分 flac | 4 分 mp3 (2 回目) | 10 分 mp3 |
| --- | --- | --- | --- | --- |
| デコード (ms) | | | | |
| partial (回・ms) | | | | |
| timeline 最終 (ms) | | | | |
| ベース (壁時計 ms / busy ms) | | | | |
| mIV の CPU (最大のコア数・何秒続いたか) | | | | |

## 4. 直し方 (案、計測の後に決める)

(1) **LRU に当たったときはベースを計算し直さない**。LRU の値を timeline + 完了したベースの組にする。全区間がそろった
スナップショット (最後の publish) だけを載せる。当たったときは UI がベースも即座に置き、ワーカーはベースを省く。
ワーカーが fresh stat で食い違いを見つけた (stale) ときは今までどおり作り直す。ベースが未完のまま閉じた曲は、
timeline だけ載っているので次はベースだけ計算する。B6 (キャッシュしない) を改める。メモリはベース 1 フレーム 57 バイト
(50 フレーム/秒) で、timeline の bin (約 200 バイト、100 bin/秒) の約 14%。予算は bin の数のままにし、超過は 14% までと割り切る。
- 効くのは同じ曲を開き直したときだけ。報告の「開くたびに」(別の曲を次々に開く) には効かない。

B1 は実装した (2026-12-20、ビルド・テストは設計担当へ引き継ぎ、未実行)。`MusicAnalysisCacheEntry` に組を保持し、
`music_analysis_lru_get` / `music_analysis_lru_insert_bounded` / `music_analysis_lru_insert` と App の同名メソッド、
`completed_music_analysis_for_seek_strip`、`ensure_music_analysis`、`run_music_analysis`、`poll_music_analysis` を変更した。
`music_analysis_lru_attach_bass` は全区間計算済みのベースだけを既存キーへ付け、LRU 順を変えない。
pending はキーとキャッシュ由来の印を持ち、stale の `TimelineComplete` で旧ベースを外す。新しい状態機構は追加せず既存 owner 内で完結する。

(2) **ベースのスレッドの本数を減らす**。結果は同じで、埋まるまでの時間が延びる (3 分の曲で 2 秒 → 1 本なら約 8 秒の見込み。
再生位置より十分先まで埋まる)。リリース済みの挙動 (遠くのベースの色・調が出るまでの時間) が遅くなるので、既定を変えるなら利用者に相談する。

(3) **設定**: 環境設定に「音楽の解析」の選択を足す。たとえば「速く (最大 4 スレッド)」「控えめ (1 スレッド)」「ベースと調を解析しない」。
既定は利用者の判断。

(4) (参考、採らない見込み) 再生位置に合わせて少しずつ計算する。負荷は均せるが、タイムラインの遠くが長く「ベースなし」の色のままになり、
調の表示も遅れる。状態 (再生位置・シーク・区間) の組み合わせも増える。
