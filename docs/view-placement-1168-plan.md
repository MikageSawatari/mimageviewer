# §1.1168 `--view` の窓の大きさ・位置を次回に戻す (F12 の窓と共有) — 設計

- 状態: 設計 (2026-12-21、ClaudeCode Opus 5.5)。実装 = Codex GPT-6.1 Sol / high、レビュー = GPT-6.3 Astra / high + agy。
- 発端: 5ch >>224 の要望。`--view` で開いた閲覧の窓の大きさを変えても、次に開くと元の大きさに戻る。
- 利用者の決定 (12-21、統括経由): 案 A「F12 の窓と共有」。[§1.463 の設計](return-to-caller-463-plan.md) §14 Q4 の
  「保存しない」を、同表の「ほかの案: F12 の窓の位置として保存する」に改める。新しい保存先は作らない。
- 対象外: ブラウザ連携の窓 (`--browser-view`、ページの位置を毎回渡すもの) は今までどおり保存しない。

## 1. 今の作り (コードで確認)

- `--view` とブラウザ連携は、どちらも `DetachedWindowPurpose::BrowserView` (`src/app/detached_window_manager.rs:34`)。
  コメントのとおり「placement は生成時の値で、用途の違いではない」。
- 違いは要求の `ViewerOpenIntent::ExternalView { placement, main_return }` の `placement` だけ
  (`--view` は `None`、ブラウザ連携は `Some`。`src/app/external_open.rs`、`src/single_instance/browser_view.rs`)。
  採用時に `DetachedWindowSeed::for_adoption` (`src/app/browser_presentation.rs`) が seed に写す。
- `install_detached_window_seed` は `seed.placement` が `Some` のときだけ runtime の placement を設定する。
  使えない値なら F12 の保存位置に置き換える。`None` なら既存の経路で F12 の保存位置から開く。
- 閉じるときの保存は 1 か所だけ: `remove_detached_window_runtime_inner` (`src/app.rs`) が、
  `owner.policy().save_placement` のときに runtime の placement を `settings.detached_viewer_window_physical_placement` へ書く。
  `save_placement` は `purpose == Normal` (`src/app/detached_close.rs:63`)。
- `PhysicalWindowPlacement` は `outer` と `maximized` を持つ。最大化の状態は同じ値で保存・復元される。

## 2. 変更

1. 生成時の事実「位置を指定されたか」を runtime に持たせる。値は seed の `placement.is_some()` から作り、
   `purpose` / `main_return` と同じく生成時に固定する (host の作り直し・park・F11 で変えない)。
   型は bool ではなく小さな enum (例: `DetachedPlacementOrigin { Saved, Requested }`) にして、
   seed と runtime と `DetachedCloseOwner` で同じ値を運ぶ。用途 (`DetachedWindowPurpose`) の値は足さない。
   - 憲法 §2-3 (App に detached 用の bool / Option を足さない): runtime と close owner に足すので該当しない。
   - 憲法 §2-4 (placement の新しい保存先・同期経路を作らない): 保存先は既存の 1 つ、保存の実行も既存の 1 か所のまま。
     変わるのは「その 1 か所で保存するか」の判定だけ。
2. `DetachedCloseOwner::policy()` の `save_placement` を次にする。
   - `Normal` → 保存する (今まで通り)。
   - `BrowserView` で位置の指定が無い (`--view`) → 保存する (新しい挙動)。
   - `BrowserView` で位置の指定がある (ブラウザ連携) → 保存しない (今まで通り)。
   指定された位置が使えずに F12 の保存位置へ置き換えた場合も「指定があった」として保存しない
   (問うているのは「どこから来た窓か」で、「実際どこに出たか」ではない)。
3. 閉じる理由 (`ViewerCloseCause`) による違いは足さない。今の `Normal` と同じく、保存の判定は用途と生成時の事実だけで決める。
4. 同じ window id を別の要求で使い回す場合 (`create_with_purpose` の `Occupied`): 今は `(purpose, main_return)` の
   不一致を契約違反として扱っている。新しい値も生成時の値なので、同じ照合に含める
   (`--view` の窓へブラウザ連携の要求が同じ id で入ることは無い前提。実装で、使い回しの経路があるかを確かめて報告する)。

