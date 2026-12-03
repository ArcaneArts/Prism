#!/usr/bin/env bash
set -euo pipefail

OUT_DIR="${1:-.prism-test-data/synthetic}"
mkdir -p "$OUT_DIR/Movies/Big Buck Bunny (2008)"
mkdir -p "$OUT_DIR/TV/Sherlock Holmes (1954)/Season 01"
mkdir -p "$OUT_DIR/Music/Public Domain"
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

# 4. Synthetic MP3 audio file
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i sine=frequency=660:duration=2 \
  -c:a libmp3lame -b:a 96k \
  -metadata title="Test Tone" -metadata artist="Prism Synth" -metadata album="Fixtures" \
  "$OUT_DIR/Music/Public Domain/01 - Test Tone.mp3"

# 5. Minimal valid PDF document
cat > "$OUT_DIR/Books/Sample Guide.pdf" <<'PDF'
%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 144] >> endobj
xref
0 4
0000000000 65535 f 
0000000009 00000 n 
0000000058 00000 n 
0000000115 00000 n 
trailer << /Size 4 /Root 1 0 R >>
startxref
190
%%EOF
PDF

echo "Generated synthetic fixtures in $OUT_DIR"
du -sh "$OUT_DIR"
