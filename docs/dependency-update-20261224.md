# 依存物の更新 — 2026-12-24 (v6.7)

backlog §1.1270 の記録。利用者の決定 (2026-12-24): PDFium と、`cargo update` の範囲の Rust の部品を v6.7 で上げる。
EffeTune (旧 §1.1271、[派生版の計画](effetune-fork-plan.md) §23)・egui 0.38.1 (§1.1272)・mimalloc (§1.1273) は v6.8。取得 (PDFium・crates.io) は同じ決定で了承済み。
版・資産の同一性・変更点・検証の範囲を書き、公開・配布の完了記録ではない。作業ブランチは `chore/deps-1270`
(worktree `G:\home\mimageviewer-deps1270`、master `b0346d51e` から)。作業は ClaudeCode。

## 結果

| 依存物 | 更新前 | 更新後 |
| --- | --- | --- |
| PDFium | `chromium/8206`, `161.0.8206.0` | `chromium/8230`, `162.0.8230.0` (2026-12-23 公開) |
| 通常 crate | master `b0346d51e` の Cargo.lock | 34 件を更新、2 件が外れ、1 件を追加 |

FFmpeg・LibRaw・ONNX Runtime (DirectML 版)・DirectML・VST3 SDK・Rust は 2026-12-24 の確認で最新。libavif は 1.4.2 が最新。
whisper.cpp 1.9.6 は、変更一覧に mIV の使い方へ効くものが見当たらず見送り。

## PDFium

| 対象 | bytes | SHA-256 |
| --- | ---: | --- |
| 公式 `pdfium-win-x64.tgz` (`chromium/8230`) | 4,169,186 | `87e9e231c61305fb571cd18e2fa19f9d95a2f3604bd2214a82153da9bfaebdfa` |
| `vendor/pdfium/bin/pdfium.dll` | 7,876,608 | `1e87882fd4e480fc1ced12d6fb5c1b39f0d920f00a228832422cc8bbc128cb8f` |

- アーカイブの SHA-256 は GitHub のリリース資産に記載の digest と一致した。DLL の FileVersion / ProductVersion はともに `162.0.8230.0`。
- C API: `fpdfview.h` に試験的な `FPDF_SetEntropySource` が増えた。既存の宣言の変更は `fpdf_annot.h` の改行だけ。mIV のコードの変更は要らない。
- 上流のビルドに Rust が必要になり (`args.gn` に `enable_rust = true`)、PNG の復号が Rust の実装に替わった。`libpng.txt` が消え、`brotli.txt`・`libyuv.txt`・
  `rust-library.html` が増えた。ほかに `revinfo.json` (使った上流の版の一覧) が増えた。
- 表示に関わりそうな上流の変更 (8218・8230 のリリースノートから): JPEG 2000 の画像の大きさの上限と、`ImageMask` + `JPXDecode` の扱い、ToUnicode の表の読み方
  (空の範囲を拒む・サロゲートの復号)、LZW の復号の無駄の削減、libtiff (fax) の不正な入力の拒否、フォントのデータの大きさの上限、FreeType・Skia・libyuv の更新。

### ライセンスの文書

`rust-library.html` (2.6 MB) は、同じライセンスの全文を crate ごとに繰り返している (全文 448 個、空白の違いを除くと 100 個)。
そのまま `PDFIUM-LICENSE.txt` に連結すると About の表示とファイルが 20 倍ほどになるので、`scripts/generate-pdfium-license.py` を直した。
HTML は文字だけにし、同じ全文は最初の 1 回だけ書いて、2 回目からは「(same text as: 最初の crate / ファイル名)」と書く。同じと見なすのは、空白以外が完全に一致するものだけ。
著作権表記・crate 名・URL・作者・ライセンス名は全部残る。`PDFIUM-LICENSE.txt` は 137 KB → 535 KB。

### vendor の置き場所と取り込み

8230 の資産は worktree の `vendor/pdfium/` にだけある。ブランチを取り込む checkout では、続けて次を行う
(8206 のままだと About のテストが止める)。junction にしない。

```bash
rm -rf vendor/pdfium && cp -r /g/home/mimageviewer-deps1270/vendor/pdfium vendor/pdfium
python scripts/generate-pdfium-license.py --check
```

## 通常 crate

`cargo update` (manifest の版の制約の中) の結果から、`ecolor`・`emath`・`epaint_default_fonts` を 0.38.0 に戻した (egui 一式は §1.1272 でまとめて上げる)。

