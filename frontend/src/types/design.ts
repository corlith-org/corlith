/**
 * The Page Designer's contract between its packages of work (docs/design/page-designer.md;
 * docs/PAGES.md, "Designer"): the stored design, the kinds of part it adds, what a public page
 * is sent, and the editor's commands. Types only. The server decides validity; the properties'
 * bounds and the limits of a design are in `crates/corlith-design/properties.json`, and a test
 * keeps {@link Look} to it.
 */
import type { CompositionRules, CompositionValue, FileView, Layout, ListingDescription, Mark, Part, PieceSetting, PluginPieceChoice, PluginPieceContent, RenderContext, RenderNode, RenderTree, Run, ShownPart, ThemeProp } from "./contract";

// ---------------------------------------------------------------------------------------
// Values. Numbers are whole. Units, unless a comment says otherwise:
// - lengths, ratios, amounts and values shown: thousandths (1500 is 1.5);
// - percentages: thousandths of a per cent (50000 is 50 %);
// - angles: thousandths of a degree;
// - times: milliseconds.
// What is not set is left out: `null` is refused in a design.
// ---------------------------------------------------------------------------------------

/** `[a-z][a-z0-9_]*`, at most 32 long: a name given to a site colour, size, type style or shared style. */
export type SiteName = string;
export type ColourToken = "text" | "muted" | "background" | "surface" | "accent" | "accent_text" | "link";
/** `opacity` in thousandths; `hex` is `#rrggbb` or `#rrggbbaa`, lower case. */
export type Colour = { token: ColourToken; opacity?: number } | { site: SiteName; opacity?: number } | { hex: string };
export type FontChoice = { token: "body" | "heading" | "code" } | { site: SiteName };

export type Unit = "px" | "rem" | "em" | "%" | "vw" | "vh" | "ch";
/** `length` in thousandths of `unit`; `size` a named size. */
export type PlainLength = { length: number; unit: Unit } | { size: SiteName };
/** `between`: smallest, wanted, largest. */
export type Length = PlainLength | { between: [PlainLength, PlainLength, PlainLength] };
export type AutoLength = Length | { auto: true };
/** One for all; block and inline; or block start, inline end, block end, inline start (never left and right). */
export type Sides<T> = [T] | [T, T] | [T, T, T, T];
/** One for all; or start-start, start-end, end-end, end-start. */
export type Corners<T> = [T] | [T, T, T, T];

/** `at` in thousandths of a per cent. */
export interface Stop {
  colour: Colour;
  at: number;
}
/** `angle` in thousandths of a degree. */
export interface LinearGradient {
  angle: number;
  stops: Stop[];
}
/** `x` and `y` in thousandths of a per cent. */
export interface RadialGradient {
  shape?: "circle" | "ellipse";
  x?: number;
  y?: number;
  stops: Stop[];
}
/** A picture behind a part: drawn as an `<img>`, never written to CSS. `x` and `y` in thousandths of a per cent. */
export interface BackgroundPicture {
  file: string;
  fit?: "cover" | "contain" | "repeat";
  x?: number;
  y?: number;
  still?: "yes" | "no";
}
/**
 * A film behind a part, without sound; `picture` is shown in its place. It begins again unless `loop` is
 * `no`. `start` and `end` in seconds. On the screens of `not_on` there is only the picture.
 */
export interface BackgroundFilm {
  file: string;
  picture?: string;
  loop?: "yes" | "no";
  start?: number;
  end?: number;
  not_on?: DeviceName[];
}
/** Two to ten pictures that take turns, each for `every` milliseconds. */
export interface BackgroundSlideshow {
  files: string[];
  every: number;
  how?: "fade" | "slide";
  zooms?: "yes" | "no";
}
/**
 * The first layer is on top; a colour may only be the last. One film or slideshow, and only in the plain look
 * of a whole `box`, `group` or `columns`, the same on every screen.
 */
export type BackgroundLayer = { colour: Colour } | { linear: LinearGradient } | { radial: RadialGradient } | { picture: BackgroundPicture } | { film: BackgroundFilm } | { slideshow: BackgroundSlideshow };
export type ShadowLayer =
  | { size: SiteName }
  | { drawn: { inside?: "yes" | "no"; x: Length; y: Length; blur: Length; spread?: Length; colour: Colour } };
