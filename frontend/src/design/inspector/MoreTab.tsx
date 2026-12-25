/** What is needed now and then: a part's name, where links lead to it, on which screens it is left out, how it moves, shared styles. */
import { useId, useState } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import type { BoxElement, PartDesign } from "../../types/design";
import { SelectControl } from "../controls/basic";
import { useDesignActions } from "../move/actions";
import type { PartNode } from "../store/document";
import { useDesign, useDesignStore } from "../store/hooks";
import { newName, useSite, useSiteStore } from "../site/store";
import { isAnchor } from "./content";
import { clearLook } from "./looks";
import { Motion } from "./Motion";
import { Screens } from "./Screens";
import { messageId } from "../../lib/messages";

const ELEMENT_NAMES: Readonly<Record<string, string>> = {
  div: messageId("admin-design-box-div"),
  section: messageId("admin-design-box-section"),
  header: messageId("admin-design-box-header"),
  footer: messageId("admin-design-box-footer"),
  article: messageId("admin-design-box-article"),
  aside: messageId("admin-design-box-aside"),
  nav: messageId("admin-design-box-nav"),
  main: messageId("admin-design-box-main"),
};

const LOADS = [["itself", messageId("admin-design-loads-itself")], ["first", messageId("admin-design-loads-first")], ["late", messageId("admin-design-loads-late")]] as const;
const ELEMENTS: readonly BoxElement[] = ["div", "section", "header", "footer", "article", "aside", "nav", "main"];
type Values = { [Key in Exclude<keyof PartDesign, "styles">]?: PartDesign[Key] | null };

export function MoreTab({ node, maySiteStyles }: { node: PartNode; maySiteStyles: boolean }) {
  const t = useT();
  const ids = useId();
  const store = useDesignStore();
  const actions = useDesignActions();
  const entry = useDesign((state) => state.doc.entries.get(node.id));
  const shared = useSite((state) => state.value.shared);
  const [anchor, setAnchor] = useState<string | null>(null);
  const set = (values: Values) => actions.run({ do: "set_part", id: node.id, values });
  const done = () => { store.closeStep(); };
  const chosen = entry?.shared ?? [];
  const wrongAnchor = anchor !== null && anchor !== "" && !isAnchor(anchor);
  return (
    <div className="design-tab">
      <div className="design-fields">
        <div className="design-field">
          <label htmlFor={`${ids}-name`}>{t("admin-design-part-name")}</label>
          <input id={`${ids}-name`} className="input" maxLength={128} value={entry?.name ?? ""} onBlur={done} onChange={(event) => { set({ name: event.target.value === "" ? null : event.target.value }); }} />
        </div>
        <div className="design-field" data-field="anchor">
          <label htmlFor={`${ids}-anchor`}>{t("admin-design-anchor")}</label>
          <input
            id={`${ids}-anchor`}
            className="input"
            maxLength={64}
            aria-describedby={`${ids}-anchor-help`}
            aria-invalid={wrongAnchor}
            value={anchor ?? entry?.anchor ?? ""}
            onChange={(event) => {
              const text = event.target.value;
              setAnchor(text);
              if (text === "" || isAnchor(text)) {
                set({ anchor: text === "" ? null : text });
              }
            }}
            onBlur={() => { setAnchor(null); done(); }}
          />
          <p id={`${ids}-anchor-help`} className="design-note">{t("admin-design-anchor-help")}</p>
        </div>
        <div className="design-field">
          <label htmlFor={`${ids}-label`}>{t("admin-design-spoken-label")}</label>
          <input id={`${ids}-label`} className="input" maxLength={512} value={entry?.label ?? ""} onBlur={done} onChange={(event) => { set({ label: event.target.value === "" ? null : event.target.value }); }} />
        </div>
        {node.part.kind === "box" && (
          <div className="design-field">
            <label htmlFor={`${ids}-element`}>{t("admin-design-element-of-box")}</label>
            <SelectControl id={`${ids}-element`} label={t("admin-design-element-of-box")} value={entry?.element ?? "div"} options={ELEMENTS.map((element) => ({ value: element, label: t(ELEMENT_NAMES[element] ?? element) }))} onDone={done} onChange={(element) => { set({ element: element === "div" ? null : (element as BoxElement) }); }} />
          </div>
        )}
        {node.part.kind === "image" && (
          <div className="design-field" data-field="loads">
            <label htmlFor={`${ids}-loads`}>{t("admin-design-loads")}</label>
            <SelectControl id={`${ids}-loads`} label={t("admin-design-loads")} describedBy={`${ids}-loads-help`} value={entry?.loads ?? "itself"} options={LOADS.map(([loads, name]) => ({ value: loads, label: t(name) }))} onDone={done} onChange={(loads) => { set({ loads: loads === "itself" ? null : (loads as PartDesign["loads"]) }); }} />
            <p id={`${ids}-loads-help`} className="design-note">{t("admin-design-loads-help")}</p>
          </div>
        )}
        <Screens field="hide_on" legend={t("admin-design-hide-on")} value={entry?.hide_on ?? []} help={{ id: `${ids}-hide`, text: t("admin-design-hide-help") }} onChange={(names) => { set({ hide_on: names.length === 0 ? null : names }); done(); }} />
        <Motion node={node} />
        {(shared.length > 0 || maySiteStyles) && (
          <fieldset className="design-checks">
            <legend>{t("admin-design-site-shared")}</legend>
            {shared.map(({ name, title }) => (
              <label key={name} className="design-check">
                <input
                  type="checkbox"
                  checked={chosen.includes(name)}
                  onChange={(event) => {
                    // In the order of the site's list, as they are written.
                    const next = shared.map((style) => style.name).filter((one) => (one === name ? event.target.checked : chosen.includes(one)));
                    set({ shared: next.length === 0 ? null : next });
                    done();
                  }}
                />
                <span>{title}</span>
              </label>
            ))}
            {maySiteStyles && <MakeShared node={node} />}
          </fieldset>
        )}
        {entry?.styles !== undefined && (
          <Button
            data-field="look"
            className="design-small"
            onClick={() => {
              if (actions.run({ do: "together", name: "clear_look", commands: clearLook(store.doc, node.id) })) {
                actions.say(t("admin-design-said-look-cleared"));
              }
            }}
          >
            {t("admin-design-clear-look")}
          </Button>
        )}
      </div>
    </div>
  );
}

