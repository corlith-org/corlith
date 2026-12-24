import { messageId } from "../../../lib/messages";

/** How a request's state is shown. */
export const STATE_TONE = {
  waiting: "info",
  approved: "neutral",
  done: "success",
  failed: "danger",
  unknown: "danger",
  refused: "warning",
  expired: "neutral",
  ended: "neutral",
} as const;
export const STATE_LABEL = {
  waiting: messageId("admin-approvals-state-waiting"),
  approved: messageId("admin-approvals-state-approved"),
  done: messageId("admin-approvals-state-done"),
  failed: messageId("admin-approvals-state-failed"),
  unknown: messageId("admin-approvals-state-unknown"),
  refused: messageId("admin-approvals-state-refused"),
  expired: messageId("admin-approvals-state-expired"),
  ended: messageId("admin-approvals-state-ended"),
} as const;
