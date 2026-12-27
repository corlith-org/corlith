/** The media library, to choose from: the newest files first, or a new one from this computer. */
import { useEffect, useId, useRef, useState } from "react";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import type { FileView } from "../../types/contract";
import { useAsker } from "./asker";
import { bringIn, refusal, serves, smallUrl, USES, type FileUse } from "./files";
import { filesFrom, uploadRules } from "./pages";
import { useTrial } from "../trial";

/** The library has every kind of file together: pages of it are read until some fit, but not without end. */
const ENOUGH = 12;
const MOST_PAGES = 5;

export interface FileDialogProps {
  use: FileUse;
  title: string;
  /** Whether more than one can be chosen; then they come together, in the order they were chosen. */
  several?: boolean;
  /** Fewer are not taken. */
  least?: number;
  onChoose: (files: FileView[]) => void;
  onClose: () => void;
}

export function FileDialog({ use, title, several = false, least = 1, onChoose, onClose }: FileDialogProps) {
  const t = useT();
  const id = useId();
  const asker = useAsker();
  const trial = useTrial();
  const [files, setFiles] = useState<FileView[]>([]);
  const [chosen, setChosen] = useState<FileView[]>([]);
  /** Where the library goes on; `null` at its end. */
  const [next, setNext] = useState<number | null>(0);
  const [state, setState] = useState<"looking" | "ready" | "refused" | "failed" | "coming">("looking");
  const [problem, setProblem] = useState<string | null>(null);
  /** Said before anyone chooses a file the site would not take. */
  const [shut, setShut] = useState<string | null>(null);
  const here = useRef(true);

  const look = async (from: number) => {
    const found: FileView[] = [];
    let at: number | null = from;
    for (let page = 0; at !== null && page < MOST_PAGES && found.length < ENOUGH; page += 1) {
      const answer = await filesFrom(asker, at);
      if (!here.current) {
        return;
      }
      if ("missing" in answer) {
        setState(answer.missing);
        break;
      }
      found.push(...answer.found.files.filter((file) => serves(file, use)));
      at = answer.found.next;
      setState("ready");
    }
    setFiles((now) => [...now, ...found.filter((file) => !now.some((one) => one.id === file.id))]);
    setNext(at);
  };
  const start = useRef(look);
  useEffect(() => {
    here.current = true;
    void start.current(0);
    if (refusal(use, { types: [] }) !== null) {
      void uploadRules(asker).then((rules) => {
        if (here.current && rules !== null) {
          setShut(refusal(use, rules));
        }
      });
    }
    return () => {
      here.current = false;
    };
  }, [asker, use]);

  const press = (file: FileView) => {
    if (several) {
      setChosen((now) => (now.some((one) => one.id === file.id) ? now.filter((one) => one.id !== file.id) : [...now, file]));
    } else {
      onChoose([file]);
    }
  };
  const bring = async (given: readonly File[]) => {
    setProblem(null);
    setState("coming");
    const stored: FileView[] = [];
    for (const one of given) {
      const answer = await bringIn(one, use, t);
      if (!here.current) {
        return;
      }
      if ("problem" in answer) {
        setProblem(answer.problem);
      } else {
        stored.push(answer.file);
      }
    }
    setState("ready");
    if (several) {
      setFiles((now) => [...stored, ...now]);
      setChosen((now) => [...now, ...stored]);
    } else if (stored[0] !== undefined) {
      onChoose([stored[0]]);
    }
  };
  const status = {
    looking: t("admin-design-library-looking"),
    coming: t("admin-design-library-coming"),
    refused: t("admin-design-library-refused"),
    failed: t("admin-design-library-failed"),
    ready: files.length === 0 ? t("admin-design-library-none") : "",
  }[state];
  return (
    <Dialog
      open
      title={title}
      className="design-library"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{t("common-cancel")}</Button>
          {several && (
            <Button variant="primary" disabled={chosen.length < least} onClick={() => { onChoose(chosen); }}>
              {t("admin-design-library-add", { count: chosen.length })}
            </Button>
          )}
        </>
      }
    >
      {trial !== null ? <trial.OwnFiles /> : (
      <div className="field">
        <label className="field__label" htmlFor={id}>{t("admin-design-library-own")}</label>
        <input
          id={id}
          type="file"
          className="input"
          accept={USES[use].accept}
          multiple={several}
          disabled={state === "coming" || shut !== null}
          aria-describedby={problem !== null ? `${id}-problem` : shut !== null ? `${id}-shut` : undefined}
          onChange={(event) => {
            const given = [...(event.target.files ?? [])];
            event.target.value = "";
            if (given.length > 0) {
              void bring(given);
            }
          }}
        />
        {shut !== null && <p id={`${id}-shut`} role="status" className="design-note">{t(shut)}</p>}
        {problem !== null && <p id={`${id}-problem`} role="alert" className="field__error">{problem}</p>}
      </div>
      )}
      <h3>{t("admin-design-library-title")}</h3>
      <p role="status" className="design-note">{status}</p>
      <ul className="design-files">
        {files.map((file) => (
          <li key={file.id}>
            <button type="button" aria-pressed={several ? chosen.some((one) => one.id === file.id) : undefined} onClick={() => { press(file); }}>
              {file.image && <img src={smallUrl(file)} alt="" loading="lazy" />}
              <span>{file.filename}</span>
            </button>
          </li>
        ))}
      </ul>
      {next !== null && state === "ready" && (
        <Button className="design-small" onClick={() => { setState("looking"); void look(next); }}>
          {t("admin-design-library-more")}
        </Button>
      )}
    </Dialog>
  );
}
