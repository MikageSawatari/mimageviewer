# §1.925 漫画向け MangaJaNai モデルを AI アップスケールで使えるようにする — 調査・設計

状態: **設計案 R5 (2026-11-28)。利用者の決定 (§3.0) を受けて、配布を mIV の GitHub Releases に置く方式へ改めた。
R5 の独立設計レビューは R6 で ACCEPT (§10)。実ファイルの形は確認済み (§4.3)。残る判断は §7 (初版の範囲・評価・利用目的の方針)。実装は未着手、
重みは取得して形だけ読んだ (§4.3、推論の実行は未実施)、作者への連絡はしない (利用者決定)、収録版未定 (v5.9.0 より後)**。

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
  - ONNX 一式: 作者の CLI (<https://github.com/the-database/MangaJaNaiCLI> の `src/setup.rs`、commit
    `a41ee4fe0b9641e69faebc58940134a3fc624e68`) は同じタグから `MangaJaNai_V1_ONNX_fp16.7z` (421,712,283 bytes、SHA-256
    `2c3809d712e3e96d107e2a59802186c284fac49d91a211435c8c896432ba27ab`) を取得する。**アーカイブの中身
    (ファイル名・個数・入出力) は未確認**。
  - リリースの添付物 (GitHub API `repos/the-database/MangaJaNai/releases/tags/1.0.0`、2026-11-28 取得): リリースの公開は
    2024-05-19、`MangaJaNai_V1_ModelsOnly.zip` (433,383,160 bytes、2024-05-19)、`IllustrationJaNai_V1_ModelsOnly.zip`
    (2024-07-20)、`MangaJaNai_V1_ONNX.7z` (421,712,273 bytes、**2026-10-30**)、`MangaJaNai_V1_ONNX_fp16.7z`
    (421,712,283 bytes、**2026-11-01**)。ONNX の 2 つはリリースの 2 年以上後に足されたもので、2 つの違い (片方が fp32 か等) は未確認。
- **ライセンスの来歴**: V1 のタグの commit `5e9db8e5a26ef9336d6bc6baeebbe3b3ac740963` (2024-05-19) の LICENSE は
  **CC BY-NC-SA 4.0 (表示・非営利・継承)**。2024-06-12 の commit `d373dcf7728a355bd5822d190a33162567bb4b41`
  ("Update LICENSE") で **CC BY-NC 4.0** に変わり、現在の `main` も BY-NC 4.0。ONNX のアーカイブは変更後に添付された。
  どちらの条件が V1 の ONNX に適用されるかは作者の表明が無く、本書は決めない (§2.1・§2.6)。
- 後続のリリース `2.0.0` / `3.0.0` (pre-release) は IllustrationJaNai (カラー用、DAT2 / FDAT / HAT / SPAN 等) で、
  リリースノートは FDAT が chaiNNer で読めないと書いている。**本書の対象は V1 の白黒漫画用だけ**で、
  IllustrationJaNai は採用しない (§6.4)。
- 作者の GUI (<https://github.com/the-database/MangaJaNaiGUI>、GPL-3.0。README の旧名 MangaJaNaiConverterGui は転送される) と CLI (GPL-3.0) は DirectML / TensorRT /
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
  配布する初めての例になる**。利用者は、本体と別の任意の取得物として mIV の GitHub Releases から配ると決めた (§3.0)。

---

## 2. ライセンスの整理 (判断材料。法的な断定ではない)

### 2.1 CC BY-NC 4.0 の該当条項 (一次情報: <https://creativecommons.org/licenses/by-nc/4.0/legalcode.ja>)

MangaJaNai の LICENSE (調査時の `main`、commit `d2f8f92dc75303c557ca2d7a507913eff512ff32`) は CC BY-NC 4.0 の標準の本文で、
追加の条件や著作権者の行は見当たらなかった (逐字の比較はしていない)。

**ただし V1 のタグ時点の LICENSE は CC BY-NC-SA 4.0 だった (§1.1)。** CC のライセンスは撤回できないので、V1 を BY-NC-SA で
受け取った人の条件は残り得る。一方、作者が後から同じ素材を BY-NC でも提供している、と読むこともできる。どちらと扱うかで
変わるのは主に「継承 (SA)」、つまり**翻案物を共有するときに同じライセンスを付ける義務**で、mIV が無変更のファイルを使う・
取得させるだけなら影響は小さい。出力の画像が翻案物にあたる場合 (未決、下記) には、利用者がそれを共有するときの条件に関わる。

**扱い (R5、利用者決定 2026-11-28): 作者には問い合わせず、両方のライセンスを事実として併記する。** 本書は次のように整理する
(法的な断定ではない):

- **守る条件**は両方を満たす側に合わせる。無変更のファイルの再配布で求められるのは、どちらでも表示 (3(a))・ライセンス本文か
  URI・非営利 (BY-NC は 1(i)、BY-NC-SA は 1(k) の定義)・追加の制限を課さないこと (BY-NC は 2(a)(5)(B)、BY-NC-SA は 2(a)(5)(C)) で、
  主要な条件は共通する。継承 (BY-NC-SA の 3(b)) は**翻案物を共有するとき**の
  条件なので、mIV がファイルを変えずに配る限り働かない (§2.4 で mIV はファイルを変えないと決めている)。
- **表示するライセンス名を BY-NC-SA だけに付け替えない**。適用されるのが BY-NC なら、受け手に継承の条件を足すことになり、
  BY-NC の 2(a)(5)(B) (受け手の権利行使を制限する追加の条件を課さない) に触れ得る。逆に BY-NC だけにすると、V1 の公開時の条件を書き落とす。
  そこで「作者のリポジトリの現在の LICENSE は CC BY-NC 4.0。V1 (タグ 1.0.0) の時点の LICENSE は CC BY-NC-SA 4.0」と
  **来歴を書き、どちらかに決めない** (§2.5)。
- 利用者への案内は、どちらの条件でも外れない書き方にする (非営利に限る・出力の扱いはライセンス本文を確かめる)。
- 経緯: 当初は作者への問い合わせで決める案だった (R1〜R4)。利用者は、問い合わせが作者の負担になることを理由に、送らないと決めた。

mIV に関わる条項 (BY-NC 4.0 の番号。BY-NC-SA 4.0 も 3(b) の継承の条項以外はほぼ同じ構成):

| 条項 | 内容 (要約) | mIV への関わり |
| --- | --- | --- |
| 1(i) 非営利 | 主として商業上の利益や金銭的対価を目的としない、またはそれに向けられていないこと | mIV の配布・利用者の利用の両方で照合する (§2.3) |
| 2(a)(1) 許諾 | 非営利の目的に限り、複製・共有 (Share)、翻案物の作成・共有を許諾 | mIV が配布すれば mIV が「共有」する者になる |
| 2(a)(4) 技術的な変更 | 他の媒体・形式で権利を行使するために技術的に必要な変更を許し、**その変更だけでは翻案物にならない** | 形式の変換 (ONNX 化・fp16 化・TensorRT エンジン化) の扱い (§2.4) |
| 2(a)(5)(B) | 受け手の権利行使を制限する追加の条件・技術的手段を課さない (共有する者に対する条項) | (a) で mIV が共有する場合、mIV 側の規約でモデルの条件を変えない。sha256 の検証は配布物の同一性確認で、DRM のような制限には当たらないと考える |
| 3(a)(1) 表示 | 共有するときは、作者の表示 (指定があれば)、著作権表示、ライセンスへの言及、免責への言及、元の資料への URI (合理的に可能な範囲) を残し、**変更したならその旨と以前の変更表示**を示し、ライセンス本文か URI を示す | 同意画面・NOTICE・ライセンス一覧の文面 (§2.5) |
| 3(a)(2) | 媒体・手段に応じた合理的な方法で満たしてよい。URI での表示も可 | 本文全文を同梱するか URI だけにするか |
| 5 免責 | 現状のまま提供 | 同意画面と NOTICE で言及 |

**出力 (アップスケール後の画像) の扱いは、ライセンス本文は直接書いていない。** 拡大した画像が翻案物にあたるのか、
出力の商用利用がどう扱われるかは本文からは決まらず、mIV が断定しない。利用者への案内は「モデルは非営利の目的に限り
利用できる。生成した画像の扱いはライセンス本文と作者の案内を確認する」の範囲にとどめる (§2.5)。
作者には問い合わせないので (上記)、この点は決めないまま案内する。

### 2.2 比べる案

**決定 (R5): (a) を採る。(a2)・(b)・(c) は採らない** (§3.0)。下の表は比較の記録として残す。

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
  `src/ui_dialogs/` を寄付・sponsor 等の語で検索、2026-11-28)。
- 利用者の回答 (2026-11-28): 「ｍIV自体は無料で、費用を取る経路はありません。MS Storeも無料で、サイトへの広告掲載もありません。」
  あわせて、MIT の mIV の派生版を作る人がいれば、その人がモデルの条件に配慮する、という整理。

照合の観点 (利用者は上の事実で問題ないと判断した。本書の整理は法的な断定ではない):

1. **mIV の配布が「主として商業上の利益に向けられている」か**: 無料・広告なし・費用を取る経路なし・MIT で、モデルは本体と
   別の任意の取得物。将来、寄付や有料の経路を設ける場合は、この照合をやり直す (モデルの取得画面に寄付・支援の案内を出さない)。
2. **Microsoft Store**: Store の掲載物にモデルは入らない (§2.2 の最後の項)。Store の掲載は無料 (利用者の回答)。
   `src/` に Store 版だけの分岐は見当たらない (`msstore`・`store` の語で検索、2026-11-28) ので、Store 版の mIV も、ほかの追加モデルと
   同じく GitHub Releases から利用者の操作で取得する見込み (実装担当が確かめる)。
3. **利用者の利用**: mIV の利用者には業務で使う人もいる。モデルの条件は利用者に及ぶので、同意画面で「非営利の目的に
   限り利用できる」ことを示し、商用で使う場合は作者に確認するよう案内する。mIV は利用目的を確かめる仕組み
   (利用者の申告・制限) を持たない。これはライセンスの条項から導いた結論ではなく、**製品の方針** (利用者を疑う手続きを
   足さず、条件の案内にとどめる) として決める (§7 Q1-5 で利用者が確認する)。

### 2.4 形式の変換は「変更」にあたるか

| 変換 | 誰がどこで | 扱いの整理 | 本設計での扱い |
| --- | --- | --- | --- |
| `.pth` → ONNX、fp32 → fp16 | 作者が実施済み (`MangaJaNai_V1_ONNX_fp16.7z`) | 作者自身の配布物なので mIV の変更ではない | **作者の ONNX をそのまま使う**。mIV で再変換しない |
| アーカイブからの取り出し・個別ファイル化 | 公開担当が mikage 機で (a)。Release 用の資産を作る | モデルのファイル自体は変えない (取り出した各ファイルの sha256 を NOTICE と index に載せる)。梱包の変更は 2(a)(4) の技術的な変更の範囲と考える | NOTICE に「元のアーカイブから無変更で取り出した」と、元のアーカイブ名と sha256 を書く |
| 入力形の固定・グラフの書き換え・I/O 型の変更・量子化を **ファイルとして配る** | (a) で mIV が行う場合 | 2(a)(4) に入るかは議論があり得る (「技術的に必要」かどうか)。入るとしても変更の旨の表示は残すのが安全 | **初版では行わない**。必要になったら、深度モデルと同じく NOTICE に変更内容を書き、利用者に諮る |
| ONNX Runtime の最適化・TensorRT エンジンの生成 | 利用者の PC 上 (メモリ内・エンジンキャッシュ) | 利用者の手元での実行のための処理で、共有しない | 既定の動作。キャッシュは利用者の PC から出ない |
| TensorRT エンジンを事前ビルドして配る | mikage 機で作り高速化パックに入れる場合 | 技術的な変更物の共有。高速化パックは MangaJaNai を使わない人も取得するので、非営利の素材を混ぜることになる | **しない** (§5.5) |

