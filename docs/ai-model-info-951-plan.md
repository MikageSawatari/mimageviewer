# §1.951 AI のモデルの重さと、AI が使っている GPU を利用者が確かめられるようにする — 設計案

- 状態: 設計案 第 2 版 (2026-12-03、ClaudeCode Opus 5.5)。独立レビュー 1 回目 REJECT を受けて書き直し、2 回目 ACCEPT-WITH-CHANGES の指摘を反映した (§9)。**利用者の判断 (2026-12-03、統括経由): U1 は案 B (基準の機械の値)、U2 は案 A (ツールチップだけ)、U3 は置き換える。設計を確定し、実装に進む** (§7)。
- 対象の版: v5.13.0 (統括の指示 2026-12-03)。ブランチ `claude/ai-model-info-951` (master `f66902181` から)。
- 関連: §1.950 ([ai-first-request-950-plan.md](ai-first-request-950-plan.md) §6 の GPU の選び方、§7 の計測)、§1.952 ([ai-session-limit-952-plan.md](ai-session-limit-952-plan.md))。
- 主語の無い記述は、コードを読んで確かめた内容 (2026-12-03、ClaudeCode・調査用のサブエージェント・独立レビュー)。実行時の数値には観測者を書く。

## 1. 目的と方針

- 利用者が、AI のモデルが自分の PC に合うかを見て判断できるようにする。§1.950 の報告者 B は、内蔵 GPU (Vega 6) だけの機械で白黒漫画モデルを使い、PC ごと止まった。
- **表示は情報にとどめる**。「この PC には合わない」と自動で判定して使えなくすることはしない (判定を誤ると使える人まで止めるため。backlog の方針)。
- 実行時の状態 (空きメモリなど) で挙動を変えない。モデルの目安の数値は、開発側で測って固定で持つ。

## 2. 今の作り (コード)

### 2.1 「GPU」が場所によって違う

| 用途 | 選び方 | 置き場 |
| --- | --- | --- |
| 本体の DirectML (拡大・ノイズ除去・消しゴム・被写体マスク・深度・AI タグ付け・顔検出) | `EnumAdapterByGpuPreference(HIGH_PERFORMANCE)` の先頭の、software でなく D3D12 に対応するもの (§1.950 §6.1)。**セッションを作るたびに**、選んだ GPU → ORT の既定 → CPU の順に試す (`src/ai/directml.rs:265-309`) | 選んだ結果は `SELECTED_ADAPTER: OnceLock` (名前・LUID・`device_id`、非公開)。最初の DirectML のセッションを作るときに決まる。D3D12 の確認は出力先なしの `D3D12CreateDevice` で、デバイスは作らない (`directml.rs:104,148`) |
| 環境設定の「検出 GPU」 | `EnumAdapters1` の並びで、software でなく専用メモリが 0 より大きい最初のもの | `src/gpu_info.rs` の primary。**DirectML の選択と同じとは限らない** |
| TensorRT の worker | CUDA の既定のデバイス (device ID の指定なし、`runtime.rs:1218`) | — |
| AI 説明文・文字起こしの worker | それぞれの規則 (説明文は専用メモリ最大で 7.5 GiB 以上、文字起こしは内蔵も候補で最大、`vlm_worker.rs`・`asr_worker.rs:66-102`) | 説明文のページは名前と VRAM を出す。文字起こしの画面は GPU を出さない |
| 描画 (wgpu) | wgpu の候補順 | `App.wgpu_render_state` |

- 「AI バックエンド」のページ (`src/ui_dialogs/preferences/pages.rs` の `page_ai_backend`) は、今は「検出 GPU: NVIDIA (TensorRT 利用可能)」のように **メーカーだけ** を出す。取得は環境設定を開いたときに UI スレッドで DXGI を列挙している (`PreferencesState::enrich_for_display` の `query_primary_gpu_vendor`)。

### 2.2 モデルの目安の表示

- 取得・導入の画面と環境設定は、どれも **ディスクの大きさ** だけを出す。GPU メモリと処理の重さは出さない (AI 説明文の「VRAM 8GB 以上が必要」を除く)。
- マニュアル `settings.html` に「AI 処理時間の目安」の表がある (RTX 4060 Ti / RTX 4090、1 枚の時間)。環境設定の「表示時の AI 処理」からリンクしている。
- モデルを選ぶ場所:
  - 従来の拡大モデル: 補正パネルのラジオ (`src/ui_mangajanai.rs` の `draw_base_models`) とメニュー (`adjustment::upscale_menu_items_for_mode`)。名前は `ModelKind::display_label`。
  - 白黒漫画モデル: 補正パネルの「白黒漫画モデル (MangaJaNai)」の倍率 (自動 / 2 倍 / 4 倍、`ui_mangajanai.rs` の `draw_controls`)。
  - 環境設定の「表示時の AI 処理」は個別のモデルではなく、モード (なし / 軽量 / 高画質、`AiFeatureMode`) を選ぶ。

