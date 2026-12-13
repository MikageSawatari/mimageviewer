# §1.1072 / 登録表 §7.3 実装引き継ぎ (2026-12-13)

**2026-12-14 追補**: 利用者から独立レビュー REVISE と共有runnerの結果を受領した。
指摘1の判断待ちで止めた記録は §8。設計担当の「全画面からは取得画面を開かない」決定を受け、
指摘1〜6の差分を修正した。**今回差分のRust検証・再レビューは未実施**。指摘別の変更・回帰・自己確認は §9。

作業ツリー `G:\home\mimageviewer-aimodels`、ブランチ `feat/upscale-models-1073`。
2xNomosUni ESRGAN multijpg **fp32** の実装差分。未コミット。
**Rust のコンパイル・テスト・fmt、GPU推論、独立レビュー、設計担当の検収、実機確認は未実施**。
以下の成功は実装担当の自己確認だけであり、独立レビューの結果ではない。
cargo、コミット、ブランチ変更、stash、reset、外部取得・公開、製品起動、実プロファイルへのアクセスは行っていない。

## 1. 変更ファイルと要点 (行番号は runner の fmt 前)

| ファイル:行 | 要点 |
| --- | --- |
| `src/ai/model_catalog.rs:246` | 追加行。ID `nomosuni_2x`、表示名の正本、2倍/fp32、タイル192/256/192、HqPackExtra、取得識別情報、メニュー順、見積もり。通常拡大は6本、TRT workerは5本のまま |
| `src/ai/mod.rs:174` | ModelKind、網羅match、通常モデル数・2倍の倍率の回帰 |
| `src/hq_model_addon.rs:69` | 枠の追加モデル参照。`:147` の Admission は既存StartupCheckのUI投影。Missing/Local/Downloaded/Incompleteを区別し、旧4本の入口許可を維持 |
| `src/ai/upscale_slots.rs:149` | 取得した組の有無をモデル利用可否へ投影。明示選択のdigest、枠の既存digest、共通evaluate_model、publish時の取得状態保持 |
| `src/ai/upscale_selection.rs:44` | 追加モデルも写しを要する要求に分類。`:478` の明示解決を枠と同じ評価へ接続 |
| `src/ai/final_pipeline.rs:94` | 軽量時も追加モデルの要求を正常no-opの注記まで運ぶ。既存モデルの受付は維持 |
| `src/ui_dialogs/hq_model_addon.rs:55` | 起動結果と取得完了を単一publish_hq_admissionで投影。旧4本を手元から使う場合も追加モデルの取得画面を開ける。完了時に既存の全context AI失効を実行 |
| `src/lib.rs:2399` | boolへ縮めず、既存の起動判定をAppへ渡す |
| `src/app.rs:98038` | 追加モデルの明示要求にもPreparing受付を適用。`:98193` は未取得no-opをruntime初期化失敗で遮断しない |
| `src/ui_dialogs/preferences.rs:1353` | pickerの一回限りのUI要求。`:3337` で枠保存・取り込みのOKにも既存取得画面を接続。設定は通常の下書き→OKを維持 |
| `src/ui_dialogs/preferences/upscale_select.rs:31` | 未取得でも選択肢を表示。選択値を下書きに保持して取得画面要求を返す。クリック回帰と明暗2枚のsnapshotを追加 |
| `src/ui_dialogs/preferences/pages.rs:8154` | 6本に対する常駐数の説明を修正（上限5は維持）。追加写真モデルのDirectML使用を明記。pickerの要求回収 |
| `src/ui_dialogs/preferences/search_index.rs:802` | 常駐数の説明・2倍の写真モデルの検索語 |
| `src/ui_dialogs/preferences/transfer.rs:387` | 未取得の追加モデルを指す枠の取り込み→下書き→OK保存・取得画面の回帰。起動判定API追従 |
| `src/ui_adjustment_panel.rs:15135` | 全画面の補正パネルは取得を要求せず保存する。軽量で追加モデルを選ぶと高画質の案内 |
| `src/ui_fullscreen.rs:37135` | 追加モデルの軽量時の保存を許可し案内。全画面から取得要求は出さない。新しいキー操作は追加しない |
| `src/app/gamepad_input.rs:8325` | pickerの明示選択も取得を要求せず保存・案内する |
| `src/remote_ipc/container.rs:5925` | Remote AIの明示追加モデルにも同じ写しを渡す。`:18480` / `:18565` の追加回帰でno-op・再利用防止・書込み/プレビューを検査 |
| `src/previous_run_diagnostics/checkpoint.rs:35` | 診断用の網羅enumと変換 |
| `src/previous_run_diagnostics.rs:540` | 診断表示名を登録表へ接続 |
| `src/ai/model_footprint.rs:214` | 網羅matchと対象数24へ追従。数値自体は登録表から読む |
| `src/ai/model_sessions.rs:518` | ordinary fixtureを6本へ。既存の上限5・旧5本の再読込なしの回帰を維持 |
| `src/ai/runtime.rs:1507` | グループ対象のunleased load拒否の回帰に追加 |
| `src/ai/upscale/model_lease_tests.rs:109` | 既存の合成fp32 2倍グラフでprepare/infer/blend/finalizeを通し70×65→140×130。既存常駐上限の回帰は旧5本で維持 |
| `src/ai/first_request_950_tests.rs:82` | 既存の偽TRT worker fixtureで本体の経路へ渡り、workerを起動しない回帰 |
| `src/ai/upscale_selection/tests.rs:6` | 未取得、高画質、軽量のfinal選択と注記。代替モデルへ逃げない |
| `src/ai/upscale_slots/tests.rs:4` | direct/枠、取得前後digest、古い写しの不変、Preparing、既存直接要求のdigest=None |
| `src/app/upscale_slot_tests.rs:5` | direct/枠の表示・composite・保持の鍵が取得完了で変わる回帰 |
| `src/materializer.rs:4436` | direct/枠の実体化fingerprintが取得可否で変わる回帰。製品経路は既存のadmission/digestを共用 |
| `src/app/agent_settings_tests.rs:79` | MCPの非公開モデル項目・読み取り専用の条件枠を含む要求の全体拒否。既存Incomplete回帰のAPI追従 |
| `src/hq_model_addon/tests.rs:30` | indexに5モデル・LICENSE・NOTICE。取得量210MB。旧4本だけのfixtureを明示し、同じmanagerで追加モデルが取得後だけ解決できる回帰 |
| `src/mangajanai_addon/tests.rs:143` | 通常モデル6本、TRT worker集合不変の回帰 |
| `src/ui_dialogs/first_setup.rs:254` | headless回帰の起動判定API追従（製品の取得量は既存の登録表生成） |
| `tests/test_ai_upscale.rs:51` | vendor原本を明示して実際の2倍モデルを1回推論。原本無しは失敗 |
| `src/ui_dialogs/about.rs:312` | 第三者ライセンス一覧に作者・CC BY 4.0。出典リンクと無変更の表示 |
| `tools/hq_model/build_hq_addon.py:78` | 共通LICENSEに2xNomosUniの作者とライセンスを追加。モデル表は既存の登録表読取りのまま |
| `tools/hq_model/test_build_hq_addon.py:23` | 5本・219,829,990bytesの表と追加行の拡張性の回帰 |
| `tools/hq_model/NOTICE:46` | 作者、作者Release/ONNX出典、CC BY 4.0/legalcode、変換・変更無し。LFを維持 |
| `tools/hq_model/README.md:13` | 8資産への更新と旧4本/追加モデルの来歴の区別 |
| `README.md:166` | 追加モデルの第三者ライセンスと出典 |
| `installer/readme.txt:306` / `installer/readme_portable.txt:218` | 作者・出典・ライセンス・無変更の表示 |
| `htdocs/mimageviewer/index.html:1571` | 公開のライセンス一覧・出典・無変更の表示 |
| `htdocs/mimageviewer/manual/adjustment.html:280` | 2倍モデル・取得条件・未取得の注記・自動では選ばない説明 |
| `htdocs/mimageviewer/manual/faq.html:517` | オフライン移送の表。旧4本だけでは2倍モデルを使えないことを区別 |
| `docs/upscale-model-registry-plan.md:376` | §7.3の実装状態と採用バイト列、取得量を更新。§4.1のID例も実IDへ |
| `docs/model-bundle-slim-1051-plan.md:3` / `docs/model-bundle-slim-1051-implementation.md:3` | 旧4本の契約を維持した5本の組への追補。過去の資産・検証と今回を区別 |
| `docs/preset-and-adjustment.md:3` / `docs/spec.md:1` | 追加モデルの受付・写し・鍵・取得完了の失効 |
| `docs/ui-snapshot-policy.md:1` | 既存画像の更新対象と追加2枚、設計担当への引継ぎ |
| `docs/nomosuni-1072-implementation.md:1` | 本引き継ぎ |

