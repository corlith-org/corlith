/**
 * The ready-made sections. Each stands alone, at the page's full width or in its column. Their
 * words (`crates/corlith-i18n/catalogues/<language>/admin/design_starters.ftl`) say what to write there: no invented
 * customers, prices or promises. `m.t` is for those that must go, `m.claim` for those a visitor would believe,
 * `m.ready` for the few that can stay.
 */
import type { DesignedPart, LinkChoice } from "../../types/design";
import { column, columns, fluid, plain, rem, token, type MakeSection, type Maker } from "./make";

export const FULL = { length: 100_000, unit: "%" } as const;
export const NONE = { length: 0, unit: "px" } as const;
export const HAIR = { length: 1000, unit: "px" } as const;
export const line = { border_style: "solid", border_colour: token("text", 180) } as const;
/** Large words that begin a page. */
export const display = (least: number, most: number) => ({ type: "display", font_size: fluid(least, most), line_height: 1080, letter_spacing: { length: -15, unit: "em" } }) as const;

/** Words on one side, a picture on the other; under one another where there is no room. */
export const beside = (gap = 4) => ({ ...columns(20, gap), align: "centre" }) as const;

/** What a page may begin with: what it is, and a picture. */
export function opening(m: Maker, first?: LinkChoice, second?: LinkChoice): DesignedPart {
  return m.section(
    [
      m.box(
        [
          m.over(m.t("admin-design-example-what-you-are-and")),
          m.heading(m.t("admin-design-example-say-what-you-do"), m.first, display(2.5, 4)),
          m.lead(m.t("admin-design-example-one-or-two-sentences")),
          m.buttons([m.button(m.t("admin-design-example-what-to-do-first"), { link: first }), m.button(m.ready("admin-design-example-find-out-more"), { quiet: true, link: second })]),
        ],
        { base: column(1.25) },
      ),
      m.picture("table", m.t("admin-design-example-example-picture-a-vase"), { proportion: { width: 5, height: 4 } }),
    ],
    { inner: beside() },
  );
}

export const titled = (m: Maker, over: string, title: string, words: string): DesignedPart =>
  m.section([m.over(over), m.heading(title, m.first, display(2.25, 3.75)), m.lead(words)], { wide: 52, inner: column(1.25, { text_align: "centre", align: "centre" }) });

export const title_in_the_middle: MakeSection = (m) => titled(m, m.t("admin-design-example-what-this-page-is"), m.t("admin-design-example-a-title-that-says"), m.t("admin-design-example-two-sentences-that-sum"));

/** A picture over the whole width, and what the page offers on a card in front of it. */
export const offer_first: MakeSection = (m) => {
  const file = m.file("leaves");
  return m.section(
    [
      m.card(
        [
          m.over(m.t("admin-design-example-what-you-offer")),
          m.heading(m.t("admin-design-example-what-someone-can-have"), m.first, display(2.25, 3.25)),
          m.lead(m.t("admin-design-example-name-the-whole-range")),
          m.buttons([m.button(m.ready("admin-design-example-see-the-prices"), { link: { anchor: "prices" } })]),
        ],
        { ...plain("background"), gap: [rem(1.25)], padding: [fluid(1.5, 3)], max_width: rem(38) },
      ),
    ],
    { tone: "surface", inner: { layout: "block" }, base: { radius: [NONE], padding: [fluid(4, 8), fluid(1.25, 3)], ...(file === undefined ? {} : { background: [{ picture: { file, fit: "cover" } }, { colour: token("surface") }] }) } },
  );
};

const reason = (m: Maker, icon: string, title: string, words: string): DesignedPart => m.card([m.icon(icon), m.heading(title, 3, { type: "subtitle", font_size: rem(1.25) }), m.text(words, { text_colour: token("muted") })]);

export const three_reasons: MakeSection = (m) =>
  m.section(
    [
      m.opening(m.t("admin-design-example-three-reasons-to-choose"), m.t("admin-design-example-name-what-matters-to"), { over: m.ready("admin-design-example-why-us") }),
      m.box(
        [
          reason(m, "heart", m.t("admin-design-example-the-first-reason"), m.t("admin-design-example-say-it-in-a")),
          reason(m, "clock", m.t("admin-design-example-the-second-reason"), m.t("admin-design-example-what-is-easier-faster")),
          reason(m, "shield", m.t("admin-design-example-the-third-reason"), m.t("admin-design-example-something-they-may-worry")),
        ],
        { base: columns(16, 1.5) },
      ),
    ],
    { anchor: "why" },
  );

