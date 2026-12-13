# §1.1051 実装担当から設計担当への引き継ぎ (2026-12-13)

追補 (§1.1072、2026-12-13): 本書 §3 の7資産は旧4本の時点の記録。
`hq-model-v1` の初公開前に 2xNomosUni fp32 を追加し、8資産を再生成・照合した。
`hq-local-four-v1` と旧4本の期待値は変更しない。App の入口 bool は、既存の起動判定の
取得/手元/欠落/確認未完を表す `Admission` へ置換し、追加モデルの利用可否を同じ選択ownerへ投影する。
§9 の Incomplete の入口許可は維持する。追加モデルは取得した組だけで利用可能。
最新の資産表・変更点・未実施の Rust gate / 独立レビュー / 実機確認は
[§1.1072 の引き継ぎ](nomosuni-1072-implementation.md) を参照。本書の過去の検証を今回の成功証拠にはしない。

ブランチ `feat/upscale-models-1073`。§1.1073 段1・2の上への未コミット差分。
独立実装レビューは **REVISE**。本書はその全指摘と取消テスト失敗の修正を反映した引き継ぎ。
第2回の再レビューも REVISE。共有runnerの remote fixture の未定義変数によるコンパイル停止を含め、今回の6指摘を §9 のとおり修正した。今回の Rust 再検証・再レビューは待ち。
修正前は設計担当が fmt と lib+tests / dev-tools / portable の3構成 check の成功を確認した。
関連 lib 485件中484件成功・取消1件失敗、Python3件成功、warning gate72件成功。
dev-tools の `hq_model_cli::` はページングファイル不足 (os error 1455) でリンクが止まり、コードの失敗とはされていない。
**今回の修正後の Rust コンパイル・テスト・fmt と再レビュー・実機確認は待ち**。前の結果を今回の成功証拠として扱わない。
cargo・外部取得・製品起動・commit / branch / stash / reset・実プロファイルへのアクセスは行っていない。
実装担当は GPT-6.1 Sol / high (Codex のセッション記録で確認。実装担当の自己申告の「GPT-6.2」は記録と食い違うため採らない)。

## 1. 変更ファイルと要点

