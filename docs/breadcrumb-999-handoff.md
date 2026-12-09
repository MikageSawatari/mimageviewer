# §1.999 場所の階層ボタン 実装引き継ぎ

2026-12-08 / worktree `G:\home\mimageviewer-ui5150` / branch `fix-999-menu`。
正本 [設計 r9](breadcrumb-999-plan.md) に沿った実装を反映した。最新の依頼はstage 6の利用者決定「上へずらして全部見せる」。子の「短くしてスクロールする」規則を置き換えた。今回のコンパイル・テスト・PNG比較は共有runner待ち。

## 追補: 今夜はホイールだけ・Line入力を即時適用する最終形

2026-12-08 / branch `fix-999-tooltip-wheel`。統括の方針変更により、今回の修正はホイールだけに限定した。
**tooltipは今回外した。理由は、今夜のv5.15.0ではegui内部に触れないという統括の判断。**
統括がvendor差分とdetached計画書の追記を復元済み。本体の `menu_row_tooltip`、専用tooltipテスト、
未定義になった `Tooltip::for_enabled_in_popup`／`Memory::layer_id_at_for` の参照も撤去した。
行は既存の `.on_hover_text(path)` に戻した。tooltipのbacklogは統括が記録するため、この担当では編集しない。

### 追加修正5: 1ページ移動直後のEnter選択回帰

- 統括から前回のui_snapshot 302成功、warning gate OK、関連lib 237件中236成功・1失敗を受領。
  失敗は `breadcrumb_menus_line_wheel_leaves_no_tail_on_all_close_routes` の行選択後の件数検査で、
  そのログにはkindの出力がなかった。以下の修正後の実行結果ではない。
- ソースで「…」側のテストの食い違いを確認した。全祖先を走査してtempに残るrectを検索していたため、
  1ページ移動後も前passの中央にあった不可視行を選べる。現在のshow_rows範囲外の行は描かれず、
  そのIDへfocusを要求しても、その行のEnter handlerは実行されない。候補側は既に現在のrangeを使っていた。
- 両メニューとも現在の描画rangeと最新Response（interact rect／viewport clip）からポインタ下の行を選ぶ形へ統一。
  完全に見えるfocusableな行であること、Enter前のfocus所有を検査し、移動後の選択先がその行のパスと一致することを
  検査する。件数だけの期待より強めており、追加の待ちpassや製品コードの変更は入れていない。
- 同テスト内のassertへkind／closeを追加した。今回の変更は同テストと本記録のみ。
  runner filterは `address_breadcrumb::tests::breadcrumb_menus_line_wheel_leaves_no_tail_on_all_close_routes`。
  cargo・テスト・commitは未実行、vendorは変更しない。

### 再レビューP2: 軸変換と背面fixtureの修正（追加修正4）

- eguiの `always_scroll_the_only_direction` は既定false。従来の `x+y` は横wheelやShiftで横へ移った入力まで
  縦へ動かしていたので撤去した。`WheelState::on_wheel_event` と同じく、横modifierだけならy=0、
  縦modifierだけならy=x+y、両方または両方なしなら元のyを使う（既定は横Shift／縦Alt）。
  y=0のLineはrawから除かずeguiへ渡す。Point側の挙動は変更しない。
- 新規 `breadcrumb_menu_wheel_modifier_axes_match_egui_for_line_and_point`: 横／Shift／Alt／Shift+Altと
  x/y混在をLine・Pointで検査し、実offsetと、入力前hook後にも残るべきraw wheelの到達を確認する。
- 新規 `breadcrumb_menu_line_wheel_request_discard_does_not_apply_twice`: 実際に `request_discard` で2pass描画し、
  両passのoffsetが同じ1回分（3行）であること、その後45passも増えないことを検査する。
- 統括の前回runner結果を受領: ui_snapshot 302成功、warning gate OK（72）、関連lib 235件中233成功・2失敗。
  失敗は `breadcrumb_menus_hidden_with_pointer_move_preserve_fresh_background_wheel` と
  `breadcrumb_menus_line_wheel_leaves_no_tail_on_all_close_routes` の新しい背面入力の検査。
  以下はこの失敗への修正であり、今回の実行結果ではない。
- 原因は背景fixtureのauto-shrink。`ScrollArea::show_viewport_dyn` が返す `inner_rect` はbegin時の矩形だが、
  `Prepared::end` は既定auto-shrinkで横幅をラベルの内容幅へ縮めてwheelのhit判定をする。
  テストは縮小前の中央／右側を使っていたので、実際の背景ScrollAreaの外へ入力していた。
  閉鎖後のhookはpopup IDなしなら入力を変更せず、閉じたpopupのbodyも描かれないため、popup消費は通らない。
- fixtureの背景を `.auto_shrink([false, false])` にして、想定していた背景一覧の可視幅・高さとhit領域を一致させた。
  新入力が背景へ届いた時点のsmooth delta／raw wheelの存在と、背景hoverも追加検査する。
  期待はPoint 4pt／Lineのegui既定量のまま維持し、破棄や期待値の緩和は足していない。
- viewport変更の構造的修正についてレビュー担当・設計担当の合意を統括から受領し、
  `docs/detached-rework-plan.md` §11先頭へ記録した。vendorは変更しない。

### 実装

- `MenuWheelInput::input_hook` はROOT入力だけを扱う。前のROOT passで記録した各メニューの可視rect
  （scrollbar込み）・深さ・stride・offset・passを使い、batch末尾のinteract位置を含む最も深い対象を選ぶ。
  PointerMoved／PointerButtonを反映し、PointerGoneはeguiと同じくそのpassのinteract位置を消さない。
  popup ID／初期pointer／pass照合は既存のROOT明示APIを使い、hookから暗黙のMemoryやlayer判定は読まない。
  記録は同じroot popupに属する当該passのものだけを残し、帯のボタンで切り替えた前のsubmenuを宛先に混ぜない。
- 選んだ対象に向く非zoomのLineのうち軸変換後yが0以外のイベントをraw入力から取り除き、
  そのy×OS行数×stride（UINT_MAXなら可視1ページ）を
  pluginの1 pass限りの移動量へまとめる。0行ならイベントだけ取り除いて移動しない。
  OS値は必要なLine入力で `SPI_GETWHEELSCROLLLINES` を安価に問い合わせる。取得失敗時3行。
  `Cargo.toml` のwindows 0.61には必要な `Win32_UI_WindowsAndMessaging` が既にあり、変更不要。
- 宛先の `menu_scroll_area_with_offset` が自分宛ての移動を一度だけ受け取り、`vertical_scroll_offset` へ加算する。
  候補／再帰submenu／「…」の `MenuScrollState` にrevealやキー送りのoffset要求があれば、その位置を基点にする。
  要求なしなら前passの実offsetを基点にし、現在の内容高と表示高で範囲内へclampする。
  Lineを適用するときだけ、記録したScrollArea IDへ既存の `State::stop_vertical_scroll_motion()` を呼び、
  以前のキーreveal animationが新しい明示offsetを引き戻さないようにする（vendor変更なし）。
  履歴も同じ入口で適用する。未描画の宛先への移動は次の記録または次のROOT入力で捨て、pass照合でも再適用を防ぐ。
- 即時適用する縦Lineがegui入力の平滑化に入らないので、メニュー用の倍率を持つ `unprocessed_wheel_delta` は作らない。
  前実装の `show_owned_menu` 後・plugin `on_end_pass`・外部close検出時の `discard_pending_scroll` はすべて削除した。
  閉鎖の確定処理をAppの描画順へ追加する必要もなく、app.rs／update_phases.rsは変更していない。
- Point入力（その既存の平滑化残量を含む）、軸変換後y=0のLine、zoom修飾つき、メニュー外のwheelはeguiへそのまま渡す。
  既存の `consume_popup_wheel_input` による当該passの背面遮断は維持。一覧本体や他のScrollAreaは変更しない。
- 割り切り: 場所欄メニューに別layer（表示中に出たmodal等）が重なる場所のLine wheelもメニュー宛てとして扱う。

### 回帰とrunner引き継ぎ

以下はテスト定義で、今回のコンパイル／実行結果ではない。OS値は注入し、実際のoffsetで検査する。

- `breadcrumb_menu_line_wheel_uses_injected_rows_or_visible_page`: 0/1/3/7行とpage、7行はscrollbar上。
  入力passで全量が動き、45pass後もoffsetが変わらないことを追加検査。
- `breadcrumb_history_wheel_uses_os_rows_or_page_and_preserves_points`: 履歴の6行／page／Point。Lineの即時適用も検査。
- 維持: `breadcrumb_menu_point_wheel_is_independent_of_os_lines`、
  `breadcrumb_menu_line_wheel_uses_root_after_deferred_viewport_pass`、
  `breadcrumb_menu_line_wheel_uses_final_batch_pointer_before_or_after_wheel`、
  `breadcrumb_menu_page_wheel_uses_final_nested_target_for_whole_batch`、
  `breadcrumb_menu_line_wheel_only_scrolls_hovered_nested_menu`、
  `breadcrumb_overflow_line_wheel_uses_rows_and_keeps_point_input_in_mixed_batch`。
- 新規: `breadcrumb_menu_line_wheel_preserves_reveal_and_clamps`（reveal基点・上下端clamp）、
  `breadcrumb_history_line_wheel_cancels_pending_reveal_animation`（履歴のキーrevealからLineへの切替）、
  `breadcrumb_menu_line_wheel_overlapping_submenu_uses_deepest_target`（実際に重なる親子）、
  `breadcrumb_menus_hidden_with_pointer_move_preserve_fresh_background_wheel`（3メニュー×新wheelの有無。
  非表示・旧メニュー外への移動・新Lineを同じRawInputに置き、背面の移動0／egui既定量を検査）、
  `breadcrumb_menu_unshown_line_movement_is_not_replayed_after_reopen`（未適用の宛先消滅）、
  `breadcrumb_menu_zoom_wheel_stays_with_egui`（zoomを保ちメニューのoffsetは0）。
- 置換: `breadcrumb_menus_discard_page_wheel_tail_on_all_close_routes` →
  `breadcrumb_menus_line_wheel_leaves_no_tail_on_all_close_routes`。
  候補／祖先／履歴×選択／Esc／外側クリック／toggle／別メニュー／場所移動／帯非表示は維持。
  全pageの即時移動と入力状態コピーの残量0、閉鎖後の背面offset 0、新しいPoint入力の通過を検査する。
  `breadcrumb_menu_opt_ins_do_not_change_ordinary_menu_tooltips_or_wheel` →
  `breadcrumb_menu_wheel_does_not_change_ordinary_menu_wheel`（通常メニューはegui既定量）。
- 削除: `breadcrumb_menu_folder_tooltip_waits_for_delay_with_submenu_open`、
  `breadcrumb_menu_leaf_tooltip_after_leaving_open_sibling_submenu`、
  `breadcrumb_overflow_truncated_row_tooltip_has_no_default_popup_gate`、上記通常メニュー試験のtooltip部分と専用時刻helper。
  vendorの追加APIとmemory単体回帰は統括による復元で今回差分から外れている。

runner filterは本体 `address_breadcrumb::tests::` と `ui_history_field::breadcrumb_button_tests::`。
今回の担当変更は `src/ui_main/address_breadcrumb.rs`、`src/ui_history_field.rs`、本引き継ぎ、
`docs/coding-conventions.md` と `docs/detached-rework-plan.md` §11。vendor／PNG／backlogは編集しない。
cargo・ビルド・テスト・commitは依頼どおり未実行。前実装のrunner結果は新しい即時適用の成功証拠には使わない。
直接rustfmtとそのcheck、`git diff --check`、UIグリフ検査（危険グリフ0件）は確認済み。

## 追補: side_popupの行揃え／gapをegui既定へ戻す

- 統括からstage 6のegui section1999 2/2・egui-ime 36/36・関連lib 205/205・ui_snapshot 302（submenu_lightのみ変更）・warning gate成功を受領。PNGで判明した親子行の約7pxのずれと横gapを追加修正した。今回の差分の結果ではない。共有runner生成PNGは変更しない。
- `submenu_placement` はegui既定と同じmenu frameの半分だけ行anchorを縦へ広げてから、overflow分だけ上へずらす。横も行interact rect基準に戻し、親外枠／scrollbar幅を加えずnative gapをそのまま使う。親名を残す狭幅規則と全高上限、左右だけの配置は維持する。
- eguiに `section1999_side_popup_matches_native_row_alignment_and_gap`、本体に `breadcrumb_submenu_first_row_and_gap_match_native_in_scrolling_parent` を追加。overflowなしの先頭子行と親行の上端、および既定SubMenuとの横gap一致を1物理pixel以内で検査する。既存geometry検査の開始Yも既定の縦拡張へ追従し、少数行では行上端／gapの一致を追加した。cargo・PNG生成・commitは未実施。

## 追補: 子は左右だけに配置し、下端overflow分だけ上へずらす（stage 6）

- 統括からstage 5の関連lib 204件・ui_snapshot 302件・warning gate成功を受領。以下はその後の利用者決定による差分で、今回の検証／レビュー結果ではない。
- 子の内容高は共通 `menu_content_height`（行数×共通行高＋行間）、上限はviewport全高−frame上下余白。少数なら自然高、多数なら全高＋スクロール。外枠上端は親行のclip済みrect上端から始め、下端を超える量だけ上へずらす。幅／高さはその描画中の `MenuSize` で渡し、Area位置・pivot・保存状態からは導出しない。Pending採用後は既存layout差のrepaintで次passに反映し、一致後に止まる。
- 通常は親外枠の右、右に通常幅が入らなければ左。左右とも入らない狭幅時はviewport右端へ寄せ、親の名前開始列＋テキスト高1つ分を残すよう子の幅を縮める。名前先頭を見せつつ親行右側との重なりは許す。固定端と幅制限だけで同じ再帰規則を保てるため、この1規則を選んだ。待機／空メニューのラベルにもtruncateを付け、縮めた幅を押し広げない。
- `SubMenu::show` は既定でRIGHT_STARTからsymmetries＋MENU_ALIGNSへ移るため、そのままでは上下のalignが選ばれる。vendorにopt-in `SubMenu::side_popup(anchor, outer_width)` を追加し、呼び出し側の調整済みanchorと横幅だけでRIGHT_START／LEFT_STARTを選ぶ。古い記憶高で左右とも失敗する経路も除く。popupアンカーを上書きするだけで、hover／focus／keyboard／close／ownershipに使う元の行Responseは移動しない。clip外行のskipは維持する。
- 明示widthが保存済みwidthと1物理pixelを超えて異なるときだけeguiのsizing passを使い、古い幅が親名を覆うリサイズ途中の描画を見せない。新幅と一致すれば通常描画へ戻る。指定なしのSubMenuは変更なし。ローカル差分は `vendor/egui/PATCHES.md` と追跡済み `src/containers/menu.rs` に記録。`vendor/upstream-provenance.json`／`import-upstream.py` はpristine SHA-256 inventory／復元手順として変更しない（既存vendorコミットの方式に従う）。
- 更新／追加lib回帰: `breadcrumb_submenu_height_near_bottom_uses_native_placement_and_stabilizes` は2／4／20／60行で自然高・overflow分だけの移動・全高スクロールを検査。`breadcrumb_submenu_narrow_window_pins_right_and_preserves_name_start` は640ptと2種類の親位置で右端固定／実際の幅縮小／名前先頭の可視性、`breadcrumb_submenu_uses_left_side_when_right_has_no_room` は左だけが空く前提と左配置、900→860ptに縮めた後も古い記憶高に妨げられないこと、`breadcrumb_submenu_resize_while_open_recomputes_side_placement_and_stops_repainting` は1100×900→500×660で高さと幅の両方が縮むことを検査。各々viewport包含と8pass安定／repaint停止も確認する定義。既存P2／P3・clip・hover・キー・wheel回帰は残す。
- vendor回帰: `side_popup_tests::section1999_side_popup_keeps_hover_at_button`（popup anchorとhover行を離し、元の行hoverで開く）、`section1999_default_submenu_keeps_native_anchor`（opt-inなしの従来位置）。明示widthのsizing要求が止まることも検査する。
- 候補トップレベル・「…」・階層表示履歴の下向き配置／バー下端からの上限は維持。旧TextEdit履歴・snapshot fixture・PNG・backlogには触れていない。cargo・ビルド・テスト実行・製品起動・PNG生成・commitは未実施。共有runnerのfilterは `address_breadcrumb::tests::`、`ui_history_field::breadcrumb_button_tests::`、eguiは `side_popup_tests::`、snapshotは `folder_address_breadcrumb`。
- 直接rustfmt／`git diff --check`／`python scripts/check_ui_glyphs.py`（dangerous glyph 0件）を確認。コンパイル・テスト・画像結果は未確認。

