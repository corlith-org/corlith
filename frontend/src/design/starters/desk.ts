/**
 * What the editor does with starters: brings their words and pictures, puts them in, and knows
 * what is still an example. One for each edit, outside React like the clipboard's.
 */
import type { Translate } from "../../hooks/useMessages";
import type { Messages } from "../../lib/messages";
import type { OfferedPart, Place } from "../../types/design";
import type { DesignActions } from "../move/actions";
import { holdersOf } from "../store/document";
import { placeAfter } from "../store/places";
import { examplesOf, exampleWords, type Example, type ExampleWords } from "./examples";
import { insertion, takesStarters, usable } from "./insert";
import { SECTIONS } from "./list";
import type { Starter } from "./make";
import { PAGES } from "./pages";
import { broughtIn, isExamplePicture, PREVIEWED } from "./pictures";
import { catalogues, wordsFor } from "./words";

/** What is said over the page after a starter was put in, or could not be. */
export interface StarterNote {
  title: string;
  /** Why its pictures are missing. */
  problem: string | null;
}

export interface StarterState {
  /** The one on its way. */
  busy: string | null;
  note: StarterNote | null;
  /** What the starters say, in the page's language; `null` until it is here. */
  words: Translate | null;
}

export class StarterDesk {
  readonly pages: readonly Starter[];
  readonly sections: readonly Starter[];
  private readonly actions: DesignActions;
  private readonly t: Translate;
  private readonly known: Promise<Translate>;
  private examples: ExampleWords;
  private now: StarterState = { busy: null, note: null, words: null };
  private readonly listeners = new Set<() => void>();

  /** `languages`: the page's own first, then those its words may have come from. */
  constructor(actions: DesignActions, editor: Messages, offered: readonly OfferedPart[], languages: readonly [string, ...string[]]) {
    this.actions = actions;
    this.t = (id, args) => editor.format(id, args);
    this.pages = usable(PAGES, offered, PREVIEWED);
    this.sections = usable(SECTIONS, offered, PREVIEWED);
    this.examples = exampleWords([this.t]);
    this.known = catalogues(languages, editor).then((all) => {
      this.examples = exampleWords(all.map((messages): Translate => (id, args) => messages.format(id, args)));
      const words = wordsFor(languages[0], all);
      this.set({ words });
      return words;
    });
  }

  readonly get = (): StarterState => this.now;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(next: Partial<StarterState>): void {
    this.now = { ...this.now, ...next };
    this.listeners.forEach((listener) => { listener(); });
  }

  dismiss(): void {
    this.set({ note: null });
  }

  /** Whether starters can be put in at all here. */
  get may(): boolean {
    return takesStarters(this.actions.store.doc, this.actions.store.mayDesign);
  }

  /** What is still an example, once the words of the page's language are known. */
  async left(): Promise<Example[]> {
    await this.known;
    return this.leftNow();
  }

  leftNow(): Example[] {
    return examplesOf(this.actions.store.doc, this.examples, isExamplePicture);
  }

  /** A section goes where "Add here" says, or below the one that has the selected part: sections stand under one another. */
  private placeFor(starter: Starter): Place {
    const { doc, head } = this.actions.store.get();
    const chosen = this.actions.get().addAt;
    if (chosen !== null && starter.page === undefined) {
      return chosen;
    }
    if (head === null || starter.page !== undefined) {
      return { parent: null, slot: 0, index: doc.top.length };
    }
    return placeAfter(doc, holdersOf(doc, head).at(-1) ?? head);
  }

  /** Put `starter` in; `replace` puts a page in the place of everything. Whether it is there. */
  async add(starter: Starter, { replace = false, place }: { replace?: boolean; place?: Place } = {}): Promise<boolean> {
    if (this.now.busy !== null) {
      return false;
    }
    this.set({ busy: starter.name, note: null });
    this.actions.say(this.t("admin-design-starter-coming"));
    try {
      const [words, { pictures, problem }] = await Promise.all([this.known, broughtIn(starter.pictures, this.t)]);
      const { store } = this.actions;
      const { command, ids } = insertion(store.doc, starter, { place: place ?? this.placeFor(starter), replace, newId: store.ids(), pictures, words });
      store.closeStep();
      if (!this.actions.run(command, { select: ids.slice(0, 1) })) {
        this.set({ note: { title: this.actions.get().said.text, problem: null } });
        return false;
      }
      this.actions.stopAddingHere();
      const title = this.t("admin-design-starter-added", { name: this.t(starter.title) });
      this.set({ note: { title, problem } });
      this.actions.say(problem === null ? title : `${title} ${this.t("admin-design-starter-no-pictures", { why: problem })}`);
      return true;
    } finally {
      this.set({ busy: null });
    }
  }
}
