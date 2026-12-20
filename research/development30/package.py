"""Create and verify a Windows update from a clean source commit.

    python -B research/development30/package.py stage --build 43 [--local-eos]
    python -B research/development30/package.py verify --build 43

The default build remains 30 for the archived release instructions.
The ZIP is built exclusively from the public payload below. No directory
walk, previous build, settings or game assets supply public files.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import zipfile


ROOT = Path(__file__).resolve().parents[2]
GAME = "AxisAlliesBevy.exe"
LAUNCHER = "OpenAllies.exe"
DEFAULT_GAME_BINARIES = (
    ROOT / "target/dev30-public/release" / GAME,
    ROOT / "target/dev24-try/release" / GAME,
)
DEFAULT_LAUNCHER_BINARIES = (
    ROOT / "target/dev24-try/release" / LAUNCHER,
    ROOT / "target/dev30-public/release" / LAUNCHER,
)


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def payload_files(build):
    if build >= 43:
        return (LAUNCHER, GAME, "LICENSE", "README.txt", "Start.cmd", "Start-Second-Player.cmd")
    return (GAME, "LICENSE", "README.txt", "Start.cmd", "Start-Second-Player.cmd")


def resolve_binary(explicit, candidates, label):
    if explicit is not None:
        return explicit.resolve()
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    return candidates[0]


def launcher(second):
    lines = ["@echo off", "setlocal", 'cd /d "%~dp0"']
    if BUILD >= 43 and not second:
        lines.extend(['start "" "%~dp0OpenAllies.exe" %*', "if errorlevel 1 pause"])
        return ("\r\n".join(lines) + "\r\n").encode("ascii")
    if BUILD >= 38:
        lines.append('set "AA_EXPANDED_VERSION=16.1"')
    if second:
        if BUILD >= 43:
            lines.append('set "OA_PROFILE_DIR=%~dp0second-player"')
        lines.extend(['set "APPDATA=%~dp0second-player"',
                      'if not exist "%APPDATA%" mkdir "%APPDATA%"',
                      'set "AA_EOS_NEW_DEVICE_ID=1"'])
    lines.extend([
        r'if exist "%~dp0EOSSDK-Win64-Shipping.dll" if not defined AA_EOS_CONFIG_DIR if exist "%~dp0..\Development-28\eos\openallies-ids.txt" set "AA_EOS_CONFIG_DIR=%~dp0..\Development-28\eos"',
        '"%~dp0AxisAlliesBevy.exe"', "if errorlevel 1 pause",
    ])
    return ("\r\n".join(lines) + "\r\n").encode("ascii")


def check_pe_x64_and_remap(path, marker, label):
    require(path.is_file(), f"Missing {label}: {path}")
    data = path.read_bytes()
    require(data[:2] == b"MZ" and marker in data, f"Unexpected {label}: {path}")
    pe = int.from_bytes(data[60:64], "little")
    require(data[pe:pe + 6] == b"PE\x00\x00\x64\x86", f"Expected Windows x64 for {label}")
    lower = data.lower()
    for local_path in (os.environ.get("USERPROFILE"), str(ROOT.parent)):
        if not local_path:
            continue
        for spelling in (local_path, local_path.replace("\\", "/"), local_path.replace("\\", "\\\\")):
            for encoding in ("utf-8", "utf-16-le"):
                require(spelling.lower().encode(encoding) not in lower, f"Rebuild {label} with path remapping")


def check_binary():
    check_pe_x64_and_remap(BINARY, f"OpenAllies - Development {BUILD}".encode("ascii"), GAME)
    if BUILD >= 43:
        check_pe_x64_and_remap(LAUNCHER_BINARY, f"Development {BUILD}".encode("ascii"), LAUNCHER)


def stage(local_eos):
    require(not OUT.exists(), "This build has already been staged")
    require(not git("status", "--porcelain"), "Commit the reviewed sources before staging")
    check_binary()
    commit = git("rev-parse", "HEAD")
    timestamp = datetime.fromtimestamp(int(git("show", "-s", "--format=%ct", commit)), timezone.utc)
    OUT.mkdir(parents=True)
    sources = [BINARY, ROOT / "LICENSE", ROOT / f"research/development{BUILD}/README.txt"]
    if BUILD >= 43:
        sources.insert(0, LAUNCHER_BINARY)
    for source in sources:
        shutil.copyfile(source, OUT / source.name)
    for name in ("Start.cmd", "Start-Second-Player.cmd"):
        (OUT / name).write_bytes(launcher(name == "Start-Second-Player.cmd"))
    manifest = {
        "build": f"Development {BUILD}", "platform": "Windows x64", "standalone": False,
        "source_commit": commit, "files": {name: digest(OUT / name) for name in FILES},
    }
    if BUILD >= 38:
        manifest.update(reference_release="Expanded 16.1", reference_game="1.0.5.16")
    if BUILD >= 43:
        manifest.update(build_number=BUILD, platform="windows-x64", platform_label="Windows x64")
    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    with zipfile.ZipFile(OUT / ZIP, "x", allowZip64=False) as archive:
        for name in (*FILES, "manifest.json"):
            info = zipfile.ZipInfo(name, timestamp.timetuple()[:6])
            info.compress_type = zipfile.ZIP_DEFLATED
            with (OUT / name).open("rb") as src, archive.open(info, "w") as dst:
                shutil.copyfileobj(src, dst)
    (OUT / (ZIP + ".sha256")).write_text(f"{digest(OUT / ZIP)}  {ZIP}\n", encoding="ascii", newline="\n")
    # Optional local runtime only, after sealing the ZIP. Never copy credentials.
    if local_eos:
        previous = ROOT / f"release/Development-{BUILD - 1}"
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
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["stage", "verify"])
    parser.add_argument("--build", type=int, choices=[30, 38, 39, 40, 41, 42, 43], default=30)
    parser.add_argument("--game-bin", type=Path, default=None, help="Path to AxisAlliesBevy.exe")
    parser.add_argument("--launcher-bin", type=Path, default=None, help="Path to OpenAllies.exe (build >= 43)")
    parser.add_argument("--local-eos", action="store_true")
    args = parser.parse_args()
    BUILD = args.build
    FILES = payload_files(BUILD)
    BINARY = resolve_binary(args.game_bin, DEFAULT_GAME_BINARIES, GAME)
    LAUNCHER_BINARY = resolve_binary(args.launcher_bin, DEFAULT_LAUNCHER_BINARIES, LAUNCHER)
    OUT = ROOT / f"release/Development-{BUILD}"
    ZIP = f"AxisAllies-Bevy-Development-{BUILD}-TEST.zip"
    if args.action == "stage":
        stage(args.local_eos)
    elif args.local_eos:
        parser.error("--local-eos applies only to stage")
    verify()
