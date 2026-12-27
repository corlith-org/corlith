/** What stands in the demo where a site's designer has Publish, saving and uploads. */
import { Component, useState, useSyncExternalStore, type ReactNode } from "react";
import { Button } from "../../components/Button";
import { ConfirmDialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import { ActionIcon } from "../move/icons";
import { useSaveState } from "../save/SaveStatus";
import type { Saver } from "../save/saver";
import type { Trial } from "../trial";
import type { Keeper } from "./keep";
import { START_URL } from "./links";

/** One short line over the page. It stays until it is closed: were it to go by itself, the page would jump under the pointer. */
export function Line({ small }: { small: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(true);
  return open ? (
    <div className="demo-line">
      <p>
        <strong>{t("admin-design-demo-line")}</strong> <span>{t(small ? "admin-design-demo-line-touch" : "admin-design-demo-line-keys")}</span>
      </p>
      <Button variant="ghost" className="design-bar__icon" aria-label={t("admin-design-demo-line-close")} title={t("admin-design-demo-line-close")} onClick={() => { setOpen(false); }}>
        <ActionIcon name="close" />
      </Button>
    </div>
  ) : null;
}

/** `again` puts the first page back. */
export function StartAgain({ again }: { again: () => void }) {
  const t = useT();
  const [asking, setAsking] = useState(false);
  return (
    <>
      <Button onClick={() => { setAsking(true); }}>{t("admin-design-demo-again")}</Button>
      <ConfirmDialog open={asking} title={t("admin-design-demo-again-title")} message={t("admin-design-demo-again-message")} confirmLabel={t("admin-design-demo-again")} onCancel={() => { setAsking(false); }} onConfirm={again} />
    </>
  );
}

function StartOwn() {
  const t = useT();
  return (
    <a className="btn btn--primary" href={START_URL}>
      {t("admin-design-demo-start")}
    </a>
  );
}

export function OwnFiles() {
  const t = useT();
  return (
    <div className="demo-own">
      <p>{t("admin-design-demo-own-files")}</p>
      <StartOwn />
    </div>
  );
}

function Status({ saver, keeper }: { saver: Saver; keeper: Keeper }) {
  const t = useT();
  const { savedAt } = useSaveState(saver);
  const works = useSyncExternalStore(keeper.subscribe, keeper.works);
  return <span className="design-save__line">{!works ? t("admin-design-demo-not-kept") : savedAt === null ? null : t("admin-design-demo-kept")}</span>;
}

/** The pieces the designer is given. */
export function trialOf(keeper: Keeper, again: () => void): Pick<Trial, "Line" | "Ways" | "Status" | "OwnFiles"> {
  return {
    Line,
    Ways: function Ways() {
      return (
        <>
          <StartAgain again={again} />
          <StartOwn />
        </>
      );
    },
    Status: function KeptStatus({ saver }) {
      return <Status saver={saver} keeper={keeper} />;
    },
    OwnFiles,
  };
}

/** Should the designer fail, on a kept page say, there is still a way out: a reload alone would bring the same page back. */
export class Rescue extends Component<{ fallback: ReactNode; children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  override render() {
    return this.state.failed ? this.props.fallback : this.props.children;
  }
}

export function Failed({ again }: { again: () => void }) {
  const t = useT();
  return (
    <div className="demo-failed" role="alert">
      <h1>{t("admin-design-demo-failed")}</h1>
      <p>{t("admin-design-demo-failed-help")}</p>
      <p>
        <Button variant="primary" onClick={again}>{t("admin-design-demo-again")}</Button>
      </p>
    </div>
  );
}
