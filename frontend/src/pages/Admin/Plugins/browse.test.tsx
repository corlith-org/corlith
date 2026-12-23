import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { PluginNews } from "../../../components/PluginNews";
import { goOn } from "../../../lib/stepUp";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { BrowseCard, BrowsePluginProps, BrowseProps, BrowseShelf, BrowseState, PluginNews as News } from "../../../types/browse";
import Browse from "./Browse";
import BrowsePlugin from "./BrowsePlugin";
import PluginsIndex from "./Index";

const shelf = (overrides: Partial<BrowseShelf> = {}): BrowseShelf => ({
  enabled: true,
  from: "corlith.org",
  remote: true,
  opened: true,
  daily: true,
  may_look_daily: true,
  looked_at: "2026-12-22T10:00:00Z",
  issued_at: "2026-12-20T10:00:00Z",
  problem: null,
  old: false,
  no_keys: false,
  has_list: true,
  ...overrides,
});

const card = (overrides: Partial<BrowseCard> = {}): BrowseCard => ({
  id: "forms",
  name: "Forms",
  summary: "Make a form.",
  categories: ["Forms"],
  emblem: null,
  state: { kind: "available", version: "1.0.0", before: false },
  withdrawn: null,
  ...overrides,
});

const list = (overrides: Partial<BrowseProps> = {}): BrowseProps => ({
  shelf: shelf(),
  query: { q: "", category: "", sort: "best", show: "" },
  categories: [{ name: "Forms", count: 2 }],
  plugins: [card()],
  unlisted: [],
  total: 1,
  limit: 24,
  offset: 0,
  ...overrides,
});

const page = (state: BrowseState, overrides: Partial<BrowsePluginProps["plugin"]> = {}): BrowsePluginProps => ({
  shelf: shelf(),
  plugin: {
    card: card({ state }),
    author: "Corlith",
    license: "Apache-2.0",
    page: "https://corlith.org/extend/plugins/forms",
    pictures: [{ src: "/admin/browse-plugins/listed-pictures/ab", alt: "A form" }],
    texts: { about: ["Start here."], does: [{ title: "Build", points: ["Several steps"] }], can: ["Keep forms"], cannot: ["Take payments"], not_yet: [], then: [] },
    shown: {
      version: "1.0.0",
      size: 2048,
      released_at: "2026-12-20T10:00:00Z",
      publisher: "ab12",
      asks: [{ id: "mail:send", description: "Send mail", weight: "reach" }],
    },
    others: [],
    versions: [
      { version: "1.0.0", released_at: "2026-12-20T10:00:00Z", news: ["First"], security: false, withdrawn: null, misfit: null },
    ],
    more_versions: 0,
    ...overrides,
  },
});

