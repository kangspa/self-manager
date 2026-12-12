import { createContext, CSSProperties, KeyboardEvent as RKeyboardEvent, lazy, ReactNode, Suspense, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { OptionItem } from "../lib/hooks";
import { safeInsets } from "../lib/safeArea";
import { Icon } from "./Icon";
import closeIcon from "@material-symbols/svg-400/rounded/close.svg?raw";
import caretDownIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";
import caretUpIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_up.svg?raw";
import checkIcon from "@material-symbols/svg-400/rounded/check.svg?raw";
import tuneIcon from "@material-symbols/svg-400/rounded/tune.svg?raw";

/*
 * Small building blocks shared by every page: toast messages, dialogs
 * (Modal, confirmDialog), page header, tabs, toggle buttons (Seg), form field,
 * chips, option-set selects, search box, and a few more.
 *
 * Toasts and the confirm dialog work like global functions (`toast("...")`,
 * `await confirmDialog("...")`) callable from anywhere, even outside React.
 * That works through a "host" component mounted once in app/App: when it
 * mounts it replaces a module-level function (pushToast / confirmImpl) with
 * one that sets its own state, so calling the function makes the host redraw.
 */

// ---------------- Toasts ----------------
type ToastT = { id: number; text: string; kind: "info" | "error" | "ok" };
// Replaced by <Toasts> when it mounts; until then toasts are dropped.
let pushToast: (t: ToastT) => void = () => {};
let toastSeq = 0;
/**
 * Shows a short message at the bottom of the screen (errors stay longer).
 * A leading "Error: " (from String(e) of a thrown error) is removed.
 * Used by: almost every page and lib/hooks.
 */
export function toast(text: string, kind: ToastT["kind"] = "info") {
  pushToast({ id: ++toastSeq, text: text.replace(/^Error: /, ""), kind });
}
/** The toast host (mounted once by app/App): at most 4 at a time; click one to dismiss it. */
export function Toasts() {
  const [items, setItems] = useState<ToastT[]>([]);
  useEffect(() => {
    pushToast = (t) => {
      setItems((p) => [...p.slice(-3), t]);
      setTimeout(() => setItems((p) => p.filter((x) => x.id !== t.id)), t.kind === "error" ? 6000 : 2800);
    };
  }, []);
  return (
    <div className="toasts">
      {items.map((t) => (
        <div key={t.id} className={`toast ${t.kind}`} onClick={() => setItems((p) => p.filter((x) => x.id !== t.id))}>
          {t.text}
        </div>
      ))}
    </div>
  );
}

/**
 * Runs an async action, showing errors (and an optional success message) as toasts.
 * Resolves to the action's result, or undefined when it failed (never throws).
 * Used by: components/Attachments, features (calendar, home widgets, ledger, settings, work/AiNote).
 */
export async function run<T>(fn: () => Promise<T>, ok?: string): Promise<T | undefined> {
  try {
    const r = await fn();
    if (ok) toast(ok, "ok");
    return r;
  } catch (e) {
    toast(String(e), "error");
    return undefined;
  }
}

// ---------------- Modal / confirm ----------------
// The open layers (dialogs, drop-down lists), oldest first. Esc closes only
// the last one: a dialog opened from another (e.g. "값 추가·수정…" over the
// expense editor) must not take the one below, with its unsaved edits, down with it.
const openLayers: object[] = [];

/**
 * Esc for a layer over the page while `active`: calls `onEsc` when this layer
 * is the topmost one. A held key repeats: only a fresh press counts, or one
 * long press would close the layer below as soon as the top one is gone.
 */
function useEscLayer(active: boolean, onEsc: () => void) {
  // Latest onEsc without re-registering (callers pass a new arrow each render,
  // and re-registering would move this layer to the top of the stack).
  const cb = useRef(onEsc);
  cb.current = onEsc;
  useEffect(() => {
    if (!active) return;
    const me = {};
    openLayers.push(me);
    const h = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.repeat || openLayers[openLayers.length - 1] !== me) return;
      cb.current();
    };
    window.addEventListener("keydown", h);
    return () => {
      window.removeEventListener("keydown", h);
      openLayers.splice(openLayers.indexOf(me), 1);
    };
  }, [active]);
}

