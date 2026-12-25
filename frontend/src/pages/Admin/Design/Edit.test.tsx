import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { router } from "@inertiajs/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DesignLayout } from "../../../layouts/DesignLayout";
import { select as selectText } from "../../../lib/composition";
import { dragTo, loadCanvas, type TestCanvas } from "../../../test/canvas";
import { BAKERY, designProps } from "../../../test/design";
import { renderPage, renderWithPage } from "../../../test/harness";
import type { DesignedComposition, DesignEditProps } from "../../../types/design";
import DesignEdit from "./Edit";

interface Sent {
  url: string;
  body: { value?: DesignedComposition; published?: boolean; revision_id?: string };
}
let sent: Sent[] = [];
let answers: (() => Response)[] = [];
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

beforeEach(() => {
  sent = [];
  answers = [];
  window.localStorage.clear();
  vi.stubGlobal(
    "fetch",
    vi.fn((url: string, init: RequestInit) => {
      const body = JSON.parse((init.body ?? "{}") as string) as Sent["body"];
      sent.push({ url, body });
      const answer = answers.shift();
      return Promise.resolve(answer !== undefined ? answer() : url.endsWith("/design") ? json({ revision_id: "r2", published: body.published, saved_at: "2026-12-21T10:00:00Z" }) : json({ saved_at: "2026-12-21T10:00:00Z", conflict: false }));
    }),
  );
});
afterEach(() => {
  vi.unstubAllGlobals();
});

function open(value?: DesignedComposition, more?: Partial<DesignEditProps>): TestCanvas {
  renderPage(DesignEdit, designProps(value, more));
  return loadCanvas();
}
const said = () => screen.getByTestId("design-said").textContent;
const key = (canvas: TestCanvas, name: string, more: object = {}) => {
  fireEvent.keyDown(canvas.stop(), { key: name, ...more });
};
const select = (canvas: TestCanvas, id: string, more: object = {}) => {
  // As a browser presses: the click comes last.
  fireEvent.pointerDown(canvas.part(id), { ...more, pointerId: 1, button: 0 });
  fireEvent.pointerUp(canvas.part(id), { ...more, pointerId: 1, button: 0 });
  fireEvent.click(canvas.part(id), more);
};
/** Open a group of settings. */
const unfold = (name: string) => {
  fireEvent.click(within(screen.getByRole("heading", { name: new RegExp(`^${name}`), level: 3 })).getByRole("button"));
};
const START = ["hero", "h1", "p1", "b1", "cols", "left", "right", "tabs", "tp1", "tp2", "pic", "last"];

