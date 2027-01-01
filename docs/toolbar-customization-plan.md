# ツールバー カスタマイズ / セクション統一モデル 実装計画

ステータス: **v2.0.0 で実装済み** (2026-06-20、ブランチ `v2.0.0`)。2026-06-19 起案。
**UI を大きく変えるため、段階的 MVP ではなく一度に完成形を目指す** (ユーザー方針)。
本リファクタは**整理系機能 ①ファイル名スタック / ②製本クイック追加 より先**に入れる
(本棚ピン留め等が、このモデルの上に乗るため。§7)。

## 実装状況 (2026-06-20)

Phase 1 (データ駆動セクションモデル) / Phase 2 (統一ジェスチャ + 表示形式 + ピン留め本) /
Phase 3 (右クリックカスタマイズ + ドラッグ並べ替え + 環境設定ページ撤去) 完了。実装上の確定:

- **左右ジェスチャ** (§1.1): 実装どおり。★ は右クリックメニューに付与項目を追加 (フィルタ UX 温存)。
- **右クリックカスタマイズ** (§1.2): 空き領域右クリック = 表示するセクション (`draw_toolbar_visibility_menu`)。
  セクションのラベル右クリック = そのセクションの設定 (`draw_section_settings_menu`: 表示形式 /
  出す項目 / 行頭 / このセクションを隠す)。全セクション隠し時の入口喪失を防ぐため、
  **「設定」メニューにも常設の「ツールバー」サブメニュー**を置いた (= 表示チェックリスト)。
  - **「ツールバーを既定に戻す」は確認ダイアログ経由 + 「設定→ツールバー」限定** (実機フィードバック:
    影響が大きく取り消せないので右クリックの即実行は危険)。`draw_toolbar_visibility_menu(show_reset)`
    の `show_reset` で出し分け、右クリック (空き領域 / ラベル) には出さない。`show_toolbar_reset_confirm_dialog`
    で「既定に戻す / キャンセル」を確認してから `reset_toolbar_customization` を実行。
- **並べ替え** (§2.1): セクションのラベル (FolderTree は「ツリー」ボタン) を**ドラッグ**で並べ替え。
  純関数 `toolbar_drop_index` (折返し対応) + `reorder_toolbar_section` (非表示セクションの相対位置維持)
  を unit test。drop は前フレームの可視セクション矩形 (`App::toolbar_section_anchors`) から計算。
  **ドラッグ並べ替えは既定 OFF のオプトイン** (`toolbar_section_drag_enabled`、実機フィードバック:
  常時ドラッグ可能だと通常操作中にラベル上でカーソルが頻繁に変わって煩わしい)。ON のときだけ
  click_and_drag sense + Grab/Grabbing カーソル + 挿入マーカーを有効化。右クリック2メニューに
  「ドラッグで並べ替えを許可」チェックを置く。
- **行頭に表示** (§2.2): `toolbar_section_new_row` 集合 + 描画は `ui.end_row()` (= wrapping layout で
  改行)。単一 `horizontal_wrapped` を保つので再インデントなし。
- **表示形式** (§3): 実装どおり。プルダウン = ComboBox + アクションボタン (自前 Area は不採用)。
- **環境設定ページ完全撤去** (§5): セクション設定もフォルダバー設定もすべて右クリックへ移動し、
  環境設定の当該ページ (`PreferencesPage::Toolbar` / `page_toolbar`) は**削除**した (= §5 完全達成)。
  - フォルダバー (アドレス行) は「並べ替えできないだけのセクション」扱い: 出すボタンの詳細設定は
    他セクションと同様**ツールバー上の操作 = アドレスバー左端「フォルダ:」ラベル右クリック**に統一
    (`draw_folder_bar_settings_menu`: 出すボタンの ON/OFF・履歴/A・B クリア・バーを隠す)。
    「設定」メニュー → ツールバー には表示 ON/OFF チェックのみ置く (詳細サブメニューは付けない =
    フォルダバーだけメニューから設定できる不揃いを解消、実機フィードバック)。
  - セクション設定の値 (`show_toolbar_*` / `toolbar_*_display` / `toolbar_*_items` / 並び順) は保持し、
    `Settings::overwrite_non_preferences_from` で live 値を引き継ぐ (環境設定 OK で巻き戻らない)。
- **ドラッグ中の挿入マーカー** (実機フィードバック): ドロップ先に I 字マーカーを前面描画
  (`draw_toolbar_drop_indicator`)。挿入位置の手前セクションの右端 (先頭なら左端) にその行の高さで引く。
- **空き領域 背景 interact**: ツールバー本体の scope を `UiBuilder::sense(Sense::CLICK)` 付きにし、その Ui の背景
  response で右クリックを受ける (§1.876、2026-11-23、[toolbar-bg-menu-876-plan.md](toolbar-bg-menu-876-plan.md))。
  Ui は子より前に登録されるので背面になり、ボタン等の直接クリックは奪わない。矩形はその pass の min_rect で、
  折り返した全行の空白が対象。以前 (v2.0.0〜) は前フレームの矩形を先頭 1 行に丸めて使っており、2 行目以降の
  空白では開かなかった。部品の外 5pt 以内のクリックは背景に当たり、近くの部品への吸い寄せは効かない (利用者の判断)。
  例外として、アドレス欄と同じ行の帯 (欄の横幅内の上下の余白) の背景左クリックは欄へフォーカスを入れる (§1.748、利用者の判断 2026-12-05)。右クリック・長押しは従来どおり背景メニューを開く。
