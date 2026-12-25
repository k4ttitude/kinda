#!/usr/bin/env python3
"""Writes the static Kinda mockups (NN-screen-state.html) and index.html.

Every shared component is one helper below and one block in kinda.css. Screens are
assembled from helpers only. A screen may add CSS for its own layout containers, but
check() refuses screen CSS that names any class defined in kinda.css, and any inline
style that is not data (a size, a position, a content color, a font sample).
Run: python3 build.py
"""
import random
import re
import sys
from pathlib import Path

OUT = Path(__file__).parent
PAGES = {}  # filename -> (title, fn)


def page(name, title):
    def deco(fn):
        PAGES[name] = (title, fn)
        return fn
    return deco


# ================================================================ components
def icon(name, size="i"):
    """size: i (40), i-s (30), i-l (48), i-xl (96)."""
    return f'<img class="{size}" src="icons/{name}.svg" alt="">'


# Public-domain books used across the mockups: (title, author, cover style, status)
BOOKS = [
    ("Pride and Prejudice", "Jane Austen", "c1", "38%"),
    ("Truyện Kiều", "Nguyễn Du", "c3", "71%"),
    ("Moby-Dick", "Herman Melville", "c2", "12%"),
    ("Frankenstein", "Mary Shelley", "c4", "done"),
    ("The Count of Monte Cristo", "Alexandre Dumas", "c5", "4%"),
    ("Middlemarch", "George Eliot", "c6", "new"),
    ("Lục Vân Tiên", "Nguyễn Đình Chiểu", "c7", "new"),
    ("Jane Eyre", "Charlotte Brontë", "c8", "done"),
    ("Dracula", "Bram Stoker", "c9", "55%"),
    ("Walden", "Henry David Thoreau", "c10", "new"),
]

COVER_SIZES = {"l": (230, 345), "m": (104, 156), "s": (64, 96), "grid": (184, 276),
               "lock": (684, 1216), "lock-fit": (684, 1026)}


def cover(b, size, text=True):
    t, a, c, _ = b
    w, h = COVER_SIZES[size]
    full = " full" if size.startswith("lock") else ""
    inner = f'<div class="cin"><div class="ct">{t}</div><div class="ca">{a}</div></div>' if text else ""
    return f'<div class="cover {c}{full}" style="width:{w}px;height:{h}px">{inner}</div>'


def strip(time="14:32", battery="82%", wifi=True, bat_icon="battery"):
    return (f'<div class="strip"><span>{time}</span><span class="sp"></span>{icon("wifi" if wifi else "wifi-off", "i-s")}'
            f'{icon(bat_icon, "i-s")}<span>{battery}</span></div>')


def header(title, back=True, actions=()):
    b = f'<div class="iconbtn back">{icon("back")}</div>' if back else ""
    acts = "".join(f'<div class="iconbtn">{icon(a)}</div>' for a in actions)
    return f'<div class="header">{b}<div class="title">{title}</div>{acts}</div>'


def group(title, go=None):
    """Section heading. go: text for a chevron link on the right ("" for the chevron alone)."""
    link = f'<span class="go">{go}{icon("chevron-right", "i-s")}</span>' if go is not None else ""
    return f'<div class="group">{title}{link}</div>'


def pager(cur, total):
    p = "" if cur > 1 else " off"
    n = "" if cur < total else " off"
    return (f'<div class="pager"><div class="iconbtn{p}">{icon("prev")}</div>'
            f'<div class="mid">Page {cur} of {total}</div><div class="iconbtn{n}">{icon("next")}</div></div>')


def homebar():
    return (f'<div class="homebar"><div class="set">{icon("gear")}<span>Settings</span></div>'
            f'<div class="iconbtn">{icon("more")}</div></div>')


def rows(*items):
    return '<div class="rows">' + "".join(items) + "</div>"


def row(label, lead=None, value=None, chev=True, sub=None, kind="", trail=None, cls=""):
    """The one row. kind: "" (96), "tall" (120), "book" (108), "x3" (150).
    lead: an icon name, or ready HTML (thumbnail, check slot). sub: one line or a list of lines."""
    if lead is not None:
        lead = lead if lead.startswith("<") or lead == "" else icon(lead)
        lead = f'<div class="lead">{lead}</div>'
    else:
        lead = ""
    if sub is not None:
        subs = sub if isinstance(sub, list) else [sub]
        mid = (f'<div class="stack"><div class="t">{label}</div>'
               + "".join(f'<div class="sub">{s}</div>' for s in subs) + "</div>")
    else:
        mid = f'<div class="label">{label}</div>'
    v = f'<div class="value">{value}</div>' if value else ""
    tr = f'<div class="trail">{trail}</div>' if trail else ""
    c = icon("chevron-right") if chev and not trail else ""
    classes = " ".join(x for x in ("row", kind, cls) if x)
    return f'<div class="{classes}">{lead}{mid}{v}{tr}{c}</div>'


def pick_rows(items, on):
    """A pick-one list: a check slot on every row, the chosen one checked and bold."""
    return "".join(row(it, lead=icon("check") if it == on else "", chev=False, cls="b" if it == on else "")
                   for it in items)


def setting(label, control):
    """A settings row with an in-row control (button group or toggle)."""
    return f'<div class="row set"><div class="label">{label}</div><div class="ctl">{control}</div></div>'


def step_row(label, value, on=False):
    """A stepped number. A tap on the row puts - and + around its value, on one row at a time."""
    if not on:
        return row(label, value=value, chev=False)
    return (f'<div class="row step"><div class="label">{label}</div><div class="iconbtn">{icon("minus")}</div>'
            f'<div class="value">{value}</div><div class="iconbtn">{icon("plus")}</div></div>')


def seg(options, on):
    """Button group: at most 3 options, in 3 even columns (right-aligned)."""
    assert len(options) <= 3, "more than 3 options: use a Value > row"
    return f'<div class="seg n{len(options)}">' + "".join(
        f'<div class="{"on" if o == on else ""}">{o}</div>' for o in options) + "</div>"


def toggle(on):
    return f'<div class="toggle{" on" if on else ""}"><div class="sw"></div></div>'


def tabs(options, on):
    return '<div class="tabs-u">' + "".join(f'<div class="{"on" if o == on else ""}">{o}</div>' for o in options) + "</div>"


def bottom_tabs(options, on):
    """A settings screen's tabs, where a list's pager goes. Never with a pager: every tab fits one page."""
    return '<div class="tabs-b">' + "".join(f'<div class="{"on" if o == on else ""}">{o}</div>' for o in options) + "</div>"


def btn(text, primary=False, ic=None, full=False, cls=""):
    classes = " ".join(x for x in ("btn", "primary" if primary else "", "full" if full else "", cls) if x)
    return f'<div class="{classes}">{icon(ic) if ic else ""}{text}</div>'


def actions(*buttons, col=False, page=False):
    cls = " ".join(x for x in ("actions", "col" if col else "", "page" if page else "") if x)
    return f'<div class="{cls}">' + "".join(buttons) + "</div>"


def progress(pct):
    return f'<div class="progress"><i style="width:{pct}%"></i></div>'


def status(word, check=False):
    return f'<span class="status">{icon("check", "i-s") if check else ""}{word}</span>'


def book_status(p):
    return status("Done", True) if p == "done" else status("New" if p == "new" else p)


def kv(pairs):
    return '<div class="kv">' + "".join(f"<div><span>{k}</span><span>{v}</span></div>" for k, v in pairs) + "</div>"


def stat(n, k, big=False):
    return f'<div class="stat{" big" if big else ""}"><div class="n">{n}</div><div class="cap">{k}</div></div>'