/**
 * A dialog over the page. Closes (calls `onClose`) on Esc (the topmost dialog
 * only), on the close button, or on a press on the dark backdrop outside it. `wide` = a wider
 * box; `footer` = a button row at the bottom. createPortal draws it directly
 * under <body>, so no parent's layout or overflow can clip it. Used by: most pages.
 */
export function Modal({ open, onClose, title, children, wide, footer }: { open: boolean; onClose: () => void; title?: ReactNode; children: ReactNode; wide?: boolean; footer?: ReactNode }) {
  useEscLayer(open, onClose);
  if (!open) return null;
  return createPortal(
    <div className="modal-back" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className={`modal ${wide ? "wide" : ""}`} role="dialog">
        <div className="modal-head">
          <div className="modal-title">{title}</div>
          <button className="icon-btn" onClick={onClose} aria-label="닫기" title="닫기"><Icon svg={closeIcon} size={20} /></button>
        </div>
        <div className="modal-body">{children}</div>
        {footer && <div className="modal-foot">{footer}</div>}
      </div>
    </div>,
    document.body,
  );
}

// Replaced by <ConfirmHost> when it mounts; the browser's own confirm until then.
let confirmImpl: (msg: string, danger?: boolean) => Promise<boolean> = async (m) => window.confirm(m);
/**
 * Asks a yes/no question; resolves true for 확인 (OK), false for 취소/close.
 * `danger` paints the OK button red (deleting). Usage: `if (await confirmDialog("지울까요?", true)) ...`.
 * Used by: most pages.
 */
export const confirmDialog = (msg: string, danger = false) => confirmImpl(msg, danger);
/**
 * The confirm dialog host (mounted once by app/App). It keeps the question and
 * the Promise's `resolve` function in state; a button press calls resolve,
 * which finishes the caller's `await confirmDialog(...)`.
 */
export function ConfirmHost() {
  const [st, setSt] = useState<{ msg: string; danger: boolean; resolve: (b: boolean) => void } | null>(null);
  useEffect(() => {
    confirmImpl = (msg, danger = false) => new Promise((resolve) => setSt({ msg, danger, resolve }));
  }, []);
  const close = (b: boolean) => {
    st?.resolve(b);
    setSt(null);
  };
  return (
    <Modal
      open={!!st}
      onClose={() => close(false)}
      title="확인"
      footer={
        <>
          <button className="btn" onClick={() => close(false)}>취소</button>
          <button className={`btn ${st?.danger ? "danger" : "primary"}`} onClick={() => close(true)} autoFocus>확인</button>
        </>
      }
    >
      <p style={{ whiteSpace: "pre-wrap", margin: 0 }}>{st?.msg}</p>
    </Modal>
  );
}

// ---------------- Layout bits ----------------
/**
 * Where a page's title and buttons go: the app header at the top of the main
 * area (app/App.tsx creates the slots and provides them). `claim` tells the
 * header a page draws its own title (it then hides the menu name it would
 * show by default) and returns the function that gives it back.
 */
export type HeaderSlotsT = { title: HTMLElement | null; actions: HTMLElement | null; extra: HTMLElement | null; claim: () => () => void };
export const HeaderSlots = createContext<HeaderSlotsT>({ title: null, actions: null, extra: null, claim: () => () => {} });

/**
 * A page's title (icon + title, `sub` line below) and its `actions` (buttons,
 * search box), drawn in the app header rather than in the page: a portal
 * (React draws them into the header's element while they stay part of this
 * page, with its state and context). Used by: every menu page.
 * The `sub` line is one line cut with "..." (the phone header is one row of
 * a fixed height; see the .app-header rules in styles.css for how `actions`
 * become icon-only there).
 */
