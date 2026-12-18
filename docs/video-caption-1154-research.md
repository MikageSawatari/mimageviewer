# 動画の映像の説明文と、言い回しに強い検索 — 調査と設計案 (§1.1154)

Status: 調査と設計案 (2026-12-18、設計担当 ClaudeCode Opus 5.5)。実装は未着手。版は未定。
バックログ: [next-release-backlog.md](next-release-backlog.md) §1.1154。
関連: [local-vlm-caption-plan.md](local-vlm-caption-plan.md) (画像の AI 説明文)、
[local-asr-transcript-plan.md](local-asr-transcript-plan.md) (文字起こし)、
[auto-tagging-946-plan.md](auto-tagging-946-plan.md) §3 (SigLIP 2・日本語 CLIP の下調べ)、
[similar-image-search-research.md](similar-image-search-research.md) (埋め込みの保存と照合の速さ)、
[search-architecture.md](search-architecture.md) §4.11・§4.12・§5.3、[async-architecture.md](async-architecture.md)、
[ui-responsiveness.md](ui-responsiveness.md) §4。

数値の出どころは各所に「コードから」「設計書から (その設計書の観測者)」「公開の情報から (出どころ)」「未実測」で書く。
この調査ではモデルを動かしていない。**実行時の速さ・VRAM・質について、この文書の担当が自分で観測した値は無い。**

## 0. 要約

- 要望 (5ch >>202、要約): タグの無い画像・動画を、自然な文 (「雨の日の校庭の野球の試合」「インドのガイドさんと食事しているところ」
  「ネットで保存したアニメのキャラクターの画像」) で探したい。
- 今の mIV で足りないのは 2 つ。(1) 動画の映像に説明文が無い (文字起こしの台詞だけ)。(2) 検索が語の一致 (Tantivy の bigram) で、
  言い回しの違い (野球 / ベースボール、食事 / ご飯) を越えられない。
- 候補は 3 つ (統括の見立て)。調べた結果の推奨は次のとおり (§6)。
  1. **候補 1 (動画のコマを今の画像用モデルで説明文にする) を最初に作る。** worker・モデル・プロトコルを変えずに動く
     (worker は長辺 1024px 以下の RGB を受け取るだけで、動画のコマもそのまま渡せる。コードから)。コマの取り出しは、
     動画タイル用の既存のデコーダ (`src/video/tile_thumbnails.rs` の `TileThumbnailDecoder`) を切り出して使える。
  2. **候補 2 (動画をそのまま入力できる VLM) は今は採らない。** 今配っている Qwen3.5-4B 自体が公式に動画入力に対応し、固定版の llama.cpp にも連続コマをまとめる部品はあるが、worker の C++ の変更が要り、固定版で動くかも未確認 (§3)。候補 1 の後の改善として残す。
  3. **候補 3 (言い回しに強い検索) は候補 1 と独立に価値がある**が、モデルの追加・索引の追加・UI の追加と費用が大きい。
     どの埋め込み (説明文の文の埋め込み / 画像と文の共通の埋め込み) にするかは利用者に決めてもらう (§7 Q3)。
- 利用者に決めてもらう事項は §7。

## 1. 今の仕組み (コードと設計書から)

| 項目 | 今 | 出どころ |
| --- | --- | --- |
| 画像の説明文 | Qwen3.5-4B (Q4_K_M 2.74GB + mmproj 0.67GB、Apache 2.0) を llama.cpp b12032 の自前 worker (`mimageviewer-vlm.exe`、Vulkan) で動かす。1 枚ずつ、長辺 1024px の RGB を匿名パイプで渡し、`{caption, text, keywords}` の JSON を返す | 設計書 [VLM §3.3・§4・§21.3](local-vlm-caption-plan.md)、コード `crates/vlm-worker/src/protocol.h`・`inference.cpp` |
| 説明文の速さ・VRAM | RTX 4090 で 1 枚 中央値 1.31〜1.39 秒、プロセスの VRAM ピーク 4.02〜4.34GiB、最初の 1 枚に約 30 秒 (Vulkan の初回準備) | 設計書 [VLM §18.1・§18.3](local-vlm-caption-plan.md) (観測者: ClaudeCode の V0 計測スクリプト、2026-11-02) |
| 説明文を使える機種 | Vulkan と VRAM 総量 8GB 以上 (U1・U7) | 設計書 VLM §11.2・§15 |
| 文字起こし | whisper large-v3-turbo を同じ worker exe の別の役割で動かす。`transcript.db` に 1 本 1 行、区間は `[[start_ms, end_ms, "文"], ...]` の JSON。時刻は再生側と同じメディア時刻 | 設計書 [ASR §4・§7・§8.3](local-asr-transcript-plan.md) |
| 検索 | Tantivy の `ai_caption_text`・`transcript_text` (bigram + STORED)。`SourceKind::AiCaption` / `Transcript`。`INDEX_VERSION = 12`。派生テキストの反映は `STORES` の descriptor の `derived_text` で共通化済み | コード `src/fts_index.rs`・`src/fts_meta.rs`、設計書 [search-architecture §4.12](search-architecture.md) |
| 検索結果から動画の時刻へ | 文字起こしの T3 (抜粋と時刻、その時刻から開く) は未着手。MCP の `get_transcript` は区間の `start_secs` を返す | 設計書 ASR §9.3・§14、コード `crates/agent-ipc/src/lib.rs` |
| 自動タグ | haruka-tagger (Danbooru のタグ、キャラクター名を含む) を ONNX Runtime (DirectML) で本体の中で動かす。対象は画像と本の表紙で、動画は対象外 | 設計書 [auto-tagging-946-plan §0・§1](auto-tagging-946-plan.md) |
| 画像の埋め込み | 製品のコードには無い。類似画像は perceptual hash (`src/dupe/`)。SigLIP 2・日本語 CLIP は §1.946 で調べて「検索の機能として後段」とした | コード `src/dupe/`、設計書 auto-tagging §3.3 の 5 |

## 2. 候補 1: 動画のコマを今の画像用モデルで説明文にする

### 2.1 今の worker にそのまま渡せるか (コードから)

