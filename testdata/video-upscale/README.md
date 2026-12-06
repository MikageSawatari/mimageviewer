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

## mjpeg-clean.avi / mjpeg-damaged.avi

Both files are 87,502 bytes. Synthetic changing gray video, 640x480,
30000/1001 fps, 30 progressive MJPEG frames, with 1 second of 8 kHz mono
PCM audio. No camera footage or third-party material is used.

Regenerate from this directory using FFmpeg CLI 9.0.2 and Python 3:

```powershell
ffmpeg -hide_banner -loglevel error -n -f lavfi -i "nullsrc=size=640x480:rate=30000/1001,geq=lum='32+mod(N*7,180)':cb=128:cr=128" -f lavfi -i "sine=frequency=440:sample_rate=8000" -t 1 -c:v mjpeg -q:v 31 -pix_fmt yuvj420p -c:a pcm_s16le -threads:v 1 mjpeg-clean.avi
python damage_mjpeg.py mjpeg-clean.avi mjpeg-damaged.avi 8,12,13,14,20,21,30
```

The small Python script walks the RIFF/LIST chunks, finds each video packet
(`00dc` starting with JPEG SOI), and replaces its first 600 bytes with zeros.
Chunk sizes, indexes, video timestamps and all audio bytes stay unchanged.
The damaged positions (1-based) cover an isolated frame, consecutive frames,
the last and first frames of adjacent 10-frame segments, and the final frame.
The first-frame failure test damages packet 1 of a temporary copy of the clean
fixture using the same operation, so another binary fixture is unnecessary.

The clean file is the independent decode oracle. Tests replace the expected
pixels at those positions with the previous pixels and compare the entire
sequence, including after segment resume. FFmpeg CLI decoding of the damaged
file reports seven `InvalidData` packet-submission errors; verification against
the bundled DLLs belongs to the Rust tests on the shared runner.
