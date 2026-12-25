import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TABLE } from "../../../design/compile/compile";
import { setPage } from "../../../test/harness";
import { EVERY_KIND, found, PARTS_CONTEXT, PICTURE, ROUND } from "../../../test/parts";
import type { RenderTree } from "../../../types/contract";
import type { ShownDesignedPart } from "../../../types/design";
import { countsPieces } from "../../PluginDocument";
import { RenderTreeView } from "../../RenderTree";
import { DRAWN } from "../drawn";
import "../basic/atHand";

function draw(...parts: ShownDesignedPart[]) {
  const tree = { entity_type: "content", subtype: "article", id: "x", presentation: "full", items: [{ kind: "field", key: "body", field: "body", label: "Body", label_position: "none", multiple: false, values: [{ kind: "composition", parts }] }] };
  return render(<RenderTreeView tree={tree as unknown as RenderTree} context={PARTS_CONTEXT} />);
}

beforeEach(() => {
  setPage({ layout: ROUND });
});

describe("what the designer offers and what a visitor is shown", () => {
  /** Kinds every page has had; a file and a picture are both sent as `media`. */
  const PLAIN = ["paragraph", "heading", "list", "quote", "code", "separator", "image", "file", "embed", "columns", "group", "table"];
  const example = (kind: string) => [...Object.values(EVERY_KIND).flat(), { part: "spacer" } as const].find(({ part }) => part === kind);
  /** Whether `part` is drawn as itself, not as the words and parts in it that any unknown kind is shown by. */
  const itself = (part: ShownDesignedPart) => {
    const html = (shown: ShownDesignedPart) => {
      const { container, unmount } = draw(shown);
      const out = container.innerHTML.replaceAll(`part-${shown.part}`, "");
      unmount();
      return out;
    };
    const known = html(part);
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    try {
      return known !== html({ ...part, part: "of_a_later_version" } as unknown as ShownDesignedPart);
    } catch {
      // Not even its words are found without knowing the kind.
      return true;
    }
  };

  it.each(Object.keys(TABLE.kinds).filter((kind) => ![...PLAIN, "page"].includes(kind)))("%s is on the list exactly when it is drawn", (kind) => {
    if (kind === "piece") {
      // The server offers the pieces it can ask for, by name.
      expect(DRAWN).not.toContain(kind);
      return;
    }
    const part = example(kind);
    expect(part, "an example in test/parts.ts").toBeDefined();
    expect(DRAWN.includes(kind as (typeof DRAWN)[number])).toBe(itself(part!));
  });

  it("has every plain kind", () => {
    expect(PLAIN.filter((kind) => !DRAWN.includes(kind as (typeof DRAWN)[number]))).toEqual([]);
  });
});

describe("a listing", () => {
  it("shows the first words of an entry's page where its summary has no text", () => {
    const one = found(1);
    const items = one.items.map((entry) => ({ ...entry, words: "Rye rises slowly…" }));
    draw({ part: "listing", layout: "list", shows: ["title", "text"], found: { ...one, items, displays: {} } });
    expect(screen.getAllByText("Rye rises slowly…")).toHaveLength(items.length);
  });

  it("shows of each entry what was chosen, in that order", () => {
    draw({ part: "listing", layout: "cards", across: 2, shows: ["title", "picture", "date", "author", "text", "more"], found: found(1), look: { areas: { title: "ti", about: "ab" } } });
    const list = screen.getByRole("group", { name: "News" });
    expect(list.querySelector("ul.part-listing__entries--cards.part-across-2")).not.toBeNull();
    const entry = within(within(list).getByRole("article", { name: "A new slipway" }));
    expect(entry.getByRole("heading", { level: 2 })).toHaveClass("ti");
    expect(entry.getAllByRole("link").map((link) => link.textContent)).toEqual(["A new slipway", "Ada", "Read more: A new slipway"]);
    expect(entry.getByText("Longer than the old one.")).toBeInTheDocument();
    // The picture leads there too, without another stop for the keyboard.
    expect(list.querySelector(".part-listing__picture > a")).toHaveAttribute("tabindex", "-1");
    expect(list.querySelector("article")!.firstElementChild).toHaveClass("part-listing__title");
    expect(within(list).getByRole("article", { name: "Closed on Sunday" }).querySelector(".part-listing__picture")).toBeNull();
  });

  it("without titles names the entry and its picture's link", () => {
    draw({ part: "listing", layout: "list", shows: ["picture"], found: found(1) });
    expect(within(screen.getByRole("article", { name: "A new slipway" })).getByRole("link", { name: "A new slipway" })).toHaveAttribute("href", "/news/slipway");
  });

  it("leads to its other pages with plain links, and says when there is nothing", () => {
    const { unmount } = draw(...EVERY_KIND.listing!);
    const pages = within(screen.getByRole("navigation", { name: "Pagination: From the yard" }));
    expect(pages.getByRole("link", { name: "Previous" })).toHaveAttribute("href", expect.stringContaining("list=2.1#corlith-list-2"));
    expect(pages.getByRole("link", { name: "Next" })).toHaveAttribute("rel", "next");
    expect(document.querySelector('a[href*="list=3.2"]')).not.toBeNull();
    expect(document.querySelector('a[href="/news"]')).not.toBeNull();
    expect(screen.getByText("Nothing yet")).toBeInTheDocument();
    const ids = [...document.querySelectorAll("[id]")].map(({ id }) => id);
    expect(new Set(ids).size).toBe(ids.length);
    unmount();
    draw({ part: "listing", found: found(1, { items: [], displays: {}, listing: { ...found(1).listing, empty_text: "No news" } }) });
    expect(screen.getByText("No news")).toBeInTheDocument();
  });
});

