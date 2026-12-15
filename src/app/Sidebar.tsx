import { useEffect, useRef } from "react";
import { NavLink } from "react-router-dom";
import { AppLogo } from "../components/icons";
import ProfileSwitcher from "./ProfileSwitcher";
import { NAV } from "./nav";
import { orderNav, useHiddenNav, useNavOrder } from "./navPrefs";

/**
 * The menu column on the left (on phones: a drawer opened with the header's menu button).
 * `onNavigate` closes the drawer after a menu is picked.
 * `open`: the drawer is slid in (adds the "open" CSS class; phone width only).
 * NavLink is a link that knows whether its address is the current one
 * (`isActive`), used to highlight the current menu. `end` on "/" stops home
 * from counting as active on every page.
 * Used by: app/App.
 */
export function Sidebar({ open, onNavigate }: { open: boolean; onNavigate: () => void }) {
  // Menus hidden or reordered in 설정 › 일반 (hidden pages stay reachable by link).
  const { hidden } = useHiddenNav();
  const [order] = useNavOrder();
  const box = useRef<HTMLElement>(null);
  // Phone drawer: focus moves into it when it opens (the current menu), and
  // back to the header's menu button when it closes with focus inside.
  const wasOpen = useRef(open);
  useEffect(() => {
    const el = box.current;
    // Two queries: one selector list would return the first .nav-item in the page, not the current one.
    if (open && !wasOpen.current) (el?.querySelector<HTMLElement>(".nav-item.on") ?? el?.querySelector<HTMLElement>(".nav-item"))?.focus({ preventScroll: true });
    if (!open && wasOpen.current && el?.contains(document.activeElement)) document.querySelector<HTMLElement>(".menu-btn")?.focus();
    wasOpen.current = open;
  }, [open]);
  return (
    <aside ref={box} id="app-sidebar" className={`sidebar ${open ? "open" : ""}`} aria-label="메뉴">
      <div className="brand"><AppLogo size={22} /> Self Manager</div>
      <nav>
        {orderNav(NAV, order).filter(([to]) => !hidden.includes(to)).map(([to, icon, label]) => (
          <NavLink key={to} to={to} end={to === "/"} className={({ isActive }) => `nav-item ${isActive ? "on" : ""}`} onClick={onNavigate}>
            <span className="nav-icon">{icon}</span>
            {label}
          </NavLink>
        ))}
      </nav>
      {/* Accounts and settings live at the bottom (see ProfileSwitcher). */}
      <ProfileSwitcher onNavigate={onNavigate} />
    </aside>
  );
}
