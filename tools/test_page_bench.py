#!/usr/bin/env python3
"""Tests the device tools against a fake Kinda on a pseudo-terminal, which
answers as the firmware does. Run it with: python3 tools/test_page_bench.py"""

import io
import json
import os
import pty
import tempfile
import threading
import time
import tty
import unittest
from contextlib import redirect_stderr, redirect_stdout

import page_bench
import remote


class Fake:
    """Kinda, as far as its serial port shows it."""

    def __init__(self, draws=(50, 60, 70), look="font:Literata size: 32", lost=0, late=0, tick=False, ahead_s=0, ahead=True, drive="StrongBlack", stuck_folder=False, pulled_at=None, big_page=None):
        self.master, slave = pty.openpty()
        tty.setraw(slave)
        # A name of its own, which goes with the cable. The terminal's name
        # could soon belong to another terminal, and the tools try it again.
        folder = tempfile.TemporaryDirectory()
        unittest.addModuleCleanup(folder.cleanup)
        self.port, self.keep = os.path.join(folder.name, "ttyFake"), slave
        os.symlink(os.ttyname(slave), self.port)
        self.draws, self.look = draws, look
        # The first answers get lost while the log is backed up.
        self.lost = lost
        # The first answers come only with the next command.
        self.late, self.held = late, []
        # The clock's minute turns right before every page turn.
        self.tick = tick
        # How long it draws ahead, in which nothing is answered; and whether.
        self.ahead_s, self.ahead = ahead_s, ahead
        self.drive = drive
        # `/.kinda-test/` can't be deleted.
        self.stuck_folder = stuck_folder
        # The cable goes at this command.
        self.pulled_at = pulled_at
        # The page that starts a big chapter, which loads behind a popup.
        self.big_page = big_page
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
                self.tag, line = line.decode().split(" ", 1)
                self.commands.append(line)
                if line == self.pulled_at:
                    os.unlink(self.port)
                    os.close(self.keep)
                    os.close(self.master)
                    return
                self.act(line)

    def answer(self, text):
        self.held.append(f"remote: {self.tag} {text}")
        if self.late:
            self.late -= 1
            return
        self.say(*self.held)
        self.held = []

    def act(self, line):
        place = f"screen=Reader chapter=3 offset={self.page * 100} page={self.page + 1}/{self.pages} book=/a b.epub look={self.look}"
        match line.split(" ", 1):
            case ["status"] if self.lost:
                self.lost -= 1
            case ["status"]:
                self.answer(f"ok {place if self.reading else 'screen=Home look=' + self.look}")
            case ["sandbox", mode]:
                self.files, self.reading = "test copies" if mode == "on" else "the user's", False
                self.answer("ok restarting")
                self.say(f"remote: ready, test build 1a2b3c4d of 0.6.1; state files: {self.files}; last reset: Some(CoreSw)")
                self.say("remote: deleting /.kinda-test failed (Io)" if self.stuck_folder else "remote: /.kinda-test is gone")
                self.say("Home: Screen, drawn in 95 ms", "Full update of gate rows 0..684, chunks 0..76 in 896 ms (30 phases)")
            case ["open", what]:
                if "missing" in what:
                    return self.answer("error the book didn't open")
                self.page, self.reading = 0, True
                self.answer(f"ok {place}")
                self.say("Reader: Screen, drawn in 199 ms", "Aligned update of gate rows 0..684 in 390 ms (24 phases)")
            case ["key", key]:
                self.answer("ok")
                if self.tick:
                    self.say("Reader: Partial, drawn in 9 ms", "Partial update of gate rows 0..40, chunks 0..76 in 111 ms (9 phases)")
                to = self.page + (1 if key == "next" else -1)
                if not 0 <= to < self.pages:
                    return
                self.page = to
                draw = self.draws[to % len(self.draws)]
                if to == self.big_page:
                    self.say("Reader: Partial, drawn in 5 ms", "Tap update of gate rows 500..700, chunks 0..76 in 343 ms (24 phases)")
                    self.say("chapter took 300 ms, heap 900 KB", f"Reader: Screen, drawn in {draw} ms", "Aligned update of gate rows 0..684, chunks 0..76 in 390 ms (24 phases)")
                    return
                self.say("Reader: Turn, drawn in 0 ms (drawn ahead)" if key == "next" and self.ahead else f"Reader: Turn, drawn in {draw} ms")
                self.say("a phase started 700 us late; it still drove a whole period")
                self.say(f"{self.drive} update of gate rows 0..684, chunks 0..76 in 398 ms (24 phases)")
                if self.ahead:
                    time.sleep(self.ahead_s)
                    self.say(f"next page drawn ahead in {draw + 1} ms")
            case _:
                self.answer("error unknown command, try help")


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


class Args:
    """`page_bench.run`'s arguments."""

    def __init__(self, port, output):
        self.port, self.output = port, output
        self.book, self.chapter, self.offset, self.turns, self.label = "/a b.epub", 3, 0, 2, None


