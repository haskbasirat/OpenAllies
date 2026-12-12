"""Install a local Windows test build under release/Development-29.

Keep the existing asset cache and online settings in place. The game locates
the user's installed resources relative to the executable. This script never
publishes a build or changes an older release.
"""
from pathlib import Path
import hashlib
import json
import shutil
import sys


ROOT = Path(__file__).resolve().parents[2]
DEST = ROOT / "release/Development-29"
GAME = "AxisAlliesBevy.exe"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def launcher(second):
    lines = ["@echo off", "setlocal", 'cd /d "%~dp0"']
    if second:
        lines += ['set "APPDATA=%~dp0second-player"',
                  'if not exist "%APPDATA%" mkdir "%APPDATA%"',
                  "set AA_EOS_NEW_DEVICE_ID=1"]
    lines += [
        r'if not defined AA_EOS_CONFIG_DIR if exist "%~dp0..\Development-28\eos\openallies-ids.txt" set "AA_EOS_CONFIG_DIR=%~dp0..\Development-28\eos"',
        '"%~dp0AxisAlliesBevy.exe"', "if errorlevel 1 pause",
    ]
    return ("\r\n".join(lines) + "\r\n").encode("ascii")


def stage():
    exe = ROOT / "target/bevy-ship/release" / GAME
    old = ROOT / "release/Development-28"
    files = [exe, Path(__file__).with_name("README.txt"), old / "EOSSDK-Win64-Shipping.dll",
             old / "EPIC-ONLINE-SERVICES-NOTICE.txt"]
    for path in [*files, ROOT / "assets-cache/animation/RUSInfantry.rig.json",
                 ROOT / "assets-cache/model-materials.json", ROOT.parent / "Data.rwd"]:
        if not path.is_file():
            raise SystemExit(f"Missing local input {path}")
    if DEST.exists():
        raise SystemExit(f"Already installed at {DEST}")
    DEST.mkdir()
    for path in files:
        shutil.copyfile(path, DEST / path.name)
    for name in ("Start.cmd", "Start-Second-Player.cmd"):
        (DEST / name).write_bytes(launcher(name != "Start.cmd"))
    manifest = {"build": "Development 29", "standalone": False,
                "files": {p.name: digest(p) for p in sorted(DEST.iterdir())}}
    (DEST / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


def verify():
    manifest = json.loads((DEST / "manifest.json").read_text(encoding="utf-8"))
    for name, sha in manifest["files"].items():
        if digest(DEST / name) != sha:
            raise SystemExit(f"Changed after installation: {name}")
    print(DEST / GAME, manifest["files"][GAME])


if __name__ == "__main__":
    if sys.argv[1:] == ["stage"]:
        stage()
    elif sys.argv[1:] != ["verify"]:
        raise SystemExit("Expected stage or verify")
    verify()
