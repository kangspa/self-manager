import { writeStore } from "./storage";
import { api, ProfileInfo } from "./api";
import { flushAllSaves, savesPending } from "./hooks";
import { flushPrefs, nextProfile, prefsPending } from "./uiPrefs";

/*
 * Switching and adding profiles (one profile = one Google account's data).
 * Both follow the same steps: save what is pending, ask Rust to change the
 * active profile, then reload the whole page so no state from the old profile
 * survives in memory.
 * Used by: app/ProfileSwitcher, features/settings/ProfilesCard (and SyncSection
 * for addProfile / LOGIN_NEW_PROFILE).
 */

/** Set before the reload that follows adding a profile: the new profile then starts its Google login. */
export const LOGIN_NEW_PROFILE = "sm-login-new-profile";

/** The name shown for a profile: its Google email, else a placeholder. */
export function profileLabel(p: ProfileInfo) {
  return p.email ?? (p.default ? "기본 프로필" : "새 프로필");
}

/**
 * Waits until everything typed or picked is stored in the current profile:
 * autosaved edits and settings (lib/hooks) and screen preferences
 * (lib/uiPrefs). One can start while another is awaited, so it repeats until
 * neither has anything left. Used by: switchProfile, addProfile.
 */
async function drainSaves() {
  do {
    await flushAllSaves();
    await flushPrefs();
  } while (savesPending() || prefsPending());
}

/**
 * Pending edits are written into the current profile first; after the switch
 * the whole screen starts over on the other profile's data (nothing on screen
 * may carry over into it).
 */
export async function switchProfile(id: string) {
  await drainSaves();
  await api.profileSwitch(id);
  nextProfile(id); // the reloaded screen opens on that profile's choices
  location.hash = "#/";
  location.reload();
}

/** A new, empty profile; it opens on the Google login for its account. */
export async function addProfile() {
  await drainSaves();
  nextProfile(await api.profileAdd());
  writeStore("session", LOGIN_NEW_PROFILE, "1"); // SyncSection starts the login
  location.hash = "#/settings#sync";
  location.reload();
}
