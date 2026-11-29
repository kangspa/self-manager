import { db, Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";

/**
 * The timetable's data model, without any screen code: the day is cut into
 * equal slots (`unit` minutes from `start` to `end`), and a booking (table
 * `bookings`: date, start_time, end_time 'HH:MM', memo) covers one or more
 * slots. Times are handled as minutes since midnight (numbers) for math and
 * as 'HH:MM' text in the database; "24:00" means midnight at the day's end.
 *
 * Used by: features/timetable/Timetable.
 */

/** Timetable settings, saved in app_settings so every device of the profile agrees. */
export type TtConfig = { unit: number; start: string; end: string };

/** The app_settings row key holding the JSON config. */
const KEY = "timetable";
export const TT_DEFAULT: TtConfig = { unit: 30, start: "09:00", end: "18:00" };
/** Slot lengths (minutes) offered in the settings dialog. */
export const UNITS = [10, 15, 20, 30, 40, 60, 90, 120];

/** 'HH:MM' -> minutes of the day ('24:00' = 1440, the end of the day). */
export const toMin = (t: string) => {
  const [h, m] = t.split(":").map(Number);
  return (h || 0) * 60 + (m || 0);
};
/** Minutes of the day -> 'HH:MM' (1440 -> '24:00'). */
export const toHm = (n: number) => `${String(Math.floor(n / 60)).padStart(2, "0")}:${String(n % 60).padStart(2, "0")}`;

/** A slot length for display: 30 -> "30분", 60 -> "1시간", 90 -> "1시간 30분". */
export const unitLabel = (u: number) => (u < 60 ? `${u}분` : u % 60 === 0 ? `${u / 60}시간` : `${Math.floor(u / 60)}시간 ${u % 60}분`);

/** Whether a stored config is usable: a sane unit (5..720 min) and 'HH:MM' start before end. */
function valid(c: Partial<TtConfig> | null): c is TtConfig {
  return !!c && typeof c.unit === "number" && c.unit >= 5 && c.unit <= 720 && /^\d\d:\d\d$/.test(c.start ?? "") && /^\d\d:\d\d$/.test(c.end ?? "") && toMin(c.start!) < toMin(c.end!);
}

/**
 * Reads the config row from app_settings (live: a change on another device
 * shows up after sync). Returns `config` (TT_DEFAULT when missing or invalid),
 * `save(c)` which writes the row (creating it the first time), `loading`, and
 * the `isValid` check.
 */
export function useTimetableConfig() {
  const { rows, loading } = useRows("app_settings", { filters: [{ col: "key", op: "=", value: KEY }] });
  const row = rows[0];
  let config = TT_DEFAULT;
  try {
    const v = row?.value ? JSON.parse(row.value) : null;
    if (valid(v)) config = { unit: v.unit, start: v.start, end: v.end };
  } catch {
    /* a broken value falls back to the default */
  }
  const save = (c: TtConfig) => {
    const value = JSON.stringify(c);
    return db.upsert("app_settings", row ? { id: row.id, value } : { key: KEY, value });
  };
  return { config, save, loading, isValid: valid };
}

/** A time range in minutes of the day, end exclusive (a slot, or a run of slots). */
export type Slot = { start: number; end: number };

/** The day's slots from start to end; the last one is cut at the end time (at most 500 slots). */
export function slotsOf(c: TtConfig): Slot[] {
  const out: Slot[] = [];
  const end = toMin(c.end);
  for (let s = toMin(c.start); s < end && out.length < 500; s += c.unit) out.push({ start: s, end: Math.min(s + c.unit, end) });
  return out;
}

/** The booking holding (part of) a slot, if any (any overlap counts, so bookings made with another unit still block). */
export const bookingAt = (list: Row[], s: Slot) => list.find((b) => overlapsSlot(b, s));

/** Whether booking `b` overlaps slot `s` (touching ends do not count). Used by: bookingAt, Timetable (clash). */
export const overlapsSlot = (b: Row, s: Slot) => toMin(b.start_time) < s.end && toMin(b.end_time) > s.start;

/**
 * A time input cannot hold "24:00" (the end of the day): it shows midnight as
 * "00:00", and "00:00" picked as an end time means "24:00".
 * Used by: Timetable (SetupModal, BookingModal).
 */
export const endToInput = (t: string) => (t === "24:00" ? "00:00" : t);
export const endFromInput = (t: string) => (t === "00:00" ? "24:00" : t);

/**
 * Selected slot starts -> back-to-back runs, one booking each.
 * e.g. 09:00, 09:30, 11:00 picked with 30-min slots -> 09:00~10:00 and 11:00~11:30.
 * Walks `slots` (already in time order), so the click order of `starts` does not matter.
 */
export function runsOf(starts: number[], slots: Slot[]): Slot[] {
  const picked = slots.filter((s) => starts.includes(s.start));
  const runs: Slot[] = [];
  for (const s of picked) {
    const last = runs[runs.length - 1];
    if (last && last.end === s.start) last.end = s.end;
    else runs.push({ ...s });
  }
  return runs;
}

/** "09:00~10:30" for display. */
export const rangeText = (r: Slot) => `${toHm(r.start)}~${toHm(r.end)}`;