| ファイル | 内容 |
| --- | --- |
| `src/hq_model_addon.rs` (新規) | index の固定契約、登録表からのモデル集合・取得量、取得/旧ローカルの組単位の解決、起動段の hash と記録、3通りの起動判定、欠落・不一致だけの G3 |
| `src/hq_model_addon/tests.rs` (新規) | index、メタデータと hash の再利用、誤 hash の記録、期待値ID・絶対パス、優先順と混在禁止、取得後の同じ manager の解決、偽サーバーで取得/再開/破損/取消、読み取り専用の原本 |
| `src/addon.rs` | `HqModels` の取得先・index・環境変数・worker 名・契約の分岐、既存の bounded manifest reader の共用 |
| `src/ai/model_catalog.rs` | 4 行を HqPack に変更、bytes / SHA-256 を行に保持、4 本の埋め込みを除去 |
| `src/ai/model_manager.rs` | worker/CLI ごとにメタデータで再解決。CLI の案内。抽出は同梱 4 本だけ。旧ファイル不変の回帰。テスト用 root は一時ディレクトリ内だけ |
| `src/ai/tensorrt_builder.rs` | 取得の無い HQ モデルは案内して exit 1。hash・記録作成なし |
| `src/ai/upscale_slots.rs` | 旧 4 本に mode invariant を使う根拠を注記。利用可否・鍵の新分岐は加えない |
| `src/lib.rs` | 抽出直後・設定読込み前の初期解決、読込み後・IPC 前の G3 保存、App への結果の引継ぎ、TRT smoke CLI の欠落案内。test-script のモード迂回も拒否 |
| `src/settings_override.rs` | test-script の未取得 high_quality の前提を注記 |
| `src/app.rs` | App 共通の取得画面 owner の保持と描画 |
| `src/app/logic_service.rs` | 全窓の可視性に依存しない取得完了の poll |
| `src/ui_dialogs/hq_model_addon.rs` (新規) | 確認・進捗・完了・取消・失敗。明示の「高画質にする」だけが既存の apply を通る。失敗と G3 の通知回数、他の設定項目の確定の headless 回帰 |
| `src/ui_dialogs/mod.rs` | 取得画面・共通 snapshot renderer の登録 |
| `src/ui_dialogs/first_setup.rs` | AI モードだけ Context 内の下書きに分け、開始後に判定して保存。取得量は登録表から表示。開始前・開始後の回帰 |
| `src/ui_dialogs/preferences.rs` | HQ 未取得ならモードの変更だけ保留し、他項目を確定して確認画面を開く |
| `src/ui_dialogs/preferences/pages.rs` | 動的な取得量と案内。既存 mode tooltip 回帰のラベルを追従 |
| `src/ui_dialogs/preferences/transfer.rs` | JSON 取り込み結果に HQ の条件を表示。既存の下書き→OK を共用する回帰 |
| `src/app/agent_settings.rs` / `src/app/agent_settings_tests.rs` | MCP は全要求を理由付きで拒否、取得を始めず部分適用もしない |
| `src/bin/bench_ai.rs` / `src/bin/compare_alpha_upscale.rs` | 欠落の案内と exit 1。明示 data_dir で最初に1回だけ旧4本を検証。TRT smoke も同じ。GUI の TRT 子は変更なし |
| `src/ui_dialogs/about.rs` | 追加取得の注記。既存の作者・ライセンス行は維持 |
| `tests/hq_model_cli.rs` (新規) / `tests/integration.rs` | dev-tools の 2 CLI を隔離 data_dir で実行し、GPU 作成前の欠落・exit 1・記録を作らない契約を検査。GUI は起動しない |
| `tests/ui_snapshot.rs` | 取得確認の明暗・完了の計3画像を共通 renderer で追加 (1 テスト 1 枚に設計担当が分割、PNG は設計担当が生成・目視・比較済み) |
| `build.rs` | 同梱必須と開発用モデルを分離。4 原本は debug / dev-tools で必要、通常の release には不要 |
| `scripts/build-portable.ps1` | 4 本を同梱リストから除去 |
| `scripts/bootstrap-vendor.sh` | モデルを外部バックアップから実ファイルで復旧。元を指定する `MIV_MODEL_BACKUP` |
| `tools/hq_model/build_hq_addon.py` / `test_build_hq_addon.py` / `README.md` / `NOTICE` (新規) | 登録表との hash 照合、無変換コピー、index・LICENSE・NOTICE の作成、公開前照合とそのテスト |
| `docs/hq-model-provenance.md` (新規) | 4 本の来歴・観測・未確認範囲・公開資産の固定値 |
| `docs/model-bundle-slim-1051-plan.md` / `docs/upscale-model-registry-plan.md` / `docs/README.md` | 実装状況・引き継ぎ先と、旧 4 本だけの期待値IDの記録 |
| `docs/architecture-overview.md` / `docs/preset-and-adjustment.md` / `docs/spec.md` / `docs/ui-responsiveness.md` | モード入口・起動順・保存先・worker 境界と保存値の扱い |
| `docs/native-dependencies.md` / `docs/release-checklist.md` / `docs/tensorrt-pack-distribution.md` | 開発原本の復旧、Distribution、Phase 5 の公開手順、TRT 事前ビルドの前提 |
| `docs/ui-snapshot-policy.md` | 追加/更新する画像と未実行範囲 |
| `htdocs/mimageviewer/privacy.html` | 通信と保存の日本語・英語に HQ を追加 |
| `htdocs/mimageviewer/index.html` | 内蔵と追加取得の区別、150 字カード |
| `htdocs/mimageviewer/manual/adjustment.html` / `settings.html` | HQ の利用手順と旧モデルの扱い、FAQ へのリンク |
| `htdocs/mimageviewer/manual/faq.html` | オフライン移送の1か所の手順と10種の表、目次・構造化データ |
| `htdocs/mimageviewer/manual/fullscreen.html` / `tut-ai-caption.html` / `tut-ai-tag.html` / `tut-ai-transcript.html` | FAQ へのリンクだけ |
| `README.md` / `installer/readme.txt` / `installer/readme_portable.txt` | 内蔵と追加取得の区別、保存先とオフライン手順 |
| 本書 (新規) | 実装担当の自己確認と設計担当runnerへの引き継ぎ |
| `src/hq_model_addon/test_support.rs` / `src/ai/final_pipeline.rs` / `src/remote_ipc/container_route_generation_tests.rs` / `src/ref_board/placement_pixels_tests.rs` | 完全な偽の取得物の共通 fixture と既存 fake worker テストの移行 |
| `scripts/hq-model-test-assets.ps1` / `tools/hq_model/prepare_test_models.py` / `test_prepare_test_models.py` | 全原本の固定照合、実プロファイル拒否、マーカー内へのコピーと失敗時に起動前で止める準備 |
| `scripts/page-turn-smoke.ps1` / `scripts/prepare-portable-smoke.ps1` / `scripts/run-upscale-ui-ab.ps1` | 高画質 overlay の事前検査・使い捨て配置、portable は `-WithHqModels` opt-in |
| `scripts/make-upscale-bench-kit.ps1` / `docs/upscale-speed-926-bench.md` | 原本を vendor へ変更、原本照合とキットへ共通の検査道具を添付。bench runner 自体は変更不要 |
| `tests/test_ai_upscale.rs` / `tests/test_tile_blend.rs` | vendor 原本を明示して読み、モデル不足は失敗。実プロファイルの探索と silent SKIP を除去 |
| `tools/hq_model/realesrgan-LICENSE.txt` | 統括が用意した原文。既定入力として大きさと SHA-256 を固定照合 (原文自体は変更なし) |

