import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ShareLinksProps } from "../../../types/contract";
import Scheduled from "./Scheduled";
import ShareLinks from "./ShareLinks";

const URL = "/admin/content/content/0190a000/share-links";
const ADDRESS = "https://example.com/shared-preview/item?token=abc";

function props(overrides: Partial<ShareLinksProps> = {}): ShareLinksProps {
  return {
    item: { title: "Draft", edit_url: "/admin/content/content/0190a000/edit" },
    url: URL,
    links: [
      { id: "l1", made_by: "ada", by_token: false, made_at: "2027-01-01T09:00:00Z", until: "2027-01-08T09:00:00Z", first_opened_at: null },
      { id: "l2", made_by: "ben", by_token: true, made_at: "2027-01-01T08:00:00Z", until: "2027-01-08T08:00:00Z", first_opened_at: "2027-01-02T08:00:00Z" },
    ],
    shareable: true,
    lifetime: { default_days: 7, max_days: 30 },
    created: null,
    ...overrides,
  };
}

describe("Admin/Content/ShareLinks", () => {
  it("makes a link for the days chosen, the site's usual number first", async () => {
    const visits = spyVisits();
    renderPage(ShareLinks, props());
    const days = screen.getByRole("spinbutton", { name: /Days it works/ });
    expect(days).toHaveValue(7);
    await userEvent.clear(days);
    await userEvent.type(days, "3");
    await userEvent.click(screen.getByRole("button", { name: "Make a link" }));
    expect(visit(visits)).toMatchObject({ url: URL, method: "post", data: { days: 3 } });
  });

  it("shows a new address with a way to copy it, and says when that failed", async () => {
    const user = userEvent.setup();
    renderPage(ShareLinks, props({ created: { address: ADDRESS, until: "2027-01-08T09:00:00Z" } }));
    expect(screen.getByRole("textbox", { name: "Address of the link" })).toHaveValue(ADDRESS);
    const copy = screen.getByRole("button", { name: "Copy the link" });
    await user.click(copy);
    expect(await screen.findByText("Copied")).toBeInTheDocument();
    const failing = vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new Error("refused"));
    await user.click(copy);
    expect(await screen.findByText(/could not be copied/)).toBeInTheDocument();
    failing.mockRestore();
  });

  it("lists who made each link and withdraws one, or all", async () => {
    const visits = spyVisits();
    renderPage(ShareLinks, props());
    expect(screen.getByRole("rowheader", { name: "ben, with an API token" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /Withdraw the link by ada/ }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Withdraw" }));
    expect(visit(visits)).toMatchObject({ url: `${URL}/l1`, method: "delete" });
    await userEvent.click(screen.getByRole("button", { name: "Withdraw all links" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Withdraw all links" }));
    expect(visit(visits, 1)).toMatchObject({ url: URL, method: "delete" });
  });

  it("offers no link for what is public", () => {
    renderPage(ShareLinks, props({ shareable: false, links: [] }));
    expect(screen.queryByRole("button", { name: "Make a link" })).toBeNull();
    expect(screen.getByText(/no preview to share/)).toBeInTheDocument();
  });
});

describe("the longest time of a link", () => {
  it("is set beside the scheduled changes", async () => {
    const visits = spyVisits();
    renderPage(Scheduled, { items: [], time_zone: "UTC", can_administer: true, settings_url: null, preview_links: { max_days: 30, limit: 90 } });
    const days = screen.getByRole("spinbutton", { name: /Longest a link/ });
    await userEvent.clear(days);
    await userEvent.type(days, "14");
    await userEvent.click(screen.getByRole("button", { name: "Save the longest time" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/scheduled/preview-links", method: "put", data: { max_days: 14 } });
  });
});
