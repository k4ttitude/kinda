#!/usr/bin/env python3
"""Writes the static Kinda mockups (NN-screen-state.html) and index.html.

The HTML files are the deliverable. This script only keeps the shared parts
(system strip, header, pager, book data) identical across screens.
Run: python3 build.py
"""
import random
from pathlib import Path

OUT = Path(__file__).parent
PAGES = {}  # filename -> (title, html body)


def page(name, title):
    def deco(fn):
        PAGES[name] = (title, fn)
        return fn
    return deco


def icon(name, cls="i"):
    return f'<img class="{cls}" src="icons/{name}.svg" alt="">'


# Public-domain books used across the mockups: (title, author, cover style, progress)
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


def cover(b, w, h, text=True):
    t, a, c, _ = b
    inner = f'<div class="cin"><div class="ct">{t}</div><div class="ca">{a}</div></div>' if text else ""
    return f'<div class="cover {c}" style="width:{w}px;height:{h}px">{inner}</div>'


def strip(time="14:32", battery="82%", wifi=True, bat_icon="battery"):
    w = icon("wifi" if wifi else "wifi-off", "i-s")
    return (f'<div class="strip"><span>{time}</span><span class="sp"></span>{w}'
            f'{icon(bat_icon, "i-s")}<span>{battery}</span></div>')


def header(title, back=True, actions=""):
    b = f'<div class="iconbtn back">{icon("back")}</div>' if back else ""
    return f'<div class="header">{b}<div class="title">{title}</div>{actions}</div>'


def pager(cur, total, prev=True, nxt=True):
    p = "" if prev and cur > 1 else " off"
    n = "" if nxt and cur < total else " off"
    return (f'<div class="pager"><div class="iconbtn{p}">{icon("prev")}</div>'
            f'<div class="mid">Page {cur} of {total}</div>'
            f'<div class="iconbtn{n}">{icon("next")}</div></div>')


def heat_level(minutes):
    """Minutes read in a day to a panel gray: none is white, more reading is darker."""
    if minutes is None:
        return None
    for limit, g in ((0, "g15"), (14, "g12"), (29, "g9"), (59, "g6")):
        if minutes <= limit:
            return g
    return "g3"


def heatmap(weeks=18, cell=28, gap=4, seed=7):
    """GitHub-style grid of minutes per day. Grays are fine here: the grid is drawn once with
    the home screen and never changes while it is up."""
    rnd = random.Random(seed)
    this_week = [42, 18, 35, 20, 51, 24, None]  # Mon to Sun; today is Saturday, Sunday is still ahead
    cols = []
    for wk in range(weeks):
        cells = []
        for d in range(7):
            if wk == weeks - 1:
                m = this_week[d]
            elif wk == weeks - 2 and d == 6:
                m = 12  # last Sunday: read, so the streak is 6 days
            else:
                r = rnd.random()
                m = 0 if r < 0.28 else rnd.choice([8, 20, 25, 40, 45, 75])
            g = heat_level(m)
            bg = "transparent" if g is None else f"var(--{g})"
            cells.append(f'<i style="width:{cell}px;height:{cell}px;background:{bg}"></i>')
        cols.append(f'<div class="hm-col" style="gap:{gap}px">{"".join(cells)}</div>')
    return f'<div class="hm" style="gap:{gap}px">{"".join(cols)}</div>'


HEAT_CSS = """
.heat { background: var(--tint); border-radius: var(--radius); padding: 20px 20px 16px; }
.hm { display: flex; }
.hm-col { display: flex; flex-direction: column; }
.hm i { display: block; border-radius: 5px; }
.legend { display: flex; align-items: center; justify-content: flex-end; gap: 6px; font-size: var(--fs-xs); margin-top: 14px; }
.legend i { width: 22px; height: 22px; border-radius: 4px; display: block; }
"""


def legend():
    sw = "".join(f'<i style="background:var(--{g})"></i>' for g in ("g15", "g12", "g9", "g6", "g3"))
    return f'<div class="legend">Less {sw} More</div>'


# ---------------------------------------------------------------- home
HOME_CSS = HEAT_CSS + """
.cont { display: flex; gap: 32px; padding: 24px 32px; }
.cont .meta { flex: 1; display: flex; flex-direction: column; min-width: 0; }
.cont .t { font-size: var(--fs-l); font-weight: 600; line-height: 1.15; margin-top: 6px; }
.cont .a { font-size: var(--fs-s); margin-top: 8px; }
.cont .p { font-size: var(--fs-s); margin-top: 12px; }
.sec { padding: 0 32px; margin-top: 16px; }
.sec h2 { font-size: var(--fs-s); font-weight: 600; height: 56px; display: flex; align-items: center; }
.sec h2 .all { margin-left: auto; font-weight: 400; display: flex; align-items: center; gap: 4px; }
.sec h2 .all img { width: 30px; height: 30px; }
.recent { display: flex; gap: 24px; }
.more-tile { width: 104px; height: 156px; border: 2px solid var(--stroke); border-radius: var(--radius-s);
  display: flex; flex-direction: column; align-items: center; justify-content: center; }
.more-tile b { font-size: var(--fs-m); } .more-tile span { font-size: var(--fs-xs); }
.homefoot { margin-top: auto; height: 96px; flex: none; display: flex; align-items: center; padding-left: 32px; }
.homefoot .set { flex: 1; display: flex; align-items: center; gap: 24px; height: 96px; }
"""


def home_foot(more_open):
    right = icon("back") if more_open else icon("more")
    return (f'<div class="homefoot"><div class="set">{icon("gear")}<span>Settings</span></div>'
            f'<div class="iconbtn">{right}</div></div>')


@page("03-home.html", "Home")
def home():
    b = BOOKS[0]
    recent = "".join(f'<div class="rc">{cover(x, 104, 156)}</div>' for x in BOOKS[1:5])
    recent += '<div class="more-tile"><b>+210</b><span>more</span></div>'
    return f"""<style>{HOME_CSS}</style>
{strip()}
<div class="cont">{cover(b, 230, 345)}
  <div class="meta"><div class="s">Continue reading</div>
    <div class="t">{b[0]}</div><div class="a">{b[1]}</div>
    <div class="grow"></div>
    <div class="s">Chapter 22 of 61</div>
    <div class="progress" style="margin-top:12px"><i style="width:38%"></i></div>
    <div class="p">38% · 3 h 12 min left</div></div></div>
<div class="sec"><h2>Reading, last 18 weeks<span class="all">{icon("chevron-right", "i-s")}</span></h2>
  <div class="heat">{heatmap()}{legend()}</div></div>
<div class="sec"><h2>Library<span class="all">{icon("chevron-right", "i-s")}</span></h2><div class="recent">{recent}</div></div>
{home_foot(False)}"""


@page("03-home-more.html", "Home, more")
def home_2():
    return f"""<style>{HOME_CSS}</style>
{strip()}
<div class="rows" style="flex:none;margin-top:24px">
{row("File browser", "folder", sub="Every file and folder on the SD card")}
{row("File transfer", "transfer", sub="Send books from a browser")}
</div>
{home_foot(True)}"""


