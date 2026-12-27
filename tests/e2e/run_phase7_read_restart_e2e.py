"""Resume scanned and Import All PDFs and CBZs in a fresh client after a worker restart."""

from dataclasses import dataclass
from zipfile import ZipFile

from playwright.sync_api import expect

from run_phase3_web_e2e import make_pdf
from run_phase4_web_e2e import load_fixture_module
from run_phase5_web_e2e import import_files
from run_phase6_web_e2e import sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_import_e2e import local_library, open_book
from run_phase7_reader_session_e2e import indexed


@dataclass(frozen=True)
class Pair:
    pdf: str
    series: str
    width: int

    @property
    def comic(self):
        return f"{self.series} #1: First Light"

    def write(self, folder):
        pdf = folder / f"{self.pdf}.pdf"
        make_pdf(pdf, self.pdf, 4)
        cbz = folder / f"{self.series} 001.cbz"
        comics = load_fixture_module("generate_comic_fixtures")
        with ZipFile(cbz, "w") as archive:
            archive.writestr("ComicInfo.xml", comics.comic_info(self.series, "1", "First Light", "Ada Vance", 2023, False, 4))
            # A different intrinsic width identifies both the issue and the decoded page.
            for i in range(4):
                archive.writestr(f"page{i + 1}.png", comics.png(self.width + i, 180, comics.COLORS[i], i))
        return [pdf, cbz]


SCANNED = Pair("Tide Tables", "Harbor Patrol", 120)
UPLOADED = Pair("Wind Charts", "Island Scouts", 140)
BOOKS = [
    (SCANNED, "pdf", SCANNED.pdf, 2),
    (SCANNED, "comic", SCANNED.comic, 2),
    (UPLOADED, "pdf", UPLOADED.pdf, 3),
    (UPLOADED, "comic", UPLOADED.comic, 3),
]


def displayed(page, pair, reader, number):
    expect(page.get_by_test_id(f"{reader}-page-indicator")).to_have_text(f"Page {number} of 4", timeout=30_000)
    if reader == "pdf":
        expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{pair.pdf} - Page {number}", timeout=30_000)
        expect(page.get_by_test_id("pdf-canvas-left")).to_be_in_viewport()
    else:
        image = page.get_by_test_id("comic-page")
        expect(image).to_have_attribute("data-page", str(number - 1), timeout=30_000)
        expect(image).to_be_in_viewport()
        width = image.evaluate("async img => { await img.decode(); return img.naturalWidth; }")
        assert width == pair.width + number - 1, (pair.comic, number, width)


def saved(api, item, number):
    progress = api("GET", f"/api/v1/items/{item}")["summary"]["progress"]
    assert progress and not progress["completed"], progress
    locator = progress["ebook_locator"]
    assert (locator["page_number"], locator["total_pages"]) == (number, 4), locator
    return True


def read(ctx, scanned):
    api, root = ctx["api"], ctx["worker_log"].parent
    local_library(api, root / "Inbox")
    browser, page, _ = sign_in(ctx, "read-import")
    try:
        import_files(page, UPLOADED.write(root / "originals"))
        items = indexed(api, UPLOADED.pdf, UPLOADED.comic)
        assert scanned.items() <= items.items() and len(set(items.values())) == 4, items
        for pair, reader, title, target in BOOKS:
            open_book(page, title)
            displayed(page, pair, reader, 1)
            for number in range(2, target + 1):
                page.get_by_test_id(f"{reader}-next-btn").click()
                displayed(page, pair, reader, number)
            wait_until(lambda: saved(api, items[title], target), 20, f"{title} saved on page {target}")
            page.get_by_test_id(f"close-{reader}-btn").click()
            print(f"[ok] Saved {title} on page {target}")
        return items
    finally:
        browser.close()


def resume(ctx, items):
    browser, page, _ = sign_in(ctx, "read-resume")
    try:
        for pair, reader, title, target in BOOKS:
            # Opening a comic can itself write progress. Check persistence first.
            saved(ctx["api"], items[title], target)
            open_book(page, title)
            displayed(page, pair, reader, target)
            page.get_by_test_id(f"close-{reader}-btn").click()
            print(f"[ok] Resumed {title} on page {target} after restart")
    finally:
        browser.close()


if __name__ == "__main__":
    run_media_test(lambda media: SCANNED.write(media / "Books"),
                   lambda api: indexed(api, SCANNED.pdf, SCANNED.comic), read, after_restart=resume)
