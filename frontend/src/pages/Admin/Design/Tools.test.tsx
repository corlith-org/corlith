/** The designer's tools, as they are reached from its window. */
import { act, createEvent, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { router } from "@inertiajs/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { uploadFile } from "../../../lib/upload";
import { dragTo, loadCanvas, type TestCanvas } from "../../../test/canvas";
import { BAKERY, designProps } from "../../../test/design";
import { renderPage } from "../../../test/harness";
import type { DesignedComposition, DesignEditProps } from "../../../types/design";
import DesignEdit from "./Edit";

vi.mock("../../../lib/upload", async (original) => ({ ...(await original<Record<string, unknown>>()), uploadFile: vi.fn() }));

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
let revisions: Response | (() => Response);
/** What the server answers for one version. */
let one: Record<string, () => Response>;
let references: () => Response;
const EARLIER: DesignedComposition = { parts: [{ kind: "paragraph", id: "last", text: [{ text: "Goodbye." }] }, { kind: "heading", id: "old", level: 2, text: [{ text: "Old" }] }] };

beforeEach(() => {
  window.localStorage.clear();
  // jsdom has no layout, so nothing to scroll.
  Element.prototype.scrollIntoView = () => undefined;
  one = { r1: () => json({ value: EARLIER, followed: null }) };
  references = () => json({ items: [{ id: "c1", title: "Opening hours", subtype: "page", published: true }] });
  revisions = () => json({ revisions: [{ id: "r1", created_at: "2026-12-01T10:00:00Z", author: "Ada", message: "First", current: true, pending: false }] });
  vi.stubGlobal(
    "fetch",
    vi.fn((url: string) => {
      const wanted = /\/design\/revisions\/(\w+)/.exec(url)?.[1];
      if (wanted !== undefined) {
        return Promise.resolve(one[wanted]?.() ?? json({}, 404));
      }
      if (url.includes("/design/revisions")) {
        return Promise.resolve(typeof revisions === "function" ? revisions() : revisions);
      }
      if (url.startsWith("/admin/references")) {
        return Promise.resolve(references());
      }
      return Promise.resolve(json({ saved_at: "2026-12-21T10:00:00Z", conflict: false }));
    }),
  );
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function open(value?: DesignedComposition, more?: Partial<DesignEditProps>, shared: object = {}): TestCanvas {
  renderPage(DesignEdit, { ...designProps(value, more), ...shared });
  return loadCanvas();
}
const said = () => screen.getByTestId("design-said").textContent;
const select = (canvas: TestCanvas, id: string) => {
  fireEvent.pointerDown(canvas.part(id), { pointerId: 1, button: 0 });
  fireEvent.pointerUp(canvas.part(id), { pointerId: 1, button: 0 });
  fireEvent.click(canvas.part(id));
};
/** What a clipboard event carries. */
function carrying(data: Record<string, string> = {}, files: File[] = []) {
  const kept = { ...data };
  return { kept, clipboardData: { files, types: Object.keys(kept), getData: (type: string) => kept[type] ?? "", setData: (type: string, text: string) => { kept[type] = text; } } };
}

describe("the clipboard on the canvas", () => {
  it("copies and pastes by the browser's own events", () => {
    const canvas = open();
    select(canvas, "last");
    const copy = carrying();
    fireEvent.copy(canvas.stop(), copy);
    expect(said()).toBe("Paragraph copied");
    expect(copy.kept["text/plain"]).toContain('"corlith":"parts"');
    fireEvent.paste(canvas.stop(), carrying(copy.kept));
    expect(canvas.ids()).toHaveLength(13);
    fireEvent.cut(canvas.stop(), carrying());
    expect(canvas.ids()).toHaveLength(12);
    fireEvent.paste(canvas.stop(), carrying({ "text/plain": "a", "text/html": "<h2>a</h2><script>1</script>" }));
    expect(screen.getByText("Left out: 1 script or style")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Keep headings, lists, bold and links" }));
    expect(canvas.doc.querySelectorAll("h2")).toHaveLength(2);
    fireEvent.click(screen.getByRole("button", { name: "Close this note" }));
    expect(screen.queryByRole("group", { name: "What was pasted" })).toBeNull();
  });

  it("hears what the browser sends to the body of the canvas, as Firefox does", () => {
    const canvas = open();
    select(canvas, "last");
    const copy = carrying();
    fireEvent.copy(canvas.doc.body, copy);
    expect(said()).toBe("Paragraph copied");
    fireEvent.paste(document.body, carrying(copy.kept));
    expect(canvas.ids()).toHaveLength(13);
  });

  it("takes a picture and words that are dropped, at the place under the pointer", () => {
    const canvas = open();
    const drop = (data: object) => ({ clientX: 500, clientY: 5, dataTransfer: { dropEffect: "", ...data } });
    const words = { types: ["text/plain"], files: [], getData: (type: string) => (type === "text/plain" ? "Dropped" : "") };
    canvas.frame.getBoundingClientRect = () => new DOMRect(0, 0, 1000, 800);
    expect(fireEvent.dragOver(canvas.part("last"), drop(words))).toBe(false);
    expect(fireEvent.drop(canvas.part("last"), drop(words))).toBe(false);
    expect(canvas.doc.body).toHaveTextContent("Dropped");
    fireEvent.drop(canvas.part("last"), drop({ types: ["Files"], files: [new File(["x"], "roll.png", { type: "image/png" })], getData: () => "" }));
    expect(within(screen.getByRole("dialog", { name: "Add a picture" })).getByText("roll.png")).toBeInTheDocument();
  });

  it("leaves fields their own, and asks what a pasted picture shows", async () => {
    const canvas = open();
    const field = screen.getByRole("searchbox", { name: "Find a part" });
    const copy = carrying();
    expect(fireEvent.copy(field, copy)).toBe(true);
    expect(fireEvent.paste(field, carrying({ "text/plain": "a" }))).toBe(true);
    expect(copy.kept).toEqual({});
    fireEvent.paste(canvas.stop(), carrying({}, [new File(["x"], "loaf.png", { type: "image/png" })]));
    const dialog = screen.getByRole("dialog", { name: "Add a picture" });
    expect(within(dialog).getByText("loaf.png")).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Add the picture" }));
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Say in a few words what the picture shows.");
    expect(within(dialog).getByRole("textbox")).toHaveFocus();
  });
});

describe("the add list", () => {
  it("is searched, adds with Enter, keeps favourites first and groups closed", async () => {
    const canvas = open();
    const user = userEvent.setup();
    const field = screen.getByRole("searchbox", { name: "Find a part" });
    await user.type(field, "gap");
    expect(within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name: "Space" })).toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(said()).toContain("Space added");
    expect(canvas.ids()).toHaveLength(13);
    const parts = screen.getByRole("list", { name: "Parts to add" });
    await user.click(within(parts).getByRole("button", { name: "Favourite: Table" }));
    expect(within(within(parts).getByRole("list", { name: "Favourites" })).getByRole("button", { name: "Table" })).toBeInTheDocument();
    expect(within(parts).getAllByRole("button", { name: "Table" })).toHaveLength(1);
    await user.click(within(parts).getByRole("button", { name: "Words" }));
    expect(within(parts).queryByRole("button", { name: "Quote" })).toBeNull();
    await user.click(within(parts).getByRole("button", { name: "Picture" }));
    expect(screen.getByRole("dialog", { name: "Add a picture" })).toBeInTheDocument();
  });
});

describe("problems", () => {
  it("are counted, and each leads to its part", async () => {
    const canvas = open({ parts: [...BAKERY.parts, { kind: "button", id: "nowhere", text: "Go" }], design: BAKERY.design });
    const button = await screen.findByRole("button", { name: "Problems: 1" }, { timeout: 5000 });
    fireEvent.click(button);
    expect(screen.getByRole("heading", { name: "Problems" })).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: /This button or link leads nowhere.*Choose in its settings/ }));
    expect(said()).toContain("Button “Go”");
    // Where it leads is set in its content, whatever tab was open.
    expect(canvas.doc.querySelector('[data-ring="nowhere"]')).not.toBeNull();
    expect(screen.getByRole("tab", { name: "Content" })).toHaveAttribute("aria-selected", "true");
    await waitFor(() => { expect(screen.getByRole("combobox", { name: "Leads to" })).toHaveFocus(); });
    fireEvent.click(screen.getByRole("button", { name: "Close Problems" }));
    expect(screen.getByRole("tab", { name: "Add" })).toBeInTheDocument();
  });
});

