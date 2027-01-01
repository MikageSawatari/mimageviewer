"""Listening page for vocals whose words are taken out (backlog 1.1412). CPU only.

    python make_tone_page.py user-1 user-2
"""
import base64
import json
import subprocess
import sys
from pathlib import Path

import numpy as np

import vocal_tone
from common import AUDIO, RESULTS
from stem_fission import load_audio

OUT, RATE = Path(r"C:\home\mimageviewer\target\review-audio\1406\tone"), 44100
(OUT / "audio").mkdir(parents=True, exist_ok=True)


def loudness(x):
    parts = np.mean(x[:, : x.shape[1] // 4410 * 4410].reshape(2, -1, 4410) ** 2, (0, 2))
    return np.sqrt(parts[parts > 1e-3 * parts.max()].mean())


def heard(x):
    """Level where the ear is keen (a rough A curve): the versions without words have much less above 1 kHz."""
    f = np.fft.rfftfreq(x.shape[1], 1 / RATE) ** 2
    curve = 12194**2 * f**2 / ((f + 20.6**2) * np.sqrt((f + 107.7**2) * (f + 737.9**2)) * (f + 12194**2))
    return loudness(np.fft.irfft(np.fft.rfft(x) * curve, x.shape[1]))


def held_down(x, top):
    """Turns the sound down smoothly around peaks over `top`, so that nothing jumps out."""
    block = 441
    n = x.shape[1] // block + 1
    peak = np.abs(np.pad(x, ((0, 0), (0, n * block - x.shape[1])))).reshape(2, n, block).max((0, 2))
    need = np.minimum(1, top / np.maximum(peak, 1e-9))
    need = -vocal_tone.highest(-need[None], 9, 1)[0]
    need = np.convolve(np.pad(need, 4, "edge"), np.ones(9) / 9, "valid")
    return x * np.interp(np.arange(x.shape[1]) / block, np.arange(n) + 0.5, need)


def embed(x, name):
    flac = subprocess.run(["ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(RATE), "-ac", "2", "-i", "-", "-c:a", "flac",
                           "-sample_fmt", "s16", "-compression_level", "8", "-f", "flac", "-"],
                          input=x.T.astype("<f4").tobytes(), capture_output=True, check=True).stdout
    file = f"audio/{name}.js"
    (OUT / file).write_text(f'window.PCM[{json.dumps(file)}]="{base64.b64encode(flac).decode()}";', encoding="ascii")
    return file


songs = []
for song in sys.argv[1:]:
    label = json.loads((AUDIO / song / "info.json").read_text(encoding="utf-8")).get("label", song)
    mix = load_audio(AUDIO / song / "mix.wav")[0].expand(2, -1).numpy().astype(float)
    voice = load_audio(RESULTS / song / "medium-bf16" / "vocals.wav")[0].expand(2, -1).numpy().astype(float)
    tracks = {}
    for name, make in vocal_tone.VERSIONS.items():
        x = make(voice)
        # Half way between equal energy and equal loudness to the ear: dark sounds would otherwise get very strong.
        gain = np.sqrt(loudness(voice) / loudness(x) * heard(voice) / heard(x))
        tracks[name] = held_down(x * gain, 0.85 * np.abs(voice).max())
        print(song, name, f"gain {20 * np.log10(gain):+.1f} dB, peak {np.abs(tracks[name]).max():.2f} (voice {np.abs(voice).max():.2f})")
    back = mix - voice
    top = max(np.abs(x).max() for x in (mix, voice, *tracks.values(), *(back + t for t in tracks.values())))
    scale = min(1.0, 0.98 / top)
    songs.append({"label": label, "seconds": mix.shape[1] / RATE,
                  "files": {"back": embed(back * scale, f"{song}-back"), "voice": embed(voice * scale, f"{song}-voice"),
                            **{k: embed(x * scale, f"{song}-{k}") for k, x in tracks.items()}}})
    print(song, f"scale {scale:.2f}")
page = (Path(__file__).parent / "tone_page_template.html").read_text(encoding="utf-8")
(OUT / "index.html").write_text(page.replace("/*SONGS*/[]", json.dumps(songs, ensure_ascii=False).replace("</", "<\\/")), encoding="utf-8")
print("wrote", OUT / "index.html")
