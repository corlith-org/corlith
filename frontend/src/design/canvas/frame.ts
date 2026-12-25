/**
 * What the canvas rests on (docs/design/page-designer.md, section 6.1), proven in three engines by
 * `e2e/design-proofs.spec.ts`: an empty frame that React fills, with the site's sheets linked and
 * the live looks in a constructed stylesheet.
 */
import { PART_SHEETS } from "../../components/parts/basic/PartsSheet";
import documentSheet from "../../components/document/document.css?url&no-inline";
import { syncStyles } from "../../lib/theme";

/**
 * The canvas's document: constant, empty and in standards mode. A frame without any address is
 * drawn in quirks mode, where sizes differ from the public page's. The frame takes the editor's
 * content security policy, and `frame-ancestors` is not asked, because nothing is fetched.
 */
export const FRAME_DOCUMENT = "<!DOCTYPE html><html><head><title></title></head><body></body></html>";

/**
 * Link the site's stylesheets in the frame, in the order of a public page: Corlith's, the theme's,
 * and those of designed parts, marked as React marks them, so that a part that asks for one adds none.
 */
export function linkSheets(doc: Document, app: string, others: readonly string[], parts: readonly string[] = [...PART_SHEETS, documentSheet]): void {
  const link = doc.createElement("link");
  link.rel = "stylesheet";
  link.href = app;
  doc.head.prepend(link);
  syncStyles(doc, others);
  for (const address of parts) {
    const last = doc.createElement("link");
    last.rel = "stylesheet";
    last.href = address;
    last.dataset.precedence = "parts";
    doc.head.append(last);
  }
}

/**
 * The canvas's own styles: a constructed stylesheet, which `style-src 'self'` allows because no
 * markup carries CSS. Each look is one entry, so a change replaces that one and nothing else.
 */
export class LiveSheet {
  private readonly sheet: CSSStyleSheet;
  private readonly entries = new Map<string, { at: number; css: string }>();

  constructor(doc: Document) {
    // The sheet must belong to the frame's own window: another window's is refused.
    const view = doc.defaultView;
    if (view === null) {
      throw new Error("the frame has no window");
    }
    this.sheet = new view.CSSStyleSheet();
    doc.adoptedStyleSheets = [...doc.adoptedStyleSheets, this.sheet];
  }

  /** Make the rules of `key` exactly `css` (rules of `crates/corlith-design`'s compiler); an empty text leaves none. */
  set(key: string, css: string): void {
    const entry = this.entries.get(key);
    if (entry?.css === css) {
      return;
    }
    // One look may be several rules; a group makes them one entry and changes nothing else.
    const rule = `@media all{${css}}`;
    if (entry === undefined) {
      const at = this.entries.size;
      this.entries.set(key, { at, css });
      this.sheet.insertRule(rule, at);
      return;
    }
    entry.css = css;
    this.sheet.deleteRule(entry.at);
    this.sheet.insertRule(rule, entry.at);
  }
}

/** A point of the editor's window, from an event in either document (the frame may be drawn smaller). */
export function toEditor(event: { clientX: number; clientY: number }, source: Element, frame: HTMLIFrameElement, scale: number): { x: number; y: number } {
  if (source.ownerDocument !== frame.contentDocument) {
    return { x: event.clientX, y: event.clientY };
  }
  const box = frame.getBoundingClientRect();
  return { x: box.left + event.clientX * scale, y: box.top + event.clientY * scale };
}

/** The part of the canvas under a point of the editor's window; `null` outside the frame. */
export function partAt(point: { x: number; y: number }, frame: HTMLIFrameElement, scale: number): string | null {
  const box = frame.getBoundingClientRect();
  if (point.x < box.left || point.x >= box.right || point.y < box.top || point.y >= box.bottom) {
    return null;
  }
  const under = frame.contentDocument?.elementFromPoint((point.x - box.left) / scale, (point.y - box.top) / scale);
  return under?.closest("[data-part]")?.getAttribute("data-part") ?? null;
}