describe("history", () => {
  it("goes back to a step and forward again", () => {
    const canvas = open();
    select(canvas, "last");
    fireEvent.keyDown(canvas.stop(), { key: "Delete" });
    select(canvas, "pic");
    fireEvent.keyDown(canvas.stop(), { key: "Delete" });
    fireEvent.click(screen.getByRole("button", { name: "History" }));
    const session = screen.getByRole("region", { name: "This session" });
    fireEvent.click(within(session).getByRole("button", { name: "Opened the designer" }));
    expect(canvas.ids()).toHaveLength(12);
    const steps = within(session).getAllByRole("button");
    expect(steps).toHaveLength(3);
    fireEvent.click(steps[0]!);
    expect(canvas.ids()).toHaveLength(10);
  });

  it("compares a saved version, shows it, and brings it back without losing the present work", async () => {
    const canvas = open();
    fireEvent.click(screen.getByRole("button", { name: "History" }));
    fireEvent.click(await screen.findByRole("button", { name: /Ada · First/ }));
    expect(await screen.findByText("6 differences")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Heading “Old” ?removed/ })).toBeInTheDocument();
    await waitFor(() => { expect(document.querySelectorAll("iframe")).toHaveLength(2); });
    expect(canvas.ids()).toHaveLength(12);
    fireEvent.click(screen.getByRole("button", { name: "Bring this version back" }));
    fireEvent.click(within(screen.getByRole("dialog", { name: "Bring this version back?" })).getByRole("button", { name: "Bring this version back" }));
    expect(canvas.ids()).toEqual(["last", "old"]);
    expect(document.querySelectorAll("iframe")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: /^Undo: bring back/ }));
    expect(canvas.ids()).toHaveLength(12);
  });

  it("says when versions cannot be had", async () => {
    revisions = () => json({}, 404);
    open();
    fireEvent.click(screen.getByRole("button", { name: "History" }));
    expect(await screen.findByText("Saved versions cannot be shown here yet.")).toHaveAttribute("role", "alert");
    revisions = () => json({ revisions: [] });
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("No version has been saved yet.")).toBeInTheDocument();
  });
});