- **渡せる。** worker の `caption` 要求は「幅・高さ (どちらも 1024 以下)・行を詰めた RGB8」だけを受け取り
  (`crates/vlm-worker/src/protocol.h` の `validate`)、画像の出どころを知らない。1 件ごとに推論の状態を作り直す
  (`inference.cpp` の `caption_rgb`、VLM §4 の「画像ごとに推論の状態を独立させる」)。
- したがって **C++ の worker・プロトコルの版 (2)・モデル・プロンプトを変えずに**、本体側でコマを取り出して 1 枚ずつ渡せば動く。
  worker の回帰確認の範囲 (VLM と ASR の両方の役割、ASR §4) にも触れない。
- プロンプトは画像と同じもの (`prompt_version = 1`) を使える。3 欄のうち「画像内の文字」(`text`) は、動画では字幕・テロップ・看板を拾うので、
  検索に役立つ見込み (未実測)。動画用に文言を変えるかは V0 相当の比較で決める (§2.8)。
- 参考: worker の build は llama.cpp の `MTMD_VIDEO` を OFF にしている (`crates/vlm-worker/README.md`)。候補 1 はこれを使わない。

### 2.2 コマの取り出し (コードから)

| 既存の経路 | 内容 | 使えるか |
| --- | --- | --- |
| 動画タイル (`src/video/tile_thumbnails.rs`) | 1 本の動画に対し、時刻の列を順に、外接矩形 (`max_w`・`max_h`) に収めた RGBA で取り出す。再生とは別の `Input` を開く。HW (D3D11VA) を優先し、失敗したら SW へ戻る。向き (回転メタデータ) と SAR を補正し、時刻はメディア時刻 (`MediaTimeline`)。「要求時刻以降の最初のコマ」を採る。cancel を 1 パケットごとに見る | **使える。** `TileThumbnailDecoder` (今は private) を `pub(crate)` にして、外接矩形 1024×1024 で呼ぶ。RGBA → RGB の詰め替えは本体側で行う。タイルの永続キャッシュ (`TileThumbCache`) には書かない (幅 640 の別の用途のため) |
| シークバーのストリップ (`seek_strip_thumbs.rs`) | 長寿命の補助デコーダ、索引のキーフレームの列挙 (`seek_strip::enumerate_index_keyframes`)、間引き (`thin_keyframes`) | キーフレームの列挙と間引きは、コマの候補を選ぶ材料に使える (§2.3) |
| 文字起こしの音声抽出 (`src/ai/transcript_audio.rs`) | 作成ジョブの worker スレッドで FFmpeg の `Input` と avfilter のグラフを使う | 同じジョブの形 (worker スレッドで FFmpeg を扱い、UI スレッドに触れない) の前例。avfilter の DLL (`avfilter-10.dll`) は同梱済み |

- UI スレッドでは何もしない。取り出しは説明文のジョブの worker スレッド (`src/ai/caption_job_worker.rs` と同じ場所) で行う
  ([ui-responsiveness §4](ui-responsiveness.md) のチェックリストに当たる処理は「FFmpeg の open・seek・decode」で、すべて worker)。
- 補助デコーダは再生用の `GpuVideoDevice` と D3D の lock を共有しない (タイル・ストリップと同じ)。再生中の動画を説明文にしても、再生を止めない。

### 2.3 コマの選び方

| 案 | 内容 | 費用 | 効果 |
| --- | --- | --- | --- |
| A 一定の間隔 | 例: 長さに応じて 10〜60 秒おき | seek と 1 コマの decode が N 回。長い GOP では 1 回の decode が数秒分のコマになる (タイルのコメントに 5.5 秒 ≈ 165 コマの実例) | 単純。同じ場面が続く動画 (配信・講義) では同じ説明文が並ぶ |
| B 場面の切り替わり (全コマ decode) | avfilter の `scdet` / `select='gt(scene,x)'` で全コマを見る | 全コマの decode が要る (縮小して HW decode しても、長さに比例する。未実測) | 切り替わりを逃さない。しきい値の調整が要る |
| C キーフレームの位置 | 索引のキーフレームを列挙し、最小の間隔で間引く (`thin_keyframes`) | 索引を読むだけ。decode は選んだコマだけ | 多くのエンコーダは場面の切り替わりにキーフレームを置くので、ある程度は切り替わりに沿う (一般的な挙動。動画ごとに違い、固定 GOP の動画では A と同じになる。未実測) |
| **D (推奨) 間隔の候補 + 似たコマを飛ばす** | A (または C) で候補を取り、既存の perceptual hash (`src/dupe/` の `proxy::build` → `compute` → `hamming`) で、直前に説明文にしたコマとほぼ同じなら推論を飛ばす | 候補の decode は A と同じ。hash は 1 コマ数 ms 以下の見込み (未実測)。**推論の回数が減る** (推論が費用の大半) | 同じ場面の重複を減らし、変化のある所に説明文が集まる |

- 推奨は D。候補の間隔と上限は固定値にし、利用者には選ばせない (VLM の U9 と同じ理由: 同じ動画でも設定で説明文が変わり、作り直しの判断が増える)。
  例 (未実測、V0 相当で決める): 候補は 10 秒おき、似たコマは飛ばし、説明文にするのは 1 本 最大 120 コマ程度。超える長さの動画は候補の間隔を広げる。
- B は全コマの decode の費用が読めないので最初は採らない。D で取りこぼしが目立つ場合の後段の候補にする。

### 2.4 1 本あたりの時間の見積もり (未実測)

推論の時間は画像の V0 の値 (RTX 4090、1 枚 中央値 約 1.4 秒) をそのまま当てた見積もりで、コマの取り出しの時間は含まない
(seek と decode の時間は動画の形式・GOP・HW decode の有無で大きく変わり、測っていない)。

| 動画の長さ | 候補 (10 秒おき) | 説明文にするコマ (似たコマを飛ばした後、仮に候補の 1/2) | 推論の時間 (1.4 秒 × コマ数) |
| --- | --- | --- | --- |
| 1 分 | 6 | 3〜6 | 約 4〜8 秒 |
| 10 分 | 60 | 30 | 約 42 秒 |
| 1 時間 | 360 | 120 (上限) | 約 2.8 分 |
| 2 時間 | 720 (間隔を広げて 120 まで) | 120 (上限) | 約 2.8 分 |

