# §1.1159 環境設定「現在動作中」の表示を TensorRT のワーカーの状態に合わせる (設計, 2026-12-18)

正本は [next-release-backlog.md の §1.1159](next-release-backlog.md)。利用者の決定 (統括経由、2026-12-18):「1159もv6.4に入れてください。」

## 1. 今の作りと問題 (コードから)

- 「AI バックエンド」のページの「現在動作中:」の行は、`PreferencesState::trt_worker_active` (= `TrtWorkerSnapshot::is_attached()`) だけで決まる
  (`src/ui_dialogs/preferences/pages.rs` の `page_ai_backend`)。つながっていれば「TensorRT (ワーカー稼働中)」、それ以外は「DirectML」。
  df64aa517 からで、v6.3.0 にもある。
- 値は環境設定を開いたとき (`PreferencesState::refresh_for_open` 相当の取得) と、描画のたびに `lifecycle.snapshot()` から取り直している
  (`src/ui_dialogs/preferences.rs` の `state.trt_worker_active = lifecycle.snapshot().is_attached();`)。
- TensorRT を保存したまま起動すると、owner は `Eligible` で待ち、最初の対象の AI 処理で起動する
  (`configure_at_app_start`、[tensorrt-worker-lifecycle-plan §3.1・§4.1](tensorrt-worker-lifecycle-plan.md))。
  最初の要求は起動を待ってから TensorRT で処理する (更新履歴の既存の修正、`route_or_begin` の待ち)。
  そのため、起動から最初の拡大までの間、実際には TensorRT で処理されるのに「DirectML」と出る (サブ PC の Claude の観測、§1.1122)。

## 2. 変えること

「現在動作中:」の行を、保存済みのバックエンドの owner の段階 (`TrtWorkerPhase`) から決める。純粋な関数 1 つにまとめ、描画はその結果を出すだけにする。

| 条件 (上から順に判定) | 表示 |
| --- | --- |
| 下書きで TensorRT を選び、パックが未導入 (今の `trt_unavailable`) | 今のまま「現在動作中: DirectML」+ 橙の「(パックが未インストールのため TensorRT は使用されません)」 |
| `Attached` | 今のまま「現在動作中: TensorRT (ワーカー稼働中)」 |
| `Starting` | 「現在動作中: TensorRT (起動中)」 |
| `Eligible` で、パックが導入済み (組み込みエンジンの組に依存しない) | 「現在動作中: TensorRT (対応する AI 処理のときに起動します)」 |
| それ以外 (`Disabled`・`Failed`・`Eligible` でパック未導入) | 今のまま「現在動作中: DirectML」 |

- 「(OK を押すと反映、再起動不要)」は今のまま、下書きと保存済みのバックエンドが違うときに足す (行の表示は保存済みの側の今の状態を表す)。
- 更新の案内・ファイル不足の案内 (`trt_pack_update_message`) は今のまま、別の行に出す。
  白黒漫画モデルの TensorRT エンジンは組み込みの組とは別に判定するので、組み込みエンジンが 0 でも起動し得る。
  対象外のモデルだけを使うと `Eligible` のままなので、起動前の文言は「対応する AI 処理」に限定する。
- `Failed` は今のまま「DirectML」。失敗の理由は既存の通知バナーが示す。
- 状態を持つのは今と同じ所だけ。`trt_worker_active: bool` を `TrtWorkerPhase` を持つ欄に置き換える (または並べる) かは実装で決めてよいが、
  取り直す場所は既存の 3 か所 (開いたとき・描画のたび・取得/更新成功時、§6 の実装調査で確認) から増やさない。UI スレッドで新しい I/O をしない。

### 使われずに止まったとき

**§1.1308 で変わった**: AI を 5 分使わないとき、またはトレイに入れたときに `Attached` → `Eligible` へ戻る遷移ができた。
表示は「対応する AI 処理のときに起動します」に戻る。開いたままの画面のため、この遷移のときだけ再描画を 1 回頼む
([設計](ai-idle-release-1308-plan.md) §3・§5)。以下は §1.1159 の時点の記録。

