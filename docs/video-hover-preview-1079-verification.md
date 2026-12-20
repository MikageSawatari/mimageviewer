# 一覧の動画プレビュー: 実装後の検証引き継ぎ

正本: [設計 §10.4 / §13](video-hover-preview-1079-plan.md)。
この記録は検証手順であり、コンパイル・Rust テスト・PNG 比較・実機計測の成功記録ではない。
実装作業ツリーでは cargo、製品起動、コミットを行っていない。

## 共有 runner

まず下記の絞り込みを実行する。既存の試作 probe / ignore テストは残してある。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/list_video_preview|grid_preview|video_preview_|video_hover_preview|main_drop_target/)'
cargo nextest run -p mimageviewer --test integration -E 'test(/list_video_preview/)'
```

設定欄のスナップショットは library の
`video_hover_preview_setting_tests::gpu_tests`、セルのスナップショットは integration の
`ui_snapshot::list_video_preview_meter_{on,off}_{light,dark}`。
PNG は設計担当が `UPDATE_SNAPSHOTS=1` で生成し、画像を確認した後、通常比較を実行する。
セル fixture には元のサムネイル、公開中のコマ、縦長、小セル、利用者の回転、切り取りの半透明を含む。
設定欄は明暗の ON / OFF を確認する。

関連回帰として library の `thumbnail` / `tile_thumbnail` / `seek_strip` / `marker` /
`clockless_transcode` を既存 runner の有効な検証記録と照合し、必要な不足分を実行する。
最終 gate と検証バイナリ作成は [ビルド・テスト方針](development-build-and-test.md) に従い設計担当が行う。

### 1 回目のレビュー対応で追加したテスト

指摘はすべて採用。SAR は stream の有効値が codecpar に無い場合の実装を修正し、
生成動画の期待 `(64, 16)` は維持した。PNG は生成していない。以下は追加定義で、実行結果ではない。

- `grid_preview_vfr_skipped_tail_preserves_public_frame_duration`
- `grid_preview_publication_time_excludes_notification_delay`
- `grid_preview_cancel_before_and_during_attributes_never_opens`
- `grid_preview_cancel_before_worker_start_is_normal_completion`
- `list_video_preview_repaint_observer_covers_every_deadline`
- `list_video_preview_direct_unmarked_target_cancels_active_and_dwell`
- `list_video_preview_path_alone_switches_session_identity`
- `list_video_preview_handler_rendered_popup_blocks_but_tooltip_keeps_dwell`
- `list_video_preview_connection_logic_ui_and_two_pass_preserve_session_and_dwell_clock`
- `list_video_preview_connection_logic_only_cancels_and_same_frame_ui_cannot_restart`
- `list_video_preview_connection_ui_without_thumbnail_grid_finishes_session`
- `list_video_preview_connection_geometry_column_change_cancels_before_same_cell_service`

### 実機計測で見つかった待ち遅れの累積への対応

`due = max(予定, 前の due + 1/30)` と、実際の待ちの目標
`max(due, 前の wall + 1/60)` を分けた。持ち越す due は wall の下限を適用する前の値。
0.5 秒での置き直しとメディア時刻の間引きは維持する。
EOF は **実際の公開時刻 wall** から待つ。due へ揃えると、最後に公開したコマが遅れた分だけ
表示時間が短くなるため。末尾の長さ・繰り返し時のリセットの規則は変えない。

追加した偽時計テスト（Rust 実行結果ではない）:

- `grid_preview_timer_lateness_does_not_accumulate_at_30_fps`: 8 / 15 ms の待ち遅れ、10 秒で 295 枚以上、置き直し 0。
- `grid_preview_short_read_stall_catches_up_then_follows_schedule`: 300 ms 停止後、1/60 秒下限を保って追いつき、予定へ戻る。
- `grid_preview_25_and_60_fps_keep_media_thinning_and_cadence`: 25 / 60 fps の公開数、間引き、時刻を確認。
- `grid_preview_eof_hold_uses_actual_wall_despite_timer_lateness`: 最後のコマの表示時間を actual wall から確保。

旧式と新式の数式モデルでは、10 秒・待ち遅れ 8 ms で 242 枚 / 300 枚、15 ms で 207 枚 / 300 枚。
新式の置き直しはいずれも 0 回。旧式では 295 枚の条件を満たせない。
共有 runner では既存の EOF / VFR / 長待ち / 置き直しテストも含め、`test(/grid_preview/)` を実行する。
その後の実機計測では同じ 30 fps 動画で公開数と置き直し回数を再確認する。

## OFF / ON の実機比較

2 回目のレビュー対応では EOF の表示時間を「最後の decode 時刻 + その直前との decode 間隔 − 最後の公開時刻」
（全体を最小 1/30 秒にする）へ修正した。公開同士の間隔は使わない。
既存 `grid_preview_vfr_skipped_tail_preserves_public_frame_duration` の期待も修正し、次のテストを追加した。
ここに記したのは追加定義であり、実行結果ではない。

- `grid_preview_eof_cycle_uses_decoded_media_end_at_60_and_30_fps`
- `grid_preview_real_worker_wakes_only_for_frame_and_exit`
- `list_video_preview_limit_is_reserved_without_frames_in_every_open_state`
- `list_video_preview_connection_tray_close_in_logic_blocks_same_frame_motion`

セル fixture は既存 9 セルの後ろに「タグなし・80%」を追加し、画像の高さを拡張した。
線の描画順は変えていない。共有 runner では既存 4 件のセル PNG を再生成して目視・通常比較する。

実行担当: メイン PC は設計担当（隔離した data-dir）、サブ PC / サブ PC2 は統括経由。
対話操作は [実機検証の手順](interactive-release-verification.md) に従って事前に実行承認を得る。

1. 同じビルド、一覧、動画、窓サイズ、列数、DPI、電源条件を使う。サムネイル生成が落ち着いた後に測る。
   `--perf-log` を有効にし、設定 OFF / ON ごとにログとプロセス CPU の採取区間を記録する。
2. 各設定で、動画へマウスを動かして止める。ON は `activate` → `open` → `first_frame` で起動時間を確認する。
   最初のコマの後の安定した同じ長さの区間（例: 10 秒）を比較する。60 秒の上限をまたがない。
   OFF は同じ動画上で同じ待ち・同じ長さを採る。OFF→ON の順番の影響を確認するため順番も入れ替える。
3. `cat=list_video_preview` の `progress` / `end` はセッション開始からの累積値。
   `publications`、`decoded_frames`、`texture_uploads`、`root_frames`、`reanchors` の区間差をそれぞれ数える。
   公開と decode、テクスチャ差し替え、ROOT 描画を同じ数として扱わない。
   OFF / ON の ROOT 描画数は、同区間の既存 `frame/root_outside` を数える。
   preview 独自の `root_frame` / `root_pass` 毎フレームイベントは出さない。
   session の `root_frames` は開始時からの `cumulative_frame_nr_for(ROOT)` の差で、
   `progress` / `end` のときだけ取得する。既存 frame の時刻と `texture_upload` の frame を照合して区間を揃える。
   session の `end` は owner だけが出し、その時点で player が Failed なら reason=failed。
   worker の失敗は別名の `failed` イベントで記録する。
   `open` / `first_frame` は worker 作成からの ms、`activate` は最後の動きからの dwell_ms と枠待ちの permit_wait_ms。
4. 同区間のプロセス CPU 時間差 / 実時間を比較する。`worker_cpu_ms` は worker 自身だけで、
   FFmpeg の frame threads と UI を含まないため、合計 CPU の代用にはしない。
   既存 `frame/root_outside` 等の UI 時間は同区間の中央値・p95・最大を比較する。
5. プレビュー中にスクロールを開始する試行と、同じ動画をクリックして全画面を開く試行を別に行う。
   OFF でも同じ操作を同じ回数行い、入力から最初の表示変化までの時間を既存 input / frame / presenter 記録と
   採取した表示トレースで照合する。worker 停止の `end(reason=scroll/button)` までの時間だけで
   表示の応答時間を代用しない。各試行の開始・終了時刻と外れ値の理由を残す。
6. 上限、フォーカス喪失、最小化、トレイ、モーダル、スクロール、外部ドラッグで元のサムネイルへ戻り、
   戻った後は新しいマウス移動まで始まらないことも確認する。

比較表には公開 / decode / 差し替え / ROOT frame の毎秒数、プロセス CPU、
UI 時間、スクロール開始・全画面クリックの応答時間を OFF / ON 並記する。
計測前に受け入れ済みとは扱わない。

## OFF / ON の実測 (2026-12-20、サブ PC2)

測った人: サブ PC2 担当 (Remote Control の Claude Code)。perf ログの集計: 設計担当 (ClaudeCode)。
機械: サブ PC2 (ノート PC、RTX 3080 Laptop、AC 電源)。窓は最大化・6 列、合成のテスト動画 9 本の一覧。
ビルド: `feat/video-hover-1079-v65` の dev-runtime (1 回目 a00122eee、2 回目 cb16bc104)。CPU はプロセス全体の CPU 時間を 20 秒ずつ取った値 (1 コア比)。
UI の時間は同じ区間の既存の `frame/root_outside` (run_ui + tessellate + gpu_textures + gpu_present)。

### 1 回目で見つかった問題 (直した)

1080p 30 fps の動画で公開が約 24 枚/秒、置き直しが約 2.7 秒ごと (40 秒で 15 回)。待ちから戻る時刻の遅れ (平均約 8 ms) が
「前の実際の公開 + 1/30 秒」の下限で積み重なっていた。設計 §3.3 の 4 を直し (`due + 1/30`・`wall + 1/60`)、6013bceec で実装した。

### 2 回目 (cb16bc104) の結果

| 区間 (20 秒) | CPU (1 コア比) | ROOT の描画 / 秒 | テクスチャの差し替え / 秒 | UI の時間 中央値 / p95 (ms) |
| --- | ---: | ---: | ---: | ---: |
| 待機 (一覧の外) | 0.9 % | 0 | 0 | - |
| 1080p H.264 30 fps OFF (2 回) | 0.7 % / 0.3 % | 0 | 0 | - |
| 1080p H.264 30 fps ON (2 回) | 26.6 % / 28.2 % | 30.0 | 30.0 | 3.24 / 3.80 |
| 4K HEVC 30 fps OFF | 0.3 % | 0 | 0 | - |
| 4K HEVC 30 fps ON | 63.9 % | 30.0 | 30.0 | 3.40 / 3.95 |
| 720p 60 fps ON | 34.3 % | 30.0 | 29.9 | 3.24 / 3.80 |

- セッションの終わりの記録: 01 (40 秒) 公開 1,200 枚・置き直し 0、01 (60 秒の上限) 1,800 枚・0、02 4K (46.6 秒) 1,396 枚・0、
  04 60 fps (48.8 秒) decode 2,923 枚・公開 1,461 枚 (間引きで 30 枚/秒)・0。
- サブ PC2 担当が再生中のセルを画面録画で 6 秒撮り、変わったコマを数えた: 01・02・04 とも 192 コマ中 180 前後 (約 30 枚/秒)。
  目で見た滑らかさは RDP 越しで 1 回目との違いは分からなかった (サブ PC2 担当)。
- 1 回目 (a00122eee) の同じ区間: 1080p ON 20.9 % / 19.9 %、4K ON 52.7 % (公開が約 24 枚/秒だった分だけ低い)。
- OFF は待機と同じ水準で、プレビューの仕事は起きていない。ON の負担はほぼ worker の decode と縮小で、UI の 1 フレームは約 3.2〜3.4 ms。
- 操作の応答 (1 回目、サブ PC2 担当): ホイールで毎回止まって元に戻った (一覧は窓に収まり動かない配置)。全画面は ON・OFF とも 1 秒以内に開き、
  目で見た差は分からなかった。閉じた後、一覧の再生は続いていなかった。
- 止まるべきとき (1 回目、サブ PC2 担当): 60 秒の上限・繰り返し・1 コマの動画・縦長・音が出ないこと (音声セッションの peak 0)・前面から外す・
  最小化・右クリックのメニュー・環境設定・速く横切る、が合格。webm は mIV が一覧に出さない形式で未確認。外からのドラッグは許可が取れず未確認。

### 既定の ON / OFF の判断 (2026-12-20、利用者)

上の計測値 (ON で 1080p 約 27%・4K 約 64%、1 コア比、ホバー中だけ) を統括が利用者へ示し、既定は ON のままと決まった。
利用者の言葉 (統括経由): 「既定はONのままでお願いします」。
