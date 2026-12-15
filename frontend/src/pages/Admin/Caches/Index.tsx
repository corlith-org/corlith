import { router } from "@inertiajs/react";
import { ConfirmAction } from "../../../components/Dialog";
import { Notice } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { CACHES_CLEAR_URL } from "../../../lib/routes";
import type { CachesIndexProps } from "../../../types/contract";

const BACKENDS: Record<CachesIndexProps["cache"]["backend"], string> = {
  none: "Nothing is cached",
  memory: "Memory of this server only",
  database: "The shared database",
  chain: "Memory in front of the shared database",
};

/** What the cache is doing, and clearing every cache on every server. */
export default function CachesIndex({ cache, pages }: CachesIndexProps) {
  const pending = cache.pending_invalidations;
  return (
    <>
      <PageHeader
        title="Caches"
        description="Pages for visitors who are not signed in are kept until the content or the permissions behind them change."
        actions={
          <ConfirmAction
            label="Clear caches"
            title="Clear every cache?"
            message="Every cached page and value is dropped on every server. The site is slower until the caches fill again."
            onConfirm={() => {
              router.post(CACHES_CLEAR_URL, {}, { preserveScroll: true });
            }}
          />
        }
      />
      {pending !== 0 && (
        <Notice level="warning" title="Cache invalidations are waiting">
          <p>
            {pending === null ? "A full invalidation" : `${pending} invalidation(s)`} failed and will be retried. Until then
            nothing is served from the cache.
          </p>
        </Notice>
      )}
      <dl className="key-value">
        <dt>Storage</dt>
        <dd>{BACKENDS[cache.backend]}</dd>
        <dt>Public pages</dt>
        <dd>{cache.pages_enabled ? `Cached for up to ${cache.page_ttl_secs} seconds` : "Not cached"}</dd>
        <dt>Browsers and proxies</dt>
        <dd>
          {cache.page_http_max_age_secs === 0
            ? "Always ask this server again"
            : `May reuse a page for ${cache.page_http_max_age_secs} seconds (private)`}
        </dd>
        <dt>Pages served from the cache</dt>
        <dd>{pages.hits}</dd>
        <dt>Pages rendered and cached</dt>
        <dd>{pages.misses}</dd>
        <dt>Pages rendered without the cache</dt>
        <dd>{pages.bypassed}</dd>
      </dl>
    </>
  );
}
