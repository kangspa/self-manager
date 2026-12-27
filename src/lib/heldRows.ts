import { useEffect, useRef, useState } from "react";
import type { Row, Table } from "./api";
import { useRows } from "./hooks";

/*
 * Lists that stay still while they are used. Ticking a task or ignoring a
 * notification takes the row out of the list's query, and the next row would
 * slide under the finger that pressed it. Here a handled row keeps its place
 * until the user moves on (another tab or search, or leaving the page).
 * Used by: features/tasks/Tasks, features/ledger/Inbox, features/home/widgets/tasks,
 * features/memos/Memos (holdOrder).
 */

/**
 * `rows` in the order of `prev` (the ids as last drawn). A row that was not
 * there goes right after the one it follows in `rows`.
 */
export function holdOrder<T extends { id: number }>(prev: readonly number[], rows: T[]): T[] {
  const byId = new Map(rows.map((r) => [r.id, r]));
  const out = prev.flatMap((id) => byId.get(id) ?? []);
  if (!out.length) return rows;
  const known = new Set(prev);
  rows.forEach((r, i) => {
    if (known.has(r.id)) return;
    out.splice(i === 0 ? 0 : out.findIndex((x) => x.id === rows[i - 1].id) + 1, 0, r);
  });
  return out;
}

/** The most rows one query gives (src-tauri/src/db.rs; 500 unless asked for). */
const MOST = 5000;

/**
 * Keeps the list of `table` rows still for as long as `view` (tab + search)
 * stays the same.
 *   rows   the query's rows, in the order a new visit shows them
 *   fresh  false while `rows` are still those of the view before
 * Returns the rows to draw, and `keep(row)`: call it with the row as it will be
 * once handled, and it stays in the list though the query no longer finds it.
 * `at` = from which stamp on the stored row is shown instead of it: a row passed
 * as drawn gives way to any stored one, a changed copy only to one written after
 * this call (so call it before the write, or pass the old stamp after it).
 * Only the drawing is held; the caller writes the change itself, at once.
 */
export function useHeldRows(table: Table, rows: Row[], view: string, fresh: boolean) {
  const [kept, setKept] = useState<{ view: string; rows: Row[] }>({ view, rows: [] });
  // The kept rows as stored now, so a later edit (or a delete) of one shows.
  const live = useRows(table, { filters: [{ col: "id", op: "in", value: kept.rows.map((r) => r.id) }], limit: MOST });
  // Rows missing from an answer cut at its limit are not deleted ones.
  const unsure = live.loading || !live.fresh || live.failed || live.rows.length >= MOST;
  const drawn = useRef<{ view: string; ids: number[] }>({ view, ids: [] });
  // Dropped once the other view's rows are there, not before: until then the old list stays whole.
  useEffect(() => {
    if (fresh) setKept((k) => (k.view === view ? k : { view, rows: [] }));
  }, [view, fresh]);

  const listed = new Set(rows.map((r) => r.id));
  const extra = (kept.view === view || !fresh ? kept.rows : []).flatMap((r) => {
    if (listed.has(r.id)) return [];
    // While the ids change, the rows read for the previous ids are still newer than the snapshot.
    const now = live.rows.find((x) => x.id === r.id);
    if (!now) return unsure ? [r] : []; // not read (yet) / deleted
    return [now.updated_at >= r.updated_at ? now : r]; // read before the change was written: not yet
  });
  const list = holdOrder(fresh && drawn.current.view !== view ? [] : drawn.current.ids, [...rows, ...extra]);
  if (fresh) drawn.current = { view, ids: list.map((r) => r.id) };

  const keep = (row: Row, at: number = list.includes(row) ? row.updated_at : Date.now()) => {
    // A row of the view being left: it must not turn up in the next one.
    if (!fresh) return;
    const r = { ...row, updated_at: at };
    setKept((k) => ({ view, rows: [...(k.view === view ? k.rows : []).filter((x) => x.id !== r.id), r] }));
  };
  return { rows: list, keep };
}
