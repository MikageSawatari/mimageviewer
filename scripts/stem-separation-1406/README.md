# 曲のパート分けの試作 (§1.1406)

調査用。製品からは使わない。§1.1412 (ボーカルを楽器に置き換える) の道具は、2026-12-30 に見送りになった試作の記録。結果と経緯は [docs/stem-separation-1406-research.md](../../docs/stem-separation-1406-research.md)。

モデル・venv・音・結果は `G:\home\miv-stem-fission\` (環境変数 `MIV_STEM_ROOT` で変更可) に置き、コミットしない。
venv の Python で実行する。GPU を使うもの (`run_upstream.py`、`--device cuda` の `export_onnx.py`、`--provider dml` の
`compare_onnx.py`) は共有の `run-heavy.ps1 -Gpu` を通す。

| ファイル | 役割 |
| --- | --- |
| `make_test_song.py` | 自作の試験音 (24 秒、または `--seconds 180` で楽器を増やした 3 分) と、その正解のパート |
| `run_upstream.py` | 配布元のコードのままの分離 (`--model kim` で Kim 版)。時間とメモリ |
| `chunking.py` / `check_processing.py` | 重なりを減らした区切り方と、モデル以外の処理 (つなぎ目・ずれ・音量) の確認 (CPU) |
| `portable_model.py` / `check_portable.py` | ONNX 向けに書き直したモデルと、配布元との一致の確認 (CPU) |
| `kim_model.py` / `check_kim.py` | 比較用の Kim 版 (ボーカルだけ) と、重みが合うことの確認 (CPU)。参照したコードとライセンスは先頭に記載 |
| `export_onnx.py` / `compare_onnx.py` | ONNX への書き出しと、ONNX Runtime での誤差・時間・メモリ |
| `check_real.py` | 本物の重みでの、書き直したモデルと配布元との一致の確認 (CPU)。乱数の重みの確認だけでは間違いを見逃した |
| `prepare_kit_data.py` / `kit_bench.py` / `kit-*.ps1` | 別の PC で測る一式。PyTorch もインストールも要らない。`kit-build.ps1` が組み立て、`kit-run-all.ps1` が順に測る |
| `make_page.py` / `page_template.html` | 聴き比べページ |
| `vocal_pitch.py` | (最初の試作) 分けたボーカルの高さを曲全体で追う (§1.1412)。学習したモデルは使わない |
| `vocal_to_notes.py` | (最初の試作) 分けたボーカルを、整えた音符に直す (§1.1412)。整え方の値は先頭にまとめてある |
| `vocal_notes_data.py` | 正解の音符が分かる自作の歌と、音符を見つける 3 つの方法の比較 |
| `make_notes_page.py` / `notes_page_template.html` | ボーカルを楽器に置き換える聴き比べページ。4 つの楽器は録音、オルゴールは計算で作る |
| `sampled_instruments.py` | 取得した録音で音符を鳴らす。そのまま動かすと、録音ごとの高さと鳴り始めを一覧にする |
| `fetch_instruments.py` | `instrument-downloads.csv` の 99 ファイルだけを取り、大きさとハッシュを照合する |
| `instrument-sha256.csv` / `VSCO-2-CE-LICENSE.txt` | 取得した楽器の録音の SHA-256 と、許諾 (CC0) の写し |
| `melody_line.py` / `melody_notes.py` | 作り直した検出。左右の中央から主旋律の線を追い、つながった音符と、上限つきのハモリにする |
| `make_melody_page.py` / `melody_page_template.html` | 旋律がどこで崩れるかを聴き比べるページと、その図 |
| `vocal_tone.py` | 分けたボーカルから歌詞だけを消す。音符も高さも探さない |
| `make_tone_page.py` / `tone_page_template.html` | その聴き比べページ |
| `check_directml_glu.py` | DirectML が GLU を取り違えることを、数値 32 個で示す |
| `pitch-note-models.csv` | 比べる候補の学習済みモデルの一覧 (URL・大きさ・コードと重みの許諾)。取得は中止 |
| `note-probe/` | EffeTune の検出部 (Classic / Event) と mIV の HarmNet から音符と確率を書き出す道具。`ROOT/notes/cpp` と `ROOT/notes/harmnet` に置いてビルドする。EffeTune のコードはコミットせず、`prepare.py` が手元の写しから作る |
| `instrument-downloads.csv` | 取得の了承を受けた楽器の音の一覧 (§1.1412、URL・大きさ・ハッシュ・許諾) |
| `compare-tool/` | 利用者が自分の曲で A と B を聴き比べる窓。`build.ps1` が `G:\home\miv-stem-compare-4parts\` に組み立てる (4 パートのつまみ付き。最初の版は `G:\home\miv-stem-compare\`)。使い方は同じ場所の `readme.txt` |
| `compare-tool/check_sound.py` / `check_window.py` / `check_gpu.py` | その確認。読み込み・つなぎ目・切り替えを数値で、窓の操作を画面に出ない別のデスクトップで、モデルの結果を PyTorch の参照と比べて。音は鳴らさない |
| `speech-lines.ps1` / `speech-lines.txt` | セリフの試験音。Windows に入っている日本語の声で、自作の文を読み上げてファイルに書く |
| `original_kim.py` | 参照した Kim 版の元のコードを、書き換えずに本物の重みで動かす (足りないパッケージは小さな代わりで補う) |
| `check_speech.py` | セリフだけの部分に A の声が残る理由の切り分け。`make` → `dml` (GPU) → `torch` (CPU) → `report` の順 |
| `opus-check/` | 分けた音を Opus 160 kbps にした時の大きさ・差・位置のずれ・シーク。`build.ps1` で `opuscheck.exe` を作り、`measure.py` が数値を出す。`kit-run.ps1` はサブ PC で時間を測る |
| `mockups.py` | 設計書の見本の画像。製品の画面のスナップショットにボタンと小窓を描き足す |
