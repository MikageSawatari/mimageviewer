# §1.925 漫画向け MangaJaNai モデルを AI アップスケールで使えるようにする — 調査・設計

状態: **設計案 (2026-11-28)。利用者の判断待ち (配布方式・作者への問い合わせ・初版の範囲)。実装は未着手、
重みのダウンロード・実行試験は未実施、作者への連絡はしていない、収録版未定 (v5.9.0 より後)**。

- 起票: [backlog-on-hold.md §1.925](backlog-on-hold.md)。要望は 5ch >>922。
- 関連: GPU 推論の高速化 §1.926 は別セッションで設計中。本書は**既存の推論経路のまま**モデルを足す形を先にし、
  §1.926 の成否・採否に依存しない。
- 正本として読む既存設計: [preset-and-adjustment.md](preset-and-adjustment.md) §2・§3・§4・§7、
  [async-architecture.md](async-architecture.md) §3.2.1、[tensorrt-worker-design.md](tensorrt-worker-design.md)、
  [licensing-tensorrt.md](licensing-tensorrt.md)、[tensorrt-pack-distribution.md](tensorrt-pack-distribution.md)、
  [depth-parallax-plan.md](depth-parallax-plan.md) §3 (追加モデルの配布の前例)、
  [web-remote-ai-plan.md](web-remote-ai-plan.md)。

本書の事実文の出どころは、(a) コードの参照 (`file:line`)、(b) 公開ページの調査 (2026-11-28、URL と commit を併記)、
(c) 「未確認」の 3 つだけ。**実行時の挙動・画質・速度について、エージェント自身の観測は無い。**

---

## 1. 対象と前提

### 1.1 MangaJaNai とは (公開ページの調査、2026-11-28)

- 作者: the-database。リポジトリ <https://github.com/the-database/MangaJaNai>。
  README は、白黒のデジタル漫画 (元の高さ約 1200〜2048px) 向けに最適化したモデルと説明し、カラー画像には
  別系統の IllustrationJaNai を案内している。連絡先として README とリリースノートは JaNai の Discord を案内している。
