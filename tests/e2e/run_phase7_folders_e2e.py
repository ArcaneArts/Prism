"""Import a folder into encrypted storage, then listen on both sides of a restart."""

from urllib.parse import urlsplit

from playwright.sync_api import expect

from run_phase6_web_e2e import go, sign_in, wait_until
from run_phase7_audio_notes_e2e import after_restart, offline_audio, prepare, spoken_library
from run_phase7_relay_e2e import encrypted_library, run_remote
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
        expect(section.get_by_text("Identifying…")).to_have_count(0, timeout=10000)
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
        expect(section.locator('[data-testid^="import-done-"]')).to_have_count(len(files), timeout=30000)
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

    items = wait_until(indexed, 20, "all encrypted paths")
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


if __name__ == "__main__":
    run_remote(import_folder, prepare_items=encrypted_library, link_ttl=None, after_restart=after_restart)
