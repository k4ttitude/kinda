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
import sys

from remote import Device, Error

# A page turn draws as "Turn", or as "Screen" after the "Loading" popup of a
# big chapter. The popup, and the status bar's clock and battery, are "Partial".
DRAWN = re.compile(r"^Reader: (Turn|Screen), drawn in (\d+) ms( \(drawn ahead\))?")
ANY_DRAWN = re.compile(r"^\w.*, drawn in \d+ ms")
UPDATE = re.compile(r"^(\w+) update of gate rows .*? in (\d+) ms")
AHEAD = re.compile(r"^next page drawn ahead in (\d+) ms")
LATE = re.compile(r"^a phase started (\d+) us late")
# The longest wait for a turn, in seconds: the next chapter may be laid out.
TURN_S = 20
# How long the opened book gets for what runs after its first draw.
SETTLE_S = 2
PLACE = re.compile(r"\bchapter=(\d+) offset=(\d+) page=(\d+)/(\d+) ")


def status(device, seen=None):
    """The open page as (chapter, offset), and the settings line."""
    text = device.send("status", seen=seen)
    place = PLACE.search(text)
    if not place:
        raise Error(f"no book is open: {text}")
    return [int(place[1]), int(place[2])], text.split(" look=", 1)[1]


def turn(device, forward):
    """Turns one page and measures it. `None` at the end of the book."""
    before, _ = status(device)
    device.send("key next" if forward else "key prev")
    try:
        drawn = device.wait(DRAWN.pattern, TURN_S, "page turn")
    except Error:
        if status(device)[0] == before:
            return None
        raise
    # What follows the draw is the turn's own: its update, and phases that
    # started late in it.
    log = []
    update = device.wait(f"{UPDATE.pattern}|{ANY_DRAWN.pattern}", 20, "panel update", log)
    if not update[1]:
        raise Error(f"a turn without a panel update: does the next page look the same? Log: {log[-1]}")
    # Kinda draws the page after this one before it answers, however long
    # that takes. So the next turn doesn't wait for it either.
    after = []
    page, _ = status(device, after)
    ahead = next(filter(None, map(AHEAD.search, after)), None)
    return {
        "forward": forward,
        "page": page,
        "shown": drawn[1],
        "draw_ms": int(drawn[2]),
        "drawn_ahead": bool(drawn[3]),
        "ahead_ms": int(ahead[1]) if ahead else None,
        "update": update[1],
        "update_ms": int(update[2]),
        "late_us": [int(m[1]) for m in map(LATE.search, log) if m],
    }


def run(args):
    device = Device(args.port)
    sandbox, left = False, None
    try:
        device.hello()
        sandbox = True
        device.restart_into(True)
        device.send(f"open {args.chapter} {args.offset} {args.book}", timeout=60)
        device.wait(UPDATE.pattern, 20, "panel update")
        for _ in device.lines(SETTLE_S):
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
        if not turns:
            raise Error(f"no page turned from {start}: is it the book's only page?")
        build = device.build
    finally:
        if sandbox:
            try:
                device.restart_into(False)
            except Error as e:
                left = f"cleaning up the test files failed ({e}). Run: tools/remote.py sandbox off"
                print(left, file=sys.stderr)
        device.close()
    result = {"label": args.label or build, "build": build, "book": args.book, "start": start, "look": look, "turns": turns}
    with open(args.output, "w") as file:
        json.dump(result, file, indent=1)
    print(f"{len(turns)} turns from {start}, saved to {args.output}")
    summary([result])
    if left:
        raise Error(left)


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
        parts += [f"{ahead_count(result)} of {len(result['turns'])} turns drawn ahead"]
        parts += [f"{sum(len(t['late_us']) for t in result['turns'])} late phases"]
        print(f"{result['label']}: " + "; ".join(parts))


def ahead_count(result):
    return sum(t["drawn_ahead"] for t in result["turns"])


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
    # The same pages and settings, but not the same work.
    if kinds := [i for i, (x, y) in enumerate(zip(a["turns"], b["turns"]), 1) if (x.get("shown"), x["update"]) != (y.get("shown"), y["update"])]:
        print(f"Another kind of draw or panel update in turns {', '.join(map(str, kinds))}: don't compare their times.")
    if ahead_count(a) != ahead_count(b):
        print(f"Turns drawn ahead went from {ahead_count(a)} to {ahead_count(b)}: a turn that isn't waits for its draw.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)
    p = commands.add_parser("run", help="measure on the device")
    p.add_argument("--book", required=True, help="the book's path on the card, such as /books/a.epub")
    p.add_argument("--chapter", type=int, default=0, help="the chapter to start in, from 0 (tools/remote.py status says which one is open)")
    p.add_argument("--offset", type=int, default=0, help="where in the chapter, in bytes of its text")
    p.add_argument("--turns", type=int, default=10, help="pages forward, then as many back")
    p.add_argument("--label", help="a name for this build, else its id: what sha256sum of its ELF file starts with")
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
