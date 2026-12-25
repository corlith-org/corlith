import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { router } from "@inertiajs/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import DesignEdit from "../../pages/Admin/Design/Edit";
import { loadCanvas } from "../../test/canvas";
import { BAKERY, designProps } from "../../test/design";
import { renderPage } from "../../test/harness";
import type { DesignedComposition, PartDesign, SiteStyles } from "../../types/design";
import { TABLE } from "../compile/compile";
import { NO_SITE } from "../controls/surroundings";
import { siteStylesBackend, SITE_STYLES_URL } from "./backend";
import { siteSheet } from "./sheet";
import { newName, SiteStore } from "./store";
import { usesOf } from "./usage";

const CARD: SiteStyles["shared"][number] = { name: "card", title: "Card", styles: { base: { opacity: 500 } } };
const SITE: SiteStyles = { ...NO_SITE, colours: [{ name: "moss", title: "Moss", colour: { hex: "#2f6f4f" } }], shared: [CARD, { name: "loud", title: "Loud", styles: {} }] };
const MAY = { design: true, overlay: true, site_styles: true, starters: true };

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
let sent: { url: string; body: { value: SiteStyles; before: SiteStyles } }[] = [];
let answer: () => Response = () => json({ saved_at: "2026-12-21T10:00:00Z" });
beforeEach(() => {
  sent = [];
  answer = () => json({ saved_at: "2026-12-21T10:00:00Z" });
  vi.stubGlobal("fetch", vi.fn((url: string, init: RequestInit) => {
    if (url !== SITE_STYLES_URL) {
      return Promise.resolve(json({ saved_at: "2026-12-21T10:00:00Z", conflict: false }));
    }
    sent.push({ url, body: JSON.parse(init.body as string) as (typeof sent)[number]["body"] });
    return Promise.resolve(answer());
  }));
});
afterEach(() => {
  vi.unstubAllGlobals();
});

