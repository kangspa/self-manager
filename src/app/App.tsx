import { lazy, Suspense, useCallback, useEffect, useMemo, useState } from "react";
import { HashRouter, Route, Routes, useLocation } from "react-router-dom";
import { ConfirmHost, HeaderSlots, Toasts, useEscLayer } from "../components/ui";
import { SyncConflictHost } from "./SyncConflict";
import { PageGuard } from "./PageGuard";
import { useDailyReminders } from "../features/daily/reminders";
import Home from "../features/home/Home";
import { setWeekStart } from "../lib/date";
import { useWeekStartSetting } from "../lib/weekStart";
import { RecordingPill } from "../features/work/RecordingPill";
import { pageIcon, pageTitle } from "./nav";
import { Sidebar } from "./Sidebar";
import { useBackendEvents } from "./backendEvents";
import { Icon } from "../components/Icon";
import menuIcon from "@material-symbols/svg-400/rounded/menu.svg?raw";

const MENU_ICON = <Icon svg={menuIcon} size={22} />;

/**
 * The app's frame: the sidebar, the phone top bar, and which page shows for
 * which address ("#/memos" -> the memo page). Every page lives in
 * src/features/<menu>/; see src/README.md for the map.
 *
 * Routing uses the part after "#" in the address (HashRouter): changing page
 * only changes that part, so nothing is fetched from the app's bundled files
 * and a reload stays on the same page. "#/goals/3" shows GoalDetail with id 3. To add a page: a lazy import below and a <Route> in Shell, and
 * a menu entry in app/nav.tsx.
 */

// Each page's code loads the first time it is opened (faster start).
// The home page is part of the start bundle: it is the first screen.
const Memos = lazy(() => import("../features/memos/Memos"));
const Tasks = lazy(() => import("../features/tasks/Tasks"));
const Ledger = lazy(() => import("../features/ledger/Ledger"));
const Goals = lazy(() => import("../features/goals/Goals"));
const GoalDetail = lazy(() => import("../features/goals/GoalDetail"));
const Diary = lazy(() => import("../features/diary/Diary"));
const Daily = lazy(() => import("../features/daily/Daily"));
const Calendar = lazy(() => import("../features/calendar/Calendar"));
const Timetable = lazy(() => import("../features/timetable/Timetable"));
const Work = lazy(() => import("../features/work/Work"));
const MeetingDetail = lazy(() => import("../features/work/MeetingDetail"));
const Settings = lazy(() => import("../features/settings/Settings"));
const Chat = lazy(() => import("../features/chat/Chat"));

/**
 * Everything inside the router: sidebar, the header and the current page.
 * `drawer` = the sidebar is slid open (phone width only; on a PC the sidebar
 * always shows and the header's menu button is hidden by styles.css).
 *
 * The header shows the page's title and buttons: a page's PageHeader /
 * HeaderActions (components/ui) draw into its slots. A page without one gets
 * its menu's name (`claimed` counts the PageHeaders on screen).
 */
function Shell() {
  const [drawer, setDrawer] = useState(false);
  // Esc closes the phone drawer (as the topmost layer, so a dialog above it closes first).
  useEscLayer(drawer, () => setDrawer(false));
  const loc = useLocation();
  // Apply the synced week start (changed in 설정 or on another device); week
  // views subscribe to it and re-render in place.
  // A profile that never chose one uses Sunday, not the device's cached choice
  // of another profile.
  const { saved: weekStart, loading: weekLoading } = useWeekStartSetting();
  useEffect(() => {
    if (!weekLoading) setWeekStart(weekStart ?? 0);
  }, [weekStart, weekLoading]);
  const [titleEl, setTitleEl] = useState<HTMLElement | null>(null);
  const [actionsEl, setActionsEl] = useState<HTMLElement | null>(null);
  const [extraEl, setExtraEl] = useState<HTMLElement | null>(null);
  const [claimed, setClaimed] = useState(0);
  const claim = useCallback(() => {
    setClaimed((n) => n + 1);
    return () => setClaimed((n) => n - 1);
  }, []);
  const slots = useMemo(() => ({ title: titleEl, actions: actionsEl, extra: extraEl, claim }), [titleEl, actionsEl, extraEl, claim]);
  // The chat fills the page; the home grid uses the full width and height.
  const wide = loc.pathname.startsWith("/chat") || loc.pathname === "/";
  return (
    <div className="app">
      <Sidebar open={drawer} onNavigate={() => setDrawer(false)} />
      {drawer && <div className="drawer-back" onClick={() => setDrawer(false)} />}
      <div className="main">
        <header className={`app-header ${wide ? "wide" : ""}`}>
          <div className="app-header-inner">
            <button className="icon-btn menu-btn" onClick={() => setDrawer(true)} aria-label="메뉴" aria-expanded={drawer} aria-controls="app-sidebar">{MENU_ICON}</button>
            <div className="app-head-title">
              {claimed === 0 && (
                <div className="head-title">
                  <h1>
                    {pageIcon(loc.pathname) && <span className="page-icon">{pageIcon(loc.pathname)}</span>}
                    <span className="ellipsis">{pageTitle(loc.pathname)}</span>
                  </h1>
                </div>
              )}
              <div ref={setTitleEl} className="head-slot" />
            </div>
            <div className="app-head-actions">
              <div ref={setActionsEl} className="head-slot" />
              <div ref={setExtraEl} className="head-slot" />
            </div>
          </div>
        </header>
        <div className={`content ${loc.pathname.startsWith("/chat") ? "full" : loc.pathname === "/" ? "home-content" : ""}`}>
          <HeaderSlots.Provider value={slots}>
          {/* Suspense shows the fallback while a lazy page's code is still loading. */}
          {/* PageGuard: one page failing shows an error there, not a blank window. */}
          <PageGuard resetKey={loc.pathname}>
          <Suspense fallback={<div className="empty">불러오는 중…</div>}>
            {/* Routes shows the first Route whose path matches the address; "/ledger/*" has its own sub-routes. */}
            <Routes>
              <Route path="/" element={<Home />} />
              <Route path="/memos" element={<Memos />} />
              <Route path="/tasks" element={<Tasks />} />
              <Route path="/ledger/*" element={<Ledger />} />
              <Route path="/goals" element={<Goals />} />
              <Route path="/goals/:id" element={<GoalDetail />} />
              <Route path="/diary" element={<Diary />} />
              <Route path="/daily" element={<Daily />} />
              <Route path="/calendar" element={<Calendar />} />
              <Route path="/timetable" element={<Timetable />} />
              <Route path="/work" element={<Work />} />
              <Route path="/work/meeting/:id" element={<MeetingDetail />} />
              <Route path="/settings" element={<Settings />} />
              <Route path="/chat" element={<Chat />} />
            </Routes>
          </Suspense>
          </PageGuard>
          </HeaderSlots.Provider>
        </div>
      </div>
      {/* Floating "recording" indicator, visible on every page while an AI note records. */}
      <RecordingPill />
    </div>
  );
}

/** The root component (drawn by main.tsx). Also starts listening to events sent by Rust, and (Android) keeps daily reminders scheduled. */
export default function App() {
  useBackendEvents();
  useDailyReminders();
  return (
    <HashRouter>
      <Shell />
      {/* Hosts for things any page can open: toasts, confirm dialog, sync conflict choice. */}
      <Toasts />
      <ConfirmHost />
      <SyncConflictHost />
    </HashRouter>
  );
}
