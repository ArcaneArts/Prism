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
