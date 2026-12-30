#!/usr/bin/env python3
"""Generate small synthetic audio-track fixtures using the system ffmpeg."""

from __future__ import annotations

import argparse
import json
import subprocess
from pathlib import Path


DEFAULT_OUTPUT = Path(__file__).resolve().parents[2] / "testdata" / "audio-tracks"
VIDEO_SOURCE = "testsrc2=size=160x90:rate=10:duration=6"
VIDEO_OPTIONS = ["-c:v", "mpeg4", "-q:v", "5"]


def run_ffmpeg(output: Path, *arguments: str) -> None:
    subprocess.run(
        ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *arguments, str(output)],
        check=True,
    )


def generate_multi_timebase(output: Path) -> None:
    run_ffmpeg(
        output / "multi-timebase.mp4",
        "-f", "lavfi", "-i", VIDEO_SOURCE,
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=6",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=44100:duration=6",
        "-f", "lavfi", "-i", "sine=frequency=1320:sample_rate=32000:duration=6",
        "-filter_complex",
        "[1:a]volume=6dB,aformat=channel_layouts=stereo[a0];"
        "[2:a]volume=0dB,aformat=channel_layouts=5.1[a1];"
        "[3:a]volume=-6dB[a2]",
        "-map", "0:v", "-map", "[a0]", "-map", "[a1]", "-map", "[a2]",
        *VIDEO_OPTIONS,
        "-c:a", "aac",
        "-b:a:0", "48k", "-b:a:1", "128k", "-b:a:2", "48k",
        # The MP4 muxer exposes these as `name` tags, not `title` in ffprobe.
        "-metadata:s:a:0", "language=jpn",
        "-metadata:s:a:0", "title=日本語 440Hz",
        "-metadata:s:a:1", "language=eng",
        "-metadata:s:a:1", "title=English 880Hz",
        "-disposition:a:0", "0",
        "-disposition:a:1", "default",
        "-disposition:a:2", "0",
        "-shortest",
    )


def generate_multi_audio_only(output: Path) -> None:
    run_ffmpeg(
        output / "multi-audio.m4a",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=6",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=44100:duration=6",
        "-map", "0:a", "-map", "1:a", "-c:a", "aac", "-b:a", "48k",
        "-metadata:s:a:0", "language=jpn",
        "-metadata:s:a:1", "language=eng",
        "-disposition:a:0", "0",
        "-disposition:a:1", "default",
    )


def generate_range_fixture(output: Path, container: str) -> None:
    """Long A/video, short B, and a late MKV track to test unknown end."""
    common = [
        "-f", "lavfi", "-i", "testsrc2=size=64x36:rate=2:duration=20",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=20",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=44100:duration=6",
    ]
    if container == "mp4":
        run_ffmpeg(
            output / "range-mp4.mp4",
            *common,
            "-filter_complex", "[2:a]asetpts=PTS+4/TB[late]",
            "-map", "0:v", "-map", "1:a", "-map", "[late]",
            "-c:v", "mpeg4", "-q:v", "10", "-c:a", "aac", "-b:a", "32k",
            "-disposition:a:0", "default", "-disposition:a:1", "0",
        )
    else:
        run_ffmpeg(
            output / "range-mkv.mkv",
            *common,
            "-f", "lavfi", "-i", "sine=frequency=1320:sample_rate=32000:duration=6",
            "-filter_complex", "[3:a]asetpts=PTS+4/TB[late]",
            "-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "[late]",
            "-c:v", "mpeg4", "-q:v", "10",
            "-c:a:0", "aac", "-b:a:0", "32k",
            "-c:a:1", "flac", "-c:a:2", "flac",
            "-disposition:a:0", "default", "-disposition:a:1", "0",
            "-disposition:a:2", "0",
        )


def generate_tail_audio(output: Path) -> None:
    """Final video frame at 5.9 s, with enough audio beyond it to switch."""
    run_ffmpeg(
        output / "tail-audio.mkv",
        "-f", "lavfi", "-i", VIDEO_SOURCE,
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=6.8",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=44100:duration=6.8",
        "-map", "0:v", "-map", "1:a", "-map", "2:a",
        *VIDEO_OPTIONS, "-c:a", "aac", "-b:a", "48k",
        "-disposition:a:0", "default", "-disposition:a:1", "0",
    )


