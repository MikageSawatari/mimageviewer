# サムネイル比率の自動選択 — 現行仕様と実装記録

フォルダを開いた時点ではアイテム個別の縦横比情報がほぼ無いという前提で、
サムネイル読み込みが進むにつれて統計的に最適なグリッドセル比率を選び、
**ちらつかずに少ない回数で**確定させる機能を追加する。

> **現況 (2026-11、§1.800 S1)**: `src/auto_aspect.rs` / `src/auto_aspect_cache.rs`、設定、UI、
> 前回値の初期復元、サンプル集計、切替時 scroll 補正まで実装済み。通常一覧は到着したサムネイルから見本を集め、準備済みの合成一覧・Collectionだけ初期 seed も行う。§3〜§7 は現行仕様、
> §8 は実装記録として読む。§9.4 の実機確認を完了した記録は本書から確認できないため未確認。

## 1. 背景・目的

現状、グリッドのセル比率 (`ThumbAspect`) は 7 段階 (16:9 / 3:2 / 4:3 / 1:1 /
3:4 / 2:3 / 9:16) からユーザーが手動で選ぶ。漫画 ZIP は 2:3 / 9:16、写真は 3:2、
動画は 16:9 が向くが、フォルダごとに毎回手動切替するのは面倒。

「フォルダの中身に合わせてグリッドセル比率を自動で選ぶ」モードを追加する。
ユーザー要望:

- 起動時は手がかりが無いので 1:1 (Square) から始まる挙動でよい
- サムネイル読み込みが進むにしたがって、徐々に適切な比率へ寄せていく
- **頻繁にパカパカ切り替わらないこと** が最重要 (UX 上の根本要件)

## 2. 現状コードの把握

| 項目 | 場所 |
| --- | --- |
| `ThumbAspect` enum (7 段階) | `src/settings.rs:171-208` |
| `Settings::thumb_aspect` フィールド | `src/settings.rs:527` |
| メニュー UI (手動切替) | `src/ui_main.rs:569-579` |
| ツールバー UI (手動切替) | `src/ui_main.rs:906-908` |
| セル寸法計算 | `src/ui_main.rs:102-110` (`compute_cell_size`) |
| 描画呼び出し点 | `src/ui_main.rs:2005-2006` (`height_ratio()` を渡す) |
| `ThumbnailState::Loaded { source_dims }` | `src/grid_item.rs:303-324` |
| カタログ DB 上の元寸法保存 | `src/catalog.rs:36` (`CacheEntry::source_dims: Option<(u32, u32)>`、DB column としては `source_width / source_height`) |
| WebP / JPEG ヘッダ寸法読み取り | `src/catalog.rs:44` (`decode_thumb_dims`) |
| サムネ受信ハンドリング | `src/app.rs:9409-` (`poll_thumbnails`) |
| フォルダロード時の cache_map 読込 | `src/app.rs:7248-` (`start_loading_items`) |
| 元画像 → ColorImage デコード時に `source_dims` 取得 | `src/thumb_loader.rs:1941` |
| セル内 letterbox fit 描画 | `src/app.rs:20524-20557` (`draw_thumb_texture`) |

**重要な気付き**:

- `source_dims` は既に「新規デコード」「カタログ復元」両経路で付いている。PDF は raster pixel
  と独立した `layout_dims` も持ち、自動比率はそちらを優先する。
  集計に必要なデータ供給は **追加 worker 不要**。
- 旧キャッシュで `source_dims = None` のものも、保存済み WebP の
  ヘッダだけ `decode_thumb_dims` で読めば比率は得られる (フルデコード不要)。
- セル比率が変わっても、セル内の画像描画はアスペクト保持 letterbox fit。
  **元画像は歪まず、余白の入り方が変わるだけ**。

## 3. 設計判断 (ユーザー確定済み)

| # | 論点 | 決定 |
| --- | --- | --- |
| A | デフォルト挙動 | **既存ユーザーは Manual を維持**。比率メニュー先頭に「自動」項目を追加してオプトイン |
| B | 動画を集計に含めるか | **含める**。動画 Shell サムネの `source_dims` (or ColorImage 比率) を使う |
| C | 縦長・横長混在フォルダ | `log(ratio)` の中央値を最近接バケットに割り当てる方式により自然に 1:1 へ収束。OK (§4.2 参照) |
| D | ヒステリシス幅 | 実機で調整。初期値: log 距離マージン 0.10、同候補勝利継続 750ms、最大 2 切替/folder |
| E | ZIP / PDF を開いている階層 | そのアイテム自身 (`ZipImage` / `PdfPage`) の比率で集計 |
| F | PDF / ZIP ファイルが並ぶ階層 | **代表サムネ (1 ページ目 / 最初の画像) の `layout_dims.or(source_dims)`** を使う |

E と F は実装的には同一の処理になる: 「`layout_dims.or(source_dims)` が `Some` か、または
ColorImage サイズが取れる Loaded サムネは全部集計に入れる」だけ。種別分岐は不要。

## 4. アルゴリズム

### 4.1 集計対象

| `GridItem` 種別 | 集計 | 比率の出所 |
| --- | --- | --- |
| Image | ✓ | 自身の元画像 |
| ZipImage / PdfPage | ✓ | 開いている階層のアイテム自身 (PDF は `layout_dims` 優先) |
| Video | ✓ | Shell サムネの HBITMAP 寸法 (元動画フレーム比とは限らない、詳細: §4.1.1) |
| ZipFile / PdfFile / Folder | ✓ | 代表サムネ (1 ページ目 / 最初の画像) の `layout_dims.or(source_dims)` |

`source_dims` の解決は次の優先順:

1. `ThumbnailState::Loaded { source_dims: Some((w, h)), .. }` — 第一候補
2. catalog 内に row があり `CacheEntry::source_dims = Some((w, h))` ならそれ
   (`cache_map` 経由でアイテム反映時に既に取れる)
3. catalog の WebP blob を `decode_thumb_dims` でヘッダ読み (旧 cache 救済)
4. 受信した `ColorImage` の `(w, h)` をそのまま比率ヒントとして使う
   (アスペクト保持リサイズ済みなので比率は保たれる)

### 4.1.1 動画サムネの経路

⚠️ 重要: `VideoThumbDiag::dims` は **元動画のフレーム比ではなく、Shell が
返した HBITMAP の寸法** ([src/video_thumb.rs:147-155](../src/video_thumb.rs))。
`GetObject(hbmp)` の `bmWidth / bmHeight` をそのまま入れているだけで、Shell
側が letterbox 付きの正方形画像を返せばその外形になる。本当に元動画の比率が
欲しい場合は別途 ffprobe / MediaFoundation 等でメタデータを取る必要があり、
今回のスコープでは過剰。

そこで方針:

- **動画は「Shell サムネの比率」として集計する** (= 動画ファイル本来の比率
  ではない可能性を受け入れる)。Shell が letterbox しない / または素直に
  リサイズする一般的なケースでは元比率に近づく。
- 実装は **`VideoThumbDiag::dims` を `ThumbMsg::source_dims` に伝搬** する。
  これが付いていない場合は `ColorImage.size` で代替。
- 実機確認 (§9.4): 16:9 動画オンリーフォルダで本当に Landscape16x9 が選ばれる
  かは Shell の挙動次第。期待外れなら §10 の「動画を集計対象から外す
  フラグ」オプションに退避する。

### 4.1.2 初期復元と準備済み一覧の走査ルール・I/O 予算

§1.800 S1 では、`reset_auto_aspect_with_seed` が世代の状態をリセットして、前回の確定比率と
`cached_sample_gate` を最初の描画前に復元する。この処理はサムネイル要求を作らず、ピンの解決・stat・動画画像の読みも行わない。
通常フォルダ、ZIP・変換書庫内、PDF/EPUB 内の通常一覧はこの復元だけを呼ぶ。見本は表示・先読みで
サムネイルが到着した時に `poll_thumbnails` から集め、既存の入力 idle・見本数・連勝・cooldown の判定を通す。

合成一覧と Collection の `cache_map` には既存の見本がある場合があるため、
`reset_and_seed_auto_aspect_with_seed` は上記の復元と `seed_auto_aspect_from_cache` の両方を呼ぶ。
準備済み catalog の無い★一覧なども、従来の UI `load_all` による全行の控えから見本を取る。
合成かは `is_synthetic_view_path` で判定し、準備済み値の有無や空のmapを通常一覧の印には使わない。
以下の初期 seed の規則は、この合成一覧・Collectionに適用する。

`cache_map` は DB の全行を表すものではなく、古い名前の行も含み得る。
**map を直接 for-each すると消えたファイルの比率が混入する**。

正しい走査: **`self.items` を idx 順に走査し、各 item の有効 cache key で
`cache_map` を引く**。

cache key の組み立ては:

- **`make_load_request`** ([src/app.rs:20040](../src/app.rs)) が item 種別ごとに
  `LoadRequest` を組み立てる (`cache_key_override` / `pdf_page` / `zip_entry`
  などのフィールドを埋める)。Container 系は `container_cache_base_key` と
  `apply_folder_thumb_pin` 経由でピン考慮済みのキーが入る
- **thumb_loader.rs:582-593** が `LoadRequest` から実際の DB 検索キー (filename)
  を取り出す: 優先順は `cache_key_override` → `pdf_page_cache_key(page_num)` →
  `zip_entry` → `path.file_name()` というチェーン

