import { DataTable, type Column } from "../../components/DataTable";
import { Badge, Notice, Time } from "../../components/display";
import { PageHeader } from "../../components/PageHeader";
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import type { PreviewChange, PreviewComparison, PreviewsProps, SitePreview } from "../../types/contract";

const STATE = {
  ready: { label: messageId("admin-previews-state-ready"), tone: "success" },
  unfinished: { label: messageId("admin-previews-state-unfinished"), tone: "warning" },
  over: { label: messageId("admin-previews-state-over"), tone: "neutral" },
} as const;

const SIDE = {
  preview: messageId("admin-previews-side-preview"),
  live: messageId("admin-previews-side-live"),
  both: messageId("admin-previews-side-both"),
  same: messageId("admin-previews-side-same"),
} as const;

const HOW = {
  created: messageId("admin-previews-how-created"),
  changed: messageId("admin-previews-how-changed"),
  deleted: messageId("admin-previews-how-deleted"),
} as const;

/** Commands of `corlith preview` for whoever runs the server: not translated, each on its line to copy. */
function ServerCommands({ commands }: { commands: string[] }) {
  return (
    <pre>
      <code>{commands.map((words) => ["corlith", "preview", words].join(" ")).join("\n")}</code>
    </pre>
  );
}

function Comparison({ name, comparison }: { name: string; comparison: PreviewComparison }) {
  const t = useT();
  const { counts, changes } = comparison;
  const count = counts.preview + counts.live + counts.both + counts.same;
  const columns: Column<PreviewChange>[] = [
    { key: "name", header: t("admin-previews-column-name"), rowHeader: true, render: (change) => change.name },
    { key: "side", header: t("admin-previews-column-side"), render: (change) => t(SIDE[change.side]) },
    { key: "how", header: t("admin-previews-column-how"), render: (change) => t(HOW[change.how]) },
    {
      key: "parts",
      header: t("admin-previews-column-parts"),
      render: (change) => (
        <>
          {change.parts.join(", ")}
          {change.stand_in && <p>{t("admin-previews-stand-in")}</p>}
        </>
      ),
    },
  ];
  return (
    <>
      <p>
        {t("admin-previews-compared-at")} <Time value={comparison.at} />
      </p>
      {count > 0 && <p>{t("admin-previews-counts", { ...counts })}</p>}
      {changes.length < count && <p>{t("admin-previews-first", { shown: changes.length, count })}</p>}
      <DataTable caption={t("admin-previews-changes", { name })} columns={columns} rows={changes} rowKey={(change) => change.name} empty={t("admin-previews-same")} />
    </>
  );
}

function Preview({ preview }: { preview: SitePreview }) {
  const t = useT();
  const { id, name, state, comparison } = preview;
  const heading = `preview-${id}`;
  return (
    <section aria-labelledby={heading}>
      <h2 id={heading}>
        {name} <Badge tone={STATE[state].tone}>{t(STATE[state].label)}</Badge>
      </h2>
      {state === "unfinished" && <p>{t("admin-previews-unfinished-body")}</p>}
      {state === "over" && <p>{t("admin-previews-over-body")}</p>}
      <dl className="key-value">
        <div className="key-value__item">
          <dt>{t("admin-previews-address")}</dt>
          <dd>
            <code>{preview.address}</code> {t("admin-previews-address-note")}
          </dd>
        </div>
        <div className="key-value__item">
          <dt>{t("admin-previews-created")}</dt>
          <dd>
            <Time value={preview.created_at} style="relative" /> (<Time value={preview.created_at} />)
          </dd>
        </div>
        <div className="key-value__item">
          <dt>{t("admin-previews-expires")}</dt>
          <dd>
            <Time value={preview.expires_at} style="relative" /> (<Time value={preview.expires_at} />)
          </dd>
        </div>
        <div className="key-value__item">
          <dt>{t("admin-previews-personal")}</dt>
          <dd>{t(preview.personal_data ? "admin-previews-personal-in" : "admin-previews-personal-out")}</dd>
        </div>
        <div className="key-value__item">
          <dt>{t("admin-previews-web-api")}</dt>
          <dd>{t(preview.web_api ? "admin-previews-web-api-on" : "admin-previews-web-api-off")}</dd>
        </div>
      </dl>
      <h3>{t("admin-previews-compared")}</h3>
      {comparison !== null && <Comparison name={name} comparison={comparison} />}
      {state === "ready" && (
        <>
          <p>{t(comparison === null ? "admin-previews-compared-never" : "admin-previews-compare-again")}</p>
          <ServerCommands commands={[`diff ${name}`]} />
          <h3>{t("admin-previews-promote-title")}</h3>
          <p>{t("admin-previews-promote-body")}</p>
          <ServerCommands commands={[`promote ${name} --dry-run`, `promote ${name}`]} />
        </>
      )}
    </section>
  );
}

/** The previews of the site: read here, made and brought over on the command line. */
export default function PreviewsPage({ previews }: PreviewsProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-previews-title")} description={t("admin-previews-description")} />
      {previews === null && (
        <Notice level="info" title={t("admin-previews-here-title")}>
          <p>{t("admin-previews-here-body")}</p>
        </Notice>
      )}
      {previews?.length === 0 && (
        <>
          <p>{t("admin-previews-none")}</p>
          <p>{t("admin-previews-create")}</p>
          <ServerCommands commands={["create NAME"]} />
        </>
      )}
      {previews?.map((preview) => <Preview key={preview.id} preview={preview} />)}
    </>
  );
}
