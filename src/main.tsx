import React from "react";
import ReactDOM from "react-dom/client";
import App from "./app/App";
import "./styles.css";
import { initTheme } from "./lib/theme";
import { startPrefSync } from "./lib/uiPrefs";

initTheme();
startPrefSync();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
