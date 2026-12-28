import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

/** Port of the Vite dev server. The Rust server points `assets.dev_server_url` here. */
const DEV_PORT = 5173;
const DEV_ORIGIN = `http://localhost:${DEV_PORT}`;

/** Entry of the server-side render service (`vite build --ssr`). */
export const SSR_ENTRY = "src/ssr.tsx";

// The HTML shell is rendered by the Rust server, so there is no index.html: the single
// entry is `src/main.tsx`, and the server reads `public/build/.vite/manifest.json` to emit
// the script and stylesheet tags (or points at the dev server in development).
//
// `vite build --ssr` builds the render service instead (`src/ssr.tsx`) into `public/ssr`,
// outside the publicly served `public/build`. Every dependency is bundled (`noExternal`), so
// the render service runs on plain Node with no `node_modules` (see the Dockerfile).
export default defineConfig(({ isSsrBuild }) => ({
  plugins: [react()],
  base: "/build/",
  build: isSsrBuild
    ? {
        ssr: SSR_ENTRY,
        outDir: "../public/ssr",
        emptyOutDir: true,
        sourcemap: true,
        rolldownOptions: {
          input: SSR_ENTRY,
          output: { entryFileNames: "ssr.js" },
        },
      }
    : {
        manifest: true,
        outDir: "../public/build",
        emptyOutDir: true,
        sourcemap: true,
        rolldownOptions: {
          input: "src/main.tsx",
          // The entry names every chunk each page may ask for, and every visitor loads it: named
          // by their hash alone, they are more than a kilobyte smaller compressed. The build's
          // manifest says which source each one is.
          output: { chunkFileNames: "assets/[hash].js" },
        },
      },
  ssr: { noExternal: true },
  // Bundled dependencies (React) pick their production build at bundle time, not at runtime.
  define: isSsrBuild ? { "process.env.NODE_ENV": JSON.stringify("production") } : {},
  server: {
    port: DEV_PORT,
    strictPort: true,
    // Pages are served by the Rust server on another origin; asset URLs written by the dev
    // server (CSS `url()`, dynamic imports) must point back here, and the browser must be
    // allowed to fetch modules cross-origin.
    origin: DEV_ORIGIN,
    cors: { origin: [/^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/] },
    // The HMR client is loaded from this origin, so it connects back to it explicitly.
    ws: { host: "localhost", port: DEV_PORT, protocol: "ws" },
    // The Page Designer's table of properties is shared with the server's compiler.
    fs: { allow: [".", "../crates/corlith-design"] },
  },
}));