owner に「使われないので止める」遷移は無い (`trt_worker_lifecycle.rs` / `trt_worker_pool.rs` に idle の停止は無い。コードから)。
`Attached` から外れるのは、バックエンドの切り替え・パックの削除・推論中の停止 (`InferDeathRetry` で `Starting` → `Attached` か `Failed`)・終了だけで、
どれも上の表のどれかに落ちる。描画のたびに取り直し、AI バックエンドのページを表示していて
`Starting` の間だけ 100 ms 後の再描画を予約することで、入力が無くても起動の成功・失敗後の表示へ進む。
owner の遷移自体は egui の再描画を起こさないため、この予約で表示の追従を保つ。静止状態には追加しない。

## 3. 状態の組み合わせを減らす検討

- 表示だけの変更で、新しい状態・非同期の経路は足さない。判定は既にある 4 つの値 (下書きの選択・保存済みの選択・パックの導入・owner の段階) から
  1 つの関数で出す。表示の分岐を 1 か所にまとめることで、描画の側に条件を散らさない。
- まれな失敗は割り切り (既存のログと通知のまま)。

## 4. テスト

- 判定の関数の表テスト: 上の表の行すべてと、`Eligible` × (エンジンの組 未取得 / 使える種類あり / 0)、`Disabled`、`Failed`、下書きと保存済みが違うとき。
- 描画のテスト (egui_kittest): `Eligible` と `Starting` で、行の文言が出ること (`get_by_label` 等)。
- 未導入時は DirectML と橙の注記を表示し、変更待ちの注記を出さないこと。再描画判定は AI バックエンドのページ × `Starting` のときだけ true となること。
- 見た目のテスト (`gpu_tests`、既存の `trt_stage2c_*` と同じ形): `Eligible` (light) と `Starting` (dark) の 2 枚。

## 5. 文書

- マニュアル `htdocs/mimageviewer/manual/settings.html` の「バックエンド」の行に、「現在動作中」の表示の意味を 1 文で足す
  (TensorRT を選んで起動した直後は、対応するモデルを初めて使うときに TensorRT を起動する)。版の説明と実装の用語は書かない。
- この設計書と backlog §1.1159 の状態を更新する。

## 6. 実装 (2026-12-18)

状態: 実装済み・独立レビュー ACCEPT (Astra r2、2026-12-18)。master に取り込み済み (9f9e1915c)。サブ PC の実機確認で画面は期待どおり (2026-12-19、下の「実機確認」)。r1 の指摘 (文言を対応する処理に限る・エンジン 0 の特例の撤去・起動中の再描画) は 404cc102a で対応。r2 の P3 (設定の検索結果の表示中も起動中なら再描画を予約する) は、起動の終わりで止まるため採らない。
今回の対応後のテストと、文言変更に伴う PNG 再生成・比較は設計担当が行う。

- `src/ui_dialogs/preferences/pages.rs`: 純粋な `trt_current_backend_label` で行と注記を決め、
  `draw_trt_current_backend` を `page_ai_backend` と描画・見た目のテストで共有する。
  `trt_1159_current_backend_tests` に表テスト (104 条件)、描画テスト 4 件、
  `gpu_tests` に `trt_1159_eligible_light` / `trt_1159_starting_dark` の定義を追加した。
  見た目の代表は下書きも TensorRT とし、変更待ちの注記を出さない。
  描画テストは下書き DirectML の注記あり 2 件を維持し、下書き TensorRT の注記なしを
  `trt_1159_saved_tensorrt_has_no_pending_note` で Eligible / Starting の両方について検査する。
  レビュー対応で起動前を「対応する AI 処理」に限定し、組み込みエンジン 0 の特例を撤去。
  `trt_1159_unavailable_pack_shows_warning_without_pending_note` で未導入時の注記も検査する。
- `src/ui_dialogs/preferences.rs`: `PreferencesState::trt_worker_active` を `trt_worker_phase` に置換。
  `enrich_for_display` と `show_preferences_dialog` の投影、`uninstall_trt_pack_now` の削除時の値、既存テストを更新した。
  `src/app/tests.rs` の既存テストも段階の値へ合わせた。
  レビュー対応で `trt_current_backend_needs_repaint` とその表テストを追加し、AI バックエンドのページ × Starting の間だけ 100 ms 後の再描画を予約する。
- `src/ui_dialogs/trt_install.rs`: `apply_trt_install_success` の既存投影も段階へ置換した。
  設計時の「取得は 2 か所」とは異なり、この取得・更新成功時の経路が既にあるため、実際は 3 か所。
  既存の更新タイミングを保ち、状態の再取得・I/O・待ち・再試行は増やしていない。
