# 第7段: 20件の失敗への修正（検証待ち）

先頭 `1a2b5b0d2`。ログrunB6.txtと製品のイベント・描画経路を照合して判断した。コンパイル・試験は依頼者が担当し、この段では実施していない。kittestのアクセシビリティ検査・max_steps・既存の高さ下限は変更していない。

| 番号 | 製品／試験の判断と変更理由 | 変更箇所・検査 |
| --- | --- | --- |
| 1 | 製品。幅100の無名ComboBoxは分類ではなく、ジェスチャ管理の画面選択。明示名「ジェスチャを管理する画面」を付けた。操作カスタマイズ内の他のComboBoxも、分類・画面・入力・候補場所・通常ホイール・右ドラッグ・短い右クリック・コンパクト入力の明示名を照合した | by_input.rs。11件の既存試験を維持。管理→操作選択→検索→候補／重複移動／描き直し／親停止／削除の後続assertもコードで追った。実行して通ったとの主張ではない |
| 2 | 試験。製品は操作行のclickでcancel_captureを呼ぶ。旧試験は閉じた配置の後に編集を直接再開し、再描画前の操作行座標をクリックしていた。実際の「キーを追加」で再開して描画を確定してから、取り込み中の操作変更を検査する | closing_key_editor_changing_operation_and_input_cancel_capture。停止の期待は不変 |
| 3 | 製品。有効なGridコマンドと同じ操作のFs用の無効別名が、検索中の表に同時に出る。現在の画面に使えるGrid/Fs同族コマンドがある場合、その使えない文脈別名を除く。他の選べない操作と理由の表示は維持する | candidates.rs::inventory。d2_eight_new_actions_have_catalog_candidates_categories_and_one_ownerで一致が厳密に1件であることも検査 |
| 4 | 両方。操作詳細と非空の割り当てを合わせて読み上げる製品仕様へ変更。旧試験の「説明だけと完全一致」は仕様に不足するので、操作詳細・キー・マウス・ジェスチャ・リングを確認する期待へ拡張。空の欄を読まない検査も追加 | by_operation.rs。current_rows_keep_lazy_tooltips_and_accessible_full_descriptions。ホバーの遅延生成検査も維持 |
| 5 | 製品。編集用ScrollAreaのauto_shrink=falseが自然内容高へ縮むことを妨げるため、縦だけ自然高へ縮める。予約高は引き続き実内容と外枠消費から算出し、一覧へ空き高さを返す | by_operation.rs。measured_editor_gives_unused_height_to_list_and_keeps_footer_at_small_sizesの下限・不要スクロール・再測定停止の検査は変更なし |
| 6 | 製品。8方向のGridは前フレームの列測定を繰り返す。幅を先に半分ずつ決めた2列×4行のhorizontal配置へ変更し、Gridの再測定をなくす | by_input.rs::ring_overview。stage3_actual_ring_overview_switches_the_selected_directionのrun上限は変更なし |
| 7 | 試験。ログの2件は割り当てチップの手描きLabelと、子TextRunを持つ全文ホバーのLabel。全文表示を見たいので後者を指定し、1件であることを検査する。5列の実画面と編集欄の全文比較は維持 | stage3_long_key_is_available_in_real_five_columns_and_editor |
| 8 | 試験と製品。図は横スクロール欄の中にあり、試験の「見える所まで送る」が縦の親へ届かない。egui 全体の動きを変える案は、ほかの画面にも効くため採らない (設計担当の決定)。試験は図全体が見える大きさの窓で押す。利用者は縦のスクロールで図へ届く。「選んだキーを追加」は選択前も無効ボタンとして置き、選択で配置の高さが変わらないようにする | by_operation.rs、stage5_diagram_validation_preserves_the_buffer_before_rejecting_a_modified_hold_key (Ctrl+F15 の選択確認を追加) |
| 9 | 製品。自前の選択行は状態を書き換えるが描画更新を要求していなかった。描画所有者で入力／画面の切替前後を比べ、切替時だけ次フレームを要求し、旧選択の未登録表示を消す。下書きは変更しない | mod.rs。stage5_recording_selects_an_unregistered_input_and_leaving_discards_itの1回のrun後に消える期待は不変 |
| 10 | 変更しない。画面名の意図した画像差分は依頼者が更新する | operation_customize_diff_preview_snapshotと画像ファイルは未変更 |

製品の新しい読み上げ内容・管理画面の選択欄名・リングの配置・図の選択前の無効ボタンが見え方の変更点。設計上の所有状態や保存形式は変えていない。グリフ検査は終了コード0。コンパイル、回帰試験、PNG比較、実機確認は未実施。
