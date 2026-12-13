import { writeStore } from "./storage";
import { api, dbPending, ProfileInfo, settleDb } from "./api";
import { flushAllSaves, savesFailed, savesPending } from "./hooks";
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
    await settleDb();
  } while (savesPending() || prefsPending() || dbPending());
  // An edit whose save failed again just now: switching would lose it (it
  // would be refused in the other profile), so stay here.
  if (savesFailed()) throw new Error("저장하지 못한 내용이 있어 계정을 바꾸지 않았습니다. 잠시 후 다시 시도해 주세요");
}

/**
 * Covers the screen while the profile changes, so nothing new can be typed or
 * picked into the old profile between the last save and the switch. The box
 * being typed in loses focus first: one that saves on leaving saves now (and
 * drainSaves waits for it). Everything under the cover is made `inert` (no
 * clicks, no keyboard focus, not reachable with Tab). Returns the function
 * that removes the cover.
 */
function blockInput() {
  (document.activeElement as HTMLElement | null)?.blur?.();
  const el = document.createElement("div");
  el.className = "switch-block";
  el.textContent = "계정을 바꾸는 중…";
  const under = [...document.body.children].filter((c): c is HTMLElement => c instanceof HTMLElement && !c.inert);
  under.forEach((c) => (c.inert = true));
  // A dialog or toast opened meanwhile (added to <body>) is inert too.
  const later = new MutationObserver((changes) => {
    for (const ch of changes)
      ch.addedNodes.forEach((n) => {
        if (n instanceof HTMLElement && n !== el && !n.inert) {
          n.inert = true;
          under.push(n);
        }
      });
  });
  later.observe(document.body, { childList: true });
  // Keys are heard on the whole window (Escape closes a dialog, which saves
  // its draft): drop every key before anything else sees it.
  const keys = ["keydown", "keyup", "keypress"];
  const swallow = (e: Event) => {
    e.stopImmediatePropagation();
    e.preventDefault();
  };
  keys.forEach((k) => window.addEventListener(k, swallow, true));
  document.body.appendChild(el);
  return () => {
    keys.forEach((k) => window.removeEventListener(k, swallow, true));
    later.disconnect();
    el.remove();
    under.forEach((c) => (c.inert = false));
  };
}

/**
 * Pending edits are written into the current profile first; after the switch
 * the whole screen starts over on the other profile's data (nothing on screen
 * may carry over into it).
 */
export async function switchProfile(id: string) {
  const unblock = blockInput();
  try {
    await drainSaves();
    await api.profileSwitch(id);
  } catch (e) {
    unblock(); // stays on this profile: the screen is usable again
    throw e;
  }
  nextProfile(id); // the reloaded screen opens on that profile's choices
  location.hash = "#/";
  location.reload();
}

/** A new, empty profile; it opens on the Google login for its account. */
export async function addProfile() {
  const unblock = blockInput();
  try {
    await drainSaves();
    nextProfile(await api.profileAdd());
  } catch (e) {
    unblock();
    throw e;
  }
  writeStore("session", LOGIN_NEW_PROFILE, "1"); // SyncSection starts the login
  location.hash = "#/settings#sync";
  location.reload();
}
