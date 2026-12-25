/**
 * A stored part as a public page would be sent it, without a server: links as addresses, files as
 * nodes. The parts inside are not in it; the lists for them are, empty, in the order of `slotsOf`.
 */
import { own } from "../../lib/own";
import type { FileView, RenderContext } from "../../types/contract";
import type { DesignedPart, DesignedRun, Device, LinkChoice, Screen, ShownBehind, ShownDesignedPart, ShownItem, ShownLink } from "../../types/design";
import { knownFile } from "../library/pages";

/** Nothing is followed on the canvas, so an item, whose address only the server knows, needs none. */
function addressOf(link: LinkChoice): string {
  if ("path" in link) {
    return link.path;
  }
  if ("web" in link) {
    return link.web;
  }
  if ("email" in link) {
    return `mailto:${link.email}`;
  }
  if ("phone" in link) {
    return `tel:${link.phone}`;
  }
  if ("anchor" in link) {
    return `#${link.anchor}`;
  }
  return "file" in link ? `/files/${link.file}` : "#item";
}

function shownLink(link: LinkChoice): ShownLink {
  return { href: addressOf(link), ...(link.new_tab === undefined ? {} : { new_tab: link.new_tab }), ...(link.rel === undefined ? {} : { rel: link.rel }) };
}

/** The widths the looks of `device` hold for, as the server sends them; none for a device the site does not have. */
function foldsOn(device: string | undefined, devices: readonly Device[]): Screen | undefined {
  const found = devices.find(({ name }) => name === device);
  return found === undefined ? undefined : { on: found.name, ...(found.min === undefined ? {} : { min: found.min }), ...(found.max === undefined ? {} : { max: found.max }) };
}

/** `part` in its shown form; `null` for a kind this cannot be told for: a live one, or one of a later package of work. */
export function shownPart(part: DesignedPart, nameOfItem: string, devices: readonly Device[] = []): ShownDesignedPart | null {
  const link = "link" in part && part.link !== undefined ? { link: shownLink(part.link) } : {};
  switch (part.kind) {
    case "paragraph":
      return { part: "paragraph", runs: part.text };
    case "heading":
      return { part: "heading", level: part.level, runs: part.text, ...link };
    case "quote":
      return { part: "quote", runs: part.text, ...(part.citation === undefined ? {} : { citation: part.citation }) };
    case "image": {
      const { small } = part;
      const max = devices.find(({ name }) => name === small?.on)?.max;
      return {
        part: "media",
        node: { kind: "image", file: part.file, alt: part.alt },
        ...(part.caption === undefined ? {} : { caption: part.caption }),
        ...(part.opens_large === undefined ? {} : { opens_large: part.opens_large }),
        ...(small === undefined || max === undefined ? {} : { small: { node: { kind: "image", file: small.file, alt: "" }, max } }),
        ...link,
      };
    }
    case "file":
      return { part: "media", node: { kind: "file", file: part.file } };
    case "embed":
      return { part: "embed", node: { kind: "item", entity_type: part.entity_type, id: part.item, title: nameOfItem, link: false } };
    case "columns":
      return { part: "columns", columns: part.columns.map(() => []) };
    case "list":
    case "code":
    case "separator":
    case "table":
    case "group":
    case "box":
    case "spacer":
    case "button":
    case "icon":
    case "icon_list":
    case "video":
    case "audio":
    case "shape_text":
    case "notice":
    case "gallery":
    case "compare":
    case "map":
    case "hint":
    case "side_panel":
    case "counter":
    case "progress":
    case "rating":
    case "chart":
    case "changing_text":
      return { ...part, ...link, part: part.kind } as unknown as ShownDesignedPart;
    case "tabs":
    case "accordion":
    case "slides":
    case "flip": {
      // Each item its own list, so that it can be told which is drawn.
      const items = part.items.map((item) => ({ ...item, parts: [] }));
      return { ...part, part: part.kind, items, ...(part.kind === "tabs" ? { folds_on: foldsOn(part.folds_on, devices) } : {}) } as unknown as ShownDesignedPart;
    }
    case "countdown":
      return { ...part, part: "countdown", then: "link" in part.then ? { link: shownLink(part.then.link) } : part.then };
    default:
      return null;
  }
}

/** The lists for the parts inside `shown`, in the order of `slotsOf`: each its own object, so that it can be told which is drawn. */
export function listsOf(shown: ShownDesignedPart): readonly (readonly ShownDesignedPart[])[] {
  if ("items" in shown && shown.part !== "piece" && shown.items.every((item): item is ShownItem => !Array.isArray(item) && "parts" in item)) {
    return shown.items.map(({ parts }) => parts);
  }
  return shown.part === "columns" ? shown.columns : "parts" in shown ? [shown.parts] : [];
}

/** The pictures `part` itself shows. */
function picturesIn(part: DesignedPart): string[] {
  switch (part.kind) {
    case "image":
      return [part.file, ...(part.small === undefined ? [] : [part.small.file])];
    case "gallery":
      return part.items.map((item) => item.file);
    case "accordion":
      return part.strips === true ? part.items.flatMap(({ picture }) => picture ?? []) : [];
    case "compare":
      return [part.before.file, part.after.file];
    case "video":
      return part.picture === undefined ? [] : [part.picture];
    default:
      return [];
  }
}

/** The file a part is nothing without. */
export function mainFile(part: DesignedPart): string | undefined {
  return part.kind === "file" || part.kind === "audio" ? part.file : part.kind === "video" && "file" in part.source ? part.source.file : undefined;
}

/** A picture nothing is known of yet but its address, which every file has. */
function unknownPicture(id: string): FileView {
  return { id, filename: "", mime: "", size: 0, width: null, height: null, visibility: "private", image: true, url: `/files/${id}`, renditions: {}, created_at: "" };
}

/** The pictures of one layer behind a part. */
function picturesOf(layer: ShownBehind): string[] {
  const nodes = "node" in layer ? [layer.node] : "slideshow" in layer ? layer.slideshow.nodes : layer.film.picture === undefined ? [] : [layer.film.picture];
  return nodes.map(({ file }) => file);
}

/** `context` with a view for every picture of `part` and of what is `behind` it, and for a film there that was chosen here. */
export function withPictures(context: RenderContext, part: DesignedPart, behind: readonly ShownBehind[] = []): RenderContext {
  const pictures = [...picturesIn(part), ...behind.flatMap(picturesOf)].map((id) => [id, knownFile(id) ?? unknownPicture(id)] as const);
  const films = behind.flatMap((layer) => ("film" in layer ? [knownFile(layer.film.file) ?? []].flat() : [])).map((file) => [file.id, file] as const);
  const missing = [...pictures, ...films].filter(([id]) => own(context.media, id) === undefined);
  return missing.length === 0 ? context : { ...context, media: { ...context.media, ...Object.fromEntries(missing) } };
}

/** Every text of the part that is edited in place, in order: the very lists of runs that are drawn. A button's words are no runs. */
export function textsOf(part: DesignedPart): readonly (readonly DesignedRun[])[] {
  switch (part.kind) {
    case "paragraph":
    case "heading":
    case "quote":
    case "notice":
      return [part.text];
    case "list":
      return part.items;
    case "icon_list":
      return part.items.map((item) => item.text);
    case "table":
      return part.rows.flat();
    default:
      return [];
  }
}
