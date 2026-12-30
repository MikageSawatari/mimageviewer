# NONREF preroll fixtures (§1.1390)

These five files contain only generated video, 320×192, yuv420p,
25 fps, four seconds before VFR filtering, with a single initial keyframe.
No third-party material or audio is used.

Equivalent generation recipes (encoder versions affect the exact bytes):

```sh
ffmpeg -f lavfi -i testsrc2=size=320x192:rate=25:duration=4 -an -c:v libx264 -crf 30 -g 100 -sc_threshold 0 -bf 3 -x264-params b-pyramid=normal:b-adapt=0 -pix_fmt yuv420p h264_pyramid.mp4
ffmpeg -f lavfi -i testsrc2=size=320x192:rate=25:duration=4 -vf "select='not(between(n,31,36)+between(n,60,72))'" -fps_mode vfr -an -c:v libx264 -crf 30 -g 100 -sc_threshold 0 -bf 3 -x264-params b-pyramid=normal:b-adapt=0 -pix_fmt yuv420p h264_vfr.mp4
ffmpeg -f lavfi -i testsrc2=size=320x192:rate=25:duration=4 -an -c:v libx265 -crf 32 -x265-params keyint=100:min-keyint=100:scenecut=0:bframes=4:b-adapt=0 -pix_fmt yuv420p hevc_one_layer.mp4
ffmpeg -f lavfi -i testsrc2=size=320x192:rate=25:duration=4 -an -c:v libx265 -crf 32 -x265-params keyint=100:min-keyint=100:scenecut=0:bframes=8:b-adapt=0:temporal-layers=5 -pix_fmt yuv420p hevc_five_layers.mp4
```

For `h264_no_reorder_info.mp4`, copy `h264_pyramid.mp4` and change the SPS
VUI `bitstream_restriction_flag` to zero, followed by RBSP trailing bits.
In the supplied byte stream the four bytes at file offset 71350 (zero based)
are `f1 42 99 60` in the original and `40 00 00 00` in the modified file.
For a regenerated file, locate the flag from the SPS syntax rather than
reusing these offsets. The original and modified fixtures have identical
sample sizes. The x265 encoder adjusts the effective B-frame count when
five temporal layers are selected; the supplied file advertises five layers.

Expected NONREF admission:

| File | Admission |
| --- | --- |
| h264_pyramid.mp4 | yes |
| h264_vfr.mp4 | yes |
| h264_no_reorder_info.mp4 | no |
| hevc_one_layer.mp4 | yes |
| hevc_five_layers.mp4 | no |

The timestamp-mismatch regression mutates one packet PTS in memory, using
the original `h264_pyramid.mp4`; no corrupted-timestamp file is stored here.
