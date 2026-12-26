import axe from "axe-core";
import { screen, within } from "@testing-library/react";
import { renderToString } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { pageKind } from "../../lib/theme";
import { renderPage, setPage } from "../../test/harness";
import Account from "./Account";

const pages = [
  { title: "My tickets", href: "/plugins/desk/mine" },
  { title: "My courses", href: "/courses/mine" },
];

describe("Site/Account", () => {
  it("lists the pages as links under one heading", async () => {
    const { container } = renderPage(Account, { pages, address: null });
    expect(screen.getByRole("heading", { level: 1, name: "Your account" })).toBeInTheDocument();
    const links = within(screen.getByRole("list")).getAllByRole("link");
    expect(links.map((link) => [link.textContent, link.getAttribute("href")])).toEqual(pages.map((page) => [page.title, page.href]));
    expect((await axe.run(container, { rules: { region: { enabled: false }, "color-contrast": { enabled: false } } })).violations).toEqual([]);
  });

  it("says when there is nothing", () => {
    renderPage(Account, { pages: [], address: null });
    expect(screen.getByText("There is nothing for you here yet.")).toBeInTheDocument();
    expect(screen.queryByRole("list")).toBeNull();
  });

  it("leads to the person's address, and says when it is not confirmed", () => {
    const address = { href: "/account/address", email: "ann@example.com", confirmed: false };
    const { container, unmount } = renderPage(Account, { pages: [], address });
    expect(container).toHaveTextContent("Your email address: ann@example.com (not confirmed).");
    expect(screen.getByRole("link", { name: "Confirm or change your address" })).toHaveAttribute("href", "/account/address");
    expect(screen.queryByText("There is nothing for you here yet.")).toBeNull();
    unmount();
    expect(renderPage(Account, { pages, address: { ...address, confirmed: true } }).container).not.toHaveTextContent("not confirmed");
  });

  it("is a page of the site that needs no script", () => {
    expect(pageKind("Site/Account")).toBe("item");
    setPage({});
    expect(renderToString(<Account pages={pages} address={null} />)).toContain('href="/courses/mine"');
  });
});