def empty(ic, title, text, button=None):
    b = button or ""
    return f'<div class="empty">{icon(ic, "i-xl")}<h2>{title}</h2><p>{text}</p>{b}</div>'


def note(text, foot=False, center=False):
    cls = " ".join(x for x in ("note", "foot" if foot else "", "center" if center else "") if x)
    return f'<div class="{cls}">{text}</div>'


def dialog(title, text, *buttons, above_menu=False, title_icon=None):
    ti = icon(title_icon) if title_icon else ""
    return (f'<div class="dialog{" above-menu" if above_menu else ""}"><h2>{ti}{title}</h2><p>{text}</p>'
            f'{actions(*buttons)}</div>')


def toast(ic, text):
    return f'<div class="toast">{icon(ic)}{text}</div>'


def menu(items, on, left, top, width):
    return f'<div class="menu" style="left:{left}px;top:{top}px;width:{width}px">{pick_rows(items, on)}</div>'


def field(text, lead=None, caret=True):
    l = icon(lead) if lead else ""
    c = '<span class="caret"></span>' if caret else ""
    return f'<div class="field">{l}<span>{text}{c}</span></div>'


def slider(pct):
    return (f'<div class="slider"><div class="iconbtn">{icon("minus", "i-s")}</div>'
            f'<div class="track"><b style="width:{pct}%"></b></div><div class="iconbtn">{icon("plus", "i-s")}</div></div>')


def preview(text, cls=""):
    return f'<div class="preview{" " + cls if cls else ""}">{text}</div>'


def screen(*parts, css=""):
    style = f"<style>{css}</style>" if css else ""
    return style + "".join(parts)


# ================================================================ content
SAMPLE = ("It is a truth universally ac&shy;knowl&shy;edged, that a single man in pos&shy;ses&shy;sion of a good "
          "fortune, must be in want of a wife. Tiếng Việt có dấu: ệ, ẫ, ở, ựa.")

PRIDE = """<h3>Chapter 1</h3>
<p class="first">It is a truth uni&shy;ver&shy;sal&shy;ly ac&shy;knowl&shy;edged, that a single man in pos&shy;ses&shy;sion of a good fortune, must be in want of a wife.</p>
<p>However little known the feel&shy;ings or views of such a man may be on his first entering a neigh&shy;bour&shy;hood, this truth is so well fixed in the minds of the sur&shy;round&shy;ing fam&shy;i&shy;lies, that he is con&shy;sid&shy;ered the right&shy;ful prop&shy;er&shy;ty of some one or other of their daugh&shy;ters.</p>
<p>“My dear Mr. Bennet,” said his lady to him one day, “have you heard that Neth&shy;er&shy;field Park is let at last?”</p>
<p>Mr. Bennet replied that he had not.</p>
<p lang="vi">Tiếng Việt có dấu: ệ, ẫ, ở, ựa. Sáng hôm ấy trời se lạnh, sương còn đọng trên tán bàng trước hiên. Cô ngồi bên cửa sổ, mở cuốn sách cũ và đọc tiếp từ trang đã gấp mép, nghe tiếng rao quà sớm vọng lại từ đầu ngõ.</p>
<p>“But it is,” returned she; “for Mrs. Long has just been here, and she told me all about it.”</p>
<p>Mr. Bennet made no answer.</p>
<p>“Do you not want to know who has taken it?” cried his wife im&shy;pa&shy;tient&shy;ly.</p>
<p>“You want to tell me, and I have no ob&shy;jec&shy;tion to hearing it.”</p>
<p>This was in&shy;vi&shy;ta&shy;tion enough.</p>"""


def sbar_bottom():
    return (f'<div class="sbar bottom"><div class="sl">Chapter 1</div><div class="sc">3/14</div>'
            f'<div class="sr">1% · {icon("battery")} 82%</div></div>')


def reader(extra="", ruled=False, bars=True):
    top = '<div class="sbar top"><div class="sl">Pride and Prejudice</div><div class="sr">14:32</div></div>' if bars else ""
    bot = sbar_bottom() if bars else ""
    return f'<div class="read{" ruled" if ruled else ""}"><div class="body" lang="en">{PRIDE}</div>{top}{bot}</div>{extra}'


def heat_level(minutes):
    """Minutes read in a day to a panel gray: none is white, more reading is darker."""
    if minutes is None:
        return None
    for limit, g in ((0, "g15"), (14, "g12"), (29, "g9"), (59, "g6")):
        if minutes <= limit:
            return g
    return "g3"


def heatmap(weeks=18, seed=7):
    """Minutes per day, 18 weeks. Grays are fine: drawn once with home, never changed by a tap."""
    rnd = random.Random(seed)
    this_week = [42, 18, 35, 20, 51, 24, None]  # Mon to Sun; today is Saturday
    cols = []
    for wk in range(weeks):
        cells = []
        for d in range(7):
            if wk == weeks - 1:
                m = this_week[d]
            elif wk == weeks - 2 and d == 6:
                m = 12  # last Sunday read, so the streak is 6 days
            else:
                m = 0 if rnd.random() < 0.28 else rnd.choice([8, 20, 25, 40, 45, 75])
            g = heat_level(m)
            cells.append(f'<i style="background:{"transparent" if g is None else f"var(--{g})"}"></i>')
        cols.append(f'<div>{"".join(cells)}</div>')
    sw = "".join(f'<i style="background:var(--{g})"></i>' for g in ("g15", "g12", "g9", "g6", "g3"))
    return f'<div class="heat"><div class="hm">{"".join(cols)}</div><div class="legend">Less {sw} More</div></div>'


def recent_covers(books):
    return "".join(cover(x, "m") for x in books) + '<div class="more-tile"><b>+210</b><span>more</span></div>'


# ================================================================ 00 controls
@page("00-controls.html", "Controls")
def controls():
    return screen(strip(), header("Controls", back=False), tabs(["Installed", "Get fonts"], "Installed"),
                  rows(row("Font", value="Literata"), row("Size", value="32 px"),
                       setting("Text size", seg(["S", "M", "L"], "M")),
                       setting("Hyphenation", toggle(True)), setting("Separators", toggle(False))),
                  f'<div class="form">{field("hoa-sen-2024")}</div>',
                  actions(btn("Cancel"), btn("Delete", primary=True), page=True))


# ================================================================ 01 lock, 02 boot
def lock_book_body(fit):
    b = BOOKS[0]
    art = cover(b, "lock-fit" if fit else "lock")
    return screen(f'<div class="lk">{art}</div>'
                  '<div class="lkinfo"><span class="pct">38%</span><span class="ch">Chapter 22</span><span class="pg">12/30</span></div>',
                  css="""
.lk { position: absolute; inset: 0; background: var(--g2); display: flex; align-items: center; }
.lkinfo { position: absolute; left: 56px; right: 56px; bottom: 64px; background: rgba(238,238,238,.86);
  backdrop-filter: blur(12px); border: 1px solid var(--g8); border-radius: var(--radius); padding: 18px 28px;
  display: flex; align-items: baseline; gap: 20px; color: var(--g0); }
.lkinfo .pct, .lkinfo .pg { font-size: var(--fs-s); }
.lkinfo .ch { flex: 1; min-width: 0; font-size: var(--fs-l); font-weight: 600; text-align: center;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }""")


@page("01-lock-book.html", "Lock screen, current book (crop)")
def lock_book():
    return lock_book_body(False)


@page("01-lock-book-fit.html", "Lock screen, current book (fit)")
def lock_book_fit():
    return lock_book_body(True)


