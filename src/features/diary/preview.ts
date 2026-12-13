import type { Row } from "../../lib/api";
import { richPlain } from "../../lib/rich";
import { entryStars, entryTexts } from "./template";

// How a diary entry reads in lists. An entry stores its text in `values_json`
// (see ./template); `mood` holds its stars in its own column.

/**
 * A diary entry as one line: its text with line breaks turned into " · "
 * ("" when there is none). The text is editor blocks (JSON, see lib/rich), so
 * it goes through richPlain to show the words, not the JSON.
 * Used by: features/diary/Diary (lists, week view), features/home/widgets (diary widget).
 */
export function diaryPreview(r: Row) {
  return entryTexts(r)
    .flatMap((x) => richPlain(x).split("\n"))
    .map((x) => x.trim())
    .filter(Boolean)
    .join(" · ");
}

/**
 * The mood rating as stars ("★★★"), or "" when not rated. Read like the
 * editor reads it (entryStars: a whole number 1-5 only): an older app can
 * leave anything in the column (-1, 7, 1e10 from a number field turned into
 * stars), and "★".repeat of a negative or huge count throws.
 * Used by: features/diary/Diary, features/home/widgets (diary widget).
 */
export const moodStars = (r?: Row) => {
  const n = entryStars(r);
  return n ? "★".repeat(n) : "";
};
