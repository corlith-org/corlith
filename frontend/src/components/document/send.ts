import type { FormDataConvertible, RequestPayload } from "@inertiajs/core";
import { router } from "@inertiajs/react";
import type { SubmitEvent } from "react";

/**
 * Send `event`'s form through the app, as the administration does everything (the token goes in a
 * header): the same names and values the browser would send. `unchecked`: check boxes sent as
 * `false`, which plugins written for interface 0.1 and 0.2 may read.
 */
export function sendThroughApp(event: SubmitEvent<HTMLFormElement>, action: string, get: boolean, unchecked: readonly string[] = []): void {
  event.preventDefault();
  const submitter: HTMLElement | null = event.nativeEvent instanceof globalThis.SubmitEvent ? event.nativeEvent.submitter : null;
  const button = submitter instanceof HTMLButtonElement ? submitter : null;
  const entries = [...new FormData(event.currentTarget).entries()];
  if (button !== null && button.name !== "") {
    entries.push([button.name, button.value]);
  }
  const sent = entries.filter(([, value]) => typeof value === "string" || value.name !== "" || value.size > 0);
  for (const name of unchecked) {
    if (!sent.some(([key]) => key === name)) {
      sent.push([name, "false"]);
    }
  }
  let data: RequestPayload;
  if (sent.some(([, value]) => typeof value !== "string")) {
    data = new FormData();
    for (const [name, value] of sent) {
      data.append(name, value);
    }
  } else {
    const values: Record<string, FormDataConvertible> = {};
    for (const [name, value] of sent) {
      const before = values[name];
      values[name] = before === undefined ? value : Array.isArray(before) ? [...before, value] : [before, value];
    }
    data = values;
  }
  const target = button?.getAttribute("formaction") ?? action;
  router.visit(target, { method: get ? "get" : "post", data, preserveScroll: true });
}
