import { db, Row } from "../../lib/api";
import { richFirstLine, richPlain } from "../../lib/rich";
import type { ScheduleGuess } from "../../lib/schedule";
import { link } from "../../lib/links";
import { readStore, writeStore } from "../../lib/storage";
import { confirmDialog } from "../../components/ui";

// How a memo reads as plain text in lists and widgets (the body is rich text),
// and the "일정을 추가하시겠습니까?" offer when a memo reads like an appointment.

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
 * Used by: features/memos/Memos ("새 메모", with ""), features/home/widgets (빠른 메모).
 */
export const addTextMemo = (text: string) => db.upsert("memos", { title: "", body: text });

/**
 * All the readable text of a memo, title line first: what offerSchedule looks at.
 * Used by: features/memos/MemoEditor (text at open vs. at close).
 */
export const memoPlain = (title: string | null | undefined, body: string | null | undefined) =>
  [title ?? "", richPlain(body)].filter((s) => s.trim()).join("\n");

// "<memo id>|<date/time words>|<title>" (scheduleKey) the user answered 취소 to, newest last (this device only).
const DECLINED_KEY = "sm-memo-schedule-declined";
const DECLINED_MAX = 200;
function readDeclined(): string[] {
  try {
    const v = JSON.parse(readStore("local", DECLINED_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

/**
 * After a memo was written or edited: when `after` holds a schedule-like
 * expression ("내일 오후 3시 치과", see lib/schedule) that `before` did not,
 * asks "일정을 추가하시겠습니까?" with what was understood. 확인 calls `go`
 * (navigate) with link.newEvent: the calendar opens a NEW event filled in,
 * saved only when the user presses 저장 there. 취소 is remembered for this
 * memo and this schedule, so the same question is not asked again, and the
 * next new schedule of the same edit (if any) is asked about next.
 * `title` = the memo's own title (the event title when the line has nothing
 * but the date). The event gets no description: the memo body is never copied.
 * A memo with anything sensitive anywhere (lib/schedule hasSensitive: 비번, 암호,
 * 계좌, a card number, a door code, ...) lends no title (findSchedules sees the
 * whole memo, `after` with its title line, and says "메모 일정" instead), and a
 * dated line with a secret is never offered. Never throws; does nothing when there
 * is nothing new.
 *
 * Used by: features/memos/MemoEditor (on close), features/memos/Memos (quick add),
 * features/home/widgets/memo (빠른 메모).
 */
export async function offerSchedule(o: { memoId: number; title?: string; before: string; after: string; go: (to: string) => void }) {
  try {
    if (o.before === o.after) return;
    const now = new Date();
    // Loaded here: it is big, and the home screen imports this file at start.
    const { describeSchedule, findNewSchedule, scheduleKey } = await import("../../lib/schedule");
    const declined = readDeclined();
    const keyOf = (g: ScheduleGuess) => `${o.memoId}|${scheduleKey(g)}`;
    // One question per new schedule, first to last, skipping those declined before
    // (a declined one must not hide a later one written in the same edit); the
    // first 확인 opens the calendar and ends it. At most a few questions in a row.
    for (let asked = 0; asked < 3; asked++) {
      const g = findNewSchedule(o.before, o.after, now, { fallback: o.title }, (x) => declined.includes(keyOf(x)));
      if (!g) return;
      if (await confirmDialog(`일정을 추가하시겠습니까?\n${describeSchedule(g, now)}`)) {
        // No note: the memo body is never copied into the event. Events may sync to
        // Google Calendar, and a memo can hold things no keyword check catches (a Wi-Fi
        // password on its own line, a door code); only the title, shown in the question
        // above, leaves the memo.
        o.go(link.newEvent(g));
        return;
      }
      declined.push(keyOf(g));
      writeStore("local", DECLINED_KEY, JSON.stringify(declined.slice(-DECLINED_MAX)));
    }
  } catch (e) {
    console.warn("schedule offer", e);
  }
}
