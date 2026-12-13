"""Compare full current-edition traces with the game's own sparse log events."""
import argparse
import json
from pathlib import Path
import re

from reference import DATA_SHA, EXE_SHA, FILMS, GAME, VERSION, digest, film, require
from native import recording_hashes, verify_log


LOGS = (
    "5a8ddcb9bd36de5891ffee4d133e55cd8750888dfce4d1fceefc5b14cab20732",
    "f6fc89e1c2fe94ac0b66f7c73ab834e9ff4ab191717485c358c7bfd2b8c67cce",
)
RECORDS = (6093, 3536, 15353)
CHECKS = (134, 57, 249)
EXTENDED = 2
RECORDINGS = (*FILMS, recording_hashes(1, True)[0])
KINDS = ("owner", "swap", "reattach", "outside_range")


def original_event(line):
    if m := re.fullmatch(r": actor (\d+) changing to kingdom (\w+)", line):
        return dict(kind="owner", id=int(m[1]), side=m[2])
    if m := re.fullmatch(r": Swapping ID (\w+) \((\d+)\) with (\w+) \((\d+)\)\.", line):
        return dict(kind="swap", old=m[1], id=int(m[2]), new=m[3], spare=int(m[4]))
    if m := re.fullmatch(r": reattach teleport (\d+) to ([-\d.]+),([-\d.]+)", line):
        return dict(kind="reattach", id=int(m[1]), point=[float(m[2]), float(m[3])])
    if m := re.fullmatch(r": unit (\d+) ignoring attack from out of OR \((\d+)\)", line):
        return dict(kind="outside_range", id=int(m[1]), attacker=int(m[2]))


def original(index, log):
    text = log.read_text(encoding="latin-1")
    versions = re.findall(r"APP: Version: ([\d.]+) English AA Build: ([\d.]+)", text)
    opened = re.findall(r": opening film (\w+)", text)
    seeds = re.findall(r"\(about to GenerateMap\) RNG Seed: (-?\d+)", text)
    counts = re.findall(r"StaticMapAnalysis complete with (\d+) rectangles, (\d+) regions, and (\d+) islands", text)
    if index == EXTENDED:
        if verify_log(text, 1) != 1476156518:
            raise ValueError("Wrong extended recording seed")
    elif versions != [(VERSION, "4129.7")] or opened != [f"LastFilm_{index}"] or len(seeds) != 1:
        raise ValueError("Unexpected log version, recording or seed")
    if len(counts) != 3 or len(set(counts)) != 1:
        raise ValueError("Original map analysis missing or inconsistent")
    events = []
    for number, line in enumerate(text.splitlines(), start=1):
        if event := original_event(line.rstrip()):
            events.append({"line": number, "event": event})
    return int(seeds[0]) & 0xffffffff, list(map(int, counts[0])), events


def read_trace(index, rows, seed, size):
    head = next(rows)
    target = head["target"]
    if (target["version"], target["edition"], round(target["build"], 1)) != (VERSION, "v16.1", 4129.7):
        raise ValueError("Trace is from another game version")
    if target.get("data") != DATA_SHA:
        raise ValueError("Trace used different game definitions")
    if head["source"] != {"bytes": size, "sha256": RECORDINGS[index]} or head["seed"] != seed:
        raise ValueError("Trace is from another map or recording")
    if (head["from"], head["until"], head["records"]) != (0, RECORDS[index], RECORDS[index]):
        raise ValueError("A complete recording is required")
    events = []
    records = checks = 0
    footer = None
    for row in rows:
        if footer is not None:
            raise ValueError("Data after the trace footer")
        if "interval" in row:
            checks += 1
        elif "records_stepped" in row:
            footer = row
        else:
            if row["record"] != records or len(row["draws"]) != len(row["subjects"]):
                raise ValueError(f"Incomplete trace at record {records}")
            for event in row["observations"]:
                if event["kind"] not in KINDS:
                    raise ValueError("Unknown event type")
                # The original game prints only one fractional digit.
                if event["kind"] == "reattach":
                    event = dict(event, point=[round(x, 1) for x in event["point"]])
                events.append({"record": records, "event": event})
            records += 1
    if (not footer or records != RECORDS[index] or checks != CHECKS[index]
            or footer["records_stepped"] != records or footer["checked"] != checks):
        raise ValueError("Incomplete recording or missing checkpoints")
    return head, events, footer