describe("saved versions", () => {
  const saved = (id: string, day: number, more: object = {}) => ({ id, created_at: `2026-12-0${day}T10:00:00Z`, author: "Ada", message: id, current: false, pending: false, ...more });
  const openVersion = async (name: RegExp) => {
    fireEvent.click(screen.getByRole("button", { name: "History" }));
    fireEvent.click(await screen.findByRole("button", { name }));
  };

  it.each<[string, () => Response, string]>([
    ["made by a newer designer", () => json({ value: { parts: [], design: { version: 2, layers: [] } } }), "This version was made with a newer designer, and cannot be shown here."],
    ["with a kind of part from a newer one", () => json({ value: { parts: [{ kind: "box", id: "a", parts: [{ kind: "hologram", id: "b" }] }] } }), "This version was made with a newer designer, and cannot be shown here."],
    ["that follows a newer design", () => json({ value: { parts: [], design: { version: 1, follow: true } }, followed: { version: 7 } }), "This version was made with a newer designer, and cannot be shown here."],
    ["that is no page", () => json({ value: "<p>old</p>" }), "This version cannot be read."],
    ["with a hole in it", () => json({ value: { parts: [null] } }), "This version cannot be read."],
    ["that breaks off", () => new Response('{"value":{"parts":[', { status: 200 }), "The saved versions could not be loaded."],
    ["that is gone", () => json({}, 404), "Saved versions cannot be shown here yet."],
    ["asked for when signed out", () => json({}, 401), "You are signed out. Sign in again to see the saved versions."],
  ])("a version %s says so, and the present work stays", async (_name, answer, why) => {
    one.r1 = answer;
    const canvas = open();
    await openVersion(/Ada · First/);
    expect(await screen.findByText(why)).toHaveAttribute("role", "alert");
    expect(screen.queryByRole("button", { name: "Bring this version back" })).toBeNull();
    expect(document.querySelectorAll("iframe")).toHaveLength(1);
    expect(canvas.ids()).toHaveLength(12);
    fireEvent.click(screen.getByRole("button", { name: "All versions" }));
    await waitFor(() => { expect(screen.getByRole("button", { name: /Ada · First/ })).toHaveFocus(); });
  });

  it("two saved ones are compared from the older to the newer, whichever is opened, and one that fails can be left", async () => {
    const NEWER: DesignedComposition = { parts: [{ kind: "paragraph", id: "last", text: [{ text: "Goodbye." }] }, { kind: "box", id: "new", parts: [{ kind: "spacer", id: "gap" }] }], design: { version: 1, page: { frame: "blank" } } };
    revisions = () => json({ revisions: [saved("r3", 3, { author: null, message: "", pending: true }), saved("r2", 2), saved("r1", 1)] });
    one = { r1: () => json({ value: EARLIER }), r3: () => json({ value: NEWER }) };
    open();
    await openVersion(/Waiting.*Unknown author/);
    expect(screen.getByText("Unknown author")).toBeInTheDocument();
    const other = screen.getByRole("combobox", { name: "Compare with" });
    const [, second, first] = within(other).getAllByRole("option");
    fireEvent.change(other, { target: { value: "r2" } });
    expect(await screen.findByText("Saved versions cannot be shown here yet.")).toHaveAttribute("role", "alert");
    fireEvent.change(other, { target: { value: "r1" } });
    expect(await screen.findByText("3 differences")).toBeInTheDocument();
    expect(screen.queryByText("Saved versions cannot be shown here yet.")).toBeNull();
    expect(second).toHaveValue("r2");
    expect(first).toHaveValue("r1");
    expect(screen.getByText("Settings of the page changed")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Box ?added, with 1 part inside/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Heading “Old” ?removed/ })).toBeInTheDocument();
    // What only the other one has is shown there.
    const sides = screen.getAllByRole("radio");
    expect(sides[0]).toBeChecked();
    fireEvent.click(screen.getByRole("button", { name: /Heading “Old” ?removed/ }));
    expect(sides[1]).toBeChecked();
    fireEvent.click(screen.getByRole("button", { name: /Box ?added/ }));
    expect(sides[0]).toBeChecked();
    fireEvent.click(sides[1]!);
    expect(sides[1]).toBeChecked();
    // The other way round it is still the newer that has the box.
    fireEvent.click(screen.getByRole("button", { name: "All versions" }));
    fireEvent.click(screen.getByRole("button", { name: /Ada · r1/ }));
    fireEvent.change(screen.getByRole("combobox", { name: "Compare with" }), { target: { value: "r3" } });
    expect(await screen.findByRole("button", { name: /Box ?added/ })).toBeInTheDocument();
  });

  it("the version is drawn with the site's sheets, what differs outlined, and nothing in it can be pressed", async () => {
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(500);
    open(undefined, { item: { ...designProps().item, language: "ar" } }, { language: { code: "en", dir: "ltr", enabled: [{ code: "en", name: "English", dir: "ltr" }, { code: "ar", name: "Arabic", dir: "rtl" }] } });
    await openVersion(/Ada · First/);
    await screen.findByText("6 differences");
    const frame = await screen.findByTitle<HTMLIFrameElement>(/^Version of/);
    const version = loadCanvas(frame);
    expect(version.ids()).toEqual(["last", "old"]);
    expect(version.doc.documentElement).toHaveAttribute("dir", "rtl");
    expect(version.doc.documentElement).toHaveAttribute("lang", "ar");
    expect([...version.doc.querySelectorAll("link")].map((link) => link.getAttribute("href")?.replace(/^https?:\/\/[^/]+/, ""))).toEqual(expect.arrayContaining(["/tokens.css", "/theme.css"]));
    expect(version.doc.querySelector(".canvas-page")).toHaveAttribute("inert");
    expect(version.rules()).toMatch(/\[data-part="old"\]\{outline:3px dotted/);
    // Wider than the room there is: made smaller, not cut.
    expect(frame.style.transform).toMatch(/^scale\(0\.\d+\)$/);
    const seen: string[] = [];
    version.doc.defaultView!.Element.prototype.scrollIntoView = function (this: Element) { seen.push(this.getAttribute("data-part") ?? ""); };
    fireEvent.click(screen.getByRole("button", { name: /Heading “Old” ?removed/ }));
    await waitFor(() => { expect(seen).toEqual(["old"]); });
  });

  it("an empty version says that it is empty", async () => {
    one.r1 = () => json({ value: { parts: [] } });
    open();
    await openVersion(/Ada · First/);
    await screen.findByRole("button", { name: "Bring this version back" });
    expect(loadCanvas(await screen.findByTitle<HTMLIFrameElement>(/^Version of/)).doc.body).toHaveTextContent("There is nothing on the page yet.");
  });

  it("someone who may change only the content may look, and is told why no more", async () => {
    open(undefined, { may: { design: false, overlay: false, site_styles: false, starters: false } });
    await openVersion(/Ada · First/);
    expect(await screen.findByRole("button", { name: "Bring this version back" })).toBeDisabled();
    expect(screen.getByText("You may change the content of this page, not its structure or its look.")).toBeInTheDocument();
  });

  it("a translation is told that only the parts come back", async () => {
    const canvas = open({ parts: BAKERY.parts, design: { version: 1, follow: true } }, { followed: { version: 1 } });
    await openVersion(/Ada · First/);
    fireEvent.click(await screen.findByRole("button", { name: "Bring this version back" }));
    const dialog = screen.getByRole("dialog", { name: "Bring this version back?" });
    expect(dialog).toHaveTextContent("the look stays that of the original");
    fireEvent.click(within(dialog).getByRole("button", { name: "Bring this version back" }));
    expect(canvas.ids()).toEqual(["last", "old"]);
  });

  it("an answer that comes after the panel was closed changes nothing", async () => {
    let answer: (response: Response) => void = () => undefined;
    vi.stubGlobal("fetch", vi.fn((_url: string, { signal }: RequestInit = {}) => new Promise<Response>((resolve, reject) => { answer = resolve; signal?.addEventListener("abort", () => { reject(new DOMException("stopped", "AbortError")); }); })));
    open();
    fireEvent.click(screen.getByRole("button", { name: "History" }));
    expect(screen.getByText("Loading…")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Close History" }));
    await act(async () => { answer(json({ revisions: [] })); await Promise.resolve(); });
    expect(screen.queryByText("The saved versions could not be loaded.")).toBeNull();
    expect(screen.getByRole("tab", { name: "Add" })).toBeInTheDocument();
  });
});

