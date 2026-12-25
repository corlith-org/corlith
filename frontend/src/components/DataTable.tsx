import type { ReactNode } from "react";
import { cx } from "../lib/cx";
import { AS, FOLDS_FROM } from "../lib/table";
import { TableWrap } from "./TableWrap";

export interface Column<T> {
  key: string;
  header: ReactNode;
  render: (row: T) => ReactNode;
  /** Render this column's cells as row headers (`<th scope="row">`). */
  rowHeader?: boolean;
  className?: string;
}

/** The heading a cell carries when its row is folded (see `.table--folds`): plain text only. */
const labelOf = (header: ReactNode): string | undefined => (typeof header === "string" && header !== "" ? header : undefined);

export interface DataTableProps<T> {
  /** Accessible name of the table (visually hidden). */
  caption: string;
  columns: readonly Column<T>[];
  rows: readonly T[];
  rowKey: (row: T) => string;
  /** Shown instead of the table when there are no rows. */
  empty: ReactNode;
}

export function DataTable<T>({ caption, columns, rows, rowKey, empty }: DataTableProps<T>) {
  if (rows.length === 0) {
    return <p className="empty-state">{empty}</p>;
  }
  return (
    <TableWrap name={caption}>
      <table className={columns.length >= FOLDS_FROM ? "table table--folds" : "table"} {...AS.table}>
        <caption className="visually-hidden">{caption}</caption>
        <thead {...AS.group}>
          <tr {...AS.row}>
            {columns.map((column) => (
              <th key={column.key} scope="col" {...AS.heading} className={column.className}>
                {column.header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody {...AS.group}>
          {rows.map((row) => (
            <tr key={rowKey(row)} {...AS.row}>
              {columns.map((column) =>
                column.rowHeader ? (
                  <th key={column.key} scope="row" {...AS.name} className={cx("table__name", column.className)}>
                    {column.render(row)}
                  </th>
                ) : (
                  <td key={column.key} {...AS.cell} data-label={labelOf(column.header)} className={column.className}>
                    {column.render(row)}
                  </td>
                ),
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </TableWrap>
  );
}
