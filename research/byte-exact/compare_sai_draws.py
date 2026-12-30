"""Compare captured SAI samples with the RNG boundaries logged by sai_shadow.

The recorder can miss decisions between samples, or sample mid-decision.
Report boundary matches separately from delivery timing and command equality.
This is read-only and never changes the simulation or its seed.
"""
import argparse
import csv
import json
import re
from pathlib import Path

MASK = 0xffffffff
DEFAULT = 0x8e4b12a5
EVENT = re.compile(r"^sai\s+(\d+(?:\.\d+)?) k(\d+) goal engine SAI RNG (\d+) -> (\d+)$", re.MULTILINE)


def compare(samples: Path, run: Path) -> dict:
    text = run.read_text(encoding="utf-8-sig", errors="replace")
    captured = re.search(r"^AI seed (\d+) \(sidecar\)", text, re.MULTILINE)
    events = EVENT.findall(text)
    if not captured or not events:
        raise ValueError("Run sai_shadow with a seed sidecar and AA_SHADOW_LOG=1")
    seed = int(captured[1])
    state = ((((seed << 16) | seed) ^ DEFAULT) & MASK) or DEFAULT
    with samples.open(encoding="utf-8-sig", newline="") as f:
        reference = list(csv.DictReader(f))
    if not reference or int(reference[0]["draw_index"]) != 0:
        raise ValueError("Missing startup sample at draw zero")
    if int(reference[0]["observed_state"]) != state:
        raise ValueError("The captured startup state does not match this recording's AI seed")

    # Only states present in the inputs are needed. Bound the scan for
    # malformed logs, and fail instead of guessing at an offset.
    wanted = {int(s) for _, _, start, end in events for s in (start, end)}
    wanted.update(int(row["observed_state"]) for row in reference)
    positions = {}
    for i in range(10_000_001):
        if state in wanted:
            positions[state] = i
            wanted.remove(state)
            if not wanted:
                break
        state = (state * 0x41c64e6d + 12345) & MASK
    if wanted:
        raise ValueError("State not reached within ten million AI draws")
    observed = []
    for row in reference:
        index = int(row["draw_index"])
        if index != positions[int(row["observed_state"])] or (observed and index < observed[-1]["draw"]):
            raise ValueError(f"Inconsistent sample at tick {row['tick']}")
        observed.append({"tick": int(row["tick"]), "draw": index})

    decisions = [{"time": float(t), "player": int(k), "start": positions[int(a)], "end": positions[int(b)]}
                 for t, k, a, b in events]
    ends = {0, decisions[0]["start"]} | {e["end"] for e in decisions}
    for sample in observed:
        sample["at_boundary"] = sample["draw"] in ends
    first = next((s for s in observed if not s["at_boundary"]), None)
    return {"ai_seed": seed, "samples": observed, "decision_boundaries": decisions,
            "first_sample_outside_boundaries": first}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("samples", type=Path, help="Original sai-draws.csv")
    parser.add_argument("run", type=Path, help="OpenAllies sai_shadow output log")
    args = parser.parse_args()
    print(json.dumps(compare(args.samples, args.run), indent=2))
