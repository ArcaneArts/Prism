import { describe, expect, it } from "vitest";
import type { AnnotationDto } from "@prism/api-client";
import { annotationsToMarkdown, compareAnnotations, formatTimestamp } from "./annotationsMarkdown";
import golden from "../../../tests/fixtures/annotations/export_input.json";
import expected from "../../../tests/fixtures/annotations/export_expected.md?raw";

const input = golden as unknown as { title: string; author: string | null; annotations: AnnotationDto[] };

describe("annotations Markdown export", () => {
  it("is byte-identical to the shared golden fixture (same as the Rust exporter)", () => {
    expect(annotationsToMarkdown(input.title, input.author, input.annotations)).toBe(expected);
  });

  it("does not depend on input order", () => {
    const reversed = [...input.annotations].reverse();
    expect(annotationsToMarkdown(input.title, input.author, reversed)).toBe(expected);
  });

  it("orders EPUB < PDF < audio and by position within each", () => {
    const ids = [...input.annotations].sort(compareAnnotations).map((a) => a.id.slice(-1));
    expect(ids).toEqual(["3", "4", "2", "1", "5", "6"]);
  });

  it("handles empty exports and nested heading levels", () => {
    expect(annotationsToMarkdown("Empty", null, [])).toBe("# Empty\n\n_0 annotations_\n");
    const nested = annotationsToMarkdown(input.title, input.author, input.annotations, 2);
    expect(nested.startsWith("## A Tale of Prism\n")).toBe(true);
    expect(nested).toContain("\n### Chapter 1: Ownership\n");
  });

  it("formats timestamps as h:mm:ss", () => {
    expect(formatTimestamp(0)).toBe("0:00:00");
    expect(formatTimestamp(65_999)).toBe("0:01:05");
    expect(formatTimestamp(3_723_000)).toBe("1:02:03");
  });
});
