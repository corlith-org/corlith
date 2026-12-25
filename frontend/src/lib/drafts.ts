/**
 * One window's say over the draft its account keeps of an item: every request names the draft the
 * window has seen last, so the server can refuse to put it in the place of one that another window
 * has saved since. Requests go one after the other, each with what the one before was told.
 */
import { StreamError } from "./stream";

type Send = (body: object) => Promise<unknown>;

/** Whether nobody knows what became of the request: it may have been carried out. */
const unanswered = (error: unknown) => !(error instanceof StreamError) || error.status >= 500;

const savedAt = (answer: unknown): string | null | undefined => {
  if (typeof answer !== "object" || answer === null) {
    return undefined;
  }
  // Where an answer tells of the page too, the draft has a time of its own.
  const { draft_saved_at: draft, saved_at: at } = answer as { draft_saved_at?: unknown; saved_at?: unknown };
  const said = draft === undefined ? at : draft;
  return said === null || typeof said === "string" ? said : undefined;
};

export class DraftLine {
  /** A request that got no answer: sent again before any other, so that the draft it may have left counts as seen. */
  private lost: object | null = null;
  private turn: Promise<unknown> = Promise.resolve();
  private under = 0;

  /** `last`: when the draft this window has seen was saved; `null` for none. */
  constructor(private last: string | null) {}

  /** When the draft this window has seen last was saved: what a save of the item itself names. */
  get seen(): string | null {
    return this.last;
  }

  /** The window was shown the draft that was saved at `at`. */
  saw(at: string | null): void {
    this.last = at;
    this.lost = null;
  }

  /** Do `work` once no request is under way, at once if none is: what one answers counts as seen. */
  afterwards(work: () => void): void {
    if (this.under === 0) {
      work();
    } else {
      void this.turn.then(() => {
        this.afterwards(work);
      });
    }
  }

  /** Save a draft with `send`; `again` is left out for what is no draft and must not be sent twice. */
  post(send: Send, body: object, { again = true }: { again?: boolean } = {}): Promise<unknown> {
    const run = this.turn.then(async () => {
      const { lost } = this;
      if (again && lost !== null && JSON.stringify(lost) !== JSON.stringify(body)) {
        await this.one(send, lost, true);
      }
      return this.one(send, body, again);
    });
    this.under += 1;
    const over = () => {
      this.under -= 1;
    };
    this.turn = run.then(over, over);
    return run;
  }

  private async one(send: Send, body: object, again: boolean): Promise<unknown> {
    try {
      const answer = await send({ ...body, saved_at: this.last });
      this.lost = null;
      const at = savedAt(answer);
      if (at !== undefined) {
        this.last = at;
      }
      return answer;
    } catch (error) {
      if (again) {
        this.lost = unanswered(error) ? body : null;
      }
      throw error;
    }
  }
}
