/**
 * File uploads: a same-origin `multipart/form-data` POST made with `XMLHttpRequest` (the only
 * browser API that reports upload progress). The session cookie and the CSRF header go with it
 * exactly as for every other request. The checks made here only give an immediate message; the
 * server decides what is accepted.
 */
import type { FileView, UploadRules } from "../types/contract";
import type { Translate } from "../hooks/useMessages";
import { tooLargeMessage } from "./format";
import { fallbackMessages } from "./messages";
import { StreamError, XSRF_HEADER, fieldsOf, refusedForToken, xsrfToken } from "./stream";

export type Visibility = "public" | "private";

export interface UploadOptions {
  /** Sent as the first part; without it what the rules say, else the server's default (public). */
  visibility?: Visibility;
  /** Called with the fraction (0 to 1) of the body sent so far. */
  onProgress?: (fraction: number) => void;
}

/** The `accept` attribute for the rules' extensions (empty when the site lists none). */
export function acceptAttribute(rules: UploadRules): string | undefined {
  return rules.extensions.length === 0 ? undefined : rules.extensions.map((extension) => `.${extension.replace(/^\./, "")}`).join(",");
}

/** Why `file` would be refused before it is sent, or `null`. Advisory: the server decides. */
export function precheck(file: File, rules: UploadRules, t: Translate): string | null {
  const tooLarge = tooLargeMessage(file, rules.max_bytes, t);
  if (tooLarge !== null) {
    return tooLarge;
  }
  if (rules.extensions.length > 0) {
    const dot = file.name.lastIndexOf(".");
    const extension = dot < 0 ? "" : file.name.slice(dot + 1).toLowerCase();
    const allowed = rules.extensions.map((item) => item.replace(/^\./, "").toLowerCase());
    if (!allowed.includes(extension)) {
      return t("admin-media-kind-refused", { list: allowed.join(", ") });
    }
  }
  return null;
}

/** The message to show for a failed upload: the reason on `file`, else the report's message. */
export function uploadMessage(error: unknown): string {
  if (error instanceof StreamError) {
    return error.fields.file?.[0] ?? error.message;
  }
  return fallbackMessages().format("admin-media-upload-failed");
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

export type Uploader = (rules: UploadRules, file: File, options: UploadOptions) => Promise<FileView>;
let uploader: Uploader = uploadToSite;
/** Where files go from now on: a page without a site behind it has none to send them to. */
export function setUploader(next: Uploader = uploadToSite): void {
  uploader = next;
}

/** Upload `file` as `rules` say; resolves the stored file, rejects with a {@link StreamError}. */
export function uploadFile(rules: UploadRules, file: File, options: UploadOptions = {}): Promise<FileView> {
  return uploader(rules, file, options);
}

/**
 * Upload `file` to `rules.url`; resolves the stored file, rejects with a {@link StreamError}. An
 * upload refused only for its CSRF token is sent once more, with the token the refusal set.
 */
async function uploadToSite(rules: UploadRules, file: File, options: UploadOptions): Promise<FileView> {
  try {
    return await send(rules, file, options);
  } catch (error) {
    if (error === REFUSED_FOR_TOKEN) {
      return send(rules, file, options, true);
    }
    throw error;
  }
}

/** Thrown for a first attempt that a second one may follow. */
const REFUSED_FOR_TOKEN = new StreamError("csrf", 403);

function send(rules: UploadRules, file: File, options: UploadOptions, last = false): Promise<FileView> {
  return new Promise<FileView>((resolve, reject) => {
    const body = new FormData();
    const visibility = options.visibility ?? rules.visibility;
    if (visibility !== undefined) {
      body.append("visibility", visibility);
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
        reject(new StreamError(fallbackMessages().format("admin-editor-session-ended"), request.status));
        return;
      }
      if (!last && refusedForToken(request.status, json)) {
        reject(REFUSED_FOR_TOKEN);
        return;
      }
      const message = typeof json?.error?.message === "string" ? json.error.message : fallbackMessages().format("admin-editor-server-answered", { status: request.status });
      reject(new StreamError(message, request.status, fieldsOf(json?.error?.fields)));
    };
    request.onerror = () => {
      reject(new StreamError(fallbackMessages().format("admin-media-upload-unsent")));
    };
    request.send(body);
  });
}
