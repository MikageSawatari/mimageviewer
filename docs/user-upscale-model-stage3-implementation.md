# §1.1073 段3 — 利用者のONNXモデルの実装引き継ぎ

2026-12-14。作業ツリー `G:\home\mimageviewer-aimodels`、ブランチ `feat/upscale-models-1073`。
設計担当・検収はClaudeCode Opus。正本は [設計書](upscale-model-registry-plan.md) の§6.5.1（§6.1〜6.4に優先）。

製品コード・回帰ソース・公開文書を実装した。§7の修正後、設計担当の共有runnerで既定・テスト込み・portableのコンパイルは成功した。
関連テストの成功範囲と失敗への対応を§8に記録する。設計担当が段3を `9bc95a99d` としてコミットし、新規PNG4枚も作成済み。
**2026-12-14 設計担当の追記: 独立レビュー r1〜r5 (別の会話の GPT-6.1 Sol / xhigh) を受け、名前の欄のフォーカスの直しを `b211d96ff` でコミット。r5 は ACCEPT。設計担当の共有 runner でのテストは設計書 §14 の「段3の実装の独立レビュー」に記録した。残りは利用者の実機確認 (§5) と、v6.2 の公開後の lib 全件・master への取り込み (統括)。**
実装担当が作業中に起こした副エージェント (GPT-6.1 Sol/xhigh) による静的確認では、未解決の指摘なし。
**これはプロジェクトの独立レビューではない** (独立レビューは設計担当が別の会話で依頼する)。実行検証や設計担当の検収でもない。
(設計担当の注: 実装担当は開始時に「親モデルが指定と異なる」と書いたが、Codex のセッション記録では親も gpt-6.1-sol / high で動いていた。)

cargo、commit、branch切替、stash、reset、外部取得、製品起動、実プロファイルへのアクセスは行っていない。

## 1. 変更ファイルと要点

