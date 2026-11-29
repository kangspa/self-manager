import { db, Table } from "../../lib/api";

/*
 * Editing an ordered list of user items in the settings tabs: move one up or
 * down, rename it, hide or show it. The same steps for every list.
 * Used by: OptionsSection (option values), TemplateSections (daily items,
 * diary template fields), GeneralSection (sidebar menus).
 */

/** `list` with item `i` swapped with its neighbour (`d` = -1 up, +1 down); null when there is no neighbour. */
export function swapped<T>(list: readonly T[], i: number, d: number): T[] | null {
  const j = i + d;
  if (j < 0 || j >= list.length) return null;
  const a = [...list];
  [a[i], a[j]] = [a[j], a[i]];
  return a;
}

/**
 * Saves a list's order: every row's `sort` rewritten as 0, 1, 2... in one write,
 * so the order stays clean even if old sort values clashed.
 */
export function saveOrder(table: Table, rows: readonly { id: number }[]) {
  return db.bulk(rows.map((x, k) => ({ table, row: { id: x.id, sort: k } })));
}

/** Moves row `i` of `list` one place (`d`) and saves the order. */
export async function moveRow(table: Table, list: readonly { id: number }[], i: number, d: number) {
  const next = swapped(list, i, d);
  if (next) await saveOrder(table, next);
}

/** Saves an edited name when the box loses focus: trimmed, and only when it changed and is not empty. */
export function saveLabel(table: Table, row: { id: number; label?: string | null }, label: string) {
  if (label.trim() && label !== row.label) void db.upsert(table, { id: row.id, label: label.trim() });
}

/** The 숨기기 / 다시 사용 button: hides an item from pickers without deleting its records. */
export function HideButton({ table, row }: { table: Table; row: { id: number; archived?: number | null } }) {
  return (
    <button className="btn sm ghost" onClick={() => db.upsert(table, { id: row.id, archived: row.archived ? 0 : 1 })}>
      {row.archived ? "다시 사용" : "숨기기"}
    </button>
  );
}
