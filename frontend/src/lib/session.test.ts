import { router } from "@inertiajs/react";
import { expect, it, vi } from "vitest";
import { spyVisits, visit } from "../test/harness";
import { logout } from "./session";

it("clears the browser's history at the click and once the sign-out is answered, whatever page follows", () => {
  const clear = vi.spyOn(router, "clearHistory").mockImplementation(() => undefined);
  const visits = spyVisits();
  logout();
  // Before any answer: a sign-out that is interrupted never gets one.
  expect(clear).toHaveBeenCalledTimes(1);
  const sent = visit(visits);
  expect(sent).toMatchObject({ url: "/logout", method: "post" });
  sent.options.onFinish?.({} as never);
  expect(clear).toHaveBeenCalledTimes(2);
});
