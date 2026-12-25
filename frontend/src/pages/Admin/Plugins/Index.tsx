import { Link } from "@inertiajs/react";
import { useEffect, useState, type SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { Notice } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { LedgerKeyNotice } from "../../../components/LedgerKeyNotice";
import { PageHeader } from "../../../components/PageHeader";
import { PluginNews } from "../../../components/PluginNews";
import { PluginStatusBadge, TrustBadge } from "../../../components/plugins";
import { PublisherKeys } from "../../../components/PublisherKeys";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { BROWSE_URL, reviewUrl } from "../../../lib/browse";
import { formatBytes, tooLargeMessage } from "../../../lib/format";
import { messageId } from "../../../lib/messages";
import { PLUGIN_SITE_URL, pluginAdminUrl } from "../../../lib/routes";
import { forgetInterrupted, goOnAfterStepUp } from "../../../lib/stepUp";
import { resolvePluginHref } from "../../../lib/url";
import type { PluginNeed, PluginRow, PluginsIndexProps } from "../../../types/contract";

/** What the upload form says, as message ids (the themes page installs theme packages through it too). */
export interface UploadText {
  heading: string;
  label: string;
  /** Takes `{ $limit }`. */
  description: string;
}

const PLUGIN_UPLOAD: UploadText = {
  heading: messageId("admin-plugins-install-heading"),
  label: messageId("admin-plugins-package-label"),
  description: messageId("admin-plugins-package-help"),
};

export function UploadForm({ maxBytes, text = PLUGIN_UPLOAD, quiet = false }: { maxBytes: number; text?: UploadText; /** One way among others: its button is no primary one. */ quiet?: boolean }) {
  const t = useT();
  const form = useAppForm<{ package: File | null }>({ package: null });
  const [inputKey, setInputKey] = useState(0);
  const tooLarge = tooLargeMessage(form.data.package, maxBytes, t);
  useEffect(() => forgetInterrupted, []);
  const send = () => {
    form.submit("post", pluginAdminUrl(), {
      forceFormData: true,
      onSuccess: () => {
        form.set("package", null);
        setInputKey(inputKey + 1);
      },
      // Refused until the account confirms itself: then the same file is sent again.
      onError: (errors) => {
        if (errors.step_up !== undefined) {
          goOnAfterStepUp(send);
        }
      },
    });
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (tooLarge === null) {
      send();
    }
  };
  return (
    <form className="form card" onSubmit={onSubmit} aria-labelledby="upload-heading">
      <h2 id="upload-heading">{t(text.heading)}</h2>
      <Field
        id="package"
        label={t(text.label)}
        description={t(text.description, { limit: formatBytes(maxBytes, t) })}
        errors={tooLarge === null ? form.error("package") : [tooLarge]}
        required
      >
        {(control) => (
          <input
            {...control}
            key={inputKey}
            type="file"
            className="input"
            accept=".tar.gz,.tgz,application/gzip"
            onChange={(event) => {
              form.set("package", event.target.files?.[0] ?? null);
            }}
          />
        )}
      </Field>
      <div className="form__actions">
        <Button type="submit" variant={quiet ? "secondary" : "primary"} disabled={form.processing || form.data.package === null || tooLarge !== null}>
          {t("admin-plugins-upload")}
        </Button>
      </div>
    </form>
  );
}

// Setting and commands the notices name: not translated.
const LEDGER_KEY = "plugins.ledger_key";
const LEDGER_ADOPT = "corlith plugin ledger-adopt";
const LEDGER_KEY_GENERATE = "corlith plugin ledger-key generate";

/** From so many plugins on, the list can be searched. */
const SEARCH_FROM = 10;

/** Why a plugin stands on top of the list. */
function Need({ need }: { need: PluginNeed }) {
  const t = useT();
  switch (need.kind) {
    case "held":
      return <>{t("admin-plugins-need-held", { why: need.text ?? "" })}</>;
    case "review":
      return <>{t("admin-plugins-need-review")}</>;
    case "update":
      return <>{t("admin-plugins-need-update", { version: need.text ?? "" })}</>;
    case "setting":
      return <>{t("admin-plugins-need-setting", { title: need.text ?? "" })}</>;
    case "suspended":
      return <>{t("admin-plugins-need-suspended")}</>;
    case "modified":
      return <>{t("admin-plugins-trust-modified-title")}</>;
    case "not_running":
      return <>{t("admin-plugins-need-not-running")}</>;
  }
}

/** One plugin in the list; everything else about it is on its own page. */
function PluginLine({ plugin }: { plugin: PluginRow }) {
  const t = useT();
  const home = plugin.home === null ? null : resolvePluginHref(plugin.id, plugin.home.path);
  // Nobody has said yes to it yet, and nothing else is to be decided first.
  const fresh = plugin.status === "installed" && plugin.needs.length === 0;
  return (
    <li>
      <article className="plugin-row" aria-labelledby={`plugin-${plugin.id}`}>
        {plugin.picture != null && <img className="plugin-row__picture" src={plugin.picture} alt="" width={40} height={40} loading="lazy" />}
        <div className="plugin-row__text">
          <h3 id={`plugin-${plugin.id}`}>{plugin.name}</h3>
          <p>{plugin.description}</p>
          {plugin.needs.map((need) => (
            <p key={need.kind} className="plugin-row__need">
              <Need need={need} />
            </p>
          ))}
        </div>
        <div className="plugin__badges">
          <PluginStatusBadge status={plugin.status} />
          {plugin.trust !== "trusted" && <TrustBadge trust={plugin.trust} />}
        </div>
        <div className="plugin__actions">
          {home !== null && (
            <ButtonLink href={home} aria-label={t("admin-plugins-open", { label: plugin.name })}>
              {t("admin-plugins-open-short")}
            </ButtonLink>
          )}
          {fresh && (
            <ButtonLink href={reviewUrl(plugin.id)} variant="primary" aria-label={t("admin-plugins-enable-aria", { name: plugin.name })}>
              {t("admin-plugins-enable")}
            </ButtonLink>
          )}
          <ButtonLink href={pluginAdminUrl(plugin.id)} variant={plugin.needs.length > 0 ? "primary" : "secondary"} aria-label={t("admin-plugins-details-aria", { name: plugin.name })}>
            {t("admin-plugins-details")}
          </ButtonLink>
        </div>
      </article>
    </li>
  );
}

/** The installed plugins, those that wait for somebody on top. */
function PluginList({ plugins }: { plugins: PluginRow[] }) {
  const t = useT();
  const [words, setWords] = useState("");
  const wanted = words.trim().toLowerCase().split(/\s+/);
  const found = plugins.filter((plugin) => {
    const text = `${plugin.name} ${plugin.id} ${plugin.description}`.toLowerCase();
    return wanted.every((word) => text.includes(word));
  });
  const groups = [
    { key: "waiting", title: t("admin-plugins-waiting"), rows: found.filter((plugin) => plugin.needs.length > 0) },
    { key: "installed", title: t("admin-plugins-installed-list"), rows: found.filter((plugin) => plugin.needs.length === 0) },
  ];
  return (
    <>
      {plugins.length >= SEARCH_FROM && (
        <div className="plugin-search">
          <Field id="plugin-search" label={t("admin-plugins-search")}>
            {(control) => <TextInput {...control} type="search" value={words} onValueChange={setWords} />}
          </Field>
          <p className="field__description" role="status">
            {t("admin-plugins-found", { count: found.length })}
          </p>
        </div>
      )}
      {groups.map(
        ({ key, title, rows }) =>
          rows.length > 0 && (
            <section key={key} className="plugin-group" aria-labelledby={`plugins-${key}`}>
              <h2 id={`plugins-${key}`}>{title}</h2>
              <ul className="plugin-rows">
                {rows.map((plugin) => (
                  <PluginLine key={plugin.id} plugin={plugin} />
                ))}
              </ul>
            </section>
          ),
      )}
    </>
  );
}

/** `plugins` with those whose files were changed on the server marked, in the list's order. */
function marked(plugins: PluginRow[], modified: string[]): PluginRow[] {
  return plugins.map((plugin) =>
    modified.includes(plugin.id) ? { ...plugin, trust: "modified", needs: [{ kind: "modified", text: null }, ...plugin.needs] } : plugin,
  );
}

export default function PluginsIndex({
  plugins,
  modified = [],
  allow_unsigned,
  max_upload_bytes,
  publisher_keys,
  ledger_authenticated,
  ledger_adoption_pending,
  ledger_problem = null,
  plugin_news,
  browse = false,
  ledger_key = null,
}: PluginsIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader
        title={t("admin-plugins-title")}
        description={t("admin-plugins-description")}
        actions={browse ? <ButtonLink variant="primary" href={BROWSE_URL}>{t("browse-title")}</ButtonLink> : undefined}
      />
      <p>
        <Link href={PLUGIN_SITE_URL}>{t("admin-plugin-site-title")}</Link>
      </p>
      {ledger_adoption_pending && (
        <Notice level="warning" title={t("admin-plugins-ledger-pending-title")}>
          {t("admin-plugins-ledger-pending-1")} <code>{LEDGER_KEY}</code> {t("admin-plugins-ledger-pending-2")}{" "}
          <code>{LEDGER_ADOPT}</code>{"."}
        </Notice>
      )}
      {ledger_key === "missing" && <LedgerKeyNotice state={ledger_key} />}
      {ledger_problem !== null && (
        <Notice level="error" title={t("admin-plugins-ledger-problem-title")}>
          <p>{ledger_problem}</p>
          <p>{t("admin-plugins-ledger-problem-body")}</p>
        </Notice>
      )}
      {allow_unsigned && (
        <Notice level="warning" title={t("admin-plugins-unsigned-title")}>
          {t("admin-plugins-unsigned-body")}
        </Notice>
      )}
      <PluginNews news={plugin_news} />
      {plugins.length === 0 ? (
        <p className="empty-state">{t("admin-plugins-empty")}</p>
      ) : (
        <PluginList plugins={marked(plugins, modified)} />
      )}
      <UploadForm maxBytes={max_upload_bytes} quiet />
      {!ledger_authenticated && ledger_key !== "missing" && !ledger_adoption_pending && ledger_problem === null && (
        <section className="card ledger-note" aria-labelledby="ledger-heading">
          <h2 id="ledger-heading">{t("admin-plugins-ledger-open-title")}</h2>
          <p>{t("admin-plugins-ledger-open-why")}</p>
          <p>
            {t("admin-plugins-ledger-open-do", { command: LEDGER_KEY_GENERATE, setting: LEDGER_KEY })}
          </p>
        </section>
      )}
      <PublisherKeys keys={publisher_keys} />
    </>
  );
}