全件: android-activity 0.6.1 → 0.6.2、async-io 2.6.0 → 2.7.0、bon 3.10.3 → 3.11.0、bon-macros 3.10.3 → 3.11.0、cc 1.14.0 → 1.15.0、erased-serde 0.4.11 → 0.4.12、fearless_simd 1.3.0 → 1.4.0、field-offset 0.3.6 → 0.3.7、httpdate 1.0.3 → 1.0.4、inventory 0.3.25 → 0.3.27、jni 0.22.4 → 0.22.5、jni-macros 0.22.4 → 0.22.5、jobserver 0.1.35 → 0.1.36、kurbo 0.13.1 → 0.13.2、libbz2-rs-sys 0.2.7 → 0.2.8、libc 0.2.191 → 0.2.192、ordered-stream 0.2.0 → 0.2.1、pxfm 0.2.2 → 0.2.3、rangemap 1.9.0 → 1.10.0、rustc-hash 2.1.4 → 2.1.5、rustix 1.1.6 → 1.1.7、siphasher 1.0.5 → 1.0.6、smallvec 1.16.6 → 1.16.7、thiserror 2.0.21 → 2.0.24、thiserror-impl 2.0.21 → 2.0.24、tokio 1.54.2 → 1.55.0、toml_edit 0.25.21+spec-1.1.0 → 0.25.22+spec-1.1.0、tracing 0.1.44 → 0.1.45、uuid 1.29.3 → 1.30.0、version-compare 0.2.1 → 0.2.2、zlib-rs 0.6.9 → 0.6.10、zune-core 0.5.4 → 0.5.6、zune-inflate 0.2.54 → 0.2.56、zune-jpeg 0.5.15 → 0.5.19。

外れたもの: android-properties 0.2.2、combine 4.6.10。加わったもの: windows-link 0.100.0 (Windows 向けの依存には出ない)。

中身を見ておくもの:

- `zune-jpeg` 0.5.15 → 0.5.19 (差分 約 21,000 行): `image` の JPEG の復号。通常 (baseline) の JPEG の壊れた符号を、エラーにせず 0 と見なして続ける変更がある。壊れた JPEG の見え方が変わり得る。
- `pxfm` 0.2.3: `moxcms` (`image` の色管理) の数学関数。
- `zune-inflate`・`zlib-rs`・`libbz2-rs-sys`: 圧縮の展開。
- `cc` 1.15: C / C++ のビルド。
- `tokio` 1.55・`smallvec`・`rustc-hash`・`uuid`・`thiserror`: 小さな更新。

## 公開済みの指摘の確認 (2026-12-24、OSV)

Windows 向けの 601 件を照合し、当たった 18 件 (重複を含む) の扱い。版を上げるには大きな移行が要り、今回の範囲外。

| 部品 | 指摘 | mIV での扱い (コードの検索) |
| --- | --- | --- |
| `zip` 2.4.2 | 展開関数・`ZipStreamReader`・AES の復号 | どれも使っていない (`deflate` だけを有効にし、項目ごとに読む) |
| `sevenz-rust2` 0.20.2 | 展開関数が保存先の外へ書ける | 展開関数を使っていない (`ArchiveReader` で項目ごとに読む) |
| `lopdf` 0.36 | 深い入れ子の PDF を読むと落ちる | 製品では EPUB → PDF の書き出しだけに使い、PDF を読み込んでいない |
| `libsqlite3-sys` 0.28 | 細工された DB と `-wal` を開くと、メモリの残りを読める | 自分で作った DB を開くのが普段の使い方。DB ごと差し替えられる人が相手の問題で、急ぎではない |
| `chrono`・`paste`・`rustybuzz`・`ttf-parser` | 保守の終了の告知 | 欠陥の指摘ではない。上流の移行を待つ |

## 検証

- `python scripts/generate-pdfium-license.py --check`: 成功。
- コンパイル: 成功。
- 関連テスト (メイン PC、`a9b6c73fa`、2026-12-24): 本体 lib の PDF・About・ライセンス・画像の復号・サムネイル・書庫など 3,651 件のうち 3,626 件が成功。
  失敗した 25 件はすべて RAW のテストで、作業フォルダに RAW の見本 (`vendor/raw-samples`) が無かったため。見本を置いて流し直し、25 件すべて成功。
- リモートと EPUB の worker のテスト: 256 件すべて成功。

## 実際の表示の確認 (2026-12-25)

- サブ PC2 の Claude が master `2ada6d2e9` の dev 版で見た結果: 文字・写真・図・CCITT のスキャン・JPEG 2000・字の多い日本語の PDF が、別のソフトで描いた見本と同じ中身で出た。拡大の後も細かい絵に替わり、続けて送っても白いページは出ない。落ちた・固まったことは無し。報告書は `C:\home\mimageviewer-subpc\v670-f\results\subpc2\report.md`。
  - 違いは 1 つ: 字の形を埋め込んでいない日本語の PDF で、「。」やかっこの辺りの字の間が見本と違う。代わりの書体の選び方の違いで、更新とは関係ない (次の項目)。
- 統括の比較: 新旧の `pdfium.dll` (8206 と 8230) を直接呼び、同じ PDF 7 つ・全 38 ページを 2 倍の大きさで描いて、1 画素の違いも無かった。パスワード付きの PDF も、開けた後の 4 ページが元の PDF と同じ絵だった。

- バージョン情報の「PDFium と内部部品のライセンス・著作権表記 全文」(約 13,000 行): サブ PC2 の Claude が、約 0.15 秒以内に本文が出て、最後まで引っかからずに送れることを見た。文字化けと途中切れは見つからなかった。枠が 4 行分しかなく読みにくい点は前からで、バックログ §1.1282。

## 未確認

- パスワード付きの PDF を、mIV の窓でパスワードを入れて開くこと (窓が出る所まではサブ PC2 の Claude が見た。入力はツールの決まりでできない)。mIV 側の処理は変えていない。

- About の「PDFium と内部部品のライセンス」を開いたときの重さ (本文が 4 倍になった)。
