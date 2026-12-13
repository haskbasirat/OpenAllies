"""Checks for local capture integrity without a game installation."""
import unittest

from native import coverage, recording_hashes, verify_log


LOG = """APP: Version: 1.0.5.16 English AA Build: 4129.7
: NET: FinalizeLaunchSettings - Loading File: <Films/LastFilm_0.RFM>
: KKC_WorldCreatorRandom::CreateGWorld - (about to GenerateMap) RNG Seed: -1
: MessageBox::_Display(End of Film)
"""

TRACE = """# armed
T 1 rng 7f
K 1 0 gtid 5
A 1 b f=0
G 13 t2 tick 3 gw f state 7f site 50b2e4 chain 50ac27
T 3 rng 8aca
K 3 0 gtid 5
A 3 c f=0
# detached at end
"""


class NativeReceipts(unittest.TestCase):
    def test_extended_recording_cannot_substitute_for_the_current_pair(self):
        movie, labels = recording_hashes(1, True)
        for index in (0, 1):
            primary, table = recording_hashes(index, False)
            self.assertNotEqual(movie, primary)
            self.assertNotEqual(labels, table)
        with self.assertRaises(ValueError):
            recording_hashes(0, True)

    def test_game_version_film_and_successful_end_are_required(self):
        self.assertEqual(verify_log(LOG, 0), 0xffffffff)
        with self.assertRaises(ValueError):
            verify_log(LOG, 1)
        for invalid in (LOG.replace(".5.16", ".5.14"), LOG + LOG, LOG + "Film out of sync",
                        LOG.replace("End of Film", "Stopped"), LOG.replace("4129.7", "4129.8")):
            with self.assertRaises(ValueError):
                verify_log(invalid, 0)

    def test_sparse_coverage_does_not_claim_missing_ticks(self):
        self.assertEqual(coverage(TRACE.splitlines()), dict(ticks=2, last_tick=3, dense_until=1, getters=1, actors=2))

    def test_incomplete_duplicated_or_mixed_samples_are_rejected(self):
        for invalid in (TRACE + TRACE, TRACE.replace("# detached", "exited"), TRACE.replace("A 3", "A 1"),
                        TRACE.replace("K 3 0", "K 3 1"), TRACE.replace("A 3 c f=0", ""),
                        TRACE.replace("T 1", "T 2"), TRACE.replace("state 7f", "state ???"),
                        TRACE.replace("K 1 0", "K 1 0 gtid 5\nK 1 0"), TRACE.replace("rng 7f", "rng ?")):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                coverage(invalid.splitlines())
