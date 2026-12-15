import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { ANONYMOUS, renderWithPage, spyVisits, userAuth, visit } from "../test/harness";
import type { MenuItem } from "../types/contract";
import { activeHref, AdminLayout } from "./AdminLayout";
import { AuthLayout } from "./AuthLayout";
import { layoutFor } from "./index";
import { SiteLayout } from "./SiteLayout";

const MENU: MenuItem[] = [
  { label: "Dashboard", href: "/admin" },
  {
    label: "Content",
    href: "/admin/content/content",
    children: [{ label: "Terms", href: "/admin/content/term" }],
  },
  { label: "People", href: "/admin/people", children: [] },
];

describe("activeHref", () => {
  it("picks the longest matching menu entry", () => {
    expect(activeHref(MENU, "/admin")).toBe("/admin");
    expect(activeHref(MENU, "/admin/content/content/123/edit?x=1")).toBe("/admin/content/content");
    expect(activeHref(MENU, "/admin/content/term")).toBe("/admin/content/term");
    expect(activeHref(MENU, "/admin/plugins")).toBe("/admin");
    expect(activeHref(MENU, "/")).toBeNull();
    expect(activeHref([{ label: "Root", href: "/" }], "/anything")).toBe("/");
  });
});

describe("AdminLayout", () => {
  it("renders landmarks, menu, user and flash region", async () => {
    const visits = spyVisits();
    renderWithPage(
      <AdminLayout>
        <p>Page body</p>
      </AdminLayout>,
      { menu: MENU },
      { url: "/admin/people/new" },
    );
    expect(screen.getByRole("banner")).toHaveTextContent("Test Site");
    const nav = screen.getByRole("navigation", { name: "Administration" });
    expect(within(nav).getByRole("link", { name: "People" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "Dashboard" })).not.toHaveAttribute("aria-current");
    expect(within(nav).getByRole("link", { name: "Terms" })).toBeInTheDocument();
    expect(screen.getByRole("main")).toHaveTextContent("Page body");
    expect(screen.getByRole("status")).toBeInTheDocument();
    expect(screen.getByText("admin")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Skip to main content" })).toHaveAttribute("href", "#main");

    const toggle = screen.getByRole("button", { name: "Menu" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(nav).toHaveClass("sidebar--open");

    await userEvent.click(screen.getByRole("button", { name: "Log out" }));
    expect(visit(visits)).toMatchObject({ url: "/logout", method: "post" });
  });

  it("omits the user area when signed out", () => {
    renderWithPage(<AdminLayout>x</AdminLayout>, { auth: ANONYMOUS });
    expect(screen.queryByRole("button", { name: "Log out" })).not.toBeInTheDocument();
  });
});

describe("SiteLayout", () => {
  it("offers log in to anonymous visitors", () => {
    renderWithPage(<SiteLayout>Body</SiteLayout>, { auth: ANONYMOUS });
    expect(screen.getByRole("link", { name: "Log in" })).toHaveAttribute("href", "/login");
    expect(screen.getByRole("contentinfo")).toHaveTextContent("Test Site");
    expect(screen.getByRole("main")).toHaveTextContent("Body");
  });

  it("links administration for users with a menu and logs out", async () => {
    const visits = spyVisits();
    renderWithPage(<SiteLayout>Body</SiteLayout>, { menu: MENU });
    expect(screen.getByRole("link", { name: "Administration" })).toHaveAttribute("href", "/admin");
    await userEvent.click(screen.getByRole("button", { name: "Log out" }));
    expect(visit(visits).url).toBe("/logout");
  });

  it("hides administration without menu entries", () => {
    renderWithPage(<SiteLayout>Body</SiteLayout>, { auth: userAuth([]) });
    expect(screen.queryByRole("link", { name: "Administration" })).not.toBeInTheDocument();
  });
});

describe("AuthLayout", () => {
  it("renders the site name and content", () => {
    renderWithPage(<AuthLayout>Form</AuthLayout>);
    expect(screen.getByRole("link", { name: "Test Site" })).toHaveAttribute("href", "/");
    expect(screen.getByRole("main")).toHaveTextContent("Form");
  });
});

describe("layoutFor", () => {
  it("maps component names to layouts", () => {
    expect(layoutFor("Admin/Content/Index")).toBe(AdminLayout);
    expect(layoutFor("Admin/Plugins/Page")).toBe(AdminLayout);
    expect(layoutFor("Auth/Login")).toBe(AuthLayout);
    expect(layoutFor("Site/Home")).toBe(SiteLayout);
    expect(layoutFor("Error")).toBe(SiteLayout);
  });
});
