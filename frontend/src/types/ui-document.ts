/**
 * The declarative UI a plugin route returns instead of shipping JavaScript.
 *
 * Mirrors the serde types in `sdk/corlith-plugin-sdk/src/ui.rs` (the single definition,
 * shared by the SDK and the host). Nodes are tagged by `type`, inputs by `kind`, both in
 * snake_case; `Form` is a newtype variant, so its fields sit beside `type: "form"`.
 *
 * The host validates documents before they reach the browser, but the renderer still
 * re-checks every value at runtime and treats every string as text.
 */

export type UiNoticeLevel = "info" | "success" | "warning" | "error";

export interface UiKeyValue {
  key: string;
  value: string;
}

export interface UiSelectOption {
  value: string;
  label: string;
}

export interface UiAction {
  label: string;
  action: UiHref;
  confirm?: string;
  danger?: boolean;
  /** Behind the row's "More". */
  more?: boolean;
  /** Added by the host to every action and form that is sent. */
  ticket?: string;
}

export interface UiPicture {
  src: string;
  alt: string;
  caption?: string;
}

export interface UiPanel {
  title: string;
  children: UiNode[];
}

export type UiPlace = "top_left" | "top" | "top_right" | "left" | "centre" | "right" | "bottom_left" | "bottom" | "bottom_right";

export type UiFrequency = { every: "page" | "session" | "once" } | { every: "days"; days: number };

export type UiTrigger =
  | { on: "delay"; seconds: number }
  | { on: "scroll"; percent: number }
  | { on: "exit" }
  | { on: "click"; text: string };

export type UiInput =
  | { kind: "text"; value?: string; max_length?: number }
  | { kind: "textarea" | "email" | "url" | "tel" | "time" | "datetime"; value?: string }
  | { kind: "number"; value?: number; min?: number; max?: number }
  | { kind: "checkbox"; checked?: boolean }
  | { kind: "select" | "radio"; options: UiSelectOption[]; value?: string }
  | { kind: "checkboxes"; options: UiSelectOption[]; values?: string[] }
  | { kind: "hidden"; value: string }
  | { kind: "date"; value?: string; min?: string; max?: string }
  | { kind: "file"; accept: string[]; max_bytes: number; max_files?: number }
  | { kind: "rating"; max: number; value?: number }
  | { kind: "password" | "signature" }
  | { kind: "item"; entity_type: string; value?: string }
  | { kind: "range"; min: number; max: number; step: number; value?: number }
  | { kind: "colour"; value?: string }
  | { kind: "masked"; mask: string; value?: string }
  /** In the administration only. */
  | { kind: "account"; value?: string }
  | { kind: "connection"; connection: string }
  | { kind: "note" }
  | { kind: "repeat"; fields: UiFormField[]; min?: number; max: number };

export interface UiShowIf {
  field: string;
  is: "equal" | "not_equal" | "at_least" | "at_most" | "filled" | "empty";
  value?: string;
}

export interface UiFormField {
  /** Lowercase letter first, then lowercase letters, digits or `_`; unique in the form. */
  name: string;
  label: string;
  description?: string;
  required?: boolean;
  input: UiInput;
  placeholder?: string;
  show_if?: UiShowIf[];
  layout?: { width?: "whole" | "half" | "third" | "two_thirds"; size?: "full" | "medium" | "small"; arrange?: "list" | "inline" | "two" | "three"; label_hidden?: boolean };
  /** Of a `number`, from `min` or 0. */
  step?: number;
  readonly?: boolean;
  /** Of a `select`. */
  searchable?: boolean;
  /** By the value of the option; the host adds `lines` to an `icon`. */
  marks?: Record<string, { picture?: string; icon?: string; lines?: string }>;
  /** Of `text` and `textarea`. */
  count?: boolean;
  /** Of `email`. */
  suggest?: boolean;
  /** Words of the description, or of a checkbox's label, that lead somewhere. */
  links?: { text: string; href: UiHref }[];
}

