import { NavLink, useLocation } from "react-router-dom";
import { Icon } from "../components/Icon";
import { CountBadge } from "../components/ui";
import { usePendingCount } from "../features/ledger/ledgerShared";
import { NAV } from "./nav";
import { barNav, useHiddenNav, useNavOrder } from "./navPrefs";
import menuIcon from "@material-symbols/svg-400/rounded/menu.svg?raw";

/**
 * The phone's menu bar along the bottom (a PC shows the sidebar instead): the
 * first menus of the user's own order (설정 › 일반), one press away, and "전체",
 * which slides the whole sidebar in. "전체" is lit on a page whose menu is not
 * in the bar. styles.css hides the bar while the on-screen keyboard is open.
 * Used by: app/App.
 */
export function TabBar({ drawer, onAll }: { drawer: boolean; onAll: () => void }) {
  const { hidden } = useHiddenNav();
  const [order] = useNavOrder();
  const pending = usePendingCount();
  const { pathname } = useLocation();
  const tabs = barNav(NAV, order, hidden);
  const inBar = tabs.some(([to]) => (to === "/" ? pathname === "/" : pathname.startsWith(to)));
  return (
    <nav className="tab-bar" aria-label="자주 쓰는 메뉴">
      {tabs.map(([to, icon, label]) => (
        <NavLink key={to} to={to} end={to === "/"} className={({ isActive }) => `tab-bar-item ${isActive ? "on" : ""}`}>
          <span className="tab-bar-icon">{icon}{to === "/ledger" && <CountBadge n={pending} what="확인할 알림" />}</span>
          <span className="tab-bar-label">{label}</span>
        </NavLink>
      ))}
      <button type="button" className={`tab-bar-item menu-btn ${inBar ? "" : "on"}`} onClick={onAll} aria-label="전체 메뉴" aria-expanded={drawer} aria-controls="app-sidebar">
        <span className="tab-bar-icon"><Icon svg={menuIcon} size={20} /></span>
        <span className="tab-bar-label">전체</span>
      </button>
    </nav>
  );
}
