/** The sections that can be put in by themselves, by group, in the order of the list. */
import { messageId } from "../../lib/messages";
import type { MakeSection, PictureName, Starter } from "./make";
import * as places from "./places";
import * as sections from "./sections";
import * as writing from "./writing";

const OPENINGS = messageId("admin-design-starters-openings");
const STORY = messageId("admin-design-starters-story");
const OFFER = messageId("admin-design-starters-offer");
const READING = messageId("admin-design-starters-reading");
const VISIT = messageId("admin-design-starters-visit");
const TRUST = messageId("admin-design-starters-trust");
const ACT = messageId("admin-design-starters-act");
export const SECTION_GROUPS: readonly string[] = [OPENINGS, STORY, OFFER, TRUST, VISIT, READING, ACT];

const section = (name: string, title: string, group: string, make: MakeSection, pictures: readonly PictureName[] = []): Starter => ({ name, title, group, pictures, make: (m) => [make(m)] });

export const SECTIONS: readonly Starter[] = [
  section("opening", messageId("admin-design-section-opening"), OPENINGS, (m) => sections.opening(m), ["table"]),
  section("title_in_the_middle", messageId("admin-design-section-title-in-the-middle"), OPENINGS, sections.title_in_the_middle),
  section("offer_first", messageId("admin-design-section-offer-first"), OPENINGS, sections.offer_first, ["leaves"]),
  section("one_offer", messageId("admin-design-section-one-offer"), OPENINGS, (m) => writing.one_offer(m), ["table"]),
  section("event_opening", messageId("admin-design-section-event-opening"), OPENINGS, (m) => places.event_opening(m), ["lights"]),
  section("article_opening", messageId("admin-design-section-article-opening"), OPENINGS, writing.article_opening, ["person-one"]),
  section("opening_soon", messageId("admin-design-section-opening-soon"), OPENINGS, places.opening_soon, ["lights"]),
  section("picture_and_words", messageId("admin-design-section-picture-and-words"), STORY, sections.picture_and_words, ["street"]),
  section("wide_picture_and_words", messageId("admin-design-section-wide-picture"), STORY, sections.wide_picture_and_words, ["hills"]),
  section("what_you_believe", messageId("admin-design-section-believe"), STORY, sections.what_you_believe),
  section("people", messageId("admin-design-section-people"), STORY, sections.people, ["person-one", "person-two", "person-three"]),
  section("three_reasons", messageId("admin-design-section-reasons"), OFFER, sections.three_reasons),
  section("what_you_offer", messageId("admin-design-section-offer"), OFFER, sections.what_you_offer),
  section("three_prices", messageId("admin-design-section-prices"), OFFER, sections.three_prices),
  section("three_steps", messageId("admin-design-section-steps"), OFFER, sections.three_steps),
  section("is_it_for_you", messageId("admin-design-section-is-it-for-you"), OFFER, writing.is_it_for_you),
  section("selected_work", messageId("admin-design-section-selected-work"), OFFER, writing.selected_work, ["stones", "street", "leaves", "hills"]),
  section("what_others_say", messageId("admin-design-section-others-say"), TRUST, sections.what_others_say),
  section("one_large_quote", messageId("admin-design-section-large-quote"), TRUST, sections.one_large_quote),
  section("numbers", messageId("admin-design-section-numbers"), TRUST, sections.numbers),
  section("one_piece_of_work", messageId("admin-design-section-one-piece-of-work"), TRUST, writing.one_piece_of_work, ["table"]),
  section("ways_to_reach_us", messageId("admin-design-section-ways-to-reach-us"), VISIT, places.ways_to_reach_us),
  section("way_there_and_hours", messageId("admin-design-section-way-there-and-hours"), VISIT, places.way_there_and_hours, ["street"]),
  section("when_and_where", messageId("admin-design-section-when-and-where"), VISIT, places.when_and_where),
  section("programme", messageId("admin-design-section-programme"), VISIT, places.programme),
  section("guests", messageId("admin-design-section-guests"), VISIT, places.guests, ["person-one", "person-two", "person-three"]),
  section("long_read", messageId("admin-design-section-long-read"), READING, writing.long_read, ["hills"]),
  section("who_wrote_it", messageId("admin-design-section-who-wrote-it"), READING, writing.who_wrote_it, ["person-one"]),
  section("questions", messageId("admin-design-section-questions"), ACT, sections.questions),
  section("questions_by_topic", messageId("admin-design-section-questions-by-topic"), ACT, writing.questions_by_topic),
  section("call", messageId("admin-design-section-call"), ACT, sections.call_in_colour),
];