@page("01-lock-image.html", "Lock screen, user image (placeholder)")
def lock_image():
    return '<div class="placeholder"><h2>User image</h2><p>Placeholder. Design to be decided. Shows a picture from /.kinda/sleep/.</p></div>'


@page("01-lock-art.html", "Lock screen, built-in art (placeholder)")
def lock_art():
    return '<div class="placeholder"><h2>Built-in art</h2><p>Placeholder. Artwork to be decided.</p></div>'


KINDA_MARK = """<svg class="mark" viewBox="0 0 120 120" xmlns="http://www.w3.org/2000/svg">
<rect x="10" y="10" width="100" height="100" rx="22" fill="#000"/>
<path d="M30 40 H90 M30 60 H90 M30 80 H70" stroke="#fff" stroke-width="7" stroke-linecap="round"/></svg>"""


@page("02-boot.html", "Boot")
def boot():
    return screen(f'<div class="boot">{KINDA_MARK}<div class="word">Kinda</div></div>', css="""
.boot { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 28px; }
.boot .mark { width: 160px; height: 160px; }
.boot .word { font-family: var(--font-read); font-size: 56px; }""")


# ================================================================ 03 home
HOME_CSS = """
.cont { display: flex; gap: 32px; padding: 24px 32px 8px; flex: none; }
.cont .meta { flex: 1; display: flex; flex-direction: column; gap: 8px; min-width: 0; }
.cont .t { font-size: var(--fs-l); font-weight: 600; line-height: 1.15; }
.cont .a { font-size: var(--fs-s); }
.cont .spacer { flex: 1; }
.recent { display: flex; gap: 24px; padding: 0 32px; flex: none; }
.hero-empty { height: 560px; display: flex; flex: none; }
"""


@page("03-home.html", "Home")
def home():
    b = BOOKS[0]
    return screen(strip(), f"""<div class="cont">{cover(b, "l")}
  <div class="meta"><div class="s">Continue reading</div><div class="t">{b[0]}</div><div class="a">{b[1]}</div>
    <div class="spacer"></div><div class="s">Chapter 22 of 61</div>{progress(38)}<div class="s">38% · 3 h 12 min left</div></div></div>""",
                  group("Reading, last 18 weeks", go=""), heatmap(),
                  group("Library", go=""), f'<div class="recent">{recent_covers(BOOKS[1:5])}</div>',
                  homebar(), css=HOME_CSS)


@page("03-files.html", "Files")
def files():
    return screen(strip(), header("Files"),
                  rows(row("File browser", "folder", sub="Every file and folder on the SD card", kind="tall"),
                       row("USB drive", "transfer", sub="Open the SD card on a computer", kind="tall")))


@page("03-home-no-book.html", "Home, nothing read yet")
def home_no_book():
    return screen(strip(), '<div class="hero-empty">',
                  empty("book", "Pick a book to start", "Your progress and reading time show up here once you open one.",
                        btn("Open library", primary=True)), "</div>",
                  group("Library", go=""), f'<div class="recent">{recent_covers(BOOKS[5:9])}</div>',
                  homebar(), css=HOME_CSS)


# ================================================================ 04 library
def lib_header(view="list"):
    return header("Library", actions=("search", "grid" if view == "list" else "list"))


def lib_filters(count="214 books", open_=None):
    def sel(text, key):
        return f'<div class="select{" inv" if open_ == key else ""}">{text}{icon("chevron-down", "i-s")}</div>'
    return f'<div class="filters">{sel("All folders", "folder")}{sel("Recent", "sort")}<div class="count">{count}</div></div>'


def book_rows(books):
    return rows(*(row(b[0], lead=cover(b, "s", text=False), sub=b[1], kind="book", trail=book_status(b[3]))
                  for b in books))


def library(*extra, count="214 books", open_=None, books=8, strip_=None):
    return screen(strip_ or strip(), lib_header(), lib_filters(count, open_), book_rows(BOOKS[:books]), pager(1, 27), *extra)


@page("04-library-list.html", "Library, list")
def library_list():
    return library()


@page("04-library-grid.html", "Library, cover grid")
def library_grid():
    def label(p):
        return {"done": "Done", "new": "New"}.get(p, p)
    tiles = "".join(f'<div class="tile">{cover(b, "grid")}<div class="tile-t">{b[0]}</div><div class="tile-s">{label(b[3])}</div></div>'
                    for b in BOOKS[:6])
    return screen(strip(), lib_header("grid"), lib_filters(), f'<div class="grid">{tiles}</div>', pager(1, 36), css="""
.grid { display: grid; grid-template-columns: repeat(3, 184px); justify-content: space-between; row-gap: 28px; padding: 16px 32px 0; }
.tile .tile-t { font-size: var(--fs-xs); margin-top: 10px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-weight: 600; }
.tile .tile-s { font-size: var(--fs-xs); }""")


@page("04-library-sort.html", "Library, sort menu open")
def library_sort():
    return library(menu(["Recent", "Title", "Author"], "Recent", 250, 236, 340), open_="sort")


@page("04-library-folders.html", "Library, folder filter open")
def library_folders():
    return library(menu(["All folders", "Novels", "Classics", "Tiếng Việt", "Non-fiction", "Downloads"], "All folders", 30, 236, 400),
                   open_="folder")


@page("04-library-empty.html", "Library, no books")
def library_empty():
    return screen(strip(), header("Library"),
                  empty("book", "No books yet", "Copy .epub or .txt files to the SD card, or send them over Wi-Fi.",
                        btn("File transfer", primary=True, ic="transfer")))


@page("04-library-no-sd.html", "Library, no SD card")
def library_no_sd():
    return screen(strip(), header("Library"),
                  empty("sd", "No SD card", "Insert a microSD card with your books on it. Kinda reads .epub and .txt files."))


@page("04-library-indexing.html", "Library, indexing")
def library_indexing():
    return screen(strip(), lib_header(), lib_filters("Indexing"), book_rows(BOOKS[:4]),
                  f'<div class="idx"><div class="s">Reading the SD card: 96 of 214 books</div>{progress(45)}'
                  '<div class="xs">You can open a book while this runs.</div></div>',
                  css=".idx { padding: 40px 32px; display: flex; flex-direction: column; gap: 14px; }")


# ================================================================ 05 book details
DETAILS_CSS = """
.bd { display: flex; gap: 32px; padding: 32px; flex: none; }
.bd .meta { flex: 1; display: flex; flex-direction: column; gap: 8px; min-width: 0; }
.bd .t { font-size: var(--fs-l); font-weight: 600; line-height: 1.15; }
.bd .a { font-size: var(--fs-m); }
.bd .spacer { flex: 1; }
"""


def details(*extra):
    b = BOOKS[0]
    return screen(strip(), header("Book details"),
                  f'<div class="bd">{cover(b, "l")}<div class="meta"><div class="t">{b[0]}</div><div class="a">{b[1]}</div>'
                  f'<div class="spacer"></div>{progress(38)}<div class="s">38% · Chapter 22 of 61</div></div></div>',
                  kv([("Last read", "Today, 14:05"), ("Format", "EPUB · 612 KB"), ("Folder", "Classics"), ("Time read", "5 h 40 min")]),
                  actions(btn("Continue reading", primary=True), actions(btn("Mark finished", ic="check"), btn("Mark unread")),
                          btn("Delete book", ic="trash"), col=True, page=True),
                  *extra, css=DETAILS_CSS)


@page("05-book-details.html", "Book details")
def book_details():
    return details()


