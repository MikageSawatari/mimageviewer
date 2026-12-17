# egui 一式 0.37 → 0.38 更新の計画 (§1.1071)

- 版: 第3版 — 2026-12-15 (設計担当 ClaudeCode Opus 5.5)。第1版・第2版への独立レビュー (Sol xhigh、どちらも REVISE) を反映。反映の一覧は §12。
- ブランチ: `chore/egui-038-1071` (worktree `G:\home\mimageviewer-egui038`、基点 master `0736fb97f`)
- 正本の項目: [next-release-backlog.md](next-release-backlog.md) の §1.1071。前回の更新記録は [egui-0.37-update-plan.md](egui-0.37-update-plan.md)。
- 出どころの表記: 本書の事実は (a) コードの参照 (上流 crate の展開物と vendor の比較)、(b) 上流 CHANGELOG の記述、(c) 未確認 の 3 つに限る。実行時の挙動の観測は無い (エージェントは製品を起動しない)。

## 0. 結論

- **wgpu と winit の版は変わらない** (egui-wgpu 0.38 の依存は `wgpu = "30.0"`、egui-winit / egui-wgpu は `winit = "0.30.13"`。0.37 と同じ)。統括への wgpu の相談は不要。MSRV は 1.95 のまま。ただし epaint 0.38 の依存で**文字の解析・shaping・描画の crate が上がる** (`harfrust` 0.12.0 → 0.15.0、`skrifa` 0.44.0 → 0.49.0、`vello_cpu` 0.2.0 → 0.4.0。`Cargo.lock` と上流 `epaint/Cargo.toml` の比較)。ほかに `accesskit_winit` 0.34.0 → 0.34.2。§2.4。
- vendor の 5 crate (egui・eframe・egui-wgpu・egui-winit・epaint) の mIV 差分は、試しの 3-way merge (`git merge-file`、基点 = 0.37.0 原本、相手 = 0.38.0 原本) で **衝突 29 hunk** (egui 4 / eframe 10 / egui-wgpu 12 / egui-winit 2 / epaint 1)。残り 42 ファイルは自動で合わさる (意味の確認は要る)。0.37 の更新 (非表示処理の大改修) より小さい。
- 本体の最大の作業は **`ColorImage` の内部の非公開化** (#8714)。構造体の直書きの構築は約 10 か所 (grep の `ColorImage {` 103 件の大半は戻り値の型の宣言)、`.size` / `.pixels` の読み書きは多数 (コンパイラで確定する)。`ColorImage::new` / `.resolution()` / `.pixels()` / `.pixels_mut()` / `.with_source_size()` へ移す (`.size()` は 0.38 で既に非推奨)。寸法だけを模擬する空の画素の fixture は機械的に移せないので §2.1 で方針を決める。
- 上流の挙動の変更のうち、**複数ウィンドウ・IME・入力の所有に触れる 4 件**は §3 で 1 件ずつ採否を決める。方針は「この更新では mIV の今の挙動を変えない。上流の改善を入れるのは、mIV の今の挙動と矛盾しないことをコードで確かめたものだけ」。
- §1.1074 の P2 (× を押した後、同じ pass の中でカーソルが境界をまたぐと押下先が変わる) は **egui 側の欠陥で、0.38 でも直っていない** (`interaction.rs` の差分は doc コメント 1 行だけ)。本ブランチの **段 2** として、段 1 (版の更新) と別のコミットで直す (§5)。段 2 だけを外せる形にする。
- §1.1031 (数値欄の確定) は今回入れない (統括の指示)。

## 1. 取得元と照合

- 取得元: crates.io (`https://static.crates.io/crates/<name>/<name>-0.38.0.crate`)。各 `.crate` の SHA-256 を crates.io API の `checksum` と照合して一致 (2026-12-15)。

| crate | SHA-256 (0.38.0 `.crate`) |
| --- | --- |
| egui | `e31ec8afef9124ff0d878187fc02023e61af8823e328bbefd4a4c2b112ca438b` |
| eframe | `3b97e2e4b2c3b6322927d71869d13046eccaf0e7c8dd6f41da503a4d5aca5278` |
| egui-wgpu | `aa5855839e41b3c9728fe509daa35e0c4f765216d60f93eef9c5b48290eaf63e` |
| egui-winit | `716ad746afba4b2d6ce5983692f33289f0b2d262fcf9a6ba08f10a420c0aa8bf` |
| epaint | `21e2d10b3623c6d8f717d1aade61137eda2a4c40d99d4ddb06395712d3a560ac` |

- `.cargo_vcs_info.json` の上流 commit: `21a8dcf42b84f2e8cbdcfd8b2b414488535d0d67` (0.37.0 は `7c0b4040…`)。
- CHANGELOG は上流 GitHub `emilk/egui` のタグ `0.38.0` の `CHANGELOG.md` と `crates/*/CHANGELOG.md`。
- vendor の取り込みは既存の方式に従う: 原本を byte 保存で置き、`vendor/upstream-provenance.json` の版・SHA-256・ファイル一覧を 0.38.0 に更新し、`vendor/import-upstream.py` の版の固定 (`0.37.0`) を引数化する。epaint は今の provenance に無い (§1.443 で別記録) ので、同じ記録へ加える。
- vendor に入れない (crates.io のまま上がる) 同じ一式: emath・ecolor・epaint_default_fonts・egui_system_font_provider・egui_kittest・egui_glow (vst3-host-tester だけが使う)。

## 2. 上流の変更と mIV への影響

### 2.1 破壊的な API 変更 (本体・vendor の新規ファイルの書き換えが要る)

| 上流の変更 | mIV への影響 | 方針 |
| --- | --- | --- |
| `ColorImage` の内部を非公開 (#8714) | 本体の直書きの構築約 10 か所・読み書き多数。移行先は `.resolution()` (`.size()` は 0.38 で非推奨、警告 0 を保つため使わない)。vendor の mIV 新規ファイル (`egui-wgpu/src/display_color.rs`・`renderer.rs`・`winit.rs`・`capture.rs`、eframe `wgpu_integration.rs`) も `.pixels` を使う | 機械的に置き換える。0.38 には所有権を取り出す API (`into_pixels` 相当) が無い。本体で `raster.pixels` 等を move している箇所は mIV 独自の型が大半 (grep では `ColorImage` の move は未確認)。`ColorImage` から Vec を取り出す必要が出たら、複製で済ませず epaint に `into_pixels(self)` を足す mIV 差分 1 件で受ける (大きな画像の複製を毎フレームに足さないため。§1 の取り込み時に PATCHES.md へ記録) |
| 寸法だけを模擬する `ColorImage` (非ゼロの寸法 + 空の画素) | `src/gpu_lanczos.rs` の `metadata_only_texture` (最大 8000×8192)、`src/ui_fullscreen/display_basis_tests.rs::image_metadata`、`src/ui_fullscreen/page_turn/material_budget_tests.rs::metadata_texture`。0.38 の `ColorImage::new` は寸法と画素数の一致を assert する | 実際の画素を確保しない・検査の寸法を縮めない。**epaint に test 専用の feature `miv-test-metadata-image` を足し、`ColorImage::metadata_only(resolution)` (画素は空、`source_size` は寸法) を出す mIV 差分 1 件**。本体は `[dev-dependencies]` からだけこの feature を有効にする (既存の `eframe/miv-test-script-window-witness` と同じ形。通常のビルドには入らない)。この値を renderer へ渡さないことを doc に書く |
| `UiBuilder::sizing_pass` が `bool` → `Option<bool>` (上流 `ui_builder.rs`) | vendor・本体で `builder.sizing_pass = true` を使っていればコンパイルエラー | `.sizing_pass()` (メソッド) か `Some(true)` |
| `TextureMeta::size` → `resolution` | 本体・vendor の texture の寸法の読み | 置き換え |
| `epaint::Primitive::Clear` の追加 (`Shape::Clear`、EmbeddedView 用) | 本体の網羅 match (例 `src/gpu_lanczos.rs` の primitive の match) がコンパイルエラー | mIV は `Shape::Clear` を作らない。match の腕は、その match の目的に合わせて上流の意味 (矩形を透明で消す) で扱う。黙って無視する腕にしない (到達しないなら `unreachable!` ではなくテストで固定できる扱いを選び、理由を書く) |
| `CollapsingHeader` が atoms を取る (#8780) | `RichText` / `&str` は `IntoAtoms` で通る見込み (未確認) | コンパイラに従う |
| `Style::compact_menu_style` の削除 (#8909) | 本体の使用は grep で 0 件 | 無し |
| `Visuals::striped` の非推奨化 | 本体の使用は grep で 0 件 | 無し。ただし非推奨の警告が増えたら `scripts/check_rust_warnings.py` の基準で 0 件に保つ |
| `PlatformOutput::embedded_views`、`FrameInfo`/`CreationContext::embedded_views`、`App::output_hook` の追加 | mIV が分解代入で `PlatformOutput` を全 field 列挙していれば追加が要る | field を足す。`EmbeddedView` は使わない |
| `eframe::NativeOptions::dispatch_timers_before_paint` の追加 (既定 true) | §3.1 | §3.1 |

### 2.2 挙動・見た目の変更 (スナップショットと実機確認の対象)

| 上流の変更 | mIV への影響 (コード読み) | 方針 |
| --- | --- | --- |
| CJK 字形の上下位置の修正 (#8804)、システムフォントの全角形・CJK 句読点の欠け (#8849) | 日本語の文字が縦に動く・今まで出なかった全角記号が出る。ほぼ全スナップショットが変わる見込み | 採る (上流の不具合修正)。スナップショットを目で確かめて更新し、切れ・はみ出しが無いことを見る |
| single-line `TextEdit` の文字の縦中央 (#8993)、文字の pixel 吸着 (#9000) | 検索欄・名前変更などの文字が 1px 前後動く | 採る。IME の preedit の位置と候補窓の位置を実機で確認してもらう (§7) |
| atoms の中の文字の配置 (#8997)、inline code の見た目 (#8872) | ボタン・ラベルの文字位置 | 採る |
| `Grid` が `GridStyle` / cell margin を持つ (#8981・#8987・#8989) | `GridStyle::striped` の既定は false。cell margin は `item_spacing` から作り、合計の間隔は同じ (`grid.rs::cell_margin_from_spacing`)。見た目は変わらない見込み | 採る。変わっていたらスナップショットで理由を調べる |
| 縦横の resize 線とスクロールバーの hover の強調を遅らせてフェード (#8902) | スクロールバーの hover 表示が遅れる。mIV の一覧スクロール (自前の offset 管理) の位置計算には触れない | 採る。スクロールバーの見た目を実機で確認してもらう |
| **`Spacing::default().item_spacing` が `vec2(8.0, 3.0)` → `vec2(8.0, 4.0)`** (0.37 `style.rs` → 0.38 `style/spacing.rs:117`。**CHANGELOG に記載なし**。段 1 の UI スナップショットで見つけた) | 縦に並ぶ部品ごとに 1 px 伸びる。実際の画面でも同じだけ伸びる。段 1 の 1 回目の ui_snapshot は 317 件中 218 件が変わり、環境設定などの 9 枚は内容が描画領域の下端に届いた | §3.5。mIV 側で 0.37 の値に戻す |
| `request_focus` が既にフォーカスを持つ widget では IME を中断しない (#8885) | §3.3 | §3.3 |
| egui-winit の IME 候補位置の送り直しを「変わったとき・失ったかもしれないとき」だけに | §3.3 | §3.3 |
| `WindowEvent::Moved` で再描画しない (#8947) | §3.2 | §3.2 |
| 子 viewport が root の `transparent` を継承 (#8963) | mIV の root は `transparent` を指定していない (本体の grep で `with_transparent` 0 件)。継承しても `None` のまま | 採る。影響なし |
| surface の大きさを `surface_size(window)` で取る (iOS 用、#8840) | Windows では `inner_size` と同じ (`egui-wgpu 0.38 winit.rs::surface_size` は `cfg!(target_os = "ios")` のときだけ `outer_size`)。mIV の §1.395 surface 寸法制約 (`window_size_limit.rs`) と同じ場所 | 採る。§1.395 の制約の後で使う順序を保つ |
| surface の作り直しで古い surface を先に drop (DirectComposition は 1 窓 1 target、#8963) | mIV の動画 native presenter は eframe の surface とは別の D3D11 経路 (未確認、取り込み時に確かめる) | 採る |
| immediate viewport の `about_to_wait` で event loop context を有効に (#8832) | mIV の `run.rs` は既に `about_to_wait` 全体を `with_event_loop_context` で包んでいる (衝突 hunk の mIV 側)。同じ修正を mIV が先に持っている | mIV 側を残す |
| immediate viewport の `ViewportCommand::Screenshot` (#8743) | mIV の capture 差分と同じ関数 | 両方を合わせる |
| kittest の `Harness::run` が単一 pass のフレームまで待つ (#8926) | `request_discard` を毎フレーム出す UI のテストが `max_steps` で失敗し得る | 失敗したらテストの UI が毎フレーム discard していないかを調べる。テストの期待を弱めない |

### 2.4 文字の crate の更新 (harfrust・skrifa・vello_cpu)

- epaint 0.38 は shaping (`harfrust`)・フォントの解析 (`skrifa`)・字形の描画 (`vello_cpu`) の版を上げ、`font_face.rs` の shaper の保持構造も変えた (上流 `font_face.rs`)。
- 影響: 文字の見た目の差分を §2.2 の列挙済みの修正だけに帰属させられない。スナップショットの変化は「§2.2 のどれか、または文字の crate の更新」と書き、どちらにも説明できない変化 (欠け・重なり・幅の大きな変化) は不具合として調べる。
- §1.443 の差分は `skrifa::bitmap::BitmapData::Mask` を使う。skrifa 0.49 で型が残っているかはコンパイルで確かめる。`font_color_tests.rs` (Windows の実フォント 7 face の色分類・mesh 頂点色) を必ず流す。
- ライセンス: どれも MIT OR Apache-2.0 で、配布物の同梱の扱いは変わらない見込み (未確認、`Cargo.lock` の更新後に `cargo metadata` で確かめる)。

### 2.3 不具合修正で mIV が恩恵を受けるもの (採る、確認は通常の回帰で)

`Sides` の重なり (#8783)、U+202F/U+2007 で改行しない (#8845)、`DragValue` の Escape (#8924。mIV の §1.445 の `drag_value.rs` 差分と同じファイル、自動で合わさる)、`CompletionPopup` (#8901・#8932)、Window の title bar のアイコン (#8929) と title bar ドラッグの `current_pos` (#8955。mIV の §1.728 resize grip と同じファイル、衝突 3 hunk)、フォントの初回前 panic (#8954)、zoom の初回 content_rect (#8892)、glyph rasterizer の高速化 (#8789)。

context menu の再右クリック (#8925) は一括採用から外す。
**リリース済みの挙動を保つため、#8925 の再右クリックの開き直しを戻す (統括判断 2026-12-15)。** 開いているメニューの持ち主をもう一度右クリックすると、0.37 と同じく閉じる。上流の新しい挙動に合わせるかは、必要になったときに別件として相談する。
pristine `containers/popup.rs` の0.37→0.38差分は3点で、`just_opened` の導入、Memory
`Bool(true)` による再open時の同値の更新、close用の押下所有判定の置き換えだけだった。
これらだけを戻し、`was_open_last_frame` による0.37の所有・close判定を保つ。
singleline TextEditに限らず、`Response::context_menu` / `Popup::context_menu` /
`container_context_menu` 等のMemory `Bool(true)`経路全体に効く。初回右クリックは開いたまま、
既に開いているownerへの再右クリックは閉じる。0.38では後者が同位置または新位置での開き直しに
変わっていた。popup自身が押下を受ける場合、owner外のクリック、項目左クリック、Escapeの既定closeは
変えない。mIV側のguard・追加close・遅延は足さず、他の上流修正とローカル差分は保持する。
`vendor/egui/PATCHES.md` に記録し、実Contextでのpopup回帰8件を追加した。コンパイル・実行は統括runner待ち。

#### #8892: 起動直後の zoom と最初の描画領域

**統括判断 2026-12-15: 上流の修正を受け入れる。** 0.37 は、保存した UI 倍率が1倍でない起動で、最初の入力に対するレイアウトを仮の `10000×10000` を倍率で割った領域で組んでいた。0.38 は backend が渡した実際の領域を使う。この不具合を戻す理由はなく、vendor の追加差分は置かない。

根拠: 原本 0.37 `egui/src/input_state/mod.rs:347` の仮領域と `context.rs:479` の旧入力を使う zoom 補正、原本 0.38 `egui/src/context.rs:486` の初回だけ今回の `RawInput.screen_rect` を使う補正。mIV は `src/lib.rs:2391` → `src/settings.rs:326` で creator 内から保存倍率を適用する。通常の描画後の倍率変更は両版とも直前の領域を旧倍率÷新倍率で補正し、次の native 入力で実際の client サイズから求めた論理領域を受け取る。

**初回 rect の利用・保持と回避の監査 (修正11回目、ソース確認のみ)**

`src/` の dialog / window / panel と native presenter、`crates/musicvideo-editor`、起動通知と倍率回帰を検索し、本番とテスト、native window geometry と egui content area を区別して読んだ。基本検索は `content_rect|screen_rect|default_pos|default_size|default_height|inner_rect|outer_rect`、保存・初回分岐の検索は `first.*(frame|pass)|initial.*(size|rect)|cumulative_frame_nr|frame_counter|10000|10_000|placeholder|default.*viewport|skip.*frame|request_discard|is_sizing_pass` と「初回・最初・巨大・異常」。`src/ui_dialogs/**/*.rs` 全体と下表の同等入口を含む。`to_screen_rect` 等の画像内座標変換と、既存 sizing / font 更新用 pass は初回 viewport の回避と混同しない。

本番側では、旧 `10000/zoom` を前提にした撤去対象は見つからなかった。一方、**テストに旧回避を残す空の priming が3箇所ある。指示により撤去せず、統括判断待ちとする。** 本監査はコンパイル・実機・比較 PNG の確認を示さない。

| file:line | 利用・保持・分岐の根拠 | 判断 |
| --- | --- | --- |
| `src/lib.rs:2014`、`:2854` | 保存DB / CLIの native サイズを復元・検証。content areaを保存・補正しない | 0.38でも正しい |
| `src/settings.rs:332` | OS DPIのみのwindow geometryと、UI zoom込みのegui pointsを相互換算 | 0.38でも正しい。#8892の回避ではない |
| `src/app.rs:69720`、`startup_window_geometry.rs:23`、`:139` | HWNDのDPI・work areaによる復元サイズのfitと、可視化commit後の最大化。OS観測とcommandのframe境界 | 0.38でも正しい。最初のcontent_rectを捨てる処理ではない |
| `src/monitor.rs:120`、`src/app.rs:69841`、`:93842` | nativeのwindow / client矩形、ViewportInfoの実window outer / innerと最大化前restore geometryを採取・保存 | 0.38でも正しい。仮content areaを保存しない |
| `src/app.rs:112180` | `cumulative_frame_nr()>0` は起動後cleanupの開始条件。rect / zoomを読まず、補正しない | 0.38でも正しい |
| `src/ui_fullscreen.rs:29862`、`:30205` | `!need_show` は新規native viewportの配置完了前にrender probeを記録しない所有境界。対象はouter_rect | #8892非依存。維持 |
| `src/app.rs:76253`、`src/app/detached_placement.rs:493` | 800×600のnative既定サイズとHWND由来candidateの比較 | #8892非依存。detached reworkの所有であり今回の撤去根拠なし |
| `src/video/native_presenter/render_core.rs:12514`、`:12606`、`:16023` | overlay物理寸法÷実効PPPを毎回RawInputへ渡す。独立Contextのzoomは1 | 0.38でも正しい |
| 同 `:2251`、`:24958`、`:27796`、`overlay_draw.rs:9312` | 不可視・非interactiveのArea sizing、前passのobstacle登録を待つ検査 | #8892非依存。維持 |
| `crates/musicvideo-editor/src/lib.rs:168`、`:256` | native builderの1280×820。保存zoom復元・初回content area保存・巨大rect判定はない | #8892回避の分岐なし |
| `src/ui_dialogs/mod.rs:130` | 前回Areaサイズと今回の実測差によるdiscard。viewport / font / content変更全般に作用し、前回Areaがない初回は条件不成立 | 0.38でも正しい。旧初回rectの回避ではない |
| 同 `:253`、`:311` | 毎passの本文予算、worker noticeの現在viewport由来default位置・高さ | 0.38でも正しい |
| `src/ui_dialogs/first_setup.rs:89`、`whats_new.rs:97`、`src/ui_previous_run_notice.rs:29`、`:81` | 現在viewportから初期位置・サイズ・毎pass最大サイズ・本文高を決定 | 0.38でも正しい。最初の誤rectをseedし得た利用側で、誤りへの補正ではない |
| `src/ui_dialogs/content_restore.rs:120`、`:131`、`:156` | viewport由来geometry。過去のModal→Window変更はavailable_heightと自然高の縮小循環への対処 | 0.38でも正しい。#8892とは別問題 |
| `src/ui_composition_editor.rs:128`、`:258`、`:415` | 初期geometry、最大サイズ・constrain、確認Modalの予算とtooltip境界 | 0.38でも正しい |
| `src/ui_dialogs/cover_crop.rs:872`、`:885` | Initial状態の一度だけcurrent_pos / fixed_sizeで旧開窓geometryを置換し、UserManagedへ移行 | 0.38でも正しい。最初のrectを無視・棄却する処理ではない |
| 同 `:296`、`:874` | 256〜2048のdecode資源上限、padding / scrollbar変更を補償する画像幅 | #8892非依存。維持 |
| `src/ui_dialogs/favorites_editor.rs:430`、`:560`、`:1659`、`preferences.rs:3893`、`:4522`、`preferences/pages.rs:3484` | 現在viewportからsafe / default / min / maxを算出 | 0.38でも正しい |
| `src/ui_dialogs/thumb_quality.rs:47`、`:640` | 小画面のmargin、preview referenceの区別、default / min / max / constrain | 0.38でも正しい。巨大初回geometryの判定なし |
| `src/ui_dialogs/vst3_manager.rs:144`、`:176`、`:590` | 保存位置を現在viewportへclamp。drag終了または保存位置clamp時に実際位置を保存 | 0.38でも正しい。通常の画面外位置復帰 |
| `src/ui_dialogs/agent_integration.rs:1226` | opening frameの開始キーを確認 / 取消へ二重適用しない | 0.38でも正しい。geometry待ちではない |
| `src/ui_dialogs/sidecar_restore.rs:17`、`user_upscale_models.rs:465` | invisible sizing passを表示・利用者操作として扱わない | 0.38でも正しい |
| `src/ui_depth_export.rs:79`、`:96`、`:131` | phase変更時の既存Areaサイズ更新。初期・restoration・progressは対象外 | 0.38でも正しい。巨大初回rectの補正ではない |
| `src/ui_flipbook/export.rs:366`、`:430`、`:547` | viewport制約、format変更 / footer高さ変更で再layout | 0.38でも正しい |
| `src/ui_helpers.rs:1293`、`src/ui_folder_pane.rs:42`、`:76`、`src/cvd_sim.rs:448` | tooltip幅は毎pass制限。Panel幅は保存ratioを所有し、利用者resize時だけ保存。indicator rectも現在pass単位 | 0.38でも正しい。仮初回領域への特別扱いなし |
| `src/app/tests/startup_notices.rs:1288` | native PPP=1、zoom未変更でlogical1093×614。通知closeとversion acknowledgmentの回帰 | 0.38でも正しい。倍率別の表示領域fit検査ではない |
| 同 `:1289`、`:153`、`:368`、`:886` | font登録後returnは更新・Window収束、倍率変更はviewer終了と通知所有の検査 | #8892の巨大rect回避ではない。維持 |
| `src/ui_main.rs:30326` と明示zoom回帰 `:10221`、`:10349`、`:10755`、`:39084`、`:39249`、`:41955` | 前者は固定fractional丸め条件。後者はnative DPIとは別にuser zoomを変更し、次のcached input rectも更新 | 0.38でも成立。固定DPI fixtureと区別 (§8) |
| `src/ui_fullscreen/display_basis_tests.rs:703`、`:1066`、`:2200` | 旧fractional初回viewport回避の空priming。現在は直後の実描画helper自身がnative DPIとrectを最初から渡す | **旧回避の撤去候補。未変更、統括判断待ち** |
| 同 `:1321`、`:2069` | 前者は次の計算がrun_passせずctx PPPを読む。後者は次の描画helperが現在native PPPを再利用 | PPP seedの役割が残る。単純撤去不可、未変更 |
| 同 `:923`、`:1230`、`:1473`、`:1680`、`:1839`、`:1989`、`:2298` | 既定zoom=1のContext初期化 | #8892回避と断定できず、一括撤去しない |

通常のdialog geometryの残りの検索hitも、現在viewportからの初期値算出または毎passの制約で、上表の例外以外に初回巨大rectを拒否する処理はなかった。以下の `src/ui_dialogs/` 以下の行も、すべて「0.38でも正しい通常geometry」と判断した。

| file:line (`src/ui_dialogs/` 以下) | file:line (`src/ui_dialogs/` 以下) |
| --- | --- |
| `about.rs:188,197,198`、`agent_integration.rs:1158,1162,1164,1237,1241` | `archive_cache_manager.rs:66,67,100,101,274`、`archive_convert.rs:1898,1942,1946,1952` |
| `asr_addon.rs:239,243,245`、`auto_tag_delete.rs:272,273` | `auto_tag_job.rs:154,156,160`、`cache_creator.rs:53,59,72` |
| `cache_manager.rs:41,51`、`caption_delete.rs:247,248` | `caption_job.rs:621,623,627`、`clear_history.rs:129` |
| `clipboard_capture.rs:264,385`、`collections.rs:3899,4173,4752,5330` | `context_menu.rs:255,256,257`、`context_shortcuts.rs:510,511,542,544` |
| `depth_addon.rs:411,419,421`、`editing_addon.rs:317,322` | `epub_convert.rs:914`、`export_batch.rs:82,88,92,540,546,548` |
| `fav_add.rs:120,129`、`file_organize.rs:151,228,315` | `folder_order_reset.rs:23,28`、`hq_model_addon.rs:245,252,254` |
| `image_combine.rs:1182,1193,1194`、`mangajanai_addon.rs:773,777,779` | `metadata_cleanup.rs:175`、`name_part.rs:172,180` |
| `network_data_dir_notice.rs:117,118,125,128`、`omitted_entries.rs:39,40` | `open_folder.rs:30,39`、`pdf_password.rs:20,29` |
| `preferences.rs:476,3929,3930,4536,4537`、`quick_folder_missing.rs:30,37,40` | `ref_board.rs:257,260,262`、`ref_board_settings.rs:263,264,266` |
| `rename_migration_recovery.rs:36`、`sana_colorize_addon.rs:382,386,388` | `settings_incompatible.rs:89`、`settings_restore.rs:423,442,444,1206,1288,1355,2539,2872,2873,2875` |
| `smart_folder_editor.rs:439,504,644,650,651`、`stats_dialog.rs:40,49,55` | `tagger_addon.rs:416,424,426`、`tag_apply.rs:109,116,118` |
| `tag_editor.rs:38,50`、`thumb_quality.rs:41,59,62,64,84,648,655,656` | `thumb_quality_fullscreen.rs:36`、`transcript_delete.rs:224,225` |
| `transcript_job.rs:463,465`、`trt_install.rs:256,257,262` | `update_notice.rs:62,68,70`、`user_upscale_models.rs:510,514` |
| `video_upscale.rs:191,348`、`vlm_addon.rs:547,551,553` | `image_combine/reopen.rs:184,234,235,236,240` |
| `preferences/operation_script.rs:136,149`、`preferences/pages.rs:3486,3493,3562` | `mod.rs:317,322,711,712,714` |

`ui_dialogs` 以外の同等入口も、下記は通常の初期値 / 毎pass制約であり、旧初回領域の回避ではない。

| file:line | 判断 |
| --- | --- |
| `src/ui_image_folder_zip.rs:48,59,60`、`src/ui_adjustment_panel.rs:156,159,16200,16204,16293,16297` | 0.38でも正しい |
| `src/ui_text.rs:3641,3657,3658,3752,3753,3767,3768,3852,3868,3869,4047,4062,4063,4363,4379,4380,4952,4967,4968` | 0.38でも正しい |
| `src/ui_main.rs:634,636,642,643,658,12938,15520,15525`、`src/tray_integration.rs:631,637` | 0.38でも正しい |
| `src/app/folder_targets.rs:378,382`、`src/app/mask_detect.rs:1175,1215,1233`、`src/global_search_ui/everything/ui.rs:217,221` | 0.38でも正しい |

## 3. 複数ウィンドウ・IME・入力の所有に触れる変更の採否

### 3.1 `dispatch_timers_before_paint` (Windows の touchpad の慣性スクロール、#8938)

- 上流: `RedrawRequested` の処理の前に、スレッドの全窓の `WM_TIMER` を最大 16 件 `PeekMessageW`/`DispatchMessageW` で配る (既定 true)。理由は touchpad の慣性が `WM_TIMER` で生成され、連続描画中に飢えるため。
- mIV: 同じ UI スレッドで `SetTimer` を使う独自窓がある (`src/clipboard_capture/popup.rs`、`src/ref_board/board_native.rs`、`src/auto_tag_upgrade_window.rs`)。これらの wndproc が `window_event` の中 (winit の再入の中) で走るようになる。また §1.919 の入力時刻の所有 (`egui-winit/src/input_clock.rs`・`native_pointer_time.rs`) と native 入力の登録 (`eframe/src/native_window_input.rs`) は wndproc の時点を前提にしている。
- 判断: **この更新では `false` にする** (mIV の `NativeOptions` 構築で明示。0.37 と同じ挙動)。再入する場所が増える変更を、版の更新と同じ差分に混ぜない。慣性スクロールの改善は別項目として起票を統括へ提案する (再入の監査と touchpad の実機確認が要る)。
- 検討した簡素化: 「上流の既定のまま入れて、問題が出たら切る」は、まれでない通常の操作 (touchpad のスクロール中のクリップボード popup のタイマー) で再入の順序が変わるため採らない。

### 3.2 `WindowEvent::Moved` で再描画しない (#8947)

- 上流: 窓の移動では新しいフレームを作らない (compositor が前のフレームを新しい位置に出すため)。
- mIV: `ViewportInfo::outer_rect` をフレームの中で読む処理がある (`src/app/detached_placement.rs`・`detached_window_manager.rs`・`detached_activation.rs`、`src/startup_window_geometry.rs`、`src/monitor.rs`、`src/video/native_presenter/overlay_draw.rs` ほか。本体で 151 か所)。窓を動かしただけで次のフレームが来ないと、位置の保存・モニタの判定・画面座標で置く popup がその次の入力まで古い位置のままになる。detached の placement (提案書 BA-6) に関わる。
- 判断: **egui-winit に `Moved` を再描画の側へ戻す mIV 差分を 1 件置く** (0.37 と同じ挙動)。これは「今の挙動を変えない」ための差分で、症状パッチではない (新しい guard・遅延・再試行を足さず、上流が外した分類を元に戻すだけ)。PATCHES.md に理由と、上流に合わせる場合の前提 (位置を読む処理が `Moved` の事実を自分で受けるようになったら撤去) を書く。
- detached-rework-plan §2 との関係: viewport の生成・placement の保存先・時間窓のどれも変えない。§11 に記録する (§6)。

### 3.3 IME: `request_focus` の中断と候補位置の送り直し

- 上流 (egui `memory/mod.rs`): 既にフォーカスを持つ widget へ `request_focus` しても IME を中断しない。mIV の段2a-2 の差分 (IME 中断要求の生成・集約、`vendor/egui/PATCHES.md`) は同じ `interrupt_ime` の経路。自動では合わさったが、mIV の `crate::ime_focus` の helper が「毎フレーム `request_focus` を呼ぶことで中断を起こす」ことに頼っていないかを確かめる (取り込み時。頼っていれば、その helper は中断を明示の要求で出すよう直す。黙って上流を戻さない)。
- 上流 (egui-winit `lib.rs`): `set_ime_cursor_area` を「位置が変わったとき」と「IME が位置を失ったかもしれないとき (focus を得た・`Ime::Enabled`・`set_ime_allowed` を切り替えた)」だけ送る。以前は入力イベントのあるフレームでも毎回送っていた。mIV の衝突 hunk は 2 つ: (1) focus の処理を mIV が `on_focused` へ切り出している、(2) mIV は `Ime::Enabled` / `Disabled` を egui の `ImeEvent` として配る (共有の正規化の終端に要る)。
- mIV の vendor には `request_focus` の仲間が 2 つある (`memory/mod.rs`): §1.748 の `request_focus_with_filter` と `request_focus_next_frame`。どちらも無条件に `interrupt_ime()` を呼ぶ。上流の規則 (既に持つ widget への再要求は中断しない) を `request_focus` だけに入れると、同じ「再要求」に 2 つの規則ができる。**判断: 3 つとも上流と同じ規則にする** (再要求が対象の widget のフォーカスを変えないときは中断しない。filter の差し替えは中断の理由にしない)。本体の `crate::ime_focus` の helper は `request_focus` を初回の 1 回だけ呼ぶ形 (`Option<&mut bool>` を消費、`src/ime_focus.rs` の `add_singleline*`) なので、毎フレームの再要求で中断を起こすことには頼っていない (コード読み)。ほかの本体の `request_focus` の呼び出し元は取り込み時に列挙して、中断を前提にしたものがないかを確かめる。
- 上流は TextEdit 側にも「新しい押下では明示的に中断、続けてドラッグしている間は中断しない」を足した (上流 `widgets/text_edit/builder.rs` の 891 行付近、統合テスト `tests/ime.rs`)。mIV の §1.691 (primary 以外の押下で選択を保つ) と同じファイル。両方を残す。
- 既存の mIV の回帰 `vendor/egui/src/context/ime_interrupt_tests.rs` は、同じ id への再要求 (`Request::Focus` / `NextFrameFocus`) でも中断することを期待している。**期待を分ける**: (a) フォーカスの無い widget への要求・明示の `interrupt_ime` は今までどおり中断し、子 viewport と親 viewport が互いに影響しない (隔離の保証は変えない)、(b) 既にフォーカスを持つ widget への再要求は中断しない。テストを弱めず、(b) の場合を足して (a) の隔離の検査を残す。
- 判断: (1) 上流の「focus を得たら `ime_cursor_rect_px = None`」を `on_focused` に入れる。(2) mIV の `ImeEvent::Enabled/Disabled` の配送を残し、`Ime::Enabled` で `ime_cursor_rect_px = None` も行う (両方)。送り直しの条件の縮小は採る (Windows の IME も「失ったかもしれないとき」に送り直すので、候補窓の位置は保たれる見込み。**未確認**で、利用者の実機確認の重点にする)。mIV の detached / 複数 viewport では viewport ごとに `egui_winit::State` があり、`ime_cursor_rect_px` も窓ごと (取り込み時に確かめる)。
- **統括判断 2026-12-15 (#43): 本節の規則を受け入れる。** 新しい押下での中断は TextEdit の入口で保たれる。通常の入力結果との差が問題になるのは、同じ欄でドラッグを続けている間に新しい変換が始まる場合で、ふつうの使い方では起きにくい。この差を理由に上流を戻さず、検索欄・名前変更欄を重点に実機確認へ加える (§9)。`native_ime_interrupt_multiple_logical_passes_keep_one_generated_request` の明示的な `interrupt_ime()` は、新押下の入口等が生成した中断要求の集約を検査する形で維持する。Windows IME の実際の確定・取消までをこの headless テストだけで保証するものではない。

### 3.4 その他の所有の境界

- egui `context.rs` の上流の変更 (フォントの遅延生成 `fonts_or_create`、`text_options`、zoom の初回) は mIV の Stage 7 (未公開のフォント予約の保持) と同じ領域。自動で合わさったが、予約の寿命が変わらないことをテスト (`vendor/egui` の既存回帰) で確かめる。
- egui-wgpu `winit.rs` の衝突 12 hunk は、mIV の surface 寸法制約 (§1.395)・既定構成の失敗 (§1.429)・表示の色変換 (§1.931)・texture の配送 (Stage 3) と、上流の `transparent` / `present_with_transaction` / `surface_size` / drop-before-recreate の重なり。上流の macOS 専用の部分は Windows では空になる。mIV の各差分の不変条件 (PATCHES.md の各節) を 1 つずつ残す。
- eframe `wgpu_integration.rs` の衝突 3 hunk・`glow_integration.rs` の衝突 5 hunk (glow は vst3-host-tester だけ)・`epi.rs` のテストモジュールの衝突 1 hunk は、両方を残す。

### 3.5 縦の間隔 `item_spacing` を 0.37 の値に保つ (段 1 の実装中に追加)

- 事実: 0.38 で egui の既定 `item_spacing` の縦が 3.0 → 4.0 になった (上流の CHANGELOG に記載なし)。縦に並ぶ widget ごとに 1 px 伸び、ラベル・チェックボックス・折りたたみ見出し・ボタンの列の全部に効く。実際の画面でも同じだけ伸びる。
- 判断: mIV 側で 0.37 の値 `vec2(8.0, 3.0)` に戻す。0.38 の見た目として受け入れない。
- 理由: (1) mIV のダイアログ・固定パネルは 0.37 の詰め具合で大きさを決めている。起動時ダイアログの「1093×614 logical points で確定・閉じる操作が全部見える」の決まりと、`tests/support/scroll_layout.rs` の高さの計算が前提にしている値で、1 行 1 px の積み重ねで 1 画面に収まる量が減る (利用者に相談の要る通常の使い方の退行になり得る)。(2) 上流が告知していない既定値の変更で、上流の不具合修正 (§2.2 の CJK の基準線など) とは違い、mIV が受け取る利点が無い。(3) 前例: os_theme は 0.37 より前の ScrollArea の見た目を同じ所有境界で保っている (この判断で helper を `apply_legacy_spacing_and_scrollbar_style` に改名し、間隔も同じ所で入れる)。
- 実装: `os_theme` の `apply_resolved_with_contrast` から Light / Dark の両 Style に当てる (UI スナップショットも同じ helper を通るので、テストと実際の画面が同じ値になる)。値は 0.37 の既定を写した定数にし、`Spacing::default()` を参照しない。os_theme を通らない動画編集 (別 exe) も起動時に同じ値を入れる。開発用の vst3-host-tester・tools/*_lab は触らない。
- 症状パッチではない: スタイルの値を明示して選ぶ設計の判断で、§3.1・§3.2 と同じく 0.37 の挙動を保つ移植である。
- 段 1 の修正 2 回目でスナップショット 9 枚の描画領域を +24 px 広げたのは、この判断の前の手当てで、修正 3 回目で元に戻す。

#### 本番の Context の一覧と Style の入口 (修正8回目、2026-12-15)

本番のContext生成・eframe creator・viewport生成と、Style全体の差し替えをコードで監査した。
描画するContextの初期化漏れは見つからず、本番側の変更は不要だった。以下はソースの確認結果であり、
今回のコンパイル・UI起動・実行確認を示すものではない。`cfg(test)` 内のContextは一覧から除く。

| 対象 | Context / viewport の生成入口 (file:line) | 最初の描画前の Style の入口 |
| --- | --- | --- |
| 本体ROOT | `vendor/eframe/src/native/winit_integration.rs:72` でContext生成・`:82`でmemory復元 → `src/lib.rs:2326` のcreator | `src/lib.rs:2383` → `os_theme::apply_resolved_with_contrast` (`src/os_theme.rs:55`, `:75`, `:291`) → `:295` でLight/Dark両方へ `LEGACY_ITEM_SPACING` |
| detached viewerのinactive snapshot | `src/ui_fullscreen.rs:26550` deferred | ROOTと共有 (新Contextなし) |
| detached viewerのparked-live | `src/ui_fullscreen.rs:26895` immediate | ROOTと共有 |
| detachedのloading / scan・worker待ち / hidden cleanup | `src/ui_fullscreen.rs:28908`, `:29030`, `:29178` immediate | ROOTと共有 (cleanupは空のbody) |
| active detachedのbackstop | `src/ui_fullscreen.rs:29375` immediate | ROOTと共有 |
| 通常の全画面 | `src/ui_fullscreen.rs:32702` immediate | ROOTと共有 |
| native-video backdrop hide / embedded-still hide / recreate hide | `src/ui_fullscreen.rs:35307`, `:35345`, `:35394` immediate | ROOTと共有 (空のbody) |
| native-videoの黒backdrop | `src/ui_fullscreen.rs:35436` immediate | ROOTと共有 |
| 詳細表示の画像サムネイルtooltip | `src/ui_main.rs:22722` immediate | ROOTと共有 |
| ダイアログ・参照ボードの設定・AI処理・capture等 | 新しいnative viewport / Contextなし。例: `src/ui_dialogs/ref_board.rs:258`, `ref_board_settings.rs:260`, `auto_tag_job.rs:151`, `auto_tag_delete.rs:271`, `clipboard_capture.rs:261` | 提供されたROOT Context上の `egui::Window`。ROOTのStyleを使用 |
| native presenter / HUD / native metadata等 | `src/video/native_presenter/render_core.rs:12500` (`NativeEguiOverlay::new`) で独立Context生成 | `:12511` → `configure_overlay_style` (`:7001`) → `os_theme::apply_resolved_with_contrast(Dark)`。Light/Dark両方へ適用後に描画。`:12213` のCPU state constructorはこのContextを受け取る |
| musicvideo editor (別exe) | `crates/musicvideo-editor/src/main.rs:4` → `src/lib.rs:261` のcreator | 同 `lib.rs:265` → `project.rs:53` `setup_egui` → `:76` `configure_startup_style` → `:78–79` で両Styleへ `mimageviewer::os_theme::LEGACY_ITEM_SPACING` |
| musicvideo editor preview benchmark (補助入口) | 同 `lib.rs:173` のcreator | `:177`で同じ `setup_egui` を呼んでからappを構築 |
| editor playbackの仮Context | `crates/musicvideo-editor/src/playback.rs:152` | repaint通知専用でUIを描かない。`:222`でUI Contextのcloneへ置換 |
| 参照ボードのnative窓 / memo / notice、clipboard popup、auto-tag upgrade | `src/ref_board/board_native.rs:229/:258`, `item_host.rs:363/:696`, `memo_native.rs:119/:277`, `notice_native.rs:124`; `src/clipboard_capture/popup.rs:526`; `src/auto_tag_upgrade_window.rs:166/:183` | Win32 UIでありegui Contextなし |
| mIV Remote / browser-host / launcher / EPUB・Susie worker / MCP server | 各exeのmanifestにegui/eframe依存なし。Remoteは `crates/remote-web/src/main.rs:30/:39/:78` のHTTP server、browser-hostは `crates/browser-host/src/main.rs:6` のstdio native messaging | egui Styleの対象外 |
| 既存の開発用除外 | `crates/vst3-host-tester/src/main.rs:78`; `tools/{mask,local_adjust,comic,music}_lab/src/main.rs:21/:116/:101/:92` | §3.5の方針どおり変更しない。`src/key_input/native_detached_probe.rs:128/:131` も `key_input.rs:16` の `dev-tools` 限定headless probe |

共有の根拠: `vendor/egui/src/context.rs:860–861` のContextは `Clone` される
`Arc<RwLock<ContextImpl>>` で、Styleはviewportではなく共通memoryの `Options.dark_style` /
`light_style` (`vendor/egui/src/memory/mod.rs:191/:195`) に置かれる。Style APIは同
`context.rs:2837–2918` でこのOptionsを読む・書く。immediate rendererには同じ `self` を渡す
(`context.rs:5312`)。eframeも `shared.egui_ctx` をcloneして実行し
(`native/wgpu_integration.rs:1722/:1776/:1811`)、deferred callbackも同じContextの
`run_ui` から呼ぶ (`native/epi_integration.rs:480–484`)。子HWNDの作成・再生成で既定Styleへ戻らない。

型推論された `Default::default()` とContext型のfieldも追跡した。例えばaddonのrepaint holder
(`src/mangajanai_addon.rs:249/:550`, `src/sana_colorize_addon.rs:150/:336`) は
`Arc<Mutex<Option<Context>>>` の `None` 初期化で、新Contextを生成しない。
`musicvideo-ui` のframe (`crates/musicvideo-ui/src/lib.rs:865/:920`) と
`FsWheelFrameProposal` (`src/ui_fullscreen.rs:45597`) も既存Contextのclone / moveである。
`src/test_script/capture.rs:809/:938/:941` は `:613` の `cfg(test)` 内で、feature
`test-script` を有効にした製品にもContext / viewport入口を増やさない。

後続の変更・退避復元も以下を確認した。

| 経路 | 監査結果 |
| --- | --- |
| 起動時のegui memory復元 | eframeの復元 (`native/winit_integration.rs:82–83`) はcreator (`native/wgpu_integration.rs:503`) より前。両Styleはserde skip (`egui/src/memory/mod.rs:190/:194`) で、creatorの明示適用後に保存Styleが上書きされる経路はない |
| テーマ / System追従 / コントラスト | `src/app.rs:110157` → `app/update_phases.rs:578–587` が同じos_theme入口を通る。毎回両Styleを設定する |
| UI倍率 | 起動 `src/lib.rs:2389`、実行中 `src/app.rs:21714` → `settings.rs:326–329` は `set_zoom_factor` のみ。Styleを作り直さない |
| 設定の復元 / 初期化 / preferencesのlive適用 | 全体復元・初期化は `src/ui_dialogs/settings_restore.rs:804–817/:871–892` のとおり終了・次回起動時に反映し、次回creatorで両Styleを適用する。操作カスタマイズだけのlive取込はContext / Styleを差し替えない。JSON取込は `preferences/transfer.rs:193` のdraftへ適用し、OK後の `preferences.rs:3472/:3045` のSettings採用もContextを置換しない。次描画の `app/update_phases.rs:578–587` がテーマ・contrast差を同じ入口へ渡す。倍率は `src/settings_transfer.rs:853` でJSON転送対象外 |
| 暗色Window / popup | `src/os_theme.rs:254–285` は適用済みの両Styleとテーマを退避し、dark側のvisualsだけ変更して同じArcを復元。`apply_dark_ui` / popup modifierもvisualsのみ変更 |
| 本の構成editorの限定Style | `src/ui_composition_editor.rs:147–169` は現在のStyleを退避し、disabled_alphaだけ変更して復元 |
| ソートpopup / flipbookのArea上限 | `src/ui_main.rs:3857–3884`, `src/ui_flipbook.rs:1534–1555` は適用済みStyleを退避し、default_area_size.yだけ変更して復元 |
| ツールバーのfolder部分 | `src/ui_main.rs:13989` で現在のUi Styleをcloneし、`:15091/:15093`で局所適用・復元。既定Styleの再生成なし |
| native presenterの後続変更 | `render_core.rs:10493` → `:13496/:13500` のcontrast更新も `configure_overlay_style` を通る。tooltip設定と局所dark UIはvisuals等のみ変更 |
| editorの後続変更 | `project.rs:73` の `set_visuals` はvisualsだけを変更する (`egui/src/context.rs:2942–2943`)。文書復元でもContextをcloneする (`musicvideo-editor/src/app.rs:385`)。別Styleの再生成経路なし |

既存の `os_theme::tests::apply_resolved_with_contrast_preserves_egui_037_spacing_in_both_themes` /
`dark_window_scope_restores_both_theme_styles_and_preference` とeditorの
`project::style_tests::startup_style_preserves_egui_037_spacing_in_both_themes` がこの入口を固定する。
native側の `native_overlay_uses_shared_strong_dark_text_style` にはStrong→Standardの両設定後の
Light/Darkの間隔検査も追加した。今回の実行は未実施。
用途ごとに明示しているUi-localの間隔はこのContext既定値とは別であり、その既存の指定は維持する。
Style全体の差し替え・復元は上表の適用済みStyleのcloneに限定され、`Style::default()` /
`Spacing::default()` から本番Styleを再構築する経路はなかった。

### 3.6 代替フォントを案Aで0.37に近づけ、0.38の丸め差を受け入れる (修正14、2026-12-15夜)

- 利用者の決定 (2026-12-15夜): 「0.38のまま受け入れ」。フォント互換の設定は設けず、多少の見た目の変化を許容する。修正13続きで実装したepaintの互換経路とvendor回帰8件は撤去し、vendorの0.38の丸め順序を使う。基準線と補正の丸め順序の差による縦1px程度のずれを受け入れる。
- 設計担当の選択: `src/ui_fonts.rs` は修正12の案Aに戻す。設計担当の比較では0.38の素の値は0.37との差が1〜5px (35pxのフォルダ絵文字で5px)、案Aなら0〜1pxのためである。`s`をfallbackのscale、`A_p` / `A_f`と`H_p` / `H_f`をprimary / fallbackのascentと行高 (em単位) とすると、`B37 = s*A_f + (H_p-s*H_f)/2`、`f38 = f37 + (B37-A_p)/s`。旧補正を求めてから換算し、換算後のclampは行わない。これは丸め前の位置を近づける換算で、0.37と画素単位の完全一致を保証しない。字・セル別の補正も追加しない。
- 旧補正の入力と順番を維持する: `Fixed` は旧定数、`AlignGlyphCenter` と `AlignRowVisualCenter` は旧サンプル・outline bbox優先 (無ければraster image bounds)・中央値・失敗時の旧値を使い、旧式の段でだけ±0.24にclampする。カスタムprimaryの場合も選択faceのalignment targetを使い、次順位の既定日本語は旧 `row_alignment_factor` の入力・式・旧clampの後に同じ案A換算を行う。primary自身のtoolbar補正 (3.5pt、選択faceとの差分、利用者の微調整) とHUDの無補正登録は維持する。
- 旧式の内訳: `c_p`・`c_f` をprimary / fallbackの字面中心 (基準線から上向き、em単位)、`clamp`を±0.24とすると、`AlignGlyphCenter`は `f37 = clamp(c_f-c_p/s)`、`AlignRowVisualCenter`は `f37 = clamp(((A_p-c_p)-(H_p/2+s*(A_f-H_f/2-c_f)))/s)`。次順位の既定日本語の `row_alignment_factor` は後者のs=1と同じ式で、旧入力・旧clampを維持してから案A換算する。
- 修正4〜6回目の、隣の日本語の字面中心へ揃える案は採らない。統括の PNG 計測では、その案は 0.37 から絵文字を通常 UI で 1〜2 px、大きいフォルダ絵文字で 5 px、推奨フォント行の CJK を 2〜3 px 動かすもので、今回の実位置維持と異なる。中心合わせのために足した COLR の 128 ppem ラスタ計測、一時計測用 Fonts / atlas、process cache、計測回数、`cache_tests`、`colr_center_measure` perf event は撤去する。通常のフォント登録に使う bytes の共有と直近 1 設定の FontDefinitions cache は維持する。
- 費用 (ui-responsiveness §4): 追加したラスタ計測を撤去するため、その UI スレッド費用は無くなる。既存のフォントファイル I/O と定義組み立ての費用は残り、`ui_fonts/font_definitions_build` (ms / cache=hit・miss・bypass) で観測する。Windows ignored test `ui_fonts::perf_tests::measure_font_definitions_builds` は、定義 cache を空にした既定の build と、別設定の Meiryo build をそれぞれ 3 回測り、最小値 / 中央値を出す。OS のファイル cache は消さず、実機 UI の応答性を証明するものではない。
- 旧方式で記録した dev-runtime の 30.1 / 31.7 ms (既定 build)、4.1 / 4.5 ms (COLR 計測のみ)、26.1 / 31.5 ms (Meiryo build) は撤去前の履歴であり、新方式の実測値ではない。修正10回目の build / test / perf 実行と独立レビューは未実施。
- 回帰の目標: `ui_fonts::placement_tests` は既定・Meiryo・Meiryo Bold・BIZ UDPGothicとMeiryo微調整1.25pt、通常 / toolbarの強制混植と自然なtoolbar優先順位を維持する。PPP=2の14 / 32 / 64pt、PPP=1の16.9136pt literalと本番式のf32値を検査し、U+10300とcmap preflight、独立した0.37 oracle、全字の失敗集約を維持する。許容は修正12へ戻す: rawは `2.5*q*ppp` (q=1/32pt、PPP=2で0.15625物理px)、quad上端はrawに2pxを加え2.15625物理px。rawは6個のmetric GUI丸めが1.5q、旧新offset丸めがq。quadは旧新それぞれのbaseline snapとquad snapの最大0.5pxずつを合計して2pxを見込む。両版ともbaseline→UVoffset→quadの段階で丸めるが、案Aが基準線差をoffsetへまとめることで位相が変わり、丸め前の和が同じでも約1pxずれ得る。この差は利用者が受け入れたもので、0許容へ戻さない。同一UVによる比較は両版rasterizerの画素一致の証明ではない。集約フォルダmarker右隣回帰は維持する。今回のコンパイル・テスト・画像比較は未確認。

#### 修正13〜14: 丸め順序の差を受け入れ、mIVの共通配置で行を保つ (2026-12-15夜、未検証)

`thumbnail_type_icon_snapshot_dark/light` の集約フォルダ小マークについて、
`paint_primary_caption` / `paint_marker_shapes` / `fit_content_marker` の計算は0.37と同一だった。
セル174×132からmarker_font≒16.9136pt、emoji scale=0.9、PPP=1となる。
実フォントのSFNTメトリクスを両版の式へ代入すると次の値になる (Rustのlayout実行による実測ではない)。

| 値 | 0.37 | 案A換算を使う0.38 (修正14の選択) |
| --- | ---: | ---: |
| y_offset_factor | -0.08078342676 | 0.02471249551 |
| glyph基準線 (画素丸め前 → 後、pt) | 16.390625 → 16 | 14.78125 → 15 |
| atlasに加える補正 (round_ui後、pt) | -1.21875 | 0.375 |
| 同じcolor cropを使った最終mesh上端 | crop_min_y - 16 | crop_min_y - 15 |
| galley sizeの計算値 (pt) | 20.90625×27 | 20.90625×27 |

旧factor換算案は丸め前の基準線と補正の和を保つが、基準線を先に画素へ丸め、補正をatlas offsetへ足し、
最後にquad上端を画素へ丸める順序は保てない。ここでは同じラスタでも上端が1pt下がる。
COLRv1の層bboxから予測したcrop `[18,18]-[34,33]` (16×15px) を使うと、
galleyのlocal mesh boundsは旧 `[3,2]-[19,17]`、新 `[3,3]-[19,18]`。
セル原点からのsource boundsは旧 `[11,10]-[27,25]`、新 `[11,11]-[27,26]` となる。
右への候補距離の二乗は306.25、下への候補は旧342.25から新306.25へ変わり、
同距離では既存の候補列挙順で下が選ばれる。これはPNGの配置の差と整合する。
ただし絶対cropは層bboxに基づく予測であり、vello_cpu 0.2 / 0.4のalpha crop実測は未確認。
source計算の数値とその条件は `target/egui038-correction13-marker-metrics.json` に残す。

利用者の決定により、この1pxの描画差は受け入れる。修正13続きのepaint互換経路は撤去し、
[epaint PATCHES](../vendor/epaint/PATCHES.md) には決定の短文だけを残す。
特定の字・セルの補正とfactorの再校正は行わず、mIVの `fit_content_marker` の共通比較を変更する。
最大scaleを最優先し、同scaleの全候補から最短移動距離d_minを求める。
固定した空き領域とscaleでsourceの各辺が1物理px以内変わると、必要なclamp移動量の各軸は最大1/ppp pt変わる。
そのため各候補のEuclidean距離の変化は最大sqrt(2)/ppp、2候補の距離差は最大2*sqrt(2)/pppとなる。
`d <= d_min + 2*sqrt(2)/ppp` の候補を同じ距離帯とし、その中で縦移動の絶対値が最小のもの、
さらに同じなら移動距離が短いものを選ぶ。pairwiseな近似比較は非推移的になるため使わず、
全候補のd_minを基準にする。最大サイズ・非交差・セル内配置の制約は維持し、明確に近い候補は従来どおり選ぶ。
実効PPPはpaint ownerのContextから渡す。これは描画差の許容から導いた共通規則であり、文字やセルを識別しない。
この量は固定候補内の近距離比較に対する根拠であり、空き領域・最大scale・衝突有無や距離帯の境界が変わる場合まで配置不変を保証するものではない。

同じfit経路の影響範囲 (新規則での実描画は未確認):
共通して、衝突なし・最大scaleの候補が一つ・距離差が許容帯より明確・従来候補が既に最小縦移動なら配置は変わらない。
同じscaleで距離が近く、従来候補より縦移動を減らせる候補があるときだけ選択を変える。

| 呼び出し元 | 新しい比較規則の影響 |
| --- | --- |
| Folder / ZipDirの📁 | 衝突したとき共通条件で行を保つ候補へ変わり得る。中央配置で衝突しなければ不変 |
| 書庫の📦 / PDFの📄 / 変換書庫の🗜 | 同じ比較を使う。近距離・同サイズ候補だけ変わり得る |
| SearchContainerの📁 / 📦 (loaded / placeholder) | loaded 📁の右隣を回帰で固定。ほかも共通条件で適用し、文字・セル別分岐はない |
| 読込中 / 読込失敗 / 動画caption / CollectionPlaceholderの`?` | primaryの文字でも配置候補が近ければ影響する。フォント選択とは独立した共通規則 |
| ドライブ / 再生 / 音楽 / 切り取りの図形 | 幾何Shapeにも同じ条件を適用。無予約の独立cut badgeや衝突しない図形は不変 |
| book resume meter | fitのconsumerではなく固定stripなので不変。protected障害物としてmarker候補を制約する役割も維持 |
| 下部caption / path、hit areas | fit後の実際のrectを使う契約を維持。markerが移るとそれに追従する |

追加回帰 `thumbnail_type_icon_loaded_search_marker_stays_right_of_type_slot` は、
同じPreview寸法・設定の実描画からTextShapeを取り、dark/lightともtype slotの右隣であり、
slotと検索labelに重ならないことを検査する。fit helperを期待値の生成に使わない。
galley size / mesh / UV / 移動前後の矩形 / 候補距離を診断出力する。
fit単体には距離が同じ・1物理px差・明確差の3件を追加し、PPP=1 / 1.25 / 1.5 / 2で候補を固定する。
テスト・診断・PNG更新は未実行で、今回の結果も実行確認していない。

## 4. PATCHES の付け直し表

試しの merge の結果 (`git merge-file`。数は衝突 hunk、`上流` は 0.37→0.38 の原本の変更行数)。「上流で入ったか」は CHANGELOG と原本の比較による。

### 4.1 egui

| mIV の差分 (PATCHES.md の節) | ファイル | 衝突 / 上流 | 上流で入ったか | 付け直し |
| --- | --- | --- | --- | --- |
| §1.1021 popup のある層の tooltip | `containers/tooltip.rs`・`popup.rs` | 0 / 0・5 | 入っていない | そのまま |
| §1.999 横に出す submenu | `containers/menu.rs` | 0 / 0 | 入っていない | そのまま |
| §1.728 resize grip の当たり判定 | `containers/window.rs` | **3** / 88 | 入っていない。上流は resize の線の色を `resize_stroke` (#8903) に変えた | mIV の `resize_corner_geometry` を残し、描く色だけ上流の `resize_stroke` に合わせる (当たり判定と描画を同じ形から作る規則は維持)。テスト関数の衝突は両方を残す |
| §1.748 初期 filter 付きの post-layout focus | `memory/mod.rs` | 0 / 80 | 入っていない。上流は `FocusWidget::via` を足した | `via` を通す (mIV の filter と両立) |
| §1.919 native の button 時刻 | `input_state/mod.rs`・`data/input/*` | 0 / 0 | 入っていない | そのまま |
| 依頼55・§1.767 A/B pointer の取消と所有の証跡 | `context.rs`・`interaction.rs`・`response.rs` | 0 / 213・2・22 | 入っていない | そのまま。`lib.rs` の再公開の衝突 1 hunk は mIV の `EdgeTime`・`PointerButtonEdge`・`PointerButtonEvent` と上流の `InteractionSnapshot` を両方 |
| 段2a-2 IME 中断要求 | `memory/mod.rs`・`context.rs` | 0 | 一部が上流 #8885 と重なる | §3.3 |
| 段2a-3・Stage 3 承認済み子 viewport の退役、discard の texture 配送 | `context.rs`・`viewport.rs`・`discard_texture_delivery_tests.rs` | 0 / 213・2 | 入っていない | そのまま |
| Stage 7 未公開のフォント予約 | `context.rs` | 0 | 上流がフォントの生成を遅延に変えた | §3.4 |
| §1.445 Slider の編集の正規化 | `widgets/slider*.rs`・`drag_value.rs` | 0 / 2・7・14 | 入っていない (上流は DragValue の Escape を直した) | そのまま、両方 |
| Scroll #661 外部の縦の geometry と位置、入力の寿命 | `containers/scroll_area.rs`・`panel.rs` | 0 / 105・31 | 入っていない。上流はスクロールバーの hover のフェードを足した | そのまま。フェードが mIV の外部 geometry の描画に効くかを確かめる |
| §1.691 primary 以外の押下で選択を保つ | `text_selection/*`・`widgets/text_edit/builder.rs` | 0 / 0・2・44 | 入っていない。上流は TextEdit の縦中央と吸着 | そのまま |
| §1.768 retained popup ID の読み取り専用の射影 | `containers/popup.rs`・`memory/mod.rs` | 0 | 入っていない | そのまま |
| Stage 5 警告の整理 | 複数 | 0 | — | 0.38 で警告が出ないよう同じ方針で |

### 4.2 eframe

| mIV の差分 | ファイル | 衝突 / 上流 | 付け直し |
| --- | --- | --- | --- |
| 起動固定費: renderer に依らない `App::on_exit` | `epi.rs`・`native/*` | 1 (テストモジュール) / 159 | 両方を残す。上流の `try_get_value`・`output_hook` を足す |
| §1.919 native 入力時刻・pass clock | `native/run.rs`・`epi_integration.rs`・`native_window_input.rs` | 1 / 103 | `about_to_wait` は mIV 側 (上流 #8832 と同じ修正を既に含む)。`dispatch_timers_before_paint` の引き回しは入れ、値は §3.1 で false |
| 段2c-2〜2c-4b・Stage 3・Stage 7 viewport の所有・退役・非描画 | `native/wgpu_integration.rs`・`viewport_lifecycle.rs`・`frame_output.rs` | 3 / 38 | mIV の所有の構造を残し、上流の `embedded_views`・`set_transparent`・`set_present_with_transaction`・immediate の Screenshot・子の `transparent` 継承を足す |
| 実機50 C / 依頼55 native 割り当てと入力登録、診断 sink、退役の headless 対照 | `native/*`・`startup_window_observer.rs`・`miv_test_script_*` | 0 | そのまま |
| glow の経路 (vst3-host-tester) | `native/glow_integration.rs` | 5 / 21 | 上流に合わせつつ mIV の on_exit 等を残す |

### 4.3 egui-wgpu

| mIV の差分 | ファイル | 衝突 / 上流 | 付け直し |
| --- | --- | --- | --- |
| 段2b TexturesDelta の所有・消費、Stage 3 discard の配送、Stage 7 初回 Full の atlas | `renderer.rs`・`texture_delivery.rs`・`winit.rs` | 0・**12** / 86・234 | §3.4 |
| §1.395 surface の窓寸法制約 | `window_size_limit.rs`・`winit.rs` | 含む | `surface_size()` の結果に制約をかける順序を保つ |
| §1.448 device 候補の順序、§1.429 既定構成の失敗、§1.482 段C 診断 observer | `setup.rs`・`adapter_candidates.rs`・`startup_diagnostics.rs`・`winit.rs` | 含む | そのまま |
| §1.931 表示の色変換 | `display_color.rs`・`display_color.wgsl`・`renderer.rs` | 0 | `ColorImage` の API へ |
| mipmap・capture | `mipmap.rs`・`capture.rs` | 0 | `ColorImage` の API へ |

### 4.4 egui-winit

| mIV の差分 | ファイル | 衝突 / 上流 | 付け直し |
| --- | --- | --- | --- |
| §1.919 process の入力時計と wndproc 時刻の所有 | `input_clock.rs`・`native_pointer_time.rs`・`lib.rs` | 0 | そのまま |
| 段2a-1 IME の正規化 (Enabled/Disabled の配送、clipboard、Process キー) | `lib.rs` | **2** / 40 | §3.3 |
| Stage 3 終端 command の所有、依頼50 A pointer observer、依頼55 位置なし release・client 入力破棄の診断・同座標再入 | `lib.rs`・`pointer_input_observer.rs` | 0 | そのまま |
| (新規) `Moved` を再描画へ戻す | `lib.rs` | — | §3.2 |
| 上流の `monitor_refresh_rate` | `lib.rs` | — | 入れる (使わない) |

### 4.5 epaint

| mIV の差分 | ファイル | 衝突 / 上流 | 上流で入ったか | 付け直し |
| --- | --- | --- | --- | --- |
| §1.443 単色 bitmap (EBDT Mask) をカラーと判定しない | `text/font_face.rs`・`font_color_tests.rs` | 1 (末尾のモジュール宣言) / 83 | **入っていない** (0.38 も `glyph_for_size(...).is_some()`) | 判定の差分を残し、末尾は mIV のテストモジュールと上流の `render_settings`・`tests` を両方 |

## 5. 段 2: §1.1074 P2 の egui 側の修正 (押下先を押下の位置で決める)

### 5.1 欠陥

- `vendor/egui/src/interaction.rs::interact` は `PointerEvent::Pressed` で `potential_click_id = hits.click` / `potential_drag_id = hits.drag` とする。`hits` は `context.rs` の `viewport.hits` で、pass の**最後のポインタ位置** (`interact_pos()`) で 1 回だけ取ったもの。押下・移動が同じ pass に入り、離しが次の pass になると、押下先が「押した位置」ではなく「pass の最後の位置」の widget になる。§1.1074 の × と行の境界をまたぐ場合に結果が入れ替わる ([history-row-delete-plan.md](history-row-delete-plan.md) §11 の P2)。上流 0.38 も同じ (差分は doc 1 行)。
- mIV は既に `context.rs` で押下ごとの位置でヒットテストした `pointer_button_targets` (読み取り専用の証跡) を持つ。証跡と集約の押下先が別の位置から決まるのが不整合の原因。

### 5.2 修正 (構造)

- **所有の規則は動かさず、押下の位置のヒットテストだけを正す。** 欠陥の原因は「押下先の候補を決めるヒットテストの位置」(pass の最後の位置) であって、持ち越し・終端の規則ではない。
- `context.rs` で、その pass の各 `PointerButton { pressed: true }` について、押下の位置でのヒットテストの結果 (`WidgetHits` の click と drag。所有の状態を持たない、幾何だけの値) を押下の順に 1 回だけ作る。今の証跡 (`pointer_button_targets`) が押下ごとに行っているヒットテストと同じ値で、両者はこの 1 つの列を読む (ヒットテストの書き手を 1 つにする)。
- `interaction::interact` は、`PointerEvent::Pressed` の n 番目で `hits` (最後の位置) の代わりに列の n 番目を使う。それ以外 (Escape での drag 候補の解除、long touch、`potential_click_id.is_none()` のときだけ候補を置く、離しでの解除、進行中の drag の継続と終端) は**今のまま `interact` が唯一の持ち主**。前処理の順序も変えない。
- 証跡の持ち越しの規則 (`WindowFocused(false)` で外す) も今のまま。証跡と集約が focus の喪失で食い違い得るのは今からある別の不整合で、段 2 は変えない (§5.5)。
- 押下の数と列の長さは同じ生の `Event` 列から作るので一致する。一致しないときは debug_assert で止め、release では最後の位置の `hits` を使わず候補を置かない (黙って別の位置に頼らない)。位置の無い押下は今の生成元に無い (`PointerEvent::Pressed` は位置が必須、`input_state/mod.rs`) ので、そのための経路は作らない。
- 新しい状態・時間窓・再試行は足さない。`InteractionState` に field を足さない (押下ごとの hits は pass の中だけの値)。
- 影響: クリックとドラッグの開始の押下先。**同じ pass の中で押して動かした場合だけ**結果が変わる (今は pass の最後の位置、修正後は押した位置)。押して動かさない・pass をまたいで動かす通常の操作は変わらない。Escape・long touch・focus の喪失の扱いは変わらない。

### 5.3 回帰

- `vendor/egui` に: 押下と境界をまたぐ移動が同じ pass、離しが次の pass で、押した側が click になる (両方向)。drag の開始も押した側。証跡と集約の押下先が一致する。次の形を各 1 件以上: 複数ボタン (左を押したまま右を押す、2 つの押下が同じ pass)、Escape と新しい押下が同じ pass (drag 候補の解除の後に押した側が入る、前の候補を戻さない)、touch の押下と long touch (長押しのメニューは押した側)、discard (同じ pass の 2 回目に列を二重に作らない)、親と子の viewport (片方の列がもう片方に影響しない)。focus の喪失は今の挙動を固定する対照テストを 1 件 (段 2 で変えないことの確認)。
- 本体: `src/ui_history_field.rs` の tests と `breadcrumb_button_tests` の境界のテスト (§1.1074 §7) に「押下と移動が同じ束、離しが次の pass」の形を足し、`Pick` / `Delete` が押した側になることを確かめる。§1.1074 の部品側の回避は無いので、部品のコードは変えない。
- `test-script` の合成 pointer の所有・配送の回帰 (`src/test_script/pointer_input.rs`、`src/test_script/observation_integration_tests.rs`) を feature 付きで流す (§8)。

### 5.4 段 2 を入れない場合

- 段 1 だけで master に入れられる (段 2 は別コミット)。段 2 の独立レビューで合意が取れなければ外し、§1.1074 の P2 は「egui 側の未修正の制限」として backlog に残す。

### 5.5 段 2 の範囲の外に残すもの (起票の候補)

- 証跡 (`pointer_button_targets`) は `WindowFocused(false)` で押下先を外すが、集約 (`interact`) は外さない。「A を押したまま focus を失う → B を押す」で両者が食い違い得る (第1版レビューの指摘、コード上の反例、実行は未確認)。集約側を直すには、進行中の drag の継続・取消と終端の位置の資格、Escape・long touch との順序まで含めて所有を 1 つに集める設計が要る (第2版レビューの指摘)。今からある不整合で段 2 が悪化させるものではないので、本ブランチでは直さず、別項目として統括へ起票を提案する。
- 第2版でこの集約を段 2 に入れる案を検討したが、扱う組み合わせ (focus の喪失 × 進行中の drag × Escape × long touch × 新しい押下) が増えて v6.3 までに独立レビューを閉じられる見込みが低く、§1.1074 の P2 の原因 (ヒットテストの位置) を直すのに必要でもないため採らなかった (CLAUDE.md「状態の組み合わせを減らす」)。

### 5.6 段2の実装記録 (2026-12-16、統括が実行して確かめた)

- 検証 (統括の実行結果):
  - 23b04a382 (段 2 と、修正 1 回目 = 親子 viewport のテストの観測を pass の中で値に固定):
    - 本体 lib 全件: 通常版 26,250 件、test-script 版 26,435 件すべて成功。
    - eframe の実 Window witness 69 件、ui_snapshot 317 件も成功。
  - ea4164d4c (修正 2 回目 = テストの補強だけ):
    - vendor/egui: debug で lib 282 件・tests 289 件、release で段 2 の filter 13 件・13 件、すべて成功。
- 独立実装レビュー (GPT-6.1 Sol / xhigh、23b04a382): ACCEPT、P1〜P3 なし。
  - 「症状パッチではなく構造的修正である」に AGREE。レビュー担当の言葉: 「押下候補を誤った時点の位置から作っていた原因を、候補の生成箇所で直しています。」
- 第 3 の意見 (agy gemini-4-neon-high、読み取り専用、23b04a382): ACCEPT。
  - 製品のコードへの指摘はない。
  - テストの検査の弱さの指摘が P3 で 3 件あった。統括がコードで照合し、3 件とも事実と確かめた (今回の差分が入れたもの。通常の操作では起きない)。修正 2 回目で直した。

- `vendor/egui/src/context.rs::ContextImpl::begin_pass`: `viewport.hits` の計算後、raw Event の各押下に対して `Vec<WidgetHits>` を作る。押下位置の hit-test の書き手はここだけで、証跡の event loop は同じ列の iterator を進め、集約には同じ slice を渡す。列は pass-local であり、discard の次 pass や他 viewport に保持しない。
- `vendor/egui/src/interaction.rs::interact`: 各 `PointerEvent::Pressed` の通し番号で slice を読む。既存の候補が空のときだけ置く条件、Escape → long touch → pointer events → drag開始判定・終端という順序はそのまま。`InteractionState` は変更しない。押下数と列長の不一致は debug assertion、release では新しい候補を置かず、最後の位置へ頼らない。§5.2 からの設計逸脱はない。
- `src/ui_history_field.rs` の変更は以下のテスト2件だけ。本体の受付・保持・取消のコードは変更しない。focus 喪失時の証跡と集約の既存差は §5.5 のまま残す。detached の生成・退役や述語も変更しない。

追加回帰 (vendor の先頭9件は `context::press_position_tests::`):

| テスト名 | 検査する境界 |
| --- | --- |
| `boundary_move_in_press_pass_keeps_click_on_pressed_side_in_both_directions` | 押下と移動が同pass、離しが次pass。両方向で証跡・候補・clickが押下側 |
| `boundary_move_in_press_pass_starts_drag_on_pressed_side_in_both_directions` | dragの開始先・候補・終端位置。両方向 |
| `secondary_press_keeps_a_primary_capture_from_the_previous_pass` | 左保持中の右押下は既存ownerを置き換えない |
| `two_presses_in_one_pass_consume_hits_in_order_and_preserve_capture_rules` | 同passの2押下。間のrelease有無で既存owner保持と新owner採用を区別 |
| `escape_and_fresh_press_use_new_drag_geometry_without_reviving_the_old_candidate` | 実drag / pending dragをEscapeで外した後、新しい押下位置を使う。click候補の既存温存も固定 |
| `touch_boundary_move_keeps_long_touch_context_menu_on_pressed_side` | touch押下後の長押しmenuは押下側、次passでは再発しない |
| `discarded_second_pass_does_not_accumulate_or_replay_press_hits` | discardの2回目で証跡の押下が再生・蓄積されず、保持先は同じ |
| `parent_and_child_viewports_keep_press_hits_and_capture_separate` | 親子の押下・保持・離しを相互に分離 |
| `focus_loss_retains_the_existing_witness_and_aggregate_capture_difference` | focus喪失では証跡だけが旧captureを外す既存の対照 |
| `interaction::press_hit_count_tests::empty_press_hit_does_not_use_last_position_hit` | 正しい長さの空hitでも最後の位置へ頼らない |
| `interaction::press_hit_count_tests::missing_press_hit_is_a_debug_assertion` / `extra_press_hit_is_a_debug_assertion` | debugでは列不足・余剰とも契約違反 |
| `interaction::press_hit_count_tests::missing_press_hit_does_not_use_last_position_hit_in_release` | release限定で列不足を別位置の候補へ置き換えない |
| `ui_history_field::tests::history_row_boundary_move_in_press_pass_preserves_owner_until_release` | 履歴行 / × の境界で、押下+2pt移動→次pass離し。Pick / Delete両方向 |
| `ui_history_field::breadcrumb_button_tests::breadcrumb_history_boundary_move_in_press_pass_preserves_owner_until_release` | 階層表示の履歴で同じ2pass入力、Pick / Deleteと開閉・件数 |

統括が流す対象:

```powershell
cargo nextest run --manifest-path vendor/egui/Cargo.toml --lib -E 'test(context::press_position_tests::) | test(interaction::press_hit_count_tests::) | test(context::miv_pointer_button_target_tests::) | test(context::pointer_cancellation_tests::)'
cargo nextest run --manifest-path vendor/egui/Cargo.toml --lib --release -E 'test(interaction::press_hit_count_tests::)'
cargo nextest run -p mimageviewer --lib -E 'test(ui_history_field::)'
cargo nextest run -p mimageviewer --lib --features test-script -E 'test(ui_history_field::) | test(test_script::pointer_input::tests::) | test(test_script::observation_tests::integration::)'
```

上記コマンドは引き継ぎ用であり、本実装担当は実行していない。実機・full gate・独立実装レビューの結果は本記録に含めない。
着手時の `71d5b9169` では `docs/next-release-backlog.md` に §1.1074 の節が見当たらないため、今回の範囲と根拠は本節と `history-row-delete-plan.md` §11 のP2を使った。backlog自体は変更しない。

段2修正1 (2026-12-16、修正後のコンパイル・実行未確認): 統括の実行で親子viewportの1件が `Response::clicked_by` の検査に失敗した。
原因はテストが `Response` をpass外へ保存し、子passの終了後に `clicked_by` を呼んだこと。
`response.rs::clicked_by` は保存済みflagだけでなく `Context::input` の現在viewportを読むが、`ContextImpl::end_pass` はviewport stackをpopするため、子のSecondaryの検査が親のPrimaryの入力を読んでいた。
`press_position_tests.rs::facts` で、そのpass中に各buttonの `clicked_by` とその他のResponse結果を値へ固定するようにした。
全9件が同じ観測helperを使い、入力・ヒット登録・期待するownerの検査は維持する。親子の別buttonが混ざらない負の検査と、子pass後も記録済みの親の結果が変わらない検査を追加した。
残り8件はROOTだけを使い、入力を読む検査の時点でも該当passのROOT入力が残るので、同じviewport取り違えはない。drag / 押下中のflagはもともとResponse内の値だが、こちらも同じ観測時点で固定した。
§5.2の実装・所有規則は変更しない。再実行対象は `context::press_position_tests::` の全9件 (`--lib` と `--tests` の両方)。

## 6. detached-rework-plan §2 との関係

- 段 1 は detached の述語・viewport の生成と退役の経路を**変えない** (mIV の所有の構造を残して上流の追加を合わせるだけ)。§3.2 の `Moved` の差分は 0.37 の挙動を保つもの。§3.1 は 0.37 の挙動を保つ設定。
- 触れる範囲 (viewport の lifecycle を持つ vendor の eframe / egui-winit) と、症状パッチを足していない判断を、§11 に 1 節で記録する。ClaudeCode と Codex のレビューで「構造的修正 (または挙動を保つ移植) であって症状パッチではない」ことへの合意を取り、その結果も §11 に書く。
- 段 2 は入力の所有の境界 (押下先) の変更。detached の経路ではないが、複数 viewport で同じ規則が viewport ごとに働くことをテストで確かめる。

## 7. 作業手順

1. worktree で、5 crate の原本 0.38.0 を byte 保存で置き直し (`vendor/import-upstream.py` を版の引数付きに)、`upstream-provenance.json` を更新する。原本の状態で 1 コミット (ビルドは通らなくてよい。差分の切り分けのため)。
2. mIV の差分を付け直す (§4、試しの merge の結果を下書きに使い、衝突は §3・§4 の判断で解く)。各 `PATCHES.md` を 0.38.0 の版へ書き直し、上流で入った分・判断を変えた分を記録する。
3. ワークスペースの `Cargo.toml` (root・`crates/*`) の `0.37.0` を `0.38.0` に、`Cargo.lock` を更新する (cargo が取る)。
4. 本体の API の移行 (§2.1)。`NativeOptions` に `dispatch_timers_before_paint: false` (§3.1)。
5. vendor の各 crate の lib テスト、本体の `cargo check`・関連テスト、`ui_snapshot` (更新して目で確認)、lib 全件 (`test-lib-full.ps1`、共有の土台の変更なので必須)。
6. 段 2 (§5) を別コミット。
7. `build-dev.ps1 -PreserveRuntime` で実機確認用のバイナリ。

ビルド・テストはすべて `C:\Users\mikag\AppData\Local\miv-locks\run-heavy.ps1` 経由 (統括・設計担当が回す。実装担当の Codex には cargo を流させない)。

## 8. 検証

- 段 1 の検証記録 (統括の実行結果、2026-12-15〜16):
  - 独立レビューは Sol xhigh で受けた。
    - レビュー 3 (a5218a9cc..a5218d9ed): ACCEPT。
    - レビュー 4 (a5218d9ed..4f78c7d45): ACCEPT。
    - どちらも P1〜P3 の指摘はない。
  - 4f78c7d45 の lib 全件:
    - 通常版: 26,161 件すべて成功。
    - test-script 版: 26,345 件のうち 26,344 件が成功。`app::collection_navigation::tests::audit_collection_navigation_readers_with_foreign_writers` の 1 件が 0xc0000409 で強制終了した。全件の負荷の中で、7.4 秒かかって終了している。
    - この 1 件は、test-script 版の単独実行では 5 回とも成功した (1.3〜2.1 秒)。前回 a5218d9ed の test-script 版の全件でも成功している。
    - このブランチはこのファイルを変えていない。本ブランチの変更とは関係のない、負荷による不安定さと扱う。
  - eframe の実 Window witness: 69 件すべて成功。
- 修正15 (lib全件の通常 / test-scriptで同じ5件失敗、統括観測): 修正12の領域検査には、作成時サイズを後続resizeにも固定していた箇所と、zoomに消費される入力をcanonical再入力と誤認した箇所があった。`background_click_scroll_regression_tests` の共通builderは最初のcallbackとconstructor返却直後に初期native DPI / 論理領域を検査し、意図した640×480へのresize後はその呼出し側で検査する。元の描画・入力・許容幅は変更しない。
- 修正15のzoom段階: pristine kittest 0.37 `lib.rs:354-355` / 0.38 `:372-373` の `set_size` は、そのままpointsの `input.screen_rect` に保存する。0.37 `:386` / 0.38 `:404` の `input.take()` とRawInputの `screen_rect.take()` により一度で消費される。warm後のqueued zoomでは、両版Contextが前InputStateの矩形×倍率比でその入力を上書きするため、同pass直前のset_sizeは後に残らない。これはset_sizeが常に倍率で割るAPIという意味ではない。canonical resizeはzoom遷移を消費した次の入力として渡す。
- `tall_screen_shows_the_full_menu_without_scrolling` の旧0736fb97fは `options_mut(|options| options.zoom_factor=1.3)` で予約無しに変更しており、検査領域900×900が正しい。修正12監査表139行目の旧数値は変更せず、移行後にqueued `set_zoom_factor` と同passのset_sizeを使って692.3×692.3にしていた誤りを注記する。既存3stepsを「zoom消費1step→set_size900→残り2steps」に分割し、最終900×900 / native1.25 / zoom1.3を保つ。ほかの後置set_sizeも監査し、前矩形からのzoom遷移だけで旧検査領域になる箇所の不要なset_sizeは撤去する。共通helperのzoom単体もcanonical set_sizeを遷移後へ移し、900→900/1.3→明示900の回帰を追加する。
- 修正15の監査は固定assertionと後続resize / zoom / DPI変更を作成helperの利用者までたどって記録する。詳細は `target/egui038-correction15-stage-audit.json` / `.tsv`、修正12表の注記訂正は `target/egui038-correction12-fixture-audit.tsv`。今回のコンパイル・テスト実行は未確認。前回のソース照合を今回の実行成功と読み替えない。
- 修正14の利用者決定 (2026-12-15夜): 0.38のフォントの丸め順序と約1pxの縦位置差を受け入れ、修正13続きのepaint互換経路・vendor回帰8件を撤去する。ui_fontsは差を0〜1pxに抑える案A換算へ戻し、placement許容も修正12の導出へ戻す。集約フォルダの右隣配置はmIV共通の候補比較 (同scaleで最短距離から2*sqrt(2)/ppp以内なら最小縦移動を優先) で保持する。markerの既存実描画回帰は維持し、等距離 / 1物理px差 / 明確差の単体回帰を追加する。vendor sourceは `git diff a5218a9cc -- vendor/epaint/src` が空であることを確認し、PATCHESの差は利用者決定の短文だけにする。今回のcargo・コンパイル・テスト・画像更新は未実施。
- 修正12回目当時のソース照合記録: 全207行を監査表へ収録し、旧fixture203行を一致と記録したが、実行での確認ではなかった。修正15のlib全件で上記の検査寿命と入力消費順の見落としが判明したため、当時の「不一致0行」を移行後の実行結果の保証には使わない。旧版に対応しない共通helper / helperテスト4行は比較対象外。単一pass type iconの旧5000×5000、prepare boundaryの旧480×320というソース由来の条件は維持する。本番の#8892採用も変更しない。
- 修正12回目の統括判断 (2026-12-15): 各テストは **0736fb97fで実際に検査していた論理領域** を保つ。元の `with_size` の値への統一より優先し、既存の期待値は変えない。旧kittestは初回 `input.clone()`、次回以降 `input.take()` を渡し、RawInputは `screen_rect.take()` するため、context setup内でzoomを予約したfixtureは後続入力でSに戻る一方、初回描画callback内で予約したfixtureはS/scaleが検査領域になる。後者はnative DPIを最初の入力から与え、with_sizeと共通helperには検査領域S/scaleを渡す。例: What's Newの小画面200%は546.5×307を保持し、537ptの期待値を維持する。agent_integration・depth exportは旧検査領域1093×614を保持する。照会は解決済み。
- 修正12回目のfixture監査: `target/egui038-correction9-test-inventory.json` の全207行を対象とし、旧requested inputと旧checked/effective rectを区別してソースを照合する。元からある除算・倍率・resizeの式も、その文字列ではなく各段階で検査した領域を維持する。固定DPIの共通APIは `assert_logical_viewport(ctx, checked_logical_size, native_ppp)`、fixtureは `with_size(checked_logical_size).with_pixels_per_point(native_ppp)` とする。物理extentは検査領域×実効PPP。明示user zoomのテストは遷移と次のcanonical inputを分けて検査する。負の対照2件の320×240 / 240×120も維持する。監査結果は `target/egui038-correction12-fixture-audit.tsv` / `.json` に残す。新設の起動時8件は旧fixtureの移植ではなく、指定どおりlogical1093×614を検査する。
- viewport の丸め: 原本 0.37 `egui/src/context.rs:3406-3407` と 0.38 `:3442-3443` はどちらも `InputState::content_rect().round_ui()`。emath の両版 `gui_rounding.rs:18,58-59,158-162` は端点を q=1/32 pt に丸める。min=0 の fixture は各サイズ成分につき最大 q/2 pt、物理では q/2×実効PPP。加えて4回の f32 演算の数値誤差だけを見込む。`Vec2` の Debug は小数1桁で表示するため、ログの728.7等は0.1ptの量子化を意味しない。user zoom の遷移は内部の未丸め `InputState::content_rect` を倍率比で変換してから公開 getter が丸めるため、その pass は式で直接検査し、次の通常入力には q/2 の予算を使う。
- 修正11回目の両版比較 (修正12回目で単位を訂正): 新規1ファイル `src/startup_scale_parity_tests.rs` の `gpu_tests` は4対象 (startup_first_setup / startup_whats_new / previous_run_notice / content_restore_prompt) × native DPI 1.5 / 2.0、dark、**論理1093×614** の8件。理想的な物理 extent は1639.5×921 / 2186×1228で、両版 kittest の `wgpu.rs:175-178` が framebuffer を整数に四捨五入するため PNG は1640×921 / 2186×1228になる。整数pixelsから逆算して論理入力を変更しない。snapshot名は `startup_scale_parity_<対象>_ui150_dark` / `_ui200_dark`。font / themeはcontext setupで適用し、最初の描画から領域と native DPI をassertする。操作の画面内配置・clip・hover・press / releaseも検査する。0.37 / 0.38両方のAPIで自己完結させ、新しいviewport helperには依存しない。0736fb97fへの持ち込みは同ファイルを無変更コピーし、`src/lib.rs` に `#[cfg(all(test, windows))] mod startup_scale_parity_tests;` を追加する。前回終了通知のrenderer / report constructorがcrate内APIのためlibテストに置き、`gpu_tests` は既存nextestのGPU groupに自動で入る。統括runnerのfilterは `test(startup_scale_parity_tests::gpu_tests::)`。コンパイル・PNG生成・比較は未実施。
- vendor: `scripts/test-full.ps1` の vendor の行列と同じ形で流す (段 1 で追記: test-full と同じく **cargo-nextest** で流す。`vendor/egui-wgpu` の実 HWND のテストは 1 プロセスで winit の EventLoop を 1 回しか作れないので、`cargo test` で同じプロセスに 2 本並ぶと `RecreationAttempt` で落ちる。nextest はテストごとに別プロセス) (既定の feature では重点の回帰が走らないため): `vendor/egui --lib` と **`vendor/egui --tests`** (上流の `tests/ime.rs`・`tests/sizing_pass.rs` を含む)、`vendor/epaint --features default_fonts,color_fonts --lib`、`vendor/egui-winit --lib`、`vendor/egui-wgpu --features winit --lib` (surface・表示の色変換の `winit.rs` のテスト)、`vendor/eframe --no-default-features --features default_fonts,wgpu --lib`、同 `default_fonts,glow --lib`。
- `test-script` の版: 入力の所有の境界を変えるので、`.\scripts\test-lib-full.ps1 -Features test-script` (feature 付きの lib 全件、合成 pointer の `src/test_script/pointer_input.rs`・`observation_integration_tests.rs` を含む) と、eframe の実 Window witness `cargo test --manifest-path vendor/eframe/Cargo.toml --no-default-features --features wgpu,miv-test-script-window-witness --lib` ([development-build-and-test.md](development-build-and-test.md) の test-script の節)。段 1 の後に 1 回、段 2 の後にもう 1 回。
- 本体: `cargo check -p mimageviewer --bin mimageviewer-core`、`scripts/check_rust_warnings.py` (警告 0 の維持)、`cargo test -p mimageviewer --test integration ui_snapshot::`、`.\scripts\test-lib-full.ps1`。
- workspace の他 crate (musicvideo-editor / musicvideo-ui / egui-ime / vst3-host-tester) の check とテスト (vst3-host-tester は glow)。
- スナップショットが変わったら、変わった画像ごとに理由 (§2.2 のどの変更か、または §2.4 の文字の crate) を記録する。どちらでも説明できない変化は不具合として調べる。
- 順序: 段 1 のコミットで上の全部 (lib 全件を含む) を緑にする。段 2 を足したら、段 2 の関連 (vendor/egui の lib と tests、`src/ui_history_field.rs`・breadcrumb の tests) を流してから、lib 全件と `ui_snapshot` をもう一度流す (段 2 はすべての widget の押下先に効くため)。段 2 を外す場合は段 1 の結果がそのまま有効。

## 9. 利用者に実機で見てほしい点 (案、最終報告で確定)

- 日本語の IME: 検索欄・名前変更・タグ入力で変換中の文字と候補窓の位置。別の窓 (F12 の別ウィンドウ) へ移って戻った後、別の入力欄へクリックで移った後。
- #43 (統括判断 2026-12-15): 入力欄で選択のドラッグを続けながら日本語を入力し、変換中の文字・確定・取消を確認する。特に検索欄と名前変更の欄。同じ欄への新しい押下では中断され、継続ドラッグだけでは再中断しないことも確認する。実機確認は未実施。
- 文字の見た目: 日本語の文字の上下位置・欠け (全角記号)、入力欄の文字の縦位置。
- スクロール: 一覧のホイール・touchpad・タッチのスクロール、スクロールバーの hover の表示。
- 複数ウィンドウ: F12 の別ウィンドウの開閉、窓を動かした直後に閉じて開き直したときの位置、窓をまたぐ D&D、DPI の違うモニタの間の移動、窓の大きさの変更と最小化からの復帰。
- 動画・音声: 一覧から動画を全画面で開いて戻る、動画→音声モードの往復 (native presenter と egui の surface の行き来)。
- 表示の色変換 (§1.931) を入れた状態と切った状態で、画面の取り込み (スクリーンショット・コピー) が今までどおりか。
- 段 2 を入れた場合: 履歴の × と行の境界で押してずらして離す操作、ボタンを押したまま少し動かして離す操作。

## 12. 第2版の反映 (独立レビュー 1 回目、Sol xhigh、REVISE)

| 指摘 | 確認 | 反映 |
| --- | --- | --- |
| P2: 証跡と集約の押下先の持ち越し規則が違う (focus の喪失) | `context.rs` の証跡は `WindowFocused(false)` で外し、`interaction.rs::interact` は `PointerEvent` だけを読むので外さない。指摘どおり | §5.2 を「押下先の決定を 1 か所にし、終端の規則は証跡を正とする」に改め、集約の挙動の変化を明記。位置なしの押下の fallback を外した。§5.3 に形を足した |
| P2: 寸法だけの `ColorImage` fixture は機械的に移せない | 3 ファイル、最大 8000×8192、0.38 の `new` は一致を assert。指摘どおり | §2.1 に test 専用 feature の `ColorImage::metadata_only` を足す方針 |
| P2: 文字の crate (harfrust・skrifa・vello_cpu) も上がる | `Cargo.lock` と上流 `epaint/Cargo.toml` で確認 | §0・§2.4 |
| P2: §8 のコマンドでは重点の回帰が走らない。上流 TextEdit の IME 中断と既存の IME 隔離テストの期待 | `test-full.ps1` の vendor の行列、`egui-wgpu` の既定 feature に `winit` が無いこと、`ime_interrupt_tests.rs` の再要求の期待を確認 | §8 を行列に、§3.3 に TextEdit と期待の分け方、§9 に確認の観点 |
| P3: `.size()` は非推奨、`sizing_pass` は `Option<bool>`、`TextureMeta::resolution`、`Primitive::Clear`、構築の件数 | 上流の該当箇所で確認 | §0・§2.1 |

第3版の反映 (独立レビュー 2 回目、REVISE):

| 指摘 | 確認 | 反映 |
| --- | --- | --- |
| P2: focus の喪失で候補だけ外し進行中の drag を残すと所有が分かれる | `interact` は前の `dragged` を引き継ぎ、新しい drag は `dragged` が空のときだけ。指摘どおり | 段 2 で所有の規則を動かさない設計に絞った (§5.2)。focus の喪失の不整合は範囲外の起票候補 (§5.5) |
| P2: 事前計算に Escape・long touch の所有の変更が入らない | `interact` の前処理の順序を確認 | 事前に作るのは幾何のヒットテストの列だけにし、所有の変更は `interact` に残した (§5.2)。Escape + 押下の回帰を足した (§5.3) |
| P2: 本体の `test-script` の回帰が実行計画に無い | `src/test_script/pointer_input.rs` 等を確認 | §8 に feature 付きの lib 全件と実 Window witness |
| P3: 影響範囲の記述の矛盾、fixture の最大寸法 | `gpu_lanczos.rs` の `[8000, 8192]` | §5.2 の影響の記述、§2.1・§12 の寸法 |

## 10. まれな失敗

- 本更新は失敗の回復処理を足さない。まれな失敗は CLAUDE.md の既定の割り切り (ログ + 通知) による。

## 11. 日程

- v6.3 (2026-12-20 夜) に間に合わせる前提で、段 1 の lib 全件の緑を 12-17 中、段 2 を 12-18 までに目標とする。見込みが崩れた時点で統括へ知らせる。
