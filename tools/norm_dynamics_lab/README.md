# 強弱の大きい曲の聴き比べ用の試作 (§1.1377)

製品には入らない試作。設計と決まりは [docs/normalize-dynamics-plan.md](../../docs/normalize-dynamics-plan.md)。

```powershell
python tools\norm_dynamics_lab\run.py --out C:\home\mimageviewer\target\review-audio\1377-2 --synth
python tools\norm_dynamics_lab\run.py --out C:\home\mimageviewer\target\review-audio\1377-2 "D:\music\a.flac" --excerpt auto
```

- `--excerpt auto` は大小の差が大きい所を選んで書き出す。`90:120` は 90 秒目から 120 秒、`all` は全部。測定と処理は常に曲全体。
- `--stream N` は音声トラックの番号。
- 必要なもの: numpy・scipy・numba・soundfile・Pillow。復号と測定は `vendor/ffmpeg/bin` の LGPL 版 DLL を使う (PATH の ffmpeg は使わない)。
- 曲と書き出した音はコミットしない。

| ファイル | 中身 |
| --- | --- |
| `ff.py` | 製品と同じ `ebur128` フィルターで復号と測定 |
| `dsp.py` | 測定、足すゲインと戻りの遅いリミッター (D)、昔ながらの圧縮カーブ (C)、参考の Auto Leveler 相当 |
| `synth.py` | 合成音 4 種 |
| `run.py` | 書き出し。自前の測定と FFmpeg の値が合うことも検査する |
| `figure.py` / `page.py` | 図 / 同じ位置のまま切り替えるページ |
| `mock_popup.py` | Norm の小窓の見本の画像 (`docs/normalize-boost-1377/`) |
| `golden.py` | 段 2 の Rust DSP 比較用ベクトルを `testdata/normalize-boost/` に生成 |

```powershell
python tools\norm_dynamics_lab\golden.py
```

比較に使う 48 kHz の合成音は整数の線形合同式から生成する。実音声ファイルは使わず、試作の `slider_gain` と `slow_limiter` の出力だけを間引いて保存する。
