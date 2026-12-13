"""Compare current, paired captures. Emit a local, read-only screenshot viewer."""
import argparse
import json
import math
import os
from pathlib import Path
import re
from urllib.parse import quote

from metrics import compare
from capture import VIEWS, extended_reference, steps
from reference import DATA_SHA, OUTPUT, ROOT, audit, digest, reference_frame, require


COMMON = {
    "Battlefield": (85, 170, 1590, 609),
    "Minimap": (99, 648, 403, 885),
    "Resources": (493, 636, 1223, 676),
    "Command grid": (1284, 716, 1598, 899),
    "Selection": (481, 679, 1253, 897),
    "Power buttons": (0, 73, 73, 303),
    "Top bar": (0, 0, 763, 44),
    "Entire frame": (0, 0, 1600, 900),
}
HQ = {
    "Corps HQ": (466, 161, 820, 429),
    "Roof": (524, 268, 701, 338),
    "Tree line": (1010, 116, 1510, 499),
    "Ground": (851, 52, 1012, 239),
}
TITLES = [
    "Corps HQ", "Idle base", "HQ selection", "Return to battle",
    "Two HQ trucks", "Turn and tire tracks", "Unpacking and dust", "Agrinion",
]
DETAIL = [HQ, HQ, HQ, HQ,
          {"Parked trailer": (533, 252, 643, 351), "Two trucks": (523, 238, 1110, 416),
           "Division badges": (647, 185, 1065, 278), "Tree shadow": (794, 509, 1044, 610)},
          {"Turning truck": (1124, 179, 1349, 295), "Tire tracks": (1211, 283, 1394, 401),
           "Goal flag": (669, 155, 807, 262), "Parked truck": (595, 306, 765, 457)},
          {"Unpacking": (1206, 259, 1447, 378), "Placement preview": (931, 252, 1186, 414),
           "Supply border": (500, 482, 1300, 605), "Town": (90, 235, 463, 578)},
          {"Town name": (761, 219, 981, 279), "Infantry": (570, 199, 731, 362),
           "Town blocks": (141, 133, 1302, 495), "Formation controls": (1154, 721, 1235, 884)}]
EXPECTED = [134, 57]


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def link(path):
    return quote(Path(os.path.relpath(path.resolve(strict=True), OUTPUT)).as_posix())


def hud_checks(frame, data):
    """Compare literal HUD values visible in the eight pinned original frames."""
    if data["screen"] != [1600, 900] or data.get("skin") != "GER":
        raise ValueError("Expected the original German HUD at 1600 × 900")
    texts = {c["widget"]: c["text"] for c in data["commands"] if c.get("text")}
    checks = []

    def check(label, actual, expected):
        checks.append(dict(label=label, expected=expected, actual=actual, match=actual == expected))

    for suffix, label, expectation in [
        ("Name", "Selected", {2: "Corps HQ", 5: "1st Infantry Division HQ", 6: "2nd Infantry Division HQ",
                              7: "1st Recon Infantry Regiment"}),
        ("State", "Activity", {2: "Resting", 5: "Moving", 6: "Entrenched", 7: "Moving"}),
    ]:
        if frame in expectation:
            value = next((v for k, v in texts.items() if "Display" in k and k.endswith("/" + suffix)), "")
            check(label, value, expectation[frame])
    if frame == 7:
        check("City", next((v for k, v in texts.items() if k.rsplit("/", 1)[-1] == "CityNames"), ""), "Agrinion")
    if frame == 6:
        for field, label, expected in [
            ("money", "Income preview", "279(+85)"), ("ammo", "Ammo preview", "+45"),
            ("oil", "Oil preview", "+25"), ("building_limit_consumed", "Extra building cost", ""),
            ("unit_limit_consumed", "Extra regiment cost", ""),
        ]:
            # Drop the leading icon glyph. Unchanged limits are hidden in the original.
            raw = texts.get("Root/Game/EconomicImpact/" + field + "/ResourceLabel", "")
            check(label, raw[1:].strip(), expected)
    return checks