**この filename pick ロジックを `thumb_loader.rs` から独立した pub fn に切り
出し、seed フェーズとワーカーの両方から呼ぶ**。新規にキー組み立てを書き
起こさない (組み立てが二重化すると ZipFile / PdfFile / ピンの場合分けで
必ずずれる)。

```rust
// 提案: thumb_loader.rs に追加
// 既存ワーカーは「key 取れなければ空文字 fallback」だが、seed phase からも呼ぶため
// **Option を返して呼び出し側で skip** する形にする (= 事故防止)。
pub fn cache_key_for_request(req: &LoadRequest) -> Option<Cow<'_, str>> {
    if let Some(ref key) = req.cache_key_override {
        Some(Cow::Borrowed(key.as_str()))
    } else if let Some(page_num) = req.pdf_page {
        Some(Cow::Owned(crate::grid_item::pdf_page_cache_key(page_num)))
    } else if let Some(ref name) = req.zip_entry {
        Some(Cow::Borrowed(name.as_str()))
    } else {
        req.path
            .file_name()
            .and_then(|n| n.to_str())
            .map(Cow::Borrowed)
    }
}
```

既存 thumb_loader.rs:584-593 のローカル変数組み立てもこの関数経由に置き換える
(リファクタを一緒に入れる)。既存挙動の `""` fallback は呼び出し側で
`.unwrap_or(Cow::Borrowed(""))` してマイグレーションする。

```rust
// 疑似コード (seed フェーズ)
// 1) read guard 内では集計データを Vec に貯めるだけにし、guard を落としてから
//    record_aspect_sample / 即決判定を行う (borrow と lock の取り回しが楽になる)。
// 2) cache hit 判定は worker と同じく `req.mtime` / `req.file_size` の一致を
//    必須にする (thumb_loader.rs:618 と同じガード)。これが無いと「同じ
//    filename のまま中身が更新されたファイル」で古い source_dims が統計に混ざる。
//    ⚠️ `make_load_request` は container pin 経由で leaf 側の mtime/file_size に
//    書き換えることがあるため、image_metas の生値ではなく **構築後の `req`** を
//    比較対象に使うこと (= worker と同じ参照点)。
// 3) `staged.len() >= min_samples` 到達で早期 break。probe (decode_thumb_dims) は
//    予算 `min_samples * 2` でガード。Some ヒット (HashMap 参照のみ) は zero cost
//    なので予算消費しない。
let min_samples = min_samples_for(eligible_total);
let mut staged: Vec<(usize, f32)> = Vec::new();
let mut probe_budget: usize = min_samples.saturating_mul(2);
{
    let map = cache_map.read().unwrap();
    for (idx, item) in self.items.iter().enumerate() {
        if staged.len() >= min_samples {
            break;  // §4.1.2 の予算: 到達したら seed 終了
        }
        // mtime / file_size は self.image_metas[idx] から取る (Vec<Option<(i64, i64)>>)。
        // None の item (= meta 取得失敗、または Video) は seed ではスキップ。
        let Some((mtime, file_size)) = self.image_metas.get(idx).and_then(|m| *m) else {
            continue;
        };
        let Some(req) = make_load_request(item, idx, mtime, file_size, /* ... */) else { continue };
        let Some(key) = thumb_loader::cache_key_for_request(&req) else { continue };
        let Some(entry) = map.get(key.as_ref()) else { continue };
        // ⚠️ 必須: worker と同じ cache hit 判定 (req 側の値で比較、§注意書き参照)。
        if entry.mtime != req.mtime || entry.file_size != req.file_size {
            continue;
        }
        let ratio = match entry.source_dims {
            Some((w, h)) if w > 0 => h as f32 / w as f32,
            Some(_) => continue,
            None if probe_budget > 0 => {
                probe_budget -= 1;
                // 旧 cache 救済: メモリ上の WebP/JPEG ヘッダだけ読む (追加 I/O なし、§10 参照)
                let Some((w, h)) = catalog::decode_thumb_dims(&entry.jpeg_data) else { continue };
                if w == 0 { continue; }
                h as f32 / w as f32
            }
            None => continue,  // 予算切れ
        };
        staged.push((idx, ratio));
    }
}  // ← ここで read guard が落ちる
for (idx, ratio) in staged {
    self.record_aspect_sample(idx, ratio);
}
self.maybe_apply_auto_aspect();  // seed 直後に即決判定
```

**動画の経路**: `Video` アイテムは `image_metas[idx] = None` で、かつ
`make_load_request` も `None` を返す (動画は通常の thumb worker ではなく
別経路でサムネ取得)。**初期 seed では動画は対象外**で、`poll_thumbnails` が
動画サムネ完了通知を受け取った後の `record_aspect_sample` 経路で集計される。
seed フェーズで「動画も拾えるはず」と思って分岐を足さないこと。

⚠️ `CacheEntry::source_dims` は `Option<(u32, u32)>` という **1 フィールド**
[src/catalog.rs:36](../src/catalog.rs) (`source_width` / `source_height` の
2 つではない)。byte data は `entry.jpeg_data: Vec<u8>` ([src/catalog.rs:33](../src/catalog.rs))。
旧バージョンが JPEG で保存していたエントリも auto-detect で読めるので
WebP / JPEG 混在で問題ない。

予算:

- まず `cache_map` lookup で `CacheEntry::source_dims = Some(..)` が取れる
  分だけ拾う (= 純粋な HashMap 参照、ゼロコスト)。これだけで `min_samples`
  到達することが大半。
- **`min_samples` に達した時点で seed 終了 & 即決判定**。それ以上は読まない。
- 不足する場合のみ、最大 **`min_samples * 2` 件** までを上限に
  `decode_thumb_dims(&entry.jpeg_data)` でヘッダ寸法を probe する。
  **これは追加ファイル I/O ではなく、準備済み map にある `Vec<u8>` 上の
  数バイト header decode** (`CacheEntry::jpeg_data`)。
  CPU コストのみで、1 件あたり 1ms 未満を想定 (実測すべき)。
- それでも不足する (= 完全に旧 cache のフォルダ) 場合は seed を諦め、Square
  で描画開始 → 後続の `poll_thumbnails` で段階確定に任せる。

この header probe 自体は追加 I/O を行わないが、要求の組立てには既存のピン解決等がある。
通常一覧は空の map のために全項目の要求を組み立てることを避け、復元だけで始める。
準備済み一覧での header probe は `min_samples * 2` で打ち切る。それでも UI が引っかかる兆候があれば
[docs/ui-responsiveness.md](ui-responsiveness.md) §4 のチェックリストに従って
worker 化する。詳細は §10 オープン論点。

### 4.2 候補選定アルゴリズム

⚠️ **2026-05 実装着手時に方式変更**: 設計レビュー段階では「フィット指標
`min(r/a, a/r)` の平均最大化」を採用していたが、単体テストで「半数 r=0.5 +
半数 r=2.0」のような **bimodal 対称分布で Landscape16x9 / Portrait9x16 が
選ばれる**ことが判明 (両端バケットで「合う側 0.889」が「合わない側 0.281」を
mean で上回り、Square の 0.5 を勝つため)。これはユーザー決定 C「混在 → Square」
と矛盾するため、**log(ratio) の中央値 → 最近接バケット**方式に切り替えた。

採用アルゴリズム:

```
1. 各サンプル r_i = h_i / w_i から s_i = log(r_i) を計算 (不正値は除外)
2. m = median(s_i)
3. best = argmin over a in ThumbAspect::all() of |m - log(a.height_ratio())|
```

性質:
- **対称な縦横混在は自然に m=0 (= log 1.0) → Square** へ収束
- 外れ値に頑健 (中央値ベース)
- 全 7 バケットのスキャンは線形、計算量 O(N log N) (ソート支配)

`fit_score(r, a) = min(r/a, a/r)` 関数は **診断・テスト用に残存** している。
セル内 letterbox 充填率の意味で実用上の解釈に便利だが、選択ロジックでは使わ
ない (詳細: [src/auto_aspect.rs](../src/auto_aspect.rs) module docstring)。

### 4.3 サンプル下限

```
min_samples = min(eligible_total, max(8, eligible_total / 4)).min(24)
```

意味:
- 基本は **アイテム総数の 25% または 8 件のうち大きい方**、上限 24 件
- ただし **`eligible_total` 自体が下限になるよう clip** (= 5 件しか
  画像がないフォルダなら 5 件揃えば確定する)

(eligible_total = フォルダ内の集計対象アイテム総数)

「画像が 0 件」のフォルダ (動画のみ・PDF のみで動画/PDF 比率も取れない等)
だけ判定保留 = 既存値のまま。それ以外の小フォルダでも揃えば確定する。

### 4.4 切替条件 (anti-flapping)

| 条件 | 値 |
| --- | --- |
| サンプル数下限 | `min_samples` 以上 |
| 改善幅 | log 距離マージン `> 0.10` (= `\|median - log(current.a)\| - \|median - log(best.a)\| > 0.10`) |
| 同候補勝利継続 | **750ms** または **+8 サンプル** の間、同じ `best` であり続ける。初回の未確定だけは §4.7 の短縮規則 (全件揃えば待たない / 揃っていなければ 200ms または +4) |
| 切替後 cooldown | 直近切替から **2 秒** は再評価しない |
| フォルダごとの上限 | **2 回** まで (3 回目以降は許可しない) |
| 入力ゲート | スクロール / キー入力後 **500ms** は適用保留、idle になってから反映。数えるのは一覧の世代が始まった後の入力だけ (§4.7) |

