/**
 * What only a designed page needs of the parts' drawing, in a chunk of its own: the layout and
 * basic kinds, links of parts and the pictures behind them. Kinds few pages have, icons and the
 * large view are further chunks, fetched when a page has one.
 *
 * Everything drawn here is complete without scripts and the same on the server and in the
 * browser. Nothing has a `style` attribute (the content security policy refuses it in markup).
 */
import { Link } from "@inertiajs/react";
import { Suspense, useEffect, useId, useRef, useState, type HTMLAttributes, type MouseEvent, type ReactNode } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { whenResized } from "../../../lib/resized";
import { writeNumber } from "../../../lib/written";
import type { ShownBehind, ShownDesignedPart, ShownLink, ShownLook } from "../../../types/design";
import { accordion, arrive, asides, chart, film, gallery, holders, icons, lines, listing, live, moments, moving, places, signs, tilt, useChunk, values, viewer, type Chunk } from "./chunk";
import { addressKind, fileOf, type Drawing } from "./drawing";
import { Icon } from "./Icon";
import { ActiveSheet, LiveSheet, PartsSheet, ValuesSheet } from "./PartsSheet";
import { Picture } from "./Picture";
import type { LargeItem, Viewer as ViewerOnly } from "./Viewer";

export { prepare } from "./chunk";
export { Composition, PartView } from "./Dressed";
export { Icon } from "./Icon";

export type Of<Name extends ShownDesignedPart["part"]> = Extract<ShownDesignedPart, { part: Name }>;
/** The attributes of a part's root element. */
export interface RootAttributes {
  "data-part"?: string;
  id: string | undefined;
  className: string;
}
export interface PartProps<Part> {
  part: Part;
  drawing: Drawing;
  root: RootAttributes;
  /** The pictures behind the part: the first thing in its root element. */
  behind: ReactNode;
}

/** Thousandths as people write them in `lang`. */
export const written = (value: number, lang: string, least = 0, most = 3) => writeNumber(value / 1000, lang, { minimumFractionDigits: least, maximumFractionDigits: most });

const FOCUSABLE = "a[href], button, input, select, textarea, summary, audio[controls], video[controls], [tabindex]";

/** Boxes whose contents are scrolled can be reached with the keyboard, also in browsers that do not see to it. */
function reachScrolled(root: HTMLElement): void {
  const view = root.ownerDocument.defaultView;
  for (const box of root.querySelectorAll<HTMLElement>(".part-box, .code-block, .part-code__text")) {
    const scrolls = box.scrollHeight > box.clientHeight || box.scrollWidth > box.clientWidth;
    if (scrolls && view !== null && /auto|scroll/.test(view.getComputedStyle(box).overflow) && box.querySelector(FOCUSABLE) === null) {
      box.tabIndex = 0;
    }
  }
}

/** The element round the parts of a designed page, with their stylesheet. */
export function Root({ children }: { children: ReactNode }) {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const element = root.current;
    if (element === null) {
      return;
    }
    reachScrolled(element);
    // Again when it has another size: its stylesheet may come after it, and a window is turned.
    const ends = [whenResized(element, () => { reachScrolled(element); })];
    let gone = false;
    /** Late, and not at all when it cannot be reached: the parts are there without it. */
    const late = <Module,>(which: string, module: Chunk<Module>, start: (module: Module) => () => void) => {
      if (element.querySelector(which) !== null) {
        module.load().then(
          (loaded) => {
            if (!gone) {
              ends.push(start(loaded));
            }
          },
          () => undefined,
        );
      }
    };
    late(".motion--scripted, .scrolls--scripted, .draws--seen", arrive, ({ watchArrivals }) => watchArrivals(element));
    late(".tilts", tilt, ({ watchTilting }) => watchTilting(element));
    return () => {
      gone = true;
      for (const end of ends) {
        end();
      }
    };
  }, []);
  return (
    <div ref={root} className="composition composition--designed">
      <PartsSheet />
      {children}
    </div>
  );
}

/** The element a link is, by its address: a visit within the site, or the browser's own. */
export function LinkTo({ link, children, ...rest }: { link: ShownLink; children?: ReactNode } & Pick<HTMLAttributes<HTMLElement>, "className" | "id" | "aria-label">) {
  const t = useT();
  const kind = addressKind(link.href);
  if (kind === null) {
    return <span {...rest}>{children}</span>;
  }
  const outside = kind === "web" || link.new_tab === true;
  const rel = cx(outside && "noopener noreferrer", ...(link.rel ?? [])) || undefined;
  if (kind === "visit" && link.new_tab !== true) {
    return (
      <Link href={link.href} rel={rel} {...rest}>
        {children}
      </Link>
    );
  }
  const label = rest["aria-label"];
  const newTab = link.new_tab === true ? t("parts-new-tab") : undefined;
  return (
    <a {...rest} href={link.href} rel={rel} target={newTab && "_blank"} aria-label={label !== undefined && newTab !== undefined ? `${label} ${newTab}` : label}>
      {children}
      {newTab !== undefined && label === undefined && (
        <>
          {" "}
          <span className="visually-hidden">{newTab}</span>
        </>
      )}
    </a>
  );
}

