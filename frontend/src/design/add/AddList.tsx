/**
 * The parts that can be added, the common ones first: Enter or a press adds one after the selected
 * part (or where "Add here" chose), dragging puts it anywhere. Typing finds parts by name and by
 * what else they are called; a star keeps one at the top; groups can be closed.
 */
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { TextInput } from "../../components/inputs";
import { useT } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import type { OfferedPart, Place } from "../../types/design";
import { useActionsState, useDesignActions } from "../move/actions";
import { dragParts, wasDragged, type DropTargets } from "../move/drag";
import { KindIcon } from "../move/icons";
import { usePrefs, usePrefsStore } from "../prefs/prefs";
import { useDesign, useDesignStore } from "../store/hooks";
import { placeText } from "../store/words";
import { GROUPS, offersOf, searchOffers, type Asking, type Offer } from "./make";

export interface AddListProps {
  offered: readonly OfferedPart[];
  targets: DropTargets;
  /** Ask what a part needs first, then add it; without a place, where the list would. */
  onAsk: (kind: Asking, place: Place | undefined) => void;
  /** The ready-made sections, where they can be put in: drawn for what is typed. */
  sections: ((query: string) => ReactNode) | null;
}

export function AddList({ offered, targets, onAsk, sections: ready }: AddListProps) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const prefs = usePrefs();
  const prefsStore = usePrefsStore();
  const addAt = useActionsState((state) => state.addAt);
  const doc = useDesign((state) => state.doc);
  const [query, setQuery] = useState("");
  const [chosen, setShows] = useState<"parts" | "sections">("parts");
  const shows = ready === null ? "parts" : chosen;
  /** The one entry in the tab order, by its key. */
  const [stop, setStop] = useState<string | null>(null);
  const list = useRef<HTMLUListElement>(null);
  const field = useRef<HTMLInputElement>(null);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- `t` is new each time and says the same.
  const offers = useMemo(() => offersOf(offered, t), [offered]);

  const looking = query.trim() !== "";
  const starred = offers.filter(({ key }) => prefs.favourites.includes(key));
  const sections = looking
    ? [{ name: "found", title: null, offers: searchOffers(offers, query) }]
    : [
        ...(starred.length === 0 ? [] : [{ name: "favourites", title: t("admin-design-group-favourites"), offers: starred }]),
        ...GROUPS.map(({ group, name }) => ({ name: group, title: t(name), offers: offers.filter((offer) => offer.group === group && !starred.includes(offer)) })),
      ].filter((section) => section.offers.length > 0);
  const isClosed = (name: string) => !looking && prefs.closed.includes(name);
  const shown = sections.flatMap((section) => (isClosed(section.name) ? [] : section.offers));
  const current = shown.some(({ key }) => key === stop) ? stop : (shown[0]?.key ?? null);

  useEffect(
    () =>
      actions.onFocus("left", () => {
        (list.current?.querySelector<HTMLElement>('.design-add__part[tabindex="0"]') ?? field.current)?.focus();
      }),
    [actions],
  );
  useEffect(() => {
    if (addAt !== null) {
      actions.focus("left");
    }
  }, [addAt, actions]);
  if (!store.mayDesign) {
    return <p className="design-panel__note">{t("admin-design-content-only")}</p>;
  }

  const add = (offer: Offer, place?: Place) => {
    if ("asks" in offer) {
      onAsk(offer.asks, place);
    } else if (actions.add(offer.make(store.ids(), t), place)) {
      setQuery("");
      actions.focus("canvas");
    }
  };
  const leave = () => {
    if (addAt !== null) {
      actions.stopAddingHere();
      actions.focus("canvas");
    }
  };
  /** Arrows go by what is beside, above and below on the screen: groups have rows of their own. */
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const buttons = [...(list.current?.querySelectorAll<HTMLElement>(".design-add__part") ?? [])];
    const at = buttons.indexOf(event.currentTarget);
    const go = (to: HTMLElement | undefined) => {
      event.preventDefault();
      to?.focus();
    };
    const row = (step: 1 | -1) => {
      const here = event.currentTarget.getBoundingClientRect();
      const further = (step === 1 ? buttons.slice(at + 1) : buttons.slice(0, at).reverse()).filter((button) => step * (button.getBoundingClientRect().top - here.top) > 1);
      const next = further[0]?.getBoundingClientRect().top;
      const line = further.filter((button) => Math.abs(button.getBoundingClientRect().top - (next ?? 0)) <= 1);
      const away = (button: HTMLElement) => Math.abs(button.getBoundingClientRect().left - here.left);
      return line.length === 0 ? buttons[at + step] : line.reduce((best, button) => (away(button) < away(best) ? button : best));
    };
    switch (event.key) {
      case "ArrowDown":
        go(row(1));
        break;
      case "ArrowUp":
        go(row(-1));
        break;
      case "ArrowRight":
      case "ArrowLeft":
        go(buttons[at + ((event.key === "ArrowRight") === (getComputedStyle(event.currentTarget).direction !== "rtl") ? 1 : -1)]);
        break;
      case "Home":
        go(buttons[0]);
        break;
      case "End":
        go(buttons.at(-1));
        break;
      case "Escape":
        leave();
        break;
      default:
        // A letter goes on in the field that finds parts.
        if (event.key.length === 1 && event.key !== " " && !event.ctrlKey && !event.metaKey && !event.altKey) {
          event.preventDefault();
          setQuery(query + event.key);
          field.current?.focus();
        }
    }
  };

  return (
    <>
      {ready !== null && (
        <div className="design-kinds" role="group" aria-label={t("admin-design-add-what")}>
          {(["parts", "sections"] as const).map((kind) => (
            <button key={kind} type="button" aria-pressed={shows === kind} onClick={() => { setShows(kind); }}>
              {t(kind === "parts" ? "admin-design-add-parts" : "admin-design-add-sections")}
            </button>
          ))}
        </div>
      )}
      <TextInput
        ref={field}
        type="search"
        className="design-add__find"
        aria-label={t(shows === "parts" ? "admin-design-add-find" : "admin-design-sections-find")}
        placeholder={t(shows === "parts" ? "admin-design-add-find" : "admin-design-sections-find")}
        value={query}
        onValueChange={setQuery}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            if (query === "") {
              leave();
            } else {
              setQuery("");
            }
          } else if (event.key === "ArrowDown") {
            event.preventDefault();
            actions.focus("left");
          } else if (event.key === "Enter" && !event.nativeEvent.isComposing && looking && shows === "parts" && shown[0] !== undefined) {
            event.preventDefault();
            add(shown[0]);
          }
        }}
      />
      <p className={cx("design-panel__note", addAt === null && "design-add__help")}>
        {addAt === null ? (
          t(shows === "parts" ? "admin-design-add-help" : "admin-design-sections-help")
        ) : (
          <>
            {t("admin-design-add-at", { place: placeText(t, doc, addAt) })}{" "}
            <button type="button" className="design-link" onClick={() => { actions.stopAddingHere(); }}>
              {t("admin-design-add-elsewhere")}
            </button>
          </>
        )}
      </p>
      {shows === "sections" && ready?.(query)}
      {shows === "parts" && (
      <>
      <p className={cx(looking && shown.length === 0 ? "design-panel__note" : "visually-hidden")} role="status">
        {looking ? t("admin-design-add-found", { count: shown.length }) : ""}
      </p>
      <ul ref={list} className="design-groups" aria-label={t("admin-design-parts-to-add")}>
        {sections.map((section) => (
          <li key={section.name}>
            {section.title !== null && (
              <button type="button" className="design-groups__title" aria-expanded={!isClosed(section.name)} onClick={() => { prefsStore.toggle("closed", section.name); }}>
                {section.title}
              </button>
            )}
            {!isClosed(section.name) && (
              <ul className="design-add" aria-label={section.title ?? t("admin-design-add-results")}>
                {section.offers.map((offer) => (
                  <li key={offer.key}>
                    <button
                      type="button"
                      className="design-add__part"
                      tabIndex={offer.key === current ? 0 : -1}
                      onFocus={() => { setStop(offer.key); }}
                      onKeyDown={onKeyDown}
                      onPointerDown={(event) => {
                        if (targets.current !== null) {
                          dragParts(event.nativeEvent, event.currentTarget, targets.current, {
                            moving: [],
                            label: offer.name,
                            drop: (place) => {
                              if (place !== null) {
                                add(offer, place);
                              }
                            },
                          });
                        }
                      }}
                      onClick={(event) => {
                        if (!wasDragged(event.currentTarget.ownerDocument)) {
                          add(offer);
                        }
                      }}
                    >
                      <KindIcon kind={offer.kind} />
                      <span>{offer.name}</span>
                    </button>
                    {/* Tab goes from a part to its star, and then on. */}
                    <button
                      type="button"
                      className="design-add__star"
                      tabIndex={offer.key === current ? 0 : -1}
                      aria-pressed={prefs.favourites.includes(offer.key)}
                      aria-label={t("admin-design-favourite", { name: offer.name })}
                      title={t("admin-design-favourite", { name: offer.name })}
                      onClick={() => {
                        prefsStore.toggle("favourites", offer.key);
                        setStop(offer.key);
                        // It is drawn anew in another group: focus goes with it.
                        requestAnimationFrame(() => {
                          list.current?.querySelector<HTMLElement>('.design-add__part[tabindex="0"] + .design-add__star')?.focus();
                        });
                      }}
                    >
                      <Star />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </li>
        ))}
      </ul>
      </>
      )}
    </>
  );
}

function Star() {
  return (
    <svg viewBox="0 0 20 20" width="14" height="14" stroke="currentColor" strokeWidth="1.500" strokeLinejoin="round" aria-hidden="true" focusable="false">
      <path d="m10 3 2.100 4.500 4.900.600-3.600 3.400.900 4.900L10 14l-4.300 2.400.900-4.900L3 8.100l4.900-.600z" />
    </svg>
  );
}
