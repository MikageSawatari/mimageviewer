# mimageviewer - Project Context

mIV (mImageViewer) は Rust + egui の Windows 11 用画像・動画・音楽・本 (ZIP/PDF/EPUB) ビューワ。
この文書は、**いつも守る決まりと、作業ごとに読む文書への案内**だけを置く。詳しい決まり・理由・経緯は案内先にある。
**該当する作業を始める前に、案内先の文書を全文読む。ここの要約だけで判断しない。**

## 応答言語

- **利用者への文は常に日本語で書く** (レビュー結果・調査報告・完了報告・質問・短い状況報告のすべて)。技術用語・コード識別子・コマンド・ログの抜粋など、そのまま示すべき固有の部分は原文でよい。コミットメッセージとコード内コメントは、それぞれの今の方針に従う。
- 5ch などの利用者報告は [docs/forum-reply-policy.md](docs/forum-reply-policy.md) に従う。スレは開かず、利用者が貼った書き込みだけを使う。頼む前に、経緯・コード・ログ・手元の検証を済ませる。「とりあえず試してもらう」を繰り返さない。

## 絶対に守ること (安全)

どの作業でも守る。例外は、書いてある利用者の決定だけ。

1. **製品を起動しない**: `target\dev-runtime\mimageviewer-core.exe`、`target\release\mimageviewer.exe`、`target\release\mimageviewer-core.exe`、インストール済みの mIV、`%APPDATA%\mimageviewer\runtime\*`。起動だけで利用者の設定 DB を書き換え得る。ビルドして渡すのはよい。詳細と例外は「実機検証と設定データの保護」。
2. **利用者のデータを変えない**: 通常の設定・DB を、試験の準備のために削除・名前変更・復元・初期化・複製しない。保存済みのデータを、失敗を理由に消したり作り直したりしない。**普段の mIV のログ・設定・DB (`%APPDATA%\mimageviewer` と `-remote`、その写しも) は、読む前に利用者へ聞く** (2026-12-28 の約束。利用者がその調査を頼んだ時は、それが許可)。
3. **push と PR は、指示された時だけ。**
4. **worktree の撤去は、必ず `scripts/safe-worktree-remove.ps1`。** `git worktree remove` を直接使わない。`vendor/`・`target/` を junction / symlink で共有しない (撤去の時に本体の実物が消える)。
5. **ほかのセッションの変更を消さない**: 想定外の差分は、作業ツリーから消さず、自分のコミットから外す。作業ツリーをほかのセッションと共有する時は、`git add -A` / `git add .` を使わない。
6. **detached viewer (F12 別ウィンドウ・複数ウィンドウ) に症状パッチを入れない**。「Detached viewer リワーク中のルール」を読む。
7. **書かない名前がある**: 外部ダウンローダの名前・URL・使用例 (公開文書・コミットメッセージ・設計文書)。モザイク関連の UI・公開文書での、特定の画像投稿サイト名・基準名・適合の判定。「公開文書の必須規則」を読む。
8. **持っていない観測を書かない**: 「再現しました」「確認しました」を、エージェントを主語にして書かない。「観測の出どころを落とさない」を読む。
9. **FFmpeg の GPL build を使わない。**

## 開発・公開担当とレビューの既定

正本は [docs/model-roles.md](docs/model-roles.md)。新しい開発、担当の変更、独立レビューの前に読む。明示された別の指定を優先する。

| 役割 | 担当 |
| --- | --- |
| 管理・設計・作業指示・検収、公開作業 | ClaudeCode Opus 5.6 / high |
| 実装・テスト | Codex `gpt-6.2-sol` / high |
| 独立レビュー (重要な変更) | 実装とは別の `gpt-6.3-astra` / high。再確認は原則 1 回。範囲は [codex-cli-usage.md](docs/codex-cli-usage.md)「Astra のレビューを絞る」 |
| 独立レビュー (それ以外) | 別の会話の `gpt-6.1-sol` / xhigh と agy |
| Codex の実装の、最初の独立実装レビューに毎回付ける第 3 の意見 | agy (読み取り専用、[agy-cli-usage.md](docs/agy-cli-usage.md))。実装の担当が並行で頼む。独立レビューの代わりにしない |
| 難しい構造設計、原因未解明の不具合、設計担当とレビュー担当の重要な見解の相違に限る追加確認 | `gpt-6-astra` / medium |