- 比較: 文字起こしは RTX 4090 で実時間の 0.013〜0.034 倍 (2 時間で約 1.6〜4 分。ASR §18.3、観測者: T0 の計測)。説明文も同じ桁になる見込み。
- 4090 より遅い GPU、8GB 級の GPU での値は画像の説明文でも未計測 (VLM §16)。
- ジョブの開始ごとに最初の 1 枚に約 30 秒の準備が乗る (VLM §18.3)。動画だけのジョブでも同じ。
- 「似たコマを飛ばした後の割合」は動画の中身次第で、上の 1/2 は仮の値。

### 2.5 保存の形

- **新しいストア `video_caption.db` (1 本 1 行、コマの列は JSON の 1 列)** を推す。文字起こし (`transcript.db`) と同じ形で、`STORES` の汎用のコピー・復元
  (unique なストア用) をそのまま使える (ASR §12 R3 と同じ理由)。未出荷なので移行は要らない。

```text
video_captions(
  item_key       TEXT PRIMARY KEY,  -- 正規化 path (ai_caption.db・transcript.db と同じ規則)
  mtime INTEGER, size INTEGER,      -- 作成時の動画の署名
  model_id       TEXT,              -- 画像の説明文と同じモデル
  prompt_version INTEGER,           -- 画像と同じプロンプトなら同じ値
  frame_policy   INTEGER,           -- コマの選び方 (間隔・似たコマの判定・上限) の版
  lang           TEXT,
  duration_ms    INTEGER,
  frames         TEXT,              -- JSON 配列 [[t_ms, "caption", "text", ["keywords", ...]], ...] (t_ms はメディア時刻)
  status         TEXT,              -- ok / failed
  created_at     INTEGER,
  rev INTEGER, indexed INTEGER      -- AI 説明文 §7 と同じ反映待ちの印 (trigger も同じ形)
)
```

- `ai_caption.db` の `captions` に動画の行を混ぜる案は採らない。`captions` は 1 項目 1 説明文で、列 (`cover_ref`・`rotation`) も画像と本のためのもの。
  動画のコマの列を入れると、表示・MCP・取り込みの各所で「動画かどうか」の分岐が増える。
- 動画の非破壊回転 (mIV の回転) を入力に当てるかは、画像 (§1.717) と揃えるかどうかの判断が要る。最初の版は「回転を当てない (メタデータの向きだけ補正)」とし、
  回転の変更で古いにはしない案を推す (動画の回転は表示の設定で、説明文の内容が大きく変わる例は少ない見込み。未確認)。
- 大きさの目安 (未実測): 1 コマの JSON は説明文 75 文字 (VLM §18.1 の中央値) + 検索語で 300〜500 バイト。120 コマで 40〜60KB。文字起こしの 2 時間で約 100KB (ASR §7) と同じ桁。
- 削除・`metadata_transfer`・孤児整理・改名の追従は、文字起こしと同じ扱いにする (descriptor の一覧に 1 つ足す)。

### 2.6 検索への組み込みと文字起こしとの並べ方

- **索引の欄は既存の `ai_caption_text` を動画の文書にも使い、`INDEX_VERSION` を上げない**案を推す。
  - 動画の文書は今も作られている (`CandidateKind::Video`)。ingest で `video_caption.db` の `status = ok` のコマの 3 欄をつないで `ai_caption_text` に入れる。
  - 欄の schema は変わらないので、版を上げて全件を作り直す必要が無い (U3 のような「作り直し中に結果が欠ける」が起きない)。
    新しいストアの行は反映待ちの印 (`indexed = 0`) で、既存の派生テキストの反映 (`derived_text`、search-architecture §4.12) が再 ingest する。
  - 検索対象の種類は「AI 説明」(`SourceKind::AiCaption`) のまま。利用者から見て「AI 説明で探す」に動画も入る。MCP の「AI 説明文」チェック (VLM §10) もそのまま効く。
  - 派生テキストの種類は `src/derived_text.rs` の `DerivedTextKind` (今は `Caption` と `Transcript`) が持ち、`source()` で検索の種類へ対応付けている
    (コードから)。3 つ目の `VideoCaption` を足して `source()` を `SourceKind::AiCaption` に向ければ、反映待ちの巡回・ack・知らせは既存の共通の仕組みに乗る見込み。
    画像の説明文のストアは動画の行を持たない (対象外) ので、1 つの動画の文書に 2 つのストアの本文が重なることは無い。
  - 確かめること (実装の前): ingest が `SourceKind` ごとに 1 つのストアだけを読む作りになっていないか。そうなっていて直すのが重ければ、
    `video_caption_text` を別に足して版を 13 に上げる。どちらにするかは実装の設計で決める (版上げは利用者の判断が要る、§7 Q7)。
- **左パネル (動画の全画面)**: 文字起こしのタブ (ASR §8.1) と同じ「時刻 + 文」の一覧。案は 2 つ (§7 Q2 で利用者に聞く)。
  - (a) 「映像」のタブを足す (ジャンプ / 画像補正 / 文字起こし / 映像)。文字起こしと混ざらず、行の数も別々。
  - (b) 文字起こしのタブに時刻順に混ぜ、行の頭に印 (話 / 映) を付ける。1 つの一覧で場面と台詞が並ぶが、2 時間の配信では行が多くなる。
  - どちらも行を押すと既存の `NativeOverlayCommand::Seek` で移る。描画は ASR §8.2 の表示 snapshot と同じ形で、App の表示用キャッシュ (`TranscriptDisplayCache` と同じ形) から作る。
- **検索結果から時刻へ**: 文字起こしの T3 (未着手) と同じ仕組みにする。説明文で当たったコマの時刻から開けるようにするのは、T3 を作るときに一緒に扱う。
  候補 1 の最初の版は「動画が見つかる」までにし、T3 を待たない案を推す。
- MCP: `get_item_info` に動画の説明文の要約 (コマ数・状態) を足し、本文は `get_transcript` と同じ形の別の tool (例: `get_video_captions`) で返す案。権限は「AI 説明文」チェックに含める。

### 2.7 ジョブ・GPU・既存の機能への影響

- 入口は画像の説明文と同じ「AI 説明文を作る」。今は動画を「対象外」と数えている (VLM §6.1 の受入 C) ので、対象に動画を加える。
  1 本の中の進み (コマの何枚目か) は進捗の小窓の「現在の項目」に出す。ジョブは同時に 1 本 (R1) のまま、画像と動画を同じ待ち行列で処理する。
