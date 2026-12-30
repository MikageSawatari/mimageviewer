"""Checks the listening tool by numbers, without a sound and without the GPU.

    python check_sound.py <folder of the tool> <folder for test files> [kit data folders with audio.npy and mel.npy ...]
"""
import subprocess
import sys
import time
from pathlib import Path

tool, work = Path(sys.argv[1]), Path(sys.argv[2])
sys.path[:0] = [str(tool), str(tool / "lib")]
import numpy as np

import jobs
import separate
from player import MODES, PARTS, RAMP, SLOTS, RATE, Output, Player, Track

random = np.random.default_rng(1)


def db(x):
    return float(20 * np.log10(np.sqrt(np.mean(np.square(x, dtype=np.float64))) + 1e-30))


# 1. Decoding -----------------------------------------------------------------------------------------------
seconds = 12
t = np.arange(seconds * 48000) / 48000
marks = np.zeros((len(t), 2), np.float32)
marks[:, 0] = 0.3 * np.sin(2 * np.pi * 440 * t) * (np.floor(t * 2) % 2)  # on and off every half second
marks[:, 1] = 0.3 * np.sin(2 * np.pi * 660 * t) * (np.floor(t * 2) % 2)
marks.tofile(work / "marks.f32")
source = ["-f", "f32le", "-ar", "48000", "-ac", "2", "-i", str(work / "marks.f32")]
video = ["-f", "lavfi", "-i", f"testsrc=s=64x64:r=10:d={seconds}"]
kinds = {"wav": [], "flac": [], "mp3": ["-b:a", "192k"], "m4a": ["-c:a", "aac"], "ogg": [], "opus": [], "mkv": ["-c:a", "aac"],
         "mp4": ["-c:a", "aac", "-c:v", "mpeg4"], "webm": ["-c:a", "libopus", "-c:v", "libvpx"], "wma": []}
first = None
for kind, options in kinds.items():
    path = work / f"テスト 曲 {kind}.{kind}"
    inputs = [*video, *source] if kind in ("mp4", "mkv", "webm") else source
    subprocess.run(["ffmpeg", "-v", "error", "-y", *inputs, *options, "-shortest", str(path)], check=True)
    done = subprocess.run([str(tool / "decoder" / "decode.exe"), str(path), "900"], capture_output=True)
    sound = np.frombuffer(done.stdout, np.float32).reshape(-1, 2)
    first = sound if first is None else first
    print(f"decode {kind:5} exit {done.returncode}  {len(sound) / RATE:.3f} s  level {db(sound):.2f} dB (wav {db(first):.2f})")
    assert done.returncode == 0 and abs(len(sound) / RATE - seconds) < 0.1 and abs(db(sound) - db(first)) < 0.3
(work / "not sound.txt").write_text("hello")
subprocess.run(["ffmpeg", "-v", "error", "-y", *video, "-c:v", "mpeg4", str(work / "silent.mp4")], check=True)
for name in ("not sound.txt", "silent.mp4", "missing.wav"):
    done = subprocess.run([str(tool / "decoder" / "decode.exe"), str(work / name), "900"], capture_output=True, text=True)
    print("decode", name, "->", jobs.REASONS[done.returncode], "|", done.stderr.strip())
    assert name not in done.stderr
done = subprocess.run([str(tool / "decoder" / "decode.exe"), str(work / "テスト 曲 mp3.mp3"), "5"], capture_output=True)
assert len(done.stdout) == 5 * RATE * 8

# 2. The log-mel input of B against the published code (made with PyTorch) ----------------------------------
filters = (np.load(tool / "models" / "mel-filters.npy"), *separate.resampler())
for folder in map(Path, sys.argv[3:]):
    audio, mel = np.load(folder / "audio.npy", mmap_mode="r"), np.load(folder / "mel.npy")
    gap = [separate.mel_of(audio[:, i * separate.HOP :][:, : separate.LENGTH], *filters) - mel[i] for i in range(len(mel))]
    worst, usual = np.abs(gap).max(), np.sqrt(np.mean(np.square(gap)))
    print(f"log-mel, {len(mel)} chunks: difference rms {usual:.1e}, largest {worst:.1e} (half precision itself rounds by up to 2e-3)")
    assert usual < 1e-4 and worst < 1e-2

