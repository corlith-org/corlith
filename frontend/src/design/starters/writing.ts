/** The ready-made sections for reading and showing: an article, one offer told at length, work that was done. Words as in `sections.ts`. */
import type { DesignedPart, LinkChoice } from "../../types/design";
import { column, columns, fluid, rem, token, type MakeSection, type Maker, type PictureName } from "./make";
import { beside, display, HAIR, line, NONE, question } from "./sections";

export const article_opening: MakeSection = (m) =>
  m.section(
    [
      m.over(m.t("admin-design-example-what-it-is-about")),
      m.heading(m.t("admin-design-example-a-title-that-makes"), m.first, display(2.25, 3.5)),
      m.lead(m.t("admin-design-example-two-sentences-that-say")),
      m.box(
        [
          m.picture("person-one", m.t("admin-design-example-example-picture-a-drawn"), { proportion: { width: 1, height: 1 }, radius: [{ size: "round" }] }, { width: rem(3), margin: [NONE] }),
          m.box([m.text(m.t("admin-design-example-who-wrote-it"), { font_weight: 600 }), m.text(m.t("admin-design-example-the-day-it-appeared"), { type: "small", text_colour: token("muted") })], { base: column(0) }),
        ],
        { base: { layout: "row", gap: [rem(0.75)], align: "centre" } },
      ),
    ],
    { wide: 46, inner: column(1.25), element: "header" },
  );

/** A column as wide as reads well. */
export const long_read: MakeSection = (m) =>
  m.section(
    [
      m.picture("hills", m.t("admin-design-example-example-picture-hills-in"), { proportion: { width: 16, height: 9 } }, { margin: [NONE, NONE, rem(1), NONE] }),
      m.text(m.t("admin-design-example-begin-where-it-becomes"), { font_size: fluid(1.125, 1.25) }),
      m.text(m.t("admin-design-example-one-thought-for-each")),
      m.heading(m.t("admin-design-example-a-heading-that-says"), 2, { font_size: fluid(1.5, 1.75), margin: [rem(1), NONE, NONE, NONE] }),
      m.text(m.t("admin-design-example-many-readers-only-read")),
      m.dressed(
        { kind: "quote", id: m.id(), text: [{ text: m.claim("admin-design-example-a-sentence-from-the") }] },
        { base: { ...display(1.375, 1.75), line_height: 1350, margin: [rem(1), NONE] } },
      ),
      m.text(m.t("admin-design-example-go-on-with-an")),
      m.heading(m.t("admin-design-example-what-to-take-along"), 2, { font_size: fluid(1.5, 1.75), margin: [rem(1), NONE, NONE, NONE] }),
      m.dressed({ kind: "list", id: m.id(), ordered: false, items: [m.t("admin-design-example-the-first-thing-to"), m.t("admin-design-example-the-second-if-there"), m.t("admin-design-example-what-to-do-next")].map((text) => [{ text }]) }),
      m.text(m.t("admin-design-example-end-when-all-is")),
    ],
    { wide: 46, inner: column(1.25), element: "article" },
  );

export const who_wrote_it: MakeSection = (m) =>
  m.section(
    [
      m.card(
        [
          m.picture("person-one", m.t("admin-design-example-example-picture-a-drawn"), { proportion: { width: 1, height: 1 }, radius: [{ size: "round" }] }, { width: rem(6), margin: [NONE] }),
          m.box([m.heading(m.t("admin-design-example-the-name-of-the-author"), 2, { type: "subtitle", font_size: rem(1.25) }), m.text(m.t("admin-design-example-what-they-know-about"), { text_colour: token("muted") })], { base: column(0.25, { grow: 1, basis: rem(15) }) }),
        ],
        { layout: "row", wrap: "yes", gap: [rem(1), rem(1.5)], align: "centre" },
      ),
    ],
    { wide: 46 },
  );

/** For a page with one aim: nothing beside it. */
export function one_offer(m: Maker, link?: LinkChoice): DesignedPart {
  return m.section(
    [
      m.box(
        [m.heading(m.t("admin-design-example-what-someone-gets-said"), m.first, display(2.5, 4.25)), m.lead(m.t("admin-design-example-one-sentence-for-whom")), m.button(m.t("admin-design-example-what-they-do-now"), { link, base: { font_size: rem(1.125), padding: [rem(1), rem(2)] } }), m.text(m.claim("admin-design-example-what-it-costs-them"), { type: "small", text_colour: token("muted") })],
        { base: column(1.25, { text_align: "centre", align: "centre", max_width: rem(52), margin: [NONE, { auto: true }] }) },
      ),
      m.picture("table", m.t("admin-design-example-example-picture-a-vase"), { proportion: { width: 21, height: 9 }, shadow: [{ size: "l" }] }),
    ],
    { inner: column(3), base: { background: [{ linear: { angle: 180_000, stops: [{ colour: token("surface"), at: 0 }, { colour: token("background"), at: 100_000 }] } }] } },
  );
}

const fits = (m: Maker, icon: string, title: string, points: readonly string[], colour: "link" | "muted"): DesignedPart =>
  m.box(
    [m.heading(title, 3, { font_size: rem(1.375) }), m.dressed({ kind: "icon_list", id: m.id(), items: points.map((text) => ({ id: m.id(), icon: { name: icon }, text: [{ text }] })) }, { base: { gap: [rem(0.75)] }, areas: { icon: { text_colour: token(colour) } } })],
    { base: column(1.25, { padding: [fluid(1.25, 2)], radius: [{ size: "l" }], border_width: [HAIR], ...line }) },
  );

