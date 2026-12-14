# 依存物の更新 — 2026-12-14 (v6.3)

backlog §1.1070 の記録。v6.1 の公開前の依存物の確認 (`check-dependency-updates.ps1`、2026-12-12) で見つかった更新のうち、
利用者が「v6.2 の公開直後に回す」と決めたもの (2026-12-12) を扱う。v6.2.0 の公開 (2026-12-14) の後、v6.3 の範囲で行った。
版・入力資産の同一性・変更点・検証の範囲を書き、公開・配布の完了記録ではない。作業ブランチは `chore/deps-1070`
(worktree `G:\home\mimageviewer-deps1070`、master `eaed35ede` から)。設計・検収は ClaudeCode。
取得 (PDFium・Rust toolchain・crates.io) は利用者の了承 (2026-12-14 夜、統括経由「ダウンロード進めてOKです。」) を得てから行った。

## 結果

| 依存物 | 更新前 | 更新後 |
| --- | --- | --- |
| Rust | 1.100.0 | 1.100.1 (`rust-toolchain.toml`、2026-11-27 公開の stable) |
| PDFium | `chromium/8179`, `160.0.8179.0` | `chromium/8206`, `161.0.8206.0` (2026-12-09 公開) |
| 通常 crate | master `eaed35ede` の Cargo.lock | `cargo update` の範囲で 60 件を上げ、3 件を加えた (下記) |

別扱い: egui 一式 (eframe・egui・egui-wgpu・egui-winit・epaint の 0.38) は §1.1071。mIV Sound の元 (EffeTune Mixwright、
2026-12-14 の確認で v0.22.0 がある) は派生版の作業。FFmpeg・LibRaw・ONNX Runtime・DirectML・VST3 SDK は 2026-12-14 の確認で最新。
手を入れている crate (`vendor/libmimalloc-sys`・`tantivy`、`crates/unrar-patched`) も最新。

## Rust 1.100.1

`rust-toolchain.toml` の `channel` を `1.100.1` にした。components (rustfmt・clippy) と profile (minimal) は変えない。
rustc `1.100.1 (20ddd0171 2026-11-25)`、cargo `1.100.1 (3acc79c0c 2026-11-05)`。

- 1.100.1 は 1.100.0 の patch release (2026-11-27 公開)。同梱のリリースノートの修正は、既存の `Iterator` 実装を型推論が認識できない退行への対応。
  mIV がその退行を踏んでいたか、生成コード・性能に差があるかは下の 9.5 の照合で見る。
- **リリース手順 9.5 (bench 回帰チェックと製品本体の生成コードの照合) が要る**: toolchain を上げたため。結果は下の「検証」。
- Susie の 32bit worker (`i686-pc-windows-msvc`): 1.100.0 と同じく i686 の target は入れていない。リリースでは今までどおり
  vendor の exe を使う (ソースが変わっていないことを確かめる、release-verification-records の v5.11.0 以降と同じ扱い)。

## PDFium

### 取得と資産の同一性

`gh release download chromium/8206 --repo bblanchon/pdfium-binaries --pattern pdfium-win-x64.tgz` で空のフォルダへ取得・展開し、
展開した内容をそのまま `vendor/pdfium/` に置いた (`setup-pdfium.sh` と同じ資産・同じ展開。置いた後に `diff -r` で全ファイル一致)。

| 対象 | bytes | SHA-256 |
| --- | ---: | --- |
| 公式 `pdfium-win-x64.tgz` (`chromium/8206`) | 4,136,978 | `6b24b1d1247e2471ef90042546ec8500bffc3d6948b03c367bc148e87dd45489` |
| `vendor/pdfium/bin/pdfium.dll` | 8,073,216 | `6cf559f7cfc9b780802a2416494b3b3043f67be8e09b08037a3b35e6a7002f8b` |

- アーカイブの SHA-256 は GitHub のリリース資産に記載の digest と一致した。
- DLL の FileVersion / ProductVersion はともに `161.0.8206.0`。

### 8179 との差

ファイル構成は 8179 と同じ。中身が変わったのは次だけ。

