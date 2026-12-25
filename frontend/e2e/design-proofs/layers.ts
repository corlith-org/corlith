/**
 * Corlith's own stylesheet, a theme's token sheet and its stylesheet in cascade layers, three
 * ways (docs/design/page-designer.md, 4.3), for the comparison in `design-proofs.spec.ts`. Corlith's
 * is the built one and is served in its layers (`oneLayer`); the other two are made from it.
 */
export interface Sheets {
  app: string;
  tokens: string;
  theme: string;
}

/** `css` without its top-level `@layer corlith-protect` blocks, and those blocks. */
export function splitProtection(css: string): { protect: string; rest: string } {
  let protect = "";
  let rest = css;
  for (;;) {
    const start = rest.search(/@layer corlith-protect\s*\{/);
    if (start < 0) {
      return { protect, rest };
    }
    let depth = 0;
    let end = rest.indexOf("{", start);
    do {
      depth += rest[end] === "{" ? 1 : rest[end] === "}" ? -1 : 0;
      end += 1;
    } while (depth > 0 && end < rest.length);
    protect += rest.slice(start, end);
    rest = rest.slice(0, start) + rest.slice(end);
  }
}

/** What of `css` is in no block at all: statements, and what stands before each block. */
export function topLevel(css: string): string {
  let depth = 0;
  let out = "";
  for (const char of css) {
    if (char === "}") {
      depth -= 1;
    } else if (char === "{") {
      depth += 1;
    } else if (depth === 0) {
      out += char;
    }
  }
  return out;
}

/** `css` (as built) with nothing in a layer but the protections. */
export function withoutLook(css: string): string {
  const { protect, rest: layered } = splitProtection(css);
  let rest = layered.replace(/@layer corlith-protect,\s*corlith-look;/g, "");
  for (;;) {
    const start = rest.search(/@layer corlith-look\s*\{/);
    if (start < 0) {
      return protect + rest;
    }
    const open = rest.indexOf("{", start);
    let depth = 0;
    let end = open;
    do {
      depth += rest[end] === "{" ? 1 : rest[end] === "}" ? -1 : 0;
      end += 1;
    } while (depth > 0 && end < rest.length);
    rest = rest.slice(0, start) + rest.slice(open + 1, end - 1) + rest.slice(end);
  }
}

/** Nothing layered but the protections: as Corlith was before designs. */
export const today = ({ app, ...sheets }: Sheets): Sheets => ({ app: withoutLook(app), ...sheets });

/** Corlith's rules in one layer, the theme's in a second: every theme rule beats every one of Corlith's. */
export function twoLayers({ app, tokens, theme }: Sheets): Sheets {
  const { protect, rest } = splitProtection(withoutLook(app));
  return {
    app: `@layer corlith-protect,corlith-base,corlith-theme;${protect}@layer corlith-base{${rest}}`,
    tokens: `@layer corlith-theme{${tokens}}`,
    theme: `@layer corlith-theme{${theme}}`,
  };
}

/** Both in one layer, as served (`crates/corlith-theme/src/compile.rs`): among themselves they win and lose exactly as unlayered. */
export function oneLayer({ app, tokens, theme }: Sheets): Sheets {
  const layered = (css: string) => `@layer corlith-protect,corlith-look;@layer corlith-look{${css}}`;
  return { app, tokens: layered(tokens), theme: layered(theme) };
}