def checked_run(folder, index, binary, baseline):
    report = read(folder / "run.json")
    if report["source"] != baseline or report["binary"] != binary or report["film"] != index:
        raise ValueError(f"Wrong build, reference or recording in {folder}")
    require(folder / "run.log", report["log_sha256"])
    require(folder / "input.json", report["script_sha256"])
    extended = baseline.get("case") == "extended"
    if read(folder / "input.json") != steps(index, [] if index else VIEWS, index == 0, extended):
        raise ValueError("Calibration runs and altered camera scripts must be reviewed separately")
    for ext, key in [("RFM", "films"), ("TGI", "text_tables")]:
        require(folder / f"original/data/Films/LastFilm_{index}.{ext}", baseline[key][index])
    text = (folder / "run.log").read_text(encoding="utf-8", errors="replace")
    end = next(line for line in text.splitlines() if "film: END_OF_FILM" in line)
    summary = {k: report[k] for k in ("film", "end_tick", "checked", "matched", "out_of_sync",
                                     "first_mismatch", "input_failures")}
    fields = ("unresolved", "no_equivalent", "refused", "dropped")
    for key in fields:
        values = re.search(r"\b" + key + r": (\{[^}]*\})", end)
        if not values:
            raise ValueError(f"Missing film statistics for {key}")
        summary[key] = sum(json.loads(values[1]).values())
    stats = re.search(r"checkpoints_checked: (\d+), checkpoints_matched: (\d+)", end)
    if not stats or tuple(map(int, stats.groups())) != (report["checked"], report["matched"]):
        raise ValueError("Checkpoint report and client log disagree")
    # Reading past the last record posts the end event and advances the
    # simulation. More world steps may occur before the UI draws the dialog.
    records = [int(n) for n in re.findall(r"film: consumed (\d+) records", text)]
    if records and records != [15353 if extended else (6093, 3536)[index]]:
        raise ValueError("The client did not consume the expected recording")
    if extended and (index != 1 or report["end_tick"] < 15353 or report["player"] or not records):
        raise ValueError("The extended observer run must consume all 15353 records")
    expected = 249 if extended else EXPECTED[index]
    if report["checked"] != expected or not (folder / f"end{index}.png").is_file():
        raise ValueError(f"Missing end or checkpoints in recording {index}")
    summary["measured"] = (not summary["out_of_sync"] and summary["matched"] == expected
                           and summary["first_mismatch"] is None and not any(summary[k] for k in fields))
    summary["log"] = link(folder / "run.log")
    return summary, report["camera_samples"]


def check_camera(index, frame):
    """Check reproducibility of the Rust view. Native screenshot times are approximate."""
    _, tick, zoom, target = VIEWS[index]
    if frame["viewport"] != [1600, 900] or frame["view"] != 0 or frame["observer"]:
        raise ValueError(f"Wrong viewport, seat or observer state at {TITLES[index]}")
    if frame["tick"] != tick or len(frame["target"]) != 3:
        raise ValueError(f"Wrong tick or missing camera target at {TITLES[index]}")
    actual = [*frame["target"][:2], frame["zoom"], frame["yaw"], frame["pitch"]]
    expected = [*target, zoom, -math.pi / 4, math.radians(40)]
    if not all(math.isclose(a, b, rel_tol=0, abs_tol=0.00005) for a, b in zip(actual, expected)):
        raise ValueError(f"Camera differs from the paired capture at {TITLES[index]}")


def compare_all(exe, views, second):
    reference = audit()
    binary = digest(exe)
    primary, samples = checked_run(views, 0, binary, reference)
    other, _ = checked_run(second, 1, binary, reference)
    if set(samples) != {str(i) for i in range(len(TITLES))}:
        raise ValueError("A complete set of eight current gameplay captures is required")
    output = {"reference": reference, "binary": binary, "films": [primary, other], "scenes": [],
              "rubric": link(ROOT / "docs/parity-plan.md")}
    for i, title in enumerate(TITLES):
        shot = views / f"ref{i:02}.png"
        frame = samples[str(i)]
        require(shot, frame["sha256"])
        if "hud_sha256" in frame:
            require(shot.with_suffix(".json"), frame["hud_sha256"])
        check_camera(i, frame)
        original = reference_frame(i)
        regions = {**DETAIL[i], **COMMON}
        values = compare(original, shot, regions)
        for name, box in regions.items():
            values[name]["box"] = box
        checks = hud_checks(i, read(shot.with_suffix(".json")))
        output["scenes"].append(dict(name=title, original=link(original), current=link(shot), checks=checks,
                                     tick=frame["tick"], target=frame["target"], zoom=frame["zoom"],
                                     after_mismatch=primary["first_mismatch"] is not None
                                     and frame["tick"] >= primary["first_mismatch"], regions=values))
    return output


