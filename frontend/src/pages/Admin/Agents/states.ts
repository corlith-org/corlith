import { messageId } from "../../../lib/messages";

/** How an agent's state is shown. */
export const STATE_TONE = { active: "success", paused: "warning", deleted: "danger" } as const;
export const STATE_LABEL = {
  active: messageId("admin-agents-state-active"),
  paused: messageId("admin-agents-state-paused"),
  deleted: messageId("admin-agents-state-deleted"),
} as const;