以下は当時の経緯。stage 5の子の高さ／狭幅規則は上記stage 6で置き換える。

## 追補: 配置の組み合わせを減らし、全メニューの予算をアンカーだけから求める（stage 5）

- 利用者から独立レビューround 2（ACCEPT WITH CHANGES、P2 1件）を受領。bottom pivotでもRIGHT_END／LEFT_ENDとTOP_START／TOP_ENDは実アンカーが異なり、下端を一律に使う上向き予算が壊れる。align別の分岐は足さず、下記単一規則へ置き換えた。今回の差分のレビュー結果ではない。
- `MenuAnchor` enum、pivot判定、AreaState／UiStack／配置済みArea位置の参照を製品の高さ計算から削除。共通 `menu_height_below_anchor` が `viewport下端−アンカーY−frame上下余白`（下限0）を計算する。トップレベルはボタン下端＋gap（現行gap 0）、サブメニューは渡すclip済み行rectの上端。呼び出し側が計算したfloatの上限を `draw_directory`／`begin`／`menu_scroll_area` へ渡す。行数からの正確な内容高・少数行の自然高は維持する。
- 下端近くの子は短くなってスクロールする。これは利用者の「開いた行の位置から下端まで」の規則。サブメニューのalignはegui既定のままで、左右に収まればRIGHT_START／LEFT_STARTの縦方向へ収まる。両側とも狭ければTOP等の代替を選び、代替も入らなければ既定をviewport内へconstrainするため親に重なる可能性は残る。独自の再配置や上向きの固定点は作らない。
- 旧「Areaのサイズ差」からのrepaintは撤去し、ScrollAreaのsizing helperは純粋な構築処理に戻した。Pending→Readyの成長やリサイズ後の割当変更には次のlayoutが必要なため、共通 `layout_menu_contents` で描画前のavailable heightと描画後の実使用高が1物理pixelを超えて異なる間だけrepaintする。予算はこの値から計算しない。新しい割当が使用高と一致すれば要求は止まり、保存状態・retry・入力の再実行は足さない。空履歴のstatus labelも同じ処理で、行数による例外は不要になった。
- 既存 `breadcrumb_submenu_height_near_bottom_uses_native_placement_and_stabilizes` は上向き予算ではなく行上端から下端までの短い予算へ更新。候補／「…」／履歴の既存360pt試験は開いたまま500×240へ縮小する検査を追加し、サブメニューを含む安定性helperは8passすべてで `ctx.has_requested_repaint() == false` も検査する。
- 新規: `breadcrumb_submenu_narrow_window_uses_row_budget_without_covering_its_row`（640×900、行が下端付近、両側の幅不足を前提として明示、親行非重複・viewport包含・8pass安定／repaint停止）。`breadcrumb_submenu_resize_while_open_recomputes_row_budget_and_stops_repainting`（1100×900→640×660、開いたまま予算縮小・親行非重複・安定／停止）。`breadcrumb_menu_pending_adoption_requests_layout_then_stops_repainting`（待機中は停止、採用passは次layout要求、成長後は停止）。UIスレッドの列挙0回・既存のキー／hover／stride回帰は維持。
- 製品とテストは `src/ui_main/address_breadcrumb.rs`／`src/ui_history_field.rs`、文書は設計／本引き継ぎを変更。snapshot fixture・PNG・vendor・backlogは触らない。cargo・ビルド・テスト実行・製品起動・PNG生成・commitは未実施。共有runnerのfilterは `address_breadcrumb::tests::`、`ui_history_field::breadcrumb_button_tests::`、snapshotは `folder_address_breadcrumb`。
- 実装側では直接rustfmt／`git diff --check` と `python scripts/check_ui_glyphs.py`（dangerous glyph 0件）まで確認。コンパイル・追加テスト・画像の結果は未確認。

以下のstage 4記録は当時の経緯。上向きpivotに基づく予算はstage 5で廃止し、上記の単一規則を正本とする。

## 追補: 初回Readyでも親メニューはバーの下へ配置する（stage 4 追加修正）

- 統括から前回stage 4の関連lib 198件・ui_snapshot 302件（更新指定あり、menu_light／submenu_light／新menu_large_light）・warning gate成功を受領。更新済みsubmenu PNGで親候補がy=0へ移りバーを覆うことを確認した。今回の追加修正後の結果ではない。統括生成のPNGには触れていない。
- 原因は `get_best_align` が仮400pxでは下に収まらない親メニューを既定の別alignへ移し、前回の「bottom pivotなら全viewport高」の計算がその配置を固定していたこと。候補・「…」・階層表示履歴を通す `show_owned_menu` に、`align(BOTTOM_START).align_alternatives(&[BOTTOM_END])` を指定した。
- 共通 `menu_scroll_area` へ描画中の `MenuAnchor` を渡す。トップレベルは実ボタン下端からviewport下端までから上下frame余白を引き、初回Areaがconstrainされた仮位置を高さ予算に使わない。次passはその高さが下向きalignに収まる。アンカーは引数だけで、保存する位置状態や独自の位置補正は足していない。
- サブメニューのalign候補はegui既定のまま。上向きpivotの上限を「viewport上端〜実アンカー行下端−上下frame余白」へ変更し、前回の全viewport高ルールを廃止した。アンカー下端には `SubMenu::show` と同じ縦方向のframe拡張を含める。多い行数でもこの上向きalignに収まるので、eguiは再評価後も自身のアンカー下端に留められ、Area constrainでその行を越えて移す必要がなくなる。内容が短く既定配置に収まればeguiは既定を選ぶ。
- 追加テスト: `breadcrumb_menu_ready_in_short_window_stays_below_bar_for_eight_passes`、`breadcrumb_overflow_ready_in_short_window_stays_below_bar_for_eight_passes`、`ui_history_field::breadcrumb_button_tests::breadcrumb_history_ready_in_short_window_stays_below_bar_for_eight_passes`。各360pt窓で初回から多数行、実クリックで開き、上端がバー下端・内容下端がviewport下端−frame余白、外枠のviewport包含、8passの矩形不変を検査する。候補／「…」はUI列挙0回も維持。
- 既存の高さ／下端配置テストは残し、新仕様の幾何へ追従。下端近くの少数4行でも下の空間が不足すればスクロールを期待し、上向きサブメニューはpivot Maxを前提として実アンカー下端への一致と8pass安定性を検査する。P2／P3・hover・キー・行高・wheelの既存条件は変更しない。修正は製品2ファイルと本設計／引き継ぎ。旧TextEdit履歴・vendor・backlog・snapshot fixtureは変更していない。
- cargo・ビルド・テスト実行・製品起動・PNG生成・commitは未実施。対象filterは `address_breadcrumb::tests::` と `ui_history_field::breadcrumb_button_tests::`、snapshotは `folder_address_breadcrumb`。共有runnerで追加修正の再検証が必要。
- 追加修正に直接rustfmt、`git diff --check`、`python scripts/check_ui_glyphs.py` を実行。いずれも成功し、dangerous glyphは0件。

## 追補: 初回↓の可視性・祖先属性・viewport下端までの高さ（stage 4）

- 統括から HEAD `2821e4f0c` の関連lib 194件・ui_snapshot 301件・warning gate成功、利用者の外観承認を受領。独立レビュー（Sol xhigh、`016fbfe7e..2821e4f0c`）の ACCEPT WITH CHANGES、P2（末尾表示から初回↓で不可視行へ入る）とP3（祖先項目の不要なtoggle属性）への対応。これは今回の差分の検証／レビュー結果ではない。
- P2の原因は、hoverをclipしても、eguiの初回↓の候補一覧へ完全に隠れたoverscan行を登録していたこと。共通 `menu_row` はその行を `Sense::hover()` にしてfocusを登録せず、残ったfocusも解放する。可視行だけを候補にする方式を選び、初回進入用の状態は増やさない。候補・再帰サブメニュー・「…」で共有。表示端のキー送りと採用時current revealは既存の経路を保つ。
- P3は共通行の選択属性を `Option<bool>` にし、候補は `Some(selected)`、祖先は `None` にした。祖先の `WidgetInfo::labeled` と候補のselected属性を分け、既存クリック試験で祖先に `Toggled` がないことも検査する。
- 共通 `menu_scroll_area` は60%上限を廃止。内容高の正確な式はそのまま、内容開始Yからviewport下端までの残り高を使い、popup frameの下padding／strokeを小さな余白として残す。候補・再帰サブメニュー・「…」・階層表示履歴すべてに適用。旧TextEdit履歴は独立した描画経路で共有helperを呼ばないので変更しない。端数行を切り捨てず、最後の可視行が途中で切れることを許す。
- 当初のstage 4は上向きbottom pivotで上下frameを除くviewport全高を上限にしたが、初回Readyの親メニューがバーを覆うため、上の追加修正で廃止した。現在のalign／アンカー上限は追加修正の規則が正本。独自の移動・新しい保存状態・入力を再実行するdiscardは使わず、必要なサイズ差の間はrepaintで次passへ進める。
- 追加handler試験: `breadcrumb_menu_first_down_at_end_enters_a_visible_row_then_right_and_enter` / `breadcrumb_submenu_first_down_at_end_enters_a_visible_row_then_right_and_enter`。未フォーカス・末尾scroll・clip上方のoverscanを前提として、最初の↓の可視性、→でleafへfocus、←で親へ戻ること、Enterの移動先と全popup閉鎖、UI列挙0回を検査する。
- 追加geometry試験: `breadcrumb_menu_height_fits_content_or_viewport_and_stabilizes_near_bottom`（140.5／900pt、多数／4件、下端付近も含む）と `breadcrumb_submenu_height_near_bottom_uses_native_placement_and_stabilizes`。`ScrollLayout` でcontentとviewport、frame上下余白、viewport内への包含、下端到達、部分行、8passの矩形不変を検査する。stage 2の `breadcrumb_menu_pending_to_many_rows_grows_to_max_height` / `breadcrumb_overflow_many_rows_in_tall_window_reaches_max_height` / `ui_history_field::breadcrumb_button_tests::breadcrumb_history_many_rows_in_tall_window_reaches_max_height` は、他の条件を残し高さ期待だけを新仕様へ更新した。4行の厳密な収容・既存のhover-through／可視部分hover回帰は弱めていない。
- snapshot追加: `folder_address_breadcrumb_menu_large_light`（1100×900、alpha／beta／book.zip／doc.pdf＋60フォルダ）。既存fixtureの行数だけを増やし、Readyと子listingを注入、pointerなし・animation 0で描く。既存の `folder_address_breadcrumb_menu_light` と `folder_address_breadcrumb_submenu_light` もメニュー高さの変更が見込まれる。バーだけの3枚は変更意図なし。PNGは生成していない。
- `src/ui_main/address_breadcrumb.rs`、`src/ui_history_field.rs`、`src/lib.rs`、`tests/ui_snapshot.rs` と設計／引き継ぎ／snapshot方針を変更。マニュアルの場所欄説明には高さの数値指定がないため変更せず、backlog・vendorも未変更。cargo・ビルド・製品起動・commit・PNG生成は利用者指定により未実施。共有runnerの対象filterは `address_breadcrumb::tests::`、`ui_history_field::breadcrumb_button_tests::`、`ui_snapshot` の `folder_address_breadcrumb`。
- 実装側の確認は直接rustfmt、`git diff --check`、`python scripts/check_ui_glyphs.py`（dangerous glyph 0件）まで。コンパイル・テスト結果、サイズの実描画での収束、明暗のPNG比較は共有runnerで未確認。

## 追補: stage 3b の中央揃え・三角形・開いたセルの配色

- 統括から前回差分の関連lib 193件成功、`UPDATE_SNAPSHOTS=1` のui_snapshot 301件成功・変更PNGは階層表示5枚のみ、warning gate成功と受領。更新PNGと4倍の拡大画像で指摘された表示を確認した。以下の追加修正後の結果ではない。統括が更新した5枚はそのまま保持し、こちらでは生成・更新しない。
- 文字はgalleyの行ボックスでなく実字形の `mesh_bounds` の中心をセル中央へ揃える。fontのdescent／leading／tweakにより行ボックスの上へ偏っていた見た目を、帯と候補行の共通配置helperで修正した。文字位置は物理pixelへ丸め、幅・行高・入力の矩形は変えない。
- 帯・履歴・現在地マーカー・サブメニュー印を同じ三角形helperに接続したまま、長辺を実テキスト行高の約40%（通常は約8pt、セル内に収まる上限付き）から計算。向きに応じて共通の長辺／奥行きを使い、サイズとboundsを物理pixelへ揃える。固定4〜6ptの小さな印を拡大し、いずれもセル／行中央へ配置する。
- 開いたセルはpressed状態だけactive、open状態はhoveredのweak_bg_fill／文字色を使う。Light／Darkと標準／強い文字contrastのpalette・4.5以上の文字contrastを検査するheadless回帰を追加。既存の100〜200%の帯geometry回帰は実text meshと三角形boundsの縦中央・共通サイズ・pixel整列も検査し、候補行でも文字と左右の印の軸を検査する。
- `python scripts/check_ui_glyphs.py` は成功（dangerous glyph 0件）、直接rustfmtと `git diff --check` も成功。cargo・PNG生成・commitは未実施。追加修正のテストと明暗の画像再確認は共有runner待ち。既存の操作・幅計算・ScrollArea sizing・owner・選択属性は変更しない。

## 追補: 帯とメニューを詰める外観調整（stage 3b）

