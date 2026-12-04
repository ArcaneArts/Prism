import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { Dialog } from "../components/dialog";

afterEach(cleanup);

describe("Dialog", () => {
  it("renders nothing while closed", () => {
    render(
      <Dialog open={false} onClose={() => {}} title="Hidden">
        body
      </Dialog>,
    );
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("closes on Escape and on backdrop press, not on panel press", () => {
    const onClose = vi.fn();
    render(
      <Dialog open onClose={onClose} title="Edit">
        <p>body</p>
      </Dialog>,
    );
    const panel = screen.getByRole("dialog");
    fireEvent.pointerDown(screen.getByText("body"));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.pointerDown(panel.parentElement!);
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("focuses the first text field, skipping checkboxes", () => {
    render(
      <Dialog open onClose={() => {}} title="New">
        <input type="checkbox" aria-label="flag" />
        <input aria-label="name" />
      </Dialog>,
    );
    expect(document.activeElement).toBe(screen.getByLabelText("name"));
  });

  it("keeps focus where the user is typing when the parent re-renders", () => {
    function Host() {
      const [a, setA] = useState("");
      const [b, setB] = useState("");
      // Inline onClose: a new function every render, like most callers pass.
      return (
        <Dialog open onClose={() => setA("")} title="Two fields">
          <input aria-label="a" value={a} onChange={(e) => setA(e.target.value)} />
          <input aria-label="b" value={b} onChange={(e) => setB(e.target.value)} />
        </Dialog>
      );
    }
    render(<Host />);
    const b = screen.getByLabelText("b");
    b.focus();
    fireEvent.change(b, { target: { value: "x" } });
    expect(document.activeElement).toBe(b);
  });

  it("submits through the form and shows the error", () => {
    const onSubmit = vi.fn();
    render(
      <Dialog open onClose={() => {}} title="Save" onSubmit={onSubmit} error="name taken" errorTestId="save-error" footer={<button type="submit">Save</button>}>
        <input aria-label="name" />
      </Dialog>,
    );
    fireEvent.click(screen.getByText("Save", { selector: "button" }));
    expect(onSubmit).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("save-error").textContent).toBe("name taken");
  });

  it("locks page scroll while open and restores it after", () => {
    const { rerender } = render(
      <Dialog open onClose={() => {}} title="x">
        body
      </Dialog>,
    );
    expect(document.documentElement.style.overflow).toBe("hidden");
    rerender(
      <Dialog open={false} onClose={() => {}} title="x">
        body
      </Dialog>,
    );
    expect(document.documentElement.style.overflow).toBe("");
  });
});
