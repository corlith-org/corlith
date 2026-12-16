/**
 * Review stages in the admin: an item's stage, its pending version, the moves the user may
 * make (with the form's save, or on the live version by themselves) and its history.
 */
import { router } from "@inertiajs/react";
import { useState } from "react";
import { useT, type Translate } from "../hooks/useMessages";
import { movesUrl } from "../lib/routes";
import { moveText, OWN_WORK_ID } from "../lib/stages";
import type { ContentStageState, MoveView, StageHistoryEntry, StageView, ValidationErrors } from "../types/contract";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Badge, Notice, Time } from "./display";
import { Field } from "./Field";
import { TextArea } from "./inputs";

/** Every problem the server reported, by key (the controls show theirs too). */
export function Problems({ id, errors }: { id: string; errors: ValidationErrors }) {
  const t = useT();
  const entries = Object.entries(errors);
  if (entries.length === 0) {
    return null;
  }
  return (
    <section className="notice notice--error" aria-labelledby={id}>
      <h2 id={id}>{t("admin-stages-problems")}</h2>
      <ul>
        {entries.map(([key, message]) => (
          <li key={key}>
            {key !== "" && <code>{key}</code>} {message}
          </li>
        ))}
      </ul>
    </section>
  );
}

/** A stage's label, marked when it is live. */
export function StageName({ stage }: { stage: StageView }) {
  const t = useT();
  return (
    <>
      {stage.label} {stage.live && <Badge tone="success">{t("admin-stages-live")}</Badge>}
    </>
  );
}

/** What the item's review stage is, and whether a pending version waits. */
export function StageSummary({ stages, creating }: { stages: ContentStageState; creating: boolean }) {
  const t = useT();
  return (
    <section className="card" aria-labelledby="review-stage">
      <h2 id="review-stage">{t("admin-stages-review-stage")}</h2>
      <p>
        {creating ? t("admin-stages-begins-in") : stages.pending === null ? t("admin-stages-stage-colon") : t("admin-stages-live-version")}{" "}
        <StageName stage={stages.stage} /> <span>({stages.set_label})</span>
      </p>
      {stages.pending !== null && (
        <Notice level="info" title={t("admin-stages-editing-pending")}>
          <p>
            {t("admin-stages-pending-before")} <StageName stage={stages.pending.stage} />.{" "}
            {t("admin-stages-pending-after")}
          </p>
        </Notice>
      )}
    </section>
  );
}

/** The moves of the latest version, offered beside the form's save. */
export function latestMoves(stages: ContentStageState): MoveView[] {
  return stages.moves.filter((move) => move.version === "latest");
}

export interface StageMoveFieldsProps {
  moves: readonly MoveView[];
  move: string;
  note: string;
  errors: (key: string) => string[];
  onMoveChange: (move: string) => void;
  onNoteChange: (note: string) => void;
}

/** The move to make with the save (none by default) and its note. */
export function StageMoveFields({ moves, move, note, errors, onMoveChange, onNoteChange }: StageMoveFieldsProps) {
  const t = useT();
  const chosen = moves.find((candidate) => candidate.name === move);
  const ownWork = moves.some((candidate) => candidate.own_work);
  return (
    <fieldset className="fieldset form-section">
      <legend className="field__label">{t("admin-stages-review-stage")}</legend>
      <Field
        id="stage-move"
        label={t("admin-stages-move")}
        description={ownWork ? t("admin-stages-own-work-choose", { reason: t(OWN_WORK_ID) }) : undefined}
        errors={errors("move")}
      >
        {(control) => (
          <select
            {...control}
            className="input input--select"
            value={move}
            onChange={(event) => {
              onMoveChange(event.target.value);
            }}
          >
            <option value="">{t("admin-stages-save-without-moving")}</option>
            {moves.map((candidate) => (
              <option key={candidate.name} value={candidate.name} disabled={candidate.own_work}>
                {candidate.own_work ? t("admin-stages-move-blocked", { move: moveText(candidate), reason: t(OWN_WORK_ID) }) : moveText(candidate)}
              </option>
            ))}
          </select>
        )}
      </Field>
      {chosen !== undefined && (
        <Field
          id="stage-note"
          label={t("admin-stages-note")}
          description={chosen.note_required ? t("admin-stages-note-needed-kept") : t("admin-stages-note-kept")}
          errors={errors("note")}
          required={chosen.note_required}
        >
          {(control) => <TextArea {...control} rows={3} value={note} onValueChange={onNoteChange} />}
        </Field>
      )}
    </fieldset>
  );
}

