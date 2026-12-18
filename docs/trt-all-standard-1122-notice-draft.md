# §1.1122 TensorRT パック r2 の NOTICE / LICENSE の文面の案 (利用者の確認用)

作成: ClaudeCode (設計担当)、2026-12-17。Q1 の決定 (`NOTICE-models.txt` と `LICENSE-models.txt` を足す) に基づく案。法的な判断は利用者。

## この案で変えるもの

| ファイル | 変更 |
| --- | --- |
| `NOTICE-models.txt` (新規) | パックに入る 7 つのエンジンの元のモデルごとに、作者・ライセンス・出どころ・TensorRT のエンジンに変換したことと、その内容を書く |
| `LICENSE-models.txt` (新規) | BSD-3-Clause (Real-ESRGAN)・MIT (Real-CUGAN)・WTFPL (NMKD-Siax) の全文と、CC BY 4.0 の URL |
| `NOTICE-NVIDIA.txt` (今のファイルの改訂) | 「pack v2」を「pack v3」に直す。エンジンの段落の「配布は TensorRT の補足条項の runtime の配布の条項に従う」という断定を外し、MangaJaNai のアドオンと同じく事実だけを書く |

- 出どころの書き方は、高画質の追加モデルのパックの `NOTICE` (v6.3 で配布中) と同じ考え方にした: 記録で確かめられることだけを書き、
  確かめられないこと (元の ONNX をいつどこから取ったか、mIV が変換したか) は「記録が無い」と書く。
- 既存の 4 モデル (x4plus・Anime 6B・NMKD-Siax・DeJPG) の公開済みのエンジンを作ったときの ONNX が、今の高画質の追加モデルのパックとバイト単位で
  同じかは記録が無い (設計担当は未確認)。そのため「同じファイル」とは書かず、「mIV が使う ONNX (高画質の追加モデルのパックにも入っている)」と書いた。
- 高速汎用の最初の取得先として mIV の記録にあるのは第三者のミラー (コミット 530db4de6 の Hugging Face の URL)。Real-CUGAN は記録が無い
  (最初は仮の URL、その後 mIV 自身の Release)。
- Real-CUGAN の MIT の全文は、上流のリポジトリの `bilibili/ailab` (既定のブランチ `main`) の `Real-CUGAN/LICENSE` から取った (GitHub の API で読んだ。
  「MIT License / Copyright (c) 2022 bilibili」)。WTFPL の全文は http://www.wtfpl.net/txt/copying/ から取った。BSD-3-Clause と CC BY 4.0 の文は、
  高画質の追加モデルの `LICENSE` と同じ。
- **高速汎用を入れない場合 (Q3 の計測の結果による)**: `NOTICE-models.txt` から「realesr-general-x4v3」の段を外す。`LICENSE-models.txt` の BSD-3-Clause は
  ほかの Real-ESRGAN のモデルのために残る。
- 公開文書 (`htdocs/mimageviewer/index.html` と `src/ui_dialogs/about.rs`) の「ONNX を変換・変更せずに使用」は、段 2 で「TensorRT を選んだときは、
  パックに入っている、ONNX から変換したエンジンを使う」趣旨に直す (文言は段 2 の差分で統括へ見せる)。

---

## NOTICE-models.txt (新規、案)

