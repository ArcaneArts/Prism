"""Fixed and reflowable pages in a single EPUB, including direct encrypted storage."""

from zipfile import ZipFile

from playwright.sync_api import expect

from run_phase3_web_e2e import SELECT_TEXT_JS, make_epub
from run_phase5_web_e2e import import_files
from run_phase6_web_e2e import go, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_relay_e2e import encrypted_library
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_web_e2e import capture

TITLE = "Harbor Atlas"


def atlas(path, title):
    path.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(path, "w") as archive:
        archive.writestr("mimetype", "application/epub+zip")
        archive.writestr("META-INF/container.xml", """<container version="1.0"
          xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles>
          <rootfile full-path="Book/book.opf" media-type="application/oebps-package+xml"/>
          </rootfiles></container>""")
        archive.writestr("Book/book.opf", f"""<package xmlns="http://www.idpf.org/2007/opf" version="3.0"
          unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
          <dc:identifier id="uid">urn:prism:{title}</dc:identifier><dc:title>{title}</dc:title>
          <dc:creator>Ada Shore</dc:creator><dc:language>en</dc:language>
          <meta property="rendition:layout">pre-paginated</meta></metadata>
          <manifest><item id="chart" href="pages/chart.xhtml" media-type="application/xhtml+xml"/>
          <item id="text" href="pages/text.xhtml" media-type="application/xhtml+xml"/>
          <item id="light" href="pages/light.xhtml" media-type="application/xhtml+xml"/>
          <item id="style" href="styles/atlas.css" media-type="text/css"/>
          <item id="sea" href="sea.svg" media-type="image/svg+xml"/></manifest>
          <spine><itemref idref="chart"/><itemref idref="text" properties="rendition:layout-reflowable"/>
          <itemref idref="light"/></spine></package>""")
        archive.writestr("Book/sea.svg", """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1200 800">
          <rect width="1200" height="800" fill="#173952"/>
          <path d="M0 280L270 310L410 420L490 610L370 800H0Z" fill="#71b8aa"/>
          <circle cx="480" cy="450" r="18" fill="#ffd39b"/></svg>""")
        archive.writestr("Book/styles/atlas.css", """
          body.chart { background: #fff url(../sea.svg) center/cover; color: white; }
          h1, p, a { position: absolute; margin: 0; font: 52px Georgia, serif; }
          h1 { left: 100px; top: 85px; font-size: 76px; }
          #port { left: 540px; top: 420px; }
          a { right: 50px; bottom: 45px; color: #ffd39b; }
          button { display: none !important; }
          #port { background-image: url(https://example.invalid/pixel); }""")
        archive.writestr("Book/pages/chart.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml">
          <head><title>Map</title><meta name="viewport" content="width=1200, height=800"/>
          <link rel="stylesheet" href="../styles/atlas.css"/></head><body class="chart">
          <script>parent.atlasScript = true</script><svg width="0" height="0" onload="parent.atlasScript=true"/><h1>Approaches</h1><p id="port">Pearl Harbor</p><a href="text.xhtml">Field notes</a></body></html>""")
        archive.writestr("Book/pages/text.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml">
          <head><title>Notes</title><meta name="viewport" content="width=1200,height=800"/></head>
          <body><h1>Notes</h1><p>The channel is clear at low tide.</p></body></html>""")
        archive.writestr("Book/pages/light.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml">
          <head><title>Beacon</title><meta content="height=1200,width=800" name="viewport"/>
          <style>body { background: #ecdcaf; } p { position:absolute; top:900px; left:180px;
            margin:0; color:#183851; font-size:60px; }</style></head>
          <body><p>West lighthouse</p></body></html>""")


def library(media):
    atlas(media / "Books" / f"{TITLE}.epub", TITLE)


def indexed(api, title=TITLE):
    return wait_until(lambda: next((b["id"] for b in api("GET", "/api/v1/read/home")["all_books"]
                                   if b["title"] == title), None), 120, f"indexed {title}")


def open_book(page, title=TITLE):
    go(page, "read", "library")
    page.get_by_test_id(f"book-card-{title}").last.click()
    expect(page.get_by_test_id("epub-chapter-indicator")).to_be_visible()


def fits(page, title, width, height):
    frame = page.locator(f'iframe[title="{title}"]')
    expect(frame).to_be_visible(timeout=30_000)
    page.wait_for_function("""([frame, width, height]) => {
        const viewport = frame.closest('[data-testid="epub-content-viewport"]');
        const css = getComputedStyle(viewport);
        const w = viewport.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight);
        const h = viewport.clientHeight - parseFloat(css.paddingTop) - parseFloat(css.paddingBottom);
        const scale = Math.min(w/width,h/height);
        const r = frame.getBoundingClientRect();
        return Math.abs(r.width-width*scale)<1 && Math.abs(r.height-height*scale)<1 &&
            viewport.scrollWidth <= viewport.clientWidth && viewport.scrollHeight <= viewport.clientHeight + 1;
    }""", arg=[frame.element_handle(), width, height], timeout=30_000)
    return frame


def read(ctx, item):
    browser, page, _ = sign_in(ctx, "atlas", touch=True)
    try:
        outbound = []
        page.route("**/example.invalid/**", lambda route: (outbound.append(True), route.abort()))
        open_book(page)
        page.set_viewport_size({"width": 390, "height": 844})
        viewport = page.get_by_test_id("epub-content-viewport")
        chart = fits(page, "Approaches", 1200, 800)
        port = chart.content_frame.locator("#port")
        expect(port).to_be_visible()
        box = port.bounding_box()
        print("Port on phone", box)
        assert 175 <= box["x"] <= 185 and box["width"] < 130, box
        assert chart.evaluate("""f => f.contentWindow.getComputedStyle(f.contentDocument.body)
            .backgroundImage.includes('data:image/svg+xml;base64,')""")
        assert not page.evaluate("Boolean(window.atlasScript)") and not outbound
        expect(page.get_by_test_id("close-epub-btn")).to_be_visible()
        assert chart.element_handle().content_frame().evaluate(SELECT_TEXT_JS, ["#port", "Pearl Harbor"])
        page.get_by_test_id("epub-highlight-color-green").click(timeout=30_000)
        highlight = viewport.locator('[data-color="green"] > div')
        expect(highlight).to_be_visible()
        for width in (390, 820, 1280, 1920):
            page.set_viewport_size({"width": width, "height": 844})
            fits(page, "Approaches", 1200, 800)
            label, mark = port.bounding_box(), highlight.bounding_box()
            assert abs(label["x"] - mark["x"]) < 2 and abs(label["width"] - mark["width"]) < 2, (label, mark)
            assert label["y"] - 3 <= mark["y"] <= label["y"] + label["height"] / 2, (label, mark)
        capture(page, page.get_by_test_id("epub-reader-modal"), "atlas")
        page.set_viewport_size({"width": 820, "height": 844})
        page.get_by_test_id("epub-annotations-btn").click()
        fits(page, "Approaches", 1200, 800)
        page.get_by_test_id("annotations-close").click()
        chart.content_frame.get_by_role("link", name="Field notes").press("Enter", timeout=30_000)
        expect(viewport).to_contain_text("The channel is clear")
        expect(chart).to_have_count(0)
        page.set_viewport_size({"width": 390, "height": 844})
        page.get_by_test_id("epub-search-btn").tap()
        page.get_by_test_id("epub-search-input").fill("lighthouse")
        page.get_by_test_id("epub-search").get_by_text("Beacon", exact=True).tap(timeout=30_000)
        light = fits(page, "Beacon", 800, 1200)
        label = light.content_frame.get_by_text("West lighthouse")
        expect(label).to_be_visible()
        r = light.bounding_box()
        assert abs(label.bounding_box()["y"] - r["y"] - r["height"] * .75) < 2
        page.get_by_test_id("epub-toc-btn").tap()
        page.get_by_test_id("epub-toc-item-0").tap()
        fits(page, "Approaches", 1200, 800)
        expect(highlight).to_be_visible()
        print("[ok] Positioned pages, contained styles, keyboard links, search, TOC and scaled CFI highlights")

        page.set_viewport_size({"width": 1080, "height": 620})
        page.get_by_test_id("epub-typography-btn").click()
        page.get_by_test_id("epub-appearance").get_by_text("Scroll", exact=True).click()
        page.get_by_test_id("epub-typography-btn").click()
        expect(viewport).to_contain_text("The channel is clear")
        viewport.evaluate("el => el.scrollTop = el.scrollHeight")
        expect(page.get_by_test_id("epub-chapter-indicator")).to_contain_text("3 of 3")
        page.get_by_test_id("epub-prev-btn").click()
        expect(page.get_by_test_id("epub-chapter-indicator")).to_contain_text("2 of 3")
        expect(viewport.get_by_text("The channel is clear", exact=False)).to_be_in_viewport()
        assert not outbound
        print("[ok] Scrolling and Previous followed the mixed spine")
    finally:
        browser.close()


def upload(ctx, raw):
    api = ctx["api"]
    encrypted_library(api)
    title = "Tidal Charts"
    path = ctx["worker_log"].parent / f"{title}.epub"
    atlas(path, title)
    browser, page, _ = sign_in(ctx, "atlas-import")
    try:
        import_files(page, [path])
        item = indexed(api, title)
        assert api("GET", f"/api/v1/items/{item}")["files"][0]["is_encrypted_s3"]
        for name in (TITLE, title):
            open_book(page, name)
            fits(page, "Approaches", 1200, 800)
            page.get_by_test_id("epub-next-btn").click()
            page.get_by_test_id("epub-next-btn").click()
            fits(page, "Beacon", 800, 1200)
            page.get_by_test_id("epub-toc-btn").click()
            page.get_by_test_id("epub-toc-btn").click()
            with page.expect_request("**/me/reading-sessions", timeout=30_000) as reading:
                page.get_by_test_id("close-epub-btn").click()
            report = reading.value.post_data_json
            assert report["pages_read"] == 3 and report["completed"], report
        print("[ok] Three pages counted once despite opening and closing Contents on the last page")
        for book in (raw, item):
            def finished():
                saved = api("GET", f"/api/v1/items/{book}")["summary"]["progress"]
                return saved and saved["ebook_locator"]["page_number"] == 3
            wait_until(finished, 6, "third page saved")
        return title
    finally:
        browser.close()


def resume(ctx, title):
    browser, page, _ = sign_in(ctx, "atlas-second")
    try:
        requests = []
        page.on("request", lambda req: requests.append(req.url) if req.method == "GET" else None)
        for name, delivery in ((TITLE, "Direct S3"), (title, "Direct Encrypted S3")):
            requests.clear()
            open_book(page, name)
            expect(page.get_by_test_id("epub-delivery-badge")).to_have_text(delivery)
            frame = fits(page, "Beacon", 800, 1200)
            expect(frame.content_frame.get_by_text("West lighthouse")).to_be_visible()
            assert any(ctx["s3_host"] in url for url in requests)
            assert not any("/api/v1/stream/" in url for url in requests)
            page.get_by_test_id("close-epub-btn").click()
        print("[ok] Raw and encrypted MinIO opened at the saved page after restart in a second browser")
    finally:
        browser.close()


def long_book(media):
    text = " ".join(f'<span id="p{i}">Channel {i} winds past the outer islands at sunrise.</span>' for i in range(200))
    make_epub(media / "Books" / f"{TITLE}.epub", TITLE, None,
              [("Map", "Introduction"), ("Notes", text), ("Beacon", "End")])


def long_read(ctx, item):
    first, page, _ = sign_in(ctx, "position")
    second, other, _ = sign_in(ctx, "position-second")

    def progress():
        return ctx["api"]("GET", f"/api/v1/items/{item}")["summary"]["progress"]

    def scroll(paragraph):
        page.locator(f"#p{paragraph}").evaluate("""el => {
            const pane = el.closest('[data-testid="epub-content-viewport"]');
            pane.scrollTop += el.getClientRects()[0].top - 105;
        }""")

    def near_passage():
        other.wait_for_function("""() => {
            const y = document.querySelector('#p95')?.getClientRects()[0]?.top;
            return y >= 60 && y <= 190;
        }""", timeout=30_000)

    try:
        go(other, "read", "library")
        card = other.get_by_test_id(f"book-card-{TITLE}").last
        expect(card).to_be_visible()
        open_book(page)
        with page.expect_response(lambda r: r.url.endswith(f"/progress/{item}") and
                                  r.request.post_data_json["ebook_locator"]["page_number"] == 2):
            page.get_by_test_id("epub-next-btn").click()
        with page.expect_response(f"**/api/v1/progress/{item}", timeout=30_000) as saved:
            scroll(95)
        loc = saved.value.request.post_data_json["ebook_locator"]
        assert loc["cfi"].startswith("epubcfi(/6/4!/4/4/") and 0.45 < loc["scroll_pct"] < 0.55, loc
        before = page.locator("#p95").evaluate("el => el.getClientRects()[0].top")
        assert abs(before - 105) <= 1
        stamp = progress()["client_updated_at"]
        other.set_viewport_size({"width": 390, "height": 844})
        card.click()
        near_passage()
        after = other.locator("#p95").evaluate("el => el.getClientRects()[0].top")
        other.get_by_test_id("epub-typography-btn").click()
        other.get_by_role("button", name="Larger text").click()
        other.get_by_test_id("epub-appearance").get_by_text("Scroll", exact=True).click()
        other.get_by_test_id("epub-typography-btn").click()
        near_passage()
        other.set_viewport_size({"width": 1280, "height": 844})
        near_passage()
        other.get_by_test_id("epub-annotations-btn").click()
        near_passage()
        other.get_by_test_id("annotations-close").click()
        other.wait_for_timeout(450)
        near_passage()
        assert progress()["client_updated_at"] == stamp, "Opening or resizing overwrote progress"
        print(f"[ok] Passage at {before:.1f}px reopened at {after:.1f}px on phone and followed typography and layout")

        first.set_offline(True)
        scroll(60)
        page.wait_for_function("""() => JSON.parse(localStorage.getItem("prism_progress_queue_v1") || "[]")
            .some(q => q.req.ebook_locator?.page_number === 2 && q.req.ebook_locator.scroll_pct < 0.45)""",
            timeout=30_000)
        with other.expect_response(lambda r: r.url.endswith(f"/progress/{item}") and
                                   r.request.post_data_json["ebook_locator"]["page_number"] == 3):
            other.get_by_test_id("epub-next-btn").click()
        with page.expect_response(f"**/api/v1/progress/{item}", timeout=30_000) as replay:
            first.set_offline(False)
        kept = replay.value.json()
        assert kept["stale"] and kept["ebook_locator"]["page_number"] == 3
        page.get_by_test_id("close-epub-btn").click()
        page.get_by_test_id(f"book-card-{TITLE}").last.click()
        expect(page.get_by_test_id("epub-chapter-indicator")).to_contain_text("3 of 3")
        print("[ok] Late offline EPUB scroll kept the newer page turn and reopened there")
    finally:
        first.close()
        second.close()


if __name__ == "__main__":
    run_media_test(long_book, indexed, long_read)
    run_media_test(long_book, indexed, long_read, webkit=True)
    run_media_test(library, indexed, read)
    run_media_test(library, indexed, read, webkit=True)
    run_remote(upload, fixture=library, prepare_items=indexed, after_restart=resume)
