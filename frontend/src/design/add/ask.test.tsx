/** Kinds that ask for something first, choosing files and names, and lists inside a part. */
import { act, fireEvent, screen, waitFor, within, type BoundFunctions, type queries } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import DesignEdit from "../../pages/Admin/Design/Edit";
import { loadCanvas, type TestCanvas } from "../../test/canvas";
import { BAKERY, designProps } from "../../test/design";
import { renderPage } from "../../test/harness";
import { adminPage, FILES, OLDER, PICTURES, UPLOAD } from "../../test/library";
import type { DesignedComposition, DesignedPart } from "../../types/design";
import { outsideAddress, outsideOf } from "../inspector/video";
import { placeOfFix } from "../problems/fix";

const drafts: DesignedComposition[] = [];
let refused = false;
const headers: (HeadersInit | undefined)[] = [];
beforeEach(() => {
  drafts.length = 0;
  headers.length = 0;
  refused = false;
  vi.stubGlobal("fetch", vi.fn((url: string, init: RequestInit) => {
    const page = adminPage(url);
    if (page !== null) {
      headers.push(init.headers);
      return Promise.resolve(refused ? new Response("", { status: 403 }) : page);
    }
    drafts.push((JSON.parse(init.body as string) as { value: DesignedComposition }).value);
    return Promise.resolve(new Response(JSON.stringify({ saved_at: "2026-12-21T10:00:00Z", conflict: false }), { headers: { "content-type": "application/json" } }));
  }));
});

const open = (value: DesignedComposition = { parts: [] }): TestCanvas => {
  renderPage(DesignEdit, designProps(value));
  return loadCanvas();
};
const select = (canvas: TestCanvas, id: string) => {
  fireEvent.pointerDown(canvas.part(id), { pointerId: 1, button: 0 });
  fireEvent.click(canvas.part(id));
  fireEvent.click(within(screen.getByRole("region", { name: "Settings of the selected part" })).getByRole("tab", { name: "Content" }));
};
const settings = () => within(screen.getByRole("region", { name: "Settings of the selected part" }));
const stored = async (): Promise<DesignedPart[]> => {
  drafts.length = 0;
  fireEvent.keyDown(document.body, { key: "s", ctrlKey: true });
  await waitFor(() => { expect(drafts).toHaveLength(1); });
  return drafts[0]!.parts;
};
const user = userEvent.setup();
type Scope = BoundFunctions<typeof queries>;
const type = async (scope: Scope, name: string | RegExp, text: string) => {
  const field = scope.getByRole("textbox", { name });
  await user.clear(field);
  await user.type(field, text);
};
/** Choose a file of the library for the field called `name`. */
const pick = async (scope: Scope, name: string, file: string | RegExp) => {
  await user.click(within(scope.getByRole("group", { name })).getByRole("button", { name: "Choose a file" }));
  await user.click(await screen.findByRole("button", { name: file }));
};