# ---------------------------------------------------------------- library
LIB_CSS = """
.filters { height: 96px; flex: none; display: flex; align-items: center; gap: 16px; padding: 0 32px; }
.filters .count { margin-left: auto; font-size: var(--fs-s); }
.blist { flex: 1; }
.brow { height: var(--row-book); display: flex; align-items: center; gap: 24px; padding: 0 32px;
  background: var(--divider) bottom center / calc(100% - 64px) 1px no-repeat; }
.brow .stack { flex: 1; min-width: 0; }
.brow .t { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.brow .a { font-size: var(--fs-s); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.brow .st { font-size: var(--fs-s); white-space: nowrap; display: flex; align-items: center; gap: 6px; }
.blist .brow:last-child { background: none; }
"""


def book_status(p):
    if p == "done":
        return f'{icon("check", "i-s")}Done'
    if p == "new":
        return "New"
    return p


def lib_header(view="list"):
    other = "grid" if view == "list" else "list"
    return header("Library", actions=f'<div class="iconbtn">{icon("search")}</div><div class="iconbtn">{icon(other)}</div>')


@page("04-library-list.html", "Library, list")
def library_list():
    rows = "".join(
        f'<div class="brow">{cover(b, 64, 96, text=False)}<div class="stack"><div class="t">{b[0]}</div>'
        f'<div class="a">{b[1]}</div></div><div class="st">{book_status(b[3])}</div></div>'
        for b in BOOKS[:8])
    return f"""<style>{LIB_CSS}</style>
{strip()}{lib_header()}
<div class="filters"><div class="select">All folders{icon("chevron-down")}</div>
  <div class="select">Recent{icon("chevron-down")}</div><div class="count">214 books</div></div>
<div class="blist">{rows}</div>
{pager(1, 27)}"""


# ---------------------------------------------------------------- reader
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


def reader_body(ruled=False, top=True, bottom=True, extra=""):
    sb_top = (f'<div class="sbar top"><div class="sl">Pride and Prejudice</div><div class="sr">14:32</div></div>'
              if top else "")
    sb_bot = (f'<div class="sbar bottom"><div class="sl">Chapter 1</div><div class="sc">3 / 14</div>'
              f'<div class="sr">1% · {icon("battery")} 82%</div></div>'
              f'<div class="sbar-progress" style="bottom:4px"><i style="width:1%"></i></div>'
              if bottom else "")
    rule_css = ""
    if ruled:
        # one 2 px rule per text line, 6 px under the baseline
        rule_css = "<style>.read .body { background: var(--rule-dashed); }</style>"
    return f"""{rule_css}<div class="read"><div class="body" lang="en">{PRIDE}</div>{sb_top}{sb_bot}</div>{extra}"""


@page("06-reader-page.html", "Reader page")
def reader_page():
    return reader_body()


# ---------------------------------------------------------------- shared bits
def row(label, ic=None, value=None, chev=True, sub=None, cls=""):
    i = icon(ic) if ic else ""
    if sub:
        mid = f'<div class="stack"><div class="ell">{label}</div><div class="sub ell">{sub}</div></div>'
    else:
        mid = f'<div class="label">{label}</div>'
    v = f'<div class="value">{value}</div>' if value else ""
    c = icon("chevron-right") if chev else ""
    return f'<div class="row {cls}">{i}{mid}{v}{c}</div>'


def setting(label, control, cls=""):
    """A settings row: label left, control right."""
    return f'<div class="row set {cls}"><div class="label">{label}</div><div class="ctl">{control}</div></div>'


def seg(options, on):
    """Button group: at most 3 options, laid out in 3 even columns (right-aligned)."""
    assert len(options) <= 3, "more than 3 options: use a dropdown"
    return f'<div class="seg n{len(options)}">' + "".join(
        f'<div class="{"on" if o == on else ""}">{o}</div>' for o in options) + "</div>"


def toggle(on):
    return f'<div class="toggle {"on" if on else ""}"><div class="sw"></div></div>'


SET_CSS = """
.row.set { gap: 16px; }
.row.set { gap: 0; }
.row.set .label { flex: none; width: 40%; white-space: normal; line-height: 1.15; padding-right: 16px; }
.row.set .ctl { flex: none; width: 60%; display: flex; justify-content: flex-end; }
.row.set .ctl > .seg { width: 100%; }
.row.set .seg > div { font-size: var(--fs-xs); }
.row.set.tall { height: 120px; }
.note { padding: 16px 32px 0; font-size: var(--fs-s); }
.empty { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center;
  gap: 20px; padding: 0 64px; text-align: center; }
.empty img { width: 96px; height: 96px; }
.empty h2 { font-size: var(--fs-l); font-weight: 600; }
.empty p { font-size: var(--fs-m); }
"""


def screen(*parts, css=""):
    return f"<style>{SET_CSS}{css}</style>" + "".join(parts)


def slider(pct):
    """One light box; the black bar fills it up to pct (0 to 100)."""
    return (f'<div class="slider"><div class="iconbtn">{icon("minus")}</div>'
            f'<div class="track"><b style="width:{pct}%"></b></div><div class="iconbtn">{icon("plus")}</div></div>')


@page("00-controls.html", "Controls")
def controls():
    return screen(strip(), header("Controls", back=False),
                  '<div class="tabs-u" style="margin:8px 32px 0;flex:none"><div class="on">Installed</div><div>Get fonts</div></div>',
                  '<div class="rows" style="padding-top:8px">',
                  row("Font", value="Literata"),
                  row("Size", value="32 px"),
                  setting("Text size", seg(["S", "M", "L"], "M")),
                  setting("Hyphenation", toggle(True)),
                  setting("Separators", toggle(False)),
                  '</div><div style="display:flex;gap:16px;padding:24px 32px 32px"><div class="btn" style="flex:1">Cancel</div>'
                  '<div class="btn primary" style="flex:1">Delete</div></div>',
                  css=".caret { display: inline-block; width: 3px; height: 38px; background: #000; margin-left: 2px; }"
                      "")


# ---------------------------------------------------------------- lock and boot
KINDA_MARK = """<svg class="mark" viewBox="0 0 120 120" xmlns="http://www.w3.org/2000/svg">
<rect x="10" y="10" width="100" height="100" rx="22" fill="#000"/>
<path d="M30 40 H90 M30 60 H90 M30 80 H70" stroke="#fff" stroke-width="7" stroke-linecap="round"/></svg>"""


def lock_book_body(fit=False):
    b = BOOKS[0]
    if fit:
        art = f'<div class="lk fit">{cover(b, 684, 1026)}</div>'
    else:
        art = f'<div class="lk">{cover(b, 684, 1216)}</div>'
    return f"""<style>
.lk {{ position: absolute; inset: 0; background: var(--g2); display: flex; align-items: center; }}
.lk .cover {{ border: 0; border-radius: 0; }}
.lk .cover.c1 .ct {{ font-size: 12cqw; }} .lk .cover.c1 .ca {{ font-size: 6cqw; }}
.lkinfo {{ position: absolute; left: 40px; right: 40px; bottom: 48px; background: rgba(221,221,221,.82);
  backdrop-filter: blur(12px); border-radius: var(--radius); padding: 18px 28px; display: flex; align-items: baseline; gap: 20px; color: var(--g0); }}
.lkinfo .pct {{ font-size: var(--fs-l); font-weight: 600; }}
.lkinfo .ch {{ flex: 1; min-width: 0; font-size: var(--fs-s); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
.lkinfo .pg {{ font-size: var(--fs-s); }}
</style>
{art}
<div class="lkinfo"><span class="pct">38%</span><span class="ch">Chapter 22</span><span class="pg">12/30</span></div>"""


@page("01-lock-book.html", "Lock screen, current book (crop)")
def lock_book():
    return lock_book_body()


