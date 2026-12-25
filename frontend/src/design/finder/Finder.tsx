/**
 * One field that finds everything: parts of the page, what can be done, parts to add, other
 * content and the pages of the admin. Focus stays in the field; the arrows choose in the list.
 */
import { useDeferredValue, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { TextInput } from "../../components/inputs";
import { fetchCandidates, referenceSearchUrl, SEARCH_DELAY } from "../../components/ReferencePicker";
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { contentUrl } from "../../lib/routes";
import type { MenuItem, ReferenceCandidate } from "../../types/contract";
import type { DesignEditProps } from "../../types/design";
import type { Offer } from "../add/make";
import { useDesignActions } from "../move/actions";
import { KindIcon } from "../move/icons";
import { inOrderOfPage } from "../store/document";
import { useDesignStore } from "../store/hooks";
import { fullName, KIND_NAMES, whereText, wordsOf } from "../store/words";

/** Something that can be done, by its name. */
export interface FinderCommand {
  name: string;
  label: string;
  keys?: string;
  run: () => void;
}

interface Entry {
  key: string;
  label: string;
  detail?: string;
  icon?: ReactNode;
  /** What it is found by; the label otherwise. */
  words?: string;
  run: () => void;
}

const MOST_EACH = 8;

const SECTIONS = {
  parts: messageId("admin-design-find-parts"),
  commands: messageId("admin-design-find-commands"),
  add: messageId("admin-design-find-add"),
  content: messageId("admin-design-find-content"),
  admin: messageId("admin-design-find-admin"),
} as const;
type Section = keyof typeof SECTIONS;

const plain = (text: string) => text.toLocaleLowerCase().normalize("NFD").replace(/\p{M}/gu, "");

/** The entries that have every word of `query`, those that begin with it first. */
function matching(entries: readonly Entry[], query: string): Entry[] {
  const wanted = plain(query).split(/\s+/).filter(Boolean);
  const found = entries.filter((entry) => {
    const words = plain(`${entry.label} ${entry.words ?? ""}`);
    return wanted.every((word) => words.includes(word));
  });
  const begins = (entry: Entry) => plain(entry.label).startsWith(wanted[0] ?? "");
  return [...found.filter(begins), ...found.filter((entry) => !begins(entry))].slice(0, MOST_EACH);
}

/** Every page of the admin's menu that has an address of its own, with what holds it. */
function pagesOf(menu: readonly MenuItem[], holder?: string): { label: string; href: string; holder?: string }[] {
  return menu.flatMap(({ label, href, children = [] }) => [{ label, href, ...(holder === undefined ? {} : { holder }) }, ...pagesOf(children, label)]);
}

export interface FinderProps {
  item: DesignEditProps["item"];
  menu: readonly MenuItem[];
  /** What can be done now, asked for when the finder opens. */
  commands: () => readonly FinderCommand[];
  offers: readonly Offer[];
  onAdd: (offer: Offer) => void;
  /** Go to another page of the admin, with the work kept. */
  onGo: (href: string) => void;
  onClose: () => void;
}

export function Finder({ item, menu, commands, offers, onAdd, onGo, onClose }: FinderProps) {
  const t = useT();
  const id = useId();
  const store = useDesignStore();
  const actions = useDesignActions();
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const [content, setContent] = useState<{ query: string; items: ReferenceCandidate[] | null } | null>(null);
  const looked = useDeferredValue(query.trim());
  const list = useRef<HTMLDivElement>(null);
  const { doc } = store;

  useEffect(() => {
    if (looked === "") {
      return;
    }
    const stop = new AbortController();
    const timer = setTimeout(() => {
      void fetchCandidates(referenceSearchUrl(item.entity_type, [], { q: looked }), stop.signal).then((items) => {
        if (!stop.signal.aborted) {
          setContent({ query: looked, items });
        }
      });
    }, SEARCH_DELAY);
    return () => {
      clearTimeout(timer);
      stop.abort();
    };
  }, [looked, item.entity_type]);

  const all = useMemo(() => {
    const parts = inOrderOfPage(doc).map((part): Entry => {
      const node = doc.nodes.get(part);
      const kind = node?.part.kind ?? "box";
      return {
        key: part,
        label: fullName(t, doc, part),
        detail: whereText(t, doc, part),
        icon: <KindIcon kind={kind} />,
        words: `${t(KIND_NAMES[kind])} ${node === undefined ? "" : wordsOf(node.part)}`,
        run: () => {
          actions.choose(part);
          actions.focus("canvas");
        },
      };
    });
    return {
      parts,
      commands: commands().map(({ name, label, keys, run }): Entry => ({ key: name, label, ...(keys === undefined ? {} : { detail: keys }), run })),
      add: store.mayDesign ? offers.map((offer): Entry => ({ key: offer.key, label: t("admin-design-find-add-one", { name: offer.name }), icon: <KindIcon kind={offer.kind} />, words: offer.words, run: () => { onAdd(offer); } })) : [],
      admin: pagesOf(menu).map(({ label, href, holder }): Entry => ({ key: href, label, ...(holder === undefined ? {} : { detail: holder }), run: () => { onGo(href); } })),
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `t` is new each time and says the same; the rest is as it was when the dialog opened.
  }, [doc]);
  const items = content !== null && content.query === looked ? (content.items ?? []) : [];
  const sections: { section: Section; entries: Entry[] }[] = (
    looked === ""
      ? [{ section: "commands" as const, entries: all.commands }]
      : [
          { section: "commands" as const, entries: matching(all.commands, looked) },
          { section: "parts" as const, entries: matching(all.parts, looked) },
          { section: "add" as const, entries: matching(all.add, looked) },
          {
            section: "content" as const,
            entries: items
              .filter((one) => one.id !== item.id)
              .slice(0, MOST_EACH)
              .map((one): Entry => ({ key: one.id, label: one.title, detail: t(one.published ? "common-published" : "common-unpublished"), run: () => { onGo(one.subtype === item.subtype ? contentUrl(item.entity_type, one.id, "design") : contentUrl(item.entity_type, one.id)); } })),
          },
          { section: "admin" as const, entries: matching(all.admin, looked) },
        ]
  ).filter(({ entries }) => entries.length > 0);
  const shown = sections.flatMap(({ entries }) => entries);
  const current = Math.min(at, Math.max(0, shown.length - 1));
  const searching = looked !== "" && content?.query !== looked;
  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [current, looked]);
  const choose = (entry: Entry | undefined) => {
    if (entry !== undefined) {
      onClose();
      // Once the dialog has given focus back: what is chosen may put it elsewhere.
      requestAnimationFrame(entry.run);
    }
  };
  let number = -1;
  return (
    <Dialog open title={t("admin-design-find")} className="design-finder" onClose={onClose} footer={<Button onClick={onClose}>{t("admin-design-close-dialog")}</Button>}>
      <TextInput
        role="combobox"
        aria-expanded={shown.length > 0}
        aria-controls={`${id}-list`}
        aria-autocomplete="list"
        aria-activedescendant={shown.length > 0 ? `${id}-${current}` : undefined}
        aria-label={t("admin-design-find-label")}
        placeholder={t("admin-design-find-label")}
        autoComplete="off"
        spellCheck={false}
        value={query}
        onValueChange={(text) => {
          setQuery(text);
          setAt(0);
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            setAt(shown.length === 0 ? 0 : (current + (event.key === "ArrowDown" ? 1 : shown.length - 1)) % shown.length);
          } else if (event.key === "Enter" && !event.nativeEvent.isComposing) {
            event.preventDefault();
            choose(shown[current]);
          }
        }}
      />
      <p className={shown.length === 0 && !searching ? "design-panel__note" : "visually-hidden"} role="status">
        {searching ? "" : t("admin-design-find-count", { count: shown.length })}
      </p>
      {content?.query === looked && content.items === null && <p className="design-panel__note">{t("admin-design-find-content-failed")}</p>}
      <div ref={list} id={`${id}-list`} role="listbox" aria-label={t("admin-design-find-results")} className="design-finder__list">
        {sections.map(({ section, entries }) => (
          <div key={section} role="group" aria-labelledby={`${id}-${section}`}>
            <div id={`${id}-${section}`} role="presentation" className="design-finder__section">{t(SECTIONS[section])}</div>
            {entries.map((entry) => {
              number += 1;
              const index = number;
              return (
                // The field has the focus and the keys: an option is for the pointer.
                // eslint-disable-next-line jsx-a11y/click-events-have-key-events -- see above.
                <div
                  key={entry.key}
                  id={`${id}-${index}`}
                  role="option"
                  tabIndex={-1}
                  aria-selected={index === current}
                  className="design-finder__entry"
                  onPointerMove={() => { if (index !== current) { setAt(index); } }}
                  onClick={() => { choose(entry); }}
                >
                  {entry.icon}
                  <span className="design-finder__label">{entry.label}</span>
                  {entry.detail !== undefined && <small>{entry.detail}</small>}
                </div>
              );
            })}
          </div>
        ))}
      </div>
    </Dialog>
  );
}
