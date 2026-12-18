import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { GeneratorOptions } from "@/bindings";

const SAVED: GeneratorOptions = {
  mode: "characters",
  characters: { length: 20, lowercase: true, uppercase: true, digits: true, symbols: true, excludeLookalikes: false, exclude: "" },
  passphrase: { words: 6, separator: "-", capitalize: false, digit: false },
};

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => String(error),
  api: {
    getSettings: vi.fn(async () => ({ generator: SAVED })),
    generatorLimits: vi.fn(async () => ({ maxLength: 256, maxWords: 40, symbols: "!#", lookalikes: "0O1l" })),
    generatePassword: vi.fn(async () => ({ password: "Gen3rated!", strength: null })),
    setGeneratorSettings: vi.fn(async () => null),
    rememberGenerated: vi.fn(async () => null),
    recentPasswords: vi.fn(async () => [{ password: "Earlier-1", secondsAgo: 90 }]),
  },
}));
vi.mock("@/screens/vault-browser/actions", () => ({ copyValue: vi.fn(async () => true) }));

const { api } = await import("@/api");
const { copyValue } = await import("@/screens/vault-browser/actions");
const { Generator } = await import("./GeneratorPopover");

async function showGenerator(onUse = vi.fn()) {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Generator focusRef={createRef<HTMLDivElement>()} onUse={onUse} />
    </QueryClientProvider>,
  );
  await waitFor(() => expect(screen.getByRole("button", { name: "Copy" })).toHaveProperty("disabled", false));
  return onUse;
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("the password generator", () => {
  it("generates with a preset for this password only, until saved as the defaults", async () => {
    await showGenerator();

    fireEvent.click(screen.getByRole("button", { name: "PIN" }));
    await waitFor(() => expect(vi.mocked(api.generatePassword).mock.calls.at(-1)![0]?.characters).toMatchObject({ length: 6, digits: true, lowercase: false, uppercase: false, symbols: false }));
    expect(api.setGeneratorSettings).not.toHaveBeenCalled();

    await act(async () => fireEvent.click(await screen.findByRole("button", { name: /Save as default/ })));
    expect(api.setGeneratorSettings).toHaveBeenCalledOnce();
    expect(vi.mocked(api.setGeneratorSettings).mock.calls[0]![0].characters.length).toBe(6);
  });

  it("copies a password as sensitive and remembers it under Recent", async () => {
    await showGenerator();

    fireEvent.click(screen.getByRole("button", { name: "Copy" }));

    expect(api.rememberGenerated).toHaveBeenCalledWith("Gen3rated!");
    expect(copyValue).toHaveBeenCalledWith("Gen3rated!", "Password", true);
  });

  it("lists the passwords given earlier, to use again", async () => {
    const onUse = await showGenerator();

    fireEvent.click(screen.getByRole("button", { name: /Recent/ }));
    await screen.findByText("Earlier-1");
    fireEvent.click(screen.getByRole("button", { name: "Use" }));

    expect(onUse).toHaveBeenCalledWith("Earlier-1");
  });
});
