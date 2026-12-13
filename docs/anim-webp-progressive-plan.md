# アニメーション画像を全コマを読み終える前から再生する (§1.1082) — 計測と設計

- 状態: **設計 (第 4 版、2026-12-14。独立レビュー 1 回目 REVISE [P1 なし・P2 4 件・P3 1 件]、2 回目 REVISE [P1 なし・P2 3 件・P3 1 件]、3 回目 REVISE [P1 なし・P2 2 件・P3 1 件] を反映し、4 回目 ACCEPT)。実装は未着手、収録版は v6.3 予定 (§8 の利用者の判断待ち)**。agy への第 3 の意見は統括の判断で頼まない (2026-12-14)。§4.7 の detached の境界の統括側の合意と [detached-rework-plan.md](detached-rework-plan.md) §11 への記録は、段 1 の実装に入る前に統括が行う。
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
2. **1 コマ目・2 コマ目はすぐできる。** 4K でも 1 コマ目 87 ms、2 コマ目 183 ms。2 コマ目で再生を始めれば、
   4K×120 の開始は 11.8 秒 (デコード + UI の作成) から 0.2 秒前後に、1080p×60 は 1.6 秒から 50 ms 前後になる見込み (推定)。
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
6. 試験画像は全コマで画面全体が変わる、デコードの重い側の作り。実際の画像で変わる範囲が狭いものは、もっと速い見込み (未計測)。
   GIF・APNG は試験画像を作っておらず、未計測。

## 3. 方針の全体

段を 2 つに分ける。どちらも同じ受け渡しの形 (§4) を使い、段 2 は worker が送る時点だけを変える。

- **段 1: UI の止まりをなくす。** 受け取った全コマを 1 フレームで作らず、1 フレーム 1 枚ずつ作って追記する。複製もやめる。
  開始の時点は今と同じ (全コマのデコードの後) だが、作成の 1 フレームの止まり (4K×120 で約 0.83 秒) が消える。
- **段 2: 読み終えたコマから再生する。** worker は 2 コマ目ができた時点で受け渡しを始め、残りはデコードしたものから送る。
  開始が全コマのデコードの後から、2 コマ目のデコードの後になる。

段 1 を先に出す理由: 段 2 と同じ UI の仕組み (未完のアニメの再生・追記・取消) をそのまま使い、worker 側の変更が無いぶん、
取消・失敗の組み合わせが少ない状態で UI の仕組みだけを先に確かめられる。段 2 は worker の送る時点を変えるだけになる。

## 4. 受け渡しの形 (段 1・段 2 共通)

### 4.1 メッセージ

- 終端の `FsLoadResult::Animated(Vec<...>)` を、`FsLoadResult::AnimatedStream` に置き換える。中身は
  1 コマ目 (`ColorImage` と delay)、残りのコマを受け取る `Receiver<AnimationStreamMessage>`、形式 (`CanonicalAnimatedFormat`)、`source_dims`。
- `AnimationStreamMessage` は `Frame(ColorImage, f64)` / `End` / `Failed` の 3 つ。チャネルの順番どおりに届くので、
  `End` と `Failed` は必ず最後のコマの後に来る。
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
- 新しい bool・pending・sentinel は足さない。「未完か」は `stream.is_some()` だけで決まる。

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

- `advance_animation` (`src/ui_fullscreen.rs` 32978) の進め方だけを変える。次のコマが届いていれば進める。末尾にいて `stream` があれば、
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
  戻ったときに読み直す (段 2 なら 2 コマ目のデコードの後に再生が始まる)。先読みからの昇格は今も離れると取り消しているので、変わらない。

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

## 5. worker の送り方

- **段 1**: 今と同じく全コマをデコードしてから、チャネルを作って残りのコマと `End` を積み、`AnimatedStream` を送る。
  fs.decode_end は今と同じ時点に出る。
- **段 2**: 2 コマ目ができた時点で `AnimatedStream` (1 コマ目と受信口) を送り、2 コマ目以降は 1 枚ごとに `Frame` を送る。
  終わりに `End`、途中の失敗で `Failed`。
  - 2 コマ目を待つ理由: GIF は 2 コマ目でアニメと確定する (今の `on_animation_confirmed` と同じ)。1 コマしか無いものは今どおり
    静止画への fallback に流す。WebP・APNG はヘッダで確定するが、規則を 1 つにするため同じ時点にそろえる (待つのは 1 コマぶん)。
  - デコード関数 (`decode_*_frames_from_reader`) は、コマを返す先を引数で受ける形にする (段 1 は Vec に積む、段 2 は送る)。
    取消の確認の位置 (コマの境目) は今のまま。
  - worker は送り始めた後もデコードの permit を持ち続ける (今の全コマのデコードと同じ長さ)。
  - 送り始めると表示中のページが表示可能になり、隣の先読み (1 コマ目だけの静止画、20〜80 ms) が始まる。今は全コマのデコード中は
    隣の先読みを止めている (`current_loading`)。先読みは 1 コマ目だけなので、デコードとぶつかっても小さい見込み (未計測)。
- 4K 級の重いアニメ (1 コマのデコードがコマの間隔より長い) は、1 周目がゆっくり再生され、2 周目から本来の速さになる (§2.3 の 5)。
  実行時の速さを見て「ためてから始める」ような切り替えはしない (実行時の状態で挙動を変えない方針)。§8 の B で利用者に確かめる。

## 6. GIF・APNG

- 3 つのデコーダは同じ形 (`into_frames()` のループ、毎コマの縮小と変換) なので、§4・§5 をそのまま使う。
- 通常のファイルの GIF / APNG と、通常のファイル・ZIP 内の WebP がアニメになる。ZIP 内の GIF / APNG は今どおり 1 コマ目の静止画で、
  この変更の範囲外 ([表示の設計](display-pipeline.md) のアニメーションの節)。
