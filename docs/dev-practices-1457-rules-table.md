# CLAUDE.md の決まりの行き先 (§1.1457 の付録)

[案の本体](dev-practices-1457-plan.md) の §4 の表。「元の行」は `11166d3ec` の `CLAUDE.md` の行番号。

分け方: **毎** = 毎回要る / **種** = 作業の種類によって要る / **機** = 機械で見張れる (「済」は今も見張っている) / **別** = 既に別の文書に全文がある / **古** = 古い疑い / **経緯** = 理由や記録。
「(足す)」は、段階 2 でその文書へ原文を足すもの。

**応答言語**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 1 | 3-8 | 利用者への文は常に日本語。識別子・コマンド・ログは原文のまま | 毎 | 残す | CLAUDE.md 本体 |
| 2 | 10-13 | 利用者報告は経緯を照合し、頼む前に手元で検証する。「とりあえず試して」を繰り返さない | 種・別 | 要約を残す | forum-reply-policy.md |

**開発・公開担当とレビューの既定**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 3 | 17-18 | 分担の正本はどこか。新規開発・担当変更・独立レビューで読む | 種 | 要約を残す | model-roles.md (新) |
| 4 | 19 | 旧担当名は今の役割へ読み替え、過去の記録は保持する | 種 | 外す | model-roles.md (新) |
| 5 | 20-21 | 管理 = Opus 5.6/high、実装 = 6.2 Sol/high、レビュー = 6.3 Astra/high (2026-09-23 ほか利用者決定) | 毎 | 要約を残す | model-roles.md (新) |
| 6 | 22-28 | モデルを替えた経緯と利用者の言葉 | 経緯 | 外す | model-roles.md (新) |
| 7 | 29 | Astra は重要なものに絞り、再確認は原則 1 回 (2026-12-23 利用者決定) | 毎・別 | 要約を残す | model-roles.md (新) |
| 8 | 30 | Opus の確認だけで独立レビューを代えない | 毎 | 要約を残す | model-roles.md (新) |
| 9 | 31 | 下調べは agy、手順作業は Sonnet (2026-12-19 利用者決定) | 毎・別 | 要約を残す | model-roles.md (新) |
| 10 | 32 | 所有境界・非同期・複数ウィンドウの設計は実装前にも独立レビュー | 毎 | 要約を残す | model-roles.md (新) |
| 11 | 33 | 実装者は前提をコードで確かめ、矛盾を返す | 毎 | 要約を残す | model-roles.md (新) |
| 12 | 34-35 | 難しい設計・原因不明・見解の相違に限り Astra/medium。常設にしない | 種 | 要約を残す | model-roles.md (新) |
| 13 | 36 | high 超・medium 超・Fable へ自動で上げない | 毎 | 要約を残す | model-roles.md (新) |
| 14 | 37 | Fable の横断レビューの条件 (2026-12-29 利用者決定) | 種 | 要約を残す | model-roles.md (新) |
| 15 | 38-39 | 公開作業は Opus/high が主導し、チェックリストに従う | 毎 | 要約を残す | model-roles.md (新) |
| 16 | 40 | 明示の別指定を優先。文書だけでは GUI のモデルは変わらない | 種 | 要約を残す | model-roles.md (新) |
| 17 | 41 | 担当の変更は安全な区切りで、差分・根拠・指摘・検証を引き継ぐ | 種 | 要約を残す | model-roles.md (新) |
| 18 | 42 | 委任とレビューは別の会話。設計自体も見る | 種 | 要約を残す | model-roles.md (新) |
| 19 | 43 | 検証の集約・再実行の条件 | 別 | 外す | model-roles.md (新) |