describe("a part that needs something first", () => {
  const ASKED: [string, string, (dialog: Scope) => Promise<void>, object][] = [
    ["File", "File", async (dialog) => { await pick(dialog, "File", "prices.pdf"); }, { kind: "file", file: FILES[5]!.id }],
    ["Embedded item", "Item shown", async (dialog) => { await user.type(dialog.getByRole("searchbox"), "open"); await user.click(await dialog.findByRole("button", { name: "Opening hours" })); }, { kind: "embed", entity_type: "content", item: "0190a000-0000-7000-8000-000000000009" }],
    ["Icon", "", async (dialog) => { await user.click(dialog.getByRole("button", { name: "Icon: Star" })); await user.click(dialog.getByRole("button", { name: "Clock" })); }, { kind: "icon", icon: { name: "clock" } }],
    ["Video", "Video, Title", async (dialog) => { await pick(dialog, "A file of this site", "baking.mp4"); await type(dialog, "Title", "Baking"); }, { kind: "video", source: { file: FILES[2]!.id }, title: "Baking" }],
    ["Sound", "Sound, Title", async (dialog) => { await pick(dialog, "Sound", "bell.mp3"); await type(dialog, "Title", "Bell"); }, { kind: "audio", file: FILES[3]!.id, title: "Bell" }],
    ["Gallery", "Pictures", async (dialog) => {
      await user.click(dialog.getByRole("button", { name: "Add pictures" }));
      const library = within(screen.getByRole("dialog", { name: "Add pictures" }));
      await user.click(await library.findByRole("button", { name: "oven.jpg" }));
      await user.click(library.getByRole("button", { name: "bread.jpg" }));
      await user.click(library.getByRole("button", { name: /^Add the chosen/ }));
      const [first, second] = dialog.getAllByRole("textbox", { name: "What it shows" });
      await user.type(first!, "The oven");
      await user.type(second!, "A loaf");
    }, { kind: "gallery", items: [{ file: PICTURES[1], alt: "The oven" }, { file: PICTURES[0], alt: "A loaf" }] }],
    ["Picture comparison", "First picture, Second picture", async (dialog) => {
      for (const [name, file, alt] of [["First picture", "bread.jpg", "Dough"], ["Second picture", "oven.jpg", "Bread"]] as const) {
        await pick(within(dialog.getByRole("group", { name })), "Picture", file);
        await type(within(dialog.getByRole("group", { name })), "What it shows", alt);
      }
    }, { kind: "compare", before: { file: PICTURES[0], alt: "Dough", label: "Before" }, after: { file: PICTURES[1], alt: "Bread", label: "After" } }],
    ["Map", "Places", async (dialog) => { await type(dialog, "Name of the place", "Bakery"); await type(dialog, "Latitude", "52,37021"); await type(dialog, "Longitude", "-4.8952"); }, { kind: "map", places: [{ name: "Bakery", latitude: 52_370_210, longitude: -4_895_200 }] }],
    ["Listing", "Listing", async (dialog) => { await user.selectOptions(await dialog.findByRole("combobox", { name: "Listing" }), "Events"); }, { kind: "listing", listing: "events" }],
    ["Menu", "Menu", async (dialog) => { await user.selectOptions(await dialog.findByRole("combobox", { name: "Menu" }), "Main menu"); }, { kind: "menu", menu: "main" }],
    ["Terms", "Set of terms", async (dialog) => { await user.selectOptions(await dialog.findByRole("combobox", { name: "Set of terms" }), "Tags"); }, { kind: "terms", vocabulary: "tags" }],
    ["Field of the item", "Field shown", async (dialog) => { await user.selectOptions(await dialog.findByRole("combobox", { name: "Field shown" }), "Price"); }, { kind: "item", field: "price" }],
  ];
  it.each(ASKED)("%s", async (name, missing, answer, part) => {
    open();
    await user.click(within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name }));
    const dialog = within(screen.getByRole("dialog", { name: `New: ${name}` }));
    if (missing !== "") {
      await user.click(dialog.getByRole("button", { name: "Add to the page" }));
      expect(dialog.getByRole("alert")).toHaveTextContent(`Still needed: ${missing}`);
    }
    await answer(dialog);
    await user.click(dialog.getByRole("button", { name: "Add to the page" }));
    expect(screen.queryByRole("dialog", { name: `New: ${name}` })).toBeNull();
    expect(await stored()).toMatchObject([part]);
  });

  it("leaves the page alone when it is given up", async () => {
    const canvas = open();
    await user.click(within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name: "Map" }));
    await user.click(within(screen.getByRole("dialog", { name: "New: Map" })).getByRole("button", { name: "Cancel" }));
    expect(canvas.ids()).toEqual([]);
  });
});

