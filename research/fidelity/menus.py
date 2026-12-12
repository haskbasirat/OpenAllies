"""Capture the installed Rust game's static menu screens on a private desktop.

Run on Windows with Python 3.11+, pywin32, NumPy and Pillow. All inputs, frames and diagnostics
go under target/fidelity/menus. The game runs muted with a new profile on a
desktop that is never switched into view. No files in the reference set change.

    python research/fidelity/menus.py --exe target/bevy-ship/release/AxisAlliesBevy.exe --window 1600x900 --name candidate

The seven current Expanded v16.1 captures are 1600x900. The three
Expanded v16 final QA references are 1024x768. The older
1920x1080 native images are historical, with no confirmed release provenance.
"""
import argparse
from hashlib import file_digest
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import tempfile
import uuid

import win32api
import win32con
import win32event
import win32file
import win32process
import win32security
import win32service

from metrics import compare
from reference import EXE_SHA, VERSION, require


ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / "target/fidelity/menus"
CURRENT = TARGET.parent / "native-36"
CURRENT_SIZE = (1600, 900)
CURRENT_LOG_SHA = "bcdd1344aa1c8b04f30021ee4a880a9eccee74c6c21b4d3c845e49d3d3b21940"
# Chronological order of PrintScreen events in the private QA log.
CURRENT_FRAMES = {
    "01-main-menu": (12, "817b039b1ed0f59f9a83eb79fa5171d03661042f357a8cbee58a813a8b4ed459"),
    "08-options-dialog": (13, "2bd57b523db954de79512931e4de0d3a471630a38b33baa7c5373ff8f6a79a80"),
    "02-single-player": (14, "3972c8597f068b3bc95bdc00b7983ab431aa2d3995f517bcbd83678e74e4a846"),
    "03-custom-staging": (15, "1ae65d0ec9e68442b08c7c32194e9c497eb6a216e872bd6d3e9c83ffa603c9ec"),
    "04-random-map-dialog": (16, "dd563bd3ed514e3d23633cb8e41fe9628dceb90737a3e90c251f259ff4995cd1"),
    "05-scenario-map-list": (17, "2ec05c323e06f90cb1b4398cbdf1deb0aa20960288379b2d1496415c7c6dc881"),
    "06-loading-screen": (18, "08ae789c7fd35aa34b74cd9a2bca3329642ccea8509a46718df2a79a12db8b72"),
}
# Full images are always measured. Additional fixed boxes separate the
# controls from overlays and movies. No resampling or image edits.
REGIONS = {
    "01-main-menu": {"Menu buttons": (1269, 253, 1544, 799), "Version": (201, 871, 315, 896)},
    "02-single-player": {"Mode buttons": (1269, 253, 1544, 415), "Back": (1269, 751, 1544, 799)},
    "03-custom-staging": {"Roster controls": (362, 116, 1133, 180), "Map and launch": (1215, 84, 1558, 854)},
    "04-random-map-dialog": {"Map size": (962, 74, 1150, 103), "Map settings": (83, 50, 1514, 763)},
    "05-scenario-map-list": {"List and preview": (235, 101, 1392, 540), "Rules and actions": (235, 550, 1392, 734)},
    "06-loading-screen": {"Description": (37, 87, 782, 530), "Continue": (1254, 808, 1545, 868)},
    "08-options-dialog": {"Camera controls": (642, 94, 1100, 342), "Toggles": (226, 427, 1538, 626)},
}
CURRENT_NOTES = {
    "01-main-menu": "The background movie varies in subject and playback position. Compare the menu and version separately.",
    "02-single-player": "The moving background is independent of the mode buttons.",
    "03-custom-staging": "Profile names can vary. Compare seat controls separately from the name field.",
    "04-random-map-dialog": "The lower left includes a native screenshot toast. The initial dialog size is 320 x 320 while staging stays 384 x 384.",
    "05-scenario-map-list": "Two native screenshot toasts overlap the lower left. Compare the map list, preview and actions.",
    "06-loading-screen": "Southern Europe after canceling both dialogs. The native launch uses 384 x 384.",
    "08-options-dialog": "The native camera zoom grip reflects saved preferences. The Rust client starts with a fresh profile.",
}
NATIVE = ROOT / "qa-output/compare/original-raw"
V16 = ROOT.parent / "reconstruction/native-game/mods/expanded-v16/work/final-qa"
V16_REFERENCES = {
    "01-main-menu": "start-launcher/evidence/b-play/b-mainmenu.png",
    "03-custom-staging": "hq40-regiments/evidence/try5/00-staging.png",
    "06-loading-screen": "hq40-regiments/evidence/try5/01-loaded.png",
}
GAME = ROOT / "target/bevy-ship/release/AxisAlliesBevy.exe"
HISTORICAL = ROOT / "release/Development-31/AxisAlliesBevy.exe"
MAIN = "MainMenuInterface/MainMenu/MainMenuButton"
RANDOM = "RandomMapDialog/"
SCREENS = {
    "01-main-menu": "Main menu",
    "02-single-player": "Single player",
    "03-custom-staging": "Custom game",
    "04-random-map-dialog": "Random map",
    "05-scenario-map-list": "Scenario maps",
    "06-loading-screen": "Loading complete",
    "08-options-dialog": "Options",
}
EXPECT = {
    "01-main-menu": ("MainMenuInterface", "Single Player", "Options"),
    "02-single-player": ("SinglePlayerMenu", "Custom", "World War II"),
    "03-custom-staging": ("StagingMenu", "2 Free For All", "Random Map", "Scenario Map"),
    "04-random-map-dialog": ("RandomMapDialog", "World Rules", "Map Size", "Germany"),
    "05-scenario-map-list": ("StagingFileDialog", "Load", "Battle of Kursk"),
    "06-loading-screen": ("LoadingScreen", "Finished Loading", "Continue"),
    "08-options-dialog": ("OptionsDialog", "Hotkeys", "Camera Scroll Speed", "Defaults"),
}


