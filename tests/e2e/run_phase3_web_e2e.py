#!/usr/bin/env python3
"""Headless Playwright E2E for Prism Phase 3 (Part A).

Watch Together: three browser contexts (three different users) share one Watch Party against a
live prism-worker + Docker MinIO. Asserts:
  * coordinated buffer barrier: with one member's network throttled over CDP, nobody starts until
    that member has buffered;
  * playback-position spread < 300 ms after play, pause and seek (sampled from each context's
    <video>.currentTime and projected to a common wall-clock instant);
  * host-only vs open controls, including browser media keys, chat + reactions;
  * dropped and silent connections, missed seeks, delayed media and room closure;
  * pending, rejected and retried host and guest exits;
  * the same sync on a direct encrypted-S3 movie with 0 media bytes through the worker;
plus playlists / loudness, cross-device annotations, and intro/credits skip (detected ranges
within ±1 s of the synthetic ground truth, Skip Intro / Skip Credits jumps, auto-skip setting);
  * collections + version switcher, kids-profile enforcement;
  * opt-in fingerprint identification: an admin enables AcoustID + keyframe hashing in the UI, a
    re-encoded video and an untagged track get suggestions in Pending, and applying them from the
    Identify modal identifies both (the AcoustID mock decodes and compares real fingerprints);
  * the passive source tree is untouched (inode/size/mtime).
"""

import base64
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

# Importing the Phase 2 helpers must not leave __pycache__ behind (the acceptance audit diffs git status).
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from playwright.sync_api import sync_playwright  # noqa: E402

from player_ui import MEDIA_KEYS, check_contrast, open_video_settings, reveal_video_controls
from run_phase2_web_e2e import (  # noqa: E402
    TINY_PNG,
    pick_free_port,
    sigv4_put_bucket_and_cors,
    snapshot_tree,
    start_minio, stop_minio,
    plain_start,
)

import http.server  # noqa: E402
import threading  # noqa: E402

SYNC_SPREAD_LIMIT_MS = 300
MOVIES = {
    # filename stem keyword -> TMDB mock movie (US certification, optional TMDB collection)
    "prism sync": {"id": 7001, "title": "Prism Sync Test", "release_date": "2024-02-02", "cert": "PG-13"},
    "cipher party": {"id": 7002, "title": "Cipher Party", "release_date": "2024-03-03", "cert": "PG-13"},
    "sunny hills": {"id": 7101, "title": "Sunny Hills", "release_date": "2020-05-01", "cert": "G", "collection": 7900},
    "sunny hills 2": {"id": 7102, "title": "Sunny Hills 2", "release_date": "2022-05-01", "cert": "G", "collection": 7900},
    "night terror": {"id": 7103, "title": "Night Terror", "release_date": "2021-10-31", "cert": "R"},
    "glacier run": {"id": 7201, "title": "Glacier Run", "release_date": "2019-05-01", "cert": "PG"},
}

# Offline AcoustID mock state: the reference fingerprint (from `prism-fpcalc` on the original
# recording) and the API key it accepts.
ACOUSTID = {"reference": None, "key": "e2e-acoustid-key", "hits": 0}
RECORDING_ID = "5d1d6a2e-6f7c-4b8a-9f0e-3c2b1a0d9e8f"
MELODY = ("0.35*sin(2*PI*220*pow(2,mod(floor(t*3)*7,12)/12)*t)"
          "+0.25*sin(2*PI*330*pow(2,mod(floor(t*2)*5,12)/12)*t)")


def go(page, mode, section=None):
    page.get_by_test_id(f"nav-{mode}").click()
    page.locator(f'[data-testid="desktop-sidebar"][data-mode="{mode}"]').wait_for(timeout=5000)
    if section and section != page.get_by_test_id(f"nav-{mode}").get_attribute("data-section"):
        page.get_by_test_id(f"{mode}-sub-{section}").click()


def decode_chromaprint(encoded: str):
    """chromaprint_decode_fingerprint: base64url -> (algorithm, [u32 sub-fingerprints]); strict."""
    data = base64.urlsafe_b64decode(encoded + "=" * (-len(encoded) % 4))
    if len(data) < 4:
        raise ValueError("truncated header")
    algorithm, count, body = data[0], (data[1] << 16) | (data[2] << 8) | data[3], data[4:]

    def unpack(buf, i, bits):
        bit = i * bits
        byte, shift = bit // 8, bit % 8
        if byte >= len(buf):
            raise ValueError("truncated packed data")
        v = buf[byte] | ((buf[byte + 1] << 8) if shift + bits > 8 else 0)
        return (v >> shift) & ((1 << bits) - 1)

    normal, zeros = [], 0
    while zeros < count:
        v = unpack(body, len(normal), 3)
        normal.append(v)
        zeros += v == 0
    exceptional = body[(len(normal) * 3 + 7) // 8:]
    raw, current, last_bit, ex = [], 0, 0, 0
    for v in normal:
        if v == 7:
            v += unpack(exceptional, ex, 5)
            ex += 1
        if v == 0:
            raw.append(current)
            current, last_bit = 0, 0
        else:
            last_bit += v
            if last_bit > 32:
                raise ValueError("bit index out of range")
            current |= 1 << (last_bit - 1)
    for i in range(1, len(raw)):
        raw[i] ^= raw[i - 1]
    return algorithm, raw


def chromaprint_similarity(a, b, max_offset=40):
    """Best fraction of agreeing bits over alignments within ±max_offset (unrelated ≈ 0.5)."""
    best = 0.0
    min_overlap = max(1, min(len(a), len(b)) // 2)
    for shift in range(-max_offset, max_offset + 1):
        sa, sb = (shift, 0) if shift >= 0 else (0, -shift)
        n = min(len(a) - sa, len(b) - sb)
        if n < min_overlap:
            continue
        diff = sum(bin(a[sa + i] ^ b[sb + i]).count("1") for i in range(n))
        best = max(best, 1 - diff / (n * 32))
    return best

SAMPLE_JS = """() => {
    const v = document.querySelector('[data-testid="prism-video-element"]');
    if (!v) return null;
    return { now: Date.now(), pos: v.currentTime * 1000, paused: v.paused, rate: v.playbackRate,
             ready: v.readyState, seeking: v.seeking,
             room: document.querySelector('[data-testid="watch-party-panel"]')?.dataset.status };
}"""

HOLD_CLOCK_JS = """(video, delayMs) => {
    const freeze = () => {
        const start = Date.now();
        const position = video.currentTime;
        const hold = () => { if (video.playbackRate !== 0) video.playbackRate = 0; };
        const release = () => {
            video.removeEventListener('ratechange', hold);
            video.dataset.stallMs = String(Date.now() - start);
            video.dataset.held = String(!video.paused && video.readyState >= 3 &&
                Math.abs(video.currentTime - position) < 0.1);
            video.playbackRate = 1;
        };
        video.addEventListener('ratechange', hold);
        hold();
        if (delayMs) setTimeout(release, delayMs);
        else video.addEventListener('pause', release, {once: true});
    };
    if (video.paused) video.addEventListener('play', freeze, {once: true});
    else freeze();
}"""


def start_mock_tmdb(port: int):
    base = f"http://127.0.0.1:{port}"

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, format, *args):
            pass

        def _json(self, obj, status=200):
            body = json.dumps(obj).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            parsed = urllib.parse.urlparse(self.path)
            qs = urllib.parse.parse_qs(parsed.query)
            if parsed.path.startswith("/img/"):
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Content-Length", str(len(TINY_PNG)))
                self.end_headers()
                self.wfile.write(TINY_PNG)
                return
            if parsed.path == "/search/movie":
                q = qs.get("query", [""])[0].lower()
                # Longest matching key first, so "sunny hills 2" never resolves to "Sunny Hills".
                results = [
                    {
                        "id": m["id"], "title": m["title"], "overview": f"{m['title']} fixture.",
                        "release_date": m["release_date"], "popularity": 10.0,
                        "poster_path": f"{base}/img/{m['id']}.png", "backdrop_path": f"{base}/img/{m['id']}.png",
                    }
                    for key, m in sorted(MOVIES.items(), key=lambda kv: -len(kv[0]))
                    if key in q
                ][:1]
                self._json({"results": results})
                return
            for m in MOVIES.values():
                if parsed.path == f"/movie/{m['id']}":
                    self._json({
                        "id": m["id"], "title": m["title"], "original_title": m["title"],
                        "overview": f"{m['title']} fixture.", "release_date": m["release_date"],
                        "runtime": 2, "vote_average": 7.0,
                        "poster_path": f"{base}/img/{m['id']}.png", "backdrop_path": f"{base}/img/{m['id']}.png",
                        "genres": [{"id": 18, "name": "Drama"}],
                        "release_dates": {"results": [{"iso_3166_1": "US", "release_dates": [{"certification": m["cert"]}]}]},
                        "belongs_to_collection": (
                            {"id": m["collection"], "name": "Sunny Hills Collection",
                             "poster_path": f"{base}/img/{m['collection']}.png", "backdrop_path": None}
                            if m.get("collection") else None
                        ),
                    })
                    return
            if parsed.path in ("/search/tv", "/ws/2/recording", "/ws/2/release", "/search.json"):
                self._json({"results": [], "recordings": [], "releases": [], "docs": []})
                return
            self._json({"status_message": "not found"}, status=404)

        def do_POST(self):
            if urllib.parse.urlparse(self.path).path != "/v2/lookup":
                self._json({"status": "error", "error": {"code": 404, "message": "not found"}}, status=404)
                return
            form = urllib.parse.parse_qs(self.rfile.read(int(self.headers.get("Content-Length", "0"))).decode())
            ACOUSTID["hits"] += 1
            if form.get("client", [""])[0] != ACOUSTID["key"]:
                self._json({"status": "error", "error": {"code": 4, "message": "invalid API key"}})
                return
            try:
                algorithm, raw = decode_chromaprint(form["fingerprint"][0])
                duration = int(form["duration"][0])
            except (KeyError, ValueError) as e:
                self._json({"status": "error", "error": {"code": 3, "message": f"invalid fingerprint: {e}"}})
                return
            ref_algorithm, ref = ACOUSTID["reference"]
            sim = chromaprint_similarity(ref, raw) if algorithm == ref_algorithm else 0.0
            results = []
            if sim >= 0.85 and abs(duration - 30) <= 7:
                results = [{"id": "e2e-acoustid-track", "score": round(sim, 3), "recordings": [{
                    "id": RECORDING_ID, "title": "Glass Harbor", "duration": 30,
                    "artists": [{"id": "e2e-artist", "name": "The Tidelines"}],
                    "releasegroups": [{"id": "e2e-rg", "title": "Low Water",
                                       "releases": [{"title": "Low Water", "date": {"year": 2017}}]}],
                }]}]
            self._json({"status": "ok", "results": results})

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def make_sync_movie(path: Path, seconds: int = 90):
    """Small VP9/Opus WebM (bundled headless Chromium decodes VP9 but not H.264).

    A 2 s GOP keeps seeks cheap; a moving test pattern + tone makes frames/audio distinct."""
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            "ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000",
            "-t", str(seconds),
            "-c:v", "libvpx-vp9", "-b:v", "160k", "-deadline", "realtime", "-cpu-used", "8", "-g", "48",
            "-c:a", "libopus", "-b:a", "48k",
            str(path),
        ],
        check=True,
    )


