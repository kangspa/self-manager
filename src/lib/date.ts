import type { Row } from "./api";
import { readStore, writeStore } from "./storage";

/*
 * Date helpers. Dates travel as local-time strings, never as Date objects:
 *   'YYYY-MM-DD' (a day), 'YYYY-MM' (a month), 'YYYY-MM-DDTHH:MM' (a moment).
 * Such strings sort and compare correctly with plain < and >, which the code
 * relies on everywhere (e.g. `d <= b` in daysBetween, overlaps).
 * Date objects appear only inside these helpers, built with parseYmd at local
 * midnight so no timezone shift creeps in.
 *
 * Also holds the per-device "first day of the week" value (see lib/weekStart
 * for the React side) and the day/week/month period math used by
 * components/Period. Used by: nearly every page.
 */

const pad = (n: number) => String(n).padStart(2, "0");

// Format a Date (local time): ymd 'YYYY-MM-DD', ym 'YYYY-MM', hm 'HH:MM'.
export const ymd = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
export const ym = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}`;
export const hm = (d: Date) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;
export const today = () => ymd(new Date());

/**
 * This device's local time with its UTC offset, RFC 3339
 * ('2026-12-14T00:51:23+09:00'), and its IANA zone name ('Asia/Seoul', or
 * undefined when the runtime does not say). The chatbot uses them for
 * "today" and "now": the Rust side's own zone can be wrong (UTC on some phones).
 */
export function clientClock(d: Date = new Date()): { now: string; zone: string | undefined } {
  const off = -d.getTimezoneOffset();
  const sign = off < 0 ? "-" : "+";
  const abs = Math.abs(off);
  const now = `${ymd(d)}T${hm(d)}:${pad(d.getSeconds())}${sign}${pad(Math.floor(abs / 60))}:${pad(abs % 60)}`;
  let zone: string | undefined;
  try {
    zone = Intl.DateTimeFormat().resolvedOptions().timeZone || undefined;
  } catch {
    zone = undefined;
  }
  return { now, zone };
}

/** 'YYYY-MM-DD...' (anything after the day is ignored) -> Date at local midnight. A bare 'YYYY-MM' gives day 1. */
export function parseYmd(s: string): Date {
  const [y, m, d] = s.slice(0, 10).split("-").map(Number);
  return new Date(y, (m || 1) - 1, d || 1);
}

/** The day `n` days after `s` (n may be negative); months and years roll over. */
export function addDays(s: string, n: number) {
  const d = parseYmd(s);
  d.setDate(d.getDate() + n);
  return ymd(d);
}

/** [first day, last day] of d's month (day 0 of next month = last day of this one). */
export function monthRange(d: Date) {
  const a = new Date(d.getFullYear(), d.getMonth(), 1);
  const b = new Date(d.getFullYear(), d.getMonth() + 1, 0);
  return [ymd(a), ymd(b)] as const;
}

// ---- first day of the week (설정 › 일반) ----
/** 0 = Sunday, 1 = Monday. */
export type WeekStart = 0 | 1;
const WEEK_START_KEY = "sm-week-start";
// Cached per device so the first screen already uses it; the synced value in
// app_settings (week_start) overrides it once loaded.
let weekStart: WeekStart = readStore("local", WEEK_START_KEY) === "1" ? 1 : 0;
const weekStartListeners = new Set<() => void>();
export const getWeekStart = () => weekStart;
/** Calls `fn` whenever the week start changes; returns the unsubscribe. */
export function subscribeWeekStart(fn: () => void) {
  weekStartListeners.add(fn);
  return () => {
    weekStartListeners.delete(fn);
  };
}
/** Sets the week start, wakes every subscriber and caches it on this device. Called by app/App. */
export function setWeekStart(v: WeekStart) {
  if (v === weekStart) return;
  weekStart = v;
  weekStartListeners.forEach((fn) => fn());
  writeStore("local", WEEK_START_KEY, String(v));
}

/** The week containing `s`, starting on the chosen day (or `start`). */
export function weekRange(s: string, start: WeekStart = weekStart) {
  const dow = (parseYmd(s).getDay() - start + 7) % 7;
  const a = addDays(s, -dow);
  return [a, addDays(a, 6)] as const;
}

/** ISO week key, e.g. 2026-W46. */
export function isoWeek(s: string) {
  const d = parseYmd(s);
  const t = new Date(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate()));
  const day = t.getUTCDay() || 7;
  t.setUTCDate(t.getUTCDate() + 4 - day);
  const y0 = new Date(Date.UTC(t.getUTCFullYear(), 0, 1));
  const w = Math.ceil(((t.getTime() - y0.getTime()) / 86400000 + 1) / 7);
  return `${t.getUTCFullYear()}-W${pad(w)}`;
}

/** 'YYYY-MM-DD' -> quarter key, e.g. '2026-Q4'. */
export const quarterKey = (s: string) => `${s.slice(0, 4)}-Q${Math.floor((Number(s.slice(5, 7)) - 1) / 3) + 1}`;

/** Korean weekday names, indexed like Date.getDay() (0 = Sunday). */
export const WEEKDAYS = ["일", "월", "화", "수", "목", "금", "토"];

/** Weekday names in column order for the chosen week start. */
export const weekHead = () => (weekStart === 1 ? [...WEEKDAYS.slice(1), WEEKDAYS[0]] : WEEKDAYS);

/** 'YYYY-MM-DD' -> 'M/D (요일)'; "" for none. */
export function fmtDate(s?: string | null) {
  if (!s) return "";
  const d = parseYmd(s);
  return `${d.getMonth() + 1}/${d.getDate()} (${WEEKDAYS[d.getDay()]})`;
}

/** Epoch milliseconds -> 'YYYY-MM-DD HH:MM:SS' local time; "없음" (none) for 0/null. */
export function fmtTs(ms?: number | null) {
  if (!ms) return "없음";
  const d = new Date(ms);
  return `${ymd(d)} ${hm(d)}:${pad(d.getSeconds())}`;
}

/** Epoch milliseconds -> "방금" / "N분 전" / "N시간 전", or the date once a day old. */
export function relTs(ms?: number | null) {
  if (!ms) return "";
  const diff = Date.now() - ms;
  if (diff < 60_000) return "방금";
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)}분 전`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)}시간 전`;
  return ymd(new Date(ms));
}

// Money as text: 12345.6 -> "12,346원".
// `|| 0` turns -0 (an empty sum in Rust) into 0, so it never shows as "-0원".
export const won = (n?: number | null) => `${(Math.round(n ?? 0) || 0).toLocaleString("ko-KR")}원`;

// ---- day / week / month views (shared by diary, calendar, work) ----
export type ViewMode = "day" | "week" | "month";
export const VIEW_LABEL: Record<ViewMode, string> = { day: "일", week: "주", month: "월" };

/** First and last day (inclusive) of the period containing `anchor`. Weeks start on the chosen day. */
export function periodRange(mode: ViewMode, anchor: string): readonly [string, string] {
  if (mode === "day") return [anchor, anchor] as const;
  if (mode === "week") return weekRange(anchor);
  return monthRange(parseYmd(anchor));
}

/** `anchor` moved by `n` periods (the "<" / ">" buttons). */
export function shiftPeriod(mode: ViewMode, anchor: string, n: number) {
  if (mode === "day") return addDays(anchor, n);
  if (mode === "week") return addDays(anchor, 7 * n);
  const d = parseYmd(anchor);
  const day = d.getDate();
  d.setDate(1);
  d.setMonth(d.getMonth() + n);
  // Keep the day when the target month has it (31 Jan + 1 month -> 28/29 Feb).
  d.setDate(Math.min(day, new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate()));
  return ymd(d);
}

/** The title of the period shown, e.g. '2026년 11월' or '11/23 ~ 11/29'. */
export function periodLabel(mode: ViewMode, anchor: string) {
  const d = parseYmd(anchor);
  if (mode === "day") return `${d.getFullYear()}년 ${d.getMonth() + 1}월 ${d.getDate()}일 (${WEEKDAYS[d.getDay()]})`;
  if (mode === "month") return `${d.getFullYear()}년 ${d.getMonth() + 1}월`;
  const [a, b] = weekRange(anchor);
  const pa = parseYmd(a), pb = parseYmd(b);
  return `${pa.getMonth() + 1}/${pa.getDate()} ~ ${pb.getMonth() + 1}/${pb.getDate()}`;
}

/** Every day from `a` to `b` inclusive. */
export function daysBetween(a: string, b: string) {
  const out: string[] = [];
  for (let d = a; d <= b; d = addDays(d, 1)) out.push(d);
  return out;
}

/**
 * First and last day of the grid a month view shows (see monthGrid).
 * Used by: features/diary/Diary, features/work/ByDate, features/calendar/Calendar, features/timetable/Timetable.
 */
export function monthSpan(anchor: string) {
  const g = monthGrid(anchor);
  return [g[0], g[g.length - 1]] as const;
}

/** The whole weeks (4 to 6) that hold the month of `anchor`, as days. */
export function monthGrid(anchor: string) {
  const [first, last] = monthRange(parseYmd(anchor));
  return daysBetween(weekRange(first)[0], weekRange(last)[1]);
}

/** Whether the date range [s, e] (e optional = single day) touches [a, b]. */
export const overlaps = (s: string, e: string | null | undefined, a: string, b: string) => s.slice(0, 10) <= b && (e || s).slice(0, 10) >= a;

/**
 * The last day event `e` is on. One that ends at midnight ("22:00~00:00") is over when that day
 * begins, so it is not on it; an all-day event is on its end day, and one without a length on its own.
 * Used by: features/calendar/Calendar, features/home/widgets/calendar.
 */
export function eventLastDay(e: Row) {
  const end: string = e.end_at || e.start_at;
  return !e.all_day && end > e.start_at && end.slice(11, 16) === "00:00" ? addDays(end, -1) : end.slice(0, 10);
}

/**
 * Events of two queries (begun before / since a day) as one list, each once: after an edit the
 * two are read again one by one, and for a moment both can hold an event moved across that day.
 * Used by: features/calendar/Calendar, features/home/widgets/calendar.
 */
export function joinEvents(older: Row[], near: Row[]) {
  const ids = new Set(near.map((e) => e.id));
  return [...older.filter((e) => !ids.has(e.id)), ...near];
}

/** `end` moved with its start: as long after `to` as it was after `from` (all date-times, or all dates). */
export function keepLength(from: string, end: string, to: string) {
  if (to.length === 10) return addDays(to, dayDiff(from, end));
  const d = new Date(new Date(to).getTime() + (new Date(end).getTime() - new Date(from).getTime()));
  return `${ymd(d)}T${hm(d)}`;
}

/** Whole days from `a` to `b` ('YYYY-MM-DD'; negative when b is earlier). */
export const dayDiff = (a: string, b: string) => Math.round((parseYmd(b).getTime() - parseYmd(a).getTime()) / 86400000);

/** 'YYYY-MM-DD...' -> 'MM/DD' (short dates in lists; "" for none). */
export const mmdd = (s?: string | null) => (s ?? "").slice(5, 10).replace("-", "/");

/** Days from today to `s` (negative = past); the same as dayDiff(today(), s). */
export function daysUntil(s: string) {
  return dayDiff(today(), s);
}
