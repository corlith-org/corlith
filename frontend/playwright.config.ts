import { defineConfig, devices } from "@playwright/test";

/**
 * Browser end-to-end tests against a running server (the full stack, not a mock).
 * Base URL: `E2E_BASE_URL`, default http://127.0.0.1:8080.
 */
export default defineConfig({
  testDir: "./e2e",
  // Specs share one database and build on each other's data; run them in order.
  fullyParallel: false,
  workers: 1,
  forbidOnly: Boolean(process.env.CI),
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }], ["./e2e/failure-names.ts"]] : "list",
  use: {
    baseURL: process.env.E2E_BASE_URL ?? "http://127.0.0.1:8080",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [
    { name: "chromium", use: { ...devices["Desktop Chrome"] } },
    // What depends on the engine itself.
    { name: "webkit", use: { ...devices["Desktop Safari"] }, testMatch: "hydration.spec.ts" },
    { name: "firefox", use: { ...devices["Desktop Firefox"] }, testMatch: "hydration.spec.ts" },
  ],
});
