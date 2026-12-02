# 実装指示書: §1.975 付箋ボード P1a — 保存形式 (`ref_board.db`) と store worker

作成: 2026-12-03 / ClaudeCode (設計担当)。実装担当: Codex `gpt-6.1-sol` / high。
ブランチ: `claude/fusen-975-impl` (worktree `C:\home\mimageviewer\.claude\worktrees\ref-board-975-da6088`)。P0 の後に行う。

## 最初に読むもの

1. `CLAUDE.md` と `AGENTS.md` (特に「まれな失敗は既定で割り切る」「永続データ・スキーマ変更時の判断」「UI スレッドで同期 I/O をしない」)。
2. 設計書 `docs/reference-board-975-plan.md` の §3 (用語)、§5.2 (状態を減らす手。特に 1・4・5)、§5.3 (部品と所有、起動・起床・終了の契約)、§5.5 (メモリ・合計の上限)、
   §6.1 (宛先と寿命)、§6.3 (保存する画像)、§10 (終了の順序)、§11 (保存する配置と今の窓の矩形)、§14 (永続データ・transaction の単位・まれな失敗)。
3. 作法の手本: `src/folder_order.rs` (単一 actor、版の確認、未知の版で原本を残す、テストの組み立て)。

## 目的

付箋ボードの永続データ `ref_board.db` と、その唯一の読み書き手である store worker を、**App に触れずに**作る。
App・board スレッド・UI からの呼び出しは P1a では作らない (§1.967 の App の Box 化の後)。

## 作るもの

新しいモジュール `src/ref_board/` (`mod.rs` を作り、`src/lib.rs` か `src/main.rs` の既存のモジュール宣言の流儀に従って登録する)。

### 1. 型 (`src/ref_board/model.rs`)

- `WorkspaceId(i64)`、`ItemId(i64)`、`ImageHash([u8; 32])` (DB では小文字 16 進の TEXT)。
- `DisplayState { Empty, Hidden(WorkspaceId), Shown(WorkspaceId) }`、`OperationMode { Movable, ViewOnly }` (「動かせる」「見るだけ」)。
- `Placement { x: i32, y: i32, scale: f64, monitor_device: String, monitor_work_rect: [i32; 4], dpi: u32 }` (§11。窓の大きさは保存しない)。
- `ItemView { rotation: Rotation90 (0/90/180/270), flip_h: bool, flip_v: bool, crop: NormRect, opacity: f32 }`。`NormRect` は回転・反転の前の元画像基準の正規化座標 (0〜1、幅と高さは正)。
- `Workspace { id, name, sort_order, topmost }`、`ItemRow { id, workspace_id, image_hash, placement, view, z }`、`ImageMeta { hash, width, height, has_alpha, source_label }`。

### 2. 画像の符号化 (`src/ref_board/image_codec.rs`)

- `image_hash(width, height, rgba) -> ImageHash`: SHA-256。入力は幅・高さ (リトルエンディアンの u32) と RGBA の並び (§6.3)。
- `limit_long_edge(rgba image, 8192) -> image`: 長辺が 8192 px を超えるときだけ縦横比を保って縮める (§6.3、利用者決定)。縮小には既存の helper (例: `src/fast_resize.rs`) を使う。
- `encode_lossless_webp` / `decode_webp`: `image::codecs::webp::WebPEncoder::new_lossless` (既存の使用例: `src/canonical_image_loader.rs`)。透明を保つ。

### 3. DB (`src/ref_board/store.rs`)

- 場所は `crate::data_dir::get().join("ref_board.db")`。テストは一時ディレクトリの path を受ける `open_at`。
- 開くとき: `busy_timeout`、`journal_mode=WAL`、`foreign_keys=ON`。
  - `user_version` が 0 (新規): **表を作る前に** `auto_vacuum = INCREMENTAL` を設定し、表を作って 1 にする。
  - 1: そのまま使う。
  - それ以外: **何も書き換えず**、型付きのエラー (`UnsupportedVersion`) を返す (§14)。folder_order と同じく原本を残すテストを書く。
- 表は §14 のとおり。`workspaces.id INTEGER PRIMARY KEY AUTOINCREMENT` (ID を再利用しない。§5.2-1)、`items.workspace_id` は `ON DELETE CASCADE`、`items.image_hash REFERENCES images(hash)`、
  `state(key PRIMARY KEY, value)` に表示状態 (`empty` / `hidden:<id>` / `shown:<id>`) と操作の状態。未知の値は読み込み時に `Empty` / `Movable` として扱い、ログに残す (書き換えない)。
