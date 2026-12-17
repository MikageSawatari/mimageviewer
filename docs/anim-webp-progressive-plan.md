# アニメーション画像を全コマを読み終える前から再生する (§1.1082) — 計測と設計

- 状態: **設計 (第 4 版、2026-12-14。独立レビュー 1 回目 REVISE [P1 なし・P2 4 件・P3 1 件]、2 回目 REVISE [P1 なし・P2 3 件・P3 1 件]、3 回目 REVISE [P1 なし・P2 2 件・P3 1 件] を反映し、4 回目 ACCEPT。2026-12-14 朝の利用者の判断 [§8] で B が変わったので、段 2 の開始の時点と待つ間の表示を直した第 5 版、その独立レビュー 5 回目 REVISE [P1 なし・P2 2 件・P3 1 件] を反映した第 6 版。6 回目 ACCEPT_WITH_CHANGES [P3 1 件: B′ の書き方] を反映。§8 の B′ は 2026-12-14 に利用者が (b) を選んだ)。段1は設計担当の共有runnerで関連1246件・新規38件成功との報告を受け、a5d21ef3fへコミット済み。段2は実装済み・共有runnerでの検証待ち (末尾の実装記録)、収録版は v6.3 予定**。設計時のagyへの第3の意見は統括の判断で頼まなかった (2026-12-14)。§4.7 の detached の境界は、統括と独立レビュー (Sol xhigh) の双方が 2026-12-15 に合意し、設計担当が [detached-rework-plan.md](detached-rework-plan.md) §11 へ記録した (`965372a7e`)。 **2026-12-15 夜、利用者の決定で WebP・APNG の開始を案 S (2 コマ目で始め、追いつかなければ末尾で待つ) に置き換えた (§8 の S)。GIF は今どおり (§9)。**
- 担当: 計測・設計 = ClaudeCode Opus 5.5。計測の区間と計測テストの実装 = Codex GPT-6.1 Sol / high。
- 出どころ: 5ch 新スレ >>150 (>>151 も追認)。バックログ [§1.1082](next-release-backlog.md)。
- 対象: アニメーション WebP。GIF・APNG も同じ経路を通るので同じ形で扱う (§6)。

## 1. 今の流れと待ちの場所

コードの参照は 2026-12-14 の master (4e22e7fb6)。

1. worker (`src/app.rs` の fullscreen 読み込み、`FsLoadPurpose::Display` / `AnimationPromotion`) が
   `decode_canonical_image` → `fs_animation::decode_*_frames_from_reader` を呼び、`into_frames()` を最後まで回す。
   毎コマ、GPU 上限への縮小と `ColorImage::from_rgba_unmultiplied` の変換をする。
2. 全コマがそろってから、終端の 1 通 `FsLoadResult::Animated(frames)` を送る。
   その前に届くのは `DimsOnly` と `AnimationExpansionStarted` (「アニメーションを読み込み中…」の表示) だけ。
3. UI スレッドの `poll_prefetch` が、upload backlog の 1 要素として受け取り、**全コマ分のテクスチャを 1 フレームで**
   作る (各コマで `ColorImage` の複製と `ctx.load_texture`)。GPU への実際の書き込みは、その直後の paint で
   egui-wgpu の `update_texture` が全コマ分まとめて行う。
4. `FsCacheEntry::Animated` ができた時点で再生が始まる。

先読み (`FsLoadPurpose::Prefetch`) は `AnimationPolicy::FirstFrameOnly` で 1 コマ目だけの静止画
(`StaticAnimationState::FirstFrameOnly`) を作る。表示に入ると `start_animation_promotion_if_needed` が
`AnimationPromotion` の読み込みを始め、上の 1〜4 を通る (昇格)。昇格は表示中のページに属し、
ページを離れると取り消す (`src/app.rs` 89411 付近)。通常の `Display` の読み込みは、ページを離れても
先読みの範囲にある間は最後まで続く。

## 2. 計測

### 2.1 測り方

- 計測の区間 (このブランチで追加、製品の挙動は変えない):
  - worker の `fs.decode_end` に `first_frame_ms` / `second_frame_ms` (worker の開始から)、
    `decode_iter_ms` (`into_frames()` の `next()` の合計)、`convert_ms` (縮小 + 変換の合計)、`w` / `h` / `source_w` / `source_h`。
  - UI の受け取りに `fs.ready` (`result_kind="animated"`、`upload_ms`、`clone_ms`、`load_texture_ms`、`frames`、`bytes`、
    `promotion`、`since_expansion_ms`)。
- 計測テスト: `fs_animation::gpu_tests::measure_1082_animated_decode_and_upload` (ignored、GPU group)。
  製品を起動せず、製品と同じ関数 (`decode_canonical_image`、`load_animation_textures`) と egui-wgpu の
  `Renderer::update_texture` で、デコード・UI での登録・GPU への書き込みを段ごとに測る。
- 試験用の画像: `scripts/gen_anim_webp_fixtures_1082.py` (Pillow) で合成する。図形・色の帯・英数字だけ。
  色の帯が毎コマ横に流れるので、全コマが画面全体で変わる (WebP の部分矩形が効かない、デコードが一番重い形)。
  出力先は `target/anim-webp-1082/` (コミットしない)。

| 名前 | 大きさ | コマ数 | 方式 | ファイルの大きさ |
| --- | --- | --- | --- | --- |
| a_720p_30f_lossy | 1280×720 | 30 | lossy q80 | 0.4 MB |
| b_1080p_60f_lossy | 1920×1080 | 60 | lossy q80 | 1.4 MB |
| c_1080p_60f_lossless | 1920×1080 | 60 | lossless | 0.6 MB |
| d_1080p_240f_lossy | 1920×1080 | 240 | lossy q80 | 5.7 MB |
| e_4k_120f_lossy | 3840×2160 | 120 | lossy q80 | 6.5 MB |


### 2.2 結果 (2026-12-14、メイン PC、計測テストの 1 回目)

- 実行: run-heavy 経由の `cargo nextest run --cargo-profile dev-runtime -p mimageviewer --lib --run-ignored only -E "test(/fs_animation::gpu_tests::/)" --no-capture`。
  `dev-runtime` は opt-level 2・LTO なし (配布版は opt-level 3・thin LTO)。絶対値は配布版より少し遅い側に出る見込みで、比率を読む。
  既定の test プロファイル (最適化なし) では image-webp のデコードが約 20 倍遅く、4K のファイルで 300 秒の時間切れになった。最適化なしの数字は使わない。
- GPU は RTX 4090 (DX12)。1 回だけの計測で、ばらつきは見ていない (`MIV_1082_REPEAT` で繰り返せる)。
- ファイル (`decode_file`) とバイト列 (`decode_bytes`、ZIP 内の経路に相当) の差は 5% 以内だったので、表はファイルの値。

**開始までの待ち (worker)**

| 画像 | 全コマのデコード | うち `next()` | うち変換 | 1 コマ当たり | 1 コマ目 | 2 コマ目 | 1 コマ目だけの静止画 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 720p×30 lossy | 340 ms | 318 ms | 21 ms | 11 ms | 13 ms | 25 ms | 10 ms |
| 1080p×60 lossy | 1,463 ms | 1,366 ms | 97 ms | 24 ms | 22 ms | 46 ms | 21 ms |
| 1080p×60 lossless | 584 ms | 495 ms | 89 ms | 9.7 ms | 8 ms | 19 ms | 6 ms |
| 1080p×240 lossy | 5,902 ms | 5,517 ms | 385 ms | 25 ms | 23 ms | 46 ms | 21 ms |
| 4K×120 lossy | 10,989 ms | 10,262 ms | 726 ms | 92 ms | 87 ms | 183 ms | 77 ms |

**UI スレッドでの作成 (受け取った 1 フレームの中)**

| 画像 | 総バイト | 複製 (`clone`) | `load_texture` | GPU への書き込み (`update_texture`、CPU 側) | 1 コマの最大 | GPU の完了待ち |
| --- | --- | --- | --- | --- | --- | --- |
| 720p×30 | 111 MB | 5 ms | 0.03 ms | 21 ms | 15 ms | 5 ms |
| 1080p×60 lossy | 498 MB | 23 ms | 0.07 ms | 84 ms | 14 ms | 21 ms |
| 1080p×60 lossless | 498 MB | 24 ms | 0.07 ms | 63 ms | 9 ms | 23 ms |
| 1080p×240 | 1,991 MB | 97 ms | 0.3 ms | 347 ms | 21 ms | 91 ms |
| 4K×120 | 3,981 MB | 181 ms | 0.3 ms | 652 ms | 19 ms | 273 ms |

### 2.3 読み取り

1. **開始までの待ちは、ほぼデコードそのもの。** 4K×120 で 11.0 秒のうち 93% が image-webp の `next()`、変換は 7%。
   ZIP とファイルの差は無い。全コマを待つ限り、UI 側をどう直しても開始は縮まない。
2. **1 コマ目・2 コマ目はすぐできる。** 4K でも 1 コマ目 87 ms、2 コマ目 183 ms。デコードがコマの間隔に
   追いつくアニメは、2 コマ目で再生を始めれば 1080p×60 の開始は 1.6 秒から 50 ms 前後になる見込み (推定)。追いつかないアニメの開始は §5。
3. **UI の止まりは、作成の 1 フレームに集中している (推定)。** 隔離した計測での CPU の処理時間として、複製と GPU への書き込み
   (製品では paint の中) を足すと、4K×120 で約 0.83 秒、1080p×240 で約 0.44 秒、1080p×60 で約 0.11 秒になる。製品のフレームの止まりを
   直接測った値ではない (GPU の完了待ちは別で、次の present が待つ可能性がある。計測テストは GPU への書き込みの前に `frame_pixels` を
   捨てていて、メモリの持ち方も製品と違う)。1 コマ当たりの平均は 4K で約 7 ms、1080p で約 2 ms だが、**1 コマの最大は 19〜21 ms で、
   60 Hz の 1 フレーム (16.7 ms) を超えることがある**。1 フレーム 1 枚に分ければ止まりはコマ数に比例しなくなるが、
   1 フレームの最大の長さは段 1 の実装の後に perf ログ (`analyze_perf.py hitches`) で別に確かめる。
