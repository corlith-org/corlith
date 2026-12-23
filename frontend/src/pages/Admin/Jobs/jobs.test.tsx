import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { JobRow, JobsIndexProps } from "../../../types/contract";
import JobsIndex from "./Index";

const JOB: JobRow = {
  id: "0190a000-0000-7000-8000-0000000000a1",
  queue: "default",
  job_type: "demo.work",
  state: "dead",
  priority: 0,
  attempts: 5,
  max_attempts: 5,
  run_at: "2026-12-13T10:00:00Z",
  created_at: "2026-12-13T10:00:00Z",
  updated_at: "2026-12-13T10:01:00Z",
  started_at: "2026-12-13T10:00:01Z",
  finished_at: "2026-12-13T10:01:00Z",
  lease_expires_at: null,
  locked_by: null,
  unique_key: null,
  producer: "module:demo",
  last_error: "the endpoint refused",
  cancel_requested: false,
  summary: { to: "a***@example.com" },
  payload_erased: false,
  payload_bytes: 42,
};

function props(overrides: Partial<JobsIndexProps> = {}): JobsIndexProps {
  return {
    counts: [
      { queue: "default", state: "dead", count: 1 },
      { queue: "default", state: "pending", count: 3 },
    ],
    queues: ["default", "mail"],
    states: ["pending", "running", "succeeded", "dead", "cancelled"],
    jobs: { items: [JOB], total: 1, limit: 50, offset: 0 },
    filters: { state: "", queue: "", type: "" },
    schedules: [
      {
        name: "module:kernel/kernel.jobs_prune",
        spec: "every:3600000000us",
        next_at: "2026-12-13T11:00:00Z",
        last_fired_at: null,
        registered: true,
        package: null,
      },
      { name: "package:shop/nightly", spec: "", next_at: null, last_fired_at: null, registered: true, package: "shop" },
      { name: "module:old/old.gone", spec: "every:1000000us", next_at: null, last_fired_at: "2026-12-12T00:00:00Z", registered: false, package: null },
    ],
    metrics: { succeeded: 4, retried: 1, dead: 1, recovered: 0, schedules_fired: 2 },
    ...overrides,
  };
}

