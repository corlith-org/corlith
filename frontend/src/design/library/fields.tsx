/** Fields whose value is chosen: a file, an icon, or something of the site by its name. */
import { useEffect, useId, useState } from "react";
import { ICONS } from "../../components/parts/basic/more-icons";
import { Button } from "../../components/Button";
import { messageId } from "../../lib/messages";
import { useT } from "../../hooks/useMessages";
import type { IconChoice } from "../../types/design";
import { SelectControl } from "../controls/basic";
import { iconName } from "../controls/words";
import { useAsker } from "./asker";
import { FileDialog } from "./FileDialog";
import { fileUrl, smallUrl, type FileUse } from "./files";
import { knownFile, namesOf, type Named, type NamedKind } from "./pages";

/** A file of the library. `value` is its id; "" is none yet. */
export function FileField({ use, label, value, onChange, onClear }: { use: FileUse; label: string; value: string; onChange: (id: string) => void; onClear?: () => void }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const file = knownFile(value);
  return (
    <div className="design-file" role="group" aria-label={label}>
      {value !== "" && (use === "image" ? <img src={file === undefined ? fileUrl(value) : smallUrl(file)} alt={t("admin-design-picture-now")} /> : <a href={fileUrl(value)} target="_blank" rel="noreferrer">{file?.filename ?? t("admin-design-file-now")}</a>)}
      <div className="design-line">
        <Button className="design-small" aria-haspopup="dialog" onClick={() => { setOpen(true); }}>
          {t(value === "" ? "admin-design-file-choose" : "admin-design-picture-change")}
        </Button>
        {value !== "" && onClear !== undefined && (
          <Button className="design-small" variant="ghost" onClick={onClear}>
            {t("admin-design-remove-named", { name: label })}
          </Button>
        )}
      </div>
      {open && <FileDialog use={use} title={label} onClose={() => { setOpen(false); }} onChoose={([chosen]) => { setOpen(false); if (chosen !== undefined) { onChange(chosen.id); } }} />}
    </div>
  );
}

function Drawn({ name }: { name: string }) {
  return (
    <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">
      <path d={ICONS[name] ?? ""} />
    </svg>
  );
}

/** One of the core's icons. One from a package's set is kept and named until another is chosen. */
export function IconField({ label, value, onChange, onClear }: { label: string; value: IconChoice | undefined; onChange: (icon: IconChoice) => void; onClear?: () => void }) {
  const t = useT();
  const id = useId();
  const [open, setOpen] = useState(false);
  const own = value !== undefined && value.set === undefined ? value.name : null;
  const now = value === undefined ? t("admin-design-icon-none") : own === null ? value.name : iconName(t, own);
  return (
    <div className="design-icon-field">
      <button type="button" className="design-colour__button" aria-expanded={open} aria-controls={open ? id : undefined} aria-label={t("admin-design-value-of", { name: label, value: now })} onClick={() => { setOpen(!open); }}>
        {own !== null && <Drawn name={own} />}
        <span>{now}</span>
      </button>
      {open && (
        <ul id={id} className="design-swatches design-icons" aria-label={label}>
          {onClear !== undefined && (
            <li>
              <button type="button" aria-label={t("admin-design-icon-none")} title={t("admin-design-icon-none")} aria-pressed={value === undefined} onClick={onClear}>
                <span aria-hidden="true">–</span>
              </button>
            </li>
          )}
          {Object.keys(ICONS).map((name) => (
            <li key={name}>
              <button type="button" aria-label={iconName(t, name)} title={iconName(t, name)} aria-pressed={own === name} onClick={() => { onChange({ name }); }}>
                <Drawn name={name} />
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** What every item has beside the fields of its type (`Viewed::item` of `design/live.rs`). */
const ALWAYS = [
  { name: "title", label: messageId("admin-design-name-title") },
  { name: "date", label: messageId("admin-design-name-date") },
  { name: "author", label: messageId("admin-design-name-author") },
];

/** A listing, menu, set of terms or field by name: from the list, or typed by who may not see the list. */
export function NameField({ from, label, id, value, onChange, onDone }: { from: NamedKind; label: string; id: string; value: string; onChange: (name: string) => void; onDone: () => void }) {
  const t = useT();
  const asker = useAsker();
  const [names, setNames] = useState<readonly Named[] | "looking" | "typed">("looking");
  useEffect(() => {
    let here = true;
    void namesOf(asker, from).then((answer) => {
      if (here) {
        setNames("found" in answer ? answer.found : "typed");
      }
    });
    return () => {
      here = false;
    };
  }, [asker, from]);
  if (names === "typed") {
    return (
      <>
        <input id={id} className="input" value={value} aria-describedby={`${id}-typed`} onChange={(event) => { onChange(event.target.value.trim()); }} onBlur={onDone} />
        <p id={`${id}-typed`} className="design-note">{t("admin-design-name-typed")}</p>
      </>
    );
  }
  if (names === "looking") {
    return <p role="status" className="design-note">{t("admin-design-library-looking")}</p>;
  }
  const found = from === "fields" ? [...ALWAYS.filter(({ name }) => !names.some((one) => one.name === name)).map(({ name, label: id }) => ({ name, label: t(id) })), ...names] : names;
  if (found.length === 0) {
    return <p role="status" className="design-note">{t("admin-design-names-none")}</p>;
  }
  // One that is gone since is still shown, by its name.
  const all = value === "" || found.some(({ name }) => name === value) ? found : [{ name: value, label: value }, ...found];
  return <SelectControl id={id} label={label} value={value === "" ? undefined : value} empty={value === "" ? t("admin-design-choose") : undefined} options={all.map(({ name, label: title }) => ({ value: name, label: title }))} onChange={onChange} onDone={onDone} />;
}
