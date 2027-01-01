# ClaudeCode の運用メモ

> 下の各節は、CLAUDE.md の節を**原文のまま**移したもの (変えたのは、相対リンクと、正本の指し先だけ) (§1.1457)。要約だけが CLAUDE.md に残る。決まりを変える時は、この文書を直してから、要約を合わせる。
> 本文の「下の〜」「本書」は、移す前の CLAUDE.md の中の位置を指す。

## Claude Code tool call reliability rules（ツール呼び出しの生テキスト漏れ対策）

**症状**: ツール呼び出しの直前に `call` / `court` / `<invoke name="...">` /
`<parameter name="...">` のような生テキストが出て、ツールが実行されずに失敗する。

**根本原因 (2 段構え)**:
1. **制御トークン破損** — ツール呼び出しの開始タグが、サンプリング時に語彙的に隣接する
   別トークン (`call` / `court` 等) に化ける。ハーネスがパースできず生テキストとして漏れる。
2. **自己汚染 (in-context few-shot poisoning)** — 壊れた呼び出しが会話履歴に残ると、
   モデルがそれを「正しい例」と誤認し、以降の呼び出しでも決定論的に同じ壊れ方を繰り返す。
   → **セッション内でリトライを重ねても直らない。むしろ悪化する。**

### 発生確率を下げる (予防)

- **ツール呼び出しはメッセージの先頭・単独で出す**。同じメッセージ内で呼び出し前に説明文を
  書かない (説明はツール結果が返ってから書く)。
- **1 メッセージ 1 ツール呼び出し**。多数の Read/Edit/Bash を 1 応答にまとめて撃たない。
- **ツール引数は短く保つ**。段落級の長い引数は避ける。長い / 複雑なシェルコマンドは一旦
  スクリプトファイルに書いてから実行する。
- 大きな全文 Write より、小さな targeted Edit を優先する。
- **セッションを長く引きずらない**。複数日 resume や 1M トークン級の巨大文脈で発生率が上がる。
  区切りごとに git / メモに状態を保存し、必要なら新セッションに移る。
- マークアップ密度の高い大型 skill は途中ロードを避け、セッション冒頭で読み込む。
- 同時起動の MCP サーバや background Bash を増やしすぎない。

### 発生してしまったときの対応 (最重要)

- 生テキストが出たら、そのツール呼び出しは**実行されていない**とみなす。
- **リトライは最大 1〜2 回まで**。それで直らなければ**それ以上リトライしない** (履歴汚染が
  進み、決定論的に失敗し続けるため。粘るほど悪化する)。
- 直らない場合は**ユーザーに「新しいセッションを開始 (`/clear`) してほしい」と平文で伝える**。
  セッション内で確実に回復する手段は `/clear` (汚染履歴の切り離し) だけ。
- **`/compact` を回復手段にしない** (compact 直後に再発する)。フルな新セッションを選ぶ。
- 「もっと注意して」系の自己叱咤・追加指示は効かない (注意の問題ではなく文脈アンカーの問題)。
- 更新で直る保証はない (公式修正は未出荷の時期がある) が、Claude Code は最新版に保つ。
- (未確認の回避策) Opus 4.8 で頻発する場合、モデルを Opus 4.7 / Sonnet に切り替えると
  減るという報告がある。確実ではないので、まずは上記の `/clear` を優先する。

### 一般の後処理

- After any Write/Edit, verify with Read or git diff that the file actually changed.

## 移した節の行き先

他の文書やコメントが「CLAUDE.md の〜節」と書いていたら、この表で移動先を引く。

