import { useEffect } from "react";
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
 *   link.expense(id)    features/ledger/Expenses    (opens the expense dialog)
 *   link.goal(id)       features/goals/GoalDetail   (a normal route, no query)
 */
export const link = {
  memo: (id: number) => `/memos?open=${id}`,
  diaryDay: (date: string) => `/diary?date=${date}`,
  workDay: (date: string, item?: number) => `/work?date=${date}${item ? `&item=${item}` : ""}`,
  workProject: (id: number) => `/work?project=${id}`,
  expense: (id: number) => `/ledger/list?edit=${id}`,
  goal: (id: number) => `/goals/${id}`,
};

/** 'YYYY-MM-DD'? (links carry dates in this form). Used by: Diary, Work, Expenses to check a query value. */
export const isDay = (v: string | null): v is string => !!v && /^\d{4}-\d{2}-\d{2}$/.test(v);

/**
 * Runs `handle` with the query of the current address ("?open=5" -> open=5)
 * whenever it changes. When `handle` uses it (returns anything but false), the
 * query is removed from the address (`page` = the address without it), so
 * going back or re-rendering does not open the item again.
 *
 * Used by: Memos, Diary, Work, Expenses.
 *
 * Example: `useLinkQuery("/memos", (q) => { const id = Number(q.get("open")); if (!id) return false; open(id); })`.
 */
export function useLinkQuery(page: string, handle: (q: URLSearchParams) => boolean | void) {
  const loc = useLocation();
  const go = useNavigate();
  useEffect(() => {
    if (handle(new URLSearchParams(loc.search)) === false) return;
    go(page, { replace: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loc.search]);
}
