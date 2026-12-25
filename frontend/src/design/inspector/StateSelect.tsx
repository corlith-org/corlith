/** Which state a look is for. Every other setting of the panel is about the one chosen here. */
import { useId } from "react";
import { useT } from "../../hooks/useMessages";
import type { LookState } from "../../types/design";
import { SelectControl } from "../controls/basic";
import { stateName } from "../controls/words";

const STATES: readonly LookState[] = ["hover", "focus", "active", "selected"];

export function StateSelect({ value, onChange }: { value: LookState | undefined; onChange: (state: LookState | undefined) => void }) {
  const t = useT();
  const id = useId();
  return (
    <div className="design-line design-line--choice">
      <label htmlFor={id}>{t("admin-design-state")}</label>
      <SelectControl id={id} label={t("admin-design-state")} value={value ?? "plain"} options={[{ value: "plain", label: stateName(t, undefined) }, ...STATES.map((state) => ({ value: state, label: stateName(t, state) }))]} onDone={() => undefined} onChange={(next) => { onChange(next === "plain" ? undefined : (next as LookState)); }} />
    </div>
  );
}
