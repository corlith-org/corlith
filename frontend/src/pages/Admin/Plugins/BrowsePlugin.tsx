import { Link, router } from "@inertiajs/react";
import { useEffect, useState } from "react";
import { BrowseStateBadge, PluginEmblem, ShelfNotices } from "../../../components/BrowseParts";
import { Button, ButtonLink } from "../../../components/Button";
import { Badge, Notice, Time, useClock } from "../../../components/display";
import { Dialog } from "../../../components/Dialog";
import { LedgerKeyNotice } from "../../../components/LedgerKeyNotice";
import { PageHeader } from "../../../components/PageHeader";
import { WEIGHTS } from "../../../components/plugins";
import { useMessages, useT, type Translate } from "../../../hooks/useMessages";
import { useShared } from "../../../hooks/useShared";
import { BROWSE_URL, browseUrl, misfitText, reviewUrl } from "../../../lib/browse";
import { formatBytes, formatDateTime } from "../../../lib/format";
import { pluginAdminUrl } from "../../../lib/routes";
import { forgetInterrupted, goOnAfterStepUp } from "../../../lib/stepUp";
import type { BrowseAsk, BrowseOther, BrowsePluginProps, BrowseVersion } from "../../../types/browse";

/** What can be done with the plugin now: fetch it, go on with it, or why neither. */
function Act({ shelf, plugin }: BrowsePluginProps) {
  const t = useT();
  const { lang } = useMessages();
  const clock = useClock();
  const { errors } = useShared();
  const [fetching, setFetching] = useState(false);
  const { state, id } = plugin.card;
  useEffect(() => forgetInterrupted, []);
  const install = (version: string) => {
    router.post(
      browseUrl(id, "install"),
      { version },
      {
        preserveScroll: true,
        onStart: () => {
          setFetching(true);
        },
        // Refused until the account confirms itself: then the same is asked again.
        onError: (refused) => {
          if (refused.step_up !== undefined) {
            goOnAfterStepUp(() => {
              install(version);
            });
          }
        },
        onFinish: () => {
          setFetching(false);
        },
      },
    );
  };
  const fetchButton = (version: string, label: string, help: string) => (
    <>
      <Button
        variant="primary"
        disabled={fetching}
        onClick={() => {
          install(version);
        }}
      >
        {fetching ? t("browse-fetching") : label}
      </Button>
      <p>
        {help} {t("browse-size", { size: formatBytes(plugin.shown.size, t) })}
        {shelf.remote && ` ${t("browse-fetch-told", { from: shelf.from })}`}
      </p>
    </>
  );
  const what = (() => {
    switch (state.kind) {
      case "available":
        return (
          <>
            {state.before && <p>{t("browse-before")}</p>}
            {fetchButton(state.version, t("browse-install"), t("browse-install-help"))}
          </>
        );
      case "update":
        return (
          <>
            {state.other_publisher && <Notice level="warning">{t("browse-other-publisher")}</Notice>}
            {fetchButton(
              state.version,
              t("browse-update", { version: state.version }),
              t("browse-update-help", { version: state.installed }),
            )}
          </>
        );
      case "installed":
        return state.enabled ? (
          <>
            <p>{t("browse-installed-text", { version: state.installed })}</p>
            <ButtonLink href={pluginAdminUrl(id)}>{t("browse-manage")}</ButtonLink>
          </>
        ) : (
          <>
            <p>{t("browse-installed-off-text", { version: state.installed })}</p>
            <ButtonLink variant="primary" href={reviewUrl(id)}>
              {t("browse-enable")}
            </ButtonLink>
          </>
        );
      case "waiting":
        return (
          <>
            <p>
              {state.until === null
                ? t("browse-waiting-review", { version: state.version })
                : t("browse-waiting-until", {
                    version: state.version,
                    until: formatDateTime(new Date(state.until * 1000).toISOString(), lang, clock),
                  })}
            </p>
            <ButtonLink variant="primary" href={reviewUrl(id)}>
              {t("browse-review")}
            </ButtonLink>
          </>
        );
      case "misfit":
        return (
          <p>{t(state.misfit.kind === "corlith" ? "browse-misfit-corlith" : "browse-misfit-interface", { needs: state.misfit.needs })}</p>
        );
      case "withdrawn":
        return <p>{t("browse-withdrawn-text", { from: shelf.from, reason: state.reason })}</p>;
      case "untrusted":
        return (
          <p>
            {state.name === null ? t("browse-untrusted-text") : t("browse-other-text", { name: state.name })}
          </p>
        );
    }
  })();
  return (
    <div className="card browse-act">
      <div className="plugin__badges">
        <BrowseStateBadge state={state} />
      </div>
      {errors.plugin !== undefined && (
        <Notice level="error" title={t("browse-failed")}>
          {errors.plugin}
        </Notice>
      )}
      {plugin.card.withdrawn !== null && (
        <Notice level="warning">
          {t("browse-withdrawn-here-text", { from: shelf.from, reason: plugin.card.withdrawn.reason })}
          {plugin.card.withdrawn.by_key && ` ${t("browse-withdrawn-key")}`}
        </Notice>
      )}
      {what}
    </div>
  );
}

