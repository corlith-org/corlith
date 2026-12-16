import { describe, expect, it } from "vitest";
import { buildUrl, pathOf, resolvePluginHref, safeExternalUrl } from "./url";

describe("buildUrl", () => {
  it("appends only non-empty values", () => {
    expect(buildUrl("/admin/content/content", { subtype: "article", status: "", q: null, offset: undefined })).toBe(
      "/admin/content/content?subtype=article",
    );
  });

  it("returns the bare path without query values", () => {
    expect(buildUrl("/admin/people")).toBe("/admin/people");
  });

  it("encodes values and keeps numbers", () => {
    expect(buildUrl("/x", { q: "a b&c", offset: 20 })).toBe("/x?q=a+b%26c&offset=20");
  });
});

describe("pathOf", () => {
  it("strips query and fragment", () => {
    expect(pathOf("/a/b?c=1#d")).toBe("/a/b");
    expect(pathOf("/a#x?y")).toBe("/a");
  });
});

describe("resolvePluginHref", () => {
  // The accepted and rejected cases of `check_href` in sdk/corlith-plugin-sdk/src/ui.rs.
  it.each([
    ["", "/plugins/hello/"],
    ["?page=2", "/plugins/hello/?page=2"],
    ["#top", "/plugins/hello/#top"],
    ["items", "/plugins/hello/items"],
    ["items/42/", "/plugins/hello/items/42/"],
    ["a.b/c~d_e-f", "/plugins/hello/a.b/c~d_e-f"],
    ["/plugins/hello/", "/plugins/hello/"],
    ["/plugins/hello/items/1?x=%2F", "/plugins/hello/items/1?x=%2F"],
    ["greet", "/plugins/hello/greet"],
  ])("accepts %j", (href, resolved) => {
    expect(resolvePluginHref("hello", href)).toBe(resolved);
  });

  it.each([
    "javascript:alert(1)",
    "JAVASCRIPT:alert(1)",
    "javascript:/plugins/hello/",
    "https://evil.example/",
    "http://evil.example/plugins/hello/",
    "//evil.example/x",
    "/admin/people",
    "/plugins/other/",
    "/plugins/hello",
    "/plugins/hello-evil/x",
    "../other",
    "items/../../admin",
    "/plugins/hello/../../admin",
    "./items",
    "items//x",
    "%2e%2e/admin",
    "/plugins/hello/%2E%2E/admin",
    "items\\..\\admin",
    "/\\evil.example/",
    "items x",
    "items\n",
    " items",
    "items\u0000",
    "items\u200b",
    "data:text/html,x",
    "a".repeat(2049),
  ])("rejects %j", (href) => {
    expect(resolvePluginHref("hello", href)).toBeNull();
  });

  it.each([123, null, undefined, { href: "x" }, ["x"]])("rejects non-string %j", (value) => {
    expect(resolvePluginHref("hello", value)).toBeNull();
  });

  it("rejects malformed plugin ids", () => {
    expect(resolvePluginHref("..", "x")).toBeNull();
    expect(resolvePluginHref("", "x")).toBeNull();
    expect(resolvePluginHref("Hello", "x")).toBeNull();
    expect(resolvePluginHref("a/b", "x")).toBeNull();
  });
});

describe("safeExternalUrl", () => {
  it("allows http and https", () => {
    expect(safeExternalUrl("https://example.com/a")).toBe("https://example.com/a");
    expect(safeExternalUrl("http://example.com")).toBe("http://example.com/");
  });

  it("rejects other schemes and garbage", () => {
    expect(safeExternalUrl("javascript:alert(1)")).toBeNull();
    expect(safeExternalUrl("ftp://example.com")).toBeNull();
    expect(safeExternalUrl("not a url")).toBeNull();
  });
});
