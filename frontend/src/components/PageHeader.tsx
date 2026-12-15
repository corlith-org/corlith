import { Head } from "@inertiajs/react";
import type { ReactNode } from "react";

export interface PageHeaderProps {
  /** The page's `<h1>`, also used as the document title. */
  title: string;
  description?: ReactNode;
  /** Primary actions (buttons, links) shown beside the title. */
  actions?: ReactNode;
}

/** Page title (document title and `<h1>`), optional description and actions. */
export function PageHeader({ title, description, actions }: PageHeaderProps) {
  return (
    <div className="page-header">
      <Head title={title} />
      <div className="page-header__text">
        <h1>{title}</h1>
        {description !== undefined && <p className="page-header__description">{description}</p>}
      </div>
      {actions !== undefined && <div className="page-header__actions">{actions}</div>}
    </div>
  );
}
