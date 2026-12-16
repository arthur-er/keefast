import { beforeEach, describe, expect, it, vi } from "vitest";

// wxt's storage reaches the browser through `chrome`, read when its module loads.
const { fakeBrowser } = await vi.hoisted(async () => {
  const { fakeBrowser } = await import("wxt/testing/fake-browser");
  (globalThis as { chrome?: unknown }).chrome = fakeBrowser;
  return { fakeBrowser };
});

const { addSiteOnPick, autoSetMainOnPick, siteDefaults } = await import("../src/settings");

beforeEach(() => {
  fakeBrowser.reset();
});

describe("settings", () => {
  it("adds the site to an Entry picked from search unless the user turns it off", async () => {
    expect(await addSiteOnPick.getValue()).toBe(true);

    await addSiteOnPick.setValue(false);

    expect(await addSiteOnPick.getValue()).toBe(false);
  });

  it("remembers the first Entry picked as a site's Main Entry unless the user turns it off", async () => {
    expect(await autoSetMainOnPick.getValue()).toBe(true);

    await autoSetMainOnPick.setValue(false);

    expect(await autoSetMainOnPick.getValue()).toBe(false);
  });

  it("keeps each site's Main Entry on this machine only, as an Entry UUID by origin", async () => {
    expect(await siteDefaults.getValue()).toEqual({});

    await siteDefaults.setValue({ "https://example.com": "0011" });

    expect(await fakeBrowser.storage.local.get("siteDefaults")).toEqual({
      siteDefaults: { "https://example.com": "0011" },
    });
    expect(await fakeBrowser.storage.sync.get("siteDefaults")).toEqual({});
  });
});