`CHANGELOG.md` と `vendor/models/` の原本は変更していない。

## 2. 来歴調査

[来歴の全記録](hq-model-provenance.md) と [NOTICE](../tools/hq_model/NOTICE) を参照。
4 本の実ファイルの bytes / SHA-256 は設計 §5.2 と一致した (実装担当の読取りによる自己確認)。
Anime 6B の元 pth のタグ・変換スクリプトと、DeJPG の元 ONNX の URL は履歴で確認できた。
NMKD の作者の配布 URL・元の取得ファイル・変換履歴、全モデルの元ファイルの固定 revision / digest、
過去の変換実行の完全な記録は未確認。変換ツールが存在することを、現在の4本を変換した証拠にしていない。
同梱開始の commit は3本が `1980908c2`、NMKD が `86d9f649c` (同日)。

## 3. 公開資産 (未公開)

タグ案 `hq-model-v1`、prerelease、latest にしない。公開は統括と利用者が行う。
`target/hq-addon` に作成し `--verify-assets` 成功 (実装担当の自己確認)。モデル合計 152,803,260 bytes。

| ファイル | bytes | SHA-256 |
| --- | ---: | --- |
| `realesrgan_x4plus.onnx` | 33,606,180 | `0a06c68f463a14bf5563b78d77d61ba4394024e148383c4308d6d3783eac2dc5` |
| `realesrgan_x4plus_anime_6b.onnx` | 17,939,969 | `407dcced349e1ca397b28b86d1c866344f4a5fa3b0ec15503500dae83233caf8` |
| `4x_NMKD-Siax_200k.onnx` | 71,636,302 | `0e090d7dba554acc00b2c8fdf0524b9b8acd52de5daada4aba7f5c4ec50dcd78` |
| `dejpg_realplksr_otf.onnx` | 29,620,809 | `70832d4536202d7e83603debb7b3e47a798553f0b534e708a498a23939c905b2` |
| `LICENSE` | 1,857 | `87a356f28ae63b2609739cccd1d34867a8d5fc33b7ff59db7b1f411243901da2` |
| `NOTICE` | 3,268 | `d48785e148f5b0c4f9f6aad137da0ab7d771077ba741c430c5006c5e0290e032` |
| `hq-model-index.json` | 1,493 | `d1696342b1e6a3cebe6db62dd46a71f0aa28c36e4f8da14e0ddf6681067d7ff7` |

作り方は [builder の README](../tools/hq_model/README.md)。`python tools/hq_model/build_hq_addon.py --output <空の出力先>`。
既定の `realesrgan-LICENSE.txt` は1,519 bytes、SHA-256
`4a699ec4863d96a91fc265948a0c90033f7e8735d515524dcf3444736406e0c2`。
BSD 3-Clause、Copyright (c) 2021, Xintao Wang。統括が利用者の了承を得て用意し、実装担当は外部取得していない。
現状の NOTICE は過去の未確認箇所を明示しており、公開前の来歴確認の代わりにはならない。