describe("a listing nothing is left for", () => {
  it("leads to its own page where this one shows no more entries", () => {
    draw({ part: "listing", found: found(1, { items: [], displays: {}, rest: "/news", listing: { ...found(1).listing, title: "News", empty_text: "No news" } }) });
    expect(screen.getByRole("heading", { name: "News" })).toBeInTheDocument();
    expect(document.querySelector('a[href="/news"]')).not.toBeNull();
    expect(screen.queryByText("No news")).toBeNull();
  });
});

describe("entries that move past", () => {
  const media = (less: boolean) => { vi.stubGlobal("matchMedia", () => ({ matches: less, addEventListener: () => undefined, removeEventListener: () => undefined })); };
  const line = () => document.querySelector(".part-listing__line")!;
  afterEach(() => { vi.unstubAllGlobals(); });

  it("are there once for the ear and the keyboard, and stop when asked", () => {
    media(false);
    draw({ part: "listing", layout: "ticker", found: found(1, { rest: "/news" }) });
    expect(line()).toHaveClass("part-listing__line--moves");
    expect(screen.getAllByRole("article")).toHaveLength(2);
    const [first, copy] = [...document.querySelectorAll(".part-listing__row")];
    expect(first).not.toHaveAttribute("inert");
    expect(copy).toHaveAttribute("inert");
    expect(copy).toHaveAttribute("aria-hidden", "true");
    const ids = [...document.querySelectorAll("[id]")].map(({ id }) => id);
    expect(new Set(ids).size).toBe(ids.length);
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    expect(line()).toHaveClass("part-listing__line--stopped");
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(line()).not.toHaveClass("part-listing__line--stopped");
    expect(document.querySelector('a[href="/news"]')).not.toBeNull();
  });

  it("go on to the entry after and before, and stop there", () => {
    media(false);
    const moving = { currentTime: 1000, effect: { getComputedTiming: () => ({ duration: 24_000 }) } };
    Object.defineProperty(Element.prototype, "getAnimations", { configurable: true, value: () => [moving] });
    draw({ part: "listing", layout: "ticker", found: found(1) });
    const row = document.querySelector<HTMLElement>(".part-listing__row")!;
    row.getBoundingClientRect = () => new DOMRect(0, 0, 400, 20);
    [...row.children].forEach((entry, at) => { entry.getBoundingClientRect = () => new DOMRect(at * 100, 0, 100, 20); });
    const next = screen.getByRole("button", { name: "Next entry" });
    fireEvent.click(next);
    // The second begins at a quarter of the row.
    expect(moving.currentTime).toBe(6000);
    expect(line()).toHaveClass("part-listing__line--stopped");
    fireEvent.click(next);
    expect(moving.currentTime).toBe(0);
    fireEvent.click(screen.getByRole("button", { name: "Previous entry" }));
    expect(moving.currentTime).toBe(6000);
    row.style.direction = "rtl";
    [...row.children].forEach((entry, at) => { entry.getBoundingClientRect = () => new DOMRect(300 - at * 100, 0, 100, 20); });
    fireEvent.click(screen.getByRole("button", { name: "Previous entry" }));
    expect(moving.currentTime).toBe(0);
    Reflect.deleteProperty(Element.prototype, "getAnimations");
  });

  it("are one row to be scrolled where less motion is asked for, and nothing without entries", () => {
    media(true);
    const { unmount } = draw({ part: "listing", layout: "ticker", found: found(1) });
    expect(line()).not.toHaveClass("part-listing__line--moves");
    expect(document.querySelectorAll(".part-listing__row")).toHaveLength(1);
    unmount();
    draw({ part: "listing", layout: "ticker", empty: "No news", found: found(1, { items: [], displays: {} }) });
    expect(screen.getByText("No news")).toBeInTheDocument();
  });
});

