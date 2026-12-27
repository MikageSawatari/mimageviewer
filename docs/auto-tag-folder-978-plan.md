# §1.978 AI タグ付けの裏での作業とフォルダの再帰 — 設計

- 状態: **実装済み (2026-12-03)。設計の独立レビューは 3 回目で ACCEPT、実装の独立レビューは 2 回目で ACCEPT。本体 lib の全件 22,919 件成功、UI スナップショットは設計担当が目で確認、build-dev 済み。実機確認は未実施 (§11)**。利用者の判断はすべて出た (U1 = 案 1、U2 = 中まで消す、U3 = U1 に従う、U4 = AI 説明文も揃える、U5 = E2、§6.1 = 一覧の判定を v5.12.0 に先に入れる)。一覧の判定は §1.978a (ブランチ `claude/autotag-folder-filter-978a`) で v5.12.0 向けに別に進める。この文書の残りは v5.13.0 向け。
- 対象の版: v5.13.0 以降 (v5.12.0 の締め切り 12/4 昼の後に master へ取り込む。取り込みは統括)。
- 関連: [auto-tagging-946-plan.md](auto-tagging-946-plan.md) (§4.2 作成ジョブ、§4.10 内容の区分)、
  [subfolder-expansion-view-plan.md](subfolder-expansion-view-plan.md) (再帰の走査規則)、
  バックログ [§1.978](next-release-backlog.md)。

## 1. 利用者の要望 (2026-12-03)

1. 22 万件の AI タグ付けに一晩かかった。ほかのツールのように裏で作業させ、作業中の進捗窓を閉じられるようにしたい。
2. フォルダを選んで実行したら、フォルダの下の画像へ再帰的にタグを付けたい (今はサブフォルダを展開して Ctrl+A で実行できるが、
   フォルダに対して実行できるほうが直感的)。
3. 重いので、選択にフォルダが含まれるときは、まずファイルを数え、その件数で実行してよいかを確認ダイアログで聞く。

処理速度 (1 件あたりの時間) の改善はこの項目の範囲に入れない (§7 に気づいた点だけを書く)。

## 2. 今の作り (コードの参照、v5.11.0)

### 2.1 進捗窓とジョブ

- ジョブの持ち主は App の `auto_tag: Option<Box<AutoTagActivity>>` 1 つ (`src/auto_tag_job.rs`)。
  `PreparingModel / Running / Stopping / Finished / Removing` の型付きの状態。推論は worker スレッド
  (`src/ai/auto_tag_job_worker.rs`)、App は 1 件ごとに `advance()` で次の 1 件を送る。
- 進捗窓 `src/ui_dialogs/auto_tag_job.rs::draw_progress` は**モードレス**の `egui::Window`。
  タイトルバーの × と Esc で `show_auto_tag_progress` を false にでき、**ジョブは止まらない**
  (テスト `auto_tag_progress_close_and_escape_preserve_running_job` が守っている)。止めるのは「中止」ボタンだけ。
- **閉じた後に開き直す入口が無い**。`show_auto_tag_progress = true` にするのは、メニューから AI のタグ付けをもう一度
  選んだとき (対象をジョブに足すとき) と追加モデルの準備の後だけ。
  - AI 説明文と文字起こしには、ツールメニューに「AI 説明文の作成状況」(`MenuCommandId::ToolsShowCaptionProgress`) と
    「文字起こしの作成状況」(`ToolsShowTranscriptProgress`) があり、作成中のジョブが無ければ
    「作成中の AI 説明文はありません」の理由付きで無効になる (`src/ui_tools_menu.rs`)。AI のタグ付けにだけ、これが無い。
  - 窓の中に「閉じても作業は続く」ことを示す文言・ボタンは無い。× を押すと中止されると思う人がいても不思議ではない。
- 完了・失敗のときはトースト (`show_feedback_result`) で結果の件数を出し、窓は自動で閉じる。
- ジョブの poll (`poll_auto_tag_job`) は `App::ui` の中にある (`src/app.rs`、`fn ui` の冒頭の poll 群)。
  - 最小化中: Windows では vendored eframe が UI pass を続ける (`vendor/eframe/src/native/frame_output.rs`
    `PassDecision::for_viewport` の `windows && minimized`)。ジョブは進む。
  - トレイ常駐で隠れている間: vendored eframe はアプリが要求した repaint だけを **100ms 以上の間隔**で UI pass として消化する
    (`src/tray_integration.rs::hide_to_tray` の説明)。ジョブは進むが、1 件ごとに最大 100ms 待つ (§7)。
  - 終了: `stop_auto_tag_job_for_exit` でジョブを捨てる。保存済みの分は残り、もう一度流すと「既にあり」で飛ばす。

### 2.2 対象の選び方

- `App::auto_tag_targets` = `App::caption_targets` (`src/ui_dialogs/caption_job.rs`)。**AI 説明文と共通**。
  - 選択があれば選んだ項目。画像は `CaptionTarget::Image`、ZIP・PDF・変換対象の書庫は `CaptionTarget::Book` (表紙)、
    **フォルダは `CaptionTarget::Book { kind: BookKind::Folder }` (フォルダを本として扱い、表紙 1 枚だけ)**。動画などは対象外の件数。
  - 選択が無い・背景の右クリックは、今のフォルダの直下の画像と本 (サブフォルダは含めない)。
- フォルダの表紙の記録 (キーはフォルダのパス) は、一覧の「内容の区分」の絞り込みでフォルダの区分として使う
  (946 計画 §10.13「フォルダは記録があれば表紙の区分、無ければ素通し」)。
- 「AI が付けたタグを消す」(`src/ui_dialogs/auto_tag_delete.rs`) も `auto_tag_targets` を使う。フォルダを選ぶと、
  フォルダの表紙の記録だけを消す。
- 再帰の走査は mIV に既にある。サブ展開 (`src/app/subfolder_expansion.rs`) とスマートフォルダが、共通の
  `recursive_snapshot_scan::walk_snapshot_roots` (reparse point のループ防止・深さ 40 の上限・`io_sem`・`activity_gate`・中止) を使う。
  AI タグ付け・AI 説明文の対象を数える処理では、同じ walker に `activity_gate: None` を渡す (§1.990)。
  利用者が確認画面を待つ前面の処理なので、クリック後の索引用の無操作待ちを入れない。数えて確認する間は
  `folder_target_request` によるモーダルで外部の開く操作も止めるため、このゲートは不要。`io_sem` と中止は維持する。
  サブ展開の 1 フォルダ分の分類 (`scan_one_directory`) は、表示の設定 (ファイルの種類の表示、隠しファイル、同名の重複、
  動画と同名の画像、変換対象の書庫・EPUB の扱い) に従って画像・動画・ZIP・PDF を集める。

### 2.3 ほかの長い処理の見せ方 (揃える先)

| 処理 | 進み具合の見せ方 | 閉じた後 |
| --- | --- | --- |
| AI 説明文・文字起こし | モードレスの小窓 + 中止。× と Esc で閉じても続く | ツールメニューの「…の作成状況」で開き直す |
| サブ展開の走査・表示準備 | 中央のモーダル + 中止 (数えている間は他の操作を受けない) | 閉じられない (短い処理) |
| 「AI が付けたタグを消す」 | 数えてから確認のモーダル、消す間もモーダル | — |
| AI のタグ付け (今) | モードレスの小窓 + 中止。× と Esc で閉じても続く | **開き直す入口なし** |

mIV にはステータスバーやタスクバーの進捗表示は無い (`ITaskbarList` の使用なし)。新しい表示面は作らず、
AI 説明文・文字起こしと同じ「小窓 + ツールメニューの作成状況」に揃える。

### 2.4 本でないフォルダに表紙の区分が付いて隠れる (v5.11.0、2026-12-03 にコードで確認)

利用者の指摘 (2026-12-03): 「本として認識するフォルダと、そうではないフォルダがある。本ではないのに表紙があるような動きで、
年齢区分が反映されると、意図せずフォルダが隠れてしまいそう」。コードで確かめた結果:

- **作るとき、本かどうかを見ていない**。`collect_caption_targets` は選んだ `GridItem::Folder` をすべて
  `Book { kind: Folder }` にする。「画像のみのフォルダを本として扱う」の設定も、フォルダの中身も見ない。
- **表紙は一覧のサムネイルと同じ代表画像**。`resolve_book_cover` → `resolve_container` は、フォルダの代表画像の指定 (pin) と
  `folder_thumb_depth` に従って子フォルダの中まで降りて選ぶ。本でないフォルダ (たとえばサブフォルダが並ぶ親フォルダ) でも、
  奥の 1 枚の区分がそのフォルダの区分になる。
- **一覧の「内容の区分」は、本かどうかを見ずにフォルダの記録を使う**。`src/app/auto_tag_listing.rs::content_category_bucket` は、
  `GridItem::Folder` に記録があればその区分で判定し、無ければ素通し。その区分を外していると、フォルダは一覧から消える
  (フォルダツリー・アドレスバーからは入れる)。
- AI のタグの絞り込み (`facet_tag_filter_applies`) はフォルダを素通しにするので、隠れるのは「内容の区分」だけ。
  タグビュー・パネルの「AI のタグ」の行には、フォルダの表紙のタグが出る (隠れはしないが、本でないフォルダには紛らわしい)。
- **起きる条件**: 利用者がフォルダを選んで AI のタグ付けを実行し (選択なし・背景の実行ではフォルダの記録は作らない)、かつ
  「内容の区分」でどれかの区分を外したとき (既定はすべて表示)。v5.11.0 の公開は 2026-12-02 なので、記録を持つ利用者はまだ少ない。
- 位置づけ: 946 計画 §10.13 は「フォルダは記録があれば表紙の区分、無ければ素通し」と決め、記録の無いフォルダが移動できなくなる
  問題は避けたが、本でないフォルダに記録が付く場合は検討していない。**仕様の穴として v5.11.0 の不具合に当たる**と考える
  (意図せずフォルダが隠れる)。直し方は U1 の案と一体なので §6 に並べ、v5.12.0 に急いで入れるかは §6.1 に分けた。

mIV が「本」と認識するフォルダ (コードの参照):

- **製本した本**: 本棚のフォルダの直下 (`books::is_direct_book_folder`、パスだけの判定)。設定に関係なくいつも本。
- **画像だけのフォルダ**: 設定「画像のみのフォルダを本として扱う」(`auto_fullscreen_image_folders_enabled()`、既定 OFF) が ON で、
  中身が画像だけ (サブフォルダ・ZIP・PDF・有効な変換対象の書庫・動画・音声を含まない、共通の述語
  `file_type_visibility::is_image_only_book_contents`) のとき。サブ展開・一覧のページ数・開くときの判定が同じ述語を使う。
- 本として開いたフォルダの中 (`BookScope::ImageFolder` / `CompiledFolder`) でも、今は区分と AI のタグの絞り込みを当てる
  (`auto_tag_listing_available` が外すのは ZIP・PDF などの中だけ)。

## 3. 設計

### 3.1 裏での作業と進捗窓 (要望 1)

ジョブは既に裏で動いているので、足りないのは「閉じても続くと分かること」と「開き直す入口」だけ。持ち主・状態は増やさない。

1. **ツールメニューに「AI のタグ付けの作成状況」を足す** (`MenuCommandId::ToolsShowAutoTagProgress`、キー割り当てなし)。
   AI 説明文の `ToolsShowCaptionProgress` と同じ形: 押すと `show_auto_tag_progress = true`。
   `AutoTagActivity` が `Running` / `Stopping` のときだけ有効、それ以外は「作成中の AI のタグはありません」の理由付きで無効。
   並びは「AI でタグを付ける」の直後。メニューの表示・非表示・順序の編集の対象 (既存のコマンドと同じ扱い)。
   keymap の文書 (`docs/keymap-spec.md`、`docs/keymap.ini.default` の説明行) に「メニューだけの操作」として足す。
2. **進捗窓に 1 行の案内と「閉じる」ボタンを足す**: 「閉じても作業は続きます。ツールメニューの『AI のタグ付けの作成状況』で開き直せます。」
   ボタンは「閉じる」と「中止」を並べる (「閉じる」= × と同じ。中止しない)。× と Esc の今の挙動は変えない。
   1093×614 と小さい窓でも両方のボタンが見えること (既存のテスト `auto_tag_progress_small_window_stop_button_visible` を広げる)。
3. 完了・失敗の通知は今のまま (トースト)。窓を閉じていても結果はトーストで出る。
4. 残り時間の目安を進捗窓に出す (§3.7、U5)。
5. AI 説明文の進捗窓にも、2. の案内と「閉じる」を同じ文言で入れる (利用者 2026-12-03「動作を揃えたい」。AI 説明文の再帰まで入れるかは U4 だが、窓の揃えは U4 に依らず行う)。

採らなかった案:
- タスクバーのボタンに進み具合を出す (`ITaskbarList3`): ほかのツールに近いが、mIV に前例の無いネイティブの表示面で、
  トレイ常駐・複数ウィンドウとの組み合わせを新しく扱うことになる。要望は「閉じられること」なので今回は入れない。
- 上部のバーなどに常時の進捗の印を出す: 新しい表示面と配色・スナップショットの更新が要る。AI 説明文と揃わなくなる。
- 終了時に「作成中です。終了しますか」と聞く: 今は聞かずに捨て、流し直せば続きから (既にある分は飛ばす)。
  要望に無く、終了の経路 (トレイ・Remote・更新) との組み合わせが増えるので入れない。

### 3.2 フォルダの扱い (要望 2・3、利用者の考え方)

利用者の考え方 (2026-12-03): **本と認識できるフォルダは表紙だけ (中へは再帰しない)、本と認識できないフォルダは再帰する**。
本の判定は設定で切り替わるので、§6 の U1 で決定した案 1 に従う。

#### 対象の決め方

- **AI のタグ付けと AI 説明文の作成**に同じフォルダの展開段を足す (U4、§3.6)。
  `collect_caption_targets` / `caption_targets` / `auto_tag_targets` は変えない。消す側は §3.3 (U2 の回答「中まで消す」)。
- 作成の入口 (`request_auto_tags_from_ui`) で、`auto_tag_targets(background)` の結果に `Book { kind: Folder }` が
  1 つ以上あり、**選択からの要求 (background = false かつ選択あり)** のときだけ、フォルダを調べる流れに入る。
  - 選択が無い・背景の右クリック (今のフォルダの直下) は今のまま。フォルダは含めず、確認も出さない。
  - フォルダを含まない選択は今のまま。確認を出さない。
- フォルダごとに、**数えるときの設定**で本かどうかを決める (選んだフォルダも、中のサブフォルダも同じ規則。U3 の回答「先程の通り」)。
  - **本** (製本した本、または設定が ON で画像だけのフォルダ): `Book { kind: Folder }` を 1 件 (表紙だけ)。中へは降りない。
  - **本でない**: そのフォルダの表紙の記録は作らない。中の画像・ZIP・PDF を集め、サブフォルダにも同じ規則を当てて降りる
    (深さの上限は共通の walker の 40)。
  - 判定は数える worker が、走査で読んだその場の中身から共通の述語で行う (判定のための読み込みを足さない)。
    一覧の表示中に見えていた本の印とは独立 (一覧はページ数を詳細表示の列でしか数えていない)。