/** Amounts in thousandths, `hue` in thousandths of a degree. */
export type Effect =
  | { blur: Length }
  | { brightness: number }
  | { contrast: number }
  | { saturation: number }
  | { hue: number }
  | { grey: number }
  | { sepia: number }
  | { invert: number };
/** Turns and skews in thousandths of a degree, scales in thousandths. */
export type Movement =
  | { depth: Length }
  | { move: { x: Length; y: Length } }
  | { turn: number }
  | { turn_x: number }
  | { turn_y: number }
  | { scale: { x: number; y: number } }
  | { skew: { x: number; y: number } };
/** In thousandths of a per cent. */
export interface Point {
  x: number;
  y: number;
}

// ---------------------------------------------------------------------------------------
// Looks
// ---------------------------------------------------------------------------------------

type Along = "start" | "centre" | "end";

/** Every property of the table, with its value. */
export interface Look {
  layout?: "block" | "column" | "column_reverse" | "row" | "row_reverse" | "grid";
  grid_columns?: { equal: number } | { shares: number[] } | { fit: Length };
  grid_rows?: { equal: number } | { shares: number[] };
  grid_flow?: "row" | "column" | "row_dense" | "column_dense";
  /** One for both, or between rows and between columns. */
  gap?: [Length] | [Length, Length];
  align?: Along | "stretch" | "baseline";
  spread?: Along | "between" | "around" | "evenly";
  cells?: Along | "stretch";
  lines?: Along | "stretch" | "between" | "around";
  wrap?: "yes" | "no";
  align_self?: Along | "stretch" | "baseline";
  spread_self?: Along | "stretch";
  order?: number;
  grow?: number;
  shrink?: number;
  basis?: AutoLength;
  column_span?: number;
  row_span?: number;
  width?: AutoLength;
  min_width?: AutoLength;
  max_width?: Length;
  height?: AutoLength;
  min_height?: AutoLength;
  max_height?: Length;
  /** Whole numbers, as in 16 to 9. */
  proportion?: { width: number; height: number };
  overflow?: "shown" | "hidden" | "scrolled";
  padding?: Sides<Length>;
  margin?: Sides<AutoLength>;
  position?: "normal" | "relative" | "absolute" | "fixed" | "sticky";
  inset?: Sides<AutoLength>;
  stack?: number;
  type?: SiteName;
  font?: FontChoice;
  font_size?: Length;
  font_weight?: number;
  font_style?: "upright" | "italic";
  letter_case?: "typed" | "upper" | "lower" | "words";
  /** Thousandths of the letter size. */
  line_height?: number;
  letter_spacing?: Length;
  word_spacing?: Length;
  text_align?: Along | "justified";
  text_line?: "none" | "under" | "through" | "over";
  text_wrap?: "normal" | "balanced" | "pretty";
  text_columns?: number;
  text_direction?: "across" | "down" | "down_start";
  list_mark?: "none" | "disc" | "circle" | "square" | "number";
  /** Of a first letter: beside the lines after it. */
  drop?: "yes" | "no";
  text_colour?: Colour;
  text_outline?: { width: Length; colour: Colour };
  text_shadow?: { x: Length; y: Length; blur: Length; colour: Colour }[];
  background?: BackgroundLayer[];
  text_fill?: { linear: LinearGradient } | { radial: RadialGradient };
  border_style?: "none" | "solid" | "dashed" | "dotted" | "double";
  border_width?: Sides<Length>;
  border_colour?: Colour;
  radius?: Corners<Length>;
  shadow?: ShadowLayer[];
  /** Thousandths. */
  opacity?: number;
  filter?: Effect[];
  backdrop?: Effect[];
  blend?:
    | "normal" | "multiply" | "screen" | "overlay" | "darken" | "lighten" | "colour_dodge" | "colour_burn"
    | "hard_light" | "soft_light" | "difference" | "exclusion" | "hue" | "saturation" | "colour" | "luminosity";
  transform?: Movement[];
  anchor_point?: Point;
  shape?: "none" | "circle" | "ellipse" | "triangle" | "diamond" | "hexagon" | "slope";
  /** Milliseconds. */
  speed?: { time: number; delay?: number; easing?: "even" | "soft" | "soft_start" | "soft_end" | "soft_both" };
  picture_fit?: "cover" | "contain" | "fill" | "none";
  picture_point?: Point;
}

