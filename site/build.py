#!/usr/bin/env python3
"""Builds the page for one release: python3 build.py IMAGE [--draft]

IMAGE is a release's kinda-fw-<version>.bin with its .sha256 file beside it.
Writes the finished site to out/. Fails on a wrong checksum and on a placeholder
without a value. Without --draft it also fails on an open point (a <mark>) and
on a release older than the page describes."""
import argparse
import hashlib
import re
import shutil
import sys
from pathlib import Path

# The first release that has everything the page shows. Raise it together with
# a page change that describes something new, so the page waits for the release.
NEEDS = "v0.5.1"  # the default status bar in the pictures
HERE = Path(__file__).resolve().parent
COPY = ["style.css", "page.js", "flash.js", "img", "fonts", "vendor/esptool.js", "vendor/LICENSES.txt"]


def number(version: str) -> tuple[int, ...]:
    return tuple(int(n) for n in re.findall(r"\d+", version)[:3])


def main() -> None:
    args = argparse.ArgumentParser()
    args.add_argument("image", type=Path)
    args.add_argument("--draft", action="store_true")
    args = args.parse_args()

    name = re.fullmatch(r"kinda-fw-(v[0-9][0-9A-Za-z.-]*)\.bin", args.image.name)
    if not name:
        sys.exit(f"{args.image.name} isn't named kinda-fw-<version>.bin")
    if number(name[1]) < number(NEEDS) and not args.draft:
        sys.exit(f"the page describes Kinda {NEEDS} or newer, and this is {name[1]}")
    data = args.image.read_bytes()
    sha256 = hashlib.sha256(data).hexdigest()
    published = args.image.with_name(args.image.name + ".sha256").read_text().split()[0]
    if sha256 != published:
        sys.exit(f"{args.image.name} has SHA-256 {sha256}, but the release says {published}")

    values = {"version": name[1], "file": args.image.name, "size": str(len(data)),
              "mb": f"{len(data) / 1e6:.1f}", "sha256": sha256}
    page = (HERE / "index.html").read_text()
    page = re.sub(r"\{\{(\w+)\}\}", lambda m: values[m[1]], page)
    if "<mark" in page and not args.draft:
        sys.exit("index.html still has an open point (<mark>)")

    out = HERE / "out"
    shutil.rmtree(out, ignore_errors=True)
    (out / "firmware").mkdir(parents=True)
    (out / "index.html").write_text(page)
    shutil.copy(args.image, out / "firmware")
    for item in COPY:
        source, target = HERE / item, out / item
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(source, target) if source.is_dir() else shutil.copy(source, target)
    print(f"out/ has the page for Kinda {values['version']}")


if __name__ == "__main__":
    main()
