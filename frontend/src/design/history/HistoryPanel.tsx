/**
 * What was done: the changes since the designer was opened, each to go back to, and the versions
 * of the page that were saved, each to look at, to compare and to bring back.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { Button } from "../../components/Button";
import { ConfirmDialog } from "../../components/Dialog";
import { Badge, Time } from "../../components/display";
import { useMessages, useT, type Translate } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import { formatDateTime } from "../../lib/format";
import { messageId } from "../../lib/messages";
import { useDesignActions } from "../move/actions";
import { useDesign, useDesignStore } from "../store/hooks";
import type { HistoryStep } from "../store/history";
import { DesignStore } from "../store/store";
import { fullName, shortName, stepText } from "../store/words";
import { compareVersions, type Change } from "./compare";
import { restoreCommand } from "./restore";
import { VersionError, type SavedVersion, type VersionContent, type VersionSource } from "./revisions";
import type { VersionView } from "./VersionCanvas";

export function HistoryPanel({ source, onView }: { source: VersionSource; onView: (view: VersionView | null) => void }) {
  const store = useDesignStore();
  const [chosen, setChosen] = useState<SavedVersion | null>(null);
  const [saved, setSaved] = useState<{ versions: SavedVersion[] } | { failure: VersionError["reason"] } | null>(null);
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    const stop = new AbortController();
    source.list(stop.signal).then(
      (versions) => { setSaved({ versions }); },
      (error: unknown) => {
        if (!stop.signal.aborted) {
          setSaved({ failure: error instanceof VersionError ? error.reason : "unreachable" });
        }
      },
    );
    return () => { stop.abort(); };
  }, [source, asked]);
  const list = useRef<HTMLDivElement>(null);
  if (chosen !== null && saved !== null && "versions" in saved) {
    return (
      <Compare
        version={chosen}
        versions={saved.versions}
        source={source}
        onView={onView}
        onBack={() => {
          const { id } = chosen;
          setChosen(null);
          onView(null);
          requestAnimationFrame(() => { list.current?.querySelector<HTMLElement>(`[data-version="${id}"]`)?.focus(); });
        }}
      />
    );
  }
  return (
    <div ref={list}>
      <Session />
      <SavedList
        saved={saved}
        onChoose={(version) => {
          // Nothing is changed while versions are looked at.
          store.select([]);
          setChosen(version);
        }}
        onAgain={() => {
          setSaved(null);
          setAsked(asked + 1);
        }}
      />
    </div>
  );
}

// This session -------------------------------------------------------------------------------

function Session() {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const doc = useDesign((state) => state.doc);
  // The lists of steps are no state of their own: they change with the document.
  useDesign((state) => state.version);
  const words = ({ name, about }: HistoryStep) => {
    const there = about.filter((id) => doc.nodes.has(id));
    const [only] = there;
    const step = stepText(t, name);
    return only === undefined ? step : t("admin-design-step-of", { step, name: there.length === 1 ? shortName(t, doc, only) : t("admin-design-parts-count", { count: there.length }) });
  };
  /** `steps` back (below zero) or forward. */
  const go = (steps: number, name: string) => {
    for (let left = Math.abs(steps); left > 0; left -= 1) {
      if (steps < 0) {
        store.undo();
      } else {
        store.redo();
      }
    }
    if (steps !== 0) {
      actions.say(t("admin-design-said-went", { step: name }));
    }
  };
  const { undos, redos } = store;
  const rows = [
    ...redos.map((step, index) => ({ step, by: redos.length - index, words: words(step) })).sort((a, b) => b.by - a.by),
    ...undos.map((step, index) => ({ step, by: index + 1 - undos.length, words: words(step) })).reverse(),
    { step: null, by: -undos.length, words: t("admin-design-history-opened") },
  ];
  return (
    <section aria-labelledby="design-session">
      <h3 id="design-session" className="design-panel__heading">{t("admin-design-history-session")}</h3>
      <ol className="design-history">
        {rows.map(({ by, words: name }) => (
          <li key={undos.length + by}>
            <button type="button" className={cx("design-history__step", by > 0 && "design-history__step--undone")} aria-current={by === 0 ? "step" : undefined} onClick={() => { go(by, name); }}>
              <span>{name}</span>
              {by > 0 && <small>{t("admin-design-history-undone")}</small>}
            </button>
          </li>
        ))}
      </ol>
    </section>
  );
}

// Saved versions -----------------------------------------------------------------------------

const FAILURES: Record<VersionError["reason"], string> = {
  missing: messageId("admin-design-versions-missing"),
  signed_out: messageId("admin-design-versions-signed-out"),
  unreachable: messageId("admin-design-versions-unreachable"),
  newer: messageId("admin-design-versions-newer"),
  unreadable: messageId("admin-design-versions-unreadable"),
};