## 3. 設計: AI が使う GPU を出す

### 3.1 何を出すか (言葉の決まり)

- 「AI バックエンド」のページの「検出 GPU」の行を、次の 2 行に置き換える。
  1. **「DirectML の優先 GPU: <名前> (<外付け / 内蔵 / 種類は不明>、GPU メモリ <n> GB)」** — 選ぶ処理の結果。
  2. **「最後に準備した AI モデルの GPU 設定 (DirectML): 優先 GPU / 標準設定 / CPU」** — まだ作っていなければ「まだ準備していません」。本体の DirectML のセッションを最後に作ったときの経路を、公開文言では「GPU 設定」と呼ぶ。
     セッションごとに優先 GPU → ORT の既定 → CPU と落ちるので、1 行目だけでは「AI が使った GPU」と言い切れない (レビュー 1 回目 P2-1)。経路はセッションを作るたびに既に決まっている (`directml.rs:273-292` のログ `route=Selected/Default/Cpu`) ので、その値をプロセスに 1 つの値に書く。
     作った経路であって、最後に使った経路ではない (別のモデルが CPU に落ちた後も、既に作った GPU のセッションは使われ続ける)。説明は「準備済みのモデルを使っても変わりません。標準設定は Windows の既定の GPU と同じとは限りません。」とする。履歴や推論ごとの記録は持たない。内部の enum・ログの ORT default という意味は変えない。
- ほかの AI が別の決め方をすることの説明はマニュアルに置く: TensorRT は NVIDIA の既定の GPU、AI 説明文は AI 説明文のページ、文字起こしは AI バックエンドのページに表示する GPU を使う。画面にはこの長い説明を置かない。
  - TensorRT を使えるかの今の表示 (「TensorRT 利用可能」) は、「TensorRT: 使えます (NVIDIA の GPU)」の行として残す (今のメーカーの判定を使う)。
- **文字起こしの GPU と目安は「AI バックエンド」のページに出す** (「文字起こし: <GPU 名>」と、モデルの目安)。文字起こしには環境設定のページが無く、導入済みなら取得・導入の画面を通らずにジョブが始まるので、導入の画面に足すだけでは導入後に見られない (レビュー 2 回目 P2-2)。
  GPU 名は今の文字起こしの選び方 (`asr_worker.rs` の `detect_gpu`) で決まるものを出し、選び方は変えない。一覧の取得 (`worker_gpu::inventory`) は子プロセスを使うので、§3.2 と同じく worker で取り、取得中は「確認中」と出す。ジョブの開始に確認の操作は足さない。
- **GPU の選び方を揃えることはしない** (TensorRT の CUDA の device ID・説明文・文字起こしの選び方を DirectML に合わせるのは別の作業。§8)。

### 3.2 取得の仕方

- 選択の結果に **専用メモリ (`DedicatedVideoMemory`) と共有メモリ (`SharedSystemMemory`)** を足す (DXGI の説明から取れる。列挙は既にしている)。
- **内蔵か外付けか**: 選んだアダプタについてだけ、worker で D3D12 のデバイスを実際に作り、`CheckFeatureSupport(D3D12_FEATURE_ARCHITECTURE1)` の `UMA` を聞いて、すぐ解放する。
  今の D3D12 の確認はデバイスを作らないので、使い回せるデバイスは無い (レビュー 1 回目 P2-2)。デバイスを 1 つ作る費用がかかる (1 回だけ)。
  - この問い合わせは表示のためだけのもの。**失敗しても GPU の選択と推論の経路を変えない**。失敗したら「種類は不明」と出し、ログに理由を書く (まれな失敗の割り切り)。専用メモリが 0 かどうかでは決めない (`gpu_info/diagnostic_sampler.rs` のコメントのとおり決め手にならない)。
- **UI スレッドで待たない**:
  - 表示の口 (`directml_adapter_display() -> AdapterDisplayState`) は `OnceLock::get()` だけを使い、初期化も待ちもしない (今の `selected_device_id` は `get_or_init` で待つので使わない)。
  - 環境設定を開いたとき、まだ決まっていなければ、**プロセスに 1 つの起動中の印** (`AtomicBool`) を立てて短い worker を 1 つ起こし、同じ `OnceLock` を初期化してから UMA を聞く。印はダイアログの状態ではなくプロセスに置くので、閉じてすぐ開き直しても 2 つ目を起こさない。
  - worker は終わったら再描画を求める。表示は次のフレームで `get()` を読む。取得中は「確認中」と出す。
  - 推論が先に `OnceLock` を初期化していれば worker は選びを繰り返さず、UMA だけを聞く。選択は `OnceLock` が 1 回に保つので、表示のために選びを早めても、選ぶ GPU は変わらない (選び方は起動中に変わる入力を持たない。GPU の抜き差しは §1.950 と同じく割り切り)。
