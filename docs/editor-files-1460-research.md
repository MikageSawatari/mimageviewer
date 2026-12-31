# 画像エディタのファイルを直接見る機能の調査 (§1.1460)

2026-12-31 時点の調査。**実装は決めていない。** 製品コードは変えていない。ライブラリもサンプルのファイルもダウンロードしていない
(Web のページ・README・登録情報を読んだだけ)。3D のファイルは [model-files-1461-research.md](model-files-1461-research.md)。

確かさの印:

- **[直]** 担当が配布元のページ・登録情報 (crates.io / GitHub / README の原文) を直接読んだ
- **[請]** 下請けの調査役が該当ページを読んだ (要約を経ている)
- **[検]** 検索結果の要約だけ。元のページは読んでいない
- **[コード]** mIV のコードを読んだ
- **[推]** 推測・見込み

**どの形式も、実際のファイルを mIV や候補のライブラリで開いて確かめてはいない。** 一致率などの数字は、すべて各ライブラリの作者の発表。

## 1. 結論

| 形式 | (a) 完成の絵を出す | (b) レイヤーの一覧 | (c) ON/OFF して重ね直す | おすすめ |
| --- | --- | --- | --- | --- |
| **PSD / PSB** | 易しい | 易しい | **中〜難**。使えそうな Rust の部品がある | (a) を最初に。(c) は試作で一致率を見てから |
| **.clip** | 易しい。ただし**大きいキャンバスでは縮小版** | 易しい | **難**。画素のレイヤーだけなら近い。線画がベクターだと合わない | (a) を最初に。(c) は PSD の後 |
| **.kra** (Krita) | 易しい (原寸の PNG 入り) | 易しい | 難 (合成の公開資料が乏しい) | (a) だけ |
| **.ora** (OpenRaster) | 易しい (原寸の PNG 入り) | 易しい | 中 (仕様が公開されている) | (a) だけ (利用者が少ない) |
| **.procreate** | 易しいが**小さい絵だけ** | 中 | 難 | (a) だけ。後でよい |
| **Affinity** | 易しいが**長辺 512px ほど** | 現実的でない | 現実的でない | (a) だけ。後でよい |
| **.xcf** (GIMP) | **中**。完成の絵が入っていないので、重ねる処理が要る | 中 | 中〜難 | 見送り、要望が来てから |
| **.sai / .sai2** | 中。暗号化・非公開 | 中 | 難 | 見送り |

- **最初に作るとよい物**: PSD / PSB / .clip / .kra / .ora の「完成の絵」を、普通の画像と同じように見せる版 (§6 の段 1)。
  手間は内蔵 AVIF 対応 (実績 1 日) より少し多い程度の見込みで、一覧・全画面・タグ・検索・リモートにそのまま乗る。
- **レイヤーの ON/OFF は PSD なら実現できる見込みがある。** ただし候補の部品は、出てから 3 か月で利用実績がほとんど無い。
  作る前に、試作で「元の見た目とどれだけ合うか」を測る必要がある。

## 2. mIV の今の状態 [コード]

- PSD などは内蔵の対応形式に無い (`src/folder_tree.rs` の `SUPPORTED_EXTENSIONS`)。一覧にも出ない。
- **今も PSD を開ける道はある**: 利用者が 32bit の Susie プラグイン (`.spi`) を入れ、それが `psd` を名乗れば、
  `is_recognized_image_ext` → Susie ワーカーの順で画像として扱う。mIV はプラグインを同梱していない。
  .clip などを読むプラグインがあるかは確かめていない (検索では見つからなかった [請])。
- デコードの順は「内蔵 → WIC → Susie」(`src/image_decode.rs`)。WIC に回す拡張子は HEIC / AVIF / JXL / TIFF だけなので、
  Windows に PSD のコーデックが入っていても使われない。Windows 標準の WIC が PSD を読めるかは確かめられなかった
  (Microsoft のページの一覧を取得できなかった)。