/** Relative to the plugin mount (`/plugins/<id>/`), or a path of the site. */
export type UiHref = string;

export interface UiForm {
  type: "form";
  action: UiHref;
  /** Defaults to `POST`. */
  method?: "GET" | "POST";
  fields: UiFormField[];
  submit_label: string;
  steps?: { title: string; fields: string[] }[];
  /** Amounts in minor units. */
  totals?: { label: string; currency: string; base?: number; terms: { field: string; each?: number; prices?: Record<string, number> }[] }[];
  /** Side by side, for filters; `GET` only. After `more_after` fields the rest are folded away. */
  compact?: boolean;
  more_after?: number;
  /** The button is plain, not filled. */
  quiet?: boolean;
  /** Added by the host: what it will hold the answers to, and which form they belong to. */
  ticket?: string;
  key?: string;
  /** `FormLook`: the names in `lib/formLook.ts`. */
  look?: Record<string, string>;
}

/** One entry of a `thread`, with its answers. */
export interface UiEntry {
  name?: string;
  href?: UiHref;
  time?: { at: string; show?: "date_time" | "date" | "relative"; href?: UiHref };
  mark?: string;
  detail?: string;
  picture?: UiPicture;
  children?: UiNode[];
  /** Buttons, and forms whose fields are all hidden. */
  actions?: UiNode[];
  opened?: UiNode[];
  answers?: UiEntry[];
  rest?: { text: string; href: UiHref };
}

/** A link of a `links` node. */
export interface UiRowLink {
  text: string;
  href: UiHref;
  icon?: string;
  /** Added by the host. */
  lines?: string;
  icon_only?: boolean;
  button?: "primary" | "secondary" | "danger";
  current?: boolean;
}

