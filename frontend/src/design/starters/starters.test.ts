import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type * as Upload from "../../lib/upload";
import { uploadFile } from "../../lib/upload";
import { StreamError } from "../../lib/stream";
import { ENGLISH } from "../../test/messages";
import type { FileView } from "../../types/contract";
import type { DesignedComposition, DesignedPart } from "../../types/design";
import { compile } from "../compile/compile";
import { remember } from "../library/pages";
import { DesignActions } from "../move/actions";
import { problemsOf } from "../problems/rules";
import { DesignStore } from "../store/store";
import { StarterDesk } from "./desk";
import { examplesOf, exampleWords, picturesOf } from "./examples";
import { insertion, usable } from "./insert";
import { SECTION_GROUPS, SECTIONS } from "./list";
import { made, type PictureName, type Pictures } from "./make";
import { PAGES } from "./pages";
import { isExamplePicture } from "./pictures";
import { catalogues, wordsFor } from "./words";

vi.mock("../../lib/upload", async (original) => ({ ...(await original<typeof Upload>()), uploadFile: vi.fn() }));

const t = (id: string, args?: Parameters<typeof ENGLISH.format>[1]) => ENGLISH.format(id, args);
const ids = () => { let at = 0; return () => `s${(at += 1)}`; };
const NAMES: readonly PictureName[] = ["hills", "table", "street", "leaves", "lights", "stones", "person-one", "person-two", "person-three"];
const fileOf = (name: string): FileView => ({ id: `0190e000-0000-7000-8000-00000000000${NAMES.indexOf(name as PictureName)}`, filename: `corlith-example-${name}.webp`, mime: "image/webp", size: 1, width: 1, height: 1, visibility: "public", image: true, url: "/f", renditions: {}, created_at: "" });
const FILES: Pictures = Object.fromEntries(NAMES.map((name) => [name, fileOf(name).id]));
const rules = { site: { devices: [] }, offered: [] };
const ALL = [...PAGES, ...SECTIONS];
const store = (value: DesignedComposition = { parts: [] }, options = {}) => new DesignStore(value, options);

beforeEach(() => { remember(NAMES.map(fileOf)); });