| file:line | 要点 |
| --- | --- |
| `src/ai/user_upscale_registry.rs:144` | 単一worker、取消、終端state/eventの同時公開とdrain |
| `src/ai/user_upscale_registry/storage.rs:153` | schema/件数/ID/重複の全体検証、有界コピー、保存、起動時掃除 |
| `src/ai/user_upscale_registry/scanner.rs:31` | stream走査、外部データ・domain・不正wire・上限の拒否 |
| `src/ai/user_upscale_registry/inspection.rs:61` | CPU/ONNX形式固定、灰色推論、形・精度・倍率・有限値 |
| `src/ai/user_upscale_registry/tests.rs:29` | 走査各経路、実export、受付、取消、通知の回帰 |
| `src/ai/user_upscale_registry/cpu_tests.rs:181` | 生成した小型ONNXで実一時sessionを通すCPU回帰 |
| `src/ai/model_catalog.rs:19` | 正準user ID、Ref共通helper、精度の永続表現 |
| `src/ai/model_footprint.rs:395` | 持込はGPUメモリ・時間とも未計測と表示 |
| `src/ai/model_sessions.rs:30` | Refを鍵・lease・通常LRUへ通す |
| `src/ai/runtime.rs:668` | CPU/最適化なし/ONNX形式固定の検査helper、Refセッション |
| `src/ai/upscale.rs:161` | 受付の契約を保持し、size/mtime照合後にlease取得 |
| `src/ai/final_pipeline.rs:88` | 要求から結果までRefと同じ写しを伝搬。持込準備失敗はエラー |
| `src/ai/upscale_selection.rs:18` | 要求/結果のRef化、未登録や使えない場合の正常no-op |
| `src/ai/upscale_slots.rs:413` | 取得・枠・登録表の部分更新、待ち、内容digest、名前解決 |
| `src/ai/upscale_slots/tests.rs:4` | 正準ID、読み込み待ち、部分更新、表示名とdigestの回帰 |
| `src/ai/upscale_selection/tests.rs:6` | 既存選択のRef対応、保存値・no-opの回帰 |
| `src/ai/upscale/model_lease_tests.rs:113` | 持込契約、ファイル照合、leaseのCPU回帰 |
| `src/ai/upscale/mangajanai_cpu_tests.rs:344` | 既存CPU回帰のRef対応 |
| `src/ai/first_request_950_tests.rs:13` | 最初の要求の回帰のRef対応 |
| `src/ai/mod.rs:55` | 登録モジュールの宣言 |
| `src/app.rs:25447` | 共通状態、初期Loading、modal共通受付、削除sessionのworker解放 |
| `src/app/logic_service.rs:33` | UI構築後のserviceから起動workerと結果採用 |
| `src/app/final_ai_status_tests.rs:71` | Appの鍵未確定、全context削除・遅延結果拒否、追加/改名保持 |
| `src/app/diagnostic_checkpoint.rs:60` | Refを診断の持込種別へ接続 |
| `src/app/gamepad_input.rs:5735` | リングの受付時モデル一覧、巡回、名前 |
| `src/app/prepared_edit/tests.rs:2031` | 保持結果の回帰のRef対応 |
| `src/app/viewer_context_registry.rs:19` | 複数context回帰のRef対応 |
| `src/app/tests/typing/inventory.rs:44` | 名前とメモをINPUT_TESTSの日本語入力回帰へ登録 |
| `src/app/tests/typing/user_upscale.rs:1` | 製品モーダル・Appフレームを通す名前/メモのASCII・IME入力 |
| `src/app/tests/typing/mod.rs:14` | 持込モデルの入力回帰モジュールを登録 |
| `src/books.rs:641` | 本の実行へ同じ受付時写しを伝搬 |
| `src/adjustment.rs:484` | 動的な名前/keyの一覧、モード案内、保存値のラベル |
| `src/ring_shortcut.rs:3584` | リングの受付時モデル一覧の保持 |
| `src/ui_adjustment_panel.rs:10866` | 持込一覧と結果名、管理ボタンから環境設定へ |
| `src/ui_mangajanai.rs:41` | 共通の選択表と結果名、未計測tooltip |
| `src/ui_fullscreen.rs:60907` | 既存巡回に持込を追加、処理中/完了HUDの名前。描画分岐追加なし |
| `src/ui_dialogs/user_upscale_models.rs:36` | 管理一覧、登録/改名/削除は `egui::Modal` の backdrop 直上へ `set_sublayer` で Window を置き、環境設定を fade させず背面入力を停止。完了通知で閉じる pass も egui の前回 modal 層に従い親の Enter/Escape を抑止。即確定、信頼条件、失効順序 |
| `src/ui_dialogs/preferences.rs:1355` | 管理の投影/操作受付、子モーダル中の親OK/Cancel/入力停止 |
| `src/ui_dialogs/preferences/pages.rs:8235` | AIのページの一覧、条件枠に持込を表示 |
| `src/ui_dialogs/preferences/upscale_select.rs:40` | 下書きの条件枠のモデルに持込を追加 |
| `src/ui_dialogs/preferences/search_index.rs:806` | ONNX/持込/登録の検索から管理一覧へ |
| `src/ui_dialogs/hq_model_addon.rs:89` | Refの案内、Loadingでも既存公式モデルの案内を保つ |
| `src/ui_dialogs/mod.rs:15` | 管理UIモジュール宣言 |
| `src/remote_ipc/mod.rs:721` | 持込の書込みを受付の写しと高画質モードで検査 |
| `src/remote_ipc/ui.rs:4896` | 本体と同じ名前/key、利用可否、受付時写しの回帰 |
| `src/remote_ipc/container.rs:24093` | userのepoch、同じ写しで実行、結果名と受付mode、回帰 |
| `src/remote_ipc/ai_job.rs:28` | 選択結果とRefの診断/名前を接続 |
| `src/remote_ipc/container_route_generation_tests.rs:71` | Remote経路の回帰のRef対応 |
| `htdocs/mimageviewer/manual/settings.html:825` | 管理4操作、即確定、信頼条件、対応形式、削除寿命 |
| `htdocs/mimageviewer/manual/adjustment.html:286` | 選択/管理、未登録no-op、モード/TRTの制限 |
| `htdocs/mimageviewer/privacy.html:202` | 保存場所と通信範囲（日本語・英語） |
| `htdocs/mimageviewer/index.html:1172` | 機能紹介カード、詳細へのリンク |
| `docs/architecture-overview.md:1` | 登録workerと永続ストア、所有境界 |
| `docs/async-architecture.md:2007` | 部分更新、待ち、取消、削除失効 |
| `docs/preset-and-adjustment.md:3` | 保存参照、寿命、キャッシュの維持/破棄 |
| `docs/ui-responsiveness.md:3` | 検査/保存/掃除のworker、modal |
| `docs/ui-snapshot-policy.md:1` | 新規4枚の定義と生成/目視/比較の引き継ぎ |
| `docs/upscale-model-registry-plan.md:3` | 段3状態、§9文書反映、§14受領済み静的レビュー |
| `docs/user-upscale-model-stage3-implementation.md:1` | 本書 |