- ログ: §1.950 の選択の行に、専用メモリ・共有メモリ・種類を足す。

## 4. 設計: モデルごとの目安を出す

### 4.1 計測の決まり (レビュー 1 回目 P2-3・P2-5、2 回目 P2-3)

今ある数値は、測ったプロセス・条件・機械がそろっていないので、表示には使わない。**表示する値は、§4.3 の新しい計測で同じ決まりで取り直す**。既存の数値は計測の結果を確かめる参考にだけ使う。

- **基準の経路**: 本体のモデル (拡大・ノイズ除去・白黒漫画モデル・消しゴム・被写体マスク・3D 写真・AI タグ付け) は **DirectML** の値、AI 説明文・文字起こしは **Vulkan** の値を出す。TensorRT の値は出さない (TensorRT では値が違うことを 1 行で書く)。
- 各モデルを読み込んでいない状態から測る。記録には、実際の登録経路 (§3.1 の経路)、タイルの大きさ (既定)、性能カウンターの採取の間隔を書く。
- **CPU に落ちた計測は使わない** (未計測として扱う。GPU の目安として出さない)。測り直しの仕組みは作らない。

- **GPU メモリの目安**: そのモデルで処理している間の、そのモデルを動かすプロセス (本体または worker) の GPU 専用メモリの**増分**の最大。処理を始める前の値を基準にし、読み込みを含める。外付け GPU (メイン PC の RTX 4090) で測る。
  - 内蔵 GPU では専用ではなく共有メモリから使う。内蔵 GPU の値は、測ったものだけを出し (サブ PC2 の内蔵 GPU で測れたもの)、測っていないものは「内蔵 GPU では未計測」と出す。外付けの値をそのまま内蔵の必要量として書かない。
  - **モデルごとの値を足して mIV 全体の最大とは説明しない** (使用中のセッションは上限を一時的に超えるなど、和は保証にならない。レビュー 1 回目 P2-3)。
- **処理時間の目安**: 種類ごとに単位を決める。読み込み直後の 1 回目を除き、準備が済んだ後の時間で測る。最初の読み込みの時間は別に書く。
  - 画像の拡大・ノイズ除去・白黒漫画モデル: 1920×1080 (白黒漫画モデルは 1200×1700 の白黒のページ) を入力に、1 枚の時間。
  - 消しゴム・被写体マスク・3D 写真: その機能の 1 回の推論の時間 (入力の大きさはそれぞれ固定の入力)。
  - AI タグ付け・AI 説明文: 1 枚の時間 (説明文は製品が長辺 1024 に縮めて渡す、`caption_job_worker.rs:534`)。
  - 文字起こし: 1 時間の音声にかかる時間 (実時間に対する比率)。
- 基準の機械: 時間は RTX 4060 Ti (サブ PC) と RTX 4090 (メイン PC) で測り、表示はサブ PC の値。

### 4.2 どこに何を出すか (レビュー 1 回目 P2-6)

モデルごとの値は固定の表 1 つ (`src/ai/model_footprint.rs` の案。`ModelKind` と追加モデルの種類から引く) に持ち、下のどの表示もこの表だけを引く。

| 場所 | 出すもの |
| --- | --- |
| 補正パネルの従来の拡大モデルのラジオ (`draw_base_models`) | 各項目のツールチップに GPU メモリの目安と処理時間の目安 |
| 補正パネルの白黒漫画モデルの倍率 (`draw_controls`) | 「2 倍」「4 倍」のツールチップに、それぞれの目安 (2 倍と 4 倍で大きく違う)。「自動」には両方 |
| 環境設定の「表示時の AI 処理」のモード | 各モードのツールチップに、そのモードが使えるモデルとそれぞれの目安。一覧は手で書かず、今のモデルの一覧と許可の判定 (`ModelKind::upscale_models`、`AiFeatureMode` の許可の判定) から作る (軽量: 高速汎用・漫画 (トーン保持)、高画質: 従来の拡大の全部とノイズ除去。レビュー 2 回目 P3) |
| 取得・導入の画面と環境設定 (白黒漫画モデル・AI タグ付け・3D 写真・編集用追加ファイル・AI 説明文・文字起こし) | ディスクの大きさの行の下に GPU メモリの目安と処理時間の目安。編集用追加ファイルは消しゴムと被写体マスクの 2 つ |
| マニュアル `settings.html` の「AI 処理時間の目安」 | GPU メモリの列を足し、計測の決まり (§4.1) を短く書く |