## 2. 登録表から生成されない箇所の棚卸し

- ModelKind宣言とfallbackの網羅match、通常モデル数・倍率の固定期待値。
- 前回実行の診断enum/変換・診断表示名。HUD本体の名前は既にdisplay_label経由。
- footprintの網羅match・件数、session/runtime/lease fixture、旧4本だけの導入fixture。
- 環境設定の常駐数説明、検索語、pickerのUI要求とOK/取り込み経路。
- ローカルの補正パネル・既存モデル選択操作・パッドpickerは保存・注記だけとし、取得はメインの環境設定・取り込みへ集約。
- Remote AI実行入口の「枠だけ写しを取る」分岐を追加モデルにも拡張。
- About、README、配布readme、公開の説明/ライセンス/オフライン表、NOTICE、LICENSE生成文。

メニュー名・順序、from_str/as_str/display_label、倍率・タイル・精度、モード許可、session組、
取得集合・取得量・index検証、Remoteのモデル選択肢は登録表から生成される。
自動の対応、5つの直接KeyAction、TRT workerの5本、動画の3択は変更不要・追加なし。
ModelManagerのHqPackExtra解決 (`src/ai/model_manager.rs:250`) は既に取得した組限定であり、変更しない。
試験用旧4本を準備する `prepare_test_models.py` と LOCAL_EXPECTATIONS_ID も変更しない。

6つの鍵への接続は次の実装担当のソース自己確認による。Rustによる実証はrunner待ち。

| 鍵 | 接続 |
| --- | --- |
| 表示（compositeも含む） | `src/app.rs:97990` のselection_digest→AiSizeLimitKey→`:96101` / `:97949` の共有hash |
| 保持 | `src/app.rs:96149` が上のcolor_ai_hashを保持 |
| PDF保持 | `src/app.rs:96545` が同じFinalAiKeyのcolor_ai_hashを照合 |
| 実体化 | `src/materializer.rs:973` で同じadmissionのdigest、`:1962` でai_policyへ |
| Remote native cache | `src/remote_ipc/container.rs:5939` で同じ写しからdigest、`:5979` で鍵へ |
| Remote完了照合 | `src/remote_ipc/container.rs:6190` の受付時identityと`:6288` の現在identityが同じdigest規則 |

RemoteのAIジョブ・ページ表示・調整プレビューはAppと同じselection ownerを参照する。
前者の未取得正常完了と取得後の古いno-op再利用拒否、後二者の未取得モデル/枠の受付を回帰へ追加。

## 3. 公開資産 (生成済み・未公開)

`target/hq-addon`。モデル合計 **219,829,990 bytes**。表示は既存の計算で **約210 MB**。
indexのfilesは5モデル+LICENSE+NOTICEの7行、index自体を含めた公開資産が8つ。
旧出力は削除せず `target/hq-addon-four-before-1072` に退避した。vendor原本は読み取りだけ。