- V1 (リリース `1.0.0`、"Latest"、commit `5e9db8e5a26ef9336d6bc6baeebbe3b3ac740963`):
  - PyTorch の `.pth` (ESRGAN 系): 2 倍・4 倍それぞれ、元の高さ 1200 / 1300 / 1400 / 1500 / 1600 / 1920 / 2048p の
    7 種 (計 14 個)。リリースノートは「4 倍は高画質だがかなり遅い」としている。
  - ONNX 一式: 作者の CLI (<https://github.com/the-database/MangaJaNaiCLI> の `src/setup.rs`) は同じタグから
    `MangaJaNai_V1_ONNX_fp16.7z` (421,712,283 bytes、SHA-256
    `2c3809d712e3e96d107e2a59802186c284fac49d91a211435c8c896432ba27ab`) を取得する。**アーカイブの中身
    (ファイル名・個数・入出力) は未確認**。
- 後続のリリース `2.0.0` / `3.0.0` (pre-release) は IllustrationJaNai (カラー用、DAT2 / FDAT / HAT / SPAN 等) で、
  リリースノートは FDAT が chaiNNer で読めないと書いている。**本書の対象は V1 の白黒漫画用だけ**で、
  IllustrationJaNai は採用しない (§6.4)。
- 作者の GUI (<https://github.com/the-database/MangaJaNaiGUI>、GPL-3.0) と CLI (GPL-3.0) は DirectML / TensorRT /
  TensorRT-RTX で ONNX を動かす。CLI の `src/chain.rs` (commit 未表示) の既定の選び方は「元の画像の高さの帯で
  モデルの高さを選び (≤1250 → 1200p、1251–1350 → 1300p、1351–1450 → 1400p、1451–1550 → 1500p、
  1551–1760 → 1600p、1761–1984 → 1920p、≥1985 → 2048p)、求める倍率が 2 以下なら 2 倍、超えれば 4 倍、
  白黒でなければカラー用」。白黒判定の方法と、白黒画像を 1ch / 3ch のどちらで渡すかは**未確認**
  (CLI README は yosh 由来の処理と書いている)。**mIV は GPL のコードを移植しない**。帯の境界は仕様上の事実として
  参考にするだけで、mIV の選び方は §6.3 で独自に決める。

### 1.2 mIV の既存 AI アップスケール (コード)

- モデルは `ModelKind` の固定の列挙 (`src/ai/mod.rs:146`)。アップスケール 5 種は exe に埋め込み、初回起動時に
  `<data_dir>/models/` へ展開する (`src/ai/model_manager.rs:35`)。漫画向けは Real-CUGAN 4x conservative
  (`display_label` は「漫画 (トーン保持)」、`src/ai/mod.rs:188`)。
- 推論の入力は **f32 の RGB 3 チャンネル**の固定タイル (`src/ai/upscale.rs:889` の `Array4<f32>`、
  `try_extract_tensor::<f32>` は `upscale.rs:944`)。タイルは DirectML 192 / TensorRT 256 / 高速汎用 512 で、端はゼロ詰め
  (`upscale.rs:57`、`upscale.rs:553`)。**倍率はモデルの出力から検出**し、`ModelKind` ごとに覚える
  (`detect_scale_factor`、`upscale.rs:222`)。
- TensorRT は別プロセスの worker で、対象は `TRT_WORKER_MODEL_KINDS` の固定 5 種
  (`src/ai/trt_worker_lifecycle.rs:1464`)。エンジンのキャッシュは `tensorrt-engines/<ModelKind::as_str()>/` に
  モデルごとに分かれる (`src/ai/runtime.rs:923`)。追加パックには mikage 機で作った AMPERE_PLUS の事前ビルド
  エンジンが入る ([tensorrt-pack-distribution.md](tensorrt-pack-distribution.md) §2)。パックに無いモデルは
  初回のセッション作成時にその PC でエンジンを作る (opt level 3 で 1 モデル 60〜90 秒、`runtime.rs:937` の
  コメント。数値は 2026-04 の利用者実測)。
- 追加モデルの配布の前例: 3D 写真の深度モデルは GitHub Release のタグ `depth-model-v1` に ONNX・LICENSE・NOTICE を
  置き、共通の `src/addon.rs` でファイルごとの sha256・bytes を検証して `<data_dir>/addons/depth/` に置く
  ([depth-parallax-plan.md](depth-parallax-plan.md) §3.1〜§3.2)。同意画面に大きさ・ライセンス・入手元・保存先を出す。
- 非商用ライセンスの前例: 3D 写真の調査では CC BY-NC のモデルを「使わないもの」に分類した
  ([depth-parallax-research.md](depth-parallax-research.md) の表)。自動検出 (§1.914) の Ultralytics 系は
  利用者が自分で用意するモデル (BYO) として、`ModelKind` を増やさず外部モデル表で扱った
  ([preset-and-adjustment.md](preset-and-adjustment.md) §7)。**MangaJaNai は mIV が非商用条件のモデルを
  配布する初めての例になる**ので、過去の「使わない」判断と今回の扱いの違いを利用者が決める (§3)。

---

## 2. ライセンスの整理 (判断材料。法的な断定ではない)

### 2.1 CC BY-NC 4.0 の該当条項 (一次情報: <https://creativecommons.org/licenses/by-nc/4.0/legalcode.ja>)

MangaJaNai の LICENSE (調査時の `main`、commit `d2f8f92dc75303c557ca2d7a507913eff512ff32`) は CC BY-NC 4.0 の標準の本文で、
追加の条件や著作権者の行は見当たらなかった (逐字の比較はしていない)。mIV に関わる条項:

| 条項 | 内容 (要約) | mIV への関わり |
| --- | --- | --- |
| 1(i) 非営利 | 主として商業上の利益や金銭的対価を目的としない、またはそれに向けられていないこと | mIV の配布・利用者の利用の両方で照合する (§2.3) |
| 2(a)(1) 許諾 | 非営利の目的に限り、複製・共有 (Share)、翻案物の作成・共有を許諾 | mIV が配布すれば mIV が「共有」する者になる |
| 2(a)(4) 技術的な変更 | 他の媒体・形式で権利を行使するために技術的に必要な変更を許し、**その変更だけでは翻案物にならない** | 形式の変換 (ONNX 化・fp16 化・TensorRT エンジン化) の扱い (§2.4) |
| 2(a)(5)(C) | 受け手の権利行使を制限する追加の条件・技術的手段を課さない | mIV 側の利用規約でモデルの条件を変えない。sha256 の検証は配布物の同一性確認で、受け手の権利を制限しない (と考える) |
| 3(a)(1) 表示 | 共有するときは、作者の表示 (指定があれば)、著作権表示、ライセンスへの言及、免責への言及、元の資料への URI (合理的に可能な範囲) を残し、**変更したならその旨と以前の変更表示**を示し、ライセンス本文か URI を示す | 同意画面・NOTICE・ライセンス一覧の文面 (§2.5) |
| 3(a)(2) | 媒体・手段に応じた合理的な方法で満たしてよい。URI での表示も可 | 本文全文を同梱するか URI だけにするか |
| 5 免責 | 現状のまま提供 | 同意画面と NOTICE で言及 |

**出力 (アップスケール後の画像) の扱いは、ライセンス本文は直接書いていない。** 拡大した画像が翻案物にあたるのか、
出力の商用利用がどう扱われるかは本文からは決まらず、mIV が断定しない。利用者への案内は「モデルは非営利の目的に限り
利用できる。生成した画像の扱いはライセンス本文と作者の案内を確認する」の範囲にとどめる (§2.5)。
作者の意図を知るには問い合わせが要る (§2.6)。

### 2.2 比べる案

依頼された 3 案 (a)(b)(c) に、調査中に見つけた **(a2) 作者の公開物を mIV がその場で取得する案** を加える。
(a2) と (b) は「作者のアーカイブを取り込む」処理を共有するので、実装上は (b) の上に (a2) を載せる形になる。

| 案 | 内容 | mIV の立場 | 必要な表示・本文 | 利用者の手間 | 実装費用 (目安) |
| --- | --- | --- | --- | --- | --- |
| (a) mIV の GitHub Releases に置く | 作者のアーカイブから ONNX を取り出し、タグ `mangajanai-model-v1` (仮) に個別ファイル + LICENSE + NOTICE で置く。既存のアドオン取得 (`src/addon.rs`) で落とす | **mIV が共有 (再配布) する者**。3(a) の表示義務と非営利条件を mIV が負う | LICENSE (CC BY-NC 4.0 本文)、NOTICE (作者・入手元 URL・タグ・commit・元のアーカイブ名と sha256・変更の有無)、同意画面、ライセンス一覧 | 少ない (ボタン 1 つ。2 倍だけ等の分割も可) | 中。既存の深度アドオンと同型。再配布物の作成・アップロードが公開作業に加わる |
| (a2) 作者の公開物を mIV が取得 | 作者のリリースの URL・大きさ・sha256 を mIV に固定で持ち、利用者の操作で作者の配布先から直接取得し、手元で展開・検証する | mIV は共有しない (利用者が作者から入手する操作を代行する道具)。ただし案内・表示は (a) と同じ水準で出す | 同意画面に作者・入手元・ライセンス名と本文へのリンク・非営利の条件・免責。展開先に作者のアーカイブ名と sha256 の記録 | 少ない (ボタン 1 つ)。ただし 2 倍・4 倍の分割はできず約 0.42 GB を一括で取得 | 中〜大。外部 URL の取得、7z の展開 (`sevenz-rust2` は既に依存にある、`Cargo.toml:457`)。作者側でファイルが差し替わると sha256 不一致で止まる |
| (b) 利用者が用意したモデルを読み込む | 利用者が作者のページからアーカイブを落とし、mIV の「ファイルから取り込む」で選ぶ。mIV は既知のアーカイブ (sha256 一致) だけを受け付けて展開する | mIV は共有しない | 取り込み画面に作者・ライセンス名と本文へのリンク・非営利の条件・免責。入手方法の案内 (作者のページへのリンク) | 多い (ページを探す・0.42 GB を落とす・取り込む) | 中。(a2) の展開・検証部分と同じ |
| (c) 作者から別途許諾を得る | 問い合わせて、mIV での再配布・形式変換・出力の扱いについて明示の許諾や見解をもらう。許諾の内容しだいで (a) か (a2) と組み合わせる | 許諾の範囲で決まる。**許諾を得ても、利用者にとってのモデルの条件 (CC BY-NC) は作者が別条件を出さない限り変わらない** | 許諾の記録 (日付・範囲・やり取りの保存)。表示は許諾の条件に従う | — | 返事待ちの時間。返事が無い・断られる場合がある |

- 「持ち込み方式ならモデルの条件が無くなる」わけではない (§1.925 の記録どおり)。(a2)・(b) でも利用者はモデルを CC BY-NC 4.0 の
  条件で使う。違いは **mIV 自身が再配布者になるかどうか**と、**mIV の配布物に非営利の素材が入るかどうか**。
- どの案でも、**モデルを mIV 本体のインストーラ・ポータブル zip・単体 exe・Microsoft Store の配布物・TensorRT 高速化パックに
  入れない**。MIT の本体と非営利のモデルを別の取得物に分け、利用者が条件を読んで自分で取得する形を保つ。

### 2.3 非営利条件との照合 (mIV の配布・利用者の利用)

事実 (コード・文書の参照):

- mIV は MIT ライセンスの無料アプリ (`LICENSE`)。製品ページは「無料・広告なし」と書き、構造化データの価格は 0
  (`htdocs/mimageviewer/index.html:15`・`:45`)。
- 配布先は mikage.to、GitHub Releases、Vector、窓の杜、Microsoft Store ([release-checklist.md](release-checklist.md) Phase 5)。
- **寄付の受付は、リポジトリ内の製品ページ・README・ダイアログの文言では見つからなかった** (`htdocs/`・`README.md`・
  `src/ui_dialogs/` を寄付・sponsor 等の語で検索、2026-11-28)。依頼文には「寄付がある」とあるため、どこで何を受けているかを
  利用者に確かめる (§7 Q1-3)。

照合の観点 (判断は利用者):

1. **mIV の配布が「主として商業上の利益に向けられている」か**: 無料・広告なし・MIT で、モデルは本体と別の任意の取得物。
   寄付は対価ではないが、寄付の受付の場所・文言 (例: 「支援すると〜できる」のような見返りの有無) によって見え方が変わる。
   どの案でも、寄付の導線とモデルの取得画面を結び付けない (取得画面に寄付の案内を出さない)。
2. **Microsoft Store**: Store の掲載物にモデルは入らない (§2.2 の最後の項)。(a2)・(b) では mIV はそもそもモデルを共有しない。
   Store の掲載が無料であることは利用者に確かめる (§7 Q1-3)。
3. **利用者の利用**: mIV の利用者には業務で使う人もいる。モデルの条件は利用者に及ぶので、同意画面で「非営利の目的に
   限り利用できる」ことを示し、商用で使う場合は作者に確認するよう案内する。mIV は利用目的を確かめる仕組み
   (利用者の申告・制限) を持たない (2(a)(5)(C) の趣旨からも、mIV 側で条件を足さない)。

### 2.4 形式の変換は「変更」にあたるか

| 変換 | 誰がどこで | 扱いの整理 | 本設計での扱い |
| --- | --- | --- | --- |
| `.pth` → ONNX、fp32 → fp16 | 作者が実施済み (`MangaJaNai_V1_ONNX_fp16.7z`) | 作者自身の配布物なので mIV の変更ではない | **作者の ONNX をそのまま使う**。mIV で再変換しない |
| アーカイブからの取り出し・個別ファイル化 | (a) では mIV、(a2)/(b) では利用者の PC | モデルのファイル自体は変えない (sha256 で同一性を確認できる)。梱包の変更は 2(a)(4) の技術的な変更の範囲と考える | NOTICE / 記録に「元のアーカイブから無変更で取り出した」と書く |
| 入力形の固定・グラフの書き換え・I/O 型の変更・量子化を **ファイルとして配る** | (a) で mIV が行う場合 | 2(a)(4) に入るかは議論があり得る (「技術的に必要」かどうか)。入るとしても変更の旨の表示は残すのが安全 | **初版では行わない**。必要になったら、深度モデルと同じく NOTICE に変更内容を書き、利用者に諮る |
| ONNX Runtime の最適化・TensorRT エンジンの生成 | 利用者の PC 上 (メモリ内・エンジンキャッシュ) | 利用者の手元での実行のための処理で、共有しない | 既定の動作。キャッシュは利用者の PC から出ない |
| TensorRT エンジンを事前ビルドして配る | mikage 機で作り高速化パックに入れる場合 | 技術的な変更物の共有。高速化パックは MangaJaNai を使わない人も取得するので、非営利の素材を混ぜることになる | **しない** (§5.5) |

### 2.5 表示・案内の文面案 (日本語 UI、案ごとに共通)

同意画面 (取得・取り込みの前に必ず出す。ボタンは「同意して追加」/「キャンセル」):

> 漫画向けの高画質化モデル MangaJaNai (作者: the-database) を追加します。
> 大きさ: 約 0.42 GB / 保存先: `<data_dir>\addons\mangajanai\`
> このモデルは mImageViewer とは別のライセンス **クリエイティブ・コモンズ 表示 - 非営利 4.0 国際 (CC BY-NC 4.0)** で
> 提供されています。**非営利の目的に限り**利用できます。商用で使う場合や、生成した画像の扱いについては、ライセンス本文と
> 作者の案内を確認してください。モデルは現状のまま提供され、作者と mImageViewer は保証しません。
> 入手元: <https://github.com/the-database/MangaJaNai> (リリース 1.0.0)
> [ライセンス本文を開く] [入手元を開く]

- (a) では「入手元」の行に「mImageViewer が元のファイルを変更せずに再配布しています」を足す。
- (b) では「大きさ」の代わりに「取り込むファイル: MangaJaNai_V1_ONNX_fp16.7z (作者のページから入手)」と入手手順のリンク。
- 「漫画向けの高画質化モデル」は UI の呼び方の案。公開文書の規則 ([public-wording-policies.md](public-wording-policies.md)) に
  従い、版固有・実装用語を出さない。モデル名「MangaJaNai」はクレジットとして必要なので出す。
- 環境設定 → AI のアドオン一覧と、ヘルプのライセンス一覧 (`src/ui_dialogs/about.rs`、深度モデルが前例) に、作者・モデル名・
  ライセンス名と URI・変更の有無を載せる。`README.md`・`installer/readme.txt`・`readme_portable.txt` の第三者ライセンスの
  案内は、本体に同梱しないので「任意で追加できるモデル」として 1 行足す (深度モデルと同じ扱い)。
- NOTICE (案 (a) の配布物。(a2)/(b) では展開先に mIV が書く記録):

```text
MangaJaNai V1 (black-and-white manga upscaling models)
Author: the-database — https://github.com/the-database/MangaJaNai
Source: release 1.0.0, MangaJaNai_V1_ONNX_fp16.7z
        (sha256 2c3809d712e3e96d107e2a59802186c284fac49d91a211435c8c896432ba27ab)
License: Creative Commons Attribution-NonCommercial 4.0 International (CC BY-NC 4.0)
         https://creativecommons.org/licenses/by-nc/4.0/legalcode
The ONNX files are extracted from the archive above without modification.
Provided "as is", without warranties. Use is limited to non-commercial purposes.
mImageViewer itself is MIT-licensed; this license applies to the model files only.
```

### 2.6 作者への問い合わせ文 (下書き。英語。**送信していない**)

送り先の候補は README が案内する JaNai の Discord か、GitHub の Issues / Discussions。送るかどうか・どこへ送るかは利用者が決める。

```text
Subject: Using MangaJaNai V1 models in mImageViewer (free, open-source image viewer)

Hello,

I develop mImageViewer, a free, ad-free, MIT-licensed image viewer for Windows
(https://mikage.to/mimageviewer/). It already offers optional AI upscaling with
ONNX Runtime (DirectML / TensorRT). Some users who read manga asked for
MangaJaNai, and I would like to support it while respecting the CC BY-NC 4.0
license and your intentions. Could you tell me whether the following is
acceptable to you?

1. Distribution. Which would you prefer?
   (a) mImageViewer downloads MangaJaNai_V1_ONNX_fp16.7z directly from your
       GitHub release (1.0.0) when the user chooses to, verifies its SHA-256,
       and extracts it locally; or
   (b) we re-host the unmodified ONNX files (split into separate files, with
       the CC BY-NC 4.0 text and a notice crediting you) on mImageViewer's own
       GitHub Releases.
   The models would never be included in the app installer, the portable zip,
   or the Microsoft Store package (the app is listed there for free).
2. Local conversion. On the user's PC, ONNX Runtime may optimize the graph,
   and with NVIDIA GPUs it builds TensorRT engines that stay on that PC.
   We would not redistribute converted files. Is that fine?
3. Output images. How do you intend the non-commercial term to apply to
   images upscaled with MangaJaNai? We would like to describe this to users
   correctly rather than guess.
4. Credit. Is there a preferred way to credit you and the models (name,
   link, wording)?
5. Usage. mImageViewer has no paid features. [If the developer accepts
   donations, describe exactly where and how here.] Please let me know if
   anything about this setup conflicts with the license as you intend it.

Model selection would follow the source image height (1200p-2048p variants),
for black-and-white pages only. We do not plan to use IllustrationJaNai at
this point.

Thank you for publishing these models.
Mikage Sawatari (mImageViewer)
```

- 5. の角括弧は、寄付の実態 (§7 Q1-3) を確かめてから書き換える。事実と違う記述のまま送らない。
- 送ったら、送信日・経路・返事の要点を本書と §1.925 に記録し、返事の原文は利用者の手元に保存する。

---

## 3. 配布方式の推奨 (利用者が決める)

**推奨: (b) の取り込み処理を作り、その上に (a2) の「作者の配布先から取得」を載せる。(c) の問い合わせは並行して送る
(返事を待たずに設計・評価を進め、返事で方針が変わる部分だけ止める)。(a) の再配布は、作者が希望した場合だけにする。**

理由:

1. mIV が非営利の素材の再配布者にならないので、mIV の配布物・GitHub Releases・Store と非営利条件の照合 (§2.3) を
   一番小さくできる。過去に CC BY-NC のモデルを「使わない」とした判断 (§1.2) とも、「mIV からは配らない」という点で両立する。
2. 作者の配布物をそのまま使い、sha256 で同一性を確かめるので、変更の表示の問題 (§2.4) が生じない。
3. (b) と (a2) は「既知のアーカイブを検証して展開する」部分が同じなので、両方を作っても状態は増えない (取得元が
   「作者の URL」か「利用者が選んだファイル」かの違いだけ)。作者の配布先が消えた・差し替わった場合も (b) が残る。
4. 費用: 約 0.42 GB を一括で取得する (2 倍だけを選んで取得できない)。初回の取得時間が (a) より長くなる。

(a) を選ぶ場合の追加作業: 再配布物 (14 個の ONNX と LICENSE・NOTICE) の作成スクリプト、`mangajanai-model-v1` の公開、
[release-checklist.md](release-checklist.md) への公開手順の追加、`AddonKind` の index 検証 (ライセンス文字列 `CC-BY-NC-4.0`)。
(a) なら 2 倍だけ・4 倍だけの分割取得ができる。

(c) の問い合わせに返事が無い場合: (a2)/(b) は CC BY-NC 4.0 の条件の範囲で進められる、と本書は整理する
(断定ではない。利用者の判断)。(a) は返事が無いまま進めることもライセンス上は想定され得るが、mIV が再配布者になるので、
本書は推奨しない。

---

## 4. 実ファイルで確かめる点 (実装の前に。重みの取得は利用者の了承の後)

### 4.1 確かめる項目

| # | 項目 | 設計への影響 |
| --- | --- | --- |
| F1 | アーカイブの中身: ファイル名・個数 (14 個の想定)・各ファイルの大きさと sha256・ONNX 以外のファイル (ライセンス・説明) | 取り込みの照合表 (§5.2)。中に別の条件の文書があれば §2 を見直す |
| F2 | 入力・出力の要素型 (fp16 か fp32 か) | **fp16 の入出力なら推論経路の変更が要る** (§5.3)。今の経路は f32 だけ (`upscale.rs:944`、TRT worker も f32 の byte 数を検査、`trt_worker_runtime.rs:233`) |
| F3 | 入力・出力のチャンネル数 (3 か 1 か)・色の並び (RGB / BGR)・値の範囲 (0〜1 か) | 1 チャンネルなら入力の作り方と出力の展開を変える (今は 3ch 固定、`upscale.rs:410`・`:833`) |
| F4 | 形が動的か固定か (高さ・幅の記号的な次元)、バッチ次元 | 固定ならタイルの大きさがそれに縛られる。動的ならタイルの大きさを計測で決める |
| F5 | 2 倍モデルの入力の制約 (pixel-unshuffle による 2 / 4 の倍数の要求など) | タイル 192 / 256 が満たすか。端のゼロ詰めは今の経路で既にしている |
| F6 | opset・使っている演算 (DirectML / TensorRT で動かない演算が無いか) | DirectML で読めなければ初版は成り立たない |
| F7 | 出力の倍率が 2 / 4 で、`detect_scale_factor` の検出 (出力の高さ ÷ 入力) で正しく出るか | 倍率は今の仕組みで自動検出できる見込み |
| F8 | 重みの大きさ・パラメータ数 (ESRGAN 系か、軽量版か) | VRAM と速度の見積もり、同時に持つセッション数 (§5.4) |

### 4.2 手順 (利用者の了承後)

1. リポジトリの外に新しい空のフォルダを作る (例: `G:\home\mimageviewer-mangajanai-assets\v1\`。大きな素材は G: に置く運用)。
2. 作者のリリース `1.0.0` から `MangaJaNai_V1_ONNX_fp16.7z` だけを取得し、大きさ 421,712,283 bytes と
   sha256 `2c3809d7…ba27ab` を確かめる。一致しなければ止めて報告する。
3. 展開は別の空のフォルダへ。展開したファイルは実行しない。
4. 形の読み取りは、展開先とは別の場所に置いたスクリプトを `python -I <script> <展開先>` で実行し、`onnx` パッケージで
   入出力の名前・型・形・opset・演算の種類だけを書き出す。推論は実行しない (実行試験は §9 の評価で別に了承をもらう)。
5. 結果を本書 §4.3 に記録し、F2・F3 の結果で §5.3 の分岐を確定する。

### 4.3 結果

未実施 (2026-11-28 時点。重みはまだ取得していない)。

---

## 5. 技術設計 (既存の推論経路のまま足す。§1.926 に依存しない)

### 5.1 モデルの識別: 「選ぶもの」と「動かすもの」を分ける

- **利用者が選ぶもの (保存する値)**: `AdjustParams.upscale_model` (`adjustment.rs:442`) の文字列に、論理的な選択を 2 つ足す。
  `"mangajanai_v1_2x"` と `"mangajanai_v1_4x"` (名前は仮)。元の高さごとの 7 種は**保存しない**。
- **実際に動かすもの**: `ModelKind` に MangaJaNai の具体的なモデル (倍率 × 元の高さ = 14 種) を表す値を足す
  (例: `ModelKind::UpscaleMangaJaNai { scale, height }`。`Copy`・`Hash` を保てる形なら実装担当が形を決めてよい)。
  `as_str()` は具体的なモデルごとに一意 (例: `mangajanai_v1_2x_1400`) で、TensorRT のキャッシュ・倍率の記憶
  (`SCALE_CACHE`)・セッションのキャッシュ・診断の鍵になる。
- **解決の場所は 1 か所**: 論理的な選択 + モデルに入る画像の高さ → 具体的なモデル、を 1 つの関数で行い、
  `final_pipeline.rs::select_final_ai_models` (`:90`、`source.size` を持つ) から呼ぶ。同じ判定を持つ旧経路
  (`app.rs:87883` 付近、`app.rs:94562` 付近) と本の書き出し (`books.rs:566`・`:598`) もこの関数を通す。
  別の場所で高さの帯を書かない (one owner per spelling)。
- 高さに使う値は「モデルに実際に入る画像の高さ」。AI 処理サイズの上限で縮める経路があれば縮めた後の高さで、
  `source.size[1]` と一致するかは実装担当がコードで確かめる。PDF は表示の解像度で描いた高さになるので、同じページでも
  表示の大きさでモデルが変わり得る (結果の鍵は入力画像ごとなので、混ざらない)。
- 結果のキャッシュの鍵 (`hash_adjust_color_ai_params`、`app.rs:8297`) は論理的な選択の文字列を含む。具体的なモデルは入力画像の
  高さから決まるので、入力が同じなら鍵も結果も同じになる。導入・削除で結果が変わる点は §5.6 で失効させる。
- 旧版の mIV がこの値を読んだ場合: `from_str` が知らない値は「アップスケールなし」・表示は「不明」になる
  (`adjustment.rs:679`、`:404`)。設定 DB の形は変えないので移行処理は要らない (保存する値の種類が増えるだけ)。

### 5.2 取得・取り込み・検証 (案 (b) + (a2))

- 置き場所: `<data_dir>/addons/mangajanai/` (既存のアドオンと同じ規則。ポータブルはその data_dir の下)。
- 既存の `src/addon.rs` の**配置の部分** (staging → rename → `INSTALL_OK` → `active.json` の差し替え、取り消し、削除、
  走査) を再利用する。取得元だけが違う:
  - (a2) 作者の URL (mIV に固定で持つ。debug ビルドでは既存の `MIV_*_MODEL_BASE_URL` と同じく差し替え可能にする)
    から 1 ファイルを取得し、大きさと sha256 を照合。
  - (b) 利用者が選んだファイル (ファイル選択ダイアログ) の大きさと sha256 を照合。
  - その後は共通: `sevenz-rust2` で staging へ展開 → **mIV に固定で持つ照合表** (F1 で作る。ファイル名・大きさ・sha256 の 14 行)
    と全ファイルを照合 → 余分なファイルは置かない → NOTICE (§2.5 の記録) を mIV が書く → 配置。
- 既存の `ModelIndex` は「GitHub Releases の index を取得して従う」形なので、(a2)/(b) では index を取得せず、
  照合表をコードに持つ (信頼の起点を mIV の実行ファイル側に置く。今のアドオンより強い)。
  `AddonStatus::Valid` は 1 つのモデルのパスしか持たない (`addon.rs:677`) ので、パックのフォルダを返す形を足す。
- 走査は worker。UI スレッドからの `model_path` 呼び出し (`app.rs:87853`・`:87890`・`:94537`・`:94570`) は、走査の結果を
  App に持たせたものを読む (深度・編集パックと同じ)。0.42 GB を毎フレーム・毎回ハッシュしない。
  - 走査での全ファイルの再ハッシュは既存アドオンの規則 (`addon.rs:1080` 付近) に合わせるかどうかを実装担当が費用で判断する。
    合わせない場合は、取り込み時に全ハッシュ・走査時は大きさと `INSTALL_OK` だけ、と本書に記録する。
- 同意画面は §2.5。既存のアドオンは「ダウンロード / 今はしない」だけで明示の同意の段が無い (`ui_dialogs/depth_addon.rs:481`) が、
  非営利の条件を読んだうえで進めるため、**ボタンを「同意して追加」にし、ライセンス本文へのリンクを同じ画面に置く**
  (チェック欄は足さない。ボタン 1 つで同意と開始を兼ねる)。
- 取得・取り込み中は既存アドオンと同じくモーダルの進捗表示にし、完了後に自動で MangaJaNai を選んだ状態にしない (§8)。
- 削除: 環境設定のアドオン一覧から。削除の後は §5.6 の失効をする。

### 5.3 推論経路

- タイル処理・端のゼロ詰め・重なりの合成・倍率の自動検出 (`upscale.rs`) はそのまま使う。
- **F2 が fp16 の入出力だった場合**: ファイルを変換しない (§2.4)。推論の直前に f32 → f16、直後に f16 → f32 を行う
  (`half` は既に依存にある、`Cargo.toml:474`)。モデルの入力の要素型はセッション作成時に 1 回読み、`ModelKind` ごとに覚える。
  倍率の検出 (`detect_scale_factor`、`upscale.rs:222`) も同じ変換を通す。初版は DirectML (メインプロセス内) だけなので、
  TensorRT worker の通信 (f32 の byte 数を検査) は変えない (§5.5)。
- **F3 が 1 チャンネルだった場合**: 入力は輝度 1 チャンネルで作り、出力は 3 チャンネルへ複製する。今の `build_tile_output` は
  `min(out_ch, 3)` だけを写し残りを 0 にする (`upscale.rs:833`) ので、1 チャンネル出力では赤だけの画像になる。ここを直す。
- 3 チャンネルだった場合: 今の経路 (`to_rgb8`) のまま。白黒の入力で出力にわずかな色が乗るかは評価で見る (§9)。
  乗る場合に出力を輝度へ戻すかは、評価の結果を見て決める (初版の必須にしない)。
- タイルの大きさ: 既定の 192 (DirectML) のまま始め、`bench_ai --tile-size` で 2 倍・4 倍それぞれを計測して決める
  (`upscale.rs:57`)。計測するまで数値を約束しない。
- 透明度は既存どおり別に Lanczos3 で拡大する (`upscale.rs:412`)。

### 5.4 セッションと VRAM

- セッションは `ModelKind` ごとに作られる (`runtime.rs:1004` 付近)。高さの違うページが混ざる本では 14 種のうち複数を
  読み込み得るので、**MangaJaNai のセッションは同時に 1 つだけ持つ** (別の高さ・倍率のものを読むときは前のものを
  drop する)。種類を跨いで LRU を組まない。高さの違うページが交互に出る本では読み直しが起き得る (評価で頻度と時間を見る)。
- ESRGAN 系の 4 倍は既存の Real-ESRGAN x4plus と同程度の重さの見込み (推定。F8 と §9 の計測で確かめる)。

### 5.5 TensorRT

- **初版は TensorRT の worker へ回さない** (`TRT_WORKER_MODEL_KINDS`、`trt_worker_lifecycle.rs:1464` に入れない)。
  TensorRT のバックエンドを選んでいても、MangaJaNai はメインプロセスの DirectML で動く (高速汎用と同じ扱い、
  [tensorrt-worker-design.md](tensorrt-worker-design.md) の該当節)。
- 理由: (1) 高速化パックに事前ビルドのエンジンを入れない (§2.4)。(2) その PC でのエンジン作成は 1 種 60〜90 秒 (2026-04 の
  利用者実測、`runtime.rs:937` のコメント) で、14 種を高さごとに初回に作ると、ページを開くたびに待ちが出る組み合わせが増える。
  (3) fp16 の入出力なら worker の通信の変更も要る。
- 後続 (初版の後、評価で必要と分かれば): MangaJaNai を worker へ回し、エンジンはその PC で作る。キャッシュの場所は
  `tensorrt-engines/<as_str>/` で既に具体的なモデルごとに分かれる (`runtime.rs:923`)。§1.926 の結論 (固定形のエンジン等) が
  出ていれば、そちらと合わせて設計し直す。

### 5.6 導入・削除・未導入のとき

- 導入・削除が終わったら、**AI 機能モードの変更と同じ失効** (`apply_ai_feature_mode_change`、`app.rs:87341` 付近) を行い、
  MangaJaNai の全セッションを `unload_model` する (編集パックの後処理 `app.rs:96058` 付近と同じ考え方)。
  専用の細かい失効は作らない (§8)。Remote の AI キャッシュの世代 (`remote_ipc/container.rs:9261` 付近) は、
  モデルのパス・大きさ・更新時刻を既に含むので、具体的なモデルの解決後のパスで計算されることを実装担当が確かめる。
- **未導入で MangaJaNai が選ばれているとき** (プリセット・お気に入り・標準に保存済みで、削除した・別の PC へ設定を移した等):
  - AI のアップスケールは行わない。**別のモデルへ黙って切り替えない**。
  - 補正パネルには、AI 機能モードで動かないモデルを選んでいるときの注記 (`ui_adjustment_panel.rs:10762` 付近) と同じ形で
    「(MangaJaNai が追加されていないため実行されません)」を出す。フルスクリーンでは同じ場所のトースト
    (`ui_fullscreen.rs:35795` 付近) を出す。保存済みの設定は消さない (再導入で元に戻る)。
  - 今の「導入済みのはずのモデルが無い」経路はログだけで黙って飛ばす (`app.rs:87906`・`:94570`) ので、MangaJaNai の
    未導入はこの経路に混ぜず、選択の解決 (§5.1) の時点で「未導入」として扱う。
- 補正パネル・フルスクリーンのモデル選択で未導入の MangaJaNai を選んだら、§5.2 の同意画面を出す (深度の 3D 写真に入るときと
  同じ考え方、`depth_addon.rs:193` 付近)。選択の値は、同意して導入が終わるまで変えない (取り消したら元の選択のまま)。

### 5.7 表示・先読み・書き出し・本・リモート・キー操作

- 表示・先読み・ページ送り: 同じ `select_final_ai_models` / `execute_selected_final_ai` を通る (`app.rs:94520` 付近、
  `:109077` 付近)。§5.1 の解決をここに置けば、先読みのページも自分の高さでモデルが決まる。キューと取り消しの規約
  ([async-architecture.md](async-architecture.md) §3.2.1) は変えない。
- AI 機能モード: 「低負荷」では選べない・動かない (`settings.rs:3476` の `allows_upscale_model` は「高画質」だけ許可)。
  自動選択 (`auto_upscale_model`、`settings.rs:3492`) は初版では変えない (§6)。
- 書き出し・クリップボード・本の書き出し: 最終段の AI 結果を使う経路は同じ解決を通る。一括書き出し (`export_batch`) と
  MCP には AI モデルの選択が無い (調査時) ので変更なし。動画のアップスケールは独自の固定 3 モデル
  (`video/upscale/job.rs:65`) で、対象外。
- リモート: モデルの一覧は `remote_ai_model_catalog` (`remote_ipc/ui.rs:4752`) が `upscale_menu_items()` から作り、`selectable` は
  モード判定から決める。MangaJaNai は**未導入なら `selectable = false`** にし、表示名に「(未導入)」を付ける。書き込みの検査
  (`remote_ipc/mod.rs:741`) は論理的な選択の 2 つを受け付けるようにする。リモートからは導入できない (同意画面は PC 側だけ)。
  IPC の型は変えない見込み (一覧の中身が増えるだけ)。版を上げる必要があるかは [web-remote-plan.md](web-remote-plan.md) の
  版管理の規則で実装担当が確かめる。
- キー操作: U キーの循環 (`ui_fullscreen.rs:39242`) とゲームパッドの循環 (`app/gamepad_input.rs`) は、未導入の MangaJaNai を
  飛ばす (未導入のものを循環に入れると、選ぶたびに同意画面が出る)。直接選ぶ操作 (`FS_AI_MODEL_DIRECT_ACTIONS`、
  `ui_fullscreen.rs:5177`) には `KeyAction` を 2 つ足し、既定のキーは割り当てない (`ini_name` / `context` / `trigger` /
  `default_chords` / `ALL_ACTIONS` / `docs/keymap.ini.default` を揃える。[keymap-spec.md](keymap-spec.md))。
- 診断: `previous_run_diagnostics/checkpoint.rs:30` の `DiagnosticModel` は網羅の列挙なので足す。

### 5.8 変更が見込まれる場所 (実装担当が着手前に確かめる)

| 場所 | 変更 |
| --- | --- |
| `src/ai/mod.rs` | `ModelKind` の追加、`as_str` / `from_str` / `display_label`、論理的な選択の表現 |
| `src/ai/final_pipeline.rs`、`app.rs` の旧経路、`books.rs` | 解決関数の呼び出し (§5.1) |
| `src/ai/model_manager.rs` | MangaJaNai のパスをアドオンの走査結果から返す (UI スレッドではハッシュしない) |
| `src/ai/upscale.rs`、`src/ai/runtime.rs` | fp16 の入出力・1 チャンネルの分岐 (F2・F3 の結果しだい)、セッション 1 つの規則 |
| `src/addon.rs`、新しい `src/mangajanai_addon.rs`、`src/ui_dialogs/` の新しいダイアログ | 取得・取り込み・展開・照合・削除、同意画面、環境設定の一覧 |
| `src/adjustment.rs`、`src/settings.rs` | メニューの項目・ラベル・モード判定 |
| `src/ui_adjustment_panel.rs`、`src/ui_fullscreen.rs`、`src/app/gamepad_input.rs`、`src/keymap.rs` | 選択・循環・未導入の注記・直接選択の `KeyAction` |
| `src/remote_ipc/ui.rs`、`src/remote_ipc/mod.rs` | 一覧の `selectable`・書き込み検査 |
| `src/previous_run_diagnostics/` | 診断の列挙 |
| `src/ui_dialogs/about.rs`、`README.md`、`installer/readme*.txt` | ライセンス一覧・第三者の案内 (§2.5) |
| `src/bin/bench_ai.rs`、`tests/` | 計測・テスト |
| `htdocs/mimageviewer/manual/`、`index.html`、`privacy.html` | 機能の説明・**通信の記述** (作者の配布先から取得する通信が増える (a2)。privacy の「ネットワーク通信」と製品ページの「安心して使えます」を必ず見直す) |
| `docs/preset-and-adjustment.md` §2・§7、`docs/display-pipeline.md` | 設計文書の同時更新 |

---

## 6. 初版のモデル選択

### 6.1 比べる案

| 案 | 内容 | 利点 | 費用・問題 |
| --- | --- | --- | --- |
| S1 すべて手動 | 14 種をそのまま一覧に並べる | 実装が最小 | 利用者が元の高さを知って選ぶ必要がある。一覧が長い。ページの高さが違う本で合わない |
| **S2 倍率だけ手動、高さは自動** | 「MangaJaNai 2 倍」「MangaJaNai 4 倍」の 2 項目。高さの帯は入力画像の高さで決める (§6.3) | 作者の CLI の考え方と同じ。保存する値が 2 つで済む。ページごとに合う | 解決関数 1 つ (§5.1) とセッションの規則 (§5.4) が要る |
| S3 倍率も自動 | 表示に必要な倍率から 2 倍 / 4 倍を選ぶ (作者の CLI は求める倍率 2 以下で 2 倍) | 選ぶものが 1 つ | mIV の拡大の目標 (表示の大きさ・処理サイズ上限) と結び付き、表示の大きさの変化でモデルが変わる組み合わせが増える |
| S4 自動選択に組み込む | 「自動」で漫画と判定したら、導入済みなら Real-CUGAN の代わりに MangaJaNai | 何も選ばなくても使える | 導入しただけで既存の「自動」の結果が変わる (通常の使い方の変化。相談が要る)。カラーの漫画の判定 (`classify.rs:11`) が外れると白黒向けのモデルがカラーに掛かる |

### 6.2 推奨

**S2 を初版にする。** S4 は初版の評価 (§9) の後に、利用者の判断で「自動の漫画に MangaJaNai を使う」設定 (既定 OFF) として
検討する。S3 は採らない (状態の組み合わせを増やすため、§8)。

### 6.3 高さの帯 (mIV の規則)

- 7 種の高さ (1200 / 1300 / 1400 / 1500 / 1600 / 1920 / 2048) のうち、**入力画像の高さに最も近いもの**を選ぶ。
  同じ距離なら低い方。1200 未満は 1200、2048 より上は 2048。
- この規則 (同じ距離なら低い方) の境界は 1250 / 1350 / 1450 / 1550 / 1760 / 1984 で、作者の CLI の既定の帯 (§1.1) と
  同じになる (例: 1760 は 1600 と 1920 から等距離なので 1600、1984 は 1920 と 2048 から等距離なので 1920、1985 から 2048)。
  **境界の両側の値を表にした解決関数の単体テストで固定する**。
- 横長の見開きのスキャン (幅が高さより大きい) も高さで選ぶ。評価で外れが目立てば見直す。

### 6.4 カラーのページ・IllustrationJaNai

- 利用者が MangaJaNai を明示して選んだときは、**カラーのページにもそのまま掛ける** (選んだものが動く。実行時の状態で黙って
  切り替えない)。UI の表示名と説明に「白黒の漫画向け」と書く。カラーのページでの結果は評価で見る。
- IllustrationJaNai (カラー用) は初版では採用しない。V2・V3 は pre-release で、V3 の FDAT は chaiNNer で読めないと作者が書いている
  (§1.1)。モデルの系統も演算も別なので、追加するなら別の項目として調べ直す。

---

## 7. 利用者に決めてほしい点

| # | 決めること | 選択肢 (推奨を先頭) | 費用・影響 |
| --- | --- | --- | --- |
| Q1-1 | 配布方式 | **(b)+(a2) 作者の配布物を取得・取り込み** / (a) mIV の Releases で再配布 / (b) だけ (取り込みのみ) | (b)+(a2): mIV は再配布しない、一括 0.42 GB。(a): 公開作業が増え mIV が再配布者になる、分割取得できる。(b) だけ: 利用者の手間が多い |
| Q1-2 | 作者への問い合わせ | **送る (返事を待たずに評価を進める)** / 送らない / 返事が来るまで止める | 送る: 出力の扱い・好みの配布方式が分かる。返事が無いこともある。止める: 時期が読めない |
| Q1-3 | 寄付・Store の事実 | 寄付をどこで何を受けているか (受けていないか)、Store の掲載が無料か | 問い合わせ文 5. と §2.3 の照合を事実に合わせるために必要 |
| Q2 | 実ファイルの確認 | **了承する (アーカイブ 1 つを G: の作業フォルダに取得し、形だけ読む)** / 今はしない | §4。これをしないと F2・F3 が決まらず、実装の指示を出せない |
| Q3-1 | 初版の選び方 | **S2 (倍率は手動、高さは自動)** / S1 / S4 も初版に入れる | §6 |
| Q3-2 | 初版の範囲 | **DirectML だけ・白黒の 2 倍と 4 倍・IllustrationJaNai なし** / TensorRT も初版に入れる | TensorRT を入れると、エンジン作成の待ちと worker の通信の変更が加わる (§5.5) |
| Q3-3 | 評価の進め方 | **実ファイル確認の後、利用者の漫画で Real-CUGAN と見比べてから実装の可否を決める** / 評価せず実装する | 報告者は「元に無いトーンが生成される」ことも欠点として挙げている。採用の判断材料は見比べしかない |

---

## 8. 状態の組み合わせを減らす検討・まれな失敗の割り切り

CLAUDE.md の 2 つの方針で検討した結果。

| 手 | 採否 | 理由 |
| --- | --- | --- |
| 取得・取り込みをモーダルにする | **採用** | 取得中にページを移る・モデルを選び直す・削除する、の組み合わせを作らない。既存のアドオンと同じ |
| 導入後に自動で MangaJaNai を選ばない | **採用** | 「導入完了」と「表示中のページの AI」の組み合わせを作らない。深度の「自動で 3D に入らない」と同じ |
| 高さの帯を保存せず、入力の高さから毎回導く | **採用** | ページごとの選択状態・移行処理が要らない。解決は 1 か所 |
| 倍率を自動にしない (S3 不採用) | **採用** | 表示の大きさの変化とモデルの切り替えの組み合わせを作らない |
| 導入・削除の後は AI 機能モード変更と同じ一括の失効 | **採用** | 専用の細かい失効 (どのページがどの高さのモデルを使ったか) を作らない。導入・削除はまれな操作なので、一括で作り直す費用は問題にならない |
| MangaJaNai のセッションは同時に 1 つ | **採用** | 種類を跨いだ LRU と VRAM の組み合わせを作らない。読み直しが目立てば評価で見直す |
| 初版は TensorRT に回さない | **採用** | 14 種のエンジン作成の待ちと、DirectML / TensorRT の両経路の組み合わせを初版から外す |
| リモートからは導入させない | **採用** | 同意画面を PC 側だけに置く。リモート接続中は PC がモーダルで止まっている前提 ([web-remote-ai-plan.md](web-remote-ai-plan.md) §1.1) も崩さない |
| 未導入のとき別モデルへ自動で切り替える | **不採用** | 選んだものと違うものが動く。注記を出して実行しない方が状態が単純 |

まれな失敗は割り切り (ログ + 通知 [+ やり直しの入口])。取得の失敗・ディスクフル・展開の失敗・sha256 の不一致は、ログと通知を出し、
staging を捨てて「もう一度追加してください」とする。自動の再試行・途中からの再開の新設・失敗の種類分けは足さない
(既存の `.partial` の再開は (a) の経路でだけそのまま使う)。削除がファイルの使用中で失敗した場合は、ログと通知で
「mIV を再起動してから削除してください」とする。保存済みの設定 (MangaJaNai を選んだプリセット等) は、失敗を理由に消さない。

---

## 9. 検証計画と受入条件 (実装の前と後)

実装の前 (Q2・Q3-3 の了承後):

1. §4 の形の確認。
2. 評価: 利用者が手元の白黒漫画 (元の高さの違う数冊) で、Real-CUGAN 4x と MangaJaNai 2 倍 / 4 倍を見比べる。比べるのは
   トーンの再現・生成される模様・線のにじみ・タイルの継ぎ目 (重なり 32px で目立たないか)・カラーのページでの結果。
   画質の判断は利用者が行い、エージェントは「改善した」と書かない。
3. 計測: `bench_ai` (重いジョブは `run-heavy.ps1` 経由) で、同じ入力画像・同じ GPU・DirectML で、2 倍 / 4 倍それぞれの
   全体時間・VRAM・タイルの大きさ別の時間を測る。2 倍のモデルと既存の 4 倍のモデルを、そのまま速度の改善率として比べない
   (§1.926 の記録と同じ注意)。

実装の後 (受入条件):

- 解決関数の単体テスト: 高さの帯の境界 (§6.3)、未導入、低負荷モード、論理的な選択の文字列の往復。
- 取り込みのテスト: 正しいアーカイブ・大きさ違い・sha256 違い・中身の不足と余分・取り消し・削除後の走査。
  実際のアーカイブはテストに入れない (0.42 GB・ライセンス)。小さな偽のアーカイブと照合表の差し替えで行う。
- 推論の分岐 (F2・F3 で必要になった場合): fp16 の入出力の変換と、1 チャンネル出力の展開の単体テスト。
- 失効: 導入・削除で final AI のキャッシュと MangaJaNai のセッションが落ちること (状態遷移のテスト)。
- 未導入の注記・リモートの `selectable = false`・U キーの循環が未導入を飛ばすことの handler-level のテスト。
- UI スナップショット: 同意画面と環境設定の一覧 (日本語・ライセンス・入手元・保存先が欠けず重ならない。1093×614 でも
  ボタンが見える)。
- 公開文書: マニュアル・製品ページ・privacy の通信とデータの記述・ライセンス一覧の更新、`check_site_cards.py`・
  `check_ui_glyphs.py`。
- 利用者の実機確認: 導入 (作者の配布先から / ファイルから)、2 倍・4 倍の表示、高さの違うページ、カラーのページ、削除、
  未導入の注記、リモートの一覧。

---

## 10. 独立レビューの記録

(Codex gpt-6.1-sol / xhigh / read-only による設計レビューの結果と対応をここに記録する。)
