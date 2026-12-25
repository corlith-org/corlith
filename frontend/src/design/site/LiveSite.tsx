/**
 * What the site's styles do outside their panel, for as long as the page is open: they are drawn
 * on the canvas at once, and nobody leaves without being asked while they are not saved.
 */
import { router } from "@inertiajs/react";
import { useEffect, useRef, useState } from "react";
import { ConfirmDialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import { LiveSheet } from "../canvas/frame";
import { useActionsState, useDesignActions } from "../move/actions";
import { siteSheet } from "./sheet";
import { useSite, useSiteStore } from "./store";

export function LiveSite() {
  const t = useT();
  const actions = useDesignActions();
  const store = useSiteStore();
  // `useActionsState` draws again when the canvas is there: it tells of its root.
  const root = useActionsState(() => actions.root);
  const value = useSite((state) => state.value);
  const saved = useSite((state) => state.saved);
  const doc = root?.ownerDocument ?? null;
  const sheet = useRef<{ doc: Document; live: LiveSheet } | null>(null);
  useEffect(() => {
    if (doc === null) {
      return;
    }
    if (sheet.current?.doc !== doc) {
      sheet.current = { doc, live: new LiveSheet(doc) };
    }
    // The page's sizes keep to the devices it was opened with: its own looks do too.
    sheet.current.live.set("site", siteSheet(value, saved.devices));
  }, [doc, value, saved.devices]);

  const [leaving, setLeaving] = useState<string | null>(null);
  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (store.unsaved) {
        event.preventDefault();
      }
    };
    window.addEventListener("beforeunload", warn);
    const stop = router.on("before", (event) => {
      const { visit } = event.detail;
      if (store.unsaved && visit.method === "get" && !visit.prefetch) {
        setLeaving(visit.url.href);
        return false;
      }
      return undefined;
    });
    return () => {
      window.removeEventListener("beforeunload", warn);
      stop();
    };
  }, [store]);
  return (
    <ConfirmDialog
      open={leaving !== null}
      title={t("admin-design-site-leave-title")}
      message={t("admin-design-site-leave")}
      confirmLabel={t("admin-design-leave")}
      onCancel={() => { setLeaving(null); }}
      onConfirm={() => {
        store.forget();
        router.visit(leaving ?? "");
      }}
    />
  );
}
