import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import properties from "../../../../crates/corlith-design/samples/properties.json";
import refused from "../../../../crates/corlith-design/samples/refused.json";
import shared from "../../../../crates/corlith-design/samples/shared.json";
import { compile, compilePart, compileShared, Refusal, TABLE, type Device } from "./compile";
import { sha256 } from "./sha256";
import { declaration, thousandths } from "./table";

// Read, not imported: made into a module, an object of this file with the key `__proto__` would lose it.
const designs = JSON.parse(readFileSync("../crates/corlith-design/samples/designs.json", "utf8")) as (Case & {
  design: unknown;
  refused?: boolean;
})[];

function property(name: string) {
  const found = TABLE.properties.find((entry) => entry.name === name);
  if (found === undefined) {
    throw new Error(`${name} is not in the table`);
  }
  return found;
}

interface Case {
  about: string;
  devices?: Device[];
  css?: string[];
}

// The same files `crates/corlith-design/tests/golden.rs` holds the server's compiler to.
describe("the canvas's compiler passes the golden cases", () => {
  it.each(properties.map((entry) => [entry.css, entry] as const))("%s", (_css, entry) => {
    expect(declaration(TABLE, property(entry.property), entry.value)).toBe(entry.css);
  });

  it.each(refused.map((entry) => [`${entry.property}: ${JSON.stringify(entry.value)}`, entry] as const))("refuses %s", (_name, entry) => {
    expect(() => declaration(TABLE, property(entry.property), entry.value)).toThrow(Refusal);
  });

  it.each(designs.map((entry) => [entry.about, entry] as const))("%s", (_about, entry) => {
    const { about, css, devices, design, refused: refusal, ...rest } = entry;
    if (refusal === true) {
      expect(() => compile(design, devices), about).toThrow(Refusal);
      return;
    }
    expect(compile(design, devices)).toEqual({ css: css?.join(""), ...rest });
  });

  it.each((shared as (Case & { shared: unknown })[]).map((entry) => [entry.about, entry] as const))("shared styles %s", (_about, entry) => {
    expect(compileShared(entry.shared, entry.devices)).toBe(entry.css?.join(""));
  });

  it("keeps the classes of every id and area, whatever JavaScript means by its name", () => {
    const look = { base: { order: 1 } };
    const parts = JSON.parse('{ "__proto__": {}, "constructor": {} }') as Record<string, object>;
    for (const id of Object.keys(parts)) {
      Object.defineProperty(parts, id, { value: { styles: { self: look, constructor: look } }, enumerable: true });
    }
    const { classes } = compile({ version: 1, parts });
    expect(Object.keys(classes)).toEqual(["__proto__", "constructor"]);
    expect(Object.keys(classes["__proto__"] ?? {})).toEqual(["self", "constructor"]);
    expect("toString" in classes).toBe(false);
    expect(Object.keys(compilePart({ styles: JSON.parse('{ "__proto__": { "base": { "order": 1 } } }') as object }, []))).toEqual(["__proto__"]);
  });

  it("refuses shared styles that are not a list or have no name", () => {
    expect(() => compileShared({})).toThrow(Refusal);
    expect(() => compileShared([{ name: "a b" }])).toThrow(Refusal);
  });
});

describe("sha256", () => {
  it("agrees with the platform's at every padding length", () => {
    for (const text of ["", "abc", "é€😀", ...Array.from({ length: 140 }, (_, length) => "x".repeat(length))]) {
      expect(Buffer.from(sha256(text)).toString("hex")).toBe(createHash("sha256").update(text).digest("hex"));
    }
  });
});

describe("thousandths", () => {
  it.each([
    [0, "0"],
    [-0, "0"],
    [1, "0.001"],
    [-250, "-0.25"],
    [100_010, "100.01"],
  ])("%s", (value, text) => {
    expect(thousandths(value)).toBe(text);
  });
});
