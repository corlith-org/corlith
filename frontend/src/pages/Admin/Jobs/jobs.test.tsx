import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { JobRow, JobShowProps, JobsIndexProps } from "../../../types/contract";
import JobsIndex from "./Index";
import JobShow from "./Show";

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
  producer: "module:demo",
  last_error: "the endpoint refused",
  cancel_requested: false,
  summary: { to: "a***@example.com" },
  sensitive: false,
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
    pauses: [
      { queue: "default", paused_at: null, waits: ["media.derive", "search.rebuild"] },
      { queue: "mail", paused_at: null, waits: [] },
      { queue: "packages", paused_at: "2026-12-13T09:00:00Z", waits: ["plugin.job"] },
    ],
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

describe("Admin/Jobs/Index pauses", () => {
  it("says which queues are paused, what waits in each and which cannot be paused", () => {
    renderPage(JobsIndex, props());
    const pauses = screen.getByRole("table", { name: "Pausing" });
    expect(within(pauses).getByRole("row", { name: /^default Runs media\.derive, search\.rebuild/ })).toBeInTheDocument();
    expect(within(pauses).getByRole("row", { name: /^mail Runs Cannot be paused/ })).toBeInTheDocument();
    expect(within(pauses).getByRole("row", { name: /^packages Paused since .* plugin\.job/ })).toBeInTheDocument();
    expect(within(pauses).getAllByRole("button").map((button) => button.getAttribute("aria-label"))).toEqual([
      "Pause the queue default",
      "Resume the queue packages",
    ]);
  });

  it("pauses after confirming, naming what will wait, and resumes at once", async () => {
    const visits = spyVisits();
    renderPage(JobsIndex, props());
    await userEvent.click(screen.getByRole("button", { name: "Pause the queue default" }));
    expect(visits).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText(/media\.derive, search\.rebuild/)).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Pause" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/jobs/queues/default/pause", method: "post" });
    visits.mockClear();
    await userEvent.click(screen.getByRole("button", { name: "Resume the queue packages" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/jobs/queues/packages/resume", method: "post" });
  });

  it("leads to the page of each job", () => {
    renderPage(JobsIndex, props());
    expect(screen.getByRole("link", { name: "Show the job demo.work" })).toHaveAttribute("href", `/admin/jobs/${JOB.id}`);
  });
});

describe("Admin/Jobs/Show", () => {
  const job: JobShowProps["job"] = JOB;
  const show = (overrides: Partial<JobShowProps> = {}): JobShowProps => ({
    job,
    attempts: [
      { attempt: 1, outcome: "timed_out", error: "took longer than 60 s", worker: "w-1", started_at: "2026-12-13T10:00:01Z", ended_at: "2026-12-13T10:01:01Z" },
      { attempt: 2, outcome: "lost", error: "its lease ran out", worker: null, started_at: "2026-12-13T10:02:00Z", ended_at: "2026-12-13T10:03:00Z" },
    ],
    queue_paused: false,
    can_retry: true,
    can_cancel: false,
    ...overrides,
  });

  it("shows how a job stands and why each attempt failed, and retries it", async () => {
    const visits = spyVisits();
    renderPage(JobShow, show());
    expect(document.title).toBe("Job demo.work");
    expect(screen.getByText("dead")).toBeInTheDocument();
    expect(screen.getByText("the endpoint refused")).toBeInTheDocument();
    const attempts = screen.getByRole("table", { name: "Failed attempts" });
    expect(within(attempts).getByRole("row", { name: /^1 took too long took longer than 60 s .*w-1$/ })).toBeInTheDocument();
    expect(within(attempts).getByRole("row", { name: /^2 its worker stopped its lease ran out/ })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Cancel/ })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry demo.work job" }));
    expect(visit(visits)).toMatchObject({ url: `/admin/jobs/${JOB.id}/retry`, method: "post" });
  });

  it("says that a payload is private, and that nothing can be done once it is erased", () => {
    renderPage(JobShow, show({ job: { ...job, sensitive: true, payload_erased: true }, attempts: [], can_retry: false }));
    expect(screen.getByText(/payload is private/)).toBeInTheDocument();
    expect(screen.getByText("erased when the job finished")).toBeInTheDocument();
    expect(screen.getByText("No attempt of this job failed.")).toBeInTheDocument();
    expect(screen.getByText(/^Nothing:/)).toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("says that a job waits for its paused queue, and that a running one was asked to stop", () => {
    const { unmount } = renderPage(JobShow, show({ job: { ...job, state: "pending" }, queue_paused: true, can_retry: false, can_cancel: true }));
    expect(screen.getByText(/The queue of this job is paused/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel demo.work job" })).toBeInTheDocument();
    unmount();
    renderPage(JobShow, show({ job: { ...job, state: "running", cancel_requested: true, locked_by: "w-9" }, can_cancel: true }));
    expect(screen.getByText("asked to stop")).toBeInTheDocument();
    expect(screen.getByText("w-9")).toBeInTheDocument();
  });
});
