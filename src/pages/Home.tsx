import { KeyboardEvent as RKeyboardEvent, PointerEvent as RPointerEvent, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useNavigate } from "react-router-dom";
import { usePrefJson } from "../lib/uiPrefs";
import { isAndroid } from "../lib/platform";
import { WEEKDAYS } from "../lib/date";
import { confirmDialog, Modal, PageHeader, toast } from "../components/ui";
import { Cfg, defOf, DEFS, WidgetDef } from "./widgets/defs";
import { defaultLayout, findFree, fits, HOME_KEY, Layout, MAX_CELLS, minGrid, newWidgetId, readLayout, Widget } from "./widgets/layout";

const HOLD_MS = 500;
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const HOW = isAndroid ? "누르면 그 메뉴로 이동 · 길게 누르면 설정값·크기 변경" : "클릭하면 그 메뉴로 이동 · 우클릭하면 설정값·크기 변경";

type Drag = { id: string; mode: "move" | "resize"; sx: number; sy: number; cw: number; ch: number; start: Widget; cur: Widget };

/**
 * One widget. A tap / left click (or Enter) opens its page (or the row's own
 * link); a long press (touch), right click or the menu key (Shift+F10) opens
 * its menu. While it is being resized it only drags (or moves with the arrow keys).
 */
function Frame({ w, def, editing, bad, onOpen, onMenu, onDrag, onKey }: {
  w: Widget;
  def: WidgetDef | undefined;
  editing: boolean;
  bad: boolean;
  onOpen: (target: HTMLElement) => void;
  onMenu: (x: number, y: number) => void;
  onDrag: (e: RPointerEvent, mode: "move" | "resize") => void;
  onKey: (e: RKeyboardEvent<HTMLDivElement>) => void;
}) {
  const timer = useRef<number | undefined>(undefined);
  const start = useRef<{ x: number; y: number } | null>(null);
  // A long press may also bring a contextmenu event (and a click): one menu
  // per press, and no navigation. A mouse right click always opens it.
  const press = useRef(0);
  const opened = useRef(-1);
  const holding = useRef(false);
  const menuAt = useRef(0);
  const cancel = () => {
    window.clearTimeout(timer.current);
    start.current = null;
    holding.current = false;
  };
  const menu = (x: number, y: number, fromPress: boolean) => {
    if (fromPress) {
      if (opened.current === press.current) return;
      opened.current = press.current;
    }
    menuAt.current = Date.now();
    onMenu(x, y);
  };
  const note = def?.note?.(w.cfg);
  return (
    <div
      className={`widget ${editing ? "editing" : ""} ${bad ? "bad" : ""}`}
      style={{ gridColumn: `${w.x + 1} / span ${w.w}`, gridRow: `${w.y + 1} / span ${w.h}` }}
      tabIndex={0}
      role="button"
      data-wid={w.id}
      aria-label={`${def?.label ?? "알 수 없는"} 위젯${editing ? " (방향키로 옮기기, Shift+방향키로 크기 변경, Enter로 완료)" : ""}`}
      onPointerDown={(e) => {
        if (!e.currentTarget.contains(e.target as Node)) return; // inside a dialog the widget opened
        if (editing) {
          if (e.pointerType !== "mouse" || e.button === 0) onDrag(e, (e.target as HTMLElement).closest(".widget-handle") ? "resize" : "move");
          return;
        }
        if (e.pointerType === "mouse") return;
        press.current++;
        holding.current = true;
        const x = e.clientX;
        const y = e.clientY;
        start.current = { x, y };
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(() => {
          start.current = null;
          navigator.vibrate?.(15);
          menu(x, y, true);
        }, HOLD_MS);
      }}
      onPointerMove={(e) => {
        const s = start.current;
        if (s && Math.hypot(e.clientX - s.x, e.clientY - s.y) > 10) cancel(); // scrolling, not holding
      }}
      onPointerUp={cancel}
      onPointerCancel={cancel}
      onContextMenu={(e) => {
        if (!e.currentTarget.contains(e.target as Node)) return;
        e.preventDefault();
        // From the press being held (touch / pen), or a mouse or the keyboard menu key.
        const pt = (e.nativeEvent as PointerEvent).pointerType;
        const fromPress = pt ? pt === "touch" || pt === "pen" : holding.current;
        cancel();
        if (editing) return;
        const r = e.currentTarget.getBoundingClientRect();
        const inside = e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
        menu(inside ? e.clientX : r.left + 16, inside ? e.clientY : r.top + 16, fromPress);
      }}
      onKeyDown={(e) => e.currentTarget.contains(e.target as Node) && onKey(e)}
      onClick={(e) => {
        if (!e.currentTarget.contains(e.target as Node)) return;
        if (editing || Date.now() - menuAt.current < 800) return;
        const t = e.target as HTMLElement;
        if (t.closest("input, textarea, select, button, label, a")) return; // the widget's own controls
        onOpen(t);
      }}
    >
      <div className="widget-head">
        <span>{def?.icon ?? "❔"}</span>
        <span className="ellipsis">{def?.label ?? "알 수 없는 위젯"}</span>
        {note && <span className="faint ellipsis">· {note}</span>}
      </div>
      <div className="widget-body">
        {def ? <def.View cfg={w.cfg} w={w.w} h={w.h} /> : <div className="w-empty">이 버전에서 쓸 수 없는 위젯입니다. 앱을 업데이트하거나 위젯을 삭제하세요</div>}
      </div>
      {editing && <div className="widget-handle" aria-label="크기 조절" />}
    </div>
  );
}