- Opus の確認だけで独立レビューを代えない。指摘の下調べは agy、手順どおりの作業は Sonnet に回す。
- **重要な所有境界・非同期・複数ウィンドウの設計は、実装の前にも**独立レビューを受ける。実装者は指示の前提をコードで確かめ、矛盾は設計担当へ返す。
- Opus の high 超、Astra の medium 超 (追加確認)、Fable へ、自動で上げない。Fable の横断レビューは、**Claude の使用量が 2 倍のキャンペーン中で、週の枠に余裕がある時だけ**、大きな変更の取り込み前に 1 回まで。それ以外は、その都度利用者に聞く。
- 担当の変更は安全な区切りで行い、差分・根拠・未解決の指摘・有効な検証結果を渡す。

## 作業開始時に必読

**修正を始める前に、[docs/README.md](docs/README.md) から関係する設計文書を開き、全体像をつかむ。** サムネイル・フルスクリーン・仮想フォルダ・補正・AI・消しゴムは絡み合っていて、片側だけ直すと逆側が崩れる。どの修正でも [docs/architecture-overview.md](docs/architecture-overview.md) と docs/README.md に目を通す。

| 触る領域 | 読む文書 |
| --- | --- |
| サムネイル / フルスクリーン描画 / 回転 / 表示変換 | [display-pipeline.md](docs/display-pipeline.md) |
| 動画 HUD・音量・seek bar・動画フルスクリーン UI | [video-architecture.md](docs/video-architecture.md) (特に native presenter の節)。**`ui_fullscreen.rs` ではなく `src/video/native_presenter/`** |
| ワーカー・キャッシュ・キャンセル | [async-architecture.md](docs/async-architecture.md) |
| UI スレッドからの同期 I/O / GPU アップロード / read_dir | [ui-responsiveness.md](docs/ui-responsiveness.md) §4 のチェックリスト |
| ZIP / PDF 対応が要る機能 | [virtual-folders.md](docs/virtual-folders.md) |
| mIV Remote (`mimageviewer-remote.exe` / Web UI) | [web-remote-plan.md](docs/web-remote-plan.md) が正本。動画は [web-remote-video-streaming-plan.md](docs/web-remote-video-streaming-plan.md)、AI は [web-remote-ai-plan.md](docs/web-remote-ai-plan.md)。**本体の表示状態を触る修正は、リモート側の所有権と IPC 版に波及する** |
| ファイル名 prefix スタック | [filename-stack-plan.md](docs/filename-stack-plan.md) |
| 補正 / プリセット / AI アップスケール / 消しゴム | [preset-and-adjustment.md](docs/preset-and-adjustment.md) |
| 補正レイヤー / ローカル調整 | [local-adjustment-layer-v1.1.0-plan.md](docs/local-adjustment-layer-v1.1.0-plan.md)、[local-adjust-filter-candidates.md](docs/local-adjust-filter-candidates.md) |
| キー操作 / `consume_key` / `key_pressed` / native VK 判定 | [keymap-spec.md](docs/keymap-spec.md)、[key-customization-impl-plan.md](docs/key-customization-impl-plan.md) |
| 操作とダイアログの決まり (マウス・ダイアログの形・共通の部品) | [ui-rules.md](docs/ui-rules.md) |
| UI の見た目・配色 | [ui-snapshot-policy.md](docs/ui-snapshot-policy.md)、レビューは画像を先に見る [ui-review-checklist.md](docs/ui-review-checklist.md) |
| detached viewer / F12 / 複数ウィンドウ | [detached-rework-plan.md](docs/detached-rework-plan.md) §2。凍結の決まりあり |

**設計を変えたら、該当する文書も同じ作業で更新する。**

## 作業の種類ごとに読む文書

