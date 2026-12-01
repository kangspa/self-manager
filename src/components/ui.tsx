import { CSSProperties, KeyboardEvent as RKeyboardEvent, lazy, ReactNode, Suspense, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { OptionItem } from "../lib/hooks";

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
// The open dialogs, oldest first. Esc closes only the last one: a dialog
// opened from another (e.g. "값 추가·수정…" over the expense editor) must not
// take the one below, with its unsaved edits, down with it.
const openModals: object[] = [];

/**
 * A dialog over the page. Closes (calls `onClose`) on Esc (the topmost dialog
 * only), on ✕, or on a press on the dark backdrop outside it. `wide` = a wider
 * box; `footer` = a button row at the bottom. createPortal draws it directly
 * under <body>, so no parent's layout or overflow can clip it. Used by: most pages.
 */
export function Modal({ open, onClose, title, children, wide, footer }: { open: boolean; onClose: () => void; title?: ReactNode; children: ReactNode; wide?: boolean; footer?: ReactNode }) {
  // Latest onClose without re-registering (callers pass a new arrow each render,
  // and re-registering would move this dialog to the top of the stack).
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    if (!open) return;
    const me = {};
    openModals.push(me);
    const h = (e: KeyboardEvent) => {
      // A held key repeats: only a fresh press closes, or one long press would
      // close the dialog below as soon as the top one is gone.
      if (e.key !== "Escape" || e.repeat || openModals[openModals.length - 1] !== me) return;
      close.current();
    };
    window.addEventListener("keydown", h);
    return () => {
      window.removeEventListener("keydown", h);
      openModals.splice(openModals.indexOf(me), 1);
    };
  }, [open]);
  if (!open) return null;
  return createPortal(
    <div className="modal-back" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className={`modal ${wide ? "wide" : ""}`} role="dialog">
        <div className="modal-head">
          <div className="modal-title">{title}</div>
          <button className="icon-btn" onClick={onClose} aria-label="닫기">✕</button>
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
/** A page's title row: icon + title (+ `sub` line below) on the left, `actions` (buttons) on the right. Used by: every menu page. */
export function PageHeader({ title, icon, actions, sub }: { title: string; icon?: ReactNode; actions?: ReactNode; sub?: ReactNode }) {
  return (
    <div className="page-head">
      <div>
        <h1>
          {icon && <span className="page-icon">{icon}</span>}
          {title}
        </h1>
        {sub && <div className="page-sub">{sub}</div>}
      </div>
      <div className="page-actions">{actions}</div>
    </div>
  );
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
 * Select bound to a user-configurable option set (see Settings > 선택값). Its
 * last entry edits the set right here.
 * `value` / `onChange` use the option id (null = none). Archived options are
 * hidden unless currently chosen. `setKey` is needed only when `options` may
 * be empty (otherwise it is read from the first option).
 * Used by: features (goals/GoalDetail, ledger ExpenseEditor/Subscriptions, settings/NotifSection).
 */
export function OptionSelect({ options, value, onChange, placeholder = "선택 안 함", setKey }: { options: OptionItem[]; value: number | null | undefined; onChange: (v: number | null) => void; placeholder?: string; setKey?: string }) {
  const [manage, setManage] = useState(false);
  const key = setKey ?? options[0]?.set_key;
  const visible = options.filter((o) => !o.archived || o.id === value);
  const cur = options.find((o) => o.id === value);
  return (
    <div className="opt-select" style={{ ["--c" as any]: cur?.color || "transparent" }}>
      <select
        value={value ?? ""}
        onChange={(e) => {
          if (e.target.value === MANAGE) return setManage(true);
          onChange(e.target.value ? Number(e.target.value) : null);
        }}
      >
        <option value="">{placeholder}</option>
        {visible.map((o) => (
          <option key={o.id} value={o.id}>
            {o.label}
          </option>
        ))}
        {key && <option value={MANAGE}>⚙ 값 추가·수정…</option>}
      </select>
      {manage && key && (
        <Suspense fallback={null}>
          <OptionManager setKey={key} onClose={() => setManage(false)} />
        </Suspense>
      )}
    </div>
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
        <span className="fold-caret" aria-hidden>{open ? "▴" : "▾"}</span>
      </button>
      {open && <div className="fold-body">{children}</div>}
    </div>
  );
}
