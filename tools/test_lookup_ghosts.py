#!/usr/bin/env python3
"""Tests of lookup_ghosts.py, without a device: python3 tools/test_lookup_ghosts.py"""

import unittest

import lookup_ghosts as ghosts


class Lines(unittest.TestCase):
    def test_reads_the_firmwares_update_line(self):
        lines = [
            "Lookup { number: 3, page: 0 }: Lookup, drawn in 41 ms",
            "TapTrimmed update of gate rows 0..684, chunks 9..76 in 502 ms (35 phases from 1, of 14210 us); more",
            "remote: #12 ok",
        ]
        self.assertEqual(ghosts.updates(lines), [("TapTrimmed", 35, 502)])
        self.assertEqual(ghosts.DRAWN.search(lines[0])[1], "41")
        self.assertEqual(ghosts.LOOKED_UP.search("a word looked up in 12 ms")[1], "12")

    def test_marks_twenty_places_on_the_page(self):
        self.assertEqual(len(set(ghosts.PLACES)), 20)
        self.assertTrue(all(0 <= x < 684 and 60 <= y < 1150 for x, y in ghosts.PLACES))


if __name__ == "__main__":
    unittest.main()
