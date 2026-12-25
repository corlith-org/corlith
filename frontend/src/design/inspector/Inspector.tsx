/**
 * The settings of what is selected: what it says, how it looks, and what is needed now and then.
 * Looks are for the screen size chosen in the bar and the state chosen here.
 */
import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import type { DesignEditProps, Look, PageDesign } from "../../types/design";
import { isEditedInPlace } from "../canvas/CanvasPart";
import { PAGE_CLASS } from "../canvas/looks";
import { elementOf } from "../canvas/geometry";
import { TABLE } from "../compile/compile";
import { SelectControl } from "../controls/basic";
import { ToTopField } from "../controls/ToTop";
import type { Folds } from "../controls/Fold";
import { areaName } from "../controls/words";
import { useActionsState, useDesignActions, type SettingsTab } from "../move/actions";
import { KindIcon } from "../move/icons";
import { stylesOf } from "../store/commands";
import { areasOf } from "../store/document";
import { useDesign, useDesignStore } from "../store/hooks";
import { fullName, shortName, whereText } from "../store/words";
import { useSite } from "../site/store";
import { ContentTab } from "./ContentTab";
import { Drawings } from "./Drawings";
import { MoreTab } from "./MoreTab";
import { originOf, type SharedStyle } from "./origin";
import { StateSelect } from "./StateSelect";
import { mayMove } from "./groups";
import { StyleFields, whereName } from "./StyleFields";
import { messageId } from "../../lib/messages";
import { SEVERAL_LOOKS } from "../store/history";

const TAB_NAMES: Readonly<Record<string, string>> = {
  content: messageId("admin-design-tab-content"),
  style: messageId("admin-design-tab-style"),
  more: messageId("admin-design-tab-more"),
};

const FRAME_NAMES: Readonly<Record<string, string>> = {
  theme: messageId("admin-design-frame-theme"),
  full_width: messageId("admin-design-frame-full-width"),
  blank: messageId("admin-design-frame-blank"),
};

type Tab = SettingsTab;
const NO_SHARED: readonly SharedStyle[] = [];