@page("05-book-details-delete.html", "Book details, delete confirm")
def book_delete():
    return details(dialog("Delete this book?", '"Pride and Prejudice" and its reading progress will be removed from the SD card. Reading stats stay.',
                          btn("Cancel"), btn("Delete", primary=True)))


# ================================================================ 06 reader, 07 reader menu
@page("06-reader-page.html", "Reader page")
def reader_page():
    return reader()


@page("06-reader-ruled.html", "Reader page, Ruled Lines on")
def reader_ruled():
    return reader(ruled=True)


@page("06-reader-statusbar-hidden.html", "Reader page, status bar hidden")
def reader_bare():
    return reader(bars=False)


def reader_menu_bars(active=None):
    # Icon only: a small fixed set. Light is not here; it lives in the pull-down.
    tools = [("toc", "Contents"), ("type", "Type"), ("goto", "Go to"), ("ruled", "Lines"), ("statusbar", "Status")]
    t = "".join(f'<div class="tool{" inv" if n == active else ""}">{icon(i, "i-l")}</div>' for i, n in tools)
    return (f'<div class="rtop"><div class="iconbtn">{icon("back")}</div><div class="tt"><div class="b">Pride and Prejudice</div>'
            f'<div class="s">Chapter 1</div></div><div class="iconbtn">{icon("book")}</div></div><div class="rbot">{t}</div>')


@page("07-reader-menu.html", "Reader menu")
def reader_menu():
    return reader(reader_menu_bars())


@page("07-reader-goto.html", "Reader menu, go to")
def reader_goto():
    steps = (f'<div class="steps">{btn("−10")}{btn("−1")}{field("38%", caret=False)}{btn("+1")}{btn("+10")}</div>')
    panel = (f'<div class="dialog above-menu"><h2>Go to</h2>{tabs(["Percent", "Chapter"], "Percent")}{steps}'
             f'<p class="s">38% is in chapter 22 of 61</p>{actions(btn("Cancel"), btn("Go", primary=True))}</div>')
    return reader(reader_menu_bars("Go to") + panel)


# ================================================================ 08 contents
@page("08-toc.html", "Table of contents")
def toc():
    items = [(0, "Volume I", "")] + [(1, f"Chapter {n}", p) for n, p in
                                     zip(range(1, 10), ["0%", "1%", "2%", "4%", "5%", "6%", "8%", "10%", "11%"])]
    rs = []
    for lvl, name, pct in items:
        cur = name == "Chapter 1"
        cls = " ".join(x for x in ("l1" if lvl else "b", "current" if cur else "") if x)
        rs.append(row(name, value=("Reading · " if cur else "") + pct if pct else None, chev=False, cls=cls))
    return screen(strip(), header("Contents"), rows(*rs), pager(1, 7))


# ================================================================ 09 typography
TYPOGRAPHY_TABS = ["Style", "Layout", "Features"]


@page("09-typography.html", "Typography, Style tab")
def typography():
    return screen(strip(), header("Typography"), preview(SAMPLE, "short"),
                  rows(row("Font", value="Literata"), step_row("Size", "32 px", on=True), step_row("Line spacing", "1.5"),
                       step_row("Text weight", "0 px"), setting("Anti-aliasing", toggle(True)),
                       step_row("Text darkness", "50%")),
                  bottom_tabs(TYPOGRAPHY_TABS, "Style"))


@page("09-typography-2.html", "Typography, Layout tab")
def typography2():
    return screen(strip(), header("Typography"), preview(SAMPLE, "short"),
                  rows(setting("Alignment", seg(["Left", "Justified"], "Justified")), step_row("Paragraph spacing", "0 lines"),
                       step_row("First-line indent", "1.4 em"),
                       step_row("Top margin", "52 px"), step_row("Bottom margin", "56 px"),
                       step_row("Left margin", "40 px", on=True), step_row("Right margin", "40 px")),
                  bottom_tabs(TYPOGRAPHY_TABS, "Layout"))


@page("09-typography-3.html", "Typography, Features tab")
def typography3():
    return screen(strip(), header("Typography"), preview(SAMPLE, "short"),
                  rows(setting("Hyphenation", toggle(True)), setting("Book fonts", toggle(False)),
                       setting("Focus reading", toggle(False)), row("Ruled Lines"),
                       setting("Hinting", seg(["Off", "Light", "Full"], "Light"))),
                  bottom_tabs(TYPOGRAPHY_TABS, "Features"))


# ================================================================ 10 status bar, 11 ruled lines
SB_RIGHT = f'<div class="sr">38% · {icon("battery")} 82%</div>'


def sb_preview(right=None):
    """Sample text between the two bars, as the engine renders them. right: the bottom right slot, if not the default."""
    top = '<div class="sbar"><div class="sl">Pride and Prejudice</div><div class="sr">14:32</div></div>'
    return preview(top + '<div>…must be in want of a wife. However little known the feelings or views of such a man may be</div>'
                   + f'<div class="sbar"><div class="sl">Chapter 22</div><div class="sc">3/14</div>{right or SB_RIGHT}</div>')


def bar_rows(size, left, center, right):
    return rows(setting("Show", toggle(True)), setting("Text size", seg(["S", "M", "L"], size)), setting("Separators", toggle(False)),
                row("Left", value=left), row("Center", value=center), row("Right", value=right))


# The bottom right slot with a progress bar moved to its front, with its track on.
SB_PROGRESS = f'<div class="sr fill"><div class="pbar"><i style="width:38%"></i></div><span>38% · {icon("battery")} 82%</span></div>'


@page("10-statusbar.html", "Status bar settings, top bar")
def statusbar():
    return screen(strip(), header("Status bar"), sb_preview(),
                  bar_rows("M", "Book title", "None", "Clock"), bottom_tabs(["Top bar", "Bottom bar"], "Top bar"))


@page("10-statusbar-2.html", "Status bar settings, bottom bar")
def statusbar2():
    return screen(strip(), header("Status bar"), sb_preview(),
                  bar_rows("M", "Chapter title", "Page in chapter", "Book %, Battery icon and %"), bottom_tabs(["Top bar", "Bottom bar"], "Bottom bar"))


@page("10-statusbar-slot.html", "Status bar, a slot's items in order")
def statusbar_slot():
    return screen(strip(), header("Bottom right"), sb_preview(),
                  rows(row("Book %"), row("Battery icon and %"), row("Add item", lead="plus", chev=False)))


@page("10-statusbar-add.html", "Status bar, add an item to a slot")
def statusbar_add():
    items = ["Clock", "Date", "Battery icon", "Battery %", "Book title", "Chapter title", "Page in chapter", "Page in book",
             "Chapter %", "Time left in chapter"]
    return screen(strip(), header("Add item"), rows(*(row(it, chev=False) for it in items)), pager(1, 2))


@page("10-statusbar-item.html", "Status bar, one item of a slot")
def statusbar_item():
    return screen(strip(), header("Progress bar"), sb_preview(SB_PROGRESS),
                  rows(setting("Thickness", seg(["Thin", "Normal", "Thick"], "Normal")), setting("Track", toggle(True)),
                       row("Max width", value="100%"),
                       row("Move left", value="Already first", chev=False), row("Move right", chev=False), row("Remove", chev=False)),
                  note("The track shows the unread part of the bar in gray.", foot=True))


@page("10-statusbar-width.html", "Status bar, a progress bar's max width")
def statusbar_width():
    return screen(strip(), header("Max width"), rows(pick_rows(["50%", "60%", "70%", "80%", "90%", "100%"], "100%")),
                  note("The widest the bar gets, as a share of its slot.", foot=True))


