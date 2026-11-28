import { useEffect, useState } from "react";
import { currentProfile, db, onChange } from "./api";

/**
 * Screen preferences (theme, list sort, day/week/month view, ...). Each one is
 * mirrored to its own app_settings row ("ui:<key>") so every device of the
 * profile shares it through Drive sync. One row per key: changing the theme on
 * the PC and the ledger sort on the phone never collide in a merge.
 *
 * localStorage keeps a copy per profile ("<profile>|<key>") so the first paint
 * already uses it and one profile's choices never show in another's.
 *
 * Only a value the user picks is shared; a device's existing choices stay as
 * they are until changed (or until another device's choice arrives).
 */
const PREFIX = "ui:";
const LAST_PROFILE = "ui.profile";
const MIGRATED = "ui.migrated";
/** `key` "*" = every preference (the profile became known). */
const listeners = new Set<(key: string) => void>();

function raw(k: string): string | null {
  try {
    return localStorage.getItem(k);
  } catch {
    return null;
  }
}
function setRaw(k: string, v: string) {
  try {
    localStorage.setItem(k, v);
  } catch {
    /* storage unavailable: this run only */
  }
}

// The profile of the last screen, until this screen's own is known (a profile
// switch reloads the page, so this only moves once per screen).
let profile = raw(LAST_PROFILE);
// Before any profile was ever seen, the older shared (per device) copy shows.
const local = (key: string) => (profile ? raw(`${profile}|${key}`) : raw(key));
const setLocal = (key: string, v: string) => setRaw(profile ? `${profile}|${key}` : key, v);
const emit = (key: string) => listeners.forEach((f) => f(key));

/** Earlier versions kept these per device: they become the first profile's own. */
function claimOlderCopies() {
  if (!profile || raw(MIGRATED)) return;
  const older = ["ui.theme", "ledger.basis", "ledger.order", "goal-ptype", "work-view", "memo.full", "chat.web"];
  try {
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k?.startsWith("view-")) older.push(k);
    }
  } catch {
    /* nothing to claim */
  }
  for (const k of older) {
    const v = raw(k);
    if (v !== null && raw(`${profile}|${k}`) === null) setRaw(`${profile}|${k}`, v);
  }
  setRaw(MIGRATED, "1");
}

export const getPref = local;

// Writes to the database, one at a time per key and always the latest value:
// a quick second pick never ends up older in the database than on screen.
const want = new Map<string, string>();
const running = new Set<string>();
// When each key was last picked here, so a pull that started earlier skips it.
let seq = 0;
const pickedAt = new Map<string, number>();

function push(key: string) {
  if (running.has(key)) return;
  running.add(key);
  void (async () => {
    try {
      while (want.has(key)) {
        const v = want.get(key)!;
        try {
          const rows = await db.list("app_settings", { filters: [{ col: "key", op: "=", value: PREFIX + key }] });
          await db.upsert("app_settings", rows[0] ? { id: rows[0].id, value: v } : { key: PREFIX + key, value: v });
        } catch {
          want.delete(key); // kept on this device; shared the next time it is picked
          break;
        }
        if (want.get(key) === v) want.delete(key);
      }
    } finally {
      running.delete(key);
    }
  })();
}

export function setPref(key: string, v: string) {
  pickedAt.set(key, ++seq);
  if (local(key) === v && !want.has(key)) return;
  setLocal(key, v);
  emit(key);
  want.set(key, v);
  push(key);
}

/** Applies the profile's shared preferences to this device. */
let ready = false; // the screen's profile is known
async function pull() {
  if (!ready) return;
  const start = seq;
  let rows;
  try {
    rows = await db.list("app_settings", { filters: [{ col: "key", op: "like", value: `${PREFIX}%` }] });
  } catch {
    return;
  }
  for (const r of rows) {
    const key = String(r.key).slice(PREFIX.length);
    if (!key || typeof r.value !== "string") continue;
    if (want.has(key) || running.has(key) || (pickedAt.get(key) ?? 0) > start) continue;
    if (local(key) === r.value) continue;
    setLocal(key, r.value);
    emit(key);
  }
}

/** Learns this screen's profile, then pulls now and after every sync or settings change. */
export function startPrefSync() {
  void (async () => {
    try {
      const p = await currentProfile();
      if (p !== profile) {
        profile = p;
        setRaw(LAST_PROFILE, p);
        claimOlderCopies();
        emit("*");
      } else claimOlderCopies();
    } catch {
      return;
    }
    ready = true;
    await pull();
  })();
  return onChange((t) => {
    if (t === "app_settings" || t === "*") void pull();
  });
}

export function onPref(f: (key: string) => void) {
  listeners.add(f);
  return () => {
    listeners.delete(f);
  };
}

/** A shared preference as React state; follows changes from other devices. */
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
