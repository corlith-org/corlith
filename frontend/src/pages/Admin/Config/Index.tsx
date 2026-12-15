import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Notice } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { formatBytes, MACHINE_NAME_PATTERN, tooLargeMessage } from "../../../lib/format";
import { CONFIG_EXPORT_URL, CONFIG_IMPORT_PREVIEW_URL, CONFIG_IMPORT_URL, CONFIG_URL } from "../../../lib/routes";
import type { ConfigPayload, ConfigProps, ImportPreview } from "../../../types/contract";

function SiteForm({ site }: { site: ConfigProps["site_settings"] }) {
  const form = useAppForm<ConfigPayload>({ name: site.name, front_page_bundle: site.front_page_bundle });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", CONFIG_URL);
  };
  return (
    <form className="form" onSubmit={onSubmit}>
      <Field id="name" label="Site name" errors={form.error("name")} required>
        {(control) => (
          <TextInput
            {...control}
            value={form.data.name}
            onValueChange={(name) => {
              form.set("name", name);
            }}
          />
        )}
      </Field>
      <Field
        id="front_page_bundle"
        label="Front page content type"
        description="Machine name of the bundle whose published items are listed on the home page."
        errors={form.error("front_page_bundle")}
      >
        {(control) => (
          <TextInput
            {...control}
            className="input--code"
            pattern={MACHINE_NAME_PATTERN}
            value={form.data.front_page_bundle}
            onValueChange={(value) => {
              form.set("front_page_bundle", value);
            }}
          />
        )}
      </Field>
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          Save configuration
        </Button>
      </div>
    </form>
  );
}

function ChangeList({ title, names }: { title: string; names: string[] }) {
  if (names.length === 0) {
    return null;
  }
  return (
    <section aria-label={title}>
      <h3>
        {title} ({names.length})
      </h3>
      <ul className="config-diff">
        {names.map((name) => (
          <li key={name}>
            <code>{name}</code>
          </li>
        ))}
      </ul>
    </section>
  );
}

interface ImportData {
  archive: File | null;
  digest: string;
  password: string;
}

/** The `import_preview` prop of a page the preview request answered with. */
function previewOf(page: { props: Record<string, unknown> }): ImportPreview | null {
  const preview = page.props.import_preview;
  return typeof preview === "object" && preview !== null ? (preview as ImportPreview) : null;
}

function ImportForm({ maxBytes }: { maxBytes: number }) {
  const form = useAppForm<ImportData>({ archive: null, digest: "", password: "" });
  const [inputKey, setInputKey] = useState(0);
  const tooLarge = tooLargeMessage(form.data.archive, maxBytes);
  // A preview belongs to the file it was made from; choosing another file needs a new one.
  // It is kept here (not only as a prop) so a refused apply still shows it with the error.
  const [shown, setShown] = useState<{ file: File; preview: ImportPreview } | null>(null);
  const preview = shown !== null && shown.file === form.data.archive ? shown.preview : null;
  const current = preview !== null;
  const changes = preview ? preview.created.length + preview.updated.length + preview.deleted.length : 0;
  const onPreview = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (tooLarge !== null || form.data.archive === null) {
      return;
    }
    const file = form.data.archive;
    form.transform((data) => ({ archive: data.archive }));
    form.submit("post", CONFIG_IMPORT_PREVIEW_URL, {
      forceFormData: true,
      preserveState: true,
      // The preview is a page of the configuration screen; keep its address.
      preserveUrl: true,
      onSuccess: (page) => {
        const next = previewOf(page);
        setShown(next === null ? null : { file, preview: next });
      },
    });
  };
  const apply = () => {
    if (!preview) {
      return;
    }
    form.transform((data) => ({ archive: data.archive, digest: preview.digest, password: data.password }));
    form.submit("post", CONFIG_IMPORT_URL, {
      forceFormData: true,
      // A refused apply (wrong password) comes back here with the preview still shown.
      preserveState: true,
      onSuccess: () => {
        form.update(() => ({ archive: null, digest: "", password: "" }));
        setShown(null);
        setInputKey(inputKey + 1);
      },
    });
  };
  return (
    <div className="card" aria-labelledby="import-heading" role="region">
      <h2 id="import-heading">Import configuration</h2>
      <p>
        An import makes this site&apos;s configuration match the archive exactly: documents missing from it are
        deleted. Preview the changes first; nothing changes until you apply them.
      </p>
      <form className="form" onSubmit={onPreview}>
        <Field
          id="archive"
          label="Configuration archive"
          description={`A .tar.gz exported from a site, at most ${formatBytes(maxBytes)}.`}
          errors={tooLarge === null ? form.error("archive") : [tooLarge]}
          required
        >
          {(control) => (
            <input
              {...control}
              key={inputKey}
              type="file"
              className="input"
              accept=".tar.gz,.tgz,application/gzip"
              onChange={(event) => {
                form.set("archive", event.target.files?.[0] ?? null);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" disabled={form.processing || form.data.archive === null || tooLarge !== null}>
            Preview import
          </Button>
        </div>
      </form>
      {preview && current && (
        <div className="config-preview" aria-live="polite">
          <h3>Changes</h3>
          {changes === 0 ? (
            <p>Nothing would change: the configuration already matches this archive.</p>
          ) : (
            <>
              <ChangeList title="Created" names={preview.created} />
              <ChangeList title="Updated" names={preview.updated} />
              <ChangeList title="Deleted" names={preview.deleted} />
              <Field
                id="password"
                label="Your current password"
                description="Importing replaces site configuration; confirm it is you."
                errors={form.error("password")}
                required
              >
                {(control) => (
                  <TextInput
                    {...control}
                    type="password"
                    autoComplete="current-password"
                    value={form.data.password}
                    onValueChange={(password) => {
                      form.set("password", password);
                    }}
                  />
                )}
              </Field>
              <div className="form__actions">
                <Button
                  variant="danger"
                  disabled={form.processing || form.data.password === ""}
                  onClick={apply}
                >
                  Apply import
                </Button>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}

export default function ConfigIndex({ site_settings, export_available, max_archive_bytes }: ConfigProps) {
  return (
    <>
      <PageHeader title="Configuration" />
      <SiteForm site={site_settings} />
      {export_available && (
        <>
          <div className="card" role="region" aria-labelledby="export-heading">
            <h2 id="export-heading">Export configuration</h2>
            <p>Download structure and settings as YAML files, to import into another environment.</p>
            <a className="btn" href={CONFIG_EXPORT_URL} download>
              Download configuration
            </a>
          </div>
          <ImportForm maxBytes={max_archive_bytes} />
        </>
      )}
      {!export_available && (
        <Notice level="info" title="Configuration export">
          Export and import are not available on this site.
        </Notice>
      )}
    </>
  );
}