def dimensions(png):
    with png.open("rb") as f:
        if f.read(8) != b"\x89PNG\r\n\x1a\n":
            raise ValueError(f"Invalid PNG {png}")
        f.seek(16)
        return struct.unpack(">II", f.read(8))


def verify_current(folder):
    """Check the captured game's identity and the seven frames before comparison."""
    require(folder / "game/AA.exe", EXE_SHA)
    log = folder / "game/Logs/log-4-ok.log"
    require(log, CURRENT_LOG_SHA)
    text = log.read_text(encoding="latin-1")
    if (f"APP: Version: {VERSION} English AA Build: 4129.7" not in text
            or "APP: ChangeResolution 1600x900" not in text):
        raise ValueError("Unexpected reference game version or window")
    numbers = [int(n) for n in re.findall(r"Screenshot taken: .*A&A_(\d+)\.png", text)]
    if numbers != [n for n, _ in CURRENT_FRAMES.values()] or SCREENS.keys() != CURRENT_FRAMES.keys():
        raise ValueError("Incomplete or reordered menu capture")
    for key, (_, sha) in CURRENT_FRAMES.items():
        frame = folder / (key + ".png")
        require(frame, sha)
        if dimensions(frame) != CURRENT_SIZE:
            raise ValueError(f"Wrong reference resolution for {key}")
    return dict(edition="Expanded 16.1", version=VERSION, executable=EXE_SHA, log=CURRENT_LOG_SHA)


def shot(index, delay=1.5):
    key = next(k for k in SCREENS if k.startswith(f"{index:02}-"))
    return [{"move_at": [0.01, 0.01]}, {"wait": delay}, {"shot": key + ".png"}, {"dump": key + ".json"}]


def menus(size):
    # Match the existing v16 Germany game through the ordinary menu controls.
    # The historical 1920x1080 capture instead used default Southern Europe.
    choose = []
    if size == (1024, 768):
        choose = [
            {"click": "StagingMenu/RMCButton"}, {"wait": 1},
            {"select": [RANDOM + "SelectPanel/SelectListBox", "Germany"]}, {"wait": 0.5},
            {"select": [RANDOM + "MapSizePanel/MapSizeDropdown/Listbox", "384 x 384"]}, {"wait": 0.5},
            {"click": RANDOM + "SelectButton"}, {"wait": 1},
        ]
    return [
        *shot(1, 3.5),
        {"click": MAIN + "SinglePlayer"}, *shot(2),
        {"click": "SinglePlayerMenu/SinglePlayerMenuButtonCustom"}, {"wait": 2}, *choose, *shot(3),
        {"click": "StagingMenu/RMCButton"}, *shot(4),
        {"key": "Escape"}, {"wait": 0.5},
        {"click": "StagingMenu/MapButton"}, *shot(5),
        {"key": "Escape"}, {"wait": 0.5},
        # The reference uses the generic loading image (nation Random).
        {"click": "StagingMenu/ActionPanel/LaunchButton"},
        {"until_state": "Battle"}, *shot(6, 1.5),
    ]


def options(_size):
    return [{"wait": 3}, {"click": MAIN + "Options"}, *shot(8, 2)]