def compare_states(path, run, reference):
    """Keep the independently traced headless run separate from client frame data."""
    data = read(path)
    native, trial, states = data["original"], data["rust"], data["states"]
    index = run["film"]
    expected = {"game": reference["executable"], "version": reference["version"], "data": DATA_SHA,
                "film": reference["films"][index], "text": reference["text_tables"][index]}
    if any(native[k] != value for k, value in expected.items()):
        raise ValueError("State comparison uses another release or film")
    first = trial["first_mismatch"]
    if ((trial["checked"], trial["matched"], first[0] if first else None) !=
            (run["checked"], run["matched"], run["first_mismatch"])
            or any(sum(trial[k].values()) != run[k] for k in ("unresolved", "refused", "dropped", "no_equivalent"))):
        raise ValueError("Headless trace and recorded client outcomes differ")
    ticks = states["ticks_observed"]
    counts = native["coverage"]
    after = data.get("after_film")
    extra = 0
    if after is not None:
        # The recorder may close during the update that displays End of
        # Film. Never count these draws as part of the last battle update.
        extra = len(after["native"])
        if (not extra or after["tick"] != ticks + 1
                or after["rust"][:extra] != after["native"]):
            raise ValueError("Post-film draw prefix differs or belongs to another update")
    if (ticks != trial["records_stepped"] or ticks != counts["ticks"] or ticks != counts["dense_until"]
            or counts["getters"] != data["getters_compared"] + extra or not counts["actors"] or not ticks):
        raise ValueError("State report requires all original gameplay samples")
    lanes = {}
    for key in ("movement", "combat", "combat_value", "production", "existence", "economy", "fog", "supply", "rng"):
        if key == "combat_value" and key not in states["lanes"]:
            # Older samples predate the separate experience-value check.
            continue
        row = states["lanes"][key]
        delta = row["ticks_differing"]
        first = row["first"]
        if not 0 <= delta <= ticks or bool(delta) != bool(first):
            raise ValueError(f"Inconsistent differences for {key}")
        lanes[key] = {"equal": ticks - delta, "first": first["tick"] if first else None,
                      "field": first["field"] if first else None, "gtid": first["gtid"] if first else None}
    return dict(ticks=ticks, actors=counts["actors"], trace=native["trace"],
                draws=data["getters_compared"], after_film_draws=extra,
                windows=data["getter_windows_matched"], groups=data["getter_group_windows_matched"],
                lanes=lanes, report=link(path), sha256=digest(path))


def paired_menus(folder, binary):
    """Verify the current menu set separately from the recorded battle."""
    from menus import CURRENT, CURRENT_SIZE, REGIONS, SCREENS, verify_current
    source = read(folder / "frames.json")
    if (source["sha256"] != binary or tuple(source["resolution"]) != CURRENT_SIZE
            or source["reference"] != verify_current(CURRENT)
            or [f["id"] for f in source["frames"]] != list(SCREENS)):
        raise ValueError("Expected all current menus from this client and reference")
    result = []
    for item in source["frames"]:
        key = item["id"]
        candidate = folder / f"{key}.png"
        original = CURRENT / candidate.name
        if (ROOT / item["actual"]).resolve() != candidate.resolve():
            raise ValueError("Unexpected menu capture location")
        require(original, item["reference_sha256"])
        areas = {"Entire frame": (0, 0, *CURRENT_SIZE), **REGIONS[key]}
        measurements = compare(original, candidate, areas)
        if measurements != item["metrics"]:
            raise ValueError(f"Menu measurements changed for {key}")
        for name, box in areas.items():
            measurements[name]["box"] = box
        checks = []
        if "map_size_matches" in item:
            ok = item["map_size_matches"]
            checks.append(dict(label="Initial map size", match=ok, actual="320 × 320" if ok else "Different",
                               expected="320 × 320"))
        result.append(dict(name=SCREENS[key], original=link(original), current=link(candidate),
                           sha256=digest(candidate), note=item["note"], checks=checks, regions=measurements))
    return result


