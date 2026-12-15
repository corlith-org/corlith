import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { SCHEDULED_SETTINGS_URL } from "../../../lib/routes";
import type { ScheduledProps } from "../../../types/contract";

/** The pending scheduled changes of the items the user may view, soonest first. */
export default function Scheduled({ items, time_zone, can_administer }: ScheduledProps) {
  const form = useAppForm({ time_zone });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", SCHEDULED_SETTINGS_URL);
  };
  return (
    <>
      <PageHeader title="Scheduled" description={`Changes waiting for their time, shown in the site's time zone (${time_zone}).`} />
      {items.length === 0 ? (
        <p>Nothing is scheduled.</p>
      ) : (
        <table className="table">
          <caption className="visually-hidden">Scheduled changes</caption>
          <thead>
            <tr>
              <th scope="col">When ({time_zone})</th>
              <th scope="col">Item</th>
              <th scope="col">Change</th>
              <th scope="col">Scheduled by</th>
            </tr>
          </thead>
          <tbody>
            {items.map((item) => (
              <tr key={item.id}>
                <td>
                  <time dateTime={item.run_at}>{item.local.replace("T", " ")}</time>
                </td>
                <td>
                  <Link href={item.edit_url}>{item.title}</Link>
                </td>
                <td>{item.action === "publish" ? "Publish" : "Unpublish"}</td>
                <td>{item.scheduled_by ?? "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {can_administer && (
        <form className="form" onSubmit={onSubmit}>
          <Field id="time_zone" label="Site time zone" description="An IANA zone name, such as Europe/Berlin or America/New_York." errors={form.error("time_zone")}>
            {(control) => (
              <TextInput
                {...control}
                value={form.data.time_zone}
                onValueChange={(value) => {
                  form.set("time_zone", value);
                }}
              />
            )}
          </Field>
          <div className="form__actions">
            <Button type="submit" disabled={form.processing}>
              Save time zone
            </Button>
          </div>
        </form>
      )}
    </>
  );
}