### 2.5 表示・案内の文面案 (日本語 UI)

同意画面 (取得の前に必ず出す。ボタンは「同意して追加」/「キャンセル」):

> 漫画向けの高画質化モデル MangaJaNai (作者: the-database) を追加します。
> 大きさ: 約 0.48 GB (index の合計から表示) / 保存先: `<data_dir>\addons\mangajanai\`
> このモデルは mImageViewer とは別のライセンスで提供されています。作者のリポジトリの現在のライセンスは
> **クリエイティブ・コモンズ 表示 - 非営利 4.0 国際 (CC BY-NC 4.0)**、このモデル (V1) の公開時のライセンスは
> **クリエイティブ・コモンズ 表示 - 非営利 - 継承 4.0 国際 (CC BY-NC-SA 4.0)** です。**非営利の目的に限り**利用できます。
> 商用で使う場合や、生成した画像の扱いについては、ライセンス本文と作者の案内を確認してください。
> モデルは現状のまま提供され、作者と mImageViewer は保証しません。
> 入手元: <https://github.com/the-database/MangaJaNai> (リリース 1.0.0)。mImageViewer が元のファイルを変更せずに再配布しています。
> [CC BY-NC 4.0 の本文を開く] [CC BY-NC-SA 4.0 の本文を開く] [入手元を開く]

- ライセンスは §2.1 の扱いのとおり、来歴を併記してどちらかに決めない。本文へのリンクは両方置く。
- 大きさは、検証済みの index の各ファイルの bytes の合計から表示する (既存の共通処理と同じ、`addon.rs:614` 付近)。固定の文字列にしない。
- 「漫画向けの高画質化モデル」は UI の呼び方の案。公開文書の規則 ([public-wording-policies.md](public-wording-policies.md)) に
  従い、版固有・実装用語を出さない。モデル名「MangaJaNai」はクレジットとして必要なので出す。
- 環境設定 → AI のアドオン一覧と、ヘルプのライセンス一覧 (`src/ui_dialogs/about.rs`、深度モデルが前例) に、作者・モデル名・
  ライセンスの来歴 (2 つの名前と URI)・変更の有無を載せる。`README.md`・`installer/readme.txt`・`readme_portable.txt` の第三者
  ライセンスの案内は、本体に同梱しないので「任意で追加できるモデル」として 1 行足す (深度モデルと同じ扱い)。
- Release の資産 (§3.1) に入れる NOTICE:

```text
MangaJaNai V1 (black-and-white manga upscaling models)
Author: the-database — https://github.com/the-database/MangaJaNai
Source: release 1.0.0, MangaJaNai_V1_ONNX_fp16.7z
        (sha256 2c3809d712e3e96d107e2a59802186c284fac49d91a211435c8c896432ba27ab)
