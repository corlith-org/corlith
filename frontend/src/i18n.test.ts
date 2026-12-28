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

  // Only some pages are sent these (`ADMIN_PAGE_PREFIXES` and `PUBLIC_PAGE_PREFIXES` in
  // `corlith-i18n`; which pages get them, `wants_whole` in `corlith-kernel`).
  describe("of some pages alone", () => {
    const path = (file: string) => relative(SRC, file).replaceAll("\\", "/");
    const reached = (file: string) =>
      [...(TEXT.get(file) ?? "").matchAll(/(?:\bfrom|\bimport|\bimport\()\s*["'](\.[^"']+)["']/g)].flatMap((match) => {
        const base = resolve(dirname(file), match[1] ?? "");
        return [base, `${base}.ts`, `${base}.tsx`, join(base, "index.ts"), join(base, "index.tsx")].filter((candidate) => TEXT.has(candidate));
      });
    /** `files` and all that imports them, however indirectly. */
    const users = (files: string[]) => {
      const seen = new Set(files);
      for (const file of seen) {
        FILES.filter((other) => reached(other).includes(file)).forEach((other) => seen.add(other));
      }
      return [...seen].map(path);
    };
    const rust = readFileSync(join(SRC, "../../crates/corlith-i18n/src/compile.rs"), "utf8");
    const listed = (name: string) => {
      const body = new RegExp(`${name}: &\\[&str\\] =\\s*&\\[([^\\]]*)\\]`).exec(rust)?.[1] ?? "";
      return [...body.matchAll(/"([^"]+)"|DESIGNER_PREFIX/g)].map((match) => match[1] ?? "admin-design-").sort();
    };
    const SECURITY = /^pages\/(?:Auth|Admin\/Account)\/Security\.tsx$/;
    // The pages that may show each.
    const ADMIN: Record<string, RegExp> = {
      "admin-content-share-": /^pages\/Admin\/Content\/ShareLinks\.tsx$/,
      "admin-design-": /^pages\/Admin\/Design\//,
      "admin-listings-groups-": /^pages\/Admin\/Listings\/Form\.tsx$/,
      "admin-renditions-": /^pages\/Admin\/Media\/Renditions?\.tsx$/,
      "auth-previews-": SECURITY,
      "auth-security-": SECURITY,
      "auth-sessions-": SECURITY,
    };
    // On the site; the administration's pages have `auth-second-step-` with the rest.
    const PUBLIC: Record<string, RegExp> = {
      "auth-previews-": SECURITY,
      "auth-second-step-": SECURITY,
      "auth-security-": SECURITY,
      "auth-sessions-": SECURITY,
    };

    it("are the lists the server leaves out", () => {
      expect(listed("ADMIN_PAGE_PREFIXES")).toEqual(Object.keys(ADMIN).sort());
      expect(listed("PUBLIC_PAGE_PREFIXES")).toEqual(Object.keys(PUBLIC).sort());
    });

    it.each(Object.entries(ADMIN))("%s are named by their pages alone", (prefix, pages) => {
      const holders = FILES.filter((file) => (TEXT.get(file) ?? "").includes(prefix));
      expect(holders).not.toEqual([]);
      // The designer's own files are imported among themselves and by its pages.
      const own = prefix === "admin-design-" ? /^design\// : null;
      expect(users(holders).filter((file) => (file.startsWith("pages/") || file.startsWith("layouts/")) && !pages.test(file))).toEqual([]);
      if (own !== null) {
        const others = FILES.filter((file) => !own.test(path(file)) && !pages.test(path(file)));
        expect(others.filter((file) => (TEXT.get(file) ?? "").includes(prefix)).map(path)).toEqual([]);
        expect(others.filter((file) => reached(file).some((used) => own.test(path(used)))).map(path)).toEqual([]);
      }
    });

    it.each(Object.entries(PUBLIC))("%s are on no other page of the site", (prefix, pages) => {
      const shown = publicFiles();
      const holders = [...shown].filter((file) => (TEXT.get(file) ?? "").includes(prefix));
      expect(holders).not.toEqual([]);
      expect(users(holders).filter((file) => /^(?:pages\/(?:Auth|Site)\/|pages\/Error|layouts\/(?:Site|Auth))/.test(file) && !pages.test(file))).toEqual([]);
    });
  });

  it("are never built at run time", () => {
    expect(FILES.filter((file) => DYNAMIC.test(TEXT.get(file) ?? "")).map((file) => relative(SRC, file))).toEqual([]);
  });

  it("are found in calls and tables", () => {
    expect(idsIn(`t("a-b"); messages.format('c'); messageId("d-1"); t(x); format("Not")`)).toEqual(["a-b", "c", "d-1"]);
  });
});
