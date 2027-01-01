import { invoke as coreInvoke, InvokeArgs, InvokeOptions } from "@tauri-apps/api/core";
import { writeStore } from "./storage";
import { isAndroid } from "./platform";
import { clientClock } from "./date";
import { notStored, removed, stored, WriteError, writeStarted } from "./failedWrites";

/*
 * The one door from the screen to the Rust backend.
 *
 * Every Rust command (#[tauri::command] in src-tauri/src) is called through
 * the private `invoke` below, which tags the call with this screen's profile.
 * Two objects wrap the commands for the rest of the app:
 *   - `db`:  generic row reads/writes on any table (list, get, upsert, ...).
 *   - `api`: one named function per special-purpose command (sync, AI, files...).
 * Every function that writes also calls `notifyChange(table)`, which tells all
 * `useRows` hooks (lib/hooks) reading that table to re-read: this is how a save
 * in one place refreshes every list on screen without a page reload.
 *
 * Used by: almost every page and lib/hooks; app/backendEvents fires
 * notifyChange("*") when the whole DB was replaced by sync.
 */

// The profile this screen shows, learned once when the screen loads and sent
// with every call; the backend requires it and refuses calls of a screen whose
// profile was switched away (see crate::hold). Fixed for the life of the
// screen: nothing later may make an old screen look current.
const screenProfile: Promise<string> = coreInvoke<{ active: string }>("profile_list").then((l) => l.active);
/** The profile this screen shows (see above). */
export const currentProfile = () => screenProfile;
const SCREEN_STALE = "다른 계정으로 바뀌어 이 화면의 요청은 처리하지 않았습니다.";
let staying = false;
/**
 * While `on`, a stale answer does not reload the screen: a reset goes through the
 * profiles one by one under its cover (lib/profiles resetApp) and comes back.
 */
export const stayOnScreen = (on: boolean) => void (staying = on);
/** Another profile may be the active one right now: nothing to read again or to tell. Used by: app/backendEvents. */
export const isStaying = () => staying;

/**
 * Calls Rust command `cmd` with `args` and resolves to its return value
 * (like an RPC; a Rust `Err` becomes a rejected Promise, i.e. a thrown error
 * after `await`). Adds `profileToken` to plain-object args. If the backend
 * answers with SCREEN_STALE (the user switched account in another window),
 * the whole screen reloads on the new account.
 */
function invoke<T>(cmd: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
  const call = send<T>(cmd, args, options);
  if (!SHORT_WRITES.has(cmd)) return call;
  // One "row" per command and what it is about. The newest choice replaces an
  // earlier one, except a text: a name or a typed notification only itself.
  const a = (args ?? {}) as Record<string, unknown>;
  // Storing a recording, bringing it back and throwing it away settle the same thing.
  const kind = cmd.startsWith("meeting_rec_") ? "meeting_rec" : cmd;
  const what = `${kind}:${a.id ?? a.session ?? a.inboxId ?? ""}`;
  // Not the moment it was typed: the same text added again later makes the first try good.
  const row = { id: 0, args: JSON.stringify(a, (k, v) => (k === "posted_at" ? undefined : v)) };
  const text = cmd === "chat_rename" || cmd === "notif_add_typed";
  const gone = cmd === "event_delete" ? "events" : cmd === "meeting_delete" ? "meetings" : cmd === "att_delete" ? "attachments" : null;
  return written(
    call,
    (at) => {
      stored(what, row, at, !text);
      if (gone) removed(gone, a.id as number);
    },
    (why, at) => [notStored(what, row, why, at)],
  );
}
/** Nothing of note `id`'s recording is left to store (the pieces recorder.ts could not send too). */
function recordingGone(id: number) {
  removed("recording", id);
  removed(`meeting_rec:${id}`, 0);
}
async function send<T>(cmd: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
  const plain = args === undefined || (typeof args === "object" && !ArrayBuffer.isView(args) && !(args instanceof ArrayBuffer) && !Array.isArray(args));
  // Binary chunks (recording, upload) go as they are; those commands take no profile.
  const withScreen = plain ? { ...(args as Record<string, unknown> | undefined), profileToken: await screenProfile } : args;
  return coreInvoke<T>(cmd, withScreen, options).catch((e) => {
    // This screen belongs to the previous account: start over on the current one.
    if (!staying && String(e).includes(SCREEN_STALE)) {
      // Which profile comes next is unknown here: the reloaded screen starts on
      // default screen preferences, never on this profile's (see uiPrefs).
      writeStore("local", "ui.profile", "?");
      location.reload();
    }
    throw e;
  });
}