/** `at` (thousandths of a per cent) as the nearest of the stylesheet's places, five per cent apart. */
const place = (at: number | undefined): number => Math.min(20, Math.max(0, Math.round((at ?? 50_000) / 5_000))) * 5;

function MovingHere({ layer, drawing }: { layer: Exclude<ShownBehind, { node: unknown }>; drawing: Drawing }) {
  const { Film, Slideshow } = useChunk(moving);
  return "film" in layer ? <Film film={layer.film} drawing={drawing} /> : <Slideshow slideshow={layer.slideshow} drawing={drawing} />;
}

/** What is behind a part, bottom first. They say nothing: what matters is in the part. */
export function Behind({ look, drawing }: { look: ShownLook; drawing: Drawing }) {
  const id = useId();
  return look.behind?.map((layer, index) => {
    if (!("node" in layer)) {
      return (
        <Suspense key={index} fallback={null}>
          <MovingHere layer={layer} drawing={drawing} />
        </Suspense>
      );
    }
    const { node, picture } = layer;
    const view = fileOf(drawing.context, node.file);
    if (view?.image !== true) {
      return null;
    }
    const at = `part-x-${place(picture.x)} part-y-${place(picture.y)}`;
    return (
      <span key={index} className={cx("part-behind", picture.still === "yes" && "part-behind--still")} aria-hidden="true">
        {picture.fit === "repeat" ? (
          <svg className="part-behind__picture" focusable="false">
            <pattern id={`${id}${index}`} width={view.width ?? 100} height={view.height ?? 100} patternUnits="userSpaceOnUse">
              <image href={view.url} width={view.width ?? 100} height={view.height ?? 100} />
            </pattern>
            <rect width="100%" height="100%" fill={`url(#${id}${index})`} />
          </svg>
        ) : (
          <Picture
            node={{ ...node, alt: "", title: undefined }}
            view={view}
            className={cx("part-behind__picture", picture.fit === "contain" && "part-behind__picture--whole", at)}
            late={node !== drawing.first}
            stretches
          />
        )}
      </span>
    );
  });
}

function ViewerHere(props: Parameters<typeof ViewerOnly>[0]) {
  const { Viewer } = useChunk(viewer);
  return <Viewer {...props} />;
}

/**
 * A link to a file that opens over the page where scripts run; without them it leads to the file
 * itself. `at`: which of `items` it is.
 */
export function LargeLink({ items, at = 0, href, children, ...rest }: { items: LargeItem[]; at?: number; href: string; children: ReactNode; className?: string; "aria-label"?: string }) {
  const [open, setOpen] = useState(false);
  const show = (event: MouseEvent) => {
    if (!event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey) {
      event.preventDefault();
      const view = event.currentTarget.ownerDocument.defaultView;
      Promise.all([viewer.load(), icons.load()]).then(
        () => {
          setOpen(true);
        },
        // The large view cannot be reached: the file itself, as without scripts.
        () => {
          view?.location.assign(href);
        },
      );
    }
  };
  return (
    <>
      <a href={href} onClick={show} {...rest}>
        {children}
      </a>
      {open && (
        // A boundary of its own: the page would be hidden for a moment, and the link lose the focus.
        <Suspense fallback={null}>
          <ViewerHere
            items={items}
            at={at}
            onClose={() => {
              setOpen(false);
            }}
          />
        </Suspense>
      )}
    </>
  );
}

/** A picture that leads somewhere, or opens large. */
export function LinkedPicture({ part, drawing, picture }: { part: Of<"media">; drawing: Drawing; picture: ReactNode }) {
  const t = useT();
  const { node } = part;
  const view = fileOf(drawing.context, node.file);
  if (part.link !== undefined) {
    return (
      <LinkTo link={part.link} className="part-picture-link">
        {picture}
      </LinkTo>
    );
  }
  if (view === undefined || node.kind !== "image") {
    return picture;
  }
  const item: LargeItem = { node, view, caption: part.caption && <drawing.Runs runs={part.caption} /> };
  return (
    <LargeLink items={[item]} href={view.url} className="part-picture-link" aria-label={cx(t("parts-larger"), node.alt !== "" && `: ${node.alt}`).replace(" :", ":")}>
      {picture}
    </LargeLink>
  );
}

