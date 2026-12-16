import { describe, expect, it } from "vitest";
import { subtype, field } from "../test/fixtures";
import {
  canAddValue,
  emptyValue,
  initialValue,
  initialValues,
  isMultiple,
  numberSetting,
  stringListSetting,
  stringSetting,
  submitValue,
  submitValues,
  toJson,
} from "./fields";

describe("cardinality helpers", () => {
  it("knows single and multiple fields", () => {
    expect(isMultiple(field({ cardinality: 1 }))).toBe(false);
    expect(isMultiple(field({ cardinality: 3 }))).toBe(true);
    expect(isMultiple(field({ cardinality: null }))).toBe(true);
  });

  it("limits added values", () => {
    expect(canAddValue(field({ cardinality: null }), 100)).toBe(true);
    expect(canAddValue(field({ cardinality: 2 }), 1)).toBe(true);
    expect(canAddValue(field({ cardinality: 2 }), 2)).toBe(false);
  });
});

describe("emptyValue", () => {
  it.each([
    ["boolean", false],
    ["integer", null],
    ["decimal", null],
    ["json", null],
    ["formatted_text", null],
    ["text", ""],
    ["long_text", ""],
    ["datetime", ""],
    ["email", ""],
    ["url", ""],
    ["list", ""],
    ["entity_reference", ""],
    ["file", null],
    ["image", null],
    ["geo_point", null],
  ])("%s → %j", (type, expected) => {
    expect(emptyValue(field({ field_type: type }))).toBe(expected);
  });
});

describe("toJson", () => {
  it("keeps JSON and drops what JSON cannot hold", () => {
    expect(toJson({ a: 1, b: [true, "x", null], c: undefined, d: () => 1, e: Number.NaN })).toEqual({
      a: 1,
      b: [true, "x", null],
      e: null,
    });
    expect(toJson(undefined)).toBeNull();
    expect(toJson(Symbol("x"))).toBeNull();
  });
});

describe("initial values", () => {
  it("uses stored values or empty values", () => {
    expect(initialValue(field({ field_type: "text" }), "hi")).toBe("hi");
    expect(initialValue(field({ field_type: "text" }), undefined)).toBe("");
    expect(initialValue(field({ field_type: "integer" }), null)).toBeNull();
  });

  it("wraps multi-valued fields in arrays with at least one item", () => {
    const tags = field({ field_type: "text", cardinality: null });
    expect(initialValue(tags, ["a", "b"])).toEqual(["a", "b"]);
    expect(initialValue(tags, "a")).toEqual(["a"]);
    expect(initialValue(tags, undefined)).toEqual([""]);
    expect(initialValue(tags, [])).toEqual([""]);
  });

  it("builds values for a whole subtype", () => {
    const b = subtype();
    expect(initialValues(b, null)).toMatchObject({ body: "", tags: [""], featured: false });
  });
});

describe("submit values", () => {
  it("turns blank single values into null", () => {
    expect(submitValue(field({ field_type: "text" }), "")).toBeNull();
    expect(submitValue(field({ field_type: "text" }), "x")).toBe("x");
    expect(submitValue(field({ field_type: "boolean" }), false)).toBe(false);
  });

  it("drops blank items from multi-valued fields", () => {
    const tags = field({ field_type: "text", cardinality: null });
    expect(submitValue(tags, ["a", "", "b", null])).toEqual(["a", "b"]);
    expect(submitValue(tags, "solo")).toEqual(["solo"]);
    // Formatted text with an empty source is blank.
    const body = field({ field_type: "formatted_text" });
    expect(submitValue(body, { value: "", format: "basic" })).toBeNull();
    expect(submitValue(body, { value: "x", format: "basic" })).toEqual({ value: "x", format: "basic" });
    expect(submitValue(field({ field_type: "formatted_text", cardinality: null }), [{ value: "", format: "basic" }, { value: "y", format: "plain" }])).toEqual([
      { value: "y", format: "plain" },
    ]);
    expect(submitValue(field({ field_type: "json" }), { value: "", other: 1 })).toEqual({ value: "", other: 1 });
  });

  it("submits every subtype field, defaulting missing ones", () => {
    const b = subtype();
    expect(submitValues(b, { body: "Text", tags: ["x", ""] })).toMatchObject({
      body: "Text",
      tags: ["x"],
      featured: false,
      rating: null,
    });
  });
});

describe("settings accessors", () => {
  const f = field({ settings: { max_length: 10, target_type: "content", allowed_values: ["a", 1, "b"], bad: Number.NaN } });

  it("reads typed settings", () => {
    expect(numberSetting(f, "max_length")).toBe(10);
    expect(numberSetting(f, "bad")).toBeUndefined();
    expect(numberSetting(f, "target_type")).toBeUndefined();
    expect(stringSetting(f, "target_type")).toBe("content");
    expect(stringSetting(f, "max_length")).toBeUndefined();
    expect(stringListSetting(f, "allowed_values")).toEqual(["a", "b"]);
    expect(stringListSetting(f, "missing")).toEqual([]);
  });
});
