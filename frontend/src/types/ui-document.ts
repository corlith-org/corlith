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

export type UiInput =
  | { kind: "text"; value?: string; max_length?: number }
  | { kind: "textarea"; value?: string }
  | { kind: "number"; value?: number; min?: number; max?: number }
  | { kind: "checkbox"; checked?: boolean }
  | { kind: "select"; options: UiSelectOption[]; value?: string }
  | { kind: "email"; value?: string }
  | { kind: "url"; value?: string }
  | { kind: "hidden"; value: string };

export interface UiFormField {
  /** Lowercase letter first, then lowercase letters, digits or `_`; unique in the form. */
  name: string;
  label: string;
  description?: string;
  required?: boolean;
  input: UiInput;
}

/** Relative to the plugin mount (`/plugins/<id>/`), or an absolute path inside it. */
export type UiHref = string;

export interface UiForm {
  type: "form";
  action: UiHref;
  /** Defaults to `POST`. */
  method?: "GET" | "POST";
  fields: UiFormField[];
  submit_label: string;
}

export type UiNode =
  | { type: "heading"; /** 1–6 */ level: number; text: string }
  | { type: "text"; text: string }
  | { type: "key_value"; items: UiKeyValue[] }
  | { type: "table"; columns: string[]; rows: string[][] }
  | { type: "notice"; level: UiNoticeLevel; text: string }
  | { type: "link"; text: string; href: UiHref }
  | UiForm
  | { type: "section"; title?: string; children: UiNode[] };

export interface UiDocument {
  /** Format version; `1` is the only one so far (`UI_VERSION`). */
  version: number;
  title: string;
  /** Defaults to `[]`. */
  body?: UiNode[];
}