| ファイル名 | bytes | SHA-256 |
| --- | ---: | --- |
| `realesrgan_x4plus.onnx` | 33,606,180 | `0a06c68f463a14bf5563b78d77d61ba4394024e148383c4308d6d3783eac2dc5` |
| `realesrgan_x4plus_anime_6b.onnx` | 17,939,969 | `407dcced349e1ca397b28b86d1c866344f4a5fa3b0ec15503500dae83233caf8` |
| `4x_NMKD-Siax_200k.onnx` | 71,636,302 | `0e090d7dba554acc00b2c8fdf0524b9b8acd52de5daada4aba7f5c4ec50dcd78` |
| `2xNomosUni_esrgan_multijpg_fp32_opset17.onnx` | 67,026,730 | `9333285920b7c37469decca91418115c4aa4e7d13390a3dd604235240df82a66` |
| `dejpg_realplksr_otf.onnx` | 29,620,809 | `70832d4536202d7e83603debb7b3e47a798553f0b534e708a498a23939c905b2` |
| `LICENSE` | 1,922 | `59d362ae2c8b47c26a748075e57aee092ff2bb1fd8a36398c40621f7771fe959` |
| `NOTICE` | 3,841 | `124d225b8767ed4619eee1f846dbec74abc5bd123aa03fde934eec28ce8122ec` |
| `hq-model-index.json` | 1,748 | `949368410fd0868a80e576eb8944299f82c047f29de6d558cc8186dc474239f3` |

## 4. 決めたこと・設計との対応

- 表示名は登録表の1か所。メニューは写真の質感保持の直後。TRT欄は既存の行に合わせ256だがworker対象外。
- memory_mib=425は§10.1のfp32推論中の最大。processing_ms=3512は、同じ道具の写真2048×1536での比
  `3063/5946` を既存x4plusの1920×1080目安6817msに掛けた見積もり。直接計測した時間ではない。
- 欠落/手元/確認未完では追加モデルは未取得。Incompleteの旧4本に対する入口許可・通知は維持。
- 新しい導入判定・worker・走査・取り直し互換・移行は追加しない。新IDは未出荷、既存保存値の意味は維持。
- 環境設定は既存の下書き/OK/キャンセル境界を維持。選択時に取得画面を開き、OKで値を保存する。
  JSON取り込みも下書き/OK経由。MCPはモデル項目が環境設定表の公開外、条件枠は既存の読み取り専用なので、全要求拒否のまま。
  取得画面の「高画質にする」を明示的に選んだ場合は、開いている環境設定のモードにも反映する。
  その後のOKが古い軽量の下書きでモードを戻さないよう、同じ確定操作で両者を揃える（枠の下書きは保持）。
- 常駐上限1〜5は変えない。旧5本すべてを保てる動作は維持し、新たな6本全部を保てると誤読される説明を直した。
- 長い取得は既存のモデルレス画面を再利用する。再構築や再試行の専用状態は加えない。
  まれな失敗は既存のログ+通知の扱い。設計からの意図した逸脱はない。

## 5. 自己確認・runnerへ渡すfilter

実装担当の自己確認: Python tools **8件成功**、8資産の生成と `--verify-assets` 成功、
UI文字検査0、製品ページ61カード/超過0、`git diff --check` 成功。
通常のPython一時フォルダはWindows ACLで5件が実行不能だったため、作業ツリーのtarget内の一時領域へ限定し、
テストプロセス内だけmkdirの0700を0777へ置換して親ACLを継承するラッパーで再実行した。
製品・テストコードの検査は差し替えていない。削除・移動・改名の試験は一時フォルダだけ。

Rustは一度も実行していない。設計担当がfmtと通常/portable/dev-toolsのコンパイルを行ってから次を流す。

| 種別 | nextest filter / 対象 |
| --- | --- |
| GPUなし、新規重点（lib） | `test(nomosuni) & !test(gpu_tests) & !test(test_ai_upscale::)` |
| GPUなし、登録表/利用可否/導入（lib） | `test(ai::model_catalog::) | test(ai::pipeline_scale_tests::) | test(ai::upscale_slots::) | test(ai::upscale_selection::) | test(hq_) | test(ai::model_manager::)` |
| GPUなし、所有/入力/経路（lib） | `test(ai::model_sessions::) | test(ai::upscale::model_lease_tests::) | test(ai::first_request_950_tests::) | test(app::upscale_slot_tests::) | test(app::agent_settings) | test(upscale_select_preferences) | test(ai_upscale_resident_limit_preferences) | test(ui_dialogs::preferences::transfer::) | test(slot_remote_) | test(upscale_slot_remote_) | test(edit_fingerprint_distinguishes)` |
| GPUなし、周辺（lib） | `test(ai::model_footprint::) | test(previous_run_diagnostics::) | test(mangajanai_addon::) | test(video::upscale::job::) | test(mode_radios_read_the_table) | test(mode_footprint_tooltips)` |
| GPUあり、実モデル（integration） | `test(test_ai_upscale::test_nomosuni_2x_real_model_dimensions)`。vendor原本とORT/DMLが必須、欠落はskipしない |
| GPUあり、既存拡大/合成（integration） | `test(test_ai_upscale::) | test(test_tile_blend::)` |
| UI snapshot（lib、GPU描画） | `test(nomosuni_model_picker_options_) | test(upscale_select::tests::gpu_tests::)` |
| UI snapshot（integration） | `test(ui_snapshot::hq_model_) | test(ui_snapshot::startup_dialogs_small_viewport) | test(ui_snapshot::startup_dialogs_refit_after_viewport_resize)` |
| portable（lib） | `test(hq_) | test(ai::model_catalog::) | test(ai::upscale_slots::) | test(ai::model_manager::)` |
| CLI統合（dev-tools、integration） | `test(hq_model_cli::)`（既存の隔離データによる欠落案内回帰） |
| tools | `python -B -m unittest discover -s tools/hq_model -p "test_*.py"` と `python -B tools/hq_model/build_hq_addon.py --verify-assets target/hq-addon` |

snapshotは既存画像の更新だけでは選択肢が開いた状態を覆えないため、上記の**明暗2枚を追加**した。
取得画面・初回設定の取得量は既存画像の更新で足りる。高画質のモデル目安/常駐数説明を写す既存画像も差分候補。
PNGの生成・更新・目視は設計担当。更新指定なしの再比較まで必要。
最終の全件gateは設計担当の共有runnerで、既存の有効なledgerと今回の範囲に従う。

## 6. 利用者の実機確認の候補 (未実施)

