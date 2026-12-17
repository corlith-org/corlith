import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PathsNav } from "../../../components/PathsNav";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { PATHS_PATTERNS_URL, pathPatternUrl } from "../../../lib/routes";
import type { PathPatternRow, PathsPatternsProps } from "../../../types/contract";

type PatternPayload = Pick<PathPatternRow, "alias" | "title" | "description">;

function PatternForm({ subtype, tokenHelp }: { subtype: PathPatternRow; tokenHelp: string }) {
  const t = useT();
  const form = useAppForm<PatternPayload>({ alias: subtype.alias, title: subtype.title, description: subtype.description });
  // Errors are keyed by the field name, the same on every form of the page: show them only
  // under the form that was submitted.
  const [submitted, setSubmitted] = useState(false);
  const prefix = `pattern-${subtype.entity_type}-${subtype.name}`;
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSubmitted(true);
    form.submit("put", pathPatternUrl(subtype.entity_type, subtype.name), { preserveState: "errors" });
  };
  const text = (name: keyof PatternPayload, label: string, description?: string) => (
    <Field id={`${prefix}-${name}`} label={label} description={description} errors={submitted ? form.error(name) : []}>
      {(control) => (
        <TextInput
          {...control}
          value={form.data[name]}
          onValueChange={(value) => {
            form.set(name, value);
          }}
        />
      )}
    </Field>
  );
  return (
    <form className="card form" aria-label={t("admin-paths-patterns-for", { label: subtype.label })} onSubmit={onSubmit}>
      <h3>{subtype.label}</h3>
      {text("alias", t("admin-paths-pattern-alias"), tokenHelp)}
      {text("title", t("admin-paths-pattern-title"))}
      {text("description", t("admin-paths-pattern-description"))}
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("common-save")}
        </Button>
      </div>
    </form>
  );
}

/** One group of forms: the content types, or the term sets. */
function PatternGroup({ heading, empty, subtypes, tokenHelp }: { heading: string; empty: string; subtypes: PathPatternRow[]; tokenHelp: string }) {
  return (
    <section>
      <h2>{heading}</h2>
      {subtypes.length === 0 ? <p className="empty-state">{empty}</p> : null}
      {subtypes.map((subtype) => (
        <PatternForm key={`${subtype.entity_type}-${subtype.name}`} subtype={subtype} tokenHelp={tokenHelp} />
      ))}
    </section>
  );
}

/** How the address, page title and description of each content type and term set are generated. */
export default function PathsPatterns({ subtypes, tokens }: PathsPatternsProps) {
  const t = useT();
  const contentTypes = subtypes.filter((subtype) => subtype.entity_type === "content");
  const termSets = subtypes.filter((subtype) => subtype.entity_type === "term");
  const tokenHelp = tokens.length === 0 ? "" : t("admin-paths-tokens-help", { tokens: tokens.map((token) => `{${token.name}}`).join(" ") });
  return (
    <>
      <PageHeader
        title={t("admin-paths-patterns-title")}
        description={t("admin-paths-patterns-description")}
      />
      <PathsNav current={PATHS_PATTERNS_URL} />
      <h2>{t("admin-paths-tokens")}</h2>
      {tokens.length === 0 ? (
        <p>{t("admin-paths-no-tokens")}</p>
      ) : (
        <dl className="key-value">
          {tokens.map((token) => (
            <div key={token.name} className="key-value__item">
              <dt>
                <code>{`{${token.name}}`}</code>
              </dt>
              <dd>{token.description}</dd>
            </div>
          ))}
        </dl>
      )}
      <PatternGroup heading={t("admin-paths-content-types")} empty={t("admin-paths-no-types")} subtypes={contentTypes} tokenHelp={tokenHelp} />
      <PatternGroup heading={t("admin-paths-term-sets")} empty={t("admin-paths-no-term-sets")} subtypes={termSets} tokenHelp={tokenHelp} />
    </>
  );
}
