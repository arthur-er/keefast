import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { CapsLockHint, useRevealed } from "./MasterPassword";

afterEach(cleanup);

/** A key pressed with Caps Lock on or off, as the browser reports it. */
function pressKey(capsLock: boolean, target: Document | Element | Window = window) {
  fireEvent.keyDown(target, { key: "a", modifierCapsLock: capsLock });
}

describe("CapsLockHint", () => {
  it("says nothing until a key says Caps Lock is on, then warns until it is off", () => {
    render(<CapsLockHint />);
    expect(screen.queryByRole("status")).toBeNull();

    pressKey(true);
    expect(screen.getByRole("status").textContent).toBe(" Caps Lock is on");

    pressKey(false);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("hears Caps Lock from a click too, and forgets it when the window loses the focus", () => {
    render(<CapsLockHint />);

    fireEvent.mouseDown(window, { modifierCapsLock: true });
    expect(screen.getByRole("status")).toBeTruthy();

    fireEvent.blur(window);
    expect(screen.queryByRole("status")).toBeNull();
  });
});

describe("useRevealed", () => {
  it("hides a revealed master password when the window loses the focus", () => {
    const { result } = renderHook(() => useRevealed());
    act(() => result.current[1](true));
    expect(result.current[0]).toBe(true);

    act(() => {
      fireEvent.blur(window);
    });

    expect(result.current[0]).toBe(false);
  });
});
