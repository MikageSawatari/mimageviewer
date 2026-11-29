# 実装の指示書: §1.925 白黒漫画モデル (MangaJaNai) を AI アップスケールに足す

> 起票: ClaudeCode Opus 5.5 (設計担当、2026-11-28)。宛先: 実装担当 Codex `gpt-6.1-sol` / `high`。
> **正本は設計書 [docs/mangajanai-925-plan.md](../mangajanai-925-plan.md) (R10、独立設計レビュー R1〜R10 済み)。**
> 本書は段の分け方・守ること・各段の終わりの条件だけを書く。仕様の中身は設計書の該当節を読み、本書と食い違えば設計書を正とする。
> **収録: v5.10.0** (利用者の決定 2026-11-28、統括経由)。v5.9.0 は公開済み。2026-11-29 に master (4371521b4) を取り込み、参照の行番号を合わせた。

## 0. 着手の前に読むもの

- `CLAUDE.md` (特に「バグ修正の一般原則」「設計の簡素化」「まれな失敗は既定で割り切る」「UI スレッドで同期 I/O をしない」
  「永続データ・スキーマ変更時の判断」「キー操作」)、`AGENTS.md` の Model Roles And Coordination。
- 設計書の全体。特に §3.1 (Release の資産)、§4.3 (実ファイルの事実: fp16 の入出力・3 チャンネル・14 ファイルの名前と sha256)、
  §5 (技術設計)、§6 (モデルの選び方の UI)、§8 (採らなかった手とその理由)、§9 (受入条件)。
- [docs/preset-and-adjustment.md](../preset-and-adjustment.md) §2・§4・§7、[docs/async-architecture.md](../async-architecture.md) §3.2.1、
  [docs/ui-responsiveness.md](../ui-responsiveness.md) §4、[docs/keymap-spec.md](../keymap-spec.md)、
  [docs/web-remote-plan.md](../web-remote-plan.md) の版管理、[docs/depth-parallax-plan.md](../depth-parallax-plan.md) §3 (追加モデルの前例)。
- 主要な前提をコードで確かめ、設計書と矛盾していたら**実装を止めて設計担当へ返す** (勝手に設計を変えない)。

## 1. 守ること (全段共通)

- **cargo のビルド・テストを実行しない** (`cargo fmt` だけ可)。ビルドとテストは設計担当 (ClaudeCode) が共有の重い処理の
  runner で流す。段の終わりに、流してほしいテストの filter を報告に書く。
- **製品のバイナリを起動しない** (`target\dev-runtime\…`・`target\release\…`・インストール済みの mIV)。
- コミットは段の区切りごとに、自分のパスだけを pathspec で (`git commit -- <paths>`)。`git add -A` / `git add .` は使わない。
  コミットの前に `cargo fmt` (引数なし)。新しく作ったファイルの `git add` を忘れない。
- **レビューの結果を文書に書かない**。「独立レビュー ACCEPT」等の記録は、設計担当がレビュー担当の出力から書く。
  実装の記録 (何をどう作ったか) は設計書の §11 (新設) に書いてよい。
- 設計書に無い状態・再試行・回復の仕組みを足さない。まれな失敗 (ディスクフル・取得の失敗・ハッシュの不一致・起動時の削除の失敗) は
  ログ + 通知で割り切る (設計書 §8 の最後の段落)。silent fallback にしない (使えないときの「通常のモデル + 注記」は利用者の決定で、
  注記を必ず出す)。
- UI スレッドでファイル I/O・ハッシュ・画素の走査・モデルのパスの存在確認をしない。
- detached viewer の述語・bundle・viewport の経路を変えることになったら、止めて報告する (CLAUDE.md の「Detached viewer リワーク中のルール」)。
  共通のハッシュ関数に項目を足すだけなら対象外 (設計書 §5.6、Codex R2 の確認)。
- `AdjustParams` はリリース済みのデータ。新しい項目は省略可能・既定は「使わない」にし、項目の無い保存済みの JSON を読めることを
  テストで固定する (設計書 §5.1 の最後の項)。
- 固定の UI 文言に環境依存の記号を使わない。UI の文字列を変えたら `python scripts/check_ui_glyphs.py`。
- 公開文書は [docs/public-wording-policies.md](../public-wording-policies.md) に従う (版固有の説明・実装用語を書かない)。

## 2. 段の分け方

3 段に分け、**段ごとに別の Codex セッション**で実装し、段ごとに別の Sol / xhigh の独立レビューを受ける。
同じ段の修正は同じセッションを `codex exec resume` で続ける。区切りで止めて報告してよいのは、設計判断が要るときと前提の矛盾を見つけたときだけ。

