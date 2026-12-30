"""Takes a song apart, in a process of its own: stopping is killing it, and that frees the GPU memory.

Needs only NumPy and ONNX Runtime. Both models get the same chunks: 8 s that overlap by a 0.8 s cross-fade.
"""
import ctypes
import mmap
import time
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
RATE, LENGTH = 44100, 8 * 44100
FADE = LENGTH // 10
HOP = LENGTH - FADE
SLOTS = 5  # the shared memory holds: the song, the vocals of A, and the vocals, drums and bass of B ("other" is the rest)
MODELS = {"A": ("kim-fp16-safe-s4", [0], 1), "B": ("small-fp16-safe-s4", [3, 0, 1], 4)}  # folder, stems to keep, stems it makes
SLOT = {"A": slice(1, 2), "B": slice(2, 5)}

WINDOW = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(2048) / 2048)
MEL_WINDOW = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(1024) / 1024)


def shared(tag, samples):
    """Memory that two processes see, never a file. Windows frees it with the last process that holds it."""
    return np.frombuffer(mmap.mmap(-1, SLOTS * samples * 8, tagname=tag), np.float32).reshape(SLOTS, samples, 2)


def spectrum_of(chunk):
    """STFT of [2, samples]: [2, frames, 1025] complex."""
    x = np.pad(chunk.astype(np.float64), ((0, 0), (1024, 1024)), mode="reflect")
    return np.fft.rfft(np.lib.stride_tricks.sliding_window_view(x, 2048, axis=-1)[:, ::441] * WINDOW)


def sound_of(spectrum):
    """Inverse of spectrum_of() for a whole chunk."""
    frames = np.fft.irfft(spectrum, 2048) * WINDOW
    total = np.zeros((len(frames), 2048 + 441 * (frames.shape[1] - 1)))
    weight = np.zeros(total.shape[1])
    for i in range(frames.shape[1]):
        total[:, i * 441 : i * 441 + 2048] += frames[:, i]
        weight[i * 441 : i * 441 + 2048] += WINDOW**2
    return (total[:, 1024 : 1024 + LENGTH] / weight[1024 : 1024 + LENGTH]).astype(np.float32)


def resampler():
    """The filters of torchaudio's default resampling from 44.1 to 24 kHz (147 to 80)."""
    base = 80 * 0.99
    width = int(np.ceil(6 * 147 / base))
    t = (np.arange(0, -80, -1)[:, None] / 80 + np.arange(-width, width + 147) / 147) * base
    t = np.clip(t, -6, 6)
    return width, np.sinc(t) * np.cos(t * np.pi / 12) ** 2 * base / 147


