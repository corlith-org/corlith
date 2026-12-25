import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { subtype, entity, ENTITY_ID, renderTree } from "../../test/fixtures";
import { renderPage } from "../../test/harness";
import type { Layout } from "../../types/contract";
import SiteEntity from "./Entity";
import Home from "./Home";

const layout: Layout = {
  canonical_url: "https://example.com/about-us",
  menus: {},
  breadcrumbs: [
    { title: "Home", href: "/" },
    { title: "About", href: "/about" },
    { title: "Hello world", href: null },
  ],
  meta: {
    title: "Custom title",
    description: "Custom description",
    noindex: true,
    og: { title: "Custom og", description: "Custom og description", type: "article", url: "https://example.com/about-us", site_name: "Test Site" },
  },
};

describe("Site/Home with a layout", () => {
  const items = { items: [entity(), entity({ id: "e2", title: "Second" })], total: 2, limit: 10, offset: 0 };

  it("links each item by its alias, else by its id", () => {
    renderPage(Home, { items, urls: { [ENTITY_ID]: "/about-us" }, displays: {}, markup: {}, media: {} });
    expect(screen.getByRole("link", { name: "Hello world" })).toHaveAttribute("href", "/about-us");
    expect(screen.getByRole("link", { name: "Second" })).toHaveAttribute("href", "/content/e2");
  });

  it("writes the head from the layout", () => {
    renderPage(Home, { items, urls: {}, displays: {}, markup: {}, media: {}, layout });
    expect(document.title).toBe("Custom title");
    expect(document.querySelector('link[rel="canonical"]')).toHaveAttribute("href", "https://example.com/about-us");
    expect(document.querySelector('meta[name="robots"]')).toHaveAttribute("content", "noindex");
    expect(document.querySelector('meta[property="og:site_name"]')).toHaveAttribute("content", "Test Site");
  });
});

describe("Site/Entity with a layout", () => {
  it("writes the head and shows the breadcrumbs", () => {
    renderPage(SiteEntity, { subtype: subtype(), entity: entity(), display: renderTree(), markup: {}, urls: {}, media: {}, layout });
    expect(document.title).toBe("Custom title");
    expect(document.querySelector('meta[property="og:description"]')).toHaveAttribute("content", "Custom og description");
    const crumbs = screen.getByRole("navigation", { name: "Breadcrumb" });
    expect(within(crumbs).getByRole("link", { name: "About" })).toHaveAttribute("href", "/about");
    expect(within(crumbs).getByText("Hello world")).toHaveAttribute("aria-current", "page");
  });

  it("shows no title over a design that hides it, and no name of the field", () => {
    const styles = { sheets: [], frame: "theme" as const, reading_bar: false, hide_title: true };
    const display = renderTree({ items: [{ kind: "field", key: "field:page", field: "page", label: "Page", label_position: "top", multiple: false, values: [{ kind: "composition", parts: [{ part: "paragraph", runs: [{ text: "Words" }] }], styles }] }] });
    renderPage(SiteEntity, { subtype: subtype(), entity: entity(), display, markup: {}, urls: {}, media: {}, layout }, { page_styles: styles } as object);
    expect(screen.getByText("Words")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Hello world" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
    expect(screen.queryByText("Page")).toBeNull();
  });

  it("says type and date under the title unless the presentation leaves them out", () => {
    const props = { subtype: subtype(), entity: entity(), display: renderTree(), markup: {}, urls: {}, media: {} };
    const { container, unmount } = renderPage(SiteEntity, props);
    expect(container.querySelector(".entity__header time")).not.toBeNull();
    unmount();
    renderPage(SiteEntity, { ...props, byline: false });
    expect(document.querySelector(".entity__header time")).toBeNull();
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Hello world");
  });

  it("has no breadcrumbs without a layout", () => {
    renderPage(SiteEntity, { subtype: subtype(), entity: entity(), display: renderTree(), markup: {}, urls: {}, media: {} });
    expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).not.toBeInTheDocument();
    expect(document.title).toBe("Hello world");
  });
});
