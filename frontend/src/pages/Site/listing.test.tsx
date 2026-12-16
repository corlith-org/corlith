import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { ListingPager, ListingResults, fieldOf } from "../../components/ListingResults";
import { entity, listingDescription, renderTree } from "../../test/fixtures";
import { ANONYMOUS, renderPage, spyVisits, visit } from "../../test/harness";
import { t } from "../../test/messages";
import type { ListingDescription, RenderTree, SiteListingProps } from "../../types/contract";
import SiteListing from "./Listing";

const A = "0190a000-0000-7000-8000-0000000000a1";
const B = "0190a000-0000-7000-8000-0000000000b2";

function tree(id: string, fields: Record<string, string>, section = false): RenderTree {
  const items = Object.entries(fields).map(([name, text]) => ({
    kind: "field" as const,
    key: name,
    field: name,
    label: name,
    label_position: "none" as const,
    multiple: false,
    values: [{ kind: "text" as const, text }],
  }));
  return renderTree({ id, items: section ? [{ kind: "section", key: "s", label: "S", items }] : items });
}

function props(overrides: Partial<SiteListingProps> = {}): SiteListingProps {
  return {
    listing: listingDescription(),
    parameter: null,
    chosen: { filters: {}, sort: null },
    results: {
      items: [entity({ id: A, title: "First" }), entity({ id: B, title: "Second" })],
      total: 12,
      page: 2,
      page_size: 2,
      pages: 6,
      more: true,
    },
    displays: { [A]: tree(A, { body: "Alpha body" }) },
    markup: {},
    media: {},
    urls: { [A]: "/news/first" },
    ...overrides,
  };
}

describe("ListingResults", () => {
  const context = { markup: {}, media: {}, urls: { [A]: "/a" } };
  const items = [
    { id: A, title: "First" },
    { id: B, title: "Second" },
  ];

  it("shows each result through its tree, titles linked when they have an address", () => {
    render(<ListingResults listing={listingDescription()} items={items} displays={{ [A]: tree(A, { body: "Alpha" }) }} context={context} />);
    expect(screen.getByRole("heading", { level: 2, name: "First" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "First" })).toHaveAttribute("href", "/a");
    expect(screen.queryByRole("link", { name: "Second" })).not.toBeInTheDocument();
    expect(screen.getByText("Alpha")).toBeInTheDocument();
  });

  it("shows a table of the chosen fields, from top level and sections", () => {
    const listing = listingDescription({
      show: {
        style: "fields",
        layout: "table",
        fields: [
          { name: "rating", label: "Rating" },
          { name: "colour", label: "Colour" },
        ],
      },
    });
    render(
      <ListingResults
        listing={listing}
        items={items}
        displays={{ [A]: tree(A, { rating: "5" }), [B]: tree(B, { colour: "red" }, true) }}
        context={context}
      />,
    );
    const table = screen.getByRole("table", { name: "News" });
    expect(within(table).getAllByRole("columnheader").map((cell) => cell.textContent)).toEqual(["Title", "Rating", "Colour"]);
    expect(within(table).getByRole("rowheader", { name: "First" })).toBeInTheDocument();
    expect(within(table).getByRole("cell", { name: "5" })).toBeInTheDocument();
    expect(within(table).getByRole("cell", { name: "red" })).toBeInTheDocument();
  });

  it("shows a list of the fields each result has", () => {
    const listing = listingDescription({ show: { style: "fields", layout: "list", fields: [{ name: "rating", label: "Rating" }] } });
    render(<ListingResults listing={listing} items={items} displays={{ [A]: tree(A, { rating: "5" }) }} context={context} level={3} />);
    expect(screen.getByRole("heading", { level: 3, name: "First" })).toBeInTheDocument();
    expect(screen.getByText("Rating")).toBeInTheDocument();
    expect(screen.getByText("5")).toBeInTheDocument();
    expect(screen.getAllByRole("term")).toHaveLength(1);
  });

  it("says when nothing matches, in the listing's words or its own", () => {
    const { unmount } = render(<ListingResults listing={listingDescription()} items={[]} displays={{}} context={context} />);
    expect(screen.getByText(t("ui-listing-empty"))).toBeInTheDocument();
    unmount();
    render(<ListingResults listing={listingDescription({ empty_text: "No news is good news." })} items={[]} displays={{}} context={context} />);
    expect(screen.getByText("No news is good news.")).toBeInTheDocument();
  });

  it("finds fields only where they are", () => {
    expect(fieldOf(undefined, "x")).toBeUndefined();
    expect(fieldOf(tree(A, { a: "1" }, true), "b")).toBeUndefined();
    expect(fieldOf(tree(A, { a: "1" }, true), "a")?.field).toBe("a");
  });
});

