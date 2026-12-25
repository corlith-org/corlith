/** What the browser draws for a part now, for settings nobody has set: the theme's size, its colour. */
import { TABLE } from "../compile/compile";
import { typeOf } from "../controls/types";

/** The computed property that shows a property of the table best. */
function longhand(name: string, css: string | undefined, first: string | undefined): string | null {
  if (name === "background") {
    return "background-color";
  }
  if (name === "gap") {
    return "row-gap";
  }
  const written = /^([a-z-]+):\{0?\}$/.exec(css ?? first ?? "")?.[1];
  switch (written) {
    case undefined:
      return null;
    case "padding":
    case "margin":
      return `${written}-top`;
    case "inset":
      return "top";
    case "border-width":
      return "border-top-width";
    case "border-color":
      return "border-top-color";
    case "border-radius":
      return "border-top-left-radius";
    default:
      return written;
  }
}

const SHOWN = TABLE.properties.flatMap((property) => {
  const type = typeOf(property.value);
  const numeric = ["length", "number", "whole", "colour", "list"].includes(type.type) || property.name === "background";
  const css = numeric ? longhand(property.name, property.css, type.type === "list" ? type.css["1"] : undefined) : null;
  return css === null ? [] : [[property.name, css] as const];
});

export type Drawn = Readonly<Record<string, string>>;

/** `pseudo`: what of the element the look is of, when it is not all of it (`::first-letter`). */
export function drawnOf(element: Element | null, pseudo?: string): Drawn {
  const style = element?.ownerDocument.defaultView?.getComputedStyle(element, pseudo);
  // A part put out of the way while editing, or not for this screen, is drawn faintly: that is not its look.
  return style === undefined ? {} : { ...Object.fromEntries(SHOWN.map(([name, css]) => [name, name === "line_height" ? lines(style) : style.getPropertyValue(css)])), opacity: "1" };
}

/** A line's height is computed in pixels, and set in letters. */
function lines(style: CSSStyleDeclaration): string {
  const ratio = Number.parseFloat(style.lineHeight) / Number.parseFloat(style.fontSize);
  return Number.isFinite(ratio) ? String(Math.round(ratio * 100) / 100) : "";
}
