import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Confirm } from "./Overlays";
import type { ConfirmOverlay } from "./state";

afterEach(cleanup);

const overlay = (changes: Partial<ConfirmOverlay>): ConfirmOverlay => ({
  kind: "confirm",
  title: "Remove “IBAN”?",
  description: "Its data stays in your Vaults.",
  confirmLabel: "Remove",
  onConfirm: vi.fn(),
  ...changes,
});

describe("a confirmation", () => {
  it("starts on Cancel when what it confirms can't be undone", () => {
    const confirming = overlay({ danger: true, cancelLabel: "Keep editing" });
    render(<Confirm overlay={confirming} onClose={() => {}} onOpenChange={() => {}} />);

    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Keep editing" }));
    expect(confirming.onConfirm).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(confirming.onConfirm).toHaveBeenCalledTimes(1);
  });

  it("starts on its action otherwise", () => {
    render(<Confirm overlay={overlay({})} onClose={() => {}} onOpenChange={() => {}} />);

    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Remove" }));
    expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
  });
});
