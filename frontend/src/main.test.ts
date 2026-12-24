import { afterEach, beforeEach, expect, it, vi } from "vitest";

const boot = vi.hoisted(() => vi.fn(() => Promise.resolve()));
vi.mock("./app", () => ({ boot }));

beforeEach(() => {
  vi.resetModules();
  boot.mockClear();
  const waiting = document.createElement("p");
  waiting.className = "page-waiting";
  document.body.replaceChildren(waiting);
});

afterEach(() => {
  document.body.replaceChildren();
});

const isShownNow = () => document.querySelector(".page-waiting")?.classList.contains("page-waiting--now");

it("boots the app on load", async () => {
  await import("./main");
  expect(boot).toHaveBeenCalledTimes(1);
  expect(isShownNow()).toBe(false);
});

/** Sixtieth review BA7: a page that nothing was drawn on says so instead of staying blank. */
it("shows what the server wrote for that when the app cannot start", async () => {
  const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
  boot.mockRejectedValueOnce(new TypeError("Failed to fetch"));
  await import("./main");
  await vi.waitFor(() => {
    expect(isShownNow()).toBe(true);
  });
  expect(logged).toHaveBeenCalled();
  logged.mockRestore();
});
