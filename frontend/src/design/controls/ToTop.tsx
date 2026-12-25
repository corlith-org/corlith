/** The button back to the top of a page: for one page, or for all that do not say otherwise. */
import { useId } from "react";
import { useT } from "../../hooks/useMessages";
import type { ToTop } from "../../types/design";
import { SelectControl } from "./basic";
import { choiceName } from "./words";

const FORMS = ["arrow", "words", "ring"] as const;

/** `usual`: what no choice means, in words; without it there is none, and "none" is no choice of its own. */
export function ToTopField({ value, usual, onChange, onDone }: { value: ToTop | undefined; usual?: string; onChange: (value: ToTop | null) => void; onDone: () => void }) {
  const t = useT();
  const id = useId();
  const label = t("admin-design-to-top");
  const none = t("admin-design-motion-none");
  return (
    <div className="design-field" data-field="to_top">
      <label htmlFor={id}>{label}</label>
      <SelectControl
        id={id}
        label={label}
        value={value}
        empty={usual ?? none}
        options={[...(usual === undefined ? [] : [{ value: "none", label: none }]), ...FORMS.map((form) => ({ value: form, label: choiceName(t, "to-top", form) }))]}
        onClear={() => { onChange(null); }}
        onChange={(next) => { onChange(next as ToTop); }}
        onDone={onDone}
      />
    </div>
  );
}