describe("a menu", () => {
  const menu = EVERY_KIND.menu![0]!;

  it("has its links twice where a button takes their place, each complete without a script", () => {
    draw(menu);
    const nav = screen.getByRole("navigation", { name: "Main menu" });
    expect(nav).toHaveClass("part-menu--across", "part-menu--line", "part-menu--on-phone");
    const fold = nav.querySelector<HTMLDetailsElement>("details.part-menu__fold")!;
    expect(fold.querySelector("summary")).toHaveTextContent("Menu");
    expect([...fold.querySelectorAll("a")].map((link) => link.textContent)).toEqual(["Boats", "Skiff", "Visit", "Shop"]);
    expect(nav.querySelector('.part-menu__links a[aria-current="page"]')).toHaveTextContent("Skiff");
    expect(nav.querySelector('a[href="https://example.org/"]')).toHaveAttribute("rel", "noopener noreferrer");
  });

  it("closes what is open with Escape, giving the focus back, and when the keyboard leaves it", () => {
    draw(menu);
    const below = document.querySelector<HTMLDetailsElement>("details.part-menu__below")!;
    const button = below.querySelector("summary")!;
    expect(button).toHaveAttribute("aria-label", "More under “Boats”");
    const link = below.querySelector("a")!;
    act(() => { below.open = true; link.focus(); });
    fireEvent.keyDown(link, { key: "Escape" });
    expect(below.open).toBe(false);
    expect(button).toHaveFocus();
    act(() => { below.open = true; link.focus(); });
    fireEvent.blur(link, { relatedTarget: button });
    expect(below.open).toBe(true);
    fireEvent.blur(link, { relatedTarget: document.querySelector('a[href="/visit"]') });
    expect(below.open).toBe(false);
  });

  it("is nothing without links, as the way to a page at the top is", () => {
    const { container } = draw({ part: "menu", menu: "empty", label: "Empty" });
    expect(container.querySelector("nav")).toBeNull();
    setPage({ layout: { ...ROUND, breadcrumbs: [{ title: "Home", href: "/" }] } });
    expect(draw({ part: "trail" }).container.querySelector("nav")).toBeNull();
  });
});

describe("the others", () => {
  it("terms say how many items they have, in words too", () => {
    draw(...EVERY_KIND.terms!);
    expect(screen.getByRole("link", { name: "Wood , 3 items" })).toHaveAttribute("href", "/term/1");
    expect(screen.getByRole("link", { name: "Oak , 1 item" }).closest("ul ul")).not.toBeNull();
    expect(screen.getByRole("link", { name: "Sails" })).toBeInTheDocument();
  });

  it("search asks the search page with a plain form", () => {
    const { container } = draw(...EVERY_KIND.search!);
    const forms = [...container.querySelectorAll("form")];
    expect(forms.map((form) => [form.getAttribute("action"), form.getAttribute("method") ?? "get"])).toEqual([["/search", "get"], ["/search", "get"]]);
    expect(screen.getByRole("search", { name: "Find a boat" })).toBeInTheDocument();
    expect(container.querySelector("details.part-search__fold > summary")).toHaveAttribute("aria-label");
  });

  it("the logo is the theme's, called by the site's name, which stands there without one", () => {
    const logo = EVERY_KIND.site![1]!;
    const { unmount } = draw(logo);
    expect(screen.getByRole("link", { name: "Harbour yard" }).querySelector("img")).toBeNull();
    unmount();
    setPage({ layout: ROUND, theme: { logo: { url: "/files/logo", width: 120, height: 40 } } });
    draw(logo);
    expect(within(screen.getByRole("link", { name: "Harbour yard" })).getByRole("img")).toHaveClass("a");
  });

  it("a field of the item is drawn as its type is, with the picture's look on its picture", () => {
    const { container } = draw({ part: "item", found: { ...PARTS_CONTEXT, display: found(1).displays.n1! }, look: { areas: { picture: "p" } } });
    expect(container.querySelector("img.p")).toHaveAttribute("src", expect.stringContaining(PICTURE));
    expect(container).toHaveTextContent("Longer than the old one.");
  });

  it("a package of an older interface shows links", () => {
    draw({ part: "piece", plugin: "old", items: [{ text: "News", href: "/news" }, { text: "Closed", href: null }] });
    expect(screen.getByRole("link", { name: "News" })).toHaveAttribute("href", "/news");
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
  });

  it("a package that asks is told what is done with its piece, and which", () => {
    const { container } = draw({ part: "piece", plugin: "old", items: [], counted: { piece: "desk", placement: "mine" } }, { part: "piece", plugin: "other", items: [] });
    expect([...container.querySelectorAll<HTMLElement>("[data-counted]")].map((piece) => piece.dataset.counted)).toEqual(["old desk mine"]);
    const page = (parts: unknown) => ({ props: { display: { items: [{ values: [{ kind: "composition", parts }] }] } } }) as unknown as Parameters<typeof countsPieces>[0];
    expect(countsPieces(page([{ part: "piece", plugin: "old", counted: { piece: "desk", placement: "mine" } }]))).toBe(true);
    expect(countsPieces(page([{ part: "paragraph", runs: [{ text: '"counted":{' }] }]))).toBe(false);
  });

  it("a heading without a look has the anchor it was given", () => {
    const { container } = draw({ part: "heading", level: 2, runs: [{ text: "Notes" }], anchor: "text-notes" }, { part: "spacer" });
    expect(container.querySelector("h2")).toHaveAttribute("id", "text-notes");
  });

  it("a package's document is drawn by what draws all of them", async () => {
    draw(...EVERY_KIND.piece!);
    expect(await screen.findByText("Two events this week")).toBeInTheDocument();
  });
});