export type PropertyName = keyof Look;
/** A device's name as the site's devices give it (`tablet`, `phone`…); the wide screen is `wide`. */
export type DeviceName = string;
/** The looks that differ on a device; what is not named is taken from the next wider one. */
export type PerDevice = Partial<Record<DeviceName, Look>>;
export type StateLook = Look & { at?: PerDevice };
export type LookState = "hover" | "focus" | "active" | "selected";

/** One area of a part. A look for keyboard focus may not use what could hide the focus ring. */
export interface AreaStyles extends Partial<Record<LookState, StateLook>> {
  base?: Look;
  at?: PerDevice;
}

// ---------------------------------------------------------------------------------------
// The design stored beside a composition's parts
// ---------------------------------------------------------------------------------------

export type BoxElement = "div" | "section" | "header" | "footer" | "article" | "aside" | "nav" | "main";

/** Conditions of `[[pieces]]` (interface 0.3), decided by the server; all must hold. */
export interface PartConditions {
  signed_in?: boolean;
  roles?: string[];
  languages?: string[];
  from?: string;
  until?: string;
}

/** A drawing repeated along a line (`drawings.patterns` of the table); height and weight of the strokes in whole pixels. */
export interface LinePattern {
  name: "wave" | "zigzag" | "dots" | "scallops";
  height: number;
  weight: number;
}

/** A shape over a part's edge (`drawings.edges` of the table). Flags are `true` or left out. */
export interface PartEdge {
  shape: "slope" | "curve" | "wave" | "triangle" | "zigzag" | "steps";
  /** Start and end changed over. */
  turned?: true;
  /** Filled where it would be open. */
  inverted?: true;
  /** Over what is in the part, not under it. */
  in_front?: true;
}
export interface PartEdges {
  top?: PartEdge;
  bottom?: PartEdge;
}

/** `name` is one of the core's effects; times in milliseconds. */
export interface PartMotion {
  name: string;
  when: "seen" | "load";
  time?: number;
  delay?: number;
  /** Each part inside starts this much after the one before. */
  each?: number;
  not_on?: DeviceName[];
}

/** One or both: movement while the part passes through the window, and as it goes out at the top (names of `drawings` in the table). */
export interface PartScroll {
  follows?: string;
  leaves?: string;
  /** 1 to 3; 2 when left out. */
  strength?: number;
  not_on?: DeviceName[];
}

export interface PartDesign {
  /** Shown in the structure list. */
  name?: string;
  anchor?: string;
  element?: BoxElement;
  /** Read by screen readers. */
  label?: string;
  hide_on?: DeviceName[];
  motion?: PartMotion;
  scroll?: PartScroll;
  /** Leans towards the mouse. */
  tilts?: boolean;
  conditions?: PartConditions;
  /** Of an `image`: loaded before others, or when it comes near the window. Left out, its place on the page decides. */
  loads?: "first" | "late";
  /** Of a `separator`: its line, drawn. */
  pattern?: LinePattern;
  /** Of a `box` or a `group`; their colour and height are those of the areas `edge_top` and `edge_bottom`. */
  edges?: PartEdges;
  /** Shared styles of the site, put on the part as a whole. */
  shared?: SiteName[];
  /** By area (`self`, and the areas `properties.json` lists for the kind). */
  styles?: Partial<Record<string, AreaStyles>>;
}

export type ToTop = "none" | "arrow" | "words" | "ring";

export interface PageDesign {
  frame?: "theme" | "full_width" | "blank";
  hide_title?: boolean;
  /** A line at the top of the window that fills as the page is read. */
  reading_bar?: boolean;
  /** The button back to the top; the site's when left out. */
  to_top?: ToTop;
  /** Scrolling comes to rest at the beginning of a box at the top of the page when it is near. */
  snaps?: boolean;
  /** A list of those boxes at the side of the window, a dot each. */
  dots?: boolean;
  /** The one area of the page itself: `page.self` in the table's kinds. */
  styles?: AreaStyles;
}

export interface OwnDesign {
  version: 1;
  /** "Show without design": kept, and not drawn. Conditions still apply. `true`, or left out. */
  off?: true;
  page?: PageDesign;
  /** By part id. An id may be `__proto__` or `constructor`: never copy these into a plain `{}`, use a `Map`. */
  parts?: Record<string, PartDesign>;
}