### 段 A: 推論・追加モデルの土台 (画面なし)

設計書 §3.1・§4.3・§5.2・§5.3・§5.5・§5.6 (導入状態・削除)。

1. `src/ai/mod.rs`: 具体モデル 14 種 (倍率 2 / 4 × 高さ 7) を足す。`as_str` / `from_str` / 表示名 / 診断の列挙
   (`previous_run_diagnostics/checkpoint.rs`)。**`upscale_models()` には足さない**。
2. `src/ai/upscale.rs`・`src/ai/runtime.rs`: fp16 の入出力の変換 (推論の直前に f32 → f16、直後に f16 → f32、`half`)。入力の要素型は
   セッションと一緒に持つ。`detect_scale_factor` も同じ変換を通す。既存の f32 のモデルの経路は変えない。
3. TensorRT: `--tensorrt-build` (`tensorrt_builder.rs`) と worker の `LoadModel` (`trt_worker_runtime.rs`) で MangaJaNai を明示的に拒否し、
   既存 5 種の対象が変わらないことをテストで固定する。`TRT_WORKER_MODEL_KINDS` に足さない。
4. `src/addon.rs` と新しい `src/mangajanai_addon.rs`: `AddonKind` の追加 (index 名・取得元・debug での差し替え)、index の検証
   (全 17 ファイルの名前と `FileKind` の固定の組・`parts` は空・名前・sha256 の書式・bytes と合計の上限・license の文字列の完全一致)、
   ファイル名 → 具体モデルの対応表 (コードに持つ 14 個の名前)、14 個すべてが一致したときだけ Valid、全ファイルの再ハッシュ。
5. 導入状態の owner: 4 つの状態 (確認中 / 導入済み / 未導入 / 削除予約) と、受付の時点に取る不変の snapshot。削除は**次回起動時**
   (印を書き、起動時に推論より前に消す)。削除予約の後の再追加は印を消して再走査するだけ。削除の owner は GUI の App のアドオン worker だけ。
6. `tools/mangajanai_model/`: Release の資産の作成の道具 (入力のアーカイブと 2 つの LICENSE の sha256 の照合、項目名の照合と危ない項目の拒否、
   index・NOTICE の出力) とその単体テスト (小さな偽のアーカイブ)。公開前の手元配置の道具 (`scripts/install-local-depth-addon.ps1` と同じ形、
   **ASCII だけの .ps1**)。既存の `compare_upscale.py`・`make_compare_html.py` は評価用で、触らなくてよい。
7. `src/bin/bench_ai.rs`: MangaJaNai の具体モデルをコマンドラインで明示したパスで測れるようにする (削除・予約の印には触らない)。

終わりの条件: 設計書 §9 の「取得のテスト」「作成の道具のテスト」「推論の分岐」「TensorRT」と、導入状態・削除予約・snapshot の
状態遷移のテストがそろっていること。流すテストの filter を報告する。

### 段 B: 選び方の解決と結果の流れ (画面なし)

設計書 §5.1・§5.4・§5.6・§5.7 (リモート)・§6.2・§6.3。**共有の土台 (App の状態・非同期・複数の表示) を変える段**なので、
設計担当が段の終わりに本体 lib の全件を流す。

1. `src/adjustment.rs`: 重ね方の項目 (1 つの省略可能な文字列、「使わない」は `None`) と `AdjustParamsWire`、型への解析 (知らない値は
   「使わない」として扱い、値は保持)。`needs_upscale`・`ai_settings_eq`・`src/adjustment_parameter_edit.rs` の項目の一覧と `changed_fields!` に入れる。
2. 解決関数 (1 か所): **受付の段** (画素なし: 候補の有無・確認中なら準備中) と**確定の段** (worker: 色調補正の後・デノイズと背景合成の前の
   `ColorImage` でモノクロ判定・高さ・倍率の自動を求め、具体モデルを確定)。表示 (`maybe_start_final_ai`)・先読み・
   `select_final_ai_models`・本 (`books.rs`)・実体化 (`materializer.rs`)・リモートをこの関数へ寄せる。ジョブには論理的な選択・params・snapshot を
   渡し、UI スレッドで具体モデルを決めない。既存の「背景合成 → デノイズ → 拡大」の順は変えない。
3. モノクロ判定は `colorize::is_near_monochrome` を固定の許容値 12 で。費用を `perf::event` で出す。
4. 高さの帯 (最も近い高さ、同じ距離なら低い方) と倍率の自動 (入力の高さ 1080px 以上で 2 倍、未満で 4 倍) を解決関数の中だけに書く。
5. 鍵と指紋: `hash_adjust_color_ai_params` に重ね方と (重ね方が有効なときだけ) 導入状態の種別。実体化の指紋。リモートの native の鍵と
   `RemoteAiResultIdentity` に snapshot、完了時に違えば `Superseded`。