- 中から集める対象:
  - 画像 → `CaptionTarget::Image`。
  - ZIP・PDF・EPUB (EPUB の扱いの設定に従う) → `CaptionTarget::Book` (表紙だけ。中のページは開かない。今の選択と同じ)。
  - 変換対象の書庫 (RAR・7z・LZH) は、サブ展開と同じく集めない (サブ展開の分類は ZIP・PDF だけを項目にする)。
    直接選べば今までどおり対象になる。差は、変換済みの書庫と、変換せずに直接読める RAR の表紙 (表紙の解決は直接読める RAR を
    使う。`app.rs` の直接読みの判定、`book_cover.rs`) が、フォルダから集めたときは対象にならないこと (独立レビュー 1 回目 P3)。
  - 動画・音声は集めない (対象外の件数にも数えない。確認画面に「動画・音声は対象外」と書く)。
  - どれを集めるかは**サブ展開と同じ規則**: ファイルの種類の表示、隠しファイル、同名の重複、動画と同名の画像、
    同名のフォルダと本、EPUB の設定に従う。サブ展開の走査時の絞り込み (種類・サイズ・日付) は使わない。
  - 走査は `walk_snapshot_roots` とサブ展開の 1 フォルダ分の分類を共有する (別の走査規則を作らない)。実装では、サブ展開の
    分類を「設定から作る選択肢 + 結果の項目の列 + そのフォルダが画像だけの本か」を返す関数として切り出し、
    サブ展開と AI のタグ付けの両方から呼ぶ。AI のタグ付けは、本と判定したフォルダの下へ降りない (walker に子を返さない)。
    サブ展開の挙動は変えない (切り出しの前後でサブ展開のテストが通ること)。
- 直接選んだ画像・本と、フォルダから集めた対象は、項目のキー (`item_key_for_path`) で重複を除いて 1 つの `AutoTagTargets` にする
  (入れ子のフォルダを両方選んでも、walker の訪問済みの記録と重複除去で 1 回ずつ)。

#### 一覧の「内容の区分」でのフォルダの扱い (案 1、利用者決定)

- **この節の最初の 3 項目は v5.12.0 に先に入れる** (§1.978a、ブランチ `claude/autotag-folder-filter-978a`、`content_category_bucket` だけ)。
  本棚の場所の解決 (既知フォルダの問い合わせ) は 1 回の判定の走査で多くて 1 回にする。v5.13.0 では 4 項目めの「本の中では当てない」を足す。

- フォルダの記録を区分に使うのは、**今の設定でそのフォルダが本になり得るとき**だけにする:
  製本した本 (パスの判定) なら使う。それ以外のフォルダは、設定「画像のみのフォルダを本として扱う」が ON のときだけ使い、
  OFF なら記録があっても素通し。一覧でフォルダの中身を読む処理は足さない (設定とパスだけで決める)。
- 記録は消さない。設定を ON に戻せば、また使われる。
- 残る穴 (割り切り): 設定が ON の間に、本でないフォルダの記録が使われる場合 = v5.11.0 で本でないフォルダに付けた記録と、
  付けた後にサブフォルダなどが増えて本でなくなったフォルダ。どちらもまれで、気になるときは「AI が付けたタグを消す」で消せる。
- 本として開いたフォルダの中 (`BookScope::ImageFolder` / `CompiledFolder`) では、ZIP・PDF の中と同じく区分と AI のタグの
  絞り込みを当てない (`auto_tag_listing_available` の条件に足す)。本は表紙だけに付けるので、中のページはいつも未判定になり、
  「未判定」を外すとページが全部消えるため。v5.11.0 では当てているので、リリース済みの挙動が変わる (本の中のページに手で選んで付けた
  AI のタグ・区分では絞れなくなる)。U1 の回答 (案 1) は、この変更を含む案として示したうえでの選択。v5.12.0 には入れない
  (v5.12.0 は作る側が変わらず、本は今も中のページを付けられるので、この変更の理由がまだ無い)。

#### 流れ (モーダル 1 つ)

1. 入口で対象を集め、フォルダがあれば `folder_target_request` を作り、数える worker を起動する。UI スレッドでは走査しない。
2. **数えている間**: 中央のモーダル「フォルダの中を数えています」。数えた画像・本の件数、走査したフォルダの数、今のフォルダ名
   (1 行で省略)、「中止」。サブ展開の走査中のモーダルと同じ形。
3. **数え終わったら同じモーダルで確認**:
   - 「画像 N 枚、本 M 冊 (表紙だけ) に AI でタグを付けます。」本の内訳として「本と判定したフォルダ F 個」を添える
     (直接選んだ画像・本も合計に含める。0 の部分は書かない)。
   - 「既にタグがある画像は飛ばします。動画・音声は対象外です。」
   - 本の判定が設定で変わることの 1 行: 「画像だけのフォルダは、設定『画像のみのフォルダを本として扱う』が ON なら本 (表紙だけ)、
     OFF なら中の画像に付けます。」(今の設定値を明記する)
   - 「作業は裏で進みます。進捗の窓は閉じても続き、ツールメニューの『AI のタグ付けの作成状況』で開き直せます。」
   - 作成中のジョブがあれば「作成中の作業の後ろに足します。」
   - 読めなかったフォルダがあれば「読めなかったフォルダ R 個は数えていません。」
   - ボタン: 「タグを付ける」「キャンセル」。Esc はキャンセル。**Enter では始めない**
     (重い処理の確定を Enter に割り当てない。「AI が付けたタグを消す」の確認と同じ)。
   - 対象が 0 件なら「タグを付ける画像がありません」と、押せない「タグを付ける」と「閉じる」。
     「閉じる」は、数えている間の「キャンセル」と同じ場所に出す (§1.1277)。
4. 「タグを付ける」で `request_auto_tags(targets)` を呼ぶ。以降は今の流れのまま (モデルが無ければ追加モデルの準備、
   作成中なら後ろに足す、進捗の小窓を開く)。モーダルを閉じる。
   今の `request_auto_tags` の判定 (取り込み中・Remote・`Stopping`・`Removing` の拒否) はそのまま使い、拒否されたら理由をトーストで出す。

#### 状態の持ち主

- App に `folder_target_request: Option<Box<FolderTargetRequest>>` を 1 つ足す (App の大きさの検査のため Box)。AI のタグ付けと
  AI 説明文で共有する (U4、§3.6)。モーダルなので同時に 1 つだけ。
  ```text
  struct FolderTargetRequest { purpose: FolderTargetPurpose /* AutoTag | Caption */, state: FolderTargetState }
  enum FolderTargetState {
      Counting { direct: CaptionTargets, roots: Vec<PathBuf>, cancel: Arc<AtomicBool>,
                 rx: Receiver<FolderCountEvent>, progress: FolderCountProgress },
      Confirm  { targets: CaptionTargets, summary: FolderCountSummary },
  }
  ```
  `direct` は直接選んだ画像・本 (選んだフォルダの `Book { kind: Folder }` は外し、本かどうかは worker が決める)。
  数え終わったら worker の結果と合わせて `Confirm` の `targets` にする。bool や pending の組み合わせで表さない。
- `AutoTagActivity` には状態を足さない (数えている間もジョブは別に走っていてよく、数えることはジョブの状態ではない)。
- モーダルは `App::common_modal_dialog_open` の helper に登録する (「現在表示されるか」を返す)。開いている間は他の操作
  (フォルダの移動・選択・メニュー・環境設定・別の AI の操作・取り込み) を受け付けないので、数えている途中の選択の変化・移動・
  設定の変更・二重の要求・取り込みとの組み合わせは起きない (CLAUDE.md「設計の簡素化」: 長い処理はモーダルにして割り込みを消す)。
  本の判定に使う設定は、worker を起動するときに写して渡す (数えている間に設定は変えられない)。
- 中止・キャンセル・終了: cancel を立てて `folder_target_request = None`。worker は cancel を見て終わる。結果が後から届いても
  受け手がいないので捨てられる (受信側を落とせば worker の送信は失敗して終わる)。終了の処理 (`stop_auto_tag_job_for_exit` の隣) でも
  同じく落とす。UI スレッドは join しない。
- Remote が手元の操作を取ったとき: モーダルはそのまま残し、「タグを付ける」で `request_auto_tags` が今の理由で断る。
  数える処理そのものは読むだけなので止めない (組み合わせを足さない)。

#### UI スレッドと計測

- 走査・分類・`metadata` はすべて worker。結果の項目の列は worker で `AutoTagTargets` に変えて渡す
  (UI スレッドでは重複除去の結合だけ)。数十万件の列の結合が 1 フレームで重くないかを `perf::event` で測る
  (`auto_tag`, `folder_count_*`)。重ければ結合も worker で行う。
- 進み具合の送信は一定間隔 (サブ展開と同じ `PROGRESS_INTERVAL`)。repaint は worker が要求する。
- `docs/ui-responsiveness.md` §4 のチェックリストを通す。

