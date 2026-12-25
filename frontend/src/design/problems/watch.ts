/** Looks for problems a moment after each change, never while a key or a slider is being handled. */
import { useEffect, useState } from "react";
import { useDesignActions } from "../move/actions";
import { useDesignStore } from "../store/hooks";
import type { HiddenParts } from "../structure/hidden";
import { holdersOf } from "../store/document";
import { contrastProblems } from "./contrast";
import { useLiveParts } from "../canvas/live";
import { overBudget, problemsOf, sorted, type Problem, type ProblemRules } from "./rules";

const AFTER = 600;

export function useProblems(rules: ProblemRules, hidden: HiddenParts): readonly Problem[] {
  const store = useDesignStore();
  const actions = useDesignActions();
  const live = useLiveParts();
  const [problems, setProblems] = useState<readonly Problem[]>([]);
  const { site, offered } = rules;
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let seen = "";
    const look = () => {
      const { doc, device } = store.get();
      const { root } = actions;
      const away = hidden.get();
      const contrast = root === null || doc.off ? [] : contrastProblems(root, (id) => [id, ...holdersOf(doc, id)].some((one) => away.has(one) || doc.entries.get(one)?.hide_on?.includes(device ?? "wide") === true));
      setProblems(sorted(doc, [...problemsOf(doc, { site, offered }), ...overBudget(doc, live.get), ...contrast]));
    };
    let filled = 0;
    const plan = () => {
      const { version, device } = store.get();
      const now = `${version} ${device ?? ""} ${[...hidden.get()].join(" ")} ${String(actions.root !== null)} ${filled}`;
      if (now !== seen) {
        seen = now;
        clearTimeout(timer);
        timer = setTimeout(look, AFTER);
      }
    };
    plan();
    // The canvas is ready, and its sheets are there, some time after the editor is.
    const sheets = setTimeout(look, 4 * AFTER);
    const more = live.subscribe(() => {
      filled += 1;
      plan();
    });
    const stops = [store.subscribe(plan), hidden.subscribe(plan), more];
    return () => {
      clearTimeout(timer);
      clearTimeout(sheets);
      stops.forEach((stop) => { stop(); });
    };
  }, [store, actions, hidden, live, site, offered]);
  return problems;
}
