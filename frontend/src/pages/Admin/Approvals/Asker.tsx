import { useT } from "../../../hooks/useMessages";
import type { ApprovalRow } from "../../../types/contract";

/** Who asks: an agent and the account that answers for it, or an account's own token. */
export function Asker({ request }: { request: ApprovalRow }) {
  const t = useT();
  const account = request.account ?? t("admin-approvals-account-gone");
  return request.agent === null
    ? t("admin-approvals-token-of", { account })
    : t("admin-approvals-agent-of", { agent: request.agent, account });
}
