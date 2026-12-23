import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Notice } from "../../../components/display";
import { CheckboxField, Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { TimeZoneForm } from "../../../components/TimeZoneForm";
import { TranslateLink } from "../../../components/TranslateLink";
import { useAppForm } from "../../../hooks/useAppForm";
import { formatBytes, KEY_PATTERN, tooLargeMessage } from "../../../lib/format";
import { CONFIG_EXPORT_URL, CONFIG_IMPORT_PREVIEW_URL, CONFIG_IMPORT_URL, CONFIG_URL } from "../../../lib/routes";
import type { ConfigPayload, ConfigProps, ImportPreview } from "../../../types/contract";
import { useT } from "../../../hooks/useMessages";

function SiteForm({ site }: { site: ConfigProps["site_settings"] }) {
  const t = useT();
  const form = useAppForm<ConfigPayload>({
    name: site.name,
    front_page_subtype: site.front_page_subtype,
    visitor_account_links: site.visitor_account_links,
  });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", CONFIG_URL);
  };
  return (
    <form className="form" onSubmit={onSubmit}>
      <Field id="name" label={t("admin-config-site-name")} errors={form.error("name")} required>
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
        id="front_page_subtype"
        label={t("admin-config-front-page")}
        description={t("admin-config-front-page-description")}
        errors={form.error("front_page_subtype")}
      >
        {(control) => (
          <TextInput
            {...control}
            className="input--code"
            pattern={KEY_PATTERN}
            value={form.data.front_page_subtype}
            onValueChange={(value) => {
              form.set("front_page_subtype", value);
            }}
          />
        )}
      </Field>
      <CheckboxField
        id="visitor_account_links"
        label={t("admin-config-account-links")}
        description={t("admin-config-account-links-description")}
        errors={form.error("visitor_account_links")}
        checked={form.data.visitor_account_links}
        onCheckedChange={(shown) => {
          form.set("visitor_account_links", shown);
        }}
      />
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("admin-config-save")}
        </Button>
      </div>
    </form>
  );
}

function ChangeList({ title, names }: { title: string; names: string[] }) {
  const t = useT();
  if (names.length === 0) {
    return null;
  }
  return (
    <section aria-label={title}>
      <h3>
        {title} {t("admin-config-count", { count: names.length })}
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
  const t = useT();
  const form = useAppForm<ImportData>({ archive: null, digest: "", password: "" });
  const [inputKey, setInputKey] = useState(0);
  const tooLarge = tooLargeMessage(form.data.archive, maxBytes, t);
  // A preview belongs to the file it was made from; choosing another file needs a new one.
  // It is kept here (not only as a prop) so a refused apply still shows it with the error.
  const [shown, setShown] = useState<{ file: File; preview: ImportPreview } | null>(null);
  const preview = shown !== null && shown.file === form.data.archive ? shown.preview : null;
  const current = preview !== null;
  const changes = preview ? preview.created.length + preview.updated.length + preview.deleted.length : 0;
  const onPreview = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (tooLarge !== null || form.data.archive === null || form.data.password === "") {
      return;
    }
    const file = form.data.archive;
    // A preview compares the archive with what is stored, so it asks for the password as the
    // import does.
    form.transform((data) => ({ archive: data.archive, password: data.password }));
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
      <h2 id="import-heading">{t("admin-config-import")}</h2>
      <p>{t("admin-config-import-description")}</p>
      <form className="form" onSubmit={onPreview}>
        <Field
          id="archive"
          label={t("admin-config-archive")}
          description={t("admin-config-archive-description", { size: formatBytes(maxBytes, t) })}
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
        <Field
          id="password"
          label={t("admin-account-your-password")}
          description={t("admin-config-password-description")}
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
            type="submit"
            disabled={form.processing || form.data.archive === null || tooLarge !== null || form.data.password === ""}
          >
            {t("admin-config-preview")}
          </Button>
        </div>
      </form>
      {preview && current && (
        <div className="config-preview" aria-live="polite">
          <h3>{t("admin-config-changes")}</h3>
          {changes === 0 ? (
            <p>{t("admin-config-no-changes")}</p>
          ) : (
            <>
              <ChangeList title={t("admin-config-created")} names={preview.created} />
              <ChangeList title={t("admin-config-updated")} names={preview.updated} />
              <ChangeList title={t("admin-config-deleted")} names={preview.deleted} />
              <div className="form__actions">
                <Button
                  variant="danger"
                  disabled={form.processing || form.data.password === ""}
                  onClick={apply}
                >
                  {t("admin-config-apply")}
                </Button>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}

export default function ConfigIndex({ site_settings, time_zone, export_available, max_archive_bytes }: ConfigProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-config-title")} actions={<TranslateLink document="system.site" />} />
      <SiteForm site={site_settings} />
      {time_zone && <TimeZoneForm chosen={time_zone.chosen} />}
      {export_available && (
        <>
          <div className="card" role="region" aria-labelledby="export-heading">
            <h2 id="export-heading">{t("admin-config-export")}</h2>
            <p>{t("admin-config-export-description")}</p>
            <a className="btn" href={CONFIG_EXPORT_URL} download>
              {t("admin-config-download")}
            </a>
          </div>
          <ImportForm maxBytes={max_archive_bytes} />
        </>
      )}
      {!export_available && (
        <Notice level="info" title={t("admin-config-export-title")}>
          {t("admin-config-unavailable")}
        </Notice>
      )}
    </>
  );
}
