import { router } from "@inertiajs/react";
import { act, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { subtype, entity, ENTITY_ID, entryForm, uploadRules } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ContentFormProps, Part, WorkingCopy } from "../../../types/contract";
import ContentForm from "./Form";
import Scheduled from "./Scheduled";

const composed = subtype({
  fields: [{ name: "story", label: "Story", description: "", field_type: "composition", required: false, cardinality: 1, settings: {} }],
});

function props(overrides: Partial<ContentFormProps> = {}): ContentFormProps {
  return {
    subtype: composed,
    entity: entity({ fields: { story: { parts: [{ kind: "paragraph", id: "a", text: [{ text: "Stored" }] }] } } }),
    entry_form: entryForm(composed, {
      components: [
        { field: "story", input: "composer", control: "composer", settings: {}, required: false, label: "Story", help: "", placeholder: "", section: null },
      ],
    }),
    terms: {},
    text_formats: [],
    media: {},
    upload: uploadRules(),
    composition: {
      story: {
        kinds: [{ name: "paragraph", label: "Paragraph", container: false, inline: true, settings: null }],
        format: "basic",
        permitted: true,
        marks: { strong: true, emphasis: true, code: true },
        links: { schemes: ["https"], relative: true },
        max_parts: 10,
        max_depth: 2,
      },
    },
    working_copy: null,
    schedule: {
      allowed: true,
      time_zone: "Europe/Berlin",
      publish: { at: "2027-01-01T09:00:00Z", local: "2027-01-01T10:00", current: true },
      unpublish: null,
      revision_id: "rev-1",
    },
    ...overrides,
  };
}

function copy(overrides: Partial<WorkingCopy> = {}): WorkingCopy {
  return {
    id: "0190a000-0000-7000-8000-0000000000cc",
    entity_type: "content",
    subtype: "article",
    entity_id: ENTITY_ID,
    base_revision: entity().revision_id,
    entry_form: "default",
    draft: { title: "Draft title", published: false, fields: { story: { parts: [{ kind: "paragraph", id: "a", text: [{ text: "Unsaved" }] }] } } },
    updated_at: "2026-12-14T10:00:00Z",
    conflict: false,
    ...overrides,
  };
}

function mockFetch() {
  const calls: { url: string; body: unknown; headers: Record<string, string> }[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    calls.push({ url, body: JSON.parse(typeof init?.body === "string" ? init.body : "null"), headers: (init?.headers ?? {}) as Record<string, string> });
    return Promise.resolve(new Response(JSON.stringify({ id: "x", saved_at: "2026-12-14T10:05:00Z", conflict: false }), { status: 200, headers: { "Content-Type": "application/json" } }));
  });
  return calls;
}

afterEach(() => {
  vi.useRealTimers();
});

