import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import Dashboard from "../pages/Admin/Dashboard";
import ConfigIndex from "../pages/Admin/Config/Index";
import { renderPage, spyVisits, visit } from "../test/harness";
import type { ConfigProps, DashboardProps } from "../types/contract";

const SAVE = { url: "/admin/scheduled/settings", method: "put" };

describe("The site's time zone", () => {
  const dashboard: DashboardProps = { stats: { content: 0, users: 1, plugins: 0 }, recent: [], warnings: [] };

  it("is asked for on the dashboard, with this browser's as the suggestion", async () => {
    const visits = spyVisits();
    renderPage(Dashboard, { ...dashboard, time_zone_settings: "/admin/config#time-zone" });
    expect(screen.getByText("Your site has no time zone yet")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Choose another" })).toHaveAttribute("href", "/admin/config#time-zone");
    await userEvent.click(screen.getByRole("button", { name: "Use UTC" }));
    expect(visit(visits)).toMatchObject({ ...SAVE, data: { time_zone: "UTC" } });
  });

  it("is not asked for once it is chosen, or of whoever may not choose it", () => {
    renderPage(Dashboard, { ...dashboard, time_zone_settings: null });
    expect(screen.queryByText("Your site has no time zone yet")).not.toBeInTheDocument();
  });

  const config: ConfigProps = {
    site_settings: { name: "Site", front_page_subtype: "", visitor_account_links: true, home_page: "" },
    home_item: null,
    home_listings: [],
    images: [],
    export_available: false,
    import_preview: null,
    max_archive_bytes: 1,
  };
  const field = () => screen.queryByRole("combobox", { name: /Site time zone/ });

  it("is among the site settings: suggested when there is none, and changed", async () => {
    const visits = spyVisits();
    const { unmount } = renderPage(ConfigIndex, { ...config, time_zone: { chosen: null } });
    expect(field()).toHaveValue("UTC");
    expect(field()).toHaveAccessibleDescription(/None is chosen yet/);
    unmount();
    renderPage(ConfigIndex, { ...config, time_zone: { chosen: "Europe/Berlin" } });
    expect(field()).toHaveValue("Europe/Berlin");
    expect(field()).toHaveAccessibleDescription(/Changes already planned keep their moment/);
    await userEvent.clear(screen.getByRole("combobox", { name: /Site time zone/ }));
    await userEvent.type(screen.getByRole("combobox", { name: /Site time zone/ }), "Asia/Tokyo");
    await userEvent.click(screen.getByRole("button", { name: "Save time zone" }));
    expect(visit(visits)).toMatchObject({ ...SAVE, data: { time_zone: "Asia/Tokyo" } });
  });

  it("is not there for whoever may not set it", () => {
    renderPage(ConfigIndex, { ...config, time_zone: null });
    expect(field()).not.toBeInTheDocument();
  });
});
