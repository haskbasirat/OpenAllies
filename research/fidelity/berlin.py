"""Check an authored Fall of Berlin recording in the original 16.1 client.

Keep this reverse-direction test separate from the supplied Southern Europe
recordings. A partial trace can locate a mismatch but never certifies a film.
"""
import argparse
import json
from pathlib import Path
import re

from native import coverage, verify_game
from reference import DATA_SHA, EXE_SHA, VERSION, audit, digest, require


def outcome(log, meta):
    if meta["decode_failures"]:
        raise ValueError("Incomplete command stream. Decode with --inferred-registries and the current game root.")
    versions = re.findall(r"APP: Version: ([\d.]+) English AA Build: ([\d.]+)", log)
    files = re.findall(r"FinalizeLaunchSettings - Loading File: <Films/([^>]+)>", log)
    seeds = re.findall(r"KKC_Sim::CreateGWorld - RNG Seed: (-?\d+)", log)
    if (versions != [(VERSION, "4129.7")] or files != ["LastFilm_0.RFM"] or len(seeds) != 1
            or "source_res Maps/(2v2)Berlin.RMP" not in log or meta["rmc"] is not None):
        raise ValueError("Expected one stock Berlin playback in the original game")
    failures = re.findall(r"FILM OUT OF SYNC\((\d+)\)", log)
    success = log.count("MessageBox::_Display(End of Film)")
    refused = log.count("MessageBox::_Display(Out of Sync with Film)")
    if success == 1 and refused == 0 and "OUT OF SYNC" not in log.upper():
        mismatch = None
    elif not success and refused == 1 and len(failures) == 1:
        ticks = [c["tick"] for c in meta["checkpoints"] if c["count"] == int(failures[0])]
        if len(ticks) != 1:
            raise ValueError("Mismatch does not identify a unique checkpoint")
        mismatch = ticks[0]
    else:
        raise ValueError("Incomplete or mixed playback evidence")
    # The stock creator logs its own map seed. The session seed read
    # from the header is a distinct value and is used by aa-parity.
    return dict(native_end=mismatch is None, mismatch_tick=mismatch,
                map_seed=int(seeds[0]) & 0xffffffff, seed=meta["seed"])


def receipt(folder, recording, meta):
    game = folder / "game"
    verify_game(game)
    log = folder / "original.log"
    film = game / "Profile/data/Films/LastFilm_0.RFM"
    require(recording, meta["source"]["sha256"])
    require(film, digest(recording))
    require(film.with_suffix(".TGI"), digest(recording.with_suffix(".TGI")))
    result = outcome(log.read_text(encoding="latin-1"), meta)
    evidence = dict(case="authored-berlin", edition="v16.1", version=VERSION,
                    game=EXE_SHA, data=DATA_SHA, film=digest(film),
                    text=digest(film.with_suffix(".TGI")), log=digest(log),
                    ticks=meta["world_ticks"], checkpoints=len(meta["checkpoints"]),
                    preferences=digest(game / "Data/UVars_Restored.tgi"), **result)
    trace = folder / "sample.txt"
    if trace.exists():
        with trace.open(encoding="utf-8") as stream:
            stats = coverage(stream)
        if stats["last_tick"] > meta["world_ticks"]:
            raise ValueError("Trace extends past the recording")
        evidence.update(trace=digest(trace), coverage=stats)
    return evidence


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("recording", type=Path)
    parser.add_argument("metadata", type=Path, help="Output of aa-parity film --inferred-registries --json")
    args = parser.parse_args()
    audit()
    evidence = receipt(args.folder, args.recording, json.loads(args.metadata.read_text(encoding="utf-8-sig")))
    with (args.folder / "sample.json").open("x", encoding="utf-8") as dest:
        json.dump(evidence, dest, indent=2)
        dest.write("\n")
    print(json.dumps(evidence))
    if not evidence["native_end"]:
        raise SystemExit(1)