- 利用者指定のZipPla参照画像と現行PNGを確認。名前・14ptの矢印・「…」・入力域・14ptの履歴を隙間なく並べ、通常toolbar controlの実テキスト／paddingを含む共通高さに揃える。テーマ由来の背景・hover／pressed色、1 / pixels_per_pointの区切り線を使い、矢印は閉時右／開時下の小さなpolygonへ変更した。
- `address_breadcrumb.rs` に帯cellと固定高のメニュー行painterを置く。`menu_row_height` はgalley＋上下1pt、共通menu_configは行間0とし、ScrollAreaの行数計算・実配置・採用時reveal・キー移動が同じstrideを使う。現在地は左12pt列のマーカーとstrong文字色（太字familyがないため）で示し、全面選択色を除く。hover／focusの塗りとfocus枠は残し、Buttonのrole・selected・既存labelを保持する。
- `ui_history_field::show_button` だけ小さい描画三角形の帯末尾cellへ変更。旧 `show_singleline` のTextEdit suffixは別widgetであり、22ptの幅・文字・見た目を維持する。`ui_main.rs`・`ui_toolbar_layout.rs` と純粋fixtureの階層表示分岐は、履歴14ptと隙間0を幅予約にも反映。入力開始、MainPopup、列挙／取消、click／Enter／Right、clip境界、wheel、60%上限の処理は維持する。
- 変更予定PNGは `folder_address_breadcrumb_light`、`folder_address_breadcrumb_history_light` / `_dark`、`folder_address_breadcrumb_menu_light`、`folder_address_breadcrumb_submenu_light` の既存5枚。帯・矢印・行高／行間・現在地印が変わる。`folder_toolbar_*` のpure fixtureは旧TextEdit rendererを使うため差分を想定しない。`folder_address_history_light`、`search_history_popup_*`、常設検索欄の履歴画像も別経路で変更対象外。
- 追加headless回帰は `breadcrumb_strip_cells_touch_and_share_toolbar_height_at_fractional_scales`（通常／overflow、100〜200%の隣接・同高・包含・履歴幅）と `breadcrumb_current_menu_row_keeps_selected_state_marker_hover_and_focus`。既存のfractional stride試験は新しい候補行と履歴Buttonの実配置を検査する形へ追従し、期待は維持。実toolbarのminimum幅のfixtureも新しい履歴幅へ追従した。
- `python scripts/check_ui_glyphs.py` は成功（dangerous glyph 0件）。cargo・製品起動・確認用build・PNG生成・commitは利用者の指示により未実施。共通filterの関連libとintegration `test(ui_snapshot::folder_address_breadcrumb_)` を共有runnerへ引き継ぎ、5枚を更新・目視・更新指定なしで比較する。マニュアルは操作説明のみで旧装飾を指定していないため変更していない。backlogは変更しない。

## 追補: 外観変更前の snapshot fixture（stage 3a）

- 統括から stage 2 の `c67e7b8d5` は関連107/107成功・warning gate成功と受領。stage 3a では既存の製品描画を変更せず、純粋fixtureとsnapshot定義だけを追加した。
- `folder_address_breadcrumb_history_light` / `folder_address_breadcrumb_history_dark`（560×100）は `C:\Pictures\旅行\2026` と右側の履歴▼。`address_input` に実際の階層rendererと履歴rendererを、製品と同じ幅予約・間隔で置く。既存の履歴なし `folder_address_breadcrumb_light` は維持する。
- `folder_address_breadcrumb_menu_light` / `folder_address_breadcrumb_submenu_light`（1093×360）は shelf ▶ の実popupに alpha・beta（次の階層＝現在地）・book.zip・doc.pdf・追加12フォルダを注入する。全フォルダの Ready listing を用意し、UIからworkerや実ファイルへの列挙は起こさない。子の leaf.zip はharnessでalphaへfocus＋Rightを送り開く。
- 上記メニューはポインターなし、fixtureだけanimation_time 0、初期8＋追加passで sizing と配置を安定させる。バーの履歴suffixの右側配置、候補文字列・scrollbar・子の表示、追加pass後の位置不変も検査する。公開入口は `draw_address_breadcrumb_history_snapshot_fixture` と `draw_address_breadcrumb_menu_snapshot_fixture`。
- PNG生成・cargo・commit・実機確認は未実施。共有 runner が `UPDATE_SNAPSHOTS=1` で上記4名を生成し、目視と更新指定なしの比較を行う。フィルタは integration の `test(ui_snapshot::folder_address_breadcrumb_)`。今回のsnapshotは外観の記録で、stage 2 のスクロール／入力回帰を代替しない。

## 追補: メニュー高さと clip 外行の hover（stage 2）

- 統括から受領した修正前 `801bfbc97` の共有 runner 結果は46件中40成功・6失敗。Pending → Ready の4件／60件は viewport 64px、「…」と階層表示履歴は386px（期待600px）、再オープン／場所変更後の再オープンは▶上のポインターで子一覧が描かれた。可視行／部分可視行への hover の guard は成功。これは今回の修正後の検証結果ではない。
- stage 2 初回差分の統括 runner 結果は106件中105成功・warning gate 72件成功。残る4行テストは viewport 92.2px に対して実行配置93pxで失敗。他の新規5件は成功。以下の行高修正後の結果は未確認。
- 原因は、Popup の初回 sizing pass で Area が Pending の1行または既定400pxの高さを記憶し、ScrollArea の available height がそれに制約されること。`address_breadcrumb::menu_scroll_area` に行数・行高・行間からの content height 計算を集約し、`min_scrolled_height = min(content height, content_rect.height() * 0.6)` を指定する。候補とサブメニュー・「…」・階層表示履歴が共有し、採用後の pass で必要な高さへ広がる。
- 残る差は行間の変更ではなく、`text_style_height` の GUI グリッド丸めの font metric と、epaint `galley_from_rows` の物理ピクセル丸めの差。約20.8125ptで見積もっても Button の galley は21ptになり、4行＋行間は92.25ptではなく93ptを占める。共通 `menu_row_height` で Button と同じ Body fallback の galley を測り、それ以上の GUI グリッド単位の行枠を確保する。候補／「…」の show_rows・ボタン配置・採用時 offset・キー移動が同じ行高を使い、履歴は等幅指定も測定へ渡して Button の min_size に反映する。総高への余白追加や既存テストの緩和はしない。
- `SubMenu::show` は raw rect の hover 判定を使い、`show_rows` が clip より上に配置する overscan 行も対象にしていた。渡す Response の複製の `rect` / `interact_rect` を viewport の `ui.clip_rect()` と交差させ、完全に clip 外の行は呼ばない。開いた子の行が wheel で完全に表示外へ出ると、その子も閉じる。元の Response によるフォーカス・→・Enter／クリック移動は維持する。
- auto_shrink・幅・wheel 消費・キーボードの表示端越え・採用時の current reveal は維持。旧 TextEdit の履歴は独立の Area／高さ制限で描く別経路なので変更していない。vendor・テストの期待・`next-release-backlog.md` は変更しない。
- 今回のコンパイル・テスト・実機確認は未実施。cargo・commit は利用者の指示に従って実行せず、既存の関連 filter（`ui_main::address_breadcrumb::tests::` と `ui_history_field::` を含む）で共有 runner へ引き継ぐ。
- 追加回帰 `ui_main::address_breadcrumb::tests::breadcrumb_menu_row_stride_matches_buttons_at_fractional_scales` は100／125／150／175／200%と通常／等幅文字で実 Button の行高・top 間隔・viewport 内への包含を検査する。これも実行待ち。

## 追補: keyboard owner fix round 4（開く pass の引き渡し）

利用者から報告された `6a4e73f61` の共有 runner 結果は、lib 23,993件のうち既知の §1.418 folder_manual_order 以外成功、snapshot・egui-ime・warning gate も成功。これは修正前の結果であり、以下の差分は未コンパイル・未テスト。§1.418 は変更していない。

### 原因と処理順（ソース確認）

| 順序 | 入口・根拠 | 開くクリックとキーが同じバッチの場合 |
| --- | --- | --- |
| 1 | `src/app.rs:107197` → `input_update_begin`（`src/app/update_phases.rs:82`） | toolbar 前に初期 owner を cache。開く前は通常 ApplicationShortcut(Main) |
| 2 | `src/app.rs:107258` → `input_begin_key_frame`（同 `92`）、Everything 拒否通知 | この時点の owner で先にキーを消費・拒否通知できる。今回の引き渡しは遡及しない |
| 3 | `src/app.rs:107371` → `input_root_keyboard`、clipboard（`src/app/update_phases.rs:2571`）、`handle_keyboard`（同 `2579`） | 一覧の矢印・GridOpenSelected・回転等の通常キー・Undo／Redo と clipboard は toolbar 前に処理される。そこで成立した操作は取り消さない |
| 4 | `src/app.rs:107858` → `render_toolbar` | 候補・「…」・階層表示の場所履歴を開く。今回ここで既存 cache を MainPopup へ引き渡す |
| 5 | `src/app.rs:107895` → `input_main_grid_shortcuts` | F12、GlobalOpenFolder、チェック、検索、結合、Everything dispatch 等は引き渡し後の owner を読む |
| 6 | `src/app.rs:107976` → `handle_delete_key` | `pressed_action` の共通 keymap 投影も同じ MainPopup を読む |

元の問題は順序4の後も cache が順序1の ApplicationShortcut のまま残ったこと。入力バッチのイベント順を UI 全体で並べ替える変更は行わない。したがって新しく開くバッチについて、順序2・3の操作まで一律に止まるとは主張しない。既に開いていたメニューは pass 開始時から専用 retained ID で MainPopup となり、先行処理も既存 owner に従って拒否される。
root handler が返した `keyboard_nav` は保持されて後段の `post_render_main_navigation` で適用されるため、引き渡し後に適用される先行操作もあり得る。今回止めるのは引き渡し後の新しいキー受理で、先行して受理済みの要求の取り消しではない。

旧履歴（`144307c3b^`）も toolbar の `ui_history_field::show_singleline` で初めて開閉と focus_requested を返し（旧 `src/ui_history_field.rs:358` 以降）、その後に `claim_pending_text_input_focus` を作っていた（旧 `src/ui_main.rs:19400` 付近）。共有 keymap の `owns_pending_focus` が後続の操作を止める一方、toolbar 前の root handler／clipboard 等は既に実行済みで、この先行処理の順序は同じだった。今回の MainPopup 引き渡しは新しいメニューにも同じ「開いた後の保護」を成立させる。

### 修正と所有の寿命

- `src/ui_main/address_breadcrumb.rs`: 候補・「…」と階層表示履歴が共通の `show_owned_menu` を通る。vendor の `Popup::show` は open command 適用後に content closure を呼ぶため、その先頭で一度の所有遷移を行う。メニュー内容や submenu、Esc、wheel は従来の処理を使う。
- `src/ui_history_field.rs`: §1.999 の `show_button` だけ上記入口へ接続。旧 TextEdit 履歴や既存 popup は変更しない。
- `src/keyboard_input.rs`: `claim_main_popup_for_pass` が同じ pass cache だけを更新。ROOT の専用 main 描画入口からのみ呼び、Modal／TextInput（全 phase）／既存 MainPopup は維持。他 surface の ApplicationShortcut も維持。cache のない単独 widget では owner を推測しない。保存 flag／registry／入口別 guard は追加しない。
- 閉じたときに cache を戻さない。open＋Esc や選択＋キーで同じ pass に閉じても、その後の shortcut／Delete は保護する。cache は既存の cumulative pass 番号で失効し、次 pass の初期 snapshot が保持中 ID から判定し直す。submenu と専用 ID の分類、Modal > TextInput > MainPopup > FocusedUi の順序は維持。
- `src/app/tests/address_breadcrumb_tests.rs`: fixture の「開く前まで」を取り出し、開くクリック＋キーを同じ RawInput に入れるテストを追加。既存 fixture の開閉・未フォーカス化・期待は維持。
- `docs/breadcrumb-999-plan.md`、`docs/keymap-spec.md`、本書を更新。既存 main popup／閲覧側の規則・永続データ・UI 文言は変更しない。

### 追加テスト（完全名）

- `app::tests::address_breadcrumb_tests::breadcrumb_opening_click_claims_same_batch_f12_delete_and_grid_shortcuts`: 候補・「…」・階層表示履歴 × F12／Delete／Ctrl+A の9通り。割り当てが存在することを確認し、開く後の空 pass を挟まず、action probe の非発火、選択・場所・世代・チェック・別窓設定の不変、削除確認／削除 pending／fullscreen の非成立を検査。Esc 後の通常チェック再開も検査する。
- `app::tests::address_breadcrumb_tests::breadcrumb_open_and_escape_same_batch_releases_owner_next_pass`: 3種類に開くクリック＋Esc＋Delete を同一バッチで送り、閉鎖、非 dispatch、状態不変、次 pass の MainPopup 非継承と Ctrl+A の再開を検査。
- `app::tests::address_breadcrumb_tests::breadcrumb_history_pick_and_key_same_batch_releases_owner_next_pass`: 履歴で実際に行を選び、Enter＋Delete＋Ctrl+A を同一バッチで送り、履歴移動の成立と背面非 dispatch、閉鎖後の MainPopup 非継承を検査。
- `keyboard_input::tests::main_popup_open_transition_preserves_priority_and_expires_next_pass`: Modal・4種類の TextInput phase・Fullscreen ApplicationShortcut・欠落 cache は維持し、Main ApplicationShortcut／FocusedUi／Unclaimed は MainPopup へ遷移すること、冪等性と次 pass への非継承を検査。

以前の Ctrl+O／Delete／Grid handler 回帰、検索の context menu＋Enter、既存「ファイル」メニューの操作、main_drop／facet の入力回帰、3件の fullscreen popup 回帰は変更していない。

### runner filter とローカル確認

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(keyboard_input::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::address_breadcrumb::tests::) | test(ui_history_field::) | test(app::main_drop::tests::) | test(app::tests::facet_835::ranges::) | test(app::tests::search_submit::) | test(app::pinned_search::) | test(global_search_ui::everything::shortcut::tests::) | test(app::tests::edit_history_1681::) | test(app::tests::typing::) | test(app::gamepad_input::overview_viewer_chrome_tests::) | test(ui_fullscreen::front_popup_input_tests::) | test(ui_fullscreen::page_turn::input_regression_tests::root_897::)'

cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
```

続いて共有 runner の lib full と warning gate。ローカルでは変更 Rust 4ファイルへの直接 `rustfmt --edition 2024` と `git diff --check` が成功。vendor の `Popup::show`（open 適用→content→閉鎖）、`Context::end_pass`（pass 番号加算）と、使用する公開 API を照合した。cargo・製品 exe・commit・ブランチ操作は実行していない。今回の差分のテスト／warning gate 結果は未確認。

## 追補: keyboard owner fix round 3（HEAD 078696c70）

設計担当から lib full 23,990件中8件失敗、warning gate は成功との結果を受領した。内訳は既知の §1.418 が1件、main_drop と facet の TextInput 所有が6件、結合のテスト設定が1件。§1.418 は指示どおり変更していない。以下は今回のソース修正と定義したテストの記録であり、修正後の実行結果ではない。

### 分類と所有順序

- `src/ui_main/address_breadcrumb.rs::owns_root_popup` が、ROOT の retained popup ID が §1.999 の所有するものかを一箇所で判定する。候補の ID は `("address_breadcrumb_children_popup", path)`、祖先は `"address_breadcrumb_overflow_popup"`、階層表示の場所履歴は `folder_address_input` に `"address_breadcrumb_history_popup"` を付けた専用 ID。既存の top menu・toolbar dropdown・facet／色・検索条件・入力欄 context menu の自動 ID とは別。
- 専用 ID を明示するため、該当する3種類だけ `Popup::menu(&response).id(...)` を使う。従来と同じ Button、MenuConfig の style／close behavior、popup visuals helper と egui の submenu・keyboard 処理を維持する。通常の既存メニューは描画コードを変更しない。
- 候補の照合には既存 `BreadcrumbListings.by_dir` の要求 path を使う。UI で列挙・syscall は行わず、新しい owner flag／ID registry／App field は追加しない。「…」と場所履歴には列挙状態は不要。
- egui の `SubMenu` は `.open(is_open)` で子を描き、Memory の retained ID を子へ置き換えない（`vendor/egui/src/containers/menu.rs` の `SubMenu::show`）。保持される親メニューの専用 ID で submenu 全体を覆う。実際に→で子を開いた後にも ROOT の retained ID が同じであることを既存回帰へ追加検査した。
- snapshot の一時入力は `egui_popup_open` から `breadcrumb_popup_open` へ改名し、上記の所有判定だけを渡す。pass cache は引き続き一つの KeyboardOwner だけを保存する。
- 決定順は **Modal → TextInput（Focused／PendingFocus／FocusRecovery／ImeComposing）→ MainPopup → FocusedUi → ApplicationShortcut／Unclaimed**。フォーカス中の欄自身の Enter は TextInput が持つため、`text_input_owns_submit` と tag submit が MainPopup として拒否しなくなる。既存の TextInput 各 phase の保護／復帰規則は変更しない。
- MainPopup は FocusedUi より優先する。FocusedUi は旧 main 投影で raw 一覧キーを許可するため、メニュー行に focus が移った途端に一覧の矢印処理を再開させないため。部品内の矢印・Enter・Esc のイベントは消費せず、従来どおり egui が扱う。

**既存 popup の操作は制限しない。** 前回追補の「全 main popup で Ctrl+O・Delete・Undo 等を止める」は撤回し、上部メニュー・toolbar dropdown・filter・入力欄 context menu 等は §1.999 前の規則へ戻す。旧アドレス履歴は従来の独自 Area と TextInput／予約契約のまま。Fullscreen・detached・ROOT embedded viewer は専用所有判定／MainPopup の scope から除外し、既存 navigation 制限・SeekStripPopup の early return は変更していない。

### 失敗への対応と追加したテスト

- main_drop の1件と facet の5件は、無関係の popup を MainPopup にし、TextInput より優先した同じ原因。対象 ID の限定と順序の修正で対応し、既存テストの期待は変更していない。
- `breadcrumb_popups_block_independent_global_delete_and_grid_shortcut_entries` の結合2操作は、テストの ini 名が実際の `grid_combine_selection`／`grid_combine_reopen` と異なっていた。`KeymapSettings::set_override_chords` → `Keymap::from_settings` の型付き設定へ修正。binding 一致・action 非発火・状態不変・Esc 後の再開の期待は維持。
- 新規 `app::tests::address_breadcrumb_tests::existing_file_menu_preserves_unfocused_open_folder_and_delete_shortcuts`: 実 App で既存「ファイル」を pointer で開き、未フォーカス状態でも MainPopup に分類しないことを確認。Ctrl+O が GlobalOpenFolder を配送して場所ダイアログを開くこと、Delete が GridDelete を配送して既存の削除確認だけを要求することを別 fixture で検査する。これは §1.999 前の結果を保つ検査で、実削除はしない。
- 新規 `app::tests::address_breadcrumb_tests::focused_search_context_menu_preserves_enter_submit_in_real_app_frames`: 一時／固定の Local・Container・Metadata・Everything とタグ検索の9通り。実欄の右クリックで context menu を開き、欄の focus と TextInput owner を保ったまま Enter を配送。確定／claim の境界へ対象 widget が1回だけ届き、GridOpenSelected が発火しないことを検査する。Everything の空 query は実際の拒否結果も検査する。検索の自動更新や単なる focus loss を成功扱いにしないよう、既存 typing probe に確定 widget の観測を追加した（cfg(test) のみ）。
- 新規 `ui_main::address_breadcrumb::tests::breadcrumb_popup_owner_excludes_other_retained_popups`: 専用3種と無関係の top／toolbar／field context menu ID を照合し、閉鎖後の不所有も検査。
- 変更 `ui_main::address_breadcrumb::tests::breadcrumb_menu_right_arrow_opens_submenu_and_leaf_click_closes_chain`: submenu を開いても retained ID と所有が親のまま、選択後は不所有であることを追加。
- 変更 `keyboard_input::tests::main_popup_claim_is_scoped_and_blocks_all_shortcut_projections`: メニュー行の FocusedUi には優先する一方、4種類すべての TextInput phase が MainPopup に優先することを検査。scope／各 permit の検査は維持。
- 既存 `app::tests::address_breadcrumb_tests::breadcrumb_popups_keep_arrow_keys_out_of_grid_before_row_focus`、Ctrl+O／Delete／Grid の独立入口テスト、履歴の通常 Enter／Esc と3件の fullscreen popup テストは維持。

再確認する既存失敗の完全名:

- `app::main_drop::tests::main_drop_unrelated_popup_keeps_text_input_owner_and_ime_dialog_keys`
- `app::tests::facet_835::ranges::facet_835_color_tolerance_number_editor_owns_left_in_real_frames`
- `app::tests::facet_835::ranges::facet_835_custom_days_types_each_character_and_owns_left`
- `app::tests::facet_835::ranges::facet_835_t1_duration_range_types_each_character_in_real_frames`
- `app::tests::facet_835::ranges::facet_835_t2_size_range_types_each_character_in_real_frames`
- `app::tests::facet_835::ranges::facet_835_date_range_year_types_each_character_and_owns_left`
- `app::tests::address_breadcrumb_tests::breadcrumb_popups_block_independent_global_delete_and_grid_shortcut_entries`

### 変更ファイル

- `src/ui_main/address_breadcrumb.rs`: 専用 ID の描画と所有判定、分類・submenu の回帰。
- `src/ui_history_field.rs`: 階層表示の場所履歴だけに専用 ID を使用。旧 TextEdit 履歴は変更なし。
- `src/app.rs` / `src/keyboard_input.rs`: snapshot の分類元と field 名、TextInput 優先順、unit coverage。
- `src/app/tests/address_breadcrumb_tests.rs`: 既存 popup・検索確定の実入力回帰、結合の型付き設定。
- `src/app/tests/typing/probes.rs` / `src/app/pinned_search.rs`: cfg(test) の確定観測。製品の確定処理に分岐・状態は追加しない。
- `src/keymap.rs` / `src/app/book_append_producer_tests.rs` / `src/app/tag_view_list_order_tests.rs` / `src/ui_fullscreen/page_overview.rs` / `src/ui_fullscreen/in_page_scroll/settings_input_tests.rs`: snapshot literal の field 改名だけ。
- `docs/breadcrumb-999-plan.md` / 本書 / `docs/keymap-spec.md` / `docs/architecture-overview.md` / `docs/key-customization-impl-plan.md`: 限定した契約・優先順・引き継ぎの更新。以前の全 main popup を対象とした記録は過去の実装記録で、現在の規則ではない。

### runner filter・未確認

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(keyboard_input::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::address_breadcrumb::tests::) | test(ui_history_field::) | test(app::main_drop::tests::) | test(app::tests::facet_835::ranges::) | test(app::tests::search_submit::) | test(app::pinned_search::) | test(global_search_ui::everything::shortcut::tests::) | test(app::tests::edit_history_1681::) | test(app::tests::typing::) | test(app::gamepad_input::overview_viewer_chrome_tests::) | test(ui_fullscreen::front_popup_input_tests::) | test(ui_fullscreen::page_turn::input_regression_tests::root_897::)'

cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
```

その後 lib full と warning gate を共有 runner で確認する。既知の §1.418 は今回変更していない。今回のコードは未コンパイル・未テスト。cargo・製品 exe・commit・ブランチ操作は実行していない。設定・永続データ・UI 文言は追加していない。

ローカル確認: 変更した Rust の実装・回帰テスト6ファイルへ `rustfmt --edition 2024` を直接実行し成功、`git diff --check` も成功。vendor の公開 Popup API、MenuButton と Popup::menu の関係、submenu の `.open(bool)`、使用する keymap／検索 API をソース照合した。追加行に `Id::new`、`raw_scroll_delta`、非公開の `focus_direction()`、旧 Context::run はなく、snapshot の全構築箇所が改名済みであることを検索した。PNG と warning baseline は変更していない。これらはソース上の確認であり、コンパイル・テスト・warning gate の通過を示すものではない。

## 追補: gate fix round 2（HEAD 6a07d81ea）

### 入口ごとの確認

前回は `handle_keyboard` の中の保護だけを根拠に、App gate で十分と判断していた。別 phase と独立 handler の調査が不足していた。今回、提示された各入口と、§1.999 前のコード（`144307c3b^`）を照合した。以下はソース確認であり、実行結果ではない。

| 入口 | 6a07d81ea の確認結果 | 今回の接続 |
| --- | --- | --- |
| `handle_keyboard`（raw 矢印・GridOpenSelected・通常の一覧操作） | `src/app.rs:63598` の App gate で保護されていた。 | App gate は `MainPopup` の main 投影で拒否。別途 popup を読む OR は削除。 |
| folder pane の固定キー | 同 gate より後。 | 同じ owner による拒否を継承。 |
| 名前スタック切替・refresh | 同 handler の中。 | 同上。 |
| `input_main_grid_shortcuts` | `src/app/update_phases.rs:948` 以降は Modal だけの全体拒否。Ctrl+O（1224付近）、F12（1040付近）、検索、チェック、表示切替へ進めた。 | owner の `blocks_main_shortcut_phase()` で Modal と MainPopup を拒否。popup の個別条件は足さない。 |
| Everything の拒否通知／dispatch | `src/global_search_ui/everything/shortcut.rs:9`・`46` は Main の `shortcut_permit()` を使うが、ApplicationShortcut(Main) のままでは permit が発行されていた。 | MainPopup は shortcut permit を発行しない。同 consumer のコードは変更不要。 |
| image_combine の新規／再編集 | `src/app/update_phases.rs:1133`・`1145` 付近で keymap を消費。busy helper だけでは新規入口を保護できなかった。 | phase と共通 keymap が同じ MainPopup で拒否。combine の入口に個別 guard は足さない。 |
| clipboard／通常コピー | `grid_clipboard_requests` の App gate で保護済み。 | 同じ main owner の投影で維持。 |
| 一覧 Undo／Redo | `handle_keyboard` 内で保護済み。専用 permit は一般 keymap の外にもある。 | MainPopup の編集履歴 permit も不許可。他 owner の従来規則は維持。 |
| `handle_delete_key` | `src/ui_dialogs/context_menu.rs:2964` 付近は viewer・address focus・dialog・項目種別だけを拒否し、未フォーカス popup では GridDelete を `pressed_action` に渡せた。 | 共通 keymap 投影が MainPopup を拒否。Delete handler 自体への追加 guard は不要。 |
| pending 検索／tag submit | Modal を個別に見る main の入力確定経路も確認。 | 同じ owner の phase 拒否を使い、MainPopup 中の背面 submit を許さない。 |

### §1.999 前との比較

- **旧アドレス履歴▼の通常の開閉には同じ漏れはない。** `144307c3b^:src/ui_history_field.rs:358` で未フォーカスなら `focus_requested` を返し、`src/ui_main.rs:19400` で既存の pending text focus を予約。`ui_history_field.rs:101` の `owns_pending_focus` と、取得後の TextInput が main／keymap を止める。復帰・予約もなく未フォーカスのままなら同 `376` で履歴を閉じる。独自 Area の従来経路は今回も変更しない。
- **新しい階層表示の履歴・候補・祖先には漏れる状態が新たに生じる。** TextEdit やその予約を作らず pointer からメニューを開く設計なので、未フォーカスでも有効に開き続ける。6a07d81ea では owner が ApplicationShortcut(Main) のままだった。
- **未フォーカスの既存ツールバー dropdown／egui popup にも漏れはあった。** 旧 `keyboard_ownership_snapshot` は any_dialog と folder-pane paste menu だけを Modal にし（`144307c3b^:src/app.rs:24916`）、旧共通 keymap も popup を見ていない（`src/keyboard_input.rs:790`）。列数 ComboBox（旧 `src/ui_main.rs:14123`）等は一般の egui popup を開くだけで text 予約や App modal を作らないため、未フォーカスなら同じ独立入口へ到達できる。e75f96a10 の一律 gate はこれを一時的に隠していたが、viewer も拒否するため維持できない。
- **App が所有する通常のグリッド右クリックメニューは既に保護されていた。** `context_menu_idx` は旧 `src/app.rs:25327` で common modal の理由となり、shortcut phase の Modal と Delete の any_dialog gate が拒否する。一方、App modal を作らないツールバー背景などの egui context menu は未フォーカスなら dropdown と同じ。TextEdit の context menu は既存の TextInput／復帰契約がある間は保護されていた。filter popup も App modal／text focus で既に保護される状態と、それらがない egui popup の状態を区別する。

### 一つの main surface owner に統合

`KeyboardOwner::MainPopup { viewport }` を追加。`App::keyboard_ownership_snapshot` が retained / 今 pass の egui popup の有無を一度採取し、純粋関数 `decide_keyboard_owner` が **ROOT＋ShortcutSurface::Main** のときだけ MainPopup を選ぶ。優先順位は Modal → MainPopup → TextInput → FocusedUi → ApplicationShortcut／Unclaimed。観測用 bool は既存 snapshot の一時的な入力値であり、App の field や popup 用の並列 cache は追加していない。唯一の保存先は従来の viewport/pass の KeyboardOwner cache。

MainPopup は main と keymap の互換投影を拒否し、shortcut／fullscreen raw／編集履歴の permit を出さない。shortcut phase と main の検索確定経路もこの owner を読む。Delete・Everything・clipboard・combine の各入口へ popup 条件を散らしていない。egui のイベントは消費せず、メニュー内の矢印・Enter・Esc、クリック、内部 TextEdit は部品自身が扱う。閉じた pass はその pass の owner を保持し、次 pass の通常観測で戻る。

ROOT でも埋め込み viewer は既存 `keyboard_shortcut_surface` が Fullscreen を返すため除外。detached／別 viewport も Fullscreen なので除外。既存の `fs_navigation_front_menu_presented` と SeekStripPopup の early return、viewer の Modal／text 判定は変更しない。`page_overview` の変更は snapshot の追加 field を Fullscreen 用に false とする形状追従のみで、述語・viewport 配送・popup 処理を変えていない。

### 他の main popup に及ぶ動作変更

- ツールバー dropdown、背景の egui context menu、filter popup が開いている間は、未フォーカスでも Ctrl+O、F12、検索、チェック／列数等の表示切替、Delete、結合、一覧 Undo／Redo 等の main keyboard shortcut は発火しない。以前通る場合があった経路を main owner で止める変更。
- それらのメニュー内の項目クリック／Enter、↑↓、Esc、popup 内 TextEdit の入力は維持。MainPopup の判定は main の keyboard entry に対するもので、メニュー項目からの明示コマンド dispatch は止めない。
- 旧アドレス入力履歴▼と App modal のグリッド context menu は従来の保護を維持。全画面・detached・ROOT embedded viewer の shortcut 規則は変更しない。

