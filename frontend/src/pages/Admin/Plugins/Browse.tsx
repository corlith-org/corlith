import { Link, router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { BrowseStateBadge, LookButton, PluginEmblem, ShelfNotices } from "../../../components/BrowseParts";
import { Button, ButtonLink } from "../../../components/Button";
import { Badge, Notice, useClock } from "../../../components/display";
import { LedgerKeyNotice } from "../../../components/LedgerKeyNotice";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { useMessages, useT } from "../../../hooks/useMessages";
import { BROWSE_URL, browseUrl } from "../../../lib/browse";
import { formatDateTime, formatDate } from "../../../lib/format";
import { messageId } from "../../../lib/messages";
import { pluginAdminUrl } from "../../../lib/routes";
import type { BrowseCard, BrowseProps, BrowseShelf } from "../../../types/browse";

const SORTS = [
  ["best", messageId("browse-sort-best")],
  ["name", messageId("browse-sort-name")],
  ["updated", messageId("browse-sort-updated")],
  ["newest", messageId("browse-sort-newest")],
] as const;

/** Before the first look: whom the site is about to ask, and what they learn. */
function FirstLook({ shelf }: { shelf: BrowseShelf }) {
  const t = useT();
  return (
    <section className="card browse-told" aria-labelledby="browse-open">
      <h2 id="browse-open">{t("browse-open-title")}</h2>
      <p>{t(shelf.remote ? "browse-open-remote" : "browse-open-folder", { from: shelf.from })}</p>
      <div className="form__actions">
        <LookButton label={t("browse-open")} open primary />
      </div>
    </section>
  );
}

function setDaily(daily: boolean) {
  router.post(`${BROWSE_URL}/once-a-day`, { daily }, { preserveScroll: true });
}

function DailyQuestion({ shelf }: { shelf: BrowseShelf }) {
  const t = useT();
  return (
    <section className="card browse-told" aria-labelledby="browse-daily">
      <h2 id="browse-daily">{t("browse-daily-question")}</h2>
      <p>{t("browse-daily-help", { from: shelf.from })}</p>
      <div className="form__actions">
        <Button
          onClick={() => {
            setDaily(true);
          }}
        >
          {t("browse-daily-yes")}
        </Button>
        <Button
          variant="ghost"
          onClick={() => {
            setDaily(false);
          }}
        >
          {t("browse-daily-no")}
        </Button>
      </div>
    </section>
  );
}

function SearchPlugins({ query, categories }: Pick<BrowseProps, "query" | "categories">) {
  const t = useT();
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const sent = new FormData(event.currentTarget);
    const given = ["q", "category", "sort", "show"].flatMap((name) => {
      const value = sent.get(name);
      const text = typeof value === "string" ? value.trim() : "";
      return text === "" || text === "best" ? [] : [[name, text]];
    });
    router.get(BROWSE_URL, Object.fromEntries(given) as Record<string, string>, { preserveScroll: true });
  };
  return (
    <form
      // The fields follow the address: another search shows its own words.
      key={JSON.stringify(query)}
      className="browse-search"
      role="search"
      aria-label={t("browse-search-label")}
      method="get"
      action={BROWSE_URL}
      onSubmit={onSubmit}
    >
      <div className="browse-search__field browse-search__field--wide">
        <label className="field__label" htmlFor="browse-q">
          {t("browse-search-words")}
        </label>
        <input id="browse-q" name="q" type="search" className="input" defaultValue={query.q} maxLength={200} />
      </div>
      <div className="browse-search__field">
        <label className="field__label" htmlFor="browse-category">
          {t("browse-category")}
        </label>
        <select id="browse-category" name="category" className="input" defaultValue={query.category}>
          <option value="">{t("browse-category-all")}</option>
          {categories.map((category) => (
            <option key={category.name} value={category.name}>
              {t("browse-category-count", { name: category.name, count: category.count })}
            </option>
          ))}
        </select>
      </div>
      <div className="browse-search__field">
        <label className="field__label" htmlFor="browse-sort">
          {t("browse-sort")}
        </label>
        <select id="browse-sort" name="sort" className="input" defaultValue={query.sort}>
          {SORTS.map(([value, label]) => (
            <option key={value} value={value}>
              {t(label)}
            </option>
          ))}
        </select>
      </div>
      <label className="browse-search__only">
        <input type="checkbox" name="show" value="installed" defaultChecked={query.show === "installed"} />{" "}
        {t("browse-only-installed")}
      </label>
      <Button type="submit" variant="primary">
        {t("common-search")}
      </Button>
    </form>
  );
}

