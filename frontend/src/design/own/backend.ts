/**
 * What the site keeps for its designers (`crates/corlith-admin/src/design_starters.rs`): sections,
 * whole pages, and the look new parts of a kind start with. Refusals come as words.
 */
import { fallbackMessages, messageId } from "../../lib/messages";
import { getJson, postJson, StreamError } from "../../lib/stream";
import type { FileView } from "../../types/contract";
import type { CopiedParts } from "../clipboard/parts";

export const OWN_URL = "/admin/design/starters";

export type OwnUse = "section" | "page" | "default";

export interface Own {
  id: string;
  for: OwnUse;
  name: string;
  category: string;
  saved_at: string;
}

export interface OwnHeld {
  about: Own;
  value: CopiedParts;
  files: Record<string, FileView>;
}

export interface NewOwn {
  for: OwnUse;
  name: string;
  category: string;
  value: unknown;
}

export interface OwnBackend {
  list: () => Promise<Own[]>;
  one: (id: string) => Promise<OwnHeld>;
  keep: (own: NewOwn) => Promise<Own>;
  rename: (id: string, name: string, category: string) => Promise<Own>;
  remove: (id: string) => Promise<void>;
}

/** Why something was refused, in words. */
export function whyNot(error: unknown): string {
  const say = (id: string) => fallbackMessages().format(id);
  if (!(error instanceof StreamError)) {
    return say(messageId("admin-design-save-unreachable"));
  }
  if (error.status === 0 || error.status === 401) {
    return say(messageId("admin-design-signed-out"));
  }
  return Object.values(error.fields).flat()[0] ?? error.message;
}

const at = (id: string, more = "") => `${OWN_URL}/${encodeURIComponent(id)}${more}`;

export const ownBackend: OwnBackend = {
  list: async () => ((await getJson(OWN_URL)) as { starters: Own[] }).starters,
  one: async (id) => (await getJson(at(id))) as OwnHeld,
  keep: async (own) => (await postJson(OWN_URL, own)) as Own,
  rename: async (id, name, category) => (await postJson(at(id), { name, category })) as Own,
  remove: async (id) => {
    await postJson(at(id, "/delete"), {});
  },
};
