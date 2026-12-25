import { act, fireEvent, render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FakeSheet } from "../../test/canvas";
import { ENGLISH } from "../../test/messages";
import { FILM, PARTS_CONTEXT, PICTURE, SOUND, TALL, WORDS } from "../../test/parts";
import type { DesignedComposition, DesignedPart, LinkChoice, ShownLook } from "../../types/design";
import { openDocument } from "../store/document";
import { newPart, READY_KINDS } from "../store/new-part";
import { widthOf } from "./Canvas";
import { RealPart, type DrawProps } from "./draw";
import { onFilesSeen, remember } from "../library/pages";
import { CanvasFiles, CanvasFilesProvider } from "./files";
import { LiveSheet, partAt, toEditor } from "./frame";
import { LiveLooks, shownLook } from "./looks";

let count = 0;
const newId = () => `n${(count += 1)}`;
const draw = (part: DesignedPart, look: ShownLook = {}, more: Partial<DrawProps> = {}, files = new CanvasFiles(PARTS_CONTEXT.media)) =>
  render(
    <CanvasFilesProvider value={files}>
      <RealPart part={part} look={{ class: "own", ...look }} mark={{ "data-part": part.id }} slots={["one", "two"]} {...more} />
    </CanvasFilesProvider>,
  ).container;
const words = [{ text: "Words" }];

/** The kinds that need a choice first, which `newPart` does not make. */
const CHOSEN: DesignedPart[] = [
  { kind: "image", id: "i", file: PICTURE, alt: "The harbour", caption: words, link: { item: { entity_type: "content", id: PICTURE } } },
  { kind: "file", id: "f", file: WORDS, description: "The words" },
  { kind: "embed", id: "e", entity_type: "content", item: PICTURE },
  { kind: "icon", id: "c", icon: { name: "star" }, link: { email: "a@example.org" } },
  { kind: "icon_list", id: "k", items: [{ id: "k1", text: words }] },
  { kind: "video", id: "v", source: { file: FILM }, title: "A launch", picture: TALL },
  { kind: "video", id: "w", source: { outside: "youtube", code: "abc" }, title: "A launch" },
  { kind: "audio", id: "a", file: SOUND, title: "Bells" },
  { kind: "shape_text", id: "s", line: "arc", text: "Round", link: { phone: "+49123" } },
  { kind: "gallery", id: "g", items: [{ id: "g1", file: PICTURE, alt: "One" }, { id: "g2", file: TALL, alt: "Two" }], at_first: 1, opens_large: true },
  { kind: "compare", id: "o", before: { file: PICTURE, alt: "Before", label: "" }, after: { file: TALL, alt: "After", label: "" } },
  { kind: "map", id: "m", zoom: 12, places: [{ name: "The yard", latitude: 1, longitude: 2 }] },
  { kind: "listing", id: "l", listing: "news" },
  { kind: "video", id: "x", source: { file: "0190b000-0000-7000-8000-0000000000ff" }, title: "Not known yet" },
];

