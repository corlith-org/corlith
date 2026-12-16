import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { router } from "@inertiajs/react";
import { describe, expect, it, vi } from "vitest";
import { subtype, entity, ENTITY_ID, renderTree } from "../../test/fixtures";
import { renderPage } from "../../test/harness";
import SitePreview from "./Preview";

import type * as InertiaReactModule from "@inertiajs/react";

vi.mock("@inertiajs/react", async (importOriginal) => {
  const actual = await importOriginal<typeof InertiaReactModule>();
  const harness = await import("../../test/harness");
  return { ...actual, usePage: harness.usePageStub, Head: harness.HeadStub, usePoll: vi.fn() };
});

describe("Site/Preview", () => {
  it("shows the unsaved draft as the public page would, marked as a preview, and switches presentations", async () => {
    const get = vi.spyOn(router, "get").mockImplementation(() => undefined);
    renderPage(SitePreview, {
      subtype: subtype(),
      entity: entity({ title: "Draft title" }),
      display: renderTree(),
      markup: {},
      urls: {},
      media: {},
      preview: { presentation: "full", presentations: [{ name: "full" }, { name: "summary" }], edit_url: `/admin/content/content/${ENTITY_ID}/edit` },
    });
    expect(screen.getByRole("heading", { level: 1, name: "Draft title" })).toBeInTheDocument();
    expect(screen.getByText(/This is your unsaved draft/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Back to editing" })).toHaveAttribute("href", `/admin/content/content/${ENTITY_ID}/edit`);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Presentation" }), "summary");
    expect(get).toHaveBeenCalledWith(window.location.pathname, { presentation: "summary" }, { preserveScroll: true });
  });
});
