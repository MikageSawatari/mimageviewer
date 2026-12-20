# §1.1122 段1 道具の実装引き継ぎ

## 独立レビュー修正1（検証は共有runner待ち）

- r2の既定出力は `dist/trt-pack-v3-r2`。`--same-runtime-as` は必須。
- 出力先作成前にDLLの収集・ハッシュ・静的依存・PE、エンジンとsummary、
  NOTICE/LICENSE、参照manifestの同一性と版情報の検査を終える。
  PE reportは従来の `target/vcrt-pe-reports/trt-pack-v3.json` に出す。
- `INSTALL_OK.version` は3のみ受理する。参照manifestの `versions` も照合する。
- summaryはbuilderの完全な形式を読み、標準モデルのタイルとONNX同一性も照合する。
- 成果物の相対パスを検査する。標準は種類別ディレクトリ直下、MangaJaNaiは
  ルート直下のみ。混在指定ではMangaJaNaiを先に実行し、その作成中のサブフォルダを拒否する。
- manifest生成は本番とテストで `assemble_manifest` を共有する。
- 固定表のSHA-256検査を64桁の小文字16進へ強化した。

追加テスト:

```text
builder_rejects_artifacts_in_wrong_or_split_directories
builder_preserves_sibling_files_with_valid_new_artifacts
pack_requires_reference_even_with_valid_summary_before_output
pack_preflight_failures_leave_output_absent_or_empty
pack_validated_output_uses_production_manifest_assembly
pack_summary_full_schema_and_tile_onnx_identity
pack_distinct_artifacts_reject_swapped_engine_and_profile_payloads
```

既存の引数・成果物検査・summary読込・zip内容・manifest・runtime照合のテストも
新しい本番経路に合わせて改訂。下記filterで両binの全件と固定表を再実行する。

製品の経路・カタログの worker フラグ・インストーラは変更していない。
並行改訂中の `trt-all-standard-1122-plan.md` は編集していない。

## 作成と照合

- `ai::trt_engine_table` に7種の名前、公開済み5種の同一性、組の番号の対応を置いた。
- `build_mangajanai_trt` の既定は従来どおり MangaJaNai 14種。
  `--models` では標準7種と MangaJaNai を混在指定できる。
  標準は `<out>/<kind>/`、MangaJaNai は従来どおり平置き。
  各モデルの作成前後に出力全体を照合し、先に作成した別モデルの変更・削除も拒否する。
- 標準ONNXは `ModelLocation` のファイル名で読む。`download: Some` は
  カタログの bytes/SHA-256 と照合し、Embedded は非portable版の
  `embedded_bytes` の長さとSHA-256から照合する。portable版で Embedded の
  作成を指定した場合は、照合を省かずエラーにする。
- EP登録は既存の `acquire_model_with_trt_engine_dir`、入力形は
  `model_tile_size(kind, TensorRt)`、入力変換は `tile_input_tensor` を使用。
  標準モデルのFloat32入力を受け付け、MangaJaNaiのFloat16検査は維持した。
- `build_trt_pack` は `--pack-dir` / `--engines-dir` / `--out` /
  `--same-runtime-as` / 複数の `--build-summary` を受け付ける。
  新しい2種にはsummaryが必須。公開済み5種には固定表の同一性が必須。
  未登録の `.engine` / `.profile` は旧モデルのディレクトリ内も含めて拒否し、
  その他のファイルはzipに入れない。zipは表で決めた13ファイルだけ。
- 空でない出力先は削除せず拒否する。manifestは版3、`ampere_plus` の
  `engine_set` は共有定数の2。旧manifestの省略値も読み込める。
  `--same-runtime-as` は版3・DLL17個の集合とbytes/SHA-256・ORTライセンスを照合する。
  NOTICE文面・2ファイルの一覧・全PE検査とreportは維持。

## 検証の担当

依頼に従いcargoは一切実行していない。コンパイル・nextest・cargo fmtの
確認は設計担当の共有runnerで実施する。変更したRustファイルには
単体のrustfmtのみ適用した。GPU・製品exeの起動、コミット・stage操作はしていない。

推奨するGPU不要のnextest filter（必要なfeaturesはrunnerの既存条件と併用）:

```text
lib: test(ai::trt_engine_table::) | test(manifest_parser_accepts_real_dist_manifest)
bin: binary(build_mangajanai_trt) | binary(build_trt_pack)
features: dev-tools,pack-build-tools
```

両binの既存テストも含めて実行する。全体ゲート・実GPUでの作成と配布物確認は
共有runner／設計担当へ引き継ぐ。段2以降、NOTICEの判断、配布物の生成・公開は未実施。