ユーザーの「あまり頻繁に切り替わらないように」という要求はこの 6 条件の
組み合わせで担保する。実機で違和感があれば §10 で挙げる調整パラメータを
触る。

切替回数を 2 回までに制限する理由: 1 回目は catalog 既存分で即決、その後
decode が進んで分布が大きく変わったら 2 回目で修正、それ以降はフラフラ感の
方が害が大きい。

### 4.5 初期確定の高速化

`start_loading_items` の時点で catalog から比率情報が十分量取れることが多い
(キャッシュ済みフォルダ)。この場合、**初回フレーム描画前に同期で 1 回判定**
して `effective_thumb_aspect` を確定させる。これが「Square で開いてからすぐ
切り替わる視覚的フリッカ」を防ぐ最大の手段。

未キャッシュフォルダではこの即決は失敗し、Square で描画開始 → decode 進行に
合わせて段階的に切り替わる。

### 4.6 フォルダ別の前回結果キャッシュ (2026-05 追補)

`%APPDATA%/mimageviewer/auto_aspect_cache.db` に、フォルダ / ZIP / PDF コンテナ、および
安定した仮想一覧であるブックマーク一覧ごとの前回 auto-aspect 確定値を保存する。再訪時は `reset_and_seed_auto_aspect` の直後、
catalog seed より前に `auto_aspect.current` をこの値で初期化し、従来の
「未確定なら 1:1」から始まる表示切替を減らす。

- 保存対象は `ThumbAspect` と診断用の sample 数 / eligible_total のみ。代表サムネ対象や
  サムネ画像 BLOB は既存 `catalog.db` / `folder_thumb_pins.db` の責務から動かさない。
- キャッシュ値は楽観的な初期値であり、後続の catalog seed / `poll_thumbnails` で集まる
  実統計が既存の 6 段ゲートを通れば補正される。ただしキャッシュ復元時は、保存時の
  `sample_count` と同等以上 (`min(sample_count, 現在の eligible_total)`) の実測 sample が
  集まるまでは上書きしない。前回より少ない部分統計だけで比率が即変更されるのを避けるため。
- ブックマーク一覧は非同期 build 前の空一覧段階でも前回値を復元し、実 rows の到着前に
  `1:1` を描画しない。後続の実サムネイル統計は通常どおりキャッシュ値を検証・補正する。
- Ctrl+G / Ctrl+S の検索結果ビュー、★一覧などの内容依存合成パスは、条件によって
  中身が変わるため保存・復元対象外。

### 4.7 フォルダ移動後の初回確定の待ちを短くする (§1.1004、2026-12-06)

**観測 (利用者)**: 「自動」で、フォルダを移動してサムネイルが画面に揃ってから比率が切り替わるまで約 1 秒待たされる。
画像の多いフォルダでも画面全体 (20 件ほど) に出てからワンテンポ遅れ、4 件ほどの小さいフォルダでも少し待たされる。

**原因 (コード)**:

1. Gate 3 (入力 idle 500ms) が、フォルダ移動を起こした操作そのものにも効いていた。`last_input_at` を更新するのは
   `App::bump_input_seq` だけで、移動の入口 (グリッドのクリック押下 `grid_pointer_press`、`grid_enter`、`grid_ctrl_nav`、
   `location_jump`、`drive_jump` など) は読み込み開始より前に bump する。クリックを離したことは bump しない
   (押下時だけ)。このため移動後 500ms は連勝の計測すら始まらなかった。
2. 初回の未確定でも確定後と同じ連勝 (750ms または +8 サンプル) を待っていた。小さいフォルダや表示済みのサムネイルが
   揃った後はサンプルがそれ以上増えないので、750ms をそのまま待つ。500ms + 750ms ≒ 1.25 秒の山はこの組み合わせ。

**規則 (利用者決定、案2)**:

- 世代の開始時刻 `AutoAspectState::generation_started_at` を `reset_for_new_generation` で記録し、Gate 3 は
  **それより後の入力だけ**を数える。移動後にスクロール・キー・クリックをすれば、今までどおり 500ms 保留する。
  reset を通っていない状態 (`None`) は全入力を数える。park / restore / bundle 移動では他の判定状態と一緒に運び、
  復元時に新しい時刻へ付け替えない (復元後は全入力を数える保守側)。
