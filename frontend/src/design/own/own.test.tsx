/** What the site keeps, as it is reached from the editor's window. */
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import DesignEdit from "../../pages/Admin/Design/Edit";
import { loadCanvas, type TestCanvas } from "../../test/canvas";
import { designProps } from "../../test/design";
import { renderPage } from "../../test/harness";
import type { DesignedComposition, DesignEditProps } from "../../types/design";
import type { NewOwn, Own, OwnHeld } from "./backend";
import { fileName, read, written } from "./file";

let kept: OwnHeld[] = [];
let refuse: string | null = null;
const answer = (body: unknown, status = 200) => Promise.resolve(new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } }));

function server(url: string, init?: RequestInit): Promise<Response> {
  const [, id, more] = /^\/admin\/design\/starters\/?([^/]*)(\/delete)?$/.exec(url) ?? [];
  if (id === undefined) {
    return answer({ saved_at: "2026-12-21T10:00:00Z", conflict: false, parts: {}, sheets: [] });
  }
  if (init?.method !== "POST") {
    return id === "" ? answer({ starters: kept.map(({ about }) => about) }) : answer(kept.find(({ about }) => about.id === id));
  }
  if (refuse !== null) {
    return answer({ error: { message: "no", fields: { value: [refuse] } } }, 422);
  }
  const sent = JSON.parse(init.body as string) as NewOwn;
  if (more !== undefined) {
    kept = kept.filter(({ about }) => about.id !== id);
    return answer({ removed: true });
  }
  if (id !== "") {
    const one = kept.find(({ about }) => about.id === id);
    const about = { ...(one?.about as Own), name: sent.name, category: sent.category };
    kept = kept.map((other) => (other === one ? { ...other, about } : other));
    return answer(about);
  }
  const about: Own = { id: `k${kept.length + 1}`, for: sent.for, name: sent.name, category: sent.category, saved_at: "2026-12-21T10:00:00Z" };
  kept = [...kept, { about, value: sent.value as OwnHeld["value"], files: {} }];
  return answer(about);
}