describe("the add list by keys", () => {
  const parts = () => screen.getByRole("list", { name: "Parts to add" });
  const buttons = () => [...parts().querySelectorAll<HTMLElement>(".design-add__part")];
  const key = (name: string, more: object = {}) => fireEvent.keyDown(document.activeElement!, { key: name, ...more });
  /** Three in a row, as the panel shows them. */
  const inRows = () => { buttons().forEach((button, index) => { button.getBoundingClientRect = () => new DOMRect((index % 3) * 100, Math.floor(index / 3) * 50, 90, 40); }); };

  it("the arrows go by what is beside, above and below; Home and End to the ends", () => {
    open();
    inRows();
    const all = buttons();
    const at = () => all.indexOf(document.activeElement as HTMLElement);
    fireEvent.keyDown(screen.getByRole("searchbox", { name: "Find a part" }), { key: "ArrowDown" });
    expect(at()).toBe(0);
    const path = ["ArrowRight", "ArrowDown", "ArrowDown", "ArrowUp", "ArrowLeft", "End", "ArrowDown", "Home", "ArrowUp"].map((name) => { key(name); return at(); });
    // Nothing is below the last or above the first: the focus stays.
    expect(path).toEqual([1, 4, 7, 4, 3, all.length - 1, all.length - 1, 0, 0]);
    parts().style.direction = "rtl";
    key("ArrowLeft");
    expect(at()).toBe(1);
  });

  it("a letter goes on in the field; keys with Ctrl and Space do not", () => {
    open();
    const field = screen.getByRole("searchbox", { name: "Find a part" });
    buttons()[0]!.focus();
    key("c", { ctrlKey: true });
    key(" ");
    expect(field).toHaveValue("");
    key("q");
    expect(field).toHaveValue("q");
    expect(field).toHaveFocus();
    fireEvent.change(field, { target: { value: "no such part" } });
    expect(screen.getByText("No part is called that")).not.toHaveClass("visually-hidden");
    key("ArrowDown");
    expect(field).toHaveFocus();
    key("Enter");
    key("Escape");
    expect(field).toHaveValue("");
  });

  it("Enter that ends a word written with an input method adds nothing", () => {
    const canvas = open();
    const field = screen.getByRole("searchbox", { name: "Find a part" });
    fireEvent.change(field, { target: { value: "table" } });
    fireEvent.keyDown(field, { key: "Enter", isComposing: true });
    expect(canvas.ids()).toHaveLength(12);
    fireEvent.keyDown(field, { key: "Enter" });
    expect(canvas.ids()).toHaveLength(13);
  });

  it("“Add here” is left with Escape, from a part and from the field", () => {
    const canvas = open();
    for (const from of ["part", "field"]) {
      fireEvent.contextMenu(canvas.part("hero"));
      fireEvent.click(screen.getByRole("menuitem", { name: "Add a part inside" }));
      expect(screen.getByRole("button", { name: "Choose another place" })).toBeInTheDocument();
      if (from === "field") {
        screen.getByRole("searchbox", { name: "Find a part" }).focus();
      }
      key("Escape");
      expect(screen.queryByRole("button", { name: "Choose another place" })).toBeNull();
    }
    expect(canvas.ids()).toHaveLength(12);
  });

  it("a part dragged from the list lands where it is let go, or nowhere", async () => {
    const canvas = open();
    const quote = within(parts()).getByRole("button", { name: "Quote" });
    await dragTo(quote, { x: 500, y: 1 });
    expect(canvas.ids()).toHaveLength(13);
    expect(said()).toContain("Quote added");
    await dragTo(within(parts()).getByRole("button", { name: "Quote" }), { x: 500, y: 5000 });
    expect(canvas.ids()).toHaveLength(13);
  });
});

