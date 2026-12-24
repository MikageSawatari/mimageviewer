# §1.1020 AI 着色 (Sana Manga Coloring v1) — 設計

V6 色差・RGB の追加と 4 方式への拡張は [§1.1156 の設計](ai-colorize-v6-plan.md) を参照。

- 状態: **設計確定 (R8 で ACCEPT、2026-12-08)**。R4 で ACCEPT の後、範囲を減らす S1 を試したが R5・R6 の指摘で取り下げて R4 の形に戻し、R7 で足した代役の色の追加も外して D7 の読み方を明記した。v6.0.0 に入れる (利用者決定 2026-12-06・12-08)。
- 担当: 設計・指示・検収 = ClaudeCode Opus 5.5 / high、実装 = Codex GPT-6.1 Sol / high、独立レビュー = 別の Sol / xhigh。
- 調査と決定の正本: `C:\home\mimageviewer-research\colorize-2026-12\report-2-comicolormate.md` §7 (§7.3 ort での動作試験、
  §7.4 決定 5 項目、§7.4.1 v2 見送り、§7.5 TensorRT 見送り)。本書はそれを mIV の構造に落とした設計で、決定を変えない。
- 本書の「(コード)」はリポジトリの該当箇所を読んだ事実 (HEAD `7c3488a4a` 時点の行番号)、「(試験)」は調査担当の ort-trial の
  計測、「(推測)」は未確認。**実行時の挙動について、設計担当自身の観測は無い。**

## 0. 利用者の決定 (変えない)

| # | 決定 | 出どころ |
| --- | --- | --- |
| D1 | モデルは Sana Manga Coloring v1 (PyTorch 版 `f2ac524`、ONNX INT8 版 `4ce79a17`) のみ。v2 は見送り | §7.4.1 |
| D2 | DirectML INT8 のみ。TensorRT なし。DirectML が使えなければ AI 着色は選べず理由を出す。CPU では実行しない | §7.4-3・§7.5 |
| D3 | 混ぜ具合 0〜100%、既定 100% | §0 追記 2 |
| D4 | 5 項目のタグ (雰囲気・時間帯・光・彩度・配色) を補正パネルのカラー化タブにプルダウンで出す。既定はすべて「おまかせ」。値は混ぜ具合と同じ所に持ち、色の保存結果の鍵に含める | §7.4-1 (12-07) |
| D5 | step キャッシュは既定で有効 (閾値 0.15)、UI なし | §7.4-2 |
| D6 | 約 2.7GB を MangaJaNai と同じ「追加モデル」として mIV の GitHub Release から取得。初回に大きさを示して確認。allowzero の書き換えは配布物側。Apache-2.0 の LICENSE・NOTICE を同梱 | §7.4-4 |
| D7 | 間に合わないページは AI 着色以外を済ませた白黒で見せ、着色が終わったら白黒からカラーへフェード。先読みで間に合ったページ・保存結果の読み返しは最初からカラー。フェードは表示中のページで完了したときだけ。**読み方 (統括 2026-12-08)**: 「間に合ったページ」= 色の仕上げ (§6.3) まで済んだページ。推論が終わっていても仕上げが済んでいなければ「間に合わない」側 (白黒 → フェード) として扱う。カラーから白黒へ戻すことはしない | §7.4-5 (12-07・12-08) |
| D8 | 既存の LUT カラー化の「白黒→カラーの切り替わりを見せない」要件 (`colorize_display_requires_final_effect` 等) は変えない | 同上 |
| D9 | VRAM の空きで挙動を変えない | §7.4-3、CLAUDE.md |

## 1. 全体像

```
edit result (raw→erase→local→conceal、source 解像度、色調補正・AI・crop なし)
   │  ここで 1 回だけ (CPU)
   └─▶ SanaInput: 濃淡の自動補正 100% → 輝度 → 短辺 512・長辺 1536 以下・32 の倍数へ縮小した u8 輝度 + その digest
          (以後は edit result が無い経路 (after-AI・PDF 保持結果・本) にも、この小さな値を持ち回る。§4.1)

色調補正 → final AI → スマートシャープ ─▶ base (カラー化の直前の画像)
   ─▶ [カラー化段] AI 着色: AiColorizeKey = f(SanaInput.digest, タグ, モデル, サンプラー版)
          結果あり → 色差を base の輝度へ合成 × 混ぜ具合 (§4.5)
          結果なし → ticket を取り、カラー化を飛ばす (= 白黒)。entry は Pending (base を持つ)
   ─▶ Creative LUT → post_filter ─▶ final composite
                                            │
   ticket が終端 (Ready / Failed) になったら、entry が持つ「仕上げ」の 1 回の遷移で
   base から色差合成 → LUT → post_filter を作り直して同じ key を置き換える (§6.3)。
   白黒を実際に描いていたページだけ、旧表示から新表示へフェード (§6.5)。
```

- **色だけを別に持つ**。Sana の出力 (モデル解像度の RGB) の色差を、カラー化段で base の輝度に足す。段 I では色を保つのに必要な明部の暗化を最大 64 階調許し、暗部の明化を最大 16 階調許す (§4.5・§15.7、2026-12-10 利用者決定)。
  混ぜ具合は色差の倍率で、再推論しない。
- **鍵は Sana の入力画素そのものから作る** (内容アドレス)。同じ入力なら viewer context・別ウィンドウ・再起動・書き出しのどこからでも
  同じ結果を使い回し、編集で入力が変われば自然に別の鍵になる。結果の失効処理を作らない (§4.2)。
- **GPU の処理は 1 本の専用 worker** が受け持つ。購読ごとの優先度を取り出し時に読み、表示は Display になった番号の新しい依頼を先に (同番号は投入順)、背景 (先読み・書き出し) はその後に投入順 (FIFO) で選ぶ (§15.6)。
  要求ごとの終端結果は **ticket 自身が持つ** (§4.3)。メモリの LRU とディスクの保存は再利用のためだけに使う。
- **表示側は「AI 着色待ち」を final composite の entry の状態として持つ**。白黒は表示に使える素材として扱い
  (nav lock・表示単位の準備を止めない)、着色が届いたら entry 自身が仕上げの遷移を 1 回だけ所有する (§6)。

## 2. 既存のコードとの対応 (コード)

