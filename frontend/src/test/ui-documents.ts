/**
 * The documents the reference plugin (`examples/plugins/hello/src/lib.rs`) returns, as the
 * SDK serializes them (`skip_serializing_if` fields omitted, `method` defaulted to `POST`).
 */
import type { UiDocument } from "../types/ui-document";

/** `GET /plugins/hello/` after the third visit. */
export const HELLO_PAGE: UiDocument = {
  version: 1,
  title: "Hello",
  body: [
    { type: "heading", level: 1, text: "Hello, world!" },
    { type: "key_value", items: [{ key: "Visits", value: "3" }] },
    {
      type: "form",
      action: "greet",
      method: "POST",
      fields: [
        {
          name: "name",
          label: "Who should we greet?",
          required: false,
          input: { kind: "text", value: "world", max_length: 64 },
        },
      ],
      submit_label: "Save",
    },
  ],
};

/** `POST /plugins/hello/greet` response. */
export const HELLO_SAVED: UiDocument = {
  version: 1,
  title: "Saved",
  body: [
    { type: "notice", level: "success", text: "Now greeting Ada." },
    { type: "link", text: "Back", href: "/plugins/hello/" },
  ],
};
