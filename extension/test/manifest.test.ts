import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { UserManifest } from "wxt";
import config from "../wxt.config";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");

/** The extension ID Chromium derives from a manifest's public key. */
function extensionId(key: string): string {
  const hash = createHash("sha256").update(Buffer.from(key, "base64")).digest("hex");
  return [...hash.slice(0, 32)].map((digit) => "abcdefghijklmnop"[parseInt(digit, 16)]).join("");
}

/** The manifest as `wxt build` writes it for `browser`, before WXT adds the entrypoints. */
async function manifestFor(browser: "chrome" | "firefox"): Promise<UserManifest> {
  const { manifest } = config;
  if (typeof manifest !== "function") throw new Error("the manifest differs by browser");
  return manifest({ browser, command: "build", manifestVersion: 3, mode: "production" });
}

describe.each(["chrome", "firefox"] as const)("the %s manifest", (browser) => {
  it("injects nothing into pages by itself", async () => {
    const manifest = await manifestFor(browser);

    expect(manifest.content_scripts).toBeUndefined();
    expect(manifest.host_permissions).toBeUndefined();
  });

  it("runs in every page only once the user allows it", async () => {
    const manifest = await manifestFor(browser);

    expect(manifest.optional_host_permissions).toEqual(["<all_urls>"]);
  });

  it("declares its other keyboard commands with no key, for the user to bind", async () => {
    const { commands } = await manifestFor(browser);

    expect(commands?.fill?.suggested_key).toEqual({ default: "Alt+Shift+K" });
    for (const name of ["open-palette", "fill-totp", "generate-password", "fill-card"]) {
      expect(commands?.[name]?.description, name).toBeTypeOf("string");
      expect(commands?.[name], name).not.toHaveProperty("suggested_key");
    }
  });

  it("adds its context menu items without a host permission", async () => {
    const manifest = await manifestFor(browser);

    expect(manifest.permissions).toEqual([
      "activeTab",
      "contextMenus",
      "nativeMessaging",
      "scripting",
      "storage",
    ]);
  });
});

describe("manifest", () => {
  it("lets Chromium start keefast's native host", async () => {
    const manifest = await manifestFor("chrome");
    const hosts = read("../../crates/workspace/src/browser_hosts.rs");

    expect(manifest.browser_specific_settings).toBeUndefined();
    expect(hosts).toContain(`"chrome-extension://${extensionId(manifest.key!)}/"`);
  });

  it("lets Firefox start keefast's native host, with none of Chromium's keys", async () => {
    const manifest = await manifestFor("firefox");
    const hosts = read("../../crates/workspace/src/browser_hosts.rs");
    const id = manifest.browser_specific_settings?.gecko?.id;

    expect(manifest.key).toBeUndefined();
    expect(manifest.minimum_chrome_version).toBeUndefined();
    expect(id).toBeTypeOf("string");
    expect(hosts).toContain(`"${id}"`);
  });

  it("asks Firefox and Chromium for the same permissions", async () => {
    const { key, minimum_chrome_version, ...chrome } = await manifestFor("chrome");
    const { browser_specific_settings, ...firefox } = await manifestFor("firefox");

    expect(firefox).toEqual(chrome);
  });
});