## 2. 設計との差と実装上の決定

製品仕様を変える逸脱はない。通常利用を制限する回避策やdetached/全画面の描画・viewport分岐は追加していない。

- 元ONNXは1回開いたhandleの種類/sizeを検査し、stagingへコピーしながらSHA-256を計算する。以後は写しだけ。
- protobufは重みをseekし、親の境界・桁あふれ・varint10byte・深さ64・総field1,000万・比較文字列256byte・既知wire型を検査する。domainは空文字とai.onnxだけ。
- 外部参照はinitializer、sparse両側、属性の単体/配列、サブgraph、functionsと既定属性まで走査する。training_infoは存在だけで拒否。
- 検査はCPU/最適化なし/ONNX形式固定のsession。実運用tileで灰色推論1回。取消はRunOptions::terminateを使い、終端後にstagingを捨てる。
- 起動workerはregistry全体の検証後だけ掃除する。壊れ/読めない場合は何も削除せず、ReadOnlyの写しと1回の通知。根より上のjunctionは許す。
- 保存は既存のatomic置換helper。登録はmodel.onnxのrename→registry置換→写し。削除は印だけで、物理削除は次の起動。
- ownerは取得状態・枠・登録表の部分更新。鍵と実行は同じ受付時写し。Loading中はuserを参照する要求だけを待たせる。
- snapshotと完了eventを整合する組で受け取り、新写しの公開→削除失効の順とした。削除だけ既存の一括破棄で保持/合成/世代/旧pendingを失効。追加・改名・メモは結果を保持する。
- 未使用sessionのremoveもUIからworkerへ送る。使用中はleaseと既存LRUに任せる。
- 名前はtrim後に検査し、制御文字を含む場合は理由付きで拒否。メモは単一行IME helperで入力し、保存時上限1,000文字。
- 表示名は現在の写し、実行のidentity/契約は受付時の写し。診断は設計どおりIDなしのUserUpscale種別。
- Remoteの持込直接指定は受付の登録表と高画質モードで検査する。既存builtin/枠の受付規則は維持。WebのtextContentは変更なし（`crates/remote-web/web/app.js:12247`）。
- 単体fixtureの空ownerは既存互換のReady。製品Appだけが最初にメモリ上でbegin_user_loadingし、serviceからworkerを開始する。
- ORTのprocess-global状態を分離するテストだけはlibtest子processを使う。製品の検査・推論は利用者の決定どおり隔離しない。
- registry/user保存値は未リリースのschema1。移行は追加せず、既存モデルの保存値の意味は維持した。

実装担当の内部確認 (副エージェント) のP2（旧snapshotを取った後で削除eventを取れる競合）は、終端state/eventの同時公開とlockを保持するdrainで修正。
P3（user直接指定の処理中下部HUDが自動になる）もtyped requestと写しの名前で修正し、同じ副エージェントが静的に再確認した。

## 3. 依存

追加依存なし。新しい依存ライブラリの取得・配布はない。コード差分によるバイナリ増分は未計測。
既存serde/serde_json、sha2、uuid、tempfile、ort、ndarray、halfを使用する。
protobufのgenerated schema/prostは追加せず有界stream scannerを実装。大きいfixtureをgitへ追加していない。

## 4. 実装担当の自己確認とrunner向けfilter

実施済みの自己確認:

