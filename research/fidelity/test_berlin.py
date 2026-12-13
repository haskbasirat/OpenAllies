import unittest

from berlin import outcome


LOG = """APP: Version: 1.0.5.16 English AA Build: 4129.7
: NET: FinalizeLaunchSettings - Loading File: <>
: NET: FinalizeLaunchSettings - Loading File: <Films/LastFilm_0.RFM>
RESOURCE: GetSourceFilename: looking at source_res Maps/(2v2)Berlin.RMP
: KKC_Sim::CreateGWorld - RNG Seed: -1
"""
END = ": MessageBox::_Display(End of Film)"
FAIL = ": FILM OUT OF SYNC(150)\n: MessageBox::_Display(Out of Sync with Film)"
META = {"checkpoints": [{"tick": 42, "count": 150}], "rmc": None, "seed": 710, "decode_failures": 0}


class BerlinReceipts(unittest.TestCase):
    def test_map_and_session_seeds_are_separate(self):
        result = outcome(LOG + END, META)
        self.assertEqual((result["map_seed"], result["seed"]), (0xffffffff, 710))
        self.assertTrue(result["native_end"])
        self.assertIsNone(result["mismatch_tick"])

    def test_a_sync_error_is_diagnostic_only(self):
        result = outcome(LOG + FAIL, META)
        self.assertFalse(result["native_end"])
        self.assertEqual(result["mismatch_tick"], 42)

    def test_require_one_identifiable_playback_and_outcome(self):
        for invalid in [LOG, LOG + END + FAIL, LOG + FAIL.replace("150", "149"),
                        LOG.replace("Berlin", "Other") + END, LOG + LOG + END,
                        LOG.replace(".5.16", ".5.14") + END]:
            with self.assertRaises(ValueError):
                outcome(invalid, META)
        with self.assertRaises(ValueError):
            outcome(LOG + FAIL, {**META, "checkpoints": META["checkpoints"] * 2})
        with self.assertRaises(ValueError):
            outcome(LOG + END, {**META, "decode_failures": 1})