describe("ListingPager", () => {
  it("links the pages around the current one, keeping the choices", () => {
    render(<ListingPager base="/news" query={{ q: "rust", sort: undefined }} page={2} pages={3} total={5} more />);
    expect(screen.getByText("5 results")).toBeInTheDocument();
    expect(screen.getByText("Page 2 of 3")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Previous" })).toHaveAttribute("href", "/news?q=rust");
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/news?q=rust&page=3");
  });

  it("pages without a total by whether more follow", () => {
    render(<ListingPager base="/news" query={{}} page={1} pages={null} total={null} more />);
    expect(screen.queryByText(/results/)).not.toBeInTheDocument();
    expect(screen.getByText("Page 1")).toBeInTheDocument();
    expect(screen.getByText("Previous")).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/news?page=2");
  });

  it("reaches later pages through their continuation while access hooks decide", () => {
    render(<ListingPager base="/news" query={{ q: "rust" }} page={3} pages={null} total={null} more after="l1.abc" />);
    expect(screen.getByText("Page 3")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/news?q=rust&after=l1.abc");
    expect(screen.getByRole("link", { name: "First page" })).toHaveAttribute("href", "/news?q=rust");
  });

  it("shows no links on a single page", () => {
    render(<ListingPager base="/news" query={{}} page={1} pages={1} total={1} more={false} />);
    expect(screen.getByText("1 result")).toBeInTheDocument();
    expect(screen.queryByRole("list")).not.toBeInTheDocument();
  });

  it("disables next on the last page", () => {
    render(<ListingPager base="/news" query={{}} page={3} pages={3} total={6} more={false} />);
    expect(screen.getByText("Next")).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("link", { name: "Previous" })).toHaveAttribute("href", "/news?page=2");
  });
});

const FILTERS: ListingDescription["visitor_filters"] = [
  { key: "q", label: "Search", input: "text", multiple: false, choices: [] },
  { key: "min", label: "At least", input: "number", multiple: false, choices: [] },
  { key: "since", label: "Since", input: "date", multiple: false, choices: [] },
  { key: "featured", label: "Featured", input: "boolean", multiple: false, choices: [] },
  { key: "kind", label: "Kind", input: "choice", multiple: false, choices: [{ value: "short", label: "Short" }] },
  { key: "tag", label: "Tags", input: "id", multiple: true, choices: [] },
];

describe("Site/Listing", () => {
  it("shows the results, the pages and the feed", () => {
    renderPage(SiteListing, props({ listing: listingDescription({ description: "What happened", feed: "/news/feed" }) }), { auth: ANONYMOUS });
    expect(screen.getByRole("heading", { level: 1, name: "News" })).toBeInTheDocument();
    expect(document.title).toBe("News");
    expect(screen.getByText("What happened")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "First" })).toHaveAttribute("href", "/news/first");
    expect(screen.getByText("Alpha body")).toBeInTheDocument();
    expect(screen.getByText("Page 2 of 6")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Feed" })).toHaveAttribute("href", "/news/feed");
    // No choices to offer: no search form.
    expect(screen.queryByRole("search")).not.toBeInTheDocument();
  });

  it("titles a term's page by the term and pages below its address", () => {
    renderPage(
      SiteListing,
      props({
        parameter: { kind: "term", id: A, title: "Rust" },
        chosen: { filters: { q: "x" }, sort: "best" },
        listing: listingDescription({ visitor_filters: [FILTERS[0]].filter((f) => f !== undefined) }),
      }),
    );
    expect(screen.getByRole("heading", { level: 1, name: "News: Rust" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", `/news/${A}?q=x&sort=best&page=3`);
    expect(screen.getByRole("searchbox", { name: "Search" })).toHaveValue("x");
  });

  it("pages an author's listing at its address, and shows one page when paging is off", () => {
    const { unmount } = renderPage(SiteListing, props({ parameter: { kind: "author", id: B } }));
    expect(screen.getByRole("heading", { level: 1, name: "News" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", `/news/${B}?page=3`);
    unmount();
    renderPage(SiteListing, props({ listing: listingDescription({ paging: "none", path: null }) }));
    expect(screen.queryByRole("navigation", { name: "Pagination" })).not.toBeInTheDocument();
  });

  it("applies the visitor's filters and sort with a visit, empty ones left out", async () => {
    const visits = spyVisits();
    renderPage(
      SiteListing,
      props({
        listing: listingDescription({ visitor_filters: FILTERS, visitor_sorts: [{ key: "best", label: "Best first" }] }),
        chosen: { filters: { kind: "short" }, sort: null },
      }),
    );
    const form = within(screen.getByRole("search", { name: "Filter News" }));
    await userEvent.type(form.getByRole("searchbox", { name: "Search" }), " rust ");
    await userEvent.type(form.getByRole("textbox", { name: "At least" }), "4");
    fireEvent.change(form.getByLabelText("Since"), { target: { value: "2026-01-01" } });
    await userEvent.selectOptions(form.getByRole("combobox", { name: "Featured" }), "false");
    expect(form.getByRole("combobox", { name: "Kind" })).toHaveValue("short");
    await userEvent.selectOptions(form.getByRole("combobox", { name: "Kind" }), "");
    expect(form.getByText("Separate several values with commas.")).toBeInTheDocument();
    await userEvent.type(form.getByRole("textbox", { name: /Tags/ }), "  ");
    await userEvent.selectOptions(form.getByRole("combobox", { name: "Order" }), "best");
    await userEvent.click(form.getByRole("button", { name: "Show" }));
    const sent = visit(visits);
    expect(sent.url).toBe("/news");
    expect(sent.method).toBe("get");
    expect(sent.data).toEqual({ q: "rust", min: "4", since: "2026-01-01", featured: "false", sort: "best" });
  });
});