### 変更ファイルとテスト

- `src/keyboard_input.rs`: MainPopup、snapshot の一時観測、純粋な scope 判定、各投影・permit と確定所有の追従、unit coverage。
- `src/app.rs`: popup 観測を owner snapshot へ移し、App の独立 OR を撤去。
- `src/app/update_phases.rs` / `src/app/pinned_search.rs`: phase／main の確定が同じ owner を扱うよう追従。
- `src/ime_focus.rs`: 新 owner の診断名。入力 helper の動作は変更なし。
- `src/app/tests/address_breadcrumb_tests.rs`: pointer-opened、未フォーカスの fixture を共有し、実 App の独立入口を検査。
- `src/keymap.rs` / `src/app/book_append_producer_tests.rs` / `src/app/tag_view_list_order_tests.rs` / `src/ui_fullscreen/page_overview.rs` / `src/ui_fullscreen/in_page_scroll/settings_input_tests.rs`: 既存 snapshot literal に field を追加。page_overview の一箇所だけ製品側の Fullscreen snapshot、他はテストの形状追従。
- `docs/breadcrumb-999-plan.md` / 本書 / `docs/keymap-spec.md` / `docs/key-customization-impl-plan.md` / `docs/architecture-overview.md`: owner の契約と引き継ぎを更新。設定・永続データ・製品 UI 文言は増やしていない。

追加・変更したテストの完全名:

- 新規 `app::tests::address_breadcrumb_tests::breadcrumb_popups_block_independent_global_delete_and_grid_shortcut_entries`
- 新規 `keyboard_input::tests::main_popup_claim_is_scoped_and_blocks_all_shortcut_projections`
- 既存 `app::tests::address_breadcrumb_tests::breadcrumb_popups_keep_arrow_keys_out_of_grid_before_row_focus`（fixture 共有と owner の検査。F24／↓／状態不変の期待は維持）
- 既存 `keyboard_input::tests::shortcut_permit_is_issued_only_by_application_shortcut_owner`（MainPopup の不許可を追加）
- 既存 `keyboard_input::tests::edit_history_key_permit_covers_every_owner_phase_popup_and_text_focus`（MainPopup の4条件すべて不許可を追加）

実入力テストは履歴／候補／祖先の3種類を実ボタンの pointer click で開き、フォーカスを持たない pass で MainPopup を確認する。Ctrl+O・Delete・Ctrl+A・F12・Ctrl+F・Ctrl+R・テスト内で割り当て直した結合2操作を送る。binding の一致を先に検査し、action probe の非発火と、dialog／削除確認／検索／結合／一覧選択・世代・場所・checked の不変を検査。Esc で閉じ、Ctrl+A が再開することも検査する。既存のメニュー Enter／上下／Esc／typing の期待は弱めていない。

### runner への引き継ぎ

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(keyboard_input::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::address_breadcrumb::tests::) | test(ui_history_field::) | test(app::pinned_search::) | test(global_search_ui::everything::shortcut::tests::) | test(app::tests::typing::) | test(app::tests::edit_history_1681::) | test(app::gamepad_input::overview_viewer_chrome_tests::) | test(ui_fullscreen::front_popup_input_tests::) | test(ui_fullscreen::page_turn::input_regression_tests::root_897::)'
```

新しい owner が独立入口へ及ぶため、上記の後に `scripts/test-lib-full.ps1` の lib full と warning gate を確認する。今回のコンパイル・テストは未実行。cargo・製品 exe・commit・ブランチ操作は行っていない。ローカルでは cargo を介さない `rustfmt --edition 2024` と `git diff --check` が成功。owner の exhaustive match／投影と snapshot 初期化箇所を rg・ソースで照合し、全 snapshot block に追加観測 field があること、warning baseline と PNG を変更していないことを確認した。Popup の public API・viewport ごとの retained state・公開 ViewportId constructor も vendor で確認した。これらはコンパイル・テスト・warning gate の成功を意味しない。

## 追補: 一律の popup keymap gate の回帰修正（HEAD fe8fb3505）

### 受領した結果と原因

設計担当から、§1.999 を merge した master の lib full run で下記3件が失敗したとの報告を受領。`App::shortcuts_blocked_by_text_input` の popup 項だけを外す実験では3件は失敗のまま、場所欄の2件も失敗。一方、共通 `keymap_owner_blocks_shortcuts` の popup 項だけを外した実験では3件と場所欄関連129件が成功したと報告されている。実験はすでに戻されており、この作業で実行した結果ではない。

- `app::gamepad_input::overview_viewer_chrome_tests::overview_real_viewer_popup_lifecycle_keeps_seek_keys_then_retires_in_own_pass`
- `ui_fullscreen::front_popup_input_tests::rotation_menu_preserves_rotation_shortcuts_and_source_seek_keeps_early_return`
- `ui_fullscreen::page_turn::input_regression_tests::root_897::page_turn_root_897_popup_blocks_navigation_but_allows_non_navigation`

原因は e75f96a10 で `src/keyboard_input.rs::keymap_owner_blocks_shortcuts` に加えた `popup_owns_keyboard(ctx) ||`。同 helper は全 surface の keymap consumer が使うので、閲覧側が許可する R/L (`FsRotateCw` / `FsRotateCcw`)、Period (`FsZoomIn`)、O (`FsPageOverviewToggle`) まで popup の存在だけで拒否していた。閲覧側には `fs_navigation_front_menu_presented` によるナビゲーション制限（`src/ui_fullscreen.rs:39243`）と、seek-strip の `FsKeyPrefixOwner::SeekStripPopup` による early return（同 `36220`・`38329` 付近）がすでにある。これらを共通 helper で上書きしてはいけない。

### 元の保護対象と修正判断

- 対象は **ROOT の一覧画面**で pointer から開く、階層表示の履歴 ▼・候補・「…」の各メニュー。行が未フォーカスのうちに、描画前の一覧 handler が raw ↓ を受けて選択を動かすことを防ぐ必要があった。Enter は `GridOpenSelected` として背面の項目を開く可能性も調べ、未選択の履歴 Enter の回帰を置いていた。
- 実際の両経路は `App::handle_keyboard` 内の同じ入口の後ろにある。`shortcuts_blocked_by_text_input` による return（`src/app.rs:63598`）の後で raw 矢印を採取（同 `63823` 付近）し、`GridOpenSelected` を `pressed_action` で判定する（同 `63867`）。`render_main_bars` より先に動く handler（`src/app/update_phases.rs:2579` 付近）をこの入口で止めれば両方を保護でき、共通 keymap helper の popup 拒否は重複だった。
- **製品修正は共通 helper の popup 項の削除だけ**。既存の pending history focus と cached KeyboardOwner / missing-owner fail-closed は維持。App 側は動作を変えず、一覧操作の入口であることをコメントに明記した。新しい owner・popup ID 登録・状態・並列の popup policy は追加しない。ROOT だけに限定する方法でも埋め込み閲覧を壊すため、その方法は採らない。
- 既存の `retained_popup_blocks_keymap_before_it_requests_widget_focus` は広すぎる契約を固定していたので、`popup_presence_preserves_cached_keymap_owner_rules` へ変更。Main / Fullscreen と非テキスト FocusedUi の組合せで、popup を開いても共通 helper の判断が owner の規則から変わらないことを検査。ROOT の埋め込み閲覧も対象。場所欄の保護は実 App のテストが担う。
- `breadcrumb_popups_keep_arrow_keys_out_of_grid_before_row_focus` は元の ↓ の期待を維持し、3種類のメニューを実際に開いて、行のフォーカスがない状態で `GridOpenSelected` を F24 に割り当て直して押す検査を追加。キー割当の反映、action probe に一致がないこと、popup が残ること、一覧選択・世代・場所が不変で閲覧を開かないことを検査する。F24 はメニューの Enter/矢印処理で消費されないため、一覧入力の入口で保護する契約を直接検査できる。既存の通常 Enter による履歴移動／未選択時の閉鎖の期待も維持。

### 他の呼出し元の確認

§1.999 で popup 判定を加えた製品側の共通入口は App と keymap の2箇所。App helper の既存 consumer も確認した。

- `handle_keyboard` / `grid_clipboard_requests` は一覧のキーボード・クリップボード操作。
- `gamepad_dispatch_allowed` は viewer-target 分岐が先に return し、この helper は grid-target 分岐だけで使う。
- `notify_detached_viewer_editing_grid_key_input` は背面一覧の入力拒否通知、`reject_busy_image_combine_shortcut` は ROOT の一覧に限定した結合操作の再入場拒否。閲覧の回転・ズーム等の consumer ではない。
- `popup_owns_keyboard` 自体や既存 Undo の permit は変更しない。IME helper の取得・復帰は受理済みの viewport/widget に限定され、一律の popup keymap policy を増やしていない。今回、閲覧・detached の述語や viewport 配送経路は変更しない。

### 変更ファイル・確認・runner filter

- `src/keyboard_input.rs`: 重複 gate の除去と unit test の契約修正。
- `src/app.rs`: 既存の一覧入力 gate のコメントだけを明確化。
- `src/app/tests/address_breadcrumb_tests.rs`: 既存の実入力テストに remapped GridOpenSelected の非発火を追加。
- `docs/keymap-spec.md` / `docs/breadcrumb-999-plan.md` / 本書: 共通 helper と surface owner の責務、根拠、検証の引き継ぎを更新。以前の追補にある「App と keymap の両入口で popup を拒否」は当時の実装記録であり、現在の規則はこの追補のとおり。

変更したテストの完全名:

- `keyboard_input::tests::popup_presence_preserves_cached_keymap_owner_rules`（旧名 `retained_popup_blocks_keymap_before_it_requests_widget_focus`）
- `app::tests::address_breadcrumb_tests::breadcrumb_popups_keep_arrow_keys_out_of_grid_before_row_focus`

runner は最初に下記を確認し、その後、共通 keymap helper の変更として `scripts/test-lib-full.ps1` の lib full gate を確認する。既受領の実験結果は根拠に使うが、今回の追加検査を含む成功結果には数えない。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(app::gamepad_input::overview_viewer_chrome_tests::) | test(ui_fullscreen::front_popup_input_tests::) | test(ui_fullscreen::page_turn::input_regression_tests::root_897::) | test(keyboard_input::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::address_breadcrumb::tests::) | test(ui_history_field::) | test(app::pinned_search::history_tests::) | test(ui_main::section207_tests::)'
```

製品の見た目・UI 文言・グリフ・永続データは変更なし。対象ファイルを cargo を介さず `rustfmt --edition 2024` で整形し、`git diff --check` は成功。vendor の Popup / Memory の公開 API と既存の keymap 設定・action probe の使い方を照合した。cargo・製品 exe・commit・ブランチ操作は実行していない。修正後の実行成否は共有 runner に引き継ぐ。

## 追補: fix round 4（HEAD e75f96a10）

今回の2件は製品側の不具合を修正し、テストは入力の到達条件の明示・検査を追加した。実行回数を増やして成功扱いにする変更や offset の直接設定は行っていない。以下はソース調査・修正の記録であり、修正後の実行結果ではない。

### a) 採用時 reveal 後に wheel で動かない

- 原因: `draw_directory` の末尾で再帰の各段が `consume_popup_wheel_input` を呼んでいた。サブメニューは親の `show_rows` callback の中で描画されるので、子の末尾で `smooth_scroll_delta` が消え、その後の親 ScrollArea の wheel 処理に届かない。vendor の `show_viewport_dyn` は callback の後に `prepared.end` を呼び（`vendor/egui/src/containers/scroll_area.rs:1723`）、wheel の読み取りは end 内（同 `1940`）。既存 helper はその pass の delta と wheel event を消し、平滑化の後続分は残す（`src/wheel_input.rs:246`）。
- 製品修正: `src/ui_main/address_breadcrumb.rs` の再帰描画内から消費を外し、最上位の矢印 `MenuButton::ui` が返った後に一度消費する。子・親すべての ScrollArea に処理機会を与え、その後の背面への伝播は従来どおり止める。「…」も既存の最上位描画後の消費を維持。
- テスト修正: 親・子を横に表示できる viewport を使い、採用された40行目の次の行を hover して実際に子メニューを描く。wheel 前に「leaf.zip」の存在、親 viewport 内の座標、pointer 直下が親の layer であること、hover だけでは offset が変わらないことを検査する。kittest の `step()` は PointerMoved と wheel を別 pass に配送するため、元の640幅では hover 後に子が重なって wheel の宛先が変わり得た点も除いた。vendor / kittest は predicted_dt を毎 pass 進めるため、時間待ちや追加 pass の不足を根因とはしない。
- 守る期待: Point 単位の実 wheel（+60 y）が offset を減らす、消費後は背面に wheel が残らない、続く pass で初期 reveal へ戻らない、UI 上で列挙しない、のすべてを維持。hover 中の子がある場合でも親が動くことを明示して強化した。

### b) 「…」の項目をクリックしても移動を返さない

- 原因: popup の ScrollArea を作った後、仮想行の Ui だけへ `set_max_width(MENU_MAX_WIDTH)`（420）を指定していた。これは現在の幅との min を取る API ではなく max_rect の幅を書き換える（`vendor/egui/src/ui.rs:754`、`vendor/egui/src/placer.rs:233`）。200幅の viewport でも行だけが420へ広がり、kittest の通常 click が使う行の中心は画面・ScrollArea の clip 外になる。`Ui::interact` は interact_rect を clip する（`vendor/egui/src/ui.rs:968`）ため、click は項目へ届かず、選択による navigation は発生しない。結果保持は Some のときだけ更新する fixture なので、後続 pass による結果破棄ではない。
- 製品修正: 既存候補メニューと同じ viewport 制約付きの幅を `set_menu_width` に共有し、「…」も ScrollArea を作る前の外側 Ui へ適用する。行内部の420への拡幅を除去。
- 守る期待: 通常の pointer click と PathBuf の完全一致、選択後の popup 閉鎖を維持。accessibility click への置換や期待の緩和はせず、項目が有効・click を受ける Sense、行全体が画面と ScrollArea の viewport 内、中心が interact_rect 内であることも追加検査。

### NodeT 警告と変更ファイル

- `src/ui_dialogs/context_menu.rs`: `use_name_part_egui_menu_click_retires_owner_and_opens_the_dialog` 内の NodeT だけ除去。同ファイルの他3箇所（4536・8637・9229付近）は `accesskit_node()` を使うので保持。
- `src/ui_dialogs/name_part/layout_tests.rs`: NodeT を除去。使用する rect / click は egui_kittest Node の inherent method、検索は Queryable。
- `src/ui_dialogs/video_upscale.rs`: `task_window_failed_label_and_bar_show_actual_tooltips` 内の NodeT を除去。同じく rect / hover / query には不要。
- `src/ui_main/address_breadcrumb.rs`: 上記2件の製品修正と既存テストの強化。
- `docs/breadcrumb-999-plan.md` / 本書: 原因・判断・実行待ちを記録。

NodeT の必要性は手元の kittest 0.5.0 の trait と egui_kittest 0.37.0 の Node 実装で照合した。設計・UI文言・グリフ・設定・永続データ・warning baseline・snapshot PNG は変更していない。

### 変更したテストと runner filter

- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adoption_reveals_current_once_then_preserves_user_scroll`
- `ui_main::address_breadcrumb::tests::breadcrumb_segment_and_overflow_items_return_their_physical_paths`
- `ui_dialogs::context_menu::search_by_name_menu_tests::use_name_part_egui_menu_click_retires_owner_and_opens_the_dialog`（import のみ）
- `ui_dialogs::video_upscale::tests::task_window_failed_label_and_bar_show_actual_tooltips`（import のみ）
- `ui_dialogs::name_part::layout_tests` の全テストに共通する import のみ変更。テストの中身は変更なし。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(ui_dialogs::context_menu::search_by_name_menu_tests::use_name_part_egui_menu_click_retires_owner_and_opens_the_dialog) | test(ui_dialogs::name_part::layout_tests::) | test(ui_dialogs::video_upscale::tests::task_window_failed_label_and_bar_show_actual_tooltips)'
```

ローカルでは cargo 自体を実行せず、対象 Rust ファイルの `rustfmt --edition 2024 src/ui_main/address_breadcrumb.rs` と `git diff --check` を実施して成功。コンパイル・テスト・warning gate の再確認は共有 runner へ引き継ぐ。製品 exe の起動、commit・ブランチ操作は行っていない。

## 追補: HEAD 8fdc2fc9f の runner 失敗への対応

利用者から提示された `999-test-failures.txt` を確認した。以下は実装者による原因調査・修正・vendor ソース照合であり、新しい独立レビュー結果ではない。既存の snapshot PNG は共有 runner が生成し、利用者が見た目を確認済み。この作業では PNG を変更していない。

### 原因と直した側

| 分類 | 原因・判断 | 修正 |
| --- | --- | --- |
| A: グリフ不足11件 | 新しい headless UI fixture が egui の既定フォントだけで描画していた。製品の記号選択の誤りではない。 | **テスト側**。`src/ui_main/address_breadcrumb.rs` の3つの Harness と直接 Context の幅テスト、`src/ui_history_field.rs` の breadcrumb fixture に既存 `ui_fonts::configure_fonts` を設定。▼は既存の履歴欄、▶・▼は既存のフォルダツリーと同じ字なので製品文言は変更しない。 |
| B1: 実フォルダ `photos.zip` が未採用 | native ZIP の入口は既存の物理履歴 preflight owner を通る。テストは別 owner の open classification / direct scan だけを待ち、採用前に検査していた（`src/app.rs` の `path_needs_open_classification`、`src/app/collection_navigation.rs` の preflight metadata）。 | **テスト側**。既存 `phase_c_folder_nav_history_tests::finish_staged_physical_history_for_test` で該当 owner の採用まで完了させる。effective_folder と実フォルダ／変換元の種別の期待は維持。製品の採用済み種別判定は変更しない。 |
| B2: 履歴の↓で一覧の選択も動く | **製品の入力所有の不具合**。App の `handle_keyboard` は toolbar 描画より先。pointer で開くメニューは行のフォーカスを必ずしも取得しないので、従来の text/owner 判定だけでは↓が先に背面へ届く。Enter も keymap 経由で背面を開き得る。 | `src/app.rs::shortcuts_blocked_by_text_input` と `src/keyboard_input.rs::keymap_owner_blocks_shortcuts` で、既存 `popup_owns_keyboard`（retained / 今 pass）を使う。popup を新しい状態や Modal owner に再分類せず、通常の非メニュー FocusedUi の挙動は維持。既存の選択不変の期待は維持し、履歴・候補・祖先と未選択 Enter の回帰を追加。 |
| B3: IME helper 復帰後に別 ID へフォーカス | **製品 helper の不具合**。between-pass の focus loss は egui の2-frame `lost_focus` 範囲内だが、begin-pass が矢印の移動方向を予約する。復帰時の通常 `request_focus` は方向を解除せずフィルタも既定へ戻すため、end-pass に別 widget へ動く（`vendor/egui/src/memory/mod.rs:887`・`935`・`635`）。 | `crates/egui-ime/src/lib.rs` の取得境界を共通化し、初回要求・復帰・retry・予約で `move_focus(None)` と `request_focus_with_filter` を一緒に実行。Standard / Sensitive の診断方針と pointer／他 widget／Enter／Esc による復帰可否は維持。App の folder_address_input への一致の期待は変更しない。4方向×2方針で end-pass と次 pass の保持を検査する3テストを追加。 |
| C1: 親ボタン検査に TextInput がない | 階層ボタン表示が正しく出ている場面で旧テストが TextInput を直接探していた。 | **テスト側**。「場所を入力」をクリックして編集へ入り、親ボタンの有効性・矩形包含と入力欄の最小幅を再検査。親ボタンの表示切替・既定へ戻す目的と既存の期待を維持。 |
| C2: 200% の viewport 幅 | `Context::begin_pass` は倍率変更を反映する際、前の viewport の倍率換算値で入力 screen_rect を上書きする（`vendor/egui/src/context.rs:486`）。fixture が同じ pass に set_size を与えていた。 | **テスト側**。倍率を適用する `harness.step()` と倍率確認を先に行い、その後で viewport を設定。1093×614の100%／200%、各配置境界、実ボタンの包含・hit の期待は維持。製品の幅計算は変更しない。 |
| D: §1.1000 の非推奨 Id::new | root ID の旧 constructor が追加されていた。 | `src/ui_dialogs/name_part.rs` の4箇所と `layout_tests.rs` の1箇所を `Id::unique` に置換。vendor の旧 constructor は unique の alias なので ID の値は変わらない（`vendor/egui/src/id.rs:100`）。warning baseline は変更しない。 |

### 今回の変更ファイル

- `crates/egui-ime/src/lib.rs` / `crates/egui-ime/src/tests.rs`: フォーカス取得境界の修正と3件の回帰テスト。
- `src/app.rs` / `src/keyboard_input.rs`: popup 所有時の描画前の入力抑止と1件の回帰テスト。
- `src/app/tests/address_breadcrumb_tests.rs`: 採用完了待ちの修正、実ボタンを AccessKit label から押す fixture、popup の2件の回帰テスト。
- `src/ui_main/address_breadcrumb.rs` / `src/ui_history_field.rs`: テストのフォント初期化。
- `src/ui_main.rs` / `src/ui_main/toolbar_bg_menu_1876_tests.rs`: 既存親ボタンテストと倍率 fixture の追従。
- `src/ui_dialogs/name_part.rs` / `src/ui_dialogs/name_part/layout_tests.rs`: 非推奨 ID constructor の5箇所の置換。
- `docs/coding-conventions.md` / `docs/keymap-spec.md` / `docs/breadcrumb-999-plan.md` / 本書: 取得・popup 所有の契約、原因と検証引き継ぎの更新。

設計との差: 操作・表示条件・永続データは変更なし。共有のフォーカス取得／popup 所有境界を修正したため、場所欄以外の既存 IME・keymap の回帰も runner の対象に含める。vendor の公開 `Memory::request_focus_with_filter`（`947`）・`move_focus`（`979`）、`Popup::open_id`／`close_all`、AccessKit の TreeUpdate / NodeId と既存 `facet_835` の観測方法を照合した。今回の追加範囲に非公開 API や非推奨 `Id::new` は加えていない。

### 今回追加・変更したテストの完全名

新規（egui-ime package の3件と mimageviewer lib の3件）:

- `tests::initial_focus_request_cancels_cardinal_traversal_and_locks_next_pass`
- `tests::focus_recovery_cancels_cardinal_traversal_and_locks_next_pass`
- `tests::focus_retry_cancels_cardinal_traversal_and_locks_next_pass`
- `keyboard_input::tests::retained_popup_blocks_keymap_before_it_requests_widget_focus`
- `app::tests::address_breadcrumb_tests::breadcrumb_popups_keep_arrow_keys_out_of_grid_before_row_focus`
- `app::tests::address_breadcrumb_tests::breadcrumb_history_unselected_enter_closes_only_menu_without_opening_grid`

直接変更または共通 fixture の修正で追従:

- `app::tests::address_breadcrumb_tests::adopted_directory_kind_wins_over_zip_suffix_and_conversion_uses_source_kind`
- `ui_main::section207_tests::physical_parent_folder_menu_toggle_controls_toolbar_and_resets_to_hidden`
- `ui_main::toolbar_bg_menu_1876_tests::section1999_breadcrumb_compound_history_fits_small_viewport_and_layout_boundaries`
- `ui_main::address_breadcrumb::tests::breadcrumb_segment_and_overflow_items_return_their_physical_paths`
- `ui_main::address_breadcrumb::tests::breadcrumb_overflow_keyboard_crosses_visible_edges_and_reopens_at_start`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_folder_click_navigates_and_closes_parent`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_folder_enter_navigates_instead_of_entering_submenu`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_right_arrow_opens_submenu_and_leaf_click_closes_chain`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adopts_pending_result_without_ui_enumeration`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_loading_failure_and_empty_are_disabled_rows`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adoption_reveals_current_once_then_preserves_user_scroll`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_keyboard_repeatedly_moves_past_virtualized_edges`
- `ui_main::address_breadcrumb::tests::breadcrumb_minimum_width_keeps_actual_controls_and_edit_region_inside_bar`
- `ui_history_field::breadcrumb_button_tests::breadcrumb_history_keyboard_stops_at_ends_and_enter_selects`
- `ui_dialogs::name_part::layout_tests::name_part_many_words_scroll_to_last_word_without_moving_fixed_controls`（共通 geometry ID の非推奨 constructor 置換）

製品側を修正し、期待を維持した既存の失敗2件:

- `app::tests::address_breadcrumb_tests::breadcrumb_history_opens_without_edit_or_focus_reservation_and_navigates_recent`
- `app::tests::address_breadcrumb_tests::fallback_matching_path_keeps_editor_for_helper_focus_recovery`

App fixture の AccessKit 観測は同 module の他のテストにも共通で適用。完全な一覧は下の初回実装・r1 の記録を参照する。

### 今回の runner filter と未確認

以下は runner に渡すコマンドであり、この作業では実行していない。共有入力の修正を含むため、既存の keymap・typing・IME の関連範囲も含める。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(ui_history_field::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::section207_tests::) | test(ui_main::toolbar_bg_menu_1876_tests::) | test(keyboard_input::) | test(keymap::) | test(app::pinned_search::history_tests::) | test(app::tests::typing::) | test(ime_focus::) | test(ui_dialogs::name_part::)'
cargo nextest run -p egui-ime --lib
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
```

統合 snapshot は既に成功し PNG も確認済みなので、再生成は不要。上の integration filter は同じ baseline での比較用。今回の `cargo fmt`（引数なし）と `git diff --check` は成功。追加行を rg / diff で照合し、非推奨 `Id::new` の追加なし、warning baseline と PNG の変更なしを確認した。製品の UI 文言・グリフは変更していない。修正後のコンパイル・テスト・warning gate・実機 IME・独立レビューは未確認。cargo のビルド・テスト・check・clippy、製品 exe、commit・ブランチ操作は実行していない。

## 追補: 独立実装レビュー r1 の P2 2件への対応

この節と次のコンパイルエラー追補は、それぞれの修正当時の記録。最新の runner 結果と再実行対象は冒頭の追補を参照。

利用者から渡された `999-impl-review-r1.md`（Sol / xhigh、総合判定 ACCEPT WITH CHANGES）を全文確認した。以下は指摘への実装修正と実装者のソース照合であり、修正後の独立レビュー結果ではない。

- **P2: フォールバック入力の編集中に TextEdit が消える。** `src/ui_main.rs` の表示判定を、開始経路によらない実フォーカスと既存 IME 復帰契約も見る形へ修正。文字列が現在のパスに一致しても入力欄を描き続ける。右クリックメニューの所有中とメニューだけを閉じる Esc も入力欄を維持し、Esc 後はフォーカスを戻す。フォールバック入力に復帰用の編集状態は作らず、従来どおり Esc／フォーカス喪失で入力文字列を戻さない。入力域から始める `address_breadcrumb_edit` の場所・世代による復帰規則は維持。
- **P2: 「…」の上下キーが仮想行の可視端を越えられない。** `src/ui_main/address_breadcrumb.rs` の `MenuScrollState` / `MenuRowNavigation` に、候補メニューと祖先メニューの ScrollArea 設定・可視端判定・キー消費・`move_focus(None)`・次 pass のフォーカス／offset を共通化。実 clip と overscan を区別し、候補メニューの Ready 採用時の一回だけの reveal も維持。「…」の状態は実 popup ID と結び付けた Context の一時データだけに持ち、閉鎖・開き直しでは捨てる。列挙や App の新しい状態は追加していない。
- `docs/breadcrumb-999-plan.md` は r6 とし、§2.1・§2.2 の入力維持／復帰規則、§2.4 の祖先メニューと共通のキー処理を更新。`docs/keymap-spec.md` の部品内固定入力にも祖先メニューを明記。

追加テストの完全名（すべて実行待ち）:

- `app::tests::address_breadcrumb_tests::fallback_matching_current_path_keeps_editor_for_more_text`
- `app::tests::address_breadcrumb_tests::fallback_matching_current_path_enter_reaches_worker_navigation`
- `app::tests::address_breadcrumb_tests::fallback_matching_path_context_menu_escape_keeps_editor`
- `app::tests::address_breadcrumb_tests::fallback_matching_path_keeps_editor_for_helper_focus_recovery`
- `app::tests::address_breadcrumb_tests::fallback_matching_path_returns_to_breadcrumbs_after_focus_ends`
- `ui_main::address_breadcrumb::tests::breadcrumb_overflow_keyboard_crosses_visible_edges_and_reopens_at_start`

入力テストは、非一致の入力欄を実クリックし、現在のパスまで1文字ずつ入力して、一致した後の pass に追加入力／Enter を配送する。メニュー Esc・復帰契約・通常の Esc／フォーカス喪失も検査。「…」のテストは80階層のうち実可視端から ↓12回・↑8回を連続入力し、各移動後のフォーカス ID と実表示域への矩形包含、Enter の選択、再オープン時の先頭表示、列挙要求が無いことを確認する。既存の候補メニューの可視端・Ready reveal・wheel 後の位置保持のテストも、同じ共通処理へ追従した。

egui API は vendor の公開定義を確認した。新たに使う `Ui::next_auto_id` は `vendor/egui/src/ui.rs:934`、popup ID／開閉照合は `vendor/egui/src/containers/popup.rs:722`・`736`、`ScrollAreaOutput` の module 公開は `vendor/egui/src/containers/mod.rs:17`、`Memory::has_focus` は `vendor/egui/src/memory/mod.rs:905`、IME 復帰契約は `crates/egui-ime/src/lib.rs:409`。共通処理の `show_rows`・`clamped_offset`・`move_focus` は既存の公開 API を再利用し、private API や非推奨 `Id::new` は使わない。警告基準ファイルは変更しない。

この追補では `cargo fmt`（引数なし）と `git diff --check` は成功。cargo のビルド・テスト・check・clippy、warning gate、製品 exe、commit は実行していない。コンパイル・テスト・修正後の独立レビューは共有 runner／統括側へ引き継ぐ。