### 3.3 「AI が付けたタグを消す」でフォルダを選んだとき (U2 の回答: 中まで消す)

- 選んだフォルダについて、**フォルダ自身の記録と、フォルダのパスの下にある記録をすべて**消す。本かどうかで分けない
  (作った時点の設定と今の設定が違っても、消し残しを作らない)。
- ファイルを走査しない。`tags.db` の `auto_tag_items` / `auto_tag_hidden` を項目のキーの前方一致 (フォルダのキー + 区切り) で数え、
  消す。既に無いファイルの記録も消える。前方一致は LIKE のワイルドカード (`%`・`_`) をエスケープするか、範囲の比較で書く。
  §1.1028 で語は `auto_tag_items.terms` に一緒に保存するため、旧 `auto_item_tags` の走査は不要。
  共有の語の一覧 `auto_tag_terms` は消去せず残す ([保存形式の設計](ai-tag-store-1028-plan.md))。
- 今の確認画面 (消す件数を数えてから確認、消す間はモーダル) はそのまま使い、件数にフォルダの下の分を含める。
  今の構造を変えない: 件数の集計は今と同じ専用の読み取りスレッド (`auto_tag_delete.rs` の集計) で、消す処理だけが今と同じく
  `tag_write_worker` の FIFO に入る (`tag_ops.rs`) (独立レビュー 1 回目 P3)。
- **前方一致は、集計のスレッドで実際のキーの集合に展開してから、今の経路へ渡す** (独立レビュー 2 回目 P2)。今の件数は入力のキーごとに
  `SELECT EXISTS` で 1 件と数え (`tags_db.rs` の集計)、変更の世代と `changed_keys` も入力のキーだけを対象にする (同、削除)。SQL の条件だけを
  前方一致に広げると、子 100 件を消しても「1 件」と数え、消した子の表示のキャッシュが失効しない。
  - 集計のスレッドで、選んだ項目のキー + 各フォルダのキーの前方一致に当たる `auto_tag_items` / `auto_tag_hidden`
    の実キーを読み、重複を除いた 1 つの集合にする。以降の件数・確認・FIFO の削除・変更の通知は、今と同じく
    この集合を入力のキーとして扱う (今の関数を変えずに使う)。
  - AI 説明文も同じ (`ai_caption.db` の実キーへ展開してから今の集計・削除へ)。
  - 件数が多い (数十万) ときも、キーの列は集計のスレッドで作り、UI スレッドは受け取って確認画面に件数を出すだけ。
- 外した語 (利用者が外した AI のタグ) は今の「消す」と同じ扱い (今の範囲の消去が外した語をどう扱うかに合わせ、変えない)。
- 背景 (選択なし) の消去は今のまま (今のフォルダの直下だけ)。

### 3.4 まれな失敗の扱い (CLAUDE.md の既定)

- 走査でフォルダが読めない (アクセス拒否・消えた): 数えずに続け、件数を確認画面に出す。再試行しない。
- worker が起動できない・途中で切れた: ログ + トースト「フォルダの中を数えられませんでした」で終える。やり直しは利用者がもう一度選ぶ。
- 数えた後にファイルが消えた・変わった: 今のジョブの「ファイルなし」「変更により破棄」の件数に入る (今のまま)。

### 3.5 状態を減らす検討の記録 (CLAUDE.md「設計の簡素化」)

- **数えて確認する間はモーダル** (採用): 数えている間に選択・フォルダ・設定・取り込み・別の要求が変わる組み合わせを作らない。
  数えた結果をそのまま対象にするので、数え直し・差分の取り直しも要らない。
- **本の判定は数えるときの 1 回だけ** (採用): 付けた後に設定を変えても、記録を作り直したり消したりしない。一覧は今の設定で
  記録を使うかだけを決める (案 1)。設定の変更に追従する処理 (記録の付け替え・一覧の読み直し) を作らない。
  設定の変更で表示中の一覧がどう変わるかは、設定の OK で一覧を作り直す今の経路に任せる。
- **数えた結果を対象の列として持つ** (採用): 件数だけ数えて、始めてからもう一度走査する形にしない (2 回の走査の間の変化を扱わない)。
  22 万件のパスは数十 MB で、今のジョブもキューに同じ列を持つ。
- **フォルダを含むときはいつも確認** (採用): 件数のしきい値で確認の有無を分けない (分岐と設定を作らない。要望もいつも確認)。
- **深さは固定 (共通の上限 40)** (採用): サブ展開のような深さの選択を足さない (要望に無い。設定の保存が増える)。
- **既に付いている件数は数えない** (採用): 確認画面で「未処理 X 件」を出すには、署名・回転・モデルの版の照合を数える段でも行う必要があり、
  ジョブの飛ばす判定と 2 か所になる。合計だけを出し、「既にあるものは飛ばす」と書く。
- **共通の対象の選び方 (`caption_targets`) は変えない** (採用): 変えると 2 つの作成と 2 つの消すが一度に変わる。フォルダを広げる段を作成の入口に、
  前方一致を消す入口に足す。AI 説明文へ広げる場合 (U4) も同じ段と同じモーダルを共有する。
- **消す側は本かどうかで分けない** (採用、U2): 前方一致で全部消すほうが、作った時点の判定を覚えておく必要が無い。
- **進捗窓は今の持ち主のまま、入口を足すだけ** (採用): 新しい表示面・状態を作らず、AI 説明文・文字起こしと同じ「作成状況」のメニューにする。

### 3.6 AI 説明文も揃える (U4 の回答「揃える」、2026-12-03)

利用者 (2026-12-03): 「ユーザからすると AI 説明文も AI タグも同じような機能なので、動作を揃えたい」。AI 説明文にも §3.2 のフォルダの扱い
(本は表紙だけ、本でないフォルダは再帰) と §3.3 の消し方を入れ、AI のタグ付けと同じ挙動にする (U4 回答済み)。

#### AI 説明文の今の作り (コードの参照)

- 作成: `request_create_ai_captions` → `caption_targets` (AI のタグ付けと同じ関数) → `request_vlm_caption_setup_targets`
  (VLM の準備が対象を持つ) → `start_caption_job`。持ち主は `caption_job: Option<CaptionJob>` (`Running` / `Stopping`)。実行中に選んだ分は後ろに足す。
- 消す: `request_delete_ai_captions` (`src/ui_dialogs/caption_delete.rs`) も `caption_targets` を使い、キーの列で数えて確認し、消した後に
  `notify_derived_text_changed` (検索の索引の反映は世代の番号で行い、件数に依らない)。
- **フォルダの説明文は Ctrl+G で使われている**: local-vlm-caption-plan §6.7 (U16・U17) で「フォルダは利用者が選んだときだけ本として扱い、
  普通のフォルダを選んでも表紙の説明文になる」と決め、説明文のあるフォルダは本として Ctrl+G の索引に載る
  (`search_walker::caption_book_candidate`、`IndexKind::Folder`)。説明文で題名や内容を探すと、フォルダが本として見つかる。
  AI のタグ付けの「内容の区分」に当たる、フォルダの記録の使い道がこれ。
- 速さ: 1 枚約 1.6 秒 (local-vlm-caption-plan §18 の V0、RTX 4090 の中央値)。VLM の条件は Vulkan 8GB 以上。

#### 揃えたときの形

- **作成**: §3.2 と同じ流れ (選択にフォルダがあれば、モーダルで数えて確認 → 本は表紙だけ・本でないフォルダは再帰)。
  数える処理・モーダル・状態の持ち主は AI のタグ付けと**共有する**: §3.2 の
  `folder_target_request: Option<Box<FolderTargetRequest>>` の `purpose: AutoTag | Caption` で分ける。モーダルなので同時に 1 つだけ。
  確認の「始める」で、AI のタグ付けは `request_auto_tags`、AI 説明文は新しい `request_create_ai_captions_for_targets(ctx, targets)`
  へ渡す (独立レビュー 1 回目 P2)。
  - この関数は、今の入口 (`request_create_ai_captions`) の受付判定のうち対象の計算以外をすべて行う: Remote が手元の操作を
    持っていない、AI 説明文の削除中でない、ジョブが `Stopping` でない。拒否なら理由をトーストで出し、何も始めない。
    `request_create_ai_captions` は対象を計算してこの関数を呼ぶ形にし、受付判定を 1 か所にする (2 つの入口で判定を書き分けない)。
  - 受け付けたら今と同じく、作成中なら後ろに足し、無ければ `request_vlm_caption_setup_targets` へ渡す。
  - **モデルの準備が終わって始めるとき** (`start_caption_job`) にも、Remote が手元の操作を持っていないことを確かめる。持っていれば
    始めずに捨て、理由をトーストで出す (AI のタグ付けの `auto_tag_model_ready_with` と同じ。今の AI 説明文には無い確認で、
    数えている間に限らず、VLM の取得中に Remote が来た場合にも効く)。新しい待ちの状態は作らない。