describe("Admin/Plugins/Browse", () => {
  it("says whom the site asks before anything is fetched, and fetches on a press", async () => {
    const visits = spyVisits();
    renderPage(Browse, list({ shelf: shelf({ opened: false, has_list: false }), plugins: [], total: 0 }));
    expect(screen.getByText(/nothing about your site is sent, but corlith\.org sees your server’s address/)).toBeInTheDocument();
    expect(screen.queryByRole("search")).not.toBeInTheDocument();
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Show the plugins" }));
    expect(visits).toHaveBeenCalledWith(
      expect.stringMatching(/\/admin\/browse-plugins\/look-again$/),
      expect.objectContaining({ method: "post", data: { open: true } }),
    );
  });

  it("names no other server when the list is in a folder", () => {
    renderPage(Browse, list({ shelf: shelf({ opened: false, has_list: false, remote: false, from: "/srv/list" }) }));
    expect(screen.getByText(/No other server is asked/)).toBeInTheDocument();
  });

  it("lists plugins with where each stands, as plain text", () => {
    const plugins = [
      card({ summary: "<b>Bold</b>" }),
      card({ id: "a", name: "Alpha", state: { kind: "update", installed: "1.0.0", version: "1.1.0", security: true, other_publisher: false } }),
      card({ id: "b", name: "Beta", state: { kind: "misfit", misfit: { kind: "corlith", needs: ">=2" } }, withdrawn: { reason: "Broken", by_key: false } }),
    ];
    renderPage(Browse, list({ plugins, total: 3 }));
    expect(screen.getByRole("status")).toHaveTextContent("3 plugins");
    expect(screen.getByText("<b>Bold</b>")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Forms" })).toHaveAttribute("href", "/admin/browse-plugins/forms");
    expect(screen.getByText("Security update to 1.1.0")).toBeInTheDocument();
    expect(screen.getByText("Needs Corlith >=2")).toBeInTheDocument();
    expect(screen.getByText("Your version was withdrawn")).toBeInTheDocument();
  });

  it("searches on this server and leaves out what is not asked", async () => {
    const visits = spyVisits();
    renderPage(Browse, list());
    await userEvent.type(screen.getByRole("searchbox", { name: "Search" }), " mail ");
    await userEvent.selectOptions(screen.getByLabelText("Category"), "Forms");
    await userEvent.click(screen.getByRole("checkbox", { name: "Only installed plugins" }));
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(visits).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({ method: "get", data: { q: "mail", category: "Forms", show: "installed" } }),
    );
  });

  it("keeps the last good list in sight when no new one came", () => {
    renderPage(Browse, list({ shelf: shelf({ problem: { kind: "refused", why: "older" }, old: true }) }));
    expect(screen.getByText(/sent an older list than the one you have/)).toBeInTheDocument();
    expect(screen.getByText("You see the last good list.")).toBeInTheDocument();
    expect(screen.getByText(/Nobody has renewed it since/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Forms" })).toBeInTheDocument();
  });

  it("says that this build has no keys, and offers nothing to press", () => {
    renderPage(Browse, list({ shelf: shelf({ no_keys: true, opened: false, has_list: false }) }));
    expect(screen.getByRole("alert")).toHaveTextContent(/This build of Corlith has no keys for the official plugins/);
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("asks once about looking every day", async () => {
    const visits = spyVisits();
    renderPage(Browse, list({ shelf: shelf({ daily: null }) }));
    await userEvent.click(screen.getByRole("button", { name: "No" }));
    expect(visits).toHaveBeenCalledWith(
      expect.stringMatching(/\/once-a-day$/),
      expect.objectContaining({ method: "post", data: { daily: false } }),
    );
  });

  it("does not ask when the settings rule it out, or everything is off", () => {
    const { unmount } = renderPage(Browse, list({ shelf: shelf({ daily: null, may_look_daily: false }) }));
    expect(screen.queryByText("Look for updates once a day?")).not.toBeInTheDocument();
    unmount();
    renderPage(Browse, list({ shelf: shelf({ enabled: false, opened: false, has_list: false }) }));
    expect(screen.getByText(/plugins\.catalogue\.enabled/)).toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("shows installed plugins the list does not have, and pages after 24", () => {
    const unlisted = [{ id: "own", name: "Our own", version: "2.0.0" }];
    renderPage(Browse, list({ query: { q: "", category: "", sort: "name", show: "installed" }, unlisted, total: 30 }));
    const section = screen.getByRole("region", { name: "Installed, but not in this list" });
    expect(within(section).getByText(/Our own/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /Next/ })).toHaveAttribute("href", expect.stringMatching(/sort=name.*show=installed.*offset=24/));
  });
});

describe("Admin/Plugins/BrowsePlugin", () => {
  it("says what it asks for and what the other server sees, then fetches exactly that version", async () => {
    const visits = spyVisits();
    renderPage(BrowsePlugin, page({ kind: "available", version: "1.0.0", before: false }));
    expect(screen.getByText("Send mail")).toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "What it does" })).getByRole("heading", { name: "Build" })).toBeInTheDocument();
    expect(screen.getByText(/2 KB to fetch\. corlith\.org sees that your server’s address fetches this plugin/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Its page on corlith.org" })).toHaveAttribute("rel", "noopener noreferrer");
    await userEvent.click(screen.getByRole("button", { name: "Install" }));
    expect(visits).toHaveBeenCalledWith(
      expect.stringMatching(/\/admin\/browse-plugins\/forms\/install$/),
      expect.objectContaining({ method: "post", data: { version: "1.0.0" } }),
    );
  });

  it.each<[BrowseState, RegExp, string | null]>([
    [{ kind: "installed", installed: "1.0.0", enabled: true }, /installed and enabled/, "/admin/plugins/forms"],
    [{ kind: "installed", installed: "1.0.0", enabled: false }, /not enabled/, "/admin/plugins/forms?review"],
    [{ kind: "waiting", installed: "1.0.0", version: "1.1.0", until: 1_798_000_000, security: false }, /waits until .*, or approve it now/, "/admin/plugins/forms?review"],
    [{ kind: "waiting", installed: "1.0.0", version: "1.1.0", until: null, security: false }, /waits for your review/, "/admin/plugins/forms?review"],
    [{ kind: "misfit", misfit: { kind: "interface", needs: "0.9" } }, /plugin interface 0\.9/, null],
    [{ kind: "withdrawn", reason: "It lost entries" }, /says: “It lost entries”/, null],
    [{ kind: "untrusted", publisher: "ab12", name: "Ada" }, /by Ada, not by Corlith/, null],
    [{ kind: "untrusted", publisher: "ab12", name: null }, /does not trust who signed it/, null],
  ])("offers nothing to fetch when it is %o", (state, text, href) => {
    renderPage(BrowsePlugin, page(state));
    expect(screen.getAllByText(text).length).toBeGreaterThan(0);
    expect(screen.queryByRole("button", { name: /^(Install|Get version)/ })).not.toBeInTheDocument();
    if (href !== null) {
      const links = screen.getAllByRole("link").map((link) => link.getAttribute("href"));
      expect(links).toContain(href);
    }
  });

  it("sorts what it asks for as the consent screen does", () => {
    const asks = [
      { id: "content:visible", description: "Read published content", weight: "data" as const },
      { id: "mail:send", description: "Send mail", weight: "reach" as const },
    ];
    const props = page({ kind: "available", version: "1.0.0", before: false });
    renderPage(BrowsePlugin, { ...props, plugin: { ...props.plugin, shown: { ...props.plugin.shown, asks } } });
    const section = screen.getByRole("region", { name: "What it asks for" });
    const headings = within(section).getAllByRole("heading", { level: 3 });
    expect(headings.map((heading) => heading.textContent)).toEqual(["The site's content, and people", "Outside the site, and in its name"]);
  });

  it("opens a picture large and gives the focus back", async () => {
    renderPage(BrowsePlugin, page({ kind: "available", version: "1.0.0", before: false }));
    await userEvent.click(screen.getByRole("button", { name: "A form Open large" }));
    const dialog = screen.getByRole("dialog", { name: "Picture" });
    expect(within(dialog).getByText("A form")).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog", { name: "Picture" })).not.toBeInTheDocument();
  });

  it("fetches again by itself once the account has confirmed itself", async () => {
    const visits = spyVisits();
    renderPage(BrowsePlugin, page({ kind: "available", version: "1.0.0", before: false }));
    await userEvent.click(screen.getByRole("button", { name: "Install" }));
    visit(visits).options.onError?.({ step_up: "Confirm it is you." });
    expect(visits).toHaveBeenCalledTimes(1);
    goOn();
    expect(visits).toHaveBeenCalledTimes(2);
    expect(visit(visits).url).toBe("/admin/browse-plugins/forms/install");
    expect(visit(visits).data).toEqual({ version: "1.0.0" });
  });

  it("says that a plugin was here before", () => {
    renderPage(BrowsePlugin, page({ kind: "available", version: "1.0.0", before: true }));
    expect(screen.getByText(/You had this plugin before/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Install" })).toBeInTheDocument();
  });

  it("warns of another publisher and shows why a fetch failed", () => {
    const state: BrowseState = { kind: "update", installed: "1.0.0", version: "2.0.0", security: false, other_publisher: true };
    renderPage(BrowsePlugin, page(state), { errors: { plugin: "The file is not the one the list describes." } });
    expect(screen.getByText(/Another publisher signed this version/)).toBeInTheDocument();
    expect(screen.getByText("The file is not the one the list describes.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Get version 2.0.0" })).toBeInTheDocument();
  });

  it("names the plugins it works with before Install, each with its own page", () => {
    const others = [
      { id: "surveys", name: "Surveys", range: "^1.0", needed: true, installed: null, fits: false, listed: true },
      { id: "own", name: "own", range: "^2.0", needed: false, installed: "1.0.0", fits: false, listed: false },
    ];
    renderPage(BrowsePlugin, page({ kind: "available", version: "1.0.0", before: false }, { others }));
    const section = screen.getByRole("region", { name: "Works with other plugins" });
    expect(within(section).getByRole("link", { name: "Surveys" })).toHaveAttribute("href", "/admin/browse-plugins/surveys");
    expect(within(section).getByText(/version 1\.0\.0 is installed, \^2\.0 is needed/)).toBeInTheDocument();
  });
});

describe("PluginNews", () => {
  const one = { id: "forms", name: "Forms", installed: "1.0.0", version: "1.1.0", security: false, until: null };
  const show = (news: Omit<News, "from"> | null) => renderPage(() => <PluginNews news={news === null ? null : { ...news, from: "corlith.org" }} />, {});

  it("says nothing without news", () => {
    show(null);
    expect(screen.queryByRole("list")).not.toBeInTheDocument();
  });

  it("counts updates and those for security, and leads to each", () => {
    show({
      updates: [one, { ...one, id: "surveys", name: "Surveys", security: true }],
      waiting: [{ ...one, id: "faq", name: "FAQ", until: "2026-12-23T10:00:00Z" }],
      withdrawn: [{ id: "maps", name: "Maps", version: "1.0.0", reason: "The key was stolen", by_key: true }],
    });
    expect(screen.getByText("3 updates, 1 of them for security")).toBeInTheDocument();
    expect(screen.getByText(/ask the publisher another way/)).toBeInTheDocument();
    expect(screen.getByText("Maps 1.0.0 was withdrawn. The list of corlith.org says: “The key was stolen”")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /Forms 1\.1\.0/ })).toHaveAttribute("href", "/admin/browse-plugins/forms");
    expect(screen.getByRole("link", { name: /FAQ 1\.1\.0 waits until .*, or approve it now/ })).toHaveAttribute("href", "/admin/plugins/faq?review");
  });
});

describe("Admin/Plugins/Index", () => {
  const index = { plugins: [], allow_unsigned: false, max_upload_bytes: 1024, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false };

  it("leads to Browse where there is something to browse", () => {
    const { unmount } = renderPage(PluginsIndex, { ...index, browse: true });
    expect(screen.getByRole("link", { name: "Browse plugins" })).toHaveAttribute("href", "/admin/browse-plugins");
    unmount();
    renderPage(PluginsIndex, { ...index, browse: false });
    expect(screen.queryByRole("link", { name: "Browse plugins" })).not.toBeInTheDocument();
  });

  it("says which key came with Corlith and how to leave it out", () => {
    const key = { key: "a1".repeat(32), fingerprint: "1111:2222", scope: null, trusted: true, revoked: null };
    const own = { ...key, key: "b2".repeat(32), fingerprint: "3333:4444", official: false };
    renderPage(PluginsIndex, { ...index, publisher_keys: [{ ...key, official: true }, own] });
    expect(screen.getAllByText("plugins.trust_official_publisher = false")).toHaveLength(1);
  });

  it("tells once, and how to go on, when the ledger's key is lost or has to be set", () => {
    const { unmount } = renderPage(PluginsIndex, { ...index, ledger_authenticated: false, ledger_key: "missing" });
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(screen.getByRole("alert")).toHaveTextContent(/corlith plugin ledger-key generate --file/);
    unmount();
    renderPage(Browse, list({ ledger_key: "unset" }));
    expect(screen.getByRole("alert")).toHaveTextContent(/CORLITH_PLUGINS__LEDGER_KEY=/);
  });
});
