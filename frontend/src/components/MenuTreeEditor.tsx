import { useRef, useState } from "react";
import { countLinks, nextLinkId, removeLink, updateLink } from "../lib/menu-tree";
import type { MenuLinkInput, MenuLinkTarget, ValidationErrors } from "../types/contract";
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
  /** Content item id → its title, to label item links. */
  items: Record<string, { title: string; path: string; published: boolean }>;
  /** Validation errors: `links.<id>` is shown beside that link. */
  errors: ValidationErrors;
}

const EMPTY_DRAFT: LinkDraft = { title: "", target: { kind: "item", id: "" }, enabled: true };

function describeTarget(target: MenuLinkTarget, items: MenuTreeEditorProps["items"]): string {
  switch (target.kind) {
    case "item":
      return target.id === "" ? "No item chosen" : `Item: ${items[target.id]?.title ?? "an item you cannot see, or a missing one"}`;
    case "path":
      return `Page: ${target.path}`;
    case "url":
      return `Address: ${target.url}`;
  }
}

function linkName(link: MenuLinkInput, items: MenuTreeEditorProps["items"]): string {
  if (link.title !== "") {
    return link.title;
  }
  return link.target.kind === "item" ? (items[link.target.id]?.title ?? "Untitled link") : "Untitled link";
}

/**
 * Edit a menu as a tree with buttons only (the shared {@link TreeEditor}): every link can be
 * moved, edited and removed, and a link can be added at the end. A live region announces
 * every change.
 */
export function MenuTreeEditor({ links, onChange, maxDepth, maxLinks, items, errors }: MenuTreeEditorProps) {
  const [editing, setEditing] = useState<string | null>(null);
  const [announcement, setAnnouncement] = useState("");
  const [draft, setDraft] = useState<LinkDraft>(EMPTY_DRAFT);
  const root = useRef<HTMLDivElement>(null);
  useKeepFormUnsubmitted(root);
  const total = countLinks(links);

  const addLink = () => {
    const id = nextLinkId(links);
    onChange([...links, { id, title: draft.title.trim(), target: draft.target, enabled: draft.enabled, weight: links.length, children: [] }]);
    setAnnouncement(`${draft.title.trim() === "" ? "Link" : draft.title.trim()} added at the end of the top level.`);
    setDraft(EMPTY_DRAFT);
  };

  const canAdd = total < maxLinks && hasTarget(draft.target) && (draft.target.kind === "item" || draft.title.trim() !== "");

  return (
    <div ref={root} className="menu-editor">
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
      <p className="menu-editor__count">
        {total} of {maxLinks} links, up to {maxDepth} levels deep.
      </p>
      {links.length === 0 ? (
        <p className="empty-state">This menu has no links yet.</p>
      ) : (
        <TreeEditor
          nodes={links}
          onChange={onChange}
          maxDepth={maxDepth}
          noun="Link"
          name={(link) => linkName(link, items)}
          announce={setAnnouncement}
          error={(link) => errors[`links.${link.id}`]}
          summary={(link) => (
            <>
              {!link.enabled && <Badge tone="warning">Hidden</Badge>}
              <span className="menu-tree__target">{describeTarget(link.target, items)}</span>
            </>
          )}
          actions={(link) => {
            const name = linkName(link, items);
            const open = editing === link.id;
            return (
              <>
                <Button
                  data-node={link.id}
                  data-action="edit"
                  aria-label={`Edit: ${name}`}
                  aria-expanded={open}
                  onClick={() => {
                    setEditing(open ? null : link.id);
                  }}
                >
                  Edit
                </Button>
                {link.children.length === 0 ? (
                  <Button
                    data-node={link.id}
                    data-action="remove"
                    aria-label={`Remove: ${name}`}
                    onClick={() => {
                      onChange(removeLink(links, link.id));
                      setAnnouncement(`${name} removed.`);
                    }}
                  >
                    Remove
                  </Button>
                ) : (
                  <ConfirmAction
                    label="Remove"
                    ariaLabel={`Remove: ${name}`}
                    title={`Remove ${name}?`}
                    message={`The ${String(countLinks(link.children))} link(s) below it are removed too.`}
                    onConfirm={() => {
                      onChange(removeLink(links, link.id));
                      setAnnouncement(`${name} removed.`);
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
        <legend className="field__label">Add a link</legend>
        <MenuLinkFields idPrefix="new-link" value={draft} onChange={setDraft} />
        <Button variant="primary" disabled={!canAdd} onClick={addLink}>
          Add link
        </Button>
      </fieldset>
    </div>
  );
}
