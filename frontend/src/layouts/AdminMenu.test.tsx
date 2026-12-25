import { router } from "@inertiajs/react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderWithPage, setPage } from "../test/harness";
import type { MenuGroup, MenuItem } from "../types/contract";
import { AdminLayout } from "./AdminLayout";
import { LITTLE_ROOM } from "./AdminMenu";

const MENU: (MenuItem | MenuGroup)[] = [
  { label: "Dashboard", href: "/admin" },
  {
    group: "content",
    label: "Content",
    children: [
      { label: "Content", href: "/admin/content/content", children: [{ label: "Scheduled", href: "/admin/scheduled" }] },
      { label: "Media", href: "/admin/media" },
    ],
  },
  { group: "plugins", label: "From your plugins", children: [{ label: "Polls", href: "/plugins/polls/" }] },
  { group: "system", label: "System", children: [{ label: "Jobs", href: "/admin/jobs" }] },
  { group: "own", label: "Your account", children: [{ label: "Sign-in security", href: "/admin/account/security" }] },
];

/** A window with little room, or with enough; `resize` changes it while the page is shown. */
function windowWith(little: boolean): { resize: (little: boolean) => void } {
  let matches = little;
  const told = new Set<() => void>();
  vi.stubGlobal("matchMedia", (query: string) => {
    expect(query).toBe(LITTLE_ROOM);
    return {
      get matches() {
        return matches;
      },
      addEventListener: (_: string, tell: () => void) => told.add(tell),
      removeEventListener: (_: string, tell: () => void) => told.delete(tell),
    };
  });
  return {
    resize: (now) => {
      matches = now;
      act(() => {
        told.forEach((tell) => {
          tell();
        });
      });
    },
  };
}

const page = <AdminLayout>x</AdminLayout>;
const shown = (url: string, menu = MENU) => renderWithPage(page, { menu }, { url });
const nav = () => within(screen.getByRole("navigation", { name: "Administration" }));
const group = (name: string) => nav().getByRole("button", { name });
/** The groups that are open, by name. */
const open = () =>
  nav()
    .getAllByRole("button")
    .filter((button) => button.getAttribute("aria-expanded") === "true")
    .map((button) => button.textContent);

const scrolled = vi.fn();

beforeEach(() => {
  window.localStorage.clear();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  scrolled.mockClear();
  Element.prototype.scrollIntoView = scrolled;
});

describe("the menu's groups", () => {
  it("are all there under headings where there is room", () => {
    windowWith(false);
    shown("/admin/jobs");
    expect(nav().queryByRole("button")).not.toBeInTheDocument();
    expect(nav().getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent)).toEqual(["Content", "From your plugins", "System"]);
    expect(within(nav().getByRole("list", { name: "Content" })).getAllByRole("link").map((link) => link.textContent)).toEqual(["Content", "Scheduled", "Media"]);
    expect(nav().getByRole("link", { name: "Jobs" })).toHaveAttribute("aria-current", "page");
  });

  it("fold but for the page's own where there is little room, and follow the window", () => {
    const { resize } = windowWith(true);
    shown("/admin/scheduled");
    expect(open()).toEqual(["Content"]);
    expect(nav().getByRole("link", { name: "Dashboard" })).toBeInTheDocument();
    expect(nav().getByRole("link", { name: "Scheduled" })).toHaveAttribute("aria-current", "page");
    expect(nav().queryByRole("link", { name: "Jobs" })).not.toBeInTheDocument();
    expect(nav().getByRole("heading", { name: "System" })).toBeInTheDocument();
    resize(false);
    expect(nav().getByRole("link", { name: "Jobs" })).toBeInTheDocument();
    expect(nav().queryByRole("button")).not.toBeInTheDocument();
  });

  it("open one at a time by keyboard, and close", async () => {
    windowWith(true);
    shown("/admin/media");
    group("System").focus();
    await userEvent.keyboard("{Enter}");
    expect(open()).toEqual(["System"]);
    expect(scrolled).toHaveBeenCalledTimes(1);
    expect(group("System")).toHaveFocus();
    expect(document.getElementById(group("System").getAttribute("aria-controls") ?? "")).toBeVisible();
    // Where one is stays said, though its link is folded away.
    expect(group("Content")).toHaveAttribute("aria-current", "true");
    expect(group("System")).not.toHaveAttribute("aria-current");
    await userEvent.keyboard(" ");
    expect(open()).toEqual([]);
  });

  it("are remembered in the browser, without asking the server", async () => {
    windowWith(true);
    const visits = vi.spyOn(router, "visit").mockImplementation(() => undefined);
    const first = shown("/admin/media");
    await userEvent.click(group("System"));
    first.unmount();
    const again = shown("/admin/scheduled");
    expect(open(), "another page of the same group").toEqual(["System"]);
    again.unmount();
    const dashboard = shown("/admin");
    expect(open(), "a page in no group").toEqual(["System"]);
    dashboard.unmount();
    shown("/plugins/polls/");
    expect(open(), "a page of another group").toEqual(["From your plugins"]);
    expect(visits).not.toHaveBeenCalled();
    expect(document.cookie).toBe("");
  });

  it("follow the page from group to group", () => {
    windowWith(true);
    const { rerender } = shown("/admin/media");
    for (const [url, group] of [["/admin/jobs", "System"], ["/admin", "System"], ["/admin/account/security", "System"], ["/admin/media", "Content"]] as const) {
      setPage({ menu: MENU }, { url });
      rerender(<AdminLayout>{url}</AdminLayout>);
      expect(open(), url).toEqual([group]);
    }
  });

  it("work without storage and with a stored group that is gone", () => {
    windowWith(true);
    window.localStorage.setItem("corlith-menu-open", ":gone");
    shown("/admin").unmount();
    vi.spyOn(window, "localStorage", "get").mockImplementation(() => {
      throw new Error("refused");
    });
    shown("/admin/jobs");
    expect(open()).toEqual(["System"]);
  });
});

describe("what is one's own", () => {
  const name = () => screen.getByRole("button", { name: "Signed in as admin" });
  const own = () => screen.queryByRole("navigation", { name: "Your account" });

  it("is behind one's name, not in the menu", async () => {
    shown("/admin/account/security");
    expect(nav().queryByText("Sign-in security")).not.toBeInTheDocument();
    expect(own()).not.toBeInTheDocument();
    await userEvent.click(name());
    expect(name()).toHaveAttribute("aria-expanded", "true");
    const link = within(own()!).getByRole("link", { name: "Sign-in security" });
    expect(link).toHaveAttribute("aria-current", "page");
    // Escape closes it and goes back to the name.
    link.focus();
    await userEvent.keyboard("{Escape}");
    expect(own()).not.toBeInTheDocument();
    expect(name()).toHaveFocus();
  });

  it("closes when it is left, and stays while one is in it", async () => {
    shown("/admin");
    name().focus();
    await userEvent.keyboard("{Enter}");
    await userEvent.tab();
    expect(screen.getByRole("link", { name: "Sign-in security" })).toHaveFocus();
    await userEvent.tab();
    expect(own()).not.toBeInTheDocument();
    await userEvent.click(name());
    expect(own()).toBeInTheDocument();
    await userEvent.click(screen.getByRole("main"));
    expect(own()).not.toBeInTheDocument();
  });

  it("is only the name when there is nothing", () => {
    shown("/admin", [MENU[0]!]);
    expect(screen.queryByRole("button", { name: /Signed in as/ })).not.toBeInTheDocument();
    expect(screen.getByText("Signed in as")).toBeInTheDocument();
  });
});