export function Inspector({ may, folds }: { may: DesignEditProps["may"]; folds: Folds }) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const doc = useDesign((state) => state.doc);
  const head = useDesign((state) => state.head);
  const selected = useDesign((state) => state.selected);
  const panel = useRef<HTMLDivElement>(null);
  const wanted = useActionsState((state) => state.tab);
  const sought = useActionsState((state) => state.sought);
  const setTab = (tab: Tab) => { actions.chooseTab(tab); };
  useEffect(
    () =>
      actions.onFocus("right", () => {
        const first = panel.current?.querySelector<HTMLElement>("button:not([tabindex='-1']), input, select, textarea, [tabindex='0']");
        (first ?? panel.current)?.focus();
      }),
    [actions],
  );
  const node = head === null ? undefined : doc.nodes.get(head);
  useEffect(() => {
    if (sought.count === 0) {
      return;
    }
    const seek = () => (sought.field === undefined ? null : panel.current?.querySelector<HTMLElement>(`[data-field="${sought.field}"], [data-property="${sought.field}"] .design-property__control`));
    const open = (fold: string) => {
      panel.current?.querySelector<HTMLElement>(`[data-fold="${fold}"] button[aria-expanded="false"]`)?.click();
    };
    const group = TABLE.properties.find(({ name }) => name === sought.field)?.group;
    // One frame for each press that opens a group, and one for its settings to be there.
    let frame = requestAnimationFrame(() => {
      if (seek() == null && group !== undefined) {
        open(group);
      }
      frame = requestAnimationFrame(() => {
        const place = seek();
        const first = place?.matches("input, select, textarea, button") === true ? place : place?.querySelector<HTMLElement>("input:not(:disabled), select, textarea, button, [tabindex='0']");
        if (first == null) {
          actions.focus("right");
        } else {
          first.focus();
          first.scrollIntoView({ block: "nearest" });
        }
      });
    });
    return () => {
      cancelAnimationFrame(frame);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only when it is asked for.
  }, [sought]);
  const mayStyle = store.mayDesign && !doc.follows;
  if (selected.length > 1) {
    return (
      <div ref={panel} tabIndex={-1} className="design-settings">
        <div className="design-settings__head">
          <h2 className="design-settings__title">{t("admin-design-parts-count", { count: selected.length })}</h2>
          {store.mayDesign && (
            <Button className="design-small" onClick={() => { actions.wrap(); }}>
              {t("admin-design-menu-wrap")}
            </Button>
          )}
        </div>
        <p className="design-panel__note">{t(mayStyle ? "admin-design-several-set" : "admin-design-several-help")}</p>
        {mayStyle && <StyleTab key={selected.join(" ")} part={selected[0] ?? null} others={selected.slice(1)} may={may} folds={folds} />}
      </div>
    );
  }
  const tabs: Tab[] = [...(node === undefined ? [] : ["content" as const]), ...(mayStyle ? ["style" as const, "more" as const] : [])];
  const tab = tabs.includes(wanted) ? wanted : tabs[0];
  return (
    <div ref={panel} tabIndex={-1} className="design-settings">
      <div className="design-settings__head">
        <h2 className="design-settings__title">
          {node !== undefined && <KindIcon kind={node.part.kind} />}
          <span>{node === undefined ? t("admin-design-the-page") : shortName(t, doc, node.id)}</span>
        </h2>
        {node !== undefined && isEditedInPlace(node.part) && (
          <Button className="design-small" onClick={() => { store.edit(node.id); }}>
            {t("admin-design-menu-edit")}
          </Button>
        )}
      </div>
      <p className="design-panel__note">{node === undefined ? t("admin-design-page-help") : whereText(t, doc, node.id)}</p>
      {doc.follows && <p className="design-panel__note">{t("admin-design-reason-follows")}</p>}
      {tab !== undefined && (
        <InspectorTabs tabs={tabs} chosen={tab} onChoose={setTab}>
          {tab === "content" && node !== undefined && <ContentTab key={node.id} node={node} />}
          {tab === "style" && node !== undefined && <Drawings key={`drawings ${node.id}`} node={node} />}
          {tab === "style" && <StyleTab key={node?.id ?? "page"} part={node?.id ?? null} may={may} folds={folds} />}
          {tab === "more" && (node === undefined ? <PageMore /> : <MoreTab key={node.id} node={node} maySiteStyles={may.site_styles} />)}
        </InspectorTabs>
      )}
    </div>
  );
}

function InspectorTabs({ tabs, chosen, onChoose, children }: { tabs: readonly Tab[]; chosen: Tab; onChoose: (tab: Tab) => void; children: ReactNode }) {
  const t = useT();
  const id = useId();
  return (
    <>
      <div
        role="tablist"
        tabIndex={-1}
        aria-label={t("admin-design-settings")}
        className="design-tabs design-tabs--settings"
        onKeyDown={(event) => {
          const at = tabs.indexOf(chosen);
          const mirrored = getComputedStyle(event.currentTarget).direction === "rtl";
          const step = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
          const to = step !== 0 ? (at + (mirrored ? -step : step) + tabs.length) % tabs.length : event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : -1;
          const next = tabs[to];
          if (next !== undefined) {
            event.preventDefault();
            onChoose(next);
            event.currentTarget.querySelectorAll<HTMLElement>("[role=tab]")[to]?.focus();
          }
        }}
      >
        {tabs.map((tab) => (
          <button key={tab} type="button" role="tab" id={`${id}-${tab}`} aria-selected={tab === chosen} aria-controls={`${id}-panel`} tabIndex={tab === chosen ? 0 : -1} onClick={() => { onChoose(tab); }}>
            {t(TAB_NAMES[tab] ?? tab)}
          </button>
        ))}
      </div>
      <div id={`${id}-panel`} role="tabpanel" aria-labelledby={`${id}-${chosen}`}>
        {children}
      </div>
    </>
  );
}