def capture(work, exe, route, size):
    profile = work / route.__name__ / "profile"
    settings = profile / "settings/AxisAlliesRust/settings.json"
    settings.parent.mkdir(parents=True)
    local = profile / "local"
    local.mkdir(parents=True)
    settings.write_text(json.dumps({
        "lan_name": "Player",
        "uvars": {"AudioMainVolume": "0", "AudioMusicVolume": "0"},
    }), encoding="utf-8")
    script = profile.parent / "input.json"
    script.write_text(json.dumps(route(size) + [{"wait": 0.5}, {"exit": True}], indent=2), encoding="utf-8")
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("AA_")}
    env.update(APPDATA=str(settings.parent.parent), LOCALAPPDATA=str(local),
               USERPROFILE=str(profile), AA_GAME_ROOT=str(ROOT.parent), AA_UI_SEED="15973",
               AA_UI_SCRIPT=str(script), AA_BEVY_VSYNC="1", AA_BEVY_WINDOW="%dx%d" % size,
               RUST_LOG="error,AxisAlliesBevy::ui::script=info")

    info = win32process.STARTUPINFO()
    info.lpDesktop = "OpenAlliesMenus" + uuid.uuid4().hex
    info.dwFlags = win32con.STARTF_USESHOWWINDOW | win32con.STARTF_USESTDHANDLES
    info.wShowWindow = subprocess.SW_HIDE
    security = win32security.SECURITY_ATTRIBUTES()
    security.bInheritHandle = True
    log = profile.parent / "run.log"
    out = win32file.CreateFile(str(log), win32con.GENERIC_WRITE, win32con.FILE_SHARE_READ,
                               security, win32con.CREATE_ALWAYS, 0, None)
    null = win32file.CreateFile("NUL", win32con.GENERIC_READ, win32con.FILE_SHARE_READ,
                                security, win32con.OPEN_EXISTING, 0, None)
    info.hStdInput = null
    info.hStdOutput = info.hStdError = out
    desktop = win32service.CreateDesktop(info.lpDesktop, 0, win32con.GENERIC_ALL, None)
    try:
        process, thread, _, _ = win32process.CreateProcess(
            str(exe), subprocess.list2cmdline([str(exe)]), None, None, True,
            win32con.CREATE_NO_WINDOW | win32con.CREATE_UNICODE_ENVIRONMENT, env, str(work), info)
        thread.Close()
        try:
            if win32event.WaitForSingleObject(process, 180_000) != win32con.WAIT_OBJECT_0:
                win32api.TerminateProcess(process, 1)
                raise TimeoutError(f"Timed out, see {log}")
            if win32process.GetExitCodeProcess(process):
                raise RuntimeError(f"Game exited with an error, see {log}")
            if "WARN" in log.read_text(encoding="utf-8", errors="replace"):
                raise RuntimeError(f"Script did not complete cleanly, see {log}")
        finally:
            process.Close()
    finally:
        desktop.CloseDesktop()
        null.Close()
        out.Close()


