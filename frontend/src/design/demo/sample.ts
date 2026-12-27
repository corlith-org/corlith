/**
 * The page a visitor of the demo lands on, already open in the editor: a made-up evening market held
 * under strings of lights. It is made of ordinary parts, so everything on it can be changed. Every
 * layout goes by the room there is. It needs no site: its pictures are the drawings of the demo
 * (`files.ts`), and its links lead to places of the page itself.
 */
import type { Colour, DesignedComposition, DesignedPart, LinkChoice, Look } from "../../types/design";
import { column, columns, fluid, Maker, plain, rem, token, type PictureName } from "../starters/make";
import { beside, display, question } from "../starters/sections";
import { DRAWN } from "./files";

export const SAMPLE_TITLE = "Lantern Market";

/** The opening is dark in every theme, so its colours are its own. */
const WHITE: Colour = { hex: "#ffffff" };
const YELLOW: Colour = { hex: "#ffd166" };
const INK: Colour = { hex: "#1b1f24" };
const NIGHT = "#0a0f1e";
const night = (alpha: string): Colour => ({ hex: `${NIGHT}${alpha}` });
/**
 * The night that lies over the picture: clear over the lights at the top, thick where the words are.
 * From there on it is enough for white words to stand out from a white bulb.
 */
const DUSK: Look = { background: [{ linear: { angle: 180_000, stops: [{ colour: night("00"), at: 0 }, { colour: night("33"), at: 26_000 }, { colour: night("a8"), at: 44_000 }, { colour: night("f2"), at: 100_000 }] } }] };
/** Titles as large as the evening. */
const LARGE: Look = { font_size: fluid(2.25, 3.5), line_height: 1100 };
const NONE = { length: 0, unit: "px" } as const;

/** `part`, called `name` in the structure list. */
function named(m: Maker, part: DesignedPart, name: string): DesignedPart {
  m.looks[part.id] = { ...m.looks[part.id], name };
  return part;
}

/** A large button of the opening: filled with yellow, or an outline in white. */
function lit(m: Maker, words: string, link: LinkChoice, filled: boolean): DesignedPart {
  const clear: Colour = { hex: "#ffffff00" };
  const base: Look = {
    padding: [rem(0.875), rem(1.75)],
    radius: [{ size: "m" }],
    font_size: rem(1.125),
    font_weight: 700,
    border_style: "solid",
    border_width: [{ length: 2000, unit: "px" }],
    border_colour: filled ? YELLOW : WHITE,
    text_colour: filled ? INK : WHITE,
    background: [{ colour: filled ? YELLOW : clear }],
  };
  const hover: Look = filled ? { shadow: [{ size: "l" }] } : { background: [{ colour: { hex: "#ffffff29" } }] };
  return m.dressed({ kind: "button", id: m.id(), text: words, link }, { base, hover });
}

function opening(m: Maker): DesignedPart {
  const picture = m.file("lights");
  const section = m.section(
    [
      m.heading("Friday night, under the lights", 1, { ...display(3.25, 7.5), line_height: 1000, max_width: rem(56), text_colour: WHITE }),
      m.lead("Hot food, live music and stalls full of handmade things, all in one bright yard.", { text_colour: WHITE, font_size: fluid(1.25, 1.75), max_width: rem(40) }),
      m.box([lit(m, "See what is on", { anchor: "whats-on" }, true), lit(m, "How to find us", { anchor: "find-us" }, false)], { base: { layout: "row", wrap: "yes", gap: [rem(1)], margin: [rem(0.5), NONE, NONE, NONE] } }),
    ],
    {
      tone: null,
      // The words keep to the foot of the picture, so that the lights hang over them. The dusk is this box's: a part's own colours are drawn under its picture.
      inner: column(1.5, { ...DUSK, spread: "end", align: "start", min_height: { length: 86_000, unit: "vh" }, max_width: { length: 100_000, unit: "%" }, padding: [fluid(8, 12), fluid(1.25, 5), fluid(2.5, 5), fluid(1.25, 5)] }),
      base: {
        padding: [NONE],
        background: [...(picture === undefined ? [] : [{ picture: { file: picture, fit: "cover" as const, x: 50_000, y: 0 } }]), { colour: { hex: NIGHT } }],
        text_colour: WHITE,
      },
    },
  );
  return named(m, section, "Opening");
}

/** One of the three things that are on. */
function draw(m: Maker, icon: string, title: string, words: string): DesignedPart {
  return m.card([m.icon(icon), m.heading(title, 3, { font_size: rem(1.375) }), m.text(words, { text_colour: token("muted") })]);
}

