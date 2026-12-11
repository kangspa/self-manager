import { KeyboardEvent as RKeyboardEvent, useEffect, useRef } from "react";
import { Icon } from "../../components/Icon";
import helpIcon from "@material-symbols/svg-400/rounded/help.svg?raw";
import { WidgetDef } from "./widgets";
import { Edge, Widget } from "./layout";

/**
 * The frame around one home widget: places it on the grid, draws its header
 * (icon, label, note) and its View, and turns raw pointer / mouse / key events
 * into the few actions Home.tsx cares about (open, menu, drag, key).
 * The hard part is telling a tap, a long press and a scroll apart on touch
 * screens, where one press can fire pointerdown, contextmenu and click.
 *
 * Used by: features/home/Home.tsx.
 */

/**
 * A widget kind's icon (WidgetDef.icon, a Material Symbol's raw SVG); a
 * question-mark icon for an unknown kind. Anything that is not SVG markup
 * (an emoji left in a def) is shown as plain text rather than broken.
 * Used by: Frame below, Home.tsx (the add dialog), HomeDialogs.tsx (settings title).
 */
export function WidgetIcon({ def, size }: { def: WidgetDef | undefined; size?: number }) {
  const svg = def?.icon ?? helpIcon;
  // styles.css keeps every svg.icon from shrinking, so a long label beside it in a
  // narrow widget cannot squeeze the icon.
  return svg.trimStart().startsWith("<svg") ? <Icon svg={svg} size={size} /> : <span>{svg}</span>;
}

/** How long a touch must be held to open the widget menu, in ms. */
export const HOLD_MS = 500;
/**
 * Arrange mode: how long a touch on a widget's body must rest (moving at most
 * ARRANGE_SLOP_PX) before it starts moving the widget, in ms. Until then the
 * touch may still become a page scroll (touch-action: pan-y, styles.css).
 */
const ARRANGE_HOLD_MS = 250;
const ARRANGE_SLOP_PX = 8;

/** Where a drag starts (Frame's onDrag -> Home's startDrag): the pointer, its position, and the widget element that captures it. */
export type DragStart = { pid: number; x: number; y: number; el: Element };

/** The grab handles drawn in arrange mode: four sides and four corners, with their spoken names. */
const HANDLES: [Edge, string][] = [
  ["n", "위쪽 테두리"], ["s", "아래쪽 테두리"], ["e", "오른쪽 테두리"], ["w", "왼쪽 테두리"],
  ["nw", "왼쪽 위 모서리"], ["ne", "오른쪽 위 모서리"], ["sw", "왼쪽 아래 모서리"], ["se", "오른쪽 아래 모서리"],
];

/**
 * One widget. A tap / left click (or Enter) opens its page (or the row's own
 * link); a long press (touch), right click or the menu key (Shift+F10) opens
 * its menu. In arrange mode it only drags: its body moves it (a mouse at once,
 * a finger after resting ARRANGE_HOLD_MS, so a swipe can still scroll the
 * page), the handles on its borders and corners resize it at once (or the
 * arrow keys, see Home's onKey); a tap selects it.
 *
 * Props: `w` the widget (already at its dragged position), `def` its kind
 * (undefined = unknown, e.g. made by a newer app version), `editing` = arrange
 * mode is on, `selected` = the widget the edit bar and the keys act on,
 * `bad` = the dragged spot is not allowed; the on* callbacks report back to Home.
 */
