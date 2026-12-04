# video-upscale fixtures

Small synthetic inputs for the offline video upscale tests (backlog 1.984,
`docs/video-upscale-plan-drift-994.md`). No people or real footage.

## valid-variable-timing-mpeg2.ts

- 78,208 bytes, SHA-256 `E7ECF35C8A6EDED914184837B289D56AE26BBB217DB149CB4B6370C5F2725D4C`
- MPEG-2 video in MPEG-TS, 64x64, 48 frames, one key frame. From the second
  second on, timestamps are delayed by one second, so `duration x avg fps`
  (3 s x 24 = 72) over-estimates the real frame count (48).
- Generated with FFmpeg CLI 9.0.2 (a different FFmpeg build may produce
  different bytes; re-check the frame count if regenerated):

```powershell
ffmpeg -hide_banner -loglevel error -n -f lavfi -i 'testsrc2=size=64x64:rate=24' -frames:v 48 -vf 'setpts=PTS+floor(N/24)/TB' -fps_mode vfr -c:v mpeg2video -g 500 -bf 2 -an valid-variable-timing-mpeg2.ts
```