/** A translation that shows the original's design. */
export interface FollowedDesign {
  version: 1;
  follow: true;
}

export type Design = OwnDesign | FollowedDesign;

// ---------------------------------------------------------------------------------------
// Kinds of part a designed field may hold beside the twelve of `Part`. Parts inside a part are
// always in `parts`, `columns[].parts` or `items[].parts`: one walk finds them all.
// Ids (1 to 32 of `a-z`, `0-9`, `_`, `-`) are unique in the whole composition, those of items
// (tabs, panels, slides, sides, pictures) and those of parts together.
// ---------------------------------------------------------------------------------------

export type LinkTarget =
  | { path: string }
  | { web: string }
  | { email: string }
  | { phone: string }
  | { anchor: string }
  | { file: string }
  | { item: { entity_type: string; id: string } };
export type LinkChoice = LinkTarget & { new_tab?: boolean; rel?: ("nofollow" | "sponsored")[] };

/** An icon of the core's set, or of an installed one. */
export interface IconChoice {
  set?: string;
  name: string;
}
export type Tone = "information" | "success" | "warning" | "error";
/** What designed fields add to the marks there are now. */
export type DesignedMark = Mark | "underline" | "strike" | "raised" | "lowered";
/**
 * A run of a designed field. `colour` is a colour of the theme by name, drawn by a fixed class of
 * the core's stylesheet; like the marks, only where the text format allows it.
 */
export type DesignedRun = Omit<Run, "marks"> & { marks?: DesignedMark[]; colour?: ColourToken };
/** `Kind` with designed runs wherever it has runs. */
type WithDesignedRuns<Kind> = Kind extends unknown ? { [Key in keyof Kind]: DesignedRuns<Kind[Key]> } : never;
type DesignedRuns<Value> = Value extends Run[] ? DesignedRun[] : Value extends Run[][] ? DesignedRun[][] : Value extends Run[][][] ? DesignedRun[][][] : Value;

export interface PartItem {
  id: string;
  title: string;
  icon?: IconChoice;
  parts: DesignedPart[];
}

/** Another picture of the same thing on the device `on` and narrower ones. */
export interface SmallPicture {
  file: string;
  on: DeviceName;
}

interface CodeExtras {
  file_name?: string;
  numbers?: boolean;
  copies?: boolean;
}

/** How the lines of an icon are drawn. `time` in milliseconds, not for `scroll`; `again`: each time it comes into view. */
export interface Draws {
  when: "seen" | "load" | "hover" | "scroll";
  time?: number;
  again?: boolean;
  /** Its surface is tinted from the start, or once its lines are there. */
  filled?: "before" | "after";
}

type Kind<Name extends string, Content> = { kind: Name; id: string } & Content;