def report(work, exe, size, digest):
    manifest = exe.with_name("manifest.json")
    build = "Rust candidate"
    if manifest.is_file():
        metadata = json.loads(manifest.read_text(encoding="utf-8-sig"))
        if metadata.get("files", {}).get(exe.name) == digest:
            build = "Rust " + metadata.get("build", "release")
    frames = []
    menu_version = None
    current = verify_current(CURRENT) if size == CURRENT_SIZE else None
    for key, title in SCREENS.items():
        actual = work / (key + ".png")
        draw = json.loads(actual.with_suffix(".json").read_text(encoding="utf-8"))
        if dimensions(actual) != size or tuple(draw["screen"]) != size:
            raise ValueError(f"Wrong dimensions for {key}")
        panel, *expected = EXPECT[key]
        labels = {c["text"] for c in draw["commands"] if c.get("text") and c["widget"].partition("/")[2].partition("/")[0] == panel}
        if missing := set(expected) - labels:
            raise ValueError(f"{key} missing expected {panel} labels {missing}")
        if key == "01-main-menu":
            menu_version = next((c.get("text") for c in draw["commands"] if c.get("widget") == "Root/MainMenuLabelVersion"), None)
            if exe == HISTORICAL.resolve() or menu_version != f"{VERSION} AA":
                build = "Historical " + build
                print(f"Historical Rust menu version {menu_version!r}, not a current-build comparison.")
        if key in ("03-custom-staging", "06-loading-screen"):
            destination = "Germany" if size == (1024, 768) else "Southern Europe"
            prefix = destination + ("\n384x384" if key.startswith("03") else "")
            if not any(s.startswith(prefix) for s in labels):
                raise ValueError(f"{key} expected {prefix!r} in {panel}")
        reference = None
        provenance = "No matching native capture at this resolution"
        details = {}
        if current:
            reference = CURRENT / actual.name
            provenance = f"Expanded v16.1 private QA, game {VERSION}"
            index, sha = CURRENT_FRAMES[key]
            boxes = {"Entire frame": (0, 0, *size), **REGIONS[key]}
            scores = compare(reference, actual, boxes)
            details = dict(reference_sha256=sha, screenshot_index=index, regions=boxes, metrics=scores)
        elif size == (1024, 768) and key in V16_REFERENCES:
            reference = V16 / V16_REFERENCES[key]
            provenance = "Expanded v16 final QA, game 1.0.5.16"
        elif size == (1920, 1080):
            reference = NATIVE / actual.name
            provenance = "Historical native, version unconfirmed"
        if reference and not reference.is_file():
            reference = None
            provenance = "Reference unavailable on this machine"
        if reference and dimensions(reference) != size:
            raise ValueError(f"{key} does not match the reference size")
        note = CURRENT_NOTES[key] if current else ""
        if current and key == "04-random-map-dialog":
            values = [c["text"] for c in draw["commands"] if c.get("text") and c["widget"].endswith("/MapSizeDropdown/SelectedItem")]
            preview = [s for s in labels if s.startswith("Southern Europe\nSize")]
            details["map_size_matches"] = values == ["320 x 320"] and any("320x320" in s.splitlines()[1] for s in preview)
            if not details["map_size_matches"]:
                note += f" Rust picker or preview differs. Picker values {values!r}."
        if not current and key in ("01-main-menu", "02-single-player", "08-options-dialog"):
            note = "Menu background is a movie. Compare controls separately."
        if key == "06-loading-screen" and any("/Nations/" in (c.get("texture") or "") for c in draw["commands"]):
            note = (note + " Nation-specific artwork. Compare labels and controls only.").strip()
        print(key, provenance)
        frames.append({"id": key, "title": title, "reference": Path(os.path.relpath(reference, ROOT)).as_posix() if reference else None,
                       "reference_source": provenance, "note": note, "actual": actual.relative_to(ROOT).as_posix(),
                       "draw": actual.with_suffix(".json").relative_to(ROOT).as_posix(), **details})
    data = {"executable": exe.name, "build": build, "version_label": menu_version,
            "sha256": digest, "resolution": size, "frames": frames,
            "coverage": {"screens": len(frames), "paired": sum(f["reference"] is not None for f in frames),
                         "verified_v16_1": len(frames) if current else 0}}
    if current:
        data["reference"] = current
        data["comparison"] = ("Each full frame includes the Rust cursor, any name differences, native screenshot toasts "
                              "and moving backgrounds. Region scores are separate diagnostics. A paired screen is not a pass.")
        print(f"Verified {len(frames)}/{len(SCREENS)} current menu references. See frames.json for full-frame and region differences.")
    (work / "frames.json").write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", type=Path, default=GAME, help="Rust AxisAlliesBevy.exe")
    parser.add_argument("--name", help="New output directory under target/fidelity/menus")
    parser.add_argument("--window", default=os.environ.get("AA_BEVY_WINDOW", "1920x1080"), metavar="WIDTHxHEIGHT")
    args = parser.parse_args()
    exe = args.exe.resolve(strict=True)
    if exe.name.lower() != "axisalliesbevy.exe":
        parser.error("This harness runs only AxisAlliesBevy.exe")
    if not re.fullmatch(r"[1-9]\d{2,4}x[1-9]\d{2,4}", args.window):
        parser.error("Use --window 1600x900, 1024x768 or 1920x1080")
    size = tuple(map(int, args.window.split("x")))
    if size == CURRENT_SIZE:
        verify_current(CURRENT)
    TARGET.mkdir(parents=True, exist_ok=True)
    if args.name:
        work = (TARGET / args.name).resolve()
        if work.parent != TARGET.resolve() or work.exists():
            parser.error("Choose an unused folder name under target/fidelity/menus")
        work.mkdir()
    else:
        work = Path(tempfile.mkdtemp(dir=TARGET, prefix="run-"))
    print(work, flush=True)
    with exe.open("rb") as f:
        digest = file_digest(f, "sha256").hexdigest()
    for route in (menus, options):
        capture(work, exe, route, size)
    with exe.open("rb") as f:
        if file_digest(f, "sha256").hexdigest() != digest:
            raise RuntimeError("Executable changed during capture")
    report(work, exe, size, digest)


if __name__ == "__main__":
    main()
