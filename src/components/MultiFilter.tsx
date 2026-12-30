import { CSSProperties, KeyboardEvent as RKeyboardEvent, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { OptionItem } from "../lib/hooks";
import { safeInsets } from "../lib/safeArea";
import { Chip, SteadyText, useEscLayer } from "./ui";
import { Icon } from "./Icon";
import caretDownIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";
import checkIcon from "@material-symbols/svg-400/rounded/check.svg?raw";

/**
 * The pop-up of a filter-row button (MultiFilter, ChoiceMenu): drawn into
 * <body> with fixed coordinates (like OptionSelect), so a dialog's scrolling
 * body cannot cut it off. It goes under the button, or above it when there is
 * more room there, clear of the status and navigation bars, and follows the
 * button while the page scrolls or the window resizes. `height` = the list's
 * expected height; `follow` = values that can move the button while open;
 * `fit` = as wide as the button instead of the usual 220px.
 */
function usePopup(open: boolean, height: number, follow: unknown, fit = false) {
  const btn = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<CSSProperties>({});
  const place = () => {
    const r = btn.current?.getBoundingClientRect();
    if (!r) return;
    const ins = safeInsets();
    const below = window.innerHeight - ins.bottom - r.bottom - 8, above = r.top - ins.top - 8;
    const width = fit ? r.width : 220;
    const size = fit ? { width, minWidth: 0 } : { minWidth: width };
    const left = Math.min(Math.max(8, r.left), window.innerWidth - width - 8);
    const down = below >= Math.min(260, height) || below >= above;
    setPos(down ? { left, ...size, top: r.bottom + 4, maxHeight: Math.min(320, below) } : { left, ...size, bottom: window.innerHeight - r.top + 4, maxHeight: Math.min(320, above) });
  };
  // Before the first paint of the open pop-up, and again when `follow` changes.
  useLayoutEffect(() => {
    if (open) place();
  }, [open, follow]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!open) return;
    // Scrolling the page (not the list itself) or resizing moves it along.
    // A resize's target is the window (not a Node), which contains() rejects.
    const move = (e: Event) => !(e.target instanceof Node && pop.current?.contains(e.target)) && place();
    window.addEventListener("scroll", move, true);
    window.addEventListener("resize", move);
    return () => {
      window.removeEventListener("scroll", move, true);
      window.removeEventListener("resize", move);
    };
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  return { btn, pop, pos };
}

/**
 * A filter button that picks several options of one set at once; none picked = no filter.
 * `value` holds the picked option ids and `onChange` gets the new list (the
 * caller stores it, usually with useIdList). Archived options only show while
 * picked. The pop-up closes when the transparent backdrop behind it is clicked.
 * The button has one width whatever is picked (a long name is cut), so the
 * filters beside it stay in place. `widthOf` = the label of a filter beside it
 * whose width it takes too, so the two are drawn equally wide. `fit` = the
 * pop-up is as wide as the button; a longer option name takes several lines.
 * Keys: opening puts the focus on the first check box; Tab past either end, or
 * Esc, closes it and focus goes back to the button.
 * Used by: features/goals/Goals, features/ledger/Expenses, features/ledger/Lists, home widgets (goals).
 */
export function MultiFilter({ options, value, onChange, label, widthOf, fit }: { options: OptionItem[]; value: number[]; onChange: (v: number[]) => void; label: string; widthOf?: string; fit?: boolean }) {
  const [open, setOpen] = useState(false);
  const picked = options.filter((o) => value.includes(o.id));
  const visible = options.filter((o) => !o.archived || value.includes(o.id));
  const toggle = (id: number) => onChange(value.includes(id) ? value.filter((x) => x !== id) : [...value, id]);
  const { btn, pop, pos } = usePopup(open, visible.length * 36 + 50, value.join(), fit);
  const close = () => {
    setOpen(false);
    btn.current?.focus({ preventScroll: true });
  };
  useEscLayer(open, close);
  // The pop-up is drawn at the end of <body>: without this, Tab would go
  // through the whole page behind it first.
  useEffect(() => {
    if (open) (pop.current?.querySelector<HTMLElement>("input") ?? pop.current)?.focus({ preventScroll: true });
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  const onKey = (e: RKeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "Tab") return;
    const list = [...(pop.current?.querySelectorAll<HTMLElement>("input, button:not([disabled])") ?? [])];
    const at = document.activeElement;
    if (list.length && at !== (e.shiftKey ? list[0] : list[list.length - 1]) && !(e.shiftKey && at === pop.current)) return;
    e.preventDefault();
    close();
  };
  // The button turns itself off, which would drop the focus.
  const clear = () => {
    const stays = visible.findIndex((o) => !o.archived);
    (pop.current?.querySelectorAll<HTMLElement>("input")[stays] ?? pop.current)?.focus({ preventScroll: true });
    onChange([]);
  };
  const text = picked.length === 0 ? `${label} 전체` : picked.length === 1 ? picked[0].label : `${label} ${picked.length}개`;

  return (
    <div className="add-menu multi-filter">
      <button
        ref={btn}
        type="button"
        className={`btn ${picked.length ? "on" : ""}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={picked.length ? picked.map((o) => o.label).join(", ") : undefined}
        onClick={() => setOpen(!open)}
      >
        <SteadyText sizes={(widthOf ? [label, widthOf] : [label]).flatMap((l) => [`${l} 전체`, `${l} 88개`])}>{text}</SteadyText>
        <Icon svg={caretDownIcon} size={18} />
      </button>
      {open &&
        createPortal(
          <>
            <div className="multi-filter-back" onClick={() => setOpen(false)} />
            <div ref={pop} className={`add-menu-pop multi-filter-pop ${fit ? "fit" : ""}`} role="dialog" aria-label={label} tabIndex={-1} style={pos} onKeyDown={onKey}>
              {visible.length === 0 && <div className="faint small" style={{ padding: 8 }}>선택값이 없습니다</div>}
              {visible.map((o) => (
                <label key={o.id} className="multi-filter-item">
                  <input type="checkbox" checked={value.includes(o.id)} onChange={() => toggle(o.id)} />
                  <Chip label={o.label} color={o.color} />
                </label>
              ))}
              {visible.length > 0 && <button type="button" disabled={value.length === 0} onClick={clear}>모두 해제</button>}
            </div>
          </>,
          document.body,
        )}
    </div>
  );
}

/**
 * A filter-row button that picks one of a few fixed choices (e.g. the sort),
 * with the same look and pop-up as MultiFilter beside it (a native <select>
 * looks different on every system). `items` = [key, label] pairs; `short` = a
 * shorter text drawn for some of them (e.g. with an arrow), while the tooltip
 * and screen readers keep the full label. The pop-up is as wide as the button; `wide` = 220px
 * for a narrow button or long names, which then take several lines.
 * Keys: Enter/Space/↓ open it on the chosen entry; ↓/↑/Home/End move;
 * Enter/Space choose; Esc or Tab close it and focus goes back to the button.
 * Used by: features/goals/Goals, features/ledger/Expenses (phone), features/diary/Diary (template).
 */
export function ChoiceMenu<T extends string>({ value, items, short, wide, onChange, label }: { value: T; items: readonly (readonly [T, string])[]; short?: Partial<Record<T, string>>; wide?: boolean; onChange: (v: T) => void; label: string }) {
  const [open, setOpen] = useState(false);
  const { btn, pop, pos } = usePopup(open, items.length * 38 + 10, null, !wide);
  const close = () => {
    setOpen(false);
    btn.current?.focus();
  };
  useEscLayer(open, close);
  // Focus starts on the chosen entry.
  useEffect(() => {
    if (open) pop.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus({ preventScroll: true });
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  const onKey = (e: RKeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Tab") {
      e.preventDefault();
      close();
      return;
    }
    const list = [...(pop.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? [])];
    const i = list.findIndex((x) => x === document.activeElement);
    const to = { ArrowDown: Math.min(list.length - 1, i + 1), ArrowUp: Math.max(0, i - 1), Home: 0, End: list.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    list[to]?.focus();
  };
  const drawn = ([k, l]: readonly [T, string]) => short?.[k] ?? l;
  const cur = items.find(([k]) => k === value);
  const name = cur ? `${label}: ${cur[1]}` : label;
  return (
    <div className="add-menu multi-filter">
      <button
        ref={btn}
        type="button"
        className="btn"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={name}
        title={name}
        onClick={() => setOpen(!open)}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown" && !open) {
            e.preventDefault();
            setOpen(true);
          }
        }}
      >
        <SteadyText sizes={items.map(drawn)}>{cur ? drawn(cur) : label}</SteadyText>
        <Icon svg={caretDownIcon} size={18} />
      </button>
      {open &&
        createPortal(
          <>
            <div className="multi-filter-back" onClick={() => setOpen(false)} />
            <div ref={pop} className={`add-menu-pop multi-filter-pop fit ${wide ? "wide" : ""}`} role="menu" aria-label={label} style={pos} onKeyDown={onKey}>
              {items.map(([k, l]) => (
                <button
                  key={k}
                  type="button"
                  role="menuitemradio"
                  aria-checked={k === value}
                  aria-label={l}
                  title={short?.[k] && l}
                  onClick={() => {
                    close();
                    if (k !== value) onChange(k);
                  }}
                >
                  <span className="grow">{drawn([k, l])}</span>
                  {k === value && <span className="opt-check" aria-hidden><Icon svg={checkIcon} size={16} /></span>}
                </button>
              ))}
            </div>
          </>,
          document.body,
        )}
    </div>
  );
}
