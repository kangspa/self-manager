import { KeyboardEvent as RKeyboardEvent, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useNavigate } from "react-router-dom";
import { usePrefJson } from "../../lib/uiPrefs";
import { isAndroid } from "../../lib/platform";
import { placePopup, POPUP_GRACE_MS } from "../../lib/safeArea";
import { parseYmd, today, WEEKDAYS } from "../../lib/date";
import { useToday } from "../../lib/hooks";
import { confirmDialog, Modal, PageHeader, toast, useEscLayer } from "../../components/ui";
import { MenuButton } from "../../components/MenuButton";
import { link } from "../../lib/links";
import { Icon } from "../../components/Icon";
import { pageIcon } from "../../app/nav";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import removeIcon from "@material-symbols/svg-400/rounded/remove.svg?raw";
import gridIcon from "@material-symbols/svg-400/rounded/grid_view.svg?raw";
import arrangeIcon from "@material-symbols/svg-400/rounded/open_with.svg?raw";
import checkIcon from "@material-symbols/svg-400/rounded/check.svg?raw";
import editIcon from "@material-symbols/svg-400/rounded/edit.svg?raw";
import widgetIcon from "@material-symbols/svg-400/rounded/widgets.svg?raw";
import walletIcon from "@material-symbols/svg-400/rounded/account_balance_wallet.svg?raw";
import checklistIcon from "@material-symbols/svg-400/rounded/checklist.svg?raw";
import calendarIcon from "@material-symbols/svg-400/rounded/calendar_month.svg?raw";
import memoIcon from "@material-symbols/svg-400/rounded/sticky_note_2.svg?raw";
import diaryIcon from "@material-symbols/svg-400/rounded/auto_stories.svg?raw";
import { defOf, DEFS, WidgetDef } from "./widgets";
import { defaultLayout, dropPlan, Edge, findFree, fits, HOME_KEY, Layout, minGrid, newWidgetId, readLayout, resizeBy, Widget } from "./layout";
import { DragStart, Frame, WidgetIcon } from "./WidgetFrame";
import { ConfigModal, GridModal } from "./HomeDialogs";

/**
 * The home screen (route "/"): a grid of widgets the user arranges freely.
 *
 * Flow: the layout (grid size + widgets, see layout.ts) is a synced screen
 * preference, one for PCs and one for phones. Each widget is drawn by <Frame>
 * (WidgetFrame.tsx), which reports taps, long presses / right clicks and keys
 * back here:
 *   tap            -> open the widget's page (or the clicked row's own link)
 *   long press / right click -> small menu: 설정값 변경 / 크기·위치 변경 / 위젯 삭제
 *   크기·위치 변경 or the header's 편집 > 위젯 배치 -> arrange mode (`arranging`): the
 *                     grid shows its cells and every widget can be dragged by
 *                     its body to move it (onto another one of the same size
 *                     = the two swap; by touch only after a short hold, so a
 *                     swipe still scrolls) or by a side / corner handle to
 *                     resize it (at once); a tap selects it; the edit bar has
 *                     −/+ and "완료", the arrow keys work too. The grid keeps
 *                     its size: the room the bar covers is added below it
 *                     (.home.arranging::after in styles.css).
 * The header: "추가" records something (an expense, a task, ...) in its own page; "편집" holds what
 * changes this screen: arrange mode, 위젯 추가 (puts a new widget in the first free spot) and 격자 크기
 * (GridModal). While arranging, "편집" is "완료".
 *
 * Used by: app/App.tsx (the home route).
 */

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
/** The usage hint in the add dialog (not in the header: it took a phone header's space): touch vs mouse wording. */
const HOW = isAndroid ? "누르면 그 메뉴로 이동 · 길게 누르면 설정값·크기·위치 변경" : "클릭하면 그 메뉴로 이동 · 우클릭하면 설정값·크기·위치 변경";
/**
 * The edit bar's "how to move" hint. A finger or pen moves a widget's body only
 * after a short hold (WidgetFrame ARRANGE_HOLD_MS), a mouse at once: a touch-first
 * device (Android, a Windows tablet) gets the hold wording, a mouse-first one
 * that also has a touch screen gets both. Read at render time, since a Windows
 * 2-in-1 can switch between the two.
 */
