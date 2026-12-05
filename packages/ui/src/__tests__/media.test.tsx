import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { PosterCard } from "../components/media";

afterEach(cleanup);

describe("PosterCard", () => {
  it("puts the test id and dataset on the clickable button", () => {
    const onClick = vi.fn();
    render(<PosterCard title="Movie Night" onClick={onClick} testid="card" dataset={{ count: 2 }} />);
    const card = screen.getByTestId("card");
    expect(card.tagName).toBe("BUTTON");
    expect(card.getAttribute("data-count")).toBe("2");
    fireEvent.click(card);
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it("falls back to the placeholder when the art fails to load", () => {
    const { container } = render(<PosterCard title="Broken" art="/missing.jpg" />);
    const img = container.querySelector("img")!;
    fireEvent.error(img);
    expect(container.querySelector("img")).toBeNull();
  });
});

describe("PosterCard details overlay", () => {
  it("puts the title, details and progress on the art, over an edge-blur scrim", () => {
    const { container } = render(<PosterCard title="Interrogation" subtitle="2016" meta="★ 5.8" progress={0.5} testid="c" />);
    const art = screen.getByTestId("c").firstElementChild!;
    expect(screen.getByTestId("c").children).toHaveLength(1);
    expect(art.textContent).toContain("Interrogation");
    expect(art.textContent).toContain("2016");
    // 5 blur layers (CARD_BLUR_LAYERS) plus the tint.
    expect(art.querySelector('[aria-hidden="true"]')!.children.length).toBe(6);
    expect(container.querySelector("[data-progress]")).not.toBeNull();
  });

  it("folds the details row until hover with an animated grid row", () => {
    const { container } = render(<PosterCard title="X" subtitle="2016" />);
    const details = container.querySelector("[data-card-details]")!;
    expect(details.className).toContain("grid-rows-[0fr]");
    expect(details.className).toContain("group-hover:grid-rows-[1fr]");
    expect(details.className).toContain("transition-[grid-template-rows]");
  });

  it("omits the details row and progress when there is nothing to show", () => {
    const { container } = render(<PosterCard title="X" progress={0.97} />);
    expect(container.querySelector("[data-card-details]")).toBeNull();
    expect(container.querySelector("[data-progress]")).toBeNull();
  });
});
