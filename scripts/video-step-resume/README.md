# §1.1390 コマ送り後の再生の計測

動画の一時停止・コマ送り後に再生したとき、最初の絵が替わるまでの時間と、その後の描画間隔を条件別に調べるための道具。再生処理には変更を加えていない。原因の特定、実アプリでの再現、サブ PC での計測は未実施。

## 準備と実行

サブ PC に今回の perf event を含む `test-script` 機能付きの core exe と、そのビルドに対応する DLL・VST3 ホスト等を用意する。Python 3.10 以降、PowerShell 5.1、`libx264`、`libx265`、AAC エンコーダを含む FFmpeg が必要。FFmpeg は動画素材の生成にだけ使用する。本体と一緒には配布しない。

作業場所の例は `G:\step-resume`。以下はサブ PC で利用者が行う手順。

```powershell
python .\scripts\video-step-resume\generate_videos.py G:\step-resume\videos --ffmpeg C:\ffmpeg\bin\ffmpeg.exe
```

`--ffmpeg` を省略すると PATH の `ffmpeg` を使う。合成映像と 440 Hz の試験信号を組み合わせる。各動画は 40 秒・CFR で、左上に 0 始まりのフレーム番号を 6 桁の七セグメント数字で描く。フォントや drawtext は不要。試験ファイルが分かるようファイル名に解像度、codec、fps、GOP、音の有無を入れる。

| 解像度・codec | fps | GOP (フレーム) | 音声 |
|---|---:|---:|---|
| 1080p H.264 | 24 | 240 | AAC |
| 1080p H.264 | 30 | 30 | AAC |
| 1080p H.264 | 60 | 60 | AAC |
| 1080p H.264 | 60 | 600 | AAC |
| 1080p H.264 | 30 | 300 | なし |
| 4K HEVC | 30 | 300 | AAC |

固定 GOP、B フレーム有効、シーン切替によるキーフレーム追加を抑制するようエンコーダに指定している。4K HEVC の生成には時間が掛かる場合がある。生成済みファイルの上書きは拒否する。素材の実際の符号化結果は FFmpeg/ffprobe で別途確認する。

インストール済み・トレイ常駐や他の試験用 mIV を閉じ、前面ウィンドウを自動操作することを了承した上で実行する。実行中はサブ PC のデスクトップを空けておく。各動画 66 回、各回の 1.5 秒の測定と追加の待ち・シークがあるため一条件につき数十分を見込む。1 動画の上限は既定 900 秒。変更する場合は `-TimeoutSeconds` を指定する。

```powershell
$core = 'G:\step-resume\kit\mimageviewer-core.exe'
$videos = 'G:\step-resume\videos'
$out = 'G:\step-resume\results'
.\scripts\video-step-resume\run-step-resume.ps1 -CoreExe $core -VideoDir $videos -OutputDir $out -SettingsName effects-off
```

runner は毎回新しい結果ディレクトリを作り、動画 1 本につき新規 `data`、1 本だけをコピーした `fixture` を作る。`--data-dir`、`--test-script`、`--test-evidence-dir`、`--settings-override`、`--perf-log`、`--perf-log-path` と fixture フォルダを core に渡す。`MIV_NATIVE_VIDEO_PRESENT_TRACE=1` を起動時の環境に与える。長時間分の perf ログが回転で消えないよう明示 perf パスを使用する。

証拠は core exe の隣の `target\ui-smoke\runs\<run>\<動画名>` に作り、正常終了・失敗のいずれでも各動画の結果ディレクトリの `evidence` へ丸ごとコピーする。`-Python` (既定 `python`) は PATH の先頭の候補を選び、計測開始前に `--version` の成功を確認する。

対象パスと実利用の `%APPDATA%\mimageviewer` の重複を拒否し、パス上の reparse point も拒否する。雛形や出力先には試験専用の場所を使う。上限に達した場合も起動した process のハンドルだけを使って終了させる。正常終了または失敗後、`perf_events.jsonl`、`mimageviewer.log`、`trace.jsonl`（取得できたもの）、`run.json`（結果・終了コード・失敗理由）を各動画の結果ディレクトリに残す。試験データも調査用に残す。

