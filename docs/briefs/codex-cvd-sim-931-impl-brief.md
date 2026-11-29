# 実装指示書: §1.931 色覚シミュレーション (表示だけの校正)

担当: Codex GPT-6.1 Sol / high (実装)。設計・検収: ClaudeCode Opus 5.5 / high。
ブランチ: `cvd-sim-931` (この作業ツリー `C:\home\mimageviewer\.claude\worktrees\cvd-sim-931-616265`)。
**正本は設計書 [docs/cvd-simulation-plan.md](../cvd-simulation-plan.md)**。特に §3.3・§3.4・§5.3・§5.4 (5.4.1〜5.4.6)・§6.1・§7 を
最初に全部読むこと。設計書と食い違う、または前提がコードと合わないときは、勝手に変えずに止めて報告する。

## 0. 決まり (必ず守る)

- **cargo のビルド・テスト・check・clippy を一切実行しない** (PC の負荷対策、利用者決定)。`cargo fmt` (引数なし) だけは実行してよい。
  テストは書くだけ書き、実行は設計担当が `run-heavy.ps1` 経由で行う。コンパイルが通らない可能性がある所は、報告に書く。
- 製品のバイナリを起動しない。
- git の commit・branch 操作をしない (設計担当が行う)。
- 書き込みは §1 の範囲だけ。範囲外を直す必要が出たら止めて報告する。
- 区切りで止めて報告しない。全部を終えてから報告する。止めてよいのは、設計判断が要るときと前提の矛盾を見つけたときだけ。
- まれな失敗 (テクスチャを作れない等) は既定の割り切り: ログ + 通知 (または変換をせずに今の経路で描く)。再試行・回復の仕組みを足さない。
- detached viewer の述語・viewport の振り分けには触れない (CLAUDE.md の凍結ルール)。触れる必要が出たら止めて報告する。
- 独立レビューを受けた、と文書に書かない (受けていない)。実装記録は「実装担当の内部確認」と書く。
- UI 文字列に絵文字や環境依存の記号を使わない。

## 1. 書き込んでよい範囲

新規:
- `src/cvd_sim.rs` — 型・程度・変換の生成と CPU の参照関数
- `vendor/egui-wgpu/src/display_color.rs`、`vendor/egui-wgpu/src/display_color.wgsl` — 変換の型と pass (Painter と native overlay で共用)
- `src/video/native_presenter/cvd_pipeline.rs`、`src/video/native_presenter/shaders/video_cvd.hlsl` — D3D11 の変換 pass

既存 (必要な所だけ):
- `vendor/egui-wgpu/src/{lib.rs, winit.rs, capture.rs}`、`vendor/egui-wgpu/PATCHES.md` (差分台帳に節を足す)
- `src/lib.rs` (module 登録)、`src/app.rs` (App の状態・`poll_video`・`native_video_presenter_config`)、`src/app/update_phases.rs`、
  `src/app/native_video.rs`、`src/ui_fullscreen.rs`、`src/ui_fullscreen/page_overview.rs`
- `src/settings.rs`、`src/settings_transfer.rs`
- `src/keymap.rs`、`docs/keymap.ini.default`、`docs/keymap-spec.md`
- `src/ui_adjustment_panel.rs`
- `src/video/mod.rs`、`src/video/native_presenter/{mod.rs, render_core.rs}`、`build.rs` (`compile_video_presenter_shaders` に HLSL を足す)
- `.config/nextest.toml` は触らない (GPU テストは `gpu_tests` という名前の module に置けば自動で gpu group に入る。docs/gpu-test-groups.md)
- 文書: `docs/cvd-simulation-plan.md` の末尾に「§10 実装記録」を足す。`docs/display-pipeline.md`・`docs/video-architecture.md`・
  `docs/architecture-overview.md` (vendor/egui-wgpu の行)・`docs/preset-and-adjustment.md` に、短い節またはリンクを足す。
