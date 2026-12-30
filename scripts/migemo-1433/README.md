# §1.1433 Migemo の試作の道具

結果は [docs/migemo-1433-trial.md](../../docs/migemo-1433-trial.md)。mIV 本体のビルドには入らない。
取得物と作った辞書はコミットしない。置き場所は `G:\home\miv-migemo\`。

| ファイル | 役目 |
| --- | --- |
| `dump_mecab_dic.py` | UniDic の `sys.dic` から `lex.csv` を取り出す |
| `extend_dict.py` | `build.py` が落とす語 (送り仮名つき・漢字かな混じり) を足した辞書を作る (比較用) |
| `names.tsv` | 試作用に作ったファイル名 333 件と、名前の中の語のローマ字 |
| `bench/` | 辞書を圧縮し、当たる割合・余計な当たり・速さを測る Rust の道具 |
| `run-speed.ps1` | 速さだけを別の PC で 3 回測る |

手順 (`<work>` = `G:\home\miv-migemo`):

1. `<work>\download\yamd\src` と `<work>\download\rustmigemo\src` に、文書に書いたコミットを取得する。
2. UniDic の zip から `sys.dic` を出し、`python -I dump_mecab_dic.py <sys.dic> <work>\work\lex.csv`。
3. `<work>\work` に `single_kanji.tsv` を写し、そこで `python -I -X utf8 ..\download\yamd\src\build.py`。`migemo-dict` ができる。
   Mozc の表を使わない辞書は、空の `single_kanji.tsv` を置いて同じことをする。
4. `bench` を `<work>\bench` へ写して `cargo build --release --offline`。
5. `migemo-bench build migemo-dict base.dict`、続けて `info` / `hits` / `cross` / `noise` / `symbols` / `speed`。
   先頭に `--joined` を付けると、語をつないで探す照合 (`joined.rs`) になる。

比較用の環境変数: `MIGEMO_ONE_WORD` (`--joined` を 1 語だけの規則にする)、`MIGEMO_TAIL` (打ちかけの最後の語の最短の仮名数、既定 2)、
`MIGEMO_GEN=list` (rustmigemo の古い正規表現の作り方)。
