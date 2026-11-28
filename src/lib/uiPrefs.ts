import { useEffect, useState } from "react";
import { db, onChange } from "./api";

/**
 * Screen preferences (theme, list sort, day/week/month view, ...). Each one is
 * kept in localStorage so the first paint already uses it, and mirrored to its
 * own app_settings row ("ui:<key>") so every device of the profile shares it
 * through Drive sync. One row per key: changing the theme on the PC and the
 * ledger sort on the phone never collide in a merge.
 *
 * Only a value the user picks is shared; a device's existing choices stay as
 * they are until changed (or until another device's choice arrives).
 */
const PREFIX = "ui:";
const listeners = new Set<(key: string) => void>();
// Picked here but not yet written to the database: a pull must not undo them.
const pushing = new Set<string>();

function local(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function setLocal(key: string, v: string) {
  try {
    localStorage.setItem(key, v);
  } catch {
    /* storage unavailable: this run only */
  }
}

export const getPref = local;

export function setPref(key: string, v: string) {
  if (local(key) === v) return;
  setLocal(key, v);
  listeners.forEach((f) => f(key));
  pushing.add(key);
  void (async () => {
    try {
      const rows = await db.list("app_settings", { filters: [{ col: "key", op: "=", value: PREFIX + key }] });
      await db.upsert("app_settings", rows[0] ? { id: rows[0].id, value: v } : { key: PREFIX + key, value: v });
    } catch {
      /* kept on this device; shared the next time it is picked */
    } finally {
      pushing.delete(key);
    }
  })();
}

/** Applies the profile's shared preferences to this device. */
async function pull() {
  let rows;
  try {
    rows = await db.list("app_settings", { filters: [{ col: "key", op: "like", value: `${PREFIX}%` }] });
  } catch {
    return;
  }
  for (const r of rows) {
    const key = String(r.key).slice(PREFIX.length);
    if (!key || pushing.has(key) || typeof r.value !== "string" || local(key) === r.value) continue;
    setLocal(key, r.value);
    listeners.forEach((f) => f(key));
  }
}

/** Pulls now and after every sync, profile switch or settings change. */
export function startPrefSync() {
  void pull();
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
    return onPref((k) => k === key && setV(local(key)));
  }, [key]);
  const set = (nv: string) => {
    setV(nv);
    setPref(key, nv);
  };
  return [v, set];
}