4. **複製は要らない。** `pixels.as_ref().clone()` は全コマを CPU 上で一度ずつ写す (4K×120 で 181 ms と、一時的に 4 GB)。
   egui の `load_texture` は `Arc<ColorImage>` をそのまま受け取れる (`impl From<Arc<ColorImage>> for ImageData`、`vendor/epaint/src/image.rs`)。
   保持している `frame_pixels` の `Arc` を渡せば、同じ画素のまま複製が消える。
5. **デコードの速さと、コマの間隔の関係。** 試験画像のコマの間隔は 33 ms。1080p (lossy 24 ms/コマ、lossless 10 ms/コマ) は
   読みながら再生しても追いつく。4K (92 ms/コマ) は追いつかず、読みながら再生すると 1 周目は本来の約 3 分の 1 の速さになる。
   利用者の判断 (§8 の B) で、こうしたアニメは普通の速さで最後まで再生できる時点まで待ってから始める (§5)。
6. 試験画像は全コマで画面全体が変わる、デコードの重い側の作り。実際の画像で変わる範囲が狭いものは、もっと速い見込み (未計測)。
   GIF・APNG は試験画像を作っておらず、未計測。

## 3. 方針の全体

段を 2 つに分ける。どちらも同じ受け渡しの形 (§4) を使い、段 2 は worker が送る時点だけを変える。

- **段 1: UI の止まりをなくす。** 受け取った全コマを 1 フレームで作らず、1 フレーム 1 枚ずつ作って追記する。複製もやめる。
  開始の時点は今と同じ (全コマのデコードの後) だが、作成の 1 フレームの止まり (4K×120 で約 0.83 秒) が消える。
- **段 2: 間に合う時点で再生を始める。** worker は 2 コマ目ができた時点で受け渡しを始め、残りはデコードしたものから送る。
  WebP・APNG は、頭と一緒に `Start` を送り、2 コマ目がそろった時点で再生を始める (案 S、§8 の S、2026-12-15 の利用者の決定)。
  デコードが追いつかない重いアニメは、末尾で次のコマを待ちながら進むので 1 周目がゆっくりになり、全コマがそろった 2 周目から
  普通の速さになる (コマは飛ばさない)。1 周目の読み込みが終わるまで進み具合を出し続ける (§4.8)。
  第 6 版の「間に合うと見込めた時点で始める」(§8 の B′ の (b)) は段 2 で一度実装し (`980f6c041`)、案 S で置き換えた。

段 1 を先に出す理由: 段 2 と同じ UI の仕組み (未完のアニメの再生・追記・取消) をそのまま使い、worker 側の変更が無いぶん、
取消・失敗の組み合わせが少ない状態で UI の仕組みだけを先に確かめられる。段 2 は worker の送る時点と、再生を始める合図を送る時点を変えるだけになる。

## 4. 受け渡しの形 (段 1・段 2 共通)

### 4.1 メッセージ

- 終端の `FsLoadResult::Animated(Vec<...>)` を、`FsLoadResult::AnimatedStream` に置き換える。中身は
  1 コマ目 (`ColorImage` と delay)、残りのコマを受け取る `Receiver<AnimationStreamMessage>`、形式 (`CanonicalAnimatedFormat`)、`source_dims`。
- 頭には総コマ数 `total_frames: Option<u32>` も入れる (WebP・APNG はヘッダにある。GIF は `None`。§5)。
- `AnimationStreamMessage` は `Frame(ColorImage, f64)` / `Start` / `End` / `Failed` の 4 つ。チャネルの順番どおりに届くので、
  `End` と `Failed` は必ず最後のコマの後に来る。`Start` は再生を始めてよいという worker の合図で、1 回だけ、`End` より前に来る
  (来ないまま `End` が来てもよい。§4.4)。
- `AnimatedStream` は今の `Animated` と同じく **fs_pending の終端** として扱う (受け取ったら fs_pending から外す)。
  upload backlog にも今の `Animated` と同じ 1 要素として入る。backlog の「同じ idx は新しい方で置換」(`src/app.rs` 106063) は、
  ストリームの頭 (1 コマ目と受信口) の 1 要素にだけ効き、追記のコマは backlog を通らないので衝突しない。
- 今の終端の受け取り (`completed.retain`、`src/app.rs` 106049) は fs_pending を外して ticket を disarm する。`AnimatedStream` のときだけ、
  disarm せずに ticket を backlog の要素へ移し、エントリを作るときにストリームへ移す。backlog で置き換えられた・捨てられた頭は、
  ticket の Drop で取消が立つ。

### 4.2 未完のアニメは、自分のストリームを持つ (所有者を 1 つにする)

- `FsCacheEntry::Animated` に `stream: Option<AnimationStream>` を足す。`None` = 全コマそろっている (今と同じ)。
  `AnimationStream` は受信口と、fs_pending から引き継いだ `FsPageLoadTicket` を持つ。
- **ストリームの寿命 = エントリの寿命。** エントリが捨てられる (先読みの範囲の外・世代の更新・フォルダの切り替え・置き換え) と、
  ticket の Drop が取消を立て、受信口が落ちる。worker はコマの境目の取消の確認と、送信の失敗で止まる。
  動画 (`FsCacheEntry::Video` がデコーダを持つ) と同じ形。fs_pending と fs_cache に別々に「未完」を持たせないので、
  両方の食い違い (fs_pending が消えたのに未完のまま、など) が起きない。
- `End` を受けたら `stream = None` にし、ticket を disarm する (今の終端の受け取りと同じ)。
- 「未完か」は `stream.is_some()` だけで決まる。`AnimationStream` には、再生を始めてよいか (`playable: bool`、`Start` で立つ)、
  総コマ数 (`total_frames`)、待つ間の表示の起点 (`expansion_started_at`。今の表示の helper が返す実効の起点、つまり `purpose` の昇格の開始時刻、無ければ
  fs_pending の `animation_expansion_started_at` をそのまま引き継ぐ。昇格では確認の通知を送らない [`src/app.rs` 88471] ので、
  fs_pending の値だけを写すと起点が無くなる。独立レビュー 5 回目 P3) も持たせる。どれもストリームの中に
  あるので、`stream = None` (全コマそろった) になれば一緒に消え、エントリの外に別の印は残らない。`playable` はエントリの中身
  (コマ数など) からは導けない (始める時点は worker のデコードの速さで決まる、§5) ので、ストリームの中の 1 つだけ足す。
  取り得る組み合わせは「そろっている」「未完で待つ」「未完で再生中」の 3 つ。

### 4.3 追記 (背景の service 1 回につき、ストリームごとに 1 枚)

- **追記は、各 viewer context の背景の service で行う。** 場所は、各 viewer context の 1 回の update で 1 度だけ呼ばれる背景の service
  (`ContextAsyncOwner::FullscreenDecode.service(..., Background)` → `poll_prefetch(ctx, PollPrefetchOrigin::TopLevel)`、
  `src/app.rs` 109146・`src/app/viewer_context_registry.rs` 3139) の upload の後。順番は「upload → 寿命の判定 → 追記」。
  残ったストリーム (表示中のページのもの) から `try_recv` を **1 通だけ**行い、`Frame` ならその 1 枚だけテクスチャを作って末尾に足す。
  一時停止中も追記は続ける。
  - fullscreen viewport の描画準備から呼ばれる `poll_prefetch` (`PollPrefetchOrigin::FullscreenViewport`、`src/ui_fullscreen.rs` 37702) では
    追記しない。同じ update の中で 2 回目の呼び出しになるため (独立レビュー 1 回目 P2)。
  - 描画の呼び出し (`advance_animation`) には置かない。ページ一覧の間は描画そのものが呼ばれず (`paged_viewer_materialization_allowed`、
    `src/ui_fullscreen.rs` 52095)、連結読みの分割表示では同じ元画像が 2 段に描かれて 2 回呼ばれる (`src/ui_fullscreen.rs` 10638・54390)
    ため、描画に結び付けると止まったり 2 枚になったりする (独立レビュー 2 回目 P2)。ストリームは元画像 (idx) ごとに 1 つなので、
    service で idx ごとに 1 回ずつ見れば、描画の回数に左右されない。
  - 背景の service は 1 回の UI の pass (`App::ui` の 1 回) に 1 度だけ `TopLevel` の `poll_prefetch` を呼ぶ (独立レビュー 3 回目で確認。
    汎用の owner 巡回は `FullscreenDecode` を除外している、`src/app/viewer_context_registry.rs` 3070)。
  - **上限は「1 回の pass でストリームごとに 1 枚」とし、描画 1 フレームの枚数は数えない。** egui は `request_discard` で同じフレームを
    再実行する (`vendor/egui/src/context.rs` 1239、既定の `max_passes` は 2) ので、1 フレームで 2 枚になり得る。今の upload backlog の
    「1 フレーム 1 枚」も実際は `poll_prefetch` の 1 回ごとで、同じ性質を持つ。目的は 1 フレームの仕事をコマ数に比例させないことで、
    定数で抑えれば足りる。フレーム番号を覚えて 1 フレーム 1 回に絞る状態は足さない (独立レビュー 3 回目 P2 への回答)。
  - 頭を採用した回は、そのページで 2 枚 (頭の 1 コマ目 + 追記の 1 枚) になり得る。見開きで両方が未完なら 1 回に 2 ページぶん。
    これらも定数の上限として許す。
- 受信口そのものが待ち行列になる。UI 側に新しい待ち行列は作らない。
- テクスチャは `frame_pixels` の `Arc` を共有して作る (複製しない、§2.3 の 4)。名前は今と同じ `fs_{key}_f{fi}`。
- ページめくりの確定前 (`fs_page_turn_decision_for_frame`) は、今の backlog と同じ判定を追記にもかける。対象ページの upload も止める
  `Deferred` の分岐を含めて、今の規則を変えない。ページめくりの開始時の扱いは §4.7。