- 操作 (どれも 1 つの transaction。§14「transaction の単位」):
  - `load_summary()`: ボードの一覧・表示状態・操作の状態。
  - `load_items(ws)`: そのボードの item (画像の BLOB は含めない)。`load_image(hash)`: WebP と寸法。
  - `create_workspace(name)`、`rename_workspace`、`set_topmost`。
  - `delete_workspace(ws)`: 削除 (item は cascade)、どの item からも参照されなくなった画像の削除 (全ボードの item を基準に `NOT EXISTS`)、表示状態の更新
    (§5.4: 選択中 (`Shown`/`Hidden` の ws) を消したら残りの先頭の `Hidden`、無ければ `Empty`。選択中でなければ状態は変えない)。
  - `add_item(ws, image, item, budget_bytes)`: 合計の上限の検査 (宛先のボードの全 item の画像を、同じ画像は 1 回だけ数えて `width * height * 4` の合計。新しい画像が既にそのボードにあれば足さない) →
    画像の追加 (同じハッシュがあれば追加しない) → item の追加。結果は `Added(ItemId) | WorkspaceMissing | OverBudget`。
    宛先のボードが無い (削除済み) ときは何も書かずに `WorkspaceMissing` (外部キーの失敗を通常の結果として扱う)。`OverBudget` は書き込みの失敗ではない (§5.5)。
  - `duplicate_item(item)`、`remove_item(item)` (参照されなくなった画像も同じ transaction で削除)。
  - `update_placement(item, Placement)`、`update_view(item, ItemView)`、`set_z(item, z)`: 列の単位で書く。**ボード全体を書き直す操作は作らない**。
  - `set_display_state`、`set_operation_mode`。
  - 画像を消した操作の後に、上限付きの `PRAGMA incremental_vacuum(N)` を行う (N は定数)。

### 4. store worker (`src/ref_board/store_worker.rs`)

- 1 本のスレッドが DB を開き、要求を受付順 (FIFO) に処理する。要求と応答は型付きの enum。応答は要求ごとに呼び出し側が渡す送り先 (channel) へ返す。
  将来 board スレッドを起こすために、応答を送った後に呼ぶ「起こす関数」(`Box<dyn Fn() + Send>`) を受け取れるようにする (P1a のテストでは何もしない関数でよい)。
- 開けない・版が違う・書き込みに失敗したとき: ログを残し、型付きの結果を返す。**書き込みに失敗したら、以後の変更の要求を受け付けず「変更を止めています」を返す**
  (読み取りは続ける。§14・Q12)。再試行しない。原本を作り直さない。
- 終了: `shutdown_and_join()` は、新しい要求の受付を止め、**受け付け済みの要求をすべて処理してから**スレッドを終える (§10)。`src/depth_export.rs` の `DepthExportProcessOwner` の分担を参考にする。
- panic は worker の中で受け止め (`catch_unwind`)、以後は「使えません」を返す (§5.3)。自動で再起動しない。

## 守ること

- **App (`src/app.rs`、`src/app/`)、UI、`Settings`、`src/materializer.rs` には触れない**。モジュールの登録の 1 行だけは例外。触る必要が出たら止めて報告する。
- 未リリースの新しい保存先なので移行の処理は作らない (コミットの際に設計担当が「未リリースのため移行なし」と書く)。
- まれな失敗に再試行・途中状態の保持・多段の回復を足さない (CLAUDE.md)。
- **cargo のビルド・テストは実行しない**。`cargo fmt` (引数なし) だけは実行してよい。コミットはしない。
- 指示と食い違う前提をコードで見つけたら、推測で進めずに止めて報告する。

## テスト (追加する。実行は設計担当)

`src/ref_board/` の各ファイルの `#[cfg(test)]` に置く。一時ディレクトリだけを使い、実際の data-dir に触れない。

1. 新規作成で `user_version = 1`、`auto_vacuum = INCREMENTAL`、外部キーが有効。
2. 未知の版 (例: 99) の DB を開くと `UnsupportedVersion` で、表・行・`user_version` が変わらない。
3. ボードを削除して作り直しても ID が再利用されない。削除したボードへの `add_item` は何も書かずに `WorkspaceMissing`。
4. `delete_workspace` の表示状態の遷移 (選択中の `Shown` / `Hidden` → 残りの先頭の `Hidden`、最後の 1 つなら `Empty`、選択中でなければ変わらない)。
5. 画像の削除は全ボードの item を基準にする (別のボードが同じ画像を使っていれば残る)。`remove_item` で最後の参照が消えたら画像も消える。
6. 合計の上限: 同じ画像を 2 回置いても 1 回分だけ数える。超えると `OverBudget` で何も書かない。
7. `update_placement` / `update_view` が他の列を変えない。
8. store worker: 受付順に処理する。`shutdown_and_join` が受け付け済みの書き込みをすべて終えてから戻る。書き込みの失敗の後は変更の要求を拒否し、読み取りは続ける (失敗は読み取り専用の接続などで起こす)。
9. image_codec: ハッシュが寸法と画素の両方で変わる、8192 px を超える画像だけが縮む (縦横比を保つ)、WebP の往復で透明が残る。

## 完了の報告に書くこと

- 作ったファイルと公開した型・関数の一覧。
- 設計書の各節 (§5.4・§5.5・§6.3・§10・§14) との対応。
- 追加したテストの名前と、設計担当が流すべきテストの filter (例: `cargo nextest run -p mimageviewer --lib -E 'test(/ref_board::/)'`)。
- 指示と食い違った点・判断に迷った点。