export const picture_and_words: MakeSection = (m) =>
  m.section(
    [
      m.picture("street", m.t("admin-design-example-example-picture-a-row"), { proportion: { width: 4, height: 3 } }),
      m.box(
        [
          m.over(m.t("admin-design-example-how-it-began")),
          m.heading(m.t("admin-design-example-a-piece-of-your"), 2),
          m.text(m.t("admin-design-example-tell-in-a-few")),
          m.text(m.t("admin-design-example-then-say-what-has")),
          m.dressed(
            {
              kind: "icon_list",
              id: m.id(),
              items: [m.t("admin-design-example-something-you-are-known"), m.t("admin-design-example-something-you-never-do"), m.t("admin-design-example-something-people-thank-you")].map((text) => ({ id: m.id(), icon: { name: "check" }, text: [{ text }] })),
            },
            { base: { gap: [rem(0.5)] }, areas: { icon: { text_colour: token("link") } } },
          ),
        ],
        { base: column(1) },
      ),
    ],
    { tone: "surface", inner: beside() },
  );

/** Words, not a counter: a counter would have to begin with a number, which would look like a fact. */
const number = (m: Maker, label: string): DesignedPart =>
  m.box([m.text(m.number(), { ...display(2.5, 3.5), text_colour: token("link") }), m.text(label, { text_colour: token("muted") })], { base: column(0.25, { text_align: "centre", padding: [NONE, rem(1)] }) });

export const numbers: MakeSection = (m) =>
  m.section([m.heading(m.t("admin-design-example-what-you-can-put"), 2, { text_align: "centre" }), m.box([number(m, m.t("admin-design-example-years-or-what-you")), number(m, m.t("admin-design-example-customers-visits-or-loaves")), number(m, m.t("admin-design-example-people-places-or-days"))], { base: columns(12) })], { wide: 60 });

const said = (m: Maker, words: string, who: string): DesignedPart =>
  m.dressed(
    { kind: "quote", id: m.id(), text: [{ text: words }], citation: who },
    { base: { padding: [fluid(1.25, 2)], margin: [NONE], radius: [{ size: "l" }], ...plain("background"), border_width: [HAIR], ...line }, areas: { source: { type: "small", text_colour: token("muted"), margin: [rem(1), NONE, NONE, NONE] } } },
  );

export const what_others_say: MakeSection = (m) =>
  m.section(
    [
      m.opening(m.t("admin-design-example-what-others-say-about"), m.t("admin-design-example-ask-three-people-you"), { centred: true }),
      m.box([said(m, m.claim("admin-design-example-put-here-what-someone"), m.t("admin-design-example-name-and-what-you")), said(m, m.claim("admin-design-example-a-short-one-is"), m.t("admin-design-example-name-and-where-they")), said(m, m.claim("admin-design-example-the-best-say-what"), m.t("admin-design-example-name-and-their-work"))], { base: columns(17, 1.5) }),
    ],
    { tone: "surface" },
  );

export const call_in_colour: MakeSection = (m) => call(m);

export function call(m: Maker, link?: LinkChoice, anchor?: string): DesignedPart {
  return m.section(
    [
      m.box([m.heading(m.t("admin-design-example-ask-for-the-one"), 2, { font_size: fluid(1.75, 2.5) }), m.text(m.claim("admin-design-example-say-what-happens-next"))], { base: column(0.75, { max_width: rem(38) }) }),
      m.button(m.t("admin-design-example-say-it-in-two"), { link, base: { ...plain("accent_text"), text_colour: token("accent"), border_colour: token("accent_text") } }),
    ],
    { tone: "accent", inner: { layout: "row", wrap: "yes", spread: "between", align: "centre", gap: [rem(1.5), rem(3)] }, base: { text_colour: token("accent_text") }, ...(anchor === undefined ? {} : { anchor }) },
  );
}

const belief = (m: Maker, at: string, title: string, words: string): DesignedPart =>
  m.box([m.text(at, { type: "subtitle", text_colour: token("link") }), m.heading(title, 3, { font_size: rem(1.25) }), m.text(words, { text_colour: token("muted") })], { base: column(0.5, { padding: [rem(1.25), NONE, NONE, NONE], border_width: [{ length: 2000, unit: "px" }, NONE, NONE, NONE], ...line }) });

