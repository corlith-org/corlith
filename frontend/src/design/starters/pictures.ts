/** The drawings that come with the starters: shown from the editor's own files, and brought into the site's library when they are used. */
import type { Translate } from "../../hooks/useMessages";
import type { FileView } from "../../types/contract";
import { bringIn } from "../library/files";
import { knownFile } from "../library/pages";
import type { PictureName, Pictures } from "./make";
import hills from "./pictures/hills.webp?url";
import leaves from "./pictures/leaves.webp?url";
import lights from "./pictures/lights.webp?url";
import personOne from "./pictures/person-one.webp?url";
import personThree from "./pictures/person-three.webp?url";
import personTwo from "./pictures/person-two.webp?url";
import stones from "./pictures/stones.webp?url";
import street from "./pictures/street.webp?url";
import table from "./pictures/table.webp?url";

const DRAWINGS: Record<PictureName, { url: string; size: readonly [number, number] }> = {
  hills: { url: hills, size: [1600, 900] },
  table: { url: table, size: [1200, 900] },
  street: { url: street, size: [1200, 900] },
  leaves: { url: leaves, size: [1200, 900] },
  lights: { url: lights, size: [1600, 1000] },
  stones: { url: stones, size: [1200, 1200] },
  "person-one": { url: personOne, size: [900, 900] },
  "person-two": { url: personTwo, size: [900, 900] },
  "person-three": { url: personThree, size: [900, 900] },
};
const NAMES = Object.keys(DRAWINGS) as PictureName[];

/** How the drawings are called in the library, which is how they are known again. */
export const EXAMPLE_PREFIX = "corlith-example-";
export const isExamplePicture = (file: string): boolean => knownFile(file)?.filename.startsWith(EXAMPLE_PREFIX) === true;

const previewId = (name: PictureName) => `example-${name}`;
/** For looking at a starter before it is used: nothing is brought in for that. */
export const PREVIEWED: Pictures = Object.fromEntries(NAMES.map((name) => [name, previewId(name)]));
export const PREVIEW_FILES: Readonly<Record<string, FileView>> = Object.fromEntries(
  NAMES.map((name) => {
    const { url, size: [width, height] } = DRAWINGS[name];
    return [previewId(name), { id: previewId(name), filename: `${name}.webp`, mime: "image/webp", size: 0, width, height, visibility: "public", image: true, url, renditions: {}, created_at: "" } satisfies FileView];
  }),
);

/**
 * `names` in the site's library. The library keeps one file of the same content for each person, so
 * using a drawing again adds none. One that is refused is left out, and `problem` says why.
 */
export async function broughtIn(names: readonly PictureName[], t: Translate): Promise<{ pictures: Pictures; problem: string | null }> {
  const pictures: Partial<Record<PictureName, string>> = {};
  let problem: string | null = null;
  for (const name of names) {
    let answer: Awaited<ReturnType<typeof bringIn>>;
    try {
      const response = await fetch(DRAWINGS[name].url);
      answer = response.ok ? await bringIn(new File([await response.blob()], `${EXAMPLE_PREFIX}${name}.webp`, { type: "image/webp" }), "image", t) : { problem: t("admin-media-upload-failed") };
    } catch {
      answer = { problem: t("admin-media-upload-failed") };
    }
    if ("problem" in answer) {
      problem ??= answer.problem;
    } else {
      pictures[name] = answer.file.id;
    }
  }
  return { pictures, problem };
}
