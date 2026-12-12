import { CSSProperties, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { OptionItem } from "../lib/hooks";
import { safeInsets } from "../lib/safeArea";
import { Chip } from "./ui";
import { Icon } from "./Icon";
import caretDownIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";

/**
 * A filter button that picks several options of one set at once; none picked = no filter.
 * `value` holds the picked option ids and `onChange` gets the new list (the
 * caller stores it, usually with useIdList). Archived options only show while
 * picked. The pop-up closes when the transparent backdrop behind it is clicked.
 * The pop-up is drawn into <body> with fixed coordinates (like OptionSelect),
 * so a dialog's scrolling body cannot cut it off; it opens above the button
 * when there is more room there.
 * Used by: features/goals/Goals, features/ledger/Expenses, features/ledger/Lists, home widgets (goals).
 */
export function MultiFilter({ options, value, onChange, label }: { options: OptionItem[]; value: number[]; onChange: (v: number[]) => void; label: string }) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<CSSProperties>({});
  const btn = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  const picked = options.filter((o) => value.includes(o.id));
  const visible = options.filter((o) => !o.archived || value.includes(o.id));
  const toggle = (id: number) => onChange(value.includes(id) ? value.filter((x) => x !== id) : [...value, id]);

  // Place the pop-up under the button, or above it when there is more room
  // there, keeping it clear of the status and navigation bars.
  const place = () => {
    const r = btn.current?.getBoundingClientRect();
    if (!r) return;
    const ins = safeInsets();
    const below = window.innerHeight - ins.bottom - r.bottom - 8, above = r.top - ins.top - 8;
    const width = 220;
    const left = Math.min(Math.max(8, r.left), window.innerWidth - width - 8);
    const down = below >= Math.min(260, visible.length * 36 + 50) || below >= above;
    setPos(down ? { left, minWidth: width, top: r.bottom + 4, maxHeight: Math.min(320, below) } : { left, minWidth: width, bottom: window.innerHeight - r.top + 4, maxHeight: Math.min(320, above) });
  };
  // Picking a value renames the button, which can move it (the filter row
  // wraps differently): follow it.
  useLayoutEffect(() => {
    if (open) place();
  }, [open, value]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!open) return;
    // Scrolling the page (not the list itself) or resizing moves it along.
    const move = (e: Event) => !pop.current?.contains(e.target as Node) && place();
    window.addEventListener("scroll", move, true);
    window.addEventListener("resize", move);
    return () => {
      window.removeEventListener("scroll", move, true);
      window.removeEventListener("resize", move);
    };
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="add-menu multi-filter">
      <button
        ref={btn}
        type="button"
        className={`btn ${picked.length ? "on" : ""}`}
        onClick={() => {
          if (!open) place();
          setOpen(!open);
        }}
      >
        {picked.length === 0 ? `${label} 전체` : picked.length === 1 ? picked[0].label : `${label} ${picked.length}개`}
        <Icon svg={caretDownIcon} size={18} />
      </button>
      {open &&
        createPortal(
          <>
            <div className="multi-filter-back" onClick={() => setOpen(false)} />
            <div ref={pop} className="add-menu-pop multi-filter-pop" style={pos}>
              {visible.length === 0 && <div className="faint small" style={{ padding: 8 }}>선택값이 없습니다</div>}
              {visible.map((o) => (
                <label key={o.id} className="multi-filter-item">
                  <input type="checkbox" checked={value.includes(o.id)} onChange={() => toggle(o.id)} />
                  <Chip label={o.label} color={o.color} />
                </label>
              ))}
              {value.length > 0 && <button type="button" onClick={() => onChange([])}>모두 해제</button>}
            </div>
          </>,
          document.body,
        )}
    </div>
  );
}