beforeEach(() => {
  window.localStorage.clear();
  kept = [];
  refuse = null;
  Element.prototype.scrollIntoView = () => undefined;
  vi.stubGlobal("fetch", vi.fn(server));
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const RED = { red: 200, green: 0, blue: 0 };
const PAGE: DesignedComposition = {
  parts: [{ kind: "paragraph", id: "mine", text: [{ text: "Mine" }] }, { kind: "paragraph", id: "other", text: [{ text: "Other" }] }],
  design: { version: 1, page: { frame: "full_width" }, parts: { mine: { name: "Opening", styles: { self: { base: { font_weight: 700 } } } } } },
};
const MAY = { design: true, overlay: false, site_styles: false, starters: true };
async function open(value: DesignedComposition, more?: Partial<DesignEditProps>): Promise<TestCanvas> {
  renderPage(DesignEdit, { ...designProps(value, { may: MAY, ...more }) });
  const canvas = loadCanvas();
  await act(() => Promise.resolve());
  return canvas;
}
const press = (name: string | RegExp, within_: HTMLElement = screen.queryByRole("dialog") ?? document.body) => { fireEvent.click(within(within_).getByRole("button", { name })); };
async function command(name: string) {
  fireEvent.keyDown(document.body, { key: "k", ctrlKey: true });
  const find = within(screen.getByRole("dialog")).getByRole("combobox");
  fireEvent.change(find, { target: { value: name } });
  await waitFor(() => { expect(screen.getByRole("option", { name: new RegExp(name) })).toHaveAttribute("aria-selected", "true"); });
  fireEvent.keyDown(find, { key: "Enter" });
}
const keptAs = (use: Own["for"], name: string, value: Partial<OwnHeld["value"]> = {}): OwnHeld => ({
  about: { id: `k-${name}`, for: use, name, category: "", saved_at: "2026-12-21T10:00:00Z" },
  value: { corlith: "parts", version: 1, site: "http://elsewhere", parts: PAGE.parts.slice(0, 1), design: PAGE.design && "parts" in PAGE.design ? (PAGE.design.parts ?? {}) : {}, ...value },
  files: {},
});

it("keeps the page, and puts it below or in the place of another", async () => {
  const canvas = await open(PAGE);
  await command("Keep the page as a start");
  const dialog = await screen.findByRole("dialog", { name: /Keep the page/ });
  fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Our page" } });
  press("Keep", dialog);
  await waitFor(() => { expect(kept).toHaveLength(1); });
  expect(kept[0]?.about).toMatchObject({ for: "page", name: "Our page" });
  expect(kept[0]?.value).toMatchObject({ page: { frame: "full_width" }, design: { mine: { name: "Opening" } } });

  press("Sections");
  fireEvent.click(await screen.findByRole("button", { name: "Our page" }));
  press("Put it below");
  await waitFor(() => { expect(canvas.ids()).toHaveLength(4); });
  expect(new Set(canvas.ids()).size).toBe(4);
  fireEvent.click(screen.getByRole("button", { name: "Our page" }));
  press("Replace everything");
  await waitFor(() => { expect(canvas.ids()).toHaveLength(2); });
  expect(canvas.ids()).not.toContain("mine");
  press(/^Undo/);
  expect(canvas.ids()[0]).toBe("mine");
});

it("puts a section in with its look or without, and says why one was refused", async () => {
  kept = [keptAs("section", "Doors")];
  const canvas = await open({ parts: [] });
  press("Sections");
  fireEvent.click(await screen.findByRole("button", { name: "Doors" }));
  await waitFor(() => { expect(canvas.ids()).toHaveLength(1); });
  expect(canvas.rules()).toMatch(/font-weight: ?700/);
  expect(canvas.rules()).toContain(`.l-self-${canvas.ids()[0] ?? ""}{font-weight`);
  press(/^Undo/);
  fireEvent.click(screen.getByRole("checkbox", { name: "With the look it was kept with" }));
  fireEvent.click(screen.getByRole("button", { name: "Doors" }));
  await waitFor(() => { expect(canvas.ids()).toHaveLength(1); });
  expect(canvas.rules()).not.toContain(`.l-self-${canvas.ids()[0] ?? ""}{font-weight`);

  refuse = "at most 500 can be kept";
  press("Rename “Doors”");
  press("Rename", await screen.findByRole("dialog"));
  expect(await within(screen.getByRole("dialog")).findByRole("alert")).toHaveTextContent("at most 500 can be kept");
});

it("renames and removes, for those who may", async () => {
  kept = [keptAs("section", "Doors")];
  await open({ parts: [] });
  press("Sections");
  fireEvent.click(await screen.findByRole("button", { name: "Rename “Doors”" }));
  fireEvent.change(within(screen.getByRole("dialog")).getByLabelText("Name"), { target: { value: "Gates" } });
  press("Rename");
  fireEvent.click(await screen.findByRole("button", { name: "Remove “Gates”" }));
  press("Remove");
  await waitFor(() => { expect(kept).toHaveLength(0); });
  expect(await screen.findByText(/Nothing is kept yet/)).toBeInTheDocument();
});

it("shows who may not keep any only what is there", async () => {
  kept = [keptAs("section", "Doors")];
  await open({ parts: [] }, { may: { ...MAY, starters: false } });
  press("Sections");
  await screen.findByRole("button", { name: "Doors" });
  expect(screen.queryByRole("button", { name: "Rename “Doors”" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Bring in from a file" })).toBeNull();
});

it("gives a new part the usual look of its kind", async () => {
  const canvas = await open({ parts: [] }, { defaults: { heading: { corlith: "look", version: 1, site: "x", look: { styles: { self: { base: { text_colour: { custom: RED }, font_weight: 300 } } } } } } });
  press("Heading");
  await waitFor(() => { expect(canvas.ids()).toHaveLength(1); });
  expect(canvas.rules()).toMatch(/font-weight: ?300/);
});

it("brings in what a file holds after showing it, without what this site cannot have", async () => {
  await open({ parts: [] });
  press("Sections");
  const input = await screen.findByLabelText("Bring in from a file", { selector: "input" });
  const strange = { corlith: "parts", version: 1, site: "http://elsewhere", parts: [{ kind: "nothing_known", id: "x" }], design: {} };
  const text = written("http://elsewhere", [
    { for: "section", name: "Picture", category: "Top", value: { ...keptAs("section", "x").value, parts: [...PAGE.parts, { kind: "image", id: "i", file: "0190e000-0000-7000-8000-000000000001", alt: "" }] } },
    { for: "section", name: "Strange", category: "", value: strange },
  ]);
  fireEvent.change(input, { target: { files: [new File([text], "ours.corlith.json")] } });
  const dialog = await screen.findByRole("dialog", { name: "What this file holds" });
  expect(dialog).toHaveTextContent("Picture");
  expect(dialog).toHaveTextContent("One entry cannot be used here.");
  press("Keep it", dialog);
  await waitFor(() => { expect(kept).toHaveLength(1); });
  expect(JSON.stringify(kept[0]?.value)).not.toContain("0190e000");
  expect(await screen.findByRole("button", { name: "Picture" })).toBeInTheDocument();

  fireEvent.change(input, { target: { files: [new File(["{}"], "none.json")] } });
  expect(await screen.findByText(/holds no sections or pages/, { selector: "[role=alert]" })).toBeInTheDocument();
});

it("reads files of one and of many, and names them", () => {
  const value = { corlith: "parts", version: 1, site: "s", parts: [], design: {} };
  expect(read(JSON.stringify(value), "ours")).toMatchObject({ starters: [{ for: "section", name: "ours" }] });
  expect(read(JSON.stringify({ ...value, page: {} }), "ours")).toMatchObject({ starters: [{ for: "page" }] });
  expect(read(JSON.stringify({ ...value, version: 2 }), "ours")).toBe("newer");
  expect(read("words", "ours")).toBeNull();
  expect(read("[1]", "ours")).toBeNull();
  const many = Array.from({ length: 102 }, () => ({ for: "section" as const, name: "a", category: "", value }));
  expect(read(written("s", many), "")).toMatchObject({ skipped: 2 });
  expect(read(JSON.stringify({ corlith: "starters", version: 1, starters: [{ for: "default", name: "button" }, 4] }), "")).toMatchObject({ starters: [], skipped: 2 });
  expect(fileName(["Été & nuit"])).toBe("ete-nuit.corlith.json");
  expect(fileName(["a", "b"])).toBe("sections.corlith.json");
});
