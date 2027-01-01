================================================================
 mImageViewer (エムイメージビューワー) Version 6.11.0
================================================================

Windows 向け 高速サムネイル画像ビューワー

  Copyright (C) 2025-2026 Mikage Sawatari
  Web: https://mikage.to/mimageviewer/
  連絡先: mikage@sawatari.info


----------------------------------------------------------------
 1. ソフトの概要
----------------------------------------------------------------

mImageViewer は Windows 11 向けの高速画像ビューワーです。
GPU アクセラレーションによるサムネイルグリッド表示を特徴とし、
大量の画像ファイルをフォルダ単位でブラウズできます。

主な機能:

  - GPU 描画によるサムネイルグリッド表示
  - サムネイルキャッシュ（2 回目以降は瞬時表示）
  - フルスクリーン表示（前後画像の先読み、見開き対応）
  - 外出先からのリモート閲覧（自宅 PC のライブラリを手元の
    スマートフォン / タブレット / ノート PC のブラウザで開く。
    既定はオフ。接続には Tailscale と PIN の両方が必要）
  - タッチ操作（タブレット PC / タッチ対応ディスプレイ）
  - 音楽再生（波形・スペクトラム表示、VST3 対応）
  - テキスト注釈・図形注釈（漫画のセリフ入力にも対応）
  - 隠蔽加工（モザイク / 白塗り / 黒塗り / ぼかし）
  - 切り取り・表示トリム（非破壊）
  - 補正レイヤー（画像の一部だけを補正）
  - 360 度パノラマ表示
  - 本棚（複数フォルダの画像を 1 冊にまとめて読む）
  - スマートフォルダ（条件を保存して自動で集める）
  - 画像分析モード（カラーピッカー、ヒストグラム等）
  - AI アップスケール（Real-ESRGAN / Real-CUGAN / NMKD-Siax）
    高速汎用と漫画用は内蔵。高画質の拡大・ノイズ除去モデルは初回に取得します。
    手元に同じモデルがそろっている場合は取得せずに使えます。
  - AI JPEG ノイズ除去
  - AI 画像修復（消しゴムツール、MI-GAN）
  - 画像補正（明るさ / コントラスト / 色調、4 プリセット）
  - ポストフィルタ 38 種類（CRT / 機種別減色 / フィルム等）
  - AI 生成画像のメタデータ表示（埋め込まれたプロンプト等）
  - 独自タグ機能（アプリ内カタログに非破壊保存、画像/動画/ZIP/PDF/フォルダ対応）
  - グローバル全文検索（お気に入り全体のメタデータを横断検索）
  - 自動インデックス管理（ファイルの追加・削除を自動追従）
  - EXIF 表示（日本語タグ名対応）
  - 非破壊回転
  - ZIP 内画像のブラウズ（展開不要）
  - RAR / CBR / 7z / LZH の ZIP 変換閲覧（RAR / CBR はパスワード付きにも対応）
  - PDF 表示（PDF 表示エンジン内蔵、パスワード付き対応）
  - DRM のない EPUB を PDF に変換して閲覧（音声・動画は含まれません）
  - RAW 表示・現像・AVIF 表示（内蔵）/ HEIC / JPEG XL 表示（Windows の表示機能）
  - Susie 画像プラグイン（.spi、32bit）対応
  - 動画インライン再生（MP4 / MKV / MOV / AVI / WMV / MPG / HEVC / AV1 等、
    GPU ハードウェアデコード対応、シーク / 倍速再生 / タイル モード /
    ブックマーク / チャプター / ラウドネス ノーマライズ）
  - VST3 プラグイン処理（動画音声をリアルタイムにメーター / EQ 等へ通す）
  - AI 動画アップスケール（オフライン処理、長尺対応の再開機能付き）
  - NVIDIA GPU 向け TensorRT 高速化（DirectML 比 1.4〜4.5 倍）
  - レーティング（★1〜5、フォルダ単位のコンテナ★、フィルタ）
  - お気に入りフォルダ、カスタマイズ可能ツールバー
  - UI テーマ（システム / ライト / ダーク）
  - タスクトレイ常駐（バックグラウンドで索引を最新に維持）
  - スライドショー、メタデータキーワード検索