- `htdocs/mimageviewer/manual/settings.html`: 「バックエンド」の行に、起動直後の待機表示の説明を追加した。
- 段階の対応、初回要求の起動待ち、idle 停止が無いことは既存コードで確認。
  実装担当は今回も cargo・ビルド・テスト・PNG 生成・補助レビュー・コミットを依頼に従い実行していない。
  設計担当が lib (`--features dev-tools`) の `test(trt_1159)` と既存の関連回帰を実行し、
  `test(trt_1159) & test(::gpu_tests::)` の 2 枚を `UPDATE_SNAPSHOTS=1` で生成・目視後、通常比較する。

## 実機確認 (サブ PC、2026-12-19)

観測: サブ PC の Claude (RTX 4060 Ti、ドライバ 610.88、master cf91a20cd の dev-runtime)。依頼文は `C:\home\mimageviewer-subpc\v640o\1159\brief-subpc-1159.md`、報告・写真・ログは同じフォルダの `results\` (`report-1159.md`)。

- 画面の 15 行はすべて期待どおり (サブ PC の Claude が写真で確認)。
  - 起動し直した直後 (画像を開く前): 「現在動作中: TensorRT (対応する AI 処理のときに起動します)」、補足なし。
  - その状態で DirectML を押しただけ: 同じ行に水色の「(OK を押すと反映、再起動不要)」。TensorRT に戻すと補足は消えた。
  - 「高速汎用」で拡大した後: 「現在動作中: TensorRT (ワーカー稼働中)」。
  - DirectML を保存した後、DirectML のまま起動し直した後、パック無しの DirectML: どれも「現在動作中: DirectML」、補足なし。
  - パック未導入で TensorRT を押しただけ: 「現在動作中: DirectML」とオレンジの「(パックが未インストールのため TensorRT は使用されません)」。取得の直後は「TensorRT (ワーカー稼働中)」。
- ログ (サブ PC の Claude が抜き出しから読んだ): 取得の直後は `cause=PackInstalled`。起動し直した後は、環境設定を開いただけでは `lifecycle start` が出ず、「高速汎用」を押した直後 (最初の `Upscale complete` の前) に `cause=LazyDemand` → `attached` (約 0.08 秒)。拡大は `route=trt, model=realesr_general_v3`。DirectML のまま起動し直した後とパック無しでは `lifecycle start` は無い。`TRT worker failed`・`trt_fallback`・`ERROR`・`panic` は無い。
- 「起動中」の表示は見ていない (約 0.08 秒で、その間は環境設定を開いていない)。表テストと描画テスト・見た目のテストで扱う。

### 期待と違った 1 点: DirectML に変えた後の拡大が保持結果の再利用になった

DirectML に変えて OK した後、同じ画像を開き直して「高速汎用」を押しても `route=dml` の `Upscale complete` は出なかった。TensorRT のときに保存した結果が `Retained final AI hit` で再利用された (2 回)。画面に崩れは無い。

判断 (§1.1159 の担当、コードから): **コードどおりの動きで、§1.1159 の不具合ではない。**

- 保持結果の鍵 `RetainedFinalAiKey` (`src/app.rs` 11701、`retained_final_ai_key_for` 97299) は、RAW の元データ・ページの鍵・寸法・補正と AI の設定のハッシュ・背景だけで、バックエンドを含まない。
- `apply_ai_backend_change` (`src/app.rs` 91892) は worker の owner の `select_backend` を呼ぶだけで、`ai_upscale_cache`・`final_ai_cache`・`retained_final_ai_cache` を失効させない。AI 利用範囲の変更 (`apply_ai_feature_mode_change` 91851) と処理サイズ上限の変更 (`apply_ai_size_limit_change` 91871) は全部を失効させており、扱いが違う。
- この扱いはホットリロード化 (df64aa517、2026-04-28) から変わっておらず、出荷済み。バックエンドは同じモデルの計算の場所を変えるだけで、結果は同じ画像として扱っている。§1.1159 はこの経路に触れていない。
- 設計書に明文の決定は見つからない。「バックエンドを変えたら AI の結果を作り直す」にするかは別の判断で、今は起票しない (作り直すと、画像を開き直すたびに同じ結果を計算し直す費用がかかる)。 利用者決定 (2026-12-19): 今のまま (バックエンドを変えても AI の結果は作り直さない)。利用者の言葉「今のまま」。