## 4. 判断・設計との対応

- 登録表がモデル集合・名前・bytes・hash の正本。旧検証記録の ID は `hq-local-four-v1`、
  取得する組の ID は `hq-model-v1` と別定数。将来の HqPackExtra を取得側だけの行として読める。
- 旧 4 本の `UpscaleSelectionSnapshot` は既存の mode 判定で足りる。
  `evaluate` は許可された mode のモデルだけを返し、要求鍵も mode を含むため別の利用可否の鍵は不要。
  取得完了でモードを変えず、明示ボタンの既存 apply で派生結果を失効させる。
  将来の追加モデルは「旧4本のみで高画質」の利用者には無いので、その段で snapshot の可否を接続する。
- 設定の JSON 取り込みは `preferences/transfer.rs` の下書き→同じ OK。
  DB の復元は終了して次回起動に乗るため G3 が受付になる。MCP は確定前に全要求を拒否する。
- test-script の JSON overlay は G3 後にも mode を上げられるため、製品版に無いこの入口にも未取得 HQ の拒否を加えた
  (`src/lib.rs:1968` の settings-override 後)。保存や自動取得はしない。
- 完了画面の明示ボタンも、環境設定と同じ `admit_global_settings_commit` を通してからモードを保存する。
  Remote の利用中は既存の拒否文を示して完了画面を保つ。取得の完了自体は mode を変えない。
- 起動判定を `Available` / `Missing` / `Incomplete` に分けた。G3 は `Missing` だけ。
  ハッシュの読み取り失敗ではその試行の組の記録を書かず、偽の不一致をキャッシュしない。
  記録書き込みの失敗でも `Incomplete` として保存済みの高画質を保持する。
  **選んだ形**: 書き込み失敗時の一致結果をこの起動で使う任意の経路は採らず、worker の解決は記録だけに統一した。
  一時的な root の所有・worker への受渡し・プロセス内キャッシュを増やさずに済むため。
  この起動の解決では旧4本を利用不可とし、ログと1回の「次回の起動で確認し直します」の通知にする。
  取得済みの index 等の読み取り失敗も同じ扱い。App には受付 bool と通知だけを渡し、検証未完了は全入口で受け付け、取得画面を開かない。
  高画質の不変条件の一時例外は依頼どおり既存のモデル読込み失敗に任せ、選択・拡大側へ分岐を足していない。
  完了した検証の後で再度 `resolve` して I/O 失敗を欠落扱いにすることも避け、完了結果を直接返す。
- 独立 CLI の bench・compare・TRT smoke だけは明示 data_dir で開始時1回 `prepare_startup` を通す。
  GUI の TRT 子・`--tensorrt-build` は従来どおりハッシュも記録作成もしない。正本 §6.3 に区別を記した。
- 提供された LICENSE 原文を既定の固定入力とし、About・NOTICE に実際の著作権表示を反映した。
- アンインストールは `installer/mimageviewer.iss:169` の AppDataDir 全体の `DelTree` に含まれる。
  HQ 専用の削除 UI や別の削除予約は追加していない。
- 通常の利用を設計書にない形で制限する変更は行っていない。detached の述語・viewport 経路は変更していない。

## 5. 自己確認と設計担当が流すテスト

実装担当が実行した確認:

- 4 原本の bytes / SHA-256 と ONNX メタデータの読取り: 上表の結果。
- `python scripts/check_site_cards.py`: 61 cards、超過 0。
- `python scripts/check_ui_glyphs.py`: 問題 0。
- `git diff --check`: 空白エラーなし。
- FAQ の10行、6つの機能ページからのリンク、一意のアンカーと JSON-LD をローカルで確認した。
- tools の unittest: 通常の実行では Python 3.13 が mode 0700 で作る一時ディレクトリの DACL により、
  1件成功・2件アクセス拒否だった。一時先の変更だけでも同じ。
  実装担当のテスト実行時だけ、workspace 内 `target/hq-inherited-temp` の一時ディレクトリを
  既存の親 ACL を継承する mode 0777 で作るラッパーを使うと初回3件が成功した。
  builder・テスト本体・配布モデルは変更していない。共有runnerでは通常の上記 unittest コマンドを実行する。