- 対象外 (今回は表示しない): 全画面の U キーでの切り替え、ゲームパッドのリング、Web Remote の選択、動画のアップスケールのダイアログ。どれも上の表の値を後から足せる形にしておく。
- 表示の数値は「目安」と書き、GPU・設定・画像の大きさで変わることを 1 行で書く。

### 4.3 計測の手段と費用 (レビュー 1 回目 P2-4)

- 今の `bench_ai` は拡大の pipeline の入口 (`PreparedModel`) だけを通り、消しゴム・被写体マスク・3D 写真は拒否される (`upscale.rs:61`、`ModelKind::pipeline_scale`)。
- 計測用に、各機能の製品の入口を呼ぶモードを開発用のプログラムに足す (`bench_ai` に `--feature erase|matte|depth|tagger` を足す案)。入力は生成した画像 (利用者の画像は使わない)。
  プロセスの GPU 専用メモリの増分は、既存の性能カウンター (`GPU Process Memory(pid_*)\Dedicated Usage`、§1.948 §7.3.3 の計測と同じ方法) で取る。
  AI 説明文・文字起こしは worker のプロセスを、同じカウンターで測る (説明文・文字起こしのジョブを動かす開発用の入口が要る。既存の worker のテストの入口を使えるかを実装の前に確かめる)。
- 計測するのは ClaudeCode (メイン PC、開発用のプログラムのみ、製品の exe は起動しない)。サブ PC の値はサブ PC の Claude に依頼する。内蔵 GPU の値はサブ PC2 の内蔵 GPU で、測れるものだけ。
- 費用の見込み: 計測用のモードの追加 200〜400 行と、その検証、計測の実施 (メイン PC 半日、サブ PC の依頼 1 回)。表示の実装 (表・GPU の口・各画面のツールチップと行) 500〜800 行。合わせて実装担当の作業 2〜3 日 + 計測 1 日の見込み。

#### 4.3.1 段1: 開発用 footprint モード (2026-12-03)

`bench_ai --footprint` を追加。製品 UI は変えない。実装・自動検証の引き渡し段階で、
ビルド・テスト・GPU 実測・独立レビューは未実施。実装担当への指示により Cargo の
build/test/check/nextest は実行せず、共有 runner で設計担当が検証する。

- `--target NAME` を1対象ずつ繰り返す。従来の拡大5種、`denoise_realplksr`、
  具体的な MangaJaNai の ModelKind 名、`migan`、`subject_matte`、`depth_da3`、`tagger`。
  `migan` / `depth_da3` はそれぞれ `inpaint_migan` / `depth_da3_mono_large` の別名。
  `--model-path TARGET=PATH` は全対象で使用可。標準6種と MI-GAN は `vendor/models` が既定。
  追加モデルはパス必須。tagger は製品と同じ語彙 JSON を `--tagger-metadata PATH` で渡す。
- 1プロセス・1つの `AiRuntime` で対象を順に作成→製品推論→保持→解放する。
  複数対象では前の解放後に次の基準値を採る。ドライバ等の残留分も基準値に含むので、
  対象ごとに別の起動で採ると比較しやすい。製品 exe・child worker は起動しない。
- 明示的な `--data-dir DIR` が必須。logger・ORT DLL 展開・TRT pack/engine はこの配下だけ。
  data-dir・モデル・語彙・出力の明示パスも APPDATA 配下は拒否する。既存の junction の
  行き先も検査する。モデルの自動展開や製品の追加モデル状態は参照しない。
- サンプラ専用スレッドが既存の PDH 照会で現在 PID の dedicated/shared を採る。
  `--sample-interval-ms 50`、`--runs 5`、`--hold-ms 3000` が既定。
  周期の基点は固定し、遅れた周期は飛ばして `missed_sample_ticks` に残す。
  フェーズ境界でも採り、切り替え完了を待ってから次の処理に入る。読み込み・推論時間には
  境界の採取待ちを含めない。欠けた採取は0にせず無効にする。
- baseline はセッション作成前の3周期のサンプル中央値。load/run は各区間の最大値から
  baseline を引く。最初の1回はメモリ最大に含め、時間は `first_run_ms` に分ける。
  `timed_ms` の中央値だけを `median_ms` にする。保持 H ms のサンプル中央値から baseline を
  引いて resident とする。lease を落として `unload_model` (tagger は対象外部キャッシュの解放)
  を呼び、H ms 待った後の1点から baseline を引いて released とする。符号付き MiB、
  dedicated/shared は別々。PDH のプロセス別 attribution であり、物理的な常駐 VRAM の保証ではない。
- 実際の登録経路は dev-tools 限定のスレッド内観測で取得する。DirectML selected / ORT default /
  CPU を区別し selected の device ID も記録。CPU は `valid=false`、再試行しない。
  TensorRT は既存と同じ EP 設定・順序で登録結果を観測する bench 限定経路を使う。
  演算ごとの EP 配置の保証ではない。製品側の登録・推論の挙動は変更しない。
