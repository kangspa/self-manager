import { useSyncExternalStore } from "react";
import { getPref, onPref, setPref } from "./uiPrefs";

// Colour theme (Settings > 일반), shared by the profile's devices. "system"
// lets each device follow its own light/dark setting.
//
// How it shows: apply() writes "light"/"dark" to <html data-theme="...">, and
// styles.css picks its colours from that attribute. The choice itself is a
// synced screen preference (lib/uiPrefs). Components that must know the theme
// in code (components/RichEditor) subscribe through useDarkTheme.
// Used by: main.tsx (initTheme), features/settings/GeneralSection (picker).

export type Theme = "light" | "dark" | "system";
const KEY = "ui.theme";
const media = () => window.matchMedia("(prefers-color-scheme: dark)");
const listeners = new Set<() => void>();

/** The saved choice; anything unknown counts as "light". */
export function getTheme(): Theme {
  const v = getPref(KEY);
  return v === "dark" || v === "system" ? v : "light";
}

const resolved = (t: Theme) => (t === "system" ? (media().matches ? "dark" : "light") : t);

/** Puts the theme in effect on the page and wakes the hooks below. */
function apply() {
  document.documentElement.dataset.theme = resolved(getTheme());
  listeners.forEach((f) => f());
}

/** Saves (and syncs) the choice and applies it at once. */
export function setTheme(t: Theme) {
  setPref(KEY, t);
  apply();
}

/** Applies the saved theme; called once before the first render. */
export function initTheme() {
  apply();
  media().addEventListener("change", () => getTheme() === "system" && apply());
  onPref((k) => (k === KEY || k === "*") && apply()); // picked on another device
}

// useSyncExternalStore (React) needs a subscribe function returning an
// unsubscribe, plus a getter; React re-renders when the getter's value changes.
const subscribe = (f: () => void) => {
  listeners.add(f);
  return () => listeners.delete(f);
};

/** The theme in effect ("light" or "dark"), updating when it changes. */
export const useDarkTheme = () => useSyncExternalStore(subscribe, () => document.documentElement.dataset.theme === "dark");

/** The chosen setting ("system" included). */
export const useThemeSetting = () => useSyncExternalStore(subscribe, getTheme);
