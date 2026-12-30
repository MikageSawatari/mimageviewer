"""Offline page that switches between the versions at the same position."""
import json
from pathlib import Path

HTML = """<!DOCTYPE html><html lang="ja"><meta charset="utf-8"><title>強弱の大きい曲の聴き比べ</title>
<style>body{font:15px/1.7 "Yu Gothic UI",Meiryo,sans-serif;max-width:980px;margin:24px auto;padding:0 16px;color:#191919;background:#fff}
section{border-top:1px solid #ddd;padding:16px 0}h2{margin:0 0 8px;font-size:18px}
button{font:inherit;padding:8px 14px;margin:3px;border:1px solid #888;border-radius:6px;background:#fff;color:#191919;cursor:pointer}
button[aria-pressed=true]{background:#1d5fae;color:#fff;border-color:#1d5fae;font-weight:bold}
input[type=range]{width:100%}img{max-width:100%;margin-top:10px;border:1px solid #ddd}</style>
<h1 style="font-size:22px">強弱の大きい曲の聴き比べ</h1>
<p>ボタンを押すと、<b>同じ位置のまま</b>音だけが切り替わります。「平均の音量をそろえる」を入れると、音量の差ではなく、強弱の付き方と音質だけを比べられます。</p>
<div id="list"></div><script>
const D=__DATA__;let playing=null;
for(const s of D){const e=document.createElement('section');
e.innerHTML='<h2></h2><div class="b"></div><p><button class="p">再生</button> <label><input type="checkbox" class="m"> 平均の音量をそろえる</label> <span class="t"></span></p><input type="range" min="0" step="0.1" value="0" aria-label="再生位置"><details><summary>図と数字</summary></details>';
e.querySelector('h2').textContent=s.name;const im=new Image();im.loading='lazy';im.alt='音量の図';im.src=encodeURIComponent(s.dir)+'/'+encodeURIComponent('図.png');e.querySelector('details').append(im);
const a=s.files.map(f=>{const x=new Audio();x.preload='metadata';x.src=encodeURIComponent(s.dir)+'/'+encodeURIComponent(f.file);return x});let cur=1;
const p=e.querySelector('.p'),m=e.querySelector('.m'),r=e.querySelector('input[type=range]'),t=e.querySelector('.t');r.max=s.secs;
const vol=()=>a.forEach((x,i)=>x.volume=m.checked?Math.min(1,s.files[i].match):1);
const btn=s.files.map((f,i)=>{const b=document.createElement('button');b.textContent=f.label.replace('_',': ');b.onclick=()=>{const on=!a[cur].paused,at=a[cur].currentTime;a[cur].pause();cur=i;a[i].currentTime=at;vol();if(on)a[i].play();show()};e.querySelector('.b').append(b);return b});
const show=()=>{btn.forEach((b,i)=>b.setAttribute('aria-pressed',i===cur));p.textContent=a[cur].paused?'再生':'止める'};
const stop=()=>{a[cur].pause();show()};
p.onclick=()=>{if(a[cur].paused){if(playing&&playing!==stop)playing();playing=stop;vol();a[cur].play()}else a[cur].pause();show()};
m.onchange=vol;r.oninput=()=>a[cur].currentTime=+r.value;
a.forEach((x,i)=>{x.ontimeupdate=()=>{if(i===cur){r.value=x.currentTime;t.textContent=Math.floor(x.currentTime/60)+':'+String(Math.floor(x.currentTime%60)).padStart(2,'0')}};x.onended=show});show();
document.getElementById('list').append(e)}
</script></html>"""


def write(path, done):
    slim = [{k: d[k] for k in ("name", "dir", "files", "secs")} for d in done]
    Path(path).write_text(HTML.replace("__DATA__", json.dumps(slim, ensure_ascii=False).replace("</", "<\\/")), "utf-8")
