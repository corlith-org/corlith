import { expect, it, vi } from "vitest";

const boot = vi.hoisted(() => vi.fn(() => Promise.resolve()));
vi.mock("./app", () => ({ boot }));

it("boots the app on load", async () => {
  await import("./main");
  expect(boot).toHaveBeenCalledTimes(1);
});
