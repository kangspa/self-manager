import { KeyboardEvent as RKeyboardEvent, PointerEvent as RPointerEvent, useRef } from "react";
import { Icon } from "../../components/Icon";
import helpIcon from "@material-symbols/svg-400/rounded/help.svg?raw";
import { WidgetDef } from "./widgets";
import { Widget } from "./layout";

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
 * One widget. A tap / left click (or Enter) opens its page (or the row's own
 * link); a long press (touch), right click or the menu key (Shift+F10) opens
 * its menu. While it is being resized it only drags (or moves with the arrow keys).
 *
 * Props: `w` the widget (already at its dragged position), `def` its kind
 * (undefined = unknown, e.g. made by a newer app version), `editing` = in
 * resize mode, `bad` = the dragged spot is not allowed; the on* callbacks
 * report back to Home.
 */
export function Frame({ w, def, editing, bad, onOpen, onMenu, onDrag, onKey }: {
  w: Widget;
  def: WidgetDef | undefined;
  editing: boolean;
  bad: boolean;
  onOpen: (target: HTMLElement) => void;
  onMenu: (x: number, y: number) => void;
  onDrag: (e: RPointerEvent, mode: "move" | "resize") => void;
  onKey: (e: RKeyboardEvent<HTMLDivElement>) => void;
}) {
  // The long-press timer and where the press began (null once it moved or fired).
  const timer = useRef<number | undefined>(undefined);
  const start = useRef<{ x: number; y: number } | null>(null);
  // A long press may also bring a contextmenu event (and a click): one menu
  // per press, and no navigation. A mouse right click always opens it.
  // `press` numbers the touches, `opened` is the touch that already opened the
  // menu, `holding` is true while a finger is down, and `menuAt` is when the
  // menu last opened (a click right after that is ignored).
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
  // The `contains` checks below: React passes events from a dialog the widget
  // opened (drawn elsewhere in the page) up through this frame too; those are ignored.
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
        // At the pointer; the keyboard menu key gives no usable position, so
        // then near the widget's top-left corner.
        const r = e.currentTarget.getBoundingClientRect();
        const inside = e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
        menu(inside ? e.clientX : r.left + 16, inside ? e.clientY : r.top + 16, fromPress);
      }}
      onKeyDown={(e) => e.currentTarget.contains(e.target as Node) && onKey(e)}
      onClick={(e) => {
        if (!e.currentTarget.contains(e.target as Node)) return;
        // The click that ends a long press arrives after the menu opened: not a tap.
        if (editing || Date.now() - menuAt.current < 800) return;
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
      {editing && <div className="widget-handle" aria-label="크기 조절" />}
    </div>
  );
}
