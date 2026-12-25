import type { ReactNode } from "react";
import { linkProblem } from "../../../lib/links";
import { own } from "../../../lib/own";
import { safeExternalUrl } from "../../../lib/url";
import type { FileView, RenderContext, RenderNode } from "../../../types/contract";
import type { DesignedRun, ShownDesignedPart } from "../../../types/design";

export type ImageNode = Extract<RenderNode, { kind: "image" }>;

/** How a picture is shown, beside what its node says. */
export interface PictureOptions {
  className?: string;
  /** Loaded when it comes near the window. */
  late?: boolean;
  /** Asked for before what is less urgent. */
  urgent?: boolean;
  /** Another one in windows up to `max` pixels wide. */
  small?: { node: ImageNode; view: FileView; max: number };
  /** The room it may fill: a share of the page's width (1 / 3 in one of three columns). */
  share?: number;
  /** Its look decides its width, which may be more than its own. */
  stretches?: boolean;
}

export type Leaf = (node: RenderNode, picture?: PictureOptions) => ReactNode;

/** A part on the designer's canvas. */
export interface OnCanvas {
  /** For the part's outermost element: how the canvas finds it. */
  mark: { "data-part": string };
  /** What stands in the place of a button's words while they are edited. */
  words?: ReactNode;
  /** Which of its lists of parts is shown, when one was chosen or holds the selected part; -1: none. */
  opened?: number;
}

/** What every part is drawn with. */
export interface Drawing {
  context: RenderContext;
  leaf: Leaf;
  /** The page's first picture, which is not loaded late. */
  first: ImageNode | undefined;
  share: number;
  /** Draws the parts inside a part. */
  parts: (parts: readonly ShownDesignedPart[], share?: number) => ReactNode;
  Runs: (props: { runs: readonly DesignedRun[] }) => ReactNode;
  /** Only on the designer's canvas, where nothing plays, opens or closes. */
  canvas?: OnCanvas;
}

export function fileOf(context: RenderContext, id: string | undefined): FileView | undefined {
  return id === undefined ? undefined : own(context.media, id);
}

/** Any address the server lets a link carry: checked again here before it becomes one. */
const ANY_LINK = { schemes: ["http", "https", "mailto"], relative: true } as const;
const BESIDE = /^(#[a-z][a-z0-9_-]*|tel:\+?[0-9().-]+)$/;

/**
 * How `href` is followed: within the site (`visit`), by the browser alone (`plain`: a file, an
 * email address, a telephone number, a place on the page), to another site (`web`), or not at all.
 */
export function addressKind(href: string): "visit" | "plain" | "web" | null {
  if (BESIDE.test(href)) {
    return "plain";
  }
  if (linkProblem(href, ANY_LINK, () => "") !== null) {
    return null;
  }
  if (href.startsWith("/")) {
    return href.startsWith("/files/") ? "plain" : "visit";
  }
  return /^mailto:/i.test(href) ? "plain" : safeExternalUrl(href) === null ? null : "web";
}
