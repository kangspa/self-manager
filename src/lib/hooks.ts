import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { db, onChange, Query, Row, Table } from "./api";
import { notStored, stored, WriteError, writeOwner, writeStarted } from "./failedWrites";
import { toast } from "../components/ui";
import { today } from "./date";

/*
 * Data hooks shared by all pages: reading rows that stay fresh by themselves,
 * and saving edits a moment after the user stops typing.
 *
 *   useRows / useLoad / useStats  read, and re-read when lib/api announces a
 *                                 change to a table they depend on
 *   useOptionSet / useOptions     the user-editable choice lists (option_items)
 *   useAutosave                   edit buffer + debounced save + flush on leave
 *   useLateValue                  the same for one input that waits before handing its value on
 *   useSettled                    keeps the previous view until the next one is read whole
 *   useMediaQuery                 a CSS media query as a live boolean
 *
 * Read errors show as a toast instead of throwing, so a page still renders.
 */

// The last result of each list query, so a page or tab opened again draws its
// rows at once instead of an empty list that fills a moment later. An entry
// goes as soon as one of its tables is written, and every use still re-reads.
const rowCache = new Map<string, { rows: Row[]; watch: Set<string> }>();
const ROW_CACHE_MAX = 60;
// Counts writes: a result read before the latest one is not kept.
let writes = 0;
onChange((t) => {
  writes++;
  for (const [k, c] of rowCache) if (t === "*" || c.watch.has(t)) rowCache.delete(k);
});

/**
 * Rows of one table, reloaded whenever that table is written anywhere in the app.
 * `extraTables`: also reload when these change (e.g. rows that show data joined
 * from another table). Returns:
 *   rows     the latest result ([] until the first load; at once when this query
 *            was read before and nothing was written since)
 *   setRows  replace them locally (optimistic update before a save lands)
 *   loading  true until the first load finished
 *   reload   re-read now
 *   fresh    false while a changed `query` is still loading (rows are the old query's);
 *            if that read fails, rows are [] and fresh is true
 *   failed   the last read failed: a missing row does not mean it was deleted
 * The query is compared by its JSON text, so passing a new but equal object
 * each render does not trigger a reload.
 */