**作業開始時に必読 / 作業の種類ごとに読む文書**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 20 | 47-51 | 修正の前に関係する設計文書を開く。片側だけ直さない | 毎 | 残す | CLAUDE.md 本体 |
| 21 | 53-56 | architecture-overview と docs/README は、どの修正でも目を通す | 毎 (決めてほしいこと 3) | 残す | CLAUDE.md 本体 |
| 22 | 60-73 | 領域ごとに読む文書の表 (12 行) | 毎 | 残す | CLAUDE.md 本体 |
| 23 | 63 | 動画 HUD は ui_fullscreen.rs でなく native_presenter | 種 | 残す | CLAUDE.md 本体 |
| 24 | 67 | 本体の表示状態を触る修正はリモートの所有権と IPC 版に波及 | 種 | 残す | CLAUDE.md 本体 |
| 25 | 75 | 設計を変えたら文書も更新 | 毎 | 要約を残す | public-wording-policies.md |
| 26 | 79-94 | 作業ごとの文書の表 (11 行)。該当する作業の始めに全部読む | 毎 | 残す | CLAUDE.md 本体 |

**Detached viewer リワーク中のルール (安全なので本体に残す)**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 27 | 102-106 | 症状パッチを入れない。BA 番号で報告。応急処置は §8 の形式だけ | 毎 | 要約を残す | dev-policy.md (新) |
| 28 | 107-113 | 構造的修正は 3 条件で可 (§2 を読む・双方の合意・記録) | 毎 | 要約を残す | dev-policy.md (新) |
| 29 | 114-115 | リワークは専用ブランチ。並行して触らない | 毎 | 要約を残す | dev-policy.md (新) |

**バグ修正の一般原則**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 30 | 119-121 | 失敗・不変条件・コード経路を特定してから直す。症状を隠さない | 毎 | 要約を残す | dev-policy.md (新) |
| 31 | 122-124 | 同型の入口・終了経路を列挙する | 毎 | 要約を残す | dev-policy.md (新) |
| 32 | 125-127 | 排他的な状態は 1 つの型付きの所有者へ | 毎 | 要約を残す | dev-policy.md (新) |
| 33 | 128-131 | context 固有の resource は所有 context だけに作用 | 毎 | 要約を残す | dev-policy.md (新) |
| 34 | 132-133 | 不具合の種類ごとのテストの段 | 毎 | 要約を残す | dev-policy.md (新) |
| 35 | 134-135 | v2.7.0 の横断監査の正本 | 経緯 | 外す | dev-policy.md (新) |
| 36 | 137-141 | キー操作は keymap 対応。KeyAction の 7 か所をそろえる。固定の理由を残す | 種・別 | 要約を残す | dev-policy.md (新) |

**設計の簡素化**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 37 | 145-147 | 組み合わせを減らす検討を必ず行い、結果を設計書に書く (2026-09-28 利用者指示) | 毎 | 要約を残す | dev-policy.md (新) |
| 38 | 149-152 | 長い処理はモーダルに | 毎 | 要約を残す | dev-policy.md (新) |
| 39 | 153-155 | 設定変更では閉じて作り直す | 毎 | 要約を残す | dev-policy.md (新) |
| 40 | 156-157 | ほかの減らし方 (所有者・確定の時点・既存機能と同じ経路) | 種 | 要約を残す | dev-policy.md (新) |
| 41 | 158-162 | 経緯 (EPUB 変換と履歴) | 経緯 | 外す | dev-policy.md (新) |
| 42 | 166-171 | まれな失敗は相談せず割り切る (2026-10-02 / 10-10 利用者指示) | 毎 | 要約を残す | dev-policy.md (新) |
| 43 | 173-176 | 黙って壊れたままにしない。保存済みデータを勝手に消さない | 毎 | 要約を残す | dev-policy.md (新) |
| 44 | 177-181 | 相談するのは 2 つだけ | 毎 | 要約を残す | dev-policy.md (新) |
| 45 | 182-186 | 設計書・指示書に方針を書く。指摘は割り切りで閉じる | 毎 | 要約を残す | dev-policy.md (新) |
| 46 | 187-188 | 例外への対処の中の例外を作らない | 毎 | 要約を残す | dev-policy.md (新) |
| 47 | 189-194 | 経緯 (起動時索引) | 経緯 | 外す | dev-policy.md (新) |

**動き・退行の相談**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 48 | 198-203 | K1〜K5 で決まることは聞かずに決める。無い時は基準の改定として聞く (2026-12-27 利用者指示) | 毎・別 | 要約を残す | dev-policy.md (新) |
| 49 | 207-209 | 不便になる変更は着手前に相談 | 毎 | 要約を残す | dev-policy.md (新) |
| 50 | 211-213 | 指示書でも勝手に削らない。途中で見つけたら止めて相談 | 毎 | 要約を残す | dev-policy.md (新) |
| 51 | 214-216 | 経緯 (キャッシュ済み PDF) | 経緯 | 外す | dev-policy.md (新) |

