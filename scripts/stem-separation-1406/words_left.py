"""How many of the words of the vocal are still heard by whisper.cpp in the versions without words (1.1412).

    python words_left.py <whisper-cli.exe> <ggml model> [language]
Reads ROOT/tone/out/<song>-<version>.npy. The words stay in ROOT/tone/words; only shares are printed.
"""
import difflib
import re
import subprocess
import sys

import numpy as np
import torch
from torchaudio.functional import resample

from common import RESULTS, ROOT
from stem_fission import load_audio

SONGS, VERSIONS = ("user-1", "user-2"), ("voice", "organ", "ooh", "dull")
out, words = ROOT / "tone" / "out", ROOT / "tone" / "words"
words.mkdir(exist_ok=True)
text = {}
for song in SONGS:
    for version in VERSIONS:
        x = (load_audio(RESULTS / song / "medium-bf16" / "vocals.wav")[0].numpy() if version == "voice"
             else np.load(out / f"{song}-{version}.npy"))
        x = resample(torch.as_tensor(np.atleast_2d(x).mean(0).copy()).float(), 44100, 16000).numpy()
        x = (x / np.abs(x).max() * 30000).astype("<i2")
        name = words / f"{song}-{version}"
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "s16le", "-ar", "16000", "-ac", "1", "-i", "-", f"{name}.wav"],
                       input=x.tobytes(), check=True)
        subprocess.run([sys.argv[1], "-m", sys.argv[2], "-f", f"{name}.wav", "-l", (sys.argv[3:] or ["ja"])[0], "-t", "4", "-mc", "0",
                        "-ng", "-otxt", "-of", str(name)], check=True, capture_output=True)
        text[song, version] = re.sub(r"[\W_]+", "", name.with_suffix(".txt").read_text(encoding="utf-8")).lower()


def share(reference, other):
    """Share of the reference's characters that come again in the same order, counting only runs of 2 or more."""
    blocks = difflib.SequenceMatcher(None, reference, other, autojunk=False).get_matching_blocks()
    return sum(b.size for b in blocks if b.size > 1) / max(len(reference), 1)


for song in SONGS:
    other = next(s for s in SONGS if s != song)
    print(song, "characters heard in the voice:", len(text[song, "voice"]),
          f"| by chance (the other song's words): {share(text[song, 'voice'], text[other, 'voice']):.0%}")
    for version in VERSIONS[1:]:
        t = text[song, version]
        print(f"  {version:6} characters {len(t)}, different ones {len(set(t))}, same words {share(text[song, 'voice'], t):.0%}", flush=True)