@page("01-lock-book-fit.html", "Lock screen, current book (fit)")
def lock_book_fit():
    return lock_book_body(fit=True)


def placeholder(label, note):
    return f"""<div style="position:absolute;inset:0;background:var(--g13);display:flex;flex-direction:column;
align-items:center;justify-content:center;gap:16px;color:var(--g3);text-align:center;padding:64px">
<div style="font-size:var(--fs-l);font-weight:600">{label}</div><div style="font-size:var(--fs-m)">{note}</div></div>"""


@page("01-lock-image.html", "Lock screen, user image (placeholder)")
def lock_image():
    return placeholder("User image", "Placeholder. Design to be decided. Shows a picture from /.kinda/sleep/.")


@page("01-lock-art.html", "Lock screen, built-in art (placeholder)")
def lock_art():
    return placeholder("Built-in art", "Placeholder. Artwork to be decided.")


@page("02-boot.html", "Boot")
def boot():
    return f"""<style>.boot {{ flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 28px; }}
.boot .mark {{ width: 160px; height: 160px; }}
.boot .w {{ font-family: var(--font-read); font-size: 56px; }}</style>
<div class="boot">{KINDA_MARK}<div class="w">Kinda</div></div>"""


@page("03-home-no-book.html", "Home, nothing read yet")
def home_no_book():
    recent = "".join(f'<div class="rc">{cover(x, 104, 156)}</div>' for x in BOOKS[5:9])
    recent += '<div class="more-tile"><b>+210</b><span>more</span></div>'
    return f"""<style>{HOME_CSS}{SET_CSS}</style>{strip()}
<div class="empty" style="flex:none;height:560px">{icon("book")}<h2>Pick a book to start</h2>
<p>Your progress and reading time show up here once you open one.</p>
<div class="btn primary">Open library</div></div>
<div class="sec"><h2>Library<span class="all">{icon("chevron-right", "i-s")}</span></h2><div class="recent">{recent}</div></div>
{home_foot(False)}"""


# ---------------------------------------------------------------- library states
def lib_filters(folder="All folders", sort="Recent", count="214 books", open_=None):
    return f"""<div class="filters"><div class="select{' inv' if open_=='folder' else ''}">{folder}{icon("chevron-down")}</div>
  <div class="select{' inv' if open_=='sort' else ''}">{sort}{icon("chevron-down")}</div><div class="count">{count}</div></div>"""


def lib_rows(books):
    return "".join(
        f'<div class="brow">{cover(b, 64, 96, text=False)}<div class="stack"><div class="t">{b[0]}</div>'
        f'<div class="a">{b[1]}</div></div><div class="st">{book_status(b[3])}</div></div>'
        for b in books)


MENU_CSS = """.menu { position: absolute; background: #fff; border: 2px solid #000; border-radius: var(--radius); width: 360px; }
.menu .row { padding: 0 24px; } .menu .row:last-child { background-image: none; }
.menu .row .mk { width: 40px; flex: none; }"""


def dropdown(items, on, left, top, width=360):
    rows_ = "".join(
        f'<div class="row"><div class="mk">{icon("check") if it == on else ""}</div><div class="label{" b" if it == on else ""}">{it}</div></div>'
        for it in items)
    return f'<div class="menu" style="left:{left}px;top:{top}px;width:{width}px">{rows_}</div>'


@page("04-library-grid.html", "Library, cover grid")
def library_grid():
    tiles = "".join(
        f'<div class="tile">{cover(b, 184, 276)}<div class="tt">{b[0]}</div><div class="ta">{b[3] if b[3] not in ("new","done") else ("Done" if b[3]=="done" else "New")}</div></div>'
        for b in BOOKS[:6])
    return screen(strip(), lib_header("grid"), lib_filters(), f'<div class="grid">{tiles}</div>', pager(1, 36), css=LIB_CSS + """
.grid { flex: 1; display: grid; grid-template-columns: repeat(3, 184px); justify-content: space-between;
  align-content: start; row-gap: 28px; padding: 16px 32px 0; }
.tile .tt { font-size: var(--fs-xs); margin-top: 10px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-weight: 600; }
.tile .ta { font-size: var(--fs-xs); }""")


@page("04-library-sort.html", "Library, sort menu open")
def library_sort():
    return screen(strip(), lib_header(), lib_filters(open_="sort"), f'<div class="blist">{lib_rows(BOOKS[:8])}</div>', pager(1, 27),
                  dropdown(["Recent", "Title", "Author"], "Recent", 252, 238, 340), css=LIB_CSS + MENU_CSS)


@page("04-library-folders.html", "Library, folder filter open")
def library_folders():
    folders = ["All folders", "Novels", "Classics", "Tiếng Việt", "Non-fiction", "Downloads"]
    return screen(strip(), lib_header(), lib_filters(open_="folder"), f'<div class="blist">{lib_rows(BOOKS[:8])}</div>', pager(1, 27),
                  dropdown(folders, "All folders", 34, 238, 400), css=LIB_CSS + MENU_CSS)


@page("04-library-empty.html", "Library, no books")
def library_empty():
    return screen(strip(), header("Library"), f"""<div class="empty">{icon("book")}<h2>No books yet</h2>
<p>Copy .epub or .txt files to the SD card, or send them over Wi-Fi.</p>
<div class="btn primary">{icon("transfer")}File transfer</div></div>""")


@page("04-library-no-sd.html", "Library, no SD card")
def library_no_sd():
    return screen(strip(), header("Library"), f"""<div class="empty">{icon("sd")}<h2>No SD card</h2>
<p>Insert a microSD card with your books on it. Kinda reads .epub and .txt files.</p></div>""")


@page("04-library-indexing.html", "Library, indexing")
def library_indexing():
    return screen(strip(), lib_header(), lib_filters(count="Indexing"),
                  f'<div class="blist">{lib_rows(BOOKS[:4])}</div>',
                  """<div class="idx"><div class="s">Reading the SD card: 96 of 214 books</div>
<div class="progress" style="margin-top:14px"><i style="width:45%"></i></div>
<div class="xs" style="margin-top:10px">You can open a book while this runs.</div></div>""",
                  css=LIB_CSS + ".blist { flex: none; } .idx { padding: 40px 32px; }")


# ---------------------------------------------------------------- book details
def details_body():
    b = BOOKS[0]
    return f"""{strip()}{header("Book details")}
<div class="bd">{cover(b, 220, 330)}<div class="meta"><div class="t">{b[0]}</div><div class="a">{b[1]}</div>
<div class="progress" style="margin-top:auto"><i style="width:38%"></i></div><div class="s" style="margin-top:10px">38% · Chapter 22 of 61</div></div></div>
<div class="facts">
 <div><span>Last read</span><span>Today, 14:05</span></div>
 <div><span>Format</span><span>EPUB · 612 KB</span></div>
 <div><span>Folder</span><span>Classics</span></div>
 <div><span>Time read</span><span>5 h 40 min</span></div>
</div>
<div class="acts"><div class="btn primary full">Continue reading</div>
<div class="two"><div class="btn">{icon("check")}Mark finished</div><div class="btn">Mark unread</div></div>
<div class="btn full">{icon("trash")}Delete book</div></div>"""


