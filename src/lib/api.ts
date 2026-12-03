import { invoke as coreInvoke, InvokeArgs, InvokeOptions } from "@tauri-apps/api/core";
import { writeStore } from "./storage";
import { isAndroid } from "./platform";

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

/**
 * Calls Rust command `cmd` with `args` and resolves to its return value
 * (like an RPC; a Rust `Err` becomes a rejected Promise, i.e. a thrown error
 * after `await`). Adds `profileToken` to plain-object args. If the backend
 * answers with SCREEN_STALE (the user switched account in another window),
 * the whole screen reloads on the new account.
 */
async function invoke<T>(cmd: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
  const plain = args === undefined || (typeof args === "object" && !ArrayBuffer.isView(args) && !(args instanceof ArrayBuffer) && !Array.isArray(args));
  // Binary chunks (recording, upload) go as they are; those commands take no profile.
  const withScreen = plain ? { ...(args as Record<string, unknown> | undefined), profileToken: await screenProfile } : args;
  return coreInvoke<T>(cmd, withScreen, options).catch((e) => {
    // This screen belongs to the previous account: start over on the current one.
    if (String(e).includes(SCREEN_STALE)) {
      // Which profile comes next is unknown here: the reloaded screen starts on
      // default screen preferences, never on this profile's (see uiPrefs).
      writeStore("local", "ui.profile", "?");
      location.reload();
    }
    throw e;
  });
}

/** One DB row as a loose dictionary (column name -> value); every table has an `id`. */
export type Row = Record<string, any> & { id: number };

/**
 * A list query, turned into SQL by Rust (db_list): `filters` are ANDed
 * WHERE conditions, `search` is a text search, `order` is ORDER BY pairs.
 * Op "null"/"notnull" need no value; "in" takes an array.
 */
export type Filter = { col: string; op: "=" | "!=" | "<" | "<=" | ">" | ">=" | "like" | "null" | "notnull" | "in"; value?: unknown };
export type Query = {
  filters?: Filter[];
  search?: string;
  order?: [string, "asc" | "desc"][];
  limit?: number;
  offset?: number;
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
function tracked<T>(p: Promise<T>): Promise<T> {
  calls.add(p);
  const done = () => calls.delete(p);
  p.then(done, done);
  return p;
}
/** A database call started from this screen is still running. Used by: lib/profiles. */
export const dbPending = () => calls.size > 0;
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
    const r = await tracked(invoke<T>("db_upsert", { table, row }));
    notifyChange(table);
    return r;
  },
  async remove(table: Table, id: number) {
    await tracked(invoke("db_delete", { table, id }));
    notifyChange(table);
  },
  /** Several upserts (`row`) and deletes (`delete: id`) in one transaction; all or nothing. */
  async bulk(ops: { table: Table; row?: Record<string, unknown>; delete?: number }[]) {
    const r = await tracked(invoke<Row[]>("db_bulk", { ops }));
    new Set(ops.map((o) => o.table)).forEach((t) => notifyChange(t));
    return r;
  },
};

/** One per Google account; each has its own data (see src-tauri/src/profiles.rs). */
export type ProfileInfo = { id: string; email: string | null; picture: string | null; logged_in: boolean; active: boolean; default: boolean };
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
export type ModelKind = "stt" | "llm";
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
/**
 * How one app's notifications are read (notif.rs `Rule`; every field may be
 * missing = empty). Regexes: `match_regex` must match or the notification is
 * ignored; the first capture group of `amount_regex` / `name_regex` is the
 * amount / name; `date_regex` groups 1 and 2 are the month and day.
 * `name_source` "auto" | "title" | "text" | "regex"; `date_source` "auto" | "posted".
 * `title_one_line`: a line break in the title becomes a space (set by the
 * bank presets, kept when one is copied and edited).
 */
export type ParseRule = { match_regex?: string; include?: string; exclude?: string; amount_regex?: string; name_regex?: string; name_source?: string; date_source?: string; date_regex?: string; title_one_line?: boolean };
/** The rule editor's test: the reading (null = goes to 무시함) and the regex fields that do not compile. */
export type NotifPreview = { parsed: Parsed | null; errors: string[] };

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
  dailyView: (from: string, to: string) => invoke<Record<string, { planned: number[]; logs: Row[] }>>("daily_view", { from, to }),
  /** `pkg`: the app, so a bank app's built-in rule applies when `rule` is empty. */
  notifPreview: (rule: unknown, title: string, text: string, pkg?: string) => invoke<NotifPreview>("notif_preview", { rule, title, text, package: pkg ?? null }),
  /** The built-in rule of a bank app, or null (the app has none). */
  notifPreset: (pkg: string) => invoke<ParseRule | null>("notif_preset", { package: pkg }),
  /** Once per database: moves stored non-payments (ads, deposits, notices) to 무시함; returns how many. */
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
  notifSync: async () => {
    const n = await invoke<number>("notif_sync");
    if (n) {
      notifyChange("expenses");
      notifyChange("notif_inbox");
    }
    return n;
  },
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
  profileAdd: () => invoke<string>("profile_add"),
  profileRemove: (id: string) => invoke("profile_remove", { id }),
  gcalSync: async () => {
    const r = await invoke<{ pushed: number; pulled: number; deleted: number }>("gcal_sync");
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
  meetingImport: (id: number, path: string) => invoke<Row>("meeting_import", { id, path }),
  meetingTranscribe: (id: number) => invoke<Row>("meeting_transcribe", { id }),
  meetingSummarize: (id: number) => invoke<Row>("meeting_summarize", { id }),
  meetingDelete: async (id: number) => {
    await invoke("meeting_delete", { id });
    notifyChange("meetings");
  },
  meetingCancel: (id: number) => invoke("meeting_cancel", { id }),
  attList: (ownerTable: Table, ownerId: number) => invoke<Attachment[]>("att_list", { ownerTable, ownerId }),
  /** Streams a picked file to Rust in 4MB chunks (same path on PC and Android). */
  async attUpload(ownerTable: Table, ownerId: number, file: File, onProgress?: (p: number) => void) {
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
  },
  attOpen: (id: number) => invoke("att_open", { id }),
  /** Saves a copy: PC asks where; Android puts it in Download. The place, or null if cancelled. */
  async attExport(a: { id: number; name: string }) {
    if (isAndroid) return invoke<string>("att_export", { id: a.id, dest: null });
    const { save } = await import("@tauri-apps/plugin-dialog");
    const dest = await save({ defaultPath: a.name });
    return dest ? invoke<string>("att_export", { id: a.id, dest }) : null;
  },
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
   */
  chatSend: (session: number | null, text: string, web: boolean) => invoke<{ session: number; message: ChatMessage }>("chat_send", { session, text, web }),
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