export const what_you_believe: MakeSection = (m) =>
  m.section([m.opening(m.t("admin-design-example-what-you-hold-on"), null), m.box([belief(m, "1", m.t("admin-design-example-a-thing-you-care"), m.t("admin-design-example-and-how-someone-notices")), belief(m, "2", m.t("admin-design-example-a-second-one"), m.t("admin-design-example-an-example-is-worth")), belief(m, "3", m.t("admin-design-example-a-third-no-more"), m.t("admin-design-example-people-remember-three-things"))], { base: columns(15, 2.5) })]);

export const wide_picture_and_words: MakeSection = (m) =>
  m.section(
    [
      m.picture("hills", m.t("admin-design-example-example-picture-hills-in"), { proportion: { width: 21, height: 9 } }),
      m.box(
        [
          m.heading(m.t("admin-design-example-the-longer-story"), 2),
          m.box(
            [
              m.lead(m.t("admin-design-example-begin-with-the-moment"), { text_colour: token("text") }),
              m.text(m.t("admin-design-example-go-on-with-what")),
              m.text(m.t("admin-design-example-end-with-today-who")),
            ],
            { base: column(1) },
          ),
        ],
        { base: { ...columns(18, 3), align: "start" } },
      ),
    ],
    { inner: column(3) },
  );

export const person = (m: Maker, picture: "person-one" | "person-two" | "person-three", name: string, does: string): DesignedPart =>
  m.box([m.picture(picture, m.t("admin-design-example-example-picture-a-drawn"), { proportion: { width: 1, height: 1 }, radius: [{ size: "round" }] }, { width: rem(11), margin: [NONE, { auto: true }] }), m.heading(name, 3, { font_size: rem(1.25), margin: [rem(0.75), NONE, NONE, NONE] }), m.text(does, { text_colour: token("muted") })], { base: column(0.25, { text_align: "centre" }) });

export const people: MakeSection = (m) =>
  m.section([m.opening(m.ready("admin-design-example-the-people-behind-it"), m.t("admin-design-example-a-face-and-a"), { centred: true }), m.box([person(m, "person-one", m.t("admin-design-example-first-name"), m.t("admin-design-example-what-they-do-and")), person(m, "person-two", m.t("admin-design-example-second-name"), m.t("admin-design-example-what-they-do-and-since")), person(m, "person-three", m.t("admin-design-example-third-name"), m.t("admin-design-example-what-they-do-when"))], { base: columns(14) })], { tone: "surface", wide: 60 });

export const one_large_quote: MakeSection = (m) =>
  m.section(
    [
      m.dressed(
        { kind: "quote", id: m.id(), text: [{ text: m.claim("admin-design-example-a-sentence-that-sums") }], citation: m.t("admin-design-example-who-said-it") },
        { base: { ...display(1.5, 2.25), line_height: 1300, text_wrap: "balanced" }, areas: { source: { type: "small", text_colour: token("muted"), margin: [rem(1.5), NONE, NONE, NONE] } } },
      ),
    ],
    { wide: 52 },
  );

const service = (m: Maker, icon: string, title: string, words: string): DesignedPart =>
  m.box([m.icon(icon, { ...plain("surface"), text_colour: token("link") }), m.box([m.heading(title, 3, { font_size: rem(1.25) }), m.text(words, { text_colour: token("muted") })], { base: column(0.25, { grow: 1, basis: { length: 0, unit: "px" } }) })], { base: { layout: "row", gap: [rem(1)], align: "start" } });

export const what_you_offer: MakeSection = (m) =>
  m.section([
    m.opening(m.t("admin-design-example-what-you-offer"), m.t("admin-design-example-use-the-words-your")),
    m.box(
      [
        service(m, "star", m.t("admin-design-example-the-one-most-people"), m.t("admin-design-example-what-it-is-for")),
        service(m, "home", m.t("admin-design-example-one-that-you-do"), m.t("admin-design-example-say-how-far-you")),
        service(m, "calendar", m.t("admin-design-example-one-that-comes-back"), m.t("admin-design-example-what-is-done-each")),
        service(m, "chat", m.t("admin-design-example-advice-before-anything-else"), m.claim("admin-design-example-how-a-first-talk")),
      ],
      { base: columns(26, 2.5) },
    ),
  ]);