/** Rust db.rs ROW_CHANGED: a `db.bulk` step's `expect` no longer held. */
const ROW_CHANGED = "다른 곳에서 먼저 바뀐 내용이 있어 저장하지 않았습니다.";
export const isRowChanged = (e: unknown) => String(e).includes(ROW_CHANGED);

/** One DB row as a loose dictionary (column name -> value); every table has an `id`. */
export type Row = Record<string, any> & { id: number };

/**
 * A list query, turned into SQL by Rust (db_list): `filters` are ANDed
 * WHERE conditions, `search` is a text search, `order` is ORDER BY pairs.
 * Op "null"/"notnull" need no value; "in" takes an array.
 * `omit`: large columns the rows come without; `has_<column>` (1/0) tells whether one is filled.
 * Such a row must never be written back whole.
 */
export type Filter = { col: string; op: "=" | "!=" | "<" | "<=" | ">" | ">=" | "like" | "null" | "notnull" | "in"; value?: unknown };
export type Query = {
  filters?: Filter[];
  search?: string;
  order?: [string, "asc" | "desc"][];
  limit?: number;
  offset?: number;
  omit?: string[];
};

/** The tables the generic `db.*` calls may touch (Rust checks the same list). */
export type Table =
  | "option_items" | "memos" | "tasks" | "expenses" | "subscriptions" | "notif_apps" | "notif_inbox"
  | "goals" | "goal_notes" | "diary_templates" | "diary_entries" | "daily_presets" | "daily_rules"
  | "daily_logs" | "events" | "projects" | "work_logs" | "meetings" | "attachments" | "app_settings" | "bookings";

// ---- change bus: every write notifies hooks that read the same table ----
// (EventTarget is the browser's built-in publish/subscribe object.)
const bus = new EventTarget();
/** Announces that `table` changed; "*" means every table (whole DB replaced). */
export function notifyChange(table: Table | "*") {
  bus.dispatchEvent(new CustomEvent("change", { detail: table }));
}
/**
 * Subscribes `fn` to change announcements; returns the unsubscribe function
 * (handy as a useEffect cleanup). Used by: lib/hooks, lib/uiPrefs,
 * components/Attachments, components/RichEditor, features/settings
 * (FileSyncCard, SyncSection).
 */
export function onChange(fn: (table: string) => void) {
  const h = (e: Event) => fn((e as CustomEvent).detail);
  bus.addEventListener("change", h);
  return () => bus.removeEventListener("change", h);
}

// Android's WebView cannot carry binary IPC bodies (Tauri falls back to
// postMessage), so binary chunks travel as base64 there.
function toB64(bytes: Uint8Array) {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}
const binaryBody = (bytes: Uint8Array): any => (isAndroid ? { b64: toB64(bytes) } : bytes);

// Database calls still running (reads and writes), so a profile switch can
// wait for every one of them, wherever it was started. Reads count too: an
// action that reads first and then writes (e.g. "기본으로" on a diary template)
// has not started its write yet while its read runs.
const calls = new Set<Promise<unknown>>();
// How many of them failed since the screen loaded (see dbFailures).
let failures = 0;
function tracked<T>(p: Promise<T>, failed: (e: unknown) => void = () => failures++): Promise<T> {
  calls.add(p);
  p.then(
    () => calls.delete(p),
    (e) => {
      calls.delete(p);
      failed(e);
    },
  );
  return p;
}
// A tracked write: `ok` / `failed` note what became of it (lib/failedWrites). What
// `failed` noted goes with the error; null = not noted, the error stays as it is.
function written<T>(p: Promise<T>, ok: (at: number) => void, failed: (why: string, at: number) => WriteError["missing"] | null): Promise<T> {
  const at = writeStarted();
  const noting = p.then(
    (r) => {
      ok(at);
      return r;
    },
    (e) => {
      const missing = failed(String(e), at);
      throw missing ? new WriteError(String(e), missing) : e;
    },
  );
  return tracked(noting, () => undefined);
}
// Settings are noted where they are saved: lib/hooks useSettingRow; lib/uiPrefs keeps unsent ones itself.
const noted = (table: Table) => table !== "app_settings";
const DELETE = "(delete)";
/** Closing the window and changing the account wait for `p` (see settleDb). Used by: features/work/recordings. */
export const waitedFor = <T>(p: Promise<T>) => tracked(p, () => undefined);
// Quick writes that do not go through `db` below. The long jobs (sync, models,
// AI) are not here: nothing waits for those.
const SHORT_WRITES = new Set([
  "work_move", "notif_register", "notif_add_typed", "event_delete", "meeting_delete", "meeting_rec_stop", "meeting_rec_recover", "meeting_rec_discard", "att_delete", "att_set_limit",
  "chat_rename", "chat_delete", "chat_set_web", "device_set_llm", "device_set_stt", "sync_set_auto",
]);
/** A database call started from this screen is still running. Used by: lib/profiles. */
export const dbPending = () => calls.size > 0;
/**
 * Grows with every such call that failed and is not a write noted in
 * lib/failedWrites (so a read): compared before and after, it tells whether one
 * did in between. Used by: lib/profiles.
 */
