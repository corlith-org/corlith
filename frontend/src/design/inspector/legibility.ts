/**
 * Whether words can be read on what is behind them (WCAG 2.2, criterion 1.4.3). The part's own
 * colours come from its design, so that a state that is not drawn can be judged; what lies around
 * it from the canvas, which knows the theme. Where a picture is behind, nothing is said.
 */
import type { BackgroundLayer, Look } from "../../types/design";
import { contrast, over, parseColour, resolve, type Palette, type Rgb } from "./../controls/colours";

export interface Legibility {
  /** 1 to 21, cut to one decimal: never rounded up to what is needed. */
  ratio: number;
  needed: 3 | 4.5;
}

const WHITE: Rgb = { r: 255, g: 255, b: 255, a: 1 };

/** The colours a background may show at some place, over `under`; `null` when that is not known. */
export function groundsOf(layers: readonly BackgroundLayer[], under: readonly Rgb[], palette: Palette): Rgb[] | null {
  let grounds = [...under];
  for (const layer of layers.toReversed()) {
    if ("picture" in layer || "film" in layer || "slideshow" in layer) {
      return null;
    }
    const colours = "colour" in layer ? [layer.colour] : ("linear" in layer ? layer.linear : layer.radial).stops.map(({ colour }) => colour);
    const found = colours.map((colour) => resolve(colour, palette));
    if (found.some((one) => one === null)) {
      return null;
    }
    grounds = grounds.flatMap((ground) => found.flatMap((one) => (one === null ? [] : [over(one, ground)])));
  }
  return grounds;
}

/** What is behind `element` and all around it, as drawn. */
function drawnBehind(element: Element | null): Rgb | null {
  const layers: Rgb[] = [];
  for (let at = element; at !== null; at = at.parentElement) {
    const style = at.ownerDocument.defaultView?.getComputedStyle(at);
    if (style === undefined) {
      break;
    }
    if (style.backgroundImage !== "none" && style.backgroundImage !== "") {
      return null;
    }
    const colour = parseColour(style.backgroundColor);
    if (colour !== null && colour.a > 0) {
      layers.push(colour);
      if (colour.a >= 1) {
        break;
      }
    }
  }
  return layers.reduceRight((under, layer) => over(layer, under), WHITE);
}

/** How well the words of `element` are read with `look`, the values that hold for the chosen device and state. */
export function legibility(element: Element | null, look: Pick<Look, "text_colour" | "background" | "text_fill">, palette: Palette, pseudo?: string): Legibility | null {
  const style = element?.ownerDocument.defaultView?.getComputedStyle(element, pseudo);
  const parent = pseudo === undefined ? (element?.parentElement ?? null) : element;
  const inks = look.text_fill !== undefined ? groundsOf([look.text_fill], [WHITE], palette) : [look.text_colour === undefined ? parseColour(style?.color ?? "") : resolve(look.text_colour, palette)];
  let grounds: Rgb[] | null;
  if (look.background === undefined || look.text_fill !== undefined) {
    const behind = element === null ? null : drawnBehind(look.text_fill === undefined ? element : parent);
    grounds = behind === null ? null : [behind];
  } else {
    const around = element === null ? WHITE : drawnBehind(parent);
    const last = look.background.at(-1);
    const covers = last !== undefined && "colour" in last && (resolve(last.colour, palette)?.a ?? 0) >= 1;
    grounds = around === null && !covers ? null : groundsOf(look.background, [around ?? WHITE], palette);
  }
  if (inks === null || grounds === null || inks.some((ink) => ink === null)) {
    return null;
  }
  const ratio = Math.min(...grounds.flatMap((ground) => inks.flatMap((ink) => (ink === null ? [] : [contrast(over(ink, ground), ground)]))));
  const size = Number.parseFloat(style?.fontSize ?? "");
  const large = size >= 24 || (size >= 18.66 && Number(style?.fontWeight ?? 400) >= 700);
  return { ratio: Math.floor(ratio * 10) / 10, needed: large ? 3 : 4.5 };
}
