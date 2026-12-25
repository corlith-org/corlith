/**
 * Copying, cutting and pasting parts and looks, and dropping words onto the page. Everything goes
 * through the same commands as any other change, and what a paste left out is said and shown.
 */
import type { Translate } from "../../hooks/useMessages";
import type { Command, DesignedKind, DesignedPart, DesignEditProps, PageDesign, PartDesign, Place } from "../../types/design";
import { without } from "../controls/types";
import type { DesignActions } from "../move/actions";
import { inOrderOfPage, outermost, withInside } from "../store/document";
import { placeForNew } from "../store/places";
import { KIND_NAMES, placeText, shortName } from "../store/words";
import { MOST_PASTED } from "./limits";
import { areaCommands, lookCommands } from "./looks";
import { isFormatted, plainParts, readMarkup } from "./markup";
import { openEnvelope, PartReader, type Copied, type CopiedParts, type Envelope } from "./parts";
import { Report } from "./report";
import { readText } from "./text";

/** What was read from outside and is right on this site; `left`, in words, is what was not. */
export interface Checked {
  value: CopiedParts;
  left: readonly string[];
}

/** What a paste or a drop brings. */
export interface Pasted {
  text: string;
  html: string;
}

/** The last paste, for the note that says what became of it. */
export interface PasteResult {
  /** What was pasted, in words. */
  said: string;
  /** What was left out, each in words. */
  left: readonly string[];
  /** The other way to read it, when there is one: with its formatting, or without. */
  other: "formatted" | "plain" | null;
}

export interface DeskRules extends Pick<DesignEditProps, "text" | "offered" | "site_styles" | "may"> {
  origin: string;
  /** Whether formatting is kept without asking. */
  keeps: () => boolean;
}

export class ClipboardDesk {
  private readonly actions: DesignActions;
  private readonly t: Translate;
  private readonly rules: DeskRules;
  private result: PasteResult | null = null;
  private readonly listeners = new Set<() => void>();
  /** To read the last paste the other way: what it was, where it went, and the document it made. */
  private last: { pasted: Pasted; place: Place; formatted: boolean; version: number } | null = null;

  constructor(actions: DesignActions, t: Translate, rules: DeskRules) {
    this.actions = actions;
    this.t = t;
    this.rules = rules;
  }

