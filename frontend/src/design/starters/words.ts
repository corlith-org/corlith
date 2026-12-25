/**
 * The starters' words in the languages a page may have: a page is written in its own language, not
 * in that of whoever designs it. The catalogues are the interface's own (`/interface/<language>/…`).
 */
import type { Translate } from "../../hooks/useMessages";
import { loadMessages, messageId, type Messages } from "../../lib/messages";

const PROBE = messageId("admin-design-example-first-name");

/** One request for each language in a visit; one that failed is made again. */
const asked = new Map<string, Promise<Messages | null>>();
function catalogue(code: string): Promise<Messages | null> {
  const known = asked.get(code);
  if (known !== undefined) {
    return known;
  }
  // The server gives the present catalogue whatever stands in the place of its fingerprint.
  const request = loadMessages(`/interface/${encodeURIComponent(code)}/admin.present.json`, code).then((messages) => {
    if (messages.has(PROBE)) {
      return messages;
    }
    asked.delete(code);
    return null;
  });
  asked.set(code, request);
  return request;
}

/** The words of `languages`, those of the editor first; a language that cannot be had is left out. */
export async function catalogues(languages: readonly string[], editor: Messages): Promise<Messages[]> {
  const others = await Promise.all([...new Set(languages)].filter((code) => code !== editor.lang).map(catalogue));
  return [editor, ...others.filter((messages) => messages !== null)];
}

/** What a page in `language` is written with: the editor's own words when there are no others. */
export function wordsFor(language: string, among: readonly Messages[]): Translate {
  const messages = among.find(({ lang }) => lang === language) ?? among[0];
  return (id, args) => messages?.format(id, args) ?? id;
}