1. 手元の旧4本だけで高画質を使う状態から、全画面で2倍モデルを明示選択。取得画面は開かず選択値が残り、画像は未取得の注記付きで拡大しない。環境設定のAIへ移り、条件枠でそのモデルを選ぶと取得画面が開く。
2. 環境設定の大きさ/画像タイプの枠で選択し、OK→再起動後も定義が残る。キャンセルでは下書きが破棄される。軽量ではModeRestrictedの扱い。
3. 組全体の取得後に同じ画像・同じ枠を開く。古いno-opが残らず2倍処理へ移り、旧4本も取得した組から使われる。
4. TensorRTを選んだ環境でも2倍モデルは本体DirectMLで処理し、動画の選択肢は従来のまま。自動選択で追加モデルへ変わらない。
5. 表示・書き出し・RemoteのAI/ページ/プレビューで未取得と取得後の結果が揃う。写真の品質・タイルの継ぎ目・処理時間を利用者の画像で確認。
6. Aboutの作者・出典・ライセンス表示、210MBの取得量、オンラインで取得したフォルダを移したオフライン環境での利用を確認。

このセッションではビルドも起動も禁止のため、確認用バイナリは作成していない。
実機の起動・入力を伴う検証は、設計担当が具体的な範囲を示して承認を得る。

## 7. 迷った所・残件

- 「環境設定で選択値を保存」は既存のOK保存の意味に合わせた。取得画面を開くだけで下書き全体を勝手に確定しない。
- 取得した組の有無はモードと独立に写しへ入れ、評価時にモードを先に判定する。鍵のモード成分は既存経路を使う。
- 表示名は仮案のまま。見積もりは比から置いた値で、後の実測による調整対象。
- Rust型検査・テスト・fmt、全件gate、独立レビュー、snapshot生成/目視、実GPU/利用者の実機確認は設計担当に残す。未受領の結果は記録していない。

## 8. 独立レビュー REVISE の再調査・停止 (2026-12-14)

### 受領した結果 (実装担当の実行結果ではない)

利用者からの報告: 別会話の GPT-6.1 Sol / xhigh / read-only による独立レビューは
**REVISE (P1なし、P2×4、P3×2)**。設計担当のrunnerではfmt・portable core check成功。
関連lib715件中714件成功、`ordinary_prepared_requests_release_on_success_cancel_error_and_panic` が失敗。
dev-toolsの `hq_model_cli::` 1件、Python8件、資産照合、試験スクリプト回帰、warning gate72件は成功。
これらは修正前の受領証拠であり、再修正後の成功証拠ではない。

### 指摘1: 既存の描画経路と凍結範囲の境界 — 未実装で停止

今回の指示は「新しい描き分けを足さない」「メインのフルスクリーンだけを優先」かつ、
既存経路の利用がdetachedの述語/viewport分岐に触れるなら、実装せず停止する、という条件。
既存の次の経路をコードで照合した (以下はrunnerのfmt後の行番号)。

| 経路 | 根拠と、そのまま追加できない理由 |
| --- | --- |
| 全画面内の追加モデル画面 | `src/ui_fullscreen.rs:29994` の `render_fs_body` は共通の描画本体。`:32599` がembedded、`:32612` が専用viewportから呼ぶ。`:29743` でdetachedを判定して同じ本体へ渡すので、`:32468` 付近へHQを無条件追加するとdetachedでも描かれる |
| 深度/MangaJaNaiの既存導線 | `src/ui_fullscreen.rs:32469` / `:32475` がmounted-owner述語を通す。`src/app/depth_dialog.rs:40` の共通判定と`:86` のMangaJaNai側は、`:27` のowner-surface解決を使う。独立viewerの生存判定は`:14`（detachedのactive/alive判定を含む）。メインの全画面だけの描画フックではない |
| 書庫変換の既存導線 | `src/ui_fullscreen.rs:32501` は共通本体の `!embedded` 経路。`src/app/update_phases.rs:2202` の宛先解決は投影context・main-backdrop・embedded・viewer presentationを判定する。既存のdetached宛先は凍結対象で、§1.1066 r6の経緯も `docs/detached-rework-plan.md:9761` 以降に記録されている |
| main側の汎用ダイアログ述語 | `src/app.rs:70267` の `main_window_should_draw_export_dialogs` も `viewer_session_is_detached_or_switching` を含む。これを新しいHQ描き分けに使うことも、今回の条件では進めない |

したがって、調べた既存経路へそのまま追加する案はdetachedの今の動作を変える。
メインだけに限定するための新しいdetached判定やviewport分岐は指示に反するので追加しない。
**今回、detached述語・viewport分岐・HQ画面の描画経路・テストには変更を加えていない。**
描画先を観測する回帰も未追加。内部状態だけのテストを修正済みの証拠とはしない。
進めるには、許可される既存経路/変更範囲について設計判断が必要。
凍結範囲へ入る場合は、指示どおり実装・独立レビュー・設計の三者の合意と§11記録を先に要する。

### 残りの指摘のソース照合 (停止時点、すべて未修正)