- **ユーザー向けマニュアル / 製品ページの反映は Phase 6 (リリース) で実施予定** (④ version-highlights と同時)。
- **外部ツールセクション (2026-09-01 履歴)**: P2b-2 で一度 `ToolbarSectionId::ExternalTools`
  を接続したが、外部ツールの導線を右クリックと固定キースロットへ絞る P2c の決定により同日撤去した。
  表示・並び順・表示形式・折りたたみ状態の設定も残さず、明示的な要望が出るまで追加しない。

## 絞り込みバー右側のソート (§1.292)

- 上部は既存 `ToolbarSectionId::Sort` と `show_toolbar_sort` を維持し、絞り込みバー側の表示だけを `show_facet_sort` で独立管理する。セクション順序・行頭集合・表示形式の構造を変えず、後続 §1.207 のフォルダバー統合と分離する。
- 2 か所のドロップダウンは同じ `draw_grid_sort_dropdown` を呼ぶ。通常一覧の `Settings::sort_order`、コレクション・ブックマーク・レーティングの既存所有者、固定理由、評価順の再選択をそのまま使う。サブ展開のグループ順と更新操作は絞り込みバー側では popup 内に収める。固定中はソート選択だけを無効化し、補助操作がある場合は popup を開ける。
- 簡素化: 表示先別の状態・同期・再構築を追加せず、毎 frame 同じ既存状態から描く。表示切替だけなのでモーダル化やウィンドウ再作成は不要。
- `Settings::default()` は絞り込みバー側 ON・上部 OFF とし、新規作成・読込失敗時の既定・ツールバーリセットで同じ値を使う。旧 DB / JSON の読込時はフィールドの serde 補完（上部の省略は ON、絞り込みバー側の省略は OFF）を維持し、保存済みの上部表示・順序・形式・候補も保持する。CleanInstall の個別上書きや新規判定・移行フラグは追加しない。既存のリリース済み KV 保存形式への bool キー追加であり、DB スキーマ変更はない。
- 設定 → ツールバーで両表示を個別に変更できる。絞り込みラベル右クリックには「ソートを右側に表示」を置く。環境設定 OK は既存 `overwrite_non_preferences_from` 経路で live 値を引き継ぐ。ツールバー全体の既定復元も `Settings::default()` の絞り込みバー側 ON・上部 OFF とする。
- 絞り込みバーの既存 `horizontal_wrapped` の末尾に、文字幅を測ったラベル＋ドロップダウンをまとめて右寄せする。残り幅不足なら次行へ送る。ソート popup の wheel は一覧処理前に消費する。
- 自動検証: 実ツールバー設定 UI → 実 PreferencesState の本番 OK helper → save → DB 再読込 → 開き直し、旧 DB/JSON の両表示キー省略値と保存済み値、初回保存と再起動、既定・読込失敗・リセットの一致、列ヘッダ固定中の更新とサブ展開グループ順、両表示からの共有状態操作、popup wheel 消費、バー非表示時の上部表示、純描画の通常幅/狭幅 Dark snapshot。

## 0. 背景と目的

機能追加に伴いツールバーが肥大化し、セクションの UI も不揃いになっている:
- **タグ**だけ「設定 / 検索」ボタンを持つ。**本棚**だけ「ComboBox + 開く + 追加」の独自構成。
  **お気に入り**は設定 affordance なし。
- 表示/非表示・表示形式の調整が**環境設定ページに埋もれて**いて発見しにくい。
- セクションの**順序はハードコード**で並べ替えられない。

目標 = **全セクションを 1 つの統一コンポーネントに揃え**、操作・カスタマイズ・並べ替えを
一貫させ、環境設定のツールバーページを撤去する。

## 1. 統一セクションモデル

各セクション = `[ドラッグハンドル] [ラベル / ⚙] [ 項目を表示形式で描画 ]`。

### 1.1 ジェスチャマップ: 左=副作用なし / 右=副作用あり (確定)

**2026-12-31 の見直し (利用者決定)**: タグ・本・コレクションは、名前 (左で開く) と小さな「＋」(左で付ける・追加する) に分け、右クリックは「＋」の近道にする ([behavior-principles.md](behavior-principles.md) §1.2)。直すのは §1.1459 で、下の表はそれまでの今の動き。

項目の操作を全セクションで統一する。**左クリック = 安全 (開く・ビュー) / 右クリック = 変更
(追加・付与)**。

| セクション | 項目 左クリック (安全) | 項目 右クリック (変更) | 項目管理の置き場所 |
| --- | --- | --- | --- |
| 本棚 | その本を**開く** | 選択/カーソル/FS ページを**コピー追加** (重複 skip + トースト) | ⚙: 固定解除 / 改名 / 本の管理 |
| タグ | そのタグの**タグビューを開く** (`open_tag_view_for_tag`) | **タグ付与** (トグル、`request_tag_toggle_for_selection`)。**Shift+右 = 今いるコンテナへ付与** | ⚙: タグ設定 |
| お気に入り | フォルダへ**移動** | (なし = 読み取り専用) | ⚙: お気に入り編集 |
| ドライブ (§1.793、v5.7.0) | そのドライブの**最後の場所へ移動** (`GridSwitchDrive{X}` と同じ) | ★と同じ例外で**小さなメニュー**:「ルートを開く」「一覧から外す」(A/B 両方の記録を消す。今いるドライブでは無効) | 見出し右クリック: 共通項目だけ (表示形式はボタンのみ) |
| 列 / 比率 / ソート | 値を選ぶ (= 適用) | — | ⚙: 表示形式 / 出す項目 |
| ★ レーティング | その評価で**絞り込み** (フィルタ。左+Ctrl/Shift で solo/threshold 等) | 右クリック=**フィルタ＋付与のメニュー** (★は左右がフィルタ済みのため付与は直接でなくメニュー経由)。項目「選択へ★N付与」「この場所へ★N付与」 | ⚙: 表示形式 |
| スマートフィルタ等 | フィルタ適用 | — | ⚙ |

