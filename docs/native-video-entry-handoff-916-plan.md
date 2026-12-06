# 動画の全画面へ入るとき、前の表示を残して一手で切り替える — §1.916 (b) 設計書 (下書き)

- 状態: **下書き (2026-12-06、black-916)。実装しない**。detached 凍結の手順 (§7) と Sol の設計レビューを経てから、
  §8 の論点を利用者に相談する。
- 前提: §1.916 (a) の a2 (初回 open では最初のフレームを hidden の presenter へ提示してから公開する) と
  a1 (GPU の準備を窓の作成と並行) が入っていること。(b) は a2 の上に乗る。
- 根拠: [next-release-backlog.md](next-release-backlog.md) §1.916 の調査、共有メモ black-916-investigation.md。
  実行時の数値はサブ PC の観測 (v5100-916・v590b の記録) で、エージェント自身の観測は無い。

## 1. 何が問題か

一覧 (または全画面の静止画) から全画面の動画へ入ると、presenter が最初のフレームを出すまで、App は
「起動カバー」として黒い全画面 viewport を出し (`ui_fullscreen.rs::show_native_video_black_backdrop`)、main を cloak する。
起動の各段 (窓の作成・render core の作成・表示・最初の提示) の合計は利用者の環境で約 0.7 秒の見込みで、その間画面全体が黒い。
(a) で段を短くしても黒は約 0.45〜0.5 秒残る見込み。

## 2. 守る不変条件

1. 動画の全画面へ入るとき、presenter が**中身 (最初のフレーム、または上限に達した後の準備中 / エラーの overlay) を持って
   表示される**まで、直前の表示 (一覧、または全画面の静止画) を画面に残す。黒い起動カバーは出さない。
2. 直前の表示から presenter への切り替えは、presenter の表示 (`ShowWindow`) の 1 回で起きる。間に別の窓の状態を挟まない。
3. 切り替えの間、前面 (foreground) は常に mIV の窓が持つ。直前の表示の窓 → presenter の活性化、で受け渡す。
4. 待ちの間 (下の Preparing) に画面に残す表示は、入力を受け付けない (§4)。

## 3. 構造

### 3.1 状態を 1 つの所有者にまとめる

全画面の動画へ入ってから presenter が公開されるまでを、App の 1 つの型付き状態で表す。新しい bool / Option を足さない
(detached-rework-plan.md §2 の 3)。値は既存の事実から導く:

```
enum NativeVideoEntryPhase {
    /// presenter がまだ公開されていない。直前の表示を残す。
    Preparing { from: EntrySource },   // EntrySource = Grid | StillFullscreen
    /// presenter が公開され、前面同期が済んだ。今の backdrop 後の状態と同じ。
    Shown,
}
```

- `Preparing` かどうかは、今 backdrop を出す条件 (`startup_cover`: Fullscreen・in-window でない・`hwnd_ready` でない・
  `native_video_presenter_pending_for_fs`) と同じ事実から導く。`from` は open の時点の presentation (一覧か、全画面の静止画か)
  を open の要求に載せて運ぶ。
- in-window・detached の placement は対象外 (今のまま)。

### 3.2 一覧から入るとき

- `Preparing` の間、main は cloak しない。backdrop を出さない。
- main は一覧を描き続ける (今の backdrop 中の early-return、`app.rs` の `native_main_backdrop` の枝に入らない)。
  ただし入力は §4 のとおり受け付けない。
- 論点 B1 (§8): `fullscreen_idx` が `Some` の状態で一覧を描くと、一覧の描画経路の `fullscreen_idx` 依存の分岐を通る。
  案は (i) 一覧を通常どおり描き入力だけ止める、(ii) main の描画を止めて DWM に前の 1 枚を残させる (eframe の root viewport は
  毎フレーム present するので、vendor の eframe に「この frame は present しない」入口が要る)。(i) は分岐の洗い出しが要り、
  (ii) は vendor の変更が要る。実装前にどちらが小さいかをコードで確かめる。

### 3.3 全画面の静止画から入るとき (§1.111 の経路)

- 全画面 viewport は同じ id (`fullscreen_viewport_id`) のまま、`Preparing` の間は黒ではなく直前の静止画を描き続ける。
- 今は同じ viewport が黒い backdrop に切り替わり、presenter の表示後に `Visible(false)` で隠される。(b) では隠す時点だけが残る。

### 3.4 切り替え (Preparing → Shown)

1. render が最初のフレームを hidden の presenter へ提示する (a2)。
2. pump が presenter を活性化して表示し、公開する (今と同じ `SW_SHOW` + raise)。presenter は main 所有の最前面の popup なので、
   この時点で画面は動画になる。前面も presenter に移る。
