"""T15: RGB-Abweichung in sRGB-Stufen. Benötigt die fünf GE-Bilder und den 2000×1188-Standardworkspace."""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[1] / "tests/T15_licht"
# Bildmitten aus den äußeren Wandkanten und der Unterkante der Wand.
CENTERS = {"01_Sonne": (787, 427), "02_Spot": (601, 428), "03_Punkt": (598, 425),
           "04_Streuung": (596, 425), "05_IES": (603, 430)}


def pixels(path):
    with Image.open(path) as im:
        return np.asarray(im.convert("RGB"), dtype=np.int16)


def check_contacts(image):
    # Sonnenbild, jeweils vor der beleuchteten Seite. Keine Schlagschatten.
    for label, x, y in [("Wand", 240, 394), ("Stufe", 450, 603),
                        ("Pfeiler", 400, 522), ("Kugel", 586, 516)]:
        def average(row):
            return image[row:row+4, x-6:x+6].mean()
        contrast = average(y+24) - average(y)
        print(f"{label}: {contrast:.1f}")
        assert 4 < contrast < 32, f"{label}: Kontakt zu schwach oder zu dunkel"


def measure(folder):
    # Gleiche vertikale FOV. Nur die gemeinsamen Bildstrahlen vergleichen.
    y, x = np.indices((849, 1190))
    bx = np.rint(971 + (x-595)*769/849).astype(int)
    by = np.rint(503 + (y-424)*769/849).astype(int)
    errors = []
    for name, (cx, cy) in CENTERS.items():
        ge = pixels(ROOT / "ge" / (name+".png"))
        be = pixels(folder / (name+"-BetterGE.png"))
        assert be.shape[:2] == (1188, 2000), be.shape
        delta = np.abs(ge[y+cy-424, x+cx-595] - be[by, bx])
        regions = [delta[12:-12, 12:-12], delta[190:375, 12:-12], delta[410:835, 12:-12]]
        row = [r.mean() for r in regions]
        print(name, *(f"{v:.2f}" for v in row))
        if name == "01_Sonne" and "--check" in sys.argv:
            check_contacts(ge[y+cy-424, x+cx-595])
            check_contacts(be[by, bx])
        errors.append(row)
    return np.array(errors)


def comparison_page():
    """Zeigt denselben Ausschnitt beider Originale, ohne die PNGs umzuschreiben."""
    page = """<!doctype html><html lang="de"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>T15 · Lichtvergleich</title>
<style>
body{background:#16191d;color:#eef2f6;font:16px system-ui;margin:3vw auto;width:min(94vw,1150px)}
h1{font-size:clamp(20px,3vw,32px)} header,footer{display:flex;align-items:center;gap:12px;flex-wrap:wrap}
select{background:#303943;color:inherit;padding:8px;font:inherit;border:1px solid #687481;border-radius:6px}
header{justify-content:space-between}main{position:relative;aspect-ratio:1166/825;margin:12px 0;overflow:hidden}
main div{position:absolute;inset:0;overflow:hidden}img{position:absolute;max-width:none;user-select:none}
#be{clip-path:inset(0 0 0 var(--cut))}i{position:absolute;top:0;bottom:0;left:var(--cut);border-left:2px solid #64e6c6}
input{flex:1;accent-color:#64e6c6}small{color:#bac6d3}
</style>
<header><h1>T15 · Lichtvergleich</h1><select id="scene" aria-label="Testszene">"""
    page += "".join(f'<option value="{name}" data-x="{x}" data-y="{y}">{name.replace("_"," ")}</option>'
                    for name, (x, y) in CENTERS.items())
    page += """</select><select id="version" aria-label="Better-GE-Version">
<option value="">Mit Kontaktverschattung</option>
<option value="ohne_kontakt/">Ohne Kontaktverschattung</option>
<option value="vorher/">Vor Lichtabgleich</option></select></header>
<main style="--cut:50%"><div><img id="ge" alt="GIANTS Editor"></div>
<div id="be"><img id="better" alt="Better GE"></div><i></i></main>
<footer><span id="left">GIANTS Editor</span><input type="range" min="0" max="100" value="50" aria-label="Trennlinie">Better GE</footer>
<label><input id="toggle" type="checkbox"> Links Better GE ohne Kontaktverschattung zeigen</label>
<p><small>Verschiebe die Trennlinie mit dem Regler oder den Pfeiltasten. Die Bilder sind an der Rückwand ausgerichtet.</small></p>
<script>
const $ = id => document.getElementById(id);
function show(){
  const scene = $('scene').selectedOptions[0];
  const set = (id,path,x,y,scale) => {
    const img = $(id);
    img.onload = () => {
      img.style.width = img.naturalWidth*scale*100/1166 + '%';
      img.style.left = (583-x*scale)*100/1166 + '%';
      img.style.top = (412-y*scale)*100/825 + '%';
    };
    img.src = path;
  };
  const old = $('toggle').checked;
  $('left').textContent = $('ge').alt = old ? 'Better GE ohne Kontakt' : 'GIANTS Editor';
  if (old) set('ge','ohne_kontakt/'+scene.value+'-BetterGE.png',971,503,849/769);
  else set('ge','ge/'+scene.value+'.png',scene.dataset.x,scene.dataset.y,1);
  set('better',$('version').value+scene.value+'-BetterGE.png',971,503,849/769);
}
document.querySelector('input').oninput = e => document.querySelector('main').style.setProperty('--cut',e.target.value+'%');
$('toggle').onchange = $('scene').onchange = $('version').onchange = show;
show();
</script></html>"""
    (ROOT / "Vergleich.html").write_text(page, encoding="utf-8")


if __name__ == "__main__":
    if "--html" in sys.argv:
        comparison_page()
    print("Szene / Gesamt / Wandbereich / Bodenbereich")
    errors = measure(ROOT / "vorher" if "--before" in sys.argv else ROOT)
    if "--check" in sys.argv:
        assert errors[:, 0].max() < 6 and errors[:, 2].max() < 8, "T15 weicht zu stark ab"
