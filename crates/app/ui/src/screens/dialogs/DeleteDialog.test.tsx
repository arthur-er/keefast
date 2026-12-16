import { cleanup, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/api", () => ({
  api: {
    deleteEntry: vi.fn(() => new Promise(() => {})),
    getEntry: () => new Promise(() => {}),
    listGroups: () => new Promise(() => {}),
    getWorkspace: () => new Promise(() => {}),
  },
  errorMessage: String,
}));

const { DeleteDialog } = await import("./DeleteDialog");
const { api } = await import("@/api");

afterEach(cleanup);

describe("deleting for good", () => {
  it("starts on Cancel, so neither Enter nor Escape deletes", () => {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <DeleteDialog overlay={{ kind: "delete", vault: 0, item: { kind: "entry", entry: "e1" } }} onClose={() => {}} />
      </QueryClientProvider>,
    );
    const remove = screen.getByRole("button", { name: /Delete for good/ });

    expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Cancel/ }));
    expect(document.activeElement).not.toBe(remove);
    // No key is shown on it, as none presses it.
    expect(remove.querySelector("kbd")).toBeNull();
    expect(api.deleteEntry).not.toHaveBeenCalled();
  });
});
