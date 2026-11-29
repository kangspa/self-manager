import { db } from "../lib/api";
import { useRows } from "../lib/hooks";
import { usePrefJson } from "../lib/uiPrefs";

/*
 * The user's sidebar arrangement: which menus are hidden and in what order.
 * Two different storages, both shared by the profile's devices:
 *   hidden menus -> app_settings row "hidden_nav" (a JSON list of paths)
 *   order        -> screen preference "nav.order" (lib/uiPrefs)
 * Used by: app/Sidebar (shows it), features/settings/GeneralSection (edits it).
 */

const KEY = "hidden_nav";

/**
 * Sidebar menus the user hid (paths), saved in app_settings so every device of the profile agrees.
 * `save(paths)` stores them deduplicated and sorted (stable text, so equal sets compare equal).
 */
export function useHiddenNav() {
  const { rows } = useRows("app_settings", { filters: [{ col: "key", op: "=", value: KEY }] });
  const row = rows[0];
  let hidden: string[] = [];
  try {
    const v = row?.value ? JSON.parse(row.value) : [];
    if (Array.isArray(v)) hidden = v.filter((x) => typeof x === "string");
  } catch {
    /* a broken value shows every menu */
  }
  const save = (next: string[]) => {
    const value = JSON.stringify([...new Set(next)].sort());
    return db.upsert("app_settings", row ? { id: row.id, value } : { key: KEY, value });
  };
  return { hidden, save };
}

/**
 * The sidebar order the user arranged (paths), shared by every device of the
 * profile. A menu missing from it (added by a later version) keeps its
 * default place.
 */
export function useNavOrder() {
  return usePrefJson<string[]>("nav.order", (v) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []));
}

/**
 * `nav` (entries whose first item is the path) sorted by the saved `order`.
 * Paths in `order` that no longer exist are ignored; entries missing from it
 * are slotted in near their default position (index i, or the end).
 */
export function orderNav<T extends [string, ...unknown[]]>(nav: T[], order: string[]): T[] {
  const known = new Set(nav.map((n) => n[0]));
  const out = [...new Set(order)].filter((p) => known.has(p)).map((p) => nav.find((n) => n[0] === p)!);
  nav.forEach((n, i) => {
    if (!out.includes(n)) out.splice(Math.min(i, out.length), 0, n);
  });
  return out;
}
