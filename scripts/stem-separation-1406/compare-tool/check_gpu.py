"""Runs the real queue on songs and compares the vocals with the full-precision references of the kit folders (CPU, PyTorch).
Start it only through run-heavy.ps1 -Gpu: that holds the GPU lock, so the queue gets a gate that is always open.

    python check_gpu.py <folder of the tool> <mix.wav>=<kit data folder> ...
"""
import sys
import time
from pathlib import Path

tool = Path(sys.argv[1])
sys.path[:0] = [str(tool), str(tool / "lib")]
import numpy as np

if __name__ == "__main__":
    import jobs
    import separate

    class Open:
        enter = staticmethod(lambda model: None)
        leave = staticmethod(lambda: None)

    pairs = [a.split("=") for a in sys.argv[2:]]
    queue = jobs.Queue(Open())
    songs = [queue.add(mix) for mix, _ in pairs]
    queue.start()
    failed = False
    for number, (song, (_, folder)) in enumerate(zip(songs, pairs), 1):
        while not song.finished():
            if "A" in song.took and song.state["B"] == "run" and "early" not in vars(song):
                song.early = sorted(song.track.ready)
            time.sleep(0.02)
        print(f"song {number}: states {song.state} note {song.note!r}; playable while B was running: {song.early}")
        m, gain = song.track.memory, song.track.gain
        for model, slot, name, stem, title in (("A", 1, "kim", 0, "vocals"), ("B", 2, "small", 3, "vocals"), ("B", 3, "small", 0, "drums"),
                                               ("B", 4, "small", 1, "bass"), ("B", None, "small", 2, "other (what is left)")):
            reference = np.load(Path(folder) / f"reference-{name}.npy", mmap_mode="r")
            for row, chunk in enumerate((3, 13)):
                start = chunk * separate.HOP  # the part of the chunk that no neighbour is mixed into
                want = reference[row, stem][:, separate.FADE : separate.HOP].T.astype(np.float64)
                part = m[:, start : start + len(want)].astype(np.float64)
                got = part[slot] if slot else part[0] - part[2:].sum(0)
                gap = 10 * np.log10(np.square(got - want).sum() / np.square(part[0]).sum())
                failed |= bool(slot) and gap > -50  # "other" differs by design: the four stems of the model do not add up to the song
                print(f"  {model} {title}, chunk {chunk}: difference {gap:.1f} dB against the song, level {10 * np.log10(np.square(want).sum() / np.square(part[0]).sum()):.1f} dB")
        mixes = {"song": m[0], "A-": m[0] - m[1], "A+": m[1], "B-": m[0] - m[2], "B+": m[2], "drums": m[3], "bass": m[4], "other": m[0] - m[2:].sum(0)}
        peaks = {k: np.abs(v).max() for k, v in mixes.items()}
        level = lambda x: round(float(10 * np.log10(np.mean(np.square(x, dtype=np.float64)) * gain**2)), 1)
        print("  peaks after the common gain", {k: round(float(v * gain), 2) for k, v in peaks.items()}, "| levels dBFS", {k: level(v) for k, v in mixes.items()})
        failed |= max(peaks.values()) * gain > 1
        tail = m[:, -separate.RATE // 10 :]
        assert np.isfinite(tail).all()
    # Stopping in the middle of A.
    song = queue.add(pairs[0][0])
    while song.share["A"] == 0:
        time.sleep(0.01)
    begin = time.perf_counter()
    queue.stop(song)
    while not song.finished():
        time.sleep(0.005)
    print(f"stopped within {time.perf_counter() - begin:.2f} s: {song.state} {song.note}")
    failed |= song.state != {"A": "stop", "B": "stop"}
    queue.close()
    print("FAILED" if failed else "all ok")
    sys.exit(bool(failed))
