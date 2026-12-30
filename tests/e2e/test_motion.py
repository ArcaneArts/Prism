#!/usr/bin/env python3
"""Run the shared entrance CSS in a real browser without starting Prism or building the app."""

from pathlib import Path

from playwright.sync_api import sync_playwright

CSS = Path(__file__).resolve().parents[2] / "packages/ui/src/styles.css"


def check(browser, width):
    page = browser.new_page(viewport={"width": width, "height": 844}, reduced_motion="no-preference")
    page.set_content("<nav><button>Watch</button></nav><main></main>")
    page.add_style_tag(path=CSS)
    page.evaluate("""() => {
        window.mount = (count, layout = '') => {
            const group = document.createElement('section');
            group.className = 'prism-stagger ' + layout;
            group.innerHTML = '<div><button>Title</button></div>'.repeat(count);
            document.querySelector('main').replaceChildren(group);
            return group;
        };
    }""")
    # Inspect the first frame synchronously. Seeking makes the midpoint independent of load.
    short = page.evaluate("""() => {
        const group = mount(4);
        const rows = [...group.children];
        rows[2].style.transform = 'scale(0.95)';
        rows[3].innerHTML = '<div class="prism-stagger"><button>Nested</button></div>';
        const animations = group.getAnimations({subtree: true});
        const initial = rows.map(row => getComputedStyle(row).opacity);
        for (const animation of animations) {
            animation.pause();
            animation.currentTime = 70;
        }
        const midway = rows.map(row => Number(getComputedStyle(row).opacity));
        rows[1].setAttribute('aria-selected', 'true');
        rows[2].querySelector('button').textContent = 'Updated title';
        return {
            delays: rows.map(row => row.getAnimations()[0].effect.getTiming().delay),
            initial, midway, transform: getComputedStyle(rows[2]).transform,
            stable: animations.every((a, i) => a === rows[i]?.getAnimations()[0]),
            nav: document.querySelector('nav').getAnimations({subtree: true}).length,
        };
    }""")
    assert short["initial"] == ["0"] * 4 and short["nav"] == 0, short
    assert short["delays"] == [0, 28, 56, 84] and short["stable"], short
    a, b, c, d = short["midway"]
    assert 1 > a > b > c > d == 0 and "0.95" in short["transform"], short

    for layout, first in [("snap-x", 8), ("grid", 18), ("flex-col", 24)]:
        long = page.evaluate("""([layout, first]) => {
            const group = mount(first, layout);
            const last = group.lastElementChild;
            const timing = last.getAnimations()[0].effect.getComputedTiming();
            last.querySelector('button').focus();
            const focused = getComputedStyle(last).opacity;
            document.activeElement.blur();
            for (const a of group.getAnimations({subtree: true})) a.finish();
            group.firstChild.querySelector('button').textContent = 'Refetched';
            group.insertAdjacentHTML('beforeend', '<div>More</div>'.repeat(1000));
            const active = group.getAnimations({subtree: true}).length;
            group.hidden = true;
            void group.offsetWidth;
            group.hidden = false;
            return {focused, active, delay: timing.delay, end: timing.endTime,
                    reentry: group.getAnimations({subtree: true}).length};
        }""", [layout, first])
        assert long["delay"] == 168 and round(long["end"]) == 418, long
        assert long["focused"] == "1" and long["active"] == 0, long
        assert long["reentry"] == first, long

    page.emulate_media(reduced_motion="reduce")
    assert page.evaluate("""() => {
        const group = mount(30);
        group.parentElement.className = 'prism-page-in-tab';
        return !document.getAnimations().length && [...group.children].every(row =>
            getComputedStyle(row).opacity === '1' && getComputedStyle(row).animationDelay === '0s');
    }""")
    page.close()
    print(f"{browser.browser_type.name} {width}px passed: short, progressive, focus, updates, re-entry, reduced motion")


if __name__ == "__main__":
    with sync_playwright() as playwright:
        with playwright.chromium.launch() as browser:
            for width in (390, 1440):
                check(browser, width)
