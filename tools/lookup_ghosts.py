#!/usr/bin/env python3
"""Marks and unmarks words on Kinda's panel, to compare how each drive leaves
the page. Needs a build with the `remote` feature, and a book of plain text.

    tools/lookup_ghosts.py --book "/books/Dune/Dune.epub" --chapter 8 tap trimmed full tap+clean

For each drive it opens the book, holds words in 20 places and closes the
panel each time, waits for you to look at the page, turns it, and waits again.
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
PLACES = [(x, y) for y in (150, 1050, 400, 850, 620) for x in (120, 560, 260, 420)]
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


def pause(text, wait):
    print(text, flush=True)
    if wait:
        input("   Enter to go on ")


def measure(device, args, name):
    table, _, clean = name.partition("+")
    device.send(f"open {args.chapter} {args.offset} {args.book}", timeout=60)
    act(device, "status")
    device.send(f"lookup {table}" + (" clean" if clean else ""))
    opened, closed, drawn, looked_up = [], [], [], []
    for x, y in PLACES:
        lines = act(device, f"hold {x} {y}")
        opened += updates(lines)
        drawn += [int(m[1]) for m in map(DRAWN.search, lines) if m]
        looked_up += [int(m[1]) for m in map(LOOKED_UP.search, lines) if m]
        # Next to the page's other edge: never on the panel.
        act_closed = act(device, "tap 342 8" if y > 608 else "tap 342 1208")
        closed += updates(act_closed)
    for what, of in (("open", opened), ("close", closed)):
        if of:
            phases = sorted({p for _, p, _ in of})
            print(f"{name:14} {what:5} {len(of):2} updates, {of[0][0]}, {phases} phases, median {statistics.median(ms for *_, ms in of):.0f} ms")
    if drawn:
        print(f"{name:14} drawn in {min(drawn)} to {max(drawn)} ms")
    if looked_up:
        print(f"{name:14} looked up: the first in {looked_up[0]} ms, then a median of {statistics.median(looked_up[1:] or looked_up):.0f} ms")
    pause(f"{name}: look at the page now. Are there traces of words or of the panel?", args.wait)
    turned = updates(act(device, "key next"))
    print(f"{name:14} turn  {turned}")
    pause(f"{name}: the next page. Anything left of the last one?", args.wait)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("drives", nargs="+", help="tap, trimmed or full, each also with +clean: a full refresh at the next turn")
    parser.add_argument("--book", required=True)
    parser.add_argument("--chapter", type=int, default=0)
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--port")
    parser.add_argument("--no-wait", dest="wait", action="store_false", help="don't stop for a look: times only")
    args = parser.parse_args()
    bad = [d for d in args.drives if not re.fullmatch(r"(tap|trimmed|full)(\+clean)?", d)]
    if bad:
        parser.error(f"unknown drive {bad[0]}")
    device = None
    try:
        device = Device(args.port)
        device.hello()
        device.restart_into(True)
        try:
            for name in args.drives:
                measure(device, args, name)
        finally:
            device.restart_into(False)
    except Error as e:
        sys.exit(f"{e}\nIf a run was cut short: tools/remote.py sandbox off")
    finally:
        if device:
            device.close()


if __name__ == "__main__":
    main()
