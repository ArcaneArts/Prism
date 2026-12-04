import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { List, ListAvatarButton, ListRow } from "../components/list";

afterEach(cleanup);

const Dot = ({ className }: { className?: string }) => <svg data-testid="dot" className={className} />;

describe("List", () => {
  it("is flat: no border, card background or dividers", () => {
    render(
      <List data-testid="list">
        <ListRow title="A" />
        <ListRow title="B" />
      </List>,
    );
    const cls = screen.getByTestId("list").className;
    expect(cls).not.toMatch(/divide-|border|bg-card/);
    expect(cls).toContain("gap-0.5");
  });
});

describe("ListRow", () => {
  it("is a plain row without onClick", () => {
    render(<ListRow title="Plain" data-testid="row" />);
    const row = screen.getByTestId("row");
    expect(row.getAttribute("role")).toBeNull();
    expect(row.getAttribute("tabindex")).toBeNull();
    expect(row.className).not.toContain("hover:");
  });

  it("is a keyboard button with onClick", () => {
    const onClick = vi.fn();
    render(<ListRow title="Click" onClick={onClick} data-testid="row" />);
    const row = screen.getByRole("button", { name: /Click/ });
    expect(row.tabIndex).toBe(0);
    fireEvent.keyDown(row, { key: "Enter" });
    fireEvent.keyDown(row, { key: " " });
    expect(onClick).toHaveBeenCalledTimes(2);
  });

  it("doesn't fire from keys or clicks on trailing controls", () => {
    const onClick = vi.fn();
    const onAction = vi.fn();
    render(<ListRow title="Row" onClick={onClick} trailing={<button onClick={onAction}>Act</button>} />);
    const act = screen.getByText("Act");
    fireEvent.keyDown(act, { key: "Enter" });
    fireEvent.click(act);
    expect(onAction).toHaveBeenCalledTimes(1);
    expect(onClick).not.toHaveBeenCalled();
  });

  it("puts `icon` in a round avatar and prefers it over `leading`", () => {
    render(<ListRow title="I" icon={Dot} leading={<span>raw</span>} />);
    expect(screen.getByTestId("dot").parentElement!.className).toContain("rounded-full");
    expect(screen.queryByText("raw")).toBeNull();
  });

  it("passes data attributes through", () => {
    render(<ListRow title="D" data-testid="row" data-position={3} />);
    expect(screen.getByTestId("row").dataset.position).toBe("3");
  });
});

describe("ListAvatarButton", () => {
  it("is a labelled button", () => {
    const onClick = vi.fn();
    render(<ListAvatarButton icon={Dot} label="Play X" onClick={onClick} />);
    fireEvent.click(screen.getByRole("button", { name: "Play X" }));
    expect(onClick).toHaveBeenCalled();
  });
});
