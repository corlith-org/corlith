/** Kept sections and pages as a file: one JSON file holds one or many, to be taken to another site. */
import { isObject } from "../compile/table";
import type { NewOwn } from "./backend";

/** Most in one file. */
export const MOST_IN_FILE = 100;
/** Largest file that is read. */
export const MOST_BYTES = 20 * 1024 * 1024;

export function written(site: string, starters: readonly NewOwn[]): string {
  return JSON.stringify({ corlith: "starters", version: 1, site, starters });
}

/** A name for the file that every system takes. */
export function fileName(names: readonly string[]): string {
  const [only] = names;
  const words = names.length === 1 && only !== undefined ? only.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 60) : "";
  return `${words === "" ? "sections" : words}.corlith.json`;
}

export interface Read {
  site: unknown;
  starters: NewOwn[];
  /** Entries that are none, or too many. */
  skipped: number;
}

/** What `text` holds: such a file, or parts as the designer copies them, which get `name`. `null` when it is neither. */
export function read(text: string, name: string): Read | "newer" | null {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return null;
  }
  if (!isObject(value)) {
    return null;
  }
  if (value.corlith !== "starters" && value.corlith !== "parts") {
    return null;
  }
  if (value.version !== 1) {
    return "newer";
  }
  if (value.corlith === "parts") {
    return { site: value.site, starters: [{ for: isObject(value.page) ? "page" : "section", name, category: "", value }], skipped: 0 };
  }
  const all: unknown[] = Array.isArray(value.starters) ? value.starters : [];
  const starters = all.slice(0, MOST_IN_FILE).flatMap((one): NewOwn[] => {
    if (!isObject(one) || (one.for !== "section" && one.for !== "page") || typeof one.name !== "string") {
      return [];
    }
    return [{ for: one.for, name: one.name, category: typeof one.category === "string" ? one.category : "", value: one.value }];
  });
  return { site: value.site, starters, skipped: all.length - starters.length };
}

/** Give the browser `text` as a file to keep. */
export function download(name: string, text: string): void {
  const url = URL.createObjectURL(new Blob([text], { type: "application/json" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => { URL.revokeObjectURL(url); }, 10_000);
}
