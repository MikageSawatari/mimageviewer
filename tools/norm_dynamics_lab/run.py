"""Render the 1.1377 listening set.

  python run.py --out <dir> --synth
  python run.py --out <dir> "D:/music/a.flac" "D:/video/b.mkv" [--excerpt auto|START:SECS|all]

Everything is measured on the whole file; --excerpt only limits what is written."""
import argparse
import json
import re
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
import soundfile as sf

import dsp
import ff
import figure
import page

ROOT = Path(__file__).resolve().parents[2]
VERSIONS = [("0", "処理前"), ("1", "いまのノーマライズ"), ("2", "D弱"), ("3", "D中"), ("4", "D強"),
            ("5", "C中_昔ながらの圧縮"), ("6", "参考_Auto Leveler 相当"),
            ("7", "D最大")]


def find_ffmpeg():
    for d in (ROOT / "vendor/ffmpeg/bin", Path("C:/home/mimageviewer/vendor/ffmpeg/bin")):
        if (d / "avfilter-10.dll").exists():
            return d
    raise SystemExit("vendor/ffmpeg/bin (LGPL 7.1) not found")


def pick(spec, s, total, I):
    """(start, end) in seconds. s: short-term loudness of the whole piece, 100 ms steps."""
    if spec == "all" or total <= 130:
        return 0.0, total
    if spec == "auto":  # the 2 minutes with the widest spread of short-term loudness
        s = np.where(s > I - 25, s, np.nan)  # music, not the silence around it
        w, best = 1200, (-1, 0)
        for i in range(0, len(s) - w, 50):
            v = s[i:i + w]
            if np.isfinite(v).mean() > 0.9:
                r = np.nanpercentile(v, 95) - np.nanpercentile(v, 10)
                best = max(best, (r, i))
        a, d = best[1] * 0.1, 120.0
    else:
        a, d = map(float, spec.split(":"))
    return a, min(total, a + d)


def stats(y, soft, high, red=None):
    """soft: the blocks that are the quietest 10 % of the music before processing."""
    pw = dsp.block_power(y)
    s = dsp.short_term(pw)
    return dict(integrated=round(dsp.integrated(pw), 1), lra=round(dsp.lra(pw), 1),
                quiet=round(float(s[soft].mean()), 1), loud=round(float(s[high].mean()), 1),
                true_peak=round(dsp.true_peak_db(y), 1),
                lim_pct=round(float((red < -0.5).mean() * 100), 1) if red is not None else 0.0,
                lim_max=round(max(0.0, float(-red.min())), 1) if red is not None else 0.0), s


def fade(y):
    k = int(0.03 * dsp.RATE)
    y = y.copy()
    if len(y) > 2 * k:
        r = np.linspace(0, 1, k, dtype=np.float32)[:, None]
        y[:k] *= r
        y[-k:] *= r[::-1]
    return y