describe("the Page Designer", () => {
  it("draws the page in its frame, with the looks as rules and no style in the markup", () => {
    const canvas = open();
    expect(canvas.ids()).toEqual(START);
    expect(canvas.doc.compatMode).toBe("CSS1Compat");
    expect([...canvas.doc.querySelectorAll("link")].map((link) => link.getAttribute("href"))).toEqual(expect.arrayContaining(["/tokens.css", "/theme.css"]));
    expect(canvas.rules()).toContain("padding:32px");
    expect(canvas.doc.querySelector("[style*=padding]")).toBeNull();
    expect(screen.getByRole("heading", { level: 1, name: "The bakery" })).toBeInTheDocument();
    expect(canvas.stop()).toHaveAccessibleName("The page, 12 parts. The down arrow chooses the first.");
  });

  it("goes through the page by keys, and moves, copies, removes and undoes", () => {
    const canvas = open();
    key(canvas, "ArrowDown");
    key(canvas, "ArrowRight");
    expect(said()).toBe("Heading “Fresh bread, daily”, 1 of 3 in Opening");
    key(canvas, "ArrowDown", { altKey: true });
    expect(canvas.ids().slice(0, 4)).toEqual(["hero", "p1", "h1", "b1"]);
    key(canvas, "d", { ctrlKey: true });
    expect(said()).toBe("Heading duplicated");
    expect(canvas.ids()).toHaveLength(13);
    key(canvas, "Delete");
    expect(canvas.ids()).toHaveLength(12);
    key(canvas, "z", { ctrlKey: true });
    key(canvas, "z", { ctrlKey: true });
    key(canvas, "z", { ctrlKey: true });
    expect(canvas.ids()).toEqual(START);
    key(canvas, "z", { ctrlKey: true });
    expect(said()).toBe("Nothing to undo");
    key(canvas, "z", { ctrlKey: true, shiftKey: true });
    expect(canvas.ids().slice(0, 4)).toEqual(["hero", "p1", "h1", "b1"]);
    fireEvent.click(screen.getByRole("button", { name: "Undo: move" }));
    fireEvent.click(screen.getByRole("button", { name: "Redo: move" }));
    fireEvent.click(screen.getByRole("button", { name: "Undo: move" }));
    expect(canvas.ids()).toEqual(START);
    key(canvas, "Escape");
    key(canvas, "Escape");
    expect(said()).toBe("The page");
    key(canvas, "End");
    expect(said()).toContain("Paragraph “See you soon.”");
    key(canvas, "ArrowUp", { shiftKey: true });
    expect(said()).toBe("2 parts selected");
    key(canvas, "Home");
    expect(said()).toContain("Opening");
  });

  it("moves by M: places are said, the line is shown, Escape returns", () => {
    const canvas = open();
    select(canvas, "last");
    key(canvas, "m");
    const line = canvas.doc.querySelector<HTMLElement>(".canvas-line");
    expect(line?.hidden).toBe(false);
    expect(screen.getByText("Arrows choose a place, Enter puts it down, Esc returns it.")).toBeInTheDocument();
    key(canvas, "ArrowUp");
    expect(said()).toBe("after Tabs, in Page, 4 of 5");
    key(canvas, "Escape");
    expect(canvas.ids()).toEqual(START);
    expect(line?.hidden).toBe(true);
    key(canvas, "m");
    key(canvas, "Home");
    key(canvas, "Enter");
    expect(canvas.ids()[0]).toBe("last");
  });

  it("drags a part, a box by its handle, and a new part from the list", async () => {
    const canvas = open();
    // "tp1" is the sixth of the parts that hold none; under its middle is after it.
    await dragTo(canvas.part("last"), { x: 500, y: 5 * 40 + 30 });
    expect(said()).toBe("Paragraph moved after Paragraph, in Tabs, Bread, 2 of 2");
    expect(canvas.ids().slice(8, 11)).toEqual(["tp1", "last", "tp2"]);
    select(canvas, "h1");
    key(canvas, "Escape");
    await dragTo(within(canvas.doc.body).getByRole("button", { name: "Move Opening" }), { x: 500, y: 8 * 40 + 38 });
    expect(canvas.ids().slice(-4)).toEqual(["hero", "h1", "p1", "b1"]);
    // The click that ends a drag is no press of the handle.
    fireEvent.click(within(canvas.doc.body).getByRole("button", { name: "Move Opening" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    const list = within(screen.getByRole("list", { name: "Parts to add" }));
    await dragTo(list.getByRole("button", { name: "Heading" }), { x: 500, y: 12 });
    expect(said()).toBe("Heading added first in Columns, column 1, 1 of 2");
    // Let go outside, or given up by Escape: nothing.
    const before = canvas.ids();
    await dragTo(list.getByRole("button", { name: "Heading" }), { x: 5000, y: 3 });
    await dragTo(canvas.part("pic"), { x: 500, y: 3 }, { drop: false });
    expect(document.querySelector(".design-drag")).not.toBeNull();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(document.querySelector(".design-drag")).toBeNull();
    expect(canvas.ids()).toEqual(before);
  });

  it("selects by a rectangle from the ground of the page", async () => {
    const canvas = open();
    const ground = canvas.doc.querySelector(".canvas-page")!;
    await dragTo(ground, { x: 990, y: 119 });
    expect(said()).toBe("3 parts selected");
    select(canvas, "last", { shiftKey: true });
    select(canvas, "pic", { ctrlKey: true });
    expect(said()).toMatch(/parts selected$/);
  });

  it("has a menu for all of it", async () => {
    const canvas = open();
    fireEvent.contextMenu(canvas.part("p1"), { clientX: 20, clientY: 20 });
    const menu = screen.getByRole("menu", { name: "Menu of Paragraph" });
    const item = (name: RegExp) => within(menu).getByRole("menuitem", { name });
    expect(item(/^Edit text/)).toHaveFocus();
    fireEvent.keyDown(menu, { key: "ArrowUp" });
    expect(item(/^Remove/)).toHaveFocus();
    fireEvent.keyDown(menu, { key: "Home" });
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(item(/^Move with/)).toHaveFocus();
    fireEvent.click(item(/^Move down/));
    expect(canvas.ids().slice(0, 4)).toEqual(["hero", "h1", "b1", "p1"]);
    for (const [name, says] of [
      [/^Move up/, "Paragraph moved after Heading, in Opening, 2 of 3"],
      [/^Duplicate/, "Paragraph duplicated"],
      [/^Add a part after/, "Choose a part to add after Paragraph, in Opening, 4 of 5"],
    ] as const) {
      key(canvas, "F10", { shiftKey: true });
      fireEvent.click(screen.getByRole("menuitem", { name }));
      expect(said()).toBe(says);
    }
    expect(screen.getByText(/^The next part goes/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Choose another place" }));
    key(canvas, "ContextMenu");
    fireEvent.click(screen.getByRole("menuitem", { name: /^Select Opening/ }));
    expect(said()).toContain("Opening, 1 of 5 in Page");
    key(canvas, "ContextMenu");
    fireEvent.click(screen.getByRole("menuitem", { name: /^Move with/ }));
    expect(said()).toContain("Moving Opening");
    key(canvas, "Escape");
    key(canvas, "ContextMenu");
    fireEvent.click(screen.getByRole("menuitem", { name: /^Change the width/ }));
    key(canvas, "ContextMenu");
    fireEvent.click(screen.getByRole("menuitem", { name: /^Remove/ }));
    expect(canvas.ids()[0]).toBe("cols");
    await waitFor(() => {
      expect(screen.queryByRole("menu")).toBeNull();
    });
  });

  it("“Move to…” offers every place, and says why one is not allowed", async () => {
    const canvas = open();
    select(canvas, "last");
    fireEvent.click(within(canvas.doc.body).getByRole("button", { name: "Move Paragraph" }));
    const dialog = within(screen.getByRole("dialog"));
    await userEvent.click(dialog.getByRole("radio", { name: /^Heading/ }));
    await userEvent.click(dialog.getByRole("radio", { name: "Inside it" }));
    expect(dialog.getByRole("status")).toHaveTextContent("That part cannot hold other parts.");
    await userEvent.click(dialog.getByRole("radio", { name: "Columns" }));
    await userEvent.selectOptions(dialog.getByRole("combobox"), "Columns, column 2");
    await userEvent.click(dialog.getByRole("button", { name: "Move here" }));
    expect(canvas.ids().slice(4, 8)).toEqual(["cols", "left", "right", "last"]);
  });

  it("the structure list has the same keys, menu and dragging", async () => {
    const canvas = open();
    await userEvent.click(screen.getByRole("tab", { name: "Structure" }));
    const tree = screen.getByRole("tree", { name: "Structure" });
    // Rows are drawn for the height there is; jsdom has none, so the first ones are.
    const rows = () => within(tree).getAllByRole("treeitem").map((row) => row.id.replace("design-row-", ""));
    expect(rows().slice(0, 4)).toEqual(["hero", "h1", "p1", "b1"]);
    fireEvent.click(document.getElementById("design-row-h1")!);
    expect(document.getElementById("design-row-h1")).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "ArrowDown", altKey: true });
    expect(canvas.ids().slice(0, 4)).toEqual(["hero", "h1", "b1", "p1"]);
    fireEvent.keyDown(tree, { key: " " });
    expect(said()).toBe("Nothing selected");
    fireEvent.keyDown(tree, { key: " " });
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(document.getElementById("design-row-hero")).toHaveAttribute("aria-expanded", "false");
    expect(rows()[1]).toBe("cols");
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    fireEvent.keyDown(tree, { key: "End" });
    fireEvent.keyDown(tree, { key: "Home" });
    fireEvent.keyDown(tree, { key: "F10", shiftKey: true });
    expect(screen.getByRole("menu", { name: "Menu of Opening" })).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    fireEvent.click(document.getElementById("design-row-cols")!, { shiftKey: true });
    expect(said()).toBe("2 parts selected");
  });

  it("edits text in place, with the history of the page", () => {
    const canvas = open();
    const heading = canvas.part("h1");
    fireEvent.doubleClick(heading);
    const box = within(canvas.doc.body).getByRole("textbox", { name: "Text of Heading" });
    box.textContent = "Warm bread";
    fireEvent.input(box);
    // Its own undo is the browser's no more: the page's history has it.
    fireEvent.keyDown(box, { key: "Escape" });
    expect(canvas.part("h1")).toHaveTextContent("Warm bread");
    key(canvas, "z", { ctrlKey: true });
    expect(canvas.part("h1")).toHaveTextContent("Fresh bread, daily");
    select(canvas, "b1");
    key(canvas, "Enter");
    fireEvent.keyDown(within(canvas.doc.body).getByRole("textbox", { name: "Text of Button" }), { key: "Tab" });
    // A picture has no text of its own: its settings are beside it.
    select(canvas, "pic");
    key(canvas, "Enter");
    expect(within(canvas.doc.body).queryByRole("textbox")).toBeNull();
    // Links lead nowhere from here.
    expect(fireEvent.click(within(canvas.part("p1")).getByRole("link", { name: "our shop" }))).toBe(false);
  });

  it("Enter splits a text and a list, and Backspace takes an empty point away", () => {
    const words = (text: string) => [{ text }];
    const canvas = open({ parts: [{ kind: "heading", id: "h", level: 2, text: words("Bread") }, { kind: "list", id: "l", ordered: false, items: [words("Rye")] }, { kind: "quote", id: "q", text: words("Good") }] });
    const boxes = () => within(canvas.doc.body).getAllByRole("textbox");
    fireEvent.doubleClick(canvas.part("h"));
    fireEvent.keyDown(boxes()[0]!, { key: "Enter" });
    expect(canvas.ids()).toHaveLength(4);
    expect(canvas.ids()[2]).toBe("l");
    // The new paragraph is written in next.
    expect(boxes()[0]).toHaveAccessibleName("Text of Paragraph");
    fireEvent.keyDown(boxes()[0]!, { key: "Escape" });
    key(canvas, "z", { ctrlKey: true });
    expect(canvas.ids()).toEqual(["h", "l", "q"]);
    fireEvent.doubleClick(canvas.part("l"));
    fireEvent.keyDown(boxes()[0]!, { key: "Enter" });
    expect(boxes()).toHaveLength(2);
    const empty = boxes().find((box) => box.textContent === "")!;
    fireEvent.keyDown(empty, { key: "Backspace" });
    expect(boxes()).toHaveLength(1);
    boxes()[0]!.textContent = "Rye bread";
    fireEvent.input(boxes()[0]!);
    fireEvent.keyDown(boxes()[0]!, { key: "Escape" });
    expect(canvas.part("l")).toHaveTextContent("Rye bread");
    // A quote is one text.
    fireEvent.doubleClick(canvas.part("q"));
    fireEvent.keyDown(boxes()[0]!, { key: "Enter" });
    expect(canvas.ids()).toEqual(["h", "l", "q"]);
  });

  it("a button's text is plain, and Enter ends it", () => {
    const canvas = open();
    fireEvent.doubleClick(canvas.part("b1"));
    const box = within(canvas.doc.body).getByRole("textbox", { name: "Text of Button" });
    box.textContent = "Buy";
    selectText(box, 3);
    fireEvent.input(box);
    fireEvent.keyDown(box, { key: "Enter" });
    expect(within(canvas.doc.body).queryByRole("textbox")).toBeNull();
    expect(canvas.part("b1")).toHaveTextContent("Buy");
  });

  it("sets width, space, gradient and picture point by number, arrows and dragging", async () => {
    const canvas = open();
    select(canvas, "h1");
    const edge = () => within(canvas.doc.body).getByRole("separator", { name: "Width of Heading" });
    fireEvent.keyDown(edge(), { key: "ArrowLeft" });
    fireEvent.keyDown(edge(), { key: "ArrowLeft", shiftKey: true });
    expect(edge()).toHaveAttribute("aria-valuenow", "89");
    fireEvent.keyDown(edge(), { key: "Home" });
    expect(edge()).toHaveAttribute("aria-valuenow", "5");
    fireEvent.keyDown(edge(), { key: "End" });
    expect(edge()).toHaveAttribute("aria-valuenow", "100");
    fireEvent.keyDown(edge(), { key: "Enter" });
    await dragTo(edge(), { x: 500, y: 20 });
    expect(edge()).toHaveAttribute("aria-valuenow", "50");
    await dragTo(edge(), { x: 250, y: 20 }, { drop: false });
    fireEvent.keyDown(canvas.stop(), { key: "Escape" });
    expect(edge()).toHaveAttribute("aria-valuenow", "50");

    unfold("Space");
    fireEvent.change(screen.getByRole("slider", { name: "Inner space" }), { target: { value: "12" } });
    expect(canvas.rules()).toContain("padding:12px");
    unfold("Background");
    await userEvent.click(screen.getByRole("button", { name: "Add a gradient" }));
    const stop = screen.getByRole("slider", { name: "Place of colour 1" });
    fireEvent.keyDown(stop, { key: "ArrowRight" });
    fireEvent.keyDown(stop, { key: "PageUp" });
    fireEvent.keyDown(stop, { key: "End" });
    fireEvent.keyDown(stop, { key: "Home" });
    fireEvent.change(screen.getByRole("spinbutton", { name: "Place of colour 2, number" }), { target: { value: "80" } });
    expect(canvas.rules()).toMatch(/linear-gradient\(90deg,.+ 0%,.+ 80%\)/);
    await userEvent.click(screen.getByRole("button", { name: "Remove the gradient" }));
    expect(canvas.rules()).not.toContain("linear-gradient");

    select(canvas, "pic");
    const point = screen.getByRole("slider", { name: "Point that stays in sight" });
    for (const name of ["ArrowRight", "ArrowDown", "ArrowLeft", "ArrowUp", "ArrowUp"]) {
      fireEvent.keyDown(point, { key: name });
    }
    expect(point).toHaveAttribute("aria-valuetext", "50 % across, 49 % down");
    fireEvent.change(screen.getByRole("spinbutton", { name: "Across" }), { target: { value: "20" } });
    expect(point).toHaveAttribute("aria-valuetext", "20 % across, 49 % down");
  });

  it("puts tabs and columns in another order", async () => {
    const canvas = open();
    select(canvas, "tp1");
    key(canvas, "Escape");
    fireEvent.click(screen.getByRole("tab", { name: "Content" }));
    await userEvent.click(screen.getByRole("button", { name: "Move Bread down" }));
    expect(said()).toBe("Bread is now 2 of 2");
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Move Bread up" })).toHaveFocus();
    });
    expect(canvas.ids().slice(7, 10)).toEqual(["tabs", "tp2", "tp1"]);
  });

  it("shows another device, and sets looks for it alone", () => {
    const canvas = open();
    fireEvent.click(screen.getByRole("button", { name: "Phone" }));
    expect(canvas.frame.style.width).toBe("390px");
    select(canvas, "h1");
    unfold("Size");
    fireEvent.change(screen.getByRole("spinbutton", { name: "Width, number" }), { target: { value: "75" } });
    expect(canvas.rules()).toMatch(/max-width:\s*767px\)\s*\{[^}]*width:75%/);
    fireEvent.click(screen.getByRole("button", { name: "Wide screen" }));
    expect(canvas.frame.style.width).toBe("1200px");
  });

  it("without the right to design, only content changes", () => {
    const canvas = open(BAKERY, { may: { design: false, overlay: false, site_styles: false, starters: false } });
    select(canvas, "h1");
    key(canvas, "Delete");
    expect(said()).toBe("You may change the content of this page, not its structure or its look.");
    expect(canvas.ids()).toEqual(START);
    expect(within(canvas.doc.body).queryByRole("separator")).toBeNull();
  });

  it("an empty page takes a first part", () => {
    const canvas = open({ parts: [] });
    fireEvent.click(within(canvas.doc.body).getByRole("button", { name: /Add here/ }));
    fireEvent.click(within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name: "Paragraph" }));
    expect(canvas.ids()).toHaveLength(1);
    fireEvent.click(screen.getByRole("tab", { name: "Structure" }));
    key(canvas, "Delete");
    expect(screen.getByText("There is nothing on the page yet.")).toBeInTheDocument();
  });

  it("goes round the panels by F6, hides one, and lists the keys", async () => {
    const canvas = open();
    screen.getByRole("link", { name: "Close the designer" }).focus();
    fireEvent.keyDown(document.activeElement!, { key: "F6" });
    expect(within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name: "Heading" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "F6" });
    expect(canvas.doc.activeElement).toBe(canvas.stop());
    key(canvas, "F6");
    key(canvas, "Tab", { shiftKey: true });
    fireEvent.keyDown(document.body, { key: "F6", shiftKey: true });
    fireEvent.click(screen.getByRole("button", { name: "Parts and structure" }));
    expect(screen.queryByRole("tablist", { name: "Parts and structure" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Parts and structure" }));
    const tabs = screen.getByRole("tablist", { name: "Parts and structure" });
    fireEvent.keyDown(tabs, { key: "ArrowRight" });
    expect(screen.getByRole("tab", { name: "Structure" })).toHaveFocus();
    fireEvent.keyDown(tabs, { key: "Home" });
    fireEvent.click(screen.getByRole("button", { name: "Keyboard shortcuts" }));
    await userEvent.click(screen.getByRole("checkbox", { name: /^Single letters/ }));
    fireEvent.click(within(screen.getByRole("dialog")).getByText("Close"));
    select(canvas, "h1");
    key(canvas, "m");
    expect(screen.queryByText(/^Arrows choose/)).toBeNull();
    fireEvent.click(within(screen.getByRole("navigation", { name: "Selected part" })).getByRole("button", { name: "Opening" }));
    expect(said()).toContain("Opening");
    fireEvent.click(within(screen.getByRole("navigation", { name: "Selected part" })).getByRole("button", { name: "Page" }));
    expect(canvas.doc.querySelector("[data-ring]")).toBeNull();
  });
});