| 指摘 | 確認したこと / 次の修正と検証 |
| --- | --- |
| 2 / P2 軽量時の入口 | `src/adjustment.rs:395` で除外、`src/ui_fullscreen.rs:37134` 付近の受付でも拒否する。白黒漫画は `src/ui_mangajanai.rs:99` のenabled-uiで灰色にし、`:157` で高画質の案内を出す。キー受付も `src/ui_dialogs/mangajanai_addon.rs:229` 付近で保存済み選択を維持して案内する。追加モデルについて共通メニュー・保存受付・灰色/案内を揃える修正は未着手。既存5本の見え方は変えていない |
| 3 / P2 常駐テスト | **現ソースでは指摘が当たる**。`src/settings.rs:8572` の既定上限は3、`src/ai/model_sessions.rs:53` がそれを使う。`:518` のORDINARYは6本。`:251` のcacheはacquire後releaseし、`:168` で上限へtrimするので、`:626` から6本を順にcacheした後の通常モデルは末尾3本。`:633` の `ORDINARY[2..]` は4本を検査し、退役済みのindex2を含む。次は末尾3本の存在と先頭3本の退役を確認する。runnerで失敗しなかった理由は未特定で、実行時に落ちたとは報告しない。停止条件に従いテストはまだ変えていない |
| 4 / P2 異常グラフ | `src/ai/upscale/model_lease_tests.rs:619` は全モデルに2倍fp32グラフを渡す。NomosUniには正常な組合せなので、失敗とlease解放を確認できない。2倍要求に4倍グラフを渡すだけでは、既存の出力検証が余分な領域を切り出して通し得るため不十分。確実に寸法不足になるグラフ等を使って、成功/取消/失敗/panicそれぞれのlease解放を維持する修正が必要。未着手 |
| 5 / P3 古い文書 | `htdocs/mimageviewer/manual/settings.html:1058` と`:1552` に指摘どおり旧構成の説明が残る。`146` / `4 モデル` の検索では、モデルと無関係の数値・計測履歴も該当する。旧4本の来歴や検証の説明は保持して、現行構成の説明だけを更新する修正は未着手 |
| 6 / P3 最速の断定 | `src/ui_dialogs/preferences/pages.rs:8251` に追加モデルも含めた「最速」の断定が残る。比較していないモデルについて、TensorRT選択時にもDirectMLを使う事実だけへ改める修正は未着手 |

今回の作業は読み取り調査と本引き継ぎの追記のみ。cargo・commit・製品起動・実プロファイル操作・外部取得は行っていない。
実装担当によるRustテスト/新しいPythonテストの実行はない。指示1の停止条件が解決するまで、修正完了や再レビュー成功を主張しない。

## 9. REVISE 指摘1〜6の修正 (2026-12-14、Rust再検証待ち)

設計担当の決定を受領し、§8の停止を解除。停止対象を指摘1以外にも広げた前回の対応は訂正し、
2〜6も修正した。以下は実装担当の自己確認による差分説明であり、修正後の独立レビュー結果ではない。
§8のrunner成功/失敗は修正前の証拠として保持する。

### 指摘別の変更と回帰

| 指摘 | 変更 (file:line、今回のrunner fmt前) | 追加・変更した回帰 |
| --- | --- | --- |
| 1 / P2 全画面で取得画面が見えない | `src/ui_fullscreen.rs:37135`、`src/ui_adjustment_panel.rs:15135`、`src/app/gamepad_input.rs:8325` の全画面入口から取得要求を外した。`src/ui_dialogs/hq_model_addon.rs` の `offer_extra_hq_for_selection` 自体も削除。保存値は従来の編集ownerで保存する。`src/ai/upscale_slots.rs:131` の共通NotDownloaded注記へ「環境設定の AI から取得できます」を追加。入口別の注記は作らない | `src/ui_fullscreen/upscale_slot_input_tests.rs:4` はUが使う共通受付で保存・取得要求無し・final選択のNotDownloadedと注記を検査。軽量ではModeRestrictedと高画質の案内を検査。`src/ui_adjustment_panel.rs:2837` と `src/app/gamepad_input.rs:15154` は実際の各保存入口で値保持・取得要求無しを検査。メインは既存 `nomosuni_local_preferences_save_selection_and_completion_changes_admission` / `nomosuni_import_keeps_unavailable_slot_in_draft_and_ok_opens_download` とpickerのクリック回帰を維持（旧全画面用helperを呼ぶ検査はmainのrequestへ変更） |
| 2 / P2 軽量で入口が消える | `src/adjustment.rs:384` の共通選択許可は実行許可から分離し、軽量時だけHqPackExtraの保存を追加許可。実行用のallows_light=false・ModeRestrictedは維持。`:396` が高画質の案内の正本。`src/ui_fullscreen.rs:37135` の受付も同じ許可を使う。`src/ui_mangajanai.rs:57` / `src/ui_dialogs/preferences/upscale_select.rs:41` は追加モデルだけ薄い色にし、保存・案内する。`src/app/gamepad_input.rs:11831` / `:11239` の表示も追加モデルの色だけを弱める。既存5本のfilter・受付・色は維持 | `src/adjustment.rs:1883` の `nomosuni_light_menu_preserves_released_visibility_and_saves_restricted_selection` は追加分を除いたLightの既存キー列の完全一致、旧5本の受付不変、追加モデルの選択許可と実行禁止を別々に検査。`src/ui_mangajanai.rs:259` の実radioクリックは軽量の値保持と案内を検査。上記全画面3入口のLightケース、padの薄くするindex、環境設定のクリック回帰にも接続 |
| 3 / P2 常駐の期待値 | `src/ai/model_sessions.rs:633` を末尾3本の存在に修正し、`:636` で先頭3本の退役も検査する。上限3とMangaJaNaiとの独立性・peak=5は維持 | 既存 `groups_remain_independent_for_mono_only_and_ordinary_model_pressure` を修正。指摘は現ソースでは当たる。runnerでこのテストが失敗しなかった理由は特定できていない。実装担当が失敗を実行観測したとは扱わない |
| 4 / P2 2倍に異常グラフが正常 | `src/ai/upscale/model_lease_tests.rs:615` で要求倍率より小さいグラフを選ぶ（4倍要求→2倍、2倍要求→1倍）。1倍は `src/ai/upscale/fixtures/resize_f32_1x.onnx`（319bytes）を追加。2倍の既存合成グラフからNCHWのscalesを[1,1,1,1]へ変更し、graph名を1xへ変更した試験専用ファイル。作者モデルは変更しない | 既存 `ordinary_prepared_requests_release_on_success_cancel_error_and_panic` の異常経路だけを修正。成功・取消・意図したpanic・失敗後のlease=0は維持する。出力の大きいグラフは切り出して通り得るので、単に2倍要求へ4倍を渡す案は採らない |
| 5 / P3 旧構成の文書 | `htdocs/mimageviewer/manual/settings.html:1058` を5本/約210 MB、`:1552` を通常6本/常駐上限5へ変更。`docs/ai-session-limit-952-plan.md:76` の説明案も現行構成へ変更。`docs/model-bundle-slim-1051-plan.md` §5.4・§6.2・§8.1の取得量を5本/約210 MBへ追従。`docs/upscale-model-registry-plan.md:347` は現在の取得物が5本であることを明記 | `146` / `4 モデル` / `4 本` / `4本` と常駐説明をソース検索。旧4本のhash/手元採用/元の同梱から除いた経緯・過去の4モデル計測・無関係な146の数値は保持。文書文字列だけを複写するテストは追加しない |
| 6 / P3 最速の断定 | `src/ui_dialogs/preferences/pages.rs:8251` から「DirectML が最速」を削除。TensorRT選択時にもDirectMLで動くという事実だけにした | 同ページと `preferences/search_index.rs` を検索し、同じ断定が索引には無いことを確認。UI文字検査で確認。比較していないTensorRTの性能について新しい主張は追加しない |