6. 結果情報 (実際に動いたモデルと注記の理由) を、live・保持の LRU・PDF の保持結果・1 回で終わる操作・本・実体化へ引き継ぐ。
   注記の文は設計書 §5.6 の 3 通り。外部ツールの既存の完了通知に件数を足す。
7. 確認中 (準備中) の扱い: 表示は AI 待ちと同じ、コピーなどは処理中と同じ、本・実体化・リモートは走査の完了後に受付を確定する
   (専用の保留キューは作らない)。
8. 旧経路の `(idx, bg)` の 3 つの map には MangaJaNai を流さない。旧経路が本番から到達するかを確かめて設計書 §11 に記録する。
9. リモート: 値の編集では保存済みの重ね方を消さない。「標準」への切り替えは今の意味のまま (重ね方もほかの項目と同じく解除)。
   IPC の型に表示用の項目を足すかと版は web-remote-plan の規則で決め、決めた内容を §11 に記録する。

終わりの条件: 設計書 §9 の「解決関数の単体テスト」「2 段の解決」「結果情報」「失効」「snapshot」「使えないときの実体化」
「モノクロ判定」と、リモートの保存・プレビュー・再読み込みのテストがそろっていること。

### 段 C: 画面・キー・文書

設計書 §2.5・§5.7・§6.1、§5.8 の文書の行。

1. 補正パネルの白黒漫画モデルの欄 (§6.1 の見本どおり。倍率は「使わない」以外のときだけ表示。低負荷では選べない)。
   フルスクリーンの AI モデルの選択にも同じ 2 つ。値を変える入口は共通の「重ね方の受付」を通し、未導入なら取得の画面を出して値は変えない
   (導入が終わっても最初の操作は完了させない)。
2. `KeyAction` を 2 つ (適用範囲の切り替え・倍率の切り替え、既定のキーなし) と、`FsAiModelReset` の 2 項目のリセット (§5.7 のモード別の規則)。
   `ini_name` / `context` / `trigger` / `default_chords` / `ALL_ACTIONS` / `docs/keymap.ini.default` / `docs/keymap-spec.md` をそろえる。
   ゲームパッドの選択リングには足さない。
3. 取得の画面 (ほかの追加モデルと同じ「ダウンロード / 今はしない」、同意の段は無し) と文面 (§2.5、条件の範囲は言い切らない)、
   環境設定の AI のアドオン一覧 (削除は「次回起動時に削除します」)、ヘルプのライセンス一覧 (`ui_dialogs/about.rs`)。
4. 使えないときの注記 (補正パネル) とトースト (フルスクリーン)、実際に動いたモデルの表示。
5. UI スナップショット (`tests/ui_snapshot.rs`、[docs/ui-snapshot-policy.md](../ui-snapshot-policy.md))。1093×614 でもボタンが見えること。
6. 文書: マニュアル (`htdocs/mimageviewer/manual/`)・製品ページ (`index.html`)・`privacy.html` (通信と端末内のデータ、両方)・
   `README.md`・`installer/readme*.txt` の第三者の案内・設計文書 (`preset-and-adjustment.md`・`display-pipeline.md`・`keymap-spec.md`・
   `architecture-overview.md` の該当箇所)・[docs/release-checklist.md](../release-checklist.md) に「白黒漫画モデルの公開」の節
   (深度モデルの節と同じ形、latest にしない)。`python scripts/check_site_cards.py`。

終わりの条件: 設計書 §9 の handler-level のテスト・UI スナップショット・公開文書の項目がそろっていること。

## 3. 段の終わりの報告

- 変えたファイルと要点、設計書から外れた点 (あれば理由と、設計担当へ返した判断)。
- 流してほしいテストの filter (段 B は全件も)。
- 未解決の点。**「レビュー済み」「ACCEPT」とは書かない。**

## 4. 設計担当がこの後にすること (実装担当の作業ではない)

- 段ごとの独立レビュー (別の Sol / xhigh)、ビルドとテスト (共有の runner)、設計書 §10 の記録。
- Release の資産の作成と `mangajanai-model-v1` の公開 (利用者の承認の後、公開担当)。元のアーカイブは
  `G:\home\mimageviewer-mangajanai-assets\v1\download\` に取得済み (sha256 一致)。
- 利用者の実機確認 (開発機の dev-runtime と、サブ PC のインストーラ版)。
