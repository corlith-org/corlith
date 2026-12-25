import { Link, router } from "@inertiajs/react";
import { Button } from "../../components/Button";
import { DataTable } from "../../components/DataTable";
import { Notice, PublishedBadge, Time } from "../../components/display";
import { CheckboxField } from "../../components/Field";
import { PluginCards } from "../../components/PluginParts";
import { PageHeader } from "../../components/PageHeader";
import { PluginNews } from "../../components/PluginNews";
import { useBrowserZone } from "../../components/TimeZoneForm";
import { useT } from "../../hooks/useMessages";
import { formatBytes } from "../../lib/format";
import { messageId } from "../../lib/messages";
import { ACCOUNT_SECURITY_URL, BACKUP_NOTICES_URL, BACKUP_NOW_URL, contentUrl, MAIL_URL, SCHEDULED_SETTINGS_URL } from "../../lib/routes";
import type { BackupRecord, DashboardProps, EntitySummary, FirstStep, ScheduledBackups } from "../../types/contract";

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

const BACKUP_STATE = {
  running: messageId("admin-dashboard-backups-state-running"),
  kept: messageId("admin-dashboard-backups-state-kept"),
  failed: messageId("admin-dashboard-backups-state-failed"),
  stopped: messageId("admin-dashboard-backups-state-stopped"),
  deleted: messageId("admin-dashboard-backups-state-deleted"),
  missing: messageId("admin-dashboard-backups-state-missing"),
  changed: messageId("admin-dashboard-backups-state-changed"),
} as const;

/** What became of the newest runs. */
function BackupRecords({ records }: { records: readonly BackupRecord[] }) {
  const t = useT();
  return (
    <section aria-labelledby="backup-records-heading">
      <h2 id="backup-records-heading">{t("admin-dashboard-backups-records")}</h2>
      <DataTable<BackupRecord>
        caption={t("admin-dashboard-backups-records-caption")}
        rows={[...records]}
        rowKey={(row) => `${row.started_at} ${row.place} ${row.state}`}
        empty={t("admin-dashboard-backups-none")}
        columns={[
          { key: "started", header: t("admin-dashboard-backups-started"), rowHeader: true, render: (row) => <Time value={row.started_at} /> },
          { key: "state", header: t("admin-dashboard-backups-state"), render: (row) => t(BACKUP_STATE[row.state]) },
          { key: "size", header: t("admin-dashboard-backups-size"), render: (row) => (row.bytes === null ? "" : formatBytes(row.bytes, t)) },
          { key: "encryption", header: t("admin-dashboard-backups-encryption"), render: (row) => t(row.encrypted ? "admin-dashboard-backups-encrypted" : "admin-dashboard-backups-not-encrypted") },
          { key: "origin", header: t("admin-dashboard-backups-origin"), render: (row) => t(row.asked ? "admin-dashboard-backups-origin-asked" : "admin-dashboard-backups-origin-scheduled") },
          { key: "place", header: t("admin-dashboard-backups-place"), render: (row) => <code>{row.place}</code> },
          { key: "problem", header: t("admin-dashboard-backups-problem"), render: (row) => row.error !== null && <code>{row.error}</code> },
        ]}
      />
    </section>
  );
}

/** Whether to be mailed when one fails: one's own choice. */
function BackupMail({ mail }: { mail: { wanted: boolean; to_all: boolean } }) {
  const t = useT();
  return (
    <>
      {mail.to_all && (
        <Notice level="info">
          <p>{t("admin-dashboard-backups-to-all")}</p>
        </Notice>
      )}
      <CheckboxField
        id="backup-mail"
        label={t("admin-dashboard-backups-mail")}
        description={t("admin-dashboard-backups-mail-description")}
        checked={mail.wanted}
        onCheckedChange={(wanted) => {
          router.put(BACKUP_NOTICES_URL, { wanted }, { preserveScroll: true });
        }}
      />
    </>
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

export default function Dashboard({ stats, recent, warnings, backups, can_back_up, backup_records = [], backup_mail, cards = [], plugin_news, time_zone_settings, first_steps = [] }: DashboardProps) {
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
      {backup_mail && <BackupMail mail={backup_mail} />}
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
      {backup_records.length > 0 && <BackupRecords records={backup_records} />}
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
