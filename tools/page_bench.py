#!/usr/bin/env python3
"""Measures page turns on the device, and compares two runs. For firmware
built with the `remote` feature (see "Test on the device" in the README).

    tools/page_bench.py run --book /books/a.epub --chapter 3 -o before.json
    (flash the other build)
    tools/page_bench.py run --book /books/a.epub --chapter 3 -o after.json
    tools/page_bench.py compare before.json after.json

A run restarts Kinda with test copies of its files, opens the book at the
place given, turns pages forward and back again, and restarts with the user's
files: the reading place, stats and settings stay as they were. It uses the
user's settings, so both runs draw the same pages if nothing changed between
them. `compare` checks that and compares page by page: a median over other
pages says nothing, since a draw follows the text on the page.
"""

import argparse
import json
import re
import statistics
import subprocess
import sys

from remote import Device, Error

DRAWN = re.compile(r"^Reader: (\w+), drawn in (\d+) ms( \(drawn ahead\))?")
UPDATE = re.compile(r"^(\w+) update of gate rows .*? in (\d+) ms")
AHEAD = re.compile(r"^next page drawn ahead in (\d+) ms")
LATE = re.compile(r"^a phase started (\d+) us late")
PLACE = re.compile(r"\bchapter=(\d+) offset=(\d+) page=(\d+)/(\d+) ")


def status(device):
    """The open page as (chapter, offset), and the settings line."""
    text = device.send("status")
    place = PLACE.search(text)
    if not place:
        raise Error(f"no book is open: {text}")
    return [int(place[1]), int(place[2])], text.split(" look=", 1)[1]


def turn(device, forward):
    """Turns one page and measures it. `None` at the end of the book."""
    seen = []
    before, _ = status(device)
    device.send("key next" if forward else "key prev", seen=seen)
    if not any(UPDATE.search(line) for line in seen):
        try:
            device.wait(UPDATE.pattern, 20, seen=seen)
        except Error:
            if status(device)[0] == before:
                return None
            raise
    # The page after this one is drawn while Kinda is idle: let it finish, so
    # the next turn doesn't wait for it.
    for _, line in device.lines(0.4):
        seen.append(line)
    found = lambda pattern: next((m for m in map(pattern.search, seen) if m), None)
    drawn, update, ahead = found(DRAWN), found(UPDATE), found(AHEAD)
    if not drawn:
        raise Error("a turn without a page draw: did a dialog open? Log: " + " | ".join(seen[-5:]))
    return {
        "forward": forward,
        "page": status(device)[0],
        "draw_ms": int(drawn[2]),
        "drawn_ahead": bool(drawn[3]),
        "ahead_ms": int(ahead[1]) if ahead else None,
        "update": update[1],
        "update_ms": int(update[2]),
        "late_us": [int(m[1]) for m in map(LATE.search, seen) if m],
    }


def version():
    """The commit the tools are at, as a label."""
    try:
        return subprocess.run(["git", "describe", "--always", "--dirty"], capture_output=True, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return "?"


def run(args):
    device = Device(args.port)
    sandbox = False
    try:
        device.send("status")
        sandbox = True
        device.restart_into(True)
        device.send(f"open {args.chapter} {args.offset} {args.book}", timeout=60)
        device.wait(UPDATE.pattern, 20, "panel update")
        for _ in device.lines(2):
            pass
        start, look = status(device)
        turns = []
        for forward in (True, False):
            for _ in range(args.turns):
                measured = turn(device, forward)
                if measured is None:
                    break
                turns.append(measured)
                print(".", end="", flush=True)
        print()
        # A setting changed by hand meanwhile would make the numbers useless.
        if status(device)[1] != look:
            raise Error("the settings changed during the run")
    finally:
        if sandbox:
            try:
                device.restart_into(False)
            except Error as e:
                print(f"Kinda still uses test copies of its files ({e}). Run: tools/remote.py sandbox off", file=sys.stderr)
        device.close()
    result = {"label": args.label or version(), "book": args.book, "start": start, "look": look, "turns": turns}
    with open(args.output, "w") as file:
        json.dump(result, file, indent=1)
    print(f"{len(turns)} turns from {start}, saved to {args.output}")
    summary([result])


def medians(result):
    turns = result["turns"]
    draws = [t["draw_ms"] for t in turns if not t["drawn_ahead"]] + [t["ahead_ms"] for t in turns if t["ahead_ms"] is not None]
    updates = {}
    for t in turns:
        updates.setdefault(t["update"], []).append(t["update_ms"])
    return draws, updates


def summary(results):
    for result in results:
        draws, updates = medians(result)
        parts = [f"{len(draws)} draws, median {statistics.median(draws):g} ms, longest {max(draws)} ms"] if draws else []
        parts += [f"{kind} update {statistics.median(ms):g} ms ({len(ms)})" for kind, ms in sorted(updates.items())]
        parts += [f"{sum(len(t['late_us']) for t in result['turns'])} late phases"]
        print(f"{result['label']}: " + "; ".join(parts))


def differences(a, b):
    """Why two runs can't be compared, if so."""
    why = [f"{name} differs:\n  {a[key]}\n  {b[key]}" for key, name in (("book", "the book"), ("start", "the start page"), ("look", "a setting")) if a[key] != b[key]]
    pages = [[(t["forward"], t["page"]) for t in r["turns"]] for r in (a, b)]
    if not why and pages[0] != pages[1]:
        why.append("the pages differ: was a turn missed?")
    return why


def compare(args):
    results = []
    for path in (args.before, args.after):
        with open(path) as file:
            results.append(json.load(file))
    a, b = results
    if why := differences(a, b):
        raise Error("these runs can't be compared, " + "\n".join(why))
    print("turn  page (chapter, offset)     draw ms          drawn ahead ms   update ms")
    pair = lambda x, y: f"{'-' if x is None else x:>4} {'-' if y is None else y:>4} {'' if None in (x, y) else format(y - x, '+d'):>5}"
    for i, (x, y) in enumerate(zip(a["turns"], b["turns"]), 1):
        draw = [None if t["drawn_ahead"] else t["draw_ms"] for t in (x, y)]
        print(f"{i:4} {'>' if x['forward'] else '<'} {str(tuple(x['page'])):<22} {pair(*draw)}  {pair(x['ahead_ms'], y['ahead_ms'])}  {pair(x['update_ms'], y['update_ms'])}")
    summary([a, b])


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)
    p = commands.add_parser("run", help="measure on the device")
    p.add_argument("--book", required=True, help="the book's path on the card, such as /books/a.epub")
    p.add_argument("--chapter", type=int, default=0, help="the chapter to start in, from 0 (tools/remote.py status says which one is open)")
    p.add_argument("--offset", type=int, default=0, help="where in the chapter, in bytes of its text")
    p.add_argument("--turns", type=int, default=10, help="pages forward, then as many back")
    p.add_argument("--label", help="a name for this build, else the commit checked out")
    p.add_argument("--port", help="the serial port, if it isn't found")
    p.add_argument("-o", "--output", required=True, help="where to save the numbers (JSON)")
    p.set_defaults(run=run)
    p = commands.add_parser("compare", help="compare two saved runs page by page")
    p.add_argument("before")
    p.add_argument("after")
    p.set_defaults(run=compare)
    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    try:
        main()
    except (Error, OSError) as e:
        sys.exit(f"page_bench.py: {e}")
    except KeyboardInterrupt:
        sys.exit("stopped")
