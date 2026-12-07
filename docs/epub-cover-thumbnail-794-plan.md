# 未変換の EPUB から表紙サムネイルを作る (§1.794) 設計

- 状態: **実装済み (独立実装レビュー第 5 回で ACCEPT、関連テスト成功、master 未取り込み)**。第 3 版の設計を実装。独立設計レビュー第 3 回で ACCEPT。設計担当の共有 runner で HEAD `df7b6fe10` の関連 lib 1,365 件と epub-pdf-worker 96 件 (worker は `cc278ed59` で実行、以後 worker の変更なし) が成功。実機確認 (各種 EPUB での表示) は未実施。収録版は利用者が決める。
- 正本のバックログ: [next-release-backlog.md §1.794](next-release-backlog.md)。
- 前提の設計: [EPUB → PDF 組み込み設計](epub-pdf-integration-plan.md) (以下「組み込み設計」)。
- 行番号は master `2a97505b3` のもの。

## 1. 目的と範囲

5ch の要望 (新スレ >>7・>>10): PDF へ変換する前でも、一覧で EPUB の本を表紙で見分けたい。

利用者の決定 (2026-12-05 夜、統括経由): 「EPUBに関しては、PDF変換したらPDF変換後の1ページ目で、画像を出すのはPDF変換していないものの内容をざっくり把握する用途ということで良いと考えています。PDF変換しないと手動指定もできないので、固定されたサムネイルがなく、自動でサムネイルを選ぶ場合に限り、内部の画像を使う形で良さそうです。」
→ 変換済みは今のまま PDF の 1 ページ目。抽出画像は「未変換で、効いている固定 (手動の代表) が無く、自動で選ぶ場合」だけ。
用途は中身をざっくり把握することなので、表紙の選び方は凝りすぎない (§4.2)。手動指定の例外は §4.7。

| やる | やらない |
| --- | --- |
| 未変換の EPUB の本のタイル (一覧の 1 冊) に、EPUB 内の表紙画像 1 枚を出す | 本文を直接読む仕組み (閲覧は今までどおり PDF 経由) |
| 表紙が決まらない本は今と同じアイコン + 「EPUB」バッジ | EPUB の最初の 4 ページを並べる表示 |
| 「表紙なし」の結果も保存し、一覧のたびに探し直さない | フォルダの代表サムネイルに抽出画像を使うこと (§4.8、後続の候補) |
| mIV Remote の EPUB の表紙も同じ規則で出す | 変換済みの本の表示の変更 (今までどおり PDF の先頭ページ) |
| | 既存の一括 PDF 変換・保存変換の変更 |

## 2. 今の作り (コードで確かめた事実)

- 一覧では `.epub` は `GridItem::PdfFile(x.epub)` (組み込み設計 §4.1)。タイルの要求は `pdf_page: Some(0)`・
  `PdfStampPolicy::ResolveInWorker` (`src/app.rs:109321-109350`、`pdf_stamp_policy_for_path` `:108578`)。
- サムネイル worker は `prepare_load_request_stamp` (`src/thumb_loader.rs:1124-1150`) で
  `pdf_loader::resolve_read_target` を呼ぶ。未変換 (`PdfReadError::NotConverted`) でも、それ以外の解決失敗でも
  `Err(())` になり、ピンの代替要求 (`epub_pin_fallback`) があればそれへ、無ければ `send_thumb_failed` へ進む
  (`:4038-4078`)。結果は一覧でアイコン表示、失敗件数には数えない
  (テスト `unconverted_epub_tile_uses_icon_fallback_without_recording_failure`、`:15009`)。
- 変換済みなら、変換世代のスタンプ `(世代 ID, 世代 PDF のサイズ)` で親フォルダのカタログの `pdfthumb:` 行を引き、
  PDF の先頭ページを描く (組み込み設計 §3.4)。
- 変換 worker (`crates/epub-pdf-worker`、`mimageviewer-epub-pdf.exe`) には `inspect <in.epub>` があり、
  本体は `epub_convert::inspect_at` (`src/epub_convert.rs:363-456`) で Job Object 付きの子プロセスとして起動し、
  標準出力の JSON (上限 32 MiB) を受け取る。時間切れ・取消では Job ごと終了する。
- `package::inspect_bytes` (`crates/epub-pdf-worker/src/package.rs:503-721`) は
  ZIP の全エントリ名のパス安全検査、DRM 判定 (`rights.xml`・LCP・`encryption.xml`)、OPF の manifest・spine の解析、
  spine 各項目の `direct_image` (ページが画像 1 枚だけのときのその画像、`xhtml_info` `:427-486`) を出す。
  ただし **EPUB 全体をメモリへ読み** (`inspect_file` `:723`)、**spine の全項目を読む**。
  manifest の `properties` (EPUB3 の `cover-image`) は保持しているが、EPUB2 の `<meta name="cover">` と
  `<guide>` は読んでいない。
- 手本になる既存の仕組み: 音声 (mp3) の埋め込みジャケット画像 (`src/audio_thumbnail.rs`)。
  - 親フォルダのカタログ DB に、鍵 `audioart:<親フォルダのハッシュ>:v1:<ファイル名の小文字>` で WebP 行を保存し、
    「画像なし」は別表 `audio_art_absence` に同じ鍵と元ファイルの (mtime 秒, サイズ) で保存する
    (`src/catalog.rs:917-1120`)。
  - 一般のカタログ処理 (`load_all`・`delete_missing`・寸法の読み出し等) は `audioart:` で始まる行を除外する
    (`catalog.rs:1674,1741,1792,2438`)。フォルダを開いたときの完全な在庫で古い行を消す
    (`prune_audio_art_scope` `:1122-1166`、在庫は `folder_scan.rs:1802-1842` で mp3 だけを集める)。
    鍵の版の部分 (`v1`) は prune では読み飛ばされる (`split_once(':')` の後をファイル名として扱う)。
  - サムネイル worker では `LoadRequestSource::AudioThumbnail` で分岐し (`thumb_loader.rs:3813-3878`)、
    Remote も同じ生成器を直接呼ぶ (`src/remote_ipc/thumbnail.rs:858`)。
- ピンの代替要求 `epub_pin_fallback` を作るのは、EPUB のページを代表にした**フォルダ**のピンと、表示種類で隠れた
  書庫内ピンだけ (`app.rs:110195-110201`)。**EPUB の本自身 (`PdfFile`) のピンには代替要求が無く**、未変換ならアイコンになる。
- ピン無しの `PdfFile` のタイル要求には編集プレビューの鍵が無い (`app.rs:109328`、`edit_source.rs:362` で `PdfFile` は `None`)。
  今の変換済みの本のタイルは、ページ 0 の編集 (補正・隠蔽加工など) を描かず生の先頭ページを出している。
- 画像のデコード: ZIP 内画像の一般経路 (`image_decode::decode`) は明示のメモリ予算を持たず WIC・Susie へ代わり得る
  (`image_decode.rs:126,294`)。音声のジャケット画像は `decode_picture_checked` (`audio_thumbnail.rs:339-`) で、
  `image` crate の `max_alloc`・4,000 万画素・JPEG の割当前検査の上限付きでデコードする。対応形式は **JPEG と PNG だけ**
  (`audio_thumbnail.rs:367-369`。それ以外は `Ok(None)`)。
- 子プロセスの待ち: 既存の `WorkerChild::wait(cancel, timeout)` は、待ち時間が満了すると **Job を終了して `Timeout` を返す**
  (`epub_convert.rs:1167-1195`)。取消は `CancelToken` の event だけを見る。満了しても子を残す待ち方は今の trait (`:318-322`) に無い。
- サムネイルの origin: `UpgradeableCache` と `SourceGenerated` は余暇の画質上げで再要求され得る (`app.rs:61786` 付近)。
  `FinalCache` は再要求されない (`thumb_loader.rs:798`)。
- サムネイルキャッシュの削除後に「画像なし / 失敗」の終端を再要求できる状態へ戻す処理は `GridItem::Audio` 専用
  (`viewer_context_registry.rs:1390` の `reset_audio_art_terminal_rows`)。
- mIV Remote の Web はサムネイルの成功応答に `Cache-Control: private, max-age=60` を付ける (`crates/remote-web/src/http.rs:3644`)。
- 元 EPUB の状態は `epub_cache::source_state` で FILETIME (100 ns) 精度の時刻とサイズを取れる (`epub_cache.rs:16-40`)。
- フォルダの代表の自動選択は、子の EPUB について `pdf_derived_stamp` が取れない (未変換) と候補から外す
  (`thumb_loader.rs:6603-6612`)。
- mIV Remote の本の表紙は本体のページ 0 を要求し、未変換なら固定文言のエラー
  `EPUB_NOT_CONVERTED_MESSAGE` を返して Web が EPUB の仮表示を出す (`src/remote_ipc/container.rs:40,4893-4899,10330`)。
- MCP の `get_thumbnail` は PDF / EPUB の本そのものを対象にしていない (Unsupported、`src/agent_ipc/thumbnail.rs`)。
  本棚 (製本) は画像のフォルダで、EPUB は入らない。どちらも今回の対象外。

## 3. 利用者から見た挙動

| 本の状態 | 一覧のタイル |
| --- | --- |
| 変換済み (変換世代が解決できる) | **今までどおり** PDF の先頭ページ (手動の代表・切り抜きも今までどおり) |
| 未変換で、表紙が決まる | 抽出した表紙画像 (EPUB バッジは今までどおり付く) |
| 未変換で、表紙が決まらない (候補なし・DRM・壊れた EPUB・画像が大きすぎる等) | 今と同じアイコン + EPUB バッジ |
| 元 EPUB を書き換えた (日時かサイズが変わった) | 次に一覧へ出たときに抽出し直す |

- 初めて一覧に出た未変換の本は、背景で抽出が終わるまで今と同じ待ち表示 → 表紙に切り替わる。2 回目以降は
  カタログから即座に出る (抽出 worker を起動しない)。
- 本を変換すると、次にタイルを読み込んだとき PDF の先頭ページに替わる。多くの本で同じ絵だが、余白や
  リフロー組版の違いで見た目が変わることがある (§4.6)。変換結果を管理画面で削除すると、一覧を開き直すか次回起動で抽出画像へ戻る (読み込み済みのタイルは削除時に読み直さない。その場で戻すのは v5.15.0 候補、2026-12-06 サブ PC2 確認)。

