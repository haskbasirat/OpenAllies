"""Bind local gameplay samples to the exact original game and matching replay."""
import argparse
import json
from pathlib import Path
import re

from reference import DATA_SHA, EXE_SHA, FILMS, TEXT_TABLES, VERSION, audit, digest, require


def recording_hashes(index, extended):
    if not extended:
        return FILMS[index], TEXT_TABLES[index]
    # A separate, longer Southern Europe input captured with Expanded 16.
    # It occupies slot 1 in its own profile, never in the primary film pair.
    if index != 1:
        raise ValueError("The extended control must use its own LastFilm_1 slot")
    return ("ecbe55674a4c07c8b1cc948d371b5eeb8d1a71341af5a61b3a6d24c8fbb09c54",
            "f7263c2982ee96270558eff159c058b16de45e02ff777438f9a7ab355ffcae47")


def verify_log(text, index):
    """Require a successful native viewing of a single recording."""
    versions = re.findall(r"APP: Version: ([\d.]+) English AA Build: ([\d.]+)", text)
    paths = re.findall(r"FinalizeLaunchSettings - Loading File: <Films/([^>]+)>", text)
    seeds = re.findall(r"\(about to GenerateMap\) RNG Seed: (-?\d+)", text)
    if versions != [(VERSION, "4129.7")] or paths != [f"LastFilm_{index}.RFM"] or len(seeds) != 1:
        raise ValueError("Expected one playback of the specified current recording")
    if text.count("MessageBox::_Display(End of Film)") != 1 or "FILM OUT OF SYNC" in text.upper():
        raise ValueError("Original playback incomplete or out of sync")
    return int(seeds[0]) & 0xffffffff


def coverage(lines):
    last = samples = dense = getters = actors = 0
    activated = done = False
    seen_actors = set()
    kingdoms = set()
    expected_kingdoms = None

    def close_sample():
        if not seen_actors or not kingdoms or (expected_kingdoms is not None and kingdoms != expected_kingdoms):
            raise ValueError("Missing actors or changed kingdom coverage")
        return kingdoms.copy()

    for line in lines:
        if done:
            raise ValueError("Additional data beyond the end of the capture")
        if line.startswith("# armed"):
            if activated:
                raise ValueError("Repeated capture")
            activated = True
        elif line.startswith("# detached at "):
            close_sample()
            done = True
        elif line.startswith("T "):
            if last:
                expected_kingdoms = close_sample()
                seen_actors.clear()
                kingdoms.clear()
            fields = line.split()
            if len(fields) < 4 or fields[2] != "rng" or not re.fullmatch("[0-9a-fA-F]{1,8}", fields[3]):
                raise ValueError("Invalid tick or random state")
            tick = int(fields[1])
            if not activated or tick <= last or not last and tick != 1:
                raise ValueError("Expected increasing samples starting at tick 1")
            samples += 1
            if tick == dense + 1:
                dense = tick
            last = tick
        elif line.startswith("G "):
            if not activated or not re.search(r" state [0-9a-fA-F]{1,8} site [0-9a-fA-F]{1,8}\b", line):
                raise ValueError("Invalid random draw")
            getters += 1
        elif line.startswith(("A ", "K ")):
            kind, tick, raw, _ = line.split(" ", 3)
            keys = seen_actors if kind == "A" else kingdoms
            key = int(raw, 16)
            if not last or int(tick) != last or key in keys:
                raise ValueError("Duplicate or misplaced observation")
            keys.add(key)
            actors += kind == "A"
    if not done or not samples or not getters or not actors:
        raise ValueError("Incomplete gameplay sample")
    return dict(ticks=samples, last_tick=last, dense_until=dense, getters=getters, actors=actors)


def verify_game(game):
    require(game / "AA.exe", EXE_SHA)
    # Only the display/audio settings differ in the private QA Data tree.
    from reference import GAME
    files = {f.relative_to(GAME) for f in (GAME / "Data").rglob("*") if f.is_file()}
    installed = {f.relative_to(game) for f in (game / "Data").rglob("*") if f.is_file()}
    if files != installed:
        raise ValueError("Unexpected Data overlay in reference run")
    for rel in files:
        if rel.name.lower() != "uvars_restored.tgi":
            require(game / rel, digest(GAME / rel))
    require(game / "Data.rwd", digest(GAME / "Data.rwd"))


def receipt(folder, index, log, trace, extended=False):
    game = folder / "game"
    verify_game(game)
    rfm = f"LastFilm_{index}.RFM"
    film = game / "Profile/data/Films" / rfm
    if not film.exists():
        film = folder / "hold" / rfm
    movie, labels = recording_hashes(index, extended)
    require(film, movie)
    require(film.with_suffix(".TGI"), labels)
    seed = verify_log(log.read_text(encoding="latin-1"), index)
    with trace.open(encoding="utf-8") as stream:
        stats = coverage(stream)
    if extended and (seed != 1476156518 or stats["dense_until"] != 15353 or stats["last_tick"] != 15353):
        raise ValueError("Expected the complete extended Southern Europe control")
    return dict(edition="v16.1", version=VERSION, game=EXE_SHA, data=DATA_SHA,
                film=movie, text=labels, seed=seed,
                log=digest(log), trace=digest(trace), coverage=stats,
                preferences=digest(game / "Data/UVars_Restored.tgi"),
                **({"recorded_with": "v16", "case": "extended"} if extended else {}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("index", type=int, choices=range(len(FILMS)))
    parser.add_argument("log", type=Path)
    parser.add_argument("trace", type=Path)
    parser.add_argument("--extended", action="store_true", help="Verify a full 16.1 playback of the separate 15,353-tick Expanded 16 input")
    args = parser.parse_args()
    audit()
    checked = receipt(**vars(args))
    dest = args.trace.with_suffix(".json")
    if dest.exists() and json.loads(dest.read_text(encoding="utf8")) != checked:
        raise ValueError("Existing reference identity changed")
    if not dest.exists():
        with dest.open("x", encoding="utf-8") as stream:
            json.dump(checked, stream, indent=2)
            stream.write("\n")
    print(dest.name, checked["version"], checked["coverage"])