@page("11-ruled-lines.html", "Ruled Lines settings")
def ruled():
    return screen(strip(), header("Ruled Lines"),
                  preview('<div class="txt">It is a truth universally acknowledged, that a single man in possession of a good fortune, must be in want of a wife.</div>', "ruled"),
                  rows(setting("Ruled Lines", toggle(True)), setting("Style", seg(["Solid", "Dashed", "Dotted"], "Dashed")),
                       setting("Thickness", seg(["1 px", "2 px", "3 px"], "2 px")),
                       setting("Darkness", seg(["Black", "Dark", "Light"], "Black")), setting("Fill to bottom", toggle(True))))


# ================================================================ 12 reading stats
@page("12-stats.html", "Reading stats")
def stats():
    days = [("M", 42), ("T", 18), ("W", 35), ("T", 20), ("F", 51), ("S", 24), ("S", 0)]  # sums to 3 h 10 min
    bars = "".join(f'<div class="bc"><span class="xs">{v or ""}</span><i style="height:{v * 3}px"></i><span class="xs">{d}</span></div>'
                   for d, v in days)
    return screen(strip(), header("Reading stats"),
                  f'<div class="pair">{stat("24 min", "today", big=True)}{stat("31", "pages today", big=True)}</div>',
                  f'<div class="goal"><div class="s">Daily goal: 24 of 30 min</div>{progress(80)}</div>',
                  group("This week, minutes per day (total 3 h 10 min)"),
                  f'<div class="bars">{bars}<div class="goalline"><span class="xs">30</span></div></div>',
                  group("Totals"),
                  f'<div class="tot">{stat("96 h", "read in total")}{stat("23", "books finished")}'
                  f'{stat("6 days", "current streak")}{stat("18", "active days this month")}</div>',
                  pager(1, 2), css="""
.pair { display: flex; padding: 24px 32px 0; flex: none; } .pair > * { flex: 1; }
.goal { padding: 20px 32px 8px; display: flex; flex-direction: column; gap: 12px; flex: none; }
.bars { position: relative; height: 250px; display: flex; align-items: flex-end; justify-content: space-between; padding: 0 32px 0 80px; flex: none; }
.bc { width: 52px; display: flex; flex-direction: column; align-items: center; gap: 6px; }
.bc i { width: 52px; background: #000; display: block; border-radius: 4px 4px 0 0; }
.goalline { position: absolute; left: 32px; right: 32px; bottom: 124px; height: 1px; background: var(--divider); }
.goalline span { position: absolute; left: 0; top: -14px; }
.tot { display: grid; grid-template-columns: 1fr 1fr; gap: 20px; padding: 16px 32px 0; flex: none; }""")


@page("12-stats-books.html", "Reading stats, per book")
def stats_books():
    data = [(BOOKS[0], "5 h 40 min · 14 sessions", "62 pages/h · 3 h 12 min left"),
            (BOOKS[1], "4 h 05 min · 11 sessions", "48 pages/h · 1 h 30 min left"),
            (BOOKS[2], "1 h 10 min · 3 sessions", "55 pages/h · 9 h left"),
            (BOOKS[3], "6 h 20 min · 17 sessions", "58 pages/h · Finished")]
    return screen(strip(), header("Reading stats"), group("Per book"),
                  rows(*(row(f'<b>{b[0]}</b>', lead=cover(b, "s", text=False), sub=[l1, l2], kind="x3", chev=False)
                         for b, l1, l2 in data)),
                  pager(2, 2))


# ================================================================ 13 settings
@page("13-settings.html", "Settings")
def settings():
    items = [("Display", "Refresh every 8 pages, darkness 70%"), ("Reader defaults", "Literata 32 px, justified"),
             ("Controls", "Tap zones, keys, HOME hold"), ("Power", "Sleep after 10 min, lock shows book"),
             ("Wi-Fi", "Connected to home-5G"), ("Fonts", "4 installed"), ("File transfer", "Send books from a browser"),
             ("About", "Kinda 0.3.0, battery 82%")]
    return screen(strip(), header("Settings"), rows(*(row(t, sub=s, kind="tall") for t, s in items)))


@page("13-settings-display.html", "Settings, display")
def settings_display():
    return screen(strip(), header("Display"),
                  rows(row("Full refresh every", value="8 pages"), row("Page turns", value="Standard", chev=False), row("Default text darkness", value="70%"),
                       row("Date and time", value="14:32")),
                  note("A full refresh flashes the screen once and clears ghosting.", foot=True))


@page("13-settings-datetime.html", "Settings, date and time")
def settings_datetime():
    def part(label, value, tens=False):
        ten = lambda t: f'<div class="s">{t if tens else ""}</div>'
        return (f'<div class="part"><div class="name">{label}</div>{ten("-10")}{icon("minus")}<div>{value}</div>'
                f'{icon("plus")}{ten("+10")}</div>')
    return screen(strip(), header("Date and time"), '<div class="when">Tue 22 Dec 2026, 14:32</div>',
                  part("Year", "2026"), part("Month", "Dec"), part("Day", "22", True), part("Hour", "14"), part("Minute", "32", True),
                  f'<div class="set-clock">{btn("Set", primary=True, full=True)}</div>',
                  note("The clock changes when you tap Set, and starts at 0 seconds.", foot=True),
                  css="""
.when { padding: 32px 0 24px; text-align: center; font-size: var(--fs-l); font-weight: var(--fw-bold); flex: none; }
.part { height: 96px; padding: 0 var(--margin); display: grid; grid-template-columns: 1fr 96px 96px 100px 96px 96px; align-items: center; justify-items: center; flex: none; }
.part .name { justify-self: start; }
.set-clock { padding: 50px var(--margin) 0; flex: none; }""")


CONTROL_TABS = ["Touch", "Keys"]
HOLD_NOTE = "A button with a hold acts when you let go of it, not when you press it."


@page("13-settings-controls.html", "Controls, Touch tab")
def settings_controls():
    return screen(strip(), header("Controls"),
                  '<div class="zones"><div>Previous page</div><div class="zm">Menu</div><div>Next page</div></div>',
                  rows(row("Layout", value="3 areas"), row("Left tap", value="Previous page"), row("Left hold", value="Nothing"),
                       row("Middle hold", value="Nothing"), row("Right tap", value="Next page"), row("Right hold", value="Nothing")),
                  bottom_tabs(CONTROL_TABS, "Touch"),
                  css="""
.zones { margin: 12px auto; width: 300px; height: 300px; border: 2px solid var(--stroke); border-radius: var(--radius); display: flex; flex: none; }
.zones > div { flex: 1; padding: 0 6px; display: flex; align-items: center; justify-content: center; text-align: center; font-size: 20px; }
.zones .zm { background: var(--divider-v) left / 1px 100% no-repeat, var(--divider-v) right / 1px 100% no-repeat; }""")


def key_row(name, press=None, hold=None):
    """A key's row: its press, then its hold on a second line. An action that isn't set is left out; a dash if neither is."""
    lines = ([press] if press else []) + ([f"Hold: {hold}"] if hold else [])
    return row(name, value="<br>".join(lines) or "–", kind="tall")


@page("13-settings-controls-2.html", "Controls, Keys tab")
def settings_controls2():
    return screen(strip(), header("Controls"),
                  rows(key_row("PREV", "Previous page"), key_row("NEXT", "Next page", "Next chapter"),
                       key_row("Volume up", "Previous page"), key_row("Volume down", hold="Reader menu"),
                       key_row("BOOT"), key_row("HOME", "Home", "Frontlight"), key_row("POWER", hold="Sleep")),
                  bottom_tabs(CONTROL_TABS, "Keys"))


