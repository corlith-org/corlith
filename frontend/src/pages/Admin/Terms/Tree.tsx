import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { Badge } from "../../../components/display";
import { FieldErrors } from "../../../components/Field";
import { PageHeader } from "../../../components/PageHeader";
import { TreeEditor } from "../../../components/TreeEditor";
import { useAppForm } from "../../../hooks/useAppForm";
import { countNodes, placements } from "../../../lib/tree";
import { contentUrl, newContentUrl, publicTermUrl, TERMS_URL, termSetUrl } from "../../../lib/routes";
import type { TermNode, TermsTreeProps, TermTreePayload } from "../../../types/contract";

/**
 * The terms of one set as a tree, rearranged with buttons only (move up, move down, indent,
 * outdent); saving stores every moved term's new parent and position.
 */
export default function TermsTree({ term_set, tree, hierarchical, max_depth, can_create, can_edit }: TermsTreeProps) {
  const form = useAppForm<{ tree: TermNode[] }>({ tree });
  const [announcement, setAnnouncement] = useState("");
  form.transform((data): TermTreePayload => ({ tree: placements(data.tree) }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", termSetUrl(term_set.name));
  };
  const total = countNodes(form.data.tree);
  return (
    <>
      <PageHeader
        title={`Terms: ${term_set.label}`}
        description={term_set.description || undefined}
        actions={
          <>
            {can_create && <ButtonLink href={newContentUrl("term", term_set.name)}>Add a term to {term_set.label}</ButtonLink>}
            <Link href={TERMS_URL}>All term sets</Link>
          </>
        }
      />
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
      {total === 0 ? (
        <p className="empty-state">This term set has no terms you can see yet.</p>
      ) : (
        <form className="form" onSubmit={onSubmit}>
          <p className="menu-editor__count">
            {total} terms{hierarchical ? `, up to ${String(max_depth)} levels deep` : ""}.
          </p>
          <FieldErrors id={form.error("tree").length > 0 ? "tree-error" : undefined} errors={form.error("tree")} />
          <TreeEditor<TermNode>
            nodes={form.data.tree}
            onChange={(next) => {
              form.set("tree", next);
            }}
            maxDepth={hierarchical ? max_depth : 1}
            noun="Term"
            name={(node) => node.title}
            announce={setAnnouncement}
            movable={can_edit && hierarchical}
            summary={(node) => (node.published ? null : <Badge tone="warning">Unpublished</Badge>)}
            actions={(node) => (
              <>
                <Link href={contentUrl("term", node.id, "edit")} aria-label={`Edit the term ${node.title}`}>
                  Edit
                </Link>{" "}
                <Link href={publicTermUrl(node.id)} aria-label={`View the page of ${node.title}`}>
                  View
                </Link>
              </>
            )}
          />
          {can_edit && hierarchical && (
            <div className="form__actions">
              <Button type="submit" variant="primary" disabled={form.processing}>
                Save the arrangement
              </Button>
            </div>
          )}
        </form>
      )}
    </>
  );
}