- `python -B scripts/check_ui_glyphs.py`: 危険なUI文字0。
- `python -B scripts/check_site_cards.py`: 61 cards、上限超過0。
- `git diff --check`: 空白エラーなし。
- cargoを介さないstandalone rustfmtで変更Rustを構文解析・整形。コンパイル/型検査ではない。
- 先行版scannerだけは担当subagentが独立rustc harnessで5件実行した。その後「コンパイルとテストは設計担当runner」の趣旨に合わせ追加実行を止めた。
  以後BufReader/seek_relative/総field上限等も変更したため、この5件は最新版や本体の成功証拠には使わない。
- 文書生成時のPowerShell→Pythonパイプで日本語が?に変わった問題を実装担当の副エージェントが指摘。本書と今回の計画追記はUnicodeを保持する編集経路で書き直した。製品ソースの追加行/新規Rustには同じ破損がないことを検索した。

以下は設計担当が流すnextest filter。**実装担当は未実行**。GPUなし/ありは分ける。
ORは表ではなくコードブロックに記す。

GPUなし・登録/走査/永続/取消（CPU実sessionも含む）:

```text
test(ai::user_upscale_registry::)
```

CPU実sessionだけを先に確認する場合:

```text
test(ai::user_upscale_registry::cpu_tests::cpu_inspection_) | test(user_prepared_model_keeps_snapshot_contract)
```

生成ONNXだけを使用。vendor/ortのCPU対応DLLが前提。libtest子を一時data_dirへ向け、実profileを使わない。

GPUなし・選択/保存値/owner/LRU/表示:

```text
test(ai::upscale_slots::) | test(ai::upscale_selection::) | test(model_sessions::) | test(ai::model_catalog::) | test(ai::model_footprint::)
```

GPUなし・App/全context/連結読み共通の処理済み判定/Remote/管理UI/IME分類:

```text
test(user_registry_loading_app) | test(user_registry_handler_preserves) | test(final_ai_status_) | test(user_upscale_remote_choices) | test(remote_user_model_epoch) | test(remote_ipc::adjustment_value_tests::) | test(user_upscale_registration_small_viewport) | test(user_upscale_management_loading) | test(typing_singleline_helpers_have_exactly_one_test_or_reason)
```

全contextの新規testはWindows限定。mainと別contextの画素保持、削除時cancel、遅延完了拒否、連結読み共通判定解除を製品handler経由で検査する。

GPUあり・新規UI snapshot（`--lib`）:

```text
test(user_upscale_models::tests::gpu_tests::)
```

`user_upscale_list_light` / `user_upscale_list_dark` / `user_upscale_register_light` / `user_upscale_register_dark` の4枚。
PNG4枚は設計担当が作成済み（`9bc95a99d`）。1093×614の200%相当で、明暗・注意書き・折り返し・操作行を目視し、更新指定なしで比較する。
操作行の押下は別のheadless回帰で通常倍率と200%相当を検査する。

GPUあり・周辺snapshot（`--lib`、非GPU testも含む）:

```text
test(ui_dialogs::preferences::upscale_select::tests::gpu_tests::) | test(ui_mangajanai::)
```

補正パネルとAIバックエンドの設定ページの既存面も比較する。

統合（`--test integration`）:

```text
test(test_ai_upscale::) | test(test_tile_blend::) | test(ui_snapshot::)
```

portable構成でも登録/走査/owner/Remote/leaseの上記filterを確認する。
CPU-onlyのfilterへ広いUI moduleを足す場合は `& not test(gpu_tests::)` を付ける。
共有構造を変えているので最終gateは既定の `scripts/test-full.ps1`（時期は設計担当/統括が既存方針に従う）。
本体lib全件だけなら `scripts/test-lib-full.ps1` を使う。

検証binaryはcargo禁止と未コンパイルのため未作成。runnerのチェック成功後、設計担当が既定のbuild-dev/portable-smoke手順で用意する。

## 5. 利用者の実機確認候補

エージェントが操作する場合は別途、時間・入力・使い捨てdataの範囲を示して明示承認を得る。
以下は確認済みportable-smoke kitの写し/使い捨てdataで行う候補。実profileをエージェントが起動しない。

