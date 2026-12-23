import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { hold, isHeld, NOTICE_DELAY, release, wait } from "./held-page";

const notice = () => document.querySelector("dialog.held-page");

/** A field of the page, in use. */
function typed(): HTMLElement {
  const field = document.createElement("input");
  document.body.replaceChildren(field);
  field.focus();
  return field;
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  release();
  vi.useRealTimers();
});

it("hides the page and shows it again", () => {
  hold();
  expect(isHeld()).toBe(true);
  expect(document.documentElement).toHaveAttribute("data-held");
  release();
  expect(isHeld()).toBe(false);
});

it("gives the focus up before the page is hidden, and back when it is shown", () => {
  const field = typed();
  let hidden: boolean | null = null;
  field.addEventListener("blur", () => {
    hidden = isHeld();
  });
  hold();
  // Hidden with the field in use, a page that is being frozen is thrown out by Chromium.
  expect(hidden).toBe(false);
  expect(field).not.toHaveFocus();
  // Held once more, as when a held page is left: what had the focus is still known.
  hold();
  release();
  expect(field).toHaveFocus();
});

it("leaves the focus where the page that came has put it", () => {
  typed();
  hold();
  const other = document.createElement("input");
  document.body.append(other);
  other.focus();
  release();
  expect(other).toHaveFocus();
});

it("says after a moment that the server is asked, and asks again when told to", () => {
  const retry = vi.fn();
  hold();
  wait(retry);
  expect(notice()).toBeNull();
  vi.advanceTimersByTime(NOTICE_DELAY);
  expect(notice()).toHaveTextContent("asked of the server again");
  expect(notice()).toHaveAttribute("open");
  // Asked again: still one notice.
  wait(retry);
  vi.advanceTimersByTime(NOTICE_DELAY);
  expect(document.querySelectorAll("dialog")).toHaveLength(1);
  notice()?.querySelector("button")?.click();
  expect(retry).toHaveBeenCalledTimes(1);
  release();
  expect(notice()).toBeNull();
});

it("says nothing when the answer comes at once", () => {
  hold();
  wait(vi.fn());
  release();
  vi.advanceTimersByTime(NOTICE_DELAY);
  expect(notice()).toBeNull();
});
