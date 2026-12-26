"""Import a folder into encrypted storage, then listen on both sides of a restart."""

from urllib.parse import urlsplit

from playwright.sync_api import expect

from run_phase6_web_e2e import go, sign_in, wait_until
from run_phase7_audio_notes_e2e import after_restart, offline_audio, prepare, spoken_library
from run_phase7_import_e2e import local_library
from run_phase7_relay_e2e import encrypted_library, fixture, prepare as movie, run_media_test, run_remote
from run_phase7_web_e2e import capture


def import_folder(ctx, library):
    api = ctx["api"]
    root = ctx["worker_log"].parent
    folder = root / "Road trip"
    spoken_library(folder)
    # Same leaf name as the book's first chapter, with different tags and audio.
    song, = folder.rglob("01 Night Tide.mp3")
    song.rename(song.with_name("01 - Chapter 1.mp3"))
    files = {p.relative_to(root).as_posix(): p.read_bytes() for p in folder.rglob("*.mp3")}
    (folder / ".DS_Store").write_bytes(b"ignore")
    (folder / "._song.mp3").write_bytes(b"ignore")
    (folder / ".private").mkdir()
    (folder / ".private" / "song.mp3").write_bytes(b"ignore")
    browser, page, _ = sign_in(ctx, "folder", touch=True)
    probes, uploads, puts = [], [], []

    def observe(req):
        url = urlsplit(req.url)
        if req.method == "POST" and url.path == "/api/v1/identify/probe":
            probes.append(req.post_data_json["relative_path"])
        if req.method == "POST" and url.path == "/api/v1/uploads":
            uploads.append(req.post_data_json["relative_path"])
        if req.method == "PUT" and url.netloc == ctx["s3_host"]:
            puts.append(url.path)

    try:
        page.on("request", observe)
        go(page, "settings", "import")
        expect(page.get_by_test_id("import-library-select")).to_have_value(library)
        section = page.get_by_test_id("import-all-tab")
        pick = section.get_by_role("button", name="Add folder", exact=True)
        expect(pick).to_be_enabled()
        with page.expect_file_chooser() as chooser:
            pick.press("Enter")
        assert chooser.value.element.evaluate("input => input.webkitdirectory")
        chooser.value.set_files(folder)
        expect(section.locator('[data-testid^="import-row-"]')).to_have_count(len(files))
        expect(section.get_by_text("Identifying…")).to_have_count(0, timeout=60_000)
        assert sorted(probes) == sorted(files) and not uploads and not puts, probes
        capture(page, section.locator(":scope > div").first, "folder-actions")
        capture(page, section, "folder-review")
        for width in (320, 390, 640, 768, 820, 1280, 1920):
            page.set_viewport_size({"width": width, "height": 844})
            edges = section.evaluate("""el => [...el.querySelectorAll('button, label, select')].map(control => {
                const bounds = control.getBoundingClientRect();
                return [bounds.left, bounds.right];
            })""")
            assert all(0 <= left < right <= width for left, right in edges), (width, edges)
        page.set_viewport_size({"width": 390, "height": 844})
        for path in files:
            row = section.locator('[data-testid^="import-row-"]').filter(has_text=path)
            expect(row).to_have_count(1)
            if row.get_by_text("Unidentified", exact=True).count():
                row.get_by_label("Upload anyway").check()
        expect(section.get_by_test_id("start-import-upload-btn")).to_have_accessible_name("Upload 5 files")
        section.get_by_test_id("start-import-upload-btn").tap()
        expect(section.locator('[data-testid^="import-done-"]')).to_have_count(len(files), timeout=120_000)
        assert sorted(uploads) == sorted(files)
        assert len(puts) == len(set(puts)) == len(files)
        print("[ok] Folder reviewed before transfer, all five paths preserved in direct encrypted uploads")
    finally:
        browser.close()

    def indexed():
        result = {}
        for item in api("GET", f"/api/v1/libraries/{library}/items"):
            detail = api("GET", f"/api/v1/items/{item['id']}")
            for file in detail["files"]:
                path = file["relative_path"]
                assert path not in result and file["is_encrypted_s3"], path
                result[path] = (file["id"], item["id"], item["item_kind"])
        return result if result.keys() == files.keys() else None

    items = wait_until(indexed, 120, "all encrypted paths")
    for name, original in files.items():
        status, _, data = api("GET", f"/api/v1/stream/{items[name][0]}", raw=True)
        assert status == 200 and data == original == (root / name).read_bytes(), name
    prepared = prepare(api)
    episode = api("GET", f"/api/v1/items/{prepared[2]}")
    meta = episode["podcast_meta"]
    assert meta["show_name"] == "Night Signals" and meta["episode_number"] == 12, meta
    before = indexed()
    scan = api("POST", f"/api/v1/admin/libraries/{library}/scan")
    assert (scan["total_objects"], scan["newly_discovered"]) == (len(files), 0), scan
    assert indexed() == before
    print("[ok] Byte-identical audio, separate duplicate names, correct show, episode and two-part book after rescan")
    return offline_audio(ctx, prepared)