/** The first words in `parts`: what a box that is a link is called when it has no label. */
function firstWords(parts: readonly ShownDesignedPart[]): string {
  let words = "";
  for (const part of parts) {
    if ("runs" in part) {
      words = part.runs.map((run) => run.text).join("");
    } else if (part.part === "button") {
      words = part.text;
    } else if (part.part === "media" && part.node.kind === "image") {
      words = part.node.alt;
    } else if ("parts" in part) {
      words = firstWords(part.parts);
    }
    if (words.trim() !== "") {
      return words;
    }
  }
  return words;
}

function Box({ part, drawing, root, behind }: PartProps<Of<"box">>) {
  const element = part.look?.element;
  // `main` is the page's own: there is one, and it is round the whole page.
  const Element = element === undefined || element === "main" ? "div" : element;
  const label = part.look?.label;
  const { link } = part;
  return (
    <Element {...root} className={cx(root.className, link && "part-box--link")} role={Element === "div" && label !== undefined ? "group" : undefined} aria-label={label}>
      {behind}
      {/* One real link laid over the box; links and buttons inside lie above it. */}
      {link && <LinkTo link={link} className="part-box__link" aria-label={label ?? (firstWords(part.parts) || link.href)} />}
      {drawing.parts(part.parts)}
    </Element>
  );
}

function Button({ part, drawing, root }: PartProps<Of<"button">>) {
  const icon = part.icon && <Icon icon={part.icon} className={part.look?.areas?.icon} />;
  const attributes = { ...root, "aria-label": part.look?.label };
  const words = drawing.canvas?.words;
  const content = (
    <>
      {part.icon_after !== true && icon}
      {part.second_text === undefined || words !== undefined ? (
        (words ?? part.text)
      ) : (
        <span className="part-button__texts">
          <span>{part.text}</span> <span>{part.second_text}</span>
        </span>
      )}
      {part.icon_after === true && icon}
    </>
  );
  return part.link === undefined ? (
    <span {...root}>
      {content}
    </span>
  ) : (
    <LinkTo link={part.link} {...attributes}>
      {content}
    </LinkTo>
  );
}

/** A module with the parts of some kinds, by kind. */
type Parts = Record<string, (props: PartProps<never>) => ReactNode>;

/** The chunk each kind is in that few pages have, and the sheet of its like. */
const LATER: Partial<Record<ShownDesignedPart["part"], readonly [Chunk<{ parts: Parts }>, (() => ReactNode)?]>> = {
  icon: [signs],
  icon_list: [signs],
  notice: [signs],
  video: [film],
  audio: [film],
  shape_text: [lines],
  gallery: [gallery],
  compare: [gallery],
  map: [places],
  tabs: [holders, ActiveSheet],
  slides: [holders, ActiveSheet],
  accordion: [accordion, ActiveSheet],
  flip: [asides, ActiveSheet],
  side_panel: [asides, ActiveSheet],
  hint: [asides, ActiveSheet],
  counter: [values, ValuesSheet],
  progress: [values, ValuesSheet],
  rating: [values, ValuesSheet],
  chart: [chart, ValuesSheet],
  countdown: [moments, ValuesSheet],
  changing_text: [moments, ValuesSheet],
  listing: [listing, LiveSheet],
  menu: [live, LiveSheet],
  terms: [live, LiveSheet],
  search: [live, LiveSheet],
  trail: [live, LiveSheet],
  site: [live, LiveSheet],
  item: [live, LiveSheet],
  piece: [live, LiveSheet],
};

function Later({ from, ...props }: PartProps<ShownDesignedPart> & { from: Chunk<{ parts: Parts }> }) {
  const Part = useChunk(from).parts[props.part.part];
  return Part === undefined ? null : <Part {...(props as PartProps<never>)} />;
}

/** A part of a kind only designed pages have. */
export function NewPart({ part, ...rest }: PartProps<ShownDesignedPart>): ReactNode {
  const later = LATER[part.part];
  if (later !== undefined) {
    const [from, Sheet] = later;
    return (
      <>
        {/* The canvas has every sheet already. */}
        {Sheet !== undefined && rest.drawing.canvas === undefined && <Sheet />}
        <Suspense fallback={null}>
          <Later from={from} part={part} {...rest} />
        </Suspense>
      </>
    );
  }
  switch (part.part) {
    case "box":
      return <Box part={part} {...rest} />;
    case "spacer":
      return <div {...rest.root} aria-hidden="true" />;
    case "button":
      return <Button part={part} {...rest} />;
    default:
      // A kind of a later version: the parts inside are not lost.
      return (
        <div {...rest.root}>
          {rest.behind}
          {"parts" in part && rest.drawing.parts(part.parts)}
        </div>
      );
  }
}
