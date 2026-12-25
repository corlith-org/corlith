/** What a file may be used for, where it is shown from, and bringing in a new one. */
import type { Translate } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { uploadFile, uploadMessage } from "../../lib/upload";
import type { FileView, UploadRules } from "../../types/contract";
import { remember } from "./pages";

/** The page is not sent the site's upload rules; the server holds to them and says why not. */
export const RULES: UploadRules = { allowed: true, max_bytes: Number.MAX_SAFE_INTEGER, types: [], extensions: [], url: "/admin/media" };

export type FileUse = "image" | "video" | "audio" | "captions" | "any";

/** For the browser's own chooser, and what to say of a file that is something else. */
export const USES: Record<FileUse, { accept: string | undefined; wrong: string }> = {
  image: { accept: "image/*", wrong: messageId("admin-design-not-a-picture") },
  video: { accept: "video/*", wrong: messageId("admin-design-not-a-video") },
  audio: { accept: "audio/*", wrong: messageId("admin-design-not-a-sound") },
  captions: { accept: ".vtt,text/vtt", wrong: messageId("admin-design-not-captions") },
  any: { accept: undefined, wrong: messageId("admin-design-not-a-picture") },
};

/** The types a use needs one of, and what is said where the site takes none of them. */
const NEEDS: Partial<Record<FileUse, { types: string; none: string }>> = {
  video: { types: "video/", none: messageId("admin-design-no-films") },
  audio: { types: "audio/", none: messageId("admin-design-no-sounds") },
  captions: { types: "text/vtt", none: messageId("admin-design-no-captions") },
};

/** Why no file for `use` can be brought in here, whoever tries: the message's id, or `null`. */
export function refusal(use: FileUse, rules: Pick<UploadRules, "types">): string | null {
  const needs = NEEDS[use];
  return needs === undefined || rules.types.some((type) => type.startsWith(needs.types)) ? null : needs.none;
}

export function serves(file: FileView, use: FileUse): boolean {
  switch (use) {
    case "image":
      return file.image;
    case "video":
    case "audio":
      return file.mime.startsWith(`${use}/`);
    case "captions":
      return file.mime === "text/vtt";
    case "any":
      return true;
  }
}

/** Where a file of the site is shown from. */
export const fileUrl = (id: string) => `/files/${encodeURIComponent(id)}`;
/** A small form of a picture, where the site has one. */
export const smallUrl = (file: FileView) => Object.values(file.renditions)[0] ?? file.url;

/** The new file, or why there is none. */
export async function bringIn(file: File, use: FileUse, t: Translate): Promise<{ file: FileView } | { problem: string }> {
  try {
    const stored = await uploadFile(RULES, file);
    remember([stored]);
    return serves(stored, use) ? { file: stored } : { problem: t(USES[use].wrong, { name: stored.filename }) };
  } catch (failure) {
    return { problem: uploadMessage(failure) };
  }
}