### 指摘1の簡素化とdetached凍結の確認

採用は「全画面で取得画面を描く経路そのものを足さない」。長い取得を全画面・detachedの所有/描画先へ
結び付ける組合せを作らず、メインの環境設定・取り込みへ集約する。
`docs/upscale-model-registry-plan.md:376` に設計担当指定の1行を追記した。
`htdocs/mimageviewer/manual/adjustment.html:280`、`manual/faq.html`、`docs/spec.md`、
`docs/preset-and-adjustment.md` も全画面では注記だけ・取得は環境設定とする説明へ合わせた。

- `src/ui_fullscreen.rs` の製品差分は `apply_fullscreen_ai_model_selection` の選択受付と案内だけ。
  `render_fullscreen_viewport_with_outcome` から `fs_trace_viewport` 手前までの描画実装は、HEADと改行正規化後に完全一致することをPythonで照合した。
  **全画面のviewport生成/分岐、ダイアログの描き分けは追加していない。**
- `src/app/depth_dialog.rs` / `src/app/update_phases.rs` / `docs/detached-rework-plan.md` もHEADとの完全一致を照合。
  detached述語・既存の深度/MangaJaNai/書庫変換のviewport解決・§11へ変更を入れていない。
- `src/ui_adjustment_panel.rs` は保存handlerの案内、`src/app/gamepad_input.rs` は保存handlerと薄い色の項目表示だけ。
  padの項目の色条件は追加したが、Window/viewport/描画先を選ぶ分岐ではない。
- 製品の取得要求call siteは初回設定とメインの環境設定だけ。`src/app.rs:109677` の既存main描画呼出しを維持し、全画面へは追加しない。
  設定取り込みは既存の環境設定の下書き→OKを共用する。

白黒漫画のLight時は `src/ui_mangajanai.rs` のenabled-uiと高画質の案内、キーでは
`ui_dialogs/mangajanai_addon.rs` の高画質を使う旨のwarningと保存済み値の保持を確認した。
追加モデルは指示どおり「選択値は保存する」を守るため、薄い色でもクリック/キー/パッドの保存を許可し、
実行側でModeRestrictedとする。旧5本の見え方・受付をこの機会に変更していない。

### 今回の自己確認と未実施のgate

実装担当の自己確認:

- 新しい1倍と既存2倍/4倍の合成fixtureはPythonの `onnx.checker` で検証成功。
  ONNX ReferenceEvaluatorで入力[1,3,8,7]を渡し、出力が各[1,3,8,7] / [1,3,16,14] / [1,3,32,28]になることを確認。
  1倍は入力との画素完全一致も確認した。製品の推論・ORTのRust経路を実行した結果ではない。
- UI文字検査0、製品ページ61カード/超過0、8資産の `--verify-assets` 成功。
  公開資産は§3のバイト列のまま。Python tools8件は§8の受領成功を再利用し、今回toolsの検査対象を変えていない。
- 全画面描画実装とdetached関連3ファイルのHEAD一致、取得要求call siteの検索、古い公開数字と最速の断定の検索を実施。
- `git diff --check` 成功。cargo/fmt・製品起動・実プロファイル操作・commit/branch/stash/reset・外部取得/公開は行っていない。

**今回のRustコンパイル・テスト・fmt、snapshot生成/比較、独立再レビュー、実機は未実施**。
runnerはまず既存の失敗と今回変更した常駐テストを狭く再確認し、その後UI入口を含む関連filterへ広げる。

| 種別 | filter |
| --- | --- |
| GPUなし・失敗の修正と常駐 | `test(ordinary_prepared_requests_release_on_success_cancel_error_and_panic) | test(groups_remain_independent_for_mono_only_and_ordinary_model_pressure)` |
| GPUなし・6指摘の重点 | `test(nomosuni) & !test(gpu_tests) & !test(test_ai_upscale::)` |
| GPUなし・周辺 | `test(adjustment::) | test(ui_mangajanai::) | test(upscale_slot_input_tests::) | test(ai::model_sessions::) | test(ai::upscale::model_lease_tests::) | test(upscale_slot_ring_menu_) | test(hq_) | test(ui_dialogs::preferences::transfer::) | test(gamepad_ring_picker)` |
| UI snapshot | `test(nomosuni_model_picker_options_)` の2枚はLightで薄い選択肢を開くfixtureへ更新。取得量/初回設定は§5の既存画像も確認。PNG更新・目視・更新指定なしの比較は設計担当 |

新しい `src/adjustment.rs`、`src/ui_mangajanai.rs`、`src/ui_fullscreen/upscale_slot_input_tests.rs`、
`src/ai/upscale/fixtures/resize_f32_1x.onnx`、`htdocs/mimageviewer/manual/settings.html`、
`docs/ai-session-limit-952-plan.md` の差分も、§1の初回差分一覧に加えて今回の対象となる。
実機候補は全画面のU/補正パネル/パッドで取得画面が開かないこと、Lightの保存と案内、
メインの環境設定/取り込みで取得画面が開くこと。実装担当は起動していない。

## 10. 再レビューの残り1件: サイズ上限外でも選択時に取得を案内 (2026-12-14)

### 受領した結果と原因

