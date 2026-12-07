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
