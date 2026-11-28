# 実装指示書: §1.933 native 動画の提示後の表示状態の更新が release で実行されない

担当: Codex GPT-6.1 Sol / high (実装)。設計・検収: ClaudeCode Opus 5.5 / high。
作業ツリー: `G:\home\mimageviewer-fix933` (ブランチ `fix-933-video-visible`、master ce2308cfb = v5.9.0 公開後から)。
**v5.9.1 に単独で取り出せる修正**にする。色覚シミュレーション (§1.931) のコードはこのブランチには無いので、参照しない。

## 0. 決まり

- cargo のビルド・テスト・check・clippy を一切実行しない (`cargo fmt` だけ可)。テストは書くだけ。実行は設計担当が行う。
- git commit をしない。製品のバイナリを起動しない。
- 書き込み範囲: `src/` の中で修正に必要なファイル、`docs/native-video-visible-state-933.md` (新規、§3 の記録)、
  `docs/next-release-backlog.md` の §1.933 の状態の欄、`docs/video-architecture.md` (必要なら 1〜2 行)。それ以外は止めて報告。
- 挙動の変更は「release でも debug と同じ状態遷移・fence の更新になる」ことだけにする。それ以外の流れは変えない。
- まれな失敗は既定の割り切り (ログ + 通知)。回復の仕組みを足さない。
- 区切りで止めない。止めてよいのは設計判断が要るときと前提の矛盾だけ。

## 1. 不具合

`src/video/mod.rs` の 10 か所 (統括の確認: 4375・4832・5005・5983・6025・6067・6099・6364・6662・6882 行付近) で、
提示に成功した後の `frame_output.mark_current_visible(fence)` が `debug_assert!(...)` の中にある。release では
debug_assert の中が実行されないので、表示状態が `Hidden` のまま、または古い fence のまま残る。
bb258d95d (v3.10.0) から出荷版すべて。参考: 別ブランチ (cvd-sim-931) で作った監査の下書きが
`docs/briefs/fix-933-prior-audit-from-cvd-branch.md` にある (行番号はそのブランチのもので、ずれている)。

## 2. 直し方

- 提示の後に可視へ移す処理を `NativeFrameOutput` 側の小さな helper 1 つにまとめる。状態の更新は必ず実行し、
  戻り値 (更新できたか) だけを `debug_assert!` で検査する。10 か所すべてをこの helper に置き換える。
- **`debug_assert!` の中に副作用のある呼び出しを書けない形**にする: helper を使うことに加え、`src/` 全体
  (`src/video/` だけでなく) で `debug_assert!` / `debug_assert_eq!` / `debug_assert_ne!` の引数に、
  状態を変える呼び出し (`&mut self` を取る関数、`take` / `insert` / `remove` / `push` / `send` / `mark_*` / `retire*` /
  `set_*` / fence・カウンタの更新など) が無いかを監査する。見つけたら同じ形 (更新は通常の文、結果だけ assert) に直す。
- **再発防止のテスト**: `src/` のソースを走査し、`debug_assert` 系の引数の中で `mark_current_visible` など
  状態を変える既知の関数を呼んでいないことを検査するテストを足す (既存の「ソース走査の検査テスト」、例えば
  `ime_focus.rs` の raw TextEdit の検査の作り方に合わせる)。対象の関数名の一覧はテストの中に置き、理由をコメントに書く。
- **動作のテスト** (debug assertions の有無に依存しない形。実際の出力 thread の command の処理を通す):
  - 停止中に非表示 → 再表示した後、背景色 (既存の canvas 色の命令) と grade (`SetVideoGrade`) の変更で再提示されること。
  - 再表示・resize の落ち着き・拡縮の適用・ズーム・パノラマの後に、fence が提示のものへ更新されること。
  - 既存の command handler / frame presentation のテストの作り方に合わせる。

## 3. 影響の範囲の整理 (コードを読んで `docs/native-video-visible-state-933.md` に書く)

統括が知りたいこと:
1. **描き直されない場面**: release で状態が `Hidden` のまま、または fence が古いまま残ることで、何が起きないか。
   10 か所それぞれについて、どの操作の後に起き、その後のどの操作 (背景色・grade・ズーム・パノラマ・resize・再表示など) が
   描き直されなくなるか。`should_represent_for_visual_change` などの判定と結び付けて書く。
2. **資源が解放されずに残るか (メモリが増え続けるか)**: fence が更新されないことで、`retire_completed` などで
   解放されるはずのフレーム (GPU テクスチャ・CPU バッファ・共有テクスチャ) が残り続けるか。残るなら上限があるか
   (1 枚を握り続けるだけか、再生中に増え続けるか)。コードの根拠 (file:line) を付ける。
3. 実機で確かめる場合の手順の案 (利用者やサブ PC に頼む前提の短い手順。まだ頼まない)。
4. §2 の監査の一覧 (箇所・判断)。

推測と根拠を分け、実機で見ていないことは「コードから」「未確認」と書く。

## 4. 報告

変更したファイル、監査の結果の要約、影響の範囲の要約 (描き直されない場面・メモリが増え続けるか)、流してほしい nextest の filter。
