import type { Row } from "../../lib/api";

/**
 * A diary entry as one line: every filled text field, in template order.
 * Used by: features/diary/Diary (lists, week view), features/home/widgets (diary widget).
 */
export function diaryPreview(r: Row) {
  try {
    return Object.values(JSON.parse(r.values_json)).filter((x) => typeof x === "string" && x).join(" · ");
  } catch {
    return "";
  }
}

/** The mood rating as stars ("★★★"), or "" when not rated. */
export const moodStars = (r?: Row) => (r?.mood ? "★".repeat(r.mood) : "");
