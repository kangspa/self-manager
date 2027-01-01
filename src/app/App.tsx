import { Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useState } from "react";
import { HashRouter, Route, Routes, useLocation } from "react-router-dom";
import { ConfirmHost, HeaderSlots, Toasts, useEscLayer } from "../components/ui";
import { SyncConflictHost } from "./SyncConflict";
import { PageGuard } from "./PageGuard";
import { useDailyReminders } from "../features/daily/reminders";
import { useSubscriptionReminders } from "../features/ledger/reminders";
import Home from "../features/home/Home";
import { setWeekStart } from "../lib/date";
import { keepScroll, toTop } from "../lib/keepScroll";
import { preloadable, whenIdle } from "../lib/preload";
import { useMediaQuery } from "../lib/hooks";
import { useWeekStartSetting } from "../lib/weekStart";
import { RecordingPill } from "../features/work/RecordingPill";
import { pageIcon, pageTitle } from "./nav";
import { Sidebar } from "./Sidebar";
import { preloadEditor } from "../components/RichText";
import { useBackendEvents } from "./backendEvents";
import { tellListening } from "../lib/events";
import { TabBar } from "./TabBar";

/**
 * The app's frame: the sidebar (on a phone the bottom menu bar), the header, and which page shows for
 * which address ("#/memos" -> the memo page). Every page lives in
 * src/features/<menu>/; see src/README.md for the map.
 *
 * Routing uses the part after "#" in the address (HashRouter): changing page
 * only changes that part, so nothing is fetched from the app's bundled files
 * and a reload stays on the same page. "#/goals/3" shows GoalDetail with id 3. To add a page: a lazy import below and a <Route> in Shell, and
 * a menu entry in app/nav.tsx.
 */

// Each page's code is fetched after the start (faster start), one page at a
// time while the app is idle, or when it is opened before its turn.
// The home page is part of the start bundle: it is the first screen.
const Memos = preloadable(() => import("../features/memos/Memos"));
const Tasks = preloadable(() => import("../features/tasks/Tasks"));
const Ledger = preloadable(() => import("../features/ledger/Ledger"));
const Goals = preloadable(() => import("../features/goals/Goals"));
const GoalDetail = preloadable(() => import("../features/goals/GoalDetail"));
const Diary = preloadable(() => import("../features/diary/Diary"));
const Daily = preloadable(() => import("../features/daily/Daily"));
const Calendar = preloadable(() => import("../features/calendar/Calendar"));
const Timetable = preloadable(() => import("../features/timetable/Timetable"));
const Work = preloadable(() => import("../features/work/Work"));
const MeetingDetail = preloadable(() => import("../features/work/MeetingDetail"));
const Settings = preloadable(() => import("../features/settings/Settings"));
const Chat = preloadable(() => import("../features/chat/Chat"));

/** Fetches the pages' code one after another, each when the app is idle; the large text editor last. Starts once the first screen has settled. */
function preloadPages() {
  const next = ([page, ...rest]: { preload: () => Promise<void> }[]) => {
    if (page) whenIdle(() => void page.preload().then(() => next(rest)));
  };
  const timer = setTimeout(() => next([Memos, Tasks, Ledger, Goals, Diary, Daily, Calendar, Timetable, Work, Chat, Settings, GoalDetail, MeetingDetail, { preload: preloadEditor }]), 1500);
  return () => clearTimeout(timer);
}

/**
 * Everything inside the router: sidebar, the header and the current page.
 * `drawer` = the sidebar is slid open (phone width only, with "전체" in the bottom
 * TabBar; on a PC the sidebar always shows and styles.css hides that bar).
 *
 * The header shows the page's title and buttons: a page's PageHeader /
 * HeaderActions (components/ui) draw into its slots. A page without one gets
 * its menu's name (`claimed` counts the PageHeaders on screen).
 */
function Shell() {
  const [drawer, setDrawer] = useState(false);
  // Esc closes the phone drawer (as the topmost layer, so a dialog above it closes first).
  // Wider (a phone on its side) the sidebar always shows: nothing to close.
  const narrow = useMediaQuery("(max-width: 760px)");
  useEscLayer(drawer && narrow, () => setDrawer(false));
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
  // Another page starts at its top: the scroller below is shared, and would keep
  // the last page's position. The ledger's tabs are paths of one page: pressing
  // one leaves the tab bar where it is.
  const pageKey = loc.pathname.startsWith("/ledger") ? "/ledger" : loc.pathname;
  useLayoutEffect(toTop, [pageKey]);
  return (
    <div className="app">
      <Sidebar open={drawer} onNavigate={() => setDrawer(false)} />
      {drawer && <div className="drawer-back" onClick={() => setDrawer(false)} />}
      <div className="main">
        <header className="app-header">
          <div className="app-header-inner">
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
              {/* A tab's own buttons first: the page's stay at the right end when they come and go. */}
              <div ref={setExtraEl} className="head-slot" />
              <div ref={setActionsEl} className="head-slot" />
            </div>
          </div>
        </header>
        {/* The chat fills the page; the home grid uses the full width and height. */}
        <div onClickCapture={keepScroll} className={`content ${loc.pathname.startsWith("/chat") ? "full" : loc.pathname === "/" ? "home-content" : ""}`}>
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
        <TabBar drawer={drawer} onAll={() => setDrawer(true)} />
      </div>
      {/* Floating "recording" indicator, visible on every page while an AI note records. */}
      <RecordingPill />
    </div>
  );
}

/** The root component (drawn by main.tsx). Also starts listening to events sent by Rust, and (Android) keeps the daily and 정기 결제 reminders scheduled. */
export default function App() {
  useBackendEvents();
  useDailyReminders();
  useSubscriptionReminders();
  useEffect(preloadPages, []);
  // Runs after the effects of everything below, SyncConflictHost's listener included.
  useEffect(tellListening, []);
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