- 今回は `target/hq-review-tool-tests` に同じ ACL 継承のラッパーを使い、拡張後の tools テスト **8件成功** (`python -B`、checkout 属性の回帰を追加)。
  LICENSE 固定値、同サイズ改変の拒否、全組のコピー、原本の欠落・破損時に出力を作らないこと、範囲外・無印・仮の実プロファイル拒否を含む。
- 変更した PowerShell 5本は AST の構文解析に成功。製品や実際の準備/build スクリプトは起動していない。

**実装担当は cargo を一度も実行していない**。今回の Rust の構文・型・実行、fmt / clippy、PNG の生成・比較は未確認。
設計担当が整形・コンパイル後、以下の nextest filter を使う。

| 種別 | 対象と filter |
| --- | --- |
| GPU なし・新規/直接の回帰 (`--lib`) | `test(hq_) | test(extraction_preserves_existing_hq_files_without_moving_or_writing)` |
| GPU なし・周辺の回帰 (`--lib`) | `test(addon::) | test(ai::model_catalog::) | test(ai::model_manager::) | test(ai::upscale_slots::) | test(app::agent_settings) | test(ui_dialogs::preferences::transfer::) | test(mode_radios_read_the_table) | test(mode_footprint_tooltips) | test(first_setup_)` |
| GPU なし・fake worker / 画素 / 経路 (`--lib`) | `test(manga_levels_) | test(container_route_generation_tests::) | test(placement_pixels_tests::) | test(ai::first_request_950_tests::) | test(ai::trt_worker_runtime::) | test(mangajanai_levels_book_runner_) | test(video::upscale::job::)`。既存の推論・経路・画素の検証をそのまま実行 |
| CLI 統合 (`--features dev-tools --test integration`) | `test(hq_model_cli::)`。2つの開発 CLI だけを隔離 data_dir で実行。GPU 生成・GUI 起動なし |
| GPU あり・UI snapshot (`--test integration`) | `test(ui_snapshot::hq_model_download_and_completion_snapshots) | test(ui_snapshot::startup_dialogs_small_viewport) | test(ui_snapshot::startup_dialogs_refit_after_viewport_resize)` |
| GPU あり・既存の拡大/タイル統合 (`--test integration`) | `test(test_ai_upscale::) | test(test_tile_blend::)` |
| portable (`--features portable --lib`) | `test(hq_model_addon::) | test(ai::model_manager::)` |