1. 環境設定→パフォーマンス→AIバックエンドの一覧。1093×614/倍率200%で4操作とスクロール、登録中の親OK/Cancel遮断。
2. 信頼できる手元ONNX（可変/fp16/fp32、2/3/4/8倍、固定64等）の追加。注意書き、CPU検査、名前/メモ、取消、同hash重複、日本語IME。
3. 補正パネル・U/Shift+U・リング・条件枠・Remoteで同じ名前/key。高画質で実行、軽量で灰色+案内、TensorRT選択中も本体DirectMLで実行。
4. 処理済みの見開き/連結読み/別ウィンドウで追加/改名後の結果保持。処理中/完了後に削除し、旧結果と遅い完了が戻らないこと。
5. 削除直後は容量が残り、終了・次回起動で消えること。再登録は新IDで旧選択が戻らないこと。設定だけを別dataへ移すと未登録no-op+注記。
6. 使い捨てregistryを壊し、元モデル/孤児/stagingを消さず書込み停止+1回通知。元ONNXのhash/更新時刻は不変。

## 6. 迷った点と残る確認

- 追加の設計判断を要する未解決点はない。隔離なし、削除だけ一括失効、読み込み待ちの条件は正本を優先した。
- RGB/0〜1か、固有のpaddingが不要かは機械検査で保証できず、UI/マニュアルの対応条件として残る。
- CPU の生成 fixture による ORT の検査と、新しい PNG 4 枚の比較は、設計担当の共有 runner で成功した (2026-12-14)。DirectML/CPU の実機での推論、3/8 倍の合成、実 IME、実モニタは未確認。
- masterへのmerge/commitはこの依頼で禁止されているため行っていない。検証・検収後の設計担当の判断に残す。

## 7. 設計担当runnerのコンパイルエラーへの対応（2026-12-14）

設計担当提供の `s3-errors.txt` / `s3-check.out`（本体libは1件、libテストは18件）を読んで修正した。
今回の修正でもcargo・git操作・製品起動は行っていない。副エージェントの起動も行っていない。

- 全画面の選択handlerに残っていた保存keyの不要なstatic制約を外した。処理は同期的で、補正値へ文字列をコピーするため、持込の動的keyを借用して渡せる。
  keyの元文字列を破棄した後もuser IDが保存される回帰を追加した。
- Remoteの回帰は削除後とLoading時のadmissionをローカル変数に保持し、検査closureへ一時値の参照を渡さない。
- 期待値のModelKindはBuiltinのRefへ包む方向だけに変換した。MangaJaNai判定はRefのBuiltin枝だけを照合する。
  パス照合の回帰もRefを扱う共通resolverと同じ受付時写しを使い、UserをModelKindへ潰さない。
- パネルの既存fixtureへ、持込一覧と管理操作の要求先の2引数を追加した。
- `hq_mode_admitted` は通常起動で使われず、test-scriptの受付でだけ使われていた。
  変数をなくし、同じcfgの受付で元の `hq_models.allows_high_quality()` を直接検査する。起動時の判定と案内は維持した。
- master由来のId非推奨・detached・tantivyの警告は変更していない。設計から外れる判断はない。

これらは実装担当のソース確認であり、コンパイル成功の報告ではない。設計担当runnerで3構成の再checkと関連テストを行う。
追加回帰のfilterは `test(fullscreen_user_model_selection_copies_a_dynamic_saved_key)`。

## 8. 設計担当runnerの関連テスト失敗への対応（2026-12-14）

設計担当の報告と `s3-tests.out` による前回差分の結果:

- 既定・テスト込み・portableのコンパイルは成功。
- GPUなしlibは1,582件中1,576成功。統合AI/タイル8/8、統合UI snapshot317/317、UI文字・カード検査は成功。
- 新規UI snapshot4枚は画像未作成による失敗。設計担当が生成するため、画像には触れていない。

今回の修正（実行検証は設計担当runnerへ残す）:

1. 生成fixtureのResizeをopset10の `[X, scales]` と宣言version10に統一した。
   NaN/±Infと複数IOの各拒否テストには正常側も追加し、拒否を専用メッセージの完全一致で照合する。
   ロード失敗が本来の拒否理由に代わって通ることを許さない。
