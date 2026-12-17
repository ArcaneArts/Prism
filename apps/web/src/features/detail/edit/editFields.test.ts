import { describe, expect, it } from "vitest";
import { buildRequest, EditError, fieldsFor, type FieldKey } from "./editFields";

const blank = (): Record<FieldKey, string> => ({
  title: "",
  year: "",
  overview: "",
  original_title: "",
  author: "",
  narrator: "",
  series_name: "",
  series_index: "",
  artist: "",
  track_number: "",
  disc_number: "",
  show_name: "",
  season_number: "",
  episode_number: "",
});

describe("metadata editor fields", () => {
  it("shows each kind its own fields", () => {
    expect(fieldsFor("audiobook").map((f) => f.key)).toEqual([
      "title", "author", "narrator", "series_name", "series_index", "year", "overview",
    ]);
    expect(fieldsFor("track").map((f) => f.key)).toContain("track_number");
    expect(fieldsFor("movie").map((f) => f.key)).not.toContain("author");
  });

  it("sends only what changed, clears emptied fields and parses numbers", () => {
    const initial = { ...blank(), title: "Dune", year: "2021", overview: "Spice.", narrator: "Scott" };
    const values = { ...initial, year: "1984", overview: "  ", series_index: "2.5", author: " Frank Herbert " };
    expect(buildRequest("audiobook", initial, values)).toEqual({
      year: 1984,
      overview: null,
      series_index: 2.5,
      author: "Frank Herbert",
    });
  });

  it("leaves out fields of other kinds and refuses bad values", () => {
    const initial = { ...blank(), title: "Song" };
    expect(buildRequest("track", initial, { ...initial, narrator: "Nobody" })).toEqual({});
    expect(() => buildRequest("track", initial, { ...initial, track_number: "two" })).toThrow(EditError);
    expect(() => buildRequest("track", initial, { ...initial, title: " " })).toThrow("The title can't be empty.");
  });
});
