/** Panels that open below their titles, or strips beside one another. As those of `holders.tsx`, whose notes hold here too. */
import { useId } from "react";
import { cx } from "../../../lib/cx";
import { Icon, type Of, type PartProps } from "../basic";
import { fileOf } from "../basic/drawing";
import { Picture } from "../basic/Picture";
import { opens, Title } from "../basic/switch";

const HEADINGS = ["h1", "h2", "h3", "h4", "h5", "h6"] as const;

function Accordion({ part, drawing, root, behind }: PartProps<Of<"accordion">>) {
  const name = useId();
  const opened = drawing.canvas?.opened;
  const areas = part.look?.areas;
  const Heading = part.level === null ? "span" : (HEADINGS[part.level - 1] ?? "h6");
  const { strips = false, questions = false } = part;
  // Of strips one is wide.
  const alone = strips || part.one_open === true;
  /** What search engines are told, in the markup itself: a question, and the answer's words. */
  const told = (type: "FAQPage" | "Question" | "Answer") => (questions ? { itemScope: true, itemType: `https://schema.org/${type}` } : undefined);
  return (
    <div {...root} {...told("FAQPage")} className={cx(root.className, strips && "part-accordion--strips")}>
      {behind}
      {part.items.map((item, index) => {
        const open = opened === undefined || !alone ? item.open === true || index === opened : index === opened;
        const view = strips ? fileOf(drawing.context, item.picture) : undefined;
        const panel = <div className={cx("part-accordion__panel", areas?.panel)} itemProp={questions ? "text" : undefined}>{drawing.parts(item.parts)}</div>;
        return (
          // The browser keeps one of a name open, opens it for what is searched on the page, and needs no script.
          <details key={index} name={alone ? name : undefined} open={open} className={cx("part-accordion__entry", areas?.entry)} itemProp={questions ? "mainEntity" : undefined} {...told("Question")}>
            <summary className={cx("part-accordion__title", areas?.title)} {...opens(drawing, open ? -1 : index)}>
              {view?.image === true && (
                <span className="part-accordion__picture">
                  <Picture node={{ kind: "image", file: view.id, alt: "" }} view={view} share={drawing.share} late stretches />
                </span>
              )}
              <Heading className="part-accordion__words" itemProp={questions ? "name" : undefined}>
                <Title item={item} />
              </Heading>
              <Icon icon={{ name: "chevron-down" }} className="part-accordion__mark" />
            </summary>
            {questions ? <div itemProp="acceptedAnswer" {...told("Answer")}>{panel}</div> : panel}
          </details>
        );
      })}
    </div>
  );
}

export const parts = { accordion: Accordion };
