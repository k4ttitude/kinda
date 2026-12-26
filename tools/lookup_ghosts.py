#!/usr/bin/env python3
"""Looks words up on Kinda's panel, to compare how each way to close the
dictionary leaves the page. Needs a build with the `remote` feature, and a
book of plain text.

    tools/lookup_ghosts.py --book "/books/Dune/Dune.epub" --chapter 8 page region full

It uses the first dictionary in /dictionaries, and first finds 20 places that
have a word. For each way it opens the page on a fully refreshed screen, holds
the words and closes the panel each time, waits for you to look at the page, turns it, and waits again.
It prints the update times and phases. It runs in the sandbox, so the reading
place, stats and settings stay as they were.
"""

import argparse
import re
import statistics
import sys

from remote import Device, Error

# Five rows of four places, not in reading order: a ghost then shows apart
# from the one before.
PLACES = [(x, y) for y in (150, 1050, 400, 850, 740, 300, 950) for x in (120, 560, 260, 420)]
WORDS = 20
# Kinda closes only so many lookups on one page with the black push, then with
# the full refresh (`PUSHES_MAX` in panel/src/drive.rs).
PUSHES_MAX = 5
# Home to the first dictionary: Settings, Reader defaults, Dictionary, its row.
PICK_DICTIONARY = ["key home", "tap 150 1165", "tap 300 326", "tap 300 386", "tap 300 206"]
# The power chip didn't come up, or a scan failed: that update never shows.
NOT_SHOWN = re.compile(r"^(tps: power on|epd: scan) failed")
MARKED = re.compile(r"^(Lookup \{.*\}: Partial|Reader: LookupClosed), drawn in")
DRAWN = re.compile(r"drawn in (\d+) ms")
LOOKED_UP = re.compile(r"looked up in (\d+) ms")
UPDATE = re.compile(r"^(?P<drive>\w+) update of gate rows .* in (?P<ms>\d+) ms \((?P<phases>\d+) phases")


def updates(lines):
    """The (drive, phases, ms) of each panel update in log `lines`."""
    found = (UPDATE.search(text) for text in lines)
    return [(m["drive"], int(m["phases"]), int(m["ms"])) for m in found if m]


def act(device, command):
    """Sends `command` and gives the log lines until its update is over."""
    seen = []
    device.send(command, seen=seen)
    texts = list(seen)
    for _, text in device.lines(2.5):
        texts.append(text)
        if UPDATE.search(text):
            break
    return texts


def of_lookup(lines):
    """The lines from the one that says a mark came or went to the end of its
    update, none if there's no such update. The status bar's clock has small
    updates of its own."""
    for i, text in enumerate(lines):
        if MARKED.search(text):
            for j, later in enumerate(lines[i:], i):
                if UPDATE.search(later):
                    return lines[i:j + 1]
    return []


def mark(device, command):
    """`act` for a command that marks a word or takes the mark off."""
    seen = []
    device.send(command, seen=seen)
    texts = list(seen)
    for _, text in device.lines(2.5):
        texts.append(text)
        if of_lookup(texts):
            break
    return texts


def away_from_panel(y):
    """The tap that closes the panel of a word held at row `y`: the panel is
    on the side with more room, so the page shows at the other edge."""
    return "tap 342 8" if y < 608 else "tap 342 1208"


def pause(text, wait):
    print(text, flush=True)
    if wait:
        input("   Enter to go on ")


def open_page(device, args):
    """The page, over a full refresh: leaving a book gives one."""
    act(device, "key home")
    device.send(f"open {args.chapter} {args.offset} {args.book}", timeout=60)
    act(device, "status")


def find_words(device, args):
    """`WORDS` places that have a word on the page."""
    for command in PICK_DICTIONARY:
        act(device, command)
    open_page(device, args)
    found = []
    for x, y in PLACES:
        lines = act(device, f"hold {x} {y}")
        if any(map(LOOKED_UP.search, lines)):
            # The first lookup reads the word list: until it's quiet.
            while any("background step" in text for _, text in device.lines(1)):
                pass
            mark(device, away_from_panel(y))
            found.append((x, y))
        elif updates(lines):
            # Blank space did what Controls says.
            open_page(device, args)
        if len(found) == WORDS:
            return found
    raise Error(f"{len(found)} words in {len(PLACES)} places: pick a page full of text, and put a dictionary in /dictionaries")


def measure(device, args, places, name):
    table, _, clean = name.partition("+")
    open_page(device, args)
    device.send(f"lookup {table}" + (" clean" if clean else ""))
    opened, closed, drawn, looked_up = [], [], [], []
    failed = 0
    words = PUSHES_MAX if table == "page" else WORDS
    left = list(places)[:words]
    while left:
        x, y = left[0]
        lines = mark(device, f"hold {x} {y}")
        if any(map(NOT_SHOWN.search, lines)) and failed < 5:
            # The panel didn't show it, so there is nothing to take off: again.
            failed += 1
            mark(device, away_from_panel(y))
            continue
        left.pop(0)
        opened += updates(of_lookup(lines))
        drawn += [int(m[1]) for m in map(DRAWN.search, of_lookup(lines)) if m]
        looked_up += [int(m[1]) for m in map(LOOKED_UP.search, lines) if m]
        closed += updates(of_lookup(mark(device, away_from_panel(y))))
    for what, of in (("open", opened), ("close", closed)):
        if of:
            phases = sorted({p for _, p, _ in of})
            print(f"{name:14} {what:5} {len(of):2} updates, {of[0][0]}, {phases} phases, median {statistics.median(ms for *_, ms in of):.0f} ms")
    # Else the page shows nothing about the drive.
    if (len(opened), len(closed), len(looked_up)) != (words,) * 3:
        raise Error(f"{name}: {len(opened)} updates marked words and {len(closed)} unmarked them, not {words} each")
    if failed:
        print(f"{name:14} {failed} updates never showed (the panel's power failed) and were done again")
    if drawn:
        print(f"{name:14} drawn in {min(drawn)} to {max(drawn)} ms")
    if looked_up:
        print(f"{name:14} looked up in {min(looked_up)} to {max(looked_up)} ms, median {statistics.median(looked_up):.0f} ms")
    pause(f"{name}: look at the page now. Are there traces of words or of the panel?", args.wait)
    turned = updates(act(device, "key next"))
    print(f"{name:14} turn  {turned}")
    pause(f"{name}: the next page. Anything left of the last one?", args.wait)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("drives", nargs="+", help="page (what Kinda does), region or full, each also with +clean: a full refresh at the next turn")
    parser.add_argument("--book", required=True)
    parser.add_argument("--chapter", type=int, default=0)
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--port")
    parser.add_argument("--no-wait", dest="wait", action="store_false", help="don't stop for a look: times only")
    args = parser.parse_args()
    bad = [d for d in args.drives if not re.fullmatch(r"(page|region|full)(\+clean)?", d)]
    if bad:
        parser.error(f"unknown drive {bad[0]}")
    device = None
    try:
        device = Device(args.port)
        device.hello()
        device.restart_into(True)
        try:
            places = find_words(device, args)
            for name in args.drives:
                measure(device, args, places, name)
        finally:
            device.restart_into(False)
    except Error as e:
        sys.exit(f"{e}\nIf a run was cut short: tools/remote.py sandbox off")
    finally:
        if device:
            device.close()


if __name__ == "__main__":
    main()