function SavedList({ saved, onChoose, onAgain }: { saved: { versions: SavedVersion[] } | { failure: VersionError["reason"] } | null; onChoose: (version: SavedVersion) => void; onAgain: () => void }) {
  const t = useT();
  return (
    <section aria-labelledby="design-saved" aria-busy={saved === null}>
      <h3 id="design-saved" className="design-panel__heading">{t("admin-design-versions")}</h3>
      {saved === null && <p className="design-panel__note">{t("admin-design-versions-loading")}</p>}
      {saved !== null && "failure" in saved && (
        <>
          <p className="design-panel__note" role="alert">{t(FAILURES[saved.failure])}</p>
          <Button onClick={onAgain}>{t("admin-design-try-again")}</Button>
        </>
      )}
      {saved !== null && "versions" in saved && (
        <>
          <p className="design-panel__note">{t(saved.versions.length === 0 ? "admin-design-versions-none" : "admin-design-versions-help")}</p>
          <ol className="design-history">
            {saved.versions.map((version) => (
              <li key={version.id}>
                <button type="button" className="design-history__version" data-version={version.id} onClick={() => { onChoose(version); }}>
                  <span className="design-history__when">
                    <Time value={version.created_at} />
                    {version.current && <Badge tone="success">{t("admin-design-version-current")}</Badge>}
                    {version.pending && <Badge tone="info">{t("admin-design-version-pending")}</Badge>}
                  </span>
                  <small>{[version.author ?? t("admin-design-version-nobody"), ...(version.message === "" ? [] : [version.message])].join(" · ")}</small>
                </button>
              </li>
            ))}
          </ol>
        </>
      )}
    </section>
  );
}

const PRESENT = "present";

function howChanged(t: Translate, change: Change): string {
  if (change.added || change.removed) {
    const how = t(change.added ? "admin-design-change-added" : "admin-design-change-removed");
    return change.inside === 0 ? how : t("admin-design-change-inside", { how, count: change.inside });
  }
  const names = [
    [change.content, messageId("admin-design-change-content")],
    [change.look, messageId("admin-design-change-look")],
    [change.settings, messageId("admin-design-change-settings")],
    [change.moved, messageId("admin-design-change-moved")],
  ] as const;
  return names.flatMap(([is, id]) => (is ? [t(id)] : [])).join(", ");
}

