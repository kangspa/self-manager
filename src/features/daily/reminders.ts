import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { active, cancel, createChannel, Importance, requestPermission, Schedule } from "@tauri-apps/plugin-notification";
import { db, onChange, Row } from "../../lib/api";
import { isAndroid } from "../../lib/platform";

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
// - Android: the next DAYS days are handed to the OS as one-shot exact alarms
//   (they fire with the app closed and after a restart, and vibrate:
//   CHANNEL; exact needs USE_EXACT_ALARM, see scripts/android-setup.mjs), and handed again
//   whenever items, rules, logs or settings change, the data is replaced by a
//   sync, or the app comes back to the front.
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

/**
 * Whether notifications are allowed now, asked from Android each time. The
 * plugin's isPermissionGranted remembers the first answer for the whole run,
 * so allowing notifications later in the phone settings went unnoticed.
 * Used by: this file, features/calendar/reminders.
 */
export async function notifyAllowed(): Promise<boolean> {
  try {
    return (await invoke<boolean | null>("plugin:notification|is_permission_granted")) === true;
  } catch {
    return false;
  }
}

/** Notification permission, asking if not allowed yet (Android 13+). Desktop: always true. */
export async function askNotifyPermission(): Promise<boolean> {
  if (!isAndroid) return true;
  try {
    if (await notifyAllowed()) return true;
    return (await requestPermission()) === "granted";
  } catch {
    return false;
  }
}

// ---------------- Android scheduling ----------------

/** Android channel of these reminders: high importance and vibration (fixed once created). */
const CHANNEL = "daily-remind";
/** OS notification ids of these reminders: BASE .. BASE+MAX-1 (event reminders stay below 1e9, see calendar/reminders). */
const BASE = 1_500_000_000;
/** At most this many alarms at once (Android limits alarms per app). */
const MAX = 300;
/** How many days ahead are handed to the OS. */
const DAYS = 14;

/** A reminder due at `at` for item `p`. */
type Due = { at: Date; p: Row };

/** The reminders due from now until DAYS days ahead, soonest first, at most MAX. */
async function dueReminders(): Promise<Due[]> {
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
  const due: Due[] = [];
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
        // Not one about to fire: it would be past before it is handed over.
        if (at.getTime() > now.getTime() + 1_000) due.push({ at, p });
      }
    }
  }
  return due.sort((a, b) => a.at.getTime() - b.at.getTime()).slice(0, MAX);
}

/** The notification text of item `p`. */
const title = (p: Row) => `${p.emoji ? `${p.emoji} ` : ""}${p.label}`;
/**
 * Its text, with the date and time it is for: after a phone restart the plugin
 * shows every reminder missed while it was off at once, so "today" could be wrong.
 */
const body = (at: Date) => `${at.getMonth() + 1}월 ${at.getDate()}일 ${String(at.getHours()).padStart(2, "0")}:${String(at.getMinutes()).padStart(2, "0")} · 꼭 해야 하는 날입니다. 아직 기록하지 않았어요.`;

/**
 * A notification for the plugin's "batch" command, which (unlike "notify" or
 * sendNotification, which also drops errors) stores it so the plugin sets the
 * alarm again after the phone restarts. What it stores is `sourceJson`, which
 * nothing fills in on its own (it stored "null", and a restart restored
 * nothing): it is this same notification as JSON, so only fields the plugin's
 * Notification class has may be in `n` (its reader refuses unknown ones).
 * Used by: this file, features/calendar/reminders.
 */
export const keepAfterRestart = <T extends object>(n: T) => ({ ...n, sourceJson: JSON.stringify(n) });

let channelMade = false;
/** Schedules after another is done, so two never interleave their cancel and add. */
let running: Promise<void> = Promise.resolve();

/** What the OS holds now, as text (see rescheduleDailyReminders); null = not known. */
let applied: string | null = null;
/** The ids handed over last; null = not known (the first run, after a failure): any of the range. */
let handed: number[] | null = null;

/**
 * Android: replaces every daily reminder handed to the OS with the ones due
 * now (see dueReminders), unless they are the same ones: any setting stored
 * leads here, and each id cancelled or added costs the phone several calls.
 * Does nothing elsewhere, and nothing without notification permission (asked
 * when a time is added in settings). Never throws.
 */
export function rescheduleDailyReminders(): Promise<void> {
  if (!isAndroid) return Promise.resolve();
  running = running.then(async () => {
    try {
      const all = await dueReminders();
      const allowed = all.length > 0 && (await notifyAllowed());
      const now = JSON.stringify([allowed, all.map((d) => [d.at.getTime(), title(d.p)])]);
      if (now === applied) return;
      applied = null;
      // Reminders showing in the notification shade stay: cancelling an id
      // also takes its notification away, and so does reusing the id.
      const shown = new Set((await active().catch(() => [])).map((n) => n.id));
      const range = Array.from({ length: MAX }, (_, i) => BASE + i);
      const ids = range.filter((id) => !shown.has(id));
      // The first run clears the whole range: also alarms of a profile switched away from.
      const old = (handed ?? range).filter((id) => !shown.has(id));
      if (old.length) await cancel(old);
      handed = [];
      if (!allowed) {
        applied = now;
        return;
      }
      const due = all.slice(0, ids.length);
      if (!channelMade) {
        // Android 7 has no channels (rejected there); its notifications vibrate by the phone's own setting.
        await createChannel({ id: CHANNEL, name: "일일 관리 알림", description: "꼭 해야 하는 날의 일일 관리 항목", importance: Importance.High, vibration: true }).catch(() => undefined);
        channelMade = true;
      }
      await invoke("plugin:notification|batch", {
        notifications: due.map((d, i) => keepAfterRestart({ id: ids[i], channelId: CHANNEL, title: title(d.p), body: body(d.at), schedule: Schedule.at(d.at, false, true), autoCancel: true })),
      });
      handed = ids.slice(0, due.length);
      applied = now;
    } catch (e) {
      applied = null;
      handed = null;
      console.warn("daily reminders", e);
    }
  });
  return running;
}

/** The tables whose changes can change which reminders are due. */
const WATCH = new Set(["daily_presets", "daily_rules", "daily_logs", "app_settings", "*"]);

/**
 * Keeps the Android alarms in step with the data: at start, after any change
 * to the watched tables (a second later, so a burst of writes schedules once),
 * and when the app comes back to the front (the DAYS-day window moves on).
 * Does nothing on desktop. Started once by: app/App.
 */
export function useDailyReminders() {
  useEffect(() => {
    if (!isAndroid) return;
    let timer: number | undefined;
    const soon = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => void rescheduleDailyReminders(), 1000);
    };
    soon();
    const off = onChange((t) => WATCH.has(t) && soon());
    const onVisible = () => document.visibilityState === "visible" && soon();
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      off();
      document.removeEventListener("visibilitychange", onVisible);
      window.clearTimeout(timer);
    };
  }, []);
}
