# §1.1020 AI 着色 (Sana Manga Coloring v1) — 設計

- 状態: **設計 (実装前の独立レビュー待ち)**。v6.0.0 に入れる (利用者決定 2026-12-06・12-08)。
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
| D7 | 間に合わないページは AI 着色以外を済ませた白黒で見せ、着色が終わったら白黒からカラーへフェード。先読みで間に合ったページ・保存結果の読み返しは最初からカラー。フェードは表示中のページで完了したときだけ | §7.4-5 (12-07・12-08) |
| D8 | 既存の LUT カラー化の「白黒→カラーの切り替わりを見せない」要件 (`colorize_display_requires_final_effect` 等) は変えない | 同上 |
| D9 | VRAM の空きで挙動を変えない | §7.4-3、CLAUDE.md |

## 1. 全体像

```
edit_result (raw→erase→local→conceal、source 解像度、色調補正・AI・crop なし)
   │  (final-effect worker 内、CPU)
   ├─▶ Sana 入力の作成: 濃淡の自動補正 100% → 輝度 1ch → 短辺 512・長辺 1536 以下・32 の倍数へ縮小
   │        → AiColorizeKey = sha256(入力の画素 + 寸法 + モデル ID + タグ + サンプラー版)
   │        → メモリの結果 / ディスクの結果を探す → 無ければ GPU 要求 (ticket)
   │
   ▼
色調補正 → final AI → スマートシャープ → [カラー化段: AI 着色なら chroma を最終輝度へ合成 × 混ぜ具合] → Creative LUT → post_filter
```

- **色だけを別に持つ**。Sana の出力 (モデル解像度の RGB) から「色差」(RGB − その画素の BT.709 輝度) を作り、
  カラー化段で最終画像の輝度に足す。最終画像の輝度は変えない (線・トーン・文字は原画のまま。AI アップスケール後の
  解像度にもそのまま乗る)。混ぜ具合は色差の倍率で、再推論しない。
- **鍵は Sana の入力の画素そのものから作る** (内容アドレス)。同じ入力なら viewer context・別ウィンドウ・再起動・
  書き出しのどこからでも同じ結果を使い回し、編集で入力が変われば自然に別の鍵になる。失効処理を作らない (§4.2)。
- **GPU の処理は 1 本の専用 worker** (`ai-colorize-worker`) が受け持ち、表示 (LIFO) と背景 (先読み・書き出し、FIFO) の
  2 列で並べる。結果はメモリの LRU とディスクの保存の 2 段に置く。
- **表示側は「AI 着色待ち」を新しい完成度として持つ**。白黒の final composite を表示に使ってよい完成物として扱い
  (nav lock・holdover の解放を止めない)、着色が届いたら同じ鍵で合成し直して差し替え、表示中ならフェードする (§6)。

## 2. 既存のコードとの対応 (コード)

