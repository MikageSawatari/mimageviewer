# §1.987 seek 要求を検査するテストの受け取り手 (2026-12-04)

## コードから確かめた原因と選択

`selection_player_with_demux_at_eof_fixture` は本物の demux を起動する。EOF の待機は
`peek_seek_request_pending` を読み、外側のループで `take_seek_request` により要求を取る。
`fail_next_demux_seek_for_test` は失敗を一度だけ注入し、forward retry は行わない。
失敗時は serial を interrupted にし、override を解除し、Flush と音声会計リセットを経て
通常の読み取りへ戻る。demux は終了せず、再び EOF 待機・seek 取り出しへ到達できる。

`real_demux_seek_failure_retires_selection_base` はその demux と同じ clock の要求を直接取っていた。
`select_audio_track(1)` の発行とテストの take の間に demux が取れば None になる。
製品での破壊的な取り出しは demux 一か所のみ。実行による再現・改善確認は今回行っていない。

失敗を demux に処理させた後、`own_seek_requests_for_test` で将来の要求の受け取り手をテストへ移す。
所有の変更と demux の確認・take は同じ seek_request mutex の下なので、確認と take の隙間が残らない。
追加分岐・所有フラグ・API は `#[cfg(test)]` 内。製品ビルドは従来の take を使う。
待機・retry・sleep は追加していない。

cancel + join は選ばなかった。`DecodeHandles` は demux の JoinHandle を保持せず、
cancel は音声 lane などの終了にも波及する。受け取り手だけ移す方が小さく、
`select_audio_track` が参照する metadata・selection・engine state・再生意図・表示 PTS・seek state を保てる。
失敗した serial は interrupted のため `configuration_seek_base_secs` は発行済み 5.0 ではなく
表示済み 4.0 を返す。テストにも発行前の 4.0 の assertion を追加した。

## 同型の経路の棚卸し

同じ fixture の利用テスト:

- `real_demux_seek_failure_retires_selection_base`: 要求を検査する唯一の正値 take。今回修正。
- `real_short_stream_demux_exhausted_pause_resume_keeps_output_position`: helper
  `assert_resume_without_seek` から None を検査する。seek 自体を発行しない契約で、同時に
  serial が 0 のままであることも検査するので、demux が誤発行を先に取っても隠せない。
- `audio_select_after_demux_eof_switches_real_pcm_at_playback_start`
- `audio_select_before_last_frame_reenters_playing_through_real_actor`
- `near_last_frame_switch_plays_and_reaches_eof_with_real_pump_and_display`
- `audio_only_near_end_switch_reaches_eof_with_real_pump`

最後の四つは take せず、実際の PCM・frame・engine event を観測し、demux が唯一の受け取り手。

`src/video` のその他の take も検索した:

- `selection_player` / `short_stream_before_end` / `playback_start_test_player` /
  `audio_only_paused_seek_player` / `loading_resume_player` を使うテストは disconnected の clock で、demux を起動しない。
- `timeline_origin_player_seek_relative_and_engine_eof_use_media_duration` と
  `timeline_origin_player_defers_late_audio_and_adopts_it_inside_media_range` は実 demux session から
  metadata を受け取るが、take の対象 player は `player_for_info` の別の disconnected clock。
- `transcript_saved_media_time_is_used_before_metadata_and_across_track_changes` と
  `transcript_nonzero_ts_origin_uses_saved_media_seconds_and_normal_player_clamp`、
  `selected_track_is_pending_before_seek_publication_and_pump_processing` も disconnected player。
- decoder の `packet_read_between_live_serial_and_seek_publication_stays_stale` /
  `audio_only_seek_advances_after_audio_flush` は FFmpeg 入力をテスト自身で扱い、demux thread を起動しない。
  `audio_flush_disconnect_keeps_video_seek_and_advances_serial` と
  `mpeg_keyframe_seek_held_target_video_passes_a_full_audio_lane_with_no_old_pending` は packet/channel の模擬経路。
  clock・engine actor の unit test も demux を起動しない。

追加の同型競合は見つからなかった。実 demux を使う sibling 四件への seam 適用は不要。

## runner への引き継ぎ

変更テスト: `real_demux_seek_failure_retires_selection_base`。
追加テスト: `seek_request_test_ownership_blocks_only_demux_consumption`。

まず次の nextest filter を使う (この作業では未実行):

```text
test(real_demux_seek_failure_retires_selection_base) or test(seek_request_test_ownership_blocks_only_demux_consumption)
```

関連確認は上記 fixture 利用の残り五件。コンパイル・テスト・独立レビュー・実機確認は未実施。
