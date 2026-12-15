import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Badge, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { formatBytes } from "../../../lib/format";
import { MEDIA_URL, mediaUrl } from "../../../lib/routes";
import { acceptAttribute, precheck, uploadFile, uploadMessage, type Visibility } from "../../../lib/upload";
import type { MediaIndexProps, MediaRow, UploadRules } from "../../../types/contract";

const VISIBILITIES = [
  { value: "public", label: "Public: anyone with the link" },
  { value: "private", label: "Private: only people who may see the content that uses it" },
];

/** Upload a file to the library; the page reloads to list it. */
function UploadForm({ upload }: { upload: UploadRules }) {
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
      setError("Choose a file to upload.");
      return;
    }
    const refusal = precheck(file, upload);
    if (refusal !== null) {
      setError(refusal);
      return;
    }
    setError(null);
    setFraction(0);
    setStatus(`Uploading ${file.name}.`);
    try {
      const stored = await uploadFile(upload, file, { visibility, onProgress: setFraction });
      setStatus(`Uploaded ${stored.filename}.`);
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
      aria-label="Upload a file"
      onSubmit={(event) => {
        void onSubmit(event);
      }}
    >
      <Field
        id="media-file"
        label="File"
        description={`Up to ${formatBytes(upload.max_bytes)}.`}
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
      <Field id="media-visibility" label="Visibility">
        {(control) => (
          <Select
            {...control}
            value={visibility}
            options={VISIBILITIES}
            disabled={sending}
            onValueChange={(next) => {
              setVisibility(next === "private" ? "private" : "public");
            }}
          />
        )}
      </Field>
      {fraction !== null && <progress className="file-input__progress" aria-label="Upload progress" max={1} value={fraction} />}
      <p className="visually-hidden" role="status">
        {status}
      </p>
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={sending}>
          Upload
        </Button>
      </div>
    </form>
  );
}

/** The media library: every file the user may see, newest first, and the upload form. */
export default function MediaIndex({ files, upload, all_files }: MediaIndexProps) {
  return (
    <>
      <PageHeader
        title="Media"
        description={all_files ? "Every uploaded file." : "The files you uploaded."}
      />
      {upload.allowed ? (
        <UploadForm upload={upload} />
      ) : (
        <p className="empty-state">You may not upload files; you can view the library.</p>
      )}
      <DataTable<MediaRow>
        caption="Media library"
        rows={files.items}
        rowKey={(row) => row.id}
        empty="No files have been uploaded yet."
        columns={[
          {
            key: "preview",
            header: <span className="visually-hidden">Preview</span>,
            render: (row) =>
              row.image ? <img className="file-input__thumb" src={row.url} alt="" loading="lazy" /> : null,
          },
          {
            key: "name",
            header: "Name",
            rowHeader: true,
            render: (row) => <Link href={mediaUrl(row.id)}>{row.filename}</Link>,
          },
          { key: "type", header: "Type", render: (row) => row.mime },
          { key: "size", header: "Size", render: (row) => formatBytes(row.size) },
          {
            key: "visibility",
            header: "Visibility",
            render: (row) => <Badge tone={row.visibility === "private" ? "warning" : "neutral"}>{row.visibility}</Badge>,
          },
          { key: "owner", header: "Owner", render: (row) => row.owner ?? "—" },
          { key: "usage", header: "Used", render: (row) => `${String(row.usage)} ${row.usage === 1 ? "time" : "times"}` },
          { key: "created", header: "Uploaded", render: (row) => <Time value={row.created_at} /> },
        ]}
      />
      <Pagination total={files.total} limit={files.limit} offset={files.offset} path={MEDIA_URL} />
    </>
  );
}