function ConfigModal({ w, def, onSave, onClose }: { w: Widget; def: WidgetDef; onSave: (cfg: Cfg) => void; onClose: () => void }) {
  const [draft, setDraftState] = useState<Cfg>(w.cfg);
  // Saved from the ref: a pick made right before "저장" is never lost to a render not yet done.
  const cur = useRef(draft);
  const setDraft = (p: Cfg) => {
    cur.current = { ...cur.current, ...p };
    setDraftState(cur.current);
  };
  const C = def.Config!;
  return (
    <Modal
      open
      onClose={onClose}
      title={`${def.icon} ${def.label} 설정`}
      footer={
        <>
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={() => { onSave(cur.current); onClose(); }}>저장</button>
        </>
      }
    >
      <C cfg={draft} set={setDraft} />
    </Modal>
  );
}

function GridModal({ layout, onSave, onReset, onClose }: { layout: Layout; onSave: (cols: number, rows: number) => void; onReset: () => void; onClose: () => void }) {
  const [cols, setCols] = useState(layout.cols);
  const [rows, setRows] = useState(layout.rows);
  const min = minGrid(layout);
  const Step = ({ label, v, set, lo }: { label: string; v: number; set: (n: number) => void; lo: number }) => (
    <div className="row">
      <span style={{ width: 92 }}>{label}</span>
      <button className="btn sm" disabled={v <= lo} onClick={() => set(v - 1)} aria-label={`${label} 줄이기`}>−</button>
      <b className="tabnum" style={{ width: 28, textAlign: "center" }}>{v}</b>
      <button className="btn sm" disabled={v >= MAX_CELLS} onClick={() => set(v + 1)} aria-label={`${label} 늘리기`}>+</button>
    </div>
  );
  return (
    <Modal
      open
      onClose={onClose}
      title="홈 격자"
      footer={
        <>
          <button className="btn ghost" onClick={onReset}>기본 배치로</button>
          <span className="spacer" />
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={() => { onSave(cols, rows); onClose(); }}>저장</button>
        </>
      }
    >
      <div className="stack">
        <div className="faint small">홈 화면을 가로 × 세로 칸으로 나누고, 위젯은 이 칸에 맞춰 놓입니다. 칸은 화면에 보이지 않습니다.</div>
        <Step label="가로 칸 (열)" v={cols} set={setCols} lo={min.cols} />
        <Step label="세로 칸 (행)" v={rows} set={setRows} lo={min.rows} />
        {(min.cols > 1 || min.rows > 1) && <div className="faint small">놓인 위젯보다 작게는 줄일 수 없습니다 (지금 최소 가로 {min.cols} · 세로 {min.rows}). 먼저 위젯을 옮기거나 줄이세요.</div>}
        <div className="faint small">{isAndroid ? "이 홈 화면은 같은 프로필의 휴대폰끼리만 동기화되고, PC 홈 화면과는 따로입니다." : "이 홈 화면은 같은 프로필의 PC(설치형·무설치)끼리만 동기화되고, 휴대폰 홈 화면과는 따로입니다."}</div>
      </div>
    </Modal>
  );
}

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

  const saveWidgets = (widgets: Widget[]) => setLayout({ ...latest.current, widgets });
  const patch = (id: string, p: Partial<Widget>) => saveWidgets(latest.current.widgets.map((w) => (w.id === id ? { ...w, ...p } : w)));
  const find = (id: string | null) => layout.widgets.find((w) => w.id === id);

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

  const startDrag = (e: RPointerEvent, w: Widget, mode: "move" | "resize") => {
    const el = grid.current;
    if (!el) return;
    e.preventDefault();
    const l = latest.current;
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    const gx = parseFloat(cs.columnGap) || 0;
    const gy = parseFloat(cs.rowGap) || 0;
    const d: Drag = { id: w.id, mode, sx: e.clientX, sy: e.clientY, cw: (r.width - gx * (l.cols - 1)) / l.cols + gx, ch: (r.height - gy * (l.rows - 1)) / l.rows + gy, start: w, cur: w };
    dragRef.current = d;
    setDrag(d);
    const move = (ev: PointerEvent) => {
      const c = dragRef.current;
      if (!c) return;
      const L = latest.current;
      const dx = Math.round((ev.clientX - c.sx) / c.cw);
      const dy = Math.round((ev.clientY - c.sy) / c.ch);
      const s = c.start;
      const cur = c.mode === "move" ? { ...s, x: clamp(s.x + dx, 0, L.cols - s.w), y: clamp(s.y + dy, 0, L.rows - s.h) } : { ...s, w: clamp(s.w + dx, 1, L.cols - s.x), h: clamp(s.h + dy, 1, L.rows - s.y) };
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

  const editW = find(editId);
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
        actions={
          <>
            <button className="btn" onClick={() => setGridOpen(true)} title="홈 격자 크기">격자 {layout.cols}×{layout.rows}</button>
            <button className="btn primary" onClick={() => setAdding(true)}>+ 위젯 추가</button>
          </>
        }
      />
      <div
        ref={grid}
        className={`home-grid ${editId ? "arranging" : ""}`}
        style={{ ["--cols" as any]: layout.cols, ["--rows" as any]: layout.rows, ["--row-min" as any]: isAndroid ? "64px" : "84px" }}
      >
        {editId &&
          Array.from({ length: layout.cols * layout.rows }, (_, i) => (
            <div key={`c${i}`} className="home-cell" style={{ gridColumn: (i % layout.cols) + 1, gridRow: Math.floor(i / layout.cols) + 1 }} />
          ))}
        {layout.widgets.map((w) => {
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
            + 위젯 추가로 홈 화면을 꾸며 보세요
          </button>
        )}
      </div>

      {editW && (
        <div className="home-editbar">
          <b className="ellipsis">{defOf(editW.type)?.label ?? "위젯"} 크기 변경</b>
          <span className="faint small">위젯을 끌어 옮기고, 오른쪽 아래 모서리를 끌어 크기를 바꿉니다{isAndroid ? "" : " (키보드: 방향키로 옮기기, Shift+방향키로 크기)"}</span>
          <span className="row nowrap">
            가로
            <button className="btn sm" disabled={!can({ w: editW.w - 1 })} onClick={() => patch(editW.id, { w: editW.w - 1 })} aria-label="가로 줄이기">−</button>
            <b className="tabnum">{editW.w}</b>
            <button className="btn sm" disabled={!can({ w: editW.w + 1 })} onClick={() => patch(editW.id, { w: editW.w + 1 })} aria-label="가로 늘리기">+</button>
          </span>
          <span className="row nowrap">
            세로
            <button className="btn sm" disabled={!can({ h: editW.h - 1 })} onClick={() => patch(editW.id, { h: editW.h - 1 })} aria-label="세로 줄이기">−</button>
            <b className="tabnum">{editW.h}</b>
            <button className="btn sm" disabled={!can({ h: editW.h + 1 })} onClick={() => patch(editW.id, { h: editW.h + 1 })} aria-label="세로 늘리기">+</button>
          </span>
          <button className="btn primary sm" onClick={() => setEditId(null)}>완료</button>
        </div>
      )}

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
              <span className="widget-pick-icon">{def.icon}</span>
              <span className="stack-tight">
                <b>{def.label}</b>
                <span className="faint small">{def.desc}</span>
              </span>
            </button>
          ))}
        </div>
      </Modal>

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