----------------------------------------------------------------
 2. 取り扱い種別
----------------------------------------------------------------

フリーソフトウェア（MIT ライセンス）です。
個人・商用を問わず無償でご利用いただけます。


----------------------------------------------------------------
 3. 動作環境
----------------------------------------------------------------

  OS        : Windows 11
              （64bit 版のみ）
  CPU       : x86-64（Intel / AMD）
              音響調整 (mIV Sound) には AVX2 と FMA の両方に対応した CPU が必要です。
  メモリ    : 4 GB 以上（8 GB 以上推奨）
  GPU       : DirectX 12 対応 GPU
              （最新のグラフィックドライバを推奨）
  ストレージ: インストール時 約 470 MB
              初回起動時に %APPDATA% へ関連ファイルを展開するため、
              追加で約 500 MB の空き容量が必要です。
              キャッシュや利用中の保存データには別途空き容量が必要です。

追加ソフト: EPUB の変換と音響調整 (mIV Sound) の画面表示には
          Microsoft Edge WebView2 Runtime が必要です。
          Windows 11 には標準で含まれています。

AI アップスケール / JPEG ノイズ除去 / 消しゴム (画像修復) 等の
AI 機能は mIV に同梱した DirectML（Microsoft 公式）を利用します。
DirectML の追加インストールは不要です。

RAW の表示・現像と AVIF の表示は追加インストール不要です。
HEIC / JPEG XL を表示するには Windows Imaging
Component（WIC）が必要ですが、Windows 11 には標準で
含まれています。追加が必要な場合は Microsoft Store から次を入れます:
  - HEIC / HEIF: HEIF 画像表示オプション
    HEIC は、HEVC に対応していない PC では HEVC ビデオ拡張機能も必要です。
    HEVC ビデオ拡張機能は有料の場合があります。
  - JPEG XL: JPEG XL 画像表示オプション


----------------------------------------------------------------
 4. インストール方法
----------------------------------------------------------------

  1. 同梱の mImageViewer_setup.exe をダブルクリックします。
  2. 画面の指示に従ってインストールを進めます。
     （管理者権限が必要です。UAC のダイアログが表示されます）
  3. 既定のインストール先は次のとおりです:
       C:\Program Files\mImageViewer\
  4. インストールが完了すると、スタートメニューに
     「mImageViewer」が追加されます。

設定ファイル・サムネイルキャッシュ・AI モデル等は
初回起動時に次のフォルダへ作成されます:

    %APPDATA%\mimageviewer\

インストーラ版は、mImageViewer を使っている AI アプリ
(Claude・ChatGPT など) を起動したまま更新できます。
更新中は mImageViewer が終了するため、更新が終わってから起動してください。

単体 exe 版を手動で置き換える場合は、mImageViewer と、
mImageViewer を使っている AI アプリ (Claude・ChatGPT など) を
終了してから置き換えてください。


----------------------------------------------------------------
 5. アンインストール方法
----------------------------------------------------------------

ブラウザ連携を登録した場合は、アンインストールの前に、環境設定の
「起動と連携 → ブラウザ連携」で「連携を解除」を選んでください。
別の管理者アカウントでアンインストールすると、使っていたアカウントの
登録が残ります。解除とアンインストールではブラウザ拡張を削除しません。
保存した画像も残りますが、保存先を %APPDATA%\mimageviewer\ の中へ
変更して下記のデータ削除を選んだ場合は、その画像も削除対象です。
単体 exe 版を削除する場合も、先に連携を解除してください。
拡張の入手状況と手順:
https://mikage.to/mimageviewer/manual/browser-integration.html#install-extension

Windows の「設定」→「アプリ」→「インストールされているアプリ」
から「mImageViewer」を選択し、「アンインストール」をクリック
してください。

アンインストール時に「mImageViewer に保存したデータをすべて削除しますか？」
と尋ねられます。

  - 「はい」を選ぶと、%APPDATA%\mimageviewer\ の中身がすべて消えます。
    設定・キャッシュ・タグ・レーティング・コレクション・しおり・画像の
    編集内容・自分で入れたフォントなどが含まれます。元に戻せません。
  - 「いいえ」を選ぶと、保存したデータは残ります。
    再インストール時に引き継がれます。