## 3. 状態の組み合わせを減らす検討

- 用途を `View` と `BrowserView` に分ける案: F12 の拒否・focus の方針・復帰の持ち主など、用途で分岐している箇所が
  全部 2 通りになる。違うのは保存だけなので採らない。
- 「閉じるときに今の placement が指定値と同じなら保存しない」のような比較: 実行時の状態で挙動が変わり、
  利用者がブラウザ連携の窓を動かした場合の扱いも曖昧になる。生成時の事実 1 つで決める。
- まれな失敗 (設定の保存失敗など) は既定の割り切り (今の F12 の窓と同じ経路なので追加の処理は無い)。

## 4. テスト (handler-level)

- `--view` (`ExternalView { placement: None }`) で開いた窓を利用者が閉じると、runtime の placement が
  `detached_viewer_window_physical_placement` に入る。
- ブラウザ連携 (`placement: Some`) の窓では入らない (保存済みの値が変わらない)。
- 最大化 (`maximized: true`) の placement も同じ扱い (`--view` は保存され、ブラウザ連携は保存されない)。
- 生成時の値が host の作り直し・F11 で変わらない (既存の purpose のテストと同じ形があれば同じ所に)。
- 既存の `save_placement` のテスト (BrowserView は保存しない) は、ブラウザ連携の場合へ直す。弱めない。

## 5. 文書

- [§1.463 の設計](return-to-caller-463-plan.md) の §5 付近の「位置の保存」と §14 Q4 の行に、12-21 の決定で改めたことを書く。
- [architecture-overview](architecture-overview.md) の「BrowserView は位置を保存せず」を、指定のある窓だけに直す。
- マニュアル `external-tools.html` の「この窓の位置は保存しません」を直す。`browser-integration.html` の
  「この窓の位置は、通常の F12 の別ウィンドウの保存位置を上書きしません」はブラウザ連携の窓なのでそのまま。
- 更新履歴の 1 行 (案): 「ほかのアプリから開いた閲覧の窓 (`--view`) の大きさと位置を覚え、次に開くときに戻すようにしました。
  通常の別ウィンドウ (F12) と同じ保存位置を使います。」
- [detached-rework-plan](detached-rework-plan.md) §11 に、触れた範囲と構造的修正である理由、レビューの合意を記録する。

## 6. 記録

2026-12-21 (実装時点): 実装済み、コンパイル・テスト・独立レビューは未実施。`DetachedPlacementOrigin` を seed → runtime → close owner に保持し、媒体→静止画の窓交換にも引き継ぐ。設計 §1 の前提はコードと一致した。調査・テストと共有 runner への引き継ぎは [実装報告](view-placement-1168-implementation.md) を参照。

2026-12-21 (レビューと検証、設計担当):
- 実装の独立レビュー (GPT-6.3 Astra / high、read-only): 1 回目 (`72e37692c`) は ACCEPT、凍結ルールに AGREE。P3 2 件
  (テストの `moved` の大きさが保存値と同じ、architecture-overview の旧い意図の名前) を Sol が `8bc8c6ff0` で直し、2 回目も ACCEPT・AGREE。
  同じ id に別の seed が来て新しく契約違反になる本番の経路は無い、未起動からの `--view` でも placement は設定の保存まで届く、との確認あり。
- agy の第 3 の意見 (gemini-4-neon-high、約 3.7 分): ACCEPT、P3 2 件。1 件目 (F12 の窓に位置の指定がある seed と既定の生成が混ざると照合で止まり得る) は、
  既定の生成が照合しない `or_insert_with` のため今の本番に経路が無い潜在の指摘で直さない。2 件目 (交換時の引き継ぎと利用者以外の閉じ方を検査していない) は誤り
  (`section1463_media_exchange_transfers_current_purpose_and_return_before_new_runtime_creation` と `browser818_close_policy_table_covers_every_purpose_and_typed_cause` で検査済み)。
- 関連 nextest (`8bc8c6ff0`): 641 件のうち 640 件成功。失敗 1 件は master の §1.1079 (`list_video_preview_handler_tests.rs` の `add_plugin` が一覧に未登録) で無関係、統括へ報告。
- 実機は未確認 (利用者の確認用に build-dev を用意する)。
