/**
 * A composition field whose pages can be designed, on the content form: the way to the designer,
 * and the composer only while there is no design. The composer knows nothing of designs, so what
 * it saved would be without one.
 */
import type { ReactNode } from "react";
import { useT } from "../hooks/useMessages";
import { childrenOf } from "../lib/composition";
import type { CompositionRules, Part } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Button } from "./Button";

/** What the form knows of the way to the designer. */
export interface DesignLink {
  /** `new`: a translation that is not saved yet. `create`: an item that is not; opening saves it first. `asked`: a stored working copy waits for the person's choice. */
  state: "ready" | "new" | "create" | "asked";
  /** The last try to open the designer failed: the changes in the form could not be kept. */
  failed: boolean;
  open: (field: string) => void;
}

/** Whether `value` has a design, or parts only designed pages have. */
export function isDesigned(value: JsonValue, rules: CompositionRules): boolean {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const known = new Set<string>(rules.kinds.map(({ name }) => name));
  const strange = (part: Part): boolean => !known.has(part.kind) || childrenOf(part).some(strange);
  return ("design" in value && value.design !== null) || (Array.isArray(value.parts) && (value.parts as unknown as Part[]).some(strange));
}

export function DesignedField({ id, label, field, value, rules, link, children }: { id: string; label: string; field: string; value: JsonValue; rules: CompositionRules; link: DesignLink | undefined; children: ReactNode }) {
  const t = useT();
  const designed = isDesigned(value, rules);
  const help =
    link?.state === "asked" ? t("admin-editor-design-copy-first") : link?.state === "create" ? t("admin-editor-design-create-help") : link === undefined || link.state === "new" ? t("admin-editor-design-after-saving") : designed ? t("admin-editor-designed-help") : t("admin-editor-design-help");
  return (
    <div className="designed-field" {...(designed ? { id, role: "group", "aria-label": label } : {})}>
      {designed && <p className="designed-field__state">{t("admin-editor-designed")}</p>}
      <div className="designed-field__way">
        <Button
          variant={designed ? "primary" : "secondary"}
          disabled={link?.state !== "ready" && link?.state !== "create"}
          aria-describedby={`${id}-design-help`}
          onClick={() => {
            link?.open(field);
          }}
        >
          {t("admin-editor-design-this-page")}
        </Button>
        <p id={`${id}-design-help`} className="field__description">{help}</p>
      </div>
      <p role="status" className="field__errors">{link?.failed === true ? t("admin-editor-design-not-kept") : ""}</p>
      {!designed && children}
    </div>
  );
}
