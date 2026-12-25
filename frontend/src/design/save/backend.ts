/**
 * Everything the editor asks of the server, in one place, so that it can be connected to another
 * address or replaced in a test. Addresses and answers: docs/PAGES.md, "Designer".
 */
import { fallbackMessages, messageId } from "../../lib/messages";
import { DraftLine } from "../../lib/drafts";
import { contentUrl } from "../../lib/routes";
import { getJson, postJson, StreamError } from "../../lib/stream";
import type { LiveAnswer } from "../canvas/live";
import type { DesignedComposition, DesignedPart, DesignEditProps, ShownLive } from "../../types/design";

/** Why something was not saved; the work is still in the page in every case. */
export type SaveFailure =
  /** No answer, or a fault of the server: worth trying again as it is. */
  | { kind: "unreachable"; message: string }
  /** Nobody is signed in any more. */
  | { kind: "signed_out" }
  /** The page was changed since this edit began. */
  | { kind: "changed" }
  /** Another window of this person has saved a draft since: one of the two has to give way, and the person says which. */
  | { kind: "elsewhere"; /** The other one cannot be put in the place of this one here. */ unlike?: true }
  /** The server says what is wrong with it: the same again would be refused again. */
  | { kind: "refused"; message: string };

export class SaveError extends Error {
  readonly failure: SaveFailure;

  constructor(failure: SaveFailure) {
    super(failure.kind);
    this.name = "SaveError";
    this.failure = failure;
  }
}

export interface DraftSaved {
  saved_at: string;
  /** The item has a newer revision than the one the edit started from. */
  conflict: boolean;
}

export interface Published {
  /** What the next publishing starts from. */
  revision_id: string;
  published: boolean;
  saved_at: string;
}

export interface DesignBackend {
  /** Keep `value` as this person's working copy; `keep`: also when it is what the page says already (a preview shows the copy). */
  saveDraft: (value: DesignedComposition, revision: string, keep: boolean) => Promise<DraftSaved>;
  /** Save it for everyone, over revision `revision` and no other; `published` is whether visitors may see the item. */
  publish: (value: DesignedComposition, revision: string, published: boolean) => Promise<Published>;
  /** This person's draft as the server has it now, whichever window saved it. Once `seen` is called this window may save over it. */
  other: () => Promise<{ value: DesignedComposition; saved_at: string | null; seen: () => void }>;
  /** Forget this person's working copy of the design; what they changed elsewhere in the item stays. */
  discard: () => Promise<void>;
  /** Listings, menus and the like as a visitor would see them, by part id; never stored. */
  render: (parts: readonly DesignedPart[]) => Promise<LiveAnswer>;
}

function failureOf(error: unknown): SaveFailure {
  if (!(error instanceof StreamError)) {
    // `fetch` itself failed: no connection, or it was cut.
    return { kind: "unreachable", message: fallbackMessages().format(messageId("admin-design-save-unreachable")) };
  }
  // An answer that leads to the sign-in page has no status that can be read.
  if (error.status === 0 || error.status === 401) {
    return { kind: "signed_out" };
  }
  if (Object.hasOwn(error.fields, "revision_id") || error.status === 409) {
    return { kind: "changed" };
  }
  if (Object.hasOwn(error.fields, "saved_at")) {
    return { kind: "elsewhere" };
  }
  const message = Object.values(error.fields).flat()[0] ?? error.message;
  // A fault of the server, or too often (said of `working_copy`): later it may work.
  return error.status >= 500 || error.status === 429 || Object.hasOwn(error.fields, "working_copy") ? { kind: "unreachable", message } : { kind: "refused", message };
}

/** `POST`, once more when it is refused with 403: a refusal for an old token brings the new one (lib/csrf.ts). */
async function post(url: string, body: unknown): Promise<unknown> {
  try {
    return await postJson(url, body);
  } catch (error) {
    if (!(error instanceof StreamError) || error.status !== 403) {
      throw error;
    }
  }
  return postJson(url, body);
}

async function send(url: string, body: unknown): Promise<unknown> {
  try {
    return await post(url, body);
  } catch (error) {
    throw new SaveError(failureOf(error));
  }
}

function has<Key extends string>(value: unknown, ...keys: Key[]): value is Record<Key, unknown> {
  return typeof value === "object" && value !== null && keys.every((key) => key in value);
}

const unreadable = () => new SaveError({ kind: "unreachable", message: fallbackMessages().format(messageId("admin-design-save-unreadable")) });

/** The server of a running site; `savedAt` is when the draft was saved that this window was opened with. */
export function siteBackend({ entity_type, id }: DesignEditProps["item"], field: string, savedAt: string | null): DesignBackend {
  const line = new DraftLine(savedAt);
  const base = contentUrl(entity_type, id, "design");
  return {
    async saveDraft(value, revision, keep) {
      const answer = await line
        .post((body) => post(`${base}/working-copy`, body), { field, value, revision_id: revision, ...(keep ? { keep } : {}) })
        .catch((error: unknown) => {
          throw new SaveError(failureOf(error));
        });
      if (!has(answer, "saved_at", "conflict") || typeof answer.saved_at !== "string") {
        throw unreadable();
      }
      return { saved_at: answer.saved_at, conflict: answer.conflict === true };
    },
    async publish(value, revision, published) {
      const answer = await line.post((body) => send(base, body), { field, value, revision_id: revision, published }, { again: false });
      if (!has(answer, "revision_id", "published", "saved_at") || typeof answer.revision_id !== "string" || typeof answer.saved_at !== "string") {
        throw unreadable();
      }
      return { revision_id: answer.revision_id, published: answer.published === true, saved_at: answer.saved_at };
    },
    async other() {
      const answer = await getJson(`${base}/working-copy?${new URLSearchParams({ field }).toString()}`).catch((error: unknown) => {
        throw new SaveError(failureOf(error));
      });
      if (!has(answer, "value", "saved_at") || !has(answer.value, "parts") || !Array.isArray(answer.value.parts) || !(answer.saved_at === null || typeof answer.saved_at === "string")) {
        throw unreadable();
      }
      const { saved_at } = answer;
      return {
        value: answer.value as unknown as DesignedComposition,
        saved_at,
        seen: () => {
          line.saw(saved_at);
        },
      };
    },
    async discard() {
      await line.post((body) => send(`${base}/working-copy/discard`, body), { field }, { again: false });
    },
    async render(parts) {
      const answer = await send(`${base}/render`, { field, parts });
      return {
        parts: new Map(has(answer, "parts") && typeof answer.parts === "object" && answer.parts !== null ? (Object.entries(answer.parts) as [string, ShownLive][]) : []),
        later: has(answer, "later") && Array.isArray(answer.later) ? answer.later.filter((id) => typeof id === "string") : [],
        sheets: has(answer, "sheets") && Array.isArray(answer.sheets) ? answer.sheets.filter((sheet) => typeof sheet === "string") : [],
      };
    },
  };
}
