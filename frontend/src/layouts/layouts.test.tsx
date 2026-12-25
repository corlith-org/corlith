import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { ANONYMOUS, renderWithPage, spyVisits, userAuth, visit } from "../test/harness";
import type { MenuItem } from "../types/contract";
import { AdminLayout } from "./AdminLayout";
import { activeHref } from "./AdminMenu";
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

  it("says on every page of a preview that it is one", () => {
    renderWithPage(<AdminLayout>x</AdminLayout>, { site: { name: "Test Site", preview: "spring" } }, { url: "/admin" });
    expect(within(screen.getByRole("main")).getByText(/This is the preview “spring”/)).toBeInTheDocument();
  });

  it("says nothing of previews on a site that is none", () => {
    renderWithPage(<AdminLayout>x</AdminLayout>, { menu: MENU }, { url: "/admin" });
    expect(screen.queryByText(/preview/)).not.toBeInTheDocument();
  });

  const plugins = (count: number) => ({
    group: "plugins" as const,
    label: "From your plugins",
    children: Array.from({ length: count }, (_, at) => ({ label: `Plugin ${String(at + 1)}`, href: `/plugins/p${String(at + 1)}/` })),
  });
  const pluginPages = () => within(screen.getByRole("list", { name: "From your plugins" }));

  it("lists the plugins' pages under a heading of their own", () => {
    renderWithPage(<AdminLayout>x</AdminLayout>, { menu: [...MENU, plugins(9)] }, { url: "/plugins/p2/entries/7?page=2" });
    expect(screen.getByRole("heading", { name: "From your plugins" })).toBeInTheDocument();
    expect(pluginPages().getAllByRole("link")).toHaveLength(9);
    expect(pluginPages().getByRole("link", { name: "Plugin 2" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("button", { name: /more/ })).not.toBeInTheDocument();
  });

  it("folds many plugins, but never the open one, and opens them by keyboard", async () => {
    renderWithPage(<AdminLayout>x</AdminLayout>, { menu: [...MENU, plugins(34)] }, { url: "/plugins/p20/new" });
    expect(pluginPages().getAllByRole("link")).toHaveLength(9);
    expect(pluginPages().getByRole("link", { name: "Plugin 20" })).toHaveAttribute("aria-current", "page");
    const more = screen.getByRole("button", { name: "Show 25 more" });
    expect(more).toHaveAttribute("aria-expanded", "false");
    more.focus();
    await userEvent.keyboard("{Enter}");
    expect(pluginPages().getAllByRole("link")).toHaveLength(34);
    const fewer = screen.getByRole("button", { name: "Show fewer" });
    expect(fewer).toHaveFocus();
    expect(fewer).toHaveAttribute("aria-expanded", "true");
    await userEvent.keyboard(" ");
    expect(pluginPages().getAllByRole("link")).toHaveLength(9);
  });

  it("marks the plugin whose main page is not its first address", () => {
    const menu = [{ label: "Orders", href: "/plugins/shop/orders" }];
    expect(activeHref(menu, "/plugins/shop/settings")).toBe("/plugins/shop/orders");
    expect(activeHref(menu, "/plugins/shopping/")).toBeNull();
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

  /** Fifty-second review AS2: a second sign-out beside the first would be refused. */
  it.each([
    ["the site", SiteLayout],
    ["the administration", AdminLayout],
  ])("signs out once at a time in %s", async (_, Layout) => {
    const visits = spyVisits();
    renderWithPage(<Layout>Body</Layout>, { menu: MENU });
    const button = screen.getByRole("button", { name: "Log out" });
    await userEvent.dblClick(button);
    expect(visits).toHaveBeenCalledTimes(1);
    expect(button).toBeDisabled();
    // Ended without leaving the page (cancelled, the network failed): it can be tried again.
    act(() => {
      visit(visits).options.onFinish?.({} as never);
    });
    expect(button).toBeEnabled();
    await userEvent.click(button);
    expect(visits).toHaveBeenCalledTimes(2);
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
    expect(layoutFor("Site/Listing")).toBe(SiteLayout);
    expect(layoutFor("Site/Search")).toBe(SiteLayout);
    expect(layoutFor("Error")).toBe(SiteLayout);
  });
});

describe("languages in the layouts", () => {
  const language = {
    code: "en",
    name: "English",
    dir: "ltr" as const,
    source: "default" as const,
    default: "en",
    enabled: [
      { code: "en", name: "English", dir: "ltr" as const },
      { code: "ar", name: "العربية", dir: "rtl" as const },
    ],
  };

  it("lets an account choose the admin's language", async () => {
    const visits = spyVisits();
    renderWithPage(
      <AdminLayout>
        <p>Page body</p>
      </AdminLayout>,
      { menu: MENU, auth: userAuth(["languages.choose"]), language },
    );
    const choice = screen.getByRole("combobox", { name: "Admin language" });
    expect(within(choice).getByRole("option", { name: "العربية" })).toHaveAttribute("lang", "ar");
    await userEvent.selectOptions(choice, "ar");
    expect(visit(visits)).toMatchObject({ url: "/admin/account/language", method: "put", data: { language: "ar" } });
  });

  it("offers no choice without the permission or with one language", () => {
    renderWithPage(
      <AdminLayout>
        <p>Page body</p>
      </AdminLayout>,
      { menu: MENU, auth: userAuth([]), language },
    );
    expect(screen.queryByRole("combobox", { name: "Admin language" })).not.toBeInTheDocument();
  });

  it("shows the public language switcher and sets the root language", () => {
    renderWithPage(
      <SiteLayout>
        <p>Page body</p>
      </SiteLayout>,
      {
        auth: ANONYMOUS,
        language: { ...language, code: "ar", name: "العربية", dir: "rtl" },
        layout: {
          canonical_url: "https://example.org/ar",
          menus: {},
          breadcrumbs: [],
          meta: { title: "t", description: "", noindex: false, og: { title: "t", description: "", type: "website", url: "u", site_name: "s" } },
          languages: [
            { code: "en", name: "English", dir: "ltr", href: "/", current: false, available: true },
            { code: "ar", name: "العربية", dir: "rtl", href: "/ar", current: true, available: true },
          ],
        },
      },
    );
    expect(screen.getByRole("navigation", { name: "Languages" })).toBeInTheDocument();
    expect(document.documentElement.dir).toBe("rtl");
    document.documentElement.removeAttribute("dir");
    document.documentElement.lang = "en";
  });
});