- **描き直しの要求**: worker は egui の context を持たず、今も読み込み中は UI が毎フレーム描き直して結果を受け取っている
  (`handle_fs_repaint` の `image_loading`、poll の方式)。表示中のページに未完のストリームがある間は、同じく毎フレーム描き直しを要求する
  (今と同じ poll の方式を採る。worker から UI を起こす仕組みは足さない)。`End` / `Failed` / 切断、または §4.5 で戻した時点で止まる。
  末尾で次のコマを待っている間も、再生の期限 (`next_frame_at`) は据え置く。期限が過ぎていると `handle_fs_repaint` は 0 秒後の
  描き直しを予約するが、上の毎フレームの要求と重なるだけで、描き直しの頻度は増えない。
  - **総費用は未計測。** 毎フレーム描き直す期間は今と変わる (段 1 は全コマのデコードの後、残りのコマを取り込む間も続く。
    段 2 は再生しながら読み続ける間ずっと続く)。段 1・段 2 のそれぞれで、描き直したフレーム数・続いた時間・UI と GPU の負荷を
    perf ログで今と比べる (独立レビュー 2 回目 P3)。

### 4.4 再生

- `advance_animation` (`src/ui_fullscreen.rs` 32978) の進め方だけを変える。`stream` があって `playable` でなければ進めない
  (1 コマ目を見せたまま待つ)。`Start` を受けたとき、または `Start` の無いまま `End` を受けたときに、`current_frame` は 0 のまま、
  再生中 (`Playing`) なら `next_frame_at` を「今 + 1 コマ目の delay」に置き直してから進め始める (待った時間で 1 コマ目を飛ばさない)。
  一時停止中 (`Paused`) なら置き直さず、再開の今の処理に任せる。
- 再生を始めた後は、次のコマが届いていれば進める。末尾にいて `stream` があれば、
  進めずに待つ (`next_frame_at` はそのまま。次のコマが届いた最初のフレームで進む)。`stream` が無ければ今どおり 0 に戻る。
- 「全コマがそろっている」前提の読み手は `advance_animation` の `% frames.len()` だけ (§1 の grep の結果、backlog §1.1082。
  独立レビューでも、描画・分析・比較・寸法・VRAM 集計の読み手に追加は見つからなかった)。
  ほかの読み手は `current_frame` のコマか `frames.first()` を読むので、未完でもそのまま動く。
  VRAM の集計 (`src/app/vram_accounting.rs`) はその時点のコマを数えるので、追記に合わせて増える。
- 一時停止・再開 (`toggle_animation` / `pause_animation`)、リモート操作中の一時停止 (`remote_session_blocks_local_control`、
  `consume_remote_animation_pause_restore`) は、エントリを作る時点で今と同じ判定をする。

### 4.5 表示から外れたとき (寿命の判定を 1 か所に)

- **表示中でない未完のアニメは、ストリームを捨て、1 コマ目の静止画 (`StaticAnimationState::FirstFrameOnly`) に戻す。**
  1 コマ目のテクスチャと `frame_pixels[0]` はそのまま使う。戻ってきたら、今の昇格 (`start_animation_promotion_if_needed`) が読み直す。
  未完のアニメが存在するのは表示中のページだけ、という形になる。表示から外れたページで裏で読み続ける状態を作らない。
- **判定の規則は 1 つ。** `poll_prefetch` の upload の後で、呼ばれるたび (背景の service と fullscreen viewport の両方) に
  「表示中のページの集合」を求め、`stream` を持つエントリのうち集合に無いものを戻す。同じ判定を何度しても結果は同じ (冪等) なので、
  呼び出しの回数は問題にならない。fullscreen viewport の poll で採用した頭も、その poll の中で判定を通る (独立レビュー 3 回目 P3)。
  表示が変わる入口ごとに戻す処理を置かない (独立レビュー P2: 連結読みは昇格の取消を別の所 `src/ui_fullscreen.rs`
  53720 で行い、見開き→単ページの組み替えは `normalize_spread_position` が早く return して `update_prefetch_window` を通らないことがある。
  入口に置くと、こうした経路の漏れがそのまま残る)。集合は fs_cache のエントリの有無と現在の表示から毎回求めるので、新しい状態は持たない。
- **判定の時点のずれ**: 背景の service は ROOT のキー入力の前に走り (`src/app.rs` 109183)、連結読みは描画の後に再アンカーする
  (`src/ui_fullscreen.rs` 54585)。同じフレームの中で後から表示が変わった分は、次の poll で反映する (遅れは poll 1 回ぶん)。
  表示中の未完のストリームがある間は毎フレーム描き直す (§4.3) ので、次の poll は必ず来る。遅れの間に追記される枚数は 1〜2 枚。
- **upload backlog にある頭は、この判定では扱わない。** 頭は今の終端の結果と同じく backlog で upload を待ち、採用された後に
  上の判定を通る (採用された回のうちに戻る)。昇格の頭で表示中でないものは、今の upload の照合 (`src/app.rs` 106277 付近) が
  採用せずに捨てる (今のまま。ticket の Drop で取消が立つ)。backlog の頭を別の結果に作り替えることはしない
  (作り替えると、結果と一緒に持つ `purpose` を合わせて変える必要が出て、昇格の目的のまま静止画が採用されると `PromotionFailed` に
  なってしまう。独立レビュー 3 回目 P2)。頭が backlog で待つ間も worker はデコードを続けるが、量は今の終端の結果
  (全コマ) と同じで、待つのは upload の順番の間だけ。
- **表示中の集合は、昇格と同じ 1 つの helper で求める。** 今は、単ページ・見開き (`page_is_displayed(idx, current, partner)`、
  `src/app.rs` 89411 付近) と連結読み (`units[current_pos].source_indices()`、`src/ui_fullscreen.rs` 53720 付近) で書き方が 2 つある。
  これを 1 つの helper (`animation_display_set()` など) にまとめ、昇格の受け付け・取消の 2 か所と、
  ストリームの寿命の判定で共有する (書き方を 1 つにする整理。今の昇格の挙動は変えない)。
- **集合が空になる場合**: fullscreen でないとき、**ページ一覧 (page overview) を開いている間** (`fullscreen_idx` は残るが、
  ページの描画は止まる。`src/app/page_overview.rs` 315・`src/ui_fullscreen.rs` 52095)。ページ一覧の間に読み込みを続けると、
  描かれないまま画素と毎フレームの描き直しが続くので、1 コマ目に戻し、一覧を閉じた後の昇格で読み直す (独立レビュー 2 回目 P2)。
  ページ一覧の間の昇格の受け付けも、同じ helper を使えば止まる (今の昇格が一覧の間にどう振る舞うかは、helper にまとめるときに確かめ、
  変わるなら実装の報告に書く)。
- **頭を採用するときも同じ判定を通る。** 先読み無しで開いた (`Display`) 読み込みは、ページを離れても先読みとして続くので、
  離れた後に頭が届くことがある (独立レビュー P2)。今の upload の表示の照合 (`src/app.rs` 106277 付近) は昇格だけを対象にしているので、
  頭はそのまま採用され、同じ `poll_prefetch` の中の上の判定で、すぐ 1 コマ目の静止画に戻る。採用と寿命で別の規則を作らない。
- **今との違い (利用者に相談する点、§8 の A)**: 今は、先読み無しで開いたアニメは、ページを離れても先読みの範囲にある間は
  裏で最後まで読み続け、戻ったときにそろっていればすぐ全コマで再生する。この案では、読みかけで離れると 1 コマ目に戻り、
  戻ったときに読み直す (段 2 なら §5 の開始の条件を満たした時点で再生が始まる)。先読みからの昇格は今も離れると取り消しているので、変わらない。

### 4.6 失敗と取消

- 取消 (ページ移動・エントリの破棄): worker は取消の印か送信の失敗で止まり、何も送らない。UI 側は何もしない (エントリと一緒に消える、
  または §4.5 で 1 コマ目に戻っている)。
- 段 1 では、デコードの失敗はすべて `AnimatedStream` を送る前に起きる (worker が全コマを読んでから送るため)。今と同じ扱い
  (静止画への fallback) になる。
- 段 2 で、送り始めた後にデコードが失敗したら `Failed` を送る。UI は 1 コマ目の静止画 `StaticAnimationState::PromotionFailed` に落とす
  (今の昇格の失敗と同じ。自動の再試行はしない)。worker が `End` も `Failed` も送らずに消えた (受信口が切断) 場合も同じに扱う。
- まれな失敗 (メモリ不足・GPU の失敗など) は、今と同じ扱いのまま。新しい回復の仕組みは足さない (既定の割り切り方針)。

### 4.7 ストリームを止める既存の境界

fs_pending だけを止めている境界は、頭を受け取った後のストリームにも同じく効かせる (独立レビュー P2)。新しい状態は足さない。

- fs_cache のエントリが持つストリーム: §4.5 と同じ「1 コマ目の静止画に戻す」関数を、全部に対して呼ぶ。
- upload backlog にある頭: **backlog から外して捨てる** (ticket の Drop で取消が立つ)。頭の worker はまだデコード中の仕事なので、
  今これらの境界が fs_pending の読み込みを取り消すのと同じ扱いにする。結果を作り替えないので、`purpose` (昇格・
  `ResumeAfterNormalLoad` の元画像の再開など) との食い違いは起きない。失うのは、今の取消で同じ `purpose` の読み込みが失うものと同じ
  (独立レビュー 2 回目・3 回目 P2)。頭は upload が許されない間 backlog に残り、ページめくりの開始でも退避でも backlog は残るため、
  ここで扱う必要がある。

- ページめくりの開始 (`defer_page_turn_full_resolution_work`、`src/app.rs` 97433): fs_pending を全部取り消している。
  エントリのストリームを全部 1 コマ目に戻し、backlog の頭を捨てる (めくりの間は全解像度の仕事を止める、という今の規則に合わせる)。
- viewer context の退避 (`FullscreenDecode::terminate_on_park`、`src/app/viewer_context_registry.rs` 3225): fs_pending を drain して
  取り消している。退避は fs_cache と backlog を残すので、Drop では止まらない。退避のときに、エントリのストリームを全部 1 コマ目に戻し、
  backlog の頭を捨てる。