describe("a new picture", () => {
  const upload = vi.mocked(uploadFile);
  const stored = (more: object = {}) => ({ id: "0190a000-0000-7000-8000-0000000000bb", filename: "roll.png", image: true, ...more }) as Awaited<ReturnType<typeof uploadFile>>;
  const start = () => {
    const canvas = open();
    const button = within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name: "Picture" });
    fireEvent.pointerDown(button, { pointerId: 1, button: 0 });
    fireEvent.pointerUp(button, { pointerId: 1, button: 0 });
    fireEvent.click(button);
    const dialog = within(screen.getByRole("dialog", { name: "Add a picture" }));
    const send = () => { fireEvent.click(dialog.getByRole("button", { name: "Add the picture" })); };
    return { canvas, dialog, send };
  };
  const fill = (dialog: ReturnType<typeof start>["dialog"]) => {
    fireEvent.change(dialog.getByLabelText("Picture file"), { target: { files: [new File(["x"], "roll.png", { type: "image/png" })] } });
    fireEvent.change(dialog.getByRole("textbox"), { target: { value: " A roll " } });
  };
  beforeEach(() => { upload.mockReset(); });

  it("needs a file, shows how far it is, and is put on the page with its words", async () => {
    const { canvas, dialog, send } = start();
    send();
    expect(dialog.getByRole("alert")).toHaveTextContent("Choose a picture file first.");
    expect(dialog.getByLabelText("Picture file")).toHaveAccessibleDescription("Choose a picture file first.");
    fill(dialog);
    expect(dialog.queryByRole("alert")).toBeNull();
    let arrive: () => void = () => undefined;
    upload.mockImplementation((_rules, _file, options) => new Promise((resolve) => { options?.onProgress?.(0.5); arrive = () => { resolve(stored()); }; }));
    send();
    expect(dialog.getByRole("progressbar")).toHaveAttribute("value", "0.5");
    expect(dialog.getByRole("button", { name: "Add the picture" })).toBeDisabled();
    await act(async () => { arrive(); await Promise.resolve(); });
    expect(canvas.ids()).toHaveLength(13);
    expect(screen.queryByRole("dialog", { name: "Add a picture" })).toBeNull();
    const copy = carrying();
    fireEvent.copy(canvas.stop(), copy);
    expect(JSON.parse(copy.kept["text/plain"] ?? "")).toMatchObject({ parts: [{ kind: "image", file: stored().id, alt: "A roll" }] });
  });

  it("says why a file was not taken, and lets another be chosen", async () => {
    const { canvas, dialog, send } = start();
    fill(dialog);
    upload.mockResolvedValueOnce(stored({ image: false, filename: "roll.pdf" }));
    send();
    expect(await dialog.findByRole("alert")).toHaveTextContent("roll.pdf");
    upload.mockRejectedValueOnce(new Error("offline"));
    send();
    await waitFor(() => { expect(dialog.getByRole("alert")).not.toHaveTextContent("roll.pdf"); });
    fireEvent.change(dialog.getByLabelText("Picture file"), { target: { files: [] } });
    send();
    expect(dialog.getByRole("alert")).toHaveTextContent("Choose a picture file first.");
    expect(canvas.ids()).toHaveLength(12);
  });

  it("is not added after its dialog was closed", async () => {
    const { canvas, dialog, send } = start();
    fill(dialog);
    let arrive: () => void = () => undefined;
    upload.mockImplementation(() => new Promise((resolve) => { arrive = () => { resolve(stored()); }; }));
    send();
    fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    await act(async () => { arrive(); await Promise.resolve(); });
    expect(canvas.ids()).toHaveLength(12);
  });
});

describe("pressing and dropping what is not the page's", () => {
  const drop = (data: object) => ({ clientX: 500, clientY: 5, dataTransfer: { dropEffect: "", types: ["text/plain"], files: [], getData: (type: string) => (type === "text/plain" ? "Dropped" : ""), ...data } });
  const READER = { may: { design: false, overlay: false, site_styles: false, starters: false } };

  it("chosen words of the editor itself are copied by the browser; an empty page copies nothing", () => {
    const canvas = open({ parts: [] });
    const copy = carrying();
    fireEvent.copy(canvas.stop(), copy);
    expect(copy.kept).toEqual({});
    fireEvent.cut(canvas.stop(), copy);
    expect(copy.kept).toEqual({});
    const title = screen.getByRole("heading", { level: 1 });
    document.getSelection()!.selectAllChildren(title);
    expect(fireEvent.copy(title, copy)).toBe(true);
    document.getSelection()!.removeAllRanges();
  });

  it("the whole page is copied when nothing is selected, and that is said", () => {
    const canvas = open();
    const copy = carrying();
    fireEvent.copy(canvas.stop(), copy);
    expect(said()).toBe("The whole page is copied");
    expect(JSON.parse(copy.kept["text/plain"] ?? "")).toMatchObject({ corlith: "parts", version: 1 });
  });

  it("someone who may change only the content cuts and drops nothing", () => {
    const canvas = open(undefined, READER);
    select(canvas, "last");
    fireEvent.cut(canvas.stop(), carrying());
    expect(said()).toContain("not its structure");
    const over = drop({});
    fireEvent.dragOver(canvas.part("last"), over);
    expect(over.dataTransfer.dropEffect).toBe("none");
    // Still not the browser's to open in the place of the editor.
    expect(fireEvent.drop(canvas.part("last"), drop({}))).toBe(false);
    expect(canvas.ids()).toHaveLength(12);
    expect(canvas.doc.body).not.toHaveTextContent("Dropped");
  });

  it("a drop beside the page, on a field or of something else changes nothing", () => {
    const canvas = open();
    // jsdom knows no drag events, so nothing of their place either.
    const beside = createEvent.drop(screen.getByRole("heading", { level: 1 }), drop({}));
    Object.defineProperties(beside, { clientX: { value: 5000 }, clientY: { value: 5 } });
    expect(fireEvent(screen.getByRole("heading", { level: 1 }), beside)).toBe(false);
    expect(fireEvent.drop(screen.getByRole("searchbox", { name: "Find a part" }), drop({}))).toBe(true);
    expect(fireEvent.dragOver(canvas.part("last"), drop({ types: ["application/x-own"] }))).toBe(true);
    expect(fireEvent.drop(canvas.part("last"), drop({ types: ["application/x-own"] }))).toBe(true);
    fireEvent.dragLeave(canvas.part("last"));
    expect(canvas.ids()).toHaveLength(12);
  });

  it("parts pasted while a text is edited are parts; words are the text's", () => {
    const canvas = open();
    select(canvas, "pic");
    const copy = carrying();
    fireEvent.copy(canvas.stop(), copy);
    select(canvas, "last");
    fireEvent.keyDown(canvas.stop(), { key: "Enter" });
    const text = canvas.doc.querySelector<HTMLElement>("[contenteditable]")!;
    fireEvent.paste(text, carrying({ "text/plain": "words" }));
    expect(canvas.ids()).toHaveLength(12);
    fireEvent.paste(text, carrying(copy.kept));
    expect(canvas.ids()).toHaveLength(13);
    expect(canvas.doc.querySelector("[contenteditable]")).toBeNull();
  });
});