試験音は聞こえない。runner が音量を 0.0001 (合成した音で約 −98 dBFS) にするため。音量は出力の callback で最後に掛けるだけで、サンプルの消費・時計・聞こえる位置の計算は音量で変わらない (`src/video/audio.rs`)。ミュートにしないのは、最初の音が出た記録 (`audio_epoch/first_device_output`) が 0 でないサンプルを要するため。音の機器は開いて動かし続ける。

## 音響効果の条件

`effects-off` は設定でユーザー VST3 と音量ノーマライズを無効にし、試験スクリプトの冒頭で `VideoAudioEffectsToggle` を 1 回実行する。アプリ起動時の bypass は false で、1 回の操作で mIV Sound とユーザー VST3 に共通の一時オフとなる（`src/app.rs` の `audio_effects_bypass` 初期化、`toggle_audio_effects_bypass`、`src/video/audio.rs` の `block_effects_bypassed`）。常設の safety limiter は通常の再生経路に残る。

`effects-on` は VST3 処理を有効にする。settings override には `vst3_plugins` の chain と状態も指定できるが、遅れを生むプラグインの実在するパス、プラグイン固有の保存状態、報告 latency は PC ごとに異なる。汎用の設定だけで一定の latency を持つ chain は組めないため、以下の手順で雛形を用意する。mIV Sound はこの比較では空の状態にする。

1. 試験専用の空ディレクトリ（例 `G:\step-resume\template-vst`）を作り、対応する core exe を**この data-dir の明示指定付き**で手動起動する。通常の mIV やそのプロファイルを開かない。

   ```powershell
   Start-Process -FilePath $core -ArgumentList '--data-dir','G:\step-resume\template-vst','G:\step-resume\videos'
   ```

2. 環境設定の VST3 のページで「VST3 プラグイン処理を有効にする」をオンにする。「プラグインをスキャン」でサブ PC にインストール済みの VST3 を検出し、lookahead や linear phase 等で正の latency をホストに報告するものを **1 個** chain に追加する（`src/ui_dialogs/preferences/pages.rs`）。実際に編集画面で遅れのあるモードを選ぶ。プラグインの bypass は解除する。過大な latency による自動 bypass の範囲は避ける。
3. 音付きの試験動画を開き、VST3 の GUI で動作・設定・latency を確認する。mIV Sound に効果を設定しない。保存後 GUI を閉じ、mIV も完全終了する。この試験用 `settings.db` 等の入ったディレクトリを雛形にする。
4. runner には同一の雛形を毎回指定する。雛形は読み取り元として扱われ、動画ごとの新しい data-dir にコピーされる（ログはコピー対象外）。

```powershell
.\scripts\video-step-resume\run-step-resume.ps1 -CoreExe $core -VideoDir $videos -OutputDir $out -SettingsName effects-off -TemplateDataDir G:\step-resume\template-vst
.\scripts\video-step-resume\run-step-resume.ps1 -CoreExe $core -VideoDir $videos -OutputDir $out -SettingsName effects-on -TemplateDataDir G:\step-resume\template-vst
```

遅れの根拠は、perf の `audio_epoch/plugin_reset` および `audio_dsp/handoff_reset` の `stage=user_vst`、`acknowledged=true`、`latency_frames`。`stage=effetune` は mIV Sound。`audio_out/device_format.sample_rate` または `audio_epoch/first_device_output.sample_rate` と合わせて `latency_frames / sample_rate * 1000` ms を読む。これは chain 合計なので 1 個の VST3 に絞る。個々のプラグイン名と読込時の ms は通常ログ `[VST3 PDC] plugin loaded` に出る（`src/video/dsp/mod.rs`）。perf `audio_out/pdc_change.delta_ms` は drain 側で検出した大きな PDC の変化量で、全 latency の絶対値ではない。通常ログ `Audio latency changed: ... -> ... ms source-time` は処理済み音声の合計 latency の変化である。効果が有効な状態で音を出したことを、それらの値・GUI・通常ログと併せて確認する。音付き `effects-on` で正の `user_vst` latency の承認済み reset が記録されなかった回は条件不成立として扱う。音なしは対照条件なのでこの確認を要求しない。

## 操作と測定方法

F12 別窓を有効にして全画面の native 動画を開く。`run_action` は `GridMoveFirst`・`GridOpenSelected` で開き、`select_window` で `active_immediate` の動画窓を対象にする。既存 `scripts/ui-smoke/audio-tracks.rhai` と同じ対象選択。root の native popup では egui の起動用 backdrop が消える経路があるため、対象選択と semantic action が通る別窓経路を用いる。