- context の「処理中か」の判定 (`src/app/viewer_context_registry.rs` 3050、`FullscreenDecode` は `fs_pending` が空でないか): ストリームを
  持つエントリと、backlog にある頭があるときも処理中に数える。
- この 3 つは detached viewer・複数 viewer context の所有の境界に触れる。凍結中の規則に従い、実装の前に、これが症状パッチでなく
  構造的な修正 (止める境界の対象を「fs_pending」から「fs_pending とエントリが持つストリーム」に広げる) であることを、
  ClaudeCode と Codex の双方のレビューで合意し、触れた範囲を [detached-rework-plan.md](detached-rework-plan.md) に記録する。

### 4.8 待つ間の表示 (「アニメーションを読み込み中…」)

利用者の判断 (§8 の C) で、表示は「再生が次のコマを待っている間だけ」だった。2026-12-15 の S で、WebP・APNG は「1 周目の読み込みが
終わるまで出し続ける」に変わった (GIF は C のまま)。表示が出るのは次の 3 つの間。

1. 頭が届く前 (worker が 1・2 コマ目をデコードしている間、fs_pending の `animation_expansion_started_at`)。今と同じ。
2. 頭が届いてから、1 周目の読み込みが終わる (`End`) まで。総コマ数のあるストリーム (WebP・APNG) は、再生しながらでも
   進み具合を出し続ける (2026-12-15 の利用者の決定、§8 の S。スローなのが読み込み中だからと分かるように。150 ms の閾値で
   出たり消えたりさせない)。
3. 総コマ数の無いストリーム (GIF。段 1 の送り方) は今どおり、再生を始めた後に末尾で次のコマを待っている間だけ出す。

- 今の表示 (`draw_animation_expansion_progress`、`src/ui_fullscreen.rs` 61612) を 3 つで共有する。表示の判定は、今の
  `current_animation_expansion_started_at` (`src/app.rs` 97004) を「待つ間の表示に要るもの」を返す 1 つの helper に広げ、
  fs_pending・upload backlog・表示中のエントリのストリームの各候補を見る。描く側は helper の結果だけを使う。
- 候補が複数のときは起点のもっとも古いものを出す。同じ起点なら現在のページを先、次にidxの順とする。
- 2 の間は進み具合を出す。総コマ数がある (WebP・APNG) ときは「アニメーションを読み込み中… 86 / 120」と、割合の帯
  (取り込んだコマ数 `frames.len()` / `total_frames`)。総コマ数の無い GIF は、今と同じ流れる帯とコマ数だけ。
  WebP・APNG は 2 コマ目で再生が始まり、再生しながら `End` まで出し続ける (案 S)。`End` で stream が消えた時点で表示は消える。
  一時停止中も、読み込みが続いていれば出す (読み込みの進み具合なので、再生の状態には依らない)。
- 1・2 は同じ起点 (`expansion_started_at`、§4.2 の実効の起点) を使い、今の 150 ms の表示の遅らせ (`animation_expansion_progress_visible`) もそのまま。
  起点が固定なので、一度出たら `End` まで消えない。1 から 2 へ移るときに表示が消えたり出直したりしない。
  3 (GIF だけ) は、期限 (`next_frame_at`) を 150 ms 過ぎても次のコマが無いときだけ出す
  (短い待ちでちらつかせない)。起点は期限から求めるので、新しい時刻の状態は足さない。`Playing` のときだけ判定し、一時停止中の
  古い期限では出さない。
- 描き直しは §4.3 のとおり、未完のストリームがある間は毎フレーム。

## 5. worker の送り方

- **段 1** (段 2 でも、総コマ数 N が分からない GIF などはこの送り方): 今と同じく全コマをデコードしてから、チャネルを作って `Start`、残りのコマ、`End` の順に積み、`AnimatedStream` を送る。
  全コマがそろっているので `Start` を先頭に置く (取り込みを待たずに再生を始める。取り込みは 1 回の pass に 1 枚、再生も 1 回の描画で
  1 コマまでしか進まない [`advance_animation` は最短 20 ms の delay で 1 コマずつ] ので、再生が取り込みを追い越さない)。
  fs.decode_end は今と同じ時点に出る。
- **段 2**: 2 コマ目ができた時点で `AnimatedStream` (1 コマ目と受信口) を送り、2 コマ目以降は 1 枚ごとに `Frame` を送る。
  `Start` を 1 回、次に2 コマ目の `Frame` を受信口に積んでから頭を送る (案 S、§8 の S)。受信口の先頭が既に `Start` なので、背景の service で
  頭を採用した pass の受信 (1 回 1 通、§4.3) で再生できる状態になる (段 1 の送り方の `Start` を先頭に積むのと同じ形)。
  2 コマ目は次の pass で追記され、それまでに 1 コマ目の delay が過ぎれば末尾で待つ (2026-12-15、実装担当の指摘で `Frame` の後から前へ直した)。
  終わりに `End`、途中の失敗で `Failed`。
  - **開始の条件 (第 6 版。2026-12-15 に案 S で置き換え、以下は経緯)**: デコードしたコマ数を n (コマ 0〜n−1)、総コマ数を N、デコードしたコマの delay の合計を D (各コマ
    `advance_animation` と同じく 20 ms 未満は 20 ms とみなす)、1 コマ当たりのデコードと変換の時間の平均を d (worker が測る。
    1 コマ目は準備を含むので 2 コマ目から)、余裕の係数を m (固定の 1.25)、再生の最短の delay を f (20 ms、`advance_animation` と同じ) とする。
    今コマ 0 から再生を始めると、コマ k (k ≥ n) が要るのは開始から D + (コマ n〜k−1 の delay) 後で、まだ読んでいないコマの delay は
    分からないが f を下回らないので、要る時刻は D + (k − n)·f 以上。できるのは約 (k − n + 1)·d·m 後。
    下限の側も k の 1 次式なので、端の 2 つを確かめれば足りる: `d·m ≤ D` かつ `(N − n)·d·m ≤ D + (N − 1 − n)·f`。
    読んでいないコマの delay を平均などで見込むと、delay がコマごとに違う普通の画像で外れる (独立レビュー 5 回目 P2: 1 コマ目だけ 1 秒、
    残りが 20 ms の反例) ので、見込まずに下限を使う。外れる元はデコードの速さの揺れだけになる。純粋な関数にして、単体テストで確かめる。n = N (全コマを読んだ) は条件を見ずに始める側で扱い、`N − 1 − n` を符号なしの
    引き算で作らない (独立レビュー 6 回目)。
  - 計測の値に当てはめる (推定、試験画像の delay は 33 ms): 720p (d ≈ 11 ms)・1080p lossless (d ≈ 10 ms) は n = 2 で満たし、
    2 コマ目の後に始まる。1080p×60 lossy (d ≈ 24 ms) は n ≈ 15 (開始は約 1.6 秒から約 0.4 秒)、1080p×240 は n ≈ 60
    (約 6.3 秒から約 1.5 秒)、4K×120 (d ≈ 92 ms) は n ≈ 90 (約 11.8 秒から約 8.2 秒)。始めた後は普通の速さで最後まで再生できる見込み。
  - N が分からない (GIF、ヘッダから取れない APNG) ときは、段 1 の送り方を使う (全コマをデコードしてから、`Start` を先頭に積んで送る)。
    頭を 2 コマ目で送って `End` で始める形にすると、`End` は全コマの後ろに積まれ、UI は 1 回に 1 通しか受け取らないので、
    軽い GIF でも開始が「UI が全コマを取り込み終えた後」になり、コマ数に比例して遅れる (独立レビュー 5 回目 P2: 1000 コマで約 17 秒)。
    段 1 の送り方なら、開始は今と同じデコードの終わりで、取り込みの途中から再生できる。
    GIF の総コマ数を前もって数える走査は足さない (別の検討。デコードの速さの §1.1089 と一緒に見る)。
    WebP の N は `image-webp` の `num_frames`、APNG は `acTL` の `num_frames` から取る (取り出し方は実装時にコードで確かめる)。
  - (第 6 版の経緯) 見込みが外れたときは再生が末尾で次のコマを待ち、§4.8 の 3 の表示が出る形で、利用者は (b) を選んでいた (§8 の B′、2026-12-14)。
  - **案 S (2026-12-15 から)**: WebP・APNG は頭と一緒に `Start` を送るので、上の開始の条件の関数は使わない (段 2 の実装 `980f6c041` から外す)。
    デコードがコマの間隔に追いつかないものは、再生が末尾で次のコマを待ちながら進む (`advance_animation` の今の待ち方、§4.4。コマは飛ばさない)。
    1 周目は、待った分だけゆっくりになり、速さはコマごとのデコードの重さで揺れる。全コマがそろった 2 周目から普通の速さ。
    待つ間は §4.8 の 2 のとおり進み具合を出し続ける。始めた後に止めて待ち直す・速さを変える仕組みは足さない。
  - 2 コマ目を待つ理由: GIF は 2 コマ目でアニメと確定する (今の `on_animation_confirmed` と同じ)。1 コマしか無いものは今どおり
    静止画への fallback に流す。WebP・APNG はヘッダで確定するが、規則を 1 つにするため同じ時点にそろえる (待つのは 1 コマぶん)。
  - デコード関数 (`decode_*_frames_from_reader`) は、コマを返す先を引数で受ける形にする (段 1 は Vec に積む、段 2 は送る)。
    取消の確認の位置 (コマの境目) は今のまま。
  - worker は送り始めた後もデコードの permit を持ち続ける (今の全コマのデコードと同じ長さ)。
  - 送り始めると表示中のページが表示可能になり、隣の先読み (1 コマ目だけの静止画、20〜80 ms) が始まる。今は全コマのデコード中は
    隣の先読みを止めている (`current_loading`)。先読みは 1 コマ目だけなので、デコードとぶつかっても小さい見込み (未計測)。
- **実行時の状態で挙動を変えない方針との関係**: 案 S では開始の時点は「2 コマ目がそろったとき」に固定され、速さの見込みを使わない
  (第 6 版より単純になる)。1 周目の進む速さはデコードの速さ (PC と画像で変わる) で決まるが、これは今も全コマのデコードの終わりが
  デコードの速さで決まるのと同じ性質で、再生するコマ・順番は変わらない。空きメモリなどの資源の状態は見ない。

