import { cloneElement, isValidElement, Suspense, useMemo, type ReactElement, type ReactNode } from "react";
import { cx } from "../../../lib/cx";
import { motionClass, scrollClass } from "../../../lib/motion";
import type { RenderContext, ShownPart } from "../../../types/contract";
import type { ShownBehind, ShownDesignedPart, ShownLook } from "../../../types/design";
import { drawPart } from "../../CompositionView";
import { Behind, Icon, LinkedPicture, LinkTo, NewPart, Root, type Of } from ".";
import { details, useChunk } from "./chunk";
import type * as Details from "./details";
import { fileOf, type Drawing, type ImageNode, type Leaf } from "./drawing";
import { MotionSheet } from "./PartsSheet";
import { Runs } from "./Runs";

type Shown = ShownPart | ShownDesignedPart;
/** The kinds every page may have. */
type Old = Extract<ShownDesignedPart, { part: ShownPart["part"] }>;
type Dressable = ReactElement<{ className?: string; children?: ReactNode }>;

const HEADINGS = ["p", "h1", "h2", "h3", "h4", "h5", "h6"] as const;
/** The elements that are areas of a part, beside its root. */
const AREAS: Partial<Record<ShownDesignedPart["part"], Record<string, string>>> = {
  list: { li: "entry" },
  quote: { figcaption: "source" },
  media: { figcaption: "caption" },
  table: { th: "head", td: "cell" },
  columns: { div: "column" },
  group: { p: "label" },
};
/** Their root element can hold nothing but what it is for. */
const CLOSED: readonly string[] = ["list", "code"];

/** The parts inside `part`, for the kinds that hold them plainly. */
function inside(part: Shown): readonly Shown[] {
  switch (part.part) {
    case "columns":
      return part.columns.flat();
    case "group":
    case "box":
    case "hint":
      return part.parts;
    case "tabs":
    case "slides":
    case "flip":
      // What is seen first.
      return part.items[0]?.parts ?? [];
    default:
      return [];
  }
}

/** The picture there is of `layer` before anything moves. */
const stillOf = (layer: ShownBehind): ImageNode | undefined => ("node" in layer ? layer.node : "film" in layer ? layer.film.picture : layer.slideshow.nodes[0]);

/** The first picture in `parts`: at the top of the page, so it is not loaded late. */
function firstPicture(parts: readonly Shown[]): ImageNode | undefined {
  for (const part of parts) {
    const behind = "look" in part ? part.look?.behind?.[0] : undefined;
    const found = (behind && stillOf(behind)) ?? (part.part === "media" && part.node.kind === "image" ? part.node : firstPicture(inside(part)));
    if (found !== undefined) {
      return found;
    }
  }
  return undefined;
}

function CodeHere(props: Parameters<typeof Details.Code>[0]) {
  const { Code } = useChunk(details);
  return <Code {...props} />;
}

function DividerHere(props: Parameters<typeof Details.Divider>[0]) {
  const { Divider } = useChunk(details);
  return <Divider {...props} />;
}

function EdgesHere(props: Parameters<typeof Details.Edges>[0]) {
  const { Edges } = useChunk(details);
  return <Edges {...props} />;
}

/** `node` with the classes of `areas` (by element) on the elements in it; components are left alone. */
function dress(node: ReactNode, areas: Record<string, string | undefined>): ReactNode {
  if (Array.isArray(node)) {
    return node.map((child: ReactNode) => dress(child, areas));
  }
  if (!isValidElement(node) || typeof node.type !== "string") {
    return node;
  }
  const element = node as Dressable;
  const { className, children } = element.props;
  // As separate arguments, as they were written: only what comes from a list has keys.
  return cloneElement(element, { className: cx(className, areas[node.type]) || undefined }, ...[dress(children, areas)].flat());
}

/** What is under a part and at its edges, the first things in its root element, and the class of a root that has them. */
function ground(look: ShownLook | undefined, drawing: Drawing): { under?: ReactNode; classes?: string } {
  if (look?.behind === undefined && look?.edges === undefined) {
    return {};
  }
  return {
    under: (
      <>
        {look.behind && <Behind look={look} drawing={drawing} />}
        {look.edges && (
          <Suspense fallback={null}>
            <EdgesHere look={look} />
          </Suspense>
        )}
      </>
    ),
    classes: cx(look.behind && "part-backed", look.edges && "part-edged"),
  };
}