const moveHint = () => {
  const mq = (q: string) => typeof window.matchMedia === "function" && window.matchMedia(q).matches;
  if (isAndroid || mq("(pointer: coarse)")) return "위젯을 잠깐 누른 채 끌어 옮기고";
  if (mq("(any-pointer: coarse)")) return "위젯을 끌어(터치는 잠깐 누른 채) 옮기고";
  return "위젯을 끌어 옮기고";
};

/** How long the widget menu ignores presses outside it after opening (see the menu guard in Home). */
const MENU_GRACE_MS = POPUP_GRACE_MS;

/**
 * A drag in progress (arrange mode only). `mode`: "move" (the body) or the
 * border / corner being pulled; `pid`: the pointer that drags (others are
 * ignored); `sx`/`sy`: pointer position at the start; `cw`/`ch`: one cell's
 * width/height in pixels including the gap, so a pixel offset divided by them
 * is an offset in cells; `start`: the widget as it was; `cur`: where it would
 * land now (drawn live, saved only on release).
 */
type Drag = { id: string; mode: "move" | Edge; pid: number; sx: number; sy: number; cw: number; ch: number; start: Widget; cur: Widget };

/**
 * One "가로 − 3 +" group of the edit bar. Always drawn, also with no widget
 * selected (`v` undefined: "–" and disabled buttons), so the bar keeps one size
 * and "완료" one place. `can(n)`: whether that size would fit.
 */
function CellSteps({ label, v, can, set }: { label: string; v: number | undefined; can: (n: number) => boolean; set: (n: number) => void }) {
  const step = (d: -1 | 1) => (
    <button className="btn sm" disabled={v === undefined || !can(v + d)} onClick={() => v !== undefined && set(v + d)} aria-label={`${label} ${d < 0 ? "줄이기" : "늘리기"}`} title={`${label} ${d < 0 ? "줄이기" : "늘리기"}`}>
      <Icon svg={d < 0 ? removeIcon : addIcon} size={18} />
    </button>
  );
  return (
    <span className="row nowrap home-steps">
      {label}
      {step(-1)}
      <b className="tabnum">{v ?? "–"}</b>
      {step(1)}
    </span>
  );
}

/**
 * The home page component. State kept here: the layout, which widget's menu is
 * open (`menu`), whether arrange mode is on (`arranging`) and which widget the
 * edit bar and keys act on there (`selId`), which one's settings dialog is open
 * (`cfgId`), the add / grid dialogs, and the current drag.
 */