export function useRows<T extends Row = Row>(table: Table, query?: Query, extraTables: Table[] = []) {
  const key = JSON.stringify(query ?? {});
  const cacheKey = `${table}|${extraTables.join()}|${key}`;
  const cached = rowCache.get(cacheKey)?.rows as T[] | undefined;
  const [rows, setRows] = useState<T[]>(cached ?? []);
  const [loading, setLoading] = useState(!cached);
  const [failed, setFailed] = useState(false);
  // Which query the rows came from: `fresh` is false while another one loads.
  const [loadedKey, setLoadedKey] = useState<string | null>(cached ? key : null);
  // Another query whose rows are known: shown in this same draw.
  if (cached && loadedKey !== key) {
    setRows(cached);
    setLoadedKey(key);
    setLoading(false);
  }
  // The same for `reload`, which outlives the draw it was made in.
  const shown = useRef(loadedKey);
  shown.current = loadedKey;
  // Numbers each request: only the newest one may store its result, so a slow
  // older answer can never overwrite a newer one.
  const seq = useRef(0);
  const reload = useCallback(async () => {
    const my = ++seq.current;
    const at = writes;
    try {
      const r = await db.list<T>(table, query);
      if (at === writes) {
        rowCache.delete(cacheKey); // set again below, as the newest entry
        rowCache.set(cacheKey, { rows: r, watch: new Set<string>([table, ...extraTables]) });
        if (rowCache.size > ROW_CACHE_MAX) rowCache.delete(rowCache.keys().next().value!);
      }
      if (my === seq.current) {
        setFailed(false);
        setRows(r);
        setLoadedKey(key);
      }
    } catch (e) {
      toast(String(e), "error");
      if (my === seq.current) setFailed(true);
      // Another query's rows must not stand for this one, nor wait for it forever.
      if (my === seq.current && shown.current !== key) {
        setRows([]);
        setLoadedKey(key);
      }
    } finally {
      if (my === seq.current) setLoading(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [table, key]);
  // Load now, then on every matching change; the returned unsubscribe runs when
  // the query changes (new `reload`) or the component goes away.
  useEffect(() => {
    reload();
    const watch = new Set<string>([table, ...extraTables, "*"]);
    return onChange((t) => watch.has(t) && reload());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reload]);
  return { rows, setRows, loading, reload, fresh: loadedKey === key, failed };
}

/**
 * Any async loader that should rerun when the given tables change (for api.*
 * calls that are not a plain table list, e.g. a dashboard). `fn` reruns when
 * `deps` change (like useEffect's list) or one of `tables` is written.
 * `data` is null until the first result. Same newest-request-wins rule as useRows.
 */
export function useLoad<T>(fn: () => Promise<T>, deps: unknown[], tables: Table[]) {
  const [data, setData] = useState<T | null>(null);
  const seq = useRef(0);
  const reload = useCallback(async () => {
    const my = ++seq.current;
    try {
      const d = await fn();
      if (my === seq.current) setData(d);
    } catch (e) {
      toast(String(e), "error");
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);
  useEffect(() => {
    reload();
    const watch = new Set<string>([...tables, "*"]);
    return onChange((t) => watch.has(t) && reload());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reload]);
  return { data, reload };
}

// The settings saves still running, per key (see useSettingRow).
const settingSaves = new Map<string, Promise<unknown>>();

/**
 * One app_settings row by its key: a setting shared by the profile's devices
 * (week start, hidden menus, timetable hours). `value` is its text (null when
 * missing or still loading); `save(text)` updates the row or creates it.
 * Saves of one key run one after another, and each looks the row up right
 * before writing: the key is UNIQUE, so two quick first saves must not both
 * try to create it (the second finds the row the first made). The newest
 * save is written last, so it is the one kept.
 * Used by: lib/weekStart, app/navPrefs (hidden menus), features/timetable/slots.
 */
export function useSettingRow(key: string) {
  const { rows, loading } = useRows("app_settings", { filters: [{ col: "key", op: "=", value: key }] });
  const row = rows[0];
  // `value` may be a function of the stored value, run right before writing:
  // quick edits then each build on the one before, not on what was on screen.
  const save = (value: string | ((stored: string | null) => string)) => {
    // What this save wants stored (null: its read failed, so not known).
    let wanted: string | null = null;
    const write = async () => {
      const cur = (await db.list("app_settings", { filters: [{ col: "key", op: "=", value: key }], limit: 1 }))[0];
      const text = typeof value === "function" ? value(typeof cur?.value === "string" ? cur.value : null) : value;
      wanted = text;
      return db.upsert("app_settings", cur ? { id: cur.id, value: text } : { key, value: text });
    };
    // Wait for this key's previous save (even a failed one), then write.
    const next = (settingSaves.get(key) ?? Promise.resolve()).catch(() => undefined).then(write);
    settingSaves.set(key, next);
    const forget = () => settingSaves.get(key) === next && settingSaves.delete(key);
    const at = writeStarted();
    const noted = next.then(
      (r) => {
        forget();
        // A change worked out from the stored value says nothing about an earlier one that failed.
        stored("setting:" + key, { id: 0, text: "=" + wanted }, at, typeof value === "string");
        return r;
      },
      (e) => {
        forget();
        throw new WriteError(String(e), [notStored("setting:" + key, { id: 0, text: wanted === null ? "?" + at : "=" + wanted }, String(e), at)]);
      },
    );
    return noted;
  };
  return { value: typeof row?.value === "string" ? (row.value as string) : null, loading, save };
}

/**
 * Like useLoad, but the result is null until the one for the current `key`
 * arrives: when `key` changes (another period, filter, day), the previous
 * result is never shown in the meantime. Reloads when `tables` change.
 * Used by: features/diary/Diary (DayEditor), features/home/widgets/ledger (dashboard, subscriptions).
 */
export function useKeyedLoad<T>(key: string, fn: () => Promise<T>, tables: Table[]): T | null {
  const { data } = useLoad(() => fn().then((d) => ({ key, d })), [key], tables);
  return data && data.key === key ? data.d : null;
}

/**
 * Count, sum and first/last day over every row the query matches; null until
 * the first result. While the figures for a changed query or newer data are
 * computed, the previous ones stay with `stale: true` (draw them dimmed, never
 * act on them): clearing the line would make it and what follows jump.
 * `ok: false` when they could not be computed.
 */
export function useStats(table: Table, query: Query, sum: string, span: string) {
  // `tick` counts writes to the table; it is part of `key`, so a result is only
  // shown if it was computed after the latest write.
  const [tick, setTick] = useState(0);
  useEffect(() => onChange((t) => (t === table || t === "*") && setTick((n) => n + 1)), [table]);
  const key = JSON.stringify([table, query, sum, span, tick]);
  const { data } = useLoad(() => db.stats(table, query, sum, span).then((v) => ({ ok: true as const, ...v }), () => ({ ok: false as const })).then((d) => ({ key, d })), [key], []);
  return data && { ...data.d, stale: data.key !== key };
}

/** One choice in a user-editable list; `set_key` names the list it belongs to. */
export type OptionItem = Row & { set_key: string; label: string; color: string | null; sort: number; archived: number };

/**
 * One user-editable option set (설정 › 선택값: payment places, goal categories, ...),
 * with `ready` once it loaded (a filter waits for it, so it never briefly shows everything).
 */
export function useOptionSet(setKey: string) {
  const { rows, loading } = useRows<OptionItem>("option_items", {
    filters: [{ col: "set_key", op: "=", value: setKey }],
    order: [["sort", "asc"], ["id", "asc"]],
  });
  return { rows, ready: !loading };
}

/** The options of one set (see useOptionSet). */
export function useOptions(setKey: string) {
  return useOptionSet(setKey).rows;
}

// Every mounted autosave (`flush` writes its pending edit now, `dirty` = an
// edit not written yet), and every autosave write still running, so nothing
// is left behind when the data underneath goes away (a profile switch).
const autosaves = new Set<{ flush: () => Promise<unknown> | void; dirty: () => boolean; failed: () => boolean }>();
const autosaveWrites = new Set<Promise<unknown>>();

/** Something is still unsaved or being saved (see flushAllSaves). Used by: lib/profiles. */
export const savesPending = () => autosaveWrites.size > 0 || settingSaves.size > 0 || [...autosaves].some((a) => a.dirty());
/** An edit is still unsaved because its save failed (flushAllSaves tried it again once). Used by: lib/profiles. */
export const savesFailed = () => [...autosaves].some((a) => a.failed());

/**
 * Writes every pending autosave now, and waits until nothing is left to save:
 * no autosave edit unwritten, no autosave write running, no settings save
 * queued (useSettingRow). After a profile switch these would be refused, and
 * the last edits lost. Something saved while it waits (typing on, a setting
 * changed again) is waited for too.
 * Used by: lib/profiles (before switching or adding a profile, and before the window closes).
 */
export async function flushAllSaves() {
  // An edit whose save failed is tried again once per call (on the first pass), not until it works.
  for (let first = true; ; first = false) {
    await Promise.all([...autosaves].filter((a) => first || !a.failed()).map((a) => Promise.resolve(a.flush()).catch(() => undefined)));
    if (autosaveWrites.size) await Promise.allSettled([...autosaveWrites]);
    else if (settingSaves.size) await Promise.allSettled([...settingSaves.values()]);
    else if (![...autosaves].some((a) => a.dirty())) return;
  }
}

/**
 * For an input that hands its value on late (components/DayBox). `hold(v, send, pause)` keeps `v`
 * to be passed to `send` after `pause` ms (without one: only on `flush`); `flush()` passes it on
 * now; `drop()` forgets it. What waits is also passed on when the component closes and by
 * flushAllSaves. When `send` returns a write and it fails, the error shows as a toast, `onFail(v)`
 * is called and `v` waits again: the next flush tries once more, and a profile switch or closing
 * the window knows of it (savesFailed; lib/failedWrites once the input is gone) instead of
 * losing it silently.
 */
export function useLateValue<T>(onFail: (v: T) => void) {
  const failedCb = useRef(onFail);
  failedCb.current = onFail;
  const [late] = useState(() => {
    type Held = { v: T; send: (v: T) => unknown; timer?: number; failed?: boolean };
    let held: Held | null = null;
    let sent = 0;
    const owner = writeOwner();
    const drop = () => {
      window.clearTimeout(held?.timer);
      held = null;
    };
    const flush = () => {
      const w = held;
      drop();
      if (!w) return;
      const mine = ++sent;
      const t = owner.start();
      const r = w.send(w.v);
      if (!(r instanceof Promise)) return;
      const write = r.then(
        () => t.ok(),
        (e) => {
          toast(String(e), "error");
          t.fail(e);
          if (held || mine !== sent) return; // a newer value is on its way
          held = { v: w.v, send: w.send, failed: true };
          failedCb.current(w.v);
        },
      );
      autosaveWrites.add(write);
      void write.finally(() => autosaveWrites.delete(write));
      return write;
    };
    const hold = (v: T, send: (v: T) => unknown, pause?: number) => {
      drop();
      held = { v, send, timer: pause === undefined ? undefined : window.setTimeout(flush, pause) };
    };
    return { hold, flush, drop, dirty: () => !!held && !held.failed, failed: () => !!held?.failed };
  });
  // A layout effect: its clean-up runs before the one of a useAutosave around the input, which
  // then still saves the value handed on here.
  useLayoutEffect(() => {
    autosaves.add(late);
    return () => {
      autosaves.delete(late);
      void late.flush();
    };
  }, [late]);
  return late;
}

// A plain object of fields (a row being edited), as opposed to text or a list.
const isFields = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/**
 * Local edit buffer that writes back after the user pauses typing.
 * Flushes on unmount so nothing typed is lost when navigating away.
 *
 * `save` always gets the whole value. For a set of fields, that is the newest
 * outside value with only the fields edited since the edits began laid on top:
 * if the row changed underneath meanwhile (a Drive load, a merge), the fields
 * not edited keep the new content instead of being overwritten with what was
 * on screen. (Callers like the diary store the whole set as one JSON value, so
 * they must never get just the edited part.)
 *
 * Usage: `const [draft, setDraft, flush] = useAutosave(row, (v) => db.upsert(...))`.
 * Show and edit `draft`; `setDraft` works like a useState setter and (re)starts
 * the `delay` ms timer; `flush()` saves at once (e.g. before closing a dialog).
 * Values are compared by JSON text, so `value` may be a new object every render.
 */
export function useAutosave<T>(value: T, save: (v: T) => Promise<unknown> | void, delay = 500) {
  const [draft, setDraft] = useState<T>(value);
  const dirty = useRef(false);
  const latest = useRef(draft);
  // The outside value the edits started from, and the newest outside value.
  const base = useRef(value);
  const outside = useRef(value);
  // Always the caller's newest `save`, so the stable `flush` below never calls
  // an old one that captured stale variables.
  const saveRef = useRef(save);
  saveRef.current = save;
  const timer = useRef<number | undefined>(undefined);
  // The pending edit is one whose save failed (see flush): flushAllSaves tries
  // it once per call instead of waiting for it forever.
  const failed = useRef(false);
  // Edits not known to be stored yet (a save under way, or failed): the
  // fields of a set of fields, or `true` for any other value. Every save
  // carries them, and an outside change never replaces them.
  const unsaved = useRef<Set<string> | true | null>(null);
  // Which flush is the newest (only its success clears `unsaved`).
  const flushes = useRef(0);
  // This buffer's failed saves (see writeOwner): still known once it is closed.
  const [owner] = useState(() => writeOwner());
  // An outside change came while edits were not stored yet and could not be
  // merged (not a set of fields): taken when they are.
  const heldBack = useRef(false);

  // Adopt external changes only when the user is not mid-edit. With edits
  // not stored yet, a set of fields takes the other fields; any other value
  // waits.
  const ext = JSON.stringify(value);
  useEffect(() => {
    outside.current = value;
    // Mid-edit: the flush merges. A failed save waiting to be tried again is
    // not an edit under way: its other fields show the change now.
    if (dirty.current && !failed.current) return;
    let next = value;
    const keep = unsaved.current;
    if (keep) {
      const now = latest.current;
      // Taken once the save is stored (see flush).
      if (keep === true || !isFields(value) || !isFields(now)) return void (heldBack.current = true);
      const merged: Record<string, unknown> = { ...value };
      for (const k of keep) {
        if (k in now) merged[k] = now[k];
        else delete merged[k];
      }
      next = merged as T;
    }
    setDraft(next);
    latest.current = next;
    base.current = next;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ext]);

  const flush = useCallback(() => {
    window.clearTimeout(timer.current);
    if (!dirty.current) return;
    dirty.current = false;
    const now = latest.current;
    // Nothing left to save (edited, then put back): take the newest outside
    // value, which may have changed while the edit was pending.
    const adoptOutside = () => {
      setDraft(outside.current);
      latest.current = outside.current;
      base.current = outside.current;
    };
    if (now === base.current && !unsaved.current) return adoptOutside();
    let after: T = now;
    let keys: Set<string> | null = null;
    if (isFields(now) && isFields(base.current) && isFields(outside.current)) {
      const from = base.current;
      // Fields edited here: changed, added, or removed since the edits began,
      // and those whose earlier save is under way or failed.
      const all = new Set([...Object.keys(now), ...Object.keys(from)]);
      keys = new Set([...all].filter((k) => now[k] !== from[k]));
      if (unsaved.current instanceof Set) for (const k of unsaved.current) keys.add(k);
      if (keys.size === 0) return adoptOutside();
      const merged: Record<string, unknown> = { ...outside.current };
      for (const k of keys) {
        if (k in now) merged[k] = now[k];
        else delete merged[k];
      }
      after = merged as T;
      setDraft(after);
      latest.current = after;
    }
    // This save is now the newest content too: the parent may never re-read it
    // (the diary keeps showing the entry it loaded), and the next save must
    // still build on it.
    base.current = after;
    outside.current = after;
    failed.current = false;
    unsaved.current = keys ?? true;
    const mine = ++flushes.current;
    const t = owner.start();
    const write = Promise.resolve(saveRef.current(after)).then(
      () => {
        t.ok();
        // Stored (a newer save, under way, carries these edits too and decides).
        if (mine !== flushes.current) return;
        unsaved.current = null;
        // An outside change held back meanwhile is shown now, unless typing
        // goes on (then the next flush merges it). Read before this save, it
        // is replaced right after by the reload this save causes.
        if (heldBack.current && !dirty.current) {
          heldBack.current = false;
          setDraft(outside.current);
          latest.current = outside.current;
          base.current = outside.current;
        }
      },
      (e) => {
        toast(String(e), "error");
        t.fail(e);
        // A newer save carries these edits (it includes `unsaved`): it decides.
        if (mine !== flushes.current) return;
        // Not stored: they stay in `unsaved` (kept through a sync, carried by
        // the next save) and count as pending again, so the next flush (an
        // edit, leaving, flushAllSaves) tries again.
        if (dirty.current) return;
        dirty.current = true;
        failed.current = true;
      },
    );
    // Known to flushAllSaves until it has finished.
    autosaveWrites.add(write);
    write.finally(() => autosaveWrites.delete(write));
    return write;
  }, [owner]);

  const update = useCallback(
    (v: T | ((p: T) => T)) => {
      // Worked out here, not inside setDraft: for a component being closed React never runs that,
      // and an edit handed on at that moment (components/DayBox) would not be saved.
      const next = typeof v === "function" ? (v as (p: T) => T)(latest.current) : v;
      latest.current = next;
      setDraft(next);
      dirty.current = true;
      failed.current = false;
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(flush, delay);
    },
    [delay, flush],
  );

  // Register for flushAllSaves; on unmount, save what is still pending.
  useEffect(() => {
    const entry = { flush, dirty: () => dirty.current && !failed.current, failed: () => failed.current };
    autosaves.add(entry);
    return () => {
      autosaves.delete(entry);
      flush();
    };
  }, [flush]);
  return [draft, update, flush] as const;
}

/** Today's date, which changes at midnight or when the app comes back to the front on another day. Used by: components/Period, features (daily, home widgets). */
export function useToday() {
  const [t, setT] = useState(today);
  useEffect(() => {
    const check = () => setT(today());
    const timer = window.setInterval(check, 20000);
    document.addEventListener("visibilitychange", check);
    window.addEventListener("focus", check);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", check);
      window.removeEventListener("focus", check);
    };
  }, []);
  return t;
}

/**
 * `fn` as a button's handler that runs once at a time: a double tap or a held
 * Enter while it is still running starts nothing and gets the promise of the run
 * under way (so a caller can wait for it). Released when it ends, failed or not.
 */
export function useOnce<T>(fn: () => Promise<T>) {
  const running = useRef<Promise<T> | null>(null);
  return (): Promise<T> =>
    (running.current ??= fn().finally(() => {
      running.current = null;
    }));
}

/**
 * Draws a view only when all of it is there. Its parts come from several
 * queries that finish one by one; drawn as they arrive, the page would jump for
 * each. `ready` = every part belongs to `key`. Until then the previous key's
 * view is returned with `stale: true` (make it `inert`: it is not the one the
 * header names), or null before the first one. Once a key was ready, its later
 * reloads (after an edit) are drawn as they come.
 * Used by: features (calendar, timetable, diary, work).
 */
export function useSettled<T>(key: string, view: T, ready: boolean): { view: T | null; stale: boolean } {
  const last = useRef<{ key: string; view: T } | null>(null);
  if (ready || last.current?.key === key) last.current = { key, view };
  return { view: last.current?.view ?? null, stale: !!last.current && last.current.key !== key };
}

/** Whether CSS media query `q` matches now (e.g. "(max-width: 720px)"); re-renders when it flips. */
export function useMediaQuery(q: string) {
  const [m, setM] = useState(() => window.matchMedia(q).matches);
  useEffect(() => {
    const mq = window.matchMedia(q);
    const h = () => setM(mq.matches);
    mq.addEventListener("change", h);
    return () => mq.removeEventListener("change", h);
  }, [q]);
  return m;
}
