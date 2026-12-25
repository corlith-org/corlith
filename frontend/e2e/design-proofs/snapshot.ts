/** How a page looks to the browser: the computed style of every element and of what is drawn before and after it. */
import type { Page } from "@playwright/test";

export type Look = Record<string, Record<string, string>>;

export function lookOf(page: Page, only?: string): Promise<Look> {
  return page.evaluate((selector) => {
    const looks: Record<string, Record<string, string>> = {};
    const all = selector === undefined ? [document.documentElement, ...document.documentElement.querySelectorAll("body, body *")] : [...document.querySelectorAll(selector)];
    all.forEach((element, index) => {
      for (const pseudo of ["", "::before", "::after", "::marker"]) {
        const style = getComputedStyle(element, pseudo === "" ? null : pseudo);
        if (pseudo !== "" && pseudo !== "::marker" && ["none", "normal"].includes(style.content)) {
          continue;
        }
        const values: Record<string, string> = {};
        for (const name of style) {
          values[name] = style.getPropertyValue(name);
        }
        looks[`${index} ${element.tagName.toLowerCase()}.${element.className}${pseudo}`] = values;
      }
    });
    return looks;
  }, only);
}

/** What differs, as `element: property: before -> after`. */
export function differences(before: Look, after: Look): string[] {
  const found = Object.keys(after).filter((key) => !(key in before)).map((key) => `${key}: only after`);
  for (const [element, values] of Object.entries(before)) {
    const other = after[element];
    if (other === undefined) {
      found.push(`${element}: only before`);
      continue;
    }
    for (const [name, value] of Object.entries(values)) {
      if (other[name] !== value) {
        found.push(`${element}: ${name}: ${value} -> ${other[name] ?? "none"}`);
      }
    }
  }
  return found;
}