DETAILS_CSS = """
.bd { display: flex; gap: 32px; padding: 32px; }
.bd .meta { flex: 1; display: flex; flex-direction: column; min-width: 0; }
.bd .t { font-size: var(--fs-l); font-weight: 600; line-height: 1.15; }
.bd .a { font-size: var(--fs-m); margin-top: 8px; }
.facts { padding: 0 32px; }
.facts div { display: flex; justify-content: space-between; height: 64px; align-items: center; font-size: var(--fs-s);
  background: var(--divider) bottom / 100% 1px no-repeat; }
.facts div span:first-child { font-weight: 600; }
.acts { margin-top: auto; padding: 32px; display: flex; flex-direction: column; gap: 16px; }
.acts .two { display: flex; gap: 16px; } .acts .two .btn { flex: 1; }
"""


@page("05-book-details.html", "Book details")
def book_details():
    return screen(details_body(), css=DETAILS_CSS)


@page("05-book-details-delete.html", "Book details, delete confirm")
def book_delete():
    return screen(details_body(), f"""<div class="dialog" style="top:380px">
<h2>Delete this book?</h2><p>"Pride and Prejudice" and its reading progress will be removed from the SD card. Reading stats stay.</p>
<div class="actions"><div class="btn">Cancel</div><div class="btn primary">Delete</div></div></div>""", css=DETAILS_CSS)


# ---------------------------------------------------------------- reader states
@page("06-reader-ruled.html", "Reader page, Ruled Lines on")
def reader_ruled():
    return reader_body(ruled=True)


@page("06-reader-statusbar-hidden.html", "Reader page, status bar hidden")
def reader_bare():
    return reader_body(top=False, bottom=False)


READER_MENU_CSS = """
.rtop { position: absolute; left: 0; right: 0; top: 0; height: 112px; background: #fff; border-bottom: 2px solid #000;
  display: flex; align-items: center; }
.rtop .tt { flex: 1; min-width: 0; } .rtop .tt div { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.rbot { position: absolute; left: 0; right: 0; bottom: 0; background: #fff; border-top: 2px solid #000; }
.rbot .pos { display: flex; align-items: center; gap: 20px; padding: 18px 32px 6px; font-size: var(--fs-s); }
.rbot .pos .progress { flex: 1; }
.rbot .tools { display: flex; padding: 8px; }
.rbot .tool { flex: 1; height: 96px; display: flex; align-items: center; justify-content: center; border-radius: var(--radius); }
.rbot .tool img { width: 48px; height: 48px; }
"""


def reader_menu_parts(active=None):
    # Icon only: a small fixed set. Light is not here; it lives in the pull-down.
    tools = [("toc", "Contents"), ("type", "Type"), ("goto", "Go to"), ("ruled", "Lines"), ("statusbar", "Status")]
    t = "".join(f'<div class="tool{" inv" if n == active else ""}">{icon(i)}</div>' for i, n in tools)
    return f"""<div class="rtop"><div class="iconbtn">{icon("back")}</div><div class="tt"><div class="b">Pride and Prejudice</div>
<div class="s">Chapter 1</div></div><div class="iconbtn">{icon("book")}</div></div>
<div class="rbot"><div class="tools">{t}</div></div>"""


@page("07-reader-menu.html", "Reader menu")
def reader_menu():
    return f"<style>{READER_MENU_CSS}</style>" + reader_body(extra=reader_menu_parts())


@page("07-reader-goto.html", "Reader menu, go to")
def reader_goto():
    panel = f"""<div class="dialog" style="bottom:200px">
<h2>Go to</h2><div class="tabs-u"><div class="on">Percent</div><div>Chapter</div></div>
<div style="display:flex;gap:12px"><div class="btn" style="flex:1;padding:0">−10</div><div class="btn" style="flex:1;padding:0">−1</div>
<div class="field" style="flex:1.4;justify-content:center;font-weight:600">38%</div>
<div class="btn" style="flex:1;padding:0">+1</div><div class="btn" style="flex:1;padding:0">+10</div></div>
<div class="s">38% is in chapter 22 of 61</div>
<div class="actions"><div class="btn">Cancel</div><div class="btn primary">Go</div></div></div>"""
    return f"<style>{READER_MENU_CSS}</style>" + reader_body(extra=reader_menu_parts("Go to") + panel)


# ---------------------------------------------------------------- table of contents
@page("08-toc.html", "Table of contents")
def toc():
    items = [(0, "Volume I", ""), (1, "Chapter 1", "0%"), (1, "Chapter 2", "1%"), (1, "Chapter 3", "2%"),
             (1, "Chapter 4", "4%"), (1, "Chapter 5", "5%"), (1, "Chapter 6", "6%"), (1, "Chapter 7", "8%"),
             (1, "Chapter 8", "10%"), (1, "Chapter 9", "11%")]
    rows_ = ""
    for lvl, name, pct in items:
        cur = name == "Chapter 1"
        mark = '<i class="cur"></i>' if cur else ""
        rows_ += (f'<div class="row toc{" b" if lvl == 0 or cur else ""}" style="padding-left:{32 + lvl * 40}px">{mark}'
                  f'<div class="label">{name}</div>{"<span class=xs>Reading</span>" if cur else ""}<div class="value">{pct}</div></div>')
    return screen(strip(), header("Contents"), f'<div class="rows">{rows_}</div>', pager(1, 7), css="""
.row.toc { position: relative; height: 96px; } .row.toc .cur { position: absolute; left: 32px; top: 22px; bottom: 22px; width: 8px; background: #000; border-radius: 2px; }
.row.toc .xs { font-weight: 400; }""")


# ---------------------------------------------------------------- typography
TYPE_CSS = """
.preview { height: 250px; flex: none; margin: 16px 32px 8px; border: 2px solid var(--stroke); border-radius: var(--radius);
  padding: 18px 24px; font-family: var(--font-read); font-size: 32px; line-height: 1.5; overflow: hidden; text-align: justify; }
"""


@page("09-typography.html", "Typography panel")
def typography():
    return screen(strip(), header("Typography"),
                  '<div class="preview">It is a truth universally ac&shy;knowl&shy;edged, that a single man in pos&shy;ses&shy;sion of a good fortune, must be in want of a wife. Tiếng Việt có dấu: ệ, ẫ, ở, ựa.</div>',
                  '<div class="rows">',
                  row("Font", value="Literata"),
                  row("Size", value="32 px"),
                  row("Line spacing", value="1.5"),
                  setting("Alignment", seg(["Left", "Justified"], "Justified")),
                  row("Text darkness", value="70%"),
                  setting("Hyphenation", toggle(True)),
                  "</div>", pager(1, 2), css=TYPE_CSS)


@page("09-typography-2.html", "Typography panel, page 2")
def typography2():
    return screen(strip(), header("Typography"),
                  '<div class="preview">It is a truth universally ac&shy;knowl&shy;edged, that a single man in pos&shy;ses&shy;sion of a good fortune, must be in want of a wife. Tiếng Việt có dấu: ệ, ẫ, ở, ựa.</div>',
                  '<div class="rows">',
                  row("Paragraph spacing", value="0"),
                  row("First-line indent", value="1.4 em"),
                  row("Top margin", value="52 px"), row("Bottom margin", value="56 px"),
                  row("Left margin", value="40 px"), row("Right margin", value="40 px"),
                  "</div>", pager(2, 2), css=TYPE_CSS)