- `--backend tensorrt-inproc` は既存の明示 engine-dir セッション経路を使う。
  engine-dir は `<data-dir>/tensorrt-engines/<ModelKind>`。pack は予め同じ data-dir に用意する。
  高速汎用・tagger・MI-GAN・matte・depth は理由付き skip。pack 不在や CPU/CUDA fallback も無効。
  この値は製品 worker の値とは別と記録する。
- 入力はすべてメモリ生成。拡大/denoise は1920×1080 RGBの固定seed gradient/noise、
  MangaJaNai は1200×1700 Gray8の余白・枠・線・網点 (生成式をJSONに記録)。
  MI-GAN は512角 RGBと矩形穴 x=208,y=224,w=96,h=64、製品の段階補完入口を使う。
  matte/depth/tagger は1024角 RGB。matte は製品の被写体分離、tagger は `tagger::infer`。
  depth は GPU readback だけをCPU Triangleによる504角へのstretchで置き換え、
  `depth_estimation::infer_disparity` の製品推論へ渡す。深度表示用の後処理・描画は含めない。
  生成式・元画素SHA-256・深度用縮小後のSHA-256・前処理・maskをJSONに残す。
  拡大系は `PreparedModel` + 製品のタイルpipeline、タイルは製品既定値。
- stdout は対象ごとに1行のJSON (JSON Lines)。`--json FILE` に同じ内容を保存可。
  人向けの短い要約は stderr。失敗/skip も `valid=false` と理由を記録する。
  スクリプト側は exit code だけでなく各行の `valid` / `reason` を確認する。

共有 runner での検証候補 (実装担当は未実行):

```powershell
cargo test -p mimageviewer --features dev-tools --bin bench_ai
cargo test -p mimageviewer --features dev-tools --lib footprint_observation
cargo test -p mimageviewer --features dev-tools --lib external_model_bench_release
cargo test -p mimageviewer --lib ai::runtime::directml::tests::
cargo build -p mimageviewer --release --features dev-tools --bin bench_ai
```

計測例 (モデル・語彙は APPDATA 外の作業用コピー):

```powershell
.\target\release\bench_ai.exe --footprint --target realesrgan_anime6b --data-dir .\target\footprint-data --json .\target\anime6b.jsonl
.\target\release\bench_ai.exe --footprint --target mangajanai_2x_1600p --model-path 'mangajanai_2x_1600p=C:\bench-models\2x.onnx' --data-dir .\target\footprint-data
.\target\release\bench_ai.exe --footprint --target tagger --model-path 'tagger=C:\bench-models\model.onnx' --tagger-metadata C:\bench-models\metadata.json --data-dir .\target\footprint-data
.\target\release\bench_ai.exe --footprint --target realesrgan_x4plus --backend tensorrt-inproc --data-dir .\target\footprint-trt-data
```

#### 4.3.2 段2: 製品の表示 (2026-12-03、実装引き渡し)

初回の実装指示では RTX 4090 の値を機械名付きで表示した。その後、2026-12-03 17:39 の
サブ PC の測定結果が届き、§4.1 に合わせて ORT モデルの処理時間を RTX 4060 Ti 16 GB の
中央値へ差し替えた。GPU メモリはメイン PC の RTX 4090 の値を保持する。
VLM・ASR の時間と機械名は RTX 4090 のまま。いずれも実装担当の実測ではない。

