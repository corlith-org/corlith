/** The problems of the page: what each is, how to put it right, and the way to its part. */
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { useDesignActions } from "../move/actions";
import { KindIcon } from "../move/icons";
import { useDesign } from "../store/hooks";
import { fullName } from "../store/words";
import { placeOfFix } from "./fix";
import { messagesOf, weightOf, type Problem, type Weight } from "./rules";

const WEIGHTS: readonly (readonly [Weight, string])[] = [
  ["error", messageId("admin-design-problems-errors")],
  ["warning", messageId("admin-design-problems-warnings")],
  ["note", messageId("admin-design-problems-notes")],
];

export function ProblemsPanel({ problems }: { problems: readonly Problem[] }) {
  const t = useT();
  const actions = useDesignActions();
  const doc = useDesign((state) => state.doc);
  const head = useDesign((state) => state.head);
  // A part may have been removed since they were looked for.
  const there = problems.filter(({ part }) => part === null || doc.nodes.has(part));
  if (there.length === 0) {
    return <p className="design-panel__note">{t("admin-design-problems-none")}</p>;
  }
  return (
    <>
      <p className="design-panel__note">{t("admin-design-problems-help")}</p>
      {WEIGHTS.map(([weight, title]) => {
        const some = there.filter((problem) => weightOf(problem) === weight);
        return some.length === 0 ? null : (
          <section key={weight} aria-labelledby={`design-problems-${weight}`}>
            <h3 id={`design-problems-${weight}`} className="design-panel__heading">{t(title, { count: some.length })}</h3>
            <ul className="design-problems">
              {some.map((problem) => {
                const { part, rule, args } = problem;
                const node = part === null ? undefined : doc.nodes.get(part);
                const { what, how } = messagesOf(problem);
                const words = (
                  <>
                    <strong>{t(what, args)}</strong>
                    <span>{t(how, args)}</span>
                  </>
                );
                return (
                  <li key={`${rule} ${part ?? ""} ${String(args?.what ?? "")}`} data-weight={weight}>
                    {part === null || node === undefined ? (
                      <div className="design-problem">{words}</div>
                    ) : (
                      <button
                        type="button"
                        className="design-problem"
                        aria-current={part === head ? "true" : undefined}
                        onClick={() => {
                          actions.choose(part);
                          const place = placeOfFix(problem, node.part);
                          if (place === null) {
                            actions.focus("canvas");
                          } else {
                            actions.showSettings(place);
                          }
                        }}
                      >
                        <span className="design-problem__part">
                          <KindIcon kind={node.part.kind} />
                          <span>{fullName(t, doc, part)}</span>
                        </span>
                        {words}
                      </button>
                    )}
                  </li>
                );
              })}
            </ul>
          </section>
        );
      })}
    </>
  );
}