@page("09-typography-size.html", "Setting screen: a number with - and +")
def typography_size():
    return screen(strip(), header("Size"),
                  '<div class="preview">It is a truth universally ac&shy;knowl&shy;edged, that a single man in pos&shy;ses&shy;sion of a good fortune, must be in want of a wife. Tiếng Việt có dấu: ệ, ẫ, ở, ựa.</div>',
                  f"""<div class="val"><div class="iconbtn">{icon("minus")}</div>
<div class="field num">32<span class="caret"></span><span class="unit">px</span></div>
<div class="iconbtn">{icon("plus")}</div></div>
<div class="note" style="text-align:center">From 24 to 64 px. Changes apply as you go.</div>""",
                  css=TYPE_CSS + """
.val { display: flex; align-items: center; justify-content: center; gap: 24px; margin-top: 48px; }
.val .iconbtn img { width: 48px; height: 48px; }
.field.num { width: 260px; height: 96px; justify-content: center; font-size: var(--fs-xl); font-weight: 600; }
.field.num .unit { font-size: var(--fs-m); font-weight: 400; margin-left: 10px; }
.caret { display: inline-block; width: 3px; height: 56px; background: #000; margin-left: 6px; }""")


@page("13-settings-key.html", "Setting screen: pick one value")
def settings_key():
    items = ["Previous page", "Next page", "Previous chapter", "Next chapter", "Nothing"]
    on = "Previous page"
    rows_ = "".join(
        f'<div class="row"><div class="mk">{icon("check") if it == on else ""}</div><div class="label{" b" if it == on else ""}">{it}</div></div>'
        for it in items)
    return screen(strip(), header("PREV key"), f'<div class="rows">{rows_}</div>', css=".row .mk { width: 40px; flex: none; }")


# ---------------------------------------------------------------- status bar settings
SB_CSS = """
.pv { margin: 16px 32px 0; border: 2px solid var(--stroke); border-radius: var(--radius); padding: 16px 24px 12px; flex: none; }
.pvtext { font-family: var(--font-read); font-size: 32px; line-height: 1.5; }
.pv .sbar { left: 0; right: 0; }
.pvbar { position: relative; height: 6px; margin-top: 8px; } .pvbar::before { content: ""; position: absolute; left: 0; right: 0; top: 2px; height: 2px; background: #000; }
.pvbar i { position: absolute; left: 0; top: 0; bottom: 0; background: #000; }
  display: flex; flex-direction: column; justify-content: center; gap: 2px; min-width: 0; }"""
SB_PREVIEW = f"""<div class="pv"><div class="pvtext">…must be in want of a wife. However little known the feelings or views of such a man may be on his first entering</div>
<div class="sbar" style="position:static;margin-top:18px"><div class="sl">Chapter 1</div><div class="sc">3 / 14</div><div class="sr">1% · {icon("battery")} 82%</div></div>
<div class="pvbar"><i style="width:1%"></i></div></div>"""


@page("10-statusbar.html", "Status bar settings")
def statusbar():
    return screen(strip(), header("Status bar"), SB_PREVIEW, '<div class="rows">',
                  row("Position", value="Top and bottom"),
                  setting("Text size", seg(["S", "M", "L"], "M")),
                  row("Progress bar", value="Thin"),
                  setting("Separators", toggle(False)),
                  "</div>", pager(1, 2), css=SB_CSS)


@page("10-statusbar-2.html", "Status bar settings, slots")
def statusbar2():
    return screen(strip(), header("Status bar"), SB_PREVIEW, '<div class="rows">',
                  row("Top left", value="Book title"), row("Top center", value="None"), row("Top right", value="Clock"),
                  row("Bottom left", value="Chapter title"), row("Bottom center", value="Page in chapter"),
                  row("Bottom right", value="Book %, battery"),
                  "</div>", pager(2, 2), css=SB_CSS)


@page("10-statusbar-item.html", "Status bar, pick an item")
def statusbar_item():
    items = ["None", "Clock", "Date", "Battery icon and %", "Battery icon", "Battery %", "Book title", "Chapter title",
             "Page in chapter (12/30)", "Page number", "Book %"]
    on = "Page in chapter (12/30)"
    rows_ = "".join(
        f'<div class="row"><div class="mk">{icon("check") if it == on else ""}</div><div class="label{" b" if it == on else ""}">{it}</div></div>'
        for it in items[:9])
    return screen(strip(), header("Bottom bar, center"), f'<div class="rows">{rows_}</div>', pager(1, 2),
                  css=".row .mk { width: 40px; flex: none; }")


# ---------------------------------------------------------------- ruled lines
@page("11-ruled-lines.html", "Ruled Lines settings")
def ruled():
    return screen(strip(), header("Ruled Lines"),
                  """<div class="pv"><div class="pvtext">It is a truth universally acknowledged, that a single man in possession of a good fortune, must be in want of a wife.</div></div>""",
                  '<div class="rows">',
                  setting("Ruled Lines", toggle(True)),
                  setting("Style", seg(["Solid", "Dashed", "Dotted"], "Dashed")),
                  setting("Thickness", seg(["1 px", "2 px", "3 px"], "2 px")),
                  setting("Darkness", seg(["Black", "Dark", "Light"], "Black")),
                  setting("Fill to bottom", toggle(False)),
                  '</div><div class="note">Dark and Light are grays. With those, a page turn uses a full refresh, which flashes.</div>',
                  css="""
.pv { margin: 16px 32px 8px; border: 2px solid var(--stroke); border-radius: var(--radius); padding: 12px 24px; flex: none; height: 260px; overflow: hidden; }
.pvtext { font-family: var(--font-read); font-size: 32px; line-height: 48px; background: var(--rule-dashed); padding-bottom: 96px; }
.note { padding-bottom: 24px; }""")


# ---------------------------------------------------------------- reading stats
@page("12-stats.html", "Reading stats")
def stats():
    days = [("M", 42), ("T", 18), ("W", 35), ("T", 20), ("F", 51), ("S", 24), ("S", 0)]  # sums to 3 h 10 min
    mx = 60
    bars = "".join(
        f'<div class="bc"><span class="xs">{v or ""}</span><i style="height:{max(v, 0) / mx * 180}px"></i><span class="xs">{d}</span></div>'
        for d, v in days)
    return screen(strip(), header("Reading stats"), f"""
<div class="today"><div><div class="n">24 min</div><div class="k">today</div></div><div><div class="n">31</div><div class="k">pages today</div></div></div>
<div class="goal"><div class="s">Daily goal: 24 of 30 min</div><div class="progress" style="margin-top:12px"><i style="width:80%"></i></div></div>
<div class="group">This week, minutes per day (total 3 h 10 min)</div>
<div class="bars">{bars}<div class="goalline"><span class="xs">30</span></div></div>
<div class="group">Totals</div>
<div class="tot"><div><div class="n2">96 h</div><div class="k">read in total</div></div><div><div class="n2">23</div><div class="k">books finished</div></div>
<div><div class="n2">6 days</div><div class="k">current streak</div></div><div><div class="n2">18</div><div class="k">active days this month</div></div></div>""",
                  pager(1, 2), css="""
.today { display: flex; padding: 24px 32px 0; } .today > div { flex: 1; }
.n { font-size: var(--fs-xl); font-weight: 600; line-height: 1.1; } .n2 { font-size: var(--fs-l); font-weight: 600; line-height: 1.15; }
.k { font-size: var(--fs-s); }
.goal { padding: 20px 32px 8px; }
.bars { position: relative; height: 250px; display: flex; align-items: flex-end; justify-content: space-between; padding: 0 32px 0 80px; flex: none; }
.bc { width: 52px; display: flex; flex-direction: column; align-items: center; gap: 6px; }
.bc i { width: 52px; background: #000; display: block; border-radius: 4px 4px 0 0; }
.goalline { position: absolute; left: 32px; right: 32px; bottom: 124px; height: 1px; background: var(--divider); }
.goalline span { position: absolute; left: 0; top: -14px; }
.tot { display: grid; grid-template-columns: 1fr 1fr; gap: 20px; padding: 16px 32px 0; }""")


