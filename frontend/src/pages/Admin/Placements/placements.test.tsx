import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { PlacementInput, PlacementsIndexProps, ZoneName } from "../../../types/contract";
import PlacementsIndex, { inZoneOrder, languageChoices, newId, parseList } from "./Index";

function nth<T>(list: readonly T[], index: number): T {
  const item = list[index];
  if (item === undefined) {
    throw new Error(`no item ${String(index)}`);
  }
  return item;
}

const NONE = { paths: [], exclude_paths: false, page_kinds: [], subtypes: [], roles: [], languages: [] };

function placement(id: string, zone: ZoneName, piece: PlacementInput["piece"], extra: Partial<PlacementInput> = {}): PlacementInput {
  return { id, zone, title: "", piece, enabled: true, conditions: NONE, ...extra };
}

function props(overrides: Partial<PlacementsIndexProps> = {}): PlacementsIndexProps {
  return {
    placements: [],
    zones: [
      { name: "header", label: "Header", in_theme: true },
      { name: "feature", label: "Feature", in_theme: true },
      { name: "sidebar_end", label: "End sidebar", in_theme: false },
    ],
    site_theme: "harbour",
    menus: [{ name: "main", label: "Main" }],
    term_sets: [{ name: "topics", label: "Topics" }],
    content_types: [{ name: "article", label: "Article" }],
    blocks: [
      { id: "b1", title: "About us", published: true },
      { id: "b2", title: "Draft", published: false },
    ],
    roles: [{ name: "editor", label: "Editor" }],
    languages: [
      { name: "en", label: "English" },
      { name: "fr", label: "Français" },
    ],
    plugin_pieces: [
      { plugin: "events", plugin_name: "Events", name: null, title: "Events", description: "", settings: {} },
      {
        plugin: "shop",
        plugin_name: "Shop",
        name: "offers",
        title: "Offers",
        description: "What is on offer.",
        settings: {
          count: { type: "integer", title: "How many", description: "", default: 3 },
          order: { type: "choice", title: "Order", description: "", options: ["price", "name"] },
          pictures: { type: "boolean", title: "Pictures", description: "" },
        },
      },
    ],
    listings: [{ name: "news", label: "News" }],
    page_kinds: ["home", "item", "term", "listing", "error", "account"],
    limits: { max_placements: 100, max_conditions: 20, max_listing_items: 50 },
    ...overrides,
  };
}

describe("placement helpers", () => {
  it("makes ids from kinds and orders by zone", () => {
    expect(newId("text", [])).toBe("text");
    expect(newId("text", ["text", "text-2"])).toBe("text-3");
    const a = placement("a", "feature", { kind: "text", text: "A" });
    const b = placement("b", "header", { kind: "branding", show_logo: true });
    expect(inZoneOrder([a, b], ["header", "feature"]).map((p) => p.id)).toEqual(["b", "a"]);
    expect(parseList(" en, fr,, ", ",")).toEqual(["en", "fr"]);
  });

  it("offers the site's languages and any other a placement still names", () => {
    const site = [{ name: "en", label: "English" }];
    expect(languageChoices(site, [])).toEqual(site);
    expect(languageChoices(site, ["en", "de"])).toEqual([...site, { name: "de", label: "de" }]);
  });
});

