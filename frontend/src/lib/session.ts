import { router } from "@inertiajs/react";

/**
 * End the session (`POST /logout`). Whatever the answer, the pages kept in this browser's history
 * can no longer be restored without asking the server. The page shown next orders the same, but
 * that order waits in the session, which a late answer to an older request can take from the
 * browser (forty-eighth review AO3).
 */
export function logout(): void {
  router.post(
    "/logout",
    {},
    {
      onFinish: () => {
        router.clearHistory();
      },
    },
  );
}