## 6. GIF・APNG

- 3 つのデコーダは同じ形 (`into_frames()` のループ、毎コマの縮小と変換) なので、§4・§5 をそのまま使う。
- 通常のファイルと ZIP 内の GIF / APNG / WebP が、どれもアニメになる (§1.90 [`0940ff1e5`] から。`src/app.rs` の全画面の読み込みが ZIP を
  `CanonicalImageSource::ArchiveEntry` で渡し、`Display` では全コマを指定する。既存のテスト `full_frames_returns_animated_for_all_archive_entry_formats`)。
  6 つとも同じストリームの経路に移し、今の挙動を残す。第 6 版までは「ZIP 内の GIF / APNG は 1 コマ目の静止画」と書いていたが、
  これは [表示の設計](display-pipeline.md) のアニメーションの節の古い記述を写したもので、コードと食い違っていた (段 1 の実装担当の指摘、2026-12-15)。
  表示の設計の記述も、段 1 の実装で直す。
- 総コマ数 `total_frames` は、`image` の公開の wrapper からは取れない。WebP は `image-webp` の `num_frames`、APNG は `png` の
  `animation_control` を、デコードに使うのと同じ bytes / reader から読む (どちらも今の依存に含まれる crate。取り出し方は実装でコードを確かめる)。
- GIF・APNG の速さは未計測。計測テストは拡張子で GIF・APNG も読めるので、試験画像を足せば同じ形で測れる。

## 7. 状態を減らす工夫 (検討した結果)

| 検討した手 | 結果 |
| --- | --- |
| 未完の状態を 1 つの所有者にまとめる | **採用**。ストリームをエントリが持つ (§4.2)。fs_pending と fs_cache の両方に未完を持たせると、片方だけ消えたときの扱いが要る |
| 段 1 と段 2 で同じ受け渡しにする | **採用**。段 2 は worker の送る時点と `Start` の時点だけの変更になる (§3)。段 1 は `Start` を先頭に積む |
| 表示から外れた未完を 1 コマ目の静止画に戻す | **採用 (相談つき)**。既存の `FirstFrameOnly` → 昇格の経路に乗る。裏で読み続ける状態を作らない (§4.5) |
| 途中の失敗を既存の `PromotionFailed` に落とす | **採用**。新しい失敗の状態・再試行を作らない (§4.6) |
| 追記に新しい待ち行列を作らない | **採用**。受信口が待ち行列。upload backlog の置換の規則に触れない (§4.3) |
| 寿命の判定を 1 か所・1 つの helper にする | **採用**。表示が変わる入口ごとに置かず、毎回の upload の後に表示中の集合から求める。昇格と同じ helper を使う (§4.5) |
| 追記を背景の service に置く | **採用**。ストリーム (元画像) ごとに 1 回 1 枚が、新しい計数の状態なしに決まる。描画に結び付ける案は第 2 版で採ったが、ページ一覧で止まり、分割表示で 2 枚になるので外した (§4.3) |
| 1 フレームに厳密に 1 枚 | 不採用。フレーム番号を覚える状態が要る。pass の再実行で 2 枚になるのは今の backlog と同じ性質で、定数の上限で足りる (§4.3) |
| backlog の頭を静止画の結果に作り替える | 不採用。`purpose` も合わせて変える必要が出る。表示から外れた頭は採用後に戻し、止める境界では捨てる (§4.5・§4.7) |
| worker から UI を起こす | 不採用。今の読み込み中と同じく、未完の間は毎フレーム描き直す。新しい context をまたぐ仕組みを足さない (§4.3) |
| 全コマ数を先に知る | ヘッダにあるものだけ使う (WebP・APNG)。GIF は前もって数えず、読み終わってから始める (§5)。「未完か」は `stream` だけで決まる |
| テクスチャを 1 枚にしてコマごとに書き換える (agy の案 2) | 不採用。ループのたびに転送が続き、読み手 16 か所の形が変わる。VRAM の節約は別の課題 (§9) |
| 動画と同じ先読みリング (agy の案 3) | 不採用。4K はデコードがコマの間隔に追いつかず (§2.3 の 5)、ループのたびに落ちる |
| 重いアニメもすぐ始め、1 周目はゆっくり | 12-14 は不採用 (§8 の B)。**2026-12-15 に WebP・APNG で採用 (§8 の S、案 S)**。開始の条件も時刻の状態も要らず、`Start` を頭と一緒に送るだけになる。GIF は今回は変えない (§9) |
| 軽いものも含めて全部、読み終わるまで待つ | 不採用 (利用者の判断、§8 の B′ の (a))。いちばん単純 (`Start` も条件も要らない) だが、追いつく軽いアニメも待つことになり、§1.1082 の目的 (待たずに始める) が軽いものでも失われる。段 1 だけで止めればこの形になる |
| 間に合う時点で始める (§5) | 12-14 に採用 (利用者の判断、§8 の B′ の (b))、段 2 で実装 (`980f6c041`)。2026-12-15 に案 S で置き換え。重いものは待って普通の速さ、軽いものはすぐ始まる。条件は worker の中の純粋な関数で、UI は `Start` を受けるだけ。読んでいないコマの delay は見込まず下限 20 ms を使う |
| 2 コマ目で条件を満たせば始め、満たさなければ読み終わるまで | 不採用 (利用者の判断、§8 の B′ の (c))。待つ側は途中で止まらないが、待ちが長い (4K×120 で約 8.2 秒に対し約 11 秒)。2 コマ目で始めたものの止まり方は (b) と同じ |
| N の分からない GIF も 2 コマ目で頭を送り `End` で始める | 不採用。`End` が全コマの後ろに来るので開始がコマ数に比例して遅れる。段 1 の送り方にする (§5) |
| 始める時点を UI が決める (取り込みの速さを UI で測る) | 不採用。UI に時刻の状態が増える。取り込みは再生より遅れない (§5 の段 1) ので、worker のデコードの速さだけで足りる |
| 待つ間は頭を送らない (`Start` の時点で頭を送る) | 不採用。待つ間に取り込みを進められず、始めた後の取り込みが再生に遅れ得る。進み具合も出せない |
| 始めた後に追いつかれたら止めて待ち直す | 不採用。状態が増える。外れは余裕の係数で減らし、外れたら末尾で待つだけ (§5) |
| モーダルにする | 当てはまらない。読み込み中もページ移動などを止めない (今と同じ) |

## 8. 利用者に確かめる点 (統括経由)

2026-12-14 朝に統括経由で利用者が判断した。A・C はおすすめどおり、B は変更。

- **A. 読みかけで離れたアニメ** (§4.5): 1 コマ目に戻し、戻ったときに読み直す。今は、先読み無しで開いたものは裏で読み続ける。
  裏で読み続けると、飛ばしたアニメのデコード (4K×120 で約 11 秒の CPU と 4 GB) が続く。おすすめは「戻して読み直す」。→ **利用者の判断: おすすめどおり。**
- **B. 重いアニメの 1 周目** (§5): デコードが追いつかないアニメは、1 周目がゆっくりになる (4K×120 の試験画像で約 3 分の 1 の速さ)。
  今は約 11 秒待ってから本来の速さで再生する。おすすめは「すぐ始めて 1 周目はゆっくり」。→ **利用者の判断: 変更。重いアニメは読み終わる (普通の速さで再生できる) まで待ってから、
  普通の速さで始める。1 周目をゆっくりにはしない。待つ間に見せるものは設計で決める。** → §5 の開始の条件と §4.8 の表示。
- **B′. 「重い」の決め方と、始める時点** (§5、第 6 版で追加。独立レビュー 5 回目 P2 で、B を「間に合うと見込んだ時点まで待つ」に
  読み替えるのは設計の判断として利用者に返すべき、と指摘された): どのアニメが重いかはデコードしてみないと分からない。
  (a) すべて読み終わるまで待つ (段 1 だけで止める): 途中で止まることはないが、軽いものも待つ (1080p×60 lossy で約 1.5 秒)。
  (b) 普通の速さで最後まで間に合うと見込めた時点で始める (コマができるたびに確かめる): デコードが十分速いものは 2 コマ目の後、
  少し重いものは途中から (1080p×60 lossy で約 15 コマ目・約 0.4 秒)、重いものも途中から (4K×120 で約 8.2 秒)。
  後半のデコードが見込みより 25% を超えて遅いと、**再生が途中で止まって次のコマを待つことがあり、その分 1 周目の所要時間が延びる**
  (止まっている間は「読み込み中…」が出る。コマの速さそのものは変えない)。
  (c) 2 コマ目の時点で (b) の条件を満たせば始め、満たさなければ読み終わるまで待つ: 待つ側に回ったものは途中で止まらないが、
  少し重いものも読み終わりまで待つ (1080p×60 lossy で約 1.5 秒、4K×120 で約 11 秒)。2 コマ目で始めたものには (b) と同じく
  途中で止まる可能性がある。
  どの案でも、総コマ数の分からない GIF は読み終わってから始める (§5)。おすすめは (b)。
  → **利用者の判断 (2026-12-14、統括経由): (b)。見込みより遅いと途中で止まり、「読み込み中…」を出して次のコマを待つことがある点も
  示したうえでの選択。**
- **C. 「アニメーションを読み込み中…」の表示**: 今は全コマのデコード中に出る。段 2 では再生しながら読み続けるので、
  (a) 未完の間はずっと出す、(b) 再生が末尾で次のコマを待っている間だけ出す、のどちらか。おすすめは (b)。
  → 2026-12-15 の S で、WebP・APNG は (a) に変わった (下)。GIF は (b) のまま。