## 4. 設計

### 4.1 抽出をどこで行うか: 変換 worker の新モード (採用)

| 観点 | A: 変換 worker に `cover` モードを足す (採用) | B: 本体プロセス内で読む |
| --- | --- | --- |
| EPUB の解釈の持ち主 | OPF・spine・パス安全・DRM 判定・`direct_image` は worker の `package.rs` だけにある。表紙の規則も同じ所に置ける | 本体へ解析を写すと規則が 2 か所になる。共有 crate へ切り出すと出荷済みの変換器の構成を変える |
| 依存 | 追加なし | worker crate を本体の依存にすると webview2-com 等が本体のビルドに入る |
| 信頼できない入力 | ZIP・XML の解析と上限超過の暴走を子プロセスに閉じ込め、時間切れで Job ごと終了できる | 本体は既に ZIP・画像・mp3 を自前で読んでいるので危険度は同程度。ただし上限の作り込みは本体側に要る |
| 起動の費用 | 抽出のたびに子プロセス 1 本 (未計測、数十 ms の見込み)。結果はカタログに残るので本ごとに初回だけ | 起動費用なし |

採用理由: **EPUB の解釈を 1 か所 (worker) に保つ**ことを優先した。起動の費用は本 1 冊につき初回だけで、
2 回目以降はカタログ参照だけになる (§4.5)。画像の**デコードは本体**で、音声のジャケット画像と同じ上限付きの
デコード関数で行う (§4.4。worker は選んだメンバーのバイト列を返すだけで、デコーダを 2 か所に持たない)。

起動の費用は perf ログで計る (§4.9)。300 冊程度の初回表示が実用に耐えないと分かった場合の次の手は、
1 プロセスで複数冊を処理するまとめモードだが、**今回は作らない** (計測の前に仕組みを増やさない)。

### 4.2 表紙の 1 枚の選び方

worker の新関数 `package::select_cover(file)` が、次の順に**最初に受け入れ条件を満たした候補**を採る。
ある段の候補が条件を満たさなければ (メンバーが無い・SVG・小さすぎる等)、次の段へ進む。

| 段 | 候補 | 受け入れ条件 |
| --- | --- | --- |
| 1 | EPUB3: manifest の `properties` に `cover-image` を含む item | ローカルのメンバー、**中身が JPEG か PNG** (先頭のバイトで判定し、`media-type` は信じない)、両辺 ≥ 64 px |
| 2 | EPUB2: `<meta name="cover" content="X">` の X と `id` が一致する manifest item (一致しなければ `href` か正規化パスが X と一致する item) | 段 1 と同じ |
| 3 | spine の**先頭 1 項目** (`linear` の値は問わない。表紙ページは `linear="no"` のことがある)。画像の項目ならそれ、XHTML なら既存の `xhtml_info` の「画像 1 枚だけのページ」の画像 | 段 1 に加え、両辺 ≥ 200 px かつ 長辺 / 短辺 ≤ 2.5 |

- 用途は「未変換の本の中身をざっくり把握する」こと (§1 の利用者の決定) なので、規則は凝りすぎない。
  EPUB2 の `<guide>` と EPUB3 の landmarks (`epub:type="cover"`) は読まない。`cover-image` は任意の指定なので段 1 で
  決まらない本もあるが、その多くは段 2 か段 3 で拾える見込み (未検証。利用者の手持ちの本での確認は §8)。
- **装飾画像との区別**: 段 3 はページに画像が 1 枚だけで本文・他の要素が無い場合に限る (既存の `xhtml_info` の
  `images == 1 && !other`)。飾り罫や出版社ロゴのような小さい・極端に横長の画像は寸法の条件で外す。
  ZIP 内で最初に見つかった画像を採ることはしない。spine を先頭より奥へは探さない (本文中の挿絵を表紙にしない)。
- **形式は JPEG と PNG だけ**: 本体の上限付きデコーダ (§4.4) が JPEG と PNG しか扱わないので、worker の受け入れ条件で
  同じ形式に絞る。GIF・WebP・AVIF・SVG などの候補は条件外として次の段へ進む (本体で拒否して「表紙なし」を保存し、
  下の段の表示できる候補を逃す、という形を作らない)。デコーダの対応を広げるのは今回の範囲外。
  SVG の表紙 (`image/svg+xml`) は本体にラスタライザが無いことからも候補にしない。SVG ページの中の
  `<image>` を採るのは既存の `direct_image` と同じ扱い (SVG ページそのものは `direct_image` を持たない、`package.rs:669-673`)。
- 寸法はヘッダだけで読む (既存の `image_size` の JPEG・PNG の分。`image_size` 自体の対応形式は変換用にそのまま残す)。
- 段の数値 (64 px・200 px・2.5) は worker の定数にし、テストで固定する。値を変えたら §4.5 の鍵の版を上げる。

### 4.3 worker の `cover` モード (CLI の契約)

```
mimageviewer-epub-pdf cover <in.epub>
```

- 入力は元 EPUB のパスを直接読む (`inspect` と同じ。読み取り専用で開き、作業フォルダへの複写はしない)。
  WebView2 は起動しない。ネットワーク・外部参照は読まない (外部 href は既存の `is_external_href` で候補外)。
- **ファイル全体をメモリへ読まない**。`ZipArchive::new(File)` で中央ディレクトリから読む。展開するのは
  container.xml・`encryption.xml` (あれば)・OPF・spine 先頭の XHTML (段 3 で必要なときだけ、最大 1 つ)・
  画像の候補 (段 1〜3 の各 1 つ、最大 3 つ。条件外なら次の候補へ) だけ。
  `inspect_bytes` の OPF 解析部分を共有関数へ切り出し、`inspect` と `cover` が同じ解析を使う
  (meta cover の読み取りを足す。`inspect` の結果は変えない)。spine の全項目は読まない。
- **展開はすべて上限付きの読み取り関数** (展開後のバイト数を `take(上限 + 1)` で数え、超えたら打ち切る) を通す。
  既存の `maybe_member` / `read_member` (上限なしの `read_to_end`) は `cover` では使わない。
  上限 (超えたら「候補なし」の理由付き): ZIP の一意名の件数 200,000、container.xml・`encryption.xml` は各 1 MiB、
  OPF・XHTML は各 4 MiB、画像の候補は各 16 MiB。寸法はヘッダから読み、§4.2 の条件で判定する。
  ZIP の中央ディレクトリの解析は zip crate に任せ、宣言件数の事前検査はしない。
  解析の資源は cover モードの Job のプロセスごとのメモリ上限 (512 MiB) と 10 秒の期限で抑える。
  重複名は `zip.len()` では 1 件となる。一意名の件数を `MAX_ENTRIES` で抑え、解析後の名前ごとの処理を制限する。
- DRM: `rights.xml`・`license.lcpl` は**名前の有無だけ**を見る (中身を読まない)。`encryption.xml` は上限付きで読み、
  DRM アルゴリズムの有無に加えて**暗号化されたメンバーのパスの一覧**を返す関数にする (既存の `encryption_is_drm` は
  真偽値しか返さないので、判定の規則を共有したまま一覧も返す形へ切り出す)。DRM に当たれば候補なし (理由 `drm`)。
  DRM の本は変換もしないので、表紙だけ出す扱いにしない。フォント難読化 (`idpf.org/2008/embedding` 等) は従来どおり許すが、
  画像の候補が暗号化メンバーの一覧に入っていれば、その候補は採らない (次の段へ)。
- パス安全: 全エントリ名の `safe_path` / `safe_directory_path` 検査と、href の解決 (`resolve`) は `inspect` と同じ関数を使う。
- 標準出力: JSON 1 個。
  - 見つかった: `{"status":"found","rule":"cover_image|meta_cover|first_page","member":"OPS/cover.jpg","media_type":"image/jpeg","width":1200,"height":1700,"bytes_base64":"..."}`
  - 見つからない: `{"status":"none","reason":"no_candidate|drm|invalid|too_large|too_many_entries"}`
  - base64 にするのは一時ファイルと後始末を作らないため (16 MiB → 約 21.4 MiB で、既存の受信上限 32 MiB に収まる)。
- 終了コード: 上の 2 つはどちらも 0 (本の性質として確定した結果)。それ以外 (パニック・想定外の入出力エラー) は既存の
  非 0 の扱い。本体は 0 以外・JSON 不正を「抽出の失敗」とし、保存しない (§4.5)。

### 4.4 本体側の組み込み

#### 生成器 `epub_cover_thumbnail` (新モジュール、`audio_thumbnail` と同型)

`src/epub_cover_thumbnail.rs::generate_with_options(path, options, policy, admission, display_px, should_cancel)
-> Result<Option<Pixels>, Error>`。worker スレッドだけから呼ぶ。

1. 元 EPUB を stat し、`epub_cache::source_state` で (FILETIME の時刻, サイズ) を取る (§4.5)。
2. `policy.allows_cache()` ならカタログを引く: 画像行 → デコードして返す / 「表紙なし」行 → `Ok(None)` / 無し → 次へ。
3. `policy.allows_source()` でなければキャッシュ miss として返す (今の CacheOnly と同じ)。
4. プロセス共有の I/O 許可を取る (§4.9) → 取消 (一覧の取消フラグと表示範囲) を確かめる →
   `epub_convert::extract_cover_at(path, should_cancel, timeout)` で worker の `cover` モードを起動
   (`inspect_at` と同じ起動・Job・環境変数の除去・受信上限。時間切れは 10 秒)。
5. `found` → base64 のバイト列を**上限付きのデコード**で画素にする。音声の `decode_picture_checked`
   (`image` crate の `max_alloc` = `DECODE_BUDGET`、4,000 万画素、JPEG の割当前検査) を音声と EPUB の共通関数へ移して使う。
   WIC・Susie などの上限の無いデコーダへは代えない。worker が JPEG・PNG に絞っているので非対応形式は通常来ないが、
   デコードの失敗・上限超過・非対応形式は「表紙なし」として保存する
   (同じバイト列なら同じ結果)。→ 縮小 → WebP 化して保存 → 表示用の画素を返す。
   `none` → 「表紙なし」を保存して `Ok(None)`。
