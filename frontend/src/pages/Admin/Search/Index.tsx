import { router } from "@inertiajs/react";
import { useEffect, useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Notice } from "../../../components/display";
import { CheckboxField, Field, Fieldset } from "../../../components/Field";
import { NumberInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import type { AdminSearchProps, SearchRebuildStatus, SearchSettingsDocument, SearchStatus } from "../../../types/contract";

export const SEARCH_URL = "/admin/search";
export const SEARCH_REBUILD_URL = "/admin/search/rebuild";
export const SEARCH_STATUS_URL = "/admin/search/status";
/** Milliseconds between two status checks while a rebuild waits or runs. */
export const POLL_INTERVAL = 2000;

/** User-visible text of the page, in one place. */
export const ADMIN_SEARCH_TEXT = {
  title: messageId("admin-search-title"),
  description: messageId("admin-search-description"),
  searched: messageId("admin-search-searched"),
  fields: messageId("admin-search-fields"),
  noFields: messageId("admin-search-no-fields"),
  titleOnly: messageId("admin-search-title-only"),
  atMost: messageId("admin-search-at-most"),
  pageSize: messageId("admin-search-page-size"),
  save: messageId("admin-search-save"),
  statusTitle: messageId("admin-search-status-title"),
  index: messageId("admin-search-index"),
  never: messageId("admin-search-never"),
  rebuild: messageId("admin-search-rebuild"),
  progress: messageId("admin-search-progress"),
};

const STATE_LABELS: Record<SearchRebuildStatus["state"], string> = {
  queued: messageId("admin-search-state-queued"),
  running: messageId("admin-search-state-running"),
  done: messageId("admin-search-state-done"),
  failed: messageId("admin-search-state-failed"),
};

function active(status: SearchStatus): boolean {
  return status.rebuild?.state === "queued" || status.rebuild?.state === "running";
}

/** The status, read again every {@link POLL_INTERVAL} while a rebuild waits or runs. */
function useStatus(initial: SearchStatus): SearchStatus {
  // What a poll read, for the props it was read under (new props, after a visit, win).
  const [polled, setPolled] = useState<{ from: SearchStatus; value: SearchStatus } | null>(null);
  const status = polled !== null && polled.from === initial ? polled.value : initial;
  const polling = active(status);
  useEffect(() => {
    if (!polling) {
      return;
    }
    const timer = setInterval(() => {
      void fetch(SEARCH_STATUS_URL, { credentials: "same-origin", headers: { Accept: "application/json" } })
        .then((response) => (response.ok ? (response.json() as Promise<SearchStatus>) : null))
        .then((next) => {
          if (next !== null) {
            setPolled({ from: initial, value: next });
          }
        })
        .catch(() => undefined);
    }, POLL_INTERVAL);
    return () => {
      clearInterval(timer);
    };
  }, [polling, initial]);
  return status;
}

function StatusPanel({ status }: { status: SearchStatus }) {
  const t = useT();
  const rebuild = status.rebuild;
  return (
    <section className="card" aria-labelledby="search-status-title">
      <h2 id="search-status-title">{t(ADMIN_SEARCH_TEXT.statusTitle)}</h2>
      <p>{t(ADMIN_SEARCH_TEXT.index, { name: status.index, documents: status.documents })}</p>
      {rebuild === null ? (
        <p>{t(ADMIN_SEARCH_TEXT.never)}</p>
      ) : (
        <>
          <p role="status">
            {t("admin-search-progress-status", { state: t(STATE_LABELS[rebuild.state]), done: rebuild.done, total: rebuild.total })}
          </p>
          <progress
            aria-label={t(ADMIN_SEARCH_TEXT.progress)}
            max={Math.max(rebuild.total, 1)}
            value={rebuild.state === "done" ? Math.max(rebuild.total, 1) : rebuild.done}
          />
          {rebuild.error !== null && <p className="field__error">{rebuild.error}</p>}
        </>
      )}
      <Button
        disabled={active(status)}
        onClick={() => {
          router.post(SEARCH_REBUILD_URL, {}, { preserveScroll: true });
        }}
      >
        {t(ADMIN_SEARCH_TEXT.rebuild)}
      </Button>
    </section>
  );
}

/** The search settings: what is searched, and the index's status and rebuild. */
export default function AdminSearch({ settings, options, status }: AdminSearchProps) {
  const t = useT();
  const form = useAppForm<SearchSettingsDocument>(settings);
  const current = useStatus(status);
  const fieldsOf = (key: string): string[] => (Object.hasOwn(form.data.fields, key) ? form.data.fields[key] : undefined) ?? [];
  const setFields = (key: string, fields: string[]) => {
    form.update((previous) => {
      const others = Object.entries(previous.fields).filter(([other]) => other !== key);
      return { ...previous, fields: Object.fromEntries(fields.length === 0 ? others : [...others, [key, fields]]) };
    });
  };
  const setSearched = (key: string, searched: boolean) => {
    form.update((previous) => ({
      ...previous,
      excluded: searched ? previous.excluded.filter((other) => other !== key) : [...previous.excluded, key],
    }));
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", SEARCH_URL, { preserveScroll: true });
  };
  return (
    <>
      <PageHeader title={t(ADMIN_SEARCH_TEXT.title)} description={t(ADMIN_SEARCH_TEXT.description)} />
      <StatusPanel status={current} />
      <form className="form" aria-label={t("admin-search-settings")} onSubmit={onSubmit}>
        {options.subtypes.map((subtype) => {
          const searched = !form.data.excluded.includes(subtype.key);
          const chosen = fieldsOf(subtype.key);
          const id = `search-${subtype.key.replace(".", "-")}`;
          return (
            <Fieldset key={subtype.key} id={id} legend={subtype.label} errors={form.error(`fields.${subtype.key}`)}>
              <CheckboxField
                id={`${id}-searched`}
                label={t(ADMIN_SEARCH_TEXT.searched)}
                checked={searched}
                onCheckedChange={(on) => {
                  setSearched(subtype.key, on);
                }}
              />
              {subtype.title_only && (
                <Notice level="info">
                  <p>{t(ADMIN_SEARCH_TEXT.titleOnly)}</p>
                </Notice>
              )}
              {subtype.fields.length === 0 ? (
                <p className="field__description">{t(ADMIN_SEARCH_TEXT.noFields)}</p>
              ) : (
                <Fieldset id={`${id}-fields`} legend={t(ADMIN_SEARCH_TEXT.fields)} description={t(ADMIN_SEARCH_TEXT.atMost, { max: options.limits.max_fields })}>
                  {subtype.fields.map((field) => {
                    const on = chosen.includes(field.name);
                    return (
                      <CheckboxField
                        key={field.name}
                        id={`${id}-field-${field.name}`}
                        label={field.label}
                        checked={on}
                        disabled={!searched || (!on && chosen.length >= options.limits.max_fields)}
                        onCheckedChange={(checked) => {
                          setFields(subtype.key, checked ? [...chosen, field.name] : chosen.filter((name) => name !== field.name));
                        }}
                      />
                    );
                  })}
                </Fieldset>
              )}
            </Fieldset>
          );
        })}
        <Field id="search-page-size" label={t(ADMIN_SEARCH_TEXT.pageSize)} errors={form.error("page_size")}>
          {(control) => (
            <NumberInput
              {...control}
              integer
              min={1}
              max={options.limits.max_page_size}
              value={form.data.page_size}
              onValueChange={(size) => {
                form.set("page_size", size ?? 1);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t(ADMIN_SEARCH_TEXT.save)}
          </Button>
        </div>
      </form>
    </>
  );
}
