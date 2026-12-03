/**
 * EPUB CFI (Canonical Fragment Identifier) ranges for highlights.
 *
 * The reader renders each spine item's `<body>` contents into a container element, so a CFI
 * is `epubcfi(/6/{spineStep}!/4{path…})`, where `/4` is `<body>` and the path below it follows
 * EPUB CFI step rules:
 *  - the k-th element child (0-based) has step `2k + 2`;
 *  - the text between element children k-1 and k is the "text slot" with odd step `2k + 1`
 *    (adjacent DOM text nodes in one slot are one logical chunk, offsets span all of them).
 *
 * Everything works on a minimal structural node interface so it is testable without a DOM;
 * real DOM `Node`s satisfy it.
 */

export interface CfiNode {
  nodeType: number;
  childNodes: ArrayLike<CfiNode>;
  parentNode: CfiNode | null;
  nodeValue: string | null;
}

const ELEMENT_NODE = 1;
const TEXT_NODE = 3;
const CDATA_SECTION_NODE = 4;

const isText = (n: CfiNode) => n.nodeType === TEXT_NODE || n.nodeType === CDATA_SECTION_NODE;
const isElement = (n: CfiNode) => n.nodeType === ELEMENT_NODE;

/** A point inside the content root: element steps, then a text-slot step and character offset. */
export interface CfiPoint {
  steps: number[];
  offset: number;
}

export interface ParsedCfiRange {
  spineStep: number;
  /** Steps of the common parent below `<body>` (i.e. after `!/4`). */
  parent: number[];
  start: CfiPoint;
  end: CfiPoint;
}

function childStep(parent: CfiNode, child: CfiNode): number {
  let elements = 0;
  for (let i = 0; i < parent.childNodes.length; i++) {
    const c = parent.childNodes[i]!;
    if (c === child) return isElement(c) ? 2 * elements + 2 : 2 * elements + 1;
    if (isElement(c)) elements++;
  }
  throw new Error("node is not a child of its parent");
}

/** Text nodes occupying the odd text slot `step` of `parent`, in document order. */
function textSlot(parent: CfiNode, step: number): CfiNode[] {
  const slot = (step - 1) / 2;
  const out: CfiNode[] = [];
  let elements = 0;
  for (let i = 0; i < parent.childNodes.length; i++) {
    const c = parent.childNodes[i]!;
    if (isElement(c)) {
      elements++;
      if (elements > slot) break;
    } else if (isText(c) && elements === slot) {
      out.push(c);
    }
  }
  return out;
}

function pathTo(root: CfiNode, node: CfiNode): number[] {
  const steps: number[] = [];
  let cur: CfiNode | null = node;
  while (cur && cur !== root) {
    const parent: CfiNode | null = cur.parentNode;
    if (!parent) throw new Error("node is outside the content root");
    steps.unshift(childStep(parent, cur));
    cur = parent;
  }
  if (cur !== root) throw new Error("node is outside the content root");
  return steps;
}

function firstText(node: CfiNode): CfiNode | null {
  if (isText(node)) return node;
  for (let i = 0; i < node.childNodes.length; i++) {
    const t = firstText(node.childNodes[i]!);
    if (t) return t;
  }
  return null;
}

function lastText(node: CfiNode): CfiNode | null {
  if (isText(node)) return node;
  for (let i = node.childNodes.length - 1; i >= 0; i--) {
    const t = lastText(node.childNodes[i]!);
    if (t) return t;
  }
  return null;
}

/** Normalizes a DOM boundary (element + child index, or text + char offset) to a text point. */
function normalizeBoundary(node: CfiNode, offset: number, isEnd: boolean): { text: CfiNode; offset: number } {
  if (isText(node)) return { text: node, offset };
  const kids = node.childNodes;
  if (!isEnd && offset < kids.length) {
    const t = firstText(kids[offset]!);
    if (t) return { text: t, offset: 0 };
  }
  if (isEnd && offset > 0) {
    const t = lastText(kids[offset - 1]!);
    if (t) return { text: t, offset: (t.nodeValue ?? "").length };
  }
  const t = isEnd ? lastText(node) : firstText(node);
  if (!t) throw new Error("range boundary has no text");
  return { text: t, offset: isEnd ? (t.nodeValue ?? "").length : 0 };
}

