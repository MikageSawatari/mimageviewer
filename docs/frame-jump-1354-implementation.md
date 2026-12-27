# §1.1354 3 段目の実装引き継ぎ

小・中・大の設定（既定 5・10・30、使用時に 1〜300 へ丸める）と、既定キーなしの 6 操作を追加した。読み込みと使用では保存済みの値を書き換えない。環境設定の欄は相対シークの欄と同じで、範囲外の値は開いた時に、実際に使われる数 (1 または 300) へ直る。範囲外の値は画面でも取り込みでも作れない。1 フレーム操作と複数フレーム操作のキーが重なる場合は、同じフレームに押下と反復が届いても 1 フレーム操作を優先する。フレーム移動を受けたフレームでは、別のキーによる秒シークも抑止する。新しい項目なので移行処理はない。各入力の動きをそろえる判断は K1 による。

テストは未実行。コンパイル・実動画・実機・画像の比較も未確認。cargo の使用は fmt のみ。製品 exe の起動、git add・commit・push、サブエージェントの使用は行っていない。

## 変更ファイルと理由

| ファイル | 変更 |
| --- | --- |
| `src/settings.rs` | 3 項目、既定・範囲定数、単一の枚数解決関数。既定・欠落・丸め・DB 保存と再読込のテスト |
| `src/settings_transfer.rs` | 書き出し・読み込み・MCP の表・アンカーを共通ポリシーへ登録。範囲拒否、全項目の変更用データ、数値の検査表、件数を更新 |
| `src/settings_transfer/stage1.rs` | 書き出し・アンカー対応・MCP 行の件数を更新 |
| `src/ui_dialogs/preferences/pages.rs` | 相対シークの下に設定欄。実際の部品をテストと共用 |
| `src/ui_dialogs/preferences/search_index.rs` | 設定検索と 4 つの別名、検索テスト |
| `src/app/tests/dialog_stability/cases_preferences.rs` | 小・中・大の追加欄を登録。相対シークの同名欄と occurrence で区別 |
| `src/ui_dialogs/preferences/operation_customize_commit_tests.rs` | 実部品の編集→OK→保存→割り当て操作の方向・枚数のテスト |
| `src/keymap.rs` | enum・ALL_ACTIONS・表示・ini・分類・context・trigger・既定キー、方向と段階の対応、往復テスト |
| `src/assigned_route.rs` | 動画画面と VideoOnly 条件を登録。新しい RingActionId は作らない |
| `src/app/assigned_video_action.rs` | native の共通実行と反復許可 |
| `src/app/native_video.rs` | native のキー解決・dispatch |
| `src/ui_fullscreen/assigned_video_action.rs` | egui の共通実行と音楽・音声モードでの拒否 |
| `src/ui_fullscreen.rs` | 枚数を決めて step_frames を呼ぶ単一関数と再描画要求。egui キーから接続し、同フレームの秒シークを抑止 |
| `src/app/search_nav_entry_inventory_tests.rs` | 新しい操作を動画操作の一覧に追加 |
| `src/assigned_route/input_assignment_1212.rs` | 公開 Press 件数と VideoOnly の一覧 |
| `src/assigned_route/input_assignment_a4.rs` | 動画の件数（実際の候補・保存形と文書の行を突き合わせる既存テスト） |
| `src/app/assigned_video_action_tests.rs` | 件数・分割を更新。native キーと 4 入力、設定 1、既存キーとバーの 1 コマ固定を検査するテスト |
| `src/ui_fullscreen/assigned_video_action_tests.rs` | 件数・分割・動画専用一覧を更新。egui キーと 4 入力、音楽・音声モードの拒否、設定 1、1 コマ固定、秒シーク抑止のテスト |
| `src/video/mod.rs` | step_frames の dead_code と接続前の説明を削除。テスト時だけ step_frames_launch と step_frame の入口を観測する口を追加。製品の復号・待ち・取消の処理は変更していない |
| `src/video/frame_jump_player_tests.rs` | 方向・枚数を記録するテスト用の口。記録中は復号やワーカーの起動を行わず、終了時に観測状態を片付ける |
| `docs/keymap.ini.default` | 6 行を既存の 1 フレーム操作の直後に追加 |
| `docs/keymap-spec.md`, `docs/spec.md` | 新操作と設定・既存操作の維持・動画専用であること |
| `docs/video-architecture.md` | 接続前の見出しを改め、操作・設定・入力入口を追記 |
| `docs/settings-export-import-plan.md` | 3 項目の転送・範囲・アンカー |
| `docs/input-assignment-1212-a4-actions.md` | 6 行と件数・内訳 |
| `docs/input-assignment-1212-a2-actions.md`, `docs/input-assignment-1212-a3-actions.md` | 行は増やさず、現行の公開 Press 総数の説明を更新 |
| `docs/next-release-backlog.md` | 3 段目の実装と「テストは未実行」の 1 行 |
| `htdocs/mimageviewer/manual/video.html`, `shortcuts.html`, `settings.html` | 操作・設定の短い案内。既定・範囲・割り当て・移動後の一時停止 |
| この文書 | 差分の範囲・未確認事項の引き継ぎ |