`src/test_script.rs` の `run_action` は Press action を、対象窓の通常の keymap 消費へ配送する。`src/ui_fullscreen.rs` の `handle_fullscreen_root_key_input_staged` は semantic action も probe し、`handle_fs_key_input_with_operation` から `handle_video_input` を通す。ここで再生・一時停止、1 コマ送り、6 種の N コマ送り、相対 seek、頭出しを消費する。`handle_video_input` から `player.toggle_play`、`player.step_frame`、`step_video_frames`、`execute_video_key_action_with_seek_outcome` へ進む（`src/ui_fullscreen.rs`、`src/app/native_video.rs`、`src/app.rs`）。中送りは keymap に既定キーがなくても semantic action として配送する。`run_action` の対象フォーカス取得を使用するため、他アプリを操作せず、デスクトップとフォーカスを試験に明け渡す。実機での経路の作動は未検証。キー配送ができなければスクリプトがタイムアウトし、残りの回は不成立に数える。

各回の開始前に `VideoSeekStart` で頭出しして Playing を待ち、相対 seek で概ね 10〜15 秒（回ごとに 1 秒ずらす）の位置に移す。40 秒素材の端を避け、長い GOP の中の位置も変える。停止は engine state の `Paused` まで待つ。各 case は 6 回、合計 66 回。

| case | 操作（全 case 共通の pause 後）|
|---|---|
| `pause` | 600 ms 置いて再生 |
| `forward_1` / `back_1` | 前／後 1 コマ、600 ms 置いて再生 |
| `forward_5` / `back_5` | 前／後 1 コマを 5 回、150 ms 間隔、600 ms 置いて再生 |
| `forward_1_immediate` / `back_1_immediate` | 前／後 1 コマ、意図的な待ちなしで再生 |
| `forward_10_rapid` | 前 1 コマを 10 回、約 33 ms の間隔、意図的な待ちなしで再生 |
| `jump_forward_medium` / `jump_back_medium` | 前／後に中送り（10 コマ）、600 ms 置いて再生 |
| `seek_back_5s` | 停止中に 5 秒手前に seek、600 ms 置いて再生 |

600 ms の case ではその後に `Paused` を観測する。即再生 case では送りの readiness を待たず、action が受け取られたら次の再生操作を送る。連続送りは Rhai の `timestamp().elapsed` で操作とマーカーに掛かった分を指定間隔から引き、残り時間だけ置く。配送時間が長い場合には実際の入力間隔は 33/150 ms を超えるので、perf の `test_script/step` マーカーから `move_span_ms` を確認する。再生後は `Playing` を観測してから 1.5 秒置く。マーカーは `trace()` の case・round・stage と `log()` の同内容により残す。後者は perf の `test_script/step.message` に同一時刻系の記録として出る。

## 出力を読む

runner は各結果ディレクトリの analyzer を自動で実行する。再解析または条件の併合もできる。

```powershell
python .\scripts\video-step-resume\analyze_step_resume.py G:\step-resume\results\effects-off-<run>
python .\scripts\video-step-resume\analyze_step_resume.py G:\step-resume\results\effects-off-<run> G:\step-resume\results\effects-on-<run> --output G:\step-resume\comparison
python -B .\scripts\video-step-resume\test_analyze_step_resume.py
```

時刻 `t` は perf の起動からの秒（1 ms 単位に丸めた値）。PTS と clock の値も秒。`src/perf.rs::event` と `scripts/analyze_perf.py` の形式を使う。出力は回ごとの `step-resume.csv`、case × 動画 × 条件の `step-resume.md` と `step-resume-summary.csv`。各指標の成立件数、中央値、最大を出す。