6. 保存と返却の直前に元 EPUB の `source_state` を取り直し、1. と違えば保存も表示もせず失敗にする
   (音声と同じ「生成中に元が変わった」)。

#### サムネイル worker への組み込み

- **未変換を型で区別する**: `prepare_load_request_stamp` の `Err(())` を、`NotConverted` とそれ以外に分ける。
  `NotConverted` 以外 (EPUB の利用不可・ロック失敗など) は今までどおり。
- **タイル要求の印**: UI は `GridItem::PdfFile` の `.epub` のタイル要求に「未変換なら表紙を抽出する」型付きの印を付ける
  (パスの拡張子だけで決める。UI スレッドで I/O をしない)。本の中のページの要求 (`PdfPage`) には付けない
  (未変換の本は開けないので、ページの要求は今までどおりアイコン)。
- ピンの付いた本のタイル (§4.7 の例外 B): 本自身のピン (本の中の特定ページ) は変換済みでないと解決できない。
  今は EPUB の `PdfFile` のピンに代替要求が無く (§2)、未変換ならアイコンになる。**`apply_folder_thumb_pin` で、
  コンテナが EPUB の `PdfFile` のときも、印の付いたピン無しのタイル要求を `epub_pin_fallback` に入れる**
  (`app.rs:110195` の条件に足す)。ピンが解決できない (未変換) ときだけ代替要求へ進み、抽出画像になる。
  変換済みならピンが今までどおり効く。**ピンの記録・切り抜きの記録は変えない**。
  `ContainerKindForPin::PdfFile` の代替要求は、生成時に `cover_scope = None` とする。
  抽出画像は回転不可なので、自動 page 0 の回転範囲を本自身の正確なピンの範囲へ union しない。
  種類は `PinFallback::EpubBookCover` に保持する。固定ページの解決で `NotConverted` を得たら、
  代替要求を `process_epub_cover_request` の抽出処理へ直接渡す。通常の `process_load_request` へ
  再投入せず、PDF の変換状態を解決し直さない。途中で変換結果が公開されても抽出画像 / 表紙なしで完了する。
  フォルダのピン (コンテナがフォルダ) の代替要求はフォルダの自動の代表の要求で、印を持たない (例外 A は今のまま)。
  `ContainerKindForPin::Folder` の代替要求は回転可能な画像を含み得るため、既存の `cover_scope` と再帰 union を維持する。
  Folder / 除外された書庫内ピンの代替は `PinFallback::Automatic` とし、従来どおり通常の worker へ再投入する。
- worker は印のある要求で `NotConverted` のとき、生成器へ進む。結果は:
  - 画像 → `ThumbMsgPayload::Pixels`。`cover: CoverIdentity::Unrotatable` (回転・切り抜きの対象外、§4.7)、
    `auto_material: NotAutomatic`、`source_dims` は表紙画像の寸法。
    **origin はカタログ hit でも新規抽出でも `FinalCache`** (余暇の画質上げで再要求されない。§2)。
    画質上げは抽出 worker の起動を伴うので、EPUB の表紙では行わない。保存済みの解像度が表示に足りない
    大きなタイルでは少し粗く見え得るが、見分ける用途には足りるとして割り切る。
  - 表紙なし・失敗 → **今と同じ終端** (`send_thumb_failed` と同じ表示・失敗件数に数えない)。
  - 取消 → 既存の取消の終端。
- **PDF 系の行・メモリを汚さない**: 抽出画像を親フォルダの `pdfthumb:` 行 (変換世代のスタンプの行) や
  `parent_row` の書き戻し、`cache_map` の `pdfthumb:` 鍵へ書かない。抽出画像の保存先は §4.5 の行だけ。
- 「保存済みの有効な結果がある本は、通常の表示要求でも余暇の後でも worker を起動しない」ことをテストで固定する (E3)。
- **サムネイルキャッシュの削除後**: 表示中の一覧で「表紙なし」になっているタイルは、その一覧を開き直したときに
  抽出し直す (音声の `reset_audio_art_terminal_rows` に相当する EPUB 用の解除は作らない)。キャッシュの削除は保守の操作で、
  開き直しで済むため (設計の簡素化)。表示済みの表紙はそのまま残る。

### 4.5 キャッシュの鍵と世代

- **保存先は音声のジャケット画像の仕組みを流用する**: 親フォルダのカタログ DB、鍵の接頭辞
  `audioart:<親フォルダのハッシュ>:` (ディスク上の綴りは出荷済みなので変えない)、画像は `thumbnails` 表、
  「表紙なし」は `audio_art_absence` 表。鍵は `audioart:<hash>:epub1:<ファイル名の小文字>`。
  - 拡張子までがファイル名に入るので、mp3 の行 (`…:v1:song.mp3`) と衝突しない。
  - 一般のカタログ処理からの除外 (`audioart:` で始まる行)、フォルダ単位の削除、在庫による古い行の掃除、
    サムネイルキャッシュの削除が、そのまま EPUB の行にも効く。新しい表・接頭辞を作ると除外の箇所
    (少なくとも 6 か所) を全部直す必要があり、漏れが出やすい。
  - 鍵の組み立ては種類の列挙 (例 `EmbeddedArtKind::{Mp3V1, EpubCoverV1}`) に集約し、`lookup` / `save` の
    鍵の検査 (今は `{prefix}v1:` 固定) をその列挙の綴りの許可に替える。型名を音声専用から中立な名前へ
    改めるかは実装時に決める (ディスクの綴りは変えない)。
  - **在庫に EPUB を含める**: `folder_scan.rs` の在庫は今 mp3 だけを集めるので、そのままだと EPUB の行が
    フォルダを開くたびに消える。`.epub` も在庫へ入れる (在庫の名前を音声専用から改める)。
- **世代 (鮮度)**: 元 EPUB の (FILETIME の時刻 = 100 ns 単位, サイズ)。`epub_cache::source_state` の値を、`epub1` 行の
  既存の整数列 `mtime`・`file_size` に入れる (この鍵の行に限り `mtime` 列の意味が FILETIME になる。組み込み設計 §3.4 で
  EPUB の行の `mtime` 列を世代 ID に使ったのと同じ考え方。参照は完全一致の比較だけで、他の処理はこの列を解釈しない)。
  秒単位にしないのは、同じ秒・同じサイズの書き換えを見逃さないため。変換状態には依存しない (抽出画像は元 EPUB だけから決まる)。
  - 元 EPUB の更新 → スタンプ不一致で次の表示時に抽出し直し、行を置き換える。
  - 変換・変換結果の削除 → 抽出行には触らない。どちらを出すかは表示時の解決で決まる (§4.6)。
  - 抽出の規則 (§4.2 の段・数値、§4.3 の上限) を変えたら鍵の版 (`epub1` → `epub2`) を上げる。旧版の行は在庫の
    掃除で消えず残るが、鍵が違うので参照されない (フォルダ単位の削除・キャッシュ削除で消える。量は 1 冊 1 行)。
- **保存するもの / しないもの**:
  - 保存: 画像、`none` のすべての理由、本体でのデコード失敗 (どれも同じ元ファイルなら同じ結果になる)。
  - 保存しない: worker の起動失敗・非 0 終了・時間切れ・取消・JSON 不正・生成中の元ファイル変更。
    次に一覧へ出たときにもう一度試す。時間切れが毎回続く本は、そのたびに最大 10 秒、サムネイルの I/O worker を
    1 本使う (まれなので割り切る、ログに出す)。
- 保存の可否は音声と同じく既存の `CacheDecision::should_cache` に従う (キャッシュ無効の設定では保存しない)。

### 4.6 変換済み PDF との優先順と見え方の変化

- **変換世代が解決できれば PDF の先頭ページ、できなければ抽出画像**。今の変換済みの挙動を変えないため、
  変換済みで抽出画像を優先する案は採らない (変換済みの本の手動代表・切り抜き・ページの編集との整合が今のまま保てる)。
- 実行中に固定済み (組み込み設計 I7) の本は、元 EPUB が変わっても PDF 側を出し続ける。これも今と同じ。
- 変換の直後: 表示中のタイルの画素は、既存の経路で読み直されるまでは抽出画像のまま。読み直しで PDF の先頭ページに替わる。
  変換の完了で一覧のタイルを強制的に読み直す処理は**足さない** (今の未変換 → 変換済みの切り替えと同じ時期に替わる)。
- 抽出画像と PDF の先頭ページは、多くの本で同じ絵になるが、固定レイアウトでの余白やリフロー組版
  (720×1024 相当の固定寸法、組み込み設計 D6) で見た目が変わることがある。マニュアルに「変換すると表紙のサムネイルが
  変換後の 1 ページ目に替わる」と書く。

### 4.7 手動の代表画像・切り抜き・回転・ページの編集との関係

- 「未変換の EPUB は手動指定できない」(利用者の認識) のコードでの確認:
  - 本の代表 (本の中の特定のページを表紙にする、鍵は本のパス) は本を開いて設定するので (`app.rs:49860-49892`)、
    変換済みでないと設定できない。**認識どおり**。
  - 例外 A: 普通のフォルダで未変換 EPUB のタイルに P キー / 📌 を使うと、その EPUB を**親フォルダの代表**に固定できる
    (`folder_thumb_pins::source_from_grid_item` の `PdfFile`、`app.rs:49906-49916`)。未変換の RAR には変換済みの確認がある
    (`try_set_folder_thumb_pin_with_guard` `:49974-49999`) が、EPUB には無い。今はフォルダのタイルが EPUB を描けず、
    `epub_pin_fallback` でフォルダの自動の代表へ戻る。**今回は変えない** (フォルダの代表は対象外、§4.8。抽出画像は使わない。
    2026-12-05 統括経由で確認済み)。
  - 例外 B: 変換済みのときに設定した本の代表が、変換結果の削除や元 EPUB の書き換えで未変換に戻ったあとも残る。
    今はアイコン。**ピンが効かない以上「自動で選ぶ場合」とみなし、抽出画像を出す** (§4.4 の代替要求経由)。ピンの記録は
    消さず、変換すれば元のピンが効く。**利用者が決定済み** (2026-12-05、統括経由で既定どおり「抽出画像を出す」)。