- **消す**: §3.3 と同じく、フォルダ自身とその下の説明文を `ai_caption.db` のキーの前方一致で数えて消す。消した後の
  `notify_derived_text_changed` は今のまま (1 回)。
- **進捗窓**: §3.1 の案内の 1 行と「閉じる」ボタンを、AI 説明文の窓にも同じ文言で入れる (「作成状況」のメニューは AI 説明文には既にある)。
- **共通の関数は変えない**: `collect_caption_targets` / `caption_targets` は、選択なし (今のフォルダの直下) の収集と、
  フォルダを `Book { kind: Folder }` として拾う段のまま。フォルダを広げる段を両方の作成の入口に、前方一致の消し方を両方の消す入口に足す。
  これで 4 つの入口 (2 つの作成・2 つの消す) が同じ規則になり、選択なしの挙動は 4 つとも変わらない。
- **検索の索引は変えない**: 本でないフォルダに v5 系で付けた説明文は、そのまま Ctrl+G に本として載り続ける (古い記録を索引から外すには、
  索引の判定にフォルダの中身と設定を持ち込む必要があり、設定を変えたときの索引の作り直しまで広がるため)。
  要らなければ「AI 説明文を消す」で消せる (前方一致で中まで消える)。

#### AI 説明文で変わる点・失われる点 (リリース済み)

- 本でない普通のフォルダを選んで「AI 説明文を作る」と、今はフォルダの表紙 1 枚の説明文ができ (数秒)、Ctrl+G でそのフォルダが本として見つかる。
  揃えると、中の画像すべての説明文を作る (1 枚約 1.6 秒なので、件数によっては数日) ことになり、フォルダの説明文はできない
  → **普通のフォルダを Ctrl+G で表紙の説明文から探すことは、新しく作る分ではできなくなる**。本と認識されるフォルダ
  (製本した本、設定が ON の画像だけのフォルダ) は今までどおり表紙の説明文ができ、Ctrl+G に載る。
- 中の画像の説明文は、画像として Ctrl+G に載る (今と同じ仕組み)。

#### 費用 (AI のタグ付けだけの場合に足す分)

| 項目 | 内容 | 大きさ |
| --- | --- | --- |
| 実装: 共有のモーダル | 持ち主に `purpose` を足し、確認の文言と渡し先を 2 通りにする。数える worker・本の判定・対象の列は共有 | 小 |
| 実装: AI 説明文の作成の入口 | フォルダを含む選択で共有のモーダルへ。VLM の準備・追加の経路は今のまま | 小 |
| 実装: AI 説明文の消す | `ai_caption.db` の前方一致の数え方と消し方 (AI のタグ付けの `tags.db` と別の DB なので 2 つ書く) | 中 |
| 実装: AI 説明文の進捗窓 | 案内の 1 行と「閉じる」 | 小 |
| テスト | AI 説明文の入口・確認・追加・消す (前方一致・隣の名前・`%`/`_`)・索引の反映の世代が 1 回進むこと、小さい窓のボタン、スナップショット | 中 (AI のタグ付けの分のおおむね 6 割増し) |
| 共通の関数を変える影響 | 変えない (広げる段を入口に足す) ので、選択なしの収集は 4 つの入口とも不変。既存の `caption_targets` のテストもそのまま | 小 |
| 文書 | マニュアルの AI 説明文の節、local-vlm-caption-plan §6.7 (U16・U17 の「普通のフォルダも表紙」の改定)、Ctrl+G の説明に「普通のフォルダは中の画像として載る」 | 小 |
| リリース済みの挙動 | 上の「失われる点」。利用者の判断が要る | — |

合計の見込み: AI のタグ付けだけの実装に対し、実装・テストとも 1.5 倍前後。段は分けず 1 回で出せる大きさ。

### 3.7 目安の時間 (残り時間) を出すか

1 件あたりの時間は機種で大きく変わる (VLM は GPU と VRAM、AI のタグ付けは推論より画像の読み込みが効くことがある) うえ、
「既にあり」で飛ばす件は速い。§1.979 (1 件ごとにフレームを待つ件) を直すと速さも変わる。

| 案 | 内容 | 費用・問題 |
| --- | --- | --- |
| E0 | 出さない。確認画面は件数だけ | なし。件数が多いときにどれだけかかるか分からない |
| E1 | 確認画面に、種類ごとの決まった 1 件の時間 (例: 説明文 1.6 秒) × 件数で目安を出す | 小。ただし 4090 の値で、ほかの機種では大きく外れる。飛ばす件も数えるので長めに出る |
| **E2 (推奨)** | 確認画面には数値を出さず、「1 件に数秒かかることがあり、件数が多いと数時間〜数日かかります」の 1 行だけ (AI 説明文のとき)。**進捗窓に、そのジョブの実測から「残り約 N 時間」を出す** (始めてからの経過時間 ÷ 終わった件数 × 残りの件数。10 件終わるまでは出さない) | 小。実測なので機種に依らない。保存する状態は無い (ジョブの開始時刻だけ) |
| E3 | E2 に加え、前回のジョブの 1 件の時間を設定に保存し、確認画面に数値を出す | 中。保存する値が増え、モデル・GPU・設定の変更で古くなる。設定の転送の対象かも決める必要がある |

**E2 に決定** (U5)。確認画面で正確な数値を出すには、その機種で測った値が要る。保存せずに済む進捗窓の実測のほうが正確で、状態も増えない。
AI のタグ付けと AI 説明文の両方の進捗窓に入れる。

## 4. 実装の段

1 段で出す (小さいので分けない)。

(一覧の「内容の区分」のフォルダの扱いは v5.12.0 の §1.978a で入れる。ここでは前提とする。)

1. サブ展開の 1 フォルダ分の分類の切り出し (挙動不変) と、数える worker (本の判定を含む。AI のタグ付けと AI 説明文で共有)。
2. `FolderTargetRequest` とモーダル (数える・確認、`purpose` で文言と渡し先を分ける)、2 つの作成の入口の分岐。
3. 本として開いたフォルダの中の絞り込みの外し方 (`auto_tag_listing_available` に `ImageFolder` / `CompiledFolder` を足す)。
4. 消す側の前方一致: 「AI が付けたタグを消す」(`tags.db`) と「AI 説明文を消す」(`ai_caption.db`) (U2・U4)。
5. ツールメニューの「AI のタグ付けの作成状況」、両方の進捗窓の案内と「閉じる」、残り時間の目安 (E2)。
6. 文書: マニュアル (`htdocs/mimageviewer/manual/tags.html` の AI のタグの節、AI 説明文の節、`grid.html` の内容の区分の節、`search.html` の Ctrl+G と説明文のある本、メニューの一覧があればそこも)、
   `docs/local-vlm-caption-plan.md` §6.7 (U16・U17 の「普通のフォルダも表紙」の改定)、
   `docs/keymap-spec.md`、`docs/keymap.ini.default`、`docs/auto-tagging-946-plan.md` §4.2・§10.13 からこの文書へのリンク、バックログの状態。
   通信・保存は増えないので privacy・製品ページの「安心して使えます」は変わらない (確かめる)。

## 5. テスト