License history (the author's repository):
  - At the 1.0.0 tag (commit 5e9db8e5a26ef9336d6bc6baeebbe3b3ac740963):
    Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International
    (CC BY-NC-SA 4.0) — https://creativecommons.org/licenses/by-nc-sa/4.0/legalcode
    -> included as LICENSE-1.0.0
  - Since commit d373dcf7728a355bd5822d190a33162567bb4b41 (2024-06-12):
    Creative Commons Attribution-NonCommercial 4.0 International
    (CC BY-NC 4.0) — https://creativecommons.org/licenses/by-nc/4.0/legalcode
    -> included as LICENSE
The ONNX files are extracted from the archive above without modification.
Their SHA-256 values are listed in mangajanai-model-index.json.
Author's README (credits and acknowledgements):
  https://github.com/the-database/MangaJaNai/blob/d2f8f92dc75303c557ca2d7a507913eff512ff32/README.md
Provided "as is", without warranties. Use is limited to non-commercial purposes.
mImageViewer itself is MIT-licensed; these licenses apply to the model files only.
```

### 2.6 作者への問い合わせ (送らない)

利用者の決定 (2026-11-28): 作者には問い合わせない (相手の負担になるため)。ライセンスは §2.1 のとおり来歴を併記し、出力の扱いは
決めないまま「ライセンス本文と作者の案内を確認する」と案内する。R1〜R4 で用意した英語の下書きは、本書の commit `85401ee62` の
§2.6 に残っている (送っていない)。作者が後で mIV での配布について意見を出した場合は、その内容に従って見直す。

---

## 3. 配布方式

### 3.0 利用者の決定 (2026-11-28)

- **配布は mIV の GitHub Releases に置く (案 (a))。ほかの追加モデル (深度・説明文・文字起こし) と同じ形にする。**
  利用者の理由: 作者の配布先からの取得 (a2) は途中で壊れる可能性がある。ライセンス上問題ない形にできるなら、既存の拡張パックと
  揃えたい。
- ライセンスの表記は来歴の併記 (§2.1・§2.5)。作者には問い合わせない (§2.6)。
- 非営利の照合の事実: mIV は無料で費用を取る経路は無く、Store も無料、サイトに広告は無い (§2.3、利用者の回答)。
- TensorRT を選んでいる利用者でも、このモデルだけ DirectML で動く仕様でよい (§5.5)。
- (a2) と (b) は採らない。初版のアプリには、7z の展開・作者の URL からの取得・ファイルからの取り込みを入れない
  (展開は公開担当の作業の側で行う、§3.1)。

本書の整理 (法的な断定ではない): 無変更のファイルの再配布で mIV が負う主な条件は、表示 (3(a)) と非営利 (BY-NC 1(i) / BY-NC-SA 1(k)) と
追加の制限を課さないこと (BY-NC 2(a)(5)(B) / BY-NC-SA 2(a)(5)(C)) で、BY-NC・BY-NC-SA で共通する (§2.1)。mIV は再配布者になるので、§2.5 の表示を
Release の資産・同意画面・ライセンス一覧のすべてに揃える。

### 3.1 Release の資産と公開作業

- タグ `mangajanai-model-v1` (名前は仮)。深度の `depth-model-v1` と同じく本体と独立した Release で、**latest にしない**
  (prerelease)。一度公開した資産は上書き・削除しない (差し替えは新しいタグ)。
- 資産: 14 個の ONNX (元のアーカイブの中のファイルを無変更で)・`mangajanai-model-index.json`・`LICENSE` (作者の現在の LICENSE、
  BY-NC 4.0)・`LICENSE-1.0.0` (作者のタグ時点の LICENSE、BY-NC-SA 4.0)・`NOTICE`。2 つの LICENSE は作者のリポジトリの該当
  commit のファイルをそのまま使い、作成の道具がその sha256 を確かめる。
- **表示の保持の確認** (Codex R5): F1 で、アーカイブの中と作者の README (固定の commit) にある著作権表示・作者の指定するクレジット・
  変更の表示・謝辞を確かめ、3(a)(1) に当たるものは NOTICE に写すか、合理的な URI で示す。同梱する LICENSE と NOTICE だけで
  3(a)(1) を満たすと決め打ちしない。
- **1 つのパックにまとめる** (2 倍だけ・4 倍だけの分割はしない)。分けると「2 倍だけ導入済み」などの組み合わせが導入状態・削除予約・
  走査・メニューに増える (§8)。費用は、片方しか使わない人も 14 個すべて (展開後の合計 475,226,647 bytes、約 0.48 GB、§4.3) を
  取得すること。片方だけなら約 0.24 GB で済む。
- 作成の道具: 深度の `tools/depth_model/build_depth_addon.py` と同じ形で、`tools/mangajanai_model/` に作る (実装担当)。入力は作者の
  アーカイブ 1 つ (大きさと sha256 を固定値と照合) と 2 つの LICENSE。アーカイブの中の項目名を固定の 14 個と照合し、区切り・`..`・
  絶対パス・リンクを含む項目や、余分・不足があれば失敗にする。出力は上の資産一式。道具の単体テストは小さな偽のアーカイブで行う。
- 公開の手順は [release-checklist.md](release-checklist.md) の「3D 写真の追加モデルの公開」と同じ形の節を足す (作成 → 道具のテスト →
  公開担当が Release を作る → 公開後に取得した各ファイルの bytes / sha256 を index と照合)。公開は利用者の了承を得て公開担当が行う。
- 公開の前提: §4 の実ファイルの確認と §9 の評価で採用が決まっていること。

---

## 4. 実ファイルで確かめる点 (実装の前に。重みの取得は利用者の了承の後)

### 4.1 確かめる項目

| # | 項目 | 設計への影響 |
| --- | --- | --- |
| F1 | アーカイブの中身: ファイル名・個数 (14 個の想定)・各ファイルの大きさと sha256・ONNX 以外のファイル (ライセンス・説明)。同じリリースの `MangaJaNai_V1_ONNX.7z` (10 bytes 違い) との違い | Release の資産と作成の道具の固定の 14 個の名前 (§3.1)、アプリの対応表 (§5.2)。中に別の条件の文書があれば §2 を見直す。どちらのアーカイブを元にするか |
| F2 | 入力・出力の要素型 (fp16 か fp32 か) | **fp16 の入出力なら推論経路の変更が要る** (§5.3)。今の経路は f32 だけ (`upscale.rs:944`、TRT worker も f32 の byte 数を検査、`trt_worker_runtime.rs:233`) |
| F3 | 入力・出力のチャンネル数 (3 か 1 か)・色の並び (RGB / BGR)・値の範囲 (0〜1 か) | 1 チャンネルなら入力の作り方と出力の展開を変える (今は 3ch 固定、`upscale.rs:410`・`:833`)。**結果は 3 チャンネル (§4.3)** |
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
6. 取得したアーカイブは、採用が決まれば §3.1 の Release の資産の元として使う (作業フォルダに残す。リポジトリには入れない)。

### 4.3 結果 (2026-11-28、利用者の了承を得て実施)

作業フォルダ `G:\home\mimageviewer-mangajanai-assets\v1\` (`download\`・`extracted\`・`author-docs\` に分けた。リポジトリの外)。
取得は `MangaJaNai_V1_ONNX_fp16.7z` の 1 つだけで、大きさ 421,712,283 bytes・sha256 `2c3809d7…ba27ab` は固定値と一致した。
展開は 7-Zip、形の読み取りは `onnx` 1.21.0 (ユーザーの site-packages にあるため `python -E -P` で、スクリプトは scratchpad に置いて
実行)。**推論は実行していない。** 以下は読み取った値で、実行時の挙動の観測ではない。

| # | 結果 | 設計への影響 |
| --- | --- | --- |
| F1 | 中身は ONNX **14 個だけ** (フォルダ無し・ライセンス文書や説明は無し)。2 倍は各 33,838,648 bytes、4 倍は各 34,050,873 bytes、**展開後の合計 475,226,647 bytes (約 0.48 GB)**。ファイル名と sha256 は下の表。`MangaJaNai_V1_ONNX.7z` (10 bytes 違い) は取得していない (未確認) | Release の資産はこの fp16 のアーカイブから作る (作者の CLI が取得するのもこれ)。名前の対応表 (§5.2) はこの 14 個。アーカイブの中に別の条件の文書は無いので §2 は変えない |
| F2 | **入力・出力とも FLOAT16** (`input` / `output`)。重みも FLOAT16 (2 倍は FLOAT の初期値が 1 つ、4 倍は 2 つ。Cast が 4 つ) | **§5.3 の fp16 の変換が必須になった** |
| F3 | **3 チャンネル** (`[1, 3, height, width]`)。色の並び (RGB / BGR) と値の範囲 (0〜1 か) はグラフからは決まらない (未確認。メタデータは空) | 1 チャンネルの分岐は要らない。色の並びと値の範囲は評価の最初に、既存の ESRGAN 系 (Real-ESRGAN) と同じ前提 (RGB・0〜1) で動かして確かめる |
| F4 | 高さ・幅は**動的** (`height` / `width` の記号)、バッチは 1 で固定 | タイルの大きさは固定されない。計測で決める (§5.3) |
| F5 | 2 倍は先頭に Shape・Gather・Reshape 3・Transpose 1 があり、入力を折りたたむ (pixel-unshuffle 相当) 構造。末尾に Slice 2。奇数の大きさの扱いは未確認 | mIV のタイルは偶数の固定の大きさでゼロ詰めして渡すので、条件は満たす見込み。評価で 2 倍の端の継ぎ目を見る |
| F6 | opset は `ai.onnx` 17。宣言だけの独自 domain (`com.microsoft` 等) はあるが、**全ノードが標準 domain**。演算は Conv 351・LeakyRelu 279・Concat 276・Add 93・Mul・Resize (nearest)・Cast・Slice・Shape・Gather・Unsqueeze・Reshape・Transpose・Squeeze。producer は pytorch 2.15.0、IR 8 | 特殊な演算は無い。DirectML で読めるかは未確認 (評価の最初の手順) |
| F7 | 出力の高さ・幅の記号は入力と同じ名前で書かれている (書き出しの都合で、実際の倍率は形からは読めない) | 倍率は今の `detect_scale_factor` (実際に流して出力の大きさを見る) で決まる見込み。評価で 2 / 4 が出ることを確かめる |
| F8 | パラメータ数は約 16.7M (2 倍・4 倍とも)。Conv 351 は RRDB 23 ブロック程度の ESRGAN 系にあたる (構造からの推定) | 重みは 1 つ約 34 MB、14 個で約 0.48 GB。ESRGAN 系は計算が重く、Real-CUGAN より遅い見込み (未計測)。§5.4・§9 の計測で確かめる |

| ファイル | bytes | sha256 |
| --- | --- | --- |
| `2x_MangaJaNai_1200p_V1_ESRGAN_70k_fp16.onnx` | 33,838,648 | `4dd1d4a17a7c91414b3c9ac3b1dc724c5d7fbaf413b457ca6fcdf3aa18a3241e` |
| `2x_MangaJaNai_1300p_V1_ESRGAN_75k_fp16.onnx` | 33,838,648 | `fcb1e5a0b85796f412f55f17b2168f0217e6f8d2e62534b418fab8fdf31c240a` |
| `2x_MangaJaNai_1400p_V1_ESRGAN_70k_fp16.onnx` | 33,838,648 | `22a72d1afde7005cafa36bbc7e337075ec4182385b1b51ffb0ddabcd51b2354a` |
| `2x_MangaJaNai_1500p_V1_ESRGAN_90k_fp16.onnx` | 33,838,648 | `f9e153c5d485174870d6190a346bf8cfa2a3130d4fb2e71214879097f737d9df` |
| `2x_MangaJaNai_1600p_V1_ESRGAN_90k_fp16.onnx` | 33,838,648 | `f06bb093a7c69517baf0b60c90a5fa7fbf2c93183e56d3829716e82534ccd78b` |
| `2x_MangaJaNai_1920p_V1_ESRGAN_70k_fp16.onnx` | 33,838,648 | `3f9ef3c21c9bf0c44e6521a1f911d8b7ff7b47a72af0ab1012ef3ccc3042bcff` |
| `2x_MangaJaNai_2048p_V1_ESRGAN_95k_fp16.onnx` | 33,838,648 | `fe45cce48c2d5d9538a5801ed4566b75cc8eaf9f6ce7fdfd10f9ba2cc5388a49` |
| `4x_MangaJaNai_1200p_V1_ESRGAN_70k_fp16.onnx` | 34,050,873 | `e2f4bf91be6555104377c9c5b7996b85a0037a763ebe2878394f349ae723c0fb` |
| `4x_MangaJaNai_1300p_V1_ESRGAN_75k_fp16.onnx` | 34,050,873 | `5c8b5f4f65ac27acbfbef19a72b11b4a7e07d3d6d636d2aed15f312971edfb2e` |
| `4x_MangaJaNai_1400p_V1_ESRGAN_105k_fp16.onnx` | 34,050,873 | `afcaa9d2f8bd0fdb1bc7420bc9a14c69a38066874b20546f2c5507ab3d7e2d62` |
| `4x_MangaJaNai_1500p_V1_ESRGAN_105k_fp16.onnx` | 34,050,873 | `e971db885c0ffbde1ba577c4f46e3df239981f55488377e0ee45f4ee88f4aaa1` |
| `4x_MangaJaNai_1600p_V1_ESRGAN_70k_fp16.onnx` | 34,050,873 | `e3c1e31818d0b928779170fa7a15615b0e22e86d89e1fff5f576e04f0a50dc36` |
| `4x_MangaJaNai_1920p_V1_ESRGAN_105k_fp16.onnx` | 34,050,873 | `738cdf38bb8a3c5f68967b1f4858712e95a14e42475756f5ad1ccd5979eb6e59` |
| `4x_MangaJaNai_2048p_V1_ESRGAN_70k_fp16.onnx` | 34,050,873 | `83cb47eafc689c7591e248b575b3af47f4396936296014934256898f81e483a7` |

**表示の保持の確認 (§3.1)**: 作者の README と LICENSE を、調査時の `main` (`d2f8f92d…`) とタグ (`5e9db8e5…`) の 2 つの commit で取得した。

- LICENSE: `main` は CC BY-NC 4.0 の本文 (19,347 bytes、sha256 `41003d4a74749c0220e33dd415042164b5a1093ed401f36277234f772d22d3d0`)、
  タグは CC BY-NC-SA 4.0 の本文 (20,844 bytes、sha256 `58032a8173195237068ab02d429948bc3233d8e6858d1b9ddfdc47e3bbc3d847`)。
  どちらも著作権者の行は無い。§3.1 の `LICENSE` / `LICENSE-1.0.0` はこの 2 つで、作成の道具がこの sha256 を照合する。
- README には著作権表示も、作者が指定するクレジットの書き方も無い。作者は GitHub の利用者 `the-database` としてだけ示されている。
  末尾に Acknowledgements (データセットの準備や試用に協力した人と、学習に使った道具) がある。これはライセンスの表示の指定では
  ないので NOTICE には写さず、NOTICE から固定の commit の README への URI を示す (§2.5)。
- README は、元の画像で見えなくなった網点をモデルが復元するため、元に無い網点を作ったように見えることがある、と説明している
  (報告者が欠点として挙げた点と同じ現象への作者の説明。評価 §9 の観点に入れる)。
- 作者の GUI のリポジトリは `MangaJaNaiGUI` (README の旧名 `MangaJaNaiConverterGui` は転送される)、GPL-3.0。

**合成画像での試行 (2026-11-28、エージェントが比較スクリプト `tools/mangajanai_model/compare_upscale.py` を CPU で実行)**: 製品バイナリではなく、mIV と同じタイル分割 (RGB・0〜1・192px・重なり 32px・端のゼロ詰め) を Python で再現したスクリプトで、100×150 の合成画像 2 枚を流した。実際の漫画のページではない。

- 横方向の滑らかなグレーの階調を入れると、MangaJaNai の 2 倍・4 倍 (1200p) は**グレーを網点に置き換えた画像**を出した(縦方向の隣り合う画素の差の平均: 入力 0、Real-CUGAN 0.21、MangaJaNai 2 倍 48.2・4 倍 38.3。2 倍の出力を目視で確かめると、明るさに応じた大きさの網点が並ぶ)。Real-CUGAN は滑らかなまま。
- 赤と青の単色の画像を入れると、MangaJaNai の出力は**3 チャンネルがほぼ同じ値 (グレー)** になり、色が失われた。4 倍は縞状の強い乱れも出た (単色の合成画像は学習の想定から大きく外れるので、乱れの程度は実際のカラーページとは違い得る)。Real-CUGAN は色を保った。
- 倍率は 2 / 4 が出力の大きさから正しく検出された (F7)。DirectML での実行と、実際の漫画のページでの結果は未確認。
- 利用者の観察 (2026-11-28): 作者の系統のツール yosh で試したところ、グレースケールの部分が網点に変換されるような動作があった。上の試行と合わせると、網点への置き換えはモデル自体の性質と考えられる (yosh 側の処理の有無は未確認)。作者の README の説明 (§4.3 上) とも合う。

---

## 5. 技術設計 (既存の推論経路のまま足す。§1.926 に依存しない)

### 5.1 モデルの識別: 「選ぶもの」と「動かすもの」を分ける (R2 で改訂)

- **利用者が選ぶもの (保存する値)**: `AdjustParams.upscale_model` (`adjustment.rs:442`) の文字列に、論理的な選択を 2 つ足す。
  `"mangajanai_v1_2x"` と `"mangajanai_v1_4x"` (名前は仮)。元の高さごとの 7 種は**保存しない**。
- **選択の型と具体モデルの型を分ける**。今の `AdjustParams::upscale_model_kind()` は具体的な `ModelKind` しか返せず
  (`adjustment.rs:674`)、知らない文字列は「要求なし」に畳まれる。ここに論理名を通すため、高さに依存しない
  **選択の型** (例: `UpscaleSelection { Auto, Fixed(ModelKind), MangaJaNai(Scale) }`) を導入し、保存値の解析・モード判定・
  メニュー・リモートの検査はこの型で行う。**具体モデル** (`ModelKind` に足す 14 種、例: `UpscaleMangaJaNai { scale, height }`)
  は推論・セッション・倍率の記憶 (`SCALE_CACHE`)・TensorRT の除外・診断だけが扱う。**14 種を `upscale_models()` に足さない**
  (足すとメニュー・保存値・循環に 14 種が漏れる)。形の細部は実装担当が決めてよい。
- **解決の場所は 1 か所**: 「選択 + 導入状態 + モデルに入る画像の高さ → 具体モデル / 未導入 / モード外」を 1 つの関数で行う。
  今は同じ判断が 2 系統ある。`final_pipeline.rs::select_final_ai_models` (`:90`) と、通常表示の
  `App::maybe_start_final_ai` (`app.rs:94456`、`effective_upscale_request` と `auto_upscale_model` を自前で組み、
  `model_path` の存在を UI スレッドで確かめる、`app.rs:94512`〜`:94575` 付近)。**両方をこの関数へ寄せる**。
  同じ判定を持つ入口 (Codex R1 の指摘で列挙。実装担当は着手前に grep で漏れを確かめる):
  `final_pipeline.rs::effective_upscale_request` (`:57`)、`settings.rs::allows_upscale_model` (`:3476`) と
  `auto_upscale_model` (`:3492`)、旧経路 (`app.rs:87883` 付近)、`maybe_start_final_ai`、先読み (`app.rs:96933` 付近)、
  PDF の AI 対象判定 (`upscale.rs:146`・`pdf_render_differs_from_native_ai_target`)、本 (`books.rs:566`) と実体化
  (`materializer.rs`)、`adjustment::upscale_menu_items` (`:374`)・`upscale_model_label` (`:404`)、リモートの一覧と検査
  (§5.7)、診断 (`app/diagnostic_checkpoint.rs:101`)。別の場所で高さの帯を書かない (one owner per spelling)。
- **高さに使う値は「タイル分割の前の、実際の入力キャンバスの高さ」** (推論のテンソルは固定のタイルの高さなので、テンソルの高さではない。
  Codex R2 の P2-6 で表現を訂正)。経路ごとに次のとおり:
  - 通常の画像: edit 結果 (`edit_result_cache` の画素) の高さ。
  - PDF: AI の対象になるラスタの PDF は原寸 (native) の描き直しを基本にするが、今のラスタが原寸の **±10% の範囲**なら描き直さずに
    そのまま AI へ流す (`upscale.rs:194` 付近の `pdf_render_differs_from_native_ai_target`、`(0.9..=1.1)`)。表示側のズーム中の例外もある
    (`app.rs:91889`・`:97031` 付近、Codex の参照)。したがって同じページでも、描き直したかどうかで入力の高さが変わり、境界付近では
    選ぶ高さの帯が変わり得る。**解決は実際の入力キャンバスの高さで行い、厳密な原寸の描き直しを必須にしない** (必須にすると
    描き直しの費用が増えるので、別の設計判断になる)。結果の鍵は `edit_size` を含むので、違う高さの結果は混ざらない。
    PDF の保持済み final AI (`retained_final_ai_cache` / PDF retained page cache) は保存済みの `edit_size` で適合を判定し、描き直しを
    省く (`app.rs:92763`・`:96961` 付近)。この契約は変えない。
  - AI 処理サイズの上限は「縮めてから処理」ではなく「上限を超えたら処理しない」規則 (`upscale.rs:146`、`final_pipeline.rs:100`)。
    新しい事前の縮小を入れない。
  - 実装担当は各経路で「解決に渡す高さ = タイル分割前の入力キャンバスの高さ」をテストで固定する。境界付近 (例: 1760 / 1761px) の原稿、
    PDF の ±10% の範囲の内と外、再表示、サイズ上限の変更を検証の対象にする。
- 旧版の mIV がこの値を読んだ場合: `from_str` が知らない値は「アップスケールなし」・表示は「不明」になり、値自体は保持される
  (`adjustment.rs:679`、`:404`。Codex R1 で確認)。設定 DB の形は変えないので移行処理は要らない (保存する値の種類が増えるだけ)。

### 5.2 取得・検証 (案 (a)、R5 で改訂)

- 置き場所: `<data_dir>/addons/mangajanai/` (既存のアドオンと同じ規則。ポータブルはその data_dir の下)。
- **既存の `src/addon.rs` の共通の取得をそのまま使う** (index の取得 → 種類ごとの index の検証 → ファイルごとの取得と `.partial` からの
  再開 → bytes / sha256 の照合 → staging → rename → `INSTALL_OK` → `active.json`、取り消し、走査)。`AddonKind` に MangaJaNai を足し、
  `index_name()` / `default_base_url()` / 環境変数での差し替え (`MIV_*_MODEL_BASE_URL`、`addon.rs:558` 付近) を既存の 3 種と揃える。
  R4 までの (a2)/(b) にあった 7z の展開・作者の URL・ファイルからの取り込みは、アプリから無くなる (展開は §3.1 の作成の道具が行う)。
- **index の検証** (深度の `depth_addon::validate_index`、`depth_addon.rs:15` と同じ形。Codex R5 で明確化): schema、model_id、
  **全 17 ファイルの名前と種類 (`FileKind`) の固定の組** (ONNX 14 個は Model、`LICENSE`・`LICENSE-1.0.0` は License、`NOTICE` は Notice。
  深度は個数とは別に名前と種類の組を確かめている、`depth_addon.rs:68`)、**全ファイルで `parts` が空** (個別ファイルで配る。共通処理は
  `parts` があると別の資産名から取得する、`addon.rs:1231`)、名前の重複と予約名・安全な名前、sha256 の書式、bytes と合計の上限、各ファイルの
  license の文字列 (固定の値と完全一致。値は実装で決める。SPDX の `OR` のような「どちらかを選べる」と読める書き方にしない)。
  モデルの sha256 をコードに固定する必要はない (下の信頼の起点)。
- **信頼の起点**: 既存のアドオンと同じく、mIV の Release の index の bytes / sha256 に従う。**どの ONNX ファイルがどの倍率・高さか
  (ファイル名 → 具体モデル) の対応表はコードに持つ** (F1 で決まる 14 個の名前)。index の ONNX の名前の集合が対応表と一致しなければ
  index の検証で失敗にする。
- **走査の保証**: 既存アドオンと同じく worker 上で全ファイルを再ハッシュする (`addon.rs:1080` 付近と同じ保証)。保証を弱める
  (大きさと `INSTALL_OK` だけにする) 場合は、走査の費用を計測してから設計判断として本書に記録する (実装担当の裁量にしない)。
  `AddonStatus::Valid` は 1 つのモデルのパスしか持たず、走査は index の最初の Model を返す (`addon.rs:677`・`:1094`) ので、
  **対応表の行 → 具体モデル → パス**を返す形を足す (14 個すべてが一致したときだけ Valid)。
- **削除は既存と違う**: 既存の削除はその場で消す (`addon.rs:1131` の `remove_for_kind`)。MangaJaNai は §5.6 の「次回起動時に削除」の
  予約にする (削除予約の印と起動時の削除を足す)。
- UI スレッドは走査の結果を App に持たせたもの (導入状態と対応表) だけを読み、ファイル I/O・ハッシュ・`model_path` の
  存在確認をしない (今の UI スレッドの `model_path` 呼び出し `app.rs:87853`・`:87890`・`:94537`・`:94570` は §5.1 の解決関数が
  置き換える)。
- 同意画面は §2.5。既存のアドオンは「ダウンロード / 今はしない」だけで明示の同意の段が無い (`ui_dialogs/depth_addon.rs:481`) が、
  非営利の条件を読んだうえで進めるため、**ボタンを「同意して追加」にし、ライセンス本文へのリンクを同じ画面に置く**
  (チェック欄は足さない。ボタン 1 つで同意と開始を兼ねる)。
- 取得中の表示は**既存アドオンと同じく非モーダル**の進捗 (深度アドオンの Running は非モーダル、
  `ui_dialogs/depth_addon.rs:105`。R1 の記述「モーダル」は誤りだった)。取得中は導入状態が「未導入」のままなので、その間に
  MangaJaNai を選んでも §5.6 の未導入の扱いになるだけで、新しい組み合わせは生じない。導入状態は配置の完了の 1 点で変わる。
- 導入済みのとき「追加」は出さない (初版は Release が 1 つなので更新は無い。壊れていれば走査で Valid にならず未導入に戻る)。

### 5.3 推論経路

- タイル処理・端のゼロ詰め・重なりの合成・倍率の自動検出 (`upscale.rs`) はそのまま使う。
- **fp16 の入出力 (F2 で確定)**: ファイルを変換しない (§2.4)。推論の直前に f32 → f16、直後に f16 → f32 を行う
  (`half` は既に依存にある、`Cargo.toml:474`)。入力の要素型は**セッションと一緒に持つ** (セッション作成時に読み、別の
  型情報のキャッシュを足さない。Codex R1 の P1-4 の推奨)。倍率の検出 (`detect_scale_factor`、`upscale.rs:222`) も同じ変換を通す。
  初版は DirectML (メインプロセス内) だけなので、TensorRT worker の通信 (f32 の byte 数を検査) は変えない (§5.5)。
- **3 チャンネル (F3 で確定)**: 今の経路 (`to_rgb8`) のまま。1 チャンネルの分岐は作らない。色の並びと値の範囲は既存の ESRGAN 系と
  同じ前提 (RGB・0〜1) で始め、評価の最初に確かめる (§9)。白黒の入力で出力にわずかな色が乗るかも評価で見る。
  乗る場合に出力を輝度へ戻すかは、評価の結果を見て決める (初版の必須にしない)。
- タイルの大きさ: 既定の 192 (DirectML) のまま始め、`bench_ai --tile-size` で 2 倍・4 倍それぞれを計測して決める
  (`upscale.rs:57`)。計測するまで数値を約束しない。
- 透明度は既存どおり別に Lanczos3 で拡大する (`upscale.rs:412`)。

### 5.4 セッションと VRAM (R2 で改訂)

- **セッションの退去規則を足さない**。既存の `AiRuntime` は `ModelKind` ごとのセッションを読み込んだまま持ち、自動では退去しない
  (`runtime.rs:775` の `load_model` は既にあれば何もしない。退去は明示の `unload_model` だけ、`runtime.rs:1022`)。MangaJaNai の
  具体モデルも同じ扱いにする。
- R1 の「同時に 1 つだけ持ち、別の高さを読むときは前を drop」は採らない。セッションの mutex はタイル単位で取られる
  (`runtime.rs:1004`、`upscale.rs:559`) ので、別の consumer (本・旧経路など) が退去させると実行中の画像の次のタイルが
  `ModelNotFound` になる (Codex R1 の P1-4)。これを防ぐ「画像 1 枚の間の所有」を作るより、退去しない方が状態が少ない。
- 費用: 高さの違うページが混ざる本では、最大 14 種のセッションが同時に残り得る。重みは fp16 の ESRGAN 系で 1 つ約 34 MB、
  14 個で約 0.48 GB (§4.3 F8) で、加えて DirectML の作業領域が要る。**評価 (§9) で、1 冊の中の高さの種類と VRAM を
  測り、問題があれば利用者に諮る** (例: 本ごとに高さの帯を 1 つに固定する案)。
- `bench_ai` は先に全モデルを読み込む作り (`bin/bench_ai.rs:323`) で、退去しないなら今の作りのまま測れる。

### 5.5 TensorRT

- **初版は TensorRT の worker へ回さない** (`TRT_WORKER_MODEL_KINDS`、`trt_worker_lifecycle.rs:1464` に入れない)。
  TensorRT のバックエンドを選んでいても、MangaJaNai はメインプロセスの DirectML で動く (高速汎用と同じ扱い、
  [tensorrt-worker-design.md](tensorrt-worker-design.md) の該当節)。
- **同型の入口も閉じる** (Codex R1 の P2-10): `--tensorrt-build` は worker の対象表を使わず独自の除外条件を持つ
  (`tensorrt_builder.rs:49`・`:62`)。worker の `LoadModel` も文字列を解析して直接読む (`trt_worker_runtime.rs:387`)。
  MangaJaNai の具体モデルを `ModelKind::from_str` が受け付けるなら、この 2 か所で**明示的に拒否**し、既存 5 種の対応範囲が
  変わらないことと合わせてテストで固定する。
- 理由: (1) 高速化パックに事前ビルドのエンジンを入れない (§2.4)。(2) その PC でのエンジン作成は 1 種 60〜90 秒 (2026-04 の
  利用者実測、`runtime.rs:937` のコメント) で、14 種を高さごとに初回に作ると、ページを開くたびに待ちが出る組み合わせが増える。
  (3) fp16 の入出力なら worker の通信の変更も要る。
- 後続 (初版の後、評価で必要と分かれば): MangaJaNai を worker へ回し、エンジンはその PC で作る。キャッシュの場所は
  `tensorrt-engines/<as_str>/` で既に具体的なモデルごとに分かれる (`runtime.rs:923`)。§1.926 の結論 (固定形のエンジン等) が
  出ていれば、そちらと合わせて設計し直す。

### 5.6 導入・削除・未導入のとき (R2 で改訂)

**導入状態を結果の鍵に入れる。** R1 の「導入・削除の後に AI 機能モード変更と同じ失効を呼ぶ」は採らない。
`apply_ai_feature_mode_change` (`app.rs:87342`) が消すのは現在 App にマウントされている context のものだけで、別窓の bundle
(`app/viewer_context_registry.rs`) の完成画像・失敗状態・pending は残る。機能モードの変更はハッシュ (`app.rs:8297`) の中の値も
変わるので結果的に分かれるが、導入・削除では保存値もハッシュも変わらない (Codex R1 の P1-2)。そこで:

- `hash_adjust_color_ai_params` (`app.rs:8297`) に、**選択が MangaJaNai のときだけ**「解決関数の結果の種別 (具体モデルとして
  動く / 未導入)」を入れる。導入・削除の前後で鍵が変わるので、全 context・共有キュー・保持の LRU (`retained_final_ai_cache` の
  鍵は `color_ai_hash` を含む) のどこに古い結果が残っていても、新しい要求とは一致しない。context ごとの失効処理を足さないので、
  detached の経路に新しい処理を入れずに済む (ハッシュ関数は全 context 共通。detached に触れる変更かどうかは独立レビューで確かめ、
  触れるなら [detached-rework-plan.md](detached-rework-plan.md) に記録する)。
- 古い鍵の pending が完了しても、その結果は古い鍵の項目に入るだけで、表示は新しい鍵で要求し直す。古い項目は既存の LRU・
  keep-set の退去で消える。
- **本・外部ツール向けの実体化** (`materializer.rs:651`・`:667`) の指紋にも同じ「解決の種別」を入れる (Codex R1 の P1-3)。
  導入前に作った「AI なし」のファイルや、削除前に作った MangaJaNai 適用済みのファイルを、状態が変わった後に再利用しない。
- **リモートの AI キャッシュの世代** (`remote_ai_model_epoch`、`remote_ipc/container.rs:9261` 付近) は、モデルのパス・大きさ・
  更新時刻をハッシュする。MangaJaNai は解決後の具体モデルで計算されること、未導入の状態も区別されることを実装担当が確かめる。
  ただし世代は native の画素キャッシュの鍵には入るが、完成した結果を確かめ直す `RemoteAiResultIdentity` には入らない
  (`remote_ipc/container.rs:1835`・`:5739` 付近、Codex R2 の P2-5)。導入は非モーダルなので、リモートの処理中に導入状態が変わる
  組み合わせが残る。**要求が使った導入状態の snapshot (下記) を native の鍵と `RemoteAiResultIdentity` の両方に入れ、完了時に今の
  状態と比べて違えば既存の `Superseded` で捨てる**。保存済みの完成 bytes をさかのぼって書き換えない。
- **削除は「次回起動時に削除」にする** (Codex R1 の P1-5 への対応。状態を減らす手)。削除の操作では、(1) App の導入状態を
  すぐ「削除予約 = 未導入」にし (以後の新しい要求は未導入として扱われ、鍵も変わる)、(2) 削除予約の印をアドオンのフォルダに
  書き、(3) ファイルは消さない。次回起動時、アドオンの走査 worker が AI の推論より前に (導入状態を公開する前に) 予約済みの
  パックを消す。こうすると、実行中の推論・別 consumer のロード・UI スレッドからの `unload_model` (sessions の mutex を待つ、
  `runtime.rs:1022`) の順序を設計しなくて済む。今のセッションはプロセスの終了で消える。費用: 削除してもディスクの空きは
  再起動まで戻らない (画面に「次回起動時に削除します」と出す)。削除予約の後の再追加は下の「削除予約の後の再追加」の規則による。
- **導入状態の snapshot を要求に持たせる** (Codex R2 の P1-1): 導入状態 (種別・検証済みの対応表・世代) は、アドオンの owner が
  公開する不変の値にする。表示・先読み・実体化・リモートの各要求は、**受付の時点の snapshot を 1 つ取り**、結果の鍵・実体化の指紋・
  モデルの解決・ロードはすべてその snapshot を使う (途中で最新の状態を読み直さない)。高さに依存する具体モデルの決定は、画素が
  得られた後でよい。削除予約はファイルを消さないので、予約の前に受け付けた要求は snapshot のパスでそのまま完走し、結果は古い鍵に入る。
- **走査が終わるまでの状態** (Codex R2 の P1-2): 導入状態は「確認中 / 導入済み / 未導入 / 削除予約」の 4 つ。既存のアドオンは初期状態が
  未導入で走査は要求したときだけ行う (`addon.rs:816`・`:848`) が、MangaJaNai は「確認中」から始める。確認中の MangaJaNai の要求は
  **実行しない (保留の待ち行列は作らない)**。鍵に「確認中」が入るので、走査が終わって「導入済み」になれば鍵が変わり、通常の要求で
  計算し直される。確認中は「未導入」の注記・トーストを出さない。
  - **確認中は「AI 不要」でも「未導入の確定」でも「失敗」でもない、「準備中」として扱う** (Codex R3 の P1)。鍵が変われば表示は
    計算し直されるが、1 回で終わる操作は鍵の変化ではやり直されないため、確認中の暫定の (AI を掛けていない) 画像を完成した出力として
    渡さない。経路ごとに:
    - 表示: 確認中は既存の「AI 待ち」と同じ扱い (最終合成を `complete` にしない。AI が始まらなければ `complete=true` にする今の判定、
      `app.rs:95703`・`:95710` 付近、に「準備中」を入れる)。
    - コピー・保存など完成結果を取る操作 (`app.rs:95854` 付近): AI の処理中と同じ既存の扱い (完成を待つ・処理中と知らせる) に乗せる。
    - 本・外部ツール向けの実体化: runner はモデルの選択が無ければ入力を返して成功する (`books.rs:566`・`:574`) ので、確認中は
      **受付を確定しない**。走査の完了の通知を受けてから受付を確定し、その時点の snapshot を固定する。
    - リモート: 選択なしは `NotApplicable` で完成結果がなければ終わる (`remote_ipc/container.rs:5713`・`:5941`・`:5951`) ので、確認中は
      `NotApplicable` にせず、既存の準備中の段階 (モデルの準備待ち) として扱い、走査の完了後にその時点の snapshot で受付を確定する。
    - どれも既存の準備判定・完了通知に「準備中」を足すだけにし、専用の保留キューは作らない。確認中は走査が終わるまでの準備の段階で、
      起動直後・初回の要求・環境設定から始めた走査のどれでも起きる (通常の利用の条件なので、まれな失敗として割り切らない)。
  - 走査を始める時点: 起動時にアドオンの worker が**削除予約の印の有無だけ**を見る (ファイル 1 つの確認)。印があればパックを消してから
    「未導入」を公開する。印が無ければ、全ハッシュの走査は MangaJaNai が初めて要求されたとき・環境設定の AI のページを開いたときに
    行う (使わない人の起動時に全モデルを読まない)。
  - 削除の owner は**通常の GUI の App が持つ MangaJaNai アドオンの worker だけ**。`ModelManager::new()` (`model_manager.rs:213`) や汎用の
    走査に削除を混ぜない。TensorRT の子プロセス (`trt_worker_runtime.rs:85`) と `--tensorrt-build` は MangaJaNai を拒否し (§5.5)、
    アドオンのフォルダに触らない。`bench_ai` (`bin/bench_ai.rs:248`) のような headless の道具は App の走査を通らないので、MangaJaNai の
    パスはコマンドラインで明示したものだけを使い、削除・予約の印には触らない。起動時にファイルを開く入口 (`lib.rs:2320` 付近) も
    同じ解決関数を通るので、確認中なら実行しないだけで済む。
- **削除予約の後の再追加** (Codex R2 の P2-3): 同じ起動の中で削除予約の後に「追加」を押したら、**予約の印を消して既存のパックを
  確かめ直す (再走査) だけ**にし、通常の取得・展開・配置 (同じ置き場所を消してから rename する、`addon.rs:1278`・`:1284`) は走らせない。
  ファイルは起動中に消えないので、置き換えの競合は起きない。予約の書き込みと解除は同じアドオンの owner の操作として直列にする
  (既存の `AddonOperation` が 1 度に 1 つ)。
- **旧経路の `(idx, bg)` の 3 つの map** (`ai_upscale_cache` / `ai_upscale_pending` / `ai_upscale_failed`、`app.rs:19121` 付近) は共通の
  ハッシュが届かない (Codex R2 の P2-4)。Codex の調査では、この系統の本番の先読みの producer は今は使われていない。**MangaJaNai は
  この旧経路へ流さない** (解決関数が旧経路には MangaJaNai を返さない) と決め、実装担当は旧経路が本番から到達するかを確かめて記録する。
  到達するなら、要求・結果・失敗に snapshot を通す。
- 導入は加えるだけ (導入前は誰も使っていない) なので、配置の完了で導入状態を「導入済み」にし、鍵が変わることで
  再計算される。導入の完了でセッションを触る処理は要らない。
- **未導入で MangaJaNai が選ばれているとき** (プリセット・お気に入り・標準に保存済みで、削除した・設定を別の PC へ移した等):
  - 表示: AI のアップスケールは行わない。**別のモデルへ黙って切り替えない**。補正パネルには、AI 機能モードで動かないモデルを
    選んでいるときの注記 (`ui_adjustment_panel.rs:10762` 付近) と同じ形で「(MangaJaNai が追加されていないため実行されません)」を
    出す。フルスクリーンでは同じ場所のトースト (`ui_fullscreen.rs:35795` 付近) を出す。保存済みの設定は消さない (再導入で戻る)。
  - 本・外部ツール向けの実体化: **既存の「モデルが使えない」失敗の契約を保つ** (入力をそのまま返して成功にしない、
    `books.rs:475` 付近の runner の扱いを実装担当が確かめる)。保存済みの本は自動で書き換えない。
  - 今の「導入済みのはずのモデルが無い」経路はログだけで黙って飛ばす (`app.rs:87906`・`:94570`) ので、MangaJaNai の
    未導入はこの経路に混ぜず、解決関数 (§5.1) の時点で「未導入」として扱う。

### 5.7 表示・先読み・書き出し・本・リモート・キー操作 (R2 で改訂)

- 表示・先読み・ページ送り: §5.1 のとおり `maybe_start_final_ai` と `select_final_ai_models` の両方を解決関数へ寄せる。
  キューと取り消しの規約 ([async-architecture.md](async-architecture.md) §3.2.1) は変えない。
- AI 機能モード: 「低負荷」では選べない・動かない (`settings.rs:3476` の `allows_upscale_model` は「高画質」だけ許可)。
  自動選択 (`auto_upscale_model`、`settings.rs:3492`) は初版では変えない (§6)。
- 書き出し・クリップボード・本: 最終段の AI 結果を使う経路は解決関数を通る。一括書き出し (`export_batch`) と MCP と操作の
  スクリプトには AI モデルの選択が無い (調査時、Codex R1 で確認) ので変更なし。動画のアップスケールは独自の固定 3 モデル
  (`video/upscale/job.rs:65`) で、対象外。
- **選択の受付を 1 つにする** (Codex R1 の P2-7): 補正パネルのラジオ (`ui_adjustment_panel.rs:10792` 付近の picker の直接保存を
  含む)、フルスクリーンの選択 (`apply_fullscreen_ai_model_selection`、`ui_fullscreen.rs:35774`)、直接選ぶキー、U キーの循環、
  ゲームパッドを、共通の「選択の受付」へ通す。未導入の MangaJaNai を選んだら §5.2 の同意画面を出し、値は導入が終わるまで
  変えない (取り消したら元の選択のまま)。**同意して導入が終わっても、最初の選択の操作は完了しない**。利用者に
  もう一度選んでもらう (完了の通知で「MangaJaNai を選べるようになりました」と案内する)。適用先 (ページ・scope) を覚えておく
  保留の状態は作らない (Codex R2 の P3-8)。
- **循環** (U / Shift+U、ゲームパッド): 対象は「モードで許可され、導入済み」の項目。現在値が未導入の MangaJaNai のとき
  (今の循環は、現在値が一覧に無いと値を保ったまま何もしない、`ui_fullscreen.rs:39243`・`:39255`、
  `app/gamepad_input.rs:6486`・`:6993`・`:8160`)、全項目の並び (`upscale_menu_items`) でのその位置から、次 / 前の選べる項目へ進む。
  Alt+U は既存どおり「なし」へ。この規則は MangaJaNai の未導入にだけ適用し、ほかの「一覧に無い値」の既存の挙動は変えない
  (変えるなら別に相談する)。
- **直接選ぶキー**: `FS_AI_MODEL_DIRECT_ACTIONS` (`ui_fullscreen.rs:5177`) に `KeyAction` を 2 つ足し、既定のキーは割り当てない
  (`ini_name` / `context` / `trigger` / `default_chords` / `ALL_ACTIONS` / `docs/keymap.ini.default` を揃える。
  [keymap-spec.md](keymap-spec.md))。
- **リモート** (Codex R1 の P2-8): 一覧 (`remote_ai_model_catalog`、`remote_ipc/ui.rs:4752`) は未導入なら `selectable = false` にし、
  表示名に「(未導入)」を付ける。`selectable` は Web UI のボタンを無効にするだけで、サーバの保存処理 (`remote_ipc/mod.rs:741`) は
  検査しない。Web UI は AI の値を含む設定全体を送り返す (`crates/remote-web/web/app.js:12109`・`:12236` 付近) ので、サーバの規則は
  **「保存済みの未導入の値をそのまま保つ更新は受け付ける (明るさだけ変えた等)」「未導入の値へ新しく変える更新は拒否する」**。
  `effective_ai_enabled` と、AI を実行しないときの表示も解決関数の結果で決める。リモートからは導入できない (同意画面は
  PC 側だけ)。IPC の型は変えない見込み (一覧の中身が増えるだけ)。版を上げる必要があるかは
  [web-remote-plan.md](web-remote-plan.md) の版管理の規則で実装担当が確かめる。
- 診断: `previous_run_diagnostics/checkpoint.rs:30` の `DiagnosticModel` は網羅の列挙なので足す。

### 5.8 変更が見込まれる場所 (実装担当が着手前に確かめる)

| 場所 | 変更 |
| --- | --- |
| `src/ai/mod.rs` | 具体モデル (`ModelKind`) の追加、`as_str` / `from_str` / `display_label`、選択の型 |
| `src/adjustment.rs`、`src/ai/final_pipeline.rs`、`src/settings.rs` | 選択の型の解析、解決関数、モード判定、メニューの項目・ラベル |
| `src/app.rs` (`maybe_start_final_ai`・旧経路・先読み・`hash_adjust_color_ai_params`)、`src/books.rs`、`src/materializer.rs` | 解決関数への寄せ (§5.1)、鍵と指紋への解決の種別 (§5.6)、未導入時の失敗の契約 |
| `src/ai/model_manager.rs` | MangaJaNai のパスを導入状態の対応表から返す (UI スレッドではファイルを見ない) |
| `src/ai/upscale.rs`、`src/ai/runtime.rs` | fp16 の入出力の変換 (F2 で必須と確定)。入力の型をセッションと一緒に持つ |
| `src/ai/tensorrt_builder.rs`、`src/ai/trt_worker_runtime.rs` | MangaJaNai の明示の拒否 (§5.5) |
| `src/addon.rs`、新しい `src/mangajanai_addon.rs`、`src/ui_dialogs/` の新しいダイアログ | `AddonKind` の追加・index の検証・ファイル名の対応表・削除予約と起動時の削除、同意画面、環境設定の一覧 |
| 新しい `tools/mangajanai_model/`、`docs/release-checklist.md` | Release の資産の作成の道具とそのテスト、公開の手順 (§3.1) |
| `src/ui_adjustment_panel.rs`、`src/ui_fullscreen.rs`、`src/app/gamepad_input.rs`、`src/keymap.rs` | 選択の受付の共通化・循環・未導入の注記・直接選択の `KeyAction` |
| `src/remote_ipc/ui.rs`、`src/remote_ipc/mod.rs`、`src/remote_ipc/container.rs` | 一覧の `selectable`・保存の受付の規則・キャッシュの世代 |
| `src/previous_run_diagnostics/`、`src/app/diagnostic_checkpoint.rs` | 診断の列挙・選択の型 |
| `src/ui_dialogs/about.rs`、`README.md`、`installer/readme*.txt` | ライセンス一覧・第三者の案内 (§2.5) |
| `src/bin/bench_ai.rs`、`tests/` | 計測・テスト |
| `htdocs/mimageviewer/manual/`、`index.html`、`privacy.html` | 機能の説明・**通信の記述** (GitHub Releases から追加モデルを取得する通信に MangaJaNai が加わる。privacy の「ネットワーク通信」「端末内に保存されるデータ」と製品ページの「安心して使えます」を必ず見直す) |
| `docs/preset-and-adjustment.md` §2・§4・§7、`docs/display-pipeline.md` | 設計文書の同時更新 (キャッシュ無効化の早見表に「導入状態の変化」の行を足す) |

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

- **R5 までの案**: 利用者が MangaJaNai を明示して選んだときは、カラーのページにもそのまま掛ける (選んだものが動く。実行時の状態で黙って
  切り替えない)。UI の表示名と説明に「白黒の漫画向け」と書く。
- **見直しが要る (§4.3 の合成画像での試行)**: MangaJaNai の出力はグレーになり、カラーのページの色が失われる見込み。また滑らかな
  グレーの塗りは網点に置き換わる。どちらも「白黒の漫画向け」という作者の説明どおりの性質だが、カラーの扉絵を含む本で全ページに掛けると、
  カラーのページが白黒になる。扱いは利用者が決める (§7 Q3-5)。実際のカラーページでの結果を評価 (§9) で見てから決める。
- **利用者の案 (2026-11-28)**: 疑似カラーの「モノクロのみ」と同じように、モノクロの画像にだけ MangaJaNai を掛け、それ以外は
  高速汎用など別のモデルを使う設定。疑似カラーは `ColorizeMode::MonochromeOnly` で `colorize::is_near_monochrome`
  (`colorize.rs:465`・`:473`、許容値つき) を使う前例がある。ページの内容で具体モデルが変わるのは、既存の「自動」の分類
  (`select_final_ai_models` の `category_override`、`final_pipeline.rs:87` 付近) と同じ種類の判定で、§5.1 の解決関数の入力に
  「モノクロ判定の結果」が加わる。モデル選択の UI と合わせて後で相談する (利用者の希望)。
- IllustrationJaNai (カラー用) は初版では採用しない。V2・V3 は pre-release で、V3 の FDAT は chaiNNer で読めないと作者が書いている
  (§1.1)。モデルの系統も演算も別なので、追加するなら別の項目として調べ直す。

---

## 7. 利用者に決めてほしい点

| # | 決めること | 選択肢 (推奨を先頭) | 費用・影響 |
| --- | --- | --- | --- |
| 決定 | 配布方式・問い合わせ・表記・非営利の事実・TensorRT の扱い (2026-11-28) | (a) mIV の GitHub Releases、問い合わせは送らない、ライセンスは来歴を併記、無料で費用を取る経路なし・Store 無料・広告なし、TensorRT を選んでいてもこのモデルだけ DirectML | §3.0 |
| Q1-5 | 利用目的を確かめない方針 | **同意画面で非営利の条件を案内するだけにし、申告や制限の仕組みは作らない** / 利用目的の申告を求める | §2.3 の 3.。ライセンスから導いた結論ではなく製品の方針 |
| 済 | 実ファイルの確認 (2026-11-28 了承・実施) | fp16 の入出力・3 チャンネル・動的な形・14 個だけ・展開後 約 0.48 GB | §4.3 |
| Q3-1 | 初版の選び方 | **S2 (倍率は手動、高さは自動)** / S1 / S4 も初版に入れる | §6 |
| Q3-2 | 初版の範囲 | **DirectML だけ・白黒の 2 倍と 4 倍・IllustrationJaNai なし** / TensorRT も初版に入れる | TensorRT を入れると、エンジン作成の待ちと worker の通信の変更が加わる (§5.5) |
| Q3-4 | 削除の扱い | **次回起動時に削除 (ディスクの空きは再起動まで戻らない)** / その場で削除 | その場で削除するには、実行中の推論・別の処理のロードとの順序の設計が要る (§5.6) |
| Q3-5 | カラーのページの扱い・モデル選択の UI (§6.4) | 評価の後に相談する。候補: **モノクロの画像だけ MangaJaNai、それ以外は別のモデル (利用者の案、疑似カラーの「モノクロのみ」と同じ判定)** / そのまま掛ける (色が失われることを UI に明記) / カラーと判定したページでは実行せず注記を出す (`classify.rs` の判定を使う。実行時の判定で動作が変わる組み合わせが増える) / 白黒専用の本の設定にする | §4.3 の試行で、出力はグレーになり色が失われる見込み |
| Q3-3 | 評価の進め方 | **実ファイル確認の後、利用者の漫画で Real-CUGAN と見比べてから実装の可否を決める** / 評価せず実装する | 報告者は「元に無いトーンが生成される」ことも欠点として挙げている。採用の判断材料は見比べしかない |

---

## 8. 状態の組み合わせを減らす検討・まれな失敗の割り切り

CLAUDE.md の 2 つの方針で検討した結果。

| 手 | 採否 | 理由 |
| --- | --- | --- |
| 取得をモーダルにする | **不採用 (R2)** | 既存のアドオンは非モーダル。導入状態は配置の完了の 1 点でしか変わらず、取得中は「未導入」として扱うだけなので、モーダルにしなくても組み合わせは増えない (§5.2) |
| 導入後に自動で MangaJaNai を選ばない | **採用** | 「導入完了」と「表示中のページの AI」の組み合わせを作らない。深度の「自動で 3D に入らない」と同じ |
| 高さの帯を保存せず、入力の高さから毎回導く | **採用** | ページごとの選択状態・移行処理が要らない。解決は 1 か所 |
| 倍率を自動にしない (S3 不採用) | **採用** | 表示の大きさの変化とモデルの切り替えの組み合わせを作らない |
| 導入状態を結果の鍵・実体化の指紋に入れる (R2) | **採用** | context ごとの失効処理 (別窓の bundle・共有キュー・保持の LRU を 1 つずつ消す) を作らない。鍵が変われば古い結果は使われない (§5.6)。R1 の「機能モード変更と同じ失効を呼ぶ」は別窓に届かないので撤回 |
| 削除は次回起動時に行う (R2) | **採用** | 実行中の推論・別 consumer のロード・unload の順序を設計しない。プロセスの終了でセッションが消え、起動時の走査で推論より前に消す (§5.6)。費用はディスクの空きが再起動まで戻らないこと |
| MangaJaNai のセッションの退去規則 | **作らない (R2)** | 既存のモデルと同じく読み込んだまま持つ。R1 の「同時に 1 つ」は実行中の画像のタイルの間に退去が起き得るので撤回 (§5.4)。VRAM は評価で測る |
| 初版は TensorRT に回さない | **採用** | 14 種のエンジン作成の待ちと、DirectML / TensorRT の両経路の組み合わせを初版から外す |
| 確認中の要求は実行しない (保留の待ち行列を作らない) (R2) | **採用** | 鍵に確認中が入るので、走査の完了で自然に計算し直される。保留から再開する状態機械が要らない |
| 削除予約の後の再追加は予約の解除だけ (R2) | **採用** | 起動中はファイルを消さないので、置き換えの配置と実行中のロードの競合を作らない |
| 導入後に最初の選択を自動で完了させない (R2) | **採用** | 適用先を覚えておく保留の状態を作らない。もう一度選んでもらう |
| 既存の拡張パックと同じ取得の経路にする (R5) | **採用** | 7z の展開・作者の URL・ファイルからの取り込みの 3 つの入口をアプリに作らない。取得・再開・検証・走査は既存の 3 種と同じ仕組みに乗る (§5.2) |
| 2 倍と 4 倍を 1 つのパックにする (R5) | **採用** | 「片方だけ導入済み」の組み合わせを導入状態・削除予約・走査・メニューに作らない。費用は片方しか使わない人も 14 個すべてを取得すること (§3.1) |
| リモートからは導入させない | **採用** | 同意画面を PC 側だけに置く。リモート接続中は PC がモーダルで止まっている前提 ([web-remote-ai-plan.md](web-remote-ai-plan.md) §1.1) も崩さない |
| 未導入のとき別モデルへ自動で切り替える | **不採用** | 選んだものと違うものが動く。注記を出して実行しない方が状態が単純 |

まれな失敗は割り切り (ログ + 通知 [+ やり直しの入口])。取得の失敗・ディスクフル・sha256 の不一致は、既存のアドオンと同じくログと通知を出し、
「もう一度追加してください」とする。自動の再試行・失敗の種類分けは足さない (既存の `.partial` からの再開はそのまま使う)。起動時の削除 (§5.6) が失敗した場合は、ログと通知を出し、削除予約を残して次の起動で再び試みる (それ以上の回復処理は足さない)。保存済みの設定 (MangaJaNai を選んだプリセット等) は、失敗を理由に消さない。

---

## 9. 検証計画と受入条件 (実装の前と後)

実装の前 (Q2・Q3-3 の了承後):

1. §4 の形の確認 (**済**、§4.3)。続けて、推論を動かす最初の手順で、DirectML で読めること (F6)・色の並びと値の範囲 (F3)・倍率の
   検出 (F7)・2 倍の端の継ぎ目 (F5) を確かめる。
2. 評価: 利用者が手元の白黒漫画 (元の高さの違う数冊) で、Real-CUGAN 4x と MangaJaNai 2 倍 / 4 倍を見比べる。道具は
   `tools/mangajanai_model/compare_upscale.py` (mIV と同じタイル分割、DirectML。利用者の環境では `onnxruntime-directml` の venv が要る。
   出力は 1 ページにつき 3 枚の PNG と `timings.csv`)。グレーの塗りが網点に置き換わる性質 (§4.3) を踏まえて見る。
   **比較資料を作成済み (2026-11-28)**: 利用者が mIV の本棚「UP比較」に置いた 12 ページ (高さ約 4096px。mIV の既定の AI の上限
   (長辺 4096px 未満) に当たるので、このままでは mIV は拡大しない) を、利用者の選択で高さ 1200px と 2048px に縮小して入力にし、
   エージェントが `compare_upscale.py --source-height` を DirectML (`onnxruntime-directml` 1.24.4、venv は
   `G:\home\mimageviewer-mangajanai-assets\venv`) で実行した。`make_compare_html.py` で一覧の HTML
   (`G:\home\mimageviewer-mangajanai-assets\compare\index.html`。原本・縮小した入力・3 モデルの出力を同じ位置で並べ、行を押すと
   全体を任意の位置・倍率で比べられる) を作った。DirectML で読めること (F6) と倍率 (F7) は、この実行で確かめた。
   処理時間の中央値 (2 ページ目以降、タイル 192px、RTX 4090): 入力 1200px で Real-CUGAN 4x 1.25 秒・MangaJaNai 2x 1.2 秒・4x 2.52 秒、
   入力 2048px で 3.39 秒・3.2 秒・6.69 秒 (スクリプトでの計測で、mIV 本体の計測ではない)。カラーの表紙 (0002) は MangaJaNai の
   出力がグレーになった (一覧の目視)。画質の判断は利用者が行う。比べるのは
   トーンの再現・生成される模様 (作者の README は、見えなくなった網点の復元が元に無い網点に見えることがあると説明している、§4.3)・線のにじみ・タイルの継ぎ目 (重なり 32px で目立たないか)・カラーのページでの結果。
   画質の判断は利用者が行い、エージェントは「改善した」と書かない。
3. 計測: `bench_ai` (重いジョブは `run-heavy.ps1` 経由) で、同じ入力画像・同じ GPU・DirectML で、2 倍 / 4 倍それぞれの
   全体時間・VRAM・タイルの大きさ別の時間を測る。加えて、**2 倍率 × 7 高さの 14 種をすべて読み込んで実行した後の常駐 / ピークの
   VRAM** を、既存のモデルを使った後の状態も含めて測る (§5.4 の退去なしの最悪の場合。Codex R2 の P2-7)。2 倍のモデルと既存の 4 倍のモデルを、そのまま速度の改善率として比べない
   (§1.926 の記録と同じ注意)。

実装の後 (受入条件):

- 解決関数の単体テスト: 高さの帯の境界 (§6.3)、未導入・削除予約、低負荷モード、選択の文字列の往復、`maybe_start_final_ai` と
  `select_final_ai_models` が同じ結果を返すこと、各経路で解決に渡す高さがタイル分割前の入力キャンバスの高さと一致すること (PDF は ±10% の範囲で描き直さない場合を含み、
  厳密な原寸との一致は求めない)。
- 取得のテスト (既存の `addon.rs` のテストと同じ形): index の検証 (個数・名前の集合が対応表と一致・名前と種類の組の誤り・LICENSE の欠落・
  空でない `parts`・予約名・license の文字列・bytes の上限)、
  大きさ違い・sha256 違い・取り消しと再開・削除予約と起動時の削除・削除予約の後の走査。実際のモデルはテストに入れない
  (0.42 GB・ライセンス)。小さな偽のファイルと対応表の差し替えで行う。
- 作成の道具のテスト (§3.1): 正しいアーカイブ・大きさ違い・sha256 違い・中身の不足と余分・パスの区切りや `..`・リンク・
  2 つの LICENSE の sha256 違い。出力の index の bytes / sha256 が資産の実体と一致すること。
- 推論の分岐: fp16 の入出力の変換 (f32 → f16 → f32 の往復・倍率の検出) の単体テスト。
- 失効: 導入・削除予約の前後で final AI の鍵 (`color_ai_hash`)・保持の LRU の鍵・実体化の指紋・リモートの世代が変わり、
  別の viewer context に残った古い結果が新しい要求に使われないこと (状態遷移のテスト。sibling context の不変も確かめる)。
- TensorRT: `--tensorrt-build` と worker の `LoadModel` が MangaJaNai を拒否し、既存 5 種の対象が変わらないこと。
- snapshot: 受付の時点の導入状態が、指紋・解決・ロード・リモートの結果の照合で共有されること (途中で導入・削除予約が起きても
  指紋と実処理が食い違わない)。確認中は実行せず注記も出さず、走査の完了で鍵が変わって計算し直されること。削除予約の後の
  再追加が置き換えの配置を走らせないこと。起動時に削除予約の印があればパックを消してから未導入を公開すること。
- 未導入時の実体化 (本・外部ツール向け) が成功扱いにならないこと。
- 未導入の注記・リモートの `selectable = false` と保存の受付の規則 (保持は可・新規の変更は拒否)・選択の受付の共通化 (ラジオ・
  picker・直接キー・ゲームパッドで同意画面が出る)・U / Shift+U / Alt+U で現在値が未導入のときの移動、の handler-level のテスト。
- UI スナップショット: 同意画面と環境設定の一覧 (日本語・ライセンス・入手元・保存先が欠けず重ならない。1093×614 でも
  ボタンが見える)。
- 公開文書: マニュアル・製品ページ・privacy の通信とデータの記述・ライセンス一覧の更新、`check_site_cards.py`・
  `check_ui_glyphs.py`。
- 利用者の実機確認: 導入、2 倍・4 倍の表示 (公開前は、深度の `scripts/install-local-depth-addon.ps1` と同じ形の道具で、作成の道具の出力を
  試験用の data_dir に配置して確かめる。`MIV_*_MODEL_BASE_URL` の差し替えは `debug_assertions` のときだけ効き (`addon.rs:562`)、
  `dev-runtime` は release を継ぐので使えない)、高さの違うページ、カラーのページ、削除、
  未導入の注記、リモートの一覧。

---

## 10. 独立レビューの記録

### R1 (2026-11-28、対象 `263a7ac5c`、Codex gpt-6.1-sol / xhigh / read-only、MCP 無効) — 判定 REVISE

設計担当 (ClaudeCode) が各指摘の根拠のコードと一次情報を確かめた (下の「確認」)。対応は R2 (本書の現在の版)。

| # | 重さ | 指摘 (要約) | 確認 | 対応 |
| --- | --- | --- | --- | --- |
| 1 | P1 | 論理名は `upscale_model_kind()` で「要求なし」に畳まれる。通常表示の `maybe_start_final_ai` は `select_final_ai_models` を通らず自前で選ぶ | 正しい (`adjustment.rs:674`、`app.rs:94456` 以降が `effective_upscale_request` / `auto_upscale_model` を自前で組む) | §5.1 を改訂。選択の型と具体モデルを分け、両系統を解決関数へ寄せ、入口を列挙。14 種を `upscale_models()` に足さない |
| 2 | P1 | `apply_ai_feature_mode_change` は現在の context だけを消す。導入・削除ではハッシュも変わらないので別窓に古い結果が残る | 正しい (`app.rs:87342` は App の live cache だけ。`hash_adjust_color_ai_params` は保存値とモードだけ) | §5.6 を改訂。導入状態 (解決の種別) を鍵に入れ、context ごとの失効を作らない |
| 3 | P1 | 本・外部ツール向けの実体化の指紋に導入状態が入らない。未導入を「選択なし」に畳むと runner が成功する | 指摘の経路を確認 (`books.rs:566` は `select_final_ai_models` を使う)。指紋の中身は Codex の参照による | §5.6 で指紋に解決の種別を入れ、未導入は既存の失敗の契約を保つ |
| 4 | P1 | 「別モデルを読むと前を drop」では、タイルの間に退去が起き実行中の画像が `ModelNotFound` になる。`bench_ai` も壊れる | 正しい (`with_session` はタイルごと。既存は自動退去なし、`runtime.rs:775`・`:1022`) | §5.4 を改訂。退去規則を作らない (既存と同じ)。VRAM は評価で測る |
| 5 | P1 | 導入・削除と推論の順序が未定義。`unload_model` は mutex を待つので UI から呼べない。深度アドオンの取得中は非モーダル | 正しい (`ui_dialogs/depth_addon.rs:105` の `modal_open` は Running を含まない) | §5.6 で削除を次回起動時に行う形に変更 (順序の設計を消す)。§5.2 の「モーダル」を訂正 |
| 6 | P2 | PDF は原寸で描き直したものが AI に入り、保持済みは `edit_size` で判定する。サイズ上限は事前縮小ではなく処理対象外 | Codex の参照による (`app.rs:85739` 等)。R1 の「表示の解像度で描いた高さ」は誤り | §5.1 の高さの定義を経路ごとに書き直し、テストで固定 |
| 7 | P2 | 現在値が未導入だと U キー・ゲームパッドの循環が動かない。picker の直接選択は選択 handler を通らない | Codex の参照による | §5.7 に選択の受付の共通化と、未導入が現在値のときの循環の規則を追加 (ほかの値の既存挙動は変えない) |
| 8 | P2 | `selectable=false` は Web UI だけ。サーバは検査しない。全面拒否すると保存済みの値を持ったまま明るさを変える操作も拒否する | Codex の参照による | §5.7 に「保持は可、新規の変更は拒否」の受付規則 |
| 9 | P2 | 走査の保証を実装担当に任せるべきでない。`Valid` は 1 モデルだけ返す。展開の制約が無い | 正しい (`addon.rs:677`) | §5.2 に全ハッシュの保証 (弱めるなら設計判断として記録)、14 行の対応表、展開の制約を追加 |
| 10 | P2 | `--tensorrt-build` と worker の `LoadModel` は対象表を使わない | Codex の参照による | §5.5 に明示の拒否とテスト |
| 11 | P2 | 追加制限の禁止は 2(a)(5)(B) (2(a)(5)(C) は無い)。V1 のタグの LICENSE は BY-NC-SA 4.0 で、2024-06-12 に BY-NC 4.0 へ変更 | **正しい**。タグの LICENSE の 1 行目と変更の commit を確認し、GitHub API で ONNX の添付日 (2026-10-30 / 11-01) も確認 | §1.1・§2.1・§2.3・§2.5 を訂正。目的を確かめないことは製品の方針として書く。問い合わせの 1 問目に追加。§7 Q1-4 |
| 12 | P3 | 問い合わせ文の「白黒のページだけ」が §6.4 と矛盾。TensorRT が初版の内容のように読める | 正しい | §2.6 の文を修正 |

Codex が正しいと確認した点: 現行の推論が f32・RGB 3ch・タイルの大きさ・ゼロ詰め・倍率のモデル別キャッシュ・1ch 出力の問題、
TensorRT の対象 5 種とモデル別のエンジンの置き場所、初版を DirectML にする方針、(a2) が成り立つこと (大きさと sha256 は作者の CLI の
固定値と公開リリースの情報に一致。ただし将来の入手可能性は保証しない)、保存値の互換、操作のスクリプト・設定の転送・MCP に影響が
無いこと、privacy と製品ページを両方見直す計画、出力や本体へ非営利が自動で及ぶと断定しない整理。

### R2 (2026-11-28、対象 `97fcca02a`、同じ Codex セッションの継続) — 判定 REVISE

R1 の #1・#4・#8〜#12 は解消と判定された。final AI 系の主要な鍵 (`final_ai_cache/pending/failed`・最終合成・保持の LRU・PDF retained の
`FinalAi` の適合判定) には共通のハッシュが届くこと、サムネイルは AI 拡大をしないので対象外であること、リモートの「保持は可・新規の
変更は拒否」は既存の書き込み経路で実装できること、共通ハッシュの変更だけなら detached の凍結対象とは言えないこと (detached の述語・
bundle・viewport を変える場合は両者の構造レビューと記録が要る) が確認された。

| # | 重さ | 指摘 (要約) | 確認 | 対応 (R3、本書の現在の版) |
| --- | --- | --- | --- | --- |
| 1 | P1 | 非モーダルの導入では処理の途中で状態が変わる。実体化は先に指紋を作り後でモデルを選ぶので、各地点で最新を読むと食い違う | 指摘の構造は §5.6 の記述と矛盾しない (指紋と解決が別の時点) | §5.6 に「受付の時点の snapshot を指紋・解決・ロード・リモートの照合で共有する」を追加 |
| 2 | P1 | 起動時の走査の未完了の状態と、削除の owner が未定義。`bench_ai` や TensorRT の子プロセスが App の走査を迂回し得る | 正しい (既存は初期状態が未導入で、走査は要求時) | §5.6 に 4 つの状態 (確認中を含む)、確認中は実行しない、起動時は削除予約の印だけを見る、削除の owner は GUI の App のアドオン worker だけ、headless と子プロセスの契約を追加 |
| 3 | P2 | 削除予約の後の再追加で通常の配置を走らせると、置き場所の削除と旧要求のロードが競合する | 正しい (`addon.rs:1278` 付近は置き場所を消してから rename) | §5.6 に「再追加は予約の解除と再走査だけ」 |
| 4 | P2 | 旧経路の `(idx, bg)` の 3 つの map には共通のハッシュが届かない | Codex の参照による (本番の producer は今は使われていない、との調査) | §5.6 に「MangaJaNai は旧経路へ流さない」境界と、到達性の確認を実装担当へ |
| 5 | P2 | リモートの世代は `RemoteAiResultIdentity` に入らず、完了時の照合で導入状態の変化を検出できない | Codex の参照による | §5.6 に snapshot を native の鍵と `RemoteAiResultIdentity` の両方へ入れ、違えば `Superseded` |
| 6 | P2 | PDF の native 再描画は ±10% を許容する。「テンソルの高さ」は固定タイルの高さ | **正しい** (`upscale.rs` の `(0.9..=1.1)`) | §5.1 の高さを「タイル分割前の入力キャンバスの高さ」に改め、±10% を含めて定義。厳密な再描画は必須にしない |
| 7 | P2 | 退去なしは成立するが、14 種をすべて使った後のプロセス全体の VRAM を評価に入れる | 妥当 | §9 の計測に追加 |
| 8 | P3 | 導入を促した選択の、完了後の扱いが曖昧 | 妥当 | §5.7 に「もう一度選んでもらう、保留の状態は作らない」 |

### R3 (2026-11-28、対象 `d61e32ee7`、同じ Codex セッションの継続) — 判定 REVISE

R2 の #1〜#8 は解消と判定された (snapshot の共有、削除の owner の限定、再追加の規則、旧経路の境界、リモートの結果の照合、PDF の
高さ、VRAM の評価、導入後の再選択)。残りの指摘:

| # | 重さ | 指摘 (要約) | 確認 | 対応 (R4、本書の現在の版) |
| --- | --- | --- | --- | --- |
| 1 | P1 | 「確認中は実行しない」を既存の「実行対象なし」に落とすと、コピー・本の実体化・リモートの 1 回で終わる操作が、AI を省いた結果で成功・終了する | 指摘の構造は妥当 (本の runner は選択なしで入力を返す、Codex の参照 `books.rs:566`) | §5.6 に「準備中」の扱いを経路ごとに追加。表示は AI 待ちと同じ、1 回で終わる操作は走査の完了後に受付を確定 |
| 2 | P3 | §9 に「テンソルの高さ」の旧表現が残る | 正しい | §9 を「タイル分割前の入力キャンバスの高さ」に統一 |

### R4 (2026-11-28、対象 `b22a90a9c`、同じ Codex セッションの継続) — 判定 ACCEPT-WITH-CHANGES

R3 の #1・#2 は解消と判定された (暫定の画像を完成した出力として渡さない、1 回で終わる操作は走査の完了後に受付を確定して snapshot を
固定する、受入条件の高さの表現の統一)。P1・P2 は無し。P3 が 1 件 (「確認中は初回の要求の直後だけ」という限定が、起動時から確認中と
する記述・環境設定からの走査と矛盾) で、文言を「起動直後・初回の要求・環境設定から始めた走査のどれでも起きる」に直した
(処理規則の追加なし)。**設計レビューはこれで完了とする** (実装の前の独立レビュー。実装の後は改めてコードのレビューを受ける)。


### R5 (2026-11-28、対象 `00a1cdb5e`、同じ Codex セッションの継続) — 判定 ACCEPT-WITH-CHANGES

利用者の決定 (§3.0) を受けた改訂のレビュー。P1 は無し、R1〜R4 で受け入れた設計を崩す変更も無いと判定された。確認された点:
継承 (3(b)) は翻案物を共有するときの条件で、無変更の再配布から継承の義務を導かない整理は本文と合う。BY-NC へ継承を足す懸念を
「触れ得る」と条件付きで書き、来歴として BY-NC-SA を示すことと区別できている。Release の index を信頼の起点にすること・全ファイルの
再ハッシュ・14 モデルの対応表・既存と違う次回起動時の削除・1 つのパック・公開側だけの展開・latest にしない・公開前の手元配置の道具・
環境変数の差し替えが `debug_assertions` だけで効くこと・Store 版だけの分岐が無いこと。旧 (a2)/(b)・問い合わせを実行させる指示は残っていない。

| # | 重さ | 指摘 (要約) | 確認 | 対応 (R5 の追補) |
| --- | --- | --- | --- | --- |
| 1 | P2 | index の固定構成を個数だけでなく、名前と種類の組まで決める。`parts` があると共通処理は別の資産名から取得する | 正しい (`depth_addon.rs:68` は名前と種類の組を確かめる。`addon.rs:1231` は `parts` の資産名で取得) | §5.2 に全 17 ファイルの名前と種類の組・`parts` は空・書式と合計の検証を追加。§9 のテストに種類の誤り・LICENSE の欠落・空でない `parts` を追加 |
| 2 | P2 | 取得の大きさが元の 7z の値 (0.42 GB) のまま。新方式で取得するのは展開後のファイル | 正しい | §2.5 の大きさを index の合計から出す仕様に、§3.1・§8 を「14 個すべて (合計は F1 で確定)」に修正 |
| 3 | P3 | BY-NC-SA では非営利の定義が 1(k)、追加の制限の禁止が 2(a)(5)(C) で、BY-NC と番号が違う | 正しい (BY-NC-SA の定義には互換ライセンス (1(c)) とライセンスの要素 (1(g)) が加わり、番号がずれる。2(a)(5) も (B) が翻案物についての追加の申し出) | §2.1・§3.0 で両方の番号を併記 |

あわせて、3(a)(1) の表示は同梱の LICENSE と NOTICE だけで満たすと決め打ちせず、F1 でアーカイブと作者の README の著作権表示・
クレジット・謝辞を確かめて NOTICE に写す、を §3.1 に追加した (Codex の確認事項による)。

### R6 (2026-11-28、対象 `a6f2fc87c`、同じ Codex セッションの継続) — 判定 ACCEPT

R5 の #1〜#3 と、表示の保持の確認 (§3.1) は解消・適切と判定された。指摘は無し。受け入れ済みの snapshot・準備中・削除の owner・
再追加・旧経路の境界・リモートの結果の照合の規則は崩れていない。**R5 の設計レビューはこれで完了とする。**
