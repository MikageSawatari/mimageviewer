# TensorRT ワーカープロセス方式設計 (Phase 3)

## 背景と動機

Phase 2-full では「設定で TensorRT を有効化 → アプリ再起動」というフローを実装した。
しかしこの方式には以下の課題がある:

1. **再起動が必要**: `ort::init_from()` がプロセス内 1 回限りなので、DirectML →
   TensorRT 切り替えに再起動が必須。
2. **MI-GAN を DirectML で動かせない**: TensorRT pack の `onnxruntime.dll` は
   DirectML EP を含まないので、TRT バックエンド時は MI-GAN も TRT (5+ 分かかる
   エンジンビルド) か CPU フォールバック (低速) に限定される。
3. **クラッシュ伝搬**: TRT の問題が GUI 本体を巻き込む。

PDFium ワーカーと同じ方式 (子プロセス) で TensorRT を分離することで、すべて
解消できる。

## 全体構造

```
mImageViewer.exe (メインプロセス、DirectML 専用)
├─ AiRuntime
│   ├─ DirectML セッション (アップスケール / デノイズ / MI-GAN)
│   └─ TrtWorkerPool (Settings の ai_backend が TensorRt のときのみ起動)
│       ├─ Worker 1: mImageViewer.exe --tensorrt-infer-worker
│       └─ (1 ワーカーで十分。TRT セッションをモデル分保持)
│
└─ ai_backend = TensorRt 時の挙動:
    上述 worker pool に推論をルーティング (model別)
    - Upscale 系: Worker
    - Denoise: Worker
    - MI-GAN: メイン DirectML (TRT は遅い/不安定なため除外)
```

メインは常に DirectML を保持。TensorRT が必要なときだけワーカーに丸投げ。

## なぜ メイン= DirectML / ワーカー= TensorRT か

逆 (メイン= TRT) ではなく メイン= DirectML を選ぶ理由:

1. **TensorRT pack 未インストール時も DirectML は常に使える** = 起動失敗なし
2. **MI-GAN の DirectML フォールバックがメインで完結** = 別ワーカー不要
3. **TensorRT を有効化したくないユーザー** はワーカープロセス起動コストすら払わなくて済む
4. **TensorRT pack の更新中** でもメインは動いている

## IPC プロトコル

### 制約

タイル単位推論の入出力サイズ (256x256 タイル、4x スケール、FP32):
- 入力: 256 × 256 × 3ch × 4byte = 786 KB
- 出力: 1024 × 1024 × 3ch × 4byte = 12 MB

タイル 1 個 13 MB の往復。標準入出力パイプ (デフォルト 64 KB バッファ) では
帯域不足。**共有メモリ (Windows CreateFileMapping) を使う**。

### 通信ハンドシェイク

```
[親 → 子]: stdin にコマンド JSON 1 行
  { "cmd": "load_model", "model_kind": "realesrgan_anime6b" }
  { "cmd": "infer", "model_kind": "realesrgan_anime6b",
    "input_shm": "miv_trt_in_<pid>_0", "input_bytes": 786432,
    "input_shape": [1, 3, 256, 256],
    "output_shm": "miv_trt_out_<pid>_0", "output_capacity": 12582912 }
  { "cmd": "shutdown" }

[子 → 親]: stdout にレスポンス JSON 1 行
  { "ok": true, "elapsed_ms": 12 }
  { "ok": true, "elapsed_ms": 8, "output_shape": [1, 3, 1024, 1024] }
  { "ok": false, "error": "..." }

実データ (input/output テンソル) は shm 経由
親が input_shm にデータを書き → コマンド送信 → 子が output_shm に書く →
レスポンス受信後に親が output_shm から読む。

親側は、現在の worker でロード済みのモデルを `TrtWorkerPool` 内で記録する。
初回だけ `LoadModel` を送り、以後の同一モデル推論では `Infer` のみ送る。
worker 側の `LoadModel` は idempotent だが、毎 tile 送ると JSON IPC 往復が
1 回増えるため、特に 1 tile/frame の低解像度動画で相対的な負荷が大きい。
```

