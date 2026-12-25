#!/usr/bin/env python3
"""Makes the StarDict files the dictionary tests use, next to this script.
Every text here was written for these tests."""

import pathlib
import struct
import zlib

HERE = pathlib.Path(__file__).parent


def dictzip(data: bytes, chunk: int) -> bytes:
    packer = zlib.compressobj(9, zlib.DEFLATED, -15)
    parts = []
    for i in range(0, len(data), chunk):
        last = i + chunk >= len(data)
        parts.append(packer.compress(data[i:i + chunk]) + packer.flush(zlib.Z_FINISH if last else zlib.Z_FULL_FLUSH))
    table = struct.pack("<HHH", 1, chunk, len(parts)) + b"".join(struct.pack("<H", len(p)) for p in parts)
    extra = b"RA" + struct.pack("<H", len(table)) + table
    head = b"\x1f\x8b\x08\x0c" + bytes(6) + struct.pack("<H", len(extra)) + extra + b"test.dict\0"
    return head + b"".join(parts) + struct.pack("<II", zlib.crc32(data), len(data))


def stardict(name: str, entries: dict[str, str], synonyms: dict[str, str], kind: str, packed: bool) -> None:
    order = lambda w: (w.encode().lower(), w.encode())
    words = sorted(entries, key=order)
    data = b""
    index = b""
    for word in words:
        text = entries[word].encode()
        index += word.encode() + b"\0" + struct.pack(">II", len(data), len(text))
        data += text
    folder = HERE / name
    folder.mkdir(exist_ok=True)
    (folder / f"{name}.idx").write_bytes(index)
    ifo = f"StarDict's dict ifo file\nversion=2.4.2\nwordcount={len(words)}\nidxfilesize={len(index)}\nbookname=Kinda test ({name})\nsametypesequence={kind}\n"
    if synonyms:
        syn = b"".join(w.encode() + b"\0" + struct.pack(">I", words.index(synonyms[w])) for w in sorted(synonyms, key=order))
        (folder / f"{name}.syn").write_bytes(syn)
        ifo += f"synwordcount={len(synonyms)}\n"
    (folder / f"{name}.ifo").write_text(ifo)
    if packed:
        (folder / f"{name}.dict.dz").write_bytes(dictzip(data, 500))
    else:
        (folder / f"{name}.dict").write_bytes(data)


def html(parts: list[tuple[str, list[tuple[str, str]]]]) -> str:
    out = ""
    for part, meanings in parts:
        items = "".join(f"<li>{m}" + (f"<br><i>{ex}</i>" if ex else "") + "</li>" for m, ex in meanings)
        out += f"<h3>{part}</h3><ol>{items}</ol>"
    return out


ENGLISH = {
    "acknowledge": html([("verb", [
        ("To accept or admit that something is true.", "She acknowledged her mistake."),
        ("To show that you have noticed someone.", "He acknowledged us with a nod."),
        ("To say that you have received something.", "Please acknowledge this letter."),
        ("To thank someone in public for their help.", ""),
    ])]),
    "other": html([("adjective", [
        ("Used for a person or thing that is not the one already mentioned.", "I read the other book first."),
        ("Used for the second of two.", "the other side of the road"),
        ("More of the same kind.", "Are there any other questions?"),
    ]), ("noun", [("The remaining person or thing.", "One stayed and the other left.")])]),
    "reply": html([("verb", [
        ("To say or write something as an answer.", "She replied that she was busy."),
        ("To do something as a response.", "He replied with a smile."),
    ])]),
    "truth": html([("noun", [("What is true, not made up.", "Tell me the truth.")])]),
    "benet": html([("noun", [("A made-up entry close to another name.", "")])]),
    "bonnet": html([("noun", [("A hat tied under the chin.", "")])]),
    "Polish": html([("adjective", [("From Poland.", "")])]),
    "polish": html([("verb", [("To rub something until it shines.", "")])]),
    "naïve": html([("adjective", [("Too ready to believe what others say.", "")])]),
    "well-known": html([("adjective", [("Known by many people.", "")])]),
    "word": html([("noun", [("A unit of language.", "")])]),
    "be": html([("verb", [("To exist.", "")])]),
}
SYNONYMS = {"was": "be", "were": "be", "replies": "reply"}
VIETNAMESE = {
    "đẹp": "tính từ\n1. Có hình thức làm cho người ta thích nhìn.",
    "sáng": "danh từ\n1. Khoảng thời gian từ lúc mặt trời mọc đến gần trưa.",
    "trời": "danh từ\n1. Khoảng không gian nhìn thấy ở trên đầu.",
}

if __name__ == "__main__":
    (HERE / "lines.dict.dz").write_bytes(dictzip(b"".join(b"line %04d\n" % i for i in range(5000)), 1000))
    stardict("english", ENGLISH, SYNONYMS, "h", True)
    stardict("viet", VIETNAMESE, {}, "m", False)
