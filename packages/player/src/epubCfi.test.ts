import { describe, expect, it } from "vitest";
import {
  cfiRangeFromSelection,
  cfiSortKey,
  cfiSpineStep,
  compareCfi,
  parseCfiRange,
  resolveCfiRange,
  serializeCfiPoint,
  type CfiNode,
} from "./epubCfi";

/** Tiny DOM stand-in: el(tag, ...children) / text("..."). */
interface FakeNode extends CfiNode {
  tag?: string;
  childNodes: FakeNode[];
  parentNode: FakeNode | null;
}
const text = (s: string): FakeNode => ({ nodeType: 3, nodeValue: s, childNodes: [], parentNode: null });
function el(tag: string, ...children: FakeNode[]): FakeNode {
  const node: FakeNode = { nodeType: 1, nodeValue: null, tag, childNodes: children, parentNode: null };
  for (const c of children) c.parentNode = node;
  return node;
}

// <body>⏎<h1>Chapter 1</h1>⏎<p>Prism keeps <em>your</em> books encrypted.</p><p>Second</p></body>
function chapter() {
  const keeps = text("Prism keeps ");
  const your = text("your");
  const books = text(" books encrypted.");
  const p1 = el("p", keeps, el("em", your), books);
  const second = text("Second");
  const body = el("body", text("\n"), el("h1", text("Chapter 1")), text("\n"), p1, el("p", second));
  return { body, keeps, your, books, second, p1 };
}

describe("EPUB CFI ranges", () => {
  it("serializes a selection inside one text node with a shared parent path", () => {
    const { body, keeps } = chapter();
    const cfi = cfiRangeFromSelection(body, 4, { startContainer: keeps, startOffset: 6, endContainer: keeps, endOffset: 11 });
    // body children: "\n"(1) h1(2) "\n"(3) p(4) p(6); p children: "Prism keeps "(1) em(2) " books…"(3)
    expect(cfi).toBe("epubcfi(/6/4!/4/4,/1:6,/1:11)");
    const r = resolveCfiRange(body, cfi)!;
    expect(r.startNode).toBe(keeps);
    expect([r.startOffset, r.endOffset]).toEqual([6, 11]);
  });

  it("spans inline elements and resolves back to the exact nodes", () => {
    const { body, keeps, books } = chapter();
    const cfi = cfiRangeFromSelection(body, 6, { startContainer: keeps, startOffset: 6, endContainer: books, endOffset: 6 });
    expect(cfi).toBe("epubcfi(/6/6!/4/4,/1:6,/3:6)");
    const r = resolveCfiRange(body, cfi)!;
    expect(r.startNode).toBe(keeps);
    expect(r.endNode).toBe(books);
    expect(r.endOffset).toBe(6);
  });

  it("selection into a nested element keeps a deeper local path", () => {
    const { body, your, second } = chapter();
    const cfi = cfiRangeFromSelection(body, 2, { startContainer: your, startOffset: 1, endContainer: second, endOffset: 3 });
    expect(cfi).toBe("epubcfi(/6/2!/4,/4/2/1:1,/6/1:3)");
    const r = resolveCfiRange(body, cfi)!;
    expect(r.startNode).toBe(your);
    expect(r.endNode).toBe(second);
  });

  it("offsets span adjacent text nodes in one slot (split DOM text)", () => {
    const a = text("Hello ");
    const b = text("world");
    const body = el("body", el("p", a, b));
    const cfi = cfiRangeFromSelection(body, 2, { startContainer: b, startOffset: 0, endContainer: b, endOffset: 5 });
    expect(cfi).toBe("epubcfi(/6/2!/4/2,/1:6,/1:11)");
    const r = resolveCfiRange(body, cfi)!;
    expect(r.startNode).toBe(b);
    expect([r.startOffset, r.endOffset]).toEqual([0, 5]);
  });

  it("normalizes element-container boundaries to text positions", () => {
    const { body, p1, books } = chapter();
    // Range (p1, 0) .. (p1, 3) == whole paragraph.
    const cfi = cfiRangeFromSelection(body, 4, { startContainer: p1, startOffset: 0, endContainer: p1, endOffset: 3 });
    expect(cfi).toBe(`epubcfi(/6/4!/4/4,/1:0,/3:${books.nodeValue!.length})`);
  });

  it("parses with assertions and point CFIs", () => {
    const p = parseCfiRange("epubcfi(/6/4[ch1]!/4[body]/10[para],/3:5,/3:9)");
    expect(p).toEqual({ spineStep: 4, parent: [10], start: { steps: [3], offset: 5 }, end: { steps: [3], offset: 9 } });
    const point = parseCfiRange(serializeCfiPoint(8, { steps: [2, 1], offset: 0 }));
    expect(point.spineStep).toBe(8);
    expect(point.start).toEqual({ steps: [2, 1], offset: 0 });
    expect(cfiSpineStep("epubcfi(/6/12!/4/2/1:0)")).toBe(12);
    expect(() => parseCfiRange("epubcfi(/6/4/4/2)")).toThrow();
    expect(resolveCfiRange(chapter().body, "epubcfi(/6/4!/4/40,/1:0,/1:2)")).toBeNull();
  });

  it("orders numerically (matches the Rust sort key)", () => {
    expect(cfiSortKey("epubcfi(/6/4[ch1]!/4[body]/10,/3:0,/3:4)")).toEqual([6, 4, 4, 10, 3, 0]);
    const sorted = [
      "epubcfi(/6/10!/4/2/1:0)",
      "epubcfi(/6/4!/4/2,/1:12,/1:20)",
      "epubcfi(/6/4!/4/2,/1:5,/1:9)",
      "epubcfi(/6/4!/4/10,/3:0,/3:4)",
    ].sort(compareCfi);
    expect(sorted).toEqual([
      "epubcfi(/6/4!/4/2,/1:5,/1:9)",
      "epubcfi(/6/4!/4/2,/1:12,/1:20)",
      "epubcfi(/6/4!/4/10,/3:0,/3:4)",
      "epubcfi(/6/10!/4/2/1:0)",
    ]);
  });
});
