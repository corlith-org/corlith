import { describe, expect, it } from "vitest";
import type { AreaStyles, Device } from "../../types/design";
import { compilePart, TABLE } from "../compile/compile";
import { clearLook } from "./looks";
import { deviceChain, originOf } from "./origin";
import { apply } from "../store/commands";
import { openDocument } from "../store/document";
import { BAKERY } from "../../test/design";
import { withValues } from "../site/SiteStylesPanel";

const DEVICES: Device[] = [{ name: "phone", max: 767 }, { name: "large", min: 1600 }, { name: "tablet", max: 1024 }, { name: "huge", min: 2400 }];
const px = (value: number) => [{ length: value * 1000, unit: "px" as const }] as [{ length: number; unit: "px" }];

describe("where a value comes from", () => {
  it("smaller screens take it from wider ones, larger ones from smaller", () => {
    expect(deviceChain(DEVICES, undefined)).toEqual([undefined]);
    expect(deviceChain(DEVICES, "phone")).toEqual(["phone", "tablet", undefined]);
    expect(deviceChain(DEVICES, "tablet")).toEqual(["tablet", undefined]);
    expect(deviceChain(DEVICES, "huge")).toEqual(["huge", "large", undefined]);
    expect(deviceChain(DEVICES, "gone")).toEqual([undefined]);
  });

  it("is told by device and state, and only what is set there is set here", () => {
    const styles: AreaStyles = { base: { padding: px(8) }, at: { tablet: { padding: px(4) } }, hover: { text_colour: { token: "accent" }, at: { tablet: { opacity: 500 } } } };
    const from = (property: string, target: Parameters<typeof originOf>[2]) => originOf(property, styles, target, DEVICES);
    expect(from("padding", {})).toEqual({ kind: "here", value: px(8) });
    expect(from("padding", { device: "phone" })).toEqual({ kind: "elsewhere", device: "tablet", value: px(4) });
    expect(from("padding", { device: "large" })).toEqual({ kind: "elsewhere", value: px(8) });
    expect(from("text_colour", {})).toEqual({ kind: "theme", value: undefined });
    // Pressing is pointing at it too; being chosen is not.
    expect(from("text_colour", { state: "active" })).toMatchObject({ kind: "elsewhere", state: "hover" });
    expect(from("text_colour", { state: "selected" })).toMatchObject({ kind: "theme" });
    expect(from("opacity", { state: "hover", device: "phone" })).toMatchObject({ kind: "elsewhere", state: "hover", device: "tablet" });
  });

  it("the part's own look wins over a shared one, and a state over both", () => {
    const shared = [{ name: "a", title: "A", styles: { base: { opacity: 100 }, hover: { opacity: 900 } } }, { name: "b", title: "B", styles: { base: { opacity: 200 } } }];
    expect(originOf("opacity", undefined, {}, DEVICES, shared)).toMatchObject({ shared: "B", value: 200 });
    const own: AreaStyles = { base: { opacity: 300 } };
    expect(originOf("opacity", own, { device: "phone" }, DEVICES, shared)).toMatchObject({ kind: "elsewhere", value: 300 });
    expect(originOf("opacity", own, { state: "hover" }, DEVICES, shared)).toMatchObject({ shared: "A", state: "hover", value: 900 });
  });

  it("says when another property takes its place", () => {
    const styles: AreaStyles = { base: { font_size: { length: 20_000, unit: "px" } }, at: { phone: { type: "small" } } };
    expect(originOf("font_size", styles, { device: "phone" }, DEVICES)).toEqual({ kind: "elsewhere", device: "phone", value: undefined, by: "type" });
    // In one rule the style is written first: the size stays.
    expect(originOf("font_size", { base: { ...styles.base, type: "small" } }, {}, DEVICES).by).toBeUndefined();
    const filled: AreaStyles = { base: { text_colour: { token: "accent" }, text_fill: { linear: { angle: 0, stops: [] } } } };
    expect(originOf("text_colour", filled, {}, DEVICES)).toMatchObject({ kind: "here", by: "text_fill" });
  });
});

describe("a whole look", () => {
  it("is taken away for every state and device, and undone exactly", () => {
    const design = { ...BAKERY.design, version: 1 as const, parts: { h1: { styles: { self: { base: { opacity: 500 }, at: { phone: { opacity: 100 } }, hover: { opacity: 900, at: { tablet: { opacity: 800 } } } } } } } };
    const doc = openDocument({ ...BAKERY, design });
    const { doc: next, reverse } = apply(doc, { do: "together", name: "clear_look", commands: clearLook(doc, "h1") });
    expect(next.entries.has("h1")).toBe(false);
    expect(apply(next, reverse).doc.entries.get("h1")).toEqual(doc.entries.get("h1"));
  });

  it("of the site is written as a part's is: nothing empty is left", () => {
    let styles = withValues(undefined, { state: "hover", device: "phone" }, { opacity: 500 });
    expect(styles).toEqual({ hover: { at: { phone: { opacity: 500 } } } });
    styles = withValues(styles, {}, { opacity: 900 });
    expect(Object.keys(compilePart({ styles: { self: styles } }, TABLE.devices))).toEqual(["self"]);
    styles = withValues(styles, { state: "hover", device: "phone" }, { opacity: null });
    expect(styles).toEqual({ base: { opacity: 900 } });
    expect(withValues(styles, {}, { opacity: null })).toEqual({});
  });
});
