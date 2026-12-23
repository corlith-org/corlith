import { router } from "@inertiajs/react";
import { useState } from "react";
import { LOGOUT_URL } from "./csrf";
import { forgetHistoryEverywhere } from "./history-key";

/**
 * End the session (`POST /logout`). The pages kept encrypted in the history of this tab and of the
 * browser's other tabs (those of the administration, of a sign-in's second step, and what the site
 * shows a signed-in account) can then no longer be restored without asking the server
 * (`forgetHistoryEverywhere`). Cleared at the click, so that a sign-out that is interrupted (the
 * tab goes elsewhere, the network fails) has cleared them too, and once more when it ends, for
 * what was kept meanwhile (fiftieth review AQ8). The page shown next orders the same, but that
 * order waits in the session, which a late answer to an older request can take from the browser
 * (forty-eighth review AO3).
 *
 * A sign-out overtaken by a sign-in from the same browser is refused for its token, and
 * `SiteHttpClient` sends it again (fiftieth review AQ6).
 */
export function logout(onFinish?: () => void): void {
  forgetHistoryEverywhere();
  router.post(
    LOGOUT_URL,
    {},
    {
      onFinish: () => {
        forgetHistoryEverywhere();
        onFinish?.();
      },
    },
  );
}

/**
 * What a sign-out button needs: `disabled` while its sign-out runs, however that ends. A second
 * one would cancel the first in the browser but not on the server, lose the session to it there,
 * and be refused (fifty-second review AS2).
 */
export function useLogout(): { disabled: boolean; onClick: () => void } {
  const [disabled, setDisabled] = useState(false);
  return {
    disabled,
    onClick: () => {
      setDisabled(true);
      logout(() => {
        setDisabled(false);
      });
    },
  };
}