同じ独立レビュー担当の再レビューはREVISE、P2が1件。前回の指摘2〜6は解消、指摘1も確認済みとの報告を受領した。
設計担当のrunnerでは、**今回の修正前の差分**についてfmt・portableのcheck、関連lib751件、
dev-toolsの `hq_model_cli::` 1件、tools・試験スクリプト・warning gateがすべて成功した。
この結果を今回追加したコード・テストの実行結果としては扱わない。

原因は、選択時の案内が `upscale_model_mode_guidance` のモード制限だけを見ていたこと。
高画質で未取得の案内は、実行側の `NotDownloaded` の結果にだけ付いていた。
`src/app.rs:96091` はサイズ上限外でAI要求を作らず、`src/ai/upscale_selection.rs:473` も
利用可否の評価より前にサイズで戻るため、6000×4000/上限4096などでは取得の案内が出なかった。

### 修正と対象入口

| 対象 | 今回の変更 |
| --- | --- |
| 共通の選択時案内 | `src/ui_dialogs/hq_model_addon.rs:82` に `App::upscale_model_selection_guidance` を追加。軽量時は既存の高画質案内を優先し、それ以外は `self.upscale_selection.capture()` の写しを `evaluate_model` で評価する。`NotDownloaded` のときだけ、実行結果と同じ `UnselectedReason::note()` を返す。ファイルの検査や取得要求、新しい状態は追加しない |
| U・全画面のモデル選択 | `src/ui_fullscreen.rs:37155` を共通案内へ接続。2つの入口は既存の `apply_fullscreen_ai_model_selection` を引き続き共用する |
| 補正パネル | `src/ui_adjustment_panel.rs:15239` を共通案内へ接続。保存受付の条件は維持 |
| ゲームパッド | `src/app/gamepad_input.rs:8325` を共通案内へ接続。同値選択時の案内もこの関数を使う |
| 設計書 | `docs/upscale-model-registry-plan.md:377` に、上限外でもメモリ上の利用可否から選択時に案内すること、軽量時は高画質の案内を優先することを追記 |

利用可否の供給元は従来どおり `publish_hq_admission` の起動時判定/取得完了の投影であり、
案内も実行も同じ `UpscaleSelectionOwner` の写しを読む。UIスレッドで新しいI/Oを行わない。
選択値の保存、全画面から取得画面を開かない動き、メインの環境設定/取り込みから開く動きは維持する。
公開マニュアルの「全画面では注記で環境設定からの取得を案内する」という説明に変更は不要。

### 回帰テスト (追加・更新、実行は設計担当)

| 場所 | テストと検査内容 |
| --- | --- |
| `src/ui_fullscreen/upscale_slot_input_tests.rs:4` | 新規 `nomosuni_fullscreen_selection_guidance_above_size_limit`。Uとモデル選択の共通handlerをそれぞれの識別子 `U` / `AI` で実行 |
| `src/ui_adjustment_panel.rs:2837` | 新規 `nomosuni_adjustment_panel_selection_guidance_above_size_limit`。補正パネルの編集handlerを実行 |
| `src/app/gamepad_input.rs:15158` | 新規 `nomosuni_gamepad_selection_guidance_above_size_limit`。全画面pickerの作成と確定handlerを実行 |
| `src/ui_dialogs/hq_model_addon.rs:367`・`:397` | 既存 `nomosuni_local_preferences_save_selection_and_completion_changes_admission` に、取得完了前には共通案内があり、完了通知の投影後には消える検査を追加 |

新規3テストはいずれも60×40画素/上限40の小さなfixtureを保持する（6000×4000/4096と同じ上限外の条件）。
起動判定の `Local` / `Downloaded` と高画質 / 軽量の4組を使い、保存値が `nomosuni_2x`、
`final_ai_key_for_pixels` が `None`（上限のためAI要求なし）、取得画面の要求なしを検査する。
トーストは「高画質+手元の4本」で取得案内あり、「高画質+取得済み」で取得案内なし、
軽量では取得の有無によらず高画質の案内を出し、取得案内は出さないことを検査する。

GPUなしの重点filter:

```text
test(nomosuni) & (test(guidance_above_size_limit) | test(local_preferences_save_selection_and_completion_changes_admission))
```

周辺は前節の `test(nomosuni)` / `test(upscale_slot_input_tests::)` / `test(hq_)` を再利用できる。
新しいレイアウトや文言はなく既存のトースト経路を使うため、今回のためのsnapshot追加/更新は不要。
前回から保留しているsnapshot更新の担当と範囲は変えない。

### 実装担当の自己確認と未実施

- `python -B scripts/check_ui_glyphs.py` は0件、`git diff --check` は成功。
- 共通案内のsourceを確認し、実行ownerの写しの読み取りと既存のモード判定のみで、ファイルI/O・取得呼出しを追加していないことを確認。
- Pythonで `src/ui_fullscreen.rs` の `render_fullscreen_viewport_with_outcome` から `fs_trace_viewport` 手前までをHEADと改行正規化後に比較し、完全一致。
  `src/app/depth_dialog.rs` / `src/app/update_phases.rs` / `docs/detached-rework-plan.md` もHEADと完全一致。
  **描画先・viewport・detached述語へ新しい分岐を追加していない。**
- 今回 `src/app.rs` / `src/ai/upscale_selection.rs` は変更していない。サイズを利用可否より先に当てる実行規則を維持。
- cargo/fmt・Rustテスト・製品起動・実プロファイル操作・commit/branch/stash/reset・外部取得/公開は行っていない。
  今回追加/更新したRustテストの実行、コンパイル、独立再レビュー、実機確認は未実施。

実機候補は手元の4本で高画質、上限4096の6000×4000の写真でU/モデル選択/補正パネル/パッドから選び、
保存と取得案内、取得画面を開かないことを確認する操作。取得済みでは取得案内が消え、軽量では高画質の案内になることも候補。

## 11. 3回目のレビュー: 枠を選ぶ場合も参照先全体から案内 (2026-12-14)

### 受領した結果・原因と設計判断

同じ独立レビュー担当の3回目の判定はREVISE、P2が1件との報告を受領した。
前回修正後の設計担当runnerはfmt・portableのcheck、関連lib1,129件、dev-tools1件、
tools・試験スクリプト・warning gateがすべて成功。**今回の修正前の結果**であり、今回の実行結果ではない。

