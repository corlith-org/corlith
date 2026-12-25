import { describe, expect, test } from "vitest";
import type { Command, DesignedComposition, DesignedPart, Look, PartDesign, Place } from "../../types/design";
import { apply, MOST_LEVELS, MOST_PARTS, Refused, type Reason } from "./commands";
import { inOrderOfPage, itemIds, openDocument, partOf, storedForm, withInside, type DesignDocument } from "./document";
import { copyOf, moveItem, nudge, placesFor } from "./places";

/** Numbers that are the same on every run (mulberry32). */
function dice(seed: number) {
  let state = seed;
  const next = () => {
    state = (state + 0x6d2b79f5) | 0;
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state);
    mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
  };
  const below = (count: number) => Math.floor(next() * count);
  const pick = <T,>(list: readonly T[]): T => list[below(list.length)] as T;
  return { below, pick, chance: (share: number) => next() < share };
}
type Dice = ReturnType<typeof dice>;

const LOOKS: Look[] = [
  { padding: [{ size: "m" }] },
  { background: [{ colour: { token: "surface" } }], layout: "column" },
  { width: { length: 50_000, unit: "%" } },
  { text_align: "centre", opacity: 500 },
];

function randomPart({ below, pick, chance }: Dice, newId: () => string, depth: number): DesignedPart {
  const id = newId();
  const inside = () => (depth <= 1 ? [] : Array.from({ length: below(3) }, () => randomPart({ below, pick, chance }, newId, depth - 1)));
  const items = (count: number) => Array.from({ length: count }, () => ({ id: newId(), title: "A tab", parts: inside() }));
  switch (pick(["paragraph", "heading", "separator", "gallery", "list", "box", "group", "columns", "tabs", "accordion", "flip", "piece"] as const)) {
    case "paragraph":
      return { kind: "paragraph", id, text: [{ text: `Words ${below(100)}`, marks: ["underline"] }] };
    case "heading":
      return { kind: "heading", id, level: 2, text: [{ text: "Title" }] };
    case "separator":
      return { kind: "separator", id };
    case "gallery":
      return { kind: "gallery", id, items: [{ id: newId(), file: "f", alt: "A" }] };
    case "list":
      return { kind: "list", id, ordered: chance(0.5), items: [[{ text: "One" }]] };
    case "box":
      return { kind: "box", id, parts: inside(), link: { path: "/" } };
    case "group":
      return { kind: "group", id, label: "Group", parts: inside() };
    case "columns":
      return { kind: "columns", id, columns: Array.from({ length: 1 + below(3) }, () => ({ parts: inside() })) };
    case "tabs":
      return { kind: "tabs", id, label: "Tabs", items: items(1 + below(3)), at_side: true };
    case "accordion":
      return { kind: "accordion", id, items: items(1 + below(2)), level: null };
    case "flip": {
      const [front, back] = items(2);
      return { kind: "flip", id, items: [front!, back!], turns: "upwards" };
    }
    case "piece":
      return { kind: "piece", id, plugin: "events", name: "calendar", settings: { view: "week" }, ...(chance(0.5) ? { parts: inside() } : {}) };
  }
}

function idMaker() {
  // Names every object has are ids like others.
  const special = ["__proto__", "constructor", "toString"];
  let count = 0;
  return () => special.shift() ?? `p${(count += 1)}`;
}

function randomPage(random: Dice, newId: () => string): DesignedComposition {
  const parts = Array.from({ length: 2 + random.below(5) }, () => randomPart(random, newId, 4));
  const entries = Object.create(null) as Record<string, PartDesign>;
  const { nodes, top } = openDocument({ parts });
  for (const id of inOrderOfPage({ nodes, top })) {
    if (random.chance(0.4)) {
      entries[id] = randomEntry(random);
    }
  }
  return { parts, design: { version: 1, ...(random.chance(0.5) ? { page: { styles: { base: random.pick(LOOKS) } } } : {}), parts: entries } };
}

function randomEntry({ pick, chance }: Dice): PartDesign {
  return {
    ...(chance(0.3) ? { name: "Opening" } : {}),
    ...(chance(0.3) ? { hide_on: ["phone"] } : {}),
    // Empty objects, and keys in another order than the written one.
    styles: { self: { hover: { ...pick(LOOKS), at: chance(0.5) ? { phone: pick(LOOKS), constructor: pick(LOOKS) } : {} }, at: { tablet: pick(LOOKS), phone: {} }, base: chance(0.5) ? pick(LOOKS) : {} } },
  };
}