処理時間の観測者は **サブ PC の Claude**。2026-12-03 17:39、`bench_ai --footprint f26132279`、
DirectML。計測前に利用者のほかのアプリ (LM Studio など) が GPU を使っていた。
引き渡しの報告は 1,205 MiB、保存済み `nvidia-smi-before.txt` / `nvidia-smi-before-csv.txt` は
17:39:30 時点で 1,210 MiB を記録している。公開の注記はこの条件を「約 1.2 GB」とする。
生の結果は `C:\home\mimageviewer-subpc\footprint951\results\subpc\` (読み取り専用)。
実装担当は JSONL を読み、下の丸めた中央値と全12件の `directml_selected` / `valid=true` を確認した。

| ORT モデル | RTX 4060 Ti の中央値 (ms) |
| --- | ---: |
| realesrgan_x4plus | 6817 |
| realesrgan_anime6b | 3949 |
| realesr_general_v3 | 1053 |
| realcugan_4x | 1406 |
| nmkd_siax_4x | 11127 |
| denoise_realplksr | 6182 |
| mangajanai_2x_1600p | 1910 |
| mangajanai_4x_1600p | 7383 |
| migan | 32 |
| subject_matte | 374 |
| depth_da3 | 107 |
| tagger | 82 |

被写体マスクはサブ PC でも専用 10,106 MiB だった。表のメモリはメイン PC の 10,196 MiB を
維持し、原因調査は別に扱う。

- DirectML: 選択結果へ専用・共有 bytes を追加。同じ選択 OnceLock を worker が初期化／再利用し、
  選択済み LUID の実 D3D12 device で ARCHITECTURE1.UMA を照会して解放する。
  UMA 失敗は種類不明のみ。表示口は get のみで、初期化・待機をしない。
- 表示取得は `DisplayProbe<T>` の process-wide OnceLock + AtomicBool。DirectML・従来の
  vendor 判定・ASR detect_gpu の3つは別 probe で、ASR inventory の待ちが TensorRT を妨げない。
  閉じる／ページ移動で破棄せず、成功／失敗を固定して repaint。再試行・履歴・周期照会は追加しない。
  起動口は `PreferencesState::gpu_display_starter` で差し替えられる。`cfg(test)` の既定は無処理で、
  UI テストから D3D12・vendor 列挙・ASR inventory の子プロセスを起動しない。
  起動口の UI 回帰は偽の起動器を注入し、probe の非同期回帰も既存の偽取得だけで検査する。
- セッション作成成功時だけ最後の登録経路を一つの AtomicI64 に記録する。CPU 専用の要求、
  作成失敗、既存セッションの再利用は更新しない。dev-tools の footprint hook は維持する。
- `model_footprint.rs` の唯一の数値表は専用 MiB、任意の共有・内蔵の値、時間と単位、
  機械名、条件を保持する。UI の GB 表記は指示の例に合わせ MiB / 1024 で丸める。
  ORT メモリの出典は ClaudeCode / RTX 4090 / bench_ai --footprint f26132279 / 2026-12-03。
  メモリは resident delta (= run max)、時間は上記のサブ PC の初回を除く中央値。
  MangaJaNai の目安は 1600p の2倍／4倍を明示し、他の解像度の具体 ModelKind は未計測とする。
- VLM の時間は `local-vlm-caption-plan.md` §18.7 C9 (ClaudeCode、RTX 4090、2026-11-02、
  1024px・v0-3 のプロンプト・schema 上限・文字の欄あり) の **中央値 1.59 秒** を使う。
  C10 の 1.58 秒は 768px なので使わない。C9 の表には VRAM ピークの記録が無いため、
  メモリは §18.1 C1r (文字の欄なし) の **4.34 GiB 全体ピーク** を参考値として保持する。
  表示は約 1.6 秒・約 4.3 GB。時間とメモリの条件の違いをコメントとマニュアルに記載する。
  ASR は `local-asr-transcript-plan.md` §18.3 の
  専用 0.94〜1.30 GB 全体ピーク・実時間比 0.012〜0.034 を使う。ASR の Intel 内蔵 GPU
  の共有 905 MB・実時間比 0.17〜0.20 も併記する。これらを ORT の増分値とは区別する。
- §4.2 の全対象を共通表へ接続。モード一覧は既存の許可判定から生成する。
  小画面で高画質の tooltip が長過ぎないよう、モデルごとの2行だけを表示し、共通条件・注記はマニュアルに置く。
  egui 0.37 は wheel 後に tooltip を閉じるため ScrollArea は採用せず、画面幅に合わせる。
  編集用追加ファイルの確認画面は本文をスクロールし、操作行を外側に保持する。
- 各モデルの画面は「GPU メモリの目安」「処理時間の目安」の2行と、画像・音声の大きさと
  初回準備を除く旨の短い条件文にする。倍率自動は2倍／4倍それぞれの目安、モードは許可された
  モデルごとの2行だけを出す。モード以外では内蔵 GPU の実測が無いものを短く未計測と示す。
  共通注記は「目安は GPU・設定・画像の大きさで変わります。」だけとする。
  タイル・DirectML/Vulkan・描画を含まない推論時間・ASR の30分窓とロード／シェーダ準備は
  UI の条件文から外し、次の開発用条件とマニュアルへまとめる。
  開発用条件: ORT は DirectML、VLM/ASR は Vulkan。MangaJaNai は 1600p、タイルは2倍512／4倍256。
  Depth は1024角を504角へ縮小、推論時間には描画を含まない。ASR は30分窓で、ロード約0.5秒/窓、
  内蔵の初回シェーダ準備約5秒 (ASR の計測元 §18.3)。
- 条件文を短くした後の共有実行枠で、ClaudeCode は高画質の tooltip が 546.5×307 の画面に
  収まらないと報告した (下端322、他585件は成功)。モードの tooltip だけ共通条件・注記を外し、
  全モデルのメモリ・処理時間の2行を保持する。既存の画面寸法・全体矩形のテスト条件は変更しない。
  この修正の Rust テストは実装担当では未実行。
- 回帰テスト: 選択／UMA／get／process probe の再表示・失敗・repaint／登録経路と実際の
  ModelSessions 再利用、全 ModelKind・追加モデル・モードの表、各製品 renderer の数値差し替え、
  モード／倍率の小画面 tooltip、編集画面の小画面操作と wheel 到達を追加した。

実装担当は指示により cargo build/test/check/nextest・製品起動・検証バイナリ作成・コミットを行わない。
Rust のコンパイル・テスト・PNG 生成／通常比較／目視、GPU 実機確認は共有 runner と設計担当へ引き継ぐ。
PNG の更新対象は [snapshot 運用記録](ui-snapshot-policy.md) を参照。

追補前の共有実行枠で ClaudeCode がコンパイルエラー2件を修正した (editing_addon の
MouseWheel phase/source と pages の global_style_mut)。さらに、環境設定の全ページ幅テストから
本物の表示取得が起動して GPU group の検査で panic することを報告したため、上記の起動口を分離した。
この追補のコンパイル・テスト結果は未確認。

## 5. 状態を減らす検討 (CLAUDE.md「設計の簡素化」)

- 目安は固定の表 1 つで持ち、その場で測らない (実行時の状態で表示が変わらない。計測の仕組みを製品に入れない)。
- GPU の選択は今の `OnceLock` 1 つを表示とセッションで共有する。今の「検出 GPU」(primary を別に列挙) を置き換えて、AI と食い違い得る表示を消す。
- 「実際に使った経路」は、セッションを作るたびに既に決まる値を 1 つ書き換えるだけ。セッションごとの履歴は持たない。
- 不採用: mIV がいま使っている GPU メモリの量をその場で出す (`QueryVideoMemoryInfo`)。取得の周期・表示の更新・ほかのアプリの分との区別が要り、状態が増える。
- 不採用: GPU を利用者が選べる設定。§1.950 で「選びたい声が出たら後の版で足す」と決めたまま。

## 6. テスト

- 選択の結果に専用メモリ・共有メモリが入る (選択の純関数のテストに欄を足す)。UMA の問い合わせは差し替えられる形にし、内蔵 / 外付け / 失敗 (「種類は不明」、選択と経路は変わらない) を確かめる。
- 表示の口: 初期化も待ちもしない (`get()` だけ)。未取得 → 「確認中」、取得済み → 名前・種類・メモリ、失敗 → 「確認できませんでした」。
- 起動中の印: 環境設定を閉じてすぐ開き直す・ページを切り替える・失敗の後に開き直すで、worker を 2 つ起こさない。推論が先に選んだ場合は選びを繰り返さない。完了で再描画を求める。
- 表示のために先に選んでも、後のセッションが同じ `device_id` を使う。
- 「最後に準備した AI モデルの GPU 設定 (DirectML)」: 未作成 → 「まだ準備していません」、優先 GPU / 標準設定 / CPU の各経路で値が変わる。違う経路でセッションを作った後、先に作ったセッションをキャッシュから使っても値が変わらない (作った経路の記録であることの固定)。
- 文字起こしの GPU と目安が、導入済みの状態で「AI バックエンド」のページから見られる (取得・導入の画面を通らない)。
- モードのツールチップ: 各モードで許可されたモデルの全部に目安がある (許可の判定から作った一覧と表を突き合わせる)。
- 目安の表: 全部の `ModelKind` と追加モデルの種類に値がある (欠けたらテストで落とす)。§4.2 の各表示がこの表から引く (表の値を変えると表示が変わることを handler-level のテストで確かめる)。
- UI の文言を変えたら `scripts/check_ui_glyphs.py`。スナップショットに映る行を変えたら PNG を更新して目で確かめる。

## 7. 利用者に決めてもらう点 (統括経由)

- **決定 (2026-12-03、利用者が統括の AskUserQuestion で選択)**: U1「基準機の値 (推奨)」、U2「ツールチップだけ (推奨)」、U3「置き換える (推奨)」。下の案の記述は判断の記録として残す。

- **U1 処理の重さの出し方** (単位が種類ごとに違う。§4.1):
  - 案 A: 段階 (軽い / 普通 / 重い)。種類ごとに境目を決める必要がある (画像は 1 枚の秒数、文字起こしは実時間に対する比率)。短いが、境目は開発側の決め事になる。
  - 案 B (推奨): 基準の機械での値をそのまま出す (例: 「RTX 4060 Ti で 1 枚 約 1.8 秒」「1 時間の音声に約 11 分」)。マニュアルの表と同じ書き方で、境目の決め事が要らない。自分の機械との差は利用者が考える。
  - 案 C: 両方 (画面は段階、ツールチップとマニュアルに値)。
- **U2 モデルを選ぶ場所での出し方**:
  - 案 A (推奨): ツールチップだけ (§4.2)。項目の文字は変えない。
  - 案 B: 項目の文字に「(重い)」などを添える。見つけやすいが、補正パネルの幅を使い、スナップショットが変わる。
- **U3 「検出 GPU」の行を §3.1 の 2 行 (DirectML の優先 GPU・実際に使った経路) に置き換えてよいか**: 今の行はメーカーだけで、DirectML の GPU と食い違い得る。置き換えを推奨する (情報が増えるだけで、操作は変わらない)。
  ただし、TensorRT・AI 説明文・文字起こしは別の決め方で GPU を選ぶので、1 つの「AI が使う GPU」としては出せない (§3.1 の注記の 1 行で伝える)。

## 8. 範囲外・未確認

- GPU の選び方を揃えること (TensorRT の CUDA の device ID を LUID から決める、説明文・文字起こしを DirectML に合わせる)。メーカーの違う GPU を 2 つ持つ機械や NVIDIA の GPU が 2 枚の機械で、AI ごとに別の GPU を使い得る。今回は表示で知らせるだけにし、必要なら別の項目にする。
- 内蔵 GPU での目安は、サブ PC2 で測れたものだけ。

## 9. 独立レビューの記録


- **1 回目** (2026-12-03、gpt-6.1-sol / xhigh、read-only、基準 `c404709f2`): **REJECT**。P2 ×6・P3 ×1。
  - P2-1 DirectML の優先 GPU を「AI が使う GPU」と言えない → §3.1 で言葉を「DirectML の優先 GPU」にし、「実際に使った経路」の行と、ほかの AI の決め方の注記を足した。
  - P2-2 UMA を聞けるデバイスが無い → §3.2 で、選んだアダプタだけ worker でデバイスを作って聞いて解放する形にし、失敗は「種類は不明」で選択と経路を変えない契約にした。
  - P2-3 計測の定義がそろっていない・和を最大と説明できない → §4.1 で計測の決まりを決め、表示は取り直した値だけにした。和の説明を外した。
  - P2-4 `bench_ai` では消しゴム・被写体マスク・3D 写真を測れない → §4.3 で機能ごとの入口を呼ぶ計測のモードを足し、費用を見積もり直した。
  - P2-5 「1920×1080 の 1 枚」を全部に当てられない → §4.1 で種類ごとの単位を決め、U1 の推奨を案 B に変えた。
  - P2-6 選ぶ場所の取り違え・白黒漫画モデルの倍率・文字起こしの表示の欠け → §4.2 の表に直し、対象外の選択面を書いた。
  - P3 表示の取得の所有と非 blocking → §3.2 (印をプロセスに置く、`get()` だけ) と §6 のテストに足した。
- **2 回目** (2026-12-03、同じ担当の続き、基準 `220292cb4`): **ACCEPT-WITH-CHANGES**。前回の D3D12 の前提・計測の入口・種類ごとの単位・非 blocking の取得は解消とされた。残りの P2 ×3・P3 ×1 を反映した。
  - P2-1 経路の表示の断定 → 「直近に作った DirectML のセッションの登録経路」「ORT の既定」に直し、キャッシュを使い回すテストを足した。
  - P2-2 文字起こしを導入した後に GPU を見る場所が無い → 「AI バックエンド」のページに出す形にした。
  - P2-3 計測の基準の経路 → 本体は DirectML、説明文・文字起こしは Vulkan、CPU に落ちた計測は未計測、と §4.1 に書いた。
  - P3 高画質のモデルの一覧に高速汎用が無い → 一覧を許可の判定から作る形にし、テストを足した。
- **実装の独立レビュー** (2026-12-03、gpt-6.1-sol / xhigh、read-only、実装担当とは別のセッション、対象 `f26132279`〜`cb444d55b`): 1 回目 ACCEPT-WITH-CHANGES (P2: AI 説明文の時間が製品と違う条件の値、内部用語「セッションの登録経路」「ORT の既定」。P3: 画面の条件の行が技術的で長い)、直した後の 2 回目 ACCEPT。
- **取り込みの注意**: §1.952 のブランチは被写体マスクを共有の置き場に入れない (`run_transient_session`)。このブランチの `bench_ai --footprint` の `subject_matte` は `acquire_model` を使うので、取り込みのときに「作る → 推論 → 捨てる」の 1 回の計測に直す (ai-session-limit-952-plan.md §3.4)。 (2026-12-03、取り込み後の直しのブランチ `claude/ai-merge-fix-951-952` で対応済み: 被写体マスクは読み込みの段を持たず、1 回の処理ごとに作る → 推論 → 捨てる計測にし、登録の経路は 1 回目の処理で記録する。1 回の処理の時間には読み込みが含まれる)
