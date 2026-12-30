import { onBackButtonPress } from "@tauri-apps/api/app";
import { invoke, PluginListener } from "@tauri-apps/api/core";
import { isAndroid } from "./platform";
import { readStore, removeStore, writeStore } from "./storage";

/*
 * Android's back button (or back swipe) while something lies over the page: it
 * closes that instead of leaving the page. Listened to only while a layer is
 * open, so without one the button keeps what Android and Tauri do with it
 * (the page before, then out of the app).
 *
 * The native side keeps a listener when the page reloads (another account, a stale
 * screen) with a layer still open: the button would then only call a page that is
 * gone. So its id is kept for the session, and the new page takes it back first.
 */
const KEPT = "back-listener";
let wanted = false;
let press = () => {};
let listener: PluginListener | null = null;
// One change after another: a layer can close before its listener is registered.
let work: Promise<void> = isAndroid ? dropOld() : Promise.resolve();

/** `on`: a layer is open now; `close` closes the topmost. Used by: components/ui (useEscLayer). */
export function followBackButton(on: boolean, close: () => void) {
  if (!isAndroid) return;
  wanted = on;
  press = close;
  work = work.then(sync, sync);
}

async function dropOld() {
  const id = readStore("session", KEPT);
  if (id === null) return;
  removeStore("session", KEPT);
  await invoke("plugin:app|remove_listener", { event: "back-button", channelId: Number(id) }).catch(() => {});
}

async function sync() {
  if (wanted && !listener) {
    listener = await onBackButtonPress(() => press());
    writeStore("session", KEPT, String(listener.channelId));
  }
  else if (!wanted && listener) {
    const l = listener;
    listener = null;
    await l.unregister();
    removeStore("session", KEPT);
  }
}
