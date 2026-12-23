import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

// Read as text: the test environment does not load stylesheets.
const css = readFileSync(resolve(process.cwd(), "src/styles/app.css"), "utf8");

/** The text of every `@layer corlith-protect { … }` block, braces balanced. */
function protectLayers(text: string): string[] {
  const blocks: string[] = [];
  let at = text.indexOf("@layer corlith-protect");
  while (at !== -1) {
    const open = text.indexOf("{", at);
    let depth = 0;
    let end = open;
    for (; end < text.length; end += 1) {
      if (text[end] === "{") {
        depth += 1;
      } else if (text[end] === "}") {
        depth -= 1;
        if (depth === 0) {
          break;
        }
      }
    }
    blocks.push(text.slice(open, end + 1));
    at = text.indexOf("@layer corlith-protect", end);
  }
  return blocks;
}

describe("Corlith's accessibility protections (thirteenth review D8)", () => {
  const layered = protectLayers(css).join("\n");

  it("keep the focus ring in a cascade layer no theme rule can beat, offset included", () => {
    expect(layered).toMatch(/\.corlith-site :focus-visible\s*\{[^}]*outline: 3px solid [^;]*!important;/);
    expect(layered).toMatch(/\.corlith-site :focus-visible\s*\{[^}]*outline-offset: 2px !important;/);
    // No protective rule is left outside the layer, where order and specificity would decide.
    const outside = protectLayers(css).reduce((text, block) => text.replace(block, ""), css);
    expect(outside).not.toMatch(/\.corlith-site :focus-visible/);
    expect(outside).not.toMatch(/\.corlith-site \*/);
  });

  it("stop motion on the page root as well as everything in it", () => {
    expect(layered).toMatch(/@media \(prefers-reduced-motion: reduce\)/);
    expect(layered).toMatch(/\.corlith-site,\s*\n\s*\.corlith-site::before,/);
    for (const declaration of [
      "animation-duration: 0.01ms !important",
      "animation-iteration-count: 1 !important",
      "transition-duration: 0.01ms !important",
      "scroll-behavior: auto !important",
    ]) {
      expect(layered).toContain(declaration);
    }
  });
});

describe("the focus ring is painted whatever a theme does (fourteenth review E2)", () => {
  const layered = protectLayers(css).join("\n");
  const focusRule = /\.corlith-site :focus-visible\s*\{([^}]*)\}/.exec(layered)?.[1] ?? "";

  it("cannot be clipped, faded, filtered or held back by a transition", () => {
    for (const declaration of [
      "clip-path: none !important",
      "transition: none !important",
      "opacity: 1 !important",
      "visibility: visible !important",
      "filter: none !important",
    ]) {
      expect(focusRule).toContain(declaration);
    }
  });

  it("stops motion on every pseudo-element a theme may style, delays included", () => {
    for (const pseudo of ["before", "after", "marker", "first-letter", "first-line", "placeholder", "selection"]) {
      expect(layered).toContain(`.corlith-site *::${pseudo}`);
    }
    expect(layered).toContain("animation-delay: 0s !important");
    expect(layered).toContain("transition-delay: 0s !important");
  });
});

describe("the focus indicator holds by construction (fifteenth review F3, F16)", () => {
  const layered = protectLayers(css).join("\n");
  const focusRule = /\.corlith-site :focus-visible\s*\{([^}]*)\}/.exec(layered)?.[1] ?? "";

  it("does not let the focused element be moved away from its ring", () => {
    for (const declaration of ["transform: none !important", "translate: none !important", "scale: none !important", "rotate: none !important"]) {
      expect(focusRule).toContain(declaration);
    }
  });

  it("keeps everything a theme paints in a stacking context below the indicator", () => {
    const root = /\.corlith-site\s*\{([^}]*)\}/.exec(layered)?.[1] ?? "";
    expect(root).toContain("isolation: isolate !important");
    expect(root).toContain("z-index: 0 !important");
    const ring = /\.corlith-focus-ring\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(ring).toContain("position: fixed");
    expect(ring).toContain("z-index: 2147483647");
    expect(ring).toContain("pointer-events: none");
    // Two tones: one of them contrasts with any colour under it.
    expect(ring).toMatch(/0 0 0 2px #fff,\s*0 0 0 4px #000/);
  });
});

describe("a page held back (fifty-eighth review AY1)", () => {
  const rule = /html\[data-held\] body :not\(\.held-page, \.held-page \*\)\s*\{([^}]*)\}/.exec(protectLayers(css).join("\n"));

  it("is hidden at once whatever a theme does, and never fades away", () => {
    expect(rule?.[1]).toContain("visibility: hidden !important");
    expect(rule?.[1]).toContain("transition: none !important");
  });

  it("has its notice on the screen whether that is open or not: Escape closes it (sixtieth review BA3)", () => {
    const notice = /\n\s*\.held-page\s*\{([^}]*)\}/.exec(protectLayers(css).join("\n"))?.[1];
    expect(notice).toContain("display: block !important");
  });
});