| 作業 | 読む文書 |
| --- | --- |
| **設計・不具合修正・保存データの変更** | [dev-policy.md](docs/dev-policy.md) (下の各原則の全文と経緯) |
| 動き (仕様) を決める | [behavior-principles.md](docs/behavior-principles.md) |
| リリース (Phase 0〜6、配布ビルド、公開) | [release-checklist.md](docs/release-checklist.md) を最初に全部。補助は [release-operations.md](docs/release-operations.md) |
| UI / IME / スクロール / 配色 / 並行処理 / グリフ / 外部ツールへ渡す文 | [coding-conventions.md](docs/coding-conventions.md) |
| vendor/ の復旧、PDFium・ONNX Runtime・Susie・FFmpeg・LibRaw・VST3 | [native-dependencies.md](docs/native-dependencies.md) |
| ビルドとテストの選び方 | [development-build-and-test.md](docs/development-build-and-test.md) |
| 実機確認を頼む・検証用バイナリを作る・サブ PC | [development-build-and-test-native.md](docs/development-build-and-test-native.md) |
| Codex を呼ぶ | [codex-cli-usage.md](docs/codex-cli-usage.md) |
| agy を呼ぶ、AGENTS.md を編集する (大きさの上限あり) | [agy-cli-usage.md](docs/agy-cli-usage.md) |
| コミット・ブランチ・worktree・整形 | [git-workflow.md](docs/git-workflow.md) |
| マニュアル・製品ページ・公開文書、機能追加に伴う文書更新 | [public-wording-policies.md](docs/public-wording-policies.md) |
| タグ / レーティングの保存、XMP | [tag-storage-and-xmp.md](docs/tag-storage-and-xmp.md) |
| mIV Remote の不具合調査 | [remote-debugging.md](docs/remote-debugging.md) |
| 技術スタック・ファイル構成・対応形式・スクリーンショット素材 | [project-reference.md](docs/project-reference.md) |
| ツール呼び出しが生テキストで漏れた / 「CLAUDE.md の〜節」が見つからない | [claude-code-notes.md](docs/claude-code-notes.md) |

## Detached viewer リワーク中のルール

正本は [docs/detached-rework-plan.md](docs/detached-rework-plan.md)。リワークが終わるまで守る。

- **症状パッチを新しく入れない** (根本原因に対応しない guard / delay / retry / 追加 repaint / 一括 reset / silent fallback)。見つけた不具合は、プラン §2 (憲法) の BA 番号に対応付けて報告する。緊急の応急処置は、プラン §8 の形式 (stopgap の明記 + 撤去予定のステージ) だけ。
- **構造的に正しい修正や、ほかの機能の修正が detached 述語 / viewport 経路に触れるのはよい**。条件は 3 つ: (1) 着手前にプラン §2 を読む。(2) **ClaudeCode と Codex の両方のレビューで「症状パッチではなく構造的修正である」ことに合意する**。(3) 触れた範囲と理由をプランに記録する。
- リワーク作業は `detached-rework` ブランチで行い、ほかのセッションと並行して detached を触らない。

## バグ修正の一般原則

全文は [dev-policy.md](docs/dev-policy.md)。

- 直す前に、観測された失敗・守るべき不変条件・それを破ったコード経路を、ログ・テスト・コードで特定する。guard・delay・retry・追加 repaint・一括 reset・silent fallback で症状を隠さない。
- 共有状態・複数の入口・非同期完了・複数 viewer context をまたぐ時は、再現した経路だけで終えない。producer / consumer と open / switch / close / cancel / error を列挙し、同型の経路も確かめる。
- 排他的な状態が複数の bool / `Option` / pending や field の有無に分かれている時は、新しい分岐を足さず、1 つの型付きの所有者へまとめることを検討する。範囲を超えるなら、症状パッチを入れずに報告する。
- context 固有の resource (cache・texture・queue・generation・cancel token・worker など) の操作は、所有する context だけに効かせる。読み取り専用の open / close で、変更時用の失効通知や、別 context の再ロードを起こさない。
- 状態の不具合には状態遷移テスト、入力の振り分けには handler-level test、非同期・複数ウィンドウには request 相関と sibling context 不変を確かめるテストまたはログ検査を足す。
- キー操作の追加・変更は、言われなくても keymap 対応を検討する。通常のショートカットは `KeyAction` に足し、keymap helper を通す。固定にするなら理由を `docs/keymap-spec.md` に書く。

## 設計の簡素化: 状態の組み合わせを減らす

全文と経緯は [dev-policy.md](docs/dev-policy.md) (2026-09-28 利用者指示)。