- 中止は「処理中の 1 コマの推論が終わった時点」(VLM §6.5)。1 本の途中で中止したときは、その動画は保存しない (途中のコマの列を残さない。状態を増やさない)。
- 保存の直前に動画の署名を確かめ、違えば捨てる (VLM §6.6、U14 と同じ)。
- VRAM と使える機種は画像の説明文と同じ (8GB 以上、Vulkan)。AI 補正・文字起こしと同時に動かす (U1 と同じ、止める仕組みは作らない)。
  補助デコーダの HW decode は少し VRAM を使う (タイル・ストリップと同じ。未実測)。
- 再生・タイル・ストリップの経路は変えない。`TileThumbnailDecoder` を共有するので、切り出しはタイルの挙動を変えない形にし、タイルの既存のテストを回す。
- 本 (ZIP・PDF) の中の動画、ZIP 内の動画は対象外 (今の説明文・文字起こしと同じ)。

### 2.8 確かめること (候補 1 の V0 相当、開発側)

モデルを動かす計測になるので、始める前に統括に相談する (GPU を使うので `run-heavy.ps1 -Gpu` 経由、利用者が画像生成中なら待つ)。

1. 開発用の素材 (利用者の素材は使わない) 数本で、10 秒おきの候補と似たコマの判定のしきい値を決める。説明文の数と、同じ文が並ぶ割合を見る。
2. コマの取り出しの時間 (HW / SW、GOP の長い素材) と、推論の時間の比。
3. 画像と同じプロンプトで、字幕・テロップが `text` に入るか。動画用の文言 (「動画の 1 場面です」など) で質が変わるかを利用者の目隠し比較で見る。
4. 説明文の言い回しで >>202 の例 (野球の試合・食事の場面) が語の一致で見つかるか。見つからない例が多ければ、候補 3 の優先度が上がる。

## 3. 候補 2: 動画をそのまま入力できる VLM

### 3.1 調べた結果 (公開の情報から、2026-12-18。調べたのは ClaudeCode の調査用サブエージェント、出どころは §9)

- **今配っている Qwen3.5-4B 自体が、公式に動画の入力に対応している。** モデルカードに `video_url` の例があり、既定は `fps=2`。
  VideoMME (字幕なし) 76.9、MVBench 71.2 の値が載っている。設定は `temporal_patch_size` 2 (連続する 2 コマを 1 組の埋め込みにまとめる)、
  `mrope_interleaved` (時間方向の位置の符号化)。最大コマ数の記載は無い。日本語を名指しした記述は無い (「201 languages and dialects」)。
- **固定版の llama.cpp b12032 (2026-11-01) にも、動画の入力の部品が入っている。**
  - PR #21858 (2026-06-06 merge) で、Qwen-VL 系の「同じ大きさの連続 2 コマを 1 組にまとめる」処理が入った。
  - PR #24269 (2026-06-08 merge) で、mtmd に動画の入力が入った。動画はコマの画像と時刻の文字列に展開される。
  - b12032 の `mtmd.h` / `mtmd-helper.h` には、コマを「まとめてよい」「動画のコマ」と印を付ける関数 (`mtmd_bitmap_set_mergeable` / `set_is_video`) と、
    モデルに合った fps・コマ数・大きさを返す `mtmd_get_video_config` がある。
  - **同梱の動画デコーダは使えない。** `MTMD_VIDEO` (既定 ON) は「PATH にある ffmpeg の実行ファイルが要る」もので、ffprobe と ffmpeg を子プロセスで起動し、
    rgb24 をパイプで受け取る (`mtmd-helper-video-ffmpeg.cpp`)。mIV の worker は `LLAMA_SUBPROCESS` と `MTMD_VIDEO` を OFF にしており
    (`crates/vlm-worker/README.md`、コードから)、利用者の PATH の ffmpeg に頼る形は配布物として取れない (どの版の ffmpeg が動くか決まらない。GPL 版の可能性もある)。
  - 呼び出し側が自前のデコーダを渡す口 (`mtmd_helper_video_decoder`) と、Qwen3-VL 向けの時刻の書き方 (`MTMD_VIDEO_TEMPLATE_QWEN3VL`) は
    master にあって b12032 には無い。
- **そのため、mIV で動画を入力するなら「本体の FFmpeg でコマを取り出し、RGB のコマの列を worker へ渡し、worker が動画のコマとして印を付けて 1 回の推論に入れる」形になる。**
  `MTMD_VIDEO` を OFF のまま、2 コマをまとめる処理がビルドに入っているかは未確認 (`#ifdef` の有無を b12032 のソースで確かめていない)。
- ほかのモデル: Gemma 4 E4B (Apache 2.0、1 fps で最大 60 秒) は、画像の V0 で出力が安定しなかった (VLM §18.3)。MiniCPM-V 4.6 (1B、Apache 2.0、最大 128 コマ)、
  InternVL3.5-4B (Apache 2.0) は llama.cpp での動画の動作が未確認。SmolVLM2・Phi-4-multimodal・Keye-VL・VideoLLaMA3 は日本語の記載が無いか英語のみ。
  GLM-4.6V-Flash は中国語・英語のみ。LFM3-VL は商用に制限のあるライセンス (二次情報)。**モデルを替える理由になる候補は見つからなかった。**

### 3.2 費用の見積もり (公開の設定値からの計算と、画像の実測からの推定。どちらも未実測)

- トークン数 (計算): Qwen3.5 は 32×32 画素 × 2 コマで 1 トークン。1 コマ長辺 448 (448×256) なら 2 コマで約 112 トークン。
  文脈 8192 (今の worker の値) のうち 6000 トークンを動画に使うなら、約 100 コマ (448px) を 1 回に入れられる計算。
  Qwen の補助ライブラリの既定は 1 コマ 128〜768 トークン、2 fps、最大 768 コマ。
- 1 時間の動画を 2 fps で入れると 7200 コマで、1 回の文脈には入らない。**長い動画は区間に分けて、区間ごとに説明文を作る**形になり、
  候補 1 の「時刻ごとの説明文」と出力の形は変わらない。違うのは、1 つの説明文が「1 コマ」ではなく「数秒〜数十秒の区間の動き」を見て書かれること。