export function PageHeader({ title, icon, actions, sub }: { title: string; icon?: ReactNode; actions?: ReactNode; sub?: ReactNode }) {
  const slots = useContext(HeaderSlots);
  const { claim } = slots;
  // A layout effect, not useEffect: it runs before the browser paints, so the
  // header never shows the menu-name fallback and this title together for a
  // frame (a passive effect can run after the first paint of a lazy page).
  // styles.css also hides the fallback once the slot has content.
  useLayoutEffect(() => claim(), [claim]);
  return (
    <>
      {slots.title &&
        createPortal(
          <div className="head-title">
            <h1>
              {icon && <span className="page-icon">{icon}</span>}
              <span className="ellipsis">{title}</span>
            </h1>
            {sub && <div className="page-sub">{sub}</div>}
          </div>,
          slots.title,
        )}
      {actions && slots.actions && createPortal(actions, slots.actions)}
    </>
  );
}

/**
 * More header buttons from inside a page, e.g. a tab's own "+ 추가" (the
 * ledger's 지출 내역 tab); drawn after the page's own actions, so the
 * current tab's main button is the rightmost. Used by: pages with tabs.
 */
export function HeaderActions({ children }: { children: ReactNode }) {
  const { extra } = useContext(HeaderSlots);
  return extra ? createPortal(children, extra) : null;
}

/**
 * A tab bar; `items` = [key, label] pairs, `value` = the key shown.
 * Only draws the bar: the caller shows the content for `value`.
 * Used by: features (goals/GoalDetail, ledger, settings, tasks, work).
 */
export function Tabs<T extends string>({ value, onChange, items }: { value: T; onChange: (v: T) => void; items: [T, string][] }) {
  return (
    <div className="tabs" role="tablist">
      {items.map(([k, label]) => (
        <button key={k} role="tab" className={`tab ${value === k ? "on" : ""}`} onClick={() => onChange(k)}>
          {label}
        </button>
      ))}
    </div>
  );
}

/**
 * A row of joined toggle buttons where exactly one is on (e.g. 주 | 월).
 * Used by: components/Period, features/daily/Daily, features/goals/Goals,
 * features/ledger (Dashboard, Expenses), features/home/widgets (settings).
 */
export function Seg<T extends string | number>({ value, items, onChange, title, style, buttonType }: {
  value: T;
  items: readonly (readonly [T, ReactNode])[];
  onChange: (v: T) => void;
  title?: string;
  style?: CSSProperties;
  /** "button" inside forms/dialogs, so a press never submits anything. */
  buttonType?: "button";
}) {
  return (
    <div className="seg" title={title} style={style}>
      {items.map(([k, label]) => (
        <button key={String(k)} type={buttonType} className={value === k ? "on" : ""} onClick={() => onChange(k)}>{label}</button>
      ))}
    </div>
  );
}

/** A form row: label above the input (`children`), optional `hint` below. Clicking the label focuses the input. */
export function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: ReactNode }) {
  return (
    <label className="field">
      <span className="field-label">{label}</span>
      {children}
      {hint && <span className="field-hint">{hint}</span>}
    </label>
  );
}

/** The grey "nothing here" message of an empty list. */
export function Empty({ children }: { children: ReactNode }) {
  return <div className="empty">{children}</div>;
}

/**
 * A small coloured label (category, tag). The colour goes to CSS as the
 * variable --c (grey when none); styles.css tints the chip from it.
 * Used by: components/MultiFilter, OptionChip below, features (daily, goals, home widgets, work).
 */
export function Chip({ label, color, faded, onClick, icon }: { label: string; color?: string | null; faded?: boolean; onClick?: () => void; icon?: ReactNode }) {
  return (
    <span className={`chip ${faded ? "faded" : ""} ${onClick ? "clickable" : ""} ${icon ? "with-icon" : ""}`} style={{ ["--c" as any]: color || "#9b9b9b" }} onClick={onClick}>
      {icon}
      {label}
    </span>
  );
}

