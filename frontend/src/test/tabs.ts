/** The browser's other tabs, for tests: what they post to the site's channel, and what they hear. */
import { vi } from "vitest";
import { HISTORY_MARK } from "../lib/history-key";

/** Stands in for `BroadcastChannel`: every open channel but the sender's hears a message, at once. */
export class FakeChannel {
  static open = new Set<FakeChannel>();
  /** Every message sent by the tab under test. */
  static sent: unknown[] = [];
  onmessage: ((event: { data: unknown }) => void) | null = null;

  constructor(readonly name: string) {
    FakeChannel.open.add(this);
  }

  postMessage(data: unknown): void {
    if (!FakeChannel.open.has(this)) {
      throw new DOMException("Channel is closed", "InvalidStateError");
    }
    FakeChannel.sent.push(data);
  }

  close(): void {
    FakeChannel.open.delete(this);
  }
}

export function useFakeChannel(): void {
  FakeChannel.open.clear();
  FakeChannel.sent = [];
  vi.stubGlobal("BroadcastChannel", FakeChannel);
}

let marks = 0;

/** Another tab leaves a new mark, unheard here: as for a tab that is frozen or not there. */
export function markFromAnotherTab(): string {
  marks += 1;
  const mark = `another-tab-${String(marks)}`;
  window.localStorage.setItem(HISTORY_MARK, mark);
  return mark;
}

/** Another tab posts `data` to this one, without a mark, as where storage is refused. */
export function messageFromAnotherTab(data: unknown = "forget"): void {
  for (const channel of FakeChannel.open) {
    if (channel.name === HISTORY_MARK) {
      channel.onmessage?.({ data });
    }
  }
}

/** Another tab signs out. */
export function anotherTabSignsOut(): void {
  markFromAnotherTab();
  messageFromAnotherTab();
}
