import { useRef, useState } from "react";
import { useT, type Translate } from "../hooks/useMessages";
import { countLinks, nextLinkId, removeLink, updateLink } from "../lib/menu-tree";
import type { MenuLinkInput, MenuLinkTarget, MenusFormProps, ValidationErrors } from "../types/contract";
import { Button } from "./Button";
import { ConfirmAction } from "./Dialog";
import { Badge } from "./display";
import { hasTarget, MenuLinkFields, type LinkDraft } from "./MenuLinkFields";
import { TreeEditor, useKeepFormUnsubmitted } from "./TreeEditor";

export interface MenuTreeEditorProps {
  links: MenuLinkInput[];
  onChange: (links: MenuLinkInput[]) => void;
  /** Deepest nesting allowed (the top level is depth 1). */
  maxDepth: number;
  maxLinks: number;
  /** Content item or term id → its title, to label item and term links. */
  items: MenusFormProps["items"];
  /** Validation errors: `links.<id>` is shown beside that link. */
  errors: ValidationErrors;
}

const EMPTY_DRAFT: LinkDraft = { title: "", target: { kind: "item", id: "" }, enabled: true };

/** The item or term a target names, when the editor may see it. */
function linkedItem(target: MenuLinkTarget, items: MenuTreeEditorProps["items"]) {
  if (target.kind !== "item" && target.kind !== "term") {
    return undefined;
  }
  const name = target.id.startsWith("key:") ? `${target.kind === "item" ? "content" : "term"}/${target.id}` : target.id;
  return Object.hasOwn(items, name) ? items[name] : undefined;
}

/** What to say of an item or a term the editor cannot see: the key, where the link names one. */
function unseen(id: string, t: Translate): string {
  return id.startsWith("key:") ? t("admin-menus-key-missing", { key: id }) : t("admin-menus-item-missing");
}

function describeTarget(target: MenuLinkTarget, items: MenuTreeEditorProps["items"], t: Translate): string {
  switch (target.kind) {
    case "item":
      return target.id === "" ? t("admin-menus-no-item") : t("admin-menus-item", { title: linkedItem(target, items)?.title ?? unseen(target.id, t) });
    case "term":
      return target.id === "" ? t("admin-menus-no-term") : t("admin-menus-term-link", { title: linkedItem(target, items)?.title ?? unseen(target.id, t) });
    case "path":
      return t("admin-menus-page", { path: target.path });
    case "url":
      return t("admin-menus-address", { url: target.url });
  }
}

function linkName(link: MenuLinkInput, items: MenuTreeEditorProps["items"], t: Translate): string {
  if (link.title !== "") {
    return link.title;
  }
  return linkedItem(link.target, items)?.title ?? t("admin-menus-untitled");
}

/**
 * Edit a menu as a tree with buttons only (the shared {@link TreeEditor}): every link can be
 * moved, edited and removed, and a link can be added at the end. A live region announces
 * every change.
 */
export function MenuTreeEditor({ links, onChange, maxDepth, maxLinks, items, errors }: MenuTreeEditorProps) {
  const t = useT();
  const [editing, setEditing] = useState<string | null>(null);
  const [announcement, setAnnouncement] = useState("");
  const [draft, setDraft] = useState<LinkDraft>(EMPTY_DRAFT);
  const root = useRef<HTMLDivElement>(null);
  useKeepFormUnsubmitted(root);
  const total = countLinks(links);

  const addLink = () => {
    const id = nextLinkId(links);
    onChange([...links, { id, title: draft.title.trim(), target: draft.target, enabled: draft.enabled, position: links.length, children: [] }]);
    setAnnouncement(t("admin-menus-added", { name: draft.title.trim() === "" ? t("admin-menus-link") : draft.title.trim() }));
    setDraft(EMPTY_DRAFT);
  };

  const canAdd = total < maxLinks && hasTarget(draft.target) && (draft.target.kind === "item" || draft.target.kind === "term" || draft.title.trim() !== "");

  return (
    <div ref={root} className="menu-editor">
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
      <p className="menu-editor__count">
        {t("admin-menus-count", { total, max: maxLinks, depth: maxDepth })}
      </p>
      {links.length === 0 ? (
        <p className="empty-state">{t("admin-menus-no-links")}</p>
      ) : (
        <TreeEditor
          nodes={links}
          onChange={onChange}
          maxDepth={maxDepth}
          noun={t("admin-menus-link")}
          name={(link) => linkName(link, items, t)}
          announce={setAnnouncement}
          error={(link) => errors[`links.${link.id}`]}
          summary={(link) => (
            <>
              {!link.enabled && <Badge tone="warning">{t("admin-menus-hidden")}</Badge>}
              <span className="menu-tree__target">{describeTarget(link.target, items, t)}</span>
            </>
          )}
          actions={(link) => {
            const name = linkName(link, items, t);
            const open = editing === link.id;
            return (
              <>
                <Button
                  data-node={link.id}
                  data-action="edit"
                  aria-label={t("admin-menus-edit-link", { name })}
                  aria-expanded={open}
                  onClick={() => {
                    setEditing(open ? null : link.id);
                  }}
                >
                  {t("common-edit")}
                </Button>
                {link.children.length === 0 ? (
                  <Button
                    data-node={link.id}
                    data-action="remove"
                    aria-label={t("admin-menus-remove-link", { name })}
                    onClick={() => {
                      onChange(removeLink(links, link.id));
                      setAnnouncement(t("admin-menus-removed", { name }));
                    }}
                  >
                    {t("common-remove")}
                  </Button>
                ) : (
                  <ConfirmAction
                    label={t("common-remove")}
                    ariaLabel={t("admin-menus-remove-link", { name })}
                    title={t("admin-menus-remove-title", { name })}
                    message={t("admin-menus-remove-message", { count: countLinks(link.children) })}
                    onConfirm={() => {
                      onChange(removeLink(links, link.id));
                      setAnnouncement(t("admin-menus-removed", { name }));
                    }}
                  />
                )}
              </>
            );
          }}
          details={(link) =>
            editing === link.id && (
              <div className="menu-tree__edit">
                <MenuLinkFields
                  idPrefix={`edit-${link.id}`}
                  value={{ title: link.title, target: link.target, enabled: link.enabled }}
                  keyTitle={"id" in link.target ? (linkedItem(link.target, items)?.title ?? unseen(link.target.id, t)) : undefined}
                  onChange={(value) => {
                    onChange(updateLink(links, link.id, (current) => ({ ...current, ...value })));
                  }}
                />
              </div>
            )
          }
        />
      )}
      <fieldset className="field fieldset menu-editor__add">
        <legend className="field__label">{t("admin-menus-add-link")}</legend>
        <MenuLinkFields idPrefix="new-link" value={draft} onChange={setDraft} />
        <Button variant="primary" disabled={!canAdd} onClick={addLink}>
          {t("admin-menus-add-link-button")}
        </Button>
      </fieldset>
    </div>
  );
}
