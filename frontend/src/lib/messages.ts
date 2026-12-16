/**
 * Interface messages: formats the compiled catalogue the server sends (docs/ARCHITECTURE.md,
 * "Interface translation"; the format is documented in `crates/corlith-i18n/src/compile.rs`).
 *
 * The server parses and checks every Fluent catalogue (the framework's, packages', the site's
 * overrides) and compiles one language and scope (public or admin) into a small JSON tree;
 * this module only evaluates that tree: text, variables, plural and other selectors,
 * `NUMBER` and `DATETIME` through `Intl`, references to other messages and terms. That keeps
 * the browser's share to a few hundred lines instead of a Fluent parser and runtime. The
 * render service uses the same code with the same catalogue, so server markup and the
 * browser's agree. Every result is a string rendered as text, never markup.
 */

/** One part of a pattern: text or an expression. */
export type Part = string | Expr;
/** A pattern: plain text, or text and expressions in order. */
export type Pattern = string | readonly Part[];

export type Expr =
  | { readonly v: string }
  | { readonly s: string }
  | { readonly n: number }
  | { readonly m: string; readonly a?: string }
  | { readonly t: string; readonly a?: string; readonly x?: Readonly<Record<string, Expr>> }
  | { readonly f: string; readonly p: readonly Expr[]; readonly o?: Readonly<Record<string, Expr>> }
  | { readonly sel: Expr; readonly k: readonly (readonly [string | number, Pattern])[]; readonly d: number };

/** A compiled catalogue, as the server sends it. */
export interface CatalogueData {
  readonly lang: string;
  readonly rtl: boolean;
  readonly m: Readonly<Record<string, Pattern>>;
}

/** What a message's variables may hold. */
export type Arg = string | number | Date;
export type Args = Readonly<Record<string, Arg | undefined>>;

/** Most placeables one message may expand (the server's checks bound catalogues already). */
const MAX_PLACEABLES = 100;
/** Deepest chain of references followed. */
const MAX_DEPTH = 10;

type NumberValue = { readonly kind: "number"; readonly value: number; readonly options: Intl.NumberFormatOptions };
type DateValue = { readonly kind: "date"; readonly value: Date; readonly options: Intl.DateTimeFormatOptions };
type Value = string | NumberValue | DateValue;

const NUMBER_OPTIONS = new Set(["minimumFractionDigits", "maximumFractionDigits", "useGrouping", "style"]);
const DATE_OPTIONS = new Set(["dateStyle", "timeStyle"]);

class Budget {
  placeables = 0;
  readonly stack: string[] = [];
}

/** Bidirectional isolation of placeables in right-to-left languages (FSI … PDI). */
const FSI = "⁨";
const PDI = "⁩";

export class Messages {
  private readonly numbers = new Map<string, Intl.NumberFormat>();
  private readonly dates = new Map<string, Intl.DateTimeFormat>();
  private plurals: Intl.PluralRules | undefined;

  constructor(readonly data: CatalogueData) {}

  get lang(): string {
    return this.data.lang;
  }

  get rtl(): boolean {
    return this.data.rtl;
  }

  /** Whether the catalogue has `id` (`id.attribute` for an attribute). */
  has(id: string): boolean {
    return Object.hasOwn(this.data.m, id);
  }

  /** The message `id` with `args` (its id when the catalogue lacks it). */
  format(id: string, args: Args = {}): string {
    const pattern = this.data.m[id];
    if (pattern === undefined || !Object.hasOwn(this.data.m, id)) {
      return id;
    }
    const budget = new Budget();
    budget.stack.push(id);
    return this.pattern(pattern, args, budget);
  }

  private pattern(pattern: Pattern, args: Args, budget: Budget): string {
    if (typeof pattern === "string") {
      return pattern;
    }
    let out = "";
    for (const part of pattern) {
      if (typeof part === "string") {
        out += part;
        continue;
      }
      budget.placeables += 1;
      if (budget.placeables > MAX_PLACEABLES) {
        return out;
      }
      const text = this.stringify(this.expr(part, args, budget));
      out += this.rtl ? FSI + text + PDI : text;
    }
    return out;
  }

  private reference(key: string, args: Args, budget: Budget): Value {
    const pattern = Object.hasOwn(this.data.m, key) ? this.data.m[key] : undefined;
    if (pattern === undefined || budget.stack.includes(key) || budget.stack.length >= MAX_DEPTH) {
      return `{${key}}`;
    }
    budget.stack.push(key);
    const text = this.pattern(pattern, args, budget);
    budget.stack.pop();
    return text;
  }

  private expr(expr: Expr, args: Args, budget: Budget): Value {
    if ("v" in expr) {
      const value = Object.hasOwn(args, expr.v) ? args[expr.v] : undefined;
      if (value === undefined) {
        return `{$${expr.v}}`;
      }
      if (typeof value === "number") {
        return { kind: "number", value, options: {} };
      }
      if (value instanceof Date) {
        return { kind: "date", value, options: { dateStyle: "medium", timeStyle: "short" } };
      }
      return value;
    }
    if ("s" in expr) {
      return expr.s;
    }
    if ("n" in expr) {
      return { kind: "number", value: expr.n, options: {} };
    }
    if ("m" in expr) {
      return this.reference(expr.a === undefined ? expr.m : `${expr.m}.${expr.a}`, args, budget);
    }
    if ("t" in expr) {
      const termArgs: Record<string, Arg> = {};
      for (const [name, value] of Object.entries(expr.x ?? {})) {
        termArgs[name] = this.plain(this.expr(value, args, budget));
      }
      return this.reference(expr.a === undefined ? expr.t : `${expr.t}.${expr.a}`, termArgs, budget);
    }
    if ("f" in expr) {
      return this.call(expr.f, expr.p, expr.o ?? {}, args, budget);
    }
    return this.select(expr, args, budget);
  }

