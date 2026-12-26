import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { PersonalData } from "../../../types/contract";
import PersonalDataPage from "./PersonalData";

const NOTHING: PersonalData = {
  records: [],
  messages: [],
  jobs: [],
  files: [],
  grants: [],
  submissions: [],
  addresses: [],
  values: [],
  no_mail: null,
  sender: null,
  unreached: [],
};

const FOUND: PersonalData = {
  ...NOTHING,
  records: [{ plugin: "shop", collection: "orders", id: "1", value: { email: "ann@example.com" } }],
  messages: [{ plugin: "shop", id: "m1", state: "pending", subject: "Your order", text: "Thank you" }],
};

describe("Admin/People/PersonalData", () => {
  it("looks for an address without putting it in the URL", async () => {
    const visits = spyVisits();
    renderPage(PersonalDataPage, { email: "", found: null, erased: null });
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("The person’s e-mail address"), "ann@example.com");
    await userEvent.click(screen.getByRole("button", { name: "Show what is kept" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people/personal-data/export", method: "post", data: { email: "ann@example.com" } });
  });

  it("shows what is kept, saves it, and erases it once confirmed", async () => {
    const visits = spyVisits();
    const create = vi.fn(() => "blob:x");
    const revoke = vi.fn();
    vi.stubGlobal("URL", Object.assign(URL, { createObjectURL: create, revokeObjectURL: revoke }));
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
    renderPage(PersonalDataPage, { email: "ann@example.com", found: FOUND, erased: null });
    expect(screen.getByRole("table", { name: "Records" })).toHaveTextContent("orders");
    expect(screen.getByRole("table", { name: "Queued messages" })).toHaveTextContent("Your order");
    await userEvent.click(screen.getByRole("button", { name: "Save as a file" }));
    expect(create).toHaveBeenCalledOnce();
    expect(click).toHaveBeenCalledOnce();
    expect(revoke).toHaveBeenCalledWith("blob:x");
    await userEvent.click(screen.getByRole("button", { name: "Erase" }));
    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveTextContent("ann@example.com");
    await userEvent.click(within(dialog).getByRole("button", { name: "Erase" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people/personal-data/erase", method: "post", data: { email: "ann@example.com" } });
    vi.unstubAllGlobals();
  });

  it("says when nothing is kept", () => {
    renderPage(PersonalDataPage, { email: "bob@example.com", found: NOTHING, erased: null });
    expect(screen.getByRole("status")).toHaveTextContent("Nothing is kept about this address.");
    expect(screen.queryByRole("button", { name: "Erase" })).not.toBeInTheDocument();
  });

  it("says that a conversation with the site assistant is kept, and offers to erase it", () => {
    renderPage(PersonalDataPage, { email: "ann@example.com", found: { ...NOTHING, site_assistant: { conversation: {} } }, erased: null });
    expect(screen.getByText(/conversation of theirs with the site assistant/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Erase" })).toBeInTheDocument();
  });

  it("shows files, jobs and other values, what is kept on purpose and where there may be more", () => {
    const at = "2027-01-31T08:00:00Z";
    renderPage(PersonalDataPage, {
      email: "ann@example.com",
      erased: null,
      found: {
        ...NOTHING,
        jobs: [{ plugin: "shop", id: "j", state: "dead", name: "remind", payload: { to: "ann" } }],
        files: [{ plugin: "shop", id: "f", name: "cv.pdf", bytes: 3, place: "held" }],
        grants: [{ plugin: "shop", id: "g", file: "f", downloads: 1, until: at }],
        submissions: [{ plugin: "shop", id: "s", sent_at: at }],
        values: [
          { plugin: "shop", key: null, value: "a hat" },
          { plugin: "shop", key: "ann:cart", value: 2 },
        ],
        no_mail: { reason: "complaint", since: at },
        unreached: [{ plugin: "poll", why: "cannot_say", collection: null }],
      },
    });
    const table = screen.getByRole("table", { name: "Files, jobs and other values" });
    for (const text of ['{"to":"ann"}', "cv.pdf", "Form sent", '"a hat"', '{"ann:cart":2}']) {
      expect(table).toHaveTextContent(text);
    }
    expect(screen.getByText(/gets? no mail/)).toBeInTheDocument();
    expect(screen.getByText(/^poll takes data from people/)).toBeInTheDocument();
  });

  it("offers to erase an address that is only a sender of the site", () => {
    const sender = { address: "ann@example.com", added_at: "2027-01-31T08:00:00Z", confirmed_at: null };
    renderPage(PersonalDataPage, { email: "ann@example.com", erased: null, found: { ...NOTHING, sender } });
    expect(screen.getByText(/mail may be from this address/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Erase/ })).toBeInTheDocument();
  });

  it("never takes an erasure for done that left something", () => {
    const counts = { records: 4, messages: 0, jobs: 0, files: 0, grants: 0, submissions: 0, values: 0, addresses: 0 };
    renderPage(PersonalDataPage, {
      email: "ann@example.com",
      found: null,
      erased: {
        ...counts,
        running: 1,
        sender: false,
        no_mail_kept: false,
        left: [{ plugin: "forms", text: "<b>Contact</b> sends its mail to this address: choose another." }],
        unreached: [
          { plugin: "forms", why: "more_left", collection: null },
          { plugin: "poll", why: "unfinished", collection: null },
          { plugin: "shop", why: "failed", collection: null },
          { plugin: "shop", why: "records_name_them", collection: "notes" },
        ],
      },
    });
    expect(screen.getByText("Not everything was erased")).toBeInTheDocument();
    expect(screen.getByText(/Records: 4/)).toBeInTheDocument();
    expect(screen.getByText(/running just now: 1/)).toBeInTheDocument();
    expect(screen.getByText(/^shop failed/)).toBeInTheDocument();
    // The plugin's own words, as text and as its own.
    expect(screen.getByText("forms says: “<b>Contact</b> sends its mail to this address: choose another.”")).toBeInTheDocument();
    expect(screen.getByText(/^forms says that it left more/)).toBeInTheDocument();
    expect(screen.getByText(/^poll had more to go through/)).toBeInTheDocument();
    expect(screen.getByText(/Records “notes” of shop/)).toBeInTheDocument();
  });
});
