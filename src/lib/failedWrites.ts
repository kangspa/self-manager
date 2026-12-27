/*
 * Writes that failed and were not made good since. The error was shown as a
 * toast when it happened, but the edit is still not stored: closing the window
 * or changing the account asks, every time, until it is. Nothing here is
 * written again by itself: by then the value could be an old one.
 *
 * What makes a failure good (anything else keeps it, so at worst the question
 * comes once too often, never too seldom):
 *   - the same value is stored in the same column of the same row;
 *   - the box that failed stores its newer content there (writeOwner);
 *   - one other pick (a number, a day, a colour) is stored for that column; not a
 *     place in a list (`sort`), which moving another row rewrites too;
 *   - the row is deleted.
 * Another text in the same column does not count: a write of a whole row
 * carries the old text of the columns nobody touched.
 */
type Fields = Record<string, unknown>;
type Failed = {
  /** A table, or a command with what it is about. */
  what: string;
  /** The row; null = a new one. */
  id: number | null;
  /** The columns still not stored. */
  cols: Fields;
  why: string;
  at: number;
};
let failed: Failed[] = [];
let clock = 0;
// The last writes that worked, for writeOwner: which row and columns.
const worked: { what: string; id: number | null; keys: string[]; at: number }[] = [];

/**
 * The error of a write noted here. It carries what it left missing, so whoever
 * tries again knows which failures are its own (two saves often fail at the
 * same time for the same reason). Reads like the plain message.
 */
export class WriteError extends Error {
  constructor(why: string, readonly missing: Failed[]) {
    super(why);
  }
  toString() {
    return this.message;
  }
}

const same = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
const isPick = (v: unknown) => typeof v !== "string" || /^(\d{4}-\d\d-\d\d|#[0-9a-f]{3,8})$/i.test(v);
const split = (row: Fields) => {
  const { id = null, ...cols } = row as Fields & { id?: number | null };
  return { id, cols };
};

/** Call when a write starts; the number goes to `stored` / `notStored` (answers may come in another order). */
export const writeStarted = () => ++clock;

/** `row` could not be written. Returns what is noted, for WriteError. */
export function notStored(what: string, row: Fields, why: string, at: number): Failed {
  const { id, cols } = split(row);
  // The same edit of the same row again. (Two new rows with the same content are two rows.)
  const again =
    id === null
      ? undefined
      : failed.find((f) => f.what === what && f.id === id && Object.keys(f.cols).length === Object.keys(cols).length && Object.keys(cols).every((k) => k in f.cols && same(f.cols[k], cols[k])));
  if (again) return Object.assign(again, { why, at });
  const f = { what, id, cols, why, at };
  failed.push(f);
  return f;
}

/** `row` was written. `replaces`: whatever failed for these columns before is out of date (a setting chosen as a whole). */
export function stored(what: string, row: Fields, at: number, replaces = false) {
  const { id, cols } = split(row);
  const keys = Object.keys(cols);
  worked.push({ what, id, keys, at });
  if (worked.length > 1000) worked.splice(0, 500);
  // A new row: only the very same one, tried again, and one for one.
  if (id === null) {
    const i = failed.findIndex((f) => f.what === what && f.id === null && f.at <= at && Object.keys(f.cols).every((k) => same(f.cols[k], cols[k])));
    if (i >= 0) failed.splice(i, 1);
    return;
  }
  failed = failed.filter((f) => {
    if (f.what !== what || f.id !== id || f.at > at) return true;
    for (const k of keys) {
      if (k in f.cols && (replaces || same(f.cols[k], cols[k]) || (keys.length === 1 && k !== "sort" && isPick(cols[k]) && isPick(f.cols[k])))) delete f.cols[k];
    }
    return Object.keys(f.cols).length > 0;
  });
}

/** The row is gone: nothing of it can be missing. */
export function removed(what: string, id: number) {
  failed = failed.filter((f) => f.what !== what || f.id !== id);
}

/** Why the last write that is still missing failed; null = none is missing. Used by: lib/profiles. */
export const missingWrite = () => failed[failed.length - 1]?.why ?? null;

/**
 * For something that saves its own content again and again (an autosaved text, a
 * date box, a retried change): each save carries what the ones before it did
 * not store, so once one works, the earlier failures of the same owner are
 * settled whatever text they had; only for the row it wrote, since a date box
 * can go over to another row. Usage: `const t = owner.start()` before a save,
 * then `t.ok()` or `t.fail(error)`. A save that fails before its write (at a
 * read) is noted too, unless `writesOnly`: its box may be closed before it
 * works. Used by: lib/hooks, features/diary/repair.
 */
export function writeOwner(writesOnly = false) {
  let mine: { f: Failed; at: number }[] = [];
  let done = 0;
  const settled = (f: Failed) =>
    f.id === null || f.what === EDIT || worked.some((w) => w.at > done && w.what === f.what && w.id === f.id && Object.keys(f.cols).every((k) => w.keys.includes(k)));
  const settle = () => {
    // One that failed again after the save that worked is still missing.
    const later = new Set(mine.filter((m) => m.at > done).map((m) => m.f));
    const gone = new Set(mine.filter((m) => m.at <= done && !later.has(m.f) && settled(m.f)).map((m) => m.f));
    if (!gone.size) return;
    mine = mine.filter((m) => !gone.has(m.f));
    failed = failed.filter((f) => !gone.has(f));
  };
  return {
    start() {
      const at = writeStarted();
      return {
        ok() {
          done = Math.max(done, at);
          settle();
        },
        fail(e: unknown) {
          const own = e instanceof WriteError ? e.missing : writesOnly ? [] : [notStored(EDIT, { id: at, save: 1 }, String(e), at)];
          mine.push(...own.map((f) => ({ f, at })));
          settle();
        },
      };
    },
  };
}
const EDIT = "edit";

const actions = new Map<string, ReturnType<typeof writeOwner>>();
/**
 * Runs something a button does that reads before it writes: failing at the read
 * is noted like a failed write. Doing the same (`key`) again makes it good.
 * `writesOnly`: see writeOwner. Used by: features (diary, settings, timetable, work), components/RichEditor.
 */
export async function userWrite<T>(key: string, fn: () => Promise<T>, writesOnly = false): Promise<T> {
  let owner = actions.get(key);
  if (!owner) actions.set(key, (owner = writeOwner(writesOnly)));
  const t = owner.start();
  try {
    const r = await fn();
    t.ok();
    return r;
  } catch (e) {
    t.fail(e);
    // Told by app/backendEvents when the caller does not.
    throw e instanceof WriteError ? e : new WriteError(e instanceof Error ? e.message : String(e), []);
  }
}
