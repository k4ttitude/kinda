#!/usr/bin/env python3
"""Writes the list of fonts Kinda can download, and a picture of each.

    python3 tools/font_list.py

For each family in FAMILIES it downloads the four files from the font's own
repository, at a fixed commit, and checks that Kinda may offer them: the SIL
Open Font License, embedding allowed, every Vietnamese letter, and no variable
font (Kinda reads none yet). Then it writes their sizes and SHA-256 to
`net/src/fonts/list.rs`, which the firmware checks each download against, and
a line in each font to `ui/fonts/samples/`. Needs fontTools and Pillow.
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
    ("Crimson Pro", "Fonthausen/CrimsonPro/475ca6a0469ba2bd9c2a3bbf038957099392c04d", "fonts/ttf/CrimsonPro-{}.ttf", STYLES),
    ("EB Garamond", "octaviopardo/EBGaramond12/106a4a6d377987459ae5e68673a4570f13b957fb", "fonts/ttf/EBGaramond-{}.ttf", STYLES),
    ("Lora", "cyrealtype/Lora-Cyrillic/2d53b449b60e185b39f671b44fded83e0910ad30", "fonts/ttf/Lora-{}.ttf", STYLES),
    ("Merriweather", "SorkinType/Merriweather/4481226b336843648b5b2ee64f75737f262ded15", "fonts/ttf/Merriweather-{}.ttf", STYLES),
    ("Noto Serif", "notofonts/notofonts.github.io/0a1451a5c3f2aa196656118fa9ef1195a2186d7a", "fonts/NotoSerif/hinted/ttf/NotoSerif-{}.ttf", STYLES),
    ("Source Serif 4", "adobe-fonts/source-serif/80d3f8894c09c937bebfa9011247d2e1c79fd6f4", "TTF/SourceSerif4-{}.ttf", ("Regular", "It", "Bold", "BoldIt")),
]
LICENSE = "This Font Software is licensed under the SIL Open Font License, Version 1.1"
VIETNAMESE = set("ăâđêôơưĂÂĐÊÔƠƯàáãèéìíòóõùúýÀÁÃÈÉÌÍÒÓÕÙÚÝĩũĨŨ") | {chr(c) for c in range(0x1EA0, 0x1EFA)}
# `fonts::FAMILY_BUDGET` in ui/src/fonts/mod.rs.
BUDGET = 6 << 20
SAMPLE = "Tiếng Việt, the quick fox"
# What a sample row in `ui/src/screens/get_fonts.rs` holds, in pixels.
SAMPLE_SIZE = (400, 40)
SAMPLE_PX = 28

ROOT = pathlib.Path(__file__).resolve().parent.parent


def check(family, style, data):
    font = TTFont(io.BytesIO(data))
    name = font["name"]
    found = name.getDebugName(16) or name.getDebugName(1)
    missing = [c for c in VIETNAMESE if ord(c) not in font.getBestCmap()]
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


def sample(data):
    """SAMPLE in the font, as ink: 0 is paper and 15 black, two pixels a byte."""
    font = ImageFont.truetype(io.BytesIO(data), SAMPLE_PX)
    width, height = SAMPLE_SIZE
    image = Image.new("L", SAMPLE_SIZE, 0)
    ImageDraw.Draw(image).text((0, height - 10), SAMPLE, fill=255, font=font, anchor="ls")
    if font.getlength(SAMPLE) > width:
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
        total = 0
        for style in styles:
            where = f"/{repo}/{path.format(style)}"
            data = urllib.request.urlopen(f"https://{HOST}{where}", timeout=60).read()
            check(family, style, data)
            total += len(data)
            digest = ", ".join(f"0x{b:02x}" for b in hashlib.sha256(data).digest())
            out += ["            File {", f'                path: "{where}",', f"                size: {len(data):_},", f"                sha256: [{digest}],", "            },"]
            if style == "Regular":
                (samples / f"{family.replace(' ', '')}.bin").write_bytes(sample(data))
        if total > BUDGET:
            sys.exit(f"{family} is larger than Kinda loads")
        out += ["        ],", "    },"]
        print(f"{family}: {total:,} bytes")
    # Built in, and first among the installed.
    (samples / "Literata.bin").write_bytes(sample((ROOT / "ui/fonts/Literata-Regular.ttf").read_bytes()))
    out += ["];", ""]
    (ROOT / "net/src/fonts/list.rs").write_text("\n".join(out))


if __name__ == "__main__":
    main()