今回の runner filter（後述の広い関連範囲も引き続き有効）:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::toolbar_bg_menu_1876_tests::) | test(ui_main::section207_tests::) | test(app::pinned_search::history_tests::) | test(app::tests::typing::)'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
```

## 追補: 共有 runner のコンパイルエラーへの対応

利用者から提示された `999-compile-errors.txt`（lib 製品コード2件、lib test計7件）を確認し、`src/ui_main/address_breadcrumb.rs` を修正した。

| 指摘 | 修正と参照した実定義 |
| --- | --- |
| private な `State::offset` の直接参照3箇所 | `clamped_offset().y` に変更。`vendor/egui/src/containers/scroll_area.rs:142` の公開 accessor を使用。`offset()` 自体も同 `167` で非推奨なので使用しない。メニューの境界内 offset を記録し、次行スクロールの基準にする。 |
| 存在しない `InputState::raw_scroll_delta` | `smooth_scroll_delta` と `events` の `MouseWheel` 残存を検査。`src/wheel_input.rs:246` の `consume_popup_wheel_input` と同じ対象に揃え、同 helper が保持する `raw.events` は未消費の判定に使わない。 |
| `Event::MouseWheel` の必須フィールド不足 | `phase: TouchPhase::Move` と `source: MouseWheelSource::Unknown` を追加。`vendor/egui/src/data/input/event.rs:199` と既存 `ui_history_field` の wheel テストに合わせた。 |
| private な `Memory::focus_direction()` | 後続 pass を進めた後の `Memory::focused()` と期待行の ID の一致に変更。公開定義は `vendor/egui/src/memory/mod.rs:910`。既存の `Response::has_focus()`・実表示域への包含・上下の連続移動の検査も維持。 |
| 存在しない `Context::run` | 公開の `run_ui`（`vendor/egui/src/context.rs:1077`）を使用。callback の root Ui を `CentralPanel::show` に渡す。 |
| 非推奨の `Id::new` | 局所的な ScrollArea の salt は `IdSalt::new`、描画と観測で共有するテストのキーは `Id::unique` に変更。根拠は `vendor/egui/src/id_salt.rs:43`、`vendor/egui/src/id.rs:91`。 |

元コミットで変更した Rust 18ファイルの追加範囲を、製品・テストともに再確認した。`git show` / `git diff` から使用する egui 型・メソッド・フィールドを抽出し、`rg` で vendor の公開定義・非推奨属性と照合した。Context / Memory / Response、ScrollArea / popup / menu、TextEdit / cursor / focus filter、InputState / Event / RawInput、viewport / widget geometry / AccessKit の入口を対象にした。Harness の `run`・`run_steps`・入力操作は egui_kittest 0.37.0 の手元のソースと既存テストを確認し、Context の API と区別した。今回の追加範囲および新規 Rust 2モジュールに、上記の問題パターンは残っていない。追加呼出しの非推奨属性の照合では、`.id(...)` は公開の TextEdit builder と AccessKit node の API であり、非推奨の Ui / UiBuilder の同名メソッドではないことも確認した。

この追補は実装中のソース照合であり、独立レビューではない。コンパイル・テスト・clippy・warning gate は実行しておらず、警告基準ファイルも変更していない。`cargo fmt` と `git diff --check` は成功。コンパイルの成否と warning gate の結果は共有 runner の再確認待ち。

この修正に直接対応する既存テストの完全名は次の3件。新しいテストは追加していない。

- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adoption_reveals_current_once_then_preserves_user_scroll`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_keyboard_repeatedly_moves_past_virtualized_edges`
- `ui_main::address_breadcrumb::tests::breadcrumb_minimum_width_keeps_actual_controls_and_edit_region_inside_bar`

最初の再確認は次の filter。後述の広い関連範囲の filter も引き続き有効。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::toolbar_bg_menu_1876_tests::) | test(ui_history_field::breadcrumb_button_tests::) | test(wheel_input::tests::)'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
```

snapshot は PNG 生成・確認が未実施なら、後述の `UPDATE_SNAPSHOTS` 手順が必要。

## 変更ファイルと要点

- `src/ui_main/address_breadcrumb.rs`（新規）: Windows component による階層分割、幅配分・「…」、入力域、矢印のメニュー・サブメニュー、可視行描画・採用時の reveal・上下端のフォーカス移動。短命 `breadcrumb-scan`、列挙要求の取消・破棄、perf の2イベント、snapshot fixture。
- `src/ui_main.rs`: §2.2 の表示条件、次 pass からの編集開始、編集終了と場所・世代による復帰判定、右クリックメニューの Esc、最終階層の種別、履歴付き最小幅、`AddressBarNav::Breadcrumb`。既存の入力域上下余白のクリックも同じ編集開始へ接続。
- `src/app.rs` / `src/app/update_phases.rs`: main の一時状態2つ、ROOT 共通末尾での列挙清掃、2つの dispatch owner とその sibling match を Physical/MainWorker に統合。
- `src/folder_tree.rs`: Ctrl ナビと候補判定・同名本整理・ソートを共有する列挙。実フォルダ属性を再 syscall せず返し、パンくず側だけ隠し除外・read_dir の Err・取消を扱う。
- `crates/egui-ime/src/lib.rs` / `src/ime_focus.rs`: id 版 `request_singleline_focus_id`。既存の response 版も同じ本体を呼び、矢印保護と文字入力の契約を一緒に登録。
- `src/ui_history_field.rs`: TextEdit を作らず階層表示のまま開く履歴 ▼。上下の端停止・Enter・wheel・テーマを維持し、選択は既存の `RecentFolder` へ返す。
- `src/ui_toolbar_layout.rs`: パンくずの最小幅を外側の配置判定へ渡す入口。
- `src/lib.rs`: snapshot 用の純描画 fixture の公開。
- `src/app/tests/address_breadcrumb_tests.rs`（新規）/ `src/app/tests.rs`: 本物の App の headless 実入力・状態遷移・dispatch・種別・履歴の回帰。
- `src/app/tests/typing/mod.rs` / `dialogs.rs` / `addr_click_after_fs_close.rs`: 階層表示時は入力域をクリックし、release pass の契約と次 pass の TextEdit を分けて検査。期待を弱めず、設計どおり Address の readiness を frame 4 に変更。
- `src/app/pinned_search/history_tests.rs`: 編集中の履歴 pointer 検査は入力域から開始。未フォーカスの TextEdit の予約検査は未確定パスの説明・入力状態を明示し、元の予約保護検査を維持。
- `src/ui_main/toolbar_bg_menu_1876_tests.rs`: 階層名・矢印の右クリック、入力欄のメニュー、履歴込みの小画面・配置境界の実 geometry 検査。`src/ui_main.rs` 内の既存 full-editor 配置2件も入力域のクリックへ追従。
- `tests/ui_snapshot.rs`: `folder_address_breadcrumb_light` の定義。PNG は共有 runner が生成・比較済みで、利用者の目視確認も完了。
- `htdocs/mimageviewer/manual/grid.html` / `docs/spec.md`: 場所欄の操作説明。マニュアルにバージョン固有表記・実装用語は追加していない。
- `docs/ui-responsiveness.md` / `docs/ui-snapshot-policy.md` / `docs/architecture-overview.md` / `docs/async-architecture.md` / `docs/keymap-spec.md`: 応答性・所有境界・snapshot 引き継ぎ・固定入力の記録。
- `docs/breadcrumb-999-plan.md` / `docs/next-release-backlog.md` / 本書: 実装記録・バックログの状況と実行待ちの引き継ぎ。

## 設計との差・実装判断

- 新しい設定・永続データはない。§2.2 の4条件は維持。
- native ZIP の列挙開始は `zip_nav` を外し（`src/app.rs:42884`）、`current_folder` と `address` を ZIP のパスへ先行更新する（同 `42936`、`42941`）。設計の「読み込み中は説明文字列で自然に除外」という前提には、この経路だけ例外があった。既存 `zip_enumerate_pending.zip_path` と `current_folder` が一致する場合も仮想末端と判定することで、表示条件を足さず、拡張子・syscall・新しい状態・操作制限を使わず補完した。
- `update_zip_nav_address` の実呼出し2箇所（`src/app.rs:43641`、`44115`）は、初回採用の `install_loading_items_inner` または階層再構築の `install_new_items` を通り、共通の `install_new_items_inner` で世代が進む（同 `49003`）。同 helper 自体への編集リセットは不要。実採用と同じ順序の重なりテストを置いた。
- 履歴 ▼ は旧 TextEdit suffix と不可分だったため、階層表示専用の popup 描画入口を追加。入力の予約を作らず、旧 TextEdit の履歴経路は維持した。
- 初回実装中の別コンテキストの自己確認 (正式の独立レビューではない) で、履歴付き横間隔の予約漏れ、ZIP 待機中の末端誤判定、履歴 helper・入力域の上下余白の接続を直した。その後、統括から正式の独立実装レビュー r1 (Sol / xhigh、ACCEPT WITH CHANGES) を受領し、今回の P2 2件への対応を上の追補に記録した。修正後の独立レビュー結果は未受領。いずれもビルド・テスト・実機確認の結果ではない。

## 実施済み・未確認

- 実施済み: `cargo fmt`（引数なし）、`git diff --check`、`python scripts/check_ui_glyphs.py`（危険なグリフ0件）。
- 利用者の明示指示により、実装側では cargo の build・test・check・clippy は実行していない。HEAD `8fdc2fc9f` のコンパイル成功、関連 lib 366件中15件失敗、egui-ime 33件と統合 snapshot の成功を利用者から受領。今回の修正後のコンパイル・テスト・warning gate は再確認待ち。
- snapshot の PNG は共有 runner で生成・比較済みで、利用者が見た目を確認済み。作業開始時から untracked の PNG をそのまま保持し、今回変更していない。
- 製品 exe は起動していない。検証バイナリも、ビルド禁止の指示に従い未作成。実機の IME・マウス・ネットワーク先の応答性は未確認。
- commit・ブランチ操作はしていない。既存 ignored の coalesced-input 2件は ignored のまま、期待は維持。

## 共有 runner 向け nextest filter

まず lib の関連範囲（列挙の共有化を含む）を確認する。以下は引き継ぐコマンドであり、この worktree で実行した記録ではない。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(app::tests::address_breadcrumb_tests::) | test(folder_tree::) | test(ui_history_field::) | test(app::tests::typing::) | test(ui_main::toolbar_bg_menu_1876_tests::) | test(ui_main::section207_tests::) | test(app::pinned_search::history_tests::) | test(app::tests::direct_navigation_worker_scan::) | test(ime_focus::) | test(keyboard_input::)'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
cargo nextest run -p egui-ime --lib
```

snapshot の新 baseline の生成・目視確認は完了。再比較は既存の PNG を使い、`UPDATE_SNAPSHOTS` は設定しない。

関連テストが成功した後の共通 gate は `docs/development-build-and-test.md` の台帳と再利用条件に従う。既存 ignored の2件は上の通常 filter では実行されない。

## 追加・変更したテストの完全名

以下に追加テストと、共通 fixture の変更で追従した既存テストを列挙する。すべて実行待ち。

### 新規・階層/幅/メニュー/worker

- `ui_main::address_breadcrumb::tests::breadcrumb_new_request_enumerates_on_worker_instead_of_ui_thread`
- `ui_main::address_breadcrumb::tests::breadcrumb_segment_and_overflow_items_return_their_physical_paths`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_folder_click_navigates_and_closes_parent`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_folder_enter_navigates_instead_of_entering_submenu`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_right_arrow_opens_submenu_and_leaf_click_closes_chain`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adopts_pending_result_without_ui_enumeration`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_loading_failure_and_empty_are_disabled_rows`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adoption_reveals_current_once_then_preserves_user_scroll`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_keyboard_repeatedly_moves_past_virtualized_edges`
- `ui_main::address_breadcrumb::tests::breadcrumb_width_keeps_input_and_reserves_overflow_before_suffix`
- `ui_main::address_breadcrumb::tests::breadcrumb_width_all_segments_and_single_long_root`
- `ui_main::address_breadcrumb::tests::breadcrumb_minimum_width_keeps_actual_controls_and_edit_region_inside_bar`
- `ui_main::address_breadcrumb::tests::breadcrumb_components_drive_unc_verbatim_trailing_and_book_leaf`
- `ui_main::address_breadcrumb::tests::breadcrumb_cleanup_cancels_only_unseen_requests_and_drop_cancels_rest`
- `ui_main::address_breadcrumb::tests::breadcrumb_virtual_menu_repeated_keyboard_steps_cross_visible_edges`

### 新規・App実入力/採用/dispatch

- `app::tests::address_breadcrumb_tests::click_prepares_selection_then_first_text_frame_replaces_full_path`
- `app::tests::address_breadcrumb_tests::first_paste_frame_replaces_path_and_does_not_paste_into_grid`
- `app::tests::address_breadcrumb_tests::first_arrow_frame_keeps_text_focus_and_grid_selection`
- `app::tests::address_breadcrumb_tests::press_and_release_in_separate_frames_enters_only_after_release`
- `app::tests::address_breadcrumb_tests::escape_restores_original_address_and_breadcrumb_buttons`
- `app::tests::address_breadcrumb_tests::outside_click_restores_original_address_after_focus_loss`
- `app::tests::address_breadcrumb_tests::secondary_activation_enters_edit_without_opening_popup`
- `app::tests::address_breadcrumb_tests::text_context_menu_and_its_escape_keep_address_editing`
- `app::tests::address_breadcrumb_tests::accessibility_click_activates_edit_but_tab_does_not`
- `app::tests::address_breadcrumb_tests::finish_edit_preserves_new_folder_and_same_folder_generation_adoption`
- `app::tests::address_breadcrumb_tests::zip_list_adoption_keeps_new_address_when_edit_finishes`
- `app::tests::address_breadcrumb_tests::breadcrumb_dispatch_uses_address_enter_worker_route_at_both_dispatchers`
- `app::tests::address_breadcrumb_tests::enter_submits_edited_path_through_worker_without_opening_grid_image`
- `app::tests::address_breadcrumb_tests::explanatory_address_keeps_existing_text_input_operation`
- `app::tests::address_breadcrumb_tests::absent_effective_folder_and_drive_list_keep_existing_editor`
- `app::tests::address_breadcrumb_tests::adopted_directory_kind_wins_over_zip_suffix_and_conversion_uses_source_kind`
- `app::tests::address_breadcrumb_tests::drag_activation_waits_for_release_then_selects_full_path`
- `app::tests::address_breadcrumb_tests::omitted_address_pass_loses_focus_and_finishes_edit_on_return`
- `app::tests::address_breadcrumb_tests::global_local_search_and_snapshot_exclude_breadcrumbs_even_for_matching_path`
- `app::tests::address_breadcrumb_tests::empty_document_listing_keeps_final_segment_without_submenu`
- `app::tests::address_breadcrumb_tests::early_mounted_zip_pending_is_a_leaf_without_changing_display_conditions`
- `app::tests::address_breadcrumb_tests::breadcrumb_history_opens_without_edit_or_focus_reservation_and_navigates_recent`
- `app::tests::address_breadcrumb_tests::breadcrumb_input_band_padding_activates_the_editor_contract`

### 新規・列挙

- `folder_tree::breadcrumb_listing_tests::matches_ctrl_navigation_candidates_and_order_for_all_tree_sorts`
- `folder_tree::breadcrumb_listing_tests::filters_hidden_entries_without_changing_ctrl_navigation`
- `folder_tree::breadcrumb_listing_tests::missing_or_non_directory_is_error`
- `folder_tree::breadcrumb_listing_tests::cancelled_before_scan_returns_interrupted`
- `folder_tree::breadcrumb_listing_tests::cancel_during_inspection_discards_partial_listing`
- `folder_tree::breadcrumb_listing_tests::hidden_system_is_always_filtered_but_system_only_is_visible`
- `folder_tree::breadcrumb_listing_tests::directory_symlink_has_submenu`

