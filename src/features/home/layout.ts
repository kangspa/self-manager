import { isAndroid } from "../../lib/platform";

/**
 * The home screen's arrangement as plain data, with no screen code: the grid
 * size, the widgets on it, and the geometry rules (fits / findFree / minGrid).
 * readLayout() is the gate for stored values: whatever comes back from the
 * synced preference (possibly from an older app or damaged) becomes a valid
 * Layout here, so the rest of the home code never checks again.
 *
 * Used by: features/home/Home.tsx, HomeDialogs.tsx, WidgetFrame.tsx.
 */

/** One widget on the home grid: its cell (x, y from 0), size in cells and settings. */
export type Widget = { id: string; type: string; x: number; y: number; w: number; h: number; cfg: Record<string, unknown> };
/** The home screen: `cols` × `rows` invisible cells and the widgets placed on them. */
export type Layout = { cols: number; rows: number; widgets: Widget[] };

/** The most columns (and rows) a home grid can have. */
export const MAX_CELLS = 12;

/**
 * Kept as a shared preference of the profile, one per kind of device: every
 * PC (installed or portable) shares the PC home, every phone the phone home,
 * and the two never overwrite each other.
 */
export const HOME_KEY = isAndroid ? "home.android" : "home.desktop";

let seq = 0;
/** A new id, unique across devices: time + counter + random, in base 36. */
export const newWidgetId = () => `${Date.now().toString(36)}${(seq++).toString(36)}${Math.random().toString(36).slice(2, 6)}`;

// An integer clamped to lo..hi, or the default `d` when it is not an integer.
const int = (v: unknown, lo: number, hi: number, d: number) => (typeof v === "number" && Number.isInteger(v) ? Math.min(hi, Math.max(lo, v)) : d);

// Two rectangles share at least one cell (right/bottom edges are exclusive).
const overlap = (a: Widget, b: Widget) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;

/**
 * Inside the grid and on no other widget. `c` itself may be in `widgets`
 * (same id): it is not compared with itself, so a moved widget can be checked
 * against the list that still holds its old position.
 */
export function fits(c: Widget, widgets: Widget[], cols: number, rows: number) {
  if (c.x < 0 || c.y < 0 || c.w < 1 || c.h < 1 || c.x + c.w > cols || c.y + c.h > rows) return false;
  return widgets.every((o) => o.id === c.id || !overlap(c, o));
}

/** The first empty spot (row by row) for a widget of this size, or null. */
export function findFree(l: Layout, w: number, h: number): { x: number; y: number } | null {
  for (let y = 0; y + h <= l.rows; y++)
    for (let x = 0; x + w <= l.cols; x++) if (fits({ id: "", type: "", x, y, w, h, cfg: {} }, l.widgets, l.cols, l.rows)) return { x, y };
  return null;
}

/** The smallest grid the placed widgets still fit in. */
export function minGrid(l: Layout) {
  return {
    cols: Math.max(1, ...l.widgets.map((w) => w.x + w.w)),
    rows: Math.max(1, ...l.widgets.map((w) => w.y + w.h)),
  };
}

// Shorthand for the default layout; ids are fixed so every device agrees on them.
const W = (type: string, x: number, y: number, w: number, h: number, cfg: Record<string, unknown> = {}): Widget => ({ id: `default-${type}`, type, x, y, w, h, cfg });

/** What a device shows before anything is arranged (the old fixed home, as widgets). */
export function defaultLayout(): Layout {
  return isAndroid
    ? { cols: 4, rows: 7, widgets: [W("quickMemo", 0, 0, 4, 1), W("events", 0, 1, 2, 2), W("tasks", 2, 1, 2, 2), W("dailyWeek", 0, 3, 4, 2), W("subs", 0, 5, 2, 2), W("diary", 2, 5, 2, 2)] }
    : { cols: 6, rows: 4, widgets: [W("quickMemo", 0, 0, 3, 1), W("diary", 3, 0, 3, 1), W("events", 0, 1, 2, 2), W("tasks", 2, 1, 2, 2), W("subs", 4, 1, 2, 2), W("dailyWeek", 0, 3, 6, 1)] };
}

/** Whatever is stored, as a valid layout (a broken value shows the default). */
export function readLayout(v: unknown): Layout {
  const o = v as Partial<Record<"cols" | "rows" | "widgets", unknown>> | null;
  if (!o || typeof o !== "object" || !Array.isArray(o.widgets)) return defaultLayout();
  const cols = int(o.cols, 1, MAX_CELLS, 4);
  const rows = int(o.rows, 1, MAX_CELLS, 4);
  const out: Widget[] = [];
  for (const raw of o.widgets as unknown[]) {
    const w = raw as Partial<Record<keyof Widget, unknown>> | null;
    if (!w || typeof w.type !== "string" || typeof w.id !== "string") continue;
    const x = int(w.x, 0, cols - 1, 0);
    const y = int(w.y, 0, rows - 1, 0);
    const cfg = w.cfg && typeof w.cfg === "object" && !Array.isArray(w.cfg) ? (w.cfg as Record<string, unknown>) : {};
    const c: Widget = { id: w.id, type: w.type, x, y, w: int(w.w, 1, cols - x, 1), h: int(w.h, 1, rows - y, 1), cfg };
    // Never written overlapping; a damaged value keeps the first of two.
    if (fits(c, out, cols, rows)) out.push(c);
  }
  return { cols, rows, widgets: out };
}
