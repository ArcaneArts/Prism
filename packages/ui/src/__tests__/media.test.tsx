import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { PosterCard } from "../components/media";
import { CARD_SCRIM, progressiveBlurLayers } from "../components/progressive-blur";

afterEach(cleanup);

function hasBlur(card: Element) {
  return [...card.querySelectorAll("div")].some((el) => el.style.backdropFilter);
}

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

  it("uses a single readable title without an icon or blur when art is missing", () => {
    const title = "Harry Potter 20th Anniversary: Return to Hogwarts";
    render(
      <PosterCard title={title} placeholderIcon={() => <span>placeholder icon</span>} progress={0.35} />,
    );
    const button = screen.getByRole("button", { name: title });
    expect(button.textContent).toBe(title);
    expect(button.querySelector('[data-progress="0.35"]')).not.toBeNull();
    expect(hasBlur(button)).toBe(false);
  });

  it("uses the same cover on failure and loads a new URL without remounting", () => {
    const { container, rerender } = render(<PosterCard title="Broken" />);
    const planes = () => container.querySelector<HTMLElement>('[aria-hidden="true"]')?.style.backgroundImage;
    const fallback = planes();
    expect(fallback).toContain("conic-gradient");
    rerender(<PosterCard title="Another title" />);
    expect(planes()).not.toBe(fallback);
    rerender(<PosterCard title="Broken" art="/missing.jpg" />);
    fireEvent.error(container.querySelector("img")!);
    expect(container.querySelector("img")).toBeNull();
    expect(planes()).toBe(fallback);
    expect(hasBlur(container)).toBe(false);
    rerender(<PosterCard title="Broken" art="/replacement.jpg" />);
    expect(container.querySelector("img")?.getAttribute("src")).toBe("/replacement.jpg");
  });

  it("keeps working mosaic tiles after one fails", () => {
    const { container } = render(<PosterCard title="Playlist" art={["/a", "/b", "/c", "/d"]} />);
    fireEvent.error(container.querySelector("img")!);
    expect([...container.querySelectorAll("img")].map((img) => img.getAttribute("src"))).toEqual(["/b", "/c", "/d"]);
    container.querySelectorAll("img").forEach((img) => fireEvent.error(img));
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("[data-collage]")).toBeNull();
    expect(screen.getByRole("button", { name: "Playlist" })).toBeTruthy();
  });

  it("retains explicit collages and caller-provided artwork", () => {
    const tiles = [{ seed: "A", src: null }, { seed: "B", src: null }];
    const { container, rerender } = render(<PosterCard title="Collection" collage={tiles} />);
    expect(container.querySelector('[data-collage="2"]')).not.toBeNull();
    rerender(<PosterCard title="Collection" placeholder={<div>Custom art</div>} />);
    expect(screen.getByText("Custom art")).toBeTruthy();
  });

  it("keeps play and corner actions separate from opening the title", () => {
    const open = vi.fn();
    const play = vi.fn();
    const more = vi.fn();
    render(<PosterCard title="Alien" onClick={open} onPlay={play} corner={<button onClick={more}>More</button>} />);
    fireEvent.click(screen.getByRole("button", { name: "Play Alien" }));
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    expect(play).toHaveBeenCalledOnce();
    expect(more).toHaveBeenCalledOnce();
    expect(open).not.toHaveBeenCalled();
  });
});

describe("PosterCard details overlay", () => {
  it("puts the title, details and progress on the art, over an edge-blur scrim", () => {
    const { container } = render(<PosterCard title="Interrogation" art="/poster.jpg" subtitle="2016" meta="★ 5.8" progress={0.5} testid="c" />);
    const art = screen.getByTestId("c").firstElementChild!;
    expect(screen.getByTestId("c").children).toHaveLength(1);
    expect(art.textContent).toContain("Interrogation");
    expect(hasBlur(art)).toBe(true);
    expect(art.textContent).toContain("2016");
    // 5 blur layers (CARD_BLUR_LAYERS) plus the tint.
    expect(art.querySelector('[aria-hidden="true"]')!.children.length).toBe(6);
    expect(container.querySelector("[data-progress]")).not.toBeNull();
  });

  it("provides the two-pass Watch taper without changing the five default passes or the artwork tint", () => {
    const { container } = render(<div data-watch-grid=""><PosterCard title="Sunrise" art="/poster.jpg" /></div>);
    const blur = container.querySelector<HTMLElement>(".prism-poster-blur")!;
    const layers = [...blur.querySelectorAll<HTMLElement>("[data-blur-layer]")];
    expect(layers.map(layer => layer.dataset.blurLayer)).toEqual(["weak", "middle", "middle", "middle", "strong"]);
    expect(layers.map(layer => layer.style.backdropFilter)).toEqual([
      "blur(0.64px)", "blur(2.56px)", "blur(5.76px)", "blur(10.24px)", "blur(16px)",
    ]);
    const [weak, strong] = progressiveBlurLayers({ direction: "up", layers: 2 });
    expect(blur.style.getPropertyValue("--poster-weak-filter")).toBe(`blur(${weak!.radius}px)`);
    expect(blur.style.getPropertyValue("--poster-weak-mask")).toBe(weak!.mask);
    expect(blur.style.getPropertyValue("--poster-strong-mask")).toBe(strong!.mask);
    expect((blur.lastElementChild as HTMLElement).style.backgroundImage).toContain(CARD_SCRIM);
  });

  it("folds the details row until hover with an animated grid row", () => {
    const { container } = render(<PosterCard title="X" subtitle="2016" />);
    const details = container.querySelector("[data-card-details]")!;
    expect(details.className).toContain("grid-rows-[0fr]");
    expect(details.className).toContain("group-hover:grid-rows-[1fr]");
    expect(details.className).toContain("transition-[grid-template-rows]");
  });

  it("omits the details row and progress when there is nothing to show", () => {
    const { container } = render(<PosterCard title="X" progress={0} />);
    expect(container.querySelector("[data-card-details]")).toBeNull();
    expect(container.querySelector("[data-progress]")).toBeNull();
  });
});
