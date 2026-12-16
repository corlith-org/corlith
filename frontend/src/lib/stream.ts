/**
 * Streamed JSON requests: a same-origin `fetch` whose response is newline-delimited JSON,
 * read incrementally. Used where the server reports progress while it works (the plugin
 * assistant). The session cookie and the CSRF header are sent exactly as Inertia sends them,
 * so no server rule is relaxed for it.
 */
import { fallbackMessages } from "./messages";

// Errors are raised outside components: their text is in the page's language by `fallbackMessages()`.

export const XSRF_COOKIE = "XSRF-TOKEN";
export const XSRF_HEADER = "X-XSRF-TOKEN";
export const NDJSON = "application/x-ndjson";

/** The CSRF token mirrored from the `XSRF-TOKEN` cookie, or `null` without one. */
export function xsrfToken(cookies: string = document.cookie): string | null {
  for (const part of cookies.split(";")) {
    const [name, ...value] = part.trim().split("=");
    if (name === XSRF_COOKIE) {
      try {
        return decodeURIComponent(value.join("="));
      } catch {
        return null;
      }
    }
  }
  return null;
}

/** Parse every complete line of `body` as JSON, in order. */
export async function* ndjsonLines(body: ReadableStream<Uint8Array>): AsyncGenerator {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  try {
    for (;;) {
      const { done, value } = await reader.read();
      buffer += done ? decoder.decode() : decoder.decode(value, { stream: true });
      let newline = buffer.indexOf("\n");
      while (newline >= 0) {
        const line = buffer.slice(0, newline).trim();
        buffer = buffer.slice(newline + 1);
        if (line !== "") {
          yield JSON.parse(line);
        }
        newline = buffer.indexOf("\n");
      }
      if (done) {
        if (buffer.trim() !== "") {
          yield JSON.parse(buffer);
        }
        return;
      }
    }
  } finally {
    reader.releaseLock();
  }
}

/** Why a streamed request failed before or while streaming. */
export class StreamError extends Error {
  readonly status: number;
  readonly fields: Record<string, string[]>;

  constructor(message: string, status = 0, fields: Record<string, string[]> = {}) {
    super(message);
    this.name = "StreamError";
    this.status = status;
    this.fields = fields;
  }
}

interface ErrorBody {
  error?: { message?: unknown; fields?: unknown };
}

export function fieldsOf(value: unknown): Record<string, string[]> {
  const fields: Record<string, string[]> = {};
  if (typeof value === "object" && value !== null) {
    for (const [key, messages] of Object.entries(value)) {
      if (Array.isArray(messages)) {
        fields[key] = messages.filter((message): message is string => typeof message === "string");
      } else if (typeof messages === "string") {
        fields[key] = [messages];
      }
    }
  }
  return fields;
}

async function refusal(response: Response): Promise<StreamError> {
  if (response.type === "opaqueredirect" || response.status === 401) {
    return new StreamError(fallbackMessages().format("admin-editor-session-ended"), response.status);
  }
  let body: ErrorBody = {};
  try {
    body = (await response.json()) as ErrorBody;
  } catch {
    // Not a JSON error report.
  }
  const message = typeof body.error?.message === "string" ? body.error.message : fallbackMessages().format("admin-editor-server-answered", { status: response.status });
  return new StreamError(message, response.status, fieldsOf(body.error?.fields));
}

/** The headers of a same-origin JSON request: the CSRF token as Inertia sends it. */
function jsonHeaders(accept: string): Record<string, string> {
  const headers: Record<string, string> = { "Content-Type": "application/json", Accept: accept };
  const token = xsrfToken();
  if (token !== null) {
    headers[XSRF_HEADER] = token;
  }
  return headers;
}

/**
 * `POST` `data` as JSON to `url` and return the JSON answer. Rejects with a [`StreamError`]
 * when the request is refused (with the server's field errors, if any).
 */
export async function postJson(url: string, data: unknown, signal?: AbortSignal): Promise<unknown> {
  const response = await fetch(url, {
    method: "POST",
    credentials: "same-origin",
    redirect: "manual",
    headers: jsonHeaders("application/json"),
    body: JSON.stringify(data),
    signal,
  });
  if (!response.ok) {
    throw await refusal(response);
  }
  return response.json();
}

/**
 * `POST` `data` as JSON to `url` and pass every event of the streamed answer to `onEvent`.
 * Rejects with a [`StreamError`] when the request is refused (with the server's field
 * errors, if any), and with an `AbortError` when `signal` aborts.
 */
export async function postStream(
  url: string,
  data: unknown,
  onEvent: (event: unknown) => void,
  signal?: AbortSignal,
): Promise<void> {
  const response = await fetch(url, {
    method: "POST",
    credentials: "same-origin",
    redirect: "manual",
    headers: jsonHeaders(NDJSON),
    body: JSON.stringify(data),
    signal,
  });
  if (!response.ok) {
    throw await refusal(response);
  }
  if (!(response.headers.get("Content-Type") ?? "").startsWith(NDJSON) || response.body === null) {
    throw new StreamError(fallbackMessages().format("admin-editor-no-progress"), response.status);
  }
  for await (const event of ndjsonLines(response.body)) {
    onEvent(event);
  }
}
