#!/usr/bin/env python3
"""Writes the list of fonts Kinda can download, and a picture of each.

    python3 tools/font_list.py

For each family in FAMILIES it downloads the four files from the font's own
repository, at a fixed commit, and checks that Kinda may offer them: the SIL
Open Font License, embedding allowed, the letters and punctuation of English and
its neighbours, and no variable font (Kinda reads none yet). A font may lack
Vietnamese letters: the list then says so, and so does Kinda. Then it writes
their sizes and SHA-256 to `net/src/fonts/list.rs`, which the firmware checks
each download against, and a line in each font to `ui/fonts/samples/`. Needs fontTools and Pillow.
"""

import hashlib
import io
import pathlib
import sys
import urllib.request

from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw, ImageFont

HOST = "raw.githubusercontent.com"
STYLES = ("Regular", "Italic", "Bold", "BoldItalic")
# The name in the font, the repository and commit, and its files in the order
# of STYLES, with {} for the style.
FAMILIES = [
    ("Atkinson Hyperlegible", "googlefonts/atkinson-hyperlegible/1cb311624b2ddf88e9e37873999d165a8cd28b46", "fonts/ttf/AtkinsonHyperlegible-{}.ttf", STYLES),
    ("Crimson Pro", "Fonthausen/CrimsonPro/475ca6a0469ba2bd9c2a3bbf038957099392c04d", "fonts/ttf/CrimsonPro-{}.ttf", STYLES),
    ("EB Garamond", "octaviopardo/EBGaramond12/106a4a6d377987459ae5e68673a4570f13b957fb", "fonts/ttf/EBGaramond-{}.ttf", STYLES),
    ("IBM Plex Serif", "IBM/plex/63f350c122ddcf6d36be39d1a363bb623e45533a", "packages/plex-serif/fonts/complete/ttf/IBMPlexSerif-{}.ttf", STYLES),
    ("Lora", "cyrealtype/Lora-Cyrillic/2d53b449b60e185b39f671b44fded83e0910ad30", "fonts/ttf/Lora-{}.ttf", STYLES),
    ("Merriweather", "SorkinType/Merriweather/4481226b336843648b5b2ee64f75737f262ded15", "fonts/ttf/Merriweather-{}.ttf", STYLES),
    ("Noto Sans", "notofonts/notofonts.github.io/0a1451a5c3f2aa196656118fa9ef1195a2186d7a", "fonts/NotoSans/hinted/ttf/NotoSans-{}.ttf", STYLES),
    ("Noto Serif", "notofonts/notofonts.github.io/0a1451a5c3f2aa196656118fa9ef1195a2186d7a", "fonts/NotoSerif/hinted/ttf/NotoSerif-{}.ttf", STYLES),
    ("Source Sans 3", "adobe-fonts/source-sans/6ff242b93a9b863cbe55a27630e0d2d26bcc11de", "TTF/SourceSans3-{}.ttf", ("Regular", "It", "Bold", "BoldIt")),
    ("Source Serif 4", "adobe-fonts/source-serif/80d3f8894c09c937bebfa9011247d2e1c79fd6f4", "TTF/SourceSerif4-{}.ttf", ("Regular", "It", "Bold", "BoldIt")),
    ("Spectral", "productiontype/Spectral/dbc06862d7030eedb1b01b60cdad8f6102f4ddfa", "fonts/ttf/Spectral-{}.ttf", STYLES),
    ("Vollkorn", "FAlthausen/Vollkorn-Typeface/38ab7a896bd6b163ac7f834ec696d6c68e5dedd6", "fonts/ttf/Vollkorn-{}.ttf", STYLES),
]
LICENSE = "This Font Software is licensed under the SIL Open Font License, Version 1.1"
# ASCII, Latin-1 but for the soft hyphen and the raised digits, and punctuation.
NEEDED = set(map(chr, [*range(0x20, 0x7F), *range(0xA1, 0xAD), *range(0xAE, 0x100)])) - set("¹²³") | set("‘’“”–—…€œŒ")
VIETNAMESE = set("ăâđêôơưĂÂĐÊÔƠƯàáãèéìíòóõùúýÀÁÃÈÉÌÍÒÓÕÙÚÝĩũĨŨ") | {chr(c) for c in range(0x1EA0, 0x1EFA)}
# `fonts::FAMILY_BUDGET` in ui/src/fonts/mod.rs.
BUDGET = 6 << 20
SAMPLE = "Tiếng Việt, the quick fox"
# For a font without Vietnamese letters.
SAMPLE_PLAIN = "The quick brown fox"
# What a sample row in `ui/src/screens/get_fonts.rs` holds, in pixels.
SAMPLE_SIZE = (400, 40)
SAMPLE_PX = 28

