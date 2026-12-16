import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  api: { renamePairing: vi.fn(async () => null) },
}));

const { RenamePairing } = await import("./RenamePairing");
const { api } = await import("@/api");

const laptop = { name: "keepassxc-1", shownName: "Laptop", created: null, lastUsed: null };
const phone = { name: "Phone", shownName: "Phone", created: null, lastUsed: null };

function rename(onDone = vi.fn()) {
  render(<RenamePairing vault={3} pairing={laptop} others={[laptop, phone]} onDone={onDone} />);
  return { field: screen.getByLabelText("New name for Laptop"), onDone };
}

beforeEach(() => vi.mocked(api.renamePairing).mockClear());
afterEach(cleanup);

describe("renaming a Pairing", () => {
  it("renames it by the name it was paired with, trimmed", async () => {
    const { field, onDone } = rename();

    fireEvent.change(field, { target: { value: " Office " } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(onDone).toHaveBeenCalledOnce());
    expect(api.renamePairing).toHaveBeenCalledWith(3, "keepassxc-1", "Office");
  });

  it("won't take another browser's name, and Escape gives up", () => {
    const { field, onDone } = rename();

    fireEvent.change(field, { target: { value: "Phone" } });
    expect(screen.getByRole("alert").textContent).toMatch(/already has a browser with this name/);
    expect(screen.getByRole("button", { name: "Save" }).hasAttribute("disabled")).toBe(true);
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.keyDown(field, { key: "Escape" });

    expect(api.renamePairing).not.toHaveBeenCalled();
    expect(onDone).toHaveBeenCalledOnce();
  });
});