export type NewPart =
  // Layout
  | Kind<"box", { parts: DesignedPart[]; link?: LinkChoice }>
  | Kind<"spacer", object>
  // Basic
  | Kind<"button", { text: string; link?: LinkChoice; icon?: IconChoice; icon_after?: boolean; second_text?: string }>
  | Kind<"icon", { icon: IconChoice; alt?: string; link?: LinkChoice; draws?: Draws }>
  /** An entry without an icon has the core's mark. */
  | Kind<"icon_list", { items: { id: string; icon?: IconChoice; text: DesignedRun[] }[] }>
  | Kind<
      "video",
      {
        source: { file: string } | { outside: "youtube" | "vimeo" | "dailymotion"; code: string };
        title: string;
        picture?: string;
        captions?: string;
        loop?: boolean;
        muted?: boolean;
        /** Own files only: muted, with a pause button, never with reduced motion. */
        plays_itself?: boolean;
        /** Goes on in a corner of the window once it plays and is scrolled past; a video of this site alone, not with `opens_large`. */
        corner?: boolean;
        opens_large?: boolean;
        /** Seconds. */
        start?: number;
        end?: number;
      }
    >
  | Kind<"audio", { file: string; title: string }>
  | Kind<"shape_text", { text: string; line: "wave" | "arc" | "circle" | "straight" | "oval" | "spiral"; /** Thousandths of a per cent along the line. */ start?: number; reversed?: boolean; link?: LinkChoice }>
  | Kind<"notice", { tone: Tone; title?: string; text: DesignedRun[]; closes?: boolean }>
  // With parts inside
  | Kind<"tabs", { label: string; items: PartItem[]; at_side?: boolean; /** The titles on a ring round what is open, 8 at most; not with the other two. */ ring?: boolean; folds_on?: DeviceName }>
  /** `strips`: beside one another, the open one wide, each over its `picture`. */
  | Kind<"accordion", { items: (PartItem & { open?: boolean; picture?: string })[]; level: HeadingLevel | null; one_open?: boolean; questions?: boolean; strips?: boolean }>
  /** `plays_every` in milliseconds. `across`: slides beside one another, 1 to 6. */
  | Kind<"slides", { label: string; items: PartItem[]; arrows?: boolean; dots?: boolean; loop?: boolean; plays_every?: number; across?: number; across_on?: Partial<Record<DeviceName, number>> }>
  /** Exactly two items: front and back. */
  | Kind<"flip", { items: [PartItem, PartItem]; turns: "sideways" | "upwards" }>
  | Kind<"side_panel", { button: string; icon?: IconChoice; side: "start" | "end"; label: string; parts: DesignedPart[] }>
  | Kind<"hint", { text: string; parts: DesignedPart[] }>
  // Values: numbers in thousandths, `progress` in thousandths of a per cent, a counter's `time` in milliseconds
  | Kind<"counter", { from: number; to: number; decimals?: number; before?: string; after?: string; label?: string; time?: number }>
  | Kind<"progress", { value: number; label: string; form: "bar" | "ring" | "half_ring" }>
  | Kind<"rating", { value: number; of: number; icon?: IconChoice; label?: string }>
  | Kind<"countdown", { until: string; units: ("days" | "hours" | "minutes" | "seconds")[]; then: { hide: true } | { text: DesignedRun[] } | { link: LinkChoice } }>
  | Kind<"chart", { form: "pie" | "ring" | "bars"; title: string; rows: { label: string; value: number; colour?: Colour }[] }>
  // Media
  | Kind<"gallery", { items: { id: string; file: string; alt: string; caption?: DesignedRun[]; groups?: string[] }[]; opens_large?: boolean; at_first?: number }>
  /** `start` in thousandths of a per cent. */
  | Kind<"compare", { before: { file: string; alt: string; label: string }; after: { file: string; alt: string; label: string }; start?: number }>
  /** Latitude and longitude in millionths of a degree. */
  | Kind<"map", { places: { name: string; latitude: number; longitude: number; text?: string }[]; zoom: number }>
  // Live: filled in by the server for each viewer
  | Kind<
      "listing",
      {
        listing: string;
        limit?: number;
        /** Without one, entries are as the listing's own page shows them. */
        layout?: ListingLayout;
        /** Cards in a row where there is room. */
        across?: number;
        /** What each entry shows, in this order. */
        shows?: EntryPart[];
        pages?: "numbered" | "more";
        /** Said when there is nothing to show. */
        empty?: string;
      }
    >
  | Kind<"menu", { menu: string; down?: boolean; button_on?: DeviceName; marked?: "line" | "filled" }>
  | Kind<"terms", { vocabulary: string; counts?: boolean }>
  | Kind<"search", { label?: string; behind_icon?: boolean }>
  | Kind<"trail", { between?: IconChoice; icon?: IconChoice }>
  | Kind<"site", { shows: "logo" | "name" | "slogan"; links_home?: boolean }>
  | Kind<"item", { field: string; level?: HeadingLevel }>
  | Kind<"piece", { plugin: string; name: string; settings?: Record<string, PieceSetting>; parts?: DesignedPart[] }>
  // Words that change
  | Kind<"changing_text", { before?: string; words: string[]; after?: string; how: "typed" | "faded" | "slid"; level?: HeadingLevel; loop?: boolean }>;

/** `ticker`: past in one line, without `pages`. */
export type ListingLayout = "list" | "cards" | "timeline" | "ticker";
export type EntryPart = "picture" | "title" | "date" | "author" | "text" | "more";

export type HeadingLevel = 1 | 2 | 3 | 4 | 5 | 6;