- GIF・APNG の速さは未計測。計測テストは拡張子で GIF・APNG も読めるので、試験画像を足せば同じ形で測れる。

## 7. 状態を減らす工夫 (検討した結果)

| 検討した手 | 結果 |
| --- | --- |
| 未完の状態を 1 つの所有者にまとめる | **採用**。ストリームをエントリが持つ (§4.2)。fs_pending と fs_cache の両方に未完を持たせると、片方だけ消えたときの扱いが要る |
| 段 1 と段 2 で同じ受け渡しにする | **採用**。段 2 は worker の送る時点だけの変更になる (§3) |
| 表示から外れた未完を 1 コマ目の静止画に戻す | **採用 (相談つき)**。既存の `FirstFrameOnly` → 昇格の経路に乗る。裏で読み続ける状態を作らない (§4.5) |
| 途中の失敗を既存の `PromotionFailed` に落とす | **採用**。新しい失敗の状態・再試行を作らない (§4.6) |
| 追記に新しい待ち行列を作らない | **採用**。受信口が待ち行列。upload backlog の置換の規則に触れない (§4.3) |
| 寿命の判定を 1 か所・1 つの helper にする | **採用**。表示が変わる入口ごとに置かず、毎回の upload の後に表示中の集合から求める。昇格と同じ helper を使う (§4.5) |
| 追記を背景の service に置く | **採用**。ストリーム (元画像) ごとに 1 回 1 枚が、新しい計数の状態なしに決まる。描画に結び付ける案は第 2 版で採ったが、ページ一覧で止まり、分割表示で 2 枚になるので外した (§4.3) |
| 1 フレームに厳密に 1 枚 | 不採用。フレーム番号を覚える状態が要る。pass の再実行で 2 枚になるのは今の backlog と同じ性質で、定数の上限で足りる (§4.3) |
| backlog の頭を静止画の結果に作り替える | 不採用。`purpose` も合わせて変える必要が出る。表示から外れた頭は採用後に戻し、止める境界では捨てる (§4.5・§4.7) |
| worker から UI を起こす | 不採用。今の読み込み中と同じく、未完の間は毎フレーム描き直す。新しい context をまたぐ仕組みを足さない (§4.3) |
| 全コマ数を先に知る | 不採用。GIF は最後まで読まないと分からない。「未完か」だけを持てば足りる |
| テクスチャを 1 枚にしてコマごとに書き換える (agy の案 2) | 不採用。ループのたびに転送が続き、読み手 16 か所の形が変わる。VRAM の節約は別の課題 (§9) |
| 動画と同じ先読みリング (agy の案 3) | 不採用。4K はデコードがコマの間隔に追いつかず (§2.3 の 5)、ループのたびに落ちる |
| ある程度ためてから再生を始める | 不採用。ためる量を実行時の速さで決めると決定性を失う。固定の枚数でも 1 周目の遅さは消えない |
| モーダルにする | 当てはまらない。読み込み中もページ移動などを止めない (今と同じ) |

## 8. 利用者に確かめる点 (統括経由)

統括が利用者へ聞く (2026-12-14 時点で回答待ち)。

- **A. 読みかけで離れたアニメ** (§4.5): 1 コマ目に戻し、戻ったときに読み直す。今は、先読み無しで開いたものは裏で読み続ける。
  裏で読み続けると、飛ばしたアニメのデコード (4K×120 で約 11 秒の CPU と 4 GB) が続く。おすすめは「戻して読み直す」。
- **B. 重いアニメの 1 周目** (§5): デコードが追いつかないアニメは、1 周目がゆっくりになる (4K×120 の試験画像で約 3 分の 1 の速さ)。
  今は約 11 秒待ってから本来の速さで再生する。おすすめは「すぐ始めて 1 周目はゆっくり」。
- **C. 「アニメーションを読み込み中…」の表示**: 今は全コマのデコード中に出る。段 2 では再生しながら読み続けるので、
  (a) 未完の間はずっと出す、(b) 再生が末尾で次のコマを待っている間だけ出す、のどちらか。おすすめは (b)。

## 9. 範囲の外 (別の項目)

- **デコードの速さ** (バックログ [§1.1089](next-release-backlog.md)): 開始後の 1 周目の遅さと全コマの読み込み時間は、image-webp のデコード (4K で 92 ms/コマ) で決まる。
  libwebp など速いデコーダへの切り替えは別の検討 (速さは未計測)。
- **メモリの上限** (バックログ [§1.1090](next-release-backlog.md)): 全コマを CPU (`frame_pixels`) と VRAM の両方に持つのは今と同じ。4K×120 で 4 GB ずつ。
  コマの保持の上限・CPU 側を持たない形は、読み手 (分析・パイプラインの表示・比較) の扱いを決めてから別に設計する。
- リモート (mIV Remote) のアニメは別の経路 (`src/remote_ipc/container.rs`) で、この変更の範囲外。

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
  - 段 2: worker が 2 コマ目で頭を送ること、受信口を落とすと残りをデコードせずに止まること (デコードしたコマ数で確かめる)、
    途中の失敗で `PromotionFailed` になること。
  - テクスチャの名前・順番・delay・画素が今と同じこと (`load_animation_textures` のテストを引き継ぐ)。
- perf: 頭を作った時点の `fs.ready` (今回足した項目、`frames` は 1)、全コマがそろった時点の `fs.anim_complete` (コマ数・頭からの時間)。
  段ごとに、この計測テストと perf ログで開始までの時間と UI の止まり (`analyze_perf.py hitches`) を比べる。
- 公開文書: 挙動が変わる段で、マニュアルのアニメの説明 (読み込み中の表示) と表示の設計の文書を更新する。
