# 実装指示書: §1.975 付箋ボード P0 — 外部ツールの素材読み込みと画素出力を共有できる形に切り出す

作成: 2026-12-03 / ClaudeCode (設計担当)。実装担当: Codex `gpt-6.1-sol` / high。
ブランチ: `claude/fusen-975-impl` (worktree `C:\home\mimageviewer\.claude\worktrees\ref-board-975-da6088`)。

## 最初に読むもの

1. `CLAUDE.md` と `AGENTS.md` (特に「バグ修正の一般原則」「UI スレッドで同期 I/O をしない」「Git と整形の要点」)。
2. 設計書 `docs/reference-board-975-plan.md` の §6.1 (「UI スレッドでの準備は、外部ツールへの受け渡し (§1.329) の境界に揃える」の表と箇条)、§12 の「外部ツールへの受け渡し」の行、§18 第 3 回。
3. `docs/ui-responsiveness.md` §2.1.1 (外部受け渡し実体化 worker)。
4. `src/materializer.rs` 全体。特に `MaterializeSession::materialize`、`load_page_edits`、`render_materialize_source`、`render_materialize_page`、`check_current`、`EditDatabases`。

## 目的

付箋ボードは、一覧・全画面の「付箋にする」で、外部ツールへの受け渡しと**同じ素材の読み込み (worker が DB を read-only で読む) と同じ合成器**で 1 枚の RGBA 画像を作る。
今の `MaterializeSession` は、素材の読み込みと画素の出力が、外部ツール用の一時ファイル・cache・generation (`MaterializerInner`) と結び付いている。
P0 では、**素材の読み込みと画素の出力だけを、一時ファイル・cache・generation・起動の ACK を持たない部品に切り出す**。
外部ツールへの受け渡しはこの部品を使うように載せ替え、**外部ツールの挙動は一切変えない**。付箋ボード側の呼び出し (App・UI・board スレッド) は P0 では作らない。

## 作るもの

1. `src/materializer.rs` に、素材の読み込みと画素の出力を持つ部品を作る (名前は例: `EditRenderer`)。
   - 持つもの: 補正 DB 群の read-only 接続 (`EditDatabases`、初回に開く)、RAW の decode 文脈 (`Option<RawDecodeContext>` の executor)。一時ファイル・cache・generation は持たない。
   - `load_page_edits` 相当: `PageEditContext` から `LoadedPageEdits` を作る。今の `MaterializeSession::load_page_edits` の中身をここへ移す。
   - 画素の出力: `MaterializeSource` (単ページ・`MergedSpread`) と、`Option<&MaterializePageEdits>`、`pdf_render_long_edge`、`raw_brightness`、`cancel` を受け、
     `egui::ColorImage` と AI の結果 (`Vec<AiResultInfo>`) を返す。中で編集の読み込み (`Some` のとき)、EPUB の read target の解決、`render_materialize_source` を行う。
     `VideoFrame` は付箋ボードの対象外なので、この部品では受け付けずエラーを返す (外部ツール側の `VideoFrame` の処理は今の場所に残す)。
   - **「まだ続けてよいか」の確認は呼び出し側が渡す**。今の `check_current(&self.inner, cancel, generation)` の呼び出し位置 (DB を 1 つ読むごと・フォント読み込みの前後など) はそのまま残し、
     確認の中身を呼び出し側の関数 (例: `&dyn Fn() -> Result<(), String>`) にする。外部ツールは今と同じ `check_current` (同じエラー文言) を渡す。
     付箋ボードは将来、自分の取消フラグだけを見る関数を渡す。確認の回数・順序・エラー文言を外部ツールで変えないこと。
2. `MaterializeSession` はこの部品を 1 つ持ち、`materialize` の編集の読み込みと PNG 出力前の画素の生成をこの部品に任せる。
   cache key・指紋・`decide_materialization`・一時ファイルの予約と書き込み・`lease.finish`・`VideoFrame` の分岐はそのまま `MaterializeSession` に残す。
3. 公開範囲は `pub(crate)` まで。新しい部品のコンストラクタは、RAW の decode 文脈を受け取る形にする (付箋ボードの worker が自分で作れるように)。

## 守ること

- **外部ツールの挙動・出力・エラー文言・取消の位置を変えない** (挙動を変えないリファクタ)。既存の materializer / external_tool のテストを変更・削除しない。
- App (`src/app.rs`、`src/app/`)、`src/external_tool.rs` の App 側、UI、`Settings` には触れない。触る必要が出たら止めて報告する。
- UI スレッドから新しい同期 I/O を呼ぶ経路を作らない (この部品は worker でだけ使う)。
- **cargo のビルド・テストは実行しない** (PC の負荷の規則。ビルドとテストは設計担当が共有ランナーで流す)。`cargo fmt` (引数なし) だけは実行してよい。
- コミットはしない (設計担当が確認してからコミットする)。
- 指示と食い違う前提をコードで見つけたら、推測で進めずに止めて報告する。

## テスト (追加する。実行は設計担当)

`src/materializer.rs` の `#[cfg(test)]` に追加する。既存のテスト用 helper (`zip_request`、`write_test_zip`、見開きのテストの組み立て) を使ってよい。

1. 新しい部品の出力の画素が、同じ要求で `MaterializeSession::materialize` (`TempEdited`) が書いた PNG を読み直した画素と一致する。単ページと `MergedSpread` の両方。
2. 新しい部品だけを使っても、materializer の一時ディレクトリを作らない・触らない。
3. 呼び出し側の確認関数が `Err` を返すと、その時点で同じエラーを返して止まる (DB を読む途中の取消)。
4. `VideoFrame` を渡すとエラーになる。

## 完了の報告に書くこと

- 変更したファイルと、移した処理の対応 (移す前 → 移した後)。
- 外部ツールの挙動を変えていない根拠 (確認の呼び出し位置・回数・文言・cache key・指紋が同じであること)。
- 追加したテストの名前と、設計担当が流すべきテストの filter (例: `cargo nextest run -p mimageviewer --lib -E 'test(/materializer::/) | test(/external_tool::/)'`)。
- 指示と食い違った点・判断に迷った点。