describe("keeping the work", () => {
  const change = (canvas: TestCanvas) => {
    select(canvas, "last");
    key(canvas, "Delete");
  };

  it("publishes, saves without publishing, and previews what is saved", async () => {
    const canvas = open(BAKERY, { item: { ...designProps().item, published: false } });
    change(canvas);
    expect(screen.getByText("Not saved yet")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Publish" }));
    await waitFor(() => {
      expect(said()).toBe("Published");
    });
    expect(sent[0]).toMatchObject({ url: "/admin/content/content/0190a000-0000-7000-8000-000000000001/design", body: { published: true } });
    expect(sent[0]?.body.value?.parts).toHaveLength(4);
    expect(screen.getByText("Published", { selector: ".badge, [class*=badge]" })).toBeInTheDocument();
    const popup = vi.spyOn(window, "open").mockReturnValue(null);
    fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    await waitFor(() => {
      expect(popup).toHaveBeenCalledOnce();
    });
    expect(sent[1]).toMatchObject({ body: { revision_id: "r2" } });
  });

  it("the menu beside Publish: keys, saving without publishing, and discarding", async () => {
    const canvas = open(BAKERY, { item: { ...designProps().item, published: false } });
    change(canvas);
    const more = screen.getByRole("button", { name: "More ways to save" });
    fireEvent.click(more);
    fireEvent.keyDown(screen.getByRole("menu"), { key: "ArrowUp" });
    expect(screen.getByRole("menuitem", { name: "Discard my draft" })).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    expect(more).toHaveFocus();
    fireEvent.click(more);
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(more);
    fireEvent.click(screen.getByRole("menuitem", { name: "Save without publishing" }));
    await waitFor(() => {
      expect(said()).toBe("Saved without publishing");
    });
    answers.push(() => json({ error: { message: "Broken" } }, 500));
    fireEvent.click(more);
    fireEvent.click(screen.getByRole("menuitem", { name: "Discard my draft" }));
    fireEvent.click(screen.getByRole("button", { name: "Discard it" }));
    await waitFor(() => {
      expect(said()).toBe("The server could not be reached.");
    });
    expect(sent.at(-1)?.url).toMatch(/working-copy\/discard$/);
  });

  it("says what failed, and what helps", async () => {
    const canvas = open();
    change(canvas);
    answers.push(() => json({ error: { message: "Broken" } }, 500), () => json({ error: { message: "Sign in" } }, 401), () => json({ error: { message: "No", fields: { "fields.body": ["Too long."] } } }, 422), () => json({ error: { message: "No", fields: { revision_id: ["Stale"] } } }, 422));
    key(canvas, "s", { ctrlKey: true });
    const alert = screen.getByRole("alert");
    await waitFor(() => {
      expect(alert).toHaveTextContent("Your changes are not saved.");
    });
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => {
      expect(alert).toHaveTextContent("You are signed out.");
    });
    expect(screen.getByRole("link", { name: "Sign in" })).toHaveAttribute("target", "_blank");
    // Back in this window.
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => {
      expect(alert).toHaveTextContent("Too long.");
    });
    fireEvent.click(screen.getByRole("button", { name: "Publish" }));
    await waitFor(() => {
      expect(alert).toHaveTextContent("Someone else has changed this page.");
    });
    expect(screen.getByRole("button", { name: "Open the new version" })).toBeInTheDocument();
  });

  it("asks before the page is left with work that could not be saved", async () => {
    const canvas = open();
    const left = () => window.dispatchEvent(new Event("beforeunload", { cancelable: true }));
    expect(left()).toBe(true);
    change(canvas);
    expect(left()).toBe(false);
    answers.push(() => json({ error: { message: "Broken" } }, 500));
    const visit = vi.spyOn(router, "visit").mockImplementation(() => undefined);
    const close = screen.getByRole("link", { name: "Close the designer" });
    fireEvent.click(close);
    const dialog = await screen.findByRole("dialog", { name: "Leave without saving?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(visit).not.toHaveBeenCalled();
    fireEvent.click(close);
    await waitFor(() => {
      expect(visit).toHaveBeenCalledWith("/admin/content/content/0190a000-0000-7000-8000-000000000001");
    });
    expect(left()).toBe(true);
  });

  it("another window saved a draft: either can be had, and undo brings mine back", async () => {
    const page = (words: string): DesignedComposition => ({ parts: [{ kind: "paragraph", id: "a", text: [{ text: words }] }], design: { version: 1 } });
    const canvas = open(page("Mine"));
    answers.push(
      () => json({ error: { message: "No", fields: { saved_at: ["Another window"] } } }, 422),
      () => json({ value: page("Theirs"), saved_at: "2026-12-21T11:00:00Z" }),
    );
    select(canvas, "a");
    key(canvas, "d", { ctrlKey: true });
    const load = await screen.findByRole("button", { name: "Load the other draft" }, { timeout: 4000 });
    expect(screen.getByRole("button", { name: "Keep mine" })).toBeInTheDocument();
    expect(screen.queryByText(/Change what is named/)).toBeNull();
    fireEvent.click(load);
    await waitFor(() => { expect(canvas.part("a")).toHaveTextContent("Theirs"); });
    expect(said()).toContain("Undo brings yours back");
    expect(screen.queryByRole("button", { name: "Keep mine" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /^Undo/ }));
    expect(canvas.part("a")).toHaveTextContent("Mine");
    await waitFor(() => { expect(sent.at(-1)?.body).toMatchObject({ saved_at: "2026-12-21T11:00:00Z" }); }, { timeout: 4000 });
  });

  it.each([
    ["Continue with my draft", "Draft", []],
    ["Discard it", "Fresh", ["discard"]],
  ])("a draft from before: %s", async (choice, shows, requests) => {
    const page = (words: string): DesignedComposition => ({ parts: [{ kind: "paragraph", id: "a", text: [{ text: words }] }] });
    renderPage(DesignEdit, designProps(page("Fresh"), { working_copy: { value: page("Draft"), updated_at: "2026-12-20T10:00:00Z", conflict: true } }));
    const dialog = screen.getByRole("dialog", { name: "Continue with your draft?" });
    expect(dialog).toHaveTextContent("Publishing your draft replaces their changes.");
    fireEvent.click(within(dialog).getByRole("button", { name: choice }));
    const canvas = loadCanvas();
    expect(canvas.part("a")).toHaveTextContent(shows);
    await waitFor(() => {
      expect(sent.map(({ url }) => url.split("/").at(-1))).toEqual(requests);
    });
  });
});

it("has the whole window, with messages of the site", () => {
  renderWithPage(<DesignLayout>The designer</DesignLayout>, {});
  expect(screen.getByRole("main")).toHaveTextContent("The designer");
});