- 対象の決め方 (一時フォルダに実ファイルを作って走査): フォルダを含む選択 / 含まない選択 / 選択なし (背景) / 入れ子のフォルダ /
  直接選んだ画像とフォルダの中の同じ画像の重複 / 動画・音声を集めない / ZIP・PDF は `Book` / 隠しファイル・種類の表示の設定に従う。
  本の判定: 製本した本は設定に関係なく表紙だけ / 画像だけのフォルダは設定 ON で表紙だけ・OFF で中の画像 / 画像とサブフォルダが混ざる
  フォルダは再帰し、そのフォルダの記録は作らない / 本の下へは降りない / 選んだフォルダ自身が本のとき・本でないとき。
- サブ展開の既存のテストが切り出しの後も通ること。
- 一覧の「内容の区分」: 設定 OFF で本でないフォルダの記録は素通し / 製本した本の記録は使う / 設定 ON なら使う /
  記録の無いフォルダは今のまま素通し / 本として開いたフォルダの中では区分・AI のタグの絞り込みを当てない。
- 消す: 前方一致で下の記録が消える / 隣の名前のフォルダ (`a` と `ab`) を巻き込まない / `%`・`_` を含むフォルダ名 / 件数が実際の子の数になる
  (フォルダ自身に記録が無く子だけにある場合を含む) / 選んだ項目とフォルダの下が重なっても 1 回ずつ / 消した子の表示のキャッシュが失効する
  (変更の通知に子のキーが入る)。AI のタグと AI 説明文の両方。
- Remote: 数えている間・確認中に Remote が手元の操作を取ってから「始める」→ AI のタグ付け・AI 説明文の両方で拒否 (トースト、ジョブも準備も
  始まらない)、作成中のジョブがあるときも追加しない。AI 説明文で VLM の準備中に Remote が取ってから準備が終わる → 始めない。
- 状態遷移: 数える → 確認 → 始める (`request_auto_tags` / `request_create_ai_captions_for_targets` に渡る対象を照合) / 数える途中の中止 / 確認のキャンセル /
  Esc はキャンセル・Enter では始めない / 0 件 / 作成中のジョブへの追加 / `Stopping` 中は理由をトースト / 終了で worker を待たない /
  中止の後に届いた結果を捨てる。
- モーダルの登録: 開いている間 `common_modal_dialog_open` が true、他のメニュー・取り込みが開かない。
- 1093×614 と小さい窓で確認のボタンが全部見えること。進捗窓の「閉じる」「中止」も見えること。
- ツールメニュー: 「AI のタグ付けの作成状況」が作成中だけ有効、押すと窓が開きジョブは続く (AI 説明文のテストと同じ形)。
  メニューのコマンドの一覧のテスト (`keymap.rs` の Tools の並び、`search_nav_entry_inventory_tests.rs`) を更新。
- UI スナップショット: 確認のモーダル (明・暗) と進捗窓 (案内つき) を足す。

## 6. 利用者に決めてもらう点

**すべて回答済み (2026-12-03、統括経由)**:
- U1 「案 1 設定で切替 (推奨)」。
- U2 「中まで消す (推奨)」→ §3.3。
- U3 「先程の通り」→ U1 の考え方に従う (本と認識するサブフォルダは表紙だけ、本でないサブフォルダは再帰)。
- U4 「揃える」→ AI 説明文も同じ動き (§3.6)。普通のフォルダを選んだときの表紙 1 枚の説明文が作られなくなることは、質問の中で利用者に説明済み。
- U5 「進捗窓に実測 (推奨)」= E2 (§3.7)。
- §6.1 「v5.12.0 に先に入れる」→ 一覧の判定だけを §1.978a で先に入れる。

以下は判断の材料として残す。
- 旧 U1 (表紙だけの操作を残すか) は、利用者の考え方「本は表紙だけ、本でないフォルダは再帰」に置き換えた。

### U1 本と認識できるフォルダの扱い (本の判定が設定で切り替わる点)

どの案も、作るとき (§3.2) は同じ: **数えるときの設定で、本 (製本した本、または設定が ON で画像だけのフォルダ) は表紙だけ、
本でないフォルダは再帰して記録を作らない**。違いは、作った後に設定が変わったときと、v5.11.0 で付いた記録を、一覧の「内容の区分」で
どう扱うか。どの案も記録は消さない。

| 案 | 一覧の「内容の区分」でのフォルダの記録 | 残る穴・失われるもの | 費用 |
| --- | --- | --- | --- |
| **1 (推奨)** | 製本した本は使う。それ以外のフォルダは、設定「画像のみのフォルダを本として扱う」が ON のときだけ使い、OFF なら素通し | 設定 ON の間は、本でないフォルダに付いた記録 (v5.11.0 で付けたもの、付けた後に本でなくなったもの) も使われる。まれなので割り切り (消す操作で消せる) | 小 (一覧の判定に設定とパスの条件を 1 つ足す。中身は読まない) |
| 2 | 記録に「付けたときに本と判定した種類」(製本した本 / 画像だけのフォルダ) を持つ。製本した本の記録は使い、画像だけのフォルダの記録は設定 ON のときだけ使う。種類の無い記録 (v5.11.0 で付けたもの) は使わない | 付けた後に本でなくなったフォルダだけ (まれ)。v5.11.0 で本のフォルダに付けた記録も、付け直すまで使われない | 中 (リリース済みの表 `auto_tag_items` に列を足す移行、一覧の読み込みで列を読む、メタ情報の書き出しの扱いを決める) |
| 3 | フォルダの記録は区分の絞り込みに使わない (フォルダはいつも素通し)。記録はパネル・タグビューの表示だけ | 穴は無い。ただし本のフォルダ (製本した本・画像だけの本) を区分で隠すことができなくなる (v5.11.0 ではできる。ZIP・PDF は今までどおり隠せる) | 最小 (一覧の判定でフォルダを素通しにするだけ) |

推奨は案 1。設定 OFF (既定) の利用者には穴が無く、製本した本・画像だけの本は区分で隠せるまま。穴は設定 ON の利用者の、
v5.11.0 (12-02 公開) で本でないフォルダに付けた記録だけで、まだ少ない。

**どの案にも含める変更 (確かめてほしい)**: 本として開いたフォルダの中 (製本した本・画像だけの本) では、ZIP・PDF の中と同じく
区分と AI のタグの絞り込みを当てない。本は表紙だけに付けるので中のページは未判定のままになり、「未判定」を外すとページが
全部消えるため。v5.11.0 では当てているので、本の中のページに手で選んで付けたタグで絞ることはできなくなる。

設定を変えたときの動き (案 1 の場合):
- OFF → ON: 画像だけのフォルダは、OFF のときに中の画像に付けたので、フォルダの記録は無い → 一覧では素通し。区分で隠したいなら
  もう一度流す (本として表紙だけに付く)。
- ON → OFF: 画像だけのフォルダの記録は一覧で使われなくなる (素通し)。中の画像は表紙だけだったので未判定 → 中の画像に付けたいなら
  もう一度流す (再帰して付く)。記録は消えないので、ON に戻せばまた使われる。

### U4 AI 説明文にも同じ扱いを入れるか (2026-12-03「検討したい」)

案と費用は §3.6。
- **入れる**: 作成 (フォルダは本なら表紙だけ・本でなければ再帰) と消す (前方一致) を AI のタグ付けと同じにする。数える処理とモーダルは共有。
  実装・テストは AI のタグ付けだけの場合の 1.5 倍前後。**リリース済みの挙動が変わる**: 普通のフォルダを選んで説明文を作ると、今は表紙 1 枚の
  説明文ができて Ctrl+G でフォルダが本として見つかるが、揃えると中の画像すべての説明文を作り (1 枚約 1.6 秒、件数次第で数日)、
  フォルダの説明文はできない。既に作ったフォルダの説明文は Ctrl+G に残る。
- **入れない**: AI 説明文の作成・消すは今のまま。AI 説明文とタグ付けで、フォルダを選んだときの動きが違う。
- どちらでも、進捗窓の案内と「閉じる」は両方の窓に入れる (§3.1)。

### U5 目安の時間をどこに出すか

案は §3.7。推奨は E2 (確認画面は数値なしで AI 説明文のときだけ注意の 1 行、進捗窓にそのジョブの実測から残り時間の目安)。

### 6.1 v5.12.0 に急いで入れるか (統括の判断)

