"""Create and verify a Windows update from a clean source commit.

    python -B research/development30/package.py stage [--local-eos]
    python -B research/development30/package.py verify

The ZIP is built exclusively from the public payload below. No directory
walk, previous build, settings or game assets supply public files.
"""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile


ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "release/Development-30"
GAME = "AxisAlliesBevy.exe"
BINARY = ROOT / "target/dev30-public/release" / GAME
ZIP = "AxisAllies-Bevy-Development-30-TEST.zip"
FILES = (GAME, "LICENSE", "README.txt", "Start.cmd", "Start-Second-Player.cmd")


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def launcher(second):
    lines = ["@echo off", "setlocal", 'cd /d "%~dp0"']
    if second:
        lines.extend(['set "APPDATA=%~dp0second-player"',
                      'if not exist "%APPDATA%" mkdir "%APPDATA%"',
                      'set "AA_EOS_NEW_DEVICE_ID=1"'])
    lines.extend([
        r'if exist "%~dp0EOSSDK-Win64-Shipping.dll" if not defined AA_EOS_CONFIG_DIR if exist "%~dp0..\Development-28\eos\openallies-ids.txt" set "AA_EOS_CONFIG_DIR=%~dp0..\Development-28\eos"',
        '"%~dp0AxisAlliesBevy.exe"', "if errorlevel 1 pause",
    ])
    return ("\r\n".join(lines) + "\r\n").encode("ascii")


def check_binary():
    data = BINARY.read_bytes()
    require(data[:2] == b"MZ" and b"OpenAllies - Development 30" in data, "Unexpected executable")
    pe = int.from_bytes(data[60:64], "little")
    require(data[pe:pe+6] == b"PE\x00\x00\x64\x86", "Expected Windows x64")
    lower = data.lower()
    for path in (os.environ.get("USERPROFILE"), str(ROOT.parent)):
        if not path:
            continue
        for spelling in (path, path.replace("\\", "/"), path.replace("\\", "\\\\")):
            for encoding in ("utf-8", "utf-16-le"):
                require(spelling.lower().encode(encoding) not in lower, "Rebuild with path remapping")


def stage(local_eos):
    require(not OUT.exists(), "This build has already been staged")
    require(not git("status", "--porcelain"), "Commit the reviewed sources before staging")
    check_binary()
    commit = git("rev-parse", "HEAD")
    timestamp = datetime.fromtimestamp(int(git("show", "-s", "--format=%ct", commit)), timezone.utc)
    OUT.mkdir(parents=True)
    for source in (BINARY, ROOT / "LICENSE", Path(__file__).with_name("README.txt")):
        shutil.copyfile(source, OUT / source.name)
    for name in ("Start.cmd", "Start-Second-Player.cmd"):
        (OUT / name).write_bytes(launcher(name == "Start-Second-Player.cmd"))
    manifest = {
        "build": "Development 30", "platform": "Windows x64", "standalone": False,
        "source_commit": commit, "files": {name: digest(OUT / name) for name in FILES},
    }
    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    with zipfile.ZipFile(OUT / ZIP, "x") as archive:
        for name in (*FILES, "manifest.json"):
            info = zipfile.ZipInfo(name, timestamp.timetuple()[:6])
            info.compress_type = zipfile.ZIP_DEFLATED
            with (OUT / name).open("rb") as src, archive.open(info, "w") as dst:
                shutil.copyfileobj(src, dst)
    (OUT / (ZIP + ".sha256")).write_text(f"{digest(OUT / ZIP)}  {ZIP}\n", encoding="ascii", newline="\n")
    # Optional local runtime only, after sealing the ZIP. Never copy credentials.
    if local_eos:
        previous = ROOT / "release/Development-29"
        for name in ("EOSSDK-Win64-Shipping.dll", "EPIC-ONLINE-SERVICES-NOTICE.txt"):
            shutil.copyfile(previous / name, OUT / name)


def verify():
    manifest = json.loads((OUT / "manifest.json").read_text(encoding="utf-8"))
    expected = set(FILES) | {"manifest.json"}
    require(set(manifest["files"]) == set(FILES), "Unexpected file list")
    with zipfile.ZipFile(OUT / ZIP) as archive:
        require(sorted(archive.namelist()) == sorted(expected), "Unexpected ZIP entries")
        for name in expected:
            checksum = digest(OUT / name)
            if name != "manifest.json":
                require(checksum == manifest["files"][name], f"Changed file {name}")
            with archive.open(name) as stream:
                require(hashlib.file_digest(stream, "sha256").hexdigest() == checksum, f"Bad ZIP entry {name}")
    checksum = digest(OUT / ZIP)
    require((OUT / (ZIP + ".sha256")).read_text(encoding="ascii").strip() == f"{checksum}  {ZIP}", "ZIP checksum mismatch")
    print(f"{manifest['source_commit']}  {checksum}  {ZIP}")


if __name__ == "__main__":
    if sys.argv[1:] in (["stage"], ["stage", "--local-eos"]):
        stage("--local-eos" in sys.argv)
    elif sys.argv[1:] != ["verify"]:
        raise SystemExit("Expected stage [--local-eos] or verify")
    verify()
