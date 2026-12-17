# 内蔵の小さな LLM でヘルプの質問に答える — 調査と設計の下書き (§1.1124)

Status: 机上の調査と設計の下書き (2026-12-17、ClaudeCode) のあと、同じ日に**開発機で 1 回目の試験をした** (§9、
利用者の了承を統括経由で受けた。新しい取得なし、製品の外)。実装・公開は決まっていない。§0〜§8 の数字は、出典を書いた公開情報、mIV の過去の計測記録
([local-vlm-caption-plan.md](local-vlm-caption-plan.md) §18、観測者は記録に書かれた担当)、またはそこからの**推定**のどれか。
§9 の数字は ClaudeCode が試験のスクリプトで取った記録。
推定には「推定」と書く。

関連: [next-release-backlog.md](next-release-backlog.md) §1.1124、保留側 [backlog-on-hold.md](backlog-on-hold.md) §1.1099、
[local-vlm-caption-plan.md](local-vlm-caption-plan.md) (llama.cpp worker・Qwen3.5-4B の採用・VRAM の実測)、
[local-asr-transcript-plan.md](local-asr-transcript-plan.md) (同じ worker の文字起こし役割)、
[ai-colorize-1020-plan.md](ai-colorize-1020-plan.md) (Sana の 60 秒の解放)、[ask-ai-help-plan.md](ask-ai-help-plan.md)。

## 0. 要約

- **動かす仕組みは、すでに製品にある llama.cpp の worker (`mimageviewer-vlm.exe`、Vulkan) に「文章だけの役割」を足す案を推す。**
  ONNX Runtime GenAI (DirectML) は、DirectML が保守だけの扱いになり GenAI 用途は対象外と案内されているため採らない (§2)。
- **最初に試すモデルは Qwen3.5-4B (Apache-2.0)。** AI 説明文が配布している mIV 量子化版 (Q4_K_M、2.78GB、
  mIV の日本語マニュアルで imatrix を作ったもの) をそのまま使える。説明文の追加パックを入れた利用者には追加の取得が要らない。
  比較の相手は日本語特化の LLM-jp-4 8B と、同じ系列の Qwen3.5-9B (§1)。
- **8GB の GPU での見込み (推定)**: Qwen3.5-4B の文章だけの使用で GPU メモリ約 3.2〜3.8GiB。表示用と OS の分を足しても
  6GB 前後に収まる見込み。AI 補正「高品質」の組 (実測 2.4GiB) が読み込まれたままだと 8GB の境目に近づく。
  AI 着色 (Sana) は約 10GB を要するので、もともと 8GB 機では動かず、取り合いにならない (§3)。
- **ヘルプとの組み合わせ**: MCP の `search_help` と同じマニュアルの索引 (ビルド時に `htdocs/mimageviewer/manual` から生成) を
  本体からも使えるようにする。質問 → (LLM が検索語を出す) → 節を検索 → 上位の節の本文を LLM に渡して答えさせ、
  出典の節を表示する。今の `search_help` は空白区切りの語の AND 一致なので、日本語の文のままでは当たらない。
  検索語の作り方が品質の要になる (§4)。
- **最初の試験は、開発機に残っている V0 のファイルで始められる (新しい取得なし)**。実行には利用者の了承が要る (§6)。
- **1 回目の試験の結果 (2026-12-17、§9)**: 4B は文章だけで GPU メモリ 2.99GiB (4090 の実測)、30 問のうち 21 問が
  使える答え (ClaudeCode の採点)。9B は 5.46GiB で 18 問と、4B より良くなかった。今の `search_help` の AND の規則は
  LLM の検索語でも 4/28 しか当たらず、**文字 2-gram の BM25 + LLM の検索語で上位 5 に 23/28**。
  失敗の大半は検索で正しい節が抜粋に入らなかった問いで、答えが無いと作り話に流れることがある (「Mac でも使えます」)。

## 1. 候補のモデル

### 1.1 表 (2026-12-17 時点の公開情報)