describe("RealPart", () => {
  const made = READY_KINDS.map((kind) => newPart(kind, newId, (id, args) => ENGLISH.format(id, args)));
  it.each([...made, ...CHOSEN].map((part) => [`${part.kind} ${part.id}`, part] as const))("marks %s on its outermost element, with its class", (_, part) => {
    const container = draw(part);
    // The panel at the side lies beside its button.
    expect([...container.children].filter((child) => child.getAttribute("data-inside") !== part.id)).toHaveLength(1);
    expect(container.querySelectorAll("[data-part]")).toHaveLength(1);
    expect(container.firstElementChild).toHaveAttribute("data-part", part.id);
    expect(container.querySelector(".own")).not.toBeNull();
  });

  it("draws the parts inside where the public page has them", () => {
    const { container } = render(<RealPart part={{ kind: "columns", id: "c", columns: [{ parts: [] }, { parts: [] }] }} look={{ areas: { column: "a" } }} mark={{ "data-part": "c" }} slots={[<b key={0}>one</b>, <b key={1}>two</b>]} />);
    expect([...container.querySelectorAll(".composition__column.a > b")].map((b) => b.textContent)).toEqual(["one", "two"]);
    const box = draw({ kind: "box", id: "b", parts: [] }, { element: "section", label: "Opening" }, { slots: [<p key={0}>inside</p>] });
    expect(box.querySelector("section[aria-label=Opening] > p")).toHaveTextContent("inside");
    const tabs = draw({ kind: "tabs", id: "t", label: "", items: [{ id: "t1", title: "Bread", parts: [] }, { id: "t2", title: "Cakes", parts: [] }] });
    expect(tabs).toHaveTextContent("BreadoneCakestwo");
    expect([...tabs.querySelectorAll(".part-tabs__item--open")].map((one) => one.textContent)).toEqual(["Breadone"]);
  });

  it("plays nothing behind a part, and shows what will be seen first", () => {
    const image = (file: string) => ({ kind: "image" as const, file, alt: "" });
    const film = draw({ kind: "box", id: "b", parts: [] }, { behind: [{ film: { file: FILM, picture: image(TALL) } }] });
    expect(film.querySelectorAll(".part-behind img")).toHaveLength(1);
    expect(film.querySelector("video, button")).toBeNull();
    const slideshow = draw({ kind: "box", id: "b", parts: [] }, { behind: [{ slideshow: { nodes: [image(TALL), image(PICTURE)], every: 2000 } }] });
    expect(slideshow.querySelectorAll("img")).toHaveLength(1);
    expect(slideshow.querySelector("button")).toBeNull();
  });

  it("draws the optional pieces, each with its area's class", () => {
    expect(draw({ kind: "quote", id: "q", text: words, citation: "Someone" }, { areas: { source: "a" } }).querySelector(".a")).toHaveTextContent("Someone");
    expect(draw({ kind: "group", id: "g", label: "Together", parts: [] }, { areas: { label: "a" } }).querySelector(".a")).toHaveTextContent("Together");
    expect(draw({ kind: "notice", id: "n", tone: "information", title: "Note", text: words }, { areas: { title: "a" } }).querySelector(".a")).toHaveTextContent("Note");
    expect(draw({ kind: "table", id: "t", header: true, rows: [[words], [words]] }, { areas: { head: "a", cell: "b" } }).querySelectorAll("th.a, td.b")).toHaveLength(2);
    expect(draw({ kind: "heading", id: "h", level: 0, text: words }).firstElementChild?.tagName).toBe("P");
    expect(draw({ kind: "listing", id: "l", listing: "news" })).toHaveTextContent("Listing");
  });

  it("puts what edits a text in its place, and keeps it from one key press to the next", () => {
    const editor = (index: number) => <input aria-label={`text ${index}`} />;
    const list = draw({ kind: "list", id: "l", ordered: false, items: [words, [{ text: "Two" }]] }, {}, { words: editor });
    expect([...list.querySelectorAll("li > input")].map((input) => input.getAttribute("aria-label"))).toEqual(["text 0", "text 1"]);
    const icons = draw({ kind: "icon_list", id: "i", items: [{ id: "i1", text: words }, { id: "i2", text: [{ text: "Two" }] }] }, {}, { words: editor });
    expect([...icons.querySelectorAll("li input")].map((input) => input.getAttribute("aria-label"))).toEqual(["text 0", "text 1"]);
    const marked = draw({ kind: "list", id: "m", ordered: false, icon: { name: "star" }, items: [words] }, {}, { words: editor });
    expect(marked.querySelector("li > svg, li > .part-drawing + input")).not.toBeNull();
    const button = draw({ kind: "button", id: "b", text: "Go", second_text: "Now", icon: { name: "star" } }, {}, { words: editor });
    expect(button.querySelector(".part-button > input")).not.toBeNull();
    expect(button.querySelector("svg")).not.toBeNull();
    const heading = (text: string) => <RealPart part={{ kind: "heading", id: "h", level: 2, text: [{ text }], link: { path: "/a" } }} look={{}} mark={{ "data-part": "h" }} slots={[]} words={editor} />;
    const { container, rerender } = render(heading("A"));
    const input = container.querySelector("h2 input");
    expect(input).not.toBeNull();
    rerender(heading("Ab"));
    expect(container.querySelector("h2 input")).toBe(input);
  });

  it("shows pictures: known ones in their size, others by their address until the file is told", () => {
    const files = new CanvasFiles({});
    const picture = draw({ kind: "image", id: "i", file: PICTURE, alt: "The harbour" }, {}, {}, files).querySelector("img");
    expect(picture).toHaveAttribute("src", `/files/${PICTURE}`);
    expect(picture).not.toHaveAttribute("width");
    act(() => {
      files.add(PARTS_CONTEXT.media[PICTURE]!);
    });
    expect(picture).toHaveAttribute("width", "1200");
    const { nodes } = openDocument({ parts: [{ kind: "box", id: "b", parts: [] }] }, null);
    const look = shownLook(nodes.get("b")!, { styles: { self: { base: { background: [{ picture: { file: TALL } }, { picture: { file: PICTURE } }, { colour: { token: "surface" } }] } } } });
    // The first layer is on top, so it is the last that is drawn.
    expect([...draw({ kind: "box", id: "b", parts: [] }, look).querySelectorAll(".part-behind img")].map((img) => img.getAttribute("src"))).toEqual([PARTS_CONTEXT.media[PICTURE]!.url, PARTS_CONTEXT.media[TALL]!.url]);
  });

  it("is told of the files seen in the library, until it goes", () => {
    const files = new CanvasFiles({});
    const stop = onFilesSeen((seen) => {
      files.add(...seen);
    });
    remember([PARTS_CONTEXT.media[PICTURE]!, PARTS_CONTEXT.media[TALL]!]);
    expect(Object.keys(files.get().media)).toEqual([PICTURE, TALL]);
    stop();
    remember([{ ...PARTS_CONTEXT.media[PICTURE]!, id: "later" }]);
    expect(Object.keys(files.get().media)).toHaveLength(2);
  });

  it("shows the list of parts that was opened, and says what a press would open", () => {
    const item = (id: string) => ({ id, title: id, parts: [] });
    const at = (part: DesignedPart, opened?: number) => draw(part, {}, { opened });
    const tabs: DesignedPart = { kind: "tabs", id: "t", label: "", items: [item("a"), item("b")] };
    expect(at(tabs, 1).querySelector(".part-tabs__item--open")).toHaveTextContent("two");
    expect(at(tabs).querySelectorAll("[role=tab]")[1]).toHaveAttribute("data-opens", "1");
    const accordion: DesignedPart = { kind: "accordion", id: "a", level: null, one_open: true, items: [{ ...item("a"), open: true }, item("b")] };
    const open = (container: HTMLElement) => [...container.querySelectorAll("details")].map((one) => one.open);
    expect([open(at(accordion)), open(at(accordion, 1)), open(at(accordion, -1)), open(at({ ...accordion, one_open: false }, 1))]).toEqual([[true, false], [false, true], [false, false], [true, true]]);
    const flip: DesignedPart = { kind: "flip", id: "f", turns: "sideways", items: [item("a"), item("b")] };
    expect([at(flip), at(flip, 1)].map((one) => one.querySelector(".part-flip--turned") !== null)).toEqual([false, true]);
    const panel: DesignedPart = { kind: "side_panel", id: "p", button: "Open", side: "start", label: "Panel", parts: [] };
    expect([at(panel), at(panel, 0)].map((one) => [one.querySelector(".part-side-panel--here") !== null, one.querySelector("button")!.getAttribute("data-opens")])).toEqual([[false, "0"], [true, "-1"]]);
    const hint: DesignedPart = { kind: "hint", id: "h", text: "Hot", parts: [] };
    expect([at(hint), at(hint, 0)].map((one) => one.querySelector(".part-hint--shown") !== null)).toEqual([false, true]);
  });

  it("folds tabs and leads on from a countdown as the server says", () => {
    const tabs: DesignedPart = { kind: "tabs", id: "t", label: "", folds_on: "phone", items: [{ id: "a", title: "a", parts: [] }] };
    expect(draw(tabs).querySelector(".part-tabs--on-phone")).not.toBeNull();
    expect(draw({ ...tabs, folds_on: "gone" }).querySelector("[class*='--on-']")).toBeNull();
    expect(draw(tabs, {}, {}, new CanvasFiles({}, [{ name: "small_phone", max: 300 }])).querySelector("[class*='--on-']")).toBeNull();
    // Here it stands as it was when the page was opened, whatever comes afterwards.
    expect(draw({ kind: "countdown", id: "c", until: "2001-01-01T00:00:00Z", units: ["days"], then: { link: { path: "/a" } } }).querySelector(".part-countdown__unit")).toHaveTextContent("0 days");
  });

  it("neither plays nor closes anything", () => {
    const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    draw({ kind: "video", id: "v", source: { file: FILM }, title: "A launch", plays_itself: true });
    expect(play).not.toHaveBeenCalled();
    const notice = draw({ kind: "notice", id: "n", tone: "warning", text: words, closes: true });
    fireEvent.click(notice.querySelector("button")!);
    expect(notice).toHaveTextContent("Words");
    vi.unstubAllGlobals();
  });

  it("gives every link of a part an address, which nothing follows", () => {
    const href = (link: LinkChoice) => draw({ kind: "button", id: "b", text: "Go", link }).querySelector("a")?.getAttribute("href");
    expect([href({ path: "/a" }), href({ web: "https://example.org/" }), href({ phone: "+49123" }), href({ anchor: "top" }), href({ file: PICTURE })]).toEqual(["/a", "https://example.org/", "tel:+49123", "#top", `/files/${PICTURE}`]);
    expect(href({ web: "https://example.org/", new_tab: true, rel: ["nofollow"] })).toBe("https://example.org/");
  });
});