- **S. B と B′ の見直し (2026-12-15 夜、統括経由の利用者の決定)**: 5ch 新スレ >>173 の「内蔵グラボだと負荷が高い」を受け、利用者は
  「GIF のように時間の流れが重要でないなら、すぐ見られるスロー再生の方が嬉しいかも」と考え、次を決めた (統括の伝えた言葉:
  「WebP・APNG で S」)。
  - 対象は WebP と APNG (通常のファイルと ZIP 内の両方)。2 コマ目がそろった時点で頭と一緒に `Start` を送り、再生を始める。
    「開いてから 1 秒」の待ちは足さない。追いつかないときは末尾で次のコマを待つ (コマは飛ばさない)。全コマがそろった 2 周目から普通の速さ。
  - GIF は今回は変えない (全コマを読み終えてから再生)。v6.4 で案 S に乗せる候補 (§9)。
  - 待つ間の表示は、1 周目の読み込みが終わるまでコマ数の進み具合を出し続ける (150 ms の閾値で出たり消えたりさせない)。
    スローなのが読み込み中だからと分かるようにするため。位置・見た目は今の「アニメーションを読み込み中…」に合わせ、新しい部品は足さない。
  - 見積もりの時点で伝えた困る場面: 表示から外れると 1 コマ目に戻して全コマを捨てる (A) ので、重いものは開くたびに 1 周目がスローになり、
    2 周目の前に閉じると毎回スローしか見ない。時間の流れが意味を持つアニメは 1 周目が崩れ、速さもコマごとに揺れる。負荷 (デコードと
    GPU への転送の総量) そのものは下がらない。メモリの上限 (§1.1090) で全コマを持てなくなると、重いものは 2 周目もスローのままになる
    (上限の設計で扱いを決める)。

## 9. 範囲の外 (別の項目)

- **デコードの速さ** (バックログ [§1.1089](next-release-backlog.md)): 重いアニメの開始までの待ちと全コマの読み込み時間は、image-webp のデコード (4K で 92 ms/コマ) で決まる。
  libwebp など速いデコーダへの切り替えは別の検討 (速さは未計測)。
- **メモリの上限** (バックログ [§1.1090](next-release-backlog.md)): 全コマを CPU (`frame_pixels`) と VRAM の両方に持つのは今と同じ。4K×120 で 4 GB ずつ。
  コマの保持の上限・CPU 側を持たない形は、読み手 (分析・パイプラインの表示・比較) の扱いを決めてから別に設計する。
- リモート (mIV Remote) のアニメは別の経路 (`src/remote_ipc/container.rs`) で、この変更の範囲外。
- **GIF を案 S に乗せる** (v6.4 の候補、2026-12-15 の利用者の決定で今回は見送り): 案 S は総コマ数を使わないので、GIF も 2 コマ目で頭と
  `Start` を送れる (`src/fs_animation.rs` の頭を送る条件 `total_frames.is_some_and(|total| total > 1)` を外す)。通常のファイルと ZIP 内、
  1 コマだけの GIF の静止画への fallback、2 コマ目でアニメと確定する `on_animation_confirmed` の経路に触れるので、試験の手直しが増える。
  待つ間の表示は総コマ数の無い形 (コマ数だけ) になる。
- **読み込み中の毎フレームの描き直し**: 未完のストリームがある間は毎フレーム描き直す (§4.3、§7 の「worker から UI を起こす」は不採用)。
  案 S で 1 周目の再生中も読み込みが続くので、この間の描画の負荷が内蔵 GPU で目立つかもしれない (未計測)。追記を受け取った pass だけ
  描き直す形などは別に検討する。

## 10. 確かめる範囲と試験 (実装時)

- detached viewer は構造の手直し中で凍結している。この設計はエントリが持つストリームと、既存の表示中の述語・昇格の取消の場所だけを
  使い、detached の述語や viewport の経路を新しく足さない。各 viewer context の fs_cache が自分のエントリとストリームを持つので、
  別の context に作用しない。実装のレビューで、detached の context でも §4.5 の場所が同じように通るかを確かめ、
  CLAUDE.md の凍結の規則 (双方のレビューで構造的な修正と合意、範囲を detached-rework-plan.md に記録) に従う。
- 連結読み (縦につなげる表示) で画面に複数のページが出ているときの「表示中」の範囲は、今の昇格と同じ述語のまま (変えない)。
- 試験 (状態遷移・handler・worker):
  - ストリームの頭 → 追記 → `End` で、`frames` が順に増え、`stream` が消え、末尾で 0 に戻ること。未完の間は末尾で待つこと。
  - ストリームごとに 1 回の service で 1 枚だけ追記されること。同じ update で `FullscreenViewport` の `poll_prefetch` が呼ばれても増えないこと。
    頭を採用した回は 2 枚までであること。fullscreen viewport の poll で採用した頭が、その poll の中で寿命の判定を通ること。見開きでは相方も追記されること。
  - 表示から外れると `FirstFrameOnly` に戻り、ticket の取消が立つこと。戻ると昇格が始まること。
    入口ごとに確かめる: 単ページの移動、見開き→単ページの組み替え (`normalize_spread_position`)、連結読みのスクロール、
    読み込み中の A から読み込み済みの B へ移った後に A の頭が届く場合、ページ一覧を開く・閉じる、ページめくりの開始、viewer context の退避。
  - 頭が backlog に残ったまま (upload が許されない間) に、ページめくりを始める・退避する場合に、頭が backlog から外れて取消が立つこと。
    処理中の判定に数えられること。昇格の頭が backlog にある状態で退避し、同じページへ戻ったとき、`FirstFrameOnly` のまま再び昇格できること
    (`PromotionFailed` にならないこと)。
  - 頭が backlog に残ったまま表示から外れた場合: `Display` の頭は採用された後に 1 コマ目に戻り、昇格の頭は採用されずに捨てられること。
  - 同じフレームで egui が pass を再実行しても、1 回の pass でストリームごとに 1 枚であること。
  - 連結読みの分割表示で同じ元画像の左右 2 段が見えているときも、1 回の service で 1 枚だけ追記されること。
  - エントリの破棄 (先読みの範囲の外・世代の更新) で取消が立つこと。同じ idx の新しい読み込みが来たとき古いストリームが残らないこと。
  - 開始 (案 S): WebP・APNG (通常のファイルと ZIP 内) は、頭の直後に `Start` が来て、頭を採用した時点で再生できること
    (`Start` と `Frame`(2 コマ目) は頭の送信前に積んでおく。UIの受取順は頭 → `Start` → `Frame`(2 コマ目) → 残りの `Frame` → `End`。TopLevel の service で頭を採用した pass で再生できる状態になる)。デコードが追いつかないときは末尾で待ち、
    次のコマが届いた pass で 1 コマだけ進むこと (コマを飛ばさない)。`End` の後の 2 周目は delay どおりに進むこと。
    N が分からないとき (GIF) は今どおり段 1 の送り方になり、`Start` が先頭に来ること (GIF が今どおりであることを 1 本で固定する)。
    第 6 版の開始の条件の関数とその試験は外す。
  - 再生の合図: `playable` でない間は `advance_animation` が進めず 1 コマ目のままであること。`Start` (または `Start` の無い `End`) で
    `next_frame_at` が置き直され、待った時間で 1 コマ目を飛ばさないこと。一時停止中に `Start` が来ても進まないこと。段 1 で `Start` が
    先頭に来て、取り込みの途中でも再生が始まること。
  - 待つ間の表示: §4.8 の 1→2 で表示が途切れないこと (通常の `Display` と昇格の両方で、150 ms をまたいで引き継ぐ場合)、
    WebP・APNG は 2 で再生中も `End` まで進み具合 (コマ数 / 総コマ数) が出続け、末尾の待ちが 150 ms より短くても長くても消えたり出直したりしないこと、
    一時停止中も読み込み中なら出ること、`End` で消えること。GIF の 3 は `Playing` で期限から 150 ms 過ぎてだけ出ること (一時停止中は出ないこと)、流れる帯のままであること。
  - 段 2: worker が 2 コマ目で頭を送ること、受信口を落とすと残りをデコードせずに止まること (デコードしたコマ数で確かめる)、
    途中の失敗で `PromotionFailed` になること。
  - テクスチャの名前・順番・delay・画素が今と同じこと (`load_animation_textures` のテストを引き継ぐ)。
- perf: 頭を作った時点の `fs.ready` (今回足した項目、`frames` は 1)、全コマがそろった時点の `fs.anim_complete` (コマ数・頭からの時間)。
  段ごとに、この計測テストと perf ログで開始までの時間と UI の止まり (`analyze_perf.py hitches`) を比べる。
- 公開文書: 挙動が変わる段で、マニュアルのアニメの説明 (読み込み中の表示) と表示の設計の文書を更新する。

## 実装の記録 (段 1)

2026-12-15。段1のコードと回帰テストを追加。ビルド・check・test・clippy・実機・性能測定は、
利用者の指示により実装担当では実行せず、設計担当の共有runnerへ引き継ぐ。段2は未実装。

- `src/fs_animation.rs` の `FsLoadResult::from_animation_frames` は、従来どおり全コマを読んだ後で
  頭と `Start` / 残りの `Frame` / `End` を作る。`AnimationDecodeStats::total_frames` は、同じreaderを
  一時的に借用し、WebPは `image-webp 0.2.5` の `WebPDecoder::num_frames`、APNGは既存 `png` の
  `Reader::info().animation_control().num_frames` から得てreaderを元位置へ戻す。GIFはNone。
  `image` wrapperが内部decoderを公開しないため、利用者が許可した同版の直接依存を1件追加した。
- ZIP内GIF/APNGを静止画扱いにする前提は、既存コードと
  `full_frames_returns_animated_for_all_archive_entry_formats` に反していた。設計担当の078dae268と
  利用者の訂正に従い、通常ファイル・ZIP内の3形式、合計6経路の再生を保持する。
- `src/app.rs::poll_prefetch` はticketをpendingからbacklog、採用後はstreamへ移し、
  upload→寿命判定→背景pollだけの1通追記の順にする。`End`でdisarmし、失敗・切断は既存のPromotionFailedへ戻す。
  `FsCacheEntry::Animated` は、静止画へ戻す際に原寸を保つため `source_dims` も保持する。
  `load_animation_textures`と追記は画素のArcを共有し、テクスチャの名前・順序・delayを保持する。