@page("12-stats-books.html", "Reading stats, per book")
def stats_books():
    data = [(BOOKS[0], "5 h 40 min", "14 sessions", "62 pages/h", "3 h 12 min left"),
            (BOOKS[1], "4 h 05 min", "11 sessions", "48 pages/h", "1 h 30 min left"),
            (BOOKS[2], "1 h 10 min", "3 sessions", "55 pages/h", "9 h left"),
            (BOOKS[3], "6 h 20 min", "17 sessions", "58 pages/h", "Finished")]
    rows_ = "".join(
        f'<div class="sb">{cover(b, 80, 120, text=False)}<div class="stack"><div class="b ell">{b[0]}</div>'
        f'<div class="s">{t} · {s}</div><div class="s">{p} · {left}</div></div></div>'
        for b, t, s, p, left in data)
    return screen(strip(), header("Reading stats"), f'<div class="group">Per book</div><div class="rows">{rows_}</div>', pager(2, 2), css="""
.sb { display: flex; gap: 24px; padding: 20px 32px; align-items: center; background: var(--divider) bottom center / calc(100% - 64px) 1px no-repeat; }
.sb .stack { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 4px; }""")


# ---------------------------------------------------------------- settings
@page("13-settings.html", "Settings")
def settings():
    return screen(strip(), header("Settings"), '<div class="rows">',
                  row("Display", sub="Refresh every 8 pages, darkness 70%"),
                  row("Reader defaults", sub="Literata 32 px, justified"),
                  row("Controls", sub="Tap zones, keys, HOME hold"),
                  row("Power", sub="Sleep after 10 min, lock shows book"),
                  row("Wi-Fi", sub="Connected to home-5G"),
                  row("Fonts", sub="4 installed"),
                  row("File transfer", sub="Send books from a browser"),
                  row("About", sub="Kinda 0.3.0, battery 82%"),
                  "</div>", css=".rows .row { height: 120px; }")


@page("13-settings-display.html", "Settings, display")
def settings_display():
    return screen(strip(), header("Display"), '<div class="rows">',
                  row("Full refresh every", value="8 pages"),
                  row("Default text darkness", value="70%"),
                  '</div><div class="note" style="padding-bottom:32px">A full refresh flashes the screen once and clears ghosting.</div>')


@page("13-settings-controls.html", "Settings, controls")
def settings_controls():
    return screen(strip(), header("Controls"), f"""
<div class="zones"><div class="z">Previous</div><div class="z mid">Menu</div><div class="z">Next</div></div>""",
                  '<div class="rows">',
                  row("Tap zones", value="Left and right"),
                  row("PREV key", value="Previous page"),
                  row("NEXT key", value="Next page"),
                  row("Volume up", value="Previous page"),
                  row("Volume down", value="Next page"),
                  row("Hold HOME", value="Frontlight"),
                  "</div>", css="""
.zones { margin: 20px auto 12px; width: 300px; height: 300px; border: 2px solid var(--stroke); border-radius: var(--radius); display: flex; flex: none; }
.zones .z { flex: 1; display: flex; align-items: center; justify-content: center; font-size: var(--fs-xs); }
.zones .mid { background: var(--divider-v) left / 1px 100% no-repeat, var(--divider-v) right / 1px 100% no-repeat; }""")


@page("13-settings-power.html", "Settings, power")
def settings_power():
    return screen(strip(), header("Power"), '<div class="rows">',
                  row("Sleep after", value="10 min"),
                  setting("Lock screen shows", seg(["Book", "Image", "Art"], "Book")),
                  setting("Book cover", seg(["Crop", "Fit"], "Crop")),
                  '</div><div class="note" style="padding-bottom:32px">If the book is finished or has no cover, Kinda shows a random image from /.kinda/sleep/, then the built-in art.</div>')


@page("13-settings-about.html", "Settings, about")
def settings_about():
    return screen(strip(), header("About"), """<div class="facts" style="padding-top:16px">
 <div><span>Firmware</span><span>Kinda 0.3.0 (a1b2c3d)</span></div>
 <div><span>Battery</span><span>82%, not charging</span></div>
 <div><span>Device</span><span>Metalio E-Ink 4 Plus</span></div>
 <div><span>Wi-Fi address</span><span>192.168.1.23</span></div>
</div><div class="stor"><div class="s b">Storage</div><div class="progress" style="margin:14px 0 10px;height:24px"><i style="width:31%"></i></div>
<div class="s">9.8 GB used, 21.9 GB free</div></div>""", css=DETAILS_CSS + ".stor { padding: 32px; }")


# ---------------------------------------------------------------- fonts
FONT_CSS = """
.tabs { padding: 16px 32px 8px; flex: none; }
.frow { height: 150px; display: flex; align-items: center; gap: 16px; padding: 0 16px 0 32px;
  background: var(--divider) bottom center / calc(100% - 64px) 1px no-repeat; }
.frow .stack { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 4px; }
.frow .pv { font-size: 30px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.frow .btn { height: 80px; padding: 0 24px; font-size: var(--fs-s); }
.frow .progress { width: 160px; }
"""
FONT_LINK = '<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Bitter&family=EB+Garamond&family=Noto+Serif&family=Merriweather&family=Source+Serif+4&display=block">'


def font_row(name, meta, family, right):
    return (f'<div class="frow"><div class="stack"><div class="b">{name}</div><div class="xs">{meta}</div>'
            f'<div class="pv" style="font-family:\'{family}\'">Tiếng Việt, the quick fox</div></div>{right}</div>')


@page("14-fonts.html", "Fonts, installed")
def fonts():
    trash = f'<div class="iconbtn">{icon("trash")}</div>'
    return FONT_LINK + screen(strip(), header("Fonts"), f'<div class="tabs"><div class="tabs-u"><div class="on">Installed</div><div>Get fonts</div></div></div><div class="rows">',
                              font_row("Literata", "Default · 4 styles · 1.9 MB", "Literata", '<div class="iconbtn"></div>'),
                              font_row("Bitter", "2 styles · 0.6 MB", "Bitter", trash),
                              font_row("EB Garamond", "3 styles · 1.4 MB", "EB Garamond", trash),
                              font_row("Inter", "UI font · 2 styles · 0.8 MB", "Inter", '<div class="iconbtn"></div>'),
                              "</div>", pager(1, 1), css=FONT_CSS)


@page("14-fonts-get.html", "Fonts, get fonts with a download running")
def fonts_get():
    return FONT_LINK + screen(strip(), header("Fonts"), f'<div class="tabs"><div class="tabs-u"><div>Installed</div><div class="on">Get fonts</div></div></div><div class="rows">',
                              font_row("Merriweather", "4 styles · 2.1 MB", "Merriweather", '<div class="stack" style="flex:none;width:160px;align-items:flex-end"><div class="progress" ><i style="width:45%"></i></div><div class="xs">45%</div></div>'),
                              font_row("Noto Serif", "4 styles · 3.2 MB", "Noto Serif", f'<div class="btn">{icon("download")}Get</div>'),
                              font_row("Source Serif 4", "4 styles · 2.6 MB", "Source Serif 4", f'<div class="btn">{icon("download")}Get</div>'),
                              font_row("Bitter", "2 styles · 0.6 MB", "Bitter", f'<div class="xs" style="display:flex;align-items:center;gap:6px;padding-right:16px">{icon("check","i-s")}Installed</div>'),
                              font_row("EB Garamond", "3 styles · 1.4 MB", "EB Garamond", f'<div class="xs" style="display:flex;align-items:center;gap:6px;padding-right:16px">{icon("check","i-s")}Installed</div>'),
                              "</div>", pager(1, 3), css=FONT_CSS)


