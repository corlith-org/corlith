import { describe, expect, it } from "vitest";
import { cx } from "./cx";
import { formatDate, formatDateTime, fromLocalInput, humanize, isJustNow, toLocalInput, toKey } from "./format";
import { moveItem, removeItem, replaceItem } from "./array";

describe("formatDateTime", () => {
  it("formats valid timestamps", () => {
    const text = formatDateTime("2026-03-04T05:06:00Z");
    expect(text).toContain("2026");
    expect(text).not.toBe("2026-03-04T05:06:00Z");
  });

  it("returns unparsable input unchanged", () => {
    expect(formatDateTime("yesterday-ish")).toBe("yesterday-ish");
    expect(formatDate("yesterday-ish")).toBe("yesterday-ish");
  });

  it("shows the clock of a zone, the reader's own without one, and says UTC", () => {
    expect(formatDateTime("2026-03-04T05:06:00+02:00", "en", "UTC")).toBe("Mar 4, 2026, 3:06 AM UTC");
    expect(formatDateTime("2026-03-04T05:06:00+02:00", "en")).toBe("Mar 4, 2026, 3:06 AM");
    expect(formatDateTime("2026-12-22T23:27:00Z", "en", "America/Denver").replace(/\s/g, " ")).toBe("Dec 22, 2026, 4:27 PM");
    expect(formatDate("2026-12-22T23:27:00Z", "en", "Asia/Tokyo")).toBe("Dec 23, 2026");
    expect(formatDateTime("2026-03-04T05:06:00Z", "en", "Mars/Olympus")).toMatch(/5:06.AM UTC$/);
  });
});

describe("isJustNow", () => {
  it("is the minute before now, with a little room for another clock", () => {
    const now = new Date("2026-03-04T05:06:00Z");
    expect(["05:05:59", "05:05:01", "05:06:03", "05:05:00", "05:06:30"].map((time) => isJustNow(`2026-03-04T${time}Z`, now))).toEqual([true, true, true, false, false]);
    expect(isJustNow("yesterday-ish", now)).toBe(false);
  });
});

describe("humanize / toKey", () => {
  it("humanizes keys", () => {
    expect(humanize("menu_link")).toBe("Menu link");
    expect(humanize("content")).toBe("Content");
    expect(humanize("")).toBe("");
  });

  it("derives keys", () => {
    expect(toKey("Blog post!")).toBe("blog_post");
    expect(toKey("  2nd Hero Image ")).toBe("nd_hero_image");
    expect(toKey("")).toBe("");
    expect(toKey("a".repeat(80))).toHaveLength(64);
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

describe("datetime-local conversion on the site's clock", () => {
  it("goes both ways, in summer and in winter", () => {
    for (const [iso, local] of [["2026-07-01T10:00:00.000Z", "2026-07-01T12:00"], ["2026-12-31T23:30:00.000Z", "2027-01-01T00:30"]] as const) {
      expect(toLocalInput(iso, "Europe/Berlin")).toBe(local);
      expect(fromLocalInput(local, "Europe/Berlin")).toBe(iso);
    }
  });

  it("takes the earlier of a repeated time, and an hour later for a skipped one", () => {
    expect(fromLocalInput("2026-10-25T02:30", "Europe/Berlin")).toBe("2026-10-25T00:30:00.000Z");
    expect(fromLocalInput("2026-03-29T02:30", "Europe/Berlin")).toBe("2026-03-29T01:30:00.000Z");
    expect(toLocalInput("2026-03-29T01:30:00.000Z", "Europe/Berlin")).toBe("2026-03-29T03:30");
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
