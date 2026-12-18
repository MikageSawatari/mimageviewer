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
| `Eligible` で、パックが導入済み、組み込みのエンジンの組がまだ分からないか、使える種類が 1 つ以上 | 「現在動作中: TensorRT (最初の AI 処理のときに起動します)」 |
| それ以外 (`Disabled`・`Failed`・`Eligible` で使える組み込みのエンジンが 0) | 今のまま「現在動作中: DirectML」 |

- 「(OK を押すと反映、再起動不要)」は今のまま、下書きと保存済みのバックエンドが違うときに足す (行の表示は保存済みの側の今の状態を表す)。
- 更新の案内・ファイル不足の案内 (`trt_pack_update_message`) は今のまま、別の行に出す。前のパック (`engine_set` なし) でも 5 種は TensorRT で動くので、
  案内が出ていても行は owner の段階どおりに出す。使える組み込みのエンジンが 0 のときだけ「DirectML」にする
  (この場合はどの組み込みモデルも DirectML で処理される。ファイル不足の案内がその理由を示す)。
- `Failed` は今のまま「DirectML」。失敗の理由は既存の通知バナーが示す。
- 状態を持つのは今と同じ所だけ。`trt_worker_active: bool` を `TrtWorkerPhase` を持つ欄に置き換える (または並べる) かは実装で決めてよいが、
  取り直す場所は今の 2 か所 (開いたとき・描画のたび) から増やさない。UI スレッドで新しい I/O をしない。

### 使われずに止まったとき

owner に「使われないので止める」遷移は無い (`trt_worker_lifecycle.rs` / `trt_worker_pool.rs` に idle の停止は無い。コードから)。
`Attached` から外れるのは、バックエンドの切り替え・パックの削除・推論中の停止 (`InferDeathRetry` で `Starting` → `Attached` か `Failed`)・終了だけで、
どれも上の表のどれかに落ちる。描画のたびに取り直すので、段階が変わればその場で表示も変わる。

## 3. 状態の組み合わせを減らす検討

- 表示だけの変更で、新しい状態・非同期の経路は足さない。判定は既にある 4 つの値 (下書きの選択・保存済みの選択・パックの導入・owner の段階、とエンジンの組) から
  1 つの関数で出す。表示の分岐を 1 か所にまとめることで、描画の側に条件を散らさない。
- まれな失敗は割り切り (既存のログと通知のまま)。

## 4. テスト

- 判定の関数の表テスト: 上の表の行すべてと、`Eligible` × (エンジンの組 未取得 / 使える種類あり / 0)、`Disabled`、`Failed`、下書きと保存済みが違うとき。
- 描画のテスト (egui_kittest): `Eligible` と `Starting` で、行の文言が出ること (`get_by_label` 等)。
- 見た目のテスト (`gpu_tests`、既存の `trt_stage2c_*` と同じ形): `Eligible` (light) と `Starting` (dark) の 2 枚。

## 5. 文書

- マニュアル `htdocs/mimageviewer/manual/settings.html` の「バックエンド」の行に、「現在動作中」の表示の意味を 1 文で足す
  (TensorRT を選んで起動した直後は、最初の AI 処理のときに TensorRT を起動する)。版の説明と実装の用語は書かない。
- この設計書と backlog §1.1159 の状態を更新する。

## 6. 実装 (2026-12-18)

- `src/ui_dialogs/preferences/pages.rs`: 純粋な `trt_current_backend_label` で行と注記を決め、
  `draw_trt_current_backend` を `page_ai_backend` と描画・見た目のテストで共有する。
  `trt_1159_current_backend_tests` に表テスト (104 条件)、描画テスト 3 件、
  `gpu_tests` に `trt_1159_eligible_light` / `trt_1159_starting_dark` の定義を追加した。
  見た目の代表は下書きも TensorRT とし、変更待ちの注記を出さない。
  描画テストは下書き DirectML の注記あり 2 件を維持し、下書き TensorRT の注記なしを
  `trt_1159_saved_tensorrt_has_no_pending_note` で Eligible / Starting の両方について検査する。
- `src/ui_dialogs/preferences.rs`: `PreferencesState::trt_worker_active` を `trt_worker_phase` に置換。
  `enrich_for_display` と `show_preferences_dialog` の投影、`uninstall_trt_pack_now` の削除時の値、既存テストを更新した。
  `src/app/tests.rs` の既存テストも段階の値へ合わせた。
- `src/ui_dialogs/trt_install.rs`: `apply_trt_install_success` の既存投影も段階へ置換した。
  設計時の「取得は 2 か所」とは異なり、この取得・更新成功時の経路が既にあるため、実際は 3 か所。
  既存の更新タイミングを保ち、状態の再取得・I/O・待ち・再試行は増やしていない。
- `htdocs/mimageviewer/manual/settings.html`: 「バックエンド」の行に、起動直後の待機表示の説明を追加した。
- 段階の対応、初回要求の起動待ち、idle 停止が無いことは既存コードで確認。
  cargo・ビルド・テスト・PNG 生成・補助レビュー・コミットは依頼に従い未実施。
  設計担当が lib (`--features dev-tools`) の `test(trt_1159)` と既存の関連回帰を実行し、
  `test(trt_1159) & test(::gpu_tests::)` の 2 枚を `UPDATE_SNAPSHOTS=1` で生成・目視後、通常比較する。
