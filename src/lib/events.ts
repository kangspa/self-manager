import { useEffect, useRef } from "react";
import { emit, listen } from "@tauri-apps/api/event";

// Settles once every subscription asked for so far is in place.
let subscribed: Promise<unknown> = Promise.resolve();

/**
 * Calls `handler(payload)` each time Rust emits the event `name`
 * (`app.emit("<name>", payload)` in src-tauri/src), while the calling screen
 * is shown; the subscription ends when it closes. The newest `handler` is
 * always used, so it may read the screen's current values without
 * re-subscribing.
 *
 * Used by: app/backendEvents, app/SyncConflict, app/ProfileSwitcher,
 * features/work/AiNote, features/settings (AiSection, FileSyncCard, SyncSection).
 */
export function useTauriEvent<T = unknown>(name: string, handler: (payload: T) => void) {
  const latest = useRef(handler);
  latest.current = handler;
  useEffect(() => {
    // listen() resolves to its "unlisten" function.
    const off = listen<T>(name, (e) => latest.current(e.payload));
    const before = subscribed;
    subscribed = off.then(() => before, () => before);
    return () => {
      off.then((f) => f());
    };
  }, [name]);
}

/**
 * Tells Rust that the screens hear its events from now on. The sync of the start waits for this
 * (lib.rs `run`): its question about a conflict would otherwise be asked before anyone listens.
 * Used by: app/App, once at start.
 */
export function tellListening() {
  void subscribed.then(() => emit("listening"));
}
