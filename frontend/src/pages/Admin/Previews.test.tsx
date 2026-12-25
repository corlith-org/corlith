import type * as InertiaReactModule from "@inertiajs/react";
import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { renderPage } from "../../test/harness";
import type { SitePreview } from "../../types/contract";
import PreviewsPage from "./Previews";

vi.mock("@inertiajs/react", async (original) => {
  const actual = await original<typeof InertiaReactModule>();
  const harness = await import("../../test/harness");
  return { ...actual, usePage: harness.usePageStub, Head: harness.HeadStub };
});

function preview(overrides: Partial<SitePreview> = {}): SitePreview {
  return {
    id: "0197",
    name: "spring",
    address: "http://spring.localhost:8100",
    state: "ready",
    created_at: "2026-01-02T00:00:00Z",
    expires_at: "2026-01-16T00:00:00Z",
    personal_data: false,
    web_api: false,
    comparison: null,
    ...overrides,
  };
}

describe("Admin/Previews", () => {
  it("says on a preview that it has none, and at a site how one is made", () => {
    const { unmount } = renderPage(PreviewsPage, { previews: null });
    expect(screen.getByText("This site is a preview")).toBeInTheDocument();
    unmount();
    renderPage(PreviewsPage, { previews: [] });
    expect(screen.getByText("corlith preview create NAME")).toBeInTheDocument();
  });

  it("shows a preview with what differed, and only reads", () => {
    const changes = [
      { name: "content/article/first", side: "both", how: "changed", parts: ["title", "fields.body"], stand_in: false },
      { name: "config:menu.main", side: "preview", how: "changed", parts: [], stand_in: true },
    ] as const;
    const comparison = {
      at: "2026-01-03T00:00:00Z",
      counts: { preview: 8, live: 0, both: 1, same: 0 },
      changes: changes.map((change) => ({ ...change, parts: [...change.parts] })),
    };
    renderPage(PreviewsPage, { previews: [preview({ comparison })] });
    const section = screen.getByRole("region", { name: /spring/ });
    const table = within(section).getByRole("table", { name: "Differences between the preview spring and this site" });
    expect(within(table).getByRole("rowheader", { name: "content/article/first" })).toBeInTheDocument();
    expect(within(table).getByText("title, fields.body")).toBeInTheDocument();
    expect(within(table).getByText(/in place of personal data/)).toBeInTheDocument();
    expect(within(section).getByText("Only the first 2 of 9 are listed here. The command line lists all.")).toBeInTheDocument();
    expect(within(section).getByText(/corlith preview promote spring --dry-run/)).toBeInTheDocument();
    expect(within(section).queryByRole("button")).toBeNull();
  });

  it("offers no command for a preview that is over", () => {
    renderPage(PreviewsPage, { previews: [preview({ state: "over", personal_data: true })] });
    expect(screen.getByText("Over", { selector: "span" })).toBeInTheDocument();
    expect(screen.getByText(/treat it like the site itself/)).toBeInTheDocument();
    expect(screen.queryByText(/corlith preview diff/)).toBeNull();
  });
});
