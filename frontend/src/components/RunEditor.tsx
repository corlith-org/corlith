import { withoutUnseen } from "../lib/clean-text";
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { linkProblem, plainText, readRuns, renderRuns, replaceRange, select, selectionIn, setLink, sliceRuns, toggleMark } from "../lib/composition";
import { useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import type { CompositionRules, Mark, Run } from "../types/contract";
import { Button } from "./Button";
import { TextInput } from "./inputs";

const MARK_BUTTONS: { mark: Mark; label: string; key: string; text: string | null }[] = [
  { mark: "strong", label: messageId("admin-editor-mark-strong"), key: "b", text: messageId("admin-editor-mark-strong-letter") },
  { mark: "emphasis", label: messageId("admin-editor-mark-emphasis"), key: "i", text: messageId("admin-editor-mark-emphasis-letter") },
  { mark: "code", label: messageId("admin-editor-mark-code"), key: "e", text: null },
];

export interface RunEditorProps {
  id: string;
  label: string;
  runs: Run[];
  onChange: (runs: Run[]) => void;
  /** Marks and links the field's text format allows. */
  rules: Pick<CompositionRules, "marks" | "links">;
  /** Enter (without Shift): the text before and after the caret. Without it, Enter is a line break. */
  onEnter?: (before: Run[], after: Run[]) => void;
  /** Tab: whether it was used to go to another text. */
  onTab?: (back: boolean) => boolean;
  /** Backspace in an empty text. */
  onBackspaceEmpty?: () => void;
  /** `/` typed into an empty text (opens the part inserter). */
  onSlash?: () => void;
  /** Says what happened (the composer's live region). */
  announce?: (message: string) => void;
  placeholder?: string;
  /** Made of `span`s, to stand inside a paragraph or a heading (the designer's canvas). */
  inline?: boolean;
}

/**
 * Inline text with marks and links, edited in place. The editable region holds only text
 * nodes in a fixed set of elements this component builds itself; it is read back as runs
 * (anything else counts as text). Pasting and dropping insert plain text only (the clipboard's
 * markup is never read); marks and links are applied through the runs, never by the browser's
 * own formatting commands, and only those the field's text format allows.
 */
export function RunEditor({ id, label, runs, onChange, rules, onEnter, onTab, onBackspaceEmpty, onSlash, announce, placeholder, inline = false }: RunEditorProps) {
  const t = useT();
  // Both are plain elements; the type names one of them.
  const Element = (inline ? "span" : "div") as "div";
  const Problem = inline ? "span" : "p";
  const ref = useRef<HTMLDivElement>(null);
  const shown = useRef<string | null>(null);
  const [linking, setLinking] = useState<{ start: number; end: number; href: string; problem: string | null } | null>(null);
  const linksAllowed = rules.links.schemes.length > 0 || rules.links.relative;
  const linkingOpen = linking !== null;

  // The address box takes focus when it opens.
  useEffect(() => {
    if (linkingOpen) {
      ref.current?.ownerDocument.getElementById(`${id}-link`)?.focus();
    }
  }, [linkingOpen, id]);

  // Put the runs in the region when they changed from outside (undo, a mark, a link).
  useLayoutEffect(() => {
    const element = ref.current;
    const json = JSON.stringify(runs);
    if (element !== null && json !== shown.current) {
      renderRuns(element, runs);
      shown.current = json;
    }
  }, [runs]);

  // The browser's own formatting (a menu's "Bold", say), drops and paragraphs, which would make
  // markup. Listened to on the element: React's event of this name comes from another one of the
  // browser, which says nothing of the kind of input.
  useEffect(() => {
    const element = ref.current;
    const refuse = (event: InputEvent) => {
      const type = event.inputType;
      if (type.startsWith("format") || type === "insertFromDrop" || type === "insertFromPaste" || type === "insertParagraph") {
        event.preventDefault();
      }
    };
    element?.addEventListener("beforeinput", refuse);
    return () => {
      element?.removeEventListener("beforeinput", refuse);
    };
  }, []);

  const read = () => {
    const element = ref.current;
    if (element === null) {
      return;
    }
    const next = readRuns(element);
    const json = JSON.stringify(next);
    // Nothing changed (a blur after no typing): no change to report.
    if (json === shown.current) {
      return;
    }
    shown.current = json;
    onChange(next);
  };

  /** Change the runs and put the selection on `[start, end)` again. */
  const apply = (next: Run[], start: number, end: number) => {
    const element = ref.current;
    onChange(next);
    if (element !== null) {
      renderRuns(element, next);
      shown.current = JSON.stringify(next);
      select(element, start, end);
    }
  };

  const markSelection = (mark: Mark) => {
    const element = ref.current;
    if (element === null || !rules.marks[mark]) {
      return;
    }
    const range = selectionIn(element);
    if (range === null || range.start === range.end) {
      announce?.(t("admin-editor-select-text"));
      return;
    }
    apply(toggleMark(runs, range.start, range.end, mark), range.start, range.end);
  };

  const startLink = () => {
    const element = ref.current;
    if (element === null || !linksAllowed) {
      return;
    }
    const range = selectionIn(element);
    if (range === null || range.start === range.end) {
      announce?.(t("admin-editor-select-link-text"));
      return;
    }
    setLinking({ ...range, href: "", problem: null });
  };

  const finishLink = (href: string | null) => {
    if (linking === null) {
      return;
    }
    if (href !== null) {
      const problem = linkProblem(href, rules.links, t);
      if (problem !== null) {
        setLinking({ ...linking, href, problem });
        return;
      }
    }
    apply(setLink(runs, linking.start, linking.end, href === null ? null : href.trim()), linking.start, linking.end);
    setLinking(null);
    ref.current?.focus();
    announce?.(href === null ? t("admin-editor-link-removed") : t("admin-editor-link-added"));
  };

  const insertPlain = (given: string) => {
    // A tab or a control character would be refused when it is saved.
    const { text } = withoutUnseen(given);
    const element = ref.current;
    if (element === null) {
      return;
    }
    const range = selectionIn(element) ?? { start: plainText(runs).length, end: plainText(runs).length };
    const next = replaceRange(runs, range.start, range.end, text);
    apply(next, range.start + text.length, range.start + text.length);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const element = ref.current;
    if (element === null) {
      return;
    }
    const modifier = event.ctrlKey || event.metaKey;
    if (modifier && !event.altKey) {
      const key = event.key.toLowerCase();
      const button = MARK_BUTTONS.find((entry) => entry.key === key);
      if (button !== undefined) {
        event.preventDefault();
        markSelection(button.mark);
        return;
      }
      if (key === "k") {
        event.preventDefault();
        startLink();
        return;
      }
      // Underline and other browser formatting never reach the region.
      if (key === "u") {
        event.preventDefault();
        return;
      }
    }
    const empty = plainText(runs) === "";
    if (event.key === "Enter") {
      event.preventDefault();
      if (event.shiftKey || onEnter === undefined) {
        insertPlain("\n");
        return;
      }
      const length = plainText(runs).length;
      const range = selectionIn(element) ?? { start: length, end: length };
      const before = sliceRuns(runs, 0, range.start);
      const after = sliceRuns(runs, range.end, length);
      onEnter(before, after);
      return;
    }
    if (event.key === "Tab" && onTab?.(event.shiftKey) === true) {
      event.preventDefault();
      return;
    }
    if (event.key === "Backspace" && empty && onBackspaceEmpty !== undefined) {
      event.preventDefault();
      onBackspaceEmpty();
      return;
    }
    if (event.key === "/" && empty && onSlash !== undefined) {
      event.preventDefault();
      onSlash();
    }
  };

  return (
    <Element className="composer__inline">
      <Element className="composer__marks" role="toolbar" aria-label={t("admin-editor-text-of", { label })}>
        {MARK_BUTTONS.map(({ mark, label: name, text, key }) => (
          <Button
            key={mark}
            variant="ghost"
            aria-label={t("admin-editor-mark-shortcut", { name: t(name), key: key.toUpperCase() })}
            disabled={!rules.marks[mark]}
            onMouseDown={(event) => {
              // Keep the selection in the text.
              event.preventDefault();
            }}
            onClick={() => {
              markSelection(mark);
            }}
          >
            {text === null ? "</>" : t(text)}
          </Button>
        ))}
        <Button
          variant="ghost"
          aria-label={t("admin-editor-link-shortcut")}
          disabled={!linksAllowed}
          onMouseDown={(event) => {
            event.preventDefault();
          }}
          onClick={startLink}
        >
          {t("admin-editor-link")}
        </Button>
      </Element>
      <Element
        ref={ref}
        id={id}
        className="composer__text"
        role="textbox"
        aria-multiline="true"
        aria-label={label}
        aria-placeholder={placeholder}
        tabIndex={0}
        contentEditable
        suppressContentEditableWarning
        spellCheck
        onInput={read}
        onBlur={read}
        onKeyDown={onKeyDown}
        onPaste={(event) => {
          // Plain text only: the clipboard's markup is never read.
          event.preventDefault();
          insertPlain(event.clipboardData.getData("text/plain"));
        }}
        onDrop={(event) => {
          event.preventDefault();
          insertPlain(event.dataTransfer.getData("text/plain"));
        }}
      />
      {linking !== null && (
        <Element className="composer__link-form" role="group" aria-label={t("admin-editor-link-address")}>
          <TextInput
            id={`${id}-link`}
            aria-label={t("admin-editor-link-address")}
            placeholder={t("admin-editor-link-placeholder")}
            value={linking.href}
            onValueChange={(href) => {
              setLinking({ ...linking, href, problem: null });
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                finishLink(linking.href);
              } else if (event.key === "Escape") {
                event.preventDefault();
                setLinking(null);
                ref.current?.focus();
              }
            }}
          />
          <Button
            onClick={() => {
              finishLink(linking.href);
            }}
          >
            {t("admin-editor-apply-link")}
          </Button>
          <Button
            variant="ghost"
            onClick={() => {
              finishLink(null);
            }}
          >
            {t("admin-editor-remove-link")}
          </Button>
          {linking.problem !== null && (
            <Problem className="field__error" role="alert">
              {linking.problem}
            </Problem>
          )}
        </Element>
      )}
    </Element>
  );
}
