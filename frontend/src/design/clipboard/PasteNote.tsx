/** What became of the last paste: what was left out, and the other way to read it. It is said as well. */
import { useSyncExternalStore } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import { useDesignActions } from "../move/actions";
import { ActionIcon } from "../move/icons";
import { useDesign } from "../store/hooks";
import type { ClipboardDesk } from "./desk";

export function PasteNote({ desk }: { desk: ClipboardDesk }) {
  const t = useT();
  const actions = useDesignActions();
  const result = useSyncExternalStore(desk.subscribe, desk.get);
  // Once the page is changed again, the paste cannot be read anew.
  useDesign((state) => state.version);
  if (result === null) {
    return null;
  }
  const close = () => {
    desk.dismiss();
    actions.focus("canvas");
  };
  return (
    <div className="design-pasted" role="group" aria-label={t("admin-design-paste-note")}>
      <div>
        <p className="design-pasted__title">{result.said}</p>
        {result.left.length > 0 && <p>{t("admin-design-said-left-out", { what: result.left.join(", ") })}</p>}
      </div>
      {result.other !== null && desk.canChange && (
        <Button
          onClick={() => {
            desk.change();
            actions.focus("canvas");
          }}
        >
          {t(result.other === "formatted" ? "admin-design-paste-keep" : "admin-design-paste-plain")}
        </Button>
      )}
      <Button variant="ghost" className="design-bar__icon" aria-label={t("admin-design-close-note")} title={t("admin-design-close-note")} onClick={close}>
        <ActionIcon name="close" />
      </Button>
    </div>
  );
}