- **帰結**: 項目の右クリックは「変更操作の直接実行」なので**項目右クリックに管理メニューを
  出さない**。固定解除/改名等の項目管理は **⚙ / セクションラベル右クリック / 管理画面**へ。
- **お気に入り**は変更操作が無いので左クリック (移動) のみ。
- **★ レーティング (2026-06-20 実装時に方針修正)**: ★0〜5 ボタンは**左クリック + Ctrl/Shift 修飾**と
  **右クリックメニュー**が**すべて「フィルタ」操作**に使われている (solo / threshold / 未評価込み /
  すべて表示)。当初 §1.1 は「右=付与」だったが、それでは既存フィルタ UX (右クリックメニュー・Shift
  しきい値) を壊すため、**付与は右クリックメニューに項目として追加**する方式へ変更 (ユーザー判断)。
  - メニュー項目: 「選択へ ★N を付与 / 選択を未評価に」(選択が無いと無効)、
    「この場所へ ★N を付与 / この場所を未評価に」(current_folder = フォルダ/ZIP/PDF)。
  - 実装: `draw_rating_filter_button` が `(filter_changed, Option<RatingAssign>)` を返し、
    `render_toolbar` が `apply_rating_to_selection` / `set_current_folder_rating` (+ コンテナトースト)
    で適用。既存フィルタ操作は不変。**実装済み (commit 9c622967)**。
- **「今いるコンテナ」への付与 = 一般方針**: 「選択へ / 今いるコンテナへ」の 2 対象を各セクションで
  提供する。実現手段はセクションの空き具合で変える:
  - **タグ**: 直接ジェスチャ。右=選択へ付与 / **Shift+右=今いるコンテナへ付与** (**実装済み
    commit 017804a8**、`request_tag_toggle_for_current_container`)。
  - **★**: 右クリックが既にフィルタメニューなので、**同じメニュー内の項目**として「選択へ / この場所へ」
    を提供 (上記)。直接 Shift+右は使わない。
  - 「今いるコンテナ」= `current_folder` (= 実フォルダ / ZIP / PDF)。**PDF/ZIP のページ一覧閲覧中は
    その本自体がコンテナ**。合成ビュー (検索/タグビュー/閲覧履歴) では no-op + 通知。
- **既存タグからの変更**: 現状タグは「左=トグル(変更) / 右=このタグで探す(安全)」で、本モデルは
  **左右を入れ替える** (左=タグビュー / 右=付与)。意図的に安全側へ倒す。大きな UI 変更の一部
  として一括切替する。

### 1.2 右クリックの 2 つの対象 (混同しない)
- **項目** (ピン本ボタン / ピンタグボタン等) の右クリック = §1.1 の変更操作を**直接実行**
  (メニューを出さない)。**例外: ★ レーティングは右クリックが従来からフィルタメニューなので、
  そのメニューに付与項目を足す** (§1.1 の ★ 注記)。
- **セクションのラベル / ⚙** の右クリック (またはクリック) = **そのセクションの設定メニュー**
  (表示/非表示・表示形式・出す項目・編集・検索/開く)。詳細ビューのヘッダー右クリック
  (`draw_details_column_context_menu` + `response.context_menu`、[src/ui_main.rs](../src/ui_main.rs))
  の idiom を流用。
- **ツールバーの空き領域**の右クリック = **全セクションの表示/非表示チェックリスト** +
  「既定に戻す」。現在の `show_toolbar_*` チェック (環境設定) を置換。

## 2. データ駆動セクションモデルと行 (順序・並べ替え・改行の土台)

### 2.0 現状の作り (2026-06-19 実機コード確認)
- ツールバー周辺は**複数の独立した `TopBottomPanel::top` が縦に積まれた構造**で、順序は
  `App::update` の呼び出し順で固定 ([src/app.rs](../src/app.rs) 36151〜): メニュー (`menubar`) →
  ツールバー (`toolbar`) → アドレスバー (`address_bar`) → 検索/タグ等の文脈バー →
  ファセットバー (`facet_filter_bar`) → 詳細遅延ステータスバー。
- **メインツールバー (`toolbar`) は `horizontal_wrapped`** ([src/ui_main.rs](../src/ui_main.rs) 3416〜)
  = 幅に収まらなければ**自動で次の行へ折り返す**。セクション順はコード内 `if show_* {}` 並びで
  固定、**手動の改行指定は無い** (折返しは幅まかせ)。
- **アドレスバー (フォルダバー) は別パネル (独立した行)** で、左端から path 入力 + フォルダ系
  ボタン (A/B クイック・履歴戻る進む・親・前後フォルダ・お気に入り・履歴メニュー・ピン) を出す。
  各表示/非表示は環境設定で個別 ON/OFF 済み。**ユーザーが見る「行頭から出る」挙動は、
  アドレスバーがツールバーと別の左寄せパネルだから**。

### 2.1 セクション順 (ドラッグ並べ替え)
- `ToolbarSectionId` enum + **永続順序 `toolbar_section_order: Vec<ToolbarSectionId>`**
  (詳細列の `details_column_order` と同型)。render はこの Vec をループして各セクションを描く。
- **ドラッグ並べ替え (最初から実装)**: 各セクション左端のハンドルをドラッグ → ドロップで Vec を
  更新・永続化。詳細列のドラッグ並べ替え (既存) を流用。
- 表示/非表示は既存 `show_toolbar_*` を流用 (空き領域右クリックから切替)。保存順に無い新セクションは
  末尾追記 fallback (`details_ordered_columns` と同じ)。

### 2.2 行の扱い: 自動折返し + 手動「行頭」フラグ (推奨方針、要確認)
- メインツールバーの**自動折返し (`horizontal_wrapped`) は維持** = ピンが増えても**絶対に
  はみ出さない/欠けない**安全網。
