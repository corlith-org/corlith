/** Where in the settings a problem is put right; `null` when it is on the page itself. */
import type { DesignedPart } from "../../types/design";
import type { SettingsPlace } from "../move/actions";
import { isBlank, type Problem } from "./rules";

/** The field with the words of the picture the problem is about. */
function wordsField({ args }: Problem, part: DesignedPart): string {
  if (part.kind === "compare") {
    const { alt } = part.before;
    return (args === undefined ? isBlank(alt) : alt.trim() === args.words) ? "before" : "after";
  }
  return part.kind === "gallery" ? "items" : "alt";
}

export function placeOfFix(problem: Problem, part: DesignedPart): SettingsPlace | null {
  const { rule, args } = problem;
  switch (rule) {
    case "picture_words":
    case "picture_name":
      return { tab: "content", field: wordsField(problem, part) };
    case "icon_link":
      return { tab: "content", field: "alt" };
    case "contrast":
    case "contrast_unknown":
      return { tab: "style", field: "text_colour" };
    case "heading_skipped":
    case "heading_first":
    case "heading_main":
      return { tab: "content", field: "level" };
    case "link_nowhere":
      return part.kind === "button" ? { tab: "content", field: "link" } : null;
    case "link_wordless":
      return part.kind === "button" ? { tab: "content", field: "text" } : null;
    case "link_anchor":
      // It may be the link of the whole part or one in its words, which are put right on the page.
      return "link" in part && part.link !== undefined && "anchor" in part.link && part.link.anchor === args?.name ? { tab: "content", field: "link" } : null;
    case "table_head":
      return { tab: "content", field: "header" };
    case "captions":
      return { tab: "content", field: "captions" };
    case "small_gone":
      return { tab: "content", field: "small" };
    case "loads_first":
      return { tab: "more", field: "loads" };
    case "film_picture":
      return { tab: "style", field: "background" };
    case "anchor_twice":
      return { tab: "more", field: "anchor" };
    case "hidden_device":
    case "hidden_everywhere":
      return { tab: "more", field: "hide_on" };
    case "look_refused":
      return { tab: "more", field: "look" };
    default:
      return null;
  }
}