def compare(expected, actual):
    """Exact common prefix plus an ordered one-to-one alignment of sparse events."""
    a, b = len(expected), len(actual)
    prefix = 0
    for x, y in zip(expected, actual):
        if x["event"] != y["event"]:
            break
        prefix += 1
    # Longest common subsequence. In particular, repeated attack messages
    # cannot reuse a single occurrence in the other log.
    lengths = [[0] * (b + 1) for _ in range(a + 1)]
    for i in reversed(range(prefix, a)):
        for j in reversed(range(prefix, b)):
            if expected[i]["event"] == actual[j]["event"]:
                lengths[i][j] = 1 + lengths[i+1][j+1]
            else:
                lengths[i][j] = max(lengths[i+1][j], lengths[i][j+1])
    missing, extra = [], []
    i = j = prefix
    while i < a or j < b:
        if i < a and j < b and expected[i]["event"] == actual[j]["event"]:
            i, j = i+1, j+1
        elif j == b or (i < a and lengths[i+1][j] >= lengths[i][j+1]):
            missing.append(expected[i])
            i += 1
        else:
            extra.append(actual[j])
            j += 1
    first = None if prefix == a == b else dict(native=expected[prefix] if prefix < a else None,
                                               rust=actual[prefix] if prefix < b else None)
    return dict(native=a, rust=b, prefix=prefix, aligned=a-len(missing), first=first,
                missing=missing, extra=extra)


def evaluate(index, path, control=None):
    if index == EXTENDED:
        # Only use a completed native.py capture for the extra recording.
        # The two supplied recordings have a different log format.
        log = control.with_suffix(".log")
        receipt = json.loads(control.read_text(encoding="utf-8"))
        movie, labels = recording_hashes(1, True)
        identity = dict(edition="v16.1", version=VERSION, game=EXE_SHA, data=DATA_SHA,
                        film=movie, text=labels, case="extended", recorded_with="v16", seed=1476156518)
        if any(receipt.get(k) != v for k, v in identity.items()) or receipt["coverage"]["dense_until"] != RECORDS[index]:
            raise ValueError("Wrong extended reference")
        require(log, receipt["log"])
        require(control.with_suffix(".txt"), receipt["trace"])
        source = control.parent / "game/Profile/data/Films/LastFilm_1.RFM"
        if not source.exists():
            source = control.parent / "hold/LastFilm_1.RFM"
        require(source, movie)
        require(source.with_suffix(".TGI"), labels)
    else:
        log = GAME / f"Logs/log-{index}-ok.log"
        require(log, LOGS[index])
        source = film(index)
    seed, counts, expected = original(index, log)
    with path.open(encoding="utf-8") as stream:
        head, actual, summary = read_trace(index, map(json.loads, stream), seed, source.stat().st_size)
    by_kind = {}
    for kind in KINDS:
        by_kind[kind] = compare(*([r for r in rows if r["event"]["kind"] == kind]
                                  for rows in (expected, actual)))
    return dict(log=digest(log), trace=digest(path), recording=RECORDINGS[index], seed=seed,
                target=head["target"], topology=dict(native=counts, rust=head["topology"],
                                                      matched=counts == head["topology"]),
                summary=summary, sequence=compare(expected, actual), by_kind=by_kind)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("traces", type=Path, nargs=2, help="Full LastFilm_0 and LastFilm_1 traces, in order")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--extended", type=Path, nargs=2, metavar=("TRACE", "NATIVE_RECEIPT"))
    args = parser.parse_args()
    results = [evaluate(i, path) for i, path in enumerate(args.traces)]
    if args.extended:
        results.append(evaluate(EXTENDED, *args.extended))
    with args.out.open("x", encoding="utf-8") as stream:
        json.dump(results, stream, indent=2)
        stream.write("\n")
    for i, result in enumerate(results):
        seq = result["sequence"]
        name = "Extended control" if i == EXTENDED else f"LastFilm_{i}"
        print(f"{name} ordered prefix {seq['prefix']}/{seq['native']}, "
              f"matched in order {seq['aligned']}, extra {len(seq['extra'])}, "
              f"map counts agree {result['topology']['matched']}, first difference {seq['first']}")
