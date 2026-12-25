import { describe, expect, it } from "vitest";
import { designProps } from "../../test/design";
import type { Translate } from "../../hooks/useMessages";
import { ENGLISH } from "../../test/messages";
import type { OfferedPart } from "../../types/design";
import { PartReader } from "../clipboard/parts";
import { Report } from "../clipboard/report";
import { DRAWN } from "../../components/parts/drawn";
import { READY_KINDS } from "../store/new-part";
import { GROUPS, LISTED, offersOf, searchOffers } from "./make";

const t: Translate = (id, args) => ENGLISH.format(id, args);
const { offered, site_styles: site, text } = designProps();
const piece: OfferedPart = { kind: "piece", plugin: "menus", plugin_name: "Food", name: "dish", title: "Dish", description: "A meal", settings: { price: { type: "number", title: "Price", description: "", default: 4 }, note: { type: "string", title: "Note", description: "" } } };

describe("the add list", () => {
  it("has the common parts first and every ready kind once", () => {
    const offers = offersOf([...offered, piece], t);
    expect(offers.slice(0, 6).map(({ name }) => name)).toEqual(["Heading", "Paragraph", "Picture", "Button", "Box", "Columns"]);
    expect(new Set(offers.map(({ key }) => key)).size).toBe(offers.length);
    expect(READY_KINDS.filter((kind) => DRAWN.includes(kind) && !offers.some((offer) => offer.kind === kind))).toEqual([]);
    expect([...LISTED].filter((kind) => DRAWN.includes(kind) && !offers.some((offer) => offer.kind === kind))).toEqual([]);
    expect(offers.every(({ group }) => GROUPS.some((one) => one.group === group))).toBe(true);
    expect(offersOf([{ kind: "heading" }], t).map(({ key }) => key)).toEqual(["heading"]);
  });

  it("offers nothing visitors would not be shown, whatever the field allows", () => {
    const kinds = offersOf([...offered, { kind: "tabs" }, { kind: "chart" }], t).map(({ kind }) => kind);
    expect(kinds.filter((kind) => !DRAWN.includes(kind))).toEqual([]);
    expect(kinds).toEqual(expect.arrayContaining(["listing", "menu", "terms", "search", "trail", "site", "item"]));
  });

  it("makes parts the model takes as they are", () => {
    const all = [...offered, piece];
    let next = 0;
    const report = new Report();
    const reader = new PartReader({ text, newId: () => `r${(next += 1)}`, report, origin: "x", offered: all, site, mayOverlay: false, anchors: new Set(), placeName: () => "" }, {}, "x");
    for (const offer of offersOf(all, t)) {
      if ("make" in offer) {
        const part = offer.make(() => `n${(next += 1)}`, t);
        expect(reader.part(part), offer.key).toHaveLength(1);
      }
    }
    expect(report.words(t)).toEqual([]);
  });

  it("is searched by name first, then by what parts are called elsewhere, whatever the accents", () => {
    const offers = offersOf([...offered, piece], t);
    const names = (query: string) => searchOffers(offers, query).map(({ name }) => name);
    expect(names("testimonial")).toEqual(["Quote"]);
    expect(names("MEAL")).toEqual(["Dish"]);
    expect(names("bu")[0]).toBe("Button");
    expect(names("héading")).toContain("Heading");
    expect(names("nothing like it")).toEqual([]);
  });
});