- 手動の代表 (ピン) と手動の切り抜きは変換後の PDF のページに対するもの。抽出画像には適用しない。
  記録は消さず、変換済みに戻れば元どおり効く。抽出画像の `CoverIdentity::Unrotatable` により、
  タイルの回転・表紙の切り抜きの対象にならない (音声のジャケット画像と同じ)。
- 表紙の自動切り抜き (`auto_cover_crop`) も抽出画像には適用しない (表示は抽出画像そのもの)。
- 未変換の EPUB のタイルで、表紙の切り抜き・代表の設定などのメニューが今どう振る舞うかは変えない
  (今は変換世代が無いと対象のページを作れない)。
- **ページ 0 の編集 (補正・消しゴム・隠蔽加工など)**: 抽出画像には適用しない。今の変換済みの本のピン無しのタイルも
  ページ 0 の編集を描かず生の先頭ページを出している (§2、`app.rs:109328`・`edit_source.rs:362`) ので、抽出画像を生のまま
  出しても今の変換済みと同じ水準になる。編集の有無を調べる判定は足さない。

### 4.8 波及先

| 場所 | 扱い |
| --- | --- |
| フォルダ一覧・検索結果の本・コレクション・閲覧履歴・タグ一覧・スマートフォルダ | どれも `GridItem::PdfFile` のタイル要求を同じ worker で処理するので、§4.4 の印で一様に効く。保存先は表示の画面に関係なく元 EPUB の親フォルダのカタログ (音声と同じ)。実装 PR で、EPUB のタイル要求を作る入口を全数表にする |
| mIV Remote | 本体の表紙要求で `NotConverted` のとき、同じ生成器を呼び WebP を返す。表紙なし・失敗は今と同じ未変換のエラー (Web の EPUB 仮表示)。応答の型は既存の `Success { webp_bytes }` なので IPC の版・Web 側は変えない。本の中のページの要求は今までどおり。Web は成功応答を最大 60 秒キャッシュする (§2) ので、変換や元 EPUB の書き換えの直後は最大 60 秒古い表紙が見え得る (今の変換済みの表紙と同じ扱い。割り切る) |
| フォルダの代表サムネイル (子の本の表紙を代表にする自動選択) | **今回は対象外**。未変換の子 EPUB は今までどおり候補から外す。代表の選定・証明・seed の仕組みが大きく、混ぜると確認範囲が広がるため。要望があれば後続で、子の `epub1` 行を代表の候補として読むだけの形を検討する |
| 詳細表示・ツールチップ | 画像を出さないので変更なし |
| 本棚 (製本)・MCP の `get_thumbnail` | EPUB の本を扱わないので変更なし |
| ドライブ一覧の間接ピン seed | ピンは変換済みのページ専用なので変更なし |

### 4.9 負荷と安全性

- ZIP の中央ディレクトリの解析は zip crate に任せ、宣言件数の事前検査はしない。
  `job_process::spawn_limited` の `JobLimits::process_memory` で cover の Job にだけ
  `JOB_OBJECT_LIMIT_PROCESS_MEMORY` と `ProcessMemoryLimit = 512 MiB` を設定してから、停止状態の子を割り当て・再開する。
  `WorkerSpec::process_memory_limit` は操作種別からこの上限を導出し、native / 偽 spawner で同じ値を検査する。
  inspect・convert と既存の `job_process::spawn` は上限なしのまま。解析の処理時間は既存の 10 秒の期限と取消で抑える。
  上限超過で子が異常終了した場合も既存の非 0 終了と同じ一時的な失敗としてログに出し、保存しない。新たな失敗種別は作らない。
  一意名の件数は `MAX_ENTRIES` (200,000) で抑える (§4.3)。
