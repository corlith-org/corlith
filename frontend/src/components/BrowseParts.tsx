import { router } from "@inertiajs/react";
import { useState } from "react";
import { useMessages, useT } from "../hooks/useMessages";
import { BROWSE_URL, misfitText } from "../lib/browse";
import { formatDate } from "../lib/format";
import type { BrowseCard, BrowseProblem, BrowseShelf, BrowseState } from "../types/browse";
import { Button } from "./Button";
import { Badge, Notice, type Tone, useClock } from "./display";

/** The plugin's emblem, or its first letter. It says nothing the name beside it does not. */
export function PluginEmblem({ card }: { card: Pick<BrowseCard, "emblem" | "name"> }) {
  return card.emblem === null ? (
    <span className="emblem emblem--letter" aria-hidden="true">
      {Array.from(card.name)[0]}
    </span>
  ) : (
    <img className="emblem" src={card.emblem} alt="" width={48} height={48} />
  );
}

/** Where a plugin stands on this site, in a few words. */
export function BrowseStateBadge({ state }: { state: BrowseState }) {
  const t = useT();
  const [tone, text]: [Tone, string] = (() => {
    switch (state.kind) {
      case "available":
        return ["neutral", t("browse-state-available", { version: state.version })];
      case "installed":
        return state.enabled
          ? ["success", t("browse-state-installed", { version: state.installed })]
          : ["info", t("browse-state-installed-off", { version: state.installed })];
      case "update":
        return state.security
          ? ["danger", t("browse-state-update-security", { version: state.version })]
          : ["info", t("browse-state-update", { version: state.version })];
      case "waiting":
        return [state.security ? "danger" : "warning", t("browse-state-waiting", { version: state.version })];
      case "misfit":
        return ["warning", misfitText(state.misfit, t)];
      case "withdrawn":
        return ["danger", t("browse-state-withdrawn")];
      case "untrusted":
        return state.name === null ? ["warning", t("browse-state-untrusted")] : ["neutral", t("browse-state-other", { name: state.name })];
    }
  })();
  return <Badge tone={tone}>{text}</Badge>;
}

const PROBLEMS = {
  no_keys: "browse-problem-no_keys",
  not_signed: "browse-problem-not_signed",
  older: "browse-problem-older",
  changed: "browse-problem-changed",
  unreadable: "browse-problem-unreadable",
} as const;

function problemId(problem: BrowseProblem): string {
  return problem.kind === "unreachable" ? "browse-problem-unreachable" : PROBLEMS[problem.why];
}

/** What is wrong with the list, if anything is. */
export function ShelfNotices({ shelf }: { shelf: BrowseShelf }) {
  const t = useT();
  const { lang } = useMessages();
  const clock = useClock();
  return (
    <>
      {shelf.problem !== null && (
        <Notice level="warning" title={t("browse-problem-title")} className="browse-told">
          <p>{t(problemId(shelf.problem), { from: shelf.from })}</p>
          {shelf.has_list && <p>{t("browse-problem-kept")}</p>}
        </Notice>
      )}
      {shelf.old && shelf.issued_at !== null && (
        <Notice level="warning" title={t("browse-old-title")}>
          {t("browse-old", { date: formatDate(shelf.issued_at, lang, clock) })}
        </Notice>
      )}
    </>
  );
}

/** Fetch the list. `open`: for the first time, after saying whom the site asks. */
export function LookButton({ label, open = false, primary = false }: { label: string; open?: boolean; primary?: boolean }) {
  const t = useT();
  const [looking, setLooking] = useState(false);
  return (
    <Button
      variant={primary ? "primary" : "secondary"}
      disabled={looking}
      onClick={() => {
        router.post(
          `${BROWSE_URL}/look-again`,
          { open },
          {
            preserveScroll: true,
            onStart: () => {
              setLooking(true);
            },
            onFinish: () => {
              setLooking(false);
            },
          },
        );
      }}
    >
      {looking ? t("browse-looking") : label}
    </Button>
  );
}