- 公開文書 (`htdocs/`) と `tests/snapshots/*.png` は触らない (設計担当が行う)。

## 2. 作るもの

### 2.1 `src/cvd_sim.rs`

- `CvdSimKind { Protan, Deutan, Tritan, Achromat }`、程度 `severity_percent: u8` (10〜100、10 刻み、既定 100)。
- 変換の値 `[[f32;3];3] × 2 + 法線 [f32;3]` を作る関数。§3.3 のとおり:
  - 1 型・2 型: Machado 2009 の 0.0〜1.0 の 11 行列の表。程度の両隣の 2 行列を線形補間する (10 刻みなので実際は表の行そのもの)。
    数値は DaltonLens-Python の `daltonlens/simulate.py` (MIT) の `machado_2009_matrices` から写す。採取元の URL と commit を
    コメントに書く (commit が分からなければ報告に書く。設計担当が確かめる)。論文の引用 (Machado, Oliveira, Fernandes 2009,
    IEEE TVCG 15(6)) もコメントに書く。2 つの行列は同じ、法線はゼロ。
  - 3 型: Brettel 1997 の 2 行列と分離平面の法線 (libDaltonLens `libDaltonLens.c`、Unlicense。設計書 §3.4 の値)。
    程度は線形 RGB 上で原色と線形補間: `M_s = (1-s)·I + s·M` を両方の行列に。
  - 1 色覚: 3 行とも `[0.2126, 0.7152, 0.0722]`。程度は無視。
- CPU の参照関数 `simulate_srgb8([u8;4] premultiplied) -> [u8;4]`: 設計書 §5.4.2 の式 (unpremultiply → sRGB 復号 → `dot(rgb,n) >= 0` で行列を選ぶ →
  切り詰め → 符号化 → premultiply、alpha 0 は加算の色として `E(F(D(p)))`) をそのまま書く。GPU の結果の照合に使う。
- 背景色 1 つを変換する関数 (V8 用、不透明)。
- vendor の型 (`egui_wgpu::DisplayColorTransform` 等、2.2) への変換。

### 2.2 `vendor/egui-wgpu` (描画器 (1) と (2) の共通の pass)

- 公開型 `DisplayColorTransform { m1: [[f32;3];3], m2: [[f32;3];3], n: [f32;3] }` と、`egui::Context` の data に置く・読む helper
  (`presented_pass.rs` と同じ `insert_temp` / `get_temp` の形、key は固定の `egui::Id`)。
- `DisplayColorPass`: 中間テクスチャ (viewport ごと、target と同じ形式、`TEXTURE_BINDING | RENDER_ATTACHMENT | COPY_SRC`、
  sRGB 形式なら非 sRGB の view を `view_formats` で許可) と、全画面三角形で target へ写す pipeline。WGSL の式は §5.4.2 のとおり
  (非 sRGB の view で読み、復号・変換・符号化、target が sRGB 形式なら `D(p')` を書く)。
- `Painter::paint_and_update_textures_impl`: Context の data に変換があれば、egui を中間テクスチャへ描き、
  - capture の要求があれば中間テクスチャから**変換前**を readback し (`CaptureState` の readback 部分を使う。capture の texture を
    別に持たず中間テクスチャに寄せてよい)、
  - 変換 pass で surface へ写す。
  - 変換が無ければ今と同じ (capture の経路も含めて変えない)。
  - capture だけのフレームでは `presented_pass` を進めない (今と同じ)。
  - readback のチャンネル順の判定に sRGB の 2 形式 (`Rgba8UnormSrgb` / `Bgra8UnormSrgb`) を足す。
  - 中間テクスチャの解放: 変換が無くなった時、viewport の削除 (`set_window(id, None)` の共通 helper)、surface の作り直し、GC。
- 作れなかったときは `log` で記録し、そのフレームは変換なしで描く (通知は App 側。2.4)。
- `PATCHES.md` の差分台帳に「§1.931 表示の色変換」の行と節を足す。

