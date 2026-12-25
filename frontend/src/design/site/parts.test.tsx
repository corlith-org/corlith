/** Which parts are offered, where they are used, and what a page weighs. */
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import DesignEdit from "../../pages/Admin/Design/Edit";
import { loadCanvas } from "../../test/canvas";
import { designProps } from "../../test/design";
import { renderPage } from "../../test/harness";
import type { SiteStyles } from "../../types/design";
import type { Survey } from "./survey";

const PLACE = { entity_type: "content", id: "i1", title: "Bakery", language: "en", field: "body" };
const SURVEY: Survey = {
  pages: 2,
  kinds: { heading: { parts: 3, pages: 2, places: [PLACE] }, "gone/clock": { parts: 1, pages: 1, places: [PLACE] } },
  broken: 1,
  problems: [{ place: PLACE, wrong: ["piece_missing", "file_missing"] }],
};
const saved: SiteStyles[] = [];
let fails = false;
beforeEach(() => {
  saved.length = 0;
  fails = false;
  Element.prototype.scrollIntoView = () => undefined;
  vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
    if (url.endsWith("/site-styles")) {
      saved.push((JSON.parse(init?.body as string) as { value: SiteStyles }).value);
    }
    return Promise.resolve(fails ? new Response(JSON.stringify({ message: "Not now" }), { status: 500 }) : new Response(JSON.stringify(url.endsWith("/survey") ? SURVEY : { saved_at: "2026-12-21T10:00:00Z" })));
  }));
});
afterEach(() => { vi.unstubAllGlobals(); });

async function open() {
  renderPage(DesignEdit, { ...designProps({ parts: [{ kind: "paragraph", id: "p", text: [{ text: "Words" }] }] }, { may: { design: true, overlay: false, site_styles: true, starters: false } }) });
  loadCanvas();
  await act(() => Promise.resolve());
  fireEvent.click(screen.getByRole("tab", { name: "Site styles" }));
  fireEvent.click(screen.getByRole("button", { name: /^Parts on offer/ }));
}

it("takes a part off the list, and all that no page uses after naming them", async () => {
  await open();
  fireEvent.click(screen.getByRole("checkbox", { name: "Heading" }));
  expect(screen.getByRole("checkbox", { name: "Heading" })).not.toBeChecked();
  fireEvent.click(screen.getByRole("checkbox", { name: "Heading" }));
  fireEvent.click(screen.getByRole("button", { name: "Count where parts are used" }));
  expect(await screen.findByText("3 on 2 pages")).toBeInTheDocument();
  expect(screen.getByText("and one more page")).toBeInTheDocument();
  const broken = screen.getByRole("region", { name: "One page has problems" });
  expect(broken).toHaveTextContent("A plugin whose part it has does not run. A file it shows is gone.");
  expect(within(broken).getByRole("link", { name: "Bakery" })).toHaveAttribute("href", "/admin/content/content/i1/design?field=body");

  fireEvent.click(screen.getByRole("button", { name: /unused ones off the list/ }));
  const dialog = screen.getByRole("dialog", { name: /unused ones off the list/ });
  expect(dialog).toHaveTextContent("Button");
  expect(dialog).not.toHaveTextContent("Heading");
  fireEvent.click(within(dialog).getByRole("button", { name: "Take them off" }));
  expect(screen.getByRole("checkbox", { name: "Button" })).not.toBeChecked();
  expect(screen.getByRole("checkbox", { name: "Heading" })).toBeChecked();
  expect(screen.getByRole("checkbox", { name: "gone/clock" })).toBeChecked();
  fireEvent.click(screen.getByRole("button", { name: "Save for the whole site" }));
  await waitFor(() => { expect(saved).toHaveLength(1); });
  expect(saved[0]?.parts_off).toContain("button");
  expect(saved[0]?.parts_off).not.toContain("heading");
});

it("says why pages could not be counted", async () => {
  await open();
  fails = true;
  fireEvent.click(screen.getByRole("button", { name: "Count where parts are used" }));
  expect(await screen.findByRole("alert")).toBeInTheDocument();
});

it("says how much of what a page may hold this one takes", async () => {
  await open();
  fireEvent.click(screen.getByRole("button", { name: /problem/i }));
  expect(await screen.findByText("This page: 1 of 1,000 parts, 1 of 768 KB")).toBeInTheDocument();
});
