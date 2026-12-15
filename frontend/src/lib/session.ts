import { router } from "@inertiajs/react";

/** End the session (`POST /logout`). */
export function logout(): void {
  router.post("/logout");
}