- 拡張子の判定を使う場所は 27 ファイル・33 か所 (テストを除く)。フォルダ、検索、コレクション、類似画像、タグ、リモート、
  **書庫の中のページの列挙** (`src/zip_loader.rs`)、製本まで同じ判定を共有している。
  → 画像として足せば、ほとんどの画面に自動で行き渡る。反面、**書庫の中の PSD も本のページになる** (§5)。
- 同じ名前で拡張子の違う画像は、既定で優先度の高い方だけ出す (`skip_duplicate_images`、既定 ON)。
  `絵.png` と `絵.psd` が並ぶフォルダでは、優先順の後ろに置けば PSD は自動で隠れる。
- 壊れたファイルから本体を守る仕組みは実績がある: PDF・Susie・EPUB・VST3 は別プロセス。
  `src/job_process.rs` に、メモリの上限と「親が死んだら子も終わる」付きの起動処理がある。

## 3. 形式ごとの事実

### 3.1 PSD / PSB

- 仕様は Adobe が公開している。完成の絵は、ファイルの最後の Image Data セクションに入る [請]。
  <https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/>
- **保存時の「互換性を優先」を外したファイルには、完成の絵が無い** (仕様書に "merged/composite is not created" とある [請])。
  リソース 1057 の `hasRealMergedData` で見分ける。サムネイル (リソース 1036、JPEG) は別にある [請]。
  → 完成の絵が無い時は、小さいサムネイルを出し「この PSD は互換性を優先せずに保存されています」と知らせる形になる。
- 仕様書の冒頭に "furnished under license" と著作権の表示がある [請]。文書を写さず、読んで実装する分には、
  この形式を読む製品は多数ある。SDK 側の規約は調べていない。
- 色: CMYK や 16bit の完成の絵は、mIV の表示用 (8bit の RGB) へ変える必要がある。CMYK は ICC プロファイルで変えないと色がずれる。
  ICC の計算に使える `moxcms` は既に依存に入っている [コード]。

### 3.2 CLIP STUDIO PAINT の .clip

CELSYS は形式を公開していない (公開仕様は見つからなかった)。以下は有志の解析。

- 中身は、独自のチャンクの列 (`CSFCHUNK` など) の中に **SQLite のデータベース**が 1 つ入った形。レイヤーの表と、
  画素のかたまり (256×256 のタイル、zlib) を指す表がある [請]。
  <https://github.com/nanikasheila/csp-format/tree/main/docs/spec>
- **完成の絵は `CanvasPreview` に PNG で入っている。大きさは、キャンバスの縦横を、長辺が 2,048 px 以下になるまで半分にしたもの** [直]。
  例: 6,000×8,000 のキャンバスなら 1,500×2,000。長辺が 2,048 を超えるもの (最大 2,893) も観察されている。
  <https://raw.githubusercontent.com/nanikasheila/csp-format/HEAD/docs/spec/04-raster.md>
  - 別の解析は「等倍〜1/4 に縮む」と書いており [直]、縮むこと自体は一致している。BandiView の説明も同じ向き [請]。
  - 一覧と、画面いっぱいの表示には足りる。拡大すると粗い。漫画の原稿 (600dpi) の細部の確認には足りない。
- **レイヤーの重ね直しで合わなくなる主な理由** [直]:
  - **ベクターレイヤーは、画素を保存しないことが多い。** CLIP STUDIO は開くたびに線を描き直している。ブラシの形まで同じに描くのは難しい。
  - 文字は、描いた画像が残っていれば出せる。空で保存されていることがある。3D・一部のレイヤー効果は描けない。
  - csp-format の作者の実測: ベクター・文字・色調補正・3D の**無い** 279 件は 92.1% がプレビューにほぼ一致 (30 dB 以上)、
    ベクターか文字の**ある** 416 件は 13.5%。
