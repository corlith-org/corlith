/**
 * The demo of the Page Designer that needs no account: the designer and its answers, all in the
 * browser, built into a folder of static files (`public/demo`). The folder works at any address
 * that ends in a slash, so every address in it is relative.
 */
import { resolve } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { demoPlugin } from "./src/design/demo/plugin.ts";

const FRONTEND = import.meta.dirname;

export default defineConfig({
  root: resolve(FRONTEND, "src/design/demo"),
  base: "./",
  publicDir: false,
  plugins: [react(), demoPlugin()],
  build: {
    outDir: resolve(FRONTEND, "../public/demo"),
    emptyOutDir: true,
    sourcemap: false,
    // The policy allows no inline script, and no font from a `data:` address.
    modulePreload: { polyfill: false },
    assetsInlineLimit: 0,
  },
  // As `vite.config.ts`: the designer's table of properties is shared with the server's compiler.
  server: { fs: { allow: [FRONTEND, resolve(FRONTEND, "../crates/corlith-design")] } },
});
