import { useId, useRef, useState } from "react";
import { useMessages } from "../../hooks/useMessages";
import { AS, FOLDS_FROM } from "../../lib/table";
import { Button } from "../Button";
import { useClock, useHydrated } from "../display";
import { useDocument, useWord } from "./context";
import { Said, shownWords } from "./moment";
import { sendThroughApp } from "./send";
import { isRecord, list, records, submission, text, type Untrusted } from "./values";

/** Buttons that send their own ticket to their own address. None is red: that is for where it is asked. */
function ActionButtons({ actions, row }: { actions: Untrusted[]; row?: string }) {
  const word = useWord();
  const { pluginId } = useDocument();
  return (
    <>
      {actions.map((action, index) => {
        const target = submission(pluginId, action.action, false);
        const label = text(action.label);
        return target === null ? null : (
          <Button
            key={index}
            type="submit"
            formAction={target}
            name="_ticket"
            value={text(action.ticket)}
            aria-label={row === undefined ? undefined : word("row-action", { action: label, row })}
          >
            {label}
          </Button>
        );
      })}
    </>
  );
}

/** The actions of a row; those behind "More" are shown with the others until scripts run. */
function RowActions({ actions, row }: { actions: Untrusted[]; row: string }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const hydrated = useHydrated();
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const id = useId();
  const more = actions.filter((action) => action.more === true && submission(pluginId, action.action, false) !== null);
  if (!hydrated || more.length === 0) {
    return <ActionButtons actions={actions} row={row} />;
  }
  return (
    <>
      <ActionButtons actions={actions.filter((action) => action.more !== true)} row={row} />
      {/* Escape is heard from the buttons in here, which can have the focus themselves. */}
      {/* eslint-disable-next-line jsx-a11y/no-static-element-interactions */}
      <div
        className="ui-more"
        onKeyDown={(event) => {
          if (event.key === "Escape" && open) {
            event.preventDefault();
            event.stopPropagation();
            setOpen(false);
            button.current?.focus();
          }
        }}
      >
        <button
          ref={button}
          type="button"
          className="btn btn--secondary ui-more__button"
          aria-expanded={open}
          aria-controls={id}
          aria-label={word("row-action", { action: word("more"), row })}
          onClick={() => {
            setOpen(!open);
          }}
        >
          {word("more")}
        </button>
        <div id={id} className="ui-more__actions" hidden={!open}>
          <ActionButtons actions={more} row={row} />
        </div>
      </div>
    </>
  );
}

type Sorted = { column: number; down: boolean } | null;

/** Numbers by size, everything else by the language's order. */
function comparing(lang: string): (a: string, b: string) => number {
  const collator = new Intl.Collator(lang, { numeric: true, sensitivity: "base" });
  return (a, b) => {
    const [x, y] = [Number(a), Number(b)];
    return a.trim() !== "" && b.trim() !== "" && !Number.isNaN(x) && !Number.isNaN(y) ? x - y : collator.compare(a, b);
  };
}

/**
 * Rows of text. Sorting and filtering what is shown need scripts, so their controls appear with
 * them; actions are forms, which do not.
 */
