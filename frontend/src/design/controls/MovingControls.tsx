/** What only films and slideshows behind a part have: the screens they are not on, and pictures that take turns. */
import { useState } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import { moveItem } from "../../lib/array";
import { TABLE } from "../compile/compile";
import { FileDialog } from "../library/FileDialog";
import { fileUrl, smallUrl } from "../library/files";
import { knownFile } from "../library/pages";
import { useSurroundings } from "./surroundings";
import type { ControlProps } from "./types";
import { deviceName } from "./words";

const LEAST = 2;
const MOST = 10;

export function ScreensControl({ label, value = [], onChange, onDone, onClear }: ControlProps<string[]>) {
  const t = useT();
  const { site } = useSurroundings();
  const own = (site.devices.length === 0 ? TABLE.devices : site.devices).map(({ name }) => name);
  // One the site no longer has is still shown, to be taken away.
  const names = [...new Set(["wide", ...own, ...value])];
  return (
    <div className="design-checks" role="group" aria-label={label}>
      {names.map((name) => (
        <label key={name} className="design-check">
          <input
            type="checkbox"
            checked={value.includes(name)}
            onChange={(event) => {
              const next = event.target.checked ? [...value, name] : value.filter((one) => one !== name);
              if (next.length === 0) {
                onClear?.();
              } else {
                onChange(next);
              }
              onDone();
            }}
          />
          <span>{deviceName(t, name)}</span>
        </label>
      ))}
    </div>
  );
}

const shownFrom = (id: string) => {
  const file = knownFile(id);
  return file === undefined ? fileUrl(id) : smallUrl(file);
};

/** Two to ten pictures, in the order they are shown. One may be there twice. */
export function TurnsControl({ label, value = [], onChange, onDone }: ControlProps<string[]>) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const change = (next: string[]) => {
    onChange(next);
    onDone();
  };
  return (
    <>
      <ol className="design-rows" aria-label={label}>
        {value.map((file, index) => {
          const name = t("admin-design-numbered", { name: t("admin-design-kind-image"), number: index + 1 });
          return (
            <li key={`${file} ${value.slice(0, index).filter((one) => one === file).length}`}>
              <img src={shownFrom(file)} alt="" />
              <div className="design-rows__tools">
                <button type="button" className="design-mini" aria-label={t("admin-design-item-up", { name })} disabled={index === 0} onClick={() => { change(moveItem(value, index, index - 1)); }}>
                  ↑
                </button>
                <button type="button" className="design-mini" aria-label={t("admin-design-item-down", { name })} disabled={index === value.length - 1} onClick={() => { change(moveItem(value, index, index + 1)); }}>
                  ↓
                </button>
                <button type="button" className="design-mini" aria-label={t("admin-design-remove-named", { name })} disabled={value.length <= LEAST} onClick={() => { change(value.filter((_, at) => at !== index)); }}>
                  ×
                </button>
              </div>
            </li>
          );
        })}
      </ol>
      <Button className="design-small" aria-haspopup="dialog" disabled={value.length >= MOST} onClick={() => { setOpen(true); }}>
        {t("admin-design-pictures-add")}
      </Button>
      {open && <FileDialog several use="image" title={t("admin-design-pictures-add")} onClose={() => { setOpen(false); }} onChoose={(files) => { setOpen(false); change([...value, ...files.map(({ id }) => id)].slice(0, MOST)); }} />}
    </>
  );
}
