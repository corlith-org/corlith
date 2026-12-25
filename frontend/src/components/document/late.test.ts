import { afterEach, expect, it, vi } from "vitest";
import { icons } from "../parts/basic/chunk";
import { compare, countdown, floating, prepareDocuments, slides } from "./late";

const chunks = { slides, compare, countdown, floating, icons };

afterEach(() => {
  vi.restoreAllMocks();
});

it("a page fetches only what its documents have in them", async () => {
  const asked: string[] = [];
  for (const [name, one] of Object.entries(chunks)) {
    vi.spyOn(one, "load").mockImplementation(() => {
      asked.push(name);
      return Promise.resolve(undefined as never);
    });
  }
  const askedFor = async (...body: object[]) => {
    asked.length = 0;
    await prepareDocuments(JSON.stringify({ document: { body } }));
    return asked.sort();
  };
  expect(await askedFor({ type: "text", text: 'We write "type":"slides" in a text' }, { type: "gallery", images: [], viewer: true })).toEqual([]);
  expect(await askedFor({ type: "section", children: [{ type: "slides", label: "Views", slides: [] }] })).toEqual(["icons", "slides"]);
  expect(await askedFor({ type: "compare" })).toEqual(["compare"]);
  expect(await askedFor({ type: "countdown" }, { type: "floating" })).toEqual(["countdown", "floating", "icons"]);
});