大きさは 4 ビット (Q4_K_M など) の GGUF の重みのファイルの大きさ。「開発機」は V0 で取得済みで `G:\home\vlm-eval\models\` にあるもの。

| モデル | ライセンス | パラメータ | 4 ビットの重み | 文脈長 (公称) | 日本語の質の手がかり | 所見 |
| --- | --- | --- | --- | --- | --- | --- |
| **Qwen3.5-4B** | Apache-2.0 [1] | 言語部 4B (画像部品込みで約 5B) [1] | **2.78GB** (mIV 量子化版、配布済み) / 2.74GB (unsloth) — 開発機にあり | 262,144 [1] | Nejumi 4 の 10B 未満で 0.711 の首位とする記事あり。ただしどの大きさか書かれておらず、二次情報 [3] | **第一候補**。既存の worker・配布・ライセンス表示をそのまま使える。考える出力 (thinking) が既定で ON なので、テンプレートで切る (`enable_thinking: false`) [1] |
| **Qwen3.5-9B** | Apache-2.0 [2] | 9B | 5.68GB (unsloth) — 開発機にあり | 262,144 (同系列) | 説明文の V0 では 4B と差が見えなかった (画像の用途、§18.6) | 8GB 機では重みだけで 5.3GiB。表示・OS と合わせると境目。4B と答えの質に差があるかを確かめる比較用 |
| **LLM-jp-4 8B instruct** | Apache-2.0 (二次情報 [5][6]。公式カードの表記は取得時に確認) | 8B | 約 5.0GB (第三者の GGUF [7]。公式の GGUF は thinking 版だけ [8]) | 65,536 [4] | 日本語 MT-Bench 7.54 (GPT-5.4 判定、NII 公表。同条件で Qwen3-8B 7.14、GPT-4o 7.29) [9] | 日本語特化で公表値が最もよい。8GB 機では 9B と同じく境目。量子化は第三者のもの (公式は safetensors) |
| **Sarashina2.2-3B-instruct** | MIT [10] | 3B | 約 2GB (推定、第三者の GGUF [11]) | 8K (Ollama の表記、二次情報) [12] | 日本語 MT-Bench 6.51 (モデルカード。同表で Qwen2.5-3B 5.68) [10] | 小さく速い見込み。ただし文脈 8K はマニュアルの節を複数渡すと窮屈。判定に使ったモデルが LLM-jp-4 の公表値と同じとは限らないので、数字は直接比べない |
| Nemotron Nano 9B v2 Japanese | NVIDIA Open Model License [13] | 9B (Mamba との混成) | 約 5.5〜6GB (推定、第三者の GGUF [14]) | 未確認 | Nejumi 4 の 10B 未満で 1 位とする記事 (二次情報、数値なし) [3] | ライセンスが独自で、再配布・派生の条件を精読する手間が要る。今回は予備 |
| (除外) Gemma 4 E4B | Apache-2.0 [15] | 埋め込み込みで約 8B | 4.59GB (Q4_0) — 開発機にあり | 128K [15] | — | V0 で考える出力が漏れて出力が安定しなかった (local-vlm-caption-plan §18.3)。今回は外す |

除外したもの: 27B 級を 1.8 ビット程度に圧縮したもの (きっかけの投稿) は、8GB 機では重みだけで約 6GB になり、表示と OS の分で
はみ出す見込み。強い圧縮で日本語の質が落ちやすい点も未確認のまま。Llama 系の派生 (Swallow 8B・ELYZA など) は Llama の
利用規約が付き、Apache-2.0 / MIT の候補より条件が重いので後回し。LFM2.5-JP は独自ライセンス (年商による制限、
local-vlm-caption-plan §3.1 と同じ理由) で外す。

### 1.2 Qwen3.5-4B を第一候補にする理由

- **取得がほぼ要らない。** 説明文の追加パック (`src/vlm_addon.rs`、`qwen3.5-4b-miv-q4km-*`) と同じ GGUF を使える。
  文章だけなら画像用部品 (mmproj、0.67GB) は読み込まない。追加パックを入れていない利用者でも、本体の GGUF 1 つ (2.78GB) で足りる。
- **mIV 量子化版は、mIV の日本語マニュアルの本文で imatrix を作ってある** (local-vlm-caption-plan §21.7.1、
  `calibration-miv-manual-ja.txt`)。ヘルプの用途 (マニュアルの語彙) に偏った量子化で、たまたま好都合。効果は未確認。
- ライセンス (Apache-2.0) の表示は、すでに「バージョン情報」(`src/ui_dialogs/about.rs`) にある。
- 文脈長が長く (262K)、Qwen3.5 は注意の層が一部だけの混成構造なので、文脈を保持するメモリが小さい
  (9B の 8,192 トークンで 306MiB の実測、local-vlm-caption-plan §18.2)。マニュアルの節を多めに渡せる。

## 2. 動かす仕組みの比較

| 案 | GPU | 配布の大きさ | ライセンス | 所見 |
| --- | --- | --- | --- | --- |
| **A. 既存の `mimageviewer-vlm.exe` (llama.cpp b12032、Vulkan) に文章の役割を足す** | Vulkan (NVIDIA / AMD / Intel を 1 本で) | **追加 0** (exe は今 48.5MB で同梱済み) | MIT (llama.cpp / ggml、表示済み) | **推奨**。下の理由 |
| B. llama.cpp の CUDA 版の worker を別に持つ | NVIDIA だけ | CUDA の実行時 DLL (cuBLAS など) で数百 MB 規模 (推定) | MIT + NVIDIA の再配布条件 | V0 では 4B の速さが Vulkan とほぼ同じ、9B で CUDA が約 12% 速い程度 (local-vlm-caption-plan §18.1)。配布の増加に見合わない |
| C. `llama-server` を子プロセスにして HTTP で呼ぶ | 同 A | 同 A | 同 A | 不採用。PC 内の他プロセスから届く口ができる (local-vlm-caption-plan §4 案 A の判断と同じ) |
| D. ONNX Runtime GenAI + DirectML | DirectML | GenAI の DLL + ONNX 形式の int4 モデル (Qwen3.5-4B で 3GB 前後の見込み、推定) | MIT | 採らない。Microsoft は DirectML を保守だけ (sustained engineering) とし、新機能は Windows ML へ移したと案内している [16]。Windows ML の対応表は DirectML を legacy とし「GenAI の用途は今は対象外」と書いている [17]。GenAI は 0.x のプレビュー版 [18]。Qwen3.5 の新しい演算 (Gated DeltaNet) は WebGPU・CUDA 向けに足された記録はあるが [19][20]、DirectML 向けは見つからなかった。今の `ort` (2.0.0-rc.15) とは別の binding も要る |
| E. ONNX Runtime GenAI + Windows ML (各社の実行部品) | 各社の EP (Windows ML が取得・管理) | Windows ML 側の取得に依存 | MIT + 各社 | 将来の候補。プレビューで、mIV の今の ONNX Runtime の配布 (DirectML / TensorRT の固定版) と二重になる。今回は追わない |

案 A を推す理由:

- 推論の部品・Vulkan の device 選び (DXGI の LUID との突き合わせ、`src/ai/vlm_worker.rs`)・匿名パイプの枠 (`worker_transport.rs`)・
  署名済みの配布・失敗時の扱いがすでにある。文字起こし (`--asr-serve`) と同じく、起動の引数で役割を分けて 1 プロセス 1 役割にする
  (`crates/vlm-worker/src/main.cpp` の `--serve` / `--asr-serve` に `--chat-serve` を足す形)。
- 文章の生成は `libllama` だけで足り、`libmtmd` (画像) は使わない。llama.cpp の版 (b12032) は Qwen3.5 を読めることが V0 で確かめてある。
- 説明文と同じ GGUF・同じ版・同じ GPU の方式なので、「どの GPU 方式で答えが変わるか」の組み合わせが増えない。
- CPU だけの PC: ggml の CPU の部品は同じ exe に入っている (推定。ビルド設定で確かめる)。ただし説明文 (U7) と文字起こし (U2) は
  「GPU 必須、CPU では動かさない」と決めている。ヘルプも同じにするかは利用者の判断 (§5 の U-H3)。

## 3. 8GB の GPU での見込み

### 3.1 GPU メモリ (推定)

根拠は local-vlm-caption-plan §18 の実測 (RTX 4090、llama.cpp b12032 Vulkan、画像の説明文の用途)。

- Qwen3.5-4B Q4_K_M + 画像用部品、文脈 8,192: プロセスのピーク 4.02〜4.34GiB (§18.1)。
- 9B の内訳 (§18.2): 重み 4,861MiB、文脈 306MiB、計算用 120MiB、画像用部品 876 + 248MiB。

ここから、**文章だけ (画像用部品なし)** の見積もり:

| モデル | 文脈 8K | 文脈 16K | 根拠 |
| --- | --- | --- | --- |
| Qwen3.5-4B | 約 3.2〜3.5GiB | 約 3.4〜3.8GiB | 4B の実測ピークから画像用部品 (重み 0.63GiB + 計算用 0.2GiB 前後) を引き、文脈の分を足した推定 |
| Qwen3.5-9B | 約 5.4GiB | 約 5.7GiB | 9B の内訳から画像用部品を引いた推定 |
| LLM-jp-4 8B | 約 5.5GiB | 約 6.0GiB 以上 | 重み 5.0GB + 通常の注意層の文脈 (層の数・head の構成からの推定で、16K で 1GiB 前後になり得る)。未確認 |

8GB 機での合計の見込み (推定): LLM + 表示用テクスチャ (典型 0.4〜1.0GiB、上限は検出 VRAM の 50% = 4GB) + OS と画面 (1GB 前後と仮定)。

| LLM | AI 補正なし・「軽量」(実測 0.79GiB) | AI 補正「高品質」の組が読み込み済み (実測 2.41GiB) |
| --- | --- | --- |
| Qwen3.5-4B (約 3.5GiB) | 約 5〜6.3GiB で収まる見込み | 約 6.8〜7.9GiB で境目 |
| 9B / 8B 級 (約 5.5〜6GiB) | 約 7〜8.8GiB で境目〜超える | 超える |

- **AI 着色 (Sana) は、公開文書の目安で専用メモリ約 10GB 以上** (ai-colorize-1020-plan、増加量の計測約 7.7GB)。
  8GB 機ではもともと使えないので、8GB 機での取り合いは AI 補正 (アップスケール・ノイズ除去) と表示用テクスチャだけになる。
  12GB 以上の機種では、着色を使った直後に LLM を使うと重なり得るが、Sana は 60 秒使わないとセッションを解放する
  (`src/ai/sana_colorize/service.rs` の `SANA_SESSION_IDLE_RELEASE`)。
- AI 補正のモデルは一度読み込むと降ろさない (`src/ai/runtime.rs` の `sessions`、local-vlm-caption-plan §18.4)。
  8GB 機で「高品質」を使った後は 2.4GiB が残る。

### 3.2 速さ (公開の計測値と、そこからの推定)

公開の計測値 (llama.cpp の Vulkan の比較表 [21]、Llama 2 7B Q4_0 = 重み約 3.6GiB、`llama-bench` pp512 / tg128):

| GPU | 入力の処理 (トークン/秒) | 生成 (トークン/秒) |
| --- | --- | --- |
| RTX 3060 (12GB) | 1,816〜2,013 | 76〜81 |
| RTX 3060 Ti (8GB) | 2,361〜2,645 | 87〜90 |
| RTX 3070 (8GB) | 2,113 | 79 |
| RTX 4060 Mobile (8GB) | 2,136〜2,358 | 60 |
| Radeon RX 7600 (8GB) | 1,167〜1,353 | 58〜61 |
| Radeon RX 6600 (8GB) | 759〜805 | 51〜53 |
| Intel Arc A750 (8GB) | 1,076 | 43 |

- 生成の速さはおおむね「メモリ帯域 ÷ 重みの大きさ」で決まる。Qwen3.5-4B (2.78GB) は上の 7B (3.6GiB) より軽いので、
  **8GB の単体 GPU で毎秒 50〜100 トークン程度** (推定)。日本語は 1 トークンが 1〜1.5 文字前後なので、300 字の答えは数秒。
  ただし Qwen3.5 は混成構造で、上の表の Llama 2 と同じ比率になるかは未確認。
- **最初の語までの時間** は、渡すマニュアルの節の長さで決まる。節 5 つで日本語 5,000〜8,000 字 (約 4,000〜7,000 トークン、推定) を
  渡すと、8GB の単体 GPU (入力処理 毎秒 1,000〜2,500) で **2〜7 秒** (推定)。ほかに、worker の起動とモデルの読み込みに
  4〜7 秒 (V0 の実測、4090)、**初めて使うときの Vulkan の準備に約 30 秒** (V0 の実測、説明文の最初の 1 枚、§18.3) がかかり得る。
- **内蔵 GPU** (Radeon 780M・Intel Arc 140V など): 公開の比較表には見つからなかった [21]。Arc 140V の Windows での報告に
  入力・生成とも毎秒 20 トークン台というものがあるが、モデルの大きさが書かれておらず比べられない [22]。
  メモリ帯域 (DDR5 の 2 チャネルで 80〜120GB/s) からの推定で、4B の生成は毎秒 15〜25 トークン、入力の処理は毎秒 100〜400 で、
  **最初の語まで 10〜60 秒** になり得る (推定)。渡す節を減らせば短くなる。
- **CPU だけ**: 生成は帯域で内蔵 GPU と同程度 (毎秒 10〜20、推定) だが、入力の処理が遅く (8 コアで毎秒 30〜100、推定)、
  **最初の語まで 1〜3 分** になり得る。ヘルプの用途では実用の外の見込み。

## 4. ヘルプとの組み合わせ (設計の下書き)

### 4.1 今のマニュアルの検索 (コードで確認)

- `crates/mcp-server/build.rs` が `htdocs/mimageviewer/manual/*.html` を読み、`help_build.rs` で節ごとに分けて
  `bundled_help.rs` を生成し、`crates/mcp-server/src/help.rs` が `include!` する。**本体 (core) はこの索引を持っていない**
  (MCP の exe だけ)。
- 規模 (開発機の生成物から数えた): 節 1,320、本文の合計約 94 万字、節の中央値 411 字、90% 点 1,411 字、最大 12,518 字。
  1 つの部分 (part) は 12,000 字まで (`MAX_PART_CHARS`)。
- `search_help` は、問い合わせを**空白で区切った語 (最大 8 語) の AND**で、見出し・ページ名・本文の部分一致を見て、
  (見出しの一致数, ページ名の一致数, 本文の出現数) の順で並べる。日本語の文 (「サムネイルを大きくするには？」) は 1 語になり、
  ほぼ当たらない。外部の AI アプリは自分で検索語を作ってから呼んでいる。

### 4.2 流れの案

1. 質問を受ける。
2. **検索語を作る**: (a) LLM に「マニュアルを引くための語を 3〜6 個、JSON で」と出させる (llama.cpp の文法で形を固定、
   説明文の `caption-grammar.h` と同じ手)。(b) または LLM を使わず、文字の 2-gram で節を採点する検索 (BM25 など) を本体に足す。
   最初の試験では (a) と (b) の両方を比べる。(a) は 1 回分の生成の時間が増え、(b) は検索の実装が増える。
3. 語ごとに検索し、節の候補を合わせて上位 N (例: 5) を取る。節の本文を文脈の上限 (例: 8,000 トークン) に収まるだけ渡す。
4. 決まった指示 (「渡した節にあることだけで答える。無ければ『マニュアルに見つかりません』と答える。操作の名前はマニュアルの
   表記のまま」) と節と質問で答えを生成する。考える出力は切る。
5. 答えの下に、使った節の見出しを出し、押すとマニュアルのその節を開く (答えの確かめ方を利用者に渡す)。

- 索引の置き場所: `help_build.rs` と `help.rs` の検索部分を小さな共有 crate に移し、MCP と本体の両方から使う
  (同じ版のマニュアルを 1 か所で生成する。「1 つの意味を 2 か所に書かない」)。
- 設定・表示の状態 (get_settings 相当) を LLM に渡すかは後回し。最初はマニュアルだけに答えさせる。
- 会話の履歴は持たない (1 問 1 答) 案を先に試す。状態が減り、文脈も短く済む。

### 4.3 GPU の排他の乗せ方 (状態を減らす検討)

利用者の目標は「AI 着色・アップスケールなどとの排他でよい」。CLAUDE.md の「状態の組み合わせを減らす」に沿って、先に単純な形を検討する。

- **案 H1 (推す): AI ヘルプの窓をモーダルにし、worker の寿命を窓に合わせる。** 窓を開くと worker を起動してモデルを読み込み、
  閉じると worker を終える。窓が開いている間は他の操作 (画像を開く・移動など) を受け付けないので、新しい AI 補正・着色の要求が
  起きない。これで「排他」が、割り込み・再開の仕組みなしに成り立つ。
  - 足りない点: 開く前に読み込まれていた AI 補正のモデル (最大 2.4GiB) と、60 秒以内に使った Sana のセッションは残る。
  - 8GB 機の対策の候補: (i) 割り切る (VLM の U1 と同じ。「高品質」の後は遅くなり得るとマニュアルで案内)。
    (ii) 窓を開くときに AI 補正のセッションを降ろす (`runtime.rs` には `unload_model` があり、今は BiRefNet の更新だけが使う)。
    次に AI 補正を使うときに読み込み直す (数秒)。窓はモーダルなので、降ろしている間に AI 補正の要求は来ない前提だが、
    先読みの AI 補正が実行中の場合や Remote の AI がどうなるかは未確認で、**所有境界・非同期の設計なので実装前に独立レビューを受ける**。
  - モーダルが重いと感じるなら、窓を閉じずに裏へ回せる形も考えられるが、状態が増えるので最初は採らない。
- 案 H2: worker を常駐させ、使わない時間で降ろす (Sana の 60 秒と同じ形)。質問のたびの読み込みが減るが、
  「読み込み済みで待機中」の状態ができ、AI 補正・着色との取り合いを考える必要が出る。説明文の R2 (常駐させない) にも反する。
- 案 H3: 1 問ごとに worker を起動して終える。最も単純だが、毎回 4〜7 秒の読み込みが乗る。H1 の窓の寿命で十分なら不要。
- 判定: 説明文と同じく、**VRAM の総量 (専用メモリ) と Vulkan の有無だけで使える・使えないを決め、空き VRAM で挙動を変えない**
  (`vlm_worker.rs` の `MIN_VRAM_BYTES` = 7.5GiB と同じ判定を使えるかは、8GB 機で LLM 単体が 4GiB 弱で済むなら、境目を下げられる。
  試験の後で決める)。
- 説明文の作成ジョブ・文字起こしのジョブが動いているときは、同じ GPU を使う。H1 の窓を開くときに「作成中のジョブがあります」と
  出すか、同時に動かして遅さを割り切るか (VLM・ASR はどちらも同時に動かす方針、local-asr-transcript-plan §11)。

## 5. 利用者の判断が要る点 (試験の後)

| # | 問い | 調査の時点の見立て |
| --- | --- | --- |
| U-H1 | モデル: Qwen3.5-4B (説明文と共用、取得 2.78GB) か、日本語特化の 8B (取得 5GB、8GB 機では境目) か | 試験の答えの比較で決める。差が小さければ 4B |
| U-H2 | AI 補正との排他: 割り切る (H1-i) か、窓を開くときに AI 補正のモデルを降ろす (H1-ii) か | 8GB 機での実測の後 |
| U-H3 | GPU の無い PC・内蔵 GPU の PC で使えるようにするか | 説明文 (U7)・文字起こし (U2) は GPU 必須。内蔵 GPU は最初の語まで数十秒の見込みで、案内つきで使えるようにするかを判断 |
| U-H4 | 答えの質の基準 (どの程度の正答で出すか) | 試験の答えの例を見て |

## 6. 次に試すこと (利用者の了承を得てから)

### 6.1 取得なしでできる最初の試験 (実行の了承だけ)

開発機の `G:\home\vlm-eval\` に、説明文の V0 で取得・照合したものが残っている:

| もの | 場所 | 大きさ |
| --- | --- | --- |
| llama.cpp b12032 (Vulkan 版・CUDA 版の実行ファイル) | `G:\home\vlm-eval\bin\llama-b12032-vulkan\`、`...\llama-b12032-cuda\` | — |
| Qwen3.5-4B Q4_K_M (mIV 量子化版、imatrix あり / なし) | `G:\home\vlm-eval\models\miv-qwen3.5-4b\` | 各 2.78GB |
| Qwen3.5-9B Q4_K_M (unsloth) | `G:\home\vlm-eval\models\unsloth__Qwen3.5-9B-GGUF\` | 5.68GB |
| Gemma 4 E4B Q4_0 (参考) | `G:\home\vlm-eval\models\ggml-org__gemma-4-E4B-it-GGUF\` | 4.59GB |

試験の中身 (製品の外。`llama-cli` / `llama-bench` を開発機で実行。製品バイナリは起動しない):

1. **質問の集**: 実際のヘルプの質問を 20〜30 問 (利用者に出してもらうか、マニュアルの節から作って利用者が選ぶ)。
   5ch などの利用者の質問を使う場合も、文面は手元の試験用のファイルに置き、外部へ送らない。
2. **検索**: 各質問で §4.2 の (a) LLM の検索語、(b) 文字 2-gram の検索の両方で節を選び、正しい節が上位 5 に入るかを数える
   (正しい節は利用者か統括が付ける)。
3. **答え**: 選んだ節を渡して Qwen3.5-4B と 9B に答えさせ、目隠しの比較ページで利用者が「良い / 使える / 不可」を付ける
   (説明文の V0-5 と同じ形)。
4. **計測**: プロセスの GPU メモリのピーク、最初の語までの時間、毎秒のトークン数を、文脈 8K / 16K で測る。8GB 機を模すため、
   4090 でもプロセス単位のピークを記録する (内訳は GPU の容量にほぼ依存しない、§18.2)。

### 6.2 取得が要る試験 (取得の了承が別に要る)

| もの | 取得先 | 大きさ | 目的 |
| --- | --- | --- | --- |
| LLM-jp-4 8B instruct (safetensors → 開発機で GGUF に変換・量子化) | [llm-jp/llm-jp-4-8b-instruct](https://huggingface.co/llm-jp/llm-jp-4-8b-instruct) | 元の重み 約 16GB (BF16、推定)、変換後の Q4_K_M 約 5GB | 日本語特化との比較。第三者の GGUF [7] を使えば取得は約 5GB だが、量子化の出どころが第三者になる |
| Sarashina2.2-3B-instruct (同上) | [sbintuitions/sarashina2.2-3b-instruct-v0.1](https://huggingface.co/sbintuitions/sarashina2.2-3b-instruct-v0.1) | 元の重み 約 6〜7GB (推定)、Q4_K_M 約 2GB | 小さいモデルで足りるかの確認 (任意) |

- 取得の前に、各モデルカードのライセンスの表記 (LLM-jp-4 は公式カードの表記、Nemotron は条件の本文) を確かめる。
- 8GB の実機 (サブ PC・サブ PC2 の GPU が 8GB 級なら) での計測は、製品に組み込む段階に入るときに依頼する。

## 7. 状態を減らす検討の記録

- R-H1: 1 問 1 答。会話の履歴を持たない (最初の段)。
- R-H2: worker は窓の寿命だけ生きる (H1)。常駐・待機中の状態を作らない。
- R-H3: 窓はモーダル。答えの生成中に他の操作との組み合わせを作らない (CLAUDE.md の「長い処理はモーダル」)。
- R-H4: モデルは説明文と共用の 1 つに固定する案を先に試す。任意の GGUF は使わせない (説明文の R3 と同じ)。
- R-H5: 判定は VRAM の総量と Vulkan の有無だけ。空き VRAM で挙動を変えない。
- まれな失敗 (worker の異常終了・読み込みの失敗・VRAM 不足) は割り切り (ログ + 通知。利用者が窓を開き直す)。

## 8. 出典

公開情報の確認日はすべて 2026-12-17。二次情報 (記事・第三者のページ) は表に「二次情報」と書いた。

1. Qwen3.5-4B モデルカード (ライセンス・パラメータ・文脈長・thinking の切り方): https://huggingface.co/Qwen/Qwen3.5-4B
2. Qwen3.5-9B (local-vlm-caption-plan §17 の出典と同じ): https://huggingface.co/unsloth/Qwen3.5-9B-GGUF
3. 日本語 LLM の比較記事 (2026-04-08、05-20 更新): https://lilting.ch/en/articles/japanese-llm-options-compared
4. LLM-jp-4 8B instruct モデルカード: https://huggingface.co/llm-jp/llm-jp-4-8b-instruct
5. LLM-jp-4 8B instruct (Friendli の掲載): https://friendli.ai/models/llm-jp/llm-jp-4-8b-instruct
6. NII の発表資料 (Apache-2.0 での公開): https://www.nii.ac.jp/news/upload/nii_newsrelease_20260403.pdf
7. 第三者の GGUF (Q4_K_M 5.0GB): https://huggingface.co/mosh-hf/llm-jp-4-8b-instruct-GGUF
8. 公式の GGUF (thinking 版): https://huggingface.co/llm-jp/llm-jp-4-8b-thinking-gguf
9. NII の発表 (日本語 MT-Bench 7.54 ほか): https://www.nii.ac.jp/en/news/release/2026/0403.html
10. Sarashina2.2-3B-instruct モデルカード (MIT、日本語 MT-Bench 6.51): https://huggingface.co/sbintuitions/sarashina2.2-3b-instruct-v0.1
11. 第三者の GGUF: https://huggingface.co/yasu-oh/sarashina2.2-3b-instruct-v0.1-GGUF
12. Ollama の掲載 (8K の表記): https://www.ollama.com/MHKetbi/sbintuitions-sarashina2.2-3b-instruct-v0.1
13. Nemotron Nano 9B v2 (NVIDIA Open Model License の表記): https://build.nvidia.com/nvidia/nvidia-nemotron-nano-9b-v2
14. 第三者の GGUF (日本語版): https://gitcode.com/hf_mirrors/mmnga-o/NVIDIA-Nemotron-Nano-9B-v2-Japanese-gguf/blob/main/README.md
15. Gemma 4 E4B モデルカード (Apache-2.0、128K): https://huggingface.co/google/gemma-4-E4B-it
16. DirectML の案内 (sustained engineering、新機能は Windows ML へ): https://learn.microsoft.com/windows/ai/directml/dml-get-started
17. Windows ML の対応する実行部品 (DirectML は legacy、GenAI は対象外): https://learn.microsoft.com/en-in/windows/ai/new-windows-ml/supported-execution-providers
18. Windows ML で GenAI の ONNX モデルを動かす (0.x のプレビュー): https://learn.microsoft.com/en-us/windows/ai/new-windows-ml/run-genai-onnx-models
19. ONNX Runtime の変更 (Qwen3.5 の WebGPU 対応、または GatedDeltaNet の CUDA 対応。検索結果の要約で確認し、変更の本文は未読): https://app.semanticdiff.com/gh/microsoft/onnxruntime/commit/3ac6040064d86d8ce72a53714542b1b54269cc5c
20. 同上のもう 1 件: https://app.semanticdiff.com/gh/microsoft/onnxruntime/commit/7fe62a35ae5de31ae42f90e5b48ca197d815fbb0
21. llama.cpp の Vulkan の計測の比較 (Llama 2 7B Q4_0、pp512 / tg128): https://github.com/ggml-org/llama.cpp/discussions/10879
22. Arc 140V の Windows での報告 (モデルの大きさの記載なし): https://github.com/ggml-org/llama.cpp/issues/18946

## 9. 1 回目の試験の結果 (2026-12-17、ClaudeCode)

利用者の了承 (統括経由、2026-12-17「動かしてOKです。」) を受け、§6.1 の試験を**開発機 (RTX 4090、Core Ultra 9 285) で、
製品の外で**行った。新しい取得はしていない。製品バイナリは起動していない。観測者はすべて ClaudeCode (下のスクリプトの記録)。
GPU を使う実行はすべて run-heavy の `-Gpu` を通した。

### 9.1 やり方

- **索引**: ビルドで生成済みの `bundled_help.rs` (MCP の `search_help` と同じもの、211 ページ・1,320 節・本文約 92 万字) を
  [scripts/help-llm-eval/export_index.py](../scripts/help-llm-eval/export_index.py) で JSON に出した (置き場所 `G:\home\vlm-eval\help\index.json`)。
- **質問**: [questions.json](../scripts/help-llm-eval/questions.json) の 30 問。ClaudeCode がマニュアルを読んで作り、
  正しい節 (複数可) を付けた。うち 2 問 (印刷・クラウドへの自動バックアップ) はマニュアルに答えが無い問い。
  **質問も正しい節も ClaudeCode が付けたもので、利用者の選定はまだ受けていない** (§5 の判断材料としては仮のもの)。
- **検索** ([helpsearch.py](../scripts/help-llm-eval/helpsearch.py)):
  - `terms_and`: LLM が出した検索語で、今の `search_help` と同じ規則 (全部の語の部分一致、見出し → ページ名 → 出現数の順)。
  - `terms_or`: 同じ採点で、語が 1 つ当たれば候補にする。
  - `bigram`: 質問の文のまま、文字 2-gram (英数字は語) の BM25。見出しを 3 倍、ページ名を 2 倍に数える。
  - `hybrid`: `bigram` に、質問の文と LLM の検索語 (2 回繰り返して重みを付ける) をつないで渡す。
- **答え** ([run_help_eval.py](../scripts/help-llm-eval/run_help_eval.py)): `hybrid` の上位 4 節 (長い節は質問の語が多い
  1,400 字の窓) を合計約 4,800 字まで渡し、「抜粋だけを根拠に答える。無ければ見つからないと答える。根拠の番号を書く」と指示。
  温度 0.2、最大 400 トークン、考える段 (reasoning) は切る (説明文と同じ)。
- **動かし方** ([run-help-condition.ps1](../scripts/help-llm-eval/run-help-condition.ps1)): llama.cpp b12032 Vulkan 版の
  `llama-server` を 127.0.0.1 だけで待ち受けさせ、**画像用部品 (mmproj) なしの文章だけ**、文脈 8K、`-ngl 999`。
  GPU メモリは V0 と同じ [gpu-sample.ps1](../scripts/vlm-eval/gpu-sample.ps1) でプロセス単位のピークを取った。
- 結果の置き場所: `G:\home\vlm-eval\runs\20261217a-help-*` (`results.jsonl` に検索の順位・答え・時間)。

### 9.2 検索の結果 (答えのある 28 問)

| 方式 | 1 位に正解 | 上位 3 | 上位 5 | 上位 5 に正しいページ |
| --- | --- | --- | --- | --- |
| 今の `search_help` に質問の文をそのまま渡す | 0 | 0 | 0 | 0 |
| `terms_and` (4B の検索語、今の規則) | 3 | 4 | 4 | 6 |
| `terms_or` (4B の検索語) | 8 | 12 | 15 | 18 |
| `bigram` (LLM なし) | 12 | 19 | 21 | 26 |
| **`hybrid` (4B の検索語 + bigram)** | **16** | **22** | **23** | 24 |
| `hybrid` (9B の検索語 + bigram) | 15 | 23 | 24 | 25 |

- **今の AND の規則は、LLM に検索語を作らせても使えない** (4/28)。LLM は「設定」「画像」「mIV」のような
  広い語や、マニュアルに無い言い回し (「画像の移動先」) を混ぜるので、全部の語の一致はほぼ成り立たない。
- **文字 2-gram の BM25 だけで上位 5 に 21/28**。LLM の検索語を足すと 23/28 (4B)・24/28 (9B)。9B の検索語は
  JSON の配列として崩れることがあった (24/30 だけ正しい形、4B は 30/30)。
- 上位 10 にも入らなかったのは、質問とマニュアルの言葉がずれる問い: 「設定を新しい PC に移したい」(マニュアルは
  「設定の復元」「環境設定の書き出し」)、「動画が真っ黒のまま」(トラブルシューティングの「動画再生の問題」)、
  「画像をまとめて別のフォルダへ移動」(「ファイルを整理する」)。§9.5 の 2 段の方式はこれを狙う。

### 9.3 答えの質 (ClaudeCode の採点、目隠しではない)

ClaudeCode が答えを読み、マニュアルの本文と照らして付けた。○ = 正しく使える、△ = 一部が違う・要点が欠ける、
× = 誤り (無い機能やメニューを作る)、無答 = 「見つからない」と答えた。**利用者の目隠しの比較はまだ**。

| モデル | ○ | △ | × | 無答 | 答えの無い 2 問を「見つからない」と答えた |
| --- | --- | --- | --- | --- | --- |
| Qwen3.5-4B (mIV 量子化版 Q4_K_M) | 21 | 3 | 2 | 2 | 2/2 |
| Qwen3.5-9B (unsloth Q4_K_M) | 18 | 5 | 1 | 4 | 2/2 |

- **× と無答の大半は、正しい節が抜粋に入らなかった問い** (検索の失敗)。4B の × の 1 つは「Mac でも使えますか」に
  「macOS 向けに提供されています」と答えたもので、抜粋に答えが無いと作り話に流れることがある。9B は同じ問いで、
  正しい節 (「Windows 11 以外 (Mac・Linux など) で使いたい方には向いていません」) が抜粋にあったのに「見つからない」と答えた。
- △ の典型: マニュアルの章の名前 (「見開きで漫画を読む」) をメニューの名前のように書く (4B・9B とも)、
  手順の一部 (書き出し、ピン留め) が抜ける。9B は抜粋の別の話題 (Susie プラグイン) に引きずられた答えが 1 つあった。
- **この試験の範囲では、9B は 4B より良くなかった**。GPU メモリは約 1.8 倍、生成は約 0.7 倍の速さ (§9.4)。
  比べる相手を足すなら 9B ではなく、日本語特化の LLM-jp-4 8B (取得の了承が要る、§6.2)。

### 9.4 速さと GPU メモリ (RTX 4090 の実測)

| 条件 | プロセスの GPU メモリのピーク | 読み込み | 答えの入力 (中央値) | 入力の処理 | 生成 | 答え 1 問の時間 (中央値) |
| --- | --- | --- | --- | --- | --- | --- |
| 4B、Vulkan、文脈 8K、文章だけ | **2.99GiB** | 3.8 秒 | 1,957 トークン | 約 0.26 秒 (約 7,500 トークン/秒) | 147 トークン/秒 | 0.6 秒 |
| 9B、Vulkan、文脈 8K、文章だけ | 5.46GiB | 6.1 秒 | 1,835 トークン | 約 0.32 秒 | 103 トークン/秒 | 0.8 秒 |
| 4B、CPU だけ (Core Ultra 9 285、24 コア)、3 問 | 0 (GPU 不使用) | 3.1 秒 | 1,752 トークン | 9.5 秒 (約 185 トークン/秒) | 12 トークン/秒 | 20.5 秒 |

- 答えの長さは中央値 41 トークン (4B)。検索語を作る呼び出しは 1 問 0.3 秒ほど。
- **最初の 1 問だけ、入力の処理に 12.6 秒かかった** (この日の試走の 1 問目。2 回目以降の起動では 0.3 秒)。Vulkan の
  初回の準備と見られ、V0 の「初回の準備 約 30 秒」と同じ種類の待ち。製品では初回の 1 回だけ待たせる案内が要る。
- 4B の文章だけで 2.99GiB は、机上の推定 (§3.1 の 3.2〜3.8GiB) より少し小さい。画像用部品を読まないぶん、説明文の
  実測 (4.02〜4.34GiB) より約 1GiB 小さい。

**8GB の GPU での見込み (上の実測からの推定)**:

- GPU メモリ: 4B は約 3.0GiB。表示と OS の分 (約 0.5〜1GiB) と AI 補正「高品質」の組 (実測 2.41GiB) が全部あっても
  合計約 6〜6.4GiB で、8GB に収まる見込み。9B (5.5GiB) は「高品質」の組と並ぶと 8GB を超える。
- 速さ: 生成はメモリ帯域でほぼ決まるので、帯域が 4090 の約 1/4 の 8GB 級 (RTX 4060 など、272GB/秒) では 4B の生成は
  毎秒 35〜40 トークン、入力の処理は毎秒 1,000〜1,500 トークン程度と推定。1 問あたり、入力 2,000 トークンで約 1.5〜2 秒、
  答え 40〜100 トークンで約 1〜3 秒、検索語の呼び出しを足して **3〜5 秒程度** の見込み。
- CPU だけ: 開発機の 24 コアで 1 問約 20 秒。一般的な 6〜8 コアの PC では 1 分前後の推定で、§3.2 の見立てどおり実用の外。

### 9.5 2 段の方式 (ページを選ばせてから検索) の試験

LLM にページの目次 (mIV Sound を 1 行にまとめた 77 行、約 2,000 字) を見せて 1〜3 ページを選ばせ、そのページの中の
`hybrid` の上位と、全体の `hybrid` の上位を交互に混ぜて抜粋にする方式を足した (`--pages`)。目次は毎回同じなので、
`llama-server` の入力の再利用 (prompt cache) が効く。

**未実行 (2026-12-17 10:20 時点)**: run-heavy の `-Gpu` の条件 (GPU の使用率 30% 以下) を、ほかのプログラムの GPU 使用
(約 38〜40%) が満たさず、待ち続けている。条件はゆるめていない。終わりしだい追記する。