const plan = (m: Maker, name: string, words: string, holds: readonly string[], link: LinkChoice | undefined, best = false): DesignedPart =>
  m.card(
    [
      m.heading(name, 3, { font_size: rem(1.25) }),
      m.text([{ text: m.number(), marks: ["strong"] }, { text: ` ${m.t("admin-design-example-what-the-price-is-for")}` }], { font_size: rem(1.125) }),
      m.text(words, { text_colour: token("muted") }),
      m.dressed({ kind: "icon_list", id: m.id(), items: holds.map((text) => ({ id: m.id(), icon: { name: "check" }, text: [{ text }] })) }, { base: { gap: [rem(0.5)], grow: 1, lines: "start" }, areas: { icon: { text_colour: token("link") } } }),
      m.button(m.ready("admin-design-example-choose-this-one"), { link, quiet: !best, base: { text_align: "centre", width: FULL } }),
    ],
    { ...plain("background"), gap: [rem(1)], border_width: [{ length: best ? 2000 : 1000, unit: "px" }], border_style: "solid", border_colour: best ? token("accent") : token("text", 180), ...(best ? { shadow: [{ size: "l" }] } : {}) },
  );

/** `link`: where someone goes who chooses one. */
export const prices = (m: Maker, link?: LinkChoice): DesignedPart =>
  m.section(
    [
      m.opening(m.ready("admin-design-example-what-it-costs"), m.t("admin-design-example-three-choices-are-easier"), { centred: true }),
      m.box(
        [
          plan(m, m.t("admin-design-example-the-small-one"), m.t("admin-design-example-for-someone-who-tries"), [m.t("admin-design-example-the-first-thing-in"), m.t("admin-design-example-the-second-thing-in")], link),
          plan(m, m.t("admin-design-example-the-usual-one"), m.t("admin-design-example-what-you-would-advise"), [m.t("admin-design-example-all-of-the-small"), m.t("admin-design-example-what-makes-it-worth"), m.t("admin-design-example-and-one-thing-on")], link, true),
          plan(m, m.t("admin-design-example-the-large-one"), m.t("admin-design-example-for-those-who-want"), [m.t("admin-design-example-all-of-the-usual"), m.t("admin-design-example-what-only-you-can"), m.t("admin-design-example-a-person-to-call")], link),
        ],
        { base: { ...columns(16, 1.5), align: "stretch" } },
      ),
    ],
    { tone: "surface", anchor: "prices" },
  );

export const three_prices: MakeSection = (m) => prices(m);

const step = (m: Maker, at: string, title: string, words: string): DesignedPart =>
  m.box([m.text(at, { width: rem(2.5), height: rem(2.5), line_height: 2500, text_align: "centre", font_weight: 700, radius: [{ size: "round" }], ...plain("accent"), text_colour: token("accent_text") }), m.heading(title, 3, { font_size: rem(1.25) }), m.text(words, { text_colour: token("muted") })], { base: column(0.5) });

export const three_steps: MakeSection = (m) =>
  m.section([m.opening(m.ready("admin-design-example-how-it-goes"), m.t("admin-design-example-what-happens-after-someone")), m.box([step(m, "1", m.t("admin-design-example-you-talk"), m.claim("admin-design-example-by-phone-or-at")), step(m, "2", m.t("admin-design-example-you-agree"), m.claim("admin-design-example-one-page-with-the")), step(m, "3", m.t("admin-design-example-it-is-done"), m.t("admin-design-example-and-what-you-do"))], { base: columns(15, 2.5) })]);

export const question = (m: Maker, title: string, answer: string, open = false) => ({ id: m.id(), title, ...(open ? { open: true } : {}), parts: [m.text(answer)] });

export const questions: MakeSection = (m) =>
  m.section(
    [
      m.opening(m.ready("admin-design-example-what-people-ask-first"), m.t("admin-design-example-write-down-the-questions")),
      m.dressed(
        {
          kind: "accordion",
          id: m.id(),
          level: 3,
          questions: true,
          items: [
            question(m, m.ready("admin-design-example-how-soon-can-you"), m.t("admin-design-example-give-a-real-time"), true),
            question(m, m.ready("admin-design-example-what-if-i-change"), m.t("admin-design-example-say-until-when-it")),
            question(m, m.ready("admin-design-example-how-can-i-pay"), m.t("admin-design-example-name-every-way-you")),
          ],
        },
        {},
      ),
    ],
    { inner: { ...columns(20, 3), align: "start" } },
  );