## VideoFrameStep の出現箇所と対応

`git grep VideoFrameStep` の各ファイルを確認した。

- `src/keymap.rs`: すべての該当 match と enum・ALL_ACTIONS に 6 操作を追加した。
- `src/assigned_route.rs`: 使える画面と VideoOnly を同じ扱いにした。
- `src/app/assigned_video_action.rs`: 実行と反復許可を追加した。
- `src/app/native_video.rs`: キー解決順と dispatch を追加した。既存の HUD の 1 コマ操作のラベルは維持した。
- `src/ui_fullscreen/assigned_video_action.rs`: 動画専用判定と実行を追加した。
- `src/ui_fullscreen.rs`: キー消費・秒シーク抑止・実行を接続した。既存の 1 コマの呼び出しは維持した。
- `src/app/search_nav_entry_inventory_tests.rs`, `src/assigned_route/input_assignment_1212.rs`, `src/ui_fullscreen/assigned_video_action_tests.rs`: 動画操作・動画専用操作の一覧を追加した。
- `src/keymap/shortcut_literal_tests.rs`: 既存の 1 コマのキーラベル・変更・解除のテストとして維持した。
- `docs/keymap.ini.default`, `docs/keymap-spec.md`, `docs/spec.md`, `docs/input-assignment-1212-a4-actions.md`: 現行仕様に追記した。
- `docs/next-release-backlog.md`: 過去のコード説明は履歴として維持し、実装済みの行を追加した。
- `docs/key-customization-impl-plan.md`, `docs/archive/review-v2.3.0/claude-mode.md`: 過去の計画・記録なので維持した。

操作スクリプトの許可表 `src/operation_script/contract.rs` は変更していない。下のバーへのボタン追加もない。

## 件数の数え方

Rust テストを実行した結果ではなく、ソースの表を数えた結果。

| 対象 | 数え方・結果 |
| --- | --- |
| 公開 Press | ALL_ACTIONS と trigger の match を照合し、is_user_facing の除外 4 操作を除くと 713（従来 706 + 6 + §1.1336 の 1） |
| 動画 | a4 の実行表の操作行が 91（従来 84 + 6 + §1.1336 の 1）。追加 6 行を VideoFrameStepForward の直後へ配置 |
| 一覧・画像 | a2 が 155 行、a3 が 186 行。c1 は 22 行で、いずれも行の追加なし |
| 動画の内訳 | native の抽出本体 69（普通 44・評価 24・パネル 1）+ 既存入口 18 + help 1 + 本体なし 1 + D2 1 = 90。§1.1336 の 1 操作はこの内訳に含まない |
| 設定ポリシー | 通常 export と prefs_export の登録が 204、まとめる元の 3 項目、除外 369。全体 576、書き出し対象の元項目 207 |
| 書き出し | 204 登録 + still_bottom_chrome の 1 行 = 205 |
| アンカー | prefs_export と除外側の @prefs の対応が 78 件。新しい 3 項目は同じ 1 アンカーへ向かう |
| MCP | 204 登録 + still_bottom_chrome 1 + 除外項目中の編集可能 60 = 265 行 |

公開 Press と動画の行は、§1.1336 を含む master を取り込んだ後の数。内訳と、ほかの行は 6 操作だけの数。

操作カスタマイズの新画面のテストも grep した。並びは ALL_ACTIONS から導出して比較しており、手書きの総操作数の更新箇所はなかった。230 の検査は 14 個の既存の番号付きファミリーの合計なので変更しない。新しい 6 操作はファミリーを増やしていない。

## 見本の画像

画像は再生成していない。操作カスタマイズは一覧の件数表示があるため、未絞り込みの操作一覧が背景に出る以下の系列は変わる見込み（`tests/snapshots/` 内の各 dark・light・small・200 等の既存ファイル）。

- `operation_screen_detail_*`, `operation_screen_empty.png`, `operation_screen_family*`
- `operation_screen_key_before_*`, `operation_screen_key_unused_*`, `operation_screen_key_overlap_*`, `operation_screen_key_fixed_*`
- `operation_screen_full_*`, `operation_screen_button*`, `operation_screen_direction*`
- `operation_screen_draw_*`, `operation_screen_discard_*`, `operation_screen_remove_*`, `operation_screen_clear_*`

新しい設定欄を含めて動画ページ全体を描く場合も高さ・後続の配置が変わる。既存の `preferences_video_*` と `seekbar_wheel_preferences_video_dark` は個別部品の fixture なので、その名前だけで更新対象とはしていない。画像比較は未実施であり、実際に変わるファイルの確定は未了。

## 未確認

`cargo fmt`、`python scripts/check_ui_glyphs.py`、`git diff --check` は実行し、いずれも終了コード 0。グリフ検査の出力は `ok: no dangerous glyphs found in UI strings.`。

追加・更新した全 Rust テスト、型検査、全件ゲート、実動画・実入力・スナップショット比較は未実行。検証バイナリも作成していない。復号を待つテストは追加していない。既存の復号側の制限は今回の対象外。
