import type { Tone } from "../../../components/display";
import { messageId } from "../../../lib/messages";
import type { JobAttempt, JobState } from "../../../types/contract";

export const STATE_TONES: Record<JobState, Tone> = {
  pending: "info",
  running: "info",
  succeeded: "success",
  dead: "danger",
  cancelled: "neutral",
};

export const STATE_LABELS: Record<JobState, string> = {
  pending: messageId("admin-jobs-state-pending"),
  running: messageId("admin-jobs-state-running"),
  succeeded: messageId("admin-jobs-state-succeeded"),
  dead: messageId("admin-jobs-state-dead"),
  cancelled: messageId("admin-jobs-state-cancelled"),
};

export const OUTCOME_LABELS: Record<JobAttempt["outcome"], string> = {
  failed: messageId("admin-jobs-outcome-failed"),
  timed_out: messageId("admin-jobs-outcome-timed-out"),
  panicked: messageId("admin-jobs-outcome-panicked"),
  lost: messageId("admin-jobs-outcome-lost"),
};
