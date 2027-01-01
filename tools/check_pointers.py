#!/usr/bin/env python3
"""Checks Kinda's XPointers against KOReader's rules, written down a second time.

`ui/src/reader/xpointer.rs` turns places into XPointers. Its ignored test
`every_book_comes_back_to_itself` writes some from real books to a file; this
looks each up in the book's markup with its own parser (Python's) and its own
counting, and compares the text found there. Only counts are printed, and with
-v the XPointers that lead elsewhere. Those are picture descriptions, which
Kinda adds to a page and the book's text doesn't have (2027-01-01: 26 of
13,503 places in 19 books, all of them such).

    python3 tools/check_pointers.py pointers.tsv
"""

import collections
import html
import posixpath
import re
import sys
import unicodedata
import urllib.parse
import xml.etree.ElementTree as ET
import zipfile
from html.parser import HTMLParser

BLOCKS = set(
    "p div h1 h2 h3 h4 h5 h6 li blockquote pre section article header footer aside figure figcaption dt dd dl ol ul "
    "table tr td th caption body nav main address center hr tbody thead tfoot".split()
)
VOID = set("area base br col embed hr img input link meta param source track wbr".split())
SPACES = " \t\r\n"
# TEXT_SPLIT_SIZE in KOReader's lvxml.cpp.
SPLIT = 8192


class Tree(HTMLParser):
    """Nodes are [name, children]; texts are strings."""

    def __init__(self, text):
        super().__init__(convert_charrefs=False)
        self.root = ["", []]
        self.open = [self.root]
        # The text being read, as it is in the file.
        self.raw = ""
        self.feed(text)
        self.close()
        self.end_text()

    def end_text(self):
        """KOReader cuts a long text after the last space or line end in each 8,192 characters of the file."""
        raw, self.raw = self.raw, ""
        pre = self.open[-1][0] == "pre"
        # KOReader counts a line end as the first column of the next line, also
        # the one it leaves out after `<pre>`.
        column = 0
        if pre and not self.open[-1][1] and (start := re.match("\r?\n", raw)):
            raw, column = raw[start.end() :], 1
        while raw:
            head = raw[:SPLIT]
            if len(head) == SPLIT:
                ends = [m.end() for m in re.finditer(r" |\r(?!\n)|\n(?!\r)", head)]
                head = raw[: ends[-1]] if ends else head
            raw = raw[len(head) :]
            text = html.unescape(head)
            self.open[-1][1].append("".join(listing(text, column)) if pre else text)
            column = 0

    def handle_starttag(self, tag, attrs):
        self.end_text()
        node = [tag.split(":")[-1], []]
        self.open[-1][1].append(node)
        if tag not in VOID:
            self.open.append(node)

    def handle_startendtag(self, tag, attrs):
        self.end_text()
        self.open[-1][1].append([tag.split(":")[-1], []])

    def handle_comment(self, data):
        self.end_text()

    def handle_endtag(self, tag):
        self.end_text()
        name = tag.split(":")[-1]
        for i in range(len(self.open) - 1, 0, -1):
            if self.open[i][0] == name:
                del self.open[i:]
                return

    def handle_data(self, data):
        self.raw += data

    def handle_entityref(self, name):
        self.raw += f"&{name};"

    def handle_charref(self, name):
        self.raw += f"&#{name};"


def listing(text, column):
    """A `<pre>`'s characters: one for each line end, and tabs as spaces to the next eighth column."""
    for c in re.sub("\r\n?", "\n", text):
        c = " " * (8 - column % 8) if c == "\t" else c
        column = 1 if c == "\n" else column + len(c)
        yield c


def texts(node):
    """The texts KOReader keeps in `node`: none of spaces only at the edge of a block."""
    children = node[1]
    kept = []
    for i, child in enumerate(children):
        if not isinstance(child, str):
            continue
        if child.strip(SPACES) == "" and node[0] != "pre":
            before = children[i - 1] if i else None
            after = children[i + 1] if i + 1 < len(children) else None
            edge = (before is None and node[0] in BLOCKS) or any(isinstance(n, list) and n[0] in BLOCKS for n in (before, after))
            if edge:
                continue
        kept.append(child if node[0] == "pre" else re.sub(f"[{SPACES}]+", " ", child))
    return kept


def everything(node):
    return "".join(c if isinstance(c, str) else everything(c) for c in node[1])


def find(body, steps, point):
    node = body
    for step in steps:
        name, index = re.fullmatch(r"(.+)\[(\d+)\]", step).groups()
        index = int(index) - 1
        if name == "text()":
            kept = texts(node)
            if index >= len(kept) or point > len(kept[index]):
                return None
            rest = kept[index][point:]
            # The word may go on in the next element.
            at, seen = node[1], 0
            for i, child in enumerate(at):
                if isinstance(child, str) and (child if node[0] == "pre" else re.sub(f"[{SPACES}]+", " ", child)) == kept[index]:
                    return rest + "".join(c if isinstance(c, str) else everything(c) for c in at[i + 1 :])
            return rest
        same = [c for c in node[1] if isinstance(c, list) and c[0] == name]
        if index >= len(same):
            return None
        node = same[index]
    return None


def fragments(book):
    """The path of each of the spine's items."""
    archive = zipfile.ZipFile(book)
    local = lambda e: e.tag.rsplit("}", 1)[-1]
    container = ET.fromstring(archive.read("META-INF/container.xml"))
    opf = next(e.get("full-path") for e in container.iter() if local(e) == "rootfile")
    package = ET.fromstring(archive.read(opf))
    items = {e.get("id"): urllib.parse.unquote(e.get("href")) for e in package.iter() if local(e) == "item"}
    spine = [e.get("idref") for e in package.iter() if local(e) == "itemref"]
    return archive, [posixpath.normpath(posixpath.join(posixpath.dirname(opf), items[i])) for i in spine if i in items]


def body_of(tree):
    nodes = [tree.root]
    while nodes:
        node = nodes.pop(0)
        if node[0] == "body":
            return node
        nodes += [c for c in node[1] if isinstance(c, list)]
    return None


def squeeze(text):
    return re.sub(r"\s+", "", unicodedata.normalize("NFC", text))


def main():
    counts = collections.Counter()
    books, bodies = {}, {}
    for line in open(sys.argv[1], encoding="utf-8"):
        book, pointer, text = line.rstrip("\n").split("\t")
        if book not in books:
            books[book] = fragments(book)
        archive, spine = books[book]
        fragment = int(re.search(r"\d+", pointer.split("/")[2])[0])
        path, point = pointer.rsplit(".", 1)
        steps = path.split("/")[4:]
        key = (book, fragment)
        if key not in bodies:
            bodies.clear()
            bodies[key] = body_of(Tree(archive.read(spine[fragment - 1]).decode("utf-8", "replace")))
        found = bodies[key] and find(bodies[key], steps, int(point))
        wanted = squeeze(text)[:8]
        if found is None:
            counts["no such place"] += 1
        elif squeeze(found)[: len(wanted)] == wanted or squeeze(found) and wanted.startswith(squeeze(found)[:8]):
            counts["right"] += 1
        else:
            counts["another text"] += 1
            if "-v" in sys.argv:
                print(pointer)
    print(f"{len(books)} books: " + ", ".join(f"{n} {what}" for what, n in counts.most_common()))
    sys.exit(counts["right"] != sum(counts.values()))


if __name__ == "__main__":
    main()
