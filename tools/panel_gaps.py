#!/usr/bin/env python3
"""Counts panel updates that never show, by how soon each starts after the
last one ended. Needs a build with the `remote` feature.

    tools/panel_gaps.py --book /books/a.epub --chapter 3 0 100 200 300

For each gap (ms) it goes through page turns, the reader menu, a held word,
Home and Settings, `--rounds` times. A gap shorter than the draw before the
update can't be reached: the table shows the gaps there really were. It runs
in the sandbox, so the reading place, stats and settings stay as they were.
"""

import argparse
import re
import sys
from collections import Counter

from remote import Device, Error

# One round, from the open book: turns, the menu and back, a word and back,
# Home, two settings screens, Home. Then the book is opened again.
STEPS = ["key next", "key next", "key prev", "pullup", "tap 342 600", "hold 342 600", "tap 342 1208", "key next", "key home", "tap 150 1165", "tap 300 326", "key home"]
UPDATE = re.compile(r"^\w+ update of gate rows .* in (\d+) ms")
# The update didn't show. Kinda may show it later, by trying again.
FAILED = re.compile(r"^(?:tps: power on|epd: scan) failed: (.*)")
GAP = re.compile(r"^remote: panel power goes on (\d+) us after")
WAITED = re.compile(r"^tps: on after (\d+) ms and (\d+) failed tries")


def results(lines):
    """What the log `lines` say of each panel update: (gap, shown, error,
    ms the power chip was waited for)."""
    found, gap, error, waited = [], None, None, 0
    for text in lines:
        if m := GAP.search(text):
            gap = int(m[1]) / 1000
        elif m := FAILED.search(text):
            error = m[1]
        elif m := WAITED.search(text):
            waited = int(m[1])
        elif UPDATE.search(text):
            found.append((gap, error is None, error, waited))
            gap, error, waited = None, None, 0
    return found


def act(device, command, timeout=2.5):
    """Sends `command`; the log lines until its update ends."""
    texts = []
    device.send(command, timeout=60, seen=texts)
    if any(map(UPDATE.search, texts)):
        return texts
    for _, text in device.lines(timeout):
        texts.append(text)
        if UPDATE.search(text):
            break
    return texts


def measure(device, args, gap):
    # `panel gap 0` means no waiting at all, and no line with the gap.
    device.send(f"panel gap {max(round(gap * 1000), 1)}")
    lines = []
    for _ in range(args.rounds):
        for command in [f"open {args.chapter} {args.offset} {args.book}", *STEPS]:
            lines += act(device, command)
    return results(lines)


def row(gap, found):
    real = sorted(g for g, *_ in found if g is not None)
    lost = [error for _, shown, error, _ in found if not shown]
    waits = sorted(waited for *_, waited in found if waited)
    text = f"{gap:7g} ms: {len(lost):3} of {len(found):3} updates failed"
    if real:
        text += f", real gaps {real[0]:.1f} to {real[-1]:.1f} ms, median {real[len(real) // 2]:.1f}"
    if waits:
        text += f"; {len(waits)} waited for the chip, {waits[0]} to {waits[-1]} ms"
    for error, times in Counter(lost).items():
        text += f"\n          {times} x {error}"
    return text


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("gaps", nargs="+", type=float)
    parser.add_argument("--book", required=True)
    parser.add_argument("--chapter", type=int, default=0)
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--rounds", type=int, default=1)
    parser.add_argument("--port")
    args = parser.parse_args()
    device = None
    try:
        device = Device(args.port)
        device.hello()
        device.restart_into(True)
        try:
            failed = total = 0
            for gap in args.gaps:
                found = measure(device, args, gap)
                print(row(gap, found), flush=True)
                failed += sum(not shown for _, shown, *_ in found)
                total += len(found)
            print(f"{failed} of {total} updates failed")
        finally:
            device.restart_into(False)
    except Error as e:
        sys.exit(f"{e}\nIf a run was cut short: tools/remote.py sandbox off")
    finally:
        if device:
            device.close()


if __name__ == "__main__":
    main()