describe("the finder at its edges", () => {
  const find = (text: string) => {
    fireEvent.click(screen.getByRole("button", { name: "Find anything" }));
    const field = screen.getByRole("combobox", { name: "Find a part, a command or a page" });
    fireEvent.change(field, { target: { value: text } });
    return field;
  };
  const options = () => within(screen.getByRole("listbox")).getAllByRole("option");
  const chosen = () => within(screen.getByRole("listbox")).getByRole("option", { selected: true }).textContent;

  it("says that nothing was found, and when other content could not be searched", async () => {
    references = () => json({}, 500);
    open();
    const field = find("zzzz");
    expect(await screen.findByText("Other content could not be searched.")).toBeInTheDocument();
    expect(screen.getByText("Nothing found")).toHaveAttribute("role", "status");
    fireEvent.keyDown(field, { key: "ArrowDown" });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(field).toBeInTheDocument();
  });

  it("the arrows go round, the pointer chooses, and Enter of an input method does not", () => {
    open();
    const field = find("");
    const all = options().map((option) => option.textContent);
    fireEvent.keyDown(field, { key: "ArrowUp" });
    expect(chosen()).toBe(all.at(-1));
    fireEvent.keyDown(field, { key: "ArrowDown" });
    expect(chosen()).toBe(all[0]);
    fireEvent.pointerMove(options()[2]!);
    fireEvent.pointerMove(options()[2]!);
    expect(chosen()).toBe(all[2]);
    fireEvent.keyDown(field, { key: "Enter", isComposing: true });
    fireEvent.keyDown(field, { key: "a" });
    expect(field).toBeInTheDocument();
  });

  it("content of another kind opens in its form, and this page is not offered", async () => {
    const visit = vi.spyOn(router, "visit").mockImplementation(() => undefined);
    references = () => json({ items: [{ id: "n1", title: "Bakery news", subtype: "article", published: false }, { id: designProps().item.id, title: "Bakery itself", subtype: "page", published: true }] });
    open();
    find("bakery");
    const option = await screen.findByRole("option", { name: /Bakery news/ });
    expect(option).toHaveTextContent("Unpublished");
    expect(screen.queryByRole("option", { name: /Bakery itself/ })).toBeNull();
    fireEvent.click(option);
    await waitFor(() => { expect(visit).toHaveBeenCalledWith("/admin/content/content/n1"); });
  });

  it("adds a part, or asks for the picture first; not for someone who may not", async () => {
    const canvas = open();
    find("add quote");
    fireEvent.click(screen.getByRole("option", { name: "Add Quote" }));
    await waitFor(() => { expect(canvas.ids()).toHaveLength(13); });
    find("add picture");
    fireEvent.click(screen.getByRole("option", { name: "Add Picture" }));
    expect(await screen.findByRole("dialog", { name: "Add a picture" })).toBeInTheDocument();
  });
  it("offers no parts to someone who may change only the content", () => {
    open(undefined, { may: { design: false, overlay: false, site_styles: false, starters: false } });
    find("quote");
    expect(screen.queryByRole("option", { name: "Add Quote" })).toBeNull();
    fireEvent.change(screen.getByRole("combobox", { name: "Find a part, a command or a page" }), { target: { value: "empty the page" } });
    expect(screen.queryByRole("option", { name: /Empty the page/ })).toBeNull();
  });

  it.each<[string, (canvas: TestCanvas) => void]>([
    ["Screen size: Phone", () => { expect(screen.getByRole("button", { name: "Phone" })).toHaveAttribute("aria-pressed", "true"); }],
    ["Duplicate", (canvas) => { expect(canvas.ids()).toHaveLength(13); }],
    ["Remove", (canvas) => { expect(canvas.ids()).toHaveLength(11); }],
    ["Hide or show while editing", () => { expect(said()).toContain("hidden while you edit"); }],
    ["Problems", () => { expect(screen.getByRole("heading", { name: "Problems" })).toHaveFocus(); }],
    ["Structure", () => { expect(screen.getByRole("tab", { name: "Structure" })).toHaveAttribute("aria-selected", "true"); }],
    ["Undo", () => { expect(said()).not.toBe(""); }],
  ])("does “%s” with the selected part", async (name, check) => {
    const canvas = open();
    select(canvas, "last");
    find(name);
    fireEvent.click(screen.getAllByRole("option").find((option) => option.textContent.startsWith(name))!);
    await waitFor(() => { check(canvas); });
  });
});

