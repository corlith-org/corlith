import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { SafeHtml } from "../types/contract";
import { FormattedText, isSafeHtml } from "./FormattedText";

const html: SafeHtml = { safe_html: '<p>Hello <strong>world</strong></p><p title="a &quot;b&quot;">x</p>' };

describe("FormattedText", () => {
  it("places the sanitised markup as the content of its own element", () => {
    const { container } = render(<FormattedText html={html} className="extra" />);
    const root = container.firstElementChild;
    expect(root?.tagName).toBe("DIV");
    expect(root).toHaveClass("formatted-text", "extra");
    expect(root?.querySelector("strong")).toHaveTextContent("world");
    expect(root?.querySelectorAll("p")).toHaveLength(2);
    // Only its content: the markup never becomes one of its attributes.
    expect(root?.getAttributeNames()).toEqual(["class"]);
  });

  it("recognises only the exact SafeHtml shape", () => {
    expect(isSafeHtml({ safe_html: "<p>x</p>" })).toBe(true);
    for (const value of ["<p>x</p>", null, undefined, 1, [], {}, { safe_html: 1 }, { safe_html: "x", extra: 1 }, [{ safe_html: "x" }]]) {
      expect(isSafeHtml(value)).toBe(false);
    }
  });

  it("cannot be placed where a string goes (eighth review Y4)", () => {
    // These are type errors (checked by `tsc`): an object is not an attribute value.
    render(
      <div>
        {/* @ts-expect-error SafeHtml is not a string */}
        <meta content={html} />
        {/* @ts-expect-error SafeHtml is not a string */}
        <a title={html} href="/">
          x
        </a>
      </div>,
    );
  });
});

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? sources(path) : /\.(ts|tsx)$/.test(name) ? [path] : [];
  });
}

describe("the one place markup is inserted", () => {
  it("is FormattedText: no other source names the property", () => {
    const root = join(import.meta.dirname, "..");
    const self = relative(root, join(import.meta.dirname, "FormattedText.test.tsx"));
    const found = sources(root)
      .map((path) => relative(root, path).replaceAll("\\", "/"))
      .filter((path) => path !== self.replaceAll("\\", "/"))
      .filter((path) => {
        const text = readFileSync(join(root, path), "utf8");
        return text.includes("dangerouslySetInnerHTML") || /\.(innerHTML|outerHTML)\s*=/.test(text);
      });
    expect(found).toEqual(["components/FormattedText.tsx"]);
  });
});