- 加えて、**セクションごとに「行頭に表示 (= ここで改行)」フラグ**を持たせる (順序 Vec に
  line-break マーカー、または各セクションの `new_row: bool`)。ユーザーが行の区切りを固定でき、
  幅まかせの折返しに頼らず**意図した行構成**にできる。
- UI = **セクション右クリック / ⚙ メニューに「□ 行頭に表示」チェック** (ユーザー提案)。
  手動指定が無いセクションは従来どおり幅で自動折返し → 両立。
- §3 の折りたたみ/プルダウンとも両立 (多項目セクションは「畳む」か「別行へ送る」かを選べる)。

### 2.3 フォルダバーのセクション統合 (§1.207)

- 旧判断 (2026-06-19): 無限幅 TextEdit を直接 `horizontal_wrapped` に入れると前後の
  セクションや入力欄が潰れるため、別パネルを維持していた。この問題を幅の所有境界で解決する。
- フォルダバー全体を `ToolbarSectionId::Folder` 1 個にする。入力欄と付属ボタンを分解せず、
  ラベルのドラッグ、行頭指定、表示設定を既存のセクション経路へ接続する。
- 既定は既存操作セクションの末尾・行頭 ON（任意の検索欄はその後ろ、すべて既定非表示）。通常のフォルダバーの文字スタイル、補助ボタン、入力動作を維持する。
- 移行は既存候補移行と同じ `toolbar_folder_section_migrated` bool を使う。
  serde 欠落は false、新規 default は true。load-time に保存済み順序を既存 fallback で補完し、
  Folder と行頭指定を重複なく追加して true にする。旧 JSON の取り込み・バックアップ復旧の
  `apply_load_time_migrations` にも同じ移行を接続し、既存 bootstrap の rotation 無し書戻しへ含める。
  環境設定 OK では live 値と印を引き継ぎ、既定復元でも印を true に保つ。KV の追加だけでスキーマ変更なし。
- 入力欄の最小幅は **160 egui 論理 pt**。表示する操作・状態ラベルの文字幅、ボタン余白、
  間隔も含めた最小幅を毎 frame 測る。行頭 OFF で残り幅に収まれば同じ行、不足なら全体を次行へ。
  フォルダバーは行の残り幅を占有し、後続の可視セクションは必ず次行から始める。
- 内部の並び順は **左操作群 → 入力欄 → 右操作群**。右操作群を割り当てる前に、
  現在行の残り幅と入力欄・右操作群の必要幅を純関数で比較する。収まれば従来どおり
  右操作群を右寄せして入力欄へ残り幅を渡す。不足時は `[左] / [入力欄 + 右]`、
  全幅でも後半が収まらなければ `[左] / [入力欄] / [右]` とする。左右の操作群自身は
  必要ならボタン単位で折り返す。操作を隠さず、DPI は egui の論理座標換算に任せる。
  計測は件数・非表示件数バッジも含む。バッジの small/strong、枠なしボタンの余白なし、
  TextEdit の実際の frame margin を描画と揃え、過大な見積もりで改行しない。
  `場所`・`履歴` は既存の combo slot と同じく、実測幅を親で確保してから enabled child UI を
  作る。子 UI が残り幅で縮んでメニューの文字だけ折れる経路をなくし、ボタン全体を折り返す。
- 入力領域の説明ラベルは、ラベル実測幅 + 間隔 + 入力最小幅 (frame margin 込み) が
  領域内に収まるときだけ横並びにする。不足時は **説明ラベル → 入力欄** の縦配置にし、
  ラベル自身も領域幅内で折り返す。入力欄を縮めて説明の幅を確保しない。
  現在このラベルを出すのは ★固定の共通経路 (固定直後 / filter 変更後、検索等からの固定も同じ)。
  通常表示にはラベルがなく、従来の配置と画素一致を保つ。
- 簡素化: 前後のセクションへ幅を配分する machinery や非同期状態を追加しない。
  可変幅セクションが行末を所有する規則を純関数と共有描画 helper で固定する。
  描画順変更だけなのでモーダル化・window 再構築は不要。navigation は既存 dispatch へ返す。
- 矩形検証は通常幅 1120pt・狭幅 360pt・中間幅 720pt (150% 相当) × 先頭/中間/末尾 ×
  行頭 ON/OFF × 補助ボタン表示/非表示の 36 組。実表示と同じ書式で `(674/674)` と
  `非表示 321 件` を含め、全操作が入力欄の前後の正しい位置にあることを検証する。
  固有の 23 枚だけを PNG 比較し、重複扱いの 13 組は実際の画素一致も検証する。
  本番描画でも報告構成の通常・中間・狭幅、収まる境界付近の 960pt と 1487px の
  150%/200% 相当、行頭 ON/OFF を検証する。
  ★固定の通常 / 条件変更後について、本番描画で 360/720/1200 論理 pt × 100%/150% ×
  行頭 ON/OFF の 24 組の入力最小幅・説明順序・パネル内収まり・disabled 状態を検証する。
  共有 helper の 240/360/960pt の矩形検証と、横並び / 縦配置の固有 PNG 2 枚を追加する。
  従来の fixture には固定中の説明がなく、入力領域自体の横並びによる幅消費を検出できなかった。
  初回の fixture は非表示件数バッジ・実際の枠なし/文字書式/間隔を省き、最小幅・重なりのみを
  検証していたため、右操作を先に割り当てて入力欄だけ後の行へ送る不具合を見逃した。
  旧狭幅期待画像にも右操作群が入力欄より先の行に描かれており、画素比較だけでは誤りを検出できなかった。
  行開始は初期 row frame ではなく直前の描画済み min rect の下に置き、可変高さの子 UI を
  初期高さで中央寄せしない。旧パネル間の余白・境界線と通常文字スタイルを保つ。境界線は旧外側レイアウトの
  item_spacing、末尾 padding、frame 下余白、半 stroke の内側オフセットから配置する。
  frame response と同じ GUI grid 丸めを使い、線の後にフォルダ側の背景を描いて
  旧 2 パネルと同じ antialiasing の重ね順も保つ。
  旧独立パネル自身の境界線描画を基準に、入力欄矩形と画面全体の画素一致を
  Light/Dark・100%/150%・ツールバー有り/フォルダバーのみで headless 検証する。
  移行の旧 DB/JSON、OFF の再起動保持、設定 UI→本番確定→save→DB→開き直し、
  Enter/focus/IME の handler を自動検証済み。独立レビューの P3 3 件は修正し、再確認と実機確認は別途。
  検証記録 (2026-10-04): fmt/check・関連 lib・ui_snapshot・glyph は成功。
  追加の全体 gate はランチャー用 release 成果物不足で未達。ランチャーを除く workspace と vendor 試験、
  通常 core の `build-dev.ps1 -PreserveRuntime` は成功した。

