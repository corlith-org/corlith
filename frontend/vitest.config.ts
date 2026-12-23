import { defineConfig, mergeConfig } from "vitest/config";
import viteConfig from "./vite.config.ts";

// Datetime inputs convert between UTC and local time; pin the zone so tests are stable.
process.env.TZ = "UTC";

export default mergeConfig(
  viteConfig({ command: "serve", mode: "test", isSsrBuild: false }),
  defineConfig({
    test: {
      environment: "jsdom",
      setupFiles: ["src/test/setup.ts"],
      include: ["src/**/*.test.{ts,tsx}"],
      restoreMocks: true,
      // The longest forms take seconds of typing on a busy machine; 5 s was too little there.
      testTimeout: 20_000,
      coverage: {
        provider: "v8",
        include: ["src/**/*.{ts,tsx}"],
        exclude: [
          "src/**/*.test.{ts,tsx}",
          "src/test/**",
          // Type-only modules: no runtime code to cover.
          "src/types/**",
        ],
        reporter: ["text-summary", "text", "html"],
        thresholds: {
          lines: 90,
          branches: 90,
          functions: 90,
          statements: 90,
        },
      },
    },
  }),
);