§2.4 の「本でないフォルダが区分で隠れる」は、作る側を直さなくても、一覧の判定だけで止められる。U1 の案ごとに、v5.12.0 へ
先に入れられる最小の変更:
- 案 1 なら: `content_category_bucket` で、製本した本でなく設定が OFF のフォルダを素通しにする (数行 + テスト)。
- 案 3 なら: フォルダをいつも素通しにする (1 行 + テスト)。
- 案 2 は表の移行を伴うので v5.13.0 以降。v5.12.0 に入れるなら案 1 か 3 の一覧の部分だけ。
起きる条件 (フォルダを選んで実行し、かつ区分を外す) と、公開が 12-02 であることから、v5.13.0 にまとめても影響は小さい見込み。

## 7. 気づいた点 (この項目の範囲外、報告のみ)

- **1 件ごとに UI のフレームを 1 回待つ**: App が 1 件の完了を受けてから次の 1 件を送る作り (`AutoTagJob::item_done` → `advance`) で、
  完了の受け取りはフレームの poll。推論が終わってから次の 1 件が送られるまで、表示中は 1 フレーム (60Hz で約 16ms)、
  **トレイ常駐で隠れている間は最大 100ms** の待ちが毎回入る。推論が 1 件数十 ms なので、隠れている間は大きく遅くなる見込み
  (未計測)。また「既にあり」で飛ばす件も 1 件 1 フレームなので、22 万件を流し直すと飛ばすだけで表示中でも数十分かかる計算になる (未計測)。
  裏で動かす使い方 (トレイに入れて放っておく) と相性が悪い。**§1.979 として起票済み (master 049710afa)**。この項目の範囲には入れない。

## 8. 独立レビュー

- 1 回目 (2026-12-03、gpt-6.1-sol / xhigh、thread 01a23974-af0f-7330-9135-81f6e3eaeef7、652a32a62): CHANGES。P2 1 件
  (AI 説明文の確認後の受付で Remote の判定を迂回する → 受付判定を 1 か所の関数にまとめ、モデル準備の後の開始でも Remote を確かめる)、
  P3 2 件 (消す件数の集計は専用の読み取りスレッドで FIFO ではない / 直接読める RAR も再帰では対象外になる差) を反映。
- 2 回目 (25e037189): CHANGES。P2 1 件 (前方一致を SQL の条件に足すだけでは件数と変更の通知が入力のキーのままになる →
  集計のスレッドで実キーの集合に展開してから今の経路へ渡す) を反映。前回の 3 件は解消と確認。
- 3 回目 (396c90744): **ACCEPT**。P1/P2/P3 なし。

## 9. 文書の更新記録 (2026-12-03)

- §4.6 に従い、AI のタグ付け・AI 説明文の作成と削除、進捗窓の再表示・「閉じる」・10 件以降の実測の残り時間、
  本として開いたフォルダの中の絞り込み、Ctrl+G の既存の説明文の扱いをマニュアルへ反映。
- 指定の `tags.html` / `grid.html` / `search.html` に加え、直接矛盾する `books.html` / `tut-books.html` と
  `tut-ai-caption.html` / `tut-ai-tag.html` の案内も整合させた。公開文書には今回の版番号・worker 等の実装用語は加えていない。
- `local-vlm-caption-plan.md` §6.7・§6.8・U16/U17、`auto-tagging-946-plan.md` §4.2・§10.13、キー仕様・参照用 default、
  仕様書のメニュー一覧とフォルダ対象、索引・バックログ、アーキテクチャと非同期境界を更新。設計の既存のレビュー記録は保持し、実装担当の自己点検は §10 に分けて記録する。
- `privacy.html` のネットワーク通信・端末内に保存されるデータと、製品ページの「安心して使えます」を照合。
  作成対象と既存記録の削除範囲を変えるだけで、通信・認証・保存先・保存形式・永続化する設定値を追加しないため、両ページの変更は不要。
- 文書担当はビルド・テスト・fmt・製品起動を実施していない。実装担当・独立レビュー担当・親から得た報告と runner への未実施項目は §10。

## 10. 実装と runner への引継ぎ (2026-12-03)

### 10.1 実装範囲と設計との差異

実装担当 (`gpt-6.1-sol / high`) の完了報告と未コミット差分を基に記録する。仕様差異なし。
直接選んだ対象との結合・重複除去まで worker で完了させる形は §3.2「UI スレッドと計測」の許容設計に含まれる。
Counting owner は大きな対象列を重複保持しない。設定未指定時の本棚の既定場所の解決も worker に置く。
削除の prefix はフォルダのキー + 区切りのバイナリ範囲比較で実キーへ展開し、名前に `%` / `_` があっても別の範囲を巻き込まない。
`content_category_bucket`、detached の述語・viewport 経路、§7 / §1.979 は変更していない。

| 変更ファイル | 主な関数・役割 |
| --- | --- |
| `src/app/folder_targets.rs`、`src/app/folder_targets/tests.rs` (新規) | `FolderTargetRequest` / `FolderTargetPurpose` / `FolderTargetState`、`count_targets`、`request_folder_targets` / `poll_folder_targets` / `confirm_folder_targets` / `show_folder_target_dialog`、Drop 取消、`remaining_time` |
| `src/app/subfolder_expansion.rs` | `classify_snapshot_directory` / `classify_snapshot_directory_into` への共通分類の切り出し |
| `src/ui_dialogs/auto_tag_job.rs`、`src/ui_dialogs/caption_job.rs` | 両作成の入口、`request_auto_tags_for_targets` / `request_create_ai_captions_for_targets`、`caption_creation_admission_reason`、モデル準備後の Remote 再確認、両進捗 renderer |
| `src/tags_db.rs`、`src/ai_caption_db.rs` | `expand_auto_tag_folder_keys` / `expand_folder_keys` でフォルダ自身と子の DB 実キーを展開 |
| `src/ui_dialogs/auto_tag_delete.rs`、`src/ui_dialogs/caption_delete.rs` | `count_folders_at`、集計 worker で展開・重複除去したキーを既存の確認・削除・通知へ渡す |
| `src/keymap.rs`、`src/ui_tools_menu.rs`、`src/ui_main.rs` | `ToolsShowAutoTagProgress`、有効条件・並び・配送、default 説明の生成 |
| `src/app.rs`、`src/app/update_phases.rs` | owner の初期化、poll・描画・終了取消、共通 modal 登録 |
| `src/app/auto_tag_listing.rs`、同 `tests.rs` | `auto_tag_listing_available` が ImageFolder / CompiledFolder の内部を除外 |
| `src/auto_tag_job.rs` | `AutoTagJob::started_at` による ETA の開始時刻の保持と、既存ジョブの対象列を照合するテスト用の読取補助 |
| `src/app/tests.rs`、`src/app/search_nav_entry_inventory_tests.rs`、`src/ui_dialogs/context_menu/image_combine_eligibility_tests.rs` | Box のサイズ上限、メニュー inventory、既存 ToolsMenuState fixture の整合 |

### 10.2 追加・変更したテスト (未実行)

新規 `app::folder_targets::tests::` の全 16 件 (以下はこの prefix を省略):

```text
folder_count_recursive_targets_deduplicate_direct_and_nested_selection
folder_count_book_decision_respects_settings_and_never_descends_into_compiled_book
folder_count_uses_visibility_epub_and_shared_duplicate_rules_without_scan_filter
folder_count_hidden_files_follow_snapshot_setting
folder_targets_count_to_confirm_keeps_exact_targets_and_modal_blocks_other_actions
folder_targets_confirm_cancel_preserves_existing_jobs_and_count_cancel_is_cooperative
folder_targets_cancel_and_exit_drop_receiver_without_join_and_discard_late_results
folder_targets_remote_during_count_or_confirmation_rejects_both_purposes
folder_targets_only_selected_folders_enter_counting_background_and_direct_items_stay_unchanged
folder_targets_confirmation_small_windows_all_buttons_visible_and_enter_never_starts
folder_targets_zero_confirmation_never_starts_and_eta_starts_after_ten
folder_targets_count_label_omits_zero_parts
folder_targets_confirm_hands_exact_targets_to_running_jobs_and_rejects_stopping
folder_targets_disconnected_count_worker_reports_failure_and_releases_modal
folder_targets_escape_cancels_only_its_owner_and_does_not_close_later_progress_window
gpu_tests::folder_targets_confirmation_snapshots_light_and_dark
```

