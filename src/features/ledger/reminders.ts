import { api } from "../../lib/api";
import { Alarm, alarmSet, askNotifyPermission, useAlarms } from "../../lib/notify";

// The notification the day before a 정기 결제 is paid. On, at 09:00, until the
// setting on the 정기 결제 tab says otherwise. Its text and its days come from
// Rust (src-tauri/src/queries.rs subscription_reminders): desktop shows it from
// there while the app runs, Android gets the next DAYS days handed over here.
//
// Used by: ./Subscriptions (the setting), app/App (useSubscriptionReminders).

/** The app_settings row: "HH:MM", or "-HH:MM" when turned off (the time is kept). */
export const REMIND_KEY = "subscription.remind";

/** The stored value read: whether the notification is on, and its time. */
export function parseRemind(value: string | null): { on: boolean; time: string } {
  const m = /^(-?)((?:[01]\d|2[0-3]):[0-5]\d)$/.exec(value ?? "09:00");
  return m ? { on: !m[1], time: m[2] } : { on: false, time: "09:00" };
}

/** The value to store (parseRemind reads it back). */
export const remindValue = (on: boolean, time: string) => `${on ? "" : "-"}${time}`;

/** How many days ahead are handed to the OS: two payments of each monthly one, for a phone that seldom opens the app. */
const DAYS = 62;

/** Set once this phone was asked for the permission without the user touching the setting. */
const ASKED = "subscription.remind.asked";

async function dueReminders(): Promise<Alarm[]> {
  const due = (await api.subscriptionReminders(DAYS)).map((r) => ({ ...r, at: new Date(r.at) }));
  // On from the start, so nobody is asked for the permission on the way: once,
  // as soon as there is something to tell.
  if (due.length && !localStorage.getItem(ASKED)) {
    localStorage.setItem(ASKED, "1");
    await askNotifyPermission();
  }
  return due;
}

const reschedule = alarmSet({
  base: 1_400_000_000,
  max: DAYS,
  channel: { id: "subscription-remind", name: "정기 결제 알림", description: "정기 결제가 빠져나가기 하루 전" },
  due: dueReminders,
});

/** The tables whose changes can change which reminders are due. */
const TABLES = ["subscriptions", "app_settings"];

/** Keeps the Android alarms of the 정기 결제 in step with the data (see useAlarms). Started once by: app/App. */
export const useSubscriptionReminders = () => useAlarms(reschedule, TABLES);