describe("LiveLooks", () => {
  function sheet() {
    const doc = document.implementation.createHTMLDocument();
    Object.defineProperty(doc, "defaultView", { value: { CSSStyleSheet: FakeSheet } });
    Object.defineProperty(doc, "adoptedStyleSheets", { value: [], writable: true });
    const live = new LiveSheet(doc);
    return { live, rules: () => (doc.adoptedStyleSheets as unknown as FakeSheet[]).flatMap((one) => one.cssRules).filter((rule) => rule !== "@media all{}") };
  }
  const page = (design: object): DesignedComposition => ({ parts: [{ kind: "paragraph", id: "a", text: [] }], design: { version: 1, ...design } });
  const padded = (length: number) => ({ self: { base: { padding: [{ length, unit: "px" }] } } });

  it("writes what changed, takes away what went, and keeps a look the table refuses", () => {
    const { live, rules } = sheet();
    const looks = new LiveLooks(live, []);
    const show = (design: object) => {
      looks.update(openDocument(page(design), null));
    };
    show({ page: { styles: { base: { text_colour: { token: "text" } } } }, parts: { a: { styles: padded(4000), hide_on: ["phone"] } } });
    expect(rules().join()).toContain(".l-self-a{padding:4px}");
    // Still there to be worked on.
    expect(rules().join()).toContain("{opacity:.35}");
    expect(rules().join()).toContain(".l-page{");
    show({ parts: { a: { styles: { self: { base: { padding: "url(x)" } } } } } });
    expect(looks.refused.has("a")).toBe(true);
    expect(rules().join()).toContain("padding:4px");
    show({ parts: { a: { styles: padded(8000) } } });
    expect(looks.refused.size).toBe(0);
    expect(rules()).toEqual(["@media all{.l-self-a{padding:8px}}"]);
    show({ off: true, parts: { a: { styles: padded(8000) } } });
    expect(rules()).toEqual([]);
  });

  it("gives a part its classes, shared styles, element and label", () => {
    const { nodes } = openDocument({ parts: [{ kind: "tabs", id: "a", label: "", items: [] }] }, null);
    const node = nodes.get("a")!;
    expect(shownLook(node, { shared: ["card_big"], element: "nav", label: "Prices" })).toMatchObject({ class: "s-card-big l-self-a", element: "nav", label: "Prices" });
    expect(shownLook(node, undefined).areas).not.toHaveProperty("self");
  });

  it("needs a document with a window", () => {
    expect(() => new LiveSheet(document.implementation.createHTMLDocument())).toThrow("no window");
  });
});

