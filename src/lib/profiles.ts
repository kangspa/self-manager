import { writeStore } from "./storage";
import { api, currentProfile, dbFailures, dbPending, notifyChange, ProfileInfo, settleDb, stayOnScreen } from "./api";
import { flushAllSaves, savesFailed, savesPending } from "./hooks";
import { flushPrefs, nextProfile, prefsPending } from "./uiPrefs";
import { missingWrite } from "./failedWrites";
import { unsavedLines } from "./unsaved";
import { confirmDialog } from "../components/ui";

/*
 * Switching and adding profiles (one profile = one Google account's data), and
 * resetting the app. All follow the same steps: save what is pending, ask Rust to
 * change the active profile, then reload the whole page so no state from the old
 * profile survives in memory (a reset restarts the app instead).
 * Used by: app/ProfileSwitcher, features/settings/ProfilesCard (and SyncSection
 * for addProfile / LOGIN_NEW_PROFILE), features/settings/ResetDialog.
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
 * neither has anything left. False: something is not stored, be it an autosaved
 * edit or a write a button or a box started, now or earlier (lib/failedWrites).
 * It stays false until that is stored, so asking again never gets a wrong "yes".
 * Used by: readyToLeave, app/backendEvents (before the window closes).
 */
export async function saveAll() {
  const failures = dbFailures();
  do {
    await flushAllSaves();
    await flushPrefs();
    await settleDb();
    // What a finished call leads to on screen (an uploaded file put into its text) counts as well.
    await new Promise((r) => setTimeout(r, 30));
  } while (savesPending() || prefsPending() || dbPending());
  // A read or an upload failed on the way: what should have followed it cannot be known, so this stays.
  if (dbFailures() !== failures) cutShort = true;
  return !savesFailed() && missingWrite() === null && !cutShort;
}
let cutShort = false;

/**
 * What would be lost by leaving now, as the start of a question (`saved` = what
 * saveAll said); null = nothing. Names both kinds: agreeing to lose one must not
 * lose the other unsaid. Used by: this file, app/backendEvents.
 */
export function lossText(saved: boolean) {
  const why = missingWrite();
  const lines = [];
  if (!saved) lines.push(`저장하지 못한 내용이 있습니다.${why ? ` (${why})` : ""}`);
  lines.push(...unsavedLines());
  return lines.length ? lines.join("\n") + "\n\n" : null;
}

/**
 * Covers the screen while the profile changes or the window closes, so nothing
 * new can be typed or picked between the last save and the end. The box
 * being typed in loses focus first: one that saves on leaving saves now (and
 * readyToLeave waits for it). Everything under the cover is made `inert` (no
 * clicks, no keyboard focus, not reachable with Tab). Returns the function
 * that removes the cover. `text` = what the cover says.
 * Used by: this file, app/backendEvents.
 */
export function blockInput(text: string) {
  (document.activeElement as HTMLElement | null)?.blur?.();
  const el = document.createElement("div");
  el.className = "switch-block";
  el.textContent = text;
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

/** Changes what the cover of blockInput says; nothing when none is up. Used by: app/backendEvents. */
export function coverText(text: string) {
  const el = document.querySelector(".switch-block");
  if (el) el.textContent = text;
}

/**
 * Before the profile changes: stores everything and covers the screen; returns
 * the function that removes the cover. What is not stored would be gone (it
 * would be refused in the other profile): asks first, and throws to stay.
 * `text` = what the cover says, `ask` = the question, `stayed` = the error.
 */
async function readyToLeave(text = "계정을 바꾸는 중…", ask = "저장하지 않고 계정을 바꿀까요?", stayed = "계정을 바꾸지 않았습니다") {
  const unblock = blockInput(text);
  const loss = lossText(await saveAll().catch(() => false));
  if (!loss) return unblock;
  unblock();
  if (!(await confirmDialog(`${loss}${ask}`, true))) throw new Error(stayed);
  return blockInput(text);
}

/**
 * Pending edits are written into the current profile first; after the switch
 * the whole screen starts over on the other profile's data (nothing on screen
 * may carry over into it).
 */
export async function switchProfile(id: string) {
  const unblock = await readyToLeave();
  try {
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
  const unblock = await readyToLeave();
  try {
    nextProfile(await api.profileAdd());
  } catch (e) {
    unblock();
    throw e;
  }
  writeStore("session", LOGIN_NEW_PROFILE, "1"); // SyncSection starts the login
  location.hash = "#/settings#sync";
  location.reload();
}

/**
 * "초기화": Rust backs up the profiles `backedUp`, logs every account out and
 * restarts the app, which deletes this device's data as it starts (reset.rs).
 * Resolves with the cover still up: the app is about to close. Throws when
 * something stopped it; nothing was deleted then.
 */
export async function resetApp(backedUp: string[]) {
  const unblock = await readyToLeave("초기화를 준비하는 중…", "저장하지 않고 초기화할까요?", "초기화하지 않았습니다");
  stayOnScreen(true);
  try {
    await api.appReset(backedUp);
  } catch (e) {
    stayOnScreen(false);
    // Going back to this screen's profile failed too: show the one in use.
    const active = await api.profileList().then((l) => l.active, () => null);
    unblock();
    if (active && active !== (await currentProfile())) {
      await confirmDialog(`초기화하지 않았습니다. 지워진 것은 없습니다.\n${String(e)}`);
      nextProfile(active);
      location.reload();
    }
    notifyChange("*"); // reads refused meanwhile
    throw e;
  }
  coverText("데이터를 지우고 다시 여는 중…");
  localStorage.clear();
  sessionStorage.clear();
}