- `bin/pdfium.dll`、`VERSION` (`MAJOR=161`、`BUILD=8206`)、`PDFiumConfig.cmake` (`PDFium_VERSION` の行だけ)
- `include/fpdf_edit.h`: `FPDFPath_GetPathSegment()` のコメントだけ (返す handle の寿命の説明)。宣言は同じ。
- `licenses/zlib.txt`: zlib のヘッダの版の行 (`1.3.2.1, February xxth, 2026` → `1.4, November 4th, 2026`)。許諾の本文は同じ。

ほかの C API のヘッダ、`include/cpp/`、`lib/pdfium.dll.lib`、`LICENSE`、残りの `licenses/`、`args.gn` はバイト単位で同一。したがって:

- **API・ABI**: コードの変更は要らない。
- **ライセンス**: `python scripts/generate-pdfium-license.py` で作り直した `PDFIUM-LICENSE.txt` の差分は、先頭行の版
  (`160.0.8179.0` → `161.0.8206.0`) と zlib の版の行の 2 行だけ。`--check` は成功。内部部品の増減は無く、
  配布文書に帰属文を書く条件 (FreeType・IJG) も変わらない。

上流の変更 (8193・8206 のリリースノートの commit 一覧 `chromium/8179..chromium/8206` から、表示に関わりそうなもの):

- JBIG2 の generic region の復号を書き直した (白黒 8 画素をまとめて復号、算術復号を progressive decoder で実装、
  最適化あり・なしの行の復号を統合)。**スキャンした本の PDF でよく使われる形式なので、実機確認の一番の対象**。
- `cs` / `CS` 演算子で現在の色をリセットする (色空間を切り替えたときの塗り色)。
- 合成の `MultiplyAlpha()` / `MultiplyAlphaMask()` の BGRA を Highway (SIMD) に。
- グリフ描画 (`CFX_Face::RenderGlyph`) と AGG の座標の float の桁あふれの修正、FreeType の輪郭の点・輪郭数の上限の検査。
- HarfBuzz (688 commit)・Skia・zlib・brotli の更新。libjpeg の `Rewind()` の失敗の記録。`/Crypt` フィルタの扱いの修正。
- XFA・V8 まわり (mIV の PDFium は XFA / V8 なし)、テスト・ビルドの整理。

mIV の自動テストは描画結果の画素を比べないので、表示の確認は実機で行う (下の「未確認」)。

### vendor の置き場所と取り込み

