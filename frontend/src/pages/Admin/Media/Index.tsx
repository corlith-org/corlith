import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Badge, Notice, Time } from "../../../components/display";
import { CheckboxField, Field } from "../../../components/Field";
import { Select } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { formatBytes } from "../../../lib/format";
import { MEDIA_FILMS_URL, MEDIA_URL, mediaUrl, RENDITIONS_URL } from "../../../lib/routes";
import { acceptAttribute, precheck, uploadFile, uploadMessage, type Visibility } from "../../../lib/upload";
import type { FilmService, MediaIndexProps, MediaRow, UploadRules } from "../../../types/contract";
import { messageId } from "../../../lib/messages";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";

const VISIBILITIES = [
  { value: "public", label: messageId("admin-media-visibility-public") },
  { value: "private", label: messageId("admin-media-visibility-private") },
];

/** Upload a file to the library; the page reloads to list it. */
function UploadForm({ upload }: { upload: UploadRules }) {
  const t = useT();
  const [file, setFile] = useState<File | null>(null);
  const [visibility, setVisibility] = useState<Visibility>("public");
  const [fraction, setFraction] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState("");
  const sending = fraction !== null;

  const onSubmit = async (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    if (file === null) {
      setError(t("admin-media-choose-file"));
      return;
    }
    const refusal = precheck(file, upload, t);
    if (refusal !== null) {
      setError(refusal);
      return;
    }
    setError(null);
    setFraction(0);
    setStatus(t("admin-media-uploading", { name: file.name }));
    try {
      const stored = await uploadFile(upload, file, { visibility, onProgress: setFraction });
      setStatus(t("admin-media-uploaded", { name: stored.filename }));
      setFile(null);
      form.reset();
      router.reload();
    } catch (failure) {
      setError(uploadMessage(failure));
      setStatus("");
    } finally {
      setFraction(null);
    }
  };

  return (
    <form
      className="form"
      aria-label={t("admin-media-upload-form")}
      onSubmit={(event) => {
        void onSubmit(event);
      }}
    >
      <Field
        id="media-file"
        label={t("admin-media-file")}
        description={t("admin-media-up-to", { size: formatBytes(upload.max_bytes, t) })}
        errors={error === null ? [] : [error]}
      >
        {(control) => (
          <input
            {...control}
            type="file"
            className="input"
            accept={acceptAttribute(upload)}
            disabled={sending}
            onChange={(event) => {
              setFile(event.target.files?.[0] ?? null);
              setError(null);
            }}
          />
        )}
      </Field>
      <Field id="media-visibility" label={t("admin-media-visibility")}>
        {(control) => (
          <Select
            {...control}
            value={visibility}
            options={VISIBILITIES.map((option) => ({ ...option, label: t(option.label) }))}
            disabled={sending}
            onValueChange={(next) => {
              setVisibility(next === "private" ? "private" : "public");
            }}
          />
        )}
      </Field>
      {fraction !== null && <progress className="file-input__progress" aria-label={t("admin-media-progress")} max={1} value={fraction} />}
      <p className="visually-hidden" role="status">
        {status}
      </p>
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={sending}>
          {t("admin-media-upload")}
        </Button>
      </div>
    </form>
  );
}

/** Which outside services' films play on the site's pages. */
function FilmsForm({ films }: { films: FilmService[] }) {
  const t = useT();
  const form = useAppForm<{ services: string[] }>({ services: films.filter((film) => film.allowed).map((film) => film.id) });
  const { services } = form.data;
  return (
    <form
      className="form"
      aria-label={t("admin-media-films")}
      onSubmit={(event) => {
        event.preventDefault();
        form.submit("put", MEDIA_FILMS_URL);
      }}
    >
      <h2>{t("admin-media-films")}</h2>
      <p>{t("admin-media-films-description")}</p>
      {films.map((film) => (
        <CheckboxField
          key={film.id}
          id={`film-${film.id}`}
          label={film.name}
          description={t("admin-media-films-host", { host: film.host })}
          checked={services.includes(film.id)}
          onCheckedChange={(allowed) => {
            form.set("services", allowed ? [...services, film.id] : services.filter((id) => id !== film.id));
          }}
        />
      ))}
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("common-save")}
        </Button>
      </div>
    </form>
  );
}

/** The media library: every file the user may see, newest first, and the upload form. */
export default function MediaIndex({ files, upload, all_files, suggested_renditions, films }: MediaIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader
        title={t("admin-media-title")}
        description={all_files ? t("admin-media-all") : t("admin-media-own")}
        actions={films === null ? undefined : <Link href={RENDITIONS_URL}>{t("admin-media-renditions-link")}</Link>}
      />
      {suggested_renditions !== null && (
        <Notice title={t("admin-media-renditions-title")}>
          <p>{t("admin-media-renditions")}</p>
          <pre className="code-block prewrap">{suggested_renditions}</pre>
        </Notice>
      )}
      {upload.allowed ? (
        <UploadForm upload={upload} />
      ) : (
        <p className="empty-state">{t("admin-media-no-upload")}</p>
      )}
      {films !== null && <FilmsForm films={films} />}
      <DataTable<MediaRow>
        caption={t("admin-media-library")}
        rows={files.items}
        rowKey={(row) => row.id}
        empty={t("admin-media-empty")}
        columns={[
          {
            key: "preview",
            header: <span className="visually-hidden">{t("common-preview")}</span>,
            render: (row) =>
              row.image ? <img className="file-input__thumb" src={row.url} alt="" loading="lazy" /> : null,
          },
          {
            key: "name",
            header: t("admin-media-name"),
            rowHeader: true,
            render: (row) => <Link href={mediaUrl(row.id)}>{row.filename}</Link>,
          },
          { key: "type", header: t("common-type"), render: (row) => row.mime },
          { key: "size", header: t("admin-media-size"), render: (row) => formatBytes(row.size, t) },
          {
            key: "visibility",
            header: t("admin-media-visibility"),
            render: (row) => (
              <Badge tone={row.visibility === "private" ? "warning" : "neutral"}>
                {row.visibility === "private" ? t("admin-media-private") : t("admin-media-public")}
              </Badge>
            ),
          },
          { key: "owner", header: t("common-owner"), render: (row) => row.owner ?? "—" },
          { key: "usage", header: t("admin-media-used"), render: (row) => t("admin-media-used-times", { count: row.usage }) },
          { key: "created", header: t("admin-media-uploaded-at"), render: (row) => <Time value={row.created_at} /> },
        ]}
      />
      <Pagination total={files.total} limit={files.limit} offset={files.offset} path={MEDIA_URL} />
    </>
  );
}