### §1.926 段 0: 計装と診断の隔離

- `TrtWorkerPool` / endpoint / route の `infer` は出力 shape・`Vec<f32>` とともに
  `TrtInferenceTimings` を返す。親の `model_load_ms` (route の準備、未ロード時の LoadModel 往復も含む)・
  `shm_write_ms`・`ipc_roundtrip_ms` (Infer コマンドの送信から応答受信だけ)・`shm_read_ms` と、
  応答にある worker の `WorkerInferBreakdown` を別に保持する。worker 内訳は IPC 往復に含まれるので、
  全体時間へ二重加算しない。失敗でも `(error, timings)` を返し、DirectML へ落ちたタイルの失敗した往復を残す。
  モデルのロードで失敗した場合も `model_load_ms` を返し、未実行の Infer 往復とは分けて保持する。
  計装の指定が無い呼出しでは親の追加時計を読まない。従来の sampled breakdown ログは変更しない。
- 親が `--data-dir` を明示した場合だけ、その解決済み絶対パスを worker に渡す。
  通常版・portable 版とも未指定時の引数・保存先・portable の書込不可時の停止方針は維持する。
  portable の明示 `--data-dir` による読取専用媒体からの起動も維持する。
- 起動成功の応答に省略可能な `data_dir` を加え、worker が実際に使った保存先を親へ返す。
  明示の `--data-dir` があるとき、または親子の保存先が不一致 (worker の未報告も含む) のときだけ、
  親の起動ログに親子両方の保存先を記録する。通常利用では古い worker の省略も受け入れるが、
  `diagnostic_data_dir()` は未報告をエラーにする。bench は起動待ちのあと、この値を隔離先と照合し、
  合致を確かめてからモデルのロードと GPU 計測を始める。起動ハンドシェイクまでに ORT の初期化は行うが、
  モデルはロードしない。推論のコマンド・テンソルの転送形式・エンジンは変えない。
- CPU 回帰テストは `upscale_926_` filter で、引数の伝播・未指定時の維持・古い応答との互換・
  計装有無の出力一致・失敗時の timing 保持を対象とする。実行結果は実施担当の記録を参照。

### §1.926 段 1: request の受け取りバッファ

段 1 以降の `infer(kind, input, output: &mut Vec<f32>, measure_timings)` は、出力 Vec を返す代わりに
呼出し側のバッファへ共有メモリからコピーし、`(shape, timings)` を返す。容量があれば確保し直さず、
長さも保持して再利用する。容量の検査・`shm_read_ms` の範囲・成功 / 失敗の lifecycle 通知は維持する。
失敗時は従来どおり `(error, timings)` で、バッファの内容は推論結果として使わない。
raw buffer の持ち主は各 request の推論スレッド、上限は 4 本。blender が変換・合成した後に待たずに返す。
worker の IPC コマンド・応答・共有メモリの形式・エンジン・設定には変更がない。

### 共有メモリ管理

各 (model, input_shape) で固定サイズの shm 領域を 2 個 (in/out) を pre-allocate。
ワーカー側のセッション維持と同じライフサイクルで管理。

異なる入力サイズが混在する場合 (画像サイズが違う、デノイズの 256 固定 vs
アップスケールの 256 等) は複数 shm 領域を使い分ける。

実装: `windows::Win32::System::Memory::CreateFileMappingW` + `MapViewOfFile`。
名前付きで親・子両方からアクセス。

### コマンドキュー

ワーカーは 1 度に 1 推論しか実行しない (TRT セッションが mutex 内に閉じている)。
親側で複数並列リクエストが来た場合は親側のキューで直列化。

## ファイル構成

```
src/
├── ai/
│   ├── runtime.rs           # AiRuntime: with_session を「ローカル DirectML or
│   │                          ワーカー TRT」にディスパッチ
│   ├── trt_worker_lifecycle.rs # 親 process の typed state、retry、route lease、reaper
│   ├── trt_worker_pool.rs   # 新規: ワーカー起動・IPC・推論ルーティング
│   ├── trt_worker_proto.rs  # 新規: IPC プロトコル型 (Cmd / Resp / Shm 名)
│   ├── tensorrt_pack.rs     # 既存
│   ├── tensorrt_builder.rs  # 既存 (--tensorrt-build engine 事前ビルド用、
│   │                          ワーカープール起動とは別経路)
│   └── ...
└── bin/
    └── (エントリは src/main.rs の --tensorrt-infer-worker 分岐)
```

