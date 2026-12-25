/**
 * What a new part needs before it can stand on the page: a file, a place, a listing. It is asked
 * with the same controls that change it afterwards, and the part is added once all is answered.
 */
import { useState } from "react";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import type { DesignedPart, Place } from "../../types/design";
import { fieldName } from "../controls/words";
import { askedFields, unanswered, unansweredPart, withContent, type AskedKind } from "../inspector/content";
import { Field } from "../inspector/Fields";
import { useDesignActions } from "../move/actions";
import { KIND_NAMES } from "../store/words";

export interface Asked {
  kind: AskedKind;
  /** Where it goes; where the add list would put it otherwise. */
  place: Place | undefined;
}

export function AskDialog({ asked: { kind, place }, onClose }: { asked: Asked; onClose: () => void }) {
  const t = useT();
  const actions = useDesignActions();
  const [part, setPart] = useState<DesignedPart>(() => unansweredPart(kind, actions.store.ids()(), { before: t("admin-design-new-side-before"), after: t("admin-design-new-side-after") }));
  /** Said once somebody asked to add it. */
  const [told, setTold] = useState(false);
  const missing = unanswered(part);
  const add = () => {
    if (missing.length > 0) {
      setTold(true);
    } else if (actions.add(part, place)) {
      onClose();
      actions.focus("canvas");
    }
  };
  return (
    <Dialog
      open
      className="design-ask"
      title={t("admin-design-ask-title", { name: t(KIND_NAMES[kind]) })}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{t("common-cancel")}</Button>
          <Button variant="primary" onClick={add}>
            {t("admin-design-ask-add")}
          </Button>
        </>
      }
    >
      <div className="design-fields">
        {askedFields(kind).map((field) => (
          <Field key={field.key} field={field} part={part} set={(value) => { setPart((now) => withContent(now, field, value)); }} done={() => undefined} />
        ))}
      </div>
      <p role="alert" className="field__error">
        {told && missing.length > 0 ? t("admin-design-ask-missing", { what: missing.map((key) => fieldName(t, kind, key)).join(", ") }) : ""}
      </p>
    </Dialog>
  );
}
