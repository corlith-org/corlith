/** A kept page chosen where there is something already: below it, or in its place. */
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import type { Own } from "./backend";

export function PutPageDialog({ own, onPut, onClose }: { own: Own; onPut: (replace: boolean) => void; onClose: () => void }) {
  const t = useT();
  return (
    <Dialog
      open
      title={t("admin-design-start-there")}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{t("common-cancel")}</Button>
          <Button onClick={() => { onPut(true); }}>{t("admin-design-start-replace")}</Button>
          <Button variant="primary" onClick={() => { onPut(false); }}>{t("admin-design-start-below")}</Button>
        </>
      }
    >
      <p>{t("admin-design-start-there-help", { name: own.name })}</p>
    </Dialog>
  );
}
