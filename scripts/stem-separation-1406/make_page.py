"""Builds the listening page from ROOT/audio and ROOT/results. Works from disk: audio is embedded in .js files."""
import argparse
import base64
import json
import subprocess
from pathlib import Path

import common
from common import AUDIO, RESULTS, STEMS, error_db
from stem_fission import load_audio

parser = argparse.ArgumentParser()
parser.add_argument("--out", type=Path, default=Path(r"C:\home\mimageviewer\target\review-audio\1406"))
parser.add_argument("--songs", nargs="+", required=True)
parser.add_argument("--settings", nargs="+", default=[
    "medium-bf16", "highest-bf16", "short-overlap-bf16", "kim-medium-bf16", "kim-short-overlap-bf16"])
args = parser.parse_args()
LABELS = {"medium": "Stem Fission Small: 標準 (medium。high も同じ計算)",
          "highest": "Stem Fission Small: 重なりを 2 倍にして丁寧に (highest)",
          "short-overlap": "Stem Fission Small: 重なりを減らして速く (こちらで試した設定)",
          "kim-medium": "Kim 版 (ボーカルだけ): 標準", "kim-short-overlap": "Kim 版 (ボーカルだけ): 重なりを減らして速く", "true": "正解 (分ける前の本物のパート)"}
(args.out / "audio").mkdir(parents=True, exist_ok=True)


def embed(source: Path, name: str, scale: float) -> str:
    flac = subprocess.run(["ffmpeg", "-v", "error", "-i", str(source), "-af", f"volume={scale:.8f}:precision=float", "-c:a", "flac", "-sample_fmt", "s16",
                           "-compression_level", "8", "-map_metadata", "-1", "-f", "flac", "-"],
                          capture_output=True, check=True).stdout
    file = f"audio/{name}.js"
    data = base64.b64encode(flac).decode()
    (args.out / file).write_text(f'window.PCM[{json.dumps(file)}]="{data}";', encoding="ascii")
    return file


def difference(waves, mix) -> str:
    error = error_db(sum(waves), mix)
    return "差はありません" if error < -80 else f"元の音との差は {error:.1f} dB です"


songs = []
for song in args.songs:
    info_file = AUDIO / song / "info.json"
    info = json.loads(info_file.read_text(encoding="utf-8")) if info_file.exists() else {}
    mix, rate = load_audio(AUDIO / song / "mix.wav")
    mix = mix.expand(2, -1)
    folders = [(s, RESULTS / song / s, "") for s in args.settings] + [("true", AUDIO / song, "true-")]
    # Decoded AAC goes above full scale. Lower the song and all its parts alike, so that 16 bits do not clip them.
    peak = float(mix.abs().max())
    for _, folder, prefix in folders:
        for name in (*STEMS, "other-residual"):
            if (path := folder / f"{prefix}{name}.wav").exists():
                peak = max(peak, float(load_audio(path)[0].abs().max()))
    scale = min(1.0, 0.98 / peak)
    print(f"{song}: peak {peak:.2f}, all files x{scale:.3f}")
    entry = {"label": info.get("label", song), "credit": info.get("credit", ""), "seconds": mix.shape[1] / rate,
             "mix": embed(AUDIO / song / "mix.wav", f"{song}-mix", scale), "sets": []}
    for setting, folder, prefix in folders:
        if not (folder / f"{prefix}vocals.wav").exists():
            continue
        if not (folder / f"{prefix}drums.wav").exists():  # a model that only separates the vocals
            entry["sets"].append({"label": LABELS[setting.rsplit("-", 1)[0]], "note": "ボーカルだけを取り出すモデルです。",
                                  "files": {"vocals": embed(folder / f"{prefix}vocals.wav", f"{song}-{setting}-vocals", scale)}})
            continue
        paths = {s: folder / f"{prefix}{s}.wav" for s in STEMS}
        waves = {s: load_audio(p)[0].expand(2, -1) for s, p in paths.items()}
        residual = mix - waves["vocals"] - waves["drums"] - waves["bass"]
        paths["other-residual"] = folder / "other-residual.wav"
        if not paths["other-residual"].exists():
            from stem_fission import save_wav
            save_wav(paths["other-residual"], residual, rate)
        entry["sets"].append({
            "label": LABELS[setting.rsplit("-", 1)[0] if prefix == "" else "true"],
            "note": info.get("true_note", "") if prefix else "",
            "sum_model": "4 つを標準の音量で足した音と、元の音の比較: " + difference(waves.values(), mix),
            "sum_residual": "「その他」を引き算で作っているので、4 つを標準の音量で足すと元の音に戻ります。",
            "files": {k: embed(p, f"{song}-{setting}-{k}", scale) for k, p in paths.items()}})
    if not entry["sets"]:
        print("skipped, nothing separated yet:", song)
        (args.out / entry["mix"]).unlink()
        continue
    songs.append(entry)
template = (Path(__file__).parent / "page_template.html").read_text(encoding="utf-8")
data = json.dumps(songs, ensure_ascii=False).replace("</", "<\\/")
(args.out / "index.html").write_text(template.replace("/*SONGS*/[]", data), encoding="utf-8")
print("wrote", args.out / "index.html")