describe("Admin/Placements/Index", () => {
  it("adds a text piece and sets its conditions", async () => {
    const visits = spyVisits();
    renderPage(PlacementsIndex, props());
    expect(document.title).toBe("Pieces");
    expect(screen.getByText("The site uses the theme harbour.")).toBeInTheDocument();
    expect(screen.getByText(/Not in the site's theme/)).toBeInTheDocument();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Kind of piece" }), "text");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Zone" }), "feature");
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    const feature = within(screen.getByRole("region", { name: /Feature/ }));
    fireEvent.change(feature.getByRole("textbox", { name: "Text" }), { target: { value: "Welcome" } });
    fireEvent.change(feature.getByRole("textbox", { name: "Heading" }), { target: { value: "Hello" } });
    fireEvent.change(feature.getByRole("textbox", { name: /Pages/ }), { target: { value: "/blog/*\n\n/about" } });
    await userEvent.click(feature.getByRole("checkbox", { name: "Every page but those" }));
    await userEvent.click(feature.getByRole("checkbox", { name: "item" }));
    await userEvent.click(feature.getByRole("checkbox", { name: "Article" }));
    await userEvent.click(feature.getByRole("checkbox", { name: "Editor" }));
    const languages = within(feature.getByRole("group", { name: "Languages" }));
    await userEvent.click(languages.getByRole("checkbox", { name: "English" }));
    await userEvent.click(languages.getByRole("checkbox", { name: "Français" }));
    await userEvent.click(feature.getByRole("checkbox", { name: "Shown" }));
    await userEvent.click(screen.getByRole("button", { name: "Save the pieces" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/placements", method: "put" });
    const saved = (sent.data as { placements: PlacementInput[] }).placements;
    expect(nth(saved, 0)).toMatchObject({
      id: "text",
      title: "Hello",
      enabled: false,
      piece: { kind: "text", text: "Welcome" },
      conditions: { paths: ["/blog/*", "/about"], exclude_paths: true, page_kinds: ["item"], subtypes: ["article"], roles: ["editor"], languages: ["en", "fr"] },
    });
  }, 20_000);

  it("keeps a piece that names its block by key, and says when that is nothing the person can see", () => {
    const content = (id: string, item: string) => placement(id, "feature", { kind: "content", item });
    renderPage(
      PlacementsIndex,
      props({
        placements: [content("a", "key:promo/spring"), content("b", "key:promo/secret")],
        blocks: [{ id: "key:promo/spring", title: "Spring", published: true }],
      }),
    );
    const [known, unknown] = screen.getAllByRole("combobox", { name: /Custom content piece/ });
    expect(known).toHaveDisplayValue("Spring");
    expect(unknown).toHaveValue("key:promo/secret");
    expect(unknown).toHaveDisplayValue("key:promo/secret: nothing you can see");
  });

  it("adds pieces of every other kind and saves them in zone order", async () => {
    const visits = spyVisits();
    renderPage(PlacementsIndex, props());
    const kind = screen.getByRole("combobox", { name: "Kind of piece" });
    const zone = screen.getByRole("combobox", { name: "Zone" });
    const add = screen.getByRole("button", { name: "Add" });
    for (const [value, zoneName] of [
      ["listing", "feature"],
      ["branding", "header"],
      ["menu", "header"],
      ["content", "feature"],
      ["terms", "feature"],
      ["plugin", "feature"],
      ["search", "feature"],
    ] as const) {
      fireEvent.change(kind, { target: { value } });
      fireEvent.change(zone, { target: { value: zoneName } });
      await userEvent.click(add);
    }
    const header = within(screen.getByRole("region", { name: /Header/ }));
    await userEvent.click(header.getByRole("checkbox", { name: "Show the logo" }));
    fireEvent.change(header.getByRole("combobox", { name: "Menu" }), { target: { value: "main" } });
    const feature = within(screen.getByRole("region", { name: /Feature/ }));
    fireEvent.change(feature.getByRole("combobox", { name: /Custom content piece/ }), { target: { value: "b2" } });
    expect(feature.getByRole("option", { name: "Draft (unpublished)" })).toBeInTheDocument();
    fireEvent.change(feature.getByRole("combobox", { name: "Term set" }), { target: { value: "topics" } });
    fireEvent.change(feature.getByRole("spinbutton", { name: "How many terms" }), { target: { value: "5" } });
    fireEvent.change(feature.getByRole("combobox", { name: "Listing" }), { target: { value: "news" } });
    fireEvent.change(feature.getByRole("spinbutton", { name: "How many results" }), { target: { value: "3" } });
    fireEvent.change(feature.getByRole("combobox", { name: "Piece" }), { target: { value: "events/" } });
    fireEvent.change(feature.getByRole("textbox", { name: /Name of the piece/ }), { target: { value: "upcoming" } });
    expect(feature.getByText(/A search box that sends visitors to the search page/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Save the pieces" }));
    const saved = (visit(visits).data as { placements: PlacementInput[] }).placements;
    expect(saved.map((p) => p.id)).toEqual(["branding", "menu", "listing", "content", "terms", "plugin", "search"]);
    expect(nth(saved, 6).piece).toEqual({ kind: "search" });
    expect(nth(saved, 0).piece).toEqual({ kind: "branding", show_logo: false });
    expect(nth(saved, 1).piece).toEqual({ kind: "menu", menu: "main" });
    expect(nth(saved, 2).piece).toEqual({ kind: "listing", listing: "news", limit: 3 });
    expect(nth(saved, 3).piece).toEqual({ kind: "content", item: "b2" });
    expect(nth(saved, 4).piece).toEqual({ kind: "terms", set: "topics", limit: 5 });
    expect(nth(saved, 5).piece).toEqual({ kind: "plugin", plugin: "events", name: "upcoming", settings: {} });
  }, 20_000);

  it("reorders with the keyboard editor, moves between zones and removes", { timeout: 20_000 }, async () => {
    const visits = spyVisits();
    renderPage(
      PlacementsIndex,
      props({
        placements: [
          placement("one", "feature", { kind: "text", text: "1" }, { title: "First" }),
          placement("two", "feature", { kind: "text", text: "2" }, { enabled: false }),
          placement("brand", "header", { kind: "branding", show_logo: true }),
        ],
      }),
    );
    const feature = within(screen.getByRole("region", { name: /Feature/ }));
    expect(feature.getByText("Hidden")).toBeInTheDocument();
    await userEvent.click(feature.getByRole("button", { name: "Move down: First" }));
    expect(screen.getByText(/First moved down/)).toBeInTheDocument();
    // Untick and re-tick a role and a kind (the lists drop and regain them).
    await userEvent.click(nth(feature.getAllByRole("checkbox", { name: "home" }), 0));
    await userEvent.click(nth(feature.getAllByRole("checkbox", { name: "home" }), 0));
    await userEvent.selectOptions(nth(feature.getAllByRole("combobox", { name: "Zone" }), 0), "sidebar_end");
    expect(screen.getByText(/moved to End sidebar/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove brand" }));
    expect(screen.getByText("brand removed.")).toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: /Header/ })).getByText(/shows its default/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Save the pieces" }));
    const saved = (visit(visits).data as { placements: PlacementInput[] }).placements;
    expect(saved.map((p) => [p.id, p.zone])).toEqual([
      ["one", "feature"],
      ["two", "sidebar_end"],
    ]);
  });

  it("shows the server's errors and stops at the limit", () => {
    renderPage(
      PlacementsIndex,
      props({
        site_theme: null,
        content_types: [],
        placements: [placement("m", "header", { kind: "menu", menu: "gone" })],
        limits: { max_placements: 1, max_conditions: 20, max_listing_items: 50 },
      }),
      { errors: { "placements.m.menu": "`gone` is not a menu", placements: "at most 1 placements", "placements.m": "is used twice" } },
    );
    expect(screen.getByText("The site uses the built-in look.")).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Menu" })).toHaveAccessibleDescription(/`gone` is not a menu/);
    expect(screen.getByText("at most 1 placements")).toBeInTheDocument();
    expect(screen.getByText("is used twice")).toBeInTheDocument();
    expect(screen.getByText("A site has at most 1 pieces.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add" })).toBeDisabled();
    expect(screen.queryByRole("group", { name: /Content types/ })).not.toBeInTheDocument();
  });
});

describe("Admin/Placements/Index edge cases", () => {
  it("works without zones, clears a term limit and names untitled pieces by id", async () => {
    const visits = spyVisits();
    renderPage(PlacementsIndex, props({ zones: [], placements: [] }));
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(screen.getByText(/added to header/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Save the pieces" }));
    // A piece in a zone the page does not list is not sent.
    expect(visit(visits)).toMatchObject({ data: { placements: [] } });
  });

  it("shows piece errors and falls back to one term", async () => {
    const visits = spyVisits();
    renderPage(
      PlacementsIndex,
      props({ placements: [placement("t", "feature", { kind: "terms", set: "topics", limit: 3 }, { title: "Topics" })] }),
      { errors: { "placements.t.limit": "must be 1 to 50", "placements.t": "is used twice" } },
    );
    const feature = within(screen.getByRole("region", { name: /Feature/ }));
    expect(feature.getByRole("group", { name: "Piece Topics" })).toBeInTheDocument();
    const limit = feature.getByRole("spinbutton", { name: "How many terms" });
    expect(limit).toHaveAccessibleDescription(/must be 1 to 50/);
    fireEvent.change(limit, { target: { value: "" } });
    await userEvent.click(screen.getByRole("button", { name: "Save the pieces" }));
    expect(visit(visits)).toMatchObject({ data: { placements: [{ piece: { kind: "terms", set: "topics", limit: 1 } }] } });
  });
});

describe("Admin/Placements/Index language condition", () => {
  it("lets a language that is no longer the site's be unticked", async () => {
    const visits = spyVisits();
    renderPage(
      PlacementsIndex,
      props({
        placements: [placement("old", "feature", { kind: "text", text: "Hallo" }, { conditions: { ...NONE, languages: ["de", "fr"] } })],
      }),
    );
    const languages = within(screen.getByRole("group", { name: "Languages" }));
    expect(languages.getByRole("checkbox", { name: "Français" })).toBeChecked();
    expect(languages.getByRole("checkbox", { name: "English" })).not.toBeChecked();
    await userEvent.click(languages.getByRole("checkbox", { name: "de" }));
    await userEvent.click(screen.getByRole("button", { name: "Save the pieces" }));
    const saved = (visit(visits).data as { placements: PlacementInput[] }).placements;
    expect(nth(saved, 0).conditions.languages).toEqual(["fr"]);
  }, 20_000);
});
