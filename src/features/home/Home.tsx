import { KeyboardEvent as RKeyboardEvent, PointerEvent as RPointerEvent, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useNavigate } from "react-router-dom";
import { usePrefJson } from "../../lib/uiPrefs";
import { isAndroid } from "../../lib/platform";
import { WEEKDAYS } from "../../lib/date";
import { confirmDialog, Modal, PageHeader, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import removeIcon from "@material-symbols/svg-400/rounded/remove.svg?raw";
import gridIcon from "@material-symbols/svg-400/rounded/grid_view.svg?raw";
import { defOf, DEFS, WidgetDef } from "./widgets";
import { defaultLayout, findFree, fits, HOME_KEY, Layout, minGrid, newWidgetId, readLayout, Widget } from "./layout";
import { Frame, WidgetIcon } from "./WidgetFrame";
import { ConfigModal, GridModal } from "./HomeDialogs";

/**
 * The home screen (route "/"): a grid of widgets the user arranges freely.
 *
 * Flow: the layout (grid size + widgets, see layout.ts) is a synced screen
 * preference, one for PCs and one for phones. Each widget is drawn by <Frame>
 * (WidgetFrame.tsx), which reports taps, long presses / right clicks and keys
 * back here:
 *   tap            -> open the widget's page (or the clicked row's own link)
 *   long press / right click -> small menu: 설정값 변경 / 크기 변경 / 위젯 삭제
 *   크기 변경       -> "resize mode" (editId): the grid shows its cells, the
 *                     widget can be dragged to move it, dragged by its corner
 *                     to resize it, or changed with the edit bar / arrow keys.
 * "위젯 추가" (header) puts a new widget in the first free spot; "격자" opens GridModal.
 *
 * Used by: app/App.tsx (the home route).
 */

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
/** The usage hint under the title (and in the add dialog): touch vs mouse wording. */
const HOW = isAndroid ? "누르면 그 메뉴로 이동 · 길게 누르면 설정값·크기 변경" : "클릭하면 그 메뉴로 이동 · 우클릭하면 설정값·크기 변경";

/**
 * A drag in progress (resize mode only). `sx`/`sy`: pointer position at the
 * start; `cw`/`ch`: one cell's width/height in pixels including the gap, so a
 * pixel offset divided by them is an offset in cells; `start`: the widget as it
 * was; `cur`: where it would land now (drawn live, saved only on release).
 */
type Drag = { id: string; mode: "move" | "resize"; sx: number; sy: number; cw: number; ch: number; start: Widget; cur: Widget };

/**
 * The home page component. State kept here: the layout, which widget's menu is
 * open (`menu`), which one is in resize mode (`editId`), which one's settings
 * dialog is open (`cfgId`), the add / grid dialogs, and the current drag.
 */
export default function Home() {
  const [layout, setLayout] = usePrefJson<Layout>(HOME_KEY, readLayout);
  // Handlers that run later (drags, dialogs) read the newest layout, not the one of their render.
  const latest = useRef(layout);
  latest.current = layout;
  const nav = useNavigate();
  const grid = useRef<HTMLDivElement>(null);
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(null);
  const [editId, setEditId] = useState<string | null>(null);
  const [cfgId, setCfgId] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [gridOpen, setGridOpen] = useState(false);
  const [drag, setDrag] = useState<Drag | null>(null);
  const dragRef = useRef<Drag | null>(null);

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
        saveWidgets([...l.widgets, { id: newWidgetId(), type: d.type, ...at, w, h, cfg: {} }]);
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
    if (editId === id) setEditId(null);
    saveWidgets(latest.current.widgets.filter((x) => x.id !== id));
  };

  // Starts a move/resize drag. The pointer is followed with window listeners
  // (not the widget's own), so the drag keeps working when the pointer leaves
  // the widget; they are removed again when the press ends.
  const startDrag = (e: RPointerEvent, w: Widget, mode: "move" | "resize") => {
    const el = grid.current;
    if (!el) return;
    e.preventDefault();
    const l = latest.current;
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    const gx = parseFloat(cs.columnGap) || 0;
    const gy = parseFloat(cs.rowGap) || 0;
    // Cell pitch = (grid width minus all gaps) / columns, plus one gap.
    const d: Drag = { id: w.id, mode, sx: e.clientX, sy: e.clientY, cw: (r.width - gx * (l.cols - 1)) / l.cols + gx, ch: (r.height - gy * (l.rows - 1)) / l.rows + gy, start: w, cur: w };
    dragRef.current = d;
    setDrag(d);
    // The ref, not `drag` state: these listeners were made once, at the start,
    // and would otherwise keep seeing that first render's values.
    const move = (ev: PointerEvent) => {
      const c = dragRef.current;
      if (!c) return;
      const L = latest.current;
      const dx = Math.round((ev.clientX - c.sx) / c.cw);
      const dy = Math.round((ev.clientY - c.sy) / c.ch);
      const s = c.start;
      // Snapped to whole cells and kept inside the grid; overlap is allowed
      // while dragging (the frame gets the `bad` style) and is checked on release.
      const cur = c.mode === "move" ? { ...s, x: clamp(s.x + dx, 0, L.cols - s.w), y: clamp(s.y + dy, 0, L.rows - s.h) } : { ...s, w: clamp(s.w + dx, 1, L.cols - s.x), h: clamp(s.h + dy, 1, L.rows - s.y) };
      // Same cell as before: skip the re-render.
      if (cur.x === c.cur.x && cur.y === c.cur.y && cur.w === c.cur.w && cur.h === c.cur.h) return;
      dragRef.current = { ...c, cur };
      setDrag(dragRef.current);
    };
    const end = (commit: boolean) => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", abort);
      const c = dragRef.current;
      dragRef.current = null;
      setDrag(null);
      // Interrupted (the system took the touch): nothing was dropped, nothing changes.
      if (!commit) return;
      const L = latest.current;
      // Dropped on another widget or off the grid: it goes back where it was.
      if (c && L.widgets.some((x) => x.id === c.id) && fits(c.cur, L.widgets, L.cols, L.rows)) patch(c.id, { x: c.cur.x, y: c.cur.y, w: c.cur.w, h: c.cur.h });
    };
    const up = () => end(true);
    const abort = () => end(false);
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", abort);
  };

  // Keyboard: Enter opens, the menu key opens the menu; while resizing the
  // arrows move it and Shift+arrows resize it.
  const onKey = (e: RKeyboardEvent<HTMLDivElement>, w: Widget) => {
    const t = e.target as HTMLElement;
    if (editId === w.id) {
      const dir: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
      const d = dir[e.key];
      if (d) {
        e.preventDefault();
        const L = latest.current;
        const cur = L.widgets.find((x) => x.id === w.id);
        if (!cur) return;
        const c = e.shiftKey ? { ...cur, w: cur.w + d[0], h: cur.h + d[1] } : { ...cur, x: cur.x + d[0], y: cur.y + d[1] };
        if (fits(c, L.widgets, L.cols, L.rows)) patch(w.id, { x: c.x, y: c.y, w: c.w, h: c.h });
      } else if (e.key === "Enter" || e.key === "Escape") {
        e.preventDefault();
        setEditId(null);
      }
      return;
    }
    // Typing in the widget's own fields stays theirs.
    if (t !== e.currentTarget && !t.matches("[data-go]")) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      if (editId) setEditId(null);
      else open(w, t);
    }
  };
  // The widget being resized takes the keyboard; closing the menu gives it back.
  const focusWidget = (id: string | null) => id && (document.querySelector(`[data-wid="${CSS.escape(id)}"]`) as HTMLElement | null)?.focus();
  useEffect(() => {
    if (editId) focusWidget(editId);
  }, [editId]);
  const closeMenu = (refocus: boolean) => {
    const id = menu?.id ?? null;
    setMenu(null);
    if (refocus) focusWidget(id);
  };

  // The widgets the resize bar, the menu and the settings dialog are about
  // (undefined when that is closed or the widget is gone).
  const editW = find(editId);
  // Whether the edit bar's −/+ change would still fit (disables the button).
  const can = (p: Partial<Widget>) => !!editW && fits({ ...editW, ...p }, layout.widgets, layout.cols, layout.rows);
  const menuW = menu ? find(menu.id) : undefined;
  const menuDef = menuW ? defOf(menuW.type) : undefined;
  const cfgW = find(cfgId);
  const cfgDef = cfgW ? defOf(cfgW.type) : undefined;
  const d = new Date();

  return (
    <div className="home">
      <PageHeader
        title={`${d.getMonth() + 1}월 ${d.getDate()}일 ${WEEKDAYS[d.getDay()]}요일`}
        sub={HOW}
        subWrap
        actions={
          <>
            <button className="btn" onClick={() => setGridOpen(true)} aria-label={`홈 격자 크기 ${layout.cols}×${layout.rows}`} title="홈 격자 크기"><Icon svg={gridIcon} /> <span className="btn-label">격자 {layout.cols}×{layout.rows}</span></button>
            <button className="btn primary" onClick={() => setAdding(true)}><Icon svg={addIcon} /> 위젯 추가</button>
          </>
        }
      />
      <div
        ref={grid}
        className={`home-grid ${editId ? "arranging" : ""}`}
        style={{ ["--cols" as any]: layout.cols, ["--rows" as any]: layout.rows, ["--row-min" as any]: isAndroid ? "64px" : "84px" }}
      >
        {/* In resize mode the otherwise invisible cells are drawn as a backdrop. */}
        {editId &&
          Array.from({ length: layout.cols * layout.rows }, (_, i) => (
            <div key={`c${i}`} className="home-cell" style={{ gridColumn: (i % layout.cols) + 1, gridRow: Math.floor(i / layout.cols) + 1 }} />
          ))}
        {layout.widgets.map((w) => {
          // The dragged widget is drawn where it would land, not where it is saved.
          const shown = drag && drag.id === w.id ? drag.cur : w;
          return (
            <Frame
              key={w.id}
              w={shown}
              def={defOf(w.type)}
              editing={editId === w.id}
              bad={!!drag && drag.id === w.id && !fits(drag.cur, layout.widgets, layout.cols, layout.rows)}
              // While one widget is being resized, a tap elsewhere ends that instead of leaving the page.
              onOpen={(t) => (editId ? setEditId(null) : open(w, t))}
              onMenu={(x, y) => {
                setEditId(null);
                setMenu({ id: w.id, x, y });
              }}
              onDrag={(e, mode) => startDrag(e, w, mode)}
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

      {/* Resize mode: the bar with −/+ buttons for the widget being resized. */}
      {editW && (
        <div className="home-editbar">
          <b className="ellipsis">{defOf(editW.type)?.label ?? "위젯"} 크기 변경</b>
          <span className="faint small">위젯을 끌어 옮기고, 오른쪽 아래 모서리를 끌어 크기를 바꿉니다{isAndroid ? "" : " (키보드: 방향키로 옮기기, Shift+방향키로 크기)"}</span>
          <span className="row nowrap">
            가로
            <button className="btn sm" disabled={!can({ w: editW.w - 1 })} onClick={() => patch(editW.id, { w: editW.w - 1 })} aria-label="가로 줄이기" title="가로 줄이기"><Icon svg={removeIcon} size={18} /></button>
            <b className="tabnum">{editW.w}</b>
            <button className="btn sm" disabled={!can({ w: editW.w + 1 })} onClick={() => patch(editW.id, { w: editW.w + 1 })} aria-label="가로 늘리기" title="가로 늘리기"><Icon svg={addIcon} size={18} /></button>
          </span>
          <span className="row nowrap">
            세로
            <button className="btn sm" disabled={!can({ h: editW.h - 1 })} onClick={() => patch(editW.id, { h: editW.h - 1 })} aria-label="세로 줄이기" title="세로 줄이기"><Icon svg={removeIcon} size={18} /></button>
            <b className="tabnum">{editW.h}</b>
            <button className="btn sm" disabled={!can({ h: editW.h + 1 })} onClick={() => patch(editW.id, { h: editW.h + 1 })} aria-label="세로 늘리기" title="세로 늘리기"><Icon svg={addIcon} size={18} /></button>
          </span>
          <button className="btn primary sm" onClick={() => setEditId(null)}>완료</button>
        </div>
      )}

      {/* The widget menu, drawn into <body> (createPortal) so no widget or
          scroll box clips it, kept inside the window, with arrow-key navigation. */}
      {menu &&
        menuW &&
        createPortal(
          <>
            {/* Closes on the next press, not on the release of the press that opened it. */}
            <div className="ctx-back" onPointerDown={() => closeMenu(false)} onContextMenu={(e) => { e.preventDefault(); closeMenu(false); }} />
            <div
              className="ctx-menu"
              role="menu"
              style={{ left: Math.max(8, Math.min(menu.x, window.innerWidth - 188)), top: Math.max(8, Math.min(menu.y, window.innerHeight - 150)) }}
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
              <button role="menuitem" autoFocus={!menuDef?.Config} onClick={() => { setEditId(menuW.id); setMenu(null); }}>크기 변경</button>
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
            setEditId(null);
            setLayout(defaultLayout());
            setGridOpen(false);
          }}
          onClose={() => setGridOpen(false)}
        />
      )}
    </div>
  );
}
