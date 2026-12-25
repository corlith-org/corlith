import { Link, router } from "@inertiajs/react";
import { Button } from "../../components/Button";
import { DataTable } from "../../components/DataTable";
import { Notice, PublishedBadge, Time } from "../../components/display";
import { PluginCards } from "../../components/PluginParts";
import { PageHeader } from "../../components/PageHeader";
import { PluginNews } from "../../components/PluginNews";
import { useBrowserZone } from "../../components/TimeZoneForm";
import { useT } from "../../hooks/useMessages";
import { ACCOUNT_SECURITY_URL, BACKUP_NOW_URL, contentUrl, MAIL_URL, SCHEDULED_SETTINGS_URL } from "../../lib/routes";
import type { DashboardProps, EntitySummary, FirstStep, ScheduledBackups } from "../../types/contract";

/** Asks whoever may choose the site's time zone for it: this browser's with one press, or another. */
function NoTimeZone({ settings }: { settings: string }) {
  const t = useT();
  const zone = useBrowserZone();
  return (
    <Notice level="info" title={t("admin-dashboard-zone-title")}>
      <p>{t("admin-dashboard-zone")}</p>
      <p className="form__actions">
        {zone !== "" && (
          <Button
            onClick={() => {
              router.put(SCHEDULED_SETTINGS_URL, { time_zone: zone });
            }}
          >
            {t("admin-dashboard-zone-use", { zone })}
          </Button>
        )}
        <Link href={settings}>{t("admin-dashboard-zone-choose")}</Link>
      </p>
    </Notice>
  );
}

/** What is left to do on a new site; each goes away once it is done. */
function FirstSteps({ steps }: { steps: readonly FirstStep[] }) {
  const t = useT();
  const items: Record<FirstStep, { href: string; label: string; text: string }> = {
    two_step: { href: ACCOUNT_SECURITY_URL, label: t("admin-dashboard-first-two-step"), text: t("admin-dashboard-first-two-step-text") },
    mail: { href: MAIL_URL, label: t("admin-dashboard-first-mail"), text: t("admin-dashboard-first-mail-text") },
    content: { href: contentUrl("content"), label: t("admin-dashboard-first-content"), text: t("admin-dashboard-first-content-text") },
  };
  return (
    <Notice level="info" title={t("admin-dashboard-first")}>
      <ul>
        {steps.map((step) => (
          <li key={step}>
            <Link href={items[step].href}>{items[step].label}</Link> {items[step].text}
          </li>
        ))}
      </ul>
    </Notice>
  );
}

/** The backups the site makes by itself: loud when there is none to go back to. */
function Backups({ backups, canStart }: { backups: ScheduledBackups; canStart: boolean }) {
  const t = useT();
  const titles: Record<ScheduledBackups["health"], string> = {
    waiting: t("admin-dashboard-backups-waiting"),
    good: t("admin-dashboard-backups-good"),
    failed: t("admin-dashboard-backups-failed"),
    overdue: t("admin-dashboard-backups-overdue"),
  };
  const bad = backups.health === "failed" || backups.health === "overdue";
  return (
    <Notice level={bad ? "error" : backups.note ? "warning" : "info"} title={titles[backups.health]}>
      {backups.health === "overdue" && <p>{t("admin-dashboard-backups-overdue-text")}</p>}
      {backups.error && (
        <p>
          <code>{backups.error}</code>
        </p>
      )}
      {backups.note && (
        <p>
          <code>{backups.note}</code>
        </p>
      )}
      <ul>
        <li>
          {t("admin-dashboard-backups-last")}{" "}
          {backups.last_good ? <Time value={backups.last_good} /> : t("admin-dashboard-backups-none")}
        </li>
        {backups.next && (
          <li>
            {t("admin-dashboard-backups-next")} <Time value={backups.next} />
          </li>
        )}
        <li>{t("admin-dashboard-backups-kept", { count: backups.kept })}</li>
        {!backups.encrypted && <li>{t("admin-dashboard-backups-unencrypted")}</li>}
        {backups.encrypted && backups.kept_unencrypted > 0 && <li>{t("admin-dashboard-backups-kept-unencrypted", { count: backups.kept_unencrypted })}</li>}
        {backups.running && <li>{t("admin-dashboard-backups-running")}</li>}
      </ul>
      {canStart && (
        <p className="form__actions">
          <Button
            disabled={backups.running}
            onClick={() => {
              router.post(BACKUP_NOW_URL, {}, { preserveScroll: true });
            }}
          >
            {t("admin-dashboard-backups-now")}
          </Button>
        </p>
      )}
    </Notice>
  );
}

export default function Dashboard({ stats, recent, warnings, backups, can_back_up, cards = [], plugin_news, time_zone_settings, first_steps = [] }: DashboardProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-dashboard-title")} />
      {warnings.length > 0 && (
        <Notice level="warning" title={t("admin-dashboard-warning")}>
          <ul>
            {warnings.map((warning) => (
              <li key={warning}>{warning}</li>
            ))}
          </ul>
        </Notice>
      )}
      {backups && <Backups backups={backups} canStart={can_back_up === true} />}
      {first_steps.length > 0 && <FirstSteps steps={first_steps} />}
      <PluginNews news={plugin_news} />
      {time_zone_settings && <NoTimeZone settings={time_zone_settings} />}
      <section aria-labelledby="stats-heading">
        <h2 id="stats-heading" className="visually-hidden">
          {t("admin-dashboard-glance")}
        </h2>
        <dl className="stats">
          <div className="stats__item">
            <dt>{t("admin-dashboard-content")}</dt>
            <dd>{stats.content}</dd>
          </div>
          <div className="stats__item">
            <dt>{t("admin-dashboard-users")}</dt>
            <dd>{stats.users}</dd>
          </div>
          <div className="stats__item">
            <dt>{t("admin-dashboard-plugins")}</dt>
            <dd>{stats.plugins}</dd>
          </div>
        </dl>
      </section>
      <PluginCards cards={cards} />
      <section aria-labelledby="recent-heading">
        <h2 id="recent-heading">{t("admin-dashboard-recent")}</h2>
        <DataTable<EntitySummary>
          caption={t("admin-dashboard-recent-caption")}
          rows={recent}
          rowKey={(row) => row.id}
          empty={t("admin-dashboard-empty")}
          columns={[
            {
              key: "title",
              header: t("common-title"),
              rowHeader: true,
              render: (row) => <Link href={contentUrl(row.entity_type, row.id, "edit")}>{row.title}</Link>,
            },
            { key: "subtype", header: t("common-type"), render: (row) => row.subtype },
            { key: "status", header: t("common-status"), render: (row) => <PublishedBadge published={row.published} /> },
            { key: "updated", header: t("admin-dashboard-updated"), render: (row) => <Time value={row.updated_at} /> },
          ]}
        />
      </section>
    </>
  );
}