ROOT = pathlib.Path(__file__).resolve().parent.parent


def check(family, style, data):
    """Stops if Kinda can't offer the file. Returns whether it has Vietnamese."""
    font = TTFont(io.BytesIO(data))
    name = font["name"]
    found = name.getDebugName(16) or name.getDebugName(1)
    missing = [c for c in NEEDED if ord(c) not in font.getBestCmap()]
    problems = [
        found != family and f"it's called {found}",
        not (name.getDebugName(13) or "").startswith(LICENSE) and "it isn't under the Open Font License",
        # Bit 1: no embedding at all.
        font["OS/2"].fsType & 2 and "it may not be embedded",
        missing and f"it lacks {''.join(sorted(missing))}",
        "fvar" in font and "it's a variable font",
        bool(font["OS/2"].fsSelection & 1) != ("It" in style) and "it has another slant",
        font["OS/2"].usWeightClass != (700 if "Bold" in style else 400) and "it has another weight",
    ]
    if problems := [p for p in problems if p]:
        sys.exit(f"{family} {style}: {', '.join(problems)}")
    return all(ord(c) in font.getBestCmap() for c in VIETNAMESE)


def sample(data, text=SAMPLE):
    """`text` in the font, as ink: 0 is paper and 15 black, two pixels a byte."""
    font = ImageFont.truetype(io.BytesIO(data), SAMPLE_PX)
    width, height = SAMPLE_SIZE
    image = Image.new("L", SAMPLE_SIZE, 0)
    ImageDraw.Draw(image).text((0, height - 10), text, fill=255, font=font, anchor="ls")
    if font.getlength(text) > width:
        sys.exit("the sample is too wide")
    ink = [round(p / 17) for p in image.tobytes()]
    return bytes(a << 4 | b for a, b in zip(ink[::2], ink[1::2]))


def main():
    out = [
        "//! Written by `tools/font_list.py`: don't edit.",
        "",
        "use super::{File, Offer};",
        "",
        "/// By name.",
        "pub const OFFERS: &[Offer] = &[",
    ]
    samples = ROOT / "ui/fonts/samples"
    samples.mkdir(exist_ok=True)
    for family, repo, path, styles in FAMILIES:
        out += ["    Offer {", f'        name: "{family}",', "        files: ["]
        total, regular, vietnamese = 0, b"", True
        for style in styles:
            where = f"/{repo}/{path.format(style)}"
            data = urllib.request.urlopen(f"https://{HOST}{where}", timeout=60).read()
            vietnamese &= check(family, style, data)
            total += len(data)
            digest = ", ".join(f"0x{b:02x}" for b in hashlib.sha256(data).digest())
            out += ["            File {", f'                path: "{where}",', f"                size: {len(data):_},", f"                sha256: [{digest}],", "            },"]
            if style == "Regular":
                regular = data
        (samples / f"{family.replace(' ', '')}.bin").write_bytes(sample(regular, SAMPLE if vietnamese else SAMPLE_PLAIN))
        if total > BUDGET:
            sys.exit(f"{family} is larger than Kinda loads")
        out += ["        ],", f"        vietnamese: {str(vietnamese).lower()},", "    },"]
        print(f"{family}: {total:,} bytes")
    # Built in, and first among the installed.
    (samples / "Literata.bin").write_bytes(sample((ROOT / "ui/fonts/Literata-Regular.ttf").read_bytes()))
    out += ["];", ""]
    (ROOT / "net/src/fonts/list.rs").write_text("\n".join(out))


if __name__ == "__main__":
    main()
