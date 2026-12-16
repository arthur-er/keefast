import { describe, expect, it, vi } from "vitest";
import { type KeyboardCommandDeps, handleKeyboardCommand, isKeyboardCommand } from "../src/commands";

function deps(overrides: Partial<KeyboardCommandDeps> = {}) {
  return {
    companion: { shortcut: vi.fn(async () => "choose" as const) },
    status: vi.fn(async () => "paired" as const),
    openPalette: vi.fn(async () => true),
    openPopup: vi.fn(async () => {}),
    ...overrides,
  };
}

describe("keyboard commands", () => {
  it("knows only its own commands, not the fill shortcut", () => {
    expect(isKeyboardCommand("open-palette")).toBe(true);
    expect(isKeyboardCommand("fill")).toBe(false);
    expect(isKeyboardCommand("toString")).toBe(false);
  });

  it("opens the palette for the Entries without filling, even when the site has one", async () => {
    const d = deps();

    await handleKeyboardCommand("open-palette", 1, d);

    expect(d.openPalette).toHaveBeenCalledWith(1, "entries", undefined);
    expect(d.companion.shortcut).not.toHaveBeenCalled();
  });

  it("fills the TOTP code of the site's only or Main Entry, else opens the palette for it", async () => {
    const filled = deps({ companion: { shortcut: vi.fn(async () => "filled" as const) } });
    await handleKeyboardCommand("fill-totp", 1, filled);
    expect(filled.companion.shortcut).toHaveBeenCalledWith(1, "totp");
    expect(filled.openPalette).not.toHaveBeenCalled();

    const choose = deps();
    await handleKeyboardCommand("fill-totp", 1, choose);
    expect(choose.openPalette).toHaveBeenCalledWith(1, "entries", { fillPart: "totp" });
  });

  it("opens the generator and the Cards in the palette, never filling a Card unpicked", async () => {
    const d = deps();

    await handleKeyboardCommand("generate-password", 1, d);
    await handleKeyboardCommand("fill-card", 1, d);

    expect(d.openPalette).toHaveBeenNthCalledWith(1, 1, "generate", undefined);
    expect(d.openPalette).toHaveBeenNthCalledWith(2, 1, "payment", undefined);
  });

  it("shows the popup when keefast isn't ready, or the page can't be filled", async () => {
    const locked = deps({ status: vi.fn(async () => "locked" as const) });
    await handleKeyboardCommand("open-palette", 1, locked);
    expect(locked.openPopup).toHaveBeenCalledTimes(1);
    expect(locked.openPalette).not.toHaveBeenCalled();

    const unfillable = deps({ openPalette: vi.fn(async () => false) });
    await handleKeyboardCommand("fill-card", 1, unfillable);
    expect(unfillable.openPopup).toHaveBeenCalledTimes(1);
  });
});