- **規約と法の面** (法的な判断ではなく、読んだ事実):
  - CLIP STUDIO PAINT の使用許諾の第 5 条(4) は「コンピュータープログラムの改変およびリバースエンジニアリング等の**本製品を解析する行為**」を禁じる [直]。
    <https://www.celsys.com/information/csp/> 作品のファイルの形式に触れた条文は、読んだ範囲には無い [請]。
  - 文化庁は、プログラムの調査解析を著作権法 30 条の 4 の対象と整理しているとされる。経産省の準則にも、解析を禁じる条項の効力に
    触れた記述があるとされる [検] (原文は未読)。
  - 実務上の線 [推]: **CLIP STUDIO のプログラムを解析しない。** 公開されている有志の資料 (MIT) と、自分で作ったファイルの観察だけで作る。
    暗号化や保護を外す処理は、.clip には要らない。XnView MP・BandiView・Eagle・SageThumbs などが既に .clip の絵を出している [請・検]。
  - 「CLIP STUDIO PAINT のファイルに対応」と書く時は、公式の物でないと分かる書き方にする。

### 3.3 そのほか

- **.kra**: ZIP。`mergedimage.png` が原寸の完成の絵 [請]。<https://docs.krita.org/en/general_concepts/file_formats/file_kra.html>
  レイヤーの画素の形は公開資料があるが、合成の細かい式は GPL の Krita のソース以外に見つからない [請]。GPL のコードは写せない。
- **.ora**: ZIP。`mergedimage.png` が必須で、`stack.xml` も公開仕様 [請]。<https://www.openraster.org/baseline/file-layout-spec.html>
- **.xcf**: 形式は公開。完成の絵の記述が無く、読む側が重ねる。レイヤーモードは 60 種ほど [請]。<https://developer.gimp.org/core/standards/xcf/>
- **.sai**: 固定の鍵で暗号化された入れ物。解析ライブラリはある (MIT) が、**暗号を解く処理を配ることになる**ので、.clip より慎重に考えるべき [推]。
  .sai2 は解析が若い [請]。<https://github.com/Wunkolo/libsai>
- **.procreate**: ZIP。`QuickLook/Thumbnail.png` は低解像度 [請]。原寸は、レイヤーのタイルを重ねる必要がある。<https://github.com/Avarel/silicate>
- **Affinity**: 非公開。埋め込みの PNG は長辺 512px ほど [請]。2025 年の作り直し後の `.af` も同じ入れ物 [請]。<https://github.com/BRF-Tech/filex-media-thumbs>

## 4. 使えるライブラリ

大きさは配布元の登録情報 (crate の圧縮サイズ)。exe がどれだけ増えるかは測っていない。

### 4.1 有力な候補