/** The part's own look, given a name for the whole site; the part then follows it. */
function MakeShared({ node }: { node: PartNode }) {
  const t = useT();
  const actions = useDesignActions();
  const store = useDesignStore();
  const site = useSiteStore();
  const entry = useDesign((state) => state.doc.entries.get(node.id));
  const { value, saved, saving, problem } = useSite((state) => state);
  const [title, setTitle] = useState("");
  const id = useId();
  const styles = entry?.styles?.self;
  if (styles === undefined) {
    return null;
  }
  const make = async () => {
    const name = newName(title, value.shared.map((style) => style.name));
    site.change((now) => ({ ...now, shared: [...now.shared, { name, title, styles }] }), `shared ${name} add`);
    // The page may name it only once the site has it: a page saved before would lose its look.
    if (!(await site.save())) {
      site.undo();
      actions.say(t("admin-design-site-not-saved"));
      return;
    }
    if (store.doc.entries.get(node.id)?.styles?.self === styles) {
      const follow = [...(entry?.shared ?? []), name];
      actions.run({ do: "together", name: "follow_shared", commands: [...clearLook(store.doc, node.id, ["self"]), { do: "set_part", id: node.id, values: { shared: follow } }] });
      actions.say(t("admin-design-said-shared", { name: title }));
      setTitle("");
    }
  };
  const waits = value !== saved;
  return (
    <div className="design-field">
      <label htmlFor={id}>{t("admin-design-make-shared")}</label>
      <div className="design-line">
        <input id={id} className="input" maxLength={64} value={title} aria-describedby={`${id}-help`} onChange={(event) => { setTitle(event.target.value); }} />
        <Button className="design-small" disabled={title.trim() === "" || waits || saving} onClick={() => { void make(); }}>
          {t("admin-design-make")}
        </Button>
      </div>
      <p id={`${id}-help`} role="status" className="design-note">
        {problem !== null ? problem : t(waits ? "admin-design-make-shared-waits" : "admin-design-make-shared-help")}
      </p>
    </div>
  );
}
