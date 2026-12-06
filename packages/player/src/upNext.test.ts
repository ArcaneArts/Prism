import { describe, expect, it } from "vitest";
import { findNextEpisode } from "./upNext";

describe("findNextEpisode", () => {
  const s1 = [
    { id: "e2", title: "Second", season_number: 1, episode_number: 2 },
    { id: "e1", title: "First", season_number: 1, episode_number: 1 },
  ];
  const s2 = [
    { id: "e3", title: "Season 2 Premiere", season_number: 2, episode_number: 1 },
  ];

  it("finds the next episode within a season regardless of input order", () => {
    expect(findNextEpisode("e1", s1, s2)?.id).toBe("e2");
  });

  it("rolls over to episode 1 of the next season after the finale", () => {
    expect(findNextEpisode("e2", s1, s2)?.id).toBe("e3");
  });

  it("returns null after the final episode of the series", () => {
    expect(findNextEpisode("e2", s1, [])).toBeNull();
  });
});
