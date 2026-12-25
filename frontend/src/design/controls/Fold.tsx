/** A group of settings that is closed until it is wanted, and stays as it was left. */
import { useId, useState, type ReactNode } from "react";

/** The groups that are open, by name; kept by the panel, so another part shows the same ones. */
export type Folds = Set<string>;

export function Fold({ name, title, note, folds, children, small = false }: { name: string; title: string; note?: string; folds: Folds; children: () => ReactNode; small?: boolean }) {
  const [open, setOpen] = useState(() => folds.has(name));
  const id = useId();
  const button = (
    <button
      type="button"
      aria-expanded={open}
      aria-controls={open ? id : undefined}
      onClick={() => {
        if (open) {
          folds.delete(name);
        } else {
          folds.add(name);
        }
        setOpen(!open);
      }}
    >
      <svg className="design-icon design-chevron" viewBox="0 0 20 20" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
        <path d="m6 8 4 4 4-4" />
      </svg>
      <span>{title}</span>
      {note !== undefined && <span className="design-fold__note">{note}</span>}
    </button>
  );
  return (
    <section className={small ? "design-fold design-fold--small" : "design-fold"} data-fold={name}>
      {small ? button : <h3>{button}</h3>}
      {open && (
        <div id={id} className="design-fold__body">
          {children()}
        </div>
      )}
    </section>
  );
}