- 推論の時間は、画像 1 枚 (838 トークン) で約 1.4 秒の実測 (VLM §18.1) から、入力のトークンが同じ程度なら 1 区間あたり同じ桁と推定する。
  区間の数を候補 1 のコマ数と同じにすれば、1 本あたりの時間も同じ桁になる見込み。VRAM は、文脈を 8192 のままなら画像と同じ程度の見込み (文脈を広げると増える)。

### 3.3 候補 1 との違いと判断

| 観点 | 候補 1 (コマごと) | 候補 2 (同じ Qwen3.5-4B に区間のコマの列を入れる) |
| --- | --- | --- |
| モデル・取得 | 追加なし | 追加なし (同じモデル・mmproj。mmproj が動画の 2 コマまとめに対応しているかは未確認) |
| worker の C++ | 変更なし | 変更あり: 複数コマの要求、動画の印、時刻の文字列、文脈の予算。プロトコルの版を 3 に上げる |
| 回帰確認 | 本体側だけ | worker を変えるので、VLM と ASR の両方の役割の回帰確認 (ASR §4) が要る |
| 説明できること | 1 コマに写っているもの (野球の試合・食事の場面は 1 コマで分かる見込み) | 動き・出来事 (「打った」「料理を運んでくる」) も書ける見込み (未実測) |
| 出力の時刻 | コマの時刻 | 区間の始まりの時刻 |
| 失敗の扱い | 画像と同じ | 区間の失敗、コマの数・大きさの組み合わせが増える |

- **判断: 最初は候補 1 にし、候補 2 は候補 1 の後の改善として残す。** 要望の例 (校庭の野球の試合・食事しているところ) は 1 コマで写る内容で、
  動きの説明は必須ではない。候補 2 は worker の変更と両役割の回帰確認が要り、b12032 での動作 (`MTMD_VIDEO` OFF のときの 2 コマまとめ) も未確認。
- 候補 1 の保存の形 (`frames` の列に時刻と説明文) は、候補 2 の「区間の始まりの時刻と説明文」もそのまま入る。候補 2 に移るときは `frame_policy` の版を上げて作り直しを促すだけで、
  保存・検索・表示は変えずに済む。
- 候補 2 を試すなら、開発側で b12032 の `MTMD_VIDEO` OFF の build に 2 コマまとめが入るかをソースで確かめ、試作の worker で数本を比べる (GPU の計測は統括に相談してから)。

## 4. 候補 3: 言い回しに強い検索

### 4.1 2 つの方式

- **3A 文の埋め込み**: 保存済みの文 (画像・本・動画の説明文、文字起こしの区間) と検索の文を、同じ文の埋め込みモデルで数値の列 (ベクトル) にし、近さで並べる。
  説明文・文字起こしがある項目だけが対象。
- **3B 画像と文の共通の埋め込み (CLIP 系)**: 画像 (と動画のコマ) を画像側のモデルで、検索の文を文側のモデルでベクトルにし、近さで並べる。
  **説明文が無い画像も対象になる** (要望の「タグが一切ない状態」に直接効く)。

### 4.2 モデルの候補 (公開の情報から、2026-12-18。調べたのは ClaudeCode の調査用サブエージェント。数値はモデルカードの自己申告。出どころは §9)

3A (文の埋め込み):

| モデル | 大きさ・次元 | ライセンス | 日本語 | 形式 |
| --- | --- | --- | --- | --- |
| **cl-nagoya/ruri-v3-30m / 130m / 310m** | 37M・256 次元 / 132M・512 / 315M・768。8192 トークン | Apache 2.0 | JMTEB 平均 74.51 / 76.55 / 77.24 (カード) | 第三者の ONNX あり (130m: fp32 529MB、int8 137MB)。公式の ONNX は未確認 |
| intfloat/multilingual-e5-small / base | 118M・384 / 278M・768。512 トークン | MIT | JMTEB 69.52 / 70.12 (ruri のカードの表) | **公式の ONNX あり** (small int8 118MB) |
| Qwen/Qwen3-Embedding-0.6B | 0.6B、32〜1024 次元 | Apache 2.0 | MMTEB 64.33。JMTEB は 4B・8B の値だけ見つかった | **公式の GGUF あり** (Q8_0 639MB)。llama.cpp で動く |
| BAAI/bge-m3 | 1024 次元、8192 トークン | MIT | JMTEB は未確認 | 公式の ONNX あり (fp32 2.27GB) |
| 外す | sarashina-embedding v1/v2・jina-embeddings-v3・comsat-embed は**非商用**。EmbeddingGemma は Gemma の独自規約 (禁止用途を受け手に課す義務) | | | |

3B (画像と文の共通の埋め込み):

| モデル | 大きさ・次元 | ライセンス | 日本語 | 形式 |
| --- | --- | --- | --- | --- |
| **line-corporation/clip-japanese-base (v1)** | 197M (画像側 86M + 文側 100M)、512 次元 | Apache 2.0 | STAIR Captions R@1 0.30 (カード) | **公式の ONNX あり** (画像側・文側の 2 本 + `spiece.model`) |
| line-corporation/clip-japanese-base-v2 (2025-12) | 196M | Apache 2.0 | 日本語 4 種の平均 0.708 (siglip2-base 0.517、so400m 0.642、同じカードの表) | ONNX 無し (独自のコード)。mIV 側で変換が要る |
| llm-jp/waon-siglip2-base-patch16-256 | 375M | Apache 2.0 | 平均 75.37 (clip-japanese-base v1 は 74.65、同じカードの表) | 形式の記載なし |
| google/siglip2 | 375M / 1135M | Apache 2.0 | 学習の非英語は 10%、文は 64 トークン固定 (論文)。日本語の値は上の表で低い | 公式の ONNX なし |
| 外す | jina-clip-v2 (非商用)、MobileCLIP2 (研究用のライセンス)、rinna/japanese-clip (R@1 0.13、専用の Python パッケージ) | | | |

- 動画をそのまま埋め込めるモデル (Qwen3-VL-Embedding-2B、Apache 2.0) もあるが、2B と大きく、GGUF は第三者の変換だけで llama.cpp で落ちる報告がある。採らない。
  3B で動画を扱うときは、候補 1 と同じコマの候補を画像側で埋め込み、時刻付きで持つ。