function OldPart({ part, drawing }: { part: Old; drawing: Drawing }) {
  const { look } = part;
  const { share } = drawing;
  const { Runs } = drawing;
  // A heading without a look of its own has its anchor beside its words.
  const anchor = look?.anchor ?? (part.part === "heading" ? part.anchor : undefined);
  const root = { ...drawing.canvas?.mark, id: anchor, className: cx(look?.class, look?.areas?.first_letter) || undefined };
  const { under, classes } = CLOSED.includes(part.part) ? {} : ground(look, drawing);
  if (part.part === "heading") {
    // A designed page may hide its title and have its own, and a heading's look without its meaning (0).
    const Tag = HEADINGS[Math.min(Math.max(part.level, 0), 6)] ?? "h2";
    const runs = <Runs runs={part.runs} />;
    return (
      <Tag {...root} className={cx("composition__heading", classes, root.className)} data-level={part.level === 0 ? 0 : undefined}>
        {under}
        {part.link ? <LinkTo link={part.link}>{runs}</LinkTo> : runs}
      </Tag>
    );
  }
  if (part.part === "code" && (part.file_name !== undefined || part.numbers === true || part.copies === true)) {
    return (
      <Suspense fallback={null}>
        <CodeHere part={part} root={root} still={drawing.canvas !== undefined} />
      </Suspense>
    );
  }
  if (part.part === "separator") {
    if (part.text === undefined && part.icon === undefined && look?.pattern === undefined) {
      return <hr {...root} className={cx("composition__separator", look?.areas?.line, root.className)} />;
    }
    return (
      <Suspense fallback={null}>
        <DividerHere part={part} root={root} />
      </Suspense>
    );
  }
  if (part.part === "list" && part.icon !== undefined) {
    // The icon stands for the mark or the number, which it hides from the eye alone: the list stays what it is.
    const Tag = part.ordered ? "ol" : "ul";
    const { icon } = part;
    return (
      <Tag {...root} className={cx("composition__list", "part-marked", root.className)}>
        {part.items.map((item, index) => (
          <li key={index} className={look?.areas?.entry}>
            <Icon icon={icon} className={look?.areas?.icon} />
            <Runs runs={item} />
          </li>
        ))}
      </Tag>
    );
  }
  const drawn = drawPart(part as ShownPart, {
    Runs,
    parts: (parts) => drawing.parts(parts, part.part === "columns" ? share / part.columns.length : share),
    leaf: (node) => {
      const small = part.part === "media" ? part.small : undefined;
      const view = fileOf(drawing.context, small?.node.file);
      const loads = look?.loads;
      const picture = drawing.leaf(
        node,
        node.kind === "image"
          ? { className: look?.areas?.picture, late: loads === undefined ? node !== drawing.first : loads === "late", urgent: loads === "first", small: small && view && { ...small, view }, share, stretches: true }
          : undefined,
      );
      return part.part === "media" && (part.link ?? part.opens_large) ? <LinkedPicture part={part} drawing={drawing} picture={picture} /> : picture;
    },
  }) as Dressable;
  const areas = Object.fromEntries(Object.entries(AREAS[part.part] ?? {}).map(([element, area]) => [element, look?.areas?.[area]]));
  const attributes = { ...root, className: cx(drawn.props.className, classes, root.className) };
  return cloneElement(drawn, attributes, under ?? null, ...[dress(drawn.props.children, areas)].flat());
}

function isOld(part: ShownDesignedPart): part is Old {
  return ["paragraph", "heading", "list", "quote", "code", "separator", "media", "embed", "columns", "group", "table"].includes(part.part);
}

/** The class of a part's root by its kind; a slideshow behind a part has the name `part-slides`. */
const KIND_CLASS: Partial<Record<ShownDesignedPart["part"], string>> = { slides: "part-carousel" };

/** One part of a designed page. The designer's canvas draws each of its parts with this. */
export function PartView({ part, drawing }: { part: ShownDesignedPart; drawing: Drawing }): ReactNode {
  const { motion, scroll, tilts } = part.look ?? {};
  if (motion !== undefined || scroll !== undefined || tilts === true) {
    const look = { ...part.look, motion: undefined, scroll: undefined, tilts: undefined, class: cx(part.look?.class, motion && motionClass(motion), scroll && scrollClass(scroll), tilts && "tilts") };
    return (
      <>
        <MotionSheet />
        <PartView part={{ ...part, look }} drawing={drawing} />
      </>
    );
  }
  if (isOld(part)) {
    return <OldPart part={part} drawing={drawing} />;
  }
  const { look } = part as Of<"box">;
  const { under, classes } = ground(look, drawing);
  return <NewPart part={part} drawing={drawing} root={{ ...drawing.canvas?.mark, id: look?.anchor, className: cx(KIND_CLASS[part.part] ?? `part-${part.part}`, classes, look?.class) }} behind={under} />;
}

/** A composition with a design. */
export function Composition({ parts, context, leaf }: { parts: readonly Shown[]; context: RenderContext; leaf: Leaf }) {
  const first = useMemo(() => firstPicture(parts.slice(0, 3)), [parts]);
  const draw = (list: readonly ShownDesignedPart[], share: number): ReactNode => {
    const drawing: Drawing = { context, leaf, first, share, Runs, parts: (inner, part = share) => draw(inner, part) };
    return list.map((part, index) => <PartView key={index} part={part} drawing={drawing} />);
  };
  return <Root>{draw(parts, 1)}</Root>;
}
