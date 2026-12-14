# egui 一式 0.37 → 0.38 更新の計画 (§1.1071)

- 版: 第1版 — 2026-12-15 (設計担当 ClaudeCode Opus 5.5。独立レビュー前)
- ブランチ: `chore/egui-038-1071` (worktree `G:\home\mimageviewer-egui038`、基点 master `0736fb97f`)
- 正本の項目: [next-release-backlog.md](next-release-backlog.md) の §1.1071。前回の更新記録は [egui-0.37-update-plan.md](egui-0.37-update-plan.md)。
- 出どころの表記: 本書の事実は (a) コードの参照 (上流 crate の展開物と vendor の比較)、(b) 上流 CHANGELOG の記述、(c) 未確認 の 3 つに限る。実行時の挙動の観測は無い (エージェントは製品を起動しない)。

## 0. 結論

- **wgpu と winit の版は変わらない** (egui-wgpu 0.38 の依存は `wgpu = "30.0"`、egui-winit / egui-wgpu は `winit = "0.30.13"`。0.37 と同じ)。統括への wgpu の相談は不要。変わる依存は `accesskit_winit` 0.34.0 → 0.34.2 (semver 内) だけ。MSRV は 1.95 のまま。
- vendor の 5 crate (egui・eframe・egui-wgpu・egui-winit・epaint) の mIV 差分は、試しの 3-way merge (`git merge-file`、基点 = 0.37.0 原本、相手 = 0.38.0 原本) で **衝突 29 hunk** (egui 4 / eframe 10 / egui-wgpu 12 / egui-winit 2 / epaint 1)。残り 42 ファイルは自動で合わさる (意味の確認は要る)。0.37 の更新 (非表示処理の大改修) より小さい。
- 本体側の最大の作業は **`ColorImage` の内部の非公開化** (#8714)。`ColorImage { size, pixels, source_size }` の構築が本体に約 100 か所、`.size` / `.pixels` の読み書きが数百か所 (grep の概数、コンパイラで確定する)。機械的に `ColorImage::new` / `.size()` / `.pixels()` / `.pixels_mut()` / `.with_source_size()` へ移す。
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
| `ColorImage` の内部を非公開 (#8714) | 本体の構築約 100 か所・読み書き多数。vendor の mIV 新規ファイル (`egui-wgpu/src/display_color.rs`・`renderer.rs`・`winit.rs`・`capture.rs`、eframe `wgpu_integration.rs`) も `.pixels` を使う | 機械的に置き換える。0.38 には所有権を取り出す API (`into_pixels` 相当) が無い。本体で `raster.pixels` 等を move している箇所は mIV 独自の型が大半 (grep では `ColorImage` の move は未確認)。`ColorImage` から Vec を取り出す必要が出たら、複製で済ませず epaint に `into_pixels(self)` を足す mIV 差分 1 件で受ける (大きな画像の複製を毎フレームに足さないため。§1 の取り込み時に PATCHES.md へ記録) |
| `UiBuilder::sizing_pass` がメソッドに (kittest の差分から) | vendor・本体で `builder.sizing_pass = true` を使っていればコンパイルエラー | `.sizing_pass()` へ |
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
| `request_focus` が既にフォーカスを持つ widget では IME を中断しない (#8885) | §3.3 | §3.3 |
| egui-winit の IME 候補位置の送り直しを「変わったとき・失ったかもしれないとき」だけに | §3.3 | §3.3 |
| `WindowEvent::Moved` で再描画しない (#8947) | §3.2 | §3.2 |
| 子 viewport が root の `transparent` を継承 (#8963) | mIV の root は `transparent` を指定していない (本体の grep で `with_transparent` 0 件)。継承しても `None` のまま | 採る。影響なし |
| surface の大きさを `surface_size(window)` で取る (iOS 用、#8840) | Windows では `inner_size` と同じ (`egui-wgpu 0.38 winit.rs::surface_size` は `cfg!(target_os = "ios")` のときだけ `outer_size`)。mIV の §1.395 surface 寸法制約 (`window_size_limit.rs`) と同じ場所 | 採る。§1.395 の制約の後で使う順序を保つ |
| surface の作り直しで古い surface を先に drop (DirectComposition は 1 窓 1 target、#8963) | mIV の動画 native presenter は eframe の surface とは別の D3D11 経路 (未確認、取り込み時に確かめる) | 採る |
| immediate viewport の `about_to_wait` で event loop context を有効に (#8832) | mIV の `run.rs` は既に `about_to_wait` 全体を `with_event_loop_context` で包んでいる (衝突 hunk の mIV 側)。同じ修正を mIV が先に持っている | mIV 側を残す |
| immediate viewport の `ViewportCommand::Screenshot` (#8743) | mIV の capture 差分と同じ関数 | 両方を合わせる |
| kittest の `Harness::run` が単一 pass のフレームまで待つ (#8926) | `request_discard` を毎フレーム出す UI のテストが `max_steps` で失敗し得る | 失敗したらテストの UI が毎フレーム discard していないかを調べる。テストの期待を弱めない |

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
- 判断: (1) 上流の「focus を得たら `ime_cursor_rect_px = None`」を `on_focused` に入れる。(2) mIV の `ImeEvent::Enabled/Disabled` の配送を残し、`Ime::Enabled` で `ime_cursor_rect_px = None` も行う (両方)。送り直しの条件の縮小は採る (Windows の IME も「失ったかもしれないとき」に送り直すので、候補窓の位置は保たれる見込み。**未確認**で、利用者の実機確認の重点にする)。mIV の detached / 複数 viewport では viewport ごとに `egui_winit::State` があり、`ime_cursor_rect_px` も窓ごと (取り込み時に確かめる)。

### 3.4 その他の所有の境界

- egui `context.rs` の上流の変更 (フォントの遅延生成 `fonts_or_create`、`text_options`、zoom の初回) は mIV の Stage 7 (未公開のフォント予約の保持) と同じ領域。自動で合わさったが、予約の寿命が変わらないことをテスト (`vendor/egui` の既存回帰) で確かめる。
- egui-wgpu `winit.rs` の衝突 12 hunk は、mIV の surface 寸法制約 (§1.395)・既定構成の失敗 (§1.429)・表示の色変換 (§1.931)・texture の配送 (Stage 3) と、上流の `transparent` / `present_with_transaction` / `surface_size` / drop-before-recreate の重なり。上流の macOS 専用の部分は Windows では空になる。mIV の各差分の不変条件 (PATCHES.md の各節) を 1 つずつ残す。
- eframe `wgpu_integration.rs` の衝突 3 hunk・`glow_integration.rs` の衝突 5 hunk (glow は vst3-host-tester だけ)・`epi.rs` のテストモジュールの衝突 1 hunk は、両方を残す。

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

- `context.rs` で、各 `PointerButton { pressed: true }` のヒットテスト結果 (`WidgetHits`: click と drag) を押下の順に 1 回だけ作り、それを `pointer_button_targets` の証跡と `interaction::interact` の両方に渡す。`interact` は `PointerEvent::Pressed` の n 番目に、n 番目の押下の `WidgetHits` を使う。押下の位置の情報が無い経路 (合成の押下など) は今の `hits` を使う (その経路を列挙して PATCHES.md に書く)。
- 押下先の持ち越し規則 (`potential_click_id.is_none()` のときだけ設定、離しで解除、`WindowFocused(false)` で解除) は変えない。証跡側の `capture` の規則と同じであることをテストで固定する。
- 新しい状態・時間窓・再試行は足さない。`InteractionState` に field を足さない (押下ごとの hits は pass の中だけの値)。
- 影響: すべての widget のクリックとドラッグの開始の押下先。同じ pass で押して動かす場合だけ結果が変わる (今は最後の位置、修正後は押した位置)。押して動かさない・pass をまたいで動かす通常の操作は変わらない。

### 5.3 回帰

- `vendor/egui` に: 押下と境界をまたぐ移動が同じ pass、離しが次の pass で、押した側が click になる (両方向)。drag の開始も押した側。証跡と集約の押下先が一致する。
- 本体: `src/ui_history_field.rs` の tests と `breadcrumb_button_tests` の境界のテスト (§1.1074 §7) に「押下と移動が同じ束、離しが次の pass」の形を足し、`Pick` / `Delete` が押した側になることを確かめる。§1.1074 の部品側の回避は無いので、部品のコードは変えない。

### 5.4 段 2 を入れない場合

- 段 1 だけで master に入れられる (段 2 は別コミット)。段 2 の独立レビューで合意が取れなければ外し、§1.1074 の P2 は「egui 側の未修正の制限」として backlog に残す。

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

- vendor: `cargo test --manifest-path vendor/<crate>/Cargo.toml --lib` (epaint は `--features default_fonts,color_fonts`、0.37 と同じ)。
- 本体: `cargo check -p mimageviewer --bin mimageviewer-core`、`scripts/check_rust_warnings.py` (警告 0 の維持)、`cargo test -p mimageviewer --test integration ui_snapshot::`、`.\scripts\test-lib-full.ps1`。
- workspace の他 crate (musicvideo-editor / musicvideo-ui / egui-ime / vst3-host-tester) の check とテスト (vst3-host-tester は glow)。
- スナップショットが変わったら、変わった画像ごとに理由 (§2.2 のどの変更か) を記録する。理由が §2.2 に無い変化は不具合として調べる。

## 9. 利用者に実機で見てほしい点 (案、最終報告で確定)

- 日本語の IME: 検索欄・名前変更・タグ入力で変換中の文字と候補窓の位置。別の窓 (F12 の別ウィンドウ) へ移って戻った後、別の入力欄へクリックで移った後。
- 文字の見た目: 日本語の文字の上下位置・欠け (全角記号)、入力欄の文字の縦位置。
- スクロール: 一覧のホイール・touchpad・タッチのスクロール、スクロールバーの hover の表示。
- 複数ウィンドウ: F12 の別ウィンドウの開閉、窓を動かした直後に閉じて開き直したときの位置、窓をまたぐ D&D。
- 段 2 を入れた場合: 履歴の × と行の境界で押してずらして離す操作、ボタンを押したまま少し動かして離す操作。

## 10. まれな失敗

- 本更新は失敗の回復処理を足さない。まれな失敗は CLAUDE.md の既定の割り切り (ログ + 通知) による。

## 11. 日程

- v6.3 (2026-12-20 夜) に間に合わせる前提で、段 1 の lib 全件の緑を 12-17 中、段 2 を 12-18 までに目標とする。見込みが崩れた時点で統括へ知らせる。
