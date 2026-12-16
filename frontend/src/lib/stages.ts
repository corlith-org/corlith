/** Editing a stage set: pure helpers that keep its references (start, moves, schedules) consistent. */
import type { Translate } from "../hooks/useMessages";
import { messageId } from "./messages";
import type { MoveView, StageDefinition, StageMoveDefinition, StageSet } from "../types/contract";

/** A stage set's editable state: the optional schedule moves as "" for none. */
export interface StageSetDraft extends Omit<StageSet, "scheduled_publish" | "scheduled_unpublish"> {
  scheduled_publish: string;
  scheduled_unpublish: string;
}

/** A new set: a stage that is not live (the start) and a live one, joined by two moves. */
export function emptyStageSet(t: Translate): StageSetDraft {
  return {
    name: "",
    label: "",
    description: "",
    stages: [
      { name: "draft", label: t("admin-stages-default-draft"), live: false },
      { name: "published", label: t("common-published"), live: true },
    ],
    start: "draft",
    moves: [
      { name: "publish", label: t("admin-stages-default-publish"), from: ["draft"], to: "published", not_by_author: false, note_required: false },
      { name: "unpublish", label: t("admin-stages-default-unpublish"), from: ["published"], to: "draft", not_by_author: false, note_required: false },
    ],
    subtypes: [],
    scheduled_publish: "",
    scheduled_unpublish: "",
  };
}

/** The editable state of a stored set. */
export function toDraft(set: StageSet): StageSetDraft {
  return { ...set, scheduled_publish: set.scheduled_publish ?? "", scheduled_unpublish: set.scheduled_unpublish ?? "" };
}

/** What is sent: a schedule move left empty is left out. */
export function fromDraft({ scheduled_publish, scheduled_unpublish, ...set }: StageSetDraft): StageSet {
  return {
    ...set,
    ...(scheduled_publish === "" ? {} : { scheduled_publish }),
    ...(scheduled_unpublish === "" ? {} : { scheduled_unpublish }),
  };
}

/** `draft` with stage `before` renamed `after` everywhere it is named. */
export function renameStage(draft: StageSetDraft, before: string, after: string): StageSetDraft {
  if (before === after) {
    return draft;
  }
  const rename = (name: string) => (name === before && before !== "" ? after : name);
  return {
    ...draft,
    start: rename(draft.start),
    moves: draft.moves.map((move) => ({ ...move, from: move.from.map(rename), to: rename(move.to) })),
  };
}

/** `draft` without the stage at `index`: moves no longer name it, nor does the start. */
export function removeStage(draft: StageSetDraft, index: number): StageSetDraft {
  const removed = draft.stages[index]?.name ?? "";
  const stages = draft.stages.filter((_, i) => i !== index);
  // Another stage may share the (unsaved, duplicate) name: only a name nothing else has is dropped.
  const gone = (name: string) => name === removed && !stages.some((stage) => stage.name === removed);
  return {
    ...draft,
    stages,
    start: gone(draft.start) ? "" : draft.start,
    moves: draft.moves.map((move) => ({ ...move, from: move.from.filter((name) => !gone(name)), to: gone(move.to) ? "" : move.to })),
  };
}

/** `draft` with move `before` renamed `after` in the schedule moves. */
export function renameMove(draft: StageSetDraft, before: string, after: string): StageSetDraft {
  const rename = (name: string) => (name === before && before !== "" ? after : name);
  return { ...draft, scheduled_publish: rename(draft.scheduled_publish), scheduled_unpublish: rename(draft.scheduled_unpublish) };
}

/** `draft` without the move at `index`, and without it as a schedule move. */
export function removeMove(draft: StageSetDraft, index: number): StageSetDraft {
  const removed = draft.moves[index]?.name ?? "";
  const moves = draft.moves.filter((_, i) => i !== index);
  const gone = (name: string) => name === removed && !moves.some((move) => move.name === removed);
  return {
    ...draft,
    moves,
    scheduled_publish: gone(draft.scheduled_publish) ? "" : draft.scheduled_publish,
    scheduled_unpublish: gone(draft.scheduled_unpublish) ? "" : draft.scheduled_unpublish,
  };
}

/** A new stage: its machine name follows the label until it is changed by hand. */
export function newStage(): StageDefinition {
  return { name: "", label: "", live: false };
}

/** A new move: its machine name follows the label until it is changed by hand. */
export function newMove(): StageMoveDefinition {
  return { name: "", label: "", from: [], to: "", not_by_author: false, note_required: false };
}

/** How a move reads in a list: `Publish → Published`. */
export function moveText(move: Pick<MoveView, "label" | "to">): string {
  return `${move.label} → ${move.to.label}`;
}

/** The message id of the explanation of a move the own-work rule keeps from the user. */
export const OWN_WORK_ID = messageId("admin-stages-own-work");
