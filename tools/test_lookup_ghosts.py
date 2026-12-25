#!/usr/bin/env python3
"""Tests of lookup_ghosts.py, without a device: python3 tools/test_lookup_ghosts.py"""

import unittest

import lookup_ghosts as ghosts


class Lines(unittest.TestCase):
    def test_reads_the_firmwares_update_line(self):
        lines = [
            "Lookup { number: 3, page: 0 }: Partial, drawn in 41 ms",
            "RedriveBlack update of gate rows 0..684, chunks 0..76 in 398 ms (24 phases from 11, of 12000 us); more",
            "remote: #12 ok",
        ]
        self.assertEqual(ghosts.updates(lines), [("RedriveBlack", 24, 398)])
        self.assertEqual(ghosts.DRAWN.search(lines[0])[1], "41")
        self.assertEqual(ghosts.LOOKED_UP.search("a word looked up in 12 ms")[1], "12")

    def test_the_clocks_update_isnt_the_marks(self):
        clock = ["Reader: Partial, drawn in 64 ms", "Tap update of gate rows 13..100, chunks 0..4 in 329 ms (24 phases from 12, of 12000 us)"]
        close = ["Reader: LookupClosed, drawn in 69 ms", "RedriveBlack update of gate rows 0..684, chunks 0..76 in 398 ms (24 phases from 11, of 12000 us)"]
        self.assertEqual(ghosts.of_lookup(clock + close + clock), close)
        self.assertEqual(ghosts.of_lookup(clock + close[:1]), [])
        self.assertEqual(ghosts.of_lookup(clock), [])
        opened = ["Lookup { number: 3, page: 0 }: Partial, drawn in 41 ms", close[1]]
        self.assertEqual(ghosts.of_lookup(clock + opened), opened)

    def test_closes_the_panel_on_the_page(self):
        # A word near the top has its panel at the bottom.
        self.assertEqual(ghosts.away_from_panel(150), "tap 342 8")
        self.assertEqual(ghosts.away_from_panel(1050), "tap 342 1208")
        self.assertTrue(all(abs(y - 608) > 100 for _, y in ghosts.PLACES), "no word near the middle: its side isn't sure")

    def test_has_more_places_than_it_needs(self):
        self.assertGreater(len(set(ghosts.PLACES)), ghosts.WORDS)
        self.assertTrue(all(0 <= x < 684 and 60 <= y < 1150 for x, y in ghosts.PLACES))


if __name__ == "__main__":
    unittest.main()