// The option-set editor from the settings page, loaded only when first used.
// (lazy() needs a default export, hence the `.then` that renames it.)
const OptionManager = lazy(() => import("../features/settings/OptionsSection").then((m) => ({ default: m.OptionManager })));
// Value of the extra "edit the list" entry at the end of the select.
const MANAGE = "__manage";

/**
 * Select bound to a user-configurable option set (see Settings > 선택값): a
 * button showing the chosen value with its colour dot, and a drop-down list
 * where every value has its dot too (a native <select> cannot show colours).
 * Its last entry edits the set right here.
 * `value` / `onChange` use the option id (null = none). Archived options are
 * hidden unless currently chosen. `setKey` is needed only when `options` may
 * be empty (otherwise it is read from the first option).
 * Keys: ↓/↑/Enter/Space open it; ↓/↑/Home/End move; Enter/Space choose;
 * Esc closes only the list (not the dialog it is in); Tab leaves.
 * Used by: features (goals/GoalDetail, ledger ExpenseEditor/Subscriptions/RuleLinks).
 */
export function OptionSelect({ options, value, onChange, placeholder = "선택 안 함", setKey }: { options: OptionItem[]; value: number | null | undefined; onChange: (v: number | null) => void; placeholder?: string; setKey?: string }) {
  const [manage, setManage] = useState(false);
  const [open, setOpen] = useState(false);
  // The highlighted entry (index into `entries`).
  const [active, setActive] = useState(0);
  const [pos, setPos] = useState<CSSProperties>({});
  const btn = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  // Focus stays on the button; aria-activedescendant tells a screen reader
  // which entry the arrow keys are on.
  const uid = useId();
  const key = setKey ?? options[0]?.set_key;
  const visible = options.filter((o) => !o.archived || o.id === value);
  const cur = options.find((o) => o.id === value);
  // "선택 안 함", the values, then "manage".
  const entries: { v: number | null | typeof MANAGE; label: string; color?: string | null }[] = [
    { v: null, label: placeholder },
    ...visible.map((o) => ({ v: o.id, label: o.label, color: o.color || "#9b9b9b" })),
    ...(key ? [{ v: MANAGE as typeof MANAGE, label: "값 추가·수정…" }] : []),
  ];
  const chosen = Math.max(0, entries.findIndex((e) => e.v === (value ?? null)));

  // Place the list under the button, or above it when there is more room there.
  const place = () => {
    const r = btn.current?.getBoundingClientRect();
    if (!r) return;
    const ins = safeInsets();
    const below = window.innerHeight - ins.bottom - r.bottom - 8, above = r.top - ins.top - 8;
    const width = Math.max(r.width, 180);
    const left = Math.min(Math.max(8, r.left), window.innerWidth - width - 8);
    const down = below >= Math.min(260, entries.length * 34 + 10) || below >= above;
    setPos(down ? { left, width, top: r.bottom + 4, maxHeight: Math.min(320, below) } : { left, width, bottom: window.innerHeight - r.top + 4, maxHeight: Math.min(320, above) });
  };
  const show = () => {
    place();
    setActive(chosen);
    setOpen(true);
  };
  const choose = (i: number) => {
    const e = entries[i];
    setOpen(false);
    if (!e) return;
    if (e.v === MANAGE) setManage(true);
    else if (e.v !== (value ?? null)) onChange(e.v);
  };
  useEscLayer(open, () => setOpen(false));
  useEffect(() => {
    if (!open) return;
    // A press anywhere else closes the list; scrolling the page moves it along.
    const down = (e: PointerEvent) => {
      const t = e.target as Node;
      if (!btn.current?.contains(t) && !list.current?.contains(t)) setOpen(false);
    };
    const move = (e: Event) => !list.current?.contains(e.target as Node) && place();
    document.addEventListener("pointerdown", down, true);
    window.addEventListener("scroll", move, true);
    window.addEventListener("resize", move);
    return () => {
      document.removeEventListener("pointerdown", down, true);
      window.removeEventListener("scroll", move, true);
      window.removeEventListener("resize", move);
    };
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (open) list.current?.children[active]?.scrollIntoView({ block: "nearest" });
  }, [open, active]);

  const onKey = (e: RKeyboardEvent) => {
    if (e.nativeEvent.isComposing) return;
    if (!open) {
      if (["ArrowDown", "ArrowUp", "Enter", " "].includes(e.key)) {
        e.preventDefault();
        show();
      }
      return;
    }
    const last = entries.length - 1;
    const to = { ArrowDown: Math.min(last, active + 1), ArrowUp: Math.max(0, active - 1), Home: 0, End: last }[e.key];
    if (to !== undefined) {
      e.preventDefault();
      setActive(to);
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      choose(active);
    } else if (e.key === "Tab") setOpen(false);
  };
  return (
    <>
      <button ref={btn} type="button" className="opt-select" role="combobox" aria-haspopup="listbox" aria-expanded={open} aria-controls={open ? `${uid}-list` : undefined} aria-activedescendant={open ? `${uid}-${active}` : undefined} onClick={() => (open ? setOpen(false) : show())} onKeyDown={onKey}>
        {cur ? <span className="opt-dot" style={{ background: cur.color || "#9b9b9b" }} /> : <span className="opt-dot none" />}
        <span className={`opt-label ${cur ? "" : "faint"}`}>{cur ? cur.label : placeholder}</span>
        <span className="opt-caret" aria-hidden><Icon svg={caretDownIcon} size={18} /></span>
      </button>
      {open &&
        createPortal(
          // mousedown is kept from the button, so focus (and the keys) stay there.
          <div ref={list} id={`${uid}-list`} className="opt-pop" role="listbox" style={pos} onMouseDown={(e) => e.preventDefault()}>
            {entries.map((e, i) => (
              <div
                key={String(e.v)}
                id={`${uid}-${i}`}
                role="option"
                aria-selected={i === chosen}
                className={`opt-item ${i === active ? "active" : ""} ${i === chosen ? "on" : ""} ${e.v === MANAGE ? "manage" : ""}`}
                onMouseEnter={() => setActive(i)}
                onClick={() => choose(i)}
              >
                {e.v === MANAGE ? <Icon svg={tuneIcon} size={16} /> : e.v === null ? <span className="opt-dot none" /> : <span className="opt-dot" style={{ background: e.color! }} />}
                <span className={`opt-label ${e.v === null ? "faint" : ""}`}>{e.label}</span>
                {i === chosen && <span className="opt-check" aria-hidden><Icon svg={checkIcon} size={16} /></span>}
              </div>
            ))}
          </div>,
          document.body,
        )}
      {manage && key && (
        <Suspense fallback={null}>
          <OptionManager setKey={key} onClose={() => setManage(false)} />
        </Suspense>
      )}
    </>
  );
}