# 3. Cutting into chunks and joining, with "the vocals are 0.6 of the song" instead of a model ----------------
for samples in (RATE // 5, separate.LENGTH, separate.HOP * 2 - separate.FADE, separate.HOP * 2 - separate.FADE + 1, 100 * RATE + 7):
    song = random.normal(0, 0.2, (samples, 2)).astype(np.float32)
    out, shares = np.empty((3, *song.shape), np.float32), np.array([0.6, 0.3, 0.1], np.float32)[:, None, None]
    separate.separate(lambda chunk: separate.sound_of(separate.spectrum_of(chunk)) * shares, song, out)
    print(f"joining {samples / RATE:.2f} s: largest error {np.abs(out - shares * song).max():.1e}")
    assert np.abs(out - shares * song).max() < 2e-6

# 4. Switching ----------------------------------------------------------------------------------------------
samples = 60 * RATE
t = np.arange(samples) / RATE
memory = np.zeros((SLOTS, samples, 2), np.float32)
memory[1] = (0.20 * np.sin(2 * np.pi * 220 * t))[:, None]
memory[2] = (0.19 * np.sin(2 * np.pi * 220 * t))[:, None]
memory[3] = (0.10 * np.sin(2 * np.pi * 97 * t))[:, None]
memory[4] = (0.12 * np.sin(2 * np.pi * 55 * t))[:, None]
memory[0] = memory[1] + memory[3] + memory[4] + (0.15 * np.sin(2 * np.pi * 331 * t))[:, None]


def track_of(memory):
    track = Track(memory)
    track.ready |= {"A", "B"}
    return track


def ideal(track, mode, volume=0.0, parts=(1, 1, 1, 1)):
    if mode == "B4":
        m = track.memory
        each = (m[2], m[3], m[4], m[0] - m[2] - m[3] - m[4])
        return track.gain * sum(np.float32(v) * p for v, p in zip(parts, each))
    slot = {"A": 1, "B": 2}.get(mode[0])
    m = track.memory
    return track.gain * (m[0] if mode == "song" else m[slot] if mode[1] == "+" else m[0] - (1 - volume) * m[slot])


def drain(player, track):
    player.playing = False
    while not player.silent():
        player.render(100)


track, player = track_of(memory), Player()
player.open(track)
player.toggle()
steepest = max(np.abs(np.diff(ideal(track, m), axis=0)).max() for m in MODES)
sound, history = [], [(0, "song", 0.0, (1, 1, 1, 1))]
at = 0
while at < 50 * RATE:
    size = int(random.integers(50, 2000))
    sound.append(player.render(size))
    at += size
    if random.random() < 0.15:
        mode, volume = MODES[random.integers(6)], float(random.choice([0, 0.3, 1]))
        parts = tuple(float(random.choice([0, 0.4, 1])) for _ in PARTS)
        player.set_mode(mode)
        player.set_volume(volume)
        only = random.choice([None, *PARTS]) if random.random() < 0.4 else None
        for part, value in zip(PARTS, parts):
            player.set_part(part, value)
        player.set_only(only)
        history.append((at, mode, volume, tuple(float(p == only) for p in PARTS) if only else parts))
sound = np.concatenate(sound)
wrong = 0
for (start, mode, volume, parts), end in zip(history, [h[0] for h in history[1:]] + [at]):
    part = slice(start + RAMP, end)
    if start + RAMP < end:
        wrong = max(wrong, np.abs(sound[part] - ideal(track, mode, volume, parts)[part]).max())
step = np.abs(np.diff(sound[RAMP:], axis=0)).max()
print(f"switching {len(history) - 1} times: sample-for-sample difference from the wanted mix {wrong:.1e}; "
      f"steepest step {step:.4f} (the mixes themselves {steepest:.4f}); position {track.position} of {at}")
assert wrong < 1e-6 and len({h[1] for h in history}) == 6 and step < steepest * 1.05 and track.position == at
assert np.abs(ideal(track, "B4") - ideal(track, "song")).max() < 2e-7
assert np.abs(ideal(track, "A-", 1) - ideal(track, "song")).max() < 1e-7

# The same factor for all: relative levels stay those of the separation.
print("levels against the song:", {m: round(db(ideal(track, m)) - db(ideal(track, "song")), 2) for m in MODES}, "gain", round(track.gain, 3))

# 5. Pausing, seeking, the end, another song -----------------------------------------------------------------
player.set_mode("A-")
player.set_volume(0)
sound = [player.render(3000)]
for action in (player.toggle, player.toggle, lambda: player.seek(20 * RATE), lambda: player.seek(samples - 9000)):
    action()
    sound += [player.render(700) for _ in range(5)]
sound += [player.render(9000)]
assert not player.playing and player.silent() and track.position == samples
sound = np.concatenate(sound)
inside = np.abs(np.diff(sound, axis=0)).max()
print(f"pause, play, seek: steepest step {inside:.4f}")
assert inside < steepest * 1.2
player.toggle()
assert not player.silent() and player.target() == (track, 0)
player.render(5000)
other = Track(memory[:, : 10 * RATE] * 0.1)
player.open(other)
player.render(5000)
assert player.track is other and player.mode == "song" and player.playing and track.position == 5000 + RAMP
assert abs(db(ideal(other, "song")) - db(ideal(track, "song")[: 10 * RATE])) < 0.1
player.set_mode("B-")
assert player.mode == "song"  # not separated yet
player.open(track)
player.render(5000)
assert player.track is track and track.position == 5000 + RAMP + 5000 - RAMP
player.open(None)
player.render(5000)
assert player.track is None and player.silent() and not player.playing
print("another song, unfinished songs, removed songs: ok")

# 6. The real sound device, muted ------------------------------------------------------------------------------
output = Output(player, mute=True)
output.start()
player.open(track)
player.seek(0)
player.toggle()
time.sleep(0.5)
start, clock = track.position, time.perf_counter()
for i in range(60):
    player.set_mode(MODES[i % 6])
    time.sleep(0.05)
speed = (track.position - start) / (time.perf_counter() - clock) / RATE
player.toggle()
time.sleep(1.2)
print(f"device (muted): speed {speed:.3f}, ran dry {output.late} times, error {output.error}, silent {player.silent()}")
assert output.error is None and output.late == 0 and 0.95 < speed < 1.05
output.running = False

# 7. Sharing the GPU, with a made-up lock folder --------------------------------------------------------------
import os
import tempfile

with tempfile.TemporaryDirectory(dir=work) as root:
    root, sleeper = Path(root), subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
    jobs.NEEDED_MIB = {"A": 0, "B": 10**9}
    gate, lock = jobs.Gate(root), root / "gpu-heavy" / "owner.txt"

    def hold(name):
        (root / name).mkdir()
        (root / name / "owner.txt").write_text(f"owner=x\npid={sleeper.pid}\nkind=gpu\n")

    assert gate.enter("A") is None and f"pid={os.getpid()}\n" in lock.read_text()
    gate.leave()
    assert not lock.parent.exists()
    assert "空き" in gate.enter("B") and not lock.parent.exists()
    hold("comfy-gen")
    assert "画像生成" in gate.enter("A") and not lock.parent.exists()
    (root / "comfy-gen" / "owner.txt").unlink()
    (root / "comfy-gen").rmdir()
    hold("gpu-heavy")
    assert "ほかの" in gate.enter("A") and lock.exists()
    gate.leave()
    assert lock.exists()  # somebody else's lock is left alone
    sleeper.kill()
    sleeper.wait()
    gate.enter("A")  # clears the lock of the dead process
    assert gate.enter("A") is None
    gate.leave()
print("sharing the GPU: ok")
print("all ok")
