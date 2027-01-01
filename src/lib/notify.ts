import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { active, cancel, createChannel, Importance, requestPermission, Schedule } from "@tauri-apps/plugin-notification";
import { onChange } from "./api";
import { isAndroid } from "./platform";

// Notifications on Android: the permission, and reminders handed to the OS as
// one-shot exact alarms (they fire with the app closed and after a restart,
// and vibrate; exact needs USE_EXACT_ALARM, see scripts/android-setup.mjs).
// On desktop the Rust loop (src-tauri/src/calendar.rs spawn_reminder_loop)
// shows reminders while the app runs, and nothing here does anything.
//
// Used by: features/daily/reminders, features/ledger/reminders (alarmSet),
// features/calendar/reminders (one alarm per event), and the screens that ask
// for the permission.

/**
 * Whether notifications are allowed now, asked from Android each time. The
 * plugin's isPermissionGranted remembers the first answer for the whole run,
 * so allowing notifications later in the phone settings went unnoticed.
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

/** What to say when `askNotifyPermission` came back false. */
export const NOTIFY_OFF = "알림 권한이 꺼져 있어 이 폰에서는 울리지 않습니다. 휴대폰 설정에서 Self Manager 알림을 허용해 주세요.";

/**
 * A notification for the plugin's "batch" command, which (unlike "notify" or
 * sendNotification, which also drops errors) stores it so the plugin sets the
 * alarm again after the phone restarts. What it stores is `sourceJson`, which
 * nothing fills in on its own (it stored "null", and a restart restored
 * nothing): it is this same notification as JSON, so only fields the plugin's
 * Notification class has may be in `n` (its reader refuses unknown ones).
 */
export const keepAfterRestart = <T extends object>(n: T) => ({ ...n, sourceJson: JSON.stringify(n) });

/** A reminder to show at `at`. */
export type Alarm = { at: Date; title: string; body: string };

/** One kind of reminder. Event reminders use the ids below 1e9 (features/calendar/reminders). */
type AlarmKind = {
  /** OS notification ids `base` .. `base + max - 1`, a range of its own. At most `max` alarms at once (Android limits alarms per app). */
  base: number;
  max: number;
  /** Its Android channel (fixed once created): high importance and vibration. */
  channel: { id: string; name: string; description: string };
  /** What is due from now on, soonest first. */
  due: () => Promise<Alarm[]>;
};

/**
 * A function that replaces every alarm of this kind held by the OS with the
 * ones due now, unless they are the same ones: any setting stored leads here,
 * and each id cancelled or added costs the phone several calls. Does nothing
 * off Android, and nothing without notification permission. Never throws.
 */
export function alarmSet({ base, max, channel, due }: AlarmKind): () => Promise<void> {
  let channelMade = false;
  /** Schedules after another is done, so two never interleave their cancel and add. */
  let running: Promise<void> = Promise.resolve();
  /** What the OS holds now, as text; null = not known. */
  let applied: string | null = null;
  /** The ids handed over last; null = not known (the first run, after a failure): any of the range. */
  let handed: number[] | null = null;
  return () => {
    if (!isAndroid) return Promise.resolve();
    running = running.then(async () => {
      try {
        // Not one about to fire: it would be past before it is handed over.
        const all = (await due()).filter((a) => a.at.getTime() > Date.now() + 1_000).slice(0, max);
        const allowed = all.length > 0 && (await notifyAllowed());
        const now = JSON.stringify([allowed, all]);
        if (now === applied) return;
        applied = null;
        // Reminders showing in the notification shade stay: cancelling an id
        // also takes its notification away, and so does reusing the id.
        const shown = new Set((await active().catch(() => [])).map((n) => n.id));
        const range = Array.from({ length: max }, (_, i) => base + i);
        const ids = range.filter((id) => !shown.has(id));
        // The first run clears the whole range: also alarms of a profile switched away from.
        const old = (handed ?? range).filter((id) => !shown.has(id));
        if (old.length) await cancel(old);
        handed = [];
        if (!allowed) {
          applied = now;
          return;
        }
        const set = all.slice(0, ids.length);
        if (!channelMade) {
          // Android 7 has no channels (rejected there); its notifications vibrate by the phone's own setting.
          await createChannel({ ...channel, importance: Importance.High, vibration: true }).catch(() => undefined);
          channelMade = true;
        }
        await invoke("plugin:notification|batch", {
          // largeBody: the whole text when the notification is opened up, past its one line.
          notifications: set.map((a, i) => keepAfterRestart({ id: ids[i], channelId: channel.id, title: a.title, body: a.body, largeBody: a.body, schedule: Schedule.at(a.at, false, true), autoCancel: true })),
        });
        handed = ids.slice(0, set.length);
        applied = now;
      } catch (e) {
        applied = null;
        handed = null;
        console.warn(channel.id, e);
      }
    });
    return running;
  };
}

/**
 * Keeps the Android alarms of `reschedule` (an alarmSet) in step with the data:
 * at start, after any change to `tables` (a second later, so a burst of writes
 * schedules once), and when the app comes back to the front (the days ahead
 * move on). `tables` must be a constant. Does nothing on desktop.
 */
export function useAlarms(reschedule: () => Promise<void>, tables: string[]) {
  useEffect(() => {
    if (!isAndroid) return;
    const watch = new Set([...tables, "*"]);
    let timer: number | undefined;
    const soon = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => void reschedule(), 1000);
    };
    soon();
    const off = onChange((t) => watch.has(t) && soon());
    const onVisible = () => document.visibilityState === "visible" && soon();
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      off();
      document.removeEventListener("visibilitychange", onVisible);
      window.clearTimeout(timer);
    };
  }, [reschedule, tables]);
}
