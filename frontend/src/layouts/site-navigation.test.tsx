import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderWithPage } from "../test/harness";
import type { Layout, NavLink } from "../types/contract";
import { SiteLayout } from "./SiteLayout";

function nav(id: string, title: string, overrides: Partial<NavLink> = {}): NavLink {
  return { id, title, href: `/${id}`, external: false, active: false, in_trail: false, children: [], ...overrides };
}

function layout(menus: Layout["menus"]): Layout {
  return {
    canonical_url: "https://example.com/",
    menus,
    breadcrumbs: [],
    meta: { title: "", description: "", noindex: false, og: { title: "", description: "", type: "website", url: "", site_name: "" } },
  };
}

describe("SiteLayout navigation", () => {
  it("shows the main menu in the header and the footer menu in the footer", () => {
    renderWithPage(
      <SiteLayout>Body</SiteLayout>,
      {
        layout: layout({
          main: [nav("about", "About", { active: true, in_trail: true }), nav("ext", "Docs", { href: "https://example.org/", external: true })],
          footer: [nav("privacy", "Privacy")],
          other: [nav("hidden", "Not shown")],
        }),
      },
    );
    const main = within(screen.getByRole("banner")).getByRole("navigation", { name: "Main" });
    expect(within(main).getByRole("link", { name: "About" })).toHaveAttribute("aria-current", "page");
    expect(within(main).getByRole("link", { name: "Docs" })).toHaveAttribute("rel", "noopener noreferrer");
    const footer = within(screen.getByRole("contentinfo")).getByRole("navigation", { name: "Footer" });
    expect(within(footer).getByRole("link", { name: "Privacy" })).toHaveAttribute("href", "/privacy");
    expect(screen.queryByText("Not shown")).not.toBeInTheDocument();
  });

  it("renders titles as text", () => {
    renderWithPage(<SiteLayout>Body</SiteLayout>, { layout: layout({ main: [nav("x", "<script>alert(1)</script>")] }) });
    expect(screen.getByRole("link", { name: "<script>alert(1)</script>" })).toBeInTheDocument();
    expect(document.querySelector("nav script")).toBeNull();
  });

  it("shows no navigation without a layout (the error page) or without links", () => {
    renderWithPage(<SiteLayout>Body</SiteLayout>);
    expect(screen.queryByRole("navigation", { name: "Main" })).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Footer" })).not.toBeInTheDocument();
    expect(screen.getByRole("navigation", { name: "Account" })).toBeInTheDocument();
  });
});