export const dbFailures = () => failures;
/** Waits until no database call is running (new ones started meanwhile too). Used by: lib/profiles. */
export async function settleDb() {
  while (calls.size) await Promise.allSettled([...calls]);
}

/**
 * Generic table access. `<T extends Row = Row>` lets a caller name the row
 * shape it expects (a type hint only; nothing is checked at run time).
 * Writes (upsert/remove/bulk) announce the change; reads do not.
 */
export const db = {
  /** Rows of `table` matching `query` (see Query). */
  list: <T extends Row = Row>(table: Table, query?: Query) => tracked(invoke<T[]>("db_list", { table, query })),
  /** Count, sum of `sum` and first/last `span` day over every row the query matches (lists stop at 5000). */
  stats: (table: Table, query: Query, sum: string, span: string) =>
    tracked(invoke<{ count: number; sum: number; first: string | null; last: string | null }>("db_stats", { table, query, sum, span })),
  get: <T extends Row = Row>(table: Table, id: number) => tracked(invoke<T | null>("db_get", { table, id })),
  /** Insert (no `id`) or update (with `id`, only the given columns); returns the saved row (null if it was deleted meanwhile). */
  async upsert<T extends Row = Row>(table: Table, row: Partial<T> & Record<string, unknown>): Promise<T> {
    const r = await written(
      invoke<T>("db_upsert", { table, row }),
      (at) => stored(table, row, at),
      (why, at) => (noted(table) ? [notStored(table, row, why, at)] : null),
    );
    notifyChange(table);
    return r;
  },
  async remove(table: Table, id: number) {
    await written(invoke("db_delete", { table, id }), () => removed(table, id), (why, at) => [notStored(table, { id, [DELETE]: 1 }, why, at)]);
    notifyChange(table);
  },
  /**
   * Several upserts (`row`) and deletes (`delete: id`) in one transaction; all
   * or nothing. `expect` (column -> value): that step's row must still hold
   * these values, else nothing is written and it throws ROW_CHANGED (see
   * isRowChanged) - for writes computed from an earlier read.
   */
  async bulk(ops: { table: Table; row?: Record<string, unknown>; delete?: number; expect?: Record<string, unknown> }[]) {
    const r = await written(
      invoke<Row[]>("db_bulk", { ops }),
      (at) => ops.forEach((o) => (o.delete !== undefined ? removed(o.table, o.delete) : stored(o.table, o.row ?? {}, at))),
      (why, at) => ops.filter((o) => noted(o.table)).map((o) => notStored(o.table, o.delete !== undefined ? { id: o.delete, [DELETE]: 1 } : (o.row ?? {}), why, at)),
    );
    new Set(ops.map((o) => o.table)).forEach((t) => notifyChange(t));
    return r;
  },
};

async function uploadFile(ownerTable: Table, ownerId: number, file: File, onProgress?: (p: number) => void) {
  const token = await invoke<string>("att_begin", { ownerTable, ownerId, name: file.name, mime: file.type || null });
  try {
    const CHUNK = (isAndroid ? 2 : 4) * 1024 * 1024;
    for (let off = 0; off < file.size; off += CHUNK) {
      const buf = new Uint8Array(await file.slice(off, off + CHUNK).arrayBuffer());
      await invoke("att_chunk", binaryBody(buf), { headers: { "x-upload": token } });
      onProgress?.(Math.min(1, (off + CHUNK) / Math.max(1, file.size)));
    }
    const row = await invoke<Row>("att_finish", { token });
    notifyChange("attachments");
    return row;
  } catch (e) {
    await invoke("att_cancel", { token }).catch(() => {});
    throw e;
  }
}

