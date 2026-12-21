"""Select Microsoft-signed desktop runtimes for an approved Windows full install.

Run on Windows with the corresponding Visual Studio C++ redistributables.
The CLI stages only the required files in a new directory. It neither installs
the runtime nor modifies a launcher, game, or update ZIP.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess

if __package__:
    from .package_release import PLATFORMS, PlatformSpec
else:
    from package_release import PLATFORMS, PlatformSpec


MACHINES = {"windows-x64": 0x8664, "windows-arm64": 0xAA64}
# Both Windows DLLs in EOS SDK 1.19.2.1 CL58105819 have a 14.44 PE linker.
EOS_MINIMUM = (14, 44)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise SystemExit("windows_crt: " + message)


def names_for(spec: PlatformSpec) -> tuple[str, ...]:
    require(spec.id in MACHINES, "Expected a Windows platform.")
    names = ("msvcp140.dll", "vcruntime140.dll")
    return names + ("vcruntime140_1.dll",) if spec.id == "windows-x64" else names


def linker_version(spec: PlatformSpec, data: bytes, *, dll: bool) -> tuple[int, int]:
    """Read the PE32+ header without loading or executing the image."""
    require(data.startswith(b"MZ") and len(data) >= 64, "Invalid Windows image.")
    offset = struct.unpack_from("<I", data, 60)[0]
    require(64 <= offset <= len(data) - 28 and data[offset:offset + 4] == b"PE\0\0",
            "Invalid PE header.")
    machine, flags, magic, major, minor = struct.unpack_from("<H16xHHBB", data, offset + 4)
    require(machine == MACHINES[spec.id] and magic == 0x20B, "Wrong Windows architecture.")
    require(bool(flags & 0x2000) == dll and major == 14, "Expected an MSVC v14 image of the correct type.")
    return major, minor


# Fixed script with input paths supplied as JSON data, never as shell commands.
# No file is executed. Match the signed file's digest against the bytes being
# packaged, and reject renamed Microsoft DLLs as well as unsigned replacements.
_CHECK_FILES = r"""
$ErrorActionPreference = 'Stop'
$env:PSModulePath = "$PSHOME\Modules"
$paths = ConvertFrom-Json -InputObject ([Console]::In.ReadToEnd())
foreach ($path in $paths) {
    $sig = Get-AuthenticodeSignature -LiteralPath $path
    if ($sig.Status -ne 'Valid' -or
        $sig.SignerCertificate.Subject -notmatch '(^|,\s*)O=Microsoft Corporation(,|$)') {
        throw 'Untrusted publisher'
    }
    $info = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($path)
    if ($info.IsDebug -or $info.IsPreRelease -or
        $info.OriginalFilename -ne [System.IO.Path]::GetFileName($path)) {
        throw 'Unexpected original filename'
    }
    $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
    Write-Output "$hash $($info.FileMajorPart) $($info.FileMinorPart) $($info.FileBuildPart) $($info.FilePrivatePart)"
}
"""


def microsoft_versions(paths: list[Path], files: dict[str, bytes]) -> set[tuple[int, ...]]:
    require(os.name == "nt", "Use Windows to verify Microsoft signatures on the CRT files.")
    shell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    result = subprocess.run(
        [str(shell), "-NoProfile", "-NonInteractive", "-Command", _CHECK_FILES],
        input=json.dumps([str(p.absolute()) for p in paths]), capture_output=True,
        encoding="ascii", errors="replace", timeout=90,
    )
    lines = result.stdout.splitlines()
    require(result.returncode == 0 and len(lines) == len(files),
            "Expected unmodified, Microsoft-signed Visual C++ redistributable DLLs.")
    versions = set()
    for line, data in zip(lines, files.values()):
        fields = line.split()
        require(len(fields) == 5 and fields[0].lower() == hashlib.sha256(data).hexdigest()
                and all(x.isdigit() for x in fields[1:]), "CRT verification failed.")
        versions.add(tuple(map(int, fields[1:])))
    return versions


def files_for(spec: PlatformSpec, crt_root: Path, game: bytes, launcher: bytes) -> dict[str, bytes]:
    """Read an explicit, flat Microsoft.VC*.CRT folder or a staged copy."""
    names = names_for(spec)
    minimum = max(EOS_MINIMUM, linker_version(spec, game, dll=False),
                  linker_version(spec, launcher, dll=False))
    require(crt_root and crt_root.is_dir() and not crt_root.is_symlink(), "Missing desktop CRT directory.")
    files = {}
    paths = [crt_root / name for name in names]
    for path in paths:
        require(not path.is_symlink() and path.is_file() and 0 < path.stat().st_size <= 8 << 20,
                f"Missing, linked, empty, or oversized {path.name}.")
        data = path.read_bytes()
        linker_version(spec, data, dll=True)
        files[path.name] = data
    versions = microsoft_versions(paths, files)
    require(len(versions) == 1, "Use a matching set of Visual C++ runtime DLLs.")
    version = next(iter(versions))
    require(version[0] == 14 and version[:2] >= minimum,
            f"Need Visual C++ runtime {minimum[0]}.{minimum[1]} or newer from the v14 family.")
    return files


def redist_dirs(spec: PlatformSpec) -> list[Path]:
    """Only Visual Studio desktop REDIST directories, never System32, debug, or OneCore."""
    require(os.name == "nt", "Run CRT staging on Windows.")
    vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    require(vswhere.is_file(), "Install Visual Studio C++ tools or use --crt-root.")
    roots = subprocess.check_output(
        [str(vswhere), "-products", "*", "-property", "installationPath", "-utf8"],
        encoding="utf-8-sig",
    ).splitlines()
    arch = spec.id.removeprefix("windows-")
    candidates = []
    for root in roots:
        if not root.strip():
            continue
        for folder in (Path(root) / "VC/Redist/MSVC").glob(f"*/{arch}/Microsoft.VC*.CRT"):
            version = folder.parent.parent.name.split(".")
            if all(v.isdigit() for v in version):
                candidates.append((tuple(map(int, version)), folder))
    return [folder for _, folder in sorted(candidates, reverse=True)]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--platform", choices=sorted(MACHINES), required=True)
    parser.add_argument("--game-bin", type=Path, required=True)
    parser.add_argument("--launcher-bin", type=Path, required=True)
    parser.add_argument("--crt-root", type=Path, help="Override discovery with the desktop Microsoft.VC*.CRT folder.")
    parser.add_argument("--out-dir", type=Path, required=True)
    args = parser.parse_args(argv)
    spec = PLATFORMS[args.platform]
    roots = [args.crt_root] if args.crt_root else redist_dirs(spec)
    require(bool(roots), f"No desktop Visual C++ redistributables found for {spec.id}.")
    files = files_for(spec, roots[0], args.game_bin.read_bytes(), args.launcher_bin.read_bytes())
    args.out_dir.mkdir(parents=True, exist_ok=False)
    for name, data in files.items():
        with (args.out_dir / name).open("xb") as stream:
            stream.write(data)
    print(f"Verified and staged {len(files)} Microsoft runtime DLLs for {spec.id}.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