2. 名前・メモの両方を除外からINPUT_TESTSへ移し、実際のモーダルをAppフレームから操作するASCII/日本語IME回帰を追加した。
   名前とメモの欄に安定したIDを付け、描画helperを分けてinventoryの6行窓が別の欄まで二重に分類しないようにした。
   テスト専用の固定snapshotを用い、文字入力だけで登録・保存・推論を始めないことも検査する。
3. 検索索引と描画は同じ見出し定数を使用する。索引の検査は実際の委譲先rendererを追い、呼出先と定数の使用も確認する。
   索引の値と実表示は変更せず、pages.rs内の文字列だけを探していた検査の前提を正した。
4. 環境設定のOK/Cancel回帰は、登録表Loading中の非user枠を実際にadmitして写しを比較する。
   製品の「既存モデルは待たず、user要求だけを待たせる」が正しい。テストがowner全体のReadyを求めた前提が誤りだった。
   従来のrevision/定義/保存/再読込の全assertを保ち、枠のOK後もuser要求が待ち続けるassertを追加した。
5. 製品で不要なUserUpscaleModelのSHA-256の写しを削除した。重複検査と永続化に必要なRecord/InspectedModelのhashは保持する。
   改名でhashが変わらない回帰は、正本の永続レコードで検査する。
   テスト専用pickerはcfg(test)に限定。実サービスのstartを使う起動回帰を追加し、LoadingからReady/ReadOnlyへの公開と破損時の無削除を検査する。
   libテスト構成でも本来のworker/command/保存経路が使用される。新しいallow/expectによる警告抑制は追加していない。

実装担当の内部確認: 変更Rustのstandalone整形・構文確認、UI文字検査、入力inventoryの窓と見出しの参照のソース照合。
cargo・rustc・テスト実行・git操作・製品起動・画像変更は行っていない。設計からの逸脱はない。
副エージェントはCPU fixtureの修正を分担したもので、プロジェクトの独立レビューではない。

再実行の重点filter:

```text
test(ai::user_upscale_registry::) | test(typing_user_upscale_) | test(typing_singleline_helpers_have_exactly_one_test_or_reason) | test(index_entries_are_unique_valid_and_placed_in_pages) | test(upscale_select_preferences_ok_publishes_and_cancel_leaves_owner_unchanged)
```

合わせて既定・テスト込み・portableとtest-script/all-targetsのcheck、警告検査を設計担当が再実行する。

## 9. 独立レビューP3への対応（2026-12-14）

設計担当が段3を `9bc95a99d` としてコミットした後、別会話で依頼した独立レビューの
ACCEPT WITH CHANGES（P3一件、名前欄の初回フォーカス・全選択）に対応した。

- ダイアログの型に名前欄の `TextInputDialogState` を含めた。改名は開くときにAwaitingFocus、
  追加は検査中にはClosedで、Reviewの初回採用時にだけopenする。既存のreview ID照合により再描画で要求を立て直さない。
- 名前欄を `show_singleline` で描画し、`select_all_on_dialog_open` を適用する。
  Openになった後は再選択・フォーカスの奪取をしない。入力inventoryも同じhelperへ更新した。
- `src/app/tests/typing/user_upscale.rs` に、改名と検査完了後の両方で、最初に名前欄を描いたAppフレームの全選択、
  次の可視フレームの文字入力による置換、その後の追加入力・カーソル移動を検査する回帰を追加した。
  改名ではメモ欄へ移動後にも名前欄がフォーカスを取り戻さないことを確認する。
- 設計担当が加えた注意書き、format_bytes、一覧snapshotのIdle状態、PNG4枚は戻していない。
  PNGは変更していない。登録画面2枚は新しい初回選択の見た目による差分が出る可能性があるので、設計担当runnerで比較する。

実装担当はcargo・git操作・製品起動・入力テスト実行を行っていない。修正後の実行検証は設計担当runnerへ残す。
再実行filterは `test(typing_user_upscale_) | test(typing_singleline_helpers_have_exactly_one_test_or_reason)`。

