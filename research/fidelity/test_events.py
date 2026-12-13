"""The log comparison must reject partial traces and preserve repeated events."""
import unittest

from events import DATA_SHA, EXTENDED, FILMS, RECORDINGS, RECORDS, VERSION, compare, original_event, read_trace


class LogComparison(unittest.TestCase):
    def test_extended_recording_is_distinct_from_the_second_primary_film(self):
        head = {"target": dict(version=VERSION, edition="v16.1", build=4129.7, data=DATA_SHA),
                "source": dict(sha256=FILMS[1], bytes=6087), "seed": 1476156518,
                "from": 0, "until": RECORDS[EXTENDED], "records": RECORDS[EXTENDED]}
        with self.assertRaisesRegex(ValueError, "another map or recording"):
            read_trace(EXTENDED, iter([head]), head["seed"], 6087)
        head["source"]["sha256"] = RECORDINGS[EXTENDED]
        with self.assertRaisesRegex(ValueError, "Incomplete recording"):
            read_trace(EXTENDED, iter([head]), head["seed"], 6087)
        with self.assertRaisesRegex(ValueError, "another map or recording"):
            read_trace(1, iter([head]), head["seed"], 6087)

    def test_event_identity(self):
        self.assertEqual(original_event(": reattach teleport 130 to 23.0,2.4"),
                         dict(kind="reattach", id=130, point=[23.0, 2.4]))
        self.assertEqual(original_event(": Swapping ID first (80) with second (510)."),
                         dict(kind="swap", old="first", id=80, new="second", spare=510))
        self.assertEqual(original_event(": actor 72 changing to kingdom side04"),
                         dict(kind="owner", id=72, side="side04"))
        self.assertEqual(original_event(": unit 27 ignoring attack from out of OR (22)"),
                         dict(kind="outside_range", id=27, attacker=22))
        self.assertIsNone(original_event(": unrelated line"))

    def test_repetitions_and_order(self):
        def align(x, y):
            return compare([dict(line=i, event=v) for i, v in enumerate(x)],
                           [dict(record=i, event=v) for i, v in enumerate(y)])

        exact = align("aab", "aab")
        self.assertIsNone(exact["first"])
        self.assertEqual(exact["prefix"], 3)
        partial = align("aabcc", "abdc")
        self.assertEqual((partial["prefix"], partial["aligned"]), (1, 3))
        self.assertEqual([r["event"] for r in partial["missing"]], ["a", "c"])
        self.assertEqual([r["event"] for r in partial["extra"]], ["d"])
        self.assertEqual(align("ab", "ba")["aligned"], 1)
        self.assertIsNone(align("a", "")["first"]["rust"])
        self.assertEqual(align("", "a")["extra"][0]["event"], "a")

    def test_wrong_release_seed_truncation_and_duplicates(self):
        head = {"target": dict(version=VERSION, edition="v16.1", build=4129.7, data=DATA_SHA),
                "source": dict(sha256=FILMS[0], bytes=15), "seed": 33,
                "from": 0, "until": RECORDS[0], "records": RECORDS[0]}
        for key, value, message in [
                ("target", dict(head["target"], edition="v14"), "another game version"),
                ("target", dict(head["target"], data="other"), "different game definitions"),
                ("seed", 34, "another map"), ("until", 6, "complete recording"),
                ("source", dict(head["source"], sha256=FILMS[1]), "another map")]:
            with self.assertRaisesRegex(ValueError, message):
                read_trace(0, iter([{**head, key: value}]), 33, 15)
        sample = dict(record=0, draws=[], subjects=[], observations=[])
        with self.assertRaisesRegex(ValueError, "Incomplete recording"):
            read_trace(0, iter([head, sample]), 33, 15)
        with self.assertRaisesRegex(ValueError, "record 1"):
            read_trace(0, iter([head, sample, sample]), 33, 15)
