"""What is left of a spoken line when the vocals are taken out, and which step leaves it (backlog 1.1406).

    python check_speech.py make | dml [A|B] | torch | report

make: test sounds from speech-lines.ps1 and the self-made song. dml: the listening tool's own code and models (only through
run-heavy.ps1 -Gpu). torch: the original weights in full precision on the CPU. report: numbers only, nothing is played.
"""
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent / "compare-tool"))
import separate
import torch
from common import AUDIO, RESULTS
from stem_fission import load_audio

RATE, WORK = 44100, RESULTS / "speech"
WORK.mkdir(exist_ok=True)
separate.HERE = Path(r"G:\home\miv-stem-compare")


def level(x):
    return 10 * np.log10(np.mean(np.square(x, dtype=np.float64)) + 1e-20)


def make():
    import torchaudio
    rng, parts = np.random.default_rng(3), []
    for i in range(4):  # a man and a woman take turns
        for name in ("Ichiro", "Haruka"):
            wave, rate = load_audio(AUDIO / "speech" / f"{name}-{i}.wav")
            parts += [torchaudio.functional.resample(wave[:1], rate, RATE)[0].numpy(), np.zeros(RATE * 3 // 10, np.float32)]
    speech = np.concatenate(parts)[: 24 * RATE]
    speech = np.repeat(speech[:, None], 2, 1) * 10 ** ((-20 - level(speech)) / 20)
    folder = AUDIO / "synthetic-3min"
    music = sum(load_audio(folder / f"true-{s}.wav")[0].numpy() for s in ("drums", "bass", "other")).T
    music = np.broadcast_to(music, (len(music), 2)) * 10 ** ((-20 - level(music)) / 20)
    music = music[30 * RATE : 54 * RATE]
    tail = np.exp(-np.arange(RATE // 2) / (RATE * 0.06))[:, None] * rng.normal(0, 1, (RATE // 2, 2))
    tail *= 0.5 / np.sqrt(np.square(tail).sum(0))
    room = np.stack([np.fft.irfft(np.fft.rfft(speech[:, c], 25 * RATE) * np.fft.rfft(tail[:, c], 25 * RATE))[: len(speech)] for c in (0, 1)], 1)
    scenes = {"speech": speech, "quiet": speech * 10 ** (-20 / 20), "room": speech + room,
              "between": np.concatenate((music[: 10 * RATE], speech[: 20 * RATE], music[10 * RATE : 18 * RATE])),
              "over": speech + music, "music": music}
    for name, scene in scenes.items():
        np.save(WORK / f"{name}.npy", scene.astype(np.float32))
    # Singing without accompaniment does not exist here. The nearest: the voice that one model took out of a user's
    # song, given to the other. Stays on this PC.
    for song in (1, 2):
        for taken, folder in (("A", "kim-medium-bf16"), ("B", "medium-bf16")):
            voice = load_audio(RESULTS / f"user-{song}" / folder / "vocals.wav")[0].numpy().T
            energy = np.convolve(np.square(voice).sum(1)[::441], np.ones(2400), "valid")  # the 24 s with the most voice
            start = int(energy.argmax()) * 441
            voice = voice[start : start + 24 * RATE]
            np.save(WORK / f"singing{song}-by{taken}.npy", (voice * 10 ** ((-20 - level(voice)) / 20)).astype(np.float32))


def run(vocals, name, label, shift=0):
    song = np.load(WORK / f"{name}.npy")
    song = np.concatenate((np.zeros((shift, 2), np.float32), song))
    out = np.empty_like(song)
    separate.separate(vocals, song, out)
    np.save(WORK / f"{name}--{label}.npy", out[shift:])
    print(name, label, flush=True)


def dml(models="AB"):
    for model in models:
        worker = separate.Model(model)
        for scene in ("speech", "quiet", "room", "between", "over", "music", *(f"singing{s}-by{t}" for s in (1, 2) for t in "AB")):
            run(lambda c: worker.parts(c)[0], scene, f"{model}-tool")
        for shift in (2, 4, 6):
            run(lambda c: worker.parts(c)[0], "between", f"{model}-tool-shift{shift}", shift * RATE)


def full_precision():
    from kim_model import KimSeparator, load_kim
    from original_kim import load_original
    from portable_model import load_small, network_inputs
    torch.set_num_threads(8)
    small = load_small()

    def published(chunk):  # the code of Stem Fission as published
        return small[1](torch.from_numpy(chunk)[None], small[0](torch.from_numpy(chunk)[None]))[0, 3].numpy().copy()

    with torch.inference_mode():
        original = load_original()
        rewritten = KimSeparator(load_kim(norm="plain"))
        chunk = np.load(WORK / "between.npy")[12 * RATE : 20 * RATE].T.copy()
        a = original(torch.from_numpy(chunk)[None])[0].numpy()
        b = rewritten(torch.from_numpy(chunk)[None], None)[0, 0].numpy()
        print(f"A, original code against ours on 8 s of speech: {level(a - b) - level(chunk):.1f} dB; left {level(chunk - a) - level(chunk):.1f} dB", flush=True)
        for scene in ("speech", "between"):
            run(lambda c: original(torch.from_numpy(c)[None])[0].numpy().copy(), scene, "A-original")
            run(published, scene, "B-original")


def report():
    load = lambda name: np.load(WORK / f"{name}.npy").astype(np.float64)
    speech, music = load("speech"), load("music")
    loud = lambda x: np.square(x).reshape(-1, 441, 2).mean((1, 2))  # 10 ms steps

    def left(scene, label, truth, part=slice(None)):
        """Level of what remains, against the voice, while somebody speaks."""
        voice, rest = load(scene)[part] - truth[part], (load(scene) - load(f"{scene}--{label}") - truth)[part]
        speaking = loud(voice) > np.square(voice).mean() / 100
        share = 10 * np.log10(loud(rest) / loud(voice) + 1e-20)[speaking]
        return 10 * np.log10(loud(rest)[speaking].sum() / loud(voice)[speaking].sum()), np.percentile(share, [50, 95])

    show = lambda v: f"{v[0]:6.1f} (median {v[1][0]:6.1f}, loudest 5 % {v[1][1]:6.1f})"
    zero, middle = np.zeros_like(speech), slice(int(10.5 * RATE), int(29.5 * RATE))
    middle = slice(middle.start // 441 * 441, middle.stop // 441 * 441)
    print("Voice that remains, dB against the voice")
    for scene, truth, part in (("speech", zero, slice(None)), ("quiet", zero, slice(None)), ("room", zero, slice(None)),
                               ("between", np.zeros_like(load("between")), middle), ("over", music, slice(None))):
        for model in "AB":
            print(f"  {scene:8} {model} tool     {show(left(scene, f'{model}-tool', truth, part))}")
            if (WORK / f"{scene}--{model}-original.npy").exists():
                print(f"  {scene:8} {model} original {show(left(scene, f'{model}-original', truth, part))}")
                gap = load(f"{scene}--{model}-tool")[part] - load(f"{scene}--{model}-original")[part]
                print(f"  {'':8} {model} tool against original {level(gap) - level(load(scene)[part]):6.1f}")
    print("Same lines, song cut elsewhere (between):")
    for model in "AB":
        print(" ", model, [round(left("between", f"{model}-tool{s}", np.zeros_like(load("between")), middle)[0], 1) for s in ("", "-shift2", "-shift4", "-shift6")])
    print("In and out of the cross-fades (speech):")
    where = np.arange(len(speech)) + separate.FADE
    fading = ((where % separate.HOP) < separate.FADE)
    for model in "AB":
        rest = speech - load(f"speech--{model}-tool")
        print(" ", model, [round(level(rest[m]) - level(speech[m]), 1) for m in (fading, ~fading)])
    print("Per second (speech):")
    for model in "AB":
        rest = speech - load(f"speech--{model}-tool")
        print(" ", model, [round(level(rest[i : i + RATE]) - level(speech[i : i + RATE])) for i in range(0, len(speech), RATE)])
    print("Per band, Hz (speech):")
    edges = [0, 100, 200, 400, 800, 1600, 3200, 6400, 8000]
    for model in "AB":
        rest, bins = speech - load(f"speech--{model}-tool"), np.fft.rfftfreq(len(speech), 1 / RATE)
        power = lambda x: np.square(np.abs(np.fft.rfft(x[:, 0])))
        print(" ", model, {f"{lo}-{hi}": round(10 * np.log10(power(rest)[(bins >= lo) & (bins < hi)].sum() / power(speech)[(bins >= lo) & (bins < hi)].sum()), 1)
                           for lo, hi in zip(edges, edges[1:])})
    print("Singing (taken out of the user's songs by A or B):")
    for song in (1, 2):
        for by in "AB":
            scene = f"singing{song}-by{by}"
            print(f"  song {song} by {by}:", {m: round(left(scene, f"{m}-tool", np.zeros_like(load(scene)))[0], 1) for m in "AB"})


{"make": make, "dml": dml, "torch": full_precision, "report": report}[sys.argv[1]](*sys.argv[2:])
