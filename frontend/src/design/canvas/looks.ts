/**
 * The page's looks on the canvas. Every area of a part has one class for as long as the part is
 * there, and a change of its look replaces that class's one rule: no element is drawn again, and
 * nothing is asked of the server. What visitors get is compiled by the server on saving.
 */
import { compilePart, Refusal, TABLE } from "../compile/compile";
import type { Device, PageDesign, PartDesign, ShownBehind, ShownLook } from "../../types/design";
import { without } from "../controls/types";
import { areasOf, type DesignDocument, type PartNode } from "../store/document";
import type { LiveSheet } from "./frame";

/** No area has a hyphen in its name, so no two pairs of area and id make one class. */
const classOf = (area: string, id: string) => `l-${area}-${id}`;
export const PAGE_CLASS = "l-page";

const imageOf = (file: string) => ({ kind: "image" as const, file, alt: "" });

/** What is behind the part, bottom first (a look's first layer is on top). */
function behind(entry: PartDesign | undefined): { behind?: ShownLook["behind"] } {
  const layers = (entry?.styles?.self?.base?.background ?? []).flatMap((layer): ShownBehind[] => {
    if ("picture" in layer) {
      return [{ node: imageOf(layer.picture.file), picture: layer.picture }];
    }
    if ("film" in layer) {
      // Nothing plays here, on no screen.
      const { picture, ...film } = without(layer.film, "not_on");
      return [{ film: { ...film, ...(picture === undefined ? {} : { picture: imageOf(picture) }) } }];
    }
    if ("slideshow" in layer) {
      const { files, ...slideshow } = layer.slideshow;
      return [{ slideshow: { ...slideshow, nodes: files.map(imageOf) } }];
    }
    return [];
  });
  return layers.length === 0 ? {} : { behind: layers.reverse() };
}

/** The class names and settings a part is drawn with, as a public page is sent them. */
export function shownLook(node: PartNode, entry: PartDesign | undefined): ShownLook {
  const areas: Record<string, string> = {};
  for (const area of areasOf(node.part.kind)) {
    if (area !== "self") {
      areas[area] = classOf(area, node.id);
    }
  }
  return {
    class: [...(entry?.shared ?? []).map((name) => `s-${name.replaceAll("_", "-")}`), classOf("self", node.id)].join(" "),
    areas,
    ...behind(entry),
    ...(entry?.element === undefined ? {} : { element: entry.element }),
    ...(entry?.label === undefined ? {} : { label: entry.label }),
    ...(entry?.loads === undefined ? {} : { loads: entry.loads }),
    ...(entry?.pattern === undefined ? {} : { pattern: entry.pattern }),
    ...(entry?.edges === undefined ? {} : { edges: entry.edges }),
  };
}

export class LiveLooks {
  private readonly sheet: LiveSheet;
  private readonly devices: readonly Device[];
  private readonly drawn = new Map<string, PartDesign>();
  private page: PageDesign | undefined;
  /** Parts whose look the table refuses: they keep the look they had. */
  readonly refused = new Map<string, string>();

  constructor(sheet: LiveSheet, devices: readonly Device[]) {
    this.sheet = sheet;
    this.devices = devices.length === 0 ? TABLE.devices : devices;
  }

  /** Bring the sheet to `doc`: only the looks that are not the same object as before are compiled. */
  update(doc: DesignDocument): void {
    // "Show without design" draws the page plainly.
    const entries: ReadonlyMap<string, PartDesign> = doc.off ? new Map<string, PartDesign>() : doc.entries;
    for (const [id, entry] of entries) {
      if (this.drawn.get(id) !== entry) {
        this.write(id, entry, this.drawn.get(id));
        this.drawn.set(id, entry);
      }
    }
    if (this.drawn.size > entries.size) {
      for (const [id, entry] of this.drawn) {
        if (!entries.has(id)) {
          this.write(id, {}, entry);
          this.drawn.delete(id);
        }
      }
    }
    const page = doc.off ? undefined : doc.page;
    if (page !== this.page) {
      this.page = page;
      this.compiled("", { styles: { self: page?.styles ?? {} } }, (looks) => {
        this.sheet.set("page", looks.self === undefined ? "" : looks.self.css.replaceAll(`.${looks.self.name}`, `.${PAGE_CLASS}`));
      });
    }
  }

  private write(id: string, entry: PartDesign, before: PartDesign | undefined): void {
    this.compiled(id, entry, (looks) => {
      for (const area of new Set([...Object.keys(looks), ...Object.keys(before?.styles ?? {}), ...(before?.hide_on === undefined ? [] : ["self"])])) {
        const look = Object.hasOwn(looks, area) ? looks[area] : undefined;
        // A part hidden on this device is still here to be worked on: it is drawn faintly.
        const css = look?.css.replaceAll(`.${look.name}`, `.${classOf(area, id)}`).replaceAll("{display:none}", "{opacity:.35}") ?? "";
        this.sheet.set(classOf(area, id), css);
      }
    });
  }

  private compiled(id: string, entry: PartDesign, write: (looks: ReturnType<typeof compilePart>) => void): void {
    try {
      write(compilePart(entry, this.devices));
      this.refused.delete(id);
    } catch (error) {
      if (!(error instanceof Refusal)) {
        throw error;
      }
      this.refused.set(id, error.message);
    }
  }
}