**観測の出どころを落とさない**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 52 | 220-222 | エージェント自身の実行時の観測は無い | 毎 | 要約を残す | dev-policy.md (新) |
| 53 | 224-227 | 一人称で「再現」「確認」を書かない。観測者を必ず書く | 毎 | 要約を残す | dev-policy.md (新) |
| 54 | 228-229 | 回答待ちを断定で書かない | 毎 | 要約を残す | dev-policy.md (新) |
| 55 | 230-231 | 事実文ごとに出どころを 1 回たどる | 毎 | 要約を残す | dev-policy.md (新) |
| 56 | 233-239 | 理由と経緯 | 経緯 | 外す | dev-policy.md (新) |

**Overview**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 57 | 243-250 | 製品の概要・技術の一覧 | 別 | 要約を残す | project-reference.md (足す) |

**コーディングの必須規則 (UI の細部は §1.1456 の ui-rules.md とも重なる)**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 58 | 254-255 | 一覧のオフセットは cell_size の整数倍、touch の端数を混ぜない | 種・別 | 要約を残す | coding-conventions.md |
| 59 | 256-257 | popup の wheel を消費。process_scroll の位置 | 種・別 | 要約を残す | coding-conventions.md |
| 60 | 258-260 | 配色は os_theme の helper。固定 gray・set_theme を使わない | 種・機 | 要約を残す | coding-conventions.md |
| 61 | 261-263 | ダイアログ: default_pos、common_modal_dialog_open、auto_shrink、scrollbar 幅 | 種・機 | 要約を残す | coding-conventions.md |
| 62 | 264-265 | 起動時の画面は 1093×614 で操作が見える。回帰検査を残す | 種・別 | 要約を残す | coding-conventions.md |
| 63 | 266-267 | 固定パネルの高さと scroll_layout.rs の検査 | 種・別 | 要約を残す | coding-conventions.md |
| 64 | 268-271 | IME: Enter/Escape helper、ime_focus、update_ime_state | 種・機 (一部) | 要約を残す | coding-conventions.md |
| 65 | 272-273 | try_lock + sleep で待たない | 種・機 | 要約を残す | coding-conventions.md |
| 66 | 274-278 | UI スレッドで同期 I/O をしない。GPU は 1 フレーム 1 枚。perf::event | 種・機 (一部) | 要約を残す | coding-conventions.md |
| 67 | 279-280 | perf-log は最新を analyze_perf.py へ。パスを聞かない | 種・別 | 要約を残す | coding-conventions.md |
| 68 | 281-282 | 絵文字・環境依存の記号を使わない。check_ui_glyphs.py | 種・機 | 要約を残す | coding-conventions.md |
| 69 | 283-284 | 外部へ渡す Markdown は BOM あり、.ps1 は ASCII | 種・機 | 要約を残す | coding-conventions.md |

**ネイティブ依存物の必須規則**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 70 | 288-290 | vendor/ の復旧と、再取得できない 2 つのバックアップ | 種・別 | 要約を残す | native-dependencies.md |
| 71 | 291-294 | リリースビルドの順・出力先の固定・引数の検査・build-dist | 種・別 | 要約を残す | native-dependencies.md (足す) |
| 72 | 295-296 | FFmpeg は LGPL だけ。DLL 名を変えない。LIBCLANG_PATH | 毎・別 | 要約を残す | native-dependencies.md (足す) |
| 73 | 297 | ONNX Runtime DLL は ort の C API 版に合わせる (版の組) | 種・別 | 要約を残す | native-dependencies.md |
| 74 | 298-299 | VST3 bridge は古い worktree の exe を流用しない | 種・別 | 要約を残す | native-dependencies.md |