export type UiNode =
  | { type: "heading"; /** 1–6 */ level: number; text: string }
  | { type: "text"; text: string }
  | { type: "rich_text"; text: string; /** Rendered and sanitised by the host. */ html?: { safe_html: string } }
  | { type: "key_value"; items: UiKeyValue[] }
  | {
      type: "table";
      columns: string[];
      rows: string[][];
      sortable?: boolean;
      filterable?: boolean;
      actions?: UiAction[][];
      bulk?: { field: string; ids: string[]; actions: UiAction[]; chosen?: string[] };
    }
  | { type: "notice" | "badge"; level: UiNoticeLevel; text: string }
  | { type: "link"; text: string; href: UiHref }
  | { type: "icon"; icon: string; /** Added by the host. */ lines?: string; text?: string; label?: string; size?: "small" | "medium" | "large" }
  | { type: "links"; label: string; links: UiRowLink[]; stacked?: boolean }
  | { type: "button"; text: string; href: UiHref; style?: "primary" | "secondary" | "danger" }
  | UiForm
  | { type: "section"; title?: string; children: UiNode[] }
  | ({ type: "image" } & UiPicture)
  | { type: "gallery"; images: UiPicture[]; viewer?: boolean }
  | { type: "rating"; value: number; max: number; count?: number }
  | { type: "quote"; text: string; title?: string; name?: string; detail?: string; href?: UiHref; source?: string; picture?: UiPicture; rating?: number }
  | { type: "person"; name: string; href?: UiHref; role?: string; text?: string; picture?: UiPicture; links?: UiRowLink[] }
  | { type: "thread"; label?: string; entries: UiEntry[] }
  | { type: "progress"; label: string; value: number; max: number }
  | { type: "chart"; kind: "bar" | "line" | "share"; title: string; labels: string[]; series: { name: string; values: number[] }[] }
  | { type: "list"; ordered?: boolean; style?: "stacked" | "row"; label?: string; items: { text: string; href?: UiHref; current?: boolean }[] }
  | { type: "columns"; columns: UiNode[][] }
  | { type: "tabs"; tabs: UiPanel[] }
  | { type: "accordion"; items: UiPanel[] }
  | { type: "steps"; steps: UiPanel[] }
  | { type: "calendar"; from: string; entries: { title: string; starts: string; ends?: string; href?: UiHref }[] }
  | { type: "map_link"; text: string; address: string; href: UiHref }
  | { type: "empty"; title: string; text?: string; link?: { text: string; href: UiHref } }
  | { type: "pagination"; page: number; pages?: number; previous?: UiHref; next?: UiHref }
  | { type: "video"; title: string; src: UiHref; poster?: string; captions?: { language: string; label: string; src: string }[] }
  | { type: "countdown"; until: string; after: string }
  | { type: "copy"; label: string; text: string }
  | { type: "popup"; id: string; title: string; trigger: UiTrigger; frequency?: UiFrequency; children: UiNode[] }
  | { type: "bar"; id: string; tone?: "accent" | "surface" | "plain"; dismissible?: boolean; frequency?: UiFrequency; children: UiNode[] }
  | {
      type: "slides";
      label: string;
      slides: { picture?: UiPicture; layers?: { place: UiPlace; narrow?: UiPlace; children: UiNode[] }[]; href?: UiHref; seconds?: number }[];
      autoplay_seconds?: number;
      transition?: "none" | "fade" | "slide";
      thumbnails?: boolean;
      full_width?: boolean;
      across?: number;
      stops?: boolean;
      words_below?: boolean;
    }
  | { type: "pdf"; title: string; src: string; download?: boolean }
  | { type: "audio"; title: string; src: string; artwork?: UiPicture; chapters?: { title: string; seconds: number }[]; transcript?: string }
  | { type: "compare"; label: string; before: UiPicture; after: UiPicture; start?: number; upright?: boolean }
  | {
      type: "map";
      title: string;
      markers: { title: string; latitude: number; longitude: number; text?: string; href?: UiHref }[];
      shapes?: { title: string; outline: [number, number][]; closed?: boolean }[];
    }
  | { type: "floating"; corner: "top_left" | "top_right" | "bottom_left" | "bottom_right"; children?: UiNode[]; button?: { text: string; icon?: string; round?: boolean; href?: UiHref }; distance?: "near" | "usual" | "far"; screens?: "all" | "phones" | "not_phones" }
  | {
      type: "schedule";
      view: "day" | "week" | "month" | "list" | "timeline";
      from: string;
      lanes?: string[];
      entries: { id: string; title: string; starts: string; ends?: string; lane?: string; level?: UiNoticeLevel; href?: UiHref; ticket?: string }[];
      moves?: UiHref;
    }
  | {
      type: "grid";
      action: UiHref;
      submit_label: string;
      columns: UiFormField[];
      rows: { id: string; label: string; values?: Record<string, string> }[];
      cards?: boolean;
      ticket?: string;
      key?: string;
    }
  | { type: "pictures"; layout: "grid" | "justified" | "masonry" | "single"; pictures: UiPicture[]; viewer?: boolean; per_page?: number; columns?: number; shape?: "own" | "square" | "landscape" | "wide"; caption_place?: "below" | "over" | "none"; links?: UiHref[] }
  | { type: "answer"; focus?: boolean; children: UiNode[] }
  | { type: "region"; id: string; children: UiNode[]; refresh?: { href: UiHref; seconds: number } }
  | { type: "updates"; region: string; children: UiNode[] }
  /** Another package's piece; the host puts `plugin` and what it shows there. */
  | { type: "piece"; package?: string; piece?: string; plugin?: string; document?: UiDocument; items?: { text: string; href: UiHref | null }[] }
  /** The host's own question before an action is done; no plugin can send it. */
  | { type: "confirm"; text: string; label: string; action: UiHref; ticket: string; values: [string, string][]; danger?: boolean; back?: UiHref };

export interface UiDocument {
  /** Format version; `1` is the only one so far (`UI_VERSION`). */
  version: number;
  title: string;
  /** Defaults to `[]`. */
  body?: UiNode[];
  /** The host's words around the plugin's, in the page's language. */
  words?: Record<string, string>;
}
