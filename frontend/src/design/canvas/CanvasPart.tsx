/**
 * One part on the canvas. It draws again only when the part itself changes; a change of its look
 * replaces a rule instead (`looks.ts`). Drawn in the frame: no global `document` or `window`.
 */
import { memo, useLayoutEffect, useRef, type ReactNode } from "react";
import { RunEditor, type RunEditorProps } from "../../components/RunEditor";
import { useT } from "../../hooks/useMessages";
import { plainText, select } from "../../lib/composition";
import type { Run } from "../../types/contract";
import type { DesignedPart, DesignedRun, Place } from "../../types/design";
import { useActionsState, useDesignActions } from "../move/actions";
import { useDesign, useDesignStore, useIsEditing, usePart, usePartDesign } from "../store/hooks";
import { placeAfter } from "../store/places";
import { KIND_NAMES } from "../store/words";
import type { DrawPart } from "./draw";
import { shownLook } from "./looks";
import { textsOf } from "./shown";
import { TABLE_ROWS } from "../clipboard/limits";

export type TextRules = RunEditorProps["rules"];

/** The kinds whose words are edited where they stand. */
export function isEditedInPlace(part: DesignedPart): boolean {
  return part.kind === "paragraph" || part.kind === "heading" || part.kind === "quote" || part.kind === "notice" || part.kind === "list" || part.kind === "icon_list" || part.kind === "table" || part.kind === "button";
}

const PLAIN: TextRules = { marks: { strong: false, emphasis: false, code: false }, links: { schemes: [], relative: false } };

const widthOf = (table: Extract<DesignedPart, { kind: "table" }>): number => table.rows[0]?.length ?? 1;

const editedTexts = (part: DesignedPart): readonly (readonly DesignedRun[])[] => (part.kind === "button" ? (part.text === "" ? [[]] : [[{ text: part.text }]]) : textsOf(part));

/** The words of a part while they are edited; the rest of the part is drawn as always. */
function useWords(id: string, part: DesignedPart | undefined, editing: boolean, rules: TextRules, root: () => HTMLElement | null): ((index: number) => ReactNode) | undefined {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  /** Which text takes the caret once it is drawn, and where in it. */
  const caret = useRef<{ index: number; at: "start" | "end" } | null>(null);
  const wasEditing = useRef(false);
  useLayoutEffect(() => {
    if (editing && !wasEditing.current) {
      caret.current ??= { index: 0, at: "end" };
    }
    wasEditing.current = editing;
    const wanted = caret.current;
    if (editing && wanted !== null) {
      const text = root()?.ownerDocument.getElementById(`text-${id}-${wanted.index}`);
      if (text !== null && text !== undefined) {
        caret.current = null;
        text.focus();
        select(text, wanted.at === "start" ? 0 : text.textContent.length);
      }
    }
  });
  if (!editing || part === undefined) {
    return undefined;
  }
  const change = (next: DesignedPart) => {
    actions.run({ do: "set_content", id, part: next });
  };
  const texts = editedTexts(part);
  const setText = (index: number, runs: Run[]) => {
    if (part.kind === "list") {
      change({ ...part, items: part.items.map((item, at) => (at === index ? runs : item)) });
    } else if (part.kind === "icon_list") {
      change({ ...part, items: part.items.map((item, at) => (at === index ? { ...item, text: runs } : item)) });
    } else if (part.kind === "table") {
      const width = widthOf(part);
      change({ ...part, rows: part.rows.map((row, y) => row.map((cell, x) => (y * width + x === index ? runs : cell))) });
    } else if (part.kind === "button") {
      change({ ...part, text: plainText(runs) });
    } else if ("text" in part) {
      change({ ...part, text: runs } as DesignedPart);
    }
  };
  /** Enter: a new point of the list, or a new paragraph after this one. */
  const split = (index: number) => (before: Run[], after: Run[]) => {
    if (part.kind === "list") {
      caret.current = { index: index + 1, at: "start" };
      change({ ...part, items: [...part.items.slice(0, index), before, after, ...part.items.slice(index + 1)] });
      return;
    }
    if (part.kind === "icon_list") {
      caret.current = { index: index + 1, at: "start" };
      change({ ...part, items: part.items.flatMap((item, at) => (at === index ? [{ ...item, text: before }, { ...item, id: store.ids()(), text: after }] : [item])) });
      return;
    }
    if (part.kind !== "paragraph" && part.kind !== "heading") {
      return;
    }
    const next = store.ids()();
    const done = actions.run(
      {
        do: "together",
        name: "insert",
        commands: [
          { do: "set_content", id, part: { ...part, text: before } },
          { do: "insert", place: placeAfter(store.doc, id), parts: [{ kind: "paragraph", id: next, text: after }], design: {} },
        ],
      },
      { select: [next] },
    );
    if (done) {
      store.edit(next);
    }
  };
  const goTo = (index: number) => {
    const text = root()?.ownerDocument.getElementById(`text-${id}-${index}`);
    if (text !== null && text !== undefined) {
      text.focus();
      select(text, text.textContent.length);
    }
  };
  /** Enter in a table goes to the cell below; from the last row, to a new one. */
  const goDown = (index: number) => {
    if (part.kind !== "table") {
      return;
    }
    const width = widthOf(part);
    if (index + width < texts.length) {
      goTo(index + width);
    } else if (part.rows.length < TABLE_ROWS) {
      caret.current = { index: index + width, at: "start" };
      change({ ...part, rows: [...part.rows, Array.from({ length: width }, () => [])] });
    }
  };
  /** Tab in a table goes from cell to cell, and out of it at its ends. */
  const goAlong = (index: number) => (back: boolean) => {
    const next = back ? index - 1 : index + 1;
    if (next < 0 || next >= texts.length) {
      return false;
    }
    goTo(next);
    return true;
  };
  const splits = part.kind === "list" || part.kind === "icon_list" || ((part.kind === "paragraph" || part.kind === "heading") && store.mayDesign);
  return (index) => (
    <RunEditor
      key={index}
      inline
      id={`text-${id}-${index}`}
      label={t("admin-design-text-of", { name: t(KIND_NAMES[part.kind]) })}
      runs={(texts[index] ?? []) as Run[]}
      rules={part.kind === "button" ? PLAIN : rules}
      announce={(message) => {
        actions.say(message);
      }}
      onChange={(runs) => {
        setText(index, runs);
      }}
      onEnter={
        splits
          ? split(index)
          : part.kind === "button"
            ? () => {
                store.edit(null);
              }
            : part.kind === "table"
              ? () => {
                  goDown(index);
                }
              : undefined
      }
      onTab={part.kind === "table" ? goAlong(index) : undefined}
      onBackspaceEmpty={
        (part.kind === "list" || part.kind === "icon_list") && part.items.length > 1
          ? () => {
              caret.current = { index: Math.max(0, index - 1), at: "end" };
              change({ ...part, items: (part.items as unknown[]).filter((_, at) => at !== index) } as DesignedPart);
            }
          : undefined
      }
    />
  );
}

