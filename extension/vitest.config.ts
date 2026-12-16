// The extension's pages import from `src` as `@/…`, an alias WXT gives its own builds: the
// tests of the popup and the command palette need it too.
import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

export default defineConfig({
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
});
