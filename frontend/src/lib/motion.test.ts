import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { TABLE } from "../design/compile/compile";
import { drawClass, motionClass, scrollClass } from "./motion";

const sheet = readFileSync("src/styles/motion.css", "utf8");
const classes = (name: string, more: object = {}) => motionClass({ name, when: "load", ...more }).split(" ");

describe("motionClass", () => {
  it("has a rule for every movement of the table, and its keyframes", () => {
    expect(TABLE.drawings.motions).toHaveLength(16);
    for (const name of TABLE.drawings.motions ?? []) {
      const [, own] = classes(name);
      expect(sheet).toContain(`.${own} {`);
      expect(sheet).toContain(`@keyframes ${own} {`);
    }
  });

  it("writes times as classes the stylesheet has, to the nearest step", () => {
    expect(classes("rise")).toEqual(["motion", "motion-rise", "motion--load", "motion-time-6"]);
    expect(classes("rise", { time: 1249, delay: 10_000, each: 1230 })).toEqual(["motion", "motion-rise", "motion--load", "motion-time-10", "motion-time-2", "motion-delay-100", "motion--each", "motion-each-20", "motion-each-5"]);
    // Parts that follow one another faster than can be seen still follow.
    expect(classes("rise", { time: 0, each: 3 })).toEqual(["motion", "motion-rise", "motion--load", "motion--each", "motion-each-1"]);
    expect(classes("rise", { each: 0 })).not.toContain("motion--each");
    for (let time = 0; time <= 10_000; time += 100) {
      for (const name of classes("rise", { time, delay: time, each: time / 5 })) {
        expect(sheet).toContain(`.${name}`);
      }
    }
  });

  it("leaves to the stylesheet what it can do alone, and the rest to the script", () => {
    expect(classes("rise", { when: "seen" })).toContain("motion--scripted");
    const phone = classes("rise", { not_on: [{ max: 767 }, { min: 1025 }] });
    expect(phone).toContain("motion--load");
    expect(phone).toEqual(expect.arrayContaining(["motion-not--767", "motion-not-1025-"]));
    for (const name of ["-767", "768-1024", "1025-"]) {
      expect(sheet).toContain(`.motion-not-${name} {`);
    }
    expect(classes("rise", { not_on: [{ min: 600, max: 900 }] })).toEqual(expect.arrayContaining(["motion--scripted", "motion-not-600-900"]));
  });
});

describe("scrollClass", () => {
  it("has a rule for every movement of the table, and its keyframes", () => {
    for (const [use, names] of [["follows", TABLE.drawings.follows], ["leaves", TABLE.drawings.leaves]] as const) {
      expect(names?.length).toBeGreaterThan(2);
      for (const name of names ?? []) {
        const [, own = ""] = scrollClass({ [use]: name }).split(" ");
        expect(sheet).toContain(`.${own} {`);
        expect(sheet).toContain(`@keyframes ${own.replace("scrolls--", use === "follows" ? "follows-" : "")} {`);
      }
    }
  });

  it("says how much, and leaves unusual screens to the script", () => {
    expect(scrollClass({ follows: "to_start", leaves: "blur", strength: 1, not_on: [{ max: 767 }] })).toBe("scrolls scrolls--to-start scrolls--leaves-blur scrolls--by-1 scrolls-not--767");
    expect(scrollClass({ leaves: "fade", not_on: [{ max: 500 }] })).toBe("scrolls scrolls--leaves-fade scrolls--scripted scrolls-not--500");
    for (const name of [".scrolls--by-1", ".scrolls--by-3", ".scrolls-not--767", ".scrolls-not-768-1024", ".scrolls-not-1025-", ".scrolls--still"]) {
      expect(sheet).toContain(`${name} {`);
    }
  });
});

it("a drawing has its start, its time and its tint", () => {
  expect(drawClass({ when: "load" })).toBe("draws draws--load motion-time-10 motion-time-5");
  expect(drawClass({ when: "seen", time: 100, again: true, filled: "after" })).toBe("draws draws--seen motion-time-1 draws--again draws--filled-after");
  // The reader's own pace, however often.
  expect(drawClass({ when: "scroll", time: 100, again: true })).toBe("draws draws--scroll");
});
