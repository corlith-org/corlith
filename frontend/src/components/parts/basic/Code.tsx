import { useRef, useState } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { messageId } from "../../../lib/messages";
import { useHydrated } from "../../display";
import type { Of, RootAttributes } from ".";

const SAID = { copied: messageId("parts-copied"), marked: messageId("parts-marked") };

/** Copies the words of `code`; where the browser does not let the page, marks them for the reader to copy. */
async function copy(code: HTMLElement): Promise<keyof typeof SAID> {
  const view = code.ownerDocument.defaultView;
  try {
    // Not there on a page without encryption.
    const { clipboard } = (view as Window).navigator as { clipboard?: Clipboard };
    if (clipboard !== undefined) {
      await clipboard.writeText(code.textContent);
      return "copied";
    }
  } catch {
    // Refused: marked below.
  }
  view?.getSelection()?.selectAllChildren(code);
  return "marked";
}

/** How many lines `text` is shown in: a line break at the end begins none. */
const linesOf = (text: string) => text.replace(/\n$/, "").split("\n").length;

/** Code with the name of its file, the numbers of its lines, or a button that copies it. */
export function Code({ part, root, still }: { part: Of<"code">; root: Partial<RootAttributes>; still: boolean }) {
  const t = useT();
  const code = useRef<HTMLElement>(null);
  const [said, setSaid] = useState<keyof typeof SAID | null>(null);
  // A button only scripts can answer is there only with them; its place is kept.
  const scripts = useHydrated();
  const Root = part.file_name === undefined ? "div" : "figure";
  return (
    <Root {...root} className={cx("code-block", "part-code", part.copies === true && "part-code--copies", root.className)}>
      {part.file_name !== undefined && <figcaption className={cx("part-code__name", part.look?.areas?.title)}>{part.file_name}</figcaption>}
      {part.copies === true && scripts && (
        <button
          type="button"
          className="part-code__copy"
          onClick={() => {
            if (!still && code.current !== null) {
              void copy(code.current).then(setSaid);
            }
          }}
        >
          {t("parts-copy")}
        </button>
      )}
      <pre className="part-code__text" data-language={part.language}>
        {part.numbers === true && (
          <span className="part-code__numbers" aria-hidden="true">
            {Array.from({ length: linesOf(part.text) }, (_, index) => index + 1).join("\n")}
          </span>
        )}
        <code ref={code}>{part.text}</code>
      </pre>
      {part.copies === true && (
        <p role="status" className="part-code__said">
          {said === null ? "" : t(SAID[said])}
        </p>
      )}
    </Root>
  );
}
