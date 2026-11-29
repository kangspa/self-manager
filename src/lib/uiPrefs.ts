import { useEffect, useState } from "react";
import { currentProfile, db, onChange } from "./api";
import { readStore, storeKeys, writeStore } from "./storage";

/**
 * Screen preferences (theme, list sort, day/week/month view, ...). Each one is
 * mirrored to its own app_settings row ("ui:<key>") so every device of the
 * profile shares it through Drive sync. One row per key: changing the theme on
 * the PC and the ledger sort on the phone never collide in a merge.
 *
 * localStorage keeps a copy per profile ("<profile>|<key>") so the first paint
 * already uses it and one profile's choices never show in another's.
 *
 * A pick stays "unsent" (also in localStorage) until the database has it, so
 * closing the app, a profile switch or a failed write never lets the older
 * shared value come back over it: it is sent again first.
 *
 * Only a value the user picks is shared; a device's existing choices stay as
 * they are until changed (or until another device's choice arrives).
 *
 * Flow:
 *   start-up   main.tsx calls startPrefSync(): learn the profile, then pull()
 *   read       getPref / usePref read the local copy (instant, no await)
 *   pick       setPref writes the local copy, marks it unsent, send() writes the DB row
 *   other side a sync changes app_settings -> pull() copies newer rows to the
 *              local copy and emit()s, so usePref components re-render
 *
 * Pages normally use the hooks at the bottom (usePref, useChoice, usePrefJson,
 * useIdList); getPref/setPref/onPref are for code outside React (lib/theme).
 */
const PREFIX = "ui:";
const LAST_PROFILE = "ui.profile";
const MIGRATED = "ui.migrated";
/** `key` "*" = every preference (the profile became known). */
const listeners = new Set<(key: string) => void>();

// This device's copy (localStorage); see lib/storage.
const raw = (k: string) => readStore("local", k);
const setRaw = (k: string, v: string) => writeStore("local", k, v);

// The profile the last screen showed, or the one a switch is about to open,
// until this screen's own is confirmed. Never empty once any profile was seen.
let profile = raw(LAST_PROFILE);
let ready = false;
// Picks made before the profile was confirmed: written to it once it is.
const early = new Map<string, string>();

// The localStorage key of a preference for the current profile.
const nsKey = (key: string) => `${profile}|${key}`;
// This device's value of a preference (null = never set).
function local(key: string): string | null {
  if (early.has(key)) return early.get(key)!;
  // Before any profile was ever seen, the older per-device copy shows.
  return profile ? raw(nsKey(key)) : raw(key);
}
const emit = (key: string) => listeners.forEach((f) => f(key));

/** Called right before a profile switch reloads the screen, so it opens on that profile's choices. */
export function nextProfile(id: string) {
  setRaw(LAST_PROFILE, id);
}

// ---- unsent picks, kept per profile ----
// Stored as a JSON list under "<profile>|ui.unsent"; unreadable = none.
function unsent(): Set<string> {
  try {
    const v = JSON.parse(raw(nsKey("ui.unsent")) ?? "[]");
    return new Set(Array.isArray(v) ? v.filter((x) => typeof x === "string") : []);
  } catch {
    return new Set();
  }
}
function markUnsent(key: string, on: boolean) {
  const s = unsent();
  if (on === s.has(key)) return;
  if (on) s.add(key);
  else s.delete(key);
  setRaw(nsKey("ui.unsent"), JSON.stringify([...s]));
}

/** Earlier versions kept these per device: they become the first profile's own. */
function claimOlderCopies() {
  if (raw(MIGRATED)) return;
  const older = ["ui.theme", "ledger.basis", "ledger.order", "goal-ptype", "work-view", "memo.full", "chat.web"];
  for (const k of storeKeys("local")) if (k.startsWith("view-")) older.push(k);
  for (const k of older) {
    const v = raw(k);
    if (v !== null && raw(nsKey(k)) === null) setRaw(nsKey(k), v);
  }
  setRaw(MIGRATED, "1");
}

/** The current value of a preference (null = never set). Used by: lib/theme, features/chat, features/memos/MemoEditor. */
export const getPref = local;

// Database writes: one at a time per key, always the value now on screen.
const running = new Map<string, Promise<void>>();
// When each key was last picked or written here. A pull skips a key touched
// after it started: what it read may predate that pick or write.
let seq = 0;
const touchedAt = new Map<string, number>();

/**
 * Writes the preference's current value to its app_settings row, in the
 * background. If a write for the key is already running it does nothing: that
 * loop re-reads the value after each write and writes again if it changed.
 */
