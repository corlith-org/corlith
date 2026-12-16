import { describe, expect, it } from "vitest";
import { field } from "../test/fixtures";
import { cleanSettings, newField, settingsKind, toEditable } from "./field-settings";
import { contentUrl, newContentUrl, peopleUrl, pluginAdminUrl, publicEntityUrl, structureUrl } from "./routes";

describe("settingsKind", () => {
  it("classifies types", () => {
    expect(settingsKind("boolean")).toBe("none");
    expect(settingsKind("text")).toBe("structured");
    expect(settingsKind("entity_reference")).toBe("structured");
    expect(settingsKind("file")).toBe("structured");
    expect(settingsKind("image")).toBe("structured");
    expect(settingsKind("geo_point")).toBe("json");
  });
});

describe("toEditable / newField", () => {
  it("normalises settings to a JSON object", () => {
    expect(toEditable(field({ settings: { max_length: 5 } })).settings).toEqual({ max_length: 5 });
    const malformed = field();
    (malformed as unknown as { settings: unknown }).settings = ["x"];
    expect(toEditable(malformed).settings).toEqual({});
  });

  it("starts new fields as single-valued text", () => {
    expect(newField()).toMatchObject({ field_type: "text", cardinality: 1, required: false, settings: {} });
  });
});

describe("cleanSettings", () => {
  const editable = (type: string, settings: Record<string, unknown>) =>
    toEditable(field({ field_type: type, settings }));

  it("keeps only numeric max_length for text", () => {
    expect(cleanSettings(editable("text", { max_length: 20, junk: 1 }))).toEqual({ max_length: 20 });
    expect(cleanSettings(editable("text", { max_length: null }))).toEqual({});
  });

  it("keeps min/max for numbers", () => {
    expect(cleanSettings(editable("integer", { min: 1, max: null }))).toEqual({ min: 1 });
    expect(cleanSettings(editable("decimal", { min: 0.5, max: 2.5 }))).toEqual({ min: 0.5, max: 2.5 });
  });

  it("trims list values", () => {
    expect(cleanSettings(editable("list", { allowed_values: [" a ", "", "b", 3] }))).toEqual({ allowed_values: ["a", "b"] });
    expect(cleanSettings(editable("list", {}))).toEqual({ allowed_values: [] });
  });

  it("cleans file and image settings to the keys each accepts", () => {
    expect(cleanSettings(editable("file", { allowed_types: [" application/pdf ", ""], max_size: 5000, max_width: 10, alt_required: false }))).toEqual({
      allowed_types: ["application/pdf"],
      max_size: 5000,
    });
    expect(cleanSettings(editable("file", {}))).toEqual({});
    expect(cleanSettings(editable("image", { allowed_types: ["image/png"], max_size: 1, max_width: 800, max_height: null, alt_required: false }))).toEqual({
      allowed_types: ["image/png"],
      max_size: 1,
      max_width: 800,
      alt_required: false,
    });
    expect(cleanSettings(editable("image", { alt_required: "no" }))).toEqual({});
  });

  it("cleans reference targets", () => {
    expect(cleanSettings(editable("entity_reference", { target_type: " content ", target_subtypes: ["article", " ", " page"] }))).toEqual({
      target_type: "content",
      target_subtypes: ["article", "page"],
      on_delete: "restrict",
    });
    expect(cleanSettings(editable("entity_reference", { target_type: "" }))).toEqual({
      target_subtypes: [],
      on_delete: "restrict",
    });
    // The delete policy is kept when known, and an unknown one falls back to the default.
    expect(cleanSettings(editable("entity_reference", { target_type: "term", on_delete: "cascade" }))).toEqual({
      target_type: "term",
      target_subtypes: [],
      on_delete: "cascade",
    });
    expect(cleanSettings(editable("entity_reference", { on_delete: "explode" }))).toMatchObject({ on_delete: "restrict" });
  });

  it("sends nothing for settings-less types and everything for custom types", () => {
    expect(cleanSettings(editable("boolean", { stray: 1 }))).toEqual({});
    expect(cleanSettings(editable("geo_point", { precision: 6 }))).toEqual({ precision: 6 });
  });
});

describe("routes", () => {
  it("builds encoded URLs", () => {
    expect(contentUrl("content")).toBe("/admin/content/content");
    expect(contentUrl("content", "id 1", "revisions", "r1", "revert")).toBe("/admin/content/content/id%201/revisions/r1/revert");
    expect(newContentUrl("content", "article")).toBe("/admin/content/content/new/article");
    expect(structureUrl()).toBe("/admin/structure");
    expect(structureUrl("content", "article", "edit")).toBe("/admin/structure/content/article/edit");
    expect(peopleUrl()).toBe("/admin/people");
    expect(peopleUrl("u1", "edit")).toBe("/admin/people/u1/edit");
    expect(pluginAdminUrl()).toBe("/admin/plugins");
    expect(pluginAdminUrl("hello", "enable")).toBe("/admin/plugins/hello/enable");
    expect(pluginAdminUrl("hello")).toBe("/admin/plugins/hello");
    expect(publicEntityUrl("abc")).toBe("/content/abc");
  });
});
