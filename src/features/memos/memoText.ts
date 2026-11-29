import { db, Row } from "../../lib/api";
import { richFirstLine, richPlain } from "../../lib/rich";

// How a memo reads as plain text in lists and widgets (the body is rich text).

/**
 * How a memo is shown in lists: its title, or (untitled) the first line of
 * its text, and the text under that.
 * Used by: features/memos/Memos (memo cards), features/home/widgets (memo widget).
 */
export const memoTitle = (m: Row) => m.title || richFirstLine(m.body) || "제목 없음";

/**
 * The memo's text without the line already shown as its title.
 * Used by: features/memos/Memos, features/home/widgets (memo widget).
 */
export function memoPreview(m: Row) {
  const text = richPlain(m.body);
  return m.title ? text : text.split("\n").filter((l) => l.trim()).slice(1).join("\n");
}

/**
 * Saves `text` as a new untitled memo (its first line then reads as the title).
 * Used by: features/memos/Memos (quick add), features/home/widgets (빠른 메모).
 */
export const addTextMemo = (text: string) => db.upsert("memos", { title: "", body: text });