def drop_files(page, section, paths):
    # Chromium dispatches actual file and directory entries for these local test paths.
    section.scroll_into_view_if_needed()
    box = section.bounding_box()
    session = page.context.new_cdp_session(page)
    try:
        data = {"items": [], "files": [str(p) for p in paths], "dragOperationsMask": 1}
        for action in ("dragEnter", "dragOver", "drop"):
            session.send("Input.dispatchDragEvent", {
                "type": action, "data": data, "x": box["x"] + 20, "y": box["y"] + 32,
            })
    finally:
        session.detach()


def drag_and_drop(ctx, _movie):
    root = ctx["worker_log"].parent
    library = local_library(ctx["api"], root / "Inbox")
    folder = root / "Subtitles"
    folder.mkdir()
    direct = root / "Intro.srt"
    direct.write_text("1\n00:00:00,000 --> 00:00:01,000\nOutside\n")
    # Directory readers can return a maximum of 100 entries in one batch.
    for i in range(102):
        (folder / f"Episode {i:03}.srt").write_text(f"1\n00:00:00,000 --> 00:00:01,000\nChapter {i}\n")
    nested = folder / "Season 2" / direct.name
    nested.parent.mkdir()
    nested.write_text(direct.read_text().replace("Outside", "Inside"))
    (folder / "._ignore.srt").write_text("ignore")
    browser, page, _ = sign_in(ctx, "drop")
    probes = []
    page.on("request", lambda req: probes.append(req.post_data_json["relative_path"])
            if req.url.endswith("/identify/probe") and req.method == "POST" else None)
    try:
        go(page, "settings", "import")
        expect(page.get_by_test_id("import-library-select")).to_have_value(library)
        section = page.get_by_test_id("import-all-tab")
        # A missed drop must leave Prism open. A hidden-only directory must not start probes.
        drop_files(page, page.get_by_test_id("desktop-sidebar"), [direct])
        hidden = root / "Hidden"
        hidden.mkdir()
        (hidden / ".ignore").write_text("ignore")
        drop_files(page, section, [hidden])
        expect(section.get_by_role("alert")).to_contain_text("No visible files")
        assert not probes
        drop_files(page, section, [folder, direct])
        expect(section.get_by_role("alert")).to_have_count(0)
        rows = section.locator('[data-testid^="import-row-"]')
        expect(rows).to_have_count(104, timeout=60_000)
        expect(section.get_by_text("Identifying…")).to_have_count(0, timeout=120_000)
        expected = [p.relative_to(root).as_posix() for p in [direct, *folder.rglob("*.srt")] if not p.name.startswith(".")]
        assert sorted(probes) == sorted(expected)
        assert not list((root / "Inbox").rglob("*.srt"))
        for path in (direct, nested):
            row = rows.filter(has_text=path.relative_to(root).as_posix())
            if path == direct:
                row = row.filter(has_not_text="Subtitles/")
            row.get_by_label("Upload anyway").check()
        send = section.get_by_test_id("start-import-upload-btn")
        expect(send).to_have_accessible_name("Upload 2 files")
        send.click()
        expect(section.get_by_test_id("import-done-Intro.srt")).to_have_count(2, timeout=60_000)
        uploaded = {f.relative_to(root / "Inbox"): f.read_bytes() for f in (root / "Inbox").rglob("*.srt")}
        assert uploaded == {f.relative_to(root): f.read_bytes() for f in [direct, nested]}
        print("[ok] Dropped a file and a folder with 103 visible files. Only the two approved paths reached disk")
    finally:
        browser.close()


if __name__ == "__main__":
    run_media_test(fixture, movie, drag_and_drop)
    run_remote(import_folder, prepare_items=encrypted_library, link_ttl=None, after_restart=after_restart)
