import { router } from "@inertiajs/react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { AliasRow, PathsAliasesProps, PathsPatternsProps, PathsSettingsProps, RegenerateStatus } from "../../../types/contract";
import PathsAliases, { POLL_INTERVAL } from "./Aliases";
import PathsPatterns from "./Patterns";
import PathsPlugins from "./Plugins";
import PathsSettings from "./Settings";

function alias(overrides: Partial<AliasRow> = {}): AliasRow {
  return {
    id: "a1",
    path: "/about",
    entity_type: "content",
    entity_id: "e1",
    language: null,
    title: "About us",
    manual: false,
    updated_at: "2026-01-02T03:04:05Z",
    edit_url: "/admin/content/content/e1/edit",
    ...overrides,
  };
}

function status(overrides: Partial<RegenerateStatus> = {}): RegenerateStatus {
  return { state: "running", subtype: null, total: 10, done: 4, changed: 2, started_at: null, finished_at: null, error: null, ...overrides };
}

function aliasProps(overrides: Partial<PathsAliasesProps> = {}): PathsAliasesProps {
  return {
    aliases: { items: [alias(), alias({ id: "a2", path: "/gone", title: null, manual: true, edit_url: null })], total: 2, limit: 50, offset: 0 },
    filters: { q: "" },
    subtypes: [
      { entity_type: "content", name: "article", label: "Article", has_pattern: true },
      { entity_type: "content", name: "page", label: "Basic page", has_pattern: false },
      { entity_type: "term", name: "topics", label: "Topics", has_pattern: true },
    ],
    regenerate: null,
    collisions: [],
    can_redirect: false,
    ...overrides,
  };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("Admin/Paths/Aliases", () => {
  it("lists the aliases with their item, origin and links", () => {
    renderPage(PathsAliases, aliasProps());
    expect(document.title).toBe("Addresses");
    const table = screen.getByRole("table", { name: "Addresses" });
    expect(within(table).getByRole("link", { name: "About us" })).toHaveAttribute("href", "/admin/content/content/e1/edit");
    expect(within(table).getByText("(deleted, or not shown to you)")).toBeInTheDocument();
    expect(within(table).getByText("Generated")).toBeInTheDocument();
    expect(within(table).getByText("Manual")).toBeInTheDocument();
    const nav = screen.getByRole("navigation", { name: "Addresses" });
    expect(within(nav).getByRole("link", { name: "Patterns" })).toHaveAttribute("href", "/admin/paths/patterns");
    expect(within(nav).getByRole("link", { name: "Settings" })).toHaveAttribute("href", "/admin/paths/settings");
    expect(within(nav).getByRole("link", { name: "Aliases" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: "Reset" })).not.toBeInTheDocument();
  });

  it("names a translation's address by its language and marks the title with it", () => {
    const french = { code: "fr", name: "Français", dir: "ltr" as const };
    renderPage(PathsAliases, aliasProps({ aliases: { items: [alias({ path: "/a-propos", language: french, title: "À propos" })], total: 1, limit: 50, offset: 0 } }));
    const table = screen.getByRole("table", { name: "Addresses" });
    expect(within(table).getByText("À propos")).toHaveAttribute("lang", "fr");
    expect(within(table).getByText("Français")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Addresses naming more than one item" })).not.toBeInTheDocument();
  });

  it("lists addresses naming more than one item, linking only what may be seen", () => {
    const collisions = [
      {
        path: "/twice",
        held: [
          { entity_type: "content", language: null, title: "First", edit_url: "/admin/content/content/e1/edit" },
          { entity_type: "content", language: { code: "fr", name: "Français", dir: "ltr" as const }, title: null, edit_url: null },
          { entity_type: null, language: null, title: null, edit_url: null },
        ],
      },
    ];
    renderPage(PathsAliases, aliasProps({ collisions, can_redirect: true }));
    const section = screen.getByRole("region", { name: "Addresses naming more than one item" });
    expect(within(section).getByRole("link", { name: "/twice" })).toHaveAttribute("href", "/admin/paths?q=%2Ftwice");
    expect(within(section).getByRole("link", { name: "First" })).toHaveAttribute("href", "/admin/content/content/e1/edit");
    expect(within(section).getByText("(deleted, or not shown to you)")).toBeInTheDocument();
    expect(within(section).getByRole("link", { name: "A redirect made by hand" })).toHaveAttribute("href", "/admin/redirects?q=%2Ftwice");
    expect(within(section).getAllByRole("link")).toHaveLength(3);
  });

  it("does not link a redirect for someone who may not administer redirects", () => {
    const collisions = [{ path: "/twice", held: [{ entity_type: null, language: null, title: null, edit_url: null }] }];
    renderPage(PathsAliases, aliasProps({ collisions }));
    expect(screen.getByText("A redirect made by hand").closest("a")).toBeNull();
  });

  it("searches with a GET visit and paginates keeping the search", async () => {
    const visits = spyVisits();
    renderPage(PathsAliases, aliasProps({ aliases: { items: [alias()], total: 120, limit: 50, offset: 0 }, filters: { q: "ab" } }));
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/paths?q=ab&offset=50");
    expect(screen.getByRole("link", { name: "Reset" })).toHaveAttribute("href", "/admin/paths");
    const box = screen.getByRole("searchbox", { name: "Search addresses and titles" });
    await userEvent.clear(box);
    await userEvent.type(box, "team");
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/paths?q=team", method: "get" });
  });

  it("shows empty states", () => {
    renderPage(PathsAliases, aliasProps({ aliases: { items: [], total: 0, limit: 50, offset: 0 } }));
    expect(screen.getByText("No content has an address yet.")).toBeInTheDocument();
    renderPage(PathsAliases, aliasProps({ aliases: { items: [], total: 0, limit: 50, offset: 0 }, filters: { q: "zzz" } }));
    expect(screen.getByText("No address matches this search.")).toBeInTheDocument();
  });

  it("edits an address by hand and shows its error", async () => {
    const visits = spyVisits();
    renderPage(PathsAliases, aliasProps(), { errors: { path: "the address is reserved" } });
    await userEvent.click(screen.getByRole("button", { name: "Edit the address /about" }));
    const form = screen.getByRole("form", { name: "Edit the address /about" });
    const input = within(form).getByRole("textbox", { name: "Address" });
    expect(input).toHaveAccessibleDescription("the address is reserved");
    await userEvent.clear(input);
    await userEvent.type(input, "/team");
    await userEvent.click(within(form).getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/paths/a1", method: "put", data: { path: "/team" } });
    sent.options.onSuccess?.({} as never);
    await userEvent.click(within(form).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("form", { name: "Edit the address /about" })).not.toBeInTheDocument();
  });

  it("deletes after confirmation", async () => {
    const visits = spyVisits();
    renderPage(PathsAliases, aliasProps());
    await userEvent.click(screen.getByRole("button", { name: "Delete the address /about" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/paths/a1", method: "delete" });
  });

  it("regenerates everything, one content type or one term set", async () => {
    const visits = spyVisits();
    renderPage(PathsAliases, aliasProps());
    const select = screen.getByRole("combobox", { name: "Regenerate aliases of" });
    expect(within(select).getAllByRole("option").map((option) => option.textContent)).toEqual([
      "All content types and term sets",
      "Article",
      "Basic page",
      "Term set: Topics",
    ]);
    await userEvent.click(screen.getByRole("button", { name: "Regenerate aliases" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/paths/regenerate", method: "post", data: { entity_type: "", subtype: "" } });
    await userEvent.selectOptions(select, "content:article");
    await userEvent.click(screen.getByRole("button", { name: "Regenerate aliases" }));
    expect(visit(visits)).toMatchObject({ data: { entity_type: "content", subtype: "article" } });
    await userEvent.selectOptions(select, "term:topics");
    await userEvent.click(screen.getByRole("button", { name: "Regenerate aliases" }));
    expect(visit(visits)).toMatchObject({ data: { entity_type: "term", subtype: "topics" } });
  });

  it("names a term set's regeneration, and one recorded before term sets", () => {
    renderPage(PathsAliases, aliasProps({ regenerate: status({ entity_type: "term", subtype: "topics" }) }));
    expect(screen.getByRole("heading", { name: "Regeneration of Topics" })).toBeInTheDocument();
    renderPage(PathsAliases, aliasProps({ regenerate: status({ entity_type: undefined, subtype: "page" }) }));
    expect(screen.getByRole("heading", { name: "Regeneration of Basic page" })).toBeInTheDocument();
  });

  it("shows progress and polls only while the job is queued or running", () => {
    vi.useFakeTimers();
    const reload = vi.spyOn(router, "reload").mockImplementation(() => undefined);
    const { unmount } = renderPage(PathsAliases, aliasProps({ regenerate: status({ subtype: "article" }) }));
    expect(screen.getByRole("status")).toHaveTextContent("Running: 4 of 10 items checked, 2 changed.");
    expect(screen.getByRole("heading", { name: "Regeneration of Article" })).toBeInTheDocument();
    const bar = screen.getByLabelText("Regeneration progress");
    expect(bar.tagName).toBe("PROGRESS");
    expect(bar).toHaveAttribute("value", "4");
    expect(bar).toHaveAttribute("max", "10");
    expect(screen.getByRole("button", { name: "Regenerate aliases" })).toBeDisabled();
    act(() => {
      vi.advanceTimersByTime(POLL_INTERVAL);
    });
    expect(reload).toHaveBeenCalledTimes(1);
    expect(reload).toHaveBeenCalledWith({ only: ["regenerate"] });
    unmount();
    act(() => {
      vi.advanceTimersByTime(POLL_INTERVAL * 3);
    });
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("does not poll a finished job, and shows a failure", () => {
    vi.useFakeTimers();
    const reload = vi.spyOn(router, "reload").mockImplementation(() => undefined);
    renderPage(PathsAliases, aliasProps({ regenerate: status({ state: "failed", done: 3, error: "the database went away" }) }));
    expect(screen.getByRole("status")).toHaveTextContent("Failed");
    expect(screen.getByText("the database went away")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Regeneration of every content type and term set" })).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(POLL_INTERVAL * 3);
    });
    expect(reload).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Regenerate aliases" })).toBeEnabled();
  });

  it("fills the bar when finished", () => {
    renderPage(PathsAliases, aliasProps({ regenerate: status({ state: "done", done: 10, total: 10, subtype: "gone" }) }));
    expect(screen.getByLabelText("Regeneration progress")).toHaveAttribute("value", "10");
    expect(screen.getByRole("heading", { name: "Regeneration of gone" })).toBeInTheDocument();
  });
});

describe("Admin/Paths/Patterns", () => {
  const props: PathsPatternsProps = {
    subtypes: [
      { entity_type: "content", name: "article", label: "Article", alias: "/news/{title}", title: "{title}", description: "" },
      { entity_type: "content", name: "page", label: "Basic page", alias: "", title: "", description: "" },
      { entity_type: "term", name: "topics", label: "Topics", alias: "topics/{parents}/{title}", title: "", description: "" },
    ],
    tokens: [
      { name: "title", description: "The item's title" },
      { name: "year", description: "Year of creation" },
    ],
  };

  it("lists the tokens and one form per content type", () => {
    renderPage(PathsPatterns, props);
    expect(document.title).toBe("Address patterns");
    expect(screen.getAllByText("{title}", { selector: "code" })).toHaveLength(1);
    expect(screen.getByText("The item's title")).toBeInTheDocument();
    const form = screen.getByRole("form", { name: "Patterns for Article" });
    expect(within(form).getByRole("textbox", { name: "Address pattern" })).toHaveValue("/news/{title}");
    expect(within(form).getByRole("textbox", { name: "Address pattern" })).toHaveAccessibleDescription("Tokens: {title} {year}");
    expect(screen.getByRole("form", { name: "Patterns for Basic page" })).toBeInTheDocument();
  });

  it("saves one content type's patterns and shows errors only under that form", async () => {
    const visits = spyVisits();
    renderPage(PathsPatterns, props, { errors: { alias: "unknown token {nope}" } });
    const form = screen.getByRole("form", { name: "Patterns for Article" });
    expect(within(screen.getByRole("form", { name: "Patterns for Basic page" })).queryByText("unknown token {nope}")).not.toBeInTheDocument();
    await userEvent.type(within(form).getByRole("textbox", { name: "Description pattern" }), "About {{title}");
    await userEvent.click(within(form).getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/paths/patterns/content/article",
      method: "put",
      data: { alias: "/news/{title}", title: "{title}", description: "About {title}" },
    });
    expect(within(form).getByRole("textbox", { name: "Address pattern" })).toHaveAccessibleDescription(/unknown token \{nope\}/);
    await userEvent.type(within(form).getByRole("textbox", { name: "Page title pattern" }), "!");
    expect(within(screen.getByRole("form", { name: "Patterns for Basic page" })).queryByText("unknown token {nope}")).not.toBeInTheDocument();
  });

  it("puts term sets in their own group and saves one to its type's address", async () => {
    const visits = spyVisits();
    renderPage(PathsPatterns, props);
    expect(screen.getByRole("heading", { name: "Content types", level: 2 })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Term sets", level: 2 })).toBeInTheDocument();
    const form = screen.getByRole("form", { name: "Patterns for Topics" });
    expect(within(form).getByRole("textbox", { name: "Address pattern" })).toHaveValue("topics/{parents}/{title}");
    await userEvent.click(within(form).getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/paths/patterns/term/topics", method: "put" });
  });

  it("copes with no tokens, no content types and no term sets", () => {
    renderPage(PathsPatterns, { subtypes: [], tokens: [] });
    expect(screen.getByText("No tokens are available.")).toBeInTheDocument();
    expect(screen.getByText("There are no content types.")).toBeInTheDocument();
    expect(screen.getByText("There are no term sets.")).toBeInTheDocument();
  });
});

describe("Admin/Paths/Settings", () => {
  const props: PathsSettingsProps = {
    settings: {
      transliterate: true,
      case: "redirect",
      sitemap: false,
      robots: "User-agent: *\nDisallow: /private",
      redirects_per_item: 10,
    },
    default_robots: "User-agent: *\nDisallow:",
    sitemap_url: "/sitemap.xml",
    robots_url: "/robots.txt",
  };

  it("shows the settings and links to the generated files", () => {
    renderPage(PathsSettings, props);
    expect(document.title).toBe("Address settings");
    expect(screen.getByRole("checkbox", { name: /Turn accented/ })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Publish a sitemap" })).not.toBeChecked();
    expect(screen.getByRole("combobox", { name: "An address in the wrong letter case" })).toHaveValue("redirect");
    expect(screen.getByRole("link", { name: "the sitemap" })).toHaveAttribute("href", "/sitemap.xml");
    expect(screen.getByRole("link", { name: "robots.txt" })).toHaveAttribute("href", "/robots.txt");
    expect(screen.getByRole("spinbutton", { name: "Old addresses kept per page" })).toHaveValue(10);
  });

  it("saves changes, restores the default robots.txt and shows its error", async () => {
    const visits = spyVisits();
    renderPage(PathsSettings, props, { errors: { robots: "too long" } });
    expect(screen.getByRole("textbox", { name: "robots.txt" })).toHaveAccessibleDescription("too long");
    await userEvent.click(screen.getByRole("checkbox", { name: "Publish a sitemap" }));
    await userEvent.click(screen.getByRole("checkbox", { name: /Turn accented/ }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "An address in the wrong letter case" }), "not_found");
    await userEvent.click(screen.getByRole("button", { name: "Restore the default robots.txt" }));
    expect(screen.getByRole("textbox", { name: "robots.txt" })).toHaveValue("User-agent: *\nDisallow:");
    const kept = screen.getByRole("spinbutton", { name: "Old addresses kept per page" });
    await userEvent.clear(kept);
    await userEvent.type(kept, "25");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/paths/settings",
      method: "put",
      data: {
        transliterate: false,
        case: "not_found",
        sitemap: true,
        robots: "User-agent: *\nDisallow:",
        redirects_per_item: 25,
      },
    });
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "An address in the wrong letter case" }), "redirect");
    await userEvent.type(screen.getByRole("textbox", { name: "robots.txt" }), "x");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ data: { case: "redirect" } });
  });
});

describe("Admin/Paths/Plugins", () => {
  it("saves where a plugin's pages answer, and says when an address is not in use", async () => {
    const visits = spyVisits();
    const pages = [
      { route: "", own: "/plugins/events/", proposed: "/events", address: "/events", in_use: false },
      { route: "event/{slug}", own: "/plugins/events/event/{slug}", proposed: "/events/{slug}", address: "/fairs/{slug}", in_use: true },
    ];
    renderPage(PathsPlugins, { plugins: [{ id: "events", name: "Events", pages }] }, { errors: { "addresses.event/{slug}": "Keep {slug}." } });
    expect(screen.getAllByText("Not in use: another page has this address")).toHaveLength(1);
    expect(screen.getByText("Keep {slug}.")).toBeInTheDocument();
    await userEvent.clear(screen.getByRole("textbox", { name: "Address of /plugins/events/" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/paths/plugins/events",
      method: "put",
      data: { addresses: { "": "", "event/{slug}": "/fairs/{slug}" } },
    });
  });

  it("says when there are none", () => {
    renderPage(PathsPlugins, { plugins: [] });
    expect(screen.getByText("No running plugin has public pages.")).toBeInTheDocument();
  });
});
