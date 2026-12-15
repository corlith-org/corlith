/**
 * File uploads: a same-origin `multipart/form-data` POST made with `XMLHttpRequest` (the only
 * browser API that reports upload progress). The session cookie and the CSRF header go with it
 * exactly as for every other request. The checks made here only give an immediate message; the
 * server decides what is accepted.
 */
import type { FileView, UploadRules } from "../types/contract";
import { formatBytes } from "./format";
import { StreamError, XSRF_HEADER, fieldsOf, xsrfToken } from "./stream";

export type Visibility = "public" | "private";

export interface UploadOptions {
  /** Sent as the first part; the server's default (public) applies without it. */
  visibility?: Visibility;
  /** Called with the fraction (0 to 1) of the body sent so far. */
  onProgress?: (fraction: number) => void;
}

/** The `accept` attribute for the rules' extensions (empty when the site lists none). */
export function acceptAttribute(rules: UploadRules): string | undefined {
  return rules.extensions.length === 0 ? undefined : rules.extensions.map((extension) => `.${extension.replace(/^\./, "")}`).join(",");
}

/** Why `file` would be refused before it is sent, or `null`. Advisory: the server decides. */
export function precheck(file: File, rules: UploadRules): string | null {
  if (file.size > rules.max_bytes) {
    return `This file is ${formatBytes(file.size)}; the site accepts files up to ${formatBytes(rules.max_bytes)}.`;
  }
  if (rules.extensions.length > 0) {
    const dot = file.name.lastIndexOf(".");
    const extension = dot < 0 ? "" : file.name.slice(dot + 1).toLowerCase();
    const allowed = rules.extensions.map((item) => item.replace(/^\./, "").toLowerCase());
    if (!allowed.includes(extension)) {
      return `Files of this kind are not accepted. Accepted: ${allowed.join(", ")}.`;
    }
  }
  return null;
}

/** The message to show for a failed upload: the reason on `file`, else the report's message. */
export function uploadMessage(error: unknown): string {
  if (error instanceof StreamError) {
    return error.fields.file?.[0] ?? error.message;
  }
  return "The upload failed.";
}

interface ErrorBody {
  error?: { message?: unknown; fields?: unknown };
}

function parse(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

function isFileView(value: unknown): value is FileView {
  return typeof value === "object" && value !== null && typeof (value as { id?: unknown }).id === "string" && typeof (value as { url?: unknown }).url === "string";
}

/** Upload `file` to `rules.url`; resolves the stored file, rejects with a {@link StreamError}. */
export function uploadFile(rules: UploadRules, file: File, options: UploadOptions = {}): Promise<FileView> {
  return new Promise<FileView>((resolve, reject) => {
    const body = new FormData();
    if (options.visibility !== undefined) {
      body.append("visibility", options.visibility);
    }
    body.append("file", file);
    const request = new XMLHttpRequest();
    request.open("POST", rules.url);
    request.setRequestHeader("Accept", "application/json");
    const token = xsrfToken();
    if (token !== null) {
      request.setRequestHeader(XSRF_HEADER, token);
    }
    request.upload.onprogress = (event) => {
      if (event.lengthComputable && event.total > 0) {
        options.onProgress?.(event.loaded / event.total);
      }
    };
    request.onload = () => {
      const json = parse(request.responseText) as (ErrorBody & { file?: unknown }) | null;
      if (request.status === 201 && json !== null && isFileView(json.file)) {
        options.onProgress?.(1);
        resolve(json.file);
        return;
      }
      if (request.status === 401) {
        reject(new StreamError("Your session has ended. Reload the page and log in again.", request.status));
        return;
      }
      const message = typeof json?.error?.message === "string" ? json.error.message : `The server answered ${String(request.status)}.`;
      reject(new StreamError(message, request.status, fieldsOf(json?.error?.fields)));
    };
    request.onerror = () => {
      reject(new StreamError("The upload could not be sent. Check your connection and try again."));
    };
    request.send(body);
  });
}