### 2.3 App の状態・設定・UI

- `Settings` に `cvd_sim_kind` (最後に選んだ型、既定 2 型) と `cvd_sim_severity_percent` (既定 100) を足す。`sanitize` で範囲に丸める。
  環境設定の OK の全体差し替えで巻き戻らないよう、`downscale_smoothing_percent` と同じく live 値を引き継ぐ (`src/settings.rs` の該当箇所)。
  設定の持ち運び表 (`src/settings_transfer.rs`) では、`downscale_smoothing_percent` と同じ分類 (環境設定外で管理する表示状態) にする。
  リリース済みの設定に足すだけの新しい欄なので、旧版の設定を読めば既定値になる (移行は不要)。
- ON/OFF は App の実行時の状態 (保存しない、起動時はオフ)。持ち主は 1 か所 (`CvdSimState` 等)。
- 毎フレーム、ON なら変換を Context の data に置き、OFF なら消す。状態が変わったフレームでは全 viewport に `request_repaint_of`。
- ON の間の隅の表示: 本体の egui の各 viewport の右下に小さく「色覚シミュレーション: 2 型 100%」(1 色覚は「1 色覚」)。
  既存の配色 helper (`os_theme`) と `ui.visuals()` の色を使い、固定の gray を足さない。入力を奪わない (interactable にしない。
  受動 overlay の Area を全画面にしない — メモリの教訓)。native 動画の全画面は 2.5 の overlay が描く。
- 中間テクスチャを作れなかったことを知る経路があれば、通知 (既存の一時通知) を 1 回出してオフに戻す。無ければ報告に書く (設計担当が判断する)。
- 補正パネルのフィルタ欄 (`src/ui_adjustment_panel.rs`、「縮小時のなめらかさ」の近く) に「色覚シミュレーション (表示のみ)」の欄:
  ON/OFF のチェック、型の選択 (1 型 / 2 型 / 3 型 / 1 色覚)、程度のスライダー (10〜100%、10 刻み、1 色覚では無効)、
  短い説明「保存・書き出し・コピーには含まれません。見え方には個人差があり、目安です」。パネルは暗色固定なので、既存の欄と同じ
  helper を使う。用語は「1 型」「2 型」「3 型」「1 色覚」。「色盲」「色弱」は使わない。

### 2.4 キー操作

- `KeyAction`: `ViewCvdSimToggle` (既定 `Ctrl+Alt+V`、最後に選んだ型で ON/OFF)、`ViewCvdSimCycle` (既定なし。オフ → 1 型 → 2 型 → 3 型 → 1 色覚 → オフ)、
  `ViewCvdSimProtan` / `ViewCvdSimDeutan` / `ViewCvdSimTritan` / `ViewCvdSimAchromat` (既定なし。その型で ON、同じ型で ON ならオフ)。
  文脈 `Global`、Press、キーの繰り返しなし。`ini_name()` / `context()` / `trigger()` / `default_chords()` / `ALL_ACTIONS` / 表示名 /
  `docs/keymap.ini.default` / `docs/keymap-spec.md` を揃える。既定の `Ctrl+Alt+V` が既存の既定と競合しないことを、既存の競合検査のテストで
  確かめられるようにする (競合したら止めて報告)。
- 受け付ける入口は `ToggleAlwaysOnTop` と同じ所に揃える: `src/app/update_phases.rs` (本体の窓)、`src/ui_fullscreen.rs` (2 か所)、
  `src/ui_fullscreen/page_overview.rs`、`src/app/native_video.rs` (`native_video_shortcut_action` の明示の一覧 + resolve + dispatch の arm)。
  IME・文字入力のフォーカス・モーダルでの抑止も `ToggleAlwaysOnTop` と同じ条件。
- 切り替えたら、一時通知で「色覚シミュレーション: 2 型 100%」/「色覚シミュレーション: オフ」を出す。

### 2.5 native 動画 (設計書 §5.4.1 の配送の表と §5.4.3 の出力経路の表のとおり)

