"""Numerical regressions using in-memory samples, with no screenshot fixtures."""

import json
from pathlib import Path
import unittest
from unittest.mock import patch

import numpy as np

if __package__:
    from . import metrics
else:
    import metrics


def measure(ref, rust, regions):
    with patch.object(metrics, "_read_rgb", side_effect=[ref, rust]):
        return metrics.compare("reference", "rust", regions)


class ScreenshotMetrics(unittest.TestCase):
    def test_identical_and_small_regions(self):
        rgb = np.full((90, 117, 3), 213, dtype=np.uint8)
        result = measure(rgb, rgb, {"wide": (2, 3, 116, 43), "tiny": (78, 71, 87, 82)})
        self.assertEqual(result["wide"], {
            "mae": 0.0, "over20": 0.0, "worst_tile_mae": 0.0,
            "worst_tile": [2, 3, 34, 35], "flagged": False,
        })
        self.assertEqual(result["tiny"]["worst_tile"], [78, 71, 87, 82])
        self.assertEqual(json.loads(json.dumps(result)), result)

    def test_missing_object_straddles_four_tiles(self):
        rust = np.zeros((160, 160, 3), dtype=np.uint8)
        ref = rust.copy()
        ref[79:85, 73:79] = 255
        area = {"field": (12, 18, 140, 146)}
        result = measure(ref, rust, area)["field"]
        self.assertLess(result["mae"], 3)
        self.assertEqual(result["over20"], 36 / (128 * 128))
        self.assertEqual(result["worst_tile_mae"], 255 * 36 / 1024)
        self.assertEqual(result["worst_tile"], [47, 53, 79, 85])
        self.assertTrue(result["flagged"])
        self.assertIs(json.loads(json.dumps(result))["flagged"], True)
        self.assertEqual(measure(rust, ref, area)["field"], result)

    def test_edge_pixel_does_not_count_as_a_whole_tile(self):
        rust = np.zeros((40, 42, 3), dtype=np.uint8)
        ref = rust.copy()
        ref[-1, -1] = 255
        result = measure(ref, rust, {"field": (9, 7, 42, 40)})["field"]
        self.assertEqual(result["worst_tile_mae"], 255 / 1024)
        self.assertEqual(result["worst_tile"], [10, 8, 42, 40])
        self.assertFalse(result["flagged"])

    def test_strict_pixel_and_fraction_limits(self):
        ref = np.zeros((10, 10, 3), dtype=np.uint8)
        rust = ref.copy()
        rust[0, 0] = [21, 60, 21]
        rust[1, 1] = [0, 20, 20]
        region = {"hud": (0, 0, 10, 10)}
        result = measure(ref, rust, region)["hud"]
        self.assertEqual(result["over20"], 0.01)
        self.assertEqual(result["mae"], 142 / 300)
        self.assertFalse(result["flagged"])
        rust[1, 1, 2] = 21
        self.assertIs(measure(ref, rust, region)["hud"]["flagged"], True)

    def test_strict_mae_and_tile_limits(self):
        ref = np.zeros((64, 64, 3), dtype=np.uint8)
        region = {"menu": (0, 0, 64, 64)}
        for rust in (np.full_like(ref, 3), np.zeros_like(ref)):
            if not rust.any():
                rust[:32, :32] = 8
            self.assertFalse(measure(ref, rust, region)["menu"]["flagged"])
            rust[0, 0, 0] += 1
            self.assertIs(measure(ref, rust, region)["menu"]["flagged"], True)

    def test_invalid_regions_and_size_mismatch(self):
        rgb = np.zeros((10, 20, 3), dtype=np.uint8)
        for box in (None, (1, 2), (0, 0, 0, 1), (1, 5, 2, 4), (-1, 0, 2, 3),
                    (0, 0, 21, 9), (0, 0, 20, 11), (0, 0, 4.5, 6), (0, True, 4, 6)):
            with self.subTest(box=box), self.assertRaises(ValueError):
                measure(rgb, rgb, {"bad": box})
        for regions in (None, {}, {" ": (0, 0, 1, 1)}):
            with self.subTest(regions=regions), self.assertRaises(ValueError):
                measure(rgb, rgb, regions)
        with self.assertRaises(ValueError):
            measure(rgb, rgb[:9], {"ok": (0, 0, 1, 1)})

    def test_absent_and_undecodable_files(self):
        source = Path(__file__)
        region = {"ok": (0, 0, 1, 1)}
        with self.assertRaises(FileNotFoundError):
            metrics.compare(source.with_suffix(".not-a-file"), source, region)
        with self.assertRaises(OSError):
            metrics.compare(source, source, region)


if __name__ == "__main__":
    unittest.main()
