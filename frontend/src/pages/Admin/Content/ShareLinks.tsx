import { Link, router } from "@inertiajs/react";
import { useId, useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Notice, Time, useClock } from "../../../components/display";
import { Field } from "../../../components/Field";
import { NumberInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useMessages, useT } from "../../../hooks/useMessages";
import { formatDateTime } from "../../../lib/format";
import type { ShareLink, ShareLinksProps } from "../../../types/contract";

/** The link just made: its address is shown this once, with a way to copy it. */
function CreatedLink({ address, until }: NonNullable<ShareLinksProps["created"]>) {
  const t = useT();
  const id = useId();
  const [said, setSaid] = useState("");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(address);
      setSaid(t("admin-content-share-copied"));
    } catch {
      // No clipboard (a page without https), or the browser refused it.
      setSaid(t("admin-content-share-copy-failed"));
    }
  };
  return (
    <Notice level="success" title={t("admin-content-share-made")}>
      <p>
        {t("admin-content-share-once")} {t("admin-content-share-until")}: <Time value={until} />
      </p>
      <div className="ui-copy">
        <label htmlFor={id} className="field__label">
          {t("admin-content-share-address")}
        </label>
        <div className="ui-copy__row">
          <input
            id={id}
            className="input input--code"
            readOnly
            value={address}
            onFocus={(event) => {
              event.target.select();
            }}
          />
          <Button
            onClick={() => {
              setSaid("");
              void copy();
            }}
          >
            {t("admin-content-share-copy")}
          </Button>
        </div>
        <p role="status" className="field__description">
          {said}
        </p>
      </div>
    </Notice>
  );
}

function MakeForm({ url, lifetime }: Pick<ShareLinksProps, "url" | "lifetime">) {
  const t = useT();
  const form = useAppForm<{ days: number | null }>({ days: lifetime.default_days });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", url);
  };
  return (
    <form className="form" aria-label={t("admin-content-share-make")} onSubmit={onSubmit}>
      <Field
        id="share-days"
        label={t("admin-content-share-days")}
        description={t("admin-content-share-days-description", { max: lifetime.max_days })}
        errors={[...form.error("days"), ...form.error("item")]}
        required
      >
        {(control) => (
          <NumberInput
            {...control}
            integer
            min={1}
            max={lifetime.max_days}
            value={form.data.days}
            onValueChange={(days) => {
              form.set("days", days);
            }}
          />
        )}
      </Field>
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("admin-content-share-make")}
        </Button>
      </div>
    </form>
  );
}

/** The links that share a preview of one item: make one, see who made which, withdraw them. */
export default function ShareLinks({ item, url, links, shareable, lifetime, created }: ShareLinksProps) {
  const t = useT();
  const clock = useClock();
  const { lang } = useMessages();
  const maker = (link: ShareLink) => {
    const name = link.made_by ?? "—";
    return link.by_token ? t("admin-content-share-by-token", { name }) : name;
  };
  return (
    <>
      <PageHeader
        title={t("admin-content-share-title", { title: item.title })}
        description={t("admin-content-share-description")}
        actions={<Link href={item.edit_url}>{t("admin-content-share-back")}</Link>}
      />
      {created !== null && <CreatedLink key={created.address} {...created} />}
      {shareable ? <MakeForm url={url} lifetime={lifetime} /> : <p>{t("admin-content-share-public")}</p>}
      <h2>{t("admin-content-share-links")}</h2>
      <DataTable
        caption={t("admin-content-share-links")}
        rows={links}
        rowKey={(link) => link.id}
        empty={t("admin-content-share-none")}
        columns={[
          { key: "by", header: t("admin-content-share-by"), rowHeader: true, render: maker },
          { key: "made", header: t("admin-content-share-made-at"), render: (link) => <Time value={link.made_at} /> },
          { key: "until", header: t("admin-content-share-until"), render: (link) => <Time value={link.until} /> },
          {
            key: "opened",
            header: t("admin-content-share-opened"),
            render: (link) => (link.first_opened_at === null ? t("admin-content-share-not-opened") : <Time value={link.first_opened_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (link) => (
              <ConfirmAction
                label={t("admin-content-share-withdraw")}
                ariaLabel={t("admin-content-share-withdraw-label", { name: maker(link), made: formatDateTime(link.made_at, lang, clock) })}
                title={t("admin-content-share-withdraw-title")}
                message={t("admin-content-share-withdraw-message")}
                onConfirm={() => {
                  router.delete(`${url}/${encodeURIComponent(link.id)}`, { preserveScroll: true });
                }}
              />
            ),
          },
        ]}
      />
      {links.length > 1 && (
        <ConfirmAction
          label={t("admin-content-share-withdraw-all")}
          title={t("admin-content-share-withdraw-all-title")}
          message={t("admin-content-share-withdraw-all-message")}
          onConfirm={() => {
            router.delete(url, { preserveScroll: true });
          }}
        />
      )}
    </>
  );
}