  /** A value as a variable of a term: numbers and dates keep their kind. */
  private plain(value: Value): Arg {
    return typeof value === "string" ? value : value.value;
  }

  private call(
    name: string,
    positional: readonly Expr[],
    named: Readonly<Record<string, Expr>>,
    args: Args,
    budget: Budget,
  ): Value {
    const first = positional[0] === undefined ? undefined : this.expr(positional[0], args, budget);
    const options: Record<string, string | number | boolean> = {};
    const allowed = name === "NUMBER" ? NUMBER_OPTIONS : DATE_OPTIONS;
    for (const [option, value] of Object.entries(named)) {
      if (!allowed.has(option)) {
        continue;
      }
      const literal = this.expr(value, args, budget);
      if (typeof literal === "string") {
        options[option] = option === "useGrouping" ? literal !== "false" : literal;
      } else if (literal.kind === "number") {
        options[option] = literal.value;
      }
    }
    if (name === "NUMBER" && first !== undefined && typeof first !== "string" && first.kind === "number") {
      return { kind: "number", value: first.value, options: { ...first.options, ...options } };
    }
    if (name === "DATETIME" && first !== undefined && typeof first !== "string" && first.kind === "date") {
      const dateOptions: Intl.DateTimeFormatOptions = {};
      for (const [option, value] of Object.entries(options)) {
        if (value !== "none") {
          (dateOptions as Record<string, unknown>)[option] = value;
        }
      }
      return { kind: "date", value: first.value, options: dateOptions };
    }
    return `${name}()`;
  }

  private select(
    expr: Extract<Expr, { sel: Expr }>,
    args: Args,
    budget: Budget,
  ): Value {
    const selector = this.expr(expr.sel, args, budget);
    const keys = expr.k;
    let chosen: Pattern | undefined;
    if (typeof selector === "string") {
      chosen = keys.find(([key]) => key === selector)?.[1];
    } else if (selector.kind === "number") {
      chosen = keys.find(([key]) => key === selector.value)?.[1];
      if (chosen === undefined) {
        const category = this.pluralRules().select(selector.value);
        chosen = keys.find(([key]) => key === category)?.[1];
      }
    }
    chosen ??= keys[expr.d]?.[1] ?? keys[0]?.[1] ?? "";
    return this.pattern(chosen, args, budget);
  }

  private pluralRules(): Intl.PluralRules {
    this.plurals ??= new Intl.PluralRules(this.lang);
    return this.plurals;
  }

  /**
   * A value as text. Formatting never throws while a page renders: options `Intl` refuses (a
   * catalogue the server should have refused) give the plain value instead.
   */
  private stringify(value: Value): string {
    if (typeof value === "string") {
      return value;
    }
    try {
      return this.formatted(value);
    } catch {
      return String(value.value);
    }
  }

  private formatted(value: NumberValue | DateValue): string {
    if (value.kind === "number") {
      const key = JSON.stringify(value.options);
      let format = this.numbers.get(key);
      if (format === undefined) {
        format = new Intl.NumberFormat(this.lang, value.options);
        this.numbers.set(key, format);
      }
      return format.format(value.value);
    }
    const key = JSON.stringify(value.options);
    let format = this.dates.get(key);
    if (format === undefined) {
      format = new Intl.DateTimeFormat(this.lang, value.options);
      this.dates.set(key, format);
    }
    return format.format(value.value);
  }
}

/**
 * `id` itself: marks a message id kept in a table (`{ draft: messageId("admin-…") }`)
 * so the catalogue checks find it, as they find the ids written in `t("…")` calls.
 */
export function messageId<T extends string>(id: T): T {
  return id;
}

/** An empty catalogue of `lang`: every message shows its id. */
export function emptyMessages(lang = "en"): Messages {
  return new Messages({ lang, rtl: false, m: {} });
}

let fallback: Messages = emptyMessages();

/** The messages used where no provider supplies any (tests set the English catalogue). */
export function fallbackMessages(): Messages {
  return fallback;
}

export function setFallbackMessages(messages: Messages): void {
  fallback = messages;
}

/** Whether `value` has the shape of a compiled catalogue. */
export function isCatalogue(value: unknown): value is CatalogueData {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const data = value as Record<string, unknown>;
  return (
    typeof data.lang === "string" &&
    typeof data.rtl === "boolean" &&
    typeof data.m === "object" &&
    data.m !== null &&
    !Array.isArray(data.m)
  );
}

/** The catalogue's address on the page: the `<link rel="preload" data-messages>` the server writes. */
export function catalogueHref(doc: Document): string | null {
  return doc.querySelector<HTMLLinkElement>("link[data-messages]")?.getAttribute("href") ?? null;
}

/**
 * Fetch the catalogue at `href` (preloaded by the page head, so this usually resolves from
 * the preload). Anything that is not a catalogue gives the empty one of `lang`.
 */
export async function loadMessages(href: string | null, lang: string, fetcher: typeof fetch = fetch): Promise<Messages> {
  if (href === null) {
    return emptyMessages(lang);
  }
  try {
    const response = await fetcher(href, { credentials: "same-origin" });
    const data: unknown = response.ok ? await response.json() : null;
    return isCatalogue(data) ? new Messages(data) : emptyMessages(lang);
  } catch {
    return emptyMessages(lang);
  }
}
