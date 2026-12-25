/** The ready-made pages, put together from the sections. Each has its own main title, so the page's is hidden. */
import { messageId } from "../../lib/messages";
import type { PageDesign } from "../../types/design";
import { joined, type Starter } from "./make";
import * as places from "./places";
import * as sections from "./sections";
import * as writing from "./writing";

const PAGE: PageDesign = { frame: "full_width", hide_title: true };
const group = messageId("admin-design-starters-pages");

export const PAGES: readonly Starter[] = [
  {
    name: "home",
    title: messageId("admin-design-starter-home"),
    group,
    page: PAGE,
    pictures: ["table", "street"],
    make: (m) => joined(m, [sections.opening(m, { anchor: "contact" }, { anchor: "why" }), sections.three_reasons(m), sections.picture_and_words(m), sections.numbers(m), sections.what_others_say(m), sections.call(m, undefined, "contact")]),
  },
  {
    name: "about",
    title: messageId("admin-design-starter-about"),
    group,
    page: PAGE,
    pictures: ["hills", "person-one", "person-two", "person-three"],
    make: (m) => joined(m, [sections.title_in_the_middle(m), sections.wide_picture_and_words(m), sections.people(m), sections.what_you_believe(m), sections.one_large_quote(m), sections.call(m)]),
  },
  {
    name: "services",
    title: messageId("admin-design-starter-services"),
    group,
    page: PAGE,
    pictures: ["leaves"],
    make: (m) => joined(m, [sections.offer_first(m), sections.what_you_offer(m), sections.prices(m, { anchor: "contact" }), sections.three_steps(m), sections.questions(m), sections.call(m, undefined, "contact")]),
  },
  {
    name: "contact",
    title: messageId("admin-design-starter-contact"),
    group,
    page: PAGE,
    pictures: ["street"],
    make: (m) => joined(m, [sections.titled(m, m.ready("admin-design-example-contact"), m.ready("admin-design-example-talk-to-us"), m.t("admin-design-example-say-what-people-may")), places.ways_to_reach_us(m), places.way_there_and_hours(m), sections.questions(m)]),
  },
  {
    name: "article",
    title: messageId("admin-design-starter-article"),
    group,
    page: { ...PAGE, reading_bar: true },
    pictures: ["hills", "person-one"],
    make: (m) => joined(m, [writing.article_opening(m), writing.long_read(m), writing.who_wrote_it(m)]),
  },
  {
    name: "landing",
    title: messageId("admin-design-starter-landing"),
    group,
    page: PAGE,
    pictures: ["table"],
    make: (m) => joined(m, [writing.one_offer(m, { anchor: "contact" }), sections.three_reasons(m), writing.is_it_for_you(m), sections.three_steps(m), sections.one_large_quote(m), sections.questions(m), sections.call(m, undefined, "contact")]),
  },
  {
    name: "soon",
    title: messageId("admin-design-starter-soon"),
    group,
    page: { ...PAGE, frame: "blank" },
    pictures: ["lights"],
    make: (m) => joined(m, [places.opening_soon(m)]),
  },
  {
    name: "portfolio",
    title: messageId("admin-design-starter-portfolio"),
    group,
    page: PAGE,
    pictures: ["stones", "street", "leaves", "hills", "table"],
    make: (m) => joined(m, [sections.titled(m, m.ready("admin-design-example-our-work"), m.t("admin-design-example-say-what-kind-of"), m.t("admin-design-example-two-sentences-on-what")), writing.selected_work(m), writing.one_piece_of_work(m), sections.one_large_quote(m), sections.call(m)]),
  },
  {
    name: "event",
    title: messageId("admin-design-starter-event"),
    group,
    page: PAGE,
    pictures: ["lights", "person-one", "person-two", "person-three"],
    make: (m) => joined(m, [places.event_opening(m, { anchor: "contact" }), places.when_and_where(m), places.programme(m), places.guests(m), sections.call(m, undefined, "contact")]),
  },
  {
    name: "questions",
    title: messageId("admin-design-starter-questions"),
    group,
    page: PAGE,
    pictures: [],
    make: (m) => joined(m, [sections.titled(m, m.ready("admin-design-example-questions-and-answers"), m.ready("admin-design-example-what-people-ask-us"), m.t("admin-design-example-say-how-to-use")), writing.questions_by_topic(m), places.ways_to_reach_us(m)]),
  },
];
