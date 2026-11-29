/**
 * Safe access to the browser's key-value storage (strings only).
 *
 *   "local"   = kept on this device across restarts (like a small settings file)
 *   "session" = kept until the app window closes
 *
 * The browser can refuse storage (disabled, full, private mode). Then these
 * return null / do nothing instead of throwing, so callers need no try/catch
 * (the app keeps working with in-memory values).
 *
 * Used by: lib/uiPrefs, lib/date (week start), lib/api, lib/profiles,
 * components/Period, features/ledger/Expenses, features/work/Work,
 * features/settings/SyncSection.
 */
export type StoreKind = "local" | "session";

const area = (kind: StoreKind) => (kind === "local" ? localStorage : sessionStorage);

/** The stored text, or null when missing or unreadable. */
export function readStore(kind: StoreKind, key: string): string | null {
  try {
    return area(kind).getItem(key);
  } catch {
    return null;
  }
}

/** Stores `value` under `key` (silently skipped when storage is unavailable). */
export function writeStore(kind: StoreKind, key: string, value: string) {
  try {
    area(kind).setItem(key, value);
  } catch {
    /* unavailable: the value lives in memory only for this run */
  }
}

/** Deletes `key` if present. */
export function removeStore(kind: StoreKind, key: string) {
  try {
    area(kind).removeItem(key);
  } catch {
    /* nothing to remove */
  }
}

/** Every key currently stored (empty when unreadable). */
export function storeKeys(kind: StoreKind): string[] {
  try {
    const s = area(kind);
    const out: string[] = [];
    for (let i = 0; i < s.length; i++) {
      const k = s.key(i);
      if (k !== null) out.push(k);
    }
    return out;
  } catch {
    return [];
  }
}
