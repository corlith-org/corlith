import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { useLayout } from "../hooks/useLayout";
import { useT } from "../hooks/useMessages";
import { linkProblem } from "../lib/links";
import { Away } from "./Away";
import { safeExternalUrl } from "../lib/url";
import { countedAs, PluginDocument } from "./PluginDocument";
import type { Mark, RenderContext, Run, ShownPart } from "../types/contract";
import type { PageStyles, ShownDesignedPart } from "../types/design";
import type { Leaf } from "./parts/basic/drawing";
import { isDesigned, late } from "./parts/basic/late";

/** Any address the server lets a run carry: checked again here before it becomes a link. */
const ANY_LINK = { schemes: ["http", "https", "mailto"], relative: true } as const;

const MARK_ELEMENTS: Record<Mark, (children: ReactNode) => ReactNode> = {
  strong: (children) => <strong>{children}</strong>,
  emphasis: (children) => <em>{children}</em>,
  code: (children) => <code>{children}</code>,
};

/** One run: escaped text (or `children`) in its marks, a link only when the address passes the checks. */
export function RunView({ run, children = run.text }: { run: Run; children?: ReactNode }) {
  const t = useT();
  let content: ReactNode = children;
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
  if (href.startsWith("/files/")) {
    // A file, not a page of the site.
    return <a href={href}>{content}</a>;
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
    <Away href={external}>{content}</Away>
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

/** What draws the insides of a part. */
export interface Inside {
  Runs: (props: { runs: readonly Run[] }) => ReactNode;
  leaf: Leaf;
  parts: (parts: readonly ShownPart[]) => ReactNode;
}

/** A part's elements. Designed pages put the look on what this returns (`parts/basic/Dressed.tsx`). */
export function drawPart(part: ShownPart, { Runs, leaf, parts }: Inside) {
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
        <Tag id={part.anchor} className="composition__heading">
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
              {parts(column)}
            </div>
          ))}
        </div>
      );
    case "group":
      return (
        <section className="composition__group" aria-label={part.label}>
          {part.label !== undefined && part.label !== "" && <p className="composition__group-label">{part.label}</p>}
          {parts(part.parts)}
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
export function PluginPart({ pieceKey }: { pieceKey: string }) {
  const parts = useLayout()?.parts;
  const piece = parts !== undefined && Object.hasOwn(parts, pieceKey) ? parts[pieceKey] : undefined;
  return piece?.document === undefined ? null : (
    <div className="composition__piece" data-counted={countedAs(piece)}>
      <PluginDocument pluginId={piece.plugin} document={piece.document} />
    </div>
  );
}

function PartView({ part, leaf }: { part: ShownPart; leaf: Leaf }) {
  return drawPart(part, { Runs, leaf, parts: (parts) => <Parts parts={parts} leaf={leaf} /> });
}

function Parts({ parts, leaf }: { parts: readonly ShownPart[]; leaf: Leaf }) {
  return (
    <>
      {parts.map((part, index) => (
        <PartView key={index} part={part} leaf={leaf} />
      ))}
    </>
  );
}

/**
 * A composition: each part by its kind's component, text always as text. Images, files and
 * embedded items are the render tree's own leaf nodes (`leaf`), resolved like any other. One with
 * a design is drawn by a chunk of its own, which `partsOf` fetches first.
 */
export function CompositionView({ styles, ...props }: { styles?: PageStyles; parts: readonly (ShownPart | ShownDesignedPart)[]; context: RenderContext; leaf: Leaf }) {
  return late.designed && isDesigned(props.parts, styles) ? (
    <late.designed.Composition {...props} />
  ) : (
    <div className="composition">
      <Parts parts={props.parts as readonly ShownPart[]} leaf={props.leaf} />
    </div>
  );
}
