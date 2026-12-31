import React from "react";
import ReactDOM from "react-dom/client";
import { convertFileSrc } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import App from "./app/App";
import "./styles.css";
import { initTheme } from "./lib/theme";
import { initBlockRadius } from "./lib/blockRadius";
import { startPrefSync } from "./lib/uiPrefs";
import { isAndroid } from "./lib/platform";
import { trackFullHeight } from "./lib/safeArea";
import { followCaret } from "./lib/followCaret";

/*
 * Entry point of the screen (index.html loads this file).
 * 1. Apply the saved colour theme before anything is drawn (no light flash).
 * 2. Start syncing screen preferences with the DB (lib/uiPrefs).
 * 3. Send window.open to the system browser.
 * 4. Draw <App /> into the page's <div id="root">.
 * StrictMode is a development aid: in dev builds React runs effects twice to
 * reveal missing cleanups; it does nothing in the release build.
 */

initTheme();
initBlockRadius();
startPrefSync();
if (isAndroid) {
  trackFullHeight();
  followCaret();
}

// BlockNote's "open link" button calls window.open. Windows drops new windows
// (the button did nothing) and Android would load the site over the app. The
// app's own address (what a missing file turns into) and attachments are not
// for the browser.
window.open = (u) => {
  try {
    const to = new URL(String(u ?? ""), location.href);
    const own = [location.origin, new URL(convertFileSrc("")).origin].includes(to.origin);
    if (!own && /^(https?|mailto|tel):$/.test(to.protocol)) openUrl(to.href).catch(() => {});
  } catch {
    /* not an address */
  }
  return null;
};

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
