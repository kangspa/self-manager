import { db, Row } from "../../lib/api";
import { Alarm, alarmSet, useAlarms } from "../../lib/notify";

// Reminders for daily items with a "must do on" rule (설정 › 일일 관리 항목).
//
// Stored as one app_settings row per item, key "daily.remind:<preset id>",
// value = times of day "HH:MM" joined by "," (no row or "" = no reminder, the
// default). A setting row, not a new column, keeps the database layout as it
// is, so an app not updated yet syncs the same file safely (it ignores rows
// it does not know).
//
// A reminder fires at each time on every day the item's rule plans it, unless
// the item is already logged that day.
// - Desktop: the Rust loop (src-tauri/src/calendar.rs spawn_reminder_loop)
//   fires them while the app runs.
// - Android: the next DAYS days are handed to the OS (lib/notify), and handed
//   again whenever items, rules, logs or settings change, the data is replaced
//   by a sync, or the app comes back to the front.
//
// Used by: features/settings/TemplateSections (the settings UI), app/App
// (useDailyReminders).

/** The app_settings key holding the reminder times of daily item `presetId`. */
export const remindKey = (presetId: number) => `daily.remind:${presetId}`;

/** Times "HH:MM" of a stored value: valid ones only, sorted, without repeats. */
export function parseTimes(v: unknown): string[] {
  if (typeof v !== "string") return [];
  const ok = v.split(",").map((x) => x.trim()).filter((x) => /^([01]\d|2[0-3]):[0-5]\d$/.test(x));
  return [...new Set(ok)].sort();
}

/** "YYYY-MM-DD" of a local date. */
const ymd = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;

/**
 * Whether a daily_rules row plans its item on local date `d`. Same matching
 * as the Rust `rule_hits` (src-tauri/src/queries.rs), which the daily page uses.
 */
export function ruleHits(r: Record<string, unknown>, d: Date): boolean {
  const items = (typeof r.value === "string" ? r.value : "").split(",").map((x) => x.trim());
  switch (r.rule_type) {
    case "daily": return true;
    case "weekday": return items.includes(String(d.getDay()));
    case "monthday": return items.includes(String(d.getDate()));
    case "date": return items.includes(ymd(d));
    default: return false;
  }
}

// ---------------- Android scheduling ----------------

/** How many days ahead are handed to the OS. */
const DAYS = 14;

/** The notification text of item `p`. */
const title = (p: Row) => `${p.emoji ? `${p.emoji} ` : ""}${p.label}`;
/**
 * Its text, with the date and time it is for: after a phone restart the plugin
 * shows every reminder missed while it was off at once, so "today" could be wrong.
 */
const body = (at: Date) => `${at.getMonth() + 1}월 ${at.getDate()}일 ${String(at.getHours()).padStart(2, "0")}:${String(at.getMinutes()).padStart(2, "0")} · 꼭 해야 하는 날입니다. 아직 기록하지 않았어요.`;

/** The reminders of today and the days after it, DAYS in all, soonest first (also those of today already past). */
async function dueReminders(): Promise<Alarm[]> {
  const [settings, presets, rules] = await Promise.all([
    db.list("app_settings", { filters: [{ col: "key", op: "like", value: "daily.remind:%" }] }),
    db.list("daily_presets", { filters: [{ col: "archived", op: "=", value: 0 }] }),
    db.list("daily_rules"),
  ]);
  const now = new Date();
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const last = new Date(start.getFullYear(), start.getMonth(), start.getDate() + DAYS - 1);
  const logs = await db.list("daily_logs", { filters: [{ col: "date", op: ">=", value: ymd(start) }, { col: "date", op: "<=", value: ymd(last) }] });
  const done = new Set(logs.map((l) => `${l.date}#${l.preset_id}`));
  const due: Alarm[] = [];
  for (const s of settings) {
    const p = presets.find((x) => remindKey(x.id) === s.key);
    const times = parseTimes(s.value);
    if (!p || !times.length) continue;
    const mine = rules.filter((r) => r.preset_id === p.id);
    for (let i = 0; i < DAYS; i++) {
      const d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + i);
      if (!mine.some((r) => ruleHits(r, d)) || done.has(`${ymd(d)}#${p.id}`)) continue;
      for (const t of times) {
        const [h, m] = t.split(":").map(Number);
        const at = new Date(d.getFullYear(), d.getMonth(), d.getDate(), h, m);
        due.push({ at, title: title(p), body: body(at) });
      }
    }
  }
  return due.sort((a, b) => a.at.getTime() - b.at.getTime());
}

const reschedule = alarmSet({
  base: 1_500_000_000,
  max: 300,
  channel: { id: "daily-remind", name: "일일 관리 알림", description: "꼭 해야 하는 날의 일일 관리 항목" },
  due: dueReminders,
});

/** The tables whose changes can change which reminders are due. */
const TABLES = ["daily_presets", "daily_rules", "daily_logs", "app_settings"];

/** Keeps the Android alarms of the daily items in step with the data (see useAlarms). Started once by: app/App. */
export const useDailyReminders = () => useAlarms(reschedule, TABLES);