### 2.4 バーの縦順入れ替え (軽い形、採用)
**旧案・未実装**。§1.207 でフォルダバーをツールバー内へ統合したため、独立した
アドレスバーの呼び出し順は現行のカスタマイズ経路に使わない。以下は当時の検討記録。

- パネルは独立した `TopBottomPanel::top` を `App::update` の**呼び出し順**で縦積みしているだけ
  ([src/app.rs](../src/app.rs) 36151〜)。egui は呼び出し順で上から積むので、**縦順 = 呼び出し順**。
- **採用する軽い形**: 並べ替え対象を **{ツールバー / アドレスバー / ファセットバー} の少数に限定**し、
  永続した順序 (または「アドレスバーをツールバーの上/下」トグル) で呼び出し順を決める。
  実装は `match bar_id` で dispatch するループ + 戻り値をローカルに集約するだけ。
- **固定するもの**: メニューバーは最上部固定。検索 / タグ / favsearch 等の**文脈バー**と
  詳細遅延ステータスバーは固定 (モード依存で出入りするため並べ替え対象にしない)。
- **非採用 (重い形)**: どのバーも自由にドラッグで縦移動。render 戻り値の取り回し + 対象選別が増え
  割に合わない。

### 2.5 検索欄の個別固定 (§1.409)

§1.450 (2026-10-27): 検索ラベルと、同じ直接sense方式だった「フォルダ:」ラベルは
`Label::selectable(false)` で文字選択を無効にする。他の通常セクションの別Idのinteract方式は変更しない。
既存のLabel自身のId・click/click_and_dragのsenseと、共通の並べ替え・右クリック処理は維持する。
他セクションの別Idのinteract方式へ置換する必要はなく、TextEditの選択・フォーカスも変更しない。

- `SearchContainer / SearchLocal / SearchMetadata / SearchEverything` を Folder の後へ追加する。
  表示 flag は4つとも既定 OFF、行頭も既定 OFF。既存の可視順・ドラッグ・行頭・リセット・
  Preferences OK の live carry を使う。右クリックの表示名は「コンテナ検索欄」
  「現在地の絞り込み欄」「アイテム検索欄」「Everything 検索欄」。
- `PinnedSearchKind` が安定 input Id を定める。入力の正本は Local の `search_query`、
  Container の `favsearch.query`、Global の `metadata_draft / everything_draft`。
  固定時は一時バーの入力と×を省き、対象・状態・帰路等の操作は維持する。
- 純粋描画 helper は owner 付き操作を返し、toolbar 後の単一 handler が
  `ensure_search_session(kind)` を通して既存の入口へ渡す。focus/表示だけでは開始しない。
  Local は Enter、Container は編集で即再検索、Metadata は変更処理→debounce、Everything は
  Enter/検索ボタンのみ。既存 shortcut の受付条件を保ち、固定 ON では pending text-input
  focus を要求する。Ctrl+G も固定時は toggle-close しない。
- availability は PDF・閲覧・modal 等の既存制限だけ。別の検索の使用だけでは無効化しない。
  終了/切替/install/Snapshot は pin-aware な消去 helper へ集約し、固定中の draft を保持する。
- `applied_owner` は表示結果、`edit_owner(kind)` は入力先、`closable_owner` は適用結果→
  有効session の順で導く。×は (a) 適用結果を終了して元一覧へ戻す、(b) 入力先だけなら
  保持結果の入力先へ戻す/保持結果がなければ終了、(c) 他の欄は draft の消去だけ。
  固定欄のEscは同じ終了規則で draft を保持し、非active欄ならfocusだけを外す。
  一時バーのEscは従来の×と同じ共通検索終了・元一覧復帰であり、固定欄の(b)へ渡さない。
- Esc は toolbar と全検索バーの後の `route_search_escape` が一度だけ処理・消費する。
  `EscapeClaim` は当該frameだけの値。modal/IME→描画前に捕捉した入力owner→closable owner。
  Everything running は取消だけ。入力ownerは egui-ime recovery の viewport/pass 有効範囲と
  pointer/他widget優先を保ち、前frameの記録は有効な input Id を検索種別へ対応付けるだけ。
- Metadata accepted は適用した query/filters を保持し、アドレスもその条件を使う。
  欄の状態は Inactive / Applied / Edited / Running。Appliedだけテーマのaccent枠を出し、
  Editedは「未適用」と表示する。
- 幅の純関数にラベル・状態・ボタン・TextEdit余白・accent枠・spacingを含める。
  入力は希望220pt/最小140pt。残り幅で最小幅を満たせなければセクション全体を次行へ送り、
  全行幅でも足りなければ `[ラベル+ボタン] / [入力]`。その操作群自体も幅不足ならボタン単位で折り返す。Folderの行末所有を維持する。