  readonly get = (): PasteResult | null => this.result;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private show(result: PasteResult | null): void {
    this.result = result;
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  dismiss(): void {
    this.last = null;
    this.show(null);
  }

  private named(ids: readonly string[]): string {
    const [only] = ids;
    return ids.length === 1 && only !== undefined ? shortName(this.t, this.actions.store.doc, only) : this.t("admin-design-parts-count", { count: ids.length });
  }

  // Out ----------------------------------------------------------------------------------

  /** The selected parts, or the whole page when none are, as text. `null` on an empty page. */
  copied(): string | null {
    const { store } = this.actions;
    const { doc, selected } = store.get();
    const ids = selected.length > 0 ? outermost(doc, selected) : doc.top;
    if (ids.length === 0) {
      return null;
    }
    const design = Object.create(null) as Record<string, PartDesign>;
    for (const id of ids.flatMap((top) => withInside(doc, top))) {
      const entry = doc.entries.get(id);
      if (entry !== undefined) {
        design[id] = entry;
      }
    }
    const copied: Copied = { corlith: "parts", version: 1, site: this.rules.origin, parts: ids.map((id) => store.part(id)), design };
    return JSON.stringify(copied);
  }

  /** All of the page with its own settings, to be kept. `null` on an empty page. */
  copiedPage(): CopiedParts | null {
    const { doc } = this.actions.store.get();
    if (doc.top.length === 0) {
      return null;
    }
    const { store } = this.actions;
    const design = Object.fromEntries([...doc.entries].filter(([id]) => doc.nodes.has(id)));
    return { corlith: "parts", version: 1, site: this.rules.origin, parts: doc.top.map((id) => store.part(id)), design, ...(doc.page === undefined ? {} : { page: doc.page }) };
  }

  /** `value` from another place as this site can have it; `null` when it is nothing the designer copied, or nothing is left of it. */
  checked(value: unknown, site: unknown): Checked | null {
    const envelope = openEnvelope(JSON.stringify(value));
    if (envelope?.kind !== "parts") {
      return null;
    }
    const report = new Report();
    const reader = this.reader(report, envelope.design, site, false);
    const parts = envelope.parts.flatMap((part) => reader.part(part));
    const page = (value as { page?: PageDesign }).page;
    return parts.length === 0 ? null : { value: { corlith: "parts", version: 1, site: this.rules.origin, parts, design: reader.design, ...(page === undefined ? {} : { page }) }, left: report.words(this.t) };
  }

  /**
   * Put in what the site keeps, as one step. `styled` false leaves its looks out, so it takes the
   * site's; `replace` puts it in the place of everything. A page's own settings come where it is
   * the whole page.
   */
  putKept(kept: CopiedParts, name: string, { place = this.place(), styled = true, replace = false }: { place?: Place; styled?: boolean; replace?: boolean } = {}): boolean {
    this.dismiss();
    const { store } = this.actions;
    if (!store.mayDesign) {
      this.actions.refuse("content_only");
      return false;
    }
    const { doc } = store;
    const report = new Report();
    const reader = this.reader(report, kept.design, this.rules.origin, !replace);
    const parts = kept.parts.flatMap((part) => reader.part(part));
    const design = styled ? reader.design : Object.fromEntries(Object.entries(reader.design).map(([id, entry]) => [id, without(without(entry, "styles"), "shared")]));
    const left = report.words(this.t);
    if (parts.length === 0) {
      this.actions.say(this.t("admin-design-said-paste-nothing"));
      this.show({ said: this.t("admin-design-said-paste-nothing"), left, other: null });
      return false;
    }
    const alone = replace || doc.top.length === 0;
    const { styles, ...settings } = kept.page ?? {};
    const commands: Command[] = [
      ...(replace && doc.top.length > 0 ? [{ do: "remove" as const, ids: [...doc.top] }] : []),
      { do: "insert", place: alone ? { parent: null, slot: 0, index: 0 } : place, parts, design },
      ...(alone && Object.keys(settings).length > 0 ? [{ do: "set_page" as const, values: settings }] : []),
      ...(alone && styled && styles !== undefined ? areaCommands(doc, null, "self", styles) : []),
    ];
    store.closeStep();
    if (!this.actions.run({ do: "together", name: "starter", commands }, { select: parts.slice(0, 1).map(({ id }) => id) })) {
      this.show({ said: this.actions.get().said.text, left: [], other: null });
      return false;
    }
    this.actions.stopAddingHere();
    const said = this.t("admin-design-own-added", { name });
    this.actions.say([said, ...this.leftText(left)].join(" "));
    this.show({ said, left, other: null });
    return true;
  }

  /** `kept` (a copied look) as far as a part of `kind` can have it. */
  lookFor(kept: unknown, kind: DesignedKind): Pick<PartDesign, "shared" | "styles"> {
    const envelope = openEnvelope(JSON.stringify(kept ?? null));
    return envelope?.kind === "look" ? this.reader(new Report(), {}, this.rules.origin).looksFor(envelope.look, kind) : {};
  }

  /** Say that the selected parts were copied. */
  sayCopied(): void {
    const { selected, doc } = this.actions.store.get();
    this.actions.say(selected.length === 0 ? this.t("admin-design-said-copied-page") : this.t("admin-design-said-copied", { name: this.named(outermost(doc, selected)) }));
  }

  /** Take the selected parts away once they are on the clipboard. */
  finishCut(): void {
    const { store } = this.actions;
    const ids = [...store.get().selected];
    const name = this.named(ids);
    if (ids.length > 0 && this.actions.run({ do: "remove", ids }, { name: "cut" })) {
      this.actions.say(this.t("admin-design-said-cut", { name }));
    }
  }

  /** The look of the selected part as text. */
  copiedLook(): string | null {
    const { head, doc } = this.actions.store.get();
    if (head === null) {
      return null;
    }
    const { shared, styles } = doc.entries.get(head) ?? {};
    const copied: Copied = { corlith: "look", version: 1, site: this.rules.origin, look: { ...(shared === undefined ? {} : { shared }), ...(styles === undefined ? {} : { styles }) } };
    return JSON.stringify(copied);
  }

  // In -----------------------------------------------------------------------------------

  /** Where a paste goes: the place "Add here" chose, into the selected box when it is empty, else after the selected part. */
  private place(): Place {
    const { doc, head } = this.actions.store.get();
    const chosen = this.actions.get().addAt;
    if (chosen !== null) {
      return chosen;
    }
    return placeForNew(doc, head ?? undefined);
  }

  /** Whether `text` was copied in a designer. */
  static isOurs(text: string): boolean {
    return openEnvelope(text) !== null;
  }

  /** Put what was copied, here or anywhere else, on the page. Whether anything came of it. */
  paste(pasted: Pasted, place = this.place(), formatted = this.rules.keeps()): boolean {
    this.dismiss();
    if (pasted.text.length + pasted.html.length > MOST_PASTED) {
      this.actions.say(this.t("admin-design-said-paste-large"));
      this.show({ said: this.t("admin-design-said-paste-large"), left: [], other: null });
      return false;
    }
    const envelope = openEnvelope(pasted.text);
    if (envelope?.kind === "newer") {
      this.actions.say(this.t("admin-design-said-paste-newer"));
      this.show({ said: this.t("admin-design-said-paste-newer"), left: [], other: null });
      return false;
    }
    if (envelope?.kind === "look") {
      return this.pasteLook(envelope);
    }
    const { store } = this.actions;
    if (!store.mayDesign) {
      this.actions.refuse("content_only");
      return false;
    }
    const report = new Report();
    const newId = store.ids();
    let parts: DesignedPart[];
    let design: Record<string, PartDesign> = {};
    let other: PasteResult["other"] = null;
    if (envelope !== null) {
      const reader = this.reader(report, envelope.design, envelope.site);
      parts = envelope.parts.flatMap((part) => reader.part(part));
      design = reader.design;
    } else {
      const read = pasted.html.trim() === "" ? [] : readMarkup(pasted.html, { text: this.rules.text, newId, report, origin: this.rules.origin });
      if (read.length === 0) {
        parts = readText(pasted.text, newId, report);
      } else {
        const isMore = isFormatted(read);
        parts = this.offeredOnly(formatted ? read : plainParts(read, newId), newId);
        other = isMore ? (formatted ? "plain" : "formatted") : null;
      }
    }
    const left = report.words(this.t);
    if (parts.length === 0) {
      const said = this.t(left.length === 0 ? "admin-design-said-paste-empty" : "admin-design-said-paste-nothing");
      this.actions.say([said, ...this.leftText(left)].join(" "));
      this.show({ said, left, other: null });
      return false;
    }
    const where = placeText(this.t, store.doc, place);
    const ids = parts.map(({ id }) => id);
    if (!this.actions.run({ do: "insert", place, parts, design }, { name: "paste", select: ids })) {
      this.show({ said: this.actions.get().said.text, left: [], other: null });
      return false;
    }
    this.actions.stopAddingHere();
    const said = this.t(other === "formatted" ? "admin-design-said-pasted-plain" : "admin-design-said-pasted", { name: this.named(ids), place: where });
    this.actions.say([said, ...this.leftText(left)].join(". "));
    this.last = other === null ? null : { pasted, place, formatted, version: store.get().version };
    if (left.length > 0 || other !== null) {
      this.show({ said, left, other });
    }
    return true;
  }

  private leftText(left: readonly string[]): string[] {
    return left.length === 0 ? [] : [this.t("admin-design-said-left-out", { what: left.join(", ") })];
  }

  /** A kind the field does not offer stays as its words. */
  private offeredOnly(parts: readonly DesignedPart[], newId: () => string): DesignedPart[] {
    const may = new Set(this.rules.offered.map(({ kind }) => kind));
    return parts.flatMap((part) => (may.has(part.kind) ? [part] : plainParts([part], newId)));
  }

  /** `here`: the parts go to this page, so its anchors are taken. */
  private reader(report: Report, design: unknown, site: unknown, here = true): PartReader {
    const { store } = this.actions;
    return new PartReader(
      {
        text: this.rules.text,
        offered: this.rules.offered,
        site: this.rules.site_styles,
        origin: this.rules.origin,
        mayOverlay: this.rules.may.overlay,
        newId: store.ids(),
        report,
        anchors: new Set(!here ? [] : inOrderOfPage(store.doc).flatMap((id) => store.doc.entries.get(id)?.anchor ?? [])),
        placeName: (kind, words) => this.t(words === "" ? "admin-design-place-of" : "admin-design-place-of-words", { kind: this.t(KIND_NAMES[kind]), words }),
      },
      design,
      site,
    );
  }

  /** Whether the last paste can still be read the other way: nothing was changed since. */
  get canChange(): boolean {
    return this.last !== null && this.last.version === this.actions.store.get().version;
  }

  /** Read the last paste again, with its formatting or without, in the place of what it made. */
  change(): void {
    const { last } = this;
    if (last !== null && this.canChange) {
      this.actions.store.undo();
      this.paste(last.pasted, last.place, !last.formatted);
    }
  }

  // Looks --------------------------------------------------------------------------------

  /** Give the look on the clipboard to the selected parts, as far as each can have it. */
  private pasteLook({ look, site }: Extract<Envelope, { kind: "look" }>): boolean {
    const { store } = this.actions;
    const { doc, selected } = store.get();
    if (selected.length === 0) {
      this.actions.say(this.t("admin-design-said-look-where"));
      return false;
    }
    const commands = selected.flatMap((id) => {
      const node = doc.nodes.get(id);
      // What does not fit a kind is no loss worth telling of: that is what "as far as it fits" says.
      return node === undefined ? [] : lookCommands(doc, id, this.reader(new Report(), {}, site).looksFor(look, node.part.kind));
    });
    if (commands.length > 0 && !this.actions.run({ do: "together", name: "look", commands }, { select: selected })) {
      return false;
    }
    this.actions.say(this.t("admin-design-said-look-pasted", { name: this.named(selected) }));
    return true;
  }

  /** The selected parts have the theme's look again. */
  resetLook(): void {
    const { store } = this.actions;
    const { doc, selected } = store.get();
    const commands = selected.flatMap((id) => lookCommands(doc, id, {}));
    if (commands.length === 0) {
      this.actions.say(this.t("admin-design-said-look-none"));
    } else if (this.actions.run({ do: "together", name: "look_reset", commands }, { select: selected })) {
      this.actions.say(this.t("admin-design-said-look-reset", { name: this.named(selected) }));
    }
  }

  // The computer's clipboard, for a menu or a button ---------------------------------------

  /** Put `text` on the clipboard from a press, not from the browser's own copy command. */
  async write(text: string): Promise<boolean> {
    try {
      // Missing on a site without https.
      await (navigator as { clipboard?: Clipboard }).clipboard?.writeText(text);
      if ("clipboard" in navigator) {
        return true;
      }
    } catch {
      // Refused: the older way may do.
    }
    let done = false;
    const onCopy = (event: ClipboardEvent) => {
      event.clipboardData?.setData("text/plain", text);
      event.preventDefault();
      event.stopImmediatePropagation();
      done = true;
    };
    document.addEventListener("copy", onCopy, { capture: true });
    try {
      // eslint-disable-next-line @typescript-eslint/no-deprecated -- the only way without https.
      document.execCommand("copy");
    } finally {
      document.removeEventListener("copy", onCopy, { capture: true });
    }
    return done;
  }

  async copy({ cut = false }: { cut?: boolean } = {}): Promise<void> {
    const text = this.copied();
    if (text === null) {
      return;
    }
    if (!(await this.write(text))) {
      this.actions.say(this.t("admin-design-said-copy-keys"));
    } else if (cut) {
      this.finishCut();
    } else {
      this.sayCopied();
    }
  }

  async copyLook(): Promise<void> {
    const text = this.copiedLook();
    const { head } = this.actions.store.get();
    if (text === null || head === null) {
      return;
    }
    const done = await this.write(text);
    this.actions.say(done ? this.t("admin-design-said-look-copied", { name: this.named([head]) }) : this.t("admin-design-said-copy-keys"));
  }

  /** Paste from a menu. Browsers may ask first, or refuse: then the keys are named, which always work. */
  async pasteFromMenu(): Promise<void> {
    const pasted: Pasted = { text: "", html: "" };
    try {
      for (const item of await navigator.clipboard.read()) {
        const read = async (type: string) => (item.types.includes(type) ? (await item.getType(type)).text() : "");
        pasted.text += await read("text/plain");
        pasted.html += await read("text/html");
      }
    } catch {
      this.actions.say(this.t("admin-design-said-paste-keys"));
      this.show({ said: this.t("admin-design-said-paste-keys"), left: [], other: null });
      return;
    }
    this.paste(pasted);
  }
}