/** CFI point (relative to `root`) for a DOM boundary. */
export function pointFor(root: CfiNode, node: CfiNode, offset: number, isEnd = false): CfiPoint {
  const b = normalizeBoundary(node, offset, isEnd);
  const parent = b.text.parentNode;
  if (!parent) throw new Error("detached text node");
  const steps = pathTo(root, b.text);
  // Offsets count across every text node sharing the slot.
  const slotNodes = textSlot(parent, steps[steps.length - 1]!);
  let before = 0;
  for (const t of slotNodes) {
    if (t === b.text) break;
    before += (t.nodeValue ?? "").length;
  }
  return { steps, offset: before + b.offset };
}

const fmtSteps = (steps: number[]) => steps.map((s) => `/${s}`).join("");

/** Serializes a range CFI: `epubcfi(/6/S!/4{parent},{start},{end})`. */
export function serializeCfiRange(spineStep: number, start: CfiPoint, end: CfiPoint): string {
  let common = 0;
  // Keep at least one step in each local path.
  const max = Math.min(start.steps.length, end.steps.length) - 1;
  while (common < max && start.steps[common] === end.steps[common]) common++;
  const parent = start.steps.slice(0, common);
  const local = (p: CfiPoint) => `${fmtSteps(p.steps.slice(common))}:${p.offset}`;
  return `epubcfi(/6/${spineStep}!/4${fmtSteps(parent)},${local(start)},${local(end)})`;
}

/** Collapsed (point) CFI, e.g. for a chapter bookmark. */
export function serializeCfiPoint(spineStep: number, point: CfiPoint): string {
  return `epubcfi(/6/${spineStep}!/4${fmtSteps(point.steps)}:${point.offset})`;
}

function parseLocal(s: string): CfiPoint {
  const stripped = s.replace(/\[[^\]]*\]/g, "");
  const m = /^((?:\/\d+)*)(?::(\d+))?$/.exec(stripped);
  if (!m) throw new Error(`invalid CFI path: ${s}`);
  const steps = (m[1] ?? "").split("/").filter(Boolean).map(Number);
  return { steps, offset: Number(m[2] ?? 0) };
}

/** Parses a range or point CFI produced by this module (assertions in `[...]` are ignored). */
export function parseCfiRange(cfi: string): ParsedCfiRange {
  const m = /^epubcfi\((.*)\)$/.exec(cfi.trim());
  if (!m) throw new Error(`not an epubcfi: ${cfi}`);
  const [head, startPart, endPart] = m[1]!.split(",");
  const bang = head!.indexOf("!");
  if (bang < 0) throw new Error(`CFI lacks an indirection step: ${cfi}`);
  const spine = parseLocal(head!.slice(0, bang)).steps;
  if (spine.length !== 2 || spine[0] !== 6) throw new Error(`unexpected package path: ${cfi}`);
  const inDoc = parseLocal(head!.slice(bang + 1));
  if (inDoc.steps[0] !== 4) throw new Error(`CFI does not address <body>: ${cfi}`);
  const below = inDoc.steps.slice(1);
  if (startPart === undefined) {
    const point = { steps: below, offset: inDoc.offset };
    return { spineStep: spine[1]!, parent: [], start: point, end: point };
  }
  if (endPart === undefined) throw new Error(`range CFI needs start and end: ${cfi}`);
  return { spineStep: spine[1]!, parent: below, start: parseLocal(startPart), end: parseLocal(endPart) };
}

