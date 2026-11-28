import { useSyncExternalStore } from "react";
import { getPref, onPref, setPref } from "./uiPrefs";

// Colour theme (Settings > 일반), shared by the profile's devices. "system"
// lets each device follow its own light/dark setting.

export type Theme = "light" | "dark" | "system";
const KEY = "ui.theme";
const media = () => window.matchMedia("(prefers-color-scheme: dark)");
const listeners = new Set<() => void>();

export function getTheme(): Theme {
  const v = getPref(KEY);
  return v === "dark" || v === "system" ? v : "light";
}

const resolved = (t: Theme) => (t === "system" ? (media().matches ? "dark" : "light") : t);

function apply() {
  document.documentElement.dataset.theme = resolved(getTheme());
  listeners.forEach((f) => f());
}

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

const subscribe = (f: () => void) => {
  listeners.add(f);
  return () => listeners.delete(f);
};

/** The theme in effect ("light" or "dark"), updating when it changes. */
export const useDarkTheme = () => useSyncExternalStore(subscribe, () => document.documentElement.dataset.theme === "dark");

/** The chosen setting ("system" included). */
export const useThemeSetting = () => useSyncExternalStore(subscribe, getTheme);
