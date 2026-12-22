import { useSyncExternalStore } from "react";
import { getPref, onPref, setPref } from "./uiPrefs";

// How round the corners of coloured text, blocks with a background and code
// blocks are in the rich-text editor: one value for every text, a synced screen
// preference (lib/uiPrefs). Not stored in the text itself, so older app
// versions still read it.
//
// How it shows: apply() writes the value to --block-radius on <html>; the
// "Block corners" rules in styles.css use it.
// Used by: main.tsx (initBlockRadius), components/RadiusSlider.

const KEY = "ui.blockRadius";
export const RADIUS_MAX = 24;
export const RADIUS_DEFAULT = 6;

/** The saved radius in px; anything unreadable counts as the default. */
export function getBlockRadius(): number {
  const v = getPref(KEY);
  const n = v ? Math.round(Number(v)) : NaN;
  return n >= 0 && n <= RADIUS_MAX ? n : RADIUS_DEFAULT;
}

const apply = () => document.documentElement.style.setProperty("--block-radius", `${getBlockRadius()}px`);

/** Saves (and syncs) the radius; the screen follows at once. */
export const setBlockRadius = (n: number) => setPref(KEY, String(n));

/** Applies the saved radius and follows changes; called once before the first render. */
export function initBlockRadius() {
  apply();
  onPref((k) => (k === KEY || k === "*") && apply());
}

/** The radius in effect, updating when it changes. */
export const useBlockRadius = () => useSyncExternalStore(onPref, getBlockRadius);
