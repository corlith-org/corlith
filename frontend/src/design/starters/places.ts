/** The ready-made sections about where and when: how to be reached, hours, a day with a programme. Words as in `sections.ts`. */
import type { DesignedPart, LinkChoice } from "../../types/design";
import { column, columns, fluid, plain, rem, token, type MakeSection, type Maker } from "./make";
import { beside, display, FULL, HAIR, line, NONE, person } from "./sections";

const NO_TIME = "00:00";

const way = (m: Maker, icon: string, title: string, words: string, more: string): DesignedPart =>
  m.card([m.icon(icon), m.heading(title, 2, { type: "subtitle", font_size: rem(1.25) }), m.text(words, { font_size: rem(1.125) }), m.text(more, { text_colour: token("muted") })]);

/** Without a form: what works on every site. */
export const ways_to_reach_us: MakeSection = (m) =>
  m.section(
    [
      m.box(
        [
          way(m, "pin", m.ready("admin-design-example-come-by"), m.t("admin-design-example-street-and-number-town"), m.t("admin-design-example-say-which-door-and")),
          way(m, "phone", m.ready("admin-design-example-call"), m.t("admin-design-example-your-telephone-number"), m.t("admin-design-example-say-when-somebody-picks")),
          way(m, "mail", m.ready("admin-design-example-write"), m.t("admin-design-example-your-email-address"), m.claim("admin-design-example-say-how-soon-you")),
        ],
        { base: columns(16, 1.5) },
      ),
    ],
    { anchor: "contact" },
  );

const table = (m: Maker, rows: readonly (readonly string[])[]): DesignedPart =>
  m.dressed(
    { kind: "table", id: m.id(), header: true, rows: rows.map((row) => row.map((text) => [{ text }])) },
    { base: { width: FULL }, areas: { cell: { padding: [rem(0.75), rem(0.5)], border_width: [NONE, NONE, HAIR, NONE], ...line }, head: { padding: [rem(0.75), rem(0.5)], text_align: "start", type: "small", text_colour: token("muted"), background: [{ colour: token("surface") }], border_width: [NONE, NONE, HAIR, NONE], ...line } } },
  );

export const way_there_and_hours: MakeSection = (m) =>
  m.section(
    [
      m.picture("street", m.t("admin-design-example-example-picture-a-row"), { proportion: { width: 4, height: 3 } }),
      m.box(
        [
          m.heading(m.ready("admin-design-example-when-we-are-open"), 2),
          table(m, [
            [m.ready("admin-design-example-day"), m.ready("admin-design-example-open")],
            [m.ready("admin-design-example-monday-to-friday"), m.number(`${NO_TIME} – ${NO_TIME}`)],
            [m.ready("admin-design-example-saturday"), m.number(`${NO_TIME} – ${NO_TIME}`)],
            [m.ready("admin-design-example-sunday"), m.number(`${NO_TIME} – ${NO_TIME}`)],
          ]),
          m.text(m.t("admin-design-example-say-what-is-different")),
        ],
        { base: column(1.25) },
      ),
    ],
    { tone: "surface", inner: beside() },
  );

/** Names a day before anything else. */
export function event_opening(m: Maker, link?: LinkChoice): DesignedPart {
  return m.section(
    [
      m.box(
        [
          m.over(m.t("admin-design-example-the-day-the-month")),
          m.heading(m.t("admin-design-example-the-name-of-the"), m.first, display(2.5, 4)),
          m.lead(m.t("admin-design-example-say-in-one-sentence")),
          m.buttons([m.button(m.ready("admin-design-example-keep-a-place"), { link }), m.button(m.ready("admin-design-example-see-the-programme"), { quiet: true, link: { anchor: "programme" } })]),
        ],
        { base: column(1.25) },
      ),
      m.picture("lights", m.t("admin-design-example-example-picture-lamps-over"), { proportion: { width: 5, height: 4 } }),
    ],
    { inner: beside() },
  );
}

const fact = (m: Maker, icon: string, title: string, words: string, more: string): DesignedPart =>
  m.box([m.icon(icon, { ...plain("background"), text_colour: token("link") }), m.box([m.heading(title, 2, { type: "subtitle", font_size: rem(1.125) }), m.text(words), m.text(more, { text_colour: token("muted") })], { base: column(0.25, { grow: 1, basis: NONE }) })], { base: { layout: "row", gap: [rem(1)], align: "start" } });

