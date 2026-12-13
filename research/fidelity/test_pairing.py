"""Pairing must fail before comparing pixels from different views."""
import json
import math
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from capture import FIRST_HQ, RECON, SECOND_HQ, VIEWS, steps
from reference import DATA_SHA
from report import check_camera, compare_states, generate


class Pairing(unittest.TestCase):
    def test_named_comparisons_keep_old_evidence_and_link_the_matching_results(self):
        with tempfile.TemporaryDirectory() as folder, patch("report.OUTPUT", Path(folder)), \
                patch("report.compare_all", return_value={"scenes": []}):
            base = Path(folder)
            with self.assertRaises(ValueError):
                generate(None, None, None, name="../invalid")
            generate(None, None, None, name="development-39")
            self.assertEqual(json.loads((base / "development-39.json").read_text()), {"scenes": []})
            self.assertIn('href="development-39.json"', (base / "development-39.html").read_text(encoding="utf-8"))
            with self.assertRaises(FileExistsError):
                generate(None, None, None, name="development-39")
            self.assertFalse((base / "scorecard.json").exists())

    def test_script_round_trips_without_changing_camera_parameters(self):
        for i, views, player in [(0, VIEWS, True), (1, [], False)]:
            script = steps(i, views, player)
            self.assertEqual(script, json.loads(json.dumps(script)))

    def test_unit_selection_requires_the_recorded_owner_and_definition(self):
        script = steps(0, VIEWS, True)
        picks = [s["click_actor"] for s in script if "click_actor" in s]
        self.assertEqual(picks, ["own_corps", FIRST_HQ, SECOND_HQ, RECON])
        self.assertEqual(RECON, "own_org:ad7:regiment_ger_infantry_recon")
        self.assertIn({"look_at": RECON}, script)

    def test_state_table_requires_matching_results_and_the_final_update(self):
        reference = dict(executable="exe", version="current", films=["film"], text_tables=["table"])
        counts = dict(ticks=3, dense_until=3, getters=4, actors=9)
        native = dict(game="exe", version="current", film="film", text="table", data=DATA_SHA,
                      trace="sample", coverage=counts)
        outcomes = dict(checked=2, matched=1, first_mismatch=2)
        fields = ["refused", "unresolved", "dropped", "no_equivalent"]
        client = dict(film=0, **outcomes, **dict.fromkeys(fields, 0))
        trial = dict(records_stepped=3, **outcomes, **dict.fromkeys(fields, {}))
        trial["first_mismatch"] = [2, 34]
        lanes = {k: dict(ticks_differing=0, first=None) for k in
                 ("movement", "combat", "production", "existence", "economy", "fog", "supply", "rng")}
        lanes["rng"] = dict(ticks_differing=2, first=dict(tick=2, field="state", gtid=None))
        data = dict(original=native, rust=trial, states=dict(ticks_observed=3, lanes=lanes),
                    getters_compared=4, getter_windows_matched=1, getter_group_windows_matched=2)
        with tempfile.TemporaryDirectory() as tmp, patch("report.link", return_value="sample.json"):
            path = Path(tmp) / "sample.json"
            def load():
                path.write_text(json.dumps(data), encoding="utf8")
                return compare_states(path, client, reference)
            self.assertEqual(load()["lanes"]["rng"]["equal"], 1)
            self.assertEqual(load()["lanes"]["combat"]["equal"], 3)
            for obj, key, wrong in [(counts, "dense_until", 2), (native, "version", "old"),
                                    (trial, "records_stepped", 4), (client, "unresolved", 1),
                                    (client, "matched", 2), (trial, "first_mismatch", None)]:
                with self.subTest(key=key), patch.dict(obj, {key: wrong}), self.assertRaises(ValueError):
                    load()

    def test_wrong_camera_or_clock_fails_before_scoring(self):
        for index, tick, zoom, (x, y) in VIEWS:
            sample = dict(viewport=[1600, 900], view=0, observer=False, target=[x, y, 0],
                          tick=tick, zoom=zoom, yaw=-math.pi / 4, pitch=math.radians(40))
            check_camera(index, sample)
            changes = dict(viewport=[1280, 720], view=1, observer=True, target=[x + 0.01, y, 0],
                           tick=tick + 1, zoom=zoom * 0.95, yaw=math.nan, pitch=0)
            for key, value in changes.items():
                with self.subTest(index=index, field=key), self.assertRaises(ValueError):
                    check_camera(index, {**sample, key: value})
