/**
 * What a step-up interrupted. A change refused with the error `step_up` may leave here how it is
 * made again; the step-up dialog does that once, after the server has accepted the confirmation.
 * The change is an ordinary request then, checked by the server like any other: nothing here
 * says that the account has confirmed itself.
 */

let interrupted: (() => void) | null = null;
const listeners = new Set<() => void>();

function set(next: (() => void) | null): void {
  interrupted = next;
  listeners.forEach((listener) => {
    listener();
  });
}

/** `again` is run once the account has confirmed itself, unless that is cancelled. */
export function goOnAfterStepUp(again: () => void): void {
  set(again);
}

/** Forget what was interrupted: the confirmation was cancelled, or the page left. */
export function forgetInterrupted(): void {
  set(null);
}

/** Make the interrupted change again, if there is one, and forget it. */
export function goOn(): void {
  const again = interrupted;
  set(null);
  again?.();
}

/** For `useSyncExternalStore`: whether something waits. */
export function subscribeInterrupted(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function hasInterrupted(): boolean {
  return interrupted !== null;
}
