# 動画再生サブシステム アーキテクチャ

## 表示だけの色覚シミュレーション (§1.931)

`SetDisplayColorTransform` は背景色と同じ全プレイヤー配送を使い、独立した latest-slot で
映像と overlay の変換の写しを渡す。新規 output と placement 再作成の初期値にも引き継ぐ。
拡縮の準備の signature には含めず、停止中の可視フレームの再提示と overlay dirty で反映する。
`copy_frame_into_backbuffer` は ON の間だけ V1〜V5 の出力を同寸法・同形式の中間テクスチャへ向け、
FXC で事前コンパイルした `video_cvd.hlsl` の pass を末尾で 1 回通す。
背景色は元の色を保持し、背景 surface の clear 時に CPU で変換する。
ズームの枠外には元の色を渡し、映像の最後の pass で 1 回だけ変換する。
overlay は本体と同じ `egui_wgpu::DisplayColorPass` を使う。
DirectComposition 合成後の厳密な変換とは異なる近似であり、DComp 拡縮経路では拡縮より先に変換される。
出力経路の一覧・色の所有と検証状況は [設計書 §5.4.1〜§5.4.3・§10](cvd-simulation-plan.md) を参照。

## 操作スクリプトと動画キーの共有（§1.363 段3）

`App::execute_video_key_action` は解決済みの `KeyAction` を受け、native・egui動画・egui音楽の
既存の操作本体を実行する。VK照合とその順序・repeat判定・ログ分類はnativeキー処理側に残す。
nativeの前後移動・閉じるは既存の即時経路で完了し、スクリプトへ受付可否だけを返す。
eguiは既存の `FsKeyAction` を所有者へ返す。レーティングは共通の結果付き実行関数で適用し、
native側のログ対象・HUD更新とegui側のRebased/Closedをそれぞれ既存の形へ戻す。
音楽表示には既存のキー操作がないキャプチャ・シークストリップ切替を広げない。
通常 native 動画のメニュー表示は §1.896 の修正で `present_fs_context_menu_for_frame` に集約し、
main の native backdrop 分岐の return 前からも呼ぶ (2026-12-05、未取り込み・実行未確認)。
右ドラッグ無効時の長押しの離し、短押し=メニュー設定、リング / ジェスチャーの短押しは
既存の `fs_context_menu_idx` producer と native menu consumer を共用する。native の完了・取消は
`show_fs_context_menu` が要求を解除し、egui fallback の表示中だけは既存どおり保持する。
保持中の長押し判定は既存の egui 描画末尾だけに残し、main の受付タイミングは変えない。
入口の棚卸し: native は離し時の長押し・短押し・リング / ジェスチャーの ShortTap、
egui は `apply_fs_secondary_input`、受動窓の受付後は `gamepad_input` の
`RightDragCommand::ViewerShortRightClick` から同じ要求を作る。Remote の headless player は
このローカルメニュー要求を作らない。close / snapshot 交換時の要求破棄と、表示中の入力消費は変更しない。
メニューの閉じる要求は既存の即時 close 経路へ渡す。detached の述語と viewport 経路は変更しない。
スクリプト行と選択後のスロット返却は保持するが、main native 分岐ではスロットを実行しない。
§1.363 の実行対象に含める判断は、サブ PC での確認後まで保留を維持する。
headless 回帰は `app::native_video::context_menu_tests::native_video_menu_896_*` (6件、未実行)。
owner HWND・画面座標・presenter より前面への表示はサブ PC で確認する。
画像専用のコピーKeyActionも動画スクリプトの許可表には加えない。
詳細は [操作スクリプト設計 §5.2](operation-script-plan.md#52-実行方法-キーと共用の実行関数を同じフレームで呼ぶ)。

## 独立メディアから静止画への表示ホスト交換 (§1.767)

フル機能 + `effective_media_in_media_window()` の独立 Video / Audio から静止画へ進む採用境界で、
`exchange_independent_media_window_for_still` が同じ context のホスト A を B に交換する。
旧 player・音声モード・VST 表示・音楽表示と native presentation request/effects は旧メディアの寿命で終端し、
静止画の cache、一覧、順序、context は保持する。旧 native output の drop 後に request owner を終端するため、
旧チャネルの完了を待たない。request id は単調増加を維持し、遅着を次の要求へ採用しない。
placement と F11 の target / restore を旧ホストの Closing 前に捕捉し、B の最初の builder から適用する。
通常の連動窓、一覧からの open、複数ウィンドウモードの種類変更、独立静止画からメディアへの拒否は維持する。

受理済み Manual が ParkedLive 後に届いた場合、静止画への窓交換を要する結果は採用前にログ付きで捨てる。
通常 resolver / Collection の request owner は共通の active 判定を通す。同種メディアは従来どおり背景で採用する。
背景メディアの通常 landing / native swap 不成立時は旧 Audio EOF と共通の context 内採用部品へ渡し、
active session を公開しない。旧 output の drop は同 context の request を終端し、成功 swap の output は保持する。
破棄後に残る同 host の native request の完了も、context 内の確定と active session / front / DSP の公開を分ける。

独立性は binding の予約・公開で初期確定し、同じ binding の open は継承する。F12 の明示切替では
presentation と独立性を一緒に確定する。native の遅延切替は既存 `PresentationRequest` に解決済み独立性を保持し、
同 host の rect 同期は現在値を継承する。F12 が現在の表示先へ戻る要求は native reducer が確定を省略できるため、
採用後に独立性だけを同期確定する。詳細と検証は [3D 写真設計 §6.4.5・§17.18](depth-parallax-plan.md)。

2026-11-04 受入 F: 再生位置は音声・動画とも従来の共通保存規則を使うが、続きの画像は
プレイヤーの`VideoInfo.has_video`が確定している場合だけ要求する。通常flushとcontext終了時の
退避保存を両方対象にし、後者は既存`MediaResumeUpdate`へプレイヤー生存中の映像能力を
不変値として捕捉する。新しいviewer状態・待機・判定I/Oは作らない。音声拡張子は共通の
thumbnail受付でも除外し、Remoteからの音声位置保存も画像生成へ進めない。
動画の音声モードは元ソースの映像能力を保持するので、動画の続き画像は従来どおり。
`acceptance_f_resume_thumbnails_require_a_video_stream_and_keep_audio_positions`は音声・
映像なしMP4・通常動画・動画の音声モードで位置保存と要求有無を検査する。
音声の表紙があっても除外し、Remote音声も別の回帰で位置保存を確認する。

独立レビュー追補: Remoteの進捗保存は拡張子だけで画像生成を除外していたため、
映像なしMP4が通過していた。Web viewerはサーバーのstart/stateが返した元ソースの
`has_video`を進捗snapshotへ捕捉し、IPCの`RecordVideoProgress.has_video`から
`apply_remote_media_resume_update`へ渡す。位置保存は共通規則を維持し、画像要求だけを
映像能力で判定する。停止後に遅着する進捗もあるため、破棄済みのplayerや別の再生項目から
能力を引き直さない。動画の音声モードでも元ソースの映像能力を使う。
必須IPC field追加に伴いprotocolを72→73へ更新し、本体・Remoteを同時に再buildする。
回帰は`remote_progress_after_stream_stop_uses_reported_source_video_capability`、
IPC roundtrip、Webのsnapshot・queue・最終keepaliveを対象とする。

mimageviewer の動画インライン再生機能の設計指針と内部構造をまとめる。
NVIDIA RTX VSR 関連の Phase 2 (DComp overlay) を撤回した後の **最終構成** を記述する。
撤回経緯は本書末尾の「Appendix: Phase 2 撤回理由」を参照。

> ⚠️ **動画 HUD UI は `src/video/native_presenter/{render_core.rs,overlay_draw.rs}` で描画される**。
> `src/ui_fullscreen.rs` の動画関連コードは error / loading 表示と shortcut 経路のみ active で、
> HUD 描画コードは旧版の残骸 (v0.9.0 で native presenter に移行)。新規 UI 機能を追加する際は
> `native_presenter` 側に書くこと。詳細は本書「採用アーキテクチャ」節と「ファイル責務」節を参照。

native overlayは必須のGPU資源 `NativeEguiOverlayGpu` とCPU側の入力・描画状態
`NativeEguiOverlayState` を分けて保持する。native presenterとheadless回帰は同じ
`hud_visible`・resize寸法更新・egui描画・最終可視性・hidden cleanupを使用し、
テスト用のboolだけで同core操作継続を判定しない。DCompのattach / detachとGPU
configure / submissionは製品rendererの既存境界に残る。検証範囲は
[locked chrome抑制の実装追補](fullscreen-locked-chrome-suppression-plan.md#13-実装レビュー追補2026-10-08)を参照。

§1.387 I1（2026-10-16、v4.7.1の次のリリース向け、実装・自動検証済み）では、CPU logical passの
中間hiddenによるDComp detachを外し、既存batchの最終visibilityをGPU finalizerへ渡す。
最終表示・非表示とも既存のclear/submit/Present後にattach/detachを一回だけ適用し、
dirtyなし・logical passなしの正常returnではPresent/Commitを増やさない。hidden cleanup、
texture set/free、入力/IME/commandの累積契約を保つ。finalizer失敗は成功inventoryを公開せず
既存render fault/dropで終了し、placement candidateのprime失敗は旧coreを維持する既存abortへ戻す。
単発・batch・dirty・resize・設定更新・primeのcallerを同じ終端へ接続する。
D1設計受入とI1の自動/実機受入は別であり、[調査・I1台帳](video-secondary-monitor-flicker-investigation.md#89-i1実装と検証台帳2026-10-16作業中)を参照。

## 設計目標

| 優先順位 | 目標 |
|---|---|
| ★★★ | 4K HEVC を **30/60fps カクつかず再生** (= zero-copy GPU 経路必須) |
| ★★★ | フォーマット網羅 (MP4/MKV/MOV/AVI/WMV/MPG/MPEG with H.264/HEVC/AV1/VP9 等) |
| ★★ | リモートデスクトップでも再生継続 (= 表示 GPU 経路が取れなければ CPU upload 経路を使う) |
| ★★ | 配布 LGPL 互換 (FFmpeg LGPL shared build を `include_bytes!` で同梱、動的リンク) |
| ★ | unsafe は `gpu_renderer/` モジュール内に局所化、外部 API は safe |

**スコープ外**: NVIDIA RTX VSR / Super Resolution、HDR 表示、外部プレイヤー (この機能はあり)、
動画編集機能。

## 時刻の原点 (メディア時刻)

mIV の動画・音声の位置はメディア時刻 `t = raw PTS 秒 − O_eff` で統一する。
表示、seek の引数、clock、engine、native presenter、Remote、ブックマーク・ピン・
続きから再生の新しい保存値は同じ時刻を使い、位置の範囲は `[0, D]` とする。
`D` は FFmpeg の format duration で、原点補正では変更しない。

原点を決めて raw との変換を行う唯一の所有者は `src/video/media_timeline.rs` の
`MediaTimeline`。`MediaTimeline::from_input(&Input)` は demuxer 名が `mpegts`、
`mpegtsraw`、`mpeg` (MPEG-PS) の場合だけ format の `start_time` を `O_eff` に使う。
これらは duration が `end − start` であり、時計の値としての PTS を原点へ戻す必要がある。
開始時刻が不明なら原点は 0。それ以外の形式は `O_eff=0` を維持する。
`AVFMT_TS_DISCONT` flag から補正対象を推測しない。

format の原点は 1 µs 精度の整数で保持する。より細かい source tick からの変換で生じる
`(-1 µs, 0)` の負値だけを `MediaTimeline` 内で 0 に揃え、実際の preroll は保つ。
O_eff=0 はこの丸め補正も行わない。整数 AV_TIME_BASE の seek は整数 API を使い、
秒との往復で microsecond を失わない。音声トラックの end は start の有効性と独立して判定する。

特に O>0 の Matroska は duration 自体が原点前の空区間を含むので、原点を引かない。
例えば O=10、内容 12 秒なら、映像は時刻 10〜22、D=22 のまま扱う。
MP4 の edit list、MP3 の encoder delay、Ogg の pre-skip も既存の扱いを保つ。
TS の 33 bit PTS 折り返しは FFmpeg の unwrap 後にこの変換を行う。

再生 decoder は demux thread が Input を開いたときに不変の `MediaTimeline` を作り、
映像・音声 lane へ渡す。独立して Input を開くサムネイル、seek strip、範囲音声 decode、
Remote の clockless transcode などの worker は、自分の Input から原点を決める。
入力の frame PTS・チャプター・音声トラック範囲は FFmpeg 境界でメディア時刻へ変換し、
seek は FFmpeg へ渡す直前に raw locator へ戻す。duration や時刻差、FFmpeg の索引・
upscale manifest の source PTS (記録用) など内部の raw locator は補正しない。
`VideoInfo.timeline_origin_secs` は旧続き位置の復元・ログ・診断用で、通常の時刻変換に使わない。

続きから再生の保留値は `VideoPlayer` が `LegacyRaw` / `Media` の型で一度だけ所有し、
`VideoInfo` 受領後に変換・期間判定して seek を発行する。engine の
`OpenOptions.initial_position_secs` は初期凍結位置だけで、自動 resume は発行しない。
Media の値は読み込み中からその位置で凍結し、原点不明の LegacyRaw は 0 で待機する。
未解決の保存位置を所有している間は、その凍結位置を保存しない。全保存経路は
`VideoPlayer::resume_position_for_save` で保存可能性と位置を取得し、未解決なら既存行を維持する。
metadata 前に発行された seek と DSP の明示位置は保存位置より優先する。Remote の開始情報は
metadata と保留値の処理が完了してから公開し、最初の表示 frame の到着は条件にしない。

Remote は source のメディア時刻から、さらに配信 generation の `source_origin_secs` を
`StreamTimeline` で引いて session 相対時刻へ写す。`source_origin_secs` は raw PTS ではなく
メディア時刻であり、端末は `source_origin_secs + currentTime` で元の位置を復元する。
保存済みの旧続き位置とキャッシュの互換方針、fixture、受入条件の正本は
[動画の時刻原点の設計](video-timeline-origin-plan.md)。

## TS / PS の seek

`mpegts` / `mpegtsraw` / `mpeg` の timestamp seek は keyframe に着地する保証がない。
`src/video/keyframe_seek.rs` の `PacketReader` が各 worker の Input ごとに seek と保持 packet の
読み口を所有する。拡張子や `AVFMT_TS_DISCONT` では判定しない。音声だけの Input と他形式は
元の seek 引数のまま `Direct` へ進む。時刻原点の変換は引き続き `MediaTimeline` だけで行う。

目標の raw video tick から 1 / 2 / 4 / 8 / 16 / 32 秒ずつ手前へ戻し、着地点から映像 DTS が
目標を超える packet まで保持する。集合 J は DTS が既知かつ目標以下の映像 key packet だけ。
「J に既知 PTS が目標以下の key がある」または「MPEG-1/2 で J が2個以上かつすべて PTS 不明」
で確認する。窓の終端 packet は保持するが J には含めない。先頭へ戻る場合だけ byte 0 を使い、
stream の start PTS への seek は使わない。確認成功後に再 seek せず、映像の非 key packet や
side data も含めた保持列を、そのまま decoder の flush 後へ渡す。読み口は保持列を尽くしてから
同じ Input の続きを読む。

再生 demux thread は Flush の受理と古い pending の破棄の後、保持した映像を順に
`pending_video_packets` へ非blockingで移す。保持した音声が詰まっても既存の video drain が
映像を配送できる。stream 内の順序を保ち、stream をまたぐ配送順だけは既存 pending と同様に
緩める。新要求・serial 不一致・停止で `Aborted` になった古い要求は、準備済みの音声 setup と
保持列を捨て、forward 再試行・採用・`SeekCompleted` を行わない。通常の trim・音声採用開始と
frame-step の seek_start / base は要求したメディア時刻のまま。

保持は64 MiB、FFmpeg の `AVIOContext.bytes_read` 増分は全試行で128 MiBに制限する。
各 seek と read の呼び出し後に予算と取消を確認し、時間の予算は設けない。量超過や32秒の
確認失敗では元の stream index・単位の locator で seek して `Unverified` と記録する。
FFmpeg の1回の呼び出しの内部は中断できない。読み取りエラーはその窓の終わりとして扱う。
H.264 recovery point / intra refresh、途中の時刻不連続、32秒を超える GOP は保証の対象外。

再生・hover・tile・strip の枠・screenshot・Remote の時計なし transcode がこの読み口を使う。
thumbnail / tile は EOF で decoder を drain し、screenshot は packet/frame の240上限を置かず、
目標到達・EOF drain・読み取りエラーを区別する。TS/PS の strip 軸は探索点の索引を読まず
`TimeGrid` にし、索引 warmup も省く。offline upscale はこの読み口を使わない: 2026-12 (§1.984) から
seek せず、元動画を先頭から 1 つのデコーダで通して復号し、出力だけを約 5 秒ごとのセグメントに分ける
(設計: [video-upscale-plan-drift-994.md](video-upscale-plan-drift-994.md) §9。§1.798 の番号付けの問題も解消)。
TS/PS の seek 直後は音声 PES の途中から再同期し、先頭の音声 packet が不完全になることがある。
Remote の音声 decoder は対象3 demuxerの開始時だけ、`InvalidData` を最大3 packet記録して読み進める。
最初の音声 frame が復号できた時点（採用前のprerollを含む）で許可を閉じ、以降のエラー、
他形式、上限超過、他のエラーは従来どおり終了する。読み飛ばした後、音声 frame が一つも復号できず
終端に達した場合も成功にしない。音声の採用時刻・DSP・resampler・trim は変更しない。
契約・割り切りと受入条件の正本は [MPEG keyframe seek の設計](mpeg-keyframe-seek-plan.md)。

## 採用アーキテクチャ: native presenter (独立 HWND + D3D11 swap chain) 必須

§1.1212 A4（実装中・未検証）: native のキー解決・固定キー・repeat・診断は
`dispatch_native_video_key_event_owned` に残し、実行だけを `app/assigned_video_action.rs` へ分離する。
egui 動画・動画の音声モード・音楽は `ui_fullscreen/assigned_video_action.rs` と既存の media executor を使い、
A3 の `FsScriptRequest`・軽い表示識別・`FsKeyAction`・finisher を共有する。
割り当てヘルプは `OpenShortcutHelp` 指示だけを追加し、presenter の既存 `can_open_shortcut_help` で開く。
同じ割り当てで閉じず、キーの開閉は従来どおり。[対象表・検証状況](input-assignment-1212-a4-actions.md)を参照。

§1.1148 の左欄固定は `NativeChromePolicy.left_locked` を viewer context から投影し、
`ToggleLeftPanelLock` の往復で変更する。左欄の一時表示は presenter が所有し、解除時だけ
操作元に応じて復元する。幅は `ui_helpers::side_panel_reserve` を共有し、
`VideoVisualLayout.side_panels_reserved` から映像・入力・プレビューの左原点と幅へ反映する。
`resolve_side_panel_frame` は今の入力と指定幅から左右の可視・予約を一括して求める。
V・360 の状態変更後は新しい入力から予約を解決して1回の映像更新へ渡す。
描画後の予約突き合わせとは入口を分ける。呼び出し口は `NativePanelReachFrame` の描画済み矩形を HUD と共有し、描画後に可否を読み直さない。
タイル・移動プレビューでも左右の予約は保つ。右の可視・予約は従来の条件のまま、左の可視性だけを描画分岐で外す。
移動プレビューの初回から同じ映像矩形を使う。Esc の固定判定は場面に依存しない。
描画・移動プレビュー・HUD 入力範囲・映像予約は同じフレーム値を使う。
resize・DPI・初期適用・policy 更新もこの関数を使い、resize の描画後の答えを採用して映像を 1 回更新する。
子 overlay の resize 失敗時も映像更新を1回試してから元のエラーを返し、従来の更新位置を保つ。
タッチ解除の owner は native_touch の widget release から求め、Touch イベントの有無では判定しない。
シークストリップ中の呼び出し口は上バーの下〜ストリップ上端の共通矩形に収め、取っ手・バー・発火帯・HUD に同じ制約を使う。
音楽の中央領域も左右予約に対応し、動画の音声モードを動画の予約禁止より先に判定する。
実装に対する自動検証・実機確認は未実施。正本は [左欄固定の設計](fullscreen-left-panel-lock-plan.md) §5・6・12。

§1.1046 (実装済み・統括のテストとレビュー待ち): 次の書庫の直接読み判定・変換結果は、
`render_update_before_frame` の `service_archive_convert` で回収・採用し、native backdrop の
早期 return に依存させない。EPUB/PDF の文書ダイアログは静止画全画面 callback に描く既存経路があるが、
`show_native_video_black_backdrop` にはそれらを presenter の上に出す経路がない。書庫で確認・
パスワード・エラー待ちになった場合は `close_native_presentation_for_archive_dialog` で通常表示へ出す。
共通表示 teardown の後に既存 `retire_media_output` で placement の残存 effect も退役する。
通常 content close は Smart/Collection の本移動を取消すため呼ばない。Collection の移管済み typed owner
は出発元の `fullscreen_idx` を要求せず、source/sequence/revision/exact target の検証を継続する。
直接読める RAR と確認なし変換にはこの close を追加しない。r1 指摘修正後の再テスト・再レビューは未実施。
実 native presenter の表示・フォーカスの確認は未実施。

§1.853 C5 の対象変更は `NativeVideoTargetAdmission` で新規入力と受付済みの続きに分ける。
Home/End は `open_native_video_fullscreen_from_input`、HUD の NavigateItem、通常 wheel、前後キー、
native HWND の wheel、swap 待ちの出力回収は `navigate_native_video_fullscreen` から同じ `NewInput` の受付を通る。
selection と swap の変更より前に既存の sequence／nav lock を評価するので、全画面の閉じ戻りと Ctrl+↑↓ の待ちの間も断る。
検証済みの非同期完了と EOF の続きは既存の `open_native_video_fullscreen_from_navigation` 系から
`AcceptedContinuation` として再審査せず進める。待ちの無い操作と swap 中の後続 delta の保持は従来どおり。
native の背景フレームも C5 の pane 完了を回収する。[設計 §6.12](ui-sync-853-plan.md#612-c5-全画面から戻る経路-全画面の-ctrl-の待ちと同じ扱い-利用者決定-61r6)。
この追補のコンパイル・テスト・native 実機動作は未確認。

旧版では「DX12 wgpu backend なら egui_wgpu callback で zero-copy GPU 描画、それ以外
なら CPU readback + `ctx.load_texture` で egui::Image 描画」の二経路 + 自動フォール
バック構成だったが、v0.9 系で **native presenter** (`src/video/native_presenter`、
独立 Win32 HWND + 自前 D3D11 swap chain + DirectComposition) に統一済み。
ローカル画面へ出す動画再生は **常に native presenter 経路を必須**とする (旧 egui 描画パスと
`MIV_NATIVE_VIDEO_PRESENTER` フォールバック環境変数は削除済み)。例外は mIV Remote session が
所有する headless player (画面を作らず専用 consumer が通常出力 queue を drain) と、
一覧のセルの中の音声なしのプレビュー (§1.1079) だけ。一覧は最大 640×360・30 fps の
RGBA を egui のテクスチャ 1 枚で描く。全画面の旧 egui 再生経路は復活させない。

mIV Remote の音声は headless player が開いた stream index で始まり、明示的な start 指定が列挙済みならそれを優先する。トラック切り替えは配信 session が新 generation を作り、実際に開いた音声 stream index を Ready 情報へ載せる。App は現行 generation の Ready と要求 index が一致した時だけ `settings.db` のファイル別選択を更新する。worker の Ready 公開と generation の退役は同じ状態 lock で直列化し、退役時に確定済みの選択を App へ返す。画質・音声トラック変更、seek、stop、新しい start、所有権移動、終了はこの境界を使う。Remote service は設定の書き手にならない。詳細は [audio-track-selection-plan.md](audio-track-selection-plan.md) §9A と [web-remote-video-streaming-plan.md](web-remote-video-streaming-plan.md) §6 を参照。

```
[起動時]
  GpuVideoDevice 作成 (mIV 専用の D3D11 device + VideoProcessor + Fence)
    ├─ 成功: HW decoder (D3D11VA) + GPU blit が使える
    └─ 失敗: 動画は SW decode + CPU upload に fallback (decoder 内部で完結)

[全 placement の初回 native open (§1.916 a1 / a2)]
  Open 送信 ┬ native-video-window-pump: NativeWindowHost / presenter/HUD HWND を hidden 生成
            └ native-video-render: D3D11 device/context + surface 無しの overlay GPU epoch を準備
  bounded AttachTarget → 作成済み D3D11 を使い DComp visual tree + swap chain を attach
  初期 overlay → source / frame owner 作成 → 可視で始まる動画だけ initial_prime (run_started から最大 750ms)
    音声のみ / 初期 hidden は prime を省略
    decoder thread → video_tx → 通常と共有の受信・選択 → config の scale で 1 枚 present (desired scale は扱わない)
  TargetReady → TargetCommit → pump が従来の可視性で公開 → Published 待ち成功
  prime 成功時: source epoch と seek serial が現在も一致する受領だけを 1 回公開
    古い受領は通知せず破棄 → 通常ループが現在の source / seek の最初の提示を担当
  TargetRetire → 公開後の診断 → 通常ループ (prime 未成功ならここで最初の提示)
```

### Native presenter の待ち・送信の取り消し (§1.1010)

§1.1011（2026-12-16、実装済み・関連テスト成功・実機未確認）:
セッション単位の `channel_fault` は `NativeChannelFaults` の atomic bitset とし、
output-event／command／window-event／pump-control／lifecycle の route と、Full／Disconnected／poison を保持する。
Full は従来の `native video bounded event route overflow`、poison は `lock poisoned`、
稼働中の切断は `disconnected` として quarantine し、記録には route と理由を付ける。
停止開始後の切断だけは正常終了とし、Full／poison は停止中も異常として扱う。
停止開始は cancel の Acquire 観測、既存 `shutdown_request != 0`、quitting のいずれか。
loop 先頭の cancel と Full／poison の優先順は保ち、切断は同じ周回の command drain 後に分類する。
先行 snapshot と新 snapshot を合成してから cancel を再読し、queued Shutdown と同時に届いた切断を誤分類しない。
loop 終了時も最後の snapshot を分類し、Shutdown の最終送信で立った Full を見落とさない。
`send_lifecycle` の切断も同じ停止条件で正常終了とし、String エラー経由の再 quarantine を防ぐ。
§1.1010 の pump-control Disconnected（既に読む pump が無い）は印を立てない規則を維持する。
UI の `NativeVideoOutput::drop` は cancel を公開してから受信口を破棄し、join は既存 worker に任せる。
render が先に lifecycle 受信口を落とすと pump の最終 Shutdown 送信で切断が起き得るが、
サブ PC の観測を生んだ送信元の実機特定はできていない。全 route を分類し、推測で一経路だけを除外しない。
各 placement は同じ output／pump／共有印を使う。detached 述語・viewport・停止の所有者は変更せず、
既存テストの共有印の初期化だけを型へ追従させる。停止をモーダルに制限する案は既存操作を変えるため採らず、
既存の停止条件と型付き理由の分類に集約した。

実装 2026-12-07 (ブランチ `fix-1010-publish-wait-cancel`、3a096f61c)。関連 nextest 52 件が成功 (3a096f61c、設計担当が run-heavy で実行)、`cargo check --bin mimageviewer-core --features test-script` も成功。独立レビュー (GPT-6.1 Sol / xhigh、実装者とは別の会話 `01a24edf-c072-7ad3-92ab-c74a6f1a01b2`) は 1 往復目で ACCEPT (P1〜P3 なし)。実行時の観測はまだ無い (実機確認は未実施)。
出力 thread の終了を `NativeOutputExit::{Stopped, Failed(String)}` に一般化した。
`From<String>` は常に Failed。取消文字列や wrapper の cancel guard では判断しない。
cancel の型変換入口は `check_native_output_cancel`、pump の終了分類は
`From<PumpBoundaryError> for NativeOutputExit` の1か所。render client の型付き境界は次のとおり。

| 観測 | 結果 |
| --- | --- |
| cancel | Stopped |
| lifecycle Shutdown / Disconnected、要求送信 Disconnected | 共通の `PumpBoundaryError::PumpTerminated` → Stopped |
| 要求送信 Full | `ControlQueueFull` → Failed。従来どおり `channel_fault` を立てる |
| lifecycle Fault | message を保持する Failed |
| core 作成などの String エラー | 従来どおり Failed |

`send_control` と Result を返す全送信 API (open / switch / target_ready / target_commit /
target_retire / target_abort / target_failed / visibility / resize / raise / cursor / z-order) を型付きにした。
Disconnected で `channel_fault` は立てない。読む pump は既に無く、runtime の異常は channel を
drop する前の quarantine で共有の faulted に記録済みだからである。結果を捨てる shutdown /
render_fault / IME intent は従来どおり捨てる。runtime の処理は変更せず、thread wrapper の既存の
結果 match だけを `finish_native_window_pump_run` に抽出した。
`record_fault` は faulted を同期的に立てる。init_error の lock が競合すると既存 worker が後で通知するため、
init_error の文字列まで常に channel drop 前に書き終わるという意味ではない。この既存動作は変えない。

attach / published / resize / visibility の受信は closure で注入でき、main loop drain と
transition control の lifecycle poll も `receive_native_output_lifecycle` を通る。
受信前後に cancel を観測する。Timeout は待機へ戻り、公開待ちの timeline checkpoint も維持する。
4つの window 待ちが現世代 Detached を読み捨てて待つ扱いは変えない。
transition control は新たに lifecycle を poll するが、非終端 event は局所的な queue に残し、
従来の処理先だった main loop drain へ先入れ順で渡す。現世代 Detached を途中で失わないためであり、
新しい停止条件や pending の有無による状態判定は追加しない。

初回は core が無い attach 前も含め `finish_native_initial_startup` を使い、Stopped なら
shutdown → detach (core が無ければ無処理) → `Ok(None)`。target_ready / target_commit 間で
pump が終了した場合も同じ経路となる。公開待ち内の取消は readiness / first_presented を公開せず、
timeline は pending のまま Drop へ渡す。5秒未満は stopped / reason=wait_window_published、
5秒以上は従来どおり timeout。Drop の終端 bookkeeping を抽出し、テストでは出力先だけを差し替える。

main loop は型付き Result の closure と `finish_native_output_loop` で包む。
通常の while 終了、待ち内の取消、pump 終了は同じ既存の末尾 (current frame 解放 → 完了済み retire 解放 →
未提示 queue drain → first_presented=false → shutdown → current presenter.detach) を通る。
Failed は末尾を実行せず従来の wrapper へ返す。loop drain の Shutdown / 現世代 Detached も正常停止の意味を保ち、
即 detach / return から共通末尾へ変更した。停止入口にかかわらず frame / queue / 公開状態を片付けるためである。
placement 切り替えの局所 candidate、および交換後の局所 old presenter は既存の scope / Drop に任せる。
`NativeRenderCore::Drop` が handle と所有資源を解放し、pump は全 host を破棄する。current だけが共通末尾で明示 detach。
wrapper は `finish_native_render_thread` が Ok / Stopped を正常終了にし、Failed / panic の時だけ
既存の faulted / init_error / 異常 log / render_fault の callback を呼ぶ。pump が既に記録した fault は消さない。

`begin_shutdown` の全呼出元は cancel、command receiver 切断、明示 Shutdown、quarantine の4経路。
最初の3つは停止要求／sender の寿命終了、quarantine は先に `record_fault`。
run の Err / panic は wrapper で quarantine を通り、shutdown の dispatch 失敗も `record_fault` 後に終了する。
従って pump 終了を停止に分類しても、本当の pump 失敗はその記録が残る。

簡素化の検討: 取消や F12 をモーダルで禁止すると既存操作を制限するため採らず、
typed な終了と既存の通常終了への集約で組合せを減らした。App / detached 述語 / viewport の
生成・配送・寿命 / placement 判断は変更しない。§1.1009 の source / readiness / anchor の世代付けは対象外。
これは結果を作る所有境界の構造的修正、という判断に設計担当と独立レビューが合意した (detached 計画 §11)。
pump の `Fault { request, message }` は共通の分類で `window request {request} failed: {message}` の失敗文にする (以前は visibility 待ちだけがこの形で、他の待ちは message のみだった)。

追加テスト (すべて HWND / GPU を作らない、3a096f61c で成功):

- `native_output_cancel_attach_wait_terminals`
- `native_output_cancel_published_wait_terminals_with_timeline`
- `native_output_cancel_published_wait_terminals_without_timeline`
- `native_output_cancel_resize_wait_terminals`
- `native_output_cancel_visibility_wait_terminals`
- `native_output_cancel_transition_control_wait_terminals`
- `native_output_cancel_classifier_checks_cancel_before_receiving`
- `native_output_cancel_loop_wait_stop_uses_normal_cleanup`
- `native_output_cancel_before_attach_uses_initial_cleanup`
- `native_output_cancel_wrapper_reports_only_failure_or_panic`
- `native_output_cancel_timeline_drop_terminal_keeps_reason_and_timeout`
- `native_output_cancel_control_send_distinguishes_full_and_terminated`
- `native_output_cancel_initial_commit_after_pump_exit_stops`
- `native_output_cancel_candidate_ready_after_pump_exit_uses_stop_cleanup`
- `native_output_cancel_abnormal_pump_records_fault_before_channels_disconnect`

最後のテストは production の pump wrapper の Err / panic 分類を、終了済み状態の偽 runtime へ適用し、
両 channel が接続中に faulted / 通常の init_error が記録され、その後の Drop で切断する順を検査する。
USER32 の停止は起動しない。lock 競合時は既存の
`record_fault_latches_before_contended_init_error_can_be_reported` を再利用する。
既存 `native_initial_prime_abandoned_before_publication_sends_no_readiness` は実際の公開待ち内の取消へ強化し、
shutdown → detach → frame 解放、通知なし、pending timeline と Drop 共通処理の reason を検査。
`native_initial_startup_pump_wait_error_is_not_cancellation` は実際の Fault event を失敗として残す意味へ修正して保持。
`native_initial_prime_cancel_is_successful_shutdown_without_publication` は終了型の改名のみ。
attach の成功テストは `NativeRenderTargetTransfer::for_wait_test` の inert な値を使う。

設計担当の nextest filter:
`test(native_output_cancel_) | test(native_initial_prime_) | test(native_initial_startup_) | test(native_startup_timeline::) | test(placement_transition_batch_tests::) | test(record_fault_) | test(normal_typed_shutdown_does_not_mark_fault_or_init_error) | test(native_window_pump::)` (52 件)。

### Native presenter の表示解像度 scaling

通常動画を V で拡大・パンするモードの source 部分矩形、入力所有、surface policy、shader の
設計正本は [video-zoom-pan-plan.md](video-zoom-pan-plan.md)。このモードも native presenter の
表示解像度 scaling を使い、倍率変更は swap chain resize ではなく draw 定数だけを更新する。

通常動画の拡大状態は `ViewerContextBundle::video_zoom_state` が viewer context / 項目単位で所有する。
`App::video_zoom_state` は mount 中の context の投影であり、
`VideoPlayer::set_native_video_zoom_state` → `SetVideoZoomState` の typed command で render thread の
`NativeRenderCore::video_zoom_state` へ値 snapshot を渡す。render core は frame の source 寸法、SAR、
orientation と現在の video target 寸法から、向き補正後 source 座標の origin / extent を draw ごとに
導出する。activation だけが surface / preparation signature に入り、倍率と中心は入らないため、
wheel / drag ごとに swap chain を作り直さない。項目変更、fullscreen 終了、park、動画→音声、
音楽 VST shell への遷移では App state と presenter snapshot を破棄し、次項目へ持ち越さない。

入力可否の共通境界は `native_video_view_input_available` が所有する。fullscreen の対象項目であり、
動画→音声モードでも同項目の音楽 VST shell でもないことを 360 / 通常動画拡大で共有し、各モードの
active 条件だけを後段で重ねる。detached 専用 predicate は追加せず、既存 placement の意味を変えない。

V (`FsPanorama`) は native presenter HWND、native overlay、egui fullscreen / root / in-window / focus handoff の
正規 fallback の複数入口を持つ。動画では全入口を App の
`toggle_native_video_display_mode_for_input` へ合流し、current fullscreen index、Video item、上記 view-input
可用性を確認してから 360 検出済みなら panorama、通常動画なら zoom/pan を選ぶ。generic handler は
no-repeat で action を consume した同じ pass から直ちに戻るため、後段の静止画 360 handler へ二重配送しない。
音声モード / VST / sibling index は no-op であり、still の V / Shift+V の既存処理は変えない。

通常動画拡大の wheel は presenter が確定した video target rect 内のポインタ座標を App へ渡し、
`pointer_region_owns_wheel` が示すシークストリップ、上下 HUD、モーダルの実表示領域では取得しない。
通常動画拡大 / 360 中は左右パネル系を表示・入力 region から外すため、左右端は動画側が取得する。
左押下は `ZoomPan` がドラッグ終了まで所有する。

通常表示での `Settings::video_scale_filter` の `OS に任せる` は、従来どおり source 解像度の video swap
chain を DComp transform で拡大・縮小する。shader を使う 4 方式は映像表示矩形の物理 pixel 寸法で
swap chain を持ち、SAR / orientation を含めて source から表示寸法へ resolve する。この場合の
video visual transform は等倍 + 中央寄せだけになる。通常動画拡大中は `OS に任せる` も標準
resample を強制し、表示領域全体の surface へ source 部分矩形を resolve する。範囲外は最終 target の
clear や背面 visual に任せず、Lanczos / nearest / NIS / Anime4K の各 resolve が
`Settings::fullscreen_video_margin_color` から受け取った不透明 RGB を返す。これは fit 自体が source 外
座標で letterbox を表す場合にも同じ色を保つためで、実動画画素と素材内の黒帯は変更しない。
共有する静止画 NIS / Anime4K の uniform packer は従来どおり固定の不透明黒を渡す。panorama 投影の
無効画素も映像内部として黒を維持する。

動画用の余白 RGB は画像用から独立した設定値で、旧画像キーだけの設定は同じ色を引き継ぐ。
生成時の config と表示中の `poll_video` から main / active detached / ParkedLive へ同じ動画用値を投影する。
余白 RGB は設定値の sRGB byte code を gamma 変換せず `R / 255, G / 255, B / 255, 1` として扱う。
`NativeVideoOutputConfig` の生成時 snapshot と独立した coalesced command で render thread へ渡し、
App は mounted main / active detached / ParkedLive の各 current player を既存 `poll_video` mount 内で
同期する。同色は output-local atomic で除外し、render thread の clear / Present を毎 frame 発生させない。
純音声と動画の音声モードは birth / live sync の両方で黒を渡す。

```
decoder の BGRA frame
  ├─ 補正なし ─────────────────────────────┐
  └─ 色調 / Creative LUT → source 解像度 RT ┤
                                               ├─ 物理 1:1 → 既存 direct copy
                                               └─ 表示寸法へ resolve
                                                   ├─ 標準: Lanczos3
                                                   ├─ シャープ: 拡大 NIS / 縮小 Lanczos3
                                                   ├─ ニアレスト: 拡大 nearest / 縮小 Lanczos3
                                                   └─ アニメ塗り: 拡大 Anime4K / 縮小 Lanczos3
```

grade の identity path は source texture を resolve へ直接渡すので余分な copy を増やさない。
縮小 Lanczos3 のなめらかさは静止画設定と分け、動画専用値を使う。Phase A の shader は render
pipeline 作成時にすべて compile する。設定変更は renderer の `PresenterSourceState` が
`SourceVideoScaleState` (`Idle / AwaitingFrame / Preparing / Prepared`) として最新1件を所有する。
identity は `(source_epoch, request revision)` で、frame が無ければ保持し、表示可能になった時点の
source geometry と target 寸法で resource を準備する。準備、選択の適用、その frame の present は
同じ render-thread unit で行い、成功後にだけ `VideoScaleSettingsCommitted` を App へ送る。App は
その通知で永続化とキー toast を行う。一時停止中は保持中の Visible frame を同じ経路で1回再提示する。
hidden presenter は present せず desired state を保持し、再表示時の held frame に適用する。

prepared signature は source epoch / request revision、source frame geometry、導出済み target 寸法と
content、filter、縮小なめらかさ、Anime4K variant、grade の resource 条件だけを比較する。適用自身が
変える `current_surface_*` と resize 遷移状態は比較しない。geometry event は prepared resource を
無効化して desired selection を保持し、新 geometry で再評価する。`SwitchSource` は source-owned
state と presenter 側 prepared resource の両方を破棄し、command と App event の source-epoch gate
も旧 source の request / 成功通知を棄却する。App を往復する `Prepared -> Commit` command は無い。

**presenter の shader は全部 build 時に SM5 bytecode 化する。** grade / resample (Lanczos3・
nearest) の手書き HLSL は [src/video/native_presenter/shaders/](../src/video/native_presenter/shaders/)、
NIS と Anime4K は WGSL を Naga で HLSL へ変換したものを、いずれも Windows SDK FXC で
`.cso` にして `include_bytes!` する。runtime は `CreatePixelShader` に bytecode を渡すだけで、
`D3DCompile` を呼ばない。render core は動画を開くたびと **placement 切替 (F12) のたび**に
作り直されるので、runtime compile はそのまま体感遅延になる。NIS の pixel shader 1 本で
実測 2.1 秒あり、F12 往復に約 4.5 秒を足していた (backlog §1.122)。runtime 側で
`D3DCompile` を復活させないこと。

Anime4K は B1 が GLSL の `//!SAVE` / `//!BIND` から生成した variant topology と WGSL を正本にする。runtime は全67 shader object を pipeline 作成時に bytecode から
ロードし、選択した1 variant 分だけ source-resolution `RGBA16Float` intermediate を適用準備で
確保する。候補の確保が全部成功し、その選択での present が成功した後だけ旧 variant の中間画像を
解放する。各 pass の入力と順番は生成 topology 駆動で、vertex stage は
Naga 生成 `vs_main` ではなく NIS と同じ native D3D fullscreen vertex shader を使う。動画は
whole frame 処理なので `process_origin = 0` とし、orientation は最終 resolve の inverse mapping
で正規化する。

Anime4K を初めて選ぶと、同じ adapter の低優先度offscreen deviceを専用workerに作り、
S / L / UL × 540p / 1080p の6点を GPU timestamp で測る。再生render threadは待たず、現在の
標準表示と再生位置を維持する。結果は adapter LUID・driver version等と一緒に永続化し、
一致するGPUだけで再利用する。M / VL は演算量で内挿し、動画fpsの20 / 40 / 60%予算、
総画素数1920×1080以下、報告VRAMの25%以内を満たす最大variantを1動画につき選ぶ。
同じ動画の再生中に負荷を監視して自動昇降格はせず、利用者の予算変更・再測定だけが再選択する。
最小Sも時間またはVRAM予算に入らない場合や測定失敗時は、typed reasonをperfへ出して標準表示へ
退避する。source切替では前動画のvariantを流用せず、次の寸法とfpsが確定するまで標準表示に戻す。

resize 中は現在の surface を維持し、最後の geometry sample から 150ms 変化がない settled edge
で 1 回だけ新寸法へ交換する。この区間は失敗 retry ではなく、終了通知を持たない複数種の Windows
resize stream を一つの state transition に畳む境界である。表示寸法が長辺 8192px または総画素数
16,777,216px を超える場合と、pipeline / intermediate / display swap chain / backbuffer の作成失敗は
typed fallback として perf へ理由・累積件数を出し、その要求では legacy OS path を使う。
Stage 4 (2026-07-29) 以降、HWND owner と GPU work は別 thread である。
`native-video-window-pump` は全 placement の create/message dispatch/mutate/destroy と typed
window-host reducer だけを所有し、GPU ack や render join を同期 wait しない。
`native-video-render` は D3D/DXGI/DComp、overlay GPU resource、frame selection/present を所有し、
USER32 read/mutation は行わない。pump が採取する幾何 cursor 座標 / focus / capture snapshot、
source-stamped mouse ownership event と、render が返す focus / IME / cursor policy intent だけで
接続する。cursor auto-hide の状態と `SetCursor` 書き込みは pump が所有する。

native egui overlay の wgpu stack は [overlay_gpu.rs](../src/video/native_presenter/overlay_gpu.rs) の
process-owned `OverlayGpuService` が所有する。`OnceLock` が保持するのは device そのものではなく、
共有 `Instance` と replaceable な `DeviceEpoch` cache を持つ service である。

```
OverlayGpuService (process lifetime)
├─ wgpu::Instance
└─ Mutex<Vec<Arc<DeviceEpoch>>>
   └─ generation / Adapter / Device / Queue / RwLock gate / loss latch

NativeEguiOverlay (window lifetime)
└─ Surface / egui_wgpu::Renderer / egui::Context / DComp visual・target lease / UI state
```

overlay 作成は共有 Instance から対象 DComp visual の Surface を先に作り、loss 未確定かつ
`Adapter::is_surface_supported` が true の epoch を再利用する。無ければその Surface を
`compatible_surface` にして Adapter / Device / Queue を 1 組作る。通常は epoch 1 個で、
複数 GPU の genuinely incompatible な Surface または device loss 後だけ後続 epoch が増える。
cache の強参照は最後の presenter が閉じても維持し、Surface / Renderer / Context だけを窓と一緒に
破棄する。動画 present 用 D3D11 device と immediate context は従来どおり presenter ごとであり、
この service へ統合しない。

gate の理由は「動画を同時に複数再生するから」**ではない**。mIV の生きているメディア session は常に 1 つで
([`close_parked_live_media_windows_for_new_media`](../src/app.rs))、F12 placement switch も新旧 presenter を
同じ `native-video-render` thread 上で直列に扱う。重なり得るのは **teardown** だけで、
`Drop for NativeVideoOutput` が render thread の join を待たず別 thread へ逃すため、
旧 render thread の submit と新 thread の configure が重なり得る。overlay ごとに Device を
持っていた頃は無害だったが、共有したことで初めて問題になる。このため epoch の RwLock gate は
`Surface::configure` 全体を write lock、`update_texture` から `update_buffers`、
`get_current_texture`、`queue.submit`、`SurfaceTexture::present` までを read lock にする。
`egui::Context::run`、texture delta を作る font atlas の CPU 処理、tessellation は gate 外。
実際に競合するかは perf の `gate_wait_ms` で見る (通常は 0ms 近傍のはず)。

Device 作成直後に device-lost callback を登録する。callback は自 epoch generation と一致する
一方向 latch を立てるだけで、wgpu 呼び出し、再作成、retry、ログを行わない。新しい overlay は
latched epoch を選ばず fresh epoch を作る。既存 overlay は dead epoch を持ち続け、次の draw で
terminal error を返して従来どおり presenter を停止する。`SurfaceError::Lost / Outdated / Timeout`
は surface / swapchain 条件として epoch を invalidate せず、`Other` も callback latch が立った場合だけ
device loss と診断する。旧 generation の遅い callback は successor の latch と一致しない。

I1のadapter診断はperf有効時だけepoch生成時にキャッシュする。wgpu DX12の実deviceを
`Device::as_hal`のborrow guard内で読み、`raw_device().GetAdapterLuid()`のscalar値だけを保持する。
adapterのname/vendor/device/backend等も併記するが、名称の一致だけでD3D11との同一性を判定しない。
診断値はdevice選択・gate・loss callbackの方針に影響せず、照会不能はunknownと理由を記録する。

I1の定常診断は`native_diagnostics.rs`が既存pump/render ownerごとに保持する。
perf有効時だけoutput IDを割り当て、window epoch/target role/ownerと、各snapshotの
observed_us/revisionで相関する。時刻原点は`perf::program_start()`。source epoch/device generation/
surface revision等はそのownerが観測したsampleへ記録し、別threadのsnapshotを同時点とみなさない。
固定counterとscalar snapshotを既存出口で約1秒ごとに集約し、区間ごとの詳細は最大8件、
以後は種別別のtotal/omitted/first/lastを残す。既存処理が止まれば記録も止まり、次の起床・退役で
区間を送る。OFFではsample closure・追加時計・monitor/adapter query・JSON化を行わず、
新しい診断thread/tick・同期I/O・共有診断mutex・flush完了待ちは追加しない。
負荷改善や点滅解消の実測結果は未確定であり、測定とjournal欠落/詳細省略を区別する。

A1の`video_transform`はsurface交換とgeometry-only更新の両方で、同じ
`commit_video_visual_transform`が算出して実COM操作へ渡した行列・target・surface revisionを
Commit成功後に記録する。交換予定のsurface寸法/SAR/orientationを使い、失敗時は前の適用済み
snapshotを保つ。通常frameでgeometry更新が省略されても、交換後の診断値が旧行列に残らない。
上下バー・左右panel・stripの描画rectはpaint時の値を最終logical output/batchへ渡し、
`drawn_rects`へHUD client物理px（pppを乗じた4辺）で記録する。描かなかった部位はfalse。
logical passとeguiの再passごとに初期化し、中間passの矩形を最終非表示へ残さない。
drag中に全面へ拡張するpumpの入力regionは描画矩形の代用にしない。perf OFFでは新しい
rect採取を無効にし、固定table/field/詳細8件の上限・既存非同期配送を維持する。

`VideoPlayer::tick(ctx)` は再生制御 / 意味的 deadline / ホバーサムネイル要求を扱う。
フレームの実体描画は native presenter 内のスレッドが行うため、native 経路では
フレームレート cadence を返さない。`ctx` は player ごとの `VideoUiWake` に一度結び、
decoder / audio / native-window / thumbnail worker が状態を publish したとき
`request_repaint_of(ViewportId::ROOT)` で UI を起こすために使う。時間でしか決まらない処理は
stuck seek (1200ms)、EOF drain (観測残量の消費時刻 + quiet 48ms)、既知の再生末尾、
user seek coalesce (250ms)、open 進捗 HUD (50ms) の最短 one-shot だけを返す。
準備済み・一時停止中の native 動画は periodic repaint を返さない。

### NativeVideoPlacement と detached viewer

native presenter の表示先は `NativeVideoPlacement` を正本にする。
detached host の通常配置・F11 restore は runtime が物理外枠座標で所有し、HWND 登録時に
`detached_window_geometry` で適用する。builder の位置・寸法は生成前の仮配置に限る。
配置の適用だけでは Hidden host を見せず、最大化を含む可視化は既存の表示 commit が行う。
F11・終了・再作成や park の判断時は HWND を読み直し、通常 frame の egui 観測は変更通知として扱う。
判断時・通常観測の最大化状態は未処理の app command を優先し、無ければ HWND の状態を使う。
pending は OS の一致、次の root 出力の入力 hook、または backend の close 通知入口（出力処理後、対象 host のみ）で解除する。

- `MainWindowChild`: main HWND の child window。メインウィンドウ内に表示する。
- `FullscreenBorderless`: monitor rect 全体の borderless presenter。fullscreen 専用 HUD overlay HWND、
  fullscreen backdrop、VST owner 同期の対象。
- `DetachedViewerChild`: egui detached viewer viewport の child window。画像 / PDF / ZIP画像と
  同じ top-level host を維持し、その client rect 全体へ native presenter を重ねる。
- `DetachedWindow`: 旧 detached 動画 top-level 用の placement。通常経路では使わず、detached
  viewer host が捕捉できるまで動画 open / placement switch を保留する。

F12 の detached mode 切替や表示中動画の host migration は
`NativeVideoOutputCommand::SwitchPlacement` で行う。decoder / audio / clock は保持し、
`NativeWindowHost` + `NativeRenderCore` target だけを作り直して `PlacementSwitched` / `PlacementSwitchFailed`
を App へ返す。旧 `SwitchWindowMode(bool)` / `WindowModeSwitched` は互換経路として残すが、
新規の判断は `NativeVideoPlacement` に寄せる。

detached 動画では fullscreen 専用 HUD overlay HWND を作らず、通常 presenter HWND 側の
egui overlay path を使う。別ウィンドウの `WM_CLOSE` は egui detached viewport 側で扱い、
Esc / Enter と同じく `close_fullscreen()` で viewer session を終了する。native child 側の
キー入力は App へ転送し、動画操作 / session close / F12 切替を同じ keymap 経路に通す。

メインウィンドウでフォルダ移動や別フォルダ open が発生しても、表示中 detached 動画は
viewer context registry の window binding を保ったまま main から独立した context へ promote して
保持する。この状態では動画の `fs_cache` / `fullscreen_idx` / `items` はその context が正本になるため、
`poll_video()` は registry transaction で context を mount した
`update_active_detached_viewer_context()` 内で走らせる。
同時に main context 側の `poll_video()` は抑止し、native presenter のイベントや source
swap pending を detached 動画ではない `fullscreen_idx` で処理しないようにする。

### 音声トラックの選択と記憶

利用者が明示した音声トラックは `settings.db` の `video_audio_track_choices` に正規化 path ごとに保持する。
保存する `SavedAudioTrackChoice` は stream index、codec、任意の language / channels / title を持ち、
demux は列挙済みトラックとの一致を確認してから初期 `AudioSetup` を開く。一致しない場合は既定トラック、
一致したトラックの setup が失敗した場合は既定で開き直し、App が 1 回通知する。
この通知は demux の `VideoInfo.open_notice` から `VideoPlayer` が受け取り、音声出力
device の起動に失敗して selection lane を受け取れない場合も App へ 1 回渡す。
動画と Remote headless は `build_video_player_for_open`、音声ファイルと音楽ビューは
`build_audio_player_for_open` から共通の in-memory lookup を使う。切り替え要求の世代が
`applied` に確定したときに App が収穫し、close / evict / source swap / teardown では
再生位置の保存単位に未収穫の選択を載せる。再生位置が EOF 等で消えても選択は残る。
環境設定の「保存済み位置の管理」はクリア操作の有無を編集意図として保持する。クリアせず
OK ならダイアログ表示中に更新された再生位置と、確定・削除・リネームされた選択を
live Settings から引き継ぎ、
クリアして OK なら再生位置と選択の両方を消す。

### 右ドラッグ・リング案内の変更通知 (§1.1060)

picker / guide の送信済み値は context 所有の `NativeVideoOutput` が持つ。
`set_native_ring_picker_overlay` / `set_native_ring_guide_overlay` は値が同じなら送信せず false、
変更を送信したら true を返す。App はこの結果が true のときだけ HUD と ROOT の再描画を要求する。
ParkedLive の毎 frame poll でも None→None・同じ Some は送らず、Some→None は必ず送って古い案内を消す。
履歴は output とともに mount / park / take / attach を移動し、新 output は None から始まる。
同じ output 内で presenter を再生成する placement 変更では、受信した案内の render-local snapshot を
初回 overlay tick 前に戻す。source switch は同じ output の案内を保持する。
presenter 側にも既存の同値比較があるが、これは描画矩形と dirty の管理であり、送信前の変更通知の代わりにはならない。
実装・棚卸し・検証待ちは [detached 計画 §11](detached-rework-plan.md#11-リワーク外からの変更記録) を参照。

### HUD overlay HWND (v0.9.0+ 後期 — CP1-8 で導入)

通常動画の上部バーは × の左に「…」(その他の機能) を置き、デインターレースの
自動 / 常に有効 / 無効を再生中・一時停止中に切り替えられる (§1.105 / §1.660)。
「別ウィンドウ表示」行には現在の ON / OFF と `ToggleDetachedViewerMode` の先頭 chord を表示し、
別ウィンドウ内も同じ `App::toggle_detached_viewer_mode()` へ合流する (§1.830)。
command / event は source epoch と所有 context の既存経路を通り、ParkedLive では活性化要求だけになる。
音声のみシェル・タイル一覧・移動プレビューでは表示しない。popup の実描画 rect は HUD
region に加え、表示中は HUD を維持し、source 切り替え・タイル入場で閉じる。
鍵の描画・hit rect は「…」の有無を受け取る共通配置計算を使う。

モードは `VideoPlayer` が所有する `Arc<DeinterlaceControl>` の現在値 (atomic) と open 時の
値だけで表す。手動表示は両者の差から導出し、全体設定やファイル別データへ保存しない。
新しい player はその時点の `settings.video_deinterlace` を使う。HUD metadata は info の有無に
かかわらず player の現在値を読み、情報表示は変更中だけ「手動: 」を付ける。
`SetDeinterlaceMode` は音声トラック選択と同じ source epoch / 所有 context のイベント経路を通る。
ParkedLive では従来の HUD クリックと同じく活性化要求だけになり、音声のみシェルでは拒否する。

player の setter が値変更と表示更新の seek をまとめ、音声トラック変更と共通の位置解決
(保留中・未表示の seek target 優先、frame-step 中は表示 PTS) と再生 intent を使う。
DSP 取得中の内部 pause は停止意図として扱わず、同じ共通解決で handoff が保持する要求位置・再生要求を使う。
EOF 停止中は値だけ変更し、次の再生・seek から反映する。decoder は各フレームで現在値を読み、
変更時は bwdif と失敗 latch を破棄し Pending / Inactive へ戻す。Auto/On が必要な HW frame は
従来どおり CPU download + bwdif を使う。開き直す方式は source swap による zoom・seek strip・
resume・音声選択等への副作用が増えるため採用せず、既存 seek と filter 再生成へ集約した。

bwdif の先読みを維持するため、frame-step は filter 出力 PTS で選別し、出力 time base を
入力 time base へ換算する (§1.661)。demux 終端では codec の残りを出してから filter へ EOF を送り、
末尾も通常の CPU 出力経路へ流す。seek・SW decoder 再オープン・モード変更での filter 破棄は
drain しない。失敗時は既存のログ・失敗表示とし、新しい回復処理は設けない。
Auto + stream interlaced hint の graph は frame flag によらず `deint=all` とし、混在 flag でも
先読みを保持する。HW download 後も PTS と field flags を copy して filter に渡す。
末尾の処理中や native source queue にフレームが残る間の EOF 先行を防ぐため、clock 所有の
seek 世代付き `VideoEos` は Decoding → Decoded (全 enqueue 後) → Complete (出力消費後) を共有する。
native / hidden / headless / 非 native の consumer が channel・保持 queue・当 pass の処理完了を確認し、
既存 UI wake で通知する。player の EOF / loop は映像があれば Complete を要求し、seek は同じ
世代更新境界で reset する。demux 終端の意味、音声 tail と出力 quiet の既存条件は維持する。

複数の再生可能な音声トラックがある動画では、下部 HUD の速度とミュートの間に
「音声 N」ボタンを置く。`N` は player の `applied` の ordinal。popup の行ラベルは
`src/video/audio_track_ui.rs` が音声モード HUD と共有し、`NativeOverlayMetadata` は
ラベル・stream index・現在行・導出状態を render thread へ渡す。popup の実描画 rect は
`compute_hud_regions` が `SetWindowRgn` に渡す領域にも追加し、開いている間は HUD を
表示し続ける。幅が足りないときは Full / NoCapture ではボタンを残し、NoMarkers から隠す。

音声モード HUD でも左右クラスタが重なる幅ではボタンを隠す。popup は viewport 内に収め、
多数の行は popup 上のホイールでスクロールする。長い行は hover で全文を確認できる。
native HUD はソース切り替え時に popup のスクロール位置も破棄し、再オープン時は現在行を表示する。
音声モードでは音声・速度 popup がホイールを消費してから Ctrl+ホイールによる Row 秒数変更を処理する。
Row 操作はキー処理が従来のホイール位置まで到達したフレームに限り、TextEdit・IME 入力中や
ブックマーク／Norm モーダル中には行わない。
選択イベントは source epoch 検査を通過した後、現在 player の stream index を確認して
App の Norm owner 経由で `VideoPlayer::select_audio_track` に届く。ParkedLive では
この HUD クリックは操作を実行せず窓の活性化要求になる。音声 VST シェル中は音源操作として許可する。
右パネルの「音声」は `applied` のトラック情報を表示し、ビットレートはそのトラックが
open 時に開いた stream と同じ場合に限って添える。2 本以上なら本数も表示する。
音声 lane を作れず selection が無い場合は選択ボタンを隠し、右パネルには従来の
codec / bitrate metadata を表示する。

VST3 プラグイン GUI がフルスクリーン動画再生中も最前面に維持されるため (= 動画を見ながら EQ
カーブを調整する用途)、以前は **VST GUI が presenter HWND の owned + TOPMOST** になっていた。
Windows の owner rule (= owned は owner より常に手前) で、presenter HWND の DComp tree に
描画された HUD バー / シークバー / hover thumbnail は VST GUI の裏に潜る regression を抱えていた。

**解決策**: HUD overlay を独立 top-level HWND `HudOverlayWindow` (`src/video/native_window_host/hud_window.rs`)
として presenter HWND と同じ owner (= presenter HWND 自身) の sibling 配置にし、VST GUI と
並ぶ z-order group に入れる。両方 `WS_EX_TOPMOST`、HUD を後勝ちで `HWND_TOPMOST` に再アサート
することで VST より前に出す。

```
[Fullscreen presenter HWND]                  [HUD overlay HWND]
  ├─ DComp: background visual                  ├─ owner = presenter (sibling of VST GUI)
  ├─ DComp: video swap chain visual            ├─ WS_EX_TOPMOST | NOACTIVATE
  └─ wndproc: key/IME 入力 (presenter focus)   ├─ SetWindowRgn(実 UI rect だけ)
                                                ├─ wndproc: mouse (region 内のみ)
[VST GUI HWND] (= bridge process が host)      └─ DComp: egui overlay visual (CP4 で移植)
  └─ owner = presenter, WS_EX_TOPMOST                ↑ HWND owner は NativeWindowHost、
                                                       HUD DComp target は NativeRenderCore で保持
最終 z-order (上から):
  HUD overlay HWND (= bars / interactive UI / hover thumbnail)
  VST GUI HWND (= EQ ノブ等)
  Fullscreen presenter HWND (= video frame + background)
```

**入力 3 層化**:

§1.1371: 共通の動画窓処理は Alt (左右を含む)・F10 の `WM_KEYUP` / `WM_SYSKEYUP` を、`KeyUp` 転送後に処理済みとする。
winit が自分のメニュー無しの窓でする扱いにそろえる。既定処理が最外窓へ `SC_KEYMENU` を送ることは Microsoft の `WM_SYSKEYUP` の説明にある。それで本体の UI スレッドが
メニューループに入ったままになったという部分は推定 (サブ PC2 の Claude が v6.7.0 で見た記録の menu owner が本体の窓だったことと合う)。配置で分けない (K1・K5)。
Shift+F10 の割り当ては押した時に動くので変わらない。動画の窓も本体の窓も `WM_CONTEXTMENU` は使っていない。
`WM_SYSKEYDOWN` (Alt+F4)・`WM_SYSCHAR` (Alt+Space)・IME・他の key-up・HUD の処理は維持する。

動画の native メニューが `Canceled` で戻った場合、`TrackPopupMenuEx` の呼出直前から戻った直後までの `GetTickCount` を結果の `shown_ticks` で返す。組み立て・Shell 問い合わせ・後片付けを範囲に含めず、表示せず取り消した結果には範囲を付けない。左押下の `GetMessageTime` が両端を含む範囲内なら捨てる（32 bit の折り返し対応、§1.1335）。閉じた直後の同じ tick の押下は区別しない。物理ボタン状態・処理時点の経過時間には依存しない。
`NativeVideoPrimaryPressUse` は「直前の左押下を普通の押下として受け取った (`Idle`)／取り消したメニューの tick 範囲 (`CanceledMenu`)／直前の左押下は他の役目、またはこの出力ではまだ左押下を受け取っていない (`Spent`)」の一つを持つ。初期値と出力破棄後の値は `Default::default()` の `Spent` とし、開くのに使った押しの組の 2 打目を数えない。左押下を一つの判定へ渡し、範囲内なら、または `Spent` で OS の `double_click` なら、押下を捨てて `Spent` に進める。範囲より前の押下は通常のクリックとして離しまで数え、範囲は残す。組み立て中の古い押下が先に届いても、後から届くメニュー閉鎖の押下を判定できるようにするためで、前後は符号付きの32 bit折り返し差で判断する。範囲より後の押下・時刻なしの押下は `Idle` に戻して通常処理へ渡す。前面化の `MouseActivationEaten`、ParkedLive の左押下、egui 代替メニューを閉じた左押下、右ドラッグの取り消しに使った左押下も同じ状態を進める。1 打目が再生なら 2 打目も数え、組でない次の押下は最初から効く（§1.1292、K1・K5）。範囲を持つ押下判定だけ `[native-video] menu dismiss press: time=.. opened=.. closed=.. spent=..` を一行記録し、通常のクリックでは記録しない。
対応する離しは押下記録が無いため再生・ズーム・パノラマ操作を起こさない。状態は `MouseLeave` では消さず、出力破棄では消す。同じ出力の復帰・移譲では保持し、兄弟 context の開閉では変えない。復帰要求・右ドラッグ取消・Remote の受付は変えない。

overlay は `handle_window_events` で batch の outcome を確定する際、左押下を順番に見て「直前の左押下を App へ送ったか」を batch をまたいで保持する。送っていなければ OS の組の 2 打目も `OverlayRegion` として送らない。領域が消えてもこの判定を保ち、組でない押下は現在の routing に従う。離し・移動・他のボタンと overlay 内の egui 入力は変えない。`MouseActivationEaten` は送ったと数えて App の `Spent` に任せる。新しい overlay は「App に任せる」から始め、開いた直後の抑止は App だけが持つ。実際の転送と smoke の `raw_forwarded` はともにこの outcome を読む。時間窓や開く入口別の印は追加せず、既存の押下の所有境界で扱う (K1・K5)。

native 出力の実破棄では `reset_native_video_input_press_state` が押下・メニュー閉鎖相関・last_move・前面復旧状態を終える。close は入口で捕捉した所有事実を渡して1回だけ呼び、同じ reader の動画→静止画ホスト交換でも出力を捨てる前に呼ぶ。同じ presenter を移譲する source swap と ParkedLive の移行・復帰では呼ばない。破棄／移譲の棚卸しは [§1.1149 設計書 §3.2](activate-click-1149-plan.md) を参照。

native の右ドラッグ取消後の右離しは、既存フィールドを型置換した `NativeVideoSecondaryPress::Consumed` が所有する。一覧の egui idle で消える抑止印には依存せず、ParkedLive の復帰をまたいでも native の右離しを消費する。通常の左押下と前面化クリックは同じ取消関数を通し、所有する player または source-swap pending 出力の ring/gesture ガイドも消す。

presenter の前面化クリック (§1.1149) は `WM_MOUSEACTIVATE` で判定する。クライアント領域の左押下だけを対象に、子窓は `GetAncestor(hwnd, GA_ROOT)` が現在の非 NULL の前面 HWND と一致しなければ捨てる (同じプロセスの別窓も含む)。トップレベルは従来どおり捨てる。捨てた事実 `MouseActivationEaten` は通常のボタンと同じ順序付き経路で送り、世代照合後は overlay の入力所有・modal・HUD の薄暗表示によらず App へ転送する。overlay の押下には変換しない。

App の通常出力と source-swap pending 出力は、所有者照合後に共通の `route_native_video_parked_live_window_input` を通す。捨てた押下と ParkedLive の通常の左押下は、単一 native 出力の古い押下記録を破棄し、同じ所有窓・`VideoFullscreen` の右ドラッグを既存経路で取り消す。ParkedLive では戻る要求へ変換し、それ以外の捨てた押下は egui fallback メニューを閉じるだけで、再生・ドラッグ開始・HUD 活動を作らない。タッチも自分のルートが前面かで合成クリック抑止と focus claim を決め、ジェスチャと受け身の入力所有は従来どおりとする。

- **Mouse**: HUD wndproc が region 内で受けて bounded event route に enqueue する。region 外は `SetWindowRgn` で
  物理的に「存在しない」領域として穴を空けているので、OS が下層 (VST or presenter) に直接 mouse を
  配送する (= クロスプロセスでも安定)。`HTTRANSPARENT` のクロスプロセス透過には頼らない。
- **Touch**: presenter / HUD の各 wndproc が `WM_POINTERDOWN` の `GetPointerType` で `PT_TOUCH` と
  確定した stream 全体だけを HWND ごとの bounded ownership set に登録し、UP / canceled flag /
  `WM_POINTERCAPTURECHANGED` まで 0 を返して所有する。type probe、followup、client 座標変換、
  終端は共通 Win32 helper を使う。`NativeVideoTouchEvent.source` が発生元を保持し、coalesce しない
  `NativeVideoWindowEvent::Touch` として pump/render の両 route へ送る。render overlay の
  `NativeTouchAdapter` は 1 つの共通 `TouchRecognizer` を使い、先頭接点だけを egui pointer emulation
  する。presenter は従来の tap zone / session-only chrome latch を維持する一方、HUD は OS が既に
  hit-test した結果を正本として `classify_tap` を通さず常に widget passthrough にする。
  HUD touch DOWN は mouse-down と同じ typed `RequestFocusClaim` を送るが、touch 用 `SetCapture` は
  呼ばない。owned touch の promoted mouse は source query が `IMDT_TOUCH` と確定した場合だけ捨てる。
- **Keyboard / IME**: HUD では受けない (`WS_EX_NOACTIVATE` で focus を取らない)。presenter HWND の
  既存 wndproc で受けて `NativeEguiOverlay` に流す。HUD mouse-down は foreground HWND をイベントに記録し、
  pump で登録済み VST editor が前面だったと判定した場合は presenter focus 要求を出さない。
  presenter 上の touch DOWN はこの HUD 限定抑止の対象外で、editor から動画へ戻る focus 要求を維持する。
  他アプリから HUD に戻る操作でも従来どおり要求する。editor の HWND/PID 登録と bridge PID 集合は一つの不変
  snapshot として公開し、更新準備中も直前の完全な snapshot で分類する。presenter が owner の
  popup でも、未登録なら editor として扱わない。
  登録 editor は HWND と稼働中 bridge PID の両方で
  照合し、plugin popup は editor と区別する。presenter の通常復旧も同じ分類を使い、editor 前面では
  raise latch を立てず、外部アプリから戻った時の復旧は維持する。
  TextEdit を含む overlay ダイアログ表示中は、mIV が foreground に戻っているのに pump observation の
  thread focus が外れている場合も、render tick が rate-limit 付き focus intent を返し、`NativeWindowHost` が
  `claim_foreground(presenter_hwnd)` を実行して Alt+Tab 復帰後の文字入力 / Ctrl+V を回復する。
  VST ボタンを押した時だけ通常ログに HUD down/up と toggle 実行、foreground PID、editor の
  owner/可視/topmost/iconic、presenter/HUD の topmost を最大 64 行記録する。
  presenter の egui Context にも App と同じ IME input plugin を登録し、composition state を
  viewport 単位で所有する。native event queue が次の egui pass を待つ間は、plugin snapshot に
  `pending_events` を read-only 投影して Ctrl+V/C/X と Enter/Esc の gate を決め、presenter-local な
  composition bool / timestamp は持たない。IME 処理済みの `VK_PROCESSKEY` は native key
  変換で egui key にせず（Windows の winit 経路は allow_ime=true のとき Process press と対応 release を遮断）、取消時の空 preedit 補完は
  plugin の RawInput 境界へ一本化する。shortcut の抑止は今 pass の composing のみで判定し、
  Commit / Disabled 後の通常キーは直ちに通す。focus 復帰と helper 所有の次 pass 限りの retry は
  pointer 無しの key press・他 widget の focus 無し・composing または Enter / Esc press 無しを条件にする。
  初回 focus 要求用の呼び出し側 latch には retry を書き込まない。
  Backspace / Space / Enter / 矢印 / F1〜F6 / W / J/K/L/M/B/P/S などの fullscreen ショートカットは、
  overlay 内のボタン focus が残っていても App 側へ転送する。ブックマーク名編集などの文字入力中だけは
  overlay 側がキーを保持し、Space を文字として入力できるようにする。
  ゲームパッドはこの HWND 入力経路を通らず App が gilrs を直接 poll するため、
  `NativeOverlayInputRouting::wants_keyboard_input` を既存の presenter→`NativeVideoOutput` event bus の
  latest-value snapshot として publish する。App のゲームパッド gate は root viewport、対象 viewer
  viewport、この snapshot を union し、3 面のどこかで文字入力中なら dispatch しない。
  コンテキストヘルプは presenter 内で開く。App 側で共有した `HelpShowContextShortcuts` の
  effective chord を KeyDown で判定し、既定 `?` は `Shift+VK_OEM_2` として扱う。
  `WM_CHAR` / Text はヘルプ開閉には使わず、文字入力用の egui `Event::Text` としてだけ渡す。
  ユーザーが `HelpShowContextShortcuts` を別キーや `none` に変更した場合、native presenter の
  KeyDown 判定も同じ effective chord に追従する。ヘルプ表示中は中央モーダルを優先し、
  右メタデータパネル / 左ジャンプパネルの edge-hover 表示は抑止する。

左右パネルの召喚方法は Settings の `FsSidePanelMode` を presenter overlay へ同期する。`Hover` は
左右それぞれの edge-hover 二段ラッチ、`ClickToShow` は最端の細い callout bar のクリックを使う。
360 または通常動画拡大が active の間は、この両パネル本体、callout、touch handle と scroll / text / Escape
入力 owner を同じ派生判定で一時抑止する。保存済みの open / lock / tag picker state は変更せず、mode 終了後に
同じ状態へ戻す。上部・下部 HUD はこの抑止に含めない。
右メタデータパネルは App の per-file `fs_click_info_open` を正本として presenter へ同期し、
左パネルは上段の「ジャンプ / 文字起こし / 画像補正」タブと、画像補正内の「色調 / フィルタ」タブで構成する。
文字起こしは常時タブを出し、Appの共通snapshotだけを受け取る。render threadでDB/ファイルは読まない。
古い/別trackの本文は警告とともに保持する。全文折返し一覧はmusicと同じrendererで、可視行だけをlayoutし、
Fenwick高さ索引を使う。再生中の行へ自動送りし、手動scrollで停止、再生位置へ戻る操作で再開する。
このfollow/scrollはtab・panelの閉鎖/source変更で破棄する一時状態で、設定へは保存しない。
右metadataにも同snapshotから文字起こしの状態1行を表示する。
ジャンプの開閉と選択中タブは presenter-local な session 状態、色調と Creative LUT の値は
viewer-wide な `Settings::video_adjustments` を正本とする。画像補正パネル末尾には動画専用の
10 個の保存スロットを読込行 / 保存行で表示する。スロット内容は App 側の
`Settings::video_preset_slots` が正本で、presenter へは `VideoGradeSnapshot` で名前だけを同期するため、
render thread は設定 I/O を行わない。パネル操作は `NativeOverlayCommand` →
`NativeVideoOutputEvent` で App に戻し、保存または読込後に最新の補正値とスロット名を再同期する。
`VideoAdjustSlot1..10` の既定 `Ctrl+1〜9` / `Ctrl+0` は映像が見えている間だけ読込を行う。
presenter が隠れた通常の動画→音声モードでは発火させないが、VST GUI 表示のため presenter を
un-hide して映像が出ている間は発火させる。新しい動画への source swap では左を presenter 内で閉じ、
右も App から false を同期する。
右メタデータパネルには鍵ボタンを置き、静止画と**同じ viewer context 状態**
(`FullscreenInfoPanelState::locked`) を切り替える。固定中は召喚方法によらず出したままにし、
映像へ重ねずに右へパネル幅の領域を確保する。確保量は `native_metadata_panel_rect` と同じ規則で
`video_right_panel_reserved_points` が返し、`compute_video_visual_target_rect` が固定バーと
同じ順で除外する (compact は残りの領域に対して 1/4 を取る)。`video_content_rect_points` にも
同じ量を渡し、切替中のプレビューだけがパネルの下へ潜らないようにする。**場所を占めるかは
`right_panel_reserves_space` (= 固定中かつ `right_panel_visible`) が唯一の答えを出す** —
ヘルプ / 360 / 通常動画拡大 / 外部ドラッグ / VST / メタデータ無し / 速度ポップアップでは占めない
(占めると右に空白の帯だけが残る)。シークプレビュー中は、有効な左右の固定パネルの可視性・予約・映像の矩形を保つ
([§1.1253](video-scrub-keeps-panels-1253-plan.md))。固定していない欄は従来どおり消える。
見本は既存の操作バーの Area に描き、ダイアログ・一覧・メニューがない間だけ、表示中のストリップ、操作バーの順に前へ出す。
見本が消えたら、固定した欄を前へ戻す (以前は欄が出直すときに前へ出ていた)。
固定かつ可視の欄と見本が重なる部分は、ピン・しおりより先に左右別のクリック・ドラッグ判定を登録し、下の欄や動画へ抜かさない。
ホイールは実描画の見本の矩形、および `layer_id_at` がストリップの層を返す位置では欄へ送らず、従来の動画・ストリップの経路へ渡す。
§1.1318: `NativeEguiOverlayState::side_panel_rects` が解決済みストリップ高を除いた左右の矩形を描画・クリック・ホイール・HUD入力範囲へ渡す (最低高さ優先)。ホバー開始と現在章の帯は、最低高さを含まない `side_panel_bottom_inset` から求める。詳細: [backlog §1.1318](next-release-backlog.md)。
§1.1318 追補: ホバー維持だけは `side_panel_hover_sustain_rects` がv6.6.0の範囲 (ストリップ高を引かない欄矩形＋既存の余白) を返し、欄からストリップへ移動中の表示を保つ。HUD自体の220pt・タッチ・固定の規則は変えず、低い窓でも欄なしなら従来の範囲で隠れる。
固定の lifecycle (ファイル移動で維持、フルスクリーン退出で
解除、window ごとに独立) は静止画と共通で、
[fullscreen-side-panel-mode-plan.md §6.6](fullscreen-side-panel-mode-plan.md) を正本とする。
callout は実際にクリックする UI なので、表示中の bar rect だけを HUD region に含める。
動画↔音声モードの遷移も左右パネルの session 境界として扱い、presenter の左ジャンプ状態と
音楽ビューの左ブックマーク状態を両方閉じる。同じファイル内の遷移では右状態を保持するが、
ファイル移動とフルスクリーン退出では閉じ、Settings へ保存しない。
ClickToShow の左右パネルには明示的な × を置き、callout 矢印は開状態で外向きへ反転する。
VST3 パネル表示中は callout を描画せず、HUD region にも含めない。

上部情報バーの固定状態は動画専用の `video_top_bar_locked`、動画下部は永続化用の
`video_seek_bar_locked` / `video_seek_strip_locked` を Settings の正本とする。下部の変更経路は
静止画とも共有する `BottomBarLock::{None, BarOnly, BarAndStrip}` に復元してから App → native command → presenter →
overlay / layout まで同期し、「バー非固定 + ストリップ固定」を実行時の型で表現しない。
既定の固定なしは従来の上下端 hover と touch chrome latch による自動表示を維持する。
上部だけを固定しても下部は固定されず、
上端を実際に hover した場合と左右パネル表示中だけは、従来どおり下部も連動表示する。
静止画の `fullscreen_top_bar_locked` / `fullscreen_seek_bar_locked` とは設定を共有しない。

固定したバーは映像へ重ねず、`compute_video_visual_transform` の target 矩形から上部 54pt / 下部
64pt と `fullscreen_fixed_bar_gap_px` の共通余白を除外し、残った領域へ映像を letterbox fit する。
`BarAndStrip` では presenter が所有する strip の material availability が利用可能または解決中なら、
ストリップの実効高さも下部予約領域へ足す。高さは最大 / 大 / 中 / 小 / 最小の 5 段階を独立に保存し、
既定は 144 / 104 / 72 / 48 / 36 logical point、各値は解決時だけ 36..=320 に制限する。
旧 4 段階の保存名と既定の「大」は維持する。`VideoVisualLayout` は「表示中か」ではなく占めている
points を運ぶ。高さと5段階値の正本は overlay が持ち (`NativeBarLockState` で届く)、帯の矩形・
セル寸法・波形ラスタの要求・左右パネルの hover band も同じ `VideoSeekGeometry` / `SeekStripLayout`
から解決する ([video-seek-strip-plan.md](video-seek-strip-plan.md) の「全体表示と高さ」)。
下部 HUD のストリップボタンのメニューは表示・高さに加えて、シーク位置プレビューの大きさを
独立した 5 段階から選べる。高さとプレビューの各段階は保存済みの px 値を表示し、プレビュー選択は
`SetSeekPreviewSize` を `SetSeekStripHeight` と同じ source 世代・strip session 照合経路で App へ返す。
App は設定を保存し、`NativeBarLockState` で現在の presenter へ新しいプレビュー値を送る。
§1.277 の実機確認追補では、静止画の popup も動画と同じ表示行 → 高さ / プレビューの 2 列・5 行に揃えた。
両メニューの段階表記、見出し、行寸法は `src/seek_strip_menu.rs` が所有する。狭い画面では
共通の短縮表記を使い、非常に低い画面だけスクロールする。静止画の egui ScrollArea は
floating scrollbar の幅を予約し、右列の文字と操作面への重なりを防ぐ。native の描画・入力経路は維持する。
要求高さが viewport に収まらない場合は下部 controls、固定上部、strip、残余の固定 gap の順に
実効量を解き、hover で同時表示される上部 54pt と下部バーの間に strip を収める。正の領域では
notice と範囲文字も実寸に合わせて連続的に縮小・省略し、strip 本体の clip 内へ収める。0 領域では
画像・波形要求と描画を発行せず、進行中の Primary drag は保持して release を 1 回だけ処理し、
正領域へ戻れば再要求する。`Some` / `None` の変化は transform と表示解像度 surface の
準備状態を更新し、ストリップを「なし」にしたときは固定設定を保持したまま領域だけを解放する。
論理 pt と余白は native overlay の pixels-per-point で物理 px に変換する。presenter HWND は monitor
全域のままで縮めない。VST の compact と同時に有効な場合は、先に固定バーを除外し、その残りの
右上 1/4 (幅・高さを各 1/2) を compact target にする。固定解除時は除外を取り消して従来の fit に戻す。

**受動的な overlay の `Area` は、自分が描く矩形ぶんだけを占める。画面全体を確保しない。**
egui の `Area` は `interactable(false)` でも自分の矩形にウィジェットを 1 つ登録し
(sense が click から hover へ下がるだけ)、egui の hit test は「別レイヤーの手前のウィジェットに
完全に覆われたウィジェット」を捨てる。そのため画面全体を占める受動的 Area があると、その下の
HUD ボタンが表示中ずっと hover もクリックもできなくなる (実機報告 2026-08-25: 固定トグルの
トースト直後、下部バーの鍵が 1 回目のクリックで反応しない)。`native_video_toast` と
`native_video_center_status` はこの理由で実描画矩形へ縮めてある。`interactable(false)` だけでは
足りない。タイル一覧・ナビゲーションプレビュー・音量ノーマライズ blocker は意図的に全画面を
覆う面なので対象外。

各バーとシークストリップには固定状態を示す鍵ボタンを置く。鍵の形は静止画の
`ui_fullscreen::draw_icons::draw_seek_lock_icon` を共有し、native 側で同じベクター形状を複製しない。
クリックは typed overlay command で App へ戻し、下部は `BottomBarLock` の遷移で永続 bool を更新して
`save()` した後、最新の固定状態と余白を presenter へ再同期する。ストリップ鍵は右上 28pt 角、
現在の範囲表示はその左へ置き、鍵矩形は seek / drag の開始対象から除外する。wheel は鍵上でも
ストリップの範囲変更として消費する。鍵はストリップ全面の `click_and_drag` と重なるので、
egui が後勝ちでポインタを渡す規則に合わせて本体の `interact` より後に登録する。

上部・下部バーは `render_once` が算出した
`top_bar_drawn_visible` / `bottom_hud_visible` を描画後の snapshot として保持し、
`compute_hud_regions` は同じ値から HUD HWND の入力 region と z-order を組み立てる。
上下の実描画状態と、上部 hover から下部への連動は tile / navigation preview の間は抑止する。
hover / 固定状態を region 側で再計算しないため、描画されたバーだけが入力を受け、
鍵ボタンも同じ上下 bar region 内で入力を受ける。透明な上下端帯が VST editor の操作を奪う状態も
作らない。固定表示は external drag 中も維持するが、`native_touch.chrome_latched()` 自体は
変更しない。したがって固定解除後は、その時点の
touch latch または hover 入力へ直ちに戻り、固定表示だけで左右の touch handle が開くことはない。

上部バーのタイトル / 補助情報は、右から配置した各 control の実 `Response::rect` と倍率表示 rect の
union を描画時に一度集め、その左側に残る幅だけへ 1 行で layout する。収まらない文字列は実フォント幅で
末尾を省略し、残り幅がない場合は文字列だけを描かない。通常再生、音声 shell、タイル一覧、
動画切替プレビューで同じ規約を使い、control の表示条件、28pt の response / hit area、tooltip、
metadata パネルから全文を確認できる経路は変えない。

通常の動画→音声モードは native presenter を隠し、音楽ビュー側の常時表示バーを使うため、
この設定による見た目の変更はない。VST GUI の owner として audio-only native presenter を
表示する場合だけは、共有している native overlay に動画と同じ上下設定を同期する。
音声専用の重複設定は持たない。

Phase 3 Step 3h では、native touch の session-only chrome latch 中だけ左右端へ 48pt 幅の
パネルハンドルを追加した。ハンドルの描画 rect をそのまま `compute_hud_regions()` の interactive
region に含めるため、OS hit-test が HUD HWND を選び、HUD-source stream は Phase 3 Step 1 の規約どおり
幾何を再判定せず `WidgetPassthrough` になる。presenter tap zone や最寄り widget を探す resolver は
追加していない。ラッチ OFF、360 / 通常動画拡大 / VST / 中央モーダル / tile / navigation preview 中は
region も出さない。
左パネルの presenter-local open は既存 bool から `MetadataPanelOpenState` へ置き換え、App-owned の
右パネルと同じく pointer / touch owner を区別する。開いた側のハンドルだけを消し、反対側は残す。
touch owner がある状態で通常表示の presenter 面をタップした場合は左右の touch-owned state を閉じ、
その `SeekRelative` / `ToggleChrome` command を破棄する。360 / 通常動画拡大中は hidden owner を閉じず、
同じ command を動画操作へ通す。mouse hover latch は保持するが、motion view 中は panel / callout の
可視判定と region に反映しない。

**Region 計算とアクティベーション検出**:

`NativeEguiOverlay::compute_hud_regions` が egui run 末尾で表示中の各 UI 要素の rect を集めて返す
(= 上 hover bar / 下 HUD / right panel / jump panel / touch panel handle / ClickToShow callout / VST3 panel / speed popup / 360 投影方式 popup / bookmark editor /
normalize blocker / tile overlay / seek hover thumbnail / checkmark)。**activation zone** (= bar
非表示時の hover 検出範囲、画面上下端の帯) は region に **含めない** — 含めると bar 非表示時に VST の
ノブが上下端と重なったとき入力を奪うため。

bar の hover 表示は pump の 8ms latest observation を render が **50ms 周期で評価**
(`cursor_polling_tick`) して代替する。pump の input ownership が local で、幾何 cursor 座標も
presenter HWND client rect 内なら synthetic `MouseMove` を `push_native_event` に流し、
activation zone 内なら HUD raise burst をエンキューする (= VST 手動クリックで HUD が裏に回ったあとの
復帰経路)。

**全画面 overlay region の foreground ガード**: navigation preview (動画→動画 swap 中の
プレビュー) と tile overlay は `compute_hud_regions` で HUD HWND の region を**全画面**にする
(= 黒背景プレビュー / tile grid を HUD HWND 全面に描くため)。HUD HWND は `WS_EX_TOPMOST` なので、
**mIV がバックグラウンドのまま** これが起きると前面の他アプリの上に黒い全画面が一瞬被さる
(2026-05 ユーザー報告。連続再生で EOF 自動遷移したときに顕著)。これを防ぐため
`publish_hud_regions` は、navigation preview / tile overlay が active かつ
`foreground_allows_hud_raise` (= 前面が presenter / HUD / main / VST editor か) が false の
ときに region を空に差し替える。HUD は穴のまま (= 不可視 / click-through) になり、preview / tile が
消えるか mIV が前面へ戻れば次の publish で通常 region に戻る。動画切替・SwitchSource 自体は
止めない (= 旧 presenter を閉じる normal open fallback の黒画面・背後ちらつきを再発させない)。
**カーソル auto-hide、input ownership、zero-delta `WM_MOUSEMOVE` (2026-06-06 / 2026-08-02)**:
navigation preview の全画面
region 化は passive な source swap 表示なので、カーソルの auto-hide 状態を維持したい
(= 動画→動画のキーナビ中はカーソルを隠したまま、マウス操作でだけ復帰させる、一般的な
動画プレイヤーと同じ挙動)。ところが全画面 region 化で「カーソル下の window」が presenter HWND
⇄ HUD HWND で切り替わると、OS は**位置不変 (zero-delta) の `WM_MOUSEMOVE`** を新しい window へ
届ける。`cursor_polling_tick` の synthetic move も位置不変なので、無条件に活動とみなすと
キー操作だけで auto-hide 済みカーソルが復活してしまう。一方、`GetCursorPos` →
`ScreenToClient` の幾何結果を input ownership とみなすと、同じ client rect の上に VST editor
などの別 top-level window が乗った間も presenter 所有と誤判定し、隠れた cursor の復帰経路を
閉じてしまう。2026-08-02 以降は次の pump-owned contract に統一する:

- presenter / HUD の wndproc は mouse event に `NativeVideoWindowSource` を焼き付ける。
  presenter の既存 `TrackMouseEvent` / `WM_MOUSELEAVE` と HUD の cursor 専用 leave edge を
  ownership router へ送る。HUD の generic `MouseLeave` は region 振動防止のため従来どおり
  egui へ流さず、cursor ownership edge と意味を分離する。`TrackMouseEvent` 失敗は `Unknown`。
- pump は同じ drain 内の enter 相当 move / leave / button / wheel / capture edge をすべて集約し、
  `Unknown / Presenter / Hud / CapturedPresenter / CapturedHud / ReleasedPresenter / ReleasedHud` の typed routing state を 1 回だけ
  更新する。presenter→HUD / HUD→presenter の handoff は通知順にかかわらず一時的な unowned を
  publish せず、zero-delta move では hidden 状態と activity clock を維持する。own capture は
  同じ pump thread 上の `GetCapture` で確認し、範囲外 drag も `Captured*` として所有する。
- §1.1164: 自分の `ReleaseCapture` による `WM_CAPTURECHANGED` (lParam NULL) は、
  `CaptureLost` とボタン等の後始末の後で `TrackMouseEvent(TME_LEAVE)` を張り直す。
  routing の同じ窓の候補を `ReleasedPresenter` / `ReleasedHud` にする。この状態は「捕捉を
  外した窓の上にまだカーソルがあり得るが、未確定」を表す。次の移動・target を作る押下で
  確定し、その窓の Leave / TrackingFailed / Canceled で Unknown になる。他方の窓の離脱は
  候補を消さない。候補の無い CaptureLost は候補を復活させず、edge 無しの捕捉消失は Unknown。
  `WM_CANCELMODE`、他の窓への捕捉移転 (lParam 非 NULL)、タッチ Cancel は `Canceled` で候補を
  無効化し、そこで追跡を張り直さない。張り直し失敗はログと TrackingFailed で Unknown に倒す。
- 観測 `cursor_input` は `Unknown / Released / Owned` の3値。Released は Unknown と同じく
  カーソルを書かず隠さず、外部 window の `WM_SETCURSOR` に任せる。
  polling は Owned + client rect 内だけ合成の移動と activation zone の前面化を行う。
  Owned + 外側は何もしない。Released + 内側は現ポインタを保ち、合成の移動・前面化・消去を
  行わない。非接触中の Released + 外側と Unknown (内外とも) は polling 専用の消去で pointer_pos、
  raw_hover_pos (暗転 HUD の実座標)、速度ホイールの端数を消し、PointerGone と dirty を発行する。
  HUD がある間の汎用 MouseLeave は Owned / Released なら、暗転処理や端数リセットより前に
  無視する。HUD がない経路と App への汎用 MouseLeave 転送、HUD の leave を egui へ流さない
  規則は維持する。
- §1.1247: 接触中は、最後に知ったマウスの client 物理 px と完全一致する MouseMove を、
  暗転処理・端数処理の前で無視する。比較は overlay の入口 1 か所で行い、pointer_pos から復元しない。
  最後のマウス座標を書くのは MouseMove と非接触中の polling (所有・窓の内外を問わない) だけ。
  接触の事実は NativeTouchAdapter の recognizer から読み、タッチはマウス座標を書かない。
  polling の消去は接触中も端数・raw_hover_pos を消すが、pointer_pos を保ち PointerGone を入れず、
  実際に消したときだけ dirty にする。動いたマウス・ボタン・ホイールと activation zone の戻り値は維持する。
- 解除時の窓判定にも `WindowFromPoint` / `SendMessage` の同期 hit-test を使わない。
  幾何だけでは同じ rect 上の VST editor を区別できず、同期 hit-test は過去の pump 固まりと
  同時に起きた経緯がある。OS の離脱通知なら region と z 順を OS 自身が判断できる。
  張り直した窓の上に無ければ OS が WM_MOUSELEAVE を post し、上なら次の移動を待てる。
  時間の猶予・遅延・再試行は設けない。静止したまま上にある Released は隠れず、動けば確定する。
- auto-hide reducer (`native_cursor.rs`) は routing 結果、直近 client 座標、render の cursor policy
  を単独所有する。Open / placement switch / publish 世代切替 / hide / close / host lost /
  quarantine で `Unknown` に戻し、stale epoch/generation event は採用しない。
  `Unknown` は隠す側に倒さず、window show で届く最初の zero-delta `WM_MOUSEMOVE` が local state を
  seed する。Button / Wheel と App の明示 activity は genuine activity として扱う。
- `SetCursor` は reducer が local client ownership または own capture を確定できた間だけ pump が
  実行する。ownership を失ったら Arrow を書かず、VST のノブなど外部 window の `WM_SETCURSOR`
  に任せる。cursor ownership 判定には同期 hit-test を使わず、`WindowFromPoint` /
  `SendMessage` はこの経路へ導入しない。
- presenter / HUD の `WM_SETCURSOR` は `LRESULT(1)` を返し、`DefWindowProcW` に流さない。
  native video window 内では pump-owned reducer が適用した Arrow / resize / hidden をそのまま
  維持し、window class cursor による上書きを許さない。handler 自身から `SetCursor` は呼ばないため、
  auto-hide の `SetCursor(None)` も復帰させない。

cursor ownership / icon の実機調査では `MIV_CURSOR_DEBUG=1` を付けて起動する。presenter / HUD の
`WM_SETCURSOR` / `WM_MOUSEMOVE`、egui が frame ごとに生成した cursor、pump reducer の policy と
実際の `SetCursor` 呼び出し結果が、process-wide sequence 付きの `[CURSOR-DEBUG]` 行として
`%APPDATA%\mimageviewer\logs\v2\mimageviewer.log` に出る。高頻度ログなので再現時だけ有効にする。
この環境変数は `MIV_DETACHED_WINDOW_DEBUG=1` と同じ debug retention (256MB、4 世代) も有効にする。

この事象は fullscreen 限定 (HUD HWND + `cursor_polling_tick` + 全画面 region 化が fullscreen にしか
無い) なので、window モードでは元から再現しない。

**Z-order 再アサート (HUD raise burst)**:

VST z-order 操作の各経路 (`set_all_guis_topmost` / `set_all_guis_visible_blocking` /
`set_all_guis_app_active` / `send_chain_z_order` / `show_slot_gui` / `hide_slot_gui` /
`user_hide_slot_gui` / `remove_plugin` / `disable_with_reason`) の末尾で `DspBridge::fire_hud_raise_hook`
が `AtomicBool` latest-value latch を set → App `update` が `swap(false)` → 1 件以上来てれば fullscreen 中の
`VideoPlayer::request_hud_raise()` を 1 回呼ぶ (= coalesce) → bounded render command と pump control を経て pump が
`NativeVideoOutputCommand::RaiseHudToTop` を受けて **即時/16ms/50ms の short retry burst** で
`SetWindowPos(hud, HWND_TOPMOST)` を呼ぶ (= 非同期 VST IPC の z-order 反映を確実に拾う)。
移動・サイズ変更のない HUD 自前 raise だけに `SWP_NOSENDCHANGING` を付け、自己通知による再要求を防ぐ。
HUD の `WM_WINDOWPOSCHANGING` は `SWP_NOZORDER` 付きの通知から raise を要求せず、外部の z-order 通知・VST hook・hover polling と既存の許可判定・burst は維持する。
これは不要な HUD 前面化の繰り返しの修正であり、サブモニターの点滅との因果は未確定。初回表示・再表示・配置切替での HUD 復帰は実機で確認する。

各 raise burst 直前で `foreground_allows_hud_raise` を通す (= command / event / polling のすべての
raise 経路で **allowlist 判定**):

- **許可**: foreground が `presenter HWND` / `HUD HWND` / `main HWND` のいずれか、または
  `editor_hwnds` (= 現在 visible な VST editor container HWND の snapshot) に含まれる HWND
  (`GA_ROOT` で正規化、`IsWindow` + `IsWindowVisible` で stale 排除)
- **skip**: VST plugin の右クリックメニュー / file dialog / 独自 popup (`GetLastActivePopup(editor)`
  で検出)、mIV の設定ダイアログ等の未登録 mIV HWND、別 process

mIV の UI スレッドが OS のメニューモード (`GUI_INMENUMODE` / `GUI_POPUPMENUMODE`) の間は、前面判定を通っても `try_raise_hud_to_top` だけで `raise_menu_open` を返して前面化を抑止する。
拒否した burst slot は消費し、閉じた後の次の Hover / WindowPos / VstHook 要求で通常どおり前面化する (K5: メニュー状態や保留要求を増やさない)。
region と共有する前面判定には含めない。含めると `apply_latest_visual` が全画面 overlay の region を空にし、固定 HUD まで消えてしまう。

背景クリックの VST による抑止は静止画と native 動画の両方で `DspBridge::has_visible_editor()` を使う (§1.901、未取り込み・実行未確認)。
保存トグルでなく、既存 snapshot の全登録 container HWND→PID と OS の現在の可視・非最小化を読む。
DSP inner lock・同期 IPC は入力側へ足さず、既存 foreground 判定・detached 述語/viewport と、編集画面が見えている間の抑止は維持する。
詳細は [vst3-integration.md](vst3-integration.md) の "Fullscreen focus handoff" 節を参照。

**Geometry / DPI / UI 表示倍率の同期**: presenter HWND の `WM_WINDOWPOSCHANGED` →
`GeometryChanged` event → HUD geometry要求 + overlay surface resize。HUD HWND の
`WM_DPICHANGED` → `DpiChanged` event → `set_overlay_pixels_per_point(dpi/96.0)` + HUD
`set_hud_geometry(suggested_rect)` + `resize_overlay_surface_only`。`NativeEguiOverlay` は main egui
Context の `zoom_factor` を `ui_scale` として保持し、単一の ppp 源を
`(dpi / 96.0) * ui_scale` とする。placement 切替で presenter を再生成するときは session 生成時の
値を再適用する。settings から UI 表示倍率を変更した場合は live propagation せず、ビューワモード
設定変更と同じ close 経路で active fullscreen / detached / native presenter session を閉じる。
再 open で新倍率を適用するため、短い再生中断は許容する。presenter HWND 自身
(= video transform / background) には影響させず、VST editor の別 HWND にもアプリ内倍率を掛けない。

I1ではResize / GeometryChanged / DpiChangedのgeometry要求を既存HUD ownerへ揃え、
最低1pxへ正規化したscreen pixel rectとその場の`GetWindowRect`の4辺が完全一致するときだけ
`SetWindowPos`を省く。負座標を維持し、query失敗や不一致は既存のNOACTIVATE/NOZORDER/
NOOWNERZORDERで一回適用する。前回要求/成功のcacheでは省かず、外部移動・OS clamp・
HWND再生成後の同じ要求も現在OS状態で判定する。geometry skipでppp/DPI更新やsurface resizeを
省略せず、外部監視tick・retry・新しいpending状態を追加しない。実操作後の追加queryはperf ON時だけとする。

**UI フォント / コントラストの同期**: `NativeVideoOutputConfig` → `NativeRenderConfig` は
`text_contrast` に加えて `UiFontSettings` も保持し、`NativeEguiOverlay` の独立
`egui::Context` を main UI と同じ font definitions で初期化する。フォント変更は live command を
追加せず、UI 表示倍率と同様に active presenter を閉じて再 open 時に反映する。メタデータや
パネル本文は選択フォントを使うが、動画 HUD と音声 HUD の固定 28pt ボタンに配置する `Norm`、再生速度、時刻、音量等は
`miv-hud-text` (= 無補正の既定日本語フォント) を使う。これらは既定フォント向けの固定 Y 基準と
幅を持つため、任意 UI フォントの字面を伝播させない。VST 等の固定 glyph はベクター描画のまま。

**下部 HUD のシーク目盛り**: NativeEguiOverlay はシーク行のトラック下側に、duration と
トラック論理幅から間引いた秒 / 分 / 時間の目盛りを描く。トラック → 進捗塗り → 目盛り →
timeline marker の順で描き、chapter / bookmark / pin は現行の色・高さのまま目盛りより前面へ
残す。音声 HUD も同じ目盛り生成と寸法を使い、動画と音声モードの切替で密度や見た目を変えない。

**フォールバック経路**: HUD HWND 生成失敗 / 環境変数 `MIV_HUD_OVERLAY=0` でフォールバック有効化。
従来通り egui overlay を presenter HWND の DComp tree に attach (`NativeEguiOverlay::new` の
`after_visual=Some(&video_visual)`、`dcomp_hwnd=focus_hwnd=presenter_hwnd`)。VST GUI 裏に bars が
潜る挙動になるが、CP8 以前の動作と完全等価。万が一の regression の retreat 用。

### GPU フレームの内部フロー (HW decoder 利用時)

```
FFmpeg HW decoder (D3D11VA)
    ↓
AVFrame (format = AV_PIX_FMT_D3D11、data[0]=ID3D11Texture2D*、data[1]=subresource)
    ↓
ID3D11VideoProcessor (NV12/P010 → SDR BGRA8、bicubic。現状 GPU 経路のデインターレースは未実装。Auto/On が必要なフレーム/ストリームは CPU bwdif 経路へ fallback)
    ↓
NT 共有 ID3D11Texture2D (BGRA8、KEYEDMUTEX 付き)
    ↓
ID3D11Fence::Signal (共有 fence で blit 完了通知)
    ↓
[ video_tx (bounded mpsc) で native-video-render thread へ ]
    ↓
NativeRenderCore (HWND owner の native-video-window-pump とは分離)
    ├─ ID3D11Device::OpenSharedHandle で受信 → ID3D11Texture2D
    ├─ KEYEDMUTEX 取得 + Fence Wait で同期
    ├─ OS に任せる / 物理等倍
    │    ├─ 補正なし: CopySubresourceRegion → source 解像度 swap chain
    │    └─ 色調 / Creative LUT: grade shader → source 解像度 swap chain
    └─ 標準 (非等倍)
         ├─ 補正なし: source texture を直接 resample 入力にする
         └─ 色調 / Creative LUT: grade shader → source 解像度 BGRA8 中間 RT
              → separable Lanczos3 (horizontal RGBA16F 中間 → vertical resolve)
              → 表示矩形の物理 pixel サイズの swap chain
              → Present (DComp は位置合わせ。リサイズ中だけ旧 surface を stretch)
```

動画の Creative LUT は入力変換ではない。VideoProcessor が NV12 / P010 を SDR BGRA8 にした
後段へ、明るさ・コントラスト・ガンマ・彩度・色温度・レベル補正、3D `.cube`、適用量の順で
D3D11 pixel shader を掛ける。したがってカメラ Log 素材の本来の色管理や 10-bit 精度を保証する
機能ではなく、通常再生できる映像の見た目を変えるプレビュー機能である。

`.cube` のファイル読み込みと parse は App の worker が担当し、render command には
`Arc<CubeLutParams>` と表示用選択肢だけを渡す。render thread はファイル I/O を行わない。
grade / Lanczos3 の shader object は presenter pipeline 作成時にまとめてコンパイルする。
補正がすべて既定値なら grade pass と grade 中間 RT を使わず、OS 任せ / 物理等倍では従来の
`CopySubresourceRegion` path を維持する。標準の非等倍だけ resample を実行し、補正中は grade
出力を source 解像度の中間 RT に受けてから Lanczos3 へ渡す。CPU decode 時だけ再利用可能な
BGRA8 source texture へ upload し、その後は GPU decode と同じ grade / resample pipeline を通る。
LUT table は RGBA32F 3D texture として保持する。

標準では swap chain を SAR / orientation 適用後の表示矩形へ直接解決するため、
`compute_video_visual_transform` 本体は変更せず、display-resolved content だけ 1/1・identity
として位置合わせする。window geometry の sample が続く間は現在の surface を DComp が stretch
し、最後の寸法変更から 150ms 変化がなければ render thread が settled edge を 1 回だけ消費して
surface を交換する。一時停止中は `FramePresentationState::Visible` の保持 frame を 1 回再提示する。

表示 surface / 中間 RT を作れない場合は、要求 key ごとに typed reason
(`display_size_limit_exceeded` / `resample_pipeline_unavailable` /
`resample_intermediate_creation_failed` / `grade_intermediate_creation_failed` /
`display_swap_chain_creation_failed` / `display_backbuffer_creation_failed`) を保持し、
同じ失敗を毎 frame 再試行せず OS 任せへ戻す。理由と累積件数、選択 filter、surface 交換累積は
perf event に出し、中間 RT の byte 数は VRAM trace に含める。

#### 共有テクスチャ identity (`shared_texture_gen`) — handle 値再利用への防御

`GpuVideoDevice` (アプリ全体で 1 個、全 `VideoPlayer` が `Arc` 共有) は共有出力テクスチャ
の ring (`shared_output_pool`、最大 16 枚) を持つ。動画切替で解像度が変わると
`acquire_shared_output` はサイズ違いの slot を evict (`CloseHandle`) し、新サイズの slot を
`CreateSharedHandle` で作る。このとき **OS は解放直後の NT shared handle 値を新 slot へ
再利用しうる**。

native presenter は開いた共有テクスチャを `shared_texture_cache` にキャッシュするが、
これを **handle 値だけでキーにすると、handle 値が再利用されたとき前動画のテクスチャを
stale なまま返してしまう** (= 動画切替直後に前動画のフレームが 1 枚混入する。2026-05-15
ユーザー報告)。

対策として `SharedOutputSlot` に **プロセス内ユニーク・単調増加の `texture_gen`** を持たせ、
`BlitOutput` → `D3d11Frame.shared_texture_gen` → presenter まで運び、`shared_texture_cache`
のキーを `(handle 値, shared_texture_gen)` の組にする。handle 値が再利用されても
`texture_gen` が必ず異なるので、別エントリとして開き直す。これは `fence` 側の `fence_gen`
(同じ handle 値再利用問題への既存対策) と完全に同じ思想。

#### native output の最新フレーム所有 (`FramePresentationState`)

`run_native_video_output` は最近のフレームを native output context 内の単一 typed state で
所有する。

- `Empty`: 再利用できるフレームがない
- `Hidden { frame }`: presenter 非表示中に保持する最新フレーム。grade 変更では再提示しない
- `Visible { frame, fence }`: 最後に表示した再提示可能なフレーム。`fence` は別フレームへ
  置換されて retire へ移るときだけ使う

保持フレームの再提示成功は `NativeFrameOutputContext::did_present_current_frame` で可視状態・fence を通常文として更新する (§1.933)。監査・影響範囲・未実施の検証は [記録](native-video-visible-state-933.md) を参照。

`source.queue` は時刻選択前の未提示フレームだけを保持し、`present_retire` は廃棄待ちだけを
保持する。grade 変更の再提示と placement switch の prime は typed state だけを参照し、
`present_retire` や `source.queue` を「最後に表示したフレーム」として推測しない。新フレームの
提示成功時は旧 `Visible` を retire へ移し、新フレームを唯一の `Visible` にする。source switch /
close でも同じ state を drain するため、別 source の最近フレームは fallback に残らない。

hidden (動画→音声モード・トレイ格納) かつ `clock.is_playing()` の間は display clock による
pacing を行わない。`MAX_NATIVE_SOURCE_QUEUE=8` を適用すると `source.queue` と `video_tx=8` が
同時に満杯になり、video decoder が demux EOF より前で停止するため、既存 queue と `video_rx` の
到着済み frame を毎 loop 全件 drain する。seek serial を検証したうえで途中 frame を即時解放し、
最後の 1 枚だけで `Hidden { frame }` を置換する。これにより映像経路が EOF まで進み、ループ OFF では
既存の `EofReached` が表示位置を既知 duration に凍結する。

停止中 (Seeking / Buffering を含む) は hidden でも visible と同じ queue cap と
`select_frame_for_present` を使う (K1・K2)。着地の絵だけを hold し、後続 frame を queue に残す。
各 loop の再生状態を受け取りと選択で共有する。停止中の着地以降は visible と同じ 8ms の待機へ入り、
hidden 中は resize の再提示を行わない。音声のみの native shell は既存の待機経路を使う。
再生に戻れば queue に残った frame も全件 drain し、映像表示に戻れば hold した `Hidden` を
`Visible` として再提示し、同じ queue から時刻順に選ぶ。

可視状態の正本は window-pump thread の typed `WindowHostState` であり、pump は適用済み状態を
output-lifetime の `NativePresenterVisibility` に publish する。App の show 完了判定と render loop の
visible pacing / hidden drain はこの同じ projection を読む。render-local の可変 bool は持たない。
`SwitchSource` が交換するのは source-lifetime の `PresenterSourceState` (receiver / clock / duration /
epoch) だけで、hidden のまま何回交換しても output-lifetime の visibility は維持される。
visibility request は適用の有無にかかわらず 1 request : 1 completion とする。すでに Hidden の host へ
再度 hide を要求した場合、typed reducer は native `SW_HIDE` を繰り返さず
`ConfirmVisibility` を返し、pump は通常の適用と同じ `VisibilityApplied` を返す。source-swap 完了時の
音声モード再確立が冪等な hide になっても、render thread は completion 待ちから必ず復帰する。

GPU frame は producer が writer key 0 で書き、`ReleaseSync(1)` で reader へ渡す。render は
`AcquireSync(1)` で読み取ったあと、成功したコピーでは **そのまま `ReleaseSync(1)`** して
reader-ready に保つ。したがって held frame の再提示に `AcquireSync(0)` を追加する必要はない。
フレームが `Visible` / `Hidden` から外れて pool slot の `in_use` が false になると、既存の
`released_to_reader` を見た producer 側 `acquire_shared_output` が
`recover_shared_output_keyed_mutex` で key 1 を回収して writer key 0 へ戻す。driver 内で
時間上限を保証できない acquire を pump thread へ持ち込まず、render thread にも再 arm 用の
追加 acquire を置かない。

取得は `gpu_renderer::keyed_mutex::acquire_keyed_mutex` に集約し、生の HRESULT が **S_OK (0)**
のときだけ取得とする (§1.934)。windows 0.61.3 の `AcquireSync` wrapper は正の
WAIT_TIMEOUT / WAIT_ABANDONED も `Ok(())` にするため使わない。timeout / abandoned / その他の
正の値 / 負の HRESULT は取得失敗であり、producer はその slot へ書き込まない。key 1 の回収に
失敗したら `ReleaseSync(0)` と `released_to_reader` の更新も行わない。既存 slot の失敗は
`shared_output_acquire_timeout.reason` (`timed_out` / `abandoned` / `unexpected` / `error`) に残し、
既存の次 slot / pool 待ちへ進む。新規 slot は既存の handle close / error 経路へ返す。
presenter は reader guard を作らず、そのフレームを提示しない。新規フレームは既存の
`native_reset_unpresented_frame` で返し再試行しない。保持フレームの再提示失敗は既存のログへ残す。
abandoned 専用の slot 作り直し・追い出し・回復は追加しない。

§1.934 の分類・全 `src/` の wrapper 迂回禁止のソース検査と、実 D3D11 の reader-ready
texture に対する writer key 0 / 0ms が `TimedOut` となる回帰テストを追加。
コンパイル・テスト・独立レビュー・実機確認は未実施。

grade command は前回 snapshot と render に影響する adjustment / 選択 LUT を比較し、差分があり
かつ state が `Visible` のときだけ 1 回再提示する。`Empty` / `Hidden` と同一 grade では要求を
立てないため、一時停止中に無条件の present / repaint loop は発生しない。通常 fullscreen と
detached の可視 presenter は同じ native output context を通り、App-global な再提示 flag は持たない。

#### 置換済みフレームの遅延解放 (`present_retire`)

presenter の `CopySubresourceRegion` は **非同期** (GPU コマンドキューに積むだけ) なので、
`present` 直後に `VideoFrame` (= `D3d11Frame`) を drop すると共有出力 slot の `in_use` が
即 `false` になり、producer (decoder) がその slot を再取得して上書きしうる。presenter 側の
GPU コピーがまだ source texture を読み終えていないと、別フレームの内容が混入する
(2026-05-15、別動画フレームの 1 枚混入)。

対策として `run_native_video_output` は新 `Visible` に置換された旧 `VideoFrame` を即 drop
せず、廃棄待ち専用の `present_retire` リングバッファに
`(VideoFrame, copy_fence_value)` で保持する。presenter は
自前の `ID3D11Fence` (`copy_fence`) を持ち、`copy_frame_into_backbuffer` のコピー後に
`Signal` して値を進める (`outcome.copy_fence_value`)。`present_retire` は
`presenter.copy_fence_completed_value()` がその値へ到達した = **コピーが GPU 上で完了した**
フレームだけを解放する。これで「presenter のコピー完了後に共有出力 slot を返す」ことが
GPU fence で保証され、時間ベースのヒューリスティックではなくなる。

fence 未作成の環境 (`copy_fence_completed_value()` が `None`) や Signal 失敗
(`copy_fence_value == 0`) のフレームは fence ゲートでは解放せず、深さキャップ
`NATIVE_PRESENT_RETIRE_CAP = 4` のみで解放する (= 時間ベースに縮退、旧挙動と等価)。キャップは
fence が万一 stall したときの上限も兼ねるが、**stall 時のフットプリント (= 共有出力プール
16 slot のうち retire が占める数) を 4 に抑える**。typed state が最新 frame 1 slot を
保持しても残り 11 slot を decoder / channel / source queue の in-flight に使える
(2026-05-15 に 8 から 4 へ縮小: cap=8 では
stall 時にプール枯渇 → CPU readback フォールバック → スパイラル悪化の実害があったため)。
`fullscreen_present` perf イベントの `retire_queue_len` で長さを観測できる (fence が
効いていれば通常 1〜3)。

`SwitchSource` 受信時にも fence ゲート付きで opportunistic に解放する: rapid swap で
OLD source 由来の retire エントリが滞留して共有出力プールを圧迫するのを防ぐ。未完コピーは
fence ゲートにより解放されないので、frame 114 系の race を再導入しない。

### CPU フレームの内部フロー (HW decoder 失敗 / 非対応コーデック時)

```
FFmpeg SW decoder (or HW フォールバック後の swscale)
    ↓
AVFrame
    ↓
av_hwframe_transfer_data (HW のとき、GPU→CPU、12.5MB/frame@4K)
    ↓
libavfilter bwdif (設定が Auto/On かつ対象フレーム/ストリームの場合。Auto は frame interlaced flag と stream field_order を参照。send_frame、フレームレート維持)
    ↓
swscale (NV12/YUV → RGBA、CPU で 24MB allocation)
    ↓
[ video_tx (bounded mpsc) で native-video-render thread へ ]
    ↓
NativeRenderCore::present (CPU 経路ブランチ)
    ├─ 補正なし: ID3D11DeviceContext::UpdateSubresource で backbuffer に upload
    └─ 色調 / Creative LUT あり: shader-resource texture へ upload → fullscreen shader
         → Present
```

旧 egui 描画パス (`gpu_renderer::video_paint::VideoPaintCallback` /
`wgpu_import::import_shared_d3d11_texture` / `VideoPlayer::texture` /
`ctx.load_texture` 経由の `egui::Image` 表示) は撤去済み。互換のため
`gpu_renderer::d3d11_device` (= `GpuVideoDevice`) と `gpu_renderer::ffmpeg_d3d11`
(= FFmpeg D3D11VA hw_device_ctx 共有) は残っており、decoder と native presenter の
共通基盤として機能する。

### mIV Remote decoder-output video tap (増分 4)

`run_video_decode` は decoded PTS、seek serial、preroll / frame-step の選別後、上記 GPU 経路と
CPU 経路へ分かれる直前の生 AVFrame を唯一の tap 点とする。この位置は次の全 producer 経路の
共通祖先であり、`VideoFrameData::Gpu` 側と `VideoFrameData::Cpu` 側の 2 箇所の
`video_tx.try_send` を個別に変更しない。

- D3D11VA frame + `GpuVideoDevice` + GPU blit 成功 → 共有 texture の `Gpu`
- D3D11VA frame + deinterlace 要求、または通常 GPU blit failure → HW download / bwdif /
  RGBA の `Cpu` (resource pressure failure は PC 表示側だけ drop)
- SW decoder、HW format refusal 後の SW reopen、HW decoder が SW frame を返す場合 → RGBA の `Cpu`

tap producer は bounded queue が空いている場合だけ payload を作る。D3D11 frame は decoder thread
上で `prepare_frame_for_swscale` により即時 SW download し、SW frame は `av_frame_clone` で buffer
ref を 1 個増やす。queue は private `SoftwareTapFrame` しか保持できず、D3D11 / `Pixel::None` は
構築時に拒否する。したがって worker が停止して queue が満杯でも decoder pool の HW surface を
queue が保持する数は 0、同期 download 中の現 source を含めても 1 枚である。この契約は
`VIDEO_TAP_MAX_QUEUED_DECODER_HW_SURFACES = 0` / `VIDEO_TAP_MAX_SYNCHRONOUS_DECODER_HW_SURFACES = 1`
として session 層へ公開し、`attach` の引数名も `software_frame_capacity` とする。

満杯なら readback / ref 作成前に drop counter を増やす。未接続時は inactive 判定だけで戻り、
既存の readback / bwdif / GPU blit / RGBA scale / pacing / `video_tx` の順序と allocation は変わらない。
将来の streaming session worker は `VideoStreamEncoder` を所有し、queue の SW frame を preset 寸法へ
swscale → 選択 encoder 固有の NV12 / YUV420P input → H.264 encode する。増分 4 では session を
接続しないため、この worker はまだ起動しない。

### mIV Remote headless output consumer

`VideoOutputConsumer` は通常の decoder 出力要求を `Presentation` と
`RemoteHeadless` に分け、`VideoOutputState` が active consumer を単一の typed owner として保持する。
ローカル再生と fast-swap は前者のままで、`video_rx` は従来どおり
native presenter / UI が所有する。remote-owned player だけが後者を選び、専用 worker が
`video_tx` の全 frame を連続受信して GPU slot を返したうえで破棄する。

tap はこの queue へ積む前の decoder 分岐なので、通常 frame を捨てても配信用 frame は維持される。
一方、通常 queue への enqueue 自体を省略しないのは、その consumer 境界が seek 世代ごとの
`FirstFrameReady` と decoder back-pressure の所有者でもあるためである。headless worker は現在世代の
最初の frame を受けたとき同 event を通知し、event channel が満杯でも frame drain を止めず再試行する。
player の shutdown / error / Drop は shared cancel を立てて worker を join し、残 frame の GPU slot も
返す。

remote streaming UI は `Opening` / `Starting` / `Streaming` の全状態でこの player を
`tick` する。`VideoPlayer::tick` 冒頭の event drain が `SeekCompleted`、
`FirstFrameReady`、`BufferReady` を `EngineActor` へ渡す所有境界であり、
`Starting` だけを止めると decoder/pump worker が動いていても state は `Seeking` から進まない。
headless worker は開始、世代最初の frame、`FirstFrameReady` 送信をログに残し、engine 側も
各 readiness event の受領後に video/audio の required/ready を記録する。

### mIV Remote 時計なし transcode 駆動部

`clockless_transcode.rs` は `VideoPlayer` / `engine/` / audio device と独立して同じファイルを
FFmpeg で開く。timed video track がある場合だけ、補助 decoder の共通 helper で D3D11VA decode を
試し、decoded frame を private video tap channel 経由で既存 `VideoStreamEncoder::submit` へ渡す。
音声は映像の有無にかかわらず 48kHz stereo f32 へ resample して既存 AAC encoder へ渡す。
この `has_video` 判定だけが media layout の分岐であり、playlist、segment ring、seek generation、
session owner、生存 timeout、放置 timeout は A/V と audio-only で同じ実装を使う。

速度は wall clock で pace せず、完成 segment の ahead window だけで制御する。
`ClocklessTranscodeControl` は producer/consumer sequence と capacity を 1 つの mutex state に
保持し、空きが無ければ `Condvar` wait、consumer release で resume する。cancel は各 FFmpeg
段の前後で同じ flag を検査するため、長い段の途中へ別 state field を持ち込まない。本番の
remote session と `dev-tools` の `clockless_transcode_bench` は同じ driver と終端 flush を使う。
通常 EOF 後は capacity 待ちを解除し、ring は live capacity + 4 本を保持する。従来の working /
codec 終端用 2 本に、最大 plugin 遅延 2秒 + 両 limiter 約 10ms の排出が、作成中の fragment の
位置によって越える最大 2 境界分を予約する。同じ容量を metadata と A/V・audio-only mux に使い、
最古の未読 fragment を排出・finish で追い出さない（公開済み v4.3.0 には未収録）。
音声 stream index は driver の入力で明示する。診断 CLI は既定 stream を入口で決め、
必要なら `--audio-stream-index N` で指定できる。本番 session は headless player の
opened stream を渡し、driver 内では選び直さない。

## モジュール構成 (現行責務)

行数は変動が大きく、恒久仕様と同じ表では管理しない。2026-07-26 監査時点の規模 snapshot は
[v2.8.1 video 監査](review-v2.8.1/s4-video.md) に残し、本節はファイルの実在と責務だけを管理する。

```
src/video/
├── mod.rs                  # VideoPlayer 公開 API、UI tick、NativeVideoOutput 統合
├── clockless_transcode.rs  # Remote 用の独立・時計なし demux/decode/encode 駆動部
├── decoder.rs              # demux + video/audio decode の 3-thread 実装
├── audio.rs                # cpal 出力、audio-pump、VST3 経由、back-pressure
├── audio_diagnostics.rs    # audio 診断 snapshot / perf 情報
├── audio_stretch.rs        # Signalsmith Stretch によるピッチ維持の倍速処理
├── avio_progress.rs        # FFmpeg AVIO の進捗・停止監視
├── clock.rs                # AvClock compatibility facade
├── frame_selection.rs      # 表示 frame の選択純ロジック
├── normalize_scanner.rs    # Normalize 全尺 scan worker
├── normalize_types.rs      # Normalize scan の共有型
├── swscale_helpers.rs      # CPU pixel conversion 共通 helper
├── stream/                 # mIV Remote H.264/AAC encoder、共有 timeline、fMP4/HLS segmenter
├── engine/                 # EngineActor / EngineState / MasterClock / audio bookkeeping
├── native_window.rs        # Win32 message loop + 入力イベント変換
├── native_touch.rs         # presenter touch ownership + 共通認識器 adapter
├── native_presenter/       # DComp presenter、overlay、HUD window、grade pipeline
├── gpu_renderer/           # decoder + presenter の D3D11 共有基盤、unsafe 境界
├── dsp/                    # chain 単位 VST3 bridge / GUI / scanner / extract
├── thumbnail.rs            # hover / marker thumbnail worker
├── grid_preview.rs         # 一覧セル専用の音声なし連続プレビュー worker (§1.1079)
├── seek_strip.rs           # seek strip の軸・窓・gesture 純ロジック
├── seek_strip_thumbs.rs    # seek strip の窓単位 thumbnail worker
├── seek_strip_wave.rs      # seek strip の時間窓 / 粗い全尺 waveform 解析・raster worker
├── tile_thumbnails.rs      # tile mode 一括 thumbnail worker
├── tile_thumb_cache.rs     # tile/resume WebP + 粗い波形 chunk の共有 SQLite cache
├── screenshot.rs           # 現在 frame の clipboard copy
├── ffmpeg_loader.rs        # 同居 FFmpeg DLL の検証
└── upscale/                # resumable offline upscale job / queue / manifest / paths
```

エンジン側のリデザイン経緯は [docs/video-engine-redesign.md](video-engine-redesign.md) を
参照。Phase 1 (skeleton) → Phase 2 (facade 化、AvClock を MasterClock + AudioBookkeeping に
分割) → Phase 3 (state machine 配線) → Phase 4 (薄い facade 化を最終形として固定) の
順で導入された。

`grid_preview.rs` の `GridPreviewPlayer` は ROOT のサムネイル一覧専用。SW decode 2 threads、
メディア時刻で最大 30 fps に間引いた公開、縮小・向き・SAR、EOF での繰り返し、オンライン専用ファイルの
拒否を所有する。latest は 1 枚だけ、drop で取消し、停止を待たずに戻る。同時に最大 2 本
(停止中を含む) とし、本編の `VideoPlayer`・native presenter・音声・Remote は共有しない。
一覧 owner がマウスの滞留・取消・ROOT のフレームあたり 1 枚の texture 差し替えを所有する。
公開の予定 `due` と実際の公開時刻を分け、通常の 1/30 秒間隔は前の `due` から取る。
実時間の 1/60 秒下限は待ちの目標だけに適用し、300 ms 程度の読み込み停止後は最大 60 枚/秒で追いつく。
EOF の表示時間は実際の公開時刻から確保する。
詳細は [一覧動画プレビューの設計](video-hover-preview-1079-plan.md)。

`thumbnail.rs` の `ThumbnailWorker` は seek bar / seek strip の共有 hover preview、mIV Remote の seek preview、
左 jump panel (pin/bookmark/chapter) のサムネイル warmup で共有する。API は
`request_seek_thumbnail(target_secs, tolerance_secs)` / `nearest_seek_thumbnail(target_secs,
tolerance_secs)` とし、許容値は worker global ではなく要求ごとに渡す。desktop hover は
`max(設定値, duration / (bar_width_points * pixels_per_point))`、Remote はブラウザが送る
物理 bar 幅で同じ式、marker warmup と永続化用 pin/bookmark は 0.0 を渡す。0.0 の cache
lookup に限っては平均 frame rate から求めた 1 frame 幅を同一 frame 再利用として認めるが、
backward seek の着地点を早期採用する許容は 0.0 のままなので marker の抽出精度を粗くしない。
desktop の `video_seek_preview_size` / `video_seek_preview_size_values` は native overlay の
表示レイアウトだけへ渡す。既定の最小 176 / 小 229 / 中 282 / 大 352 / 最大 704pt は
従来の画像幅上限 352pt の 0.5 / 0.65 / 0.8 / 1 / 2 倍 (整数丸め) で、
旧 300〜352pt の下限・上限を選択値 / 352 に比例させる。
320×180 の preview source、decode 要求、cache、および Remote の Web UI 寸法は変えない。

cache は実 frame PTS を整数 nanosecond key にした `BTreeMap` で、要求範囲を range 検索する。
範囲内に過去側の frame があれば target に最も近い過去側を優先し、無ければ未来側を選ぶ。
粗い Remote 結果が入っていても、狭い desktop / marker 要求の範囲外なら hit しない。同一の
`(target, tolerance, lookup_tolerance)` は最初に解決した cache entry を記録し、後から精密な
frame が追加されても表示中の 1 枚を差し替えない。native overlay は hit 判定とは別に直近画像を
保持し、許容内の画像が無い間だけ「シーク中」を重ねる。

hover / Remote の未充足要求は marker warmup より優先する。worker は pending / in-flight を
一つの typed latest-wins state で所有し、完了または空結果を記録するため、marker 側に bucket や
wall-clock retry state は持たない。backward seek 後の最初の frame が target 以前かつ要求許容内
ならその場で採用し、範囲外なら従来どおり target まで decode する。最終 frame も lookup 許容内
であることを確認し、要求以上に離れた画像は公開しない。
worker は初回 cache miss で長寿命の補助デコーダを lazy-open する。動画設定で HW decode
が有効な場合は FFmpeg-owned D3D11VA device を優先し、出力は既存の
`prepare_frame_for_swscale` で CPU readback して RGBA サムネイルへ変換する。main player
の `GpuVideoDevice` は共有しないため、scrub 中の補助 decode が本編の D3D lock を奪わず、
HW 初期化・readback 失敗時はサムネ worker 内だけで SW decode にフォールバックする。
また、D3D11VA decoder open 後に `get_format` が D3D11 を候補に出さず
`send_packet` が失敗した場合も、補助 decoder だけを SW で開き直して同じ target を
再試行する。本編再生の startup fallback と同じく、シークバー hover サムネだけが
空になる Baseline H.264 などのケースを救うため。
この補助デコーダは fast-swap の `LIVE_VIDEO_DECODE_THREADS` には数えない。このカウンタは
本編 decoder create/drop の同時重なりを抑えるためのもので、VideoPlayer 常駐の seek
thumbnail decoder を入れると動画→動画 fast-swap が恒常的に詰まるため。
左 jump panel の pin/bookmark/chapter サムネは、worker で一度取得できた時点で WebP
として永続化する。pin は既存の `video_pins.db`、bookmark は
`video_bookmarks.thumb_webp`、埋め込み chapter は動画 file identity + chapter start
をキーにした `video_chapter_thumbs.db` を使い、次回以降の fullscreen open では
`FullscreenVideoMarkerCache` にデコード済み RGBA を載せて即表示する。DB の WebP
BLOB 読み出しと WebP→RGBA decode は `video-marker-thumbs` worker で行い、UI thread
側は pin/bookmark の軽量メタ (pts/title) だけを同期取得する。

動画シークストリップの表示状態は、非表示を含む 5 値 (`SeekStripView` = 非表示 +
(場面 / 波形) × (周辺 / 全体)) ひとつで、開閉 bool と内容と範囲を分けない。表示内容は
`Settings.video_seek_strip_state` (`none / thumbnails / waveform`)、表示範囲は
`SeekStripSpan` が持ち、合わせるのは `App::video_seek_strip_view()` の 1 か所だけ。
`video_seek_strip_last_choice` は `none` から上ドラッグで復元する non-none 選択だけを
明示的に所有する。App の `VideoSeekStripRuntime` は設定とは別に、型付きの `SeekStripCenter`、
サムネイル軸、2 種類の worker を 1 session として所有する。

通常バーの表示方針とストリップ配置は presenter の `VideoSeekGeometry::resolve` が一度だけ解決する。
場面サムネイル表示中に通常シーク行を隠す場合は下部 controls 40pt を保ったまま seek row 24pt だけを
外し、ストリップ矩形、HUD の入力領域、固定映像領域、下端ホバー、左右 / VST パネルが同じ解決値を
見る。表示する場合と音声波形表示中は `HUD_BOTTOM_HEIGHT` を保つため、従来座標と予約高を変えない。

**全体表示では中心位置は状態ではなく導出値**で、`pin_whole_center` だけが書く。軸の真ん中
(場面) / 尺の真ん中 (波形) へ固定することで、セル ⇔ ポインタ ⇔ 時刻の写像を周辺表示と共有した
まま、中身を止めて赤線だけを動かせる。場面の軸は `StripAxis::whole` (尺を帯のセル数で等分した
`TimeGrid`) で、セル数は presenter が実寸から報告する。
この実寸feedbackは独立eventにせず、成功presentの`Visible { window }` latest snapshotへ内包する。
Appはsession/source/placementを照合してVisibleへ遷移し、同じhandlerでlayout revisionを照合して
`visible_count`とwhole axisを更新してからworkerへ要求する。HUD Hidden中のfeedback拒否と別slotの
Visible遅着が組み合わさり、初期9セルだけが中央に残る§1.211の順序欠陥をこの境界で防ぐ。

**セッションを畳む境界と、記憶している選択は別物である** (§1.146、2026-08-31)。
`Settings.video_seek_strip_state` を消すのは `SeekStripCloseCause::is_user_dismissal`
(`Toggle` / `DownwardDrag` / `Escape`) と、もう一方の面を明示的に開いた `TileModeOpened`
だけ。素材都合の `Unavailable` でも消さない。HUD の自動 hide/show は close cause ではなく、
同じ resource session を `Visible` / `Suspended` の間で移す一時的な presentation transition とする。
hidden 中は選択・worker・decoder・セルを保持し、波形の background 解析だけを pause する。
以前は固定していない限り HUD hide や `Unavailable` でも選択を消しており、シークバーを
出し直すたびにストリップが「なし」に戻っていた。素材の無い動画 1 本が、そのあとの動画
すべてから選択を奪ってもいた。

波形の粗トラック (全尺解析) はセッションより長く生きる。`SeekStripWaveWorker` は
`SeekStripCloseCause::keeps_viewing_the_same_video` が真の境界では `cancel` せず、App の
`video_seek_strip_wave_holdover` へ owner fs index、動画パス、`applied` の音声 stream index、source epoch、items generation と
一緒に預ける。次のセッションは`take_or_spawn_seek_strip_wave_worker` でこの identity を exact に
照合して拾い、**新しく spawn したものと
見分けが付かない状態** (背景段は再開済み) で受け取る。預けている間は背景の全尺解析だけを
止める。手放すのは動画が変わる / フルスクリーンを出るときで、`sync_native_video_seek_strip`
が毎フレーム同じ identity を照合して source replacement と音声トラック確定の取りこぼしを拾う。切り替え中は旧 `applied` の波形を保ち、新トラックが `applied` になった時点で worker を作り直す。保持は 1 本ぶん
(`MAX_COARSE_WAVEFORM_BYTES` = 64 MiB が上限、通常の 1〜2 時間なら 250〜500 KB)。
`cancel` は不可逆でスレッドが終わるため、預ける経路では絶対に呼ばない。サムネイルモードの
`SeekStripThumbnailWorker` は索引の列挙、採用する場面の選択、SQLite/WebP 読み込み、未取得画像の
抽出を UI thread の外で行う。要求は可視窓と進行方向 1 画面分の latest-wins で、取得済み画像は
窓を動かしても再利用する。再生追従は可視窓の半分が先読み coverage 内にある間は新要求を出さず、
coverage を外れたときだけ進行方向 1 画面を追加要求する。最小間隔の設定変更は全索引から採用列だけを
作り直し、実 timestamp をキーにした永続キャッシュは無効化しない。最小間隔は
0.1 / 0.2 / 0.5 / 1 / 2 / 5 / 10 / 15 / 30 / 60 秒と 2 / 5 / 10 / 15 / 30 分 (既定 15 秒) の段階値とする。
索引セルの timestamp は seek domain であり、MP4 の `AVIndexEntry` では DTS のことがある。
worker は窓内の同じ key packet の DTS と PTS を対応付けて presentation target を作り、decoded frame
は許容内の過去側を優先し、過去側が無い場合だけ未来側へ fallback する。indexed cell の許容幅は
前後それぞれ隣の raw index entry まで、`TimeGrid` は 1 grid interval までであり、隣の場面を越える
frame は前後どちらからも採らない。先頭の raw DTS が負でも cell / cache identity として保持し、
packet PTS との対応付け後に表示 frame を選ぶ。timestamp 不一致は該当セルだけを typed failure にして
cursor を進めるため、1 セルが同じ decode run の後続を stranded にしない。永続 cache key は
decoded PTS ではなく要求した index/grid timestamp のまま保つ。末尾 cell のように片側の raw entry が
無い endpoint は、存在する側の隣接 gap を両方向の上限に使う。
index entry は axis 用に sort する前の列挙順も診断し、逆行が 1 件でもあれば
non_monotonic_index_timestamps 理由の TimeGrid にする。keyframe-only decoder が
NoFrame / decode / convert failure になった場合は index 軸を捨てず、成功済みセルを保持したまま
software full-frame decoder へ file-local に切り替える。各 run は先頭セルの 1 raw index gap 前から
pre-roll し、参照 frame を復号してから同じ DTS → packet PTS → bounded frame matching を行う。
通常素材は従来の keyframe-only 高速経路だけを通る。

axis resolver は decode request より先に index 統計を確定する。complete index の最大 raw GOP が
15.0 秒を越えた場合は `KeyframesTooSparse` の material unavailable とし、thumbnail decoder を開かない。
**止めるのは場面だけで、波形は軸を待たずに wave worker を始め、軸が `Unavailable` / `Failed` でも出し続ける** (§1.1291)。
waveform session でも同じ thumbnail worker の axis-only 前段を動かし、場面の可否だけを先に調べる。
結果は `VideoPlayer` が video-local な typed availability として所有し、`allows(mode)` で問い合わせる。
全 strip KeyAction・メニュー・上ドラッグは `set_video_seek_strip_view` の同じ判定を通り、presenter はメニューの場面の行を
灰色にするために同じ値を見る (フィルム形ボタンが無効になるのは、長さの分からない動画だけ)。
場面の表示中に初めて判明した時は、既存の toast surface へ 1 回だけ理由を送って session を閉じる。設定の選択は残す。
presenter への `SetSeekStrip` command は payload・availability・選んでいる種類 (`SeekStripMaterialState`) を同時に渡し、
source session reset で初期値へ戻すため、前ファイルの unavailable が次の動画へ漏れない。選んでいる種類は、固定中の
場所取り (`seek_strip_reserves_space`) を、payload が一瞬外れる間も波形のために保つのに使う。

波形モードの `SeekStripWaveWorker` は既に完成済みの `TimelineAnalysis` が現在ファイルまたは
音楽解析 LRU にあれば対象時間窓を切り出す。いずれも path と音声 stream index が一致する結果だけを使う。無ければ、動画と `applied` トラックごとに 1 回だけ開く
`AudioRangeDecoder` で設定された可視 span (5 / 10 / 15 / 30 秒、1 / 2 / 5 / 10 / 15 /
30 / 60 / 120 / 180 分、既定 3 分) と 0.75 秒の pre-roll
だけを 48kHz stereo PCM にして first-paint raster を返す。表示後は同じ中心の保持 span を
background で作る。保持 span は通常 3 倍だが 3600 秒で上限とする。可視 span が 60 分以上なら
保持 span は可視 span と同じになり、同幅の background upgrade は出さない。

波形モードで可視 span が 10 分以上になると、同じ worker / decoder が 100ms、7 byte/bin の粗い全尺列を
60 秒 chunk で構築する。列を作った直後、共有 `TileThumbCache` の `video_tile_thumbs.db` から
file identity (`path` / stream index / mtime / size)、bin 幅・総 bin 数、format version が一致する全 chunk を
1 batch で読み、長さと添字を検証できた chunk を coverage へ戻す。未取得 chunk は従来どおり
foreground latest-wins request を loop 先頭で処理し、無いときだけ現在中心に最も近いものを 1 個埋め、
復号・合成に成功した chunk だけを DB へ保存する。波形モード以外では背景段を止め、10 分の構築閾値、
中心優先度、1 worker / 1 decoder は変えない。

粗い列が可視範囲を被覆し要求 bin 幅が 100ms 以上なら粗い列を使い、未被覆か解像度不足でも可視 span
30 分以下は従来の窓復号を維持する。30 分超は粗い列だけを progressive に描き、未解析列は暗い背景かつ
中心線なしで区別する。永続化するのは量子化済みの粗い chunk だけで、列の実体、coverage / failed bitset、
content revision、窓解析と raster LRU は worker のメモリに置く。chunk 単位の decode / 合成失敗は
failed bitset にだけ記録して永続化せず、残りの構築を継続する。終了は coverage と failed の和で判定するが、
failed chunk は被覆や waveform bin に含めず未解析表示のままにする。decoder open failure と音声 track なし
だけはファイル単位の `Unavailable` として全体を止める。

`AudioRangeDecoder::open` は共有 `audio_decode::discard_unselected_streams` で選択音声以外の
`AVStream.discard` を `AVDISCARD_ALL` にする。同helperを動画ノーマライズの専用Inputでも使い、
再生Inputや別workerへ影響させない。既存perf項目 `discarded_non_audio_streams` は互換のため
名前を維持するが、実際には非選択の別音声trackも含む除外数である。
永続 chunk の一括読み込みは `wave_coarse_cache`、chunk perf は `wave_coarse_chunk`、粗い列からの描画は
`wave_coarse_serve` へ出す。従来窓の
pre-roll bins は raster 前に捨て、全尺前提の beat grid は作らない。窓波形 raster の LRU は
file identity、時間窓、bin 幅、物理幅をキーにしたメモリ内 8 件だけである。
audio stream が無い場合は通常の media property として typed status で保持し、
decode / analysis failure とは分けて presenter payload へ渡す。閉じる、動画切替、fullscreen 終了では
session owner が両 worker を
`cancel()` して payload を外す。

App は毎 frame、所有権を持つ `NativeOverlaySeekStrip` payload を native presenter へ渡す。
presenter は worker が作った RGBA だけを texture 化し、presenter thread では波形を再計算しない。
seek strip 本体は場面サムネイル / 波形の両表示とも `fullscreen_video_margin_color` の video canvas RGB から独立し、全域で従来の暗色下地と
配色を保つ。場面サムネイルは pending / upload 前 / failed を含む動画範囲内の各セルを暗色 backing と border で
描き、動画範囲外には偽のセルを置かない。波形用 raster は不透明な黒 / analyzed 暗色 / colored foreground を
所有する。presenter は毎 frame 波形領域を黒で clear してから opaque texture を白 tint で描き、曲外 shade・境界も
従来配色を使う。両表示の range 文字は同じ fitted galley を使うが、1 pt の影を black-alpha 220、前景を gray 232 で
明示 override し、同色の二重描画にしない。marker は赤 2.5 pt のみである。RGB は overlay state / worker request /
raster cache key に入れず、余白色変更で overlay redraw や再解析を起こさない。音楽画面の
`render_timeline_row_image(..., None, ...)` は従来の不透明背景と画素演算を維持する。選択表示、HUD / panel も
従来色を保つ。
可視 first-paint raster は同じ中心の保持用 upgrade が届くまで描き続ける。
中心が保持 span の中央 trigger band にある間は同じ texture の可視 span sub-rectangle を UV で
ずらして描く。中心が trigger band を外れたときだけ replacement を要求し、pending span を latch に
した hysteresis で境界往復時の発振を防ぐ。worker は replacement 完了まで shared raster を外さず、
presenter も旧 texture を描き続けるため、解析中の blank frame / upload は生じない。
波形 texture が無い終端状態では、音声なしと表示失敗をそれぞれ日本語の短い案内として帯内に描く。
解析中は案内を出さない。
サムネイルは worker の settled outcome と、不正時刻だけの最新要求 index-level failure から、各セルを
`pending / ready / failed` の 3 値へ純粋に決める。settled failure は outcome 自体が typed reason を
所有する。`pending` だけを空の枠として残し、`failed` は理由別の短い日本語案内で区別する。窓が
30 秒で埋まらない場合も未決着セルを timeout failure に確定する。軸解決後に補助 decoder を開けない
terminal state はセルごとに
繰り返さず、列全体を 1 個の案内へ置き換える。この判定は `KeyframeIndex / TimeGrid` を区別しない。
軸解決そのものの失敗、worker thread spawn failure、cancel は既存の open / close lifecycle が扱い、
presenter payload の案内状態にはしない。
波形 span や mode の設定変更では resource session と worker/decoder を保持し、layout revision と
request signature を更新する。現在の raster の Arc と旧可視 span は新しい first paint が publish
されるまで display-only holdover として session に残すため、再構築中に blank や一時的な誤スケールを
挟まない。HUD hidden 中の設定変更は正本だけを更新し、新 request と未生成 worker の生成は visible
へ戻るまで延期する。
strip 上の wheel は上回転を 1 段狭く、下回転を 1 段広くする typed command に変換する。
**保存は 1 ノッチごとには行わない。** `Settings::save` は全設定の JSON 化 + SQLite transaction
なので (実測 1.3ms、VST3 プラグイン状態 1MB を持つ環境で 17ms)、ホイール中はメモリ上の
設定だけを進め、変えた時点の save 世代を session に控える。書くのは session を閉じる
`stop_video_seek_strip_session` の 1 回だけで、世代が動いていれば別経路の save が既に
書いている。終了 / トレイ退避は `persist_window_state_and_flush` の全体保存が拾う。
旧版由来の段階外値は回した向きの直近段へ移す。native wheel の
即時 item navigation は strip 矩形上で作らず、egui 側も MouseWheel event と scroll delta を消費する。
背後の grid / item navigation へ再転送しない。右上の固定小文字は session の現在設定値を描き、
波形再構築中の旧 raster scale とは別フィールドで運ぶ。
サムネイルでは等幅セルの連続する小数位置、波形では設定された時間幅の時間線形軸を使い、どちらも
固定中央線を描く。サムネイルの整数位置 `i` はセル `i` の左端であり、セルは `[i, i+1)` を
占める。したがって中央線のセル内位置は `cell(i)` から `cell(i+1)` までの進み具合を表す。
描画、pointer hit test、可視窓計算はすべてこの左端基準を使う。モード切替では中央時刻を
保ったまま軸だけを交換する。ドラッグは press 時の
中心と pointer、セル幅または波形の帯幅・時間幅を immutable origin とし、現在 pointer との差から
毎 frame の中心と release 中心を同じ純関数で求める。ドラッグ中に高さ設定や viewport が変わっても
押下時の換算尺度を使う。release の 1 回だけ補間時刻へ精密 seek して必ず再生を始める。再生中は
100ms cadence で
playhead を中心へ戻し、ドラッグ中だけ追従を detach、release で再 attach する。**この追従と
ドラッグ移動は周辺表示だけのもの**で、全体表示は帯を動かさず、離した位置の時刻へ 1 回 seek する。
HUD の vector film-strip button はメニューを開き、非表示・4 表示・5 高さを直接選べる
(巡回は `Shift+S`)。OFF は非アクティブ、waveform はフィルム上の vector 音符で区別する。
ストリップ本体にはモード切替 UI を置かず、全域を
ドラッグ面にする。左右パネルの端 hover band は、ストリップがある時、またはストリップ固定中に素材待ちの場所を確保している時に、解決済みの高さのぶん上へ退避する。
前フレームのHUD表示は見ず、それ以外は従来のHUD上端境界を保つ (音声・タイル・移動プレビューは対象外)。hover の単発 preview と tile overlay は排他的に扱う。

**D17 の共有 1 枚プレビュー**: seek bar と seek strip は presenter-local な同じ preview target を
更新し、`ThumbnailWorker` の latest-wins request、許容値計算、texture、描画出口を共有する。
サムネイル mode は `cell_index_at_pointer` で実セル上を確認し、既存の連続セル位置から
`StripAxis::time_for_center_index` へ渡す。波形 mode は `waveform_time_at_pointer` を使う。
strip が `Some` の間は preview rect の下端を `native_seek_strip_rect().min.y - 14pt` に置き、
短い viewport では 16:9 画像を縮めて strip と重ならない不変条件を優先する。strip が無ければ従来の
下部 HUD 上端 - 14pt を基準にする。描画は既存の 64pt HUD `Area` から行い、全画面の受動 `Area` は
作らない。preview frame / image / loading / action row / time は `Area` の canvas clip を保持する painter、シーク線と HUD 本体・controls は `hud_rect` へ絞った painter を使う。preview は HUD より上にあるため、HUD 本体の clip を継承させない。`last_drawn_preview_rect` が実描画 rect を保持し、`compute_hud_regions` はその値をそのまま
HUD HWND region へ入れるため、位置と入力 region は同じ snapshot に追従する。strip の鍵上では
preview target を抑止し、drag 中は strip が pointer を所有する限り更新を続ける。tile / 音声 mode /
長さ不明では出さず、source swap、strip close、mode switch では target と worker request を typed
`ClearSeekThumbnail` 経路で閉じる。

ストリップ上の cursor ownership は egui の `pointer_hover_pos` ではなく、HUD 可視性が使う
presenter-owned `visibility_hover_pos()` を位置正本にする。HUD / presenter の別 HWND 間を
移動中に egui hover が一時的に消えても、native hover がストリップ内なら横 resize cursor を維持し、
native hover が外れた frame でだけ Arrow へ戻す。

動画 info の `duration_secs` が finite な正数でない場合は、再生自体を失敗扱いにせず、info を 1 回
受信する ownership boundary で「長さ情報がないためシークバーとシークストリップは使えないが、再生は
できる」と native presenter toast へ 1 回だけ送る。同じ pure predicate を strip session の open gate と
presenter のシーク行 / フィルムボタンに使い、キー操作も設定状態を変更しない no-op にする。
keyframe が疎すぎる material unavailable も同じ UI surface と入力 gate を使い、理由文だけを変える。

### 各ファイルの責務

#### `mod.rs` (`VideoPlayer`)
- 公開 API (`open` / `tick` / `seek` / `set_volume` / `set_loop_enabled` / `shutdown`)
- seek APIは必須の `SeekPlayback` と `SeekOrigin::User` / `Internal(InternalContinuation)` を受ける。
  再生を要求するUser seekだけがEOF／再生意図なしの受付時、DSP取得より前にUserPlayを登録し、
  actorの既存start判定を使う。位置変更・明示再生・EOFの分類は下の§1.791を参照。
  内部Pauseでは非EOFのSuccessReady／Establishedを保持し、ユーザーPauseによるNoneへの破棄と区別する。
  Loop・音声トラック・DSP・cached openの内部seekはstartを増やさず、seekによる再生強制は従来どおり。
  Now Playingの最終EOFはAppの再生方針／連続navigationの結果確定が判断する。
  非同期の次候補確認中をplayerのEOF状態だけでclearしない。詳細と全入口分類は
  [EffeTune自動表示計画](effetune-auto-open-plan.md#eof後のユーザーseek入口の分類2026-10-17) を参照。
- decoder スレッド・audio スレッドのライフサイクル管理
- native presenter のライフタイム管理 (`native_output: Option<NativeVideoOutput>`)
- remote-owned player に限る headless video output consumer の起動・停止・join
- `gpu_latest: Option<D3d11Frame>` / `future_frames: VecDeque<VideoFrame>` は native
  presenter 経路を持たない過渡状態用の保持フィールド (通常運用ではほぼ未使用)。

#### `decoder.rs` (3-thread 構成)

1 動画につき 3 thread を起動し、demux / video decode / audio decode を並行動作させる。
旧構造 (1 thread で demux + 全 decode) では `audio_tx` (bounded=32) または
`video_tx` (bounded=24) が満杯になると thread 全体が block して両方の経路が同時に
止まり、`buf 0/24` の周期的な振動 (= ユーザー報告の「Candyfloss_test / SilentBloom
で頻繁にバッファが空になる」現象) を引き起こしていた。これを解消するため Phase A
(audio decode 分離) → Phase B (demux 分離) で段階的にリファクタした。

| thread 名 | 責務 | 入力 | 出力 |
|---|---|---|---|
| `video-demux` (= `run_decoder`) | `Input::packets()` ループ、seek 調停、EOF idle wait、`engine_event_tx` への SeekCompleted 発火。スレッド本体は `catch_unwind` で囲み、panic は `info_tx(Err)` + `DecoderEvent::Failed` に変換して engine/UI に伝える (無言ハング防止) | `Arc<AvClock>` (seek_request) / 動画ファイル | `video_pkt_tx` (bounded=32) / `audio_pkt_tx` (bounded=64) / `video_ctl_tx` / `audio_ctl_tx` |
| `video-decode` (= `run_video_decode`) | HW (`D3D11VA`) → GPU blit / SW + swscale、PACE_LEAD=0.30 の pacing、`new_seek_pending` generation race check。GPU/CPU 分岐前の raw AVFrame を mIV Remote tap へ分岐し、HW だけ同期 SW download 後に non-blocking 送信 | `video_pkt_rx` (`VideoPacketMsg::{Packet, Eof}`、bounded=32) + `video_ctl_rx` (`VideoControlMsg::Flush`、bounded=8) | `video_tx` (bounded=8、`VideoFrame`) + 任意の bounded SW-only `TappedVideoFrame` |
| `video-audio-decode` (= `run_audio_decode`) | avcodec decode + swresample、post-seek packet/sample trim、PAUSED/EOF park、EOF drain | `audio_pkt_rx` (`AudioPacketMsg::{Packet, Eof}`、bounded=64) + `audio_ctl_rx` (`AudioControlMsg::Flush`、bounded=8) | `audio_tx` (bounded=32、`AudioFrame`) |

**seek 調停**: `clock.take_seek_request()` を pull するのは demux thread のみ
(= 旧構造と同じ単一 puller)。`input.seek` 成否を判定後、packet queue とは別の
control channel で video に `Flush { serial, trim_before_secs, frame_step }`、audio に
`Flush { serial, seek_target_secs, trim_before_secs, replace_setup }` を enqueue する。decode thread は
`select_biased!` で control を優先受信するため、packet queue が満杯でも Flush が古い
compressed packet の後ろに埋もれない。
audio は packet／EOF の受信直後にも control を確認し、先着の Flush があれば受信済みの一件を預かって Flush を先に処理する。
audio の `seek_target_secs` はユーザー要求 target (= timeline / engine anchor 用)、
`trim_before_secs` は各 worker の post-seek trim 下限。すべての seek は video/audio とも
`trim_before_secs=Some(target)` で target まで preroll drop する。target 前の keyframe
や preroll frame は表示せず、最初に presenter へ届く frame を `FirstFrameReady` /
seek override clear の対象にする。seek 失敗時は両方 `None` で通常 pacing に戻す。
remote headless では presenter の代わりに output consumer が `FirstFrameReady` を発火する。
`SeekCompleted` で `Seeking → Buffering`、同 event と audio pump の `BufferReady` が揃って
`Buffering → Playing` となり、最初の post-seek PCM を cpal callback が実消費した時点で
seek override が解除される。したがって headless でも video consumer、audio pump、audio device
callback の 3 者を止めない。
demux が packet に付ける serial は clock の live 値ではなく、処理済み seek の `demux_serial`。
存在する decode lane すべての Flush 送信が受理された後にだけ要求 serial へ進める
(seek 失敗時の trim なし Flush も同じ)。audio-only / video-only は存在する lane のみを数え、
cancel 中の送信失敗と video lane の送信失敗は demux の終端となる。cancel を伴わない audio lane の切断は音声 routing を外し、映像があれば映像のみで続ける。以後の seek は video Flush だけを条件に serial を進める。音声のみなら lane 喪失を記録してから `DecoderEvent::Failed` を確実に送り終端となり、保留中のトラック選択には `WorkerGone` を付ける。event lane が満杯なら cancel を見ながら空きを待つため、選択後の seek が終端済み demux に公開されても engine は Seeking に残らない。UI は失敗理由を表示して出力を停止する。`SeekCompleted` の event lane 再送はこの更新と独立している。
初回 `tick()` 前に `Ok(info)` と終端 `Failed` が両方届いても、終端理由を確定した tick は後続の info 処理へ進まず、停止済み出力を音声初期化失敗として上書きしない。
audio decode worker の終了も demux と pump に通知する。映像が残る場合、demux は `AudioInactive` を engine event lane へ送り、満杯なら EOF 待機中も再送する。engine は音声 readiness を外し、遅れて届く `InfoReceived` や古い音声 event で復活させない。pump は入力切断または worker 終了時に raw / processed を破棄し、音声会計を 0 にする。これで音声喪失後の seek と EOF / ループの quiet 判定が進む。
これにより、UI が serial を進めてから seek 要求を公開するまでに読んだ旧位置の packet は
旧 serial のまま decode thread へ渡り、Flush 後に stale として破棄される。

音声トラック選択 (backlog §1.251 S2) は player ごとの `AudioTrackSelection` が
desired / applied / last_failure を generation 付きで所有する。UI は desired を書いて
表示位置への seek を発行するだけで、demux が seek 要求の取り出し後に最新 desired を読む。
選択の受付と音声 lane の閉鎖はこの owner の同じ mutex で直列化する。閉鎖前に受け付けた保留選択には `WorkerGone` を記録し、閉鎖後の選択は拒否する。
別 stream なら demux thread が `AudioSetup` (avcodec + resampler) を構築し、seek 成功後に
video Flush → `replace_setup` 付き audio Flush を送る。audio Flush が受理された時点でだけ
routing と applied を確定する。構築失敗・seek 失敗では旧 routing を使って通常 seek を続け、
失敗 generation は利用者の次の選択まで自動再試行しない。audio Flush の切断は上記の
音声 lane 喪失として扱う。setup 構築時間は `audio/audio_setup_build` perf event に記録する。
`AudioFrame.stream_index` は実際に decode した setup の stream index で、S3 の Norm gain 表に渡す。
選択を次の seek まで保留するのは engine の published state が Eof、または切り替え先の既知の stream 範囲で音声を準備できない場合。`audio_track_available_at` は start 前と `position + AUDIO_TRACK_READY_MARGIN_SECS > end` を利用不可とし、UI の選択と demux の seek 取り出しで共用する。demux は音声を採用し始める位置 (通常 seek は target、frame-step seek は `FrameStep.base_secs` = audio trim 下限) で判定する。範囲外の選択は seek を出さず、demux で範囲外になった選択は旧 routing で通常 seek を続ける。`AudioTrackSelection.deferred_gen` は判定した generation と現在の desired が一致する場合だけ記録し、同じ generation の試行開始で解除する。表示は確定・失敗・保留・切り替え中の順に snapshot から導出する。`AudioTrackInfo` の範囲は stream の start_time/duration を優先し、MKV の stream `DURATION` タグは start_time が 0 または無い場合だけ end とする。
demux が末尾を先読みして `clock.is_demux_exhausted()` を立てても、範囲内なら選択は即時 seek する。再生中・一時停止中とも、未表示の進行中 seek target (coalesce 中の pending を優先) があればそれを基準とし、無ければ表示済みフレームの PTS を使う。demux seek 失敗・frame-step 出力失敗・相対 seek の端判定・EOF 固着保険で中断した target は退役させる。音声出力が先に override を正常解除した target は映像表示まで保持する。frame-step pause は常に表示 PTS、映像が無ければ現在位置を使う。
異なる audio time base の検証には `multi-timebase.mp4` の 3 AAC stream を使い、実 pump と `fill_output` で出力消費時の PTS と A/V clock を測る。
frame-step seek だけは video 側 `trim_before_secs=None` と `frame_step=Some(...)` で流し、
video decoder が decoded PTS を見て base の直前/直後の 1 枚だけを送出する。audio 側は
基準 PTS まで trim し、停止中の余分な音声 decode を抑える。
キーリピートや seekbar drag の連続 seek は UI 側で最新 target に coalesce し、直前の
seek が 1 frame 表示されるか 250ms 経過するまで次の request を発行しない。
native HUD は `clock.is_seeking()` と `current_seek_serial()` を既存 state として参照し、
1 seek 世代が 150ms を超えたときだけ中央に「シーク中...」を表示する。表示後は 300ms
以上保持して短い seek のフリッカを避ける。

**境界 (先頭 / 末尾) での相対シーク抑止**: `VideoPlayer::seek_relative` は既に先頭 /
末尾に居て要求方向へ実質シークできない場合、シークを発行せず
`RelativeSeekOutcome::AtStart` / `AtEnd` を返す。`info.duration_secs` はコンテナ尺で
最終フレームの PTS より後ろのことが多く、末尾でシークを発行すると decoder が target
付近のフレームを返せないまま EOF に達し、`seek_target_override` が解除されず
「シーク中...」表示が固着する (= seek 完了の clear 条件が満たされない)。呼び出し側
(`app/native_video.rs::native_video_seek_relative_with_hint` / `ui_fullscreen.rs`) は
この戻り値を見て、シークの代わりに「動画先頭です」「動画末尾です」の境界トーストを出す。

境界判定は **先頭側と末尾側で判定式そのものが違う**。

- **末尾側** (`delta > 0`): `target <= cur + SEEK_END_BOUNDARY_TOLERANCE_SECS` (0.01s)。
  動画が EOF で停止すると `cur` が clamp 上限 (`duration - 0.1`) 付近に張り付くので
  狭い許容差で単発キーでも拾える。許容差はシーク粒度 (最小 1 秒) より小さく取る必要が
  ある — そうしないと未 clamp の前進シーク (`target = cur + delta`) でも条件が成立する。
- **先頭側** (`delta < 0`): **`cur` の絶対位置**で判定する
  (`cur <= SEEK_START_BOUNDARY_TOLERANCE_SECS`, 1.0s)。再生中は `cur` が 0 から離れる
  方向にしか進まないため、末尾側と同じ `target >= cur - 許容差` 形式にすると、(a) 狭い
  許容差では「再生開始直後の ← で一度も `AtStart` にならない」、(b) 許容差をシーク粒度
  以上に広げると未 clamp の後退シーク (`target = cur - |delta|`) で **常に成立**して
  Shift+← (1 秒) が全く動かなくなる、という二択になってしまう (どちらも 2026-05 報告)。
  絶対位置判定なら粒度に依存せず「先頭から 1 秒以内なら先頭扱い」で済む。

加えて `seek_relative` は境界を検出したとき、**`is_demux_exhausted()` の場合に限り**
pending な user seek と `seek_target_override` を
`clear_seek_target_override(current_seek_serial())` で明示クリアする。直前の相対シークが
末尾付近を target にして既に「シーク中...」固着状態になっているケースを、この境界判定の
タイミングで回収するため (= 境界トーストと「シーク中...」が同時に出続ける症状の解消)。

`is_demux_exhausted()` ガードが必須な理由 (Codex P1): 境界判定の `cur` は
`user_seek_base_secs()` (= coalesce 中の pending target を優先) なので、←→ 押しっぱなし
で pending target が clamp に到達すると、**実シークはまだ手前を向いている (= 正当な
進行中 seek)** のに AtStart/AtEnd になり得る。ここで無条件にクリアすると、その正当な
in-flight seek の override とまだ発行されていない pending seek を巻き込んで潰す。
`is_demux_exhausted()` は demux が末尾まで読み切ったとき (= override がもう post-seek
フレームを得られない固着状態) だけ true になるので、これでガードすれば固着時だけ掃除し、
進行中 seek は通常経路 / tick 側保険に委ねられる。

**stuck seek の tick 側保険解除**: `seek_relative` の境界回収は「次にもう一度 ←→ を
押す」操作が前提なので、放置されたままだと「シーク中...」が残り続ける。これを潰す
最終保険として `VideoPlayer::tick` 冒頭に、`is_seeking() && is_demux_exhausted()` が
継続して true である時間を `seek_eof_stuck_since` で計測し、`SEEK_STUCK_EOF_TIMEOUT`
(1200ms) を超えたら `seek_target_override` を強制クリアする処理を置く。
`is_demux_exhausted()` は `request_seek` で一旦クリアされ demux が末尾まで読み切ったとき
だけ true になるので、進行中の通常 seek は誤検出しない。通常の near-end seek は
post-seek フレーム到着で override が clear されて `is_seeking()` が false になり、
timeout に達する前にラッチが解除される。override をクリアするだけで playing / 位置の
更新は行わず、その後の処理は EOF block (native / 非 native とも下記の
`handle_decoder_event(EofReached)` 同期呼び出し) が seek 固着の解けた状態で引き継ぐ。

**native 経路の EOF 停止**: `tick` の native presenter ブロック (early return する
`if self.native_output.is_some()`) は、以前は **ループ ON のときのループ seek しか
処理していなかった**。native 経路はこの early return で抜けるため非 native 経路の
EOF block にも到達せず、ループ OFF で末尾に達すると `is_playing()` が true のまま
クロックが `duration` を超えて進み続けた (2026-05 報告「動画末尾を超えて再生が進む」)。
現在は `quiet_now` の発火条件から `loop_enabled` を外し (ループ ON/OFF どちらでも
EOF drain 完了を待つ)、発火後のアクションだけ `loop_enabled` で分岐する: ON なら
ループ seek、OFF なら `engine.handle_decoder_event(DecoderEvent::EofReached { ... })`
を同期呼び出しして engine state=Eof + AvClock Frozen(duration) + playing=false を
atomic に確定する (詳細は `## AvClock の状態管理` の「EofReached の同期配線」を参照)。
これにより seek 固着解除 (上記) / `seek_relative` の境界 override クリアの後も、
`is_seeking()` が false になり次第この EOF block がクロックを末尾で止める。
`duration_secs == 0 / 不明` のコンテナでは `clock.now_secs()` を fallback に使い、
duration が取れないファイルでも EOF で必ず停止する。

**境界トーストの linger**: native overlay の `NativeOverlayToast` は表示維持時間を
`linger: Duration` フィールドで個別に持つ。`show_toast` の `linger` 引数が `None` の
ときは `centered` から既定値 (centered: 2.5s / それ以外: 1.8s) を導く (= 従来動作)。
←→ ホットキーの境界トースト (「動画先頭です」「動画末尾です」) は
`native_video_seek_relative_with_hint` から `Some(700ms)` を渡す。キーリピート中は
repeat ごとに re-show されて `started_at` が更新され表示が維持され、キーを離すと
700ms で消える (通常トーストの 2.5s 据え置きだとキーを離した後も長く残って煩わしい)。

video packet は direct queue が満杯になると demux 側の `pending_video_packets`
overflow に退避する。seek preroll 中に audio packet send が満杯で待っている場合も、
audio の timeout 待ちごとにこの video overflow を opportunistic に drain し、
FirstFrameReady に必要な post-seek video packet が audio back-pressure の後ろに
取り残されないようにする。

**入力終端 (demux exhausted)**: demux thread が `input.packets()` 空を検出 → `clock.notify_demux_exhausted()`
+ 両 channel に `Eof` を送る。動画は内部残フレームを失っても許容なので drain なし、
音声は `avcodec_send_packet(NULL)` + receive_frame ループで残サンプルを drain
(= 末尾の数十 ms の音声を出し切る)。demux thread はその後 `peek_seek_request_pending`
の idle wait に入り、cancel か新 seek 要求まで待機。

**再生終了 (engine Eof)**: 入力終端は先読み完了であり、packet queue、表示待ち frame、
audio buffer はまだ残り得る。再生終了を所有するのは `EngineActor` の `EngineState::Eof`
(published `state_code::EOF`) だけ。`VideoPlayer::tick` の既存 drain / quiet 条件が成立した後に
`DecoderEvent::EofReached` で確定する。`VideoPlayer::is_at_eof()` はこの state を読む。
入力終端後に一時停止した `Paused` は再生終了ではないため、play / Space はその位置から再開する。
真の `Eof` でのみ 0 への replay を選ぶ (`toggle_play` と `set_playing(true)` の両方)。
`!clock.is_playing() && clock.is_demux_exhausted()` は `Paused` / `Seeking` 等でも成立し、
engine `Eof` と等価ではない (backlog §1.310)。

| 入力終端の consumer | 必要な意味 / 判定 |
| --- | --- |
| `toggle_play` / `set_playing(true)` の replay | 再生終了。`is_at_eof()` を使う |
| `seek_relative` の端での override 回収 / tick の stuck-seek 回収 | 入力終端。`is_demux_exhausted()` を維持 |
| native tick の quiet gate / drain deadline | 入力終端から出力消費を待つ。`is_demux_exhausted()` を維持 |
| 非 native tick (音声のみを含む) の quiet gate | 入力終端から frame / audio drain を待つ。`is_demux_exhausted()` を維持 |
| audio pump の短い残量の `BufferReady` | 入力終端。閾値未満でも準備を進めるため `is_demux_exhausted()` を維持 |

通常 fullscreen / detached / 動画→音声モードの入力は共通 player の transport を通る。
native の先頭へ戻る command は明示 `seek(0.0)` のまま。loop / repeat は既存の drain gate と
loop target を維持し、次 item 自動送りと resume 保存は engine EOF を使う。mIV Remote 配信の
transcode generation の `metrics.ended` は配信生成の終端であり、ローカル player の入力終端ではない。
seek 要求は入力終端をクリアし、同じ demux worker を起こすため EOF 後も decoder 再生成は不要。
設計の簡素化として既存 engine state を唯一の再生終了 owner に再利用し、追加の終端 bool や
時間待ち、操作制限は設けない。pause/resume をモーダル化すると通常操作を変えるため採用しない。

**通常 EOS と seek の SWR 所有境界（2026-10-04 follow-up、公開済み v4.3.0 には未収録）**:
48kHz → 44.1kHz の末尾バーストで、codec だけの Flush が SWR の履歴を残し、
実 EOF Full-loop の次世代先頭へ旧音声を出すことを回帰で確認した。audio worker は
codec / SWR / `AudioResampleTimeline` を同じ Flush で初期化する。通常 EOS は codec
を drain した後に SWR の実出力が0になるまで drain し、既存の trim / serial fence /
queue accounting を持つ共通 PCM sender へ流してから decoded EOS を公開する。
seek / cancel / stop は排出せず破棄する。pause は共通 PCM sender の pending frame を
捨てず、bounded send の空きまたは resume を待つ（pause 中の空きへ enqueue しても
callback は非 Playing gate で保持）。seek / cancel は待機中も fence と accounting rollback を行う。
timeline は入力端と実 sample 数で進む出力端を
一つの owner に保持する。timestamp の stream time-base 丸めを吸収し、forward gap は
旧 SWR の排出・初期化後に新 source PTS へ anchor する。PDC と最終 limiter の遅延は変更しない。

**swresample 出力 frame の pre-allocation (⚠ 重要)**: `emit_audio_frame` は
`setup.resampler.run(input, output)` を呼ぶ前に **output frame を正しいサイズで
明示確保** する。`ffmpeg-the-third 3.0.2` の `Context::run()` 実装は `output.is_empty()`
の場合に `output.alloc(format, input.samples(), layout)` で確保するが、これは
sample-rate 変換時に出力サンプル数として誤った値 (= 入力サンプル数そのまま) を
使う上流バグ。32kHz AAC → 44.1kHz cpal 出力の場合、本来 `1024 × 44100 ÷ 32000 ≈ 1411`
samples 必要なのに 1024 しか確保されず、約 27% (= `1 - in_rate/out_rate`) のサンプルが
swr 内部 delay に取り残される。これが累積し audio 残量が想定より速く尽きて、動画
末尾が無音になる事象を引き起こす (2026-05、bipbop 32kHz AAC で再現確認)。

回避策として `emit_audio_frame` では `resample_output_buffer_samples` helper で
標準 FFmpeg パターン (av_rescale_rnd 相当):

```text
out_samples = ceil(in_samples * out_rate / in_rate) + delay_output + SAFETY
```

を計算し、`av_frame_get_buffer` 済みの frame を渡すことで `Context::run()` の
誤った alloc 経路をスキップしている。⚠️ `Delay::output` は **既に出力サンプル
単位** なのでレート換算をかけずにそのまま加算する (delay にもレート換算を
かけてしまうと downsample 96k→44.1k で過小見積もりになり swr 内部 delay 残留が
再発する。Codex P2 指摘で修正済み)。

回帰テストは `decoder_candidate_tests::` の以下 6 件で固定:
- `resample_buffer_size_{upsample,downsample,same_rate,adds_delay}_*` — formula
  単体テスト (ffmpeg 不要、純粋計算)
- `resample_run_with_preallocated_output_returns_full_output_samples_upsample`
  — 32k→44.1k 実 swr で in_samples のまま返らないことを確認
- `resample_run_downsample_no_cumulative_drift` — 96k→44.1k で 8 iteration
  回した累積出力が理論値内に収まることを確認 (delay 過小見積もり回帰検知)

`FastDownmixToStereo` path は同一レート時のみ動作するので bug の影響を受けない。

**Drop / shutdown 順**: VideoPlayer drop → `cancel.store(true)` → demux thread が
break → 関数末尾で `audio_pkt_tx` / `video_pkt_tx` を順次 drop → 各 decode thread が
channel disconnect で recv() 抜け → exit。demux thread が両 decode thread を
**audio → video** の順で `join()` する (cpal stream の bookkeeping を Drop より前に
完了させたい)。

**HW / SW デコード選択**: `hw_decode` 有効時でも、対象 decoder が D3D11VA config を
持たない codec は最初から SW decoder で開く。一方、D3D11VA config を持つ codec は
まず HW 経路を試し、HW device 初期化 / decoder open / 最初のフレーム表示後の
decode 途中の致命失敗を SW fallback で隠さずエラーとして扱う。例外として、最初の
フレーム前の `get_format` で D3D11 が候補に出なかった場合だけ、FFmpeg がそのストリームを
HW 非対応と判定したものとして SW decoder で 1 回開き直す。これにより
古い `msmpeg4v2` 等の HW 非対応 codec は再生可能に保ちつつ、H.264 / HEVC / AV1 / VP9
など HW 対応候補がある動画では「個別 open なら HW で動くはずのものが勝手に SW へ落ちる」
回帰を防ぐ。`HwDevice` は AVBufferRef の RAII ラッパーで、video decode thread に
move して保持する (= AVBufferRef refcount は thread-safe)。

**AV1 decoder 選択**: `hw_decode` 有効時、AV1 は既定 decoder (`libdav1d` になり得る)
の前に native `av1` decoder を HW 専用 candidate として試す。解決済み候補のどれかが
D3D11VA config を持つ場合は HW のみ、全候補が D3D11VA config を持たない場合だけ
既定 decoder で SW decode する。H.264 / HEVC 等は既定 decoder 1 個だけを使い、同じ
HW/SW 選択規則を適用する。

**HW デコード診断**: open 時に stream codec id (`h264` / `hevc` / `av1` / `vp9`
等)、FFmpeg が選択した decoder 名、D3D11VA HW config の有無、実際に初期化を試みた
decode path を通常ログと perf `video/open` に記録する。左パネルの動画情報と
P キーの perf overlay にも codec / decoder / HW-SW / GPU-CPU / D3D11VA 候補を表示する。
AV1 などで `libdav1d` 等の SW decoder が選ばれているのか、H.264/HEVC 等で本来 HW 候補が
あるのに fallback しているのかを切り分けるための初期診断として使う。

**fast-swap 時の HW decoder lifecycle 制御** (2026-05-13 追加 / 2026-05-15 root cause 特定):
fullscreen 動画から動画へホイール連射で fast-swap を重ねたとき、video decode thread の
`avcodec_send_packet` が hard-stuck し、新動画が「デコード開始中...」のまま固着する事象が
観察された。

**根本原因 (2026-05-15 特定)**: FFmpeg の D3D11VA decode (`avcodec_send_packet` /
`avcodec_receive_frame` が内部で `ID3D11DeviceContext` / `ID3D11VideoContext` を触る) と、
mIV 側 `GpuVideoDevice::blit_nv12_to_rgba` の context 操作が、**同じ `GpuVideoDevice` の
`ID3D11DeviceContext` を共有しているのに直列化されていなかった**。`ffmpeg_d3d11.rs` の
`AVD3D11VADeviceContext.lock/unlock` が `None` で、FFmpeg は context アクセスを直列化せず、
`processor_cache: Mutex` は blit 同士しか直列化しないため FFmpeg decode 側を守れない。
fast-swap 連射で複数 decoder + presenter blit が同 context を並行使用 → driver 内で
hard-stuck。固着動画では video decode thread が `first packet for serial=0` 直後から戻って
こず、seek flush も処理できず、二次的に engine が `Buffering` から抜けられず音声パイプライン
も詰まる (demux が `audio_pkt_tx` 満杯で待機)。

対策は 3 段構え:

1. **D3D11VA context の直列化** (本命、2026-05-15)
   `GpuVideoDevice` に `d3d_lock: UnsafeCell<SRWLOCK>` を持たせる。`ffmpeg_d3d11.rs` は
   `AVD3D11VADeviceContext.lock/unlock` callback にこの SRWLOCK を渡し (`lock_ctx` =
   `GpuVideoDevice::d3d_lock_ptr()`)、`blit_nv12_to_rgba` も context 操作区間で
   `lock_d3d_context` で同じ SRWLOCK を握る。これで FFmpeg decode と blit の
   `ID3D11DeviceContext` / `ID3D11VideoContext` 操作が直列化され、driver hard-stuck が
   構造的に解消する。C callback 跨ぎで lock/unlock を別々に呼ぶため RAII guard を返せない
   `SRWLOCK` を使う (`SRWLOCK::default()` = `SRWLOCK_INIT`)。`acquire_shared_output`
   (最大 500ms wait) は lock の外で済ませ、FFmpeg decode を不必要に長くブロックしない。

2. **`LIVE_VIDEO_DECODE_THREADS` カウンタによる throttle + 待ち合わせ**
   `src/video/decoder.rs` のグローバル `AtomicUsize` で生存中の `run_video_decode` 数を
   追跡する。`VideoDecodeAliveGuard` RAII guard が関数入口で `+1`、関数終了 / panic
   unwind で確実に `-1` する。`try_start_native_video_fast_swap` /
   `try_start_video_tile_fast_swap` は `MAX_LIVE_VIDEO_DECODE_THREADS=1` を超えていれば
   (= `>= 1`) 新 decoder を即時 spawn しない。本カウンタは **正常再生中の player の thread も
   含めた総 live 数**。健全な thread は cancel 観測後すぐ exit するので、swap 開始時点では
   通常 `live_count=1` (現在再生中の 1 個だけ)。2026-05-15 の実機ログで、
   `live_count=2` (= 旧 decoder と新 decoder が重なる状態) でも `send_packet` /
   keyed mutex 待ちが秒単位に伸び、最終的に DXGI device removed へ進むことを確認した。
   複数 HW decode 自体は一般に可能だが、mIV の fast-swap は decoder create/drop と
   shared-output 回収が密に重なるため、安定性優先で閾値を 1 にした。throttle 判定は
   「target / from がともに動画」と確定した後に行うため、動画→画像のような fast-swap
   対象外の navigation は影響を受けない (Codex P1 review 反映)。動画→動画で上限到達時は
   `NativeVideoSourceSwapPending` に積む。旧 player から `NativeVideoOutput` だけを
   退避し、旧 decoder には cancel を立てて `fs_cache` から drop する。native presenter
   HWND / DComp tree はそのまま表示し、`App::update` で `LIVE_VIDEO_DECODE_THREADS` が
   0 になるのを待ってから新 `VideoPlayer` を作り、退避した `NativeVideoOutput` に
   `SwitchSource` を送る。これにより **同時 HW decoder 1 本**のまま、normal open
   fallback で旧 presenter が閉じる 150-300ms の穴 (背後アプリちらつき / 黒画面) を
   作らず最新 target へ切り替えられる。旧 thread が抜けるまでユーザーには
   「切り替えが少し待つ」体感が出るが、
   SW fallback には**絶対に落とさない**: 個別 open でなら HW で動く動画を勝手に SW に
   切り替えると seek 性能が大きく劣化するため。

   2026-05-15 の長時間ホイール試験では、同時 decoder 数を 1 にしても
   **中間 target ごとに decoder create/drop が走る**だけで D3D11VA / shared-output
   経路が荒れ、65 秒で `video_decode_spawn=162`、`shared_output_pool_grow/evict`
   が各約 400 回、最終的に `CreateOutputView: E_OUTOFMEMORY` が出た。通常の
   動画→動画ナビゲーションは `NativeVideoSourceSwapPending` を常に経由し、
   `requested_at` から 120ms の quiet period を待ってから最新 target だけを open
   する。ホイール連射中は pending の `target_idx` を更新するだけで decoder を作らず、
   既存 native presenter に `NativeOverlayNavigationPreview` を表示する。プレビューは
   resume 位置の自動保存サムネがあればそれを全画面 fit で出し、無ければ黒背景 +
   ファイル名バーにする。これにより静止画ホイール移動に近い「移動先を文字/静止画で
   確認できる」状態を保ちつつ、decoder create/drop は 120ms quiet 後の最新 target
   だけに絞る。プレビューは `SwitchSource` 発行時点では消さず、新 source の最初の
   frame が native presenter に `Present` されたあと、短い compositor latch
   window (`NAVIGATION_PREVIEW_CLEAR_DELAY` = 40ms) を置いて消す。`SetPlaybackStatus` は
   UI thread 由来で、pending 中の共有 `NativeVideoOutput` が旧 source の
   `first_frame_presented=true` を一時的に返すことがあるため、preview の clear 条件に
   使わない。また `Present` 直後に overlay を消すと、DWM 側で overlay 消去だけが先に
   合成され旧 source の最後の frame が 1 compositor pass 露出しうるため、この小さな遅延で
   新 video visual の latch を待つ。タイル fast-swap は既存の `video_tile_swap_pending` が UI 期待と異なるため、
   この 120ms coalesce の対象外とする。

   **UI thread での待ち合わせは導入しない** (2026-05-15、Codex 指摘 #1 反映): 一時的に
   `wait_for_live_decoders_below(max, timeout)` で 5-10ms polling sleep する helper を
   導入したが、UI thread での同期 sleep はホイール連射時の応答性を悪化させたため撤回。
   - **fast-swap (両系統)**: 非ブロッキングな `load` 判定のみ。閾値以上なら新 decoder
     自体は開始せず、`NativeVideoSourceSwapPending` で旧 native presenter を保持したまま
     空きを待つ。
   - **通常 open** (`start_fs_load` → `build_video_player_for_open`):
     `LIVE_VIDEO_DECODE_THREADS >= MAX_LIVE_VIDEO_DECODE_THREADS` かつ HW decode 有効なら `NativeVideoOpenPending`
     に積み、後続 `App::update` tick で再判定する。UI thread は sleep / join しない。
     live decoder 数が下がった時点で `start_fs_load` を再開し、10 秒下がらなければ
     `regular_open_deferred_timeout` を出して fullscreen を閉じる。これにより
     ESC 後の通常 open が `live_count=3/4` まで decoder を増やす経路を塞ぐ。

   **Resume プレビューサムネ**:
   `save_all_video_resume_positions()` は `VideoPlayer::last_displayed_pts_secs()`
   (無ければ clock position) を resume 位置として保存し、同時に
   `TileThumbCache::store_resume_webp()` で動画 1 本につき最新 1 枚の WebP を
   `video_resume_thumbs` テーブルへ upsert する。タイル一覧用の
   `video_tile_thumbs(path, tile_w, timestamp_ms)` とは別テーブルにする理由は、
   resume 位置が数秒ごとに変わるたびタイル用 timestamp 行を増やさないため。
   `video_resume_thumbs` は `path` を primary key にし、`tile_w` は品質判定列として
   使う。lookup 時に mtime 不一致または現在の preview 幅より狭い行を見つけた場合は
   その場で削除し、古い/低品質な 1 行が残って次回生成を妨げないようにする。
   preview 抽出幅は `VIDEO_RESUME_PREVIEW_EXTRACT_WIDTH` (= 1280) で、4K/8K 原寸
   RGBA を overlay へアップロードして VRAM pressure を再発させない一方、全画面
   背景として動画識別に十分な解像度を確保する。wheel update 中に同じ動画/PTS の
   WebP を UI thread で繰り返し decode しないよう、App は直近 8 件だけ session-local
   RGBA preview cache を持つ。永続 DB は WebP のままなので、起動をまたぐメモリ増加はない。
   `video_grid_open_starts_from_beginning` が ON の場合、一覧からの通常 open (`from_grid=true`)
   だけは保存済み resume 秒を `VideoPlayer::open` に渡さず先頭から開く。ホイール /
   キー移動や fast-swap は `from_grid=false` のため、誤移動から戻れるよう従来どおり
   resume 秒と preview を使う。
   open-time resume は `apply_command(Play)` を追加発行せず、通常 open / タイル / 遅延 open が
   渡した `OpenOptions.autoplay` を尊重する。通常 open は自動再生し、タイル表示や normalize
   scan など再生開始を保留する経路では、native presenter が最初の post-seek frame を `Present`
   した時点でその PTS に凍結して seek override を解除する。
   resume保存はposition/duration guardに加えて、EngineActorのpublished stateがEOFなら
   durationに関係なくentryを削除する。対象は5秒周期、save-all、parked/passive teardownの
   全経路。open時はVideoPlayer/EngineActor共通sanitizeで、duration既知かつ末端guard内の
   resumeを無視する。なおVideoInfo/HUD durationはavformat情報受領時の値で、decode EOFの
   実位置を尺として学習・書き戻す機構は現時点では無い。

3. **旧 player の eager drop**
   `start_native_video_source_swap` は `take_native_output` で旧 player から
   `NativeVideoOutput` を抜いた直後、`build_video_player_for_open` で新 player を作る
   **前**に `fs_cache.remove(&from_idx)` を呼ぶ。旧 `VideoPlayer::drop` の cancel フラグ
   設定が新 video decode thread の spawn より前に起き、旧 thread が安全点に居れば
   早めに自発 exit する。旧コードは末尾まで drop を遅延していたため、新旧 thread の
   生存期間が build + attach + switch 全工程分だけ不必要に重なっていた。

#1 の直列化で hard-stuck は構造的に解消したが、stuck thread を能動的に殺す手段は無い
(FFmpeg context を他 thread から close するのはクラッシュリスク)。万一 #1 で防ぎ切れない
stuck が起きて live count が 2 まで累積した状態 (= 例: stuck 1 + 現在再生中 1) では
fast-swap が no-op になり、stuck thread が抜けるまでホイールが効かない。診断用に
`run_video_decode` は異常に遅い `send_packet` (>100ms) を 1 行警告ログする。

JoinHandle 保持 + background cleanup pool による join-with-timeout は将来追加候補で、
カウントが永続的に高止まりするときの「stuck と判定して count を強制的にリセットする」
診断系を追加するときに合わせて入れる。本対策は cancel 観測可能な thread の自発 exit に
依存して count を回す最小実装。

**`get_hw_format` 候補選択** (Codex 解析 2026-05-15、別件の固着の根因):
当初の `get_hw_format` callback は「D3D11 が候補に無いとき先頭候補に fallback」していた。
だが `fmt_list` の先頭は `DXVA2_VLD` / `CUDA` / `VAAPI` / `VULKAN` のような **別の
HW pixel format** であることがある。それを返すと FFmpeg は「mIV が選んだ HW format に
対応する `hw_device_ctx` が無い」状態となり、`avcodec_send_packet` が AVERROR(ENOSYS)
("Function not implemented") を**無限に**返し続ける (実測: 1 再生で 4158 件のログ + UI が
「準備中」のまま固着)。本実装は D3D11 のみ受け入れ、無ければ `AV_PIX_FMT_NONE` を返して
明示的に decoder 初期化を失敗させる。2026-05-17 以降は、この拒否を
`HwFormatProbeState` に記録し、最初のフレーム前に限り SW decoder で 1 回だけ開き直す。
`get_format` は decoder open から初回 packet 投入までの間にも複数回呼ばれ得るため、
「以前 D3D11 が提示されたか」ではなく「最初のフレーム前に D3D11 非提示の候補リストが
返ったか」を startup 互換性判定として扱う。最初のフレーム表示後の失敗は resource
pressure 等の runtime HW failure とみなし、SW フォールバックは行わない。

**`send_packet` エラー分類と thread exit** (Codex 助言 + P1 review 2026-05-15):
旧コードは `send_packet` エラー時に一律 `continue` で全パケットを処理し続けていたため、
HW decode runtime 失敗 (GPU resource pressure 等) があっても
decode thread は exit しなかった。結果として `LIVE_VIDEO_DECODE_THREADS` が減らず、
fast-swap throttle が永遠に refuse 状態のままになり「動画が一切切り替わらない」
固着につながった。

本実装はエラー種別で分岐する:

- **EAGAIN** (AVERROR(EAGAIN) = errno 11): 致命ではない。decoder 内部の output buffer が
  満杯で「先に `receive_frame` で drain しろ」の意味。packet を `pending_resend_packet:
  Option<(u64, Packet)>` に **保存時の seek serial 付きで** 保持し、同 iteration で
  `receive_frame` ループに進んで drain、次 iteration の頭で recv を skip して再送する。
  **再送前に seek 進行チェック**: `pending_serial != current_seek_serial` か
  `pending_serial != clock.current_seek_serial()` (= UI 側で `request_seek` 済だが Flush
  はまだ ctl_rx 経由で到着していない過渡状態) なら pending を破棄して通常 recv 経路に
  戻し、Flush を確実に処理させる (Codex P1 2026-05-15)。これを怠ると stale な packet を
  flush 前の decoder に注ぎ込んで「seek 後に古いフレームが混ざる」再発要因になる。
  Flush ハンドラも `pending_resend_packet = None` で同様の防御 (双方向のガード)。
  致命系カウンタには加算しない。
- **InvalidData after first frame**: 初回フレーム表示後の `AVERROR_INVALIDDATA` は、
  壊れた GOP / 一部非互換 packet で発生し得るため、HW resource pressure とは分けて扱う。
  HW decode 中に最初の `InvalidData` を見たら SW decoder で 1 回だけ開き直し、同 packet
  を再送する。SW 側でも `InvalidData` が続く場合は packet をスキップして再生継続を試みる。
  最初のフレーム前の `InvalidData` は起動失敗として従来通り致命系に分類する。
- **致命系** (ENOSYS / EINVAL / External / その他): `MAX_CONSECUTIVE_SEND_PACKET_ERRORS=5`
  で連続失敗を打ち切り、`send_packet_exhausted` perf event を出して thread を exit。
  `receive_frame` で 1 枚でも取れたらカウンタリセット (transient な driver pressure を許容)。

これにより:
- 高負荷時の EAGAIN を「decode 失敗」と誤判定しなくなる
- 致命系は確実に thread が exit し、LIVE カウンタが減って fast-swap throttle が再び通る
- thread exit 時に `AvClock::set_decode_failed(true)` で上位に通知。`VideoPlayer::tick()`
  がこのフラグを `error` に転写し、native overlay の「準備中」表示を
  「動画のハードウェアデコードに失敗しました」に切り替える。

**GPU resource pressure 対策と容量設計** (Codex 助言 2026-05-15):
fast-swap 連発時 (= 解像度違い動画をホイールで連射) に `wgpu Out of Memory` panic が
観測された (実測 82 秒で OOM)。perf log 解析で:
- `shared_output_pool_grow=692 / evict=668` (45 秒で全 pool が 15 回入れ替わるペース)
- 同一動画再生中の grow が 633/692 (= 同サイズで 23↔24 を oscillation)
- 最終的に `DwmPresent` が 1 秒ブロック → wgpu allocation 失敗 → panic

真因は wgpu 自体ではなく **D3D11 側 (`shared_output_pool` + `shared_texture_cache` +
`retired_video_surfaces`) が adapter memory を圧迫し、後段の wgpu allocation が
失敗した** こと (Codex 補正)。本来の対策は容量設計の統合 + pressure 時 degradation:

| パラメータ | 旧値 | 新値 | 4K BGRA での想定上限 |
|---|---|---|---|
| `OUTPUT_RING_SIZE` (D3D11 共有 pool) | 24 | **16** | ~512 MB |
| `RETIRED_VIDEO_SURFACE_DEPTH` (swap chain 世代) | 3 | **1** | ~95 MB (旧 ~380 MB) |
| `SHARED_TEXTURE_CACHE_CAPACITY` (presenter 側) | 64 | **8** | ~256 MB (旧 ~2 GB) |
| `video_tx` capacity (decoder → presenter) | 24 | **8** | (pool slot 占有) |
| `MAX_NATIVE_SOURCE_QUEUE` (presenter 内) | 無制限 | **8** | (pool slot 占有) |

加えて `SwitchSource` ハンドラで `presenter.clear_shared_texture_cache()` を呼び、
動画切替時に前動画の共有 texture キャッシュを即時破棄する。1 件以上破棄したときは表示側の context で
`Flush` を 1 回呼ぶ。音声モードのまま切り替えて `Present` が無い場合にも GPU メモリを返すため (§1.1311)。

**`source.queue` の back-pressure**: 旧コードは `video_rx.try_recv()` を空になるまで
drain して queue に積み込んでいたため queue が 23 frame まで肥大化。`MAX_NATIVE_SOURCE_QUEUE`
で cap し、超えたら drain を停止することで `video_tx` (cap=8) に逆圧をかける。decoder
側は `try_send` 失敗で古い frame を drop / 待機して自然に pacing する。この cap は visible と
停止中の hidden に適用し、再生中の hidden は上記の consume-and-hold 全件 drain を使う。

**Paused/Eof 中の GPU 出力前 park** (2026-06-24):
GPU 経路では `try_gpu_blit_path` 成功後の pacing loop に pause park があるが、この時点では
既に `shared_output_pool` slot を 1 枚取得済み。paused 中に `source.queue=8`、
`video_rx=7`、`present_retire=1` などで pool 16 枚が埋まると、pause park に到達する前の
`acquire_shared_output` が 500ms timeout し、`ResourcePressure` を 60 回積んで
`decode_failed` になる。これを避けるため、GPU shared output slot を取得する前にも
`engine_state in [Paused, Eof]` と post-seek 1 枚目の `video_tx` 空きを確認し、
必要なら D3D11VA の `AVFrame` を保持したまま短周期 sleep で park する。post-seek 1 枚目と
startup 1 枚目は従来通り bypass し、seek override / 初回表示の解除を妨げない。

**`GpuVideoError::ResourcePressure` バリアント** (新規追加):
shared output pool exhausted、`E_OUTOFMEMORY` (0x8007000E)、
`D3D11_ERROR_TOO_MANY_UNIQUE_VIEW_OBJECTS` (0x887C0003)、`TOO_MANY_UNIQUE_STATE_OBJECTS`
(0x887C0001) 等を `Blt` から分離。`is_resource_pressure()` で判定可能。`E_OUTOFMEMORY`
は以下の経路すべてで振り分ける (Codex P1-2 review 2026-05-15):
- `acquire_shared_output` の pool exhausted (500ms timeout)
- `create_intermediate_rt` の `CreateTexture2D`
- `acquire_shared_output` 内の `create_shared_output` の `CreateTexture2D`
- `ensure_processor` の `CreateVideoProcessorEnumerator` / `CreateVideoProcessor`
- `blit_nv12_to_rgba` の `CreateInputView` / `CreateOutputView` / `VideoProcessorBlt`

**First-frame watchdog + ResourcePressure 連続上限 + recv timeout** (Codex 助言 B/4
2026-05-15、Buffering 固着の fail-fast):
実機テストで「decode thread が `LIVE_VIDEO_DECODE_THREADS` を詰めたまま自発 exit せず、
ESC 後の再 open でも live_count が累積して全 fast-swap が refuse される」固着が観測された。
原因は decode thread が `recv` で永久 block (両 channel 無音) または ResourcePressure
drop を無限ループするケースで、`send_packet_exhausted` (5 連続失敗) 経路を踏まないため。

対策 3 層:

1. **recv timeout 化**: `recv_video_decode_input` を `recv_video_decode_input_with_timeout`
   に置換し、`RECV_TIMEOUT=500ms` で必ず loop 頭に戻る。両 channel 無音でも cancel /
   watchdog の評価ができる。

2. **First-frame watchdog**: `'outer: loop` の頭で `!first_frame_delivered &&
   watchdog_start.elapsed() >= FIRST_FRAME_TIMEOUT (10s)` なら `set_decode_failed(true)`
   + `break 'outer`。`first_frame_delivered` は `video_tx.try_send` 成功後にだけ立てる。
   `first_frame` perf event を出しただけ、または GPU blit 成功後に queue full で落ちた
   だけでは watchdog を解除しない。何かしらの理由で 10 秒以内に first frame が
   `video_tx` に届かない thread を確実に exit させる。`LIVE_VIDEO_DECODE_THREADS`
   カウンタが解放され、後続 open が通る。perf event `first_frame_timeout`。

3. **ResourcePressure 連続上限**: `MAX_CONSECUTIVE_RESOURCE_PRESSURE=60` (≒ 30fps で
   2 秒分) を超えたら `set_decode_failed(true)` + `break 'outer`。最初の frame 前に
   drop だけが続くケースの fail-fast。GPU path 成功 (`try_send` Ok) で counter リセット。
   perf event `resource_pressure_exhausted`。

**Regular open pending** (Codex 助言 2、2026-05-15):
`start_fs_load` の動画専用パスは、古い video cache entry を drop して cancel を先に立てた後、
HW decode 有効かつ `LIVE_VIDEO_DECODE_THREADS >= MAX_LIVE_VIDEO_DECODE_THREADS` なら `VideoPlayer::open` を呼ばず
`NativeVideoOpenPending` をセットする。pending 中は 100ms 以下の cadence で `App::update`
から `LIVE_VIDEO_DECODE_THREADS` を再判定し、空いたら同じ idx / path / from_grid intent で
open を再開する。新しい動画要求が来たら pending は最新 1 件に置き換える。ESC /
fullscreen exit / items 差し替えで stale になった pending は破棄する。

R2e ownership 以後、regular-open pending の owner は window ID や
`native_video_parked_live_input_window_id` ではなく enqueue 時の `ViewerContextId` である。
Building 中は予約済み context ID、通常の poll 中は App に投影中の context ID を使う。
AtRest / Mounted、active / ParkedLive、window binding は別の軸なので、この pending owner を
変更しない。live-media fork で payload 自体が新 context へ分岐するときだけ、同じ registry
transaction 境界で owner を transfer する。detached host 待ちは owner context が投影された
frame だけが進め、登録済み host HWND の client rect が正サイズになれば decoder gate と open
再開へ進む。

perf event:
- `regular_open_deferred`: live decoder 上限で通常 open を保留
- `regular_open_deferred_start`: 保留していた open を開始
- `regular_open_deferred_timeout`: 10 秒待っても空かず中止

**Fullscreen source-swap pending** (2026-05-15、同時 HW decoder 1 本運用の表示穴対策):
動画→動画の fullscreen / tile fast-swap で `LIVE_VIDEO_DECODE_THREADS >=
MAX_LIVE_VIDEO_DECODE_THREADS` の場合、normal open 経路へ fallback しない。normal open
は旧 `VideoPlayer` と一緒に native presenter も閉じるため、新 presenter が起動して
最初の frame を present するまで 150-300ms 程度 fullscreen が抜け、背後のアプリや
黒画面が見える。

代わりに `NativeVideoSourceSwapPending` を使う:

1. 旧 `VideoPlayer` から `take_native_output()` で `NativeVideoOutput` を抜き、App 側の
   pending に退避する。
2. 旧 `VideoPlayer` は `fs_cache` から drop して decoder / audio を cancel する。
3. pending 中も `ensure_native_video_front` / fullscreen backdrop 判定 /
   `native_video_presenter_hwnd()` は退避した native output の HWND を presenter として扱い、
   DspBridge owner / main cloak の同期を維持する。`fs_cache` には一時的に target idx の
   `VideoPlayer` が存在しないため、ここを `fs_cache` だけで判定すると main HWND cloak と
   黒 backdrop raise が毎フレーム走り、HUD とシークバーだけ進む黒画面になる。
4. `App::update` で live decoder 数が空いたら新 `VideoPlayer` を作り、
   `attach_native_output()` + `SwitchSource` で同じ presenter HWND に新 source を接続する。

pending 中にさらに動画へ移動した場合は target だけを最新へ更新する。画像へ移動した場合は
pending を破棄し、通常の fullscreen 遷移に戻す。perf event:
- `source_swap_deferred`: source-swap を保留
- `source_swap_deferred_update`: pending 中の target 更新
- `source_swap_deferred_start`: 保留していた source-swap を開始
- `source_swap_deferred_timeout`: 10 秒待っても旧 decoder が抜けず中止

**`SharedOutputSlotGuard` (slot 解放 RAII guard)** (Codex P1-1 review 2026-05-15):
`acquire_shared_output` は内部で `in_use=true` + keyed mutex `AcquireSync(0)` した slot を
9-tuple で返す。後段の `CreateInputView` / `CreateOutputView` / `VideoProcessorBlt` /
`Signal` が `?` で早期 return すると、`D3d11Frame` が作られないため `Drop` で
`in_use=false` が走らず **slot が永久占有 (LEAK)** していた。`ResourcePressure` を frame
drop に倒したことでこの失敗パスが日常的に踏まれるようになり、pool slot を 1 つずつ消費
していって最終的に「常時 pool exhausted」状態 → 新動画が「準備中」のまま固着する症状を
発生させていた (実機テスト 2026-05-15 で `live_video_decode_threads` が 4 まで累積し
回復不能になることを観測)。

`SharedOutputSlotGuard` を acquire 直後に作り、状態を 2 フェーズで追跡:
- Phase A (`holding_write_key=true`): `acquire` 後 ～ `ReleaseSync(1)` 前。失敗時 Drop で
  `ReleaseSync(0)` + `in_use=false` + condvar notify。
- Phase B (`holding_write_key=false`): `ReleaseSync(1)` 成功直後。write key は reader
  側に渡っているので、Drop では `ReleaseSync` を呼ばず `in_use=false` のみ。次回 acquire は
  `recover_shared_output_keyed_mutex` 経由で `released_to_reader=true` の slot を取り戻す。

成功時は `BlitOutput` 返却直前に `slot_guard.disarm()` で armed=false にし、slot
ownership を `D3d11Frame::Drop` へ移譲する。診断用 perf event `shared_output_drop_unfinished`
が armed のまま Drop された場合に emit される (= leak 復旧を観測可能)。

**Pressure 時の degradation = frame drop に統一** (Codex 助言、旧 CPU readback 廃止):
`try_gpu_blit_path` が `GpuVideoError::ResourcePressure` を返したら、decoder 側は
**CPU readback fallback を採らず frame を drop して continue する**。CPU 経路は
`av_hwframe_transfer_data` + `swscale` + GPU upload を要求し、pressure 中の adapter
memory をさらに食って OOM 連鎖を加速させる (= スパイラル)。frame 1 枚を捨てる方が
体感上はるかに軽傷。perf event は `video_decode/frame_dropped_resource_pressure`。
通常の GPU エラー (一過性) は従来通り CPU fallback で救う。

**`drain_full_hit` perf event の rate-limit**:
旧コードは demux drain 失敗のたびに perf event を吐いていたため、1 セッションで
417,515 件を観測。perf log 自体の I/O が UI 応答性を悪化させていた。200ms 連続発火
抑制を入れて、集計目的としては十分な粒度に絞る (= 状態変化は `queue_state` event で
別途記録される)。

**SW fallback policy (HW 要求時)** (2026-05-16 修正):
当初 `preferred_video_decoders` の default candidate は常に SW fallback を許していたため、
`get_hw_format` を D3D11-only にしても HW init/open 失敗時に SW decoder で開く path が
残っていた。2026-05-15 にこれを一律禁止したが、`msmpeg4v2` のように D3D11VA config を
そもそも持たない codec まで再生不能になる過剰修正だった。現行実装は
`open_video_decoder_with_candidates` で候補を先に解決し、D3D11VA config を持つ候補が
1 つでもあれば SW fallback を禁止する。候補が 1 つも D3D11VA config を持たない場合は、
HW 非対応 codec と判断して SW decoder で開く。HW 非要求 (= 設定で HW disabled) のときも
最初から SW で開く。

2026-05-17 追加: `get_format` で D3D11 が候補リストに出なかった場合は、自前の
profile / SPS ルールではなく FFmpeg の候補リストを信頼する。最初のフレーム前に
D3D11 非提示の `get_format` を観測して `send_packet` が失敗したときだけ SW decoder を
開き直し、同じ packet を再送する。最初のフレーム表示後の失敗は従来通り HW runtime
failure として扱い、フォールバックしない。

2026-05-17 追加: MPEG-PS などで最初の video PTS が 0.30s の Buffering lookahead を
超えている場合、Frozen clock のまま初回フレーム送出前に pacing 待ちへ入ると、
engine が `FirstFrameReady` を受け取れず Buffering から進めない。startup の最初の
1 枚だけは pacing を bypass して `video_tx` へ送る。これにより初回表示と
Buffering→Playing の readiness を先に成立させ、2 枚目以降は通常の PACE_LEAD 管理に戻す。

**pacing 設計**: 既存の Phase 8.K 仕様 (`PACE_LEAD_SECS=0.30` / `AUDIO_SAFE_LO=0.25` /
`SEEK_BURST_LEAD_MAX_SECS=0.20` / `post_seek_frame_sent` flag / generation race
check) は **そのまま video decode thread に移植**。動作対象だけが変わる (= 旧構造の
demux+decode 同居から video decode 単独 thread に)。詳細は
[docs/video-engine-redesign.md](video-engine-redesign.md) の「Decoder pacing 規定」
節を参照。

Phase 9 分離後に追加した 9.A〜9.G + Codex P2/P? 修正 (set_audio_pts wall-rate cap、
LOADING/IDLE silence、Buffering 中 lookahead 許可、post-seek 1 枚目 unconditional、
forward seek 常時 backward+preroll、perf overlay seek freeze、seek epoch 二重 ++ 修正
等) は engine-redesign.md の「Phase 9 シリーズの追加修正」節に記述。

**PAUSED/EOF park**: 動画 decode thread だけでなく音声 decode thread も
`EngineState::{Paused,Eof}` では packet decode と `audio_tx` 送信を止める。`audio.rs`
の `fill_output` は PLAYING 以外で silence を返し processed queue を drain しないため、
音声だけが先読みを続けると `raw_pending → processed → audio_tx → audio_pkt_tx` の順に
逆圧が連鎖し、demux が audio packet 送信で停止して post-seek video packet が供給されない。
park 中も `seek_serial` 変化は即時に検知し、stale packet を捨てて `Flush` を受け取れるようにする。
さらに seek 世代が進んだときは audio pump が `audio_tx` に残った stale `AudioFrame` を
`try_recv` で一括 drain し、最初の新世代 frame だけ既存 intake 経路へ defer する。これにより
短い park 後の `Buffering` 中でも stale audio frame が `audio_tx` を塞ぎ続けない。

#### `audio.rs`

§1.1114 の共有・排他出力は、プロセス共通の `audio_device::AudioDeviceService` が持つ
`audio-device` スレッドの FIFO で開閉する。UI は要求と source を作り、demux が音声トラックを
見つけたところで `AudioOutputRequest` を開始し、初回結果を最大5秒待つ。音声なしでは機器を開かない。
要求前の input 調査を待つ pump の `wait_for_begin()` と、期限付きの結果待ちを分ける。
demux は `begin()` 前の入力エラー・panic を含む終了時に未確定の要求を NoAudio にするため、
pump の要求前待機は UI の tick を必要とせず終了する。player の終了も Closed で同じ待機を起こす。
demux は非 Ready の後に R を待ち直さない。Closed/cancel は準備を終え、音を出さない lane の
metadata 用レートは公開済み R、未公開なら呼び出し元の既定値を使う。この値を R として公開しない。
NoTrack/Closed は lane 喪失を発行しない。実際の喪失ではトラック選択を閉じてから時計へ公開する。
UI の選択 snapshot と受付、DSP の予約は出力要求の Ready 境界に従い、保存用 snapshot は別に保持する。
文字起こし・波形・Norm の適用済みトラック参照も保持中の snapshot を使い、出力喪失で open 時の値へ戻さない。
SeekCompleted は同 epoch の先行映像 readiness を保ち、音声 readiness は seek 完了後の通知を待つ。
BufferReady の channel 送信は buffer lock 内、UI の起床は unlock 後に行う。
共有の既定 endpoint は開く時点に ID へ解決する。Ready が運ぶ形式のレートで decoder と pump を初期化する。
起動時の方式・機器・レートを R の解決へ渡し、Open には方式・機器・表示名の snapshot だけを渡す。
Remote headless の Open は共有・Windows の既定を使う。保存機器が無ければ音なしにし、別 endpoint へ移さない。
排他は `audio_device/exclusive/native.rs` の stream ごとの `audio-exclusive` スレッドで開く。
COM の初期化から endpoint/client の解放までをそのスレッドに閉じ込め、MMCSS Pro Audio と
音声・停止の二つの event で動かす。最初の書き込みは Start 前、以後は周期ごとに全バッファへ書く。
MMCSS の登録失敗はログに残して登録なしで続ける。`stream_open.mmcss` に登録の成否を記録し、成功した登録だけ終了時に解除する。
音声 event の途絶は有界の待ちで喪失へ合流し、停止 event で解放できる。停止・join は service が行う。
R の 2 ch で float32 / int32 / 24-in-32 / packed24 / int16 を順に問い合わせ、PCM は通常の WAVEFORMATEX も試す。
変換と int16 の種固定 TPDF ディザ、alignment の client 再取得手順は `exclusive.rs` で fake と共有する。
排他を開けなければ、最初に解決した同じ endpoint の共有へ R で戻り、理由を通知する。
endpoint 解決後の調停は `audio_device/connection.rs` に集め、本番と fake は同じ台帳判定・source 初期化・共有への戻り・lease・喪失 callback を通る。
差し替えるのは物理 open だけ。source の失効も AudioBuffer の共通関数で行う。
COM エラーは COM の寿命内で String に変換して破棄し、喪失通知は機器・MMCSS・COM の解放後に一か所から出す。
IsFormatSupported は S_OK だけを対応とし、S_FALSE・形式非対応以外のエラーは原因を保って返す。
排他の既定レートは DEVICE_STATE_ACTIVE の機器だけから取る。render が全ゼロのブロックにはディザを加えず、種も進めない。
開始前の失敗は exclusive_open_failed に理由を残し、stream_open に対応する stream だけ stream_end を出す。
失敗した renderer の終了後に候補専用の空の AudioBuffer を作り直し、失効済みなら復活させない。
service の `ledger.rs` は、開いている物理の出力の一覧を 1 つ所有する (endpoint ごとの共有本数と排他の有無はここから数える)。既存の排他があれば新要求だけ音なし、
共有が一本でもあれば排他の初期化を試さず共有へ戻す。物理 stream の破棄後に台帳から除き、既存 player を奪わない。
**閉じた後 3 秒は無音で待機し、次へ使い回す (§1.1408)。** 一覧の各出力は「使用中」か「待機」。`Release` や次の命令、期限で一覧を整理し、
終わった要求の出力を待機へ移して、最初の失効から 3 秒で破棄する。機器の callback と player の間には `feed.rs` の口が 1 つあり、
待機中は旧 player を参照せずにゼロを書く。3 秒以内に同じ endpoint・同じ方式の要求が来れば、口の中身を新しい player に替えて使い回す。
共有と排他は同じ経路。同じ endpoint を別の方式で開くときは、閉じてから 1.1 秒たつまで待ち、待機中の出力を破棄してから開く。
機器の喪失では待機しない。排他の `Ready` は、`Start` の後の最初の引き取りを除いて、機器がバッファ 1 つ分を引き取った時に返す (上限は 停止の判定 + バッファ 2 つ分。超えたら放して 1 度だけ排他で開き直し、それも動き出さなければ共有へ戻る)。
設計: [audio-standby-1408-plan.md](audio-standby-1408-plan.md)。旧 player を捨てる入口を `request.close()` に揃える規則は
[audio-close-drain-1351-plan.md](audio-close-drain-1351-plan.md) §3.3。
warm-up の共有も台帳に数える。v6.4 は ASIO の feature と backend を持たず、全 feature を有効にしても ASIO は表示しない。
設定値の Asio は保持し、保存されていた場合は音なしと通知。環境設定の無関係な編集ではその値を変更しない。
通知の重複履歴は共通 service が所有し、受け取り時の一か所で判定する。キーは解決済み endpoint ID
(未解決なら保存機器 ID) と通知理由。テストは service ごとに履歴を分離する。
環境設定の一覧は service の Enumerate で取り、UI は受信結果と公開済み R だけを読む。
音声の出力の段は `video/audio-output` の検索 anchor で包み、方式を同じ行、一覧の更新を機器選択の隣に置く。
排他の受けるレートは 44.1/48/88.2/96/176.4/192 kHz を IsFormatSupported だけで問い合わせ、Initialize は呼ばない。
排他の機器の既定レートは PKEY_AudioEngine_DeviceFormat、取得できなければ GetMixFormat を使う。
共有の mix rate とは分けて保持し、再起動時のレート表示と R の解決を同じ規則にする。
機器の既定レートは列挙で取得できたときだけ表示し、取得中・失敗・機器不存在を内部の 48 kHz として表示しない。
ASIO 無効ビルドでは選択肢を隠し、未操作の保存値を維持する。機器と方式は次の Open、レートは再起動で反映する。
動作レート R は、設定と起動時 override の確定後に service の `ResolveRunningRate` で一度だけ解決し、
`OnceLock` で公開する。bridge の起動時読み込み・chain rebuild・EffeTune の worker は R を待つ。
3入口は `audio_device/plugin_loading.rs` を通り、レート指定の無い共通 API から R を loader へ渡す。
startup と rebuild は R の取得後にも世代を確認してから追加する。
service 内の読み手は待たず、未公開なら既定の設定でその場で一度だけ確定する。後続の解決要求は公開済みなら実行しない。
共有 Open は開く時点の endpoint を R で要求し、mix rate が違えば cpal 0.18.2 の WASAPI 自動変換を使う。
mix rate は表示用の `OpenedFormat.mix_sample_rate` に残す。warm-up は起動時の endpoint ID を 2 ch・R で開く。
初回 DSP 取得は metadata と出力の確定の両方を待ち、Pending の間も再生の意図と seek 先を保持する。
bridge は常に R で読み込むため、ローカルの段の適用判定へレート比較を追加しない。
Remote の時計なし配信は適用可能な段があれば bridge の R、なければ従来の 48 kHz を使う。

要求は NotRequested / Pending / Ready / NoAudio / Lost / Closed を所有する。
player の終了・出力喪失では source の buffer lock 内で失効し、render の消費から時計更新までを同じ lock 内で完了する。
物理 stream の停止・drop は FIFO へ渡す。demux・audio decoder は終了通知の切断または既存の短い待ちから喪失を観測する。
demux が音声 routing と壁時計への移行を所有し、動画の packet / flush を保持したまま音声を外す。
音声だけの終端は `AudioLaneFailure` でデコード終了と出力喪失を区別する。
RemoteHeadless は出力だけの失敗ではエラーにせず、配信用の has_audio と opened_audio_stream_index を保持する。
初回 metadata の採用では同 epoch の readiness latch を残して再評価する。
warm-up の stream も service が所有し、150ms の保持期限を FIFO の受信待ちで管理するため、待機時間は後続 Open を塞がない。

- EffeTune 適用時の DSP 順序は normalize → 強弱の持ち上げ (`NormalizeBoost`) → ユーザー VST3 → 任意の EffeTune 前段
  SafetyLimiter → EffeTune → 手動 boost → 常時有効の最終 SafetyLimiter → 出力音量。
  前段は別 instance の ceiling 0 dBFS / lookahead 5 ms / release 100 ms で、
  `effetune_pre_limiter_enabled`（既定 ON）は App の `EffetuneAudioSlot` の atomic に公開し、
  local pump / Remote `ClocklessAudioProcessor` が通常処理・EOS の各ブロックで読む。
  環境設定の OK 後に反映し、画面・配信の再開は不要。動画・音楽・動画の音声表示モード、
  メイン・全画面・別窓で同じ slot を共有する。Remote は生成済み音声には遡及しない。
  OFF でも前段 delay / PDC / EOS 保持量は同じ約5msを維持し、同じ delay-line の制限済み音と
  raw 音を約5msでクロスフェードする（ON 完了までの ramp 中は 0dB 超を含み得る）。
  codec / resampler / timeline / DSP graph は設定切替で reset しない。
  原音を保持した scratch だけを制限するため、EffeTune 失敗時はユーザー VST3 後へ戻り、
  前段・EffeTune の遅延をともに除外する。成功時だけ前段の実サンプル数による遅延を PDC に加算。
  2 秒 admission は従来どおり plugin のみ（強弱の持ち上げ、両 limiter と stretch は上限外）。
  seek / 非適用 / EffeTune 世代変更では前段 delay を reset。Remote 世代ごとの再作成も初期化する。
  最終 limiter はエフェクト・音量・normalize gain に関係なく毎ブロック処理し、実 lookahead
  frames / rate（約 5ms）を常に PDC に加える。前段の非適用・失敗でも最終段は残る。
  HUD ピーク表示は最終 limiter の 1dB 以上の低減のみ。詳細は `effetune-integration-plan.md` §13。
  EOS 排出・完了 wake・Remote の終端予約拡張・最終段常時適用は公開済み v4.3.0 には未収録。

- 通常 EOS は、まず強弱の持ち上げの固定遅延分の無音を速度変更後の通常 DSP 経路に一度流す。
  VST3 と mIV Sound は最後の実ブロックで適用され、報告遅延（mIV Sound は世代も）が一致する場合だけ通す。
  手元の再生・Remote ともに、排出ブロックの時刻補正には最後の実ブロックのプラグイン遅延の合計を使う。飛ばした段の排出フレーム数は 0 とし、残音の排出時刻はその補正を引き継ぐ。
  続いて `AudioDspTail` が前段 limiter の保持音声を同じ EffeTune generation へ流し、
  常時有効の最終 limiter の保持音声も必ず出力する。上流段の排出（前段 lookahead + EffeTune の報告遅延）と、
  最終 limiter に直接無音を入れる排出を分け、最大 10ms 相当のブロックで処理する。
  local は既存の processed cap / permit / trim / seek 確認 / tap / commit を使い、Remote は
  decoder・resampler drain 後、AAC encoder finish 前に同じ処理を行う。通常 DSP 経路を通した
  最終ブロックの PDC を後続の `AudioDspTail` が引き継ぐ。ユーザー VST3 自体の遅延・stretch・
  任意長の残響を追加で排出する処理はない。
  seek / cancel / stop / Remote source-limit は保持音声を捨てる。
  強弱の持ち上げに残る音の排出時刻・速度・トラックは直前の実ブロックから引き継ぐ。
  audio packet EOF は demux serial 付きで stale EOF を拒否し、`AvClock` が所有する `AudioEos` の
  Decoding → Decoded → Draining → Complete を共有する。native / 非 native の EOF・loop 判定は、
  音声 lane がある限り Complete と出力 drain を待つ（lane 喪失は既存の例外）。
  pump は現 serial の Complete 遷移成功時に `wake_ui()` で ROOT を即時起床させる。
  in-flight 中に deadline が無くても、起床後の tick が既存の 48ms quiet timer を開始できる。
  `audible_pts_after_latency` は負の audible PTS を trim まで保持する。0 秒開始でも先頭の
  delay-line silence を sample 単位で除き、EOS 排出と合わせて dry chain の入出力 frames を
  一致させる。初回・loop-to-zero・seek-to-zero で同じ pump の trim を使う
  （2026-10-04 P3 follow-up、公開済み v4.3.0 には未収録）。

- open / seek / loop の診断は `audio_epoch` の reset / drain_begin / drain_complete /
  first_non_silent / first_device_output を使う。serial、rate、limiter reset、排出 frames、
  段ごとの先頭非ゼロ PTS と callback が実際に渡した先頭非ゼロ PTS を記録する。
  VST IPC reset は reset ID と ACK を通常ログへ記録する。callback は atomics のみ、
  formatting / perf writer は pump スレッド。fixture 回帰は実 decoder と EOF-loop tick を通し、
  実消費 PCM に加えて underrun padding を含む全 callback 出力も検査する。

- cpal で WASAPI Shared mode の出力 stream
- ringbuffer 経由で decoder からのサンプルを取り込み
- AvClock の audio PTS anchor を更新 (内部は `engine::clock::MasterClock` 経由)
- audio 出力失敗時はクロックを wall-clock fallback に切替
- 処理済み音声バッファが 100ms から持ち上げ段の実遅延を引いた長さに達したら
  `EngineEvent::Audio(AudioEvent::BufferReady)` を発火
  (Phase 8.K で 500ms から下げた、典型的 audio_buf hover 帯に合わせた)
- remote headless player も同じ default device、audio pump、cpal callback を起動する。
  remote local mute は `output_volume` だけを 0 にし、Playing 中の processed queue 消費と
  audio PTS 更新は継続する。配信音声は独立した時計なし worker が生成するため、ローカル mute の
  影響を受けない。接続者の無い旧 Remote audio tap は §1.996 で撤去した
- Remote AAC encoder は session attach 時の source 位置を映像と共通の原点にする。PDC 補正後の
  初期 `ProcessedChunk` が原点前から始まる場合、完全に前の区間は drop、原点を跨ぐ区間は
  sample 単位で先頭だけを trim し、保持 sample の実 source PTS を共通 timeline へ写す。
  timestamp 自体を 0 へ clamp したり、音声専用原点へ差し替えたりしない。原点前の許容は
  chunk が宣言する PDC + 1 chunk の source duration までで、超過は数値付き worker error にする
- `audio_tx` の直接 consumer は audio pump である。非 Playing 中は cpal callback が
  processed を drain しないため、pump は raw 先読みの非破壊上限 (5 秒) まで取り込んだ後に
  intake を止め、bounded queue 経由で decoder/demux へ back-pressure を返す。
  `SeekCompleted` が engine に取り込まれて `Buffering` へ進むと pump が `BufferReady` を送り、
  video/audio readiness が揃った `Playing` で callback drain と pump intake が継続する。
  pump は seek 世代で最初に受け取った current `AudioFrame` を、serial/PTS/残 queue/state とともに
  通常ログへ残す
- §1.1406 のパート混合は `run_pump` が `raw_pending` の先頭を取り出す時、Norm と
  `AvClock::stem_playback` の答えを同じ buffer lock 内で確定する。オンで `Lookup` の間は
  取り出さず、EOF でも `BufferReady` を出さない。`Ready` の読み手と音量の写しを持ち出し、
  buffer と表の lock を放してから `StemMixer` で PCM だけを差し替える。速度変更・Norm・VST3
  より前で、サンプル数と時刻は維持する。オフの定常再生は元の PCM のまま。
  オンと4パートの音量は、オン1 bit と各15 bit を収めた一つの atomic 値で公開・取得する。
  オン時の demux EOF による `BufferReady` は、同じ seek 世代の音声展開終了と受信待ちの空も条件とする。
  段階 1b-2 では再生側だけを接続し、製品からオンにする操作は段階 1c で接続する。
- 再生速度が 1.0x 以外の場合は、VST3 plugin chain の前段で
  `audio_stretch.rs` の Signalsmith Stretch wrapper を通し、pitch を維持したまま
  output/wall 秒の音声へ変換する。`ProcessedChunk::source_secs_per_output_sec` で
  「出力 1 秒が source timeline 何秒ぶんか」を保持し、`fill_output` はこの値で
  audio PTS を進める。
  §1.1438 B は元の音の履歴から伸縮を温め、`seek` に渡す履歴は末尾の 150 ms までとし、既に鳴らした分の出力を捨てて最初の 5 ms を混ぜる。
  1.0x に戻る時は未再生の元の音を先に出し、1 回に追いつく量を 2,048 フレームと入力フレーム数の 2 倍の大きい方までに制限する。
  追いついた後の 1.0x は入力をそのまま渡す。seek / track 変更では履歴を消去する。
  伸縮中は入口と出口の遅延 (source 秒で I + O × s) とフレームの端数を `source_offset_secs` に反映する。
  前の切替が済むまで現在の速度で処理し、済んだ次の入力塊でその時点の設定を読む。1.0x からの切替は出力の捨て終わりと最初の 5 ms の混ぜ終わり、非等速同士は新しい速度で O フレームの生成、1.0x への切替は元の音への追いつきで完了する。途中の速度設定は保持しない。
  1.0x に戻る際の未再生量は、入口遅延 I、出口遅延 O × 現在速度、端数の元の音の長さの合計から決める。速度の切替時には端数も元の音の長さが変わらないよう換算する。
  非等速同士の切替時の報告時刻は従来どおり現在速度の遅延を使い、O フレーム後には位置が揃う。それまでの時刻のずれは時計の単調増加で吸収する。
  pump は `source_offset_secs` を `BoostBlock.pts` に足し、PDC は後続の DSP と limiter の遅延だけを保持する。
  割り切りとして、伸縮の出力を捨てている間に入力 PTS に空きがある短い音声の開始は保証しない。
  遅延の合計を保ったままユーザー VST3 の組み合わせが変わった時の最後の 10 ms の音の違いも割り切る。
- VST3 plugin chain 統合 (v0.9.0+): `audio-pump` thread が `audio_rx` から受領した
  AudioFrame を必要なら Signalsmith Stretch で time-stretch した後、
  `DspBridge::process_block` 経由で bridge プロセスに送り、戻ってきた処理済みサンプルを
  ring buffer に push する (= IPC roundtrip ~1-2ms、AudioBuffer processed queue 100ms
  で吸収)
- 動画音量は -∞dB〜+18dB の dB フェーダーで手動調整する。保存値は既存互換のため
  `Settings.video_volume` の線形ゲインのまま保持し、UI で dB フェーダー位置へ相互変換する。
  0dB 超の分は `audio-pump` で safety limiter の前に preamp gain として掛け、
  `fill_output` 側の RT 音量は最大 0dB に抑える。これにより 0dB 以下の音量変更は従来通り
  低レイテンシで、最終 limiter の約 5ms lookahead は常に PDC latency として扱う。
  safety limiter の ceiling は 0 dBFS (= フルスケール) で、これを超えた分だけゲインを
  下げて hard clip を防ぐ。**赤いピークインジケータは「ceiling に触れた瞬間」ではなく、
  ゲインリダクション量が `SAFETY_LIMITER_INDICATOR_GR_DB` (1 dB) 以上に達したブロックで
  だけ点灯する** — タイムストレッチ由来の 1 dB 未満の微小オーバーや f32 演算誤差では
  点かず、元の音源・VST / 音量 boost / normalize boost による 1dB 以上の低減で
  点く。点灯時は `AvClock` の sequence を増やし、native HUD の音量表示右側に約 500ms
  表示する。判定は音量フェーダーに依存しない (リミッターはフェーダー前段で内部信号に
  作用するため、戻り値は内部チェーンが 0 dBFS をどれだけ超えたかをそのまま表す)。
- 現在フレームのクリップボードコピーは `screenshot.rs` の one-shot worker で別 FFmpeg
  input を開き、最後に表示済みの source pts 近傍をフル解像度 RGBA に変換してから
  既存の CF_DIB clipboard helper へ渡す。メイン decode queue / native presenter の GPU
  surface には触れないため、D3D11VA / CPU fallback / native DComp 経路で同じ操作にできる。
- 前/次フレーム送りはスクショ対象フレームを選ぶための機能なので、`avg_fps` 由来の
  推定秒数をそのまま seek target にせず、メインの動画 decoder に frame-step seek を
  発行して現在表示 PTS の前後にある実 decoded frame を最初に送出させる。D3D11VA が
  有効な動画では探索自体も HW decode 経路で進むため、別 input / SW decode worker は
  使わない。前フレーム探索の demux target は base の約 1.25 frame 前に寄せ、FFmpeg の
  backward seek で target 以前の keyframe に戻ってから base 直前の decoded frame を選ぶ。
  これにより古い実装のように数秒ぶん余分に decode するケースを避ける。
  ボタン押下時点でまず現在表示 PTS に pause し、探索中に再生 clock が進んで
  base frame がずれることを避ける。連続入力中は
  「最後に表示されたフレーム」ではなく「最後に発行した frame-step target」を基準に
  次の隣接フレームを探し、seek 完了前の連打 / 長押しでも同じ位置へ再 seek しない。
  ただし長押し repeat は、発行時点の `displayed_frame_seq` から新しいフレームが 1 枚
  表示されるまで次 target を出さない。これにより clock target だけが進んで画面が
  追いつかない状態を避ける。
   `frame_step_active` は通常 pause と frame-step pause を分離するための共有フラグ。
   frame-step pause は音声 callback が drain されないため、
  最初の表示フレームで `set_paused_position()` + `clear_seek_target_override()` を実行し、
  seek 中扱いが残って後続フレームを強制表示し続けることを防ぐ。ただし §1.1151 では、従来の
  解除条件を満たさない送りの serial は時計を書かず override だけ解除する分岐を追加した
  （下の「送りの既存の不具合の直し」参照）。上部ボタン長押しは
  UI/overlay 側の 100ms repeat state だけで実現し、decoder 側には通常の seek として流す。
  §1.1390 案 2 では着地に続くコマも通常の precise seek と同じ pacing / pause park / queue 満杯時の
  規則で送出する。後ろ送りで `previous` を選んだ時は、境目の元のコマを復号受信 loop の直外の
  local に移動し、次の受信より先に処理する。bwdif の出力なら filter 出力として処理し、同じコマを
  bwdif へ再入力しない。先頭で `previous` が無い時は元のコマ自身が着地であり、残りは無い。
  この local は loop を抜ければ破棄され、新しい seek serial へ渡さない。着地の出力失敗時には
  `frame_step_abort_discard_serial` で残りも処分する。停止中の後続コマの選択は、native / egui の
  初回提示規則と停止中 idle 判定で抑止する。
  §1.1390 案 4 では、precise seek の preroll と前送りの base 以前だけ、packet PTS で
  同じ切り捨て条件を満たす非参照コマに FFmpeg の `AVDISCARD_NONREF` を指定する。
  対象は全 SPS が progressive かつ VUI bitstream restriction 付きの avcC H.264 と、
  progressive・単一 temporal layer を明示し、SPS があり全 NAL が layer 0 の hvcC HEVC に限る。
  NAL 長が 3 byte の設定は使わない。並べ替え深さが不明な H.264、
  上位階層が参照し得る HEVC、deinterlace、後ろ送り、判断できない時は全部復号する。
  decoder の寿命中に frame PTS が無いか best-effort timestamp と異なる出力を一度でも観測したら
  以後は全部復号する。SW decoder の開き直しでは新しい decoder と一緒に判定する。
  許可中の全 packet を調べ、NEW_EXTRADATA が初期設定と異なる場合、H.264 の SPS / subset SPS、
  HEVC の VPS / SPS が初期設定に含まれない場合、または NAL 長を読めない場合も、その packet から
  decoder の開き直しまで全部復号する。parameter set はバイト列を照合し、毎 packet の再 parse や確保は行わない。
  インターレース検出済みなら Auto デインターレースのため preroll も全部復号する。
  途中の interlaced picture flag を初めて検出する前のシークは既定の割り切りとする。
  壊れた時刻のコマを初めて飛ばしたシークに限り、その近くで着地が 1 コマずれ得る（まれな失敗の既定の割り切り）。
  `nonref_skip_requested_packets` は seek 世代内の NONREF 指示で受理された packet 数を表し、
  着地時の計測に記録する。
  §1.1390 で見つけた「前送りの後、再生の始めの音が 1 コマ手前から始まり、着地の絵が 1 コマ分長く残る」
  動きは直さない。止まるのは 1 コマ分だけで、音の始まりを着地の時刻へ寄せると音の頭が削れるため
  (2026-12-30 決定)。
- §1.1359 / §1.1413: 手動追加と一括登録の同じ位置の判定、および前後移動 (`marker_target`) は
  `src/video_bookmarks.rs` に置き、動画と音楽で共有する。一括登録では追加前の印を秒単位で
  書き出して解析した行と一致する行も飛ばす。規則は `docs/music-integration-plan.md` の §7.5。
- 動画ブックマークの任意名称は `video_bookmarks.title` に保存する。左ジャンプパネルの
  ✏ 操作だけが名称を更新し、追加時は従来通り title=NULL のままにする。native DComp
  overlay 側は `WM_CHAR` から egui `Event::Text` を渡すだけでなく、`WM_IME_*` を
  egui `Event::Ime` に変換し、`PlatformOutput::ime` のカーソル矩形を IMM32 の
  composition / candidate window 位置へ返す。これにより独立 overlay 上の TextEdit でも
  日本語 IME の変換文字列・候補が入力位置に追従し、保存時だけ UI thread の DB 更新イベントへ戻す。
- 動画メタデータパネルの記号・絵文字・数学英字 fallback は通常 UI と同じ
  `ui_fonts::configure_fonts()` で登録する `miv-user-text` family を使う。通常 UI の
  proportional family は既存幅を保つため Windows fallback を egui 既定 font の後ろに置き、
  ユーザー由来の長文だけ Meiryo text symbols / Cambria Math / Segoe UI Emoji /
  Segoe UI Historic / Segoe UI Symbol を優先する。すべての fallback は 0.37 の補正後の
  実位置を保つ (2026-12-15 統括判断、[0.38 更新計画 §3.6](egui-0.38-update-plan.md))。
  絵文字・数学文字・CJK は旧サンプルと ttf-parser の outline bbox 優先 (無ければ
  raster image bounds) で旧補正 `f37` を求め、旧式の段で ±0.24 に clamp する。
  固定補正も含め `f38 = f37 + (s*A_f + (H_p - s*H_f)/2 - A_p)/s` へ換算し、
  0.38 の primary 共通基準線への変更を打ち消す。`s` は fallback の scale、
  `A_p` / `A_f` と `H_p` / `H_f` は primary / fallback の ascent と行高 (em 単位)。
  換算後の clamp は行わない。カスタム primary 時の次順位の既定日本語も旧
  `row_alignment_factor` の入力・式・clamp の後に換算する。COLR の 128 ppem
  ラスタ計測、中心の process cache、`colr_center_measure` は撤去し、既存の
  フォントファイル I/O と定義 build は `ui_fonts/font_definitions_build` で観測する。
  サンプルの外れ値は中央値で抑える。`✉` / `⋈`
  のような text-presentation 記号は Cambria Math や Segoe UI Emoji より前の
  Meiryo fallback で拾わせ、数学英字は Cambria Math、色付き絵文字は
  Segoe UI Emoji へ回す。Cambria Math の数学英字も代表 glyph の中心から
  `FontTweak` 補正を導出し、`…` など主フォント側の句読点との位置関係も 0.37 から保つ。
- `fill_output` の bookkeeping (Phase 9 後の cleanup refactor):
  - **実消費サンプル数ベース**: `pop_front` で取り出した分 (= `real_consumed`) のみ
    `next_pts_secs` を進める。silence 出力中は pts 進行 0 (= 旧版の「常に full want
    分進める」バグを修正、上流で正確化)。
  - 早期 return: `pump_seek_serial < clock_serial` (= pre-seek サンプル全消去) と
    `engine_state != PLAYING` (= silence + processed 非 drain)、および `!clock.is_playing()`
    のみ。非 PLAYING 中の逆圧連鎖は decoder 側の audio park で上流から抑制する。
    詳細は [docs/video-engine-redesign.md] の「Phase 9 後の Post-cleanup refactor」節。

#### `clock.rs` (`AvClock` — 薄い facade)
- 公開 API は変更しないまま内部実装を `engine/` に委譲する **薄い facade**。
- 委譲先:
  - 時刻計算 (`now_secs` / `set_audio_pts` / `set_fallback_anchor` / `notify_seek_completed` の anchor 部分) → `engine::clock::MasterClock`
  - 音声バッファ会計 (`set_audio_pump_buf_secs` / `add_audio_tx_queued_secs` / `total_audio_buffer_secs`) → `engine::audio_bookkeeping::AudioBookkeeping`
- AvClock 自身が保持する状態:
  - **`seek_serial: Arc<AtomicU64>`** (counter consolidation 後): `EngineActor` と
    **同一インスタンスを共有**。`AvClock::request_seek` で fetch_add(1)、
    `EngineActor::handle_seek_request` は adaptive ロジックで「外部 bump 検知時は
    state 更新のみ」「内部 bump 必要時は av_clock.request_seek 経由で publish」を
    自動判別。詳細は [docs/video-engine-redesign.md] の「counter consolidation」節。
  - **再生制御の互換複製** (`playing` / `audio_active` / `seek_request` / `seek_target_override`): `EngineActor` の `published_state` (`Arc<AtomicU8>`) と並列管理されている **複製**。新規コードはこれらを AvClock からは読まず、EngineActor 経由で取得すること (source of truth は EngineActor)。
  - **入力終端** (`demux_exhausted`): demux の先読み完了。engine の再生終了 state の複製ではない。drain / readiness / seek 終端処理で読み、seek 要求でクリアする。再生終了は engine の `Eof` が単独で所有する。
  - **AvClock 単独で保持しているレガシー所有状態** (`volume` / `muted`): TransportCommand::SetVolume / SetMuted は EngineActor 側では no-op で、現状 `audio.rs` が `clock.output_volume()` / `clock.pre_limiter_gain()` を直接読んでいる。これらは将来的に `EngineActor` (もしくは独立の `VolumeController`) に移すべきだが、Phase 4 時点では AvClock が source of truth のまま。

- **不変条件: `AvClock::playing` フラグは EngineActor 経由でしか書かない** (2026-05 root fix):
  - `EngineActor::transition_to_playing` → `AvClock::engine_start_playing(anchor)` で
    `playing=true` + 指定 anchor を atomic に設定
  - `transition_to_paused` / `transition_to_buffering` / `transition_to_seeking` /
    `transition_to_loading` / `transition_to_eof` → `AvClock::engine_freeze_at(pts)` で
    `playing=false` + Frozen anchor at pts を atomic に設定
  - **publish 順序の制約** (Codex P2 2026-05-17): 各 `transition_to_*` 内で
    `av_clock.engine_*` の呼び出しは `published_state.store(..., Release)` の **前** に
    置く。decoder / presenter は `engine_state.load(Acquire)` で外部 visible state を
    観察するため、Acquire-Release のメモリ順により「PLAYING 観測時には AvClock の
    新 anchor が必ず visible」「非 Playing 観測時には AvClock の Frozen が必ず visible」
    が保証される。逆順だと「state=Playing かつ AvClock はまだ Frozen」の極小 window で
    decoder の `ahead` 判定が暴走しうる。
  - 旧コードは `VideoPlayer::open` 直後に `clock.set_playing(autoplay)` を呼んで
    AvClock の wall extrapolation を即時起動していたが、`EngineActor` 側で
    `Loading/Buffering = Frozen` を保証する設計と二重管理になっており、Playing 遷移までの
    ~300ms 間に AvClock だけ extrapolation が進み、presenter / decoder が読む
    `now_secs()` が現実の audible 位置より大幅に先行していた。この結果:
    - presenter 側: 起動直後の queue 内 frame が「∼290ms 遅刻」と誤判定されて
      late_drop (= 動画再生開始直後の冒頭フリーズ)
    - decoder 側: queue 満杯 + `dropped_full` 連発で続く 0.5 秒分のフレームが消失
  - 現在は `VideoPlayer::open` 直後に AvClock を一切触らず、`EngineActor::begin_loading`
    → 各 `transition_to_*` が `engine_freeze_at` / `engine_start_playing` を呼ぶ単一経路に
    統一されている。`VideoPlayer::set_playing` / `toggle_play` / `seek_paused_internal` /
    `seek_paused_frame_step_internal` / `issue_user_seek_locked` および EOF loop replay 経路の
    レガシー直書き `clock.set_playing(...)` は **撤去済** で、`dispatch_play_pause` /
    `apply_command(Play/Pause)` / `handle_seek_request + apply_command` 経由で engine を
    通る経路に統一されている。

- **EofReached の同期配線** (2026-05-18 完了): `VideoPlayer::tick` 内の native 経路 /
  非 native 経路の EOF block 2 箇所は、ループ OFF (= 末端到達 → 停止) のとき
  `engine.handle_decoder_event(DecoderEvent::EofReached { duration_secs })` を
  **同期的に** 呼ぶ。これで engine が `transition_to_eof(duration)` を実行し、
  state=Eof + `av_clock.engine_freeze_at(duration)` が atomic に確定する。旧版は
  `clock.set_position_at_eof(duration)` + `clock.set_playing(false)` を直書きしていて
  engine state が Playing のまま残るため、`VideoPlayer::set_playing(true)` の EOF
  replay 経路で `handle_play` の Eof arm に到達できず `Playing` no-op に落ちて
  replay できないバグになっていた。同期配線で engine state を Eof に正しく遷移
  させることで replay 経路が動作するようになる。ループ ON 経路は従来通り
  `clock.request_seek + handle_seek_request + apply_command(Play)` で seek-and-play
  を発行する (= engine が Seeking → Buffering → Playing を踏む)。

- **残りの暫定処置** (`AudioRendered` / `BufferStarved` / `AudioInactive`):
  これら 3 つの `AudioEvent` は依然として production code から engine に流れていない。
  `EngineActor::handle_audio_event` の該当 arm は test code でのみカバー。実害は
  [src/video/engine/actor.rs] の `handle_pause` / `apply_command(SeekRelative)` /
  `apply_command(SetSpeed)` / `handle_audio_event(BufferStarved)` の同期処理が
  「現在 PTS」を必要とするときに `self.clock.now_secs()` (= 内部 MasterClock、
  `AudioRendered` 不在で audio 駆動の更新が来ない) ではなく `self.av_clock.now_secs()`
  を読む compat shim で吸収している。`AudioRendered` 配線完了後は `self.clock.now_secs()`
  でも等価になるが、優先度は低い (= 互換 shim で実害無し、配線変更は audio.rs 周辺の
  大きな改修になる)。

- **不変条件: 非 PLAYING 中の decoder は `video_tx` 満杯時に drop せず block する**
  (2026-05 root fix の補完):
  - `decoder.rs::run_video_decode` の GPU/CPU 両経路の `video_tx.try_send` が `Full` を
    返したとき、`engine_state == PLAYING` なら従来通り drop (= 意図的 backpressure)、
    それ以外 (= Loading/Buffering/Seeking) では cancel / seek-aware で 5ms スリープ
    して retry する。
  - 旧挙動: 即 drop。起動直後の `presenter 起動待ち` 期間に decoder が高速生産すると
    queue (cap=8) を瞬時に溢れさせ、続く ~14 frame が `dropped_full` で消えていた。
    presenter が起動した時点で queue 内に飛び石状にしか frame が残らず、視認できる
    「冒頭スロー再生 → ジャンプ」になる。
  - 現在は presenter が 1 frame 取り出すたびに decoder が 1 frame push する直列化が
    成立し、起動直後でもフレーム列が連続性を保つ。Playing 中の drop 経路はそのまま
    残してあるので、定常時の遅刻追従挙動は不変。
- `playback_speed` は設定の速度として直ちに更新し、Wall / Frozen の anchor は現在 PTS で張り直す。
  Audio の anchor は callback が最後に出した塊の速度で補間し、設定変更時もその anchor を保持する。
  再生中の callback が音声を一切消費しなかった場合は、Audio の anchor の現在位置を保ったまま設定速度で進める。
  次の映像フレームまでの待ち時間と再生位置の期限は、現在の anchor の速度を使って計算する。
  `audio_tx_accounting_epoch` を進めて旧速度で enqueue 済みの tx 会計を無効化する。
  epoch は偶数を安定状態、奇数を速度変更中として使い、decoder の enqueue 会計 snapshot は
  安定状態だけを採用する。
- `set_audio_pts` の wall-rate cap: defensive safety net として保持。bookkeeping は
  上流 (`fill_output`) で `source_secs_per_output_sec` により正確化済だが、buffer 非空での
  pre-fill burst (= callback 連続 pop が wall 進行を超える) シナリオへの保険として
  `wall_dt * callback 内で消費した塊の最大速度` を基準に頭打ちにする。0.5x など低速時は callback jitter で
  過剰発火しないよう、speed<1.0 の cap だけ少し広めに取る。
- ⚠️ **新規コードからは AvClock を直接呼び出さない**。新しい状態を扱う処理は必ず
  `EngineActor` 経由 (= `apply_command` / `handle_seek_request` / イベント送信) で書く。
  volume / muted を engine 側に移す改修も Phase 5+ で個別タスクとして扱う。

#### `gpu_renderer/d3d11_device.rs` (`GpuVideoDevice`)
- D3D11 Device + VideoDevice + VideoContext + VideoContext1 + ID3D11Fence の所有
- VPP enumerator + processor のキャッシュ (= ContentDesc が変わらない限り再利用)
- `blit_nv12_to_rgba` メソッド: AVFrame の NV12 入力を NT 共有 RGBA テクスチャに blit
  - 出力テクスチャは新規作成 (リング管理は呼び出し側)
  - 中間 RT (NT shared なし) → CopyResource で NT/KM 付き共有テクスチャに転送 (NVIDIA driver 仕様)
  - blit 完了後に fence を Signal (= native presenter の wait 用)
  - 入力 view は `OwnedVideoProcessorStream` が所有し、blit 成功・失敗のどちらでも Drop で解放する。
    windows-rs の `ManuallyDrop<Option<I*>>` 内の COM 参照 (clone 時の AddRef を含む) は自動では Release されないため、stream の所有者が必ず戻す。
- 色空間 hint (`SetStreamColorSpace1` / `SetOutputColorSpace1`) は SDR/HDR PQ/HLG を明示
  (HDR 表示は非対応。HDR/10-bit 入力も VPP が SDR BGRA8 として出力)

§1.1075 の設計担当の漏れ注入実験では、input view を漏らしても入力 texture の公開 COM 参照数と
PDH dedicated は増えず、従来の texture 参照数の判定では漏れを検出できなかった。
`input_view_stream_owns_and_releases_one_reference` は view 自身の参照数で通常 Drop・早期 return の解放を確認し、
生の `ManuallyDrop` が参照を残す対照も置く。120 frame の `nv12_blit_memory_diagnostic` は PDH / DXGI の記録だけに使う。
`native_presenter/render_core.rs` の `shared_texture_lru_memory_diagnostic` は、製品と共通の
`open_shared_texture_cached` を使い、別 device で 12 slot (利用者ログの周回数) を 300 frame 周回した増分を記録する。
比較は §1.1075 より前の製品容量 8 (`PRE_1075_SHARED_TEXTURE_CACHE_CAPACITY`) と製品容量とし、
メモリ値では合否を判定しない。
2026-12-13 に設計担当 (ClaudeCode) がメイン PC (RTX 4090、driver 32.0.16.2147) で、
製品容量の変更前に容量 8 / 12 の比較を GPU テストとして流した結果:
容量 8 では 300 frame すべて miss し、PDH dedicated が 2,432 MiB (miss 1 回あたり約 8.1 MiB、1080p BGRA 1 枚分) 増えた。
DXGI local current の増加は 168 MiB にとどまった。容量 8 の試行で device・slot・cache をすべて破棄した後も、
次の試行の開始時点の PDH は戻っていなかった。容量 12 では miss は最初の 12 回だけで、増加は 144 MiB。
利用者の perf ログでも 12 slot が周回して presenter の cache がほぼ毎 frame miss しており、
§1.1075 の毎 frame 約 8 MiB の増加は、この cache の取りこぼしによる `OpenSharedResource1` の繰り返しと合う。
サブ PC 担当がサブ PC (RTX 4060 Ti、driver 32.0.16.1088) で同じ比較を流し、容量 8 では全 miss で
PDH dedicated が約 2.4〜2.5 GB 増えて戻らず、容量 12 では miss が最初の 12 回だけになる同じ傾向を報告した。
サブ PC2 担当もサブ PC2 (RTX 3080 Laptop、driver 32.0.15.7270) で同じ傾向を報告した (容量 8 で PDH +2,504 MiB)。
3 つの driver の版で同じなので、今回の driver 更新で始まった挙動ではない。3 台とも NVIDIA なので、開き直した分が PDH から戻らないこと自体が driver・OS の数え方によるものかは切り分けていない。
メイン PC の設計担当・サブ PC 担当・サブ PC2 担当は、全体の GPU Adapter Memory は増えなかったと報告している。

製品の `SHARED_TEXTURE_CACHE_CAPACITY` は共有出力 pool の上限 `OUTPUT_RING_SIZE` (現在 16) から導出し、
pool 上限を下回らないことを const assert で検査する。容量より多い slot の周回で毎 frame 開き直す状態を防ぐ。
`shared_texture_cache_covers_output_pool_without_reopens` は pool 上限枚数を 3 周し、miss が最初の 1 周分だけ、
残りがすべて hit になることを、PDH に依存せず検査する。容量変更後に設計担当がメイン PC で流した診断では、
旧容量 8 は全 miss で PDH +2,408 MiB、製品容量 16 は miss 12 回で +112 MiB だった。
新 decoder の spawn → `SwitchSource` → render thread の clear の間に旧 cache が pool から退去した割り当てを
保持すると、保持の上限は 4K BGRA 換算で最大 約 256 MiB/core 増える。タスクトレイへの格納時も同じで、
`release_unused(Tray)` は worker で pool の未使用 slot を退去して `Flush` するが、presenter の cache は消さないので、
非表示・一時停止の間も最大 16 枚分 (旧容量より 8 枚多い) の参照が残る。これらの有限の増加を設計担当は許容している。
`SwitchSource` の clear の直後にも、1 件以上破棄した場合に `Flush` を 1 回呼ぶ (§1.1311)。pool の大きさ、中間 RT の作成方法は維持する。
動画をまたいだ開き直しを減らすために cache を slot の寿命へ対応させる構造は、別件として残る。

#### `gpu_renderer/ffmpeg_d3d11.rs`
- FFmpeg の `AVHWDeviceContext` (D3D11VA) を **mIV の D3D11 Device で初期化**
- これにより HW デコード結果テクスチャと VPP が同じ D3D11 device 上にある
  (= `CopyResource` 等で device 跨ぎなく扱える)

> **撤去済み**: `gpu_renderer/wgpu_import.rs` (NT 共有 HANDLE → wgpu::Texture import) と
> `gpu_renderer/video_paint.rs` (`egui::PaintCallback` ベースの `VideoPaintCallback`) は、
> 旧 egui 描画パスでのみ使われていたため v0.9 系の native presenter 必須化と同時に削除。

#### `native_window.rs` (`NativeVideoWindow`)

マウスの戻る・進むによる履歴移動は、メインの native 動画表示中（全画面・窓の中）も閉じる操作を待たずに受け付け、移動先の一覧への切り替えで動画を閉じる。
同じフレームの移動候補はゲームパッド → キーボード → マウス・リングの順で一つだけ実行し、負けた候補は残さない。

ネイティブ Win32 メッセージループ + 入力イベント変換。フルスクリーン動画再生時に
**eframe (winit) のメインビューポートとは別の独立 HWND** を作って、DWM の合成を
迂回するために用意した薄い層。

- `CreateWindowExW` で borderless top-level window を作成、message pump を別スレッドで回す
- `WM_KEYDOWN` / `WM_LBUTTONDOWN` / `WM_MOUSEWHEEL` 等を `NativeVideoWindowEvent` enum
  に正規化して内部 channel に push (UI スレッドが受信)
- presenter が `VK_BROWSER_BACK` / `VK_BROWSER_FORWARD` の `WM_KEYDOWN` / `WM_SYSKEYDOWN`
  を native route へ enqueue した場合は、その exact message を処理済みとして返し
  `DefWindowProcW` へ渡さない。driver / AHK が直接送る `WM_APPCOMMAND` branch は独立した fallback
  として維持する。2026-09-09 の fresh trace では AHK が scan 付き key DOWN / UP と direct
  AppCommand を別 OS message として送り、両順序も観測されたため、KeyUp の既定処理だけを生成元とは
  扱わない。raw receipt は各 route / App で一意だった。KeyUp と他の key は従来どおり。
- raw XButton の DOWN / UP / DBLCLK は presenter / HUD が同じ typed mouse route で所有し、
  decode 済み message は Win32 の処理済み契約に従って全て TRUE を返す。`CS_DBLCLKS` の
  DBLCLK は2回目の物理押下として扱う。Extra1 / Extra2 の DOWN は既存 overlay ownership を維持し、
  通常 UP と capture / cancel / destroy 由来の synthetic UP は generation gate 後に App へ lossless 配送する。
  reported button と capture-owned button は分離し、複数 XButton の最後の capture-owned release だけが
  `ReleaseCapture` する。SetCapture に失敗した非 X button の reported bit は lifecycle cleanup へ残すが、
  後続 XButton capture の解放を妨げない
- `NativeVideoMouseButton` (L/M/R/X1/X2) / `NativeVideoMouseWheelEvent` 等の型は
  egui の Event との 1:1 翻訳を意図しており、`native_presenter/render_core.rs` 側で
  `egui::Event` に変換される
- presenter / HUD の `PT_TOUCH` は DOWN で stream 単位の所有を決め、各 HWND の
  `WindowState.touch_ownership` に独立して保持する。Touch は latest-value mailbox で coalesce せず、
  Start / Move / End / Cancel を bounded lossless route へ全件送る。pointer type 取得失敗、
  非 touch、DOWN を見ていない id、上限超過は stream 全体を `DefWindowProcW` へ渡す
- touch DOWN は最初の所有 stream かつ activation/thread focus 不足時だけ既存の
  `RequestFocusClaim` を送り、新しい focus 制御を増やさず pump/host の
  `claim_foreground` に合流する。復帰 tap は既存 `WM_MOUSEACTIVATE` と同じ child/popup
  判定を使うが、ジェスチャは通常どおり認識し、overlay control へ届き得る synthetic press
  だけを抑止する
- 他アプリからフォーカスを戻すための左クリックは `WM_MOUSEACTIVATE` で
  `MA_ACTIVATEANDEAT` を返して破棄する。Windows がアクティブ化トリガとなった
  `WM_LBUTTONDOWN` を `wnd_proc` に dispatch しないので、再生 toggle (App 経路の
  `handle_native_video_mouse_button` / overlay 経路の `primary_clicked`) どちらも
  発火せず、画像フルスクリーンの `fs_primary_suppression` と同等の
  挙動になる (HTCLIENT 上の左クリックのみ対象、右/中ボタンはそのまま通す)。
  ANDEAT 判定はウィンドウ種別で 2 通りある:
  - **フルスクリーン (top-level popup HWND)**: `WM_MOUSEACTIVATE` は「非アクティブ
    状態へのクリック」= 復帰クリックのときだけ届くので、HTCLIENT 左クリックを
    無条件で ANDEAT する。
  - **in-window 再生 (`WS_CHILD`、親 main window が別スレッド)**: `WM_MOUSEACTIVATE`
    が毎クリック届くため無条件 ANDEAT にすると通常の再生クリックまで食われる。
    `foreground_belongs_to_current_process_strict()` で「`WM_MOUSEACTIVATE` 受信
    時点の foreground が mIV プロセスだと確証できるか」を見て、確証できないとき
    だけ ANDEAT する。真の復帰クリックはアクティブ化遷移中で
    `GetForegroundWindow()==NULL`、mIV が既に前面での通常クリックは foreground が
    有効な mIV HWND になる (実機ログで確認)。NULL を「ours」とみなす非 strict 版
    だと復帰クリックを取りこぼすので strict 版を使う

- 既知の問題: 子窓の判定はプロセス単位のため、前面が mIV の別のトップレベルの窓のとき、
  前に出すクリックが再生・停止になる。[クリック再生設定の設計 §5](video-click-play-pause-1147-plan.md#5-前面に出すクリックの直し方-別の項目に分けた今回は実装しない)
  で別の項目に分けた。今回の設定追加では前面の判定を変えない。

責務は単一 (= 単純な入力 marshalling)。

#### 通常wheelの設定とイベント単位の消費（v3.7.0）

§1.1263: native の順番は正規化スキャン → 前面 UI（小窓・メニュー・パネル）→ 速度ボタン → シーク行 → シークストリップ → 360 度 → 拡大 → タイル → 通常の割り当て。表示中・操作可能で、bottom_front_regions に覆われないシーク行だけが全修飾キーの wheel を消費する。音楽も prepare_music_hud_for_wheel 後、通常の収集より先に消費する。
移動は物理ピクセルの相対量と範囲を FIFO の send_control へ渡し、窓の所有スレッドで現在のカーソルから計算する。publish_visual の置換可能な情報には残さない。音楽は同じカーソル関数を UI スレッドから呼ぶ。speed と seek の端数は単一の WheelRemainder に収め、位置や直前入力の印は保持しない。ボタン押下・タッチ中は消費のみ、ホイールから Seek は出さない。


動画・音声wheelは、上位のpanel / modal / seek strip / panorama / zoom / tile処理が
所有しなかった場合に、`ring_shortcuts.video_normal_wheel_action` の前後ファイル移動（既定）、
音量調整、シークへ流す。§1.1098 のシーク選択時だけ、修飾なしは `video_normal_wheel_seek_secs`、
Alt 単独は `video_normal_wheel_alt_seek_secs` を使い、下で進み、上で戻る。秒数はホイール専用で、
既存の小・中・大シークとは独立する。読むときだけ 1〜600 秒へ丸め、保存値は書き換えない。
Seek 以外の Alt 単独は従来どおり前後移動。Shift・Ctrl を含む入力は通常wheelの解決へ渡さず、
既存経路を維持する（Shift 単独は native で前後移動、egui で何もしない。Shift+Alt は両方で前後移動）。

native側は設定値をmetadataへ複製せず、量とAlt状態付き `NormalWheel { delta, alt }` をAppへ渡す。
App / egui は唯一の `RingShortcutSettings::resolve_video_normal_wheel` を使い、native は同じ実効操作を
source gateと実行に使う。連続ファイル送りに必要な既存Navigateのepoch不一致許可は保ち、
Volume / Seekにはsource epoch拒否を適用する。fs_idxの所有確認と非アクティブ時のactivation分類も維持する。
source swap保留中の `NormalWheel` は、AltでNavigateに解決した場合だけ従来どおり移動し、
修飾なし・音量・シークは捨てる。Shiftを含む `NavigateItem` の前後移動は従来どおり通す。

音量は既存dBフェーダーのstep helperとplayer / Settingsへ合流する。シークはキーと共通の
surface別helperへ合流し、再生意図・端での丸め・ヒント・連続シークの保留先からの積み上げを引き継ぐ。
正規化のモーダルな走査中はどのsurfaceでもシークを拒み、前後移動は通す。
音量は従来どおりnativeでは拒み、eguiでは変更して保存する。この既存の差は変更しない。
音声VSTシェルは従来どおりホイールを受けず、動画→音声モードのVSTホスト表示では通常の設定に従う。
タイル中も修飾なし・Altは設定に従い、シークはタイルカーソルを動かさない。Ctrl+ホイールの列数変更は維持する。
通常・ウィンドウ表示・F12別窓で同じhandlerを使い、Remoteと診断用overlay無効の生wheel経路は対象外。

入力の単位も既存の音量と同じ。nativeはpresenterのwheelイベント1つで1段、eguiは修飾・phase・sourceが
同じ連続イベントをまとめたsegmentの和の符号で1段とする（逆向きは打ち消し合う）。ノッチの積算は追加しない。
環境設定と操作カスタマイズは選択と2つの秒数を `VideoNormalWheelSettings` の1単位として3者比較で確定し、
MCPの設定投影にも同じ値を渡す。詳細・検証項目は [§1.1098 設計](video-wheel-seek-1098-plan.md) を参照。

`run_native_event_batch` はraw event indexごとの `Command / OverlayRegion / AppRemainder` を
outcomeへ持たせる。commandへ変換したwheelはrawで再転送せず、領域wheelは元座標のegui handlerへ
一度渡す。残余eventのApp転送は同じ論理segmentのrouting snapshotで判定する。
wheelまでのsegmentをeguiで確定してから次のmoveへ進み、key / buttonによるmodal状態変更がある
prefixも後続wheelを分類する前に確定する。text / modal / 消費済みEscapeの保護はsegment内に限定する。

論理passの `FullOutput` はappendしてtexture / platform outputの順を保ち、最後のshapesを
一度だけGPUへsubmit / presentする。productionの時計は実elapsedを使う。契約はraw入力の配送であり、
egui内部の平滑化残量を別実装したり、全ての残量を元panelへ固定したりはしない。
headless回帰はproductionと同じdriver / wheel planner、実eguiのstrip handler / ScrollAreaで検査する。
fixtureの制御時計は単調に進めるが、実GPU出力・USER32配送や実処理時間を検証したことにはしない。
検証の完了範囲は [v3.7.0 作業台帳](v3.7.0-priority-work.md) を参照。

#### シークの再生意図（§1.791）

§1.1406 の App 側の準備は `PlaybackPreparation` が所有する。Stem の段を始める時、保留の利用者シークや DSP が預かる位置を停止シークで先に確定し、準備継続のシークがまだ有効ならその行き先を読む。段は位置と世代を保持し、成功後は `Internal(Normalize)` で同じ位置へシークする。DSP がシークを後から発行する場合は、既存の引き継ぎ経路を通る。モデルの照会と準備の結果はエンジンの外で表に反映し、再判定は表のロックを放してから行う。

`seek` / `seek_relative` / strip 確定用 `seek_immediate` は必須の
`SeekPlayback::PreserveIntent` / `StartPlayback` と `SeekOrigin` を受ける。
位置変更は操作時点の意図を引き継ぎ、一時停止中は移動先のフレームを表示して停止を維持する。
再生中は再生を続ける。例外は engine の published `is_at_eof()` 後で、従来どおり再生を始める。
demux の先読み EOF はこの例外ではない。

| 呼び出し元 | 指定 |
| --- | --- |
| 通常シークバーのクリック・スクラブ | PreserveIntent（coalesce あり） |
| サムネイル／波形シークストリップの確定 | PreserveIntent（即時 precise seek） |
| 左右キー・リング・タッチ・ゲームパッド・通常ホイールの相対シーク | PreserveIntent |
| J/K・HUD・ゲームパッドのマーカー前後ジャンプ、前が無いときの先頭 | PreserveIntent |
| 音楽ビューのバー・timeline・ブックマーク・相対シーク・マーカー移動 | PreserveIntent |
| HUD「最初から再生」、W、音楽ビューの頭出し | StartPlayback |
| タイル「この場面から再生」、ブックマークを指定して開く | StartPlayback |
| 内部 loop / navigation の従来再生 seek | StartPlayback + Internal |

EOF の Space replay、configuration / DSP の `seek_with_play_state`、Remote の
`seek_for_remote_streaming` は既存の専用経路を維持する。
停止を維持する seek は UserPlay を予約せず、DSP 取得を始めず、音声バッファと frame-step 目標を
クリアする。engine へ seek → Pause の順に渡し、途中にも Play を作らない。
音声のみの停止 seek は、engine が当該 epoch の音声 BufferReady を受けて
Buffering → Paused に入る点を終端とする。凍結 anchor を確定してから latch の epoch を
既存の serial CAS へ渡して override を解除する。即時／coalesce／configuration seek で共通とし、
古い完了で新しい override を外さない。映像ありは従来の提示、再生中の音声は実消費が終端となる。

coalesce の pending は位置だけを所有し、後から発行するときの再生／停止は engine の意図を読む。
明示再生や EOF replay が新たな再生意図を要求した場合は即時発行して engine に確立する。
Space 再生は pending を維持し、Space 停止は既存の clear 経路で pending を取り消す。
DSP 取得が必要な Space 再生では、新規 handoff 開始時に最新 pending 位置を take して既存の
`LocalDspPosition::Exact` へ移譲する。取得中の内部 Pause を利用者の停止とは解釈せず、同じ
handoff owner の要求を参照する。pending に別の再生 bool は足さない。
相対シークは従来どおり新規 DSP 取得を始めず、既存 handoff がある場合だけその要求位置を更新する。
ほかの local player に DSP の札を渡して素通し再生している context から、相対移動で札を取り返さない。
取得中に Space／明示 Pause で取り消すときも、選択済み Exact 位置を停止 seek へ引き継ぐ。
未取得 metadata に依存する CurrentAfterMetadata は保存位置の解決を維持し、0 の seek で上書きしない。
相対シークの基準は pending → DSP 要求位置 → 未表示の発行済み target → 時計位置の順。
`configuration_seek_base_secs` の表示前 target の保持と `last_issued` の記録も共用する。
マーカー前後移動（native／egui の J/K、ゲームパッド選択、音楽ビュー）、現在位置への
ブックマーク追加、loop 区間の選択、strip／タイルを開く際の初期選択も、この要求位置を基準にする。
jump panel の現在位置追加は `AddBookmarkCurrent` として App で位置を解決し、
hover 等の任意時刻を渡す `AddBookmarkAt` と区別する。loop の再生境界監視と baseline、
表示位置、保存する再生位置は時計を維持する。画面上のフレームを選ぶピン操作と明示 tile の位置も維持する。

モーダル化は通常のスクラブや Space 操作を制限するため採用せず、既存 engine / handoff の
所有へ集約して状態の組み合わせを減らす。まれな失敗は既定のログ＋通知で割り切る。
本体窓と F12 別窓は、mount 中の context の `poll_video` → native event handler と同じ
VideoPlayer API を通る。detached 固有の述語・viewport 経路は変更しない。

#### シーク操作の終端と論理pass（§1.192）

pointer release、またはeguiへ配送するEscape押下を積んだ直後も、同じbatch driverで論理passを
閉じる。後続move / press / wheelは次のpassへ送り、releaseの位置を後続入力で上書きしない。
source resetがbatch外で積んだ終端は `batch_prepare` 直後に先に消費する。追加passを含めても
外側batchのPresentは一回。新たな待機・再試行・入力制限は設けない。

入力生成側が `NativePointerTermination` を記録し、pending eventsと同時にtakeする。
実releaseは全ボタンの `Released { button, pos }`、capture loss / CANCELMODE / touch Cancel /
認識器の非活性化 / source resetの合成releaseは `Cancelled { button: Some(...) }`、eguiへ届く
Escapeは `Cancelled { button: None }`。Escapeを記録したpassでは実releaseよりCancelを優先する。
通常のstrip表示中にnative側で消費するEscapeは、従来の `CloseSeekStrip { Escape }` と同時に
drag所有を外す別経路であり、後続releaseからCommitを出さない。

シーク行とstripはResponseの `drag_stopped` ではなく、所有中のgestureとこの終端事実で終了する。
実releaseは最終位置でシーク／上払いopen／下ドラッグclose／commitを判定する。Scrubの最終
Seekには0.10秒の間引きを適用せず、最後に送った値と同値なら重複送信しない。Undecidedのままなら
従来どおりSeekを出す。Cancelではシーク行は何も出さず、stripは実際に送った最後の
`MoveSeekStrip` 中心がある場合だけその中心でCommitする。
通常帯はどのボタンでも終えるが、0面積の帯は従来どおりPrimaryの終端かEscapeだけで終える。
0面積の全体表示は押下時の軸、通常帯の全体表示は現在の軸でrelease中心を求める。
所有をtakeすることでeguiのdiscardによる複数passでも終端commandは一回だけになる。
drag開始時の原点と鍵ボタンの除外判定は `pointer - total_drag_delta` で押下点を復元して使う。
HUD hiddenの片付けは従来どおり所有を捨てるだけで、Cancel時のCommit規則を適用しない。

音量slider、音楽HUD seek、減光HUDがbutton入力を捨てる既存経路、最初のbatch内で完結するgestureは
本修正の対象外。GPU不要の実overlay fixtureとbatch targetで自動検証し、実HWND配送は別の実機確認とする。

2026-10-25の未コミット§1.192差分での検証（通常feature、nextest default）:

- `cargo fmt` と `cargo fmt --check`: 成功、整形差分なし。
- `cargo check -p mimageviewer --bin mimageviewer-core`: exit 0。ログ `target/check-1192-final.log`。
- `cargo nextest run -p mimageviewer --lib -E 'test(/render_core|seek_strip|native_window|native_touch|overlay/)'`:
  exit 0、602成功・0失敗・13705対象外。新規22件と既存resize回帰のCancel中心検査を含む。
  ログ `target/nextest-1192-focused.log`。full lib / test-fullは実行していない。
- `.\scripts\build-dev.ps1 -PreserveRuntime`: exit 0、core / remote service / EPUB worker生成成功。
  PE検査はruntime=4 / pe=3で成功。通常profileの成果物は起動しておらず、実機確認は未実施。

#### `native_touch.rs` (`NativeTouchAdapter`)

Win32 依存を持たない純粋部分を両 wndproc から分離する。bounded ownership state、
screen/client/points の座標契約、promoted mouse の fail-open 判定、既存
`crate::touch_input::TouchRecognizer` への sample 変換、先頭接点の egui pointer emulation、
`ToggleChrome` / `PageSide` の動画 command 写像と source-session reset を持つ。
動画 presenter は静止画と同じ `center_tap_rect` / `classify_tap` を使い、`ToggleChrome` は
chrome latch の toggle だけ、物理的な左 / 右の `PageSide` は 1 タップごとに方向付きの
`SeekMedium` へ写像する。読み方向の解決は通さず、シーク dispatch は latch を
読み書きしない。タップ間の時刻・距離・回数 state は持たない。App は fs_idx / source epoch を
確認してから現在の Settings の中シーク秒数（既定 5 秒）を解決し、既存
`native_video_seek_relative_with_hint` へ流す。秒数を overlay metadata に複製しないため、
source 切り替え時の metadata reset で設定が既定値へ戻らない。小 / 中 / 大の秒数は独立した
整数 1～600 秒（既定 1 / 5 / 30 秒）で、キー・リング・マウスジェスチャ・ゲームパッド・
音楽表示の実行経路も同じ設定を使う。物理 Back / Forward / Middle ボタンの 6 シークは v3.7.0 で候補と共有実行を一旦抑止したが、
次版では利用者の明示指示により action-first / slot-first UI と `App::apply_mouse_button` を同じ
context-validity 正本から再公開した。保存済み値を sanitize・保存・キャンセル・再表示で消さず、現在
Settings の小 / 中 / 大秒数を使う。fresh trace では AHK 変換中だけ key + AppCommand の別 OS message、
AHK 無効時の標準機器では一意な raw XButton DOWN / UP が確認された。

標準 raw Extra1 / Extra2 の seek hold は初回 action を即時に実行し、press 時に実行済みと返った 6 種だけを
`ViewerContextBundle` 内の2 slotへ armする。Windows の keyboard delay / speed を arm 時に sample し、
`poll_video` の native event batch 後に1 frame / button 最大1回だけ共有 executorで反復する。UP、source /
placement / context owner交代、audio / VST / remote / ParkedLiveで停止する。通常 AtRest deposit は同じ
contextの保存形なので継続する。hold の window generation は現在の presenter / HUD HWND と厳密に照合し、
`NativeVideoOutput.committed_generation` は現 generation の exact identity ではなく既存 close event と同じ
stale floor として扱う。初期 presenter の generation 1 / committed floor 0 を受理し、floor 未満だけを
失効させる。browser key / direct AppCommandにはrelease契約がないため反復を追加せず、AHK経路の重複は
未解決の別課題である。ring action、キーボード、右ドラッグ gesture、gamepad、
左右タップ、通常 wheelの経路は変更しない。
`SwitchSource` は overlay を再利用するため、専用
`reset_overlay_source_session()` から latch / 接点 / 初回案内状態の reset を必ず通し、新ファイルへ
持ち越さない。`touch_correlation.rs` は
native では使わない。`TapZoneGeometry.excluded` は exact な描画 response rect ではなく
`compute_hud_regions()` の HUD HWND input-claim region を Phase 1 の近似として使う。
この近似は presenter source だけに適用し、HUD source は OS hit-test 済みなので typed source の
分岐 1 か所で `WidgetPassthrough` に固定し `classify_tap` を呼ばない。
未学習 (`Settings.touch_video_chrome_learned == false`) の動画で最初の touch contact が来ると、
adapter の 2 phase 状態が初回案内を所有する。最初の接触列を表示開始だけに使い、release 後の
任意位置タップを `LearnAndShowChrome` に畳むため、案内中は相対シークを出さない。描画は
native overlay の全画面 Tooltip layer に静止画と同じ中央矩形の輪郭と左右領域を描き、入力 region も
表示中だけ全画面とする。静止画の `Settings.touch_still_chrome_learned` とは独立して学習する。
音声専用 shell は adapter 設定で動画ジェスチャを無効にし、`PageSide` は従来どおり chrome toggle へ
落とし、この状態とヘルプ行を使わない。
同関数は pointer-down + wants-input 時に全画面 capture region を返すため、Cancel は
`PointerGone` だけで終えず、click 距離超過 Move → primary release → `PointerGone` で
egui の down 状態を必ず解除する。動画は `Viewer { accepts_pinch: false }` とする。
認識コマンドは destructive read なので、egui が同一フレームを複数 pass 実行しても
後続 pass で再実行されない。

#### `native_window_host` / `native_presenter` (`NativeWindowHost` + `NativeRenderCore`)

Stage 2 (2026-07-29) で HWND ownership と GPU/DComp ownership を module/type で分離し、
Stage 4 (同日) で production を専用 `native-video-window-pump` / `native-video-render` の二 thread
へ切り替えた。render core は raw HWND や USER32 read/mutation capability を公開されず、private
descriptor から render thread 内で復元する opaque target lease、pump observation、typed window
intent だけで host と接続する。

現状の内部構成:

| ファイル / 範囲 | 責務 | 主な型 |
|---|---|---|
| `native_window_pump.rs` | bounded request/ack、window-host reducer、全 placement の create/pump/publish/destroy、observation/intent 適用、typed shutdown/quarantine | `NativeWindowPumpRenderClient`, `PumpLifecycleEvent`, `PumpPlacementRequest` |
| `native_diagnostics.rs` | I1: perf ON限定のoutput相関ID、owner別固定counter/scalar snapshot、既存境界での有界集約。新しい起床・同期I/Oを所有しない | `DiagnosticOutputId`, `NativeDiagnostics`, `DiagnosticSample` |
| `native_window_host.rs` | presenter/HUD topology、visibility/geometry/region/z-order/focus/IME/cursor mutation、thread affinity | `NativeWindowHost`, `NativeRenderTargets`, `NativeWindowIntent` |
| `native_window_host/hud_window.rs` | HUD HWND RAII owner と wndproc/region mutation | `HudOverlayWindow` |
| `native_touch.rs` | presenter / HUD `PT_TOUCH` stream の bounded ownership 純ロジック、typed source、共通 recognizer adapter、座標/command 写像 | `NativeTouchOwnership`, `NativeTouchAdapter` |
| `native_presenter/mod.rs` | render facade と `overlay_draw` module 宣言 | — |
| `native_presenter/render_core.rs` | D3D11/DXGI/DComp、swap chain、共有 texture/keyed mutex、動画 present、egui overlay state/input変換 | `NativeRenderConfig`, `NativeRenderCore`, `NativeEguiOverlay` |
| `native_presenter/overlay_gpu.rs` | process-owned Instance/device epoch cache、configure/submission gate、device-loss latch、I1の生成時adapter/LUID診断 | `OverlayGpuService`, `DeviceEpoch` |
| `native_presenter/overlay_draw.rs` | overlay 描画関数群、panel 矩形計算、format helper、timeline marker/icon 描画 | `NativeOverlay*` 値型 |
| `native_presenter/grade_pipeline.rs` | 色調補正 / Creative LUT shader pipeline | `VideoGradePipeline` |
| `native_presenter/resample_pipeline.rs` | 表示 orientation、Lanczos3 / NIS / nearest、生成 topology 駆動 Anime4K multi-pass、RGBA16F 中間 RT | `VideoResamplePipeline` |
| `native_presenter/surface_policy.rs` | filter / 表示倍率 / resize / 上限から surface size と typed fallback を決める純関数 | `VideoSurfaceSizeDecision`, `VideoScaleFallbackReason` |

高頻度の mouse move、geometry/DPI、HUD raise、HUD visual/observation、App→render の HUD state は
sequence 付き latest-value slot で coalesce する。wndproc の slot は atomic pointer swap、pump の
visual/observation drain は non-blocking `try_lock` で、HWND owner から render への逆向き wait を作らない。
close/key/text/IME、button/wheel/touch/leave/destroy、
placement/source/action と pump lifecycle は bounded lossless channel で運び、満杯または切断時は
silent drop せず session quarantine にする。placement switch は hidden staging host を作り、render
の state/overlay/frame prime 後の `TargetReady(epoch)` で初めて publish する。失敗時は
`TargetFailed(epoch)` が staging だけを破棄し、旧 host/core と committed placement を保持する。

初回 open も hidden のまま frame を prime してから公開する (§1.916 a2、実装 2026-12-06)。
`NativeInitialPublishDecision` が、prime 成功、音声のみ、初期 hidden、既存の映像終端信号、期限到達の順で公開を決める。
終端は `video_decoded_eos(current_seek_serial)` / `decode_failed()` / decoder channel の切断を、
未提示 queue と channel がともに空であることと組み合わせて判断する。新しい decoder 信号は作らない。
`NATIVE_INITIAL_PRIME_LIMIT` は既存の `run_started` (render core 作成後) から 750ms。
壊れた・遅い動画でも準備中 / エラーの overlay と本物の HWND の入力経路を無限には遅らせないための上限である。
公開前は既存の App の黒い起動カバーが覆うため、上限までの待ちは見た目を悪くしない。
これは GPU 呼び出し自体のタイムアウトではなく、追加するフレーム待ちの上限で、cancel は最大 10ms 間隔で確認する。
音声のみと初期 hidden (トレイ内など) は prime を省略する。初期 hidden は GPU submit も Visible frame の生成も行わず、
公開後は従来の hidden hold に任せる。非表示中の状態更新・scale 変更と show 時の再提示の経路を保ち、pump の可視性の選択は変えない。

簡素化の検討: ループ内に公開待ちの状態を加える案より、ループ外の prime を採用した。
window event と順序を持つ command の処理は公開後に保つ。初回の映像に影響する latest-value の command だけは
各 prime の submit 前に、外向き通知のないものだけを受け取り、通常ループと同じ `handle_native_frame_visual_state_command` へ渡す (2026-12-07 レビュー対応)。
同 helper は既存の frame-refresh / display-color handler と geometry 等の処理を集約し、`cur_*` の再構築用 snapshot も同時に更新する。
`sync_native_source_seek_serial` / `receive_native_visible_frames` / `select_native_frame_candidate` を通常ループと共有し、
seek serial、stale / late 処分、記憶した再生位置の seek と first-frame の選択規則を複製しない。
prime は pacing 待ちなしで提示し、成功した frame と copy fence を `NativeFrameOutputContext` に引き継ぐ。
提示失敗は通常ループと共有の `discard_failed_native_present` でログと当該 frame の破棄だけを行い、期限内で次の候補へ進む。
同じ frame の再試行や専用の回復は行わない。ループは未提示 queue の次の frame から続く。

先読み対象は次の 11 command。いずれも `native_command_latest_slot` が Some のもので、動画の画素・変換・余白・描画領域に影響し、handler から App / engine へ通知しない (2026-12-07 R1 対応)。

- `SetVideoGrade`, `SetPanoramaPose`, `SetVideoZoomState`, `SetVideoCanvasColor`, `SetVideoGeometry`。
- `SetChromeSnapshot`, `SetVideoCompact`, `SetSeekStrip` (バー・固定領域・strip が動画の配置を変える)。
- `SetMetadata`, `SetVst3Panel`, `SetTileOverlay` (右パネルの予約可否、tile 表示に伴う通常 seek bar の高さが変わる)。

先読み handler の外向き通知を調べた結果:

| command / 手順 | handler が行うことと外向き通知 | prime での扱い |
| --- | --- | --- |
| Grade / PanoramaPose / ZoomState / CanvasColor | `frame_refresh::handle_native_frame_visual_command` が cur snapshot・GPU / renderer・scale preparation を更新する。失敗はログ。App / engine の通知なし | 先読み |
| Geometry / ChromeSnapshot / Compact / SeekStrip | 共有 handler が cur snapshot・transform / 予約領域・scale preparation を更新する。失敗はログ。App / engine の通知なし | 先読み |
| Metadata / Vst3Panel / TileOverlay | renderer 内の overlay データと dirty / preview 状態を更新する。tile / strip の preview clear は既存の `pending_overlay_commands` へ積むだけで、取り出して外へ送るのは公開後の通常ループ | 先読み |
| `prepare_initial_visual_layout` | 予約領域を照合し DComp transform を commit する。App / engine の通知なし | batch 後に実行 |
| `SetDisplayColorTransform` | 成功は renderer 更新だけだが、失敗時に共有の display-color failure を書き、`ui_event_tx.wake_ui()` で App を起こす | 元の順で公開後へ渡す |
| `RequestVideoScaleSettings` | 受付自身は desired の更新だけだが、適用成功の `finish_video_scale_commit` が App に `VideoScaleSettingsCommitted` (保存・成功通知用) を送る | 元の順で公開後へ渡す。prime は desired の適用・commit をしない |
| `SetAnime4kState` | desired / selected variant 自体は変更せず、core と overlay の budget / status を更新する。直接の通知はない。scale commit の `sync_overlay_video_scale_state` でも使う同じ投影を、要求より先に進めない | scale 要求とともに元の順で公開後へ渡す |

表示状態を適用するこれらの handler から engine event を送る経路はない。通常の frame readiness は別の公開手順が担当する。
`SetAnime4kState` の handler は desired を読み書きせず、selected variant も変更しない。送信側は Anime4K の選択時に
status / budget を送ってから scale 要求を送るため (`App::request_native_video_scale_settings`)、前者だけを先読みせず両方を元の順で渡す。

`prepare_native_initial_frame_visuals` は通常と共有の handler を呼ぶ。metadata / VST panel / tile / strip が batch にある場合は、
setter をすべて適用してから core の `prepare_initial_visual_layout` で既存の予約領域照合と transform commit を 1 回行う。
overlay の描き直し・入力処理・待ちは加えない。予約の答えが変わった場合は照合側が commit するため、重ねて commit しない。

その他の latest-value は HUD の内容・操作状態・前面化の要求であり、初回の映像変換の先読み対象にせず、元の順で通常ループへ渡す。
受信 batch の先頭から調べ、`native_command_latest_slot == None` の command (source / placement / visibility 等) に到達したら、
その command と残りを元の順で `deferred_transition_commands` に残す。次の prime 試行でも、その queue に順序付き command が残る間は先読みしない。
通常ループはこの queue を先に `pending_commands` へ移し、新しい受信分を後ろへ足す。新しい barrier 用 bool や別の順序 owner は持たない。
prime の GPU submit は `submit_native_initial_frame` の `presenter.present` と copy fence の取得だけに閉じる。
`source.video_scale_state` の desired は残し、公開後の通常ループの提示が既存の desired-scale present / commit / 通知を担当する。
公開前 cancel・失敗・古い受領の破棄では scale の成功通知を出さない。通知を受領へ保持する状態は加えない。
初期 config の filter / smoothing / Anime4K variant / budget は core の初期化で直接設定され、source の desired は初期値 Idle なので、
config だけの初回描画に desired の適用は必要ない。`anime4k_variant=None` は測定待ちの Lanczos 経路という既存の config 契約も保つ。
起動中に追加の scale 要求が来た場合だけ、最初の 1 枚が前の filter になることは設計判断で許容する。
display-color command も公開後に適用するため、その command による色変換は prime した 1 枚には反映しない。

prime から公開後の test-script inventory 作成までの fallible な処理は一つの Result にまとめ、
`finish_native_initial_startup` を通して戻す。通常のエラーは同 helper が core を消費して `detach` してから Err を返し、
呼び出し元が保持していた `NativeFrameOutputContext` を後で解放する。fence 未完の共有 pool lease が core より先に返ることを防ぎ、
ローカル変数の宣言順には頼らない。公開済みの通常終了と同じ detach → frame 解放の順にそろえる。

初期処理自身が観測した cancel は `NativeInitialStartupError::Cancelled` で区別する。prime の待ち / submit 完了後、
TargetReady の前、Published 待ち成功後の明示的な cancel では、同じ後始末が `first_presented_out=false` → pump shutdown →
core detach → frame 解放の順を守り、`Ok(())` で終了する。単に開いている途中で閉じたことで wrapper の faulted / init_error を立てない。
既存の attach / publish 待ち API 自体が返す String の Err は `Failed(String)` のまま扱い、従来の故障経路を変えない。
cancel の文字列一致や、その後の cancel flag によるエラーの読み替えはしない。

prime の提示成功時は GPU の所有だけを更新する。`NativePresentCompletion` は成功した present の outcome・開始時刻・GPU 呼び出しの
所要時間・late-drop 数を保持する消費型の受領情報で、`Published` 成功後に 1 回 `publish` する。
通常 present の Ok アームも同じ手順を使う。公開前の cancel / エラーではこれを消費せず、準備完了を通知しない。
受領は、提示した render-owned source epoch と frame の seek serial を `NativeFramePublicationIdentity` に保持する。
`publish` の入口で、要求側の共有 `source_epoch` (`Arc<AtomicU64>`、通常版でも render に渡す) と
`source.clock.current_seek_serial()` の両方を `native_frame_publication_is_current` で照合する。
古ければ、以下の副作用を一切実行せず受領だけを捨てる。frame / fence は現在フレームとして残し、既存の差し替え・retire に任せる。
これにより、公開待ち中に受け付けた B への source swap に A の readiness を流さず、新しい seek の anchor に古い PTS を書かない。
新しい source / seek の最初の提示と通知は通常ループが行う。
次の副作用をすべて公開後に行う (提示の計測値は prime 時の値を保持):

- startup timeline の成功確定、present の wall / PTS 記録、drift / offset / underrun 診断、present 統計・HUD の perf sample・summary / fullscreen_present の出力。
- `last_displayed_pts_bits` / `displayed_frame_seq`、`first_presented_out`、engine の `FirstFrameReady` と既存の満杯時の保留、seek override / fallback anchor の更新。
  音の無い再生で遅れて出たフレームへ時計を戻すのは、選んだ時点で次のフレームが届いていない (デコードが間に合っていない) 時だけ (§1.1362、[§1.1114 の計画](audio-output-1114-plan.md) §9.5)。
- source の初回提示で navigation preview の clear を 40ms 後へ予約、output の `first present probe` を 1 回記録 (記録する開始時刻は prime の開始)。

再生状態の通知は `publish_native_frame_readiness` を hidden hold とも共有する。hidden hold は既存どおり
GPU present / timeline 成功 / first present probe を行わず、初回の navigation preview を即時 clear する。
§1.1390 案 1: 同じ seek serial の最初の絵を提示済みかは、`first_frame_event_last_epoch` (通知済み) と `pending_first_frame_event` (通知待ち) の両方で判定する。
通常ループ・prime・readiness の初回判定を揃え (K1)、通知待ちでも次の絵は通常の選択規則に従う。
通知の再送はエンジンへの配送のために続け、停止中の idle 判定より先に行う。
egui の `VideoPlayer::tick` でも `first_frame_event_last_epoch` で同じ serial の初回を判定し、
選べる最初の 1 枚を通知・時計更新するまで後続の frame は queue に残す。
残りがあれば次 tick を予約し、着地後の時計で選び直す (K1・K2)。
native と egui は `paused_video_selection_idle` を共有し、停止中・seek override なし・初回提示済み
なら新しい絵の選択を休止する。egui でも受信と古い serial の処分は続ける。遅れて届く
`SeekCompleted` や長い後ろ送りで、音声 readiness が揃うまで時計が元の基準位置にあっても、
選んだ絵を維持する。
`paused_seek_landing_can_clear` も共有し、停止中は音声付きの通常シーク・コマ単位のジャンプでも
着地の PTS への時計更新と seek override の解除を映像側で行う。
GPU frame / fence 所有の更新だけは prime 時に済ませ、公開後に同じ frame を再び commit / count しない。

App の契約の照合 (App は変更しない): `VideoPlayer::native_presenter_pending` は公開前も true のままなので、
`native_video_presenter_pending_for_fs` と `render_fullscreen_viewport_with_outcome` の `startup_cover` が
HWND=0 の間に早く外れることはない。`ensure_native_video_front` は公開済みの HWND を得てから
`native_video_front_synced_hwnd` を記録する。fast swap の Ready と `poll_video` の HUD 再生状態も公開前には進まない。
engine の `FirstFrameReady` と fallback anchor の更新も公開後なので、prime の段階で音声 / 時計を進めない。

初回 open の a1 は `Open` 直後に `NativeRenderPreparation` を render thread で作り、attach 待ちと窓の生成に
D3D11 device/context と overlay の wgpu epoch 作成を重ねる。placement 切り替えと既存テストの
`NativeRenderCore::new(config)` は従来どおり自分で D3D11 を作る。config の呼び出し元は増やさない。
overlay は同じ DX12 / HighPerformance の選択を surface 無しで行い、後から surface を支える healthy epoch なら再利用する。
非対応なら従来の compatible_surface 付き adapter 作成へ進む。選択と作成は同じ epochs の lock 内で行い、重複作成を防ぐ。
正確な surface format は caps が決まるまで不明なので、egui_wgpu renderer の前倒しは行わない。
`render core created in` の総時間は attach 後の core 作成だけで、`pre_attach_d3d11` / `pre_attach_overlay_epoch` は
その外で窓作成に重ねた準備時間、`attach_wait_after_prepare` はその後に残った attach 待ち (すべて ms)。
pump の create ログと合わせて重なりを読む。前倒し時間を core 総時間の内訳として足さない。
まれな失敗は既定どおりログ + 既存の故障通知で割り切り、新しい回復処理は作らない。
D3D11 device/context の準備失敗は同じエラー文で Err を返し、従来の render-thread wrapper → `render_fault` が pump を終了させる。
overlay epoch の事前準備失敗はログに残して続行する。attach 後の `NativeEguiOverlay::new` が既存の選択を行い、
失敗時も既存の `egui_overlay=None` の fallback とログへ進む。事前準備だけの失敗で動画全体を faulted にしない。

native overlay から UI thread へ戻るコマンドの App 側 dispatch は
`src/app/native_video.rs` に分離している。`VideoPlayer` / `NativeVideoOutput` は
event channel で App に通知し、App 側がシーク、ブックマーク、ピン、VST3 操作、
外部 URL open などの状態更新を行う。

VST3 再生中パネルは `egui::Area::movable(true)` で overlay 内をドラッグできる。
ドラッグ終了時は native overlay command として UI thread へ戻し、
`settings.vst3_panel_pos` に logical points の左上位置を保存する。復元時は現在の
overlay bounds に clamp するため、解像度・DPI・モニター構成が変わっても画面外に
取り残さない。

ネイティブ DComp 経路を採用した理由:

- eframe の `show_viewport_immediate` で借りる winit ビューポートは DWM 合成下で
  動作するため、4K 60fps + perf overlay + 動画フレーム描画の合成が DWM の
  `vblank` バジェットを超えて hitch する事例があった
- ネイティブ HWND + DComp で「動画レイヤ」「余白色を描く canvas レイヤ」「egui overlay レイヤ」を
  別々の swap chain に分離し、動画レイヤだけを高頻度 present、overlay は必要時のみ
  redraw する構造に変えることで pacing が安定した
- DComp root 最下層の canvas は native video letterbox の所有者で、生成 / resize / placement recreate に
  `Settings::fullscreen_video_margin_color` の current RGB を使う。live 変更は同色なら no-op、clear と `Present` が成功してから presented color を
  更新する。`NativeEguiOverlay` は canvas RGB を複製せず、場面サムネイル / 波形の seek strip は両方とも
  固定暗色のまま保つ。birth / recreate は config の current 値を使う。動画 swap chain 自身の clear は映像面内部の backfill なので
  黒のままにする。pause 中の visible `DisplayResolved` frame は既存の visual-change 再 present を通し、
  hidden frame は show 時の既存再 present で新しい source 外色になる。HUD / 左右パネルの暗色面は canvas と
  分離したまま保つ。
- メタデータパネルは FFmpeg format metadata から title / artist / description /
  HTTP(S) の元動画 URL (`comment` / `PURL` / `webpage_url` 等) を受け取り、description 内 URL も
  `ui_text_links` でリンク化する。リンククリックは native overlay command として
  UI thread へ戻し、`VideoPlayer::set_playing(false)` 後に
  `opener` 経由で既定ブラウザを起動する。URL は `external_links` で HTTP(S) のみに制限する。
- 経緯と設計判断は [docs/archive/video/dcomp-native-presenter-integration-plan.md](archive/video/dcomp-native-presenter-integration-plan.md)
  に詳細あり (Phase A〜D の段階的移行)

#### 動画オープン準備中 HUD のデバッグ環境変数

`src/video/avio_progress.rs` は custom AVIO で `avformat_open_input` /
`avformat_find_stream_info` の進捗を `PreparingProgress` に反映し、native presenter
overlay の中央 status に「メタデータ読込中...」「ストリーム解析中...」を表示する。
高速な SSD / OS cache では表示が一瞬で終わるため、実機確認用に以下のデバッグ環境変数を持つ。
どちらも **demux worker だけ**を待たせ、UI thread は止めない。

- `MIV_DEBUG_VIDEO_PREP_DELAY_MS=<ms>`: `phase=OPENING` と file size を設定した直後、
  open 開始前に固定 sleep する。最大 60000ms に clamp。
- `MIV_DEBUG_AVIO_READ_DELAY_MS=<ms>`: custom AVIO の read callback ごとに sleep する。
  `phase != DONE` の準備中だけ有効で、open 完了後の通常 packet 読み込みは遅くしない。
  1 read あたり最大 250ms に clamp。
- `MIV_DISABLE_AVIO_PROGRESS=1`: custom AVIO を使わず旧 `ffmpeg::format::input(&path)`
  へ直接フォールバックする切り分け用。進捗バイト数は取れないが、再生可否の確認に使う。

#### `tile_thumbnails.rs` / `tile_thumb_cache.rs`

フルスクリーン中の **タイルモード** (`S` キー / ホバーバー ▦ ボタン) で使う、
動画から複数フレームを一括抽出して並べる仕組み。

- `tile_thumbnails.rs`: 一括サムネイル抽出 worker。指定動画から N 個の絶対 PTS で
  フレーム取得。`settings.video_hw_decode` が有効なら seek hover サムネと同じ
  補助 D3D11VA decoder を優先し、HW 初期化 / decode 失敗時は worker 内で SW decode
  にフォールバックする。FFmpeg seek 系統は `screenshot.rs` と同じ one-shot 方式。
  backward seek 後は **`pts >= target_secs` の最初のフレーム**を採用する
  (= 再生で同位置にシークしたとき表示されるフレームと一致させる)。decode 数に
  上限は設けない — 長尺 GOP でも必ず target に到達するため (上限を置くと GOP 長に
  よってサムネが実位置からずれる)。EOF まで target に届かない末尾付近のケースは
  最後にデコードできたフレームを fallback に使う。worker は cancel フラグを
  1 パケットごとに確認するので別 interval / 動画への切替時は自然終了する。
  同じ frame-selection は seek hover サムネ `thumbnail.rs` と共通
- `tile_thumb_cache.rs`: 共有 `video_tile_thumbs.db` の永続キャッシュ。タイル / resume サムネイルは
  SQLite + WebP で、タイルは **絶対 PTS をキー**にしているため動画の長さが変わっても再ヒットする
  (Phase 8.C の修正)。粗い全尺波形の新規 chunk は `video_wave_chunks_track` に stream index 明示で保存し、path、
  stream index、動画 mtime / size、bin 幅・総 bin 数、format version の完全一致時だけ再利用する。旧 `video_wave_chunks` は既定トラックに限り互換読みする。既存のファイル単位・
  フォルダ単位・全件削除は両方のキャッシュを同時に消す
- **抽出幅は `settings::VIDEO_TILE_EXTRACT_WIDTH` (640px) に固定**。列数・モニター解像度・
  どのモニターで再生するかに依らず常に同じ幅で抽出・保存するので、キャッシュは
  「動画 × 絶対 PTS」で 1 行に集約され、列数を切り替えても解像感が混ざらない
  (旧実装は接続モニター最大幅 / 最小列数から導出していたため、列数や候補変更で
  抽出幅が動き、640/960 が混在し得た)。表示用の `tile_w` / `tile_h` は別途
  `VideoTileState` が持ち、native overlay が描画時に `tile_rect` へスケールする。
  抽出幅を表示が超える構成 (横長 4K での 4 列など) は egui の拡大描画で許容する。

タイルモードの UI 描画は `native_presenter/overlay_draw.rs` の以下 2 関数で構成する:

- `draw_native_tile_overlay` — 中央 preparing 文言とサムネイルグリッドを描画。
  選択中のキーボードカーソルは、サムネイルだけでなく下の時刻ラベルまで含むセル背景を
  黄橙系で強調し、時刻は暗色文字で描く。
  **`egui::Area` の order は `Order::Background` 固定**。グリッドは全画面を不透明黒で
  塗り、かつ全画面の click sense を登録するため、chrome (上部バー / toast =
  `Order::Foreground`) と同じ order に置くと、egui が click されたレイヤを
  `move_to_top` する仕様により「グリッド背景を 1 回クリック → グリッドが上部バーの
  上に昇格 → 黒塗りが上部バーを丸ごと隠す」という回帰を起こす。order を分けておけば
  描画順が固定され `move_to_top` の影響を受けない。Foreground に戻さないこと。
  あわせて、`render_once` ではタイルモード中 (`tile_overlay.is_some()`) は perf overlay
  (`Order::Middle`) を描画しない。grid が `Order::Background` の不透明塗りなので、
  perf を描くと grid の上に乗ってサムネイルと click (seek) を塞ぐため。
- `draw_native_top_bar_tile` — 通常再生時の `draw_native_top_bar` と同じ 54px の
  上部バーを描画し、タイトル / 解像度 / fps / コーデック / duration / タイル間隔 /
  抽出進捗 (`N/M`) を表示する。右側に 3 ボタン: × (`ToggleTileMode`)、
  5x5 / 3x3 グリッドアイコン (`TileColumnsDelta { delta: ±1 }`)。Ctrl+ホイールでの
  列数切替と等価で、ショートカットの発見性を上げる目的で並べてある。
- `NativeOverlayTileOverlay` には `fallback_file_name: String` を含む。ホイールで
  別動画に切り替わって metadata が None になる数フレームでも上部バーにファイル名を
  出すための fallback。`sync_native_video_tile_overlay` が `state.video_path` から
  詰める。`preparing_with_filename(name)` コンストラクタで preparing 状態にも値を
  通す。
- S タイル表示中は `NativeEguiOverlay::render_once` がタイル overlay を描画して早期
  return するため、通常の center status HUD (`PreparingStatus` →
  `build_preparing_message`) は描画されない。動画→動画の tile fast-swap では
  `NativeOverlayTileOverlay::video_open_status` に `player.prep_progress().snapshot()`
  を詰め、タイル overlay 側で「メタデータ読込中...」「ストリーム解析中...」を表示する。
  実際のタイル抽出待ち (`video_open_status == None`) は「タイルを準備中...」として
  動画オープン待ちと区別する。
- `video_tile_mode_active` は「ユーザーが S でタイルモードを開いている」という mode flag。
  `video_tile_state` は worker / サムネ snapshot を持つ実体 state で、source-swap 中や
  metadata 未到着では一時的に `None` になりうる。mode と state を混同すると、動画切替中の
  path mismatch で `video_tile_state` を捨てた瞬間に、タイルモード自体まで無音で解除される。
- S タイル表示中も `FsToggleWindowMode` (既定 F11) は有効。MainWindow / Fullscreen 間は
  `SwitchPlacement` で presenter の表示先だけを切り替え、App が保持する
  `video_tile_mode_active` / `video_tile_state` は維持して次フレームに新 presenter へ overlay を
  再同期する。DetachedWindow では presenter を移さず、host の borderless と client rect を
  切り替える。タイル状態を presentation switch の許可条件にしてはならない。
- `video_tile_reopen_pending` は「タイル表示中に動画を切り替えたが、次動画の info がまだ無い」
  場合の短期 retry 予約。通常のホイールナビゲーション (`NavigateItem`、旧 `WheelNavigate` /
  `try_start_native_video_fast_swap` / `NativeVideoSourceSwapPending` の `reason=navigation`)
  では、`video_tile_mode_active == false` なら `cancel_stale_video_tile_reopen()` で必ず
  破棄する。これを怠ると、過去の tile timeout / reopen 予約が残り、ホイール移動だけで
  突然タイル画面へ戻る。
- `open_native_video_fullscreen_from_navigation()` は `try_start_video_tile_fast_swap()` を
  通常 fast-swap より先に呼ぶため、tile fast-swap 側は **最初に tile context
  (`video_tile_mode_active` or `video_tile_swap_pending`) を確認してから** `NativeVideoSourceSwapPending`
  を見ること。順序を逆にすると、通常動画モードで `reason=navigation` の source-swap
  pending 中に次のホイールが来た時、tile 側が pending を横取りして `reason=tile` に
  書き換え、ホイール移動だけでタイル画面に入る。

`ui_video_tile.rs` は state 構造体 (`VideoTileState`) と worker spawn
ロジックだけを持ち、egui 描画関数は v0.9 系で削除済み。

`build_video_tile_state_for` のタイル枚数計算 (`max_rows` / `pick_interval`) は
**描画先と同じ画面サイズ**を基準にする必要がある。タイルは native presenter
(モニター全面を覆う別 borderless HWND) に描かれるので、`ctx.content_rect()`
(= メイン egui ウィンドウ。別モニター / 別サイズになり得る) を渡すと、縦横比が
食い違うモニター (特に縦長) で「生成枚数 < 敷き詰められる枚数」になり画面上部
だけ埋まる。`App::video_tile_layout_size` が presenter HWND の `GetClientRect` +
`GetDpiForWindow` から実クライアントサイズ (points) を取り、取得失敗時のみ
`ctx.content_rect()` にフォールバックする。タイル生成系の呼び出し元 (S キー /
▦ ボタン / tile fast-swap / reopen / 列数変更) はすべてこの関数を経由する。

## 経路選択ロジック (起動時 1 回)

`src/main.rs` で以下を実行する。`GpuVideoDevice` は decoder の HW デコード + native
presenter への NT-shared blit に使うので、wgpu backend の種別とは独立に常に作成を
試みる。失敗時は D3D11VA 共有 blit を使わず、SW decode または FFmpeg 側 HW decode からの
CPU upload 経路で native presenter が描画する。

```rust
let backend = rs.adapter.get_info().backend;
crate::logger::log(format!("wgpu backend selected: {backend:?}"));
match crate::video::gpu_renderer::GpuVideoDevice::new() {
    Ok(dev) => app.gpu_video_device = Some(dev),
    Err(e) => crate::logger::log(format!(
        "GPU video device: failed (will fallback to CPU readback): {e}"
    )),
}
```

`GpuVideoDevice::new` のシグネチャから `vsr_enabled: bool` 引数は削除 (= VSR を扱わなくなるため)。

旧 `init_video_pipeline()` (egui_wgpu の callback_resources に動画 wgpu パイプラインを
登録する起動時処理) は native presenter 必須化と同時に削除済み。

## VideoFrame 形式

```rust
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub data: VideoFrameData,
    pub pts_secs: f64,
    pub seek_serial: u64,
}

pub enum VideoFrameData {
    /// CPU 経路。`Vec<u8>` は width * height * 4 の **RGBA8** (decoder 側 swscale が
    /// `Pixel::RGBA` 出力を生成する)。native presenter の
    /// `copy_cpu_rgba_to_swapchain_bgra` が RGBA→BGRA 変換しつつ swap chain backbuffer
    /// に `UpdateSubresource` で upload する。
    Cpu(Vec<u8>),
    /// GPU 経路。NT 共有テクスチャ + fence で native presenter が `OpenSharedHandle` 経由
    /// に取得して自分の swap chain にコピーする。
    #[cfg(windows)]
    Gpu(crate::video::gpu_renderer::D3d11Frame),
}
```

`Nv12Direct` variant は **削除** (Phase 2 で導入したが、その経路自体を撤回するため)。
seek 時の target 前 keyframe / preroll frame は decoder 側で drop されるため、
`VideoFrame` には readiness から除外する preview 用フラグを持たない。

## アスペクト比 (SAR) 補正

アナモフィック動画 (NTSC DVD・一部のキャプチャ素材など) は raw pixel 解像度
(`width × height`) と表示比が一致しない。例えば 720×480 + SAR=97/80 の動画は
DAR ≈ 1.819:1 (= 16:9) で表示すべきで、square pixel で扱うと縦長になる。

mIV は **decoder で SAR を読み取り → 各 `VideoFrame` に同梱 → native presenter の visual
transform で anisotropic scale として適用する**。回転・反転も同じ display geometry の
所有境界に置く:

- `decoder.rs` の `normalize_sar(num, den) -> (u32, u32)` で `AVCodecParameters.sample_aspect_ratio`
  を正規化 (0/0・0/1・負値はすべて 1/1 に倒す)。値は `VideoInfo { sar_num, sar_den }` で UI 層へ
  伝搬すると同時に、**`VideoFrame { sar_num, sar_den }` として各フレームにも載せる**。
- presenter は `present()` で受け取ったフレーム自身の SAR を現在の display geometry と比較し、
  必要なら visual transform をその場で更新する。
  これにより SAR は decoder → `video_tx` → presenter thread の **速い経路**で届き、ソース切替
  (fast-swap) 直後の最初のフレームから正しい SAR で描かれる。`VideoPlayer::tick` 経由の
  `set_native_video_geometry(num, den, orientation)` コマンド
  (= decoder → `info_rx` → UI tick → command channel
  の遅い経路) は残してあるが、frame 同梱 SAR が先に反映されるため通常は no-op の safety net。
  mid-stream の SAR 変化は frame 同梱なので自然に追従する (bwdif フィルタも frame.aspect_ratio()
  で keying)。
- `NativeRenderCore::update_video_visual_transform()` は `compute_video_visual_transform()`
  helper (純粋関数、unit test あり) で transform 行列を計算する:
  ```
  display_w = surface_w * sar_num / sar_den
  scale     = min(target_w / display_w, target_h / surface_h)
  M11 = scale * sar    (= 横方向だけ余分に伸ばす)
  M22 = scale
  ```
  SAR=1:1 の動画は `M11 == M22` で従来挙動と完全に同一 (regression-safe)。
- swap chain backbuffer / VPP / CPU upload はすべて raw encoded サイズのまま動く
  (= 余計な GPU/CPU 仕事ゼロ、stretch は DComp 側で 1 度だけ走る)。
- タイルモードのセル比率 (`ui_video_tile.rs`) も同じ SAR を反映する。

## 表示行列 (回転・反転) 補正

表示の向きは、stream orientation → source user rotation → display mirrorの順で合成する。
利用者の回転は既存rotation_dbの動画の行から読み、通常open・fast-swap・遅延切替のsource情報に結び付ける。
再生中の変更はsource epoch付きcommandで現在sourceだけに適用し、同じパスを表示する全contextのlive/parked出力へ送る。
回転変更ではそのsourceの拡大表示を解除し、再作成時はsourceが保持する回転で初期化する。
NativeRenderCoreはstreamの生の値と利用者指定を別々に保持し、表示・surface・拡大準備・copyは
共通のeffective orientationを使う。360度中はstreamだけを使い、利用者の回転・反転の要求は保持する。
visual commandは全contextのlive/parked出力とsource swap中の出力へ配送する。
LegacySourceではDComp transformを更新し、DisplayResolvedでは準備を失効させ、停止中も現在frameを描き直す。
初期commandと作り直しにも同じ要求値を渡す。HUD・seek preview・タイル・キャプチャ・Remoteには表示反転を合成しない。

静止画キャプチャは要求時点の保存済み回転をworkerへ渡し、stream orientationの画素化後に
画像の `capture::rotate_dynamic_image` で回転する。保存・clipboard・本への追加・外部ツールの現在frameが共通の
`screenshot::capture_frame` を使う。外部ツールの実体化cacheは要求に含む回転も同一性に含める。
これは統括の仮決定 (2026-12-10、利用者の確認待ち)。表示専用の左右反転は含めない。

sourceの要求と、現在表示中のsurfaceの向きは所有者が異なる。
`VideoSurfaceContent::LegacySource` はそのsurfaceへ適用済みの向きを保持し、resize・bars・後着metadataの
transform更新もこの値を使う。source採用は新しい利用者回転を保持するだけで旧surfaceへCommitしない。
最初の新frameで適用する向きが異なれば、同寸法でも既存のsurface交換経路を使い、描画済みの新surfaceと
transformを同じDComp Commitで採用する。通常の同source手動変更は現在frameの所有がある場合に限り
既存surfaceのtransformを更新する。
詳細は[左右反転設計](display-mirror-1039-plan.md) §4.1・§4.3。

MOV / MP4 などは decoded pixel を横向きのまま格納し、stream side data の
`AV_PKT_DATA_DISPLAYMATRIX` で表示方向を指定することがある。mIV は
`display_metadata.rs` で 3x3 行列の線形部分を読み、16.16 固定小数の
`atan2(m[1], m[0])` を 0 / 90 / 180 / 270 度へ正規化する。2x2 部分の行が直交しない、
quarter-turn に一致しない、または退化した行列は identity に倒す。行列式が負なら
reflection を保持するため、4 回転と反転の全 8 orientation を表現できる。

- 正規化値 `VideoOrientation` は SAR と同じく `VideoInfo` と各 `VideoFrame` の両方に載せる。
  frame 同梱値を `present()` が直接読むため、fast-swap 後の最初のフレームから新 source の
  SAR と orientation が一組で適用される。`SetVideoGeometry` は presenter 再構築時の再適用を
  含む低速側 safety net である。
- decoded surface / swap chain は encoded サイズ・向きのまま保つ。
  `compute_video_visual_transform()` が SAR 補正後に orientation を合成し、完全な
  `M11 / M12 / M21 / M22 / M31 / M32` を返す。90 / 270 度では表示 bounding box の
  幅・高さを転置してから viewport へ fit し、負方向へ伸びる回転・反転は offset で
  原点へ戻す。identity の計算値は従来の SAR-only transform と完全に同じ。
- タイルセル比率と見開きの縦横判定は、共通の
  `display_dimensions()` / `display_pixel_dimensions()` で SAR + orientation 適用後の
  寸法を使う。native HUD の配置は viewport 基準であり source aspect を持たない。
  HUD に表示する「解像度」の数値自体は従来どおり encoded サイズを保つ。
- seek preview (`thumbnail.rs`) と動画タイル (`tile_thumbnails.rs`) は FFmpeg decode 後の
  RGBA pixel を回転・反転し、SAR 込みの表示比で縮小する。永続 WebP cache は
  `render_version` で回転導入前の行を stale 扱いにして再生成する。
- 静止画キャプチャ (`screenshot.rs`) は DComp transform を通らないため、返却する RGBA pixel
  自体を同じ orientation で回転・反転する。
- Windows Shell API (`IShellItemImageFactory`) が生成する通常の動画サムネイルには
  **この補正を重ねない**。Shell が既に display matrix を反映しており、追加すると二重回転になる。
- detached viewer は共通 `VideoPlayer` / native presenter を使うので同じ geometry が効く。
  detached 固有の predicate / viewport state は持たない。動画→音声モードは visual を表示しないが、
  同じ `VideoInfo` / `VideoFrame` の所有モデルを変えない。

### ジオメトリ更新 — swap chain の原子的差し替え

`present()` は毎フレームの先頭でフレーム実寸・SAR・orientation を見て分岐する:

- **表示面の寸法と種類がともに不変** (`present_reusing_surface`): 既存の `swap_chain` / `backbuffer` をそのまま
  再利用。SAR / orientation だけ変わった場合は `update_video_visual_transform` で transform を
  作り直す (swap chain content は正しいので中間状態は生じない)。
- **表示面の寸法か種類が変わったとき** (`present_with_surface_swap`): **新しい video swap chain を別途生成し、
  原子的に差し替える**。手順:
  1. `create_video_swap_chain` で新 swap chain + backbuffer を生成 (まだ visual には繋がない)。
  2. 最初の正しいフレームを新 backbuffer へ copy。
  3. GPU がそのフレームを**描き終えるのを待つ** (`IDXGIDevice2::EnqueueSetEvent`、上限 300 ms)。
     待つ間は旧 swap chain が付いたままなので、旧フレームが見え続ける。
  4. 新 swap chain を `Present`。
  5. `_video_visual.SetContent(新 swap chain)` + `SetTransform2(新 transform)` を
     **1 回の `Commit`** で適用。DComp は 1 Commit のバッチを原子的に適用するので、
     compositor から見ると「旧 swap chain + 旧 transform (整合)」→「新 swap chain
     (描き終えたフレームを提出済み) + 新 transform (整合)」と一気に切り替わる。
  6. `wait_for_video_transform_commit` (`WaitForCommitCompletion` + `DwmFlush`) で
     Commit が DWM 側の表示 tick まで反映されるのを待つ。
  7. 旧 swap chain を `retired_video_surfaces` (深さ `RETIRED_VIDEO_SURFACE_DEPTH`) へ
     移して遅延破棄。

**なぜ原子的差し替えか**: 旧実装は同一 swap chain に `ResizeBuffers` をかけていたが、
`ResizeBuffers` は旧 content を破棄するため「未提示」の中間状態が生じ、そこを compositor が
拾うと黒や「左上にずれた縮小フレーム」が 1 フレーム見えた。さらに DComp transform commit と
swap chain `Present` は compositor に原子的にラッチされないため、`WaitForCommitCompletion`
だけでは「新フレーム + 旧 transform」の混在を防ぎ切れなかった (2026-05-15、複数回の実機録画で
確認)。新 swap chain を**フレーム投入済みにしてから 1 Commit で content+transform を同時
差し替える**ことで、`ResizeBuffers` を使わず中間状態を構造的にゼロにする。さらに
2026-05-15 の実機検証で `WaitForCommitCompletion` だけでは 3840→1920 の縮小 swap 時に
新 content が旧 transform で 1 refresh 見えることがあったため、黒フレームを挿入せず
`DwmFlush` だけを追加して DWM 側の反映まで同期する。

**なぜ描き終えるのを待つか (§1.1257)**: `Present` が返っても、GPU が描き終えたとは限らない。以前は待たずに
付け替えていた。観測 (2026-12-24、サブ PC2 の録画、一時停止中のシーク): 差し替えの直後に後ろの余白の色が
1〜3 コマ見えることが 20 回中 20 回あり、待つようにした試験用の版では 20 回中 0 回。
推定: 描き終えていない新しい面に、付け替えた時点でまだ何も出ていなかった。
保証するのは描く命令が終わったところまでで、DWM がその絵を採ったことまでは保証しない。
時間切れ、またはイベントを使えないときは、ログを残して以前と同じ順番で進む (イベントの後始末は下の設計書 §8.4)。
待った後にデバイスの喪失を確かめ、失われていれば `Present` の失敗と同じ `Err` を返して旧 surface のまま残す。
待ちの実測は、一時停止中のシークで 30〜122 ms、再生中で 0〜13 ms、多くは 4 ms 以下 (サブ PC2)。
待つのは動画の描画スレッドだけで、UI スレッドと窓のメッセージの処理は待たない。
設計と比べの記録は [video-surface-swap-order-1257-plan.md](video-surface-swap-order-1257-plan.md)。

**旧 surface の遅延破棄**: `SetContent` 切替後も DComp/DWM がしばらく旧 content を参照
しうるため、旧 swap chain を即 drop せず `retired_video_surfaces` に数世代分残す。
`RetiredVideoSurface` の Drop が swap chain + frame-latency waitable を解放する。

`video_surface_swap` perf イベントに `surface_width/height` / `sar` /
`rotation_degrees` / `reflected` / `geom_ms` /
`commit_sync_ms` / `retired_len` / `draw_wait_result` / `draw_wait_ms` を記録する。`geom_ms` は差し替え全体の時間で、描き終えるのを待つ分を含む。

動画→動画 source swap では native presenter HWND / DComp tree を維持するため、
`App::open_fullscreen` は既存 presenter HWND がある場合にメイン HWND を再 cloak しない。
メイン HWND の `DWMWA_CLOAK` true→false をホイール切替ごとに挟むと、OBS には映らない
物理画面側の DWM / MPO 合成面のちらつきとして見えることがあるため、初回動画入場時だけ
cloak を使い、presenter 継続中の source swap は presenter 内の visual 更新だけで完結させる。

UI に出す解像度表記 (動画情報パネル等) は MediaInfo / VLC / FFmpeg の慣例に合わせ
**encoded サイズのまま** (例: `720×480`)。DAR の併記は将来検討。

## ライフサイクル管理

- **native output の故障と source swap (§1.135)**: render thread の panic / terminal error と pump の
  `record_fault` は、output lifetime で共有する一方向の `faulted` を詳細ログ・通知より先に立てる。
  panic payload の `&str` / `String` またはエラー詳細は最初の故障ログに残し、`init_error` には
  利用者向けの固定文言を渡す。通知を take しても故障印は残る。`reusable_for_swap` は
  `!closed && !faulted` とし、source swap の即時開始、deferred 開始・完了で確認する。
  通常ナビの `try_start_native_video_fast_swap` は decoder 枠が空いていても deferred で集約する。
  故障後は既存の BackendFault close / shutdown に任せ、自動再試行はしない。次に利用者が動画を
  開いたときの通常 `start_fs_load` → `VideoPlayer::open(Some(config))` で新しい output を作る。
  まれな失敗はログと通知で割り切り、故障種別・専用の回復状態・poll 終端の統合は追加しない。
  永続 `video_seek_strip_state` は消さず、detached 述語 / viewport 経路も変更しない。
- **VideoPlayer の Drop**: `cancel.store(true)` → decoder thread が exit、`audio.take()` で cpal stream 停止
- **VideoPlayer.shutdown() の用途**: 動画切替時に Drop より早く audio を切るため (= 残音を防ぐ)
- **GpuVideoDevice の Drop**: D3D11 リソース全解放、fence の NT shared handle を `CloseHandle`
- **GpuVideoDevice::release_unused(reason)** (§1.1311): 共有 D3D11 device を使う `HwDevice` が `UseLease` を持つ。
  最後の返却から 5 分で `video-idle-release` が解放する。判定後に新しい利用が始まった場合は、各 cache の lock 内で
  `still_idle()` を見て残りの解放を中止する。トレイ格納時は `video-tray-release` が再生中でも解放する。
  device 自体は残しつつ、cache 所有の `hw_frames_pool` ref、`processor_cache`、`in_use=false` の
  `shared_output_pool` slot の順に解放する。各 cache の lock を放してから D3D11 context を lock し、`Flush` を 1 回呼ぶ。
  5 分の解放で使用中の面が残れば、さらに 5 分後に外す。稼働中 decoder / presenter の参照は保護され、必要な cache は
  通常の acquire 経路で lazy に再作成される。VST3 bridge / plugin chain は停止しない。
  詳細は [設計](video-gpu-idle-release-1311-plan.md)。
- **タスクトレイ格納時の hidden lifecycle**: `hide_to_tray()` は transport を変更しない。mounted
  context、active detached context、全 ParkedLive bundle と source-swap pending が所有する native output へ
  `SetWindowVisible(false)` を FIFO で送り、既存 `WindowHostState::Hidden` へ遷移させる。動画→音声モードと
  tray residency は同じ typed visibility owner を使う。動画は pacing queue / decoder channel を drain し続け、
  最新 frame 1 枚を hold する。単体音楽には presenter が無いので transport だけがそのまま走る。格納前から
  pause / EOF ならその状態も変更しない。resume 位置は hide 時点にも保存するが、再生制御には使わない。
- **tray residency 中の App cadence / EOF advance**: Win32 `SW_HIDE` 後は通常の eframe repaint が
  hidden HWND へ `WM_PAINT` を配送できないため、追加の入力がなければ `App::update` は 0 Hz になる。
  decoder / audio / native render thread は継続し、demux EOF も clock までは届くが、audio drain 後の
  `EngineState::Eof` 確定 (`VideoPlayer::tick`) と次 item 選択 (`poll_video`) は UI owner に残る。そこで既存
  `mimv-tray` thread の 50ms pump は、mounted / active detached / ParkedLive の current player が error / EOF
  でなく play intent を持つ間、未処理の continuous EOF、またはその candidate resolver / typed source
  handoff 中だけ hidden main HWND へ `WM_PAINT` を post し、winit の `RedrawRequested` を最大 20 Hz で起こす。
  paused player、処理済み terminal EOF、still、current でない cache、tray residency 自体は gate を立てない。
  可視性は毎回 `IsWindowVisible` でも確認するため、restore race 用の App flag / delay / retry はない。音声
  ファイルと動画→音声モードも同じ `FsCacheEntry::Video` transport owner / continuous EOF action を通るため、
  別 wake 経路を持たない。
- **tray residency 中の host / session ownership**: `maybe_intercept_close()` が close を tray hide に変換した
  フレームも `App::update` を最後まで進め、active fullscreen/F12 と passive/ParkedLive の immediate/deferred
  viewport を同じ ID で登録する。各 viewport には `Visible(false)` を明示し、tray 中の internal recreate も
  hidden で開始する。従来の early return はこの登録を省略して egui host HWND を teardown し、その WS_CHILD
  presenter も `WM_DESTROY` にしていた。`native window visibility cancelled` はその terminal teardown が output
  cancel を立てた後、visibility ack 待ちが返す結果であり、資源節約ポリシーの producer ではない。
  media/pending/detached session は play intent に関係なく同じ owner に残し、plain still fullscreen だけは閉じる。
- **tray residency の資源コスト**: decoder、audio clock、native window pump/render thread、presenter HWND、
  DComp/swap chain、in-use D3D11VA/shared texture と最新 frame 1 枚を保持し、decode は full rate で継続する。
  したがって不可視中も動画 decode の CPU/GPU/電力コストを負う。代わりに EOF と audio clock を通常経路で
  進め、復帰時の seek/reopen を不要にする。mounted context の非 media texture と未使用 pool/cache は解放するが、
  detached session は既存 keepalive policy どおり active viewer cache も保持する。decode 停止・低レート化は audio clock
  追従と EOF semantics を別 state にするため本変更には含めず、必要なら §1.9 の resource policy として扱う。
- **このコストは承知のうえで受け入れる (ユーザー裁定 2026-07-31)**。動画 decode が負担になる PC は
  想定ターゲットではない。**処理の流れを変えず、画面に出さないだけ**にするのが方針で、理由は資源より
  安定性にある。decode を止めれば復帰時に reopen/seek が要り、途切れない再生という目的そのものを失う。
  presenter / swap chain を解放して復帰時に作り直す案も、**viewport の再生成は BA-5 (early return や
  discard pass で egui が保持中の窓を破棄する系統) の火元**であり、2026-07-31 時点で 5 回実害を出している。
  したがって「不可視中も生かしたままにする」ことが、この領域では最も安全な選択になる。
  後から資源最適化を検討する場合は、この判断を覆す根拠 (実測された実害) を先に示すこと。
- **トレイ復帰フレームの close 経路**: `sync_after_restore(ctx)` は retained viewport へ `Visible(true)`、
  visual media presenter へ `SetWindowVisible(true)` を送り、hidden 中に hold した最新 frame を一度 present してから
  既存の focus grace / `restore_fullscreen_focus_from_main()` で surface の focus / raise だけを再要求する。Play / seek /
  recreate は送らないため、running / paused / EOF の transport state はそのままである。
  復帰時の `check_external_folder_changes()` が items を再構築する場合は、
  `start_loading_items()` の main-context change 境界が既存の
  `viewer_session_is_detached_or_switching()` から detached media context への promotion を決定する。
  main-focus consumer も `current_viewer_session_is_detached_or_switching()` を使うため、host 待ち / placement
  switch 中の session と typed request を閉じない。これらは前 2 件の lifecycle 述語統一をそのまま維持する。
  `poll_video()` の close は明示 close event または
  native output の genuine terminal close に限り、tray restore 自体は terminal producer にならない。
  `cleanup_visible_false` の `host=hwnd=0` は、ログ出力前に runtime を除去した後の値であり、host-loss 判定には
  使用しない。
- **NativeWindowHost / NativeRenderCore** (= `VideoPlayer::open` 時に 1 組生成、`VideoPlayer` Drop で停止):
  `native-video-window-pump` 上の host が presenter/HUD HWND と USER32 lifecycle、
  `native-video-render` 上の core が D3D11 swap chain + DComp/GPU resource を所有する。
  Drop は cancel を共有し、detached join helper が pump を先に join してから render を join するため、
  render が driver call で停止しても HWND owner/UI は join を待たない。
- **D3d11Frame の所有権**: native-video-render thread が channel から受信して自身の Drop
  まで保持。次フレーム到着で旧 frame の Drop が NT HANDLE を `CloseHandle` する
  (= 描画中の HANDLE が close される race を防ぐ)
- **z-order 復旧**: PrintScreen / Snipping Tool などで foreground が一時的に外部へ
  移った後、egui 側の黒 backdrop が presenter より前に残る場合がある。UI thread から
  `SetWindowPos` / `SetForegroundWindow` を直接呼ばず、App が外部 foreground を観測
  した後に mIV foreground へ戻ったエッジで `RaisePresenterToFront` command を
  rate-limit 送信し、pump 所有スレッド側で `HWND_TOP` と foreground / active /
  focus を再アサートする。また startup 競合などで foreground が同一プロセス内の
  fullscreen 黒 backdrop / main HWND に残った場合も、presenter / HUD 以外が foreground
  なら同じ rate-limit 経路で presenter 所有スレッドへ復旧を依頼する。
- **main HWND cloak**: native video fullscreen の entry と video-to-video swap では、
  presenter HWND が valid になるまで main HWND に `DWMWA_CLOAK` を設定する。これは
  `IsWindowVisible` を変えないため App::update は継続し、DWM 合成結果からだけ main を
  外す。presenter HWND が valid になった時点、fullscreen exit、app exit では必ず
  uncloak し、foreground reclaim が cloaked main HWND を対象にしないようにする。
- **タスクバー hover preview**: taskbar entry は main HWND 側に残る一方、動画フレームは
  owned popup の native presenter HWND に描かれる。そのため Windows の標準 DWM capture では
  main/fullscreen backdrop の黒だけが thumbnail 化されうる。`src/dwm_iconic_thumbnail.rs` が
  動画 fullscreen 中だけ main HWND に `DWMWA_FORCE_ICONIC_REPRESENTATION` /
  `DWMWA_HAS_ICONIC_BITMAP` を設定し、`WM_DWMSENDICONICTHUMBNAIL` /
  `WM_DWMSENDICONICLIVEPREVIEWBITMAP` に cached bitmap で応答する。bitmap は
  `video::screenshot::capture_frame` を worker thread で実行して最大 960px の
  1-slot RGBA cache として保持する。初回は先読みし、その後は DWM から preview 要求が来て
  cache の 1 秒 bucket が古いときだけ更新する。DWM が bitmap を保持して次要求を省略する
  ケースに備え、直近で preview 要求を受けた後の短い grace 中は App update 側でも stale
  bucket を検出して worker を起こす。WndProc 内では decode / seek をせず、cache から
  要求サイズの HBITMAP を作るだけにする。live preview は 4K 環境での HBITMAP 作成コストを
  抑えるため 1920x1080 以内に収める。

### フルスクリーン終了時の foreground 奪還

native presenter の HWND は WS_POPUP として独立に存在し、`owner_hwnd = main_hwnd` で
作成される。Alt+Tab で他アプリが「main」と「popup」の z-order の間に割り込むと、
popup destroy 後に Windows が owner ではなく z-order 順で次の他アプリを foreground に
昇格させ、サムネイル一覧が他アプリの後ろに隠れることがある。

これを補正するため、`close_fullscreen` 時点で奪還候補を凍結し
([src/app.rs](../src/app.rs) `pending_main_foreground_reclaim*` フィールド群)、
presenter HWND の destroy を確認した時点で `SetForegroundWindow(main_hwnd)` を
`AttachThreadInput` 併用で呼び戻す ([src/app/native_video.rs](../src/app/native_video.rs)
`process_pending_main_foreground_reclaim`)。native video entry/swap で main HWND を
cloaked にしていた場合は、`close_fullscreen` 内で先に uncloak してから reclaim 候補を
保存する。

§1.853 C5 の閉じ戻りも、この native reclaim を引き続き使う。一般の採用時 ROOT Focus は専用 still viewport
だけを対象とし、native presenter／HUD には追加しない。close 関数の型付き結果
`FullscreenCloseRequestOutcome::DeferredTerminalClose` は、その場ではまだ閉じていないことを表す。
遅延 `TerminalClose` の teardown は既存の `TerminalSessionClose` effect が所有し、入口は一般の Focus を重ねない。
画像リングは型付き結果を使い、動画リングのページ一覧 close は既存の native reclaim に任せる。
C5 待ちの main focus guard の keep 条件だけを拡張し、grace・embedded・root-key と native input owner の
close／restore の非対称な条件は維持する。[設計 §6.19 と実装記録](ui-sync-853-plan.md#6194-実装の記録)。

ガード条件:
- 動画フルスクリーンを通った時のみ (`native_video_fullscreen_active_for_main_backdrop()`)
- close_fullscreen 時点で mIV プロセスが foreground を持っていた場合のみ
  ([src/video/native_window.rs](../src/video/native_window.rs)
  `foreground_belongs_to_current_process_strict`、null/pid=0 の不確定ケースは false)
- 保存した presenter HWND の `IsWindow == false` (= destroy 完了) を待ってから claim
- 絶対 deadline (`now + 200ms`) を超えても presenter が destroy されていなければ
  諦めて clear (= destroy 待ちが長引いた間にユーザーが他アプリへ切替えた場合に
  奪い返さない実用上抑制)
- `open_fullscreen` で別 idx を直接 open する継続ナビ経路では reclaim 不要なのでクリア

### `VideoPlayer::open(..., native_output_config=None)` のセマンティクス

`VideoPlayer::open` の `native_output_config: Option<NativeVideoOutputConfig>` 引数で
`None` を渡すのは「呼び出し元が後から `attach_native_output` で output を移植する」
ことを示す**正常なシグナル**で、エラー扱いしない。

- **動画→動画 fast-swap 経路** (`try_start_native_video_fast_swap` /
  `try_start_video_tile_fast_swap` in [src/app/native_video.rs](../src/app/native_video.rs)):
  通常の動画フルスクリーンナビゲーションと動画タイルモード中のホイールナビゲーションで、
  旧 player から `take_native_output()` で取り外した output を新 player に
  `attach_native_output` で移植する。新 player 側の `VideoPlayer::open` には
  `native_output_config=None` を渡す (= 自前で spawn しない)。通常ナビゲーションは
  最初の native frame 表示まで `native_video_fast_swap_pending` で連続入力を抑制し、
  タイルモードは従来どおり `video_tile_swap_pending` で `VideoInfo` 到着後にタイル state を
  再構築する。
- **通常経路** (`start_fs_load` in [src/app.rs](../src/app.rs)):
  `native_video_presenter_config(self.main_hwnd, ...)` で config を取得して
  `Some(config)` を渡す。万一 `None` が返った (= モニター情報取得失敗) ときは、
  呼び出し元が `player.fail_native_init(message)` を呼んで error を立てて
  worker を停止する。
- **責務分担**: 「config が取れなかった = 同期 init エラー」の判断は呼び出し元が
  行う (= 呼び出し元だけが「自分が config を期待していたか」を知っている)。
  presenter thread 内の遅延 init エラーは別系統 (`consume_native_init_error`)
  で `tick()` 中に取り込む。

## 表示配置モード

viewer session の表示先は `ViewerPresentation::{MainWindow, Fullscreen, DetachedWindow}`
で扱う。`Settings.video_in_window_mode` は従来互換の「同一ウィンドウ内表示」設定、
`Settings.detached_viewer_enabled` は F12 で切り替える「別ウィンドウモード」設定。
detached が有効なときは画像・動画とも `DetachedWindow` を優先し、閉じた session は
Enter / ダブルクリック等で次に開くまで再表示しない。
`Settings.detached_viewer_open_images_in_window` が ON のときも、動画 / 音声の新規 open は
`DetachedWindow` を既定にする。メディアは静止画 always-new のように複数 window を増やさない。
通常用途でメイン一覧に結び付いた閉じかけでないメディア窓は、同じ一覧から次の動画・音声を開くときに
host と配置・F11 の状態を維持し、前のメディアを退役して一覧用の通常 open を行う (§1.1407 段 1)。
画像を開くときは従来どおり再生を続ける窓へ退避し、その後に最初に開くメディアは窓を作り直す。外部表示用途の窓、スタック展開や一覧の読み直し、
別フォルダへの移動後に独立した context となった窓は従来の窓の作り直し経路を通る。
独立した context からメイン一覧への host の移譲は [段 2](media-window-reuse-1407-plan.md#6-段-2-今回は入れない) の対象。
動画 / 音声表示中の F12 は現在のメディアだけの一時的な migration で、この永続既定は変更しない。

| | Fullscreen | MainWindow | DetachedWindow |
| --- | --- | --- | --- |
| 動画 presenter HWND | ボーダレス `WS_POPUP`、モニタ全面 | `WS_CHILD`、main HWND のクライアント矩形に重ねる | `WS_CHILD`、egui detached viewer host のクライアント矩形に重ねる |
| 静止画 viewer | 専用の egui fullscreen viewport | main ウィンドウの egui ctx に直接描画 (embedded) | 装飾付き egui viewport |
| main HWND | presenter 起動まで cloak | cloak しない | cloak しない |
| F11 | MainWindow と切替 | Fullscreen と切替 | 無効 |

### `native_video_in_window_active` — 実モードフラグ

`Settings.video_in_window_mode` は「ユーザー設定」、`App.native_video_in_window_active`
は「いま実際に画面に出ているモード」を表す。両者は普段一致するが、動画のライブ
切り替え中 (下記) だけ一時的にずれる。毎フレームの分岐 (動画 presenter /
静止画 embedded / cloak / VST owner) は **実モードフラグ**を見る。

`open_fullscreen` は入場時に `prepare_viewer_presentation_open` を通し、
現時点の有効な `ViewerPresentation` から `native_video_in_window_active` を確定する。
`ViewerPresentation::MainWindow` のときだけ true、それ以外は false。detached 動画は
`NativeVideoPlacement::DetachedViewerChild` として別ウィンドウ host の child HWND に出るが、
main-window in-window active ではない。

detached メディアを再生したままメイン一覧でフォルダ / お気に入りなどの context を切り替える場合、
メディアは viewer context registry の独立 context へ promote して再生を維持する。window binding は
同じ context を指し続け、切り離し後は
メイン一覧の選択変更に追従せず、メディア窓内の前後移動は切り離し時に保持していた同一一覧内だけを
対象にする。`Ctrl+↑↓` / `Ctrl+PageUp/PageDown` のフォルダ横断は、静止画のピン /
always-new 窓と同じく no-op として扱う。

### 動画のライブ切り替え (デコーダ保持 placement switch)

動画再生中にモードを切り替えるとき、`source` (デコーダ / 音声 / clock) を生かした
まま **`NativeWindowHost` + `NativeRenderCore` だけを作り直す**。close+reopen 方式 (Plan A)
で起きていた音声途切れ・別フレーム混入を回避するため。

- `toggle_video_window_mode` ([src/app/native_video.rs](../src/app/native_video.rs))
  は Fullscreen と MainWindow の間だけを切り替える。detached 中の F11 は no-op。
- F12 の detached mode 切替や main 側同期による host migration は、
  `switch_native_video_viewer_presentation` が `request_id` 付きの
  `NativeVideoOutputCommand::SwitchPlacement` を render orchestration へ送る。
- transition request は detached host を `None / KeepLive / RetireOutgoing` として所有する。
  成功時に egui host を退役できるのは DetachedWindow から MainWindow / Fullscreen へ離れる
  遷移だけで、同じ DetachedWindow に留まる presenter 再構築 / host resync は live host を閉じない。
- `detached_viewer_open_images_in_window` ON 中の動画 / 音声 F12 は、現在のメディアだけを
  MainWindow / Fullscreen と DetachedWindow の間で一時移動する。次に動画 / 音声を明示 open した場合は、
  永続設定に従って再び DetachedWindow へ戻る。
- DetachedWindow へ移行する場合、まず egui detached viewport を作成し、その HWND を
  `find_visible_thread_window_matching_rect` で捕捉する。host が未取得なら open / placement
  switch は `NativeVideoOpenPending` / `pending_detached_video_host_switch` で保留し、
  動画用 top-level HWND へはフォールバックしない。
- pump が hidden な新 window を生成し、render (`run_native_video_output` in
  [src/video/mod.rs](../src/video/mod.rs)) が新 core へ状態 (再生位置 / overlay / VST /
  checked / SAR) と `FramePresentationState` が所有する現 frame を prime する。
  `present_retire` / `source.queue` は prime fallback に使わない。prime 失敗時は typed state を
  旧 core 側に保持したまま staging を破棄する。`TargetReady` は candidate を publish せず、App の
  commit 後に pump が新 HWND を publish して `PlacementCommitted` を返す。App は同じ commit effect
  batch で detached host の `Visible` / `Focus` command を先に発行し、続けて `RetirePlacement` を
  発行する。pump は `TargetRetire` で旧 HWND/core を破棄して `PlacementRetired` を返す。
  outgoing retire は incoming host の OS visibility level poll を待たない。candidate の publish / prime
  完了が presenter ownership の cutover であり、host visibility は別 owner の事実である。
  attach/state restore/prime の失敗は staging だけを破棄して旧 host/core を維持し、
  `PlacementSwitchFailed` を返す。
- App は `request_id` で遅延 / 連打イベントを弾く。`native_video_in_window_active`
  と `viewer_presentation` は切り替え進行中は据え置き、`PlacementSwitched` の
  `request_id` が pending と一致 (または presenter が pending target へ収束) した
  ときだけ `apply_video_presentation_switched` で更新する (= 旧 child HWND を
  fullscreen / VST owner と誤認しない。stale/mismatch な成功通知で新状態を巻き戻さない)。
  DetachedWindow commit は current viewer context の window binding を先に公開し、その後に
  `active_detached_session` を開始する。session が名指す unbound window は正当な中間状態ではない。
- 切り替え進行中 (`native_video_mode_switch` Some) は `ensure_native_video_front` /
  VST owner 同期 / VST availability を全停止する。
- **close の世代タグ化 (旧 HWND teardown 由来の stale close 対策)**: window を
  rebuild するたびに render orchestration が単調増加の `cur_generation` を採番し
  (初回 1、rebuild ごとに `saturating_add(1)`)、その値を新 window の
  `WindowState.generation` に焼き込む。`WM_CLOSE` は
  `NativeVideoWindowEvent::CloseRequested { generation }` を、overlay × / presenter
  発火の close は `NativeVideoOutputEvent::CloseFullscreen { generation }` を、
  `PlacementSwitched` は切替後 window の generation を stamp する。App 側は player
  ごと (`NativeVideoOutput.committed_generation`、fast-swap の take/attach で presenter
  と一緒に移動) に committed 世代を保持し、`PlacementSwitched` で単調非減少に進める。
  `generation < committed` の close は「作り直された旧 window 由来」として棄却する
  (`accept_native_video_close*` がログ `[native-video] accept/reject close ...` を残す)。
  これは旧実装の 500ms 時間窓 (時間ベースで racy) を因果 (世代) ベースに置換したもの。
  detached window の resize は同一 placement で window を rebuild しないため世代は
  据え置きで、resize 中の正当な × close を誤って握り潰さない。
- source swap (デコーダ待ちで `native_video_source_swap_pending` に native_output を
  退避する経路) の drain でも、committed は退避中 native_output から読み、in-flight な
  `PlacementSwitched` は共通 helper `apply_native_video_placement_switch_state` で
  presentation を反映する (通常経路と分岐させない)。

#### detached host の再親付け (host capture race 対策)

detached の egui viewport の OS window (host HWND) は main⇔detached 切替をまたぐと
**作り直される**ことがある。presenter child (`DetachedViewerChild`, `WS_CHILD`) を旧 host の
子のまま放置すると、旧 host 破棄で child が道連れ WM_DESTROY → per-window WM_QUIT となり旧
presenter loop ごと死んで動画再生が終了していた (2026-07-01 実機バグ)。**常に現在の detached host へ
child を追従させる**ことで防ぐ:

- `show_viewport_*` 前後の生成差分 registry が host HWND の変化を lifecycle event として扱い、
  `detached_viewer_host_generation` を +1 する。HWND の欠落・再登録は OS host の状態であり、
  メディア session の意味状態ではないため、passive 動画の `ParkedLive` は
  `Opening` / `Parked` へ降格させない。新 HWND には保存 placement も再適用する。
- `try_resync_detached_video_host` は presenter child の生存だけで正常判定しない。
  `GetParent(child)` と現在の window-id registry host を毎フレーム比較し、child が破棄された場合と、
  child は生存しているが旧 host の子として残った場合の両方で、owner を新 host にした
  `SwitchPlacement` (`sync_detached_video_child_presenter_rect`) を発行する。passive
  `ParkedLive` は owner bundle を mount した poll 中に判定するため、別の active context の
  host へ誤接続しない。保存 placement の適用前なら要求を保持して次フレームへ回す。
- 即発行できない mode switch 中や host 未確定時は `pending_detached_video_host_resync` を保持し、
  `poll_detached_video_host_resync` が再試行する。適用可否は「detached で再生中 **または**
  detached へ切替中」で判定し (`detached_video_presentation_active_or_targeted`)、
  initial main→detached の switch 進行中の host 変更も取りこぼさない。
- **typed lifecycle**: 全 placement で個別 HWND の `WM_DESTROY` は `Destroyed(epoch)` を
  pump reducer へ通知するだけで thread termination を兼ねない。`post_quit_on_destroy` は廃止し、
  explicit `Shutdown` / `Close` が全 pump-owned HWND の destroy を完了した後だけ pump 自身へ
  最終 `WM_QUIT` を post する。detached host teardown が再親付けより先に child を壊しても、
  stale epoch は reducer が棄却し、render ack/join を待たず HWND close を完了できる。
- 再親付け rebuild が失敗した (`PlacementSwitchFailed`) ときは
  `revert_failed_video_presentation_switch` が `pending_detached_video_host_resync` を再セット
  して retry する (WM_QUIT で回収されなくなった分の保険)。

### 静止画の embedded 描画

in-window モードのとき、静止画 (Image / ZipImage / PdfPage) は
**専用 viewport を作らず main ウィンドウの egui ctx に直接** CentralPanel を描く。

- 判定: `App::fullscreen_embedded_still_active()`
  ([src/ui_fullscreen.rs](../src/ui_fullscreen.rs)) = `native_video_in_window_active`
  かつ `fullscreen_idx` が静止画系アイテム。
- `render_fullscreen_viewport` は描画本体を `render_fs_body(ctx, embedded)`
  クロージャにまとめ、embedded のときは main ctx に直接、それ以外は従来どおり
  `show_viewport_immediate` で専用 viewport に描く。viewport 専用処理
  (Visible/Focus 送信・main ウィンドウの close_requested・別キューの IME 更新・
  `fs_viewport_shown`) は `!embedded` でガードする。
- `App::update` は embedded 静止画フルスクリーン描画中、グリッド UI
  (メニューバー / ツールバー / グリッド) を描かず early-return する
  (= main ctx に CentralPanel が二重に積まれるのを防ぐ。native 動画 backdrop
  ブロックと同じ構造)。
- 動画は本経路を通らない (= native presenter で描画)。静止画専用。

### 静止画モードの同期トグル

静止画は egui の描画先を切り替えるだけで非同期の presenter 再構築が要らないため、
`toggle_still_window_mode` ([src/app/native_video.rs](../src/app/native_video.rs))
が `video_in_window_mode` と `native_video_in_window_active` を**同期フリップ**し、
次フレームの `render_fullscreen_viewport` が新モードで描画し直す。embedded → 専用
viewport へ切り替わる間に新 viewport がフォーカスを取るまで数フレーム main に
フォーカスが残るため、フォーカス起因の自動クローズを抑止する grace を張り直す。

トグル UI: 動画は native HUD のトグルボタン (× の左)、静止画は egui ホバーバーの
⊞ ボタン (× の左)。

### 動画→音声モード (音楽ビュー)

音楽ビューの左は「ジャンプ / 文字起こし」の2タブ。Appがnative動画と同じsnapshotを作り、
共通一覧rendererへ渡す。tab/follow/scrollはviewer contextとsourceに属する現在のmusic panel sessionが持ち、
閉鎖・動画とのmode遷移で破棄する。右情報にも同snapshotの状態1行を出す。
文字起こしの保存時刻は再生側と同じメディア時刻。抽出のInputに属する `MediaTimeline` が原点を処理し、
表示の強調と行からのseekは保存時刻を直接使う。UIでの再probe・原点待ち・表示側の加減算は不要。
TS/PSはO_eff基準、正の開始時刻を持つMKVも再生側と同じ原点0を使い、音声の先頭遅延を保持する。
既存seekの `[0, duration_secs - 0.1]` 制限を共用し、文字起こし専用のclampや迂回は設けない
（[ASR計画 §8.3](local-asr-transcript-plan.md#83-時刻の精度)）。

音声ファイル (`GridItem::Audio`) の再生と、動画再生中に映像をカットして音声だけ聴く
「動画→音声モード」は、どちらも同じ再生エンジンを使い、映像面を egui の音楽ビュー overlay
(波形 / スペクトラム / 各種パネル) に差し替える。ユーザー視点の画面構成は
[spec.md](spec.md) § 4.3、解析ワーカーは [async-architecture.md](async-architecture.md) を参照。

egui の音楽ビューの背景クリックは、音声ファイルと動画→音声モードで同じ枝 (`plan_fs_canvas_click` の
`fs_music_view_active`) が `ToggleVideo` に変える。`is_video` では分けない。上下のバー・左右パネル・モーダル・
開いているポップアップは、それぞれの下に置いた受け皿の widget が egui の当たり判定で押下を受け取るので、
背景へは届かない。ポップアップは押した時点で閉じるので、離した時点の開閉状態を見て判定してはならない。
波形の widget の中でシーク先が無い所 (時刻の列・行の間・最終行の下) も、同じ関数で切り替える。
設計は [music-click-1211-plan.md](music-click-1211-plan.md)。

`VideoToggleAudioMode` の意味は `App::toggle_video_audio_mode` が単独で所有する。native key、
native HUD event、egui 動画入力、egui 音楽ビューの各入口はこの helper へ合流し、現在状態から
「音声 VST 表示を畳む → 音声モードから動画へ戻す → 通常動画から音声モードへ入る」の優先順で
既存遷移を選ぶ。音声 VST 表示中は `fs_music_view_active` が意図的に false になるため、この表示
述語を enter/exit の排他には使わず、`video_audio_vst_active_for` を最初に判定する。egui の press
経路は `consume_action_no_repeat` を使い、native の `!key.repeat` と同じく長押し再トグルを起こさない。

`VideoAdjustSlot1..10` も native key と egui 動画入力の両方から同じ
`dispatch_video_adjust_slot_key` へ合流する。action と slot index の対応は
`keymap::VIDEO_ADJUST_SLOT_ACTIONS` の順序付き配列だけが所有し、両経路が同じ一覧を参照する。
読込可否は音声モードそのものではなく `!video_audio_mode_hides_native_presenter_for(fs_idx)`
(映像が見えていること) で判定するため、通常の音声モードでは無効、VST GUI が presenter を
un-hide している間は有効になる。egui 側も外側の音楽ビュー gate に依存せず、この可視性述語と
context menu / keyboard focus / modal / normalize scan の所有権 guard を consume 前に評価する。

**presenter を drop せず hide する (consume-and-hold)**。動画→音声モードへ入るとき native
D3D11 presenter を破棄せず、`NativeVideoOutputCommand::SetWindowVisible{visible:false}` で
`SW_HIDE` して生かしたままにする。Fullscreen では、先に同じ世代の music viewport を描画し、
初回の既存 `Visible(true)` + `Focus` command を一度だけ発行して、viewport が exact
`focused=Some(true)` を返した後に presenter の hide を要求する。MainWindow / DetachedWindow
では表示中の egui surface が既に入力 owner なので直ちに hide を要求する。理由:

- **再生中は映像を止めない**。demux / decode は通常どおり回り、hidden presenter は届いたフレームを
  consume して `last_displayed_pts_bits` / `displayed_frame_seq` / FirstFrameReady などの
  bookkeeping を更新する。停止中は通常表示と同じ pacing で着地の絵を保持する。
  ただし FirstFrameReady は hidden 音声モードの**再生開始条件ではない**。
  `EngineActor` は既存 `MediaVisualMode` から `ReadinessRequirements` を導出し、通常の Video 表示
  (`has_audio=true, has_video=true`) では従来どおり FirstFrameReady + BufferReady、Music 表示では
  timed video の有無にかかわらず BufferReady + audio anchor を要求する。これにより音声ファイル単体
  (`has_video=false`) と動画の hidden 音声モード (`has_video=true`) は同じ readiness を通る。
  音声モード維持 source-swap は新 player が decoder event を取り込む前に Music を設定し、
  ♪ / Z で動画へ戻るときは show / placement 復帰前に Video へ戻す。新しい runtime bool や
  timeout は持たず、通常動画の遷移条件は変えない。
- **音切れを作らない**。presenter を drop して作り直すと音声パイプラインも一度畳む必要があり
  数百 ms の無音が入る。hide/show だけならオーディオリングは無停止。
- **focus / exit race を避ける**。可視 presenter HWND と入力 owner を同じ判定にせず、
  `AwaitingPresentation → AwaitingFocus → HideRequested → SettledHidden` の typed runtime で
  handoff を所有する。`Some(false)` / `None` は Focus command の負 acknowledgement ではない。
  presenter pump が実際の hidden を publish する前に exit された場合は hide commit を待ってから
  show し、hide 自体をまだ要求していない場合は同期的に video mode へ戻る。

hide 中の最新映像は native output context の `FramePresentationState::Hidden` が 1 枚だけ
所有する。新フレームを選択すると旧 `Hidden` を producer-side recovery へ返し、show 時は同じ
frame を最新 grade で present して `Visible` へ移してから HWND を表示する。grade 変更は hidden
中に再提示しない。

hide 中は HUD overlay HWND も明示 hide し、overlay tick / cursor polling / HUD raise burst を
抑止する。音声モードの owner 同期と `ensure_native_video_front` は
`video_audio_mode == Some(idx)` を「presenter 非アクティブ扱い」の gate にする。一方 main-focus
close guard は HWND の可視性から入力 owner を推定しない。Fullscreen handoff が exact
context / item / source epoch / presenter HWND / committed generation floor を所有し、まだ
`AwaitingPresentation` / `AwaitingFocus` の間だけ close を抑止する。`Some(true)` を受けた
`HideRequested` は入力 handoff 完了後の可視性 commit 待ちなので guard へ含めない。owner 失効、外部
foreground、fullscreen root で消費されていない明示 main 入力も handoff を終端する。runtime は
viewer bundle と一緒に mount / park / restore / retire され、LiveMedia park で新しい
`ViewerContextId` へ fork されるときだけ exact presenter owner も同じ transaction で移送する。通常の
外部 focus loss と MainWindow / DetachedWindow の close 規則は維持する。

**ファイル移動は音声モードを維持する**。音声モード中に前後ファイルへ移動すると、hidden
presenter の source だけを差し替える keep-audio-mode の source-swap を使い、遷移先が映像を持つ
動画でも映像を出さずに音声モードのまま連続再生する。**VST は引き継ぐ**。動画→音声モードでも
VST チェーンは `dsp_bridge` 共有で維持され、音声モード中に VST GUI を出すときだけ hidden
presenter を一時的に un-hide して VST ホスト化する (音効果自体は元から通っている)。

この source-swap では pump-owned の `WindowHostState` と、その output-lifetime projection
`NativePresenterVisibility` は交換しない。新 source の `video_rx` も最初の source と同じ hidden
drain policy を直ちに使うため、seek 直後を含め `video_tx` の back-pressure で demux EOF を塞がない。
swap 完了後の音声モード再確立は新 source / HWND の runtime owner を作り直す。既に Hidden なら
`SettledHidden`、Fullscreen で visible なら同じ viewport focus handoff、MainWindow / DetachedWindow
なら直ちに hide 要求へ進む。音声モード終了時だけ typed show transition が projection を visible
に戻す。

実装の詳細な段階計画 (10 ステップ)・Codex 設計レビュー履歴は
[music-integration-plan.md](music-integration-plan.md) § 5.7 を参照。

## 設定との関係

整理後、削除する設定項目:
- `Settings.video_rtx_vsr` (= VSR ON/OFF トグル、撤回により不要)

維持する設定項目:
- `Settings.video_volume` (音量。既定 1.0 = 0dB、手動 boost 上限は +18dB 相当の線形ゲイン)
- `Settings.video_loop_mode` (ループ再生モード: Off / Full / Chapter / Bookmark)。
  旧 `Settings.video_loop: bool` は移行用に残存し、`Settings::load()` 内の
  `migrate_legacy_video_loop` で `video_loop=true && video_loop_mode==Off` を Full へ昇格。
  以降は `video_loop_mode` を source of truth として `Settings::save()` 内 clone で
  旧 bool を `mode != Off` から導出して書き戻す。
- `Settings.video_resume_position` (シーク位置の永続化、ファイル単位)
- `Settings.video_hw_decode` (HW デコードを試みるかのフラグ、トラブルシュート用)
- `Settings.video_deinterlace` (Off / Auto / On。CPU 経路で FFmpeg `bwdif=mode=send_frame` を適用。Auto は frame interlaced flag と stream field_order を参照)
- `Settings.video_in_window_mode` (フルスクリーン / in-window モードの切り替え。
  既定 false = フルスクリーン。動画・静止画で共有する単一フラグ。詳細は
  「ウィンドウ内表示モード (in-window モード)」節)

### ループ再生 4 段階モードの実装メモ

`L` キー / HUD ループボタンで `Off → Full → Chapter → Bookmark → Off` を循環。
チャプター / ブックマークが空の段階は `cycle_loop_mode` (`settings.rs`) で自動スキップ。
動画移動でモードを保持し、当該データが無い動画では `effective_loop_mode` (`settings.rs`) が
Chapter/Bookmark を Full に降格する (= 再生挙動だけ Full と等価、HUD 表示はユーザー設定モード
を維持するため、`set_loop_enabled(bool)` と `set_native_loop_mode(VideoLoopMode)` を
分離して送る)。

ループ復帰 seek 先は `VideoPlayer::loop_target_bits: AtomicU64` (秒、`f64::to_bits`) に持つ。
`EngineActor::OpenOptions.loop_enabled` は触らず、EOF 経路は `VideoPlayer::tick` 側で
`loop_target_secs()` → `clamp_loop_seek_target` → `clock.request_seek` の順で呼ぶ。
入力サニタイズ (NaN/inf/負値) は setter で済ませ、duration クランプは EOF 直前に既存の
`clamp_loop_seek_target` を経由する。

CH/BM ループは「次境界の手前で現区間の開始へ seek」を `tick_native_video_loop_boundary`
(`app/native_video.rs`) が `poll_video` Phase 3 (= native_events 反映後) で行う。判定は
**`prev_pos` 側の区間で計算する** 純関数 `decide_boundary_action` (`settings.rs`) に委譲し、
serial 変化や巻き戻り時は baseline 更新のみで誤爆 seek を防ぐ (= シークバー / J/K /
タイル seek 直後に勝手にループ開始点へ戻されない)。境界 Vec は
`boundary_starts_from_chapters` (`video/decoder.rs`) /
`boundary_starts_from_bookmarks` (`video_bookmarks.rs`) で finite + nonneg + sort + dedup
正規化済み `&[f64]` を作り、`start_at` / `first_boundary_after` (`settings.rs`) は
この正規化前提で動く。

§1.1389: 次の区間の絵を出さないため、native presenter の通常のフレーム選択では
「指定時刻以上の PTS を queue に残す」という共通の決まりを使う (K1)。CH/BM の指定時刻は
次の区間の開始時刻 − 1 ms (`DISPLAY_LEAD_TOLERANCE_SECS`、チャプター時刻の丸めを吸収)。
`AvClock` は既存の動画 EOS の Mutex (`video_epoch`) で EOS と表示制限時刻を管理する。境界 tick は
`schedule_from` とその次の境界から求めた時刻を最後に一度だけ、tick 開始時の serial が現世代に
一致する場合に更新する。停止中も着地済みなら `cur` から同じ制限時刻を求め、
次の tick を挟まずに再開しても効くようにする (baseline 更新のみ、予約・戻り seek は無し)。
停止中の seek override 有効時・Off/Full・データ無し・次境界無し・連続再生・音声側の境界 tick
では無しにする。coalesce 中は効き続け、実際の seek で serial を進める際に同じ lock 内で上限を
無しにする。選択側は `frame_selection_snapshot` で seek 中の印・serial・上限を同じ lock 内で
写し取る。override の解除は同世代の true → false なので、音声 callback の atomic 操作は従来どおり。
初回フレーム待ちと seek 中の強制提示、
hidden 中の選択には適用しない。止めているフレームも decoder が先へ進んだ証拠なので、音声なし
動画の時計補正の `decoder_ahead` 判定では従来どおり queue の残りを数える。
境界判定の 20 ms、次の tick の予約、seek、音声は従来の処理を使う。UI が長く止まれば最後の絵を
保持したまま音が進む。Remote headless・一覧プレビュー・非 native の egui 経路は対象外。
区間の先頭へ戻る間は、最後の絵を保持したまま音も止まる。戻りは通常の seek と同じで、手前の
キーフレームから戻り先までを復号して捨てるため、その間隔が長い動画ほど止まる時間が延びる。

`poll_video` (`app.rs`) は 4 段階構成: Phase 0 で `ensure_fullscreen_video_marker_cache`
(= 毎 tick の DB クエリを避ける)、Phase 1 で `iter_mut` 中に `set_loop_enabled` / `set_native_loop_mode`
を effective + display_mode 分離で push + `active_video_indices` 収集 + `native_events` drain、
Phase 2 で `handle_native_video_output_event` (= 入力イベント反映)、その event batch 後に標準 raw
XButton の context-owned hold を tickし、Phase 3 で `tick_native_video_loop_boundary` (= 境界 tick)。
UP terminal がrepeatより先に確定し、repeatは既存 `next_repaint` deadlineへ合流する。順序は P2/P3を
入れ替えると serial guardが直近 seekを検出できないため固定。

### ループの位置と波形の移動回数 (§1.1290 / §1.1295)

`loop_position_secs()` は、今の serial と一致し中断されていない `last_issued` の目標と時計の
大きい方を返す。区間や requested は保存しない。動画・音楽の apply と境界 tick に使い、
A-B の間は、停止中の baseline も含めて実位置だけを使う。

`marker_selection_position_secs()` は保留中の目標、DSP の保持位置、ループ位置の順で選ぶ。
一覧の印と波形の中央寄せに使う。native は `user_seek_coalesce` の Arc だけを共有し、保留目標か
同じループ位置の規則を使う。DSP は渡さず、印だけで再生中の毎コマの描き直しを起こさない。

`PlaybackMoves` は通常の移動とループ戻りを別々に数える。保留を実際に捨てた時も通常の移動を
1 回数える。波形は source ごとの seen と比較して描画時の選択位置へ 1 回寄せ、波形の直接操作は
回数を消費する。通常の移動は metadata を待ち、長さは player・probe・解析の順に使う。行秒数変更の
一度だけの中央寄せは従来の描画条件を保つ。開いた時も一度だけ寄せ、音声トラックの変更では寄せない。

- v6.6.0 と同じ動き: 着地が次の区間まで行き過ぎた時は次の区間になる (とても短い区間だけ)。
- v6.6.0 と同じ動き: ブックマークの位置ちょうどで止めたまま音声トラックなどを変えると、1 つ前の区間になり得る。
- v6.6.0 と同じ動き: コマ送りで境目を越え、その絵が出る前に再生を再開すると、1 つ前の区間の先頭へ戻り得る。

### A-B リピート (§1.1143)

ブックマークを作らずに、A と B の位置を決めてその区間をくり返す。動画 (native presenter) と
音楽ビュー (音声ファイル・動画→音声モード) の両方。**保存しない** (その再生の間だけ)。
設計レビュー 1 回目 (Astra、2026-12-18) の P1 4 件・P2 4 件・P3 2 件と、2 回目の P1 2 件・P2 2 件を反映済み。

#### 操作

- `KeyAction::VideoAbRepeat` (ini 名 `VideoAbRepeat`、context は `FsVideo`、trigger は Press、
  既定 <kbd>Shift</kbd>+<kbd>L</kbd>、repeat は受けない)。1 回目で A、2 回目で B を決めて区間の
  くり返しを始め、3 回目で解除する。egui 動画・音楽は `consume_action_no_repeat`、native は L と同じ
  `!key.repeat` の dispatch から共通の `execute_video_key_action` に入れる。
- 操作バーに「A-B」ボタンを置く (動画 HUD はループボタンの右、音楽 HUD も同じ並び)。左クリックは
  キーと同じ 1 段送り。右クリックは使わない (音楽 HUD では背後のフルスクリーン右クリックにも
  届くため、既存の方針どおり)。幅が足りないときの落とす順は **Continuous の次・Loop の前**
  (`Limiter, Db, Speed, Norm, Continuous, AbRepeat, Loop, ...`)。§1.1140 の「…」メニューを入れるときは、
  同じ A-B の操作と表示状態を参照させる (独自の縮小表示や別メニューは作らない)。
- 位置は `player.user_seek_base_secs()` (送信済みで未反映のシークも含む位置、ブックマーク追加と同じ)。
- `player.info()` (`VideoInfo`) がまだ届いていない間は受けない (「再生の準備中です」)。届く前は長さが
  分からず seek 先の上限も無いので、末尾の条件を確かめられないため。情報が届いて長さそのものが不明な
  (0 以下の) 媒体では末尾の条件を省いて受ける。
- A を決めるとき: 長さが分かっていて、末尾まで `SAFE_LOOP_MIN_REMAINING_SECS` (1.0 秒、EOF の
  ループ先の安全弁 `clamp_loop_seek_target` と同じ値を共有する) 未満なら受けず「末尾に近すぎます」を出す
  (A が末尾 1 秒以内だと EOF のループ先が 0 秒に置き換わり、区間でなく先頭へ戻るため)。
- B を決めるとき:
  - B < A なら入れ替える (区間は常に小さい方が A)。入れ替えた後の区間も、末尾の条件をもう一度確かめる
    (満たさなければ「末尾に近すぎます」で A だけの状態のまま)。
  - |B − A| < `AB_REPEAT_MIN_SPAN_SECS` (0.25 秒) なら **解除する** (「A-B リピートを解除」)。同じ位置で
    2 度押した = 取り消し、として扱う。A だけの状態を取り消す操作を別に作らない。
  - 受けたら直ちに A へ seek する。seek は利用者の seek と同じ helper (動画はマーカー移動と同じ経路、
    音楽は `music_seek_to`) を通し、`SeekPlayback::PreserveIntent` とする。一時停止中は一時停止のまま、
    EOF で止まっているときは A から再生を始める (区間を聞くために B を決めたので、それでよい)。
- 案内 (動画は右上のトースト、音楽は `show_feedback_toast`):
  「A-B リピート: A を 1:23.4 に設定」/「A-B リピート: 1:23.4 – 1:45.0」/「A-B リピートを解除」。

#### 状態と所有者

状態は 1 つの typed enum にまとめ、**`VideoPlayer` に持たせる** (App の fs_idx 鍵の map にしない)。

```rust
pub enum AbRepeatState { Off, APending { a: f64 }, Active { a: f64, b: f64 } }  // a < b
```

- 遷移は純関数 `AbRepeatState::advance(self, pos, duration) -> AbRepeatAdvance`
  (`SetA` / `Activated { a, b }` / `RejectedNearEnd` / `Cleared`) にまとめ、App 側はその結果で seek・案内・
  ループ反映を行う。入力値は finite + nonneg に正規化し、長さが分かっていれば B を長さに丸める。
- **消える時点は 2 つ**:
  1. player が畳まれたとき (`fs_cache.remove`)。曲送り・前後のファイル・連続再生の次の曲・source swap・
     フルスクリーンを閉じる。
  2. **別の項目への open が受理された共通の境界** (`src/app.rs` の fullscreen open の受理、
     `previous_idx != idx` で normalize の後始末をしている所と同じ場所)。混在フォルダで
     動画 → 静止画 → 元の動画と動くと、先読みや連結読みの整理で旧 player が cache に残り再利用される
     ことがあるため、寿命だけに頼らない。同じ item の refresh・別 context の open・移動候補の解決の
     開始では消さない。
- **`player.clear_ab_repeat()` は、Active だったときは loop target を 0.0 に戻す** (player が loop target も
  持つので、解除と target の復元を同じ所有者の 1 つの操作にする)。cache から戻る経路は apply を通らず、
  Phase 1 は target を書かないため、こうしないと A がループ先として残る (Full のまま往復すると EOF で A へ
  戻る)。0.0 は Off / Full の正しい値で、Chapter / Bookmark は再生中の境界 tick の Continue が区間の開始へ
  書き直す。利用者の解除ではこの後に apply も呼ぶ。
- 同じ player を使い続ける切り替え (動画↔音声モード、in-window ↔ フルスクリーン、F11 の placement 変更、
  音声モード終了時の output 再 attach、viewer context の退避と復帰) では保つ。
- HUD への同期: 動画 HUD へは `poll_video` Phase 1 が **毎 tick** `player.set_native_ab_repeat(state)` で
  押す (今の `set_native_loop_mode` と同じ所・同じやり方)。同値の判定は output 側でなく **render core 側**
  で行い (`set_loop_mode` と同じ)、output thread は `cur_loop_mode` と同じく最新値 `cur_ab_repeat` を持って
  placement の作り直し (F11 で同じ output の中の presenter だけが替わる場合) に適用し直す。再利用
  presenter の `SwitchSource` で新しい player に替わったときは、`SwitchSource` の処理の中で `cur_ab_repeat`
  と presenter の表示を Off に戻す (遅延 source swap の待機中は新しい player が `fs_cache` に入らず Phase 1 が
  送らないため、次の tick を待たない)。音楽 HUD は player から
  直接読む。音楽の非操作表示 (chrome snapshot、`MusicChromeViewState` ほか) にも状態を載せる。
- 複数ウィンドウ: player は viewer context ごとの `fs_cache` にあるので、状態も context ごとに分かれる。
  detached の述語・viewport 経路には触れない。
- mIV Remote: 対象外。Remote の終わりの扱い (`VideoStreamEndBehavior`) は設定の `video_loop_mode`
  から作るもので、player の A-B は IPC に載せない (IPC 版は変えない)。
- 設定・DB には何も足さない (保存しないので移行も不要)。

#### 今のループとの関係

A-B は **ループの 5 つ目の段階にしない**。`video_loop_mode` は保存される設定で次のファイルにも引き継がれる。
一時の A-B を入れると「保存された設定に、次のファイルでは意味の無い段階が残る」組み合わせが生まれ、
L の循環に A/B を決める操作を混ぜることもできない。

- A-B が **Active** の間は A-B が優先する。ループ設定は変えず、解除すると最新のループ設定の動きに戻る
  (A-B 中に環境設定でループ設定を変えた場合も、解除の時点の設定に戻る)。
- **実効のループの優先順位を 1 つの純関数にする**: 連続再生 → A-B Active → 通常のループ設定。
  `effective_loop_playback(continuous, ab, mode, has_ch, has_bm) -> { enabled, ab_target: Option<f64> }`
  のような形で、`loop_enabled` を書く 3 か所 (`apply_loop_mode_to_player`・`apply_music_loop_mode`・
  `poll_video` Phase 1) がすべてこれを使う。Active のときは enabled = true、target = A
  (`apply_*` で `set_loop_target_secs(a)`)。Phase 1 は今どおり target を書かない。
  動画の apply では、Active の判定をマーカー (ブックマーク) の取得より前に置く。
  HUD のループボタンの表示用モードは今のまま送る (灰色表示は下の排他で行う)。
- 境界の tick: `tick_native_video_loop_boundary` と `tick_music_loop_boundary` は、連続再生の判定と
  **`!is_playing` の baseline 更新を通った後**、ループ設定の早期 return やブックマーク cache の確認より前に、
  Active なら A-B の判定だけをして返る。判定は今の `decide_boundary_action(prev_pos, prev_serial, cur,
  serial, a, Some(b), tol)` をそのまま使う (特別扱いを足さない):
  - serial 変化・巻き戻り (利用者の seek・J/K・タイル・コマ送り) → baseline 更新だけ。target は A のまま。
  - B を跨いだ → A へ `StartPlayback` + `Internal(Loop)` で seek (今の CH/BM と同じ)。A より前から
    1 tick で区間全体を跨いだ場合も B を跨いだので A へ戻る。
  - B より後 (利用者が B より後へ seek した) → 何もしない。EOF で A へ戻る (上の loop target)。
  - 次の repaint deadline は `playback_position_deadline(schedule_from, b, speed)`。
  - §1.1389: 動画では B に置いた絵も区間に含める。共通の表示制限時刻は B + 1 ms とする
    (次のコマの PTS は調べない)。`schedule_from < b` の時だけ (着地済みの停止中は `cur` を使う)、境界 tick の最後に CH/BM と同じ
    `AvClock` の表示制限時刻を更新する。B 以降から進む場合は無し。戻り seek 待ちの有効期間、初回提示・
    hidden の扱い、UI 停止中の割り切りも CH/BM と共通。
  - 停止中・コマ送りは `!is_playing` の baseline 更新を先に通るので、内部の `StartPlayback` を出さない。
    seek の coalesce で serial がまだ変わらない間の扱いは今の CH/BM ループと同じ (A-B のために変えない)。
- **A だけの状態 (APending)** は再生に影響しない (今のループ設定のまま)。シークバーに A の印だけ出す。
- 連続再生で境界判定が無効の間は baseline を持たない。`poll_video` Phase 3 で各 player の
  `last_loop_pos` の entry を消し、有効に戻った最初の tick で現在位置と serial を取り直す。
  Active 中の通常の apply は baseline を変えず、ブックマーク操作などの再適用で B 通過を取りこぼさない。
  通常の CH/BM も同じ仕組みで、連続再生を切った直後に無効中の境界へ遡って戻らない。
- 排他は各ボタンでなく **操作の確定する所** で行う:
  - ループの切り替え: `cycle_native_video_loop_common` と `cycle_music_loop_mode` (L・HUD・ゲームパッドの
    リングがここに集まる) で、A-B が Active か APending なら切り替えず「A-B リピート中はループを切り替え
    られません」を出す。ループボタンは連続再生中と同じく灰色にする。操作スクリプトの受付
    (`native_video_script_action_admitted` と `ui_fullscreen.rs` の受付) でも同じ条件で `VideoLoop` を
    受けない (実行できない操作を成功として返さない)。APending でも止めるのは、A を決めた後にループを
    変えると「B を決めた瞬間にループ設定が見えないところで無効になる」組み合わせを作らないため。
  - 連続再生: A-B の 1 段送りの関数で、連続再生中は受けない (「連続再生中は A-B リピート無効」、
    A-B ボタンは灰色、スクリプトの受付も同じ)。
  - **連続再生中は A-B を無効として扱い、データは player に残す** (今のループ設定が連続再生中も残って
    無効になるのと同じ扱い)。A-B の実効は、保存した A/B と連続再生の設定から毎回導く: 優先順位の純関数で
    連続再生が先に勝ち、境界の tick は連続再生中は走らない。連続再生を切ると、残っていた A-B がそのまま
    効く。連続再生の setter は A-B に触れず、通常どおり apply を呼ぶだけ (動画 / 音楽の振り分けは
    そのときの音楽ビューの判定。ゲームパッドのリングは音楽ビューでも動画用の setter を呼ぶため)。
  - 表示: 連続再生中は A-B ボタンを灰色にし、シークバーの帯と A/B の線は A-B が残っていれば灰色で描く。
    ループボタンの案内と切り替えの判定は、連続再生の判定を A-B より先にする。
  - 経緯 (2026-12-18): 先の版は「連続再生を入れたら A-B を消す」だった。連続再生の設定は viewer context
    ごとでなく App に 1 つなので、別のウィンドウで連続再生を入れると元のウィンドウの A-B が消えずに残り、
    連続再生を切ると復活した (agy の指摘)。全 context の player を回って消す・毎 tick 掃除する形は、
    後から状態を掃除する一括 reset で複数ウィンドウにも触れるため採らず、「消さずに無効として導く」形に
    変えた (統括の指示)。context をまたぐ処理は無く、detached の述語・viewport 経路には触れない。
- 利用者が A-B を解除したら `apply_loop_mode_to_player` / `apply_music_loop_mode` を呼び直し、ループ設定の loop enabled /
  target に戻す。

#### シークバーの表示

- Active: A から B の範囲をシークバーの上に半透明の帯で塗り、A と B に縦線を引く (色はブックマーク・
  チャプター・ピンと別の橙系)。APending: A の縦線だけ。動画 HUD (`render_core.rs` の seek 行、
  timeline marker と同じ `position_controls_available` のときだけ) と音楽 HUD (`draw_music_bottom_hud` の
  seek 行) の両方。ボタンのホバー案内に今の A・B を書く。
- A-B ボタンの見た目: Off は「A-B」の文字、APending は「A」を強調、Active は active 背景 (ループボタンの
  active と同じ色)。

#### KeyAction とほかの入口

- keymap の決まり (`ini_name()`・`context()`・`trigger()`・`default_chords()`・`ALL_ACTIONS`・説明文・
  `docs/keymap.ini.default`) をそろえる。Shift+L は今どの context でも使われていない。
  `resolve_native_video_key_action` はナビゲーションまでの優先順位の解決用で、L もここには無い。
- 操作スクリプト: `operation_script/contract.rs` の VIDEO の表とイベント禁止表に `VideoLoop` と同じ扱いで入れる。
- ゲームパッドのリング: 今回は足さない (`ring_shortcut.rs` の対応表・`keymap.rs` の分類テストが全件の対応を
  求めるなら、「リング対象外」として理由付きで分類する)。`search_nav_entry_inventory_tests.rs` の全件分類も更新する。

#### 設計の簡素化で検討したこと

- 採用: 状態を player に持たせる。出口ごとに解除を書く代わりに player の寿命で消え、寿命で足りない
  「cache に残る旧 player」は open の受理という 1 つの境界だけで消す。`last_loop_pos` のような
  fs_idx 鍵の map (付け替え・掃除) を増やさない。
- 採用: 実効のループを 1 つの純関数で決め、`loop_enabled` を書く 3 か所すべてで使う (毎 tick の Phase 1 が
  A-B を上書きする食い違いを構造で無くす)。
- 採用: HUD へは毎 tick 今の値を押す (作り直し・再 attach・source の差し替えごとの同期処理を書かない)。
- 採用: 連続再生中は A-B を無効として導く (消さない)。連続再生と A-B の両方が効く組み合わせは無く、
  解除の入口を増やさない。A-B 中はループの切り替えを止める。
- 採用: 近すぎる B = 取り消し。A だけの状態を抜ける操作を別に作らない。
- 採用: A は末尾 1 秒以内に置けない。EOF の安全弁 (1 秒) に例外を作らない。
- 不採用: ループの 5 つ目の段階 (上の理由)。
- 不採用 (今回): シークバーの右クリックやドラッグで A/B を決める・動かす。右クリックは背後の
  フルスクリーン右クリックとの取り合いがあり、ドラッグはシークの操作と入力を分ける必要がある。
  要望の「気軽に一時的な区間再生」はキーとボタンで足りる。
- 不採用 (今回): ゲームパッドのリングの項目。
- まれな失敗は割り切り (ログ + 通知)。保存しないので、作り直しの入口も要らない。

#### 実機確認 (2026-12-18)

観測者はサブ PC の Claude (DESKTOP-4060TI、表示の拡大率 100%、master @ c458772b4、§1.1140・§1.1141・§1.1155 入り)。
試験動画は中央に再生時刻を大きく描いた 10 分の動画、音楽は 3 分の単音。結果は
`C:\home\mimageviewer-subpc\v640n\1143\results-return\` (`report-1143.md` の表と写真 80 枚余り)。
報告では次の項目がすべて期待どおりだった。くり返しは写真の中央の時刻で判断している (A + 30 秒の B を過ぎると A の近くへ戻る)。

- 動画: 一時停止のまま Shift+L で A、Ctrl+→ で 30 秒進めて Shift+L で B。B を決めると A へ戻り、一時停止は保たれる。
  L で「A-B リピート中はループを切り替えられません」。再生すると A〜B をくり返す。
- 連続再生を入れると A-B のボタンと帯が灰色になり、B を過ぎても進む。Shift+L で「連続再生中は A-B リピート無効」。
  連続再生を切ると A-B は元の色に戻る。シークバーの帯の真ん中をクリックして区間へ入ると、またくり返す。
- Shift+L で解除すると帯と線が消え、前の B を過ぎても進む。B を A より前に置くと入れ替わる
  (Q − 30 秒〜Q)。↓ で別のファイルへ移ると A-B は消える。開き直したときも消えていた。
- 音楽: 操作バーの「A-B」ボタンで A → B → 解除。動画と同じく A へ戻り、くり返す。
- ウィンドウ内表示で窓を幅 520 (拡大率 100%) にすると、1 回目から A-B とループが操作バーから消えて「…」の板へ移る。
  板の中の A-B で A と B を決め、くり返し、Shift+L で解除できた。板は Space の後も開いたまま。

報告の「気づいたこと」とコードでの判断 (開発側の読み):

- A を決めた時点 (APending と Active) でループのボタンが灰色になる: 設計どおり (上の「今のループとの関係」の
  排他。`render_core.rs` の `loop_blocked = continuous_active || !ab_repeat.is_off()`、音楽も同じ)。
  報告の表には連続再生中にループのボタンが「白に戻った」とあるが、その写真のループのアイコンの明るさは
  灰色の 120 前後で、連続再生中も灰色のまま (コードも同じ判定)。書き取りの読み違いと見る。
- 音楽の画面で解除したとき、押して約 1 秒後の写真に通知が写っていない: 不具合ではないと判断した。
  音楽の画面の通知は egui の通知 (`show_feedback_toast`) で、通知の長さが既定の「標準」なら 20 文字以下の文言は 1.2 秒で消え、最後の 0.3 秒で薄れる
  (`feedback.rs` の `FEEDBACK_TOAST_DURATION`)。「A-B リピートを解除」は 10 文字なので 1.2 秒、写真の時刻は ±2 秒ずれ得る。
  A と B を決めたときの通知は 27〜30 文字で約 2.0〜2.4 秒出るので写った。動画の通知は native の overlay で、
  1.8 秒まで残る。動画の解除 (E-9) で「薄れかけ」に写ったこととも合う。解除の処理自体は同じ関数
  (`advance_ab_repeat`) で、帯と線が消えたことは写真で確かめられている。
- 音楽の画面のキーが `[native-video-key]` の行に出ない: 設計どおり。この行は native presenter の窓が受けたキーの記録で、
  音楽の画面は egui の画面なので、キーは egui の keymap で受ける。

実機では確かめていないこと: 音、A だけ決めた状態での L、連続再生を入れたままのファイル移動、
末尾 1 秒以内の A の拒否・0.25 秒未満の B の取り消し・準備中の通知 (写真で時点を狙えない。状態遷移のテストだけ)、
音声モード (Z) をまたいだ A-B、別ウィンドウ (F12) と複数ウィンドウ。

#### 始点・終点・解除の個別の操作 (§1.1169)

5ch >>223 の要望 (区間の始点か終点だけを直したい)。順送り (`VideoAbRepeat`、Shift+L、HUD の「A-B」) はそのまま残し、
独立した 3 つの `KeyAction` を足す。状態は今の `AbRepeatState` (player が持つ 1 つの typed enum) をそのまま使い、
新しい状態 (B だけの状態など) は足さない。個別の操作と順送りは同じ状態を読み書きするので、交互に使っても
同じ区間を扱う。動画 (native・egui) と音楽ビューは同じ純関数と同じ App の関数を通るので、規則は同じ。

| 操作 (ini 名) | 説明 | 既定キー |
| --- | --- | --- |
| `VideoAbRepeatSetStart` | A-B リピートの始点 (A) を今の位置にする | なし |
| `VideoAbRepeatSetEnd` | A-B リピートの終点 (B) を今の位置にする | なし |
| `VideoAbRepeatClear` | A-B リピートを解除する | なし |

- context は `FsVideo`、trigger は Press、repeat は受けない (`VideoAbRepeat` と同じ)。位置は `user_seek_base_secs()`。
- **既定キーは割り当てない**。動画の B はブックマーク、Shift+B・Ctrl+B もほかの操作に使っていて、覚えやすいキーが
  空いていない。利用者が自分で割り当てたキーとも、既定を足すとぶつかり得るため。使う人が操作カスタマイズで割り当てる。
  `docs/keymap.ini.default` にはコメント行だけを置く。
- 連続再生中・`player.info()` の未着は、順送りと同じく 3 つとも受けない (同じ案内)。解除も受けないのは、
  連続再生中は A-B のボタンが灰色で、順送りの 3 回目 (解除) も受けないのとそろえるため。
- 遷移は純関数 `AbRepeatState::set_start(pos, duration)` / `set_end(pos, duration)` にまとめる (入力の正規化は
  `advance` と同じ)。受けない場合は **状態を変えない** (順送りと違い、近すぎても解除しない。解除には専用の
  操作があり、片端だけを直したい人の区間を消さないため)。

始点を設定する (`set_start`、今の位置 = P):

| 今の状態 | 結果 |
| --- | --- |
| Off / APending | 末尾まで 1 秒未満なら受けない (「末尾に近すぎます」)。それ以外は APending { a: P } (A だけの更新) |
| Active { a, b } | P ≥ B なら受けない (「始点は終点より前に置いてください」)。B − P < 0.25 秒なら受けない (「区間が短すぎます」)。末尾まで 1 秒未満なら受けない。それ以外は Active { a: P, b } (**B は保つ**) |

- 始点の更新では seek しない (今の位置が新しい A なので、そのまま A から聞ける)。Active のまま A が変わるので、
  ループ先 (`set_loop_target_secs`) を新しい A へ書き直す (`apply_current_media_loop_mode` を呼ぶ。EOF で古い A へ
  戻らないため)。

終点を設定する (`set_end`、今の位置 = P、長さが分かっていれば長さに丸める):

| 今の状態 | 結果 |
| --- | --- |
| Off | 始点を先頭 (0 秒) として区間を作る: P < 0.25 秒なら受けない (「区間が短すぎます」)、長さが 1 秒未満なら「末尾に近すぎます」。それ以外は Active { a: 0, b: P } |
| APending { a } / Active { a, _ } | P ≤ A なら受けない (「終点は始点より後に置いてください」)。P − A < 0.25 秒なら受けない (「区間が短すぎます」)。末尾の条件 (A から末尾まで 1 秒未満) は今と同じ。それ以外は Active { a, b: P } (**A は保つ**) |

- 終点を受けたら、順送りの B と同じく直ちに A へ seek する (`PreserveIntent`、一時停止は保つ、EOF からは A から
  再生)。「区間ができた / 区間が変わったら再生位置は A」を 3 つの入口 (順送りの B・終点・Off からの終点) で同じにする。
- Off から終点だけを決めた後に始点を決めると、その B を保ったまま A が動く (始点 → 終点、終点 → 始点の
  どちらの順でも区間を作れる)。B だけの状態を足さずに済む。

解除する: Off なら受けない (「A-B リピートは設定されていません」)。APending / Active は順送りの解除と同じ処理
(`clear_ab_repeat`、Active だったらループ設定を apply し直す)。

- 同じフレームに A-B の別の操作が 2 つ以上届いたとき (egui の動画・音楽): 押した順ではなく、コードの固定の順
  (順送り → 始点 → 終点 → 解除) で処理する。egui のキー受付はほかの操作 (ループと A-B など) も同じく固定の順で、
  1 フレームの間に別のキーを 2 つ押したときだけ起きる (native は届いた順)。押した順を保つ仕組みは今の egui の
  キー受付に無く、A-B のためだけに作らない (Astra 1 回目の P2 への判断、下の記録)。

ほかの入口:

- 操作スクリプト: VIDEO の表とイベント禁止表に `VideoAbRepeat` と同じ扱いで入れ、受付も同じ (連続再生中は
  受けない)。実行して受けなかった場合は実行失敗として返す。
- ゲームパッドのリング: 対象外 (`VideoAbRepeat` と同じ分類)。HUD のボタンは増やさない。
- 複数ウィンドウ・Remote・保存: §1.1143 のまま (player の状態だけを変える。IPC・設定・DB は変えない)。

設計の簡素化で検討したこと:

- 採用: B だけの状態を足さず、Off からの終点は先頭を始点にする。状態の組み合わせを増やさずに両方の順を受ける。
- 採用: 逆転・短すぎる区間は状態を変えずに断る。順送りの「入れ替え」「近すぎたら解除」は、2 回押して区間を
  作る操作の都合で、片端だけを直す操作で同じことをすると、直したかった反対側の端が動く・区間が消える。
- 不採用: 個別の操作での入れ替え (反対側の端が変わり「片端だけを直す」に反する)。
- まれな失敗は割り切り。保存しないので移行は不要。

レビュー記録 (実装 39ff5fd2f、2026-12-21):

- Astra 1 回目 REVISE: P2 egui で同じフレームの A-B の操作が押した順でなく固定の順で処理される → 直さない
  (上の「同じフレームに…」の項。egui のキー受付全体の形で、1 フレームに別のキーを 2 つ押したときだけ起きる)。
  P3 設計表の末尾の条件の書き方 → 「末尾まで 1 秒未満」に直した (実装・テスト・マニュアルは元から 1 秒未満)。
- agy 1 回目 REVISE: 音楽の egui の入口に、正規化の解析中・VST の表示中の除外が無い (再生速度の入口にはある) →
  既存の `VideoAbRepeat`・`VideoLoop`・`VideoPlayPause` の入口も同じで、変更前からある形。今回は既存の A-B と
  同じ条件にそろえた。Astra 2 回目によれば、正規化の解析中は音楽のキー受付の共通の早期 return
  (`music_normalize_modal_active` を含む判定) で抑止済み。VST の表示中の扱いは既存の操作と合わせて別に確かめる候補。テストの指摘 3 件 (交互のテストが前のケースの状態を引き継ぐ、
  再生中の境界 tick の未検証、egui のキー入口の未検証) は事実で、テストを補強した。
- Astra 2 回目 (e7866a942) ACCEPT。関連テスト 865 件成功。

### F11の固定表示抑制とnative chrome snapshot (§1.344)

`NativeChromeSnapshot` はraw bar / context info state / 抑制対象を一体で運び、従来のbar・side-panel別更新を置換する。
初期configとcandidateはraw policyとtarget host identityを受け取る。`NativeChromeState` はそのcoreのplacement・
既存generation・window lease / host incarnation / HWNDに対応付けたapplied factを保持し、更新時に実効値を解く。
保留commandのraw policyは適用先のplacementで再計算し、host factだけexact identity / generationで照合する。
不一致factやabsenceで現target factを消さず、abortは旧coreとともに旧factを保持・復元する。
draw / DComp media予約 / HUD regionは同じ実効値を使い、鍵はraw。右×は明示closeとして既存App ownerへ返す。
同coreのseek / strip dragとpopupは可視性入力に含め、通常F11のcore再生成では移譲しない。
stripのhideは既存Hidden / Suspendedのpresent契約に従い、worker / decoderのterminal closeへ変換しない。
[設計](fullscreen-locked-chrome-suppression-plan.md) §4.1・5・6を参照。

## 配布要件

- FFmpeg LGPL shared build (`avcodec` / `avformat` / `avutil` / `avfilter` / `swscale` /
  `swresample`、6 DLL) を **launcher (`crates/launcher/`)** が `include_bytes!` で
  内包し、初回起動時に `%APPDATA%/mimageviewer/runtime/<version>/` へ展開してから
  本体 (`mimageviewer-core.exe`) を spawn する (本体は通常リンクなので Windows
  ローダの標準解決経路に乗る)
- LGPL ライセンス通知をソフトウェア情報パネルに掲載
- ライセンス本文 `vendor/ffmpeg/LICENSE.txt` をリリース成果物に同梱
- 詳細は CLAUDE.md「FFmpeg LGPL DLL 管理」節

## テスト・検証

- 通常: `cargo build --release --bin mimageviewer-core`
- ベンチ: `cargo run --release --bin bench_thumbs` (動画関係なし)
- 実機検証: 4K HEVC ファイルを動画フォルダに置いてフルスクリーン再生、滑らかさ目視
- リモデ検証: RDP 経由で起動して動画を開く。表示 GPU 経路が使えない場合でも
  CPU upload 経路で native presenter が描画することを確認する。D3D11VA 対応 codec の
  HW decoder 初期化 / open 失敗は再生エラーとして扱い、D3D11VA 非対応 codec は
  SW decoder で再生する。`mimageviewer.log` に `GPU video device: failed
  (will fallback to CPU readback)` と出ているか、または `decoder` のログで
  `decode_path=sw` / `decode_path=hw_d3d11va` が期待通りか確認する。
- WARP write-through: production `VideoResamplePipeline` で NIS と Anime4K VL の全 chain を描き、
  default D3D11 rasterizer のまま target 全体が書き換わることを unit test で確認する。これにより
  generated `vs_main` の winding を誤って再接続する回帰も検出する。
- native presenter 起動失敗時の挙動: `GetMonitorInfoW` 失敗や thread 生成エラーが
  起きると `VideoPlayer.error` に日本語のエラー文言が入り、フルスクリーンに赤字で
  「動画を再生できません: ...」が表示される (= 旧 egui presenter フォールバックは無い)。

## デコーダ送信待ちの診断 (§1.923)

demux の制御送信・seek-aware packet 送信・video overflow を drain する音声 packet 送信と、
audio decode の `audio_tx` 送信は、共通の `SendWaitPolicy` で logger / perf の出力を決める。
engine の `Paused` / `Eof` に加えて `AvClock::is_playing() == false` と
`is_seeking() == false` を確認した場合だけ、消費側が意図して止まっている待ちとして扱う。
`Buffering` / `Seeking` / `Loading` は停止時計でも復帰のための配送が必要なので診断を抑えない。
seek override は request 公開前に立つため、停止中の seek も通常の待ち診断を維持する。

意図的な停止が demux は250ms、音声 frame は500ms続いた時点で
`intentional_send_wait_begin` を1回出し、送信完了・取消・seek・切断・状態変更で
`intentional_send_wait_end` を1回出す。開始/終了は状態名、送信待ちの総時間、queue 件数/上限を含み、
終了には停止区間の時間と終了理由も残す。queue 件数は直近の timeout で観測した値。
短い停止は開始も終了も出さない。停止を抜けた後はその時点から既存の周期診断を再開する
(demux perf は250ms周期、logger は送信待ち総時間1秒以降。音声 frame は双方500ms周期)。
`[demux]` / `[audio-decode]` の prefix と通常の待ち診断 payload は維持する。

変更対象は診断の状態機械だけで、channel の容量、逆圧、送信 timeout、seek/cancel の判定、
PCM の保持/会計、video overflow の drain は変更しない。再生操作をモーダル化して状態を
減らす案は、診断の変更に利用者操作の制限を加える必要がないため採らない。
時間注入による純粋な状態遷移テストは `video::decoder::send_wait_diagnostics::tests` に置く。

## A/V drift 計装 (動画再生中の音声・映像同期デバッグ)

### 用途

「数分再生していると音声と映像がずれた気がする」「Norm ボタンを ON/OFF するとずれる」
のような **再現困難・低頻度の同期バグ**を、後追いで定量的に確認できるようにする計装。

通常の運用には影響しない (= perf-log 無効時はノーオーバーヘッド)。再現に遭遇したら
`mimageviewer.exe --perf-log` で起動し直して操作を再演し、`%APPDATA%\mimageviewer\
logs\v2\perf_events.jsonl` を `python scripts/analyze_perf.py <path> av_drift [--plot]` で
解析する。

### 用語と単位

- **PTS (Presentation Timestamp)**: 各 video frame / audio frame の表示時刻。
  FFmpeg の raw PTS は stream time base の tick だが、mIV の clock・frame・音声処理へ
  渡す PTS 秒 (f64) は上記 `MediaTimeline` で変換したメディア時刻。
- mIV は **音声マスタークロック方式** (mpv / ffplay と同じ)。音声 pump が物理出力した
  サンプルの audible PTS を `AvClock::set_audio_pts` に渡し、video 側は `now_secs()` を
  見て表示・スキップ・待機を決める。

3 つの異なるメトリクスを区別する:

| 指標 | 計算式 | 用途 | 通常値 |
|---|---|---|---|
| **A/V offset** | `video_displayed_pts − audio_audible_pts` | **ユーザー体感の音映像差** (主指標) | 約 0ms |
| audio lead | `audio_audible_pts − master_clock.now_secs()` (post-apply residual) | `set_audio_pts` 適用後でも残っている clock 乖離 | 約 0ms |
| video pacing (旧 av_drift) | `video_displayed_pts − master_clock.now_secs()` | video pacing 健全性 | 約 0ms |

**audio lead** は **post-apply** で計測することに注意 (Codex 助言、2026-05-11)。
`set_audio_pts` の **直前**で `requested − prev_now` を取ると wall extrapolation 分で
通常時にも +10ms 程度の偽 lead が見える。**直後**に `requested − after_now` を取れば
通常時 ≈ 0、Norm 経路バグで +5000ms 級だけが残る。`audio_pts_jump` event の
`requested_delta_ms` / `applied_delta_ms` は cap 検出用なので別管理。

**重要**: ユーザーが「音と映像がズレる」と訴えるのは A/V offset。video pacing だけ見ていると
**Norm clear バグなど audio が clock から乖離するケース**を取り逃す。
master_clock は wall-rate cap で audio に追従できないことがあり、その場合 video は
clock に追従しているが (= pacing は 0)、audio は clock より数秒先行している (= lead が
+5000ms 級)、結果としてユーザーは「映像が音声より数秒遅れて見える」(= offset が
−5000ms 級) と感じる。

### `AudioOutput::drop` の pump join は UI thread をブロックしない

`AudioOutput::drop` は (a) 要求を `close()` して source を失効させ (以後の callback は無音だけを書く)、`audio-device` スレッドへ
`Release` を送る、(b) `cancel` フラグ + `shutdown_tx` で pump 停止を要求、(c) pump thread を join、の 3 段で終了する。
物理 stream は service が無音のまま 3 秒待機させ、次に使い回されなければ破棄する (§1.1408)。UI はその待ちに関わらない。

(c) を **同期 join** で行うと、pump 自身が back-pressure deadlock (decoder/engine
side の停滞で `audio_tx` を drain できず、demux も詰まる連鎖) に陥っていた場合に
**UI thread が無期限ブロックする**。2026-05-15 に Escape で fullscreen を抜けた際
「応答なし」14 秒の実害が観測された (`fs_cache.clear()` → `Drop for VideoPlayer` →
`AudioOutput::drop` の経路)。

そこで pump の join を **専用 thread に spawn して切り離す**:

```rust
if let Some(p) = self.pump.take() {
    let _ = std::thread::Builder::new()
        .name("audio-output-drop-join".to_string())
        .spawn(move || { let _ = p.join(); });
}
```

`NativeVideoOutput::drop` で先行採用していたパターンと揃える。万一 pump が exit
できなくても join thread が park 状態で残るだけで UI には影響しない。callback は (a) の失効の後は
無音しか書かないので、流し切りの間に次の動画が始まっても旧い音は加わらない。

### audio buffer clear の atomic 整合性

`AudioOutput::clear_buffer` は seek など、player を使い続けるときに呼ばれる。player を捨てる fast-swap / shutdown は
`request.close()` による失効を使い、キューと残量は pump の終了処理が片付ける。どちらでも、音を捨てた直後は **新しい audio frame が届くまで `audio_audible_pts` の旧値を残してはいけない**
(さもないと次の present が旧 audio_pts と新 video_pts を比較して偽の巨大 offset を
出す)。`AudioDiagnostics::clear_audio_position()` で
`audio_audible_pts_valid=false` / `audio_audible_pts=NaN` / `av_offset_ms=NaN` /
`audio_lead_ms=0` を atomic にリセットし、次の callback `set_audio_pts` 呼出で再開する。

publish 順序 (Codex 助言): clear 系は **valid=false を先に**書き、`set_audio_pts`
側は **bits 書き込み → valid=true** の順 (= load 側の `valid → bits` の逆順)。
これで「valid=true で旧 bits」の torn read を防ぐ。

### 既知の症状 (修正済): Norm clear で audio が 5+ 秒先行する

**症状** (修正前、〜 2026-05-11):
`clear_audio_output_buffer` ([src/video/audio.rs](../src/video/audio.rs)) は
seek 文脈で decoder が flush 直前という前提で書かれている。Norm 経路 ([src/app/
native_video.rs](../src/app/native_video.rs) の `apply_normalize_gain_with_perf` 経由) は
seek_serial も engine flush も走らせないので、`raw_pending` (= 通常 5 秒分) を捨てた
直後に新しい audio frame は 5 秒先 PTS で届き、`set_audio_pts` の wall-rate cap で
master clock が追従できず、**A/V offset = −5000ms 級の永続ズレ**が残った。
toggle を繰り返すと累積で −10s, −15s, −20s と進行 (Codex 確認、2026-05-10 perf-log)。

**修正** (2026-05-11):
[src/app/native_video.rs::apply_normalize_gain_with_perf](../src/app/native_video.rs)
から `clear_audio_output_buffer()` 呼出を削除。`set_normalize_gain` だけ呼んで
buffer は触らない。Codex の A' 案 (`processed` も `raw_pending` も保持) を採用。

採用理由:
- `set_normalize_gain` は atomic store だけ。buffer に触らないので audible PTS は連続。
- audio-pump が目標 gain の変化を検出し、VST3 前段で dB 空間の 4 秒 ramp を行う。
  既存 `processed` (~100ms 分) は旧 gain のまま鳴り続けるが、`raw_pending` 経由で
  次に処理する chunk から滑らかに新 gain へ追従する。
- A/V offset は飛ばない。連続再生で永続ズレを起こさない。

却下した代替案:
- **B 案 (seek_serial bump で decoder flush)**: 1-2 秒の音飛びが発生してユーザー体感が
  かえって悪化する。
- **A 案 (`processed` だけ捨てる、`raw_pending` 保持)**: 即時反映と引き換えに 100ms
  分の音切れが残る。A' (clear なし) で十分なので不採用。

検証手順: `apply_normalize_gain_with_perf` 修正前後の `analyze_perf.py av_drift` の
A/V offset を比較。修正前は累積 −20s 級、修正後は ±数十 ms に収まること。

### 共有 atomic bundle: `AudioDiagnostics`

`src/video/audio_diagnostics.rs` に `AudioDiagnostics` 構造体を置き、`VideoPlayer::open`
で `Arc::new(AudioDiagnostics::new(Instant::now()))` を生成して以下に同じ Arc を clone
配布する:

- `audio::start(..., diagnostics.clone())` — cpal RT callback / audio pump の両方が touch
- `NativeVideoOutput::spawn(..., diagnostics.clone())` → `SwitchSourcePayload` →
  `PresenterSourceState` → `Source` (= per-source state) に通す。**fast-swap でも
  同じ Arc が引き継がれる**。

音声なし / cpal 起動失敗時は new() 直後の 0 値のまま動作 (= overlay / JSONL は分岐不要)。

### RT-safe ポリシー

⚠️ **cpal の `fill_output` callback は RT スレッド** (= JSON 構築 + writer mutex は xrun
の元)。本計装は以下のルールを厳守する:

- callback (`fill_output`) では **atomic 書き込みのみ**:
  - underrun begin/end edge に応じて `audio_underrun_active` を切替、`audio_underrun_
    begin/end_seq` を fetch_add
  - silence 累積を `audio_silence_samples_total` に fetch_add
  - 大ジャンプ (`AudioDiagnostics::should_record_pts_jump`) のときだけ
    `audio_pts_jump_*` 系を store + `audio_pts_jump_seq` を fetch_add
- JSONL emit は **audio pump スレッド**で 1Hz snapshot + edge poll する
- `clear_buffer` の `audio_out.buffer_clear` event も **MutexGuard drop 後**に emit
  (lock 中は値 copy のみ)

### perf-log イベント一覧

#### native 動画の初回提示 timeline (§1.916)

`run_native_video_output` の既存 `run_started` (render core 初期化と `render initialized` ログより後)
から最初のフレームが公開済みの presenter に載るまでを `native_startup_timeline` が output ごとに集計する。
初回 prime 成功時の終端は `Published` 待ち成功後で、GPU の提示自体はそれ以前の `initial_prime` に含まれる。
通常ログの **`[native-video] startup timeline {JSON}`** と
`cat="native_presenter", kind="startup_timeline"` を各1回出す。音声のみの shell は対象外。
`result` は型から得る `first_present` / `timeout` / `stopped`。5秒以上提示できなければ
次の計測 checkpoint で `timeout`、それ以前の終了・エラーでは `stopped` を出す。
窓公開待ちは既存の10ms receive Timeout の枝でも、段を変えない期限確認 checkpoint を呼ぶ。
Published が返らなくても5秒到達後の Timeout の枝で `reason=wait_window_published` の
ログ / perf を1回出す。timeline 自体は公開完了を判断しない。待ちと送信の終了分類は §1.1010 の型付き境界を使う。
placement 切り替え側の公開待ちには timeline を渡さない。他の同期呼び出しは戻った最初の
checkpoint で、停止していた段を `reason` に残す。別 thread による監視は追加しない。5秒超の成功も `timeout`
として1回だけ出す。出力後は計測状態を破棄し、新しい時刻取得・集計・出力を行わない。

| 項目 / 段 (`stage_ms` 内、ms) | 計るもの |
| --- | --- |
| `elapsed_ms` | `run_started` から成功・期限超過・終了まで。初回 prime の成功時は Published 待ち成功後、未 prime なら公開後の最初の Present が戻った後 |
| `vst3_setup`, `video_grade`, `panorama_pose`, `video_zoom` | ループ前の各 setter 呼び出し |
| `overlay_setup` | audio-only / checked / fallback filename の初期設定 |
| `initial_overlay` | tile または preparing overlay の最初の描画と HUD region 公開 |
| `initial_prime` | hidden のままの受信・候補選択・最初の提示とフレーム待ち。上限は run_started から 750ms。成功 metrics はこの段の Present から取得 |
| `pump_target_ready`, `pump_target_commit`, `wait_window_published`, `pump_target_retire` | pump への各要求送信と、窓が公開されるまでの既存の待ち |
| `source_setup` | prime より前の source / frame owner / 通知用状態の初期化と、公開後の残りのループ状態・test-script inventory 公開の累計 |
| `initial_vram_trace`, `adapter_identity` | 初期 VRAM 診断、Anime4K adapter identity 照会と結果送信 |
| `loop_prelude` | 最初を含む各ループ前半の seek-strip / measurement / lifecycle / probe 処理 |
| `commands` | render command の drain と実行 (既存の placement / visibility の待ちも含む) |
| `input_and_overlay` | window event、cursor、overlay の処理 |
| `receive` | seek serial の検査と `video_rx` からの受信 / queue 採用 |
| `select_candidate` | 時計に基づく提示候補選択、stale / late frame の処分、既存 resize refresh |
| `desired_scale_present` | 候補に対する既存 scale 設定の prepare / present。要求なしの判定も含む |
| `present` | 通常候補の `presenter.present` 呼び出し |
| `wait_frame`, `wait_clock` | queue が空の場合の frame 待ち、queue 先頭の時刻を待つ pacing |
| `wait_paused`, `hidden_hold`, `wait_after_present_failure` | 停止中の既存 idle、非表示中の consume-and-hold、提示失敗後の既存 sleep |

段の値はその段に滞在した時間の累計であり、待ちの理由も `StartupStage` で区別する。
`reason` は出力時の段名。`first_loop_ms` / `first_receive_ms` / `first_candidate_ms` /
`first_present_call_ms` はそれぞれ最初のループ開始、受信、Display 候補選択、提示呼び出し開始の
起点からの時刻 (未到達は null)。scale 設定要求時は prepare / present helper 入口を提示呼び出し開始とする。
初回 prime も prepare / submit helper の入口であり、先読みした表示 command の適用時間を含む。native outcome の GPU metrics は提示自体の値を保つ。
hidden drain は最初の取り出し時点を受信として記録する。
保持フレームの show / scale 適用や placement prime が通常候補より先に提示した場合も、
その成功を集計の終端にする。helper 経由の `first_present_call_ms` は helper 入口の時刻。
`present_metrics` は成功した提示の既存 metrics のうち `keyed_mutex_acquire_ms`, `open_shared_ms`,
`fence_wait_ms`, `copy_call_ms`, `copy_ms`, `present_waitable_ms`, `present_call_ms`, `present_ms`。
段の時間に含まれる内訳なので加算しない (提示成功がなければ null)。初回 prime の metrics は受領情報に保持し、
Published 後の終端で出す。したがって `initial_prime` と `wait_window_published` が両方残る。

既存 `startup probe` はその時点の queue / clock、`first present probe` は prime または通常候補の提示開始時刻を
記録する (出力は公開後)。timeline の `elapsed_ms` は利用者への公開完了側なので、prime 時は両者の差に提示処理と窓公開待ちが含まれる。
窓作成・render core 初期化など `run_started` より前は既存の window / render initialized ログと
突き合わせる。pump / detached / viewport / main cloak / fullscreen backdrop のコードは変更しない。
初回の TargetReady は bounded prime の後へ移す。`initial_vram_trace` は従来どおり公開後で、prime 成功時は timeline の終端より後になる。
関連テスト・独立レビュー (fbd64f47f で ACCEPT) の後、master に取り込み済み (23cdb19fc)。

**`--perf-log` で測るときの注意 (2026-12-07 のサブ PC 確認から)**: プロセスで最初の PDH query (VRAM 診断の
`query_current_process_gpu_process_memory_bytes`) は数百 ms かかる。prime の最初の提示で surface を作り直すと、
直後の `emit_vram_trace` (`after_video_swap_chain_replace`) がこの最初の query になり、その費用が `initial_prime` に入る。
変更前は同じ費用が窓の表示後の `initial_vram_trace` に入っていた。したがって性能ログ有効時は `main cloak=true` →
`window shown` が伸びて見えるが、`main cloak=true` → `first present probe` の合計は伸びていない。性能ログ無効の通常の使い方では、
VRAM 診断は最初に return して、どちらにも入らない。比べるときは perf の `native_presenter/video_surface_swap` から
`gpu_memory/video_surface_swap` までの差を除く。cloak 中に見えるのは `show_native_video_black_backdrop` の黒い全画面 viewport で、
一覧ではない (main は描かない)。サブ PC の数値と読みは backlog §1.916 の「サブ PC の確認 2026-12-07」。録画が無く、黒一色の長さは未確認。

Standalone 全画面の taskbar は作成時だけ決める (動画の黒い覆いは false、画像・音楽は true)。
覆いは直前の画像・音楽の窓をそのまま引き継ぎ、既存窓への builder では taskbar を省く。
逆向きの画像・音楽への移行、待機・非表示でも同じ属性を保ち、隠れた窓の再生成を防ぐ (§1.1309)。

窓公開待ち内の期限確認について、5秒直前の未出力・5秒到達時の段の保持と時間集計・
一度だけの出力権の消費を検査する単体テストを追加。この修正のコンパイル・テスト・独立レビュー・実機確認は未実施。

§1.916 a1 / a2 の追加テスト (GPU / HWND を作らない、未実行):

- `native_initial_publish_conditions_prioritize_prime_audio_and_terminal_before_deadline`
- `native_initial_prime_keeps_frame_and_defers_readiness_until_publication_once`
- `native_initial_prime_abandoned_before_publication_sends_no_readiness`
- `native_initial_prime_audio_deadline_terminal_and_cancel_do_not_submit`
- `native_initial_selection_uses_shared_serial_late_drop_and_resume_rules`
- `native_initial_receive_observes_decoder_disconnect_after_queued_frames`
- `native_initial_terminal_signals_wait_for_channel_and_source_queue_drain`
- `surface_free_epoch_is_reused_only_when_the_later_surface_is_supported`
- `initial_prime_and_publish_wait_remain_separate_until_visible_completion_once`

2026-12-07 の REVISE 対応で追加・強化した回帰 (未実行):

- 強化 `native_initial_prime_abandoned_before_publication_sends_no_readiness`: 実 prime 成功・fence 未完・公開前 cancel の後、実際の startup Result 境界を通す。CPU の pool lease witness で detach → frame 解放を検査。
- 追加 `native_initial_prime_discards_failed_candidate_then_publishes_second_once`: 1 枚目の失敗を捨て、2 枚目を prime して実際の publish を 1 回実行。
- 強化 `native_initial_prime_keeps_frame_and_defers_readiness_until_publication_once`: 本番の publish と偽の通知先で副作用・現在 frame の継承・次 frame で初回通知を繰り返さないことを検査。
- 追加 `native_initial_prime_applies_accepted_pose_geometry_and_visual_state_before_submit`: 実 command bus / 共有 preparation / handler で非既定 pose・回転 / SAR・canvas・compact と metadata / VST / tile の最終レイアウト確定を submit 前に反映。R1 で display-color は先読みから外し、失敗を注入しても setter・App 通知・failure 公開が走らず、通常ループへ保留される検査へ更新。
- 追加 `native_initial_prime_ordered_barrier_preserves_deferred_order_across_attempts`: 順序付き command の後の表示状態を 2 回目の prime 試行でも先読みせず、見え方に影響しない latest-value と suffix の順を保つ。

r4 (2026-12-07) の追加回帰 (GPU を作らない、未実行):

- `native_initial_prime_stale_source_does_not_publish_readiness`: prime 成功後に要求 source epoch が進んでも、first-presented・engine・表示連番・統計・probe・preview・timeline 成功を公開しない。
- `native_initial_prime_stale_seek_preserves_new_anchor_and_readiness`: prime 成功後の seek を、古い PTS の通知から保護する。新しい override を外した後の基底 anchor も検査。
- `native_initial_prime_hidden_open_does_not_submit_or_own_visible_frame`: 初期 hidden で submit せず、受信 frame を hidden hold 用に残す。
- `native_initial_prime_cancel_is_successful_shutdown_without_publication`: submit 成功中の cancel が shutdown → detach を通り、通知 0 回・最終 `Ok(())` になる。
- `native_initial_startup_pump_wait_error_is_not_cancellation`: 既存待ち API の取消文字列の Err を成功扱いへ読み替えず、detach 後に Err を返す。

r3 の `native_initial_prime_abandoned_before_publication_sends_no_readiness` も、明示的な cancel の正常終了と
shutdown → detach → frame 解放の順を検査する形へ更新した。通常の提示も source / seek の同じ鮮度判定を通る。

R1 (2026-12-07) の追加回帰 (GPU を作らない、未実行):

- `native_initial_prime_scale_commits_once_on_published_loop_present`: 実 command bus / 先読み / prime submit / completion.publish を通し、受付済み desired と新しい scale / Anime4K command を prime では消費せず、App 出力 0 件を保つ。公開後の共有 handler と次 frame の通常 scale present / commit で、最新要求の通知が 1 回だけ出る。
- `native_initial_prime_scale_cancel_sends_no_output_events`: GPU submit 成功中に cancel しても、scale / Anime4K command と desired を消費せず、App 出力・engine 通知は 0 件。
- `native_initial_prime_scale_superseded_receipt_sends_no_output_events`: prime 後に source epoch を進め、実 completion.publish が受領を捨てる場合も App 出力・engine 通知は 0 件。

設計担当の関連 nextest filter:
`-E 'test(/native_initial_|frame_refresh_tests|native_startup_timeline::tests|native_presenter::overlay_gpu::tests|frame_selection::tests|frame_presentation_|paused_visible_loop|cvd_transport_tests|native_presenter_visibility_honors_hidden_startup_state|hidden_presenter_drains_decoder_channel/)'`。
frame 継承・公開前破棄のテストは実際の prime 手順を呼び、GPU submit だけを CPU frame / fence を返す関数に置き換える。
実際の受信・選択・所有・再生通知 helper を検査し、音声のみ・期限・終端・cancel の早期終了では submit が呼ばれないことも検査する。
公開通知のテストは `NativePresentCompletion::publish` 自体を呼び、`NativePresentPublicationSink` の perf sample / probe の通知先だけを差し替える。
source 統計・表示 PTS / 連番・first-presented・engine event・seek / clock・timeline・preview clear は実際の手順を通し、公開前 0、公開後 1 回、cancel 時 0 を検査する。
DComp の表示瞬間、GPU 初期化の重なりと効果、トレイ / 各 placement の実動作は設計担当の検証と実機確認が必要。
元の実装を cargo fmt した 2907c7633 は設計担当が core の cargo check 成功を報告。独立レビューは REVISE。
r3 を cargo fmt した e2c1837e7 は、設計担当が cargo check (--tests) 成功・新しい warning なしを報告。テスト実行は r4 後にまとめる予定。
r4 を cargo fmt した 0100f5814 は、設計担当が関連 nextest 52 件成功と test-script 構成の cargo check 成功を報告。独立レビューの再判定は REVISE。今回の R1 差分のコンパイル・テスト・整形検査・再レビュー・実機確認は未実施。

#### `cat = "video"`

| kind | 説明 | 主な extras |
|---|---|---|
| `av_drift` | drift sample (1Hz + `\|offset\|>30ms` の edge、edge は 100ms rate limit) | `video_pts`, `now_secs`, `drift_ms` (= video pacing), `av_offset_ms` (= 体感ズレ、null の時は audio inactive または offset 未確定), `audio_lead_ms`, `audio_active`, `big_edge` |
| `norm_apply_begin` | Norm 操作 (toggle_on / toggle_off / scan_done) の前 snapshot | `fs_idx`, `gain_db`, `reason`, `now`, `video_pts` |
| `norm_apply_end` | Norm 操作 (`set_normalize_gain` のみ、clear なし) 完了後の snapshot | `fs_idx`, `now` |

#### `cat = "audio_out"`

| kind | 発火元 | 説明 | 主な extras |
|---|---|---|---|
| `snapshot` | pump 1Hz | 直近 1 秒の underrun 状態 / silence ms / バッファ残量 | `underrun_active`, `silence_ms_last_sec`, `processed_secs`, `audio_tx_queued_secs` |
| `underrun_begin` | pump (callback edge) | silence 出力開始 (active false → true) | `edge_wall_ns`, `edge_age_ms` |
| `underrun_end` | pump (callback edge) | silence 出力終了 (active true → false) | `edge_wall_ns`, `edge_age_ms` |
| `audio_pts_jump` | pump (callback edge) | `set_audio_pts` 大ジャンプ (\|requested\|>5ms or cap 乖離) | `requested_pts`, `prev_now`, `after_now`, `requested_delta_ms`, `applied_delta_ms`, `edge_wall_ns`, `edge_age_ms` |
| `buffer_clear` | UI スレッド (`clear_audio_output_buffer`) | player を使い続ける seek など共通の汎用名 (player を捨てる fast-swap / shutdown は失効で止め、この event は出ない。§1.1351)。旧版では Norm でも発火していたが 2026-05-11 に削除 (= 5+ 秒 A/V offset バグの直接原因だったため) | `processed_secs_before`, `raw_pending_secs_before`, `audio_tx_queued_before`, `now_secs_at_clear` |

### 音声途切れの診断追補 (dupe / 2026-09-09)

実装・検証の記録は [dupe 実機フィードバック](duplicate-detection-feedback-20260909.md)。`--perf-log` 有効時に、既存の zero-fill 計装へ次を追加する。再生処理・Normalize・VST・検索アルゴリズムの動作は変えない。

- `audio_out.stream_open` / `stream_end`: 物理の stream (共有・排他) の寿命ごとの `stream_id`。新しい stream は新 ID。§1.1408 から、1 本を続けて複数の player が使う。player ごとの event は `request_id` と、使っている `stream_id` (決まるまでは null) を出す。player の終わりは `output_source_end`、待機の終わりは `output_standby_end`。source の変更や viewer 移動は stream の作り直しと同一視しない。
- `audio_out.bind`: `request_id` と `stream_id` を `viewer_context_id`、source key/epoch、window/native placement、seek serial、engine state、再生意図・速度、Normalize 初期状態/scan、VST 状態へ非 RT 側で関連付ける。`fs_idx` 単独で所有者を決めない。
- `audio_out.snapshot`: 従来の processed/audio_tx に `raw_pending_secs` を追加。underrun begin/end の累積 seq と前回差分、silence 量を併記し、poll 間の複数回の不足を回数として残す。全ての区間の開始/終了時刻を完全復元するものではない。
- callback の count/delta、expected period、latest/max interval、late count/max、buffer lock wait 最大、fill 所要最大を snapshot へ出す。最大値は集計区間の観測値で、同じ callback で同時に起きたとは限らない。`engine_state` / `seek_serial` と併読し、pause/seek/EOF を音飛びと自動判定しない。
- `audio_out.device_error`: CPAL が通知した error の category/count/wall と stream を記録する。device/error callback の format/logger や stale/PDC 診断出力は atomic 記録と外側の集約へ分ける。
- `video.normalize_scan_start` / `normalize_scan_provisional` / `normalize_scan_terminal` と既存 norm apply は stream/source/context と相関させる。初期 DB hit 等では apply event がないため、その不在から Normalize OFF と判断しない。
- `similar_item.start/end` と `similar_book.start/end`: query trace ID、key、wall/thread CPU、実 thread priority と終了分類を記録する。単体照会の `active` は cache 採用対象かの bool、`stale` はその逆であり、同時実行数ではない。同時実行の重なりは start/end 区間から再構成する。

新しい callback 時刻計測は perf 無効時に行わない。RT callback 内で JSON、文字列整形、logger/perf 出力を行わず、atomic で集計し pump 側で出力する。通常の既存 underrun/PTS 状態更新を診断 OFF のために削除しない。

この計装で観測できるのはアプリ内のデータ不足・処理間隔・待ち・CPAL error。遅れが観測されても可聴 glitch の証明ではなく、無検出でも OS/driver/出力機器以降の音切れを否定しない。検索との時刻一致も因果証明ではない。比較時は同じ再生条件で `--perf-log` を使い、実際に聞こえた途切れの概算時刻と操作を対応付ける。

#### `cat = "gpu_memory"`

`--perf-log` 有効時だけ、動画 native presenter 経路の VRAM 診断として出す。
DXGI (`IDXGIAdapter3::QueryVideoMemoryInfo`) のプロセス単位 local/non-local usage と、
WDDM `GPU Process Memory` performance counter の current process dedicated/shared usage
を併記する。DirectComposition / DWM 経由の accounting は両者でずれることがあるため、
`dxgi_*` と `process_*` は相互検算用として扱う。UI thread から発火する
`native_output_drop` は計測自体のヒッチを避けるため PDH を省略し、`pdh_skipped=true`
を付ける。

| kind | 発火元 | 説明 | 主な extras |
|---|---|---|---|
| `snapshot` | native presenter loop 1Hz | 再生中の定期サンプル | `dxgi_local_current_mib`, `process_dedicated_mib`, `source_epoch`, `source_queue_len`, `present_retire_len`, `shared_texture_cache_len`, `retired_video_surfaces_len` |
| `switch_source_begin` | `SwitchSource` 受信直後 | 旧 source queue / retire を drain する前 | 同上 |
| `switch_source_after_clear` | `SwitchSource` 中 | queue drain + completed retire 解放 + `shared_texture_cache.clear()` 後 | 同上 |
| `switch_source_attached` | `SwitchSource` 中 | 新 source を presenter に接続した直後 | 同上 |
| `deferred` | `SwitchSource` 後 | 切替 250ms / 1s / 3s 後の遅延解放確認 | `reason=switch_source_250ms` 等、同上 |
| `video_surface_swap` | `NativeRenderCore::present_with_surface_swap` | 動画解像度変更で swap chain を差し替えた直後 | `surface_width`, `surface_height`, `retired_video_surfaces_len` |
| `native_output_drop` / `native_output_drop_join` | `NativeVideoOutput::drop` | detached join 型 shutdown が完了しているかの確認 | `join_ok` (join 後のみ), `pdh_skipped` |
| `idxgi_trim_invoked` | D3D11VA decoder teardown | `--perf-log` 測定時だけ `IDXGIDevice3::Trim()` を呼んだ直後 | `trim_ok`, `trim_error`, `tracking_ref_released`, `estimated_pool_mib`, `pdh_skipped=true` |
| `gpu_idle_pools_release` | 共有 GPU の利用終了から 5 分 / タスクトレイ格納時 | `GpuVideoDevice::release_unused(reason)` で未使用の面と processor cache を解放し `Flush` した結果 | `reason=idle_5min/tray`, `shared_before_len`, `shared_after_len`, `shared_released_slots`, `shared_released_mib`, `processor_cache_cleared`, `remaining_in_use` |

`video.shared_output_pool_grow` / `video.shared_output_pool_evict` には
`pool_in_use`, `pool_estimated_bytes`, `pool_estimated_mib` も載せる。これは
`shared_output_pool` 自体の見積もり量であり、D3D11 driver / WDDM が内部で保持する
allocator cache までは含まない。

#### `cat = "d3d11va_hwframes"`

`--perf-log` 有効時だけ、D3D11VA decoder が実際に使った FFmpeg
`AVHWFramesContext` を観測する。FFmpeg が `hw_device_ctx` から内部生成する
frames context は直接所有していないため、free callback の差し替えは行わず、届いた
`AVFrame.hw_frames_ctx` と decoder teardown 直前の `AVCodecContext.hw_frames_ctx` を読む。
`hw_frames_ctx_ref` は `AVBufferRef*`、`hw_frames_ctx` はその `data` が指す実体
`AVHWFramesContext*`。dedup は実体 pointer 側で行う。

| kind | 発火元 | 説明 | 主な extras |
|---|---|---|---|
| `observed` | D3D11VA frame の初回受信 | 新しい `AVHWFramesContext*` を初めて見た時 | `hw_frames_ctx_ref`, `hw_frames_ctx`, `ref_count`, `initial_pool_size`, `format`, `sw_format`, `width`, `height`, `estimated_pool_mib` |
| `teardown_begin` | video decode thread 終了直前 | `AVCodecContext` / `HwDevice` を明示 drop する直前 | 同上, `hw_device_present`, `observed_hw_frames_ctx_count` |

`estimated_pool_mib` は `initial_pool_size × width × height × sw_format` からの理論下限で、
D3D11 driver の alignment / tiling による上乗せは含まない。teardown 前後は
`gpu_memory.d3d11va_decoder_teardown` で DXGI-only snapshot を出し、
`before_video_decoder_drop` → `after_video_decoder_drop_before_hw_device_drop` →
`after_video_decoder_and_hw_device_drop_before_tracking_ref_drop` →
`after_hw_frames_tracking_ref_drop` の 4 点で usage が戻るかを確認する。
drop 後の refcount を安全に読むため、teardown 計測中だけ観測用 `AVBufferRef` を 1 本保持する。
この間の `ref_count` には観測用参照が含まれるため、`ref_count_excluding_tracking_ref` も併記する。
`tracking_ref_held=true` は「この snapshot 時点で観測用参照を保持中」、
`tracking_ref_released=true` は「直前に観測用参照を drop 済み」を表す。teardown の
VRAM snapshot は PDH ノイズを避けるため DXGI-only (`pdh_skipped=true`) で出す。
`--perf-log` 測定時は stage 4 の直後に `IDXGIDevice3::Trim()` を実験的に呼び、
`gpu_memory.idxgi_trim_invoked` で直後の DXGI usage を記録する。通常起動では呼ばない。

#### `cat = "hwframes_pool"`

`GpuVideoDevice` は D3D11VA の `AVHWFramesContext` を bounded LRU で保持し、
同じ coded dimensions / pixel format / pool size / D3D11 bind flags の動画へ fast-swap するときは
FFmpeg に初期化済み context の `av_buffer_ref()` を渡す。これは NVIDIA D3D11 driver が
短時間の hwframes pool 作成/破棄を local VRAM で即時再利用しない挙動を避けるための
再利用キャッシュで、上限は 6 entries または推定 512 MiB。推定値は
`estimated_pool_mib` と同じ理論下限であり、driver alignment 分は含まない。
cached frames context は作成時に使った `AVHWDeviceContext` への参照も保持するため、
cache eviction または `GpuVideoDevice` drop までその FFmpeg device context は生存する。
これは意図した参照保持で、eviction 時の `av_buffer_unref()` で解放される。将来
D3D11 device-lost recovery を実装する場合は、device を差し替える前に
`hwframes_pool` を clear する必要がある。

2026-06-05 追記: SD インターレース H.264 (`field_order=TT/BB/TB/BT`,
`coded <= 720x576`) で、FFmpeg が返す共有 `AVHWFramesContext.initial_pool_size=17`
のまま固定 pool を初期化すると、80 frame 前後で `Static surface pool size exceeded`
→ `AVERROR_INVALIDDATA` になる実機ケースがある。FFmpeg-owned D3D11VA device と SW decode
は同じファイルで成功するため、ファイル破損やインターレース一般の非対応ではなく、
mIV が shared device 用に明示設定する static hwframes pool の容量不足として扱う。
利用者環境で未報告の再生失敗を避けるため、shared D3D11VA 経路では codec / 解像度 /
field order を限定せず、`avcodec_get_hw_frames_parameters()` が返した
`initial_pool_size` を `max(initial_pool_size * 2, 32)` へ引き上げてから
`av_hwframe_ctx_init()` する。これにより今回の実機ケースは `17→34` になる。
4K 10bit P010 の理論下限では `17→34` が約 403 MiB → 約 807 MiB で、
増加分は再生可否の確実性を優先できる範囲と判断する。FFmpeg-owned D3D11VA device と
SW decode の経路はこの pool 調整の対象外。

| kind | 発火元 | 説明 | 主な extras |
|---|---|---|---|
| `acquire` | FFmpeg `get_format` callback | D3D11VA hwframes context の cache hit/miss | `result=hit/miss/...`, `coded_w`, `coded_h`, `format`, `sw_format`, `initial_pool_size`, `bind_flags`, `misc_flags`, `estimated_pool_mib`, `pool_entries_before/after`, `pool_total_mib_before/after`, `cache_ref_count` |
| `evict` | cache capacity / device drop / 5 分の解放 / tray hide | LRU eviction または明示 clear | `reason=capacity/stale_ref/gpu_video_device_drop/idle_5min/tray`, key fields, `pool_entries_before`, `pool_total_mib_before` |
| `attach_fallback` | FFmpeg `get_format` callback | cache 経路で ctx を渡せず FFmpeg 自動生成へ戻した | `error` |
| `pool_size_adjusted` | FFmpeg `get_format` callback | shared hwframes pool を `max(initial*2,32)` へ拡張 | `before`, `after` |

`cache_ref_count` は event emit 時点の cached `AVBufferRef` refcount。通常は
cache 自身の 1 本 + decoder に渡した 1 本で `2` になる。`2` より大きい値が継続する場合は、
古い decoder が長く生存している、または同時 decoder が重なっている可能性を見る。

### Norm ボタン関連の判定

通常 seek と Norm toggle のオーディオパス比較 (= 2026-05-11 修正後):

| 経路 | seek_serial bump | engine flush | clear_audio_output_buffer |
|---|---|---|---|
| 通常 seek | ✓ | ✓ (`handle_seek_request`) | ✓ |
| Norm toggle | ✗ | ✗ | ✗ (= 2026-05-11 削除、上の「既知の症状 (修正済)」節参照) |

Norm の gain は player の `NormalizeGainTable` が音声 stream ごとに保持する。pump は
`AudioFrame.stream_index` で値を選び、`Gain` の変更を同一トラック内では dB 空間で
4 秒 ramp する。トラック境界、`Pending` 解決後の最初の frame、preroll suspension
解除直後は snap する。Norm の gain 変更で `processed` / `raw_pending` /
`audio_tx_queued` を clear しない。既存 `processed` の最大 ~100ms は旧 gain で
鳴り続けるが、A/V offset は連続性を保つ。

Norm ON の open / source-swap では表の既定値を最初から `Pending` にする。
`VideoInfo.opened_audio_stream_index` を受け取った後、App が読み取り専用 DB 接続を持つ
worker でそのトラックの測定値を引く。pump は該当トラックの raw frame を保持し、
解決前に unity gain で processed にしない。別トラックの frame は流れる。
`Pending` が raw の先頭を塞ぐ間は EOF でも `BufferReady` を出さない。
lookup の完了通知は開始元の `ViewerContextId` に振り分け、所有 context が mount
された poll でのみ取り出す。ファイル path・stream と player の table epoch / request
が一致する場合だけ適用する。一覧再配置で `fs_idx` が変わった場合はその identity から
現在の index を求める。context が閉じられた通知は破棄する。
測定値は `audio_normalize_track` に保存し、旧 `audio_normalize` の行は既定トラック
についてのみ後方互換として読む。open 時の同期 lookup と autoplay の一時 false は廃止した。

§1.1377 段 1 では確定測定の LRA (LU) と復号サンプル数による音声長を、同一キーの
`audio_normalize_range` に基礎行と同じ transaction で保存する。基礎行の `scanned_at` と
一致する幅だけを使い、幅の無い再測定・測定値消去・ファイル変更時の無効化では幅の行も消す。
旧 DB の読み取り専用接続でこの表が無ければ幅なしとして扱う。仮ゲインに幅は付かない。

幅なしの確定ゲインを補う `range_fill` は App 全体で 1 件の仕事で、`PlaybackPreparation` と独立。
通常の測定を優先し、poll における開始条件が満たされた時だけ worker が自身の DB 接続で
幅を取得・条件付き保存する。基礎行が変わっていれば保存しない。結果は開始元の context が
現在の曲・トラック・表の世代・`scanned_at` を照合してトラック表に添える。
失敗の印も同じ player のトラック表に保持する。ゲイン・再生・表示の変更は行わない。
段 2 では App の共有の `NormalizeBoostLevel` を読み、各 player の `AvClock` に同じ値を渡す。
共有値は設定 `audio_normalize_boost_level` (0〜100、初期値 0) の写しで、変更時と `service_app_logic` で写す。正本は設定だけ。各トラックのゲイン・幅・音声長・ピークを同じ表の読み取りで取得する。
持ち上げは 60 秒以上の測定かつ幅 5 LU 超で有効になり、量は最大 16 dB に制限する。
遅い段と速い段はそれぞれ floor(0.005 × rate) フレームを先読みし、単調キューでピーク比を求める。
合計の固定遅延を常に PDC に含め、混ぜ具合 0 では遅延後の元のサンプルをそのまま出力する。
ローカルの再生開始閾値は従来の 100 ms からこの実遅延を引き、伸縮器が実際に使用している速度 s が 1.0x 以外なら入口遅延 I ÷ s も引く (§1.1438 B)。下限は 20 ms とし、伸縮の端数持ち越しと先頭の切り詰めの丸めを合わせて 2 フレームの余裕を持って比較する。1.0x の閾値は従来の 90 ms となる。
先頭の切り詰め量は世代の最初に残っている後続 DSP の遅延からフレーム数で決め、以後は残数を数える。遅延の合計・速度の変化、または予想時刻から 2 出力フレーム（速度換算）を超える入力の空きがある時だけ決め直す。許容範囲内の空きが続く間は予想時刻に塊の長さを足して進め、決め直した時にだけ実際の時刻を基準にする。伸縮器が自分で捨てた分はその時刻の補正に反映済みとなる。
Remote は配信開始時の Boost 値を写し、世代ごとのゲイン・幅・ピークの DB 読み込みを共用する。

Norm 全体 OFF は main・F12・ParkedLive を含む各 viewer context の player 表を
unity に reset し、全 request を epoch で失効させる。全体 ON では操作中の player の
既存の同期 lookup / scan 経路を保ち、他の context と player は Pending に reset して
所有 context から非同期 lookup を始める。再 ON と通常の poll は open 時の stream
ではなく、現在の `applied` と、切り替えが未確定なら `desired` のうち未解決の
トラックを lookup 対象にする。同じトラックの実行中 request は再起動しない。

グローバル Norm が ON で選択トラックの測定値が無い動画は、lookup 完了後、open / source swap /
seek / play toggle 等で `VideoPlayer::intent_playing()` が true になった時点で自動スキャンを
開始する。判定は `maybe_start_normalize_scan_for_play_intent` に集約し、
`OnUnmeasured` / fullscreen 中 / 同一対象のスキャン未実行 / auto-scan 抑止なし、の条件を満たす場合だけ
`start_normalize_scan` へ進む。
トラック選択の `desired` と `applied` が一致する確定状態だけを自動スキャン対象にする。
切り替え中の旧トラックには再起動せず、新トラックが applied になった poll で
旧トラックのブロッキング scan が残っていれば cancel して preroll suspension を解く。
スキャン開始時の再開可否も `is_playing()` ではなく
`intent_playing()` を保存するため、Loading / Buffering 中の autoplay でも scan 完了後に再生を
正しく再開できる。ユーザーキャンセルや scan 失敗後は所有 context の fs_idx・path・stream 単位で
自動再発火を抑止する。別 context に scan を譲った時も、測定対象が適用中の stream と一致し、
再生中だった場合 (`was_playing` または復帰前の `intent_playing()`) は同じ抑止を行う。
動画・音楽とも、小窓の「測定する」(`measure_normalize_current_track`) で再試行できる。
対象は押した時に実際に聴こえているトラックで、状態の判定と開始に同じキーを使う。別 context へ譲った時に
一時停止中で仮 gain 未適用だった対象は、次回再生時の自動 scan を許可する。同 fs_idx への新規
open / source swap、fullscreen 終了、または全体 OFF で解除する。

未測定かつ open/source-swap 時点で autoplay する動画は、worker lookup の結果を
受け取った時に既存の deferred-play scan 経路へ渡す。scan の suspension を立ててから
その stream を `Gain(1.0)` に解決する。この経路では `PlaybackPreparation.resume_owed=true`
を保持する。長尺動画では scanner が
`PROVISIONAL_SCAN_AFTER_SECS` (= 10 分) に到達した時点で `Provisional` を返し、App は
仮 gain を DB 保存せず現在 player へ適用して再生 intent と `audio_preroll_suspended` を
復帰する。scanner はそのまま継続し、最終 `Done` のみ `audio_normalize.db` に保存して
`OnApplied` へ遷移する。`ProvisionalApplied` 後も `PlaybackPreparation` は残るが、
この段階は確定値待ちのバックグラウンド scan として扱い、キー入力 / seek / deferred-play
経路でモーダル blocker や `audio_preroll_suspended` を再度立てない。確定 gain への差分は
audio-pump の 4 秒 ramp で追従する。
仮 gain 適用前のモーダル段階でも、前後の動画・項目・フォルダへの移動は受け付ける。
音声表示の前後ボタンは既存の移動経路へ合流する。native キーのモーダル gate は dispatch と
同じ優先順位で一度解決した Action を使い、競合した非移動操作を通さない。ただし VST 表示中の
Esc / 音声モード切替による波形ビューへの復帰は従来どおり許可し、scan は継続する。修飾なし Esc も
固定入力として通し、キー割当と重なる場合の既存の dispatch 順を維持する。移動先の非同期解決中は
元動画の scan と仮 gain を維持する。候補なし・失敗・破棄された移動要求では何も取り消さない。
解決中に scan が完了した場合は通常どおり元動画の結果を保存する。移動先の採用時に、元動画を
閉じる所有者 cleanup で scan を cancel して receiver を破棄し、以後に届く旧 worker の結果を
保存・移動先へ適用しない。別窓が所有する scan は変更しない。移動先で測定値が必要なら通常の
open 経路から新しい scan を始める。
scan 中の全操作をモーダルに留める案は移動を待たせるため採らず、移動以外の再生・シーク・編集は
従来のモーダル条件を維持する。専用の再開・巻き戻し状態は設けない。
10 分未満の動画や、10 分時点で loudness がまだ有効でない動画は従来通り確定結果まで待つ。
キャッシュ hit の動画を grid から再開する場合や、停止中の未測定動画をクリック / Enter で
再生する場合も同じ deferred-play scan 経路を使う。
pause 中でも audio-pump は最大 ~100ms の `processed` を旧 gain で先読みできるため、
測定前再生待ちの間は `AvClock::audio_preroll_suspended` を立てて audio-pump の
raw→processed 先読みを一時停止し、旧 gain の `processed` を作らない。cpal callback 側も
同フラグ中は silence を返して buffer を drain しない。scan 完了 / cancel / error 後に
再生 intent を復帰してから解除し、その時点の Norm gain で preroll を再開する。
source-swap / `fs_cache` evict で旧 `VideoPlayer` を drop するときは、同じ fs_idx の
`PlaybackPreparation` も cancel + cleanup する。これを怠ると次動画の deferred scan が
古い準備に阻まれ、`audio_preroll_suspended` が解除されないまま
Buffering に残る。既に同じ動画の仮 gain 適用前 scan が進行中に再生 intent が来た場合は、
`PlaybackPreparation.resume_owed=true` に更新して playback / preroll を抑止したまま
scan 完了または仮 gain 適用後に再開する。仮 gain 適用後のバックグラウンド scan は再生 intent
を再度横取りしない。仮 gain で実際に再生を戻した時点で `resume_owed` を false にして再開の印を使い切る。別動画の scan が残っている場合は現在の再生対象を優先し、古い scan を
cancel して旧対象の再生と preroll を復帰してから、現在動画の scan を開始する。同じ context 内の切り替え、
または旧対象が適用中の stream と異なる場合は UI state を `OnUnmeasured` に戻し、自動 scan の抑止は行わない。別 context への譲渡では、
旧対象が適用中の stream と一致する場合に仮 gain 適用済みの `ProvisionalApplied` を維持し (K2)、
再生中だった旧対象の自動 scan を抑止して測定の取り合いを防ぐ。既存の抑止集合を利用する (K5)。
auto-scan 抑止などで deferred scan を開始できない場合だけ、保険として再生 intent と
preroll suspension を復帰し、未補正でも再生不能にしない。
全体 OFF も in-flight scan を cancel して同じ復帰処理を行う。

§1.1406 段階 1c-1 では `src/app/playback_preparation.rs` の `PlaybackPreparation` が
再生準備を所有し、`finish_preparation` が終了理由による結果の適用、抑止、再生と先読みの解除を
一元的に処理する。準備の持ち主の窓・ファイル・トラックを照合し、進捗板の表示値を導く。
一覧の再配置で番号が移る時は所有窓だけ追随する。仮の値が届いた後は、測定を続けながら
再生を戻す権利を使い切る。停止の要求があった際も権利を消す。終了後に残る player の
先読み停止は権利の有無にかかわらず解除する。Remote 開始では測定を終了し、先読みを
解除して再生を戻さない。割り当ての Norm 切り替え操作では進捗板を表示中でも OFF を許可する (K1)。
ON と操作スクリプトは従来のモーダル規則に従う。

修正前の旧仕様 (= Norm でも `clear_audio_output_buffer` を呼んでいた頃) は、
`raw_pending` 5 秒分を捨てて audio audible PTS が clock から 5 秒先行し、
`analyze_perf.py av_drift` で `norm_apply_begin → buffer_clear → underrun_begin/end →
audio_pts_jump` の連鎖と、累積的に成長する負値 `A/V offset` として観測されていた。


### §1.351 測定中の移動を既存HUDへ集約（2026-10-08）

**利用者決定 Q1（2026-10-08）**: scan中だけ既存native HUDの配置優先順を変更し、
操作不能の非移動コントロールより同じ↑↓を優先する。通常再生のcompactionは維持する。
この測定専用の配置条件は、2026-10-09の複数トラック実機指摘に対する利用者指示で更新した。
現在は通常 / 測定共通の単一配置ownerが↑↓と「音声 N」を残し、省略項目・位置は変えない。
[現行の優先順・既存操作ownerの保持](#複数トラックと狭いnative動画hud2026-10-09)を参照。
専用の表示bool、進捗パネル内の代替ボタン、別のnavigation ownerは追加しない。

**利用者決定 Q2（2026-10-08）**: 音声専用VST shellの既存ナビ制限とEsc離脱は維持する。
NavigateItemは既存allow-listで棄却、↑↓キーもMusicVstShell gateで拒否される。
Escはscan取消より先にshellを離脱し、scanは継続する。×の取消は通る。
動画の音声モードVST hostとは別の既存制限で、今回許可を広げない。

通常native動画の狭幅HUDはscan中、操作不能の頭出し・再生・ループ・連続を省略し、
同じHUDの↑↓を左端へ置く。640ptでも右の縮小クラスタと重ならない。
通常再生は従来のFull / NoCapture / NoMarkers / NoFileNav / Minimalのまま。
進捗パネルは取消×だけを持ち、前後移動の描画・click producerは既存HUDの共通描画へ一本化する。
モーダルの入力遮断は、このフレームでHUDが描く↑↓の矩形だけを除外する。
矩形を保持する専用状態は追加せず、描画側から値として渡す。

scan自体はHUDを強制表示しない。通常の下端220pt hover・touch latch・実効bottom lockで呼び出す。
§1.344のF11抑制はlock理由だけを外すのでhover / touchは残る。
HUDが隠れている間は進捗パネルだけを表示し、代替ナビボタンは出さない。
tile / navigation previewは従来どおり通常chromeを隠す。遷移中の表示・操作ownerは変更しない。

通常動画の↑↓キーは既存VideoPrevFile / VideoNextFileのkeymap入口とscan gateから
navigate_native_video_fullscreenへ通る。HUDも既存NavigateItemへ通る。
egui音楽のHUD・↑↓キーはmusic_navigate_fileへ集約する。
TextEdit / IME / bookmarkモーダルの既存guard、wheelナビ、取消× / Escの既存ownerは保持する。

簡素化検討: scan中の全操作停止は利用者が選んだ移動継続を失うため採らない。
既存HUDと移動ownerへ集約し、scan表示状態から配置を導出する。
独立した表示状態・代替producer・新しいnavigation寿命は設けない。
検証は実CPU overlayの描画・入力を通し、640ptでの矢印の可視性・単一command・
他操作の遮断、隠れたHUDのedge / touch reveal、通常再生の省略、取消を固定する。
音声側の実HUD入力と既存navigation owner・キーgate・VST shellの制限もhandler回帰で確認する。

**利用者決定 Q3（2026-10-08、推奨案採用）**: scan中、下部HUDの描画矩形への
native HUD Touch Startで既存touch latchをONにし、同じHUDを指を離した後も表示する。
描画と同じseek_geometry.normal_bar_rectとnative_posの変換を使い、
全面modal入力領域や220ptのhover帯全体をラッチ対象にはしない。
modalの他の場所、scan外、tile / navigation previewの非表示chromeには適用しない。
新規表示bool・代替ボタン・別navigation ownerは設けず、既存show_chromeを呼ぶ。
以後の解除・source-swap等は既存touch latchの寿命に従い、scan終了用の保存・復元状態は作らない。

原因確認: scan中は全面HUD入力領域からTouchがwidget passthroughへ入りToggleChromeを作らず、
touch EndのPointerGoneでHUDが隠れていた。raw lockを変更せず、
明示的なHUD touchを既存touch表示ownerへ接続してrelease frameの描画とclickを維持する。
実CPU draw / native input / touch End / PointerGoneを通る失敗回帰を修正し、
HUD外のtouchではラッチしないこと、F11抑制中のHUD↑↓と取消も検査する。

検証（2026-10-08）: Q3の変更前red（終了101）と、640pt HUD矢印欠落の変更前redを確認済み。
対象はHEAD `bde36de42` 上の§1.351未コミット差分。焦点は新規7件と既存key gate / navigationの5件が成功。
`cargo test -p mimageviewer --lib` は10,972成功・52 ignored・失敗0（通常feature、終了0）。
`cargo test -p mimageviewer --test ui_snapshot` は追加2枚を含む111件成功。
`cargo fmt --check`、glyph lint（危険glyph 0）、通常 / portable core checkは終了0。
ログは `target/E-1351-{focused,existing-key-gates,existing-navigation,full-lib,snapshot,check,portable-check,glyph}.log`。
未決質問はない。製品起動・commitは行っておらず、実機確認は未実施。
検証用build `scripts/build-dev.ps1 -PreserveRuntime` は終了0。
通常featureのcore / remote / EPUB PDF workerを `target/dev-runtime/` に作成し、
PE依存確認も成功（runtime=4 / pe=3）。native build競合の待機後、core buildは3分13秒で完了した。
検証用バイナリは起動していない。

実機確認は未測定の動画 / 音声を複数用意し、次を行う。

1. 640pt程度の動画窓でscanを開始し、進捗パネルは取消×だけで、HUD↑↓と↑↓キーが移動できることを確認する。seek / 再生 / 音量は操作できない。
2. F11でbottom lockとその抑制をONにし、ポインタを下端から離す。edge hoverでHUDを呼び出せること、下部HUDへのtouch後は指を離してもHUDが残り、その↑↓を押せることを確認する。
3. 音楽ビューでもHUD↑↓のmouse / touchと↑↓キーが移動でき、他操作は遮断されることを確認する。通常ビューの× / Escはscan取消として働く。
4. 音声専用VST shellでは↑↓が移動せず、Escは音楽ビューへ戻ってscanを継続することを確認する。取消は×を使う。
5. scan完了 / 取消後は通常の狭幅compactionへ戻り、広幅の矢印位置も従来どおりであることを確認する。

#### §1.351 実装レビュー追補: 狭い音楽HUDの入力所有

独立実装レビューのP2をsource inspectionで確認。360ptの音楽HUDでは↑↓の矩形
（x=162–190 / 198–226）を、後から登録する音量フェーダー（x=124–268）が覆っていた。
modal中もshared volume / speed helperを入力可能なUIへ登録しており、変更intentを
捨てるだけではarrow hitの所有が一致しなかった。F12には640ptの最小幅を追加しない。

修正は既存scan ownerから導出する入力責務に限定する。非操作のvolume / speed UIを
disabledとして登録し、通常と同じHUD↑↓のproducerをscan overlay描画後へ移す。
その矢印矩形に背景を描いて重なる非操作部品を覆い、描画順・hit順を一致させる。
HUD矢印・shieldの穴は同じmusic_file_navigation_rects、volumeは同じrect helperから導出する。
既存music_navigate_file・widget IDを再利用し、矢印を二重登録しない。
新規の表示bool・代替dialogボタン・navigation owner・window幅制限は追加しない。
通常再生の配置、native動画のcompaction、音声専用VST shell制限とEscは維持する。

実HUDのclick / touch回帰を360pt / 400pt（volume重なり）と548pt（speed重なり）で追加。
ownerが一度だけ移動を受け、scanが保持され、volume / speedがdisabledかつ矢印が
modalより後に描画され、穴の外のvolume dragは遮断されることを検査する。
既存640pt・native / F11 touch・shell回帰は保持する。snapshotはAppを丸ごと構築せず、
同じvolume helper・HUD矢印producer・progress描画を使い、360ptの重なりも固定する。
追加の永続stateを作らず登録責務だけで競合を除去する簡素化を採用した。

検証（2026-10-09）: 変更前は実HUDの360pt click / touchの2件が
「music_navigate_fileへ到達せずinput_seqが増えない」で失敗（終了101）。
修正後はnormalize_hud_navigationの9件（既存7件と新規2件）が成功（終了0）。
snapshotは更新2件を確認し、新規360ptの1枚を含む112件すべて成功
（`cargo test -p mimageviewer --test ui_snapshot -- --test-threads=1`、終了0）。
通常の並列snapshot実行はSTATUS_ACCESS_VIOLATIONで途中終了したため成功扱いにせず、
1 threadで全件を再実行した。更新した2枚は目視確認済み。
fmt / glyph lint（危険glyph 0）、通常 / portable core checkはすべて終了0。
`cargo test -p mimageviewer --lib` は10,974成功・52 ignored・失敗0（終了0、905.94秒）。
`scripts/build-dev.ps1 -PreserveRuntime` は終了0。通常featureのcore / remote / EPUB PDF workerを
`target/dev-runtime/`へ作成し、PE依存確認も成功（runtime=4 / pe=3、core buildは2分25秒）。
本追補で製品起動・commitは行っていない。未決質問はなく、実機確認は未実施。
ログは `target/E-1351-fix-{red,focused,full-lib,snapshot-update,snapshot,snapshot-serial,check,portable-check,fmt,glyph}.log`。
build記録は `target/E-1351-fix-build-dev.log`。
実機確認では音楽ビューをF12にし、幅360pt / 400pt程度で測定中の↑↓をclick / touchする。
一度ずつ項目移動でき、音量・速度・seekは操作できず、× / Escで取消できることを確認する。

#### §1.351 実機・再レビュー追補: 音楽HUDの配置と表示対象

**2026-10-09利用者決定（§1.357 fix2）**: egui音楽の測定専用省略順は廃止し、通常再生と
同じ項目・位置・共通row描画を使う。測定中は操作可否と矢印の強調だけを変更し、
同じ矩形からshieldの穴を導出する。[現行契約と回帰](music-integration-plan.md#1357-通常再生も含む音楽下段hudの幅対応2026-10-09)。
以下の初回追補は経緯の記録。native動画のQ1優先配置、VST shell制限、取消・navigation ownerは変更しない。

利用者の2026-10-09実機画像で、測定中の音楽HUD↑↓が時間表示に重なることを確認。
独立再レビューP3の、マウント中の別contextの測定により非操作ParkedLiveの矢印が消える
経路も確認した。配置と表示対象の所有境界を修正する。仕様・省略順・簡素化の検討は
[音楽HUDの追補](music-integration-plan.md#1351-測定中の移動を音楽hudへ集約2026-10-08)を正本とする。
native動画、VST shellの既存制限、keymap、取消と既存navigation ownerは変更しない。

修正前の実HUD回帰は640ptで時間galleyと矢印の交差により失敗（終了101）。
ParkedLiveの実描画回帰も、同じidxの操作側scan開始後に矢印widgetが消えて失敗（終了101）。
修正後の回帰ではcontext registryに窓Aを実際に登録し、非測定A / 測定Bの同じidxについて
scan開始前・中・終了後を通す。実HUDのmouse / touch、時間・全controlの非交差、
全幅の配置検査、同じrow rendererのsnapshotを追加・拡張する。

実機手順: 同じ曲を音楽ビューで測定し、以前の約1000px窓とF12の360 / 400pt相当の窓で
↑↓と時間が重ならず、↑↓をclick / touchすると一度だけ移動することを確認する。
非操作の音量・速度・seekは動かず、× / Escで測定を取り消せることを確認する。
非測定の音楽窓Aを残して窓Bで測定を開始し、Aの矢印表示が変わらないことも確認する。
通常再生、1.352の全幅HUD、1.344のF11抑制とnative動画の既確認配置は保持する。
検証（2026-10-09、HEAD `d648a5d54` 上の修正差分）:
`--lib normalize_hud_navigation` は12件、`--lib music_full_width_hud` は9件成功
（2つの焦点suiteには重複あり、終了0）。`cargo test -p mimageviewer --lib` は
10,977成功・52 ignored・失敗0（終了0、1019.21秒）。
`--test ui_snapshot -- --test-threads=1` は114件成功（終了0、114.23秒）。
前回確認済みの並列AVを避けて今回は最初から1 threadを使用し、並列版の再試行はしていない。
更新・追加した1000 / 640 / 400 / 360ptの4枚は目視確認済み。
fmt / glyph lint（危険glyph 0）、通常 / portable core checkはすべて終了0。
`scripts/build-dev.ps1 -PreserveRuntime` は終了0。通常featureのcore / remote / EPUB PDF workerを
`target/dev-runtime/`へ作成し、PE依存確認も成功（runtime=4 / pe=3、core buildは3分26秒）。
build記録は `target/E-1351-fix2-build-dev.log`。
ログは `target/E-1351-fix2-{red-layout,red-context,focused,focused-music,full-lib,snapshot-update,snapshot,check,portable-check,fmt,glyph}.log`。
製品起動・commitは行っていない。実機での修正後確認は利用者へ引き継ぐ。

#### §1.351 再レビュー追補: 極小幅の矢印描画

2026-10-09のP3を確認。音楽scan rowは矢印矩形を縮めるが、共通アイコンは幅12pt固定で
描画clipが矩形に揃っていなかった。scan中だけ同じ入力矩形をPainterのclipへ渡し、
背景・三角・軸線が隣のslotへはみ出さないようにした。
[音楽HUDのclip契約](music-integration-plan.md#1351-測定中の移動を音楽hudへ集約2026-10-08)に記録。
通常再生、配置・入力owner、native動画、detached述語 / viewport経路は変更しない。

検証（HEAD `b6809decd` 上のfix3差分、2026-10-09）:
実scan HUDの三角・軸線を検査する回帰は、修正前に1pt幅の出力clipが入力矩形を超えて失敗
（終了101、`target/E-1351-fix3-red.log`）。修正後は1 / 2 / 5 / 10 / 16 / 24 / 40 / 80 / 2000ptで成功。
`--lib normalize_hud_navigation` は13件成功。全libは10,978成功・52 ignored・失敗0
（終了0、826.67秒）。`--test ui_snapshot -- --test-threads=1` は115件成功
（終了0、86.71秒）。追加10pt画像は目視と描画ピクセルを確認し、矢印間に空きがある。
既存の音楽HUD 4枚は変更なし。fmt / glyph lint（危険glyph 0）/ 通常・portable core checkは終了0。
`scripts/build-dev.ps1 -PreserveRuntime` は終了0。通常featureのcore（1分56秒）・remote・
EPUB PDF workerを作成し、PE確認も成功（runtime=4 / pe=3）。製品は起動していない。
ログは `target/E-1351-fix3-{red,focused,full-lib,fmt,glyph,check,portable-check,snapshot-update,snapshot,build-dev}.log`。
手動確認は音楽の測定中にF12窓を縮め、↑↓が互いにはみ出さずclick / touchで一度だけ移動すること、
取消× / Escと通常再生のHUD表示・操作が維持されること。1.342文書は変更せず、commitは行っていない。

### P キー perf overlay 拡張

フルスクリーン再生中に P キーで開く既存の perf overlay (`src/video/native_presenter/
overlay_draw.rs::draw_native_perf_overlay`) には:

- ヘッダ 2 行目右端: `A/V {offset_ms}` (固定幅 monospace、桁ぶれなし。色: |offset|<100ms
  灰 / <500ms 橙 / >=500ms 赤)。通常再生中の数十 ms 級の揺れは灰色のままにする。
  audio inactive または seek 直後など offset 未確定時は
  `vid {drift_ms}` (= 旧 av_drift にフォールバック)
- ヘッダ 2 行目: `lead {audio_lead_ms}` (audio が master clock から先行している量、
  通常グレー、|lead|>=50ms で橙)。audio inactive 時は表示しない
- ヘッダ 2 行目: audio active かつ `audio_underrun_active == true` のとき赤 `UNDERRUN`
  (絵文字は使わない、CLAUDE.md「UI 文字列の Unicode グリフ選定ルール」遵守)
- ヘッダ 1 行目: `native {fps}` は graph と同じ直近約 6 秒の visible sample から、
  `interval_ms` の平均で計算する。停止中など sample が無い時間は分母に入れない。
- グラフ rect 内: A/V offset をシアン (alpha=200)、Y 軸スケール ±200ms 中心、0ms
  ラインを点線で描画。Norm clear バグ時の `-5000ms` 級 (= 映像が音声より秒オーダーで
  遅れる方向、`offset = video − audio` で負値) は下端で saturate して「異常」のサインとして
  読める。逆向き (= 映像が音声より進む `+` 方向) も同じく上端 saturate
- グラフ rect 内: 青い折れ線は present 間隔 (`interval_ms`) のブレを表す。frame interval
  の長短だけでは赤縦線を出さない。
- グラフ rect 内: 赤縦線は `late_drop` が増えた sample のみ (= 古い frame を表示前に捨てた
  タイミング) に出す。`drop` カウンタと視覚 marker の意味を揃える。
- グラフ rect 内: audio active 時の underrun 区間に橙背景帯。audio 側の警告は赤縦線とは分ける。

**リセット規約**: perf 履歴 (`perf_history` / `perf_pause_gap_pending` / `perf_latest`) は
以下のタイミングで明示的にクリアする。median ベースの Y 軸スケールが旧サンプルを引きずって
新ソース投入後に遅れて再スケールする (= ユーザー体感「動画切替後しばらくしてグラフ形状が
突然変わる」) のを防ぐため。

- **`SwitchSource` ハンドラ** (`video/mod.rs`): 動画ソース切替時。同尺の別動画や同じ動画
  ループ復帰でも確実に発火させたいので、`update_video_state` の `duration_changed` 経由
  ではなく `presenter.reset_overlay_perf()` を SwitchSource ハンドラから直接呼ぶ。
  既存の `set_overlay_metadata(None)` / `set_overlay_timeline_markers(Vec::new())` などと
  同列のリセット群として扱う。
- **`update_video_state` の `speed_changed` 経由** (`native_presenter/render_core.rs`):
  再生速度変更時。`source_delta_ms / playback_speed` で導出する `effective_interval_ms` が
  変わるので、旧速度ベースのサンプルを混ぜると median が誤った値になる。こちらは
  `perf_history.clear()` を直接書いている既存経路 (= SwitchSource ではないので別経路として
  必要)。

### 検証手順 (修正後の正常動作確認)

1. `cargo build --release` → `target/release/mimageviewer.exe --perf-log` で起動
2. 動画フォルダで動画をフルスクリーン再生 → P キーで perf overlay
3. **シナリオ A (連続再生 5 分)**: A/V シアン線が 0ms 中心で安定、underrun 帯なし、
   ヘッダ "A/V" が灰色のままなら正常
4. **シナリオ B (Norm 操作 5 回 ON/OFF)** — 修正後の期待動作:
   - A/V offset がほぼ動かない (= ±数十 ms に収まる、±5000ms 級にならない)
   - audio lead もほぼ動かない (= 0 近辺、+5000ms 級にならない)
   - **`audio_out.buffer_clear` event が出ない** (= Norm では呼ばなくなったため。
     出ているなら別経路 (seek / shutdown / fast-swap) からの clear で、Norm 起源ではない)
   - **`audio_pts_jump` event が大量に出ない** (= 5000ms 級の requested_delta が
     連続で出ているなら修正前の挙動。修正後は出ないはず)
   - underrun 帯 (橙) は短時間 (~10ms 単位) なら無害、それ以上連続するなら別問題
5. `python scripts/analyze_perf.py %APPDATA%/mimageviewer/logs/v2/perf_events.jsonl
   av_drift [--plot]` で:
   - 主判定: **A/V offset の `|max|` が 100ms 未満であること**
   - `audio_pts_jump` の件数が低い (= 通常時の wall-rate cap 起因の小さい jump のみ。
     5000ms 級の requested_delta が出ていなければ OK)
   - `Norm 操作` 一覧と `audio_out.buffer_clear` 一覧を見比べて、Norm 直後に
     buffer_clear がペアになっていないことを確認

### 検証手順 (修正前の症状を再現する場合)

過去の perf-log と比較するときは、修正前の旧ビルドで Norm を toggle した時の動作
は以下の通り (= 2026-05-10 のログで観測した症状):

- A/V offset が toggle 毎に約 −5000ms ずつ累積 (= 最終的に −20000ms 級)
- audio_pts_jump が `requested_delta=+5128ms applied=+0.2ms [CAP]` を毎 callback で
  emit (= 1 秒間に数十〜100 件)
- `norm_apply_begin → buffer_clear → underrun_begin/end → audio_pts_jump` が時系列で連鎖
- video pacing (= 旧 `av_drift`) は 0 近辺で変化なし (= バグ検出ができない指標だった)

---

## 抽象化の現状と既知の負債

### 現行評価 (2026-07-26 コード確認)

層の境界は維持されているが、単なるファイル分割だけでは閉じない ownership 負債もある。
行数は本節で固定せず、監査時点の snapshot は
[v2.8.1 video 監査](review-v2.8.1/s4-video.md) に分離する。

| 領域 | 現況 | 主な負債 / 次の境界 |
| --- | --- | --- |
| `engine/` | typed state / readiness / master clock を実装済み | `EngineActor` は `Arc<Mutex<_>>` を UI tick が駆動し、`AvClock` と actor の clock ownership が並存する。専用 actor thread は現行仕様ではない |
| `decoder.rs` | demux / video / audio の 3 worker、packet/control 分離は安定 | 3 worker の codec、HW、seek、pacing helper が同居し、責務分離点がファイル境界になっていない |
| `video/mod.rs` | `VideoPlayer` API と native output lifecycle の owner | UI tick event drain、output loop、source swap、native presenter orchestration が集中する |
| `native_window_pump` / `native_window_host` / `native_presenter/` | Stage 4 で全 HWND owner/pump と GPU/DComp render を別 thread に分離し、typed channel/reducer、二相 placement switch、typed shutdown/quarantine を production 接続。legacy eframe video path は撤去済み | Stage 5 の VST owner-applied ack/hidden anchor、Stage 6 の source/EOF 全 sequence、overlay state/input policy の細分化は後続負債 |
| `native_window.rs` / `native_touch.rs` | presenter / HUD とも bounded `PT_TOUCH` stream ownership、typed source、共通 recognizer adapter を実装済み。動画の中央タップ HUD toggle、物理的な左右の単発タップ相対シーク、独立した動画初回案内も adapter が所有し、touch event は bounded lossless 経路で運ぶ。シークは chrome latch に触れない | HUD ボタンの target-size 調整は実機判断待ち。main child resize subclass は pump host request/reflow へ接続済み。health watchdog は Stage 7 |
| `gpu_renderer/` | D3D11/FFmpeg interop と unsafe 境界 | 境界は比較的明確。presenter/decoder との resource lifetime は引き続き横断監査が必要 |
| `audio.rs` / `dsp/` | device-rate playback、stretch、chain bridge を統合 | pump、RT callback、VST IPC/back-pressure の ownership が近接し、DSP 側も chain/GUI/persistence/hot path が混在する |

### 2026-05-08 の評価 (historical snapshot)

以下は v0.9.0 リリース直前の所見であり、行数・test 件数・「問題なし」評価を現況として
使わない。後段の分割案も設計履歴として残す。

#### 当時のレイヤ階層評価

| レイヤ | 状態 | 評価 |
|---|---|---|
| `engine/` (state machine + master clock + audio bookkeeping) | ✅ 良好 | Phase 1〜9 の段階的リファクタで責務が綺麗に分離されている。`actor.rs` は state machine の中核として 1873 行あるが、`apply_command` / `handle_decoder_event` / `handle_audio_event` の 3 つに大別され、unit test 9 件が通っている |
| `gpu_renderer/` | ✅ 良好 | `unsafe` を局所化する目的で 5 ファイルに分割され、各ファイルの責務が単一 (D3D11 device / FFmpeg interop / wgpu import / paint) |
| `clock.rs` (`AvClock` facade) | ⚠️ 計画的負債 | 設計上は engine に委譲する薄い facade だが、905 行と肥大。理由は legacy 互換のため `volume` / `muted` / `seek_serial` 等を所有したまま (= EngineActor への完全移行が Phase 5+ 以降に持ち越し)。**新規コードは AvClock を直接呼ばずに EngineActor 経由で書くこと** |
| `native_window.rs` | ✅ 良好 | 単一責務 (Win32 → enum 変換) で 577 行。問題なし |

#### 当時のファイル規模評価

以下のファイル / モジュールはまだ責務が混ざって肥大しており、Phase 10 以降の
リファクタ対象。`native_presenter/` は Tier 1 #2 で描画関数だけ分離済みだが、
残りの core / overlay state 分割は中期課題として扱う。新機能を入れる時に
「ついでに分けられないか」 を検討する、という運用にする。

#### `native_presenter/` — Tier 1 #2 で描画関数を分離済み、残りは中期負債

DirectComposition プレゼンター本体と egui overlay 本体は `mod.rs` に残し、egui の
描画自由関数群は `overlay_draw.rs` に移動済み。今後さらに分けるなら次の粒度が自然:

```
native_presenter/
├── (型定義 ~450 行)        → 現状維持
├── (D3D11 + present ~970 行)→ native_presenter/core.rs (推奨残し)
├── (NativeBlackBackground ~120) → core.rs に同居でよい
├── (NativeEguiOverlay ~1610)→ native_presenter/overlay.rs
├── overlay_draw.rs (描画関数群、現状)
│   ├── perf overlay        → native_presenter/overlay/perf.rs
│   ├── jump panel          → native_presenter/overlay/jump.rs
│   ├── top bar             → native_presenter/overlay/top_bar.rs
│   ├── VST3 panel          → native_presenter/overlay/vst3.rs
│   ├── metadata panel      → native_presenter/overlay/metadata.rs
│   ├── tile overlay        → native_presenter/overlay/tile.rs
│   └── center status / icons → native_presenter/overlay/icons.rs
└── (helper ~1000 行)        → native_presenter/util.rs
```

なぜ元々 1 ファイルだったか: ネイティブプレゼンター実装は短期間で
Phase A〜D を回しながら追加機能 (perf overlay → bookmark 編集 → VST3 panel → tile
mode) を織り込んできたため、機能ごとの drawing fn を追加する場所として
`native_presenter.rs` 末尾が選ばれ続けた。Tier 1 #2 では impl block を割らず、
自由関数だけを移動した。

#### `decoder.rs` (4962 行) — demux + video + audio + HW + probe の同居

3-thread 構成は設計通り (= demux / video decode / audio decode の thread 分離) だが、
それぞれの thread の `run_*` 関数 + その helper 群が 1 ファイルに同居している。
自然な分割:

```
decoder.rs (4962)
├── decoder/mod.rs          # 公開型 (VideoFrame / AudioFrame / VideoInfo) + spawn
├── decoder/demux.rs        # run_decoder + packet send 系 helper (~1100)
├── decoder/video.rs        # run_video_decode + GPU blit path (~1300)
├── decoder/audio.rs        # run_audio_decode + downmix + layout 正規化 (~1100)
├── decoder/hw.rs           # HwDevice / try_init_d3d11va / probe_d3d11va (~600)
└── decoder/codec.rs        # codec 候補解決 / open_video_decoder_with_candidates (~400)
```

GPU blit path (`try_gpu_blit_path` 等) は HW device と一緒に `hw.rs` に入れても良い。

#### `mod.rs` (3445 行) — VideoPlayer + NativeVideoOutput の同居

`VideoPlayer` impl が 1400 行あり、その中の `tick()` メソッドが特に長い (デコーダフレーム
ポーリング / engine event dispatch / audio buffer 会計 / native presenter 呼び出し /
UI texture アップロードがすべて入っている)。さらに同じファイルに `NativeVideoOutput` の
入出力 channel 管理 (~200 行) が同居している。

自然な分割:

```
mod.rs (3445)
├── mod.rs                  # VideoPlayer struct + 公開 API + Drop (~700 行残し)
├── tick.rs                 # VideoPlayer::tick + sub-routines (~1700 行)
└── native_output.rs        # NativeVideoOutput / NativeVideoOutputCommand 系 (~500 行)
```

#### `audio.rs` (1864 行) — pump + cpal callback + VST bridge の同居

`audio-pump` thread (decoder からの AudioFrame 受信 → time stretch → VST3 IPC → ring
buffer push) と cpal RT callback (`fill_output`) と SafetyLimiter が同じファイル。
3 つのスレッドが ring buffer (`AudioBuffer`) を介して連携するため、buffer の所有を
中心に分けるのが自然:

```
audio.rs (1864)
├── audio/mod.rs            # AudioOutput 公開 API + AudioBuffer (~400)
├── audio/pump.rs           # audio-pump thread + VST3 結線 + time stretch (~700)
├── audio/callback.rs       # fill_output + cpal stream + SafetyLimiter (~500)
└── audio/device.rs         # cpal device 列挙 + warmup (~250)
```

#### `dsp/mod.rs` (2102 行) と `upscale/job.rs` (2551 行)

VST3 と offline upscale。これらの分割方針は別ドキュメント
([docs/vst3-integration.md](vst3-integration.md), 後述の offline upscale design) で
扱う。

#### 当時の抽象化境界評価

**結論: 大きな線引きは正しい**。

- `engine/` ↔ `decoder.rs` ↔ `audio.rs` ↔ `gpu_renderer/` ↔ `native_presenter/` の
  境界を分ける方針自体は維持されている。ただし現行の動画表示は native presenter 必須で、
  legacy eframe video path との切替はできない。
- `engine/` 内部の `MasterClock` / `EngineActor` / `AudioBookkeeping` の 3 分割は
  Codex レビューで明示的に推奨された分割で、適切なグラニュラリティ
- `gpu_renderer/` は unsafe 境界としても綺麗 (4 つのモジュールにまたがる D3D11 / D3D12
  / wgpu interop が型レベルで境界を持っている)

**問題なのは「層の中の責務」が太っていること**で、層をまたいだ抽象化リークではない。
将来の Phase 10+ で機械的にファイル分割すれば解消できる範囲の負債。

#### 当時のレビュー運用メモ

video サブシステムは Codex P1〜P3 反映を多数行ってきた経緯がある (=
[docs/video-engine-redesign.md](video-engine-redesign.md) の Phase 9.A〜9.G、Phase 9
後の counter consolidation 等)。今後も `cargo build` と単体テストが通っただけで
「設計上正しい」とは限らないので、新機能や挙動変更を入れたときは

```bash
codex exec --sandbox read-only -o /tmp/codex-video.txt \
  "Review video subsystem changes since <baseline>. Focus on engine state machine
   invariants, decoder pacing, audio buffer accounting, native presenter z-order /
   keyed mutex / fence ordering. Return findings ordered by severity." < /dev/null
```

の形で第二意見を取ることを推奨する (CLAUDE.md「Codex CLI レビュー」節)。

---

## Appendix: Phase 2 撤回理由

> **2026-12-29 訂正**: 下の結論 1・4〜6 のうち、「VSR には MPO が要る」「ドライバが process 単位で選んでいる」は誤り。
> 当時のコードの GUID は末尾を写し間違えており (`…C3C253775E6F`、正しくは `…C3C25375E6F7`)、誤った値でも
> `SetStreamExtension` は成功を返すため気づけなかった。正しい GUID では、窓を持たない自作の試験用プログラムの
> VideoProcessorBlt で絵が変わることを統括が測定した。RTX Video SDK を Maxine VFX SDK と同じものとした記述も誤り。
> 再開は next-release-backlog.md §1.1401。

### 経緯
2026-04 に「NVIDIA コンパネで RTX VSR を『アクティブ』表示にしたい」目標で Phase 2
(DComp overlay 経路) の実装を開始。`docs/archive/video/archive-dcomp-video-overlay.md` (= 撤回後 archived) に
詳細な経過を記録。Phase 2.0/2.1/2.2/2.3 まで段階実装し、各段階で Codex レビューを
受けて P1/P2/P3 を順次解消した。

### 結論
2026-04-29 の調査で以下が判明し、撤回判断:

1. **driver は `CompositionMode = COMPOSED (DWM)`** から抜け出せず、`OVERLAY` (= MPO 経路、
   VSR active の前提) に到達しなかった。`mode=COMPOSED` のまま swap chain は driver UI で
   「アクティブ」表示にならない。
2. ハードウェア (`IDXGIOutput6::CheckHardwareCompositionSupport`) は **windowed=false / fullscreen=true** を返す。
   driver は「画面全体を覆う単一の borderless top-level window」だけを MPO promotion 候補にする。
3. 我々の構造は eframe (winit) のメイン HWND + fullscreen viewport HWND + overlay HWND の **3 つの top-level**
   が共存。Codex 仮説に従い fs viewport を 1x1 縮小 + main HWND をオフスクリーン移動しても
   `mode=COMPOSED` のまま (= DWM の MPO 判定をパスできず)。
4. **Chromium / Firefox 並みの「単一 top-level HWND + DComp visual tree に video swap chain を入れる」
   architecture でないと MPO に乗らない**。これは eframe のマルチビューポート構造を捨てて
   独自 Win32 message pump + 自前 DComp tree を組む大規模変更が必要 = 画像 viewer の
   side feature の動画再生としては overspec。
5. **NVIDIA 公式は VSR を任意のアプリで使えるとは documented していない**。`SetStreamExtension(NVIDIA_VSR_GUID)`
   は Chromium 等がリバースエンジニアリングで発見した未公式拡張で、driver は process 単位で
   gating している可能性が高い (Codex 調査による)。公式の Developer 経路は **RTX Video SDK
   (Maxine VFX SDK)** だが、これは NN model + CUDA runtime 同梱で配布バイナリが数百 MB 級に肥大、
   ライセンス制約 (NVIDIA branding 表示要件等) もあり、freeware 個人配布では現実的でない。
6. `vsr_probe upscale-test` で同じプロセスから direct VPP blit + SetStreamExtension を試したところ、
   VSR ON/OFF で **完全に同じ画素 (Laplacian variance 901.68 一致)** が出力された = driver は
   process whitelist 外のアプリには VSR を実走させない (推定確実)。

### 撤回内容
- `src/video/dcomp_overlay/` 全削除
- `src/video/gpu_renderer/vsr.rs` 削除
- `src/video/gpu_renderer/frame_dump.rs` 削除 (検証用、VSR 撤回後は不要)
- `src/bin/vsr_probe.rs` 削除 (検証用 CLI)
- `d3d11_device.rs::blit_nv12_to_rgba` から VSR opt-in / `apply_nvidia_vsr_extension` 呼び出し / アップスケール target 計算削除
- `decoder.rs::try_nv12_direct_path` 削除 + `VideoFrameData::Nv12Direct` variant 削除
- App / ui_fullscreen / tray / settings から VSR 関連フィールド + 診断 env vars 削除
- `Cargo.toml` の `Win32_Graphics_DirectComposition` feature 削除

### 将来の再開条件
以下が変われば再検討する:
- NVIDIA が公式に「任意の D3D11 アプリで `SetStreamExtension` 経由 VSR を許可」と明文化
- wgpu が DComp 統合を first-class support
- mIV のメイン用途が動画 viewer に大きくシフト (= eframe マルチビューポート構造を捨てる正当性が出る)

### 複数トラックと狭いnative動画HUD（2026-10-09）

§1.1354 の小数秒表示は `Settings::video_time_show_millis`（既定 false）で指定する。
`native_chrome_snapshot_for_generation` → `NativeChromePolicy` → 既存の
`SetChromeSnapshot` → `set_chrome_state` で native HUD に渡す。生成時と更新時、別窓・
待機中の出力も同じ policy を使用し、値が変われば既存 dirty 通知で停止中も描き直す。
オンかつ停止中は表示ミリ秒の変化でも dirty にする。再生中の位置変化 0.25 秒・
シーク世代などの dirty 条件、オフ時の動き、再描画の予約は変更しない。
動画下段の `LabelKey::Time` / `Position` は有効フラグと、オンなら四捨五入した
位置のミリ秒、オフなら従来の丸め秒を含む。

動画下段（全体 / 現在位置へ短縮した表示）・動画上段2行目・音楽下段（同2種類）・
待機窓の「クリックで操作に戻る」の位置にだけ適用する。音楽の `MusicChromeViewState`
にも現在の設定を投影し、待機窓も描画時の共有設定を使う。オン時は共通の
`video_jump::format_time_millis` で3桁にする。位置の総ミリ秒を四捨五入し、
秒 / 分 / 時の繰り上がりを扱う。記録された長さが実際より短い動画でも位置が止まって
見えないように、長さでの上限は設けない。長さが分からない場合の分岐も設けない。
長さとオフ時の文字列は各表示箇所の従来の関数を使う。AB・ブックマーク / チャプター・
シークプレビュー・タイル・音楽タイムライン・一覧の長さ・文字起こし・Remote は対象外。

オン時の下段時間枠は動画・音楽共通の `playback_time_widths` で予約する。
現在の HUD フォントの `glyph_width` から最も広い数字を選び、位置と長さの長い方の
時刻の数字をすべてその数字へ置き換える。全体・短縮を1回ずつ計測する。長さの表示部分も
同じ数字へ置き換える。桁数が同じ間は同じ文字列となり egui のキャッシュを使えるので、
動画独自の幅保持は不要。長さが分からない場合や位置の桁が長さより多い場合も幅を確保し、
桁数が同じなら位置の数字が変わっても隣の部品は動かない。既存の省略順序に渡した実測幅で
狭幅へ切り替える（K1・K4）。新しい compact 状態・同期 owner・周期 repaint は足さない（K5）。
ウィンドウ所有・detached 述語・viewport 経路は変更しない。
回帰テストは `time_millis_1354_`。結果はバックログの §1.1354。実機は未確認。

利用者がeef62147fの約820px窓で、3音声トラックの動画の時間とループ / 連続再生が
重なり、「音声 N」も消えることを実機確認した。これは音楽ビューとは別のnative動画HUD。
`v4.4.0`の`render_core.rs:12973`は時間132pt、速度43.4ptなどを固定予約し、
`:13057`の段階的省略でも最小段階以下の追加省略をしない。`:13554`で右群を右端から
独立配置するため、左群と正の面積で重なる。28ptボタンの通常動画で最小段階の必要幅は
607.4pt（旧コメントの約571ptではない）。トラックは`:13078`でFull / NoCaptureだけに
限定され、それ以下では`:13080`でメニューも閉じる（複数トラックの保持境界955.4pt）。
HEAD修正前の同じ入口は`:13062` / `:13139` / `:13171` / `:13597`。
1.344は実効固定・可視性、1.351 Q1は測定中の矢印優先、1.352 / 1.357はegui音楽HUDであり、
この通常動画の退行原因ではない。画像のpxを論理ptと同一視しない。実際のDPIは未確認。

**利用者決定（2026-10-09）**: 複数トラックの選び直しは窓を広げなくてもできること。
ネイティブ動画・音楽とも再生 / 一時停止・↑↓・時間・ミュートに続いて「音声 N」を優先し、
トラックボタンは省略しない。動画のストリップ切替・固定ボタンも既存HUDの入口として残す。
通常 / 測定で項目選択と座標を変えず、測定は操作可否・矢印の強調だけを変える。
測定中のトラック変更禁止、VST shell制限、× / Escの取消、navigation ownerは維持する。

`native_presenter/bottom_hud.rs`のフレーム内`Metrics` / `Layout`を唯一の下段配置ownerとする。
HUDの実フォントで時間・速度・Norm・dB・「音声 N」を測定し、全項目が収まる場合だけ
従来座標を使う。それ以外は固定順で Part → FX → リミッター → dB → 速度 → Norm → 連続再生 → A-B → ループ →
音量スライダー → フレーム送り / capture一組 → マーカー一組 → 頭出しを省略する。
まだ足りなければ時間を現在位置に短縮、次に時間を省略、最後に基本操作の幅・隙間を縮める。
残るボタンのアイコン・ラベルは割当矩形にclipする。幅の拡大では同じ計算により復帰する。
`render_core.rs::draw_native_bottom_controls`が同じ配置結果から実部品を描画・登録し、
↑↓の矩形は通常入力、測定shieldの穴、測定中の前面描画にもそのまま渡す。
シーク行・HUD帯のnative入力領域とタッチlatchの既存ownerは変更しない。

音声メニューは同じownerでボタン移動・縮小後もopenを維持する。source変更・選択・外側press・
非表示cleanupの既存終端は保つ。省略された速度popupは既存stateを閉じ、capture holdは既存解除へ
接続する。音量sliderのdrag中に省略されたときは、既存の最後の値を一度だけpersistし、
後のreleaseを別操作へ転用しない。測定中に新しいvolume操作は生成しない。

簡素化: 保存compaction段階、幅 / 測定専用bool、代替トラック入口、新しいcommand / navigation
ownerは作らない。配置結果と既存操作ownerへの借用だけを使う。decoder、D3D11、表示先identity、
detached述語・viewport経路・window / transition ownerには触れず、detached §11の追加対象はない。
範囲は下段の配置・描画・既存入力producerへの接続であり、大規模なpresenter再設計は不要。

回帰: 修正前の実CPU描画の543ptで時間交差、両HUDのトラック消失を確認し3件red（exit 101）。
実フォントの1〜2000pt・長時間・3トラック・strip有無で正の面積の交差がないこと、省略順と
縮小 / 復元の単調性、十分な幅の従来座標を検査する。実native CPU描画・native mouse / touchを
使い1200 / 820 / 543 / 360 / 300 / 950ptでメニューを開き、300ptへresize後も3番目を一度だけ
選択できることを検査する。820物理px・ppp=1.5の通常→測定では同じhit矩形と操作可否を確認する。
実slider drag→省略→releaseの一度だけ確定、既存F11抑制・touch latch・測定shieldの回帰も維持する。
snapshotは実共有row rendererを使い、3トラックの動画 / 音楽を543 / 360ptで追加する。
既存native測定snapshotも実row rendererへ接続する。製品は起動しない。

#### 狭い操作バーの「…」と速度操作（§1.1140 / §1.1141）

配置 owner は動画の `bottom_hud::Layout` と音楽の `music_hud_row_layout_reserved` のまま。
まず More なしで配置し、操作できる部品が隠れた場合だけ More（28pt と隙間約8pt）を予約して再計算する。
dB・Limiter だけの省略では More を出さない。予約による追加の省略は幅最大36pt分に収める。
FX の追加後は、狭い Limiter と続く dB の2組が同時に早く板へ移る場合もあるため、組数では制限しない。
動画のフレーム送り / capture の4ボタンは組を保つ。全部収まる幅の座標は変えない。
配置結果が隠れた項目、元の幅、時間の完全版と短縮版を持つ。時間が短縮された場合も板には完全版を出す。

動画の落ちる部品は Replay、Loop、A-B、Continuous、前後マーカー、フレーム送り / capture 4個、
Time、Speed、Norm、Part、FX、Volume、Db、Limiter。音楽は Start、Loop、A-B、Continuous、前後マーカー、
Time、Speed、Norm、Part、FX、Volume、Db、Limiter。各部品の描画・入力関数をバーと板で共用する。
Part は最初に省略する操作部品なので、Part だけが省略対象になっても More を予約する。板でも Norm と音量の間の順を保ち、
同じ切り替え入口を呼ぶ。FX の機能・状態は[音響調整の設計 §2.4](audio-effects-bypass-1142-plan.md#24-操作と表示)に従う。
Part 追加後の音楽の既定測定値では921ptは圧縮配置、922ptは従来座標。921ptではまだ全操作が収まり More は不要で、
さらに狭めて Part が落ちると More を予約する（More の予約幅が Part と同じ場合、FX も同時に板へ移る）。
板の順はバーの順なので A-B はループの右隣に置く。A-B の省略順も連続再生の次、ループの前を保つ。
動画の Play、前後ファイル、Track、Mute、Strip、Lock、More（音楽は対応するバー専用部品）は板に移さない。
`overflow_panel_layout` が折り返し・組の保持・狭幅での分割と縮小・高さ上限を求め、Foreground の Area 内を
縦 ScrollArea にする。板の中の描画と入力はその clip を使う。

バーの egui ID は既存値のまま、板だけ同じ ID に `overflow_panel` を加える。音楽はバーの scope ID と
`fs_idx` も板へ渡す。配置 owner に前回の置き場所を記録し、移動した旧 ID の実 Response が押下中か
`dragged_id` を所有している場合だけ `finish_moved_control` で操作を終える。音量は未確定値を一度だけ保存し、
フレーム送りの hold を解除する。後の移動・release を新しい操作へ転用せず、他の ID の drag は止めない。
バーと板の双方を描いた外側で、どちらにも無い部品の後始末を一度だけ行う。

速度選択と板は共通の `PlaybackPopup { Closed, Overflow, Child { kind, place } }` で管理する (§1.1438 A)。
`kind` は `PlaybackChildKind::Speed` / `Norm` (§1.1377) / `Part` (§1.1406)、`place` はバー (`Bar`) または板 (`Panel`)。
バーの速度ボタンはバーの子をトグルし、「…」は Closed / バーの子から Overflow、
Overflow / 板の子から Closed へ移る。板の速度ボタンは Overflow と板の子をトグルする。
速度を選ぶとバーの子は Closed、板の子は Overflow に戻る。開いている種類の置き場所が変わると選択を閉じ、
板がまだあれば板だけ残す。More 消失、外側 press、source 切替、音声モード離脱、タイル入場、移動プレビュー、
測定開始、HUD 非表示で閉じる。Norm と Part の子は準備の画面の間も値を残し (`survives_modal`)、描画・入力・矩形には
`visible(modal)` の `Closed` を渡す。測定が終わるか取り消されると同じ曲なら再び見える。
測定中に幅が変わると、残した子の `place` を `reconcile_child_place` で実際のボタンの場所へ合わせる。音楽では music view の離脱でも閉じる。
外側 press は `any_button_press_origin` で判定し、More と開いている種類のバー / 板のボタン自身、
板および子の実描画矩形を除く。板だけが開いている間は子を開けるボタン自身も除く。
各種類のボタンの可視矩形は `child_buttons` に記録する。
共有速度 helper の bool は前後で変化した場合だけ `write_child` で書き戻し、同じフレームの別メニューへの遷移を上書きしない。
音声トラック、ストリップ、上部 More とは開く地点で排他にする。板を閉じればその子の速度選択も閉じる。

native の前面入力矩形は `native_bottom_front_regions` に集約する。前フレームの実描画矩形を使い、
wheel の優先順位は次のとおり。

1. 子の速度選択：修飾に関係なくその UI が所有する。
2. 板の見えている枠：修飾に関係なく板が所有する。修飾なしで速度ボタンと clip の交差内なら速度変更、
   それ以外は板のスクロールまたは何もしない。
3. バーの可視・操作可能な速度ボタン：修飾なしだけ速度変更。Alt / Ctrl / Shift は従来の経路へ渡す。
4. ストリップ、通常 wheel、拡大・360 の既存操作。

wheel 所有とストリップの wheel 消費・hover preview・drag 開始・シーク行 hover は同じ前面矩形を使う。
ストリップが raw wheel を全て消費した場合だけ `smooth_scroll_delta` を0にし、一部が前面用に残る場合は維持する。
板と子の実矩形を `last_drawn_overflow_panel_rect` / `last_drawn_child_popup_rect` に残し、
HUD の SetWindowRgn、デバッグ矩形、CVD indicator の障害物へ音声トラックメニューと同じ形で加える。
音楽も子の実矩形を `MusicHudRuntime::last_drawn_child_popup_rect` に残す。
子に共通する位置・枠・縦スクロール・暗い配色は `draw_child_popup` と `child_popup_layout` が担当し、
呼び出し側が希望幅、内容幅から自然な高さを測る関数、内容の描画を渡す。
速度選択の幅は min(356, コンテナ幅−16)、46pt の選択肢と隙間から列数・行数・高さを求める。
バーまたは板の上に置き、空き高さを超えれば内部を縦スクロールにする。入力領域には実矩形を使う。
§1.1438 B では同じ ScrollArea 内の11段の下へ、現在値 (小数2桁) と − / つまみ / ＋ を置く。
説明文は幅に収まるときだけ描く。高さの測定も同じ条件を使う。
`draw_quantized_slider` は指の位置を等間隔の段にし、描画中の位置を求める。速度では
0.5〜3.0 の51段を整数の20分の1 (`playback_speed_fine_value`) として扱う。
範囲外の旧設定値は端に表示し、操作で変更されるまで元の値を保つ。ダブルクリックは等速に戻す。
つまみ・− / ＋ は子を開いたままにし、11段の選択は従来どおり子を閉じる。
つまみの上の wheel は従来どおり小窓のスクロールに使う。

gate は用途を分ける。以前の速度 popup の gate（右・ジャンプパネルと予約幅、touch handle、callout、
tooltip repaint、seek preview、F11 抑止）は `playback_popup.is_open()` で板も含める。
HUD の下部操作中の表示は `bottom_popup_open()` で既存の音声トラック・ストリップも含める。
音声トラック・ストリップのメニューを開くだけで固定情報パネルを隠す変更はしない。
板を開いた場合は速度選択と同様に固定情報パネルが一時的に隠れる。

native の速度 wheel は raw delta を1つの f32 に蓄積し、±120ごとに1段とする。
1イベント内の同じ向きの段は `NativeOverlayCommand::StepPlaybackSpeed { delta: n }` の1件にまとめる。
方向の異なるイベントはまとめない。同名の output event を App が既存の source epoch 検査後に受け、
player の現在速度から `step_video_playback_speed` で段を逐次適用し、最終値を1回反映・保存する。
ParkedLive の分類は NormalWheel と同じで、活性化要求にはしない。方向反転・ボタン離脱・source 切替で端数を捨てる。
端では値を変えず wheel を消費する。クリックや wheel では通知せず、速度キーで変化した場合だけ既存の通知を出す。

音楽は通常 wheel の判定前に `music_hud_rects` から現フレームのバー配置と板の枠を一度だけ求め、描画と共有する。
前フレームの矩形には頼らない。子選択か板が開いている間は、矩形の外も含めて全ての通常 wheel を止める。
閉じている場合はバーの速度ボタン上の修飾なしだけを消費する。Line は1行、Point は egui の行換算ごとに
1段とし、raw event を順番に仮の速度へ適用した最終値を `set_speed` で返す。合算した段数にはしない。
端数は App の表示 owner が1つだけ持ち、反転・離脱・source 切替で捨てる。
音楽 HUD のクリック・wheel も、動画・音楽のキーと同じ App の速度変更と保存の処理を通す (§1.1438 B、K1)。
動画の `StepPlaybackSpeedFine` / `SetPlaybackSpeedSlider` は `SetPlaybackSpeed` と同じ
source epoch 検査、ParkedLive のクリック分類、音楽シェルの許可判定を通す。
− / ＋ の値は `step_playback_speed_fine` で操作した曲の現在速度から求め、その場で反映・保存する。
つまみは値を直接渡し、ドラッグを離したフレームの最後の位置も採る。押すたびに最初の段を送り、その押下中は最後に送った段を覚えて重複命令を省く。
App は player の現在値と同じ命令を省く。ParkedLive の動画では同じ値でも段のボタンと同じ活性化の要求になる (K1)。
変更時点で player と設定値を更新し、
App が持つ共通の `settings_save_due_at` を最後の変更から1秒後へ置く。
ルートの `service_app_logic` が期限を確認し、必要な時刻の再描画を予約する。期限到達または既存の終了時保存で
設定を一度書く。ほかの理由で途中に保存が走る場合もある。
操作した曲の速度だけを変え、次に開く曲には既存の共通速度を使う。
`video_speed_cycle` は選択肢内の2個以上を重複のない昇順で保存し、次の大きい値、無ければ先頭へ巡回する。
隣の段と順送りの比較には共に1e-6の許容を使う。
§1.1377 の Norm の子は動画・音楽とも `draw_norm_popup` が描く。表示する値は App の `norm_popup_state` が作る
`NormPopupState` だけで、オン・オフは設定の値、曲の状態は `norm_track_state` から決める。大きさと部品の位置は状態で変えない。
操作は `NormPopupAction` で `handle_norm_popup_action` に集まり、オン・オフは `set_normalize_enabled(ctx, fs_idx, enabled)` を呼ぶ。
割り当ての `VideoNormalizeToggle` (既定なし、FsVideo / Press) も同じ関数に設定の今の値の逆を渡し、変わった時だけ通知する。
割り当ての `VideoPartVolumeToggle` も同じ受付判定を通り、準備中はオフだけを受け付ける。

Part の小窓は `PartPopupState` と `PartPopupAction` を使い、動画の共用 HUD と音楽 HUD で同じ描画関数を呼ぶ。M・S とつまみは共有の StemConfiguration を変更し、ミキサーの実効音量を更新する。準備中の小窓は Norm と同様に隠して終了時に復帰させる。モデル取得確認は §1.1129 のメイン窓ダイアログ要求を使い、塞ぐ閲覧だけを既存 close 経路に渡す。
この関数は隠れたカーソルを出さず、ポインターで操作する側が `mark_native_video_hud_activity` を呼ぶ。
測定画面の間は小窓からの切り替えを受け付けない。割り当てた操作では、オフへの切り替えだけを受け付けて通知する (K1)。同じキーをほかの操作にも割り当てている時、native は通常の優先順位に従い、音楽の表示は受け付けない。つまみは設定と共有値をその場で変え、保存は `schedule_settings_save` に任せる。
§1.1438 C の `VideoSpeedFineUp` / `VideoSpeedFineDown` は既定なしの FsVideo / Press 操作で、
既存の速度キーと同じ入力所有・利用資格・通知の経路を通し、`PlaybackSpeedChange::StepFine` を即時反映・保存する。
ゲームパッドの速度選択欄の左右 (`cycle_video_playback_speed`) は `step_playback_speed` で隣の11段へ進み、
端で反対側へ巡回する。操作の統一 (K1) に従い、決定で開く一覧と最寄りの段から始めるカーソルは維持する。

この追加の自動テストと snapshot の生成は実施済み。

§1.1438 D では、音楽 HUD (active / ParkedLive) の表示と、動画・音楽のゲームパッド速度選択欄の初期値・変更判定を、その窓の player の速度に揃える (K2)。
player がない時だけ、共通の速度を使う。

実機確認 (2026-12-18、サブ PC の Claude、DESKTOP-4060TI、master @ c458772b4、100%):
幅ごとの「…」と板の中身、時間の板への移動 (動画 400 / 340pt・音楽 300pt)、速度ボタンのホイール・ダブルクリック・選択欄、
`]` / `[`、板の中の速度ボタンは期待どおりと報告された。報告で記録された違い 4 点のコードでの判断:
- 板の外 (動画の中央) を押して閉じると動画も一時停止する: 前からの動き。板・速度の選択欄・投影の選択欄など native の popup は、
  押下の起点で閉じるだけでクリックを消費せず、同じクリックが canvas のクリック (§1.1147 `video_click_toggles_playback`、既定 ON) にも届く。
  板はこの既存の閉じ方に揃えた。閉じる 1 回目を下へ通さない形にするなら、popup 全体の変更として別項目で扱う。
- 速度ボタンの吹き出しのキー名が `[] / []` に見える: 今回の変更の不具合 (豆腐ではない)。`native_label_with_shortcut` が
  `"{label} [{shortcut}]"` で包み、速度の 2 キー `]` / `[` を `native_joined_shortcuts` で `] / [` にするため、括弧どうしが並んで読めない。音楽の吹き出しも同じ組み立て。
- 動画を Esc で閉じた後にメインで「初回設定」が出る: 設計どおり (依頼文の書き方の誤り)。`first_setup_visible` は閲覧の窓が開いている間
  (`startup_notice_viewer_open`) は出さず、閉じた後に出す (§1.232、2026-10-19 から)。
- 音楽で `]` を押すと「再生速度 x1.25」が 2 か所に出る: 今回の変更の不具合。音楽 (EguiMusic) の速度キーは `show_feedback_toast` (面の指定なし) を使い、
  `publish_feedback_toast_with_delivery` が面の無い通知を native の overlay と egui の両方へ出す。音楽のループのキーの通知も同じ呼び方で、
  同じ二重表示が前からあるかは未確認。音楽の `]` が `[native-video-key]` の行を残さないのは、egui の鍵の経路を通るため (設計どおり)。
実機確認後の修正では、キー名に角括弧を含むラベルをkeymapの共通helperで `(キー: …)` とする。
音楽の速度キー・ループ（警告を含む）・FX・A-B・連続再生・音声トラック関連・動画専用操作の警告は、
`App::show_music_feedback` が通知を実際に描く面を決め、通常の音楽ビューはeguiのViewerだけ、
対象の `music_vst_shell.activated` が真で前面を持つ間はnative overlayだけに送る。
`fs_music_view_active` の意味と、Nativeの面として届くキー・HUDのnative通知、面指定なしの通知の仕様自体は変えない。
EguiVideoの面指定の通知はnativeへ送る。nativeの出力が無いまれな失敗の間は出ない（割り切り）。
回帰テストを追加した。

実機再確認 (2026-12-18、サブ PC2 の Claude、master @ cf91a20cd、100%、結果は `C:\home\mimageviewer-subpc\v640o\1140b\results-return\`):
速度ボタンの吹き出しは動画・音楽とも「再生速度 (ホイールで変更、ダブルクリックで x1) (キー: ] / [)」、ほかの吹き出しは
「次のフレーム [Ctrl+Shift+→]」の形のままと報告された。短い表示は動画の `]` `[`、音楽の `]` `[` `l`・A-B ボタン・連続再生ボタン (2 回) とも
閲覧の窓の右上に 1 個だけで、見えていたメインの窓の部分には出なかった (写真で照合)。ログの native の通知は動画の 2 回分だけで、音楽の間は 0。
音声 VST シェルの間の通知は、キットに vst3-host が無いため確かめていない (自動テストだけ)。
報告の「気づいたこと」の判断 (開発側の読み): A-B で A を決めた後にループのボタンが消灯 (灰色) したのは §1.1143 の設計どおり
(APending でもループの切り替えを止め、ボタンは灰色。`ui_music_panels.rs` の `continuous_active = continuous || !ab_repeat.is_off()`)。
連続再生を入れた後に A-B のボタンが「A」のまま暗くなったのも、連続再生中は A-B を無効として灰色にし、データは残す設計どおり。
依頼文の「連続再生 = いちばん左のボタン」は依頼文の誤りで、いちばん左は「頭出し [W]」、連続再生は左から 5 つ目。結果への影響は無い。

自動検証（2026-10-09）: 新規9件・既存音楽配置9件・測定入力13件、全lib 10,995件成功 /
52件ignored、ui_snapshot 123件成功（直列、追加4枚と更新1枚を目視確認）。各testのexitは0。
cargo fmt / fmt --check、glyph lint（危険glyph 0）、通常 / portable core checkも成功。
`build-dev.ps1 -PreserveRuntime`は、このworktreeの起動中core（PID 95144）を検出してexit 1で
停止した。プロセスを終了せず、今回の確認用バイナリは未生成。利用者が閉じた後に同じscriptを
再実行する必要がある。独立レビュー・今回の修正の実機確認・製品起動・commitは行っていない。

#### 複数トラックHUDのレビュー修正（2026-10-09）

測定開始がフレーム送りの押下中に到着すると、disabled表示でも既存holdから100msごとの
`FrameStep`が続いていた。`set_normalize_state`でScanningへ入る際に既存holdを終了し、
実ボタンの入力producerも`Response::enabled()`を確認してdisabled時には新規・継続commandを
発行しない。Appのcommand consumerやキー操作のownerは変更しない。実CPU HUDへのnative入力で
通常押下 → Scanning → 押下継続 → viewport外releaseを両方向に検査する。

文字計測はnative coreに属する`bottom_hud::TextCache`へまとめた。時間（全体 / 現在位置）、
速度、音声番号、dB、Normのgalleyを値ごとに保持し、同じgalleyの実幅で配置し、そのまま描画する。
時間の短縮・小さい高さへのfittingも同じ文字と割当サイズが続く間は再利用する。
速度の計測フォントは描画と同じ12ptに揃える。共有速度popupの操作は維持し、音楽側の呼出しは
従来の描画経路を使う。キャッシュはcoreとともに破棄され、保存設定・表示先identityは増やさない。

フォントatlas / フォント定義 / DPIの変更で古いUVを使わないため、egui自身のgalley cacheの
空jobを毎描画passで1回参照し、返るArcのidentityが変わったら文字cacheを破棄する。
空jobはラベルStringを所有化しない。値が変わらないフレームではこの1回の参照、数値key比較、
Arc参照の複製、矩形計算と既存の描画・入力登録が残る。追加した6ラベルの文字列整形と文字layout
要求は行わない。既存tooltip、開いたpopup、シーク行などの処理まで無割当にしたとは主張しない。
egui Areaの既存transformは描画meshを複製するため、この費用も残る。実HUDの連続frameで
文字layout回数が増えず、描画まで同じLayoutJobのArc（所有文字列）を使うこと、resizeだけでは
再計測せず、値の変更・DPI / フォント変更で必要な再計測を行うことを回帰で検査する。

検証（2026-10-09、HEAD fc34e3040に対する未commit差分）: holdの実HUD回帰は修正前に
1件red（exit 101、Scanning開始時のownerが残る）を確認し、修正後は追加3件を含む焦点12件、
既存測定入力13件・音楽HUD9件が成功した。初回全libは10,997成功 / 1失敗 / 52 ignoredで、
既存VST bridgeの`strict_open_handler_rejects_invalid_restore_without_loaded_event`が
Loadedイベント待ち25秒のtimeoutになった。同ソースの単独再実行はfixtureを備えた状態で
1件成功し、同じ全libコマンドの再実行は10,998成功 / 52 ignored（968.09秒、exit 0）。
初回失敗の原因は断定せず、`target/E-tracks-fix-lib.log`と再実行の
`target/E-tracks-fix-lib-recheck.log`を保持する。

ui_snapshotは直列で123件成功し、既存PNGと一致した（更新不要）。cargo fmt / fmt --check、
glyph lint（危険glyph 0）、通常 / portable core checkも成功。起動中のこのworktreeのdev coreは
検出されず、`build-dev.ps1 -PreserveRuntime`はexit 0でcore・remote service・EPUB PDF workerを
生成した。製品の起動・実機操作・commitは行っていない。今回のレビュー修正の実機確認は利用者へ
引き継ぐ。検証ログのprefixは`target/E-tracks-fix-`、英語commit文は`target/E-tracks-fix-msg.txt`。

#### release前に測定が終了する場合のhold再生成防止（2026-10-09）

Scanningでholdを終了しても、eguiの`potential_click_id`はdisabled化だけでは消えない。
release前に測定が取り消される / 完了すると、再有効化されたボタンの
`is_pointer_button_down_on()`は古い押下に対してもtrueとなる。この値だけで新しいholdを
作ることが原因だった。`draw_native_frame_step_button`のowner開始は、enabledなボタン上の
**そのframeのprimary press**に限定する。既存の同方向holdはprimary downの間だけ継続し、
viewport外releaseで終了する。Scanning開始時の終了・disabled時の新規 / 継続発行禁止、
100ms反復、既存galley cacheはそのまま維持する。状態fieldやegui memoryのresetは追加しない。

実CPU HUDを使い、前 / 次フレームの両方向で通常押下 → Scanning → release前の取消 / 完了
snapshot採用 → primary downのまま通常HUD復帰 → 外側release → 新規押下 → hold反復を検査する。
取消側はnative Esc入力も通し、Appが所有する取消の応答を既存setterで適用する。
CPU fixtureがAppの取消handlerを実行したとは扱わない。Escの実ownerは
`src/app/native_video.rs`の`NativeVideoFixedKeyAction::CancelNormalizeScan`で、変更しない。
取消 / 完了とも、通常HUD復帰後の古い押下からFrameStepが出る修正前のredを確認する。

同じHUDのpress-and-hold経路も確認した。down状態だけから反復ownerを作るのはnativeの
フレーム送りだけで、音楽HUDに同型の反復holdはない。native / 音楽の音量は共有helperの
`clicked()` / `dragged()` / `drag_stopped()`、音楽seekは`clicked()` / `dragged()`、
native seek行 / seek stripのgesture開始は`drag_started()`を使う。これらのdrag寿命を
今回の新規hold開始契約へ変更したり、Scanning後の全drag継続を新たに保証したりはしない。
その他の再生・項目移動・loop・markerボタンはクリックによる単発操作であり、同型の
timer hold再生成はない。描画・配置・HUDの表示先判定・キー反復ownerは変更しない。

検証（2026-10-09、HEAD 5b3c509f1に対する未commit差分）: 修正前は取消 / 完了の2件が
古い押下からFrameStepを再発行してred（exit 101）。修正後は焦点14件、既存測定入力13件、
音楽HUD9件が成功し、全libは初回で11,000件成功 / 52 ignored（934.10秒、exit 0）。
ui_snapshotは直列で123件成功し、既存PNGと一致した。cargo fmt / fmt --check、glyph lint
（危険glyph 0）、通常 / portable core checkも成功。検証ログのprefixは
`target/E-tracks-fix2-`、英語commit文は`target/E-tracks-fix2-msg.txt`。
起動中のこのworktreeのcoreは検出されず、`build-dev.ps1 -PreserveRuntime`はexit 0で
通常profileのcore・remote service・EPUB PDF workerを生成した。製品起動・実機操作・commitは
行っていない。実機では測定がrelease前に終了してもフレーム送りが再開せず、新しい押下で
通常の反復が戻ることを利用者が確認する。


## 一時通知の表示時間（§1.402）

通知の種類、文字数・指定秒数・動画の既定時間、設定の倍率と例外は
[通知時間ポリシーと棚卸し](notification-duration-policy.md) を正本とする。
App で寿命とnative fadeを確定して渡し、描画側は倍率を再適用しない。
nativeのfade終端は倍率適用済みの旧1.8秒/中央2.5秒とlingerの大きい方とし、短いlingerの期限は延長しない（§1.871）。
保存完了のegui1.2秒/native1.8秒も維持する。
動画内部で発行する通知だけは、既存 chrome snapshot の選択値から同じ関数で一度確定する。
処理の寿命に連動する進捗表示、ナビゲーション境界の専用ヒントは独立した表示を維持する。

### 左右反転通知の切り分けログ（§1.1039、2026-12-11）

サブ PC の「全画面動画の右クリックでは反転するが通知が見えない、HUD の『…』では見える」
という報告に対する計装。停止中・HUD 非表示だったかは未確認。表示条件・配送・起床・前面化は変えていない。
常時有効の通常ログ（`crate::logger::log`）を次の順で読む。毎フレームの出力はしない。

動画アップスケールのタスク一覧は `[TaskWindow] window=VideoUpscaleTasks` に開閉・メニュー要求・描画結果と画面履歴を記録する。
観測のみで窓の動作は変えない。詳細と検証項目は [タスク一覧の診断ログ](task-window-diagnostics-1130-plan.md) を参照。

| ログ | 読み方 |
| --- | --- |
| `[display-mirror] source=... enabled=... notification=...` | 入口は `NativeHudMenu` / `EguiHudMenu` / `NativeContextMenu` / `EguiContextMenu` / `Key`。`Published` は既存の通知関数を呼ぶ判断。出さない理由は `NoFullscreenIndex` / `NotImageOrVideo` / `WindowedPresentation` |
| `[native-toast] app_delivery=...` / `transport=...` | native 配送ができなかった時だけ。`app_delivery` は全画面の項目が動画 (`GridItem::Video`) のときだけ記録する。一覧（全画面対象なし）、画像・音声などの全画面では記録しない。`transport` は `QueueFull` / `OutputClosed` のときだけ記録する。戻り値の `Queued` は送信成功だけを意味し、画面表示の証明ではない。配送・描画・egui 側の挙動は従来どおり |
| `native-toast: stage=accept toast_id=N ...` / `stage=drop` | presenter の受付。`toast_id` はプロセス内の通し番号。`drop` は `NoEguiOverlay` / `EmptyText`。受付には適用済み寿命と `window_epoch` がある |
| `stage=first_draw toast_id=N proof=cpu_logical_draw ...` | 受付からの時間、実際にレイアウトされた物理 px 矩形、HUD region の数。CPU 論理描画の到達証明であり、GPU 提示・DWM 合成・人に見えたことは保証しない |
| `stage=end toast_id=N reason=... draw_receipt=...` | 期限切れ、置換、overlay 破棄の縁。`NeverDrawn(NoDrawingPass)` は論理描画が未到達、`HiddenOrTransparentInDrawingPass` は描画経路に来たが矩形が無かった。期限観測点の `PresenterHidden` はその時点の非表示状態であり、寿命全体が非表示だったという意味ではない。隠れた経路も既存ループで一度だけ観測し、通知の除去・再描画要求・起床は追加しない |
| `stage=hud_activation toast_id=N ...` | pump が採用した `toast_active` の false→true で一度だけ。`hud_visibility`、実 HWND の region 全体が矩形を覆うか (`applied_region`)、presenter との上下関係、前面 HWND の `Main` / `Presenter` / `Hud` / `External` / `None` を記録。`region_publication` は今回の適用結果。判定不能も型で残す |
| `stage=hud_toast_replaced toast_id=N ...` | active 継続中でも採用した通知 ID が変わると一度記録。新 ID の実矩形がこの採用時点であれば `reason=VisualAdopted { first_rect_adopted: true }`。開始ログも同じ理由を持つ |
| `stage=hud_first_rect_adopted toast_id=N ...` | 新 ID の採用時には矩形が無かった場合、実矩形が初めて届いた採用で一度記録。同じ ID では繰り返さない |
| `stage=hud_after_presenter_raise toast_id=N ...` | 通知が active の host に pump が `WindowHostEffect::Raise` を適用した直後に一度。同じ形式で HWND の状態を再観測する。region 適用は行わないため `region_publication=NotPublished` |
| `stage=hud_deactivation toast_id=N ...` | pump が採用した `toast_active` の true→false で一度。終了する通知の最後の ID・矩形で、region 適用後の HWND 状態を同じ形式で記録する |
| `stage=hud_region_change toast_id=N ...` | 通知中の region 適用境界。`reason=RegionApplication(...)` に要求の `ForegroundSuppressed` / `RenderSnapshot`、空領域か、適用結果（`Failed` 等）を記録。空化・失敗の開始と、理由の変化・復帰を追う。同じ状態の適用／hash skip は繰り返さない |
| `stage=hud_window_change toast_id=N ...` | 実 HWND の可視性・region の被覆／空化・z-order・前面 HWND の変化。`reason=WindowStateChanged(...)` に変化した項目と観測境界（`VisualApplied` / `VisibilityApplied` / `PresenterRaise` / `PumpObservation`）がある。同値なら出力しない |

まず App の通知判断と presenter の受付を照合し、受付済みで初回描画が無ければ期限ログを見る。
初回描画があれば、同じ `toast_id` の HUD 可視性・region・z-order・前面 group を HUD の『…』経路と比べる。
region は描画側の提案値ではなく `GetWindowRgn` の実値から調べる。
HUD の全ログの `toast_id_scope=adopted_visual` は、ID・矩形が pump の最後に採用した visual に属するという意味。
render が B を受け付けても、B の visual を pump が採用する前の raise は採用済み A の ID で記録する。
その行を B の表示状態と解釈しない。B の採用時には、active 継続中でも置換と最初の実矩形を必ず観測する。
latest-value で pump が一度も採用しなかった ID／途中の状態は復元できず、presenter の受付・置換ログも併読する。
通知中は、出来事の適用境界に加えて周期でも OS 状態を比較する。周期の観測は 100ms 間隔（前回の周期観測から
100ms 以上経過した既存の pump 観測機会だけ）とし、窓数に比例する `EnumWindows` 等を入力 pump の 8ms 周期で
繰り返さない。region 適用・presenter raise・可視性変更・ID 変更などの出来事の境界は間引かない。
新しい起床・タイマーは設けない。
前面条件による region 空化は要求理由と実適用後の被覆を区別し、空の実 region は `applied_region=Empty` と記録する。
矩形がまだ無い時は `NoToastRect`、perf 無効時は既存の `output_id=0` となり、表示成功と読み替えない。

設計担当が共有ランナーで関連テスト 173 件を実行し全件成功。App の dispatch と presenter の CPU 論理描画では
再現しない。その後、44041ff3f の関連 196 件も設計担当が実行し全件成功。今回の P2 対応で追加した
置換・矩形・raise 順序・region・可視性の観測テストは未実行。原因と修正要否は実機ログを得るまで未確定。


### 全画面の進み具合の表示

動画の遅いシーク (N2) は NativeChromePolicy.progress_style を snapshot 経由で同期する。
描画で決めた native_seek_presentation を矩形の計算にも使う。LineOnly は中央の箱を入力領域に入れず、
線の上端 3 論理 px × 全幅だけを入れる (上部 HUD が含む場合は追加しない)。線だけでも overlay は可視、
カーソル非表示を妨げるステータスは箱だけ。線は widget を持たず、既存の 150 ms / 最低 300 ms を維持する。
上端の帯で開始した入力は HUD が受ける。policy のスタイルだけの変更でも overlay を dirty にする。
表示先の host / generation の判定は変更しない。

## 現在フレームのマーカーと厳密サムネイル (§1.1146)

動画の現在位置ブックマーク・ピンは VideoPlayer::current_marker_secs を使う。
frame step が有効な間は最後に表示公開した PTS を優先し、未公開なら position() を使う。
それ以外は従来の user_seek_base_secs（未完了の利用者 seek の target を含む）を使う。
ジャンプパネルの SetPinCurrent { clicked_secs } だけは、frame step 以外でクリック時刻を保つ。
音楽ビューは従来の時計／seek 基準を保ち、明示の AddBookmarkAt / SetPinAt は置換しない。
この規則は presenter の表示公開直後と、音声 readiness が停止 anchor を設定した後の両方に適用する。

thumbnail.rs の EXACT_FRAME_EPSILON_SECS は 1µs。許容 0 秒の別要求キャッシュ再利用は
実際の PTS と要求位置の差がこの値以下の場合だけ認める。fps による1フレーム幅への拡張はしない。
同一要求の resolved_requests は decode が選んだ結果を再利用し、VFR の次のフレームや
EOF の最後のフレームを保持する。厳密 decode の到達判定は pts >= target - epsilon。
正の許容の過去側優先は変えない。

マーカー warmup は未処理・処理中の要求だけが枠を占める。マーカー自身と hover/Remote の
Ready / NoFrame は確定済み、Superseded は未確定。同じ worker の確定結果は pending pin の
後追い取得からも読める。永続 DB 形式を変えず、保存済みサムネイルの作り直しは行わない。

相対シークが先頭・末尾で何も発行しない場合は frame step の表示基準を保持する。
実シーク・再生の開始時に解除し、EOF 再生では DSP の取得待ちへ入る前に解除する。
音楽ビューのブックマークは従来の seek 基準、右クリックの現在位置ピンは従来の position() を保つ。

実機確認 (2026-12-18、サブ PC2 の Claude、master @ c458772b4): 1 回目は送りのキー Ctrl+Shift+K / J を常駐の Notion が
横取りして打ち切り、2 回目は送りを A / D に替えて行った (フレーム番号を描いた 24 fps の試験動画)。送ってから 1 拍おいて付けた
ブックマークは、色の切り替わりの直後・隣り合うフレーム (7192 / 7191) を含めて画面の番号とサムネイルが一致したと報告された。
違いは 2 種類。(1) 送りのキーの 65〜71 ms 後に B / P を続けて押すと、送る前のフレームになる。ログでは B / P が送りの
`frame-step selected`・`FirstFrameReady` より前に処理されている。上の規則は「処理した時点で表示公開済みの PTS」なので、
送りを受けてから新しいフレームを公開するまでの窓では送る前のフレームを返す。この窓はこの規則の対象外で、直す前も時計 (送る前の位置) を
使っていた。キーの順序の意図に合わせるには、送りの確定までマーカーの要求を預かる形が要る (backlog の §1.1146 の「残り」)。
(2) 送りなしの一時停止では、時計が 2 つのフレームの間 (14.0234s) で止まり、厳密 decode が target 以上の最初のフレームを採るので、
サムネイルが表示中のフレームの 1 つ後になる。§1.1146 の前からの動き。修正前のビルドとは比べていないので、報告の症状が
(a) 位置の基準と (b) キャッシュの取り違えのどちらだったかは実機では切り分けていない。

## フレーム送りの停止位置と再開 (§1.1150)

EngineActor は `frame_step_epoch` で送りの seek 世代を識別し、通常の seek (内部の周回を含む) と
最初の Playing への遷移で解除する。max の計算はその遷移前に済ませる。
同じ世代の Play→Pause→Play は印が外れているので今のままの停止位置から再開し、
BufferStarved→Pause→BufferReady の再入場にも古い送りの位置を使わない。
映像を要求する停止の readiness が揃ったときは、`FirstFrameReady` の PTS (表示したフレーム) を
engine と AvClock の停止位置にする。音楽ビュー・音声のみ・通常の停止中 seek は従来のまま。
再開は `max(停止位置, 同じ世代で採用済みの音声位置)`、音声なしは停止位置から。
送りの途中で autoplay が通った場合の readiness も同じ max を使い、Audio / Wall の種別は保つ。
受理したフレーム送りは DSP の取得待ちを取り消す。

不変条件は「映像を要求する停止の readiness が成立し、その seek の override が解除された後」に限る。
readiness より前の窓を扱う §1.1146 の `current_marker_secs` / `configuration_seek_base_secs` は残す。
長い逆送りの override・末尾で候補なし・開始順序と出力中止・egui の readiness 送信失敗は
§1.1151 に切り出し、音楽ビューへの切替中の競合も今回の対象外。
範囲とループ境界での挙動は [設計書](framestep-position-1150-plan.md) §3・§4 を参照。

## 送りの既存の不具合の直し (§1.1151)

AvClock の `frame_step_serial` は、現在の override とフレームの serial が一致し、override が
未解除の場合だけ送りを識別する。presenter は従来の距離判定で解除できる場合は従来どおり、
それ以外の送りのフレームは時計を書かず override だけ解除する。egui で送りの途中に Play しても同じ。
候補なしの映像 EOS・選択後の出力失敗は decoder がその serial の override を解除した後、
`FrameStepUnresolved { epoch, base }` を cancel に応じながら配送する。出力失敗では残りの破棄も維持する。
engine は送りの世代が一致するときだけ base を映像 readiness として採り、停止なら base、
autoplay なら `max(base, 音声)` にする。decoder の終了処理は時計を書かない。

送りの要求は serial・override を立てた後、音声バッファのクリアと engine の Seeking・停止意図の
設定を済ませてから公開する。音声バッファと engine のロックは重ねない。
egui の FirstFrameReady は lane を通さず engine に直接渡し、世代ごとの一度だけの通知を保つ。
step_frame は境界・表示待ちで拒否する判定の後に、再生開始通知・保留 seek・DSP 取得待ちを取り消す。
presenter の時計書き込みの競合など、変更しない経路は [設計書 §8](framestep-1151-plan.md#8-割り切りと残件-統括へ報告)、
音楽ビュー切替は同 §5 を参照。実装後のビルド・テスト・実機確認は設計担当へ引き継ぐ。

## N コマ移動の基盤 (§1.1354、4版)

小・中・大の `VideoFrameJumpBack/ForwardSmall/Medium/Large` は FsVideo / Press・既定キーなし。設定 `video_frame_jump_small/medium/large_frames` は既定 5・10・30、使用時に `video_frame_jump_count(VideoSeekStep)` で 1〜300 に丸める。native・egui のキーとリング・ジェスチャ・マウスボタン・ゲームパッドは `step_video_frames` を共有する (K1)。割り当ての保存は `RingActionId::Key`。音楽・音声モードなどの利用資格は 1 フレーム操作と同じ。既存の 1 フレームのキーとバーの経路は維持する。

`step_frames` は N≤1 を既存 `step_frame` へ渡し、N≥2 は `frame_jump` の補助入力で
パケット PTS を数える。表示順に重複を除き、discard・VP8 非表示・H.264 の対のフィールドを
扱う。DTSは使わず、戻る時の基準・進む時の現在のN番目の候補以上の表示コマを17枚見たら止める。
候補が小さくなれば観測済み時刻から枚数を数え直す。重複・非表示・discard・対の2フィールド目は枚数に入れない。
先頭からでも最初のキーを待ち、キー前はPTS検査・フィールドの組にも使わない。
キーのPTS欠落・キーなしの終端は未確定。headは探索幅を広げられないことだけを表し、戻る候補なしなら基準に留まる。
逆方向で不足すると探索幅を倍にする。映像ストリームは本体と共通の `decoder::select_video_stream` で添付画像を除く。
要求全体の128 MB判定は AVIO の累積 `bytes_read` を使い、open/probe・`PacketReader::seek` の
確認読み出し・探索幅の拡大を合算する。確認中も既存の取消コールバックで上限を確認する。
`pb` は各観測時に生存中のInputのformat contextから取り直す。
FFmpeg の1回の open/seek/read 内の読み出しは途中で分割せず、戻った境界で上限を検出する。
`video/frame_jump` perf は open/count 時間・読み出し量・パケット数・確定可否を記録し、失敗理由は通常ログへ残す。

player は受信口・取消印・基準・方向・N・開始時のseek世代を1つの `Option` に持つ。
数えている間は停止以外の時計・音声・seek世代を変更せず、連打を捨てる (K1/K5)。
再生開始・位置変更の受付で所有値を破棄し、Dropで裏の仕事を取り消す。
要求ロックを保持して他のplayerメソッドを呼ばない。完了は既存 root wake、回収は `tick` の DSP 回収の隣。
tickでも結果未着のまま世代違い・再生意図・DSP取得待ちを検出して破棄する。開始時と同じ世代で停止意図なら
確定PTSへ停止シークを1回発行し、未確定なら平均fpsの概算を使う。丸め後に方向を逆転させない。
確定Pは `clamp_exact_frame_target`、未確定の概算は通常の `clamp_seek_target` で丸める。
durationを越える実在Pも、engineの `handle_seek_request` の丸めと行き先をそろえるため [0,duration] に丸める。
この時はPより手前の絵で止まることがある。外すにはengineとの整合が別途必要。通常の `seek_paused` と発行後の処理を共用し、
発行時に、既存の `frame_step_base` へ**動く前の位置** (1コマと同じ。行き先ではない) を、あわせて表示seqを登録する。
絵が出ないまま待ちが解けた時は、次の押下がまだ表示中の絵から始まる。1コマ・Nコマ双方を絵が来るまで拒否し、
override解除で待ちも解ける点は既存1コマと同じ。UIでjoin・待機・再試行はしない。
demux/clock/engine/audio/decoderの動作は変更せず、decoderでは映像ストリーム選択関数だけを切り出す。

通常は `poll_main_video_context`、active detached は mounted context の `poll_video`、
ParkedLive は `poll_parked_live_detached_windows` から各playerをtickする。
`LogicOnly` はtickしない。非表示rootの停止中playerは常駐メディアwakeの対象外で、
vendorの無い作業場所では完了時のroot wakeが描画パスへ届くかまでは未確認。
実装時の確認はソースのみ。`frame_jump_1354_` テストは純粋なパケット列、既存playerの接続道具、
既存TS/MP4素材の連続復号PTS正解列・本体復号出力の画素番号を使用する。結果はバックログの §1.1354。
操作・設定・小数秒表示は後段。HEVC非表示指定・不対フィールド等による数コマの差は設計の許容範囲。

## 音響調整の FX (§1.1142)

native HUD と音楽 HUD は Norm の隣に FX を置き、狭幅では Limiter より先に落とす。App から渡す一時オフ / 有効な設定を確認済みの状態で点灯・斜線・消灯を導く。native は既存 metadata の比較で dirty にする。ブロックごとに一度読んだ値をローカルの両段で共有し、復帰 reset はそのブロックの permit を使う。権利・handoff・再生意図は変えない。詳細は [設計](audio-effects-bypass-1142-plan.md)。


## 表示位置・倍率・視点のリセット (§1.1391)

`FsResetView` は拡大表示と 360 度表示で上バーのリセット処理を共用し、egui 描画の通常動画では画像と同じ表示リセットを使う。
native の動画と 360 度の画面そのものは移動量を差分で加えるためドラッグ中も受け付け、リセット後は次の移動量を戻した視点から加える。egui で描く通常動画と 360 度のナビゲーターのドラッグ中には受け付けない。メニューを開いている間の扱いは各動画の既存の表示操作と同じで、専用の判定は持たない。native のキーと割り当てからのリセットでは HUD の再描画だけを要求し、カーソルの活動時刻を更新しない。

## シークストリップ・音楽の波形の表示範囲 (§1.1297)

`VideoTimelineRangeNarrower` / `VideoTimelineRangeWider` は native と egui のキー・割り当てから受ける。`apply_video_timeline_range_action` は有効な範囲の端でも受理し、値の変化とは区別する。ホイールと操作は `apply_video_seek_strip_range_steps` で HUD 活動と strip 同期を共有する (K1)。`step_video_seek_strip_ranges` 自体が所有者・周辺表示・設定モード・VST を検査する。描画側の has_range_setting はホイール消費の判断として残す (K2)。保存は既存の編集世代と閉じる時の 1 回のまま。音楽の場合の翻訳・拒否条件は [キー仕様](keymap-spec.md#シークストリップ音楽の波形の表示範囲-11297) を参照。
