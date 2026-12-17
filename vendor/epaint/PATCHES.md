# epaint 0.38.0 のローカル変更（§1.443）

更新基準: [egui 0.38 更新計画](../../docs/egui-0.38-update-plan.md) §1・§3・§4（2026-12-15）。
原本: crates.io `epaint` 0.38.0、archive SHA-256 `21e2d10b3623c6d8f717d1aade61137eda2a4c40d99d4ddb06395712d3a560ac`。
上流 commit: `21a8dcf42b84f2e8cbdcfd8b2b414488535d0d67`（`crates/epaint`）。
原本ファイル inventory は [upstream-provenance.json](../upstream-provenance.json)。
再取り込みは `python vendor/import-upstream.py --version 0.38.0 epaint`（既存の配置先は上書きしない）。

各節の「0.38.0 判定」が今回の採否。既存 mIV 差分は上流と重なる箇所も含めて維持し、
採否を変える箇所は明記する。旧版の設計・実行結果・レビュー・準備 graph の記述は履歴として残す。
それらを0.38での成功・合意へ読み替えない。今回の cargo・製品起動・実機検証は未実施。

## 原本（0.37 導入時の履歴）

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

- crates.io `epaint` 0.37.0 の registry 展開物を実ファイルで複製した。
  Cargo キャッシュのソースは編集していない。
- archive SHA-256: `97bac86ae3dde93fc3951e790951caea739ff39a6c89d909cdaf1d9278dbb1bd`
- `.cargo_vcs_info.json`: `emilk/egui` commit
  `7c0b40402271e8d40cda69f87cf3c2617c2e4382`、`crates/epaint`。
- `Cargo.toml.orig`、README、原本の standalone `Cargo.lock`、bench を保持。
  正規化済み `Cargo.toml` に既存 vendor と同じ独立 `[workspace]` だけを追加する。
  registry の完了印 `.cargo-ok` は同梱しない。

## 差分と理由

0.38.0 判定: 移植。単色 Mask の除外は上流未修正のため残し、末尾の render_settings・上流 tests と mIV 回帰をすべて接続する。

| 項目 | 分類 | 実装・根拠 |
| --- | --- | --- |
| 単色 bitmap のカラー判定 | (b・新規) v4.8.0 回帰修正 | `src/text/font_face.rs::FontCell::has_color_glyph` で Skrifa の `BitmapData::Mask` を除外する。EBDT の有無や画素の白さで色を推定しない。単色文字を通常の hinted/subpixel outline 経路へ渡し、`is_color: false` とテーマ・選択・無効状態の文字色を復元する |
| カラー字形 | (a) 本家を維持 | COLR、PNG/BGRA のカラー判定、`color_fonts` feature を維持する。フォント候補・fallback・tessellator は変更しない |
| Windows フォント回帰 | (b・新規) | `font_color_tests.rs`。7該当 face、Meiryo 対照、Segoe UI Emoji。字形の色分類・実画素・mesh 頂点色・override 色を5サイズ×3倍率で検査。フォント未導入は理由付きでスキップする。Windows + `color_fonts` で実行し、実アプリは起動しない |

vello_cpu 0.2.0 が使う glifo 0.3.0 は `BitmapData::Mask` を描かず outline へ進む。
従来のカラー経路も実際には白い outline を描いていたため、本修正で embedded mask の描画を
削除するものではない。epaint の通常 outline 経路で文字色を適用する。
新しい状態・worker・待機・画素判定は追加しない。

## 上流照合（2026-10-25）

0.38.0 判定: 移植。0.38 原本にも glyph_for_size(...).is_some() が残り、§1.443 は上流済みとして外さない。以下は導入時の照合記録。

[上流 main の font_face.rs](https://github.com/emilk/egui/blob/main/crates/epaint/src/text/font_face.rs)
（取得時 file blob `3f0374287272f3b17c91234d9b11b90ba61c25dc`）にも
`glyph_for_size(...).is_some()` が残っていた。
PR の `bitmap color` / `Mask glyph`、issue の `EBDT` / `font white` 検索では、
この不具合の修正は見つからなかった（検索範囲での確認）。
導入元は [#8492](https://github.com/emilk/egui/pull/8492)。
上流が単色マスクを同様に扱うようになったらローカル差分の撤去を検討する。

## 検証

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

```powershell
cargo test --manifest-path vendor/epaint/Cargo.toml --lib --features default_fonts,color_fonts
```

`default_fonts` は原本の lib テストにも必要。feature なしでは原本の
`text_layout.rs::unique_test_key` の cfg 不整合でコンパイルできない。
この既存テストの feature 問題は §1.443 の修正には含めない。
修正前7件失敗・修正後104件成功。本体 gate と残る検証の台帳は
[§1.443 検証記録](../../docs/section443-font-color-fix.md) を参照。

## ライセンス

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

宣言 `MIT OR Apache-2.0` を維持。原本 archive に本文がないため、既存 `vendor/egui` の
同名本文を byte 変更なしで同梱する。

| コピー元 | SHA-256 |
| --- | --- |
| `../egui/LICENSE-MIT` | `3fceb7b317f3c70451942b0e123723a2e250c7eaf970ce4b490a57a94c5588ff` |
| `../egui/LICENSE-APACHE` | `1ac50a5abd5cff5331d59928d83369b66b0099a88f0111dc2175526b3c666dec` |

## 0.38: test 専用の寸法 fixture（2026-12-15）

0.38.0 判定: 判断変更。非公開 ColorImage の寸法だけを模擬する API を test 専用 feature に隔離する（更新計画 §2.1）。

`miv-test-metadata-image` feature の時だけ `ColorImage::metadata_only(resolution)` を公開する。
画素は空、source_size は寸法と同じ。最大8000×8192等の寸法 fixture に実画素を確保せず、
寸法を小さくして検査を弱めない。本体は dev-dependencies からだけ有効にし、通常の製品 build
では有効にしない。この値は metadata 検査専用で renderer / GPU upload へ渡してはならない。

利用者の決定 (2026-12-15): 0.38の丸めの順序を受け入れ、補助フォントの縦1px程度のずれを許容する。vendorのepaintは変えない。