そのほかの新規テストの完全名:

```text
tags_db::tests::auto_tag_folder_delete_expands_real_keys_with_boundaries_wildcards_and_child_notices
ai_caption_db::tests::caption_folder_delete_expands_children_with_boundaries_wildcards_and_deduplication
ui_dialogs::auto_tag_delete::tests::auto_tag_removal_folder_count_returns_actual_child_keys_for_fifo
ui_dialogs::caption_delete::tests::caption_delete_selected_folder_expands_on_count_worker_and_notifies_generation_once
ui_dialogs::auto_tag_job::tests::auto_tag_progress_tools_menu_reopens_running_job_without_interrupting_it
ui_dialogs::caption_job::tests::caption_model_preparation_completion_rechecks_remote_before_start_or_append
ui_tools_menu::tests::tools_menu_auto_tag_progress_availability_is_independent_of_caption_and_transcript
ui_dialogs::auto_tag_job::gpu_tests::auto_tag_progress_snapshots_with_background_notice_and_eta
ui_dialogs::caption_job::gpu_tests::caption_progress_snapshots_with_background_notice_and_eta
```

既存の変更・関連回帰には `app::tests::cold_dialog_owners_keep_app_stack_footprint_bounded`、
`app::auto_tag_listing::tests::content_category_and_ai_tags_skip_all_book_interiors_but_keep_physical_listing`
(旧名 `content_category_and_ai_tags_skip_book_interiors_but_not_real_image_folders` を改定)、
`keymap::tests::tools_menu_catalog_has_requested_default_order_and_menu_only_ai_commands`、
`ui_dialogs::context_menu::image_combine_eligibility_tests::image_combine_tools_production_menu_reuses_snapshot_and_recounts_after_close`、
検索メニューの inventory、サブ展開の既存テストを含める。

### 10.3 設計担当 runner に渡す選択と PNG

今回の担当は実行していない。DLL 準備・GPU group・台帳は [build/test 方針](development-build-and-test.md) に従い、
まず次の headless nextest filter を `mimageviewer --lib` の対象に使う。共有ジョブの lifecycle、新規・変更テストと隣接する入口を含む選択であり、full gate の代用ではない。

```text
(test(/^app::folder_targets::/) | test(/^auto_tag_job::/) | test(/^ui_dialogs::auto_tag_job::/) | test(/^ui_dialogs::caption_job::/) | test(/^ui_dialogs::auto_tag_delete::/) | test(/^ui_dialogs::caption_delete::/) | test(/^tags_db::tests::auto_tag_folder_delete_/) | test(/^ai_caption_db::tests::caption_folder_delete_/) | test(/^app::subfolder_expansion::/) | test(/^app::auto_tag_listing::/) | test(/^ui_tools_menu::/) | test(/^keymap::/) | test(/^app::search_nav_entry_inventory_tests::/) | test(/^app::tests::cold_dialog_owners_keep_app_stack_footprint_bounded$/) | test(/^ui_dialogs::context_menu::image_combine_eligibility_tests::image_combine_tools_production_menu_reuses_snapshot_and_recounts_after_close$/)) & not test(gpu_tests) & not test(caption_job_progress_snapshot)
```

PNG 生成・比較用の GPU 対象は別の filter にする (`auto_tag_job` / `caption_job` の新規 `gpu_tests` は `tests` の下ではなく各モジュール直下):

```text
test(/^app::folder_targets::tests::gpu_tests::/) | test(/^ui_dialogs::auto_tag_job::gpu_tests::/) | test(/^ui_dialogs::caption_job::gpu_tests::/) | test(/^ui_dialogs::caption_job::tests::caption_job_progress_snapshot$/)
```

App の owner・非同期完了/取消を変えているため、関連テストの後に `scripts/test-lib-full.ps1` の本体 lib 全件も runner へ引き継ぐ。
リリース前の workspace / vendor / doctest は既存の `scripts/test-full.ps1` gate に従う。今回の source・条件に合う台帳が無い限り、過去の成功を今回の結果にしない。

新規 PNG は次の **8 面**。追加した 3 件の `gpu_tests` (上記完全名) で生成する。

```text
auto_tag_folder_confirmation_light
auto_tag_folder_confirmation_dark
caption_folder_confirmation_light
caption_folder_confirmation_dark
auto_tag_progress_background_light
auto_tag_progress_background_dark
caption_progress_background_light
caption_progress_background_dark
```

既存 `ui_dialogs::caption_job::tests::caption_job_progress_snapshot` の `caption_job_progress` も更新対象。
設計担当 runner で対象を `UPDATE_SNAPSHOTS=1` にして生成し、明暗・1093×614・小さい窓で本文とボタンの欠け/重なりを目視し、
更新指定なしで比較する。現時点では PNG は未生成・未目視・比較未実行であり、画像 fixture が受け入れ済みとは扱わない。

### 10.4 実装担当の自己点検と未実施項目

- 実装担当の中での点検 (2026-12-03、実装担当が自分の会話の中で別 context に読ませたもの): 初期化・SQL 列数・公開案内、
  Esc 消費・Box サイズ検査・フォーカス中の Enter 拒否・小画面クリック試験を確認したと報告。**AGENTS.md の独立レビュー
  (実装とは別の会話で設計担当が依頼するもの) には当たらない**。実装の独立レビューは設計担当が別途依頼する (§11)。
- 親がコード変更完了後に `git diff --check` と glyph lint の成功を報告。これはコンパイル・Rust テスト・fmt・PNG の検証を意味しない。
- **未実施**: cargo check/build/test/nextest、`cargo fmt --check`、上記 PNG の生成・目視・通常比較、全件/最終 gate、
  検証用バイナリの作成、実機確認、コミット。runner の結果を得るまで実装済み・未検証として引き継ぐ。
- 製品は起動していない。実機確認は別途、具体的な確認範囲と利用者の明示承認を得た検証枠で行う。

## 11. 実装の独立レビューと検証 (2026-12-03、設計担当)

- 実装の独立レビュー (gpt-6.1-sol / xhigh、実装とは別の会話、thread 01a2399f-2648-7260-a51d-a8789523cdc5):
  - 1 回目 (514467dd3): CHANGES。P2 (数えている間・確認中に外部からの open が止まらない: `document_open_modal_admission_blocked` に未登録)、
    P3 (文書 4 か所に実装担当の自己点検を独立レビューの ACCEPT として先取りして書いていた)。
  - 対応 (ca62d7643): ゲートに所有中を足し、activation の保留・AI 連携の open の拒否・resolver 完了採用の保留と所有終了後の受付をテスト 3 件で検査。
    文書の記載を直した。あわせて、設計担当のビルドで見つかった `Box<Settings>` の型の取り違えのコンパイルエラー、スナップショットのテストで
    複数 harness の結果をまとめていなかった点 (設計担当が直した)、確認画面の設定名を実際の表示名にした点を直した。
  - 2 回目 (ca62d7643): **ACCEPT**。P1/P2/P3 なし。
- 検証 (設計担当が共有の runner で実行):
  - 本体 lib の関連テスト 841 件成功 (ca62d7643、スナップショットの比較を含む)。
  - master (§1.978a 入り、112e10cf8) を取り込んだ後 (6964af892) の本体 lib の全件: **22,919 件成功・失敗 0** (1,042 秒)。
    App の状態と非同期の処理を変えたので、テストの段階分けの例外として全件を流した。
  - UI スナップショット: 新しい 8 面 (確認画面の明暗 × 2 種、進捗窓の明暗 × 2 種) とツールメニュー・AI 説明文の進捗の 3 面を `UPDATE_SNAPSHOTS=1` で作り、
    設計担当が目で確かめた (文言・ボタンの欠けや重なりなし)。
  - build-dev 済み。実機確認は未実施 (エージェントは製品を起動しない)。
- 取り込み: master へは v5.12.0 の締め切りの後に統括が行う。
