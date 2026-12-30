import { useEffect, useRef } from "react";
import { useLocation, useNavigate } from "react-router-dom";

/**
 * Links that open one item inside a page ("#/memos?open=5"), and the hook a
 * page uses to react to them. The home widgets build their links here, so the
 * address format lives in one place.
 *
 *   link builder        opened by
 *   link.memo(id)       features/memos/Memos        (opens the memo)
 *   link.diaryDay(d)    features/diary/Diary        (opens that day to read/write)
 *   link.workDay(d, i)  features/work/Work          (date view of that day, item `i` unfolded)
 *   link.workProject(p) features/work/Work          (project view of that project)
 *   link.expense(id)    features/ledger/Ledger      (opens the expense dialog, on any ledger tab)
 *   link.goal(id)       features/goals/GoalDetail   (a normal route, no query)
 *   link.newEvent(e)    features/calendar/Calendar  (goes to e.date and opens a NEW event
 *                                                     filled with `e`; nothing is saved until 저장)
 *   link.event(id)      features/calendar/Calendar  (goes to its day and opens it)
 *   link.task(id)       features/tasks/Tasks        (unfolds it in the list)
 *   link.newMemo, link.newTask, link.newExpense     (the page's own "add" button, pressed on arrival)
 */
export const link = {
  memo: (id: number) => `/memos?open=${id}`,
  event: (id: number) => `/calendar?open=${id}`,
  task: (id: number) => `/tasks?open=${id}`,
  newMemo: "/memos?new=1",
  newTask: "/tasks?new=1",
  newExpense: "/ledger/list?new=1",
  /**
   * Query: new=1, date, title, start/end ('HH:MM', timed only), until (all-day: the last day;
   * timed: the day `end` is on, when after `date`: "23:00~01:00" ends the next day).
   */
  newEvent: (e: NewEventLink) => {
    const q = new URLSearchParams({ new: "1", date: e.date, title: e.title });
    if (!e.allDay && e.start) {
      q.set("start", e.start);
      if (e.end) q.set("end", e.end);
    }
    if (e.endDate) q.set("until", e.endDate);
    return `/calendar?${q}`;
  },
  diaryDay: (date: string) => `/diary?date=${date}`,
  workDay: (date: string, item?: number) => `/work?date=${date}${item ? `&item=${item}` : ""}`,
  workProject: (id: number) => `/work?project=${id}`,
  expense: (id: number) => `/ledger/list?edit=${id}`,
  goal: (id: number) => `/goals/${id}`,
};

/**
 * A new event to open pre-filled (link.newEvent): `date` 'YYYY-MM-DD', `start`/`end`
 * 'HH:MM' (ignored when `allDay`), `endDate` the last day of a multi-day all-day
 * event, or for a timed one the day `end` is on when that is after `date` (none: `date`).
 * No description: memo text is never carried over. lib/schedule's ScheduleGuess fits.
 */
export type NewEventLink = { title: string; date: string; start?: string; end?: string; allDay: boolean; endDate?: string };

/** 'YYYY-MM-DD'? (links carry dates in this form). Used by: Diary, Work, Expenses, Calendar to check a query value. */
export const isDay = (v: string | null): v is string => !!v && /^\d{4}-\d{2}-\d{2}$/.test(v);

/** 'HH:MM' (24-hour)? Used by: Calendar to check link.newEvent's times. */
export const isHm = (v: string | null): v is string => !!v && /^([01]\d|2[0-3]):[0-5]\d$/.test(v);

/**
 * Runs `handle` with the query of the current address ("?open=5" -> open=5)
 * whenever it changes. When `handle` uses it (returns anything but false), the
 * query is removed from the address (`page` = the address without it), so
 * going back or re-rendering does not open the item again.
 *
 * Used by: Memos, Tasks, Diary, Work, Ledger, Calendar.
 *
 * Example: `useLinkQuery("/memos", (q) => { const id = Number(q.get("open")); if (!id) return false; open(id); })`.
 */
export function useLinkQuery(page: string, handle: (q: URLSearchParams) => boolean | void) {
  const loc = useLocation();
  const go = useNavigate();
  // The address already handled: an effect that runs again for it must not add a second memo ("new=1").
  const done = useRef<string | null>(null);
  useEffect(() => {
    if (done.current === loc.key || handle(new URLSearchParams(loc.search)) === false) return;
    done.current = loc.key;
    go(page, { replace: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loc.search]);
}