| 項目 | 現状 | 本書での扱い |
| --- | --- | --- |
| カラー化の設定 | `ColorizeParams` (`src/colorize.rs:115`)。`deny_unknown_fields` 無し。`AdjustParams.colorize` (`adjustment.rs:465`) | 方式・混ぜ具合・タグを足す (§3) |
| 実行 | 共通の CPU 実行器 `execute_final_composite` (`final_composite.rs:157`)、カラー化は `:197-213`。計画は `FinalCompositePlan` (`:59`) | 計画に AI 着色の段を足す (§5) |
| 計画を作る所 | `app.rs:90467`・`:90594`・`:90674`・`:97303` (通常表示、色調補正・AI・シャープ化後の画像を受け取る)・`:97631` (PDF 保持の復元、after-AI だけ)、`final_prepare.rs:321` (D3 の AfterAi)・`:400`・`:424`、`prepared_edit.rs:1178`・`:1231`、`books.rs:2281` (色調補正済み) | どの入口も SanaInput を受け取る (§4.1) |
| 表示の gate | `colorize_display_requires_final_effect` (`ui_fullscreen.rs:13001`) | 変えない (§6.1) |
| 表示用の完成度 | `FinalCompositeEntry.complete`。直接の読み手 11 か所 (R1 #13) | 意味を変えず、AI 着色の状態を別に持つ (§6.2) |
| 完成済みの早期 return | `app.rs:97273-97279` (worker の起動入口)、`:97617`・`:97657`・`:97716` | 仕上げの遷移はこの判定から独立させる (§6.3) |
| 代役 | `PassthroughRenditionEntry.colorize_applied` は「MonochromeOnly の適用可否」で、着地点の worker が引き継ぐ (`app.rs:12134`・`:97307`) | 適用可否と AI 結果の有無を分ける (§6.6) |
| final AI | `AiJobQueue` 1 本 (`app.rs:11822`)、Display LIFO / Prefetch FIFO | 別の worker。購読ごとの Display / Background を取り出し時に評価し、Display は新しい番号順 (同番号は投入順)、Background は FIFO (§4.3・§15.6) |
| DirectML | `create_with_fallback` は最後に CPU を試す (`ai/directml.rs:442-486`) | CPU を含まない作成経路を足す (§4.4) |
| 描画 | 拡大縮小は Native scaler の出力を描くことがある (`gpu_lanczos.rs:265`)。新しい source の解決で旧出力を外す (`:2371`) | フェードは旧出力を所有して描く (§6.5) |
| VRAM の会計 | `vram_accounting.rs:160` は entry の現在の texture だけを数える | フェードの資源を会計に入れる (§6.5) |
| 追加モデル | `addon.rs` の共通取得、`mangajanai_addon.rs` の導入状態 snapshot | `AddonKind::SanaColorize` (§8) |
| 書き出し・コピー | `books::compose_book_page_with_cancel` (`books.rs:2215`)。表示の cache を使う画素出力 (キャプチャ保存・範囲コピー・比較の pin、`ui_fullscreen.rs:62099`) もある | §7.1 |
| リモート | `ContainerEngine` が自前で合成 (`remote_ipc/container.rs:9429`)。`apply_remote_adjustment_values` が `colorize` を丸ごと置き換える (`remote_ipc/mod.rs:765-815`)。接続取得の取り消し (`remote_ipc/ui.rs:1185`) | 初版は AI 着色をしない + 保存値を保つ + 受付の停止 (§7.2・§4.3) |
| 別ウィンドウ | 各 context の cache は `ViewerContextBundle` で入れ替え (`viewer_context_registry.rs:4844-4866`) | 入れ替え一覧は変えない (§7.3) |

## 3. 設定の値 (`ColorizeParams` への追加)

```rust
pub struct ColorizeParams {
    // 既存 …
    #[serde(default)]
    pub method: ColorizeMethod,          // Lut (既定) / Ai
    #[serde(default = "default_ai_mix")]
    pub ai_mix: u8,                      // 0..=100、既定 100 (D3)
    #[serde(default)]
    pub ai_tags: AiColorizeTags,         // 5 項目、各 0 = おまかせ (D4)
}
#[serde(rename_all = "snake_case")]
pub enum ColorizeMethod { #[default] Lut, Ai, #[serde(other)] Unknown }   // Unknown は Lut として扱う
pub struct AiColorizeTags { pub mood: u8, pub time_of_day: u8, pub lighting: u8, pub saturation: u8, pub palette: u8 }
```

- **`mode` (Disabled / MonochromeOnly / AllImages) と `mono_tolerance` は方式と独立にそのまま使う**。対象のページの判定は LUT と同じ
  (近モノクロ判定、`colorize.rs:469 should_apply`)。`ColorizeMode` に値を足さない (旧版が行ごと捨てる値を作らない)。
- AI 着色のときに使うのは `mode`・`mono_tolerance`・`ai_mix`・`ai_tags` だけ。パレット・制御点・「元画像の明るさを保持」・
  「濃さを整える」・スクリーントーン濃淡変換は**保持するが使わない** (方式を LUT へ戻すと元どおり効く)。
  理由: 「濃さを整える」は表示の輝度を変え、AI 着色の「輝度は原画のまま」と意味が重なる。モデル入力の濃淡補正は固定 100% (§4.1)。
- タグの値はモデルのタグ ID (0 = おまかせ)。日本語名と個数は比較ツール (`compare/tool/colorize_compare.py:38`、雰囲気 13・時間帯 6・
  光 12・彩度 4・配色 18、各先頭が「おまかせ」) の表を使う。`sanitize` で範囲外を 0 に戻す。**段 A の最初に、ID の並びが配布元の
  `params.json` / `meta.json` (`fp16-export\hf\sana-manga-coloring\`) の語彙の順と一致することを確かめ、表と一緒にテストで固定する**
  (比較ツールの並びは ComiColorMate から写したもので、mIV 側では照合していない)。
- 保存: 新しい項目は serde の既定値つき。`ColorizeParams` に `deny_unknown_fields` が無いので、**v5.15.0 以前は新しい項目を読み飛ばす**
  (行ごと捨てない)。旧版で開くと AI のページは LUT 着色に見え、**旧版でそのページの補正を保存し直すと新しい項目は失われる**
  (旧版の挙動として許容)。未リリースの機能なので移行は不要 (コミットメッセージにその旨を書く)。
- 補正の合成 (`adjustment_parameter_edit.rs:60 apply_colorize`) は全項目を分解しているので、3 項目を項目ごとの差分合成に足す。
  カラー化専用スロット 4 個と補正スロット 10 個は `ColorizeParams` ごと保存するので自動で含まれる。
- 鍵: `hash_adjust_final_params` (`app.rs:8479`) は `format!("{:?}", params.colorize)` を含むので、3 項目は `FinalCompositeKey` に入る。
  **混ぜ具合は `FinalCompositeKey` だけに入り、`AiColorizeKey` には入らない** (再推論しない)。タグは両方に入る。
  方式が AI のときは `FinalCompositeKey` に**利用可否の種別** (§4.4) も入れる。
- 既存の書き手 (`gamepad_input.rs:8143`・`ui_fullscreen.rs:36892` のリング・`keymap.rs:6022`): パレットを選ぶ操作は `method = Lut` にする
  (パレットの明示選択は LUT の意味)。カラー化の入/切だけの操作は `method` を変えない。実装担当が書き手を列挙して確かめる。
- 新しい `KeyAction` は足さない (既定キーの要望が無い)。

## 4. 推論

### 4.1 SanaInput (入力) — edit の境界で 1 回だけ作り、持ち回る

- **入力は edit result** (raw → erase → local_adjust → conceal、source 解像度。色調補正・final AI・crop は含まない) から作る。
  色調補正を含めない理由: 明るさ等のスライダーで再推論しない。モデル入力の直前の「濃淡の自動補正」(`colorize::density_bounds_from_luma`、
  MangaJaNai と同じ式、強さ 100% 固定) が色調補正の多くを打ち消す。
- 作り方 (純関数 `SanaInput::from_edit_result(&ColorImage)`): 濃淡補正 → BT.709 輝度 → `scale = min(512 / 短辺, 1536 / 長辺, 1.0)` で
  面積平均の縮小 → 各辺を 32 の倍数に丸め (比較ツール `colorize_compare.py:254` と同じ寸法規則) → u8 輝度 (W×H) と
  `digest = sha256(W ‖ H ‖ 輝度)`。タグに依存しない。大きさは 512×736 で約 0.4MB (推測: 12MP の入力で 10〜30ms)。
- **edit result が無い入口があるので、作った SanaInput を下流の保持物に載せて持ち回る** (R1 #1、R2 #1):

  | 入口 (コード) | SanaInput の出どころ |
  | --- | --- |
  | 先読みのうち保持・live の final AI 結果から計画を作る分岐 (`app.rs:90467`・`:90594`) | その分岐には補正前の `edit_pixels` が無い。結果に載った値を `SanaInputSource::Ready(entry.sana_input)` で使う (R4 P3。edit を作り直さない) |
  | 通常表示の計画 (`app.rs:97303`・`:97808`)・edit を持つ先読み (`:90674` 等) | worker に渡る画像は色調補正・シャープ化の後の 1 枚だけ (`:97738`・`:97799` → `start_final_effect_worker`) なので、**色調補正の前の `edit_pixels` の `Arc` を別に** `SanaInputSource::FromEdit(Arc<ColorImage>)` として計画に入れ、worker の中で作る (R3 #2)。executor の source からは作らない |
  | final AI の結果 `FinalAiEntry`・保持 `RetainedFinalAiEntry`・PDF 保持スロットの `FinalAi` | **final AI の job の入力は色調補正済みのことがある** (`app.rs:97781` が `adjusted` を渡し、`:96714` が `AiJob.source` に入れる)。そこで `AiJob` に**色調補正の前の edit pixels** (`sana_source: Option<Arc<ColorImage>>`、方式が AI のときだけ) を別に持たせ、AI の worker がそこから SanaInput を作って結果に載せる。`adjust_before_ai` の経路では `source` 自体が補正前なのでそれを使う。AI の入力 (`source`) からは作らない |
  | PDF 保持の復元 (`app.rs:97631`)・D3 の AfterAi (`final_prepare.rs:321`) | 上の結果に載った値を使う |
  | 編集先行準備 (`prepared_edit.rs:1178`・`:1230`) | 計画は編集合成の前に作られる (`:1230`、合成は worker の `:278` 以降)。入力の種類で分ける (B0 の調査、`prepared_edit.rs:46` の `PreparedFinalInput`): `Edit` は `SanaInputSource::FromEditInWorker` (worker が編集合成の直後・色調補正の前に作る)、`AfterAi` は worker が edit を作らない (`:313`) ので結果に載った値の `Ready`、`Completed` は実行器を再実行せず元の entry の AI 着色の状態 (ticket を含む) を引き継ぐ (画素だけを写して ticket を落とさない) |
  | 本・書き出し (`books.rs` の `compose_book_page_with_cancel`) | 色調補正の前 (編集合成の直後) で作り、`apply_display_adjust` へ渡す |

- **SanaInput が載っていない final AI の結果を作らない** (R2 #5): `FinalAiKey.color_ai_hash` と `RetainedFinalAiKey.color_ai_hash`
  (`hash_adjust_color_ai_params`、`app.rs:8446`) に「Sana の入力を持つか」の 1 ビット (`method == Ai`、カラー化の有効/無効には依らない) を足す。
  方式を AI に切り替えると final AI の鍵が変わり、live・保持・PDF 保持のどの結果も鍵が合わなくなるので、PDF 保持の復元
  (`app.rs:95615`・`:97672`)・D3 の「live AI を先に使う」(`final_prepare.rs:321`) は既存の「結果が無い」経路 (edit の materialize → final AI) へ
  自然に落ちる。「表示素材はあるが Sana の入力が無い」という受付の状態は作らない。
  費用: final AI (アップスケール等) を使っているページで方式を LUT ↔ AI に切り替えると、表示中・先読み中のページの final AI がもう一度走る
  (推測: 1 ページ 1〜3 秒、既存の「AI の設定を変えた」ときと同じ見え方)。方式が LUT のままの利用者の既存の挙動は変わらない
  (ビットは常に 0)。カラー化の有効/無効の切り替えはビットを変えない (方式が AI なら、カラー化が無効の間も SanaInput を作って載せる。10〜30ms 程度の CPU、推測)。
- 計画の入力は `SanaInputSource::{Ready(Arc<SanaInput>), FromEdit(Arc<ColorImage>), FromEditInWorker}`。`FromEdit` は色調補正の前の
  画素 (複製せず `Arc` を共有)、`FromEditInWorker` は編集先行準備の worker が自分の編集合成の直後に解決する印で、それ以外の入口では使わない。
  方式が AI で対象のページなのに、どれも取れない入口が
  あってはならない (テストで固定)。SanaInput は UI スレッドで作らない。

### 4.2 鍵と結果の保存

- `AiColorizeKey = sha256(サンプラー版 "sana-v1-s20-cfg2-shift3-seed0-cache0.15" ‖ モデル ID ‖ タグ 5 個 ‖ SanaInput.digest)`。
- **内容アドレスにした理由** (状態を減らす手): 項目の同一性・編集世代・PDF のラスタ寸法・context を鍵に入れずに済み、「どの変更で
  失効させるか」の表と、別 context・保存結果への失効の配送が要らない。同じ入力は同じ結果 (決定的、§4.3) なので使い回しは常に正しい。
- 費用: PDF の Z ズームの再描画のようにラスタ寸法が変わると、縮小後の画素がわずかに変わり**再推論になる** (推測: 1 ページ 1〜2 秒)。
  表示は §6.4 の規則で旧カラー表示を保つので、白黒には戻らない。
- **メモリ**: サービスが持つ LRU、64 件 (512×736×3 = 1.1MB として約 70MB)。**再利用のためだけ**に使い、完了の受け渡しには使わない
  (受け渡しは ticket、§4.3。R1 #4)。UI スレッドから非 blocking で引ける。
- **ディスク**: `<data_dir>\cache\ai-colorize\<鍵の先頭 2 桁>\<鍵>.webp` (可逆 WebP の RGB)。上限 1 GiB の固定値 (UI なし) を超えたら
  更新時刻の古い順に消す。読み書きは worker (final-effect の worker・`ai-colorize-worker`・書き出しの worker) だけ。
  既存に「キャッシュを削除」の操作があれば対象に含める (実装担当が確かめる)。
- 読めない・壊れたファイルは未保存として扱い、上書きする。書き込み失敗はログ 1 行で続ける (まれな失敗は割り切り、§10)。

### 4.3 サービスと ticket (`src/ai/sana_colorize/`)

- `SanaColorizeService` を App が 1 つ持ち (`Arc`)、全 viewer context・書き出しで共有する。中身は `Mutex + Condvar` の待ち行列と
  常駐スレッド `ai-colorize-worker` 1 本 (`try_lock` + sleep の再試行は書かない、coding-conventions)。
- **受付の状態** (待ち行列と同じ mutex の中): `Accepting(pack_root)` / `Suspended(Remote)` / `Closed(reason)` (モード制限・削除予約・DirectML 不可)。
  `pack_root` はその時点の導入済み snapshot の `InstalledModels::root()` (`addons/sana-colorize/packs/<model_id>`) とし、受付と同じ値として更新する。
  起動時は `Closed(Checking)`。サービスの作成時にモデルの場所を固定せず、worker は受け付けた pack root からセッションを読む。
  `Accepting` 以外では `submit` が即座に `Rejected(reason)` の ticket を返し、待ち行列に入れない。状態の切り替えは
  「受付を止める → 待ち行列を全部取り消す → 実行中の 1 件が step の境目で終わるのを数える」の順で、R1 #9 の
  「入力作成中だった final-effect の worker が後から submit する」穴を受付の側で閉じる。
- **受付の状態は App が 1 つの関数で導出する** (R2 #2): `derive_admission(AI 機能モード, 削除予約, DirectML 不可の印 (起動中固定),
  リモート接続中, アドオンの導入状態)` を毎フレーム評価し、値が変わったときだけ `service.set_admission(new)` を呼ぶ。リモートの解放でも
  無条件に `Accepting` へ戻さず、この関数の値に従う。
- **受付の revision** (R2 #2): サービスは `set_admission` で値が変わるたびに単調増加の `revision: u64` を 1 つ進める。§4.4 の利用可否の
  値は `(種別, revision)` で、方式が AI のときこれが `FinalCompositeKey` に入る。高画質 → 低負荷 → 高画質のように**種別が元に戻っても
  revision は戻らない**ので、取り消された ticket を持つ旧 entry (停止中の context に残ったものを含む) の鍵が再び一致することは無い。
  `AiColorizeKey` とディスクの結果には revision を入れない (色の結果は受付に依らず再利用する)。
- **ticket** (`AiColorizeTicket`、`Arc<TicketSlot>`): 要求ごとの**終端結果を自分で持つ** — `Waiting` / `Ready(Arc<AiColorizeResult>)` /
  `Failed(reason)` / `Cancelled(reason)` / `Rejected(reason)`。
  - `submit(key, input, priority, waker)`: メモリに結果があれば `Ready` の ticket を返す。同じ鍵の要求が待ち行列・実行中にあれば
    **相乗り** (その要求の購読者に slot の `Weak` を足す)。無ければ新しい要求を積む。
  - ディスクの読み出しは `submit` の前に呼び出し側の worker が行う (`lookup_disk(key)`。UI スレッドは呼ばない)。
  - `priority`: 購読ごとの持ち主に `Display` / `Background` を持つ。待ち依頼は 1 列で投入順を保ち、worker は生きた Display 購読の新世代を先、同世代では読む順の小さい順位を先に取る。同値と Background は投入順 (§15.6)。
    持ち主の値だけを更新し、実変化時に worker を起こす。列の間で依頼を移す操作は行わない。
  - `waker`: 要求の受付時に `egui::Context` + `ViewportId` を固定し (既存の `final_prepare_wake`、`final_prepare.rs:236` と同じ形)、
    終端で `request_repaint_of` を出す。書き出しは無し。
  - **取り消し**: ticket の Drop で slot が消える。購読者の `Weak` が全部切れた要求は、待ち行列なら取り出し時に捨て、実行中なら
    **step の境目** (20 step + encode / decode の前後) で打ち切る。1 step は 512×736 で約 60ms (試験)。
    購読者 0 で打ち切った直後に同じ鍵が来たら、新しい要求として積み直す (打ち切りは失敗ではない)。
  - `Cancelled` は**受付の状態の切り替えでだけ**付き、切り替えは必ず revision を進める。revision は `FinalCompositeKey` に入るので、
    `Cancelled` の ticket を持つ entry の鍵は二度と引かれず、新しい鍵の作り直しで置き換わる (Cancelled のまま待ち続ける entry はできない)。
    旧 entry は既存の退去 (keep-set・LRU) で消える。
  - `Failed`: 推論の失敗。サービスはその鍵を「失敗」としてメモリに記録し、同じ起動の中の同じ鍵の `submit` には即座に `Failed` を返す
    (失敗 → 再要求の輪を作らない。再起動でやり直す)。
  - `wait_blocking(&cancel)`: 書き出し用。slot の Condvar で待ち、`cancel` を見る。
  - worker の正常終了・panic のどちらでも、外側の終了 guard が受付を `Closed(WorkerStopped)` にして、残る待ち行列・実行中の ticket を
    `Cancelled` にする (モデルの失敗ではなく受付終了のため)。活動 lease は先に解放し、active を空にして Condvar・waker を通知する。
    ログ 1 行で停止を知らせ、worker の再起動・再試行はしない。
- 推論 (ort-trial `main.rs:303-391` を写す): `encode` → 20 step の Euler (shift 3、CFG 2.0、batch 2 = 条件あり / なし、タグは条件側だけ) →
  `decode (ink=1)`。step キャッシュ閾値 0.15・連続省略は 2 まで。乱数は**固定の種 0** の xorshift64* + Box-Muller (ort-trial `noise`)。
  同じ入力・同じタグなら同じ結果。出力はモデル解像度の RGB を u8 にしたもの (`AiColorizeResult { w, h, rgb }`)。
- 計装: `perf::event` に `ai_colorize/infer` (W・H・full/skipped step・ms・priority)、`ai_colorize/cache` (memory / disk / miss)、
  `ai_colorize/session_load` (ms・成否)、`ai_colorize/admission` (状態の切り替え・取り消し件数)。通常ログに失敗理由。
- リモートの barrier (`LocalAiRemoteBarrierSnapshot`、`app.rs:11692`): 本サービスは新しい `AiRuntime` 利用者なので、待ち件数と
  `LocalAiActivityLease` を同じ会計に入れる。接続中は上の導出が `Suspended(Remote)` を返し (上の順で止める)、解放後は導出し直した値になる。

### 4.4 セッション (DirectML のみ)・利用可否・解放

- 5 グラフ (`encode` / `head` / `blocks` / `out` / `decode`) のセッションは worker が専有する (`AiRuntime` の `ModelSessions` の LRU には
  入れない。ほかのモデルの退去規則と組み合わせない)。ORT の環境は既存の `ensure_ort_initialized` を使う。
  `Accepting(pack_root)` の場所がロード済みの場所から変わった場合も、実行中の要求が既存の取り消し境界で終わってから worker が旧セッションを解放する。
- 作成は新しい `directml::create_session_directml_only(env, path)`: `create_with_fallback` と同じ「選択した GPU → ORT 既定」の順で
  試し、**CPU は試さない**。最後の provider エラーを返す。`record_created_session` は通す。最適化 Level3・intra 4 は既存と同じ
  (試験で Level3 は問題なし)。寸法の固定 (free dimension override) は使わない (寸法ごとの作り直し 4〜5 秒と寸法の枠の状態を作らない。
  費用: 2 回目以降が約 3 割遅い、`report-2` §7.3)。
- **ノードの配置**: 設計担当の段 A GPU 試験の報告では、MatMulIntegerToFloat・Conv・MatMul・LayerNormalization 等の重い演算は全て DirectML。
  CPU に残るのは Concat・Slice・Gather・Squeeze・Reshape・Mul/Div/Add の一部・head の Gelu・decode の Einsum (6 個) 等の小さなノード。
  DirectML に kernel が無いノードを含むため `session.disable_cpu_ep_fallback` は付けず、診断用の切り替えも削除する。
  D2 の「CPU では実行しない」は「CPU だけのセッションで推論しない」の意味で守る。
  同じ試験で `rgb.f32`・`rgb_cache.f32` との画素平均差はいずれも 0、cache ありで full=8・skipped=12 (設計担当の観測、実装担当は未実行)。
- 読み込み: 最初の要求の取り出し時に 5 つまとめて読む (約 4〜5 秒、試験)。
- **利用可否** (`AiColorizeAvailability { kind, revision }`、§4.3 の導出と revision から作る不変の値)。種別は `Ready` / `Checking` (アドオン走査中) /
  `NotInstalled` / `RemovalPending` / `DirectMlUnavailable(理由)` / `ModeRestricted` (AI 機能モードが「高画質」以外) / `Suspended` (リモート接続中) / `WorkerStopped` (worker の異常終了、§4.3。この起動の間は使えない。
  補正パネルに「AI 着色が停止しました。mIV を再起動すると再び使えます」と出し、フルスクリーンでは 1 回だけトースト。再試行しない)。
  方式が AI のとき `(kind, revision)` が `FinalCompositeKey` に入る。`Ready` 以外では計画が `AiColorizeStage::Skipped(種別)` になり、白黒で終端
  (`Checking` は MangaJaNai §5.6 と同じく「準備中」: 表示は白黒の素材を出し、書き出しは受付を確定しない、§7.1)。
- **DirectML が使えないとき** (D2): (1) 選ぶ前: 既存の `DisplayProbe` (`directml_adapter_display()`) が「DirectML の対象 GPU なし」なら
  AI 着色を選べなくし、理由を出す。probe が終わる前は選べる。(2) 選んだ後: セッション作成が provider のエラーで失敗したら
  サービスを `Closed(DirectMlUnavailable)` にし、この起動の間は再試行しない (再起動でやり直す)。補正パネルで AI 着色を選べなくして
  理由を出し、フルスクリーンでは 1 回だけトーストを出す。ページは白黒。
- AI 機能モード: **「高画質」のときだけ動く** (MangaJaNai と同じ。§11 で利用者に確認する)。
- TensorRT を選んでいても DirectML で動く (MangaJaNai と同じ)。TensorRT の worker・`--tensorrt-build` は Sana を受け付けない。
- **解放** (VRAM の空きを見ない決定的な規則、D9。段 E・2026-12-10 利用者判断で更新): worker が最後の推論終了と、
  AI 着色が有効かつ利用可否が Ready の表示単位の変化のうち、最後の時刻から固定 60 秒を数える。要求が無く、書き出し lease が 0 なら 5 セッションとも解放する。
  - 完成した表示単位の世代を確定する既存の 1 か所から、世代が進んだときだけ `note_display_activity` を送る。
    ディスク・メモリの結果だけで表示したページも含む。同じ単位の repaint、キャッシュ lookup 自体、書き出し等の非表示経路では延長しない。
  - セッションは全 context で 1 組を共有するため、どの context の表示変化でも延長する。detached の述語・viewport・mount / park の経路は変えない。
    段 B の `sessions_wanted` と parked の論理的な開閉の導出は段 E (§15.5) で撤去済みであり、全画面の開閉では保持を決めない。
  - 時計を書くのは worker だけ。通知はキューと同じ mutex に時刻付きの活動メッセージを置く。未ロード・受付停止中は無視し、ロードや推論を要求しない。
    lease が 0 かつ実行中の要求が無い場合だけ Condvar を起こす。worker は同じ mutex の下でメッセージを消費してから期限を判定するため、待ちへの移行で通知を取りこぼさない。
    lease 保持中のメッセージを後で処理しても、その処理時刻から数え直さない。推論終了より古いメッセージで時計を巻き戻さない。
  - 書き出しの lease は操作全体が持つ RAII guard で context に属さず、返却では時計を延長しない。`Closed`・パック変更の即時解放、`Suspended` の扱いは従来どおり。
  - 理由: 利用者の試用ログではロードが約 5.4〜5.7 秒掛かる。保存済みページだけを 1 分以上読んでいる間の解放によって次の未処理ページで待たせないため、
    「ページ操作で延長する」を 2026-12-10 に利用者が決定した。読むのを止めれば固定 60 秒で解放する。必要な VRAM の目安は §7.5・マニュアルに記す。

### 4.5 色差の合成 (段 I で明部・暗部の移動を許す。元の色差・色域計算は維持)

- モデル解像度の RGB を base 寸法へ双線形補間した `C`、base の BT.709 輝度 `Y` (0〜255)、混ぜ具合 `m` に対し、
  色差は `d = m × (C − Y(C))`。`lo=max(0,−min(d))`、`hi=min(255,255−max(d))` を求め、段 I (§15.7) の規則 0〜5 で `Y'` を決める。
  範囲内は `Y'=Y` のまま、明部は最大 Δw=64 だけ下げ、暗部は最大 Δb=16 だけ上げる。空範囲では `255×(−min(d))/(max(d)−min(d))` が移動先の目標となる。
- 出力は `out=Y'+s×d`、`s` は全成分が 0〜255 に収まる最大の 0〜1。既存の scale の演算順・丸めを維持し、範囲内の画素は旧実装とビット単位で一致する。
  旧仕様では明るさを固定した結果、白・黒で s=0 だった。白・黒にも AI の色があれば乗せる 2026-12-10 の利用者決定により変更した。
- mix=0 と d=0 は明るさを動かさない。u8 丸めは各成分 0.5 階調以内のため、最終 RGB の輝度変化は Δ をわずかに超える場合がある。透過のアルファは保持する。
- 共通の `compose` を表示・仕上げ・書き出し・代役 (サムネイル寸法) で使い、追加の画像バッファや全画素の別 pass は作らない。

## 5. 合成の段への組み込み

- `FinalCompositePlan` に `ai_colorize: AiColorizeStage` を足す。
  ```rust
  enum AiColorizeStage {
      NotApplicable,                               // 方式が LUT、またはカラー化なし
      Run { input: SanaInputSource, tags, mix, service: Arc<SanaColorizeService>, wait: AiColorizeWait },  // §4.1
      Skipped(AiColorizeAvailability),            // Ready 以外 (§4.4)、リモート (§7.2)
  }
  enum AiColorizeWait { NonBlocking { priority, waker }, Blocking { cancel } }
  ```
- 実行器 (`execute_final_composite`) のカラー化段で、方式が AI なら対象判定 (`final_composite_colorize_applies`、`:86`、既存のまま) の後に:
  1. 鍵を作る。メモリ → ディスク (`lookup_disk`) の順に探す。見つかれば合成する (§4.5)。
  2. 無ければ: `NonBlocking` は `submit` で ticket を取る。**`submit` の直後に ticket の状態を同じ worker の中で 1 回見る** (R3 #6):
     `Ready` (探してから submit までの間に別の要求が完了した、メモリにあった) ならその場で合成する。`Failed` / `Rejected` なら対応する
     終端 (`Failed` / `Skipped`) を出力に付ける。`Waiting` のときだけ、**カラー化段を飛ばして**後段 (Creative LUT・post_filter) を続け、
     出力に `AiColorizeOutcome::Pending { ticket, base }` を付ける。`base` はカラー化の直前の画像 (色調補正・final AI・シャープ化済み)。
     Creative LUT と post_filter がどちらも identity なら出力そのものが base なので、`base` は出力の `Arc` を共有する (余分な画像を持たない)。
     `Blocking` は `wait_blocking` で待つ。
- 出力の結果: `AiColorizeOutcome { NotApplicable, Applied(Arc<AiColorizeResult>), Pending{ticket, base}, Skipped(種別), Failed(reason) }`。
  `Skipped` / `Failed` はカラー化段を飛ばした白黒で、それ以上待たない (全ての入力に終端の状態を持たせる)。

## 6. 表示 (D7・D8)

### 6.1 gate は変えない

`colorize_display_requires_final_effect` は方式に関係なく今の判定のまま。AI のページも final-effect の出力 (= 白黒。色調補正・Creative LUT
等は済み) が出るまで生画像・サムネイルで代用しない。待ちは LUT と同程度 (推測: CPU の処理だけ)。LUT の要件 (D8) はこの関数と代役の
規則を変えないことで守る。

**計測 (統括の条件)**: 色の仕上げ (§6.3) の CPU 時間は LUT 着色と同程度と見込んでいるが**推測・未計測**。実装の段階で `perf::event`
`ai_colorize/finish` (色差の合成・Creative LUT・post_filter の ms、画素数、表示 / 投機の別) と `ai_colorize/display_wait`
(表示に入ってからカラーを出すまでの ms)、`ai_colorize/ready_to_finish` (ticket が Ready になってから仕上げの結果が採用されるまでの ms。
Legacy の pending 中の先読みの停止 `app.rs:90541`・ページめくり中の延期 `ui_fullscreen.rs:20677`・`app.rs:96804` で待った分を区別できる
理由の項目を付ける) を入れて実測し、統括へ報告する。目立って遅い・長すぎる場合はその時点で相談する。
`display_wait` の開始時刻は現在の表示 unit から外れたら破棄し、戻ったときに取り直す。表示していない間の採用は `ready_to_finish` だけを記録する。

### 6.2 完成度: `complete` の意味は変えず、AI 着色の状態を別に持つ

`FinalCompositeEntry` に `ai_colorize: EntryAiColorize` を足す (§6.3)。`complete` は「AI 着色以外の段がすべて済んだ」の意味のまま
(白黒の entry も `complete=true`)。読み手ごとの扱い (R1 #13 の列挙による):

| 読み手 (コード) | 扱い |
| --- | --- |
| drop の診断 (`app.rs:12407`・`:12430`・`:12441`) | 今のまま |
| 先読みの再利用 (`app.rs:90457`・`:90637`) | 白黒の再利用は可。仕上げの遷移 (§6.3) は止めない |
| 表示 worker の再利用 (`app.rs:97276`)・PDF 復元と通常表示の再利用 (`:97617`・`:97716`) | 早期 return の**前**に表示単位に合わせて購読の持ち主を更新 (§15.6)。仕上げはこの判定と独立に起動 (§6.3) |
| current 完成 helper (`app.rs:97999`) を使う nav lock・RAW navigation・close-return (`ui_fullscreen.rs:15734`・`:12391`・`:14560`) | 今のまま (白黒で進めてよい) |
| 見開きの settling・source reload の準備 (`ui_fullscreen.rs:56324`・`:13790`、素材の有無で判定) | 今の readiness のまま。旧カラーの保持だけ §6.4 の別判定 |
| texture 完成 helper (`app.rs:97993`)・連結読みの transition の解放 (`app.rs:93816`・`:97074`、`prepared_edit.rs:945`) | §6.4 |
| exact 完成 helper (`app.rs:97974`、表示・入力ロード抑止・D3・注釈・画素出力を兼用) | 用途ごとに分ける: 表示・入力ロード抑止・D3 は今のまま、**画素出力と注釈の下地は `complete && 着色済み or 終端`** |
| 表示の cache を使う画素出力 (キャプチャ保存・範囲コピー・比較の pin、`ui_fullscreen.rs:62099`) | 着色待ちなら既存の「処理中」の扱い (完成を待つ・知らせる) に乗せる。白黒を撮らない |
| 3D 写真の深度の入力 | 着色待ちの間は入力にしない (着色の前後で深度を作り直さない) |
| ルーペ | 共通の resolver のまま (最終カラーへ即更新でよい) |
| 360 度パノラマ・代役の cache (画素の同一性) | §6.6 |

実装担当は着手前に、上の表に無い `complete` の読み手 (間接利用を含む) が無いことを確かめて報告する。

### 6.3 仕上げの遷移 — 1 回だけ、所有者は既存の pending map (R1 #2・#4・#10、R2 #3・#6)

```rust
enum EntryAiColorize {
    NotApplicable,
    Applied(Arc<AiColorizeResult>),
    Pending { ticket: AiColorizeTicket, base: Arc<ColorImage>, last_drawn: Cell<Option<(ViewportId, u64)>> },
    Skipped(AiColorizeAvailability),
    Failed(String),
}
```

- **仕上げの対象は `complete == true` の entry だけ** (R2 #6)。final AI 待ちの暫定 entry (`complete=false`) は、final AI の完了で既存どおり
  合成し直され (`app.rs:98841` の取り消し → 再合成)、そのときに Sana の結果があれば最初から `Applied` になる。暫定 base と仕上げの並走を作らない。
- **観測と受付を分ける**: 各 viewer context は、producer を起動してよい既存の境界 (表示の ensure・`prefetch_final_effects` が走る所。
  `ui_fullscreen.rs:15183` のような producer を起動しない poll では行わない) で、自分の `final_composite_cache` を見る。
  候補 = `complete && Pending && ticket が Ready / Failed && final_effect_pending に同じ key が無い`。
- **実行中の所有者は既存の `final_effect_pending` だけ** (R2 #6): 仕上げは同じ `FinalCompositeKey` の `FinalEffectPending` として登録し、
  **役割 (origin) と仕上げの照合情報を分ける** (R3 #1): `origin` は既存の値 (`LegacyDisplay` / `LegacyPrefetch` / `Speculative` /
  `DisplayPrepared`) のまま役割だけを表し、仕上げであることと照合用の `base_ptr` は別の項目 `ai_colorize_finish: Option<FinishTag>` に持つ。
  これで既存の昇格規則 (`FinalEffectOrigin::promote`、`final_prepare.rs:34`) を仕上げにもそのまま使える。entry 側に実行中の状態は持たない。既存の idx 単位・key 単位の取り消し
  (`cancel_final_effects_for_idx_with_reason` 等) がそのまま仕上げも取り消す。取り消し後に entry がまだ同じ `Pending` なら、次の境界で
  また候補になる (取り消しは設定・入力の無効化で起き、その多くは key 自体を変えるので、同じ key での再起動は稀)。
- **採用の条件**: 結果を採用するのは、その時点の entry が同じ key の `Pending` で `base` が `Arc::ptr_eq(base_ptr)` のときだけ。entry が
  別の画素 (再合成された白黒・別の Applied) に置き換わっていたら結果を捨てる。旧 receiver が新しい entry を上書きすることは無い。
- **起動の経路は役割で分ける** (R2 #3): 表示中の unit (ページ送りは左右、連結読みは current) のページの仕上げは、**通常表示と同じ経路** (`app.rs:97428` 以降の Legacy の
  receiver、`FinalEffectOrigin::LegacyDisplay` と同じ扱い) で起動し、D3 の CPU 予約 (`final_prepare_cpu.rs:122` の 1 GiB の上限を含む) と
  GPU 登録の予算 (`final_prepare_budget.rs:578`) を通さない。upload は通常表示の pacing に乗る。連結読みの可視帯・準備帯・先読みの仕上げは、
  そのページの通常の合成がその役割で使う producer (D3、または既存の LegacyPrefetch) と同じ admission を通す。投機の側で容量の理由で
  断られても終端にしない (白黒のまま。表示 unit に入ったら表示の経路で仕上げる)。1 フレームの起動数は既存のフレームの識別で数えて上限を守る。
  優先順は 表示中の unit のページ → 連結読みの可視帯・準備帯 → 先読み。
- **投機で起動済みの仕上げは表示用へ昇格する** (R3 #1): 表示の入口が白黒の `complete` entry で早期 return する**前に**
  (`app.rs:97273` の worker 入口、`:97657` の表示入口。既存の昇格 `:97297` より前に return している)、同じ key で `ai_colorize_finish` の
  `base_ptr` がその entry の `base` と一致する pending があれば、その `origin` を `promote()` する (CPU の完成物と予約は引き継ぐ)。
  昇格後の GPU 登録は通常表示の規則 (投機用の容量上限で断らない、`final_prepare_budget.rs:1` の方針) に従う。実装担当は、
  `DisplayPrepared` への昇格後の登録が OverBudget で止まらないことを確かめ、止まる経路があれば報告する。
  購読の優先度の更新 (§15.6) とは別の操作で、両方を同じ箇所で行う。
- 中身は `base` → 色差の合成 (§4.5) → Creative LUT → post_filter (計測は §6.1 の `ai_colorize/finish`)。edit result・final AI の cache が退去していても `base` だけで完結する。
  ticket が `Failed` のときは合成せず、entry を `EntryAiColorize::Failed` へ移すだけ (GPU 登録なし、pending も作らない)。
- **取り込み**: 結果は既存の採用 (`adopt_final_prepare_results`、`app.rs:96850`、Legacy の receiver は `poll_final_effects`) を通り、
  同じ `FinalCompositeKey` へ insert されて entry を置き換える (`Applied`)。フェードの判定は §6.5。
- **ticket の持ち主は entry** (と、まだ完成していない final-effect の pending)。keep-set の退去・設定変更で entry が消えると ticket が
  drop され、GPU の要求も取り消される。停止中の context の entry も ticket を持ち続けるので、再開したとき ticket の終端結果を読める
  (LRU から消えていても関係ない)。受付の revision (§4.3) が変わった後の旧 entry は鍵が合わないので候補にならない。
- サービスは完了時に waker の viewport へ repaint を出すだけで、App や context の状態を書かない。停止中の detached context は、
  描画されて mount されたときに上の観測を行う。

### 6.4 一度カラーで出したページを白黒に戻さない (R1 #5)

モデル・タグ・ON/OFF の変更では、ページ変更／保存と標準変更の所有境界で該当ページの transition を捨てる (§15.9)。

- 対象は既存の「同じページの旧表示を保持する」2 つの仕組み: ページ単位表示の `FinalEffectSourceReload` holdover と、連結読みの
  `ContinuousPageTransition`。どちらも保持している旧素材に「AI 着色済み」の印 (`ai_applied: bool`) を持たせる。
- **1 つの述語** `new_material_supersedes_held(new, held) -> bool` を置き、`held.ai_applied && new が AI 着色の Pending` なら `false`、
  それ以外は今の規則どおり `true`。新しい素材が `Skipped` / `Failed` (終端) なら `true`。
- この述語を**表示の選択と解放のすべての入口**で使う: 連結読みの素材の選択 (`ui_fullscreen.rs:53686`、新しい素材を transition より先に
  選ぶ所)、transition の解放 (`app.rs:93816`・`:97074`、`prepared_edit.rs:945`)、source reload holdover の解放 (`ui_fullscreen.rs:13755`・`:13790`)。
  保持中は旧素材を上書きしない。新しい entry が着色済み (または終端) になって登録された後に 1 回だけ解放する。
- 旧素材はカラー、新しい素材の着色は通常どおり進むので、保持は「Sana の 1 回分 (1〜2 秒)」だけ延びる。
- 費用・割り切り: タグの変更・消しゴム等の編集の確定は条件が変わる (利用者がそのページの色の条件を変えた) 場合で、保持の仕組みの外なので
  白黒 → フェードになる。専用の保持の状態は作らない。
- park (別窓への切り替え) は既存の detached の寿命として `fs_holdover_tex` と連結読みの transition を捨てる。保持中に別窓へ切り替え、
  仕上げの前に戻ったページは白黒 → フェードになる。park をまたぐ保持は専用の保持の状態になり、凍結中の park の意味も変えるので作らない
  (2026-12-08 設計担当判断、段 B レビュー P1)。park の時点で作る別窓の凍結画像は live と同じ述語で素材を選ぶ。

### 6.5 フェード (R1 #7・#8・#11、R2 #4・#8)

- **開始の根拠は「完了の直前まで白黒を描いていた」こと** (R2 #4): 単ページ・見開き・連結読みの描画で `Pending` の entry のテクスチャ
  (またはその Native scaler の出力) を実際に描いたとき、その entry の `last_drawn` に `(ViewportId, その viewport のフレーム番号)` を書く
  (フレーム番号は viewport ごとに数えられるので、番号だけにしない。R3 #3)。「今か 1 つ前のフレーム」は**描画先の viewport の番号**と比べる。
  照合や ensure は描画先とは別の viewport の文脈から呼ばれることがあるので、渡された `ctx` の今の viewport の番号を使わない (R5 の補足)。見開きの settling で代役 (rendition) を描いた場合、holdover が
  旧表示を出している場合は書かない。§6.3 の取り込みの時点で、次の**両方**を満たすときだけフェードを始める:
  1. `last_drawn` の viewport がその context の今の viewport と同じで、フレーム番号が「今のフレームか 1 つ前」(直前まで描いていた)。
  2. そのページが**今も**その context の表示 unit (単ページ・見開きの左右・連結読みの可視帯) に属している (今の表示対象)。
     ページ送りを受け付けた後・その描画の前に採用が起きた場合 (`ui_fullscreen.rs:27519` の移動 → `app.rs:97653` の回収) は、ここで外れる。
  過去に描いたが別のページへ移った後に完了したページはフェードしない (戻ったときは最初からカラー)。先読みで間に合ったページ・保存結果の読み返し・一度も白黒を描かなかったページもフェードしない (D7)。
  値は entry の項目なので context の bundle と一緒に動き、新しい context 所有の状態を足さない。
- **旧表示の資源を所有する**: フェードの開始時に、旧 entry のテクスチャと、そのページの Native scaler の出力 (描いていた場合) を
  page cache から**移して** `AiColorizeFade { texture, scaled_output: Option<lease>, draw_request, started_at }` として新 entry に持たせる。
  新しいテクスチャは自分の出力を通常どおり作る。旧・新を同じ page cache で毎回解決しない (相互の退去を起こさない)。
  `AiColorizeFade` が持つ資源は共通の VRAM 会計 (`vram_accounting.rs:160`) に登録する (停止中の context でも次の poll まで残るので
  会計から外さない)。
- **描画**: 新しい素材を描いた後に、旧素材を同じ変換・`tint = 白 × (1 − t)` で重ねる (`paint_texture` は tint を取る、
  `gpu_lanczos.rs:1154`)。`t = 経過 / 0.375 秒` (ComiColorMate と同じ)。不透明な画像では旧・新をこの割合で混ぜる。
  段 I (§15.7) では明部の暗化・暗部の明化も新素材に含まれるため、その明るさの変化も一緒にフェードする。フェード中は repaint を出し続ける。
- **描画の条件が変わったら終える** (R2 #8): Native scaler の出力は倍率と可視領域ごとで、画像の一部分だけのことがある
  (`gpu_lanczos.rs:1455`・`:2814`)。フェードの開始時の描画の要求 (`draw_request` = 表示倍率・可視領域・描画方式 (Native / 直描き)・
  補間の設定・回転) を記録し、描画の要求がそれと違うフレームではフェードを描かずに終える (資源は次の掃除で解放)。旧素材を
  作り直す経路は作らない。ズーム・パンの途中に 0.375 秒のフェードが残る必要は無い。
  **比較に素材の識別を入れない** (R3 #4): Native scaler の鍵 (`LanczosCacheKey`、`gpu_lanczos.rs:1332`) は `source_texture_id` と generation を
  含み、白黒 → カラーの差し替えそのもので変わる。`draw_request` はその鍵から素材の識別を除いた条件だけで作る。旧素材の識別は資源の所有と
  採用の照合 (§6.3 の base) の側で扱う。
- **透過を含む画像はフェードしない** (即座に切り替える)。通常の重ね描きではアルファが二重に積まれ、背景の透け方がフェード中に変わるため。
  判定は final-effect の worker が出力の画素から 1 回だけ求めて entry に載せる (`has_transparency`)。既存の表示は変えない (フェードは新しい
  見せ方なので、透過画像で使わないことは既存表示の劣化ではない)。
- **終わり**: 経過が 0.375 秒を超えたら描かない。資源は次の掃除 (同じ context の poll) で会計から外して解放する。ページ送りで
  打ち切る処理は作らない (描かれなければ時間が過ぎて消える)。
- 見開きは左右のページごとに独立 (片側だけ先にカラーになってよい)。
- ルーペ・360 度パノラマ・元画像表示・比較・3D 写真などの表示では**フェードを描かない**。対象は通常の単ページ・見開き・連結読みの
  描画の 3 か所だけ。実装担当が描き手を数えて列挙する (One Owner Per Spelling)。

### 6.6 画素の同一性と代役 (R1 #3・#6)

- **論理の鍵と画素の同一性を分ける**: 同じ `FinalCompositeKey` で白黒 → カラーに置き換わるので、key だけで画素を識別している所は
  `(key, ai_colorize の状態)` で識別する。360 度パノラマの base アップロード (`app.rs:102822`・`:103317`) は、`Applied` の結果の `Arc` の
  同一性 (または entry の画素の `Arc`) も比べ、変わったら上げ直す。
- **代役** (`build_passthrough_rendition_pixels`、`app.rs:13588`、UI スレッドで同期、サムネイルの画素から作る):
  - `colorize_applied` は今の意味 (**MonochromeOnly の適用可否**) のまま使い、着地点の worker へ引き継ぐ。AI の結果の有無で `false` にしない。
  - 色は、**今の設定・利用可否で有効な entry** が `Applied(result)` のときだけ、その結果をサムネイル寸法で合成する (§4.5、軽い)。
    `Pending` の entry の ticket の結果は使わない (R7 P1: カラーの代役のあとに白黒の本体へ切り替わり、カラー → 白黒 → カラーになるため。
    推論の完了から仕上げの完了までの間に移ったページは、D7 の読み方どおり「間に合わない」側として白黒 → フェードになる)。
    有効の判定は既存の `exact_complete_final_composite_entry` (`app.rs:97965`) と同じ規則 = entry 自身の `source_size` から
    `final_composite_key_for_pixels(今の edit key, entry.source_size, 今の params)` を作り、その entry の key と一致すること (R3 #5)。
    代役自身の cache の鍵 (サムネイル寸法から作る、`app.rs:103908`) を結果選びに使わない (`FinalCompositeKey.bg` は実寸に対する AI の
    適用可否で決まり、サムネイル寸法とは食い違い得る、`app.rs:96490`・`:94711`)。idx だけで選ばない (R2 #7)。今の利用可否が `Ready` 以外、
    または有効な entry が無ければ白黒。サムネイルの画素から鍵を作らない。UI スレッドではディスクを読まない。
  - 代役の cache の識別に「使った結果の `Arc` (または無し)」を足す (`app.rs:12149`)。結果が来たら代役も作り直される。

## 7. ほかの経路

### 7.1 書き出し・コピー・本

- `BakeStage::DisplayAdjust` (Ctrl+E の既定・単体の書き出し・編集を含むコピー) で方式が AI なら、`compose_book_page_with_cancel` が
  色調補正の前に SanaInput を作り (§4.1)、`apply_display_adjust` (`books.rs:2191-2213`) が `AiColorizeWait::Blocking` で計画を作る。
  優先度は Background、取り消しは書き出しの取り消し。メモリ・ディスクに結果があれば即座に使う。書き出しの操作全体が §4.4 の書き出しの lease (RAII の guard) を持つ。
- 利用可否が `Checking` のときは受付を確定せず、走査の完了を待ってからその時点の種別で確定する (MangaJaNai §5.6 と同じ)。
- 使えないとき (未導入・DirectML 不可・モード制限・リモート接続中・失敗): そのページは AI 着色なしで書き出し、既存の完了の知らせに
  「AI 着色をしなかったページ N 件」を足す (失敗扱いにしない。MangaJaNai の「通常モデルで拡大 N 件」と同じ形)。
- 表示の cache を使う画素出力 (キャプチャ保存・範囲コピー・比較の pin) は §6.2 の表のとおり着色の完了を待つ。
- `BakeStage::Edits` / `Ai` (製本・外部ツールの既定) はカラー化を含まないので変わらない。実体化の指紋 (`materializer.rs:1699`) は
  `params` を JSON で含むので方式・タグ・混ぜ具合は自動で入る。DisplayAdjust で AI のときだけ利用可否の種別も入れる。
- 一括書き出し 200 ページは、結果が無ければ 4090 で約 4〜5 分掛かる (推測: 1 ページ 1.2〜1.5 秒)。既存の進捗表示に乗る。

#### 段 C の確定 (C0 の調査を受けて、2026-12-08)

**入口** (C0 の調査、HEAD `a2158cbf5`): `DisplayAdjust` で画素を作る製品の入口は 6 系統で、どれも worker で `compose_book_page_with_cancel`
(`books.rs:2215`) に集まる。

| 入口 | 実行中の共通モーダル | 取り消し | 件数を足す既存の知らせ |
| --- | --- | --- | --- |
| Ctrl+E の単体・見開き・範囲など (`export_dialog.rs:760`) | 載る (`export_dialog` / `export_pending`) | 進捗画面の取り消し | `ExportSuccess.ai_results` → 共通の完了集計 |
| 一括書き出し (`export_batch.rs:262`) | 載る | 同上 | 同上 |
| 外部ツールへの実体化 (`materializer.rs:1099`) | 現 generation の実体化中は載る | worker の token・取り消し操作 | `external_tool.rs:2036` → `:2377` |
| 画像結合のプレビュー・保存 (`image_combine/worker.rs`) | Dialog と保存中が載る | 接続の token | 保存結果の `ai_results` |
| 編集を反映した画像をコピー (`edited_clipboard_copy.rs`) | 載らない (非モーダル) | pending の Drop・再コピーで旧要求を取り消し | `edited_clipboard_copy.rs:268` |
| 本への追加 (`books.rs:1781`、`DisplayAdjust` は設定で選んだときだけ) | 載らない (非モーダル) | 無い (既存の操作) | `BookAppendSummary.ai_notes` |

**状態の組み合わせを減らす検討 (統括の指示、CLAUDE.md「設計の簡素化」)**: 「書き出しを待つ間をモーダルにする」を先に検討した。結論は
**新しくモーダルにする入口は作らない**。

- 4 系統 (単体・一括・外部ツール・画像結合) は実行中すでに共通モーダルに載っていて、補正の変更・AI 機能モードの変更・アドオンの削除・
  別ウィンドウの切り替えとの組み合わせは既存の仕組みで消えている。
- モーダルにしても消えない組み合わせが 2 つある。(1) フルスクリーンを閉じて wanted が false になる (既存の書き出しはビューアを閉じても
  続く、`app.rs:89059`)。(2) リモートの取得開始 (排他は GUI のモーダルではなく `try_local_modal_lease` が担い、今の書き出しの owner は
  それを持たない)。どちらも入口のモーダルの有無に関係なく起こるので、下の lease と受付の停止で扱う必要は変わらない。
- 残る 2 系統 (編集コピー・本への追加) は今も非モーダルで、モーダルにするとリリース済みの「待つ間も閲覧・操作できる」使い方を止める
  (CLAUDE.md「通常の使い方が不便になる変更」に当たる)。モーダルにしない。
- 代わりに、**待ちの終わり方を 1 つの規則にして**組み合わせを減らす: 待ちは「結果が出る」か「終端 (受付の変化による取り消し・失敗・
  書き出しの取り消し)」のどちらかで終わる。結果が無い終わり方なら、そのページは AI 着色なしで書き出して件数に数える (書き出しの取り消しは
  既存どおり書き出し全体の取り消し)。書き出しの側で再試行・受付の回復待ち・ページの書き直しをしない。実行中にモードの変更・アドオンの削除・
  リモートの取得開始が起きた場合は、それ以降のページが白黒になり件数で知らせる (利用者の操作による確定した結果で、まれな失敗の扱いではない)。

**決めたこと**:

1. **待ち**: `apply_display_adjust` (`books.rs:2191`) は、方式が AI で `DisplayAdjust` のとき `AiColorizeWait::Blocking { cancel }` の計画を作る
   (今は `AiColorizeStage::NotApplicable` のまま実行される)。`cancel` はその入口の既存の取り消しの token。本への追加は既存の取り消しが無いので、
   既存どおり常に false の token で待つ (新しい取り消しは作らない。待ちは受付の変化・失敗の終端で必ず終わる)。優先度は Background。
2. **SanaInput**: `compose_book_page_with_cancel` の色調補正の前 (`books.rs:2280` の `apply_adjustments_fast` の前) で作り、拡大・ノイズ除去を
   通した後の `apply_display_adjust` まで持ち回る (§4.1 と同じく edit の境界で 1 回)。
3. **材料**: `BookAiMaterials` (`books.rs:459`) に Sana のサービスの参照を持たせる (導入状態の snapshot は持たせない。確定は 4 のとおりサービスの受付で行う)。Sana だけを使うページで材料が落ちないように、材料を残す判定 (`stage_requests_ai`、`books.rs:487`、
   `materializer.rs:823`) は Sana の方式も見る。寸法の予測 (`stage_will_run_ai`) には足さない (Sana は寸法を変えない)。
4. **Checking の確定 (設計レビュー C1 P1-2 で改訂)**: 確定の持ち主は**サービスの受付**だけにする (導入状態・AI 機能モード・DirectML・リモートを
   含む唯一の導出、§4.3)。worker は取り消しを見ながら、受付が `Closed(Checking)` でなくなるまでサービスの mutex と同じ Condvar で待ち、
   確定した受付 (`Accepting` か `Closed(種別)`/`Suspended`) を返す新しいサービスの関数を使う。アドオンの snapshot (`wait_ready`) を別に待たない
   (snapshot は確定済みでもサービスがまだ `Checking` のことがあり、二つの持ち主の食い違いで正しいページを白黒にするため)。
   確定した利用可否の種別を、実行と指紋の両方に同じ値で渡す (未確定のまま指紋・cache の一致を決めない)。
5. **書き出しの lease (セッションの保持)**: 数はサービスの共有状態に置き、操作全体が持つ RAII の guard で増減する (App に新しい項目を足さない。
   worker・外部ツール・画像結合の入口からも同じ形で持てる)。worker がセッションを降ろす判定 (`service.rs:784`) は
   `sessions_wanted || lease の数 > 0` にする。guard は最初の submit より前に取り、取った時点でサービスの中で保持が有効になる
   (App の次のフレームを待たない)。最後の guard の解放で worker に知らせ、仕事の切れ目で既存の規則どおり降ろす。§4.4 の
   「App が毎フレーム wanted に lease を足す」は、この形に置き換える (同じ意味を 2 か所で持たない)。lease の取得・返却と解放の判定は
   待ち行列と同じ mutex で確定する。mIV の終了は既存の書き出しと同じ扱いで、lease を持つ書き出しが残っていても終了を待たない
   (書き出し側が持つサービスの `Arc` が残ることを、サービスの停止の代わりに使わない。終了時の書き出しの扱いは変えない)。
6. **件数**: `AiResultInfo` に AI 着色をしなかったことを載せ、`AiNoteCounts` (`upscale_selection.rs:218`) で「AI 着色なし N 件」を数えて既存の
   文言 (`suffix()`) に足す。見開きは左右のページごとに数える。外部ツールの実体化 cache の record (`materializer.rs:325`) は既存の `ai_results` と
   同じく件数を持ち回る。
7. **指紋**: method / ai_mix / ai_tags は `output_cache_params()` の JSON で既に入っている。`DisplayAdjust` で方式が AI のときだけ、4 で確定した
   **種別** (表示の `(kind, revision)` ではなく kind) を独立の hash domain として入れる (MangaJaNai の `mangajanai_availability` と同じ形、
   `materializer.rs:1762`)。種別が変われば別の鍵になり、古い出力を再利用しない。
   **確定時と実行時の食い違い (設計レビュー C1 P1-1)**: 確定時に `Ready` だった対象ページが、実行時に受付の変化 (リモートの取得開始・モードの変更等)
   で AI 着色なしになった場合、その出力は今回の利用 (書き出し・外部ツールへの受け渡し) と件数の知らせは予定どおり完了させるが、実体化の再利用
   cache (`materializer.rs:1641`) には登録しない。見開きは片側でも食い違えば登録しない。指紋に revision を足して区別する形は採らない
   (成功した結果は内容アドレスで、revision は着色した出力には不要。食い違った出力だけを登録しないほうが単純)。
8. **リモートの barrier**: `LocalAiRemoteBarrierSnapshot` (`app.rs:11705`) に `SanaColorizeService::pending_count()` (表示・背景の待ち行列と
   実行中) を足し、静止の判定と blocker の診断に含める。受付の `Suspended(Remote)` は既存の中央の導出で決まる。
   **順序 (設計レビュー C1 P1-2)**: 取得の開始 (`begin_local_ai_remote_barrier`) の境界で中央の導出 (`reconcile_sana_colorize_service`) を呼び、
   受付を `Suspended` にしてから barrier が `pending_count` を読む。受付が止まった後の submit は `Rejected` になるので、`pending_count == 0` を
   読んだ後に新しい要求が入ることはない。導出は同じ関数を呼ぶだけで、Suspended を別の場所で設定しない。回帰テストで、入力を作っている
   最中の worker の遅れた submit が barrier の後に通らないことを確かめる。
9. **進行を描画に依存させない (設計レビュー C1 P1-2)**: `poll_sana_colorize_setup` のうちアドオンの完了の受領 (`SanaColorizeAddon::poll`) と、
   `reconcile_sana_colorize_service` を、`App::ui` (`app.rs:109558`) から `App::logic` の `service_app_logic` (`logic_service.rs`、
   `service_remote_session` より前) へ移す。ウィンドウを全部トレイへ隠して `ui` が回らない間も、走査の完了・受付の確定・解放が進む。
   取得の画面の描画と、画面の段階の更新のうち描画に要るものは `ui` に残す。移す範囲と理由をコードのコメントに 1 行書く。
   MangaJaNai の poll も同じく `ui` 側にあるが、この項目では変えない (§1.1020 の範囲外。統括へ別項目として報告する)。

**まれな失敗**: 書き出し中の推論の失敗・セッション作成の失敗は §10 の既定の割り切り (ログ + 1 回の通知、そのページは AI 着色なしで件数に数える)。

### 7.2 リモート (mIV Remote)

- **初版はリモートで AI 着色をしない** (§11 で利用者に確認する)。リモートの合成 (`execute_remote_composite`、AI 後の `:6030-6044` も) は
  `AiColorizeStage::Skipped(Remote)` で白黒にする (LUT で代用しない)。
- **保存値を保つ**: `apply_remote_adjustment_values` (`remote_ipc/mod.rs:765-815`) が `colorize` を丸ごと置き換えているので、
  `method`・`ai_mix`・`ai_tags` を既存の値から引き継ぐ (リモートの値の型には足さない。IPC の版は上げない)。スコープの切り替え
  (標準に戻す) で個別設定ごと解除される既存の意味は変えない (MangaJaNai §5.7 と同じ)。
- 接続中は本体のサービスが `Suspended(Remote)` (§4.3)。本体の表示は止まっている前提だが、別ウィンドウの poll で作られる composite は
  利用可否 `Suspended` の鍵で白黒になり、解放後は鍵が戻って作り直される。
- 理由: リモートの AI は `RemoteAiExecutionBridge` と接続の barrier・独自の結果の鍵を持つ別の仕組みで、そこへ Sana を通すと所有の境界が
  1 つ増える。初版では入れず、要望が出たら別項目にする。

### 7.3 別ウィンドウ (detached viewer、凍結ルール)

- 変更: `FinalCompositeEntry`・`FinalCompositePlan`・final-effect の結果の型・保持結果の型への項目追加、各 context の producer 境界での
  観測と仕上げの起動 (§6.3)、描画の `last_drawn` とフェード (§6.5)、旧素材の保持の述語 (§6.4)、VRAM 会計への登録、
  セッションを持ち続けるかの導出で退避中の context の既存の値を読むこと (§4.4。読むだけで、context に項目を足さない)。
- **`ViewerContextBundle` の入れ替え一覧 (`viewer_context_registry.rs:4844-4866`)・detached の述語・viewport の経路は触らない**。
  サービスは App に 1 つで context に属さない (bundle に入れない)。waker は受付時に viewport を固定する既存の形 (`final_prepare_wake`) を使う。
  フェードと ticket は entry の項目なので、bundle の入れ替えで entry ごと付いていく。
- **B0 の調査で加わった範囲 (2026-12-08)**: (1) 取得の画面を、MangaJaNai と同じ既存の配送 (`app/depth_dialog.rs:73` 付近の独立窓の所有、
  `ui_fullscreen.rs:32221`・`app.rs:107823` の表示先の振り分け) に機能として登録する。viewport の生成・移動・F12・活性化の仕組みは変えない。
  (2) wanted の導出で parked の context の既存の `fullscreen_idx()` を読む (§4.4、読むだけ)。どちらも detached の述語と bundle の入れ替え一覧は変えない。
- この変更が「症状パッチではない構造的な変更」に当たり、触れる範囲が上のとおりであることを独立レビューで確かめる。触れた場合は
  [detached-rework-plan.md](detached-rework-plan.md) に記録する。(R1 の判定: 「App 共通サービスと context 所有の cache / ticket に分ける方向は
  症状パッチではなく構造として妥当、swap リストの追加も不要」。)

### 7.4 そのほか

- サムネイル: カラー化を掛けない今のまま。
- MCP: 補正の値は公開していない (`settings_transfer.rs:808` の分類)。Settings に新しい項目は足さない (上限は固定値)。
- 動画: 対象外 (カラー化の対象は Image / ZipImage / PdfPage だけ、`ui_fullscreen.rs:13001`)。
- パイプラインのデバッグ出力 (`pipeline_debug.rs:817`): AI 着色の段を「適用 / 待ち / 使えない」として書き出す。
- 診断 (`previous_run_diagnostics`) の列挙に追加が要るかを実装担当が確かめる。

## 8. 追加モデルの取得と配布

- `AddonKind::SanaColorize`、`src/sana_colorize_addon.rs` (MangaJaNai の `mangajanai_addon.rs` と同じ形: 導入状態 = 確認中 / 導入済み / 未導入 /
  削除予約、snapshot、起動時の大きさだけの確認、取得後と再追加時の全 sha256、次回起動時の削除)。置き場所 `<data_dir>\addons\sana-colorize\`。
- Release: タグ `sana-colorize-model-v1` (prerelease、latest にしない。一度出した資産は上書きしない)。資産 10 個:
  `encode.onnx`・`encode.onnx.data`・`head.onnx`・`blocks.onnx`・`out.onnx`・`decode.onnx`・`decode.onnx.data` (allowzero 書き換え済み)・
  `sana-colorize-model-index.json`・`LICENSE` (Apache-2.0 本文)・`NOTICE`。最大は `blocks.onnx` 1.38GB で `parts` は不要 (2GiB 未満)。
  外部データの名前はグラフに入っているので変えない。
- index の検証: schema・model_id・9 ファイル (index を除く) の名前と種類の固定の組 (`FileKind::Model` 7 個・License・Notice)、`parts` 空、
  license 文字列の固定値、大きさの上限 (1 ファイル 2GiB−1、合計 3GiB)。`FileKind` に外部データの種類は足さず Model として扱う。
- 作成の道具 `tools/sana_colorize_model/build_sana_colorize_addon.py`: 入力は配布元 `4ce79a17` の 7 ファイル (大きさと sha256 を固定値と照合)。
  5 グラフの Reshape の `allowzero` を 1 → 0 に書き換え (ComiColorMate と同じバイトの書き換え。書き換え後の sha256 を固定値と照合)、
  index・NOTICE を出力する。NOTICE: 元のリポジトリと 2 つのリビジョン、Apache-2.0、改変の内容 (Reshape の属性、重みは変えていない)、
  学習データの出どころが公開されていないこと、色は AI の推定で作品の正しい配色ではないこと。道具の単体テストは小さな偽の ONNX で行う。
- 開発用: `scripts/install-local-sana-colorize-addon.ps1` (MangaJaNai の同名の道具と同じ形、ASCII のみ) で研究フォルダのファイルから
  隔離 data-dir へ配置できるようにする。**Release への公開は利用者の了承を得て公開担当が行う** (本セッションはアップロードしない)。
- 取得の画面: AI 着色を選んだとき未導入なら出す (MangaJaNai の `ui_dialogs/mangajanai_addon.rs` と同じ形)。大きさ (index の合計、約 2.7GB)・
  `model_footprint` の GPU メモリと時間の目安・取得元「mImageViewer の GitHub Releases」・保存先・ライセンスの表示・「ダウンロード / 今はしない」。
  取得中は非モーダル。**導入が終わっても選択は自動で完了しない** (もう一度選ぶ。MangaJaNai と同じ)。値は導入まで変えない。
- `model_footprint.rs` に Sana の行を足す (512×736 で +7.7GB、20 step 約 1.2 秒・step キャッシュありで約 0.7 秒、RTX 4090、§7.5 の試験)。
- 環境設定の「拡張と診断」に Sana の行 (導入状態・大きさ・削除) を足す。About のライセンス一覧・`installer/readme*.txt` に表記を足す。

## 9. 公開文書・設計文書

- マニュアル `manual/adjustment.html` のカラー化の節に「AI 着色」(方式・混ぜ具合・5 項目・白黒で見せてから色が付くこと・必要な VRAM の目安
  (表示などの分を含め専用メモリ約 10GB 以上。増加量約 7.7GB と測った条件は残す。§1.1058 段 A)・DirectML の GPU が必要・高画質モードだけ・リモートでは使えない)。「色は AI が推定したもので、作品の
  正しい配色ではない」と処理内容で書く。`settings.html` に追加モデルの節とデータフォルダの表の行。
- 製品ページ `index.html`: カラー化のカード (150 字以内、`check_site_cards.py`)・追加モデルのライセンスの節。
- `privacy.html`: 「端末内に保存されるデータ」に `addons\sana-colorize\` と `cache\ai-colorize\` (着色結果の保存、上限 1GiB)。
  「任意コンポーネントのダウンロード」に AI 着色のモデル。製品ページの「安心して使えます」の「〜だけ」「〜はありません」を確かめる。
- 設計文書: `preset-and-adjustment.md` §2.2・§3・§4 (無効化の早見表に「AI 着色の結果は内容アドレスで失効しない」)、`display-pipeline.md` §2.3
  (完成度・仕上げの遷移・旧カラーの保持・フェード・画素の同一性)、`async-architecture.md` (サービス・ticket・受付・barrier)、
  `ui-responsiveness.md` §4 (UI スレッドで I/O をしない)、`architecture-overview.md` のモジュール表。
- 更新履歴の案は統括へ渡す (本書の範囲では書かない)。

## 10. 状態の組み合わせを減らす検討・まれな失敗の割り切り

| 手 | 採否 | 理由 |
| --- | --- | --- |
| 結果の鍵を入力の画素の内容アドレスにする | **採用** | 失効の表・別 context への配送・保存結果の世代が要らない。費用は PDF のズーム等での再推論 (§4.2) |
| SanaInput を edit の境界で 1 回作り、小さな値として持ち回る (R1 #1) | **採用** | edit result の無い入口でも同じ鍵になる。after-AI から鍵を作る分岐を作らない |
| 終端結果を ticket が持つ (R1 #4) | **採用** | LRU の退去・停止中の context と完了の受け渡しを組み合わせない |
| 仕上げを entry の 1 回の遷移にし、base だけで完結させる (R1 #2) | **採用** | 「取り消して再起動」の繰り返しと、edit / final AI の cache の生存への依存を作らない |
| 完了を観測で取り込み (pull)、起動は既存の admission を通す (R1 #10) | **採用** | サービスが context の状態を書かない。停止中の別ウィンドウへの配送経路を作らない。D3 の CPU 予約・GPU 登録の予算を保つ |
| 受付の状態を待ち行列と同じ mutex で切り替える (R1 #9) | **採用** | 遅れて来る submit を受付側で閉じる。Cancelled は利用可否の変化と一緒にだけ起き、鍵の変化で作り直される |
| フェードの根拠を「実際に描いた」印にする (R1 #7) | **採用** | 表示単位の idx からの推測をやめる。印は entry の 1 項目 |
| 透過を含む画像はフェードしない (R1 #8) | **採用** | アルファを二重に積まない描画のために新しい描画経路を作らない。即座の切り替えは既存の表示を劣化させない |
| フェードの打ち切り処理を作らない | **採用** | 描かれなければ時間が過ぎて消える |
| 旧カラーの保持を 1 つの述語にまとめる (R1 #5) | **採用** | 既存の 2 つの保持の仕組みの選択・解放の全入口が同じ判定を使う |
| 寸法の固定セッションを使わない | **採用** | 寸法の枠と作り直しの状態を作らない。費用は約 3 割の速度 |
| セッションを ModelSessions の LRU に入れず worker が専有、持ち続けるかは毎フレームの導出で決める (R2 #9) | **採用** | 既存の退去規則と組み合わせない。VRAM の空きを見ない。context ごとの lease の取得・返却 (mount の入れ替えとの組み合わせ) を作らない |
| 受付の状態を 1 つの関数で導出し、変化ごとに revision を進めて鍵に入れる (R2 #2) | **採用** | 取り消し済みの entry が鍵の一致で復活する組み合わせを消す。リモート解放の後の「戻し先」を個別に持たない |
| final AI の鍵に「Sana の入力を持つか」のビットを入れる (R2 #5) | **採用** | 「表示素材はあるが Sana の入力が無い」受付の状態を作らない。費用は方式の切り替え時の final AI の再実行 |
| 仕上げを `complete` の entry に限り、実行中の所有を既存の pending map だけにする (R2 #6) | **採用** | final AI の暫定 base との並走と、entry と map の二重所有を消す |
| 代役の色に、同じ entry の Ready の ticket の結果も使う (R7 で追加) | **取り下げ** (R7 P1、統括の判断 X) | カラーの代役のあとに白黒の本体へ切り替わり、カラー → 白黒 → カラーになる。カラーの代役を仕上げまで保持する案 (Y) は、旧カラー保持の述語の適用箇所を 3 か所増やし、表示の選択の側に組み合わせを足すので採らない |
| 先読みでは仕上げをしない (S1、§10.1) | **取り下げ** (R5・R6) | 組み合わせを表示の準備判定・代役・旧表示の保持の側へ移しただけだった |
| 先読みで推論もしない (S2、§10.1) | 不採用 | D7 を崩す |
| AI 着色のページで代役に色を付けない (§10.1) | 不採用 | めくりの最中に白黒 → カラーの切り替わりが見え、D7 に反する |
| AI 着色を final AI の job の一段にする (§10.1) | 不採用 | 既存の暫定 entry は `complete=false` で、nav lock が `complete` を待つため白黒を見せる D7 と合わない |
| フェードを描画の条件が変わったら終える (R2 #8) | **採用** | 旧素材の作り直し・部分出力の範囲管理を作らない |
| DirectML が一度失敗したらこの起動の間は使えない・失敗した鍵は再要求しない | **採用** | 再試行・失敗の種類分けをしない。再起動でやり直す |
| 「濃さを整える」等の LUT 用の項目を AI では使わない・`ColorizeMode` に AI を足さない | **採用** | 輝度の意味の重複と、旧版が行ごと捨てる値を作らない (§3) |
| リモートで AI 着色をしない (初版) | **採用 (要確認)** | リモートの AI の別の仕組みと組み合わせない (§7.2) |
| 取得をモーダルにする | 不採用 | 既存のアドオンと同じく非モーダル。取得中は「未導入」のまま扱うだけ |
| 書き出しで AI 着色を待つ間をモーダルにする (段 C、統括の指示で検討) | 不採用 | 6 系統のうち 4 系統は実行中すでに共通モーダル。フルスクリーンを閉じる・リモートの取得開始はモーダルでも消えない。非モーダルの編集コピー・本への追加をモーダルにするとリリース済みの使い方を止める。代わりに待ちの終わり方を 1 つの規則 (結果か終端、終端なら AI 着色なしで件数) にした (§7.1 段 C の確定) |
| 書き出しの lease の数をサービスに置く (段 C) | **採用** | worker・外部ツールの入口からも同じ guard で持て、取った時点で保持が効く。App に項目を足さず、wanted の意味を 2 か所に持たない |
| 白黒を見せずに待つ (§7.4-5 の旧推奨) | 不採用 | 利用者の決定 D7 |
| 着色中の「処理中」表示を出す | 不採用 | 白黒は完成物。フルスクリーンの AI 状態表示 (アップスケールの状態と同じ場所) に「AI 着色中」を出す |

**まれな失敗は割り切り (ログ + 通知 [+ 作り直し])**: 取得の失敗・sha256 不一致・ディスクフルは既存のアドオンと同じ (ログ・通知・
「もう一度追加してください」)。結果のディスク保存の失敗・壊れたファイルはログだけで、未保存として扱う (作り直せるデータ)。
セッション作成の失敗・推論の失敗はログと 1 回の通知で、そのページは白黒。再試行・自動の再確認は足さない。利用者の設定 (方式・タグ・
混ぜ具合) は失敗を理由に変えない。

### 10.1 範囲を減らす検討 (2026-12-08、統括の依頼)

R4 の ACCEPT の後、統括の依頼で CLAUDE.md の「状態の組み合わせを減らす」を当て、組み合わせ自体を減らせないかを検討した。
R1〜R3 の指摘のうち非同期の組み合わせに由来するものは主に 2 群だった。(a) 先読み・連結読みの準備帯で始めた仕上げ
(R2 P1-3 の D3 の容量上限、R3 P1-1 の表示用への昇格)、(b) フェードを始める条件 (R1 P1-7、R2 P1-4、R2 P2-8、R3 P2-3、R3 P2-4)。

| 案 | 中身 | 結果 |
| --- | --- | --- |
| S1 | 先読みは Sana の推論の要求だけを出し、白黒 → カラーの仕上げは表示中のページでだけ行う | **一度採用し、R5・R6 の後に取り下げ** (下の経緯) |
| S2 | S1 に加えて、先読みからの推論の要求も出さない | 不採用。保存結果の無いページはめくるたびに白黒 → 約 1.2〜1.5 秒後 (推測) にフェードになり、D7「先読みで間に合ったページは最初からカラー」を崩す |
| 代役の色をやめる | AI 着色のページではページめくりの代役に色を付けない | 不採用。めくりの最中に白黒 → カラーの切り替わりが見え、D7 に反する |
| final AI の job の一段にする | Sana を既存の final AI の job (AiJobQueue) の最後の段にし、既存の暫定表示・先読み・保持の仕組みに乗せる | 不採用。既存の暫定 entry は `complete=false` で、既存の経路の一部 (従来型の nav lock `ui_fullscreen.rs:15733` が `current_final_composite_is_complete`、`app.rs:97999` を待つ等) が `complete` を待つ。typed navigation のように素材の有無で readiness を決める経路 (`ui_fullscreen.rs:14996`) もあるが、そのまま統合すると白黒を見せる D7 を満たせない経路が残り、完成度の扱いを横断的に変える必要がある (R7 P3 で表現を限定)。`complete` の意味を変えると、本設計が §6.2 で扱った組み合わせが戻る。加えてタグの変更でアップスケールも再実行になる |

**S1 の経緯と取り下げの理由**: S1 では、先読みで推論が間に合ったページを「白黒を見せずにカラーで出す」ために、表示の側で白黒をどう扱うかを
決める必要があった。

- R5 (S1 の最初の形「推論の終わった白黒を表示可否の述語で隠す」) — REVISE 3 件: 連結読みは cache 済みのページで ensure を呼ばず仕上げが
  起動しない (`ui_fullscreen.rs:17640`・`:53686`)、白黒を隠しても代役が白黒を出す (`:34212`・`:56333`)、cache を直接読む resolver
  (`app.rs:115263`) と holdover / nav lock の解放に述語が届かない。
- R6 (改訂「画面外の白黒は推論の完了で cache から外し、既存の producer に作り直させる」) — REVISE 3 件: 外す処理が移動先の readiness の
  確定 (`update_phases.rs:2459`) より後で、旧 unit を手放した後に表示が欠ける、外した entry の base と結果が失われ元画像の読み直しや再推論になる
  (`app.rs:97680`・`:94633`)、Legacy の pending 中は先読みが止まり (`app.rs:90541`) ページめくり中は回収も延期される
  (`ui_fullscreen.rs:20677`・`app.rs:96804`) ので代役が白黒のまま残り D7 に反する。
- どちらも、表示の準備完了・代役・旧表示の保持という既存の仕組みの側に新しい組み合わせを作っていた。S1 は組み合わせを減らさず、
  移していた。R4 の形 (投機でも仕上げ、表示に入ったら既存の `promote()` で表示用へ昇格) は、組み合わせを final-effect の pending の中に
  閉じ込めていて、R4 で P1・P2 なしの ACCEPT だった。そこで S1 を取り下げ、R4 の形に戻した (統括の了承 2026-12-08)。
- R5 #2 の指摘 (推論の完了から仕上げの完了までの間の代役が白黒) は、R4 の形でも同じ間が残る。R7 で「代役が同じ entry の Ready の
  ticket の結果も使う」を足したが、R7 P1 (カラー → 白黒 → カラー) で取り下げた (統括の判断 X)。この間に移ったページは、D7 の読み方
  (§0、「間に合った」= 色の仕上げまで済んだ) どおり白黒 → フェードで、カラーから白黒へは戻らない。この間の長さは
  `ai_colorize/ready_to_finish` (§6.1) で実測し、長すぎれば相談する。

## 11. 利用者に確かめること (統括経由)

| # | 内容 | 推奨 | 費用・影響 |
| --- | --- | --- | --- |
| Q1 | AI 機能モードが「高画質」のときだけ動く | はい (MangaJaNai と同じ) | 「低負荷」「無効」では白黒 + 注記 |
| Q2 | リモートでは初版は AI 着色をしない (白黒で見せる。保存値は保つ) | はい | リモートで使いたい場合は別項目 |
| Q3 | 書き出し (Ctrl+E・編集を含むコピー) でも AI 着色を掛ける (結果が無ければ待つ) | はい | 一括書き出しが 1 ページ 1〜2 秒ずつ長くなる |
| Q4 | 着色結果のディスク保存の上限 1 GiB (固定、UI なし) | はい | 約 3,000 ページ分 (推測) |
| Q5 | フルスクリーンを全部閉じたら (書き出しも無ければ) Sana を VRAM から降ろす | はい | 開き直すと読み込み 4〜5 秒 |
| Q6 | 透過を含む画像ではフェードせず、着色が終わったら切り替える | はい | 透過 PNG の漫画ページは少ない見込み (推測) |

## 12. 段階 (実装担当への分け方)

| 段 | 中身 | 関連テスト |
| --- | --- | --- |
| A | 推論の核: `directml::create_session_directml_only`、`src/ai/sana_colorize/` (SanaInput・鍵・サンプラー・色差の合成 §4.5・サービスの受付・待ち行列・相乗り・ticket・取り消し・メモリ LRU・ディスク保存・lease)、追加モデル (`AddonKind`・index 検証・作成の道具・ローカル配置の道具・`model_footprint`)、タグ ID の照合 | 純関数 (鍵の決定性・タグで変わり混ぜ具合で変わらない・縮小寸法の表・合成の輝度と黒白の無彩色 (段 I から明部の暗化・暗部の明化・規則 1 のビット同一性へ変更)・透過)、サービス (Display の番号順 / Background FIFO・相乗り・昇格・購読者 0 で取り消し → 同じ鍵の再要求・失敗の記録・受付の停止の順序・遅れた submit が Rejected・受付の変化で revision が進み種別が戻っても戻らない・wanted=false かつ実行中なしで解放)、index 検証、道具の単体テスト。**GPU 試験** (`-Gpu`、研究フォルダのモデルを環境変数で渡し、無ければ skip): ort-trial の dump と同じ入力で出力が一致 (画素平均差 0.001 未満)・ノードの配置・step キャッシュ |
| B | 設定と表示: `ColorizeParams` の 3 項目・`sanitize`・差分合成・書き手、計画の全入口への SanaInput (§4.1 の表、`AiJob.sana_source`、`FromEditInWorker`)、final AI の鍵のビット、受付の導出と revision の鍵への反映、セッションを持ち続けるかの導出、実行器の段、`EntryAiColorize`・仕上げの遷移・admission、`complete` の読み手の分類 (**着手前に一覧を報告**)、旧カラー保持の述語、`last_drawn`・フェード・資源の所有と VRAM 会計・描画条件 (素材の識別を除く) の変化での終了、画素の同一性・代役、補正パネルの UI (方式・混ぜ具合・5 プルダウン・利用可否・取得の画面)、AI 状態表示 | 状態遷移 (Pending → 仕上げ 1 回 → Applied、直前に白黒を描いていたときだけフェード・別ページへ移った後の完了はフェードなし、先読み・見開きの代役だけ描いたページはフェードなし、Skipped/Failed は終端、pending にある間は再起動しない、base が差し替わった後の古い結果は捨てる、`complete=false` は仕上げない、表示 unit の仕上げは D3 の容量上限で断られない、停止中 context の ticket が LRU の退去後も読める、高画質→低負荷→高画質で旧 entry が再利用されない、方式の切り替えで final AI の鍵が変わり PDF 保持・D3 が edit の経路へ落ちる)、代役が古い設定の Applied を使わない、代役は Pending の entry の ticket の結果を使わない (Applied だけ)、`ai_colorize/finish`・`ai_colorize/display_wait`・`ai_colorize/ready_to_finish` の計装、別ウィンドウ 1 つを閉じても他がフルスクリーンなら Sana を解放しない、保持 (source reload・連結読みで Pending が旧カラーを置き換えない)、画素出力が着色を待つ、パノラマ・代役の作り直し、別 context の不変 (観測が他 context の cache を変えない)、handler-level の UI テスト、serde、UI スナップショットの更新 |
| C | 書き出し・コピー・指紋、リモートの保存値の引き継ぎと白黒、barrier、公開文書・設計文書 | 書き出しの Blocking の取り消し・Checking の確定待ち・使えないときの件数、リモートの値の変更で AI 項目が残る・スコープ切替で解除・リモートの合成は白黒、barrier の待ち件数、`check_site_cards.py`・`check_ui_glyphs.py` |

- **段 B の分け方 (B0 の調査の後、2026-12-08)**: B0 = 読むだけの調査 (`complete` の読み手・入口・書き手・描き手等の一覧)、
  B1 = 設定・入口・計画・実行器・entry の状態・仕上げの遷移・計測 (ticket の終端の公開時刻を持たせる)・`complete` の読み手の用途分け・
  受付と解放の導出・UI・取得の画面・環境設定の行・AI 状態表示・`pipeline_debug`・前回終了の診断、B2 = 旧カラーの保持・`last_drawn` と
  フェード・画素の同一性と代役・パノラマ・画素出力の待ち・3D 写真 (表示中と次ページ、進捗の分類で Sana 待ちを「利用不能」にしない)・
  UI スナップショット。リモートの保存値の引き継ぎと `Skipped(Remote)` は新しい項目の初期化と同じ所なので B1 に前倒しする (段 C から外す)。
- 各段の後に関連テスト (run-heavy 経由、GPU を使うものは `-Gpu`、nextest は `-j 12` まで) と Sol の独立レビュー。
  App の状態・非同期・複数ウィンドウの共有の土台 (`FinalCompositeEntry`・final-effect の poll・VRAM 会計) に触れるので、段 B の後に本体 lib の全件を流す。
- 実機確認 (利用者): 着色の見た目・待ちの見せ方 (白黒 → フェード)・先読みで最初からカラー・見開き・連結読み・別ウィンドウ・書き出し・PDF のズーム。
  インストーラ版の確認は統括の統合ビルドで行う。

## 13. 独立レビューの記録

### R1 (2026-12-08、対象 `4d3e8cdc2`、Codex gpt-6.1-sol / xhigh / read-only、MCP 無効、thread `01a25133-d889-7f12-9507-9093e0d014f1`) — 判定 REVISE

P1 8 件・P2 5 件。設計担当がコードで確かめ、すべて採用して R2 に反映した。

| # | 指摘 | 対応 |
| --- | --- | --- |
| P1-1 | edit result が無い計画の入口がある (`app.rs:97303`・`:97631`、`final_prepare.rs:321`、`prepared_edit.rs:1178`、`books.rs:2281`) | SanaInput を edit の境界で作り持ち回る (§4.1) |
| P1-2 | `complete=true` の早期 return で再合成が始まらない・取り消しの繰り返し | entry が 1 回だけ所有する仕上げの遷移、promote は早期 return の前 (§6.2・§6.3) |
| P1-3 | 代役の `colorize_applied=false` が着地点へ「対象外」として逆流 | 適用可否と結果の有無を分け、サムネイルから鍵を作らない (§6.6) |
| P1-4 | 64 件の LRU を完了の受け渡しに使えない | 終端結果を ticket が持つ。Cancelled と Failed を分ける (§4.3) |
| P1-5 | 連結読みは解放条件だけでは旧カラーを保てない | 選択と解放の全入口で 1 つの述語 (§6.4) |
| P1-6 | パノラマ・代役が key だけで画素を識別 | 画素の同一性を分ける (§6.6) |
| P1-7 | 「現在 unit の idx」は白黒を描いた証拠にならない | 描画で立てる `presented` (§6.5) |
| P1-8 | 通常の重ね描きは透過画像を正しくフェードできない | 透過を含む画像はフェードしない (§6.5、Q6) |
| P2-9 | 受付の停止・解放のライフサイクル不足 | 受付の状態と lease (§4.3・§4.4) |
| P2-10 | pull を既存 poll に足すだけでは D3 の制約を失う | 観測と受付を分け、既存の admission・フレームの識別を使う (§6.3) |
| P2-11 | 旧 TextureHandle だけでは描画資源と VRAM 会計が不足 | 旧の Native scaler の出力を移して所有し、会計に登録 (§6.5) |
| P2-12 | 輝度不変が clamp 後に成立しない | 収まる最大の倍率で縮める合成 (§4.5) |
| P2-13 | 完成度の表の読み手の分類 | §6.2 の表を R1 の列挙で作り直し |

### R2 (2026-12-08、対象 `4831ff328`、同じ thread を resume) — 判定 REVISE

R1 の 13 件は RESOLVED 7・PARTIAL 6。新しい指摘は P1 4 件・P2 5 件。設計担当が根拠の行を読んで確かめ (例: `app.rs:97781` が
色調補正済みの `adjusted` を AI へ渡す、`prepared_edit.rs:1230` の計画は `:278` 以降の編集合成より前)、すべて採用して R3 に反映した。

| # | 指摘 | 対応 |
| --- | --- | --- |
| P1-1 | final AI の入力は色調補正済みのことがある・編集先行準備の計画時に edit result が無い | `AiJob.sana_source` に補正前の画素、計画は `SanaInputSource::FromEditInWorker` (§4.1) |
| P1-2 | 種別が元に戻ると取り消し済み entry の鍵が復活する | 受付を 1 つの関数で導出し、変化ごとに revision を進めて `FinalCompositeKey` に入れる (§4.3・§4.4) |
| P1-3 | 表示中の仕上げを D3 の容量上限に通すと永久に終わらないページができる | 表示 unit は通常表示の経路、投機だけ D3。投機の容量拒否は終端にしない (§6.3) |
| P1-4 | 「過去に描いた」印は完了時に表示中であることを表さない | (R2 時点) `last_drawn_frame` が今か 1 つ前のフレームのときだけフェード (§6.5) |
| P2-5 | SanaInput 欠落時の fallback が PDF 保持・live AI・D3 で通常経路へ届かない | final AI の鍵に「Sana の入力を持つか」のビット。fallback の状態を作らない (§4.1) |
| P2-6 | entry 内の Running と既存 pending map の二重所有・暫定 base との並走 | 仕上げは `complete` の entry だけ、実行中の所有は pending map だけ、採用は base の `ptr_eq` (§6.3) |
| P2-7 | 代役が idx だけで古い設定の結果を選ぶ | 今の設定・利用可否から求めた key と完全一致する entry だけ (§6.6) |
| P2-8 | 保持した Native 出力はズーム・パン後に範囲が合わない | 描画の要求が変わったらフェードを終える (§6.5) |
| P2-9 | viewer の lease の保管先が未定義で凍結条件を確定できない | lease を数えず、mount 中と退避中の context の既存の値から毎フレーム導出 (§4.4・§7.3) |

### R3 (2026-12-08、対象 `207716217`、同じ thread) — 判定 REVISE

R2 の 9 件は RESOLVED 4・PARTIAL 5。新しい指摘は P1 1 件・P2 5 件。根拠の行を読んで確かめ (`app.rs:97808` の worker には色調補正・
シャープ化後の 1 枚だけが渡る、`final_prepare.rs:34` の `promote`、`app.rs:97965` の有効 entry の照合)、すべて採用して R4 に反映した。

| # | 指摘 | 対応 |
| --- | --- | --- |
| P1-1 | 投機で起動済みの仕上げが、白黒 entry の早期 return のため表示用へ昇格しない | 役割と照合情報を分け、早期 return の前に既存の `promote()` で昇格 (§6.3) |
| P2-2 | 通常表示の worker に補正前の画素が渡らない | `SanaInputSource::FromEdit(Arc)` で補正前の `edit_pixels` を渡す (§4.1) |
| P2-3 | フレーム番号の近さだけでは今の表示対象を確定できない・番号は viewport ごと | `(ViewportId, フレーム番号)` と「今も表示 unit に属する」の両方 (§6.5) |
| P2-4 | Native の鍵全体を比べると素材の差し替え自体で終了する | 素材の識別を除いた描画条件だけを比べる (§6.5) |
| P2-5 | 代役の鍵 (サムネイル寸法) と完成 composite の鍵が食い違う | 既存の `exact_complete_final_composite_entry` と同じ規則で有効な entry を選ぶ (§6.6) |
| P2-6 | `submit` が即座に Ready を返しても白黒の Pending になる | `submit` 直後に 1 回状態を見て、Ready は即合成・Failed/Rejected は終端 (§5) |

補足 (R3 の指摘外の注記): セッションを持ち続けるかの導出 (§4.4) で使う「フルスクリーンが論理的に開いている」は
`ViewerSession.presentation` ではない (既定でも Fullscreen、`viewer_session.rs:20`)。実装担当は `projected_viewer_session_open_for`
(`app.rs:25509`) のような既存の論理的な開閉の条件を、mount 中・退避中の両方でどう読むかを着手前に報告する。

### R4 (2026-12-08、対象 `d1b33dbc2`、同じ thread) — 判定 ACCEPT

R3 の 6 件はすべて RESOLVED。P1・P2 なし。P3 1 件 (§4.1 の表で、保持・live の final AI 結果から計画を作る先読みの分岐 `app.rs:90467`・`:90594` には
補正前の `edit_pixels` が無いので、`Ready(entry.sana_input)` と分けて書く) は R5 で反映した。

### S1 の試行 (R4 の後、統括の判断で採用 → 取り下げ)

経緯と取り下げの理由は §10.1。以下の R5・R6 は S1 の形に対するレビューで、R7 で R4 の形に戻したので、その対応は設計の本文には残っていない
(R5 の補足「`last_drawn` は描画先 viewport の番号と比べる」だけは §6.5 に残す)。

### R5 (2026-12-08、対象 `251383416`、同じ thread) — 判定 REVISE

「範囲を減らして解消」とした R2 P1-3・R3 P1-1 は解消と判定 (表示の仕上げは LegacyDisplay に固定、投機の容量判定・昇格は不要)。
S1 の最初の形 (推論の終わった白黒を表示から隠す) に指摘 3 件。根拠の行を読んで確かめた (連結読みは cache 済みのページを
`ui_fullscreen.rs:17640` で処理対象から外し `:53686` で ensure より先に cache を選ぶ、代役は `:34212`・`:56333` で白黒を出す、
resolver `app.rs:115263` は entry のテクスチャを直接返す)。

| # | 指摘 | 対応 |
| --- | --- | --- |
| P1-1 | 連結読みの cache 経路では ensure が呼ばれず仕上げが起動しない | 照合を先読みの producer の前 (連結読みの cache 選択より前) で 1 フレーム 1 回行う (§6.3) |
| P1-2 | 白黒を隠しても代役が白黒を出し、D7 を満たせない | 画面外の白黒は推論の完了で cache から外し、先読みがカラーで作り直す。代役は `Applied` を使える (§6.1・§6.6、§10.1 の R5 での改訂) |
| P2-3 | 表示可否が resolver・holdover・nav lock の解放に届かない | 表示可否の述語を作らない。entry がある = 表示に使える、のまま (§6.1) |
| 補足 | `last_drawn` は渡された `ctx` ではなく描画先 viewport の番号と比べる | §6.5 に明記 |

### R6 (2026-12-08、対象: 作業ツリーの S1 改訂版、同じ thread) — 判定 REVISE

R5 P1-1 は RESOLVED、P1-2 は NOT RESOLVED、P2-3 は PARTIAL。新しい指摘 3 件 (readiness の確定後に外す、外した entry の base と結果の喪失、
Legacy の pending 中・ページめくり中に代役が白黒のまま残る)。根拠の行を読んで確かめ、指摘を一件ずつ塞ぐのではなく S1 を取り下げて
R4 の形に戻した (§10.1、統括の了承)。R5 #2 だけは R4 の形でも当てはまるので、代役の色に同じ entry の Ready の ticket の結果を使って閉じた (§6.6)。

### R7 (2026-12-08、対象: 作業ツリーの R4 復帰版、同じ thread) — 判定 REVISE

S1 の名残は本文から撤去済みと判定。指摘 2 件。

| # | 指摘 | 対応 |
| --- | --- | --- |
| P1 | 代役の色に Pending の Ready の結果を使うと、ページめくり・見開きの settling の終わりに白黒の本体へ切り替わり、カラー → 白黒 → カラーになる (`ui_fullscreen.rs:34157`・`:56324`、`app.rs:97657`) | 追加を外した (統括の判断 X)。D7 の読み方を §0 に明記。間の長さは `ai_colorize/ready_to_finish` で実測 (§6.1・§6.6・§10・§10.1) |
| P3 | final AI の一段にする案の不採用理由が一般化されすぎ (typed navigation は素材の有無で readiness を決める、`ui_fullscreen.rs:14996`) | 「既存の経路の一部が `complete` を待つ」に限定 (§10.1) |

### R8 (2026-12-08、対象: 作業ツリーの R8 版、同じ thread) — 判定 ACCEPT

R7 の 2 件は RESOLVED。新規指摘なし。撤回した案 (Ready の ticket の代役利用・`mono_displayable`・entry の削除) は本文・§12 に残っていないと確認された。

## 14. 段 B1 実装の引き継ぎ (2026-12-08)

`fbbdf502e` の設計差分を基準に、設定・入力の持ち回り・受付と wanted の導出・実行器・仕上げの遷移・計測・UI と取得画面・診断・リモートの保存値保持を実装した。
ビルド・テスト・製品の起動・GPU の実行は行っていない。以下のテスト一覧は追加・更新したソースの一覧であり、成功の記録ではない。

### 段 C の引き継ぎ (2026-12-08)

C1 のコード (`f9a498534`) に対応する公開文書・設計文書を更新した。検証・独立レビューの結果は設計担当が管理し、ここでは実行結果を追記しない。

- 公開文書: `htdocs/mimageviewer/manual/adjustment.html`、`htdocs/mimageviewer/manual/settings.html`、`htdocs/mimageviewer/index.html`、`htdocs/mimageviewer/privacy.html` (日本語・英語)。方式と条件、白黒からの切り替え、出力時の件数、追加モデル、保存先と通信、ライセンスを反映。
- 設計文書: `docs/preset-and-adjustment.md`、`docs/display-pipeline.md`、`docs/async-architecture.md`、`docs/ui-responsiveness.md`、`docs/architecture-overview.md`。内容アドレスの結果、表示の状態と資源所有、操作全体の lease、受付確定と Remote barrier、logic 側の進行を反映。

### 実装の表現に関する補足

- 仕上げは既存の final-effect worker と共通の tail を使うため、計画の内部値に `AiColorizeStage::Finish` を追加した。新しい推論や producer の所有者は作らず、実行中の所有は `final_effect_pending` だけ。採用は元の Pending と base の `Arc::ptr_eq` で照合する。
- Completed の編集先行準備は実行器を再実行せず、ticket・base・表示待ちの計時を含む状態を引き継ぐ。worker に渡す `Arc<PreparedEditInput>` の Send/Sync を保つため、UI の `Cell` 自体ではなく不変の `EntryAiColorizeSnapshot` を渡し、採用時に戻す。`last_drawn` は項目とこの転送だけで、描画からの書き込みは B2。
- 方式が Ai の final AI 鍵の入力ビットはカラー化の入切にかかわらず立てる。入切だけで SanaInput の無い既存 AI 結果を再利用する組み合わせを作らない。Lut では SanaInput を作らない。
- 取得画面は MangaJaNai と同じ既存の owner と配送に機能登録した。viewport の生成・移動・F12・活性化・detached の述語・bundle の入れ替え一覧には変更を加えていない。

### parked context の確認結果

AtRest のまま `fullscreen_idx == None` の context に新しい論理的オープンを開始する production 経路は見つからなかった。
`with_viewer_context_state` と `with_viewer_context` は callback の前に既存の mount を行う。文書・ナビゲーションの完了もその所有 context を mount して進め、park の取り消しは `ContextAsyncOwner::terminate_on_park` に集約されている。
参照点は `src/app/viewer_context_registry.rs` の `ContextRef::fullscreen_idx`・`with_viewer_context_state`・`build_viewer_context`・`ContextAsyncOwner::terminate_on_park`、`src/app.rs` の `update_active_viewer_context`、`src/app/book_composition_runtime.rs` の `poll_book_composition_service`。

ただし独立窓の本を Building で開く際、`fs_nav_after_pdf_enumerate` を設定してから Commit し、`fullscreen_idx == None` のまま一度 AtRest に置く既存経路はある (`src/app.rs` の `detached_descriptor_*` の build callback、B1 前の行 73158 付近)。
これは AtRest で開始したものではなく Building で始めた遅延オープンで、次の active context の pass で mount して進む。設計指定どおり、AtRest の wanted は `ContextRef::fullscreen_idx().is_some()` だけで導出し、この待機意図は数えない。Retiring も数えない。

### runner への引き継ぎ

最初の filter は指定どおり `test(/ai_colorize/)`。段 A の ticket/LRU・停止・解放の回帰も含める場合は `test(/sana_colorize/)` を追加する。
既存の shared fixture に新しい状態の初期値を足したため、追加では `test(/d3_2_|d3_4_|prepared_edit|final_ai|paged_prefetch|material_demand_revision|source_texture_sharing|colorize_|mangajanai|initial_placement|resident_source|compare_original|depth_background|final_effect_current_request|epub_manager_commit_failure|typed_preflight|top_bar_ai_label|editing_display|fs_ai_status|specified_scale_ai|post_ai_reuses|cancelled_before_run|stage_b_maximum|index_entries_are_unique|executor_matches/)` が対象となる。
最終的な共有 runner の必須 gate の実施範囲は設計担当が管理する。

### B2・段 C に残すもの

B2 は §6.4 の旧カラー保持、`last_drawn` の描画時の記録・フェード・Native 出力の資源所有、代役とパノラマの画素同一性、画素出力・注釈の下地・3D 写真の着色待ち、UI スナップショットの fixture と画像の更新。
段 C は書き出しでの Blocking 利用・Checking の確定待ち・件数表示・指紋、リモート barrier の待ち件数、公開文書の更新。リモートの値保持と `Skipped(Remote)` は指示どおり B1 に含めた。

### B2 実装の追記 (2026-12-08)

`d21569202` の差分を確認してから、画素出力・注釈・深度の終端待ち、既存 2 種の旧カラー保持、通常描画のフェード、代役とパノラマの画素同一性を実装した。
表示・入力ロード抑止・D3 の完成条件は維持し、画素消費用の exact helper を分けた。パノラマは表示用の完成素材を使い、アップロード元の画素の Arc も照合する。
保持の単一述語は `src/app/sana_colorize/materials.rs` に置き、選択・上書き保護・完成時の解放で共用する。連結読みの fit 用素材選択も同じ選択へ寄せた。
フェードは `src/app/sana_colorize/fade.rs` の entry 所有とし、実描画で記録した条件を `last_paint` に持つ。素材の識別は条件比較から除き、Native 出力の識別は所有の移転だけに使う。
通常の単ページ・見開き・連結読みの画像直後、crop/UI 装飾の前だけに共通の描画 hook を置いた。viewport・detached の所有経路と bundle の入れ替え一覧は変更していない。
新規テストは 30 件で、すべて名前に `ai_colorize` を含む。時刻は引数の差し替え、仕上げは偽 ticket と既存 channel で同期し、sleep は使わない。
既存 fixture の追加項目を除く追加 filter は `test(/composite_pixels_revision|depth_|prepared_edit|continuous_colorize|colorize_holdover|page_turn|retained_texture_with_reused_index|navigator_holdover|resident_source|panorama_offscreen|raw_info_readoption|viewer_context_bundle_owns_continuous|parked_snapshot|ai_size_limit_change/)`。
スナップショット fixture は `ai_colorize_panel_light`・`ai_colorize_panel_dark`・`ai_colorize_unavailable_dark`・`ai_colorize_download_small_light`・`ai_colorize_preferences_dark` の 5 枚。取得画面は 1093×614 の fixture と小画面 100%/200% の操作行回帰を足した。
PNG は生成・更新していない。共有 runner で生成・目視・通常比較を行う。B2 のビルド・テスト・製品/GPU の実行も実装担当では未実施。段 C の範囲は上記のまま残す。

### 新規テスト・変更した既存テスト・変更ファイル

以下は B1 のソース差分から列挙した。既存テストは名前を変更せず、新項目の fixture 初期値を補ったものを含む。共通 fixture だけを変更したファイルは変更ファイル一覧に含める。

#### New tests (41)

- `src/adjustment_parameter_edit.rs`: `ai_colorize_parameter_edit_merges_each_tag_and_preserves_lut_choices`
- `src/ai/sana_colorize/service_tests.rs`: `ai_colorize_executor_disk_hit_applies_without_starting_inference`
- `src/ai/sana_colorize/service_tests.rs`: `ai_colorize_executor_memory_hit_and_immediate_failed_submit_are_terminal`
- `src/ai/sana_colorize/service_tests.rs`: `ai_colorize_executor_waiting_owns_the_shared_pre_tail_base`
- `src/ai/sana_colorize/service_tests.rs`: `ai_colorize_terminal_timestamp_is_published_once_with_state`
- `src/app/prepared_edit.rs`: `ai_colorize_completed_edit_input_preserves_pending_snapshot_without_resubmission`
- `src/app/sana_colorize/metrics_tests.rs`: `ai_colorize_admission_has_one_derivation_and_preserves_process_lifetime_stops`
- `src/app/sana_colorize/metrics_tests.rs`: `ai_colorize_observation_preserves_parked_sibling_ticket_pixels_and_cache`
- `src/app/sana_colorize/metrics_tests.rs`: `ai_colorize_perf_completion_uses_ticket_publication_and_keeps_deferral_reasons`
- `src/app/sana_colorize/metrics_tests.rs`: `ai_colorize_wanted_keeps_other_at_rest_fullscreen_after_one_viewer_closes`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_admission_revision_prevents_high_low_high_old_key_reuse`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_changed_base_rejects_old_ready_without_gpu_publication`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_display_finish_bypasses_full_speculative_cpu_and_vram_budgets`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_failed_ticket_is_terminal_without_gpu_registration`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_incomplete_base_never_starts_finishing`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_method_changes_final_ai_input_key_even_when_colorize_is_off`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_method_switch_rejects_inputless_resident_ai_and_uses_edit_route`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_method_switch_rejects_inputless_retained_pdf_final_ai`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_prefetch_finish_promotes_before_complete_cache_early_return`
- `src/app/sana_colorize/tests.rs`: `ai_colorize_waiting_ready_starts_one_finish_and_adopts_applied_once`
- `src/colorize.rs`: `ai_colorize_sanitize_and_palette_selection_preserve_independent_values`
- `src/colorize.rs`: `ai_colorize_serde_defaults_and_unknown_method_preserve_lut_settings`
- `src/final_composite.rs`: `ai_colorize_blocking_caller_cancel_returns_cancelled`
- `src/final_composite.rs`: `ai_colorize_finish_stage_matches_shared_finish_and_tail`
- `src/final_composite.rs`: `ai_colorize_unconnected_or_skipped_stage_never_applies_lut`
- `src/final_composite.rs`: `ai_colorize_worker_input_is_resolved_only_from_edit_boundary`
- `src/pipeline_debug.rs`: `ai_colorize_debug_recomposition_does_not_apply_lut_for_ai_method`
- `src/previous_run_diagnostics.rs`: `ai_colorize_diagnostic_model_has_its_own_label_and_stage`
- `src/previous_run_diagnostics/checkpoint.rs`: `ai_colorize_job_is_independent_and_reports_inference_lifecycle`
- `src/previous_run_diagnostics/checkpoint.rs`: `ai_colorize_metadata_reads_older_records_without_inference_model`
- `src/remote_ipc/container.rs`: `ai_colorize_remote_composite_skips_ai_without_using_saved_lut`
- `src/remote_ipc/mod.rs`: `ai_colorize_remote_overlay_preserves_saved_method_mix_and_tags`
- `src/ui_dialogs/about.rs`: `ai_colorize_about_credits_show_license_and_notice_location`
- `src/ui_dialogs/sana_colorize_addon.rs`: `ai_colorize_setup_close_cancels_only_index_request`
- `src/ui_dialogs/sana_colorize_addon.rs`: `ai_colorize_setup_completion_does_not_select_method`
- `src/ui_dialogs/sana_colorize_addon.rs`: `ai_colorize_setup_request_opens_without_mutating_saved_colorize`
- `src/ui_dialogs/sana_colorize_addon.rs`: `ai_colorize_setup_running_and_terminal_phases_are_nonmodal`
- `src/ui_sana_colorize.rs`: `ai_colorize_gpu_unavailable_disables_selection_and_preserves_values`
- `src/ui_sana_colorize.rs`: `ai_colorize_method_missing_requests_setup_without_writing_params`
- `src/ui_sana_colorize.rs`: `ai_colorize_method_ready_changes_only_method`
- `src/ui_sana_colorize.rs`: `ai_colorize_method_widget_requests_setup_and_keeps_saved_values`

#### Updated existing tests (51)

- `src/app/depth_progress.rs`: `final_effect_current_request_terminates_on_cancel_or_receiver_completion`
- `src/app/depth_view_tests.rs`: `depth_background_cycle_actual_viewer_updates_underlay_and_retires_replaced_material`
- `src/app/diagnostic_checkpoint.rs`: `cancelled_before_run_is_result_waiting_while_receiver_is_held`
- `src/app/diagnostic_checkpoint.rs`: `post_ai_reuses_only_exact_cached_metadata_and_cache_does_not_keep_activity`
- `src/app/final_ai_status_tests.rs`: `final_ai_status_denoise_only_result_records_input_range_through_final_effect`
- `src/app/final_ai_status_tests.rs`: `manga_size_limit_panorama_waits_for_resolution_and_keeps_denoise_stop`
- `src/app/final_ai_status_tests.rs`: `manga_size_limit_worker_rejection_is_ready_live_retained_and_stops_prefetch`
- `src/app/final_ai_status_tests.rs`: `mangajanai_live_and_prefetch_jobs_resolve_after_the_same_color_adjustment`
- `src/app/final_prepare/tests.rs`: `d3_2_cpu_only_inputs_skip_missing_edit_materialization_and_reuse_completed_ai`
- `src/app/final_prepare/tests.rs`: `d3_2_worker_pixels_match_actual_synchronous_final_and_display_takeover_never_uploads_edit`
- `src/app/final_prepare/tests/lifecycle_tests.rs`: `d3_2_legacy_colorize_and_lut_computing_channel_survives_real_park`
- `src/app/final_prepare_budget/tests.rs`: `d3_4_incomplete_legacy_display_keeps_the_ordinary_quality_producer_path`
- `src/app/final_prepare_budget/tests.rs`: `d3_4_legacy_computing_display_promotes_original_receiver_without_blocking`
- `src/app/material_demand_revision_tests.rs`: `material_demand_revision_cached_ai_supplies_effect_without_edit_hydration`
- `src/app/material_demand_revision_tests.rs`: `material_demand_revision_existing_ai_outcomes_do_not_hydrate_input`
- `src/app/original_material_tests.rs`: `original_material_orphan_ai_carries_capture_dimensions_without_current_index_inference`
- `src/app/paged_prefetch_tests.rs`: `paged_prefetch_reconcile_warm_and_poll_preserve_sibling_cache_and_channels`
- `src/app/prepared_edit/rejection/tests.rs`: `typed_preflight_reports_the_first_broken_proof_and_bool_uses_the_same_result`
- `src/app/prepared_edit/tests.rs`: `completed_erase_pixels_are_the_input_and_after_ai_does_not_reapply_adjustment`
- `src/app/tests.rs`: `apply_ai_size_limit_change_invalidates_ai_caches`
- `src/app/tests.rs`: `colorize_holdover_survives_explicit_incomplete_final_invalidation`
- `src/app/tests.rs`: `colorize_prefetch_builds_complete_neighbor_composite_without_preview_upload`
- `src/app/tests.rs`: `continuous_colorize_page_transition_bridges_raw_incomplete_and_complete_states`
- `src/app/tests.rs`: `deferring_page_turn_work_cancels_producers_but_preserves_resident_results`
- `src/app/tests.rs`: `final_ai_ready_keeps_incomplete_colorized_composite_until_atomic_replacement`
- `src/app/tests.rs`: `final_ai_results_deferred_until_detached_context_is_mounted`
- `src/app/tests.rs`: `materialized_page_turn_polls_target_final_effect_but_leaves_prefetch_result`
- `src/app/tests.rs`: `monochrome_only_page_turn_reuses_the_rendition_classification_for_final`
- `src/app/tests.rs`: `orphan_ready_with_reused_key_does_not_remove_new_live_pending`
- `src/app/tests.rs`: `poll_final_ai_drains_shared_channel_and_skips_unknown_keys`
- `src/app/tests.rs`: `poll_final_ai_stores_orphan_ready_only_in_retained_cache`
- `src/app/tests.rs`: `smart_sharpen_skips_when_composite_uses_upscaled_ai_result`
- `src/app/tests.rs`: `source_texture_sharing_final_effects_keep_separate_allocations`
- `src/app/tests.rs`: `stale_orphan_final_ai_result_does_not_repopulate_retained_cache`
- `src/app/tests.rs`: `start_final_effect_worker_returns_only_an_existing_same_key_texture`
- `src/app/viewer_context_registry.rs`: `ai_size_limit_change_cancels_only_final_work_and_preserves_context_state`
- `src/cache_maintenance.rs`: `epub_manager_commit_failure_invalidates_fixed_generation`
- `src/final_composite.rs`: `executor_matches_the_pre_move_stage_order_pixel_for_pixel`
- `src/previous_run_diagnostics.rs`: `stage_b_maximum_numeric_record_and_copy_body_remain_bounded`
- `src/ui_dialogs/mangajanai_addon/tests.rs`: `mangajanai_pending_top_bar_label_tracks_installation_without_changing_selection`
- `src/ui_dialogs/preferences/search_index.rs`: `index_entries_are_unique_valid_and_placed_in_pages`
- `src/ui_fullscreen.rs`: `editing_display_does_not_report_ready_ai_as_processing_or_applied`
- `src/ui_fullscreen.rs`: `fs_ai_status_old_same_idx_cache_does_not_show_complete`
- `src/ui_fullscreen.rs`: `mangajanai_pending_status_labels_match_top_bar_when_only_one_stage_is_in_range`
- `src/ui_fullscreen.rs`: `mangajanai_pending_status_labels_use_effective_params_and_omit_empty_names`
- `src/ui_fullscreen.rs`: `specified_scale_ai_completion_preserves_shared_pre_ai_originals`
- `src/ui_fullscreen.rs`: `top_bar_ai_label_only_names_the_admitted_and_recorded_stages`
- `src/ui_fullscreen/compare_original_tests.rs`: `compare_original_hud_uses_the_drawn_variant_while_preparing_ready_and_released`
- `src/ui_fullscreen/initial_placement/tests.rs`: `initial_placement_r4_incomplete_final_retains_until_actual_completed_ai_material`
- `src/ui_fullscreen/page_turn.rs`: `resident_source_keeps_selected_producer_basis_when_thumbnail_and_final_share_an_allocation`
- `src/ui_fullscreen/page_turn/resident_placement_tests.rs`: `initial_placement_offered_incomplete_final_retains_until_completed_material_is_painted`

#### Changed files (57)

- `docs/ai-colorize-1020-plan.md`
- `installer/readme.txt`
- `installer/readme_portable.txt`
- `src/adjustment_parameter_edit.rs`
- `src/ai/sana_colorize/service.rs`
- `src/ai/sana_colorize/service_tests.rs`
- `src/app.rs`
- `src/app/ai_terminal_service.rs`
- `src/app/depth_dialog.rs`
- `src/app/depth_progress.rs`
- `src/app/depth_view_tests.rs`
- `src/app/diagnostic_checkpoint.rs`
- `src/app/final_ai_status_tests.rs`
- `src/app/final_prepare.rs`
- `src/app/final_prepare/resident_edited_tests.rs`
- `src/app/final_prepare/tests.rs`
- `src/app/final_prepare/tests/lifecycle_tests.rs`
- `src/app/final_prepare_budget/tests.rs`
- `src/app/final_prepare_tests.rs`
- `src/app/material_demand_revision_tests.rs`
- `src/app/original_material_tests.rs`
- `src/app/paged_prefetch_tests.rs`
- `src/app/prepared_edit.rs`
- `src/app/prepared_edit/rejection/tests.rs`
- `src/app/prepared_edit/review_pixel_tests.rs`
- `src/app/prepared_edit/tests.rs`
- `src/app/raw_page_store.rs`
- `src/app/sana_colorize.rs`
- `src/app/sana_colorize/metrics_tests.rs`
- `src/app/sana_colorize/tests.rs`
- `src/app/tests.rs`
- `src/app/viewer_context_registry.rs`
- `src/cache_maintenance.rs`
- `src/colorize.rs`
- `src/final_composite.rs`
- `src/lib.rs`
- `src/pipeline_debug.rs`
- `src/previous_run_diagnostics.rs`
- `src/previous_run_diagnostics/checkpoint.rs`
- `src/remote_ipc/container.rs`
- `src/remote_ipc/mod.rs`
- `src/sana_colorize_addon.rs`
- `src/ui_adjustment_panel.rs`
- `src/ui_dialogs/about.rs`
- `src/ui_dialogs/mangajanai_addon/tests.rs`
- `src/ui_dialogs/mod.rs`
- `src/ui_dialogs/preferences.rs`
- `src/ui_dialogs/preferences/pages.rs`
- `src/ui_dialogs/preferences/search_index.rs`
- `src/ui_dialogs/sana_colorize_addon.rs`
- `src/ui_fullscreen.rs`
- `src/ui_fullscreen/compare_original_tests.rs`
- `src/ui_fullscreen/display_basis_tests.rs`
- `src/ui_fullscreen/initial_placement/tests.rs`
- `src/ui_fullscreen/page_turn.rs`
- `src/ui_fullscreen/page_turn/resident_placement_tests.rs`
- `src/ui_sana_colorize.rs`

## 15. 段 D: 試用のフィードバック (2026-12-08、利用者決定)

v6 試用版 (`v6-trial` 5c3eb27d6) を使った利用者の指摘から、次の 4 点を入れる (利用者の言葉「合わせて進めて」)。観測者は利用者。

### 15.1 カラー化しなかった理由を補正パネルに出す

- 観測 (利用者): スキャンした本で、着色されるページとされないページが交互になった。許容量を上げると色が付いた。
- 原因 (設計担当がページを描画して同じ計算で確かめた、mIV 本体ではなく PyMuPDF で同じ表示寸法に描画): 奇数ページの色味の p95 が
  12.15〜12.96、偶数ページが 9.6〜10.6。既定の許容量 12 をはさんで分かれ、奇数ページが「カラー画像」扱いでカラー化の対象外になっていた。
  判定は LUT と AI で共通で、リリース済みの挙動。
- 入れるもの: 「モノクロ系画像だけに適用」が ON のとき、補正パネルの対象ページについて
  - 許容量のスライダーの下に「このページの色味: N」(N は p95 を切り上げた整数。許容量と同じ目盛り。N 以上の許容量なら対象になる)。
  - 対象外のときは続けて「(許容量を超えるため、カラー画像として扱い、カラー化していません)」を出す。対象なら値だけ。
  - 値がまだ無い (判定前・読み込み中) ときも「このページの色味: 未判定」を出す。同じページの再合成中は直前の値を出し続ける。見開きは補正パネルで選んでいる側のページ。
- 値の持ち主を 1 つにする: そのページを実際に判定した値を使う。今の値は 2 経路ある
  (色調補正なしのときの `colorize_mono_summary_cache` (`app.rs` の `known_monochrome_only_applicability`) と、色調補正ありのときの
  final composite 内の `final_composite_colorize_applies` → `colorize::should_apply`)。判定した経路が使った p95 を final composite の結果と
  cache の entry に載せ、パネルは表示中の key に一致する entry から読む。パネルで p95 を計算し直さない (UI スレッドで画素を走査しない)。
- 表示だけを足し、判定・既定値・保存データは変えない (リリース済みの LUT の挙動は不変)。

- 2026-12-21 の利用者報告: AI 着色の混ぜ具合をドラッグすると、この行の出入りで下のスライダーが上下する。
  コード読みでは、混ぜ具合も final composite の key に含まれるため、再合成中は現在 key の判定が無い。
  p95 自体は補正・スマートシャープ後、カラー化前の画素で求めるので混ぜ具合には依存しない (実行確認は未実施)。
- 表示用に最後の p95 とページ識別 (`item_id`・`items_generation`・`idx` だけ) を egui temp に viewport ごと 1 件保持する。
  同ページの補正中は直前値、別ページや未判定では「未判定」。App の状態や viewer context の入れ替え表を増やさず、永続化もしない。
  現在 key の判定があればその値をそのまま使い、保持値の場合だけページの実効の許容量で `applies` を比較し直す。
  表示値はパネル描画前の呼び出し側で確定し、標準などの編集用 params やスライダー編集フラグは使わない。
  許容量変更の 1 フレームの表示遅れは許容する。画素走査・合成・判定・保存経路は変更しない。
  チェックが入って見えている間は OFF でも行を残し、既存の無効化表示に従う。
- 2026-12-22 の独立レビュー (Astra・agy) を受け、案 B (対象外の説明だけ出し入れ) から案 A (説明の高さを常に確保) に変更。
  未判定でドラッグ中に最初の対象外判定が届く場合と、同ページでも暫定合成・AI アップスケール後・PDF 再描画・
  サムネイル判定の引き継ぎで p95 が境目を越える場合に、B では下のスライダーが動くため。
  `weak` + wrap の同じ説明ラベルを常にレイアウトし、対象外でない間は非表示にする (`Ui::add_visible`)。
  固定 px は使わず、現在の幅とフォントで求めた高さ (折り返し・行間込み) を予約する。説明の文言は維持する。
- テスト: 純粋 resolver、ページ識別、OFF、複数幅の説明領域、連続数値入力、押下直後から毎フレームのドラッグと途中の判定投入、
  未判定→対象/対象外・対象→保持値→再判定の遷移、許容量切替時の方式・入力欄・スライダーの縦位置を実パネルで確認する。
  「標準」を保持していても個別設定がある場合は `effective_adjust_scope_selection` が表示を Page にする既存仕様なので、
  その条件下で標準とページの許容量を異ならせた回帰を追加した。正本はページの実効値のまま。
- 既存 snapshot 6 枚は高さの予約と「未判定」により更新が必要。新規 `colorize_mono_status_rejected_dark_narrow` は
  `LEFT_PANEL_WIDTH` 292 − 左右余白各10 − スクロールバー予約14 = 本文258 の暗色で説明を確認する。

### 15.2 AI 着色の先読みの進み具合

- 観測 (利用者): AI アップスケールのような進み具合の表示が無い。ログ (試用版 `data\logs\mimageviewer.log`) では、1 枚の着色は約 1 秒、
  モデルの準備 (5 グラフのセッション作成) は毎回約 5 秒で、全画面に入り直すたびに起きていた (この試用で 8 回)。
- 入れるもの:
  - 全画面左下の AI 状態に、アップスケールと同じ形の先読み表示 (点と件数、`FsPrefetchIndicator`) を AI 着色にも出す。対象ページは AI 着色の
    先読みが実際に仕事をする範囲と同じにする。**訂正 (段 D の独立レビュー P2、2026-12-08)**: 着色の先読みは `prefetch_final_effects` の
    `ai_prefetch_targets` (AI 先読みの枚数 `ai_upscale_prefetch_forward` / `_back`) が対象で、最初に書いた `prefetch_forward` / `_back` は誤り。
    対象の決め方は 1 つの関数 (位置付きの計画) にまとめ、実際の先読み・アップスケールの表示・AI 着色の表示が同じものを使う。状態表示は 1 回の描画で
    計画を 1 回だけ作り、2 つの表示で共有する (今のアップスケール表示の一覧走査を増やさない)。
    保持済み PDF の復元も、着色の段が `Run` なら AI 計画の対象だけに限定する。LUT・無効・`NotApplicable` / `Skipped` は従来の画像先読み範囲で復元する。
    AI 推論の範囲を AI 先読みの枚数へ統一して状態の組み合わせを減らし、表示と実処理を一致させる。範囲外の保持結果は AI 範囲へ入ってから同じ経路で復元する。
    状態: 色の仕上げまで済んだ (または AI 着色の対象外と確定した) = 取得済み、Pending = 取得中、Failed は終端なので点にも件数にも入れない、それ以外 = 未取得。
    **訂正 (§1.1057、2026-12-12)**: 失敗は同じ起動の中では再試行されないのに未取得として残り、先読みの行が消えなくなっていた (観測はサブ PC2 担当の r6)。
    失敗を取得済みとして数えると件数が実際と違うため、点と件数の両方から外す。v6.2 で再試行を入れるときは、点の表し方を決め直す。
    アップスケールの表示とは別の行にし、行頭で AI 着色と分かるようにする。現在ページが待ち中・全部済み・AI 着色を使わないときは出さない
    (既存の `build_fs_prefetch_indicator` の規則と同じ)。表示/非表示は既存の「先読み状況を表示」設定 (`fullscreen_prefetch_status_visible`) に従う。
  - モデルの準備中は「AI 着色中」ではなく「AI 着色の準備中」と出す。サービスが「セッション作成中」を公開し、作成の開始と終了で
    実行中の要求の waker を起こす (既存の終端通知と同じ経路。追加の定期 repaint は使わない)。
  - 1 枚ごとの step の進捗バーは付けない (約 1 秒で終わり、点の表示で足りる)。
- 全画面を出るとセッションを解放する設計 (§4.4) は変えない。保持するかは GPU メモリとの引き換えで、別に利用者と相談する。

### 15.3 混ぜ具合の上限を 200% に

- 観測 (利用者): 100% でも薄めの重ね塗りの印象。彩度「鮮やか」でも控えめ。既定は 100% のまま、強調できるようにしたい。
- 入れるもの: 混ぜ具合の範囲を 0〜200%、既定 100% のまま。`ColorizeParams::sanitize` の上限、スライダー、`compose` の上限を 200 に。
  式は同じ (`out = Y + scale × m × d`、色域に収まる最大の `scale ≤ 1` で縮める)。200% で色域を超える分は今と同じく彩度を縮めて収める
  (チャンネルごとに切らない)。結果の鍵には混ぜ具合が入るので鍵の変更はいらない。
- AI 着色は未リリースなので、値の範囲を広げても移行はいらない (保存済みの 0〜100 はそのまま有効)。
- 公開文書の「0〜100%」を「0〜200%」に直す。

### 15.4 モノクロ判定の見直し (相談のみ、この段では実装しない)

- 15.1 の表示で原因は分かるようになるが、交互に分かれること自体は残る。案: (a) 既定の許容量を上げる、(b) 本 (フォルダ・アーカイブ) ごとに
  判定してページで分かれないようにする。どちらもリリース済みの LUT の挙動を変えるので、利用者に相談してから決める。
- **決定 (2026-12-08 利用者)**: 今の既定のまま (許容量の既定 12、ページごとの判定) とする。15.1 の数値表示で原因が分かり、
  許容量を上げれば着色できるため。(a)・(b) は実装しない。

段 D の先読み表示の修正: `ai_prefetch_plan` が AI 先読みの枚数・paged の位置・RAW の demand による絞り込みを一度に導出する。
実処理はその計画の idx を取り出し、状態表示は描画ごとに計画を 1 回だけ作ってアップスケールと着色の両行へ渡す。表示側に別の一覧走査は置かない。

### 15.5 モデルの保持: 着色が 1 分無ければ解放 (2026-12-08 利用者決定)

- 経緯: 今は全画面を出ると (書き出しの lease が無ければ) すぐにセッションを解放する。本を次々に開く使い方では、全画面に入るたびに
  再読み込み (試用の perf ログで約 5 秒) が掛かる。利用者の提案「1 分程度アイドルになったら解放」を採る。
- 規則は 1 つ (2026-12-10 更新): **最後の推論終了または着色有効・Ready の表示単位の変化から 1 分間、新しい依頼が無く、書き出しの lease も無ければ解放する**。
  全画面の中でも外でも同じ。読み込みは今どおり最初の依頼で行う (事前読み込みはしない)。
- 状態を減らす: 時計は service の worker だけが持つ。App から「全画面が開いているか」を渡す `sessions_wanted` と、
  その着色用の導出・通知・停めた全画面の専用判定は削除する。`projected_viewer_session_open_for` 自体は他用途のため残す。
  解放の判断は worker の 1 か所 (最後の推論終了・表示活動の時刻 + lease 数 + admission)。
- admission の変化 (パックの変更・Closed) による即時解放は今のまま。Suspended の扱いも変えない。
  書き出し中は lease で保持するが、起点は最後の推論終了または表示活動で、lease 返却では数え直さない。既に 1 分経過していれば返却時に解放する。
- 1 分は固定の定数で、設定は作らない (挙動を設定と時刻だけで決める)。テストでは service の構築時に短い値を渡せるようにする。
- 待ち方: worker は依頼が無いとき、読み込み済みなら「解放の期限まで」の `wait_timeout` で待ち、期限で起きて解放する。
  ポーリングの間隔を増やさない (期限まで 1 回の待ち)。依頼・lease・admission の変化は今どおり Condvar で起こす。
- まれな失敗は既定の割り切り (ログ + 通知)。
- **2026-12-10 利用者決定「ページ操作で延長」**: キャッシュ済みページだけを読み進めてもモデルが解放され、次の未処理ページでロード 5.4〜5.7 秒を待つ試用結果を受けて更新した。
  表示単位の世代が進んだときだけ App から軽い通知を送り、worker が既存の時計を進める (§4.4)。毎フレーム・書き出し・キャッシュ lookup 自体では延長しない。
  セッション情報と時刻付き通知はキュー mutex 内、時計の書き手は worker のまま。通知だけでロードせず、未ロード・受付停止中は無視し、どの context の表示変化も同じ共有セッションを延長する。
  回帰は `idle_tests.rs` と `app/sana_colorize/tests/priority_tests.rs` に追加。既存の短い期限の注入と channel による同期を使い、本番の 60 秒待ち・sleep・GPU を使わない。

---

### 15.6 1 ページ数秒かかる件: 推論の形をそろえる・表示を離れたページの優先度を下げる (2026-12-08、利用者決定「調べて直す」)

**観測 (試用の perf ログ `perf_events.jsonl`、利用者の操作)**: 見開きで 3→13 ページまで素早く送り、15 へ進んだ。
推論は高さ 768 のページ (9・10・11・13) が約 0.95 秒、高さ 736 のページ (12・14・15・16) が約 3.7 秒。
15・16 の見開きは表示まで 10.5 秒待った (内訳: 先に始まっていた 12 の推論の残り、16、15)。
12 は素早く通り過ぎたときに一瞬表示したページで、表示を離れた後も Display の優先度のまま残り、次の見開きより先に選ばれた。

**原因 1 (開発側の計測、`colorize-2026-12/ort-trial` の `--then`、試用と同じパック、RTX 4090)**:
動的な形の DirectML セッションは、**最初に推論した形だけが速く、ほかの形は毎回約 4 倍遅い**。
768 で始めると 768 は約 1.1 秒・736 は約 4.1 秒・768 に戻すと約 1.1 秒。736 で始めると逆に 768 が約 4.1 秒。
最適化段階 (Level2) でも、`ep.dml.disable_graph_fusion=1` でも変わらない (推測: DirectML の演算子が最初の形の分だけ作り置かれ、
ほかの形では呼ぶたびに作り直される)。段 E でセッションを本をまたいで保持するので、最初のページの形が以後ずっと効く。

**直し方 1: 推論の形をそろえる (決定論的、ページごとに決まる)**
- `model_dimensions` (上流の Python と同じ、変えない) の結果が、縦長で短辺 512・長辺 704〜832 なら **512×768**、
  横長で同じ範囲なら **768×512** にそろえる (`inference_dimensions`)。それ以外 (正方形に近い、縦に長い等) は今のまま。
  伸び縮みは最大約 9%。AI の結果は色の成分だけを元の大きさへ双一次補間で戻して元の明るさに合わせる (§compose) ので、
  線画はゆがまない。入力の digest は伸ばした後の画素から作るので、同じページは常に同じ鍵になる。
- **セッション読み込みの直後に 512×768 で 5 つのグラフを一度ずつ流す** (ゼロ入力の慣らし)。最初のページが横長でも、
  速い形が縦の 512×768 に固定される。慣らしの時間は `session_load` に含めて記録する。慣らしの失敗は読み込みの失敗と同じ扱い。
- 横長 (追加の計測、同じ条件): 512×768 で慣らしたセッションで 768×512 は約 1.5〜1.8 秒 (縦の 512×768 は約 1.0〜1.1 秒)。
  縦横を入れ替えただけでトークン数 (16×24 = 384) が同じ形は大きく遅くならない。遅いのはトークン数が変わる形 (736 は 368、704 は 352)
  と見られる (推測)。縦長の本の途中にある結合済みの見開きページは、この 768×512 に入る。
- 上流の大きさの決め方: 512px で学習し、推論は「短辺 512・長辺は縦横比のまま 32 の倍数・1536 以下」(上流 README のコード)。
  決まった推奨の形は無い。作者の速さの計測は 512×640〜512×768。そろえる範囲 (伸び縮み最大約 9%) はこの決め方からの小さなずれ。
  詰め物 (余白を足す) ではなく伸ばすのは、ページの絵を学習時と同じ密度で全部モデルに見せ、余白の色付けを考えずに済むため。
- 割り切り: そろえない形 (正方形に近い・縦に長い等) は約 4 秒のまま。複数のセッションを持つと VRAM が倍になり、
  形が変わるたびに読み直すと 5 秒かかるので採らない。
- 未リリースの機能なので、鍵が変わった古いディスクキャッシュの移行はしない (使われずに残る分は LRU で消える)。

**直し方 2: 表示を離れたページの優先度を下げる** (設計レビュー REVISE を受けて改訂、2026-12-08)
- 優先度は依頼 (request) ではなく **購読ごとの優先度の持ち主** (`Arc` の共有値、Display / Background) が持つ。
  持ち主は **最終合成の job を作る時点** (`final_effect_pending` に入る時点) で作り、計画の `AiColorizeWait`・worker の submit・
  ticket の購読・未採用の結果・最終合成の entry まで同じものを引き継ぐ。entry ができる前 (worker が遅れている間) の依頼も
  同じ持ち主で下げられる (レビュー P2: entry だけを走査すると、採用前に古い Display 指定で submit される依頼を取りこぼす)。
- サービスは **次の依頼を選ぶ時点で**、各依頼の生きている購読の持ち主を読み、どれかが Display なら Display とみなす。
  持ち主は App から「表示単位の世代 + 単位内の読む順の順位」を受け取る。
  context ごとの一つの持ち主が、items 世代と完成した表示ページの並びを照合し、変わるとプロセス全体の連番から新しい世代を取る。
  新世代では Display のまま残るページも含む単位全体へ配り直し、同世代では値を変えない。新規 job は確定済みの値だけを読む。
  依頼ごとの生きた Display 購読の最優先値を比較し、新世代を先、同世代では小さい順位を先に取り、
  同値なら投入順、Display が無ければ Background を投入順に選ぶ。service は idx を順序の判断に使わない。
  旧表示ページの降格前に新表示ページが submit されても、新しい表示の依頼が先になる。全件同期は完成した表示計画の確定時に 1 フレーム 1 回とし、
  待ち依頼数 + 購読数の単一走査で選ぶ。promote / 降格で依頼を列の間で動かす処理はやめる
  (優先度の正本は持ち主だけ)。単位全体を同じ queue mutex 境界で更新し、worker を一度だけ起こす。最後の Display 購読が drop した依頼も、
  選ぶ時点で自然に Background になる。
- サービスは App 共通の 1 つ、表示中の状態 (`final_composite_cache`・`final_effect_pending`) は viewer context ごとなので、
  ある context が自分の持ち主を下げても、同じ鍵を別の context が Display で購読していれば Display のまま。
- mounted の context は、自分の `final_effect_pending` と `final_composite_cache` の AI 待ちの持ち主のうち、ページが今の表示単位
  (`ai_colorize_display_unit_pages`) に無いものを Background に、あるものを Display にする (表示単位が変わったとき、
  および持ち主ができたとき)。`pending.origin.promote()` は final effect の分類の変更で、Sana の購読の優先度とは別に扱う。
  `display_requested_at` (`display_wait` の計測) は依頼全体の優先度と分けて、context ごとの表示区間として今のまま持つ。
  ページ送りの表示単位は描画の既存 owner の構成を読み取りだけで参照し、演出用の先読み snapshot には依存しない。
  単ページ・見開きとも描画と同じ構成、連結読みは可視ページ + current とし、優先度・計測・利用不可の通知・フェードの所属判定で共有する。
  仕上げの LegacyDisplay 対象はページ送りではこの表示単位、連結読みでは current のみとする。
  連結読みの current 以外の可視帯・準備帯は §6.3 の従来の admission と Legacy pending 中の停止を維持する。
- 状態の組み合わせを減らす検討: 走っている推論の中断と再開 (preemption) は採らない。表示が待つのは走っている 1 件の残りで、
  そろえた形のページなら約 1 秒、横長の 768×512 なら約 1.5〜1.8 秒、そろえない形なら約 4 秒になり得る (レビュー P3)。
  中断後の作り直しや再投入の状態を足すほどの得はないと判断する。先読みの順番の並べ直しも足さない
  (下がった依頼は Display の依頼の後に回るので、通り過ぎたページが次の見開きより先に選ばれることはなくなる)。
- まれな失敗は既定の割り切り (ログ + 通知)。

**実装記録 (段 H、ビルド・テストは設計担当の runner へ引き継ぎ)**:
- `input.rs` の `inference_dimensions` は上流準拠の `model_dimensions` の後だけに適用する。`session.rs` の共通 load は
  画素寸法 512×768 / 潜在寸法 16×24 / 384 tokens を区別したゼロ入力で 5 グラフを各 1 回慣らす。
  idle 解放後も同じ経路を通り、失敗は load 失敗としてセッションを破棄する。`session_load` は慣らしを含む load 全体を測る。
- `service.rs` は購読ごとの `SubscriptionPriority` と生きた `Weak<TicketSlot>` を読み、選択境界の単一走査で Display の新世代・同世代の読む順を優先する。同値・Background は FIFO。
  clone / snapshot は同じ持ち主を引き継ぎ、相乗りの別 submit は別の持ち主を持つ。列の移動と `ticket.promote()` は撤去した。
- `app/sana_colorize.rs`・`final_composite.rs` と 3 つの起動経路 (`app.rs` / `app/final_prepare.rs` / `app/prepared_edit.rs`) は
  job の pending、計画、未採用の結果、entry へ同じ持ち主を渡す。Completed 入力も既存 ticket の持ち主を使う。
  全件同期は、各描画フレームの単ページ・見開き・連結読みの完成した表示計画から共通の確定処理で 1 回だけ行う。
  自分の pending P 件と cache C 件だけを走査し、個別ページの再利用では優先度を変更しない。job 作成は確定値で未bind owner を初期化する。
  1 回の費用は O((P+C)×表示 unit のページ数)、画素・params hash・他 context・サービス全体の走査は無い。
  `ai_colorize/priority_reconcile` に P・C・変更数・ms を記録する (変更あり、または 2ms 以上のとき)。実測は未実施。
- 回帰は input / session / service / idle と `app/sana_colorize/tests/priority_tests.rs` に追加し、FIFO・相乗り・購読消滅・
  worker 遅延中の降格・owner 同一性・兄弟 context 不変・表示時計の再開始を検査する。既存 fixture は新しい pending の項目だけ補った。
  関連する LIFO の記述と `async-architecture.md`、公開マニュアルの大きさ・準備・待ち順の説明を更新した。
  detached の述語・viewport・mount / park の製品経路は変更していない。追加の設計判断が必要な矛盾は見つからなかった。
- 修正記録: Completed 入力の job は計画の Run を bind する前に既存 snapshot の ticket owner を選ぶ。
  実 producer の pending / snapshot / 未採用結果の同一性と、見開き・連結読みのフレーム単位の全件同期回数を回帰で検査する。
- 待ち順の修正: 優先度は世代と順位をまとめた `Mutex<Option<DisplayPriority>>` (None は Background) で公開し、同世代では値を変えず新世代では全ページへ配り直す。
  gate 付きの実サービスで、旧見開きが Display のままでも新しい表示が先に選ばれること、相乗りの最優先値と購読の生存を検査する。
- 表示単位の修正: `ai_colorize_display_unit_pages` は既存の `peek_spread_display_composition_for_anchor` を読み、
  演出 OFF の見開き相方も Display として扱う。既存の逆引き index と有効性の照合を使い、一覧走査や単位の再構築はしない。
  実描画の演出 ON / OFF、再構築回数ゼロ、相方の仕上げの投機予算回避を回帰で検査する。
- フェードもページ送りの所属判定を同じ helper に接続し、viewport・直前の描画・連結読みの scroll 照合は維持する。
  仕上げの分類と計測の表示集合を分け、連結読みでは可視ページが Ready でも Legacy pending が残る間は次を起動しない。
  演出なしの見開きの実描画から左右の採用・フェード、複数フレームをまたぐ連結読みの直列仕上げを回帰で検査する。
- 実装要点 (段 E): App の `sessions_wanted` と parked 全画面の専用 query・監査 allowlist を撤去し、開閉・mount / park で共有 service と ticket を変えない。
  worker 専有の時計と固定 60 秒の定数で Condvar の期限待ちを行う。推論は成功・失敗・取消の戻りで時計を更新する。2026-12-10 の更新でキャッシュ済みページを含む表示単位の変化でも延長し、キャッシュ lookup 自体や lease 返却では延長しない (§15.5)。
  ロード成功後、推論に入る前に取消された場合だけロード完了を起点にし、推論未実施のセッションも保持し続けない。旧 §4.4 ほかの wanted 規則は本節で置き換える。

見開き内の待ち順 (2026-12-09、観測: 利用者の22時台の報告): 右から左の見開きで左ページが先に着色された。
ページごとに Display 番号を配ると、後に作ったページや HashMap で後に訪れたページが先になるため、表示単位の世代と読む順の順位へ分けた。
世代の持ち主は context 所有の `FinalCompositeCache` 内の `RefCell<AiColorizeDisplayUnitPriority>` に一つだけ置き、既存の cache と一緒に移動・破棄される。
完成した表示計画の確定処理だけが世代を更新する。ページ送りは既存構成の読む順、連結読みは配置計画の `VerticalReadingPage::unit_id` (段) と段内のページ順で順位を渡す。
新世代では残る Display 購読も配り直す。診断専用の持ち主は世代を取らず、記録も順序を変えない。フェード、detached の経路、推論中の処理は変更しない。
サービスの選択は従来どおり待ち依頼 + 生きた購読の単一走査で、App の全件同期は1フレーム1回、自contextのpending/cacheだけを走査する。
表示単位の照合はページ送りで最大2ページ、連結読みは既存の可視ページ上限内の照合・段順のソートだけで、全一覧やサービス全体の追加走査はしない。
実サービスを gate した左右両方向のジョブ作成・先読みからの昇格、相乗り、世代の保持、連結読みの上からの順位と走査回数を回帰へ追加した。ビルド・実行は設計担当の runner へ引き継ぐ。

読み順の改訂 (2026-12-09、統括決定): 重なる単位 `[0] → [0,1]`・`[0,1] → [1,2]` も新しい単位全体が同世代となる。
`commit_ai_colorize_display_unit_for_pages` にだけ世代更新を置き、items 世代を識別に含め、final cache の終了で持ち主を終了する (park / mount は保持)。
描画途中の矩形や中心 y は世代・段の根拠にしない。ページ送りの構成／連結読みの段付き配置計画を確定して、各ページの描画用 lookup より前に pending/cache を一括公開する。
新規 job の owner は未bindのまま確定値で初期化し、未確定なら Background とする。個別再利用は時計・final-effect の分類だけを扱い購読を昇格しない。
一括公開は queue mutex 内で全購読へ値を渡し、部分更新の状態を worker が選ばないようにする。推論中の中断は加えない。

段内の読む順の訂正 (2026-12-10): 詳細一覧などの読む順は idx の昇順とは限らないため、`(unit_id, idx)` による整列を撤去した。
`ContinuousReadingUnitSpec::reading_ranks` に構成由来の順位を残し、許可投影・index remap を経ても各 `VerticalReadingPage::reading_rank` へ引き継ぐ。
連結読みは `(unit_id, reading_rank)` だけで並べ、保持中の current が描画集合の外でも構成の順位を使う。ページ送りの構成由来の読む順と service の値比較は維持する。
逆順 `[3,2,1,0]`・非単調順 `[2,0,3,1]` の詳細一覧を使い、RTL / LTR の見開き・連結読みの実描画と世代・順位・走査回数を検査する。既存の矩形・スクロール回帰も非単調な読む順へ改めた。

AI 先読みの単位の修正 (2026-12-09): 統括と設計担当が読んだ利用者の試用 (`14c86b619`) の perf ログでは、演出 OFF の見開き・AI 前方 3 枚で
次の次の見開きが投入されず、推論器に空き時間があった。`ai_prefetch_plan` が演出条件でページ単位の予備経路へ落ち、現在の相方が前方 1 枠を消費していた。
表示単位を数える本体を `paged_display_prefetch_targets` として分離し、見開きの AI は演出の有無に依らず同じ計画 (前方 3 枚なら 2 見開き、相方は別枠) を使う。
演出条件を満たすときは既存の `page_turn_prefetch_targets`、演出 OFF の見開きだけは新しい単位経路、それ以外は従来の予備経路とし、保持拡張も同じ条件で行う。
演出 OFF の単ページは動画を除いた静止画順 (前方優先) を維持し、cold 状態でも単位を構築しない。画像・動画の混在順と構築回数ゼロを回帰で検査する。
元画像の演出用先読みは既存の条件を維持し、見開きの保持・退去による取消には同じ AI 計画を加える。分割・リモート操作中・連結読み・単位を作れない場合は従来の予備経路を保つ。
既存の navigation / unit cache と逆引きを共用し、warm 状態の再構築・全一覧比較・位置の線形走査がゼロである回帰と、実 producer から 2 見開き先への Sana submit・保持・状態表示の一致を検査する。

AI 先読み窓の仕様根拠の確定 (2026-12-10、設計担当判断): `d8735a0f8` / `9076eca87` の演出 OFF の見開きへの適用は意図した変更である。
リリース済みの演出 ON でも、master の `ai_prefetch_targets` → `page_turn_prefetch_targets` は同じ表示単位計算だった。
現在単位の相方は前後の枚数予算を消費せず、その後は単位位置の距離順・同距離では前方優先で、単位内を読む順に追加する。
各方向のページ予算は単位を追加した後で消費するので、境界で単位全体へ切り上がる。演出 OFF の単ページは従来のページ単位の窓と順序を維持する。
- 窓は AI 着色だけでなく、リリース済みの AI アップスケール / ノイズ除去とカラー化 / Creative LUT の最終段でも共有する。
  長い本の中央の通常の 2 ページ見開きでは、既定の前方 3 / 後方 2 は、旧 5 候補から相方 1 + 前方 4 + 後方 2 = 7 候補になる。
  対象サイズ内かつ未処理の場合に増える final AI の仕事は最大 2 ページ分で、既存の「未取消の先読みは 1 ジョブずつ」の gate は維持し、同時起動数を増やさない。
- `final_ai_cache` は source keep-set 外で退去し、`extend_ai_spread_prefetch_keep_set` で同じ AI 窓を保持に加える。読み進めるほど無制限に蓄積する変更ではない。
  通常の中央では追加候補も既定の元画像窓 (前方 12 / 後方 4、保持は各 +1) 内に入る。末尾に添える表紙や元画像窓を小さくした場合は AI 窓分を保持する。
  live cache に独立した byte 上限を追加したものではなく、retained CPU cache の件数 / MiB の LRU は別層である。
  既定の通常 AI 上限は長辺・短辺とも 2048 未満、白黒漫画モデルも既定 4096×2048 未満で、4299×6071 の原寸ページは拡大対象外となる。
  演出 ON と同じなのは AI 窓の数え方であり、元画像先読みと GPU 登録 admission の条件まで同一にしたものではない。
- `src/app/tests/prefetch_201.rs` の 2 件の失敗は旧ページ単位窓の期待が残っていたものとして訂正する。
  隣接見開きの両ページと現在の相方を含む検査を維持し、表紙なし anchor 2 は `[3,4,5,0,1,6,7]`、anchor 0 は `[1,2,3,4,5]`。
  表紙あり 8 ページ fixture の anchor 3 は、末尾が単独の 7 で補助表紙の適格性がないため `[4,5,6,1,2,7]` (左右方向で同じ)。
  第 2 テストは `first_spread_anchor_keeps_partner_outside_forward_budget_and_rounds_to_whole_units` へ改名する。
  `single_page_ai_prefetch_preserves_page_counted_window_without_animation` で同じ設定の単ページは anchor 2 が `[3,1,4,0,5]`、anchor 0 が `[1,2,3]` のままと固定する。

#### perf のページ相関と空き区間 (2026-12-09)

ページの診断情報は既存の購読の優先度の持ち主にだけ付け、サービスの選択条件には使わない。
実際に job を受け付けた境界で `trace_id` を採番し、`context`・`idx`・`items_generation`・`composite_key` と最初の要求時刻を固定する。
admission に断られた試行では作らず、ticket の clone / Completed 入力 / 仕上げは同じ trace を引き継ぐ。
サービスの相乗りは request が 1 つでも trace は購読ごとに別なので、`request_id` と `submit` で複数のページへ結ぶ。
Sana の内容アドレスは `key`。直ちに終わる submit と、submit 前のキャッシュ読みには request_id が無いので 0 とし、ページは trace_id で結ぶ。
viewer の idx を持たない単独のサービス利用は request_id / key だけを出し、idx を推定しない。

| cat / kind | 境界 | 項目 (共通の t / tid / seq を除く) |
| --- | --- | --- |
| `ai_colorize/page_request` (新設) | job の admission 後・worker 起動前、trace ごと 1 回 | `trace_id`, `context`, `idx`, `items_generation`, `composite_key`, `request_id` (初期値 0), `display` |
| `ai_colorize/display_begin`, `display_end` (新設) | 購読の表示優先度が変化したときだけ。最初から Display なら request とともに begin | ページの共通項目、解決後の `key`。end はその表示要求区間の `ms` |
| `ai_colorize/submit` (新設) | サービスへの投入・相乗り・即時終端、購読ごと 1 回 | `key`, `request_id`, `coalesced`, `priority` (display/background), `display`。viewer の購読ならページの共通項目 |
| `ai_colorize/cache` (拡張) | メモリ / ディスク照会 | `key`, `source` (memory/disk/miss), `request_id`。購読を渡した照会なら `trace_id`, `context`, `idx`, `items_generation`, `display`, `priority` も出す。単独の照会は request_id=0 の未相関情報 |
| `ai_colorize/infer` (拡張) | 推論が戻ったとき (失敗・取消を含む) | `key`, `request_id`, `priority`, `display`, `queued_display`, `queued_background`, `w`, `h`, `full_steps`, `skipped_steps`, `ms` |
| `ai_colorize/finish` (拡張) | 色差合成の CPU worker が戻ったとき | `idx`, `display`, `display_at=finish_start`, `ms`, `pixels`。購読があればページの共通項目・`key`, `priority` (emit 時の購読値) |
| `ai_colorize/page_complete` (新設) | 成功は最終出力の採用、失敗・取消・受付不可は終端、trace ごと 1 回 | ページの共通項目、`key` (解決済みなら), `route`, `outcome`, `reason` (あれば), `ms`, `request_ms`, `display_ms`。成功は採用した source の `texture_id` も出す |
| `ai_colorize/ready_to_finish`, `display_wait` (拡張) | 既存の仕上げ採用の計測 | 従来の `idx`, `ms` と理由を維持し、trace があれば `trace_id`, `context`, `items_generation`, `request_id`, `key`, `display`, `priority` を足す |
| `ai_colorize/worker_idle_begin` (新設) | 読み込み済みで生きた待ち要求が無くなり、worker が待ちへ入るとき | `idle_id`, `state=loaded`。lease の通知等で起きても同じ空き区間では重ねて出さない |
| `ai_colorize/worker_idle_end` (新設) | 次の要求を取り出す / 解放へ移る / shutdown のとき | `idle_id`, `ms`, `reason` (request/release/shutdown), `request_id` (request のときだけ) |
| `ai_colorize/session_load` (拡張) | 共通のロード・5 グラフの慣らしが戻ったとき | `key`, `request_id`, `ms`, `success`, `includes_warmup=true` |
| `ai_colorize/session_release` (新設) | 読み込み済みセッションの解放へ移るとき | `reason` (idle_timeout/closed/pack_changed/shutdown) |
| `fs/paint`, `fs/continuous_draw` (項目だけ拡張) | 既存の描画計測のまま | `context` を追加。既存の `idx`, `items_generation`, source の `texture_id` と合わせ、採用後の実描画へ厳密に結ぶ。新しい描画イベントや走査は足さない |

`infer` の優先度と待ち件数は **取り出し時点** の値で、待ち件数は取り出した request を除く生きた request 数 (購読数ではない)。
`finish.display` は起動時の実表示単位の snapshot であり、完了時の表示を意味しない。同イベントの priority は emit 時の購読値なので、途中で表示を離れた場合は異なり得る。
`page_complete.route` は成功なら infer/disk/memory、その他は failed/cancelled/unavailable/not_applicable。
成功を ticket の Ready 公開だけでは数えず、仕上げまで採用して初めて applied とする。停止・破棄は成功へ読み替えない。
`request_ms` は最初の job 要求から、`display_ms` は今の表示要求区間の開始から (先読み中なら null)、`ms` は display_ms があればそれ、なければ request_ms。
表示を離れて戻った場合は新しい表示要求区間から測る。ロード・慣らし・解放を空き時間と混ぜず、空き区間は明示した begin/end だけから数える。
記録は表示状態を診断値として trace に渡すだけで、購読の優先度・Display 番号・worker の待機状態を変えない。
Pending 採用では診断の完了処理も行わず、優先度の更新は既存の producer / 表示単位の境界だけが所有する。
利用不可の診断専用 owner は型で scheduling owner と区別し、表示番号を持たず、サービスを起こさない。
計測専用の `display_requested_at` は、表示単位を離れた後の採用でも区間を捨てる。snapshot には引き継ぐが、推論の順序・優先度・Display 番号には使わない。
新しい項目の文字列・配列は perf 有効時だけ組み、購読の遷移以外で毎フレームのイベントを増やさない。

解析は `python scripts/analyze_perf.py <jsonl> ai-colorize [--json-out <file>]`。
ページの要求・表示要求・完了経路・待ち時間、request ごとの推論と待ち件数、明示した空き区間、表示待ち分布を出す。
採用後の実描画は session/context/idx/texture_id と世代が一致した既存の描画イベントだけで結び、holdover・世代違い・複数 trace の曖昧性・旧ログの欠落を時刻の近さで埋めない。
先読みで完了したページの表示要求時刻と実描画時刻は別に示す。既存の `colorize` 等のサブコマンドの出力は変えない。
解析の `display_requested_t` は完了時に開いていた表示要求区間の開始 (display_ms と同じ区間) とし、最初の表示要求は `first_display_requested_t` に別に残す。
先読み中の完了や区間の証拠が欠けた場合に、最初の表示要求や時刻の差から補わない。perf ON / OFF の実採用と gate 付きサービスの選択順、再表示の完了区間を回帰で検査する。


---

### 15.7 段 I: 真っ白・真っ黒の画素への AI 色差合成・色の量の統計・案内・表示ログ

#### 背景 (利用者の報告と決定)
- 2 値 (画素値 0 と 255 だけ) の原寸のマンガ (例: C107_004、4299×6071) では、AI 着色を有効にしても全画面の表示に色が出ない。
  - 観測者: 利用者、2026-12-10。
  - 原因 (設計担当と別の Codex の調査が独立に一致): `src/ai/sana_colorize/compose.rs` の `compose` は、元画素の明るさ y を保ち、色差 d = (AI の色 − AI の明るさ) × mix を色域に収まる倍率 s まで縮める。y=0・255 では s=0 になる。
- 利用者の決定 (2026-12-10、統括経由):「白や黒でも、カラー化の出力に色があったら、色を乗せるように調整するような形にできますか？」
- LUT の疑似カラーは合成を変えない。代わりに案内を出す (別の節)。

#### 規則
画素ごとに、色差 d を縮めずに乗せられる明るさの範囲 [lo, hi] を求める。lo = max(0, −min(d))、hi = min(255, 255 − max(d))。
1. y が [lo, hi] の中にあるとき: 今と同じ出力 (s=1、明るさ y のまま)。**この画素の出力はビット単位で今と同じ**。
2. y > hi (白に近い) とき: 明るさを hi へ下げる。下げる量の上限は Δw。
3. y < lo (黒に近い) とき: 明るさを lo へ上げる。上げる量の上限は Δb。
0. **lo > hi (色差が大きすぎて、どの明るさでも縮めずには収まらない) ときを先に扱う**: 色差の倍率を最大にできる明るさ
   y* = 255 × (−min(d)) / (max(d) − min(d)) を目標にし、そこへの移動を Δw (下げる向き)・Δb (上げる向き) と [0, 255] で制限する。
   (前の案の「範囲の中央」は [0,255] の外に出て、白のまま・黒へ潰れる反例があったため改めた。設計レビュー P2)
5. 寄せた後の明るさ y' で、今と同じ規則・同じ演算順で s を求めて合成する。
- 規則 1 のビット同一性のため、y はそのまま残し、既存の scale の計算・演算順・丸めを変えない (境界で s=1 を直接代入する最適化をしない)。
- Δw・Δb は丸め前の y' に対する上限。最終 RGB の輝度の変化は丸めで Δ をわずかに超えうる (例: 白 + 緑・mix 100%・Δw=64 で 64.08)。
- Δw=64・Δb=16 (2026-12-10 利用者決定)。真っ黒の画素にも AI の色差があれば、明るさを必要な分だけ最大 Δb 上げて色を乗せる。
- 色を見せるのに要る分だけ動かす。AI の色が無い画素 (d=0) と mix=0 では [lo, hi] = [0, 255] なので動かない。
- 合成は compose.rs の 1 か所だけ。通常表示・仕上げ・書き出し (DisplayAdjust)・代役はすべて共通の `compose` を使う。
  フェードは完成画像へ旧画像を重ねるだけ。代役は縮小画像から合成するので、原寸結果を縮小したものとの画素の一致は保証しない (今も同じ)。
  リモートは既存の仕様で AI 着色をしない (remote_ipc/container.rs)。Δw・Δb は compose.rs の定数とし、設定にはしない。
- 処理は既存の並列ループの中で行い、追加の画像バッファを作らない (O(N))。2,600 万画素での時間は実装後に runner のベンチか perf で確かめる。

#### 測った値 (試作の Python、compose.rs と同じ双一次補間。C107_004 の AI 結果 512×768 を使用)
| 画像 | Δw / Δb | 色のある画素 (max−min ≥ 8) | 今と違う画素 | 白 (y=255) の明るさの平均 / 10% 点 | 黒 (y=0) の明るさ |
|---|---|---|---|---|---|
| 原寸 2 値 | 今 | 0% | – | 255 | 0 |
| 原寸 2 値 | 32 / 0 | 70.2% | 74.2% | 240.9 / 223.2 | 0 |
| 原寸 2 値 | 64 / 0 | 70.2% | 74.2% | 240.0 / 221.8 | 0 |
| 原寸 2 値 | 64 / 16 | 86.6% | 99.8% | 240.0 / 221.8 | 平均 7.1・最大 16.4 |
| 軽量 JPEG (2 値でない) | 今 | 29.6% | – | | |
| 軽量 JPEG | 64 / 0 | 78.9% | 53.8% (平均の差 17.6) | | |

AI の出力は白の部分の多くにも色を付けている (白の画素での AI の彩度 (max−min) は中央値 28、12 以上が 88%)。そのため、色を乗せると白の地の多くが色付く。
これは「出力に色があれば乗せる」という決定どおりの動き。

#### 利用者の決定 (2026-12-10、統括経由)
- Δw (白をどこまで暗くしてよいか): 64 を採用 (当初の推奨どおり)。
  - 実際に動く量は、要る分だけ (白の平均は 255 → 240)。
  - 32 と 64 の差は小さい (平均 240.9 と 240.0)。強い色の画素だけが、64 で色を保てる。
- Δb (黒い線を色付けるか): 利用者の「add a little color」により 16 を採用。当初の推奨 0 から変更する。
  - 上の試作測定では線は平均 7 の暗い色になり、色のある画素は 87% に増える。
- 合成の対象: AI 着色を適用するすべての画像。2 値画像だけに絞る判定は追加しない。
- LUT の案内: 提案どおり補正パネルの着色設定の近くに条件成立中だけ表示し、トーストは出さない。文言も提案どおり採用。
- 2 値でない普通の画像も変わる (今は白に近くて色が出なかった部分に色が出る)。
  - 測れたのはこの本の軽量版だけ。ほかの本の AI 結果とページの対応を、ここでは取れなかった。
  - 試用版で、普段の本を数冊見てもらう。

#### テスト
- 規則 1 の画素は今の実装とビット単位で同じ (乱数の画像と、範囲の中の画素の網羅)。
- 2 値の画像で、AI の色がある画素に色が出る。
- 真っ黒にも色が付き、明るさの上げ幅は Δb 以下。白の明るさの下げ幅は Δw 以下。最終 RGB は丸め誤差 0.5 階調を許す。
- mix=0・AI の色が無い画素では変わらない。
- 表示・仕上げ・書き出しの各経路が同じ合成を通ること (既存の共通化のテストを確かめる)。
- 追加: 原色・補色 × mix 200%、lo = hi、範囲の境界の直前・直後、lo > hi の各向き (白・灰・黒)、透過、Δ の上限 (丸め誤差を許す)。
- **変わる既存テスト (理由を設計書に残す)**: `compose.rs` 138-155 付近の「黒と白を保つ」テストは、仕様 (y=0・255 には色を乗せない) が変わるため、
  「AI の色があれば白・黒に乗り、移動は Δw・Δb に従う」へ期待を変える。ほかにも輝度を固定する前提の期待があれば、実装時に列挙して理由とともに設計書に足す。

#### 色の量の統計 (ログと LUT の案内で共用)
- 測る位置: 階調カラー化 (AI の合成または LUT) の直後、Creative LUT・post filter より前 (final_composite.rs の処理順)。後段の色調フィルタの色を着色の結果と取り違えないため。
- 標本: 決定的に散らした位置 (固定の seed から画素の添字を作る。格子にしないのは、周期的な縞を位相によって系統的に取り逃がすため)。標本数の上限は 65,536 (画素がそれより少なければ全画素)。
- 定義: 上の標本で、非乗算 RGB の彩度 = max − min (0〜255)。
  - 出力側: 平均の彩度と、彩度 8 以上の割合。
  - 入力側: 着色へ渡した輝度のうち中間の階調 (16〜239) の割合。
  - 有効な標本数。透明な画素 (α=0) は除く。割合は 0〜1 の小数。
- 有効な標本数が 0 (全透明など) のときは、平均・割合を「判定できない」として持ち、注記は出さない。
- 方式 (AI / LUT) と、AI の状態 (Applied / Pending / Skipped) を併記する。
- ログの有無にかかわらず常に計算する (間引きなので軽い)。worker の結果から `FinalCompositeEntry` へ渡す。通常の経路 (app.rs) と編集準備の経路 (prepared_edit.rs) の両方。
- ログ: final_effect_worker に上の値を足す。paint に source_texture_id と paint_texture_id、Direct / Lanczos / Presentation の別を足す。Lanczos の生成に入力・出力の id を足す。読み取りだけで、処理の結果は変えない。

#### LUT の案内 (2026-12-10 利用者が提案どおり採用)
- 条件 (すべて揃ったとき):
  - LUT の着色を通った。
  - 入力の中間の階調の割合が 0.5% 未満 (= 灰色がほとんど無い。原因の判定はこちらで行う)。
  - 出力の彩度 8 以上の割合が 0.5% 未満。
  - スクリーントーン濃淡変換が OFF。
  - 今の LUT (明るさを保つ処理を当てた後の表、`preview_lut` と同じもの) が、彩度 8 以上の色を作れる (中間の階調に色がある)。
    灰色だけのカスタムパレットでは、濃淡変換を ON にしても色が出ないので案内しない。
  - 有効な標本数が 1 以上。
- 読む値: 補正パネルの対象ページで、今の `FinalCompositeKey` に一致する採用済みの結果の統計だけ。未計測・不一致なら出さない (同じページの再描画で揺れない)。
- 補正パネルの「スクリーントーン濃淡変換」の方式の説明文の直後、検出スケールより前に、条件が成り立つ間だけ注記を出す。ラジオ群より下なので、変換を ON にして案内が消えてもラジオの位置は動かない。
- 文言:「この画像には灰色の部分がほとんどないため、色がつきません。「スクリーントーン濃淡変換」を併用すると着色されやすくなります。」
- マニュアルの着色の節にも、同じ説明を足す。

#### まれな失敗
既定の割り切り (ログ + 通知)。新しい回復処理は作らない。

#### 実装時の指定 (2026-12-10)

初期実装は判断待ちの推奨値で行ったが、同日の利用者回答を受け Δw=64・Δb=16 に確定した。compose.rs の名前付き定数それぞれ一か所で調整できる形を保つ。
注記は補正パネルの LUT 設定の近くに条件成立時だけ表示し、文言を一か所で定義する。対象を 2 値画像に限定せず、LUT の合成・判定は変更しない。
この節に記した測定値は設計書からの転記であり、実装担当が実測した値ではない。今回のビルド・Rust テスト・性能測定は runner に引き継ぐ。

#### 段 I の実装の引き継ぎ

- 合成は `src/ai/sana_colorize/compose.rs` の既存並列ループで `chroma_luminance` を呼ぶだけ。`MAX_WHITE_DARKENING=64`・`MAX_BLACK_BRIGHTENING=16` を一か所に置き、元の scale・RGB 丸めを残す。
- `src/colorize_statistics.rs` の `ColorizeStatistics` は固定 seed の SplitMix64 から、互いに重ならない区間内で位置を散らして最大 65,536 点を測る。小さい画像は全画素。
  色付け段を実行する worker は perf の有無によらず測定し、`FinalCompositeTiming` から採用時の `FinalCompositeEntry.colorize_stats` へ渡す。
  入力画素は Arc の共有参照で保持し、測定後に返す。中間階調は 16〜239 を両端込みで判定する。AI は合成と同じ非乗算 BT.709、LUT は既存の `pixel_lum_f32` と u8 丸めを使う。彩度は非乗算 RGB の max−min。
  alpha=0 は除外し、有効標本 0 の平均・割合は None。方式・AI の状態は測定時の値を記録する。
- 通常採用と編集準備の採用へ同じ値を渡す。`PreparedFinalInput::Completed` は元 entry の統計を引き継ぎ、再計測・再合成しない。
  色付け段を通っていない直接素材や古い fixture は未計測 None とし、UI は未計測を推定で補わない。
- 案内は `current_colorize_stats` の対象ページ・現在の key・complete な採用済み entry だけから読む。パネルの編集中の値が実効値と異なる場合や、案内の位置までにその frame で値を変更した場合も旧統計を表示しない。
  位置の移動では判定用の `ColorizeParams` の複製だけを sanitize し、本体の sanitize は従来どおり保存スロットの後に保つ。
  案内より後のスロット読み込みの frame は、直前までの値による案内が残り得る。呼び出し側の `changed` による設定採用・キャッシュ失効と、クリック入力による egui の次 frame の再描画で、次は現在の key から判定し直す。repaint は追加しない。
  本のページの固定された標準は閲覧専用 (既定のカラー化は OFF)。閲覧専用の UI 内でも説明の通常の weak 色を保つため、案内の子 UI だけゲート前の描画不透明度に戻す。操作を再有効化せず、呼び出し元の不透明度も保つ。
  `tone_method==Off` を濃淡変換 OFF とする。方式が非 Off のまま強さ 0 の場合は「併用」を案内しない (UI 上は方式が既に選ばれているため)。自動レベルの「濃さを整える」とは別の条件である。
- paint の既存の差分記録は出力 id・経路の変化も比較する。描画用の resource・優先度・viewport の配送は変えず、perf 無効時は新しい文字列や走査を作らない。
- `scripts/analyze_perf.py <jsonl> ai-colorize` は階調着色後・Creative LUT/post filter 前の色量を表示する。採用済みページへの対応は session/context/idx/出力 texture/items generation の一致だけで結び、未計測・曖昧・旧ログは明示して残す。

| 既存イベント | 追加する項目 |
| --- | --- |
| `fs/final_effect_worker` (通常・編集準備) | `colorize_samples`, `colorize_mean_saturation`, `colorize_colored_fraction`, `colorize_midtone_fraction`, `colorize_method`, `colorize_ai_state`, `colorize_lut_applied`。対応付け用に `colorize_context`, `items_generation`, 出力の `texture_id` |
| `fs/paint`, `fs/continuous_draw` | `source_texture_id`, `paint_texture_id`, `paint_path` (`direct` / `lanczos` / `presentation`)。元からある `texture_id` は入力の意味を保つ |
| `gpu/lanczos_regenerate` | `input_texture_id`, `output_texture_id` |

変わる既存テストと理由:

| テスト | 変更理由 |
| --- | --- |
| `gamut_mapping_keeps_luminance_and_black_white_neutral` → `ai_colorize_gamut_mapping_colors_black_and_white_with_bounded_luminance_change` | 白・黒を無彩色に固定する仕様を撤去。両方向の移動上限を丸め誤差込みで検査する |
| `ai_colorize_mix_two_hundred_maps_gamut_without_channel_clipping` | AI=[240,90,30]・mix=200% は lo=175.116 > hi=10.116 で規則 0。Y=128 は約 106.32043 へ移り、固定期待を [255,73,0,255] に改める。輝度固定を撤去し、全階調で Δ の範囲と同一倍率による色差の縮小を検査する。Y=191 の [255,98,35,255] も固定し、単純な成分別クリップを区別する |
| `component_rounding_is_within_half_a_level_of_gamut_reference` | 規則 1 の範囲外での明るさの移動に従い独立計算した RGB を使う。Δb=16 への確定で、緑は [0,201,0]、[20,210,123] は [0,190,103] に変わる。赤・青・マゼンタは下げる方向なので初期の段 I の期待を維持 |
| `ai_colorize_unconnected_or_skipped_stage_never_applies_lut` / `ai_colorize_finish_stage_matches_shared_finish_and_tail` / `executor_matches_the_pre_move_stage_order_pixel_for_pixel` | 画素の既存期待は維持し、後段へ入る前の統計・方式・状態の検査を追加 |
| `colorize_mono_worker_and_summary_results_publish_their_residual_to_the_entry` | p95 の期待は維持し、通常 worker の統計が採用 entry へ届くことも検査 |

規則 0 の期待の訂正に合わせ、compose の新旧テストを全件見直した。`ai_colorize_mix_two_hundred_increases_chroma_with_same_luminance` の AI=[150,100,110] は mix=100%・200% とも規則 1 であり、輝度固定の期待を維持し、その前提を assert する。原色・補色の 200% と成分丸めの固定期待は独立した数値計算で照合し、ほかに旧仕様の固定期待は見つからなかった。`old_pixel` / `old_compose` は規則 1 の比較・mix=0・性能比較に限る。Rust テストの実行は runner へ引き継ぐ。

Δb=16 の確定後は、`ai_colorize_stage_i_binary_black_and_white_receive_ai_chroma_with_bounded_luminance_change` が純黒・純白への色と Δ の上限を検査する。原色・補色の 200% は規則 0 の純黒の増光上限と新しい固定 RGB も検査し、空範囲・境界・全階調の期待は名前付きの両定数を使う。規則 1 のビット同一性テストは変更しない。
`colorize_statistics_applied_ai_counts_new_color_on_pure_black` は実際の仕上げを通し、黒入力の中間階調率 0 と着色後の彩度 8 以上の割合 1 を併せて検査する。周期縞などの統計 fixture は標本を直接渡しており、AI が黒を無彩色に保つ前提はない。性能比較も黒の同一性を仮定せず、旧実装と新実装を同じ入力で測り、現在の両定数を表示する。

構造体の初期化・引数が増えた既存 fixture は未計測 None を明示し、以前の描画・入力の期待を維持する。
表示・仕上げ・書き出しの共通化は `ai_colorize_waiting_ready_starts_one_finish_and_adopts_applied_once`、`ai_colorize_finish_stage_matches_shared_finish_and_tail`、`ai_colorize_export_ready_uses_pre_tone_edit_input_after_dimension_ai` の共通 compose 比較を継続する。代役も `build_passthrough_rendition_pixels` が同じ関数を呼ぶ。

性能測定: ignored の `ai_colorize_stage_i_benchmark_stage_i_compose_4299x6071_against_old_reference` を release の lib test で明示実行する。
4299×6071 の 2 値の base と決定的な 512×768 の AI fixture、mix=100%、Rayon の worker 数を出力し、慣らし後に旧 reference と新実装を交互に 6 回ずつ測る。今回の実測値は未取得。

### 15.8 最終段の値の変更中の代役 (§1.1194、2026-12-22)

実装: ブランチ `claude/colorize-final-stage-holdover-1194` (35eea7aaf から)。v6.6 向け。
v6.5 へ一度取り込んだが、本体 lib の全件で既存の 9 件が失敗したため外した。下の「lib 全件の 9 件」の直しを足した後は、リリース専用の重い 43 件を除く全件 27,929 件が成功 (2026-12-23)。
利用者の実機確認 (2026-12-22、統括経由、利用者の言葉「AI着色スライダー大丈夫そうです」) は、この直しより前の 8c72f7858 のビルドに対するもの。直した後の版は実機では未確認。

#### 原因

利用者の報告: 「スライダーを動かした瞬間、一瞬だけ白黒になり、その後カラー化するので、画像もかなりちらつきます」(AI カラー化の混ぜ具合)。
コードの読みで分かった原因 (実行での再現はしていない):

- 最終段だけの変更 (混ぜ具合・合成方法・許容量・スマートシャープ・ポストフィルタ・LUT) で、`clear_final_stage_only_caches` とその中の `bump_adjustment_generation`、
  保存の経路 (`reflect_page_param_plan`)、標準の保存 (`copy_params_to_global` / `apply_favorite_change` → `clear_all_color_caches`) が、そのページの final composite の entry を
  AI 着色済みのものも含めて全部消していた。
- 新しい合成が届くまで、全画面はカラー化待ちの代役 (`ensure_passthrough_material`、低解像度) を描く。代役の AI 結果 (`passthrough_ai_colorize_result`) は
  今の params に完全一致する entry しか見ないので、AI を合成しない白黒のサムネになっていた。
- worker は推論結果を LRU から引けるので Pending にならず、届くとフェードなしでカラーへ切り替わる。ドラッグ中は取り消し・再起動が続くので、手を止めるまで白黒が続く。

#### 案の比較

- 案 A (採用): 同じ AI 条件の推論結果を代役に渡し、今の混ぜ具合・合成方法で低解像度の画素を作る。ドラッグ中も値に追従し、full 解像度の合成が届いたら差し替わる。
- 案 B (不採用): 新しい合成が届くまで、旧カラーの full 解像度を出し続ける。利用者の「カラー化を待つまで反映しない、とすると Sana の遅いモデルだと反映されてなさそうにみえます」
  という懸念に当たる。
- モーダル化はスライダーの操作そのものを止めるので使わない。worker の取り消し・採用の規則 (最後の値だけ、間引きなし) は変えない。
- §6.4 の「専用の保持の状態は作らない」は保つ。これは代役の中身の変更で、旧 full 素材の保持の仕組みは広げていない。

#### 規則

- **AI の条件**: `FinalCompositeEntry::ai_colorize_conditions` に、その結果を作ったモデル (`AiColorizeInputKind`) とタグを持たせる。混ぜ具合・合成方法は含めない
  (推論結果はそれらに依存しない)。カラー化が無効なら None。値は Applied を公開する 2 か所 (通常の worker の採用、編集準備の採用) で、照合済みの params から付ける。
- **残す entry**: 最終段だけの変更と色調の変更 (§1.1222、下の「色調の変更への拡張」) では、complete で Applied かつ条件が**新しい** params と一致する entry だけを残す。そのうち残すのは 1 ページにつき最大 1 枚 (§1.1226 の (3)、下の「放した後に残す枚数」)。ページ個別・標準 (共通・お気に入り) の変更、ドラッグ中・単発入力・
  ドラッグ終了の保存のどれでも同じ。標準の変更はページごとに変更前後の実効値で分類し、分類は final composite / final AI の資源があるページだけ行う。
  `clear_final_stage_only_caches` と `clear_color_caches_for_standard_change` は、変更後の実効値が反映された後に共通の分類を行う。
  残す entry ごとに `colorize_input_only` を決め直し、今の通常版の key と一致するものは false、違うものは true とする。true の full 素材だけを通常の表示 fallback から除く。
  元の値への復帰、ドラッグ中に完成した合成の同値保存、標準変更でも個別設定により実効値が変わらないページでは false になる。通常の生成・公開でも false で作る。
  比較用の params hash はページごとに 1 回だけ計算し、分析・消しゴム・隠す中も `post_filter_bypassed=false` の通常版を基準にする。
  `upscale_selection_pending` の準備中を区別する hash の付加分、edit_key と入力寸法に応じた bg の照合は通常の key と揃える。
  印はこの 2 経路の分類だけで更新し、読み手・insert では書き換えない。完全一致に復帰した通常版は、bypass 版の公開でも退去しない。
  世代の更新は `advance_adjustment_generation` / `advance_all_adjustment_generations` に分け、既存の `bump_*` は全消去の契約を保つ。
- **代役**: `passthrough_ai_colorize_result` は、完全一致の complete な Applied を優先し、無ければ同じ edit_key・同じ条件の complete な Applied の結果を使う
  (候補は cache の公開・表示番号が最新のものを選ぶ)。AI の有効性・受付、texture のページ同一性、bg の検査は両方に掛ける。`ai_colorize_entry_candidates` は完全一致のまま。
- **連結読み**: 処理対象のページがカラー化待ちのときも、再利用できる Applied の結果がある場合に限って同じ代役を使う (`continuous_processed_or_colorize_proxy`)。
  結果が無いとき (ソースの再読み込みで source_gen が進んだ直後など) は代役を出さず、§6.4 の旧カラーの transition を白黒で上書きしない。
- **新しい合成での再利用 (`AiColorizeStage::Reuse`)**: 残した Applied の結果があるとき、計画の `Run` を `Reuse { result, mix, compose }` にし、推論も待ちも作らない
  (サービスの LRU から外れていても Pending の白黒を出さない)。`Reuse` は `Run` と同じ適用判定を通り、対象外なら `Run` と同じ未着色の結果になる。
  Pending の仕上げの `Finish` とは別の段で、FinishTag・`ai_colorize_finish_matches`・先読みの仕上げの照合・perf の `ai_colorize/finish` には乗らない (perf は `ai_colorize/reuse`)。
- **公開と退去**: `FinalCompositeCache::insert` 1 か所で、complete かつ `new_material_supersedes_held(.., true)` の entry を入れたとき、同じ edit_key・別 params のうち印の付いた entry だけを消す。
  Pending や incomplete では消さない。印のない通常版／bypass 版や bg 違いは v6.5 と同じく残す。製品の公開の入口は app.rs の 3 か所と prepared_edit.rs の 1 か所で、すべてこの insert を通る。
- **表示の照会**: `current_final_composite_material`・`current_final_composite_is_complete`・`final_composite_texture_is_complete` は、まず `current_final_composite_candidates` の完全一致候補を調べる。
  params の hash は 1 回、bg の 2 候補を直接引く。完全一致は印にかかわらず採用する。
  候補がなければ v6.5 と同じ `edit_key_describes_current_page` による照会へ戻り、印の付いた entry だけを除外する。
  素材・complete・指定 texture の各条件は fallback でも維持する。連結読みの cached processed 照会も同じ素材照会を使い、印の付いた旧 params を current と見なさず代役生成へ進む。
  pixels・コピー／書き出し・統計・AI 候補の既存の完全一致照会は変更しない。
- **final AI の保持**: final AI の cache / failed / pending を残すかどうかは、最終段の分類と独立に `final_ai_configuration_matches` (アップスケール設定とカラー化のモデル入力) で決める。
  モデルを変えたら (Sana ⇄ V6、LUT ⇄ AI)、個別設定の解除でモデルと色調が同時に変わる場合も含めて、旧モデルの要求を取り消す。

#### 色調の変更への拡張 (§1.1222、2026-12-23)

報告: サブ PC2 の Claude が master bd7347080 で「明るさ」をドラッグし、値が変わるたびと放したときに白黒の絵が 1〜3 コマ出るのを観測。
原因 (コードの読み): 残す条件が `differs_only_in_final_stage` で、色調の変更では着色済みの entry が全部消えていた。
直し: 残す条件を「AI 着色の推論入力より後段の項目だけの変更」(`AdjustParams::differs_only_after_colorize_input`) に広げた。
消す側の 3 か所 (`clear_caches_for_param_change`・`reflect_page_param_plan`・`clear_color_caches_for_standard_change`) が同じ判定を使う。
代役・Reuse・印・退去の規則は変えていない。新しい保持の状態は足していない。

| `AdjustParams` の項目 | 推論の入力 (§4.1 の edit result) | 着色の対象の判定 (白黒ページのみ) | 着色済み entry | final AI (拡大・ノイズ除去) |
| --- | --- | --- | --- | --- |
| 明るさ・コントラスト・ガンマ・彩度・色温度・黒点・白点・中間調・自動補正 | 変えない (入力は色調の前) | 変え得る (色調の後の画素で判定) | 残す | 捨てる (入力に色調を含む) |
| 混ぜ具合・合成方法 (`V6` の色差 / RGB) | 変えない | 変えない | 残す | 残す |
| 対象 (全画像 / 白黒のみ)・許容量 | 変えない | 変える | 残す | 残す |
| スマートシャープ | 変えない | 変え得る | 残す | 残す |
| Creative LUT・ポストフィルタ | 変えない | 変えない (判定より後段) | 残す | 残す |
| 着色のモデル (Sana / V6)・入切・LUT 方式 | 変える、または使わない | - | 捨てる (`AiColorizeConditions` の不一致) | モデルを変えたら捨てる |
| タグ | Sana は推論の鍵を変える。V6 は使わない (鍵の上では既定値に揃える) | 変えない | 捨てる (`AiColorizeConditions` はモデルを問わずタグを比べる) | 残す |
| 拡大・漫画の拡大・ノイズ除去のモデル | 変えない | 変え得る | 捨てる (従来どおり) | 捨てる |

- 対象の判定は残す・捨てるに使わない。残すのは推論結果で、判定は代役と新しい合成がそれぞれ今の値で行う (許容量の変更と同じ)。対象外になれば、どちらも着色しない。
  代役は縮小画像で判定するので、許容量の境目のページでは本番と割れ得る。判定の規則は変えていない。
- 判定の関数は知っている項目だけを揃えて残りを `AdjustParams` の比較に任せるので、将来項目が増えたときは「残さない」側になる。
  その比較 (`PartialEq`) は手書きなので、項目を足すときにそこへ足すことが前提。
- 色調で対象の判定をまたぐとき: 対象外になった完成品ができると、残していた着色済みの entry は退去する。その後で対象へ戻すと、本番の合成
  (推論結果の LRU に当たる) ができるまで代役は白黒になる。許容量で対象をまたぐ場合と同じ。
- ページ個別の保存 (`reflect_page_param_plan`) は、従来どおり final AI を消さない (key が変わるので使われない)。
- AI 着色でないページ (OFF・LUT 方式・未着色) は条件が合わないので、従来どおり全部消える。
- 残した範囲の外: 「全画像を揃える」の全消去、別ウィンドウへの個別設定の反映 (`viewer_context_registry.rs`、凍結の範囲)。

#### 放した後に残す枚数 (§1.1226 の (3)、2026-12-23)

未出荷の退行の直し。標準の値のドラッグ中、消えるのは今のページの完成品だけで、隣のページは先読みが値ごとに作り直すので、印の無い古い完成品が溜まる (v6.5.0 からの作り)。
v6.5.0 は放したときに全部消していたが、§1.1194・§1.1222 の分類は条件の合う Applied を全部残した。今の値の完成品がもうあると次の `insert` が来ないので、溜まった分がページの保持範囲を出るまで残っていた。
使い捨てのテストで、5 つの値で 5 枚、放した後も 5 枚を数えた。1 枚あたり GPU とメモリに約 8 MB ずつ、4800×6800 に拡大した絵なら約 130 MB ずつ (計算)。

- 残す 1 枚は `select_retained_colorize_inputs` が選ぶ。順は (1) 今の値の通常版、(2) 印の無い entry のうち公開・表示番号が最新のもの、(3) 印のある entry のうち番号が最新のもの。(2)(3) は印を付ける。
  どの候補も既存の complete / Applied / edit_key / bg / texture 同一性の条件を満たす必要がある。
- 候補は代役が使える条件 (今の edit_key・bg・texture のページ同一性) を満たすものに限る。使えない 1 枚を残して使える方を消さないため。
- 標準の変更とページ個別 (`clear_final_stage_only_caches`) が同じ関数を使う。同じページが一覧に 2 回あるときのもう片方の分も、ページ個別の保存で 1 枚になる。
- 別ウィンドウで溜まった分は標準の変更では消さない (既存の所有境界)。整理は操作した mounted context の cache だけに行う。
- §1.1226 (4): 値を元へ戻した場合も、保存の有無と独立に操作終了で `finish_adjustment_composites` を通す。
  補正パネルの標準ドラッグの release / `PageEditCommit::Standard`、ページ個別の `PageEditCommit::Page` (同じページの全 slot)、ゲームパッドの post-filter の取消・確定が共有する。
  終了処理は現在の edit_key・params hash・bg に一致する通常版と bypass 版を、complete / Pending / 仕上げ中などの状態によらず残す。
  残すのは現在値の entry と、選ばれた Applied の代役最大 1 枚だけ。それ以外は完成・未完成・Pending・仕上げ中を問わず消す。現在値でない未完成素材も、保存する場合の片付けと同じ結果にする。
  `clear_final_stage_only_caches` は既存どおり、値変更・保存時に未完成素材や進行中の処理も取り消す。この契約は変えない。
  共通の終了処理では世代更新、明示的な AI の取消・再起動、repaint は行わない。非 AI のページと別 context は追加整理の対象外。
  古い Pending の削除で購読が外れる。現在値など別の購読があれば同じ推論は続く。最後の購読がなくなった要求は service の取消判定または次の submit で NoSubscribers となり、次の表示要求は新規実行になる。これは `clear_final_stage_only_caches` で最後の購読が消えた場合と同じで、復旧・保持の仕組みは追加しない。
  ゲームパッド確定は Undo 用の一時復元後、最終値の適用が終わってから整理する。Global の復元は他操作が試しの値を保存している可能性があるため同値でも必ず保存する。
- 同じときに足すテスト (Astra・agy の指摘、製品の動きは正しいという見立て): (a) 印のある entry と印の無い entry が混ざり、印のある側の key が小さい場合に、印の無い方を残す。
  (b) 走査の先頭が未完成や未着色の entry のときに、それを飛ばして使える着色済みを残す。

#### 公開・表示の順と先読み窓 (§1.1226 (1)(2)(4)、2026-12-25)

- `FinalCompositeCache` が単調増加番号の唯一の所有者。`insert` が番号を付け、mutable な描画選択の入口が選択した texture の entry を `touch` する。
  完全一致を最優先し、通常表示 fallback と AI の代役 / Reuse の候補は `newest_matching` で最新を選ぶ。照会 (`&self`) に内側の可変性は追加しない。
- 過去の値へ戻って完全一致の完成品を表示し、再び値を変えた場合、その表示を最新として扱う。通常の素材 ensure、ページ表示の選択、連結読みの processed observer で更新する。
  毎フレーム番号が進んでも、比較する候補は同じページ内であり意味は変わらない。値変更の追跡用フィールドや前値の別 owner は作らない。番号は u64 で、毎秒 1,000 回更新しても枯渇まで約 5.8 億年。
- 着色の producer と丸は `filter_colorize_prefetch_plan` を共有する。producer の `colorize_prefetch_plan` は基礎計画を 1 回作って絞り、状態表示は先に作った基礎計画を使い回す。ページ表示は元の `ai_prefetch_plan` のまま、連結読みでは実際の `fs_vertical_cache_keep_set` に含まれる候補へ絞る。
  既存の連結の前後 2 ページ (可視帯が広い場合・自動スクロール時の既存保持窓も含む) と VRAM admission は拡張しない。拡大・ノイズ除去の窓は元のまま。
- モーダル化やパネルの閉じ直しはドラッグの機能を変えるため採用しない。順序の所有者と終了処理を揃えて解決する。
- 完全一致の素材取得は `current_final_composite_candidates` の直接参照を使う。寸法ごとの bg 確認が必要な照会はページ鍵・params hash を先に照合し、無関係な entry のパラメーターを hash しない。表示 texture の通知もページと texture で先に絞る。
- 実際の表示 (サブ PC2 の Claude、2026-12-25、master `2ada6d2e9` の dev 版): 横連結・縦連結で明るさを 2 回ずつドラッグし、隣のページが前の明るさへ戻るコマと白黒のコマは 904 コマで 0。元の値へ戻して放すと 2 ページとも数値まで元と同じ。縦連結の丸も残らない。
  - 同じ動かし方で公開版 v6.6.0 と比べた (各 1 回ずつ): 隣のページが 1〜2 秒変わらない動きは v6.6.0 からある。縦連結の最長の待ちだけ 0.94 → 1.26〜1.34 秒と長い。隣と操作中のページの明るさのずれの平均は 6 組のうち 5 組で新しい版の方が小さく、放してから 0.2 秒以内にそろうのは同じ。
  - 判断 (統括): このまま受け入れる。v6.6.0 の変化の回数の 1/3 ほどは前の明るさへ戻る変化で、それが無くなった分だけ待ちが長く見える。版の組み立て方 (公開版と dev 版) と起動後の状態がそろっておらず、縦連結の差がいつも出るかは未確認。報告書は `C:\home\mimageviewer-subpc\v670-f\results\subpc2\` の `report.md` と `compare-660\report.md`。

#### 読み手の確認 (master 3f580cb00 時点)

| 読み手 | 判断 |
| --- | --- |
| `current_final_composite_material`・`current_final_composite_is_complete`・`final_composite_texture_is_complete` | 完全一致を優先し、なければ印のない entry だけ v6.5 のページ単位照会へ戻す。新しく保持した旧 params の表示だけを除く |
| `exact_complete_final_composite_entry`・pixels 版・コピー / 書き出し | 元から完全一致。pixels は AI の終端も要る。旧 entry は渡らない |
| `material_ai_colorize_applied` | 指定 texture の由来を見るので、旧 texture でも正しい。維持 |
| `final_material_supersedes_held`・連結読みの選択 / 解放 | 完全一致の候補だけを見る。維持 |
| 入力寸法の照会・編集世代の完成の証拠・`stale_display_entry_at` | 最終段の params に依存しない / ページの同一性の検査。維持 |
| Sana の優先度・仕上げ / 失敗の走査 | Pending / Failed だけが対象。残した Applied は候補にならない |
| フェード (`take_ai_colorize_fade`) | 同じ key の描画済み Pending が要る。残した Applied では始まらない |
| `pipeline_debug`・VRAM の会計 | 生きている旧 entry も実際に資源を持つので全件を数える。維持 |

#### lib 全件の 9 件 (v6.5 から外した原因と直し)

1c631d2ce までは、表示の 3 つの読み手を「今の params に完全一致」だけに狭め、insert で同じ edit_key の別 params を全部退去させていた。そのため次の 2 つが起きた。

- final の `params_hash` を仮の値で入れる共有 fixture (`insert_edit_and_final_cache`) や、フィルタを直接変えるテストの entry が current でなくなった (8 件)。
- 分析・消しゴムのモードは `post_filter_bypassed` で params の hash が変わる。後処理フィルタが無しなら cache は消えないのに、通常版が読めなくなり、bypass 版の公開で通常版が退去した。
  モードを抜けたとき、v6.5 では要らなかった作り直しが要る (`retained_material_entry_…` の 1 件)。

特別に扱う entry を「この変更で新しく残すようになったもの」だけに絞り (上の `colorize_input_only`)、ほかは v6.5 の照会と保持に戻した。9 件のテストと共有 fixture は書き換えていない。
隠すモードを抜けると final pipeline を捨てるのは v6.5 からの挙動 (`reset_conceal_mode` → `clear_conceal_caches`) で、変えていない。

#### 範囲の外

- `viewer_context_registry.rs` (別 context への個別設定の反映) にも、カラー化のモデル入力の変更で旧 final AI を残す同じ見落としがある。detached のリワーク中で凍結の範囲なので触っていない (別に起票)。
- LUT のカラー化 (AI でない方式) とリモートは変えていない。LUT は代役に LUT が掛かるので、もともと白黒にはならない (低解像度になるだけ)。
- 標準のドラッグ中に cache を無効化するページは増やさない。連結読みの今のページ以外が保存まで旧い実効値の絵を表示する動きは v6.5 と同じ。

#### テスト

既存の `ai_colorize_proxy_uses_only_exact_applied_result…` は、完全一致の優先・結果の Arc の差し替え・タグの変更・受付の停止の期待を保ったまま
`ai_colorize_proxy_prefers_exact_applied_result_and_rebuilds_on_result_arc_change` にした。追加した主なテスト:

- 代役: 混ぜ具合の画素の追従、合成方法、モデル・編集世代・タグ・bg・texture・complete の拒否、スマートシャープ・ポストフィルタ・許容量、候補の選び方の決定性
- パネル: `ai_colorize_panel_mix_drag_draws_colored_passthrough_every_frame` (ページ個別)、`ai_colorize_global_standard_drag_release_keeps_colored_proxy`・
  `ai_colorize_favorite_standard_drag_release_keeps_colored_proxy`・`ai_colorize_global_standard_numeric_input_keeps_colored_proxy`
- 色調 (§1.1222): `ai_colorize_brightness_drag_release_keeps_colored_proxy_in_every_scope` (実パネルのドラッグと放したとき、ページ個別・共通・お気に入り)、
  `ai_colorize_tone_changes_keep_colored_proxy_for_page_drag_and_save`・`ai_colorize_tone_changes_keep_colored_proxy_for_standard_save` (色調の 9 項目)、
  `ai_colorize_tone_change_drops_upscaled_result_but_keeps_colored_proxy` (拡大の結果は捨てる)、`ai_colorize_tone_rebuild_reuses_inference_and_retires_old_full`、
  `ai_colorize_tone_change_across_monochrome_target_follows_the_new_tone` (彩度で「白黒ページのみ」の対象をまたぐ)、
  `ai_colorize_tone_change_keeps_dropping_uncolored_and_other_model_material` (AI 着色でないページ・モデル・タグ・OFF)、
  `continuous_colorize_tone_change_never_draws_gray_and_replaces_every_page` (横・縦、単ページ・見開きの連結)、`differs_only_after_colorize_input_accepts_tone_but_not_ai`。
  期待を変えたのは `ai_colorize_standard_tone_change_discards_old_final_material` だけで、上の標準の保存のテストに置き換えた
- 連結読み: `ai_colorize_continuous_draw_candidate_uses_proxy_and_reuses_without_service_lru`、`ai_colorize_continuous_reload_preserves_old_color_until_applied`
- Reuse: `ai_colorize_reuse_matches_cached_run_across_applicability_changes`、`ai_colorize_reuse_prefetch_uses_resident_admission_without_finish_tag`、
  `ai_colorize_reuse_next_pressure_reclaims_previous_and_readmits_applied`
- final AI: `ai_colorize_standard_and_page_model_changes_cancel_final_ai_but_mix_preserves_it`、`ai_colorize_clear_page_params_cancels_model_change_with_tone_on_non_anchor_page`
- 印と v6.5 の照会: `ai_colorize_marked_input_is_not_current_but_exact_return_is_current`、`ai_colorize_unmarked_legacy_fallback_and_bypass_pair_survive_publication`、
  `ai_colorize_analysis_and_erase_without_post_filter_keep_normal_final_on_exit`、`ai_colorize_conceal_bypass_publication_keeps_normal_final_before_exit_save`
- 通常版への再分類: `ai_colorize_returned_mix_and_equal_page_save_keep_normal_through_analysis`、`ai_colorize_standard_returned_mix_keeps_normal_through_analysis`、
  `ai_colorize_completed_mix_equal_page_and_standard_saves_keep_normal`、`ai_colorize_standard_change_leaves_individual_current_unmarked`。
  分析中の値の往復も含め、bypass 版の公開後にモードを抜けて `ensure_final_composite_material` を通し、同じ texture と Applied の Arc、再合成要求が空であることを検査する。
- 標準の直接保存: `ai_colorize_standard_change_marks_old_full_but_reuses_ai_input` は共通・お気に入りの各保存の直後に、旧 full が素材・完成判定の照会から外れ、代役に同じ AI 結果を使うことを検査する。
- 分類の hash: `ai_colorize_retention_classifies_normal_hash_once_with_upscale_preparing_and_bypass` は多数の旧 entry と bypass・アップスケール選択の準備中でも、ページごとに 1 回の計算と正しい印を検査する。
- その他: `ai_colorize_exact_material_observers_hash_once_with_many_stale_entries`、`ai_colorize_disabled_mode_retires_applied_input`、世代の更新と保存の経路

まれな失敗は既定の割り切り (回復の仕組みは足さない)。


### 15.9 連結読みの作り直し待ちの表示 (§1.1195、2026-12-23)

v6.6 向け。利用者は v6.5.0 インストーラ版で、横連結の標準 AI 着色の混ぜ具合を
ドラッグすると画像と「読込中」が交互に出ると報告。標準変更の確定時に全ページの旧 Applied が
`colorize_input_only` となり、1 フレーム 1 ページの処理枠を待つページの表示候補から外れる。

- 表示: 代役・Reuse と共通の `reusable_ai_colorize_entry` が選ぶ保持済み Applied の full 素材を
  Provisional として描く。受付・条件・edit_key・bg・texture の同一性を共有する。
  枠外では transition・通常素材の次、枠内では観測・attempt 判定・select を済ませた結果が None のときだけ
  最後の候補にする。サムネの texture または CPU 画素がなく代役を作れなくても旧 full を描ける。
  原画・pass-through 枝には足さず、旧 full は観測・processed cache・Resolved に入れない。
- 寸法: 連結読みが有効なページだけ `fs_fit_payload_for_idx` に同じ候補をサムネより前に加える。
  `fs_layout_material_for_idx`、指定倍率の基準、ユニット寸法・計測もこの照会を共有する。
  原寸不明の小さいサムネやサムネなしでも、保持素材の表示基準で配置する。ページ単位表示・Remote・
  current/完了・コピー・書き出しの照会は変えない。
- 原寸不明のサムネ: 古い版が作ったカタログの行は `source_dims` を持たず、代役がサムネの寸法で配置される。
  連結読みで旧 full が残っている間は「使える代役が無い」と同じに扱い (`continuous_waiting_material_replaces_proxy`)、
  枠を取っても作り直しが終わるまで旧 full を描く。旧 full は正しい寸法を持つので、寸法を代役へ引き継ぐ処理は置かない
  (媒体・大きさごとの場合分けが要り、組み合わせが増えるため不採用)。旧 full が無ければ従来どおり。
  引き換えに、この行のページだけは連結読みのドラッグ中に代役で値へ追従しない。ページ単位表示は従来どおり追従する。
- 条件変更: ページ変更・ページ設定の保存は変更前後の `AiColorizeConditions` を共通処理で比較し、
  モデル・タグ・ON/OFF が異なればそのページの transition を捨てる。標準変更も同じ比較を使い、
  変更前の snapshot は transition だけを持つページを含む。条件変化は標準の分類時に一度判定して対象 idx を退去する。
  「全画像をこのページに揃える」「全画像を標準に揃える」も、transition のあるページの書換前後を同じ関数で比較する。混ぜ具合・合成方法など条件不変の変更と
  source 再読み込みの保持は維持する。新しい状態・保持機構・タイマーは追加しない。
- 案の比較: 枠外でも代役を作る案 1 は可視枚数分の合成・upload で枠を迂回するため不採用。
  案 2 は順番を待つ間だけ旧 full を描き、枠を取ったページで代役を作る。操作のモーダル化は不要。
  ドラッグ中の他ページの旧値表示は従来どおり。既存の deferred / unresolved による再描画を維持し、
  選択ページが Resolved でも deferred が残れば次フレームを要求する。新しい完成品の insert で旧 entry が退去する。
  描画記録は実際の texture・Provisional、優先度公開は既存のページ列、統計は完全一致照会のまま。
- §1.1194 再レビュー P3: 保持条件 None と保持候補なしを先に除き、候補のあるページだけ edit_key と
  通常版 hash を計算する。分類の規則は維持する。
- 回帰: `continuous_colorize_standard_commit_draws_waiting_full_material_and_advances_one_page`、
  `continuous_colorize_model_change_does_not_draw_old_full_material` (待機表示を明示)、
  `ai_colorize_retention_without_candidate_skips_key_hashing` に加え、
  `continuous_colorize_admitted_without_proxy_inputs_keeps_full_material`、
  `continuous_colorize_waiting_layout_keeps_upscaled_basis_and_gaps` (横・縦、Original/SpecifiedScale、
  基準でないページ、サムネなし・原寸不明サムネ、変更前・待機・完成後の矩形と間隔)、
  `continuous_colorize_drawn_proxy_conditions_retire_only_changed_transitions` (両モデル受付有効、
  実描画した代役からモデル・タグ・OFF・混ぜ具合を変更、標準・ページ保存・直接変更)、
  `continuous_colorize_real_request_delayed_completion_preserves_proxy_on_reanchor` (製品の要求・完了配送、
  worker を止めて数フレームと製品の再アンカー処理での現在ページ変更)、
  `continuous_colorize_resolved_page_still_repaints_deferred_pages` を用意する。
  `continuous_colorize_unsized_thumb_keeps_old_full_while_sized_thumb_follows`
  (CPU 画素のある原寸不明サムネは旧 full、原寸の分かる小さいサムネは代役。どちらも配置が動かない)、
  `continuous_colorize_unsized_thumb_rebuild_recovers_from_cancel_and_replaces_old_full`
  (作り直しを途中で全部取り消しても、描画だけで 3 ページとも新しい絵に替わり、旧い絵へ戻らない)、
  `continuous_colorize_unsized_thumb_without_old_full_keeps_existing_path`、
  `continuous_colorize_align_all_retires_only_changed_proxy_conditions` (両一括操作、実描画した代役からモデル・混ぜ具合を変更) も検査する。
  headless テストで GPU・製品 exe は起動しない。関連テスト 1,596 件が成功 (2026-12-23)。実機は未確認。独立レビューは Astra / high が 906d8906d を ACCEPT (4 回目、静的レビューのみ)。agy は最初の版 6ee7cb4b4 だけを見て REVISE、直した版は見ていない。同じページが一覧に 2 か所ある場合の代役の退去は §1.1205。


## §1.1055・§1.1056 (2026-12-12)

- 利用者の「取得後も白黒」という報告の原因は未確定。コードで見つかった案内不足と、AI アップスケール・ノイズ除去を使わない場合に着色の状態描画へ到達しない呼び出し条件を修正する。
- 全体設定・初回設定・高画質モードの説明に白黒漫画モデルと AI 着色を含める。補正パネル・モデル管理ページ・取得確認に「高画質」と切り替え先を案内し、高画質以外では警告色で現在のモードを示す。管理ページは環境設定の編集中の値、取得画面と完了トーストは現在の設定を読む。取得・選択・実行の条件と保存値は変えない。初回設定の説明の明示的な行数も変えない。
- `ai_colorize_applies_to_page` に対象ページの判定をまとめ、既存の entry 照会・先読み表示も共有する。製品の描画呼び出しは `draw_fs_ai_status_if_needed` → `fs_ai_status_needed` を通し、着色だけでも到達させる。従来の AI 処理行と「先読み AI」はアップスケールまたはノイズ除去が有効な場合に限る。「処理状況を表示」「先読み状況を表示」の設定は維持する。
- 状態枠の製品側の描画箇所は `render_fullscreen_viewport_with_outcome` の共通本文に 1 か所。専用全画面・メイン内表示・F12 別窓はこれを共有する。detached の述語・viewport 配送は変更しない。一覧にはこの状態枠がなく、Remote は AI 着色を実行しないため対象外。
- 述語テストと取得案内のモード別描画テストを追加。既存の `ai_colorize_prefetch_status_obeys_visibility_and_loading_text` は製品と同じ呼び出し条件を通し、着色のみでの準備中 → 推論中 → Applied、表示設定 OFF、従来の AI 行が増えないことを検査する。旧条件へ戻すと最初の着色先読み表示と Pending の表示に到達しない。完了時の選択不変テストもモード別トーストまで拡張する。
- PNG 更新対象は `ai_colorize_unavailable_dark`、`ai_colorize_download_small_light`、`ai_colorize_preferences_dark`、`startup_first_setup_1093x614` と同 `_ui200`。初回設定の小画面・縮小後の回帰テストは既存を維持する。
- cargo・製品 exe・git commit/branch 操作は指示に従い未実行。型・呼び出し元の静的照合、`git diff --check` と UI グリフ検査だけを実施。コンパイル・テスト・PNG 更新・実機確認は設計担当へ引き継ぐ。新たな回復機構は足さず、まれな失敗は既定の割り切りを維持する。

- 独立レビュー P2: 起点以外だけが Pending のときも待ち表示を出す。`draw_fs_ai_status_if_needed` が表示単位を描画ごとに 1 回だけ取得し (空なら起点だけ)、呼び出し述語と Pending 判定へ同じページ列を渡す。起点 OFF・相方 Pending、起点 Applied・相方 Pending、連結読みの非アンカー Pending の描画回帰を追加。見開きは左右両方向で検査する。先読み行と `dimension_ai_enabled` の条件、detached の述語・viewport 配送は変えない。コンパイル・テストは共有 runner 待ち。

## §1.1057 の失敗通知 (2026-12-12)

通知だけを v6.1 の範囲とする。`EntryAiColorize::Failed` に項目所有の通知済み `Cell<bool>` を持たせ、
`From<AiColorizeOutcome>` は未通知で作り、編集準備の snapshot 往復では通知済みを保持する。
表示時の promote・Pending → Failed の遷移直後・`poll_final_effects` のキャッシュ採用後は `notify_ai_colorize_display_outcome` を共用し、
現在の補正キー・適用対象・所有 context の `ai_colorize_display_unit_pages` を照合して一度通知する。
先読み中の失敗と最初から Failed の項目も後の初回表示で通知し、連続表示・再表示では重複させない。
通知の文言と既存の配送は維持する。detached の述語・viewport 経路と service の失敗記録は変更しない。
失敗の記憶の消去と再試行は v6.2 の範囲であり、新しい回復機構は足さない。
従来の `poll_final_effects` にも `!pending.origin.is_prefetch()` による直接通知があったため、設計担当の追加指示で撤去した。
採用時の通知も表示単位と項目の状態だけで判定し、起動時の先読み／表示の区別には依存させない。
連結読みの非アンカーが完成済み注釈等を再利用するときも、既存のキャッシュ走査で表示単位の未通知 Failed を観測する。producer の開始・昇格条件は変えない。
先読み後の表示・表示中の遷移・final effect の採用時の表示内外と起動元の組合せ・初期 Failed と snapshot・表示条件・連結読みの非アンカー・context 独立性の
headless 回帰を追加した。cargo・製品 exe・commit/branch 操作は未実行、コンパイルとテストは共有 runner へ引き継ぐ。

## §1.1058 段 A: 開始前の GPU メモリの目安の注記 (2026-12-13)

- 段 A は段 B (実行中の検出) に依存しない。
- `ai::model_footprint::ai_colorize_gpu_memory_note` は既存の非同期表示値 `AdapterDisplayState` だけを読み、
  `Ready` かつ `0 < dedicated_bytes < しきい値` のときだけ文言を返す。`Checking`・`Unavailable`・0 では出さず、GPU の種類は問わない。
- しきい値は同じ表の `FootprintKey::SanaColorize.gpu_memory_mib.max` に余裕 2048 MiB を足した値 (現在約 9.7 GB、表示は四捨五入して約 10 GB)。
  モデルの増加量は RTX 4090 の計測、余裕は表示や他用途の分。サブ PC2 担当の記録 (RTX 3080 Laptop 16 GB、着色のみの最大 9079 MiB) も根拠とする。
  8 GB 級には出し、10240 MiB 以上や 12 GB 級には出さない。8 GB 実機での遅さは未確認。
- 補正パネルは既存の `draw_availability` の呼び出し条件を維持し、AI 方式では利用可能 (`Ready`) でも出す。
  LUT 方式では従来と同じく AI を選べない場合だけ。環境設定のモデルページ・取得確認は `draw_mode_guide` の直後に出す。
  周囲の補足文と同じ `.weak()` を使い、モード制限の警告色より目立たせない。
  環境設定は `page_sana_colorize_addon` で `state.directml_display_starter` (DirectML の表示値だけ。vendor・ASR の検出は起こさない) を呼び、モデルページを直接開いた場合も非同期の表示値取得を要求する。
  テストの既定の starter は no-op とし、GPU へ問い合わせない。取得確認は既存の非同期 `request_adapter_display` を要求し、テストでは要求しない。
- D9 に従う表示だけの変更。推論・設定・取得手順・永続データ・detached の経路は変えない。
  表示済みの印やトーストを持つ案を避け、毎フレーム表示値から導出するため、追加の状態や組み合わせを作らない。
- 公開文書の目安は表示などの分を含め専用メモリ約 10 GB とし、モデルの計測の増加量約 7.7 GB は区別して記載する。

### 段 B: 推論中の GPU メモリ不足の検出・通知 (2026-12-13、8 GB の実機では未確認)

- 段 A の注記と独立した `ai::gpu_pressure::PressureMonitor` を追加。表示だけを足し、推論・タイル・モデル解放・先読み・設定・永続データを変えない。
  対象は Sana の各グラフ (準備時の試運転を含む) とアップスケール／ノイズ除去の本体内の `session.run` だけ。
  テンソル作成・前処理・出力抽出は guard に含めない。見張りは DirectML の推論だけが対象で、CPU と TensorRT (別プロセス・in-process の両方)、タグ付け・検出・消しゴム・深度などは対象外。
  `active_backend().effective` はセッション自身の EP と一致しない。DirectML の登録・作成失敗後の CPU fallback と、in-process TensorRT runtime の MangaJaNai (DirectML) が製品にもあるため、テストだけの変更では直さない。
  `ModelSession` が作成成功時の `SessionExecutionProviders` を保持し、同じ session ロックの下で `with_typed_session_and_providers` が推論へ渡す。
  監視に必要な分類は DirectML 登録あり／なしの 2 つだけとし、個々のノードの配置は判定しない。DML の成功した Selected／Default は DirectMl、CPU fallback・強制 CPU・TensorRT/CUDA の作成経路 (CPU fallback を含む) は WithoutDirectMl。
  キャッシュ再利用は session と同じ分類を保持し、プロセス共通の表示値・直近の登録値は判定に使わない。テスト用取得口・差し込み口も分類を必須引数とし、呼び出し側が CPU EP は WithoutDirectMl、DirectML 登録済みは DirectMl を明示する (既定値なし、独立レビュー P3 対応)。guard を作るのは分類が DirectMl のときだけ。
  T51 がローカルへ落ちた直後も、実際に取得した session の分類を読む。Sana の通常／profiled 作成はいずれも `create_without_cpu_fallback` を通り、Selected／Default の DirectML 以外へ落ちる経路は無いため `run_gpu_graph!` は変更しない (補助的な CPU ノードの使用は従来どおり許す)。
- 推論の RAII guard の作成／Drop が同じ Mutex の件数を増減し、生存の印もその Mutex で保護する。
  0→1 で生存していない場合だけ 1 本起動。正常終了・エラー・取消・panic のいずれでも Drop で戻す。
  件数 1 以上では 1 秒ごと、0 では最後の Drop から 3 秒を Condvar で待ち、再開がなければ判定を外して自分で終わる。UI の join は無い。
  猶予中の再開は同じ開始標本を保持し、終了後の次の worker は開始標本を取り直す。
- 標本は DirectML の既存 `SELECTED_ADAPTER` の LUID と専用メモリを使う追加の読み口から取得し、LUID 指定の DXGI 問い合わせを行う。
  既存の先頭 GPU の問い合わせは変更しない。factory／adapter は標本ごとに解放し、UI から問い合わせない。PDH は使わない。
  表示値が Ready／Integrated の場合は判定しない。Checking／Unknown は判定してよい。
- LOCAL CurrentUsage が Budget の 95% 以上、または NON_LOCAL CurrentUsage が開始時より 1 GiB 以上増えた標本が 2 回続けば入る。
  条件不成立が 2 回続けば外す。問い合わせ失敗の標本は判定と連続回数を変えず、その監視は起動中再試行しない。
  LUID 不明・DXGI 失敗・起動失敗は各監視の失敗時に 1 回だけログへ残し、回復処理を足さない。
  監視スレッド自身の panic は spawn の closure で捕捉し、生存の印を Disabled、判定を false にしてログを 1 回残す。通知・再試行はしない。
  guard の作成／Drop・監視・Condvar の待ちは Mutex の毒化を無視し、監視の失敗を推論側の panic にしない。
  通常／perf の入退出ログに LOCAL CurrentUsage・Budget、NON_LOCAL CurrentUsage、開始時 NON_LOCAL、専用メモリを MiB で残す。
  猶予終了で外す際はログ用に最後の標本を 1 回取り、失敗後は直近の成功値で終了を記録する。標本ごとのログは無い。
  95%／1 GiB／2 標本は近接と共有メモリ増加の目安であり、8 GB の実機記録は無い。ログを根拠に調整する。
- サムネイル列と重なるため左下の行は採らず、窓を問わない既存のトーストだけにした (統括の条件 3、独立レビュー P2 対応)。
  シーク表示時の退避量が固定 58 pt で、サムネイル列の範囲を含まないことを初回の確認で見落としていた。
  枠の既存の重なりは別項目で扱い、今回は直さない。AI 状態の描画・既存テストは段 B 前へ戻し、any_busy・フェード・detached の述語や viewport 経路は変更しない。
- 起動中 1 回のトーストはプロセス共通の非永続 AtomicBool で制御し、ROOT update の通知箇所から既存 `show_feedback_warning` へ渡す。
  文言は「GPU メモリが足りず、AI 処理が遅くなっています」だけにする。トーストは 18 pt で折り返さずに描くため、助言を足すと狭い窓で左端が切れる (独立レビュー P2 対応)。対処の助言はマニュアルに書く。
  完了時の再描画だけでは推論中に通知できないため、ROOT update で既存 egui Context を OnceLock へ 1 回渡し、入退出時に ROOT の再描画を要求する。
  UI はトーストの判定だけで atomic を読み、既存の通知配送が表示先を選ぶ。別窓専用の状態・分岐は作らない。
- テストは偽標本・短い間隔／猶予、終了後に送る通知の上限付き受信で、3 guard の重なり／終了／再起動、エラー／取消／panic、猶予中の開始値維持、DXGI 失敗の再試行無しを検査する。
  純関数は境界・連続性・共有増加・猶予・Integrated・無効標本を検査。トーストの判定と印はテスト内だけで差し替える。
  独立レビュー P3 対応で、偽標本の panic (Mutex 毒化あり／なし) 後の Disabled・判定解除・guard 作成／Drop・再起動抑止と、再描画 callback の panic 後の判定解除・再試行なしのテストを追加。
  既存の catch_unwind テストと同様にプロセス共通の panic hook は変更しない。製品の hook は `run()` の起動経路で登録され、lib テスト自体の初期化では登録されないことをコードで確認した。
  P2／P3 修正後の cargo build/test・製品起動・commit は未実行。型検査とテスト実行は設計担当へ引き継ぐ。
  統括が報告した lib 全件 (test-script) で CPU EP の推論テスト 8 件が GPU 監視を起動した問題に対し、CPU の実セッションを使う pipeline で監視起動 0、T51 の CPU fallback 後も起動 0、成功した DML／CPU 作成経路の分類、CPU／TensorRT／DirectML の監視起動数を検査する回帰を追加。監視の差し替えは thread_local の偽標本・起動数で行い、DXGI を呼ばない。テストの GPU group は変更しない。
  検証: 既存の `model_lease_tests` 12 件と T51 (落ちた 8 件を含む 13 件) と新規 3 件の計 16 件 と、段 B の関連 110 件が成功 (2026-12-14、run-heavy の nextest、test-script)。
