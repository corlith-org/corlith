import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DesignedComposition } from "../../types/design";
import { SaveError, siteBackend, type DesignBackend, type SaveFailure } from "./backend";
import { SAVE_AFTER, SAVE_AT_LEAST_EVERY, Saver } from "./saver";

const value = (version: number): DesignedComposition => ({ parts: [{ kind: "paragraph", id: "p", text: [{ text: `v${version}` }] }], design: { version: 1 } });
const wordsOf = (sent: DesignedComposition) => JSON.stringify(sent.parts).match(/v\d+/)?.[0];

/** A backend whose answers wait to be given. */
function server() {
  const asked: { words: string | undefined; revision: string; published?: boolean; answer: () => void; fail: (failure: SaveFailure) => void }[] = [];
  let revision = 1;
  const seen = vi.fn();
  const ask = <Answer>(sent: DesignedComposition, over: string, answer: () => Answer, published?: boolean) =>
    new Promise<Answer>((done, refuse) => {
      asked.push({ words: wordsOf(sent), revision: over, ...(published === undefined ? {} : { published }), answer: () => { done(answer()); }, fail: (failure) => { refuse(new SaveError(failure)); } });
    });
  const backend: DesignBackend = {
    saveDraft: (sent, over) => ask(sent, over, () => ({ saved_at: "2026-12-21T10:00:00Z", conflict: false })),
    publish: (sent, over, published) => ask(sent, over, () => ({ saved_at: "2026-12-21T11:00:00Z", revision_id: `r${(revision += 1)}`, published }), published),
    other: () => Promise.resolve({ value: value(99), saved_at: "theirs", seen }),
    discard: () => Promise.resolve(),
    render: () => Promise.resolve({ parts: new Map(), sheets: [] }),
  };
  return { asked, backend, seen };
}

describe("two windows with a draft each", () => {
  const conflicted = async () => {
    let version = 1;
    const site = server();
    const saver = new Saver(site.backend, () => ({ version, value: value(version) }), { revision: "r1", published: false });
    saver.changed(1);
    const saved = saver.save();
    await vi.waitFor(() => { expect(site.asked).toHaveLength(1); });
    site.asked[0]?.fail({ kind: "elsewhere" });
    expect(await saved).toBe(false);
    expect(saver.get().failure).toEqual({ kind: "elsewhere" });
    return { site, saver, to: (next: number) => { version = next; saver.changed(next); return next; } };
  };

  it("mine is kept, and a third that came meanwhile is asked about again", async () => {
    const { site, saver } = await conflicted();
    const load = vi.fn(() => 9);
    for (const third of [true, false]) {
      const kept = saver.settle("keep", load);
      await vi.waitFor(() => { expect(site.asked).toHaveLength(third ? 2 : 3); });
      const asked = site.asked.at(-1);
      expect(asked?.words).toBe("v1");
      if (third) {
        asked?.fail({ kind: "elsewhere" });
      } else {
        asked?.answer();
      }
      expect(await kept).toBe(!third);
      expect(saver.unsaved).toBe(third);
      expect(saver.get().failure).toEqual(third ? { kind: "elsewhere" } : null);
    }
    expect(load).not.toHaveBeenCalled();
    saver.stop();
  });

  it("the other is loaded as a change that needs no saving", async () => {
    const { site, saver, to } = await conflicted();
    expect(await saver.settle("load", (other) => { expect(wordsOf(other)).toBe("v99"); return to(2); })).toBe(true);
    expect(site.seen).toHaveBeenCalledTimes(1);
    expect([saver.unsaved, saver.get().phase, saver.get().savedAt, saver.get().failure]).toEqual([false, "saved", "theirs", null]);
    expect(site.asked).toHaveLength(1);
    // Undone: mine is a change again.
    to(3);
    expect(saver.unsaved).toBe(true);
    saver.stop();
  });

  it("neither is touched where the other cannot be loaded", async () => {
    const { site, saver } = await conflicted();
    expect(await saver.settle("load", () => null)).toBe(false);
    expect(site.seen).not.toHaveBeenCalled();
    expect(saver.get().failure).toEqual({ kind: "elsewhere", unlike: true });
    expect(saver.unsaved).toBe(true);
    saver.stop();
  });
});

