import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Tabs } from "../components/tabs";

afterEach(cleanup);

const items = [
  { id: "movies", label: "Movies", testid: "tab-movies" },
  { id: "shows", label: "Shows", testid: "tab-shows", badge: 3 },
  { id: "parties", label: "Parties", testid: "tab-parties", badge: 0 },
];

describe("Tabs", () => {
  it("marks only the active tab with aria-current", () => {
    render(<Tabs items={items} value="shows" onChange={() => {}} aria-label="Watch" />);
    expect(screen.getByTestId("tab-shows").getAttribute("aria-current")).toBe("page");
    expect(screen.getByTestId("tab-movies").getAttribute("aria-current")).toBeNull();
    expect(screen.getByRole("navigation", { name: "Watch" })).toBeTruthy();
  });

  it("reports the clicked tab id", () => {
    const onChange = vi.fn();
    render(<Tabs items={items} value="movies" onChange={onChange} />);
    fireEvent.click(screen.getByTestId("tab-parties"));
    expect(onChange).toHaveBeenCalledWith("parties");
  });

  it("shows count badges only for non-zero counts", () => {
    render(<Tabs items={items} value="movies" onChange={() => {}} />);
    expect(screen.getByTestId("tab-shows").textContent).toBe("Shows3");
    expect(screen.getByTestId("tab-parties").textContent).toBe("Parties");
  });
});
