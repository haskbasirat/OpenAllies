"""Start both executables from a verified release ZIP on its native OS and CPU.

Uses the launcher's version command and the game's argument parser, without
requiring a display, account, game data or access to a player's saved games.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import zipfile

from package_release import PLATFORMS, digest_file, require, verify, verify_binaries


def smoke(archive: Path, revision: str) -> None:
    system = {"Darwin": "macos", "Windows": "windows", "Linux": "linux"}[platform.system()]
    cpu = {"amd64": "x64", "x86_64": "x64", "arm64": "arm64", "aarch64": "arm64"}[
        platform.machine().lower()
    ]
    spec = PLATFORMS[f"{system}-{cpu}"]
    checksum = archive.with_suffix(".zip.sha256").read_text(encoding="ascii").strip()
    require(checksum == f"{digest_file(archive)}  {archive.name}", "Archive checksum mismatch")
    with tempfile.TemporaryDirectory(prefix="OpenAllies test ") as folder:
        out = Path(folder)
        with zipfile.ZipFile(archive) as source:
            expected = set(spec.payload_files) | {"manifest.json"}
            require(sorted(source.namelist()) == sorted(expected), "Unexpected archive contents")
            for name in expected:
                dest = out / name
                dest.write_bytes(source.read(name))
                if os.name != "nt":
                    dest.chmod(source.getinfo(name).external_attr >> 16 & 0o777)
        manifest = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
        build = manifest["build_number"]
        require(type(build) is int and build > 0, "Invalid build number")
        require(manifest["source_commit"] == revision, "Unexpected source revision")
        for suffix in ("", ".sha256"):
            (out / (archive.name + suffix)).write_bytes(Path(str(archive) + suffix).read_bytes())
        verify(out, archive.name, spec, build=build)
        game, launcher = out / spec.game_name, out / spec.launcher_name
        verify_binaries(game, launcher, spec, build, False)
        entry = launcher if os.name == "nt" else out / spec.scripts[0]
        version = subprocess.check_output([entry, "--version"], cwd=out, timeout=30, text=True)
        require(f"Development {build} " in version and spec.id in version, "Wrong launcher version")
        print(version.strip())
        # The missing path stops the game before it touches any local game files.
        run = subprocess.run([game, "--assets"], cwd=out, timeout=30, capture_output=True, text=True)
        require(run.returncode == 1 and "--assets needs a value" in run.stderr,
                f"Game did not reach argument parsing (status {run.returncode}): {run.stderr[:200]}")
        print("Both executables started. Graphics and gameplay require a separate test.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--revision", required=True)
    args = parser.parse_args()
    smoke(args.archive.resolve(), args.revision)