function Points({ id, title, points }: { id: string; title: string; points: string[] }) {
  return points.length === 0 ? null : (
    <section aria-labelledby={id}>
      <h2 id={id}>{title}</h2>
      <ul>
        {points.map((point) => (
          <li key={point}>{point}</li>
        ))}
      </ul>
    </section>
  );
}

/** The first picture, then the others small beside each other. Each opens large. */
function Pictures({ pictures, small = false }: { pictures: { src: string; alt: string }[]; small?: boolean }) {
  const t = useT();
  const [large, setLarge] = useState<{ src: string; alt: string } | null>(null);
  const close = () => {
    setLarge(null);
  };
  return pictures.length === 0 ? null : (
    <div className={small ? "browse-pictures browse-pictures--small" : "browse-pictures"}>
      {pictures.map((picture) => (
        <button
          key={picture.src}
          type="button"
          className="browse-pictures__open"
          aria-haspopup="dialog"
          onClick={() => {
            setLarge(picture);
          }}
        >
          <img src={picture.src} alt={t("browse-picture-open", { alt: picture.alt })} loading={small ? "lazy" : "eager"} />
        </button>
      ))}
      <Dialog
        open={large !== null}
        title={t("browse-picture")}
        onClose={close}
        className="dialog--picture"
        footer={<Button onClick={close}>{t("common-close")}</Button>}
      >
        {large !== null && (
          <figure className="browse-pictures__large">
            <img src={large.src} alt="" />
            <figcaption>{large.alt}</figcaption>
          </figure>
        )}
      </Dialog>
    </div>
  );
}

/** What it asks for, in the groups and words of the consent screen. */
function Asks({ asks }: { asks: BrowseAsk[] }) {
  const t = useT();
  return (
    <section aria-labelledby="browse-asks">
      <h2 id="browse-asks">{t("browse-asks")}</h2>
      {asks.length === 0 ? (
        <p>{t("browse-asks-nothing")}</p>
      ) : (
        <>
          <p>{t("browse-asks-help")}</p>
          {WEIGHTS.map(([weight, heading]) => {
            const some = asks.filter((ask) => ask.weight === weight);
            return (
              some.length > 0 && (
                <div key={weight}>
                  <h3>{t(heading)}</h3>
                  <ul>
                    {some.map((ask) => (
                      <li key={ask.id}>{ask.description}</li>
                    ))}
                  </ul>
                </div>
              )
            );
          })}
        </>
      )}
    </section>
  );
}

function otherState(other: BrowseOther, t: Translate): string {
  if (other.installed !== null) {
    return other.fits
      ? t("browse-needs-have", { version: other.installed })
      : t("browse-needs-wrong", { version: other.installed, range: other.range });
  }
  return other.listed ? t("browse-needs-missing") : t("browse-needs-unlisted");
}