| 項目 | 現状 | 本書での扱い |
| --- | --- | --- |
| カラー化の設定 | `ColorizeParams` (`src/colorize.rs:115`)。`deny_unknown_fields` 無し。`AdjustParams.colorize` (`adjustment.rs:465`) | 方式・混ぜ具合・タグを足す (§3) |
| 実行 | 共通の CPU 実行器 `execute_final_composite` (`final_composite.rs:157`)、カラー化は `:197-213`。計画は `FinalCompositePlan` (`:59`) | 計画に AI 着色の段の指定を足す (§5) |
| 表示の gate | `colorize_display_requires_final_effect` (`ui_fullscreen.rs:13001`) | AI 着色でも同じ判定 (白黒の composite を待つ)。中身は変えない (§6.1) |
| 表示用の完成度 | `FinalCompositeEntry.complete` (`app.rs:12386` 付近)、nav lock (`poll_fs_nav_lock` `ui_fullscreen.rs:15728`) | AI 着色待ちを別の値で持つ (§6.2) |
| final AI | `AiJobQueue` 1 本 (`app.rs:11822`)、Display LIFO / Prefetch FIFO | 同じ並べ方で、別の worker を作る (§4.3) |
| DirectML | `create_with_fallback` は最後に CPU を試す (`ai/directml.rs:442-486`) | CPU を含まない作成経路を足す (§4.4) |
| 追加モデル | `addon.rs` の共通取得、`mangajanai_addon.rs` の導入状態 snapshot | `AddonKind::SanaColorize` を足す (§8) |
| 書き出し・コピー | `books::compose_book_page_with_cancel` (`books.rs:2215`)、`BakeStage::DisplayAdjust` でカラー化 | 同じ段で AI 着色を待って掛ける (§7.1) |
| リモート | `ContainerEngine` が自前で合成 (`remote_ipc/container.rs:9429`)。`apply_remote_adjustment_values` が `colorize` を丸ごと置き換える (`remote_ipc/mod.rs:765-815`) | 初版は AI 着色をしない + 保存値を保つ (§7.2) |
| 別ウィンドウ | 各 context の `final_composite_cache` 等は `ViewerContextBundle` で入れ替え (`viewer_context_registry.rs:4844-4866`) | bundle の入れ替え一覧は変えない (§7.3) |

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
pub enum ColorizeMethod { #[default] Lut, Ai, #[serde(other)] Unknown }   // Unknown は Lut として扱い、値は保持しない
pub struct AiColorizeTags { pub mood: u8, pub time_of_day: u8, pub lighting: u8, pub saturation: u8, pub palette: u8 }
```

- **`mode` (Disabled / MonochromeOnly / AllImages) と `mono_tolerance` は方式と独立にそのまま使う**。「対象のページ」の判定は
  LUT と同じ (近モノクロ判定、`colorize.rs:469 should_apply`)。`ColorizeMode` に値を足さない (旧版が読めない値を作らない)。
- AI 着色のときに使うのは `mode`・`mono_tolerance`・`ai_mix`・`ai_tags` だけ。パレット・制御点・「元画像の明るさを保持」・
  「濃さを整える」・スクリーントーン濃淡変換は**保持するが使わない** (方式を LUT へ戻すと元どおり効く)。
  理由: 「濃さを整える」は表示の輝度を変え、AI 着色の「輝度は原画のまま」と二重の意味になる。モデル入力の濃淡補正は固定 100% (§4.1)。
- タグの値はモデルのタグ ID (0 = おまかせ)。日本語名と個数は比較ツール (`compare/tool/colorize_compare.py:38`、
  雰囲気 13・時間帯 6・光 12・彩度 4・配色 18、各先頭が「おまかせ」) の表を使う。`sanitize` で範囲外を 0 に戻す。
  **実装の最初に、ID の並びが配布元の `params.json` / `meta.json` (`fp16-export\hf\sana-manga-coloring\`) の語彙の順と一致することを
  確かめ、表と一緒にテストで固定する** (比較ツールの並びは ComiColorMate から写したもので、mIV 側では照合していない)。
- 保存: 新しい項目は serde の既定値つき。`ColorizeParams` に `deny_unknown_fields` が無いので、**v5.15.0 以前は新しい項目を読み飛ばす**
  (行ごと捨てない。`adjustment_db.rs:282` の `from_str(..).ok()` に当たらない)。未リリースの機能なので移行は不要
  (コミットメッセージにその旨を書く)。旧版で開くと AI のページは LUT 着色に見える (旧版の挙動として許容)。
- 補正の合成 (`adjustment_parameter_edit.rs:60 apply_colorize`) は全項目を分解しているので、3 項目を足さないとコンパイルが通らない。
  項目ごとの差分合成に揃える。カラー化専用スロット 4 個と補正スロット 10 個は `ColorizeParams` ごと保存するので自動で含まれる。
- 鍵: `hash_adjust_final_params` (`app.rs:8479`) は `format!("{:?}", params.colorize)` を含むので、3 項目は `FinalCompositeKey` に
  自動で入る。**混ぜ具合は `FinalCompositeKey` だけに入り、`AiColorizeKey` には入らない** (再推論しない)。タグは両方に入る。
- 既存の書き手 (`gamepad_input.rs:8143`・`ui_fullscreen.rs:36892` のリング・`keymap.rs:6022`): パレットを選ぶ操作は `method = Lut` にする
  (パレットの明示選択は LUT の意味)。カラー化の入/切だけの操作は `method` を変えない。実装担当が書き手を列挙して確かめる。
- 新しい `KeyAction` は足さない (既定キーの要望が無い)。

## 4. 推論

### 4.1 入力と出力 (ort-trial の `Sana::run`、`report-2` §1.5 と同じ手順)

1. 入力画像は **edit result** (raw → erase → local_adjust → conceal、source 解像度。色調補正・final AI・crop は含まない)。
   色調補正を含めない理由: 明るさ等のスライダーで再推論しない。モデル入力の直前に「濃淡の自動補正」(`colorize::density_bounds_from_luma`、
   MangaJaNai と同じ式、強さ 100% 固定) を掛けるので、色調補正の多くは入力の上で打ち消される。
2. 輝度 1ch にし、`scale = min(512 / 短辺, 1536 / 長辺)` (拡大はしない、`min(…, 1.0)`) で縮め、各辺を 32 の倍数に丸める
   (比較ツール `colorize_compare.py:254` と同じ)。縮小フィルタは面積平均 (Pillow とは画素単位で一致しなくてよい)。
   [-1,1] にして 3ch へ複製し `[1,3,H,W]`。
3. `encode` → 20 step の Euler (shift 3、CFG 2.0、batch 2 = 条件あり / なし) → `decode (ink=1)`。step キャッシュ閾値 0.15・連続省略は 2 まで
   (ort-trial `main.rs:303-391` を写す)。乱数は**固定の種**の xorshift64* + Box-Muller (ort-trial `noise`、種は 0)。同じ入力・同じタグなら
   同じ結果 (決定的)。
4. 出力はモデル解像度の RGB。これを **u8 RGB のまま**結果として持つ (§4.2)。
5. 合成 (カラー化段): 結果を最終画像の寸法へ双線形で拡大し、各画素で `out = Y_final + mix × (C − Y(C))` (C は拡大した結果の RGB、
   Y は BT.709 輝度)。`Y(C − Y(C)) = 0` なので最終の輝度は変わらない。透過は既存のカラー化と同じ扱い (アルファは保つ)。
6. 対象外のページ (`MonochromeOnly` でカラーと判定) は入力を作らず、要求もしない。

### 4.2 鍵と結果の保存

- `AiColorizeKey = sha256(サンプラー版 "sana-v1-s20-cfg2-shift3-seed0-cache0.15" ‖ モデル ID ‖ タグ 5 個 ‖ W ‖ H ‖ 入力の u8 輝度 (W×H))`。
  入力は手順 2 の後、[-1,1] にする前の u8 輝度 (濃淡補正済み・縮小済み) をそのまま使う。ハッシュの費用は 512×736 で 0.4MB 分 (推測: 1ms 未満)。
- **内容アドレスにした理由** (状態を減らす手): 項目の同一性・編集世代・PDF のラスタ寸法・context を鍵に入れずに済み、「どの変更で失効させるか」
  の表と、別 context・保存結果への失効の配送が要らない。同じ入力は同じ結果 (決定的) なので、使い回しは常に正しい。
- 費用: PDF の Z ズームの再描画のようにラスタ寸法が変わると、縮小後の画素がわずかに変わり**再推論になる** (推測: 1 ページ 1〜2 秒)。
  表示は §6.3 の規則で旧カラー表示を保つので、白黒には戻らない。
- **メモリ**: worker が持つ LRU、64 件 (512×736×3 = 1.1MB として約 70MB)。UI スレッドから非 blocking で引ける (`Mutex` 内は HashMap の参照だけ)。
- **ディスク**: `<data_dir>\cache\ai-colorize\<鍵の先頭 2 桁>\<鍵>.webp` (可逆 WebP の RGB)。上限 1 GiB の固定値 (UI なし) を超えたら
  更新時刻の古い順に消す。読み書きは worker (final-effect worker と ai-colorize-worker) だけで、UI スレッドからは行わない。
  既存に「キャッシュを削除」の操作があれば対象に含める (実装担当が確かめる)。
- 読めない・壊れたファイルは未保存として扱い、上書きする。書き込み失敗はログ 1 行で続ける (まれな失敗は割り切り、§10)。

### 4.3 worker (`src/ai/sana_colorize/`)

- `SanaColorizeService` を App が 1 つ持ち (`Arc`)、全 viewer context・書き出しで共有する。中身は `Mutex + Condvar` の待ち行列と、
  常駐スレッド `ai-colorize-worker` 1 本 (`try_lock` + sleep の再試行は書かない、coding-conventions)。
- 要求: `submit(key, input, priority, waker) -> AiColorizeTicket`。
  - 同じ鍵が待ち行列・実行中にあれば**相乗り** (購読者を足すだけ。2 回推論しない)。メモリにあれば即座に完了済みの ticket を返す。
  - `priority`: `Display` (表示中のページ) は表示列の先頭 (LIFO)、`Background` (先読み・書き出し) は背景列の末尾 (FIFO)。
    worker は表示列を先に取る。表示用に昇格 (`ticket.promote()`) すると背景列から表示列の先頭へ移る。
  - `waker`: 完了時に要求元の viewport へ `request_repaint_of` を出すための `egui::Context` + `ViewportId` (書き出しは無し)。
- **取り消し**: ticket の Drop で購読をやめる。購読者が 0 になった要求は、待ち行列なら取り出し時に捨て、実行中なら **step の境目**
  (20 step + encode / decode の前後) で打ち切る。1 step は 512×736 で約 60ms (試験)。
- 結果: `Ready(Arc<AiColorizeResult>)` / `Failed(reason)`。失敗した鍵は「失敗」としてメモリに記録し、同じ起動の中では再要求しない
  (失敗の再試行の輪を作らない。再起動でやり直す)。
- 計装: `perf::event` に `ai_colorize/infer` (W・H・full/skipped step・ms・priority)、`ai_colorize/cache` (memory / disk / miss)、
  `ai_colorize/session_load` (ms・成否)。通常ログに失敗理由。
- リモート接続の barrier (`LocalAiRemoteBarrierSnapshot`、`app.rs:11692`): 本 worker は新しい `AiRuntime` 利用者なので、
  待ち件数と `LocalAiActivityLease` を同じ会計に入れる。接続取得時は待ち行列を全部取り消し、実行中の 1 件が step の境目で終わるのを待つ。

### 4.4 セッション (DirectML のみ)

- 5 グラフ (`encode` / `head` / `blocks` / `out` / `decode`) のセッションは worker が専有する (`AiRuntime` の `ModelSessions` の LRU には入れない。
  ほかのモデルの退去規則と組み合わせない)。ORT の環境は既存の `ensure_ort_initialized` を使う。
- 作成は新しい `directml::create_session_directml_only(env, path)`: 既存の `create_with_fallback` と同じ「選択した GPU → ORT 既定」の順で
  試し、**CPU は試さない**。失敗は最後の provider エラーを返す。`record_created_session` は通す (環境設定の表示を正しく保つ)。
  最適化 Level3・intra 4 は既存と同じ (試験で Level3 は問題なし、`report-2` §7.3)。寸法の固定 (free dimension override) は使わない
  (寸法ごとの作り直し 4〜5 秒と、寸法の枠の状態を作らない。費用: 2 回目以降が約 3 割遅い、§7.3 の試験)。
- **ノードの配置の確認**: ORT は DirectML の EP でも一部のノード (形の計算など) を CPU に置き得る。段 A の GPU 試験で配置のログを取り、
  重い演算 (MatMulInteger・Conv 等) が DirectML に載っていることを確かめる。`session.disable_cpu_ep_fallback` は、付けても 5 グラフが
  作れることを試験で確かめられた場合だけ付ける (付けられなかった場合は理由を本書に記録する)。D2 の「CPU では実行しない」は
  「CPU だけのセッションで推論しない」の意味で守る。
- 読み込み: 最初の要求の取り出し時に 5 つまとめて読む (約 4〜5 秒、試験)。
- **解放** (VRAM の空きを見ない決定的な規則、D9): 次のどれかで 5 つとも解放する。(a) どの viewer context もフルスクリーンを開いておらず、
  書き出しの要求も無い (最後のフルスクリーンを閉じたとき App が `release_when_idle()` を呼ぶ。実行中なら終わってから解放)。
  (b) AI 機能モードが「高画質」以外になった。(c) 追加モデルの削除予約。
  費用: フルスクリーンを開き直すと読み込み 4〜5 秒がまた掛かる。アップスケール (MangaJaNai 等) と同時に使うと両方が VRAM に載る
  (Sana は 512×736 で +7.7GB、§7.5 の試験)。この組み合わせで足りない GPU については、必要な VRAM の目安をマニュアルに書く (§9)。
- **DirectML が使えないとき** (D2): 2 段で判定する。
  1. 選ぶ前: 既存の `DisplayProbe` (`directml_adapter_display()`) が「DirectML の対象 GPU なし」なら AI 着色を選べなくし、理由を出す。
     probe が終わる前は選べる (選んだ後の失敗は 2 で扱う)。
  2. 選んだ後: セッション作成が provider のエラーで失敗したら、サービスの状態を「使えない (理由)」にし、この起動の間は再試行しない
     (再起動でやり直す)。補正パネルで AI 着色を選べなくして理由を出し、フルスクリーンでは 1 回だけトーストを出す。ページは白黒 (§6.4)。
- AI 機能モード: **「高画質」のときだけ動く** (MangaJaNai と同じ。§11 で利用者に確認する)。「低負荷」「無効」では白黒で見せ、注記を出す。
- TensorRT を選んでいても DirectML で動く (MangaJaNai と同じ)。TensorRT の worker・`--tensorrt-build` は Sana を受け付けない。

## 5. 合成の段への組み込み

- `FinalCompositePlan` に `ai_colorize: AiColorizeStage` を足す。
  ```rust
  enum AiColorizeStage {
      NotApplicable,                                   // 方式が LUT、またはカラー化なし
      Run { source: Arc<ColorImage>, params: (tags, mix), service: Arc<SanaColorizeService>,
            wait: AiColorizeWait },                    // source = edit result (§4.1-1)
      Skipped(AiColorizeSkip),                         // 使えない理由 (未導入・確認中・DirectML 不可・モード制限・リモート)
  }
  enum AiColorizeWait { NonBlocking { priority, waker }, Blocking { cancel } }
  ```
- 実行器 (`execute_final_composite`) のカラー化段で、方式が AI なら `final_composite_colorize_applies` (`:86`、対象判定は既存のまま) の後に:
  1. 入力と鍵を作る (§4.1-2、§4.2)。
  2. メモリ → ディスクの順に探す (ディスクはこの worker の中で読む)。見つかればメモリに入れて合成する。
  3. 無ければ: `NonBlocking` は ticket を取り、**カラー化段を飛ばして**後段 (Creative LUT・post_filter) を続け、出力に
     `AiColorizeOutcome::Pending { key, ticket }` を付ける。`Blocking` は完了まで待つ (取り消しは `cancel`)。
- 出力の結果に `AiColorizeOutcome { NotApplicable, Applied, Pending{key,ticket}, Unavailable(reason), Failed(reason) }` を載せる。
  `Unavailable` / `Failed` はカラー化段を飛ばした白黒で、それ以上待たない (全ての入力に終端の状態を持たせる)。
- **入力は必ず edit result** から作る。after-AI の画像から作ると、アップスケールの完了の前後で鍵が変わって 2 回推論するため。
  計画を作る全経路 (`app.rs:90467`・`:90594`・`:90674`、`final_prepare.rs:400`・`:424`、`prepared_edit.rs:1231`、`books.rs` の `apply_display_adjust`) で
  edit result の `Arc` を渡す。
- 状態の鍵: AI のとき `hash_adjust_final_params` に**利用可否の種別** (使える / 確認中 / 未導入 / DirectML 不可 / モード制限) を入れる
  (MangaJaNai の導入状態を鍵に入れた形、`mangajanai-925-plan.md` §5.6)。導入完了・モード変更で鍵が変わり、全 context の古い白黒は
  使われなくなる。context ごとの失効処理を作らない。
- ページ送り中の代役 (`build_passthrough_rendition_pixels`、`app.rs:13588`、UI スレッドで同期): AI のときは LUT を掛けず、**メモリに結果があれば**
  サムネイル寸法で合成 (双線形 + 色差、軽い)、無ければ白黒。UI スレッドではディスクを読まない。`colorize_applied` の扱いは
  「結果があれば適用済み」。

## 6. 表示 (D7・D8)

### 6.1 gate は変えない

`colorize_display_requires_final_effect` は方式に関係なく今の判定のまま (AI でも `mode` と近モノクロ判定で決まる)。AI のページも
final-effect worker の出力 (= 白黒。色調補正・Creative LUT 等は済み) が出るまで生画像・サムネイルで代用しない。worker の出力は CPU の
処理だけなので、待ちは LUT と同程度 (推測: 数十 ms)。LUT の要件 (D8) はこの関数と代役の規則を変えないことで守る。

### 6.2 完成度を 2 つに分ける

`FinalCompositeEntry` に `ai_colorize: AiColorizeOutcome` を足し、既存の `complete` は「**AI 着色以外**の段がすべて済んだ」の意味のまま使う。

| 利用者 | 見る値 | 理由 |
| --- | --- | --- |
| nav lock の解放 (`poll_fs_nav_lock`)、新しいページの表示単位の準備完了、先読みの GPU 登録 | `complete` | 白黒を表示に使ってよい (D7)。Sana を待って nav lock を止めない |
| 同じ表示単位の source reload の holdover (`FinalEffectSourceReload`)、連結読みの `ContinuousPageTransition` の解放 | `complete && ai_colorize が Pending でない` | §6.3 |
| フェードの開始 | `ai_colorize` の Pending → Applied | §6.4 |
| コピー・書き出し | 表示のキャッシュを使わない (`books.rs` で作り直す) | §7.1 |

実装担当は `complete` を読む全箇所 (`app.rs` で 17 か所ほど、ほか `ui_fullscreen.rs`) を列挙し、上の表のどれに当たるかを報告してから変える。
`complete=false` の既存の意味 (final AI 待ち) は変えない。AI アップスケール待ちと AI 着色待ちが重なったら、アップスケールの完了で `complete`
になり、着色はその後に来る。

### 6.3 一度カラーで出したページを白黒に戻さない

- 同じ表示単位の source reload (PDF の Z ズームの再描画、フルスクリーンの開き直しでの再デコード等) と連結読みのページ遷移は、既存の
  holdover が「新しい final composite が揃うまで旧表示」を保っている。この解放条件を「AI 着色待ちでない」まで延ばす (§6.2 の表)。
  旧表示が AI 着色済みなら、新しい結果も着色されるまで旧のカラー表示が続き、白黒を挟まない。
  `Unavailable` / `Failed` は終端なので解放する (待ち続けない)。
- 費用・割り切り: タグの変更・消しゴム等の編集の確定は鍵が変わる (入力または条件が変わる) ので、そのページは白黒 → フェードになる。
  これは「利用者がそのページの色の条件を変えた」場合で、既存の表示経路 (パラメータ変更時の扱い) に従う。専用の保持の状態は作らない。

### 6.4 白黒の表示と完了の取り込み

- AI 着色待ちの白黒は final-effect の出力 (`complete=true`、`ai_colorize=Pending`) として普通に表示する。
  待ちの表示: 既存の「処理中」表示 (`colorize_wait_indicator`、400ms 後) は**出さない** (白黒は待ちの表示ではなく完成物)。
  代わりに、フルスクリーンの AI 状態表示 (アップスケールの状態と同じ場所) に「AI 着色中」を出す。
- **完了の取り込みは引く形 (pull)** にする: 各 viewer context が自分の `final_composite_cache` を 1 フレームに 1 回見て、
  `Pending{key}` の entry のうちサービスのメモリに結果 (または失敗) が来ているものについて、その鍵の final-effect を
  理由 `AiColorizeCompleted` で再起動する (既存の `cancel_final_effects_for_idx_with_reason(FinalAiCompleted)` と同じ形)。
  1 フレームの再起動は 2 件まで。サービスは完了時に購読者の viewport へ repaint を出すだけで、App や context の状態を直接書かない。
  - 理由: 完了を全 context へ配る (push) と、停止中の別ウィンドウの bundle へ書き込む経路が要る。pull なら、各 context が自分の状態だけを
    変え、停止中の context は次に描画されたときに取り込む。
  - 再合成は同じ `FinalCompositeKey` へ insert され、白黒の entry を置き換える (既存の AI 完了時の差し替えと同じ、欠落を挟まない)。
- **ticket の持ち主**は `Pending` の composite entry (と、まだ完成していない final-effect の pending)。keep-set の退去・設定変更で entry が
  消えると ticket が drop され、GPU の要求も取り消される。表示中のページになったら `promote()` する (表示の ensure の中で 1 回)。

### 6.5 フェード

- **開始の条件**: final-effect の結果の取り込み (`adopt_final_prepare_results`、`app.rs:96850`) で、置き換える旧 entry が `Pending` で
  新 entry が `Applied`、かつその idx が**今の表示単位のページ** (ページ単位表示: 現在の unit の左右、連結読み: 直前のフレームで描いたページ)
  のときだけ、旧 entry のテクスチャを新 entry の `fade_from: Option<AiColorizeFade { texture, started_at }>` に移す。
  それ以外 (先読みのページ・保存結果からの読み返し) は `fade_from` を付けない = 最初からカラー (D7)。
- **描画**: そのページを描くとき、新しいテクスチャを描いた後に旧テクスチャを同じ変換・`tint = 白 × (1 − t)` で重ねる
  (`FullscreenPaintResource::paint_texture` は tint を取る、`gpu_lanczos.rs:1154`)。両者は輝度が同じで色差だけが違うので、
  重ねは色差を 0 → 1 に動かすのと同じ見え方になる。`t = 経過 / 0.375 秒` (ComiColorMate と同じ)。フェード中は repaint を出し続ける。
- **終わり**: 経過が 0.375 秒を超えたら描かない。`fade_from` のテクスチャは次の掃除 (同じ context の poll) で外す。
  ページ送り・ズーム・パンで打ち切る処理は作らない: ページ送りで描かれなくなれば時間が過ぎて消えるだけで、ズーム・パンは同じ変換で
  両方を描くのでそのまま続いてよい。戻ってきたときには時間が過ぎていて最初からカラー。
- **状態を増やさない**: フェードの状態は composite entry の 1 項目だけで、context ごとの新しい map・bundle の入れ替え項目を足さない
  (別ウィンドウにも entry ごと自然に付いていく。§7.3)。
- 見開きは左右のページごとに独立にフェードする (片側だけ先にカラーになってよい。白黒の側も完成物なので、既存の「見開きは両方揃ってから」
  の規則には当たらない)。
- ルーペ・360 度パノラマ・元画像表示・比較・3D 写真などの表示では**フェードを描かない** (新しいテクスチャをそのまま使う)。
  対象は通常の単ページ・見開き・連結読みの描画だけにする (描き手を数えて列挙する。One Owner Per Spelling)。

## 7. ほかの経路

### 7.1 書き出し・コピー・本

- `BakeStage::DisplayAdjust` (Ctrl+E の既定・単体の書き出し・編集を含むコピー) で方式が AI なら、`compose_book_page_with_cancel` の
  `apply_display_adjust` (`books.rs:2191-2213`) が `AiColorizeWait::Blocking` で計画を作る。書き出しの worker は結果を待つ
  (優先度は Background、取り消しは書き出しの取り消し)。メモリ・ディスクに結果があれば即座に使う。
- 使えないとき (未導入・DirectML 不可・モード制限・失敗): そのページは AI 着色なしで書き出し、既存の完了の知らせに
  「AI 着色をしなかったページ N 件」を足す (失敗扱いにしない。MangaJaNai の「通常モデルで拡大 N 件」と同じ形)。
- `BakeStage::Edits` / `Ai` (製本・外部ツールの既定) はカラー化を含まないので変わらない。実体化の指紋 (`materializer.rs:1699`) は
  `params` を JSON で含むので方式・タグ・混ぜ具合は自動で入る。DisplayAdjust で AI のときだけ利用可否の種別も入れる (§5 の鍵と同じ)。
- 一括書き出し 200 ページは、結果が無ければ 4090 で約 4〜5 分掛かる (推測: 1 ページ 1.2〜1.5 秒)。既存の進捗表示に乗る。

### 7.2 リモート (mIV Remote)

- **初版はリモートで AI 着色をしない** (§11 で利用者に確認する)。リモートの合成 (`execute_remote_composite`) は `AiColorizeStage::Skipped(Remote)`
  で白黒にする (LUT で代用しない。色の付き方が違うものを AI の代わりに見せない)。
- **保存値を保つ**: `apply_remote_adjustment_values` (`remote_ipc/mod.rs:765-815`) が `colorize` を丸ごと置き換えているので、
  `method`・`ai_mix`・`ai_tags` を既存の値から引き継ぐ (リモートの値の型には足さない。IPC の版は上げない)。スコープの切り替え
  (標準に戻す) で個別設定ごと解除される既存の意味は変えない (MangaJaNai §5.7 と同じ)。
- 理由: リモートの AI は `RemoteAiExecutionBridge` と接続の barrier・独自の結果の鍵を持つ別の仕組みで、そこへ Sana を通すと
  所有の境界が 1 つ増える。初版では入れず、要望が出たら別項目にする。

### 7.3 別ウィンドウ (detached viewer、凍結ルール)

- 変更は `FinalCompositeEntry`・`FinalCompositePlan`・final-effect の結果の型に項目を足すことと、各 context の poll に §6.4 の pull を
  足すことだけ。**`ViewerContextBundle` の入れ替え一覧 (`viewer_context_registry.rs:4844-4866`)・detached の述語・viewport の経路は触らない**。
  サービスは App に 1 つで、context に属さない (bundle に入れない)。
- pull の呼び出しは、既存の final-effect の poll (`poll_final_effects`、`app.rs:96772`) と同じ場所・同じ頻度で、mounted の context に対して行う。
  停止中の detached context は描画されるときに mount され、そのときに取り込む。
- この判断が「症状パッチではない構造的な変更」に当たるか、触れる範囲が上のとおりかを独立レビューで確かめ、触れた場合は
  [detached-rework-plan.md](detached-rework-plan.md) に記録する。

### 7.4 そのほか

- サムネイル: カラー化を掛けない今のまま。
- MCP: 補正の値は公開していない (`settings_transfer.rs:808` の分類)。Settings に新しい項目は足さない (サービスの上限は固定値)。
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
  (約 8GB 以上、推測を含むので実測の条件を書く)・DirectML の GPU が必要・高画質モードだけ・リモートでは使えない)。
  「色は AI が推定したもので、作品の正しい配色ではない」と処理内容で書く。`settings.html` に追加モデルの節とデータフォルダの表の行。
- 製品ページ `index.html`: カラー化のカード (150 字以内、`check_site_cards.py`)・追加モデルのライセンスの節。
- `privacy.html`: 「端末内に保存されるデータ」に `addons\sana-colorize\` と `cache\ai-colorize\` (着色結果の保存、上限 1GiB)。
  「任意コンポーネントのダウンロード」に AI 着色のモデル。製品ページの「安心して使えます」の「〜だけ」「〜はありません」を確かめる。
- 設計文書: `preset-and-adjustment.md` §2.2・§3・§4 (無効化の早見表に「AI 着色の結果は内容アドレスで失効しない」)、`display-pipeline.md` §2.3
  (完成度 2 つと §6.3・フェード)、`async-architecture.md` (worker・取り消し・barrier)、`ui-responsiveness.md` §4 (UI スレッドで I/O をしない)、
  `architecture-overview.md` のモジュール表。
- 更新履歴の案は統括へ渡す (本書の範囲では書かない)。

## 10. 状態の組み合わせを減らす検討・まれな失敗の割り切り

| 手 | 採否 | 理由 |
| --- | --- | --- |
| 結果の鍵を入力の画素の内容アドレスにする | **採用** | 失効の表・別 context への配送・保存結果の世代が要らない。費用は PDF のズーム等での再推論 (§4.2) |
| 完了を pull で取り込む | **採用** | サービスが context の状態を書かない。停止中の別ウィンドウへの配送経路を作らない (§6.4) |
| フェードの状態を composite entry の 1 項目にする | **採用** | context ごとの map・bundle の入れ替え項目・ページ送りでの打ち切り処理を作らない (§6.5) |
| フェードの打ち切り処理を作らない | **採用** | 描かれなければ時間が過ぎて消えるだけ。ズーム・パンは同じ変換で描くので続けてよい |
| 寸法の固定セッションを使わない | **採用** | 寸法の枠と作り直しの状態を作らない。費用は約 3 割の速度 (§4.4) |
| セッションを ModelSessions の LRU に入れず worker が専有 | **採用** | 既存の退去規則・lease と組み合わせない。解放は 3 つの事象だけ (§4.4) |
| DirectML が一度失敗したらこの起動の間は使えない | **採用** | 再試行・失敗の種類分けをしない。再起動でやり直す |
| 失敗した鍵は同じ起動で再要求しない | **採用** | 失敗 → 再要求の輪を作らない |
| 「濃さを整える」等の LUT 用の項目を AI では使わない | **採用** | 輝度の意味の重複と、AI 用の組み合わせを作らない (§3) |
| `ColorizeMode` に AI を足さず、方式を別の項目にする | **採用** | 対象判定 (近モノクロ) を共有し、旧版が行ごと捨てる値を作らない (§3) |
| リモートで AI 着色をしない (初版) | **採用 (要確認)** | リモートの AI の別の仕組み (bridge・barrier・鍵) と組み合わせない (§7.2) |
| 取得をモーダルにする | 不採用 | 既存のアドオンと同じく非モーダル。取得中は「未導入」のまま扱うだけで組み合わせは増えない |
| 白黒を見せずに待つ (§7.4-5 の旧推奨) | 不採用 | 利用者の決定 D7 |
| 着色中の処理中表示を出す | 不採用 | 白黒は待ちの表示ではなく完成物 (§6.4)。AI 状態表示に出す |

**まれな失敗は割り切り (ログ + 通知 [+ 作り直し])**: 取得の失敗・sha256 不一致・ディスクフルは既存のアドオンと同じ (ログ・通知・
「もう一度追加してください」)。結果のディスク保存の失敗・壊れたファイルはログだけで、未保存として扱う (作り直せるデータ)。
セッション作成の失敗・推論の失敗はログと 1 回の通知で、そのページは白黒。再試行・自動の再確認は足さない。利用者の設定 (方式・タグ・
混ぜ具合) は失敗を理由に変えない。

## 11. 利用者に確かめること (統括経由)

| # | 内容 | 推奨 | 費用・影響 |
| --- | --- | --- | --- |
| Q1 | AI 機能モードが「高画質」のときだけ動く | はい (MangaJaNai と同じ) | 「低負荷」「無効」では白黒 + 注記 |
| Q2 | リモートでは初版は AI 着色をしない (白黒で見せる。保存値は保つ) | はい | リモートで使いたい場合は別項目 |
| Q3 | 書き出し (Ctrl+E・編集を含むコピー) でも AI 着色を掛ける (結果が無ければ待つ) | はい | 一括書き出しが 1 ページ 1〜2 秒ずつ長くなる |
| Q4 | 着色結果のディスク保存の上限 1 GiB (固定、UI なし) | はい | 約 3,000 ページ分 (推測) |
| Q5 | フルスクリーンを全部閉じたら Sana を VRAM から降ろす | はい | 開き直すと読み込み 4〜5 秒 |

## 12. 段階 (実装担当への分け方)

| 段 | 中身 | 関連テスト |
| --- | --- | --- |
| A | 推論の核: `directml::create_session_directml_only`、`src/ai/sana_colorize/` (入力作成・鍵・サンプラー・合成の純関数・サービスの待ち行列・相乗り・取り消し・メモリ LRU・ディスク保存)、追加モデル (`AddonKind`・index 検証・作成の道具・ローカル配置の道具・`model_footprint`) | 純関数の単体テスト (鍵の決定性・タグの変化で鍵が変わる・混ぜ具合で変わらない・合成で輝度が変わらない・縮小寸法の表)、待ち行列 (LIFO/FIFO・相乗り・昇格・購読者 0 で取り消し・失敗の記録)、index 検証、道具の単体テスト。**GPU 試験** (`-Gpu`、研究フォルダのモデルを環境変数で渡し、無ければ skip): ort-trial の dump (`dump75_512x736_dml_int8` 等) と同じ入力で出力が一致 (画素平均差 0.001 未満)・ノードの配置・step キャッシュ |
| B | 設定と表示: `ColorizeParams` の 3 項目・`sanitize`・差分合成・書き手、計画と実行器の段、完成度 2 つ (`complete` の利用者の列挙と分類の報告を先に)、pull、ticket の所有と昇格、holdover の解放条件、フェード、代役、補正パネルの UI (方式・混ぜ具合・5 プルダウン・利用可否の表示・取得の画面)、AI 状態表示 | 状態遷移テスト (Pending → Applied で表示中ならフェード、先読みならフェードなし、Unavailable/Failed は終端、source reload の holdover は Pending の間解放しない、nav lock は白黒で解放)、handler-level の UI テスト、別 context の不変 (pull が他 context の cache を変えない)、serde (旧 JSON に項目なし・新 JSON の読み飛ばし)、UI スナップショットの更新 |
| C | 書き出し・コピー・指紋、リモートの保存値の引き継ぎと白黒、remote barrier、解放規則、公開文書・設計文書 | 書き出しの Blocking の取り消し・使えないときの件数、リモートの値の変更で AI 項目が残る・スコープ切替で解除・リモートの合成は白黒、barrier の待ち件数、`check_site_cards.py`・`check_ui_glyphs.py` |

- 各段の後に関連テスト (run-heavy 経由、GPU を使うものは `-Gpu`、nextest は `-j 12` まで) と Sol の独立レビュー。
  App の状態・非同期・複数ウィンドウの共有の土台 (`FinalCompositeEntry`・final-effect の poll) に触れるので、段 B の後に本体 lib の全件を流す。
- 実機確認 (利用者): 着色の見た目・待ちの見せ方 (白黒 → フェード)・先読みで最初からカラー・見開き・連結読み・別ウィンドウ・書き出し。
  インストーラ版の確認は統括の統合ビルドで行う。

## 13. 独立レビューの記録

(未実施)
