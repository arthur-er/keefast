import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { dismissCountdownToast, dismissToast, toast, Toaster } from "./Toast";

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-12-16T12:00:00Z"));
  dismissToast();
});

afterEach(() => {
  dismissToast();
  cleanup();
  vi.useRealTimers();
});

describe("A toast counting down to the clipboard clearing", () => {
  it("ticks down every second and stays up, its bar running, until the countdown ends", () => {
    const { container } = render(<Toaster />);

    act(() => {
      toast("Password copied", { icon: "clipboard", seconds: 30 });
    });

    expect(screen.getByText("Password copied")).toBeTruthy();
    expect(screen.getByText("30s")).toBeTruthy();
    const bar = container.querySelector(".toast-bar") as HTMLElement | null;
    expect(bar?.style.animationDuration).toBe("30s");

    // Must not vanish after 4s as the old cap did.
    act(() => {
      vi.advanceTimersByTime(5000);
    });
    expect(screen.getByText("25s")).toBeTruthy();

    act(() => {
      vi.advanceTimersByTime(24_000);
    });
    expect(screen.getByText("1s")).toBeTruthy();

    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("counts down afresh when a newer copy replaces it", () => {
    render(<Toaster />);

    act(() => {
      toast("Username copied", { icon: "clipboard", seconds: 20 });
    });
    act(() => {
      vi.advanceTimersByTime(8000);
    });
    expect(screen.getByText("12s")).toBeTruthy();

    act(() => {
      toast("Password copied", { icon: "clipboard", seconds: 30 });
    });
    expect(screen.getByText("Password copied")).toBeTruthy();
    expect(screen.getByText("30s")).toBeTruthy();
  });

  it("goes away when the clipboard is cleared, leaving other toasts up", () => {
    render(<Toaster />);

    act(() => {
      toast("Password copied", { icon: "clipboard", seconds: 30 });
    });
    expect(screen.getByText("30s")).toBeTruthy();

    act(() => {
      dismissCountdownToast();
    });
    expect(screen.queryByRole("status")).toBeNull();

    act(() => {
      toast("Clipboard cleared", { icon: "check" });
    });
    expect(screen.getByText("Clipboard cleared")).toBeTruthy();

    act(() => {
      dismissCountdownToast();
    });
    expect(screen.getByText("Clipboard cleared")).toBeTruthy();
  });
});

describe("A toast with an action, as Undo after a delete", () => {
  it("offers the action, which hides the toast and runs once", () => {
    const undo = vi.fn();
    render(<Toaster />);

    act(() => {
      toast("Moved to the Recycle Bin", { action: { label: "Undo", run: undo } });
    });
    act(() => {
      screen.getByRole("button", { name: "Undo" }).click();
    });

    expect(undo).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("stays up longer than a plain toast, so there is time to reach for it", () => {
    render(<Toaster />);

    act(() => {
      toast("Moved to the Recycle Bin", { action: { label: "Undo", run: () => {} } });
    });
    act(() => {
      vi.advanceTimersByTime(5000);
    });
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();

    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("is not hidden when the clipboard is cleared", () => {
    render(<Toaster />);

    act(() => {
      toast("Moved to the Recycle Bin", { action: { label: "Undo", run: () => {} } });
    });
    act(() => {
      dismissCountdownToast();
    });

    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
  });
});
