import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import DesignEdit from "../../pages/Admin/Design/Edit";
import { loadCanvas, type TestCanvas } from "../../test/canvas";
import { BAKERY, designProps } from "../../test/design";
import { renderPage } from "../../test/harness";
import { adminPage, FILES, PICTURES } from "../../test/library";
import type { DesignedComposition, DesignedPart, DesignEditProps } from "../../types/design";
import { NO_SITE } from "../controls/surroundings";
import { TABLE } from "../compile/compile";
import { contentFields, LINK_KINDS, linkIsWhole } from "./content";

const json = (body: unknown) => new Response(JSON.stringify(body), { headers: { "content-type": "application/json" } });
const drafts: DesignedComposition[] = [];
beforeEach(() => {
  drafts.length = 0;
  vi.stubGlobal("fetch", vi.fn((url: string, init: RequestInit) => {
    const listed = adminPage(url);
    if (listed !== null) {
      return Promise.resolve(listed);
    }
    drafts.push((JSON.parse(init.body as string) as { value: DesignedComposition }).value);
    return Promise.resolve(json({ saved_at: "2026-12-21T10:00:00Z", conflict: false }));
  }));
});

const open = (value: DesignedComposition = BAKERY, more?: Partial<DesignEditProps>): TestCanvas => {
  renderPage(DesignEdit, designProps(value, more));
  return loadCanvas();
};
const select = (canvas: TestCanvas, id: string) => {
  fireEvent.pointerDown(canvas.part(id), { pointerId: 1, button: 0 });
  fireEvent.click(canvas.part(id));
};
const settings = () => within(screen.getByRole("region", { name: "Settings of the selected part" }));
const tab = (name: string) => { fireEvent.click(settings().getByRole("tab", { name })); };
const unfold = (name: string) => { fireEvent.click(within(settings().getByRole("heading", { name: new RegExp(`^${name}`), level: 3 })).getByRole("button")); };
const property = (name: string) => document.querySelector<HTMLElement>(`[data-region="right"] [data-property="${name}"]`)!;
const from = (name: string) => property(name).querySelector(".design-property__from")!.textContent;
const said = () => screen.getByTestId("design-said").textContent;
/** The page as it would be saved. */
const stored = async () => {
  drafts.length = 0;
  fireEvent.keyDown(document.body, { key: "s", ctrlKey: true });
  await waitFor(() => { expect(drafts).toHaveLength(1); });
  return drafts[0]!;
};