### 4.3 mIV の中での作り (設計案)

- **実行の仕組み**: 自動タグ (§1.946) と同じく、ONNX Runtime を本体の中で使う (`ort`、DirectML、`src/ai/runtime.rs`)。新しい worker exe は作らない。
  - 検索の文の埋め込みは、検索のたびに 1 回だけで小さい。**CPU で動かす**案を推す (GPU が無い機種でも検索できる。Vulkan と 8GB の条件を付けない)。速さは未実測。
  - **文の分割 (トークナイザー) の部品が要る。** 今の依存には `tokenizers` も `sentencepiece` も無い (コードから、`Cargo.toml`)。ruri-v3・LINE CLIP はどちらも SentencePiece 系で、
    Rust の `tokenizers` crate (Apache 2.0) で `tokenizer.json` を読めるか、`spiece.model` を変換できるかは未確認。ここは V0 で最初に確かめる。
  - llama.cpp の worker で Qwen3-Embedding (公式 GGUF) を動かす案は採らない。検索のたびに worker を起こすと、Vulkan の初回準備 (画像で約 30 秒、VLM §18.3) が検索の待ちに乗るため。
- **索引の保存先**: 新しいキャッシュの DB (例: `semantic_index.db`、data_dir の下) にベクトルを f16 (または int8) の BLOB で持つ。元の文・画像から作り直せるので**キャッシュとして扱う**
  (壊れたら消して作り直す。まれな失敗は割り切り)。モデルを替えたら全部作り直す (行に `model_id` を持ち、違えば使わない)。
  - 大きさの目安 (計算): 512 次元 f16 で 1 件 1KB。10 万件で約 100MB、int8 なら約 50MB。
  - 照合は**総当たり** (全件との内積を並べる)。HNSW などの近似の索引は入れない。similar-image-search-research §3.5 の結論 (100 万件でも索引不要、線形走査で追加・削除・作り直しの複雑さが消える) と同じ判断。
    float の内積の速さは未実測 (§3.5 の計測は 2 値の hash の popcount)。
- **作り直しの印**: 3A は文の元のストア (`ai_caption.db`・`transcript.db`・`video_caption.db`) の `rev` を行に持ち、元の `rev` と違えば作り直す。`rev` は使い回されない (VLM §7) ので、
  元のストアの反映待ちの印 (`indexed`) を共有しない。印の持ち主を 1 つに保つため (Tantivy の反映の ack と、埋め込みの作り直しを同じ列で扱わない)。
  3B は画像の署名 (サイズ・更新日時) と `model_id` を持ち、違えば作り直す。
- **作る時点**: 3A は説明文・文字起こしのジョブが保存した後に、同じジョブの worker スレッドで続けて作る案と、起動時・知らせのたびに背景で差分を作る案がある。
  取り込み・コピー・復元で増えた行にも効くのは後者。3B は全部の画像が対象になるので、**利用者が始める一括のジョブ** (説明文・自動タグと同じ入口) にし、何もしていない間の自動作成はしない (VLM U5 と同じ)。
  3B の入力は一覧のサムネイル (`catalog.db`、長辺 512px の WebP、`src/catalog.rs` の `THUMB_LONG_SIDE`) を使えば元の画像を読まずに済む (サムネイルの無い項目は元の画像から作る)。
- **UI スレッドで動かさない**: 検索の文の埋め込み・ベクトルの読み込み・総当たりは、Ctrl+G の検索の worker スレッド (`global_search::run` と同じ所) で行う。モデルの読み込みも worker。
  モデルとベクトルは最初の「意味で探す」で読み、検索の窓を閉じたら捨てる (常駐させない)。
- **Tantivy の検索との並べ方**: 混ぜずに**別の探し方**にする案を推す。Ctrl+G の検索の欄に「意味で探す」の切り替えを置き、ON なら近い順に上位 (例: 500 件) を並べる。
  - 語の一致の検索は AND・OR・除外・語句の意味を持つが、埋め込みの近さには「当たり / 外れ」が無く、両方の結果を 1 つの順に混ぜると、語の一致の結果の意味 (必ず語を含む) が崩れる。
  - 結果の表示 (一覧・集約・その中を開く、search-architecture §5.3) は今の仕組みをそのまま使い、並び順だけ近さの順にする。
  - MCP の `search_items` に意味の検索を足すかは後段 (許可の「AI 説明文」チェックに従わせる)。
- **既存の機能への影響**: Tantivy の schema と `INDEX_VERSION` は変えない。Ctrl+G の今の動きは切り替えが OFF なら変わらない。モデルの取得が 1 つ増える (GitHub Releases、利用者の操作で始める)。
  `privacy.html` の「端末内に保存されるデータ」に索引を足す。

### 4.4 3A と 3B の比較

| 観点 | 3A 文の埋め込み (ruri-v3-30m〜130m) | 3B 画像と文の埋め込み (LINE clip-japanese-base) |
| --- | --- | --- |
| 対象 | 説明文・文字起こしがある項目だけ | すべての画像 (と動画のコマ)。説明文が無くてよい |
| 取得の大きさ | 約 140MB (130m の int8、第三者の値) 〜 約 40MB 級 (30m、未確認) | 約 200M パラメータ分 (fp32 で 800MB 前後、fp16 で半分の見込み。未確認) |
| 作る費用 | 文の数だけ。短い文で軽い見込み (GPU での参考値: ruri-v3-310m で 1 秒 399 文、RTX 4070・llama.cpp、第三者の記事) | 画像の数だけ。画像側 86M の推論 + サムネイルの decode (未実測) |
| 機種の条件 | CPU でも動く見込み | 作るのは DirectML (GPU が無ければ CPU で遅い)。検索の文は CPU |
| 効く例 | 「ベースボール」で「野球」の説明文、「ご飯」で「食事」の説明文、台詞の言い換え | 「雨の日の校庭」「インドの食事の場面」のような写っているものの検索。説明文を作っていない画像にも効く |
| 弱い例 | 説明文に書かれていないこと (説明文の質にそのまま縛られる) | 細かい属性・キャラクター名 (一般に弱いとされる、未検証)。画像内の文字 |
| 状態の増え方 | 索引 1 つと作り直しの印。ジョブは要らない (差分を背景で作る案) | 索引 1 つと一括のジョブ 1 種類 |