どちらを選んでも、アンインストールを実行したアカウントの mIV の
ブラウザ連携の登録と %APPDATA%\mimageviewer\browser-host\ 内の
mIV が置いた連携用ファイルを削除します。
「いいえ」を選んだ場合、自分で置いたファイルと、それが入ったフォルダは
残ります。使用中などで削除できないファイルや、別のアカウントの登録は
残る場合があります。

次のフォルダは、どちらを選んでも残ります。不要になった場合は、
mImageViewer と関連するアプリを終了してから手動で削除できます。

  - %APPDATA%\effetune\ または %APPDATA%\Frieve\EffeTunePlugin\
    初回の引き継ぎ元となる、従来のプリセット・設定です。
    引き継ぎではコピーし、元のデータは残します。mIV Sound の日常の
    保存先には使いません。他の EffeTune 製品でも使わなくなったことを
    確認してから削除してください。
  - %APPDATA%\mimageviewer-vst3-host.exe\
    初回の引き継ぎ元となる、従来の IR・測定データ、Visualizer の
    レイアウト・背景画像です。追加したユーザー VST が使う場合もあります。
  - %APPDATA%\mimageviewer-remote\
    リモート閲覧用サービスの動作記録等です。


----------------------------------------------------------------
 6. 動作に関するご注意
----------------------------------------------------------------

インストーラ版・単体 exe 版は以下のフォルダを自動で作成・利用します:

    %APPDATA%\mimageviewer\

  - settings.db      : アプリケーション設定（SQLite、10 世代の自動バックアップ付き）
  - cache\           : サムネイルキャッシュ（SQLite）
  - models\          : 内蔵の AI モデル（初回展開）と、手元の高画質用モデル
  - addons\hq-models\ : 追加取得した高画質用モデルとライセンス・説明
    オフラインの PC へ移す手順: https://mikage.to/mimageviewer/manual/faq.html#offline-ai-models
  - logs\            : エラーログ
  - pdfium.dll       : PDF 表示用ライブラリ（初回展開）
  - mimageviewer-susie32.exe
                     : Susie プラグイン用 32bit ワーカー
                      （初回展開）
  - runtime\<version>\mimageviewer-epub-pdf.exe
                     : EPUB 変換用プログラム（初回展開）
  - runtime\<version>\mimageviewer-mcp.exe
                     : AI アプリとの連携用プログラム（利用時に展開）
  - epub_cache\      : EPUB から変換した PDF（管理画面で削除予約）
  - runtime\<version>\effetune\<hash12>-<generation>\mIV Sound.vst3\
                     : 音響調整用プラグインと関連ファイル（初回展開）
  - effetune\        : 音響調整の状態・設定・プリセット・画面用データ

音響調整の設定・プリセットは effetune\plugin\、取り込んだ IR・測定データ、
Visualizer のレイアウト・背景画像は effetune\webview\ に保存します。
DAW の EffeTune Mixwright やデスクトップ版 EffeTune とは自動で共有しません。
プリセットの受け渡しには「バックアップ / 復元」を使います。
SFZ 音源のサンプルは元のファイルを参照するため、別途保管してください。

ポータブル版でも音響調整とユーザー VST を利用できます。
音響調整は exe の隣の data\effetune\ に保存し、旧共有先からは
引き継ぎません。利用者が追加したユーザー VST は独自に APPDATA 等へ
保存する場合があり、ポータブル版でも本アプリからは止められません。

インストーラ版・単体 exe 版のリモート閲覧用サービスは
%APPDATA%\mimageviewer-remote\ を利用します。ポータブル版は
exe の隣の data-remote\ を利用します。
保存先と削除方法は「5. アンインストール方法」を参照してください。

また、お気に入りに登録したフォルダの更新を検知するため、
内部的に Windows API の ReadDirectoryChangesW による
フォルダ監視を行います。

