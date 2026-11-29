"""Build a local HTML page that compares the outputs of compare_upscale.py.

Usage:
  python make_compare_html.py <compare_root>

<compare_root> holds one sub folder per run (for example h1200, h2048), each with
the manifest.json written by compare_upscale.py --source-height N. The script
writes into <compare_root>:
  crops/   one detail crop per page, model and run (PNG)
  originals/  copies of the original pages, so the page works without
              cross-drive file:// references
  thumbs/  small JPEG thumbnails of the original pages
  index.html

The page is meant to be opened locally (file://) and only uses relative paths
inside <compare_root>. It never uploads anything.

List view: one row per page with the same crop from the original page, the
shrunk input and each model output, all scaled to the same size.
Detail view: click a row to compare the full images at any position and zoom.
"""

from __future__ import annotations

import html
import json
import shutil
import sys
from pathlib import Path

import numpy as np
from PIL import Image

CROP_FRACTION = 0.22  # crop width as a fraction of the page width
CROP_DISPLAY = 420  # crop width in the list view (px)
THUMB_WIDTH = 220


def detail_center(original: Image.Image) -> tuple[float, float]:
    """Pick the crop center (0..1) with the most line and tone detail.

    Uses the mean absolute Laplacian on a small grayscale copy, which favors
    drawn areas over flat borders, and keeps 6% away from the page edges.
    """
    small = original.convert("L")
    small.thumbnail((384, 384))
    a = np.asarray(small, dtype=np.float32)
    lap = np.abs(4 * a[1:-1, 1:-1] - a[:-2, 1:-1] - a[2:, 1:-1] - a[1:-1, :-2] - a[1:-1, 2:])
    h, w = lap.shape
    cw = max(8, int(w * CROP_FRACTION))
    ch = cw
    margin_x, margin_y = int(w * 0.06), int(h * 0.06)
    best, best_xy = -1.0, (w // 2, h // 2)
    step = max(2, cw // 6)
    for y in range(margin_y, max(margin_y + 1, h - ch - margin_y), step):
        for x in range(margin_x, max(margin_x + 1, w - cw - margin_x), step):
            v = float(lap[y : y + ch, x : x + cw].mean())
            if v > best:
                best, best_xy = v, (x + cw // 2, y + ch // 2)
    return best_xy[0] / w, best_xy[1] / h


def crop_norm(img: Image.Image, cx: float, cy: float, frac_w: float, aspect: float) -> Image.Image:
    w, h = img.size
    cw = frac_w * w
    chh = cw * aspect
    x0 = min(max(cx * w - cw / 2, 0), w - cw)
    y0 = min(max(cy * h - chh / 2, 0), h - chh)
    box = tuple(round(v) for v in (x0, y0, x0 + cw, y0 + chh))
    return img.crop(box).resize((CROP_DISPLAY, round(CROP_DISPLAY * aspect)), Image.Resampling.LANCZOS)


def main() -> int:
    root = Path(sys.argv[1]).resolve()
    runs = []
    for manifest_path in sorted(root.glob("*/manifest.json")):
        data = json.loads(manifest_path.read_text(encoding="utf-8"))
        runs.append((manifest_path.parent, data))
    if not runs:
        print(f"No */manifest.json under {root}", file=sys.stderr)
        return 2
    (root / "crops").mkdir(exist_ok=True)
    (root / "thumbs").mkdir(exist_ok=True)
    (root / "originals").mkdir(exist_ok=True)

    centers: dict[str, tuple[float, float]] = {}
    thumbs: dict[str, str] = {}
    out_runs = []
    for run_dir, data in runs:
        run_name = run_dir.name
        pages = []
        for entry in data["pages"]:
            page = entry["page"]
            stem = Path(page).stem
            original_path = Path(entry["original_path"])
            with Image.open(original_path) as orig:
                orig = orig.convert("RGB")
                if page not in centers:
                    centers[page] = detail_center(orig)
                    thumb = orig.copy()
                    thumb.thumbnail((THUMB_WIDTH, THUMB_WIDTH * 2))
                    tname = f"thumbs/{stem}.jpg"
                    thumb.save(root / tname, quality=85)
                    thumbs[page] = tname
                    copy = root / "originals" / original_path.name
                    if not copy.exists():
                        shutil.copy2(original_path, copy)
                cx, cy = centers[page]
                aspect = 1.0
                cells = []
                name = f"crops/{run_name}__{stem}__original.png"
                crop_norm(orig, cx, cy, CROP_FRACTION, aspect).save(root / name)
                cells.append({"label": f"原本 ({orig.width}x{orig.height})", "crop": name,
                              "full": f"originals/{original_path.name}", "seconds": None})
            if entry.get("source_file"):
                with Image.open(run_dir / entry["source_file"]) as src:
                    name = f"crops/{run_name}__{stem}__input.png"
                    crop_norm(src.convert("RGB"), cx, cy, CROP_FRACTION, aspect).save(root / name)
                    cells.append({"label": f"入力 ({src.width}x{src.height}、縮小)", "crop": name,
                                  "full": f"{run_name}/{entry['source_file']}", "seconds": None})
            for out in entry["outputs"]:
                with Image.open(run_dir / out["file"]) as im:
                    name = f"crops/{run_name}__{stem}__{out['label']}.png"
                    crop_norm(im.convert("RGB"), cx, cy, CROP_FRACTION, aspect).save(root / name)
                    label = {
                        "realcugan_4x": "Real-CUGAN 4x",
                    }.get(out["label"], out["label"].replace("mangajanai_", "MangaJaNai ").replace("_", " "))
                    cells.append({"label": f"{label} ({im.width}x{im.height})", "crop": name,
                                  "full": f"{run_name}/{out['file']}", "seconds": out["seconds"]})
            pages.append({"page": page, "thumb": thumbs[page], "center": centers[page], "cells": cells})
            print(f"{run_name}: {page}")
        out_runs.append({"name": run_name, "source_height": data.get("source_height"),
                         "provider": data.get("provider"), "tile": data.get("tile"), "pages": pages})

    payload = json.dumps(out_runs, ensure_ascii=False)
    (root / "index.html").write_text(PAGE.replace("__DATA__", payload.replace("</", "<\\/")), encoding="utf-8")
    print(f"Wrote {root / 'index.html'}")
    return 0


PAGE = r"""<!doctype html>
<html lang="ja">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>MangaJaNai 比較</title>
<style>
:root { --bg:#f6f6f4; --fg:#1d1d1b; --muted:#6b6b66; --line:#d9d9d4; --panel:#ffffff; --accent:#2f6fde; }
@media (prefers-color-scheme: dark) { :root { --bg:#1b1b1a; --fg:#ecece8; --muted:#a3a39c; --line:#3a3a37; --panel:#252523; --accent:#7aa7ff; } }
* { box-sizing: border-box; }
body { margin:0; background:var(--bg); color:var(--fg); font: 14px/1.5 "Yu Gothic UI", "Meiryo", system-ui, sans-serif; }
header { position: sticky; top:0; z-index:5; background:var(--bg); border-bottom:1px solid var(--line); padding:10px 16px; display:flex; gap:16px; align-items:center; flex-wrap:wrap; }
h1 { font-size:16px; margin:0; }
.note { color:var(--muted); font-size:12px; max-width:900px; }
.tabs button, .ctl button { border:1px solid var(--line); background:var(--panel); color:var(--fg); padding:4px 10px; border-radius:6px; cursor:pointer; }
.tabs button.on { border-color:var(--accent); color:var(--accent); font-weight:600; }
main { padding:12px 16px; }
.row { display:grid; grid-template-columns: 120px repeat(var(--cols), minmax(0, 1fr)); gap:8px; margin-bottom:18px; align-items:start; }
.row .thumb img { width:100%; border:1px solid var(--line); cursor:pointer; }
.row .thumb div { font-size:12px; color:var(--muted); word-break:break-all; }
.cell { background:var(--panel); border:1px solid var(--line); border-radius:6px; overflow:hidden; cursor:zoom-in; }
.cell img { width:100%; display:block; }
.cell .cap { font-size:12px; padding:4px 6px; color:var(--muted); }
.cell .cap b { color:var(--fg); font-weight:600; }
.pix .cell img, .pix .view img { image-rendering: pixelated; }
#detail { display:none; }
#detail.on { display:block; }
.dhead { display:flex; gap:12px; align-items:center; flex-wrap:wrap; margin-bottom:10px; }
.dbody { display:grid; grid-template-columns: 200px 1fr; gap:12px; }
.ov { position:relative; }
.ov img { width:100%; display:block; border:1px solid var(--line); cursor:crosshair; }
.ov .rect { position:absolute; border:2px solid var(--accent); pointer-events:none; }
.views { display:grid; grid-template-columns: repeat(auto-fill, minmax(360px, 1fr)); gap:8px; }
.view { position:relative; height:var(--vh, 420px); overflow:hidden; background:#000; border:1px solid var(--line); border-radius:6px; cursor:crosshair; }
.view img { position:absolute; left:0; top:0; max-width:none; user-select:none; -webkit-user-drag:none; }
.view .cap { position:absolute; left:0; top:0; background:rgba(0,0,0,.65); color:#fff; font-size:12px; padding:2px 6px; border-bottom-right-radius:6px; z-index:2; }
label { color:var(--muted); font-size:12px; }
@media (max-width: 900px) { .row { grid-template-columns: 1fr 1fr; } .dbody { grid-template-columns: 1fr; } }
</style>
</head>
<body>
<header>
  <h1>MangaJaNai 比較</h1>
  <div class="tabs" id="tabs"></div>
  <label><input type="checkbox" id="pix"> 画素を拡大表示 (補間なし)</label>
  <div class="note" id="note"></div>
</header>
<main>
  <section id="list"></section>
  <section id="detail">
    <div class="dhead">
      <button id="back">一覧へ戻る</button>
      <b id="dtitle"></b>
      <label>表示範囲 <input type="range" id="zoom" min="0.03" max="0.6" step="0.01" value="0.15"> <span id="zoomv"></span></label>
      <label>高さ <input type="range" id="vh" min="240" max="1000" step="20" value="420"></label>
      <span class="note">左の縮小図か各画像をクリックすると、その位置を中心に表示します。ホイールで表示範囲を変えます。</span>
    </div>
    <div class="dbody">
      <div class="ov"><img id="ovimg" alt=""><div class="rect" id="ovrect"></div></div>
      <div class="views" id="views"></div>
    </div>
  </section>
</main>
<script>
const RUNS = __DATA__;
let run = 0, cur = null, cx = .5, cy = .5;
const $ = id => document.getElementById(id);
function esc(s){ return String(s).replace(/[&<>"]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c])); }
function tabs(){
  $('tabs').innerHTML = RUNS.map((r,i)=>`<button class="${i===run?'on':''}" data-i="${i}">入力の高さ ${esc(r.source_height)}px</button>`).join('');
  $('tabs').querySelectorAll('button').forEach(b=>b.onclick=()=>{ run=+b.dataset.i; tabs(); list(); if(cur!==null) detail(cur); });
  const r = RUNS[run];
  $('note').textContent = `各ページ (約 4096px) を高さ ${r.source_height}px に縮小して入力にし、${r.provider === 'dml' ? 'DirectML' : 'CPU'} (タイル ${r.tile}px) で拡大した。原本は縮小前のページで、正解の参考。秒数は各モデルの処理時間 (初回はモデルの読み込みを含む)。`;
}
function list(){
  const r = RUNS[run];
  const cols = r.pages.length ? r.pages[0].cells.length : 0;
  $('list').innerHTML = r.pages.map((p,pi)=>`
    <div class="row" style="--cols:${cols}">
      <div class="thumb"><img src="${esc(p.thumb)}" data-pi="${pi}" alt=""><div>${esc(p.page)}</div></div>
      ${p.cells.map(c=>`<div class="cell" data-pi="${pi}"><img loading="lazy" src="${esc(c.crop)}" alt=""><div class="cap"><b>${esc(c.label)}</b>${c.seconds!=null?` · ${c.seconds} 秒`:''}</div></div>`).join('')}
    </div>`).join('');
  $('list').querySelectorAll('[data-pi]').forEach(e=>e.onclick=()=>detail(+e.dataset.pi));
}
function detail(pi){
  cur = pi;
  const p = RUNS[run].pages[pi];
  [cx, cy] = p.center;
  $('list').style.display='none'; $('detail').classList.add('on');
  $('dtitle').textContent = p.page;
  $('ovimg').src = p.thumb;
  $('views').innerHTML = p.cells.map(c=>`<div class="view"><div class="cap">${esc(c.label)}</div><img src="${esc(c.full)}" alt=""></div>`).join('');
  $('views').querySelectorAll('.view').forEach(v=>{
    v.querySelector('img').onload = layout;
    v.onclick = ev => { const img=v.querySelector('img'); const r=v.getBoundingClientRect();
      cx = (ev.clientX - r.left - img.offsetLeft) / img.width; cy = (ev.clientY - r.top - img.offsetTop) / img.height; layout(); };
    v.onwheel = ev => { ev.preventDefault(); const z=$('zoom'); z.value = Math.min(.6, Math.max(.03, +z.value * (ev.deltaY>0?1.15:1/1.15))); layout(); };
  });
  window.scrollTo(0,0); layout();
}
function layout(){
  if(cur===null) return;
  const z = +$('zoom').value; $('zoomv').textContent = `ページ幅の ${Math.round(z*100)}%`;
  document.documentElement.style.setProperty('--vh', $('vh').value+'px');
  cx = Math.min(1, Math.max(0, cx)); cy = Math.min(1, Math.max(0, cy));
  document.querySelectorAll('#views .view').forEach(v=>{
    const img = v.querySelector('img'); if(!img.naturalWidth) return;
    const vw = v.clientWidth, vh = v.clientHeight;
    const w = vw / z, h = w * img.naturalHeight / img.naturalWidth;
    img.style.width = w+'px'; img.style.height = h+'px';
    img.style.left = (vw/2 - cx*w)+'px'; img.style.top = (vh/2 - cy*h)+'px';
  });
  const ov = $('ovimg'), rect = $('ovrect'), v0 = document.querySelector('#views .view');
  if(ov.width && v0){ const rw = z*ov.width, rh = rw * v0.clientHeight / v0.clientWidth;
    rect.style.width=rw+'px'; rect.style.height=rh+'px'; rect.style.left=(cx*ov.width-rw/2)+'px'; rect.style.top=(cy*ov.height-rh/2)+'px'; }
}
$('ovimg').onclick = ev => { const r = ev.target.getBoundingClientRect(); cx=(ev.clientX-r.left)/r.width; cy=(ev.clientY-r.top)/r.height; layout(); };
$('ovimg').onload = layout;
$('zoom').oninput = layout; $('vh').oninput = layout; window.onresize = layout;
$('back').onclick = () => { cur=null; $('detail').classList.remove('on'); $('list').style.display=''; };
$('pix').onchange = e => document.body.classList.toggle('pix', e.target.checked);
tabs(); list();
</script>
</body>
</html>
"""

if __name__ == "__main__":
    sys.exit(main())
