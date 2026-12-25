/** Whether the work is kept, in few words, and what to do when it is not. */
import { useEffect, useSyncExternalStore } from "react";
import { Button } from "../../components/Button";
import { Time } from "../../components/display";
import { useT } from "../../hooks/useMessages";
import { LOGIN_URL } from "../../lib/routes";
import type { Saver } from "./saver";

export function useSaveState(saver: Saver) {
  return useSyncExternalStore(saver.subscribe, saver.get);
}

/** The line in the bar. */
export function SaveStatus({ saver }: { saver: Saver }) {
  const t = useT();
  const { phase, savedAt, forAll, published, failure } = useSaveState(saver);
  const said = failure !== null && phase === "waiting" ? (
    <span className="design-save design-save--failed">{t("admin-design-save-not")}</span>
  ) : phase === "publishing" ? (
    <span className="design-save">{t("admin-design-save-publishing")}</span>
  ) : phase === "saving" ? (
    <span className="design-save">{t("admin-design-save-saving")}</span>
  ) : phase === "waiting" ? (
    <span className="design-save">{t("admin-design-save-changed")}</span>
  ) : savedAt === null ? null : (
    <span className="design-save design-save--done">
      {t(!forAll ? "admin-design-save-saved" : published ? "common-published" : "admin-design-save-kept")} <Time value={savedAt} style="relative" />
    </span>
  );
  return <span className="design-save__line">{said}</span>;
}

/** What needs the person: signing in again, someone else's newer version, a refusal. */
export function SaveTrouble({ saver, onReload, onSettle }: { saver: Saver; onReload: () => void; /** Which of two drafts goes on. */ onSettle: (choice: "keep" | "load") => void }) {
  const t = useT();
  const { failure, conflict } = useSaveState(saver);
  const waiting = failure?.kind === "signed_out" || failure?.kind === "unreachable";
  useEffect(() => {
    if (!waiting) {
      return;
    }
    const back = () => {
      saver.retry();
    };
    window.addEventListener("focus", back);
    window.addEventListener("online", back);
    return () => {
      window.removeEventListener("focus", back);
      window.removeEventListener("online", back);
    };
  }, [waiting, saver]);
  return (
    <div role="alert" className="design-trouble-region">
      {failure?.kind === "signed_out" && (
        <div className="design-trouble">
          <p>
            <strong>{t("admin-design-signed-out")}</strong> {t("admin-design-signed-out-help")}
          </p>
          <a className="btn btn--primary" href={LOGIN_URL} target="_blank" rel="noopener">
            {t("admin-design-sign-in")}
          </a>
          <Button
            onClick={() => {
              void saver.save();
            }}
          >
            {t("admin-design-try-again")}
          </Button>
        </div>
      )}
      {failure?.kind === "elsewhere" && (
        <div className="design-trouble">
          <p>
            <strong>{t("admin-design-elsewhere")}</strong> {t(failure.unlike === true ? "admin-design-elsewhere-unlike" : "admin-design-elsewhere-help")}
          </p>
          <Button onClick={() => { onSettle("load"); }}>{t("admin-design-elsewhere-load")}</Button>
          <Button onClick={() => { onSettle("keep"); }}>{t("admin-design-elsewhere-keep")}</Button>
        </div>
      )}
      {(failure?.kind === "unreachable" || failure?.kind === "refused") && (
        <div className="design-trouble">
          <p>
            <strong>{t("admin-design-save-failed")}</strong> {failure.message} {t(failure.kind === "refused" ? "admin-design-refused-help" : "admin-design-unreachable-help")}
          </p>
          <Button
            onClick={() => {
              void saver.save();
            }}
          >
            {t("admin-design-try-again")}
          </Button>
        </div>
      )}
      {conflict && failure?.kind !== "signed_out" && failure?.kind !== "elsewhere" && (
        <div className="design-trouble">
          <p>
            <strong>{t("admin-design-changed")}</strong> {t("admin-design-changed-help")}
          </p>
          <Button onClick={onReload}>{t("admin-design-changed-open")}</Button>
        </div>
      )}
    </div>
  );
}
