#!/usr/bin/env bash
set -euo pipefail

OUT_DIR="${1:-.prism-test-data/synthetic}"
mkdir -p "$OUT_DIR/Movies/Big Buck Bunny (2008)"
mkdir -p "$OUT_DIR/TV/Sherlock Holmes (1954)/Season 01"
mkdir -p "$OUT_DIR/Music/Public Domain"
mkdir -p "$OUT_DIR/Audiobooks/The Time Machine"
mkdir -p "$OUT_DIR/Podcasts/Rust Unpacked"
mkdir -p "$OUT_DIR/Podcasts/Systems Live"
mkdir -p "$OUT_DIR/Books"
mkdir -p "$OUT_DIR/Unsorted"

# 1. Synthetic H.264 + AAC MP4 movie (2 seconds, 320x180, ~40 KB)
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i testsrc=duration=2:size=320x180:rate=24 \
  -f lavfi -i sine=frequency=440:duration=2 \
  -c:v libx264 -pix_fmt yuv420p -movflags +faststart \
  -c:a aac -b:a 64k \
  "$OUT_DIR/Movies/Big Buck Bunny (2008)/Big.Buck.Bunny.2008.1080p.mp4"

# External SRT subtitle
cat > "$OUT_DIR/Movies/Big Buck Bunny (2008)/Big.Buck.Bunny.2008.1080p.en.srt" <<'SRT'
1
00:00:00,000 --> 00:00:01,800
Welcome to Prism synthetic test video.
SRT

# 2. Synthetic MKV TV episode (2 seconds, triggers remux on WebView)
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i testsrc2=duration=2:size=320x180:rate=24 \
  -f lavfi -i sine=frequency=520:duration=2 \
  -c:v libx264 -pix_fmt yuv420p \
  -c:a aac -b:a 64k \
  "$OUT_DIR/TV/Sherlock Holmes (1954)/Season 01/Sherlock.Holmes.S01E01.The.Case.of.the.Cunningham.Heritage.mkv"

# 3. Intentionally badly named unsorted video (tests Pending / manual match)
cp "$OUT_DIR/Movies/Big Buck Bunny (2008)/Big.Buck.Bunny.2008.1080p.mp4" \
  "$OUT_DIR/Unsorted/mystery_clip_01.mp4"

# 4. Synthetic MP3 + FLAC Music tracks with tags, ReplayGain, folder cover.png, and synced .lrc lyrics
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i sine=frequency=660:duration=2 \
  -c:a libmp3lame -b:a 96k \
  -metadata title="Test Tone" -metadata artist="Prism Synth" -metadata album="Fixtures" \
  -metadata track="1" -metadata date="2024" \
  "$OUT_DIR/Music/Public Domain/01 - Test Tone.mp3"

ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i sine=frequency=528:duration=2 \
  -c:a flac \
  -metadata title="Moonlight Sonata" -metadata artist="Ludwig van Beethoven" \
  -metadata album_artist="Ludwig van Beethoven" -metadata album="Piano Sonatas" \
  -metadata track="2" -metadata disc="1" -metadata date="1801" \
  -metadata REPLAYGAIN_TRACK_GAIN="-5.4 dB" -metadata REPLAYGAIN_ALBUM_GAIN="-6.1 dB" \
  "$OUT_DIR/Music/Public Domain/02 - Moonlight Sonata.flac"

cat > "$OUT_DIR/Music/Public Domain/02 - Moonlight Sonata.lrc" <<'LRC'
[00:00.00] Adagio sostenuto
[00:01.00] Pure Rust lossless playback
LRC

# 5. Multi-file folder Audiobook + metadata.json + single-file M4B Audiobook
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i sine=frequency=330:duration=2 \
  -c:a libmp3lame -b:a 64k \
  -metadata title="Chapter 1 - Introduction" -metadata artist="H. G. Wells" \
  -metadata album="The Time Machine" -metadata genre="Audiobook" -metadata track="1" \
  "$OUT_DIR/Audiobooks/The Time Machine/01 - Chapter 1.mp3"

ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i sine=frequency=360:duration=2 \
  -c:a libmp3lame -b:a 64k \
  -metadata title="Chapter 2 - The Machine" -metadata artist="H. G. Wells" \
  -metadata album="The Time Machine" -metadata genre="Audiobook" -metadata track="2" \
  "$OUT_DIR/Audiobooks/The Time Machine/02 - Chapter 2.mp3"

cat > "$OUT_DIR/Audiobooks/The Time Machine/metadata.json" <<'JSON'
{
  "title": "The Time Machine",
  "author": "H. G. Wells",
  "narrator": "Prism Narrator",
  "publishedYear": 1895,
  "description": "Public domain science fiction novella about time travel."
}
JSON

ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i sine=frequency=390:duration=2 \
  -c:a aac -b:a 64k \
  -metadata title="Short Story" -metadata artist="Public Author" \
  -metadata album="Short Story" -metadata genre="Audiobook" \
  -f ipod "$OUT_DIR/Audiobooks/Short Story.m4b"