function send(key: string) {
  if (!ready || running.has(key)) return;
  const job = (async () => {
    try {
      for (;;) {
        const v = local(key);
        if (v === null) return markUnsent(key, false);
        try {
          const rows = await db.list("app_settings", { filters: [{ col: "key", op: "=", value: PREFIX + key }] });
          await db.upsert("app_settings", rows[0] ? { id: rows[0].id, value: v } : { key: PREFIX + key, value: v });
        } catch {
          return; // stays unsent: sent again on the next sync or start
        }
        touchedAt.set(key, ++seq);
        if (local(key) === v) return markUnsent(key, false);
        // Picked again while writing: write the newer one.
      }
    } finally {
      running.delete(key);
    }
  })();
  running.set(key, job);
}

/**
 * The user picked `v` for `key`: show it at once (local copy + listeners) and
 * share it (DB write). Before the profile is known the pick waits in `early`.
 * Used by: lib/theme, usePref below, features (chat, home widgets, memos, work).
 */
export function setPref(key: string, v: string) {
  touchedAt.set(key, ++seq);
  if (!ready) {
    early.set(key, v);
    emit(key);
    return;
  }
  if (raw(nsKey(key)) === v && !unsent().has(key)) return;
  setRaw(nsKey(key), v);
  markUnsent(key, true);
  emit(key);
  send(key);
}

/** Waits for picks still being written (before a profile switch reloads the screen). */
export async function flushPrefs() {
  await Promise.allSettled([...running.values()]);
}

/** A preference write is still running (see flushPrefs). Used by: lib/profiles. */
export const prefsPending = () => running.size > 0;

/** Applies the profile's shared preferences to this device; resends unsent picks. */
async function pull() {
  if (!ready) return;
  // Keys picked or written after this point are newer than what we read: skip them.
  const start = ++seq;
  let rows;
  try {
    rows = await db.list("app_settings", { filters: [{ col: "key", op: "like", value: `${PREFIX}%` }] });
  } catch {
    return;
  }
  const mine = unsent();
  for (const r of rows) {
    const key = String(r.key).slice(PREFIX.length);
    if (!key || typeof r.value !== "string") continue;
    if (mine.has(key) || running.has(key) || (touchedAt.get(key) ?? 0) > start) continue;
    if (raw(nsKey(key)) === r.value) continue;
    setRaw(nsKey(key), r.value);
    emit(key);
  }
  mine.forEach(send);
}

/**
 * Confirms this screen's profile, then pulls now and after every sync or settings change.
 * Called once by main.tsx; returns the unsubscribe of the change listener.
 */
export function startPrefSync() {
  void (async () => {
    let p: string;
    try {
      p = await currentProfile();
    } catch {
      return;
    }
    const changed = p !== profile;
    profile = p;
    setRaw(LAST_PROFILE, p);
    claimOlderCopies();
    ready = true;
    const picks = [...early];
    early.clear();
    for (const [k, v] of picks) {
      setRaw(nsKey(k), v);
      markUnsent(k, true);
    }
    // Another profile than guessed: every value on screen may be wrong, so wake all.
    if (changed) emit("*");
    else picks.forEach(([k]) => emit(k));
    await pull();
  })();
  return onChange((t) => {
    if (t === "app_settings" || t === "*") void pull();
  });
}

/** Calls `f(key)` when a preference changes here or arrives from another device ("*" = all); returns the unsubscribe. */
export function onPref(f: (key: string) => void) {
  listeners.add(f);
  return () => {
    listeners.delete(f);
  };
}

/**
 * A shared preference as React state; follows changes from other devices.
 * Returns [value or null, setter] like useState. The variants below parse it.
 */
export function usePref(key: string): [string | null, (v: string) => void] {
  const [v, setV] = useState(() => local(key));
  useEffect(() => {
    setV(local(key));
    return onPref((k) => (k === key || k === "*") && setV(local(key)));
  }, [key]);
  const set = (nv: string) => {
    setV(nv);
    setPref(key, nv);
  };
  return [v, set];
}

/** A shared preference that is one of `allowed` (anything else reads as `def`), e.g. a tab or sort name. */
export function useChoice<T extends string>(key: string, allowed: readonly T[], def: T): [T, (v: T) => void] {
  const [v, set] = usePref(key);
  return [(allowed as readonly string[]).includes(v ?? "") ? (v as T) : def, set];
}

/**
 * A shared preference holding JSON; `read` turns whatever is stored (or null) into a valid value.
 * `read` must cope with anything (old formats, another app version's data).
 */
export function usePrefJson<T>(key: string, read: (v: unknown) => T): [T, (v: T) => void] {
  const [v, set] = usePref(key);
  let parsed: unknown = null;
  try {
    parsed = v ? JSON.parse(v) : null;
  } catch {
    /* unreadable: read() gives the default */
  }
  return [read(parsed), (x: T) => set(JSON.stringify(x))];
}

/** A list of option ids kept as a shared preference (filters). */
export function useIdList(key: string): [number[], (v: number[]) => void] {
  return usePrefJson<number[]>(key, (v) => (Array.isArray(v) ? v.filter((x): x is number => typeof x === "number") : []));
}
