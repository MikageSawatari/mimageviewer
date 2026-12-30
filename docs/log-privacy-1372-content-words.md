# §1.1372 段 A-2 中身で選ばれる語

2026-12-31。設計正本の §3.5・§3.6 の洗い出し。ソースのみを参照した。
段 C では、下表の語をログ引数にしない。型の登録をしない。
★ は既存のログに値または値から組み立てた説明が渡る箇所。
型や関数名は、段 C の機械検査と目視確認の手掛かりにする。

| ファイル | 型 / 関数 | 選び方・既存ログ |
| --- | --- | --- |
| `src/png_metadata.rs` | `AiToolKind`, `AiMetadata`, `ai_tool_name`, `model_param_keys_for_tool`, `comfyui_model_input_keys` | 画像内の生成メタデータからツール・ノード・項目を選ぶ。 |
| 同上 | `MetadataOrigin`, `ComfyPromptRole`, `ComfyPromptProvenance`, `UnresolvedInputSafety`, `UnresolvedInputSafety::label` | 生成情報の格納元、プロンプトの役割・由来・内容の判定。 |
| `src/ai/mod.rs`, `src/ai/classify.rs` | `ImageCategory`, `ImageCategory::display_label`, `classify_heuristic` | イラスト・漫画・3D CG・写真の分類。 |
| `src/ai/model_catalog.rs`, `src/ai/upscale_selection.rs`, `src/ai/upscale_slots.rs` | `auto_model`, `resolve_upscale`, `ImageCategory` を受ける候補選択 | 自動分類経由で選ぶモデル。モデルの決まった名前は §3.6 の許容項目。分類値そのものは渡さない。 |
| `src/ai/tagger.rs` | `TaggerCategory`, `TaggerCategory::as_str`, `TaggerTag` | 推論結果のタグと区分。 |
| `src/tag_dictionary.rs` | `AutoTagCategory`, `AutoTagCategory::as_str`, `TagDictionary::category` | タグ辞書から得られる区分。 |
| `src/auto_tags.rs`, `src/auto_tag_store.rs` | `AutoTag`, タグ名前・種別・区分、検索の一致結果 | 個別のタグを出さない。件数と処理成否を使う。 |
| `src/ai/detect.rs`, `src/ai/detect/ultralytics.rs` | `Detection`, 検出結果の class / label / 種別 | 画像から検出した対象の属性。ID が数値でも判定の種類を出さない。 |
| `src/ai/detector_catalog.rs`, `src/app/mask_detect.rs` | `DetectorFormat`, `DetectorShape`, `DetectorReadError::message`, `detector_catalog_report` | ★ モデル読取結果の組立済み診断行。モデルのファイル名・内容由来の分類は伏せる。 |
| `src/cover_auto_crop.rs` | `AutoCropDecline`, `AutoCropDecline::as_str`, `TwoPanelDecline`, `TwoPanelDecline::as_str`, `AutoCropLayout`, `AutoCropLayout::as_str`, `AutoCropMethod`, `AutoCropMethod::as_str`, `AutoCropSuccess::as_str` | ★ `thumb_loader.rs` の `auto cover:` 行。検出されたレイアウトと失敗の内訳。 |
| `src/cover_auto_crop/photo.rs` | `PhotoLikeReason`, `PhotoLikeReason::as_str`, `photo_like_reason` | ★ 上記の判定理由に含まれる撮影情報の有無。 |
| `src/cover_auto_sample.rs` | `PageAspectDecline`, `PageAspectDecline::as_str` | ★ `thumb_loader.rs` の `page-aspect` と `ui_dialogs/cover_crop.rs` のダイアログ診断。 |
| `src/ui_dialogs/cover_crop/automatic.rs` | `AutoDetection`, `decline_text`, `stop_text` | 自動検出の結果から UI 説明を選ぶ。 |
| `src/thumb_loader.rs`, `src/cover_auto_material.rs` | `AutoCoverSkip`, `AutoMaterial` と自動表紙判定理由 | ★ `auto cover material:`、perf `thumb/auto_cover_crop` の reason。処理の成否だけを残す。 |
| `src/video/spherical_metadata.rs` | `VideoSphericalProjection`, `VideoSphericalProjection::debug_name`, `VideoStereoLayout`, `VideoPanoramaTrigger` | 動画メタデータや形状からの判定。 |
| `src/panorama.rs` | `PanoramaTrigger`, 自動判定結果、`PanoProjection::label`, `short_description`, `description` | ★ `app.rs` の `[Pano] settle overlay uploaded` は投影法の label を渡す。投影を利用者が指定する経路もある。自動判定経路からの値は除く。 |
| `src/ui_music_timeline.rs`, `src/ui_music_spectrum.rs`, `crates/music-core/src/analysis.rs` | `pitch_class_name`, `TimelineKeyMode`, `key_mode_label`, `PitchDecision`, 音楽の調・ピッチ・分析結果 | 音源中身から選ぶ値。 |
| `src/exif_reader.rs`, `src/ui_metadata_panel.rs` | EXIF の値、`display_name`、メタデータの表示区分 | メタデータ項目の有無・値に基づく語。 |
| `src/pdf_loader.rs` | `interned_pdf_password` | 内容の分類とは別に、外からの文字列が静的寿命になる例。ログに渡さない。 |

操作の名前、内部状態、処理成否、利用者が選んだ操作の種類
（`MaskDetectTool::name` など）、GPU や形式の名前は正本 §3.4・§3.6 に従う。
画像や音楽の中身に応じて選んだ値と結び付く引数には個別に注意する。

## 名前から計算した整数

- ★ `app.rs` の `[Pano] uploaded`、`dropping stale high-res message`、
  `high-res worker reported failure` は `make_pano_cache_key(crc16_of_str(&source_key), ...)`
  の値を出していた。段 A-2 で元の `source_key` を伏せる形にした。
- ★ `ui_dialogs/task_window_diag.rs` の `layer_field` は egui ID の 64 bit 値を出していた。
  ID は文字列からも作られるので、段 A-2 で文字列化した ID の起動ごとの番号へ変更した。
- ★ `app.rs` の Retained AI / PDF 行の `color_ai_hash`、
  `app.rs`・`app/final_prepare.rs`・`app/final_prepare_budget.rs`・`app/prepared_edit.rs`
  の perf `params_hash` は `hash_adjust_color_ai_params` / `hash_adjust_final_params`
  から派生する。パスの CRC は含まないが、モデル・LUT・編集設定の識別値が入る。
  段 C で当該整数をそのまま書く必要性を確認する。
- `app/folder_scan.rs` と `app/folder_manual_order.rs` の
  フォルダ名・階層の fingerprint、`archive_cache.rs::path_hash`、
  `pdf_passwords.rs::path_hash`、`video/upscale/queue.rs` の data-dir ハッシュは
  内部の索引・鍵・ロックにも使う。保存や比較の計算は維持し、ログへ流す値には使わない。
- `tag_write_worker.rs` の `with_hash` は「#」付きのタグ表示文字列。
  名前なので通常の伏せ方を適用する。
- egui の viewport / layer / widget ID をログで扱う経路は、文字列由来の ID を
  数として残すことがないよう段 C で確認する。
