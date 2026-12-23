import { useCallback, useEffect, useRef, useState } from "react";
import { useT } from "../hooks/useMessages";
import { useCan } from "../hooks/useShared";
import { pluginPartUrl } from "../lib/routes";
import { StreamError, getJson, postJson } from "../lib/stream";
import type { PanelProposal, PluginPart } from "../types/contract";
import type { JsonValue } from "../types/json";
import type { UiDocument, UiNode } from "../types/ui-document";
import { Button } from "./Button";
import { Notice } from "./display";
import { Boundary } from "./PageFailed";
import { UiDocumentView } from "./UiDocumentView";

/** Milliseconds between the last change of the form and the panels' next look at it. */
export const PANEL_DELAY = 1500;

/** The draft a panel is told of: the form's values as they would be saved. */
export interface PanelDraft {
  entity_type: string;
  subtype: string;
  id?: string;
  title: string;
  fields: Record<string, JsonValue>;
}

interface Drawn {
  document: UiDocument;
  proposals?: PanelProposal[];
}

function isDrawn(value: unknown): value is Drawn {
  return typeof value === "object" && value !== null && typeof (value as { document?: unknown }).document === "object";
}

const partKey = (part: PluginPart) => `${part.plugin}/${part.name}`;

/** The heading of a package's part, which always says whose it is. */
function PartHeading({ part, id }: { part: PluginPart; id: string }) {
  const t = useT();
  return (
    <header className="plugin-part__header">
      <h2 id={id}>{part.title}</h2>
      <p className="field__description">{t("admin-parts-from", { name: part.plugin_name })}</p>
    </header>
  );
}

/** What a package drew. If it cannot be shown, the page around it stays. */
function PartDocument({ part, document }: { part: PluginPart; document: UiDocument }) {
  const t = useT();
  return (
    <Boundary of={JSON.stringify(document)} instead={<p role="status">{t("admin-parts-failed")}</p>}>
      <UiDocumentView pluginId={part.plugin} document={document} />
    </Boundary>
  );
}