def pair_events(event_file, comparisons):
    """Each event row must refer to the same complete trace and outcome."""
    items = read(event_file)
    rows = []
    for events, paired in zip(items, comparisons, strict=True):
        match = read(paired)
        source = match["original"]
        if (events["recording"] != source["film"] or events["seed"] != source["seed"]
                or events["summary"] != match["rust"]
                or (source.get("case") == "extended" and events["log"] != source["log"])):
            raise ValueError("Events refer to a different battle or outcome")
        require(paired.with_suffix("").with_suffix(".jsonl"), events["trace"])
        seq = events["sequence"]
        if (not 0 <= seq["prefix"] <= seq["aligned"] <= min(seq["native"], seq["rust"])
                or len(seq["missing"]) + seq["aligned"] != seq["native"]
                or len(seq["extra"]) + seq["aligned"] != seq["rust"]):
            raise ValueError("Inconsistent event totals")
        rows.append(dict(native=seq["native"], prefix=seq["prefix"], aligned=seq["aligned"],
                         missing=len(seq["missing"]), extra=len(seq["extra"]), first=seq["first"]))
    return dict(rows=rows, report=link(event_file), sha256=digest(event_file))


def generate(exe, views, second, comparisons=None, menus=None, name="scorecard", extended=None, events=None):
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", name):
        raise ValueError("Use a simple name for the local comparison")
    path = OUTPUT / (name + ".html")
    raw = path.with_suffix(".json")
    if name != "scorecard" and (path.exists() or raw.exists()):
        raise FileExistsError(f"A comparison named {name} already exists")
    report = compare_all(exe, views, second)
    if menus:
        report["menus"] = paired_menus(menus, report["binary"])
    if comparisons:
        report["states"] = [compare_states(p, r, report["reference"]) for p, r in
                            zip(comparisons, report["films"], strict=True)]
    if extended:
        if not comparisons:
            raise ValueError("Include both primary comparisons before adding the extended control")
        folder, paired = extended
        baseline = extended_reference(report["reference"])
        run, _ = checked_run(folder, 1, report["binary"], baseline)
        original = read(paired)["original"]
        if (original.get("case"), original.get("recorded_with"), original["seed"]) != ("extended", "v16", 1476156518):
            raise ValueError("Missing provenance for the extended recording")
        report["states"].append(compare_states(paired, run, baseline))
        run["label"] = "Extended control"
        report["films"].append(run)
    if events:
        if not comparisons:
            raise ValueError("Event comparisons require the full simulation traces")
        report["events"] = pair_events(events, [*comparisons, *([extended[1]] if extended else [])])
    template = Path(__file__).with_name("review.html").read_text(encoding="utf-8")
    encoded = json.dumps(report, indent=2, allow_nan=False)
    template = template.replace('href="scorecard.json"', f'href="{raw.name}"')
    raw.write_text(encoded + "\n", encoding="utf-8")
    path.write_text(template.replace("/*REPORT*/", encoded.replace("<", "\\u003c")), encoding="utf-8")
    for item in report["scenes"]:
        regions = item["regions"]
        print(item["name"], sum(r["flagged"] for r in regions.values()), "of", len(regions), "flagged")
    print(path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for argument in ("exe", "views", "second"):
        parser.add_argument(argument, type=Path)
    parser.add_argument("--comparisons", type=Path, nargs=2, help="Complete headless comparison JSON per film")
    parser.add_argument("--menus", type=Path, help="Folder with the seven verified menu pairs")
    parser.add_argument("--extended", type=Path, nargs=2, metavar=("CLIENT", "COMPARISON"),
                        help="Separate observer run folder and its paired 16.1 comparison JSON")
    parser.add_argument("--name", default="scorecard", help="Preserve a named HTML and JSON comparison")
    parser.add_argument("--events", type=Path, help="Matching events.py results for the selected recordings")
    generate(**vars(parser.parse_args()))
