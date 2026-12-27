/**
 * The saved versions of the item, in one place, so that the server's side can be connected or
 * replaced in a test. It expects of the server (docs/PAGES.md, "Designer"):
 *
 * - `GET /admin/content/{type}/{id}/design/revisions?field=<field>` answers
 *   `{ revisions: SavedVersion[] }`, the newest first, only those the person may see;
 * - `GET /admin/content/{type}/{id}/design/revisions/{revision}?field=<field>` answers
 *   `{ value, followed }`: the field as that revision has it, brought to the present version of
 *   the design, and the original's design when the value follows it (`null` otherwise).
 *
 * Both answer 404 for what the person may not see, as for what is not there.
 */
import { contentUrl } from "../../lib/routes";
import { openDocument } from "../store/document";
import { KIND_NAMES } from "../store/words";
import type { DesignedComposition, DesignEditProps, OwnDesign } from "../../types/design";

export interface SavedVersion {
  id: string;
  created_at: string;
  /** Who saved it; `null` when that is not known (any more). */
  author: string | null;
  message: string;
  /** What visitors see now. */
  current: boolean;
  /** The version waiting behind the live one (review stages). */
  pending: boolean;
}

export interface VersionContent {
  value: DesignedComposition;
  followed: OwnDesign | null;
}

/** Why a version cannot be shown. */
export class VersionError extends Error {
  /**
   * `missing`: the server has no such address or version for this person. `newer`: made by a
   * designer that knows more than this one. `unreadable`: what came is no page.
   */
  readonly reason: "missing" | "signed_out" | "unreachable" | "newer" | "unreadable";

  constructor(reason: VersionError["reason"]) {
    super(reason);
    this.name = "VersionError";
    this.reason = reason;
  }
}

export interface VersionSource {
  list: (signal?: AbortSignal) => Promise<SavedVersion[]>;
  read: (id: string, signal?: AbortSignal) => Promise<VersionContent>;
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Whether a design is of a version this designer does not know; to draw it would leave out what it has. */
const isNewer = (design: unknown) => isObject(design) && design.version !== 1;

/** The answer as a version that can be drawn, compared and brought back; a page never opens on half of one. */
export function readVersion({ value, followed }: Record<string, unknown>): VersionContent {
  if (!isObject(value) || !Array.isArray(value.parts)) {
    throw new VersionError("unreadable");
  }
  if (isNewer(value.design) || isNewer(followed)) {
    throw new VersionError("newer");
  }
  const content = { value: value as unknown as DesignedComposition, followed: isObject(followed) ? (followed as unknown as OwnDesign) : null };
  let kinds: string[];
  try {
    kinds = [...openDocument(content.value, content.followed).nodes.values()].map(({ part }) => part.kind);
  } catch {
    throw new VersionError("unreadable");
  }
  if (!kinds.every((kind) => Object.hasOwn(KIND_NAMES, kind))) {
    throw new VersionError("newer");
  }
  return content;
}

async function get(url: string, signal?: AbortSignal): Promise<Record<string, unknown>> {
  let response: Response;
  try {
    // A redirect leads to the sign-in page, which is no answer.
    response = await fetch(url, { credentials: "same-origin", redirect: "manual", headers: { Accept: "application/json" }, signal });
  } catch {
    throw new VersionError("unreachable");
  }
  if (response.type === "opaqueredirect" || response.status === 401) {
    throw new VersionError("signed_out");
  }
  if (response.status === 404 || response.status === 403) {
    throw new VersionError("missing");
  }
  const body: unknown = response.ok ? await response.json().catch(() => null) : null;
  if (!isObject(body)) {
    throw new VersionError("unreachable");
  }
  return body;
}

export function siteVersions({ entity_type, id }: DesignEditProps["item"], field: string): VersionSource {
  const query = `?${new URLSearchParams({ field }).toString()}`;
  return {
    async list(signal) {
      const { revisions } = await get(contentUrl(entity_type, id, "design", "revisions") + query, signal);
      if (!Array.isArray(revisions)) {
        throw new VersionError("unreachable");
      }
      return (revisions as unknown[]).flatMap((one): SavedVersion[] =>
        isObject(one) && typeof one.id === "string" && typeof one.created_at === "string"
          ? [{ id: one.id, created_at: one.created_at, author: typeof one.author === "string" ? one.author : null, message: typeof one.message === "string" ? one.message : "", current: one.current === true, pending: one.pending === true }]
          : [],
      );
    },
    async read(revision, signal) {
      return readVersion(await get(contentUrl(entity_type, id, "design", "revisions", revision) + query, signal));
    },
  };
}
