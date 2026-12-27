import React from "react";
import ReactDOM from "react-dom/client";
import App from "./app/App";
import "./styles.css";
import { initTheme } from "./lib/theme";
import { initBlockRadius } from "./lib/blockRadius";
import { startPrefSync } from "./lib/uiPrefs";
import { isAndroid } from "./lib/platform";
import { trackFullHeight } from "./lib/safeArea";

/*
 * Entry point of the screen (index.html loads this file).
 * 1. Apply the saved colour theme before anything is drawn (no light flash).
 * 2. Start syncing screen preferences with the DB (lib/uiPrefs).
 * 3. Draw <App /> into the page's <div id="root">.
 * StrictMode is a development aid: in dev builds React runs effects twice to
 * reveal missing cleanups; it does nothing in the release build.
 */

initTheme();
initBlockRadius();
startPrefSync();
if (isAndroid) trackFullHeight();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