```text
mImageViewer TensorRT acceleration pack - model attributions

engines-ampere_plus.zip contains NVIDIA TensorRT engines that the mImageViewer
developer generated from the ONNX models listed below. Each engine was produced
by ONNX Runtime 1.24.2 (TensorRT execution provider) with NVIDIA TensorRT
10.16.1.11: FP16 precision, hardware-compatibility level AMPERE_PLUS (sm80 and
newer), builder optimization level 3, and one fixed input shape per model
(shown below). This is a technical conversion of each model's format. No weights
were retrained, fine-tuned or otherwise changed by training.

Real-ESRGAN x4plus - Xintao Wang / Real-ESRGAN - BSD-3-Clause
  Copyright (c) 2021, Xintao Wang. All rights reserved.
  Project: https://github.com/xinntao/Real-ESRGAN
  ONNX: realesrgan_x4plus.onnx as used by mImageViewer (also distributed in
  its high-quality additional model pack; see that pack's NOTICE for its
  history).
  Engine input shape: 1x3x256x256.

Real-ESRGAN x4plus Anime 6B - Xintao Wang / Real-ESRGAN - BSD-3-Clause
  Copyright (c) 2021, Xintao Wang. All rights reserved.
  Project: https://github.com/xinntao/Real-ESRGAN
  ONNX: realesrgan_x4plus_anime_6b.onnx as used by mImageViewer (also
  distributed in its high-quality additional model pack; see that pack's NOTICE
  for its history).
  Engine input shape: 1x3x256x256.

realesr-general-x4v3 - Xintao Wang / Real-ESRGAN - BSD-3-Clause
  Copyright (c) 2021, Xintao Wang. All rights reserved.
  Project: https://github.com/xinntao/Real-ESRGAN
  ONNX: realesr_general_x4v3.onnx, embedded in mImageViewer. mImageViewer's
  records name a third-party mirror as its earliest download location; the
  original download date, upstream revision and any conversion by mImageViewer
  are not recorded.
  Engine input shape: 1x3x512x512.

Real-CUGAN 4x conservative - bilibili / Real-CUGAN - MIT
  Copyright (c) 2022 bilibili
  Project: https://github.com/bilibili/ailab/tree/main/Real-CUGAN
  ONNX: realcugan_4x_conservative.onnx, embedded in mImageViewer. The original
  download location, upstream revision and PyTorch-to-ONNX conversion history
  are not recorded.
  Engine input shape: 1x3x256x256.

4x-NMKD-Siax-200k - Nmkd - WTFPL
  ONNX: 4x_NMKD-Siax_200k.onnx as used by mImageViewer (also distributed in its
  high-quality additional model pack; see that pack's NOTICE for its history).
  Engine input shape: 1x3x256x256.

1xDeJPG_realplksr_otf - Phhofm - CC BY 4.0
  Source: https://github.com/Phhofm/models/releases/download/1xDeJPG_realplksr_otf/1xDeJPG_realplksr_otf_fp32_fullyoptimized.onnx
  License: https://creativecommons.org/licenses/by/4.0/
  ONNX: dejpg_realplksr_otf.onnx as used by mImageViewer (also distributed in
  its high-quality additional model pack; see that pack's NOTICE for its
  history).
  Changes: converted to a TensorRT engine as described above.
  Engine input shape: 1x3x256x256 (the model's own fixed shape).

2xNomosUni_esrgan_multijpg - Philip Hofmann (Phhofm) - CC BY 4.0
  Author release: https://github.com/Phhofm/models/releases/tag/2xNomosUni_esrgan_multijpg
  License: https://creativecommons.org/licenses/by/4.0/
  ONNX: the author's distributed 2xNomosUni_esrgan_multijpg_fp32_opset17.onnx,
  unchanged before conversion.
  Changes: converted to a TensorRT engine as described above.
  Engine input shape: 1x3x256x256.

The engines run only through mImageViewer and the NVIDIA runtime libraries in
this pack (see NOTICE-NVIDIA.txt). The license texts for the models above are
in LICENSE-models.txt. mImageViewer itself is MIT licensed; that does not
replace the licenses of these models.
```

## LICENSE-models.txt (新規、案)

```text
Real-ESRGAN (x4plus, x4plus Anime 6B, realesr-general-x4v3) - BSD-3-Clause
Source: https://github.com/xinntao/Real-ESRGAN

BSD 3-Clause License

Copyright (c) 2021, Xintao Wang
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.


Real-CUGAN - MIT
Source: https://github.com/bilibili/ailab/tree/main/Real-CUGAN

MIT License

Copyright (c) 2022 bilibili

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.


4x-NMKD-Siax-200k - WTFPL (Nmkd)
License: http://www.wtfpl.net/txt/copying/

            DO WHAT THE FUCK YOU WANT TO PUBLIC LICENSE
                    Version 2, December 2004

 Copyright (C) 2004 Sam Hocevar <sam@hocevar.net>

 Everyone is permitted to copy and distribute verbatim or modified
 copies of this license document, and changing it is allowed as long
 as the name is changed.

            DO WHAT THE FUCK YOU WANT TO PUBLIC LICENSE
   TERMS AND CONDITIONS FOR COPYING, DISTRIBUTION AND MODIFICATION

  0. You just DO WHAT THE FUCK YOU WANT TO.


1xDeJPG_realplksr_otf - CC BY 4.0 (Phhofm)
2xNomosUni_esrgan_multijpg - CC BY 4.0 (Philip Hofmann / Phhofm)
License: https://creativecommons.org/licenses/by/4.0/
Legal code: https://creativecommons.org/licenses/by/4.0/legalcode
```

## NOTICE-NVIDIA.txt の改訂 (差分の案)

今:

```text
Components included (mImageViewer TensorRT acceleration pack v2):
...
  Pre-built TensorRT engines (kAMPERE_PLUS hardware-compatible mode, sm80+)
    engines-ampere_plus.zip
      Built with TensorRT 10.16 from publicly distributed ONNX models
      (Real-ESRGAN, Real-CUGAN, NMKD-Siax, RealPLKSR). The .engine binaries
      are derivative artifacts of the TensorRT builder; their distribution is
      governed by the TensorRT supplement's runtime distribution clause.
```

案:

```text
Components included (mImageViewer TensorRT acceleration pack v3):
...
  Pre-built TensorRT engines (kAMPERE_PLUS hardware-compatible mode, sm80+)
    engines-ampere_plus.zip
      The engines were generated with NVIDIA TensorRT 10.16.1.11 from the ONNX
      models listed in NOTICE-models.txt. Running them requires the NVIDIA
      runtime libraries in this pack, which are distributed under NVIDIA's
      license terms above.
```

- 外す文 (「配布は runtime の配布の条項に従う」) は、一次資料 (TensorRT の SLA) に明示が無いことを §1.948 §6.1 で確かめた断定。MangaJaNai のアドオンと同じく
  事実だけを書く形にそろえる。エンジンの再配布そのものの扱いは今のパックと同じ (SLA に明示が無い状態のまま配る)。
- ほかの段落 (DLL の一覧・NVIDIA の著作権・SLA の URL・禁止事項・商標) は変えない。
