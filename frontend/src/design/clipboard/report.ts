/**
 * What a paste leaves out, counted as it is read and said afterwards: nothing is dropped in
 * silence. The words are in the catalogue (`admin-design-left-…`).
 */
import type { Translate } from "../../hooks/useMessages";
import { withoutUnseen } from "../../lib/clean-text";
import { messageId } from "../../lib/messages";

const NAMES = {
  scripts: messageId("admin-design-left-scripts"),
  embeds: messageId("admin-design-left-embeds"),
  fields: messageId("admin-design-left-fields"),
  hidden: messageId("admin-design-left-hidden"),
  deep: messageId("admin-design-left-deep"),
  pictures: messageId("admin-design-left-pictures"),
  links: messageId("admin-design-left-links"),
  parts: messageId("admin-design-left-parts"),
  places: messageId("admin-design-left-places"),
  settings: messageId("admin-design-left-settings"),
  columns: messageId("admin-design-left-columns"),
  cut: messageId("admin-design-left-cut"),
  characters: messageId("admin-design-left-characters"),
  marks: messageId("admin-design-left-marks"),
  levels: messageId("admin-design-left-levels"),
  looks: messageId("admin-design-left-looks"),
} as const;

export type LeftOut = keyof typeof NAMES;

export class Report {
  private readonly counts = new Map<LeftOut, number>();

  add(what: LeftOut, count = 1): void {
    if (count > 0) {
      this.counts.set(what, (this.counts.get(what) ?? 0) + count);
    }
  }

  get(what: LeftOut): number {
    return this.counts.get(what) ?? 0;
  }

  get empty(): boolean {
    return this.counts.size === 0;
  }

  /** What was left out, the gravest first, each in words. */
  words(t: Translate): string[] {
    return (Object.keys(NAMES) as LeftOut[]).flatMap((what) => {
      const count = this.counts.get(what);
      return count === undefined ? [] : [t(NAMES[what], { count })];
    });
  }
}

/** `text` as the server takes it; what cannot be seen is left out and counted. */
export function cleanText(text: string, report: Report, options?: { tabs?: boolean }): string {
  const { text: clean, gone } = withoutUnseen(text, options);
  report.add("characters", gone);
  return clean;
}
