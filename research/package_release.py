#!/usr/bin/env python3
"""Create and verify a deterministic cross-platform OpenAllies release archive.

    python -B research/package_release.py --build 43 --platform windows-x64
    python -B research/package_release.py --build 43 --platform linux-x64 \
        --game-bin path/to/AxisAlliesBevy --launcher-bin path/to/OpenAllies

Produces a deterministic ZIP archive with Unix permissions preserved in
`external_attr` (`0o100755 << 16` for binaries and Unix scripts, `0o100644 << 16`
for docs and manifests), compatible with `aa-updater`'s pure-Rust ZIP extractor
across Windows, macOS, and Linux, plus `manifest.json` and `<zip>.sha256`.

Strictly local: never uploads or publishes anything.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import struct
import subprocess
import sys
import zipfile


ROOT = Path(__file__).resolve().parent.parent
REFERENCE_RELEASE = "Expanded 16.1"
REFERENCE_GAME = "1.0.5.16"
ZIP_HOST_UNIX = 3
MODE_REG_EXEC = (stat.S_IFREG | 0o755) << 16
MODE_REG_FILE = (stat.S_IFREG | 0o644) << 16
EOS_NOTICE = "EPIC-ONLINE-SERVICES-NOTICE.txt"


@dataclass(frozen=True)
class PlatformSpec:
    id: str
    label: str
    os_family: str  # "windows" | "macos" | "linux"
    exe_ext: str
    eos_lib: str
    scripts: tuple[str, str]  # (primary launcher script, second-player script)

    @property
    def launcher_name(self) -> str:
        return f"OpenAllies{self.exe_ext}"

    @property
    def game_name(self) -> str:
        return f"AxisAlliesBevy{self.exe_ext}"

    @property
    def payload_files(self) -> tuple[str, ...]:
        return (
            self.launcher_name,
            self.game_name,
            "LICENSE",
            "README.txt",
            self.scripts[0],
            self.scripts[1],
        )

    def is_executable(self, filename: str) -> bool:
        if filename in (self.launcher_name, self.game_name):
            return True
        return self.os_family != "windows" and filename in self.scripts


PLATFORMS: dict[str, PlatformSpec] = {
    "windows-x64": PlatformSpec(
        id="windows-x64",
        label="Windows x64",
        os_family="windows",
        exe_ext=".exe",
        eos_lib="EOSSDK-Win64-Shipping.dll",
        scripts=("Start.cmd", "Start-Second-Player.cmd"),
    ),
    "windows-arm64": PlatformSpec(
        id="windows-arm64",
        label="Windows ARM64",
        os_family="windows",
        exe_ext=".exe",
        eos_lib="EOSSDK-Win64-Shippingarm64.dll",
        scripts=("Start.cmd", "Start-Second-Player.cmd"),
    ),
    "macos-arm64": PlatformSpec(
        id="macos-arm64",
        label="macOS ARM64",
        os_family="macos",
        exe_ext="",
        eos_lib="libEOSSDK-Mac-Shipping.dylib",
        scripts=("Start.command", "Start-Second-Player.command"),
    ),
    "macos-x64": PlatformSpec(
        id="macos-x64",
        label="macOS x64",
        os_family="macos",
        exe_ext="",
        eos_lib="libEOSSDK-Mac-Shipping.dylib",
        scripts=("Start.command", "Start-Second-Player.command"),
    ),
    "linux-x64": PlatformSpec(
        id="linux-x64",
        label="Linux x64",
        os_family="linux",
        exe_ext="",
        eos_lib="libEOSSDK-Linux-Shipping.so",
        scripts=("start.sh", "start-second-player.sh"),
    ),
    "linux-arm64": PlatformSpec(
        id="linux-arm64",
        label="Linux ARM64",
        os_family="linux",
        exe_ext="",
        eos_lib="libEOSSDK-LinuxArm64-Shipping.so",
        scripts=("start.sh", "start-second-player.sh"),
    ),
}


def require(ok: bool, message: str) -> None:
    if not ok:
        raise SystemExit(f"package_release: {message}")


def git(*args: str) -> str:
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def digest_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def digest_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def render_windows_launcher(second_player: bool) -> bytes:
    lines = [
        "@echo off",
        "setlocal",
        'cd /d "%~dp0"',
    ]
    if second_player:
        lines.extend([
            'set "AA_EXPANDED_VERSION=16.1"',
            'set "OA_PROFILE_DIR=%~dp0second-player"',
            'set "APPDATA=%~dp0second-player"',
            'if not exist "%APPDATA%" mkdir "%APPDATA%"',
            'set "AA_EOS_NEW_DEVICE_ID=1"',
            '"%~dp0AxisAlliesBevy.exe" %*',
        ])
    else:
        lines.append('start "" "%~dp0OpenAllies.exe" %*')
    lines.append("if errorlevel 1 pause")
    return ("\r\n".join(lines) + "\r\n").encode("ascii")


def render_unix_launcher(second_player: bool, macos_command: bool) -> bytes:
    lines = [
        "#!/usr/bin/env bash",
        "set -euo pipefail",
        'DIR="$(cd "$(dirname "$0")" && pwd)"',
        'cd "$DIR"',
    ]
    program = "AxisAlliesBevy" if second_player else "OpenAllies"
    if second_player:
        lines.extend([
            'export AA_EXPANDED_VERSION="16.1"',
            'export OA_PROFILE_DIR="$DIR/second-player"',
            'export APPDATA="$DIR/second-player"',
            'mkdir -p "$OA_PROFILE_DIR"',
            'export AA_EOS_NEW_DEVICE_ID="1"',
        ])
    if macos_command:
        lines.extend([
            f'"$DIR/{program}" "$@" || {{',
            '  rc=$?',
            '  echo "OpenAllies exited with code $rc. Press Enter to close."',
            '  read -r _',
            '  exit "$rc"',
            "}",
        ])
    else:
        lines.append(f'exec "$DIR/{program}" "$@"')
    return ("\n".join(lines) + "\n").encode("ascii")


def render_scripts(spec: PlatformSpec) -> dict[str, bytes]:
    primary, second = spec.scripts
    if spec.os_family == "windows":
        return {
            primary: render_windows_launcher(False),
            second: render_windows_launcher(True),
        }
    is_mac = spec.os_family == "macos"
    return {
        primary: render_unix_launcher(False, is_mac),
        second: render_unix_launcher(True, is_mac),
    }


def render_fallback_readme(build: int, spec: PlatformSpec, *, online_install: bool = False) -> bytes:
    primary_script, second_script = spec.scripts
    prerequisites = []
    if spec.os_family == "linux":
        prerequisites = [
            "Install curl and a Vulkan driver for your GPU. On Ubuntu, X11 also",
            "needs libxkbcommon0, libxkbcommon-x11-0 and libxcb-xkb1.",
            "",
        ]
    if online_install and spec.os_family == "windows":
        prerequisites = ["Install the Microsoft Visual C++ runtime for your CPU.", ""]
    online = [
        "Internet lobbies and Epic Friends need the Epic Online Services runtime",
        f"and product settings. Place {spec.eos_lib} beside the programs.",
        "Use eos/ for the settings or set AA_EOS_CONFIG_DIR to their folder.",
        "LAN and direct connections work without Epic Online Services.",
        "The ZIP excludes the runtime, credentials and original game assets.",
    ]
    if online_install:
        online = [
            "This full installation includes the Epic Online Services runtime and",
            "player configuration. Keep the eos folder beside both programs.",
            "Read EPIC-ONLINE-SERVICES-NOTICE.txt and EOSSDK-ThirdPartySoftwareNotice.txt.",
            "Open Epic Friends in the launcher to sign in. Internet lobbies use a",
            "separate device login. LAN and direct connections work without Epic.",
            "Your original game assets are still required.",
        ]
    lines = [
        f"OPENALLIES   /   DEVELOPMENT {build}   /   {spec.label.upper()}",
        "",
        f"Extract the full ZIP into a writable folder. Open {spec.launcher_name}",
        f"or run {primary_script} to start the launcher.",
        "When prompted, select your Axis & Allies (2004) folder containing Data.rwd.",
        "The launcher will prepare the game and check for updates.",
        "",
        *prerequisites,
        f"To skip the launcher, run {spec.game_name} after setup.",
        "",
        f"Use the same development build for every player in a multiplayer game.",
        f"{second_script} opens a separate profile on this computer.",
        *online,
        "",
        "See manifest.json for the source revision and file checksums.",
    ]
    sep = "\r\n" if spec.os_family == "windows" else "\n"
    return (sep.join(lines) + sep).encode("utf-8")


def check_binary_format(data: bytes, spec: PlatformSpec, label: str) -> None:
    if spec.id == "windows-x64":
        require(len(data) >= 64 and data[:2] == b"MZ", f"{label}: missing MZ header")
        pe = struct.unpack_from("<I", data, 60)[0]
        require(data[pe:pe + 6] == b"PE\x00\x00\x64\x86", f"{label}: expected Windows x64 PE")
    elif spec.id == "windows-arm64":
        require(len(data) >= 64 and data[:2] == b"MZ", f"{label}: missing MZ header")
        pe = struct.unpack_from("<I", data, 60)[0]
        require(data[pe:pe + 6] == b"PE\x00\x00\x64\xaa", f"{label}: expected Windows ARM64 PE")
    elif spec.id in ("linux-x64", "linux-arm64"):
        require(len(data) >= 20 and data[:4] == b"\x7fELF", f"{label}: missing ELF header")
        require(data[4] == 2 and data[5] == 1, f"{label}: expected 64-bit little-endian ELF")
        machine = struct.unpack_from("<H", data, 18)[0]
        expected = 0x3E if spec.id == "linux-x64" else 0xB7
        require(machine == expected, f"{label}: unexpected ELF machine {machine:#x} (expected {expected:#x})")
    elif spec.id in ("macos-arm64", "macos-x64"):
        require(len(data) >= 8, f"{label}: truncated Mach-O binary")
        magic = data[:4]
        expected = 0x0100000C if spec.id == "macos-arm64" else 0x01000007
        # A universal Mach-O must actually contain the advertised architecture.
        fat_layouts = {
            b"\xca\xfe\xba\xbe": (">", "IIIII"), b"\xbe\xba\xfe\xca": ("<", "IIIII"),
            b"\xca\xfe\xba\xbf": (">", "IIQQII"), b"\xbf\xba\xfe\xca": ("<", "IIQQII"),
        }
        if magic in fat_layouts:
            endian, layout = fat_layouts[magic]
            count = struct.unpack_from(endian + "I", data, 4)[0]
            entry = struct.Struct(endian + layout)
            require(0 < count <= 64 and 8 + count * entry.size <= len(data), f"{label}: invalid Mach-O architecture list")
            for i in range(count):
                cpu, _, offset, size, *_ = entry.unpack_from(data, 8 + i * entry.size)
                if cpu == expected:
                    require(size >= 8 and offset + size <= len(data), f"{label}: truncated Mach-O slice")
                    require(data[offset:offset + 8] == struct.pack("<II", 0xFEEDFACF, expected), f"{label}: wrong Mach-O slice")
                    return
            raise SystemExit(f"package_release: {label} has no {spec.id} slice")
        require(magic == b"\xcf\xfa\xed\xfe", f"{label}: expected 64-bit little-endian Mach-O")
        cputype = struct.unpack_from("<I", data, 4)[0]
        require(cputype == expected, f"{label}: unexpected Mach-O cputype {cputype:#x} (expected {expected:#x})")


def check_no_local_paths(data: bytes, label: str) -> None:
    lower = data.lower()
    candidates = [
        os.environ.get("USERPROFILE"),
        os.environ.get("HOME"),
        str(ROOT.parent),
    ]
    for raw in candidates:
        if not raw or len(raw) < 4:
            continue
        for spelling in {raw, raw.replace("\\", "/"), raw.replace("\\", "\\\\")}:
            for encoding in ("utf-8", "utf-16-le"):
                needle = spelling.lower().encode(encoding)
                require(needle not in lower, f"{label}: rebuild with --remap-path-prefix (leaked local path)")


def verify_binaries(
    game_bin: Path,
    launcher_bin: Path,
    spec: PlatformSpec,
    build: int,
    skip_binary_check: bool,
) -> None:
    require(game_bin.is_file(), f"Missing game binary: {game_bin}")
    require(launcher_bin.is_file(), f"Missing launcher binary: {launcher_bin}")
    if skip_binary_check:
        return
    verify_binary_data(game_bin.read_bytes(), launcher_bin.read_bytes(), spec, build)


def verify_binary_data(game_data: bytes, launcher_data: bytes, spec: PlatformSpec, build: int) -> None:
    check_binary_format(game_data, spec, spec.game_name)
    require(
        f"OpenAllies - Development {build}".encode("ascii") in game_data,
        f"{spec.game_name}: missing expected build title 'OpenAllies - Development {build}'",
    )
    # These names are used for dynamic lookup and survive symbol stripping.
    # Check the binaries themselves, including when supplied outside CI.
    require(b"EOS_Lobby_CreateLobby\0" in game_data,
            f"{spec.game_name}: missing Internet lobbies, rebuild with --features eos")
    check_no_local_paths(game_data, spec.game_name)

    check_binary_format(launcher_data, spec, spec.launcher_name)
    require(
        f"Development {build}".encode("ascii") in launcher_data,
        f"{spec.launcher_name}: missing expected build marker 'Development {build}'",
    )
    require(b"EOS_Friends_QueryFriends\0" in launcher_data,
            f"{spec.launcher_name}: missing Epic Friends, rebuild with --features eos")
    check_no_local_paths(launcher_data, spec.launcher_name)


def first_file(candidates: tuple[Path, ...]) -> Path:
    for path in candidates:
        if path.is_file():
            return path
    return candidates[0]


def default_out_dir(build: int, spec: PlatformSpec) -> Path:
    if spec.id == "windows-x64":
        return ROOT / f"release/Development-{build}"
    return ROOT / f"release/Development-{build}-{spec.id}"


def zip_timestamp(commit: str) -> tuple[int, int, int, int, int, int]:
    ts = int(git("show", "-s", "--format=%ct", commit))
    dt = datetime.fromtimestamp(ts, timezone.utc)
    if dt.year < 1980:
        return (1980, 1, 1, 0, 0, 0)
    return dt.timetuple()[:6]


def write_deterministic_zip(
    zip_path: Path,
    out_dir: Path,
    entry_names: tuple[str, ...],
    spec: PlatformSpec,
    date_time: tuple[int, int, int, int, int, int],
) -> None:
    with zipfile.ZipFile(zip_path, "x", allowZip64=False) as archive:
        for name in sorted(entry_names):
            data = (out_dir / name).read_bytes()
            info = zipfile.ZipInfo(name, date_time)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = ZIP_HOST_UNIX
            info.external_attr = MODE_REG_EXEC if spec.is_executable(name) else MODE_REG_FILE
            archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)


def local_eos_files(eos_dir: Path, spec: PlatformSpec) -> tuple[Path, Path]:
    """Find the runtime in the extracted archive, SDK, Bin, or a CPU subfolder."""
    require(eos_dir.is_dir(), f"EOS directory not found: {eos_dir}")
    arch = spec.id.rsplit("-", 1)[1]
    roots = (eos_dir / "Bin", eos_dir / "SDK/Bin", eos_dir)
    dirs = [path for root in roots for path in (root / arch, root)]
    names = [spec.eos_lib]
    if arch == "arm64" and spec.os_family != "macos":
        # Older local copies sometimes used a generic filename. Only accept
        # them after the same architecture check as the vendor-named binary.
        names.append(PLATFORMS[f"{spec.os_family}-x64"].eos_lib)
    lib = first_file(tuple(path / name for name in names for path in dirs))
    require(lib.is_file(), f"Missing platform EOS library: {lib}")
    check_binary_format(lib.read_bytes(), spec, spec.eos_lib)
    notice = first_file((
        lib.parent / EOS_NOTICE,
        eos_dir / EOS_NOTICE,
        ROOT / "crates/aa-eos/END-USER-NOTICE.txt",
    ))
    require(notice.is_file(), "Missing local Epic Online Services notice")
    return lib, notice


def stage(
    build: int,
    spec: PlatformSpec,
    game_bin: Path,
    launcher_bin: Path,
    out_dir: Path,
    zip_name: str,
    readme_override: Path | None,
    eos_dir: Path | None,
    allow_dirty: bool,
    skip_binary_check: bool,
    overwrite: bool,
) -> None:
    if not allow_dirty:
        require(not git("status", "--porcelain"), "Commit reviewed sources before staging (or pass --allow-dirty)")
    verify_binaries(game_bin, launcher_bin, spec, build, skip_binary_check)
    local_eos = local_eos_files(eos_dir, spec) if eos_dir is not None else None

    commit = git("rev-parse", "HEAD")
    date_time = zip_timestamp(commit)
    if out_dir.exists():
        require(overwrite, f"Output directory already exists: {out_dir} (pass --overwrite to replace)")
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    shutil.copyfile(launcher_bin, out_dir / spec.launcher_name)
    shutil.copyfile(game_bin, out_dir / spec.game_name)
    shutil.copyfile(ROOT / "LICENSE", out_dir / "LICENSE")

    # Prior per-build instructions target the Windows x64 package only.
    readme_src = readme_override or (ROOT / f"research/development{build}/README.txt")
    if readme_override is not None:
        require(readme_src.is_file(), f"Missing README override: {readme_src}")
    if readme_override is not None or (spec.id == "windows-x64" and readme_src.is_file()):
        shutil.copyfile(readme_src, out_dir / "README.txt")
    else:
        (out_dir / "README.txt").write_bytes(render_fallback_readme(build, spec))

    for script_name, script_bytes in render_scripts(spec).items():
        script_path = out_dir / script_name
        script_path.write_bytes(script_bytes)
        if spec.os_family != "windows":
            os.chmod(script_path, 0o755)
    if spec.os_family != "windows":
        os.chmod(out_dir / spec.launcher_name, 0o755)
        os.chmod(out_dir / spec.game_name, 0o755)

    files_map = {name: digest_file(out_dir / name) for name in sorted(spec.payload_files)}
    manifest = {
        "build": f"Development {build}",
        "build_number": build,
        "platform": spec.id,
        "platform_label": spec.label,
        "standalone": False,
        "source_commit": commit,
        "reference_release": REFERENCE_RELEASE,
        "reference_game": REFERENCE_GAME,
        "files": files_map,
    }
    (out_dir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")

    zip_path = out_dir / zip_name
    write_deterministic_zip(zip_path, out_dir, (*spec.payload_files, "manifest.json"), spec, date_time)
    zip_sha = digest_file(zip_path)
    (out_dir / f"{zip_name}.sha256").write_text(f"{zip_sha}  {zip_name}\n", encoding="ascii", newline="\n")

    # Optional local EOS library copied ONLY after sealing the public ZIP. Never bundled into the ZIP.
    if local_eos is not None:
        lib, notice = local_eos
        shutil.copyfile(lib, out_dir / spec.eos_lib)
        shutil.copyfile(notice, out_dir / EOS_NOTICE)


def verify(out_dir: Path, zip_name: str, spec: PlatformSpec, *, build: int | None = None) -> tuple[str, str]:
    manifest_path = out_dir / "manifest.json"
    require(manifest_path.is_file(), f"Missing manifest.json in {out_dir}")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if build is not None:
        require(manifest.get("build_number") == build and manifest.get("build") == f"Development {build}",
                f"Expected Development {build} in {manifest_path}")
    require(manifest.get("platform") == spec.id, f"Manifest platform mismatch: {manifest.get('platform')!r}")
    expected_payload = set(spec.payload_files)
    require(set(manifest["files"]) == expected_payload, f"Unexpected manifest file list: {sorted(manifest['files'])}")

    expected_zip_entries = expected_payload | {"manifest.json"}
    zip_path = out_dir / zip_name
    require(zip_path.is_file(), f"Missing archive: {zip_path}")
    with zipfile.ZipFile(zip_path, "r") as archive:
        names = archive.namelist()
        require(sorted(names) == sorted(expected_zip_entries), f"Unexpected ZIP entries: {sorted(names)}")
        for info in archive.infolist():
            mode = (info.external_attr >> 16) & 0o777
            ftype = stat.S_IFMT(info.external_attr >> 16)
            require(ftype == stat.S_IFREG, f"ZIP entry {info.filename} missing S_IFREG mode")
            expected_mode = 0o755 if spec.is_executable(info.filename) else 0o644
            require(
                mode == expected_mode,
                f"ZIP entry {info.filename} mode {oct(mode)} != expected {oct(expected_mode)}",
            )
            disk_sha = digest_file(out_dir / info.filename)
            if info.filename != "manifest.json":
                require(disk_sha == manifest["files"][info.filename], f"Changed file {info.filename}")
            with archive.open(info.filename, "r") as stream:
                zip_sha = hashlib.sha256(stream.read()).hexdigest()
                require(zip_sha == disk_sha, f"Corrupt ZIP entry {info.filename}")

    archive_sha = digest_file(zip_path)
    sha_file = out_dir / f"{zip_name}.sha256"
    require(sha_file.is_file(), f"Missing checksum file: {sha_file}")
    require(
        sha_file.read_text(encoding="ascii").strip() == f"{archive_sha}  {zip_name}",
        "ZIP checksum mismatch",
    )
    return str(manifest["source_commit"]), archive_sha


def build_arg_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(description="Package and verify a cross-platform OpenAllies release ZIP.")
    ap.add_argument("--build", type=int, required=True, help="Development build number (e.g. 43)")
    ap.add_argument("--platform", choices=sorted(PLATFORMS), required=True, help="Target platform identifier")
    ap.add_argument("--game-bin", type=Path, default=None, help="Path to AxisAlliesBevy[.exe]")
    ap.add_argument("--launcher-bin", type=Path, default=None, help="Path to OpenAllies[.exe]")
    ap.add_argument("--readme", type=Path, default=None, help="Override README.txt path")
    ap.add_argument("--eos-dir", type=Path, default=None, help="Extracted EOS archive, SDK or Bin folder. Stages only the runtime and notice outside the ZIP")
    ap.add_argument("--out-dir", type=Path, default=None, help="Output staging directory")
    ap.add_argument("--zip-name", default=None, help="Override archive filename")
    ap.add_argument("--verify-only", action="store_true", help="Only verify an already-staged output directory")
    ap.add_argument("--allow-dirty", action="store_true", help="Allow staging with uncommitted git changes")
    ap.add_argument("--skip-binary-check", action="store_true", help="Skip binary header and build-marker checks (smoke tests only)")
    ap.add_argument("--overwrite", action="store_true", help="Replace existing output directory")
    return ap


def main(argv: list[str] | None = None) -> int:
    args = build_arg_parser().parse_args(argv)
    spec = PLATFORMS[args.platform]
    out_dir = args.out_dir.resolve() if args.out_dir else default_out_dir(args.build, spec)
    zip_name = args.zip_name or f"OpenAllies-Development-{args.build}-{spec.id}.zip"

    if not args.verify_only:
        game_bin = args.game_bin.resolve() if args.game_bin else first_file((
            ROOT / "crates/aa-bevy/target/release" / spec.game_name,
            ROOT / "target/dev24-try/release" / spec.game_name,
            ROOT / "target/dev30-public/release" / spec.game_name,
        ))
        launcher_bin = args.launcher_bin.resolve() if args.launcher_bin else first_file((
            ROOT / "target/release" / spec.launcher_name,
            ROOT / "target/dev24-try/release" / spec.launcher_name,
            ROOT / "target/dev30-public/release" / spec.launcher_name,
        ))
        stage(
            build=args.build,
            spec=spec,
            game_bin=game_bin,
            launcher_bin=launcher_bin,
            out_dir=out_dir,
            zip_name=zip_name,
            readme_override=args.readme.resolve() if args.readme else None,
            eos_dir=args.eos_dir.resolve() if args.eos_dir else None,
            allow_dirty=args.allow_dirty,
            skip_binary_check=args.skip_binary_check,
            overwrite=args.overwrite,
        )

    commit, archive_sha = verify(out_dir, zip_name, spec, build=args.build)
    print(f"{commit}  {archive_sha}  {zip_name}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