## 5. 3 つの候補の比較

費用の数値は、断りが無いものは画像の説明文の実測 (VLM §18、RTX 4090) と公開の情報からの見積もりで、**どれも未実測**。

| 観点 | 候補 1 動画のコマの説明文 | 候補 2 動画をそのまま入力 (同じ Qwen3.5-4B) | 候補 3A 文の埋め込み | 候補 3B 画像と文の埋め込み |
| --- | --- | --- | --- | --- |
| 追加の取得 | なし (既存の 3.4GB を使う) | なし (mmproj の対応は未確認) | 約 40〜140MB | 数百 MB |
| 処理の時間 | 1 時間の動画で推論 約 3 分 (120 コマ × 1.4 秒) + コマの取り出し (未実測) | 区間の数次第で候補 1 と同じ桁の見込み | 文の数に比例し軽い見込み | 画像の数に比例。1 枚は説明文よりずっと軽い見込み |
| VRAM・機種 | 8GB 以上、Vulkan (今の説明文と同じ) | 同左 (文脈を広げると増える) | CPU でも動く見込み | 作るのは DirectML 推奨、検索は CPU |
| 作る範囲 | 利用者が選んだ動画 | 同左 | 説明文・文字起こしがある項目 | 利用者が選んだ範囲 (全体も可) |
| 効果 | 動画が映像の内容の**語**で見つかる (今は台詞だけ) | 候補 1 に加え、動き・出来事も書ける見込み | 言い回しの違いを越える (説明文・文字起こしの範囲で) | 説明文が無くても内容で見つかる。言い回しも越える |
| 新しく作るもの | コマの取り出しの切り出し、`video_caption.db`、ジョブの対象の追加、左パネルの表示 | 候補 1 + worker の C++ (複数コマ・動画の印)・プロトコル 3 | トークナイザー、ONNX のモデル、索引、作り直しの印、検索の切り替え | 3A のほぼ全部 + 一括のジョブ |
| 既存の機能への影響 | 小さい。worker・Tantivy の schema は変えない見込み (§2.6) | worker を変えるので VLM と ASR の両方の回帰確認 | Ctrl+G に切り替えが 1 つ増える。schema は変えない | 同左 + ジョブの種類が 1 つ増える |
| 主な未確認 | 似たコマの判定のしきい値、取り出しの時間 | b12032 の build で 2 コマまとめが動くか | トークナイザーを Rust で読めるか、日本語の短い文での質 | 日本語の質 (R@1 0.30 は高くない)、作る時間 |

### 5.1 要望の例への当てはまり (見込み、未実測)

| 例 (>>202) | 候補 1 | 候補 3A | 候補 3B | 既存 |
| --- | --- | --- | --- | --- |
| 雨の日の校庭の野球の試合 (動画) | 説明文に「野球」「校庭」が出れば語の一致で見つかる。「雨」はコマに写れば | 候補 1 の説明文の言い回しが違っても見つかる | 動画のコマを埋め込めば見つかる見込み | 台詞で「野球」と言っていれば文字起こしで見つかる |
| インドのガイドさんと食事しているところ | 「食事」は写る。「インド」「ガイド」はコマだけでは分からないことが多い (台詞・字幕が頼り) | 文字起こしと説明文の両方に効く | 「インド」は背景次第 | 文字起こし |
| ネットで保存したアニメのキャラクターの画像 | — (画像) | 説明文にキャラクター名が出るかは、モデルがそのキャラクターを知っているか次第 (未確認、§1.1154) | キャラクター名は弱いとされる (未検証) | **自動タグ (§1.946、haruka-tagger) がキャラクター名を出す**。Ctrl+T・タグの検索で探せる |

## 6. 推奨

1. **最初に作るのは候補 1。** 新しいモデル・worker の変更なしで、動画の映像を今の Ctrl+G・Ctrl+F・MCP の検索に乗せられる。保存・反映・表示は文字起こしと同じ形で、
   既存の仕組み (派生テキストの反映、表示用キャッシュ、`STORES`) の一覧に 1 つ足す形になる。コマの選び方は「10 秒おきの候補 + 似たコマを飛ばす + 上限」(§2.3 の D)。
   始める前に、開発側の素材で §2.8 の確認をする (GPU の計測は統括に相談してから)。
2. **候補 2 は、候補 1 の後の改善として残す。** 同じモデルで動画の入力ができることは分かったが、worker の変更と両役割の回帰確認が要り、固定版の llama.cpp で動くかが未確認。
   要望の例は 1 コマで写る内容が中心で、動きの説明は必須ではない。保存の形は候補 1 と同じにできるので、後から移れる。
3. **候補 3 は候補 1 と独立に価値があり、別の段として設計する。** 3A と 3B のどちらにするか (または両方) は利用者に決めてもらう (§7 Q3)。
   設計担当の見立て: 要望の「タグも説明文も無い状態で探す」に直接効くのは 3B。ただし日本語の質の公開の値は高くなく (clip-japanese-base v1 R@1 0.30)、
   作る範囲 (全体を一括で作るか) の判断も要る。3A は対象が説明文のある項目に限られるが、作る仕組みが軽く、文字起こしの言い換えにも効く。
   どちらも、決める前に開発側の小さな比較 (V0 相当: 開発用の素材で、言い換えた検索の文が当たるか) をする価値がある。
4. 要望の 3 つ目の例 (アニメのキャラクター) は、自動タグ (§1.946) のキャラクター名で探すのが今の最短。回答で案内できる (動画は対象外)。

## 7. 利用者に決めてもらう事項

