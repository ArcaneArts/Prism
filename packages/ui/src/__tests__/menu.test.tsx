import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Menu, MenuItem } from "../components/menu";

afterEach(cleanup);

function renderMenu(onPick = vi.fn(), onToggle = vi.fn()) {
  render(
    <div>
      <span>outside</span>
      <Menu trigger={(props, open) => <button {...props}>{open ? "close" : "open"}</button>} data-testid="menu">
        <MenuItem onSelect={() => onPick("a")}>Alpha</MenuItem>
        <MenuItem onSelect={() => onPick("b")} selected>
          Beta
        </MenuItem>
        <MenuItem onSelect={onToggle} keepOpen>
          Toggle
        </MenuItem>
      </Menu>
    </div>,
  );
  return { onPick, onToggle };
}

describe("Menu", () => {
  it("opens from the trigger and closes after a pick", () => {
    const { onPick } = renderMenu();
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(screen.getByText("open"));
    expect(screen.getByRole("menu")).toBeTruthy();
    expect(screen.getByText("close").getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(screen.getByText("Alpha"));
    expect(onPick).toHaveBeenCalledWith("a");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("marks the selected item as a checked radio item", () => {
    renderMenu();
    fireEvent.click(screen.getByText("open"));
    const beta = screen.getByRole("menuitemradio");
    expect(beta.textContent).toContain("Beta");
    expect(beta.getAttribute("aria-checked")).toBe("true");
  });

  it("stays open for keepOpen items", () => {
    const { onToggle } = renderMenu();
    fireEvent.click(screen.getByText("open"));
    fireEvent.click(screen.getByText("Toggle"));
    expect(onToggle).toHaveBeenCalled();
    expect(screen.getByRole("menu")).toBeTruthy();
  });

  it("closes on Escape and returns focus to the trigger", () => {
    renderMenu();
    fireEvent.click(screen.getByText("open"));
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(screen.getByText("open"));
  });

  it("closes on a pointer press outside", () => {
    renderMenu();
    fireEvent.click(screen.getByText("open"));
    fireEvent.pointerDown(screen.getByText("outside"));
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("moves focus between items with the arrow keys, wrapping", () => {
    renderMenu();
    fireEvent.click(screen.getByText("open"));
    const menu = screen.getByRole("menu");
    const alpha = screen.getByText("Alpha").closest("button")!;
    const toggle = screen.getByText("Toggle").closest("button")!;
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(alpha);
    fireEvent.keyDown(menu, { key: "ArrowUp" });
    expect(document.activeElement).toBe(toggle);
  });
});