- **開始時刻を新しくするのは「利用者が別の一覧へ移った」reset だけ**。reset は typed な理由
  `AutoAspectResetCause { Reload, Navigation }` を受け取る。
  - `Reload` (既定): reset 前の開始時刻をそのまま引き継ぐ (`None` は `None` のまま)。ファイル監視による内容の更新、
    最新の情報に更新、閲覧履歴・ブックマーク一覧の更新、Collection の空一覧 install 後の到着・再構築・削除通知、
    Smart Folder / サブフォルダ展開の更新と、設定変更 (重複表示・隠しファイル・Susie など)・並べ直し・ファイル名スタックの解除による
    再走査、warm PDF / EPUB の検証後の作り直しはこれ。新規開始と更新が同じ走査の入口を共用する経路 (サブフォルダ展開・Smart Folder) では、
    入口の中で理由を決めず、呼び出し側から受け取る (理由が無いときは `Reload`)。
    メニュー・ツールバー・キーボード・ゲームパッドのピッカーで**今表示中の一覧を選び直す**操作 (Smart Folder・Collection・ブックマーク・
    閲覧履歴・★一覧・お気に入り) も、履歴や走査の扱いは変えずに理由だけ `Reload` にする。この「表示中の一覧と同じか」の比較は
    `Navigation` を `Reload` へ落とすためだけに使う。ただし同じ一覧を同じと判定できなかったときは `Navigation` が残り、操作直後の入力を
    ガードから外す側に倒れるので、比較は表記の揺れで外れないものにする: Smart Folder・Collection・★一覧は ID や段階で比べ、
    お気に入り・クイックフォルダのようにパスで比べるものは、大文字小文字・区切り文字の向き・末尾の区切り文字の違いを同じとみなす
    (独立レビューで、`C:\pics\` と `C:\pics` の違いで選び直しを見逃す経路が見つかった)。`\\?\C:\` と `\\?\UNC\` の形は通常の形へ
    読み替えて比べ、通常の形へ読み替えられない形 (`\\?\Volume{...}` など) がどちらかにあれば「判定できない」として `Reload` にする。
    さらに、どちらかのパスが**正規の形でなければ** (`.` / `..` の成分、連続した区切り文字、末尾が `.` や空白の成分など) 同じく「判定できない」
    として `Reload` にする。正規の形への書き換えはしない。表記の違いを 1 つずつ書き換えの規則で追うと、レビューのたびに別の表記が見つかったため
    (末尾の区切り文字 → `\\?\` 形式 → `.` の成分)。正規の形でないお気に入りは高速化が効かないだけで、従来どおりに戻る。
    **残りの制限 (受け入れ)**: ジャンクション・シンボリックリンク・subst・8.3 形式の短い名前のような別名は解決しない
    (解決にはディスクへの問い合わせが要り、UI スレッドで同期 I/O になる)。別名で表示中の一覧を選び直すと移動として扱われ、
    選び直しの操作の直後でも比率が切り替わり得る。起きるのは利用者が自分で一覧を選び直した直後だけで、影響は比率の切り替わりが
    最大 500ms 早まることに限られるので、表記の別名をこれ以上追わない。再読み込みの直前までスクロールしていれば、
    その入力は今までどおりガードに数える。
  - `Navigation`: 開始時刻を reset の時刻にし、移動を起こした操作 (それより前の入力) を数えない。
  - 理由は、移動か更新かを知っている**要求の作成側**が明示し、要求と一緒に一方向に運ぶ。`MainListNavigation` は常に `Reload` で作られ
    (`capture_main_list_navigation`)、移動の要求だけが `with_auto_aspect_navigation()` で指定する。採用口
    `adopt_main_list_navigation_with_completion` は履歴の種類を見ずに、受け取った理由を install の境界 (`MainListInstallBoundary`) と
    `SidecarLoadContinuation` へ渡すだけにする。ZIP の列挙待ち (`ZipEnumeratePending`) と PDF / EPUB の未採用要求
    (`PdfOpenPhase::ColdCandidate`) は理由を pending に持ち、完了時の採用へ渡す。書庫・フォルダの open は、既存の typed な意図
    (`StartupListIntent` の明示の入口 = `enters_folder_list` と同じ分類、`FolderOpenScanPurpose`) から理由を取る。
  - **付け漏れは従来どおりの側に倒れる**: 理由を指定し忘れた移動は `Reload` になり、移動の操作に 500ms ガードが残る (高速化が効かない
    だけで、§1 の要件は弱めない)。逆に `Navigation` を誤って付けると操作直後の入力がガードから外れるので、付けるのは移動だと
    要求の作成側が知っている経路だけにする。
  - 二段階で採用する経路では、`Navigation` は最初の採用だけに使う。warm PDF / EPUB は列挙完了前に先行採用し、
    `PdfOpenPhase::CommittedVerification` でページ数が違えば同じ文書を作り直すが、この作り直しは `Reload`。Collection の空一覧 → 到着も同じ。
  - `Navigation` にしている入口: グリッドからのフォルダ・書庫 (ZIP / PDF / EPUB) を開く操作、フォルダツリー、場所メニュー・アドレスへのジャンプ、
    ドライブ移動、履歴の戻る・進む、兄弟フォルダ移動・親へ戻る、クイックフォルダの別スロット・別一覧への切り替え、ブックマーク・閲覧履歴の
    入口と行を開く操作、Collection を開く・別の本へ移る・検索から出る、★一覧 / Collection の明示の open、Smart Folder への移動、
    サブフォルダ展開の開始・復帰、★固定の範囲から本・文書を開く操作、起動時の初期一覧の採用。
  - `Reload` のまま (従来どおり 500ms が残る) と決めた移動: Ctrl+G の検索ビュー内の掘り下げ・再投影 (`global_search_ui.rs`) と、
    検索中の保存グループの入口 (`saved_group_actions.rs`)。どちらも同じ内容の再適用と同じ経路を通り、要求の時点で区別できないので保守側に置く。
    ドライブ一覧・ZIP 内の階層の差し替え・★固定の行の直接復元のように、そもそも判定状態を reset しない経路は変えない (理由を付けるためだけの
    reset は足さない)。
  - 経緯: 当初は呼び出し元で「移動前と移動後のパス」を比べたが、ZIP / PDF の待ち画面が列挙の完了前に `current_folder` を書庫のパスへ
    書き換えるので、書庫を開く移動を再読み込みと誤った (検収で判明)。次に判定状態の側に一覧の識別子を覚えて reset のたびに比べたが、
    識別子が実際の一覧とずれる経路 (ドライブ一覧・★固定の復帰・Collection の子 → root・Ctrl+G の結果一覧) が独立レビューのたびに見つかった。
    どちらも「移動か更新か」を見えている状態から推測していたので、推測をやめ、要求の作成側が明示する形にした (統括の決定)。
    履歴の種類 (`MainHistoryOperation`) から決める案も、閲覧履歴・ブックマークの更新が `Restore`、クイックフォルダの移動が `SameLocation` に
    なるので採らなかった (設計確認の独立レビュー)。
- **初回の未確定** (`current.is_none() && switches_done == 0`) だけ連勝を短くする。
  - 全件の判定材料が揃った (全サムネイルが終端 = `auto_aspect_thumbnails_terminal()`) なら連勝を待たない。
    以後サンプルが増えないので、待っても判定は変わらない。当初は `samples >= eligible_total` でも揃ったとみなす案だったが、
    表示除外のある Collection では分母から音声を全部除く一方で画像付きの音声は samples に入るため、未到着の音声画像を
    待たずに確定してしまう (独立レビュー P2)。通常のフォルダではサンプルが全部来た時点で全サムネイルも終端なので、
    終端だけで判定しても速さは変わらない。
  - 揃っていなければ連勝を **200ms または +4 サンプル** にする。
- 確定後 (前回値のキャッシュ復元を含む) は従来どおり 750ms / +8、cooldown 2 秒、切替上限 2 回。
  キャッシュ復元は「前回の確定」を引き継ぐので初回扱いにしない (表示中の比率を変える判断なので慎重側に残す)。
- 切替のログに通った規則 (`immediate` / `all_ready` / `first_streak` / `streak`) を出し、実機の詳細ログで追えるようにする。

**サンプル下限 (`min_samples_for`、最大 24) は待ちの原因か (タスクの確認事項)**: 通常の配置では原因ではない。
`update_keep_range_and_requests` は可視範囲に上下 1 行を足した範囲 (`vis_first - cols` 〜 `vis_first + items_per_page + cols`、
`items_per_page = ceil(viewport_h / cell_h) * cols`) を `priority=true` で要求し、これは先読み抑制
(`decide_prefetch_allowed`) を受けない。一覧の先頭では `(ceil 行数 + 1) * 列数` 件が先に来るので、
画面に 20 件ほど見えている配置 (5 列 × 4 行なら 25 件、4 列 × 5 行なら 24 件) は先読みを待たずに 24 件へ届く。
届かないのはサムネイルを大きくして列数・行数が少ない配置 (例: 3 列 × 4 行で 15 件) で、残りは先読みが
「可視範囲のサムネイルが全部終端になってから」(かつ移動から 100ms 後) 要求されるので、数件分のデコードだけ遅れる。
**下限は下げない (不採用)**。下げると、画面に見えている少数のサンプルで初回を決め、残りが届いた後に 2 回目の切替
(見た目の変化) が起きやすくなり、「頻繁に切り替わらない」という根本要件 (§1) を弱める。大きいサムネイルの配置での遅れは
デコード数件分で、今回の主因 (500ms + 750ms) より小さい。

**独立レビューで検討して変えなかった点**:

- 1 フレームの中では、サムネイルの受け取り (`poll_thumbnails`、ここで判定する) がスクロール・キー・ゲームパッドの処理より先に走る。
  このため、移動後の最初の入力と判定材料の揃いが同じフレームに重なると、その入力が記録される前に切り替わる。
  この順序は既存のもので、従来も移動から 500ms 以降は同じことが起き得た。幅は 1 フレーム (約 16ms) で、起きた場合も
  通常の切替が 1 回早く出るだけ (スクロール位置は `fixup_scroll_for_aspect_change` が保つ)。判定をフレームの終わりへ動かす
  構造変更は、受け取りと同時に切り替える既存の経路・テストを広く変えるので今回は行わない。egui の生の入力を別に見て
  先送りする案は、「入力」の定義を 2 か所に持つことになるので採らない。
- `auto_aspect_thumbnails_terminal()` は全 items を走査するが、呼ぶのは初回未確定で切替候補があり連勝待ちの間だけで、
  その状態は通常 200ms / +4 で終わる (候補が変わると連勝がやり直しになるので厳密な上限ではない)。最初の終端でない item で
  打ち切るので、毎フレームの経路に常時は加わらない。
- 上の 2 点は独立レビュー (2 回目) で、許容事項として受け入れられた。

**状態の組み合わせを減らす検討**: 新しい状態は `generation_started_at` 1 つだけで、既存の世代リセットの時点に記録する
(確定の時点を既存の reset に揃える)。移動の理由は App に「保留中の理由」として置かず、既存の要求 (`MainListNavigation`・
install の境界・sidecar の continuation・書庫の列挙待ち) に載せて一方向に運ぶので、割り込み・取り消し・遅着の扱いは既存の要求の世代管理に
乗る (消費済みの印などの新しい状態は足していない)。入力の側に「この入力は移動用」と印を付ける案は、入力の入口が多く
(グリッド・ツリー・アドレスバー・ドライブ・履歴・ゲームパッド・全画面からの移動) 漏れると不変条件を破る側に倒れるので採らなかった
(要求の側の理由は、漏れても従来どおりの側に倒れる)。
連勝の要件は「初回の未確定か」だけで分け、キャッシュ復元・確定後・2 回目の切替は既存の 1 系統に残した。
まれな失敗はこの変更に関係しない (永続データの変更なし)。

## 5. アーキテクチャ

### 5.1 設定モデル

```rust
// src/settings.rs
pub struct Settings {
    /// 既存フィールド。ユーザーが手動で選んだ比率。
    /// Auto モードでも **書き換えない** (= Manual に戻したときに直前の手動値が
    /// 復活するよう保持)。Auto 未確定時の effective 値ではない (§5.3 参照)。
    pub thumb_aspect: ThumbAspect,

    /// 新規。デフォルト false (既存ユーザー保護)。`#[serde(default)]` を付ける。
    pub thumb_aspect_auto: bool,
    // ...
}
```

`bool` で十分 (enum 化はオーバーキル)。

### 5.2 ランタイム状態

`AutoAspectState` belongs to the displayed items context. In addition to detached
`ViewerContextBundle`, parking a resident smart-folder root moves the complete state into the
prepared-grid layout snapshot beside `scroll_offset_y`. `current` is not sufficient: samples are
index-keyed, while the cache gate, streak, and switch history describe the same root's decision.
When restoring into a new App items generation, rebind only `AutoAspectState::items_generation`
while preserving the samples and decision state.

```rust
// src/app.rs の App 構造体に追加
pub struct AutoAspectState {
    /// このフォルダの items_generation。世代が変わったら全リセット。
    pub items_generation: u64,

    /// 集計済みサンプル: idx -> ratio (h/w)。重複追加防止のため idx キー。
    pub samples: HashMap<usize, f32>,

    /// 確定済み (or 仮確定) の自動比率。
    /// None なら未確定 = `effective_thumb_aspect()` は **常に Square** を返す
    /// (auto モード時。直前の手動値に引きずられない仕様。§5.3 参照)。
    pub current: Option<ThumbAspect>,

    /// このフォルダで何回切り替えたか (0..=2)。
    pub switches_done: u8,

    /// 直近切替時刻 (cooldown 判定用)。
    pub last_switch_at: Option<Instant>,

    /// 連勝中の候補: (aspect, since_when, sample_count_when_started)
    pub streak: Option<(ThumbAspect, Instant, usize)>,

    /// 新しい一覧へ移った時刻。入力ゲートはこれより後の入力だけを数える (§4.7)。
    /// `AutoAspectResetCause::Navigation` の reset でだけ更新し、`Reload` では引き継ぐ。
    pub generation_started_at: Option<Instant>,
}
```

### 5.3 主要関数

#### 純関数 (新規 `src/auto_aspect.rs`)

テスト容易性のため、判定ロジックは副作用なしで切り出す。

```rust
pub fn fit_score(ratio: f32, candidate: ThumbAspect) -> f32 {
    let r = ratio;
    let a = candidate.height_ratio();
    (r / a).min(a / r)
}

pub fn pick_best(samples: &[f32]) -> Option<ThumbAspect> {
    // §4.2 のアルゴリズム: log(ratio) の中央値 → 最近接 ThumbAspect。
    // samples が空 / 全部不正値 なら None。
}

pub fn min_samples_for(eligible_total: usize) -> usize {
    // §4.3 の式: アイテム総数の 25% または 8 のうち大きい方、上限 24、
    // ただし eligible_total 自体を超えないよう clip (= 小フォルダ対応)。
    let ideal = (eligible_total / 4).max(8).min(24);
    ideal.min(eligible_total)
}

pub enum AspectDecision {
    Hold,
    Switch(ThumbAspect),
}

/// サンプルとヒステリシス基準だけで「切り替えるべきか」を決める純関数。
/// **cooldown / switches_done / streak / scroll-idle は呼び出し側 (App) で判定する**。
/// この関数の責務はサンプル下限到達 + log 距離マージン判定のみ。
///
/// `log_margin` はバケット間距離の log 空間でのマージン。例: 0.10 で「current
/// バケットより best バケットの方が log_margin 以上中央値に近い」場合のみ switch。
///
/// テスト容易性のため副作用なし。`§9.1` のヒステリシステストはこの関数を呼ぶ。
pub fn decide_auto_aspect(
    samples: &[f32],
    eligible_total: usize,
    current: ThumbAspect,
    log_margin: f32,  // 例: 0.10
) -> AspectDecision {
    if samples.len() < min_samples_for(eligible_total) {
        return AspectDecision::Hold;
    }
    // 中央値を計算 (有効サンプルのみ、ソートして median)
    let median = /* log(ratio) の中央値 */;
    let best = nearest_bucket_to_log_ratio(median);
    if best == current {
        return AspectDecision::Hold;
    }
    let curr_dist = (median - current.height_ratio().ln()).abs();
    let best_dist = (median - best.height_ratio().ln()).abs();
    if curr_dist - best_dist > log_margin {
        AspectDecision::Switch(best)
    } else {
        AspectDecision::Hold
    }
}
```

`pick_best` / `decide_auto_aspect` ともに O(N log N) (ソート支配)。実装は
[src/auto_aspect.rs](../src/auto_aspect.rs) を参照。

#### `App` メソッド (副作用あり)

```rust
impl App {
    /// 実描画で使う比率。
    /// - Manual モード: settings.thumb_aspect をそのまま返す
    /// - Auto モード未確定: **常に Square** (1:1 開始の仕様、直前の手動値に
    ///   引きずられないように明示的に固定)
    /// - Auto モード確定後: auto_aspect.current
    pub fn effective_thumb_aspect(&self) -> ThumbAspect {
        if self.settings.thumb_aspect_auto {
            self.auto_aspect.current.unwrap_or(ThumbAspect::Square)
        } else {
            self.settings.thumb_aspect
        }
    }

    /// 通常一覧: 世代リセットと前回値の復元だけ。要求や初期見本は作らない。
    fn reset_auto_aspect_with_seed(&mut self, aspect_seed: Option<AutoAspectCacheEntry>);

    /// 準備済み合成一覧・Collection: 上記の復元と map からの見本投入。
    /// 十分量あれば即決もここで行う。
    ///
    /// **呼び出し位置**: `start_loading_items` 内の
    /// **`catalog.delete_missing()` 完了後、`spawn_thumbnail_workers()` 起動前**。
    /// 現コード ([src/app.rs:7329-7354](../src/app.rs)) でいうと `sli_catalog_delete_missing`
    /// perf event の直後、`spawn_t0` ローカル変数を作る直前あたり。
    /// この時点で `self.items` / `image_metas` / `cache_map` がすべて確定しており、
    /// かつ worker spawn 前なので `display_px` 更新やワーカー競合とも干渉しない。
    fn reset_and_seed_auto_aspect(&mut self, cache_map: &CacheMap);

    /// poll_thumbnails で新着 Loaded を反映するときに呼ぶ。
    fn record_aspect_sample(&mut self, idx: usize, ratio: f32);

    /// 毎フレーム末尾 or poll 後に呼ぶ。条件を満たしたら切替を実施。
    fn maybe_apply_auto_aspect(&mut self);
}
```

#### 永続キャッシュ (`src/auto_aspect_cache.rs`)

`AutoAspectCacheDb` は `auto_aspect_cache.db` に `folder_key -> aspect` を保存する。
`App::reset_auto_aspect_with_seed` は Auto モードかつ検索結果等の内容依存ビューでない場合に
前回値を復元し、`maybe_apply_auto_aspect` は実際の切替または no-op 確定時に
現在の確定値を upsert する。書き込みは 1 フォルダあたり通常 1〜2 回で、毎フレームの
DB アクセスは行わない。
ブックマーク一覧は stable synthetic path を cache key とし、非同期 build の空一覧世代でも
`eligible_total == 0` の判定より前に復元する。
復元した値は、保存時の `sample_count` と同等以上の実測 sample が集まるまで
`cached_sample_gate` で保護される。
リセットはサムネイルキャッシュ管理ダイアログの削除操作に連動する:
現在フォルダ削除は該当 `folder_key`、古いキャッシュ削除は `updated_at` が指定日数より
古い行、全削除は全行を削除する。

通常一覧で記録が無い場合は 1:1 から始まり、表示・先読みで届いた見本が必要数に達してから切り替わる。
以前の「一覧順で保存済み行を選ぶ」方法と異なり、再開したスクロール位置や見た範囲により、確定・保存される比率が変わり得る。
必要数は対象数の 1/4 を基本とする 8〜24 件（8 件未満の一覧は全対象）で、復元済みなら前回の見本数によるゲートも残る。
表示範囲で数が足りなければ、待つだけでは確定せず、別の項目を表示するまで前回値または 1:1 を保つ。
保存済み行の見本を集める専用 job は、seed との順序・失効・占有・要求組立ての所有を増やすため採らなかった。
設計の比較と合意経緯は [§1.800 S1 §4S.1-7 / §4S.6](book-close-lag-800-plan.md#4s-案-s1-の設計-採用r9-の指摘を受けて-r10-で改訂2026-11-17) を参照。

#### レーティング一覧のsession位置と比率 (§1.328、2026-10-07)

★一覧は内容依存のため、引き続き永続path cacheの対象にしない。一方、同じsession内の
履歴復帰では、選択キー・pixel scroll・その座標を決めた確定比率を一緒に保持する。
`TopLevelGridView` の★段別 `RatingGridPosition` (最大5件) が単一ownerで、既存の
`ViewerContextBundle` の交換に伴って移動する。別contextへのcloneでは持ち出さず、
「場所を忘れる」で消す。起動復元の `StartupListIntent` の運搬・採用とは独立する。

保存は既存の `save_leaving_folder_grid_position` から同じRating保存helperへ接続する。
Folder/PDFの採用とZIPの先出し表示が同じhelperを使い、ZIP列挙待ちの空の旧一覧で
保存済み位置を上書きしない。★段変更では旧surfaceの★数、物理採用でsurfaceが先に
Folderへ変わった場合は旧itemsのrows stampを使う。選択キーは置換前itemsから取り、
新しく準備されたrows/indexを移動元として使わない。SLIを通らない明示Rating退出と
ドライブ一覧への移動も、sourceを消す前に同じhelperを呼ぶ。

prepared/legacy Rating installは `VisibleInstallAuthority::Rating { stars }` を渡す。
その★段の確定比率とsample数だけを `SidecarLoadContinuation.auto_aspect_seed` に運び、
`reset_and_seed_auto_aspect_with_seed` がreset後・catalog seed前に既存cacheと同じ
`current` / `cached_sample_gate` を復元する。初回描画前に比率が揃い、install後に同じownerの
scroll/選択キーを復元する。replay/Backspaceのopened-path選択は引き続き最後に優先する。
Auto OFFではseedを使わず、利用者の手動比率を優先する。

Smart Folderは元items/thumbs自体を戻すため `AutoAspectState` 全体を保持するが、Ratingは
rowsを毎回再構築する。Ratingでは古いindex sample・streak・切替予算を復元しない。
同じ行キーでも代表画像・pin・内容が変わり得るため、新世代の実測で前回比率を検証する。
membership減少時のsample gateのclipも既存判定を使う。全stateのremapや新しい再試行・
modalを追加する案は採らず、既存seed/ゲートと成功採用ownerへまとめて簡素化した。

修正前の描画回帰では、cold catalogの復帰で一度可視化した下方の選択行が、後着sampleの
Square→3:4切替と先頭行anchorによって画面外へ出た。toolbar ←相当のhandler、→後の←、
Backspaceで3件ともvalid red。実機ログの十分なwarm seedによる初回切替は選択復元より前なので、
そのログだけで実機報告の直接原因まで断定しない。縦長fixtureの実アプリ確認は別途必要。

同型調査の範囲: bookmarksはstable synthetic pathの永続cache、Smart Folderはresident layout、
CollectionはID別prepared seedを既に所有する。検索結果(Ctrl+S/G/★固定)とTagはcache対象外で、
履歴←/→を拒否し、Backspaceでは結果を再構築する。検索由来Snapshotはpixel scroll/itemsを
戻すが比率を保存しない。これらにはRatingの★段別ownerを流用せず、検索/Snapshotの
戻りownerへlayoutをまとめる設計が残る。閲覧履歴・サブ展開もcache対象外で、既存の
opened-row anchor不足と合わせて別の復帰owner整備が必要。今回その動作は変更しない。
Driveもcache対象外で専用installを使う。通常はiconだがpin代表画像はAuto sampleになり得るため、
比率/位置を組として保存するDrive復帰ownerの整備を別件に残す。A/Bの通常一覧はpath cache、
Ratingは上記のcontext位置ownerで扱う。
2026-10-07追補: SLIを通らない検索entry、検索結果の最初の採用、Rating→Collectionの
accepted openでも、旧itemsを置き換える前に同じRating保存helperを呼ぶ。検索entry後も
旧一覧は結果到着まで操作できるため、entry時だけでなく結果採用時にも最新位置を捕捉する。
採用後はRating flagが落ち、後続の検索結果更新は保存しない。復帰のsaved-key優先順位は
維持する。Collection側のentry anchor/比率の挙動は変更しない。
prepared/legacy共通のRating採用ownerが表示rowsの★段stampを確定し、検索surfaceへ
変わってもまだ表示中の旧Rating rowsの★段を保存helperが識別できるようにする。
★段stampの公開はこの共通採用ownerだけが行う。worker結果の到着時には新★段へ
上書きせず、旧itemsの保存完了まで旧★段を保持する。検索結果待ちの★3から★5へ
移る場合も、待機中の最新選択/offsetは★3へ保存され、★5の位置へ混入しない。

### 5.4 描画側の置き換え

`ui_main.rs:2005-2006` を含む全 `self.settings.thumb_aspect.height_ratio()`
参照を `self.effective_thumb_aspect().height_ratio()` に置換する。
箇所は数えるほどしか無いはずだが、grep で機械的に確認する:

```bash
rg 'settings\.thumb_aspect[^_]' src/
```

(`thumb_aspect_auto` を巻き込まないよう `[^_]` 後置)

## 6. 切替時のスクロール位置補正

セル比率変更は `cell_h` を変えるので、放置すると現在見えている行が
画面外に飛ぶ。手動切替でも今ガクッと飛んでいるはず (= 既存バグ)。
**今回の修正でついでに直す**。

2026-10-07追補: `last_cell_size` / `last_cell_h` は描画の予測値にも使われ、一覧を
置換しても前一覧の値が残る。これだけで補正すると、新一覧のoffsetを別一覧の行高で
解釈してしまう。`App.grid_aspect_layout` を `UnlaidOut` / `Thumbnail` / `Details` の
typedな描画記録とし、Thumbnailはcontext ID・items generation・列数・実セル幅/高を持つ。
単一UI paneの記録であり、context bundleに転送する状態や新しいpending stateではない。

thumbnail描画は寸法の変化有無にかかわらず毎回この記録を公開し、details描画はDetailsへ
置き換える。fixupは同じcontext・世代・列数で、現在もThumbnailの場合だけ先頭行を
`floor(offset / old_h) * new_h` へ補正する。補正後の記録高を即更新して同フレームの
二重呼び出しを冪等にする。新一覧・別context・列数変更・Detailsには再anchorする
自分自身のthumbnail layoutがないためoffsetを動かさず、既存の初回layout/clampと
opened-pathのensure-visibleに任せる。互換の`last_cell_h`予測更新は続ける。

新しい世代のinstallが旧描画記録を自然に不一致にするので、各installへのreset追加、
待機・repaint・再ensure-visibleは不要。同世代のsmart appendや通常の比率変更は
自分の描画記録で補正する。cache復元は比率の復元であり、描画記録を公開しない。

実機のwarmログは、SLIのoffset reset後・Rating位置復元前のseedで切り替わる。
offset 0への旧fixupだけでは観測された連続跳躍を説明できず、直接原因は断定しない。
Collection installerの即時seedも、presentation/世代の公開前は母数0で切替判定を通らない。
回帰は共通seed ownerで実cache entryによる即時Switchを起こす境界検査と、Ratingの
実catalogを使ったsaved 3:4→Holdの往復検査を分けて行う。

2026-10-07追加調査 (`983d68272`実機): 保存3:4の復元後にSwitchがない場合でも、
選択は正しいまま可視範囲が中間から末尾へ移る報告が残った。
追加のcode調査で、Rating採用時だけ宛先favorite表示の遷移を通らず、子のoverlayを使って
初回描画した後、frame末尾のreconcileで共通表示へ戻る経路を確認した。
共通10列・子favorite6列では、最初のensure-visibleは6列の大きいセル/行数でoffsetを計算し、
次frameの10列ではそのpixel offsetが短いcontentの末尾へclampされる。比率Switchは不要。
600項目・row30・Rating3:4/子2:3の回帰でこの表示設定の所有境界を検査する。
これはコード上の再現経路であり、利用者の実設定がfavorite overlayを使うか、ログの各数値が
この経路かは次の実機診断で確認する。実機ログだけで原因確定したとは扱わない。
最初の`[queue] vis`は`settings.grid_cols`と互換の`last_cell_h` / `last_viewport_h`による
先読み予測で、初描画前は旧一覧の寸法が残り得る。queue計算自体はoffsetを書き換えない。
thumbnailの初描画ではそのframeの幅・比率・列数・viewportを公開してからensure-visibleし、
行snapとmax-offset clampを行う。したがって初回ensureの前に、宛先の列数/表示設定を
確定する必要がある。scroll ownerの遅延や再ensureでは設定採用の順序違反を直さない。
main ScrollAreaは共有persistent IDを使い、offset注入はeguiの保持速度・animation targetを
消さない。eguiの結果はhalf-row以上の差でAppへ読み戻される。またraw wheelのない後続frameにも
private残量からsmooth deltaが届き得る。これらは移動可能な経路であり、実機原因だとは断定しない。
通常thumbnailのscroll target発行は確認できず、test-scriptのrow revealは別の診断producer。
旧touch glideは世代と行高で失効し、folder pane/musicのScrollAreaは別IDを持つ。

`[grid-scroll]`はRatingの保存/復元、ensure-visible、行snap、clamp、touch、
aspect fixup、wheel/gamepad、eguiの読み戻しをnormal loggerへ記録する。世代、保存/適用offset、
選択index、行矩形、列数、セル幅/高、viewport高を記録し、ScrollArea直前の入力と前後のStateも
採取する。パスや項目名は出さない。ログはこれらの境界/位置変更時のみで、待機や追加repaintを
導入しない。State reset、ID変更、再ensure-visibleで症状を覆う変更は行わない。

2026-10-07追補: touchの比較は描画offset（anchor+端数）ではなくcanonical anchor同士とし、
anchor変更とglide開始/終了だけを記録する。20pxの端数が静止中に残る場合や、glide中の
端数だけの進行では記録しない。egui viewport/Stateは一度だけ消費するensure-visible要求時に
採取し、端数/丸め差分を理由に毎frame出力しない。wheel/gamepad/readbackも実offset変更時のみ。
初layout前に繰り返され得るqueue予測の追加診断は削除した。logger用の選択位置探索は行わず、
行矩形はensure-visible ownerが既に計算した表示位置を再利用する。他の診断には選択indexと
geometryを残す。新しい重複除去stateや待機は不要で、既存ownerの境界だけで発火を決める。

Rating workerは宛先favoriteの表示順を純粋に投影し、既存のnavigation requestに保持する。
準備中の設定変更は既存のsort再準備経路で検証し、まだ表示中の子には適用しない。
visible installの共通位置保存後、新しい可視contextで既存favorite遷移を確定してから
seed/一覧を採用する。新規favoriteの継承値も退出元から渡す。legacy installも同じ投影を
materializeへ使う。通常の同一覧rebuildは現在の設定を使い、表示mode等は既存installが更新する。
これはSmart Folderの宛先投影/採用境界と同じ原則であり、新しい待機状態や非同期手順は作らない。

呼び出し経路:

- **自動切替** (`maybe_apply_auto_aspect` 内):
  `fixup_scroll_for_aspect_change(new)` → `self.auto_aspect.current = Some(new)`
  → cooldown / switches_done を更新
- **手動切替 (auto → manual)** (`ui_main.rs:569`, `:906` の個別比率クリック):
  `fixup_scroll_for_aspect_change(picked)` → `settings.thumb_aspect_auto = false`
  + `settings.thumb_aspect = picked`
- **「自動」を選択** (`ui_main.rs:569`, `:906` の「自動」クリック):
  current が None なら effective は Square (§5.3 参照)。Square と前比率が
  違う場合は `fixup_scroll_for_aspect_change(Square)` を呼ぶ。
  `auto_aspect.current = None` + `thumb_aspect_auto = true` でリセット。

auto state 自体の更新ロジックは経路ごとに違うため、scroll 補正だけを
分離した helper にして共有する。これで自動・手動どちらの切替でも視点が
保たれる。

## 7. UI

### 7.1 メニュー (ui_main.rs:569 周辺)

```
サムネイル比率 ▼
  ✓ 自動         ← 新規、最上部
  ──────
    16:9
    3:2
    4:3
    1:1
    3:4
    2:3
    9:16
```

- 「自動」のチェックは `settings.thumb_aspect_auto == true` のとき
- 「自動」クリック → `thumb_aspect_auto = true`、`auto_aspect.current = None` で再評価
- 個別比率クリック → `thumb_aspect_auto = false` + `thumb_aspect = 選択値`
  (自然な「手動指定したらマニュアル」操作感)

### 7.2 ツールバー (ui_main.rs:906 周辺)

ツールバーは radio button 群なので、「自動」をその先頭に同様に追加する。
ラベル文字列の長さに注意 (既存 UI のレイアウトに干渉しないか実機確認)。

## 8. 実装記録 (完了済みの構成)

依存順:

1. `src/auto_aspect.rs` 新規作成 (pure logic + 単体テスト)
2. `Settings::thumb_aspect_auto: bool` を `#[serde(default)]` 付きで追加
   (§11 参照、schema migration は不要)
3. `AutoAspectState` 構造体定義 + `App` フィールド追加 + `Default` 実装
4. `effective_thumb_aspect()` 追加 + 描画側の全置換
5. `reset_and_seed_auto_aspect` を `start_loading_items` 内の
   `catalog.delete_missing()` 完了後 / `spawn_thumbnail_workers()` 起動前で呼ぶ
   (§5.3 参照)
6. `record_aspect_sample` を `poll_thumbnails` の `Loaded` 反映直後で呼ぶ
7. `maybe_apply_auto_aspect` を `poll_thumbnails` 末尾で呼ぶ
8. `fixup_scroll_for_aspect_change` ヘルパーを作り、手動切替経路
   (`ui_main.rs:569` / `:906`) からも呼ぶよう改修 (§6 参照)
9. UI 改修 (メニュー・ツールバーに「自動」項目追加)
10. テスト (§9 参照)
11. ドキュメント更新

## 9. テスト

### 9.1 単体テスト (`tests/auto_aspect.rs` 新規)

| ケース | 期待 |
| --- | --- |
| 全件 r = 1.0 | `Square` が選ばれる |
| 全件 r = 1.5 (= 2:3) | `Portrait2x3` が選ばれる |
| 全件 r = 9/16 ≈ 0.5625 | `Landscape16x9` |
| 半数 r = 0.5, 半数 r = 2.0 (混在) | `Square` (最大 mean fit) |
| eligible_total=20, samples=3 | `min_samples_for(20) = 8` 未達なので App 側で保留 |
| eligible_total=5, samples=5 (小フォルダで揃った) | `min_samples_for(5) = 5` 到達 → 確定 |
| eligible_total=5, samples=4 | `min_samples_for(5) = 5` 未達なので保留 |

`min_samples_for` の境界値テスト (式の意図を固定する):

| eligible_total | 期待値 | 意図 |
| --- | --- | --- |
| 0 | 0 | 集計対象 0 件 = App 側で常に判定保留に分岐 |
| 1 | 1 | 全件揃えば確定 (`ideal=8` だが eligible でクリップ) |
| 5 | 5 | 同上 |
| 8 | 8 | 下限ぴったり |
| 20 | 8 | `20/4=5` < 8 なので下限 8 が勝つ |
| 32 | 8 | `32/4=8` でちょうど下限と一致 |
| 36 | 9 | `36/4=9` で下限を超えたので 25% ルール |
| 96 | 24 | `96/4=24` で上限ぴったり |
| 100 | 24 | 上限 24 でクリップ |
| 1000 | 24 | 上限維持 |

ヒステリシステスト (`decide_auto_aspect(samples, eligible_total, current,
log_margin=0.10)` の戻り値):

| ケース | 期待 |
| --- | --- |
| サンプル数 `< min_samples_for(eligible_total)` | `AspectDecision::Hold` |
| best == current | `AspectDecision::Hold` |
| `log(median)` がほぼ Square と Portrait3x4 の中間 (改善 ≈ 0.012) | `AspectDecision::Hold` |
| 全件 r=1.0, current=Portrait9x16 (log 距離 0.575) | `AspectDecision::Switch(Square)` |
| bimodal 対称 (r=0.5, r=2.0 半々), current=Portrait9x16 | `AspectDecision::Switch(Square)` (混在 → Square) |

### 9.2 状態遷移テスト

純関数だけでは扱えないロジック (cooldown / switches_done / streak 更新 /
seed 後の即決) を、`AutoAspectState` を直接 fixture で組み立てて `App` の
helper メソッド (例: `record_aspect_sample`, `maybe_apply_auto_aspect`) を
呼ぶ統合テストでカバーする:

- seed で `min_samples` 到達 → 即決して `current = Some(...)`、`switches_done = 1`
- 2 回目の切替が `cooldown` 経過前 → 据え置き
- 2 回目の切替が cooldown 経過後 → 適用、`switches_done = 2`
- 3 回目の切替候補が出ても無視 (`switches_done` 上限)
- スクロール / キー入力直後 (`last_input + 500ms` 内) → 適用保留
- §1.1004 (`src/app/tests/auto_aspect_first_decision.rs`): 移動前の入力は無視して全件到着で初回すぐ確定 /
  移動後の入力では 500ms 保留を維持 / 非終端の初回は 200ms・+4 / 確定後は 750ms・+8 と cooldown・上限を維持 /
  キャッシュ復元は初回扱いにしない / 全サムネイルが終端なら初回は連勝を待たない / reset 前の状態は全入力を数える /
  理由を指定しない reset (`Reload`) は開始時刻を引き継ぎ (`None` も保持)、`Navigation` だけが更新する / 採用口を通る移動は
  移動前の入力を数えない / ブックマークの `Restore` 経路の更新はガードを残す / クイックフォルダの移動は `SameLocation` でも `Navigation` /
  ZIP / PDF / EPUB を開く実経路は列挙完了時の reset まで理由を運び、明示の `Reload` も運ぶ / ZIP の列挙待ちの取り消し・遅着が
  後続の `Reload` に流れない / warm PDF の検証後の作り直しは開始時刻とガードを残す / ドライブ一覧を挟んだ移動も `Navigation` /
  表示除外のある Collection で samples が分母を超えても終端でないサムネイルがあれば連勝を待つ。Collection の初回採用
  (`Navigation`) と到着・再構築 (`Reload`) は `collection_grid` のテストで固定する
- `fixup_scroll_for_aspect_change` を呼ぶと `scroll_offset_y` が比例補正される

### 9.3 UI スナップショット (限定的に)

[docs/ui-snapshot-policy.md](ui-snapshot-policy.md) の方針に沿い、grid 全体の
スナップショットは取らない (dummy items を流す煩雑さと方針衝突)。代わりに:

- 「サムネイル比率」メニューに **「自動」項目が追加されている** ことと、
  Auto モード時に **チェックマークが「自動」側に付いている** ことを
  toolbar / menu 単体のスナップショットで確認する (= 既存の小さな
  UI snapshot と同じ粒度)

### 9.4 手動実機確認チェックリスト (実施状況未確認)

- 漫画 ZIP を開く → 2:3 か 9:16 に落ち着く
- 写真フォルダ (横向きスマホ写真) → 3:2 か 4:3
- スクショ・SNS 縦画像混在 → Square
- 動画オンリーフォルダ → 16:9
- フォルダ・ZipFile が並ぶ階層 → 代表サムネ次第 (実用上は集計対象が少ない
  ことが多く保留になるはず)
- スクロール中に切替が走らないこと
- 1 フォルダ内で 3 回以上は切り替わらないこと
- 手動で「16:9」を選んだ後、別フォルダを開いても勝手に自動には戻らないこと
- 「自動」を選んだ後、別フォルダを開くと再評価が走ること

## 10. 将来候補 (実機調整・追加改善)

- **ヒステリシス幅** (`log_margin = 0.10`): 実機で「微妙な改善で切り替わって
  しまう」感があれば 0.12〜0.15 に上げる (隣接バケット間 log 距離の下限が約 0.117 なので、0.15 以上だと「2 バケット跨ぐ場合のみ」に近づく)。
- **同候補勝利継続** (750ms): 短すぎると flapping、長すぎると「全然変わらない」
  感。実機で詰める。
- **切替最大回数** (2): 1 で十分かもしれない。実機で「2 回目が要らない」と
  感じれば下げる。
- **catalog からのシード処理**: `decode_thumb_dims` 自体は `catalog.load_all()`
  で既にメモリに乗っている `entry.jpeg_data` 上の header probe なので
  **追加ファイル I/O は無い**。CPU 時間のみ、数千件で 1 秒未満を想定。
  既存の `load_all` 自体のコスト (SQLite から全 row + BLOB を読む) は
  `sli_catalog_load_all` perf イベントで既に計測されており、auto-aspect は
  ここに「便乗」する形。実測 → 16ms/frame を脅かすようなら
  [docs/ui-responsiveness.md](ui-responsiveness.md) §4 のチェックリストに沿って
  worker 化する。
- **動画サムネの代表性**: Shell サムネが必ずしも動画フレームと同比率では
  ないケースがあるかも (16:9 動画の縦長 Shell サムネ等)。実機で違和感あれば
  動画は集計対象から外すフラグを追加。
- **「自動」表示時のラベル**: 確定済みなら "自動 (2:3)" のように現在採用中の
  比率を併記すると親切。実装は容易だが UI レイアウトに影響するかもしれない
  ので最初は無しでスタート。

## 11. リリース判断 / 互換性

- `Settings::thumb_aspect_auto` は **新規フィールド**、デフォルト `false`。
  既存ユーザーは Manual を維持。
- **`settings_db` の schema migration は不要**。`settings_db` は
  `serde_json::to_value(&settings)` で全フィールドを `settings_kv (key, value)`
  テーブルに JSON 値そのまま格納する設計 ([src/settings_db.rs:1-26](../src/settings_db.rs))。
  したがって新フィールドの追加は **`Settings` 構造体に `#[serde(default)]`
  属性を付けて足すだけ** で、旧 DB を新コードで開いても安全に既定値が入る
  (= 既存環境では自動的に `thumb_aspect_auto = false` で起動)。
- 代わりに **設定 roundtrip テスト** を追加する: `Settings { thumb_aspect_auto:
  true, .. }` を save → load して値が保たれることを確認。
  追加先は **`src/settings.rs` の `mod tests::phase3_sqlite`** 系
  (`save_load_roundtrip` 等の既存テスト群 — [src/settings.rs:4045](../src/settings.rs))。
  既存テストと同じ `setup_backup_env()` パターンを再利用する。
- `Settings::thumb_aspect` 自体は既存リリース済みフィールドなのでセマンティクス
  は変更しない (自動切替で書き換えないことで担保 — §5.1 参照)。
- ロールアウト時の説明は `htdocs/mimageviewer/manual/` の該当ページに 1 段落
  追加すれば足りる (バージョンタグは付けない — [CLAUDE.md のマニュアル記述方針](../CLAUDE.md))。

## 12. 触らないと決めた領域

- `catalog` スキーマの拡張 (`source_dims = None` 救済は `decode_thumb_dims`
  既存関数で十分)
- 新しい worker thread の追加 (既存 thumb 経路で十分量のデータが流れる)
- `ThumbAspect` 候補の追加 (7 種で十分カバー)
- 「ユーザーごとに学習したカスタム比率」のような ML 系拡張 (オーバーキル)

## 13. Collection root の比率復元（2026-09-20）

利用者は Collection を開き直すたび Auto 比率が 1:1 に戻ると報告し、再起動後も保持する
非同期キャッシュを希望した。現行の root install は `current_folder=None` にしてから
`reset_and_seed_auto_aspect` を呼ぶため、path 専用の `auto_aspect_cache_target_path` は
`None` を返す。既存のフォルダ・ZIP/PDF・ブックマーク用 path key を Collection ID の
代用品にしない。以下は §4.6 / §12 の既存機能に Collection root だけを追加する設計である。

- 対象を `Path(path)` / `CollectionRoot(collection_id)` の局所 typed target として扱う。
  root の保存だけは、現在の surface / session ID、`Root` 位置、`Ready`、installed items
  generation、accepted revision と prepared revision / entry 数が一致する場合に限る。
  初回空 install、`Failed`、`Deleted`、PhysicalSource 子、別 viewer context、Remote の
  read-only 経路は Collection 保存対象にしない。通常 path target の規則は変えない。
- `auto_aspect_cache.db` には UUID key 専用 table を追加し、既存 `folder_key` table と
  path 正規化規則を変更しない。値は `aspect` / `sample_count` / `eligible_total` /
  `updated_at` の既存形式と同じ。Collection ID は UUID raw/canonical 表現から決定し、
  rename、order 変更、再起動で同じ key を使う。collection DB に cache 値を書かない。
- App が process 全体の Collection cache owner（UUID→確定値の小さな map と順序付き
  disk writer client）を持つ。`AutoAspectState` と samples は従来どおり viewer context ごと。
  同一プロセスの reopen は map を空 install 時点で即復元する。初回起動で map に無い ID は
  現行の空 install で item が 0 件かつ Auto ラベルが「自動」なので、別 Collection の比率を
  流用しない。既存の Collection prepare worker が cache actor の `Get(collection_id)` へ
  問い合わせ、応答を prepared install payload に載せる。actor が read / write / clear / prune
  を単一 queue で処理するため、clear より後の Get は古い DB 行を読めない。accepted ID /
  generation / revision の結果だけ、実 rows
  install の `reset_and_seed_auto_aspect` より前に採用する。Get が予算内に成功した場合、
  最初の実 item 描画は復元比率から始まる。起動時全件ロードと UI thread SQLite read は追加しない。
  復元は optional cache なので prepare は Get を無期限に待たない。例えば 100 ms の
  cache 専用予算で小刻みに cancel を確認し、期限・actor停止・DB error なら cache miss として
  現行の Auto 判定を続ける。期限後の遅着応答は破棄する。これは optional cache 取得の
  latency 上限であり、Collection snapshot / classify の再試行や表示内容の変更ではない。
- 確定した結果は process map へ直ちに反映し、専用の単一 writer channel へ送る。
  writer が別接続で upsert を順序通り処理し、App 終了では既存の DB writer と同じく
  queued writes を drain する。worker 失敗は cache miss として扱い、folder/Collection の
  item・order install を失敗にしない。通常の UI update / open / install には DB 操作や
  join を追加しない。終了時の drain は既存 writer と同じ lifecycle として検証する。
  UI で確定後に map を更新してから `Upsert` を enqueue するため、同一プロセスの再openは
  disk への未反映より新しい map 値を優先する。これより前に開始した Get の遅着も
  install 時の map 優先で上書きできない。write 失敗は記録し、次回起動で disk に残った
  最後の確定値から復元する。
- cache manager の Stats / DeleteOld / DeleteAll は専用 table を合算する。
  Collection の clear / age-prune command を管理操作の admission 時点で writer queue に
  入れ、それ以前の upsert の後、以後の upsert の前に並べる。管理 worker が返答を待ち、
  既存 folder table 操作と件数を合算する。既存 `AutoAspectCacheDb` の folder 用
  `count` / `clear_all` / `delete_older_than_days` は UUID table に触れず、Collection
  table の read / write / cleanup はすべてこの actor owner だけが実行する。
  clear command の enqueue または SQLite 実行に失敗した場合は manager に成功と表示せず、
  folder table の操作が済んでいても部分失敗を報告する。enqueue 失敗なら map / epoch を
  変えず、SQLite 失敗なら旧 DB 行が後続 Get で再び見える可能性を失敗結果として伝える。
  enqueue 成功時には App map を失効させ、prepare 中の
  Get 結果には cache epoch を添えて失効後の遅着採用を拒否する。clear admission の直後に
  始まる Get も actor queue では clear の後ろへ並び、処理前の DB 行を新 epoch として
  採用しない。個別 folder 削除は Collection ID に触れない。Collection の authoritative
  catalog 採用で旧一覧から消えた UUID と、Delete 成功応答の exact UUID は、同じ送信 lock 内で
  process-lifetime の retired 集合へ入れて `Forget` を enqueue する。先行 Get / Upsert の後ろへ
  FIFO で並ぶため、削除後の遅い lookup / record は map に戻らず、対象 UUID の disk row も削除する。
  UUID は再利用しない契約なので retired 集合は session 中保持し、別 UUID の値は維持する。
  これは非同期 actor write であり UI thread から SQLite を呼ばない。age-prune は期限整理として残す。
  cache manager の合算数は「件」と表示する。
- Collection root の sample 可能母数は `CollectionPlaceholder` と、固定音楽アイコンで
  thumbnail sample を出さない `Audio` を除外する同一純述語から prepare worker が一度だけ
  immutable scalar を作る。install 途中の seed はこの新しい scalar を明示的に受け取り、公開後は
  exact Collection ID / revision / items generation / item 件数が一致する root だけ O(1) で読む。
  不一致は 0 とし、通常 folder / PhysicalSource 子は従来どおり `items.len()` を使う。cache の
  前回 sample gate は現在の sample 可能母数で clip し、到達不能な待機を作らない。

実装では `CollectionAutoAspectCache` が App 全体の UUID メモリ値を持ち、
`CollectionAutoAspectDb` だけが専用 table に触れる。短い送信ロックで Get と
maintenance admission / epoch 更新を直列化し、DB 待ちを UI に持ち込まない。
prepare worker の Get は最大 100 ms、取消・期限切れ・DB 不調は cache miss とする。
実 rows の accepted install 前に lookup の epoch を照合して復元し、同一プロセスの
再訪はメモリ値を優先する。保存は root の exact Ready ID / generation / revision と
item 件数が一致したときだけ行う。削除済み UUID は catalog / Delete 応答で retired にし、
`Forget` と遅着拒否を同じ送信 mutex で直列化する。管理操作は Collection actor 応答と従来の
folder table worker の結果を合算する。UUID 側が失敗しても従来の folder / catalog /
tile 処理を続け、合算件数は不明、全件削除は部分失敗として明示する。個別 folder
削除では UUID は件数照会だけなので、actor の不調で folder 削除を妨げない。

focused 回帰は UUID の再起動相当 roundtrip、folder table 非干渉、
clear/Get epoch 順序、期限・取消、root 初回実 rows 復元、Audio / Placeholder の母数除外、
管理操作失敗を対象にする。検証結果と build / GUI 状態は
`collection-implementation-plan.md` §23.2 / §23.3 へ記録する。