- 簡素化: 新しい結果一覧/pending/recovery ownerは作らず、4draft/既存session/単一handlerへ
  集約する。launcherだけの案や他欄をfocus不能にする案は、常設入力・自由な検索切替の要求を
  満たさないため不採用。検索実行時間・既存modalを変えないので追加のモーダル化は不要。
  まれな失敗は既定のログ+通知に従う。

#### 実装・非対話検証 (2026-10-25)

受付は既存経路と同じ述語を使う。F/S/Gの閲覧制限は `viewer_session_blocks_main_window`、
Everythingは既存の専用availabilityで判定する。`projected_viewer_session_open`で全種別を
一括制限すると、従来許可されている連動別ウィンドウ中のF/S/Gにも新しい制限が入るため使わない。
§1.406の受付拡張やdetached述語・viewport lifecycle自体は変更しない。この境界もpure回帰で検証する。

固定draftを残しても、終了済みのdebounce意図は残さない。Globalのopen/dismiss/Snapshot終了で
`last_change_at`を解除する。未確定の有効queryは従来どおりdraftと実行済み条件の差でも検索中と
判定する。保持draftを開く/sourceを選ぶだけの入口では、その未実行入力をidleとして扱う。
Metadataの`applied`はOptionで、未検証/拒否/失敗した投影はNone。正常Batchまたは正常Doneのある
同じrun/queryの一覧を採用するときだけSomeにする。正常0件も成立した検索として区別する。
最初の空一覧準備より先にDoneが届く場合があるため、古いview wishに拒否/成立を固定しない。
アドレスは採用済みの適用条件を使い、まだ適用条件がなければ従来の実行/入力条件を使う。
×(b)でaccepted側へ入力先を戻す場合は、その適用queryを`last_executed`へ戻す。
PhysicalChildのacceptedも保持し、入力先だけの終了で元の検索全体を失わない。

変更ファイル:

- 入力欄・設定UI: `src/ui_pinned_search.rs`、`src/app/pinned_search.rs`、`src/ui_main.rs`、
  `src/settings.rs`、`src/settings_transfer.rs`、`src/ui_dialogs/preferences.rs`、`src/lib.rs`。
- 検索state・入口・消去/参照: `src/app.rs`、`src/global_search_ui.rs`、
  `src/global_search_ui/everything.rs`、`src/global_search_ui/everything/shortcut.rs`、
  `src/global_search_ui/everything/ui.rs`、`src/app/collection_grid.rs`、`src/app/release_checks.rs`、
  `src/app/smart_folder.rs`、`src/app/snapshot_ops.rs`、`src/app/update_phases.rs`、
  `src/app/viewer_context_registry.rs`、`src/filename_stack_ui.rs`。
- 回帰・PNG: `src/app/tests.rs`、`src/app/tests/file_type_visibility_fixes.rs`、
  `src/global_search_ui/everything/tests.rs`、`tests/ui_snapshot.rs`、
  `tests/snapshots/toolbar_pinned_search_light.png`、`tests/snapshots/toolbar_pinned_search_narrow_dark.png`。
- 設計・仕様: 本書、`docs/search-architecture.md`、`docs/everything-search-plan.md`、
  `docs/keymap-spec.md`、`docs/spec.md`、`docs/architecture-overview.md`。
- 公開文書: `htdocs/mimageviewer/index.html`、`htdocs/mimageviewer/manual/settings.html`、
  `htdocs/mimageviewer/manual/search.html`、`htdocs/mimageviewer/manual/tut-search.html`。

- 新規lib回帰20件: 設定default/JSON roundtrip/未知enum/live carry、本番ツールバー設定UI→
  Preferences OK helper→DB保存/再読込、幅純関数、1120/720/360ptの共通helper/本番toolbar矩形、
  owner付きhandler、両方向のG/R解除/保持、未送信/取消後/PhysicalChildのEsc、実Contextの
  begin_passによるfocus喪失、IME中のEsc/再配置、pin切替、focus集約、古いdebounceの非再開、
  非active欄の古いfocus要求の破棄。240ptでも全操作と入力が収まることを矩形検証する。
- 新規PNGは `toolbar_pinned_search_light` と `toolbar_pinned_search_narrow_dark` の2枚、
  合計46,970 bytes。本番と共通のtoolbar style/描画helperを使い、全欄・未適用表示・適用枠・
  縮幅・文字と操作の非重複を目視確認した。既存PNGはbyte単位で変更しない。
- `cargo nextest run -p mimageviewer --lib -E 'test(/section1409/) | test(/global_search_ui::/) | test(/phase_c_key_tests/) | test(/section207/) | test(/toolbar_section/) | test(/index_full_check_tests/) | test(/ime_focus::/)'`
  → **216件成功**。ログ `target/1409-regression-complete.log`、exit code記録は同名系列。
- `$env:UPDATE_SNAPSHOTS = '1'; cargo test --test ui_snapshot toolbar_pinned_search`
  → 新規2件成功（生成専用shell）。
  `cargo test --test ui_snapshot -- --test-threads=4` → **197件成功**。
  ログ `target/1409-snapshot-new-final.log` / `target/1409-snapshot-all.log`。
- `cargo check -p mimageviewer --bin mimageviewer-core` 成功
  (`target/1409-check-final.log`)。`cargo fmt`（引数なし）で整形し、`cargo fmt --check` 成功。
- `python scripts/check_ui_glyphs.py` → 危険glyph 0件。
  `python scripts/check_site_cards.py` → 49カード、超過0件。`git diff --check` 成功。
