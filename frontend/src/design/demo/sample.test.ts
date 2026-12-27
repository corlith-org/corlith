import { describe, expect, it } from "vitest";
import type { DesignedPart, OwnDesign } from "../../types/design";
import { compile } from "../compile/compile";
import { problemsOf } from "../problems/rules";
import { inOrderOfPage, openDocument } from "../store/document";
import { FILES } from "./files";
import { SAMPLE_TITLE, samplePage } from "./sample";

const page = samplePage();
const design = page.design as OwnDesign;
const doc = openDocument(page, null);
const parts: DesignedPart[] = inOrderOfPage(doc).map((id) => doc.nodes.get(id)!.part);

/** Every value kept under `key`, anywhere in `value`. */
function all(value: unknown, key: string): unknown[] {
  const found: unknown[] = [];
  JSON.stringify(value, (name, inside: unknown) => {
    if (name === key) {
      found.push(inside);
    }
    return inside;
  });
  return found;
}

describe("the sample page", () => {
  it("opens, on a blank page without its title", () => {
    expect(SAMPLE_TITLE).toBe("Lantern Market");
    expect(doc.top).toHaveLength(6);
    expect(doc.page).toEqual({ frame: "blank", hide_title: true });
    expect(parts.length).toBeGreaterThanOrEqual(35);
    expect(parts.length).toBeLessThanOrEqual(60);
    expect(doc.top.map((id) => design.parts?.[id]?.name)).toEqual(["Opening", "What is on", "How to find us", "Who is cooking", "Come hungry", "Questions"]);
  });

  it("gives every part and item an id of its own", () => {
    const ids = all(page.parts, "id") as string[];
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids.filter((id) => !/^[a-z0-9_-]{1,32}$/.test(id))).toEqual([]);
  });

  it("is made anew each time, and the same", () => {
    const other = samplePage();
    expect(other).toEqual(page);
    expect(other).not.toBe(page);
    expect(other.parts).not.toBe(page.parts);
    expect(other.parts[0]).not.toBe(page.parts[0]);
    expect(other.design).not.toBe(page.design);
  });

  it("has one main heading and skips no level", () => {
    const levels = parts.flatMap((part) => (part.kind === "heading" || part.kind === "accordion" ? [part.level ?? 0] : []));
    expect(levels.filter((level) => level === 1)).toHaveLength(1);
    expect(levels[0]).toBe(1);
    expect(levels.filter((level, at) => level > (levels[at - 1] ?? 0) + 1)).toEqual([]);
  });

  it("has every place its links lead to", () => {
    const places = Object.values(design.parts ?? {}).flatMap(({ anchor }) => anchor ?? []);
    const linked = all(page.parts, "anchor") as string[];
    expect(linked).toContain("whats-on");
    expect(linked.filter((name) => !places.includes(name))).toEqual([]);
  });

  it("uses only files of the demo, and says what each picture shows", () => {
    const files = all(page, "file") as string[];
    expect(files.length).toBeGreaterThan(0);
    expect(files.filter((id) => FILES[id] === undefined)).toEqual([]);
    const pictures = parts.filter((part) => part.kind === "image");
    expect(pictures.length).toBeGreaterThan(0);
    expect(pictures.filter((part) => part.alt.trim() === "")).toEqual([]);
  });

  it("needs no site", () => {
    const forbidden = ["listing", "menu", "terms", "search", "trail", "site", "item", "piece", "file", "embed", "video", "audio", "map"];
    expect(parts.map(({ kind }) => kind as string).filter((kind) => forbidden.includes(kind))).toEqual([]);
  });

  it("has valid looks, is small, and the designer finds nothing wrong", () => {
    expect(() => compile(design)).not.toThrow();
    expect(new TextEncoder().encode(JSON.stringify(page)).length).toBeLessThan(64 * 1024);
    expect(problemsOf(doc, { site: { devices: [] }, offered: [] })).toEqual([]);
  });
});