/** One per Google account; each has its own data (see src-tauri/src/profiles.rs). */
export type ProfileInfo = { id: string; email: string | null; picture: string | null; logged_in: boolean; active: boolean; default: boolean };
/** One account in the reset dialog (reset.rs). `local_only` = files that are not on Drive. */
export type ResetAccount = { id: string; email: string | null; logged_in: boolean; local_only: number; empty: boolean };
export type ProfileList = { active: string; profiles: ProfileInfo[] };

export type SyncStatus = {
  auto_saved_at: number;
  manual_saved_at: number | null;
  manual_local_modified: number | null;
  /** The login this status belongs to. */
  session: number;
  drive: { id: string; modified_time: string | null; size: string | null; local_modified: number | null; device: string | null } | null;
  drive_error: string | null;
  synced_local_modified: number | null;
  last_backup_at: number | null;
  last_load_at: number | null;
  auto_backup: boolean;
  auto_load: boolean;
  logged_in: boolean;
  email: string | null;
  unsynced: boolean;
};

export interface ResetPreview { accounts: ResetAccount[]; links: string[] }

export type LlmConfig = { model: string };
export type SttConfig = { model: string; language: string; threads: number };
export type DeviceSettings = {
  llm: LlmConfig;
  stt: SttConfig;
  google: { email: string | null; env_client: boolean };
  gcal_last_sync: number | null;
  platform: "android" | "desktop";
  ai_enabled: boolean;
  models_size: number;
  /** This device's total memory (bytes; 0 if unknown). */
  total_ram: number;
  data_dir: string;
};
export type ModelKind = "stt" | "llm" | "embed";
export type ModelInfo = { kind: ModelKind; file: string; label: string; note: string; size: number; installed: boolean; preset: boolean; partial: number; downloading: boolean; /** Estimated memory while it runs (bytes). */ ram: number };
export type SyncOutcome =
  | { kind: "nothing" | "uploaded" | "downloaded" | "remote_newer" }
  | { kind: "merged"; from_local: number; from_remote: number; conflicts: number }
  | { kind: "needs_choice"; local_saved_at: number; drive_saved_at: number | null; conflicts: number };

export type Attachment = Row & {
  owner_table: string; owner_id: number; role: string | null; name: string; mime: string | null; size: number; sha256: string;
  sync_mode: "auto" | "on" | "off";
  /** file is on this device */ local: boolean; path: string | null;
  /** effective: follows sync_mode, or the size limit when "auto" */ sync: boolean;
  on_drive: boolean; downloading: boolean;
};

/** What a notification reads as (notif.rs Parsed). `hint`: something to check before adding it. */
export type Parsed = { name: string; amount: number; purchased_at: string; cancel: boolean; hint?: string };
export type RawNotif = { package: string; title: string; text: string; posted_at: number };

export type ChatSession = { id: number; title: string; created_at: number; updated_at: number };
export type ChatTool = { name: string; label: string; note: string; links?: { title: string; url: string }[] };
export type ChatMessage = { id: number; role: "user" | "assistant"; content: string; tools: ChatTool[]; created_at: number };
/** Progress of the answer being made (the `chat-stream` event). */
export type ChatStream = { session: number; text: string; tools: ChatTool[]; status: string | null };

/**
 * Named wrappers for the special-purpose Rust commands (one line each, named
 * after the command). Those that change rows also announce the tables they touch.
 */
