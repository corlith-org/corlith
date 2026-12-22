import { router } from "@inertiajs/react";
import { expect, it, vi } from "vitest";
import { spyVisits, visit } from "../test/harness";
import { logout } from "./session";

it("clears the browser's history once the sign-out is answered, whatever page follows", () => {
  const clear = vi.spyOn(router, "clearHistory").mockImplementation(() => undefined);
  const visits = spyVisits();
  logout();
  const sent = visit(visits);
  expect(sent).toMatchObject({ url: "/logout", method: "post" });
  expect(clear).not.toHaveBeenCalled();
  sent.options.onFinish?.({} as never);
  expect(clear).toHaveBeenCalledTimes(1);
});