describe("the content form's editor", () => {
  it("offers to restore a kept draft, and autosaves only after the choice", async () => {
    const calls = mockFetch();
    document.cookie = "XSRF-TOKEN=token-1";
    renderPage(ContentForm, props({ working_copy: copy() }));
    expect(screen.getByText("You have unsaved changes")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Preview" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Restore my changes" }));
    expect(screen.getByRole("textbox", { name: /^Title/ })).toHaveValue("Draft title");
    expect(screen.getByRole("textbox", { name: "Paragraph “Unsaved”" })).toHaveTextContent("Unsaved");
    // Typing triggers an autosave of the form's values, with the CSRF header.
    await userEvent.type(screen.getByRole("textbox", { name: /^Title/ }), "!");
    await waitFor(
      () => {
        expect(calls.some((call) => call.url === `/admin/content/content/${ENTITY_ID}/working-copy`)).toBe(true);
      },
      { timeout: 4000 },
    );
    const saved = calls.find((call) => call.url.endsWith("/working-copy"));
    expect(saved?.body).toMatchObject({ title: "Draft title!", revision_id: entity().revision_id, entry_form: "default" });
    expect(saved?.headers["X-XSRF-TOKEN"]).toBe("token-1");
    await waitFor(() => {
      expect(screen.getByText(/Draft saved/)).toBeInTheDocument();
    });
  });

  it("warns before restoring over a newer version, and discards on request", async () => {
    const calls = mockFetch();
    renderPage(ContentForm, props({ working_copy: copy({ conflict: true }) }));
    expect(screen.getByText(/Someone saved this item after you made those changes/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Restore my changes over the newer version" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Discard them" }));
    expect(screen.queryByText("You have unsaved changes")).toBeNull();
    expect(calls.map((call) => call.url)).toContain(`/admin/content/content/${ENTITY_ID}/working-copy/discard`);
    expect(screen.getByRole("textbox", { name: "Paragraph “Stored”" })).toBeInTheDocument();
  });

  it("names the draft it has seen when the item is saved, so that another window's stays", async () => {
    mockFetch();
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    const visits = spyVisits();
    renderPage(ContentForm, props({ draft_saved_at: "2026-12-14T10:00:00Z" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ saved_at: "2026-12-14T10:00:00Z" });
    // Once it has saved one of its own, that is the one.
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    await waitFor(() => { expect(open).toHaveBeenCalled(); });
    visits.mockClear();
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => { expect(visits).toHaveBeenCalled(); });
    expect(visit(visits).data).toMatchObject({ saved_at: "2026-12-14T10:05:00Z" });
  });

  it("saves the draft before opening the preview in a new window", async () => {
    const calls = mockFetch();
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    renderPage(ContentForm, props());
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    await waitFor(() => {
      expect(open).toHaveBeenCalledWith(`/admin/content/content/${ENTITY_ID}/preview`, "_blank", "noopener");
    });
    expect(calls[0]?.url).toBe(`/admin/content/content/${ENTITY_ID}/working-copy`);
    expect((calls[0]?.body as { fields: { story: { parts: Part[] } } }).fields.story.parts[0]).toMatchObject({ kind: "paragraph" });
  });

  describe("with a field that can be designed", () => {
    const rules = props().composition as NonNullable<ContentFormProps["composition"]>;
    const designable = (overrides: Partial<ContentFormProps> = {}) => props({ composition: { story: { ...rules.story!, design: true } }, ...overrides });
    const button = () => screen.getByRole("button", { name: "Design this page" });
    const address = `/admin/content/content/${ENTITY_ID}/design?field=story`;

    it("opens the designer, with what was typed kept first", async () => {
      const calls = mockFetch();
      const visits = vi.spyOn(router, "visit").mockImplementation(() => undefined);
      renderPage(ContentForm, designable());
      await userEvent.click(button());
      await waitFor(() => {
        expect(visits).toHaveBeenCalledWith(address);
      });
      // Nothing was changed: no draft is made of it.
      expect(calls).toEqual([]);
      await userEvent.type(screen.getByRole("textbox", { name: /^Title/ }), "!");
      await userEvent.click(button());
      await waitFor(() => {
        expect(visits).toHaveBeenCalledTimes(2);
      });
      expect(calls[0]?.url).toBe(`/admin/content/content/${ENTITY_ID}/working-copy`);
    });

    it("stays when what was typed cannot be kept", async () => {
      vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("away"));
      const visits = vi.spyOn(router, "visit").mockImplementation(() => undefined);
      renderPage(ContentForm, designable());
      await userEvent.type(screen.getByRole("textbox", { name: /^Title/ }), "!");
      await userEvent.click(button());
      expect(await screen.findByText(/the designer was not opened/)).toBeInTheDocument();
      expect(visits).not.toHaveBeenCalled();
    });

    it("never lets the composer lose a design", () => {
      const story = { parts: [{ kind: "paragraph", id: "a", text: [{ text: "Stored" }] }], design: { version: 1 } };
      const { unmount } = renderPage(ContentForm, designable({ entity: entity({ fields: { story } }) }));
      expect(screen.getByText("This page is designed.")).toBeInTheDocument();
      expect(screen.queryByRole("textbox", { name: /Paragraph/ })).toBeNull();
      expect(button()).toBeEnabled();
      unmount();
      // Parts only a designed page has, further in, are more than the composer knows too.
      const inside = { parts: [{ kind: "group", id: "g", parts: [{ kind: "box", id: "b", parts: [] }] }] };
      renderPage(ContentForm, designable({ entity: entity({ fields: { story: inside } }) }));
      expect(screen.getByText("This page is designed.")).toBeInTheDocument();
    });

    it("creates a new item and goes on to its design", async () => {
      const visits = spyVisits();
      renderPage(ContentForm, designable({ entity: null, schedule: null }));
      await userEvent.type(screen.getByLabelText(/^Title/), "Bakery");
      await userEvent.click(button());
      expect(visits.mock.calls.at(-1)?.[0]).toBe("/admin/content/content/new/article");
      expect(JSON.stringify(visits.mock.calls.at(-1)?.[1])).toContain('"design":"story"');
    });

    it("waits for the choice about unsaved changes", () => {
      const { unmount } = renderPage(ContentForm, designable({ entity: null, schedule: null }));
      expect(button()).toBeEnabled();
      unmount();
      renderPage(ContentForm, designable({ working_copy: copy() }));
      expect(button()).toBeDisabled();
    });

    it("is not offered where the field does not allow it", () => {
      renderPage(ContentForm, props());
      expect(screen.queryByRole("button", { name: "Design this page" })).toBeNull();
    });
  });

  it("schedules in the site's time zone", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props());
    expect(screen.getAllByText(/Time zone: Europe\/Berlin/).length).toBeGreaterThan(0);
    const publish = screen.getByLabelText(/^Publish at/);
    expect(publish).toHaveValue("2027-01-01T10:00");
    await userEvent.clear(publish);
    await act(async () => {
      await userEvent.type(screen.getByLabelText(/^Unpublish at/), "2027-02-01T08:30");
    });
    await userEvent.click(screen.getByRole("button", { name: "Save schedule" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: `/admin/content/content/${ENTITY_ID}/schedule`, method: "put" });
    // The revision the form shows goes back with it (thirteenth review D11).
    expect(sent.data).toEqual({ publish_at: "", unpublish_at: "2027-02-01T08:30", revision_id: "rev-1", time_zone: "Europe/Berlin" });
  });

  it("has no schedule for users who may not schedule", () => {
    renderPage(ContentForm, props({ schedule: { allowed: false, time_zone: "UTC", publish: null, unpublish: null, revision_id: "rev-1" } }));
    expect(screen.queryByRole("button", { name: "Save schedule" })).toBeNull();
  });
});

