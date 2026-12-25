import { describe, expect, it, vi } from "vitest";
import { DraftLine } from "./drafts";
import { StreamError } from "./stream";

const answers = (...given: unknown[]) => {
  const send = vi.fn<(body: object) => Promise<unknown>>();
  for (const one of given) {
    if (one instanceof Error) {
      send.mockRejectedValueOnce(one);
    } else {
      send.mockResolvedValueOnce(one);
    }
  }
  return send;
};

describe("DraftLine", () => {
  it("names the draft that was seen last, one request after the other", async () => {
    const send = answers({ saved_at: "one" }, { saved_at: "page", draft_saved_at: null }, { discarded: true }, {});
    const line = new DraftLine("opened");
    await Promise.all([1, 2, 3, 4].map((n) => line.post(send, { n })));
    expect(send.mock.calls.map(([body]) => body)).toEqual([{ n: 1, saved_at: "opened" }, { n: 2, saved_at: "one" }, { n: 3, saved_at: null }, { n: 4, saved_at: null }]);
  });

  it("sends what got no answer once more before anything else", async () => {
    const send = answers(new TypeError("cut"), { saved_at: "one" }, { saved_at: "two" });
    const line = new DraftLine(null);
    await expect(line.post(send, { n: 1 })).rejects.toThrow("cut");
    await line.post(send, { n: 2 });
    expect(send.mock.calls.map(([body]) => body)).toEqual([{ n: 1, saved_at: null }, { n: 1, saved_at: null }, { n: 2, saved_at: "one" }]);
  });

  it("does not repeat what was refused, nor what is no draft", async () => {
    const send = answers(new StreamError("no", 409), new TypeError("cut"), { saved_at: "one" });
    const line = new DraftLine(null);
    await expect(line.post(send, { n: 1 })).rejects.toThrow("no");
    await expect(line.post(send, { n: 2 }, { again: false })).rejects.toThrow("cut");
    await line.post(send, { n: 3 });
    expect(send).toHaveBeenCalledTimes(3);
  });

  it("waits for a draft under way before the item itself is saved, and only then", async () => {
    let answer: (given: unknown) => void = () => undefined;
    const line = new DraftLine("opened");
    const save = vi.fn(() => line.seen);
    line.afterwards(save);
    expect(save).toHaveLastReturnedWith("opened");
    const sent = line.post(() => new Promise((done) => { answer = done; }), {});
    line.afterwards(save);
    await Promise.resolve();
    expect(save).toHaveBeenCalledTimes(1);
    answer({ saved_at: "one" });
    await sent;
    await vi.waitFor(() => { expect(save).toHaveBeenCalledTimes(2); });
    expect(save).toHaveLastReturnedWith("one");
    line.saw("theirs");
    expect(line.seen).toBe("theirs");
  });
});
