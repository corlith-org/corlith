import { afterEach, expect, it, vi } from "vitest";
import { whenResized } from "./resized";

afterEach(() => {
  vi.unstubAllGlobals();
});

/** A browser whose sizes and frames come when they are asked for. */
function browser() {
  let sized: () => void = () => undefined;
  const frames = new Map<number, () => void>();
  const disconnect = vi.fn();
  vi.stubGlobal("ResizeObserver", class {
    constructor(told: () => void) { sized = told; }
    observe = vi.fn();
    disconnect = disconnect;
  });
  vi.stubGlobal("requestAnimationFrame", (told: () => void) => { frames.set(frames.size + 1, told); return frames.size; });
  vi.stubGlobal("cancelAnimationFrame", (frame: number) => { frames.delete(frame); });
  return {
    size: () => { sized(); },
    frame: () => { const now = [...frames.values()]; frames.clear(); now.forEach((told) => { told(); }); },
    disconnect,
  };
}

it("tells of a size once, in the frame after", () => {
  const page = browser();
  const told = vi.fn();
  whenResized(document.body, told);
  page.size();
  page.size();
  expect(told).not.toHaveBeenCalled();
  page.frame();
  expect(told).toHaveBeenCalledTimes(1);
  page.size();
  page.frame();
  expect(told).toHaveBeenCalledTimes(2);
});

it("tells nothing after its end", () => {
  const page = browser();
  const told = vi.fn();
  const end = whenResized(document.body, told);
  page.size();
  end();
  page.frame();
  expect(told).not.toHaveBeenCalled();
  expect(page.disconnect).toHaveBeenCalledTimes(1);
});

it("does without in a browser that cannot tell", () => {
  vi.stubGlobal("ResizeObserver", undefined);
  expect(() => { whenResized(document.body, () => undefined)(); }).not.toThrow();
});