/** The chip of option `id` from `options`; nothing when not found. Used by: features (goals, ledger, home widget goals). */
export function OptionChip({ options, id }: { options: OptionItem[]; id: number | null | undefined }) {
  const o = options.find((x) => x.id === id);
  return o ? <Chip label={o.label} color={o.color} /> : null;
}

/**
 * onKeyDown for a one-line box: runs `fn` on Enter, but not for the Enter that
 * only finishes a Korean (IME) syllable (`isComposing`).
 * Used by: features/memos/Memos, features/home/widgets/memo, features/settings (OptionsSection, TemplateSections).
 */
export const onEnter = (fn: () => void) => (e: RKeyboardEvent<HTMLElement>) => {
  if (e.key === "Enter" && !e.nativeEvent.isComposing) fn();
};

/**
 * A won amount shown with thousands commas ("12,300", "-5,000") while typing;
 * `value` / `onChange` carry the plain number (null when empty). Only digits
 * and a leading "-" are kept, and the caret stays after the same digit when a
 * comma comes or goes.
 * Used by: features/ledger (ExpenseEditor, Subscriptions).
 */
export function MoneyInput({ value, onChange }: { value: number | string | null | undefined; onChange: (v: number | null) => void }) {
  const ref = useRef<HTMLInputElement>(null);
  // Digits before the caret after the last edit, to put the caret back once the commas moved.
  const caret = useRef<number | null>(null);
  // A "-" typed while the amount is empty or zero ("-", "-0"): only shown
  // here, never handed on as -0 (the autosave compares with ===, where -0 is 0
  // and a deleted "-" would not count as an edit). The next digits keep it.
  const [held, setHeld] = useState(false);
  const raw = String(value ?? "").trim();
  const digits = raw.replace(/\D/g, "").replace(/^0+(?=\d)/, "");
  const neg = raw.startsWith("-") || (held && digits !== "" && Number(digits) === 0);
  const shown = digits === "" ? (held ? "-" : "") : (neg ? "-" : "") + digits.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  useLayoutEffect(() => {
    const el = ref.current;
    if (caret.current == null || !el || document.activeElement !== el) return;
    let n = caret.current;
    let i = shown.startsWith("-") ? 1 : 0;
    while (i < shown.length && n > 0) if (/\d/.test(shown[i++])) n--;
    el.setSelectionRange(i, i);
    caret.current = null;
  });
  return (
    <input
      ref={ref}
      type="text"
      inputMode="numeric"
      value={shown}
      // Backspace / Delete next to a comma removes the digit beyond it (not just the comma, which would come back).
      onKeyDown={(e) => {
        const el = e.currentTarget;
        const at = el.selectionStart;
        if (at == null || at !== el.selectionEnd) return;
        if (e.key === "Backspace" && shown[at - 1] === ",") el.setSelectionRange(at - 1, at - 1);
        if (e.key === "Delete" && shown[at] === ",") el.setSelectionRange(at + 1, at + 1);
      }}
      onChange={(e) => {
        const t = e.target.value;
        caret.current = t.slice(0, e.target.selectionStart ?? t.length).replace(/\D/g, "").length;
        const minus = t.trim().startsWith("-");
        const d = t.replace(/\D/g, "").slice(0, 15);
        setHeld(minus && Number(d || "0") === 0);
        onChange(d === "" ? null : minus ? -Number(d) || 0 : Number(d));
      }}
    />
  );
}

