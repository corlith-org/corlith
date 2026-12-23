import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import {
  asComposition,
  compositionValue,
  countParts,
  emptyPart,
  fromNodes,
  insertNode,
  movePart,
  newPartId,
  omit,
  partIds,
  partMoves,
  partName,
  toNodes,
  type PartMove,
  type PartNode,
} from "../lib/composition";
import { useT, type Translate } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import { locateNode, removeNode, updateNode } from "../lib/tree";
import type { CompositionRules, CompositionValue, FieldDefinition, FileView, OfferedKind, Part, PartKindName, PluginPieceChoice, Run, UploadRules } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Button } from "./Button";
import { FileInput, asMediaValue } from "./FileInput";
import { Checkbox, Select, TextArea, TextInput } from "./inputs";
import { PluginPieceFields } from "./PluginPieceFields";
import { ReferencePicker } from "./ReferencePicker";
import { RunEditor } from "./RunEditor";

/** What a field without composer props offers: every kind, no marks or links. */
const fallbackRules = (t: Translate): CompositionRules => ({
  kinds: [{ name: "paragraph", label: t("admin-editor-kind-paragraph"), container: false, inline: true, settings: null }],
  format: "plain",
  permitted: true,
  marks: { strong: false, emphasis: false, code: false },
  links: { schemes: [], relative: false },
  max_parts: 200,
  max_depth: 1,
});

const MOVES: { move: PartMove; label: string; short: string; done: string }[] = [
  { move: "up", label: messageId("admin-editor-move-up"), short: messageId("admin-editor-move-up-short"), done: messageId("admin-editor-moved-up") },
  { move: "down", label: messageId("admin-editor-move-down"), short: messageId("admin-editor-move-down-short"), done: messageId("admin-editor-moved-down") },
  { move: "into", label: messageId("admin-editor-move-into"), short: messageId("admin-editor-move-into-short"), done: messageId("admin-editor-moved-into") },
  { move: "out", label: messageId("admin-editor-move-out"), short: messageId("admin-editor-move-out-short"), done: messageId("admin-editor-moved-out") },
];

/** Changes typed within this long are undone together. */
const COALESCE_MS = 1000;

/** The time, for grouping typed changes into one undo step. */
function clock(): number {
  return Date.now();
}

export interface ComposerProps {
  id: string;
  label: string;
  value: JsonValue;
  onChange: (value: JsonValue) => void;
  rules: CompositionRules | undefined;
  media: Readonly<Record<string, FileView>>;
  upload: UploadRules;
}

/** A field definition the upload control understands, for an image or file part. */
function mediaField(kind: "image" | "file", label: string): FieldDefinition {
  return { name: kind, label, description: "", field_type: kind, required: false, cardinality: 1, settings: {} };
}

function numberList(settings: Record<string, unknown> | null, key: string, fallback: number[]): number[] {
  const value = settings?.[key];
  return Array.isArray(value) && value.every((item) => typeof item === "number") ? value : fallback;
}

function stringList(settings: Record<string, unknown> | null, key: string, fallback: string[]): string[] {
  const value = settings?.[key];
  return Array.isArray(value) && value.every((item) => typeof item === "string") ? value : fallback;
}

/**
 * The composition editor: parts added from a menu (a button, or `/` in an empty paragraph),
 * moved up, down, into a group or column and out again with buttons, removed, and edited in
 * place; undo and redo (buttons, Ctrl+Z, Ctrl+Shift+Z / Ctrl+Y); every change announced in a
 * live region. Everything works from the keyboard; there is no dragging.
 */