export default function Home() {
  const day = useToday();
  const [layout, setLayout] = usePrefJson<Layout>(HOME_KEY, readLayout);
  // Handlers that run later (drags, dialogs) read the newest layout, not the one of their render.
  const latest = useRef(layout);
  latest.current = layout;
  const nav = useNavigate();
  const grid = useRef<HTMLDivElement>(null);
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(null);
  const [arranging, setArranging] = useState(false);
  const [selId, setSelId] = useState<string | null>(null);
  const [cfgId, setCfgId] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [gridOpen, setGridOpen] = useState(false);
  const [drag, setDrag] = useState<Drag | null>(null);
  const dragRef = useRef<Drag | null>(null);
  // Ends the current drag without saving it (null when none): for arrange
  // mode ending, the page going away, and a release that never arrives.
  const dragAbort = useRef<(() => void) | null>(null);
  // The menu guard: when the menu opened. A long press opens the menu while
  // the finger rests on the screen, and the WebView fires its own long-press
  // `contextmenu` for that press later - while the finger is still down or
  // only when it lifts (Windows touch, Android for some targets), depending on
  // the platform and the system's "touch & hold delay". That event is aimed at
  // whatever is under the finger by then - the full-screen backdrop - so the
  // backdrop never closes on a contextmenu of its own (it only blocks the
  // browser's menu). It closes only when a new press that began on it, once
  // MENU_GRACE_MS had passed, ends (its click, or a right click's contextmenu).
  const menuAt = useRef(0);
  // The button of the press that began on the backdrop after the grace time
  // (null: none, or it began too early); see the backdrop below.
  const backPress = useRef<number | null>(null);
  // The open menu's element: placed by its measured size before it paints,
  // and again when the visible area changes (rotation, system bars).
  const menuEl = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = menuEl.current;
    if (!menu || !el) return;
    const place = () => placePopup(el, menu.x, menu.y);
    place();
    const vv = window.visualViewport;
    (vv ?? window).addEventListener("resize", place);
    return () => (vv ?? window).removeEventListener("resize", place);
  }, [menu]);

  // Every change goes through setLayout, which saves the synced preference.
  const saveWidgets = (widgets: Widget[]) => setLayout({ ...latest.current, widgets });
  const patch = (id: string, p: Partial<Widget>) => saveWidgets(latest.current.widgets.map((w) => (w.id === id ? { ...w, ...p } : w)));
  const find = (id: string | null) => layout.widgets.find((w) => w.id === id);

  // Opens what was tapped: a row inside the widget can carry its own address
  // in `data-go` (one memo, one goal, ...); otherwise the widget's page, after
  // its onOpen hook (e.g. choosing which tab that page shows).
  const open = (w: Widget, target: HTMLElement) => {
    const def = defOf(w.type);
    if (!def) return;
    const link = target.closest("[data-go]")?.getAttribute("data-go");
    if (!link) def.onOpen?.(w.cfg);
    nav(link ?? def.path(w.cfg));
  };

  const add = (d: WidgetDef) => {
    const l = latest.current;
    // The size it comes in, or the largest smaller one that still finds room.
    const sizes: [number, number][] = [];
    for (let w = Math.min(d.size[0], l.cols); w >= 1; w--) for (let h = Math.min(d.size[1], l.rows); h >= 1; h--) sizes.push([w, h]);
    sizes.sort((a, b) => b[0] * b[1] - a[0] * a[1]);
    for (const [w, h] of sizes) {
      const at = findFree(l, w, h);
      if (at) {
        saveWidgets([...l.widgets, { id: newWidgetId(), type: d.type, ...at, w, h, cfg: { ...d.initCfg } }]);
        setAdding(false);
        toast(`${d.label} 위젯을 추가했습니다`, "ok");
        return;
      }
    }
    toast("빈 칸이 없습니다. 격자를 늘리거나 다른 위젯을 줄이거나 빼 주세요", "error");
  };

  const remove = async (id: string) => {
    const w = find(id);
    if (!w || !(await confirmDialog(`"${defOf(w.type)?.label ?? "알 수 없는"}" 위젯을 홈에서 뺄까요? 기록은 그대로 남습니다.`))) return;
    if (selId === id) setSelId(null);
    saveWidgets(latest.current.widgets.filter((x) => x.id !== id));
  };

  // Arrange mode on (with `id` as the selected widget, if any) / off.
  const arrange = (id: string | null) => {
    setMenu(null);
    setArranging(true);
    setSelId(id);
  };
  const stopArranging = () => {
    dragAbort.current?.();
    setArranging(false);
    setSelId(null);
  };
  // Esc and the phone's back button end arrange mode (and close the widget menu first).
  useEscLayer(arranging, stopArranging);
  useEscLayer(!!menu, () => closeMenu(true));
  // Leaving the page mid-drag drops the drag's window listeners too.
  useEffect(() => () => dragAbort.current?.(), []);

  // Opens the widget menu and starts its grace time (see menuAt).
  const openMenu = (id: string, x: number, y: number) => {
    menuAt.current = performance.now();
    backPress.current = null;
    setMenu({ id, x, y });
  };
  // Whether a press now beginning on the backdrop may close the menu (checked
  // on its pointerdown). That pointerdown cannot come from the finger that
  // opened the menu (it is still down or has lifted), so only the grace time
  // is waited out.
  const menuSettled = () => performance.now() - menuAt.current >= MENU_GRACE_MS;

  // While a drag runs, a touch on the grid must not scroll the page: a finger
  // on a widget body only starts moving it after a short hold (Frame), and its
  // touch-action (pan-y, styles.css) would still let the browser take a
  // vertical slide for scrolling and cancel the drag. Cancelling touchmove
  // stops that. The listener is non-passive and already in place when the
  // touch starts (in arrange mode only): Chrome decides at touchstart whether
  // a touch sequence's moves wait for page listeners at all, so adding one
  // when the drag begins would be too late.
  useEffect(() => {
    const el = grid.current;
    if (!arranging || !el) return;
    const noScroll = (ev: TouchEvent) => {
      if (dragRef.current && ev.cancelable) ev.preventDefault();
    };
    el.addEventListener("touchmove", noScroll, { passive: false });
    return () => el.removeEventListener("touchmove", noScroll);
  }, [arranging]);

  // Starts a move/resize drag. The pointer is captured by the widget element
  // and followed with window listeners (not the widget's own), so the drag
  // keeps working when the pointer leaves the widget. The drag ends with
  // saving on pointerup, and without saving on pointercancel, on losing the
  // capture, on the window losing focus or being hidden, and via dragAbort;
  // every way removes all the listeners, so no drag is left hanging when a
  // release never arrives.
  const startDrag = (p: DragStart, wid: string, mode: "move" | Edge) => {
    const el = grid.current;
    if (!el) return;
    // A new primary press while a drag still runs: that drag's release was lost.
    dragAbort.current?.();
    // The widget as it is now: a touch drag starts a moment after the press.
    const l = latest.current;
    const w = l.widgets.find((x) => x.id === wid);
    if (!w) return;
    setSelId(w.id);
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    const gx = parseFloat(cs.columnGap) || 0;
    const gy = parseFloat(cs.rowGap) || 0;
    // Cell pitch = (grid width minus all gaps) / columns, plus one gap.
    const d: Drag = { id: w.id, mode, pid: p.pid, sx: p.x, sy: p.y, cw: (r.width - gx * (l.cols - 1)) / l.cols + gx, ch: (r.height - gy * (l.rows - 1)) / l.rows + gy, start: w, cur: w };
    dragRef.current = d;
    setDrag(d);
    // Capture fails when the pointer is already gone; the other end paths still apply.
    let cap: Element | null = null;
    try {
      p.el.setPointerCapture(p.pid);
      cap = p.el;
    } catch {
      cap = null;
    }
    // The ref, not `drag` state: these listeners were made once, at the start,
    // and would otherwise keep seeing that first render's values.
    const move = (ev: PointerEvent) => {
      const c = dragRef.current;
      if (!c || ev.pointerId !== c.pid) return;
      const L = latest.current;
      const dx = Math.round((ev.clientX - c.sx) / c.cw);
      const dy = Math.round((ev.clientY - c.sy) / c.ch);
      const s = c.start;
      // Snapped to whole cells and kept inside the grid; overlap is allowed
      // while dragging (shown by dropPlan's preview / the `bad` style) and is checked on release.
      const cur = c.mode === "move" ? { ...s, x: clamp(s.x + dx, 0, L.cols - s.w), y: clamp(s.y + dy, 0, L.rows - s.h) } : resizeBy(s, c.mode, dx, dy, L.cols, L.rows);
      // Same cell as before: skip the re-render.
      if (cur.x === c.cur.x && cur.y === c.cur.y && cur.w === c.cur.w && cur.h === c.cur.h) return;
      dragRef.current = { ...c, cur };
      setDrag(dragRef.current);
    };
    let done = false;
    const end = (commit: boolean) => {
      if (done) return;
      done = true;
      const c = dragRef.current;
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("lostpointercapture", lost);
      window.removeEventListener("blur", abort);
      document.removeEventListener("visibilitychange", hidden);
      if (cap?.hasPointerCapture(d.pid)) cap.releasePointerCapture(d.pid);
      if (dragAbort.current === abort) dragAbort.current = null;
      dragRef.current = null;
      setDrag(null);
      // Interrupted (the system took the touch, the window went away, ...): nothing was dropped, nothing changes.
      if (!commit || !c) return;
      const L = latest.current;
      const from = L.widgets.find((x) => x.id === c.id);
      if (!from || (c.cur.x === from.x && c.cur.y === from.y && c.cur.w === from.w && c.cur.h === from.h)) return;
      // Dropped where it may not go: it goes back where it was.
      const next = dropPlan(L, { ...from, x: c.cur.x, y: c.cur.y, w: c.cur.w, h: c.cur.h }, from);
      if (next) saveWidgets(next);
    };
    const abort = () => end(false);
    const up = (ev: PointerEvent) => ev.pointerId === d.pid && end(true);
    const cancel = (ev: PointerEvent) => ev.pointerId === d.pid && end(false);
    // Only the widget's own capture counts: moving the capture onto it from the
    // touched child (the browser's implicit touch capture) also fires this, on that child.
    // After a normal release this comes after pointerup and finds the drag already ended.
    const lost = (ev: PointerEvent) => ev.pointerId === d.pid && ev.target === cap && end(false);
    const hidden = () => document.visibilityState === "hidden" && end(false);
    dragAbort.current = abort;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("lostpointercapture", lost);
    window.addEventListener("blur", abort);
    document.addEventListener("visibilitychange", hidden);
  };

  // Keyboard: Enter opens, the menu key opens the menu; in arrange mode the
  // arrows move the focused widget, Shift+arrows resize it, Enter / Esc end it.
  const onKey = (e: RKeyboardEvent<HTMLDivElement>, w: Widget) => {
    const t = e.target as HTMLElement;
    if (arranging) {
      const dir: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
      const d = dir[e.key];
      if (d) {
        e.preventDefault();
        setSelId(w.id);
        const L = latest.current;
        const cur = L.widgets.find((x) => x.id === w.id);
        if (!cur) return;
        const c = e.shiftKey ? { ...cur, w: cur.w + d[0], h: cur.h + d[1] } : { ...cur, x: cur.x + d[0], y: cur.y + d[1] };
        if (fits(c, L.widgets, L.cols, L.rows)) patch(w.id, { x: c.x, y: c.y, w: c.w, h: c.h });
      } else if (e.key === "Enter" || e.key === "Escape") {
        e.preventDefault();
        stopArranging();
      }
      return;
    }
    // Typing in the widget's own fields stays theirs.
    if (t !== e.currentTarget && !t.matches("[data-go]")) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      open(w, t);
    }
  };
  // The selected widget takes the keyboard; closing the menu gives it back.
  const focusWidget = (id: string | null) => id && (document.querySelector(`[data-wid="${CSS.escape(id)}"]`) as HTMLElement | null)?.focus({ preventScroll: true });
  useEffect(() => {
    if (selId) focusWidget(selId);
  }, [selId]);
  const closeMenu = (refocus: boolean) => {
    const id = menu?.id ?? null;
    setMenu(null);
    if (refocus) focusWidget(id);
  };

  // The widgets the edit bar, the menu and the settings dialog are about
  // (undefined when that is closed or the widget is gone).
  const editW = arranging ? find(selId) : undefined;
  // Whether the edit bar's −/+ change would still fit (disables the button).
  const can = (p: Partial<Widget>) => !!editW && fits({ ...editW, ...p }, layout.widgets, layout.cols, layout.rows);
  const menuW = menu ? find(menu.id) : undefined;
  const menuDef = menuW ? defOf(menuW.type) : undefined;
  const cfgW = find(cfgId);
  const cfgDef = cfgW ? defOf(cfgW.type) : undefined;
  // While dragging: where every widget would end up on release (null = not allowed there).
  const plan = drag ? dropPlan(layout, drag.cur, layout.widgets.find((x) => x.id === drag.id) ?? drag.start) : null;
  const d = parseYmd(day);

  return (
    <div className={`home ${arranging ? "arranging" : ""}`}>
      <PageHeader
        title={`${d.getMonth() + 1}월 ${d.getDate()}일 ${WEEKDAYS[d.getDay()]}요일`}
        // The sidebar's home icon, like every other page's header (and the "홈" fallback title).
        icon={pageIcon("/")}
        // The phone header is one fixed row, so the hint lives only in the
        // add-widget dialog there; a PC header has room for it.
        sub={isAndroid ? undefined : HOW}
        actions={
          <>
            {arranging ? (
              <button className="btn" onClick={stopArranging} aria-label="배치 완료" title="배치 완료"><Icon svg={checkIcon} /> <span className="btn-label">완료</span></button>
            ) : (
              <MenuButton
                className="btn"
                name="홈 화면 편집"
                label={<><Icon svg={editIcon} /> <span className="btn-label">편집</span></>}
                items={[
                  { icon: arrangeIcon, label: "위젯 배치", onPick: () => arrange(null) },
                  { icon: widgetIcon, label: "위젯 추가", onPick: () => setAdding(true) },
                  { icon: gridIcon, label: `격자 크기 (${layout.cols}×${layout.rows})`, onPick: () => setGridOpen(true) },
                ]}
              />
            )}
            <MenuButton
              className="btn primary"
              name="새로 기록하기"
              label={<><Icon svg={addIcon} /> <span className="btn-label">추가</span></>}
              items={[
                { icon: walletIcon, label: "지출", onPick: () => nav(link.newExpense) },
                { icon: checklistIcon, label: "할 일", onPick: () => nav(link.newTask) },
                { icon: calendarIcon, label: "일정", onPick: () => nav(link.newEvent({ title: "", date: today(), start: "09:00", end: "10:00", allDay: false })) },
                { icon: memoIcon, label: "메모", onPick: () => nav(link.newMemo) },
                { icon: diaryIcon, label: "오늘 일기", onPick: () => nav(link.diaryDay(today())) },
              ]}
            />
          </>
        }
      />
      <div
        ref={grid}
        className={`home-grid ${arranging ? "arranging" : ""}`}
        style={{ ["--cols" as any]: layout.cols, ["--rows" as any]: layout.rows, ["--row-min" as any]: isAndroid ? "64px" : "84px" }}
        // In arrange mode a long press anywhere on the grid (a drag held still,
        // a press on an empty cell) must not start the WebView's text selection.
        onContextMenu={arranging ? (e) => e.preventDefault() : undefined}
      >
        {/* In arrange mode the otherwise invisible cells are drawn as a backdrop; a tap on one unselects. */}
        {arranging &&
          Array.from({ length: layout.cols * layout.rows }, (_, i) => (
            <div key={`c${i}`} className="home-cell" style={{ gridColumn: (i % layout.cols) + 1, gridRow: Math.floor(i / layout.cols) + 1 }} onClick={() => setSelId(null)} />
          ))}
        {layout.widgets.map((w) => {
          // While dragging, every widget is drawn where it would land, not where it is saved.
          const shown = (drag && (plan?.find((x) => x.id === w.id) ?? (drag.id === w.id ? drag.cur : undefined))) || w;
          return (
            <Frame
              key={w.id}
              w={shown}
              def={defOf(w.type)}
              editing={arranging}
              selected={arranging && selId === w.id}
              bad={!!drag && drag.id === w.id && !plan}
              onOpen={(t) => open(w, t)}
              onMenu={(x, y) => openMenu(w.id, x, y)}
              onDrag={(p, mode) => startDrag(p, w.id, mode)}
              onSelect={() => setSelId(w.id)}
              onKey={(e) => onKey(e, w)}
            />
          );
        })}
        {layout.widgets.length === 0 && (
          <button className="home-empty" style={{ gridColumn: `1 / span ${layout.cols}`, gridRow: `1 / span ${layout.rows}` }} onClick={() => setAdding(true)}>
            <Icon svg={addIcon} /> 위젯 추가로 홈 화면을 꾸며 보세요
          </button>
        )}
      </div>

      {/* Arrange mode: the bar with the −/+ buttons for the selected widget, 완료 and the hint. */}
      {arranging && (
        <div className="home-editbar">
          <b className="ellipsis home-editbar-title">{editW ? `${defOf(editW.type)?.label ?? "위젯"} 크기·위치` : "배치 바꾸기"}</b>
          <CellSteps label="가로" v={editW?.w} can={(w) => can({ w })} set={(w) => editW && patch(editW.id, { w })} />
          <CellSteps label="세로" v={editW?.h} can={(h) => can({ h })} set={(h) => editW && patch(editW.id, { h })} />
          <button className="btn primary sm" onClick={stopArranging}>완료</button>
          <span className="faint small home-editbar-hint">
            {moveHint()}(같은 크기 위젯 위에 놓으면 자리 바꿈), 테두리나 모서리를 끌어 크기를 바꿉니다{isAndroid ? "" : " (키보드: 방향키로 옮기기, Shift+방향키로 크기)"}
          </span>
        </div>
      )}

      {/* The widget menu, drawn into <body> (createPortal) so no widget or
          scroll box clips it, kept inside the window, with arrow-key navigation. */}
      {menu &&
        menuW &&
        createPortal(
          <>
            {/* Closes when a press that began on the backdrop after the grace time
                (backPress, menuSettled) ends: a tap / left click on its click, a
                right click (or a long press on the backdrop) on the contextmenu
                that follows it (a right click fires no click). Not on pointerdown: the backdrop would be gone
                before that press ends, and its click would land on the widget
                underneath and open it. Events without such a press never close
                it - the click or contextmenu that can still trail the long press
                that opened the menu (see menuAt) began on the widget, not here.
                The browser's own menu is always blocked. */}
            <div
              className="ctx-back"
              onPointerDown={(e) => { backPress.current = menuSettled() ? e.button : null; }}
              onClick={() => backPress.current === 0 && closeMenu(false)}
              onContextMenu={(e) => {
                e.preventDefault();
                if (backPress.current !== null) closeMenu(false);
              }}
            />
            <div
              className="ctx-menu"
              role="menu"
              ref={menuEl}
              onContextMenu={(e) => e.preventDefault()}
              onKeyDown={(e) => {
                const items = [...e.currentTarget.querySelectorAll("button")];
                const i = items.indexOf(document.activeElement as HTMLButtonElement);
                if (e.key === "Escape") {
                  e.preventDefault();
                  closeMenu(true);
                } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                  e.preventDefault();
                  items[(i + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length]?.focus();
                }
              }}
            >
              {menuDef?.Config && <button role="menuitem" autoFocus onClick={() => { setCfgId(menuW.id); setMenu(null); }}>설정값 변경</button>}
              <button role="menuitem" autoFocus={!menuDef?.Config} onClick={() => arrange(menuW.id)}>크기·위치 변경</button>
              <button role="menuitem" className="danger" onClick={() => { setMenu(null); void remove(menuW.id); }}>위젯 삭제</button>
            </div>
          </>,
          document.body,
        )}

      {cfgW && cfgDef?.Config && <ConfigModal key={cfgW.id} w={cfgW} def={cfgDef} onSave={(cfg) => patch(cfgW.id, { cfg })} onClose={() => setCfgId(null)} />}

      <Modal open={adding} onClose={() => setAdding(false)} title="위젯 추가" wide>
        <div className="faint small" style={{ marginBottom: 10 }}>빈 칸에 놓입니다. {HOW}.</div>
        <div className="widget-picker">
          {DEFS.map((def) => (
            <button key={def.type} className="widget-pick" onClick={() => add(def)}>
              <span className="widget-pick-icon"><WidgetIcon def={def} size={22} /></span>
              <span className="stack-tight">
                <b>{def.label}</b>
                <span className="faint small">{def.desc}</span>
              </span>
            </button>
          ))}
        </div>
      </Modal>

      {/* Grid size: never smaller than the placed widgets need (minGrid). */}
      {gridOpen && (
        <GridModal
          layout={layout}
          onSave={(cols, rows) => {
            const l = latest.current;
            const m = minGrid(l);
            setLayout({ ...l, cols: Math.max(cols, m.cols), rows: Math.max(rows, m.rows) });
          }}
          onReset={async () => {
            if (!(await confirmDialog("홈 화면을 처음 배치로 되돌릴까요? 지금 놓인 위젯과 격자 설정이 바뀝니다."))) return;
            stopArranging();
            setLayout(defaultLayout());
            setGridOpen(false);
          }}
          onClose={() => setGridOpen(false)}
        />
      )}
    </div>
  );
}