`vendor/` は git 管理外。8206 の資産はこの worktree の `G:\home\mimageviewer-deps1070\vendor\pdfium\` にだけある。
`src/pdf_loader.rs` が DLL を `include_bytes!` で埋め込むので、ブランチを取り込んだ checkout で vendor が 8179 のままビルドすると、
`PDFIUM-LICENSE.txt` (8206) と埋め込み DLL (8179) が食い違う。About のテストが `generate-pdfium-license.py --check` で止めるので気付けるが、
取り込み時に次のどちらかで揃える。

```bash
# (a) 取り込む checkout で取り直す (上の SHA-256 と照合する)
bash scripts/setup-pdfium.sh
sha256sum vendor/pdfium/bin/pdfium.dll
# (b) この worktree から実体コピーする (junction にしない)
rm -rf vendor/pdfium && cp -r /g/home/mimageviewer-deps1070/vendor/pdfium vendor/pdfium
python scripts/generate-pdfium-license.py --check
```

`C:\home\mimageviewer_vendor_backup\` への退避は不要 ([ネイティブ依存物](native-dependencies.md) の「消えると再取得できないもの」に
PDFium は入っていない。再取得でき、上の SHA-256 で照合できる)。

## 通常 crate

`cargo update` (manifest の版の制約の中) で 60 件を上げ、3 件を加えた。外れた package は無い。
2026-12-12 の確認の 58 件から、2026-12-14 の確認では 60 件に増えていた。

全件: ab_glyph 0.2.32 → 0.2.33、accesskit_atspi_common 0.21.1 → 0.21.2、accesskit_consumer 0.39.2 → 0.39.3、
accesskit_ios 0.2.2 → 0.3.0、accesskit_macos 0.27.2 → 0.27.3、accesskit_unix 0.24.1 → 0.24.2、accesskit_windows 0.35.2 → 0.35.3、
accesskit_winit 0.34.2 → 0.34.3、ahash 0.8.14 → 0.8.17、allocator-api2 0.2.21 → 0.2.22、android_system_properties 0.1.6 → 0.1.7、
arrayvec 0.7.8 → 0.7.9、async-fs 2.2.0 → 2.3.0、async-process 2.5.0 → 2.6.0、async-signal 0.2.14 → 0.2.15、async-task 4.7.1 → 4.8.0、
autocfg 1.5.1 → 1.5.2、byteorder 1.5.0 → 1.5.1、calloop-wayland-source 0.4.1 → 0.4.2、cc 1.11.3 → 1.14.0、chrono 0.4.45 → 0.4.46、
clipboard-win 5.4.3 → 5.5.0、combine 4.6.9 → 4.6.10、find-msvc-tools 0.1.15 → 0.1.18、fontconfig-parser 0.5.8 → 0.5.9、
futures-lite 2.6.1 → 2.7.0、getrandom 0.4.3 → 0.4.4、image-webp 0.2.4 → 0.2.5、indexmap 2.14.2 → 2.15.0、memchr 2.8.3 → 2.8.4、
mio 1.2.5 → 1.2.6、moxcms 0.8.1 → 0.8.2、os_pipe 1.2.3 → 1.2.4、owned_ttf_parser 0.25.1 → 0.25.3、pin-project-lite 0.2.18 → 0.2.19、
polling 3.11.0 → 3.12.0、ppmd-rust 1.5.2 → 1.6.0、pxfm 0.1.30 → 0.2.2、r-efi 6.0.0 → 7.2.0、roxmltree 0.21.2 → 0.21.3、
rustc-hash 2.1.3 → 2.1.4、rustls 0.23.46 → 0.23.49、serde・serde_core・serde_derive 1.0.229 → 1.0.230、serde_json 1.0.154 → 1.0.157、
signal-hook-registry 1.4.8 → 1.4.9、simd_cesu8 1.2.0 → 1.2.1、siphasher 1.0.4 → 1.0.5、tokio 1.54.1 → 1.54.2、
tracing-attributes 0.1.31 → 0.1.32、tracing-core 0.1.36 → 0.1.37、turbojpeg 1.5.1 → 1.6.0、unicode-segmentation 1.13.3 → 1.14.0、
webbrowser 1.2.7 → 1.2.8、xcursor 0.3.11 → 0.3.12、yeslogic-fontconfig-sys 6.0.1 → 6.0.2、zerocopy・zerocopy-derive 0.8.65 → 0.8.66、
zune-core 0.5.3 → 0.5.4。

加えた package (同じ名前の古い版も lock に残る):

- itertools 0.16.0: `pdfium-render` 0.8.37 (版は同じ) が 0.15.0 から付け替えた。0.15.0 はほかの crate が使い続ける。
- windows-sys 0.101.0 と windows-link 0.101.0: `async-signal`・`dirs-sys`・`os_pipe`・`polling` が windows-sys 0.61.2 から付け替えた。
  0.61.2 はほかの crate が使い続ける。この 4 つは Linux / Unix 向けの依存 (accesskit・rfd の zbus、`tray-icon` → `dirs`、
  `arboard` → `wl-clipboard-rs` など) からだけ使われ、`cargo tree --target x86_64-pc-windows-msvc` には出ない (Windows 向けにはビルドされない)。

そのほかの依存の付け替え: ahash・const-random-macro・jobserver・sevenz-rust2・tempfile・uuid が getrandom 0.4.4 に、
fontconfig-parser が roxmltree 0.21.3 に、tracing-attributes が syn 3 に。simd_cesu8 が rustc_version を、tracing-core が once_cell を使わなくなった。

中身を見ておくもの (minor の更新、または 0.x の上位桁):

- `cc` 1.11 → 1.14 と `find-msvc-tools`: C / C++ の build script (`cmake` 経由を含む) の MSVC の探し方。
- `turbojpeg` 1.5 → 1.6: JPEG の復号。
- `pxfm` 0.1 → 0.2: `moxcms` (`image` の色管理) の数学関数。
- `accesskit_ios` 0.2 → 0.3、`r-efi` 6 → 7: iOS・UEFI 向けで Windows ではビルドされない。
- `rustls` 0.23.49: ring の既定の鍵交換の順が X25519 優先から SECP384R1 優先に変わった (`src/crypto/ring/mod.rs` の `ALL_KX_GROUPS`、3 つの組は同じ)。mIV の `ureq` (rustls-tls) は
  ring の既定の provider を使う (`ureq` 2.12.1 `src/rtls.rs`) ので、mIV の HTTPS (モデル・追加物の取得など) のハンドシェイクにも効く。
  対応する鍵交換の一覧は変わらず順だけなので、接続できなくなる変更ではない見込み (TLS 1.3 ではサーバが合わなければ選び直しを求める)。
  実際の接続と速さへの影響は未確認。
- `chrono` 0.4.46: crate の説明に保守終了の告知 (jiff・time への移行を勧め、RUSTSEC-2026-0543 を挙げる) が入った。
  mIV は chrono を直接使っておらず、`delharc` (LZH) と `pdfium-render` の依存として入る。advisory の中身は未確認で、
  上流の crate が移行するまでは mIV 側で外せない。

`ort` (ONNX Runtime) は対象に入っていない (`2.0.0-rc.15`・`api-24` のまま)。manifest の版の制約を超える更新
(`cargo update --verbose` の「behind latest」46 件) は今回の範囲外 (§1.903 の記録と同じ扱い)。

## 検証

どれも設計担当が run-heavy 経由で流した (Codex にはコンパイル・テストを流させていない)。製品のバイナリはエージェントが起動していない。

- `cargo check --workspace --all-targets --exclude mimageviewer-launcher --exclude mimageviewer-susie32 --exclude mimageviewer-susie-crash-plugin`:
  成功。更新した crate に関する非推奨の警告なし (出ている非推奨の警告は vendor の egui 0.37 の `Id::new`・`ImeEvent` で、前からのもの)。
- `python scripts/generate-pdfium-license.py --check`: 成功。`cargo fmt --all --check`: 成功。
- 警告の検査 (`python scripts/check_rust_warnings.py`): **不合格**。dead_code が 2 か所で計 6 件増えた
  (`src/app/native_video.rs` の `execute_video_presentation_host_effect`・`apply_video_presentation_switched`・`dispatch_native_video_key_event`、
  `src/ui_fullscreen.rs` の `close_detached_image_windows_by_ids`・`render_fullscreen_viewport`・`begin_page_turn_viewer_frame`)。
  6 つとも、基のコミット `eaed35ede` に入っている §1.463 Stage A (`450fc20b9`、2026-12-14) が本番側の呼び出しを `_owned` / `_with_cause` 等の版へ移し、
  テストからしか呼ばれなくなったもの (`git log -G` で確認)。依存の更新では変わらない。master でもこの検査は同じく不合格になる見込み
  (コードからの判断。master では流していない)。このブランチでは baseline を更新していない。
  (Rust 1.100.0 に戻して同じ検査を流す切り分けは、`ffmpeg-sys-the-third` の build script が 1.100.0 で STATUS_ACCESS_VIOLATION で落ちて完了しなかった。
  1.100.1 では 2 回とも成功しているので、判断には使っていない。)
- 本体 lib 全件 (`.\scripts\test-lib-full.ps1`、run-heavy `-FullTest`): **25,981 件中 25,979 件成功 / 2 件失敗 / 149 skipped** (1,423.4 秒)。
  - `debug_assert_audit::debug_assert_arguments_do_not_own_state_changes`: `src/app/detached_close.rs:104` の `debug_assert!(responsible.next().is_none(), ...)`
    (引数が状態を進める) を検出。この箇所も §1.463 Stage A (`450fc20b9`) で入ったもの。依存の更新とは関係しない。単独で流しても同じく失敗する。
  - `hq_model_addon::tests::hq_fake_server_real_identities_resume_install_and_corrupt_download_never_publishes`: この作業ツリーの `vendor/models` に
    `2xNomosUni_esrgan_multijpg_fp32_opset17.onnx` (§1.1072) が無かったため (共有の `C:\home\mimageviewer\vendor\models` から写したが、そこにも無い)。
    `C:\home\mimageviewer_vendor_backup\models\` から実体コピーした後は `test(/hq_model/)` の 27 件すべて成功。
- mimageviewer の統合テスト (`cargo nextest run -p mimageviewer -E 'kind(test)'`、ui_snapshot・PDF を含む): **510 件すべて成功 / 1 skipped**。
- リリース手順 9.5 (Rust を上げたため):
  - bench (`bench_search --docs 50000`、release、3 回): `check_bench_regression.py` で **回帰なし**。比率だけ超えた 5 件は絶対差 0.52 ms 以下の NOISE
    (en_ai_phrase・medium_jp_3・rare_jp_and・super_generic・unique_id)。baseline は更新していない。
  - 製品の生成コード: `CARGO_INCREMENTAL=0`・`CARGO_PROFILE_RELEASE_STRIP=false`・`CARGO_PROFILE_RELEASE_DEBUG=line-tables-only` で
    `cargo build --release -p mimageviewer --bin mimageviewer-core --target-dir target/core-sym --locked --offline` (25 分 46 秒)。
    PDB (`mimageviewer_core.pdb`) の関数の位置を `llvm-pdbutil dump --symbols` で引き、`llvm-objdump -d -M intel` でその範囲だけを逆アセンブルした
    (MSVC の dumpbin を使わなかったのは、前回 PDB を読めなかったため)。

    | 製品関数 | 命令数 | unpcklps / addps / divps | mulss / addss / divss |
    | --- | ---: | --- | --- |
    | `score_out_of_line` (Box) | 4 | 0 / 0 / 0 | 0 / 0 / 0 (vtable の +0x98 へ jmp) |
    | `score_out_of_line` (TermScorer) | 33 | 0 / 0 / 0 | 1 / 1 / 1 |
    | `Intersection::score` (Box, Box) (`impl$5`) | 39 | 0 / 0 / 0 | 0 / 3 / 0 |
    | `Intersection::score` (TermScorer, Box) (`impl$5`) | 72 | 0 / 0 / 0 | 1 / 4 / 1 |

    2026-10-28 の照合と命令数・数とも同じ。2 つの `Intersection::score` は `score_out_of_line` を呼ぶ (Box 版は `0x145d05c10`、TermScorer 版は `0x145d05c30`)。
    core の SHA-256 は `a5c54fd90b7a28363c7878ed3a32ad93108415eac19f57232af685309fba16f5`、PDB は `0f6bdb340d80a003c0e83f04282f8d4d33b56d9f370a7d6a4cceaa91aaf5eabf`。
- 独立レビュー (gpt-6.1-sol / xhigh、read-only、`05b8516dd` まで): P1/P2 なし、**ACCEPT**。P3 2 件 (Rust の公開日、windows-sys 0.101 の経路の説明) を `325cae852` で直し、
  レビューが挙げた rustls の鍵交換の順と chrono の保守終了を上の「中身を見ておくもの」に足した。
  レビューの照合: PDFium の全 49 ファイルを比べ、変更は記録どおり、DLL の export 471 件は名前・ordinal とも同一、import lib は同一。

## 未確認

- PDF の表示 (実機): mIV の自動テストは描画結果の画素を比べない。特に JBIG2 のスキャン PDF (上流で復号を書き直した)、
  色空間を切り替える PDF (`cs` / `CS` の変更)、文字の多い PDF、パスワード付き PDF。
- 配布ビルドの PE 検査 (release-checklist の build-dist の中で行う)。
- HTTPS の取得 (rustls の鍵交換の順の変更) の実際の接続。
