"""Writes the reader's test archives: sample.zip, tiny3.epub (EPUB 3 with a
nav document), tiny2.epub (EPUB 2, NCX only) and cover.epub (tiny3 with an
image-only cover page first). Run from this folder:
python3 make.py. The content is written for these tests."""
import zipfile

with zipfile.ZipFile('sample.zip', 'w') as z:
    z.writestr(zipfile.ZipInfo('a.txt'), 'hello', compress_type=zipfile.ZIP_STORED)
    z.writestr('b.txt', 'hello hello hello hello', compress_type=zipfile.ZIP_DEFLATED)

CONTAINER = '''<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>'''


def opf(nav, cover=False):
    nav_item = '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>' if nav else ''
    return f'''<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title>Tiếng Việt &amp; Friends</dc:title><dc:creator>Kinda Tests</dc:creator></metadata>
<manifest>{nav_item}
<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
<item id="css" href="css/style.css" media-type="text/css"/>
<item id="c1" href="text/chapter%201.xhtml" media-type="application/xhtml+xml"/>
<item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
<item id="img" href="images/a.jpg" media-type="image/jpeg"/></manifest>
<item id="cover" href="text/cover.xhtml" media-type="application/xhtml+xml"/>
<spine toc="ncx">{'<itemref idref="cover"/>' if cover else ''}<itemref idref="c1"/><itemref idref="c2"/></spine></package>'''


NAV = '''<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
<nav epub:type="landmarks"><ol><li><a href="text/ch2.xhtml">Wrong nav</a></li></ol></nav>
<nav epub:type="toc"><ol><li><a href="text/chapter%201.xhtml">One</a><ol><li><a href="text/chapter%201.xhtml#part"><span>One, part B</span></a></li></ol></li>
<li><a href="text/ch2.xhtml">Two</a></li></ol></nav></body></html>'''
NCX = '''<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>
<navPoint id="n1"><navLabel><text>Chapter One</text></navLabel><content src="text/chapter%201.xhtml"/>
<navPoint id="n2"><navLabel><text>Part B</text></navLabel><content src="text/chapter%201.xhtml#part"/></navPoint></navPoint>
<navPoint id="n3"><navLabel><text>Chapter Two</text></navLabel><content src="text/ch2.xhtml"/></navPoint></navMap></ncx>'''
CSS = '''p { text-indent: 0; margin: 0 } p.indent { text-indent: 1.5em } .center { text-align: center } .hide { display: none }'''
C1 = '''<?xml version="1.0" encoding="utf-8"?><!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title><style>p{color:red}</style></head>
<body><h1>Chapter One</h1><p>First &amp; <i>italic</i> and <b>bold</b>&nbsp;text.</p>
<p class="indent">Second paragraph,<br/>with a break.</p><p class="hide">Hidden.</p>
<blockquote><p>A quote.</p></blockquote><ul><li>Apple</li><li>Pear</li></ul><ol><li>First</li><li>Second</li></ol>
<hr/><p class="center"><img src="../images/a.jpg" alt="A map"/></p><h2 id="part">Part B</h2><p>Vie&#x323;&#x302;t text.</p></body></html>'''
C2 = '''<html><body><p>Chapter two text goes here.</p></body></html>'''

COVER = '''<html><body><div><img src="../images/a.jpg"/></div></body></html>'''

for name, with_nav, cover in (('tiny3.epub', True, False), ('tiny2.epub', False, False), ('cover.epub', True, True)):
    with zipfile.ZipFile(name, 'w') as z:
        z.writestr(zipfile.ZipInfo('mimetype'), 'application/epub+zip', compress_type=zipfile.ZIP_STORED)
        files = [('META-INF/container.xml', CONTAINER), ('OEBPS/content.opf', opf(with_nav, cover)), ('OEBPS/toc.ncx', NCX),
                 ('OEBPS/css/style.css', CSS), ('OEBPS/text/chapter 1.xhtml', C1), ('OEBPS/text/ch2.xhtml', C2)]
        if with_nav:
            files.append(('OEBPS/nav.xhtml', NAV))
        if cover:
            files.append(('OEBPS/text/cover.xhtml', COVER))
        for path, text in files:
            z.writestr(path, text, compress_type=zipfile.ZIP_DEFLATED)

