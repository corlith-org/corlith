/** What became of a starter: that it is there, why its pictures are not, and that its words are examples. */
import { useSyncExternalStore } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import { useDesignActions } from "../move/actions";
import { ActionIcon } from "../move/icons";
import type { StarterDesk } from "./desk";

export function StarterNote({ desk, onList }: { desk: StarterDesk; onList: () => void }) {
  const t = useT();
  const actions = useDesignActions();
  const { note } = useSyncExternalStore(desk.subscribe, desk.get);
  if (note === null) {
    return null;
  }
  return (
    <div className="design-pasted" role="group" aria-label={t("admin-design-starter-note")}>
      <div>
        <p className="design-pasted__title">{note.title}</p>
        {note.problem !== null && <p>{t("admin-design-starter-no-pictures", { why: note.problem })}</p>}
      </div>
      <Button onClick={() => { desk.dismiss(); onList(); }}>{t("admin-design-examples-show")}</Button>
      <Button
        variant="ghost"
        className="design-bar__icon"
        aria-label={t("admin-design-close-note")}
        title={t("admin-design-close-note")}
        onClick={() => {
          desk.dismiss();
          actions.focus("canvas");
        }}
      >
        <ActionIcon name="close" />
      </Button>
    </div>
  );
}