/** Plugins it needs or works together with. Each leads to its own page; none comes unasked. */
function Others({ others }: { others: BrowseOther[] }) {
  const t = useT();
  return others.length === 0 ? null : (
    <section aria-labelledby="browse-others">
      <h2 id="browse-others">{t("browse-needs")}</h2>
      <ul>
        {others.map((other) => (
          <li key={other.id}>
            {other.listed ? <Link href={browseUrl(other.id)}>{other.name}</Link> : other.name}{" "}
            <Badge tone={other.needed && !other.fits ? "warning" : "neutral"}>
              {t(other.needed ? "browse-needs-needed" : "browse-needs-optional")}
            </Badge>{" "}
            {otherState(other, t)}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Version({ version }: { version: BrowseVersion }) {
  const t = useT();
  return (
    <li>
      <h3>
        {version.version} {version.released_at !== null && <Time value={version.released_at} style="date" />}
      </h3>
      <div className="plugin__badges">
        {version.security && <Badge tone="danger">{t("browse-version-security")}</Badge>}
        {version.misfit !== null && <Badge tone="warning">{misfitText(version.misfit, t)}</Badge>}
      </div>
      {version.withdrawn !== null && (
        <p className="text-danger">{t("browse-version-withdrawn", { reason: version.withdrawn })}</p>
      )}
      {version.news.length > 0 && (
        <ul>
          {version.news.map((news) => (
            <li key={news}>{news}</li>
          ))}
        </ul>
      )}
    </li>
  );
}

/** One plugin of the catalogue: what it does and asks for, and the way to have it. */
export default function BrowsePlugin({ shelf, plugin, ledger_key }: BrowsePluginProps) {
  const t = useT();
  const { card, texts, shown } = plugin;
  return (
    <>
      <PageHeader
        title={card.name}
        description={card.summary}
        actions={<ButtonLink href={BROWSE_URL}>{t("browse-back")}</ButtonLink>}
      />
      <LedgerKeyNotice state={ledger_key} />
      <ShelfNotices shelf={shelf} />
      <div className="browse-plugin">
        <div className="browse-plugin__side">
          <Act shelf={shelf} plugin={plugin} />
          <div className="browse-plugin__facts">
            <PluginEmblem card={card} />
            <ul>
              <li>{t("browse-by", { author: plugin.author })}</li>
              <li>{t("browse-license", { license: plugin.license })}</li>
              <li>{card.categories.join(", ")}</li>
              {plugin.page !== null && (
                <li>
                  <a href={plugin.page} target="_blank" rel="noopener noreferrer">
                    {t("browse-page", { from: shelf.from })}
                  </a>
                </li>
              )}
            </ul>
          </div>
        </div>
        <div className="browse-plugin__main">
          {texts.about.map((paragraph) => (
            <p key={paragraph}>{paragraph}</p>
          ))}
          <Pictures pictures={plugin.pictures.slice(0, 1)} />
          <Pictures pictures={plugin.pictures.slice(1)} small />
          {texts.does.length > 0 && (
            <section aria-labelledby="browse-does">
              <h2 id="browse-does">{t("browse-does")}</h2>
              <div className="browse-does">
                {texts.does.map((group) => (
                  <div key={group.title}>
                    <h3>{group.title}</h3>
                    <ul>
                      {group.points.map((point) => (
                        <li key={point}>{point}</li>
                      ))}
                    </ul>
                  </div>
                ))}
              </div>
            </section>
          )}
          <Others others={plugin.others} />
          <Asks asks={shown.asks} />
          <Points id="browse-can" title={t("browse-can")} points={texts.can} />
          <Points id="browse-cannot" title={t("browse-cannot")} points={texts.cannot} />
          <Points id="browse-not-yet" title={t("browse-not-yet")} points={texts.not_yet} />
          <Points id="browse-then" title={t("browse-then")} points={texts.then} />
          <section aria-labelledby="browse-versions">
            <h2 id="browse-versions">{t("browse-versions")}</h2>
            <ul className="browse-versions">
              {plugin.versions.map((version) => (
                <Version key={version.version} version={version} />
              ))}
            </ul>
            {plugin.more_versions > 0 && <p>{t("browse-versions-more", { count: plugin.more_versions })}</p>}
          </section>
        </div>
      </div>
    </>
  );
}
