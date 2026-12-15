import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderWithPage } from "../test/harness";
import type { Layout, NavLink } from "../types/contract";
import { Breadcrumbs } from "./Breadcrumbs";
import { NavTree } from "./NavTree";
import { PageHead } from "./PageHead";

function nav(id: string, title: string, overrides: Partial<NavLink> = {}): NavLink {
  return { id, title, href: `/${id}`, external: false, active: false, in_trail: false, children: [], ...overrides };
}

function layout(overrides: Partial<Layout["meta"]> = {}): Layout {
  return {
    canonical_url: "https://example.com/about",
    menus: {},
    breadcrumbs: [],
    meta: {
      title: "About us",
      description: "Who we are",
      noindex: false,
      og: { title: "About us", description: "Who we are", type: "article", url: "https://example.com/about", site_name: "Test Site" },
      ...overrides,
    },
  };
}

describe("NavTree", () => {
  it("renders nested links, marks the page and the trail, and escapes titles", () => {
    render(
      <NavTree
        label="Main"
        links={[
          nav("about", "About", { in_trail: true, children: [nav("team", "Team <script>alert(1)</script>", { active: true, in_trail: true })] }),
          nav("blog", "Blog"),
        ]}
      />,
    );
    const region = screen.getByRole("navigation", { name: "Main" });
    expect(within(region).getAllByRole("list")).toHaveLength(2);
    expect(within(region).getByRole("link", { name: "About" })).toHaveClass("nav-tree__link--trail");
    expect(within(region).getByRole("link", { name: "About" })).not.toHaveAttribute("aria-current");
    const team = within(region).getByRole("link", { name: "Team <script>alert(1)</script>" });
    expect(team).toHaveAttribute("aria-current", "page");
    expect(team).toHaveAttribute("href", "/team");
    expect(region.querySelector("script")).toBeNull();
    expect(within(region).getByRole("link", { name: "Blog" })).not.toHaveClass("nav-tree__link--trail");
  });

  it("links to other sites with a plain anchor that protects the opener", () => {
    render(<NavTree label="Main" links={[nav("ext", "Elsewhere", { href: "https://example.org/", external: true })]} />);
    const link = screen.getByRole("link", { name: "Elsewhere" });
    expect(link).toHaveAttribute("href", "https://example.org/");
    expect(link).toHaveAttribute("rel", "noopener noreferrer");
  });

  it("renders nothing for an empty menu", () => {
    render(<NavTree label="Main" links={[]} />);
    expect(screen.queryByRole("navigation")).not.toBeInTheDocument();
  });
});

describe("Breadcrumbs", () => {
  it("shows the trail with the last crumb as the current page", () => {
    render(
      <Breadcrumbs
        crumbs={[
          { title: "Home", href: "/" },
          { title: "Docs", href: "/docs" },
          { title: "Guide", href: null },
        ]}
      />,
    );
    const region = screen.getByRole("navigation", { name: "Breadcrumb" });
    expect(within(region).getAllByRole("listitem")).toHaveLength(3);
    expect(within(region).getByRole("link", { name: "Docs" })).toHaveAttribute("href", "/docs");
    expect(within(region).queryByRole("link", { name: "Guide" })).not.toBeInTheDocument();
    expect(within(region).getByText("Guide")).toHaveAttribute("aria-current", "page");
  });

  it("is hidden when there is only the page itself", () => {
    render(<Breadcrumbs crumbs={[{ title: "Home", href: null }]} />);
    expect(screen.queryByRole("navigation")).not.toBeInTheDocument();
  });

  it("does not link a middle crumb without an address", () => {
    render(
      <Breadcrumbs
        crumbs={[
          { title: "Home", href: "/" },
          { title: "Section", href: null },
          { title: "Page", href: null },
        ]}
      />,
    );
    expect(screen.queryByRole("link", { name: "Section" })).not.toBeInTheDocument();
    expect(screen.getByText("Section")).not.toHaveAttribute("aria-current");
  });
});

const fallback = { title: "Fallback", description: "Fallback description", ogTitle: "Fallback og", ogType: "article" as const };

describe("PageHead", () => {
  it("writes the title, canonical address, description and Open Graph tags from the layout", () => {
    renderWithPage(<PageHead layout={layout()} fallback={fallback} />);
    expect(document.title).toBe("About us");
    expect(document.querySelector('link[rel="canonical"]')).toHaveAttribute("href", "https://example.com/about");
    expect(document.querySelector('meta[name="description"]')).toHaveAttribute("content", "Who we are");
    expect(document.querySelector('meta[name="robots"]')).toBeNull();
    expect(document.querySelector('meta[property="og:title"]')).toHaveAttribute("content", "About us");
    expect(document.querySelector('meta[property="og:description"]')).toHaveAttribute("content", "Who we are");
    expect(document.querySelector('meta[property="og:type"]')).toHaveAttribute("content", "article");
    expect(document.querySelector('meta[property="og:url"]')).toHaveAttribute("content", "https://example.com/about");
    expect(document.querySelector('meta[property="og:site_name"]')).toHaveAttribute("content", "Test Site");
  });

  it("leaves out an empty description and marks noindex", () => {
    renderWithPage(<PageHead layout={layout({ description: "", noindex: true, og: { title: "T", description: "", type: "website", url: "u", site_name: "S" } })} fallback={fallback} />);
    expect(document.querySelector('meta[name="description"]')).toBeNull();
    expect(document.querySelector('meta[property="og:description"]')).toBeNull();
    expect(document.querySelector('meta[name="robots"]')).toHaveAttribute("content", "noindex");
  });

  it("keeps the values as attribute text, never markup", () => {
    renderWithPage(<PageHead layout={layout({ title: '"><script>x</script>', description: '"><img src=x>' })} fallback={fallback} />);
    expect(document.querySelector("script")).toBeNull();
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector('meta[name="description"]')).toHaveAttribute("content", '"><img src=x>');
  });

  it("falls back without a layout", () => {
    renderWithPage(<PageHead layout={undefined} fallback={fallback} />);
    expect(document.title).toBe("Fallback");
    expect(document.querySelector('meta[name="description"]')).toHaveAttribute("content", "Fallback description");
    expect(document.querySelector('meta[property="og:title"]')).toHaveAttribute("content", "Fallback og");
    expect(document.querySelector('meta[property="og:type"]')).toHaveAttribute("content", "article");
    expect(document.querySelector('link[rel="canonical"]')).toBeNull();
  });
});
