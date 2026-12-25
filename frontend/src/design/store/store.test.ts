import { describe, expect, it, vi } from "vitest";
import { BAKERY } from "../../test/design";
import type { Translate } from "../../hooks/useMessages";
import { ENGLISH } from "../../test/messages";
import type { DesignedComposition, DesignedKind, DesignedPart, OwnDesign } from "../../types/design";
import { History } from "./history";
import { isReadyKind, newPart, READY_KINDS } from "./new-part";
import { copyOf } from "./places";
import { aboutOf, DesignStore } from "./store";
import { fullName, KIND_NAMES, placeText, slotName, stepText, whereText, wordsOf } from "./words";

const t: Translate = (id, args) => ENGLISH.format(id, args);
const words = (text: string) => [{ text }];
const open = (value: DesignedComposition = BAKERY, options: Partial<ConstructorParameters<typeof DesignStore>[1]> = {}) => new DesignStore(value, { followed: null, ...options });
const width = (length: number) => ({ do: "set_style" as const, target: { part: "h1", area: "self" }, values: { width: { length, unit: "%" as const } } });

describe("DesignStore", () => {
  it("tells a part only of its own changes", () => {
    const store = open();
    const [heading, box, all] = [vi.fn(), vi.fn(), vi.fn()];
    const stop = store.subscribePart("h1", heading);
    store.subscribePart("hero", box);
    store.subscribe(all);
    store.run(width(50_000));
    store.run({ do: "set_content", id: "p1", part: { kind: "paragraph", id: "p1", text: words("New") } });
    expect([heading, box, all].map((one) => one.mock.calls.length)).toEqual([1, 0, 2]);
    store.edit("h1");
    store.edit("h1");
    store.edit(null);
    expect(heading).toHaveBeenCalledTimes(3);
    store.run({ do: "remove", ids: ["b1"] });
    expect(box).toHaveBeenCalledOnce();
    stop();
    stop();
    store.run(width(20_000));
    expect(heading).toHaveBeenCalledTimes(3);
  });

  it("joins changes of one setting while they follow one another, or belong to one drag", () => {
    let now = 0;
    const store = open(BAKERY, { clock: () => now });
    store.run(width(10_000));
    now = 500;
    store.run(width(20_000));
    expect(store.undos).toHaveLength(1);
    now = 5000;
    store.run(width(30_000));
    expect(store.undos).toHaveLength(2);
    store.closeStep();
    store.run(width(40_000), { gesture: "a" });
    now = 50_000;
    store.run(width(50_000), { gesture: "a" });
    expect(store.undos).toHaveLength(3);
    store.run(width(60_000), { gesture: "b" });
    store.run(width(70_000), { joins: false });
    expect(store.undos).toHaveLength(5);
    while (store.undo() !== null) {
      // Back to the start.
    }
    expect(store.value()).toEqual(open().value());
    while (store.redo() !== null) {
      // And to the end again.
    }
    expect(store.value().design).toMatchObject({ parts: { h1: { styles: { self: { base: { width: { length: 70_000 } } } } } } });
    // Another change ends what could be done again.
    store.undo();
    store.run(width(1000));
    expect(store.redos).toHaveLength(0);
  });

  it("selects what a step was about, or what is beside what went", () => {
    const store = open();
    store.select(["h1", "b1"], "h1");
    store.run({ do: "remove", ids: ["h1", "b1"] });
    expect(store.get().selected).toEqual(["p1"]);
    store.run({ do: "remove", ids: ["p1"] });
    expect(store.get().selected).toEqual(["hero"]);
    store.undo();
    expect(store.get().selected).toEqual(["p1"]);
    store.undo();
    expect(store.get().selected).toEqual(["h1", "b1"]);
    store.run({ do: "set_page", values: { title: "hidden" } as never });
    expect(store.get().selected).toEqual(["h1", "b1"]);
    store.run({ do: "remove", ids: ["hero", "cols", "tabs", "pic", "last"] });
    expect(store.get()).toMatchObject({ selected: [], head: null });
  });

  it("keeps the device and the state looks are set for", () => {
    const store = open();
    store.setDevice("phone");
    store.setState("hover");
    expect(store.target("self")).toMatchObject({ area: "self" });
    store.select(["h1"]);
    expect(store.target("self")).toEqual({ part: "h1", area: "self", device: "phone", state: "hover" });
  });

  it("a translation shows the original's design, and it is changed there", () => {
    const followed: OwnDesign = { version: 1, parts: { h1: { name: "Greeting" } } };
    const store = open({ parts: [{ kind: "heading", id: "h1", level: 2, text: words("Bonjour") }], design: { version: 1, follow: true } }, { followed });
    expect(store.doc.entries.get("h1")?.name).toBe("Greeting");
    expect(store.run(width(1000))).toEqual({ done: false, reason: "follows" });
    expect(store.value().design).toEqual({ version: 1, follow: true });
    const command = copyOf(store.doc, ["h1"], store.ids(), (id) => store.part(id));
    expect(command?.design).toEqual({});
  });

  it("names what every command is about", () => {
    expect(aboutOf({ do: "set_part", id: "a", values: {} })).toEqual(["a"]);
    expect(aboutOf({ do: "set_style", target: { part: null, area: "self" }, values: {} })).toEqual([]);
    expect(aboutOf({ do: "together", name: "x", commands: [{ do: "remove", ids: ["a", "b"] }, { do: "move", ids: ["b"], to: { parent: null, slot: 0, index: 0 } }] })).toEqual(["a", "b"]);
  });

  it("copies with new ids everywhere, and without the anchor", () => {
    const value: DesignedComposition = { ...BAKERY, design: { version: 1, parts: { tabs: { name: "Prices", anchor: "prices" } } } };
    const store = open(value);
    const command = copyOf(store.doc, ["cols", "tabs"], store.ids(), (id) => store.part(id));
    const ids = JSON.stringify(command?.parts).match(/"id":"[^"]+"/g) ?? [];
    expect(new Set(ids).size).toBe(8);
    expect(ids.filter((id) => JSON.stringify(BAKERY).includes(id))).toEqual([]);
    expect(Object.values(command?.design ?? {})).toEqual([{ name: "Prices" }]);
    expect(copyOf(store.doc, [], store.ids(), (id) => store.part(id))).toBeNull();
  });
});