describe("the media library", () => {
  const files = () => [...document.querySelectorAll(".design-files button")].map((one) => one.textContent);
  it("shows what fits, reads on until enough does, and asks as the admin does", async () => {
    const canvas = open(BAKERY);
    select(canvas, "pic");
    await user.click(settings().getByRole("button", { name: "Choose another" }));
    expect(await screen.findByRole("button", { name: "old.jpg" })).toBeInTheDocument();
    expect(files()).toEqual(["bread.jpg", "oven.jpg", "old.jpg"]);
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
    expect(headers[0]).toMatchObject({ "X-Inertia": "true", "X-Inertia-Partial-Component": "Admin/Media/Index", "X-Inertia-Partial-Data": "files" });
    await user.click(screen.getByRole("button", { name: "old.jpg" }));
    expect((await stored())[3]).toMatchObject({ file: OLDER.id, alt: "A loaf" });
  });

  it("says so to who may not see it, and still takes a file from this computer", async () => {
    refused = true;
    const answers = [{ status: 201, body: { file: FILES[5] } }, { status: 201, body: { file: FILES[1] } }];
    vi.stubGlobal("XMLHttpRequest", class {
      upload = {};
      status = 0;
      responseText = "";
      onload: (() => void) | null = null;
      open = vi.fn();
      setRequestHeader = vi.fn();
      send = () => {
        const { status, body } = answers.shift()!;
        this.status = status;
        this.responseText = JSON.stringify(body);
        this.onload?.();
      };
    });
    const canvas = open(BAKERY);
    select(canvas, "pic");
    await user.click(settings().getByRole("button", { name: "Choose another" }));
    expect(await screen.findByText("You may not see the media library.")).toBeInTheDocument();
    const bring = () => { fireEvent.change(screen.getByLabelText("Bring in from this computer"), { target: { files: [new File(["x"], "x")] } }); };
    bring();
    expect(await screen.findByText("prices.pdf is not a picture that can be shown.")).toHaveAttribute("role", "alert");
    bring();
    await waitFor(() => { expect(screen.queryByLabelText("Bring in from this computer")).toBeNull(); });
    expect((await stored())[3]).toMatchObject({ file: PICTURES[1] });
  });

  it("says before anything is chosen that the site takes no films or sounds, and where that is changed", async () => {
    const types = UPLOAD.types;
    UPLOAD.types = ["image/jpeg", "application/pdf"];
    try {
      open();
      for (const [kind, field, says] of [["Video", "A file of this site", /does not accept films yet.*allowed_types.*\[media\.upload\]/], ["Sound", "Sound", /does not accept sounds yet.*allowed_types.*\[media\.upload\]/]] as const) {
        await user.click(within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name: kind }));
        await user.click(within(screen.getByRole("group", { name: field })).getByRole("button", { name: "Choose a file" }));
        const said = await screen.findByText(says);
        const input = screen.getByLabelText("Bring in from this computer");
        expect(input).toBeDisabled();
        expect(input).toHaveAttribute("aria-describedby", said.id);
        // What the library already has can still be chosen.
        await user.click(await screen.findByRole("button", { name: kind === "Video" ? "baking.mp4" : "bell.mp3" }));
        await user.click(screen.getByRole("button", { name: "Cancel" }));
      }
      // Pictures are not asked about.
      await user.click(within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name: "Picture" }));
      await user.click(screen.getByRole("button", { name: "Choose from the media library" }));
      expect(await screen.findByRole("button", { name: "bread.jpg" })).toBeInTheDocument();
      expect(screen.getByLabelText("Bring in from this computer")).toBeEnabled();
    } finally {
      UPLOAD.types = types;
    }
  });

  it("is there for a new picture too, and for one behind a part", async () => {
    const canvas = open(BAKERY);
    await user.click(within(screen.getByRole("list", { name: "Parts to add" })).getByRole("button", { name: "Picture" }));
    const dialog = within(screen.getByRole("dialog", { name: "Add a picture" }));
    await user.click(dialog.getByRole("button", { name: "Choose from the media library" }));
    await user.click(await screen.findByRole("button", { name: "oven.jpg" }));
    expect(dialog.getByText("oven.jpg")).toBeInTheDocument();
    await user.type(dialog.getByRole("textbox"), "The oven");
    await user.click(dialog.getByRole("button", { name: /^Add/ }));
    await waitFor(() => { expect(canvas.ids()).toHaveLength(13); });
    expect(JSON.stringify(await stored())).toContain(`"file":"${PICTURES[1]}","alt":"The oven"`);
  });

  it("says when it cannot be read or holds nothing that fits, and is closed without a choice", async () => {
    const answers = [new Response("{", { status: 200 }), new Response("", { status: 409 }), new Response(JSON.stringify({ component: "Auth/Login", props: {} })), new Response(JSON.stringify({ component: "Admin/Media/Index", props: { files: { items: [FILES[5]], total: 1, limit: 50, offset: 0 } } }))];
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answers.shift())));
    const canvas = open(BAKERY);
    select(canvas, "pic");
    for (const said of [/could not be read/, /could not be read/, /could not be read/, /Nothing that fits/]) {
      await user.click(settings().getByRole("button", { name: "Choose another" }));
      expect(await screen.findByText(said)).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Cancel" }));
    }
    expect(screen.queryByLabelText("Bring in from this computer")).toBeNull();
  });

  it("goes on when asked, and a file for captions can be taken away again", async () => {
    const page = (n: number) => new Response(JSON.stringify({ component: "Admin/Media/Index", props: { files: { items: [{ ...FILES[4], id: `file-${n}`, filename: `words-${n}.vtt` }], total: 6, limit: 1, offset: n } } }));
    vi.stubGlobal("fetch", vi.fn((url: string) => Promise.resolve(url.startsWith("/admin/media") ? page(Number(new URL(url, "http://localhost").searchParams.get("offset"))) : new Response("{}"))));
    const canvas = open({ parts: [{ kind: "video", id: "v", title: "x", source: { file: FILES[2]!.id } }] });
    select(canvas, "v");
    await user.click(within(settings().getByRole("group", { name: "Captions" })).getByRole("button", { name: "Choose a file" }));
    await user.click(await screen.findByRole("button", { name: "Show more" }));
    await user.click(await screen.findByRole("button", { name: "words-5.vtt" }));
    expect(settings().getByRole("link", { name: "words-5.vtt" })).toHaveAttribute("href", "/files/file-5");
    await user.click(settings().getByRole("button", { name: "Remove Captions" }));
    expect(settings().queryByRole("link", { name: "words-5.vtt" })).toBeNull();
  });

  it("a name is typed where the list may not be seen, or is not the page asked for", async () => {
    refused = true;
    const canvas = open({ parts: [{ kind: "menu", id: "m", menu: "main" }] });
    select(canvas, "m");
    const field = await settings().findByRole("textbox", { name: "Menu" });
    expect(field).toHaveAccessibleDescription(/Type the name it has in the admin/);
    fireEvent.change(field, { target: { value: "footer" } });
    expect(await stored()).toMatchObject([{ menu: "footer" }]);
  });
});