| 名前 | 言語 | 版・日付 | ライセンス | できること | 注意 |
| --- | --- | --- | --- | --- | --- |
| [zune-psd](https://github.com/etemesi254/zune-image/tree/dev/crates/zune-psd) | Rust | 0.5.2 / 2026-12-23 [直] | MIT・Apache-2.0・Zlib から選択 [直] | PSD の完成の絵だけ [請] | 14 KB と小さい。PSB・CMYK の扱いは未確認。自前で書いても大きくない |
| [psd-compiler](https://github.com/ChoqueCastroLD/psd-compiler-cli) | Rust | 0.1.0、crates.io には無い。2026-10-12 が最後 [直] | MIT [直] | **PSD / PSB を層から重ね直す**。1〜32bit、CMYK・Lab、27 の合成モード、マスク、クリッピング、グループ、調整レイヤー 15 種ほど、レイヤー効果 [直] | **2026-10-03 に公開、スター 0** [直]。作者の試験では 734 件中 722 件 (98.4%) が Photoshop の保存した絵とほぼ一致 [直]。第三者の確認は無い。レイヤーを指定して消す API があるかは README に無い |
| [csp-format](https://github.com/nanikasheila/csp-format) | Rust | 0.2.1 / 2026-12-25 [直] | MIT [直] | **.clip のプレビュー・レイヤーの木・画素・重ね直し** [直] | 2026-10-24 に公開、スター 6 [直]。壊れたファイルで落ちない試験を CI で流している [直]。10,000×14,000 の重ね直しで数 GB のメモリ [直]。**mIV と同じ exe には入れられない** (下) |
| (自前) .kra / .ora | - | - | - | ZIP から PNG を取り出すだけ | mIV は `zip` と PNG を既に持つ |

**csp-format の組み込みの制約** [直・コード]: csp-format は `rusqlite` 0.41〜0.44 を要求し、mIV は 0.31 を使っている。SQLite の本体は
1 つのビルドに 1 つしか入れられないので、同じ Cargo ワークスペースに並べられない。使うなら、(1) ワークスペースの外に置いた別 exe にする、
(2) mIV の rusqlite を上げる (全データベースに関わる変更)、(3) 借りずに必要な分だけ自前で書く、のどれか。
**プレビューとレイヤー名だけなら (3) で足りる** — チャンクから SQLite を取り出し、表を 2 つ読むだけ。

### 4.2 参考・見送り

| 名前 | 理由 |
| --- | --- |
| [psd](https://github.com/chinedufn/psd) (Rust、0.3.5 / 2024-01-04 [直]) | PSB を読めない。合成モードの 12 か所が `unimplemented!()` で、そこに当たると落ちる [直] |
| [ag-psd の Rust 移植](https://github.com/Vasyanator/ag-psd-rs) (0.3.0 / 2026-09-06、MIT [直]) | 層の構造は読むが、重ね直しはしない。CMYK を拒む [請]。(b) だけなら候補 |
| [psd-tools](https://github.com/psd-tools/psd-tools) (Python、MIT [直]) | Python は同梱できない。「多くのレイヤー効果は未対応」と明記 [直]。試験用のファイルが豊富で、比べる相手に向く |
| [psd_sdk](https://github.com/MolecularMatters/psd_sdk)・[PhotoshopAPI](https://github.com/EmilDohne/PhotoshopAPI) (C++、BSD [請]) | 重ね直しの記載が無い [請] |
| [PhotoCraft](https://github.com/storytold/photocraft) (Rust) | 早期の試験版。ライセンスの記載が README と設計書で食い違う [請]。今は当てにしない |
| ImageMagick | 独自ライセンス (使える) だが大きい。PSD のためだけに入れる釣り合いが取れない [推] |
| [clipparse](https://github.com/wamsoft/clipparse) (C++、MIT、2026-08 [直])・[clip_to_psd](https://github.com/dobrokot/clip_to_psd) (Python、MIT、2024-07 [直]) | .clip の形式の答え合わせに使える |
| [clipdecode](https://github.com/LavenderSnek/clipdecode) (LGPL-2.1 [直]) | 静的に組み込めない。上の MIT の物で足りる |
| [xcf-rs](https://github.com/mothsART/xcf-rs) (0.5.0 / 2025-06-08 [直])・[libsai](https://github.com/Wunkolo/libsai) (MIT [直])・[silicate](https://github.com/Avarel/silicate) (MIT [請]) | その形式をやる時の候補 |

## 5. mIV のどこに触るか

| 所 | 段 1 (完成の絵) | 段 2・3 (レイヤー) |
| --- | --- | --- |
| 一覧・種類の表示 | 拡張子を足す。環境設定の「表示する種類」に「編集ソフトのファイル」を足す (RAW と同じ扱い) | - |
| サムネイル・キャッシュ | 今の仕組みのまま。一覧は埋め込みの小さい絵を先に使うと速い | レイヤーを変えた絵は、サムネイルに使わない |
| 全画面 | 今の画像と同じ。「縮小版です」の表示を足す | レイヤーのパネル。消した状態の絵は、元の絵と別の鍵で持つ |
| 補正・AI | そのまま効く | 最初は、レイヤーを変えている間は止めるのが単純 |
| 検索・タグ | そのまま効く (タグはファイルに書かない) | 後で、レイヤー名を検索の対象にできる |
| リモート閲覧 | PC 側で絵にして送るので、そのまま出る見込み [推] | 最初は対象外 |
| 書庫・製本 | **決めが要る** (下) | - |

**今の使い方が変わる所** (着手前に利用者へ相談が要る):

1. 今まで一覧に出なかった PSD などが出るようになる。元データと書き出しを同じフォルダに置く人は、枚数・スライドショー・
   類似画像に影響する。同じ名前の PNG があれば、既存の設定で PSD は隠れる。
2. **書庫の中に PSD が入った配布物では、本のページに PSD が混ざる。** 書庫と製本では数えない形を勧める。
3. Susie で PSD を見ている人は、内蔵が先になる。完成の絵が無い PSD では、今までどおり Susie へ回せば悪くならない。

**安全**: 段 1 は、読む範囲が狭く Rust だけで書けるので、本体の中で読んでよい (内蔵の PNG と同じ扱い)。大きさの上限は要る。
段 3 の重ね直しは、若い部品と大きなメモリを使うので、**メモリの上限を付けた別プロセス**で行う。

## 6. 段階と手間の見込み

根拠は、mIV の過去の実績 (git の日付で見た、始めから出荷できる形までの暦日。AI が実装・レビューする今の体制):

| 実績 | 期間 | 似ている点 |
| --- | --- | --- |
| 内蔵 AVIF (§1.407) | 1 日 (10-20) | 画像の形式を 1 つ足す |
| 内蔵 RAW (LibRaw) | 5 日 (9-27〜10-01) | 種類の追加、段階のある表示、設定、リモート |
| 3D 写真 | 3 日 (11-06〜11-08) | 全画面の専用モードとパネル、GPU |
| EPUB の変換 | 3 日 (9-25〜9-27) | 別プロセスと、壊れた入力への備え |

下の数字は、これに当てはめた見込み [推]。利用者の判断待ち・サブ PC の空き待ちは含まない。

| 段 | 内容 | 実装 | レビュー | 実機確認 |
| --- | --- | --- | --- | --- |
| **1** | PSD / PSB / .clip / .kra / .ora の完成の絵 | 1〜2 日。PSD の色 (CMYK・16bit・透明) が一番の山 | 半日。壊れたファイルと、書庫・同名の決まり | 半日。本物のソフトで保存したファイルが要る |
| **1b** | .procreate・Affinity の小さい絵 | 半日 | 段 1 と一緒 | ファイルを手に入れるのが難しい |
| **2** | レイヤーの一覧をパネルに出す (PSD・.clip) | 1 日 | 少し | 少し |
| **3a** | PSD の ON/OFF | 3〜5 日 (別プロセス、パネル、専用の表示の持ち主) | 1〜2 日。設計を先に見る | 1 日。Photoshop の絵との見比べ |
| **3b** | .clip の ON/OFF | さらに 2〜4 日 | 1 日 | 1 日。合わないファイルの見せ方の判断が要る |
| - | .xcf、.sai | 3 日〜 | - | 見送り |

- 段 2 だけを先に出す意味は薄い。一覧を見て、消せないと不満が出やすい。段 3a と一緒がよい。
- 段 3 の見せ方: **最初は保存された絵を出し、レイヤーを触った時だけ重ね直した絵に替える。** 描けない物を含む時は
  「元のソフトと見た目が違うことがあります」と出す。.clip のベクターのように画素が無い物は、一覧にその印を付ける。
- ON/OFF の結果は、最初は保存しない (開き直すと元に戻る)。保存すると、サムネイル・書き出し・リモートまで合わせる必要が出る。

### 試作で確かめること (段 3 の前)

1. psd-compiler で、手持ちや公開の試験用 PSD を重ね直し、保存された絵との差・時間・メモリを測る。レイヤーを 1 枚ずつ消せるか。
2. 日本語の立ち絵・漫画の PSD (CLIP STUDIO から書き出したもの) で、クリッピングと「通過」のグループが合うか。
3. csp-format で、CLIP STUDIO の普段の絵がどの程度合うか。ベクターの線画がどう出るか。
4. 合格の線を先に決める。例: 「画素のレイヤーだけのファイルの 9 割以上で、並べて見て違いが分からない」。

### 要るダウンロード (試作に進む時だけ。承認が要る)

| 名前 | 配布元 | 大きさ | 目的 |
| --- | --- | --- | --- |
| psd-compiler のソースと依存 | GitHub `ChoqueCastroLD/psd-compiler-cli` | 約 1.6 MB [直] + 依存の crate | 試作 1・2 |
| csp-format と依存 | crates.io | 0.33 MB [直] + 依存の crate | 試作 3 |
| psd-tools (試験用の PSD 入り) | GitHub `psd-tools/psd-tools` | 約 26 MB [直] | 試作 1 の比べる相手 |

段 1 だけなら、ダウンロードは要らないか、zune-psd (14 KB) だけ。試験用のファイルは、利用者に CLIP STUDIO 等で作ってもらうのが確実。

## 7. 競合 (Windows)

| 製品 | 見られる物 | レイヤーの ON/OFF |
| --- | --- | --- |
| [PSD Explorer](https://www.aelyo.com/PSDExplorer/PSDExplorerPreview.html) | PSD / PSB。.clip・Affinity・.kra・.ora は埋め込みの絵だけ。試用後は有料 [請] | **あり** (PSD / PSB のみ) |
| [PSD-Layer-Viewer](https://github.com/Akane-Takanashi/PSD-Layer-Viewer) | PSD / PSB。日本の作者、2026-12-18 公開 [直] | **あり** |
| [XnView MP](https://www.xnview.com/en/xnviewmp/) | PSD、.kra、.clip (利用者の報告) [請・検] | 記載なし |
| [BandiView](https://jp.bandisoft.com/bandiview/help/clip-studio-paint/) | .clip の埋め込みの絵。条件が合えば原寸 [請] | 記載なし |
| [Eagle](https://en.eagle.cool/support/article/what-file-formats-does-eagle-support) | psd・psb・clip・af [請] | 記載なし |
| [SageThumbs 2K](https://sagethumbs.lunarwerx.com/formats/clip/) | エクスプローラーのサムネイル。.clip は、埋め込みが小さい時にレイヤーから重ね直す [請] | 対象外 |
| [ImageGlass](https://imageglass.org/docs/supported-formats)・[IrfanView](https://www.irfanview.com/main_formats.htm)・FastStone・nomacs・QuickLook | PSD [請] | 記載なし |
| [NeeView](https://github.com/neelabo/NeeView) | 公式の一覧に PSD・.clip が無い [請] | - |

- 完成の絵を出すのは、もう珍しくない。mIV には**足りない物を埋める**意味がある。漫画ビューワの NeeView には見当たらない。
- **.clip のレイヤーを ON/OFF できるビューワは見つからなかった。** PSD は専用のソフトが 2 本あるが、画像ビューワの中でできる物は見つからなかった。

## 8. 決めてほしいこと

1. **段 1 を作るか、どの版に入れるか。** 勧めは「作る。PSD・PSB・.clip・.kra・.ora」。
2. **一覧に最初から出すか。** 勧めは「出す。書庫と製本の中ではページに数えない。同じ名前の PNG などがあれば隠す (今の設定のまま)」。
3. **レイヤーの ON/OFF の試作に進むか。** 勧めは「段 1 の後に、PSD だけで試作し、一致率を見て決める」。上のダウンロードの承認が要る。