| # | 問い | 選択肢 | 設計担当の推し |
| --- | --- | --- | --- |
| Q1 | 候補 1 (動画のコマの説明文) を作るか、どの版を目指すか | 作る (版を決める) / 保留 | 作る。版は利用者の判断 |
| Q2 | 動画の説明文の左パネルの見せ方 (§2.6) | (a) 「映像」のタブを足す / (b) 文字起こしのタブに時刻順に混ぜる | (a)。行の数が別々で、2 時間の配信でも埋もれない |
| Q3 | 言い回しに強い検索 (候補 3) の方式 | 3A 文の埋め込み / 3B 画像と文の埋め込み / 両方 / 今は作らない | 決める前に開発側の小さな比較をする。1 つだけなら 3B |
| Q4 | 3B を選ぶ場合、作る範囲 | 利用者が選んだ範囲 (説明文と同じ一括のジョブ) / お気に入り全体を一括 / 何もしていない間に自動 | 利用者が選んだ範囲 (U5 と同じく自動作成はしない) |
| Q5 | 3A を選ぶ場合、作る時点 | 説明文・文字起こしのジョブの続き / 起動時・変更の知らせで背景で差分を作る | 背景で差分 (取り込み・コピー・復元にも効く)。CPU の軽い処理で、前面の操作と取り合わない作りにする |
| Q6 | 候補 1 の確認 (§2.8) と候補 3 の比較 (§6 の 3) を開発側で GPU を使って行ってよいか | 行う (統括の調整のうえ `run-heavy.ps1 -Gpu`) / 待つ | 行う。利用者が画像生成で GPU を使っていない時間に |
| Q7 | 候補 1 で、索引の欄を増やして `INDEX_VERSION` を 13 に上げる必要が出た場合 (§2.6) | 上げてよい (更新後の初回起動で索引を作り直す) / 上げない形に限る | 上げない形 (既存の `ai_caption_text` を使う) を先に試す |

まれな失敗 (ディスクの書き込み失敗・worker の異常終了・キャッシュの破損) は、既定の割り切り (ログ + 通知、キャッシュは作り直し) とし、ここでは問わない。

## 8. 確かめていないこと

- 実行時の値 (コマの取り出しの時間、動画のコマでの説明文の質、埋め込みの速さと質) はすべて未実測。
- `MTMD_VIDEO` OFF の b12032 の build に、Qwen 系の 2 コマまとめが入るか。配布中の mmproj が動画の入力に対応しているか。
- ruri-v3・LINE CLIP のトークナイザーを Rust (`tokenizers` crate など) で読めるか。
- ingest が `SourceKind` ごとに 1 つのストアだけを読む作りかどうか (§2.6)。
- 動画の非破壊回転を説明文の入力に当てるべきか (§2.5)。

## 9. 出どころ (公開の情報、2026-12-18 に調査用サブエージェントが確認)

- Qwen3.5-4B: [モデルカード](https://huggingface.co/Qwen/Qwen3.5-4B)、[config.json](https://huggingface.co/Qwen/Qwen3.5-4B/raw/main/config.json)、
  [video_preprocessor_config.json](https://huggingface.co/Qwen/Qwen3.5-4B/raw/main/video_preprocessor_config.json)。Qwen3-VL の補助ライブラリ
  [vision_process.py](https://raw.githubusercontent.com/QwenLM/Qwen3-VL/main/qwen-vl-utils/src/qwen_vl_utils/vision_process.py)
- llama.cpp: [PR #24269 mtmd : add video input support](https://github.com/ggml-org/llama.cpp/pull/24269)、
  [PR #21858 frame merge for qwen-vl-based models](https://github.com/ggml-org/llama.cpp/pull/21858)、
  [tools/mtmd/CMakeLists.txt (master)](https://raw.githubusercontent.com/ggml-org/llama.cpp/master/tools/mtmd/CMakeLists.txt)、
  [mtmd-helper-video-ffmpeg.cpp (master)](https://raw.githubusercontent.com/ggml-org/llama.cpp/master/tools/mtmd/mtmd-helper-video-ffmpeg.cpp)、
  [mtmd.h (b12032)](https://raw.githubusercontent.com/ggml-org/llama.cpp/b12032/tools/mtmd/mtmd.h)、[mtmd-helper.h (b12032)](https://raw.githubusercontent.com/ggml-org/llama.cpp/b12032/tools/mtmd/mtmd-helper.h)
- ほかの VLM: [Gemma 4 E4B](https://huggingface.co/google/gemma-4-E4B-it)、[InternVL3.5-4B](https://huggingface.co/OpenGVLab/InternVL3_5-4B)、
  [MiniCPM-V 4.6](https://huggingface.co/openbmb/MiniCPM-V-4.6)、[SmolVLM2-2.2B](https://huggingface.co/HuggingFaceTB/SmolVLM2-2.2B-Instruct)、
  [Phi-4-multimodal](https://huggingface.co/microsoft/Phi-4-multimodal-instruct)、[GLM-4.6V-Flash](https://huggingface.co/zai-org/GLM-4.6V-Flash)
- 文の埋め込み: [ruri-v3-310m](https://huggingface.co/cl-nagoya/ruri-v3-310m)、[ruri-v3-130m の第三者 ONNX](https://huggingface.co/Teradata/ruri-v3-130m/tree/main/onnx)、
  [multilingual-e5-small の ONNX](https://huggingface.co/api/models/intfloat/multilingual-e5-small/tree/main/onnx)、
  [Qwen3-Embedding-0.6B-GGUF](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF)、[bge-m3](https://huggingface.co/BAAI/bge-m3)、
  [sarashina-embedding-v2-1b](https://huggingface.co/sbintuitions/sarashina-embedding-v2-1b)、[jina-embeddings-v3](https://huggingface.co/api/models/jinaai/jina-embeddings-v3)、
  [EmbeddingGemma-300m](https://huggingface.co/google/embeddinggemma-300m)、[Gemma Terms](https://gemma.ai/resources/terms/)、
  GPU での速さの参考 (第三者の記事): [mypcrig](https://mypcrig.com/blog/local-llm-embedding-model-comparison-2026/)
- 画像と文の埋め込み: [clip-japanese-base](https://huggingface.co/line-corporation/clip-japanese-base)、[clip-japanese-base-v2](https://huggingface.co/line-corporation/clip-japanese-base-v2)、
  [waon-siglip2-base](https://huggingface.co/llm-jp/waon-siglip2-base-patch16-256)、[SigLIP 2 論文](https://arxiv.org/html/2502.14786v1)、
  [jina-clip-v2](https://huggingface.co/jinaai/jina-clip-v2)、[Qwen3-VL-Embedding-2B](https://huggingface.co/Qwen/Qwen3-VL-Embedding-2B)
