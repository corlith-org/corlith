import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  choicesFromText,
  choicesToText,
  countCriteria,
  defaultValue,
  emptyListing,
  fieldsOf,
  listFromText,
  listToText,
  presentationsOf,
  removeAt,
  uniqueKey,
  updateAt,
  valueInput,
  visitorOperators,
  without,
} from "../../../lib/listing";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ListingCriterion, ListingDefinition, ListingOptions, ListingPreview, ListingsIndexProps } from "../../../types/contract";
import ListingForm from "./Form";
import ListingsIndex from "./Index";

const OPTIONS: ListingOptions = {
  entity_types: [
    {
      name: "content",
      label: "Content",
      subtypes: [
        {
          name: "article",
          label: "Article",
          presentations: ["full", "summary", "card"],
          fields: [
            { name: "rating", label: "Rating", field_type: "integer", kind: "integer", operators: ["eq", "ne", "in", "gt", "gte", "lt", "lte", "is_null", "is_not_null"], sortable: true, terms: false, groupable: true, multiple: false, target: null },
            { name: "price", label: "Price", field_type: "decimal", kind: "number", operators: ["eq", "gte"], sortable: true, terms: false, groupable: true, multiple: false, target: null },
            { name: "due", label: "Due", field_type: "datetime", kind: "datetime", operators: ["gt", "gte", "lt", "lte", "is_null", "is_not_null", "within_days"], sortable: true, terms: false, groupable: false, multiple: false, target: null },
            { name: "featured", label: "Featured", field_type: "boolean", kind: "boolean", operators: ["eq", "ne"], sortable: true, terms: false, groupable: true, multiple: false, target: null },
            { name: "tags", label: "Tags", field_type: "entity_reference", kind: "reference", operators: ["eq", "ne", "in", "is_null", "is_not_null"], sortable: false, terms: true, groupable: true, multiple: false, target: { entity_type: "term", subtypes: ["topics"] } },
            { name: "body", label: "Body", field_type: "formatted_text", kind: "opaque", operators: [], sortable: false, terms: false, groupable: false, multiple: false, target: null },
          ],
        },
        { name: "page", label: "Page", presentations: ["full", "summary"], fields: [] },
      ],
    },
    { name: "term", label: "Terms", subtypes: [{ name: "topics", label: "Topics", presentations: ["full", "summary"], fields: [] }] },
  ],
  languages: [
    { code: "en", name: "English" },
    { code: "fr", name: "Français" },
  ],
  properties: [
    { name: "title", operators: ["contains"] },
    { name: "published", operators: ["eq", "ne"] },
    { name: "author", operators: ["eq", "in"] },
    { name: "created", operators: ["gt", "gte", "lt", "lte", "within_days"] },
    { name: "updated", operators: ["gt", "gte", "lt", "lte", "within_days"] },
    { name: "language", operators: ["eq", "in"] },
  ],
  limits: {
    max_subtypes: 10,
    max_criteria: 30,
    max_depth: 3,
    max_sorts: 3,
    max_page_size: 50,
    max_visitor_filters: 8,
    max_visitor_sorts: 6,
    max_shown_fields: 12,
    max_within_days: 3650,
    max_followed: 3,
    max_totals: 6,
    max_groups: 100,
  },
};

function json(response: unknown, status = 200): Response {
  return new Response(JSON.stringify(response), { status, headers: { "Content-Type": "application/json" } });
}

const EMPTY_PREVIEW: ListingPreview = { problems: {}, unavailable: null, results: { items: [], total: 0, more: false, checked: false, partial: false, groups: null }, groups: null };

afterEach(() => {
  vi.useRealTimers();
});

