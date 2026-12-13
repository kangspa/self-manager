import { useCallback, useEffect, useRef, useState } from "react";
import { db, onChange, Query, Row, Table } from "./api";
import { toast } from "../components/ui";

/*
 * Data hooks shared by all pages: reading rows that stay fresh by themselves,
 * and saving edits a moment after the user stops typing.
 *
 *   useRows / useLoad / useStats  read, and re-read when lib/api announces a
 *                                 change to a table they depend on
 *   useOptionSet / useOptions     the user-editable choice lists (option_items)
 *   useAutosave                   edit buffer + debounced save + flush on leave
 *   useMediaQuery                 a CSS media query as a live boolean
 *
 * Read errors show as a toast instead of throwing, so a page still renders.
 */

/**
 * Rows of one table, reloaded whenever that table is written anywhere in the app.
 * `extraTables`: also reload when these change (e.g. rows that show data joined
 * from another table). Returns:
 *   rows     the latest result ([] until the first load)
 *   setRows  replace them locally (optimistic update before a save lands)
 *   loading  true until the first load finished
 *   reload   re-read now
 *   fresh    false while a changed `query` is still loading (rows are the old query's)
 * The query is compared by its JSON text, so passing a new but equal object
 * each render does not trigger a reload.
 */
export function useRows<T extends Row = Row>(table: Table, query?: Query, extraTables: Table[] = []) {
  const [rows, setRows] = useState<T[]>([]);
  const [loading, setLoading] = useState(true);
  const key = JSON.stringify(query ?? {});
  // Which query the rows came from: `fresh` is false while another one loads.
  const [loadedKey, setLoadedKey] = useState<string | null>(null);
  // Numbers each request: only the newest one may store its result, so a slow
  // older answer can never overwrite a newer one.
  const seq = useRef(0);
  const reload = useCallback(async () => {
    const my = ++seq.current;
    try {
      const r = await db.list<T>(table, query);
      if (my === seq.current) {
        setRows(r);
        setLoadedKey(key);
      }
    } catch (e) {
      toast(String(e), "error");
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
  return { rows, setRows, loading, reload, fresh: loadedKey === key };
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

/**
 * Count, sum and first/last day over every row the query matches. null while
 * the figures for this exact query and the current data are computed (never
 * the previous ones); `ok: false` when they could not be.
 */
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
    const write = async () => {
      const cur = (await db.list("app_settings", { filters: [{ col: "key", op: "=", value: key }], limit: 1 }))[0];
      const text = typeof value === "function" ? value(typeof cur?.value === "string" ? cur.value : null) : value;
      return db.upsert("app_settings", cur ? { id: cur.id, value: text } : { key, value: text });
    };
    // Wait for this key's previous save (even a failed one), then write.
    const next = (settingSaves.get(key) ?? Promise.resolve()).catch(() => undefined).then(write);
    settingSaves.set(key, next);
    const forget = () => settingSaves.get(key) === next && settingSaves.delete(key);
    next.then(forget, forget);
    return next;
  };
  return { value: typeof row?.value === "string" ? (row.value as string) : null, loading, save };
}

/**
 * Like useLoad, but the result is null until the one for the current `key`
 * arrives: when `key` changes (another period, filter, day), the previous
 * result is never shown in the meantime. Reloads when `tables` change.
 * Used by: useStats, features/diary/Diary (DayEditor), features/home/widgets/ledger (dashboard, subscriptions).
 */
export function useKeyedLoad<T>(key: string, fn: () => Promise<T>, tables: Table[]): T | null {
  const { data } = useLoad(() => fn().then((d) => ({ key, d })), [key], tables);
  return data && data.key === key ? data.d : null;
}

export function useStats(table: Table, query: Query, sum: string, span: string) {
  // `tick` counts writes to the table; it is part of `key`, so a result is only
  // shown if it was computed after the latest write.
  const [tick, setTick] = useState(0);
  useEffect(() => onChange((t) => (t === table || t === "*") && setTick((n) => n + 1)), [table]);
  const key = JSON.stringify([table, query, sum, span, tick]);
  return useKeyedLoad(key, () => db.stats(table, query, sum, span).then((v) => ({ ok: true as const, ...v }), () => ({ ok: false as const })), []);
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

/**
 * Writes every pending autosave now, and waits until nothing is left to save:
 * no autosave edit unwritten, no autosave write running, no settings save
 * queued (useSettingRow). After a profile switch these would be refused, and
 * the last edits lost. Something saved while it waits (typing on, a setting
 * changed again) is waited for too.
 * Used by: lib/profiles (before switching or adding a profile).
 */
/** Something is still unsaved or being saved (see flushAllSaves). Used by: lib/profiles. */
export const savesPending = () => autosaveWrites.size > 0 || settingSaves.size > 0 || [...autosaves].some((a) => a.dirty());
/** An edit is still unsaved because its save failed (flushAllSaves tried it again once). Used by: lib/profiles. */
export const savesFailed = () => [...autosaves].some((a) => a.failed());

export async function flushAllSaves() {
  // An edit whose save failed is tried again once per call (on the first pass), not until it works.
  for (let first = true; ; first = false) {
    await Promise.all([...autosaves].filter((a) => first || !a.failed()).map((a) => Promise.resolve(a.flush()).catch(() => undefined)));
    if (autosaveWrites.size) await Promise.allSettled([...autosaveWrites]);
    else if (settingSaves.size) await Promise.allSettled([...settingSaves.values()]);
    else if (![...autosaves].some((a) => a.dirty())) return;
  }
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
    const write = Promise.resolve(saveRef.current(after)).then(
      () => {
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
  }, []);

  const update = useCallback(
    (v: T | ((p: T) => T)) => {
      setDraft((prev) => {
        const next = typeof v === "function" ? (v as (p: T) => T)(prev) : v;
        latest.current = next;
        return next;
      });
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