- UI スレッド: 印を付けるのはパスの拡張子の判定だけ。stat・DB・ZIP・プロセス起動・デコードはすべてサムネイル worker。
  [ui-responsiveness §4](ui-responsiveness.md#4-新機能追加時のチェックリスト) の項目は、新しい UI 側の I/O が無いことで満たす。
- 並行数: EPUB のタイル要求は通常のサムネイル worker で処理される (重い I/O の queue へ振られるのはフォルダ・ZIP だけ、
  `thumb_loader.rs:1290`)。通常の worker は並列度の設定から I/O worker を引いた本数あり、多いと 10 本を超えるので、
  そのままでは子プロセスが同時に多数起動し得る。そこで、**カタログ miss で worker を起動する区間とデコードは、
  音声のジャケット画像と同じプロセス共有の I/O 許可** (`content_identity_fallback_io_sem`、
  `GlobalIoSemaphore::process_shared(indexer_speed_profile.io_permits())`、`app.rs:21327`、音声は `:59276` 付近で取得) を
  `Normal` で取ってから行う。同時に動く抽出 worker は I/O 許可の数 (1・2・4) を超えない。新しい semaphore は足さない。
  許可を待つ間も取消を確かめる (`acquire_cancellable`)。カタログの参照と変換世代の解決は許可の外で行う (今と同じ)。
- 取消: 一覧の切り替え・スクロールは通常の操作なので、起動中の子プロセスも取り消す。
  - I/O 許可の待ちは一覧の取消フラグで `acquire_cancellable` する。許可を得た直後と起動の直前に、表示範囲
    (`thumbnail_request_in_current_keep`) と取消フラグを確かめ、範囲外なら許可を返して取消の終端にする。
  - 子プロセスの待ち: 既存の `wait` は満了で Job を終了するので (§2)、100 ms ごとに呼ぶ形には使えない。
    `WorkerChild` に**満了しても子を残す待ち** `wait_slice(&mut self, cancel, slice) -> SliceWait` (`Exited(code)` /
    `Cancelled` / `Elapsed`。`Cancelled` のときは今の `wait` と同じく Job を終了する) と、明示の `kill(&mut self)` を足す。
    `extract_cover_at` は `should_cancel` (取消フラグ + 表示範囲) を受け取り、`wait_slice(.., 100 ms)` が `Elapsed` を返すたびに
    `should_cancel` と全体の期限 (10 秒) を確かめ、取消なら `kill` して取消、期限切れなら `kill` して時間切れを返す。
    正常に処理中の子は 100 ms の区切りでは終了しない (表示範囲は event を持たないので、`inspect_at` の event 待ちだけでは足りない)。
  - 既存の `wait` (inspect・convert が使う) の動作は変えない。native 実装は `wait_slice` と共通の内部関数で書いてよいが、
    満了で Job を終了して `Timeout` を返す契約は今のまま。偽の spawner にも `wait_slice` と `kill` を実装する。
  - これで、取り消された抽出が I/O 許可と worker を最大 10 秒抱える状態を作らない。
- 計装: `epub_cover/extract` に起動〜終了の ms・結果 (`found` の段 / `none` の理由 / 失敗の種類)・画像のバイト数、
  `epub_cover/cache` に hit / absence / miss を記録する。初回表示の費用はサブ PC の perf ログで計る (§8)。
- 信頼できない入力: パス安全・外部参照の拒否・展開量の上限・DRM の扱いは §4.3。画像のデコードは §4.4 の上限付きの
  共通関数だけを使い、上限の無いデコーダへ代えない。

### 4.10 状態の組み合わせを減らした点

- 表示の優先順を「解決できれば PDF、できなければ抽出画像」の 1 つの判定にした。変換済みでも抽出画像を使う案や、
  変換の完了で一覧を作り直す処理を足さないことで、変換状態 × 抽出状態の組み合わせを持たない。
- 抽出画像の鮮度は元 EPUB のスタンプだけで決め、変換世代と結び付けない (変換・削除・固定の各状態遷移と独立)。
- 保存先を既存の音声の仕組みに相乗りさせ、新しい表・除外・掃除の経路を作らない。
- まとめモード、時間切れの再試行抑止、キャッシュ削除後の表示中タイルの解除は作らない (まれ、計測の前、または開き直しで済む)。
- 表紙の選び方を 3 段に絞った (guide・landmarks を読まない)。
- まれな失敗は割り切り (ログ + 次の一覧で再試行。カタログの不調は既存のキャッシュ通知 + 作り直し)。

### 4.11 永続データ (リリース済み / 未リリースの判断)

- サムネイルのカタログ DB と `audio_art_absence` 表はリリース済み。**スキーマは変えない** (既存の表に、新しい鍵の行を足すだけ)。
- 旧版 mIV が同じデータフォルダを使った場合: 旧版の lookup は `v1:` の鍵しか引かないので EPUB の行を読まない。
  旧版の在庫掃除 (mp3 だけの在庫) は EPUB の行を消し得るが、作り直せるキャッシュなので新版が次に抽出し直すだけ
  (移行は不要)。

## 5. 不変条件

- **E1** 変換世代が解決できる EPUB のタイルは、今と同じ要求・同じ鍵・同じ表示になる (抽出の経路に入らない)。
- **E2** 抽出画像は §4.5 の `epub1` 行にだけ保存し、`pdfthumb:` 行・親行の書き戻し・`cache_map` の PDF 鍵へ入らない。
- **E3** 同じ元 EPUB (FILETIME, サイズ) について有効な保存済みの結果 (画像または表紙なし) があれば、通常の表示要求でも
  余暇の後でも worker を起動しない (キャッシュ無効の設定・保存しない一時的な失敗の後は対象外)。
- **E4** 保存する結果は元 EPUB の内容だけで決まるもの (§4.5)。一時的な失敗は保存しない。
- **E5** UI スレッドで EPUB の stat・ZIP・DB・プロセス起動・デコードをしない。
- **E6** worker の `cover` モードは EPUB 全体をメモリへ読まず、外部へ要求せず、§4.3 の上限を超えて展開しない。
- **E7** 手動の代表・切り抜き・回転・ページの編集の記録を変えない。抽出画像にそれらを適用しない。

## 6. テスト計画

試験用 EPUB はテスト内で合成する (外部の EPUB は取得しない)。

- worker (`crates/epub-pdf-worker`):
  - `select_cover`: 段 1〜3 のそれぞれで採られる、上の段が条件外 (SVG・GIF・WebP・AVIF・宣言は PNG で中身が WebP・
    メンバー欠落・外部 href・小さい・暗号化メンバー) なら
    次の段へ進む、meta cover が href を指す場合、spine 先頭の `linear="no"`、本文付きページ・2 枚画像のページは段 3 で採らない、
    小さいロゴ・横長の飾りを外す、宣言は WebP で中身が正常な PNG なら採る (中身を優先)、spine の 2 項目目以降の画像を採らない、候補なし。
  - 上限: 一意名の件数と重複名の扱い・container.xml / `encryption.xml` / OPF / XHTML の大きさ (宣言サイズを偽った ZIP を含む)・画像 16 MiB 超・
    DRM (rights.xml・LCP は中身を読まずに判定、`encryption.xml` の DRM アルゴリズム)・パスの不正。
  - `encryption.xml` の解析: DRM 判定が既存の `encryption_is_drm` と同じ結果になること、暗号化メンバーの一覧を返すこと。
  - ファイル全体を読まないこと (大きなダミーのエントリを含む EPUB で、読む量が選んだメンバー分に収まる。読み取り量を数える `Read` の包みで確かめる)。
  - `cover` サブコマンドの JSON・終了コード (既存の `tests/progress_cli.rs` と同じ形の CLI テスト)。
  - 既存の `inspect` の結果が変わらないこと (OPF 解析の切り出しの回帰。既存テスト群)。
- 本体:
  - `epub_convert::extract_cover_at`: 偽の spawner で found / none / 非 0 / JSON 不正 / 時間切れ / 受信上限、
    待ちの途中で `should_cancel` が真になったら Job を終了して取消を返す (表示範囲外への移動を含む)、
    **100 ms を超えて動いてから正常に終わる子が終了されず `found` を返す**、全体の期限で `kill` して時間切れを返す。
    既存の `wait` が満了で Job を終了して `Timeout` を返すこと、`inspect_at`・変換の待ちの結果が変わらないこと (既存テスト群)。
    偽 spawner で cover の起動 spec だけに 512 MiB のメモリ上限が付き、inspect / convert は上限なしであること。
    native_test_args による上限を超える確保の非 0 終了が既存の一時的失敗となること。
  - `job_process`: 上限付き起動の Job 情報にプロセスメモリ上限と kill-on-close が設定されること、既存 spawn はメモリ上限なしのままであること。
  - `epub_cover_thumbnail`: カタログ hit・表紙なし hit・miss で抽出・保存、スタンプ不一致で再抽出 (同じ秒・同じサイズでも
    FILETIME が違えば再抽出)、生成中の元変更で保存しない、一時的な失敗を保存しない、`CacheOnly` で起動しない、
    キャッシュ無効で保存しない、I/O 許可の取得後に範囲外なら起動しない。
  - 上限付きデコード: 音声と共通にした関数で、4,000 万画素超・予算超過・非対応形式を拒否し、WIC・Susie へ代えないこと。
    出荷済みの MP3 のジャケット画像の経路を動かすので、`audio_thumbnail` と `audio_album_art` (metadata を含む) の既存テストを
    ブランチで流し、同じ結果のままであることを確かめる。
  - `catalog`: `epub1` 鍵の保存・参照・表紙なしの切り替え、mp3 の行と共存、一般処理 (`load_all`・`delete_missing`) から除外、
    在庫の掃除で EPUB の行が残る / 消えた EPUB の行が消える、フォルダ単位の削除で消える。
  - `folder_scan`: 在庫に `.epub` が入る。
  - `thumb_loader`: 未変換の印付きタイル → 抽出画像、印なし (ページ要求) → 今と同じアイコン、`NotConverted` 以外の解決失敗 → 今と同じ、
    変換済み → 今と同じ鍵と結果 (E1)、本自身のピン付きの未変換 → 代替要求で抽出画像 / 変換済みならピンのページ、
    フォルダのピンが未変換 EPUB を指す → 今と同じフォルダの自動の代表 (抽出しない)、検索結果の full-path 鍵でも同じ、
    `pdfthumb:` 行・親行・`cache_map` に書かない (E2)、origin が `FinalCache` で余暇の画質上げの対象にならない (E3)、既存の `unconverted_epub_tile_uses_icon_fallback_without_recording_failure` は
    「表紙なし」の場合として残す。
  - `app`: `make_load_request` が EPUB の `PdfFile` にだけ印を付け、PDF・EPUB のページ・フォルダには付けない。
    `apply_folder_thumb_pin` が EPUB の `PdfFile` のピンに印付きの代替要求を付け、PDF の `PdfFile` には付けない。入口の全数表のテスト。
  - `remote_ipc`: 未変換 EPUB の表紙要求で WebP、表紙なしで従来の未変換エラー、変換済みで従来どおり。
- 実 worker を起動する結合テスト (本体のテストから `MIV_EPUB_PDF_WORKER` で開発ビルドの worker を指す) を 1 本、
  既存の worker 実行テストと同じ条件 (worker の exe がある環境) で置く。

## 7. 文書の更新 (実装と同時)

- `htdocs/mimageviewer/manual/` の EPUB の節: 未変換でも表紙をサムネイルに出す、表紙が決まらない本はアイコン、
  変換すると変換後の 1 ページ目に替わる。
- 製品ページ (`htdocs/mimageviewer/index.html`) は EPUB の説明に該当があれば合わせる。通信・保存先は増えない
  (サムネイルのキャッシュに含まれる) ので `privacy.html` は文言の確認だけ。
- 組み込み設計 §2-1・§4.1 の「未変換ならアイコン」、`virtual-folders.md` の EPUB の節、`async-architecture.md` の
  サムネイル worker の節に抽出の経路を書き足す。CHANGELOG。

## 8. 実装の規模の見積もり

| 範囲 | 変えるファイル | 本体コードの見当 | テストの見当 |
| --- | --- | --- | --- |
| worker の表紙選択と `cover` モード | `crates/epub-pdf-worker/src/package.rs`・`main.rs` (+ CLI テスト) | 350〜450 行 (OPF 解析と `encryption.xml` 判定の切り出し、上限付き読み取りを含む) | 25〜35 件 |
| 起動・受信・取消 (`wait_slice`・`kill` を含む) | `src/epub_convert.rs` | 170〜230 行 | 11〜14 件 |
| 生成器と上限付きデコードの共通化 | `src/epub_cover_thumbnail.rs` (新規)、`src/audio_thumbnail.rs` (デコード関数の移動)、`src/lib.rs` | 280〜350 行 | 10〜14 件 |
| 保存先の流用 | `src/catalog.rs`・`src/app/folder_scan.rs`・`src/cache_maintenance.rs` (名前の整理) | 60〜100 行 | 6〜8 件 |
| サムネイル worker・要求の印・本のピンの代替要求 | `src/thumb_loader.rs`・`src/app.rs` | 150〜250 行 | 10〜14 件 |
| Remote | `src/remote_ipc/container.rs` | 50〜80 行 | 3〜4 件 |
| 文書 | 上の §7 | — | — |

- 合計: 本体コード **約 1,050〜1,450 行、テスト 70〜90 件** (テストのコードを含めると 2,600 行前後)。規模は「中」。
  画面の追加・設定の追加はない。
- Codex の往復の見込み: 実装 1 回 (段を分けない。worker → 本体の順で 1 つのブランチ)、独立レビューは **3〜4 回**。
  指摘が出やすいのは thumb_loader の本のピンの代替要求・親行の書き戻し・取消と I/O 許可 (§4.4・§4.9)、
  worker の上限付き読み取りの漏れ (§4.3)。
  所要は、実装とレビューで 2〜3 日の見込み (他の作業と runner を分け合う前提)。
- テスト: ブランチでは次の関連 filter を流す (共有の土台を変えないので本体 lib 全件は master 取り込みの後に統括が 1 回)。
  - worker の crate 全件 (`cargo nextest run -p epub-pdf-worker`)。
  - 新規・変更モジュール: `epub_convert`・`epub_cover_thumbnail`・`catalog`・`thumb_loader`・`remote_ipc`・`folder_scan`。
  - 出荷済み経路の回帰: `audio_thumbnail`・`audio_album_art` (デコードの共通化)、`app` の要求の生成とピンの試験
    (`make_load_request`・`apply_folder_thumb_pin`・EPUB の本自身のピン / 親フォルダのピン / full-path 鍵の filter)。
- サブ PC で確かめること (合成 EPUB のフォルダを渡す。実機の観測はサブ PC の Claude が行う):
  1. 段 1〜3 の各 EPUB・表紙なし (文字だけ)・DRM の印付き・巨大な表紙・壊れた ZIP が入ったフォルダで、表紙 / アイコンが期待どおり。
     変換済みのときに本の代表を設定 → 変換結果を削除した本で抽出画像 (例外 B)、フォルダの代表に未変換 EPUB を固定したフォルダは今と同じ (例外 A)。
     表紙の多いフォルダで素早くスクロールし、範囲外の抽出が取り消される (`epub_cover/extract` の取消)。
  2. 一覧を開き直して、2 回目は worker が起動しない (perf ログの `epub_cover/extract` が出ない)。
  3. 1 冊を変換 → 開き直すと PDF の先頭ページ。変換結果を管理画面で削除 → 抽出画像に戻る。
  4. EPUB を書き換える (日時を変える) → 抽出し直し。
  5. 検索結果・コレクション・閲覧履歴で表紙が出る。mIV Remote の一覧で表紙が出る。
  6. 未変換 EPUB 300 冊のフォルダの初回表示: 表示範囲の表紙が出るまでの時間と `epub_cover/extract` の ms の分布。
     一覧のスクロール・操作が引っかからないこと。
- 利用者の実機確認: リリース前のインストーラ版で、実際に持っている EPUB のフォルダの見え方 (利用者の手持ちの本で、
  どの段で決まるか・装飾画像を誤って採らないか)。

## 9. 利用者に決めてほしいこと

どれも推奨の既定で設計してあり、実装の着手を止めるものではない。

1. **収録版** (見積もりを見て決める)。
2. (既定: 対象外) フォルダの代表サムネイルにも、子の未変換 EPUB の表紙を使うか。使う場合は後続の項目にする。
3. ~~変換済みの本で抽出画像を優先するか~~ → 利用者が決定済み (変換済みは PDF の 1 ページ目、§1)。
4. ~~例外 B (§4.7) の本に抽出画像を出すか~~ → 利用者が決定済み (2026-12-05、既定どおり抽出画像を出す。
   効かない固定は自動選択とみなし、ピンの記録は消さない)。例外 A は今のまま (対象外)。

## 10. レビュー記録

### 第 1 回 (2026-12-05、GPT-6.1 Sol / xhigh、読み取り専用) — REVISE

| # | 指摘 | 判断 | 対応 |
| --- | --- | --- | --- |
| 1 [P1] | EPUB の本自身のピンには代替要求が無い (`app.rs:110195` はフォルダのピンだけ) | 正しい (コードで確認) | §2 に事実を追加。§4.4 で EPUB の `PdfFile` のピンに印付きの代替要求を付ける変更を明記 |
| 2 [P1] | 「ZIP 内画像と同じ上限」では本体のデコードの割当を抑えられない (一般経路は予算なし、WIC・Susie へ代わる) | 正しい | §4.4 で音声の `decode_picture_checked` を共通化して使い、上限の無いデコーダへ代えない |
| 3 [P1] | DRM 判定で読む `encryption.xml` 等の展開上限が無い。暗号化メンバーのパスを得られない。展開数の記述が段の棄却と合わない | 正しい | §4.3 を、全展開を上限付き読み取りに、rights/LCP は名前だけ、`encryption.xml` は上限付きで暗号化メンバーの一覧も返す形に改め、候補数と各上限で書き直した |
| 4 [P2] | 起動中の取消を省くと、通常の一覧切替・スクロールで I/O 許可と worker を最大 10 秒抱える | 正しい (通常の操作なので割り切りの対象外) | §4.9 で許可の待ち・起動前・子の待ちに取消を接続 (100 ms ごとに表示範囲と取消を確認し Job を終了) |
| 5 [P2] | 余暇の画質上げの判断は今決められる (`FinalCache`)。E3 の範囲が広すぎる | 正しい | §4.4 で hit・新規とも `FinalCache`。E3 を有効な保存済み結果に限定 |
| 6 [P2] | キャッシュ削除後の終端の解除が音声専用で、複数 context の扱いが漏れている | 正しい | 解除は作らず、一覧の開き直しで抽出し直す仕様に限定 (§4.4、設計の簡素化) |
| 7 [P2] | 秒単位のスタンプでは同じ秒・同じサイズの書き換えを見逃す | 正しい | §4.5 で `source_state` の FILETIME とサイズを `epub1` 行の既存列に入れる |
| 8 [P3] | ページ 0 の編集プレビューは今確定できる | 正しい | §4.7 の分岐を削除し、今のピン無しタイルは編集を描かないと確定 |

あわせて、利用者の決定 (§1) と手動指定の例外 A・B (§4.7) を反映し、表紙の選び方を 3 段に絞った (guide を読まない)。
Remote の 60 秒の HTTP キャッシュを §4.8 に記録した。

### 第 2 回 (2026-12-05、GPT-6.1 Sol / xhigh、読み取り専用) — REVISE

第 1 回の 8 件のうち 7 件は解消と判定 (#4 の取消だけ未解消)。例外 A・B と変換済み優先は利用者の決定の範囲に合う、
見積もりの規模は妥当、との判定。

| # | 指摘 | 判断 | 対応 |
| --- | --- | --- | --- |
| 1 [P1] | 既存の `WorkerChild::wait` は満了で Job を終了するので、100 ms 刻みの待ちに使えない (`epub_convert.rs:1186`) | 正しい (コードで確認) | §2 に事実を追加。§4.9 で満了しても子を残す `wait_slice` と明示の `kill` を足し、既存の `wait` の契約は変えない。§6 に「100 ms を超えて正常に終わる子」の試験 |
| 2 [P2] | 候補は `image/*` を受け入れるのに、共通化するデコーダは JPEG・PNG 専用 (`audio_thumbnail.rs:367`)。上の段の GIF 等で「表紙なし」になり下の段へ進めない | 正しい | §4.2 で worker の受け入れ条件を中身が JPEG・PNG のものに絞り、他の形式は次の段へ |
| 3 [P2] | ブランチの検証対象に、共通化するデコーダ (出荷済みの MP3) と要求の生成・ピンの回帰試験が無い | 正しい | §6・§8 に `audio_thumbnail`・`audio_album_art`・`app` の要求生成とピン・`folder_scan` の filter を追加 (lib 全件は求めない) |

### 第 3 回 (2026-12-05、GPT-6.1 Sol / xhigh、読み取り専用) — ACCEPT

第 2 回の 3 件はすべて解消と判定。新しい P1・P2 は無し。見積もり (中規模・本体約 1,050〜1,450 行・テスト 70〜90 件) は妥当、
2〜3 日は実装・検証の環境しだいの目安、との判定。

| # | 指摘 | 判断 | 対応 |
| --- | --- | --- | --- |
| 1 [P3] | `media-type` と中身の食い違いの試験の期待値が、中身を優先する §4.2 と合わない | 正しい | §6 で「宣言は WebP・中身は PNG → 採る」「宣言は PNG・中身は WebP → 次の段へ」に分けた |

## 11. 実装記録と検証の引き継ぎ (2026-12-05)

§3〜§7 を実装。`package::select_cover` の実体は `package/cover.rs`、上限付きデコードの共通部は
`embedded_picture.rs` に置いた。既存の音声デコード本体・metadata の処理は維持し、スキーマは変更していない。
ディスクの `audioart:` と既存 API の音声専用名は維持し、`EmbeddedArtKind` で鍵の版を集約した。
在庫は `complete_embedded_art_inventory`、掃除の呼び出しは `run_embedded_art_prune` に改名した。

独立実装レビュー P2 への確定対応: EOCD の事前検査は ZIP64 の付加データや偽 EOCD における
zip crate との不一致を避けるため撤去した。中央ディレクトリの解析は zip crate が所有し、
cover 起動だけ Job のプロセスメモリ上限 512 MiB と既存 10 秒の期限で資源を抑える。
`zip.len()` の一意件数による処理上限は維持。既存の無制限 spawn・inspect・convert は維持する (§12)。

### タイル要求の入口の全数表

| 入口 / 用途 | 印と準備 |
| --- | --- |
| 通常フォルダの `PdfFile(.epub)` | `make_load_request_with_visibility` が `Automatic` を付ける |
| 検索・コレクション・履歴・タグ・スマートフォルダの本 | 同じ生成関数。full-path 鍵でも同じ印。`make_load_request_marks_only_epub_book_tiles_at_every_key_entry` で検査 |
| priority / prefetch / idle upgrade の通常 pool への投入 | すべて `attach_pool_thumbnail_context` → `prepare_epub_cover`。既存の共有 I/O owner と cache admission を `Prepared` に捕捉 |
| EPUB 本自身のピン | ピン要求は `Disabled`、元の自動要求を `PinFallback::EpubBookCover` に保存。共通 pool 入口で代替も準備。`NotConverted` では共通抽出へ直行し PDF 再解決なし |
| フォルダの EPUB ページピン | ピン・フォルダ自動代替とも `Disabled`、代替の種類は `PinFallback::Automatic`。通常の処理へ再投入し、未変換の内部画像をフォルダ代表へ採らない |
| `PdfPage`、通常 PDF、ZIP、画像、フォルダ | `Disabled`。ページ・他の種類に抽出を適用しない |
| サイズ標本の要求キー計算 | pool へ投入しない。印の準備・抽出なし |
| `color_filter` の色抽出、`book_cover` の AI 表紙 | タイルとは別用途。印を準備せず、既存の未変換拒否を維持。`book_cover` が通常の代替として消費するのは `PinFallback::Automatic` だけ |
| Remote の本の表紙 | `load_image_timed` の既存 PDF 解決境界で `NotConverted` + Thumbnail + File + EPUB の場合だけ生成器へ進む。ページは従来どおり |

### 検証条件

- 利用者の指示で、この作業では cargo の build / check / test / clippy / nextest を一切実行していない。
  整形は引数なしの `cargo fmt`。コンパイル・自動試験の実行と受入は共有 runner の担当へ引き継ぐ。
- `python scripts/check_site_cards.py` は 59 cards / 0 over、`python scripts/check_ui_glyphs.py` は 0 件。
  製品バイナリ・実 worker の起動はしていない。試験用 EPUB はテスト内で合成する。
- 自動試験は §8 の filter (worker 全件、epub_convert / epub_cover_thumbnail / embedded_picture /
  catalog / thumb_loader / remote_ipc / folder_scan / audio_thumbnail / audio_album_art /
  app の要求生成・ピン) を共有 runner で実行する。実 worker 往復は既存と同じ exe 存在条件で、
  `MIV_EPUB_PDF_WORKER` に開発ビルドの worker を指定する。
- §8 のサブ PC の実機観測・300 冊の初回表示計測と、利用者の手持ちの本の確認は未実施。

### 変更ファイル一覧

| ファイル | 要旨 |
| --- | --- |
| `crates/epub-pdf-worker/src/package.rs` | OPF・DRM解析を共有化し select_cover を公開 |
| `crates/epub-pdf-worker/src/package/cover.rs` | 3段選択・展開上限・画像判定・DRM・合成ZIP試験 |
| `crates/epub-pdf-worker/src/main.rs` | cover サブコマンド |
| `crates/epub-pdf-worker/tests/cover_cli.rs` | CLI JSON・終了コード試験 |
| `src/epub_convert.rs` | 型付き抽出結果・受信上限・wait_slice/kill・期限と取消・cover の Job メモリ上限・実worker条件付き試験 |
| `src/job_process.rs` | 既存の無制限 spawn を維持して、プロセスメモリ上限を指定する spawn_limited を追加・Job 情報の native 試験 |
| `src/epub_cover_thumbnail.rs` | FILETIMEキャッシュ・共有I/O許可・抽出と保存・FinalCache |
| `src/epub_cover_thumbnail/tests.rs` | 生成器のキャッシュ・元変更・取消の回帰試験 |
| `src/embedded_picture.rs` | 音声の上限付きJPEG/PNGデコードを共通化・上限試験 |
| `src/audio_thumbnail.rs` | 共通デコーダの呼び出しへ変更、既存テストを維持 |
| `src/lib.rs` | 新モジュール登録 |
| `src/catalog.rs` | EmbeddedArtKind と epub1 鍵許可・共存と掃除の試験 |
| `src/app/folder_scan.rs` | 完全在庫にEPUBを追加し中立名へ改名・試験 |
| `src/cache_maintenance.rs` | 在庫掃除の関数・ログ名を中立名へ変更 |
| `src/thumb_loader.rs` | 型付きNotConverted・抽出要求の所有・画像/取消終端・PDF保存経路の分離・試験 |
| `src/app.rs` | EPUB本の自動印と共通pool準備・本ピンの代替・入口全数表試験 |
| `src/app/book_cover.rs` | 型付きエラーへのmatch追従、AI用途の既存挙動維持 |
| `src/app/tests.rs` | 在庫フィールド改名への追従 |
| `src/app/similar_navigation_tests.rs` | 在庫フィールド改名への追従 |
| `src/remote_ipc/container.rs` | 本表紙のNotConvertedだけ共通生成器へ・WebP/未変換/変換済みの回帰試験 |
| `htdocs/mimageviewer/manual/formats.html` | 未変換の表紙・表紙なしアイコン・変換後の1ページ目を説明 |
| `htdocs/mimageviewer/manual/faq.html` | EPUB一覧の同じ表示規則を説明 |
| `htdocs/mimageviewer/index.html` | EPUB機能の説明を更新 |
| `docs/epub-pdf-integration-plan.md` | §2-1・§4.1の未変換表示を更新 |
| `docs/virtual-folders.md` | 抽出経路・保存鍵・ピン・Remoteの規則 |
| `docs/async-architecture.md` | サムネイルworker・I/O許可・取消・上限・計装 |
| `docs/architecture-overview.md` | 新モジュールと責務の説明 |
| `docs/epub-cover-thumbnail-794-plan.md` | 実装済み(レビュー待ち)・入口表・検証引き継ぎ |

### 追加テストの全一覧 (95 件、共有 runner の結果と今回の再検証待ちは §13)

worker の3件の CLI 試験は `cover_cli` integration test binary。以下は crate 名を除くモジュールパス。

- `package::cover::tests::cover_image_takes_priority_and_reports_actual_jpeg_metadata`
- `package::cover::tests::meta_cover_accepts_id_href_and_normalized_member_path`
- `package::cover::tests::meta_cover_id_precedes_a_different_matching_href`
- `package::cover::tests::unsupported_signatures_fall_through_to_meta_cover`
- `package::cover::tests::svg_gif_webp_avif_declarations_do_not_override_png_signature`
- `package::cover::tests::missing_external_and_small_explicit_candidates_fall_through`
- `package::cover::tests::explicit_cover_rejects_either_edge_below_64`
- `package::cover::tests::invalid_meta_candidate_falls_through_to_first_page`
- `package::cover::tests::first_page_accepts_direct_image_and_linear_no_xhtml`
- `package::cover::tests::first_page_accepts_svg_image_wrapper_but_not_svg_spine_document`
- `package::cover::tests::first_page_rejects_body_text_two_images_external_images_and_other_elements`
- `package::cover::tests::first_page_rejects_small_logos_and_wide_ornaments`
- `package::cover::tests::never_reads_second_spine_item_or_uses_guide`
- `package::cover::tests::no_candidate_and_invalid_zip_are_deterministic_none`
- `package::cover::tests::encrypted_explicit_member_falls_through_to_unencrypted_first_page`
- `package::cover::tests::encrypted_first_page_image_and_xhtml_are_not_selected`
- `package::cover::tests::encryption_parser_preserves_drm_rules_and_collects_members`
- `package::cover::tests::rights_and_lcp_are_detected_by_name_without_reading_member_contents`
- `package::cover::tests::drm_algorithm_is_none_drm`
- `package::cover::tests::unsafe_archive_names_and_manifest_references_are_invalid`
- `package::cover::tests::bounded_reader_stops_at_limit_plus_one`
- `package::cover::tests::all_xml_limits_use_expanded_bytes_even_when_declared_size_is_forged`
- `package::cover::tests::oversized_image_falls_through_and_reports_too_large_when_no_candidate_remains`
- `package::cover::tests::unique_entry_count_limit_is_enforced_before_member_reads`
- `package::cover::tests::duplicate_entry_names_are_counted_once_with_job_and_deadline_bounds`
- `package::cover::tests::large_unrelated_member_is_never_read_and_second_spine_is_never_expanded`
- `package::cover::tests::file_open_errors_are_transient_instead_of_none`
- `package::cover::tests::inspect_report_is_unchanged_by_meta_cover_parsing`
- `cover_cli::cover_found_is_one_json_object_with_exact_bytes_and_zero_exit`
- `cover_cli::cover_none_drm_and_invalid_have_zero_exit`
- `cover_cli::cover_missing_file_and_wrong_arguments_have_nonzero_exit`
- `epub_convert::tests::epub_extract_cover_found_decodes_payload_and_keeps_metadata`
- `epub_convert::tests::epub_extract_cover_none_reasons_are_successful_typed_results`
- `epub_convert::tests::epub_extract_cover_nonzero_exit_is_transient_failure_even_for_none_json`
- `epub_convert::tests::epub_extract_cover_invalid_json_and_unknown_results_are_protocol_errors`
- `epub_convert::tests::epub_extract_cover_invalid_base64_is_protocol_error`
- `epub_convert::tests::epub_extract_cover_receive_limit_rejects_even_valid_json_with_extra_whitespace`
- `epub_convert::tests::epub_extract_cover_decoded_payload_limit_is_independent_of_receive_limit`
- `epub_convert::tests::epub_extract_cover_cancelled_before_launch_does_not_spawn`
- `epub_convert::tests::epub_extract_cover_cancelled_after_setup_does_not_spawn`
- `epub_convert::tests::epub_extract_cover_visibility_cancel_during_wait_kills_child`
- `epub_convert::tests::epub_extract_cover_more_than_one_slice_completes_without_kill`
- `epub_convert::tests::epub_extract_cover_overall_deadline_kills_child`
- `epub_convert::tests::epub_extract_cover_zero_deadline_does_not_spawn`
- `epub_convert::tests::epub_extract_cover_spawn_failure_is_transient_error`
- `epub_convert::tests::epub_fake_spawn_specs_limit_memory_only_for_cover`
- `epub_convert::tests::epub_extract_cover_native_memory_limit_excess_is_transient_failure`
- `job_process::tests::job_process_spawn_limited_sets_process_memory_and_kill_on_close`
- `job_process::tests::job_process_legacy_spawn_has_no_process_memory_limit`
- `epub_convert::tests::epub_extract_cover_native_slice_elapsed_preserves_child_and_legacy_wait_timeout_kills`
- `epub_convert::tests::epub_extract_cover_native_slice_cancel_terminates_job`
- `epub_convert::tests::epub_extract_cover_real_worker_round_trip_when_available`
- `epub_cover_thumbnail::tests::epub_cover_miss_extracts_and_saves_final_pixels`
- `epub_cover_thumbnail::tests::epub_cover_cache_hit_never_extracts_even_after_idle`
- `epub_cover_thumbnail::tests::epub_cover_absence_hit_never_extracts`
- `epub_cover_thumbnail::tests::epub_cover_cache_only_miss_never_extracts_or_creates_database`
- `epub_cover_thumbnail::tests::epub_cover_disabled_cache_does_not_save_pixels_or_absence`
- `epub_cover_thumbnail::tests::epub_cover_transient_failure_is_not_saved`
- `epub_cover_thumbnail::tests::epub_cover_cancelled_extraction_is_not_saved`
- `epub_cover_thumbnail::tests::epub_cover_invalid_and_unsupported_pictures_save_absence`
- `epub_cover_thumbnail::tests::epub_cover_source_change_during_generation_never_saves_or_displays`
- `epub_cover_thumbnail::tests::epub_cover_filetime_change_within_same_second_and_size_reextracts`
- `epub_cover_thumbnail::tests::epub_cover_cache_hit_is_outside_io_permit`
- `epub_cover_thumbnail::tests::epub_cover_out_of_range_after_permit_does_not_spawn`
- `epub_cover_thumbnail::tests::epub_cover_cancel_while_waiting_for_io_permit_does_not_spawn`
- `embedded_picture::tests::embedded_picture_rejects_over_forty_million_pixels_without_native_decode`
- `embedded_picture::tests::embedded_picture_rejects_decode_budget_without_unbounded_fallback`
- `embedded_picture::tests::embedded_picture_rejects_unsupported_format_without_native_decode`
- `catalog::tests::epub_cover_catalog_key_versions_are_validated_and_mp3_rows_coexist`
- `catalog::tests::epub_cover_catalog_pixels_and_absence_replace_each_other_with_exact_filetime`
- `catalog::tests::epub_cover_catalog_is_excluded_from_general_load_and_missing_prune`
- `catalog::tests::epub_cover_catalog_inventory_preserves_present_and_prunes_removed_books`
- `catalog::tests::epub_cover_catalog_folder_deletion_removes_both_result_kinds`
- `app::folder_scan::page_count_tests::epub_cover_inventory_keeps_epub_before_ignore_and_same_name_pdf_filters`
- `thumb_loader::tests::marked_unconverted_epub_tile_uses_final_unrotatable_art_without_pdf_cache_writes`
- `thumb_loader::tests::extracted_epub_cover_bypasses_parent_row_writeback`
- `thumb_loader::tests::unmarked_epub_page_does_not_use_saved_cover`
- `thumb_loader::tests::marked_epub_unavailable_does_not_use_saved_cover`
- `thumb_loader::tests::epub_book_pin_uses_automatic_cover_only_after_not_converted`
- `thumb_loader::tests::epub_book_pin_fallback_stays_embedded_when_next_resolve_is_converted`
- `thumb_loader::tests::epub_book_pin_cover_fallback_cancels_outside_outer_keep`
- `thumb_loader::tests::epub_book_pin_cover_fallback_does_not_extract_when_unavailable`
- `thumb_loader::tests::marked_epub_out_of_keep_uses_cancel_terminal`
- `thumb_loader::tests::converted_epub_pin_keeps_page_and_does_not_use_automatic_fallback`
- `thumb_loader::tests::marked_epub_no_cover_keeps_existing_icon_terminal`
- `thumb_loader::tests::epub_resolution_distinguishes_not_converted_from_other_errors`
- `app::epub_cover_request_tests::make_load_request_marks_only_epub_book_tiles_at_every_key_entry`
- `app::epub_cover_request_tests::apply_folder_thumb_pin_attaches_marked_fallback_only_to_epub_books`
- `app::epub_cover_request_tests::folder_epub_page_pin_retains_unmarked_folder_automatic_fallback`
- `app::epub_cover_request_tests::common_pool_attachment_prepares_epub_tiles_and_pinned_fallbacks`
- `app::epub_cover_request_tests::epub_book_pin_fallback_has_no_page_rotation_scope`
- `app::epub_cover_request_tests::folder_epub_pin_fallback_keeps_automatic_cover_rotation_union`
- `remote_ipc::container::tests::remote_unconverted_epub_cover_returns_cached_webp_without_pdf_rows`
- `remote_ipc::container::tests::remote_unconverted_epub_without_cover_retains_placeholder_error`
- `remote_ipc::container::tests::remote_unconverted_epub_page_thumbnail_does_not_read_cover`

既存試験の拡張: `thumb_loader::tests::unconverted_epub_tile_uses_icon_fallback_without_recording_failure`、
`thumb_loader::tests::reconverted_epub_thumbnail_worker_hits_current_generation_row`、
`remote_ipc::container::tests::remote_epub_page_render_and_thumbnail_use_converted_generation`。
在庫の既存2件は `complete_embedded_art_inventory` の名前へ追従。音声の既存試験・metadata 試験は維持。

### 共有 runner の nextest filter

```powershell
cargo nextest run -p epub-pdf-worker
cargo nextest run -p mimageviewer --lib -E 'test(/epub_convert::/) + test(/epub_cover_thumbnail::/) + test(/embedded_picture::/) + test(/job_process::/)'
cargo nextest run -p mimageviewer --lib -E 'test(/catalog::/) + test(/thumb_loader::/)'
cargo nextest run -p mimageviewer --lib -E 'test(/remote_ipc::/) + test(/folder_scan::/)'
cargo nextest run -p mimageviewer --lib -E 'test(/audio_thumbnail::/) + test(/audio_album_art::/)'
cargo nextest run -p mimageviewer --lib -E 'test(/app::epub_cover_request_tests::/) + test(/make_load_request/) + test(/apply_folder_thumb_pin/) + test(/epub.*pin/) + test(/pin.*epub/) + test(/full_path/) + test(/book_cover::/)'
```

実 worker の条件付き往復を実行する回は、`MIV_EPUB_PDF_WORKER` に runner 側の開発ビルドの
`mimageviewer-epub-pdf.exe` を指定する。lib 全件と実機の確認は §8 の分担を維持する。
設計と異なる利用者向け挙動は無し。型・借用・全 trait 実装と移動したデコード本体は静的確認済みだが、
コンパイル・nextest・Windows Job/実workerの実行結果はこの作業では未確認。

## 12. 独立実装レビュー P2 対応 (第 2 回後の確定方式)

第 1 回の宣言件数による事前検査は、第 2 回で先頭の付加データがある ZIP64 の archive offset と、
コメント中の偽 EOCD の棄却が zip crate と一致しないと確認された。末尾解析を写す方式は撤去し、
Job のプロセスメモリ上限 (512 MiB) と既存の 10 秒の期限で解析の資源を抑える (§4.3・§4.9)。
EOCD / ZIP64 の事前検査関数・その 7 試験を削除し、一意名の件数の試験を置き換えた。
重複名は解析後の件数では 1 件とする契約を試験のコメントに記録した。

起動 spec は操作種別から制限を導出する。偽 spawner の試験で cover だけ上限が付くこと、
Job 情報を読む native 試験で指定した上限と既存無制限 spawn を確認する。
native_test_args の試験用 PowerShell 子で 512 MiB を超える確保を試み、非 0 終了が既存の
`RenderFailed` になることも検査する。確保が拒否されて例外となる場合は試験用の非 0 exit にする。
実装担当はこの native 試験を実行していない。

共有 runner の対象は worker 全件と `epub_convert`・`job_process` (§11 の filter)。利用者の指定により、
実装担当はコンパイル・試験・製品起動を行わず、最後に引数なしの `cargo fmt` を実行して引き継ぐ。

## 13. 共有 runner の失敗修正と本の代替要求 (第 4〜5 回)

設計担当の実行報告: HEAD `cc278ed59` はコンパイル成功、worker 96 件すべて成功。
本体 lib の関連 filter は 1,315 件中 1,306 成功・9 失敗。以下はその報告と source inspection に基づく
修正であり、実装担当はコンパイル・試験・製品起動を行っていない。今回の差分は共有 runner で再検証待ち。

- A: テストでは `EPUB_GATE` が未初期化なので、既定の解決失敗は `EpubUnavailable`。
  `thumb_loader::tests::unconverted_epub_cover_request` は既存の `fail_epub_for_test(NotConverted)` を
  設定し、型付き結果を事前に検査して要求と guard を返す。未変換を調べる各試験が guard を終端まで保持する。
  Remote の 3 件も同じ既存 seam を明示する。製品の `EpubUnavailable` 判定は変更しない。
- A の追加点検: `unmarked_epub_page_does_not_use_saved_cover`・`marked_epub_no_cover_keeps_existing_icon_terminal`・
  `unconverted_epub_tile_uses_icon_fallback_without_recording_failure` も、利用不可経路でたまたま通り得たため修正。
  `cover_auto_epub_fallback_off_keeps_stage_one_base_row`・`epub_fallback_worker_uses_outer_request_correlation_and_completes_once`・
  `missing_epub_page_pin_falls_back_to_folder_representative_in_worker` も未変換の原因を明示する。
  利用不可・変換済みのピン・Remote の既存エラー区別は、既にそれぞれ専用 seam を使うため維持する。
- B (第 4 回): `apply_folder_thumb_pin` が代替要求を生成する境界で、既存の `ContainerKindForPin::PdfFile` にだけ
  `cover_scope = None` を指定する。新たな bool は追加せず、`Folder` の代替要求は変更しない。
  共通の `prepare_cover_refresh` の union 処理と既存の `app/cover_scope_tests.rs` は変更しない。
  本自身のページ 0・2・3 の回転範囲と Folder 自動表紙の union を、通常鍵・full-path 鍵で追加検査する (§11 の新規 2 件)。

### 第 5 回: 独立レビュー第 4 回 P2 の対応

HEAD `93b767e10` の本用代替要求は scope を外していたが、通常 worker への再投入が PDF の状態を
再解決するため、その間の変換公開で page 0 を scope なしで読む経路が残っていた。
これは通常の操作で起こる状態遷移なので、まれな失敗の割り切りでは扱わない。

- `epub_pin_fallback` は `Option<PinFallback>` とし、`Automatic(Box<LoadRequest>)` と
  `EpubBookCover(Box<LoadRequest>)` を区別する。scope の有無を種類の印にはしない。
  `Deref` / `DerefMut` は共通の要求属性の参照・再帰準備に使い、実行入口は enum で分岐する。
- 本自身のピンが `NotConverted` になったら `EpubBookCover` の要求へ outer の相関・keep 属性を引き継ぎ、
  共通の `process_epub_cover_request` へ直接渡す。再解決・通常 PDF 処理への再投入はしない。
  共通関数は PDF provider / `cache_map` を受け取らず、既存の取消・keep・計装・`FinalCache`・
  `Unrotatable` と画像なし終端をそのまま返す。`pdfthumb:` / 親行へ保存する経路を持たない。
- Folder / 除外された書庫ピンの `Automatic` は既存の再投入・scope union を維持する。
  AI の `book_cover` も通常の代替だけを消費し、本用抽出要求から PDF page 0 へ戻らない。
  未変換 EPUB の AI 表紙を扱わない既存の仕様は維持する。
- `pdf_loader` のテスト専用失敗 seam に `Once` を加えた。最初だけ `NotConverted`、次は既存の
  `pin_epub_for_test` の変換済み世代を返す条件で、解決回数 1 回・抽出画像 / 表紙なし・outer の相関と keep・
  PDF / 親行 / map 非保存を検査する。検査後の明示的な解決が実際に変換済みになることも確認する。
  本用代替の範囲外取消と `EpubUnavailable` の拒否も追加した (§11 の新規 3 件)。
- 既存の Folder / 書庫代替・catalog provider の試験用要求は `Automatic` に型を追従。
  `epub_fallback_worker_uses_outer_request_correlation_and_completes_once` と
  `cover_auto_epub_fallback_off_keeps_stage_one_base_row` が通常経路への再投入を引き続き検査する。
  `app/cover_scope_tests.rs` の既存アサーションは変更しない。

第 5 回の変更ファイル: `src/thumb_loader.rs`、`src/app.rs`、`src/app/book_cover.rs`、
`src/pdf_loader.rs` (テスト専用 seam)、`src/thumb_loader/converted_source_tests.rs`、
`src/thumb_loader/catalog_provider.rs` (既存試験の型追従)、本設計書、`docs/async-architecture.md`。
実装担当のコンパイル・テスト・製品起動は引き続き未実施。共有 runner の再実行待ち。

今回の関連 filter (共有 runner で実行):

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/thumb_loader::/) + test(/pdf_loader::/) + test(/remote_ipc::container::tests::remote_.*epub/) + test(/app::epub_cover_request_tests::/) + test(/app::cover_scope_tests::/) + test(/app::book_cover::/) + test(/missing_epub_page_pin_falls_back_to_folder_representative_in_worker/)'
```

既存の `nested_archive_pin_fallback_unions_folder_cover_and_propagates_refresh` も Folder の union の回帰対象として維持する。
