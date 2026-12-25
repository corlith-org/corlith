/** "Start from a page": the ready-made pages as they look here. One is never put in the place of what is there without asking. */
import { useEffect, useState, useSyncExternalStore } from "react";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import { useDesignActions } from "../move/actions";
import type { Own } from "../own/backend";
import type { OwnDesk } from "../own/desk";
import { OwnPicture } from "../own/OwnList";
import type { StarterDesk } from "./desk";
import type { Starter } from "./make";
import { StarterPicture, type PictureSettings } from "./StarterPicture";

export function StartDialog({ desk, own, settings, onOwn, onClose }: { desk: StarterDesk; own: OwnDesk; settings: PictureSettings; /** A page the site keeps was chosen. */ onOwn: (own: Own) => void; onClose: () => void }) {
  const t = useT();
  const actions = useDesignActions();
  const { busy, words } = useSyncExternalStore(desk.subscribe, desk.get);
  const kept = (useSyncExternalStore(own.subscribe, own.get).list ?? []).filter((one) => one.for === "page");
  useEffect(() => { own.look(); }, [own]);
  /** The page that was chosen while there is something on this one. */
  const [asking, setAsking] = useState<Starter | null>(null);
  const put = (starter: Starter, replace = false) => {
    void desk.add(starter, { replace }).then(() => {
      onClose();
      actions.focus("canvas");
    });
  };
  if (asking !== null) {
    return (
      <Dialog
        key="ask"
        open
        title={t("admin-design-start-there")}
        onClose={() => { setAsking(null); }}
        footer={
          <>
            <Button onClick={() => { setAsking(null); }}>{t("common-cancel")}</Button>
            <Button disabled={busy !== null} onClick={() => { put(asking, true); }}>{t("admin-design-start-replace")}</Button>
            <Button variant="primary" disabled={busy !== null} onClick={() => { put(asking); }}>{t("admin-design-start-below")}</Button>
          </>
        }
      >
        <p>{t("admin-design-start-there-help", { name: t(asking.title) })}</p>
      </Dialog>
    );
  }
  return (
    <Dialog key="choose" open className="design-start" title={t("admin-design-start-title")} onClose={onClose} footer={<Button onClick={onClose}>{t("common-cancel")}</Button>}>
      <p>{t("admin-design-start-help")}</p>
      {kept.length > 0 && (
        <>
          <h3>{t("admin-design-own-pages")}</h3>
          <ul className="design-starters design-starters--pages">
            {kept.map((one) => (
              <li key={one.id}>
                <button type="button" className="design-starter" onClick={() => { onClose(); onOwn(one); }}>
                  <OwnPicture own={one} desk={own} settings={settings} />
                  <span>{one.name}</span>
                </button>
              </li>
            ))}
          </ul>
          <h3>{t("admin-design-start-ready")}</h3>
        </>
      )}
      <ul className="design-starters design-starters--pages" aria-busy={busy !== null}>
        {desk.pages.map((starter) => (
          <li key={starter.name}>
            <button
              type="button"
              className="design-starter"
              disabled={busy !== null}
              onClick={() => {
                if (actions.store.doc.top.length > 0) {
                  setAsking(starter);
                } else {
                  put(starter);
                }
              }}
            >
              {words !== null && <StarterPicture starter={starter} words={words} settings={settings} />}
              <span>{t(starter.title)}</span>
            </button>
          </li>
        ))}
      </ul>
    </Dialog>
  );
}