function PluginPanel({ part, draft, onTake }: { part: PluginPart; draft: PanelDraft; onTake: (field: string, value: JsonValue) => void }) {
  const t = useT();
  const [drawn, setDrawn] = useState<Drawn | null>(null);
  const [failed, setFailed] = useState(false);
  const json = JSON.stringify(draft);
  const first = useRef(true);
  const url = pluginPartUrl(part, "panels");
  useEffect(() => {
    const controller = new AbortController();
    const timer = setTimeout(
      () => {
        first.current = false;
        postJson(url, JSON.parse(json) as unknown, controller.signal)
          .then((answer) => {
            if (!controller.signal.aborted) {
              setFailed(!isDrawn(answer));
              setDrawn(isDrawn(answer) ? answer : null);
            }
          })
          .catch(() => {
            if (!controller.signal.aborted) {
              setFailed(true);
            }
          });
      },
      first.current ? 0 : PANEL_DELAY,
    );
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [url, json]);
  const id = `panel-${part.plugin}-${part.name}`;
  return (
    <section className="plugin-part" aria-labelledby={id}>
      <PartHeading part={part} id={id} />
      {failed && <p role="status">{t("admin-parts-failed")}</p>}
      {drawn !== null && <PartDocument part={part} document={drawn.document} />}
      {(drawn?.proposals ?? []).length > 0 && (
        <ul className="plugin-part__proposals" aria-label={t("admin-parts-proposals")}>
          {drawn?.proposals?.map((proposal, at) => (
            <li key={`${proposal.field}-${String(at)}`}>
              <strong>{proposal.label}</strong>
              <span>{typeof proposal.value === "string" ? proposal.value : JSON.stringify(proposal.value)}</span>
              <Button
                aria-label={t("admin-parts-take-aria", { label: proposal.label })}
                onClick={() => {
                  onTake(proposal.field, proposal.value);
                }}
              >
                {t("admin-parts-take")}
              </Button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/**
 * The panels of packages beside the content form. They look at the draft a while after it last
 * changed; what they propose goes into the form only when the person takes it over.
 */
export function PluginPanels({ panels, draft, onTake }: { panels: readonly PluginPart[]; draft: PanelDraft; onTake: (field: string, value: JsonValue) => void }) {
  const t = useT();
  if (panels.length === 0) {
    return null;
  }
  return (
    <aside className="plugin-parts" aria-label={t("admin-parts-panels")}>
      {panels.map((part) => (
        <PluginPanel key={partKey(part)} part={part} draft={draft} onTake={onTake} />
      ))}
    </aside>
  );
}

/** Whether any of `nodes` shows something: headings and frames around nothing do not. */
export function showsAnything(nodes: readonly UiNode[]): boolean {
  return nodes.some((node) => {
    switch (node.type) {
      case "heading":
        return false;
      case "text":
        return node.text.trim() !== "";
      case "section":
      case "region":
      case "updates":
        return showsAnything(node.children);
      case "columns":
        return node.columns.some(showsAnything);
      default:
        return true;
    }
  });
}

function PluginCard({ part, onFailed }: { part: PluginPart; onFailed: (key: string) => void }) {
  const [drawn, setDrawn] = useState<Drawn | null>(null);
  const url = pluginPartUrl(part, "cards");
  const key = partKey(part);
  useEffect(() => {
    const controller = new AbortController();
    getJson(url, controller.signal)
      .then((answer) => {
        if (controller.signal.aborted) {
          return;
        }
        if (isDrawn(answer)) {
          setDrawn(answer);
        } else {
          onFailed(key);
        }
      })
      .catch(() => {
        if (!controller.signal.aborted) {
          onFailed(key);
        }
      });
    return () => {
      controller.abort();
    };
  }, [url, key, onFailed]);
  // Nothing to show, or not yet: no heading over an empty place.
  if (drawn === null || !showsAnything(drawn.document.body ?? [])) {
    return null;
  }
  const id = `card-${part.plugin}-${part.name}`;
  return (
    <section className="plugin-part" aria-labelledby={id}>
      <PartHeading part={part} id={id} />
      <PartDocument part={part} document={drawn.document} />
    </section>
  );
}

/** The cards of packages on the dashboard. Whoever looks after plugins is told which failed. */
export function PluginCards({ cards }: { cards: readonly PluginPart[] }) {
  const t = useT();
  const can = useCan();
  const [failed, setFailed] = useState<readonly string[]>([]);
  const onFailed = useCallback((key: string) => {
    setFailed((before) => (before.includes(key) ? before : [...before, key]));
  }, []);
  const broken = can("plugin.administer") ? cards.filter((part) => failed.includes(partKey(part))) : [];
  return cards.length === 0 ? null : (
    <>
      {broken.length > 0 && (
        <Notice level="warning">
          <p>{t("admin-parts-cards-failed")}</p>
          <ul>
            {broken.map((part) => (
              <li key={partKey(part)}>{`${part.plugin_name}: ${part.title}`}</li>
            ))}
          </ul>
        </Notice>
      )}
      <div className="plugin-parts plugin-parts--cards">
        {cards.map((part) => (
          <PluginCard key={partKey(part)} part={part} onFailed={onFailed} />
        ))}
      </div>
    </>
  );
}

export type PluginCells = Record<string, Record<string, string>>;

/** The text of each column of a package for the items `ids`, by column and item. */
export function usePluginCells(columns: readonly PluginPart[], entityType: string, ids: readonly string[]): PluginCells {
  const [cells, setCells] = useState<PluginCells>({});
  const asked = JSON.stringify({ columns, entityType, ids });
  useEffect(() => {
    const now = JSON.parse(asked) as { columns: PluginPart[]; entityType: string; ids: string[] };
    const controller = new AbortController();
    if (now.ids.length > 0) {
      for (const part of now.columns) {
        postJson(pluginPartUrl(part, "columns"), { entity_type: now.entityType, ids: now.ids }, controller.signal)
          .then((answer) => {
            const found = (answer as { cells?: Record<string, string> }).cells;
            if (found !== undefined && !controller.signal.aborted) {
              setCells((previous) => ({ ...previous, [partKey(part)]: found }));
            }
          })
          // A column a package cannot fill stays empty; the list is complete without it.
          .catch(() => undefined);
      }
    }
    return () => {
      controller.abort();
    };
  }, [asked]);
  return cells;
}

export function cellOf(cells: PluginCells, part: PluginPart, id: string): string {
  const column = Object.hasOwn(cells, partKey(part)) ? cells[partKey(part)] : undefined;
  return column !== undefined && Object.hasOwn(column, id) ? (column[id] ?? "") : "";
}

export interface ActionOutcome {
  message: string;
  failed: Record<string, string>;
}

/** Have a package do its action with `ids`. */
export async function runListAction(part: PluginPart, entityType: string, ids: readonly string[], problem: string): Promise<ActionOutcome> {
  try {
    const answer = (await postJson(pluginPartUrl(part, "actions"), { entity_type: entityType, ids })) as Partial<ActionOutcome>;
    return { message: answer.message ?? "", failed: answer.failed ?? {} };
  } catch (error) {
    return { message: error instanceof StreamError ? error.message : problem, failed: {} };
  }
}
