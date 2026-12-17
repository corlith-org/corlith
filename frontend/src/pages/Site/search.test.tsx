import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { PieceView } from "../../components/Pieces";
import { SearchForm, Segments } from "../../components/SearchForm";
import { pageKind } from "../../lib/theme";
import { ANONYMOUS, renderPage, spyVisits, visit } from "../../test/harness";
import { t } from "../../test/messages";
import type { SearchResult, SiteSearchProps } from "../../types/contract";
import SiteSearch from "./Search";

const HOSTILE = "<img src=x onerror=alert(1)>";

function result(overrides: Partial<SearchResult> = {}): SearchResult {
  return {
    id: "0190a000-0000-7000-8000-0000000000a1",
    entity_type: "content",
    subtype: "article",
    language: "en",
    title: [{ text: "Garden", mark: true }, { text: " tools" }],
    snippet: [{ text: "… spades for the " }, { text: "garden", mark: true }, { text: " …" }],
    href: "/garden-tools",
    ...overrides,
  };
}

function props(overrides: Partial<SiteSearchProps> = {}, found: Partial<SiteSearchProps["found"]> = {}): SiteSearchProps {
  return {
    search: { query: "garden", action: "/search", throttled: null },
    found: {
      items: [result()],
      terms: ["garden"],
      total: 1,
      page: 1,
      page_size: 10,
      pages: 1,
      more: false,
      ...found,
    },
    ...overrides,
  };
}

describe("Site/Search", () => {
  it("is a page kind of its own", () => {
    expect(pageKind("Site/Search")).toBe("search");
  });

  it("shows the results with marked words, linked, and announces the count", () => {
    const { container } = renderPage(SiteSearch, props(), { auth: ANONYMOUS });
    expect(document.title).toBe("Search: garden");
    expect(screen.getByRole("heading", { level: 1, name: "Search" })).toBeInTheDocument();
    expect(screen.getByRole("searchbox", { name: t("ui-search-field") })).toHaveValue("garden");
    expect(screen.getByRole("status")).toHaveTextContent("1 result");
    const link = screen.getByRole("link", { name: "Garden tools" });
    expect(link).toHaveAttribute("href", "/garden-tools");
    const marks = Array.from(container.querySelectorAll("mark")).map((mark) => mark.textContent);
    expect(marks).toEqual(["Garden", "garden"]);
    expect(screen.queryByRole("navigation", { name: "Pagination" })).not.toBeInTheDocument();
  });

  it("renders hostile text as text, never as markup", () => {
    const { container } = renderPage(
      SiteSearch,
      props(
        { search: { query: HOSTILE, action: "/search", throttled: null } },
        { items: [result({ title: [{ text: HOSTILE, mark: true }], snippet: [{ text: HOSTILE }], href: undefined })] },
      ),
    );
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getAllByText(HOSTILE).length).toBeGreaterThanOrEqual(2);
    // Without an address, the title is not a link.
    expect(screen.queryByRole("link", { name: HOSTILE })).not.toBeInTheDocument();
  });

  it("says when nothing was found, and when nothing was asked yet", () => {
    const { unmount } = renderPage(SiteSearch, props({}, { items: [], total: 0 }));
    expect(screen.getByRole("status")).toHaveTextContent(t("site-search-none"));
    expect(screen.queryByRole("region", { name: t("site-search-results") })).not.toBeInTheDocument();
    unmount();
    renderPage(SiteSearch, props({ search: { query: "", action: "/search", throttled: null } }, { items: [], terms: [], total: 0 }));
    expect(document.title).toBe("Search");
    expect(screen.getByRole("status")).toHaveTextContent("");
    expect(screen.getByText(t("site-search-prompt"))).toBeInTheDocument();
  });

  it("says how long to wait when searches were throttled", () => {
    renderPage(SiteSearch, props({ search: { query: "garden", action: "/search", throttled: 12 } }, { items: [], total: 0 }));
    expect(screen.getByRole("status")).toHaveTextContent(t("site-search-throttled", { seconds: 12 }));
    expect(screen.queryByText(t("site-search-prompt"))).not.toBeInTheDocument();
  });

  it("pages keeping the query, in the page's language", () => {
    renderPage(
      SiteSearch,
      props(
        { search: { query: "garden tools", action: "/fr/search", throttled: null } },
        { items: [result()], total: 25, page: 2, pages: 3, more: true },
      ),
    );
    expect(screen.getByRole("status")).toHaveTextContent("25 results");
    const pager = within(screen.getByRole("navigation", { name: "Pagination" }));
    expect(pager.getByRole("link", { name: "Previous" })).toHaveAttribute("href", "/fr/search?q=garden+tools");
    expect(pager.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/fr/search?q=garden+tools&page=3");
  });

  it("searches with a GET visit to the form's action", async () => {
    const visits = spyVisits();
    renderPage(SiteSearch, props({ search: { query: "", action: "/fr/search", throttled: null } }, { items: [], terms: [], total: 0 }));
    const box = screen.getByRole("searchbox", { name: t("ui-search-field") });
    await userEvent.type(box, "  orchids ");
    await userEvent.click(screen.getByRole("button", { name: t("common-search") }));
    expect(visit(visits)).toMatchObject({ url: "/fr/search", method: "get", data: { q: "orchids" } });
    await userEvent.clear(box);
    await userEvent.click(screen.getByRole("button", { name: t("common-search") }));
    expect(visit(visits)).toMatchObject({ url: "/fr/search", data: {} });
  });
});

describe("the search piece and segments", () => {
  it("renders the search piece as a labelled search form", async () => {
    const visits = spyVisits();
    render(<PieceView piece={{ kind: "search", id: "find", title: null, action: "/de/search" }} site="Site" logo={null} />);
    const region = screen.getByRole("region", { name: t("ui-search-site") });
    const form = within(region).getByRole("search", { name: t("ui-search-site") });
    expect(form).toHaveAttribute("action", "/de/search");
    expect(form).toHaveAttribute("method", "get");
    const box = within(form).getByRole("searchbox", { name: t("ui-search-field") });
    expect(box).toHaveAttribute("id", "piece-find-q");
    expect(box).toHaveAttribute("name", "q");
    await userEvent.type(box, "garden");
    await userEvent.click(within(form).getByRole("button", { name: t("common-search") }));
    expect(visit(visits)).toMatchObject({ url: "/de/search", data: { q: "garden" } });
  });

  it("titles the piece when it has a title", () => {
    render(<PieceView piece={{ kind: "search", id: "find", title: "Find", action: "/search" }} site="Site" logo={null} />);
    expect(screen.getByRole("heading", { level: 2, name: "Find" })).toBeInTheDocument();
  });

  it("marks only marked segments", () => {
    const { container } = render(
      <p>
        <Segments segments={[{ text: "a " }, { text: "b", mark: true }, { text: " c", mark: false }]} />
      </p>,
    );
    expect(container.textContent).toBe("a b c");
    expect(container.querySelectorAll("mark")).toHaveLength(1);
    render(<SearchForm action="/search" />);
    expect(screen.getAllByRole("searchbox")[0]).toHaveValue("");
  });

  it("searches what is in the box, even when it was typed before the scripts took over", async () => {
    const visits = spyVisits();
    render(<SearchForm action="/search" query="old" />);
    const box = screen.getByRole("searchbox");
    // Typed into the server-rendered field: the DOM holds it, no change event was seen.
    (box as HTMLInputElement).value = "  garden  ";
    await userEvent.click(screen.getByRole("button", { name: t("common-search") }));
    expect(visit(visits)).toMatchObject({ url: "/search", method: "get", data: { q: "garden" } });
  });
});