export const when_and_where: MakeSection = (m) =>
  m.section(
    [
      m.box(
        [
          fact(m, "calendar", m.ready("admin-design-example-when"), m.t("admin-design-example-weekday-day-and-month"), m.t("admin-design-example-from-when-the-doors")),
          fact(m, "pin", m.ready("admin-design-example-where"), m.t("admin-design-example-the-house-the-street"), m.t("admin-design-example-how-to-get-there")),
          fact(m, "users", m.ready("admin-design-example-for-whom"), m.t("admin-design-example-who-will-enjoy-it"), m.t("admin-design-example-whether-children-dogs-or")),
        ],
        { base: columns(16, 2) },
      ),
    ],
    { tone: "surface", base: { padding: [fluid(2, 3), fluid(1.25, 3)] } },
  );

const hour = (m: Maker, title: string, words: string): DesignedPart =>
  m.box(
    [m.text(m.number(NO_TIME), { type: "subtitle", text_colour: token("link"), width: rem(5) }), m.box([m.heading(title, 3, { font_size: rem(1.25) }), m.text(words, { text_colour: token("muted") })], { base: column(0.25, { grow: 1, basis: rem(14) }) })],
    { base: { layout: "row", wrap: "yes", gap: [rem(0.25), rem(1.5)], align: "baseline", padding: [rem(1.25), NONE], border_width: [HAIR, NONE, NONE, NONE], ...line } },
  );

export const programme: MakeSection = (m) =>
  m.section(
    [
      m.opening(m.ready("admin-design-example-the-programme"), m.t("admin-design-example-only-what-is-certain")),
      m.box(
        [
          hour(m, m.t("admin-design-example-doors-open"), m.t("admin-design-example-say-what-there-is")),
          hour(m, m.t("admin-design-example-the-first-thing-that"), m.t("admin-design-example-name-who-does-it")),
          hour(m, m.t("admin-design-example-a-break"), m.t("admin-design-example-say-whether-there-is")),
          hour(m, m.t("admin-design-example-what-nobody-should-miss"), m.t("admin-design-example-put-the-best-where")),
        ],
        { base: { layout: "column" } },
      ),
    ],
    { anchor: "programme", wide: 60 },
  );

/** Those who speak, play or teach. */
export const guests: MakeSection = (m) =>
  m.section(
    [
      m.opening(m.ready("admin-design-example-who-you-will-meet"), m.t("admin-design-example-a-face-and-one"), { centred: true }),
      m.box([person(m, "person-one", m.t("admin-design-example-first-guest"), m.t("admin-design-example-what-they-will-talk")), person(m, "person-two", m.t("admin-design-example-second-guest"), m.t("admin-design-example-what-they-will-show")), person(m, "person-three", m.t("admin-design-example-third-guest"), m.t("admin-design-example-what-they-will-play"))], { base: columns(14) }),
    ],
    { tone: "surface", wide: 60 },
  );

/** The whole window: for a site that is not there yet. */
export const opening_soon: MakeSection = (m) => {
  const file = m.file("lights");
  return m.section(
    [
      m.card(
        [
          m.over(m.ready("admin-design-example-opening-soon")),
          m.heading(m.t("admin-design-example-say-what-is-coming"), m.first, display(2.25, 3.5)),
          m.lead(m.t("admin-design-example-one-sentence-about-what")),
          m.text(m.ready("admin-design-example-until-then-you-reach"), { font_weight: 600 }),
          m.dressed(
            {
              kind: "icon_list",
              id: m.id(),
              items: ([["pin", m.t("admin-design-example-street-and-number-town")], ["phone", m.t("admin-design-example-your-telephone-number")], ["mail", m.t("admin-design-example-your-email-address")]] as const).map(([name, text]) => ({ id: m.id(), icon: { name }, text: [{ text }] })),
            },
            { base: { gap: [rem(0.5)] }, areas: { icon: { text_colour: token("link") } } },
          ),
        ],
        { ...plain("background"), gap: [rem(1.25)], padding: [fluid(1.5, 3)], max_width: rem(40) },
      ),
    ],
    {
      tone: "surface",
      inner: { layout: "column", align: "centre" },
      base: { radius: [NONE], min_height: { length: 100_000, unit: "vh" }, layout: "column", spread: "centre", padding: [fluid(2, 6), fluid(1.25, 3)], ...(file === undefined ? {} : { background: [{ picture: { file, fit: "cover" } }, { colour: token("surface") }] }) },
    },
  );
};
