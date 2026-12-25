/** What the pages of the site are made of (`crates/corlith-kernel/src/design/survey.rs`), asked for when somebody wants to know: it looks at every page. */
import { getJson } from "../../lib/stream";

export const SURVEY_URL = "/admin/design/survey";

export interface SurveyPlace {
  entity_type: string;
  id: string;
  title: string;
  language: string;
  field: string;
}

export type Wrong = "unreadable" | "newer" | "not_compiled" | "file_missing" | "piece_missing" | "item_missing";

export interface Survey {
  pages: number;
  kinds: Record<string, { parts: number; pages: number; places: SurveyPlace[] }>;
  broken: number;
  problems: { place: SurveyPlace; wrong: Wrong[] }[];
}

export const surveySite = async (): Promise<Survey> => (await getJson(SURVEY_URL)) as Survey;
