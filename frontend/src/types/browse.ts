/** Browsing for plugins: `Admin/Plugins/Browse`, `Admin/Plugins/BrowsePlugin` and the line about
 * updates (docs/PAGES.md, "Browsing for plugins"). Every text of a plugin is plain text. */

import type { PluginWeight } from "./contract";

/** Why the last look brought no new list. */
export type BrowseProblem = { kind: "unreachable" } | { kind: "refused"; why: "no_keys" | "not_signed" | "older" | "changed" | "unreadable" };

/** What the site has of its catalogue. */
export interface BrowseShelf {
  enabled: boolean;
  /** The server's name, or a folder of the site's own server. */
  from: string;
  /** Another server is asked, and sees this one's address. */
  remote: boolean;
  /** An administrator let the site ask for the list. */
  opened: boolean;
  /** Whether it looks once a day; `null`: nobody answered yet. */
  daily: boolean | null;
  may_look_daily: boolean;
  looked_at: string | null;
  issued_at: string | null;
  problem: BrowseProblem | null;
  /** Nobody renewed the list for too long. */
  old: boolean;
  /** This build came without the keys of the official list, and asks nobody. */
  no_keys: boolean;
  has_list: boolean;
}

/** The key of the ledger: lost (`missing`), to be set by hand (`unset`), or all is well. */
export type LedgerKeyState = "missing" | "unset" | null;

export type BrowseMisfit = { kind: "interface"; needs: string } | { kind: "corlith"; needs: string };

/** Where a plugin stands on this site. */
export type BrowseState =
  /** `before`: it was here and was uninstalled. */
  | { kind: "available"; version: string; before: boolean }
  | { kind: "installed"; installed: string; enabled: boolean }
  | { kind: "update"; installed: string; version: string; security: boolean; other_publisher: boolean }
  /** `until`: Unix seconds; `null` when it waits for a review. */
  | { kind: "waiting"; installed: string; version: string; until: number | null; security: boolean }
  | { kind: "misfit"; misfit: BrowseMisfit }
  | { kind: "withdrawn"; reason: string }
  /** `name`: whom the list presents as its publisher. */
  | { kind: "untrusted"; publisher: string; name: string | null };

/** `by_key`: everything its publisher's key signed, not this version alone. */
export interface Withdrawn {
  reason: string;
  by_key: boolean;
}

export interface BrowseCard {
  id: string;
  name: string;
  summary: string;
  categories: string[];
  emblem: string | null;
  state: BrowseState;
  /** Why the installed version is no longer to be used. */
  withdrawn: Withdrawn | null;
}

export interface BrowseProps {
  shelf: BrowseShelf;
  ledger_key?: LedgerKeyState;
  query: { q: string; category: string; sort: "best" | "name" | "updated" | "newest"; show: "installed" | "" };
  categories: { name: string; count: number }[];
  plugins: BrowseCard[];
  /** Installed plugins the list does not have. */
  unlisted: { id: string; name: string; version: string }[];
  total: number;
  limit: number;
  offset: number;
}

export interface BrowseAsk {
  id: string;
  description: string;
  /** The group it stands in, as on the consent screen. */
  weight: PluginWeight;
}

/** A plugin this one needs, or works together with. */
export interface BrowseOther {
  id: string;
  name: string;
  range: string;
  needed: boolean;
  installed: string | null;
  /** The installed version is in the range. */
  fits: boolean;
  listed: boolean;
}

export interface BrowseVersion {
  version: string;
  released_at: string | null;
  news: string[];
  security: boolean;
  withdrawn: string | null;
  misfit: BrowseMisfit | null;
}

export interface BrowsePluginProps {
  shelf: BrowseShelf;
  ledger_key?: LedgerKeyState;
  plugin: {
    card: BrowseCard;
    author: string;
    license: string;
    /** Its page at the catalogue's site. */
    page: string | null;
    pictures: { src: string; alt: string }[];
    texts: { about: string[]; does: { title: string; points: string[] }[]; can: string[]; cannot: string[]; not_yet: string[]; then: string[] };
    /** The version Install brings, or the newest when none can be installed. */
    shown: { version: string; size: number; released_at: string | null; publisher: string; asks: BrowseAsk[] };
    others: BrowseOther[];
    versions: BrowseVersion[];
    more_versions: number;
  };
}

export interface PluginNewVersion {
  id: string;
  name: string;
  installed: string;
  version: string;
  security: boolean;
  until: string | null;
}

/** What is new for the installed plugins (`plugin_news` on the plugins page and the dashboard;
 * `null` when there is nothing, or for whoever may not administer plugins). */
export interface PluginNews {
  /** Whose list says so. */
  from: string;
  updates: PluginNewVersion[];
  waiting: PluginNewVersion[];
  withdrawn: ({ id: string; name: string; version: string } & Withdrawn)[];
}
