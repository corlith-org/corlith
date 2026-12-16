import { router } from "@inertiajs/react";
import { ConfirmAction } from "../../../components/Dialog";
import { Notice } from "../../../components/display";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { PageHeader } from "../../../components/PageHeader";
import { CACHES_CLEAR_URL } from "../../../lib/routes";
import type { CachesIndexProps } from "../../../types/contract";

const BACKENDS: Record<CachesIndexProps["cache"]["backend"], string> = {
  none: messageId("admin-caches-backend-none"),
  memory: messageId("admin-caches-backend-memory"),
  database: messageId("admin-caches-backend-database"),
  chain: messageId("admin-caches-backend-chain"),
};

/** What the cache is doing, and clearing every cache on every server. */
export default function CachesIndex({ cache, pages }: CachesIndexProps) {
  const t = useT();
  const pending = cache.pending_invalidations;
  return (
    <>
      <PageHeader
        title={t("admin-caches-title")}
        description={t("admin-caches-description")}
        actions={
          <ConfirmAction
            label={t("admin-caches-clear")}
            title={t("admin-caches-clear-title")}
            message={t("admin-caches-clear-message")}
            onConfirm={() => {
              router.post(CACHES_CLEAR_URL, {}, { preserveScroll: true });
            }}
          />
        }
      />
      {pending !== 0 && (
        <Notice level="warning" title={t("admin-caches-pending-title")}>
          <p>
            {pending === null ? t("admin-caches-pending-full") : t("admin-caches-pending-some", { count: pending })}
          </p>
        </Notice>
      )}
      <dl className="key-value">
        <dt>{t("admin-caches-storage")}</dt>
        <dd>{t(BACKENDS[cache.backend])}</dd>
        <dt>{t("admin-caches-public")}</dt>
        <dd>{cache.pages_enabled ? t("admin-caches-ttl", { seconds: cache.page_ttl_secs }) : t("admin-caches-not-cached")}</dd>
        <dt>{t("admin-caches-browsers")}</dt>
        <dd>
          {cache.page_http_max_age_secs === 0
            ? t("admin-caches-always-ask")
            : t("admin-caches-reuse", { seconds: cache.page_http_max_age_secs })}
        </dd>
        <dt>{t("admin-caches-hits")}</dt>
        <dd>{pages.hits}</dd>
        <dt>{t("admin-caches-misses")}</dt>
        <dd>{pages.misses}</dd>
        <dt>{t("admin-caches-bypassed")}</dt>
        <dd>{pages.bypassed}</dd>
      </dl>
    </>
  );
}
