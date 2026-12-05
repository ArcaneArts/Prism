import { flushSync } from "react-dom";

/**
 * Page and tab changes: the outgoing content blurs and fades away while the incoming content
 * blurs and fades in (exponential ease-out), nudged from the side it comes from.
 *
 * The outgoing page is a static copy of the content element's DOM laid over it (`position: fixed`
 * at the same place, under the header, sidebar and bars) for the length of its exit. The copy
 * lives in a closed shadow root, so it never shows up to tests or assistive tech, and it is inert.
 */
export type PageMotion = "forward" | "back" | "tab";

/** The copy is removed once its exit (380ms) has played. */
const GHOST_MS = 420;

const ENTER = ["prism-page-in-forward", "prism-page-in-back", "prism-page-in-tab"];

let content: HTMLElement | null = null;

/** The element whose content changes on navigation (App's `<main>`). */
export function setPageContent(el: HTMLElement | null) {
  content = el;
}

const reducedMotion = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;

let sheet: { count: number; css: CSSStyleSheet } | null = null;
/** The document's styles as one constructed sheet the shadow copy can adopt (rebuilt when sheets change). */
function documentSheet(): CSSStyleSheet | null {
  if (typeof CSSStyleSheet === "undefined" || !("replaceSync" in CSSStyleSheet.prototype)) return null;
  const sheets = Array.from(document.styleSheets);
  if (sheet && sheet.count === sheets.length) return sheet.css;
  const text = sheets
    .map((s) => {
      try {
        return Array.from(s.cssRules, (r) => r.cssText).join("\n");
      } catch {
        return ""; // cross-origin sheet: unreadable, and not ours
      }
    })
    .join("\n");
  const css = new CSSStyleSheet();
  css.replaceSync(text);
  sheet = { count: sheets.length, css };
  return css;
}

/** The current content as a fixed, inert copy over itself, animating out. */
function ghostOf(el: HTMLElement, motion: PageMotion): HTMLElement | null {
  const css = documentSheet();
  if (!css) return null;
  const rect = el.getBoundingClientRect();
  const host = document.createElement("div");
  host.setAttribute("aria-hidden", "true");
  host.inert = true;
  Object.assign(host.style, {
    position: "fixed",
    top: `${rect.top}px`,
    left: `${rect.left}px`,
    width: `${rect.width}px`,
    zIndex: "10",
    pointerEvents: "none",
  });
  const root = host.attachShadow({ mode: "closed" });
  root.adoptedStyleSheets = [css];
  const copy = el.cloneNode(true) as HTMLElement;
  copy.classList.remove(...ENTER);
  copy.classList.add(`prism-page-out-${motion}`);
  // Shrink about the middle of the screen, not of the (possibly very tall) page.
  copy.style.transformOrigin = `50% ${window.innerHeight / 2 - rect.top}px`;
  root.appendChild(copy);
  return host;
}

/** Runs a navigation `update` with the page motion (instant with reduced motion). */
export function pageTransition(motion: PageMotion, update: () => void) {
  const el = content;
  if (!el || reducedMotion()) {
    update();
    return;
  }
  let ghost: HTMLElement | null = null;
  try {
    ghost = ghostOf(el, motion);
  } catch {
    ghost = null; // no copy: the new page still animates in
  }
  if (ghost) document.body.appendChild(ghost);
  flushSync(update);
  // Restart the entrance on the (same) content element.
  el.classList.remove(...ENTER);
  void el.offsetWidth;
  el.classList.add(`prism-page-in-${motion}`);
  if (ghost) {
    const g = ghost;
    window.setTimeout(() => g.remove(), GHOST_MS);
  }
}
