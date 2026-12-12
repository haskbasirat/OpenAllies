"""Build an offline review from a compare_berlin.py --mode all --full run.

Pass the three output folders in order (orders, trees, film). No screenshot
is copied. The optional fourth folder holds an earlier zoom-1 orders run.
"""
import argparse
import json
import os
from pathlib import Path
from urllib.parse import quote

from compare_berlin import ROOT, REFERENCE, FILM, compare


def generate(orders, trees, film, baseline=None, combat=None):
    dest = ROOT / "target/same-map/review.html"
    dest.parent.mkdir(exist_ok=True)

    def link(file):
        return quote(Path(os.path.relpath(file.resolve(strict=True), dest.parent)).as_posix())

    def report(directory):
        return json.loads((directory / "comparison.json").read_text(encoding="utf-8"))

    runs = [report(p) for p in (orders, trees, film)]
    groups = {}

    def add(group, label, path, tick=None, left=None, old=None):
        groups.setdefault(group, []).append(dict(label=label, image=link(path), tick=tick,
                                               reference=link(left) if left else None,
                                               previous=link(old) if old else None))

    add("Headquarters", "Night lighting", orders / "starting.png", runs[0]["ticks"]["starting"],
        ROOT / "qa-output/compare/original-raw/berlin-0005s.png", baseline / "starting.png" if baseline else None)
    for k, tick in runs[2]["ticks"].items():
        tag = "start" if k == "opening" else k.removeprefix("fight")
        if tag != "start" and int(tag) != tick:
            raise ValueError(f"Film screenshot {k} reached tick {tick}. Recheck the camera timing.")
        add("Battle replay", "Opening" if tag == "start" else f"Tick {tick:,}",
            film / f"{k}.png", tick, REFERENCE / f"{FILM}-{tag}.png")
    for key, title in [
            ("queue160", "HQ ordered"), ("queue520", "Production"), ("truck", "Truck exit"),
            ("ghost", "Placement"), ("deploy740", "Approach"), ("deploy810", "Deployment"),
            ("deploy884", "Unpacking"), ("deployed", "HQ ready"), ("choices", "Roster"),
            ("production1180", "Training"), ("production1350", "First arrivals"),
            ("production1520", "Reinforcements"), ("unit", "Selection"),
            ("moving1540", "Move order"), ("moving1570", "In motion"), ("moving1610", "Arrival"),
            ("moving1780", "At rest")]:
        add("Recruitment & movement", title, orders / f"{key}.png", runs[0]["ticks"].get(key))
    events = next(e for e in runs[1]["trees"].values() if {2, 4, 5, 6, 7} <= {i["state"] for i in e})
    frames = {tick: name for name, tick in runs[1]["ticks"].items() if name.startswith("tree")}
    stages = {2: "Falling", 4: "Bounce", 5: "Sinking", 6: "Cleared", 7: "Regrowing"}
    selected = {max(t for t in frames if t < events[0]["tick"]): "Before impact"}
    for state, stage in stages.items():
        ticks = [e["tick"] for e in events if e["state"] == state]
        for t in dict.fromkeys([ticks[0], ticks[len(ticks) // 2], ticks[-1]]):
            selected[t] = stage
    selected[max(frames)] = "Restored"
    for t, label in selected.items():
        add("Tree collision", label, trees / f"{frames[t]}.png", t)
    errors = runs[0]["mean_absolute_channel_error"].get("starting", {})
    before = compare(baseline, "orders").get("starting", {}) if baseline else {}
    metrics = []
    for key, title in [("lamp", "Lamp"), ("windows", "Windows"), ("entrance", "Doorway"),
                       ("trees", "Trees"), ("terrain_and_hq", "Terrain and HQ")]:
        if key in before and key in errors:
            metrics.append(f"<td>{title}<b>{before[key]:.2f} → {errors[key]:.2f}</b></td>")
    summary = ("<table><tr>" + "".join(metrics) + "</tr></table>"
               "<p>Average absolute RGB difference from the original, per channel out of 255. "
               "Lower is closer. Each pair shows Development 30 followed by 31.</p>") if metrics else ""
    details = ""
    if combat:
        recordings = json.loads(combat.read_text(encoding="utf-8"))["films"]
        rows = []
        for name, label, previous in [("Berlin2v2_1", "Berlin", 277), ("Comrades2v2_0", "Comrades", 335),
                                      ("Farmhouses4FFA_0", "Farmhouses", 250), ("Kursk2v2_0", "Kursk", 282)]:
            run = recordings[name]
            last = run["first_failed_checkpoint"] or {}
            first_combat = run["subsystems"]["combat"]["first"] or {}
            total = run["checkpoints_checked"]
            rows.append(f'<tr><th>{label}</th><td>{previous} / {total}</td>'
                        f'<td>{run["checkpoints_matched"]} / {total}</td><td>{last.get("tick", "—")}</td>'
                        f'<td>{first_combat.get("tick", "—")}</td></tr>')
        details = ('<p>These counts track replay checkpoints. An individual unit can differ before the next '
                   'checkpoint. The last two original frames include the mission result.</p>'
                   '<table><tr><th>Map</th><th>Development 30</th><th>Development 31</th>'
                   '<th>First failed checkpoint<br>Tick</th><th>First combat difference<br>Sample tick</th></tr>'
                   + "".join(rows) + "</table>")
    dest.write_text(PAGE.replace("/*SCENES*/", json.dumps(groups)).replace("<!--METRICS-->", summary)
                    .replace("<!--COMBAT-->", details),
                    encoding="utf-8")
    print(dest)


PAGE = """<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>OpenAllies · Berlin comparison</title>
<style>
*{box-sizing:border-box}body{background:#131817;color:#edece4;font:15px/1.45 system-ui;margin:0 auto;
width:min(96%,1450px);padding:20px 0}header,nav,footer,.row{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
header,footer{justify-content:space-between}h1{font-size:24px;margin:0;font-weight:550;letter-spacing:-.6px}
small,#counter{font:13px ui-monospace,monospace;color:#d5c797}nav{margin:14px auto}
button,select{font:inherit;border:1px solid #49534d;background:#212824;color:#edece4;cursor:pointer;
border-radius:5px;padding:7px 13px}button:disabled{opacity:.4;cursor:default}button[aria-pressed=true],button:hover:not(:disabled)
{background:#d5c797;color:#101716}button:focus-visible,select:focus-visible{outline:2px solid #fff}
#view{position:relative;overflow:hidden;background:black;aspect-ratio:16/9;width:100%;--split:47%}
#view img{display:block;width:100%;position:absolute;top:0;left:0;user-select:none;pointer-events:none}
#view.close{aspect-ratio:1920/625}#view.close img{top:-20.8%}#left{clip-path:inset(0 calc(100% - var(--split)) 0 0)}
#bar{position:absolute;top:0;bottom:0;width:2px;left:var(--split);background:#f7dc88;pointer-events:none}
#bar:before{content:'◂ ▸';position:absolute;top:50%;left:1px;transform:translate(-50%,-50%);padding:6px;
white-space:nowrap;color:#121914;background:#f7dc88;border-radius:4px}
#slide{position:absolute;inset:0;width:100%;height:100%;margin:0;cursor:ew-resize;opacity:0}
#slide:focus-visible+#bar{box-shadow:0 0 8px white}footer{margin:10px 0}p{color:#b9c5bd;margin:9px 0}
table{width:100%;margin-top:18px;border-collapse:collapse}td{padding:10px;border-block:1px solid #49534d;color:#b9c5bd}
b{display:block;font:600 16px/1.8 ui-monospace,monospace;color:#edece4}
#combat{overflow:auto}#combat td,th{text-align:left;padding:6px 14px;white-space:nowrap;font-variant-numeric:tabular-nums}
[hidden]{display:none!important}@media(max-width:680px){td{display:inline-block}button{font-size:13px}h1{font-size:20px}}
</style>
<header><h1>Berlin <small>2v2 &nbsp; / &nbsp; 1920 × 1080</small></h1><small>OPENALLIES &nbsp; · &nbsp; DEVELOPMENT 31</small></header>
<nav aria-label="Scenes"></nav>
<div id="view"><img id="right" alt="Development 31"><img id="left" alt="Reference">
<input id="slide" type="range" min="0" max="100" value="47" aria-label="Image divider"><div id="bar"></div></div>
<footer><div class="row"><button id="prev" aria-label="Previous frame">←</button>
<select id="frames" aria-label="Captured frame"></select><button id="next" aria-label="Next frame">→</button>
<span id="counter"></span></div>
<div class="row" id="controls"><select id="source" aria-label="Left image"><option>Original</option>
<option>Development 30</option></select><button id="onlyLeft">Left</button><button id="both">Split</button>
<button id="onlyRight">Right · Development 31</button></div></footer>
<p id="note"></p><div id="metrics"><!--METRICS--></div><div id="combat"><!--COMBAT--></div>
<script>
const data=/*SCENES*/, names=Object.keys(data), $=id=>document.getElementById(id);
const notes=[
"Drag the divider across the lamps, doorway and tree shadows. Both captures show five seconds on the same map.",
"The original player view is on the left and the Rust observer view is on the right. Later combat diverges. Compare the battlefield above the controls.",
"Development 31 live match. These frames follow a single truck, its new headquarters and a five-member reconnaissance regiment.",
"Development 31 live match. Watch the tree in the truck's path. Frame spacing varies, so use the tick labels to judge timing."];
let group=0,index=0;
function split(n){$('slide').value=n;$('view').style.setProperty('--split',n+'%')}
function show(i){
 const entries=data[names[group]], frame=entries[i]; if(!frame)return;
 index=i;$('frames').selectedIndex=i;$('prev').disabled=!i;$('next').disabled=i===entries.length-1;
 $('counter').textContent=(i+1)+' / '+entries.length;
 $('right').src=frame.image;$('right').alt='Development 31 · '+frame.label;
 for(const id of ['left','slide','bar','controls'])$(id).hidden=!frame.reference;
 if(frame.reference){
  $('source').options[1].disabled=!frame.previous;
  if(!frame.previous)$('source').selectedIndex=0;
  $('left').src=$('source').selectedIndex?frame.previous:frame.reference;
  $('left').alt=$('source').value+' · '+frame.label;
 }
}
function select(g){
 group=g;$('frames').replaceChildren();$('view').classList.toggle('close',!group);
 document.querySelectorAll('nav button').forEach((b,i)=>b.setAttribute('aria-pressed',i===g));
 for(const f of data[names[g]])$('frames').add(new Option(f.label+(f.tick&&!f.label.startsWith('Tick')?' · '+f.tick:'')));
 $('metrics').hidden=!!g;$('combat').hidden=g!==1;$('note').textContent=notes[g];split(47);show(0);
}
names.forEach((name,g)=>{const b=document.createElement('button');b.textContent=name;b.onclick=()=>select(g);
document.querySelector('nav').append(b)});
$('prev').onclick=()=>show(index-1);$('next').onclick=()=>show(index+1);
$('frames').onchange=e=>show(e.target.selectedIndex);$('source').onchange=()=>show(index);
$('slide').oninput=e=>split(e.target.value);$('onlyLeft').onclick=()=>split(100);
$('both').onclick=()=>split(47);$('onlyRight').onclick=()=>split(0);
document.addEventListener('keydown',e=>{if(['INPUT','SELECT'].includes(e.target.tagName))return;
 if(e.key==='ArrowRight')show(index+1);if(e.key==='ArrowLeft')show(index-1)});
select(0);
</script></html>"""


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for mode in ("orders", "trees", "film"):
        parser.add_argument(mode, type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--combat", type=Path, help="Full four-recording report from the combat_trace example")
    generate(**vars(parser.parse_args()))
