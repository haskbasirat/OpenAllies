"""Historical Expanded 14 Berlin regression, independent of the current edition.

Run with Python 3 and the prepared game in the parent of rust-rebuild.
Pillow is only needed to measure the optional archived screenshot comparisons.
All profiles, copied films, screenshots and measurements stay under target.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[2]
GAME = ROOT.parent
FILM = "Berlin2v2_1"
FIRST = "Game/ControlPanel/ActionButtons/ActionButtonsButton"
DEFAULT = ROOT / "target/bevy-ship/release/AxisAlliesBevy.exe"
REFERENCE = ROOT / "qa-output/fight-films"


def at(tick, name):
    return [{"until_tick": tick}, {"stats": name}, {"shot": name + ".png"}, {"dump": name + ".json"}]


def select(kind):
    return [{"click_actor": kind}, {"wait": .25}, {"move_at": [.38, .75]}]


def orders(trees=False):
    """Click the actual widgets and banner. No synthetic actor creation."""
    s = [{"until_state": "Battle"}, {"wait": .7}, {"click": "LoadingScreen/ReadyButton"},
         {"move_at": [.25, .25]}, {"zoom": 1.0}]
    s += at(80, "starting") + [{"zoom": 2.1}] + at(128, "wide")
    s += [{"zoom": 1.0}, {"wait": .6}, {"key": "NumpadAdd"}, {"key": "NumpadAdd"}]
    s += select("own_corps") + [{"click": FIRST}, {"wait": .25}, {"click": FIRST}, {"move_at": [.48, .8]}]
    for tick in [160, 310, 460, 520, 544, 585]:
        s += at(tick, f"queue{tick}")
    if trees:
        # The truck drives across the trees west of the starting HQ. The
        # foot regiment in the other run moves across the same patch.
        s += select("own_unit") + [{"look_at_point": [43, 382]}, {"zoom": 1.25},
                                   {"wait": .5}, {"rclick_world": [35, 382]},
                                   {"move_at": [.40, .83]}]
        for tick in range(632, 832, 5):
            s += [{"until_tick": tick}, {"stats": f"tree{tick}"}, {"shot": f"tree{tick}.png"}]
        s += [{"key": "NumpadAdd"}, {"key": "NumpadAdd"}]
        for tick in (850, 930, 1030, 1160, 1400, 1580, 1680):
            s += at(tick, f"tree{tick}")
        return s
    s += select("own_unit") + [{"shot": "truck.png"}, {"key": "P"}, {"wait": .3},
                              {"move_at": [.64, .27]}, {"wait": .2}, {"shot": "ghost.png"},
                              {"click_at": [.64, .27]}, {"move_at": [.38, .8]}]
    for tick in [611, 676, 740, 810, 884, 984, 1050]:
        s += at(tick, f"deploy{tick}")
    s += select("own_hq") + [{"shot": "deployed.png"}, {"click": FIRST}, {"wait": .35},
                            {"shot": "choices.png"}, {"click": FIRST}, {"move_at": [.48, .82]}]
    for tick in [1075, 1180, 1270, 1350, 1430, 1520]:
        s += at(tick, f"production{tick}")
    # A newly recruited soldier can be behind the Corps HQ from this angle.
    s += select("own_banner") + [{"shot": "unit.png"}, {"rclick_at": [.35, .20]}]
    for tick in [1540, 1570, 1610, 1660, 1720, 1780]:
        s += at(tick, f"moving{tick}")
    return s


def replay(full):
    """Use the four original seats, the original orders and the first player's camera."""
    s = [{"wait": 1}, {"click": "MainMenuInterface/MainMenu/MainMenuButtonFilm"},
         {"wait": 1.2}, {"click": "StagingFileLoadSavedDialog/SelectButton"}, {"until_state": "Battle"},
         {"wait": .7}, {"click": "LoadingScreen/ReadyButton"}, {"zoom": 2.1}, {"wait": .2},
         {"click": FIRST}, {"wait": .2}, {"look_at": "own_corps"}, {"move_at": [.35, .9]}]
    s += at(160, "opening")
    if full:
        for tick in [4937, 9768, 14598, 19428]:
            s += [{"key": "NumpadAdd"} for _ in range(8)]
            s += [{"until_tick": tick - 64}, {"key": "Backslash"}]
            s += at(tick, f"fight{tick:05}")
        s += [{"key": "NumpadAdd"} for _ in range(6)]
        s += [{"until_box": 30}, {"shot": "finished.png"}]
    return s