**UI スナップショット / PowerShell**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 75 | 303-314 | スナップショットの比較・更新・目視・同時コミット | 種・別 | 要約を残す | ui-snapshot-policy.md (足す) |
| 76 | 318-323 | 利用者へ渡すコマンドは PowerShell | 毎 | 要約を残す | development-build-and-test.md (足す) |
| 77 | 324-326 | .ps1 が無ければ作る。bash.exe で回避しない | 毎 | 要約を残す | development-build-and-test.md (足す) |
| 78 | 327-330 | 新しい .ps1 は ASCII だけ | 種・機 | 要約を残す | development-build-and-test.md (足す) |

**開発中のビルド・テスト選択**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 79 | 334-335 | Windows 専用。ubuntu の CI job を復活させない (2026-09-29) | 種 | 要約を残す | development-build-and-test.md (足す) |
| 80 | 337-338 | 毎回 cargo test --workspace を流さない | 毎 | 要約を残す | development-build-and-test.md (足す) |
| 81 | 340-346 | テストの段階分け (2026-11-20 / 12-21 利用者決定) | 毎・別 | 要約を残す | development-build-and-test.md (足す) |
| 82 | 348-354 | 最小のコマンドの一覧 | 毎 | 要約を残す | development-build-and-test.md (足す) |
| 83 | 356-365 | lib 全件は test-lib-full.ps1。成功記録を再利用。exit 2 で広げない | 毎・別 | 要約を残す | development-build-and-test.md (足す) |
| 84 | 367-371 | test-full.ps1 を流す時 | 種・別 | 要約を残す | development-build-and-test.md (足す) |
| 85 | 373-389 | test-full の前に release の 6 本が要る | 種・別 | 要約を残す | development-build-and-test.md (足す) |
| 86 | 393-411 | 直した後に build-dev.ps1、起動コマンドと手順、警告、常駐版の終了 | 毎・別 | 要約を残す | development-build-and-test.md (足す) |
| 87 | 412-413 | 隔離は --data-dir | 種・別 | 要約を残す | development-build-and-test.md (足す) |
| 88 | 415-417 | 省いてよい場合。作れない時は理由を書く | 毎 | 要約を残す | development-build-and-test.md (足す) |
| 89 | 419-423 | release 構成に依存する確認は build-release.ps1 | 種・別 | 要約を残す | development-build-and-test.md (足す) |

**実機検証と設定データの保護 (安全なので本体に残す)**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 90 | 427-430 | 起動しない実行ファイルの一覧と理由 | 毎 | 要約を残す | development-build-and-test-native.md (足す) |
| 91 | 431-433 | 使い捨てコピーだけを使う。設定をコピー・削除・復元しない | 毎 | 要約を残す | development-build-and-test-native.md (足す) |
| 92 | 434-437 | 例外: Sandbox の夜間試験 (2026-11-08) | 種 | 要約を残す | development-build-and-test-native.md (足す) |
| 93 | 438-442 | 例外: サブ PC のインストーラ (2026-11-15、利用者の言葉) | 種 | 要約を残す | development-build-and-test-native.md (足す) |
| 94 | 443-446 | 例外: ノート PC も同じ (2026-11-22、利用者の言葉) | 種 | 要約を残す | development-build-and-test-native.md (足す) |
| 95 | 447-451 | 例外: 2 台の %APPDATA% (2026-11-22、利用者の言葉) | 種 | 要約を残す | development-build-and-test-native.md (足す) |
| 96 | 452-454 | 確認を頼む前にバイナリを用意。*>&1 を付けない | 種・別 | 要約を残す | development-build-and-test-native.md (足す) |

**永続データ・スキーマ変更時の判断**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 97 | 458-461 | リリース済みかを毎回確かめる | 毎 | 要約を残す | dev-policy.md (新) |
| 98 | 463-467 | 未リリース = 移行不要、リリース済み = 移行必須 | 毎 | 要約を残す | dev-policy.md (新) |
| 99 | 469-478 | 確かめ方、迷ったら聞く、コミットに書く、レビューの観点 | 毎 | 要約を残す | dev-policy.md (新) |