3. App は公開を観測したフレームで、一覧から入った場合は main を cloak し、静止画から入った場合は全画面 viewport を隠す
   (今の `hide_native_video_black_backdrop_if_shown` と同じ手順)。どちらも presenter の下で起きるので見えない。
- 2 と 3 の間に 1 フレーム以上空いても、presenter が上にあるので直前の表示が見えるだけで黒は出ない。

### 3.5 上限

a2 は、最初のフレームが来ない・遅い動画のために、上限時間 (a2 の定数、目安 750ms) で presenter を公開する。(b) の `Preparing` は
presenter の公開で終わるので、**前の表示を残す上限は a2 の上限と同じ値**になる。別の時計を App に持たない。
上限に達した後は、presenter が準備中 / エラーの overlay を出した状態で表示される。

## 4. Preparing 中の入力

- 直前の表示 (一覧 / 静止画の viewport) は入力を受け付けない。「長い処理はモーダルにして割り込みを消す」(CLAUDE.md の設計の簡素化)。
- Esc と窓の閉じる操作は、今の backdrop と同じく全画面を閉じる (open の取り消し)。今の `show_native_video_black_backdrop` は
  backdrop の中で動画のキー (`handle_native_video_key_event`) と Esc を処理している。(b) では同じ処理を直前の表示の窓で行う。
- 論点 B2 (§8): 押しっぱなしのキー (§1.111 の高速送り) を、Preparing 中に捨てるか、presenter の表示後に効かせるか。
  今は backdrop が動画のキーとして処理している。
- 前面は直前の表示の窓が持ち続けるので、§1.111 の「前面が他のアプリへ移る区間」はこの経路では生じない見込み (推論。
  §1.111 の着手条件のキー入力所有権の整理と合わせて確認する)。

## 5. 状態の組み合わせを減らす検討 (CLAUDE.md の設計の簡素化)

- 採用: Preparing をモーダルにする (§4)。Preparing 中の別の項目への移動・別ウィンドウ・履歴などの割り込みを受け付けないので、
  「待ちの途中で別の操作が入った」組み合わせを扱わない。Esc / 閉じるだけを open の取り消しとして既存の close 経路に乗せる。
- 採用: 上限を a2 と共有する (§3.5)。App に独自のタイマーを持たない。
- 採用しない: 直前の表示を画像として撮って黒い窓に貼る案。表示の所有者が増え、DPI・色・タスクバーの扱いが別経路になる。
- 採用しない: 待ちの間に動画の縮小画像を出す案。再生位置の記憶で途中から始まるとき、1 枚目と違う絵から切り替わる。

## 6. まれな失敗

presenter の作成・表示の失敗は、今の故障経路 (ログ + 通知 + 既存の close) で割り切る。Preparing のための回復処理は足さない。

## 7. detached 凍結の手順

- 触れる見込みの経路: `ui_fullscreen.rs` の native 動画の backdrop の枝 (`viewer_session_is_detached_or_switching` を条件に持つ)、
  `app.rs` の main の cloak (`prepare_viewer_presentation_open` 末尾と update の `native_main_backdrop` の枝)、
  全画面 viewport の隠し方 (`hide_native_video_black_backdrop_if_shown`)。
- 実装前に detached-rework-plan.md §2 を読み、ClaudeCode と Codex の双方のレビューで「症状パッチではなく構造的修正である」ことに
  合意し、触れた範囲と理由を §11 に記録する。

## 8. 論点 (Sol の設計レビューの後、利用者に相談)

1. **前の表示を残す上限の秒数** (= a2 の上限)。短いと遅い動画で準備中の表示が早く出る (黒くはならない)。長いと壊れた動画で
   一覧のまま反応が無い時間が延びる。
2. B1: 一覧から入る場合の main の描き方 ((i) 描き続けて入力を止める / (ii) present を止める)。
3. B2: Preparing 中に押されたキー (押しっぱなしを含む) の扱い。
4. §1.111 を同時に扱うか (着手条件のキー入力所有権の整理との関係)。

## 9. テスト計画 (実装時)

- 状態遷移: Grid / StillFullscreen から入り、公開前は main の cloak・backdrop の表示が起きないこと、公開を観測したフレームで
  cloak / viewport の隠しが 1 回起きること。
- 入力: Preparing 中の Esc が open を取り消し、それ以外のキーが一覧 / 静止画の操作として処理されないこと (handler-level)。
- 上限: 最初のフレームが来ない source で、a2 の上限で公開され、Preparing が終わること。
- in-window・detached の placement で今の挙動が変わらないこと。
- 実機 (サブ PC): 一覧から 4K の動画、全画面の静止画から ↓ 押しっぱなしで動画、壊れた動画、の録画と前面の記録。
