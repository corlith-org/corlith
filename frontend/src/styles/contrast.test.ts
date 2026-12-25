/**
 * The contrast of the built-in colours, light and dark. The browser suite measures text; the edge
 * of a field and the ring around what has the focus are measured nowhere else (WCAG 2.2, 1.4.11).
 */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { contrast } from "../lib/theme";

const [light = "", dark = ""] = readFileSync("src/styles/tokens.css", "utf8").split("prefers-color-scheme: dark");

function colours(css: string): Record<string, string> {
  return Object.fromEntries([...css.matchAll(/--color-([\w-]+): (#[0-9a-f]{6})/g)].map((match) => [match[1] ?? "", match[2] ?? ""]));
}

const TEXT = [
  ...["bg", "surface"].flatMap((under) => ["text", "muted", "link", "danger-fg", "success-fg"].map((on) => [on, under] as const)),
  ["on-primary", "primary"],
  ["on-danger", "danger"],
  ...["success", "info", "warning", "danger"].map((tone) => [`${tone}-fg`, `${tone}-bg`] as const),
] as const;
const SHAPES = ["bg", "surface"].flatMap((under) => ["control", "focus"].map((on) => [on, under] as const));

describe.each([
  ["light", colours(light)],
  ["dark", colours(dark)],
])("the built-in colours, %s", (_, colour) => {
  const measured = ([on, under]: readonly [string, string]) => contrast(colour[on] ?? "", colour[under] ?? "") ?? 0;

  it.each(TEXT)("%s on %s can be read", (on, under) => {
    expect(measured([on, under])).toBeGreaterThanOrEqual(4.5);
  });

  it.each(SHAPES)("%s on %s can be seen", (on, under) => {
    expect(measured([on, under])).toBeGreaterThanOrEqual(3);
  });
});