describe("lists inside a part", () => {
  const button = (name: string | RegExp) => settings().getByRole("button", { name });
  it("columns come and go, and none with parts in it is taken away", async () => {
    const canvas = open(BAKERY);
    select(canvas, "cols");
    await user.click(button("Add a column"));
    expect(button("Add a column")).toBeDisabled();
    await user.click(button("Remove Column 1"));
    expect(screen.getByTestId("design-said")).toHaveTextContent("It still holds parts");
    // The empty one in the middle: what is in the others stays with them.
    await user.click(button("Move Column 3 up"));
    await user.click(button("Remove Column 2"));
    expect((await stored())[1]).toMatchObject({ columns: [{ parts: [{ id: "left" }] }, { parts: [{ id: "right" }] }] });
    expect(button("Remove Column 1")).toBeDisabled();
    await user.click(screen.getByRole("button", { name: /^Undo:/ }));
    expect((await stored())[1]).toMatchObject({ columns: [{}, { parts: [] }, { parts: [{ id: "right" }] }] });
  });

  it("pictures of a gallery are put in order, given a caption, and taken away", async () => {
    const canvas = open({ parts: [{ kind: "gallery", id: "g", items: [{ id: "a", file: PICTURES[0], alt: "One" }, { id: "b", file: PICTURES[1], alt: "Two", caption: [{ text: "x", marks: ["strong"] }] }] }] });
    select(canvas, "g");
    // A caption with marks is not offered to be flattened.
    expect(settings().getAllByRole("textbox", { name: "Caption" })).toHaveLength(1);
    fireEvent.change(settings().getByRole("textbox", { name: "Caption" }), { target: { value: "Rye" } });
    await user.click(button("Move One down"));
    await waitFor(() => { expect(button("Move One up")).toHaveFocus(); });
    expect(await stored()).toMatchObject([{ items: [{ id: "b" }, { id: "a", caption: [{ text: "Rye" }] }] }]);
    await user.click(button("Remove Two"));
    expect(button("Remove One")).toBeDisabled();
    expect(await stored()).toMatchObject([{ items: [{ id: "a" }] }]);
  });

  it("tabs, their icons, rows of a chart and places", async () => {
    const canvas = open({ parts: [
      { kind: "tabs", id: "s", label: "Bread", items: [{ id: "s1", title: "One", parts: [] }] },
      { kind: "chart", id: "c", form: "pie", title: "Sold", rows: [{ label: "Rye", value: 1000, colour: { token: "accent" } }] },
      { kind: "map", id: "m", zoom: 3, places: [{ name: "Here", latitude: 1, longitude: 1, text: "x" }] },
    ] });
    select(canvas, "s");
    await user.click(button("Add another"));
    await user.click(button("Move One down"));
    await user.click(button("Icon of One: No icon"));
    await user.click(button("Heart"));
    select(canvas, "c");
    await user.click(button("Add a row"));
    fireEvent.change(settings().getByRole("spinbutton", { name: "Value of Rye" }), { target: { value: "2.5" } });
    select(canvas, "m");
    await user.click(button("Add a place"));
    const latitude = settings().getAllByRole("textbox", { name: "Latitude" })[0]!;
    fireEvent.change(latitude, { target: { value: "91" } });
    expect(latitude).toHaveAttribute("aria-invalid", "true");
    await user.clear(settings().getAllByRole("textbox", { name: "Text beside it" })[0]!);
    const [tabs, chart, map] = await stored();
    expect(tabs).toMatchObject({ items: [{ title: "Title 2" }, { id: "s1", icon: { name: "heart" } }] });
    expect(chart).toMatchObject({ rows: [{ value: 2500 }, { value: 10_000 }] });
    expect(map).toMatchObject({ places: [{ name: "Here", latitude: 1, longitude: 1 }, {}] });
    expect(map).not.toHaveProperty("places.0.text");
  });

  it("a video of another site, a countdown, and links to items and files", async () => {
    const canvas = open({ parts: [
      { kind: "video", id: "v", title: "x", source: { file: FILES[2]!.id }, plays_itself: true },
      { kind: "countdown", id: "c", until: "2030-01-01T00:00:00Z", units: ["days"], then: { hide: true } },
      { kind: "button", id: "b", text: "Go", icon: { name: "star" } },
    ] });
    select(canvas, "v");
    fireEvent.change(settings().getByRole("combobox", { name: "Where the video is" }), { target: { value: "outside" } });
    const address = settings().getByRole("textbox", { name: "Address of the video" });
    fireEvent.change(address, { target: { value: "https://example.org/film" } });
    expect(address).toHaveAttribute("aria-invalid", "true");
    fireEvent.change(address, { target: { value: "https://youtu.be/dQw4w9WgXcQ?t=3" } });
    fireEvent.blur(address);
    expect(address).toHaveValue("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
    expect(settings().queryByRole("checkbox", { name: /^Starts by itself/ })).toBeNull();
    select(canvas, "c");
    expect(settings().getByRole("checkbox", { name: "Days" })).toBeDisabled();
    await user.click(settings().getByRole("checkbox", { name: "Hours" }));
    fireEvent.change(settings().getByRole("combobox", { name: "Afterwards" }), { target: { value: "text" } });
    fireEvent.change(settings().getByRole("textbox", { name: "Text afterwards" }), { target: { value: "Open!" } });
    select(canvas, "b");
    await user.click(button("Icon: Star"));
    await user.click(button("No icon"));
    fireEvent.change(settings().getByRole("combobox", { name: "Leads to" }), { target: { value: "item" } });
    await user.type(settings().getByRole("searchbox"), "open");
    await user.click(await settings().findByRole("button", { name: "Opening hours" }));
    const [video, countdown, link] = await stored();
    expect(video).toEqual({ kind: "video", id: "v", title: "x", source: { outside: "youtube", code: "dQw4w9WgXcQ" } });
    expect(countdown).toMatchObject({ units: ["days", "hours"], then: { text: [{ text: "Open!" }] } });
    expect(link).toEqual({ kind: "button", id: "b", text: "Go", link: { item: { entity_type: "content", id: "0190a000-0000-7000-8000-000000000009" } } });
    fireEvent.change(settings().getByRole("combobox", { name: "Leads to" }), { target: { value: "file" } });
    await pick(settings(), "File", "prices.pdf");
    expect((await stored())[2]).toMatchObject({ link: { file: FILES[5]!.id } });
  });

  it("knows videos by the addresses their sites give", () => {
    const code = "dQw4w9WgXcQ";
    for (const address of [`https://www.youtube.com/watch?v=${code}&t=1`, `https://m.youtube.com/shorts/${code}`, `https://www.youtube-nocookie.com/embed/${code}`]) {
      expect(outsideOf(address), address).toEqual({ outside: "youtube", code });
    }
    for (const address of ["https://vimeo.com/76979871", "https://player.vimeo.com/video/76979871", "https://www.dailymotion.com/video/x8abc", "https://www.dailymotion.com/embed/video/x8abc", "https://dai.ly/x8abc"]) {
      const found = outsideOf(address)!;
      expect(outsideOf(outsideAddress(found)), address).toEqual(found);
    }
    expect(["youtube", "javascript:alert(1)", "https://youtube.com.evil.example/watch?v=a", "https://vimeo.com/about", "https://youtu.be/a%22b"].map(outsideOf)).toEqual([null, null, null, null, null]);
  });
});

describe("several parts", () => {
  const property = (name: string) => within(document.querySelector<HTMLElement>(`[data-region="right"] [data-property="${name}"]`)!);
  const from = (name: string) => document.querySelector(`[data-region="right"] [data-property="${name}"] .design-property__from`)!.textContent;
  const both = (canvas: TestCanvas) => {
    fireEvent.pointerDown(canvas.part("h1"), { pointerId: 1, button: 0 });
    fireEvent.click(canvas.part("h1"));
    act(() => { fireEvent.click(canvas.part("p1"), { shiftKey: true }); });
  };

  it("get one look in one step, say where they differ, and are put back together", async () => {
    const canvas = open({ ...BAKERY, design: { version: 1, parts: { h1: { styles: { self: { base: { opacity: 500, text_align: "end" } } } } } } });
    both(canvas);
    expect(settings().getByRole("heading", { name: "2 parts", level: 2 })).toBeInTheDocument();
    expect(from("text_align")).toBe("Value: Not the same for all");
    const size = property("font_size").getByRole("slider");
    fireEvent.pointerDown(size);
    for (const value of ["20", "30", "40"]) {
      fireEvent.change(size, { target: { value } });
    }
    fireEvent.pointerUp(size);
    expect(from("font_size")).toBe("Set for Wide screen");
    expect(canvas.rules()).toMatch(/l-self-h1\{font-size:40px[^]*l-self-p1\{font-size:40px/);
    await user.click(property("text_align").getByRole("button", { name: "Put Alignment back" }));
    expect(from("text_align")).toBe("Value: Theme");
    await user.click(screen.getByRole("button", { name: /^Undo:/ }));
    expect(from("text_align")).toBe("Value: Not the same for all");
    // The whole drag, for both.
    await user.click(screen.getByRole("button", { name: "Undo: look of several parts" }));
    expect(from("font_size")).toBe("Value: Theme");
  });

  it("are put in a box together, and out again by one undo", async () => {
    const canvas = open(BAKERY);
    const before = canvas.ids();
    both(canvas);
    await user.click(settings().getByRole("button", { name: "Wrap in a box" }));
    const [hero] = await stored();
    expect(hero).toMatchObject({ parts: [{ kind: "box", parts: [{ id: "h1" }, { id: "p1" }] }, { id: "b1" }] });
    expect(settings().getByRole("heading", { name: "Box", level: 2 })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Undo: put in a box" }));
    expect(canvas.ids()).toEqual(before);
  });
});

it("a problem leads to the field that puts it right, if there is one", () => {
  const button: DesignedPart = { kind: "button", id: "b", text: "" };
  const words: DesignedPart = { kind: "paragraph", id: "p", text: [] };
  const at = (rule: Parameters<typeof placeOfFix>[0]["rule"], part: DesignedPart) => placeOfFix({ rule, part: part.id }, part);
  expect(at("link_wordless", button)).toEqual({ tab: "content", field: "text" });
  expect([at("link_wordless", words), at("link_nowhere", words), at("link_anchor", words), at("empty_words", words)]).toEqual([null, null, null, null]);
  // The link of the part itself is put right in its field, when that is the one that leads nowhere.
  const leading: DesignedPart = { ...button, link: { anchor: "prices" } };
  expect(placeOfFix({ rule: "link_anchor", part: "b", args: { name: "prices" } }, leading)).toEqual({ tab: "content", field: "link" });
  expect(placeOfFix({ rule: "link_anchor", part: "b", args: { name: "other" } }, leading)).toBeNull();
  expect(at("link_anchor", button)).toBeNull();
  expect(at("picture_words", { kind: "gallery", id: "g", items: [] })).toEqual({ tab: "content", field: "items" });
  expect((["icon_link", "table_head", "captions", "heading_main"] as const).map((rule) => at(rule, words)?.field)).toEqual(["alt", "header", "captions", "level"]);
  expect((["anchor_twice", "hidden_device", "look_refused"] as const).map((rule) => at(rule, words))).toEqual([{ tab: "more", field: "anchor" }, { tab: "more", field: "hide_on" }, { tab: "more", field: "look" }]);
  expect(at("contrast", words)).toEqual({ tab: "style", field: "text_colour" });
});
