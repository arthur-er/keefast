import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { type Dragged, useDragSource, useDragTarget } from "./drag";

// Dragging in the window by pointer events, on a source and a target alone. The whole app's drags
// (Entries onto Groups, Groups onto each other, Escape) are in vault-browser/organizing.test.tsx.

const DRAGGED: Dragged = { kind: "entries", entries: [{ vault: 0, entry: "e1" }], label: "GitHub" };

function Source() {
  return <div {...useDragSource(() => DRAGGED)}>GitHub</div>;
}

function Target({ onDrop }: { onDrop: (dragged: Dragged) => void }) {
  const target = useDragTarget({ onDrop });
  return (
    <div {...target.props} data-over={target.over}>
      Finance
    </div>
  );
}

function Both({ source = true, onDrop }: { source?: boolean; onDrop: (dragged: Dragged) => void }) {
  return (
    <>
      {source && <Source />}
      <Target onDrop={onDrop} />
    </>
  );
}

const dragging = () => document.documentElement.classList.contains("is-dragging");

/** Presses on the source with `button` and moves well past the few pixels a drag waits for. */
function pressAndMove(button: number) {
  const source = screen.getByText("GitHub");
  fireEvent.pointerDown(source, { pointerId: 1, button, clientX: 10, clientY: 10 });
  fireEvent.pointerMove(source, { pointerId: 1, clientX: 40, clientY: 80 });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("a drag by the pointer", () => {
  it("starts from the primary button only", () => {
    const onDrop = vi.fn();
    render(<Both onDrop={onDrop} />);
    document.elementFromPoint = () => screen.getByText("Finance");
    for (const button of [1, 2]) {
      pressAndMove(button);
      expect(dragging()).toBe(false);
      expect(screen.getByText("Finance").dataset.over).toBe("false");
      fireEvent.pointerUp(window, { pointerId: 1, button });
    }
    expect(onDrop).not.toHaveBeenCalled();

    pressAndMove(0);
    expect(dragging()).toBe(true);
    fireEvent.pointerUp(window, { pointerId: 1, button: 0 });
    expect(onDrop).toHaveBeenCalledWith(DRAGGED);
  });

  it("ends, with its listeners and cursor, when the source goes away mid-drag", () => {
    const onDrop = vi.fn();
    const removed = vi.spyOn(window, "removeEventListener");
    const { rerender } = render(<Both onDrop={onDrop} />);
    document.elementFromPoint = () => screen.getByText("Finance");
    pressAndMove(0);
    expect(dragging()).toBe(true);
    expect(screen.getByText("Finance").dataset.over).toBe("true");

    // A Vault locking mid-drag takes the Entry list, and the row with it, away.
    rerender(<Both source={false} onDrop={onDrop} />);
    expect(dragging()).toBe(false);
    expect(screen.getByText("Finance").dataset.over).toBe("false");
    for (const type of ["pointermove", "pointerup", "pointercancel", "keydown", "blur"]) {
      expect(removed.mock.calls.some(([name]) => name === type)).toBe(true);
    }

    fireEvent.pointerMove(window, { pointerId: 1, clientX: 50, clientY: 90 });
    fireEvent.pointerUp(window, { pointerId: 1, button: 0 });
    expect(dragging()).toBe(false);
    expect(onDrop).not.toHaveBeenCalled();
  });

  it("scrolls the list under the pointer near its bottom edge", () => {
    const frames: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => frames.push(callback));
    vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});
    render(
      <div data-testid="list" style={{ overflowY: "auto" }}>
        <Source />
      </div>,
    );
    const list = screen.getByTestId("list");
    Object.defineProperties(list, { scrollHeight: { value: 1000 }, clientHeight: { value: 200 } });
    list.getBoundingClientRect = () => ({ top: 0, bottom: 200, left: 0, right: 200, width: 200, height: 200, x: 0, y: 0, toJSON: () => ({}) });
    document.elementFromPoint = () => screen.getByText("GitHub");

    const source = screen.getByText("GitHub");
    fireEvent.pointerDown(source, { pointerId: 1, button: 0, clientX: 100, clientY: 100 });
    fireEvent.pointerMove(source, { pointerId: 1, clientX: 100, clientY: 196 });
    act(() => frames.shift()?.(0));
    expect(list.scrollTop).toBeGreaterThan(0);

    fireEvent.pointerMove(source, { pointerId: 1, clientX: 100, clientY: 100 });
    const kept = list.scrollTop;
    act(() => frames.shift()?.(0));
    expect(list.scrollTop).toBe(kept);
    fireEvent.pointerUp(window, { pointerId: 1, button: 0 });
  });
});