# Covers (M4): an EPUB 2 whose cover is named by a meta (JPEG), and an EPUB 3
# whose cover item is marked cover-image (PNG with alpha). Pillow draws them.
import io
from PIL import Image


def picture(fmt, mode, size):
    img = Image.new(mode, size)
    w, h = size
    for y in range(h):
        for x in range(w):
            v = (x * 255) // (w - 1)
            img.putpixel((x, y), v if mode == 'L' else (v, v, v, 255) if mode == 'RGBA' else (v, v, v))
    buf = io.BytesIO()
    img.save(buf, fmt)
    return buf.getvalue()


def cover_epub(name, version, meta, item_props, image_name, image):
    media = 'image/jpeg' if image_name.endswith('.jpg') else 'image/png'
    opf2 = f'''<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="{version}"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title>Covered</dc:title><dc:creator>Kinda Tests</dc:creator>{meta}</metadata>
<manifest><item id="c1" href="text/chapter%201.xhtml" media-type="application/xhtml+xml"/>
<item id="pic" href="images/{image_name}" media-type="{media}"{item_props}/></manifest>
<spine><itemref idref="c1"/></spine></package>'''
    with zipfile.ZipFile(name, 'w', zipfile.ZIP_DEFLATED) as z:
        z.writestr(zipfile.ZipInfo('mimetype'), 'application/epub+zip', compress_type=zipfile.ZIP_STORED)
        z.writestr('META-INF/container.xml', CONTAINER)
        z.writestr('OEBPS/content.opf', opf2)
        z.writestr('OEBPS/text/chapter 1.xhtml', C1)
        z.writestr(f'OEBPS/images/{image_name}', image)


cover_epub('cover2.epub', '2.0', '<meta name="cover" content="pic"/>', '', 'front.jpg', picture('JPEG', 'RGB', (60, 90)))
cover_epub('cover3.epub', '3.0', '', ' properties="cover-image"', 'front.png', picture('PNG', 'RGBA', (40, 40)))
cover_epub('cover-named.epub', '2.0', '', '', 'Cover.jpg', picture('JPEG', 'L', (30, 30)))

# Extreme shapes for the cover scaler: a 400 × 2 strip and a 2 × 400 one.
for name, size in (('wide.png', (400, 2)), ('tall.png', (2, 400))):
    with open(name, 'wb') as f:
        f.write(picture('PNG', 'L', size))

# A cover that can't be decoded (JPEG magic, then garbage): the library must
# remember it as no cover, not queue the book forever.
cover_epub('cover-bad.epub', '2.0', '<meta name="cover" content="pic"/>', '', 'front.jpg', b'\xff\xd8\xff' + b'garbage' * 10)

# Progressive JPEGs too big to decode whole (1600 × 2400): the cover module
# decodes their first pass only, an eighth of the size. A left-to-right ramp
# with a black top-left quarter; colour 4:2:0, gray, and one with restart
# markers every 7 blocks.
def big_progressive(mode, **options):
    ramp = Image.linear_gradient('L').rotate(90, expand=True).resize((1600, 2400))
    ramp.paste(0, (0, 0, 800, 1200))
    img = ramp.convert(mode)
    buf = io.BytesIO()
    img.save(buf, 'JPEG', progressive=True, quality=75, **options)
    return buf.getvalue()


for name, mode, options in (('prog-rgb.jpg', 'RGB', {}), ('prog-gray.jpg', 'L', {}), ('prog-rst.jpg', 'RGB', {'restart_marker_blocks': 7})):
    with open(name, 'wb') as f:
        f.write(big_progressive(mode, **options))
