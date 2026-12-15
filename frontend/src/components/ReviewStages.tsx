/**
 * Review stages in the admin: an item's stage, its pending version, the moves the user may
 * make (with the form's save, or on the live version by themselves) and its history.
 */
import { router } from "@inertiajs/react";
import { useState } from "react";
import { movesUrl } from "../lib/routes";
import { moveText, OWN_WORK_TEXT } from "../lib/stages";
import type { ContentStageState, MoveView, StageHistoryEntry, StageView, ValidationErrors } from "../types/contract";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Badge, Notice, Time } from "./display";
import { Field } from "./Field";
import { TextArea } from "./inputs";

/** Every problem the server reported, by key (the controls show theirs too). */
export function Problems({ id, errors }: { id: string; errors: ValidationErrors }) {
  const entries = Object.entries(errors);
  if (entries.length === 0) {
    return null;
  }
  return (
    <section className="notice notice--error" aria-labelledby={id}>
      <h2 id={id}>Problems</h2>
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
  return (
    <>
      {stage.label} {stage.live && <Badge tone="success">Live</Badge>}
    </>
  );
}

/** What the item's review stage is, and whether a pending version waits. */
export function StageSummary({ stages, creating }: { stages: ContentStageState; creating: boolean }) {
  return (
    <section className="card" aria-labelledby="review-stage">
      <h2 id="review-stage">Review stage</h2>
      <p>
        {creating ? "A new item begins in " : stages.pending === null ? "Stage: " : "Live version: "}
        <StageName stage={stages.stage} /> <span>({stages.set_label})</span>
      </p>
      {stages.pending !== null && (
        <Notice level="info" title="You are editing a pending version">
          <p>
            The published version stays public while this newer version waits in the stage <StageName stage={stages.pending.stage} />. Saving
            changes the pending version; a move into a live stage publishes it.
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
  const chosen = moves.find((candidate) => candidate.name === move);
  const ownWork = moves.some((candidate) => candidate.own_work);
  return (
    <fieldset className="fieldset form-section">
      <legend className="field__label">Review stage</legend>
      <Field
        id="stage-move"
        label="Move"
        description={ownWork ? `A move you may not make is shown but cannot be chosen: ${OWN_WORK_TEXT}.` : undefined}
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
            <option value="">Save without moving</option>
            {moves.map((candidate) => (
              <option key={candidate.name} value={candidate.name} disabled={candidate.own_work}>
                {candidate.own_work ? `${moveText(candidate)} (${OWN_WORK_TEXT})` : moveText(candidate)}
              </option>
            ))}
          </select>
        )}
      </Field>
      {chosen !== undefined && (
        <Field
          id="stage-note"
          label="Note"
          description={chosen.note_required ? "This move needs a note. It is kept in the item's history." : "Kept in the item's history."}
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
        title={`${move.label}: move the published version to ${move.to.label}?`}
        onClose={close}
        footer={
          <>
            <Button onClick={close}>Cancel</Button>
            <Button variant="primary" onClick={make}>
              {move.label}
            </Button>
          </>
        }
      >
        <p>{move.to.live ? "The published version moves to another live stage." : "The published version is taken down. A pending version stays as it is."}</p>
        <Field
          id={noteId}
          label="Note"
          description={move.note_required ? "This move needs a note." : undefined}
          errors={missing ? ["Write a note for this move."] : []}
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
  const moves = stages.moves.filter((move) => move.version === "live");
  if (moves.length === 0) {
    return null;
  }
  const ownWork = moves.some((move) => move.own_work);
  return (
    <section className="card" aria-labelledby="live-moves">
      <h2 id="live-moves">The published version</h2>
      <p>These moves act on the version visitors see now, without saving the form.</p>
      {ownWork && <p>A move you may not make is shown disabled: {OWN_WORK_TEXT}.</p>}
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

function entryText(entry: StageHistoryEntry): string {
  if (entry.kind === "created") {
    return `created in ${entry.to.label}`;
  }
  if (entry.kind === "save") {
    return `saved in ${entry.to.label}`;
  }
  return entry.from === null ? `moved to ${entry.to.label}` : `${entry.from.label} → ${entry.to.label}`;
}

/** The item's stage history, newest first. */
export function StageHistory({ history }: { history: readonly StageHistoryEntry[] }) {
  return (
    <section className="card" aria-labelledby="stage-history">
      <h2 id="stage-history">History</h2>
      {history.length === 0 ? (
        <p>No history yet.</p>
      ) : (
        <ol className="value-list">
          {history.map((entry) => (
            <li key={entry.revision_id}>
              <Time value={entry.at} /> {entry.author ?? "someone"}: {entryText(entry)}{" "}
              {entry.current && <Badge tone="success">Current version</Badge>} {entry.pending && <Badge tone="info">Pending version</Badge>}
              {entry.note !== "" && <p>{entry.note}</p>}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}