function randomCommand(random: Dice, doc: DesignDocument, newId: () => string, depth = 0): Command {
  const { below, pick, chance } = random;
  const ids = inOrderOfPage(doc);
  const some = () => Array.from({ length: 1 + below(3) }, () => pick(ids));
  const anywhere = (moving: string[]): Place => pick(placesFor(doc, moving));
  const value = <T,>(given: T) => (chance(0.3) ? null : given);
  if (ids.length === 0) {
    return { do: "insert", place: { parent: null, slot: 0, index: 0 }, parts: [randomPart(random, newId, 3)], design: {} };
  }
  switch (pick(["insert", "remove", "move", "move", "move", "set_content", "set_style", "set_part", "set_page", "set_off", "together", "item", "nudge", "copy"] as const)) {
    case "insert": {
      const parts = Array.from({ length: 1 + below(2) }, () => randomPart(random, newId, 3));
      const design = Object.create(null) as Record<string, PartDesign>;
      design[parts[0]!.id] = randomEntry(random);
      return { do: "insert", place: anywhere([]), parts, design };
    }
    case "remove":
      return { do: "remove", ids: some() };
    case "move": {
      const moving = some();
      return { do: "move", ids: moving, to: anywhere(moving) };
    }
    case "set_content": {
      const id = pick(ids);
      const part = partOf(doc.nodes, id);
      if (part.kind === "tabs") {
        return { do: "set_content", id, part: { ...part, items: chance(0.5) ? [...part.items].reverse() : [{ id: newId(), title: "New", parts: [] }, ...part.items] } };
      }
      return { do: "set_content", id, part: part.kind === "paragraph" ? { ...part, text: [{ text: `New ${below(100)}` }] } : part };
    }
    case "set_style": {
      const look = pick(LOOKS);
      const values = Object.fromEntries(Object.entries(look).map(([name, given]: [string, unknown]) => [name, value(given)]));
      return {
        do: "set_style",
        target: { part: chance(0.2) ? null : pick(ids), area: pick(["self", "title"]), ...(chance(0.4) ? { state: "hover" as const } : {}), ...(chance(0.5) ? { device: pick(["phone", "tablet", "constructor"]) } : {}) },
        values,
      };
    }
    case "set_part":
      return { do: "set_part", id: pick(ids), values: { name: value("Named"), hide_on: value(["tablet"]), element: value("section" as const) } };
    case "set_page":
      return { do: "set_page", values: { frame: value("blank" as const), hide_title: value(true) } };
    case "set_off":
      return { do: "set_off", off: chance(0.5) };
    case "item": {
      const id = pick(ids);
      return moveItem(doc, id, below(3), below(3)) ?? { do: "remove", ids: [id] };
    }
    case "nudge": {
      const command = nudge(doc, some(), pick(["up", "down", "into", "out"] as const));
      return command === null || typeof command === "string" ? { do: "remove", ids: some() } : command;
    }
    case "copy":
      return copyOf(doc, some(), newId, (id) => partOf(doc.nodes, id)) ?? { do: "remove", ids: some() };
    case "together": {
      const commands: Command[] = [];
      let now = doc;
      for (let step = depth > 1 ? 9 : below(4); step < 4; step += 1) {
        const command = randomCommand(random, now, newId, depth + 1);
        try {
          now = apply(now, command).doc;
          commands.push(command);
        } catch (error) {
          expect(error).toBeInstanceOf(Refused);
        }
      }
      return { do: "together", name: "several", commands };
    }
  }
}

const bytes = (doc: DesignDocument) => JSON.stringify(storedForm(doc));

/** Every part is where its holder says, once, and nothing is left over. */
function expectSound(doc: DesignDocument) {
  const ids = inOrderOfPage(doc);
  expect(new Set(ids).size).toBe(ids.length);
  expect(doc.nodes.size).toBe(ids.length);
  for (const node of doc.nodes.values()) {
    node.slots.forEach((inside, slot) => {
      for (const id of inside) {
        expect(doc.nodes.get(id)).toMatchObject({ parent: node.id, slot });
      }
    });
  }
  for (const id of doc.entries.keys()) {
    expect(doc.nodes.has(id)).toBe(true);
  }
}

