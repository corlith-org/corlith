/**
 * The files, menus, listings, sets of terms and fields there are to choose from. The designer is
 * not sent them, and they have no addresses of their own: they are read from the admin's pages,
 * with the request the admin makes when one of its pages is brought up to date. So the server
 * decides what each person sees, as it does on those pages. This is the one place that asks.
 */
import type { FileView, Paginated, UploadRules } from "../../types/contract";
import type { DesignEditProps } from "../../types/design";

/** `refused`: this person may not see the page. `failed`: anything else that went wrong. */
export type Answer<T> = { found: T } | { missing: "refused" | "failed" };

/** What the server needs to know of the page that asks: its version, as the admin sends it. */
export interface Asker {
  version: string | null;
  item: Pick<DesignEditProps["item"], "entity_type" | "subtype">;
}

async function propOf(asker: Asker, component: string, url: string, prop: string): Promise<Answer<unknown>> {
  try {
    const response = await fetch(url, {
      credentials: "same-origin",
      headers: { Accept: "text/html, application/xhtml+xml", "X-Requested-With": "XMLHttpRequest", "X-Inertia": "true", "X-Inertia-Version": asker.version ?? "", "X-Inertia-Partial-Component": component, "X-Inertia-Partial-Data": prop },
    });
    if (response.status === 403) {
      return { missing: "refused" };
    }
    if (!response.ok) {
      return { missing: "failed" };
    }
    // Another page than the one asked for: signed out, or sent elsewhere.
    const page = (await response.json()) as { component?: unknown; props?: Record<string, unknown> };
    const value = page.component === component ? page.props?.[prop] : undefined;
    return value === undefined || value === null ? { missing: "failed" } : { found: value };
  } catch {
    return { missing: "failed" };
  }
}

const watchers = new Set<(files: readonly FileView[]) => void>();
/** `watcher` is told of all files seen from now on, before any of them can be chosen. */
export function onFilesSeen(watcher: (files: readonly FileView[]) => void): () => void {
  watchers.add(watcher);
  return () => {
    watchers.delete(watcher);
  };
}
/** Files that were seen here, by id: a file on the page has no name otherwise. */
const seen = new Map<string, FileView>();
export const knownFile = (id: string): FileView | undefined => seen.get(id);
export function remember(files: readonly FileView[]): void {
  for (const file of files) {
    seen.set(file.id, file);
  }
  watchers.forEach((watcher) => {
    watcher(files);
  });
}

/** One page of the media library, the newest files first; `next` is where the one after it begins. */
export async function filesFrom(asker: Asker, offset: number): Promise<Answer<{ files: FileView[]; next: number | null }>> {
  const answer = await propOf(asker, "Admin/Media/Index", `/admin/media?offset=${offset}`, "files");
  if ("missing" in answer) {
    return answer;
  }
  const { items, total, limit } = answer.found as Paginated<FileView>;
  remember(items);
  const next = offset + limit;
  return { found: { files: items, next: items.length > 0 && next < total ? next : null } };
}

/** What may be brought in, as the page of the library says it. */
export async function uploadRules(asker: Asker): Promise<UploadRules | null> {
  const answer = await propOf(asker, "Admin/Media/Index", "/admin/media?offset=0", "upload");
  return "found" in answer ? (answer.found as UploadRules) : null;
}

/** Something chosen by name. */
export interface Named {
  name: string;
  label: string;
}
export type NamedKind = "listings" | "menus" | "terms" | "fields";

export async function namesOf(asker: Asker, kind: NamedKind): Promise<Answer<Named[]>> {
  const { entity_type: type, subtype } = asker.item;
  const [component, url, prop] = {
    listings: ["Admin/Listings/Index", "/admin/listings", "listings"],
    menus: ["Admin/Menus/Index", "/admin/menus", "menus"],
    terms: ["Admin/Terms/Index", "/admin/terms", "term_sets"],
    fields: ["Admin/Structure/Form", `/admin/structure/${encodeURIComponent(type)}/${encodeURIComponent(subtype)}/edit`, "subtype"],
  }[kind] as [string, string, string];
  const answer = await propOf(asker, component, url, prop);
  if ("missing" in answer) {
    return answer;
  }
  const list = kind === "fields" ? (answer.found as { fields: Named[] }).fields : (answer.found as Named[]);
  return { found: list.map(({ name, label }) => ({ name, label })) };
}

