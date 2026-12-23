import { useMessages } from "../../hooks/useMessages";
import { formatDateTime } from "../../lib/format";
import { useClock } from "../display";

const MOMENT = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?Z$/;

/** A plugin's words as they are, and a moment as records keep it the way the site shows times. */
export function shownWords(words: string, lang: string, zone: string | undefined): string {
  return MOMENT.test(words) ? formatDateTime(words, lang, zone) : words;
}

/** {@link shownWords} on a page. */
export function Said({ words }: { words: string }) {
  const { lang } = useMessages();
  const zone = useClock();
  const shown = shownWords(words, lang, zone);
  return shown === words ? <>{words}</> : <time dateTime={words}>{shown}</time>;
}