function PluginTile({ card }: { card: BrowseCard }) {
  const t = useT();
  return (
    <li className="card browse-tile">
      <div className="browse-tile__head">
        <PluginEmblem card={card} />
        <h2 className="browse-tile__name">
          {/* The whole tile is the link's target; its name is the plugin's. */}
          <Link className="browse-tile__link" href={browseUrl(card.id)}>
            {card.name}
          </Link>
        </h2>
      </div>
      <p>{card.summary}</p>
      <div className="plugin__badges">
        <BrowseStateBadge state={card.state} />
        {card.withdrawn !== null && <Badge tone="danger">{t("browse-withdrawn-here")}</Badge>}
      </div>
    </li>
  );
}

function Foot({ shelf }: { shelf: BrowseShelf }) {
  const t = useT();
  const { lang } = useMessages();
  const clock = useClock();
  return (
    <footer className="browse-foot browse-told">
      {shelf.issued_at !== null && shelf.looked_at !== null && (
        <p>
          {t("browse-foot", {
            issued: formatDate(shelf.issued_at, lang, clock),
            from: shelf.from,
            looked: formatDateTime(shelf.looked_at, lang, clock),
          })}
        </p>
      )}
      <LookButton label={t("browse-look-again")} />
      {shelf.may_look_daily && shelf.daily !== null && (
        <>
          <p>{t(shelf.daily ? "browse-daily-is-on" : "browse-daily-is-off")}</p>
          <Button
            variant="ghost"
            onClick={() => {
              setDaily(shelf.daily !== true);
            }}
          >
            {t(shelf.daily ? "browse-daily-stop" : "browse-daily-start")}
          </Button>
        </>
      )}
    </footer>
  );
}

/** Find a plugin in the site's catalogue. */
export default function Browse({ shelf, ledger_key, query, categories, plugins, unlisted, total, limit, offset }: BrowseProps) {
  const t = useT();
  const filters = {
    q: query.q || undefined,
    category: query.category || undefined,
    sort: query.sort === "best" ? undefined : query.sort,
    show: query.show || undefined,
  };
  return (
    <>
      <PageHeader
        title={t("browse-title")}
        description={t("browse-description")}
        actions={<ButtonLink href={pluginAdminUrl()}>{t("browse-installed-plugins")}</ButtonLink>}
      />
      {!shelf.enabled && <Notice title={t("browse-off-title")}>{t("browse-off")}</Notice>}
      <LedgerKeyNotice state={ledger_key} />
      {shelf.no_keys && (
        <Notice level="warning" title={t("browse-no-keys-title")}>
          {t("browse-no-keys")}
        </Notice>
      )}
      {shelf.enabled && !shelf.no_keys && !shelf.opened && <FirstLook shelf={shelf} />}
      {shelf.opened && !shelf.no_keys && (
        <>
          <ShelfNotices shelf={shelf} />
          {shelf.has_list && (
            <>
              <SearchPlugins query={query} categories={categories} />
              <p role="status" className="browse-found">
                {total === 0 ? t("browse-nothing") : t("browse-found", { count: total })}
              </p>
              {total > 0 && (
                <ul className="browse-grid">
                  {plugins.map((card) => (
                    <PluginTile key={card.id} card={card} />
                  ))}
                </ul>
              )}
              {total > limit && <Pagination total={total} limit={limit} offset={offset} path={BROWSE_URL} query={filters} />}
              {query.show === "installed" && unlisted.length > 0 && (
                <section aria-labelledby="browse-unlisted">
                  <h2 id="browse-unlisted">{t("browse-unlisted-title")}</h2>
                  <p>{t("browse-unlisted-help")}</p>
                  <ul>
                    {unlisted.map((plugin) => (
                      <li key={plugin.id}>
                        {plugin.name} <span className="plugin__version">{plugin.version}</span>
                      </li>
                    ))}
                  </ul>
                </section>
              )}
              {shelf.may_look_daily && shelf.daily === null && <DailyQuestion shelf={shelf} />}
            </>
          )}
          <Foot shelf={shelf} />
        </>
      )}
    </>
  );
}