describe("the site's document", () => {
  it("joins one drag into a step, undoes exactly, and knows when it is saved again", async () => {
    let now = 0;
    const store = new SiteStore(SITE, { save: () => Promise.resolve({ done: true }) }, () => now);
    const hex = (to: string, gesture?: string) => { store.change((value) => ({ ...value, colours: [{ name: "moss", title: "Moss", colour: { hex: to } }] }), "moss", gesture); };
    hex("#000001", "drag 1");
    now = 5000;
    hex("#000002", "drag 1");
    hex("#000003", "drag 2");
    store.undo();
    expect(store.get().value.colours[0]?.colour.hex).toBe("#000002");
    store.undo();
    expect(store.get().value).toBe(SITE);
    expect(store.unsaved).toBe(false);
    store.redo();
    expect(store.unsaved).toBe(true);
    expect(await store.save()).toBe(true);
    expect(store.unsaved).toBe(false);
  });

  it("names are made of titles, and are the server's kind of name", () => {
    expect(newName("Crème brûlée!", [])).toBe("creme_brulee");
    expect(newName("Card", ["card", "card_2"])).toBe("card_3");
    expect(newName("9 lives", [])).toBe("lives");
    expect(newName("日本", [])).toBe("own");
  });

  it("is a sheet with every name a design may use", () => {
    const css = siteSheet({ ...SITE, sizes: [{ name: "l", title: "Large", scale: "size", length: { length: 3000, unit: "rem" } }], type_styles: [{ name: "title", title: "Title", font: { token: "body" }, look: { font_size: { length: 40_000, unit: "px" } } }], fonts: [{ name: "bad", title: "Bad", family: 'x";}' }] }, TABLE.devices);
    for (const [scale, steps] of Object.entries(TABLE.scales)) {
      for (const name of Object.keys(steps)) {
        expect(css).toContain(`--corlith-${scale}-${name.replaceAll("_", "-")}:`);
      }
    }
    expect(css).toContain("--corlith-size-l:3rem;");
    expect(css).toContain("--corlith-colour-moss:#2f6f4f}");
    expect(css).toContain("--corlith-type-title:700 40px/1.2 var(--corlith-font-body,var(--font-sans))");
    expect(css).toContain(".s-card{opacity:0.5}");
    expect(css).not.toContain("family-bad");
  });

  it("leaves out what the table refuses, and keeps the rest", () => {
    const css = siteSheet({
      ...SITE,
      colours: [{ name: "bad", title: "Bad", colour: { hex: "red;}" } }, ...SITE.colours],
      fonts: [{ name: "good", title: "Good", family: "Open Sans" }],
      shared: [{ name: "x", title: "X", styles: { base: { opacity: 9_999_999 } } }],
      type_styles: [{ name: "big", title: "Big", font: { site: "good" }, look: { font_size: { length: -1, unit: "px" } } }],
    }, TABLE.devices);
    expect(css).not.toContain("red;}");
    expect(css).not.toContain(".s-x");
    expect(css).not.toContain("--corlith-type-big");
    expect(css).toContain("--corlith-colour-moss:#2f6f4f");
    expect(css).toContain('--corlith-family-good:"Open Sans"');
  });

  it("counts the parts of a page that use a name", () => {
    const page = { styles: { base: { background: [{ colour: { site: "moss" } }] } } };
    const entries = new Map<string, PartDesign>([
      ["a", { shared: ["moss"], styles: { self: { base: { padding: [{ size: "l" }], type: "title" } } } }],
      ["b", { styles: { self: { base: { text_colour: { site: "moss" } }, at: { phone: { opacity: 1 } } } } }],
    ]);
    const uses = (what: Parameters<typeof usesOf>[1], name: string) => usesOf({ entries, page }, what, name);
    expect([uses("colour", "moss"), uses("shared", "moss"), uses("size", "l"), uses("type", "title"), uses("device", "phone"), uses("device", "tablet")]).toEqual([2, 1, 1, 1, 1, 0]);
  });

  it("a save under way is not started twice, and what is not saved can be given up", async () => {
    let finish: (answer: { done: true }) => void = () => undefined;
    const store = new SiteStore(SITE, { save: () => new Promise((done) => { finish = done; }) });
    store.undo();
    store.redo();
    store.change((value) => ({ ...value, shared: [] }), "a");
    const first = store.save();
    expect(await store.save()).toBe(false);
    finish({ done: true });
    expect(await first).toBe(true);
    store.change((value) => ({ ...value, colours: [] }), "b");
    store.forget();
    expect(store.get().value.colours).toHaveLength(1);
    expect(store.unsaved).toBe(false);
  });

  it("the request: what it sends, and what each refusal says", async () => {
    expect(await siteStylesBackend.save(SITE, NO_SITE)).toEqual({ done: true });
    expect(sent[0]?.body).toEqual({ value: SITE, before: NO_SITE });
    const problem = async (status: number, body: unknown = { error: { message: "Bad", fields: { "value.colours": ["That name is taken."] } } }) => {
      answer = () => json(body, status);
      const saved = await siteStylesBackend.save(SITE, NO_SITE);
      return saved.done ? null : saved.problem;
    };
    expect(await problem(422)).toBe("That name is taken.");
    expect(await problem(409)).toMatch(/^Someone else has changed the site styles/);
    expect(await problem(401)).toBe("You are signed out.");
    vi.stubGlobal("fetch", () => Promise.reject(new TypeError("offline")));
    expect(await siteStylesBackend.save(SITE, NO_SITE)).toEqual({ done: false, problem: "The server could not be reached." });
  });
});

