import type { ContentFormProps, ContentPayload } from "../types/contract";

/** What the content form edits besides the item itself: its address, page metadata and menu link. */
export interface ContentExtras {
  /** `null`: the item has no address (not a content item, or not offered). */
  path: { alias: string; manual: boolean } | null;
  meta: { title: string; description: string; noindex: boolean } | null;
  /** `null`: the user may not manage menus. `parent` is a link id, "" for the top level. */
  menu: { enabled: boolean; menu: string; parent: string; title: string } | null;
}

type ExtrasProps = Pick<ContentFormProps, "path" | "meta" | "menus" | "menu_link">;

export function initialExtras({ path, meta, menus, menu_link }: ExtrasProps): ContentExtras {
  return {
    path: path ? { alias: path.alias, manual: path.manual } : null,
    meta: meta ? { title: meta.title, description: meta.description, noindex: meta.noindex } : null,
    menu: menus
      ? {
          enabled: menu_link != null,
          menu: menu_link?.menu ?? menus[0]?.name ?? "",
          parent: menu_link?.parent ?? "",
          title: menu_link?.title ?? "",
        }
      : null,
  };
}

/** The request fields for `extras`: `path`, `meta` and `menu` only where they apply, `menu: null` removes the link. */
export function extrasPayload(extras: ContentExtras, menuLink: ContentFormProps["menu_link"], itemTitle: string): Pick<ContentPayload, "path" | "meta" | "menu"> {
  const payload: Pick<ContentPayload, "path" | "meta" | "menu"> = {};
  if (extras.path !== null) {
    payload.path = extras.path;
  }
  if (extras.meta !== null) {
    payload.meta = extras.meta;
  }
  if (extras.menu !== null) {
    if (extras.menu.enabled) {
      const title = extras.menu.title.trim();
      payload.menu = {
        menu: extras.menu.menu,
        parent: extras.menu.parent === "" ? null : extras.menu.parent,
        title: title === "" ? itemTitle.trim() : title,
      };
    } else if (menuLink != null) {
      payload.menu = null;
    }
  }
  return payload;
}