本ソフトウェアが通信する機能の例は次のとおりです。
利用状況の送信・広告・アカウント登録は一切ありません。
画像・動画を開発者へ自動送信しません。機能ごとの通信と、連携先の
アプリへの情報の受け渡しの詳細は、下記のプライバシーポリシーをご覧ください。

  - 更新確認: 新しいバージョンの有無を調べるため、配布元
    （GitHub）の公開リリース情報を取得します。個人を特定する
    情報は送信しません。環境設定からオフにできます。
  - リモート閲覧（既定はオフ）: 有効にすると、この PC の中で
    接続を待ち受けます。本ソフトウェア自身がインターネットへ
    出ることはなく、外出先からつなぐには利用者ご自身が別途
    Tailscale を設定する必要があります。接続には PIN も必要です。

詳細は次のページをご覧ください:
https://mikage.to/mimageviewer/privacy.html


----------------------------------------------------------------
 7. ライセンス
----------------------------------------------------------------

本体: MIT ライセンス
同梱ライブラリのライセンスは以下のとおりです:

  - PDFium (BSD-3-Clause): Google Chrome の PDF エンジン
    ライセンス全文と著作権表記: PDFIUM-LICENSE.txt (内部部品を含む)
    This software is based in part on the work of the FreeType Team.
  - ONNX Runtime (MIT): Microsoft
  - YuNet face detector — MIT License, Copyright (c) 2020 Shiqi Yu
    ライセンス全文と著作権表記: YUNET-LICENSE.txt
  - Real-ESRGAN realesr-general-x4v3 — BSD-3-Clause, Copyright (c) 2021, Xintao Wang
  - Real-CUGAN — MIT, Copyright (c) 2022 bilibili (改変版)
  - MI-GAN — MIT, Copyright (c) 2024 Picsart AI Research (PAIR) (改変版)
    上記 3 モデルのライセンス全文と著作権表記: AI-MODELS-LICENSE.txt
    アプリの「バージョン情報」からも全文を確認できます。
  - DirectML (Microsoft の再頒布ライセンス): Microsoft
    ライセンス全文と著作権表記:
    DirectML-LICENSE.txt / DirectML-ThirdPartyNotices.txt
    単体 exe 版ではアプリの「ソフトウェア情報」でも全文を確認できます。
  - LibRaw (CDDL-1.0): LibRaw LLC
    ライセンス全文と著作権表記: LIBRAW-LICENSE.txt
    AVIF のライセンス全文と著作権表記: LIBAVIF-LICENSE.txt / DAV1D-LICENSE.txt / LIBYUV-LICENSE.txt
    対応ソース: https://mikage.to/mimageviewer/libraw-0.22.3-source.tar.gz
  - zlib 1.3.1 (zlib): Jean-loup Gailly and Mark Adler
    ライセンス全文: ZLIB-LICENSE.txt
  - libjpeg-turbo (IJG / BSD-3-Clause / zlib)
    ライセンス全文: LIBJPEG-TURBO-LICENSE.txt
    This software is based in part on the work of the Independent JPEG Group.
  - eframe / egui (MIT OR Apache-2.0): Emil Ernerfeldt and contributors
    ライセンス全文はインストール先の egui-LICENSE-MIT.txt /
    egui-LICENSE-APACHE.txt を参照してください。
  - FFmpeg (LGPLv3-or-later): FFmpeg project
    Source and license notes: https://mikage.to/mimageviewer/
  - UnRAR source code (UnRAR license): Alexander Roshal / RARLAB
    RAR 展開に使用します。ライセンス全文は UNRAR-LICENSE.txt を参照してください。
  - mIV Sound (MIT): EffeTune / EffeTune Mixwright (作者 Frieve) を元にした派生版
    Copyright (c) 2025-2026 Yoshiyuki Kobayashi
    同梱コンポーネント（VST3 SDK、JSZip と内包される lie / immediate /
    setImmediate / pako (zlib)、CHOC、PFFFT、fdlibm、および通知に記載されたその他の
    ライブラリ）には、それぞれのライセンスが適用されます。
    ライセンス全文は、アプリの「ソフトウェア情報」（バージョン情報）の
    mIV Sound THIRD-PARTY-NOTICES / WebView THIRD-PARTY-NOTICES / DSP NOTICE で確認できます。
  - Steinberg VST3 SDK (MIT): Steinberg Media Technologies GmbH
  - Twemoji 絵文字グラフィックス (CC-BY 4.0): Twitter, Inc. and other contributors
    （注釈機能のスタンプに使用）

