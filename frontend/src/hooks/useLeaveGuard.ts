import type { PendingVisit } from "@inertiajs/core";
import { router } from "@inertiajs/react";
import { useEffect, useRef, useState } from "react";

export interface LeaveGuard {
  /** Whether a visit waits for an answer. */
  asking: boolean;
  /** Go where the visit was going. */
  leave: () => void;
  stay: () => void;
}

/**
 * While `changed`, hold every visit to another page until it is answered, and let the browser ask
 * before the page is closed or loaded again. A visit to this page itself (its own form) goes on.
 */
export function useLeaveGuard(changed: boolean): LeaveGuard {
  const [held, setHeld] = useState<PendingVisit | null>(null);
  const answered = useRef(false);
  useEffect(() => {
    if (!changed) {
      return undefined;
    }
    const stop = router.on("before", ({ detail: { visit } }) => {
      if (answered.current || visit.prefetch || visit.url.pathname === window.location.pathname) {
        return undefined;
      }
      setHeld(visit);
      return false;
    });
    const onUnload = (event: BeforeUnloadEvent) => {
      if (!answered.current) {
        event.preventDefault();
      }
    };
    window.addEventListener("beforeunload", onUnload);
    return () => {
      stop();
      window.removeEventListener("beforeunload", onUnload);
    };
  }, [changed]);
  return {
    asking: held !== null,
    leave: () => {
      if (held !== null) {
        const { url, method, data } = held;
        answered.current = true;
        setHeld(null);
        router.visit(url, { method, data });
      }
    },
    stay: () => {
      setHeld(null);
    },
  };
}
