import { useEffect, useRef, useState } from "react";
import { NavLink } from "react-router-dom";
import { useTauriEvent } from "../lib/events";
import { api, notifyChange, ProfileInfo, ProfileList } from "../lib/api";
import { addProfile, profileLabel, switchProfile } from "../lib/profiles";
import { confirmDialog, toast, useEscLayer } from "../components/ui";
import { Icon } from "../components/Icon";
import personAddIcon from "@material-symbols/svg-400/rounded/person_add.svg?raw";
import loginIcon from "@material-symbols/svg-400/rounded/login.svg?raw";
import logoutIcon from "@material-symbols/svg-400/rounded/logout.svg?raw";
import settingsIcon from "@material-symbols/svg-400/rounded/settings.svg?raw";
import caretUpIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_up.svg?raw";
import caretDownIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";

/*
 * The account (profile) button at the bottom of the sidebar and its pop-up
 * menu. Switching or adding an account reloads the whole screen
 * (lib/profiles); logging in or out only refreshes what is shown.
 * Used by: app/Sidebar.
 */

/** Google picture when the account has one, else its initial. */
function Avatar({ p, small }: { p?: ProfileInfo; small?: boolean }) {
  const [broken, setBroken] = useState(false);
  const label = p ? profileLabel(p) : "…";
  if (p?.picture && !broken) {
    return <img className={`profile-avatar img ${small ? "sm" : ""}`} src={p.picture} alt="" referrerPolicy="no-referrer" onError={() => setBroken(true)} />;
  }
  return <span className={`profile-avatar ${small ? "sm" : ""}`}>{label.trim().charAt(0).toUpperCase() || "?"}</span>;
}

/**
 * Account menu at the bottom of the sidebar: the current account (Google
 * picture), and above it on click the other accounts, adding one, logging in
 * or out, and the settings.
 */
export default function ProfileSwitcher({ onNavigate }: { onNavigate?: () => void }) {
  const [list, setList] = useState<ProfileList | null>(null);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const btn = useRef<HTMLButtonElement>(null);
  // Esc closes the menu (only when it is the topmost layer) and puts focus back on the account button.
  useEscLayer(open, () => {
    setOpen(false);
    btn.current?.focus();
  });

  const load = () => api.profileList().then(setList).catch(() => undefined);
  useEffect(() => {
    load();
  }, []);
  // The account picture arrives after start (fetched in the background).
  useTauriEvent("profile-updated", () => load());
  // While the menu is open: refresh the list, and close it on a press anywhere
  // outside the menu (`box`).
  useEffect(() => {
    if (!open) return;
    load();
    const close = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    document.addEventListener("pointerdown", close);
    return () => document.removeEventListener("pointerdown", close);
  }, [open]);

  const current = list?.profiles.find((p) => p.active);
  const others = list?.profiles.filter((p) => !p.active) ?? [];
  // Runs a menu action with the buttons disabled. `reloads`: the action ends in
  // a page reload (switch/add), so there is nothing to refresh or re-enable.
  const go = async (fn: () => Promise<unknown>, reloads: boolean) => {
    setBusy(true);
    try {
      await fn();
      if (!reloads) {
        await load();
        notifyChange("*"); // the sync screen and others show the new login state
        setBusy(false);
      }
    } catch (e) {
      // Busy (a sync, recording...) or another error: stay as it is.
      toast(String(e), "error");
      setBusy(false);
    }
  };

  return (
    <div className="profile" ref={box}>
      {/* The menu opens above the button: other accounts, add, log in/out, settings. */}
      {open && (
        <div className="profile-menu" role="group" aria-label="계정">
          {others.map((p) => (
            <button key={p.id} className="profile-item" disabled={busy} onClick={() => go(() => switchProfile(p.id), true)}>
              <Avatar p={p} small />
              <span className="profile-name">
                <span className="profile-label" title={profileLabel(p)}>{profileLabel(p)}</span>
                {!p.logged_in && <span className="profile-sub">로그인 안 됨</span>}
              </span>
            </button>
          ))}
          <button className="profile-item add" disabled={busy} onClick={() => go(addProfile, true)}>
            <span className="profile-avatar sm"><Icon svg={personAddIcon} size={15} /></span>
            <span className="profile-name">다른 계정 추가</span>
          </button>
          <div className="profile-sep" />
          {current && !current.logged_in && (
            <button className="profile-item add" disabled={busy} onClick={() => go(() => api.googleLogin().then(() => toast("구글 로그인 완료", "ok")), false)}>
              <span className="profile-avatar sm"><Icon svg={loginIcon} size={15} /></span>
              <span className="profile-name">{busy ? "브라우저에서 로그인하세요…" : "구글 로그인"}</span>
            </button>
          )}
          {current?.logged_in && (
            <button
              className="profile-item add"
              disabled={busy}
              onClick={async () => (await confirmDialog("구글 로그아웃할까요? 자동 백업·로드도 꺼집니다.")) && go(() => api.googleLogout(), false)}
            >
              <span className="profile-avatar sm"><Icon svg={logoutIcon} size={15} /></span>
              <span className="profile-name">로그아웃</span>
            </button>
          )}
          <NavLink
            to="/settings"
            className="profile-item add"
            onClick={() => {
              setOpen(false);
              onNavigate?.();
            }}
          >
            <span className="profile-avatar sm"><Icon svg={settingsIcon} size={15} /></span>
            <span className="profile-name">설정</span>
          </NavLink>
        </div>
      )}
      <div className="profile-bar">
        <button ref={btn} className="profile-current" onClick={() => setOpen((o) => !o)} aria-expanded={open} aria-label={current ? `계정: ${profileLabel(current)}` : undefined} disabled={!current}>
          <Avatar p={current} />
          <span className="profile-name">
            <span className="profile-label" title={current ? profileLabel(current) : undefined}>{current ? profileLabel(current) : "불러오는 중…"}</span>
            {current && !current.logged_in && <span className="profile-sub">로그인 안 됨</span>}
          </span>
          {/* Points the way the menu will move: up to open it (it opens above), down to close. */}
          <span className="profile-caret" aria-hidden><Icon svg={open ? caretDownIcon : caretUpIcon} size={18} /></span>
        </button>
        {/* 설정 in one press (it is also in the account menu). */}
        <NavLink to="/settings" className={({ isActive }) => `icon-btn ${isActive ? "on" : ""}`} aria-label="설정" title="설정" onClick={() => { setOpen(false); onNavigate?.(); }}>
          <Icon svg={settingsIcon} size={20} />
        </NavLink>
      </div>
    </div>
  );
}
