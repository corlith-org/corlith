/** What a part says and does: its text (edited on the page), its link, its order of tabs or columns. */
import { useRef } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import type { DesignedPart, PartItem } from "../../types/design";
import { COLUMNS, ITEMS } from "../clipboard/limits";
import { without } from "../controls/types";
import { FileField, IconField } from "../library/fields";
import { useDesignActions } from "../move/actions";
import { itemIds, type PartNode } from "../store/document";
import { useDesignStore } from "../store/hooks";
import { withoutColumn } from "../store/places";
import { fieldsFor, withContent, type ContentField } from "./content";
import { Field } from "./Fields";
import { PieceFields } from "./PieceFields";

export function ContentTab({ node }: { node: PartNode }) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const { part } = node;
  const fields = fieldsFor(part);
  const set = (field: ContentField, value: unknown, gesture?: string) => {
    actions.run({ do: "set_content", id: part.id, part: withContent(part, field, value) }, { gesture });
  };
  const done = () => {
    store.closeStep();
  };
  return (
    <div className="design-tab">
      {fields.length === 0 && part.kind !== "piece" && node.slots.length < 2 && <p className="design-panel__note">{t("admin-design-content-none")}</p>}
      {fields.length > 0 && (
        <div className="design-fields">
          {fields.map((field) => (
            <Field key={field.key} field={field} part={part} set={(value, gesture) => { set(field, value, gesture); }} done={done} />
          ))}
        </div>
      )}
      {part.kind === "piece" && <PieceFields part={part} />}
      <Items node={node} />
    </div>
  );
}

/** Tabs, slides, panels and columns: their titles and their order. */
function Items({ node }: { node: PartNode }) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const list = useRef<HTMLOListElement>(null);
  const { part } = node;
  if (part.kind !== "columns" && !(itemIds(part).length > 0 && node.slots.length > 0)) {
    return null;
  }
  const items = "items" in part && part.kind !== "list" && part.kind !== "gallery" ? (part.items as PartItem[]) : null;
  const titles = items?.map(({ title }) => title) ?? node.slots.map((_, index) => t("admin-design-column", { number: index + 1 }));
  const change = (next: PartItem[]) => actions.run({ do: "set_content", id: part.id, part: { ...part, items: next } as unknown as DesignedPart });
  // A flip box has exactly two sides.
  const grows = part.kind !== "flip";
  const [least, most] = items === null ? [2, COLUMNS] : [1, ITEMS];
  const remove = (index: number) => {
    if (items !== null) {
      change(items.filter((_, at) => at !== index));
      return;
    }
    const command = withoutColumn(store.doc, part.id, index);
    if (command === null) {
      actions.refuse("holds_parts");
    } else {
      actions.run(command, { name: "set_content", joins: false, select: [part.id] });
    }
  };
  const add = () => {
    if (part.kind === "columns") {
      actions.run({ do: "set_content", id: part.id, part: { ...part, columns: [...part.columns, { parts: [] }] } });
    } else if (items !== null) {
      change([...items, { id: store.ids()(), title: t("admin-design-new-item", { number: items.length + 1 }), parts: [] }]);
    }
    store.closeStep();
  };
  return (
    <section className="design-settings__group" aria-label={t("admin-design-order")}>
      {items === null && !store.mayDesign ? null : <h3>{t("admin-design-order")}</h3>}
      <ol className="design-items" ref={list}>
        {titles.map((title, index) => {
          const name = title === "" ? String(index + 1) : title;
          const move = (to: number, way: "up" | "down") => {
            actions.moveItem(part.id, index, to, name);
            // Focus stays on what was moved; at an end its other button takes it.
            requestAnimationFrame(() => {
              const row = list.current?.children[to];
              (row?.querySelector<HTMLElement>(`[data-way="${way}"]:not(:disabled)`) ?? row?.querySelector<HTMLElement>("[data-way]:not(:disabled)"))?.focus();
            });
          };
          return (
            <li key={itemIds(part)[index] ?? index}>
              {items === null ? (
                <span>{name}</span>
              ) : (
                <input className="input" aria-label={t("admin-design-title-number", { number: index + 1 })} value={title} onBlur={() => { store.closeStep(); }} onChange={(event) => { change(items.map((item, at) => (at === index ? { ...item, title: event.target.value } : item))); }} />
              )}
              {/* A slide's title is only read out: an icon would show nowhere. */}
              {items?.[index] !== undefined && part.kind !== "slides" && <IconField label={t("admin-design-icon-of", { name })} value={items[index].icon} onChange={(icon) => { change(items.map((item, at) => (at === index ? { ...item, icon } : item))); }} onClear={() => { change(items.map((item, at) => (at === index ? without(item, "icon") : item))); }} />}
              {part.kind === "accordion" && (
                <label className="design-check">
                  <input
                    type="checkbox"
                    checked={part.items[index]?.open === true}
                    onChange={(event) => {
                      const open = event.target.checked;
                      // With one open at a time, opening this one closes the others.
                      change(part.items.map((item, at) => (at === index ? (open ? { ...item, open } : without(item, "open")) : open && (part.one_open === true || part.strips === true) ? without(item, "open") : item)));
                      store.closeStep();
                    }}
                  />
                  <span>{t("admin-design-item-open", { name })}</span>
                </label>
              )}
              {part.kind === "accordion" && part.strips === true && (
                <FileField
                  use="image"
                  label={t("admin-design-picture-of", { name })}
                  value={part.items[index]?.picture ?? ""}
                  onChange={(picture) => { change(part.items.map((item, at) => (at === index ? { ...item, picture } : item))); store.closeStep(); }}
                  onClear={() => { change(part.items.map((item, at) => (at === index ? without(item, "picture") : item))); store.closeStep(); }}
                />
              )}
              {store.mayDesign && (
                <>
                  <button type="button" className="design-mini" data-way="up" aria-label={t("admin-design-item-up", { name })} disabled={index === 0} onClick={() => { move(index - 1, "up"); }}>
                    ↑
                  </button>
                  <button type="button" className="design-mini" data-way="down" aria-label={t("admin-design-item-down", { name })} disabled={index === titles.length - 1} onClick={() => { move(index + 1, "down"); }}>
                    ↓
                  </button>
                  {grows && (
                    <button type="button" className="design-mini" aria-label={t("admin-design-remove-named", { name })} disabled={titles.length <= least} onClick={() => { remove(index); }}>
                      ×
                    </button>
                  )}
                </>
              )}
            </li>
          );
        })}
      </ol>
      {grows && store.mayDesign && (
        <Button className="design-small" disabled={titles.length >= most} onClick={add}>
          {t(items === null ? "admin-design-add-column" : "admin-design-add-item")}
        </Button>
      )}
    </section>
  );
}