# 6. Owned Audio-Only Podcast (Listen tab) + Owned Video Podcast (Watch tab)
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i sine=frequency=480:duration=2 \
  -c:a libmp3lame -b:a 64k \
  -metadata title="Episode 01 - Ownership Basics" -metadata artist="Rust Unpacked" \
  -metadata album="Rust Unpacked" -metadata genre="Podcast" \
  "$OUT_DIR/Podcasts/Rust Unpacked/S01E01 - Ownership Basics.mp3"

ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i testsrc=duration=2:size=320x180:rate=24 \
  -f lavfi -i sine=frequency=440:duration=2 \
  -c:v libx264 -pix_fmt yuv420p -movflags +faststart \
  -c:a aac -b:a 64k \
  -metadata title="Episode 01 - Storage Engines" -metadata album="Systems Live" \
  -metadata genre="Podcast" \
  "$OUT_DIR/Podcasts/Systems Live/Episode 01 - Storage Engines.mp4"

# 7. Generate valid folder cover PNG, valid multi-chapter EPUB 3 w/ cover PNG, and valid 3-page PDF w/ metadata
OUT_DIR="$OUT_DIR" python3 - <<'PY'
import os, struct, zipfile, zlib

out_dir = os.environ["OUT_DIR"]

def make_png(w=64, h=64):
    def chunk(tag, data):
        return struct.pack("!I", len(data)) + tag + data + struct.pack("!I", zlib.crc32(tag + data) & 0xffffffff)
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            raw.extend((99, 102, 241, 255))
    ihdr = struct.pack("!IIBBBBB", w, h, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b"")

cover_png = make_png()
with open(os.path.join(out_dir, "Music/Public Domain/cover.png"), "wb") as f:
    f.write(cover_png)

# Valid EPUB 3 archive (mimetype stored uncompressed first per spec)
epub_path = os.path.join(out_dir, "Books/A Tale of Prism.epub")
with zipfile.ZipFile(epub_path, "w") as zf:
    zf.writestr("mimetype", "application/epub+zip", compress_type=zipfile.ZIP_STORED)
    zf.writestr("META-INF/container.xml", """<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>""")
    zf.writestr("OEBPS/cover.png", cover_png)
    zf.writestr("OEBPS/content.opf", """<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:isbn:9780000000001</dc:identifier>
    <dc:title>A Tale of Prism</dc:title>
    <dc:creator>Ada Lovelace</dc:creator>
    <dc:language>en</dc:language>
    <dc:publisher>Prism Press</dc:publisher>
    <dc:description>A compact public-domain style EPUB 3 fixture for Prism Phase 2.</dc:description>
    <meta name="cover" content="cover-image"/>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="cover-image" href="cover.png" media-type="image/png" properties="cover-image"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>""")
    zf.writestr("OEBPS/nav.xhtml", """<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Table of Contents</title></head>
<body>
  <nav epub:type="toc">
    <ol>
      <li><a href="ch1.xhtml">Chapter 1: Ownership</a></li>
      <li><a href="ch2.xhtml">Chapter 2: Direct Encryption</a></li>
    </ol>
  </nav>
</body>
</html>""")
    zf.writestr("OEBPS/ch1.xhtml", """<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 1</title></head>
<body><h1>Chapter 1: Ownership</h1><p>Prism keeps your books encrypted on S3 and readable everywhere.</p></body></html>""")
    zf.writestr("OEBPS/ch2.xhtml", """<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 2</title></head>
<body><h1>Chapter 2: Direct Encryption</h1><p>Every file uses a unique AES-256-GCM key with chunk-level random access.</p></body></html>""")

# Valid 3-page PDF with Info metadata (/Title, /Author)
pdf_path = os.path.join(out_dir, "Books/Sample Guide.pdf")
objs = []
objs.append("1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n")
objs.append("2 0 obj << /Type /Pages /Kids [3 0 R 5 0 R 7 0 R] /Count 3 >> endobj\n")
objs.append("3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 9 0 R >> >> /Contents 4 0 R >> endobj\n")
s1 = "BT /F1 18 Tf 72 720 Td (Prism Phase 2 PDF - Page 1) Tj ET"
objs.append(f"4 0 obj << /Length {len(s1)} >> stream\n{s1}\nendstream endobj\n")
objs.append("5 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 9 0 R >> >> /Contents 6 0 R >> endobj\n")
s2 = "BT /F1 18 Tf 72 720 Td (Prism Phase 2 PDF - Page 2) Tj ET"
objs.append(f"6 0 obj << /Length {len(s2)} >> stream\n{s2}\nendstream endobj\n")
objs.append("7 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 9 0 R >> >> /Contents 8 0 R >> endobj\n")
s3 = "BT /F1 18 Tf 72 720 Td (Prism Phase 2 PDF - Page 3) Tj ET"
objs.append(f"8 0 obj << /Length {len(s3)} >> stream\n{s3}\nendstream endobj\n")
objs.append("9 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n")
objs.append("10 0 obj << /Title (Prism Sample Guide) /Author (Prism Authors) >> endobj\n")

pdf = bytearray(b"%PDF-1.4\n")
offsets = [0]
for o in objs:
    offsets.append(len(pdf))
    pdf.extend(o.encode("ascii"))
xref_pos = len(pdf)
pdf.extend(f"xref\n0 {len(offsets)}\n0000000000 65535 f \n".encode("ascii"))
for off in offsets[1:]:
    pdf.extend(f"{off:010d} 00000 n \n".encode("ascii"))
pdf.extend(f"trailer << /Size {len(offsets)} /Root 1 0 R /Info 10 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode("ascii"))
with open(pdf_path, "wb") as f:
    f.write(pdf)
PY

echo "Generated synthetic fixtures in $OUT_DIR"
du -sh "$OUT_DIR"