describe("Admin/Jobs/Index", () => {
  it("shows counts per queue and state, the schedules and the jobs with their summaries only", () => {
    renderPage(JobsIndex, props());
    expect(document.title).toBe("Background jobs");
    const counts = screen.getByRole("table", { name: "Jobs per queue and state" });
    expect(within(counts).getByRole("row", { name: /default 0 0 0 1 0|default/ })).toBeInTheDocument();
    expect(within(counts).getAllByRole("cell").map((cell) => cell.textContent)).toContain("3");
    const schedules = screen.getByRole("table", { name: "Schedules" });
    expect(within(schedules).getByText("module:kernel/kernel.jobs_prune")).toBeInTheDocument();
    expect(within(schedules).getByRole("row", { name: /kernel\.jobs_prune .*Active$/ })).toBeInTheDocument();
    expect(within(schedules).getByRole("row", { name: /^nightly Plugin: shop .*Active$/ })).toBeInTheDocument();
    expect(within(schedules).getByText("Not registered")).toBeInTheDocument();
    const jobs = screen.getByRole("table", { name: "Jobs" });
    expect(within(jobs).getByText("demo.work")).toBeInTheDocument();
    expect(within(jobs).getByText("the endpoint refused")).toBeInTheDocument();
    expect(within(jobs).getByText(/a\*\*\*@example\.com/)).toBeInTheDocument();
    expect(within(jobs).getByText(/42 byte payload \(never shown\)/)).toBeInTheDocument();
  });

  it("retries a dead job", async () => {
    const visits = spyVisits();
    renderPage(JobsIndex, props());
    await userEvent.click(screen.getByRole("button", { name: "Retry demo.work job" }));
    expect(visit(visits)).toMatchObject({ url: `/admin/jobs/${JOB.id}/retry`, method: "post" });
  });

  it("does not offer a retry for a job whose payload was erased", () => {
    renderPage(JobsIndex, props({ jobs: { items: [{ ...JOB, payload_erased: true }], total: 1, limit: 50, offset: 0 } }));
    expect(screen.queryByRole("button", { name: /Retry/ })).not.toBeInTheDocument();
    expect(screen.getByText(/erased when the job finished/)).toBeInTheDocument();
  });

  it("cancels a pending job after confirming", async () => {
    const visits = spyVisits();
    renderPage(JobsIndex, props({ jobs: { items: [{ ...JOB, state: "pending", last_error: null }], total: 1, limit: 50, offset: 0 } }));
    await userEvent.click(screen.getByRole("button", { name: "Cancel demo.work job" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel job" }));
    expect(visit(visits)).toMatchObject({ url: `/admin/jobs/${JOB.id}/cancel`, method: "post" });
  });

  it("filters by state, queue and type, and resets", async () => {
    const visits = spyVisits();
    renderPage(JobsIndex, props());
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "State" }), "dead");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Queue" }), "mail");
    await userEvent.type(screen.getByRole("searchbox", { name: "Job type" }), "mail.send");
    await userEvent.click(screen.getByRole("button", { name: "Filter" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/jobs?state=dead&queue=mail&type=mail.send", method: "get" });
  });

  it("offers a reset for an active filter and explains an empty result", () => {
    renderPage(
      JobsIndex,
      props({ filters: { state: "dead", queue: "", type: "" }, jobs: { items: [], total: 0, limit: 50, offset: 0 } }),
    );
    expect(screen.getByRole("link", { name: "Reset" })).toHaveAttribute("href", "/admin/jobs");
    expect(screen.getByText("No job matches these filters.")).toBeInTheDocument();
  });

  it("says when there are no jobs or schedules", () => {
    renderPage(JobsIndex, props({ jobs: { items: [], total: 0, limit: 50, offset: 0 }, schedules: [] }));
    expect(screen.getByText("No jobs yet.")).toBeInTheDocument();
    expect(screen.getByText("No schedules.")).toBeInTheDocument();
  });

  it("purges finished jobs after confirming", async () => {
    const visits = spyVisits();
    renderPage(JobsIndex, props());
    const form = screen.getByRole("form", { name: "Delete finished jobs" });
    await userEvent.selectOptions(within(form).getByRole("combobox", { name: "Delete" }), "dead");
    await userEvent.clear(within(form).getByRole("spinbutton"));
    await userEvent.type(within(form).getByRole("spinbutton"), "48");
    await userEvent.selectOptions(within(form).getByRole("combobox", { name: "Only in queue" }), "mail");
    await userEvent.click(within(form).getByRole("button", { name: "Delete the chosen jobs" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete…" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/jobs/purge",
      method: "post",
      data: { state: "dead", older_than_hours: 48, queue: "mail" },
    });
  });

  it("purges with zero hours when the field is empty", async () => {
    const visits = spyVisits();
    renderPage(JobsIndex, props());
    const form = screen.getByRole("form", { name: "Delete finished jobs" });
    await userEvent.clear(within(form).getByRole("spinbutton"));
    await userEvent.click(within(form).getByRole("button", { name: "Delete the chosen jobs" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete…" }));
    expect(visit(visits)).toMatchObject({ data: { state: "succeeded", older_than_hours: 0, queue: "" } });
  });
});

describe("Admin/Jobs/Index purge form", () => {
  it("never deletes by submitting the form: only the confirmed button does", async () => {
    const visits = spyVisits();
    renderPage(JobsIndex, props());
    const form = screen.getByRole("form", { name: "Delete finished jobs" });
    await userEvent.type(within(form).getByRole("spinbutton"), "{Enter}");
    expect(visits).not.toHaveBeenCalled();
  });
});