describe("the panel", () => {
  const open = (value: DesignedComposition = BAKERY, site = SITE) => {
    renderPage(DesignEdit, designProps(value, { site_styles: site, may: MAY }));
    const canvas = loadCanvas();
    fireEvent.click(screen.getByRole("tab", { name: "Site styles" }));
    return canvas;
  };
  const unfold = (name: string) => { fireEvent.click(within(screen.getByRole("heading", { name: new RegExp(`^${name}`), level: 3 })).getByRole("button")); };
  const press = (name: string | RegExp) => { fireEvent.click(screen.getByRole("button", { name })); };

  it("is not there without the right to it", () => {
    renderPage(DesignEdit, designProps(BAKERY));
    loadCanvas();
    expect(screen.queryByRole("tab", { name: "Site styles" })).toBeNull();
  });

  it("a colour is changed on the page at once, saved for the site, and undone apart from the page", async () => {
    const canvas = open();
    unfold("Site colours");
    press("Change the colour of Moss");
    fireEvent.change(screen.getByRole("textbox", { name: "Code" }), { target: { value: "#112233" } });
    expect(canvas.rules()).toContain("--corlith-colour-moss:#112233");
    expect(screen.getByRole("button", { name: "Undo" })).toBeDisabled();
    press("Undo in site styles");
    expect(canvas.rules()).toContain("--corlith-colour-moss:#2f6f4f");
    press("Redo in site styles");
    press("Add a site colour");
    fireEvent.change(screen.getByRole("textbox", { name: "Name of My colour 2" }), { target: { value: "Rust" } });
    answer = () => json({ error: { message: "No", fields: { value: ["Not now."] } } }, 422);
    press("Save for the whole site");
    expect(await screen.findByText("Not saved. Not now.")).toHaveAttribute("role", "alert");
    answer = () => json({ saved_at: "x" });
    press("Save for the whole site");
    await waitFor(() => { expect(screen.getByRole("button", { name: "Save for the whole site" })).toBeDisabled(); });
    expect(sent.at(-1)?.body.value.colours).toMatchObject([{ colour: { hex: "#112233" } }, { name: "my_colour_2", title: "Rust" }]);
  });

  it("asks before a name goes, and says how much of the page uses it", () => {
    open({ ...BAKERY, design: { version: 1, parts: { h1: { shared: ["card"] }, p1: { shared: ["card"] } } } });
    unfold("Shared styles");
    expect(screen.getByText("Used by 2 parts of this page")).toBeInTheDocument();
    press("Remove Card");
    const dialog = screen.getByRole("dialog", { name: "Remove Card?" });
    expect(dialog).toHaveTextContent("2 parts of this page use it");
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(screen.queryByRole("textbox", { name: "Name of Card" })).toBeNull();
  });

  it("shared styles are put in order, and their looks changed like a part's", () => {
    const canvas = open();
    unfold("Shared styles");
    press("Move Card down");
    expect(screen.getAllByRole("textbox", { name: /^Name of/ }).map((field) => (field as HTMLInputElement).value)).toEqual(["Loud", "Card"]);
    press("Change the look of Loud");
    const look = within(screen.getByRole("group", { name: "Look of Loud" }));
    fireEvent.change(look.getByRole("combobox", { name: "When" }), { target: { value: "hover" } });
    fireEvent.change(look.getByRole("combobox", { name: "Shadow" }), { target: { value: "size m" } });
    expect(canvas.rules()).toContain(".s-loud:hover,.s-loud:focus-visible{box-shadow:var(--corlith-shadow-m)}");
  });

  it("text styles, sizes, usual looks and screens", async () => {
    const canvas = open();
    unfold("Text styles");
    fireEvent.change(screen.getByRole("spinbutton", { name: "Letter size of Title" }), { target: { value: "3" } });
    expect(canvas.rules()).toContain("--corlith-type-title:700 3rem/1.2");
    press("Put Title back");
    expect(canvas.rules()).toContain("--corlith-type-title:700 2rem/1.2");
    press("Add a text style");
    unfold("Sizes");
    fireEvent.change(within(screen.getByRole("region", { name: "Spaces" })).getByRole("spinbutton", { name: "Medium" }), { target: { value: "2" } });
    press("Add a corner");
    unfold("Usual looks");
    fireEvent.change(screen.getByRole("combobox", { name: "What" }), { target: { value: "button" } });
    fireEvent.change(within(screen.getByRole("group", { name: "Look of Buttons" })).getByRole("combobox", { name: "Text style" }), { target: { value: "small" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Button back to the top" }), { target: { value: "words" } });
    expect(canvas.doc.querySelector(".to-top--words")).toHaveTextContent("Back to top");
    fireEvent.change(screen.getByRole("combobox", { name: "Button back to the top" }), { target: { value: "" } });
    expect(canvas.doc.querySelector(".to-top")).toBeNull();
    fireEvent.change(screen.getByRole("combobox", { name: "Button back to the top" }), { target: { value: "arrow" } });
    unfold("Screen sizes");
    press("Add a small screen");
    fireEvent.change(screen.getByRole("spinbutton", { name: "Phone: largest window, number" }), { target: { value: "700" } });
    press("Save for the whole site");
    await waitFor(() => { expect(sent).toHaveLength(1); });
    expect(sent[0]?.body.value).toMatchObject({
      type_styles: [{ name: "my_text_style_1" }],
      sizes: [{ name: "m", scale: "size", length: { length: 2000, unit: "rem" } }, { scale: "radius" }],
      elements: { button: { base: { type: "small" } } },
      to_top: "arrow",
      devices: [{ name: "tablet", max: 1024 }, { name: "phone", max: 700 }, { name: "small_phone", max: 480 }],
    });
  });

  it("asks before the window goes while the site's styles are not saved", async () => {
    type Before = (event: { detail: { visit: { method: string; prefetch: boolean; url: URL } } }) => boolean | undefined;
    const listeners: Before[] = [];
    vi.spyOn(router, "on").mockImplementation(((_: string, listener: Before) => { listeners.push(listener); return () => undefined; }) as unknown as typeof router.on);
    const visit = vi.spyOn(router, "visit").mockImplementation(() => undefined);
    open();
    unfold("Site colours");
    const leave = () => listeners.map((listener) => listener({ detail: { visit: { method: "get", prefetch: false, url: new URL("http://localhost/admin") } } }));
    act(() => { expect(leave()).not.toContain(false); });
    press("Add a site colour");
    act(() => { expect(leave()).toContain(false); });
    const dialog = await screen.findByRole("dialog", { name: "Leave without saving the site styles?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Leave without saving" }));
    expect(visit).toHaveBeenCalledWith("http://localhost/admin");
  });

  it("a part's look becomes a shared style once the site has it", async () => {
    const canvas = open();
    fireEvent.pointerDown(canvas.part("hero"), { pointerId: 1, button: 0 });
    fireEvent.click(canvas.part("hero"));
    fireEvent.click(screen.getByRole("tab", { name: "More" }));
    const share = async () => {
      fireEvent.change(screen.getByRole("textbox", { name: "Share this look as" }), { target: { value: "Panel" } });
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Share" })); await new Promise((done) => setTimeout(done, 0)); });
    };
    answer = () => json({ error: { message: "No" } }, 422);
    await share();
    expect(canvas.part("hero")).not.toHaveClass("s-panel");
    expect(screen.queryByRole("checkbox", { name: "Panel" })).toBeNull();
    answer = () => json({ saved_at: "x" });
    await share();
    expect(canvas.part("hero")).toHaveClass("s-panel");
    expect(screen.getByRole("checkbox", { name: "Panel" })).toBeChecked();
    expect(canvas.rules()).toContain(".s-panel{padding:32px;background:");
    // One step of the page's undo brings its own look back.
    fireEvent.click(screen.getByRole("button", { name: /^Undo:/ }));
    expect(canvas.part("hero")).not.toHaveClass("s-panel");
  });
});