describe("Saver", () => {
  let version = 0;
  let saver: Saver;
  let site: ReturnType<typeof server>;
  const change = () => {
    version += 1;
    saver.changed(version);
  };
  const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms);
  beforeEach(() => {
    vi.useFakeTimers();
    version = 0;
    site = server();
    saver = new Saver(site.backend, () => ({ version, value: value(version) }), { revision: "r1", published: false });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("saves after the last change, never two at once, and goes on when something changed meanwhile", async () => {
    change();
    await pass(SAVE_AFTER - 1);
    change();
    await pass(SAVE_AFTER - 1);
    expect(site.asked).toHaveLength(0);
    await pass(1);
    expect(site.asked.map((one) => one.words)).toEqual(["v2"]);
    expect(saver.get().phase).toBe("saving");
    change();
    await pass(60_000);
    expect(site.asked).toHaveLength(1);
    site.asked[0]?.answer();
    await pass(0);
    expect(saver.unsaved).toBe(true);
    await pass(SAVE_AFTER);
    expect(site.asked.map((one) => one.words)).toEqual(["v2", "v3"]);
    site.asked[1]?.answer();
    await pass(0);
    expect(saver.get()).toMatchObject({ phase: "saved", savedAt: "2026-12-21T10:00:00Z", failure: null });
    expect(saver.unsaved).toBe(false);
  });

  it("saves someone who never stops typing", async () => {
    for (let time = 0; time < SAVE_AT_LEAST_EVERY; time += 1000) {
      change();
      await pass(1000);
    }
    expect(site.asked).toHaveLength(1);
  });

  it("one at a time for those who wait for it too", async () => {
    change();
    const all = [saver.save(), saver.save({ always: true }), saver.publish(true)];
    await pass(0);
    expect(site.asked).toHaveLength(1);
    site.asked[0]?.answer();
    await pass(0);
    expect(site.asked).toHaveLength(2);
    site.asked[1]?.answer();
    await pass(0);
    expect(site.asked).toHaveLength(3);
    expect(site.asked[2]).toMatchObject({ revision: "r1", published: true });
    site.asked[2]?.answer();
    expect(await Promise.all(all)).toEqual([true, true, expect.objectContaining({ revision_id: "r2" })]);
    // The next one goes over the revision that made.
    void saver.publish(false);
    await pass(0);
    expect(site.asked[3]).toMatchObject({ revision: "r2", published: false });
  });

  it("tries again, less and less often, while the server cannot be reached", async () => {
    change();
    await pass(SAVE_AFTER);
    const pauses = [5000, 15_000, 30_000, 60_000, 60_000];
    for (const [index, pause] of pauses.entries()) {
      site.asked[index]?.fail({ kind: "unreachable", message: "Away" });
      await pass(0);
      expect(saver.get().failure).toEqual({ kind: "unreachable", message: "Away" });
      // A change does not hurry it.
      change();
      await pass(pause - 1);
      expect(site.asked).toHaveLength(index + 1);
      await pass(1);
      expect(site.asked).toHaveLength(index + 2);
    }
    expect(site.asked.at(-1)?.words).toBe("v6");
    site.asked.at(-1)?.answer();
    await pass(0);
    expect(saver.get()).toMatchObject({ phase: "saved", failure: null });
  });

  it("waits for a sign-in, and for a change after a refusal", async () => {
    change();
    void saver.save();
    site.asked[0]?.fail({ kind: "signed_out" });
    await pass(600_000);
    expect(site.asked).toHaveLength(1);
    expect(saver.unsaved).toBe(true);
    saver.retry();
    await pass(0);
    expect(site.asked).toHaveLength(2);
    site.asked[1]?.fail({ kind: "refused", message: "Too long." });
    await pass(600_000);
    saver.retry();
    expect(site.asked).toHaveLength(2);
    expect(saver.get().failure).toEqual({ kind: "refused", message: "Too long." });
    change();
    await pass(SAVE_AFTER);
    expect(site.asked).toHaveLength(3);
  });

  it("keeps the work as a draft when someone else published first, or publishing is refused", async () => {
    change();
    const published = saver.publish(true);
    site.asked[0]?.fail({ kind: "changed" });
    expect(await published).toBeNull();
    expect(saver.get()).toMatchObject({ conflict: true, failure: null, revision: "r1", published: false });
    await pass(SAVE_AFTER);
    site.asked[1]?.answer();
    await pass(0);
    expect(saver.unsaved).toBe(false);
    expect(saver.get().conflict).toBe(true);
    const again = saver.publish(true);
    await pass(0);
    site.asked[2]?.fail({ kind: "refused", message: "Not you." });
    expect(await again).toBeNull();
    expect(saver.get().failure).toEqual({ kind: "refused", message: "Not you." });
    // The work itself is kept, so saving clears it.
    expect(await saver.save()).toBe(true);
    expect(saver.get().failure).toBeNull();
  });

  it("stops with the page, and starts again with what is unsaved", async () => {
    change();
    saver.stop();
    await pass(60_000);
    expect(await saver.save()).toBe(false);
    expect(site.asked).toHaveLength(0);
    saver.start();
    await pass(SAVE_AFTER);
    expect(site.asked).toHaveLength(1);
    const other = new Saver(site.backend, () => ({ version: 7, value: value(7) }), { revision: "r1", published: true });
    other.begin(7);
    expect(other.unsaved).toBe(false);
  });
});

describe("siteBackend", () => {
  const item = { entity_type: "content", subtype: "page", id: "i1", title: "T", published: true, language: "en" };
  const answers = (...responses: (Response | Error)[]) => {
    const fetch = vi.fn(() => {
      const next = responses.shift();
      return next instanceof Error || next === undefined ? Promise.reject(next ?? new Error("no answer")) : Promise.resolve(next);
    });
    vi.stubGlobal("fetch", fetch);
    return fetch;
  };
  const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
  const failure = async (work: Promise<unknown>) => {
    const error: unknown = await work.then(() => null, (reason: unknown) => reason);
    return error instanceof SaveError ? error.failure : error;
  };
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("sends the one field, and reads the answers", async () => {
    const fetch = answers(json({ saved_at: "now", conflict: true }), json({ revision_id: "r2", published: true, saved_at: "page", draft_saved_at: "rest" }), json({ discarded: true, draft_saved_at: null }), json({ parts: { a: { part: "trail" } }, later: ["b", 1], sheets: ["/design-styles/a.css", 1] }), json({}));
    const backend = siteBackend(item, "body", "opened");
    expect(await backend.saveDraft(value(1), "r1", false)).toEqual({ saved_at: "now", conflict: true });
    expect(await backend.publish(value(1), "r1", true)).toEqual({ revision_id: "r2", published: true, saved_at: "page" });
    await backend.discard();
    expect(await backend.render([])).toEqual({ parts: new Map([["a", { part: "trail" }]]), later: ["b"], sheets: ["/design-styles/a.css"] });
    expect(await backend.render([])).toEqual({ parts: new Map(), later: [], sheets: [] });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls.map(([url]) => url)).toEqual(["/admin/content/content/i1/design/working-copy", "/admin/content/content/i1/design", "/admin/content/content/i1/design/working-copy/discard", "/admin/content/content/i1/design/render", "/admin/content/content/i1/design/render"]);
    expect(JSON.parse(calls[3]?.[1].body as string)).toEqual({ field: "body", parts: [] });
    expect(JSON.parse(calls[1]?.[1].body as string)).toEqual({ field: "body", value: value(1), revision_id: "r1", published: true, saved_at: "now" });
    // The draft this window has seen last, each time.
    expect([0, 2].map((at) => (JSON.parse(calls[at]?.[1].body as string) as { saved_at: unknown }).saved_at)).toEqual(["opened", "rest"]);
  });

  it("says what went wrong, and tries an old token's refusal once more", async () => {
    const backend = siteBackend(item, "body", "opened");
    const draft = () => failure(backend.saveDraft(value(1), "r1", false));
    const refused = (fields: Record<string, string[]>, status = 422) => json({ error: { message: "No", fields } }, status);
    answers(new TypeError("offline"));
    expect(await draft()).toMatchObject({ kind: "unreachable" });
    answers(json({ error: { message: "Sign in" } }, 401));
    expect(await draft()).toEqual({ kind: "signed_out" });
    answers(refused({ revision_id: ["Stale"] }));
    expect(await draft()).toEqual({ kind: "changed" });
    answers(refused({ "fields.body": ["Too long"] }));
    expect(await draft()).toEqual({ kind: "refused", message: "Too long" });
    // Another window has saved the draft: sending it again would not help.
    answers(refused({ saved_at: ["Another window"] }));
    expect(await draft()).toEqual({ kind: "elsewhere" });
    // The other draft may be looked at; only once it counts as seen is it saved over.
    const over = () => (JSON.parse(vi.mocked(fetch).mock.lastCall?.[1]?.body as string) as { saved_at: unknown }).saved_at;
    answers(json({ value: value(7), saved_at: "theirs" }));
    const other = await backend.other();
    expect(other.value).toEqual(value(7));
    expect(vi.mocked(fetch).mock.lastCall?.[0]).toMatch(/\/design\/working-copy\?field=body$/);
    answers(refused({ saved_at: ["Another window"] }));
    await draft();
    expect(over()).toBe("opened");
    other.seen();
    answers(refused({ saved_at: ["Another window"] }));
    expect(await draft()).toEqual({ kind: "elsewhere" });
    expect(over()).toBe("theirs");
    answers(json({ value: 3, saved_at: null }));
    expect(await failure(backend.other())).toMatchObject({ kind: "unreachable" });
    answers(refused({ working_copy: ["Too often"] }));
    expect(await draft()).toEqual({ kind: "unreachable", message: "Too often" });
    answers(json({ something: "else" }));
    expect(await draft()).toMatchObject({ kind: "unreachable" });
    answers(json({ something: "else" }));
    expect(await failure(backend.publish(value(1), "r1", true))).toMatchObject({ kind: "unreachable" });
    answers(refused({}, 403), json({ saved_at: "now", conflict: false }));
    expect(await backend.saveDraft(value(1), "r1", false)).toEqual({ saved_at: "now", conflict: false });
    answers(refused({}, 403), refused({}, 403));
    expect(await draft()).toMatchObject({ kind: "refused" });
  });
});
