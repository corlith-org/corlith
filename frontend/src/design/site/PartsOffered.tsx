/**
 * Which parts designers are offered: each can be switched off for the site. How often each is used
 * and where, and the pages with something missing, are counted on request.
 */
import { useState } from "react";
import { Button } from "../../components/Button";
import { ConfirmDialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { contentUrl } from "../../lib/routes";
import type { SiteStyles } from "../../types/design";
import { OFFERED_KINDS } from "../add/make";
import { useOffered } from "../inspector/PieceFields";
import { without } from "../controls/types";
import { useDesignActions } from "../move/actions";
import { whyNot } from "../own/backend";
import { KIND_NAMES } from "../store/words";
import { useSite, useSiteStore } from "./store";
import { surveySite, type Survey, type SurveyPlace, type Wrong } from "./survey";

const WRONG: Readonly<Record<Wrong, string>> = {
  unreadable: messageId("admin-design-wrong-unreadable"),
  newer: messageId("admin-design-wrong-newer"),
  not_compiled: messageId("admin-design-wrong-not-compiled"),
  file_missing: messageId("admin-design-wrong-file"),
  piece_missing: messageId("admin-design-wrong-piece"),
  item_missing: messageId("admin-design-wrong-item"),
};

const withOff = (now: SiteStyles, off: readonly string[]): SiteStyles => {
  const rest = without(now, "parts_off");
  return off.length === 0 ? rest : { ...rest, parts_off: [...off].sort() };
};

function PlaceLink({ place }: { place: SurveyPlace }) {
  return <a href={`${contentUrl(place.entity_type, place.id, "design")}?field=${encodeURIComponent(place.field)}`} lang={place.language}>{place.title}</a>;
}

export function PartsOffered() {
  const t = useT();
  const store = useSiteStore();
  const actions = useDesignActions();
  const offered = useOffered();
  const off = useSite(({ value }) => value.parts_off) ?? [];
  const [survey, setSurvey] = useState<Survey | null>(null);
  const [counting, setCounting] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const pieces = new Map(offered.flatMap((part): [string, string][] => (part.kind === "piece" ? [[`${part.plugin}/${part.name}`, part.title]] : [])));
  // One that is switched off is not offered, so its title is not known: its package and name are.
  for (const key of [...off, ...Object.keys(survey?.kinds ?? {})]) {
    if (key.includes("/") && !pieces.has(key)) {
      pieces.set(key, key);
    }
  }
  const entries: { key: string; name: string }[] = [...OFFERED_KINDS.map((kind) => ({ key: kind, name: t(KIND_NAMES[kind]) })), ...[...pieces].map(([key, name]) => ({ key, name }))];
  const unused = survey === null ? [] : entries.filter(({ key }) => !off.includes(key) && !Object.hasOwn(survey.kinds, key));
  const set = (next: readonly string[]) => {
    store.change((now) => withOff(now, next), "parts_off");
    store.closeStep();
  };
  const count = () => {
    setCounting(true);
    setProblem(null);
    void surveySite()
      .then((found) => {
        setSurvey(found);
        actions.say(t("admin-design-parts-counted", { pages: found.pages }));
      }, (error: unknown) => { setProblem(whyNot(error)); })
      .finally(() => { setCounting(false); });
  };
  return (
    <>
      <p className="design-note">{t("admin-design-parts-off-help")}</p>
      <p>
        <Button className="design-small" disabled={counting} onClick={count}>{t("admin-design-parts-count-now")}</Button>{" "}
        {unused.length > 0 && <Button className="design-small" onClick={() => { setAsking(true); }}>{t("admin-design-parts-off-unused", { count: unused.length })}</Button>}
      </p>
      {problem !== null && <p role="alert">{problem}</p>}
      {survey !== null && survey.broken > 0 && (
        <section aria-label={t("admin-design-broken", { count: survey.broken })}>
          <h3 className="design-panel__heading">{t("admin-design-broken", { count: survey.broken })}</h3>
          <ul className="design-survey">
            {survey.problems.map(({ place, wrong }) => (
              <li key={`${place.id} ${place.field}`}>
                <PlaceLink place={place} /> {wrong.map((one) => t(WRONG[one])).join(" ")}
              </li>
            ))}
          </ul>
        </section>
      )}
      <ul className="design-survey">
        {entries.map(({ key, name }) => {
          const used = survey !== null && Object.hasOwn(survey.kinds, key) ? survey.kinds[key] : undefined;
          return (
            <li key={key}>
              <label>
                <input type="checkbox" checked={!off.includes(key)} onChange={(event) => { set(event.currentTarget.checked ? off.filter((other) => other !== key) : [...off, key]); }} /> {name}
              </label>
              {survey !== null && used === undefined && <span className="design-note"> {t("admin-design-parts-unused")}</span>}
              {used !== undefined && (
                <details>
                  <summary>{t("admin-design-parts-used", { parts: used.parts, pages: used.pages })}</summary>
                  <ul>
                    {used.places.map((place) => <li key={`${place.id} ${place.field}`}><PlaceLink place={place} /></li>)}
                    {used.pages > used.places.length && <li>{t("admin-design-parts-more", { count: used.pages - used.places.length })}</li>}
                  </ul>
                </details>
              )}
            </li>
          );
        })}
      </ul>
      <ConfirmDialog
        open={asking}
        title={t("admin-design-parts-off-unused", { count: unused.length })}
        message={unused.map(({ name }) => name).join(", ")}
        confirmLabel={t("admin-design-parts-off-do")}
        onCancel={() => { setAsking(false); }}
        onConfirm={() => {
          setAsking(false);
          set([...off, ...unused.map(({ key }) => key)]);
        }}
      />
    </>
  );
}
