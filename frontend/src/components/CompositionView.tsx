import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { useLayout } from "../hooks/useLayout";
import { useT } from "../hooks/useMessages";
import { linkProblem } from "../lib/composition";
import { safeExternalUrl } from "../lib/url";
import { PluginDocument } from "./PluginDocument";
import type { Mark, RenderContext, RenderNode, Run, ShownPart } from "../types/contract";

/** Any address the server lets a run carry: checked again here before it becomes a link. */
const ANY_LINK = { schemes: ["http", "https", "mailto"], relative: true } as const;

const MARK_ELEMENTS: Record<Mark, (children: ReactNode) => ReactNode> = {
  strong: (children) => <strong>{children}</strong>,
  emphasis: (children) => <em>{children}</em>,
  code: (children) => <code>{children}</code>,
};

/** One run: escaped text in its marks, a link only when the address passes the checks. */
function RunView({ run }: { run: Run }) {
  const t = useT();
  let content: ReactNode = run.text;
  for (const mark of run.marks ?? []) {
    const wrap = Object.hasOwn(MARK_ELEMENTS, mark) ? MARK_ELEMENTS[mark] : undefined;
    if (wrap !== undefined) {
      content = wrap(content);
    }
  }
  const href = run.link;
  if (href === undefined || linkProblem(href, ANY_LINK, t) !== null) {
    return <>{content}</>;
  }
  if (href.startsWith("/")) {
    return <Link href={href}>{content}</Link>;
  }
  if (href.toLowerCase().startsWith("mailto:")) {
    return <a href={href}>{content}</a>;
  }
  const external = safeExternalUrl(href);
  return external === null ? (
    <>{content}</>
  ) : (
    <a href={external} rel="noopener noreferrer nofollow">
      {content}
    </a>
  );
}

/** Runs as inline content (line breaks kept). */
export function Runs({ runs }: { runs: readonly Run[] }) {
  return (
    <>
      {runs.map((run, index) => (
        // Runs have no identity of their own: position is theirs.
        <RunView key={index} run={run} />
      ))}
    </>
  );
}

const HEADINGS = ["h2", "h3", "h4", "h5", "h6"] as const;

function PartView({ part, context, leaf }: { part: ShownPart; context: RenderContext; leaf: (node: RenderNode) => ReactNode }): ReactNode {
  switch (part.part) {
    case "paragraph":
      return (
        <p className="composition__paragraph">
          <Runs runs={part.runs} />
        </p>
      );
    case "heading": {
      // The page title is the level-1 heading: a heading part is at least level 2.
      const Tag = HEADINGS[Math.min(Math.max(part.level, 2), 6) - 2] ?? "h2";
      return (
        <Tag className="composition__heading">
          <Runs runs={part.runs} />
        </Tag>
      );
    }
    case "list": {
      const items = part.items.map((item, index) => (
        <li key={index}>
          <Runs runs={item} />
        </li>
      ));
      return part.ordered ? <ol className="composition__list">{items}</ol> : <ul className="composition__list">{items}</ul>;
    }
    case "quote":
      return (
        <figure className="composition__quote">
          <blockquote>
            <Runs runs={part.runs} />
          </blockquote>
          {part.citation !== undefined && part.citation !== "" && <figcaption>{part.citation}</figcaption>}
        </figure>
      );
    case "code":
      return (
        <pre className="code-block composition__code" data-language={part.language}>
          <code>{part.text}</code>
        </pre>
      );
    case "separator":
      return <hr className="composition__separator" />;
    case "media":
      return (
        <figure className="composition__media">
          {leaf(part.node)}
          {part.caption !== undefined && part.caption.length > 0 && (
            <figcaption>
              <Runs runs={part.caption} />
            </figcaption>
          )}
        </figure>
      );
    case "embed":
      return <aside className="composition__embed">{leaf(part.node)}</aside>;
    case "columns":
      return (
        <div className="composition__columns" data-count={part.columns.length}>
          {part.columns.map((column, index) => (
            <div key={index} className="composition__column">
              <Parts parts={column} context={context} leaf={leaf} />
            </div>
          ))}
        </div>
      );
    case "group":
      return (
        <section className="composition__group" aria-label={part.label}>
          {part.label !== undefined && part.label !== "" && <p className="composition__group-label">{part.label}</p>}
          <Parts parts={part.parts} context={context} leaf={leaf} />
        </section>
      );
    case "piece":
      return <PluginPart pieceKey={part.key} />;
    case "table": {
      const [head, ...body] = part.header ? part.rows : [undefined, ...part.rows];
      return (
        <div className="composition__table-wrap">
          <table className="composition__table">
            {head !== undefined && (
              <thead>
                <tr>
                  {head.map((cell, index) => (
                    <th key={index} scope="col">
                      <Runs runs={cell} />
                    </th>
                  ))}
                </tr>
              </thead>
            )}
            <tbody>
              {body.map((row, rowIndex) =>
                row === undefined ? null : (
                  <tr key={rowIndex}>
                    {row.map((cell, index) => (
                      <td key={index}>
                        <Runs runs={cell} />
                      </td>
                    ))}
                  </tr>
                ),
              )}
            </tbody>
          </table>
        </div>
      );
    }
  }
}

/** A plugin's piece inside content: what it says comes with the page's layout. */
function PluginPart({ pieceKey }: { pieceKey: string }) {
  const parts = useLayout()?.parts;
  const piece = parts !== undefined && Object.hasOwn(parts, pieceKey) ? parts[pieceKey] : undefined;
  return piece?.document === undefined ? null : (
    <div className="composition__piece">
      <PluginDocument pluginId={piece.plugin} document={piece.document} />
    </div>
  );
}

function Parts({ parts, context, leaf }: { parts: readonly ShownPart[]; context: RenderContext; leaf: (node: RenderNode) => ReactNode }) {
  return (
    <>
      {parts.map((part, index) => (
        <PartView key={index} part={part} context={context} leaf={leaf} />
      ))}
    </>
  );
}

/**
 * A composition: each part by its kind's component, text always as text. Images, files and
 * embedded items are the render tree's own leaf nodes (`leaf`), resolved like any other.
 */
export function CompositionView({ parts, context, leaf }: { parts: readonly ShownPart[]; context: RenderContext; leaf: (node: RenderNode) => ReactNode }) {
  return (
    <div className="composition">
      <Parts parts={parts} context={context} leaf={leaf} />
    </div>
  );
}