- `.\scripts\build-dev.ps1 -PreserveRuntime` 成功（最終差分、core 1分49秒、remote/EPUB workerも成功）。
  `target/dev-runtime/mimageviewer-core.exe` と両companionを作成し、VCRT/PE検査は runtime=4 / pe=3 成功。
  成果物は起動していない。通常feature setのため既定は実利用中の `%APPDATA%\mimageviewer` を使う。
- full lib suite・製品起動・対話操作・コミットは実施していない。実機確認と独立completion reviewは
  設計leadへ引き継ぐ。設計v1〜v4/d4の範囲で実装し、結果ownerやpending workerを追加していない。

#### 独立レビュー・全lib指摘の修正（32bc933c1後）

- 一時バーのEscは固定欄の(b)と分離し、既存×と同じ終了transactionへ渡す。全OFF/片方だけ固定の
  G→R/R→G、期限切れの描画前入力ownerを検証する。
- Smart Folderの`SmartFolderPreparedGrid`は非固定時のtemporary queryだけを退避する。
  固定Local draftはAppの入力に残し、子から戻っても上書きしない。復元時の固定切替も確認する。
  非同期再適用は捕捉済み検索条件を実行し、現在の固定draftには代入しない。
- Metadataの適用条件は一覧採用時の検証事実から公開する。拒否/未検証と正常0件を区別し、
  初回空Readyを保持してDoneを先に受ける順序も回帰に含める。
- 並べ替えOFFのラベルもclick senseを持つ。4欄すべての右クリック→「行頭に表示」を合成ポインター入力で検証する。
- 未確定queryのアドレス「検索中」は製品側を修正し、既存テストの期待は変更しない。
- Settings転送は4flagの既存除外分類を維持し、総数470/Preferences149/除外321へ件数を更新する。
  4flag個別の除外分類も明示検証する。公開wire key 147件は変更しない。

検証（2026-10-25、製品実行なし）:

- `cargo nextest run -p mimageviewer --lib -E 'test(/section1409/) | test(/global_search_ui::/) | test(/smart_folder/) | test(/settings_transfer::/) | test(/phase_c_drill_address_tests/) | test(/phase_c_key_tests/)'`
  は408件成功。報告された既存2件の失敗も含む。全libは設計leadが別途実行する。
- `cargo check -p mimageviewer --bin mimageviewer-core`、`cargo fmt`（引数なし）、
  `cargo fmt --check`、`python scripts/check_ui_glyphs.py`は成功（危険グリフ0件）。
- `cargo test --test ui_snapshot -- --test-threads=4`は197件成功。
  `toolbar_pinned_search_light.png` / `toolbar_pinned_search_narrow_dark.png`の2枚だけを更新した。
  click senseに伴う検索ラベルのテーマ標準の操作可能文字色への変更を目視確認済み。
  配置は維持し、ほかの既存PNGはbyte単位で不変。
- `.\scripts\build-dev.ps1 -PreserveRuntime`は成功。本体/Remote/EPUB補助を生成し、
  VCRT/PE検査はruntime=4/pe=3で成功。通常profileの確認用バイナリは起動していない。

## 3. 表示形式の一般化

- 既存 `ToolbarSectionDisplay` ([src/settings.rs](../src/settings.rs)、現 `Buttons`/`Dropdown`) に
  **`Collapsible`="折りたたみ"** を追加 → **展開 / 折りたたみ / プルダウン**。
- **お気に入り / タグ / 本棚すべてに 展開 / 折りたたみ / プルダウン の 3 モード** (既定 = 展開 =
  現状維持)。**列 / 比率 / ソートは従来どおり 展開 / プルダウン** (`Collapsible` は付けない)。
- **展開 (Buttons)**: 項目をインラインボタンで横並び。左右クリックの統一ジェスチャ (§1.1) はこのモード。
- **折りたたみ (Collapsible)**: ▶/▽ トグル。展開時は横並びボタン、畳むと隠す。
  **畳み状態を永続化** (`toolbar_<section>_collapsed: bool`)。
- **プルダウン (Dropdown) = ComboBox + アクションボタン (2026-06-20 方針確定)**:
  当初案の「自前 Area の行リスト + 行ごとの右クリック」は**採用しない** (ポップアップ開閉の自作が重く、
  行の右クリックが非発見的)。代わりに**標準 ComboBox で 1 項目を選び、セクション横のアクションボタンで
  操作する** (列/比率/ソート・現状の本棚で実証済みの形)。セクションごとのアクション数で形が変わる:
  - **お気に入り** (1 アクション=移動): ComboBox を**選ぶだけで移動** (select-to-trigger)、ボタン無し。
  - **タグ** (2 アクション): ComboBox でタグを 1 つ選ぶ + **[付与]** **[タグビュー]**。タグには「アクティブ」が
    無いので、コンボの選択タグを保持する**非永続の一時状態**を 1 つ持つ (既定 = 先頭のピン留めタグ)。
  - **本棚** (2 アクション): ComboBox で本を選ぶ + **[追加]** **[開く]** (≒ 現状の本棚)。
  - → プルダウンでは行の右クリックを使わない。左右クリックの統一ジェスチャは展開/折りたたみ専用。

## 4. 発見性 (左右の意味を覚えてもらう)

- **各項目ホバーのツールチップ**: 「左:開く ／ 右:追加」(本) / 「左:タグビュー ／ 右:付与」(タグ)。
  展開・折りたたみ・プルダウンの**全モード**で出す。最も確実な学習手段。
- **プルダウンを開いた先頭にヒント行**: 「左クリック:開く ／ 右クリック:追加」。
- 右クリックは非発見的なので、ツールバー端の小さな ⚙ の常設や初回ヒントで補う。

