/** A picture of the site: from the media library, from this computer, or one the page already has. */
import { useState } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import { FileDialog } from "../library/FileDialog";
import { fileUrl, smallUrl } from "../library/files";
import { knownFile } from "../library/pages";
import { useSurroundings } from "./surroundings";
import type { ControlProps } from "./types";

const shownFrom = (id: string) => {
  const file = knownFile(id);
  return file === undefined ? fileUrl(id) : smallUrl(file);
};

export function PictureControl({ label, id, value, onChange, onDone, onClear, describedBy }: ControlProps<string>) {
  const t = useT();
  const { pictures } = useSurroundings();
  const [open, setOpen] = useState(false);
  const others = pictures.filter((picture) => picture !== value);
  const choose = (picture: string) => {
    onChange(picture);
    onDone();
  };
  return (
    <div className="design-picture" role="group" aria-label={label}>
      {value !== undefined && <img src={shownFrom(value)} alt={t("admin-design-picture-now")} />}
      <Button id={id} className="design-small" aria-haspopup="dialog" aria-describedby={describedBy} onClick={() => { setOpen(true); }}>
        {t(value === undefined ? "admin-design-picture-own" : "admin-design-picture-change")}
      </Button>
      {value !== undefined && onClear !== undefined && (
        <Button className="design-small" variant="ghost" onClick={() => { onClear(); onDone(); }}>
          {t("admin-design-remove-named", { name: label })}
        </Button>
      )}
      {open && <FileDialog use="image" title={t("admin-design-picture-own")} onClose={() => { setOpen(false); }} onChoose={([file]) => { setOpen(false); if (file !== undefined) { choose(file.id); } }} />}
      {others.length > 0 && (
        <>
          <span className="design-field__label">{t("admin-design-pictures-here")}</span>
          <ul className="design-pictures">
            {others.map((picture, index) => (
              <li key={picture}>
                <button type="button" aria-label={t("admin-design-picture-use", { number: index + 1 })} onClick={() => { choose(picture); }}>
                  <img src={shownFrom(picture)} alt="" />
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}