@page("13-settings-controls-key.html", "Controls, one key's press and hold")
def settings_controls_key():
    return screen(strip(), header("NEXT"), rows(row("Press", value="Next page"), row("Hold", value="Next chapter")),
                  note(HOLD_NOTE, foot=True))


@page("13-settings-key.html", "Setting screen: pick one value")
def settings_key():
    return screen(strip(), header("PREV press"),
                  rows(pick_rows(["Previous page", "Next page", "Previous chapter", "Next chapter", "Nothing"], "Previous page")))


@page("13-settings-power.html", "Settings, power")
def settings_power():
    return screen(strip(), header("Power"),
                  rows(row("Sleep after", value="10 min"), setting("Lock screen shows", seg(["Book", "Image", "Art"], "Book")),
                       setting("Book cover", seg(["Crop", "Fit"], "Crop"))),
                  note("If the book is finished or has no cover, Kinda shows a random image from /.kinda/sleep/, then the built-in art.", foot=True))


@page("13-settings-about.html", "Settings, about")
def settings_about():
    return screen(strip(), header("About"),
                  kv([("Firmware", "Kinda 0.3.0 (a1b2c3d)"), ("Battery", "82%, not charging"),
                      ("Device", "Metalio E-Ink 4 Plus"), ("Wi-Fi address", "192.168.1.23")]),
                  group("Storage"), f'<div class="stor">{progress(31)}<div class="s">9.8 GB used, 21.9 GB free</div></div>',
                  css=".stor { padding: 8px 32px; display: flex; flex-direction: column; gap: 10px; flex: none; }")


# ================================================================ 14 fonts
FONT_LINK = '<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Bitter&family=EB+Garamond&family=Noto+Serif&family=Merriweather&family=Source+Serif+4&display=block">'


def font_row(name, meta, trail=None):
    sample = f'<div class="sample" style="font-family:\'{name}\'">Tiếng Việt, the quick fox</div>'
    return row(f'<b>{name}</b>', sub=[f'<span class="xs">{meta}</span>', sample], kind="x3", chev=False, trail=trail)


def fonts_screen(tab, *items, wifi=True):
    return FONT_LINK + screen(strip(wifi=wifi), header("Fonts"), tabs(["Installed", "Get fonts"], tab), *items)


GET = btn("Get", ic="download")
INSTALLED = status("Installed", True)


@page("14-fonts.html", "Fonts, installed")
def fonts():
    trash = f'<div class="iconbtn">{icon("trash")}</div>'
    return fonts_screen("Installed", rows(font_row("Literata", "Default · 4 styles · 1.9 MB"), font_row("Bitter", "2 styles · 0.6 MB", trash),
                                          font_row("EB Garamond", "3 styles · 1.4 MB", trash), font_row("Inter", "UI font · 2 styles · 0.8 MB")),
                        pager(1, 1))


@page("14-fonts-get.html", "Fonts, get fonts with a download running")
def fonts_get():
    dl = f'{progress(45)}<span class="xs">45%</span>'
    return fonts_screen("Get fonts", rows(font_row("Merriweather", "4 styles · 2.1 MB", dl), font_row("Noto Serif", "4 styles · 3.2 MB", GET),
                                          font_row("Source Serif 4", "4 styles · 2.6 MB", GET), font_row("Bitter", "2 styles · 0.6 MB", INSTALLED),
                                          font_row("EB Garamond", "3 styles · 1.4 MB", INSTALLED)),
                        pager(1, 3))


@page("14-fonts-offline.html", "Fonts, offline")
def fonts_offline():
    return fonts_screen("Get fonts", empty("wifi-off", "No Wi-Fi", "Connect to Wi-Fi to see the font list.",
                                           btn("Wi-Fi settings", primary=True)), wifi=False)


@page("14-fonts-failed.html", "Fonts, download failed")
def fonts_failed():
    return fonts_screen("Get fonts", rows(font_row("Merriweather", "Download failed", btn("Retry")),
                                          font_row("Noto Serif", "4 styles · 3.2 MB", GET), font_row("Source Serif 4", "4 styles · 2.6 MB", GET)),
                        pager(1, 3), toast("alert", "Merriweather didn&#39;t download: the connection dropped."))


# ================================================================ 15 Wi-Fi, 16 keyboard
def net(name, sig, locked=True, sub=None):
    """A network row: name (and status), then lock and signal icons."""
    trail = (icon("lock", "i-s") if locked else "") + icon("signal-" + str(sig))
    mid = (f'<div class="stack"><div class="t"><b>{name}</b></div><div class="sub">{sub}</div></div>' if sub
           else f'<div class="label">{name}</div>')
    return f'<div class="row">{mid}{trail}</div>'


@page("15-wifi.html", "Wi-Fi networks")
def wifi():
    return screen(strip(), header("Wi-Fi"), rows(setting("Wi-Fi", toggle(True))),
                  group("Connected"), rows(net("home-5G", 3, sub="Connected · 192.168.1.23")),
                  group("Other networks"),
                  rows(net("cafe-guest", 2, locked=False), net("Nhà Lan", 2), net("TP-LINK_4F21", 1), net("office", 1)),
                  pager(1, 2))


@page("15-wifi-network.html", "Wi-Fi, connected network")
def wifi_network():
    return screen(strip(), header("home-5G"),
                  kv([("Status", "Connected"), ("Signal", "Strong"), ("Security", "WPA2"), ("Address", "192.168.1.23")]),
                  actions(btn("Disconnect"), btn("Forget network", ic="trash"), col=True, page=True))


def keyboard(mode="lower", pressed=None, done="Done"):
    if mode == "symbols":
        r = ["1234567890", "@#$%&*-+()", "!?'\":;,"]
        third_left = '<div class="k w f">=\\&lt;</div>'
        mode_key = "abc"
    else:
        r = ["qwertyuiop", "asdfghjkl", "zxcvbnm"]
        if mode == "upper":
            r = [x.upper() for x in r]
        third_left = f'<div class="k w{" inv" if mode == "upper" else ""}">{icon("shift-on" if mode == "upper" else "shift")}</div>'
        mode_key = "123"

    def keys(s):
        return "".join(f'<div class="k{" inv" if c == pressed else ""}">{c}</div>' for c in s)
    return (f'<div class="kb"><div class="kr">{keys(r[0])}</div><div class="kr">{keys(r[1])}</div>'
            f'<div class="kr">{third_left}{keys(r[2])}<div class="k w">{icon("backspace")}</div></div>'
            f'<div class="kr"><div class="k w f">{mode_key}</div><div class="k sp f">space</div><div class="k done inv">{done}</div></div></div>')


def password_form(text, eye, msg):
    return (f'<div class="form"><div class="s b">Password</div>'
            f'<div class="field-row">{field(text)}<div class="btn icon">{icon(eye)}</div></div>{msg}</div>')


@page("15-wifi-password.html", "Wi-Fi, password entry")
def wifi_password():
    return screen(strip(), header('Join "Nhà Lan"'),
                  password_form("hoa-sen-2024", "eye-off", '<div class="xs">Password shown. Tap the eye to hide it.</div>'),
                  keyboard(done="Join"))


@page("15-wifi-wrong-password.html", "Wi-Fi, wrong password")
def wifi_wrong():
    return screen(strip(), header('Join "Nhà Lan"'),
                  password_form("hoa-sen-2042", "eye-off", f'<div class="status">{icon("alert", "i-s")}<b>Wrong password.</b> Check it and try again.</div>'),
                  keyboard(done="Join"))