def generate_head_audio(output: Path) -> None:
    """Sixty seconds of video with exactly 5,280 PCM samples at its head."""
    path = output / "head-audio.mkv"
    run_ffmpeg(
        path,
        "-f", "lavfi", "-i", "testsrc2=size=64x36:rate=30:duration=60",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=0.11",
        "-map", "0:v", "-map", "1:a",
        "-c:v", "mpeg4", "-q:v", "10", "-bf", "0",
        "-c:a", "pcm_s16le", "-ac", "1",
    )
    probe = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-count_packets",
        "-show_streams", "-show_format", "-of", "json", str(path),
    ]))
    video, audio = probe["streams"]
    if (
        video["codec_type"] != "video" or video["codec_name"] != "mpeg4"
        or (video["width"], video["height"]) != (64, 36)
        or video["avg_frame_rate"] != "30/1"
        or int(video["nb_read_frames"]) != 1800
        or int(video["nb_read_packets"]) != 1800
        or float(probe["format"]["duration"]) != 60.0
        or audio["codec_type"] != "audio" or audio["codec_name"] != "pcm_s16le"
        or int(audio["sample_rate"]) != 48000 or audio["channels"] != 1
        or float(audio["start_time"]) != 0.0
        or audio["tags"]["DURATION"] != "00:00:00.110000000"
    ):
        raise ValueError(f"{path}: unexpected stream format or duration")
    frames = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "a:0", "-show_frames",
        "-show_entries", "frame=nb_samples", "-of", "json", str(path),
    ]))["frames"]
    samples = sum(int(frame["nb_samples"]) for frame in frames)
    if samples != 5280:
        raise ValueError(f"{path}: expected 5280 decoded audio samples, got {samples}")
    print(f"{path}: 60 s, 1800 video packets/frames, {samples} PCM samples, {path.stat().st_size} bytes")


LYRICS_FIXTURES = (
    # (extension, metadata key, file name stem, lyrics text)
    ("mp3", "lyrics", "timed", "[00:00.00]trial lyrics"),
    ("mp3", "lyrics", "plain", "trial lyrics"),
    ("flac", "LYRICS", "timed", "[00:00.00]trial lyrics"),
    ("flac", "LYRICS", "plain", "trial lyrics"),
    ("m4a", "lyrics", "timed", "[00:00.00]trial lyrics"),
    ("m4a", "lyrics", "plain", "trial lyrics"),
)


def generate_lyrics(output: Path) -> None:
    """0.1 s of silence carrying the container's native lyrics tag (USLT / LYRICS / ©lyr)."""
    for extension, key, stem, text in LYRICS_FIXTURES:
        run_ffmpeg(
            output / f"lyrics-{stem}.{extension}",
            "-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono",
            "-t", "0.1",
            "-metadata", f"{key}={text}",
        )


def generate(output: Path) -> None:
    output.mkdir(parents=True, exist_ok=True)
    generate_lyrics(output)
    run_ffmpeg(
        output / "multi.mkv",
        "-f", "lavfi", "-i", VIDEO_SOURCE,
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=6",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=44100:duration=6",
        "-f", "lavfi", "-i", "sine=frequency=1320:sample_rate=32000:duration=6",
        "-filter_complex",
        "[1:a]volume=6dB,aformat=channel_layouts=stereo[a0];"
        "[2:a]volume=0dB,aformat=channel_layouts=5.1[a1];"
        "[3:a]volume=-6dB[a2]",
        "-map", "0:v", "-map", "[a0]", "-map", "[a1]", "-map", "[a2]",
        *VIDEO_OPTIONS,
        "-c:a:0", "aac", "-b:a:0", "48k",
        "-c:a:1", "ac3", "-b:a:1", "192k",
        "-c:a:2", "flac",
        "-metadata:s:a:0", "language=jpn",
        "-metadata:s:a:0", "title=日本語 440Hz",
        "-metadata:s:a:1", "language=eng",
        "-metadata:s:a:1", "title=English 880Hz",
        "-disposition:a:0", "0",
        "-disposition:a:1", "default",
        "-disposition:a:2", "0",
        "-shortest",
    )
    generate_multi_timebase(output)
    generate_multi_audio_only(output)
    generate_range_fixture(output, "mp4")
    generate_range_fixture(output, "mkv")
    generate_tail_audio(output)
    generate_head_audio(output)
    run_ffmpeg(
        output / "single.mp4",
        "-f", "lavfi", "-i", VIDEO_SOURCE,
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=6",
        "-map", "0:v", "-map", "1:a", *VIDEO_OPTIONS,
        "-c:a", "aac", "-b:a", "48k", "-shortest",
    )
    run_ffmpeg(
        output / "short-audio.mp4",
        "-f", "lavfi", "-i", VIDEO_SOURCE,
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1",
        "-map", "0:v", "-map", "1:a", *VIDEO_OPTIONS,
        "-c:a", "aac", "-b:a", "48k",
    )
    run_ffmpeg(
        output / "silent.mp4",
        "-f", "lavfi", "-i", VIDEO_SOURCE,
        "-map", "0:v", *VIDEO_OPTIONS, "-an",
    )
    run_ffmpeg(
        output / "audio-only.flac",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=6",
        "-c:a", "flac",
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, nargs="?", default=DEFAULT_OUTPUT)
    only = parser.add_mutually_exclusive_group()
    only.add_argument(
        "--only-lyrics",
        action="store_true",
        help="regenerate only the lyrics-*.{mp3,flac,m4a} fixtures",
    )
    only.add_argument(
        "--only-head-audio",
        action="store_true",
        help="regenerate only head-audio.mkv",
    )
    args = parser.parse_args()
    if args.only_lyrics:
        args.output.mkdir(parents=True, exist_ok=True)
        generate_lyrics(args.output)
    elif args.only_head_audio:
        args.output.mkdir(parents=True, exist_ok=True)
        generate_head_audio(args.output)
    else:
        generate(args.output)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