def compare(work, mode):
    """Measure absolute channel error in fixed, corresponding regions of the original captures."""
    try:
        from PIL import Image, ImageChops, ImageStat
    except ImportError:
        return {}
    if mode != "film":
        refs = {"starting": ROOT / "qa-output/compare/original-raw/berlin-0005s.png"}
        # The area below the original screenshot notification, at zoom 1.
        areas = {"lamp": (680, 388, 765, 521), "windows": (894, 303, 1032, 364),
                 "entrance": (1020, 534, 1142, 609), "trees": (265, 305, 651, 535),
                 "terrain_and_hq": (107, 216, 1810, 732)}
    else:
        refs = {"opening": REFERENCE / (FILM + "-start.png")}
        refs.update({f"fight{t:05}": REFERENCE / f"{FILM}-{t:05}.png" for t in [4937, 9768, 14598, 19428]})
        # Film playback uses the observer controls. Compare the field only.
        # The final two reference shots include the darkened Mission Lost
        # dialog. Keep the difference visible even if the outcome diverged.
        areas = {"battlefield": (110, 65, 1910, 730), "street_lamp_west": (1546, 701, 1566, 721),
                 "street_lamp_east": (1843, 562, 1863, 582), "hq_lamp": (832, 476, 868, 512)}
    result = {}
    for stem, ref in refs.items():
        shot = work / (stem + ".png")
        if not ref.is_file() or not shot.is_file():
            continue
        with Image.open(ref) as a, Image.open(shot) as b:
            if a.size != b.size or b.size != (1920, 1080):
                raise RuntimeError("The screenshot sizes differ")
            diff = ImageChops.difference(a.convert("RGB"), b.convert("RGB"))
            result[stem] = {k: round(sum(ImageStat.Stat(diff.crop(box)).mean) / 3, 2) for k, box in areas.items()}
    return result