/** Two versions side by side: one of them on the page, what differs in a list. The present work is untouched meanwhile. */
function Compare({ version, versions, source, onView, onBack }: { version: SavedVersion; versions: readonly SavedVersion[]; source: VersionSource; onView: (view: VersionView | null) => void; onBack: () => void }) {
  const t = useT();
  const { lang } = useMessages();
  const store = useDesignStore();
  const actions = useDesignActions();
  const present = useDesign((state) => state.doc);
  const [other, setOther] = useState<string>(PRESENT);
  const [side, setSide] = useState<"this" | "other">("this");
  const [read, setRead] = useState<ReadonlyMap<string, VersionContent>>(new Map());
  const [failure, setFailure] = useState<VersionError["reason"] | null>(null);
  const [show, setShow] = useState<{ id: string } | null>(null);
  const [asking, setAsking] = useState(false);
  const title = useRef<HTMLHeadingElement>(null);
  useEffect(() => { title.current?.focus(); }, []);

  const wanted = other === PRESENT ? [version.id] : [version.id, other];
  const missing = wanted.find((id) => !read.has(id));
  useEffect(() => {
    if (missing === undefined) {
      return;
    }
    const stop = new AbortController();
    source.read(missing, stop.signal).then(
      (content) => {
        setFailure(null);
        setRead((known) => new Map(known).set(missing, content));
      },
      (error: unknown) => {
        if (!stop.signal.aborted) {
          setFailure(error instanceof VersionError ? error.reason : "unreachable");
        }
      },
    );
    return () => { stop.abort(); };
  }, [missing, source]);

  const nameOf = (one: SavedVersion) => t("admin-design-version-of", { when: formatDateTime(one.created_at, lang) });
  const otherVersion = versions.find(({ id }) => id === other);
  const thisName = nameOf(version);
  const otherName = otherVersion === undefined ? t("admin-design-version-present") : nameOf(otherVersion);
  const thisContent = read.get(version.id);
  const otherContent = read.get(other);
  const thisStore = useMemo(() => (thisContent === undefined ? null : new DesignStore(thisContent.value, { followed: thisContent.followed, contentOnly: true })), [thisContent]);
  const otherStore = useMemo(() => {
    if (other === PRESENT) {
      return new DesignStore({ parts: present.top.map((id) => store.part(id)), design: { version: 1, ...(present.off ? { off: true as const } : {}), ...(present.page === undefined ? {} : { page: present.page }), parts: Object.fromEntries(present.entries) } }, { contentOnly: true });
    }
    return otherContent === undefined ? null : new DesignStore(otherContent.value, { followed: otherContent.followed, contentOnly: true });
  }, [other, otherContent, present, store]);
  /** From the older to the newer: the present work is the newest, and the list has the newest first. */
  const thisIsOlder = other === PRESENT || versions.indexOf(version) > versions.findIndex(({ id }) => id === other);
  const comparison = useMemo(() => {
    if (thisStore === null || otherStore === null) {
      return null;
    }
    return thisIsOlder ? compareVersions(thisStore.doc, otherStore.doc) : compareVersions(otherStore.doc, thisStore.doc);
  }, [thisStore, otherStore, thisIsOlder]);
  const shownStore = side === "this" ? thisStore : otherStore;
  const shownIsOlder = (side === "this") === thisIsOlder;
  const shownName = side === "this" ? thisName : otherName;
  useEffect(() => {
    if (shownStore !== null && comparison !== null) {
      onView({ store: shownStore, title: shownName, changes: comparison.changes.filter(({ id }) => shownStore.doc.nodes.has(id)), show });
    }
  }, [shownStore, comparison, shownName, show, onView]);

  const olderDoc = (thisIsOlder ? thisStore : otherStore)?.doc;
  const newerDoc = (thisIsOlder ? otherStore : thisStore)?.doc;
  const restore = () => {
    setAsking(false);
    const command = thisStore === null ? null : restoreCommand(store.doc, thisStore.doc);
    if (command !== null && actions.run(command, { name: "restore", select: [] })) {
      onBack();
      actions.say(t("admin-design-said-restored", { version: thisName }));
      actions.focus("canvas");
    }
  };
  const count = (comparison?.changes.length ?? 0) + (comparison?.page === true ? 1 : 0);
  return (
    <div className="design-compare">
      <button type="button" className="design-link" onClick={onBack}>
        {t("admin-design-versions-all")}
      </button>
      <h3 ref={title} tabIndex={-1} className="design-compare__title">{thisName}</h3>
      <p className="design-panel__note">{[version.author ?? t("admin-design-version-nobody"), ...(version.message === "" ? [] : [version.message])].join(" · ")}</p>
      <label className="design-field">
        <span>{t("admin-design-compare-with")}</span>
        <select className="input" value={other} onChange={(event) => { setOther(event.target.value); setShow(null); setFailure(null); }}>
          <option value={PRESENT}>{t("admin-design-version-present")}</option>
          {versions.filter(({ id }) => id !== version.id).map((one) => (
            <option key={one.id} value={one.id}>{nameOf(one)}</option>
          ))}
        </select>
      </label>
      <fieldset className="design-compare__side">
        <legend>{t("admin-design-compare-shown")}</legend>
        {(["this", "other"] as const).map((which) => (
          <label key={which}>
            <input type="radio" name="design-compare-side" checked={side === which} onChange={() => { setSide(which); setShow(null); }} />
            <span>{which === "this" ? thisName : otherName}</span>
          </label>
        ))}
      </fieldset>
      {failure !== null && missing !== undefined && <p className="design-panel__note" role="alert">{t(FAILURES[failure])}</p>}
      {comparison === null && failure === null && <p className="design-panel__note" role="status">{t("admin-design-versions-loading")}</p>}
      {comparison !== null && olderDoc !== undefined && newerDoc !== undefined && (
        <>
          <p className="design-compare__count" role="status">{t("admin-design-compare-count", { count })}</p>
          <Button variant="primary" disabled={!store.mayDesign || (other === PRESENT && count === 0)} onClick={() => { setAsking(true); }}>
            {t("admin-design-restore")}
          </Button>
          {!store.mayDesign && <p className="design-panel__note">{t("admin-design-reason-content-only")}</p>}
          <ul className="design-changes">
            {comparison.page && <li className="design-changes__page">{t("admin-design-change-page")}</li>}
            {comparison.changes.map((change) => {
              const doc = change.in === "older" ? olderDoc : newerDoc;
              const isShown = shownStore?.doc.nodes.has(change.id) === true;
              return (
                <li key={change.id}>
                  <button
                    type="button"
                    data-how={change.added ? "added" : change.removed ? "removed" : change.moved ? "moved" : "changed"}
                    onClick={() => {
                      // A part that only the other version has: that one is shown.
                      if (!isShown) {
                        setSide((change.in === "older") === shownIsOlder ? side : side === "this" ? "other" : "this");
                      }
                      setShow({ id: change.id });
                    }}
                  >
                    <span>{fullName(t, doc, change.id)}</span>
                    <small>{howChanged(t, change)}</small>
                  </button>
                </li>
              );
            })}
          </ul>
        </>
      )}
      <ConfirmDialog open={asking} tone="primary" title={t("admin-design-restore-title")} message={t(present.follows ? "admin-design-restore-message-follows" : "admin-design-restore-message")} confirmLabel={t("admin-design-restore")} onCancel={() => { setAsking(false); }} onConfirm={restore} />
    </div>
  );
}