def one(name, x, whole, a, b, start, out):
    """x starts at `start` seconds of the piece; whole = (I, LRA, true peak, seconds) of all of it."""
    I, R, tp, secs = whole
    pw = dsp.block_power(x)
    cur = dsp.current_gain(I, tp)
    wav = {"処理前": x, "いまのノーマライズ": x * np.float32(dsp.lin(cur))}
    now = wav["いまのノーマライズ"]
    lines, reds, infos = {"いまのノーマライズ": np.full(len(pw), cur)}, {}, {}
    for s in dsp.EXTRA:
        (y, total, fast), e = dsp.plan_d(now, R, secs, tp + cur, s)
        wav["D" + s], reds["D" + s], infos["D" + s] = y, fast, dict(extra=e)
        lines["D" + s] = cur + e + total[: len(pw) * dsp.HOP].reshape(-1, dsp.HOP).mean(1)
    wav["C中_昔ながらの圧縮"], reds["C中_昔ながらの圧縮"], g = dsp.compander(now, "中")
    lines["C中_昔ながらの圧縮"] = cur + g
    live = "参考_Auto Leveler 相当"
    wav[live], reds[live] = dsp.live_leveler(now)
    a, b = int((a - start) * dsp.RATE), int((b - start) * dsp.RATE)
    d = out / re.sub(r'[<>:"/\\|?*]', "_", name)
    (d / "音量をそろえた組").mkdir(parents=True, exist_ok=True)
    st, short = {}, {}
    s0 = dsp.short_term(pw)
    heard = s0 > max(-60.0, I - 25.0)
    soft = heard & (s0 <= np.percentile(s0[heard], 10))
    high = heard & (s0 >= np.percentile(s0[heard], 95))
    for k, v in wav.items():
        st[k], short[k] = stats(v, soft, high, reds.get(k))
    cut = {k: fade(v[a:b]) for k, v in wav.items()}
    loud = {k: dsp.integrated(dsp.block_power(v)) for k, v in cut.items()}
    base = min(loud.values())
    files = []
    for no, k in VERSIONS:
        f = f"{no}_{k}.wav"
        sf.write(d / f, cut[k], dsp.RATE, subtype="PCM_24")
        sf.write(d / "音量をそろえた組" / f, cut[k] * np.float32(dsp.lin(base - loud[k])), dsp.RATE, subtype="PCM_24")
        files.append(dict(label=k, file=f, match=float(dsp.lin(base - loud[k]))))
    figure.draw(d / "図.png", name, short, lines, reds, st, infos, (a / dsp.RATE, b / dsp.RATE), len(x) / dsp.RATE, start)
    text = [f"\n{name}  {secs:.0f}s  切り出し {start + a / dsp.RATE:.0f}s から  I={I:.1f} LRA={R:.1f} TP={tp:.1f}  今の量={cur:+.1f} dB"]
    for no, k in VERSIONS:
        text.append(f"  {k:14s} " + " ".join(f"{q}={v}" for q, v in st[k].items())
                    + "".join(f" {q}={v:.2f}" for q, v in infos.get(k, {}).items() if q == "extra"))
    return dict(name=name, dir=d.name, files=files, stats=st, secs=(b - a) / dsp.RATE), "\n".join(text)


def work(path, synth_name, out, excerpt, stream):
    if synth_name:
        import synth
        x = synth.ALL[synth_name]().astype(np.float32)
        pw = dsp.block_power(x)
        secs = len(x) / dsp.RATE
        a, b = pick(excerpt, dsp.short_term(pw), secs, dsp.integrated(pw))
        return one(synth_name, x, (dsp.integrated(pw), dsp.lra(pw), dsp.true_peak_db(x), secs), a, b, 0.0, out)
    # The whole piece is only measured; sound is kept just around the excerpt (concerts are hours long).
    d = find_ffmpeg()
    m = ff.decode(path, d, keep_pcm=False, stream=stream)
    secs = len(m["S"]) * 0.1
    whole = (float(m["I"][-1]), float(m["LRA"][-1]), float(dsp.db(m["true_peak"][-1])), secs)
    a, b = pick(excerpt, m["S"], secs, whole[0])
    start = max(0.0, a - 30.0)
    p = ff.decode(path, d, stream=stream, start=start, secs=b + 10.0 - start)
    pw = dsp.block_power(p["pcm"])
    for ours, theirs in ((dsp.integrated(pw), p["I"][-1]), (dsp.lra(pw), p["LRA"][-1])):
        assert abs(ours - theirs) < 0.6, (ours, theirs)  # our meter must agree with the product's one
    return one(Path(path).stem, p["pcm"], whole, a, min(b, start + len(p["pcm"]) / dsp.RATE), start, out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("files", nargs="*")
    ap.add_argument("--out", required=True)
    ap.add_argument("--synth", action="store_true")
    ap.add_argument("--stream", type=int)
    ap.add_argument("--excerpt", default="auto")
    o = ap.parse_args()
    out = Path(o.out)
    out.mkdir(parents=True, exist_ok=True)
    jobs = [(None, n) for n in (__import__("synth").ALL if o.synth else [])] + [(f, None) for f in o.files]
    with ProcessPoolExecutor(min(4, max(1, len(jobs)))) as ex:
        res = [ex.submit(work, f, n, out, o.excerpt, o.stream) for f, n in jobs]
        done = []
        for q in res:
            d, text = q.result()
            print(text)
            done.append(d)
    idx = out / "結果.json"
    old = json.loads(idx.read_text("utf-8")) if idx.exists() else []
    names = {d["name"] for d in done}
    done = [d for d in old if d["name"] not in names and (out / d["dir"]).is_dir()] + done
    idx.write_text(json.dumps(done, ensure_ascii=False, indent=1), "utf-8")
    page.write(out / "聴き比べ.html", done)


if __name__ == "__main__":
    main()