メイン exe の `--tensorrt-infer-worker` モード (新規):
- ORT を TRT pack でロード
- stdin から JSON コマンドを読みループ
- shm 経由でデータ授受
- stdout に結果 JSON

## モデル別ルーティング

§1.948 の MangaJaNai は、通常パックの `TRT_WORKER_MODEL_KINDS` (5 種) には含めない。
要求の受付で固定した `MangaAdmitted` (モデル・エンジンの 2 snapshot) からだけ `TrtModelSource` を作る。
モデルが Installed、エンジンが Usable、バックエンドが TensorRT かつパックが Valid の場合が起動対象となる。
Eligible は起動を開始し、Starting と同じく接続または失敗を待つ。接続した当該要求は TensorRT、起動失敗・Disabled は DirectML。
待機は取り消せ、取り消しても共通 worker の起動は止めない。モデルの準備前に一度だけ経路を決める §1.950 §5.1・§5.4 の共通入口を使う。
source を渡さない MangaJaNai の入口は DirectML のままで、既存 5 種は従来の判定を維持する。

`LoadModel` と `Infer` は MangaJaNai の場合だけ ONNX とエンジンのフォルダのパスを運ぶ。worker はパスの無い要求を拒否し、
`ModelManager` を使わず明示フォルダの TensorRT セッションで読む。プロトコルに版番号の定数は無いため、同じ実行ファイルの親子で
optional なパスを追加する。pool は source identity を worker lock 内で確認し、同じ種類の別 snapshot のセッションを取り違えない。
worker のセッションも `ModelSessions` の pin・LRU (MangaJaNai 2 個) を通す。上限は runtime ごとなので本体 DirectML と worker TensorRT は別々に数える。
推論時にも worker 自身が source と session の実在を確認し、LRU 解放後の親 cache hit でも読み直す。Infer の間は lease を保持する。
共有メモリは従来の f32 と byte 数検査を維持し、worker 内で本体と共通の入出力関数によって fp16 を変換する。
MangaJaNai の倍率は種類から 2 / 4 に決定し、worker 受付で本体の DirectML セッションを先に読み込まない。
具体 14 種のタイルは DirectML・CPU・TensorRT 共通で 2 倍が 512、4 倍が 256。重なりは 32 のまま、入力形は種類から決め、builder と本体の契約を揃える。
初回の local route や worker 失敗時だけ、同じ受付時の ONNX を読み込む。worker 失敗は既存の `WorkerNotice` 枠にも通知し、
失敗を覚える表や追加の再試行は持たない。詳細・入口の列挙・未実施の検証は [§1.948 §11](mangajanai-trt-948-plan.md#11-段-2-実装の記録) を参照。

以下はバックエンド選択の概念図で、実際の対象判定は上記 source と `model_uses_trt_worker` が正本。

```rust
fn infer_target(kind: ModelKind, backend: AiBackend) -> InferTarget {
    match (backend, kind) {
        // TRT バックエンドでも、これらは常にメインの DirectML を使う
        (AiBackend::TensorRt, ModelKind::InpaintMiGan) => InferTarget::DirectMlLocal,
        // TRT 効果が高いモデルはワーカーへ
        (AiBackend::TensorRt, _) => InferTarget::TrtWorker,
        // それ以外は全部ローカル DirectML
        _ => InferTarget::DirectMlLocal,
    }
}
```

ユーザーから見ると:
- アップスケール: TRT で 1.4-3.4x 高速化
- デノイズ: TRT で 4.5x 高速化
- 消しゴム (MI-GAN): DirectML で 1-2 秒/推論 (現状維持)
- 画像タイプ自動判別: ヒューリスティクスで実行 (TRT 対象外)

## 設定 UI の変更

### 削除

- 「アプリ再起動が必要」のバナー (もはや不要)
- 「今すぐ再起動」ボタン (preferences、trt_build dialog 両方)
- `App::request_app_restart()` メソッド (撤去)

### 残す

- バックエンド選択 (DirectML / TensorRT) → トグルで即時 hot-reload
- TRT pack インストール状態表示
- 「全エンジンを今すぐビルド」ボタン (= `--tensorrt-build` 子プロセス、これは
  ワーカーとは別)

### ホットリロードのフロー

```
ユーザーが TRT を選択 (現状 DirectML 動作中)
  ↓
TrtWorkerLifecycleOwner::select_backend(TensorRt) を呼ぶ
  ↓
- pack 存在確認 → なければ「未インストール」表示で UI 通知
- ワーカープロセス起動 (mimageviewer.exe --tensorrt-infer-worker)
- ワーカー側で TRT 対象モデルのセッションをロード (キャッシュ済みエンジンなら数秒)
  ↓
同じ lifecycle revision の完了だけを attach し、以後の request route が TRT 経路を使う
DirectML セッションはそのまま温存 (MI-GAN 用)

ユーザーが DirectML に戻す
  ↓
owner を Disabled にして current start / route を失効
  ↓
最後の request lease 解放後、reaper が shutdown と child wait
DirectML セッションだけ残る
```

設定ページで「TRT を有効化」を押した時点で:
- pack あり → 上記フロー、再起動なし
- pack なし → 「インストールしてください」表示 (現状の手順)

## 共有メモリ設計の詳細

### サイズ計算

タイルサイズは固定 (デノイズ 256、通常のアップスケール 256 (TRT)、軽量 512、MangaJaNai は 2 倍 512 / 4 倍 256)。
バッチは 1 (今のところ)。

| モデル | 入力 shm | 出力 shm | 用途 |
|---|---|---|---|
| アップスケール (256, 4x) | 786 KB | 12.6 MB | 5 モデル共通 |
| 軽量アップスケール (512, 4x) | 3.1 MB | 50 MB | UpscaleRealEsrGeneralV3 専用 |
| MangaJaNai (512, 2x) | 3.1 MB | 12.6 MB | 2 倍の 7 種 |
| MangaJaNai (256, 4x) | 786 KB | 12.6 MB | 4 倍の 7 種 |
| デノイズ (256, 1x) | 786 KB | 786 KB | DenoiseRealplksr |

上表はモデルごとの入出力の大きさで、MangaJaNai の各モデル用にすべてを同時確保する意味ではない。アップスケールタイルサイズが
将来変わる可能性に備え、shm は最大サイズで pre-allocate しておく。

### 名前付け

```
miv_trt_in_<pid>_<role>     親プロセス PID + 役割 (upscale / denoise / etc)
miv_trt_out_<pid>_<role>
```

PID 含めることで複数 mIV インスタンス起動時の衝突回避。

## ワーカーライフサイクル

### 起動

設定で TRT 有効化 + 「TRT 機能が必要なモデルが呼ばれたら」 (lazy):
- 全 producer はモデルの準備前に `PreparedModel` から `TrtWorkerLifecycleOwner::request_route` を一度だけ通り、共通 upscale pipeline に経路を渡す (§1.950)
- `Eligible` から 1 個だけ `Starting` を作り、ワーカープロセス spawn → ハンドシェイクを背景実行
- current revision / attempt / requested backend が一致した成功だけを `Attached` にする
- pack 不在は `Disabled(PackUnavailable)`、決定的起動失敗は `Failed` terminal にし、後続 request は
  子を再起動せず DirectML で完了する

### シャットダウン

backend off、pack uninstall、App exit は owner revision を先に更新して新しい route と start を止める。
各 request は取得時の pool identity を持つ lease を最後まで使う。最後の lease が解放されたら reaper が
`shutdown` と `child.wait()` を背景実行し、UI thread は待たない。pack uninstall は revision ごとの retire
barrier が start task、route lease、child shutdown の完了を確認してから directory を削除する。
`AppRetired` は absorbing state で、遅い backend / install / manual 操作から復帰しない。

### クラッシュ検出 (Step 5 実装済み)

ワーカーが予期せず終了したら:

- `TrtWorkerPool::is_dead: AtomicBool` を `load_model` / `infer` 内の send_cmd
  失敗で立てる。検出パターン:
  - `stdin write: ...` (親→子書き込み broken pipe)
  - `stdin flush: ...`
  - `stdout read: ...`
  - `worker stdout が EOF (子プロセスが予期せず終了した可能性)`
- `ok=false` の正常レスポンス (例: shape mismatch) では `is_dead` を立てない
  (送受信は成立しているので worker は生存)
- request route が `pool.is_dead()` を見て、取得時の pool identity と共に lifecycle owner へ死亡を報告する
- current `Attached.pool_id` と一致する最初の報告だけが pool を外し、同じ request は失敗 tile から
  DirectML へフォールバックする。旧 pool と同じ pool の重複報告は current state を変更しない
- **自動再起動**: owner の recovery budget により death #1、#2、#3 は各 1 回 silent restart し、
  新しい pool が実際に inference を成功したときだけ budget を reset する。成功無しの death #4 は
  `Failed` terminal と floating banner になる
- 起動段階の `ProcessSpawn / Transport / Timeout` は exact episode で 1 回だけ retry し、
  `RuntimeInit / CommandRejected / Protocol / ParentSetup` と lifecycle task panic は直ちに terminal にする
- backend 選択、pack install、通知の「ワーカーを再起動」だけが `Failed` を明示 rearm できる。
  banner の「閉じる」は表示を消すだけで state は変えない
- `TrtWorkerPool::shutdown` 時に `is_dead` なら念のため `child.kill()` してから
  `child.wait()` (子が hang した病理的ケースの保険、kill は冪等)

起動失敗と死亡 terminal は owner の one-shot event から UI banner へ投影する。UI が保持する
`Option<WorkerNotice>` は表示用であり、retry 可否の正本ではない。

## 実装フェーズ

### Step 1: IPC 基盤 (約 2 日)

- `trt_worker_proto.rs` 型定義
- `trt_worker_pool.rs` の骨組み (Spawn/Shutdown/共有メモリ管理)
- ワーカー側エントリ (`run_infer_worker`)
- 最小ハンドシェイク (`load_model` のみ実装、infer は未対応)
- Windows shm の Rust ラッパー (`windows` crate 利用)

### Step 2: 推論 IPC (約 2 日)

- `infer` コマンドの実装 (shm に書き、コマンド送り、shm から読む)
- ワーカー側で `runtime.with_session(kind, |s| s.run(...))` を呼ぶ
- 入出力 shape のシリアライズ・デシリアライズ
- エラー伝搬

### Step 3: メイン側ディスパッチ (約 2 日)

- 共通 upscale request の入口で typed lifecycle owner から request route を一度取得
- ローカル DirectML 経路は既存維持
- TRT 経路は request 全体で同じ worker pool identity を保持
- TRT 経路の Send/Sync 制約クリア (mpsc + Arc<Mutex>)

### Step 4: 設定 UI 変更 (約 1 日)

- 再起動プロンプト撤去
- バックエンド選択 = hot-reload
- ホットリロードのテスト

### Step 5: クラッシュ耐性 + UI 通知 (実装済み)

- `TrtWorkerPool::is_dead` フラグ + `load_model` / `infer` 内の I/O 失敗パターン
  自動判定 (`classify_io_error`)
- `TrtWorkerLifecycleOwner` が start、retry budget、pool identity、terminal failure、retire を一つの
  排他 state と revision で所有する
- `App::poll_trt_worker_notice` は owner の one-shot event を `App::trt_worker_notice` に転写するだけで、
  retry 判断はしない
- `ui_dialogs/trt_worker_notice.rs` が右上に floating Window を出す:
  - メッセージ + [ワーカーを再起動] [閉じる]
  - 時間で消えない (ユーザー認知が必要)
  - TRT エンジンビルダー進捗ダイアログ表示中は隠す

### Step 6: 統合テスト + ドキュメント (約 1-2 日)

- 全モデルでベンチ (DirectML / TRT for upscale / DirectML for MI-GAN を確認)
- 既存テスト (test_ai_upscale 等) が新パスでも通るか
- マニュアル更新 (再起動が要らなくなった旨)

合計 **約 9-10 営業日 (≈ 2 週間)**。

## 互換性とリスク

### 既存ユーザーへの影響

- Phase 2-full の再起動プロンプトを撤去するが、設定は維持される (`ai_backend` は
  そのまま)
- 既存 TRT pack は無変更で再利用可能
- 既存エンジンキャッシュは無変更で再利用可能 (ワーカー化で hash は変わらない)

### 主要リスク

1. **共有メモリの競合状態**: ワーカーが応答しない、shm が壊れる
   → 対策: タイムアウト + クラッシュ検出で DirectML に自動退避
2. **大画像時の shm overflow**: タイルサイズが想定外に大きいケース
   → 対策: 最大 shm サイズを overscan で確保 (50 MB 出力でも OK)
3. **複数モデルの並行リクエスト**: 親側で並列発行された場合
   → 対策: 親側 mpsc キューで直列化 (現状でも sequential なので OK)
4. **Worker spawn 失敗 (pack 破損等)**: 起動時にだけ顕在化
   → 対策: spawn 失敗を即検知 → DirectML に切り替え + UI 通知
5. **ORT runtime ABI 変更**: `Microsoft.ML.OnnxRuntime.Gpu.Windows` のメジャー
   バージョンが変わるとワーカーは再ビルド必要
   → 対策: pack バージョンと exe バージョンを manifest で照合 (既存 INSTALL_OK)

## TRT エンジン事前ビルド (Phase 2 既存) との関係

`mimageviewer.exe --tensorrt-build <model>` (既存、Phase 2-full step 2) は
**そのまま残す**。役割:

- 設定 UI の「全エンジンを今すぐビルドする」ボタンから呼ばれる
- 各モデルの engine cache を populate する (ワーカープール起動を待たずに事前準備)
- ワーカープール経由でも初回エンジンコンパイルは発生するが、事前ビルド済みなら
  ワーカー起動の瞬時化 (cold start ~3 秒、warm start ~30 秒以上短縮)

つまり:
- `--tensorrt-build`: 短命プロセス、エンジン compile + 終了。事前準備用。
- `--tensorrt-infer-worker`: 長命プロセス、コマンド受信 + 推論ループ。実行時用。

両者は別々のサブコマンド、別々のライフサイクル。

### ⚠️ warmup 推論が必須 (Apr 28 追記)

`run_worker_process` は `runtime.load_model()` だけでなく **runtime と同じ
shape のダミー入力で `session.run()` を 1 回**走らせる必要がある。

**理由**: ORT TensorRT EP は動的形状モデル (Real-ESRGAN / NMKD-Siax /
RealCUGAN / MI-GAN) では engine compile を最初の `session.run()` まで遅延
する仕様。`load_model` だけでは engine cache に空ファイル / 不完全ファイル
しか書かれず、runtime 1 タイル目で 30〜60 秒の hang が出る。

実例 (Apr 28 のユーザー報告):

- 「全エンジンビルド」で対象モデル全て成功表示
- TRT に切替えてフルスクリーンで上下キー操作
- ログに `session_run=53389.690 ms` (= 53.4 秒) 等の異常値
- フルスクリーン中はその時間で次画像へ移動 → cancel
- アップスケール成功 6 / 失敗 413 の壊滅的な体験

修正は `tensorrt_builder.rs::warmup_input_shape(kind)` で各 ModelKind の
runtime shape を返し、`load_model` 直後にダミー `session.run()` する形で
実装。shape 一覧:

| ModelKind | warmup shape (NCHW) | 由来 |
|---|---|---|
| DenoiseRealplksr | 1×3×256×256 | モデル仕様 (固定) |
| InpaintMiGan | 1×**4**×512×512 | `ui_erase.rs::MIGAN_SIZE`、4 ch (RGB+mask) |
| UpscaleRealEsrGeneralV3 | 1×3×512×512 | TRT tile=512 (pack v3 では build しないが warmup shape は残す) |
| その他 Upscale 4 種 | 1×3×256×256 | TRT tile=256 |

これらは `upscale.rs::model_tile_size` / `ui_erase.rs::inpaint_migan`
の実 runtime shape と一致させてある。
変更時は同期忘れに注意 (一致しないと再び 30〜60 秒 hang が再発する)。

副作用: 「全エンジンビルド」の所要時間が `LoadModel × 対象モデル数 ≈ 数秒` から
`(LoadModel + warmup) × 対象モデル数 ≈ 5〜15 分` に伸びる。これが本来想定していた
コンパイル時間で、ユーザー向けマニュアルにも「初回 5〜15 分」と書いてある
(短すぎたのが今までバグ)。

## Phase 3 パフォーマンス測定結果

Phase 3 着手前に懸念していた「ワーカー化で per-tile IPC overhead が大きく出るのでは」
という点を実測で検証した結果のサマリ (RTX 4090、Windows 11、ORT GPU 1.24.2、
TensorRT 10.16、CUDA 12.9 にて)。

### IPC オーバーヘッドの最適化フェーズ

worker pool を導入した素朴実装からの段階的最適化:

| 実装 | nmkd_siax_4x (1024² 入力) wall total | per-tile session_run |
|------|-------------------------------------:|---------------------:|
| Phase 3 Step 3 (毎タイル shm create/open) | 484 ms | 21 ms |
| Phase 3 Step 3.5 (永続 shm 再利用) | 361 ms | 21 ms |
| Phase 3 Step 3.6 (zero-copy slice cast) | 280 ms | 21 ms |
| Phase 2 直接 TRT (参考、worker 不使用) | 270 ms | 21 ms |

zero-copy 化後、Phase 3 worker のオーバーヘッドは **1〜4 ms/tile** (16 タイル合計
~30 ms) まで縮まり、Phase 2 直接 TRT との差はノイズに埋もれる規模になった。
当初懸念の「~15 ms/tile」は永続化前の素朴実装値。

### bench セッション間のばらつき

Step 3.6 完了後 → Step 4/5 着手前に追測したところ、同じバイナリ・同じ engine cache
でも `session.run` 自体が 21 ms から 35 ms に増えるケースを観測した。原因切り分け:

1. `--legacy-direct-trt` (Phase 2 互換、worker 不使用) でも 35 ms 出る
   → アーキテクチャ起因ではない
2. `MIV_TRT_BENCH_LOOP=5` で同 tensor を 5 連続 session.run、全回 30〜36 ms 均一
   → GPU 初回 warmup や sleep ではない (それなら 1st だけ遅い)
3. `SetPriorityClass(HIGH_PRIORITY_CLASS)` を子プロセスに設定 → 効果なし
   → Win32 スケジューラ粒度ではない

結論: GPU 熱・他プロセス影響・Windows のバックグラウンドタスク等の **環境要因**。
GPU が冷えた状態 / 他に重いプロセスがいない状態で実測すると 21 ms に戻る。
本番運用でも同様の揺らぎが起きうるため、ユーザー向け数値は「最良 21 ms、混雑時
35 ms」のレンジで認識する。

### モデル別の DirectML / TensorRT 比較 (FP16、Phase 3 Step 3.6 時点)

| モデル | DirectML wall (ms) | TRT (worker) wall (ms) | 倍率 |
|---|---:|---:|---:|
| upscale_realesrgan_x4plus | ~3500 | ~1800 | ~1.9x |
| upscale_realesrgan_anime6b | ~3200 | ~960 | ~3.4x |
| upscale_realcugan_4x | ~3800 | ~2700 | ~1.4x |
| upscale_nmkd_siax_4x | ~4000 | ~1500 | ~2.7x |
| denoise_realplksr | ~1100 | ~240 | ~4.5x |

(画像サイズ 1024×1024、タイル境界条件込みの wall。手元の overnight bench から、
個別タイル `session_run` ではなく upscale 全体時間)

これらの倍率はマニュアル `htdocs/.../settings.html` の「アップスケール 1.4〜3.4 倍、
ノイズ除去 約 4.5 倍」表記の根拠。

### `upscale_realesrgan_general_v3` (= 高速汎用) を pack に含めない理由 (pack v3)

2026-05 に取り直した bench (RTX 4090、tile=512、in-process DirectML vs TRT worker IPC):

| 入力サイズ | tile 数 | DirectML wall | TRT wall | TRT/DirectML |
|---|---:|---:|---:|---:|
| 480×360 | 1 | 65.7 ms | 64.1 ms | 1.03× (互角) |
| 640×480 | 2 | 127.2 ms | 115.4 ms | 1.10× (TRT わずか勝ち) |
| 1280×720 | 6 | 355.8 ms | 342.5 ms | 1.04× (互角) |
| 1920×1080 | 12 | 651.2 ms | 718.9 ms | 0.91× (DirectML わずか勝ち) |

GeneralV3 は元から軽量モデル (= 1 tile あたり ~30 ms) で TRT の最適化余地が小さい。
worker IPC overhead (~5-10 ms/tile) を払うと利得が完全に相殺される。よって pack v3
からは engine を同梱せず、`trt_worker_lifecycle::model_uses_trt_worker` が GeneralV3 を
in-process DirectML へ送る運用に切り替えた。tile 数が多い長尺動画でも GeneralV3 は
DirectML の方が速い。

なお他のアップスケール 4 モデル + denoise は同じ 2026-05 bench で 1.5-2.8× の改善が
維持されているので pack 同梱を継続。

---

## 抽象化評価 (v0.9.0 リリース時点)

TRT サブシステムの責務分割は **clean** で、video / VST3 のような肥大ファイル問題は
ない。ファイル構成と現在のサイズ:

| ファイル | 行数 | 責務 | 評価 |
|---|---:|---|---|
| `runtime.rs` | — | AiRuntime + multi-EP dispatch + process 共通 lifecycle への接続 | ✅ |
| `trt_worker_lifecycle.rs` | — | typed state、start/retry、request route、pool identity、retire barrier | ✅ |
| `tensorrt_pack.rs` | 67 | pack のロード判定 | ✅ |
| `tensorrt_builder.rs` | 163 | `--tensorrt-build` 子プロセス (engine 事前ビルド) | ✅ |
| `tensorrt_installer.rs` | 1053 | オンラインインストーラ + manifest fetch + DL UI | ⚠ 1000 行超だが UI とロジックが緊密 |
| `trt_worker_pool.rs` | 604 | pool 管理 + IPC + crash 検出 | ✅ |
| `trt_worker_proto.rs` | 217 | IPC プロトコル型 (Cmd / Resp) | ✅ |
| `trt_worker_runtime.rs` | 424 | worker subprocess エントリポイント | ✅ |
| `trt_worker_shm.rs` | 256 | shm 管理 (CreateFileMapping ラッパー) | ✅ |
| `ui_dialogs/trt_install.rs` | 467 | install ダイアログ | ✅ |
| `ui_dialogs/trt_worker_notice.rs` | 153 | 通知バナー | ✅ |

`tensorrt_installer.rs` は 1053 行と大きめだが、HTTP DL + 進捗報告 + 一時パス /
manifest 検証 / final move + UI コールバックを一連で行うインストール ロジックで、
責務が「pack をローカルに展開する」に閉じている。ロジックと UI の分離が必要に
なった時点で `installer/core.rs` + `installer/ui.rs` に分けるのが自然 (Phase 10+)。

### 自動再起動と owner

§1.243 で silent recovery、起動失敗、pool identity、明示 rearm、retire を
`TrtWorkerLifecycleOwner` へ移した。App は backend / pack / manual / exit event を渡し、owner の
terminal event を banner へ投影するだけである。通常表示、prefetch、book、materializer、video、
Remote は同じ request route API を使う。詳細な不変条件と回帰は
[tensorrt-worker-lifecycle-plan.md](tensorrt-worker-lifecycle-plan.md) を正本とする。