| 元の節 | 移動先 |
| --- | --- |
| バグ修正の一般原則、設計の簡素化、まれな失敗は既定で割り切る、動きを決めるときは判断基準に従う、通常の使い方が不便になる変更、観測の出どころを落とさない、永続データ・スキーマ変更時の判断、Detached viewer リワーク中のルール (全文と経緯) | [docs/dev-policy.md](dev-policy.md) (要約は CLAUDE.md) |
| 開発・公開担当とレビューの既定、AGENTS.md の Model Roles And Coordination (全文と経緯) | [docs/model-roles.md](model-roles.md) (要約は CLAUDE.md と AGENTS.md) |
| Claude Code tool call reliability rules、移した節の行き先 | この文書 |
| Overview | [docs/project-reference.md](project-reference.md) |
| コーディングの必須規則 (全文) | [docs/coding-conventions.md](coding-conventions.md) (要約は CLAUDE.md) |
| ネイティブ依存物の必須規則 (全文) | [docs/native-dependencies.md](native-dependencies.md) (要約は CLAUDE.md) |
| UI スナップショットテスト (全文) | [docs/ui-snapshot-policy.md](ui-snapshot-policy.md) (要約は CLAUDE.md) |
| 利用者へ渡すコマンドは PowerShell で書く、開発中のビルド・テスト選択、修正完了時の実機確認用バイナリ (全文) | [docs/development-build-and-test.md](development-build-and-test.md) (要約は CLAUDE.md) |
| 実機検証と設定データの保護 (例外の全文と利用者の言葉) | [docs/development-build-and-test-native.md](development-build-and-test-native.md) (要約は CLAUDE.md) |
| 「ダイアログ (egui::Window)」「UI / スクロール」(「Key Design Decisions」の下位節) | [docs/coding-conventions.md](coding-conventions.md) |
| 「製品ページのカードは短く保つ」(「コード修正時のドキュメント同時更新」の下位節) | [docs/public-wording-policies.md](public-wording-policies.md) |
| Tech Stack | [docs/project-reference.md](project-reference.md) |
| Project Structure | [docs/project-reference.md](project-reference.md) |
| vendor/ 一括セットアップ (新規 clone / vendor/ 消失時の復旧) | [docs/native-dependencies.md](native-dependencies.md) |
| Implementation Phases | [docs/project-reference.md](project-reference.md) |
| Key Design Decisions | [docs/coding-conventions.md](coding-conventions.md) |
| mIV Remote の不具合調査は、まずサーバ側ログを見る ⚠️ | [docs/remote-debugging.md](remote-debugging.md) |
| Supported Image Formats | [docs/project-reference.md](project-reference.md) |
| Performance Notes | [docs/project-reference.md](project-reference.md) |
| Screenshot Workflow | [docs/project-reference.md](project-reference.md) |
| PDFium 管理 | [docs/native-dependencies.md](native-dependencies.md) |
| ONNX Runtime 管理 | [docs/native-dependencies.md](native-dependencies.md) |
| Susie 32bit ワーカー管理 | [docs/native-dependencies.md](native-dependencies.md) |
| FFmpeg LGPL DLL 管理 | [docs/native-dependencies.md](native-dependencies.md) |
| LibRaw ソース・ライセンス管理 | [docs/native-dependencies.md](native-dependencies.md) |
| VST3 host bridge 管理 (v0.9.0+) | [docs/native-dependencies.md](native-dependencies.md) |
| Markdown / テキストファイルのエンコーディング (BOM 必須ケース) | [docs/coding-conventions.md](coding-conventions.md) |
| UI 文字列の Unicode グリフ選定ルール | [docs/coding-conventions.md](coding-conventions.md) |
| タグ / レーティングの保存先と ExifTool 検証 | [docs/tag-storage-and-xmp.md](tag-storage-and-xmp.md) |
| 動画メタ情報の扱いと外部ダウンローダの言及禁止ポリシー | [docs/public-wording-policies.md](public-wording-policies.md) |
| モザイク・成人向け画像処理の表記ポリシー | [docs/public-wording-policies.md](public-wording-policies.md) |
| Distribution | [docs/release-checklist.md](release-checklist.md) |
| コード修正時のドキュメント同時更新 | [docs/public-wording-policies.md](public-wording-policies.md) |
| リリース手順チェックリスト (Phase 0〜6) | [docs/release-checklist.md](release-checklist.md) |
| Codex CLI レビュー | [docs/codex-cli-usage.md](codex-cli-usage.md) |
| 実機検証用バイナリの準備 (Windows ネイティブ機能) | [docs/development-build-and-test-native.md](development-build-and-test-native.md) |
| Formatting | [docs/git-workflow.md](git-workflow.md) |
| Git Workflow | [docs/git-workflow.md](git-workflow.md) |
| 「マニュアル・製品ページの記述方針」(「コード修正時のドキュメント同時更新」の下位節) | [docs/public-wording-policies.md](public-wording-policies.md) |
| 「検証起動時の設定データ保護」(「実機検証用バイナリの準備」の下位節) | [docs/development-build-and-test-native.md](development-build-and-test-native.md) |
| 「worktree + Windows junction の地雷」「複数の Claude Code セッションを並行で動かす」(「Git Workflow」の下位節) | [docs/git-workflow.md](git-workflow.md) |
| 「開発時に core を直接起動したいとき」「FFmpeg ライセンス対応」(「FFmpeg LGPL DLL 管理」の下位節) | [docs/native-dependencies.md](native-dependencies.md) |
| 「IME 対応」「UI スレッドでの同期 I/O」「並行処理」(「Key Design Decisions」の下位節) | [docs/coding-conventions.md](coding-conventions.md) |