/** Spine step a CFI points into (which chapter it belongs to). */
export function cfiSpineStep(cfi: string): number | null {
  const m = /^epubcfi\(\/6\/(\d+)/.exec(cfi.trim());
  return m ? Number(m[1]) : null;
}

function resolvePoint(
  root: CfiNode,
  steps: number[],
  offset: number,
  isEnd: boolean
): { node: CfiNode; offset: number } | null {
  let cur = root;
  for (let i = 0; i < steps.length; i++) {
    const step = steps[i]!;
    const last = i === steps.length - 1;
    if (step % 2 === 0) {
      let k = step / 2 - 1;
      let found: CfiNode | null = null;
      for (let j = 0; j < cur.childNodes.length; j++) {
        const c = cur.childNodes[j]!;
        if (isElement(c) && k-- === 0) {
          found = c;
          break;
        }
      }
      if (!found) return null;
      cur = found;
      if (last) {
        const t = firstText(cur);
        return t ? { node: t, offset: 0 } : null;
      }
    } else {
      if (!last) return null;
      const nodes = textSlot(cur, step);
      // At a boundary between two text nodes, starts bind to the next node, ends to the previous.
      let remaining = offset;
      for (const t of nodes) {
        const len = (t.nodeValue ?? "").length;
        if (isEnd ? remaining <= len : remaining < len) return { node: t, offset: remaining };
        remaining -= len;
      }
      const tail = nodes[nodes.length - 1];
      return tail ? { node: tail, offset: (tail.nodeValue ?? "").length } : null;
    }
  }
  const t = firstText(cur);
  return t ? { node: t, offset: 0 } : null;
}

export interface ResolvedCfiRange {
  startNode: CfiNode;
  startOffset: number;
  endNode: CfiNode;
  endOffset: number;
}

/** Maps a CFI back onto the rendered chapter rooted at `root` (the `<body>` container). */
export function resolveCfiRange(root: CfiNode, cfi: string): ResolvedCfiRange | null {
  let parsed: ParsedCfiRange;
  try {
    parsed = parseCfiRange(cfi);
  } catch {
    return null;
  }
  const s = resolvePoint(root, [...parsed.parent, ...parsed.start.steps], parsed.start.offset, false);
  const e = resolvePoint(root, [...parsed.parent, ...parsed.end.steps], parsed.end.offset, true);
  if (!s || !e) return null;
  return { startNode: s.node, startOffset: s.offset, endNode: e.node, endOffset: e.offset };
}

/** Builds a range CFI from a DOM Range-like selection inside `root`. */
export function cfiRangeFromSelection(
  root: CfiNode,
  spineStep: number,
  range: { startContainer: CfiNode; startOffset: number; endContainer: CfiNode; endOffset: number }
): string {
  const start = pointFor(root, range.startContainer, range.startOffset, false);
  const end = pointFor(root, range.endContainer, range.endOffset, true);
  return serializeCfiRange(spineStep, start, end);
}

/**
 * Integers along a CFI's start point (path steps then offset), ignoring `[...]` assertions —
 * identical to `prism_protocol::annotations_md::cfi_sort_key`, so client and server agree on
 * reading order.
 */
export function cfiSortKey(cfi: string): number[] {
  let inner = cfi.trim();
  if (inner.startsWith("epubcfi(")) inner = inner.slice(8);
  if (inner.endsWith(")")) inner = inner.slice(0, -1);
  const [parent = "", start = ""] = inner.split(",");
  const out: number[] = [];
  for (const segment of [parent, start]) {
    let depth = 0;
    let current: number | null = null;
    let afterDot = false;
    for (const ch of segment) {
      if (ch === "[") depth++;
      else if (ch === "]") depth = Math.max(0, depth - 1);
      else if (depth > 0) continue;
      else if (ch >= "0" && ch <= "9") {
        if (!afterDot) current = (current ?? 0) * 10 + Number(ch);
      } else {
        if (current !== null) out.push(current);
        current = null;
        afterDot = ch === ".";
      }
    }
    if (current !== null) out.push(current);
  }
  return out;
}

export function compareCfi(a: string, b: string): number {
  const ka = cfiSortKey(a);
  const kb = cfiSortKey(b);
  for (let i = 0; i < Math.min(ka.length, kb.length); i++) {
    if (ka[i] !== kb[i]) return ka[i]! - kb[i]!;
  }
  return ka.length - kb.length;
}
