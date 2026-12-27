# mIV Sound 説明書の再生成

日本語スナップショットだけを使用する、ネットワーク不要の変換器。
生成 HTML は編集せず、`scripts/gen-effetune-docs.py` またはこのフォルダーの
訂正ルールを変更する。

仕様の正本は [派生版計画 §10](../effetune-fork-plan.md#10-マニュアル製品ページ公開文書)。
名称・クレジットは §2、保存と初回コピーは §4〜5、ポータブルの有効化は F4、統合文書と Counter 復帰は §19。
原文 EffeTune / EffeTune Mixwright（Frieve、MIT）の名前は転載注記・license に残す。

現行版は **0.24.0-miv.3**（上流説明書 **v0.24.0**）。既定 snapshot は
`third_party/effetune-docs/87c8771a/`、公開出力は143 HTML＋4画像。
更新記録は派生版計画 §23 を参照。

2026-10-10 の v0.13.0 実装レビュー訂正（履歴）:

- `resonator.json`: Adaptive Prediction は同梱 VST の native 処理を使うため、
  独立版の WebAssembly 音声設定を有効にする条件を除去する。
- `analyzer.json`: Rhythm Analyzer の曲変更による自動再解析は独立版プレーヤーの
  説明と区別し、同梱版では Reset 操作を案内する。
- `test_bundled_prediction_and_rhythm_exclude_standalone_requirements` は生成結果を検査し、
  新版の更新時にも独立版の操作条件が再流入しないことを確認する。

```powershell
python scripts/gen-effetune-docs.py
python scripts/test_gen_effetune_docs.py
python scripts/gen-effetune-docs.py --check
python scripts/check_site_cards.py
# htdocs をコミットした後、公開担当が実行する
python scripts/gen-sitemap-xml.py
python scripts/gen-sitemap-xml.py --check
```

版の正本は `config/miv-sound.rs`。`VERSION` に `v` を付けた版を `SOURCE.md` との照合に使い、`--version` より優先する。目次を含む公開ページには版を表示しない (§1.905)。
公開 URL は版番号なしの `manual/sound/` に固定する。版だけの更新では目次を含む生成物・URL・転送規則は変わらない。
`DOCS_VERSION` は元の上流説明書の版。`SOURCE.md` の `mIV Sound` と `Docs version` の両方を照合し、
同じ snapshot の無審査の付け替えを拒否する。本文・title・description の「EffeTune」は訂正後に「mIV Sound」へ置換する。
上流サービスの案内は訂正で「上流の Web アプリ」などにしてから置換し、URL・拡張子・上流のクレジットを保つ。

上流版を更新するときは、新しい commit の日本語原文・LICENSE・画像を別の snapshot として保存し、
`SOURCE.md` に Mixwright release と submodule commit、派生版・説明書の版を記録する。
`DEFAULT_SOURCE` と採否台帳を切り替え、変更ページの新機能・既存アンカーを確認してから再生成する。
旧 snapshot は過去版のテストと由来の記録に使うため、そのまま残す。
ページが増減したら sitemap も再生成・検査し、コミット後の日付確定は公開担当へ引き継ぐ。

## 出力とリンク

- `htdocs/mimageviewer/manual/sound/index.html`: 同梱版の目次そのもの。
  canonical は自分自身で、noindex・meta refresh は付けずサイトマップに掲載する。
- `<category>.html`: カテゴリの導入・共通操作・プラグイン一覧。
- `<category>-<heading-id>.html`: 一覧で指定された各プラグインの説明。
- バス機能、Visualizer、README から選別した基本操作は単一ページ。
  目次、ライセンス、`images/` の画像も同じ固定パスに生成する。

カテゴリの `プラグイン一覧` のリンクと実際の h2 を照合する。一覧以降の h2 が
未掲載、一致しない、重複している場合は失敗する。導入の h2 は一覧までに置く。
前後ナビゲーションと目次・サイドバーの順序は一覧の順序を使う（本文順ではない）。
各見出しの ID はカテゴリ全体で割り当ててから分割する。同名の小見出しに付く
`-1` なども維持する。旧 `plugins/eq.md#15band-geq` や `#15band-geq` は
`eq-15band-geq.html`、小見出しへのリンクは所有する個別ページと元のフラグメントに
変換する。カテゴリ導入へのリンクはカテゴリページに残す。
非掲載 Markdown へのリンクは従来どおりテキストにする。外部リンクは維持し、
`/dsp/...` などは上流サイトを指す。

上流更新時は、前回公開した全生成ページのフラグメントと対応する節も比較する。
同名見出しの追加で既存節の ID がずれた場合は、`scope_heading_id` で対象を限定した完全一致の訂正で
新しい節に別 ID を与え、既存節の公開 ID を保つ。Note Spectrogram の新しい「制限事項」は
`note-spectrogram-limitations`、Rhythm Analyzer の既存節は `制限事項` とする。

`--check` は `manual/sound/` 直下（images/ を含む）の欠落・古い内容・余分なファイルと転送規則を検査する。
`manual/sound/v*/` は現行版を含め空でも拒否し、旧 `manual/effetune/` の残存も拒否する。
通常生成はこれらの残存を警告して続行するが削除はしない。移行時に明示的に公開ツリーから除く。
旧 EffeTune の入口・全版と Sound の全版は `.htaccess` の生成ブロックで同名の固定 URL へ1回の301で転送する。
現行生成物一覧に無い名前は目次へ送り、固定 URL の消えたページも同様に扱う。
`manual/sound/` 自体は DirectoryIndex に任せる。ファイル存在検査は使わず、一覧はページ・画像の増減時だけ変わる。
版ディレクトリ以外の予期しないファイルがある場合、通常生成も勝手に削除せず失敗する。
生成 HTML には `.gitattributes` の `sound/**/*.html` の LF 指定が適用される。案内ページ `manual/effetune.html` は外部リンクと検索のため維持する。

## 訂正ルールと分割

各 JSON のファイル名は上流ページの stem に対応する（`eq.json` など）。
`selection.json` はページ採否の完全な台帳。未知のページが増減したら生成を止める。
`sections` があるページは、Markdown の見出し名を完全一致で選別してから変換する。
各節には下位の見出しも含め、同じか上位の見出しの直前で止める。採用名が欠落・重複、
または親子の採用範囲が重複していたら失敗する。`title` が選別後のページタイトルになる。
README の Web アプリ用 HTML は変換対象に入らない。

訂正はカテゴリ全体の HTML に適用してから分割する。このため既存の
`heading_id`、`scope_heading_id`、段落・インラインの完全一致アンカーは移行不要。
各アンカーは一意でなければ失敗する。更新で見出しや本文が変わった場合に、
訂正を黙って省略しない。訂正で削除された小見出しをリンクが参照しても失敗する。

`replace_metadata` は front matter の `title` または `description` を完全一致で訂正する。
本文だけを除外して検索用の説明に独立版の機能を残さないための規則で、欠落・不一致・同じ訂正の重複は失敗する。
上流が追加した空の `<a id="..."></a>` も変換できるが、リンク・属性付きHTMLの許可範囲は広げない。
SoundFont Note Player の旧アンカーは、重複しないよう h2 へ移し、旧 `others-sfz-note-player.html` を維持する。

2026-10-01 の分割で追加・変更したルール:

- `control.json`: 原文には一覧がないため、`section` 見出しの直前に明示的な
  一覧を挿入する `insert_before_heading` ルールを追加した。
  見出しが変わればアンカー検証で止まり、未掲載のプラグインが増えても照合で止まる。
- `basics.json`、`spatial.json`: カテゴリ先頭のステレオ制約注記に
  `repeat_on_plugins: true` を追加した。注記はカテゴリにも残し、各個別ページの
  タイトル直後にも配置する。この指定はカテゴリ h1 の `insert_note` に限定する。
  ほかの訂正ルールとスコープは変更していない。

個別ページには共通操作を読めるカテゴリへのリンクも置く。
公開するページ構成や訂正内容が変わったら、テストとサイトマップを再生成・検証する。
サイトマップも再生成して検証する。コミット後の日付確定は設計担当が再生成する。

## README の節採否 (2026-10-03)

`README.html` を「基本操作」として生成し、目次・サイドバーと mIV の EffeTune ページから案内する。
以下の8節は同梱 VST でも使う操作なので採用する。`README.json` の完全一致アンカーで
プラットフォーム固有の説明だけ訂正・除外する。上流スナップショットは変更しない。

| 採用節 | 訂正・除外した説明 |
| --- | --- |
| Visualizerで音を表示する | ヘッダーのボタンを案内。モバイル／デスクトップのメニューと、渡されない曲情報・ジャケットを除外。詳細は既存 Visualizer ページへリンク |
| エフェクトチェーンの作成 | モバイルの追加操作、コントローラーマッピングへの案内を維持。ヘルプは既定のブラウザで開く説明に訂正 |
| プリセットの使用 | Windows の Ctrl+S に限定。ファイルのドラッグ＆ドロップ読み込み、名前付き保存、バックアップ、URL共有を案内。同梱 VST で無効の `.effetune_preset` ファイル書き出しと区別 |
| 保存データのバックアップと復元 | 同梱版のバックアップ機能を説明。Web／デスクトップ／拡張版間の移行を断定する説明を除外 |
| セクション機能の使用方法 | エフェクトのグループ化、バイパス、復帰を維持 |
| ABパイプライン機能の使用 | A/B の切り替えとコピーを維持。Aのみで始まるのは初回に限定し、以後は保存済みA/Bと選択状態を復元すると訂正。非表示のブラインドテストだけ除外 |
| エフェクト選択とキーボードショートカット | EffeTune の窓固有の操作と明記。独立プレーヤーのキー操作を除外 |
| よく使われるエフェクトの組み合わせ | 同梱エフェクトで構成できる4例を維持 |

残りは次の理由で基本操作ページへ取り込まない。

| 除外した節・内容 | 理由 |
| --- | --- |
| 冒頭の紹介・ダウンロード／インストール操作、ブラウザ拡張版、コンセプト、機能 | 他製品・Web版の機能を含む概要。mIV ページが同梱版を紹介 |
| 紹介動画、リンク | 作者・公式サイト・YouTube の案内は mIV ページに掲載済み |
| セットアップガイド（音楽ファイル、ストリーミング、外部機器） | 独立アプリのプレーヤー・入出力デバイス設定。mIV は自身の再生音を処理 |
| アプリケーション設定、Music Libraryで音楽を探す、ギャップレス再生 | 独立アプリの起動設定・OpenHome・ライブラリ・再生機能。同梱版の設定画面も一部非表示 |
| オーディオファイルの処理、エフェクトチェーンの共有 | 原文には Web音声処理と独立デスクトップのファイルメニューによる書き出しの説明が含まれるため、節全体は転載しない。URL共有は同梱 VST でも実装されており、ドラッグ＆ドロップ読み込み・名前付き保存・バックアップとともに「プリセットの使用」で案内。`.effetune_preset` ファイルの書き出しは無効 |
| オーディオのリセット、周波数特性測定と補正 | 同梱版で各入口が非表示。保存済み測定を使う Room EQ の説明は既存ページに残す |
| トラブルシューティングとFAQ、技術情報（ブラウザ互換性、ブラウザサポートの詳細、推奨サンプルレート） | ブラウザ／独立アプリの要件・設定。mIV の利用条件は mIV ページで案内 |
| 利用可能なエフェクト、開発ガイド | エフェクト一覧は生成目次に全122件掲載済み。開発ガイドは利用者向け操作の対象外 |

## 同梱版更新 (2026-12-25)

- snapshot `87c8771ab952a8018d7373c8a5c8baa865ddecab` は Mixwright v0.24.0
  (`6046e6f0e1ab4bf8a4e62166a2059964b5fe04f2`) の原文。旧写しは保持する。
- Swing、Mode Swap、Speaker Virtualizer、Just Intonation、F0 Saturation、Harmonic EQ、
  Pitch Correction、Tuning Meter の8ページを追加。削除ページはなく、143 HTML＋4画像。
- Room Tuning Reverb と room-tuning.md は測定・生成画面がなく、追加候補にもないので除外。
  au.md・vst3.md・platform-comparison.md は独立版の導入・設定の説明のため除外。
  Live Audio・Distortion Correction・SoundFont Player・独立版の画面やMIDI再生の従来の除外も維持。
- Speaker Virtualizer は2.0のみ。サラウンド配置・専用角度・LFE・独立版のチャンネル設定を除外。
  Rhythm Analyzer・Swing・Visualizerの拍は音声検出へ訂正。独立版の書き出し操作も除外。
- Visualizerの3D、ふりがな、Headphone EQの複数測定と一覧のキー操作を掲載。
  初回はmIV Original（鍵盤の谷の3D）、mIV Original 2Dは以前の配置。
  既存利用者がどちらを見るかは派生版計画 §23.12。公開文には初めて開いたときの表示だけを書く。
- 原文の `{#3d-graphs}` の明示IDを変換器で扱い、新規効果の小見出しは専用IDにして
  既存ページのフラグメントを維持する。生成HTMLは直接編集しない。
- 通信先はAutoEQのまま。派生版 tools/build-ui-assets.mjs のCSPとURL制限、
  headphone_eq.js の一覧・CSVのfetchと選択保存、Speaker Virtualizerの同梱HRIR、
  Visualizerの既存の配置保存をソースで照合した。新しい通信先・保存先は見つからなかった。
  privacy日英は測定を追加するときのCSV取得だけ補足。実機の通信・表示は未確認。
- MCP一覧の生成スクリプトもRoom Tuning Reverbを除き、Speaker Virtualizerの選択肢を2.0に限定。
  su・ra・ha・lgは一覧から除外。承認済み配布物が必要なので再生成はせず、構文検査のみ行う。
- `.htaccess` の生成一覧は増えた8ページを含む。sitemapはファイル走査で列挙するため
  専用の固定一覧はない。公開用sitemapの再生成と日付確定は公開担当へ残す。

## 同梱版更新 (2026-11-26、履歴)

既定 snapshot は `0ffa5c709ed1f1c99e5c94149ccd45c15e501e9d`（EffeTune 2.19.0）。
Mixwright v0.19.0 release `855ca5a9c931cfc67055c0f4aed77f157a0f7b38` の submodule に対応する。
`config/miv-sound.rs` の派生版 `0.19.0-miv.1`・説明書 `v0.19.0` と照合し、135 HTML＋4画像を生成する。

- Headphone EQ は AutoEQ のダウンロードも含めて掲載する。初回フォーカスの一覧取得、機種選択・AutoEQリンクの
  CSV取得、検索語の端末内照合、通信先に伝わる情報、AutoEQ以外のリンク拒否、ローカルファイル読込を説明する。
  独立版のWASM設定条件は除く。追加でずれるEQの小見出しIDは `scope_heading_id` による完全一致の訂正で維持する。
- Distortion Correction は追加候補にないため、節・一覧と検索用メタ情報から除外する。
  Live Audio Receive / Send も除外する。SoundFont Player の除外と SoundFont Note Player の旧URL・保存先説明は維持する。
- 15Band PEQ の Master Gain と Preamp 読込、プリセット一覧の検索を掲載する。
  READMEの節選別と既存フラグメントを保ち、Room EQの独立測定画面からのコピー操作は同梱版のJSON取込へ訂正する。
- Visualizerのブラウザ曲情報・再生位置説明を除き、mIVの曲情報・歌詞・Counterの説明は維持する。
  独立版のプレーヤー・測定・ネットワーク出力・更新確認は案内しない。

## mIV Sound 向け訂正 (2026-11-11、履歴)

- 原文は `5ffca1b3` の日本語 snapshot（上流 v0.17.0、Mixwright release `60c7629`）。
  `config/miv-sound.rs` と `SOURCE.md` の派生版を対応づけて、`manual/sound/` に134 HTML＋4画像を生成する。
  上流原文・LICENSE・画像は変更しない。
- 転載注記に [mIV Sound のソース](https://github.com/MikageSawatari/miv-sound)を案内する。
  原作・作者・MIT のクレジットと、原文ドキュメントの参照先は維持する。
- `selection.json` の完全なページ台帳と README の見出し選別で、内蔵プレーヤー・ライブラリ・LAN・MCP・
  ブラウザ拡張・CUE・デスクトップだけの設定を除外する。コントローラーの再生操作説明も除く。
- Counter の追加・設定と Counter Gallery を掲載する。完全一致の段落を mIV の再生位置（歌詞と同じ時計）の
  説明へ訂正し、Counter と Lyrics に見出しを付ける。一時停止・シーク・速度・曲切替・ループへの追従、
  位置が無いときの0表示、クリックでリセットもシークもしないこと、番号00を説明する。
  独立プレーヤーの経過時間・DAW の project time とは区別し、一意一致の検査は維持する。
- Lyrics と Lyric Stage、Cinema Strip の歌詞を説明し、mIV の LRC・タグ・再生追従・Remote での非表示と
  行クリックでシークしない条件を明記する。mIV Original と「前回の表示 (デフォルト)」、新規 Volume 0 dB を反映する。
- IR・SFZ 参照の保存先を mIV data_dir 内へ変更。プリセットの自動共有は行わず、バックアップで受け渡す。
  上流 Web アプリへ開く共有 URL は保持し、架空の mIV Sound Web アプリとは書かない。
- 旧公開生成物は除去し、旧入口と全版の各ページを301転送する。ポータブルの保存先・機能は案内ページにまとめ、過去の更新履歴は変更しない。
- `mastering-presets.md` は同梱エフェクトによる再生音の調整として採用する。10種類のチェーンと入力レベルの
  説明を残し、独立版のオフライン出力設定・ファイル処理エリア・書き出し手順は訂正・除外する。
  README の新しい案内も、選び方と入力レベルの説明に限定する。
- Visualizer の Video / Playback Control / Seek Bar / Track Information は追加一覧から外す。
  再生操作とその外観設定、ネットワーク・AirPlayの曲情報、MIDI/WRD/MusicXML歌詞の説明を除く。
  Groove Lounge / Listening Room / MIDI Monitor は実際に選べるプリセットとして残し、利用できる表示を説明する。
  MIDI の表示項目も追加候補には残るが、mIV は音符・イベントを渡さないことを明記し、独立版のファイル再生の説明は外す。
  Drums / Key / Chord と音声解析、Lyrics / Counter は維持する。
- SFZ Note Player は SoundFont Note Player に改名し、SF2/SF3 の取込と Preset を案内する。
  登録・原本参照・バックアップ範囲の訂正は維持。上流から再取込の指示が消えたため、容量上限の旧補正は削除し、
  新しいサンプルキャッシュの説明を採用する。mIV は MIDI 音符を渡さないため、SoundFont Player の節・一覧・
  title / description と同機能への案内を除外する。DAW の別クラス Mixwright Instrument の利用は案内しない。

## 同梱版と訂正 (2026-10-28、履歴)

既定 snapshot は `c506bbab8a3dcd75bc5049ebb9b92572b526c557`。
Mixwright v0.15.0 release commit `8c9a0a561d2ee88d2eef6b06bab138bbd639b3c1` の
`external/effetune` に対応する。原文は変更せず、133 HTML + 4画像を生成した。
旧 `v0.14.0/` の公開生成物だけを除き、入口2本と `.htaccess` を更新する。
旧 snapshot・承認資料・state fixture は履歴として保持する。

- 新しい `measurement.md`、`music-player.md`、`openhome.md` は独立版のマイク測定・
  内蔵プレーヤー・ネットワーク操作であり、VSTに入口/APIがないため selection で除外。
  Room EQの既存測定JSON取込は維持する。上流の測定書出しオプションの既定値変更に合わせ、
  `eq.json` の説明を「オン」に訂正した。
- READMEの見出し変更に追従し、新しい「エフェクトの共通操作」も採用する。
  名前付き保存、A/B復元、バックアップ、共有、コントローラー案内の従来の訂正を維持。
- Counterは曲の再生位置ではなく、hostの処理サンプル累積値を表示する。
  seek先時刻や速度には対応せず、先読み・無音flush・EOSも含まれ、曲変更時に必ず0にはならない。
  番号は00、外部入力用クリックresetも使えない。これを `visualizer.json` で訂正。
- Lyricsに加えてVideoもAdd候補にない（`visualizer-editor.js:575`）。取込済みitemの編集は残る。
  mIVは映像を送らず、Videoは設定に応じて代表画像へfallbackすることを案内。
  Lyric Stageは除き、Cinema Stripの音声グラフと新Counter Galleryを維持。
- HDR設定は `vst-bootstrap.js:36` でVSTにも公開されるため採用し、独立版のClean Feed言及を除く。
  実機HDR出力の確認済みを意味しない。Color Adjust / Color Map、Mid / Treble / Beat / Width、
  数字フォントと編集操作は残す。新フォントは同梱の自作MITデータで、外部配信を使わない。
- SFZの原文が書き直されたため、ファイル/フォルダー登録、元ファイル直接read、
  `sfz-references.json`、参照だけの削除、バックアップ範囲を新アンカーへ移した。
  Classic / Eventの説明を残すが、DAWの動的遅延補償をmIVの実機受入結果とは扱わない。
- analyzer末尾のカテゴリ共通例、basics/eq/saturationの一覧後に移った共通スペクトラム説明は、
  `move_section_before_heading` で一覧前へ移す。本文・小見出し・既存IDを保ち、個別pluginへ誤分割しない。
  旧来の「一覧以降の全h2は掲載plugin」という検査は緩めない。
- controller、analyzer、IR、WASM前提などの完全一致アンカーを新原文に追従した。
  生成回帰は版の付替拒否、共通節の移動、Counter/Video/HDR/SFZ、新3ページの非掲載も検査する。

## 同梱版と訂正 (2026-10-18、履歴)

既定 snapshot は `01c96f00f8e93595aefab96de4bc4d210e61c53b`。
Mixwright v0.14.0 release commit `e4147644305f0d373e362fc1485b4cb9889e5b63` の
`external/effetune` submodule に対応する。旧snapshotと上流原文は変更しない。
公開出力は133 HTML + 4画像、エフェクト113件。再生成コマンドは冒頭のとおり。
生成後は `manual/effetune/v0.13.0/` を公開ツリーから除き、入口・mIVマニュアルのリンク・
`.htaccess` の転送先・sitemapを一緒に更新する。サイトマップの日付確定はコミット後に再生成する。

- `README.json`: 初回案内を同梱VSTの設定メニューから開く説明を追加。
  `effetune.html:181` は英語の Take the tour、`js/ui/state-manager.js:126–127` は
  `tour.menu` を適用し、`js/locales/ja.json5:2` の表示名は「画面の案内を見る」。
  独立版のヘルプメニューや内蔵プレーヤーを案内せず、案内中のDAWはmIVを指すと補う。
  READMEの節選別は維持し、新しいMCP節・LANリモート操作を採用しない。
  `vst-bootstrap.js` の electronAPI に remoteV1 はない。
- `visualizer.json`: Lyricsを追加できる説明と埋込歌詞／LRCの自動取得説明を除く。
  `visualizer-editor.js:575` はLyricsを追加メニューから除外するが、既存・取り込んだ
  Lyricsアイテムの編集は残る。mIVは歌詞を送らず、ライブの歌詞表示はできないと明記する。
  同梱presetにLyric Stageはない。Cinema StripにはLyricsアイテムが一つ残るため、
  プリセット全体を除外せず、波形とスペクトログラムを案内する。
  Edge Fadeの処理説明、Analog Meter Custom、新しいレイアウトは採用し、
  Edge FadeのClean Feedへの言及だけ除く。拡大・サイズ変更のMac用修飾キーも訂正する。
- `others.json`: SFZ Libraryのファイル／フォルダ選択、参照先登録、登録だけの削除を案内。
  native-serviceの `selectFolder` / `selectFiles` と `vst-bootstrap.js:255` のoptions転送を照合。
  Web版のサンプルコピー・端末内ライブラリ削除・再取り込みの説明は残さない。
  ARIAバンク、生成波形、Sample Shift、発音表示は同梱コードにあるため維持する。
  保存先の静的確認はClaudeCodeの2026-10-18記録、過去の実行観測はv0.13.0であり、
  v0.14.0で実行した証拠としては扱わない。
- `eq.json`: 独立レビューの P3 対応。新しい「モバイルでは…1バンドだけ表示」の段落を除く。
  `vst-bootstrap.js:399` が `window.electronAPI` を定義し、`layout-mode-manager.js:59` は
  常にデスクトップ表示を選ぶので、同梱版ではモバイルの単一バンド編集に切り替わらない。
- `reverb.json`: IRライブラリの「すべて選択」「全選択解除」を残し、従来どおり
  保存先をmIV同梱版の説明に訂正する。
- Note SpectrogramのInstrument (3)/(9)、Highlight等は同梱コードと照合して採用。
  独立版の表示・省電力・曲変更による自動解析の既存訂正は維持する。
  selectionと各reasonの参照は新版で再確認し、古い版を根拠にした記述を更新した。
- 回帰は旧v0.12.0/v0.13.0 snapshotの新版への付け替え拒否、生成物全137ファイル、
  旧版URLの転送、独立版MCP／LAN／歌詞取得の説明が流入しないことを検査する。

以降は各更新時点の記録。

## 同梱版更新 (2026-10-04)

既定 snapshot は `03bffda3` (Mixwright v0.12.0)。日本語 Markdown の追加・削除は無し。
公開出力は131 HTML + 4画像。エフェクトは111件で、Analog Meter、Rhythm Analyzer、
Tonal Balance EQ の3ページと、設定入口が表示されたコントローラーマッピングの1ページを追加。
旧版の生成フォルダーは公開前のため削除し、入口・基本操作リンクを更新する。

- `analyzer.json`: ステレオ制約、独立版の省電力説明、ファイル処理の説明を訂正。
- `eq.json`: Tonal Balance EQ の独立版の無音時省電力による測定再開説明を除外。
  同梱 VST の `startPowerPolicyController()` はそのポリシーを無効化する（Codex P3 対応）。
  Reset による測定のやり直しは維持する。
- `controller-mapping.json`: EffeTune の窓固有の割り当てと明記。mIVのプレーヤー操作には
  接続されないことを説明し、対応するエフェクト・A/B・プリセット操作を残す。
- `visualizer.json`: 50レイアウト、新しいグラフ、編集・複製・共有リンク・読み込みを維持。
  独立版のClean Feed／設定とMac用キー説明だけ訂正。節全体の削除は行わない。
- 版は出力pathとprovenanceに保持し、利用者ページの転載注記には表示しない。
- サイトマップは本作業で再生成して検査する。コミット後の日付確定はrelease leadが再生成する。

## 同梱版更新 (2026-10-09)

既定 snapshot は `6791afdfc6f4e6c913b9f48c8189a44e29a09bde`。
Mixwright v0.13.0 release commit `230e5ad8ae8f6e866bc923419fbc198ee559c856` の
`external/effetune` submodule と一致する。27原文ファイル（LICENSEを含む）と4画像を
上流の正確なcommitから取得し、旧snapshotは変更しない。
公開出力は133 HTML + 4画像、エフェクト113件。旧v0.12.0の版別HTMLは保持する。

- SFZ Note Player / Adaptive Prediction、Guitarと新Visualizerレイアウト・編集操作を収録。
- `others.json` はnativeの音源フォルダ選択を案内し、Web/Electron固有の保存・取り込み説明を訂正。
  native保存先とRemoveの削除範囲は公開前の実使用検証に残し、ブラウザ方式から推測しない。
- `visualizer.json` / `README.json` はNow Playingの文字・画像、欠落時、Local/Remoteの保持・clear、
  起動時Visualizerを説明する。独立版LANリモート操作は案内に加えない。
- 生成器は空欄への段落置換を段落の削除として扱う。converterの全出力検査で空要素を拒否する。