- `src/ui_fullscreen.rs::animation_display_set_at` と `src/app.rs::animation_display_set` は、昇格の
  受付・取消・採用・stream寿命で共有する。連結読みは従来どおり現在unitの元画像集合であり、
  viewportの全可視ページへ広げない。分割中は元画像1件、見開きは同じcompositionの両側を使う。
  全unitを毎poll組み直さず、既存の現在compositionを解決する。新しいファイル・DB読取は追加しない。
  ページ一覧中の集合は空で、従来の `page_is_displayed_now` に無かった一覧中の昇格抑止が加わる。
- §4.7の「全部戻す」は、利用者と統括の2026-12-15の合意を優先し、ページめくり開始時に限り
  **移動先unitに属さない**頭・streamを停止する。`defer_page_turn_full_resolution_work(target_idx)` の
  呼出元はland-openの既存idxを渡す。保持したstreamの追記も、確定前は通常backlogと同じadmissionで止める。
  退避では既存 `FullscreenDecode::terminate_on_park` が所有contextの全streamを止める。
  `is_pending`はMounted/AtRestともstreamとbacklog頭を含む。snapshot・snapshot専用park・viewport lifecycleは変更しない。
- 進行表示は `current_animation_expansion_progress` に集約し、pending→backlog→表示entryを調べる。
  既存テスト用の `current_animation_expansion_started_at` は、このhelperへ委譲するcfg(test)の互換入口にした。
  再生前は実効の起点を保ち、総数があれば「n / N」と割合、GIFはコマ数と流れる帯を使う。
  再生後の末尾待ちはPlayingかつ期限150ms経過だけ。UI文字列の変更は `scripts/check_ui_glyphs.py` の確認対象。
- perfは頭の `fs.ready` のframesを1とし、Endで `fs.anim_complete` にframes / since_head_msを記録する。
- test-scriptの安定判定をソースで確認した。`src/app/test_script_support/stability.rs::test_script_surface_observation`
  はFullscreenDecodeを除外し、`ContextRef::test_script_stability` 自身はfs_pending/streamを読まない。
  画面のpage_load判定は既存の `fs_page_load_state` を使い、頭の採用後はDisplayReadyである。
  is_pending拡張によって新たにblockerとなる既存シナリオは見つからなかった。回帰対象は既存
  `test_script_stability_reads_root_and_at_rest_pending_without_mount_or_drain` と、新規のstream所有境界テスト。
- 既存テストは削除しない。完成済みAnimated fixtureへstream=None/source_dims=Noneを補い、
  旧Animated結果fixtureをticket付き頭へ移す。ページめくりの既存呼出テストにはtarget idxを渡す。
  `promotion_only_asks_one_predicate_whether_a_page_is_displayed` は、共有helperの結果である
  `animation_displayed.contains` も認識するよう更新する (単一の表示述語を使う検査の目的は維持)。
- 新規テストはすべて `anim_stream_1082_` で始まる。fs_animationの7本とcanonicalの1本は
  メッセージ順序、Arc共有、開始/完了/一時停止、失敗/切断、取消所有、ヘッダreader復元と6経路の総数を検証する。
  appの24本は頭の移譲、両pollの予算・寿命冪等性、各表示入口、ページめくりadmission、退避・兄弟不変、
  進行表示とtest-script安定判定を検証する。ui_fullscreenの5本は実advance handlerと、縦/横・見開き・分割・
  動画混在・末尾表紙での表示集合と実continuous unitとの一致を検証する。未実行のため成功証拠には含めない。
- 一覧を閉じた後の昇格テストは、元ページへのCancelと別アニメページへのSelectの2ケースを
  本番の `handle_page_overview_command` で確定し、次の表示フレームが使う
  `ensure_fs_display_page_load` → `ensure_fs_page_load_with_priority` を通して昇格pendingを確認する。
  昇格helperの直接呼出による再開確認は使わない。共有runnerで報告されたテストの借用エラー3件は、
  ページめくり先idxを呼出前のローカル変数に取り出す形で修正した。今回のcargo検証はfmtのみ。

## 実装の記録 (段 2)

この節は第6版の開始条件を実装した時点の記録。現在の開始規則は末尾の「実装の記録 (案S)」を参照。

2026-12-15。段1のa5d21ef3fから実装。今回の実装担当はcargo・ビルド・テスト・agy・独立レビューを実行していない。
コンパイルと試験の成功証拠は、設計担当の共有runnerへ引き継ぐ。設計の前提とコードの追加の食い違いは見つからなかった。

- `src/fs_animation.rs` の `decode_*_frames_from_reader` はコマの返却先 `AnimationFrameTarget` を受け、
  3形式が共通の `decode_animation_frames` を使う。従来の公開APIはCollectを選び、追加した6本の
  `*_cancellable_to` APIは表示workerからStreamを選べる。GIFの2枚目の確認通知、APNG/WebPのヘッダ確認、
  WebPの背景色、nextの直後と結果確認後の取消チェックは保つ。
- Buffered/Streamingの単一ownerで、既知N>1のWebP/APNGは2コマ目に頭、その後Frameを順に送る。
  `animation_stream_can_start` は純粋関数で、Dはdelayを各20ms以上にして合計し、dは2コマ目からの
  nextと変換の時間合計/(n−1)。固定m=1.25・f=20msで§5の両端条件を評価し、n=Nは計算せず開始する。
  Startは1回だけ。送信失敗・取消はCancelledで閉じ、途中のdecode失敗はFailedを送り、静止画fallbackへ戻らない。
  未知NのGIF/APNGは全コマ収集を維持し、1コマのみ・頭より前の失敗は既存の静止画fallbackへ進む。
- `src/canonical_image_loader.rs::decode_canonical_resolved_streaming` を表示worker用に追加。
  `CanonicalDecodeCompletion` のImageとAnimationStreamedで、すでに頭を送った終端を型で区別する。
  既存の `decode_canonical_image` / `decode_canonical_resolved` はCollectのまま。同じsource・fallback・EXIF経路を共有し、
  Remoteや分析用の読取にstreamの終端を持ち込まない。`CanonicalDecodeOptions` と既存結果型は変更しない。
- `src/app.rs::decode_fullscreen_resolved_with_permit` は同期decodeの終端までpermitを保持し、頭の通知では返さない。
  RAW Fullの既存permit移譲は維持する。fullscreen workerは頭の送信用callbackとStartのperf用callbackを渡し、
  既送信streamに頭を重複送信しない。全コマ収集時の既存fs.decode_endは同じ終端で発行し、stream経路も同じ形式で出す。
  `fs.anim_start` にn / elapsed_ms (worker開始から)を出す。総数不明の経路でも頭の送信時に開始を記録する。
  段1のUIにあるfs.ready(frames=1)とEnd受信時のfs.anim_complete(frames / since_head_ms)はそのまま使う。
- 頭の採用後にcurrent_loadingが解除され隣のFirstFrameOnly先読みが始まる既存経路を維持する。
  UIの寿命・追記・再生・detached述語・viewport経路・snapshot・§11は変更しない。新しいUIスレッドI/Oも足さない。
- `docs/display-pipeline.md`・`docs/async-architecture.md`を段2へ更新。
  `htdocs/mimageviewer/manual/fullscreen.html` のアニメーション説明に、途中からの開始、開始待ちと次コマ待ちの表示を追記。
  版番号や内部の受渡し用語は使わない。
- 新規試験は20本。名前は全て `anim_stream_1082_` から始まる。
  `src/fs_animation/stage2_tests.rs` の15本は開始条件の計測値、両端条件、長い初回delay、n=N、2コマ目の頭、
  デコード数による送信停止、Startの一度だけの送信、既存位置での取消、未知N、静止fallback、PromotionFailed、
  各形式の実ファイル/bytesと確認通知を検証する。
  `src/canonical_image_loader.rs` の2本は通常/ZIPの6経路と検証済みbytesの画素・delay・順序・開始位置、および1コマの静止fallback。
  `src/app/anim_stream_1082_stage2_tests.rs` の3本は頭/Start/終端までのpermit、受信口の取消、
  実Appの頭採用→追記→Endと未完中の隣先読みを検証する。既存の全形式archiveテストとtextureの名前/順序/delay/画素検証は維持する。
  eguiを使う追加試験はrun_pass出力を明示破棄し、末尾でtake_delta().clear()を呼ぶ。

### 段1・段2のレビュー指摘への対応

2026-12-15、980f6c041からの修正。以下は設計担当がコード照合して採用した指摘への対応であり、
今回の実装担当はcargo・テスト・agy・独立レビューを実行していない。

- 第3の意見の指摘: 一覧中の表示集合は空になるが、現在ページが既に表示可能でkeep範囲も変わらないと、
  `reconcile_paged_prefetch_window` は `update_prefetch_window` を呼ばない。連結読み側にも既存の昇格取消はあるが、
  一覧中はその描画・先読み更新を必ず通るわけではない。このため、頭の前のAnimationPromotionが残っていた。
  `reconcile_animation_stream_lifetimes` が表示集合外の昇格pendingも取り消すよう修正した。
  Displayのpendingと未採用のDisplay頭の寿命は変更しない。
- pending取消の判定は `cancel_animation_promotions_outside` にまとめた。
  pollの冪等な寿命判定、`update_prefetch_window` と連結読みの既存の即時取消経路が同じ関数を使う。
  既存の先読み更新直後の取消保証を維持するため、呼出箇所は残す。
- ページめくりのdeferは従来どおり全pendingを退役し、移動先の頭・streamを保持する。
  land-openは同期して進み、`open_fullscreen_with_metadata_boundary_inner` がfullscreen_idxを移動先へ
  採用してからそのページのload/promotionを受け付ける。旧idxの期間に新しい移動先昇格を作らない。
  この順序と、移動先のpresentation確定待ち中に両pollが同じ昇格ticketを保つことを試験で固定する。
  新しい時間窓・例外用フラグ・detached経路は追加しない。
- 独立実装レビュー (1回目) のP3: 直接pollを2回呼ぶ試験に加え、既存のHeadlessEpiIntegrationから実App更新を
  実行し、既存のDiscardFirst pluginでrequest_discardを起こす試験を追加。
  App::ui→update_frame→FullscreenDecodeの背景serviceという本番の配線を通し、
  同じフレームのpass 0/1で見開き両streamのコマ数が1枚ずつ増えることを既存の観測点で調べる。
  この試験のための製品コードの変更はない。