export function Frame({ w, def, editing, selected, bad, onOpen, onMenu, onDrag, onSelect, onKey }: {
  w: Widget;
  def: WidgetDef | undefined;
  editing: boolean;
  selected: boolean;
  bad: boolean;
  onOpen: (target: HTMLElement) => void;
  onMenu: (x: number, y: number) => void;
  onDrag: (p: DragStart, mode: "move" | Edge) => void;
  onSelect: () => void;
  onKey: (e: RKeyboardEvent<HTMLDivElement>) => void;
}) {
  // The hold timer (the menu's long press, or arrange mode's hold before a
  // move) and where the press began (null once it moved or fired).
  const timer = useRef<number | undefined>(undefined);
  const start = useRef<{ x: number; y: number } | null>(null);
  // A long press may also bring a contextmenu event (and, on some WebViews, a
  // click when the finger lifts): one menu per press, and no navigation. A
  // mouse right click always opens it. `press` numbers the touches, `opened`
  // is the touch that already opened the menu, `holding` is true while a
  // finger is down, `swallow` = the next click ends the press that opened
  // the menu (cleared when a new press begins), and `menuAt` is when the
  // menu last opened.
  const press = useRef(0);
  const opened = useRef(-1);
  const holding = useRef(false);
  const swallow = useRef(false);
  const menuAt = useRef(0);
  const cancel = () => {
    window.clearTimeout(timer.current);
    start.current = null;
    holding.current = false;
  };
  // A hold still pending when arrange mode turns on / off (or the widget goes)
  // must not fire into the other mode.
  useEffect(() => () => cancel(), [editing]);
  const menu = (x: number, y: number, fromPress: boolean) => {
    if (fromPress) {
      if (opened.current === press.current) return;
      opened.current = press.current;
      swallow.current = true;
    }
    menuAt.current = Date.now();
    onMenu(x, y);
  };
  // The `contains` checks below: React passes events from a dialog the widget
  // opened (drawn elsewhere in the page) up through this frame too; those are ignored.
  const note = def?.note?.(w.cfg);
  return (
    <div
      className={`widget ${editing ? "editing" : ""} ${selected ? "selected" : ""} ${bad ? "bad" : ""}`}
      style={{ gridColumn: `${w.x + 1} / span ${w.w}`, gridRow: `${w.y + 1} / span ${w.h}` }}
      tabIndex={0}
      role="button"
      data-wid={w.id}
      aria-label={`${def?.label ?? "알 수 없는"} 위젯${editing ? ` (가로 ${w.w}칸, 세로 ${w.h}칸. 방향키로 옮기기, Shift+방향키로 크기 변경, Enter로 완료)` : ""}`}
      onPointerDown={(e) => {
        if (!e.currentTarget.contains(e.target as Node)) return; // inside a dialog the widget opened
        if (editing) {
          // One finger drags; a second one (or a mouse's other buttons) does nothing.
          if (!e.isPrimary || (e.pointerType === "mouse" && e.button !== 0)) return;
          const h = (e.target as HTMLElement).closest<HTMLElement>("[data-edge]");
          const p: DragStart = { pid: e.pointerId, x: e.clientX, y: e.clientY, el: e.currentTarget };
          // A handle, or the mouse anywhere: the drag starts at once.
          if (h || e.pointerType === "mouse") {
            e.preventDefault();
            onDrag(p, h ? (h.dataset.edge as Edge) : "move");
            return;
          }
          // A finger on the body: only after it rests a moment; moving first
          // (onPointerMove), lifting, or the browser taking it for a scroll
          // (pointercancel) ends the wait.
          start.current = { x: p.x, y: p.y };
          window.clearTimeout(timer.current);
          timer.current = window.setTimeout(() => {
            start.current = null;
            navigator.vibrate?.(10);
            onDrag(p, "move");
          }, ARRANGE_HOLD_MS);
          return;
        }
        swallow.current = false;
        // Mice use right click (onContextMenu); touch and pen start the hold timer.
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
        if (s && Math.hypot(e.clientX - s.x, e.clientY - s.y) > (editing ? ARRANGE_SLOP_PX : 10)) cancel(); // scrolling, not holding
      }}
      onPointerUp={cancel}
      onPointerCancel={cancel}
      onContextMenu={(e) => {
        if (!e.currentTarget.contains(e.target as Node)) return;
        e.preventDefault();
        if (editing) return cancel();
        // From the press being held (touch / pen), or a mouse or the keyboard menu key.
        const pt = (e.nativeEvent as PointerEvent).pointerType;
        const fromPress = pt ? pt === "touch" || pt === "pen" : holding.current;
        // At the pointer; the keyboard menu key gives no usable position, so
        // then near the widget's top-left corner.
        const r = e.currentTarget.getBoundingClientRect();
        const inside = e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
        // Stop the timer but keep `holding`: the finger is still down, and a
        // second contextmenu for the same press must still count as fromPress.
        window.clearTimeout(timer.current);
        start.current = null;
        menu(inside ? e.clientX : r.left + 16, inside ? e.clientY : r.top + 16, fromPress);
      }}
      onKeyDown={(e) => e.currentTarget.contains(e.target as Node) && onKey(e)}
      onClick={(e) => {
        if (!e.currentTarget.contains(e.target as Node)) return;
        // Arrange mode: a tap selects (a finger's tap starts no drag that would).
        if (editing) return onSelect();
        // A click that ends the press which opened the menu is not a tap,
        // however long the finger was held; the time check covers a click
        // right after a mouse / keyboard opened menu.
        if (swallow.current || Date.now() - menuAt.current < 800) {
          swallow.current = false;
          return;
        }
        const t = e.target as HTMLElement;
        if (t.closest("input, textarea, select, button, label, a")) return; // the widget's own controls
        onOpen(t);
      }}
    >
      <div className="widget-head">
        <WidgetIcon def={def} size={16} />
        <span className="ellipsis">{def?.label ?? "알 수 없는 위젯"}</span>
        {note && <span className="faint ellipsis">· {note}</span>}
      </div>
      <div className="widget-body">
        {/* The widget's own content; it gets its settings and its size in cells. */}
        {def ? <def.View cfg={w.cfg} w={w.w} h={w.h} /> : <div className="w-empty">이 버전에서 쓸 수 없는 위젯입니다. 앱을 업데이트하거나 위젯을 삭제하세요</div>}
      </div>
      {/* Arrange mode: drag a side or a corner to resize (styles.css sizes and places them). */}
      {editing &&
        HANDLES.map(([edge, name]) => (
          // Pointer-only (aria-hidden): keyboard and screen-reader users resize with Shift+arrows (the widget's label says so).
          <div key={edge} className={`widget-handle h-${edge}`} data-edge={edge} aria-hidden="true" title={`${name}를 끌어 크기 조절`} />
        ))}
    </div>
  );
}
