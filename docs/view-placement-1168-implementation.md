# §1.1168 実装報告 (2026-12-21)

対象: `claude/view-placement-1168`、基点 `28311e504068fa65835aaa494d11d6b0cc7db0ce`。
実装済み。共有 runner の初回 lib ビルドはコンパイルエラーで停止 (設計担当報告)。独立レビュー 1 回目は ACCEPT・凍結ルールにも同意との利用者報告を受領。P3 2 件とマニュアル文言を修正した今回差分のビルド・テスト・再レビューは未実施。

## 変更したファイル

- `src/app/detached_window_manager.rs`: `DetachedPlacementOrigin { Saved, Requested }` を追加。runtime の生成時に固定し、getter のみ公開。Occupied の契約照合と conflict の既存値／要求値にも追加。
- `src/app/browser_presentation.rs`: `normal` と `for_adoption` が `placement.is_some()` から origin を決め、seed から runtime へ渡す。使えない指定位置を保存位置へ置き換えても Requested を保持する。
- `src/app/detached_close.rs`: close owner へ origin を捕捉し、Normal または BrowserView/Saved を保存対象にした。focus と閉じる理由の扱いは変更していない。
- `src/app.rs`: 独立メディア→静止画の窓交換で、purpose／main_return とともに origin を新しい seed へ引き継ぐ。
- `src/app/browser818_close_tests.rs`: ExternalView の seed を通す fixture と、下記の保存・契約・ライフサイクル回帰。
- `src/app/browser818_presentation_tests.rs`: 指定位置が無効でも Requested を保持する検査と、既存 fixture の生成引数更新。
- `src/app/section1463_tests.rs`: 直接メディアの採用・媒体→静止画交換で origin の保持を検査。既存 fixture の生成引数更新。
- `src/app/external_view_dialog.rs`、`src/app/gamepad_input.rs`、`src/app/native_video.rs`、`src/app/operation_script_runtime/tests.rs`、`src/app/operation_script_runtime/tests/script_927.rs`、`src/app/presentation_transition.rs`、`src/app/tests.rs`、`src/app/tests/section1129_main_dialog_from_viewer.rs`、`src/app/viewport_retirement.rs`: 生成 API／close owner の既存テスト fixture に引数／フィールドを追加。既存の検査は維持。
- `docs/return-to-caller-463-plan.md`: 位置の保存と §14 Q4 に 12-21 の決定を反映。
- `docs/architecture-overview.md`、`htdocs/mimageviewer/manual/external-tools.html`: 保存対象の説明を更新。
- `docs/detached-rework-plan.md` §11、`docs/view-placement-1168-plan.md` §6: 変更範囲・判断・未検証の状態を記録。
- この実装報告。

## 設計 §1 の前提確認

編集前に一致を確認した。

- `--view` とブラウザ連携はいずれも BrowserView。用途の値は追加していない。
- `--view` は `ExternalViewReceived { placement: None }` から採用後の `ExternalView { placement: None }` へ進む。ブラウザ連携は IPC の位置指定を Some で渡す。
- seed の Some は install 時に検証し、使えない指定位置なら F12 の保存位置へ置換する。None は既存の保存位置から開く経路を使う。
- runtime の位置を設定へ保存する終了処理は `remove_detached_window_runtime_inner` の一か所。変更前の policy は `purpose == Normal`。
- `PhysicalWindowPlacement` は outer と maximized を含む。

## 同じ ID を別の要求で使い回す経路

調べた本番経路では、新しい外部要求が既存 ID の生成属性を書き換える経路は見つからなかった。
外部要求は `prepare_browser_overlay_open` によって旧連動窓を終了し、独立窓は既存の park／close を経て、新しい窓を割り当てる。
`ensure_detached_viewer_window_id_with_seed` は同じ reader の再表示・内容の再読み込みでは既存 ID を返すが、再生成の契約照合を呼んで属性を書き換えるものではない。
独立メディア→静止画の交換は `replace_mounted_detached_window_binding` で新しい ID を割り当て、旧 runtime の生成属性を引き継ぐ。
同じ ID への明示的な二度目の生成では、従来の purpose／main_return に加えて origin の不一致も契約違反として返す。要求による placement の設定より前に拒否するため、既存 runtime の位置も変更しない。

## 未起動からの `--view` と設定保存

ソースの経路確認では、閉じた placement は設定保存まで届く。実行による確認ではない。

1. runtime を除去するときに、close owner の保存方針で `settings.detached_viewer_window_physical_placement` へ転記する。
2. `apply_detached_close_batch` の NotRunning は、条件を満たす場合に HideToTray、それ以外に Minimize を選ぶ。NotRunning 自体による終了命令はない。
3. HideToTray は `hide_to_tray` → `persist_window_state_and_flush(ProcessKeepsRunning)` → `settings.save()` と進む。
4. Minimize はその時点で設定を保存しないが、転記済みの値を保持する。後の通常の設定保存、または `on_exit` → `on_exit_inner` → `persist_window_state_and_flush(ProcessIsStopping)` → `settings.save()` に渡る。

Normal の窓も除去時は設定への転記だけで、終了時は同じ保存処理を使う。新しい保存処理・待機・再試行は追加していない。既存の設定保存抑止・保存失敗の扱いも同じ。

## 追加・修正したテスト

