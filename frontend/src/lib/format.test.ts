import { describe, expect, it } from "vitest";
import { cx } from "./cx";
import { formatDateTime, formatDateTimeUtc, fromLocalInput, humanize, toLocalInput, toMachineName } from "./format";
import { moveItem, removeItem, replaceItem } from "./array";

describe("formatDateTime", () => {
  it("formats valid timestamps", () => {
    const text = formatDateTime("2026-03-04T05:06:00Z");
    expect(text).toContain("2026");
    expect(text).not.toBe("2026-03-04T05:06:00Z");
  });

  it("returns unparsable input unchanged", () => {
    expect(formatDateTime("yesterday-ish")).toBe("yesterday-ish");
    expect(formatDateTimeUtc("yesterday-ish")).toBe("yesterday-ish");
  });

  it("formats in a fixed locale and UTC for server-rendered markup", () => {
    expect(formatDateTimeUtc("2026-03-04T05:06:00+02:00")).toBe("Mar 4, 2026, 3:06 AM UTC");
  });
});

describe("humanize / toMachineName", () => {
  it("humanizes machine names", () => {
    expect(humanize("menu_link")).toBe("Menu link");
    expect(humanize("content")).toBe("Content");
    expect(humanize("")).toBe("");
  });

  it("derives machine names", () => {
    expect(toMachineName("Blog post!")).toBe("blog_post");
    expect(toMachineName("  2nd Hero Image ")).toBe("nd_hero_image");
    expect(toMachineName("")).toBe("");
    expect(toMachineName("a".repeat(80))).toHaveLength(64);
  });
});

describe("datetime-local conversion (TZ=UTC in tests)", () => {
  it("converts RFC 3339 to local input", () => {
    expect(toLocalInput("2026-03-04T05:06:07.123456Z")).toBe("2026-03-04T05:06");
    expect(toLocalInput("2026-03-04T05:06:07+02:00")).toBe("2026-03-04T03:06");
  });

  it("returns empty for empty or invalid", () => {
    expect(toLocalInput("")).toBe("");
    expect(toLocalInput("nope")).toBe("");
  });

  it("converts local input to UTC RFC 3339", () => {
    expect(fromLocalInput("2026-03-04T05:06")).toBe("2026-03-04T05:06:00.000Z");
    expect(fromLocalInput("")).toBe("");
    expect(fromLocalInput("garbage")).toBe("");
  });
});

describe("cx", () => {
  it("joins truthy names", () => {
    expect(cx("a", false, null, undefined, "", "b")).toBe("a b");
  });
});

describe("array helpers", () => {
  it("moves items", () => {
    expect(moveItem(["a", "b", "c"], 0, 2)).toEqual(["b", "c", "a"]);
    expect(moveItem(["a", "b", "c"], 2, 1)).toEqual(["a", "c", "b"]);
  });

  it("ignores out-of-range moves", () => {
    expect(moveItem(["a", "b"], 0, 5)).toEqual(["a", "b"]);
    expect(moveItem(["a", "b"], -1, 0)).toEqual(["a", "b"]);
  });

  it("removes and replaces", () => {
    expect(removeItem(["a", "b", "c"], 1)).toEqual(["a", "c"]);
    expect(replaceItem(["a", "b"], 1, "z")).toEqual(["a", "z"]);
  });
});