tools: `python -B -m unittest discover -s tools/hq_model -p "test_*.py"` (8件)。
script 回帰: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/test-hq-model-test-assets.ps1`。実装担当の自己確認で成功。製品・cargo・ネットワークは起動せず、一時フォルダの仮の APPDATA・junction・検査用コードのコピーだけを使う。
資産生成後: `python tools/hq_model/build_hq_addon.py --verify-assets target/hq-addon`。
最終の全件 (`scripts/test-full.ps1`) は **v6.2 の公開後に統括が流す**。
新規 lib テストは GPU を作らない。snapshot は既存の `ui_snapshot::` の gpu group の対象。
PNG は新規3枚のほか、既存 first_setup の文字量変化を目視して更新し、更新指定なしでも比較する。

旧ファイルの削除・移動・変更を検査するテストは tempfile の中だけで行う。
読み取り専用は一時コピーの readonly 属性を使う。2つの data_dir も同じ一時親の下。
実際の別ボリュームと配布フォルダの ACL は自動テストでは再現していないため、次節で確認する。

## 6. 利用者にお願いする実機確認の候補

設計担当の検証ビルド後に行う候補。実装担当は製品を起動していない。
エージェントが操作する場合は、具体的なシナリオ・時間・入力と使い捨てデータの範囲を示して、別途明示承認を得る。
通常の exe / 実プロファイルをエージェントが起動せず、確認済み portable-smoke kit の複製と一時 data だけを使う。

1. **新規の初回設定と取得画面**: 旧4本の無い使い捨て kit/data で起動。高画質のラジオを選ぶ。
   開始前には実設定が軽量のままであることを自動回帰と合わせて確認。「開始」→取得量付きの
   「ダウンロード / 今はしない」。「今はしない」では軽量のまま。環境設定で選び直すと再び確認画面。
   取得を完了してもモードが変わらず、明示の「高画質にする」で拡大・ノイズ除去を使えること。
2. **失敗・取消**: 一時配信元で通信失敗・誤った hash・途中取消を発生させる。
   今のモードと他項目が保たれ、失敗/取消の通知が1回。MCP の高画質+別項目の要求は全体拒否で通信しない。
3. **旧モデルの継続と2つのデータフォルダ**: kit の `models` に旧4本の実ファイルを写す。
   別の一時 data A/B で起動し、両方で取得なしに高画質が使え、記録が data ごとに出来ること。
   元4本の hash・更新時刻が変わらないこと。読み取り専用の配布元と別ドライブの一時 data でも確認する。
4. **G3**: テスト用 data で高画質を保存して終了。一時コピーの HQ モデルだけを欠落させる。
   起動すると軽量になり通知1回。終了・再起動後は軽量を維持し同じ通知を出さない。
   実プロファイルや利用者の元モデルでは削除試験しない。
5. **オフライン**: 同じ検証版のオンライン/オフライン kit で FAQ の10種の表を使う。
   写し先に削除予約があるものは先に起動して削除を完了し、両方を終了して実体をフォルダごと写す。
   起動後に導入状態、高画質、AI 着色・白黒漫画、対応 GPU なら高速化を確認する。
   高画質を使えるが取得フォルダにモデルが無い旧4本の構成では、FAQ の名前どおり4ファイルを models へ写して次回起動で確認する。
6. **検証未完了**: 使い捨てモデル/記録だけに読み取り・書き込みの失敗を起こし、高画質の保存値が残ること、通知1回、次回の再検証を確認する。
   通常の権限変更が難しい場合はこの点を自動の注入テストで確認し、実プロファイルの ACL は変更しない。

## 7. 設計担当に残す判断・未確認

- Real-ESRGAN 原文待ちは解消し7資産の生成・照合まで完了。公開は統括と利用者の担当。
- NMKD の取得来歴と、特に CC-BY の DeJPG の過去の変更の有無が未確認。
  [調査記録](hq-model-provenance.md) の範囲で NOTICE を確定してよいか、公開前に判断してほしい。
- 今回の修正後の Rust 検証・再レビュー・検収、実 GPU/別ボリューム/実 ACL、snapshot は待ち。
  検証バイナリも cargo 禁止と未コンパイルのため作っていない。

## 8. 第1回 REVISE 指摘別の修正と回帰 (第2回の変更は §9)

1. **P1**: `src/hq_model_addon.rs` の `StartupCheck` / `prepare_startup_with_io`、`lib.rs` の G3、
   `ui_dialogs/hq_model_addon.rs` の通知。`hq_hash_read_failure_preserves_saved_mode_and_retries_without_mismatch_record`、
   `hq_record_write_failure_preserves_saved_mode_and_keeps_this_run_unavailable` は、DB に高画質を保存し、失敗注入後にも再保存・再読込して高画質が残ること、
   記録無し・通知1回・全4本の次回再検証を確認する。
   `hq_incomplete_verification_allows_unrelated_settings_without_changing_saved_mode` で、保存値を保持したままの別項目の MCP 確定も検証する。
   環境設定もモードを変えない確定では取得を要求しない。HQ を明示した MCP 要求は全体拒否を維持。
2. **P2 fixture**: `src/hq_model_addon/test_support.rs` に完全な index / active / INSTALL_OK / 全ファイルの偽の取得物を用意。
   sparse ファイルなので実推論には使わず、fake worker だけが処理する。解決は製品と同じメタデータ検査。
   `hq_complete_fake_pack_fixture_uses_real_metadata_resolution` は1本の削除で全モデルが解決不可になることも確認する。
   `ModelManager::at_for_test` の元の全8呼出元を棚卸しした結果:

   | 呼出元 | 対応 |
   | --- | --- |
   | `ai/final_pipeline.rs` manga_levels の共通 fixture | HQ を使うので完全な組へ移行。画素と透過の検証を維持 |
   | `remote_ipc/container_route_generation_tests.rs` | Anime 6B を使うので完全な組へ移行 |
   | `ref_board/placement_pixels_tests.rs` | Anime 6B / DeJPG を使うので完全な組へ移行 |
   | `ai/model_manager.rs` 自身のパス検査 | 同梱のみの検査。既存のまま |
   | `ai/trt_worker_runtime.rs` | モデル無しで失敗・resident 上限を確認する意図どおり維持 |
   | `ai/first_request_950_tests.rs` | MangaJaNai 専用の fake 要求。builtin は意図的に unused のまま |
   | `books.rs` | MangaJaNai overlay のみ (base / denoise 指定無し)。維持 |
   | `video/upscale/job.rs` | run_without_models の欠落検査。維持 |

3. **P2 CLI**: `ModelManager::prepare_cli_models` を3入口で明示 data_dir のときに1回呼ぶ。
   `hq_standalone_cli_verifies_real_legacy_originals_in_its_own_data_directory` は vendor の実4本を一時 data_dir にコピーし、
   hash・記録生成後にモデルを解決できることを確認 (GPU 無し、約153 MB のコピー/読取り)。
   bench kit runner は既に各実行へ models を実体コピーして `--data-dir` を渡すので変更不要。
4. **P2 overlay**: scripts 内の高画質指定は `page-turn/release-overshoot.settings.json`、
   `page-turn/release-overshoot-heavy.settings.json`、`run-upscale-ui-ab.ps1` の生成 JSON の3か所。
   page-turn は起動前に原本を照合して使い捨て data_dir の models に置く。
   portable は `prepare-portable-smoke.ps1 -TestScript -WithHqModels` で exe 隣の models に置く。
   無ければ起動前に案内して停止。UI A/B は template-data/models を照合して既存のコピー経路を使う。
   原本は vendor またはキットの写しのみ。Python の準備回帰で欠落/破損/範囲外/実プロファイルの拒否を検証する。
5. **P2 GPU**: `test_ai_upscale` / `test_tile_blend` は `CARGO_MANIFEST_DIR/vendor/models` を明示。
   モデル不足を assert で失敗にし、実プロファイルと旧 cwd/models 探索を撤去。
   タイルの漫画用画像は未指定時には生成した網点を使い、明示画像の読取り失敗・小さ過ぎる画像も失敗にする。
6. **P3 FAQ**: 手順・10種の表・4ファイルの段落のそれぞれに、取得モデルのフォルダが無い旧モデル利用者の分かれ道を明示。
7. **LICENSE**: 既定原文のサイズ/hash と同サイズ改変拒否の Python 回帰を追加。About と NOTICE の著作権表示も反映。
8. **引き継ぎ**: 本書・正本 §6.3・関連のアーキテクチャ/配布/ベンチ文書を更新。

**取消テストの失敗**: `server_with_hook` は0始まり。HQ テストは応答2件なのに `ordinal == 2` で取消しようとしていたため、一度も取消していなかった。
`addon.rs` の ASR / depth の先行例と同じ、応答前 hook で2件目 (`ordinal == 1`) に取消を固定した。
追加要求が無いこと (受信2件)、取消 flag、取消エラー、未公開、旧原本不変も検査する。
本体は retry 開始・読取り・検証・公開前に取消を検査しており、取消後に次のファイルへ進む不具合ではないとコードで確認した。
取得本体を変更せずテストの取消時点を直した。Rust テストの再実行は設計担当待ち。

## 9. 第2回 REVISE の修正 (2026-12-13、Rust 再検証待ち)

| 指摘 | 修正した箇所 | 回帰・確認 |
| --- | --- | --- |
| P1 取得物の読み取り失敗で G3 | `src/addon.rs:1077` の `PackScanError`、`:1207` の検査と `src/hq_model_addon.rs:301` の起動判定。共通検査の I/O 失敗と内容不正を区別し、文字列の解析で推定しない。既存 addon 呼出元には従来の String エラーを返す | `hq_unreadable_downloaded_manifest_preserves_saved_mode_and_does_not_resolve`。一時ファイルの active/index に実際の共有違反を起こし、保存済み高画質が残ることを確認。`hq_missing_or_invalid_downloaded_index_is_missing_not_incomplete` は NotFound / 内容不正だけが Missing になることを確認。`hq_unreadable_downloaded_index_does_not_fall_back_to_verified_local_models` で解決が旧組へ逃げないことも検証 |
| P1 Incomplete の入口 | `StartupCheck::allows_high_quality` (`src/hq_model_addon.rs:141`) で Available / Incomplete を true にする。`lib.rs` が bool と起動通知へ変換し、`install_hq_startup(bool, Option<&'static str>)` (`src/ui_dialogs/hq_model_addon.rs:52`) へ渡す。App の取得元 Option を受付 bool に置換し、三値は持ち込まない。取得画面の要求も同じ bool で受け付け済みなら開かない | `hq_first_setup_start_saves_only_admitted_mode_and_then_opens_download` に Incomplete + 保存済み高画質を追加。`hq_incomplete_preferences_accepts_high_quality_without_download_or_guidance` で軽量→高画質の確定、取得要求無し、通知1回。`hq_incomplete_verification_admits_mcp_high_quality_and_unrelated_commits` で MCP の明示高画質を受付。取り込みの既存回帰も Missing / Incomplete の両方へ拡張。モデル解決 None は上の共有違反と既存 hash/write 失敗テストで確認 |
| P2 remote fixture | `src/remote_ipc/container_route_generation_tests.rs:27` で manager から実際のパスを取って返す。`:244` で更新時刻だけを2秒進め、サイズを保つ | 既存の `first_request_950_storage_keeps_pre_execution_model_file_identity` の検証を維持。未定義変数を除去。コンパイル・実行は設計担当待ち |
| P2 保存先を先に検査 | `scripts/hq-model-test-assets.ps1:6` に共通の正規化・APPDATA の字句的拒否・親と子の reparse point 検査。`page-turn-smoke.ps1:80` で Setup / 通常計測 / Script / SelfTest の実際の保存先を最初に検査。`run-upscale-ui-ab.ps1:67` で ResultsPath・fixture の KitPath・evidence の保存先を最初に検査。正しい任意の試験用の場所は維持 | 新規 `scripts/test-hq-model-test-assets.ps1`。仮の APPDATA と一時 junction で入口からの早期拒否、書き込み無し、通常のカスタム保存先を受け付けることを確認。存在しない exe とキットを渡すので、検査が退行しても製品は起動できない |
| P2 checkout の改行 | `.gitattributes:8` に原文 LICENSE の `-text`、NOTICE の `text eol=lf` | Python `test_checkout_attributes_preserve_license_and_notice_with_autocrlf`。core.autocrlf=true の属性と NOTICE の LF を確認。原文は1,519 bytes / 指定 SHA-256 のまま |
| P3 Python のキャッシュ | `scripts/hq-model-test-assets.ps1:53`・`:63` の呼出しを `python -B` に変更 | 上記 PowerShell 回帰は検査コードを一時コピーして実行し、成功した check-only が `__pycache__` を作らないことを確認 |

設計担当の判断に合わせ、確認できなかった起動では **入口は使える扱い・解決は無い扱い** とした。
初回設定・環境設定・取り込み・MCP・test-script の入口ごとの Incomplete 分岐や、再起動案内は追加していない。
起動時の1回の通知だけを既存の通知経路へ渡す。モデルの解決は UI から呼ばず、取得済み側が読めないときも None。
まれな失敗の既定の割り切りとして、正本 §6.2・§6.3 に記録した。

実装担当の自己確認: tools の Python 8件成功 (既述の ACL 継承ラッパー、`-B`)、新規 PowerShell 回帰成功、
変更した PowerShell の構文解析成功、UI 文字問題0、`git diff --check` 成功。
7資産は作り直していない。LICENSE / NOTICE の実バイト列と §3 の資産表は変更なしで、`--verify-assets` と同じ検査関数による再照合も成功した。
実装担当は引き続き cargo・製品起動・外部取得・実プロファイルへのアクセス・git の禁止操作を行っていない。

runner は §5 の filter を使う。今回の狭い重点は `--lib` の
`test(hq_) | test(addon::) | test(first_request_950_storage_keeps_pre_execution_model_file_identity)`。
これに §5 の fake worker / 周辺回帰・CLI / portable / GPU / snapshot を続ける。
最終の全件 (`scripts/test-full.ps1`) は **v6.2 の公開後に統括が流す**。