class Test(unittest.TestCase):
    def measure(self, fake, name, turns=3):
        path = os.path.join(self.dir, name)
        bench("run", "--port", fake.port, "--book", "/a b.epub", "--chapter", 3, "--turns", turns, "--label", name, "-o", path)
        return path

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        # The fake answers at once.
        for name, seconds in (("TURN_S", 1), ("SETTLE_S", 0.1)):
            self.addCleanup(setattr, page_bench, name, getattr(page_bench, name))
            setattr(page_bench, name, seconds)
        self.dir = folder.name

    def test_a_run_measures_every_turn_and_leaves_the_users_files(self):
        fake = Fake()
        with open(self.measure(fake, "a")) as file:
            result = json.load(file)
        self.assertEqual([t["page"] for t in result["turns"]], [[3, 100], [3, 200], [3, 300], [3, 200], [3, 100], [3, 0]])
        self.assertEqual([t["drawn_ahead"] for t in result["turns"]], [True] * 3 + [False] * 3)
        self.assertEqual([t["draw_ms"] for t in result["turns"][3:]], [70, 60, 50])
        self.assertEqual({t["update_ms"] for t in result["turns"]}, {398})
        self.assertEqual({tuple(t["late_us"]) for t in result["turns"]}, {(700,)})
        self.assertEqual(result["build"], "1a2b3c4d of 0.6.1")
        self.assertIn("open 3 0 /a b.epub", fake.commands)
        self.assertEqual((fake.commands[-1], fake.files), ("sandbox off", "the user's"))

    def test_a_failed_run_leaves_the_users_files(self):
        fake = Fake()
        with self.assertRaisesRegex(remote.Error, "didn't open"):
            bench("run", "--port", fake.port, "--book", "/missing.epub", "-o", os.path.join(self.dir, "x"))
        self.assertEqual(fake.files, "the user's")

    def test_a_clock_redraw_before_a_turn_isnt_the_turn(self):
        with open(self.measure(Fake(tick=True), "a")) as file:
            turns = json.load(file)["turns"]
        self.assertEqual([(t["update"], t["update_ms"]) for t in turns], [("StrongBlack", 398)] * 6)
        self.assertEqual([t["draw_ms"] for t in turns[3:]], [70, 60, 50])

    def test_a_turn_into_a_big_chapter_is_measured(self):
        with open(self.measure(Fake(big_page=2), "a", 2)) as file:
            turns = json.load(file)["turns"]
        self.assertEqual([(t["shown"], t["draw_ms"], t["update"], t["ahead_ms"]) for t in turns[:3]],
                         [("Turn", 0, "StrongBlack", 61), ("Screen", 70, "Aligned", None), ("Turn", 60, "StrongBlack", 61)])

    def test_a_slow_draw_ahead_counts(self):
        with open(self.measure(Fake(ahead_s=0.7), "a", 2)) as file:
            self.assertEqual([t["ahead_ms"] for t in json.load(file)["turns"]], [61, 71, 61, 51])

    def test_a_pulled_cable_says_how_to_clean_up(self):
        fake = Fake(pulled_at="key next")
        out = io.StringIO()
        with redirect_stderr(out), self.assertRaises(remote.Error):
            page_bench.run(Args(port=fake.port, output=os.path.join(self.dir, "x")))
        self.assertIn("Run: tools/remote.py sandbox off", out.getvalue())

    def test_a_port_that_is_gone_is_an_error(self):
        fake = Fake(pulled_at="status")
        device = remote.Device(fake.port)
        self.addCleanup(device.close)
        for _ in range(2):
            with self.assertRaises(remote.Error):
                device.send("status", timeout=1)

    def test_a_run_without_a_turn_is_an_error(self):
        fake, path = Fake(), os.path.join(self.dir, "x")
        fake.pages = 1
        with self.assertRaisesRegex(remote.Error, "no page turned"):
            bench("run", "--port", fake.port, "--book", "/a.epub", "-o", path)
        self.assertEqual((os.path.exists(path), fake.files), (False, "the user's"))

    def test_test_files_that_stay_are_an_error(self):
        device = remote.Device(Fake(stuck_folder=True).port)
        self.addCleanup(device.close)
        with self.assertRaisesRegex(remote.Error, r"deleting /.kinda-test failed \(Io\)"):
            device.restart_into(False)

    def test_a_run_that_cant_clean_up_is_saved_but_fails(self):
        fake, path = Fake(), os.path.join(self.dir, "x")
        act = fake.act

        def stuck(line):
            fake.stuck_folder = line == "sandbox off"
            act(line)

        fake.act = stuck
        with redirect_stderr(io.StringIO()), self.assertRaisesRegex(remote.Error, "cleaning up the test files failed"):
            self.measure(fake, "x", 1)
        self.assertTrue(os.path.exists(path))

    def test_a_late_answer_isnt_the_next_commands(self):
        device = remote.Device(Fake(late=1).port)
        self.addCleanup(device.close)
        with self.assertRaisesRegex(remote.Error, "answer to 'jump'.* within"):
            device.send("jump", timeout=0.5)
        self.assertIn("screen=Home", device.send("status"))

    def test_compare_says_when_the_work_differs(self):
        a, b = self.measure(Fake(), "a", 1), self.measure(Fake(ahead=False, drive="Gc16"), "b", 1)
        text = bench("compare", a, b)
        self.assertIn("Another kind of draw or panel update in turns 1, 2", text)
        self.assertIn("Turns drawn ahead went from 1 to 0", text)
        text = bench("compare", a, a)
        self.assertNotIn("Another kind", text)
        self.assertNotIn("went from", text)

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
