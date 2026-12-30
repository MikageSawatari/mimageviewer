"""Decode + measure a file with the repo's LGPL FFmpeg DLLs, through the same filter chain
as src/video/normalize_scanner.rs (aformat stereo/flt/48000 -> ebur128=metadata=1:peak=true)."""
import ctypes as C
import os
import time
from pathlib import Path

import numpy as np

RATE = 48000
KEYS = ("M", "S", "I", "LRA", "LRA.low", "LRA.high", "true_peak")


class Frame(C.Structure):  # AVFrame head, FFmpeg 7.1 (avutil 59)
    _fields_ = [
        ("data", C.c_void_p * 8), ("linesize", C.c_int * 8), ("extended_data", C.c_void_p),
        ("width", C.c_int), ("height", C.c_int), ("nb_samples", C.c_int), ("format", C.c_int),
        ("key_frame", C.c_int), ("pict_type", C.c_int), ("sar", C.c_int * 2),
        ("pts", C.c_int64), ("pkt_dts", C.c_int64), ("time_base", C.c_int * 2),
        ("quality", C.c_int), ("opaque", C.c_void_p), ("repeat_pict", C.c_int),
        ("interlaced", C.c_int), ("tff", C.c_int), ("palette", C.c_int),
        ("sample_rate", C.c_int), ("buf", C.c_void_p * 8), ("ext_buf", C.c_void_p),
        ("nb_ext_buf", C.c_int), ("side", C.c_void_p), ("nb_side", C.c_int),
        ("flags", C.c_int), ("color", C.c_int * 5), ("best_ts", C.c_int64),
        ("pkt_pos", C.c_int64), ("metadata", C.c_void_p),
    ]


class DictEntry(C.Structure):
    _fields_ = [("key", C.c_char_p), ("value", C.c_char_p)]


_libs = None


def libs(ffdir):
    global _libs
    if _libs is None:
        d = str(Path(ffdir).resolve())
        os.add_dll_directory(d)
        for n in ("avutil-59", "swresample-5", "swscale-8", "avcodec-61", "avformat-61"):
            C.CDLL(os.path.join(d, n + ".dll"))
        U = C.CDLL(os.path.join(d, "avutil-59.dll"))
        F = C.CDLL(os.path.join(d, "avfilter-10.dll"))
        assert U.avutil_version() >> 16 == 59, "Frame layout is for FFmpeg 7.x only"
        U.av_frame_alloc.restype = C.POINTER(Frame)
        U.av_frame_unref.argtypes = [C.POINTER(Frame)]
        U.av_frame_free.argtypes = [C.POINTER(C.POINTER(Frame))]
        U.av_dict_get.restype = C.POINTER(DictEntry)
        U.av_dict_get.argtypes = [C.c_void_p, C.c_char_p, C.c_void_p, C.c_int]
        U.av_opt_set.argtypes = [C.c_void_p, C.c_char_p, C.c_char_p, C.c_int]
        U.av_log_set_level(16)
        F.avfilter_graph_alloc.restype = C.c_void_p
        F.avfilter_get_by_name.restype = C.c_void_p
        F.avfilter_graph_alloc_filter.restype = C.c_void_p
        F.avfilter_graph_alloc_filter.argtypes = [C.c_void_p, C.c_void_p, C.c_char_p]
        F.avfilter_init_dict.argtypes = [C.c_void_p, C.c_void_p]
        F.avfilter_init_str.argtypes = [C.c_void_p, C.c_char_p]
        F.avfilter_link.argtypes = [C.c_void_p, C.c_uint, C.c_void_p, C.c_uint]
        F.avfilter_graph_config.argtypes = [C.c_void_p, C.c_void_p]
        F.avfilter_graph_free.argtypes = [C.POINTER(C.c_void_p)]
        F.av_buffersink_get_frame.argtypes = [C.c_void_p, C.POINTER(Frame)]
        _libs = (U, F)
    return _libs


def chk(r, what):
    if r is None or (isinstance(r, int) and r < 0):
        raise RuntimeError(f"FFmpeg {what}: {r}")
    return r


def decode(path, ffdir, keep_pcm=True, stream=None, ebur=True, start=0.0, secs=None):
    """-> dict(pcm float32 [n,2] or None, peak [blocks], M/S/... [blocks], secs)"""
    U, F = libs(ffdir)
    t0 = time.perf_counter()
    g = C.c_void_p(chk(F.avfilter_graph_alloc(), "graph"))

    def add(name, args=None):
        f = chk(F.avfilter_get_by_name(name.encode()), name)
        c = chk(F.avfilter_graph_alloc_filter(g, f, name.encode()), name)
        if args is not None:
            chk(F.avfilter_init_str(c, args.encode()), name)
        return c

    src = add("amovie")
    chk(U.av_opt_set(src, b"filename", str(path).encode("utf-8"), 1), "filename")
    if stream is not None:
        chk(U.av_opt_set(src, b"streams", f"a:{stream}".encode(), 1), "streams")
    if start:
        chk(U.av_opt_set(src, b"seek_point", str(start).encode(), 1), "seek_point")
    chk(F.avfilter_init_dict(src, None), "open " + str(path))
    chain = [src, add("aformat", f"channel_layouts=stereo:sample_fmts=flt:sample_rates={RATE}")]
    if ebur:
        chain.append(add("ebur128", "metadata=1:peak=true:framelog=quiet"))
        chain.append(add("aformat", "sample_fmts=flt"))
    sink = add("abuffersink", "")
    chain.append(sink)
    for a, b in zip(chain, chain[1:]):
        chk(F.avfilter_link(a, 0, b, 0), "link")
    chk(F.avfilter_graph_config(g, None), "config")
    fr = U.av_frame_alloc()
    got = 0
    pcm, peak, meta = [], [], {k: [] for k in KEYS}
    while F.av_buffersink_get_frame(sink, fr) >= 0:
        f = fr.contents
        assert f.sample_rate == RATE, f"unexpected frame layout ({f.sample_rate})"
        a = np.ctypeslib.as_array(C.cast(f.data[0], C.POINTER(C.c_float)), (f.nb_samples * 2,))
        peak.append(max(float(a.max()), -float(a.min())))
        if ebur:
            for k in KEYS:
                e = U.av_dict_get(f.metadata, b"lavfi.r128." + k.encode(), None, 0)
                meta[k].append(float(e.contents.value) if e else np.nan)
        if keep_pcm:
            pcm.append(a.copy().reshape(-1, 2))
        U.av_frame_unref(fr)
        got += len(a) // 2
        if secs and got >= secs * RATE:
            break
    U.av_frame_free(C.byref(fr))
    F.avfilter_graph_free(C.byref(g))
    out = {k: np.array(v) for k, v in meta.items()}
    if ebur and len(peak) > 1 and np.isnan(out["I"][-1]):  # a last frame under 100 ms carries no metadata
        out = {k: v[:-1] for k, v in out.items()}
        peak[-2:] = [max(peak[-2:])]
    out["peak"] = np.array(peak)
    out["pcm"] = np.concatenate(pcm) if pcm else None
    out["secs"] = time.perf_counter() - t0
    return out