/** Where a holder has no parts yet: something to see, to drop on and to press. */
export function EmptySlot({ place }: { place: Place }) {
  const t = useT();
  const actions = useDesignActions();
  // The page itself, with nothing on it.
  const starts = useActionsState((state) => state.hasStarters) && place.parent === null;
  return (
    <div className="canvas-empty" data-empty={`${place.parent ?? ""} ${place.slot}`}>
      {starts && (
        <button type="button" tabIndex={-1} data-canvas-control="" data-main="" onClick={() => { actions.startFromPage(true); }}>
          {t("admin-design-start-title")}
        </button>
      )}
      {actions.store.mayDesign && (
        <button
          type="button"
          tabIndex={-1}
          data-canvas-control=""
          onClick={() => {
            actions.addHere(place);
          }}
        >
          {t("admin-design-add-here")}
        </button>
      )}
    </div>
  );
}

export const CanvasPart = memo(function CanvasPart({ id, draw: Draw, rules }: { id: string; draw: DrawPart; rules: TextRules }) {
  const node = usePart(id);
  const ownEntry = usePartDesign(id);
  // "Show without design" draws the page plainly.
  const entry = useDesign((state) => state.doc.off) ? undefined : ownEntry;
  const editing = useIsEditing(id);
  const actions = useDesignActions();
  const opened = useActionsState((state) => state.opened.get(id));
  const words = useWords(id, node?.part, editing, rules, () => actions.root);
  if (node === undefined) {
    return null;
  }
  const slots = node.slots.map((ids, slot) =>
    ids.length === 0 ? <EmptySlot key={slot} place={{ parent: id, slot, index: 0 }} /> : <SlotParts key={slot} ids={ids} draw={Draw} rules={rules} />,
  );
  return <Draw part={node.part} look={shownLook(node, entry)} mark={{ "data-part": id }} slots={slots} words={words} opened={opened} />;
});

export function SlotParts({ ids, draw, rules }: { ids: readonly string[]; draw: DrawPart; rules: TextRules }) {
  return (
    <>
      {ids.map((id) => (
        <CanvasPart key={id} id={id} draw={draw} rules={rules} />
      ))}
    </>
  );
}