describe("leaving and publishing", () => {
  const offline = () => { vi.stubGlobal("fetch", vi.fn(() => Promise.reject(new TypeError("offline")))); };
  const change = (canvas: TestCanvas) => { select(canvas, "last"); fireEvent.keyDown(canvas.stop(), { key: "Delete" }); };

  it("asks before work that could not be saved is left, and opens no preview of it", async () => {
    const visit = vi.spyOn(router, "visit").mockImplementation(() => undefined);
    const preview = vi.spyOn(window, "open").mockReturnValue(null);
    const canvas = open();
    offline();
    change(canvas);
    fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    fireEvent.click(screen.getByRole("link", { name: "Close the designer" }));
    const dialog = await screen.findByRole("dialog", { name: "Leave without saving?" });
    expect(preview).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(visit).not.toHaveBeenCalled();
    expect(canvas.ids()).toHaveLength(11);
    fireEvent.click(screen.getByRole("link", { name: "Close the designer" }));
    fireEvent.click(within(await screen.findByRole("dialog", { name: "Leave without saving?" })).getByRole("button", { name: "Leave without saving" }));
    expect(visit).toHaveBeenCalledOnce();
  });

  it("the menu beside Publish goes round by arrows, and closes with Escape or a press elsewhere", () => {
    open(undefined, { item: { ...designProps().item, published: false } });
    const more = screen.getByRole("button", { name: "More ways to save" });
    fireEvent.click(more);
    const [save, discard] = screen.getAllByRole("menuitem");
    expect(save).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "ArrowUp" });
    expect(discard).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "ArrowDown" });
    expect(save).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "x" });
    fireEvent.pointerDown(screen.getByRole("menu"));
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    expect(more).toHaveFocus();
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(more);
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});

describe("the window around the page", () => {
  it("a device only this site has is offered by its name", () => {
    const { site_styles } = designProps();
    const [first] = site_styles.devices;
    open(undefined, { site_styles: { ...site_styles, devices: [{ ...first!, name: "kiosk" }] } });
    fireEvent.click(screen.getByRole("button", { name: "kiosk" }));
    expect(screen.getByRole("button", { name: "kiosk" })).toHaveAttribute("aria-pressed", "true");
  });

  it("the panels at the side open and close by their own buttons, and the page gets their room", () => {
    open(undefined, { may: { design: true, overlay: false, site_styles: true, starters: false } });
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toContain("Site styles");
    const panel = screen.getByRole("button", { name: "Parts and structure" });
    fireEvent.click(panel);
    expect(screen.queryByRole("tab", { name: "Add" })).toBeNull();
    const problems = screen.getByRole("button", { name: "No problems" });
    fireEvent.click(problems);
    expect(problems).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(problems);
    expect(problems).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(panel);
    expect(screen.getByRole("tab", { name: "Add" })).toBeInTheDocument();
  });

  it("the tabs go by arrows, Home and End", () => {
    open();
    const tab = (name: string) => screen.getByRole("tab", { name });
    const list = screen.getByRole("tablist", { name: /parts/i });
    tab("Add").focus();
    fireEvent.keyDown(list, { key: "ArrowRight" });
    expect(tab("Structure")).toHaveFocus();
    fireEvent.keyDown(list, { key: "ArrowRight" });
    expect(tab("Add")).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(list, { key: "End" });
    expect(tab("Structure")).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(list, { key: "Home" });
    expect(tab("Add")).toHaveAttribute("aria-selected", "true");
    list.style.direction = "rtl";
    fireEvent.keyDown(list, { key: "ArrowLeft" });
    expect(tab("Structure")).toHaveAttribute("aria-selected", "true");
    expect(fireEvent.keyDown(list, { key: "x" })).toBe(true);
  });

  it("the menu of several parts hides them together, and shows them again", () => {
    const canvas = open();
    select(canvas, "pic");
    fireEvent.pointerDown(canvas.part("last"), { pointerId: 1, button: 0, shiftKey: true });
    fireEvent.pointerUp(canvas.part("last"), { pointerId: 1, button: 0, shiftKey: true });
    fireEvent.click(canvas.part("last"), { shiftKey: true });
    const menu = () => { fireEvent.contextMenu(canvas.part("last")); };
    menu();
    expect(screen.queryByRole("menuitem", { name: "Rename" })).toBeNull();
    fireEvent.click(screen.getByRole("menuitem", { name: /Hide while editing/ }));
    expect(said()).toMatch(/^\d+ parts hidden while you edit/);
    menu();
    fireEvent.click(screen.getByRole("menuitem", { name: /Show while editing/ }));
    expect(said()).toMatch(/shown again$/);
  });

  it("the menu of a translation offers nothing that would change its look", () => {
    const canvas = open({ parts: BAKERY.parts, design: { version: 1, follow: true } }, { followed: { version: 1 } });
    fireEvent.contextMenu(canvas.part("last"));
    expect(screen.queryByRole("menuitem", { name: /Reset the look/ })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: /Rename/ })).toBeNull();
    expect(screen.getByRole("menuitem", { name: /^Cut/ })).toBeInTheDocument();
  });

  it("what is only good to know is not counted as a problem", async () => {
    open({ parts: [{ kind: "spacer", id: "s" }], design: { version: 1, parts: { s: { hide_on: ["phone"] } } } });
    fireEvent.click(await screen.findByRole("button", { name: "Good to know (1)" }, { timeout: 5000 }));
    expect(within(screen.getByRole("region", { name: "Problems" })).getAllByRole("listitem")).toHaveLength(1);
  });

  it("a problem of the whole page is told, not pressed; one of a part that is gone goes with it", async () => {
    const spacers = Array.from({ length: 1001 }, (_, index) => ({ kind: "paragraph" as const, id: `s${index}`, text: [{ text: index === 0 ? "" : "a" }] }));
    const canvas = open({ parts: spacers.slice(0, 850) });
    fireEvent.click(await screen.findByRole("button", { name: "Problems: 2" }, { timeout: 5000 }));
    const panel = screen.getByRole("region", { name: "Problems" });
    expect(within(panel).getAllByRole("listitem")).toHaveLength(2);
    const [empty] = within(panel).getAllByRole("button").filter((button) => button.classList.contains("design-problem"));
    fireEvent.click(empty!);
    expect(empty).toHaveAttribute("aria-current", "true");
    expect(canvas.stop()).toHaveFocus();
    fireEvent.keyDown(canvas.stop(), { key: "Delete" });
    expect(within(panel).getAllByRole("listitem")).toHaveLength(1);
    expect(within(panel).queryAllByRole("button").filter((button) => button.classList.contains("design-problem"))).toEqual([]);
  }, 20_000);
});

