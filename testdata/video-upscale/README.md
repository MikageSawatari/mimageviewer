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

## mjpeg-interlaced-clean.avi / mjpeg-interlaced-damaged.avi

Both are 13,804 bytes, six video packets at 30000/1001 fps, with no audio.
Each `00dc` packet contains two separate 640x240 baseline JPEGs, one per field.
The AVI main header, stream rectangle and bitmap header specify 640x480.
The changing gray level distinguishes the alternating lines of the two fields.

Regenerate with FFmpeg CLI 9.0.2 and Python 3:

```powershell
python make_interlaced_mjpeg.py
```

The script runs this FFmpeg command, captures the JPEGs in memory, then writes
the small RIFF AVI header, six two-JPEG chunks, and the index itself:

```powershell
ffmpeg -hide_banner -loglevel error -f lavfi -i "nullsrc=size=640x240:rate=30000/1001,geq=lum='32+N*15':cb=128:cr=128" -frames:v 12 -c:v mjpeg -q:v 31 -pix_fmt yuvj420p -threads:v 1 -f image2pipe pipe:1
```

For the damaged copy, packet 3's second JPEG keeps its SOF0 marker but the
height bytes are set from 240 to 0. This reliably makes the CLI report
`Error submitting packet to decoder: Invalid data found when processing input`.
Erasing that field's entire header instead can silently discard the field and
does not exercise this error path. Both copies retain the same chunk sizes.

CLI decoding of the clean input returns six 640x480 frames while reporting
`interlaced_frame=0`, reproducing why output-frame flags cannot identify these
two-field packets. Rust tests check the decoded height and alternating field
lines, and require an error without replacement on the damaged input. Execution
against the bundled DLLs is left to the shared runner.

## mjpeg-format-change.avi / mjpeg-size-change.avi

Regression fixtures for handling mid-stream pixel-format and size changes after
the fix for the 5ch report ">>60" (`RGBA変換に失敗しました: Input changed`,
`docs/video-upscale-plan-drift-994.md` section 13.7). Synthetic `testsrc2`, no audio.
Tests compare every AI input with an independent BILINEAR conversion to the job
size, check output dimensions and frame count, and cover segment boundaries,
resume, and resize notices. The size-change fixture also supplies a temporary
damaged-packet variant to check replacement and resize notice ordering.

- `mjpeg-format-change.avi` (27,016 bytes, SHA-256 `9B7A1E9C8B8E78C6290194C642BF43161E4E4065E86B1B09160097E8089ED028`):
  six 160x120 yuvj420p frames, then six 160x120 yuvj422p frames.
- `mjpeg-size-change.avi` (19,910 bytes, SHA-256 `05EE7E2C8B409A6CA4F8F10DCDBEFD0A56D677B8461AF1B761616E7943E3F2D9`):
  six 160x120 frames, then six 80x60 frames.

Both are two MJPEG clips at 30000/1001 fps joined with stream copy. Regenerate with FFmpeg CLI 9.0.2
from this directory (a different FFmpeg build may produce different bytes):

```powershell
New-Item -ItemType Directory gen-tmp | Out-Null
ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=160x120:rate=30000/1001" -frames:v 6 -c:v mjpeg -q:v 31 -pix_fmt yuvj420p -threads:v 1 gen-tmp/a.avi
ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=160x120:rate=30000/1001" -frames:v 6 -c:v mjpeg -q:v 31 -pix_fmt yuvj422p -threads:v 1 gen-tmp/b.avi
ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=80x60:rate=30000/1001" -frames:v 6 -c:v mjpeg -q:v 31 -pix_fmt yuvj420p -threads:v 1 gen-tmp/c.avi
Set-Content gen-tmp/l1.txt "file 'a.avi'`nfile 'b.avi'"
Set-Content gen-tmp/l2.txt "file 'a.avi'`nfile 'c.avi'"
ffmpeg -hide_banner -loglevel error -n -f concat -safe 0 -i gen-tmp/l1.txt -c copy mjpeg-format-change.avi
ffmpeg -hide_banner -loglevel error -n -f concat -safe 0 -i gen-tmp/l2.txt -c copy mjpeg-size-change.avi
Remove-Item -Recurse gen-tmp
```

The damaged-SOF variants (packet 8 height 480 -> 240, or first-component sampling 0x22 -> 0x21)
are made inside the tests from a copy of `mjpeg-clean.avi`, so no extra binary fixture is needed.
