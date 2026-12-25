/** Ready-made pages and sections, as they are reached from the editor's window. */
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type * as Upload from "../../lib/upload";
import { uploadFile } from "../../lib/upload";
import { StreamError } from "../../lib/stream";
import DesignEdit from "../../pages/Admin/Design/Edit";
import { loadCanvas, type TestCanvas } from "../../test/canvas";
import { designProps } from "../../test/design";
import { renderPage } from "../../test/harness";
import type { DesignedComposition, DesignEditProps } from "../../types/design";

vi.mock("../../lib/upload", async (original) => ({ ...(await original<typeof Upload>()), uploadFile: vi.fn() }));

const sent: string[] = [];
beforeEach(() => {
  window.localStorage.clear();
  sent.length = 0;
  Element.prototype.scrollIntoView = () => undefined;
  let at = 0;
  vi.mocked(uploadFile).mockReset().mockImplementation((_, file) => {
    at += 1;
    return Promise.resolve({ id: `0190e000-0000-7000-8000-00000000000${at}`, filename: file.name, mime: "image/webp", size: 1, width: 4, height: 3, visibility: "public", image: true, url: `/files/${at}`, renditions: {}, created_at: "" });
  });
  vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
    if (init?.method === "POST") {
      sent.push(url);
    }
    return Promise.resolve(new Response(JSON.stringify({ saved_at: "2026-12-21T10:00:00Z", conflict: false, revision_id: "r2", published: true }), { headers: { "content-type": "application/json" } }));
  }));
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const MINE: DesignedComposition = { parts: [{ kind: "paragraph", id: "mine", text: [{ text: "Mine" }] }] };
async function open(value: DesignedComposition, more?: Partial<DesignEditProps>): Promise<TestCanvas> {
  renderPage(DesignEdit, { ...designProps(value, more) });
  const canvas = loadCanvas();
  await act(() => Promise.resolve());
  return canvas;
}
const press = (name: string | RegExp, within_ = screen.queryByRole("dialog") ?? document.body) => { fireEvent.click(within(within_).getByRole("button", { name })); };
const publishes = () => sent.filter((url) => url.endsWith("/design"));

it("starts an empty page from a ready-made one, and asks before its examples are published", async () => {
  const canvas = await open({ parts: [] });
  fireEvent.click(within(canvas.doc.body).getByRole("button", { name: "Start from a page" }));
  press("About you");
  await waitFor(() => { expect(canvas.ids().length).toBeGreaterThan(20); });
  expect(screen.getByRole("group", { name: "What was put in" })).toHaveTextContent("About you put in.");

  press("Publish");
  const ask = await screen.findByRole("dialog", { name: /examples are still on this page/ });
  expect(publishes()).toHaveLength(0);
  press("Go on editing", ask);
  await waitFor(() => { expect(screen.queryByRole("dialog")).toBeNull(); });

  press("Publish");
  press(/^A sentence that sums up how you work/, await screen.findByRole("dialog"));
  const side = await screen.findByRole("region", { name: "Examples left" });
  await waitFor(() => { expect(within(side).getByRole("button", { name: /^A sentence that sums up/ })).toHaveAttribute("aria-current", "true"); });
  // Named with where it stands; a button that waits for its link is listed here, and is no problem.
  expect(within(side).getByRole("button", { name: /^First name/ })).toHaveTextContent("Heading in “The people behind it”");
  expect(within(side).getByRole("button", { name: /^The longer story/ })).toHaveTextContent("Heading in section 2 of 6");
  press(/^Say it in two words/, side);
  await waitFor(() => { expect(screen.getByRole("tab", { name: "Content" })).toHaveAttribute("aria-selected", "true"); });
  await waitFor(() => { expect(screen.getByRole("button", { name: "No problems" })).toBeInTheDocument(); });
  // A picture is changed in its settings.
  press(/^Example picture: hills/, side);
  await waitFor(() => { expect(screen.getByRole("tab", { name: "Content" })).toHaveAttribute("aria-selected", "true"); });

  press("Publish");
  press("Publish anyway", await screen.findByRole("dialog"));
  await waitFor(() => { expect(publishes()).toHaveLength(1); });
});

it("publishes a page without examples at once", async () => {
  await open(MINE);
  press("Publish");
  await waitFor(() => { expect(publishes()).toHaveLength(1); });
  fireEvent.keyDown(document.body, { key: "k", ctrlKey: true });
  const find = within(screen.getByRole("dialog")).getByRole("combobox");
  fireEvent.change(find, { target: { value: "Examples left" } });
  await waitFor(() => { expect(screen.getByRole("option", { name: /Examples left/ })).toHaveAttribute("aria-selected", "true"); });
  fireEvent.keyDown(find, { key: "Enter" });
  expect(await screen.findByText("No example words, numbers or pictures are left.")).toBeInTheDocument();
});

it("asks whether a page goes below what is there or in its place", async () => {
  const canvas = await open(MINE);
  press("Sections");
  press("Start from a page");
  press("Home page");
  press("Cancel", screen.getByRole("dialog", { name: "There is something on this page" }));
  expect(canvas.ids()).toEqual(["mine"]);
  press("Home page");
  press("Put it below");
  await waitFor(() => { expect(canvas.ids().length).toBeGreaterThan(20); });
  expect(canvas.ids()[0]).toBe("mine");
  press("Start from a page");
  press("Home page");
  press("Replace everything");
  await waitFor(() => { expect(canvas.ids()).not.toContain("mine"); });
  press(/^Undo/);
  expect(canvas.ids()[0]).toBe("mine");
});

it("finds sections by name, puts one in, and says when its pictures were refused", async () => {
  vi.mocked(uploadFile).mockRejectedValue(new StreamError("You have no room left.", 422));
  const canvas = await open(MINE);
  press("Sections");
  const find = screen.getByRole("searchbox", { name: "Find a section" });
  fireEvent.change(find, { target: { value: "nothing like it" } });
  expect(screen.getByText("0 sections found")).toBeInTheDocument();
  fireEvent.change(find, { target: { value: "people" } });
  press("Three people");
  const note = await screen.findByRole("group", { name: "What was put in" });
  expect(note).toHaveTextContent("Its pictures could not be brought in: You have no room left.");
  expect(canvas.ids()[0]).toBe("mine");
  press("Close this note", note);
  expect(screen.queryByRole("group", { name: "What was put in" })).toBeNull();
  press("Three people");
  press("Show the examples", await screen.findByRole("group", { name: "What was put in" }));
  expect(await screen.findByRole("region", { name: "Examples left" })).toBeInTheDocument();
});

it("offers none where looks cannot be set, or a translation shows the original's design", async () => {
  await open(MINE, { may: { design: false, overlay: false, site_styles: false, starters: false } });
  expect(screen.queryByRole("button", { name: "Sections" })).toBeNull();
});

it("offers none on a translation that shows the original's design", async () => {
  await open({ ...MINE, design: { version: 1, follow: "original" } } as DesignedComposition, { followed: { version: 1 } });
  expect(screen.queryByRole("button", { name: "Sections" })).toBeNull();
});
