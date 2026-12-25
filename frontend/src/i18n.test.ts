/**
 * Every message id the frontend uses is in the English catalogue, and every id a public page
 * uses is in the public catalogue (the one public pages are sent). Ids are written as literals
 * in `t("…")`, `.format("…")` or `messageId("…")`, never built at run time.
 */
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { ENGLISH, ENGLISH_PUBLIC } from "./test/messages";

const SRC = resolve(import.meta.dirname);

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      return entry.name === "test" ? [] : sources(path);
    }
    return /\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name) && !entry.name.endsWith(".d.ts") ? [path] : [];
  });
}

const FILES = sources(SRC);
const TEXT = new Map(FILES.map((file) => [file, readFileSync(file, "utf8")]));

const USED = /(?:\bt|\.format|\bmessageId)\(\s*["']([a-z][a-z0-9-]*)["']/g;
const DYNAMIC = /(?:\bt|\bmessageId)\(\s*`/;

/** The ids `file` uses. */
export function idsIn(text: string): string[] {
  return [...text.matchAll(USED)].map((match) => match[1] ?? "");
}

/** The files `file` imports statically (relative imports only). */
function imports(file: string): string[] {
  const text = TEXT.get(file) ?? "";
  return [...text.matchAll(/^import[^"']*["'](\.[^"']+)["']/gm)].flatMap((match) => {
    const base = resolve(dirname(file), match[1] ?? "");
    return [base, `${base}.ts`, `${base}.tsx`, join(base, "index.ts")].filter((candidate) => TEXT.has(candidate));
  });
}

/**
 * Files that render on public and sign-in pages: the public pages and layouts and what they
 * import. (The app root and the layout chooser import the admin layout too, which only admin
 * pages render, so they are roots whose imports are not followed.)
 */
function publicFiles(): Set<string> {
  const roots = FILES.filter((file) => {
    const path = relative(SRC, file).replaceAll("\\", "/");
    return (
      (path.startsWith("pages/Auth/") || path.startsWith("pages/Site/") || path === "pages/Error.tsx" || path === "layouts/SiteLayout.tsx" || path === "layouts/AuthLayout.tsx") &&
      path !== "pages/Site/Preview.tsx"
    );
  });
  const seen = new Set<string>(["app.tsx", "render.tsx"].map((name) => join(SRC, name)));
  const queue = [...roots];
  while (queue.length > 0) {
    const file = queue.pop() ?? "";
    if (seen.has(file)) {
      continue;
    }
    seen.add(file);
    queue.push(...imports(file));
  }
  return seen;
}

describe("message ids", () => {
  it("are in the English catalogue", () => {
    const missing = FILES.flatMap((file) =>
      idsIn(TEXT.get(file) ?? "")
        .filter((id) => !ENGLISH.has(id))
        .map((id) => `${relative(SRC, file)}: ${id}`),
    );
    expect(missing).toEqual([]);
  });

  it("of public pages are in the public catalogue", () => {
    const missing = [...publicFiles()].flatMap((file) =>
      idsIn(TEXT.get(file) ?? "")
        .filter((id) => !ENGLISH_PUBLIC.has(id))
        .map((id) => `${relative(SRC, file)}: ${id}`),
    );
    expect(missing).toEqual([]);
  });

  // Only the designer's pages are sent these (`DESIGNER_PREFIX` in `corlith-i18n`).
  it("of the page designer are named by the page designer alone", () => {
    const designers = (path: string) => /^(?:design|pages\/Admin\/Design)\//.test(path);
    const path = (file: string) => relative(SRC, file).replaceAll("\\", "/");
    const reached = (file: string) =>
      [...(TEXT.get(file) ?? "").matchAll(/(?:\bfrom|\bimport|\bimport\()\s*["'](\.[^"']+)["']/g)].map((match) => path(resolve(dirname(file), match[1] ?? "")));
    expect(FILES.some((file) => designers(path(file)) && (TEXT.get(file) ?? "").includes("admin-design-"))).toBe(true);
    const others = FILES.filter((file) => !designers(path(file)));
    expect(others.filter((file) => (TEXT.get(file) ?? "").includes("admin-design-")).map(path)).toEqual([]);
    expect(others.filter((file) => reached(file).some(designers)).map(path)).toEqual([]);
  });

  it("are never built at run time", () => {
    expect(FILES.filter((file) => DYNAMIC.test(TEXT.get(file) ?? "")).map((file) => relative(SRC, file))).toEqual([]);
  });

  it("are found in calls and tables", () => {
    expect(idsIn(`t("a-b"); messages.format('c'); messageId("d-1"); t(x); format("Not")`)).toEqual(["a-b", "c", "d-1"]);
  });
});
