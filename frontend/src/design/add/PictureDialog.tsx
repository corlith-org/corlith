/**
 * A new picture: its file goes to the media library, and it is put on the page with the words that
 * stand for it. Pictures dropped on the page or pasted come here too.
 */
import { useEffect, useId, useRef, useState } from "react";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { TextInput } from "../../components/inputs";
import { useT } from "../../hooks/useMessages";
import { uploadFile, uploadMessage } from "../../lib/upload";
import type { Place } from "../../types/design";
import type { FileView } from "../../types/contract";
import { FileDialog } from "../library/FileDialog";
import { RULES } from "../library/files";
import { remember } from "../library/pages";
import { useDesignActions } from "../move/actions";
import { useTrial } from "../trial";

const nameOf = (file: File | FileView) => (file instanceof File ? file.name : file.filename);

/** What the dialog was opened with. */
export interface NewPicture {
  place: Place | undefined;
  file: File | null;
}

export function PictureDialog({ picture, onClose }: { picture: NewPicture; onClose: () => void }) {
  const t = useT();
  const actions = useDesignActions();
  const id = useId();
  const trial = useTrial();
  const [file, setFile] = useState<File | FileView | null>(trial === null ? picture.file : null);
  const [looking, setLooking] = useState(false);
  const [alt, setAlt] = useState("");
  const [progress, setProgress] = useState<number | null>(null);
  const [problem, setProblem] = useState<{ at: "file" | "alt"; text: string } | null>(null);
  /** Closed while the file was on its way: nothing is added behind the person's back. */
  const gone = useRef(false);
  useEffect(() => {
    gone.current = false;
    return () => { gone.current = true; };
  }, []);
  const add = async () => {
    if (file === null) {
      setProblem({ at: "file", text: t("admin-design-picture-choose") });
      return;
    }
    if (alt.trim() === "") {
      setProblem({ at: "alt", text: t("admin-design-picture-alt-needed") });
      document.getElementById(`${id}-alt`)?.focus();
      return;
    }
    setProblem(null);
    setProgress(0);
    try {
      const stored = file instanceof File ? await uploadFile(RULES, file, { onProgress: setProgress }) : file;
      remember([stored]);
      if (gone.current) {
        return;
      }
      if (!stored.image) {
        setProblem({ at: "file", text: t("admin-editor-not-image", { name: stored.filename }) });
        return;
      }
      if (actions.add({ kind: "image", id: actions.store.ids()(), file: stored.id, alt: alt.trim() }, picture.place)) {
        onClose();
        actions.focus("canvas");
      }
    } catch (error) {
      setProblem({ at: "file", text: uploadMessage(error) });
    } finally {
      setProgress(null);
    }
  };
  const problemAt = (at: "file" | "alt") =>
    problem?.at === at ? (
      <p id={`${id}-${at}-problem`} className="field__error" role="alert">
        {problem.text}
      </p>
    ) : null;
  return (
    <Dialog
      open
      title={t("admin-design-picture-title")}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{t("common-cancel")}</Button>
          <Button variant="primary" disabled={progress !== null} onClick={() => { void add(); }}>
            {t("admin-design-picture-add")}
          </Button>
        </>
      }
    >
      <div className="field">
        {trial === null && <label className="field__label" htmlFor={`${id}-file`}>{t("admin-design-picture-file")}</label>}
        {file !== null && <p className="field__description">{nameOf(file)}</p>}
        {trial !== null ? <trial.OwnFiles /> : (
        <input
          id={`${id}-file`}
          type="file"
          className="input"
          accept="image/*"
          aria-describedby={problem?.at === "file" ? `${id}-file-problem` : undefined}
          onChange={(event) => {
            setFile(event.target.files?.[0] ?? null);
            setProblem(null);
          }}
        />
        )}
        <Button className="design-small" aria-haspopup="dialog" onClick={() => { setLooking(true); }}>
          {t("admin-design-library-from")}
        </Button>
        {looking && <FileDialog use="image" title={t("admin-design-picture-title")} onClose={() => { setLooking(false); }} onChoose={([chosen]) => { setLooking(false); if (chosen !== undefined) { setFile(chosen); setProblem(null); } }} />}
        {problemAt("file")}
      </div>
      <div className="field">
        <label className="field__label" htmlFor={`${id}-alt`}>{t("admin-design-picture-alt")}</label>
        <p id={`${id}-alt-help`} className="field__description">{t("admin-design-picture-alt-help")}</p>
        <TextInput id={`${id}-alt`} maxLength={512} value={alt} aria-describedby={`${id}-alt-help${problem?.at === "alt" ? ` ${id}-alt-problem` : ""}`} onValueChange={(text) => { setAlt(text); setProblem(null); }} />
        {problemAt("alt")}
      </div>
      {progress !== null && <progress className="file-input__progress" aria-label={t("admin-editor-uploading-aria", { name: file === null ? "" : nameOf(file) })} max={1} value={progress} />}
    </Dialog>
  );
}