/** The kinds there are now, with what designed fields add to them (left out when unset). */
export type DesignedPart =
  | WithDesignedRuns<Exclude<Part, { kind: "heading" | "image" | "group" | "columns" | "separator" | "list" | "code" | "piece" }>>
  /** `level: 0` is a heading's look without a heading's meaning. */
  | (WithDesignedRuns<Extract<Part, { kind: "heading" }>> & { link?: LinkChoice })
  /** `icon`: the mark before every entry. */
  | (WithDesignedRuns<Extract<Part, { kind: "list" }>> & { icon?: IconChoice })
  /** The name is shown above it; `copies`: with a button that does. */
  | (Extract<Part, { kind: "code" }> & CodeExtras)
  /** Words in the middle of the line, and an icon before them. */
  | (Extract<Part, { kind: "separator" }> & { text?: string; icon?: IconChoice })
  | (WithDesignedRuns<Extract<Part, { kind: "image" }>> & { link?: LinkChoice; opens_large?: boolean; small?: SmallPicture })
  | (Omit<Extract<Part, { kind: "group" }>, "parts"> & { parts: DesignedPart[] })
  | (Omit<Extract<Part, { kind: "columns" }>, "columns"> & { columns: { parts: DesignedPart[] }[] })
  | NewPart;
export type DesignedKind = DesignedPart["kind"];

export interface DesignedComposition extends Omit<CompositionValue, "parts"> {
  parts: DesignedPart[];
  design?: Design;
}

// ---------------------------------------------------------------------------------------
// What a public page is sent: parts already decided for the viewer, with class names. The
// design itself never leaves the server.
// ---------------------------------------------------------------------------------------

export interface ShownLook {
  /** Class names of the part as a whole. */
  class?: string;
  /** Class names of its other areas. */
  areas?: Partial<Record<string, string>>;
  element?: BoxElement;
  anchor?: string;
  label?: string;
  motion?: ShownMotion;
  scroll?: ShownScroll;
  tilts?: boolean;
  loads?: "first" | "late";
  pattern?: LinePattern;
  edges?: PartEdges;
  /** What is behind the part, bottom first. */
  behind?: ShownBehind[];
}

type ImageNode = Extract<RenderNode, { kind: "image" }>;
/** Widths of the window in pixels, both included; with neither, every width. */
export interface WindowRange {
  min?: number;
  max?: number;
}
/** A device of the site and the widths its looks hold for. */
export interface Screen extends WindowRange {
  on: DeviceName;
}
/** `not_on`: the ranges of the devices that were chosen, as `hide_on` has them. */
export type ShownMotion = Omit<PartMotion, "not_on"> & { not_on?: WindowRange[] };
/** `not_on` as in {@link ShownMotion}. */
export type ShownScroll = Omit<PartScroll, "not_on"> & { not_on?: WindowRange[] };
/** `not_on` as in {@link ShownMotion}. */
export type ShownFilm = Omit<BackgroundFilm, "picture" | "not_on"> & { picture?: ImageNode; not_on?: WindowRange[] };
export type ShownSlideshow = Omit<BackgroundSlideshow, "files"> & { nodes: ImageNode[] };
export type ShownBehind = { node: ImageNode; picture: BackgroundPicture } | { film: ShownFilm } | { slideshow: ShownSlideshow };

/** In windows up to `max` pixels wide: the limit of the device that was chosen. Left out when the site has no such device. */
export interface ShownSmall {
  node: ImageNode;
  max: number;
}

/** A link as shown: the server has resolved it, and the component checks it again. */
export interface ShownLink {
  href: string;
  new_tab?: boolean;
  rel?: ("nofollow" | "sponsored")[];
}
export interface ShownItem {
  title: string;
  icon?: IconChoice;
  open?: boolean;
  picture?: string;
  parts: ShownDesignedPart[];
}

/**
 * A shown part of a new kind: the stored part with `kind` as `part`, without its id, parts and
 * links in their shown form. WP3 (which makes them) and WP4, WP5 and WP11 (which draw them) add
 * what a kind's files, listings and pieces resolve to. `folds_on`: the
 * device with its widths. `over`: the moment of a countdown had passed when the page was made.
 */
type Shown<Stored> = Stored extends { kind: infer Name }
  ? { part: Name } & {
      [Key in keyof Omit<Stored, "kind" | "id">]: Key extends "parts" ? ShownDesignedPart[] : Key extends "link" ? ShownLink : Key extends "folds_on" ? Screen : Key extends "then" ? ShownAfterwards : Key extends "items" ? (Name extends "gallery" | "icon_list" ? Stored["items" & keyof Stored] : ShownItem[]) : Omit<Stored, "kind" | "id">[Key];
    } & (Name extends "countdown" ? { over?: boolean } : unknown)
  : never;
