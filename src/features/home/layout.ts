import { isAndroid } from "../../lib/platform";

/**
 * The home screen's arrangement as plain data, with no screen code: the grid
 * size, the widgets on it, and the geometry rules (fits / findFree / minGrid,
 * and resizeBy / dropPlan for drags in arrange mode).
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

/**
 * Which border a resize drag holds: a side (n = top, s = bottom, e = right,
 * w = left) or a corner (two sides at once).
 */
export type Edge = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";

const clampInt = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/**
 * `s` with the held border(s) moved by dx / dy cells. The opposite border
 * stays put, the widget never gets smaller than one cell and never leaves
 * the cols × rows grid (overlap with others is checked separately, by dropPlan).
 * Used by: Home.tsx (border / corner drags).
 */
export function resizeBy(s: Widget, edge: Edge, dx: number, dy: number, cols: number, rows: number): Widget {
  let x0 = s.x, x1 = s.x + s.w, y0 = s.y, y1 = s.y + s.h;
  if (edge.includes("w")) x0 = clampInt(x0 + dx, 0, x1 - 1);
  if (edge.includes("e")) x1 = clampInt(x1 + dx, x0 + 1, cols);
  if (edge.includes("n")) y0 = clampInt(y0 + dy, 0, y1 - 1);
  if (edge.includes("s")) y1 = clampInt(y1 + dy, y0 + 1, rows);
  return { ...s, x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

/**
 * What the widget list becomes if `cur` (a moved or resized copy of a placed
 * widget, `from` = that widget where it was) is dropped, or null when the
 * drop is not allowed. Allowed: it fits as it is, or - only for a move (same
 * size) that lands on exactly one other widget - the two swap places, the
 * other one going to where the dragged one started, if both then fit.
 * Used by: Home.tsx (the live preview while dragging, and the drop itself).
 */
export function dropPlan(l: Layout, cur: Widget, from: Widget): Widget[] | null {
  const moved = l.widgets.map((w) => (w.id === cur.id ? cur : w));
  if (fits(cur, l.widgets, l.cols, l.rows)) return moved;
  if (cur.w !== from.w || cur.h !== from.h) return null;
  const hit = l.widgets.filter((o) => o.id !== cur.id && overlap(cur, o));
  if (hit.length !== 1) return null;
  const other = { ...hit[0], x: from.x, y: from.y };
  const next = moved.map((w) => (w.id === other.id ? other : w));
  return fits(cur, next, l.cols, l.rows) && fits(other, next, l.cols, l.rows) ? next : null;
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
  // Phone: the week strip only draws dots in its narrow columns, so one row is
  // enough; the spare row goes to the list widgets below it.
  return isAndroid
    ? { cols: 4, rows: 7, widgets: [W("quickMemo", 0, 0, 4, 1), W("events", 0, 1, 2, 2), W("tasks", 2, 1, 2, 2), W("dailyWeek", 0, 3, 4, 1), W("subs", 0, 4, 2, 3), W("diary", 2, 4, 2, 3)] }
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