export function Composer({ id, label, value, onChange, rules: given, media, upload }: ComposerProps) {
  const t = useT();
  const rules = given ?? fallbackRules(t);
  const composition = useMemo(() => asComposition(value), [value]);
  const nodes = useMemo(() => toNodes(composition.parts), [composition]);
  const history = useRef<{ past: CompositionValue[]; future: CompositionValue[]; lastAt: number }>({ past: [], future: [], lastAt: 0 });
  const [announcement, setAnnouncement] = useState("");
  const [focusWanted, setFocusWanted] = useState<{ id: string; at: "start" | "end" | "control" } | null>(null);
  const [inserting, setInserting] = useState<{ parentId: string | null; index: number; replace?: string } | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const labels = useMemo(() => Object.fromEntries(rules.kinds.map((kind) => [kind.name, kind.label])) as Partial<Record<PartKindName, string>>, [rules.kinds]);
  const kindOf = (name: PartKindName): OfferedKind | undefined => rules.kinds.find((kind) => kind.name === name);
  const total = countParts(composition.parts);
  const full = total >= rules.max_parts;

  const announce = (message: string) => {
    // A repeated message is still read out.
    setAnnouncement((current) => (current === message ? `${message}\u00a0` : message));
  };

  // Put focus where the last change wants it: the part's text, or its first control.
  useEffect(() => {
    if (focusWanted === null || root.current === null) {
      return;
    }
    const row = [...root.current.querySelectorAll<HTMLElement>("[data-part-id]")].find((element) => element.dataset.partId === focusWanted.id) ?? null;
    setFocusWanted(null);
    if (row === null) {
      return;
    }
    const text = row.querySelector<HTMLElement>(".composer__text");
    const target = (focusWanted.at !== "control" ? text : null) ?? row.querySelector<HTMLElement>("input, select, textarea, button:not([disabled]), .composer__text");
    target?.focus();
  }, [focusWanted, nodes]);

  const commit = (parts: Part[], options: { coalesce?: boolean } = {}) => {
    const now = clock();
    const state = history.current;
    if (!(options.coalesce === true && now - state.lastAt < COALESCE_MS)) {
      state.past.push(composition);
      if (state.past.length > 100) {
        state.past.shift();
      }
    }
    state.lastAt = options.coalesce === true ? now : 0;
    state.future = [];
    onChange(compositionValue({ parts }));
  };

  const undo = () => {
    const state = history.current;
    const previous = state.past.pop();
    if (previous === undefined) {
      announce(t("admin-editor-nothing-undo"));
      return;
    }
    state.future.push(composition);
    state.lastAt = 0;
    onChange(compositionValue(previous));
    announce(t("admin-editor-undone"));
  };

  const redo = () => {
    const state = history.current;
    const next = state.future.pop();
    if (next === undefined) {
      announce(t("admin-editor-nothing-redo"));
      return;
    }
    state.past.push(composition);
    state.lastAt = 0;
    onChange(compositionValue(next));
    announce(t("admin-editor-redone"));
  };

  const update = (partId: string, change: (part: Part) => Part, coalesce = false) => {
    const current = locateNode(nodes, partId)?.node.part ?? null;
    if (current !== null && JSON.stringify(change(current)) === JSON.stringify(current)) {
      return;
    }
    commit(
      fromNodes(updateNode(nodes, partId, (node) => (node.part === null ? node : { ...node, part: change(node.part) }))),
      { coalesce },
    );
  };

  const insert = (parentId: string | null, index: number, kind: PartKindName, text: Run[] = []) => {
    if (full) {
      announce(t("admin-editor-max-parts", { max: rules.max_parts }));
      return;
    }
    const taken = partIds(composition.parts);
    const partId = newPartId(taken);
    taken.add(partId);
    let part = emptyPart(kind, partId, taken);
    if (part.kind === "paragraph" && text.length > 0) {
      part = { ...part, text };
    }
    const [node] = toNodes([part]);
    if (node === undefined) {
      return;
    }
    commit(fromNodes(insertNode(nodes, parentId, index, node)));
    setFocusWanted({ id: partId, at: "start" });
    announce(t("admin-editor-part-added", { label: labels[kind] ?? kind }));
  };

  const replace = (partId: string, kind: PartKindName) => {
    const taken = partIds(composition.parts);
    const [node] = toNodes([emptyPart(kind, partId, taken)]);
    if (node === undefined) {
      return;
    }
    commit(fromNodes(updateNode(nodes, partId, () => node)));
    setFocusWanted({ id: partId, at: "start" });
    announce(t("admin-editor-changed-to", { label: labels[kind] ?? kind }));
  };

  const remove = (partId: string) => {
    const at = locateNode(nodes, partId);
    if (at === null || at.node.part === null) {
      return;
    }
    const siblings = at.parentId === null ? nodes : (locateNode(nodes, at.parentId)?.node.children ?? []);
    const neighbour = siblings[at.index - 1] ?? siblings[at.index + 1];
    const name = partName(at.node.part, labels);
    commit(fromNodes(removeNode(nodes, partId)));
    if (neighbour !== undefined) {
      setFocusWanted({ id: neighbour.id, at: "end" });
    }
    announce(t("admin-editor-part-removed", { name }));
  };

  const move = (partId: string, how: PartMove) => {
    const next = movePart(nodes, partId, how, rules.max_depth);
    const at = locateNode(next, partId);
    if (next === nodes || at === null || at.node.part === null) {
      return;
    }
    const siblings = at.parentId === null ? next.length : (locateNode(next, at.parentId)?.node.children.length ?? 0);
    const done = t(MOVES.find((entry) => entry.move === how)?.done ?? messageId("admin-editor-moved"));
    commit(fromNodes(next));
    setFocusWanted({ id: partId, at: "control" });
    announce(t("admin-editor-part-moved", { name: partName(at.node.part, labels), done, index: at.index + 1, count: siblings }));
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const modifier = event.ctrlKey || event.metaKey;
    if (!modifier) {
      return;
    }
    const key = event.key.toLowerCase();
    if (key === "z" && !event.shiftKey) {
      event.preventDefault();
      undo();
    } else if ((key === "z" && event.shiftKey) || key === "y") {
      event.preventDefault();
      redo();
    }
  };

  const inlineRules = { marks: rules.marks, links: rules.links };

  const partEditor = (node: PartNode, part: Part, depth: number): ReactNode => {
    const name = `${labels[part.kind] ?? part.kind} ${String(depth)}`;
    const control = `${id}-${part.id}`;
    const settings = kindOf(part.kind)?.settings ?? null;
    switch (part.kind) {
      case "piece":
        return (
          <div className="composer__fields">
            <PluginPieceFields
              id={control}
              choices={Array.isArray(settings?.pieces) ? (settings.pieces as PluginPieceChoice[]) : []}
              value={{ plugin: part.plugin, name: part.name, settings: part.settings ?? {} }}
              errors={() => []}
              onChange={(piece) => {
                update(part.id, () => ({ ...part, ...piece }));
              }}
            />
          </div>
        );
      case "paragraph": {
        const at = locateNode(nodes, part.id);
        return (
          <RunEditor
            id={control}
            label={partName(part, labels)}
            runs={part.text}
            rules={inlineRules}
            announce={announce}
            placeholder={t("admin-editor-paragraph-placeholder")}
            onChange={(text) => {
              update(part.id, () => ({ ...part, text }), true);
            }}
            onEnter={(before, after) => {
              if (at === null) {
                return;
              }
              const updated = fromNodes(updateNode(nodes, part.id, (current) => ({ ...current, part: { ...part, text: before } })));
              const taken = partIds(updated);
              const newId = newPartId(taken);
              const [created] = toNodes([{ kind: "paragraph", id: newId, text: after }]);
              if (created === undefined || full) {
                return;
              }
              commit(fromNodes(insertNode(toNodes(updated), at.parentId, at.index + 1, created)));
              setFocusWanted({ id: newId, at: "start" });
              announce(t("admin-editor-new-paragraph"));
            }}
            onBackspaceEmpty={() => {
              remove(part.id);
            }}
            onSlash={() => {
              const where = locateNode(nodes, part.id);
              setInserting({ parentId: where?.parentId ?? null, index: (where?.index ?? 0) + 1, replace: part.id });
            }}
          />
        );
      }
      case "heading":
        return (
          <div className="composer__fields">
            <Select
              id={`${control}-level`}
              aria-label={t("admin-editor-heading-level")}
              value={String(part.level)}
              options={numberList(settings, "levels", [2, 3, 4]).map((level) => ({ value: String(level), label: t("admin-editor-level", { level }) }))}
              onValueChange={(level) => {
                update(part.id, () => ({ ...part, level: Number(level) }));
              }}
            />
            <RunEditor
              id={control}
              label={partName(part, labels)}
              runs={part.text}
              rules={inlineRules}
              announce={announce}
              onChange={(text) => {
                update(part.id, () => ({ ...part, text }), true);
              }}
            />
          </div>
        );
      case "quote":
        return (
          <div className="composer__fields">
            <RunEditor
              id={control}
              label={partName(part, labels)}
              runs={part.text}
              rules={inlineRules}
              announce={announce}
              onChange={(text) => {
                update(part.id, () => ({ ...part, text }), true);
              }}
            />
            <TextInput
              id={`${control}-citation`}
              aria-label={t("admin-editor-citation")}
              placeholder={t("admin-editor-citation")}
              maxLength={512}
              value={part.citation ?? ""}
              onValueChange={(citation) => {
                update(part.id, () => (citation === "" ? omit(part, "citation") : { ...part, citation }), true);
              }}
            />
          </div>
        );
      case "list":
        return (
          <div className="composer__fields">
            <label className="composer__check">
              <Checkbox
                id={`${control}-ordered`}
                checked={part.ordered}
                onCheckedChange={(ordered) => {
                  update(part.id, () => ({ ...part, ordered }));
                }}
              />{" "}
              {t("admin-editor-numbered")}
            </label>
            <ol className="composer__items">
              {part.items.map((item, index) => (
                // List items have no identity of their own: position is theirs.
                <li key={index}>
                  <RunEditor
                    id={`${control}-item-${String(index)}`}
                    label={t("admin-editor-list-item", { n: index + 1, name })}
                    runs={item}
                    rules={inlineRules}
                    announce={announce}
                    onChange={(text) => {
                      update(part.id, () => ({ ...part, items: part.items.map((old, at) => (at === index ? text : old)) }), true);
                    }}
                    onEnter={(before, after) => {
                      update(part.id, () => ({ ...part, items: [...part.items.slice(0, index), before, after, ...part.items.slice(index + 1)] }));
                    }}
                    onBackspaceEmpty={
                      part.items.length > 1
                        ? () => {
                            update(part.id, () => ({ ...part, items: part.items.filter((_, at) => at !== index) }));
                            announce(t("admin-editor-item-removed"));
                          }
                        : undefined
                    }
                  />
                </li>
              ))}
            </ol>
            <Button
              onClick={() => {
                update(part.id, () => ({ ...part, items: [...part.items, []] }));
              }}
            >
              {t("admin-editor-add-item")}
            </Button>
          </div>
        );
      case "code":
        return (
          <div className="composer__fields">
            <TextArea
              id={control}
              aria-label={t("admin-editor-code-of", { name })}
              className="input--code"
              rows={6}
              spellCheck={false}
              value={part.text}
              onValueChange={(text) => {
                update(part.id, () => ({ ...part, text }), true);
              }}
            />
            <TextInput
              id={`${control}-language`}
              aria-label={t("admin-editor-language")}
              placeholder={t("admin-editor-language-optional")}
              value={part.language ?? ""}
              onValueChange={(language) => {
                const clean = language.trim().toLowerCase();
                update(part.id, () => (clean === "" ? omit(part, "language") : { ...part, language: clean }), true);
              }}
            />
          </div>
        );
      case "separator":
        return <hr className="composer__separator" />;
      case "image":
      case "file": {
        const mediaValue: JsonValue =
          part.file === ""
            ? null
            : part.kind === "image"
              ? { file_id: part.file, alt: part.alt }
              : { file_id: part.file, ...(part.description === undefined ? {} : { description: part.description }) };
        return (
          <div className="composer__fields">
            <FileInput
              field={mediaField(part.kind, name)}
              value={mediaValue}
              control={{ id: control, "aria-label": name }}
              media={media}
              upload={upload}
              onChange={(next) => {
                const chosen = asMediaValue(next);
                if (part.kind === "image") {
                  update(part.id, () => ({ ...part, file: chosen?.file_id ?? "", alt: chosen?.alt ?? "" }));
                } else {
                  update(part.id, () => ({
                    ...omit(part, "description"),
                    file: chosen?.file_id ?? "",
                    ...(chosen?.description === undefined || chosen.description === "" ? {} : { description: chosen.description }),
                  }));
                }
              }}
            />
            {part.kind === "image" && (
              <RunEditor
                id={`${control}-caption`}
                label={t("admin-editor-caption-of", { name })}
                runs={part.caption ?? []}
                rules={inlineRules}
                announce={announce}
                onChange={(caption) => {
                  update(part.id, () => (caption.length === 0 ? omit(part, "caption") : { ...part, caption }), true);
                }}
              />
            )}
          </div>
        );
      }
      case "embed": {
        const types = stringList(settings, "types", ["content"]);
        return (
          <div className="composer__fields">
            {types.length > 1 && (
              <Select
                id={`${control}-type`}
                aria-label={t("admin-editor-item-kind")}
                value={part.entity_type}
                options={types.map((type) => ({ value: type, label: type }))}
                onValueChange={(entityType) => {
                  update(part.id, () => ({ ...part, entity_type: entityType, item: "" }));
                }}
              />
            )}
            <ReferencePicker
              targetType={part.entity_type}
              targetSubtypes={[]}
              value={part.item}
              control={{ id: control, "aria-label": t("admin-editor-item-shown", { name }) }}
              onChange={(item) => {
                update(part.id, () => ({ ...part, item }));
              }}
            />
          </div>
        );
      }
      case "table":
        return (
          <div className="composer__fields">
            <label className="composer__check">
              <Checkbox
                id={`${control}-header`}
                checked={part.header}
                onCheckedChange={(header) => {
                  update(part.id, () => ({ ...part, header }));
                }}
              />{" "}
              {t("admin-editor-header-row")}
            </label>
            <table className="composer__table">
              <tbody>
                {part.rows.map((row, rowIndex) => (
                  // Rows and cells have no identity of their own: position is theirs.
                  <tr key={rowIndex}>
                    {row.map((cell, cellIndex) => (
                      <td key={cellIndex}>
                        <RunEditor
                          id={`${control}-${String(rowIndex)}-${String(cellIndex)}`}
                          label={t("admin-editor-cell", { row: rowIndex + 1, column: cellIndex + 1, name })}
                          runs={cell}
                          rules={inlineRules}
                          announce={announce}
                          onChange={(text) => {
                            update(
                              part.id,
                              () => ({
                                ...part,
                                rows: part.rows.map((r, ri) => (ri === rowIndex ? r.map((c, ci) => (ci === cellIndex ? text : c)) : r)),
                              }),
                              true,
                            );
                          }}
                        />
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="composer__row-actions">
              <Button
                onClick={() => {
                  const width = part.rows[0]?.length ?? 1;
                  update(part.id, () => ({ ...part, rows: [...part.rows, Array.from({ length: width }, () => [])] }));
                }}
              >
                {t("admin-editor-add-row")}
              </Button>
              <Button
                onClick={() => {
                  update(part.id, () => ({ ...part, rows: part.rows.map((row) => [...row, []]) }));
                }}
              >
                {t("admin-editor-add-column")}
              </Button>
              <Button
                disabled={part.rows.length < 2}
                onClick={() => {
                  update(part.id, () => ({ ...part, rows: part.rows.slice(0, -1) }));
                }}
              >
                {t("admin-editor-remove-row")}
              </Button>
              <Button
                disabled={(part.rows[0]?.length ?? 0) < 2}
                onClick={() => {
                  update(part.id, () => ({ ...part, rows: part.rows.map((row) => row.slice(0, -1)) }));
                }}
              >
                {t("admin-editor-remove-column")}
              </Button>
            </div>
          </div>
        );
      case "columns":
        return (
          <div className="composer__columns">
            {node.children.map((column, index) => (
              <div key={column.id} className="composer__column" role="group" aria-label={t("admin-editor-column", { n: index + 1, name })}>
                {partList(column.children, column.id, depth + 1)}
              </div>
            ))}
          </div>
        );
      case "group":
        return (
          <div className="composer__fields">
            <TextInput
              id={`${control}-label`}
              aria-label={t("admin-editor-group-label")}
              placeholder={t("admin-editor-label-optional")}
              maxLength={512}
              value={part.label ?? ""}
              onValueChange={(text) => {
                update(part.id, () => (text === "" ? omit(part, "label") : { ...part, label: text }), true);
              }}
            />
            {partList(node.children, node.id, depth + 1)}
          </div>
        );
    }
  };

  const inserter = (parentId: string | null, index: number, replacing?: string) => {
    const open = inserting !== null && inserting.parentId === parentId && inserting.index === index && inserting.replace === replacing;
    return (
      <Inserter
        kinds={rules.kinds}
        open={open}
        disabled={full}
        label={replacing === undefined ? t("admin-editor-add-part") : t("admin-editor-change-to")}
        onOpen={() => {
          setInserting({ parentId, index, ...(replacing === undefined ? {} : { replace: replacing }) });
        }}
        onClose={() => {
          setInserting(null);
          if (replacing !== undefined) {
            setFocusWanted({ id: replacing, at: "start" });
          }
        }}
        onPick={(kind) => {
          setInserting(null);
          if (replacing !== undefined) {
            replace(replacing, kind);
          } else {
            insert(parentId, index, kind);
          }
        }}
        hideButton={replacing !== undefined}
      />
    );
  };

  const partList = (list: readonly PartNode[], parentId: string | null, depth: number): ReactNode => (
    <div className="composer__list">
      <ol className="composer__parts">
        {list.map((node, index) => {
          const part = node.part;
          if (part === null) {
            return null;
          }
          const name = partName(part, labels);
          const moves = partMoves(nodes, node.id, rules.max_depth);
          return (
            <li key={node.id} className="composer__part" data-part-id={node.id}>
              <div className="composer__bar" role="group" aria-label={t("admin-editor-part-position", { name, n: index + 1, count: list.length })}>
                <span className="composer__kind">{labels[part.kind] ?? part.kind}</span>
                <div className="reorder">
                  {MOVES.map(({ move: how, label: verb, short }) => (
                    <Button
                      key={how}
                      variant="ghost"
                      aria-label={t("admin-editor-part-action", { action: t(verb), name })}
                      disabled={!moves[how]}
                      onClick={() => {
                        move(node.id, how);
                      }}
                    >
                      {t(short)}
                    </Button>
                  ))}
                  <Button
                    variant="ghost"
                    aria-label={t("admin-editor-part-action", { action: t("common-remove"), name })}
                    onClick={() => {
                      remove(node.id);
                    }}
                  >
                    {t("common-remove")}
                  </Button>
                </div>
              </div>
              {partEditor(node, part, depth)}
              {inserting?.replace === node.id && inserter(parentId, index + 1, node.id)}
            </li>
          );
        })}
      </ol>
      {inserter(parentId, list.length)}
    </div>
  );

  return (
    // The composer's own shortcuts (undo, redo) are handled for every control inside it.
    // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions
    <div ref={root} id={id} className="composer" role="group" aria-label={label} onKeyDown={onKeyDown}>
      <div className="composer__history" role="toolbar" aria-label={t("admin-editor-history-of", { label })}>
        <Button variant="ghost" onClick={undo} aria-label={t("admin-editor-undo-shortcut")}>
          {t("admin-editor-undo")}
        </Button>
        <Button variant="ghost" onClick={redo} aria-label={t("admin-editor-redo-shortcut")}>
          {t("admin-editor-redo")}
        </Button>
        <span className="composer__count">
          {t("admin-editor-parts-count", { total, max: rules.max_parts })}
        </span>
      </div>
      {!rules.permitted && (
        <p className="field__error" role="alert">
          {t("admin-editor-not-permitted", { format: rules.format })}
        </p>
      )}
      {partList(nodes, null, 1)}
      <div role="status" aria-live="polite" className="visually-hidden">
        {announcement}
      </div>
    </div>
  );
}

interface InserterProps {
  kinds: readonly OfferedKind[];
  open: boolean;
  disabled: boolean;
  label: string;
  onOpen: () => void;
  onClose: () => void;
  onPick: (kind: PartKindName) => void;
  /** Only the menu (opened from `/` in a paragraph). */
  hideButton?: boolean;
}

/** A button that opens a menu of part kinds: arrow keys move, Enter picks, Escape closes. */
function Inserter({ kinds, open, disabled, label, onOpen, onClose, onPick, hideButton = false }: InserterProps) {
  const t = useT();
  const menu = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const [filter, setFilter] = useState("");
  const shown = kinds.filter((kind) => filter === "" || kind.label.toLowerCase().includes(filter) || kind.name.includes(filter));

  // Focus the first kind when the menu opens, and again when typing narrowed it.
  useEffect(() => {
    if (open) {
      menu.current?.querySelector<HTMLButtonElement>("button")?.focus();
    }
  }, [open, filter]);

  const close = () => {
    setFilter("");
    onClose();
    button.current?.focus();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const items = [...(menu.current?.querySelectorAll<HTMLButtonElement>("button") ?? [])];
    const at = items.findIndex((item) => item === document.activeElement);
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next = event.key === "ArrowDown" ? (at + 1) % items.length : (at - 1 + items.length) % items.length;
      items[next]?.focus();
    } else if (event.key === "Home" || event.key === "End") {
      event.preventDefault();
      (event.key === "Home" ? items[0] : items.at(-1))?.focus();
    } else if (event.key === "Escape") {
      event.preventDefault();
      close();
    } else if (event.key.length === 1 && /[a-z]/i.test(event.key)) {
      setFilter((current) => `${current}${event.key.toLowerCase()}`);
    } else if (event.key === "Backspace") {
      setFilter((current) => current.slice(0, -1));
    }
  };

  return (
    <div className="composer__inserter">
      {!hideButton && (
        <button
          ref={button}
          type="button"
          className="btn btn--secondary"
          aria-haspopup="menu"
          aria-expanded={open}
          disabled={disabled}
          onClick={() => {
            if (open) {
              close();
            } else {
              onOpen();
            }
          }}
        >
          {label}
        </button>
      )}
      {open && (
        <div ref={menu} className="composer__menu" role="menu" aria-label={t("admin-editor-choose-kind", { label })} tabIndex={-1} onKeyDown={onKeyDown}>
          {shown.map((kind) => (
            <button
              key={kind.name}
              type="button"
              role="menuitem"
              className="composer__menu-item"
              onClick={() => {
                setFilter("");
                onPick(kind.name);
              }}
            >
              {kind.label}
            </button>
          ))}
          {shown.length === 0 && <p className="composer__menu-empty">{t("admin-editor-no-kind", { filter })}</p>}
        </div>
      )}
    </div>
  );
}