def make_clip(path: Path, size: str, bitrate: str, seconds: int = 4):
    """Short VP9/Opus clip at a fixed bitrate (versions / kids-profile fixtures)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            "ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", f"testsrc2=size={size}:rate=24,noise=alls=60:allf=t",
            "-f", "lavfi", "-i", "sine=frequency=520:sample_rate=48000",
            "-t", str(seconds),
            "-c:v", "libvpx-vp9", "-b:v", bitrate, "-minrate", bitrate, "-maxrate", bitrate,
            "-deadline", "realtime", "-cpu-used", "8", "-g", "24",
            "-c:a", "libopus", "-b:a", "48k",
            str(path),
        ],
        check=True,
    )


def make_fingerprint_fixtures(media_dir: Path, work_dir: Path):
    """Glacier Run (identified via TMDB), a smaller VP9 re-encode under an unhelpful name, and an
    untagged MP3 of a melody whose original WAV seeds the AcoustID mock."""
    ff = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-y"]
    glacier = media_dir / "Movies" / "Glacier Run (2019)" / "Glacier Run (2019).webm"
    glacier.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(ff + [
        "-f", "lavfi", "-i", "mandelbrot=size=320x240:rate=25", "-f", "lavfi", "-i", "sine=frequency=330:sample_rate=48000",
        "-t", "20", "-c:v", "libvpx-vp9", "-b:v", "600k", "-deadline", "realtime", "-cpu-used", "8",
        "-c:a", "libopus", "-b:a", "48k", str(glacier),
    ], check=True)
    stubborn = media_dir / "Unsorted" / "VID_0042.webm"
    stubborn.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(ff + [
        "-i", str(glacier), "-vf", "scale=176:132", "-c:v", "libvpx-vp9", "-b:v", "150k", "-deadline", "realtime",
        "-cpu-used", "8", "-c:a", "libopus", "-b:a", "32k", "-map_metadata", "-1", str(stubborn),
    ], check=True)
    wav = work_dir / "glass-harbor.wav"
    subprocess.run(ff + ["-f", "lavfi", "-i", f"aevalsrc='{MELODY}':s=44100:d=30", "-ac", "2", "-c:a", "pcm_s16le", str(wav)],
                   check=True)
    track = media_dir / "Music" / "Unsorted" / "track01.mp3"
    track.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(ff + ["-i", str(wav), "-map_metadata", "-1", "-c:a", "libmp3lame", "-b:a", "96k", str(track)], check=True)
    return [glacier, stubborn, track], wav


def make_tone_flac(path: Path, peak_dbfs: float, title: str, seconds: int = 20, replaygain_db: str | None = None):
    """Stereo 1 kHz tone at an exact peak level (AES17 dBFS); optional ReplayGain tag."""
    path.parent.mkdir(parents=True, exist_ok=True)
    amp = 10 ** (peak_dbfs / 20)
    expr = f"{amp:.6f}*sin(2*PI*1000*t)"
    cmd = [
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", f"aevalsrc={expr}|{expr}:s=48000:d={seconds}",
        "-c:a", "flac",
        "-metadata", f"title={title}", "-metadata", "artist=Prism Tones", "-metadata", "album=Calibration",
    ]
    if replaygain_db:
        cmd += ["-metadata", f"REPLAYGAIN_TRACK_GAIN={replaygain_db}"]
    subprocess.run(cmd + [str(path)], check=True)


def make_epub(path: Path, title: str, series: tuple[str, float] | None, chapters: list[tuple[str, str]]):
    """Minimal valid EPUB 3 (calibre series metadata optional)."""
    import zipfile

    path.parent.mkdir(parents=True, exist_ok=True)
    series_meta = (
        f'<meta name="calibre:series" content="{series[0]}"/><meta name="calibre:series_index" content="{series[1]}"/>'
        if series else ""
    )
    manifest = "".join(f'<item id="ch{i}" href="ch{i}.xhtml" media-type="application/xhtml+xml"/>' for i in range(1, len(chapters) + 1))
    spine = "".join(f'<itemref idref="ch{i}"/>' for i in range(1, len(chapters) + 1))
    with zipfile.ZipFile(path, "w") as zf:
        zf.writestr("mimetype", "application/epub+zip", compress_type=zipfile.ZIP_STORED)
        zf.writestr("META-INF/container.xml", '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
        zf.writestr("OEBPS/content.opf", f'<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">urn:prism:{title}</dc:identifier><dc:title>{title}</dc:title><dc:creator>Ada Lovelace</dc:creator><dc:language>en</dc:language>{series_meta}</metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>')
        for i, (heading, body) in enumerate(chapters, 1):
            zf.writestr(f"OEBPS/ch{i}.xhtml", f'<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{heading}</title></head><body><h1>{heading}</h1><p>{body}</p></body></html>')


def make_pdf(path: Path, title: str, pages: int, *, padding=0, outline=False):
    """Minimal text PDF (Helvetica) with one line per page."""
    path.parent.mkdir(parents=True, exist_ok=True)
    objs = ["1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n",
            f"2 0 obj << /Type /Pages /Kids [{' '.join(f'{3 + i * 2} 0 R' for i in range(pages))}] /Count {pages} >> endobj\n"]
    font = 3 + pages * 2
    for i in range(pages):
        content = f"BT /F1 18 Tf 72 720 Td ({title} - Page {i + 1}) Tj ET"
        # Space out the real text streams when testing page-at-a-time range reads.
        if padding:
            content += "\n%" + ("." * padding) + "\n"
        objs.append(f"{3 + i * 2} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 {font} 0 R >> >> /Contents {4 + i * 2} 0 R >> endobj\n")
        objs.append(f"{4 + i * 2} 0 obj << /Length {len(content)} >> stream\n{content}\nendstream endobj\n")
    objs.append(f"{font} 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n")
    objs.append(f"{font + 1} 0 obj << /Title ({title}) /Author (Prism Authors) >> endobj\n")
    if outline:
        # Explicit and named destinations, a nested entry, a broken reference
        # and an external link that must never be followed by the reader.
        assert pages >= 7
        index = font + 2
        objs[0] = (f"1 0 obj << /Type /Catalog /Pages 2 0 R /Outlines {index} 0 R "
                   "/Names << /Dests << /Names [(harbor) [15 0 R /Fit]] >> >> >> endobj\n")
        objs.extend([
            f"{index} 0 obj << /Type /Outlines /First {index+1} 0 R /Last {index+4} 0 R /Count 4 >> endobj\n",
            f"{index+1} 0 obj << /Title (Inlets) /Parent {index} 0 R /Dest [5 0 R /XYZ 0 396 null] "
            f"/First {index+2} 0 R /Last {index+2} 0 R /Count 1 /Next {index+3} 0 R >> endobj\n",
            f"{index+2} 0 obj << /Title (Harbor) /Parent {index+1} 0 R /Dest (harbor) >> endobj\n",
            f"{index+3} 0 obj << /Title (Missing) /Parent {index} 0 R /Dest (unknown) "
            f"/Prev {index+1} 0 R /Next {index+4} 0 R >> endobj\n",
            f"{index+4} 0 obj << /Title (External) /Parent {index} 0 R /Prev {index+3} 0 R "
            "/A << /S /URI /URI (https://example.invalid/external) >> >> endobj\n",
        ])
    pdf = bytearray(b"%PDF-1.4\n")
    offsets = []
    for o in objs:
        offsets.append(len(pdf))
        pdf.extend(o.encode("ascii"))
    xref = len(pdf)
    pdf.extend(f"xref\n0 {len(offsets) + 1}\n0000000000 65535 f \n".encode("ascii"))
    for off in offsets:
        pdf.extend(f"{off:010d} 00000 n \n".encode("ascii"))
    pdf.extend(f"trailer << /Size {len(offsets) + 1} /Root 1 0 R /Info {font + 1} 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode("ascii"))
    path.write_bytes(bytes(pdf))


SELECT_TEXT_JS = """([rootSel, phrase]) => {
  const root = document.querySelector(rootSel);
  if (!root) return false;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  let n;
  while ((n = walker.nextNode())) {
    const i = n.nodeValue.indexOf(phrase);
    if (i < 0) continue;
    const r = document.createRange();
    r.setStart(n, i);
    r.setEnd(n, i + phrase.length);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(r);
    n.parentElement.dispatchEvent(new MouseEvent('mouseup', { bubbles: true }));
    return true;
  }
  return false;
}"""


def wait_until(fn, timeout_s: float, what: str, interval_s: float = 0.1):
    deadline = time.time() + timeout_s
    last = None
    while time.time() < deadline:
        last = fn()
        if last:
            return last
        time.sleep(interval_s)
    raise AssertionError(f"timed out after {timeout_s}s waiting for {what} (last={last!r})")


def main():
    root = Path(__file__).resolve().parents[2]
    worker_bin = root / "target" / "debug" / "prism-worker"
    if not worker_bin.exists():
        raise SystemExit(f"Missing {worker_bin}; run `cargo build --bin prism-worker` first")
    # `fpcalc`-style helper that seeds the offline AcoustID mock with a reference fingerprint.
    subprocess.run(["cargo", "build", "-q", "-p", "prism-media", "--example", "prism-fpcalc"], cwd=root, check=True)
    fpcalc_bin = root / "target" / "debug" / "examples" / "prism-fpcalc"

    test_data_root = os.environ.get("PRISM_TEST_DATA_DIR")
    if test_data_root:
        Path(test_data_root).mkdir(parents=True, exist_ok=True)
    tmp_dir = Path(tempfile.mkdtemp(prefix="prism-p3-e2e-", dir=test_data_root))
    media_dir = tmp_dir / "media"
    data_dir = tmp_dir / "worker-data"
    upload_dir = tmp_dir / "to-upload"
    data_dir.mkdir(parents=True)
    upload_dir.mkdir(parents=True)
    worker_log = tmp_dir / "worker.log"

    worker_port = pick_free_port()
    mock_port = pick_free_port()
    minio_id = None
    mock_srv = start_mock_tmdb(mock_port)
    worker_proc = None
    log_fh = None
    ok = False

    try:
        # 1. Fixtures: one local (worker-streamed) movie, one for encrypted S3 upload.
        local_movie = media_dir / "Movies" / "Prism Sync Test (2024)" / "Prism Sync Test (2024).webm"
        make_sync_movie(local_movie)
        upload_movie = upload_dir / "Cipher Party (2024).webm"
        shutil.copy2(local_movie, upload_movie)
        tones = media_dir / "Music" / "Prism Tones" / "Calibration"
        make_tone_flac(tones / "01 - Loud Tone.flac", -14.0, "Loud Tone")
        make_tone_flac(tones / "02 - Quiet Tone.flac", -30.0, "Quiet Tone")
        make_tone_flac(tones / "03 - Tagged Tone.flac", -20.0, "Tagged Tone", replaygain_db="-3.50 dB")
        books = media_dir / "Books"
        make_epub(books / "Saga One.epub", "Saga One", ("Prism Saga", 1), [
            ("Chapter 1: Ownership", "Prism keeps your books encrypted on S3 and readable everywhere."),
            ("Chapter 2: Direct Encryption", "Every file uses a unique AES-256-GCM key with chunk-level random access."),
        ])
        make_epub(books / "Saga Two.epub", "Saga Two", ("Prism Saga", 2), [("Chapter 1: Sequel", "The sequel begins.")])
        make_epub(books / "Saga Three.epub", "Saga Three", ("Prism Saga", 3), [("Chapter 1: Finale", "The finale.")])
        make_pdf(books / "Field Guide.pdf", "Field Guide", 3)
        audiobook_dir = media_dir / "Audiobooks" / "The Long Listen"
        audiobook_dir.mkdir(parents=True, exist_ok=True)
        subprocess.run([
            "ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=330:duration=40",
            "-c:a", "flac", "-metadata", "title=Opening", "-metadata", "artist=Prism Narrator",
            "-metadata", "album=The Long Listen", "-metadata", "genre=Audiobook", "-metadata", "track=1",
            str(audiobook_dir / "01 - Opening.flac"),
        ], check=True)
        # Intro/credits season (3 episodes sharing an intro at different offsets + a chaptered episode).
        intro_fx = tmp_dir / "intro-fixtures"
        subprocess.run(["bash", str(root / "tests" / "fixtures" / "generate_intro_fixtures.sh"), str(intro_fx)],
                       check=True, stdout=subprocess.DEVNULL)
        intro_truth = json.loads((intro_fx / "ground_truth.json").read_text())
        shutil.move(str(intro_fx / "TV"), str(media_dir / "TV"))
        # Collections / versions / kids-profile fixtures: one G movie in two versions (2 Mbps 360p +
        # 60 kbps 90p), its G sequel (same TMDB collection), and an R-rated film.
        sunny = media_dir / "Movies" / "Sunny Hills (2020)"
        make_clip(sunny / "Sunny Hills (2020) - 1080p.webm", "640x360", "2M")
        make_clip(sunny / "Sunny Hills (2020) - 480p.webm", "160x90", "60k")
        make_clip(media_dir / "Movies" / "Sunny Hills 2 (2022)" / "Sunny Hills 2 (2022).webm", "160x90", "60k")
        make_clip(media_dir / "Movies" / "Night Terror (2021)" / "Night Terror (2021).webm", "160x90", "60k")
        source_snapshot = snapshot_tree(media_dir)
        print(f"[fixture] sync movie {local_movie.stat().st_size / 1024:.0f} KiB (VP9/Opus WebM, 90 s)")

        # 2. Docker MinIO.
        minio_id, minio_port = start_minio(tmp_dir)
        for _ in range(60):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{minio_port}/minio/health/ready", timeout=2) as r:
                    if r.status == 200:
                        break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("MinIO failed to start")
        bucket_name = "prism-p3-e2e-bucket"
        # MinIO can answer health checks a moment before its S3 API accepts requests (503).
        for attempt in range(40):
            try:
                sigv4_put_bucket_and_cors(f"127.0.0.1:{minio_port}", bucket_name, "prismminio", "prismminiosecret")
                break
            except urllib.error.HTTPError as e:
                if e.code != 503 or attempt == 39:
                    raise
                time.sleep(0.25)

        # 3. prism-worker with the embedded web UI.
        env = os.environ.copy()
        env["PRISM_BIND_ADDR"] = f"127.0.0.1:{worker_port}"
        env["PRISM_TMDB_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_MUSICBRAINZ_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}/ws/2"
        env["PRISM_COVERART_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_OPENLIBRARY_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_AUDNEXUS_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        # Keyless catalogs point nowhere: tests never call the real services.
        for _svc in ("DEEZER", "ITUNES", "TVMAZE", "AUDIBLE", "LRCLIB"):
            env[f"PRISM_{_svc}_API_BASE_URL"] = "http://127.0.0.1:9"
        log_fh = open(worker_log, "wb")
        worker_proc = subprocess.Popen([str(worker_bin), "--data-dir", str(data_dir)], env=env, stdout=log_fh, stderr=subprocess.STDOUT)
        base_url = f"http://127.0.0.1:{worker_port}"
        for _ in range(720):
            try:
                with urllib.request.urlopen(f"{base_url}/api/v1/info", timeout=2) as r:
                    if r.status == 200:
                        break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("prism-worker failed to start")

        with sync_playwright() as p:
            browser = plain_start(p.chromium.launch(headless=True, args=["--disable-audio-output"]))

            traffic = {}

            def new_user_page(label: str):
                ctx = browser.new_context()
                ctx.add_init_script(MEDIA_KEYS)
                pg = ctx.new_page()
                rec = {"minio": [], "worker_media": []}
                traffic[label] = rec

                def on_request(req):
                    if f"127.0.0.1:{minio_port}" in req.url:
                        rec["minio"].append((req.method, req.headers.get("range", "")))
                    if (
                        f"127.0.0.1:{worker_port}/api/v1/stream/" in req.url
                        or f"127.0.0.1:{worker_port}/api/v1/transcode/" in req.url
                    ):
                        rec["worker_media"].append(req.url.split("?")[0])

                pg.on("request", on_request)
                pg.on("console", lambda m: print(f"[{label}:{m.type}] {m.text.split('?token=')[0]}") if m.type in ("error", "warning") else None)
                pg.on("pageerror", lambda e: print(f"[{label}:pageerror] {e}"))
                return ctx, pg

            # Alice bootstraps the worker through the UI.
            _, alice = new_user_page("alice")
            alice.goto(base_url, wait_until="networkidle")
            alice.get_by_test_id("auth-username").fill("alice")
            if alice.get_by_test_id("auth-display-name").count():
                alice.get_by_test_id("auth-display-name").fill("Alice")
            alice.get_by_test_id("auth-password").fill("prism-p3-pass-123")
            alice.get_by_test_id("auth-submit").click()
            alice.get_by_test_id("watch-tab").wait_for(timeout=10_000)
            token = alice.evaluate("() => JSON.parse(localStorage.getItem('prism_session_v1')).accessToken")

            def api(method, path, payload=None, tok=None):
                hdrs = {"Authorization": f"Bearer {tok or token}"}
                data = None
                if payload is not None:
                    data = json.dumps(payload).encode()
                    hdrs["Content-Type"] = "application/json"
                req = urllib.request.Request(f"{base_url}{path}", data=data, headers=hdrs, method=method)
                with urllib.request.urlopen(req, timeout=15) as r:
                    body = r.read()
                    return json.loads(body) if body else None

            api("PUT", "/api/v1/admin/settings/providers", {"tmdb_configured": True, "tmdb_api_key": "mock-key"})
            local_src = api("POST", "/api/v1/admin/sources", {
                "name": "Local Movies", "driver_kind": "local_fs",
                "storage_connection_id": None, "encrypt_s3": False,
                "s3_filename_mode": "plaintext", "root_path_or_prefix": str(media_dir),
                "access_mode": "read_only", "watch_enabled": False,
            })
            conn = api("POST", "/api/v1/admin/storage-connections", {
                "name": "MinIO P3", "endpoint_url": f"http://127.0.0.1:{minio_port}",
                "presign_public_endpoint_url": None, "region": "us-east-1",
                "bucket": bucket_name, "path_style": True,
                "access_key_id": "prismminio", "secret_access_key": "prismminiosecret",
            })
            s3_src = api("POST", "/api/v1/admin/sources", {
                "name": "Encrypted S3", "driver_kind": "s3",
                "storage_connection_id": conn["id"], "encrypt_s3": True,
                "s3_filename_mode": "object_id", "root_path_or_prefix": "imports",
                "access_mode": "read_write", "watch_enabled": False,
            })
            lib = api("POST", "/api/v1/admin/libraries", {
                "name": "Party Library", "content_type": "mixed",
                "description": None, "default_upload_source_id": s3_src["id"],
                "default_upload_subpath": None,
                "sources": [
                    {"source_id": local_src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False},
                    {"source_id": s3_src["id"], "priority": 1, "include_globs": [], "exclude_globs": [], "allow_uploads": True},
                ],
            })
            for username, display in (("bob", "Bob"), ("carol", "Carol")):
                u = api("POST", "/api/v1/admin/users", {
                    "username": username, "display_name": display, "password": "prism-p3-pass-123",
                    "is_admin": False, "content_rating_limit": None, "max_bitrate_bps": None,
                })
                api("PUT", f"/api/v1/admin/users/{u['id']}/permissions", {"permissions": [
                    {"library_id": lib["id"], "access_level": "read", "can_delete": False, "can_download": False},
                ]})

            wait_until(
                lambda: any(m["title"] == "Prism Sync Test" for m in api("GET", "/api/v1/watch/home")["recent_movies"]),
                30, "local movie to be scanned & identified",
            )

            # Encrypted upload of the second copy through the real Import All UI.
            alice.reload(wait_until="networkidle")
            go(alice, "settings", "import")
            alice.get_by_test_id("import-file-input").set_input_files([str(upload_movie)])
            alice.get_by_test_id("start-import-upload-btn").click()
            alice.get_by_test_id(f"import-done-{upload_movie.name}").wait_for(timeout=30_000)
            wait_until(
                lambda: any(m["title"] == "Cipher Party" for m in api("GET", "/api/v1/watch/home")["recent_movies"]),
                30, "encrypted movie to be catalogued",
            )
            print("[ok] Local VP9 movie scanned + encrypted copy uploaded to MinIO via Import All")

            # ---- E (detection half): intro / credits ranges vs ground truth ------------------------
            def episodes_by_title():
                eps = api("GET", f"/api/v1/libraries/{lib['id']}/items?kind=episode")
                return {e["title"]: e for e in eps}

            def season_markers():
                eps = episodes_by_title()
                out = {}
                for ep in intro_truth["season1"]:
                    item = eps.get(ep["title"])
                    if not item:
                        return None
                    ms = {m["marker_type"]: m for m in api("GET", f"/api/v1/items/{item['id']}/markers")}
                    if "intro" not in ms or "credits" not in ms:
                        return None
                    out[ep["title"]] = (item, ms)
                return out

            # Ingestion (probe, trickplay, intro/credits detection of the TV season, version merging and
            # TMDB collection grouping) settles before the timing-sensitive Watch Party measurements below.
            detected = wait_until(season_markers, 120, "season 1 intro/credits detection")

            def sunny_ready():
                movies = {m["title"]: m for m in api("GET", f"/api/v1/libraries/{lib['id']}/items?kind=movie")}
                if not {"Sunny Hills", "Sunny Hills 2", "Night Terror"} <= set(movies):
                    return None
                files = api("GET", f"/api/v1/items/{movies['Sunny Hills']['id']}")["files"]
                colls = [c for c in api("GET", "/api/v1/watch/home")["collections"] if c["kind"] == "tmdb" and c["item_count"] == 2]
                return (movies, files, colls) if len(files) == 2 and colls else None

            movies_by_title, sunny_files, _ = wait_until(sunny_ready, 90, "Sunny Hills versions merged + TMDB collection")
            for ep in intro_truth["season1"]:
                _, ms = detected[ep["title"]]
                for kind in ("intro", "credits"):
                    want = [round(x * 1000) for x in ep[kind]]
                    got = [ms[kind]["start_ms"], ms[kind]["end_ms"]]
                    assert ms[kind]["source"] == "fingerprint", ms[kind]
                    assert all(abs(g - w) <= 1000 for g, w in zip(got, want)), f"{ep['title']} {kind}: {got} vs {want}"
            print("[ok] Intro/credits detected for all season-1 episodes within ±1 s: "
                  + ", ".join(f"{t} intro {m[1]['intro']['start_ms']}-{m[1]['intro']['end_ms']} ms" for t, m in detected.items()))


            def login(label, username):
                ctx, pg = new_user_page(label)
                pg.goto(base_url, wait_until="networkidle")
                pg.get_by_test_id("auth-username").fill(username)
                pg.get_by_test_id("auth-password").fill("prism-p3-pass-123")
                pg.get_by_test_id("auth-submit").click()
                pg.get_by_test_id("watch-tab").wait_for(timeout=10_000)
                return ctx, pg

            _, bob = login("bob", "bob")
            _, carol = login("carol", "carol")
            carol_cdp = carol.context.new_cdp_session(carol)
            carol_cdp.send("Network.enable")

            def sample(pg):
                return pg.evaluate(SAMPLE_JS)

            def assert_media_locked(pg, label):
                before = sample(pg)
                assert before["paused"], before
                pg.evaluate("""() => {
                    mediaKeys.seekto({seekTime: 64});
                    mediaKeys.seekbackward({seekOffset: 2});
                    mediaKeys.play({});
                }""")
                after = sample(pg)
                assert after["paused"] and abs(after["pos"] - before["pos"]) < 1, (
                    f"{label}: media keys bypassed room controls: {before} -> {after}"
                )

            def wait_room_frame(pages, position_ms):
                wait_until(lambda: all(abs(sample(page)["pos"] - position_ms) < 100 for page in pages),
                           10, f"all members to seek to {position_ms} ms via media keys")
                for page in pages:
                    wait_status(page, "paused")
                    assert sample(page)["paused"]

            def spread(pages):
                ss = [sample(pg) for pg in pages]
                assert all(ss), "a page lost its <video>"
                t0 = max(s["now"] for s in ss)
                proj = [s["pos"] + (0 if s["paused"] else (t0 - s["now"]) * s["rate"]) for s in ss]
                return max(proj) - min(proj), proj, ss

            def assert_synced(pages, label, seconds=4.0, playing=True):
                worst = 0.0
                end = time.time() + seconds
                n = 0
                while time.time() < end:
                    sp, proj, ss = spread(pages)
                    if playing:
                        assert all(not s["paused"] for s in ss), f"{label}: someone is paused {ss}"
                    worst = max(worst, sp)
                    n += 1
                    assert sp < SYNC_SPREAD_LIMIT_MS, (
                        f"{label}: spread {sp:.0f} ms >= {SYNC_SPREAD_LIMIT_MS} ms (positions {[round(x) for x in proj]})"
                    )
                    time.sleep(0.25)
                print(f"[ok] {label}: max spread {worst:.0f} ms over {n} samples (< {SYNC_SPREAD_LIMIT_MS} ms)")
                return worst

            def wait_status(pg, status, timeout=20_000):
                pg.wait_for_function(
                    "(s) => document.querySelector('[data-testid=\"watch-party-panel\"]')?.dataset.status === s",
                    arg=status, timeout=timeout,
                )

            def wait_all_playing(pages, timeout_s=25):
                wait_until(
                    lambda: all((s := sample(pg)) and not s["paused"] and s["ready"] >= 3 for pg in pages),
                    timeout_s, "every member to be playing",
                )

            def open_movie(pg, title):
                go(pg, "watch", "home")
                # It can sit in Continue watching too; either card opens the same page.
                card = pg.get_by_test_id(f"media-card-{title}").first
                card.wait_for(timeout=10_000)
                card.click(position={"x": 12, "y": 12})
                pg.get_by_test_id("detail-play-btn").click()
                pg.get_by_test_id("video-player-modal").wait_for(timeout=8000)

            def join(pg, code):
                go(pg, "watch", "home")
                pg.get_by_test_id("join-watch-party-open").click()
                pg.get_by_test_id("join-watch-party-input").fill(code)
                pg.get_by_test_id("join-watch-party-btn").click()
                pg.get_by_test_id("watch-party-panel").wait_for(timeout=10_000)

            def members_connected(pg, names):
                return all(
                    pg.get_by_test_id(f"watch-party-member-{n}").count()
                    and pg.get_by_test_id(f"watch-party-member-{n}").get_attribute("data-connected") == "true"
                    for n in names
                )

            # ---- A. Worker-streamed movie, three members, Carol throttled ---------------------------
            open_movie(alice, "Prism Sync Test")
            badge = alice.get_by_test_id("playback-delivery-badge").text_content()
            assert "Worker" in badge, f"expected worker-streamed local movie, got {badge}"
            alice.get_by_test_id("watch-party-btn").click()
            alice.get_by_test_id("watch-party-panel").wait_for(timeout=10_000)
            code = alice.get_by_test_id("watch-party-invite-code").inner_text().strip()
            assert len(code) == 6, code
            room_id = api("GET", "/api/v1/watch-party")[0]["id"]

            bob.evaluate("""() => {
                window.roomLink = {down: false, attempts: 0};
                window.WebSocket = class extends WebSocket {
                    constructor(url, protocols) {
                        const party = new URL(url).pathname.startsWith('/api/v1/watch-party/');
                        super(party && roomLink.down ? new URL('/unavailable', url) : url, protocols);
                        if (party) {
                            roomLink.socket = this;
                            roomLink.attempts++;
                            this.addEventListener('message', event => {
                                if (roomLink.silent) event.stopImmediatePropagation();
                            });
                        }
                    }
                };
            }""")
            join(bob, code)
            # Throttle Carol hard before she loads any media: her barrier ack must lag far behind.
            carol_cdp.send("Network.emulateNetworkConditions", {
                "offline": False, "latency": 1500, "downloadThroughput": 6 * 1024, "uploadThroughput": 64 * 1024,
            })
            join(carol, code)
            for pg in (alice, bob, carol):
                wait_until(lambda pg=pg: members_connected(pg, ["Alice", "Bob", "Carol"]), 20, "all three members connected")
            assert bob.get_by_test_id("wp-play-btn").is_disabled(), "host-only room: Bob must not control playback"
            print(f"[ok] Watch party {code}: Alice (host) + Bob + Carol (throttled) connected over WebSocket")

            alice.get_by_test_id("wp-play-btn").click()
            wait_status(alice, "buffering", timeout=5000)
            alice.get_by_test_id("watch-party-waiting").wait_for(timeout=5000)
            gate_start = time.time()
            room = None
            while time.time() - gate_start < 3.0:
                room = api("GET", f"/api/v1/watch-party/{room_id}")
                assert room["state"]["status"] == "buffering", f"barrier released while Carol is throttled: {room['state']}"
                for pg in (alice, bob):
                    s = sample(pg)
                    assert s["paused"], f"a member started before the barrier completed: {s}"
                    barrier_pos = room["state"]["position_ms"]
                    assert abs(s["pos"] - barrier_pos) < 250, f"a member left the barrier frame {barrier_pos}: {s}"
                time.sleep(0.25)
            carol_id = next(m["user_id"] for m in room["members"] if m["display_name"] == "Carol")
            assert carol_id in room["state"]["waiting_for"], f"barrier should be waiting for Carol: {room['state']}"
            waiting_text = alice.get_by_test_id("watch-party-waiting").inner_text()
            assert "Carol" in waiting_text, waiting_text
            print(f"[ok] Buffer barrier held for {time.time() - gate_start:.1f}s: Alice & Bob paused on the barrier frame while waiting for throttled Carol")

            carol_cdp.send("Network.emulateNetworkConditions", {
                "offline": False, "latency": 0, "downloadThroughput": -1, "uploadThroughput": -1,
            })
            trio = [alice, bob, carol]
            wait_all_playing(trio, 40)
            for pg in trio:
                wait_status(pg, "playing")
            time.sleep(1.5)
            assert_synced(trio, "after play (barrier released)")

            # Pause.
            alice.get_by_test_id("wp-pause-btn").click()
            for pg in trio:
                wait_status(pg, "paused")
            wait_until(lambda: all(sample(pg)["paused"] for pg in trio), 10, "everyone paused")
            time.sleep(0.5)
            sp, proj, _ = spread(trio)
            assert sp < SYNC_SPREAD_LIMIT_MS, f"after pause: spread {sp:.0f} ms ({proj})"
            print(f"[ok] after pause: paused frames within {sp:.0f} ms (< {SYNC_SPREAD_LIMIT_MS} ms)")

            assert_media_locked(bob, "host-only guest")
            alice.evaluate("mediaKeys.seekto({seekTime: 11.5})")
            wait_room_frame(trio, 11_500)
            alice.evaluate("mediaKeys.play({})")
            wait_all_playing(trio)
            bob.evaluate("mediaKeys.pause({})")
            assert not sample(bob)["paused"], "guest's media pause bypassed host-only controls"
            alice.evaluate("mediaKeys.pause({})")
            for page in trio:
                wait_status(page, "paused")
            print("[ok] Browser media keys obeyed host-only controls and drove all three players")

            # Seek while paused, then resume -> re-barrier -> synchronized start at the new position.
            alice.get_by_test_id("wp-seek-input").fill("50")
            alice.get_by_test_id("wp-seek-btn").click()
            for pg in trio:
                pg.wait_for_function(
                    "() => Math.abs(document.querySelector('[data-testid=\"prism-video-element\"]').currentTime - 50) < 0.5",
                    timeout=20_000,
                )
            alice.get_by_test_id("wp-play-btn").click()
            wait_all_playing(trio, 30)
            for pg in trio:
                wait_status(pg, "playing")
            time.sleep(1.5)
            assert_synced(trio, "after seek to 50 s + resume")
            assert all(abs(sample(pg)["pos"] - 50_000) < 15_000 for pg in trio), "positions should be near the 50 s seek target"

            # Seek while playing.
            alice.get_by_test_id("wp-seek-input").fill("20")
            alice.get_by_test_id("wp-seek-btn").click()
            wait_until(lambda: all(abs(sample(pg)["pos"] - 20_000) < 5_000 for pg in trio), 20, "members to jump to ~20 s")
            wait_all_playing(trio, 30)
            for pg in trio:
                wait_status(pg, "playing")
            time.sleep(1.5)
            assert_synced(trio, "after live seek to 20 s")

            # Open controls: Bob may pause once the host allows it.
            # Server-authoritative toggle: the checkbox reflects the room state after the round trip.
            alice.get_by_test_id("watch-party-open-controls").click()
            alice.wait_for_function(
                "() => document.querySelector('[data-testid=\"watch-party-open-controls\"]').checked", timeout=10_000
            )
            bob.wait_for_function(
                "() => !document.querySelector('[data-testid=\"wp-pause-btn\"]').disabled", timeout=10_000
            )
            bob.get_by_test_id("wp-pause-btn").click()
            for pg in trio:
                wait_status(pg, "paused")
            print("[ok] Open-control mode: Bob paused the room for everyone")

            bob.evaluate("mediaKeys.seekto({seekTime: 18})")
            wait_room_frame(trio, 18_000)
            bob.evaluate("mediaKeys.seekforward({seekOffset: 4.5})")
            wait_room_frame(trio, 22_500)
            bob.evaluate("mediaKeys.play({})")
            wait_all_playing(trio)
            bob.evaluate("mediaKeys.stop({})")
            for page in trio:
                wait_status(page, "paused")
            print("[ok] Open controls let a guest seek, start and stop the room with media keys")

            carol.get_by_test_id("prism-video-element").evaluate(HOLD_CLOCK_JS, 900)
            alice.get_by_test_id("wp-play-btn").click()
            wait_all_playing(trio, 30)
            time.sleep(1.5)
            assert carol.get_by_test_id("prism-video-element").get_attribute("data-held") == "true"
            assert_synced(trio, "after a 900 ms delayed media clock")
            bob.get_by_test_id("wp-pause-btn").click()
            for pg in trio:
                wait_status(pg, "paused")

            # Chat + reaction.
            bob.get_by_test_id("wp-chat-input").fill("hello party")
            bob.get_by_test_id("wp-chat-send").click()
            carol.get_by_test_id("wp-react-👍").click()
            for pg in (alice, carol):
                pg.wait_for_function(
                    "() => document.querySelector('[data-testid=\"wp-chat-log\"]')?.innerText.includes('hello party')",
                    timeout=10_000,
                )
            alice.wait_for_function(
                "() => document.querySelector('[data-testid=\"wp-chat-log\"]')?.innerText.includes('👍')", timeout=10_000
            )
            print("[ok] Chat message and reaction delivered to every member")

            def drop_room_link(silent=False):
                previous = bob.evaluate("""silent => {
                    roomLink.down = true;
                    roomLink.silent = silent;
                    if (!silent) roomLink.socket.close();
                    return roomLink.attempts;
                }""", silent)
                wait_until(lambda: not members_connected(alice, ["Bob"]), 16 if silent else 5, "Bob to disconnect")
                bob.wait_for_function("previous => roomLink.attempts > previous", arg=previous, timeout=5_000)
                bob.evaluate("roomLink.silent = false")
                current = sample(bob)
                assert current["paused"] and current["rate"] == 1, f"offline player still following room: {current}"
                wait_status(bob, "reconnecting", timeout=2000)
                assert_room_hidden(bob)
                assert_media_locked(bob, "offline guest")

            def assert_room_hidden(page):
                assert page.evaluate("navigator.mediaSession.metadata === null"), "offline room left Now Playing details"
                for control in ("watch-party-invite-code", "watch-party-member-Alice", "wp-chat-log",
                                "wp-chat-input", "wp-play-btn", "wp-seek-btn", "watch-party-open-controls"):
                    assert not page.get_by_test_id(control).count(), f"disconnected room exposed {control}"

            def rejected_exit(page, action, peer):
                ending = action == "end"
                message = f"retry {action}"
                chat = page.get_by_test_id("wp-chat-input")
                chat.fill(message)
                path = "**/api/v1/watch-party/*" if ending else "**/api/v1/watch-party/*/leave"
                held = []
                page.route(path, lambda route: held.append(route), times=1)
                button = page.get_by_test_id(f"wp-{action}-btn")
                with page.expect_request(path, timeout=5000):
                    button.click()
                request = held.pop()
                assert request.request.method == ("DELETE" if ending else "POST")
                panel = page.get_by_test_id("watch-party-panel")
                locked = panel.is_visible() and button.is_disabled() and page.get_by_test_id("wp-leave-btn").is_disabled()
                request.fulfill(status=503, json={"message": "fixture database error"})
                assert panel.is_visible(), f"{action} returned to solo without confirmation"
                assert locked, f"overlapping exits possible during {action}"
                alert = panel.get_by_role("alert").filter(has_text="Try again")
                alert.wait_for(timeout=3000)
                assert "try again" in alert.inner_text().lower() and button.is_enabled()
                if ending:
                    original = page.viewport_size
                    seek = page.get_by_test_id("wp-seek-input")
                    assert seek.input_value() == "12"
                    check_contrast(page, [seek, chat])
                    for width, height in ((390, 640), (390, 844), (820, 844), (1280, 844), (1920, 844)):
                        page.set_viewport_size({"width": width, "height": height})
                        for theme in ("light", "dark"):
                            page.emulate_media(color_scheme=theme, reduced_motion="reduce")
                            page.wait_for_function("theme => document.documentElement.dataset.theme === theme", arg=theme)
                            button.scroll_into_view_if_needed()
                            for control in (alert, button, page.get_by_test_id("wp-leave-btn")):
                                bounds = control.bounding_box()
                                assert bounds and 0 <= bounds["x"] <= width - bounds["width"] + 1, (width, bounds)
                                assert 0 <= bounds["y"] <= height + 1 - bounds["height"], (width, bounds)
                            frame = page.get_by_test_id("prism-video-element").bounding_box()
                            assert frame and frame["height"] >= 100, (width, height, frame)
                            if shots := os.environ.get("PRISM_P7_SHOTS"):
                                page.screenshot(path=Path(shots) / f"room-exit-{width}x{height}-{theme}.png", animations="disabled")
                    page.set_viewport_size(original)
                    page.emulate_media(color_scheme="light", reduced_motion="no-preference")
                assert not page.get_by_test_id("minimize-to-audio-btn").count()
                assert not page.get_by_test_id("prism-video-element").evaluate("video => video.controls")
                assert not page.get_by_test_id("video-controls").count()
                wait_all_playing([page, peer], 5)
                assert chat.input_value() == message
                page.get_by_test_id("wp-chat-send").click()
                peer.get_by_test_id("wp-chat-log").get_by_text(message, exact=False).wait_for(timeout=5000)
                print(f"[ok] Pending {action} blocked duplicate exits; HTTP 503 kept playback and chat live for retry")

            alice.get_by_test_id("wp-play-btn").click()
            wait_all_playing(trio)
            drop_room_link()
            alice.get_by_test_id("wp-pause-btn").click()
            wait_status(alice, "paused")
            alice.get_by_test_id("wp-seek-input").fill("12")
            alice.get_by_test_id("wp-seek-btn").click()
            wait_until(lambda: abs(sample(alice)["pos"] - 12_000) < 100, 10, "offline seek")
            wait_status(alice, "paused")
            bob.evaluate("roomLink.down = false")
            wait_status(bob, "paused")
            wait_until(lambda: abs(sample(bob)["pos"] - 12_000) < 100, 10, "reconnected paused frame")
            assert sample(bob)["paused"] and "hello party" in bob.get_by_test_id("wp-chat-log").inner_text()
            alice.get_by_test_id("wp-play-btn").click()
            wait_all_playing(trio)
            version = alice.get_by_test_id("watch-party-panel").get_attribute("data-version")
            drop_room_link(silent=True)
            bob.evaluate("roomLink.down = false")
            wait_all_playing(trio)
            assert bob.get_by_test_id("watch-party-panel").get_attribute("data-version") == version
            assert_synced(trio, "after reconnect at the same room version")

            rejected_exit(alice, "end", carol)
            drop_room_link()
            end_requests = []
            alice.route("**/api/v1/watch-party/*", lambda route: end_requests.append(route), times=1)
            with alice.expect_request("**/api/v1/watch-party/*"):
                alice.get_by_test_id("wp-end-btn").press("Enter")
            ending = end_requests.pop()
            confirmation = ending.fetch()
            assert confirmation.ok
            carol.get_by_test_id("wp-closed").wait_for(timeout=5000)
            alice.get_by_test_id("wp-closed").wait_for(timeout=5000)
            assert_media_locked(alice, "pending room closure")
            ending.fulfill(response=confirmation)
            bob.evaluate("roomLink.down = false")
            for viewer in (bob, carol):
                viewer.get_by_test_id("wp-closed").wait_for(timeout=10_000)
                assert sample(viewer)["paused"]
                assert_room_hidden(viewer)
                assert_media_locked(viewer, "closed room")
                assert not viewer.get_by_test_id("minimize-to-audio-btn").count()
            attempts = bob.evaluate("roomLink.attempts")
            bob.wait_for_timeout(2200)
            assert bob.evaluate("roomLink.attempts") == attempts, "closed room kept reconnecting"
            print("[ok] Recovered missed pause and seek; closed room stopped live and disconnected clients")

            alice.get_by_test_id("watch-party-panel").wait_for(state="detached")
            assert alice.get_by_test_id("minimize-to-audio-btn").is_visible()
            alice.evaluate("mediaKeys.seekto({seekTime: 6.5}); mediaKeys.play({})")
            wait_until(lambda: not sample(alice)["paused"] and 6500 <= sample(alice)["pos"] < 8500,
                       5, "solo media keys after ending the room")
            alice.evaluate("mediaKeys.pause({})")
            assert sample(alice)["paused"]
            print("[ok] The host's media keys returned to solo playback after ending the room")

            assert traffic["carol"]["worker_media"], "the local movie should be worker-streamed"
            for pg in trio:
                pg.get_by_test_id("close-player-btn").click()

            # ---- B. Direct encrypted-S3 movie: sync with 0 worker media bytes ----------------------
            for rec in traffic.values():
                rec["minio"].clear()
                rec["worker_media"].clear()

            def wait_direct_movie(pg):
                pg.wait_for_function("""() => {
                    const video = document.querySelector('[data-testid="prism-video-element"]');
                    if (!video?.src || video.readyState < 1) return false;
                    const url = new URL(video.src);
                    return url.origin === location.origin && url.pathname.startsWith('/prism-media/') && !url.search;
                }""", timeout=20_000)
                assert "Direct Encrypted S3" in pg.get_by_test_id("playback-delivery-badge").text_content()

            open_movie(alice, "Cipher Party")
            wait_direct_movie(alice)
            reveal_video_controls(alice)
            alice.get_by_test_id("watch-party-btn").click()
            alice.get_by_test_id("watch-party-panel").wait_for(timeout=10_000)
            code2 = alice.get_by_test_id("watch-party-invite-code").inner_text().strip()
            assert code2 != code
            alice.get_by_test_id("wp-seek-input").fill("8")
            alice.get_by_test_id("wp-seek-btn").click()
            wait_status(alice, "paused")
            held_sessions = []
            bob.route("**/api/v1/playback/session", lambda route: held_sessions.append(route), times=1)
            with bob.expect_request("**/api/v1/playback/session"):
                join(bob, code2)
            wait_status(bob, "paused")
            assert len(held_sessions) == 1 and sample(bob)["ready"] == 0
            held_sessions.pop().continue_()
            wait_direct_movie(bob)
            wait_until(lambda: abs(sample(bob)["pos"] - 8000) < 100 and sample(bob)["ready"] >= 3,
                       10, "paused room frame after the encrypted source loads")
            assert sample(bob)["paused"]
            print("[ok] Paused room restored the 8 s frame after a delayed encrypted playback session")
            duo = [alice, bob]
            for pg in duo:
                wait_until(lambda pg=pg: members_connected(pg, ["Alice", "Bob"]), 20, "both members connected")
            alice.get_by_test_id("wp-play-btn").click()
            wait_all_playing(duo, 30)
            for pg in duo:
                wait_status(pg, "playing")
            time.sleep(1.5)
            assert_synced(duo, "encrypted S3: after play")
            alice.get_by_test_id("wp-seek-input").fill("40")
            alice.get_by_test_id("wp-seek-btn").click()
            wait_until(lambda: all(abs(sample(pg)["pos"] - 40_000) < 5_000 for pg in duo), 20, "members to jump to ~40 s")
            wait_all_playing(duo, 30)
            for pg in duo:
                wait_status(pg, "playing")
            time.sleep(1.5)
            assert_synced(duo, "encrypted S3: after live seek to 40 s")
            alice.get_by_test_id("prism-video-element").evaluate("""video => {
                video.addEventListener('pause', () => { video.dataset.waited = 'true'; }, {once: true});
            }""")
            bob.get_by_test_id("prism-video-element").evaluate(HOLD_CLOCK_JS)
            bob.wait_for_function(
                "() => document.querySelector('[data-testid=prism-video-element]')?.dataset.stallMs",
                timeout=5000,
            )
            held_ms = int(bob.get_by_test_id("prism-video-element").get_attribute("data-stall-ms"))
            assert 1100 <= held_ms < 2000, f"unexpected room stall delay: {held_ms} ms"
            alice.wait_for_function(
                "() => document.querySelector('[data-testid=prism-video-element]')?.dataset.waited === 'true'",
                timeout=5000,
            )
            wait_all_playing(duo, 10)
            assert_synced(duo, f"encrypted S3: after a {held_ms} ms stall and restart")
            for label in ("alice", "bob"):
                gets = [span for method, span in traffic[label]["minio"] if method == "GET"]
                assert len(gets) > 1 and all(span.startswith("bytes=") for span in gets), (label, gets)
                assert not traffic[label]["worker_media"], (
                    f"{label}: worker proxied media bytes during an encrypted-S3 watch party: {traffic[label]['worker_media']}"
                )
            print("[ok] Encrypted-S3 watch party: both members decrypt directly from MinIO, 0 worker media requests")
            rejected_exit(bob, "leave", alice)
            bob.get_by_test_id("wp-leave-btn").click()
            bob.get_by_test_id("watch-party-panel").wait_for(state="detached", timeout=5000)
            alice.get_by_test_id("watch-party-member-Bob").wait_for(state="detached", timeout=5000)
            assert sample(bob)["paused"] and not sample(alice)["paused"]
            assert bob.get_by_test_id("minimize-to-audio-btn").is_visible()
            print("[ok] Guest left on retry and returned to paused solo controls; the host kept playing")
            for pg in duo:
                pg.get_by_test_id("close-player-btn").click()

            # ---- C. Playlists (manual / collaborative / smart), loudness normalization, stats -----
            listen = api("GET", "/api/v1/listen/home")
            tone_ids = {t["title"]: t["id"] for t in listen["recent_tracks"] if t["title"].endswith("Tone")}
            assert set(tone_ids) == {"Loud Tone", "Quiet Tone", "Tagged Tone"}, tone_ids

            def loudness(title):
                return api("GET", f"/api/v1/items/{tone_ids[title]}/loudness")

            for title, level in (("Loud Tone", -14.0), ("Quiet Tone", -30.0)):
                l = wait_until(lambda t=title: (x := loudness(t)) and x.get("track_gain_db") is not None and x, 90, f"R128 for {title}")
                assert l["method"] == "r128", l
                assert abs(l["integrated_lufs"] - level) <= 0.5, (title, l)
            tagged = loudness("Tagged Tone")
            assert tagged["method"] == "tags" and abs(tagged["track_gain_db"] - -3.5) < 0.01, tagged
            print("[ok] R128 (pure Rust) measured untagged tones within ±0.5 LU; ReplayGain tags preferred when present")

            go(alice, "listen")
            alice.get_by_test_id("listen-sub-playlists").click()
            alice.get_by_test_id("new-playlist-btn").click()
            alice.get_by_test_id("new-playlist-name").fill("Road Trip")
            alice.get_by_test_id("create-playlist-btn").click()
            alice.get_by_test_id("playlist-detail").wait_for(timeout=10_000)
            alice.get_by_test_id("playlist-back-btn").click()
            alice.get_by_test_id("nav-listen").click()
            for title in ("Loud Tone", "Quiet Tone"):
                alice.get_by_test_id(f"add-to-playlist-{title}").click()
                alice.get_by_test_id("add-to-playlist-option-Road Trip").click()
                alice.get_by_test_id(f"added-to-playlist-{title}").wait_for(state="attached", timeout=10_000)
            alice.get_by_test_id("listen-sub-playlists").click()
            alice.get_by_test_id("playlist-card-Road Trip").click()
            alice.get_by_test_id("playlist-entry-Quiet Tone").wait_for(timeout=10_000)
            alice.get_by_test_id("playlist-move-down-0").click()
            alice.wait_for_function(
                "() => document.querySelector('[data-testid=\"playlist-entry-Quiet Tone\"]')?.dataset.position === '0'",
                timeout=10_000,
            )
            alice.get_by_test_id("playlist-share-open").click()
            alice.get_by_test_id("share-username").fill("bob")
            alice.get_by_test_id("share-btn").click()
            alice.get_by_test_id("playlist-collaborator-bob").wait_for(timeout=10_000)
            alice.keyboard.press("Escape")
            print("[ok] Manual playlist built via add-to-playlist, reordered, and shared with Bob (can edit)")

            go(bob, "listen")
            bob.get_by_test_id("listen-sub-playlists").click()
            bob.get_by_test_id("playlist-card-Road Trip").click()
            bob.get_by_test_id("playlist-entry-Loud Tone").wait_for(timeout=10_000)
            assert bob.get_by_test_id("delete-playlist-btn").count() == 0, "collaborators cannot delete"
            bob.get_by_test_id("playlist-remove-1").click()
            bob.wait_for_function(
                "() => !document.querySelector('[data-testid=\"playlist-entry-Loud Tone\"]')", timeout=10_000
            )
            alice.get_by_test_id("playlist-back-btn").click()
            alice.get_by_test_id("playlist-card-Road Trip").click()
            alice.get_by_test_id("playlist-entry-Quiet Tone").wait_for(timeout=10_000)
            alice.wait_for_function(
                "() => !document.querySelector('[data-testid=\"playlist-entry-Loud Tone\"]')", timeout=10_000
            )  # Bob's collaborative edit becomes visible to Alice after refetch
            alice.get_by_test_id("playlist-back-btn").click()
            print("[ok] Collaborative edit: Bob removed a track; Alice sees the change")

            alice.get_by_test_id("new-playlist-btn").click()
            alice.get_by_test_id("new-playlist-name").fill("Quiet Ones")
            alice.get_by_test_id("new-playlist-kind").select_option("smart")
            alice.get_by_test_id("smart-rule-field-0").select_option("title")
            alice.get_by_test_id("smart-rule-op-0").select_option("contains")
            alice.get_by_test_id("smart-rule-value-0").fill("quiet")
            alice.get_by_test_id("smart-preview-btn").click()
            alice.get_by_test_id("smart-preview-item-Quiet Tone").wait_for(timeout=10_000)
            assert alice.get_by_test_id("smart-preview-item-Loud Tone").count() == 0
            alice.get_by_test_id("create-playlist-btn").click()
            alice.get_by_test_id("playlist-entry-Quiet Tone").wait_for(timeout=10_000)
            assert "1 items" in alice.get_by_test_id("playlist-count").inner_text()
            print("[ok] Smart playlist (title contains 'quiet') evaluated server-side in Postgres")

            # Normalization: play the quiet tone from the smart playlist -> +12 dB Web Audio gain.
            alice.get_by_test_id("playlist-play-0").click()

            def norm_attr():
                return alice.evaluate(
                    "() => { const a = document.querySelector('[data-testid=\"prism-audio-element\"]');"
                    " return a ? [a.dataset.normalizationGainDb, a.dataset.normalizationPath, a.dataset.normalizationLinear, !a.paused] : null; }"
                )

            got = wait_until(lambda: (v := norm_attr()) and v[0] not in (None, "0") and v, 20, "normalization gain applied")
            assert abs(float(got[0]) - 12.0) <= 0.5 and got[1] == "webaudio", got
            assert abs(float(got[2]) - 10 ** (float(got[0]) / 20)) < 0.01, got
            alice.get_by_test_id("mini-player-expand").click()
            alice.get_by_test_id("normalization-select").select_option("off")
            wait_until(lambda: norm_attr()[0] == "0", 10, "normalization off")
            alice.get_by_test_id("normalization-select").select_option("track")
            wait_until(lambda: abs(float(norm_attr()[0]) - 12.0) <= 0.5, 10, "normalization back on")
            alice.get_by_test_id("mini-player-expand").click()
            print(f"[ok] Web Audio normalization: quiet tone boosted {got[0]} dB (linear {float(got[2]):.2f}); off/track toggle persisted")

            # Let the persistent player report progress (5 s cadence) so history/stats fill in.
            wait_until(lambda: norm_attr()[3], 10, "audio playing")
            time.sleep(11)
            go(alice, "listen")
            alice.get_by_test_id("listen-stats-open").click()
            alice.get_by_test_id("history-entry-Quiet Tone").wait_for(timeout=15_000)
            alice.wait_for_function(
                "() => Number(document.querySelector('[data-testid=\"stats-tracks-played\"]')?.innerText) >= 1", timeout=15_000
            )
            assert "Quiet Tone" in alice.get_by_test_id("stats-top-track-0").inner_text()
            print("[ok] Listening history + stats recorded from real playback progress")
            alice.keyboard.press("Escape")
            alice.get_by_test_id("listen-stats-dialog").wait_for(state="hidden", timeout=5000)
            alice.get_by_test_id("mini-player-toggle").click()  # pause the tone before reading

            # ---- D. Highlights / notes / bookmarks synced across two devices, export, shelves, goals, series ----
            home = wait_until(
                lambda: (h := api("GET", "/api/v1/read/home")) and len(h["all_books"]) >= 4 and h, 60, "books scanned"
            )
            book_ids = {b["title"]: b["id"] for b in home["all_books"]}
            assert {"Saga One", "Saga Two", "Saga Three", "Field Guide"} <= set(book_ids), book_ids

            # Goals first, so the reading below counts toward them.
            go(alice, "read", "progress")
            alice.get_by_test_id("reading-goals").wait_for(timeout=10_000)
            for target, metric, period in (("5", "books", "year"), ("20", "pages", "week")):
                alice.get_by_test_id("goal-add-btn").click()
                alice.get_by_test_id("goal-target").fill(target)
                alice.get_by_test_id("goal-metric").select_option(metric)
                alice.get_by_test_id("goal-period").select_option(period)
                alice.get_by_test_id("goal-save-btn").click()
                alice.get_by_test_id(f"goal-{metric}-{period}").wait_for(timeout=10_000)

            _, tablet = login("alice-tablet", "alice")  # Alice's second device
            for pg in (alice, tablet):
                go(pg, "read", "library")
                pg.get_by_test_id("book-card-Saga One").last.click()
                pg.wait_for_function(
                    "() => document.querySelector('[data-testid=\"epub-content-viewport\"]')?.innerText.includes('Prism keeps your books')",
                    timeout=15_000,
                )
            tablet.get_by_test_id("epub-annotations-btn").click()
            tablet.get_by_test_id("annotations-panel").wait_for(timeout=5_000)

            viewport = '[data-testid="epub-content-viewport"]'
            assert alice.evaluate(SELECT_TEXT_JS, [viewport, "keeps your books"]), "select text on device 1"
            alice.get_by_test_id("epub-highlight-color-green").click()
            hl = alice.locator('[data-testid^="epub-highlight-"][data-color="green"]')
            hl.wait_for(state="attached", timeout=10_000)
            hl_id = hl.get_attribute("data-testid").removeprefix("epub-highlight-")
            assert int(hl.get_attribute("data-rects")) >= 1, "highlight painted over the selected text"
            synced = tablet.locator(f'[data-testid="epub-highlight-{hl_id}"]')
            synced.wait_for(state="attached", timeout=15_000)
            assert synced.get_attribute("data-color") == "green" and int(synced.get_attribute("data-rects")) >= 1
            assert "keeps your books" in tablet.get_by_test_id(f"annotation-{hl_id}").inner_text()
            print("[ok] EPUB highlight (CFI range) created on device 1 rendered on device 2 within the sync interval")

            assert alice.evaluate(SELECT_TEXT_JS, [viewport, "readable everywhere"])
            alice.get_by_test_id("epub-add-note-btn").click()
            alice.get_by_test_id("annotation-note-input").fill("Cross-device **note** from device 1")
            alice.get_by_test_id("annotation-note-save").click()
            note_item = tablet.locator('[data-testid^="annotation-"][data-note*="Cross-device"]')
            note_item.wait_for(timeout=15_000)
            note_id = note_item.get_attribute("data-testid").removeprefix("annotation-")
            tablet.locator(f'[data-testid="epub-highlight-{note_id}"][data-has-note="true"]').wait_for(state="attached", timeout=10_000)
            # Device 2 edits the note and deletes the first highlight; device 1 converges.
            note_item.get_by_test_id("annotation-edit").click()
            tablet.get_by_test_id("annotation-note-input").fill("Edited on the tablet")
            tablet.get_by_test_id("annotation-note-save").click()
            tablet.get_by_test_id(f"annotation-{hl_id}").get_by_test_id("annotation-delete").click()
            alice.wait_for_function(
                f"() => !document.querySelector('[data-testid=\"epub-highlight-{hl_id}\"]')", timeout=15_000
            )
            alice.get_by_test_id("epub-annotations-btn").click() if not alice.get_by_test_id("annotations-panel").count() else None
            alice.locator(f'[data-testid="annotation-{note_id}"][data-note="Edited on the tablet"]').wait_for(timeout=15_000)
            alice.get_by_test_id("epub-bookmark-btn").click()
            tablet.locator('[data-testid="epub-bookmark-btn"][data-bookmarked="true"]').wait_for(timeout=15_000)
            print("[ok] Notes editor + edits/deletes/bookmarks sync both ways between devices (incremental since + tombstones)")

            with alice.expect_download() as dl:
                alice.get_by_test_id("annotations-export-md").click()
            client_md = Path(dl.value.path()).read_text()
            server_md = urllib.request.urlopen(urllib.request.Request(
                f"{base_url}/api/v1/items/{book_ids['Saga One']}/annotations/export",
                headers={"Authorization": f"Bearer {token}"},
            ), timeout=15).read().decode()
            assert client_md == server_md, f"client/worker Markdown differ:\n{client_md}\n---\n{server_md}"
            assert client_md.startswith("# Saga One\n\n_Ada Lovelace · 2 annotations_\n\n## Chapter 1: Ownership\n"), client_md
            assert "> readable everywhere\n\nEdited on the tablet\n\n<sub>Highlight · yellow · " in client_md, client_md
            print("[ok] Markdown export: in-browser download is byte-identical to the worker's export")

            # Finish the book on device 1 (chapter turn + last chapter) -> pages + completion for goals/series.
            alice.get_by_test_id("epub-next-btn").click()
            alice.wait_for_function(
                "() => document.querySelector('[data-testid=\"epub-content-viewport\"]')?.innerText.includes('AES-256-GCM')",
                timeout=10_000,
            )
            for pg in (alice, tablet):
                pg.get_by_test_id("close-epub-btn").click()

            # PDF: select in the pdf.js text layer -> page/rect highlight, visible on the other device.
            alice.get_by_test_id("book-card-Field Guide").last.click()
            alice.wait_for_function(
                "() => document.querySelector('[data-testid=\"pdf-text-layer\"]')?.innerText.includes('Field Guide - Page 1')",
                timeout=20_000,
            )
            assert alice.evaluate(SELECT_TEXT_JS, ['[data-testid="pdf-text-layer"]', "Field Guide"])
            alice.get_by_test_id("pdf-highlight-color-blue").click()
            phl = alice.locator('[data-testid^="pdf-highlight-"][data-rects]')
            phl.wait_for(state="attached", timeout=10_000)
            pid = phl.get_attribute("data-testid").removeprefix("pdf-highlight-")
            rect = alice.evaluate(
                "(id) => { const b = document.querySelector(`[data-testid=\"pdf-highlight-${id}\"] > div`).getBoundingClientRect();"
                " const p = document.querySelector('[data-pdf-page]').getBoundingClientRect();"
                " return [(b.left - p.left) / p.width, (b.top - p.top) / p.height, b.width / p.width]; }",
                pid,
            )
            assert 0.05 < rect[0] < 0.2 and 0.05 < rect[1] < 0.15 and rect[2] > 0.05, f"highlight rect off target: {rect}"
            alice.get_by_test_id("pdf-bookmark-btn").click()
            tablet.get_by_test_id("book-card-Field Guide").last.click()
            tablet.locator(f'[data-testid="pdf-highlight-{pid}"]').wait_for(state="attached", timeout=20_000)
            tablet.locator('[data-testid="pdf-bookmark-btn"][data-bookmarked="true"]').wait_for(timeout=15_000)
            for pg in (alice, tablet):
                pg.get_by_test_id("close-pdf-btn").click()
            print(f"[ok] PDF text-layer highlight stored as normalized page rect {[round(v, 3) for v in rect]} and synced")

            # Audiobook timestamp bookmark from the persistent player.
            go(alice, "listen")
            alice.get_by_test_id("browse-tile-audiobooks").click()
            alice.get_by_test_id("audio-card-The Long Listen").click(position={"x": 12, "y": 12})
            alice.get_by_test_id("play-audiobook-btn").click()
            wait_until(lambda: alice.evaluate(
                "() => { const a = document.querySelector('[data-testid=\"prism-audio-element\"]'); return a && !a.paused && a.currentTime > 2; }"
            ), 20, "audiobook playing")
            alice.get_by_test_id("mini-player-expand").click()
            at_click_ms = alice.evaluate("() => document.querySelector('[data-testid=\"prism-audio-element\"]').currentTime * 1000")
            alice.get_by_test_id("audio-bookmark-btn").click()
            bm = alice.get_by_test_id("audio-bookmarks").locator('[data-testid^="annotation-"][data-kind="bookmark"]')
            bm.wait_for(timeout=10_000)
            alice.get_by_test_id("mini-player-expand").click()
            audiobook_id = api("GET", "/api/v1/listen/home")["recent_audiobooks"][0]["id"]
            marks = api("GET", f"/api/v1/items/{audiobook_id}/annotations")["annotations"]
            assert len(marks) == 1 and marks[0]["locator"]["type"] == "audio_time", marks
            assert abs(marks[0]["locator"]["position_ms"] - at_click_ms) < 1500, (marks, at_click_ms)
            print(f"[ok] Audiobook timestamp bookmark at {marks[0]['locator']['position_ms']} ms")

            # Bookshelves, goals and series progress in the Read tab.
            go(alice, "read", "library")
            alice.get_by_test_id("new-shelf-open").click()
            alice.get_by_test_id("new-shelf-name").fill("Favorites")
            alice.get_by_test_id("create-shelf-btn").click()
            alice.get_by_test_id("shelf-empty").wait_for(timeout=10_000)
            alice.get_by_test_id("shelf-chip-all").click()
            for title in ("Saga One", "Field Guide"):
                alice.get_by_test_id("books-grid").get_by_test_id(f"title-menu-{title}").click()
                alice.get_by_test_id("shelf-option-Favorites").click()
            alice.locator('[data-testid="shelf-chip-Favorites"][data-count="2"]').wait_for(timeout=10_000)
            alice.get_by_test_id("shelf-chip-Favorites").click()
            alice.get_by_test_id("book-card-Field Guide").wait_for(timeout=10_000)
            assert alice.get_by_test_id("book-card-Saga Two").count() == 0
            alice.get_by_test_id("books-grid").get_by_test_id("title-menu-Field Guide").click()
            alice.get_by_test_id("shelf-remove-Field Guide").click()
            alice.locator('[data-testid="shelf-chip-Favorites"][data-count="1"]').wait_for(timeout=10_000)
            alice.get_by_test_id("new-shelf-open").click()
            alice.get_by_test_id("new-shelf-name").fill("favorites")
            alice.get_by_test_id("create-shelf-btn").click()
            alice.get_by_test_id("shelf-error").wait_for(timeout=10_000)
            alice.keyboard.press("Escape")
            alice.get_by_test_id("shelf-chip-all").click()
            print("[ok] Bookshelves: create, add from book cards, filter, remove, duplicate-name rejection")
            alice.get_by_test_id("read-sub-progress").click()

            alice.wait_for_function(
                "() => Number(document.querySelector('[data-testid=\"goal-books-year\"]')?.dataset.current) >= 1"
                " && Number(document.querySelector('[data-testid=\"goal-pages-week\"]')?.dataset.current) >= 2",
                timeout=15_000,
            )
            saga = alice.get_by_test_id("series-Prism Saga")
            alice.locator('[data-testid="series-Prism Saga"][data-completed="1"][data-total="3"]').wait_for(timeout=15_000)
            assert "Saga Two" in alice.get_by_test_id("series-next-Prism Saga").inner_text(), saga.inner_text()
            alice.get_by_test_id("series-next-Prism Saga").click()
            alice.wait_for_function(
                "() => document.querySelector('[data-testid=\"epub-content-viewport\"]')?.innerText.includes('The sequel begins')",
                timeout=15_000,
            )
            alice.get_by_test_id("close-epub-btn").click()
            goals = {f"{g['metric']}-{g['period']}": g["current"] for g in api("GET", "/api/v1/me/reading-goals")}
            print(f"[ok] Reading goals from real reading sessions {goals}; series 1/3 read with 'Next: Saga Two' opening the sequel")

            with alice.expect_download() as dl:
                alice.get_by_test_id("export-all-annotations-btn").click()
            library_md = Path(dl.value.path()).read_text()
            for needle in ("# Prism annotations\n", "\n## Saga One\n", "\n## Field Guide\n", "\n### Page 1\n", "\n## The Long Listen\n", "Bookmark · 0:00:"):
                assert needle in library_md, f"missing {needle!r} in library export:\n{library_md}"
            print("[ok] Library-wide Markdown export covers EPUB, PDF and audiobook annotations")

            # ---- E. Intro / credits skip in the web player -----------------------------------------
            VIDEO_JS = "() => { const v = document.querySelector('[data-testid=\"prism-video-element\"]'); return v && { t: v.currentTime * 1000, ready: v.readyState, paused: v.paused, auto: v.dataset.autoSkipped || '' }; }"

            def open_episode(code):
                go(alice, "watch", "home")
                alice.get_by_test_id("media-card-Prism Signal").click(position={"x": 12, "y": 12})
                alice.get_by_test_id(f"season-tab-Season {int(code[1:3])}").click()
                alice.get_by_test_id(f"play-episode-{code}").click()
                alice.get_by_test_id("video-player-modal").wait_for(timeout=8000)
                wait_until(lambda: (v := alice.evaluate(VIDEO_JS)) and v["ready"] >= 1, 20, f"{code} video metadata")
                alice.evaluate("() => { const v = document.querySelector('[data-testid=\"prism-video-element\"]'); v.muted = true; return v.play().catch(() => null); }")

            def seek(ms):
                alice.evaluate("(ms) => { document.querySelector('[data-testid=\"prism-video-element\"]').currentTime = ms / 1000; }", ms)

            two = intro_truth["season1"][1]
            intro_end_ms = detected[two["title"]][1]["intro"]["end_ms"]
            open_episode("S01E02")
            assert alice.get_by_test_id("skip-intro-btn").count() == 0, "Skip Intro shown before the intro"
            seek(round(two["intro"][0] * 1000) + 1500)
            skip = alice.get_by_test_id("skip-intro-btn")
            skip.wait_for(timeout=10_000)
            assert int(skip.get_attribute("data-target-ms")) == intro_end_ms
            skip.click()
            wait_until(lambda: abs(alice.evaluate(VIDEO_JS)["t"] - intro_end_ms) < 1500, 10, "jump to the intro end")
            alice.get_by_test_id("skip-intro-btn").wait_for(state="detached", timeout=5000)
            landed = alice.evaluate(VIDEO_JS)["t"]
            assert abs(landed - two["intro"][1] * 1000) <= 1500, f"landed at {landed} ms, intro ends {two['intro'][1]} s"
            print(f"[ok] Skip Intro appeared inside the intro and jumped to {landed:.0f} ms (intro ends {two['intro'][1] * 1000:.0f} ms)")

            seek(round(two["credits"][0] * 1000) + 1500)
            skip_credits = alice.get_by_test_id("skip-credits-btn")
            skip_credits.wait_for(timeout=10_000)
            credits_end = int(skip_credits.get_attribute("data-target-ms"))
            assert abs(credits_end - two["credits"][1] * 1000) <= 1000, credits_end
            skip_credits.click()
            wait_until(lambda: alice.evaluate(VIDEO_JS)["t"] >= credits_end - 1500, 10, "jump past the credits")
            print(f"[ok] Skip Credits jumped to the end ({credits_end} ms)")

            # Auto-skip setting: persisted server-side, then the intro is skipped without a click.
            open_video_settings(alice)
            alice.get_by_test_id("auto-skip-intro-toggle").check()
            wait_until(lambda: api("GET", "/api/v1/me/preferences/playback")["auto_skip_intro"] is True, 10, "auto-skip preference saved")
            alice.get_by_test_id("close-player-btn").click()
            one = intro_truth["season1"][0]
            open_episode("S01E01")
            open_video_settings(alice)
            assert alice.get_by_test_id("auto-skip-intro-toggle").is_checked()
            seek(round(one["intro"][0] * 1000) + 500)
            wait_until(lambda: "intro" in alice.evaluate(VIDEO_JS)["auto"], 15, "intro auto-skipped")
            alice.get_by_test_id("auto-skip-notice").wait_for(timeout=5000)
            auto_landed = alice.evaluate(VIDEO_JS)["t"]
            assert abs(auto_landed - one["intro"][1] * 1000) <= 1500, f"auto-skip landed at {auto_landed} ms"
            assert alice.get_by_test_id("skip-intro-btn").count() == 0
            alice.get_by_test_id("auto-skip-intro-toggle").uncheck()
            wait_until(lambda: api("GET", "/api/v1/me/preferences/playback")["auto_skip_intro"] is False, 10, "auto-skip preference cleared")
            alice.get_by_test_id("close-player-btn").click()
            print(f"[ok] Auto-skip intro (saved preference) jumped S01E01 to {auto_landed:.0f} ms without a click")

            ch = intro_truth["chaptered"]
            chaptered = episodes_by_title()[ch["title"]]
            cms = {m["marker_type"]: m for m in api("GET", f"/api/v1/items/{chaptered['id']}/markers")}
            for kind in ("recap", "intro", "credits"):
                assert cms[kind]["source"] == "chapter", cms
                assert abs(cms[kind]["start_ms"] - ch[kind][0] * 1000) <= 1000 and abs(cms[kind]["end_ms"] - ch[kind][1] * 1000) <= 1000, cms[kind]
            print("[ok] Chaptered episode: recap/intro/credits from container chapters")

            # ---- F. Collections, version switcher, kids profile (server-side enforcement) ----------
            go(alice, "watch", "home")
            alice.locator('[data-testid="collection-card-Sunny Hills Collection"][data-count="2"]').wait_for(timeout=15_000)
            assert alice.locator('[data-testid="collection-card-Sunny Hills Collection"] [data-collage="2"]').count() == 1, "no 2-poster collage"
            alice.get_by_test_id("collection-card-Sunny Hills Collection").click()
            alice.get_by_test_id("collection-page").wait_for(timeout=10_000)
            alice.get_by_test_id("collection-item-Sunny Hills").wait_for(timeout=10_000)
            alice.get_by_test_id("collection-item-Sunny Hills 2").wait_for(timeout=10_000)
            alice.get_by_test_id("detail-back").click()
            print("[ok] Collections: TMDB auto-grouped box set (2 films) with a collage cover and its own page")

            # Watch > Collections: create, rename, arrange, remove, add from a title's page, delete.
            go(alice, "watch", "collections")
            alice.get_by_test_id("collections-view").wait_for(timeout=10_000)
            alice.get_by_test_id("new-collection-btn").click()
            alice.get_by_test_id("new-collection-name").fill("Film Club")
            alice.get_by_test_id("new-collection-item-Night Terror").check()
            alice.get_by_test_id("new-collection-item-Sunny Hills").check()
            alice.get_by_test_id("create-collection-btn").click()
            alice.get_by_test_id("collection-page").wait_for(timeout=10_000)
            alice.get_by_test_id("collection-item-Night Terror").wait_for(timeout=10_000)
            alice.get_by_test_id("collection-edit").click()
            alice.get_by_test_id("appearance-name").fill("Movie Night")
            alice.get_by_test_id("collection-edit-overview").fill("Friday picks")
            alice.get_by_test_id("appearance-save").click()
            alice.get_by_role("heading", name="Movie Night").wait_for(timeout=10_000)
            mine = next(c for c in api("GET", "/api/v1/collections") if c["name"] == "Movie Night")
            assert mine["overview"] == "Friday picks" and mine["can_edit"], mine
            order = lambda: [i["title"] for i in api("GET", f"/api/v1/collections/{mine['id']}")["items"]]
            assert order() == ["Night Terror", "Sunny Hills"], order()
            alice.get_by_test_id("collection-arrange").click()
            alice.get_by_test_id("collection-down-Night Terror").click()
            wait_until(lambda: order() == ["Sunny Hills", "Night Terror"], 10, "collection reordered")
            alice.get_by_test_id("collection-remove-Sunny Hills").click()
            wait_until(lambda: order() == ["Night Terror"], 10, "item removed from collection")
            alice.get_by_test_id("collection-arrange").click()
            alice.get_by_test_id("detail-back").click()
            go(alice, "watch", "movies")
            # Movies: sort, filters (remembered across a reload), then "Part of" on a movie page.
            first_card = lambda: alice.locator('[data-testid="movies-grid"] [data-testid^="media-card-"]').first.get_attribute("data-testid")
            browse = lambda q: api("GET", f"/api/v1/watch/movies?{q}")
            alice.get_by_test_id("movies-grid").wait_for(timeout=10_000)
            alice.get_by_test_id("movies-sort").select_option("title")
            if alice.get_by_test_id("movies-order").get_attribute("data-order") == "asc":
                alice.get_by_test_id("movies-order").click()
            want = browse("sort=title&order=desc")["items"][0]["title"]
            wait_until(lambda: first_card() == f"media-card-{want}", 10, "Z-A sort")
            alice.get_by_test_id("movies-sort").select_option("year")
            want = browse("sort=year")["items"][0]["title"]
            wait_until(lambda: first_card() == f"media-card-{want}", 10, "newest first")
            decade = browse("")["decades"][0]
            alice.get_by_test_id("movies-decade").select_option(str(decade))
            alice.get_by_test_id("movies-unwatched").click()
            total = browse(f"decade={decade}&unwatched=true")["total"]
            wait_until(lambda: alice.get_by_test_id("movies-total").inner_text().strip() == str(total), 10, "filtered total")
            alice.reload()
            alice.get_by_test_id("movies-grid").wait_for(timeout=15_000)
            assert alice.get_by_test_id("movies-sort").input_value() == "year"
            assert alice.get_by_test_id("movies-decade").input_value() == str(decade)
            assert alice.get_by_test_id("movies-unwatched").get_attribute("aria-pressed") == "true"
            alice.get_by_test_id("movies-unwatched").click()
            alice.get_by_test_id("movies-decade").select_option("")
            alice.get_by_test_id("movies-sort").select_option("title")
            wait_until(lambda: alice.get_by_test_id("movies-total").inner_text().strip() == str(browse("")["total"]), 10, "filters cleared")
            print(f"[ok] Movies: sorted Z-A and by year, filtered to the {decade}s + unwatched ({total}), remembered across a reload")
            alice.get_by_test_id("media-card-Sunny Hills").click(position={"x": 12, "y": 12})
            alice.get_by_test_id("movie-page").wait_for(timeout=10_000)
            alice.get_by_test_id("part-of-Sunny Hills Collection").wait_for(timeout=10_000)
            alice.get_by_test_id("part-of-item-Sunny Hills 2").wait_for(timeout=5_000)
            assert alice.get_by_test_id("part-of-Movie Night").count() == 0, "Sunny Hills was removed from Movie Night"
            print("[ok] Movie page: Part of Sunny Hills Collection, with Sunny Hills 2")
            alice.get_by_test_id("detail-add-to-collection").click()
            alice.get_by_test_id("add-to-collection-option-Movie Night").click()
            wait_until(lambda: order() == ["Night Terror", "Sunny Hills"], 10, "added from the movie page")
            alice.get_by_test_id("detail-add-to-collection").click()
            alice.get_by_test_id("add-to-new-collection").click()
            alice.get_by_test_id("new-collection-name").fill("Scratch")
            alice.get_by_test_id("create-collection-btn").click()
            wait_until(lambda: any(c["name"] == "Scratch" and c["item_count"] == 1 for c in api("GET", "/api/v1/collections")), 10, "new collection from a title")
            alice.get_by_test_id("detail-back").click()
            go(alice, "watch", "collections")
            alice.locator('[data-testid="collection-card-Movie Night"][data-count="2"]').wait_for(timeout=10_000)
            alice.get_by_test_id("collection-card-Scratch").click()
            alice.get_by_test_id("delete-collection-btn").click()
            alice.get_by_test_id("collection-remove-confirm").click()
            alice.get_by_test_id("collections-view").wait_for(timeout=10_000)
            wait_until(lambda: alice.get_by_test_id("collection-card-Scratch").count() == 0, 10, "deleted collection gone")
            print("[ok] Collections tab: created, renamed, described, reordered, removed from, added to from a movie page, and deleted")
            go(alice, "watch", "home")

            WIDTH_JS = "() => document.querySelector('[data-testid=\"prism-video-element\"]')?.videoWidth || 0"
            alice.get_by_test_id("media-card-Sunny Hills").click(position={"x": 12, "y": 12})
            alice.get_by_test_id("detail-play-btn").click()
            alice.get_by_test_id("video-player-modal").wait_for(timeout=8000)
            versions = alice.get_by_test_id("version-select")
            versions.wait_for(timeout=10_000)
            labels = sorted(versions.locator("option").all_inner_texts())
            assert [l.split(" ·")[0] for l in labels] == ["1080p", "480p"], labels
            wait_until(lambda: alice.evaluate(WIDTH_JS) > 0, 20, "first version decoded")
            first_w = alice.evaluate(WIDTH_JS)
            other = next(f for f in sunny_files if f["id"] != alice.get_by_test_id("playback-delivery-badge").get_attribute("data-file-id"))
            reveal_video_controls(alice)
            versions.select_option(other["id"])
            switched = alice.locator(f'[data-testid="playback-delivery-badge"][data-file-id="{other["id"]}"]')
            switched.wait_for(state="attached", timeout=10_000)
            wait_until(lambda: alice.evaluate(WIDTH_JS) not in (0, first_w), 20, "switched version decoded")
            print(f"[ok] Version switcher: {first_w}px -> {alice.evaluate(WIDTH_JS)}px ({other['version_label']})")
            alice.get_by_test_id("close-player-btn").click()

            # Kids profile: PG ceiling, unrated hidden, 500 kbps cap.
            alice.get_by_test_id("profile-switcher-btn").click()
            alice.get_by_test_id("manage-profiles-btn").click()
            alice.get_by_test_id("add-profile-open").click()
            alice.get_by_test_id("new-profile-name").fill("Kiddo")
            assert alice.get_by_test_id("new-profile-kids").is_checked()
            alice.get_by_test_id("new-profile-rating").select_option("PG")
            alice.get_by_test_id("new-profile-bitrate").select_option("500000")
            alice.get_by_test_id("create-profile-btn").click()
            alice.get_by_test_id("profile-row-Kiddo").wait_for(timeout=10_000)
            alice.get_by_test_id("close-profiles-dialog").click()
            alice.get_by_test_id("profile-switcher-btn").click()
            alice.get_by_test_id("profile-option-Kiddo").click()
            alice.locator('[data-testid="profile-switcher-btn"][data-active-profile="Kiddo"]').wait_for(timeout=10_000)
            alice.get_by_test_id("media-card-Sunny Hills").wait_for(timeout=15_000)
            alice.locator('[data-testid="collection-card-Movie Night"][data-count="1"]').wait_for(timeout=10_000)
            for hidden in ("Night Terror", "Prism Sync Test", "Cipher Party", "Prism Signal"):
                assert alice.get_by_test_id(f"media-card-{hidden}").count() == 0, f"kids profile sees {hidden}"
            alice.get_by_test_id("nav-watch").wait_for(timeout=5000)
            assert alice.get_by_test_id("nav-admin").count() == 0, "kids profile sees Admin"
            alice.keyboard.press("Escape")
            # Settings, but not its Import page (Pending and Upload).
            assert alice.get_by_test_id("nav-settings").count() == 1, "kids profile has no Settings"
            assert alice.get_by_test_id("settings-sub-import").count() == 0, "kids profile sees Import"
            # The same session token is restricted server-side, whatever client calls the API.
            assert api("GET", "/api/v1/search?q=night") == [], "search leaked a restricted title"
            night_id = movies_by_title["Night Terror"]["id"]
            for path in (f"/api/v1/items/{night_id}", f"/api/v1/items/{night_id}/markers"):
                try:
                    api("GET", path)
                    raise AssertionError(f"{path} visible to the kids profile")
                except urllib.error.HTTPError as e:
                    assert e.code == 404, (path, e.code)
            print("[ok] Kids profile: restricted titles, series, admin/pending tabs hidden; search + detail 404 server-side")

            hi = next(f for f in sunny_files if f["version_label"] == "1080p")
            alice.get_by_test_id("media-card-Sunny Hills").click(position={"x": 12, "y": 12})
            alice.get_by_test_id("detail-play-btn").click()
            alice.get_by_test_id("version-select").wait_for(timeout=10_000)
            badge = alice.get_by_test_id("playback-delivery-badge")
            if badge.get_attribute("data-file-id") != hi["id"]:
                alice.get_by_test_id("version-select").select_option(hi["id"])
            capped = alice.locator(f'[data-testid="playback-delivery-badge"][data-file-id="{hi["id"]}"]')
            capped.wait_for(state="attached", timeout=10_000)
            alice.wait_for_function("""() => {
                const video = document.querySelector('[data-testid="prism-video-element"]');
                return video?.readyState >= 2 && video.videoWidth > 0 && video.currentTime > 0.15 &&
                    !video.seeking && !video.paused;
            }""", timeout=15_000)
            reason = capped.get_attribute("data-reason")
            assert "500 kbps bitrate cap" in reason and "Worker HLS" in capped.text_content(), (reason, capped.text_content())
            print(f"[ok] Kids profile bitrate cap: 2 Mbps version decoded and playing ({reason})")
            reveal_video_controls(alice)
            alice.get_by_test_id("close-player-btn").click()

            # Leaving the kids profile needs the account password.
            alice.get_by_test_id("profile-switcher-btn").click()
            alice.get_by_test_id("profile-option-main").click()
            alice.get_by_test_id("profile-password-input").fill("wrong-password")
            alice.get_by_test_id("profile-unlock-submit").click()
            alice.get_by_test_id("profile-switch-error").wait_for(timeout=10_000)
            alice.get_by_test_id("profile-password-input").fill("prism-p3-pass-123")
            alice.get_by_test_id("profile-unlock-submit").click()
            alice.locator('[data-testid="profile-switcher-btn"][data-active-profile="main"]').wait_for(timeout=10_000)
            alice.get_by_test_id("media-card-Night Terror").wait_for(timeout=15_000)
            alice.get_by_test_id("nav-admin").wait_for(timeout=5000)
            alice.keyboard.press("Escape")
            print("[ok] Back to the main profile only with the account password; restricted titles visible again")

            # ---- User management: the users list, a user's page, and your own profile ------------
            def can_login(username, password):
                body = json.dumps({"username": username, "password": password, "device_id": "e2e-check",
                                   "device_name": "E2E check", "platform": "web"}).encode()
                req = urllib.request.Request(f"{base_url}/api/v1/auth/login", data=body,
                                             headers={"Content-Type": "application/json"}, method="POST")
                try:
                    urllib.request.urlopen(req, timeout=15)
                    return True
                except urllib.error.HTTPError:
                    return False

            bob_id = next(u["id"] for u in api("GET", "/api/v1/admin/users") if u["username"] == "bob")
            bob_api = lambda part="": api("GET", f"/api/v1/admin/users/{bob_id}{part}")
            go(alice, "admin", "users")
            bob_row = alice.get_by_test_id("user-row-bob")
            bob_row.wait_for(timeout=10_000)
            presence = bob_row.get_by_test_id("presence-bob")
            assert presence.inner_text().strip(), "no presence on Bob's row"
            bob_row.click()
            alice.get_by_test_id("user-page").wait_for(timeout=10_000)
            access = alice.get_by_test_id("user-library-access-Party Library")
            access.wait_for(timeout=10_000)
            assert access.input_value() == "view", access.input_value()
            access.select_option("download")
            wait_until(lambda: bob_api("/permissions")[0]["can_download"], 10, "download permission saved")
            alice.get_by_test_id("user-bitrate").select_option("4000000")
            wait_until(lambda: bob_api()["max_bitrate_bps"] == 4_000_000, 10, "bitrate cap saved")
            alice.get_by_test_id("user-bitrate").select_option("")
            wait_until(lambda: bob_api()["max_bitrate_bps"] is None, 10, "bitrate cap cleared")
            alice.get_by_test_id("devices").locator('[data-testid^="device-sign-out-"]').first.wait_for(timeout=10_000)
            assert len(bob_api("/sessions")) >= 1
            # Disabling signs Bob out everywhere; enabling lets him back in.
            alice.get_by_test_id("user-enabled-switch").uncheck()
            wait_until(lambda: bob_api()["is_disabled"], 10, "Bob disabled")
            assert bob_api("/sessions") == [] and not can_login("bob", "prism-p3-pass-123")
            alice.get_by_test_id("devices").get_by_text("Not signed in anywhere").wait_for(timeout=10_000)
            alice.get_by_test_id("user-enabled-switch").check()
            wait_until(lambda: not bob_api()["is_disabled"], 10, "Bob enabled")
            assert alice.get_by_test_id("user-delete").count() == 1, "a member can be deleted"
            alice.get_by_test_id("user-password").click()
            alice.get_by_test_id("password-new").fill("bob-reset-pass-1")
            alice.get_by_test_id("password-save").click()
            alice.get_by_test_id("password-dialog").wait_for(state="detached", timeout=10_000)
            assert can_login("bob", "bob-reset-pass-1") and not can_login("bob", "prism-p3-pass-123")
            print("[ok] User page: library access, bitrate cap set and cleared, disable signs out, password reset")

            alice.get_by_test_id("profile-switcher-btn").click()
            alice.get_by_test_id("open-profile-btn").click()
            alice.get_by_test_id("my-profile-page").wait_for(timeout=10_000)
            mine = api("GET", "/api/v1/me/activity")
            shown = alice.get_by_test_id("stat-plays").locator("div").first
            wait_until(lambda: shown.inner_text().replace(",", "") == str(mine["stats"]["plays"]), 10, "my plays shown")
            assert mine["stats"]["plays"] > 0 and mine["history"], mine["stats"]
            first = mine["history"][0]["item"]["title"]
            alice.get_by_test_id(f"activity-{first}").first.wait_for(timeout=10_000)
            alice.get_by_test_id("devices").get_by_text("This device").wait_for(timeout=10_000)
            alice.get_by_test_id("my-profile-password").click()
            alice.get_by_test_id("password-current").fill("not-my-password")
            alice.get_by_test_id("password-new").fill("another-pass-123")
            alice.get_by_test_id("password-save").click()
            alice.get_by_test_id("password-error").wait_for(timeout=10_000)
            alice.get_by_test_id("password-dialog").get_by_role("button", name="Cancel").click()
            print(f"[ok] My profile: {mine['stats']['plays']} plays in 30 days, latest '{first}', this device listed, "
                  "wrong current password refused")

            # ---- Admin dashboard: Carol's stream shows live; numbers match the server ---------------
            open_movie(carol, "Prism Sync Test")
            go(alice, "admin", "dashboard")
            alice.get_by_test_id("dashboard").wait_for(timeout=10_000)
            # Alice and Bob watched it together minutes ago, so their rows may still show (paused).
            live = alice.get_by_test_id("now-playing-Prism Sync Test").filter(has_text="Carol")
            live.wait_for(timeout=30_000)
            assert live.get_attribute("data-delivery") == "direct", live.get_attribute("data-delivery")
            reveal_video_controls(carol)
            carol.get_by_test_id("close-player-btn").click()
            alice.get_by_test_id("dashboard-range-30d").click()
            alice.locator('[data-testid="dashboard-usage"][data-range="30d"]').wait_for(timeout=10_000)
            month = api("GET", "/api/v1/admin/dashboard?range=30d")
            assert month["traffic_bytes"] > 0 and month["total_plays"] > 0, (month["traffic_bytes"], month["total_plays"])
            wait_until(lambda: alice.get_by_test_id("tile-plays-value").inner_text().replace(",", "") == str(month["total_plays"]),
                       10, "plays tile matches the server")
            assert alice.get_by_test_id("chart-traffic").locator("svg path").count() > 0, "no traffic bars"
            top = month["top_movies"][0]["item"]["title"]
            alice.get_by_test_id(f"top-movies-{top}").wait_for(timeout=10_000)
            alice.get_by_test_id("recent-plays").locator('[data-testid^="recent-play-"]').first.wait_for(timeout=10_000)
            alice.get_by_test_id("usage-people-Carol").wait_for(timeout=10_000)
            # The range is remembered.
            alice.reload(wait_until="networkidle")
            go(alice, "admin", "dashboard")
            alice.locator('[data-testid="dashboard-usage"][data-range="30d"]').wait_for(timeout=10_000)
            alice.get_by_test_id("dashboard-range-7d").click()
            print(f"[ok] Dashboard: Carol's direct stream live, {month['total_plays']} plays and "
                  f"{month['traffic_bytes']:,} bytes in 30 days, top movie '{top}', range remembered")

            # ---- G. Opt-in fingerprint identification (AcoustID + keyframe hashes) ---------------
            fp_files, wav = make_fingerprint_fixtures(media_dir, tmp_dir)
            source_snapshot.update({k: v for k, v in snapshot_tree(media_dir).items() if k not in source_snapshot})
            ref = json.loads(subprocess.run([str(fpcalc_bin), str(wav)], check=True, capture_output=True, text=True).stdout)
            assert ref["duration"] == 30, ref
            ACOUSTID["reference"] = decode_chromaprint(ref["fingerprint"])
            api("POST", f"/api/v1/admin/sources/{local_src['id']}/scan")

            def stubborn_ingested():
                pending = {o["filename"]: o for o in api("GET", "/api/v1/pending")}
                movies = {m["title"] for m in api("GET", f"/api/v1/libraries/{lib['id']}/items?kind=movie")}
                tracks = {t["title"] for t in api("GET", f"/api/v1/libraries/{lib['id']}/items?kind=track")}
                vid = pending.get("VID_0042.webm")
                song = pending.get("track01.mp3")
                ready = vid and vid["processing_state"] == "uncategorized" and song and song["processing_state"] == "ready"
                if ready and "Glacier Run" in movies:
                    assert "track01" not in tracks, tracks
                    return pending

            pending = wait_until(stubborn_ingested, 120, "Glacier Run identified, VID_0042 uncategorized, track01 imported")
            generic = pending["track01.mp3"]
            assert generic["item_kind"] == "unclassified_audio" and generic["item_id"], generic
            assert generic["suggestion_count"] == 0 and not generic["guess_artist"], generic
            assert pending["VID_0042.webm"]["suggestion_count"] == 0 and ACOUSTID["hits"] == 0
            off = api("GET", "/api/v1/admin/settings/features")
            assert not off["acoustid_enabled"] and not off["keyframe_hashing_enabled"], off
            print("[ok] Fingerprint helpers are off by default: VID_0042 waits in Pending with no suggestions")

            go(alice, "admin", "settings")
            alice.get_by_test_id("feature-settings-card").wait_for(timeout=10_000)
            assert not alice.get_by_test_id("feature-acoustid-toggle").is_checked()
            assert not alice.get_by_test_id("feature-keyframe-toggle").is_checked()
            alice.get_by_test_id("acoustid-edit-btn").click()
            alice.get_by_test_id("acoustid-api-key").fill(ACOUSTID["key"])
            alice.get_by_test_id("acoustid-base-url").fill(f"http://127.0.0.1:{mock_port}")
            alice.get_by_test_id("save-acoustid-settings").click()
            wait_until(lambda: api("GET", "/api/v1/admin/settings/features")["acoustid_key_configured"], 10, "AcoustID key saved")
            alice.get_by_test_id("feature-keyframe-toggle").check()
            alice.get_by_test_id("feature-acoustid-toggle").check()
            on = wait_until(
                lambda: (lambda s: s if s["acoustid_enabled"] and s["keyframe_hashing_enabled"] else None)(
                    api("GET", "/api/v1/admin/settings/features")),
                10, "helpers enabled",
            )
            assert on["acoustid_api_key"] is None and on["acoustid_base_url"] == f"http://127.0.0.1:{mock_port}", on

            def suggested():
                p = {o["filename"]: o for o in api("GET", "/api/v1/pending")}
                v, t = p.get("VID_0042.webm"), p.get("track01.mp3")
                return p if v and t and v["suggestion_count"] > 0 and t["suggestion_count"] > 0 else None

            pending = wait_until(suggested, 120, "fingerprint suggestions for VID_0042 and track01")
            assert pending["track01.mp3"]["item_id"] == generic["item_id"]
            go(alice, "settings", "import")
            alice.get_by_test_id("pending-refresh-btn").click()
            alice.get_by_test_id("pending-suggestions-VID_0042.webm").wait_for(timeout=10_000)
            alice.get_by_test_id("pending-suggestions-track01.mp3").wait_for(timeout=10_000)

            alice.get_by_test_id("pending-identify-VID_0042.webm").click()
            sug = alice.get_by_test_id("identify-suggestion-tmdb-7201")
            sug.wait_for(timeout=10_000)
            confidence = float(sug.get_attribute("data-confidence"))
            assert confidence >= 0.9 and "keyframes within" in sug.inner_text(), (confidence, sug.inner_text())
            sug.click()
            alice.get_by_test_id("pending-row-VID_0042.webm").wait_for(state="detached", timeout=15_000)
            d = api("GET", f"/api/v1/items/{pending['VID_0042.webm']['item_id']}")
            assert d["summary"]["title"] == "Glacier Run" and d["external_ids"].get("tmdb") == "7201", d["external_ids"]
            assert d["summary"]["identification_state"] == "manual", d["summary"]["identification_state"]
            print(f"[ok] Keyframe hashes: VID_0042.webm (VP9 176x132 re-encode) matched Glacier Run at {confidence:.0%}; "
                  "applied from the Identify modal")

            # The best suggestion is one click away on the Pending row itself.
            rec = alice.get_by_test_id("pending-accept-track01.mp3")
            rec.wait_for(timeout=10_000)
            hint = rec.get_attribute("title") or ""
            assert "Glass Harbor" in rec.inner_text(), rec.inner_text()
            assert "The Tidelines — Low Water" in hint and "AcoustID" in hint, hint
            rec.click()
            alice.get_by_test_id("pending-row-track01.mp3").wait_for(state="detached", timeout=15_000)
            d = api("GET", f"/api/v1/items/{pending['track01.mp3']['item_id']}")
            assert d["summary"]["item_kind"] == "track" and d["summary"]["identification_state"] == "manual", d
            assert d["summary"]["title"] == "Glass Harbor" and d["external_ids"].get("musicbrainz") == RECORDING_ID, d
            assert d["track_meta"]["artist_name"] == "The Tidelines" and d["track_meta"]["album_name"] == "Low Water", d["track_meta"]
            assert ACOUSTID["hits"] >= 1
            print(f"[ok] AcoustID: untagged track01.mp3 fingerprinted (Chromaprint, MP3 96k vs WAV reference) -> "
                  f"'Glass Harbor' by The Tidelines ({ACOUSTID['hits']} lookup(s) against the offline mock), "
                  "accepted with one click from Pending")

            browser.close()

        after = snapshot_tree(media_dir)
        assert after == source_snapshot, f"source media modified: {sorted(set(after.items()) ^ set(source_snapshot.items()))}"
        print(f"[ok] Non-destructive: {len(after)} source files keep identical inode/size/mtime")

        used = sum(f.stat().st_size for f in tmp_dir.rglob("*") if f.is_file())
        assert used < 25 * 1024**3, f"E2E working set exceeded 25 GiB: {used}"
        print(f"[disk] Phase 3 E2E working set: {used / 1024**2:.1f} MiB (cap 25 GiB)")
        print("PHASE 3 WATCH TOGETHER PLAYWRIGHT E2E PASSED ALL CHECKS!")
        ok = True
    finally:
        if worker_proc:
            worker_proc.send_signal(signal.SIGTERM)
            try:
                worker_proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                worker_proc.kill()
        if log_fh:
            log_fh.close()
        if not ok and worker_log.exists():
            tail = worker_log.read_bytes()[-6000:].decode(errors="replace")
            print("[debug] worker log tail:\n" + tail)
        mock_srv.shutdown()
        if minio_id:
            stop_minio(minio_id)
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 3 E2E worker, MinIO, and temp fixtures cleaned up")


if __name__ == "__main__":
    main()
