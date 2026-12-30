import { flushSync } from "react-dom";

/**
 * Page and tab changes: the outgoing content blurs and fades away while the incoming content
 * blurs and fades in (exponential ease-out), nudged from the side it comes from.
 *
 * The outgoing page is a static copy of the content element's DOM laid over it (`position: fixed`
 * at the same place, under the header, sidebar and bars) for the length of its exit. The copy
 * lives in a closed shadow root, so it never shows up to tests or assistive tech, and it is inert.
 * Only what is on screen is copied: anything off screen becomes an empty box of the same size, so
 * a long page costs no more to copy than a short one.
 */
export type PageMotion = "forward" | "back" | "tab";

const ENTER = ["prism-page-in-forward", "prism-page-in-back", "prism-page-in-tab"];

let content: HTMLElement | null = null;
let ghost: HTMLElement | null = null;
let cleanup: number | undefined;

/** A second navigation or focus inside the page must never wait behind the outgoing copy. */
function finishTransition() {
  if (cleanup === undefined) return;
  window.clearTimeout(cleanup);
  cleanup = undefined;
  ghost?.remove();
  ghost = null;
  content?.classList.remove(...ENTER);
}

/** Fast tabbing can leave a row before its CSS delay expires. Keep the revealed row visible. */
function finishRowEntrance(event: FocusEvent) {
  if (!(event.target instanceof Element)) return;
  const row = event.target.closest(".prism-stagger:not(.prism-stagger *) > *");
  for (const animation of row?.getAnimations() ?? []) {
    if (animation instanceof CSSAnimation && animation.animationName === "prism-item-in") animation.finish();
  }
}

/** The element whose content changes on navigation (App's `<main>`). */
export function setPageContent(el: HTMLElement | null) {
  content?.removeEventListener("focusin", finishTransition);
  content?.removeEventListener("focusout", finishRowEntrance);
  finishTransition();
  content = el;
  el?.addEventListener("focusin", finishTransition);
  el?.addEventListener("focusout", finishRowEntrance);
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

let still: CSSStyleSheet | null = null;
/** Inside the copy nothing replays its entrance (staggered cards would fade in again) or transitions. */
function stillSheet(): CSSStyleSheet {
  if (!still) {
    still = new CSSStyleSheet();
    still.replaceSync(".prism-ghost * { animation: none !important; transition: none !important; }");
  }
  return still;
}

/** Copies reach this far past the screen's edges, so nothing visible is cut at a boundary. */
const MARGIN = 160;

/**
 * Copies `el` and its children that show on screen. A child wholly off screen is an empty
 * stand-in with its classes and exact size; a hidden one (`display: none`) is copied without children.
 * Scrolled elements (rails) are noted so the copy can be scrolled to match.
 */
function copyVisible(el: Element, scrolled: [Element, number, number][]): Element {
  const copy = el.cloneNode(false) as Element;
  if (el.scrollLeft || el.scrollTop) scrolled.push([copy, el.scrollLeft, el.scrollTop]);
  const stagger = el.classList.contains("prism-stagger");
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  for (const child of el.childNodes) {
    if (!(child instanceof HTMLElement)) {
      copy.appendChild(child.cloneNode(true));
      continue;
    }
    const r = child.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) {
      // No box: hidden (copied bare, like the kept tabs), else `display: contents` or an empty
      // box whose children overflow it, which still show.
      copy.appendChild(getComputedStyle(child).display === "none" ? child.cloneNode(false) : copyVisible(child, scrolled));
      continue;
    }
    if (r.bottom < -MARGIN || r.top > vh + MARGIN || r.right < -MARGIN || r.left > vw + MARGIN) {
      const stub = child.cloneNode(false) as HTMLElement;
      const w = `${r.width}px`;
      const h = `${r.height}px`;
      Object.assign(stub.style, { width: w, minWidth: w, maxWidth: w, height: h, minHeight: h, maxHeight: h, animation: "none" });
      copy.appendChild(stub);
      continue;
    }
    const visible = copyVisible(child, scrolled) as HTMLElement;
    if (stagger) {
      // stillSheet stops animations. Freeze visible rows mid-wave so queued ones don't flash.
      const { opacity, translate } = getComputedStyle(child);
      Object.assign(visible.style, { opacity, translate });
    }
    copy.appendChild(visible);
  }
  return copy;
}

/** The current content as a fixed, inert copy over itself, animating out. */
function ghostOf(el: HTMLElement, motion: PageMotion): { host: HTMLElement; scrolled: [Element, number, number][] } | null {
  // Measure after removing the old entrance. This also restarts same-direction navigation
  // without forcing layout of the newly mounted page after the update.
  const rect = el.getBoundingClientRect();
  const css = documentSheet();
  if (!css) return null;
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
  root.adoptedStyleSheets = [css, stillSheet()];
  const scrolled: [Element, number, number][] = [];
  const copy = copyVisible(el, scrolled) as HTMLElement;
  copy.classList.add("prism-ghost", `prism-page-out-${motion}`);
  // Shrink about the middle of the screen, not of the (possibly very tall) page.
  copy.style.transformOrigin = `50% ${window.innerHeight / 2 - rect.top}px`;
  root.appendChild(copy);
  return { host, scrolled };
}

/** Runs a navigation `update` with the page motion (instant with reduced motion). */
export function pageTransition(motion: PageMotion, update: () => void, skipAnimation = false) {
  finishTransition();
  const el = content;
  if (skipAnimation) {
    // Final Back to a retained, scrolled Watch grid must expose the restored grid immediately.
    // The update stays synchronous so restoreScroll can run after the state commit.
    flushSync(update);
    return;
  }
  if (!el || reducedMotion()) {
    update();
    return;
  }
  try {
    const made = ghostOf(el, motion);
    if (made) {
      ghost = made.host;
      document.body.appendChild(ghost);
      for (const [node, left, top] of made.scrolled) node.scrollTo({ left, top, behavior: "instant" });
    }
  } catch {
    ghost?.remove();
    ghost = null; // no copy: the new page still animates in
  }
  // Release the copy and entrance class just after the longer animation (320ms).
  cleanup = window.setTimeout(finishTransition, 360);
  flushSync(update);
  // Autofocus or a replacement of <main> during the update may already have finished it.
  if (cleanup !== undefined) el.classList.add(`prism-page-in-${motion}`);
}
