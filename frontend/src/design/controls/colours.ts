/** Colours as numbers: reading what a browser says, mixing, and how well one is read on another. */
import type { Colour, ColourToken, SiteStyles } from "../../types/design";

/** Red, green and blue from 0 to 255; `a` from 0 to 1. */
export interface Rgb {
  r: number;
  g: number;
  b: number;
  a: number;
}
/** Hue in degrees, strength and brightness from 0 to 100. */
export interface Hsv {
  h: number;
  s: number;
  v: number;
}

/** The built-in look's, for when there is no canvas to ask. */
export const BUILT_IN: Record<ColourToken, string> = { ["text"]: "#1b1f24", muted: "#4f5966", background: "#ffffff", surface: "#f5f6f8", accent: "#0b57d0", accent_text: "#ffffff", link: "#0b57d0" };
export const NO_COLOUR = "#00000000";

/** `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(…)` or `color(srgb …)`; `null` for anything else. */
export function parseColour(text: string): Rgb | null {
  const value = text.trim().toLowerCase();
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/.exec(value)?.[1];
  if (hex !== undefined) {
    const full = hex.length === 3 ? Array.from(hex, (one) => one + one).join("") : hex;
    const at = (index: number) => Number.parseInt(full.slice(index, index + 2), 16);
    return { r: at(0), g: at(2), b: at(4), a: full.length === 8 ? at(6) / 255 : 1 };
  }
  const found = /^(rgba?\(|color\(srgb )([^)]*)\)$/.exec(value);
  const numbers = (found?.[2] ?? "").split(/[\s,/]+/).filter((one) => one !== "").map((one) => (one.endsWith("%") ? Number.parseFloat(one) / 100 : Number.parseFloat(one)));
  const [r, g, b, a = 1] = numbers;
  if (r === undefined || g === undefined || b === undefined || numbers.some(Number.isNaN)) {
    return null;
  }
  const scale = found?.[1]?.startsWith("color") === true ? 255 : 1;
  return { r: r * scale, g: g * scale, b: b * scale, a };
}

const pair = (value: number) => Math.round(Math.min(255, Math.max(0, value))).toString(16).padStart(2, "0");
export function toHex({ r, g, b, a }: Rgb): string {
  return `#${pair(r)}${pair(g)}${pair(b)}${a >= 1 ? "" : pair(a * 255)}`;
}

export function toHsv({ r, g, b }: Rgb): Hsv {
  const most = Math.max(r, g, b);
  const range = most - Math.min(r, g, b);
  const h = range === 0 ? 0 : most === r ? ((g - b) / range + 6) % 6 : most === g ? (b - r) / range + 2 : (r - g) / range + 4;
  return { h: Math.round(h * 60), s: most === 0 ? 0 : Math.round((range / most) * 100), v: Math.round((most / 255) * 100) };
}

export function fromHsv({ h, s, v }: Hsv, a = 1): Rgb {
  const at = (n: number) => {
    const k = (n + h / 60) % 6;
    return (v / 100) * 255 * (1 - (s / 100) * Math.max(0, Math.min(k, 4 - k, 1)));
  };
  return { r: at(5), g: at(3), b: at(1), a };
}

/** `top` as it looks over the opaque `under`. */
export function over(top: Rgb, under: Rgb): Rgb {
  const mix = (a: number, b: number) => a * top.a + b * (1 - top.a);
  return { r: mix(top.r, under.r), g: mix(top.g, under.g), b: mix(top.b, under.b), a: 1 };
}

function light({ r, g, b }: Rgb): number {
  const [x, y, z] = [r, g, b].map((one) => {
    const part = one / 255;
    return part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * (x ?? 0) + 0.7152 * (y ?? 0) + 0.0722 * (z ?? 0);
}

/** WCAG's contrast of two opaque colours, 1 to 21. */
export function contrast(one: Rgb, other: Rgb): number {
  const [a, b] = [light(one), light(other)];
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

/** The site's colours as the canvas has them. */
export interface Palette {
  tokens: Readonly<Record<ColourToken, string>>;
  site: SiteStyles["colours"];
}

/** A stored colour as numbers; `null` for a name the site does not have. */
export function resolve(colour: Colour, palette: Palette): Rgb | null {
  if ("hex" in colour) {
    return parseColour(colour.hex);
  }
  const base = parseColour("token" in colour ? palette.tokens[colour.token] : (palette.site.find(({ name }) => name === colour.site)?.colour.hex ?? ""));
  return base === null ? null : { ...base, a: base.a * ((colour.opacity ?? 1000) / 1000) };
}

/** For a swatch: a name the site does not have is drawn as nothing. */
export function cssOf(colour: Colour | undefined, palette: Palette): string {
  const found = colour === undefined ? null : resolve(colour, palette);
  return found === null ? "transparent" : toHex(found);
}
