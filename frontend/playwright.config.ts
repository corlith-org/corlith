import { defineConfig, devices } from "@playwright/test";

const DESIGNER_SPECS = /design(-(cover|proofs|editor|parts|active|tools|inspector|small|starters|starting))?\.spec\.ts/;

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
    // What depends on the engine itself, and what the Page Designer's canvas rests on; all of its specs but `design.spec.ts` bring their own server.
    // Firefox without its own scrolling by the middle button, which takes the next click to end itself.
    { name: "webkit", testMatch: ["hydration.spec.ts", DESIGNER_SPECS], use: { ...devices["Desktop Safari"] } },
    { name: "firefox", testMatch: ["hydration.spec.ts", DESIGNER_SPECS], use: { ...devices["Desktop Firefox"], launchOptions: { firefoxUserPrefs: { "general.autoScroll": false } } } },
  ],
});