- 割り込みや状態の組み合わせを全部扱う前に、**組み合わせそのものを減らせないか**を検討し、結果 (採った / 採らなかった理由) を設計書に書く。
- **先に検討する形**: 長い処理は**モーダル**にして割り込みを消せないか。設定変更では、表示中の窓を**閉じて、既存の経路で作り直せないか**。1 つの所有者・1 つの確定時点にまとめられないか。巻き戻しや専用の作り直しの仕組みは、これらで済まない理由がある時だけ。

### まれな失敗は既定で割り切る

- 書き込み失敗・ディスクフル・DB 異常・強制終了などは、**利用者に相談せず割り切る**。再試行・途中状態の保持・失敗の種類分け・多段の回復を足さない。ログ + 通知 + できれば「次回起動で作り直す」入口 1 つ。黙って壊れたままにしない。
- **相談するのは 2 つだけ**: (1) 利用者が作ったデータ (設定・タグ・コレクション・本の構成・しおり等) が失われる・壊れる。(2) まれではなく、通常の操作でも起きる (これは構造で直す)。迷ったら相談する。
- レビューの「まれな失敗の組み合わせ」の指摘は、仕組みで塞がず「既定の割り切り方針による」と答える。「例外への対処の中の例外」は作らない。設計書・指示書・レビュー依頼に、この方針を書く。

## 動きを決めるときは、判断基準に従う

[docs/behavior-principles.md](docs/behavior-principles.md) を先に読む (2026-12-27 利用者指示)。基準 K1〜K5 で決まることは、聞かずに決めて基準の番号を書く。基準に無い・ぶつかる時は、その件だけの答えではなく**基準の改定として**、変わるほかの画面も示して聞く。

- マウスの操作・ダイアログ・共通の部品を作る / 直すときは、[docs/ui-rules.md](docs/ui-rules.md) の決まりと手本に合わせる。外れるなら理由を設計書に書く。

## 通常の使い方が不便になる変更は、着手前に利用者へ相談する

リリース済みの動きが**遅くなる・手間が増える・できなくなる**なら、実装の前に、何が不便になるか・避ける案・費用を並べて聞く。指示書でも、既存の動きを削る案を勝手に選ばない。出す前に、失われる動きが無いかをコードで確かめる。途中で見つかったら、止めて相談する。

## 観測の出どころを落とさない (対外文書・バックログ・報告)

エージェントは製品を起動しないので、**実行時の挙動について自分の観測は無い**。全文は [dev-policy.md](docs/dev-policy.md)。

- 実行時の挙動の文には、観測者を必ず書く (「利用者が再現」「<報告者> の報告」「perf ログから」「未確認」)。観測者を書けない文は書かない。
- 質問の回答待ちの事実を、断定で書かない。下書きには質問のまま残す。
- 書き終えたら、事実の文ごとに出どころを 1 回たどる: (a) コードの参照、(b) 観測者名のある観測、(c) 明示の未確認。

## 永続データ・スキーマ変更時の判断

DB・設定・キャッシュ・ファイル形式や、保存する内容の意味を変える時は、**リリース済みかどうかを毎回確かめてから進める** (CHANGELOG.md・GitHub Releases・git tag)。迷ったら利用者に聞く。

- **未リリース**: 移行は不要、壊してよい。「未リリースなので移行不要」とコミットメッセージに書く。
- **リリース済み**: 移行が必須。version gate・旧形式の読み替え・後方互換テストをそろえる。

## コーディングの必須規則

全文は [docs/coding-conventions.md](docs/coding-conventions.md)。UI・入力・並行処理を触る前に読む。