describe("listing helpers", () => {
  const condition: ListingCriterion = { kind: "condition", on: "published", op: "eq", value: true };
  const items: ListingCriterion[] = [condition, { kind: "group", match: "any", items: [condition, condition] }];

  it("edit the criteria tree by path", () => {
    expect(countCriteria(items)).toBe(4);
    const changed = updateAt(items, [1, 0], () => ({ ...condition, value: false }));
    expect(changed[1]).toMatchObject({ items: [{ value: false }, { value: true }] });
    // A path through a condition changes nothing.
    expect(updateAt(items, [0, 0], () => ({ ...condition, value: false }))).toEqual(items);
    expect(countCriteria(removeAt(items, [1, 1]))).toBe(3);
    expect(removeAt(items, [0])).toHaveLength(1);
    expect(removeAt(items, [0, 1])).toEqual(items);
  });

  it("type values by kind and operator", () => {
    expect(valueInput("title", undefined, "is_null")).toBe("none");
    expect(valueInput("created", undefined, "within_days")).toBe("days");
    expect(valueInput("author", undefined, "in")).toBe("list");
    expect(valueInput("published", undefined, "eq")).toBe("boolean");
    expect(valueInput("field", "datetime", "gte")).toBe("datetime");
    expect(valueInput("language", undefined, "eq")).toBe("language");
    expect(valueInput("field", "integer", "eq")).toBe("integer");
    expect(valueInput("field", "number", "eq")).toBe("number");
    expect(valueInput("field", "text", "eq")).toBe("text");
    expect(["none", "days", "boolean", "number", "integer", "list", "language", "text"].map((input) => defaultValue(input as never))).toEqual([
      undefined,
      30,
      true,
      0,
      0,
      [],
      "page",
      "",
    ]);
    expect(listFromText("1, x, ,2.5", "number")).toEqual([1, "x", 2.5]);
    expect(listFromText("a, b", "reference")).toEqual(["a", "b"]);
    expect(listToText(["a", 1])).toBe("a, 1");
    expect(listToText("a")).toBe("");
  });

  it("offer fields, presentations and visitor operators of the chosen subtypes", () => {
    expect(fieldsOf(OPTIONS, "content", ["article", "page"]).map((field) => field.name)).toContain("rating");
    expect(fieldsOf(OPTIONS, "nope", ["article"])).toEqual([]);
    expect(presentationsOf(OPTIONS, "content", ["article", "page"])).toEqual(["full", "summary"]);
    expect(presentationsOf(OPTIONS, "content", [])).toEqual(["summary", "full"]);
    expect(presentationsOf(OPTIONS, "nope", ["x"])).toEqual(["summary", "full"]);
    const [rating] = fieldsOf(OPTIONS, "content", ["article"]);
    expect(visitorOperators("title", undefined)).toEqual(["contains"]);
    expect(visitorOperators("author", undefined)).toEqual(["eq"]);
    expect(visitorOperators("updated", undefined)).toEqual(["gte", "lte"]);
    expect(visitorOperators("published", undefined)).toEqual([]);
    expect(visitorOperators("field", rating)).toEqual(["eq", "in", "gte", "lte"]);
    expect(visitorOperators("field", undefined)).toEqual([]);
  });

  it("read choices, make keys and leave members out", () => {
    const choices = choicesFromText("short\nlong: Long ones\n\nx:\n");
    expect(choices).toEqual([
      { value: "short", label: "short" },
      { value: "long", label: "Long ones" },
      { value: "x", label: "x" },
    ]);
    expect(choicesToText(choices)).toBe("short\nlong: Long ones\nx");
    expect(uniqueKey("q", [])).toBe("q");
    expect(uniqueKey("q", ["q", "q_2"])).toBe("q_3");
    expect(without({ a: 1, b: 2 }, "a")).toEqual({ b: 2 });
    expect(emptyListing({ ...OPTIONS, entity_types: [] }).entity_type).toBe("content");
  });
});

describe("Admin/Listings/Index", () => {
  const props: ListingsIndexProps = {
    listings: [
      { name: "news", label: "News", entity_type: "content", subtypes: ["article"], path: "/news", feed: "atom", api: true },
      { name: "hidden", label: "Hidden", entity_type: "content", subtypes: ["page"], path: null, feed: "none", api: false },
      { name: "rss", label: "Feeds", entity_type: "content", subtypes: ["page"], path: "/feeds", feed: "rss", api: false },
    ],
    max_listings: 200,
  };

  it("lists the listings and deletes one after confirmation", async () => {
    const visits = spyVisits();
    renderPage(ListingsIndex, props);
    expect(document.title).toBe("Listings");
    expect(screen.getByRole("link", { name: "New listing" })).toHaveAttribute("href", "/admin/listings/new");
    expect(screen.getByRole("link", { name: "News" })).toHaveAttribute("href", "/admin/listings/news");
    expect(screen.getByText("Atom")).toBeInTheDocument();
    expect(screen.getByText("RSS")).toBeInTheDocument();
    expect(screen.getByText("No page")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Delete the listing News" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/listings/news", method: "delete" });
  });

  it("offers no new listing at the limit", () => {
    renderPage(ListingsIndex, { ...props, max_listings: 3 });
    expect(screen.queryByRole("link", { name: "New listing" })).not.toBeInTheDocument();
    expect(screen.getByText("A site has at most 3 listings.")).toBeInTheDocument();
  });
});

