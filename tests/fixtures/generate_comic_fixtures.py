#!/usr/bin/env python3
"""Synthetic comic fixtures: CBZ (zip), CBR (RAR5, stored), and a .cbr that is really a zip.

RAR is a proprietary format with no free encoder, but RAR5 "store" archives (no compression)
are fully documented (https://www.rarlab.com/technote.htm), so this writes them directly.
Usage: generate_comic_fixtures.py OUT_DIR

Starfall Rangers 001.cbz: 11 pages stored out of order (page10 before page2 as plain strings),
page 6 a double-width spread (ComicInfo DoublePage), plus a __MACOSX resource fork to skip.
Moon Garden v01.cbr: a real RAR5 archive, right to left (Manga=YesAndRightToLeft), 6 pages.
Starfall Rangers 002.cbr: a zip named .cbr, no ComicInfo, pages in a folder.
"""

import io
import struct
import sys
import zipfile
import zlib
from pathlib import Path


def vint(n: int) -> bytes:
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def rar_block(htype: int, hflags: int, fields: bytes, data: bytes = b"") -> bytes:
    body = vint(htype) + vint(hflags)
    if hflags & 0x02:
        body += vint(len(data))
    body += fields
    sized = vint(len(body)) + body
    return struct.pack("<I", zlib.crc32(sized) & 0xFFFFFFFF) + sized + data


def write_rar5(path: Path, files: list[tuple[str, bytes]]) -> None:
    out = bytearray(b"Rar!\x1a\x07\x01\x00")
    out += rar_block(1, 0, vint(0))  # main archive header, no flags
    for name, data in files:
        name_b = name.encode()
        fields = (
            vint(0x0004)  # file flags: data CRC32 present
            + vint(len(data))  # unpacked size
            + vint(0x20)  # attributes (archive)
            + struct.pack("<I", zlib.crc32(data) & 0xFFFFFFFF)
            + vint(0)  # compression: version 0, store, 128 KB dictionary
            + vint(1)  # host OS: Unix
            + vint(len(name_b))
            + name_b
        )
        out += rar_block(2, 0x02, fields, data)
    out += rar_block(5, 0, vint(0))  # end of archive
    path.write_bytes(bytes(out))


DIGITS = {
    "0": ("111", "101", "101", "101", "111"), "1": ("010", "110", "010", "010", "111"),
    "2": ("111", "001", "111", "100", "111"), "3": ("111", "001", "111", "001", "111"),
    "4": ("101", "101", "111", "001", "001"), "5": ("111", "100", "111", "001", "111"),
    "6": ("111", "100", "111", "101", "111"), "7": ("111", "001", "010", "010", "010"),
    "8": ("111", "101", "111", "101", "111"), "9": ("111", "101", "111", "001", "111"),
}
PAPER, INK = (245, 242, 232), (24, 24, 32)


def png(width: int, height: int, rgb: tuple[int, int, int], label: int) -> bytes:
    """A page: a colored panel on paper, with its page number (`label + 1`) drawn large."""
    text = str(label + 1)
    scale = max(2, min(width // (4 * len(text) + 2), height // 10))
    x0 = (width - (4 * len(text) - 1) * scale) // 2
    y0 = (height - 5 * scale) // 2
    margin = max(4, width // 16)
    rows = []
    for y in range(height):
        row = bytearray()
        gy = (y - y0) // scale
        for x in range(width):
            c = PAPER if x < margin or x >= width - margin or y < margin or y >= height - margin else rgb
            gx = (x - x0) // scale
            if 0 <= gy < 5 and gx >= 0 and gx % 4 != 3 and gx // 4 < len(text) and y >= y0 and x >= x0:
                if DIGITS[text[gx // 4]][gy][gx % 4] == "1":
                    c = INK
            row += bytes(c)
        rows.append(b"\x00" + bytes(row))
    raw = zlib.compress(b"".join(rows), 9)

    def chunk(t: bytes, d: bytes) -> bytes:
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", raw) + chunk(b"IEND", b"")


COLORS = [(220, 60, 60), (60, 160, 90), (60, 110, 220), (230, 180, 40), (150, 80, 200), (40, 190, 200)]


def comic_info(series: str, number: str, title: str, writer: str, year: int, manga: bool, pages: int,
               double: tuple[int, ...] = ()) -> bytes:
    def page(i: int) -> str:
        attrs = f' Image="{i}"'
        if i == 0:
            attrs += ' Type="FrontCover"'
        if i in double:
            attrs += ' DoublePage="true"'
        return f"<Page{attrs}/>"

    page_xml = "".join(page(i) for i in range(pages))
    return f"""<?xml version="1.0" encoding="utf-8"?>
<ComicInfo xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Title>{title}</Title>
  <Series>{series}</Series>
  <Number>{number}</Number>
  <Writer>{writer}</Writer>
  <Year>{year}</Year>
  <PageCount>{pages}</PageCount>
  <Manga>{"YesAndRightToLeft" if manga else "No"}</Manga>
  <Pages>{page_xml}</Pages>
</ComicInfo>
""".encode()


def pages(n: int, w: int = 120, h: int = 180, prefix: str = "page") -> list[tuple[str, bytes]]:
    # Names that sort wrong as plain strings (page10 before page2) to prove natural sorting.
    return [(f"{prefix}{i + 1}.png", png(w, h, COLORS[i % len(COLORS)], i)) for i in range(n)]


def main() -> None:
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)

    # 1. CBZ with ComicInfo, 11 pages (page10/page11 test natural order).
    p = pages(11)
    p[5] = (p[5][0], png(240, 180, COLORS[5], 5))  # page6: a two-page spread
    with zipfile.ZipFile(out / "Starfall Rangers 001.cbz", "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("ComicInfo.xml", comic_info("Starfall Rangers", "1", "First Light", "Ada Vance", 2021, False, 11,
                                               double=(5,)))
        for name, data in reversed(p):
            z.writestr(name, data)
        z.writestr("__MACOSX/._page1.png", b"junk")

    # 2. A right-to-left manga volume as a real RAR5 (stored) archive.
    write_rar5(
        out / "Moon Garden v01.cbr",
        [("ComicInfo.xml", comic_info("Moon Garden", "1", "Seeds", "Rin Aoki", 2019, True, 6))]
        + pages(6, prefix="mg_"),
    )

    # 3. A .cbr that is really a zip (common in the wild), no ComicInfo: name-only metadata.
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_STORED) as z:
        for name, data in pages(4, prefix="Starfall Rangers 002/"):
            z.writestr(name, data)
    (out / "Starfall Rangers 002.cbr").write_bytes(buf.getvalue())


if __name__ == "__main__":
    main()