@page("16-keyboard-letters.html", "Keyboard, letters (library search)")
def kb_letters():
    return screen(strip(), header("Search library"), f'<div class="form">{field("pride", lead="search")}</div>',
                  book_rows(BOOKS[:1]), note("1 match in titles and authors"), keyboard(pressed="e", done="Search"))


@page("16-keyboard-shift.html", "Keyboard, shift on")
def kb_shift():
    return screen(strip(), header("Search library"), f'<div class="form">{field("Pride", lead="search")}</div>',
                  keyboard("upper", done="Search"))


@page("16-keyboard-symbols.html", "Keyboard, numbers and symbols")
def kb_symbols():
    return screen(strip(), header('Join "Nhà Lan"'), password_form("••••••••", "eye", ""), keyboard("symbols", done="Join"))


# ================================================================ 17 file transfer
def qr(size=29, px=8, seed=3):
    """Placeholder QR pattern (does not scan). Firmware draws a real one."""
    rnd = random.Random(seed)

    def finder(x, y):
        return [(x + i, y + j) for i in range(7) for j in range(7)
                if i in (0, 6) or j in (0, 6) or (2 <= i <= 4 and 2 <= j <= 4)]
    fixed = set(finder(0, 0) + finder(size - 7, 0) + finder(0, size - 7))
    zone = ({(x, y) for x in range(8) for y in range(8)} | {(x, y) for x in range(size - 8, size) for y in range(8)}
            | {(x, y) for x in range(8) for y in range(size - 8, size)})
    cells = [f'<rect x="{x}" y="{y}" width="1" height="1"/>' for x in range(size) for y in range(size)
             if (x, y) in fixed or ((x, y) not in zone and rnd.random() < 0.48)]
    return f'<svg width="{size * px}" height="{size * px}" viewBox="0 0 {size} {size}" shape-rendering="crispEdges">{"".join(cells)}</svg>'


@page("17-transfer.html", "File transfer, running")
def transfer():
    files = [("Middlemarch.epub", "1.8 MB"), ("Walden.epub", "420 KB"), ("Lục Vân Tiên.txt", "96 KB")]
    return screen(strip(), header("File transfer", back=False),
                  f'<div class="ft"><div class="s">Open this address in a browser on the same Wi-Fi:</div>'
                  f'<div class="addr">http://192.168.1.23</div><div class="qrw">{qr()}<div class="s">Or scan the code with your phone.</div></div>'
                  f'<div class="status b">{icon("transfer", "i-s")}One browser connected</div></div>',
                  group("Received"), rows(*(row(n, lead=icon("check", "i-s"), value=s, chev=False) for n, s in files)),
                  actions(btn("Stop", primary=True), page=True), css="""
.ft { padding: 24px 32px 8px; display: flex; flex-direction: column; gap: 14px; flex: none; }
.addr { font-size: 40px; font-weight: 600; height: 96px; display: flex; align-items: center; justify-content: center;
  background: var(--tint); border-radius: var(--radius); }
.qrw { display: flex; align-items: center; gap: 28px; }""")


@page("17-transfer-no-wifi.html", "File transfer, no Wi-Fi")
def transfer_no_wifi():
    return screen(strip(wifi=False), header("File transfer"),
                  empty("wifi-off", "Wi-Fi is off", "File transfer needs Wi-Fi. Kinda joins your saved network and shows an address to open in a browser.",
                        btn("Wi-Fi settings", primary=True)))


# ================================================================ 18 frontlight
@page("18-frontlight.html", "Frontlight pull-down over the reader")
def frontlight():
    # Swipe down from the top edge, or hold HOME. Swipe up or tap below it to close.
    return reader(f'<div class="pull"><div class="ph">{icon("sun")}<div class="grow b">Frontlight</div>{toggle(True)}</div>'
                  f'<div class="lrow"><span>Brightness</span><span>40%</span></div>{slider(40)}'
                  f'<div class="lrow"><span>Warmth</span><span>30%</span></div>{slider(30)}<div class="handle"></div></div>')


# ================================================================ 19 dialogs and system states
@page("19-dialog-confirm.html", "Dialog, confirm")
def dialog_confirm():
    return library(dialog('Delete "Moby-Dick"?', "The file and its progress are removed from the SD card. This can't be undone.",
                          btn("Cancel"), btn("Delete", primary=True)))


@page("19-toast.html", "Toast message")
def toast_page():
    return library(toast("check", 'Marked "Frankenstein" as finished'))


@page("19-low-battery.html", "Low battery warning")
def low_battery():
    return reader(dialog("Battery at 5%", "Charge Kinda soon. At 2% it saves your place and goes to sleep.",
                         btn("OK", primary=True), title_icon="battery-low"))


@page("19-charging.html", "Charging")
def charging():
    return library(toast("bolt", "Charging, 64%"), strip_=strip(battery="64%", bat_icon="battery-charging"))


@page("19-sd-out.html", "SD card taken out while reading")
def sd_out():
    # The page stays. The message goes with the next input, or when the card is back.
    return reader(toast("sd", "The SD card is out"))


@page("19-sd-missing.html", "SD card missing or unreadable")
def sd_missing():
    return screen(strip(), empty("sd", "Can't read the SD card",
                                 "Take the card out and put it back. If that doesn't help, check it on a computer. Kinda needs FAT32 or exFAT.",
                                 btn("Try again", primary=True)))


@page("19-error-retry.html", "Error with retry")
def error_retry():
    return details(dialog("Couldn't open this book", "The EPUB file is damaged: its table of contents is missing.",
                          btn("Close"), btn("Retry", primary=True)))


# ================================================================ 20 USB drive
def usb(ic, title, text, back=False, stop=False):
    parts = [strip(), header("USB drive", back=back), empty(ic, title, text)]
    return screen(*parts, *([actions(btn("Stop", primary=True), page=True)] if stop else []))


@page("20-usb-waiting.html", "USB drive, waiting for the computer")
def usb_waiting():
    return usb("transfer", "Connect to a computer",
               "Plug the USB cable into a computer. The SD card shows up there as a disk.", stop=True)


@page("20-usb-connected.html", "USB drive, connected")
def usb_connected():
    return usb("transfer", "Connected",
               "Copy books and other files on your computer. When you're done, eject the disk there before you unplug the cable or tap Stop.",
               stop=True)


@page("20-usb-ejected.html", "USB drive, ejected")
def usb_ejected():
    return usb("check", "Ejected", "You can unplug the cable. Kinda restarts to show your files.")


@page("20-usb-closing.html", "USB drive, stopped on Kinda or unplugged")
def usb_closing():
    return usb("sd", "Reading the SD card", "Kinda restarts to show your files.")


@page("20-usb-no-card.html", "USB drive, no SD card")
def usb_no_card():
    return usb("sd", "No SD card", "Put an SD card in. Kinda finds it by itself and shows its books.", back=True)


@page("20-usb-failed.html", "USB drive, card error")
def usb_failed():
    return usb("alert", "The USB drive stopped",
               "The SD card gave an error or was taken out. Put it back in and Kinda restarts, or go back to restart now.", back=True)


# ================================================================ 21 dictionary
def sheet(word, body, height, page=None, top=False, sound="", foot="English"):
    """The panel over the page. `page`: (page, pages); no arrows with one page."""
    turn = ""
    if page:
        at, of = page
        prev, nxt = icon("prev") if at > 1 else "", icon("next") if at < of else ""
        turn = f'<div class="turn">{prev}</div><div>{at} / {of}</div><div class="turn">{nxt}</div>'
    last = f'<div class="sheet-foot"><div class="from">{foot}</div>{turn}</div>' if foot else ""
    return (f'<div class="sheet at-{"top" if top else "bottom"}" style="height:{height}px"><div class="sheet-head"><div class="headword">{word}</div>'
            f'<div class="sound">{sound}</div><div class="iconbtn">{icon("close")}</div></div><div class="sheet-body">{body}</div>{last}</div>')