### 4.1 ポップアップ内右クリック (検証済み 2026-06-19: 動作 OK)
- **結論: 自前 `Area` (Foreground) + `Frame::popup` の行ボタンへの右クリックは
  `Response::secondary_clicked()` として正しく届き、左クリックを誤発火せず、Area も閉じない。**
  egui_kittest の headless スパイク (`Node::click_secondary()`) で確認:
  `primary=0 / secondary=1 / popup 描画継続`。スパイクは確認後に削除済み。
- したがって**プルダウンも自前 Area の行リストにすれば「左=安全 / 右=変更」を全表示形式
  (展開/折りたたみ/プルダウン) で統一できる**。当初のフォールバックは**不要**。
- **前提**: プルダウンは単一値 `ComboBox` ではなく**自前 `Area` で開閉を制御**する (§3 の方針どおり。
  stock `ComboBox` の自動 close 挙動には依存しない)。
- 旧フォールバック案 (各行に副アクションボタン) は不要だが、保険として記録だけ残す。

## 5. 環境設定ツールバーページの撤去

- §1.2 (右クリック) + §2 (順序) + §3 (表示形式) が揃えば、環境設定の
  ツールバーページ ([src/ui_dialogs/preferences/pages.rs](../src/ui_dialogs/preferences/pages.rs))
  は不要 → **撤去**する。
- **後方互換**: `show_toolbar_*` / `toolbar_*_display` / `toolbar_*_items` 等の設定値は**保持**
  (UI だけ移す)。リリース済み設定の値は壊さない。
- **残す最小機能**: 「既定に戻す (順序・表示・表示形式)」を ⚙ / 空き領域右クリックに置く。

## 6. 既存資産との接続

| 必要な処理 | 流用元 |
| --- | --- |
| 本へコピー追加 / 選択解決 | `add_grid_selection_to_active_book` / `books::append_pages` / `selection_target_indices` |
| タグ付与 (トグル) / タグビュー | `request_tag_toggle_for_selection` / `open_tag_view_for_tag` ([src/tag_ops.rs](../src/tag_ops.rs), [src/app.rs](../src/app.rs)) |
| お気に入り編集 / 本の管理 | `show_favorites_editor_dialog` / `draw_book_manager` / `draw_book_reorder` |
| 表示形式の dispatch | `ToolbarSectionDisplay` の `match` (列/比率/ソートで実装済み) |
| 右クリックメニュー idiom (checkbox を settings に束ねて save+repaint) | `draw_details_column_context_menu` + `response.context_menu` |
| 順序の永続 + ドラッグ並べ替え | `details_column_order` とその drag-reorder |
| 登録/付与状態の色表示 | `TagButtonState` (On/Mixed/Off) |

## 7. 他計画との関係

- **本棚ピン留め / 登録バッジ** ([compile-book-plan.md](compile-book-plan.md) §11): 本セクションが
  このモデルに乗る。§11.1 のジェスチャは **左=開く / 右=追加** に更新。§11.4 (本棚の
  折りたたみ/プルダウン) は本ドキュメントへ統合 (compile-book 側は pointer)。
- **ファイル名スタック** ([filename-stack-plan.md](filename-stack-plan.md)): スタックトグルは
  ツールバーの**モードトグル** (ピン項目セクションではない) として置く。「スタック選択 →
  ピン本へ追加」は**ピン本ボタンの右クリック**。
- **左右クリック規約の変更告知** ([version-highlights-plan.md](version-highlights-plan.md)):
  既存タグの左右入替など標準動作の変更は、更新後初回起動の「重要な変更点」画面で
  **display-only** に伝える (個別の移行ダイアログは設けない)。強制変更なので「新しい規約の説明 +
  カスタマイズは右クリック/⚙ から」を出すだけ。
- **着手順**: 本リファクタ (セクションモデル + 左右ジェスチャ + 右クリックカスタマイズ +
  ドラッグ並べ替え + 環境設定ページ撤去) を**一度に完成形**で入れ、その上に ②本棚ピン/バッジ・
  ①スタックを載せる。変更告知の仕組み (version-highlights) はこの refactor リリースで初使用。

## 8. 永続データへの影響

| 対象 | 状況 | 対応 |
| --- | --- | --- |
| `toolbar_section_order: Vec<ToolbarSectionId>` | 新規 | `#[serde(default)]` (空 = 既定順)。後方互換 |
| `toolbar_favorites_display` / `toolbar_tags_display` / `toolbar_bookshelf_display` | 新規 | `#[serde(default)]`、既定 展開 or 折りたたみ |
| `toolbar_<section>_collapsed` | 新規 | `#[serde(default)]` |
| 既存 `show_toolbar_*` / `toolbar_*_items` / `toolbar_*_display` | 保持 | 値は維持、UI のみ移動 |

新機能 (未リリース) のため**マイグレーション不要**。enum 変種追加
(`Collapsible` / `ToolbarSectionId`) は forward-only に留意 (旧バイナリへのダウングレード時のみ、
settings_db の quarantine 経路で吸収)。

## 9. テスト
- セクション順の永続 / ドラッグ並べ替え / 「既定に戻す」。
- **左=安全 / 右=変更**が全セクション・全表示形式で一致。タグの左右入替の回帰。
- プルダウン内の 2 動作 (右クリック、または §4.1 フォールバックの副ボタン)。
- 空き領域右クリックの表示 ON/OFF が `show_toolbar_*` と整合。
- 環境設定ページ撤去後も、全カスタマイズが右クリック / ⚙ から到達できる。

## 10. ドキュメント同時更新 (実装時)
- [spec.md](spec.md) (ツールバー設定の所在変更) / [architecture-overview.md](architecture-overview.md)
  (セクションモデル + 順序ストア) / htdocs マニュアル・製品ページ (右クリックカスタマイズと
  左右クリックの説明。内部用語を出さない方針)。
