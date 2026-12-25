/**
 * Undo and redo: the reverse of each change, at most 200 steps or 20 MB. Repeated changes of one
 * setting within 800 ms are one step, as typing is.
 */
import type { Command } from "../../types/design";

export interface HistoryStep {
  /** Undoes the change (in the undo list) or does it again (in the redo list). */
  readonly command: Command;
  /** What the change was, for the history panel: the command's own name, or the name it was given. */
  readonly name: string;
  /** The parts it was about, to select them again. */
  readonly about: readonly string[];
  readonly at: number;
  readonly bytes: number;
}

export const MOST_STEPS = 200;
export const MOST_BYTES = 20 * 1024 * 1024;
export const JOIN_WITHIN = 800;
/** The name of a change of one setting of several parts. */
export const SEVERAL_LOOKS = "several_looks";

/** What a change sets, for joining: the same setting of the same part; `null` for what never joins. */
export function settingOf(command: Command): string | null {
  switch (command.do) {
    case "set_content":
      return `content ${command.id}`;
    case "set_style":
      return `style ${JSON.stringify([command.target.part, command.target.area, command.target.state, command.target.device, Object.keys(command.values).sort()])}`;
    case "set_part":
      return `part ${JSON.stringify([command.id, Object.keys(command.values).sort()])}`;
    case "set_page":
      return `page ${JSON.stringify(Object.keys(command.values).sort())}`;
    case "together":
      // The same looks of several parts are one setting; other changes done together never join.
      return command.name === SEVERAL_LOOKS ? command.commands.map(settingOf).join(" ") : null;
    default:
      return null;
  }
}

export class History {
  private undoList: HistoryStep[] = [];
  private redoList: HistoryStep[] = [];
  private bytes = 0;
  /** The setting the last step changed, while another change of it still joins. */
  private open: { setting: string; at: number; gesture: string | undefined } | null = null;

  get undos(): readonly HistoryStep[] {
    return this.undoList;
  }

  get redos(): readonly HistoryStep[] {
    return this.redoList;
  }

  /** A change was made: `reverse` undoes it. Changes of one setting in one `gesture` (a drag) join however slow it is. */
  record(command: Command, reverse: Command, name: string, about: readonly string[], now: number, joins = true, gesture?: string): void {
    const setting = joins ? settingOf(command) : null;
    this.redoList = [];
    const last = this.undoList.at(-1);
    if (setting !== null && last !== undefined && this.open?.setting === setting && (gesture === undefined ? now - this.open.at < JOIN_WITHIN : gesture === this.open.gesture)) {
      // The first reverse leads back to before all of them.
      this.open.at = now;
      return;
    }
    this.open = setting === null ? null : { setting, at: now, gesture };
    this.push(this.undoList, { command: reverse, name, about, at: now, bytes: JSON.stringify(reverse).length * 2 });
  }

  /** The next change is a step of its own, whatever it sets. */
  close(): void {
    this.open = null;
  }

  /** Take the last step; `perform` does its command and gives the reverse. */
  undo(perform: (step: HistoryStep) => Command): HistoryStep | null {
    return this.step(this.undoList, this.redoList, perform);
  }

  redo(perform: (step: HistoryStep) => Command): HistoryStep | null {
    return this.step(this.redoList, this.undoList, perform);
  }

  private step(from: HistoryStep[], to: HistoryStep[], perform: (step: HistoryStep) => Command): HistoryStep | null {
    const step = from.at(-1);
    if (step === undefined) {
      return null;
    }
    const reverse = perform(step);
    from.pop();
    this.bytes -= step.bytes;
    this.open = null;
    this.push(to, { ...step, command: reverse, bytes: JSON.stringify(reverse).length * 2 });
    return step;
  }

  private push(list: HistoryStep[], step: HistoryStep): void {
    list.push(step);
    this.bytes = [...this.undoList, ...this.redoList].reduce((sum, one) => sum + one.bytes, 0);
    // The oldest go first; the newest is kept even when it alone is over the limit.
    while (this.undoList.length > MOST_STEPS || (this.bytes > MOST_BYTES && this.undoList.length > 1)) {
      this.bytes -= this.undoList.shift()?.bytes ?? 0;
    }
  }
}
