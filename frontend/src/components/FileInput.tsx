import { useState, type ChangeEvent } from "react";
import { formatBytes } from "../lib/format";
import { acceptAttribute, precheck, uploadFile, uploadMessage } from "../lib/upload";
import type { FieldDefinition, FileView, UploadRules } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Button } from "./Button";
import type { ControlProps } from "./Field";
import { TextInput } from "./inputs";
import { useT } from "../hooks/useMessages";

/** The stored value of a `file` or `image` field. */
export interface MediaValue {
  file_id: string;
  alt?: string;
  title?: string;
  description?: string;
}

/** `value` as a stored file or image value, if it is one. */
export function asMediaValue(value: unknown): MediaValue | null {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return null;
  }
  const { file_id: id, alt, title, description } = value as Record<string, unknown>;
  if (typeof id !== "string" || id === "") {
    return null;
  }
  return {
    file_id: id,
    ...(typeof alt === "string" ? { alt } : {}),
    ...(typeof title === "string" ? { title } : {}),
    ...(typeof description === "string" ? { description } : {}),
  };
}

/** Whether an image field needs alternative text: yes unless its settings say `alt_required: false`. */
export const altRequired = (field: FieldDefinition): boolean => field.settings.alt_required !== false;

/** `value` without its blank optional parts (the server treats absent and empty alike for them). */
function compact(value: MediaValue): JsonValue {
  const out: Record<string, JsonValue> = { file_id: value.file_id };
  for (const key of ["alt", "title", "description"] as const) {
    const part = value[key];
    if (part !== undefined && part !== "") {
      out[key] = part;
    }
  }
  return out;
}

export interface FileInputProps {
  field: FieldDefinition;
  value: JsonValue;
  onChange: (value: JsonValue) => void;
  control: ControlProps & { "aria-label"?: string };
  /** The files the form's fields reference, by id. */
  media: Readonly<Record<string, FileView>>;
  upload: UploadRules;
}

/**
 * The input of a `file` or `image` field: the current file (a thumbnail for an image), an
 * upload control with progress, the alternative text an image needs, and a way to remove it.
 * An upload goes to the media library first; the field then holds the new file's id.
 */
export function FileInput({ field, value, onChange, control, media, upload }: FileInputProps) {
  const t = useT();
  const isImage = field.field_type === "image";
  const current = asMediaValue(value);
  const [uploaded, setUploaded] = useState<Record<string, FileView>>({});
  const [progress, setProgress] = useState<{ name: string; fraction: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState("");
  const view = current === null ? undefined : (uploaded[current.file_id] ?? media[current.file_id]);
  const { required, ...inputControl } = control;
  const label = control["aria-label"] ?? field.label;
  const needsAlt = isImage && altRequired(field);

  const choose = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (file === undefined) {
      return;
    }
    const refusal = precheck(file, upload, t);
    if (refusal !== null) {
      setError(refusal);
      return;
    }
    setError(null);
    setStatus(t("admin-media-uploading", { name: file.name }));
    setProgress({ name: file.name, fraction: 0 });
    try {
      const stored = await uploadFile(upload, file, {
        onProgress: (fraction) => {
          setProgress({ name: file.name, fraction });
        },
      });
      if (isImage && !stored.image) {
        setError(t("admin-editor-not-image", { name: file.name }));
        setStatus("");
        return;
      }
      setUploaded((known) => ({ ...known, [stored.id]: stored }));
      onChange({ file_id: stored.id });
      // As its uploader knows it: a card's form stores it under a neutral name.
      setStatus(t("admin-media-uploaded", { name: file.name }));
    } catch (failure) {
      setError(uploadMessage(failure));
      setStatus("");
    } finally {
      setProgress(null);
    }
  };

  return (
    <div className="file-input">
      {current !== null && (
        <div className="file-input__current">
          {isImage && view?.image === true && (
            <img className="file-input__thumb" src={view.url} alt={current.alt ?? ""} width={view.width ?? undefined} height={view.height ?? undefined} />
          )}
          <div>
            <p>
              {view === undefined ? (
                <>{t("admin-editor-file-id", { id: current.file_id })}</>
              ) : (
                <>
                  <a href={view.url}>{view.filename}</a> <small>({formatBytes(view.size, t)})</small>
                </>
              )}
            </p>
            {isImage ? (
              <div className="field">
                <label htmlFor={`${control.id}-alt`} className={needsAlt ? "field__label field__label--required" : "field__label"}>
                  {t("admin-editor-alt")}
                </label>
                <TextInput
                  id={`${control.id}-alt`}
                  required={needsAlt}
                  aria-label={control["aria-label"] === undefined ? undefined : t("admin-editor-alt-of", { label })}
                  value={current.alt ?? ""}
                  onValueChange={(alt) => {
                    onChange(compact({ ...current, alt }));
                  }}
                />
              </div>
            ) : (
              <div className="field">
                <label htmlFor={`${control.id}-description`} className="field__label">
                  {t("admin-editor-description")}
                </label>
                <TextInput
                  id={`${control.id}-description`}
                  aria-label={control["aria-label"] === undefined ? undefined : t("admin-editor-description-of", { label })}
                  value={current.description ?? ""}
                  onValueChange={(description) => {
                    onChange(compact({ ...current, description }));
                  }}
                />
              </div>
            )}
            <Button
              variant="ghost"
              aria-label={t("admin-editor-remove-file-from", { label })}
              onClick={() => {
                setStatus("");
                onChange(null);
              }}
            >
              {t("admin-editor-remove-file")}
            </Button>
          </div>
        </div>
      )}
      {upload.allowed ? (
        <input
          {...inputControl}
          type="file"
          className="input"
          required={required === true && current === null}
          accept={acceptAttribute(upload)}
          disabled={progress !== null}
          onChange={(event) => {
            void choose(event);
          }}
        />
      ) : (
        <p className="field__description">
          {t("admin-editor-no-upload")}
          {current === null ? "" : ` ${t("admin-editor-current-above")}`}
        </p>
      )}
      {progress !== null && (
        <progress className="file-input__progress" aria-label={t("admin-editor-uploading-aria", { name: progress.name })} max={1} value={progress.fraction} />
      )}
      {error !== null && (
        <p className="field__error" role="alert">
          {error}
        </p>
      )}
      <p className="visually-hidden" role="status">
        {status}
      </p>
    </div>
  );
}