type ShownAfterwards = { hide: true } | { text: DesignedRun[] } | { link: ShownLink };
type ShownHolder = { part: "columns"; columns: ShownDesignedPart[][] } | { part: "group"; label?: string; parts: ShownDesignedPart[] };
type ShownPlain =
  | WithDesignedRuns<Exclude<ShownPart, { part: "columns" | "group" | "heading" | "media" | "separator" | "list" | "code" }>>
  | (WithDesignedRuns<Extract<ShownPart, { part: "heading" }>> & { link?: ShownLink })
  | (WithDesignedRuns<Extract<ShownPart, { part: "list" }>> & { icon?: IconChoice })
  | (Extract<ShownPart, { part: "code" }> & CodeExtras)
  | (Extract<ShownPart, { part: "separator" }> & { text?: string; icon?: IconChoice })
  | (WithDesignedRuns<Extract<ShownPart, { part: "media" }>> & { link?: ShownLink; opens_large?: boolean; small?: ShownSmall });
/** The kinds the server fills in for each viewer (`corlith_kernel::design::live`). */
export type LiveKind = "listing" | "menu" | "terms" | "search" | "trail" | "site" | "item" | "piece";
type Chosen<Name extends LiveKind> = Omit<Extract<NewPart, { kind: Name }>, "kind" | "id">;

/** One item of a listing, beside its tree in `displays`. */
export interface ShownEntry {
  id: string;
  title: string;
  language: string;
  datetime?: string;
  /** The author's public name and page, while the site shows them. */
  author?: string;
  author_url?: string;
  /** The first words of its page, where its summary has no text. */
  words?: string;
}
export interface ShownListing extends RenderContext {
  listing: Pick<ListingDescription, "name" | "title" | "show" | "empty_text">;
  /** The id of the element its later pages are shown from. */
  place: string;
  items: ShownEntry[];
  displays: Record<string, RenderTree>;
  /** Addresses of the pages before and after, relative to the page's own. */
  paging?: { number: number; of?: number; previous?: string; next?: string };
  /** The listing's own page, when it has more than can be reached here. */
  rest?: string;
}
export interface ShownTerm {
  title: string;
  href: string;
  count?: number;
  terms?: ShownTerm[];
}
export type ShownLive =
  | ({ part: "listing"; found: ShownListing } & Omit<Chosen<"listing">, "listing" | "limit">)
  /** Its links are in the page's `layout`. */
  | ({ part: "menu"; label: string } & Chosen<"menu">)
  | { part: "terms"; terms: ShownTerm[] }
  | ({ part: "search"; action: string } & Chosen<"search">)
  | ({ part: "trail" } & Chosen<"trail">)
  /** `text`: the name, also for a logo, or the slogan. */
  | ({ part: "site"; text: string; link?: ShownLink } & Chosen<"site">)
  /** The item's title, date or author, or a field of its type as `found`. */
  | { part: "item"; level?: HeadingLevel; text?: string; link?: ShownLink; datetime?: string; found?: RenderContext & { display: RenderTree } }
  /** What a package answered: checked by the server, and again by what draws it. */
  | ({ part: "piece" } & PluginPieceContent);

export type ShownDesignedPart = (ShownPlain | ShownHolder | Shown<Exclude<NewPart, { kind: LiveKind }>> | ShownLive) & { look?: ShownLook };

/** In the page's shared data when a page has a design: linked after the theme's sheets. */
export interface PageStyles {
  /** `/design-styles/site/<fingerprint>.css`, then one for each designed block and the page. */
  sheets: string[];
  frame: "theme" | "full_width" | "blank";
  hide_title: boolean;
  reading_bar: boolean;
  snaps?: boolean;
  dots?: boolean;
  /** Left out where the page has no design of its own and the site decides (`SiteLayout.to_top`). */
  to_top?: ToTop;
  /** The class of the page itself. */
  class?: string;
}

// ---------------------------------------------------------------------------------------
// Site styles (`design.site`)
// ---------------------------------------------------------------------------------------

export interface Device {
  name: DeviceName;
  /** The widest (or, for larger screens, `min`: the narrowest) window it means, in pixels. */
  max?: number;
  min?: number;
}

