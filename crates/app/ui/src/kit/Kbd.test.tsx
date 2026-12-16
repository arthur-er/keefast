import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { setChangedShortcuts } from "@/lib/shortcuts";

import { Kbd } from "./Kbd";

const caps = (container: HTMLElement) => [...container.querySelectorAll("kbd")].map((kbd) => kbd.textContent);

describe("Kbd", () => {
  afterEach(() => {
    act(() => setChangedShortcuts({}));
    cleanup();
  });

  it("shows a shortcut's keys by its name, following the keys the user gives it", () => {
    const { container } = render(<Kbd combo="copyPassword" />);
    expect(caps(container)).toEqual(["Ctrl", "C"]);
    act(() => setChangedShortcuts({ copyPassword: ["Alt F7"] }));
    expect(caps(container)).toEqual(["Alt", "F7"]);
    act(() => setChangedShortcuts({ copyPassword: [] }));
    expect(container.textContent).toBe("");
  });

  it("shows a combo written out as it is", () => {
    const { container } = render(<Kbd combo="Escape" />);
    expect(caps(container)).toEqual(["Esc"]);
  });
});