const NO_PARTS: readonly string[] = [];
const NO_GROUPS: readonly string[] = [];
const PICTURE_FIRST = ["picture_fit", "picture_point"];

function StyleTab({ part, others = NO_PARTS, may, folds }: { part: string | null; /** Parts that are given the same look with it. */ others?: readonly string[]; may: DesignEditProps["may"]; folds: Folds }) {
  const t = useT();
  const id = useId();
  const store = useDesignStore();
  const actions = useDesignActions();
  const doc = useDesign((state) => state.doc);
  const device = useDesign((state) => state.device);
  const state = useDesign((now) => now.state);
  const version = useDesign((now) => now.version);
  const devices = useSite((site) => site.saved.devices);
  const allShared = useSite((site) => site.value.shared);
  const [chosenArea, setArea] = useState("self");
  const node = part === null ? undefined : doc.nodes.get(part);
  const kind = node?.part.kind ?? "page";
  const areas = others.length > 0 ? ["self"] : areasOf(kind);
  const area = areas.includes(chosenArea) ? chosenArea : "self";
  const sharedBy = (id: string | null) => {
    const names = id === null ? undefined : doc.entries.get(id)?.shared;
    return names === undefined ? NO_SHARED : allShared.filter(({ name }) => names.includes(name));
  };
  const kindsOf = [kind, ...others.map((id) => doc.nodes.get(id)?.part.kind ?? "page")];
  const all = kindsOf.join(" ");
  /** What every selected part takes. The same list each time, or what is drawn would be asked for without end. */
  const common = useMemo(() => {
    const [first = NO_GROUPS, ...rest] = all.split(" ").map((one) => TABLE.kinds[one]?.self ?? NO_GROUPS);
    return first.filter((group) => rest.every((groups) => groups.includes(group)));
  }, [all]);
  // Another part is not looked at as if it were pointed at.
  useEffect(
    () => () => {
      store.setState(undefined);
    },
    [store],
  );
  const target = { state, device };
  const layoutOf = (which: string | null, inside: string) => originOf("layout", stylesOf(doc, which, inside), { device }, devices).value as Look["layout"];
  const around = node?.parent ?? null;
  const elementIn = useCallback(
    (inside: string) => (): Element | null => {
      const { root } = actions;
      if (root === null) {
        return null;
      }
      return part === null ? (root.closest(`.${PAGE_CLASS}`) ?? root) : inside === "self" ? elementOf(root, part) : (elementOf(root, part)?.querySelector(`.l-${inside}-${part}`) ?? null);
    },
    [actions, part],
  );
  const permitted = (permission: string) => permission !== "design.overlay" || may.overlay;
  const fields = (inside: string, only?: readonly string[]) => (
    <StyleFields
      key={inside}
      kind={inside === "self" && others.length === 0 ? kind : null}
      moves={inside === "self" && mayMove(kind)}
      pseudo={TABLE.pseudo[inside]}
      groups={others.length > 0 ? common : (TABLE.kinds[kind]?.[inside] ?? NO_GROUPS)}
      styles={stylesOf(doc, part, inside)}
      target={target}
      devices={devices}
      shared={inside === "self" ? sharedBy(part) : NO_SHARED}
      others={others.map((id) => ({ styles: stylesOf(doc, id, "self"), shared: sharedBy(id) }))}
      arrangement={{ own: layoutOf(part, inside), around: around === null ? undefined : layoutOf(around, doc.nodes.get(around)?.part.kind === "columns" ? "column" : "self"), list: kind === "list" }}
      element={elementIn(inside)}
      version={version}
      may={permitted}
      folds={folds}
      only={only}
      done={() => { store.closeStep(); }}
      say={(text) => { actions.say(text); }}
      set={(values, gesture) => {
        const commands = [part, ...others].map((id) => {
          // A point that stays in sight says nothing while the whole picture is shown.
          const cut = values.picture_point != null && originOf("picture_fit", stylesOf(doc, id, inside), target, devices).kind === "theme";
          return { do: "set_style" as const, target: { ...store.target(inside), part: id }, values: cut ? { picture_fit: "cover" as const, ...values } : values };
        });
        const [only] = commands;
        if (commands.length > 1) {
          actions.run({ do: "together", name: SEVERAL_LOOKS, commands }, { gesture });
        } else if (only !== undefined) {
          actions.run(only, { gesture });
        }
      }}
    />
  );
  return (
    <div className="design-tab" role="group" aria-label={others.length > 0 ? t("admin-design-parts-count", { count: others.length + 1 }) : part === null ? t("admin-design-the-page") : t("admin-design-looks-of", { name: fullName(t, doc, part) })}>
      <div className="design-scope">
        {areas.length > 1 && (
          <div className="design-line design-line--choice">
            <label htmlFor={id}>{t("admin-design-area")}</label>
            <SelectControl id={id} label={t("admin-design-area")} value={area} options={areas.map((name) => ({ value: name, label: areaName(t, name) }))} onChange={setArea} onDone={() => undefined} />
          </div>
        )}
        <StateSelect value={state} onChange={(next) => { store.setState(next); }} />
        {(device !== undefined || state !== undefined) && <p className="design-target">{t("admin-design-for", { where: whereName(t, target) })}</p>}
      </div>
      {area === "self" && state === undefined && areas.includes("picture") && fields("picture", PICTURE_FIRST)}
      {fields(area)}
    </div>
  );
}