export const api = {
  /** Move a work item with its sub-items and AI notes to another project (one transaction). */
  async workMove(id: number, projectId: number | null) {
    await invoke("work_move", { id, projectId });
    notifyChange("work_logs");
    notifyChange("meetings");
  },
  expenseDashboard: (from: string, to: string, byPaid = false) => invoke<any>("expense_dashboard", { from, to, byPaid }),
  subscriptionSchedule: (from: string, to: string) => invoke<any[]>("subscription_schedule", { from, to }),
  /** The notifications of the day before a 정기 결제 is paid, over the next `days` days ("at" is local time); none when turned off. */
  subscriptionReminders: (days: number) => invoke<{ at: string; title: string; body: string }[]>("subscription_reminders", { days }),
  dailyView: (from: string, to: string) => invoke<Record<string, { planned: number[]; logs: Row[] }>>("daily_view", { from, to }),
  /** Once per database: moves stored notifications that are not withdrawal alerts to 무시함; returns how many. */
  notifResort: async () => {
    const n = await invoke<number>("notif_resort");
    if (n) notifyChange("notif_inbox");
    return n;
  },
  notifSuggest: (items: RawNotif[]) => invoke<(Parsed | null)[]>("notif_suggest", { items }),
  notifRegister: async (inboxId: number, expense: Record<string, unknown>) => {
    const r = await invoke<Row>("notif_register", { inboxId, expense });
    notifyChange("expenses");
    notifyChange("notif_inbox");
    return r;
  },
  /** "문구로 추가": true = waits in 확인 필요, false = went to 무시함; throws (with the reason) when not stored. */
  notifAddTyped: async (item: { package: string; title: string; text: string; posted_at: number }) => {
    const pending = await invoke<boolean>("notif_add_typed", { item });
    notifyChange("notif_inbox");
    return pending;
  },
  /** Imports what the phone collected; returns how many wait in 확인 필요. The screens refresh on `notif-imported` (app/backendEvents). */
  notifSync: () => invoke<number>("notif_sync"),
  native: <T = any>(cmd: "listApps" | "notificationAccess" | "openNotificationSettings" | "recentPackages") => invoke<T>("native_call", { cmd }),
  syncStatus: (withDrive: boolean) => invoke<SyncStatus>("sync_status", { withDrive }),
  manualSave: () => invoke<number>("sync_manual_save"),
  loadManual: () => invoke("sync_load_manual"),
  driveBackup: () => invoke<SyncOutcome>("sync_drive_backup"),
  /** prefer: which side wins where both changed the same data ("local" = auto-saved DB on this device). */
  syncNow: (prefer?: "local" | "remote") => invoke<SyncOutcome>("sync_now", { prefer: prefer ?? null }),
  driveLoad: () => invoke("sync_drive_load"),
  setAuto: (autoBackup: boolean, autoLoad: boolean) => invoke("sync_set_auto", { autoBackup, autoLoad }),
  googleLogin: () => invoke<string>("google_login"),
  googleLogout: () => invoke("google_logout"),
  profileList: () => invoke<ProfileList>("profile_list"),
  profileSwitch: (id: string) => invoke("profile_switch", { id }),
  /**
   * The answer to "save-before-close" (app/backendEvents): true = the window may go, false = it stays.
   * True without being asked closes it (the user chose to close unsaved).
   */
  closeReady: (saved: boolean) => invoke("close_ready", { saved }),
  profileAdd: () => invoke<string>("profile_add"),
  profileRemove: (id: string) => invoke("profile_remove", { id }),
  /** Every account on this device and what a reset means for it; `links` = folders and files that are links to another place, which a reset does not empty. */
  resetPreview: () => invoke<ResetPreview>("reset_preview"),
  /** Backs up `backedUp` (profile ids), logs out, then deletes this device's data by restarting the app. Throws = nothing deleted. */
  appReset: (backedUp: string[]) => invoke("app_reset", { backedUp }),
  gcalSync: async () => {
    const r = await invoke<{ pushed: number; pulled: number; deleted: number; failed: string[] }>("gcal_sync");
    notifyChange("events");
    return r;
  },
  eventDelete: async (id: number) => {
    await invoke("event_delete", { id });
    notifyChange("events");
  },
  deviceSettings: () => invoke<DeviceSettings>("device_settings"),
  setLlm: (llm: LlmConfig) => invoke("device_set_llm", { llm }),
  setStt: (stt: SttConfig) => invoke("device_set_stt", { stt }),
  /** Returns the recording's token, which every chunk of it must carry. */
  recStart: (id: number) => invoke<string>("meeting_rec_start", { id }),
  recAppend: (id: number, token: string, pcm: Uint8Array) => invoke("meeting_rec_append", binaryBody(pcm), { headers: { "x-meeting-id": String(id), "x-rec-token": token } }),
  recStop: (id: number) => invoke<Row>("meeting_rec_stop", { id }),
  /** Makes a recording that was cut off (see meetingHere) the note's audio, in place of what it has. */
  recRecover: async (id: number) => {
    await invoke<Row>("meeting_rec_recover", { id });
    notifyChange("meetings");
    notifyChange("attachments");
  },
  /** Deletes that recording instead; the note keeps what it has. */
  recDiscard: async (id: number) => {
    await invoke("meeting_rec_discard", { id });
    recordingGone(id);
    notifyChange("meetings");
  },
  /** Only this device knows: is work on the note going on here, and how long is a recording that was cut off (null: none). */
  meetingHere: (id: number) => invoke<{ running: boolean; leftover_sec: number | null }>("meeting_here", { id }),
  meetingImport: (id: number, path: string) => invoke<Row>("meeting_import", { id, path }),
  meetingTranscribe: (id: number) => invoke<Row>("meeting_transcribe", { id }),
  meetingSummarize: (id: number) => invoke<Row>("meeting_summarize", { id }),
  meetingDelete: async (id: number) => {
    await invoke("meeting_delete", { id });
    recordingGone(id);
    notifyChange("meetings");
  },
  meetingCancel: (id: number) => invoke("meeting_cancel", { id }),
  attList: (ownerTable: Table, ownerId: number) => invoke<Attachment[]>("att_list", { ownerTable, ownerId }),
  /**
   * Streams a picked file to Rust in 4MB chunks (same path on PC and Android).
   * Tracked: the text it is put into is saved only after it, so closing waits.
   */
  attUpload: (ownerTable: Table, ownerId: number, file: File, onProgress?: (p: number) => void) => {
    const row = { ownerTable, ownerId, name: file.name, size: file.size };
    return written(uploadFile(ownerTable, ownerId, file, onProgress), (at) => stored("file", row, at), (why, at) => [notStored("file", row, why, at)]);
  },
  attOpen: (id: number) => invoke("att_open", { id }),
  /**
   * Saves a copy: PC asks where (Rust shows the dialog); Android puts it in
   * Download. `open`: then opens it in the default app. The place, or null if
   * cancelled.
   */
  attExport: (a: { id: number }, open = false) => invoke<string | null>("att_export", { id: a.id, open }),
  async attDelete(id: number) {
    await invoke("att_delete", { id });
    notifyChange("attachments");
  },
  attSummary: () => invoke<{ files: number; synced: number; synced_bytes: number; local_only: number; not_here: number; limit_mb: number }>("att_summary"),
  async attSetLimit(mb: number) {
    await invoke("att_set_limit", { mb });
    notifyChange("attachments");
  },
  filesSync: () => invoke<{ uploaded: number; downloaded: number; removed_from_drive: number; failed: string[] }>("files_sync"),
  models: () => invoke<ModelInfo[]>("models_list"),
  chatSessions: () => invoke<ChatSession[]>("chat_sessions"),
  chatMessages: (session: number) => invoke<ChatMessage[]>("chat_messages", { session }),
  /**
   * Waits for the whole answer; progress comes as `chat-stream` events.
   * `session` null starts a new conversation.
   * `web`: the chatbot may search and read the internet for this answer.
   * Also sends this device's local time and zone (lib/date `clientClock`):
   * the answer's "today" and "now".
   */
  chatSend: (session: number | null, text: string, web: boolean) => {
    const clock = clientClock();
    return invoke<{ session: number; message: ChatMessage }>("chat_send", { session, text, web, clientNow: clock.now, clientTz: clock.zone });
  },
  chatCancel: () => invoke("chat_cancel"),
  /** The 🌐 switch; takes effect at once, also for the answer being made. */
  chatSetWeb: (on: boolean) => invoke("chat_set_web", { on }),
  chatRename: (session: number, title: string) => invoke("chat_rename", { session, title }),
  chatDelete: (session: number) => invoke("chat_delete", { session }),
  modelDownload: (kind: ModelKind, file?: string, url?: string) => invoke<string>("model_download", { kind, file: file ?? null, url: url ?? null }),
  modelCancel: (file: string) => invoke("model_cancel", { file }),
  modelDelete: (kind: ModelKind, file: string) => invoke("model_delete", { kind, file }),
  modelImport: (kind: ModelKind, path: string) => invoke<string>("model_import", { kind, path }),
};