- 新しい命令 `SetDisplayColorTransform` (latest-slot を 1 つ足し、`NATIVE_COMMAND_LATEST_SLOTS` を 36 に)。送り方は背景色
  (`set_native_video_canvas_color`) と同じ: `poll_video` のループで全プレイヤーへ毎回渡し、プレイヤー側の atomic 等で重複を除く。
- 出力の thread の arm は背景色の arm と同じ形 (停止中の再提示・背景の塗り直し)。**拡縮の準備を失効させない**
  (`VideoScalePreparationSignature` / `DisplaySurfaceRequestKey` に入れない)。overlay を dirty にする。
- `NativeVideoOutputConfig` に初期値の欄を足し、作成時と placement の切り替えでの作り直しの両方で適用する。
- `copy_frame_into_backbuffer`: ON の間は、back buffer へ書く処理 (V1〜V5) の書き先を、back buffer と同じ寸法・形式の中間テクスチャ
  (SRV + RTV) に替え、末尾で `cvd_pipeline` の pass を 1 回通して back buffer へ書く。各経路の shader には変換を混ぜない。
  中間テクスチャは遅延確保・寸法変更で作り直し・OFF で解放。pixel probe は ON の間は対象外。
- 背景色 (V8): 変換後の色で塗る。早期 return の比較は変換後の色で行う。
- overlay (V9): `vendor/egui-wgpu` の `DisplayColorPass` で、overlay を中間テクスチャへ描いてから overlay の surface へ写す。
  ON の間は overlay の右下に隅の表示を描く (HUD を隠しているとき・タイル表示のときも)。
- HLSL は `build.rs` の `compile_video_presenter_shaders` に足して FXC で事前に compile する。式は WGSL と同じ (B8G8R8A8_UNORM は非 sRGB)。

## 3. テスト (書くだけ。実行は設計担当)

- `cvd_sim` の単体: 程度 100% で採取元の表と一致、10% 刻みの各行、白・黒・灰色が (ほぼ) 変わらない、3 型の両方の半平面と境界の上の色、
  途中の程度、補間は切り詰めの前、premultiplied の式 (不透明・半透明・alpha 0 で RGB あり・完全透明)、背景色の変換。
- vendor egui-wgpu: `gpu_tests` という名前の module に、WGSL の結果と CPU の参照関数の一致 (非 sRGB / sRGB の両形式、
  上の alpha の 4 種)、ON × capture (readback が変換前)、OFF で今と同じ画素、viewport の削除で中間テクスチャが解放されること。
  vendor のテストは `cargo test -p egui-wgpu --features winit --lib` で流れる形にする。
- keymap: 既定・ini 名・文脈・競合検査・`native_video_shortcut_action` に入っていること・繰り返しで二重に切り替わらないこと。
- App の handler: 一覧・全画面・ページ一覧でトグルが効く、文字入力のフォーカス・モーダルで効かない、状態の変更で全 viewport に再描画が要求される、
  起動時はオフ。
- 設定: 持ち運び表の分類のテスト (既存の全欄の分類検査が通ること)、sanitize、環境設定の OK で live 値が残ること。
- native 動画: D3D11 の HLSL と CPU の参照関数の一致 (`gpu_tests` に置く)、命令の latest-slot の網羅、停止中の変更で再提示されること、
  新しい output が初期値で始まること、拡縮の準備の signature に入らないこと。
- UI スナップショット: フィルタ欄が変わる既存のスナップショットのテストがあれば、PNG は更新しない (設計担当が更新して目視する)。
  新しい欄のスナップショットのテストを足すなら、PNG の生成は設計担当に任せる。

## 4. 報告

最後に次を書く: 変更したファイルの一覧、設計書と違う所とその理由、コンパイルが通らない可能性がある所、未実装・不明な所、
流してほしいテストの filter (nextest の `-E` で書ける形)、vendor のテストの command、UI スナップショットに影響するテスト名。
