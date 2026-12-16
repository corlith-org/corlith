import { describe, expect, it } from "vitest";
import { t } from "../test/messages";
import { emptyStageSet, fromDraft, moveText, newMove, newStage, removeMove, removeStage, renameMove, renameStage, toDraft, type StageSetDraft } from "./stages";

function draft(overrides: Partial<StageSetDraft> = {}): StageSetDraft {
  return { ...emptyStageSet(t), name: "editorial", label: "Editorial", ...overrides };
}

describe("stage set helpers", () => {
  it("convert between a stored set and its editable state", () => {
    const stored = { ...fromDraft(draft()), scheduled_publish: "publish" };
    expect(fromDraft(draft())).not.toHaveProperty("scheduled_publish");
    expect(fromDraft(draft())).not.toHaveProperty("scheduled_unpublish");
    expect(toDraft(stored)).toMatchObject({ scheduled_publish: "publish", scheduled_unpublish: "" });
    expect(fromDraft(toDraft({ ...stored, scheduled_unpublish: "unpublish" }))).toMatchObject({ scheduled_publish: "publish", scheduled_unpublish: "unpublish" });
    expect(toDraft({ ...stored, scheduled_publish: null })).toMatchObject({ scheduled_publish: "" });
  });

  it("rename a stage wherever it is named", () => {
    const renamed = renameStage(draft(), "draft", "writing");
    expect(renamed.start).toBe("writing");
    expect(renamed.moves.map((move) => [move.from, move.to])).toEqual([
      [["writing"], "published"],
      [["published"], "writing"],
    ]);
    const same = draft();
    expect(renameStage(same, "draft", "draft")).toBe(same);
    // An empty name is not a reference: nothing that is empty follows a new name.
    expect(renameStage(draft({ start: "" }), "", "x").start).toBe("");
  });

  it("remove a stage and every reference to it, unless another stage has its name", () => {
    const removed = removeStage(draft(), 0);
    expect(removed.stages.map((stage) => stage.name)).toEqual(["published"]);
    expect(removed.start).toBe("");
    expect(removed.moves.map((move) => [move.from, move.to])).toEqual([
      [[], "published"],
      [["published"], ""],
    ]);
    const twice = draft({ stages: [...emptyStageSet(t).stages, { name: "draft", label: "Again", live: false }] });
    expect(removeStage(twice, 0).start).toBe("draft");
    expect(removeStage(draft(), 9).stages).toHaveLength(2);
  });

  it("rename and remove moves named by the schedules", () => {
    const scheduled = draft({ scheduled_publish: "publish", scheduled_unpublish: "unpublish" });
    expect(renameMove(scheduled, "publish", "go_live")).toMatchObject({ scheduled_publish: "go_live", scheduled_unpublish: "unpublish" });
    expect(renameMove(draft(), "", "x")).toMatchObject({ scheduled_publish: "" });
    expect(removeMove(scheduled, 0)).toMatchObject({ scheduled_publish: "", scheduled_unpublish: "unpublish" });
    expect(removeMove(scheduled, 1)).toMatchObject({ scheduled_publish: "publish", scheduled_unpublish: "" });
    expect(removeMove(scheduled, 1).moves).toHaveLength(1);
    expect(removeMove(scheduled, 9).moves).toHaveLength(2);
  });

  it("start new stages and moves empty, and show a move with its target", () => {
    expect(newStage()).toEqual({ name: "", label: "", live: false });
    expect(newMove()).toMatchObject({ name: "", from: [], to: "" });
    expect(moveText({ label: "Publish", to: { name: "published", label: "Published", live: true } })).toBe("Publish → Published");
  });
});
