import { Compared } from "../parts/basic/Compared";
import { useWord } from "./context";
import { Picture } from "./Picture";
import { isRecord, sitePath, text, whole, type Untrusted } from "./values";

/** Two pictures of a package with the Page Designer's line between them; beside each other where no scripts run. */
export function CompareView({ node }: { node: Untrusted }) {
  const word = useWord();
  const side = (picture: unknown, name: string) =>
    isRecord(picture) && sitePath(picture.src) !== null ? { picture: <Picture picture={picture} />, label: text(picture.caption) || word(name) } : null;
  const before = side(node.before, "compare-before");
  const after = side(node.after, "compare-after");
  return before === null || after === null ? null : (
    <Compared root={{ className: "ui-parts part-compare ui-compare" }} before={before} after={after} start={whole(node.start ?? 50, 0, 100)} label={text(node.label)} upright={node.upright === true} />
  );
}