export interface SiteStyles {
  version: 1;
  colours: { name: SiteName; title: string; colour: { hex: string } }[];
  fonts: { name: SiteName; title: string; family: string }[];
  type_styles: { name: SiteName; title: string; font: FontChoice; look: Pick<Look, "font_size" | "font_weight" | "line_height"> }[];
  sizes: { name: SiteName; title: string; scale: "size" | "radius"; length: Length }[];
  /** In order: of two on one part the later wins. */
  shared: { name: SiteName; title: string; styles: AreaStyles }[];
  elements: Partial<Record<"heading" | "text" | "link" | "button" | "image" | "field", AreaStyles>>;
  devices: Device[];
  /** On designed pages that do not say otherwise. */
  to_top?: ToTop;
  /** Kinds, and packages' pieces as `plugin/name`, that designers are not offered. */
  parts_off?: string[];
}

// ---------------------------------------------------------------------------------------
// The editor
// ---------------------------------------------------------------------------------------

/** `slot`: which column or item of the parent (0 where it has only `parts`). `parent: null` is the page. */
export interface Place {
  parent: string | null;
  slot: number;
  index: number;
}

/** Where a value belongs: undefined `state` is the plain look, undefined `device` the wide screen. */
export interface StyleTarget {
  part: string | null;
  area: string;
  state?: LookState;
  device?: DeviceName;
}

/**
 * Every change of a document. Applying one gives its own reverse; menus, keys, dragging, paste,
 * undo and tests use nothing else. A removed part takes its `design.parts` entries with it.
 */
export type Command =
  | { do: "insert"; place: Place; parts: DesignedPart[]; design: Record<string, PartDesign> }
  | { do: "remove"; ids: string[] }
  | { do: "move"; ids: string[]; to: Place }
  | { do: "set_content"; id: string; part: DesignedPart }
  | { do: "set_style"; target: StyleTarget; values: { [Name in PropertyName]?: Look[Name] | null } }
  | { do: "set_part"; id: string; values: { [Key in Exclude<keyof PartDesign, "styles">]?: PartDesign[Key] | null } }
  | { do: "set_page"; values: { [Key in Exclude<keyof PageDesign, "styles">]?: PageDesign[Key] | null } }
  /** "Show without design": the looks are kept and not drawn. */
  | { do: "set_off"; off: boolean }
  /** Several as one step of undo. */
  | { do: "together"; name: string; commands: Command[] };

/** One entry of the add list. */
export type OfferedPart =
  | { kind: Exclude<DesignedKind, "piece"> }
  | ({ kind: "piece"; name: string } & Omit<PluginPieceChoice, "name">);

/** Props of `Admin/Design/Edit`. */
/** What is round the page for a visitor who is not signed in, for the canvas. */
export interface PageRound {
  layout: Layout;
  /** The content type's label. */
  subtype: string;
  /** The byline, when the site shows one. */
  owner: string | null;
  owner_url?: string;
  created_at: string;
}

export interface DesignEditProps {
  item: { entity_type: string; subtype: string; id: string; title: string; published: boolean; language: string };
  field: string;
  /** The revision the edit starts from: publishing over a newer one is refused. */
  revision_id: string;
  value: DesignedComposition;
  /** The original's design, for a translation that follows it. */
  followed: OwnDesign | null;
  working_copy: { value: DesignedComposition; updated_at: string; conflict: boolean } | null;
  /** When the account's draft of the item was last saved, also one that changes only other fields. */
  draft_saved_at: string | null;
  /** The public page's sheets, for the canvas: Corlith's own first, then token, theme and site sheets. */
  canvas: { app: string; sheets: string[]; theme: ThemeProp; /** By id: the files the page and the working copy show. */ files: Record<string, FileView>; round: PageRound };
  /** Not `site`: every page has that already, with the site's name. */
  site_styles: SiteStyles;
  offered: OfferedPart[];
  /** The marks and links the field's text format allows, for editing in place. */
  text: Pick<CompositionRules, "marks" | "links">;
  /** What the account kept of how it likes the editor (`design/prefs`). */
  prefs: Record<string, unknown>;
  /** The look new parts of a kind start with, by kind: a copied look each (`design/own`). */
  defaults: Record<string, unknown>;
  /** Without `design.use` only content may change. */
  may: { design: boolean; overlay: boolean; site_styles: boolean; starters: boolean };
}