describe("where a value is from, and putting it back", () => {
  it("is said for each screen, and only what is set there can be put back there", async () => {
    const canvas = open();
    select(canvas, "hero");
    expect(from("padding")).toBe("Set for Wide screen");
    expect(from("layout")).toBe("Value: Theme");
    fireEvent.click(screen.getByRole("button", { name: "Tablet" }));
    expect(from("padding")).toBe("Value: From Wide screen");
    expect(settings().queryByRole("button", { name: "Put Inner space back" })).toBeNull();
    expect(settings().getByText(/^Only for: Tablet/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Phone" }));
    expect(from("padding")).toBe("Set for Phone");
    expect(settings().getByRole("spinbutton", { name: "Inner space, number" })).toHaveValue(8);
    fireEvent.click(settings().getByRole("button", { name: "Put Inner space back" }));
    expect(said()).toBe("Inner space put back. Now: From Wide screen");
    expect(settings().getByRole("spinbutton", { name: "Inner space, number" })).toHaveValue(32);
    // The button went with the value; focus stays with the setting.
    await waitFor(() => { expect(settings().getByRole("slider", { name: "Inner space" })).toHaveFocus(); });
    fireEvent.click(screen.getByRole("button", { name: /^Undo:/ }));
    expect(from("padding")).toBe("Set for Phone");
  });

  it("a state shows what may differ in it, and is left with the part", () => {
    const canvas = open();
    select(canvas, "hero");
    fireEvent.change(settings().getByRole("combobox", { name: "When" }), { target: { value: "hover" } });
    expect(property("background")).toHaveAttribute("data-from", "elsewhere");
    expect(property("padding")).toBeNull();
    fireEvent.click(within(property("background")).getByRole("button", { name: /^Background:/ }));
    fireEvent.click(within(property("background")).getByRole("button", { name: "Accent" }));
    expect(from("background")).toBe("Set for Wide screen · Pointed at");
    expect(canvas.rules()).toContain(":hover,");
    select(canvas, "h1");
    expect(settings().getByRole("combobox", { name: "When" })).toHaveValue("plain");
  });

  it("a shared style is named as the source", () => {
    const canvas = open({ ...BAKERY, design: { version: 1, parts: { h1: { shared: ["loud"] } } } }, { site_styles: { ...NO_SITE, shared: [{ name: "loud", title: "Loud", styles: { base: { text_align: "centre" } } }] } });
    select(canvas, "h1");
    expect(from("text_align")).toBe("Value: Shared style Loud, Wide screen");
    expect(within(property("text_align")).getByRole("radio", { name: "Centred" })).toBeChecked();
    tab("More");
    fireEvent.click(settings().getByRole("checkbox", { name: "Loud" }));
    tab("Style");
    expect(from("text_align")).toBe("Value: Theme");
  });
});

describe("few settings first", () => {
  it("a heading shows four; the groups stay as they were left; what is set is never behind a second press", () => {
    const canvas = open({ ...BAKERY, design: { version: 1, parts: { h1: { styles: { self: { base: { text_columns: 2 } } } } } } });
    select(canvas, "h1");
    const names = () => [...document.querySelectorAll('[data-region="right"] [data-property]')].map((one) => one.getAttribute("data-property"));
    expect(names()).toEqual(["type", "font_size", "text_colour", "text_align"]);
    unfold("Text");
    expect(names()).toContain("text_columns");
    expect(names()).not.toContain("text_direction");
    select(canvas, "last");
    expect(names()).toContain("letter_case");
    expect(names()).not.toContain("text_columns");
  });

  it("a grid's settings come with the grid", () => {
    const canvas = open();
    select(canvas, "hero");
    expect(property("grid_columns")).toBeNull();
    fireEvent.click(settings().getByRole("radio", { name: "Grid" }));
    fireEvent.change(within(property("grid_columns")).getByRole("combobox"), { target: { value: "equal" } });
    expect(canvas.rules()).toContain("display:grid;grid-template-columns:repeat(2,minmax(0,1fr))");
  });

  it("the pieces of a part have looks of their own, and a point keeps the picture cut", () => {
    const canvas = open();
    select(canvas, "pic");
    fireEvent.keyDown(settings().getByRole("slider", { name: "Point that stays in sight" }), { key: "ArrowRight" });
    expect(canvas.rules()).toContain("object-fit:cover;object-position:51% 50%");
    fireEvent.change(settings().getByRole("combobox", { name: "Which piece" }), { target: { value: "caption" } });
    fireEvent.change(settings().getByRole("combobox", { name: "Text style" }), { target: { value: "small" } });
    expect(canvas.rules()).toContain("font:var(--corlith-type-small)");
  });

  it("what a person may not use is not offered", () => {
    const canvas = open();
    select(canvas, "hero");
    unfold("Position");
    const choices = [...within(property("position")).getByRole("combobox").querySelectorAll("option")].map((one) => one.value);
    expect(choices).toEqual(["", "normal", "relative", "absolute"]);
    fireEvent.click(settings().getByRole("button", { name: "More settings" }));
    expect(property("stack")).toBeNull();
  });
});

describe("words on their background", () => {
  it("are warned about while they are hard to read", async () => {
    const canvas = open();
    select(canvas, "h1");
    fireEvent.click(settings().getByRole("button", { name: /^Text colour:/ }));
    fireEvent.click(settings().getByRole("button", { name: "Page" }));
    expect(await settings().findByText(/^Hard to read: .+ is 1 to 1/)).toHaveAttribute("role", "status");
    fireEvent.click(within(property("text_colour")).getByRole("button", { name: "Text" }));
    await waitFor(() => { expect(settings().queryByText(/^Hard to read/)).toBeNull(); });
  });
});

describe("content, and what is needed now and then", () => {
  it("a link is kept only when it is whole", async () => {
    const canvas = open();
    select(canvas, "b1");
    tab("Content");
    fireEvent.change(settings().getByRole("textbox", { name: "Text" }), { target: { value: "Buy" } });
    const to = settings().getByRole("combobox", { name: "Leads to" });
    fireEvent.change(to, { target: { value: "web" } });
    const address = settings().getByRole("textbox", { name: "Web address" });
    fireEvent.change(address, { target: { value: "example" } });
    expect(address).toHaveAccessibleDescription("Begin with https://.");
    const button = async () => ((await stored()).parts[0] as Extract<DesignedPart, { kind: "box" }>).parts[2];
    expect(await button()).toMatchObject({ text: "Buy", link: { path: "/shop" } });
    fireEvent.change(address, { target: { value: "https://example.org" } });
    fireEvent.blur(address);
    fireEvent.click(settings().getByRole("checkbox", { name: "Open in a new tab" }));
    expect(await button()).toMatchObject({ link: { web: "https://example.org", new_tab: true } });
    fireEvent.change(to, { target: { value: "" } });
    expect(await button()).not.toHaveProperty("link");
  });

  it("knows a whole address of every kind", () => {
    const whole: Record<string, [string, string[]]> = {
      path: ["/shop", ["shop", "//other.example", "/a b"]],
      web: ["https://example.org", ["javascript:alert(1)", "example.org", "https://"]],
      email: ["a@example.org", ["a", "a@b@c", "a@b?bcc=x"]],
      phone: ["+44 20 7946 0000", ["call me", "()()"]],
      anchor: ["bread", ["Bread", "9", ""]],
    };
    for (const kind of LINK_KINDS) {
      const [good, bad] = whole[kind]!;
      expect(linkIsWhole(kind, good), good).toBe(true);
      expect(bad.filter((address) => linkIsWhole(kind, address)), kind).toEqual([]);
    }
  });

  it("the three tabs by arrow keys, Home and End", () => {
    const canvas = open();
    select(canvas, "b1");
    const go = (key: string) => { fireEvent.keyDown(settings().getByRole("tablist"), { key }); return document.activeElement?.textContent; };
    tab("Content");
    expect([go("ArrowRight"), go("End"), go("ArrowRight"), go("ArrowLeft"), go("Home")]).toEqual(["Style", "More", "Content", "More", "Content"]);
    go("a");
    expect(settings().getByRole("tab", { name: "Content" })).toHaveAttribute("aria-selected", "true");
  });

  it("takes away again what was named, labelled and hidden", async () => {
    const canvas = open({ ...BAKERY, design: { version: 1, parts: { hero: { name: "Start", anchor: "bread", label: "Welcome", element: "section", hide_on: ["wide", "phone"] } } } });
    select(canvas, "hero");
    tab("More");
    for (const name of ["Name in the structure", "Name for links to this place"]) {
      fireEvent.change(settings().getByRole("textbox", { name }), { target: { value: "" } });
      fireEvent.blur(settings().getByRole("textbox", { name }));
    }
    fireEvent.change(document.querySelector('[id$="-label"]:is(input)')!, { target: { value: "" } });
    fireEvent.change(settings().getByRole("combobox", { name: "What this box is" }), { target: { value: "div" } });
    fireEvent.click(settings().getByRole("checkbox", { name: "Wide screen" }));
    fireEvent.click(settings().getByRole("checkbox", { name: "Phone" }));
    expect(JSON.stringify((await stored()).design ?? {})).not.toContain("hero");
  });

  it("tabs get titles, one more, and one less when it is empty", () => {
    const canvas = open();
    fireEvent.pointerDown(canvas.part("tabs"), { pointerId: 1, button: 0 });
    fireEvent.click(canvas.part("tabs"));
    tab("Content");
    fireEvent.change(settings().getByRole("textbox", { name: "Title 1" }), { target: { value: "Loaves" } });
    fireEvent.click(settings().getByRole("button", { name: "Add another" }));
    expect(canvas.part("tabs")).toHaveTextContent("Loaves");
    fireEvent.click(settings().getByRole("button", { name: "Remove Title 3" }));
    fireEvent.click(settings().getByRole("button", { name: "Remove Loaves" }));
    expect(said()).toBe("It still holds parts: move or remove them first.");
    expect(settings().getAllByRole("textbox", { name: /^Title/ })).toHaveLength(2);
  });

  it.each(Object.keys(TABLE.kinds).filter((kind) => contentFields(kind as DesignedPart["kind"]).some(({ type }) => !["link", "item", "icon"].includes(type))))("%s: every field has words, and sets its own value alone", async (kind) => {
    const kinds: Record<string, object> = { paragraph: {}, heading: { level: 2, text: [] }, list: { ordered: false, items: [[]] }, icon_list: { items: [{ id: "i", text: [] }] }, quote: { text: [] }, table: { header: false, rows: [[[]]] }, notice: { tone: "error", text: [] }, tabs: { items: [] }, accordion: { items: [], level: 2 }, slides: { items: [] }, flip: { items: [] }, box: { parts: [] }, group: { parts: [] }, side_panel: { parts: [] }, hint: { text: "", parts: [] }, gallery: { items: [] }, image: { file: "x", alt: "" }, changing_text: { words: ["a"] }, video: { source: { file: "x" }, title: "" }, code: { text: "" }, button: { text: "" }, audio: { file: "x", title: "" }, shape_text: { text: "", line: "arc" }, chart: { form: "pie", title: "", rows: [{ label: "a", value: 1000 }] }, file: { file: PICTURES[0] }, icon: { icon: { name: "star" } }, countdown: { until: "2030-01-01T00:00:00Z", units: ["days"], then: { hide: true } }, compare: { before: { file: PICTURES[0], alt: "a", label: "b" }, after: { file: PICTURES[1], alt: "a", label: "b" } }, map: { places: [{ name: "a", latitude: 1, longitude: 1 }], zoom: 3 }, listing: { listing: "news" }, menu: { menu: "main" }, terms: { vocabulary: "tags" }, item: { field: "body" }, rating: { value: 1000, of: 5000 } };
    const canvas = open({ parts: [{ kind, id: "x", ...kinds[kind] } as unknown as DesignedPart] });
    select(canvas, "x");
    tab("Content");
    const fields = contentFields(kind as DesignedPart["kind"]);
    expect(settings().queryByText(/^admin-design/)).toBeNull();
    for (const control of [...document.querySelectorAll<HTMLElement>('[data-region="right"] [role=tabpanel] :is(input, select, textarea)')]) {
      if (control instanceof HTMLSelectElement) {
        const last = [...control.options].at(-1)!.value;
        if (settings().queryByRole("combobox", { name: "Leads to" }) !== control) {
          fireEvent.change(control, { target: { value: last } });
        }
      } else if (control instanceof HTMLInputElement && control.type === "checkbox") {
        fireEvent.click(control);
      } else {
        fireEvent.change(control, { target: { value: control.getAttribute("type") === "number" || control.getAttribute("type") === "range" ? "2" : "words" } });
      }
      await act(async () => { await Promise.resolve(); });
    }
    const part = (await stored()).parts[0] as unknown as Record<string, unknown>;
    const allowed = ["kind", "id", ...Object.keys(kinds[kind] ?? {}), ...fields.map(({ key }) => key)];
    expect(Object.keys(part).filter((key) => !allowed.includes(key))).toEqual([]);
    // The last arrangement of a listing has neither rows nor pages; of strips one is open anyway; titles on a ring are nowhere else; what opens large does not go on in a corner; and "no heading", the last choice, is none.
    const none = kind === "listing" ? ["across", "pages"] : kind === "accordion" ? ["one_open"] : kind === "tabs" ? ["at_side", "folds_on"] : kind === "video" ? ["corner"] : ["item", "changing_text"].includes(kind) ? ["level"] : [];
    expect(fields.filter(({ key, type }) => !["link", "file", "icon", "small"].includes(type) && !none.includes(key) && part[key] === undefined).map(({ key }) => key)).toEqual([]);
  });

  it("says which panels are open at first, and one of them when only one may be", async () => {
    const item = (id: string, more: object = {}) => ({ id, title: id.toUpperCase(), parts: [], ...more });
    const canvas = open({ parts: [{ kind: "accordion", id: "x", level: 3, items: [item("a", { open: true }), item("b")] }] });
    select(canvas, "x");
    tab("Content");
    const box = (name: string) => settings().getByRole("checkbox", { name });
    fireEvent.click(box("B is open at first"));
    expect((await stored()).parts[0]).toMatchObject({ items: [{ open: true }, { open: true }] });
    fireEvent.click(settings().getByRole("checkbox", { name: "Only one open at a time" }));
    fireEvent.click(box("A is open at first"));
    fireEvent.click(box("A is open at first"));
    const [part] = (await stored()).parts as unknown as [{ items: object[] }];
    expect(part.items).toEqual([item("a", { open: true }), item("b")]);
  });

  it("the way to a page has an icon before it and others between", async () => {
    const canvas = open({ parts: [{ kind: "trail", id: "x" }] });
    select(canvas, "x");
    tab("Content");
    fireEvent.click(settings().getByRole("button", { name: "Icon between the pages: No icon" }));
    fireEvent.click(settings().getByRole("button", { name: "Star" }));
    expect((await stored()).parts[0]).toEqual({ kind: "trail", id: "x", between: { name: "star" } });
  });

  it("cards of a listing stand beside one another, and entries show what is ticked, in its order", async () => {
    const canvas = open({ parts: [{ kind: "listing", id: "x", listing: "news" }] });
    select(canvas, "x");
    tab("Content");
    expect(settings().queryByRole("spinbutton", { name: /^Beside one another/ })).toBeNull();
    fireEvent.change(settings().getByRole("combobox", { name: "Arranged" }), { target: { value: "cards" } });
    fireEvent.change(settings().getByRole("spinbutton", { name: /^Beside one another/ }), { target: { value: "4" } });
    fireEvent.click(settings().getByRole("checkbox", { name: "Title" }));
    fireEvent.click(settings().getByRole("checkbox", { name: "Picture" }));
    fireEvent.click(settings().getByRole("button", { name: "Picture: move up" }));
    expect((await stored()).parts[0]).toEqual({ kind: "listing", id: "x", listing: "news", layout: "cards", across: 4, shows: ["picture", "title"] });
    fireEvent.click(settings().getByRole("checkbox", { name: "Title" }));
    fireEvent.click(settings().getByRole("checkbox", { name: "Picture" }));
    fireEvent.change(settings().getByRole("combobox", { name: "Arranged" }), { target: { value: "" } });
    expect((await stored()).parts[0]).not.toHaveProperty("shows");
  });

  it("what moves past has no pages to turn, and what was chosen of them goes", async () => {
    const canvas = open({ parts: [{ kind: "listing", id: "x", listing: "news", pages: "more" }] });
    select(canvas, "x");
    tab("Content");
    expect(settings().getByRole("combobox", { name: "Later entries" })).toBeInTheDocument();
    fireEvent.change(settings().getByRole("combobox", { name: "Arranged" }), { target: { value: "ticker" } });
    expect(settings().queryByRole("combobox", { name: "Later entries" })).toBeNull();
    expect((await stored()).parts[0]).toEqual({ kind: "listing", id: "x", listing: "news", layout: "ticker" });
  });

  it("slides stand beside one another, fewer on a small screen", async () => {
    const canvas = open({ parts: [{ kind: "slides", id: "x", label: "S", items: [{ id: "a", title: "A", parts: [] }] }] });
    select(canvas, "x");
    tab("Content");
    const number = (name: string) => settings().getByRole("spinbutton", { name: `${name}, number` });
    fireEvent.change(number("Beside one another"), { target: { value: "3" } });
    fireEvent.change(number("Beside one another: Phone"), { target: { value: "1" } });
    expect((await stored()).parts[0]).toMatchObject({ across: 3, across_on: { phone: 1 } });
    expect(canvas.part("x")).toHaveClass("part-carousel--across-3", "part-carousel--on-phone-1");
    fireEvent.change(number("Beside one another: Phone"), { target: { value: "" } });
    fireEvent.blur(number("Beside one another: Phone"));
    expect((await stored()).parts[0]).not.toHaveProperty("across_on");
  });

  it("panels become strips, each with a picture", async () => {
    const canvas = open({ parts: [{ kind: "accordion", id: "x", level: null, items: [{ id: "a", title: "Boats", open: true, parts: [] }, { id: "b", title: "Sails", parts: [] }] }] });
    select(canvas, "x");
    tab("Content");
    expect(settings().queryByRole("group", { name: "Picture of Boats" })).toBeNull();
    fireEvent.click(settings().getByRole("checkbox", { name: "As strips beside one another, one of them wide" }));
    expect(canvas.part("x")).toHaveClass("part-accordion--strips");
    // Of strips one is open.
    fireEvent.click(settings().getByRole("checkbox", { name: "Sails is open at first" }));
    const [part] = (await stored()).parts;
    expect(part).toMatchObject({ strips: true, items: [{ id: "a", title: "Boats", parts: [] }, { id: "b", open: true }] });
    expect(part).not.toHaveProperty("items.0.open");
  });

  it("the lines of an icon are drawn, and each start keeps only what it needs", async () => {
    const canvas = open({ parts: [{ kind: "icon", id: "x", icon: { name: "star" } }] });
    select(canvas, "x");
    tab("Content");
    const choose = (name: string, value: string) => { fireEvent.change(settings().getByRole("combobox", { name }), { target: { value } }); };
    choose("Its lines are drawn", "seen");
    fireEvent.change(settings().getByRole("spinbutton", { name: "How long it takes, number" }), { target: { value: "2" } });
    fireEvent.click(settings().getByRole("checkbox", { name: "Again each time it comes into view" }));
    choose("Tinted inside", "after");
    expect((await stored()).parts[0]).toMatchObject({ draws: { when: "seen", time: 2000, again: true, filled: "after" } });
    expect(canvas.part("x").querySelector(".draws--filled-after")).not.toBeNull();
    fireEvent.click(settings().getByRole("checkbox", { name: "Again each time it comes into view" }));
    choose("Tinted inside", "");
    choose("Its lines are drawn", "hover");
    expect((await stored()).parts[0]).toMatchObject({ draws: { when: "hover", time: 2000 } });
    choose("Its lines are drawn", "scroll");
    expect((await stored()).parts[0]).toHaveProperty("draws", { when: "scroll" });
    choose("Its lines are drawn", "");
    expect((await stored()).parts[0]).not.toHaveProperty("draws");
  });

  it("an icon list gets entries with icons, another order, and one less; words with marks are left to the page", async () => {
    const canvas = open({ parts: [{ kind: "icon_list", id: "x", items: [{ id: "i", text: [{ text: "Rye" }] }, { id: "j", text: [{ text: "Oat", marks: ["strong"] }] }] }] });
    select(canvas, "x");
    tab("Content");
    fireEvent.click(settings().getByRole("button", { name: "Icon of Rye: No icon" }));
    fireEvent.click(settings().getByRole("button", { name: "Star" }));
    expect(settings().getAllByRole("textbox")).toHaveLength(1);
    fireEvent.change(settings().getByRole("textbox", { name: "Text" }), { target: { value: "Rye bread" } });
    fireEvent.click(settings().getByRole("button", { name: "Add another" }));
    fireEvent.click(settings().getByRole("button", { name: "Move Oat up" }));
    // The icons that were open went with their row.
    expect(settings().getAllByRole("button", { expanded: true }).map((one) => one.getAttribute("aria-label"))).toEqual(["Icon of Rye bread: Star"]);
    const items = async () => ((await stored()).parts[0] as Extract<DesignedPart, { kind: "icon_list" }>).items;
    expect(await items()).toMatchObject([{ id: "j", text: [{ text: "Oat", marks: ["strong"] }] }, { id: "i", icon: { name: "star" }, text: [{ text: "Rye bread" }] }, { icon: { name: "check" } }]);
    fireEvent.click(settings().getByRole("button", { name: "No icon" }));
    fireEvent.click(settings().getByRole("button", { name: "Remove Oat" }));
    fireEvent.change(settings().getAllByRole("textbox", { name: "Text" })[0]!, { target: { value: "" } });
    expect((await items())[0]).toEqual({ id: "i", text: [] });
  });

  it("a table's cells are written where they stand, and its rows and columns ordered beside", async () => {
    const word = (text: string) => [{ text }];
    const canvas = open({ parts: [{ kind: "table", id: "x", header: true, rows: [[word("Bread"), word("Price")], [word("Rye"), []]] }] });
    select(canvas, "x");
    tab("Content");
    fireEvent.doubleClick(canvas.part("x").querySelectorAll("td")[1]!);
    const cell = (index: number) => canvas.part("x").querySelector<HTMLElement>(`[id="text-x-${index}"]`)!;
    const write = (index: number, text: string) => { cell(index).textContent = text; fireEvent.input(cell(index)); };
    expect(canvas.part("x").querySelectorAll(".composer__text")).toHaveLength(4);
    // The cell that was pressed takes the caret.
    await waitFor(() => { expect(canvas.doc.activeElement).toBe(cell(3)); });
    write(3, "3.20");
    fireEvent.keyDown(cell(0), { key: "Tab" });
    expect(canvas.doc.activeElement).toBe(cell(1));
    fireEvent.keyDown(cell(1), { key: "Tab", shiftKey: true });
    expect(canvas.doc.activeElement).toBe(cell(0));
    fireEvent.keyDown(cell(0), { key: "Enter" });
    expect(canvas.doc.activeElement).toBe(cell(2));
    // Below the last row there is a new one.
    fireEvent.keyDown(cell(2), { key: "Enter" });
    expect(canvas.doc.activeElement).toBe(cell(4));
    write(4, "Oat");
    const rows = async () => ((await stored()).parts[0] as Extract<DesignedPart, { kind: "table" }>).rows;
    expect(await rows()).toEqual([[word("Bread"), word("Price")], [word("Rye"), word("3.20")], [word("Oat"), []]]);
    fireEvent.keyDown(cell(5), { key: "Tab" });
    expect(canvas.part("x").querySelector(".composer__text")).toBeNull();
    fireEvent.click(settings().getByRole("button", { name: "Move Oat up" }));
    fireEvent.click(settings().getByRole("button", { name: "Add a column" }));
    fireEvent.click(settings().getByRole("button", { name: "Move Price up" }));
    fireEvent.click(settings().getByRole("button", { name: "Remove Column 3" }));
    fireEvent.click(settings().getByRole("button", { name: "Add a row" }));
    fireEvent.click(settings().getByRole("button", { name: "Remove 3.20" }));
    expect(await rows()).toEqual([[word("Price"), word("Bread")], [[], word("Oat")], [word("3.20"), word("Rye")], [[], []]].filter((_, at) => at !== 2));
  });

  it("a paragraph's first letter has looks of its own, beside the first lines too", async () => {
    const canvas = open({ parts: [{ kind: "paragraph", id: "p", text: [{ text: "Bread" }] }] });
    select(canvas, "p");
    fireEvent.change(settings().getByRole("combobox", { name: "Which piece" }), { target: { value: "first_letter" } });
    expect(property("width")).toBeNull();
    fireEvent.click(within(property("drop")).getByRole("radio", { name: "Yes" }));
    expect(canvas.part("p")).toHaveClass("l-first_letter-p");
    expect(canvas.rules()).toContain(".l-first_letter-p::first-letter");
    expect(await stored()).toMatchObject({ design: { parts: { p: { styles: { first_letter: { base: { drop: "yes" } } } } } } });
  });

  it("a film or pictures that take turns are chosen for behind a box, one at a time and for every screen alike", async () => {
    const canvas = open({ parts: [{ kind: "box", id: "b", parts: [{ kind: "heading", id: "h", level: 2, text: [{ text: "Bread" }] }] }] });
    select(canvas, "b");
    const background = () => within(property("background"));
    const choose = async (press: string, title: string, names: string[]) => {
      fireEvent.click(background().getByRole("button", { name: press }));
      const library = within(screen.getByRole("dialog", { name: title }));
      for (const name of names) {
        fireEvent.click(await library.findByRole("button", { name }));
      }
      return library;
    };
    await choose("Add a film", "Add a film", ["baking.mp4"]);
    const [film] = FILES.filter(({ mime }) => mime === "video/mp4").map(({ id }) => id);
    expect(background().getByRole("button", { name: "Add a slideshow" })).toBeDisabled();
    fireEvent.click(background().getByRole("checkbox", { name: "Phone" }));
    expect(await stored()).toMatchObject({ design: { parts: { b: { styles: { self: { base: { background: [{ film: { file: film, not_on: ["phone"] } }] } } } } } } });
    fireEvent.click(background().getByRole("checkbox", { name: "Phone" }));
    fireEvent.click(background().getByRole("button", { name: "Remove Film" }));

    const library = await choose("Add a slideshow", "Add a slideshow", ["bread.jpg"]);
    expect(library.getByRole("button", { name: "Add the chosen (1)" })).toBeDisabled();
    fireEvent.click(library.getByRole("button", { name: "oven.jpg" }));
    fireEvent.click(library.getByRole("button", { name: "Add the chosen (2)" }));
    fireEvent.click(background().getByRole("button", { name: /^Move .+ 1 down$/ }));
    expect(background().getAllByRole("button", { name: /^Remove Picture \d$|^Remove Image \d$/ }).every((one) => (one as HTMLButtonElement).disabled)).toBe(true);
    await choose("Add pictures", "Add pictures", ["bread.jpg"]);
    fireEvent.click(within(screen.getByRole("dialog", { name: "Add pictures" })).getByRole("button", { name: "Add the chosen (1)" }));
    expect(await stored()).toMatchObject({ design: { parts: { b: { styles: { self: { base: { background: [{ slideshow: { files: [PICTURES[1], PICTURES[0], PICTURES[0]], every: 6000 } }] } } } } } } });
    // What is there can still be taken away on a phone's screen; nothing that moves is offered there, nor behind a heading.
    fireEvent.click(background().getByRole("button", { name: "Remove Slideshow" }));
    expect(background().getByRole("button", { name: "Add a film" })).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: "Phone" }));
    expect(background().queryByRole("button", { name: "Add a film" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Wide screen" }));
    select(canvas, "h");
    unfold("Background");
    expect(background().getByRole("button", { name: "Add a picture" })).toBeEnabled();
    expect(background().queryByRole("button", { name: "Add a slideshow" })).toBeNull();
  });

  it("says next to an empty description what is missing, and keeps the rest", async () => {
    const canvas = open({ parts: [{ kind: "image", id: "i", file: PICTURES[0], alt: "Bread" }, { kind: "gallery", id: "g", items: [{ id: "a", file: PICTURES[0], alt: "Bread" }] }] });
    const missing = /^Say in a few words what the picture shows\. The page cannot be published without it\.$/;
    for (const [id, name] of [["i", "Description for people who do not see it"], ["g", "What it shows"]] as const) {
      select(canvas, id);
      tab("Content");
      const words = () => settings().getByRole("textbox", { name });
      expect(words()).not.toHaveAttribute("aria-invalid");
      fireEvent.change(words(), { target: { value: "" } });
      expect(words()).toHaveAccessibleDescription(missing);
      expect(words()).toBeInvalid();
      expect(JSON.stringify(await stored())).toContain('"alt":""');
      fireEvent.change(words(), { target: { value: "A loaf" } });
      expect(words()).not.toHaveAttribute("aria-invalid");
      expect(settings().queryByText(missing)).toBeNull();
    }
  });

  it("a picture gets another one for small screens, and its turn to be loaded", async () => {
    const canvas = open({ parts: [{ kind: "image", id: "i", file: PICTURES[0], alt: "Bread" }] });
    select(canvas, "i");
    tab("Content");
    const small = () => within(settings().getByRole("group", { name: "Another picture on small screens" }));
    fireEvent.click(small().getByRole("button", { name: "Choose a file" }));
    fireEvent.click(await within(screen.getByRole("dialog", { name: "Another picture on small screens" })).findByRole("button", { name: "oven.jpg" }));
    // The narrowest screen first.
    expect((await stored()).parts[0]).toMatchObject({ small: { file: PICTURES[1], on: "phone" } });
    expect(canvas.part("i").querySelector("source")).toHaveAttribute("media", "(max-width: 767px)");
    fireEvent.change(settings().getByRole("combobox", { name: "Shown on this screen and smaller ones" }), { target: { value: "tablet" } });
    tab("More");
    fireEvent.change(settings().getByRole("combobox", { name: "Loading of the picture" }), { target: { value: "first" } });
    expect(await stored()).toMatchObject({ parts: [{ small: { on: "tablet" } }], design: { parts: { i: { loads: "first" } } } });
    fireEvent.change(settings().getByRole("combobox", { name: "Loading of the picture" }), { target: { value: "itself" } });
    tab("Content");
    fireEvent.click(small().getByRole("button", { name: /^Remove/ }));
    const plain = await stored();
    expect(plain.parts[0]).not.toHaveProperty("small");
    expect(JSON.stringify(plain.design ?? {})).not.toContain("loads");
  });

  it("what is open in a row of a chart goes with it, though rows have no ids; new ones begin closed", () => {
    const canvas = open({ parts: [{ kind: "chart", id: "x", form: "pie", title: "Bread", rows: [{ label: "Rye", value: 1 }, { label: "Oat", value: 2 }, { label: "Spelt", value: 3 }] }] });
    select(canvas, "x");
    tab("Content");
    const row = (label: string) => settings().getAllByRole("listitem").find((one) => one.querySelector<HTMLInputElement>("input")?.value === label);
    const opened = () => ["Rye", "Oat", "Spelt"].filter((label) => row(label)?.querySelector('[aria-expanded="true"]') instanceof HTMLElement);
    fireEvent.click(row("Rye")!.querySelector('[aria-expanded="false"]')!);
    expect(opened()).toEqual(["Rye"]);
    fireEvent.click(settings().getByRole("button", { name: "Move Rye down" }));
    expect(opened()).toEqual(["Rye"]);
    fireEvent.click(settings().getByRole("button", { name: "Remove Oat" }));
    fireEvent.click(settings().getByRole("button", { name: "Add a row" }));
    fireEvent.click(settings().getByRole("button", { name: "Move Rye down" }));
    expect(opened()).toEqual(["Rye"]);
    expect(document.querySelectorAll('.design-rows [aria-expanded="true"]')).toHaveLength(1);
  });

  it("a divider's line is drawn as a pattern, as high and thick as is wanted, and is plain again", async () => {
    const canvas = open({ parts: [{ kind: "separator", id: "x" }] });
    select(canvas, "x");
    tab("Style");
    const choose = (value: string) => { fireEvent.change(settings().getByRole("combobox", { name: "Line drawn as" }), { target: { value } }); };
    expect(settings().queryByRole("slider", { name: "Height of the drawing" })).toBeNull();
    choose("zigzag");
    fireEvent.change(settings().getByRole("slider", { name: "Height of the drawing" }), { target: { value: "24" } });
    fireEvent.change(settings().getByRole("slider", { name: "Thickness of the drawing" }), { target: { value: "5" } });
    choose("wave");
    expect(canvas.part("x").querySelector(".part-divider__pattern")).toHaveAttribute("height", "24");
    expect((await stored()).design).toEqual({ version: 1, parts: { x: { pattern: { name: "wave", height: 24, weight: 5 } } } });
    choose("");
    expect(JSON.stringify((await stored()).design ?? {})).not.toContain("pattern");
  });

  it("a box has shapes over its edges, each turned, filled and in front by itself", async () => {
    const canvas = open({ parts: [{ kind: "box", id: "x", parts: [{ kind: "spacer", id: "s" }] }] });
    select(canvas, "x");
    tab("Style");
    const edge = (name: string) => within(settings().getByRole("group", { name: `Shape of the ${name} edge` }));
    fireEvent.change(edge("upper").getByRole("combobox"), { target: { value: "slope" } });
    fireEvent.change(edge("lower").getByRole("combobox"), { target: { value: "wave" } });
    for (const box of edge("upper").getAllByRole("checkbox")) {
      fireEvent.click(box);
    }
    fireEvent.click(edge("upper").getByRole("checkbox", { name: "Over what is in the box" }));
    expect(canvas.part("x").querySelectorAll(".part-edge")).toHaveLength(2);
    expect((await stored()).design).toEqual({ version: 1, parts: { x: { edges: { top: { shape: "slope", turned: true, inverted: true }, bottom: { shape: "wave" } } } } });
    fireEvent.change(edge("upper").getByRole("combobox"), { target: { value: "" } });
    expect((await stored()).design).toEqual({ version: 1, parts: { x: { edges: { bottom: { shape: "wave" } } } } });
    fireEvent.change(edge("lower").getByRole("combobox"), { target: { value: "" } });
    expect(JSON.stringify((await stored()).design ?? {})).not.toContain("edges");
  });

  it("a name, a place to link to, a screen to hide on, and the whole look put back", async () => {
    const canvas = open();
    select(canvas, "hero");
    tab("More");
    fireEvent.change(settings().getByRole("textbox", { name: "Name in the structure" }), { target: { value: "Start" } });
    const anchor = settings().getByRole("textbox", { name: "Name for links to this place" });
    fireEvent.change(anchor, { target: { value: "Our Bread" } });
    expect(anchor).toHaveAttribute("aria-invalid", "true");
    fireEvent.change(anchor, { target: { value: "bread" } });
    fireEvent.change(settings().getByRole("combobox", { name: "What this box is" }), { target: { value: "div" } });
    fireEvent.click(settings().getByRole("checkbox", { name: "Phone" }));
    expect(canvas.rules()).toContain("(max-width:767px){.l-self-hero{opacity:.35}}");
    fireEvent.click(settings().getByRole("button", { name: "Put the whole look back" }));
    expect(said()).toBe("The look is the theme’s again");
    expect((await stored()).design).toEqual({ version: 1, parts: { hero: { name: "Start", anchor: "bread", hide_on: ["phone"] } } });
  });

  it("the page has its own: its frame, its title, its look", async () => {
    open({ parts: BAKERY.parts });
    tab("More");
    fireEvent.change(settings().getByRole("combobox", { name: "Around the page" }), { target: { value: "blank" } });
    fireEvent.click(settings().getByRole("checkbox", { name: "Hide the page title" }));
    fireEvent.click(settings().getByRole("checkbox", { name: "A line at the top fills as the page is read" }));
    fireEvent.change(settings().getByRole("combobox", { name: "Button back to the top" }), { target: { value: "ring" } });
    fireEvent.click(settings().getByRole("checkbox", { name: "Scrolling comes to rest at the beginning of a box" }));
    fireEvent.click(settings().getByRole("checkbox", { name: "A list of the boxes at the side, a dot each" }));
    expect((await stored()).design).toMatchObject({ page: { reading_bar: true, to_top: "ring", snaps: true, dots: true } });
    fireEvent.click(settings().getByRole("checkbox", { name: "A line at the top fills as the page is read" }));
    fireEvent.change(settings().getByRole("combobox", { name: "Button back to the top" }), { target: { value: "" } });
    fireEvent.click(settings().getByRole("checkbox", { name: "Scrolling comes to rest at the beginning of a box" }));
    fireEvent.click(settings().getByRole("checkbox", { name: "A list of the boxes at the side, a dot each" }));
    const off = settings().getByRole("checkbox", { name: "Show without design" });
    fireEvent.click(off);
    expect((await stored()).design).toMatchObject({ off: true, page: { frame: "blank" } });
    fireEvent.click(off);
    expect((await stored()).design).not.toHaveProperty("off");
    tab("Style");
    fireEvent.click(settings().getByRole("button", { name: /^Background:/ }));
    fireEvent.click(settings().getByRole("button", { name: "Surface" }));
    expect((await stored()).design).toEqual({ version: 1, page: { frame: "blank", hide_title: true, styles: { base: { background: [{ colour: { token: "surface" } }] } } } });
  });

  it("without the right to design there is only content", () => {
    const canvas = open(BAKERY, { may: { design: false, overlay: false, site_styles: false, starters: false } });
    select(canvas, "b1");
    expect(settings().getAllByRole("tab").map((one) => one.textContent)).toEqual(["Content"]);
    fireEvent.change(settings().getByRole("textbox", { name: "Text" }), { target: { value: "Buy" } });
    expect(canvas.part("b1")).toHaveTextContent("Buy");
  });
});

describe("how a part moves", () => {
  const motionOf = async () => (await stored()).design as { parts?: Record<string, { motion?: object; styles?: { self?: { base?: object; hover?: object } } }> };
  const choose = (name: string, value: string) => { fireEvent.change(settings().getByRole("combobox", { name }), { target: { value } }); };

  it("leans towards the mouse when asked", async () => {
    const canvas = open({ parts: BAKERY.parts });
    select(canvas, "b1");
    tab("More");
    const box = () => settings().getByRole("checkbox", { name: "Leans towards the mouse" });
    fireEvent.click(box());
    expect((await motionOf()).parts?.b1).toEqual({ tilts: true });
    fireEvent.click(box());
    expect((await motionOf()).parts?.b1).toBeUndefined();
  });

  it("arrives as chosen, with its times and the screens it stands still on, and is played on request", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => undefined, removeEventListener: () => undefined }));
    const canvas = open();
    select(canvas, "hero");
    tab("More");
    expect(settings().queryByRole("button", { name: "Play it once" })).toBeNull();
    choose("Movement on arriving", "rise");
    choose("It begins", "load");
    fireEvent.change(settings().getByRole("spinbutton", { name: "How long it takes, number" }), { target: { value: "0.8" } });
    fireEvent.change(settings().getByRole("spinbutton", { name: "Parts inside one after another, number" }), { target: { value: "0.1" } });
    const still = within(settings().getByRole("group", { name: "Stand still on" }));
    fireEvent.click(still.getByRole("checkbox", { name: "Phone" }));
    expect((await motionOf()).parts?.hero?.motion).toEqual({ name: "rise", when: "load", time: 800, each: 100, not_on: ["phone"] });
    vi.useFakeTimers();
    fireEvent.click(settings().getByRole("button", { name: "Play it once" }));
    expect(canvas.part("hero")).toHaveClass("motion", "motion-rise", "motion--load", "motion-time-8", "motion--each");
    act(() => { vi.runAllTimers(); });
    expect(canvas.part("hero")).not.toHaveClass("motion");
    vi.useRealTimers();
    fireEvent.click(still.getByRole("checkbox", { name: "Phone" }));
    choose("Movement on arriving", "");
    expect((await motionOf()).parts?.hero).not.toHaveProperty("motion");
    vi.unstubAllGlobals();
  });

  it("follows the scrolling and leaves as chosen, and forgets the rest with the last of the two", async () => {
    const canvas = open();
    select(canvas, "hero");
    tab("More");
    choose("Movement with the scrolling", "slower");
    choose("How much", "3");
    choose("On going out at the top", "fade");
    const still = within(settings().getByRole("group", { name: "Not with the scrolling on" }));
    fireEvent.click(still.getByRole("checkbox", { name: "Phone" }));
    const scrollOf = async () => ((await motionOf()).parts?.hero as { scroll?: object } | undefined)?.scroll;
    expect(await scrollOf()).toEqual({ follows: "slower", strength: 3, leaves: "fade", not_on: ["phone"] });
    fireEvent.click(still.getByRole("checkbox", { name: "Phone" }));
    choose("How much", "2");
    choose("Movement with the scrolling", "");
    expect(await scrollOf()).toEqual({ leaves: "fade" });
    choose("On going out at the top", "");
    expect(await scrollOf()).toBeUndefined();
  });

  it("is not played for someone who asks for less movement", () => {
    const canvas = open();
    vi.spyOn(canvas.part("hero").ownerDocument.defaultView!, "matchMedia").mockReturnValue({ matches: true } as MediaQueryList);
    select(canvas, "hero");
    tab("More");
    choose("Movement on arriving", "fade");
    fireEvent.click(settings().getByRole("button", { name: "Play it once" }));
    expect(canvas.part("hero")).not.toHaveClass("motion");
    expect(said()).toMatch(/less movement/);
  });

  it("moves when pointed at, by a look that can be changed and is taken away whole", async () => {
    const canvas = open({ parts: [{ kind: "button", id: "x", text: "Go" }] });
    select(canvas, "x");
    tab("More");
    const name = "Movement when pointed at";
    choose(name, "lift");
    expect((await motionOf()).parts?.x?.styles?.self).toMatchObject({ base: { speed: { time: 200 } }, hover: { shadow: [{ size: "l" }] } });
    choose(name, "fade");
    expect((await motionOf()).parts?.x?.styles?.self?.hover).toEqual({ opacity: 750 });
    expect(settings().getByRole("combobox", { name })).toHaveValue("fade");
    choose(name, "");
    expect((await motionOf()).parts?.x?.styles).toBeUndefined();
  });

  it("says when the movement is the page's own", () => {
    const canvas = open({ parts: [{ kind: "button", id: "x", text: "Go" }], design: { version: 1, parts: { x: { styles: { self: { hover: { opacity: 123 } } } } } } });
    select(canvas, "x");
    tab("More");
    const field = settings().getByRole("combobox", { name: "Movement when pointed at" });
    expect(field).toHaveValue("own");
    fireEvent.change(field, { target: { value: "own" } });
    expect(field).toHaveValue("own");
  });
});