def meaning(n, text, example=""):
    return f'<div class="meaning"><div class="n">{n}</div><div>{text}' + (f"<br><i>{example}</i>" if example else "") + "</div></div>"


def picked(text, word, panel):
    """The reader page with `word`, inside the page's `text`, marked, and the panel over it."""
    page_html = reader()
    if text not in page_html:
        raise ValueError(f"{text!r} isn't on the page")
    return page_html.replace(text, text.replace(word, f'<span class="pick">{word}</span>'), 1) + panel


ACKNOWLEDGED = "ac&shy;knowl&shy;edged"


@page("21-dictionary-found.html", "Dictionary, a word held near the top")
def dictionary_found():
    body = ('<div class="pos">verb</div>' + meaning(1, "To accept or admit that something is true.", "She acknowledged her mistake.")
            + meaning(2, "To show that you have noticed someone.", "He acknowledged us with a nod.")
            + meaning(3, "To say that you have received something.", "Please acknowledge this letter.")
            + meaning(4, "To thank someone in public for their help."))
    return picked(ACKNOWLEDGED, ACKNOWLEDGED, sheet("acknowledge", body, 772, sound="/əkˈnɒlɪdʒ/"))


OTHER = "some one or other of"


@page("21-dictionary-pages.html", "Dictionary, a word in the middle: the entry has pages")
def dictionary_pages():
    body = ('<div class="pos">adjective</div>'
            + meaning(1, "Used for a person or thing that is not the one already mentioned.", "I read the other book first.")
            + meaning(2, "Used for the second of two.", "the other side of the road"))
    return picked(OTHER, "other", sheet("other", body, 532, page=(1, 3), sound="/ˈʌðə/"))


@page("21-dictionary-above.html", "Dictionary, a word in the lower half: the panel is at the top")
def dictionary_above():
    body = ('<div class="pos">verb</div>' + meaning(1, "To say or write something as an answer.", "She replied that she was busy.")
            + meaning(2, "To do something as a response.", "He replied with a smile."))
    return picked("Mr. Bennet replied that", "replied", sheet("reply", body, 484, top=True, sound="/rɪˈplaɪ/"))


@page("21-dictionary-not-found.html", "Dictionary, no such word: similar ones to tap")
def dictionary_not_found():
    body = ('Not in this dictionary.<div class="lead-in">Similar words</div>'
            '<div class="similar">benet</div><div class="similar">bonnet</div>')
    return picked("Mr. Bennet replied that", "Bennet", sheet("Bennet", body, 484, top=True))


@page("21-dictionary-none.html", "Dictionary, none installed")
def dictionary_none():
    body = ("Connect Kinda to your PC and copy a StarDict dictionary folder to /dictionaries." + btn("Open USB drive", primary=True))
    return picked(ACKNOWLEDGED, ACKNOWLEDGED, sheet("No dictionary yet", body, 292, foot=""))


@page("21-dictionary-building.html", "Dictionary, first lookup: its word list is read once")
def dictionary_building():
    body = 'Getting the dictionary ready. This happens once.<div class="done" style="width:45%"></div>'
    return picked(ACKNOWLEDGED, ACKNOWLEDGED, sheet("acknowledged", body, 244, foot=""))


@page("21-dictionary-card-out.html", "Dictionary, SD card out")
def dictionary_card_out():
    return picked(ACKNOWLEDGED, ACKNOWLEDGED, sheet("acknowledged", "The SD card is out. Put it back in to look words up.", 244, foot=""))


@page("13-settings-dictionary.html", "Settings, Reader defaults, Dictionary")
def settings_dictionary():
    def choice(name, sub, on=False):
        return row(name, lead="check" if on else "", sub=sub, kind="tall", chev=False, cls="b" if on else "")
    return screen(strip(), header("Dictionary"),
                  rows(choice("English", "147,000 words", True), choice("English to Vietnamese", "109,000 words"),
                       choice("Off", "Holding a word does what Controls says")),
                  note("Add a dictionary: copy its folder to /dictionaries with the USB drive.", foot=True))


# ================================================================ check and output
DATA_PROPS = {"width", "height", "left", "right", "top", "bottom", "background", "font-family"}


def shared_classes():
    css = re.sub(r'url\([^)]*\)', "", (OUT / "kinda.css").read_text())
    css = re.sub(r'/\*.*?\*/', "", css, flags=re.S)
    return set(re.findall(r'\.([A-Za-z][\w-]*)', css))


def check(name, html, shared):
    """Screens must not restyle shared components or carry non-data inline styles."""
    errs = []
    for block in re.findall(r"<style>(.*?)</style>", html, re.S):
        block = re.sub(r'url\([^)]*\)', "", block)
        for c in sorted(set(re.findall(r'\.([A-Za-z][\w-]*)', block)) & shared):
            errs.append(f"{name}: screen CSS restyles shared class .{c}")
    for st in re.findall(r'style="([^"]*)"', html):
        for decl in st.split(";"):
            prop = decl.split(":")[0].strip()
            if prop and prop not in DATA_PROPS:
                errs.append(f"{name}: inline style '{prop}' is not data; add it to a component")
    return errs


TEMPLATE = """<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=684">
<title>Kinda: {title}</title>
<link rel="stylesheet" href="kinda.css">
</head><body><div class="screen">{open}{body}
{close}</div></body></html>
"""


def index():
    cards = "".join(
        f'<figure><a href="{n}"><iframe src="{n}" scrolling="no" tabindex="-1"></iframe></a>'
        f'<figcaption><a href="{n}">{n}</a><br>{t}</figcaption></figure>'
        for n, (t, _) in sorted(PAGES.items()))
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Kinda screens</title>
<style>
body {{ margin: 0; padding: 24px; background: #fff; color: #000; font: 15px/1.4 Inter, sans-serif; }}
h1 {{ font-size: 22px; margin: 0 0 4px; }} p {{ margin: 0 0 24px; }}
.grid {{ display: flex; flex-wrap: wrap; gap: 28px; }}
figure {{ margin: 0; width: 274px; }}
figure > a {{ display: block; width: 274px; height: 487px; overflow: hidden; outline: 1px solid #000; }}
iframe {{ width: 684px; height: 1216px; border: 0; transform: scale(0.4); transform-origin: 0 0; pointer-events: none; }}
figcaption {{ margin-top: 8px; }}
</style></head><body>
<h1>Kinda screens</h1><p>Each screen is 684×1216 at 1:1. Shown here at 40%. Click one to open it full size.</p>
<div class="grid">{cards}</div></body></html>
"""


if __name__ == "__main__":
    shared = shared_classes()
    errors = []
    for name, (title, fn) in PAGES.items():
        body = fn()
        full = name.startswith("01-")  # lock screens use the whole panel, no safe inset
        html = TEMPLATE.format(title=title, body=body, open="" if full else '<div class="safe">',
                               close="" if full else "</div>")
        errors += check(name, html, shared)
        (OUT / name).write_text(html)
    (OUT / "index.html").write_text(index())
    if errors:
        print("\n".join(errors), file=sys.stderr)
        sys.exit(f"{len(errors)} component overrides; fix them in kinda.css or the helpers")
    print(f"wrote {len(PAGES)} screens and index.html, no component overrides")