- `first_change_ms` は `video/play_requested` の `last_displayed_pts` から異なる PTS が初めて `native_presenter/fullscreen_present` に現れるまで。停止中 seek の絵が Playing 入場前に替わる場合も含め、`first_change_playing` で区別する。
- `playing_entered_ms` は要求から最初の `video/playing_entered` まで。中途の BufferStarved 等による再入場は最初の入場と区別する。
- `max_gap_ms` は要求直後から 1.5 秒の間に絵が変わらなかった最大の連続時間。開始境界および終了境界で区間を切る（端で途切れた停止時間は下限値）。同じ PTS の再提示は絵の変化に数えない。`stopped_frames` はこれを公称 1 コマの ms で割った比で、通常の 1 コマ間隔なら約 1。
- `max_gap_after_playing_ms` / `stopped_frames_after_playing` は Playing 入場を起点にした同じ計測。要求から入場までの待ちと、入場後のヒッチを別々に読める。
- `picture_minus_audio_ms` は Playing 入場で観測した `last_displayed_pts - audio_audible_pts` の ms。`picture_minus_audio_anchor_ms` は同じ seek 世代の readiness latch に記録されていた `audio_anchor_pts` との差。通常の Pause→Play ではこの latch が以前の音の開始位置を保持する場合がある。音なしや音声バッファ再作成直後に確認できない値は空欄。
- `late_drop` / `late_drop_after_playing` はそれぞれの 1.5 秒の `native_presenter/late_drop` の件数。
- `accepted_seeks` は要求前に実際に発行された `video/seek_override_set` の数。連続送りはアプリが前の送りの未完了を理由に拒否する場合がある。全入力の配送後に 1 件以上受理されれば計測を集計し、受理数を CSV に残す。受理ゼロは不成立とする。`paused_picture_pts` が 8〜20 秒の範囲外なら頭出しや位置移動の成立を保証できないため、その回も不成立にする。

各回の必要なマーカーや要求、入場、提示、観測時間が欠けた場合、perf の欠落・破損や条件の証拠が無い場合には不成立と理由を記録する。最初の絵が替わらないまま観測が終わった回は右側打ち切りとして、最大間隔の部分値を CSV に残す。未実行の回も各 case 6 回の予定数から数える。音声 PTS の null は許容し、該当指標の件数を減らす。異なる条件や fps を同じ case 名だけで混ぜない。`play_requested.frame_step_active` は player の既存の送りフラグ、`playing_entered.frame_step_active` は engine の送り世代の印。中送りは packet 走査後に通常の停止中 precise seek に合流するため、これらが false でも case と `accepted_seeks` から測定できる。

## 仮説の調査に使うログと限界

- 送りによる音声バッファの作り直し。`video/seek_override_set` と `audio_out/buffer_clear`（clear 前の queue 秒数）、`audio_epoch/plugin_reset`、`audio_out/pdc_change`、`audio_epoch/first_device_output` を seek serial（持つイベントのみ）と時刻で並べる。`play_requested` と `playing_entered` および毎提示の clock / audible PTS の差を見る。`audio_audible_pts` は既存の PCM drain の診断値で、物理的にスピーカーから聞こえた瞬間の測定値ではない。出力機器の内部遅延を含めた実音の測定には別の計測が必要。
- 送りの decode 待ち。`play_requested.engine_state`、`is_seeking`、要求→入場、`video/seek_override_set`、`video/seek_override_clear`、`video/frame_jump`（中送りの packet 走査）を照合。codec/GOP による差を見る。
- pause park。`video/pause_park` は既存の 50 ms sleep に入る経路の間引き付き診断。通常ログの `pause park exit` と時刻を照合する。各 sleep の開始・終了を全件記録しているわけではない。要求時の player の `video_rx_len` と提示側の既存 `queue_len` は別々のキューの観測値である。
- 音声機器。`audio_out/device_request`、`device_open`、`output_ready` は起動経路の記録。`audio_out/snapshot` の `callback_count_delta`、`callback_interval_ms_latest`、`callback_late_ms_max`、`silence_ms_last_sec` と `audio_epoch/first_device_output` を読む。snapshot は 1 秒単位で、初回の callback の厳密な起床時間にはならない。通常の停止→再生は機器の新規 open を伴わない場合がある。

native present の時刻はアプリで successful present を記録した時刻であり、モニターが実際に画素を更新した時刻ではない。全提示を記録する perf ログ自体にも計測費用がある。単一の動画・単一の対象窓に限定しているので、seek serial の相関や serial を持たない late drop の集計が可能。連続読書・通常の root popup の OS キー入力・複数動画間の競合はこの測定範囲外。実アプリの起動と Rust ビルド・テストはこの実装作業では行っていない。