it("the history lets the oldest steps go", () => {
  const history = new History();
  const command = { do: "remove" as const, ids: ["a"] };
  for (let step = 0; step < 230; step += 1) {
    history.record(command, command, `step ${step}`, [], step);
  }
  expect(history.undos).toHaveLength(200);
  expect(history.undos[0]?.name).toBe("step 30");
  const large = { do: "insert" as const, place: { parent: null, slot: 0, index: 0 }, parts: [{ kind: "code" as const, id: "a", text: "x".repeat(11_000_000) }], design: {} };
  history.record(command, large, "large", [], 1000);
  expect(history.undos.map((step) => step.name)).toEqual(["large"]);
});

describe("new parts and words", () => {
  it("every ready kind makes a part the page takes, with ids of its own", () => {
    const store = open({ parts: [] });
    for (const kind of READY_KINDS) {
      const part = newPart(kind, store.ids(), t);
      expect(part.kind).toBe(kind);
      expect(store.run({ do: "insert", place: { parent: null, slot: 0, index: 0 }, parts: [part], design: {} })).toEqual({ done: true });
      expect(fullName(t, store.doc, part.id)).toContain(t(KIND_NAMES[kind]));
    }
    expect(store.doc.top).toHaveLength(READY_KINDS.length);
    expect(isReadyKind("listing")).toBe(false);
  });

  it("tells parts from one another by their words", () => {
    const cases: [Partial<DesignedPart> & { kind: DesignedKind }, string][] = [
      [{ kind: "list", items: [words("One"), words("Two")] } as never, "One, Two"],
      [{ kind: "code", text: "let x" } as never, "let x"],
      [{ kind: "image", alt: "A loaf" } as never, "A loaf"],
      [{ kind: "video", title: "A film" } as never, "A film"],
      [{ kind: "group" } as never, ""],
      [{ kind: "separator" }, ""],
    ];
    for (const [part, expected] of cases) {
      expect(wordsOf(part as DesignedPart)).toBe(expected);
    }
    const { doc } = open({ parts: [{ kind: "paragraph", id: "a", text: words("x".repeat(60)) }, { kind: "paragraph", id: "b", text: words("Paragraph") }, { kind: "group", id: "g", parts: [] }] });
    expect(fullName(t, doc, "a")).toBe(`Paragraph “${"x".repeat(40)}…”`);
    expect(fullName(t, doc, "b")).toBe("Paragraph");
    expect(fullName(t, doc, "gone")).toBe("");
    expect(whereText(t, doc, "gone")).toBe("");
    expect(slotName(t, doc, "g", 0)).toBe("Group");
    expect(slotName(t, doc, "gone", 0)).toBe("Page");
    expect(placeText(t, doc, { parent: "g", slot: 0, index: 0 })).toBe("first in Group, 1 of 1");
    expect(stepText(t, "something else")).toBe("several changes");
  });
});