def verify(work, mode, log):
    issues = [line for line in log.splitlines() if any(word in line for word in (
        "panicked at", "script: no on-screen", "script: widget", "script: no own_corps", "ERROR "))]
    if issues:
        raise RuntimeError("\n".join(issues[:4]))
    frames = {label: int(tick) for label, tick in re.findall(r"stats (\w+): tick (\d+)", log)}
    for name in frames:
        if not (work / (name + ".png")).is_file():
            raise RuntimeError(f"Missing screenshot {name}")
    result = {"ticks": frames, "mean_absolute_channel_error": compare(work, mode)}
    if mode == "film":
        if not re.search(r"film: launch .*Berlin2v2_1\.RFM", log) or "opening" not in frames:
            raise RuntimeError("The original Berlin recording did not open")
        for label, tick in frames.items():
            if label.startswith("fight") and int(label[5:]) != tick:
                raise RuntimeError(f"Recorded {label} at a different tick ({tick})")
        result["winners"] = dict(re.findall(r"stats (\w+): tick \d+ winner (\S+)", log))
        result["static_night_lights"] = [int(n) for n in re.findall(r"effects: (\d+) night fixtures on static scenery", log)]
        end = re.search(r"film: END_OF_FILM out_of_sync=(\w+) at tick (\d+)", log)
        if end:
            result.update(end_tick=int(end[2]), out_of_sync=end[1] == "true")
            checks = re.search(r"checkpoints_checked: (\d+), checkpoints_matched: (\d+)", log)
            if checks:
                result.update(checked=int(checks[1]), matched=int(checks[2]))
            mismatch = re.search(r"first_mismatch_details: Some\(CheckpointMismatch \{ record: (\d+)", log)
            if mismatch:
                result.update(first_mismatch=int(mismatch[1]))
    elif mode == "trees":
        entries = re.findall(r"stats tree(\d+): scenery (\d+) (\S+tree\S*) at \[([-\d.]+), ([-\d.]+)\] "
                             r"state (\d+) angle ([\d.]+) sink ([\d.]+) scale ([\d.]+)", log)
        transitions = {}
        for tick, index, name, x, y, state, angle, sink, scale in entries:
            if abs(float(x) - 43) <= 8 and abs(float(y) - 382) <= 9:
                transitions.setdefault(index, []).append({
                    "tick": frames["tree" + tick], "type": name, "state": int(state), "angle": float(angle),
                    "sink": float(sink), "scale": float(scale),
                })
        result["trees"] = transitions
        (work / "comparison.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        if not any({2, 4, 5, 6, 7} <= {e["state"] for e in events}
                   and events[-1]["tick"] < frames["tree1680"] for events in transitions.values()):
            raise RuntimeError(f"No complete tree transition at the truck crossing. Inspect {work}")
        hud = json.loads((work / "tree1680.json").read_text(encoding="utf-8"))
        if any(c.get("text") == "%s" for c in hud["commands"]):
            raise RuntimeError("Truck tooltip displayed an unresolved placeholder")
    else:
        events = [line.split("script: play ", 1)[1] for line in log.splitlines()
                  if "script: play " in line and "Player" in line]
        for phrase in ("recruited Player regiment_rus_hq_infantry", "deployed Player rus_hq_infantry",
                       "recruited Player regiment_rus_infantry_recon"):
            if not any(phrase in event for event in events):
                raise RuntimeError(f"Missing event {phrase}")
        positions = re.findall(r"stats moving(\d+): selected org (\d+) regiment_rus_infantry_recon "
                               r"(Move|Idle).* at Some\(Vec2\(([^,]+), ([^)]+)\)\) members (\d+)", log)
        if (len(positions) < 3 or len({r[1] for r in positions}) != 1
                or positions[0][2] != "Move" or positions[-1][2] != "Idle"
                or len({r[3:5] for r in positions}) < 2):
            raise RuntimeError(f"Regiment did not move and stop as expected {positions}")
        anchors = re.findall(r"stats moving(\d+): selected org \d+ regiment_rus_infantry_recon "
                             r".* members \d+ anchor Vec2\(([^,]+), ([^)]+)\)", log)
        if anchors:
            # The first soldier is offset in a formation. Check the point the
            # Move command actually owns, independent of the soldier's offset.
            goal = re.search(r"stats moving\d+: selected org \d+ regiment_rus_infantry_recon "
                             r"Move \{ to: Vec2\(([^,]+), ([^)]+)\)", log)
            if goal is None or len(anchors) != len(positions):
                raise RuntimeError("Missing movement goal or anchor sample")
            error_sq = sum((float(a) - float(b))**2 for a, b in zip(anchors[-1][1:], goal.groups()))
            if error_sq >= 1.0:
                raise RuntimeError(f"Regiment anchor stopped {error_sq**.5:.2f} m from the order")
            result.update(regiment_anchors=anchors, move_goal=goal.groups(), arrival_error=error_sq**.5)
        result.update(events=events, regiment_positions=positions)
    (work / "comparison.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(work, result["mean_absolute_channel_error"], flush=True)


def run(exe, mode, full):
    work = Path(tempfile.mkdtemp(prefix=f"berlin-{mode}-", dir=ROOT / "target"))
    print(work, flush=True)
    profile = work / "profile/AxisAlliesRust"
    profile.mkdir(parents=True)
    (profile / "settings.json").write_text(json.dumps({
        "lan_name": "Player", "uvars": {"AudioMainVolume": "0", "AudioMusicVolume": "0"}
    }), encoding="utf-8")
    script = work / "input.json"
    env = dict(os.environ, AA_UI_SCRIPT=str(script), AA_BEVY_VSYNC="1", AA_BEVY_WINDOW="1920x1080",
               AA_GAME_ROOT=str(GAME), APPDATA=str(profile.parent), AA_UI_SEED="15973",
               RUST_LOG="info,wgpu=error,naga=error")
    cmd = [exe]
    if mode != "film":
        env["AA_BEVY_START"] = "loading"
        cmd += ["--map", "(2v2)Berlin"]
        actions = orders(trees=mode == "trees")
    else:
        env.pop("AA_BEVY_START", None)
        # This original film records game 1.0.5.0. Never force its commands
        # into the default 1.0.5.16 game or use it as current-version proof.
        env["AA_EXPANDED_VERSION"] = "14"
        source = GAME / "reconstruction/qa-runs/compare-20261022/game/Profile/data/Films/archive-qa-20261101"
        films = work / "original/data/Films"
        films.mkdir(parents=True)
        for ext in ("RFM", "TGI"):
            shutil.copyfile(source / f"{FILM}.{ext}", films / f"{FILM}.{ext}")
        env["AA_FILM_ORIGINAL_PERSONAL"] = str(work / "original")
        actions = replay(full)
    script.write_text(json.dumps(actions + [{"exit": True}]), encoding="utf-8")
    startup = subprocess.STARTUPINFO()
    startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    log = work / "run.log"
    with log.open("wb") as file:
        subprocess.run(cmd, env=env, cwd=work, stdout=file, stderr=file, check=True, timeout=360 if full else 180,
                       startupinfo=startup, creationflags=subprocess.CREATE_NO_WINDOW)
    text = log.read_text(encoding="utf-8", errors="replace")
    if full and mode == "film":
        for tick in [4937, 9768, 14598, 19428]:
            if f"stats fight{tick:05}: tick {tick} " not in text:
                raise RuntimeError(f"Missing exact capture at tick {tick}")
        if "film: END_OF_FILM" not in text or not (work / "finished.png").is_file():
            raise RuntimeError("Failed to reach the end-of-film dialog")
    verify(work, mode, text)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", nargs="?", type=Path, default=DEFAULT)
    parser.add_argument("--mode", choices=("orders", "trees", "film", "both", "all"), default="both")
    parser.add_argument("--full", action="store_true", help="Also capture four later points in the original film")
    args = parser.parse_args()
    cases = {"both": ("orders", "film"), "all": ("orders", "trees", "film")}
    for case in cases.get(args.mode, (args.mode,)):
        run(args.exe.resolve(strict=True), case, args.full)