## 10. P3追補: 改名Windowの初回寸法測定（2026-12-14）

設計担当が `CharIndex` のテスト比較を `range.start.0..range.end.0` に直してコンパイルを通し、
321件中320件成功、改名の初回フレームだけ名前欄のenabled検査で失敗したと報告した。その変換は維持した。

原因は、eguiの新規Windowの初回更新が非表示・disabledの寸法測定になること。
`vendor/egui/src/containers/area.rs` の初期状態なし→sizing_pass→invisibleと、
`ui_builder.rs` のinvisible→disabledの契約を確認した。追加は検査中にこの段階を済ませるので、名前欄の初回表示では問題が出なかった。

テストは測定パスを表示フレームと誤認していた。一方、製品もその非操作パスでAwaitingFocusを消費し得る問題があった。
製品のcan_focusを、寸法測定でなく、可視かつenabledな欄に限定した。
テストは、改名の測定パスで実際の欄がdisabled・要求未消費・フォーカス未取得であることを検査し、
直後の最初の可視・有効フレームで全選択とOpenへの遷移を必須にした。
追加の検査中Closed、初回可視フレームの全選択、以後の置換・カーソル維持・フォーカス非奪取も保つ。
成功するまで待つループや任意のウォームアップは追加していない。

実装担当はソース確認とstandalone整形のみ。cargo・git操作・製品起動・テスト実行・PNG変更は行っていない。

## 11. 独立レビューP2: 他のwidgetのフォーカスによる初回要求の消費（2026-12-14）

設計担当が報告した独立レビューのP2一件に対応した。製品側で、検査中にキャンセルへ移ったフォーカスを
名前欄の初回要求の待機理由として扱っていたため、メモ入力後のEscapeでフォーカスが空くと遅れて名前欄を全選択し得た。

名前欄が操作可能な描画では、他のwidgetのフォーカスを観測した時点で既存のAwaitingFocusをOpenへ遷移させる。
非表示・disabledの寸法測定では要求を残す。共通の `ime_focus.rs` は変更せず、他のダイアログの待機条件は変えていない。

入力テストには、検査中のTabによるキャンセルへの移動、検査完了時のAwaitingFocus、
他のwidgetのフォーカスによる要求消費、メモのクリック・入力、Escape後のフォーカス非奪取と名前欄の選択範囲維持を追加した。
キャンセルの観測は受動的なcfg(test) probeで、フォーカスの注入や要求の状態の書き換えはしていない。

実装担当の自己確認はソース確認とstandalone整形のみ。cargo・git操作・製品起動・テスト実行・PNG変更は行っていない。
設計担当runnerの再実行filterは `test(typing_user_upscale_)`。

## 12. 独立レビューP3: キーボードで開き直したときの親フォーカス（2026-12-14）

設計担当から、§11のP2は独立レビューで解消、関連テスト322件成功との報告を受けた。
残るP3は、測定済みの子Windowを親の改名ボタンからSpaceで開いた場合に、
親のフォーカスでもAwaitingFocusを消費して初回全選択を失う製品側の問題だった。

設計担当の第一案を採用し、登録・改名・削除のDialog設定を一つの入口へまとめ、
開いた時点で現在のwidgetへ `Memory::surrender_focus` を適用する。
このAPIは現在のwidgetのフォーカスだけを外すため、親の描画状態や他のダイアログの変更は不要。
さらに、初回要求を消費する他widgetの判定は `read_response` のlayerが子のUIと等しい場合に限定した。
共通の `ime_focus.rs` は変更していない。追加の検査中に子のボタンへ移った場合は引き続き要求を消費する。

入力テストを追加し、子を一度開いてキャンセルし、親の改名ボタンへ実際のTab入力で移動し、
Spaceで開き直した最初の操作可能フレームで名前が全選択されることと、その後の入力で置換されることを検査する。
既存のP2回帰と寸法測定中の要求保持のテストは維持した。

実装担当の自己確認はソース確認とstandalone rustfmtのみ。cargo・git操作・製品起動・テスト実行・PNG変更は行っていない。
設計担当runnerの再実行filterは `test(typing_user_upscale_)`。
