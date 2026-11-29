import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";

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
    return () => {
      off.then((f) => f());
    };
  }, [name]);
}