describe.each(ALL)("$name", (starter) => {
  it("has valid looks, shows the pictures it names, and nothing is wrong but buttons that wait for a link, which are listed", () => {
    const { parts, design } = made(starter, ids(), FILES, t);
    expect(() => compile(design)).not.toThrow();
    const text = JSON.stringify({ parts, design });
    expect(Object.entries(FILES).filter(([, id]) => text.includes(id)).map(([name]) => name).sort()).toEqual([...starter.pictures].sort());
    // Every message is there.
    expect(text).not.toContain("admin-design-");
    const { doc } = store({ parts, design });
    const waiting = examplesOf(doc, exampleWords([t]), isExamplePicture).flatMap(({ kind, part }) => (kind === "link" ? [part] : []));
    // A link to a place of the page is right on the page that has it.
    expect(problemsOf(doc, rules).filter(({ rule, part }) => (rule !== "link_nowhere" || !waiting.includes(part ?? "")) && (rule !== "link_anchor" || starter.page !== undefined))).toEqual([]);
  });

  it("still stands without its pictures", () => {
    const { parts, design } = made(starter, ids(), {}, t);
    expect(() => compile(design)).not.toThrow();
    expect(JSON.stringify({ parts, design })).not.toMatch(/"kind":"image"|"picture":\{"file"/);
  });

  it("cannot be published without every example in it being named", () => {
    const { parts, design, examples } = made(starter, ids(), FILES, t);
    const left = examplesOf(store({ parts, design }).doc, exampleWords([t]), isExamplePicture);
    // Whatever is said on the page, found here without the code that looks for examples.
    const said = new Set<string>();
    JSON.stringify(parts, (key, value: unknown) => {
      if (typeof value === "string" && ["text", "citation", "title", "alt", "label", "caption"].includes(key)) {
        said.add(value.trim());
      }
      return value;
    });
    const listed = left.map(({ words }) => words).join("\n");
    const missed = [...said].filter((text) => !listed.includes(text));
    expect(missed.filter((text) => examples.has(text))).toEqual([]);
    // What is not listed is one of the few that can stay, or the number of a step.
    expect(missed.filter((text) => !READY.has(text) && !/^\d$/.test(text))).toEqual([]);
    expect(left.filter(({ kind }) => kind === "picture").length).toBeGreaterThanOrEqual(starter.pictures.length);
    expect(left.some(({ kind }) => kind === "number")).toBe([...examples.values()].includes("number"));
    // No number that looks like a fact.
    expect([...said].filter((text) => /\d/.test(text) && !/^[0: –]+$/.test(text) && !/^[1-9]$/.test(text))).toEqual([]);
    expect(JSON.stringify(parts)).not.toMatch(/"kind":"(?:counter|progress|rating|countdown|chart|map)"/);
  });
});

/** The words of a starter that may stay on a published page as they are. Read each before adding one: does it hold for everybody? */
const READY = new Set([
  "Why us", "What it costs", "How it goes", "See the prices", "What people ask first", "The people behind it", "Find out more", "How can I pay?", "How soon can you begin?", "What if I change my mind?", "Choose this one",
  "Contact", "Talk to us", "Come by", "Call", "Write", "When we are open", "Day", "Open", "Monday to Friday", "Saturday", "Sunday", "Opening soon", "Until then you reach us here:",
  "Keep a place", "See the programme", "The programme", "When", "Where", "For whom", "Who you will meet", "Is it for you?", "Yes, if you", "Rather not, if you",
  "Our work", "Selected work", "Looked at closely", "What was asked", "What was done", "What came of it",
  "Questions and answers", "What people ask us", "Before you decide", "Changes and paying", "What does it cost?", "Can I see something first?", "What if something is wrong?",
]);

it("lists each section once, in a group", () => {
  expect(new Set(SECTIONS.map(({ name }) => name)).size).toBe(SECTIONS.length);
  expect(SECTIONS.every(({ group }) => SECTION_GROUPS.includes(group))).toBe(true);
  expect(picturesOf(ALL).sort()).toEqual([...NAMES].sort());
});

describe("what is still an example", () => {
  const words = exampleWords([t, (id) => `fr ${id}`]);
  const left = (parts: DesignedPart[]) => examplesOf(store({ parts }).doc, words, isExamplePicture).map(({ kind, words: text }) => `${kind}: ${text}`);

  it("is found where words were added to it, or some of it was made bold", () => {
    expect(left([{ kind: "paragraph", id: "a", text: [{ text: "We bake. Name a year, a place or a person: what is particular is remembered." }] }])).toEqual(["words: We bake. Name a year, a place or a person: what is particular is remembered."]);
    expect(left([{ kind: "heading", id: "a", level: 2, text: [{ text: "Three " }, { text: "reasons", marks: ["strong"] }, { text: " to choose you" }] }])).toEqual(["words: Three reasons to choose you"]);
    expect(left([{ kind: "paragraph", id: "a", text: [{ text: "00", marks: ["strong"] }, { text: " a loaf" }] }])).toEqual(["number: 00 a loaf"]);
    expect(left([{ kind: "paragraph", id: "a", text: [{ text: "admin" }] }, { kind: "quote", id: "b", text: [{ text: t("admin-design-example-a-short-one-is") }], citation: "Ada" }])).toEqual(["claim: A short one is read by more people."]);
  });

  it("is not what the owner wrote", () => {
    expect(left([{ kind: "paragraph", id: "a", text: [{ text: "Fresh bread since 1998, 100 loaves a day." }] }, { kind: "image", id: "b", file: "0190e000-0000-7000-8000-0000000000ff", alt: "Our oven" }])).toEqual([]);
  });

  it("is a button without a link, until it has one or says something else", () => {
    const words = t("admin-design-example-choose-this-one");
    expect(left([{ kind: "button", id: "a", text: words }])).toEqual([`link: ${words}`]);
    expect(left([{ kind: "button", id: "a", text: words, link: { anchor: "a" } }])).toEqual([]);
    expect(left([{ kind: "button", id: "a", text: "Order bread" }])).toEqual([]);
  });

  it("is a picture once, and its words by themselves at a picture of one's own", () => {
    const alt = t("admin-design-example-example-picture-hills-in");
    expect(left([{ kind: "image", id: "a", file: FILES.hills ?? "", alt }])).toEqual([`picture: ${alt}`]);
    expect(left([{ kind: "image", id: "a", file: "0190e000-0000-7000-8000-0000000000ff", alt }])).toEqual([`words: ${alt}`]);
  });

  it("is known in another language of the site", () => {
    expect(left([{ kind: "paragraph", id: "a", text: [{ text: "fr admin-design-example-why-us" }] }, { kind: "paragraph", id: "b", text: [{ text: "fr admin-design-example-first-name" }] }])).toEqual(["words: fr admin-design-example-first-name"]);
  });
});

describe("putting one in", () => {
  const home = PAGES[0]!;
  const place = { parent: null, slot: 0, index: 1 };
  const own: DesignedComposition = { parts: [{ kind: "paragraph", id: "mine", text: [{ text: "Mine" }] }], design: { version: 1, page: { frame: "theme" }, parts: { mine: { anchor: "contact" } } } };

  it("brings a page's own settings to an empty page, and one undo takes all of it away", () => {
    const empty = store();
    const before = JSON.stringify(empty.value());
    const { command } = insertion(empty.doc, home, { place, newId: empty.ids(), pictures: FILES, words: t });
    expect(empty.run(command)).toEqual({ done: true });
    expect(empty.doc.page).toMatchObject({ frame: "full_width", hide_title: true });
    expect(empty.undos).toHaveLength(1);
    empty.undo();
    expect(JSON.stringify(empty.value())).toBe(before);
  });

  it("goes below what is there, whose settings and anchors stay", () => {
    const page = store(own);
    page.run(insertion(page.doc, home, { place, newId: page.ids(), pictures: FILES, words: t }).command);
    expect(page.doc.top[0]).toBe("mine");
    expect(page.doc.page).toEqual({ frame: "theme" });
    expect([...page.doc.entries.values()].flatMap(({ anchor }) => anchor ?? [])).toEqual(["contact", "why", "contact-2"]);
    const text = JSON.stringify(page.value().parts);
    expect(text).toContain('"anchor":"contact-2"');
    // The page has a main title already.
    expect(text).not.toContain('"level":1');
  });

  it("takes the place of everything when that was asked for, and undo brings it back", () => {
    const page = store(own);
    const before = JSON.stringify(page.value());
    page.run(insertion(page.doc, home, { place, replace: true, newId: page.ids(), pictures: FILES, words: t }).command);
    expect(page.doc.nodes.has("mine")).toBe(false);
    expect(JSON.stringify(page.value())).toContain('"anchor":"contact"');
    page.undo();
    expect(JSON.stringify(page.value())).toBe(before);
  });

  it("is offered only where the field takes all its parts", () => {
    const kinds = (["box", "heading", "paragraph", "button"] as const).map((kind) => ({ kind }));
    const names = usable(SECTIONS, kinds, FILES).map(({ name }) => name);
    expect(names).toContain("title_in_the_middle");
    expect(names).not.toContain("questions");
  });
});

describe("the desk", () => {
  const offered = (["box", "heading", "paragraph", "button", "image", "icon", "icon_list", "quote", "accordion"] as const).map((kind) => ({ kind }));
  const french = { lang: "fr", rtl: false, m: { ...ENGLISH.data.m, "admin-design-example-first-name": "Prénom" } };
  let answers: Record<string, () => Response>;
  beforeEach(() => {
    answers = {};
    vi.mocked(uploadFile).mockReset().mockImplementation((_, file) => Promise.resolve(fileOf(file.name.replace(/corlith-example-|\.webp/g, ""))));
    vi.stubGlobal("fetch", vi.fn((url: string) => Promise.resolve(answers[url]?.() ?? new Response("drawing"))));
  });
  afterEach(() => { vi.unstubAllGlobals(); });
  const desk = (page = store(), language = "en") => {
    const actions = new DesignActions(page, t);
    return { page, actions, desk: new StarterDesk(actions, ENGLISH, offered, [language, "en"]) };
  };
  const people = SECTIONS.find(({ name }) => name === "people")!;

  it("brings the pictures in, puts the section in as one step, and lists what is left", async () => {
    const { page, actions, desk: starters } = desk();
    expect(await starters.add(people)).toBe(true);
    expect(vi.mocked(uploadFile).mock.calls.map(([, file]) => file.name)).toEqual(["corlith-example-person-one.webp", "corlith-example-person-two.webp", "corlith-example-person-three.webp"]);
    expect(page.undos.map(({ name }) => name)).toEqual(["starter"]);
    expect(actions.get().said.text).toBe("Three people put in. Its words and pictures are examples.");
    expect(starters.get()).toMatchObject({ busy: null, note: { problem: null } });
    expect((await starters.left()).filter(({ kind }) => kind === "picture")).toHaveLength(3);
    starters.dismiss();
    expect(starters.get().note).toBeNull();
  });

  it("puts one below the section with the selected part, or where it is told", async () => {
    const { page, actions, desk: starters } = desk(store({ parts: [{ kind: "box", id: "one", parts: [{ kind: "paragraph", id: "in", text: [] }] }, { kind: "box", id: "two", parts: [] }] }));
    page.select(["in"]);
    await starters.add(people);
    expect(page.doc.top[0]).toBe("one");
    expect(page.doc.top[2]).toBe("two");
    actions.addHere({ parent: "two", slot: 0, index: 0 });
    await starters.add(people);
    expect(page.doc.nodes.get("two")?.slots[0]).toHaveLength(1);
    expect(actions.get().addAt).toBeNull();
    page.select([]);
    await starters.add(people);
    expect(page.doc.top).toHaveLength(4);
    await starters.add(people, { place: { parent: null, slot: 0, index: 0 } });
    expect(page.doc.top[1]).toBe("one");
  });

  it("leaves pictures out that the site refuses, and says why", async () => {
    vi.mocked(uploadFile).mockRejectedValue(new StreamError("You have no room left.", 422));
    const { page, desk: starters } = desk();
    expect(await starters.add(people)).toBe(true);
    expect(starters.get().note?.problem).toBe("You have no room left.");
    expect(JSON.stringify(page.value())).not.toContain('"kind":"image"');
    vi.stubGlobal("fetch", vi.fn(() => Promise.reject(new TypeError("offline"))));
    await starters.add(people);
    expect(starters.get().note?.problem).toBe("The upload failed.");
  });

  it("says why when it cannot be put in, and does one at a time", async () => {
    const { page, desk: starters } = desk(store({ parts: [] }, { contentOnly: true }));
    expect(starters.may).toBe(false);
    const both = await Promise.all([starters.add(people), starters.add(people)]);
    expect(both).toEqual([false, false]);
    expect(vi.mocked(uploadFile)).toHaveBeenCalledTimes(3);
    expect(starters.get().note?.title).not.toBe("");
    expect(page.undos).toHaveLength(0);
  });

  it("writes a page in the page's own language, and in the editor's when that cannot be had", async () => {
    answers["/interface/fr/admin.present.json"] = () => new Response(JSON.stringify(french), { headers: { "content-type": "application/json" } });
    const { page, desk: starters } = desk(store(), "fr");
    await starters.add(people);
    expect(JSON.stringify(page.value())).toContain("Prénom");
    expect((await starters.left()).map(({ words }) => words)).toContain("Prénom");
    const { page: other, desk: german } = desk(store(), "de");
    answers["/interface/de/admin.present.json"] = () => new Response("", { status: 503 });
    await german.add(people);
    expect(JSON.stringify(other.value())).toContain("First name");
  });

  it("asks for a language again after it failed, and once otherwise", async () => {
    answers["/interface/it/admin.present.json"] = () => new Response("", { status: 503 });
    expect(await catalogues(["it", "it"], ENGLISH)).toHaveLength(1);
    answers["/interface/it/admin.present.json"] = () => new Response(JSON.stringify({ ...french, lang: "it" }));
    const all = await catalogues(["it"], ENGLISH);
    await catalogues(["it"], ENGLISH);
    expect(vi.mocked(fetch)).toHaveBeenCalledTimes(2);
    expect(wordsFor("it", all)("admin-design-example-first-name")).toBe("Prénom");
    expect(wordsFor("xx", [])("a")).toBe("a");
  });
});
