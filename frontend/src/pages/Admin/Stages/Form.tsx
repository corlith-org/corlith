import { useState, type SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { CheckboxField, Field, Fieldset } from "../../../components/Field";
import { Select, TextArea, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { TranslateLink } from "../../../components/TranslateLink";
import { ReorderControls } from "../../../components/ReorderControls";
import { Problems } from "../../../components/ReviewStages";
import { useAppForm } from "../../../hooks/useAppForm";
import { useListKeys } from "../../../hooks/useListKeys";
import { useT, type Translate } from "../../../hooks/useMessages";
import { moveItem, replaceItem } from "../../../lib/array";
import { MACHINE_NAME_PATTERN, toMachineName } from "../../../lib/format";
import { STAGES_URL, stageSetUrl } from "../../../lib/routes";
import {
  emptyStageSet,
  fromDraft,
  newMove,
  newStage,
  removeMove,
  removeStage,
  renameMove,
  renameStage,
  toDraft,
  type StageSetDraft,
} from "../../../lib/stages";
import type { StageDefinition, StageMoveDefinition, StagesFormProps } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const stageFormText = (t: Translate) => ({
  newTitle: t("admin-stages-new-title"),
  editTitle: (label: string) => t("admin-stages-edit-title", { label }),
  description: t("admin-stages-form-description"),
  back: t("admin-stages-back"),
  basics: t("admin-stages-basics"),
  label: t("admin-stages-label"),
  name: t("admin-stages-name"),
  nameHelp: t("admin-stages-name-help"),
  about: t("admin-stages-about"),
  stages: t("admin-stages-stages"),
  stagesHelp: (max: number) => t("admin-stages-stages-help", { max }),
  stage: (n: number) => t("admin-stages-stage-n", { n }),
  live: t("admin-stages-live-stage"),
  addStage: t("admin-stages-add-stage"),
  start: t("admin-stages-start"),
  startHelp: t("admin-stages-start-help"),
  moves: t("admin-stages-moves"),
  movesHelp: (max: number) => t("admin-stages-moves-help", { max }),
  move: (n: number) => t("admin-stages-move-n", { n }),
  from: t("admin-stages-from"),
  to: t("admin-stages-to"),
  notByAuthor: t("admin-stages-not-by-author"),
  noteRequired: t("admin-stages-note-required"),
  addMove: t("admin-stages-add-move"),
  subtypes: t("admin-stages-subtypes"),
  subtypesHelp: t("admin-stages-subtypes-help"),
  covered: (set: string) => t("admin-stages-covered", { set }),
  noTypes: t("admin-stages-no-types"),
  schedule: t("admin-stages-schedule"),
  scheduledPublish: t("admin-stages-scheduled-publish"),
  scheduledUnpublish: t("admin-stages-scheduled-unpublish"),
  none: t("common-none"),
  choose: t("admin-stages-choose"),
  save: t("admin-stages-save"),
});

const stageLabel = (stage: StageDefinition) => stage.label || stage.name;

/** Create or change a stage set: its stages, starting stage, moves, content types and schedule moves. */
export default function StageSetForm({ set, content_types, limits }: StagesFormProps) {
  const t = useT();
  const STAGE_FORM_TEXT = stageFormText(t);
  const existing = set !== null;
  const form = useAppForm<StageSetDraft>(set === null ? emptyStageSet(t) : toDraft(set));
  form.transform(fromDraft);
  const data = form.data;
  const stageKeys = useListKeys(data.stages.length);
  const moveKeys = useListKeys(data.moves.length);
  // Stages and moves added here: their machine names follow their labels. Stored ones keep
  // theirs (items and permissions name them) unless changed by hand.
  const [fresh, setFresh] = useState<ReadonlySet<string>>(() => new Set());
  const isFresh = (kind: "stage" | "move", key: string | undefined) => !existing || fresh.has(`${kind}:${String(key)}`);
  const named = data.stages.filter((stage) => stage.name !== "");
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (existing) {
      form.submit("put", stageSetUrl(set.name));
    } else {
      form.submit("post", STAGES_URL);
    }
  };
  const setStage = (index: number, change: Partial<StageDefinition>) => {
    form.update((previous) => {
      const before = previous.stages[index] as StageDefinition;
      const after = { ...before, ...change };
      const renamed = renameStage(previous, before.name, after.name);
      return { ...renamed, stages: replaceItem(renamed.stages, index, after) };
    });
  };
  const setMove = (index: number, change: Partial<StageMoveDefinition>) => {
    form.update((previous) => {
      const before = previous.moves[index] as StageMoveDefinition;
      const after = { ...before, ...change };
      const renamed = renameMove(previous, before.name, after.name);
      return { ...renamed, moves: replaceItem(renamed.moves, index, after) };
    });
  };
  /** The label's change, with the machine name following it while it was derived from it. */
  const labelled = (item: { name: string; label: string }, label: string, follow = true) =>
    follow && item.name === toMachineName(item.label) ? { label, name: toMachineName(label) } : { label };
  return (
    <>
      <PageHeader
        title={existing ? STAGE_FORM_TEXT.editTitle(set.label) : STAGE_FORM_TEXT.newTitle}
        description={STAGE_FORM_TEXT.description}
        actions={
          <>
            {existing && <TranslateLink document={`stage_set.${set.name}`} />}
            <ButtonLink href={STAGES_URL}>{STAGE_FORM_TEXT.back}</ButtonLink>
          </>
        }
      />
      <Problems id="stage-set-problems" errors={form.errors} />
      <form className="form" onSubmit={onSubmit}>
        <section className="card" aria-labelledby="stage-set-basics">
          <h2 id="stage-set-basics">{STAGE_FORM_TEXT.basics}</h2>
          <Field id="set-label" label={STAGE_FORM_TEXT.label} errors={form.error("label")} required>
            {(control) => (
              <TextInput
                {...control}
                maxLength={limits.max_label}
                value={data.label}
                onValueChange={(label) => {
                  form.update((previous) => ({ ...previous, ...labelled(previous, label, !existing) }));
                }}
              />
            )}
          </Field>
          {existing ? (
            <p>
              {STAGE_FORM_TEXT.name}: <code>{set.name}</code>
            </p>
          ) : (
            <Field id="set-name" label={STAGE_FORM_TEXT.name} description={STAGE_FORM_TEXT.nameHelp} errors={form.error("name")} required>
              {(control) => (
                <TextInput
                  {...control}
                  pattern={MACHINE_NAME_PATTERN}
                  value={data.name}
                  onValueChange={(name) => {
                    form.set("name", name);
                  }}
                />
              )}
            </Field>
          )}
          <Field id="set-description" label={STAGE_FORM_TEXT.about} errors={form.error("description")}>
            {(control) => (
              <TextArea
                {...control}
                rows={2}
                value={data.description}
                onValueChange={(description) => {
                  form.set("description", description);
                }}
              />
            )}
          </Field>
        </section>

        <section className="card" aria-labelledby="stage-set-stages">
          <h2 id="stage-set-stages">{STAGE_FORM_TEXT.stages}</h2>
          <Fieldset id="set-stages" legend={STAGE_FORM_TEXT.stages} description={STAGE_FORM_TEXT.stagesHelp(limits.max_stages)} errors={form.error("stages")}>
            {data.stages.map((stage, index) => {
              const id = `stage-${String(index)}`;
              const at = (key: string) => form.error(`stages.${String(index)}.${key}`);
              return (
                <fieldset key={stageKeys.keys[index]} className="fieldset form-section">
                  <legend className="field__label">{STAGE_FORM_TEXT.stage(index + 1)}</legend>
                  <Field id={`${id}-label`} label={STAGE_FORM_TEXT.label} errors={at("label")} required>
                    {(control) => (
                      <TextInput
                        {...control}
                        maxLength={limits.max_label}
                        value={stage.label}
                        onValueChange={(label) => {
                          setStage(index, labelled(stage, label, isFresh("stage", stageKeys.keys[index])));
                        }}
                      />
                    )}
                  </Field>
                  <Field id={`${id}-name`} label={STAGE_FORM_TEXT.name} errors={at("name")} required>
                    {(control) => (
                      <TextInput
                        {...control}
                        pattern={MACHINE_NAME_PATTERN}
                        value={stage.name}
                        onValueChange={(name) => {
                          setStage(index, { name });
                        }}
                      />
                    )}
                  </Field>
                  <CheckboxField
                    id={`${id}-live`}
                    label={STAGE_FORM_TEXT.live}
                    errors={at("live")}
                    checked={stage.live}
                    onCheckedChange={(live) => {
                      setStage(index, { live });
                    }}
                  />
                  <ReorderControls
                    index={index}
                    count={data.stages.length}
                    itemLabel={STAGE_FORM_TEXT.stage(index + 1).toLowerCase()}
                    onMove={(from, to) => {
                      stageKeys.move(from, to);
                      form.update((previous) => ({ ...previous, stages: moveItem(previous.stages, from, to) }));
                    }}
                    onRemove={() => {
                      stageKeys.remove(index);
                      form.update((previous) => removeStage(previous, index));
                    }}
                  />
                </fieldset>
              );
            })}
          </Fieldset>
          <Button
            disabled={data.stages.length >= limits.max_stages}
            onClick={() => {
              const key = stageKeys.add();
              setFresh((previous) => new Set(previous).add(`stage:${key}`));
              form.update((previous) => ({ ...previous, stages: [...previous.stages, newStage()] }));
            }}
          >
            {STAGE_FORM_TEXT.addStage}
          </Button>
          <Field id="set-start" label={STAGE_FORM_TEXT.start} description={STAGE_FORM_TEXT.startHelp} errors={form.error("start")} required>
            {(control) => (
              <Select
                {...control}
                value={data.start}
                placeholder={STAGE_FORM_TEXT.choose}
                options={named.filter((stage) => !stage.live).map((stage) => ({ value: stage.name, label: stageLabel(stage) }))}
                onValueChange={(start) => {
                  form.set("start", start);
                }}
              />
            )}
          </Field>
        </section>

        <section className="card" aria-labelledby="stage-set-moves">
          <h2 id="stage-set-moves">{STAGE_FORM_TEXT.moves}</h2>
          <p>{STAGE_FORM_TEXT.movesHelp(limits.max_moves)}</p>
          {form.error("moves").map((message) => (
            <p key={message} className="field__errors">
              {message}
            </p>
          ))}
          {data.moves.map((move, index) => {
            const id = `move-${String(index)}`;
            const at = (key: string) => form.error(`moves.${String(index)}.${key}`);
            return (
              <fieldset key={moveKeys.keys[index]} className="fieldset form-section">
                <legend className="field__label">{STAGE_FORM_TEXT.move(index + 1)}</legend>
                <Field id={`${id}-label`} label={STAGE_FORM_TEXT.label} errors={at("label")} required>
                  {(control) => (
                    <TextInput
                      {...control}
                      maxLength={limits.max_label}
                      value={move.label}
                      onValueChange={(label) => {
                        setMove(index, labelled(move, label, isFresh("move", moveKeys.keys[index])));
                      }}
                    />
                  )}
                </Field>
                <Field id={`${id}-name`} label={STAGE_FORM_TEXT.name} errors={at("name")} required>
                  {(control) => (
                    <TextInput
                      {...control}
                      pattern={MACHINE_NAME_PATTERN}
                      value={move.name}
                      onValueChange={(name) => {
                        setMove(index, { name });
                      }}
                    />
                  )}
                </Field>
                <Fieldset id={`${id}-from`} legend={STAGE_FORM_TEXT.from} errors={at("from")} required>
                  {named.map((stage) => (
                    <CheckboxField
                      key={stage.name}
                      id={`${id}-from-${stage.name}`}
                      label={stageLabel(stage)}
                      checked={move.from.includes(stage.name)}
                      onCheckedChange={(on) => {
                        setMove(index, { from: on ? [...move.from, stage.name] : move.from.filter((name) => name !== stage.name) });
                      }}
                    />
                  ))}
                </Fieldset>
                <Field id={`${id}-to`} label={STAGE_FORM_TEXT.to} errors={at("to")} required>
                  {(control) => (
                    <Select
                      {...control}
                      value={move.to}
                      placeholder={STAGE_FORM_TEXT.choose}
                      options={named.map((stage) => ({ value: stage.name, label: stageLabel(stage) }))}
                      onValueChange={(to) => {
                        setMove(index, { to });
                      }}
                    />
                  )}
                </Field>
                <CheckboxField
                  id={`${id}-not-by-author`}
                  label={STAGE_FORM_TEXT.notByAuthor}
                  checked={move.not_by_author}
                  onCheckedChange={(on) => {
                    setMove(index, { not_by_author: on });
                  }}
                />
                <CheckboxField
                  id={`${id}-note-required`}
                  label={STAGE_FORM_TEXT.noteRequired}
                  checked={move.note_required}
                  onCheckedChange={(on) => {
                    setMove(index, { note_required: on });
                  }}
                />
                <ReorderControls
                  index={index}
                  count={data.moves.length}
                  itemLabel={STAGE_FORM_TEXT.move(index + 1).toLowerCase()}
                  onMove={(from, to) => {
                    moveKeys.move(from, to);
                    form.update((previous) => ({ ...previous, moves: moveItem(previous.moves, from, to) }));
                  }}
                  onRemove={() => {
                    moveKeys.remove(index);
                    form.update((previous) => removeMove(previous, index));
                  }}
                />
              </fieldset>
            );
          })}
          <Button
            disabled={data.moves.length >= limits.max_moves}
            onClick={() => {
              const key = moveKeys.add();
              setFresh((previous) => new Set(previous).add(`move:${key}`));
              form.update((previous) => ({ ...previous, moves: [...previous.moves, newMove()] }));
            }}
          >
            {STAGE_FORM_TEXT.addMove}
          </Button>
        </section>

        <section className="card" aria-labelledby="stage-set-subtypes">
          <h2 id="stage-set-subtypes">{STAGE_FORM_TEXT.subtypes}</h2>
          <Fieldset id="set-subtypes" legend={STAGE_FORM_TEXT.subtypes} description={STAGE_FORM_TEXT.subtypesHelp} errors={form.error("subtypes")}>
            {content_types.length === 0 && <p>{STAGE_FORM_TEXT.noTypes}</p>}
            {content_types.map((type) => {
              const other = type.set !== null && type.set !== set?.name ? type.set : null;
              return (
                <CheckboxField
                  key={type.name}
                  id={`set-subtype-${type.name}`}
                  label={type.label}
                  description={other === null ? undefined : STAGE_FORM_TEXT.covered(other)}
                  disabled={other !== null}
                  checked={data.subtypes.includes(type.name)}
                  onCheckedChange={(on) => {
                    form.update((previous) => ({
                      ...previous,
                      subtypes: on ? [...previous.subtypes, type.name] : previous.subtypes.filter((name) => name !== type.name),
                    }));
                  }}
                />
              );
            })}
          </Fieldset>
        </section>

        <section className="card" aria-labelledby="stage-set-schedule">
          <h2 id="stage-set-schedule">{STAGE_FORM_TEXT.schedule}</h2>
          {(["scheduled_publish", "scheduled_unpublish"] as const).map((key) => (
            <Field
              key={key}
              id={`set-${key}`}
              label={key === "scheduled_publish" ? STAGE_FORM_TEXT.scheduledPublish : STAGE_FORM_TEXT.scheduledUnpublish}
              errors={form.error(key)}
            >
              {(control) => (
                <Select
                  {...control}
                  value={data[key]}
                  placeholder={STAGE_FORM_TEXT.none}
                  options={data.moves.filter((move) => move.name !== "").map((move) => ({ value: move.name, label: move.label || move.name }))}
                  onValueChange={(name) => {
                    form.set(key, name);
                  }}
                />
              )}
            </Field>
          ))}
        </section>

        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {STAGE_FORM_TEXT.save}
          </Button>
        </div>
      </form>
    </>
  );
}