test("every command is undone exactly, and done again exactly", () => {
  const done: Record<string, number> = {};
  for (let seed = 1; seed <= 200; seed += 1) {
    const random = dice(seed);
    const newId = idMaker();
    let doc = openDocument(randomPage(random, newId));
    const start = bytes(doc);
    const back: Command[] = [];
    for (let step = 0; step < 25; step += 1) {
      const command = randomCommand(random, doc, newId);
      const before = bytes(doc);
      let result: ReturnType<typeof apply>;
      try {
        result = apply(doc, command);
      } catch (error) {
        expect(error).toBeInstanceOf(Refused);
        expect(bytes(doc)).toBe(before);
        continue;
      }
      expectSound(result.doc);
      const after = bytes(result.doc);
      const undone = apply(result.doc, result.reverse, { limits: false });
      expect(bytes(undone.doc), `seed ${seed}, step ${step}: ${JSON.stringify(command)}`).toBe(before);
      expectSound(undone.doc);
      expect(bytes(apply(undone.doc, undone.reverse, { limits: false }).doc)).toBe(after);
      // The document it was applied to is untouched.
      expect(bytes(doc)).toBe(before);
      done[command.do] = (done[command.do] ?? 0) + 1;
      back.push(result.reverse);
      doc = result.doc;
    }
    for (const command of back.reverse()) {
      doc = apply(doc, command, { limits: false }).doc;
    }
    expect(bytes(doc), `seed ${seed}, all of it`).toBe(start);
  }
  // Every command really ran, often.
  for (const name of ["insert", "remove", "move", "set_content", "set_style", "set_part", "set_page", "set_off", "together"]) {
    expect(done[name], name).toBeGreaterThan(50);
  }
}, 60_000);

const text = (id: string): DesignedPart => ({ kind: "paragraph", id, text: [{ text: id }] });
const box = (id: string, ...parts: DesignedPart[]): DesignedPart => ({ kind: "box", id, parts });
const refusal = (doc: DesignDocument, command: Command): Reason | null => {
  try {
    apply(doc, command);
    return null;
  } catch (error) {
    return (error as Refused).reason;
  }
};

describe("a document", () => {
  test("comes out as it went in", () => {
    const value: DesignedComposition = {
      parts: [box("hero", { kind: "tabs", id: "t", label: "T", items: [{ id: "one", title: "One", parts: [text("a")] }] }), text("__proto__")],
      design: { version: 1, off: true, page: { frame: "full_width" }, parts: JSON.parse('{"hero":{"name":"Opening"},"__proto__":{"anchor":"x"}}') as Record<string, PartDesign> },
    };
    expect(JSON.stringify(storedForm(openDocument(value)))).toBe(JSON.stringify(value));
  });

  test("of an ordinary page gains a design and nothing else", () => {
    expect(storedForm(openDocument({ parts: [text("a")] }))).toEqual({ parts: [text("a")], design: { version: 1 } });
  });

  test("that follows the original shows its looks, keeps none, and refuses looks of its own", () => {
    const doc = openDocument({ parts: [text("a")], design: { version: 1, follow: true } }, { version: 1, parts: { a: { name: "A" }, gone: { name: "B" } } });
    expect(doc.entries.get("a")).toEqual({ name: "A" });
    expect(storedForm(doc)).toEqual({ parts: [text("a")], design: { version: 1, follow: true } });
    expect(refusal(doc, { do: "set_part", id: "a", values: { name: "C" } })).toBe("follows");
    const removed = apply(doc, { do: "remove", ids: ["a"] });
    expect(apply(removed.doc, removed.reverse).doc.entries.get("a")).toEqual({ name: "A" });
  });
});

