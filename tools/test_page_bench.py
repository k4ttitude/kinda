#!/usr/bin/env python3
"""Tests the device tools against a fake Kinda on a pseudo-terminal, which
answers as the firmware does. Run it with: python3 tools/test_page_bench.py"""

import io
import json
import os
import pty
import tempfile
import threading
import tty
import unittest
from contextlib import redirect_stderr, redirect_stdout

import page_bench
import remote


class Fake:
    """Kinda, as far as its serial port shows it."""

    def __init__(self, draws=(50, 60, 70), look="font:Literata size: 32", lost=0):
        self.master, slave = pty.openpty()
        tty.setraw(slave)
        self.port, self.keep = os.ttyname(slave), slave
        self.draws, self.look = draws, look
        # The first answers get lost while the log is backed up.
        self.lost = lost
        self.page, self.pages, self.files, self.reading = 0, 6, "the user's", False
        self.commands = []
        threading.Thread(target=self.run, daemon=True).start()

    def say(self, *lines):
        for line in lines:
            os.write(self.master, f"\x1b[32mINFO - {line}\x1b[0m\r\n".encode())

    def run(self):
        buffer = b""
        while data := os.read(self.master, 100):
            buffer += data
            while b"\n" in buffer:
                line, buffer = buffer.split(b"\n", 1)
                self.commands.append(line.decode())
                self.act(line.decode())

    def act(self, line):
        place = f"screen=Reader chapter=3 offset={self.page * 100} page={self.page + 1}/{self.pages} book=/a b.epub look={self.look}"
        match line.split(" ", 1):
            case ["status"] if self.lost:
                self.lost -= 1
            case ["status"]:
                self.say(f"remote: ok {place if self.reading else 'screen=Home look=' + self.look}")
            case ["sandbox", mode]:
                self.files, self.reading = "test copies" if mode == "on" else "the user's", False
                self.say("remote: ok restarting", f"remote: ready, a test build; state files: {self.files}; last reset: Some(CoreSw)")
                self.say("Home: Screen, drawn in 95 ms", "Full update of gate rows 0..684, chunks 0..76 in 896 ms (30 phases)")
            case ["open", what]:
                if "missing" in what:
                    return self.say("remote: error the book didn't open")
                self.page, self.reading = 0, True
                self.say(f"remote: ok {place}", "Reader: Screen, drawn in 199 ms", "Aligned update of gate rows 0..684 in 390 ms (24 phases)")
            case ["key", key]:
                self.say("remote: ok", f"Key({key})")
                to = self.page + (1 if key == "next" else -1)
                if not 0 <= to < self.pages:
                    return
                self.page = to
                draw = self.draws[to % len(self.draws)]
                self.say("Reader: Turn, drawn in 0 ms (drawn ahead)" if key == "next" else f"Reader: Turn, drawn in {draw} ms")
                self.say("StrongBlack update of gate rows 0..684, chunks 0..76 in 398 ms (24 phases)", f"next page drawn ahead in {draw + 1} ms")
            case _:
                self.say("remote: error unknown command, try help")


def bench(*args):
    """Runs the tool as from a shell. Returns what it printed."""
    out = io.StringIO()
    argv, page_bench.sys.argv = page_bench.sys.argv, ["page_bench.py", *map(str, args)]
    try:
        with redirect_stdout(out), redirect_stderr(out):
            page_bench.main()
    finally:
        page_bench.sys.argv = argv
    return out.getvalue()


class Test(unittest.TestCase):
    def measure(self, fake, name, turns=3):
        path = os.path.join(self.dir, name)
        bench("run", "--port", fake.port, "--book", "/a b.epub", "--chapter", 3, "--turns", turns, "--label", name, "-o", path)
        return path

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = folder.name

    def test_a_run_measures_every_turn_and_leaves_the_users_files(self):
        fake = Fake()
        with open(self.measure(fake, "a")) as file:
            result = json.load(file)
        self.assertEqual([t["page"] for t in result["turns"]], [[3, 100], [3, 200], [3, 300], [3, 200], [3, 100], [3, 0]])
        self.assertEqual([t["drawn_ahead"] for t in result["turns"]], [True] * 3 + [False] * 3)
        self.assertEqual([t["draw_ms"] for t in result["turns"][3:]], [70, 60, 50])
        self.assertEqual({t["update_ms"] for t in result["turns"]}, {398})
        self.assertIn("open 3 0 /a b.epub", fake.commands)
        self.assertEqual((fake.commands[-1], fake.files), ("sandbox off", "the user's"))

    def test_a_failed_run_leaves_the_users_files(self):
        fake = Fake()
        with self.assertRaisesRegex(remote.Error, "didn't open"):
            bench("run", "--port", fake.port, "--book", "/missing.epub", "-o", os.path.join(self.dir, "x"))
        self.assertEqual(fake.files, "the user's")

    def test_two_runs_compare_page_by_page(self):
        a, b = self.measure(Fake(), "a"), self.measure(Fake(draws=(50, 60, 75)), "b")
        text = bench("compare", a, b)
        self.assertRegex(text, r"\(3, 200\) +70 +75 +\+5 ")
        self.assertIn("a: 9 draws, median 61 ms", text)

    def test_other_settings_dont_compare(self):
        a, b = self.measure(Fake(), "a", 1), self.measure(Fake(look="font:Inter size: 40"), "b", 1)
        with self.assertRaisesRegex(remote.Error, "a setting differs"):
            bench("compare", a, b)

    def test_a_lost_first_answer_is_asked_for_again(self):
        fake = Fake(lost=1)
        self.measure(fake, "a", 1)
        self.assertEqual(fake.commands[:3], ["status", "status", "sandbox on"])

    def test_errors_reach_the_user(self):
        device = remote.Device(Fake().port)
        self.addCleanup(device.close)
        with self.assertRaisesRegex(remote.Error, "'jump': unknown command"):
            device.send("jump")
        self.assertIn("screen=Home", device.send("status"))


if __name__ == "__main__":
    unittest.main()
