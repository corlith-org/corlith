/**
 * Contrast of the words on the canvas, from the colours the browser itself worked out: the
 * theme's, the site's and the page's own together, on the device that is shown (WCAG 2.2,
 * criterion 1.4.3). What lies behind words is not always known: a picture or a filter is said to be
 * one, not guessed at. Reads the frame: no global `document` or `window`.
 */
import type { Problem } from "./rules";

/** Red, green, blue and opacity, each 0 to 1. */
export type Rgba = readonly [number, number, number, number];

/** A colour as browsers write computed ones; `null` for a notation that is not read here. */
export function readColour(text: string): Rgba | null {
  const inside = /^(rgba?|color)\(([^()]*)\)$/.exec(text.trim());
  if (inside === null) {
    return text.trim() === "transparent" ? [0, 0, 0, 0] : null;
  }
  const words = (inside[2] ?? "").split(/[\s,/]+/).filter(Boolean);
  const ofSpace = inside[1] === "color";
  if (ofSpace && words.shift() !== "srgb") {
    return null;
  }
  // A share is one of the whole, which is 255 for a colour of `rgb()` and 1 for all else.
  const numbers = words.map((word, index) => (word === "none" ? 0 : word.endsWith("%") ? (Number(word.slice(0, -1)) / 100) * (ofSpace || index > 2 ? 1 : 255) : Number(word)));
  const [red, green, blue, opacity = 1] = numbers;
  if (red === undefined || green === undefined || blue === undefined || numbers.some(Number.isNaN)) {
    return null;
  }
  return ofSpace ? [red, green, blue, opacity] : [red / 255, green / 255, blue / 255, opacity];
}

/** `top` seen over `under`. */
export function over(top: Rgba, under: Rgba): Rgba {
  const opacity = top[3] + under[3] * (1 - top[3]);
  const mix = (index: 0 | 1 | 2) => (opacity === 0 ? 0 : (top[index] * top[3] + under[index] * under[3] * (1 - top[3])) / opacity);
  return [mix(0), mix(1), mix(2), opacity];
}

function brightness([red, green, blue]: Rgba): number {
  const linear = (part: number) => (part <= 0.040_45 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4);
  return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue);
}

export function ratio(a: Rgba, b: Rgba): number {
  const [one, other] = [brightness(a), brightness(b)];
  return (Math.max(one, other) + 0.05) / (Math.min(one, other) + 0.05);
}

/** The colours of a gradient, as computed styles write them. */
function stopsOf(image: string): Rgba[] | null {
  if (!/^(?:linear|radial)-gradient\(/.test(image) || image.includes("url(")) {
    return null;
  }
  const colours = (image.match(/(?:rgba?|color)\([^()]*\)|\btransparent\b/g) ?? []).map(readColour);
  return colours.length === 0 || colours.includes(null) ? null : (colours as Rgba[]);
}

/** What may lie behind `element`: one colour, or the ends of a gradient; `null` when it cannot be told. */
function groundOf(element: Element, view: Window): Rgba[] | null {
  /** From the front to the back. */
  const layers: Rgba[][] = [];
  for (let at: Element | null = element; at !== null; at = at.parentElement) {
    const style = view.getComputedStyle(at);
    if ([...at.children].some((child) => child.classList.contains("part-behind"))) {
      return null;
    }
    // Words over a picture, or changed in colour by a filter or a blend.
    if ((style.filter !== "" && style.filter !== "none") || (style.mixBlendMode !== "" && style.mixBlendMode !== "normal")) {
      return null;
    }
    if (style.backgroundImage !== "" && style.backgroundImage !== "none") {
      const stops = stopsOf(style.backgroundImage);
      if (stops === null) {
        return null;
      }
      layers.push(stops);
    }
    const colour = readColour(style.backgroundColor);
    if (colour === null) {
      return null;
    }
    layers.push([colour]);
    if (layers.at(-1)?.every(([, , , opacity]) => opacity === 1) === true || layers.at(-2)?.every(([, , , opacity]) => opacity === 1) === true) {
      break;
    }
    if (style.position === "absolute" || style.position === "fixed") {
      // It may lie over anything.
      return null;
    }
  }
  return layers.reverse().reduce<Rgba[]>((under, layer) => layer.flatMap((top) => under.map((ground) => over(top, ground))), [[1, 1, 1, 1]]).slice(0, 64);
}

/** The opacity of all that is around `element` together, itself included. */
function opacityOf(element: Element, view: Window): number {
  let opacity = 1;
  for (let at: Element | null = element; at !== null; at = at.parentElement) {
    const own = Number.parseFloat(view.getComputedStyle(at).opacity);
    opacity *= Number.isNaN(own) ? 1 : own;
  }
  return opacity;
}

/** The elements of part `id` that have words of their own, without those of the parts inside it. */
function wordsIn(part: Element): Element[] {
  const out: Element[] = [];
  const visit = (element: Element) => {
    if (element !== part && element.hasAttribute("data-part")) {
      return;
    }
    if (element.closest("[data-canvas-control], [data-empty], .composer__marks") !== null) {
      return;
    }
    if ([...element.childNodes].some((node) => node.nodeType === 3 && node.textContent?.trim() !== "")) {
      out.push(element);
    }
    for (const child of element.children) {
      visit(child);
    }
  };
  visit(part);
  return out;
}

/** The words of the page that are hard to read, by part: the worst of each. `passed` are parts drawn faintly while editing. */
export function contrastProblems(root: Element, passed: (id: string) => boolean = () => false): Problem[] {
  const view = root.ownerDocument.defaultView;
  if (view === null) {
    return [];
  }
  return [...root.querySelectorAll("[data-part]")].flatMap((part): Problem[] => {
    const id = String(part.getAttribute("data-part"));
    if (passed(id)) {
      return [];
    }
    let worst: { ratio: number; needed: number } | null = null;
    let unknown = false;
    for (const element of wordsIn(part)) {
      const style = view.getComputedStyle(element);
      const colour = readColour(style.color);
      const ground = groundOf(element, view);
      if (colour === null || ground === null) {
        unknown = true;
        continue;
      }
      const size = Number.parseFloat(style.fontSize);
      const needed = size >= 24 || (size >= 18.66 && Number.parseInt(style.fontWeight, 10) >= 700) ? 3 : 4.5;
      const opacity = opacityOf(element, view);
      const seen = Math.min(...ground.map((under) => ratio(over([colour[0], colour[1], colour[2], colour[3] * opacity], under), under)));
      if (seen < needed && (worst === null || seen / needed < worst.ratio / worst.needed)) {
        worst = { ratio: seen, needed };
      }
    }
    if (worst !== null) {
      // Rounded down: 4.49 is not 4.5.
      return [{ rule: "contrast", part: id, args: { ratio: Math.floor(worst.ratio * 10) / 10, needed: worst.needed } }];
    }
    return unknown ? [{ rule: "contrast_unknown", part: id }] : [];
  });
}