function whatIsOn(m: Maker): DesignedPart {
  const section = m.section(
    [
      m.heading("What is on", 2, { ...LARGE, text_align: "centre" }),
      m.box(
        [
          draw(m, "sun", "Food", "Dumplings, flatbreads, slow stews and warm cakes. Come with an appetite and share a table."),
          draw(m, "bell", "Music", "A small stage by the long tables. Fiddles, drums and voices play while you eat."),
          draw(m, "gift", "Makers", "Candles, prints, pots and knitted hats, sold by the people who made them."),
        ],
        { base: columns(16, 1.5) },
      ),
    ],
    { anchor: "whats-on" },
  );
  return named(m, section, "What is on");
}

function findUs(m: Maker): DesignedPart {
  const directions: readonly (readonly [string, string])[] = [
    ["home", "The old yard behind the clock tower, through the green gate."],
    ["clock", "Every Friday, from early evening until the lanterns go out."],
    ["check", "Level ground all the way, with benches and room for pushchairs."],
    ["heart", "Well-behaved dogs are welcome."],
  ];
  const section = m.section(
    [
      m.picture("street", "A drawing of a row of tall houses with shop awnings and a tree", { proportion: { width: 4, height: 3 } }),
      m.box(
        [
          m.heading("How to find us", 2, LARGE),
          m.text("Follow the smell of fresh bread and the glow over the rooftops."),
          m.dressed(
            { kind: "icon_list", id: m.id(), items: directions.map(([icon, words]) => ({ id: m.id(), icon: { name: icon }, text: [{ text: words }] })) },
            { base: { gap: [rem(0.75)] }, areas: { icon: { text_colour: token("link") } } },
          ),
        ],
        { base: column(1) },
      ),
    ],
    { tone: "surface", inner: beside(), anchor: "find-us" },
  );
  return named(m, section, "How to find us");
}

/** A round drawing of somebody, with what they cook. */
function cook(m: Maker, picture: PictureName, alt: string, who: string, does: string): DesignedPart {
  return m.box(
    [
      m.picture(picture, alt, { proportion: { width: 1, height: 1 }, radius: [{ size: "round" }] }, { width: rem(11), margin: [NONE, { auto: true }] }),
      m.heading(who, 3, { font_size: rem(1.25), margin: [rem(0.75), NONE, NONE, NONE] }),
      m.text(does, { text_colour: token("muted") }),
    ],
    { base: column(0.25, { text_align: "centre" }) },
  );
}

function cooks(m: Maker): DesignedPart {
  const section = m.section(
    [
      m.heading("Who is cooking", 2, { ...LARGE, text_align: "centre" }),
      m.box(
        [
          cook(m, "person-one", "A drawing of the person who makes the dumplings", "Mina", "Dumplings. Folds every one by hand and steams them while you wait."),
          cook(m, "person-two", "A drawing of the person who bakes the flatbreads", "Tomas", "Flatbreads. Bakes them on a hot stone and brushes them with garlic butter."),
          cook(m, "person-three", "A drawing of the person who looks after the sweet stall", "Ade", "Sweet things. Ginger cake, poached pears and very good hot chocolate."),
        ],
        { base: columns(14) },
      ),
    ],
    { wide: 60 },
  );
  return named(m, section, "Who is cooking");
}

function comeHungry(m: Maker): DesignedPart {
  const section = m.section(
    [
      m.box([m.heading("Come hungry", 2, LARGE), m.text("Bring a friend and a warm coat. We will keep the lights on.", { font_size: rem(1.125) })], { base: column(0.5, { max_width: rem(38) }) }),
      m.button("Plan your visit", { link: { anchor: "find-us" }, base: { ...plain("accent_text"), text_colour: token("accent"), border_colour: token("accent_text") } }),
    ],
    { tone: "accent", inner: { layout: "row", wrap: "yes", spread: "between", align: "centre", gap: [rem(1.5), rem(3)] }, base: { text_colour: token("accent_text") } },
  );
  return named(m, section, "Come hungry");
}

function questions(m: Maker): DesignedPart {
  const section = m.section(
    [
      m.heading("Questions", 2, LARGE),
      m.dressed(
        {
          kind: "accordion",
          id: m.id(),
          level: 3,
          questions: true,
          items: [
            question(m, "Do I need a ticket?", "No. Walk in through the gate and have a wander.", true),
            question(m, "What if it rains?", "The stalls have awnings and there is a big tent over the tables. Bring a hood all the same."),
            question(m, "Is there food without meat?", "Yes, plenty. Ask at any stall and the cooks will tell you what is in it."),
          ],
        },
        {},
      ),
    ],
    { wide: 48, inner: column(1.5), anchor: "questions" },
  );
  return named(m, section, "Questions");
}

/** A new copy each time. Ids are the same every time. */
export function samplePage(): DesignedComposition {
  let last = 0;
  const m = new Maker(() => `s${(last += 1)}`, DRAWN, (id) => id);
  const parts = [opening(m), whatIsOn(m), findUs(m), cooks(m), comeHungry(m), questions(m)];
  return { parts, design: { version: 1, page: { frame: "blank", hide_title: true }, parts: m.looks } };
}
