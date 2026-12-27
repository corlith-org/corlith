/**
 * The library of the demo: the drawings that come with the starters, which the page is served with.
 * There are no others: a visitor's own pictures need a site to keep them.
 */
import type { FileView } from "../../types/contract";
import type { PictureName, Pictures } from "../starters/make";
import { EXAMPLE_PREFIX, PREVIEW_FILES, PREVIEWED } from "../starters/pictures";

const NAMES = Object.keys(PREVIEWED) as PictureName[];

/** Ids as a site gives them. */
const idOf = (at: number) => `0190a000-0000-7000-8000-${String(at + 1).padStart(12, "0")}`;

/** The file each drawing is, by the drawing's name. */
export const DRAWN: Pictures = Object.fromEntries(NAMES.map((name, at) => [name, idOf(at)]));

/** Every file of the demo, by id. */
export const FILES: Readonly<Record<string, FileView>> = Object.fromEntries(
  NAMES.flatMap((name, at) => {
    const drawing = PREVIEW_FILES[PREVIEWED[name] ?? ""];
    return drawing === undefined ? [] : [[idOf(at), { ...drawing, id: idOf(at), created_at: "2026-12-01T09:00:00Z" }]];
  }),
);

/** The file of the demo's library for one that a starter brings in under `filename`; no other can be brought in. */
export const broughtFile = (filename: string): FileView | undefined =>
  filename.startsWith(EXAMPLE_PREFIX) ? Object.values(FILES).find((file) => file.filename === filename.slice(EXAMPLE_PREFIX.length)) : undefined;
