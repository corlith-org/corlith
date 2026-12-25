import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect } from "./support";

/**
 * What "accessible" means here (docs/guide/quality.md): WCAG 2.2 at level AA, as far as a program
 * can tell, at the size of a desktop and at 320 pixels (400% zoom), light and dark, with nothing
 * to scroll sideways for at 320.
 */
const STANDARD = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

export const DESKTOP = { width: 1280, height: 720 };
export const NARROW = { width: 320, height: 640 };

/** A way to look at a page. */
export interface View {
  size: { width: number; height: number };
  colorScheme: "light" | "dark";
}

export const VIEWS: readonly View[] = [
  { size: DESKTOP, colorScheme: "light" },
  { size: DESKTOP, colorScheme: "dark" },
  { size: NARROW, colorScheme: "light" },
];
/** Words of another length change what fits: the narrow view tells, and here it is the dark one. */
export const VIEWS_IN_FRENCH: readonly View[] = [
  { size: DESKTOP, colorScheme: "light" },
  { size: NARROW, colorScheme: "dark" },
];

/**
 * Authors' own markup is theirs, not the theme's (the text-formats spec saves hostile markup on
 * purpose, an image without `alt` among it). Its colours are the theme's (fourteenth review E11).
 */
export const FORMATTED = ".formatted-text";

interface Options {
  views?: readonly View[];
  /** Markup of an author, whose own it is: only its colours are looked at. */
  exclude?: string;
}

const lines = ({ violations }: Awaited<ReturnType<AxeBuilder["analyze"]>>) =>
  violations.map(({ id, help, nodes }) => `${id}: ${help} (${nodes.map((node) => node.target.join(" ")).join(", ")})`);

/** What violates the standard on the page as it is drawn now, one line each. */
async function violations(page: Page, exclude?: string): Promise<string[]> {
  const axe = new AxeBuilder({ page }).withTags(STANDARD);
  if (exclude === undefined) {
    return lines(await axe.analyze());
  }
  const colours = await new AxeBuilder({ page }).withRules(["color-contrast"]).analyze();
  return [...lines(await axe.exclude(exclude).analyze()), ...lines(colours)];
}

/**
 * What makes the page wider than the window: elements that stick out and are in nothing that
 * scrolls by itself (a table may, WCAG 1.4.10).
 */
async function sideways(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const width = document.documentElement.clientWidth;
    if (document.documentElement.scrollWidth <= width) {
      return [];
    }
    const scrolls = (element: Element | null): boolean =>
      element !== null && element !== document.body && (/auto|scroll|hidden|clip/.test(getComputedStyle(element).overflowX) || scrolls(element.parentElement));
    const out = [...document.body.querySelectorAll("*")].filter((element) => {
      const box = element.getBoundingClientRect();
      return box.width > 0 && box.right > width + 1 && !scrolls(element.parentElement);
    });
    return out.slice(0, 5).map((element) => `wider than the window: ${element.tagName.toLowerCase()}.${element.className} (${String(Math.round(element.getBoundingClientRect().right))} px)`);
  });
}

/** Check the page as it is now, state and all, in each of `views`, and leave it as it was. */
export async function expectAccessible(page: Page, what: string, { views = VIEWS, exclude }: Options = {}): Promise<void> {
  const before = page.viewportSize();
  for (const { size, colorScheme } of views) {
    await page.setViewportSize(size);
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    const found = await violations(page, exclude);
    if (size.width === NARROW.width) {
      found.push(...(await sideways(page)));
    }
    expect.soft(found, `${what}, ${colorScheme}, ${String(size.width)} pixels wide`).toEqual([]);
  }
  await page.emulateMedia({ colorScheme: null, reducedMotion: null });
  if (before !== null) {
    await page.setViewportSize(before);
  }
}

/** The page component the server answered this document with. */
export async function component(page: Page): Promise<string> {
  const data = await page.locator('script[data-page="app"]').textContent();
  return (JSON.parse(data ?? "{}") as { component?: string }).component ?? "";
}