- 寿命判定は、未完streamも昇格pendingも無ければ表示集合の作成前にreturnする。
  未キャッシュの見開きunitのbuild counterで、不要な表示集合の解決をしないことを検証する。
- 追加試験:
  - `anim_stream_1082_overview_cancels_pre_head_promotions_and_reopens_via_display_owner`
    (GIF/WebPの頭前、両pollの冪等性、Cancelで元ページ・Selectで別アニメへ戻る本番経路)。
  - `anim_stream_1082_overview_keeps_display_pending_across_both_poll_origins`
    (Displayのpendingを保持)。
  - `anim_stream_1082_page_turn_landing_keeps_target_promotion_during_presentation`
    (defer→本番landing→表示確定待ちで同じ移動先ticketを保持)。
  - `anim_stream_1082_idle_lifetime_check_skips_display_set_resolution`
    (静止画のみなら表示集合を作らない)。
  - `anim_stream_1082_real_full_discard_services_each_stream_once_per_pass`
    (実際のegui再passと本番の背景service経路、2ページ各1枚/pass)。

## 実装の記録 (案S)

- 2026-12-15夜の利用者の決定と、送信順の訂正 (`87538ee59`、§5・§10) を反映。
  `src/fs_animation.rs::decode_animation_frames` は既知NのWebP/APNGで2コマ目ができると、
  頭→Start→2コマ目のFrame→残りのFrame→Endの順に送る。
  `animation_stream_can_start`、`AnimationStreamStart`、delay合計と2コマ目以降の平均時間の計測を削除。
  `on_start` はStart送信の直後にn=2で呼び、既存の `fs.anim_start` を維持する。
  通常ファイル・ZIPは同じdecode経路。GIF/未知NのAPNGの収集、1コマfallback、取消位置、permitの寿命は維持。
- `src/app.rs::current_animation_expansion_progress` は総数のあるstreamをEndまで進行表示の対象にする。
  Playing/Paused、末尾の待ちの長さによらず同じ `expansion_started_at` と150msの表示ゲートを引き継ぐ。
  総数不明のstreamの開始後は従来のPlayingかつ末尾の期限超過150msの判定を保つ。
  `advance_animation`、1通/passの受信規則、detachedの述語・viewport経路の製品コード変更はない。
- 文書は `docs/display-pipeline.md` のアニメーション節、`docs/async-architecture.md` のstream受渡し、
  `htdocs/mimageviewer/manual/fullscreen.html` のアニメーション説明を更新。UI文字列・表示部品は追加しない。
- 追加試験:
  - `src/app/anim_stream_1082_tests.rs`:
    - `anim_stream_1082_s_head_start_is_consumed_only_by_background_service`
      (TopLevelでの頭採用passはStartのみ受信、viewport採用は次のTopLevelで開始、次passから1枚ずつ)。
    - `anim_stream_1082_s_known_total_progress_stays_until_end_while_playing_or_paused`
      (WebP/APNG、各コマ数、末尾/途中、短い/長い待ち、一時停止、固定起点と初回150ms、Endで消える)。
  - `src/ui_fullscreen/anim_stream_1082_tests.rs`:
    - `anim_stream_1082_s_slow_first_loop_waits_without_skipping_then_obeys_second_loop_delays`
      (両形式、背景serviceとviewport pollを通すpass、末尾待ち、1枚ずつの取り込み/再生、End後の各delay)。
- 改名して送り方も合わせて検証する試験:
  `anim_stream_1082_playing_stall_progress_uses_deadline_and_excludes_paused_or_buffered` を
  `anim_stream_1082_gif_collects_before_start_and_only_reports_playing_tail_stalls` に変更。
  実GIFを全コマ収集してからStart先頭で渡し、Playingでの150ms境界・Paused/後続コマありで非表示・流れる帯用の値を固定する。
- 更新した既存試験:
  - `src/fs_animation/stage2_tests.rs`:
    `anim_stream_1082_head_is_sent_at_second_decode_and_messages_are_ordered`、
    `anim_stream_1082_start_is_sent_once_before_end_with_later_frames`、
    `anim_stream_1082_stream_cancellation_stops_at_existing_frame_boundary`、
    `anim_stream_1082_midstream_failure_polls_to_promotion_failed` はStart先頭の厳密な順序へ変更。
  - `src/canonical_image_loader.rs`:
    `anim_stream_1082_stage2_canonical_six_sources_preserve_frames_and_start_order` はWebP/APNGを3コマにし、
    通常ファイル/ZIP/verified bytesで頭→Start→後続各Frame→Endと既存収集経路との画素/delay一致を検証。
    既存2コマfixtureは保持し、fixture helperだけ3コマにも対応させた。
  - `src/app/anim_stream_1082_stage2_tests.rs`:
    `anim_stream_1082_stage2_callbacks_keep_decode_permit_through_completion`、
    `anim_stream_1082_stage2_live_head_adoption_allows_prefetch_before_decode_ends` はn=2のStartと先頭受信を検証。
  - `src/app/anim_stream_1082_tests.rs`:
    `anim_stream_1082_progress_preserves_decode_and_promotion_start_through_head_adoption` はStart後も同じ起点の進捗が続きEndで消えることへ変更。
    `anim_stream_1082_progress_backlog_and_gif_keep_existing_origin_and_unknown_total` は内容を維持してtexture deltaの後片付けを追加。
- 削除した試験 (開始条件そのものの撤去に伴う):
  `anim_stream_1082_start_thresholds_match_measurements`、`anim_stream_1082_start_requires_both_endpoints`、
  `anim_stream_1082_long_first_delay_does_not_predict_unread_delays`、`anim_stream_1082_complete_starts_without_unsigned_underflow`。
  汎用のStart待ち/Paused/Start無しEndのプロトコル試験、texture名/順序/delay/画素の既存試験は維持。
- 設計との差異はない。cargo・ビルド・試験は実行せず、検証は設計担当のrunner待ち。
  Rustはrustfmtを直接実行して整形する。変更したegui試験は終了時に未適用のtexture deltaを破棄する。

## 実装の記録 (案Sの起点・候補選択・頭の公開)

- 独立実装レビュー (再レビュー) の指摘、第 3 の意見の指摘への対応。
  `src/app.rs::current_animation_expansion_progress` は既知Nのstreamで `expansion_started_at` が無い場合、
  `head_created_at` を起点にする。後者はworkerのデコード時刻ではなく、同ファイルの頭採用時の `Instant::now()`。
  一覧中や表示外の通知を捨てる処理は変更せず、再入場後の頭採用から150msの表示ゲートを適用する。
- 同helperは全表示ページのpending・backlog・stream・GIFの末尾待ちを比較して、最も古い起点の候補を返す。
  同時刻の候補は現在ページ→idxの順を保持する。新しい相方のpendingで既に出ている進捗が消えず、
  その候補のEnd/表示離脱後に次の候補へ移る。描画helperとdetachedの述語・viewport経路は変更しない。
- `src/fs_animation.rs::decode_animation_frames` はStartと2コマ目のFrameを先積みしてから `send_head` を呼ぶ。
  `on_start` は頭の送信が成功した後。受信口の公開直後のTopLevel採用でも先頭のStartを受信できる。
  送信失敗でCancelledを返す規則は維持する。
- 追加試験:
  - `src/app/anim_stream_1082_tests.rs`:
    - `anim_stream_1082_known_total_recovers_origin_after_overview_discards_confirmation`
      (一覧で確認通知を捨て、本番のCancel処理で閉じ、既知Nの頭を採用。WebP/APNGの採用時刻・150ms・n/N・End)。
    - `anim_stream_1082_known_total_recovers_origin_after_page_round_trip_discards_confirmation`
      (本番のopen/prefetch更新で隣へ移動して戻る。離脱前に記録済み/表示外で通知受信の両方。
      補完起点はテストで設定せず、UIの採用時に生成された時刻を検証)。
    - `anim_stream_1082_spread_oldest_progress_survives_companion_promotion_until_end`
      (Aの表示中に本番のB昇格を開始し、Aの起点・コマ数を保持。AのEnd後にBへ切替)。
    - `anim_stream_1082_oldest_progress_compares_backlog_stream_pending_and_gif_tail`
      (異なる種類の候補間の最古選択、同時刻の現在ページ優先、backlogからstreamの起点継承、GIF末尾待ち)。
  - `src/fs_animation/stage2_tests.rs`:
    - `anim_stream_1082_head_callback_already_contains_start_and_second_frame`
      (WebP/APNGのcallback内でStart→2コマ目を受信、n=2のon_startは成功したcallback後に1回)。
- 更新した既存試験:
  `anim_stream_1082_stage2_live_head_adoption_allows_prefetch_before_decode_ends` は、decoderの `send_head` の中で
  本番のTopLevel pollを通し、その採用passのplayableと、次passの2コマ目の追記を確認する形へ変更。
  既存のFullscreenViewportでの採用経路も同じ試験のループで維持し、次のTopLevelがStartだけを受けることを確認する。
  `anim_stream_1082_stage2_callbacks_keep_decode_permit_through_completion` は公開時に受信口が空という旧前提を外し、
  既存のpermit・全メッセージ順序・画素/delayの検証を保持する。
  `anim_stream_1082_rejected_head_stops_at_second_frame` に拒否時のon_start禁止を追加。
  `anim_stream_1082_receiver_drop_stops_without_decoding_remaining_frames` は、callbackが受信口だけを捨てた場合、
  次の3コマ目のFrame送信で切断を検出して止まることを正確な枚数で検証する形へ変更。
  先積み済みのStart/2コマ目は公開前には切断せず、callbackの受理成功後にon_startを呼ぶため、
  `anim_stream_1082_stage2_dropped_head_receiver_cancels_without_another_result` も開始通知は1回とする。
  既存の `anim_stream_1082_s_known_total_progress_stays_until_end_while_playing_or_paused` は維持。
- 設計担当の今回の指示とコードの追加の食い違いはない。cargo・ビルド・試験は未実行でrunnerへ引き継ぐ。
  rustfmtの直接実行と差分の形式検査だけを行い、変更したegui試験は終了時にtexture deltaを破棄する。
