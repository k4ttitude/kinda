"""Writes big.epub, the test book for entering a very large chapter: a short
chapter, one over `BIG_CHAPTER_BYTES` (ui/src/reader/mod.rs), and a short one,
with contents; and big-cover.epub, the same with a picture for its first
chapter, so it opens at the big one. Run from this folder: python3 big.py. The dates are fixed, so
it writes the same bytes each time."""
import zipfile

CONTAINER = '''<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>'''
OPF = '''<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="bookid">urn:kinda:big</dc:identifier><dc:title>A Big Chapter</dc:title><dc:creator>Kinda Tests</dc:creator><dc:language>en</dc:language></metadata>
<manifest><item id="nav" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/>
<item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
<item id="c3" href="c3.xhtml" media-type="application/xhtml+xml"/></manifest>
<spine><itemref idref="c1"/><itemref idref="c2"/><itemref idref="c3"/></spine></package>'''
TITLES = ['Before', 'The big one', 'After']
NAV = ('<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol>'
       + ''.join(f'<li><a href="c{i}.xhtml">{t}</a></li>' for i, t in enumerate(TITLES, 1)) + '</ol></nav></body></html>')
LINE = '<p>The road went on past the last house and nobody on it looked back.</p>\n'


def chapter(title, paragraphs):
    return (f'<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title></head><body>'
            f'<h1>{title}</h1>\n{LINE * paragraphs}</body></html>')


COVER = ('<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Cover</title></head>'
         '<body><img src="cover.png" alt=""/></body></html>')


def write(path, first):
    with zipfile.ZipFile(path, 'w') as z:
        def add(name, text, how=zipfile.ZIP_DEFLATED):
            z.writestr(zipfile.ZipInfo(name, (2026, 12, 23, 0, 0, 0)), text, how, 9)

        add('mimetype', 'application/epub+zip', zipfile.ZIP_STORED)
        add('META-INF/container.xml', CONTAINER)
        add('content.opf', OPF)
        add('nav.xhtml', NAV)
        add('c1.xhtml', first)
        add('c2.xhtml', chapter(TITLES[1], 8000))
        add('c3.xhtml', chapter(TITLES[2], 2))


write('big.epub', chapter(TITLES[0], 2))
write('big-cover.epub', COVER)
