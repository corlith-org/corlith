import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderWithPage, setPage, spyVisits, visit } from "../test/harness";
import { StepUpDialog } from "./StepUpDialog";

const NEEDED =
  "Confirm it is you (your password, and a code from your authenticator app if you use one) to make this change.";

describe("StepUpDialog", () => {
  it("stays closed while no change asked for a step-up", () => {
    renderWithPage(<StepUpDialog />, { errors: {} });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    // No hidden password field for password managers or beside the page's own fields.
    expect(document.querySelector("input")).toBeNull();
    expect(document.querySelector("form")).toBeNull();
  });

  it("asks for the password and an optional code, and sends them to the step-up", async () => {
    const visits = spyVisits();
    renderWithPage(<StepUpDialog />, { errors: { step_up: NEEDED } });
    const dialog = screen.getByRole("dialog", { name: "Confirm it is you" });
    expect(
      within(dialog).getByText(/Then make the change again\./),
    ).toBeInTheDocument();
    // Its explanation is read out with its title.
    expect(dialog).toHaveAccessibleDescription(
      `${NEEDED} Then make the change again.`,
    );
    const confirm = within(dialog).getByRole("button", { name: "Confirm" });
    expect(confirm).toBeDisabled();
    await userEvent.type(
      within(dialog).getByLabelText(/Your current password/),
      "secret",
    );
    await userEvent.click(confirm);
    const sent = visit(visits);
    expect(sent).toMatchObject({
      url: "/admin/account/step-up",
      method: "post",
      data: { password: "secret", otp: null },
    });
    // The page behind keeps its form input for the change to be made again.
    expect(sent.options).toMatchObject({ preserveState: true });
    await act(async () => {
      sent.options.onStart?.({} as never);
      await Promise.resolve();
    });
    expect(confirm).toBeDisabled();
    await act(async () => {
      sent.options.onFinish?.({} as never);
      await Promise.resolve();
    });
    expect(within(dialog).getByLabelText(/Your current password/)).toHaveValue(
      "",
    );
    await userEvent.type(
      within(dialog).getByLabelText(/Your current password/),
      "secret",
    );
    await userEvent.type(
      within(dialog).getByLabelText(/Code from your authenticator app/),
      "123456",
    );
    await userEvent.click(confirm);
    expect(visit(visits).data).toMatchObject({
      password: "secret",
      otp: "123456",
    });
  });

  it("shows a refused confirmation under its own fields and closes on cancel", async () => {
    renderWithPage(<StepUpDialog />, {
      errors: {
        step_up: NEEDED,
        step_up_password: "Wrong password.",
        step_up_otp: "This code is not valid.",
      },
    });
    const dialog = screen.getByRole("dialog", { name: "Confirm it is you" });
    expect(within(dialog).getByText("Wrong password.")).toBeInTheDocument();
    expect(
      within(dialog).getByText("This code is not valid."),
    ).toBeInTheDocument();
    await userEvent.type(
      within(dialog).getByLabelText(/Your current password/),
      "x",
    );
    await userEvent.click(
      within(dialog).getByRole("button", { name: "Cancel" }),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(document.querySelector("input")).toBeNull();
  });

  it("gives focus back to the control that sent the change when it closes", async () => {
    const page = () => (
      <main id="main" tabIndex={-1}>
        <button type="button">Save</button>
        <StepUpDialog />
      </main>
    );
    const { rerender } = renderWithPage(page(), { errors: {} });
    const save = screen.getByRole("button", { name: "Save" });
    await userEvent.click(save);
    // The page sent the change and was refused: the button lost focus while it was sent.
    save.blur();
    setPage({ errors: { step_up: NEEDED } });
    rerender(page());
    const dialog = screen.getByRole("dialog", { name: "Confirm it is you" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(save).toHaveFocus();
    // A control gone from the page leaves focus on the main region instead.
    save.remove();
    setPage({ errors: { step_up: NEEDED } });
    rerender(page());
    await userEvent.click(
      within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }),
    );
    expect(document.getElementById("main")).toHaveFocus();
  });
});