describe("sharing a preview", () => {
  it("is offered on an item's form to whoever may, and to nobody else", () => {
    const { unmount } = renderPage(ContentForm, props({ may_share: true }));
    expect(screen.getByRole("link", { name: "Share a preview" })).toHaveAttribute("href", `/admin/content/content/${ENTITY_ID}/share-links`);
    unmount();
    renderPage(ContentForm, props({ may_share: false }));
    expect(screen.queryByRole("link", { name: "Share a preview" })).toBeNull();
  });
});

describe("Admin/Content/Scheduled", () => {
  it("lists scheduled changes in the site's zone and sets the zone", async () => {
    const visits = spyVisits();
    renderPage(Scheduled, {
      items: [
        {
          id: "s1",
          item: ENTITY_ID,
          entity_type: "content",
          title: "Hello world",
          action: "publish",
          run_at: "2027-01-01T09:00:00Z",
          local: "2027-01-01T10:00",
          scheduled_by: "editor",
          edit_url: `/admin/content/content/${ENTITY_ID}/edit`,
        },
      ],
      time_zone: "Europe/Berlin",
      can_administer: true,
      settings_url: null, preview_links: { max_days: 30, limit: 90 },
    });
    expect(screen.getByRole("link", { name: "Hello world" })).toHaveAttribute("href", `/admin/content/content/${ENTITY_ID}/edit`);
    expect(screen.getByText("2027-01-01 10:00")).toBeInTheDocument();
    // On a telephone it folds, as every table of the administration.
    expect(screen.getByRole("table", { name: "Scheduled changes" })).toHaveClass("table--folds");
    expect(screen.getByText("Publish")).toBeInTheDocument();
    const zone = screen.getByRole("combobox", { name: /Site time zone/ });
    await userEvent.clear(zone);
    await userEvent.type(zone, "UTC");
    await userEvent.click(screen.getByRole("button", { name: "Save time zone" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/scheduled/settings", method: "put", data: { time_zone: "UTC" } });
  });

  it("leads whoever may open the site settings to the zone there", () => {
    renderPage(Scheduled, { items: [], time_zone: "UTC", can_administer: true, settings_url: "/admin/config#time-zone", preview_links: { max_days: 30, limit: 90 } });
    expect(screen.getByRole("link", { name: "Change the site's time zone" })).toHaveAttribute("href", "/admin/config#time-zone");
    expect(screen.queryByRole("button", { name: "Save time zone" })).toBeNull();
  });

  it("shows an empty state, and no zone form without the permission", () => {
    renderPage(Scheduled, { items: [], time_zone: "UTC", can_administer: false, settings_url: null, preview_links: { max_days: 30, limit: 90 } });
    expect(screen.getByText("Nothing is scheduled.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Save time zone" })).toBeNull();
  });
});
