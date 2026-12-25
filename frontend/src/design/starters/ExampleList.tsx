/** What is still an example on the page, by what it is, each with the way to it; and the question before such a page is published. */
import { useEffect, useState } from "react";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { useT, type Translate } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { useDesignActions } from "../move/actions";
import { KindIcon } from "../move/icons";
import { useDesign, useDesignStore } from "../store/hooks";
import { holdersOf, siblingsAt, withInside, type DesignDocument } from "../store/document";
import { shortName, wordsOf } from "../store/words";
import type { StarterDesk } from "./desk";
import { EXAMPLE_KINDS, type Example } from "./examples";
import { NO_NUMBER } from "./make";

const TITLES: Record<Example["kind"], string> = {
  claim: messageId("admin-design-examples-claims"),
  number: messageId("admin-design-examples-numbers"),
  link: messageId("admin-design-examples-links"),
  picture: messageId("admin-design-examples-pictures"),
  words: messageId("admin-design-examples-words"),
};

const AFTER = 400;

/** The examples left, looked for a moment after each change. */
export function useExamples(desk: StarterDesk): readonly Example[] {
  const store = useDesignStore();
  const [examples, setExamples] = useState<readonly Example[]>([]);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let seen = "";
    const plan = () => {
      const now = `${store.get().version} ${desk.get().words === null}`;
      if (now !== seen) {
        seen = now;
        clearTimeout(timer);
        timer = setTimeout(() => { setExamples(desk.leftNow()); }, AFTER);
      }
    };
    plan();
    const stops = [store.subscribe(plan), desk.subscribe(plan)];
    return () => {
      clearTimeout(timer);
      stops.forEach((stop) => { stop(); });
    };
  }, [store, desk]);
  return examples;
}

/** What an example is called: a bare number by the words after it. */
function nameOf(doc: DesignDocument, { part, words }: Example): string {
  if (words !== NO_NUMBER) {
    return words;
  }
  const node = doc.nodes.get(part);
  const beside = node === undefined ? undefined : siblingsAt(doc, node.parent, node.slot);
  const after = doc.nodes.get(beside?.[beside.indexOf(part) + 1] ?? "")?.part;
  const said = after === undefined ? "" : wordsOf(after);
  return said === "" ? words : `${words} ${said}`;
}

/** What the part is and where: in the section with this heading, or in the section of this number for the heading itself. */
function whereOf(t: Translate, doc: DesignDocument, id: string): string {
  const name = shortName(t, doc, id);
  const section = holdersOf(doc, id).at(-1) ?? id;
  const heading = withInside(doc, section).find((one) => doc.nodes.get(one)?.part.kind === "heading");
  const part = heading === undefined || heading === id ? undefined : doc.nodes.get(heading)?.part;
  const title = part === undefined ? "" : wordsOf(part).trim();
  return title === "" ? t("admin-design-examples-in-number", { name, number: doc.top.indexOf(section) + 1, count: doc.top.length }) : t("admin-design-examples-in", { name, section: title });
}

export function ExampleList({ examples, onGo }: { examples: readonly Example[]; onGo: (example: Example) => void }) {
  const t = useT();
  const doc = useDesign((state) => state.doc);
  const head = useDesign((state) => state.head);
  const there = examples.filter(({ part }) => doc.nodes.has(part));
  if (there.length === 0) {
    return <p className="design-panel__note">{t("admin-design-examples-none")}</p>;
  }
  return EXAMPLE_KINDS.map((kind) => {
    const some = there.filter((example) => example.kind === kind);
    return some.length === 0 ? null : (
      <section key={kind} aria-label={t(TITLES[kind], { count: some.length })}>
        <h3 className="design-panel__heading">{t(TITLES[kind], { count: some.length })}</h3>
        <ul className="design-problems">
          {some.map((example) => {
            const part = doc.nodes.get(example.part)?.part;
            return (
              <li key={`${example.part} ${example.words}`}>
                <button type="button" className="design-problem design-example" aria-current={example.part === head ? "true" : undefined} onClick={() => { onGo(example); }}>
                  <strong>{example.words === "" ? t("admin-design-examples-drawing") : nameOf(doc, example)}</strong>
                  <span className="design-problem__part">
                    {part !== undefined && <KindIcon kind={part.kind} />}
                    <span>{whereOf(t, doc, example.part)}</span>
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      </section>
    );
  });
}

/** Asked before publishing while examples are left. It warns; the person decides. */
export function ExamplesDialog({ examples, onGo, onPublish, onClose }: { examples: readonly Example[]; onGo: (example: Example) => void; onPublish: () => void; onClose: () => void }) {
  const t = useT();
  return (
    <Dialog
      open
      className="design-examples"
      title={t("admin-design-examples-title", { count: examples.length })}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onPublish}>{t("admin-design-examples-publish")}</Button>
          <Button variant="primary" onClick={onClose}>{t("admin-design-examples-go-on")}</Button>
        </>
      }
    >
      <p>{t("admin-design-examples-help")}</p>
      <div className="design-examples__list">
        <ExampleList examples={examples} onGo={onGo} />
      </div>
    </Dialog>
  );
}

/** To the part of an example: its settings for a picture, itself for words. */
export function useGoToExample(): (example: Example) => void {
  const actions = useDesignActions();
  return ({ part, kind }) => {
    actions.reveal(part);
    actions.choose(part);
    if (kind === "link") {
      actions.showSettings({ tab: "content", field: "link" });
    } else if (kind === "picture") {
      actions.showSettings({ tab: actions.store.doc.nodes.get(part)?.part.kind === "image" ? "content" : "style" });
    } else {
      actions.focus("canvas");
    }
  };
}
