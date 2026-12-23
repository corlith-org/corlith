import { describe, expect, it } from "vitest";
import { likelyAddress } from "./mailAddress";

describe("the address that was probably meant", () => {
  it.each([
    ["ada@gmial.com", "ada@gmail.com"],
    ["ada@gmai.com", "ada@gmail.com"],
    ["Ada.L@HOTMIAL.com", "Ada.L@hotmail.com"],
    ["ada@example.con", "ada@example.com"],
    ["ada@gmail.com", null],
    ["ada@yahoo.fr", null],
    ["ada@example.org", null],
    ["ada@me.co", null],
    ["ada", null],
    ["@gmial.com", null],
    [`ada@${"g".repeat(5000)}.com`, null],
  ])("%s", (typed, meant) => {
    expect(likelyAddress(typed)).toBe(meant);
  });
});