describe("the frame's points and sizes", () => {
  it("turns points of the frame into the editor's, and back", () => {
    const frame = document.createElement("iframe");
    document.body.append(frame);
    frame.getBoundingClientRect = () => new DOMRect(100, 50, 400, 300);
    const doc = frame.contentDocument!;
    const part = doc.createElement("p");
    part.dataset.part = "a";
    part.append(doc.createElement("b"));
    doc.body.append(part);
    expect(toEditor({ clientX: 20, clientY: 40 }, doc.body, frame, 0.5)).toEqual({ x: 110, y: 70 });
    expect(toEditor({ clientX: 20, clientY: 40 }, document.body, frame, 0.5)).toEqual({ x: 20, y: 40 });
    doc.elementFromPoint = (x, y) => (x === 20 && y === 40 ? doc.querySelector("b") : null);
    expect(partAt({ x: 110, y: 70 }, frame, 0.5)).toBe("a");
    expect(partAt({ x: 120, y: 70 }, frame, 0.5)).toBeNull();
    expect(partAt({ x: 10, y: 70 }, frame, 0.5)).toBeNull();
    frame.remove();
  });

  it("draws the page as wide as the device", () => {
    const devices = [{ name: "tablet", max: 1024 }, { name: "phone", max: 767 }, { name: "wall", min: 1800 }];
    expect(widthOf(undefined, devices, 800)).toBe(1200);
    expect(widthOf(undefined, devices, 1500)).toBe(1500);
    expect(widthOf("tablet", devices, 800)).toBe(1024);
    expect(widthOf("phone", devices, 800)).toBe(390);
    expect(widthOf("wall", devices, 800)).toBe(1800);
  });
});