- 新規 `section1168_external_view_user_close_saves_only_unspecified_placement_including_maximized`: 実際の `ExternalView` の None／Some から seed を作り、Esc／×の双方で、通常位置／最大化位置の保存とブラウザ連携の以前の保存値の保持を検査。外部窓から main への focus が出ないことも検査。
- 新規 `section1168_creation_rejects_changed_placement_origin_without_mutation`: 同一生成属性の再生成は許可し、origin だけ異なる要求を双方向で拒否。既存の origin と位置が不変であることを検査。
- 改名 `browser818_close_policy_browser_integration_esc_and_x_keep_owner_after_removal` (旧 `browser818_close_policy_esc_and_x_keep_owner_after_early_runtime_removal`): 「BrowserView は保存しない」を位置指定のあるブラウザ連携へ限定するため、fixture を Some の ExternalView seed から作るよう変更。Normal の保存と既存の終了・focus の検査を維持。
- 改名 `browser818_close_policy_browser_integration_replacement_saves_only_normal_and_skips_focus` (旧 `browser818_close_policy_browser_replacement_saves_only_normal_and_skips_focus`): 同じ理由でブラウザ連携の条件を明確化。置換終了での保存値と focus の検査を維持。
- 改名・拡張 `browser818_close_policy_f11_host_recreation_and_park_keep_creation_facts_and_saved_position` (旧 `browser818_close_policy_f11_round_trip_and_park_keep_purpose_and_saved_position`): Normal／位置指定なしの外部窓／ブラウザ連携を通し、host の clear→再登録で incarnation が変わっても origin を保持すること、F11 の往復・park／resume でも保持すること、閉じた後の保存値を検査。
- 拡張 `browser818_close_policy_table_covers_every_purpose_and_typed_cause`: 全用途・全 close cause に両 origin を追加。閉じる理由で保存可否が変わらないこと、従来の focus 方針を検査。
- 拡張 `browser818_presentation_loading_seed_and_invalid_positions_use_existing_fallback`: 無効指定の置換後も Requested であることを検査。
- 拡張 `section1463_media_direct_adoption_forces_detached_for_every_window_preference`: 実際の要求である None の origin が Saved であることを検査。
- 拡張 `section1463_media_exchange_transfers_current_purpose_and_return_before_new_runtime_creation`: None／Some に応じた origin と媒体交換時の引き継ぎを検査。

そのほかのブラウザ終了テストも、共通 fixture を通して指定ありの条件を明示した。保存値・focus・兄弟 context の不変性などの検査は削除していない。

## 設計との差・検証と引き継ぎ

設計からの仕様変更はない。媒体→静止画交換時の引き継ぎも、生成時の事実を窓の作り直しで変えない不変条件を満たすために実装した。
指示どおり cargo (fmt／nextest を含む)、ビルド、テスト、コミット、ブランチ操作、他 agent への依頼は一切実行していない。
整形は cargo を介さず `rustfmt --edition 2024 --config skip_children=true` を変更 Rust ファイルへ実行した。`git diff --check` は成功。これはコンパイル・型検査・テスト成功の証拠ではない。
vendor、snapshot PNG、browser-integration.html、更新履歴は変更していない。実機用バイナリも作っていない。

設計担当が共有 runner で最初に流す nextest filter:

```text
test(section1168_) | test(browser818_) | test(section1463_) | test(section1119_)
```

生成 API／close owner の fixture 更新を含む関連回帰の filter:

```text
test(section1129_) | test(operation_script_runtime) | test(script_927_) | test(gamepad) | test(plain_snapshot_command_sync_main_mount_executes_exactly_once) | test(detached_window_manager)
```

共有 runner で型検査・上記回帰・整形確認を行い、必要な既存 gate と実機確認は設計担当が判断する。初回引き継ぎ時点では独立レビュー結果は未受領。

## 実装 2 回目: E0425 の修正

- `section1463_media_direct_adoption_forces_detached_for_every_window_preference` に誤って追加した未定義の `browser` 参照を修正。既存の要求 `adopted(MainReturn::Minimize)` は位置指定が None のため、このテストは Saved だけを検査する方を選んだ。ウィンドウ設定の既存の組み合わせは維持し、Some は `section1168_` のテストに任せる。
- `native_video.rs` の master 側の問題には触れていない。cargo・ビルド・テスト・コミット・他 agent への依頼は実行していない。修正後のコンパイル確認は共有 runner 待ち。
- 再実行用 nextest filter: `test(section1463_media_direct_adoption_forces_detached_for_every_window_preference) | test(section1168_)`。

## 実装 3 回目: 独立レビュー P3 への対応

- P3-1: `browser818_close_tests.rs` の共通 fixture を、位置に加えて幅 +40 px・高さ +24 px も変わる `moved` に変更。寸法が異なることも明示検査し、構造体全体の `assert_eq!` は維持。全利用箇所をソースで確認し、終了・置換・Remote・F12 は同じ `moved` 全体を期待し、F11 は host geometry にも `moved.outer` を渡しているため、旧寸法への依存は見つからなかった。実行による確認は未実施。
- P3-2: `architecture-overview.md` の旧 `BrowserOverlay` を現行の `Preferences` / `ExternalViewReceived` / `ExternalView` に修正。採用時に `main_return` を確定し、位置指定の None / Some を保つことを追記。
- `external-tools.html` に最大化の状態も覚えることを明記。`native_video.rs` は変更していない。
- `git diff --check` は成功。cargo・ビルド・テスト・コミット・ブランチ操作・他 agent への依頼は実行していない。共有 runner の再実行用 filter: `test(browser818_close_tests) | test(section1168_)`。
