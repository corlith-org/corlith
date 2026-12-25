/** Where a name of the site is used on the page being designed; other pages are not known here. */
import type { DesignDocument } from "../store/document";

type Named = "colour" | "size" | "radius" | "type" | "shared" | "device";

/** How many parts of the page (and the page itself) use the name. */
export function usesOf(doc: Pick<DesignDocument, "entries" | "page">, what: Named, name: string): number {
  const quoted = JSON.stringify(name);
  const has = (entry: unknown): boolean => {
    const text = JSON.stringify(entry);
    switch (what) {
      case "colour":
        return text.includes(`"site":${quoted}`);
      case "size":
      case "radius":
        return text.includes(`"size":${quoted}`);
      case "type":
        return text.includes(`"type":${quoted}`);
      case "shared":
        return (entry as { shared?: readonly string[] }).shared?.includes(name) === true;
      case "device":
        return text.includes(`${quoted}:`);
    }
  };
  return [...doc.entries.values(), ...(doc.page === undefined ? [] : [doc.page])].filter(has).length;
}
