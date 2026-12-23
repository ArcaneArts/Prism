import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ArtworkContext, ArtworkImage, createArtworkLoader } from "../components/artwork";

describe("linked artwork", () => {
  afterEach(async () => {
    cleanup();
    await Promise.resolve();
    vi.unstubAllGlobals();
  });

  function objectUrls() {
    const create = vi.fn(() => "blob:cover");
    const revoke = vi.fn();
    vi.stubGlobal("URL", class extends URL {
      static override createObjectURL = create;
      static override revokeObjectURL = revoke;
    });
    return { create, revoke };
  }

  it("shares the image URL, leaves direct images alone and releases the last reader", async () => {
    const { create, revoke } = objectUrls();
    const load = vi.fn(async () => new Blob(["cover"]));
    const loader = createArtworkLoader(url => url.startsWith("/relay/"), load);
    const images = (copies: number) => (
      <ArtworkContext.Provider value={loader}>
        <ArtworkImage src="/direct" alt="Direct" />
        {Array.from({ length: copies }, (_, index) => <ArtworkImage key={index} src="/relay/cover" alt="Cover" />)}
      </ArtworkContext.Provider>
    );
    const view = render(images(2));
    expect(view.getByAltText("Direct").getAttribute("src")).toBe("/direct");
    await waitFor(() => expect(view.getAllByAltText("Cover").map(image => image.getAttribute("src"))).toEqual(["blob:cover", "blob:cover"]));
    expect(load).toHaveBeenCalledTimes(1);
    expect(create).toHaveBeenCalledTimes(1);
    view.rerender(images(1));
    expect(revoke).not.toHaveBeenCalled();
    view.rerender(images(0));
    await waitFor(() => expect(revoke).toHaveBeenCalledWith("blob:cover"));
  });

  it("reports a failed load and can open the next cover", async () => {
    objectUrls();
    const failed = vi.fn();
    const loader = createArtworkLoader(() => true, async url => {
      if (url === "/unavailable") throw new Error("unavailable");
      return new Blob(["next"]);
    });
    const image = (src: string) => (
      <ArtworkContext.Provider value={loader}>
        <ArtworkImage src={src} alt="Cover" onError={failed} />
      </ArtworkContext.Provider>
    );
    const view = render(image("/unavailable"));
    await waitFor(() => expect(failed).toHaveBeenCalledTimes(1));
    view.rerender(image("/next"));
    await waitFor(() => expect(view.getByAltText("Cover").getAttribute("src")).toBe("blob:cover"));
    expect(failed).toHaveBeenCalledTimes(1);
  });

  it("cancels pending artwork and never shows an old cover after replacement", async () => {
    const { create } = objectUrls();
    const load = vi.fn((_url: string, _signal: AbortSignal) => Promise.resolve(new Blob(["cover"])));
    const loader = createArtworkLoader(url => url.startsWith("/relay/"), load);
    const image = (src: string) => (
      <ArtworkContext.Provider value={loader}><ArtworkImage src={src} alt="Cover" /></ArtworkContext.Provider>
    );
    const view = render(image("/relay/old"));
    view.rerender(image("/direct"));
    expect(load.mock.calls[0]?.[1].aborted).toBe(true);
    await Promise.resolve();
    expect(create).not.toHaveBeenCalled();
    expect(view.getByAltText("Cover").getAttribute("src")).toBe("/direct");
  });
});