- **スクロール**: 一覧のオフセットは App が持ち、`cell_size` の整数倍。タッチの端数を混ぜない。popup 内の `ScrollArea` は、開いている frame で wheel を消費する。`App::process_scroll` はファセットバーの後、グリッド描画の直前。
- **配色**: `os_theme` の helper を使う。文字色は `ui.visuals()` の値を使い、固定の gray を足さない。`ctx.set_theme` / `ctx.set_visuals` を直接呼ばない。
- **ダイアログ**: `anchor()` でなく `default_pos()`。モーダル相当は `App::common_modal_dialog_open` に登録する。一覧は `.auto_shrink([false, ...])`、長文は scrollbar の幅を確保する。起動時の画面は 1093×614 で操作が全部見え、見出しと操作行は ScrollArea の外。
- **固定パネル**: 親領域を `allocate_ui_with_layout` で確保し、ヘッダは ScrollArea の外。高さは spacing / padding / margin を含めて計算し、`tests/support/scroll_layout.rs` で検査する。
- **IME**: 文字欄のあるダイアログの Enter / Escape は `self.dialog_enter_pressed(ctx)` / `self.dialog_escape_pressed(ctx)` を closure の前で取る。日本語を入力する 1 行の欄は `crate::ime_focus` の helper 経由 (raw TextEdit は allowlist テストで禁止)。新しい viewport の closure の先頭で `self.update_ime_state(ctx)`。
- **並行処理**: `try_lock` + sleep で待たない。`Mutex + Condvar` の優先度キュー (`PdfWorkerPool` が手本)。
- **UI スレッドで同期 I/O をしない**: ファイル全体の読み込み、`read_dir` + `is_dir()` (`entry.file_type()` を使う)、DB の cold open、DFS 走査は worker へ。GPU アップロードは 1 フレーム 1 枚 (`fs_upload_backlog`)、現在ページだけ即時。新機能は ui-responsiveness.md §4 を通し、`perf::event` を入れる。レビューでも呼び出し元まで追う。
- **グリフ**: 固定文言に絵文字・環境依存の記号を新しく使わない。UI 文字列を変えたら `python scripts/check_ui_glyphs.py`。
- **perf-log の解析**: 頼まれたら、`%APPDATA%\mimageviewer\logs\v2\` の最新 `perf_events*.jsonl` を `python scripts/analyze_perf.py <path> {startup,nav,hitches}` へ。パスを毎回聞かない。
- **文字コード**: 外部ツール (Codex GUI 等) へ渡す Markdown は `python scripts/write_utf8_bom.py <file>`。リポジトリの文書は BOM なし、`.ps1` は ASCII だけ。

## ネイティブ依存物の必須規則

全文は [docs/native-dependencies.md](docs/native-dependencies.md)。

- `vendor/` は git 管理外。`bash scripts/bootstrap-vendor.sh` でそろえる。`vendor/models/` と `vendor/vst3-host/` は再取得できないので、追加・再ビルドしたら `C:\home\mimageviewer_vendor_backup\` へ実ファイルで写す。
- リリースビルドは `scripts/build-release.ps1` (core → remote → EPUB worker → MCP → editor → browser-host → launcher の順、出力は `target\release` 固定)。launcher だけなら `-p mimageviewer-launcher --bin mimageviewer`。配布物は必ず `scripts/build-dist.ps1`。
- FFmpeg は **LGPL shared build だけ**。DLL 名を変えない。ビルドに `LIBCLANG_PATH` が要る。ONNX Runtime の DLL は `ort` の C API 版に合わせる。
- VST3 host bridge は、古い別 worktree の exe を流用しない。C++ を変えたら CMake で再ビルドする。

## 利用者へ渡すコマンドは PowerShell で書く

利用者の PATH に bash は無い。`.\scripts\foo.ps1` の形で渡し、無ければ `.ps1` を作る (bash.exe のフルパスで逃げない)。エージェント自身が `.sh` を使うのはよい。

## 開発中のビルド・テスト選択

全文は [docs/development-build-and-test.md](docs/development-build-and-test.md)。mIV は Windows 専用 (ubuntu の `cargo check` を復活させない)。

- **ブランチでは、変えたモジュール・足したテスト・指示書の関連テストだけ**: `cargo check -p mimageviewer --bin mimageviewer-core`、`.\scripts\test-focused.ps1`、`cargo nextest run -p mimageviewer --lib -E 'test(/<filter>/)'`、`cargo test -p mimageviewer --test integration <file>::`。`test-focused.ps1` の exit 2 だけで全件へ広げない。
- 本体 lib の全件は、統括が master への取り込みの後に 1 回、`.\scripts\test-lib-full.ps1 -ExcludeReleaseOnly` で流す (重いテストは外す)。リリース前は、`test-full.ps1` と `test-script` 版の lib 全件。全件は必ずこのスクリプトを通す (`cargo test -p mimageviewer --lib` を filter なしで打たない)。同じ状態の成功記録があれば流し直さない。共有の土台 (App の状態・非同期・複数ウィンドウ・vendor の egui 等・テストの共通基盤) を変えるブランチだけは、全件を流す。
- `.\scripts\test-full.ps1` は、土台を横断する変更の最終確認・リリース前・明示の依頼だけ。先に `target\release` の 6 本 (core・remote・epub-pdf・mcp・musicvideo・browser-host) が要る (`.\scripts\build-release.ps1`)。

### UI スナップショットテスト

`cargo test -p mimageviewer --test integration ui_snapshot::` で比べる。意図した変更は `UPDATE_SNAPSHOTS=1` で更新し、PNG を目で見てから、コードと一緒にコミットする。

### 修正完了時の実機確認用バイナリ

利用者から指示されたアプリの機能・動きの修正が終わり、関連テストが通ったら、原則として、最後の報告の前に `.\scripts\build-dev.ps1` を実行し、次と確認の手順を渡す (文書・テスト・build script だけの変更、利用者が不要とした時は省く。作れなければ理由を書く)。

```powershell
Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe
```

- 実際に使っている `%APPDATA%\mimageviewer` を開き、**設定・キャッシュ・ログを更新し得る**ことを警告する。先にインストール版 / 常駐版を終了してもらう。隔離しての確認が明示的に必要な時だけ、同じバイナリへ `--data-dir .\target\dev-runtime\data`。
- launcher・release だけの設定・埋め込み・変更した VST3 bridge・署名・配布の形を確かめる時は `build-release.ps1`。エージェントのツールから呼ぶ時は `*>&1` を付けない。

## 実機検証と設定データの保護

全文と例外の利用者の言葉は [docs/development-build-and-test-native.md](docs/development-build-and-test-native.md)。起動しない物は「絶対に守ること」の 1。

- 画面を操作する試験は、`.\scripts\prepare-portable-smoke.ps1` の使い捨て `target\portable-smoke\mimageviewer.exe` (データは `target\portable-smoke\data`) だけ。始める前に [interactive-release-verification.md](docs/interactive-release-verification.md) に従い、その回の了承を得る。
- ユニットテストで再現できない Windows の挙動を変えたら、確認を頼む前にバイナリを用意する。
- **例外 (利用者決定。メイン PC には広げない)**:
  - 2026-11-08: サブ PC の Windows Sandbox の中で、夜間の組み合わせ試験の runner が、試験用 portable ビルドを使い捨ての path で起動する場合だけ、毎回の承認なしでよい。Sandbox の外には広げない。
  - 2026-11-15: サブ PC では、確認のために、製品のインストーラを使い、入っている mIV を更新・アンインストールしてよい。データは試験用の場所 (`--data-dir` 等) へ。アンインストールの「保存したデータをすべて削除しますか」(v6.9 までは「設定とキャッシュを削除しますか」) は「いいえ」。
  - 2026-11-22: ノート PC (サブ PC2) も、上の 2 つと同じ範囲・同じ条件で使ってよい。
  - 2026-11-22: この 2 台の `%APPDATA%\mimageviewer` は、**そこでしか確かめられない確認に限って**使ってよい。それ以外は使い捨ての `--data-dir`。

## 公開文書の必須規則

全文は [docs/public-wording-policies.md](docs/public-wording-policies.md)。

- 機能を追加・変更・削除したら、`htdocs/mimageviewer/manual/`・`htdocs/mimageviewer/index.html`・該当する設計文書も同じ作業で更新する。
- 通信・保存・権限に関わる機能を足したら、製品ページの「安心して使えます」と `privacy.html` の「ネットワーク通信」「端末内に保存されるデータ」を両方確かめる。「〜だけ」「〜はありません」は機能追加で偽になる。
- 製品ページのカードは見出し 1 つ + 本文 1 段落、150 字まで (`python scripts/check_site_cards.py`)。
- マニュアル・製品ページに、版ごとの説明と実装用語を書かない。版番号はダウンロード欄のバッジだけ。
- **外部ダウンローダの名前・URL・使用例**を、公開文書・コミットメッセージ・設計文書に書かない。
- **モザイク関連**の UI・公開文書に、特定の画像投稿サイト名・基準名・適合の判定を書かない。モードは評価語でなく処理内容で説明する。
- 画像の生成ツール (Stable Diffusion・ComfyUI など) の名前は、**対応の説明として**公開文書・UI に書いてよい (2026-12-02 利用者決定)。ほかのサービスのコンテンツを、規約に反しうる方法で取得・加工する使い方を連想させる記載はしない。

## タグとリモート調査の要点

- **タグはファイルへ書かない** (正本は `tags.db`)。「ほかのソフトと共有できる」と書かない。XMP を書くのはレーティング (`write_rating_to_xmp`、既定 OFF) だけ。変えたら ExifTool で検証し、書き込みは `XMP_WRITE_LOCK` を通す。旧 XMP タグの経路を復活させない。
- **mIV Remote の不具合は、推測の前に** `%APPDATA%\mimageviewer-remote\remote-web-log-v2.jsonl` (`<data_dir>-remote`、ポータブルは `<exe_dir>\data-remote\`) を見る。

<a id="リリース手順チェックリスト"></a>

## リリース作業

始める時に [docs/release-checklist.md](docs/release-checklist.md) を**最初に全部読み、その順に進める**。`mimageviewer.exe` (launcher) は「単体exe版」、「ポータブル版」は loose-deps の zip だけを指す。

## Codex の使い方の要点

全文は [docs/codex-cli-usage.md](docs/codex-cli-usage.md)。

- 自分から呼ぶ時: 一塊の作業が動いた時 (完了報告の前)、デバッグで仮説と検証を 2〜3 周しても詰まっている時 (3 周目に入る前に必ず)、設計の選択に迷う時、重要な設計の実装前。定型の公開作業では要らない。
- モデル・effort・sandbox を毎回明示する。レビューは `--sandbox read-only`、実装は `--sandbox workspace-write`、どちらも `-c 'mcp_servers.mimageviewer.enabled=false'`。
- **同じタスク・同じ段階**は `codex exec resume` で続ける。長さを理由に新しい会話へ替えない (`--sandbox` は無い。model と effort は付け直す)。結果は `-o <FILE>` で受け、`tail` で切らない。stdin は必ず制御する (`< /dev/null`、または `-` + ファイルからの入力)。指示書に「区切りで止めて報告してよい」と書かない。
- 指摘はコードを読んで真偽を判断し、誤りは理由を添えて報告する。直したコミットに `Codex P<N> 対応` と書く。起動できなければ利用者に確認する。

## Git と整形の要点

全文は [docs/git-workflow.md](docs/git-workflow.md)。

- 始めに `git status` を見る。前からの未コミット差分は、取り込むかを利用者に聞く。
- コミット前に `cargo fmt` (引数なし) をかけ、同じセッションでコミットする。
- コミットは許可なしで、区切りごとに小さく。**Codex 等へ実装を出す前にコミットする。** 実機確認の前でも、テストが緑ならブランチにコミットしてよい (未確認と書く)。
- 「コミットして」は、ローカル `master` への merge まで (残す指示や conflict があれば止めて報告)。GitHub の既定は `main`、ローカルは `master`。v4 系の修正版は出さない。
- 作業ツリーを共有する時は `git commit [opts] -- <自分のパス>`。HEAD が自分のコミットでなければ reset / rebase しない。直後に `git log --oneline -1` を見る。

## ツール呼び出しの生テキスト漏れ

`call` や `<invoke name="...">` のような生テキストが出たら、その呼び出しは**実行されていない**。やり直しは 1〜2 回まで。直らなければ、利用者に新しいセッション (`/clear`) を頼む (`/compact` では直らない)。予防: 呼び出しはメッセージの先頭・単独で、1 メッセージに 1 つ。引数は短く、大きな Write より小さな Edit。会話を長く引きずらない。大きな skill は冒頭で読む。MCP と裏の Bash を増やしすぎない。原因と詳細は [docs/claude-code-notes.md](docs/claude-code-notes.md)。編集の後は、Read か git diff で変わったことを確かめる。

## User: Background

C++ は読めるが、Rust の borrow checker の細部には詳しくない。RTX 4090、Windows 11。承認と実機の確認は利用者が行う。
