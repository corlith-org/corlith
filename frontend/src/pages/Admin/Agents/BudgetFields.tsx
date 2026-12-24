import { Field } from "../../../components/Field";
import { NumberInput } from "../../../components/inputs";
import { useT } from "../../../hooks/useMessages";
import type { AgentBudgets, AgentBudgetsPayload } from "../../../types/contract";

interface BudgetFieldsProps {
  value: AgentBudgetsPayload;
  max: AgentBudgets;
  errors: (field: keyof AgentBudgets) => string[];
  onChange: (field: keyof AgentBudgets, value: number | null) => void;
}

/** The three budgets of an agent. */
export function BudgetFields({ value, max, errors, onChange }: BudgetFieldsProps) {
  const t = useT();
  const fields: { key: keyof AgentBudgets; label: string; description?: string }[] = [
    { key: "calls_per_minute", label: t("admin-agents-calls") },
    { key: "changes_per_day", label: t("admin-agents-changes"), description: t("admin-agents-changes-description") },
    { key: "tokens_per_day", label: t("admin-agents-tokens"), description: t("admin-agents-tokens-description") },
  ];
  return fields.map(({ key, label, description }) => (
    <Field key={key} id={`agent-${key}`} label={label} description={description} errors={errors(key)} required>
      {(control) => (
        <NumberInput
          {...control}
          integer
          min={0}
          max={max[key]}
          value={value[key]}
          onValueChange={(next) => {
            onChange(key, next);
          }}
        />
      )}
    </Field>
  ));
}
