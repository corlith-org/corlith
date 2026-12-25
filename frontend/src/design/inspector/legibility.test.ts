import { afterEach, describe, expect, it } from "vitest";
import type { Look } from "../../types/design";
import { BUILT_IN, contrast, fromHsv, parseColour, toHex, toHsv, type Palette } from "../controls/colours";
import { legibility } from "./legibility";

const palette: Palette = { tokens: BUILT_IN, site: [{ name: "moss", title: "Moss", colour: { hex: "#2f6f4f" } }] };
const rgb = (text: string) => parseColour(text)!;

afterEach(() => {
  document.body.replaceChildren();
});

describe("colours", () => {
  it("are read as browsers write them", () => {
    expect(parseColour("rgb(11, 87, 208)")).toEqual({ r: 11, g: 87, b: 208, a: 1 });
    expect(parseColour("rgba(0, 0, 0, 0)")?.a).toBe(0);
    expect(toHex(rgb("color(srgb 1 0.5 0 / 0.5)"))).toBe("#ff800080");
    expect(parseColour("#fff")).toEqual(parseColour("#ffffff"));
    expect(parseColour("red")).toBeNull();
  });

  it("go to tint, strength and brightness and back", () => {
    for (const hex of ["#ff0000", "#00ff00", "#0000ff", "#ffffff", "#000000", "#ff00ff"]) {
      expect(toHex(fromHsv(toHsv(rgb(hex))))).toBe(hex);
    }
  });

  it("have the contrast WCAG gives them", () => {
    expect(contrast(rgb("#000000"), rgb("#ffffff"))).toBeCloseTo(21, 5);
    expect(contrast(rgb("#767676"), rgb("#ffffff"))).toBeCloseTo(4.54, 2);
  });
});

describe("words on what is behind them", () => {
  const drawn = () => {
    const [box, words] = [document.createElement("div"), document.createElement("p")];
    box.style.backgroundColor = "rgb(0, 0, 0)";
    words.style.color = "rgb(255, 255, 255)";
    words.style.fontSize = "16px";
    box.append(words);
    document.body.append(box);
    return { box, words };
  };
  const read = (look: Look, element: Element | null = null) => legibility(element, look, palette);

  it("are judged on the part's own background, or on what is around it", () => {
    expect(read({ text_colour: { hex: "#777777" }, background: [{ colour: { hex: "#ffffff" } }] })).toEqual({ ratio: 4.4, needed: 4.5 });
    const { words } = drawn();
    expect(read({}, words)?.ratio).toBe(21);
    expect(read({ text_colour: { token: "text" } }, words)?.ratio).toBeLessThan(2);
    // Half through: mixed with what is behind.
    expect(read({ text_colour: { hex: "#ffffff80" } }, words)?.ratio).toBeLessThan(6);
  });

  it("are judged where a gradient is worst, and large ones less strictly", () => {
    const { words } = drawn();
    const linear = { angle: 0, stops: [{ colour: { hex: "#000000" }, at: 0 }, { colour: { hex: "#ffffff" }, at: 100_000 }] };
    expect(read({ background: [{ linear }] }, words)?.ratio).toBe(1);
    words.style.fontSize = "24px";
    expect(read({}, words)?.needed).toBe(3);
    // The letters show the gradient: its darkest place is lost on black.
    expect(read({ text_fill: { linear } }, words)?.ratio).toBe(1);
  });

  it("are not judged where a picture or an unknown colour is behind", () => {
    const { box, words } = drawn();
    expect(read({ background: [{ picture: { file: "x" } }] }, words)).toBeNull();
    expect(read({ background: [{ colour: { site: "gone" } }] }, words)).toBeNull();
    box.style.backgroundImage = "linear-gradient(red, blue)";
    expect(read({}, words)).toBeNull();
  });
});
