import { InputHTMLAttributes, useEffect, useRef, useState } from "react";
import { useLateValue } from "../lib/hooks";
import { isDay } from "../lib/links";

/** How long a keyboard may rest before a typed day counts, in ms. */
const PAUSE = 800;

/**
 * A date box for a day that is stored (or used) at every change. While a date is
 * typed the browser reports every step on the way: 0002, 0020, 0202 before 2026,
 * month 1 before 12, and nothing at all while one part is rubbed out. Used at
 * once, each would sort a card elsewhere or drag the other end of a range along.
 * So a typed day is handed on after a short pause, on a key that ends the typing
 * (Enter, Esc, Tab, Alt or Ctrl, so also before Alt+F4), on leaving the box and
 * before anything that would lose it (useLateValue); a typed "" (emptied) the
 * same, but never after a pause. A day chosen in the browser's calendar (always
 * so on a phone) is handed on at once.
 * `onChange` gets a whole day or "". A value the parent does not take is put
 * back on leaving the box.
 * Used by: RangeBoxes, ExpenseEditor, Subscriptions, features/tasks/Tasks,
 * features/goals/GoalDetail, features/work (AiNote, ByProject, WorkItem).
 */
export function DayBox({ value, onChange, onKeyDown, ...rest }: { value: string; onChange: (v: string) => unknown } & Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "value" | "onChange" | "onBlur" | "onPointerDown">) {
  // What the box holds while it is used; null = the parent's value.
  const [typed, setTyped] = useState<string | null>(null);
  useEffect(() => setTyped((t) => (t === value ? null : t)), [value]);
  // The last change came from the keyboard.
  const keys = useRef(false);
  // A typed value not handed on yet, with the onChange of the row it was typed for. One that
  // could not be saved is shown again.
  const late = useLateValue<string>(setTyped);
  return (
    <input
      {...rest}
      type="date"
      value={typed ?? value}
      onPointerDown={() => (keys.current = false)}
      onKeyDown={(e) => {
        keys.current = true;
        if (["Enter", "Escape", "Tab", "Alt", "Control", "Meta"].includes(e.key)) void late.flush();
        onKeyDown?.(e);
      }}
      onChange={(e) => {
        const v = e.target.value;
        setTyped(v);
        late.drop();
        if (v && !(isDay(v) && v >= "1900")) return;
        late.hold(v, onChange, keys.current && v ? PAUSE : undefined);
        if (!keys.current) void late.flush();
      }}
      onBlur={() => {
        void late.flush();
        setTyped(null);
      }}
    />
  );
}

/**
 * The two ends of a range, "시작일 ~ 종료일". Drawn for every period choice
 * (they show the range in effect; changing one makes it a range of your own),
 * so choosing another period never changes the toolbar's height. null = open.
 * Used by: Dashboard, Expenses.
 */
export function RangeBoxes({ from, to, onFrom, onTo, disabled }: { from: string | null; to: string | null; onFrom: (v: string | null) => void; onTo: (v: string | null) => void; disabled?: boolean }) {
  return (
    <span className="range-boxes">
      <DayBox aria-label="시작일" title="시작일" value={from ?? ""} max={to ?? undefined} onChange={(v) => onFrom(v || null)} disabled={disabled} />
      <span className="faint">~</span>
      <DayBox aria-label="종료일" title="종료일" value={to ?? ""} min={from ?? undefined} onChange={(v) => onTo(v || null)} disabled={disabled} />
    </span>
  );
}
