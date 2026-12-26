#!/usr/bin/env python3
"""Tests of panel_gaps.py, without a device: python3 tools/test_panel_gaps.py"""

import unittest

import panel_gaps as gaps

UPDATE = "Tap update of gate rows 13..100, chunks 0..4 in 329 ms (24 phases from 12, of 12000 us); more"
GAP = "remote: panel power goes on 219028 us after the last update"
FAILED = "tps: power on failed: I2c(AcknowledgeCheckFailed(Data))"


class Results(unittest.TestCase):
    def test_a_failure_belongs_to_its_own_update(self):
        lines = [GAP, FAILED, UPDATE, "Home: Screen, drawn in 60 ms", GAP, UPDATE]
        self.assertEqual(gaps.results(lines), [(219.028, False, "I2c(AcknowledgeCheckFailed(Data))", 0), (219.028, True, None, 0)])

    def test_a_failed_scan_is_a_failure(self):
        self.assertEqual(gaps.results([GAP, "epd: scan failed: Stalled", UPDATE]), [(219.028, False, "Stalled", 0)])

    def test_reads_how_long_the_chip_took(self):
        lines = [GAP, "tps: not up yet: I2c(AcknowledgeCheckFailed(Data))", "tps: on after 61 ms and 3 failed tries", UPDATE]
        self.assertEqual(gaps.results(lines), [(219.028, True, None, 61)])

    def test_the_first_update_has_no_gap(self):
        self.assertEqual(gaps.results([UPDATE]), [(None, True, None, 0)])
        self.assertEqual(gaps.results([]), [])

    def test_the_table_counts_the_failures(self):
        text = gaps.row(219, gaps.results([GAP, FAILED, UPDATE, GAP, UPDATE]))
        self.assertIn("219 ms:   1 of   2 updates failed", text)
        self.assertIn("1 x I2c(", text)


if __name__ == "__main__":
    unittest.main()
