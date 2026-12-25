import { Link, router } from "@inertiajs/react";
import { useEffect, useId, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { useT } from "../hooks/useMessages";
import { useCurrentUrl } from "../hooks/useShared";
import { pathOf } from "../lib/url";
import type { MenuGroup, MenuItem } from "../types/contract";

type Entry = MenuItem | MenuGroup;

function hrefs(items: readonly Entry[]): string[] {
  return items.flatMap((item) => [...(item.href === undefined ? [] : [item.href]), ...hrefs(item.children ?? [])]);
}

/** Whatever page of a plugin is open, the plugin's entry stands for it: `/plugins/<id>/`. */
function covered(href: string): string {
  const path = pathOf(href);
  return /^\/plugins\/[^/]+\//.exec(path)?.[0] ?? path;
}

/** The menu href that best matches `url`: exact, else the longest prefix ending at a `/`. */
export function activeHref(items: readonly Entry[], url: string): string | null {
  const path = pathOf(url);
  let best: string | null = null;
  for (const href of hrefs(items)) {
    const target = covered(href);
    const matches = path === target || path.startsWith(target.endsWith("/") ? target : `${target}/`);
    if (matches && (best === null || target.length > covered(best).length)) {
      best = href;
    }
  }
  return best;
}

// Folding -------------------------------------------------------------------------------------

/** Where the whole menu does not fit: on a telephone, zoomed in, and in a window that is not tall. */
export const LITTLE_ROOM = "(max-width: 48rem), (max-height: 60rem)";

const room = (): MediaQueryList | undefined => (typeof window.matchMedia === "function" ? window.matchMedia(LITTLE_ROOM) : undefined);

function watchRoom(tell: () => void): () => void {
  const list = room();
  list?.addEventListener("change", tell);
  return () => list?.removeEventListener("change", tell);
}

/** What was opened last, and the group of the page it was opened on; kept in this browser alone. */
interface Choice {
  at: string;
  open: string;
}

const OPEN_KEY = "corlith-menu-open";

function kept(): Choice | null {
  try {
    const [at, open] = (window.localStorage.getItem(OPEN_KEY) ?? "").split(":");
    return at === undefined || open === undefined ? null : { at, open };
  } catch {
    // Storage may be refused: the page's own group is open.
    return null;
  }
}

/**
 * The one open group. That is the group of the page, until another is opened (or it is closed):
 * then that one, for as long as the pages stay in the same group. A page in no group changes nothing.
 */
function useOpenGroup(here: string): [string, (group: string) => void] {
  const [choice, setChoice] = useState(kept);
  let now = choice;
  if (here !== "" && choice?.at !== here) {
    now = { at: here, open: here };
    setChoice(now);
  }
  const value = now === null ? null : `${now.at}:${now.open}`;
  useEffect(() => {
    if (value !== null) {
      try {
        window.localStorage.setItem(OPEN_KEY, value);
      } catch {
        // Not kept.
      }
    }
  }, [value]);
  return [
    now?.open ?? "",
    (open) => {
      setChoice({ at: here === "" ? (now?.at ?? "") : here, open });
    },
  ];
}

// The menu ------------------------------------------------------------------------------------

/** Plugins' pages in sight before the rest is folded. One more is no reason to fold. */
export const PLUGINS_IN_SIGHT = 8;

function PluginPages({ group, active }: { group: MenuGroup; active: string | null }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const folds = group.children.length > PLUGINS_IN_SIGHT + 1;
  const shown = !folds || all ? group.children : group.children.filter((item, at) => at < PLUGINS_IN_SIGHT || item.href === active);
  return (
    <>
      <MenuList id="menu-plugin-pages" labelledBy="menu-plugins" items={shown} active={active} />
      {folds && (
        <button
          type="button"
          className="menu__link menu__more"
          aria-expanded={all}
          aria-controls="menu-plugin-pages"
          onClick={() => {
            setAll(!all);
          }}
        >
          {all ? t("admin-shell-plugins-fewer") : t("admin-shell-plugins-more", { count: group.children.length - shown.length })}
        </button>
      )}
    </>
  );
}

function MenuList({ items, active, id, labelledBy }: { items: readonly MenuItem[]; active: string | null; id?: string; labelledBy?: string }) {
  return (
    <ul id={id} className="menu" aria-labelledby={labelledBy}>
      {items.map((item) => (
        <MenuEntry key={`${item.href}-${item.label}`} item={item} active={active} />
      ))}
    </ul>
  );
}

function MenuEntry({ item, active }: { item: MenuItem; active: string | null }) {
  return (
    <li className="menu__item">
      <Link href={item.href} className="menu__link" aria-current={item.href === active ? "page" : undefined}>
        {item.label}
      </Link>
      {item.children && item.children.length > 0 && <MenuList items={item.children} active={active} />}
    </li>
  );
}

interface GroupProps {
  group: MenuGroup;
  active: string | null;
  /** `null` where there is room for all of them: then it is a heading and nothing folds. */
  open: boolean | null;
  /** Whether the page on the screen is in it. */
  here: boolean;
  onToggle: () => void;
}

function Group({ group, active, open, here, onToggle }: GroupProps) {
  const heading = `menu-${group.group}`;
  const body = `${heading}-body`;
  const button = useRef<HTMLButtonElement>(null);
  const pressed = useRef(false);
  // Another group closed above it: what was pressed stays in sight.
  useEffect(() => {
    if (pressed.current) {
      pressed.current = false;
      button.current?.scrollIntoView({ block: "nearest" });
    }
  }, [open]);
  return (
    <li className="menu__item menu__group">
      <h2 id={heading} className="menu__heading">
        {open === null ? (
          group.label
        ) : (
          <button
            ref={button}
            type="button"
            className="menu__fold"
            aria-expanded={open}
            aria-controls={body}
            aria-current={here && !open ? "true" : undefined}
            onClick={() => {
              pressed.current = true;
              onToggle();
            }}
          >
            {group.label}
          </button>
        )}
      </h2>
      <div id={body} hidden={open === false}>
        {group.group === "plugins" ? <PluginPages group={group} active={active} /> : <MenuList labelledBy={heading} items={group.children} active={active} />}
      </div>
    </li>
  );
}

/** The administration's menu: the entries that stand alone, then the groups. */
export function AdminMenu({ menu }: { menu: readonly Entry[] }) {
  const active = activeHref(menu, useCurrentUrl());
  const folds = useSyncExternalStore(watchRoom, () => room()?.matches ?? false, () => false);
  const here = menu.find((item): item is MenuGroup => item.href === undefined && item.group !== "own" && active !== null && hrefs(item.children).includes(active));
  const [open, setOpen] = useOpenGroup(here?.group ?? "");
  return (
    <ul className="menu">
      {menu.map((item) => {
        if (item.href !== undefined) {
          return <MenuEntry key={`${item.href}-${item.label}`} item={item} active={active} />;
        }
        return item.group === "own" ? null : (
          <Group
            key={item.group}
            group={item}
            active={active}
            open={folds ? open === item.group : null}
            here={item === here}
            onToggle={() => {
              setOpen(open === item.group ? "" : item.group);
            }}
          />
        );
      })}
    </ul>
  );
}

/** What is one's own, behind one's name in the top bar; the name alone when nothing is. */
export function OwnMenu({ menu, children }: { menu: readonly Entry[]; children: ReactNode }) {
  const id = useId();
  const active = activeHref(menu, useCurrentUrl());
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  useEffect(
    () =>
      router.on("navigate", () => {
        setOpen(false);
      }),
    [],
  );
  const own = menu.find((item): item is MenuGroup => item.href === undefined && item.group === "own");
  if (own === undefined) {
    return <span>{children}</span>;
  }
  return (
    // Leaving it with the keyboard or the pointer closes it, and so does Escape. It can hold the
    // focus itself, since a link pressed in Safari takes none: that press is not leaving.
    // eslint-disable-next-line jsx-a11y/no-static-element-interactions
    <div
      className="topbar__own"
      tabIndex={-1}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) {
          setOpen(false);
        }
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape" && open) {
          setOpen(false);
          button.current?.focus();
        }
      }}
    >
      <button
        ref={button}
        type="button"
        className="btn btn--ghost topbar__name"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => {
          setOpen(!open);
        }}
      >
        <span>{children}</span>
      </button>
      <nav id={id} aria-label={own.label} className="topbar__own-menu" hidden={!open}>
        <MenuList items={own.children} active={active} />
      </nav>
    </div>
  );
}