const FRAMES = ["theme", "full_width", "blank"] as const;

/** The page's own settings: what of the site is drawn round it. */
function PageMore() {
  const t = useT();
  const id = useId();
  const store = useDesignStore();
  const actions = useDesignActions();
  const page = useDesign((state) => state.doc.page);
  const off = useDesign((state) => state.doc.off);
  const set = (values: { [Key in Exclude<keyof PageDesign, "styles">]?: PageDesign[Key] | null }) => {
    actions.run({ do: "set_page", values });
    store.closeStep();
  };
  return (
    <div className="design-tab design-fields">
      <div className="design-field">
        <label htmlFor={id}>{t("admin-design-frame")}</label>
        <SelectControl id={id} label={t("admin-design-frame")} value={page?.frame ?? "theme"} options={FRAMES.map((frame) => ({ value: frame, label: t(FRAME_NAMES[frame] ?? frame) }))} onDone={() => undefined} onChange={(frame) => { set({ frame: frame === "theme" ? null : (frame as PageDesign["frame"]) }); }} />
      </div>
      <label className="design-check">
        <input type="checkbox" checked={page?.hide_title === true} onChange={(event) => { set({ hide_title: event.target.checked ? true : null }); }} />
        <span>{t("admin-design-hide-title")}</span>
      </label>
      <label className="design-check">
        <input type="checkbox" checked={page?.reading_bar === true} onChange={(event) => { set({ reading_bar: event.target.checked ? true : null }); }} />
        <span>{t("admin-design-reading-bar")}</span>
      </label>
      {(["snaps", "dots"] as const).map((key) => (
        <label key={key} className="design-check">
          <input type="checkbox" checked={page?.[key] === true} onChange={(event) => { set({ [key]: event.target.checked ? true : null }); }} />
          <span>{t(key === "snaps" ? "admin-design-snaps" : "admin-design-dots")}</span>
        </label>
      ))}
      <p className="design-note">{t("admin-design-boxes-help")}</p>
      <ToTopField value={page?.to_top} usual={t("admin-design-to-top-usual")} onChange={(toTop) => { set({ to_top: toTop }); }} onDone={() => undefined} />
      <div className="design-field">
        <label className="design-check">
          <input
            type="checkbox"
            aria-describedby={`${id}-off`}
            checked={off}
            onChange={(event) => {
              const next = event.target.checked;
              if (actions.run({ do: "set_off", off: next })) {
                actions.say(t(next ? "admin-design-said-off" : "admin-design-said-on"));
              }
              store.closeStep();
            }}
          />
          <span>{t("admin-design-off")}</span>
        </label>
        <p id={`${id}-off`} className="design-note">{t("admin-design-off-help")}</p>
      </div>
    </div>
  );
}
