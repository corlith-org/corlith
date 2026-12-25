/**
 * What is still an example on a page: words, numbers and pictures of a starter that nobody has
 * changed. A text is known by its sentences, so one that was added to is found as well; numbers
 * stand as {@link NO_NUMBER} until the owner's own are there.
 */
import type { Translate } from "../../hooks/useMessages";
import { inOrderOfPage, type DesignDocument } from "../store/document";
import { SECTIONS } from "./list";
import { made, type ExampleKind, type PictureName, type Starter } from "./make";
import { PAGES } from "./pages";

export interface Example {
  part: string;
  /** `link`: a button of a starter that leads nowhere yet. */
  kind: ExampleKind | "picture" | "link";
  /** The words themselves; of a picture, those that stand for it. */
  words: string;
}

/** What would be believed comes first. */
export const EXAMPLE_KINDS: readonly Example["kind"][] = ["claim", "number", "link", "picture", "words"];
const strongest = (kinds: readonly ExampleKind[]): ExampleKind => (["claim", "number", "words"] as const).find((kind) => kinds.includes(kind)) ?? "words";

const tidy = (text: string) => text.replace(/\s+/gu, " ").trim();
/** Its sentences; a text without a full stop is one. */
const sentences = (text: string): string[] => tidy(text).split(/(?<=[.!?…])\s(?=\p{L}|«|“|¿|¡)/u).filter((sentence) => sentence !== "");

export interface ExampleWords {
  /** By sentence. */
  readonly words: ReadonlyMap<string, ExampleKind>;
  /** What the starters' buttons say, also those words that can stay. */
  readonly buttons: ReadonlySet<string>;
}

/** Every sentence and button the starters write, in each of `languages`. */
export function exampleWords(languages: readonly Translate[], starters: readonly Starter[] = [...PAGES, ...SECTIONS]): ExampleWords {
  const all = new Map<string, ExampleKind>();
  const buttons = new Set<string>();
  for (const translate of languages) {
    for (const starter of starters) {
      const { examples, buttonWords } = made(starter, () => "", {}, translate);
      buttonWords.forEach((words) => buttons.add(tidy(words)));
      for (const [words, kind] of examples) {
        for (const sentence of sentences(words)) {
          all.set(sentence, strongest([kind, all.get(sentence) ?? "words"]));
        }
      }
    }
  }
  return { words: all, buttons };
}

/** What is said nowhere: names, addresses and choices. */
const SILENT = new Set(["id", "kind", "file", "files", "icon", "marks", "colour", "language", "plugin", "name"]);

/** The texts in `value`; runs are one text together, and each by itself. */
function textsIn(value: unknown, out: string[][]): void {
  if (typeof value === "string") {
    out.push([value]);
  } else if (Array.isArray(value)) {
    const runs = value.map((one: unknown) => (typeof one === "object" && one !== null && "text" in one && typeof one.text === "string" && !("id" in one) ? one.text : null));
    if (runs.length > 0 && runs.every((text) => text !== null)) {
      out.push([runs.join(""), ...runs]);
    } else {
      value.forEach((one) => { textsIn(one, out); });
    }
  } else if (typeof value === "object" && value !== null) {
    for (const [key, one] of Object.entries(value)) {
      if (!SILENT.has(key)) {
        textsIn(one, out);
      }
    }
  }
}

/** The files `value` names, wherever a file can be. */
function filesIn(value: unknown): string[] {
  if (Array.isArray(value)) {
    return value.flatMap(filesIn);
  }
  if (typeof value !== "object" || value === null) {
    return [];
  }
  return Object.entries(value).flatMap(([key, one]) => (key === "file" && typeof one === "string" ? [one] : key === "files" && Array.isArray(one) ? one.filter((file) => typeof file === "string") : filesIn(one)));
}

/** The examples still on the page, in its order. `isPicture` knows the starters' own drawings by their file. */
export function examplesOf(doc: DesignDocument, { words, buttons }: ExampleWords, isPicture: (file: string) => boolean): Example[] {
  return inOrderOfPage(doc).flatMap((id): Example[] => {
    const part = doc.nodes.get(id)?.part;
    if (part === undefined) {
      return [];
    }
    if (part.kind === "button" && part.link === undefined && buttons.has(tidy(part.text))) {
      return [{ part: id, kind: "link", words: tidy(part.text) }];
    }
    const drawn = filesIn([part, doc.entries.get(id)]).filter(isPicture).length > 0;
    const texts: string[][] = [];
    textsIn(part, texts);
    const found = new Map<string, ExampleKind>();
    for (const [whole = "", ...runs] of texts) {
      const said = [whole, ...runs].flatMap(sentences);
      const kinds = said.flatMap((sentence) => words.get(sentence) ?? []);
      if (kinds.length > 0) {
        found.set(tidy(whole), strongest([...kinds, found.get(tidy(whole)) ?? "words"]));
      }
    }
    // The words for an example picture go with it; those left at a picture of one's own are listed.
    const alt = "alt" in part && typeof part.alt === "string" ? tidy(part.alt) : "";
    if (drawn) {
      found.delete(alt);
    }
    return [...(drawn ? [{ part: id, kind: "picture" as const, words: alt }] : []), ...[...found].map(([text, kind]) => ({ part: id, kind, words: text }))];
  });
}

/** The drawings a starter's own list names, for tests and the list. */
export const picturesOf = (starters: readonly Starter[]): PictureName[] => [...new Set(starters.flatMap(({ pictures }) => pictures))];
