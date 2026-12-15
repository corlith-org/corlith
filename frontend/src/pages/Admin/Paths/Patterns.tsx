import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PathsNav } from "../../../components/PathsNav";
import { useAppForm } from "../../../hooks/useAppForm";
import { PATHS_PATTERNS_URL, pathPatternUrl } from "../../../lib/routes";
import type { PathPatternRow, PathsPatternsProps } from "../../../types/contract";

type PatternPayload = Pick<PathPatternRow, "alias" | "title" | "description">;

function PatternForm({ bundle, tokenHelp }: { bundle: PathPatternRow; tokenHelp: string }) {
  const form = useAppForm<PatternPayload>({ alias: bundle.alias, title: bundle.title, description: bundle.description });
  // Errors are keyed by the field name, the same on every form of the page: show them only
  // under the form that was submitted.
  const [submitted, setSubmitted] = useState(false);
  const prefix = `pattern-${bundle.name}`;
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSubmitted(true);
    form.submit("put", pathPatternUrl(bundle.name), { preserveState: "errors" });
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
    <form className="card form" aria-label={`Patterns for ${bundle.label}`} onSubmit={onSubmit}>
      <h2>{bundle.label}</h2>
      {text("alias", "Address pattern", tokenHelp)}
      {text("title", "Page title pattern")}
      {text("description", "Description pattern")}
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          Save
        </Button>
      </div>
    </form>
  );
}

/** How the address, page title and description of each content type are generated. */
export default function PathsPatterns({ bundles, tokens }: PathsPatternsProps) {
  const tokenHelp = tokens.length === 0 ? "" : `Tokens: ${tokens.map((token) => `{${token.name}}`).join(" ")}`;
  return (
    <>
      <PageHeader
        title="Address patterns"
        description="A pattern is text with tokens in braces. Leave a pattern empty for none. Generated addresses follow the pattern when content is saved."
      />
      <PathsNav current={PATHS_PATTERNS_URL} />
      <h2>Tokens</h2>
      {tokens.length === 0 ? (
        <p>No tokens are available.</p>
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
      {bundles.length === 0 ? <p className="empty-state">There are no content types.</p> : null}
      {bundles.map((bundle) => (
        <PatternForm key={bundle.name} bundle={bundle} tokenHelp={tokenHelp} />
      ))}
    </>
  );
}