/** Says for whom it is not, too: those who stay believe the rest. */
export const is_it_for_you: MakeSection = (m) =>
  m.section([
    m.opening(m.ready("admin-design-example-is-it-for-you"), m.t("admin-design-example-say-it-openly-those"), { centred: true }),
    m.box(
      [
        fits(m, "check", m.ready("admin-design-example-yes-if-you"), [m.t("admin-design-example-want-what-you-do"), m.t("admin-design-example-have-the-question-you"), m.t("admin-design-example-would-rather-have-it")], "link"),
        fits(m, "cross", m.ready("admin-design-example-rather-not-if-you"), [m.t("admin-design-example-need-something-you-do"), m.t("admin-design-example-look-for-the-lowest"), m.t("admin-design-example-want-it-by-tomorrow")], "muted"),
      ],
      { base: columns(18, 1.5) },
    ),
  ]);

const work = (m: Maker, picture: PictureName, alt: string, title: string, words: string): DesignedPart =>
  m.box([m.picture(picture, alt, { proportion: { width: 4, height: 3 } }), m.heading(title, 3, { font_size: rem(1.25), margin: [rem(0.5), NONE, NONE, NONE] }), m.text(words, { text_colour: token("muted") })], { base: column(0.25) });

export const selected_work: MakeSection = (m) =>
  m.section(
    [
      m.opening(m.ready("admin-design-example-selected-work"), m.t("admin-design-example-four-good-ones-say")),
      m.box(
        [
          work(m, "stones", m.t("admin-design-example-example-picture-stones-on"), m.t("admin-design-example-the-one-you-are"), m.t("admin-design-example-for-whom-and-what")),
          work(m, "street", m.t("admin-design-example-example-picture-a-row"), m.t("admin-design-example-one-that-was-difficult"), m.t("admin-design-example-what-was-in-the")),
          work(m, "leaves", m.t("admin-design-example-example-picture-leaves"), m.t("admin-design-example-one-that-is-quite"), m.t("admin-design-example-what-you-learned-with")),
          work(m, "hills", m.t("admin-design-example-example-picture-hills-in"), m.t("admin-design-example-the-latest-one"), m.t("admin-design-example-what-you-do-today")),
        ],
        { base: columns(26, 2.5) },
      ),
    ],
    { anchor: "work" },
  );

const told = (m: Maker, title: string, words: string): DesignedPart => m.box([m.heading(title, 3, { font_size: rem(1.125) }), m.text(words, { text_colour: token("muted") })], { base: column(0.25) });

/** One piece of work from the question to the answer. */
export const one_piece_of_work: MakeSection = (m) =>
  m.section(
    [
      m.picture("table", m.t("admin-design-example-example-picture-a-vase"), { proportion: { width: 1, height: 1 } }),
      m.box([m.over(m.ready("admin-design-example-looked-at-closely")), m.heading(m.t("admin-design-example-one-piece-of-work"), 2), told(m, m.ready("admin-design-example-what-was-asked"), m.t("admin-design-example-say-it-in-the")), told(m, m.ready("admin-design-example-what-was-done"), m.t("admin-design-example-the-one-idea-that")), told(m, m.ready("admin-design-example-what-came-of-it"), m.claim("admin-design-example-something-that-can-be"))], { base: column(1.25) }),
    ],
    { tone: "surface", inner: beside() },
  );

const topic = (m: Maker, title: string, words: string, items: readonly (readonly [string, string])[]): DesignedPart =>
  m.box([m.box([m.heading(title, 2, { font_size: fluid(1.5, 1.75) }), m.text(words, { text_colour: token("muted") })], { base: column(0.5) }), m.dressed({ kind: "accordion", id: m.id(), level: 3, questions: true, items: items.map(([asked, answer]) => question(m, asked, answer)) })], { base: { ...columns(20, 2), align: "start", padding: [fluid(2, 3), NONE, NONE, NONE], border_width: [HAIR, NONE, NONE, NONE], ...line } });

export const questions_by_topic: MakeSection = (m) =>
  m.section(
    [
      topic(m, m.ready("admin-design-example-before-you-decide"), m.t("admin-design-example-what-someone-wants-to"), [
        [m.ready("admin-design-example-how-soon-can-you"), m.t("admin-design-example-give-a-real-time-also")],
        [m.ready("admin-design-example-what-does-it-cost"), m.t("admin-design-example-name-a-price-or")],
        [m.ready("admin-design-example-can-i-see-something"), m.t("admin-design-example-say-where-or-what")],
      ]),
      topic(m, m.ready("admin-design-example-changes-and-paying"), m.t("admin-design-example-what-someone-looks-for"), [
        [m.ready("admin-design-example-what-if-i-change"), m.t("admin-design-example-say-until-when-it-costs")],
        [m.ready("admin-design-example-how-can-i-pay"), m.t("admin-design-example-name-every-way-you-accept")],
        [m.ready("admin-design-example-what-if-something-is"), m.claim("admin-design-example-say-whom-to-call")],
      ]),
    ],
    { wide: 64, inner: column(2.5) },
  );
