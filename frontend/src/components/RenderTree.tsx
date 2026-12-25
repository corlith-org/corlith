import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { cx } from "../lib/cx";
import { own } from "../lib/own";
import { Away } from "./Away";
import { safeExternalUrl } from "../lib/url";
import type { RenderContext, RenderField, RenderNode, RenderSection, RenderTree } from "../types/contract";
import { CompositionView } from "./CompositionView";
import { Time } from "./display";
import { FormattedText, isSafeHtml } from "./FormattedText";
import type { PictureOptions } from "./parts/basic/drawing";
import { late } from "./parts/basic/late";

/**
 * One presented value, by kind: a fixed set of components. Text is always text; links only to
 * `http(s)` addresses (checked again here) or to the addresses the server sent (`urls`);
 * formatted text only from the server's sanitised `markup`, as {@link FormattedText}.
 * `picture`: how an image is shown.
 */
export function RenderedNode({ node, context, picture }: { node: RenderNode; context: RenderContext; picture?: PictureOptions }): ReactNode {
  switch (node.kind) {
    case "text":
      return node.multiline === true ? <span className="prewrap">{node.text}</span> : <>{node.text}</>;
    case "time":
      return <Time value={node.datetime} style={node.style} />;
    case "link": {
      const href = safeExternalUrl(node.href);
      return href === null ? (
        <>{node.text}</>
      ) : (
        <Away href={href}>{node.text}</Away>
      );
    }
    case "email":
      return <a href={`mailto:${encodeURIComponent(node.address).replace(/%40/g, "@")}`}>{node.address}</a>;
    case "item": {
      const url = node.link ? own(context.urls, node.id) : undefined;
      return url === undefined ? <>{node.title}</> : <Link href={url}>{node.title}</Link>;
    }
    case "markup": {
      const html: unknown = own(context.markup, node.key);
      return isSafeHtml(html) ? <FormattedText html={html} /> : null;
    }
    case "image": {
      const view = own(context.media, node.file);
      if (view === undefined || !view.image) {
        return null;
      }
      if (late.pictures) {
        return <late.pictures.Picture node={node} view={view} {...picture} />;
      }
      // Without sizes to choose from: what `Picture` draws then, too.
      const rendered = node.rendition === undefined ? undefined : own(view.renditions, node.rendition);
      return (
        <img
          className="entity-image"
          src={rendered ?? view.url}
          alt={node.alt}
          title={node.title}
          width={rendered === undefined ? (view.width ?? undefined) : undefined}
          height={rendered === undefined ? (view.height ?? undefined) : undefined}
        />
      );
    }
    case "file": {
      const view = own(context.media, node.file);
      return view === undefined ? null : (
        <a href={view.url} download={view.filename}>
          {view.filename}
        </a>
      );
    }
    case "code":
      return (
        <pre className="code-block">
          <code>{node.text}</code>
        </pre>
      );
    case "composition":
      return (
        <CompositionView
          parts={node.parts}
          styles={node.styles}
          context={context}
          leaf={(leaf, picture) => <RenderedNode node={leaf} context={context} picture={picture} />}
        />
      );
  }
}

function FieldLabel({ field }: { field: RenderField }) {
  // A designed page is not a value with a name: the field's label would stand over it.
  if (field.values.some((node) => node.kind === "composition" && node.styles !== undefined)) {
    return null;
  }
  switch (field.label_position) {
    case "top":
      return <div className="rendered-field__label">{field.label}</div>;
    case "beside":
      return <span className="rendered-field__label rendered-field__label--beside">{field.label}: </span>;
    case "screen_reader":
      return <span className="visually-hidden">{field.label}: </span>;
    case "none":
      return null;
  }
}

function RenderedField({ field, context }: { field: RenderField; context: RenderContext }) {
  const values = field.values.map((node, index) => <RenderedNode key={index} node={node} context={context} />);
  return (
    <div
      className={cx(
        "rendered-field",
        `rendered-field--${field.field}`,
        field.label_position === "beside" && "rendered-field--inline",
        field.emphasis !== undefined && field.emphasis !== "normal" && `rendered-field--${field.emphasis}`,
      )}
    >
      <FieldLabel field={field} />
      {field.multiple ? (
        <ul className="field-values">
          {values.map((value, index) => (
            // Values have no identity of their own; in a read-only list, position is.
            <li key={index}>{value}</li>
          ))}
        </ul>
      ) : (
        <span className="rendered-field__value">{values}</span>
      )}
      {field.note !== undefined && field.note !== "" && <p className="rendered-field__note">{field.note}</p>}
    </div>
  );
}

function RenderedSection({ section, context }: { section: RenderSection; context: RenderContext }) {
  return (
    <section
      className={cx("rendered-section", section.emphasis !== undefined && section.emphasis !== "normal" && `rendered-section--${section.emphasis}`)}
      aria-label={section.label}
    >
      <h2 className="rendered-section__label">{section.label}</h2>
      {section.note !== undefined && section.note !== "" && <p className="rendered-field__note">{section.note}</p>}
      {section.items.map((field) => (
        <RenderedField key={field.key} field={field} context={context} />
      ))}
    </section>
  );
}

/** An item as a presentation shows it: its fields and sections in order. */
export function RenderTreeView({ tree, context, className }: { tree: RenderTree; context: RenderContext; className?: string }) {
  if (tree.items.length === 0) {
    return null;
  }
  return (
    <div className={cx("rendered", `rendered--${tree.presentation}`, className)}>
      {tree.items.map((item) =>
        item.kind === "section" ? (
          <RenderedSection key={item.key} section={item} context={context} />
        ) : (
          <RenderedField key={item.key} field={item} context={context} />
        ),
      )}
    </div>
  );
}
