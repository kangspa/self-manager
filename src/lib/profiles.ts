import { writeStore } from "./storage";
import { api, ProfileInfo } from "./api";
import { flushAllSaves } from "./hooks";
import { flushPrefs, nextProfile } from "./uiPrefs";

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
 * Pending edits are written into the current profile first; after the switch
 * the whole screen starts over on the other profile's data (nothing on screen
 * may carry over into it).
 */
export async function switchProfile(id: string) {
  await flushAllSaves();
  await flushPrefs();
  await flushAllSaves(); // anything saved while the preferences were written
  await api.profileSwitch(id);
  nextProfile(id); // the reloaded screen opens on that profile's choices
  location.hash = "#/";
  location.reload();
}

/** A new, empty profile; it opens on the Google login for its account. */
export async function addProfile() {
  await flushAllSaves();
  await flushPrefs();
  await flushAllSaves(); // anything saved while the preferences were written
  nextProfile(await api.profileAdd());
  writeStore("session", LOGIN_NEW_PROFILE, "1"); // SyncSection starts the login
  location.hash = "#/settings#sync";
  location.reload();
}
