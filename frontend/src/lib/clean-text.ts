/** Text from a clipboard or a drop, as the server takes it: plain line ends, no control characters. */

/** Characters nobody sees that reorder or hide text; joiners, which some scripts need, stay. */
// eslint-disable-next-line no-control-regex -- control characters are what is looked for.
const UNSEEN = /(\u{1F3F4}[\u{E0020}-\u{E007E}]+\u{E007F})|[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F\u200B\u202A-\u202E\u2060-\u2064\u2066-\u2069\uFEFF\u{E0000}-\u{E007F}]/gu;

/** `text` with plain line ends and spaces and without what cannot be seen; `gone` counts what was left out. */
export function withoutUnseen(text: string, { tabs = false }: { tabs?: boolean } = {}): { text: string; gone: number } {
  let gone = 0;
  const clean = text
    .replace(/\r\n?|[\u2028\u2029\u0085]/g, "\n")
    .replace(UNSEEN, (_, flag: string | undefined) => {
      if (flag !== undefined) {
        return flag;
      }
      gone += 1;
      return "";
    })
    .replaceAll("\u00A0", " ")
    // Half of a pair would not survive being saved.
    .replace(/[\uD800-\uDFFF]/gu, "\uFFFD");
  return { text: tabs ? clean : clean.replaceAll("\t", " "), gone };
}