export function TableView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { lang } = useMessages();
  const { admin, inPlace } = useDocument();
  const hydrated = useHydrated();
  const zone = useClock();
  const id = useId();
  const [sorted, setSorted] = useState<Sorted>(null);
  const [query, setQuery] = useState("");
  const columns = list(node.columns).map(text);
  const bulk = isRecord(node.bulk) ? node.bulk : null;
  const given = list(bulk?.chosen).map(text);
  const [chosen, setChosen] = useState<ReadonlySet<string>>(() => new Set(given));
  // A table that is drawn again in place keeps the reader's ticks, unless the plugin says others.
  const [said, setSaid] = useState(given.join("\n"));
  if (said !== given.join("\n")) {
    setSaid(given.join("\n"));
    setChosen(new Set(given));
  }
  const ids = list(bulk?.ids).map(text);
  const bulkActions = records(bulk?.actions);
  const actions = list(node.actions).map(records);
  const rows = list(node.rows).map((row, index) => ({ index, cells: columns.map((_, at) => text(list(row)[at])), id: ids[index] }));
  if (rows.length === 0) {
    return <p className="empty-state">{word("no-rows")}</p>;
  }
  const wanted = query.trim().toLocaleLowerCase(lang);
  const visible = rows.filter((row) => wanted === "" || row.cells.some((cell) => shownWords(cell, lang, zone).toLocaleLowerCase(lang).includes(wanted)));
  if (sorted !== null) {
    const compare = comparing(lang);
    visible.sort((a, b) => compare(a.cells[sorted.column] ?? "", b.cells[sorted.column] ?? "") * (sorted.down ? -1 : 1));
  }
  const choosable = bulkActions.length > 0;
  const hasActions = actions.some((each) => each.length > 0);
  const folds = columns.length + (choosable ? 1 : 0) + (hasActions ? 1 : 0) >= FOLDS_FROM;
  const sortable = hydrated && node.sortable === true;
  const visibleIds = visible.flatMap((row) => (row.id === undefined ? [] : [row.id]));
  const allChosen = visibleIds.length > 0 && visibleIds.every((each) => chosen.has(each));
  const send = admin && inPlace !== true
    ? (event: Parameters<typeof sendThroughApp>[0]) => {
        sendThroughApp(event, "", false);
      }
    : undefined;
  return (
    <div className="ui-table">
      {hydrated && node.filterable === true && (
        <div className="ui-table__filter">
          <label htmlFor={`${id}-filter`} className="field__label">
            {word("filter")}
          </label>
          <input
            id={`${id}-filter`}
            type="search"
            className="input"
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
            }}
          />
          <p role="status">{query === "" ? "" : word("filtered", { shown: visible.length, total: rows.length })}</p>
        </div>
      )}
      {/* A wide table scrolls, which the keyboard must be able to do too. */}
      {/* eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex */}
      <div className="table-wrap" tabIndex={0} role="group" aria-label={word("table")}>
        <table className={folds ? "table table--folds" : "table"} {...AS.table}>
          <caption className="visually-hidden">{word("table")}</caption>
          <thead {...AS.group} className={sortable || (choosable && hydrated) ? "table__tools" : undefined}>
            <tr {...AS.row}>
              {choosable && (
                <th scope="col" {...AS.heading}>
                  {hydrated ? (
                    <label className="ui-table__all">
                      <input
                        type="checkbox"
                        checked={allChosen}
                        onChange={() => {
                          setChosen(allChosen ? new Set() : new Set(visibleIds));
                        }}
                      />
                      <span>{word("choose-all")}</span>
                    </label>
                  ) : (
                    <span className="visually-hidden">{word("bulk")}</span>
                  )}
                </th>
              )}
              {columns.map((column, index) => {
                const here = sorted?.column === index ? sorted : null;
                return (
                  <th key={index} scope="col" {...AS.heading} aria-sort={here === null ? undefined : here.down ? "descending" : "ascending"}>
                    {sortable ? (
                      <button
                        type="button"
                        className="ui-table__sort"
                        onClick={() => {
                          setSorted({ column: index, down: here !== null && !here.down });
                        }}
                      >
                        {column} <span aria-hidden="true">{here === null ? "↕" : here.down ? "↓" : "↑"}</span>
                      </button>
                    ) : (
                      column
                    )}
                  </th>
                );
              })}
              {hasActions && <th scope="col" {...AS.heading}>{word("actions")}</th>}
            </tr>
          </thead>
          <tbody {...AS.group}>
            {visible.map((row) => {
              const name = shownWords(row.cells.find((cell) => cell !== "") ?? String(row.index + 1), lang, zone);
              const rowId = row.id;
              return (
                <tr key={row.index} {...AS.row}>
                  {choosable && (
                    <td {...AS.cell}>
                      {rowId !== undefined && (
                        <input
                          type="checkbox"
                          form={`${id}-bulk`}
                          name={text(bulk?.field)}
                          value={rowId}
                          aria-label={word("choose-row", { row: name })}
                          checked={chosen.has(rowId)}
                          onChange={() => {
                            const next = new Set(chosen);
                            if (!next.delete(rowId)) {
                              next.add(rowId);
                            }
                            setChosen(next);
                          }}
                        />
                      )}
                    </td>
                  )}
                  {row.cells.map((cell, index) => (
                    <td key={index} {...AS.cell} className={index === 0 ? "table__name" : undefined} data-label={index === 0 || cell === "" ? undefined : columns[index]}>
                      <Said words={cell} />
                    </td>
                  ))}
                  {hasActions && (
                    <td {...AS.cell} className="table__actions">
                      <form method="post" className="ui-actions" onSubmit={send}>
                        <RowActions actions={actions[row.index] ?? []} row={name} />
                      </form>
                    </td>
                  )}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {choosable && (
        <form id={`${id}-bulk`} method="post" className="ui-actions ui-actions--bulk" onSubmit={send}>
          <span>{word("bulk")}</span>
          <ActionButtons actions={bulkActions} />
        </form>
      )}
    </div>
  );
}