**公開文書の必須規則**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 100 | 482-484 | 機能の変更で更新する文書 | 毎・別 | 要約を残す | public-wording-policies.md |
| 101 | 485-486 | 安心の節と privacy.html を両方確かめる | 種・別 | 要約を残す | public-wording-policies.md |
| 102 | 487 | カードは 150 字まで | 種・機 | 要約を残す | public-wording-policies.md |
| 103 | 488-489 | 版ごとの説明・実装用語を書かない。版番号は 1 か所 | 種・機 (一部) | 要約を残す | public-wording-policies.md |
| 104 | 490 | 外部ダウンローダの名前を書かない | 毎・機 (一部) | 要約を残す | public-wording-policies.md |
| 105 | 491-492 | 投稿サイト名・基準・適合判定を書かない | 毎・機 (一部) | 要約を残す | public-wording-policies.md |
| 106 | 493-495 | 生成ツールの名前は書いてよい (2026-12-02 利用者決定) | 種・別 | 要約を残す | public-wording-policies.md |

**タグ・リモート・リリース**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 107 | 499-502 | タグはファイルへ書かない。ExifTool、XMP_WRITE_LOCK、旧経路を復活させない | 種・別 | 要約を残す | tag-storage-and-xmp.md |
| 108 | 503-505 | Remote の不具合は remote-web-log.jsonl を先に見る | 種・別 | 要約を残す | remote-debugging.md |
| 109 | 511-514 | リリースは checklist を最初に全部読む。用語 | 毎・別 | 要約を残す | release-checklist.md |

**Codex の使い方の要点**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 110 | 520-522 | 自分から呼ぶ時。定型の公開作業では不要 | 毎・別 | 要約を残す | codex-cli-usage.md |
| 111 | 523-525 | モデル・effort・sandbox を明示。MCP を外す | 毎・別 | 要約を残す | codex-cli-usage.md |
| 112 | 526-527 | resume で続ける。「区切りで止めて」と書かない | 種・別 | 要約を残す | codex-cli-usage.md |
| 113 | 528-529 | -o で受け、tail で切らない。stdin を制御 | 種・別 | 要約を残す | codex-cli-usage.md |
| 114 | 530-531 | 指摘の真偽の判断、コミットの書き方、起動できない時 | 毎・別 | 要約を残す | codex-cli-usage.md |

**Git と整形の要点**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 115 | 535-536 | cargo fmt、同じセッションでコミット、pre-commit | 毎・機 (済) | 要約を残す | git-workflow.md |
| 116 | 537 | 始めに git status、差分は利用者に聞く | 毎・別 | 要約を残す | git-workflow.md |
| 117 | 538-539 | 許可なしで小さくコミット。Codex の前に。push は指示時だけ | 毎・別 | 要約を残す | git-workflow.md |
| 118 | 540-541 | 「コミットして」は master への merge まで。main / master | 毎・別 | 要約を残す | git-workflow.md |
| 119 | 542-543 | master は v5 系。v4 の修正版は出さない (2026-11-06 利用者決定) | 古に近い・別 | 要約を残す | git-workflow.md |
| 120 | 544-546 | 共有ツリー: pathspec commit、add -A 禁止、reset 禁止、直後の確認、想定外は消さない | 毎・別 | 要約を残す | git-workflow.md |
| 121 | 547-548 | safe-worktree-remove.ps1、junction で共有しない | 毎・別 | 要約を残す | git-workflow.md |

**User / ツール呼び出し / 行き先の表**

| # | 元の行 | 決まり | 分け方 | 新しい CLAUDE.md | 全文の置き場所 |
| --- | --- | --- | --- | --- | --- |
| 122 | 552-554 | 利用者の背景 | 毎 | 残す | CLAUDE.md 本体 |
| 123 | 558-566 | 漏れの症状と原因 | 種 | 要約を残す | claude-code-notes.md (新) |
| 124 | 570-579 | 予防 (1 メッセージ 1 呼び出しなど 7 つ) | 毎・古の疑い (決めてほしいこと 4) | 要約を残す | claude-code-notes.md (新) |
| 125 | 583-592 | 起きた時: 1〜2 回まで、/clear を頼む、/compact は不可 | 毎 | 要約を残す | claude-code-notes.md (新) |
| 126 | 594-596 | 編集の後は Read か git diff で確かめる | 毎 | 要約を残す | claude-code-notes.md (新) |
| 127 | 598-635 | 移した節の行き先の表 (34 行) | 種 | 要約を残す | claude-code-notes.md (新) |
