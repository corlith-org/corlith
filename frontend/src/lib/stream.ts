/**
 * Streamed JSON requests: a same-origin `fetch` whose response is newline-delimited JSON,
 * read incrementally. Used where the server reports progress while it works (the plugin
 * assistant). The session cookie and the CSRF header are sent exactly as Inertia sends them,
 * so no server rule is relaxed for it.
 */
import { fallbackMessages } from "./messages";
import { XSRF_HEADER, xsrfToken } from "./xsrf";

export { XSRF_COOKIE, XSRF_HEADER, xsrfToken } from "./xsrf";

// Errors are raised outside components: their text is in the page's language by `fallbackMessages()`.

export const NDJSON = "application/x-ndjson";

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

/** Whether an error report refuses a request for its CSRF token alone. */
export function refusedForToken(status: number, report: unknown): boolean {
  return status === 403 && (report as { error?: { code?: unknown } } | null)?.error?.code === "csrf";
}

/**
 * `POST` `data`, once more when it is refused only for its token: the refusal changed nothing and
 * set the cookie a second attempt needs, as for the site's forms (`csrf.ts`).
 */
async function post(url: string, data: unknown, accept: string, signal?: AbortSignal, keepalive?: boolean): Promise<Response> {
  const send = () => fetch(url, { method: "POST", credentials: "same-origin", redirect: "manual", headers: jsonHeaders(accept), body: JSON.stringify(data), signal, keepalive });
  const response = await send();
  if (response.status !== 403) {
    return response;
  }
  const report: unknown = await response.clone().json().catch(() => null);
  return refusedForToken(response.status, report) ? send() : response;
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
 * when the request is refused (with the server's field errors, if any). `keepalive`: it goes on
 * when the page is left.
 */
export async function postJson(url: string, data: unknown, signal?: AbortSignal, keepalive?: boolean): Promise<unknown> {
  const response = await post(url, data, "application/json", signal, keepalive);
  if (!response.ok) {
    throw await refusal(response);
  }
  return response.json();
}

/** `GET` the JSON answer of `url`. Rejects like [`postJson`]. */
export async function getJson(url: string, signal?: AbortSignal): Promise<unknown> {
  const response = await fetch(url, { credentials: "same-origin", redirect: "manual", headers: { Accept: "application/json" }, signal });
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
  // A refusal is a JSON report.
  const response = await post(url, data, `${NDJSON}, application/json`, signal);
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