describe("what would break the page is refused", () => {
  const doc = openDocument({ parts: [box("a", box("b", text("c"))), text("d"), { kind: "tabs", id: "t", label: "T", items: [{ id: "i", title: "I", parts: [text("e")] }] }] });

  test("a part inside itself, in one that holds none, at a place that is not there", () => {
    expect(refusal(doc, { do: "move", ids: ["a"], to: { parent: "b", slot: 0, index: 0 } })).toBe("inside_itself");
    expect(refusal(doc, { do: "move", ids: ["a"], to: { parent: "d", slot: 0, index: 0 } })).toBe("holds_nothing");
    expect(refusal(doc, { do: "move", ids: ["d"], to: { parent: "a", slot: 1, index: 0 } })).toBe("missing");
    expect(refusal(doc, { do: "move", ids: ["d"], to: { parent: "a", slot: 0, index: 2 } })).toBe("missing");
    expect(refusal(doc, { do: "remove", ids: ["x"] })).toBe("missing");
  });

  test("an id in use, of a part or of an item", () => {
    for (const id of ["c", "i"]) {
      expect(refusal(doc, { do: "insert", place: { parent: null, slot: 0, index: 0 }, parts: [text(id)], design: {} })).toBe("id_taken");
    }
  });

  test("content of another part, and items that still hold parts", () => {
    expect(refusal(doc, { do: "set_content", id: "d", part: { kind: "separator", id: "d" } })).toBe("other_part");
    expect(refusal(doc, { do: "set_content", id: "t", part: { kind: "tabs", id: "t", label: "T", items: [{ id: "j", title: "J", parts: [] }] } })).toBe("holds_parts");
    expect(refusal(doc, { do: "set_content", id: "t", part: { kind: "tabs", id: "t", label: "T", items: [{ id: "i", title: "I", parts: [] }, { id: "c", title: "J", parts: [] }] } })).toBe("id_taken");
  });

  test("more levels and more parts than a design may have, just above and not just below", () => {
    let deep: DesignedPart = text("x0");
    for (let level = 1; level < MOST_LEVELS - 1; level += 1) {
      deep = box(`x${level}`, deep);
    }
    const insert = (parent: string | null, parts: DesignedPart[]): Command => ({ do: "insert", place: { parent, slot: 0, index: 0 }, parts, design: {} });
    expect(refusal(doc, insert("a", [deep]))).toBeNull();
    expect(refusal(doc, insert("b", [deep]))).toBe("too_deep");
    const room = MOST_PARTS - doc.nodes.size;
    const many = Array.from({ length: room + 1 }, (_, index) => text(`m${index}`));
    expect(refusal(doc, insert(null, many.slice(1)))).toBeNull();
    expect(refusal(doc, insert(null, many))).toBe("too_many");
  });
});

test("a tab keeps its parts when tabs change places, and columns too", () => {
  const doc = openDocument({
    parts: [
      { kind: "tabs", id: "t", label: "T", items: [{ id: "i", title: "I", parts: [text("a")] }, { id: "j", title: "J", parts: [] }, { id: "k", title: "K", parts: [text("b")] }] },
      { kind: "columns", id: "c", columns: [{ parts: [text("d"), text("e")] }, { parts: [text("f")] }, { parts: [] }] },
    ],
  });
  const tabs = apply(doc, moveItem(doc, "t", 2, 0)!).doc;
  expect(itemIds(tabs.nodes.get("t")!.part)).toEqual(["k", "i", "j"]);
  expect(tabs.nodes.get("t")!.slots).toEqual([["b"], ["a"], []]);
  const columns = apply(doc, moveItem(doc, "c", 0, 2)!);
  expect(columns.doc.nodes.get("c")!.slots).toEqual([["f"], [], ["d", "e"]]);
  expect(bytes(apply(columns.doc, columns.reverse).doc)).toBe(bytes(doc));
});

test("a copy has ids of its own everywhere, its looks, and no second anchor", () => {
  const doc = openDocument({
    parts: [box("a", { kind: "tabs", id: "t", label: "T", items: [{ id: "i", title: "I", parts: [text("b")] }] })],
    design: { version: 1, parts: { b: { anchor: "here", name: "B" } } },
  });
  let count = 0;
  const { doc: copied } = apply(doc, copyOf(doc, ["a"], () => `n${(count += 1)}`, (id) => partOf(doc.nodes, id))!);
  expect(copied.top).toHaveLength(2);
  const [, copy] = copied.top;
  const inside = withInside(copied, copy!);
  expect(inside).toHaveLength(3);
  expect(copied.entries.get(inside[2]!)).toEqual({ name: "B" });
  expect(storedForm(copied).parts[1]).toMatchObject({ kind: "box", parts: [{ kind: "tabs", items: [{ title: "I", parts: [{ text: [{ text: "b" }] }] }] }] });
});
