/** Every kind of part a page can be sent, with the files they name: for the tests of their drawing. */
import type { FileView, NavLink, RenderContext, RenderTree } from "../types/contract";
import type { ShownDesignedPart, ShownListing } from "../types/design";

export const PICTURE = "0190b000-0000-7000-8000-000000000001";
export const TALL = "0190b000-0000-7000-8000-000000000002";
export const FILM = "0190b000-0000-7000-8000-000000000003";
export const SOUND = "0190b000-0000-7000-8000-000000000004";
export const WORDS = "0190b000-0000-7000-8000-000000000005";

function file(id: string, filename: string, mime: string, more: Partial<FileView> = {}): FileView {
  return { id, filename, mime, size: 2048, width: null, height: null, visibility: "public", image: false, url: `/files/${id}`, renditions: {}, created_at: "2026-12-01T09:00:00Z", ...more };
}
function picture(id: string, filename: string, width: number, height: number): FileView {
  const at = (name: string) => `/files/renditions/${name}/${id}?sig=abc`;
  return file(id, filename, "image/png", {
    image: true,
    width,
    height,
    renditions: { square: at("square"), small: at("small"), medium: at("medium") },
    rendition_sizes: { square: [200, 200], small: [width / 4, height / 4], medium: [width / 2, height / 2] },
  });
}

export const PARTS_CONTEXT: RenderContext = {
  markup: {},
  urls: {},
  media: {
    [PICTURE]: picture(PICTURE, "harbour.png", 1200, 800),
    [TALL]: picture(TALL, "mast.png", 800, 1200),
    [FILM]: file(FILM, "launch.mp4", "video/mp4", { width: 1280, height: 720 }),
    [SOUND]: file(SOUND, "bells.mp3", "audio/mpeg"),
    [WORDS]: file(WORDS, "launch.vtt", "text/vtt"),
  },
};

const image = (id: string, alt: string) => ({ kind: "image" as const, file: id, alt });
const TEXT = "Boats are built here by hand, from larch and oak, and every one is tried on open water before it is handed over.";

const link = (id: string, title: string, children: NavLink[] = [], more: Partial<NavLink> = {}): NavLink => ({ id, title, href: `/${id}`, external: false, active: false, in_trail: false, children, ...more });
/** The page's `layout`, which menus and the way to the page are shown from. */
export const ROUND = {
  menus: { main: [link("boats", "Boats", [link("skiff", "Skiff", [], { active: true, in_trail: true })], { in_trail: true }), link("visit", "Visit"), link("shop", "Shop", [], { href: "https://example.org/", external: true })], empty: [] },
  breadcrumbs: [{ title: "Home", href: "/" }, { title: "Boats", href: "/boats" }, { title: "Skiff", href: null }],
};

const entryTree = (id: string, values: unknown[]) => ({ entity_type: "content", subtype: "story", id, presentation: "summary", items: [{ kind: "field", key: "body", field: "body", label: "Body", label_position: "none", multiple: false, values }] }) as unknown as RenderTree;
/** A listing `n` of the page as the server fills it in. */
export const found = (n: number, more: Partial<ShownListing> = {}): ShownListing => ({
  ...PARTS_CONTEXT,
  listing: { name: "news", title: "News", show: { style: "presentation", presentation: "summary" }, empty_text: "" },
  place: `corlith-list-${n}`,
  items: [
    { id: "n1", title: "A new slipway", language: "en", datetime: "2026-12-01T09:00:00Z", author: "Ada", author_url: "/authors/ada" },
    { id: "n2", title: "Closed on Sunday", language: "en", datetime: "2026-11-01T09:00:00Z" },
  ],
  displays: { n1: entryTree("n1", [{ kind: "image", file: PICTURE, alt: "The slipway" }, { kind: "text", text: "Longer than the old one." }]), n2: entryTree("n2", [{ kind: "text", text: "No one is here." }]) },
  urls: { n1: "/news/slipway", n2: "/news/sunday" },
  ...more,
});

