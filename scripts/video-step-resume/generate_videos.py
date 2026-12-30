"""Generate CFR, B-frame test videos for section 1.1390 (no external media)."""
import argparse
from pathlib import Path
import subprocess

# Width, height, codec, fps, GOP length, audio.
VIDEOS = [
    (1920, 1080, "h264", 24, 240, True),
    (1920, 1080, "h264", 30, 30, True),
    (1920, 1080, "h264", 60, 60, True),
    (1920, 1080, "h264", 60, 600, True),
    (1920, 1080, "h264", 30, 300, False),
    (3840, 2160, "hevc", 30, 300, True),
]
DURATION = 40
LABEL_WIDTH, LABEL_HEIGHT = 240, 64
DIGITS = ("abcdef", "bc", "abdeg", "abcdg", "bcfg",
          "acdfg", "acdefg", "abc", "abcdefg", "abcdfg")
SEGMENTS = {
    "a": (6, 3, 24, 8), "b": (24, 8, 29, 28),
    "c": (24, 34, 29, 54), "d": (6, 54, 24, 59),
    "e": (1, 34, 6, 54), "f": (1, 8, 6, 28),
    "g": (6, 28, 24, 34),
}


def filename(width, height, codec, fps, gop, audio):
    return f"{height}p_{codec}_{fps}fps_gop{gop}_{'aac' if audio else 'silent'}.mp4"


def frame_label(number):
    """White seven-segment decimal frame number on an opaque black rectangle."""
    pixels = bytearray(LABEL_WIDTH * LABEL_HEIGHT * 3)
    for index, digit in enumerate(f"{number:06d}"):
        x_offset = 10 + index * 37
        for segment in DIGITS[int(digit)]:
            x0, y0, x1, y1 = SEGMENTS[segment]
            for y in range(y0, y1):
                start = (y * LABEL_WIDTH + x_offset + x0) * 3
                pixels[start:start + (x1 - x0) * 3] = b"\xff" * ((x1 - x0) * 3)
    return pixels


def generate(ffmpeg, output, spec):
    width, height, codec, fps, gop, audio = spec
    path = output / filename(*spec)
    if path.exists():
        raise FileExistsError(f"Refusing to overwrite {path}")
    command = [
        ffmpeg, "-hide_banner", "-n",
        "-f", "lavfi", "-i", f"testsrc2=size={width}x{height}:rate={fps}:duration={DURATION}",
        "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size",
        f"{LABEL_WIDTH}x{LABEL_HEIGHT}", "-framerate", str(fps), "-i", "pipe:0",
    ]
    if audio:
        command += ["-f", "lavfi", "-i", f"sine=frequency=440:sample_rate=48000:duration={DURATION}"]
    command += [
        "-filter_complex", "[0:v][1:v]overlay=24:24:shortest=1[v]",
        "-map", "[v]", "-frames:v", str(fps * DURATION), "-pix_fmt", "yuv420p",
    ]
    if codec == "h264":
        command += ["-c:v", "libx264", "-preset", "veryfast", "-crf", "20",
                    "-g", str(gop), "-keyint_min", str(gop), "-sc_threshold", "0",
                    "-bf", "3", "-x264-params", "open-gop=0:b-adapt=0"]
    else:
        command += ["-c:v", "libx265", "-preset", "veryfast", "-crf", "24",
                    "-x265-params", f"keyint={gop}:min-keyint={gop}:scenecut=0:"
                                    "bframes=4:b-adapt=0:open-gop=0"]
    if audio:
        command += ["-map", "2:a", "-c:a", "aac", "-b:a", "128k"]
    else:
        command += ["-an"]
    command += ["-t", str(DURATION), "-movflags", "+faststart", str(path)]
    print(f"Generating {path}", flush=True)
    with subprocess.Popen(command, stdin=subprocess.PIPE) as process:
        try:
            for number in range(fps * DURATION):
                process.stdin.write(frame_label(number))
            process.stdin.close()
        except BrokenPipeError:
            process.wait()
            raise RuntimeError(f"ffmpeg closed the frame input: {path}") from None
        if process.wait() != 0:
            raise RuntimeError(f"ffmpeg failed: {path}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--ffmpeg", default="ffmpeg", help="ffmpeg executable path or name")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    for spec in VIDEOS:
        generate(args.ffmpeg, args.output, spec)


if __name__ == "__main__":
    main()
