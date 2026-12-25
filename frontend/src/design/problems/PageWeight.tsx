/** How much of what a page may hold this one takes, and what its files weigh. */
import { useT } from "../../hooks/useMessages";
import { knownFile } from "../library/pages";
import { MOST_PARTS } from "../store/commands";
import { useDesign, useDesignStore } from "../store/hooks";

/** Largest value of a designed field, as JSON (`crates/corlith-composition/src/settings.rs`). */
export const MOST_PAGE_BYTES = 768 * 1024;
const ID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;
const kilobytes = (bytes: number) => Math.ceil(bytes / 1024);

export function PageWeight() {
  const t = useT();
  const store = useDesignStore();
  const parts = useDesign((state) => state.doc.nodes.size);
  // Drawn again after every change.
  useDesign((state) => state.version);
  const text = JSON.stringify(store.value());
  const files = [...new Set(text.match(ID) ?? [])].flatMap((id) => knownFile(id) ?? []);
  return (
    <div className="design-panel__note">
      <p>{t("admin-design-weight", { parts, most: MOST_PARTS, size: kilobytes(new TextEncoder().encode(text).length), limit: kilobytes(MOST_PAGE_BYTES) })}</p>
      {files.length > 0 && <p>{t("admin-design-weight-files", { count: files.length, size: kilobytes(files.reduce((sum, { size }) => sum + size, 0)) })}</p>}
    </div>
  );
}