### 新規・履歴ボタン

- `ui_history_field::breadcrumb_button_tests::breadcrumb_history_keyboard_stops_at_ends_and_enter_selects`

### 新規・背景メニュー/小画面配置

- `ui_main::toolbar_bg_menu_1876_tests::section1999_breadcrumb_compound_history_fits_small_viewport_and_layout_boundaries`
- `ui_main::toolbar_bg_menu_1876_tests::section1999_breadcrumb_segment_and_arrow_secondary_click_block_background_menu`
- `ui_main::toolbar_bg_menu_1876_tests::section1999_breadcrumb_input_context_menu_selects_full_path`

### 新規・snapshot

- `ui_snapshot::folder_address_breadcrumb_light`

### 既存・入力域クリック/既存編集/履歴予約の追従

- `app::tests::typing::typing_opening_readiness_measurement`
- `app::tests::typing::dialogs::typing_address_ascii`
- `app::tests::typing::dialogs::typing_address_zero`
- `app::tests::typing::dialogs::typing_address_ime`
- `app::tests::typing::dialogs::typing_address_unicode_text`
- `app::tests::typing::dialogs::typing_history_popup_edit_keeps_field`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_a_coalesced_enter_does_not_open_grid`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_a_coalesced_ctrl_a_selects_address`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_b_first_click_uses_last_idle_toolbar_rect`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_b_root_focus_gain_and_click_share_a_pass`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_b_focus_gain_between_press_and_release`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_c_next_root_pass_preserves_clicked_focus`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_d_press_then_release_enters_address_and_preserves_focus`
- `ui_main::toolbar_bg_menu_1876_tests::section1876_row_two_address_context_menu_selects_text`
- `ui_main::section207_tests::section207_reported_controls_keep_left_input_right_order`
- `ui_main::section207_tests::section207_production_layout_all_controls_and_positions_keep_input_usable`
- `app::pinned_search::history_tests::section1756_history_pointer_folder_over_facet`
- `app::pinned_search::history_tests::section1756_history_pointer_folder_over_facet_two_frames`
- `app::pinned_search::history_tests::section1756_history_pointer_immediately_after_open`
- `app::pinned_search::history_tests::section1756_history_pointer_immediately_after_open_two_frames`
- `app::pinned_search::history_tests::section1756_history_same_pass_arrow_click_reserves_next_pass_folder_keys_before_grid`

`addr_click_after_fs_close_a_coalesced_*` の2件は既存 ignored。`addr_click_after_fs_close_d_press_then_release_enters_address_and_preserves_focus` は従来の検査を次 pass の編集開始へ追従し改名したもの。

## 追補: §1.1021 ツールチップ (2026-12-08)

- vendor/egui に opt-in `Tooltip::for_enabled_in_popup` を追加。同 layer の open popup による
  抑止だけを外し、遅延・grace・スクロール／クリック後・drag・hover・1 layer 1 tooltip 等は
  内部判定を共有する。公開 `should_show_tooltip` と既定 API の挙動は維持した。
- vendor/egui に `Response::on_hover_text_in_popup` を追加し、候補／再帰の `draw_directory` と
  「…」の祖先行から呼ぶ。本体の helper は削除し、AccessKit の規則は既存の
  `Response::describe_for_accessibility` を共有する。tooltip 幅・Label の組み立ても private helper で
  `on_hover_text` と共有し、既定の挙動は変えない。本体テストの description の検査は維持する。
  省略の有無にかかわらず全行を対象とし、帯のセル／▶・履歴・エラー表示は変更しない。
- コード上の切り分け: overflow の `Popup::menu` は帯の Response の layer に登録される。
  祖先行は別の popup Area layer にあり、`SubMenu::show` を呼ばないため、その行の layer に
  open popup を登録する経路はない。候補／再帰のフォルダ行と同じ抑止原因には当たらない。
  下記 overflow テストで、遅延後の既定 `should_show_tooltip` が true になることも検査する定義。
  これはコード上の判断であり、サブ PC2 の実機で説明の有無を確認した結果ではない。
- 本体の追加回帰（`ui_main::address_breadcrumb::tests::`）:
  `breadcrumb_menu_folder_tooltip_waits_for_delay_with_submenu_open`（長名の省略／短名と既定 gate の維持）、
  `breadcrumb_menu_leaf_tooltip_after_leaving_open_sibling_submenu`、
  `breadcrumb_recursive_folder_tooltip_waits_for_delay_with_submenu_open`、
  `breadcrumb_overflow_truncated_row_tooltip_has_no_default_popup_gate`。
  grace は 0、入力時刻は各 step に明示する。遅延半分の非表示と、初回の不可視 sizing pass・
  幅の確定を経たフルパス本文の可視性を分けて検査する。列挙は既存 fixture へ注入し UI 列挙 0 回も検査。
- egui の追加回帰（`containers::tooltip::tests::`）:
  `section1021_default_tooltip_stays_suppressed_with_open_popup`、
  `section1021_popup_tooltip_waits_for_delay`。両テストを Tooltip API と
  `Response::on_hover_text_in_popup` の両経路へ拡張し、遅延後の可視本文は AccessKit ツリーで検査する。
- 設計担当の nextest filter: 本体は `test(ui_main::address_breadcrumb::tests::) and test(tooltip)`、
  egui は `test(containers::tooltip::tests::section1021_)`。周辺回帰は本体
  `test(ui_main::address_breadcrumb::tests::) or test(ui_history_field::breadcrumb_button_tests::)`、
  既存 snapshot は `test(ui_snapshot::folder_address_breadcrumb)`。
- 場所欄の製品側描画入口は ROOT の本体ツールバー（`render_toolbar` → `render_address_bar` →
  `address_breadcrumb::show`）だけ。detached の述語・viewport 配送・計画書は変更していない。
  backlog は設計担当が更新する。既定の説明表示の修復なので manual／製品ページの変更は不要と判断した。
- 指示どおり cargo・ビルド・テスト実行・製品起動・PNG 生成／更新・コミットは未実施。
  コンパイル・追加回帰・周辺回帰・実機の確認は設計担当の共有 runner／検証へ引き継ぐ。
  実装側では直接 `rustfmt --edition 2024`、`git diff --check`、
  `python scripts/check_ui_glyphs.py`（dangerous glyph 0 件）の成功を確認した。

## 追補: §1.1035 ドライブの ▶ (2026-12-10)

独立レビュー r1 の P2 修正: `src/app.rs` は変換対象の拡張子がある場合だけ種別の補完と `PathIsFile` span を評価する順へ変更し、分岐の結果を変えずにドライブルート等の UI 属性取得を省いた（後段の `pending_auto_fs_open` は通常の場所欄・パンくずの `auto_fullscreen=false` で属性取得せず、変更なし）。`app::tests::address_breadcrumb_tests::breadcrumb_drive_menu_selection_dispatches_physical_main_worker` はクリック／Enter の両方で選択前後と採用後の属性取得回数不変を追加し、`app::tests::close_nav_801::close_nav_801_inference_sessions_held_does_not_block_pdf_return_handler` は拡張子なしの親で `PathIsFile` の段が無いことへ追従したため、既存の下記 filter に `test(app::tests::close_nav_801::)` も加える（ビルド・テストは未実行）。

worktree `G:\home\mimageviewer-drivemenu` / branch `claude/drive-menu-1035`。
正本は [設計 r10 §12](breadcrumb-999-plan.md#12-11035-ドライブの--2026-12-10設計-r10)。
実装とテスト定義を追加した段階で、コンパイル・テスト・PNG・独立実装レビューは未確認。
実装担当のモデルが指定の GPT-6.1 Sol / high であることは確認できていない。

### 変更ファイルと判断

- `src/ui_main/address_breadcrumb.rs`: 常に帯の最も左の 14pt のセル、専用 popup ID、MainPopup の所有、型付き `Dir` / `Drives` の列挙キーと関数ポインタ経由の worker 取得、ドライブ行の再帰描画と計装、固定 fixture、単体・描画・メニュー・wheel 回帰。
- `src/app/tests/address_breadcrumb_tests.rs`: 固定のルートのクリック／Enter から MainWorker の走査・採用までの回帰、既存の所有の4試験へ Drives を追加。
- `src/lib.rs`: `draw_address_breadcrumb_drives_snapshot_fixture` の公開。
- `tests/ui_snapshot.rs`: `folder_address_breadcrumb_drives_light` の定義。
- `docs/spec.md`、`docs/ui-responsiveness.md`: 各1文の仕様と worker 境界の追記。
- `docs/breadcrumb-999-plan.md` §12.7、本書: 実装と検証の引き継ぎ。

両 dispatcher の `AddressBarNav::Breadcrumb` → Physical / MainWorker は既存の
`app::tests::address_breadcrumb_tests::breadcrumb_dispatch_uses_address_enter_worker_route_at_both_dispatchers`
を維持し、下記の filter に含める。新規の App 試験は実際のメニューの選択とこの経路の接続を検査する。

設計変更はない。既存の `available_drives()` は `Vec<PathBuf>` を返すため、取得関数ポインタも
`fn() -> Vec<PathBuf>` とした。独自の取得失敗処理は足さず、既存の worker 開始失敗・切断と
`Failed` の表示を使う（失敗表示テストはエラーの注入）。最小幅が14pt増えることと、幅の境界で
祖先が「…」へ入る／外側が早く折り返すコストは設計§12.5のとおり。
detached・全画面・Remote の製品経路、マニュアルは編集していない。

### 共有 runner の filter と未確認事項

以下は設計担当への引き継ぎであり、実装担当は実行していない。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(app::tests::address_breadcrumb_tests::) | test(ui_history_field::breadcrumb_button_tests::) | test(ui_main::section207_tests::) | test(ui_main::toolbar_bg_menu_1876_tests::) | test(app::tests::direct_navigation_worker_scan::)'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb)'
```

新規PNGは `folder_address_breadcrumb_drives_light`。既存の `folder_address_breadcrumb_light`、
`folder_address_breadcrumb_history_{light,dark}`、`folder_address_breadcrumb_menu_light`、
`folder_address_breadcrumb_submenu_light`、`folder_address_breadcrumb_menu_large_light` も先頭セル分を更新し、
計7枚を目視した後、更新指定なしで比較する。新規 fixture は固定の C: / D: / E:（現在 E:）と、
各 `Dir(root)` の空の Ready を注入し、App・実ドライブ・実列挙 worker を使わない。

cargo の build/test/check/clippy・製品 exe 起動・git の commit/branch/reset/stash は依頼に従い未実行。
検証バイナリも未作成。実機のクリック・キー・ネットワーク／リムーバブルドライブの応答性、
perf の出力、snapshot の生成と目視は未確認。独立実装レビューは別担当が行う。
実装側では `python scripts/check_ui_glyphs.py`（危険なグリフ0件）と `git diff --check` の成功を確認した。
最終整形は `cargo fmt`（引数なし）を使う。作業中に別途変更されたマニュアルの差分には触れていない。

### 追加・変更したテストの完全名

以下の一覧はテスト定義の差分であり、成功の記録ではない。型付きキーだけに追従した既存テストも含む。

Added (13):

```text
ui_main::address_breadcrumb::tests::breadcrumb_drives_request_calls_injected_provider_on_worker_and_builds_rows
ui_main::address_breadcrumb::tests::breadcrumb_drives_cleanup_and_drop_cancel_pending_requests
ui_main::address_breadcrumb::tests::breadcrumb_drives_worker_discards_result_cancelled_during_provider_call
ui_main::address_breadcrumb::tests::breadcrumb_drives_pending_adoption_click_and_enter_navigate_and_close
ui_main::address_breadcrumb::tests::breadcrumb_drives_loading_failure_and_empty_are_disabled_rows
ui_main::address_breadcrumb::tests::breadcrumb_drives_closing_popup_cancels_unshown_pending_request
ui_main::address_breadcrumb::tests::breadcrumb_drives_hover_and_right_open_dir_root_submenu
ui_main::address_breadcrumb::tests::breadcrumb_drives_adoption_reveals_current_once_and_preserves_user_scroll
ui_main::address_breadcrumb::tests::breadcrumb_drives_unc_and_verbatim_have_no_selected_row
ui_main::address_breadcrumb::tests::breadcrumb_drives_cell_stays_left_of_overflow_at_small_200_percent_layout
ui_main::address_breadcrumb::tests::breadcrumb_drives_line_and_point_wheel_scroll_only_the_open_menu
app::tests::address_breadcrumb_tests::breadcrumb_drive_menu_selection_dispatches_physical_main_worker
ui_snapshot::folder_address_breadcrumb_drives_light
```

Modified (20):

```text
ui_main::address_breadcrumb::tests::breadcrumb_new_request_enumerates_on_worker_instead_of_ui_thread
ui_main::address_breadcrumb::tests::breadcrumb_menu_page_wheel_uses_final_nested_target_for_whole_batch
ui_main::address_breadcrumb::tests::breadcrumb_menus_line_wheel_leaves_no_tail_on_all_close_routes
ui_main::address_breadcrumb::tests::breadcrumb_menu_line_wheel_preserves_reveal_and_clamps
ui_main::address_breadcrumb::tests::breadcrumb_menu_line_wheel_overlapping_submenu_uses_deepest_target
ui_main::address_breadcrumb::tests::breadcrumb_menus_hidden_with_pointer_move_preserve_fresh_background_wheel
ui_main::address_breadcrumb::tests::breadcrumb_menu_line_wheel_only_scrolls_hovered_nested_menu
ui_main::address_breadcrumb::tests::breadcrumb_popup_owner_excludes_other_retained_popups
ui_main::address_breadcrumb::tests::breadcrumb_menu_adopts_pending_result_without_ui_enumeration
ui_main::address_breadcrumb::tests::breadcrumb_menu_loading_failure_and_empty_are_disabled_rows
ui_main::address_breadcrumb::tests::breadcrumb_menu_folder_tooltip_waits_for_delay_with_submenu_open
ui_main::address_breadcrumb::tests::breadcrumb_menu_leaf_tooltip_after_leaving_open_sibling_submenu
ui_main::address_breadcrumb::tests::breadcrumb_recursive_folder_tooltip_waits_for_delay_with_submenu_open
ui_main::address_breadcrumb::tests::breadcrumb_menu_hover_visible_and_partly_visible_rows_opens_submenu
ui_main::address_breadcrumb::tests::breadcrumb_minimum_width_keeps_actual_controls_and_edit_region_inside_bar
ui_main::address_breadcrumb::tests::breadcrumb_cleanup_cancels_only_unseen_requests_and_drop_cancels_rest
app::tests::address_breadcrumb_tests::breadcrumb_opening_click_claims_same_batch_f12_delete_and_grid_shortcuts
app::tests::address_breadcrumb_tests::breadcrumb_open_and_escape_same_batch_releases_owner_next_pass
app::tests::address_breadcrumb_tests::breadcrumb_popups_keep_arrow_keys_out_of_grid_before_row_focus
app::tests::address_breadcrumb_tests::breadcrumb_popups_block_independent_global_delete_and_grid_shortcut_entries
```