共通案内で直接のモデルを `ModelKind::from_str` で解釈していたため、`select:1`〜`select:5` が抜けていた。
今回は設計担当の決定に従い、枠の条件を案内のために評価せず、参照先のどこかに追加モデルがあれば案内の対象とする。
大きさや画像の種類ごとに案内を決め直す組合せを作らない。軽量では高画質モードの案内を優先する。

### 変更したファイルと接続

| 場所 | 修正 |
| --- | --- |
| `src/ui_dialogs/hq_model_addon.rs:83` | 共通案内の引数を `UpscaleRequest` に変更。直接指定は1モデル、枠は `UpscaleSelectionSnapshot::slot` の `rule.candidates()` 全体を対象とする。モードの案内を先に探し、それが無い場合に同じ写しの `evaluate_model` で `NotDownloaded` を探す |
| `src/ui_fullscreen.rs:37155` | Uと全画面のモデル選択の共通handlerで、保存用の文字列を `UpscaleRequest::from_saved` で渡す |
| `src/ui_adjustment_panel.rs:15265` | 補正パネルも同じ要求型で共通案内へ渡す |
| `src/app/gamepad_input.rs:8325` | ゲームパッドも同じ要求型で共通案内へ渡す。同値の再選択も既存の案内経路を維持 |
| `docs/upscale-model-registry-plan.md:378` | 枠の条件を再評価せず、参照先全体と利用可否の写しから案内する設計判断を追記 |

設定から枠を別途読み直さず、枠・利用可否とも実行ownerの同じ写しを参照する。
条件の `evaluate` / `selected`、画像の解析、ファイルI/O、取得要求は共通案内から呼ばない。
保存値や実行時の選択・サイズ上限の規則は変更していない。公開マニュアルが説明する動きも変わらない。

### 追加・更新した回帰テスト (実行は設計担当)

- `src/ui_fullscreen/upscale_slot_input_tests.rs:4` の `nomosuni_fullscreen_selection_guidance_above_size_limit`、
  `src/ui_adjustment_panel.rs:2837` の `nomosuni_adjustment_panel_selection_guidance_above_size_limit`、
  `src/app/gamepad_input.rs:15160` の `nomosuni_gamepad_selection_guidance_above_size_limit` を拡張。
  各入口で直接指定と5枠を選択する。1〜4枠は大きさ条件の「以上」の側に追加モデルを置き、閾値を `u64::MAX` として
  実際の60×40画素では選ばれない条件側でも案内することを検査する。5枠目は追加モデルを参照しない対照とする。
  高画質/軽量と手元の4本/取得済みの4組で、値の保存、取得/高画質の案内、案内なしの対照、
  AI要求なし（上限40）、取得画面なしを検査する。各選択の前に記録したトーストを消し、前の案内で検査が通らないようにする。
- `src/ui_dialogs/hq_model_addon.rs:361` に `nomosuni_slot_guidance_reads_all_snapshot_candidates_without_rule_evaluation` を追加。
  大きさ条件の2候補と画像種類条件の4候補それぞれに追加モデルを置き、5枠目の案内が直接指定と一致することを検査する。
  直接指定の期待値も明示し、未取得/取得済み・高画質/軽量を検査する。
  設定値は枠なし、写しには枠ありと意図的に食い違わせ、写しを参照することを検査する。
  空の枠・なし・自動・未知の値では案内を出さないことも検査する。
- 既存 `nomosuni_local_preferences_save_selection_and_completion_changes_admission` の呼出しも要求型へ合わせた。
  取得完了前後の案内の検査は維持する。

GPUなしの重点filterは `test(nomosuni) & (test(guidance) | test(completion_changes_admission))`。
周辺は前節の `test(nomosuni)` / `test(upscale_slot_input_tests::)` / `test(hq_)` を再利用できる。
既存のトーストへの接続だけで、レイアウト・文言は増やしていないため、今回のsnapshot追加/更新は不要。

### 実装担当の自己確認と未実施

- UI文字検査0件、`git diff --check` 成功。
- Pythonで、共通案内が要求型と写しの候補列挙を使い、条件評価・設定の枠の再参照・I/O・取得呼出しを足していないことをsource確認。
  3入口のテストに5枠・参照なしの対照・モードと取得状態・サイズ上限の検査があることもsource確認。
- 全画面描画の `render_fullscreen_viewport_with_outcome` から `fs_trace_viewport` 手前までをHEADと改行正規化後に比較し完全一致。
  `src/app/depth_dialog.rs` / `src/app/update_phases.rs` / `docs/detached-rework-plan.md` もHEADと完全一致。
  描画先・viewport・detached述語の分岐は変更していない。
- 今回 `src/app.rs` / `src/ai/upscale_selection.rs` / `src/ai/upscale_slots.rs` は変更していない。
  cargo/fmt・Rustテスト・製品起動・実プロファイル操作・commit/branch/stash/reset・外部取得/公開も行っていない。
  今回のRustコンパイル・テスト・独立再レビュー・実機確認は未実施。

実機候補は前節の上限外の写真で、追加モデルを条件のどちらかに指定した枠をU/補正パネル/パッドから選ぶ操作。
取得案内と取得画面なしを確認し、参照しない枠・取得済みを対照、軽量では高画質の案内を確認する。

## 12. 設計担当の追補 (2026-12-14、4 回目の独立レビューの P3)

4 回目のレビューの判定は ACCEPT WITH CHANGES (P3 が 1 件)。選択時の案内が、実行結果の注記 (`NotDownloaded.note()`、「未取得のため、拡大していません」) を返していた。
枠の片方が未取得の追加モデル、もう片方が高速汎用なら、今の画像は高速汎用で拡大されるので、この断定は合わない。
設計担当が `src/ui_dialogs/hq_model_addon.rs` に選択時だけの文言 `SELECTION_NOT_DOWNLOADED_GUIDANCE` (「未取得の追加モデルがあります。環境設定の AI から取得できます」) を置き、
選択時の案内と、その 2 つのテストの期待値を差し替えた。実行結果の注記は変えていない。Rust のテストは run-heavy の再開待ち。