@page("14-fonts-offline.html", "Fonts, offline")
def fonts_offline():
    return screen(strip(wifi=False), header("Fonts"), f'<div class="tabs"><div class="tabs-u"><div>Installed</div><div class="on">Get fonts</div></div></div>',
                  f"""<div class="empty">{icon("wifi-off")}<h2>No Wi-Fi</h2><p>Connect to Wi-Fi to see the font list.</p>
<div class="btn primary">Wi-Fi settings</div></div>""", css=FONT_CSS)


@page("14-fonts-failed.html", "Fonts, download failed")
def fonts_failed():
    return FONT_LINK + screen(strip(), header("Fonts"), f'<div class="tabs"><div class="tabs-u"><div>Installed</div><div class="on">Get fonts</div></div></div><div class="rows">',
                              font_row("Merriweather", "Download failed", "Merriweather", '<div class="btn">Retry</div>'),
                              font_row("Noto Serif", "4 styles · 3.2 MB", "Noto Serif", f'<div class="btn">{icon("download")}Get</div>'),
                              font_row("Source Serif 4", "4 styles · 2.6 MB", "Source Serif 4", f'<div class="btn">{icon("download")}Get</div>'),
                              "</div>", pager(1, 3),
                              f'<div class="toast" style="bottom:120px">{icon("alert", "i inv-i")}Merriweather didn&#39;t download: the connection dropped.</div>',
                              css=FONT_CSS)


# ---------------------------------------------------------------- Wi-Fi
def net(name, sig, locked=True, sub=None, cls=""):
    lk = icon("lock", "i-s") if locked else ""
    s = f'<div class="stack"><div class="ell b">{name}</div><div class="sub">{sub}</div></div>' if sub else f'<div class="label">{name}</div>'
    return f'<div class="row {cls}">{s}{lk}{icon("signal-" + str(sig))}</div>'


@page("15-wifi.html", "Wi-Fi networks")
def wifi():
    return screen(strip(), header("Wi-Fi"), '<div class="rows">',
                  setting("Wi-Fi", toggle(True)),
                  '<div class="group">Connected</div>',
                  net("home-5G", 3, sub="Connected · 192.168.1.23"),
                  '<div class="group">Other networks</div>',
                  net("cafe-guest", 2, locked=False), net("Nhà Lan", 2), net("TP-LINK_4F21", 1), net("office", 1),
                  "</div>", pager(1, 2))


@page("15-wifi-network.html", "Wi-Fi, connected network")
def wifi_network():
    return screen(strip(), header("home-5G"), """<div class="facts" style="padding-top:16px">
 <div><span>Status</span><span>Connected</span></div><div><span>Signal</span><span>Strong</span></div>
 <div><span>Security</span><span>WPA2</span></div><div><span>Address</span><span>192.168.1.23</span></div></div>
<div class="acts"><div class="btn full">Disconnect</div><div class="btn full">""" + icon("trash") + "Forget network</div></div>", css=DETAILS_CSS)


KEY_CSS = """
.kb { position: absolute; left: 0; right: 0; bottom: 0; padding: 16px 6px 12px; background: #fff; border-top: 2px solid #000;
  display: flex; flex-direction: column; gap: 10px; }
.kr { display: flex; gap: 4px; justify-content: center; }
.k { width: 63px; height: 88px; border: 1px solid #000; border-radius: 10px; display: flex; align-items: center;
  justify-content: center; font-size: 32px; flex: none; }
.k.w { width: 100px; } .k.sp { flex: 1; } .k.done { width: 150px; font-size: var(--fs-s); font-weight: 600; }
.k.f { font-size: var(--fs-s); font-weight: 600; }
"""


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


@page("15-wifi-password.html", "Wi-Fi, password entry")
def wifi_password():
    return screen(strip(), header('Join "Nhà Lan"'), f"""<div style="padding:32px;display:flex;flex-direction:column;gap:16px">
<div class="s b">Password</div>
<div style="display:flex;gap:12px"><div class="field grow">hoa-sen-2024<span class="caret"></span></div><div class="btn" style="width:96px;padding:0">{icon("eye-off")}</div></div>
<div class="xs">Password shown. Tap the eye to hide it.</div></div>""", keyboard("lower", done="Join"),
                  css=KEY_CSS + ".caret { display: inline-block; width: 3px; height: 40px; background: #000; margin-left: 2px; }")


@page("15-wifi-wrong-password.html", "Wi-Fi, wrong password")
def wifi_wrong():
    return screen(strip(), header('Join "Nhà Lan"'), f"""<div style="padding:32px;display:flex;flex-direction:column;gap:16px">
<div class="s b">Password</div>
<div style="display:flex;gap:12px"><div class="field grow">hoa-sen-2042<span class="caret"></span></div><div class="btn" style="width:96px;padding:0">{icon("eye-off")}</div></div>
<div class="s" style="display:flex;gap:10px;align-items:center">{icon("alert","i-s")}<b>Wrong password.</b> Check it and try again.</div></div>""", keyboard("lower", done="Join"),
                  css=KEY_CSS + ".caret { display: inline-block; width: 3px; height: 40px; background: #000; margin-left: 2px; }")


# ---------------------------------------------------------------- keyboard
def search_top(text):
    return f"""<div style="padding:24px 32px;display:flex;gap:12px"><div class="field grow">{icon("search")}<span style="margin-left:12px">{text}</span><span class="caret"></span></div></div>"""


@page("16-keyboard-letters.html", "Keyboard, letters (library search)")
def kb_letters():
    return screen(strip(), header("Search library"), search_top("pride"),
                  f'<div class="blist">{lib_rows(BOOKS[:1])}</div><div class="note">1 match in titles and authors</div>',
                  keyboard("lower", pressed="e", done="Search"),
                  css=LIB_CSS + KEY_CSS + ".blist { flex: none; } .caret { display: inline-block; width: 3px; height: 40px; background: #000; margin-left: 2px; }")


@page("16-keyboard-shift.html", "Keyboard, shift on")
def kb_shift():
    return screen(strip(), header("Search library"), search_top("Pride"), keyboard("upper", done="Search"),
                  css=KEY_CSS + ".caret { display: inline-block; width: 3px; height: 40px; background: #000; margin-left: 2px; }")


@page("16-keyboard-symbols.html", "Keyboard, numbers and symbols")
def kb_symbols():
    return screen(strip(), header('Join "Nhà Lan"'), """<div style="padding:32px;display:flex;flex-direction:column;gap:16px">
<div class="s b">Password</div><div style="display:flex;gap:12px"><div class="field grow">••••••••<span class="caret"></span></div>
<div class="btn" style="width:96px;padding:0">""" + icon("eye") + "</div></div></div>", keyboard("symbols", done="Join"),
                  css=KEY_CSS + ".caret { display: inline-block; width: 3px; height: 40px; background: #000; margin-left: 2px; }")


