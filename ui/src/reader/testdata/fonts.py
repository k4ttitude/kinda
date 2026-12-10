"""Writes book-sans.ttf, fonts.epub and sheets.epub, the test books for Book fonts and
hyphenation. Run from this folder: python3 fonts.py (needs fontTools).

book-sans.ttf is Inter Regular (OFL, ../../../fonts/Inter-LICENSE.txt) cut
down to printable ASCII, so a word like "Việt" needs the reader's font.
fonts.epub embeds it as the family "Book Sans", scrambled with the IDPF
scheme, and again as "Adobe Sans", scrambled with Adobe's. It also names a
bold face whose file is missing, a font file that is garbage, and one
encrypted with an algorithm Kinda can't undo. Its text is English with long
words, for hyphenation."""
import hashlib
import subprocess
import zipfile

subprocess.run(['pyftsubset', '../../../fonts/Inter-Regular.ttf', '--unicodes=U+0020-007E', '--output-file=book-sans.ttf',
                '--no-hinting', '--desubroutinize', '--layout-features=kern', '--name-IDs=*'], check=True)
FONT = open('book-sans.ttf', 'rb').read()
UID = 'urn:uuid:6f1c2d3e-4a5b-4c6d-8e7f-90a1b2c3d4e5'


def idpf(data):
    key = hashlib.sha1(''.join(UID.split()).encode()).digest()
    return bytes(b ^ key[i % 20] if i < 1040 else b for i, b in enumerate(data))


def adobe(data):
    key = bytes.fromhex(UID[len('urn:uuid:'):].replace('-', ''))
    return bytes(b ^ key[i % 16] if i < 1024 else b for i, b in enumerate(data))


CONTAINER = '''<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>'''
ENCRYPTION = '''<?xml version="1.0"?><encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
<enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/><enc:CipherData><enc:CipherReference URI="OEBPS/fonts/sans.ttf"/></enc:CipherData></enc:EncryptedData>
<enc:EncryptedData><enc:EncryptionMethod Algorithm="http://ns.adobe.com/pdf/enc#RC"/><enc:CipherData><enc:CipherReference URI="OEBPS/fonts/adobe.ttf"/></enc:CipherData></enc:EncryptedData>
<enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/><enc:CipherData><enc:CipherReference URI="OEBPS/fonts/locked.ttf"/></enc:CipherData></enc:EncryptedData>
</encryption>'''
OPF = f'''<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="isbn">9780000000000</dc:identifier><dc:identifier id="bookid">{UID}</dc:identifier>
<dc:title>Embedded Fonts</dc:title><dc:creator>Kinda Tests</dc:creator><dc:language>en-US</dc:language></metadata>
<manifest><item id="css" href="css/book.css" media-type="text/css"/>
<item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>
<item id="c2" href="text/c2.xhtml" media-type="application/xhtml+xml"/></manifest>
<spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>'''
CSS = '''@font-face { font-family: "Book Sans"; src: url(../fonts/sans.ttf) }
@font-face { font-family: "Book Sans"; font-weight: bold; src: url(../fonts/missing-bold.ttf) }
@font-face { font-family: "Adobe Sans"; src: url("../fonts/adobe.ttf") }
@font-face { font-family: Broken; src: url(../fonts/broken.ttf) }
@font-face { font-family: Locked; src: url(../fonts/locked.ttf) }
body { font-family: "Book Sans", sans-serif } h1 { font-family: "Adobe Sans" }
.broken { font-family: Broken } .locked { font-family: Locked } .plain { font-family: serif }'''
LONG = ('Notwithstanding the extraordinarily uncharacteristic circumstances, the representatives of the international '
        'telecommunications consortium acknowledged that their responsibilities included the internationalization of '
        'incomprehensibilities, the institutionalization of counterrevolutionary misunderstandings, and the '
        'characterization of electroencephalographic measurements as uncontroversially indistinguishable from '
        'disproportionately hyperbolic conceptualizations. ')
C1 = f'''<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title></head><body>
<h1>Embedded Fonts</h1>
<p>This paragraph is set in Book Sans, the book's own font, unscrambled from its IDPF key. <b>Bold</b> has no file, so Book Sans is made bold.</p>
<p>A word it lacks, Tiếng Việt, draws in the reader's font.</p>
<p class="broken">This paragraph names a font file that is garbage, and falls back to the reader's font.</p>
<p class="locked">This paragraph names an encrypted font, and falls back to the reader's font.</p>
<p class="plain">This paragraph asks for serif: the reader's font.</p>
<p>{LONG * 3}</p></body></html>'''
C2 = f'''<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Two</title></head><body>
<h1>Long Words</h1><p>{LONG * 6}</p><p>Soft hyphens: extra&#xAD;ordinarily, in&#xAD;com&#xAD;pre&#xAD;hen&#xAD;si&#xAD;bil&#xAD;i&#xAD;ties.</p></body></html>'''

with zipfile.ZipFile('fonts.epub', 'w') as z:
    def add(path, data, method=zipfile.ZIP_DEFLATED):
        # A fixed date, so the file only changes when its content does.
        z.writestr(zipfile.ZipInfo(path, (2026, 12, 10, 0, 0, 0)), data, compress_type=method)
    add('mimetype', 'application/epub+zip', zipfile.ZIP_STORED)
    add('META-INF/container.xml', CONTAINER)
    add('META-INF/encryption.xml', ENCRYPTION)
    add('OEBPS/content.opf', OPF)
    add('OEBPS/css/book.css', CSS)
    add('OEBPS/text/c1.xhtml', C1)
    add('OEBPS/text/c2.xhtml', C2)
    add('OEBPS/fonts/sans.ttf', idpf(FONT))
    add('OEBPS/fonts/adobe.ttf', adobe(FONT))
    add('OEBPS/fonts/broken.ttf', b'\x00\x01\x00\x00' + b'garbage' * 40)
    add('OEBPS/fonts/locked.ttf', FONT)

# sheets.epub: 30 stylesheets of about 260 KB each, 7.8 MB in all (deflated
# to about 1 KB each).
# The first names the family, the last declares it: the reader must find
# fonts across sheets without keeping every sheet in memory at once.
SHEETS = 30
OPF2 = OPF.replace('<item id="css" href="css/book.css" media-type="text/css"/>',
                   ''.join(f'<item id="s{i}" href="css/s{i}.css" media-type="text/css"/>' for i in range(SHEETS)))
FILLER = '/* filler, as long as a sheet with fonts inlined as data: URLs */\n'
with zipfile.ZipFile('sheets.epub', 'w') as z:
    def add(path, data, method=zipfile.ZIP_DEFLATED):
        z.writestr(zipfile.ZipInfo(path, (2026, 12, 10, 0, 0, 0)), data, compress_type=method)
    add('mimetype', 'application/epub+zip', zipfile.ZIP_STORED)
    add('META-INF/container.xml', CONTAINER)
    add('META-INF/encryption.xml', ENCRYPTION)
    add('OEBPS/content.opf', OPF2)
    for i in range(SHEETS):
        rules = FILLER * 4000
        if i == 0:
            rules += 'body { font-family: "Book Sans" }\n'
        if i == SHEETS - 1:
            rules += '@font-face { font-family: "Book Sans"; src: url(../fonts/sans.ttf) }\n'
        add(f'OEBPS/css/s{i}.css', rules)
    add('OEBPS/text/c1.xhtml', C1)
    add('OEBPS/text/c2.xhtml', C2)
    add('OEBPS/fonts/sans.ttf', idpf(FONT))
