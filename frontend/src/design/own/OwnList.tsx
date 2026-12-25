/**
 * What the site keeps, over the ready-made sections: each as it looks here. A press or dragging
 * puts it in, with the look it was kept with or the site's own; those who may keep some also
 * rename and remove them and bring them in from a file.
 */
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { Button } from "../../components/Button";
import { ConfirmDialog, Dialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import type { DesignedComposition, Place } from "../../types/design";
import { useDesignActions } from "../move/actions";
import { dragParts, wasDragged, type DropTargets } from "../move/drag";
import { usePrefs, usePrefsStore } from "../prefs/prefs";
import { plain } from "../starters/SectionList";
import { Picture, type PictureSettings } from "../starters/StarterPicture";
import type { Own, OwnHeld } from "./backend";
import type { OwnDesk } from "./desk";
import { MOST_IN_FILE } from "./file";
import { KeepDialog } from "./KeepDialog";
import "./own.css";

/** `own` as it looks here. What it holds is asked for once it is near the window. */
export function OwnPicture({ own, desk, settings }: { own: Own; desk: OwnDesk; settings: PictureSettings }) {
  const place = useRef<HTMLSpanElement>(null);
  const [held, setHeld] = useState<OwnHeld | null>(null);
  useEffect(() => {
    let gone = false;
    const bring = () => {
      // Without it there is no picture: its name is there, and pressing it says why.
      void desk.one(own.id).then((one) => { if (!gone) { setHeld(one); } }, () => undefined);
    };
    const around = place.current;
    if (around === null || typeof IntersectionObserver === "undefined") {
      bring();
      return () => { gone = true; };
    }
    const watch = new IntersectionObserver((entries) => {
      if (entries.some(({ isIntersecting }) => isIntersecting)) {
        watch.disconnect();
        bring();
      }
    }, { rootMargin: "200px" });
    watch.observe(around);
    return () => {
      gone = true;
      watch.disconnect();
    };
  }, [desk, own.id]);
  if (held === null) {
    return <span ref={place} className="starter-picture" aria-hidden="true" />;
  }
  const value = (): DesignedComposition => ({ parts: held.value.parts, design: { version: 1, ...(held.value.page === undefined ? {} : { page: held.value.page }), parts: held.value.design } });
  return <Picture name={own.name} whole={own.for === "page"} value={value} files={held.files} settings={settings} />;
}

export interface OwnListProps {
  desk: OwnDesk;
  settings: PictureSettings;
  targets: DropTargets;
  query: string;
  may: boolean;
  /** A whole page was chosen. */
  onPage: (own: Own, styled: boolean) => void;
}

export function OwnList({ desk, settings, targets, query, may, onPage }: OwnListProps) {
  const t = useT();
  const actions = useDesignActions();
  const prefs = usePrefs();
  const prefsStore = usePrefsStore();
  const { list, busy, problem, incoming } = useSyncExternalStore(desk.subscribe, desk.get);
  const [styled, setStyled] = useState(true);
  const [renaming, setRenaming] = useState<Own | null>(null);
  const [removing, setRemoving] = useState<Own | null>(null);
  const picker = useRef<HTMLInputElement>(null);
  useEffect(() => { desk.look(); }, [desk]);
  const wanted = plain(query).split(/\s+/).filter(Boolean);
  const all = (list ?? []).filter((own) => own.for !== "default");
  const found = all.filter(({ name, category }) => wanted.every((word) => plain(`${name} ${category}`).includes(word)));
  const isStarred = (own: Own) => prefs.favourites.includes(`own:${own.id}`);
  const groups = [
    { name: t("admin-design-group-favourites"), some: found.filter(isStarred) },
    ...[...new Set(found.filter((own) => own.for === "section").map(({ category }) => category))].sort((a, b) => a.localeCompare(b)).map((category) => ({
      name: category === "" ? t("admin-design-own") : category,
      some: found.filter((own) => own.for === "section" && own.category === category && !isStarred(own)),
    })),
    { name: t("admin-design-own-pages"), some: found.filter((own) => own.for === "page" && !isStarred(own)) },
  ].filter(({ some }) => some.length > 0);
  if (list !== null && all.length === 0 && !may) {
    return null;
  }
  const put = (own: Own, place?: Place) => {
    if (own.for === "page") {
      onPage(own, styled);
      return;
    }
    void desk.put(own, { styled, ...(place === undefined ? {} : { place }) }).then((done) => {
      if (done) {
        actions.focus("canvas");
      }
    });
  };
  const entry = (own: Own) => (
    <li key={own.id}>
      <button
        type="button"
        className="design-starter"
        aria-disabled={busy}
        onPointerDown={(event) => {
          if (targets.current !== null && own.for === "section") {
            dragParts(event.nativeEvent, event.currentTarget, targets.current, { moving: [], label: own.name, drop: (place) => { if (place !== null) { put(own, place); } } });
          }
        }}
        onClick={(event) => {
          if (!wasDragged(event.currentTarget.ownerDocument)) {
            put(own);
          }
        }}
      >
        <OwnPicture own={own} desk={desk} settings={settings} />
        <span>{own.name}</span>
      </button>
      <p className="design-own__more">
        <button type="button" className="design-link" aria-pressed={isStarred(own)} aria-label={t("admin-design-favourite", { name: own.name })} onClick={() => { prefsStore.toggle("favourites", `own:${own.id}`); }}>{isStarred(own) ? "★" : "☆"}</button>
        <button type="button" className="design-link" aria-label={t("admin-design-own-take-out-one", { name: own.name })} onClick={() => { void desk.takeOut([own]); }}>{t("admin-design-own-take-out")}</button>
        {may && <button type="button" className="design-link" aria-label={t("admin-design-own-rename-one", { name: own.name })} onClick={() => { setRenaming(own); }}>{t("admin-design-own-rename")}</button>}
        {may && <button type="button" className="design-link" aria-label={t("admin-design-own-remove-one", { name: own.name })} onClick={() => { setRemoving(own); }}>{t("admin-design-own-remove")}</button>}
      </p>
    </li>
  );
  return (
    <section className="design-own" aria-label={t("admin-design-own")}>
      {problem !== null && (
        <p role="alert" className="design-own__problem">
          {problem} {list === null && <button type="button" className="design-link" onClick={() => { void desk.again(); }}>{t("admin-design-own-again")}</button>}
        </p>
      )}
      {list !== null && all.length === 0 && <p className="design-panel__note">{t("admin-design-own-none")}</p>}
      {all.length > 0 && (
        <label className="design-own__look">
          <input type="checkbox" checked={styled} onChange={(event) => { setStyled(event.currentTarget.checked); }} /> {t("admin-design-own-styled")}
        </label>
      )}
      {groups.map(({ name, some }) => (
        <section key={name} aria-label={name}>
          <h2 className="design-panel__heading">{name}</h2>
          <ul className="design-starters" aria-busy={busy}>{some.map(entry)}</ul>
        </section>
      ))}
      {(may || all.length > 1) && (
        <p className="design-own__files">
          {may && <Button disabled={busy} onClick={() => { picker.current?.click(); }}>{t("admin-design-own-take-in")}</Button>}
          {found.length > 1 && <Button disabled={busy} onClick={() => { void desk.takeOut(found.slice(0, MOST_IN_FILE)); }}>{t("admin-design-own-take-out-all", { count: Math.min(found.length, MOST_IN_FILE) })}</Button>}
          <input
            ref={picker}
            type="file"
            accept=".json,application/json"
            hidden
            aria-label={t("admin-design-own-take-in")}
            onChange={(event) => {
              const file = event.currentTarget.files?.[0];
              event.currentTarget.value = "";
              if (file !== undefined) {
                void desk.readFile(file);
              }
            }}
          />
        </p>
      )}
      {renaming !== null && (
        <KeepDialog
          desk={desk}
          title={t("admin-design-own-rename-one", { name: renaming.name })}
          help={t("admin-design-own-rename-help")}
          confirm={t("admin-design-own-rename")}
          start={renaming}
          onKeep={(name, category) => desk.rename(renaming, name, category)}
          onClose={() => { setRenaming(null); }}
        />
      )}
      <ConfirmDialog
        open={removing !== null}
        title={t("admin-design-own-remove-one", { name: removing?.name ?? "" })}
        message={t("admin-design-own-remove-help")}
        confirmLabel={t("admin-design-own-remove")}
        onCancel={() => { setRemoving(null); }}
        onConfirm={() => {
          if (removing !== null) {
            void desk.remove(removing);
          }
          setRemoving(null);
        }}
      />
      {incoming !== null && (
        <Dialog
          open
          title={t("admin-design-own-file-title")}
          onClose={() => { desk.refuseFile(); }}
          footer={
            <>
              <Button onClick={() => { desk.refuseFile(); }}>{t("common-cancel")}</Button>
              <Button variant="primary" disabled={busy} onClick={() => { void desk.takeIn(); }}>{t("admin-design-own-file-keep", { count: incoming.starters.length })}</Button>
            </>
          }
        >
          <ul className="design-own__incoming">
            {incoming.starters.map(({ own, left }, at) => (
              <li key={at}>
                <strong>{own.name}</strong> {t(own.for === "page" ? "admin-design-own-is-page" : "admin-design-own-is-section")}
                {left.length > 0 && <span>{t("admin-design-said-left-out", { what: left.join(", ") })}</span>}
              </li>
            ))}
          </ul>
          {incoming.skipped > 0 && <p>{t("admin-design-own-file-skipped", { count: incoming.skipped })}</p>}
          {problem !== null && <p role="alert" className="design-own__problem">{problem}</p>}
        </Dialog>
      )}
    </section>
  );
}
