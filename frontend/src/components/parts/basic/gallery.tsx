/** Galleries, and two pictures compared. */
import { useT } from "../../../hooks/useMessages";
import { LargeLink, type Of, type PartProps } from ".";
import { Compared } from "./Compared";
import { fileOf } from "./drawing";
import { Picture } from "./Picture";
import type { LargeItem } from "./Viewer";

function Gallery({ part, drawing, root, behind }: PartProps<Of<"gallery">>) {
  const t = useT();
  const shown = part.items.flatMap((item) => {
    const view = fileOf(drawing.context, item.file);
    const node = { kind: "image" as const, file: item.file, alt: item.alt };
    return view?.image === true ? [{ node, view, caption: item.caption && item.caption.length > 0 ? <drawing.Runs runs={item.caption} /> : undefined }] : [];
  });
  const large: LargeItem[] = shown;
  const areas = part.look?.areas;
  const list = (from: number, to: number, attributes: { className: string }) => (
    <ul {...attributes}>
      {shown.slice(from, to).map(({ node, view, caption }, index) => {
        const picture = <Picture node={node} view={view} className={areas?.picture} share={drawing.share / 3} late stretches />;
        return (
          <li key={index}>
            <figure>
              {part.opens_large === true ? (
                <LargeLink items={large} at={from + index} href={view.url} className="part-picture-link" aria-label={node.alt === "" ? t("parts-larger") : `${t("parts-larger")}: ${node.alt}`}>
                  {picture}
                </LargeLink>
              ) : (
                picture
              )}
              {caption !== undefined && <figcaption className={areas?.caption}>{caption}</figcaption>}
            </figure>
          </li>
        );
      })}
    </ul>
  );
  const first = part.at_first ?? shown.length;
  const { className, ...outer } = root;
  if (behind === undefined && first >= shown.length) {
    return <div {...outer}>{list(0, shown.length, { className })}</div>;
  }
  return (
    <div {...outer} className="part-backed">
      {behind}
      {list(0, first, { className })}
      {first < shown.length && (
        <details className="part-more">
          <summary>{t("parts-more")}</summary>
          {list(first, shown.length, { className })}
        </details>
      )}
    </div>
  );
}

/** One picture over the other; beside each other where no scripts run (`scripting: none` in the stylesheet). */
function Compare({ part, drawing, root }: PartProps<Of<"compare">>) {
  const t = useT();
  const before = fileOf(drawing.context, part.before.file);
  const after = fileOf(drawing.context, part.after.file);
  if (before?.image !== true || after?.image !== true) {
    return null;
  }
  const side = ({ file, alt, label }: typeof part.before, view: typeof before) => ({
    label,
    picture: <Picture node={{ kind: "image", file, alt }} view={view} share={drawing.share} late stretches />,
  });
  return (
    <Compared
      root={root}
      before={side(part.before, before)}
      after={side(part.after, after)}
      start={(part.start ?? 50_000) / 1000}
      label={t("parts-compare", { label: part.before.label || part.before.alt })}
      handle={part.look?.areas?.handle}
    />
  );
}

export const parts = { gallery: Gallery, compare: Compare };
