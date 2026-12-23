import { useId } from "react";
import { cx } from "../../lib/cx";
import { errorList } from "../../lib/errors";
import { useShared } from "../../hooks/useShared";
import { Button } from "../Button";
import { Notice } from "../display";
import { fieldSpecs, ownValues, starting, type Earlier, type FieldSpec } from "./answers";
import { ANSWER_FIELD, ChallengeField } from "./ChallengeField";
import { useDocument, useWord } from "./context";
import { maskPattern } from "./fields";
import { sendThroughApp } from "./send";
import { isRecord, number, records, submission, text, type Untrusted } from "./values";

const TYPES: Readonly<Record<string, string>> = { number: "number", email: "email", url: "url", date: "date", time: "time", datetime: "datetime-local" };

/** One cell: named by its row and its column, with what is wrong with it below. */
function Cell({ field, name, label, value, errors }: { field: FieldSpec; name: string; label: string; value: string; errors: string[] }) {
  const id = useId();
  const shared = {
    name,
    "aria-label": label,
    "aria-invalid": errors.length > 0 ? true : undefined,
    "aria-describedby": errors.length > 0 ? id : undefined,
  } as const;
  const { input } = field;
  let control;
  if (field.kind === "checkbox") {
    control = <input {...shared} type="checkbox" value="true" defaultChecked={value === "true"} />;
  } else if (field.kind === "select") {
    control = (
      <select {...shared} className="input" required={field.required} defaultValue={value}>
        {!field.required && <option value="" />}
        {field.options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    );
  } else {
    const mask = field.kind === "masked" ? text(input.mask) : "";
    control = (
      <input
        {...shared}
        className="input"
        type={TYPES[field.kind] ?? "text"}
        required={field.required}
        autoComplete="off"
        placeholder={mask || field.placeholder || undefined}
        pattern={field.kind === "colour" ? "#[0-9a-f]{6}" : mask === "" ? undefined : maskPattern(mask)}
        min={field.kind === "number" ? number(input.min) : text(input.min) || undefined}
        max={field.kind === "number" ? number(input.max) : text(input.max) || undefined}
        step={field.kind === "number" ? (field.step ?? "any") : undefined}
        maxLength={number(input.max_length)}
        defaultValue={value}
      />
    );
  }
  return (
    <>
      {control}
      {errors.length > 0 && (
        <span id={id} className="field__errors">
          {errors.join(" ")}
        </span>
      )}
    </>
  );
}

/** A table to type in, saved together: one form, which needs no scripts. */
export function GridView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { pluginId, admin, inPlace } = useDocument();
  const { errors: all, old } = useShared();
  const id = useId();
  const action = submission(pluginId, node.action, false);
  if (action === null) {
    return <Notice level="warning">{word("form-blocked")}</Notice>;
  }
  const columns = fieldSpecs(node.columns);
  const rows = records(node.rows);
  const sentKey = isRecord(old) ? old._form : undefined;
  const mine = typeof sentKey === "string" && sentKey === node.key;
  const earlier: Earlier = mine && isRecord(old) ? old : null;
  const errors = mine ? all : {};
  const formErrors = errorList(errors, "form");
  if (rows.length === 0) {
    return <p className="empty-state">{word("no-rows")}</p>;
  }
  return (
    <form
      className={cx("ui-form ui-grid", node.cards === true && "ui-grid--cards")}
      action={action}
      method="post"
      onSubmit={
        admin && inPlace !== true
          ? (event) => {
              sendThroughApp(event, action, false);
            }
          : undefined
      }
    >
      <input type="hidden" name="_ticket" value={text(node.ticket)} />
      {Object.keys(errors).length > 0 && <Notice level="error">{formErrors.length > 0 ? formErrors.join(" ") : word("grid-problem")}</Notice>}
      {/* A wide table scrolls, which the keyboard must be able to do too. */}
      {/* eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex */}
      <div className="table-wrap" tabIndex={0} role="group" aria-label={word("table")}>
        <table className="table">
          <caption className="visually-hidden">{word("table")}</caption>
          <thead>
            <tr>
              <th scope="col">
                <span className="visually-hidden">{word("grid-row")}</span>
              </th>
              {columns.map((column) => (
                <th key={column.name} scope="col">
                  {column.label}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => {
              const id = text(row.id);
              const values = isRecord(row.values) ? row.values : {};
              return (
                <tr key={id}>
                  <th scope="row">{text(row.label)}</th>
                  {columns.map((column) => {
                    const name = `${id}.${column.name}`;
                    const own = Object.hasOwn(values, column.name) ? [text(values[column.name])] : ownValues(column);
                    return (
                      <td key={column.name}>
                        <span className="ui-grid__name" aria-hidden="true">
                          {column.label}
                        </span>
                        <Cell
                          field={column}
                          name={name}
                          label={`${text(row.label)}: ${column.label}`}
                          value={starting(earlier, name, own)[0] ?? ""}
                          errors={errorList(errors, name)}
                        />
                      </td>
                    );
                  })}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {isRecord(node.challenge) && <ChallengeField challenge={node.challenge} id={id} errors={errorList(errors, ANSWER_FIELD)} />}
      <div className="form__actions">
        <Button type="submit" variant="primary">
          {text(node.submit_label) || word("submit")}
        </Button>
      </div>
    </form>
  );
}