編集用追加ファイル（任意ダウンロード）に含まれる内容のライセンス:

  - オノマトペ向けフォント (SIL OFL 1.1): Google Fonts 提供のフォント
  - 被写体分離モデル BiRefNet (MIT): ZhengPeng7 / onnx-community
    各ライセンス全文は追加ファイル内に同梱され、アプリの
    「ソフトウェア情報」にも一覧表示されます。

白黒漫画モデル（任意ダウンロード）:
  MangaJaNai (作者: the-database) を任意で追加できます。
  元のファイルを変更せずに再配布します。作者の現在のライセンスは
  CC BY-NC 4.0、モデル公開時は CC BY-NC-SA 4.0 です。
  利用の条件はモデルと一緒に取得する両方のライセンス本文をご確認ください。
  https://creativecommons.org/licenses/by-nc/4.0/legalcode.ja
  https://creativecommons.org/licenses/by-nc-sa/4.0/legalcode.ja

高画質の追加モデル（任意ダウンロード）:

  - 2xNomosUni_esrgan_multijpg — Philip Hofmann (Phhofm)、CC BY 4.0
    出典: https://github.com/Phhofm/models/releases/tag/2xNomosUni_esrgan_multijpg
    ライセンス: https://creativecommons.org/licenses/by/4.0/
    作者が配布した ONNX を変換・変更せずに使用しています。
    写真を 2 倍に拡大します。ほかの高画質用モデルとまとめて取得します。
    LICENSE と NOTICE はモデルと一緒に取得します。

3D 写真の追加モデル（任意ダウンロード）:

  - Depth Anything 3 (DA3 Mono-Large、Apache-2.0) の派生物
    重みと内部計算を fp16 化し、入力を 1 枚・504 x 504 px に固定しています。
    再学習は行っていません。LICENSE と NOTICE はモデルと一緒に取得します。
    環境設定の「3D 写真の追加モデル」から保存先フォルダを開いて確認できます。

AI 着色の追加モデル（任意ダウンロード）:

  - Sana Manga Coloring v1 (Apache License 2.0)
    LICENSE と NOTICE はモデルと一緒に取得します。
    保存先はデータフォルダ内の addons\sana-colorize\ です。

  - Manga Light Colorizer V6 (CC BY-NC-SA 4.0)
    作者: sharky172
    入手元: https://huggingface.co/sharky172/manga-light-colorizer
    本体には同梱せず、利用者の操作で mImageViewer の GitHub Releases から取得します。
    LICENSE と NOTICE はモデルと一緒に取得します。
    保存先はデータフォルダ内の addons\light-v6-colorize\ です。

文字起こしの追加モデル（任意ダウンロード）:

  - OpenAI Whisper large-v3-turbo (MIT) の派生物
    whisper.cpp v1.9.5 で ggml 形式へ変換し、Q5_0 に量子化しています。
    再学習は行っていません。LICENSE と NOTICE はモデルと一緒に取得します。
    保存先はデータフォルダ内の addons\asr\ です。

AI モデルは各配布元のライセンスに従います。詳細は
オンラインマニュアル（下記）を参照してください。


----------------------------------------------------------------
 8. お問い合わせ・サポート
----------------------------------------------------------------

  作者       : Mikage Sawatari
  メール     : mikage@sawatari.info
  Web        : https://mikage.to/mimageviewer/
  マニュアル : https://mikage.to/mimageviewer/manual/
  不具合報告 : https://github.com/MikageSawatari/mimageviewer/issues


----------------------------------------------------------------
 9. 更新履歴
----------------------------------------------------------------

バージョンごとの変更点は以下のページをご参照ください:

  https://mikage.to/mimageviewer/manual/changelog.html


================================================================