/** By name: several forms of some kinds. */
export const EVERY_KIND: Record<string, ShownDesignedPart[]> = {
  words: [
    { part: "heading", level: 2, runs: [{ text: "Boats made to last" }], look: { anchor: "boats" } },
    { part: "paragraph", look: { areas: { first_letter: "d-letter" } }, runs: [{ text: `${TEXT} ` }, { text: "Marked", marks: ["underline", "strong"] }, { text: " and " }, { text: "struck", marks: ["strike"] }, { text: ", H" }, { text: "2", marks: ["lowered"] }, { text: "O, m" }, { text: "2", marks: ["raised"] }, { text: ", " }, { text: "in the accent colour", colour: "accent" }, { text: ". " }, { text: "Call us", link: "tel:+4912345" }, { text: " or " }, { text: "go to the top", link: "#boats" }, { text: "." }] },
    { part: "heading", level: 3, runs: [{ text: "How we work" }], link: { href: "/work" } },
    { part: "list", ordered: false, items: [[{ text: "Larch planks" }], [{ text: "Oak frames" }]] },
    { part: "list", ordered: true, items: [[{ text: "Draw" }], [{ text: "Build" }]] },
    { part: "quote", runs: [{ text: "She sails as if she knew the way." }], citation: "A happy owner" },
    { part: "code", text: "length = 7.2" },
    { part: "separator" },
    { part: "table", header: true, rows: [[[{ text: "Boat" }], [{ text: "Length" }]], [[{ text: "Skiff" }], [{ text: "4.2 m" }]], [[{ text: "Cutter" }], [{ text: "7.2 m" }]]] },
    { part: "columns", columns: [[{ part: "heading", level: 3, runs: [{ text: "Repairs" }] }, { part: "paragraph", runs: [{ text: TEXT }] }], [{ part: "heading", level: 3, runs: [{ text: "Winter storage" }] }, { part: "paragraph", runs: [{ text: TEXT }] }]] },
    { part: "group", label: "Good to know", parts: [{ part: "paragraph", runs: [{ text: TEXT }] }] },
  ],
  box: [
    {
      part: "box",
      look: { element: "section", label: "Opening", behind: [{ node: image(PICTURE, ""), picture: { file: PICTURE, x: 20_000, y: 100_000 } }] },
      parts: [
        { part: "heading", level: 1, runs: [{ text: "Down to the sea" }] },
        { part: "button", text: "Visit the yard", link: { href: "/visit" } },
      ],
    },
    { part: "box", link: { href: "/skiff" }, parts: [{ part: "heading", level: 2, runs: [{ text: "The skiff" }] }, { part: "paragraph", runs: [{ text: "Light and quick. " }, { text: "See the drawings", link: "/drawings" }] }] },
    { part: "box", look: { element: "main", label: "Two of three" }, parts: [{ part: "paragraph", runs: [{ text: TEXT }] }, { part: "spacer" }, { part: "paragraph", runs: [{ text: TEXT }] }] },
  ],
  edges: [
    { part: "box", look: { edges: { top: { shape: "wave" }, bottom: { shape: "curve", inverted: true } }, areas: { edge_top: "a" } }, parts: [{ part: "spacer" }, { part: "paragraph", runs: [{ text: TEXT }] }, { part: "spacer" }] },
    { part: "group", look: { edges: { top: { shape: "slope", turned: true }, bottom: { shape: "zigzag", in_front: true } } }, parts: [{ part: "spacer" }] },
    { part: "box", look: { edges: { top: { shape: "steps" }, bottom: { shape: "triangle" } }, behind: [{ node: image(PICTURE, ""), picture: { file: PICTURE } }] }, parts: [{ part: "spacer" }] },
  ],
  button: [
    { part: "button", text: "Plain", link: { href: "/a" } },
    { part: "button", text: "Next", link: { href: "/b" }, icon: { name: "arrow-right" }, icon_after: true },
    { part: "button", text: "Elsewhere", link: { href: "https://example.org/", new_tab: true, rel: ["sponsored"] }, icon: { name: "globe" } },
    { part: "button", text: "Prices", second_text: "From 4,000", link: { href: "/prices" } },
  ],
  code: [
    { part: "code", text: "[boat]\nlength = 7.2\n\nbeam = 2.4\n", language: "toml", file_name: "cutter.toml", numbers: true, copies: true, look: { areas: { title: "a" } } },
    { part: "code", text: "cargo run", copies: true },
    { part: "code", text: Array.from({ length: 12 }, (_, index) => `line ${index + 1} ${"goes on and on ".repeat(index)}`).join("\n"), numbers: true },
  ],
  divider: [
    { part: "separator", text: "Our boats", look: { areas: { line: "a", words: "b" } } },
    { part: "separator", icon: { name: "star" } },
    { part: "separator", look: { pattern: { name: "wave", height: 16, weight: 2 } } },
    { part: "separator", look: { pattern: { name: "zigzag", height: 12, weight: 2 } } },
    { part: "separator", text: "Dotted", look: { pattern: { name: "dots", height: 8, weight: 3 } } },
    { part: "separator", look: { pattern: { name: "scallops", height: 24, weight: 1 } } },
  ],
  icon: [
    { part: "icon", icon: { name: "heart" } },
    { part: "icon", icon: { name: "star" }, alt: "Recommended" },
    { part: "icon", icon: { name: "mail" }, alt: "Write to us", link: { href: "mailto:yard@example.org" } },
    { part: "icon", icon: { name: "globe" }, draws: { when: "load", time: 1200, filled: "after" } },
    { part: "icon", icon: { name: "home" }, alt: "Home", draws: { when: "seen", again: true, filled: "before" } },
    { part: "icon", icon: { name: "sun" }, draws: { when: "hover" } },
    { part: "icon", icon: { name: "camera" }, draws: { when: "scroll" } },
  ],
  marked: [{ part: "list", ordered: false, icon: { name: "heart" }, look: { areas: { icon: "a", entry: "b" } }, items: [[{ text: "Larch planks" }], [{ text: "Oak frames" }]] }],
  icon_list: [
    { part: "icon_list", items: [{ id: "l1", icon: { name: "star" }, text: [{ text: "Built by hand" }] }, { id: "l2", text: [{ text: "Tried on open water. " }, { text: "How", link: "/how" }] }] },
    { part: "icon_list", look: { areas: { icon: "a", entry: "b" }, behind: [{ node: image(PICTURE, ""), picture: { file: PICTURE } }] }, items: [{ id: "l3", text: [{ text: "Larch and oak" }] }] },
  ],
  notice: [
    { part: "notice", tone: "information", title: "New hours", text: [{ text: "We open at eight. " }, { text: "All hours", link: "/hours" }] },
    { part: "notice", tone: "success", text: [{ text: "The slipway is open again." }] },
    { part: "notice", tone: "warning", text: [{ text: "Strong wind on Sunday." }], closes: true },
    { part: "notice", tone: "error", title: "Closed", text: [{ text: "No storage this week." }] },
  ],
  picture: [
    { part: "media", node: image(PICTURE, "The harbour at dawn"), caption: [{ text: "Dawn" }], opens_large: true },
    { part: "media", node: { ...image(TALL, "A mast"), rendition: "small" }, link: { href: "/masts" } },
    { part: "media", node: image(PICTURE, "The harbour, or its mast on a small screen"), small: { node: image(TALL, ""), max: 767 }, look: { loads: "first" } },
    { part: "media", node: image(TALL, "Late"), look: { loads: "late", areas: { picture: "a" } } },
  ],
  video: [
    { part: "video", source: { file: FILM }, title: "A launch", captions: WORDS, start: 2, end: 9 },
    { part: "video", source: { file: FILM }, title: "A quiet launch", plays_itself: true, loop: true },
    { part: "video", source: { file: FILM }, title: "The launch, large", picture: PICTURE, opens_large: true },
    { part: "video", source: { outside: "youtube", code: "abc_123" }, title: "Our story", picture: PICTURE },
  ],
  audio: [{ part: "audio", file: SOUND, title: "The harbour's bells" }],
  shape_text: [
    { part: "shape_text", line: "wave", text: "Over the waves and far away" },
    { part: "shape_text", line: "arc", text: "Harbour yard", start: 20_000 },
    { part: "shape_text", line: "circle", text: "Round and round the island we go, all the summer long", link: { href: "/island" } },
    { part: "shape_text", line: "straight", text: "A line that is far too long for the place it was given on the page" },
    { part: "shape_text", line: "oval", text: "Along the inside of an oval", reversed: true },
    { part: "shape_text", line: "spiral", text: "Down into the whirlpool, slowly at first and then ever faster" },
  ],
  gallery: [
    {
      part: "gallery",
      opens_large: true,
      at_first: 3,
      items: [
        { id: "g1", file: PICTURE, alt: "The harbour", caption: [{ text: "Morning" }] },
        { id: "g2", file: TALL, alt: "A mast" },
        { id: "g3", file: PICTURE, alt: "The quay" },
        { id: "g4", file: TALL, alt: "Another mast" },
      ],
    },
  ],
  film: [
    { part: "box", look: { behind: [{ film: { file: FILM, picture: image(PICTURE, "") } }] }, parts: [{ part: "heading", level: 2, runs: [{ text: "Under sail" }] }, { part: "spacer" }] },
    { part: "group", look: { behind: [{ film: { file: FILM, loop: "no", start: 2, end: 9, not_on: [{ max: 767 }] } }] }, parts: [{ part: "spacer" }, { part: "spacer" }] },
  ],
  slideshow: [
    { part: "box", look: { behind: [{ slideshow: { nodes: [image(PICTURE, ""), image(TALL, ""), image(PICTURE, "")], every: 2000 } }] }, parts: [{ part: "heading", level: 2, runs: [{ text: "Through the year" }] }, { part: "spacer" }] },
    { part: "columns", look: { behind: [{ slideshow: { nodes: [image(TALL, ""), image(PICTURE, "")], every: 6000, how: "slide", zooms: "yes" } }] }, columns: [[{ part: "spacer" }, { part: "spacer" }], [{ part: "button", text: "Visit", link: { href: "/visit" } }]] },
  ],
  compare: [{ part: "compare", before: { file: PICTURE, alt: "The hull before", label: "Before" }, after: { file: PICTURE, alt: "The hull after", label: "After" }, start: 30_000 }],
  map: [{ part: "map", zoom: 14, places: [{ name: "The yard", latitude: 54_321_000, longitude: -10_135_000, text: "Quay 4" }, { name: "The shop", latitude: 54_300_000, longitude: -10_100_000 }] }],
  backgrounds: [
    { part: "box", look: { behind: [{ node: image(PICTURE, ""), picture: { file: PICTURE, fit: "repeat" } }] }, parts: [{ part: "spacer" }] },
    { part: "box", look: { behind: [{ node: image(PICTURE, ""), picture: { file: PICTURE, still: "yes" } }] }, parts: [{ part: "spacer" }] },
    { part: "box", look: { behind: [{ node: image(TALL, ""), picture: { file: TALL, fit: "contain" } }] }, parts: [{ part: "spacer" }] },
  ],
  tabs: [
    { part: "tabs", label: "Our boats", folds_on: { on: "phone", max: 767 }, items: [{ title: "Skiffs", icon: { name: "star" }, parts: [{ part: "paragraph", runs: [{ text: "Light and quick. " }, { text: "Drawings", link: "/skiffs" }] }] }, { title: "Cutters", parts: [{ part: "heading", level: 2, runs: [{ text: "Made for weather" }], look: { anchor: "weather" } }, { part: "paragraph", runs: [{ text: TEXT }] }] }, { title: "Yawls", parts: [{ part: "paragraph", runs: [{ text: "Two masts." }] }] }] },
    { part: "tabs", label: "The yard", at_side: true, items: [{ title: "Hours", parts: [{ part: "paragraph", runs: [{ text: "From eight to five." }] }] }, { title: "Way here", parts: [{ part: "paragraph", runs: [{ text: "Along the quay." }] }] }] },
  ],
  accordion: [
    { part: "accordion", level: 2, one_open: true, questions: true, items: [{ title: "How long does it take?", open: true, parts: [{ part: "paragraph", runs: [{ text: "A winter." }] }] }, { title: "Do you repair?", icon: { name: "shield" }, parts: [{ part: "paragraph", runs: [{ text: "Wooden boats of any age." }] }] }] },
    { part: "accordion", level: 3, strips: true, items: [{ title: "Skiffs", picture: PICTURE, open: true, parts: [{ part: "paragraph", runs: [{ text: "Light and quick." }] }] }, { title: "Cutters", picture: TALL, parts: [{ part: "paragraph", runs: [{ text: "Made for weather." }] }] }, { title: "Yawls", parts: [{ part: "paragraph", runs: [{ text: "For two." }] }] }] },
    { part: "accordion", level: null, items: [{ title: "Storage", parts: [{ part: "paragraph", runs: [{ text: "Dry, under a roof." }] }] }] },
  ],
  slides: [
    { part: "slides", label: "From the yard", arrows: true, dots: true, loop: true, plays_every: 2000, items: [{ title: "Keel", parts: [{ part: "heading", level: 2, runs: [{ text: "The keel" }] }, { part: "paragraph", runs: [{ text: TEXT }] }] }, { title: "Frames", parts: [{ part: "paragraph", runs: [{ text: "The frames are bent. " }, { text: "How", link: "/frames" }] }] }, { title: "Planks", parts: [{ part: "paragraph", runs: [{ text: "The planks are laid." }] }] }] },
    { part: "slides", label: "Side by side", arrows: true, dots: true, across: 3, across_on: { tablet: 2, phone: 1 }, items: ["Oak", "Larch", "Pine", "Ash", "Elm"].map((title) => ({ title, parts: [{ part: "heading", level: 3, runs: [{ text: title }] }] })) },
    { part: "slides", label: "Without buttons", items: [{ title: "One", parts: [{ part: "paragraph", runs: [{ text: "The first." }] }] }, { title: "Two", parts: [{ part: "paragraph", runs: [{ text: "The second." }] }] }] },
  ],
  flip: [
    { part: "flip", turns: "sideways", items: [{ title: "The skiff", icon: { name: "star" }, parts: [{ part: "paragraph", runs: [{ text: "Turn me over." }] }] }, { title: "4,000", parts: [{ part: "button", text: "Order the skiff", link: { href: "/order" } }] }] },
    { part: "flip", turns: "upwards", items: [{ title: "Front", parts: [] }, { title: "Back", parts: [] }] },
  ],
  side_panel: [{ part: "side_panel", button: "All boats", icon: { name: "menu" }, side: "end", label: "Boats", parts: [{ part: "heading", level: 2, runs: [{ text: "Boats we build" }] }, { part: "button", text: "The cutter", link: { href: "/cutter" } }] }],
  hint: [
    { part: "hint", text: "Measured at the waterline, without the rudder.", parts: [{ part: "paragraph", runs: [{ text: "Length 7.2 m" }] }] },
    { part: "hint", text: "Opens in spring.", parts: [{ part: "button", text: "Book a sail", link: { href: "/book" } }] },
  ],
  counter: [
    { part: "counter", from: 0, to: 1_250_000, after: " boats", label: "built since 1921", time: 600 },
    { part: "counter", from: 0, to: 97_500, decimals: 1, before: "about ", after: " %" },
  ],
  progress: [
    { part: "progress", value: 62_500, label: "Hull", form: "bar" },
    { part: "progress", value: 40_000, label: "Rigging", form: "ring" },
    { part: "progress", value: 100_000, label: "Sails", form: "half_ring" },
  ],
  rating: [
    { part: "rating", value: 4_300, of: 5_000, label: "from 48 owners" },
    { part: "rating", value: 2_000, of: 3_000, icon: { name: "heart" } },
  ],
  countdown: [
    { part: "countdown", until: "2099-06-01T08:00:00Z", units: ["days", "hours", "minutes", "seconds"], then: { hide: true } },
    { part: "countdown", until: "2001-06-01T08:00:00Z", over: true, units: ["days"], then: { text: [{ text: "She is afloat." }] } },
    { part: "countdown", until: "2001-06-01T08:00:00Z", over: true, units: ["days"], then: { link: { href: "/launch" } } },
  ],
  chart: [
    { part: "chart", form: "bars", title: "Boats a year", rows: [{ label: "2024", value: 9_000 }, { label: "2025", value: 12_500, colour: { hex: "#7a1f5c" } }] },
    { part: "chart", form: "pie", title: "What we build", rows: [{ label: "Skiffs", value: 60_000 }, { label: "Cutters", value: 30_000, colour: { token: "muted", opacity: 800 } }, { label: "Yawls", value: 10_000 }] },
    { part: "chart", form: "ring", title: "Wood", rows: [{ label: "Larch", value: 70_000, colour: { site: "deep_sea" } }, { label: "Oak", value: 30_000 }] },
  ],
  changing_text: [
    { part: "changing_text", before: "Boats for", words: ["fishing", "sailing far", "children"], after: "and you", how: "typed", level: 2, loop: true },
    { part: "changing_text", words: ["Larch", "Oak"], how: "slid" },
    { part: "changing_text", words: ["Alone"], how: "faded" },
  ],
  motion: [
    { part: "heading", level: 2, runs: [{ text: "Rising" }], look: { motion: { name: "rise", when: "load", time: 500 } } },
    { part: "spacer" },
    { part: "box", look: { motion: { name: "from_end", when: "seen", time: 1200, delay: 300, each: 150, not_on: [{ max: 767 }] } }, parts: [{ part: "paragraph", runs: [{ text: "First" }] }, { part: "paragraph", runs: [{ text: "Second" }] }] },
    { part: "paragraph", runs: [{ text: "Slower than the page" }], look: { scroll: { follows: "slower", leaves: "fade", strength: 3 } } },
    { part: "paragraph", runs: [{ text: "Both" }], look: { motion: { name: "fade", when: "load" }, scroll: { follows: "to_end", not_on: [{ max: 767 }] } } },
  ],
  listing: [
    { part: "listing", found: found(1) },
    { part: "listing", layout: "cards", across: 2, shows: ["picture", "title", "date", "author", "text", "more"], pages: "numbered", found: found(2, { paging: { number: 2, of: 3, previous: "?list=2.1#corlith-list-2", next: "?list=2.3#corlith-list-2" } }), look: { label: "From the yard", areas: { entry: "a", title: "b", picture: "c", about: "d", text: "e", more: "f" } } },
    { part: "listing", layout: "timeline", shows: ["title"], pages: "more", found: found(3, { paging: { number: 1, next: "?list=3.2#corlith-list-3" } }) },
    { part: "listing", layout: "list", shows: ["picture", "text"], found: found(4, { rest: "/news" }) },
    { part: "listing", layout: "ticker", found: found(6, { rest: "/news" }), look: { label: "Latest" } },
    { part: "listing", empty: "Nothing yet", found: found(5, { items: [], displays: {} }) },
  ],
  menu: [
    { part: "menu", menu: "main", label: "Main menu", button_on: "phone", marked: "line", look: { areas: { link: "a", button: "b" } } },
    { part: "menu", menu: "main", label: "Below", down: true, marked: "filled" },
  ],
  terms: [{ part: "terms", terms: [{ title: "Wood", href: "/term/1", count: 3, terms: [{ title: "Oak", href: "/term/2", count: 1 }] }, { title: "Sails", href: "/term/3" }] }],
  search: [
    { part: "search", action: "/search", label: "Find a boat" },
    { part: "search", action: "/search", behind_icon: true },
  ],
  trail: [{ part: "trail", icon: { name: "home" }, between: { name: "chevron-right" } }],
  site: [
    { part: "site", shows: "name", text: "Harbour yard", link: { href: "/" } },
    { part: "site", shows: "logo", text: "Harbour yard", link: { href: "/" }, look: { areas: { picture: "a" } } },
    { part: "site", shows: "slogan", text: "Boats since 1904" },
  ],
  item: [
    { part: "item", level: 2, text: "The skiff" },
    { part: "item", datetime: "2026-12-01T09:00:00Z" },
    { part: "item", text: "Ada", link: { href: "/authors/ada" } },
    { part: "item", found: { ...PARTS_CONTEXT, display: entryTree("x", [{ kind: "image", file: PICTURE, alt: "The skiff at sea" }, { kind: "text", text: "Four metres." }]) } },
  ],
  piece: [{ part: "piece", plugin: "events", document: { version: 1, title: "", body: [{ type: "text", text: "Two events this week" }] } }],
};