/** The search input of a list page; pair it with useDebounced so each key press does not query. */
export function SearchBox({ value, onChange, placeholder = "검색" }: { value: string; onChange: (v: string) => void; placeholder?: string }) {
  return <input className="search" type="search" value={value} placeholder={placeholder} onChange={(e) => onChange(e.target.value)} />;
}

/**
 * `v`, but only after it stopped changing for `ms` milliseconds (each change
 * restarts the timer). Used with SearchBox by: features (diary, goals, ledger/Expenses, memos, tasks, work).
 */
export function useDebounced<T>(v: T, ms = 250) {
  const [d, setD] = useState(v);
  useEffect(() => {
    const t = setTimeout(() => setD(v), ms);
    return () => clearTimeout(t);
  }, [v, ms]);
  return d;
}

/**
 * A settings card that shows only its title line until clicked, then opens the
 * fields below it full width (narrow screens never squeeze the inputs).
 * `head` must not contain buttons: the whole line is the toggle.
 * The body is not drawn at all while folded. Used by: features/settings (OptionsSection, TemplateSections).
 */
export function Fold({ head, children, defaultOpen = false, faded }: { head: ReactNode; children: ReactNode; defaultOpen?: boolean; faded?: boolean }) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <div className={`card fold ${open ? "open" : ""}`} style={faded ? { opacity: 0.55 } : undefined}>
      <button type="button" className="fold-head" onClick={() => setOpen((o) => !o)} aria-expanded={open}>
        <span className="fold-title">{head}</span>
        <span className="fold-caret" aria-hidden><Icon svg={open ? caretUpIcon : caretDownIcon} size={20} /></span>
      </button>
      {open && <div className="fold-body">{children}</div>}
    </div>
  );
}
