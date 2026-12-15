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

`Sides` の重なり (#8783)、U+202F/U+2007 で改行しない (#8845)、`DragValue` の Escape (#8924。mIV の §1.445 の `drag_value.rs` 差分と同じファイル、自動で合わさる)、context menu の再右クリック (#8925)、`CompletionPopup` (#8901・#8932)、Window の title bar のアイコン (#8929) と title bar ドラッグの `current_pos` (#8955。mIV の §1.728 resize grip と同じファイル、衝突 3 hunk)、フォントの初回前 panic (#8954)、zoom の初回 content_rect (#8892)、glyph rasterizer の高速化 (#8789)。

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

### 3.4 その他の所有の境界

- egui `context.rs` の上流の変更 (フォントの遅延生成 `fonts_or_create`、`text_options`、zoom の初回) は mIV の Stage 7 (未公開のフォント予約の保持) と同じ領域。自動で合わさったが、予約の寿命が変わらないことをテスト (`vendor/egui` の既存回帰) で確かめる。
- egui-wgpu `winit.rs` の衝突 12 hunk は、mIV の surface 寸法制約 (§1.395)・既定構成の失敗 (§1.429)・表示の色変換 (§1.931)・texture の配送 (Stage 3) と、上流の `transparent` / `present_with_transaction` / `surface_size` / drop-before-recreate の重なり。上流の macOS 専用の部分は Windows では空になる。mIV の各差分の不変条件 (PATCHES.md の各節) を 1 つずつ残す。
- eframe `wgpu_integration.rs` の衝突 3 hunk・`glow_integration.rs` の衝突 5 hunk (glow は vst3-host-tester だけ)・`epi.rs` のテストモジュールの衝突 1 hunk は、両方を残す。

### 3.5 縦の間隔 `item_spacing` を 0.37 の値に保つ (段 1 の実装中に追加)

- 事実: 0.38 で egui の既定 `item_spacing` の縦が 3.0 → 4.0 になった (上流の CHANGELOG に記載なし)。縦に並ぶ widget ごとに 1 px 伸び、ラベル・チェックボックス・折りたたみ見出し・ボタンの列の全部に効く。実際の画面でも同じだけ伸びる。
- 判断: mIV 側で 0.37 の値 `vec2(8.0, 3.0)` に戻す。0.38 の見た目として受け入れない。
- 理由: (1) mIV のダイアログ・固定パネルは 0.37 の詰め具合で大きさを決めている。起動時ダイアログの「1093×614 で確定・閉じる操作が全部見える」の決まりと、`tests/support/scroll_layout.rs` の高さの計算が前提にしている値で、1 行 1 px の積み重ねで 1 画面に収まる量が減る (利用者に相談の要る通常の使い方の退行になり得る)。(2) 上流が告知していない既定値の変更で、上流の不具合修正 (§2.2 の CJK の基準線など) とは違い、mIV が受け取る利点が無い。(3) 前例: os_theme は 0.37 より前の ScrollArea の見た目を同じ所有境界で保っている (この判断で helper を `apply_legacy_spacing_and_scrollbar_style` に改名し、間隔も同じ所で入れる)。
- 実装: `os_theme` の `apply_resolved_with_contrast` から Light / Dark の両 Style に当てる (UI スナップショットも同じ helper を通るので、テストと実際の画面が同じ値になる)。値は 0.37 の既定を写した定数にし、`Spacing::default()` を参照しない。os_theme を通らない動画編集 (別 exe) も起動時に同じ値を入れる。開発用の vst3-host-tester・tools/*_lab は触らない。
- 症状パッチではない: スタイルの値を明示して選ぶ設計の判断で、§3.1・§3.2 と同じく 0.37 の挙動を保つ移植である。
- 段 1 の修正 2 回目でスナップショット 9 枚の描画領域を +24 px 広げたのは、この判断の前の手当てで、修正 3 回目で元に戻す。

### 3.6 代替フォントの縦位置の補正を 0.38 の字の置き方に合わせて導き直す (段 1 の実装中に追加)

- 事実: 0.38 の epaint は、行の中のすべての字を primary の書体の ascent を基準線に置く (`glyph.pos.y = font_ascent + 0.5 * (line_height - font_height)`)。0.37 の、代替書体ごとの ascent と行高差の項は無くなった。`src/ui_fonts.rs` の代替フォントの補正 (`AlignRowVisualCenter`・`AlignGlyphCenter`・`Fixed`) は 0.37 の置き方を式に持っていたため、そのままでは簡体字・ハングルが日本語より約 3 px 上に浮き、Meiryo Bold を選んだ行では絵文字が沈んだ (UI スナップショットで統括が目視)。
- 判断: 補正の式を 0.38 の置き方から導き直す (`factor = (目標の中心 - A_p) / s + c_f`)。式に代替書体の ascent・行高は入らない。`Fixed` の 3 つは、実際のフォントのメトリクスから 0.37 と 0.38 の基準線の差を求めて換算し、0.37 の見た目の位置を保つ。ツールバーの 3.5 pt は primary 自身の基準線なので変えない。
- 色付き絵文字 (Segoe UI Emoji、COLR): 基の glyph の外形と、epaint が実際に描く範囲 (vello_cpu で描いてから不透明でない画素へ切り詰める) は縦の範囲が違う。中心は epaint と同じ経路で見本の 4 字を 128 ppem に描いて測る。0.37 ではこの測り違いを旧式の行高差の項が一部打ち消していた。数学文字 (Cambria) は色付きではないので外形で測る。
- 費用 (ui-responsiveness §4): 絵文字の計測はフォント定義の組み立ての中で走り、起動時は UI スレッドで行う。結果は (フォントの path・face index・見本の並び) を鍵にプロセスで 1 回だけ保持し、フォントや微調整を変えても測り直さない。失敗も保持する。計測用にフォントファイルを複製しない。perf の `ui_fonts` / `colr_center_measure` (ms・見本の数・成否) と `ui_fonts` / `font_definitions_build` (ms・cache の当たり外れ・絵文字を測ったか) を出す。dev-runtime (opt-level 2) の実測 (各 3 回の最小 / 中央値): 冷えた状態の既定の組み立て 30.1 / 31.7 ms、絵文字の計測だけ 4.1 / 4.5 ms、Meiryo への切り替え (絵文字は保持済み) 26.1 / 31.5 ms。絵文字の計測はプロセスで 1 回の 4 ms 台で、組み立ての残り (約 26 ms) は従来からあるフォントファイルの読み込み。固定の値を前もって求めて計測を省く案 (Segoe UI Emoji の版ごとの表) は、Windows の更新でフォントが変わると外れ、外れたことに気づく手段が要るため採らない。
- テスト: `ui_fonts::placement_tests` が、既定・Meiryo・Meiryo Bold・BIZ UDPGothic を primary にして `今测這한💗𝓈` を 1 行に置き、glyph の位置と atlas の範囲から描かれる矩形の中心を求め、日本語との差を許容幅 (epaint の丸めの段の和から導いた、通常の字で 1.53 物理 px) で検査する。外れた字は全部まとめて報告する。
- 見た目の変化 (0.37 との比較): 絵文字は UI の各所で 0.37 より 2〜3 px 上 (サムネイルの大きなフォルダの絵文字は 4〜5 px 上) になり、日本語の中心に揃う。簡体字・ハングルは 1〜3 px 動いて日本語に揃う。色付き字の描き方 (vello_cpu) が変わったので、絵文字の輪郭のにじみも少し変わる。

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

- vendor: `scripts/test-full.ps1` の vendor の行列と同じ形で流す (段 1 で追記: test-full と同じく **cargo-nextest** で流す。`vendor/egui-wgpu` の実 HWND のテストは 1 プロセスで winit の EventLoop を 1 回しか作れないので、`cargo test` で同じプロセスに 2 本並ぶと `RecreationAttempt` で落ちる。nextest はテストごとに別プロセス) (既定の feature では重点の回帰が走らないため): `vendor/egui --lib` と **`vendor/egui --tests`** (上流の `tests/ime.rs`・`tests/sizing_pass.rs` を含む)、`vendor/epaint --features default_fonts,color_fonts --lib`、`vendor/egui-winit --lib`、`vendor/egui-wgpu --features winit --lib` (surface・表示の色変換の `winit.rs` のテスト)、`vendor/eframe --no-default-features --features default_fonts,wgpu --lib`、同 `default_fonts,glow --lib`。
- `test-script` の版: 入力の所有の境界を変えるので、`.\scripts\test-lib-full.ps1 -Features test-script` (feature 付きの lib 全件、合成 pointer の `src/test_script/pointer_input.rs`・`observation_integration_tests.rs` を含む) と、eframe の実 Window witness `cargo test --manifest-path vendor/eframe/Cargo.toml --no-default-features --features wgpu,miv-test-script-window-witness --lib` ([development-build-and-test.md](development-build-and-test.md) の test-script の節)。段 1 の後に 1 回、段 2 の後にもう 1 回。
- 本体: `cargo check -p mimageviewer --bin mimageviewer-core`、`scripts/check_rust_warnings.py` (警告 0 の維持)、`cargo test -p mimageviewer --test integration ui_snapshot::`、`.\scripts\test-lib-full.ps1`。
- workspace の他 crate (musicvideo-editor / musicvideo-ui / egui-ime / vst3-host-tester) の check とテスト (vst3-host-tester は glow)。
- スナップショットが変わったら、変わった画像ごとに理由 (§2.2 のどの変更か、または §2.4 の文字の crate) を記録する。どちらでも説明できない変化は不具合として調べる。
- 順序: 段 1 のコミットで上の全部 (lib 全件を含む) を緑にする。段 2 を足したら、段 2 の関連 (vendor/egui の lib と tests、`src/ui_history_field.rs`・breadcrumb の tests) を流してから、lib 全件と `ui_snapshot` をもう一度流す (段 2 はすべての widget の押下先に効くため)。段 2 を外す場合は段 1 の結果がそのまま有効。

## 9. 利用者に実機で見てほしい点 (案、最終報告で確定)

- 日本語の IME: 検索欄・名前変更・タグ入力で変換中の文字と候補窓の位置。別の窓 (F12 の別ウィンドウ) へ移って戻った後、別の入力欄へクリックで移った後。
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