/** One move of the live version: asks for its note, then makes the move. */
function LiveMove({ move, entityType, id, revisionId }: { move: MoveView; entityType: string; id: string; revisionId: string }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  const [missing, setMissing] = useState(false);
  const noteId = `live-move-${move.name}-note`;
  const close = () => {
    setOpen(false);
    setMissing(false);
  };
  const make = () => {
    if (move.note_required && note.trim() === "") {
      setMissing(true);
      return;
    }
    close();
    router.post(movesUrl(entityType, id), { move: move.name, version: "live", note, revision_id: revisionId }, { preserveScroll: true });
  };
  return (
    <>
      <Button
        variant="secondary"
        aria-haspopup="dialog"
        disabled={move.own_work}
        onClick={() => {
          setOpen(true);
        }}
      >
        {moveText(move)}
      </Button>
      <Dialog
        open={open}
        title={t("admin-stages-live-move-title", { label: move.label, to: move.to.label })}
        onClose={close}
        footer={
          <>
            <Button onClick={close}>{t("common-cancel")}</Button>
            <Button variant="primary" onClick={make}>
              {move.label}
            </Button>
          </>
        }
      >
        <p>{move.to.live ? t("admin-stages-live-move-live") : t("admin-stages-live-move-down")}</p>
        <Field
          id={noteId}
          label={t("admin-stages-note")}
          description={move.note_required ? t("admin-stages-note-needed") : undefined}
          errors={missing ? [t("admin-stages-note-missing")] : []}
          required={move.note_required}
        >
          {(control) => (
            <TextArea
              {...control}
              rows={3}
              value={note}
              onValueChange={(value) => {
                setNote(value);
              }}
            />
          )}
        </Field>
      </Dialog>
    </>
  );
}

export interface LiveMovesProps {
  stages: ContentStageState;
  entityType: string;
  id: string;
  /** The item's current revision: the one a move of the live version names. */
  revisionId: string;
}

/** Moves of the published version (taking it down), each made on its own, outside the form. */
export function LiveMoves({ stages, entityType, id, revisionId }: LiveMovesProps) {
  const t = useT();
  const moves = stages.moves.filter((move) => move.version === "live");
  if (moves.length === 0) {
    return null;
  }
  const ownWork = moves.some((move) => move.own_work);
  return (
    <section className="card" aria-labelledby="live-moves">
      <h2 id="live-moves">{t("admin-stages-published-version")}</h2>
      <p>{t("admin-stages-live-moves-help")}</p>
      {ownWork && <p>{t("admin-stages-own-work-disabled", { reason: t(OWN_WORK_ID) })}</p>}
      <div className="form__actions">
        {moves.map((move) => (
          <LiveMove key={move.name} move={move} entityType={entityType} id={id} revisionId={revisionId} />
        ))}
      </div>
    </section>
  );
}

/** The current (live) revision of an item: the history's current entry, else `fallback`. */
export function liveRevisionId(stages: ContentStageState, fallback: string): string {
  return stages.history.find((entry) => entry.current)?.revision_id ?? fallback;
}

function entryText(entry: StageHistoryEntry, t: Translate): string {
  if (entry.kind === "created") {
    return t("admin-stages-created-in", { stage: entry.to.label });
  }
  if (entry.kind === "save") {
    return t("admin-stages-saved-in", { stage: entry.to.label });
  }
  return entry.from === null ? t("admin-stages-moved-to", { stage: entry.to.label }) : `${entry.from.label} → ${entry.to.label}`;
}

/** The item's stage history, newest first. */
export function StageHistory({ history }: { history: readonly StageHistoryEntry[] }) {
  const t = useT();
  return (
    <section className="card" aria-labelledby="stage-history">
      <h2 id="stage-history">{t("admin-stages-history")}</h2>
      {history.length === 0 ? (
        <p>{t("admin-stages-history-empty")}</p>
      ) : (
        <ol className="value-list">
          {history.map((entry) => (
            <li key={entry.revision_id}>
              <Time value={entry.at} /> {entry.author ?? t("admin-stages-someone")}: {entryText(entry, t)}{" "}
              {entry.current && <Badge tone="success">{t("admin-stages-current-version")}</Badge>} {entry.pending && <Badge tone="info">{t("admin-content-pending-version")}</Badge>}
              {entry.note !== "" && <p>{entry.note}</p>}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}
