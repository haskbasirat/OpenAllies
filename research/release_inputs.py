"""Check, bundle or restore only the private tables compiled into the two apps.

The local bundle is for trusted build machines only. It is never an update
archive. No networking, credentials, game archives or user profiles here.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import os
from pathlib import Path
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]
# Both release binaries' Cargo depfiles, excluding files already in git.
# Keep this list explicit. Do not recursively collect the research directory.
TABLES = (
    "research/engine-baseline/terrain-variation-metadata.json",
    "research/evidence/v14-baseline.json",
    "research/phase4-trig/lookup-tables.bin",
    "research/phase5-actors/direction-tables.bin",
    "research/phase5-terrain/mask-lookup.json",
    "research/phase6-terrain/terrain-render-metadata.json",
    "research/phase6-water/water-metadata.json",
    "research/phase8-movement/direction-table.bin",
    "research/development10/native-directions-capture-02/actual-direction-table.bin",
    "research/development10/native-directions-capture-02/capture.json",
    "research/development10/native-render-defaults/capture-01/capture.json",
    "research/development10/native-render-defaults/capture-02/capture.json",
    "research/development10/native-render-defaults/hardware-reference.json",
    "research/development10/native-source-capture-03/capture.json",
    "research/development10/native-source-capture-03/runtime-files.json",
    "research/development10/resource-work-depot/native-autoexec-source.txt",
    "research/development10/world-ready-7757f0/svar-registration-reference.json",
    "research/skirmish-20261016-load-world-globals/point-startup-reference.json",
    "research/skirmish-20261016-sun-startup-capture/sun-startup-reference.json",
    "research/skirmish-20261017-direction-startup/hardware-direction-reference.json",
    "research/skirmish-20261017-view-grid/capture-02/capture.json",
    "research/skirmish-20261017-view-grid/capture-03/capture.json",
    "research/skirmish-20261017-view-grid/hardware-grid-seed-reference.json",
)
MAX_BYTES = 8 * 1024 * 1024


def check() -> None:
    missing = [name for name in TABLES if not (ROOT / name).is_file()]
    if missing:
        raise SystemExit(f"Missing {len(missing)} private build inputs, starting with {missing[0]}. See docs/releases.md.")


def bundle(output: Path) -> None:
    check()
    if output.resolve().is_relative_to(ROOT):
        raise SystemExit("Place private build inputs outside the checkout and release directories.")
    with zipfile.ZipFile(output, "x", compression=zipfile.ZIP_DEFLATED) as archive:
        for name in TABLES:
            archive.write(ROOT / name, name)
    print(f"Private bundle SHA-256: {hashlib.sha256(output.read_bytes()).hexdigest()}")


def restore(source: Path, expected: str) -> None:
    if source.stat().st_size > MAX_BYTES or hashlib.sha256(source.read_bytes()).hexdigest() != expected.lower():
        raise SystemExit("Private build input checksum or size mismatch.")
    with zipfile.ZipFile(source) as archive:
        if sorted(archive.namelist()) != sorted(TABLES) or sum(i.file_size for i in archive.infolist()) > MAX_BYTES:
            raise SystemExit("Unexpected build inputs.")
        pending = {}
        for name in TABLES:
            dest = ROOT / name
            data = archive.read(name)
            if not data or not dest.resolve().is_relative_to(ROOT):
                raise SystemExit(f"Invalid input for {name}")
            if dest.exists():
                if dest.read_bytes() != data:
                    raise SystemExit(f"Refusing to overwrite a different local {name}")
            else:
                pending[dest] = data
    for dest, data in pending.items():
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("xb") as target:
            target.write(data)
    check()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--bundle", type=Path, help="Write a new archive outside the repository")
    choice.add_argument("--restore", type=Path, help="Fill missing build inputs from a trusted bundle")
    choice.add_argument("--from-env", action="store_true", help="Restore from temporary Actions inputs")
    parser.add_argument("--sha256", help="Trusted digest of the input bundle")
    args = parser.parse_args()
    if args.from_env:
        encoded = "".join(os.environ[f"INPUT_{i}"] for i in range(10))
        with tempfile.TemporaryDirectory() as work:
            source = Path(work) / "tables.zip"
            source.write_bytes(base64.b64decode(encoded, validate=True))
            restore(source, os.environ["TABLES_SHA256"])
    elif args.restore:
        if not args.sha256:
            parser.error("--restore requires --sha256")
        restore(args.restore, args.sha256)
    elif args.bundle:
        bundle(args.bundle)
    else:
        check()
