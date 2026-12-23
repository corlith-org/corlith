import { createContext, useContext, type ComponentType } from "react";
import { useMessages } from "../../hooks/useMessages";
import type { ControlProps } from "../Field";
import { writeNumber } from "../../lib/written";

export type Words = Readonly<Record<string, string>>;

/** `ReferencePicker`, which the administration brings: public pages do not load it. */
export type ItemPicker = ComponentType<{
  targetType: string;
  targetSubtypes: readonly string[];
  value: string;
  onChange: (value: string) => void;
  control: ControlProps;
}>;

export interface DocumentContextValue {
  pluginId: string;
  /** In the administration, forms are sent by the app; on the site the browser sends them. */
  admin: boolean;
  /** What is sent is answered in place (`UpdatesView`), by the app neither here nor there. */
  inPlace?: boolean;
  /** Searches content by title, where the reader may (the administration). */
  itemPicker?: ItemPicker;
  /** The heading level of the document's first level. */
  level: number;
  words: Words;
}

export const DocumentContext = createContext<DocumentContextValue>({ pluginId: "", admin: false, level: 2, words: {} });

export const useDocument = (): DocumentContextValue => useContext(DocumentContext);

/** The host's words around a plugin's own, sent with the document (`plugin_public/words.rs`). */
export type Word = (name: string, args?: Readonly<Record<string, string | number>>) => string;

let fallbackWords: Words = {};

/** Words used when a document brings none (unit tests set the English ones). */
export function setFallbackWords(words: Words): void {
  fallbackWords = words;
}

export function wordOf(words: Words, lang: string): Word {
  return (name, args = {}) => {
    const from = Object.hasOwn(words, name) ? words : fallbackWords;
    return ((Object.hasOwn(from, name) ? from[name] : undefined) ?? name).replace(/\{([a-z]+)\}/g, (whole, key: string) => {
      const value = Object.hasOwn(args, key) ? args[key] : undefined;
      return value === undefined ? whole : typeof value === "number" ? writeNumber(value, lang) : value;
    });
  };
}

export function useWord(): Word {
  return wordOf(useDocument().words, useMessages().lang);
}