function sent(visits: ReturnType<typeof spyVisits>): ListingDefinition {
  return visit(visits).data as ListingDefinition;
}

describe("Admin/Listings/Form", () => {
  it("builds a new listing: subtypes, criteria, groups, sorts, visitors, show and page", { timeout: 30_000 }, async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(json(EMPTY_PREVIEW));
    const visits = spyVisits();
    renderPage(ListingForm, { listing: null, options: OPTIONS });
    expect(document.title).toBe("New listing");
    fireEvent.change(screen.getByRole("textbox", { name: "Name shown" }), { target: { value: "News" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Key" }), { target: { value: "news" } });
    fireEvent.change(screen.getByRole("textbox", { name: /Description/ }), { target: { value: "All the news" } });
    await userEvent.click(screen.getByRole("checkbox", { name: "Article" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Page" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Page" }));

    // The first condition: published (a yes/no value), switched to "is not".
    const first = within(screen.getByRole("group", { name: "Condition 1" }));
    await userEvent.selectOptions(first.getByRole("combobox", { name: "Value" }), "false");
    await userEvent.selectOptions(first.getByRole("combobox", { name: "Comparison" }), "ne");
    // A second condition on a field (opaque fields are not offered), then its operators.
    await userEvent.click(screen.getByRole("button", { name: "Add a condition" }));
    const second = within(screen.getByRole("group", { name: "Condition 2" }));
    await userEvent.selectOptions(second.getByRole("combobox", { name: "About" }), "field");
    expect(second.queryByRole("option", { name: "Body" })).not.toBeInTheDocument();
    expect(second.getByRole("combobox", { name: "Field" })).toHaveValue("rating");
    fireEvent.change(second.getByRole("spinbutton", { name: "Value" }), { target: { value: "3" } });
    await userEvent.selectOptions(second.getByRole("combobox", { name: "Comparison" }), "gte");
    expect(second.getByRole("spinbutton", { name: "Value" })).toHaveValue(3);
    await userEvent.selectOptions(second.getByRole("combobox", { name: "Comparison" }), "in");
    fireEvent.change(second.getByRole("textbox", { name: /Values/ }), { target: { value: "1, 2" } });
    await userEvent.selectOptions(second.getByRole("combobox", { name: "Field" }), "price");
    fireEvent.change(second.getByRole("spinbutton", { name: "Value" }), { target: { value: "" } });
    fireEvent.change(second.getByRole("spinbutton", { name: "Value" }), { target: { value: "2.5" } });
    // A group holding one created-within condition; groups nest only so deep.
    await userEvent.click(screen.getByRole("button", { name: "Add a group" }));
    const group = within(screen.getByRole("group", { name: "Group 3" }));
    await userEvent.click(group.getByRole("button", { name: "Add a condition to group 3" }));
    const inner = within(screen.getByRole("group", { name: "Condition 3.1" }));
    await userEvent.selectOptions(inner.getByRole("combobox", { name: "About" }), "created");
    await userEvent.selectOptions(inner.getByRole("combobox", { name: "Comparison" }), "within_days");
    fireEvent.change(inner.getByRole("spinbutton", { name: "Days" }), { target: { value: "7" } });
    await userEvent.click(group.getByRole("button", { name: "Add a group to group 3" }));
    const nested = within(screen.getByRole("group", { name: "Group 3.2" }));
    expect(nested.queryByRole("button", { name: /Add a group/ })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove group 3.2" }));
    await userEvent.selectOptions(group.getByRole("combobox", { name: "Which must hold" }), "all");

    // Order: by rating, descending; one more key removed again.
    await userEvent.click(screen.getByRole("button", { name: "Add a sort key" }));
    const sortKey = screen.getByRole("combobox", { name: "Sort key 1" });
    await userEvent.selectOptions(sortKey, "field:rating");
    await userEvent.click(screen.getByRole("button", { name: "Add a sort key" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Sort key 2" }), "title");
    await userEvent.click(screen.getByRole("button", { name: "Remove sort key 2" }));
    fireEvent.change(screen.getByRole("spinbutton", { name: "Results a page" }), { target: { value: "5" } });
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Pages" }), "none");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Pages" }), "pages");

    // A visitor filter on a field, and a visitor sort.
    await userEvent.click(screen.getByRole("button", { name: "Add a visitor filter" }));
    const filter = within(screen.getByRole("group", { name: "Search" }));
    fireEvent.change(filter.getByRole("textbox", { name: "Label" }), { target: { value: "Rated" } });
    const rated = within(screen.getByRole("group", { name: "Rated" }));
    fireEvent.change(rated.getByRole("textbox", { name: "Address key" }), { target: { value: "min" } });
    await userEvent.selectOptions(rated.getByRole("combobox", { name: "About" }), "field");
    await userEvent.selectOptions(rated.getByRole("combobox", { name: "Field" }), "rating");
    await userEvent.selectOptions(rated.getByRole("combobox", { name: "Comparison" }), "gte");
    fireEvent.change(rated.getByRole("textbox", { name: /Choices/ }), { target: { value: "3: Good\n5" } });
    await userEvent.click(screen.getByRole("button", { name: "Add a visitor filter" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove the filter q" }));
    await userEvent.click(screen.getByRole("button", { name: "Add a visitor sort" }));
    const newest = within(screen.getByRole("group", { name: "Newest" }));
    fireEvent.change(newest.getByRole("textbox", { name: "Address key" }), { target: { value: "latest" } });
    fireEvent.change(newest.getByRole("textbox", { name: "Label" }), { target: { value: "Latest" } });
    await userEvent.click(within(screen.getByRole("group", { name: "Latest" })).getByRole("checkbox", { name: "Descending" }));
    await userEvent.click(screen.getByRole("button", { name: "Add a visitor sort" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove the sort newest" }));

    // The address parameter: a term field, required; then an author; then a term again.
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Value from the page address" }), "author");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Value from the page address" }), "term");
    expect(screen.getByRole("combobox", { name: "Term field" })).toHaveValue("tags");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Term field" }), "tags");
    await userEvent.click(screen.getByRole("checkbox", { name: /Required/ }));

    // Shown as a table of two fields.
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Each result" }), "fields");
    await userEvent.click(screen.getByRole("checkbox", { name: "Rating" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Due" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Due" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Featured" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Layout" }), "list");
    fireEvent.change(screen.getByRole("textbox", { name: "Text when nothing matches" }), { target: { value: "None yet." } });

    // A page with a feed, and the web API.
    await userEvent.click(screen.getByRole("checkbox", { name: "The listing has a page" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Path" }), { target: { value: "/news" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Page title" }), { target: { value: "Latest news" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Page description" }), { target: { value: "Fresh" } });
    await userEvent.click(screen.getByRole("checkbox", { name: /search engines/ }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Feed" }), "atom");
    await userEvent.click(screen.getByRole("checkbox", { name: /web API/ }));

    await userEvent.click(screen.getByRole("button", { name: "Save the listing" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/listings", method: "post" });
    const listing = sent(visits);
    expect(listing).toMatchObject({
      name: "news",
      label: "News",
      description: "All the news",
      entity_type: "content",
      subtypes: ["article"],
      sort: [{ by: "field", field: "rating", descending: true }],
      page_size: 5,
      paging: "pages",
      parameter: { kind: "term", field: "tags", required: true },
      show: { style: "fields", fields: ["rating", "featured"], layout: "list" },
      empty_text: "None yet.",
      page: { path: "/news", title: "Latest news", description: "Fresh", noindex: true, feed: "atom" },
      api: true,
    });
    expect(listing.criteria).toEqual({
      match: "all",
      items: [
        { kind: "condition", on: "published", op: "ne", value: false },
        { kind: "condition", on: "field", field: "price", op: "eq", value: 2.5 },
        { kind: "group", match: "all", items: [{ kind: "condition", on: "created", op: "within_days", value: 7 }] },
      ],
    });
    expect(listing.visitor_filters).toEqual([{ key: "min", label: "Rated", on: "field", field: "rating", op: "gte", choices: [{ value: "3", label: "Good" }, { value: "5", label: "5" }] }]);
    expect(listing.visitor_sorts).toEqual([{ key: "latest", label: "Latest", sort: [{ by: "created", descending: false }] }]);
  });

  it("changes an existing listing in place, with every kind of value control", { timeout: 30_000 }, async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(json(EMPTY_PREVIEW));
    const visits = spyVisits();
    const listing: ListingDefinition = {
      ...emptyListing(OPTIONS),
      name: "news",
      label: "News",
      subtypes: ["article"],
      criteria: {
        match: "any",
        items: [
          { kind: "condition", on: "title", op: "contains", value: "rust" },
          { kind: "condition", on: "language", op: "eq", value: "page" },
          { kind: "condition", on: "author", op: "in", value: ["a", "b"] },
          { kind: "condition", on: "updated", op: "gte", value: "2026-01-01T00:00:00Z" },
          { kind: "condition", on: "field", field: "tags", op: "is_null" },
        ],
      },
      parameter: { kind: "author", required: false },
      show: { style: "presentation", presentation: "card" },
      page: { path: "/news", title: "News", description: "", noindex: false, feed: "none" },
    };
    renderPage(ListingForm, { listing, options: OPTIONS }, { errors: { "page.path": "is the address of an item", "criteria.items.0.value": "must be a text" } });
    expect(document.title).toBe("Listing: News");
    expect(screen.getByRole("textbox", { name: "Key" })).toHaveAttribute("readonly");
    expect(screen.getByRole("region", { name: "Problems" })).toHaveTextContent("page.path");
    expect(screen.getAllByText("is the address of an item").length).toBeGreaterThan(1);
    const title = within(screen.getByRole("group", { name: "Condition 1" }));
    fireEvent.change(title.getByRole("textbox", { name: "Value" }), { target: { value: "go" } });
    const language = within(screen.getByRole("group", { name: "Condition 2" }));
    await userEvent.selectOptions(language.getByRole("combobox", { name: "Value" }), "fr");
    const author = within(screen.getByRole("group", { name: "Condition 3" }));
    expect(author.getByRole("textbox", { name: /Values/ })).toHaveValue("a, b");
    const updated = within(screen.getByRole("group", { name: "Condition 4" }));
    fireEvent.change(updated.getByLabelText("Value"), { target: { value: "" } });
    const tags = within(screen.getByRole("group", { name: "Condition 5" }));
    expect(tags.queryByLabelText(/Value/)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove condition 2" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Presentation" }), "full");
    await userEvent.click(screen.getByRole("checkbox", { name: /Required/ }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Value from the page address" }), "");
    await userEvent.click(screen.getByRole("checkbox", { name: "The listing has a page" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Items of" }), "term");
    expect(screen.getByRole("checkbox", { name: "Topics" })).not.toBeChecked();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Each result" }), "fields");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Each result" }), "presentation");
    await userEvent.click(screen.getByRole("button", { name: "Save the listing" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/listings/news", method: "put" });
    const saved = sent(visits);
    expect(saved.page).toBeUndefined();
    expect(saved.parameter).toBeUndefined();
    expect(saved.entity_type).toBe("term");
    expect(saved.subtypes).toEqual([]);
    expect(saved.show).toEqual({ style: "presentation" });
    expect(saved.criteria.items).toEqual([
      { kind: "condition", on: "title", op: "contains", value: "go" },
      { kind: "condition", on: "author", op: "in", value: ["a", "b"] },
      { kind: "condition", on: "updated", op: "gte", value: "" },
      { kind: "condition", on: "field", field: "tags", op: "is_null" },
    ]);
  });

  it("stops adding criteria at the limit", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(json(EMPTY_PREVIEW));
    renderPage(ListingForm, { listing: null, options: { ...OPTIONS, limits: { ...OPTIONS.limits, max_criteria: 1, max_depth: 1 } } });
    expect(screen.getByText("At most 1 criteria.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add a condition" })).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Add a group" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove condition 1" }));
    expect(screen.getByRole("button", { name: "Add a condition" })).toBeEnabled();
  });
});

describe("the live preview", () => {
  function editor() {
    return renderPage(ListingForm, { listing: null, options: OPTIONS });
  }

  async function settle() {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
  }

  it("asks a moment after the last change, with the CSRF header, and shows the results", async () => {
    vi.useFakeTimers();
    document.cookie = "XSRF-TOKEN=tok; path=/";
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      json({
        problems: {},
        unavailable: null,
        results: {
          items: [
            { id: "1", title: "Hello", subtype: "article", published: true, language: "en", created_at: "2026-01-01T00:00:00Z", href: "/hello" },
            { id: "2", title: "Draft", subtype: "article", published: false, language: "en", created_at: "2026-01-01T00:00:00Z", href: null },
          ],
          total: 2,
          more: true,
          checked: true,
          partial: false,
          groups: null,
        },
        groups: null,
      } satisfies ListingPreview),
    );
    editor();
    expect(screen.getByText("Loading the preview…")).toBeInTheDocument();
    await settle();
    expect(fetch).toHaveBeenCalledTimes(1);
    const [url, init] = fetch.mock.calls[0] ?? [];
    expect(url).toBe("/admin/listings/preview");
    expect(init?.headers).toMatchObject({ "X-XSRF-TOKEN": "tok" });
    const region = within(screen.getByRole("region", { name: "Preview" }));
    expect(region.getByRole("link", { name: "Hello" })).toHaveAttribute("href", "/hello");
    expect(region.getByText("Draft")).toBeInTheDocument();
    expect(region.getByText("2 results")).toBeInTheDocument();
    expect(region.getByText(/More results follow/)).toBeInTheDocument();
    expect(region.getByText(/access rules decide/)).toBeInTheDocument();
    document.cookie = "XSRF-TOKEN=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/";
  });

  it("shows the problems, why it shows nothing, or that nothing matches", async () => {
    vi.useFakeTimers();
    const fetch = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(json({ problems: { subtypes: "name 1 to 10 content types" }, unavailable: null, results: null }))
      .mockResolvedValueOnce(json({ problems: {}, unavailable: "its content types no longer exist", results: null }))
      .mockResolvedValueOnce(json({ problems: {}, unavailable: null, results: { items: [], total: null, more: false, checked: false, partial: false, groups: null } }));
    editor();
    await settle();
    expect(screen.getByText(/Fix these/)).toBeInTheDocument();
    expect(screen.getByText("name 1 to 10 content types")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Name shown" }), { target: { value: "A" } });
    await settle();
    expect(screen.getByText("This listing shows nothing: its content types no longer exist.")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Name shown" }), { target: { value: "B" } });
    await settle();
    expect(screen.getByText("Nothing matches.")).toBeInTheDocument();
    expect(fetch).toHaveBeenCalledTimes(3);
  });

  it("reports a refusal or a malformed answer", async () => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(json({ error: { message: "Too many previews." } }, 429))
      .mockResolvedValueOnce(json({ nothing: true }))
      .mockRejectedValueOnce(new TypeError("offline"));
    editor();
    await settle();
    expect(screen.getByText("Too many previews.")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Name shown" }), { target: { value: "A" } });
    await settle();
    expect(screen.getByText("The preview could not be loaded.")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Name shown" }), { target: { value: "B" } });
    await settle();
    expect(screen.getByText("The preview could not be loaded.")).toBeInTheDocument();
  });

  it("ignores an answer to an earlier version", async () => {
    vi.useFakeTimers();
    let answerFirst: (response: Response) => void = () => undefined;
    let failFirst: (error: unknown) => void = () => undefined;
    const fetch = vi
      .spyOn(globalThis, "fetch")
      .mockReturnValueOnce(
        new Promise<Response>((resolve) => {
          answerFirst = resolve;
        }),
      )
      .mockReturnValueOnce(
        new Promise<Response>((_, reject) => {
          failFirst = reject;
        }),
      )
      .mockResolvedValueOnce(json({ problems: {}, unavailable: "the newest answer", results: null }));
    editor();
    await settle();
    fireEvent.change(screen.getByRole("textbox", { name: "Name shown" }), { target: { value: "A" } });
    await settle();
    fireEvent.change(screen.getByRole("textbox", { name: "Name shown" }), { target: { value: "B" } });
    await settle();
    expect(fetch).toHaveBeenCalledTimes(3);
    expect(screen.getByText(/the newest answer/)).toBeInTheDocument();
    await act(async () => {
      answerFirst(json({ problems: {}, unavailable: "a stale answer", results: null }));
      failFirst(new TypeError("late"));
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(screen.queryByText(/a stale answer/)).not.toBeInTheDocument();
    expect(screen.getByText(/the newest answer/)).toBeInTheDocument();
  });
});
