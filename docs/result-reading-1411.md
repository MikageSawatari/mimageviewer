# §1.1411 検索の結果から開いても、直前のフォルダ・本の読書位置を変えない

2026-12-30。検索の見直しの枝の広い直し (`b0fda05dc`) から、Ctrl+G と Everything の分だけを master へ入れた物。

## 何が起きていたか

読書位置と内容の識別は、いまの場所 (`current_folder`、書庫なら `zip_nav`) を鍵にして記録する。Ctrl+G と Everything の結果は、直前のフォルダ・本の場所を残したまま行だけを差し替える。そのため結果から画像を開いてページを送ると、結果の中の順番が、直前のフォルダ・本の読書位置として記録された。

## 決まり

- **いまの行が Ctrl+G / Everything の結果の間は、入れ物の記録をしない。** 判定は `App::current_rows_are_global_search_results` の 1 か所で、行と一緒に入れ替わる `projection_recipe` が `Search(Global)` かどうかを見る。検索欄が開いているか (`global_search.active`) は使わない。検索を閉じて元の行が入るまでの間も、残っている結果の行に正しく効く。
- 止めるのは、読書位置 (`current_book_resume_key` が None を返す。メーターとページの識別も同じ入口) と、入れ物の内容の識別 (`record_current_container_content_identity`)。行そのものの編集・★・タグの記録は止めない。
- 結果から開いた本物のフォルダ・本は、行が入った時に判定から外れ、今までどおり記録する。
- 別ウィンドウは自分の行で判定する。

## 変えていない所

★固定した一覧、タグ・お気に入り検索・レーティング・スマートフォルダ・フォルダ配下の展開・コレクションでの記録、閲覧履歴、終了時のカーソル。これらを含む広い直しは、検索の見直しと一緒に入れる。すでに書き換わった読書位置は元に戻らない。

## 試験

`section1411_*` (`src/app/book_resume_meter_tests.rs`、`src/app/tests/everything_close_return.rs`、`src/global_search_ui.rs`)。実機での確認はしていない。