# ---------------------------------------------------------------- file transfer
def qr(size=29, px=8, seed=3):
    """Placeholder QR pattern (does not scan). Firmware draws a real one."""
    rnd = random.Random(seed)
    cells = []
    def finder(x, y):
        return [(x + i, y + j) for i in range(7) for j in range(7)
                if i in (0, 6) or j in (0, 6) or (2 <= i <= 4 and 2 <= j <= 4)]
    fixed = set(finder(0, 0) + finder(size - 7, 0) + finder(0, size - 7))
    zone = {(x, y) for x in range(8) for y in range(8)} | {(x, y) for x in range(size - 8, size) for y in range(8)} | {(x, y) for x in range(8) for y in range(size - 8, size)}
    for x in range(size):
        for y in range(size):
            if (x, y) in fixed or ((x, y) not in zone and rnd.random() < 0.48):
                cells.append(f'<rect x="{x}" y="{y}" width="1" height="1"/>')
    return f'<svg width="{size * px}" height="{size * px}" viewBox="0 0 {size} {size}" shape-rendering="crispEdges">{"".join(cells)}</svg>'


@page("17-transfer.html", "File transfer, running")
def transfer():
    files = [("Middlemarch.epub", "1.8 MB"), ("Walden.epub", "420 KB"), ("Lục Vân Tiên.txt", "96 KB")]
    fr = "".join(f'<div class="row" style="height:80px">{icon("check","i-s")}<div class="label s">{n}</div><div class="value">{s}</div></div>' for n, s in files)
    return screen(strip(), header("File transfer", back=False), f"""
<div class="ft"><div class="s">Open this address in a browser on the same Wi-Fi:</div>
<div class="addr">http://192.168.1.23</div>
<div class="qrw">{qr()}<div class="s">Or scan the code with your phone.</div></div>
<div class="state">{icon("transfer","i-s")}One browser connected</div></div>
<div class="group">Received</div><div class="rows">{fr}</div>
<div style="padding:24px 32px"><div class="btn primary full">Stop</div></div>""", css="""
.ft { padding: 24px 32px 8px; display: flex; flex-direction: column; gap: 14px; }
.addr { font-size: 40px; font-weight: 600; border: 2px solid var(--stroke); border-radius: var(--radius); height: 96px;
  display: flex; align-items: center; justify-content: center; }
.qrw { display: flex; align-items: center; gap: 28px; }
.state { display: flex; align-items: center; gap: 10px; font-size: var(--fs-s); font-weight: 600; }""")


@page("17-transfer-no-wifi.html", "File transfer, no Wi-Fi")
def transfer_no_wifi():
    return screen(strip(wifi=False), header("File transfer"), f"""<div class="empty">{icon("wifi-off")}<h2>Wi-Fi is off</h2>
<p>File transfer needs Wi-Fi. Kinda joins your saved network and shows an address to open in a browser.</p>
<div class="btn primary">Wi-Fi settings</div></div>""")


# ---------------------------------------------------------------- frontlight
@page("18-frontlight.html", "Frontlight pull-down over the reader")
def frontlight():
    # Swipe down from the top edge, or hold HOME. Swipe up or tap below it to close.
    panel = f"""<div class="pull">
<div class="ph">{icon("sun")}<div class="grow b">Frontlight</div>{toggle(True)}</div>
<div class="lrow"><span class="s">Brightness</span><span class="s">40%</span></div>{slider(40)}
<div class="lrow"><span class="s">Warmth</span><span class="s">30%</span></div>{slider(30)}
<div class="handle"></div></div>"""
    return reader_body(extra=panel) + """<style>
.pull { position: absolute; left: 0; right: 0; top: 0; background: #fff; border-bottom: 2px solid #000;
  border-radius: 0 0 var(--radius) var(--radius); padding: 24px 24px 20px 32px; display: flex; flex-direction: column; gap: 4px; }
.pull .ph { display: flex; align-items: center; gap: 20px; height: 80px; padding-right: 8px; }
.pull .lrow { display: flex; justify-content: space-between; padding: 16px 8px 0 0; }
.pull .slider { margin-left: -16px; }
.handle { width: 72px; height: 4px; background: #000; border-radius: 2px; align-self: center; margin-top: 16px; }
</style>"""


# ---------------------------------------------------------------- dialogs and system states
@page("19-dialog-confirm.html", "Dialog, confirm")
def dialog_confirm():
    return screen(strip(), lib_header(), lib_filters(), f'<div class="blist">{lib_rows(BOOKS[:8])}</div>', pager(1, 27),
                  """<div class="dialog" style="top:380px"><h2>Delete "Moby-Dick"?</h2>
<p>The file and its progress are removed from the SD card. This can't be undone.</p>
<div class="actions"><div class="btn">Cancel</div><div class="btn primary">Delete</div></div></div>""", css=LIB_CSS)


@page("19-toast.html", "Toast message")
def toast():
    return screen(strip(), lib_header(), lib_filters(), f'<div class="blist">{lib_rows(BOOKS[:8])}</div>', pager(1, 27),
                  f'<div class="toast" style="bottom:120px">{icon("check", "i inv-i")}Marked "Frankenstein" as finished</div>', css=LIB_CSS)


@page("19-low-battery.html", "Low battery warning")
def low_battery():
    return reader_body(extra=f"""<div class="dialog" style="top:400px">
<div style="display:flex;gap:16px;align-items:center">{icon("battery-low")}<h2>Battery at 5%</h2></div>
<p>Charge Kinda soon. At 2% it saves your place and goes to sleep.</p>
<div class="actions"><div class="btn primary">OK</div></div></div>""")


@page("19-charging.html", "Charging")
def charging():
    return screen(strip(battery="64%", bat_icon="battery-charging"), lib_header(), lib_filters(),
                  f'<div class="blist">{lib_rows(BOOKS[:8])}</div>', pager(1, 27),
                  f'<div class="toast" style="bottom:120px">{icon("bolt", "i inv-i")}Charging, 64%</div>', css=LIB_CSS)


@page("19-sd-missing.html", "SD card missing or unreadable")
def sd_missing():
    return screen(strip(), f"""<div class="empty">{icon("sd")}<h2>Can't read the SD card</h2>
<p>Take the card out and put it back. If that doesn't help, check it on a computer. Kinda needs FAT32 or exFAT.</p>
<div class="btn primary">Try again</div></div>""")


@page("19-error-retry.html", "Error with retry")
def error_retry():
    return screen(details_body(), """<div class="dialog" style="top:380px">
<h2>Couldn't open this book</h2><p>The EPUB file is damaged: its table of contents is missing.</p>
<div class="actions"><div class="btn">Close</div><div class="btn primary">Retry</div></div></div>""", css=DETAILS_CSS)


# ---------------------------------------------------------------- output
TEMPLATE = """<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=684">
<title>Kinda: {title}</title>
<link rel="stylesheet" href="kinda.css">
</head><body><div class="screen"><div class="safe">{body}
</div></div></body></html>
"""

LOCK_TEMPLATE = """<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=684">
<title>Kinda: {title}</title>
<link rel="stylesheet" href="kinda.css">
</head><body><div class="screen">{body}
</div></body></html>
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
    for name, (title, fn) in PAGES.items():
        tpl = LOCK_TEMPLATE if name.startswith("01-") else TEMPLATE
        (OUT / name).write_text(tpl.format(title=title, body=fn()))
    (OUT / "index.html").write_text(index())
    print(f"wrote {len(PAGES)} screens and index.html")