def mel_of(chunk, filters, width, kernels):
    """Log-mel [1, 800, 128] of [2, samples], as the published encoder makes it."""
    mono = np.pad(chunk.astype(np.float64).mean(0), (width, width + 147))
    frames = np.lib.stride_tricks.sliding_window_view(mono, kernels.shape[1])[::147]
    mono = (frames @ kernels.T).reshape(-1)[: LENGTH * 80 // 147]
    mono = np.pad(mono, 392, mode="reflect")
    z = np.fft.rfft(np.lib.stride_tricks.sliding_window_view(mono, 1024)[::240] * MEL_WINDOW)
    mel = np.sqrt(z.real**2 + z.imag**2 + 1e-9) @ filters
    return ((np.log(np.maximum(mel, 1e-5)) + 4.089994845986366) / 2.0242277159094813)[None]


def nvidia_index():
    """Position of the NVIDIA adapter in DXGI's list, or 0."""
    class Desc(ctypes.Structure):
        _fields_ = [("name", ctypes.c_wchar * 128), ("vendor", ctypes.c_uint), ("rest", ctypes.c_byte * 64)]

    def call(obj, index, *arguments):
        table = ctypes.cast(obj, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
        types = [ctypes.c_void_p] + [type(a) if isinstance(a, ctypes.c_uint) else ctypes.c_void_p for a in arguments]
        return ctypes.WINFUNCTYPE(ctypes.c_long, *types)(table[index])(obj, *arguments)

    guid = (ctypes.c_ubyte * 16)()
    ctypes.oledll.ole32.CLSIDFromString("{770aae78-f26f-4dba-a829-253c83d1b387}", guid)  # IDXGIFactory1
    factory, index = ctypes.c_void_p(), 0
    ctypes.oledll.dxgi.CreateDXGIFactory1(guid, ctypes.byref(factory))
    while True:
        adapter, desc = ctypes.c_void_p(), Desc()
        if call(factory, 7, ctypes.c_uint(index), ctypes.byref(adapter)):
            return 0
        call(adapter, 8, ctypes.byref(desc))
        if desc.vendor == 0x10DE:
            return index
        index += 1


class Model:
    def __init__(self, name, provider="dml"):
        import onnxruntime as ort
        ort.disable_telemetry_events()
        folder, self.kept, self.stems = MODELS[name]
        options, providers = ort.SessionOptions(), ["CPUExecutionProvider"]
        options.log_severity_level = 4
        if provider == "dml":
            options.enable_mem_pattern = False  # both required by DirectML
            options.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
            providers = [("DmlExecutionProvider", {"device_id": str(nvidia_index())}), *providers]
        self.session = ort.InferenceSession(str(HERE / "models" / folder / "model.onnx"), options, providers=providers)
        if provider == "dml" and "DmlExecutionProvider" not in self.session.get_providers():
            raise RuntimeError("DirectML が使えません")
        self.mel = None if name == "A" else (np.load(HERE / "models" / "mel-filters.npy"), *resampler())

    def parts(self, chunk):
        """The kept stems [stems, 2, samples] of [2, samples]; the voice is the first."""
        z = spectrum_of(chunk)
        feed = {"spectrum": np.stack((z.real, z.imag), 1).reshape(1, 4, *z.shape[1:]).astype(np.float16)}
        if self.mel:
            feed["mel"] = mel_of(chunk, *self.mel).astype(np.float16)
        masks = self.session.run(None, feed)[0][0].reshape(2, self.stems, 2, *z.shape[1:])[:, self.kept].astype(np.float32)
        if not self.mel:
            z[..., 0] = 0  # the published code of A drops the lowest bin
        sound = np.stack([sound_of(part) for part in (masks[0] + 1j * masks[1]) * z])
        if not np.isfinite(sound).all():
            raise RuntimeError("計算の結果が壊れています")
        return sound


def chunks_of(samples):
    return -(-(samples + FADE) // HOP)


def separate(parts, song, out, progress=lambda done, total: None):
    """Fills out [..., samples, 2] with parts(chunk) [..., 2, samples] of all chunks of song [samples, 2], cross-faded."""
    count, samples = chunks_of(len(song)), len(song)
    padded = np.pad(song.T, ((0, 0), (FADE, LENGTH)), mode="reflect")
    up = np.linspace(0, 1, FADE, dtype=np.float32)
    total = None
    for i in range(count):
        start = i * HOP
        sound = parts(padded[:, start : start + LENGTH])
        sound[..., :FADE] *= up
        sound[..., -FADE:] *= up[::-1]
        if total is None:
            total = np.zeros((*sound.shape[:-1], padded.shape[1] + LENGTH), np.float32)
        total[..., start : start + LENGTH] += sound
        progress(i + 1, count)
    out[:] = np.swapaxes(total[..., FADE : FADE + samples], -1, -2)


def run(pipe, name, tag, samples):
    """The process. A closed pipe (the window is gone) ends it at the next chunk."""
    try:
        memory = shared(tag, samples)
        model = Model(name)
        pipe.send(("ready", 0))
        begin = time.perf_counter()
        separate(model.parts, memory[0], memory[SLOT[name]], lambda i, n: pipe.send(("part", i / n)))
        pipe.send(("done", time.perf_counter() - begin))
    except (BrokenPipeError, EOFError):
        pass
    except BaseException as error:
        pipe.send(("error", f"{type(error).__name__}: {error}"[:300]))