describe("the finder", () => {
  it("finds parts, commands, parts to add, content and pages of the admin", async () => {
    const visit = vi.spyOn(router, "visit").mockImplementation(() => undefined);
    const canvas = open(undefined, undefined, { menu: [{ label: "Content", href: "/admin/content", children: [{ label: "Media", href: "/admin/media" }] }] });
    fireEvent.keyDown(canvas.stop(), { key: "k", ctrlKey: true });
    const field = screen.getByRole("combobox", { name: "Find a part, a command or a page" });
    const user = userEvent.setup();
    const options = () => within(screen.getByRole("listbox")).getAllByRole("option").map((option) => option.textContent);
    await user.type(field, "apple");
    expect(options()).toEqual([expect.stringContaining("Apple, three euros.")]);
    await user.keyboard("{Enter}");
    await waitFor(() => { expect(said()).toContain("Apple"); });
    fireEvent.click(screen.getByRole("button", { name: "Find anything" }));
    await user.type(screen.getByRole("combobox", { name: "Find a part, a command or a page" }), "empty the page{Enter}");
    await waitFor(() => { expect(canvas.ids()).toEqual([]); });
    fireEvent.click(screen.getByRole("button", { name: "Undo: remove" }));
    expect(canvas.ids()).toHaveLength(12);
    fireEvent.click(screen.getByRole("button", { name: "Find anything" }));
    await user.type(screen.getByRole("combobox", { name: "Find a part, a command or a page" }), "opening hours");
    const found = await screen.findByRole("option", { name: /Opening hours/ });
    await user.click(found);
    await waitFor(() => { expect(visit).toHaveBeenCalledWith("/admin/content/content/c1/design"); });
    fireEvent.click(screen.getByRole("button", { name: "Find anything" }));
    await user.type(screen.getByRole("combobox", { name: "Find a part, a command or a page" }), "media");
    expect(options()).toContainEqual(expect.stringContaining("Media"));
    await user.clear(screen.getByRole("combobox", { name: "Find a part, a command or a page" }));
    await user.type(screen.getByRole("combobox", { name: "Find a part, a command or a page" }), "preferences{Enter}");
    expect(await screen.findByRole("dialog", { name: "Preferences" })).toBeInTheDocument();
  });
});

describe("preferences and hiding", () => {
  it("take effect at once and are kept", async () => {
    const sent = vi.fn<typeof fetch>(() => Promise.resolve(new Response("{}")));
    vi.stubGlobal("fetch", sent);
    const canvas = open();
    fireEvent.click(screen.getByRole("button", { name: "Preferences" }));
    const dialog = screen.getByRole("dialog", { name: "Preferences" });
    fireEvent.click(within(dialog).getByRole("radio", { name: "Dark" }));
    expect(document.documentElement).toHaveAttribute("data-design-scheme", "dark");
    fireEvent.click(within(dialog).getByRole("radio", { name: "After the page" }));
    expect(document.querySelector(".design__body")).toHaveAttribute("data-side", "end");
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Show the outlines of boxes and columns" }));
    expect(canvas.rules()).toContain("dashed rgb(95 107 122/.7);outline-offset");
    await waitFor(() => { expect(sent.mock.calls.filter(([url]) => url === "/admin/design/prefs").map(([, init]) => init?.body)).toEqual([expect.stringContaining('"scheme":"dark"')]); }, { timeout: 3000 });
    fireEvent.click(within(dialog).getByRole("button", { name: "Usual settings" }));
    expect(document.documentElement).not.toHaveAttribute("data-design-scheme");
  });

  it("H hides on the canvas, and the foot says so until all is shown", () => {
    const canvas = open();
    select(canvas, "pic");
    fireEvent.keyDown(canvas.stop(), { key: "h" });
    expect(canvas.rules()).toContain('[data-part="pic"]{opacity:.2!important}');
    expect(screen.getByText(/1 part is hidden here; visitors still see it/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show all" }));
    expect(canvas.rules()).not.toContain("opacity:.2!important");
  });

  it("the menu names a part and copies its look", () => {
    const canvas = open();
    fireEvent.contextMenu(canvas.part("pic"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Rename" }));
    const field = screen.getByRole("textbox", { name: "Name of Picture" });
    act(() => { field.focus(); });
    fireEvent.change(field, { target: { value: "Loaf" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(said()).toBe("The part is now called Loaf");
  });
});
