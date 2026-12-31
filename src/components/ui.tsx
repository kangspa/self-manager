import { createContext, CSSProperties, KeyboardEvent as RKeyboardEvent, lazy, MouseEvent as RMouseEvent, ReactNode, Suspense, SyntheticEvent, useCallback, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { OptionItem } from "../lib/hooks";
import { safeInsets } from "../lib/safeArea";
import { addUnsaved } from "../lib/unsaved";
import { followBackButton } from "../lib/backButton";
import { Icon } from "./Icon";
import closeIcon from "@material-symbols/svg-400/rounded/close.svg?raw";
import caretDownIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";
import caretUpIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_up.svg?raw";
import checkIcon from "@material-symbols/svg-400/rounded/check.svg?raw";
import tuneIcon from "@material-symbols/svg-400/rounded/tune.svg?raw";
import arrowUpIcon from "@material-symbols/svg-400/rounded/arrow_upward.svg?raw";
import arrowDownIcon from "@material-symbols/svg-400/rounded/arrow_downward.svg?raw";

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
// The phone's back button does the same (lib/backButton).
const openLayers: { close: () => void }[] = [];
const layersChanged = () => followBackButton(openLayers.length > 0, () => openLayers.at(-1)?.close());
// What Tab can land on inside a dialog.
const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"]), [contenteditable="true"]';

/*
 * An Esc meant for a menu of the rich-text editor (components/RichEditor,
 * BlockNote): its "/" suggestion menu is open (focus stays in the text then),
 * or focus is in one of its menus (the block handle's menu, drawn inside
 * .bn-root). That menu closes itself on Esc; the memo or dialog around it
 * must stay open. Class names are BlockNote's (0.57).
 */
const editorMenuOpen = (e: KeyboardEvent) =>
  !!document.querySelector(".bn-suggestion-menu, .bn-grid-suggestion-menu") ||
  (e.target instanceof Element && !!e.target.closest(".bn-root [role='menu'], .bn-root [role='listbox'], .bn-side-menu"));

/**
 * Esc (and Android's back button) for a layer over the page while `active`: calls `onEsc`
 * when this layer is the topmost one. A held key repeats: only a fresh press counts, or one
 * long press would close the layer below as soon as the top one is gone.
 * Use it for every pop-up (menus, drop-downs) so Esc closes only the top one.
 * Used by: Modal, OptionSelect, and pop-ups in features.
 */
export function useEscLayer(active: boolean, onEsc: () => void) {
  // Latest onEsc without re-registering (callers pass a new arrow each render,
  // and re-registering would move this layer to the top of the stack).
  const cb = useRef(onEsc);
  cb.current = onEsc;
  useEffect(() => {
    if (!active) return;
    const me = { close: () => cb.current() };
    openLayers.push(me);
    layersChanged();
    // Read in the capture phase, before any handler runs: by the time the
    // press bubbles up to `h`, the editor's menu has already closed itself.
    let forMenu = false;
    const pre = (e: KeyboardEvent) => {
      forMenu = e.key === "Escape" && editorMenuOpen(e);
    };
    const h = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.repeat || forMenu || openLayers[openLayers.length - 1] !== me) return;
      cb.current();
    };
    window.addEventListener("keydown", pre, true);
    window.addEventListener("keydown", h);
    return () => {
      window.removeEventListener("keydown", pre, true);
      window.removeEventListener("keydown", h);
      openLayers.splice(openLayers.indexOf(me), 1);
      layersChanged();
    };
  }, [active]);
}

/** The colour a .tinted surface (or a memo card) takes on, as a style. */
export const tintVar = (color: string | null | undefined) => (color ? ({ "--mc": color } as CSSProperties) : undefined);

/** Tells the dialog around it that its content was edited (see `form` of Modal). Used by: components/RichText. */
export const FormTouch = createContext<() => void>(() => {});

/**
 * A dialog over the page. Closes (calls `onClose`) on Esc (the topmost dialog
 * only), on the close button, or on a press on the dark backdrop outside it. `wide` = a wider
 * box; `steady` = the content changes size while it is used (tabs, options that
 * open more fields, a list that loads): on a phone the sheet is then full height
 * from the start; `form` = what is typed in it is stored only by its save button (Esc, the
 * backdrop and the close button ask before dropping it, and so does closing the window, see lib/unsaved); `footer` = a button row at the bottom; `tint` = a colour the box takes on (see .tinted). createPortal draws it directly
 * under <body>, so no parent's layout or overflow can clip it. Used by: most pages.
 */
export function Modal({ open, onClose, title, children, wide, steady, form, footer, tint }: { open: boolean; onClose: () => void; title?: ReactNode; children: ReactNode; wide?: boolean; steady?: boolean; form?: boolean; footer?: ReactNode; tint?: string | null }) {
  const box = useRef<HTMLDivElement>(null);
  // Esc and the backdrop do not move the focus, and a box that goes away while it has the focus
  // gets no blur: one that saves on leaving (a value's name) would lose its text. So it is left first.
  const dismiss = async () => {
    if (form && touched.current) {
      if (asking.current) return;
      asking.current = true;
      const drop = await confirmDialog("저장하지 않은 내용이 있습니다. 닫으면 사라집니다.", true, "저장 안 하고 닫기");
      asking.current = false;
      if (!drop) return;
    }
    const at = document.activeElement;
    if (at instanceof HTMLElement && at !== box.current && box.current?.contains(at)) at.blur();
    onClose();
  };
  // The question above is on screen: a second Esc answers it, it does not ask again.
  const asking = useRef(false);
  useEscLayer(open, dismiss);
  const tid = useId();
  // Something was typed or picked in this form since it opened. Buttons (a colour, a segment, a
  // step) fire no input event; a rich text tells its edits itself (FormTouch: a drop, a cut, a moved
  // block). A press that changed nothing counts too.
  const touched = useRef(false);
  const touch = useCallback(() => void (touched.current = true), []);
  const touchByControl = (e: SyntheticEvent) => {
    if (e.target instanceof Element && e.target.closest("button, select, [role=button], [role=option], [role=radio], [role=switch], [role=menuitem]")) touch();
  };
  const touchByKey = (e: RKeyboardEvent) => {
    if (e.target instanceof HTMLElement && e.target.isContentEditable && (e.key.length === 1 || ["Enter", "Backspace", "Delete"].includes(e.key))) touch();
    // OptionSelect picks with these and fires no click.
    if (e.target instanceof Element && e.target.closest("[role=combobox]") && (e.key === "Enter" || e.key === " ")) touch();
  };
  useEffect(() => {
    if (!open || !form) return;
    touched.current = false;
    return addUnsaved(() => touched.current);
  }, [open, form]);
  // Focus moves into the dialog when it opens (unless a child already took it,
  // e.g. with autoFocus) and goes back to where it was when it closes.
  // The opener is read while rendering the open (state set during render), so
  // before any child mounts: an autoFocus child takes focus at commit, before
  // an effect could see the opener.
  const [wasOpen, setWasOpen] = useState(open);
  const [before, setBefore] = useState<Element | null>(() => (open ? document.activeElement : null));
  if (open !== wasOpen) {
    setWasOpen(open);
    if (open) setBefore(document.activeElement);
  }
  useEffect(() => {
    if (!open) return;
    const el = box.current;
    if (el && !el.contains(document.activeElement)) el.focus({ preventScroll: true });
    return () => {
      if (before instanceof HTMLElement && before.isConnected && before !== document.body) before.focus({ preventScroll: true });
    };
  }, [open, before]);
  if (!open) return null;
  // Tab stays inside the dialog: from the last control it wraps to the first, and back.
  const trap = (e: RKeyboardEvent<HTMLDivElement>) => {
    // A held Enter presses a button again and again: it would answer the dialog that opens or
    // comes back under it too. The buttons that end a dialog take only a fresh press.
    if (e.key === "Enter" && e.repeat && e.target instanceof Element && e.target.closest(".modal-head, .modal-foot")) return e.preventDefault();
    // defaultPrevented: a dialog opened from this one already handled it.
    if (e.key !== "Tab" || e.defaultPrevented || !box.current) return;
    const f = [...box.current.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((x) => x.offsetParent !== null || x === document.activeElement);
    if (f.length === 0) return;
    const first = f[0], last = f[f.length - 1];
    if (e.shiftKey && (document.activeElement === first || document.activeElement === box.current)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  };
  return createPortal(
    <div className="modal-back" onMouseDown={(e) => e.target === e.currentTarget && void dismiss()}>
      <div ref={box} className={`modal ${wide ? "wide" : ""} ${steady ? "steady" : ""} ${tint ? "tinted" : ""}`} style={tintVar(tint)} role="dialog" aria-modal="true" aria-labelledby={title ? tid : undefined} tabIndex={-1} onKeyDown={trap}>
        <div className="modal-head">
          <div className="modal-title" id={tid}>{title}</div>
          <button className="icon-btn" onClick={form ? dismiss : onClose} aria-label="닫기" title="닫기"><Icon svg={closeIcon} size={20} /></button>
        </div>
        <div className="modal-body" onInput={touch} onPaste={touch} onClick={touchByControl} onKeyDown={touchByKey}><FormTouch.Provider value={touch}>{children}</FormTouch.Provider></div>
        {footer && <div className="modal-foot">{footer}</div>}
      </div>
    </div>,
    document.body,
  );
}

// Replaced by <ConfirmHost> when it mounts; the browser's own confirm until then.
let confirmImpl: (msg: string, danger?: boolean, ok?: string) => Promise<boolean> = async (m) => window.confirm(m);
/**
 * Asks a yes/no question; resolves true for 확인 (OK), false for 취소/close.
 * `danger` paints the OK button red (deleting) and puts the focus on 취소, so an Enter that comes
 * too early deletes nothing; `ok` = the OK button's own words. Usage: `if (await confirmDialog("지울까요?", true)) ...`.
 * Used by: most pages.
 */
export const confirmDialog = (msg: string, danger = false, ok?: string) => confirmImpl(msg, danger, ok);
/**
 * The confirm dialog host (mounted once by app/App). It keeps each question and
 * its Promise's `resolve` function in state; a button press calls resolve,
 * which finishes the caller's `await confirmDialog(...)`.
 * A question can come over an open one (the window's X during another). The
 * newest is shown, and the one below comes back after it: never answered for
 * the user (a "no" can throw text away), never left without an answer (its caller waits).
 */
export function ConfirmHost() {
  const [asked, setAsked] = useState<{ msg: string; danger: boolean; ok?: string; resolve: (b: boolean) => void }[]>([]);
  const st = asked.at(-1);
  // When the question changed under the pointer: a press meant for the one before (a double
  // click) must not answer this one. (A held Enter: see `trap` in Modal.)
  const changedAt = useRef(0);
  useEffect(() => {
    confirmImpl = (msg, danger = false, ok) => new Promise((resolve) => setAsked((l) => {
      if (l.length) changedAt.current = Date.now();
      return [...l, { msg, danger, ok, resolve }];
    }));
  }, []);
  const close = (b: boolean) => {
    if (!st || Date.now() - changedAt.current < 500) return;
    if (asked.length > 1) changedAt.current = Date.now();
    st.resolve(b);
    setAsked((l) => l.filter((x) => x !== st));
  };
  return (
    <Modal
      open={!!st}
      onClose={() => close(false)}
      title="확인"
      footer={
        <>
          <button className="btn" onClick={() => close(false)} autoFocus={st?.danger}>취소</button>
          <button className={`btn ${st?.danger ? "danger" : "primary"}`} onClick={() => close(true)} autoFocus={!st?.danger}>{st?.ok ?? "확인"}</button>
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
 * become icon-only there). A page whose line comes and goes passes "" while
 * it has none: the line keeps its room and the title stays where it is.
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
            {sub !== undefined && <div className="page-sub">{sub || "\u00a0"}</div>}
          </div>,
          slots.title,
        )}
      {actions && slots.actions && createPortal(actions, slots.actions)}
    </>
  );
}

/**
 * More header buttons from inside a page, e.g. a tab's own "+ 추가" (the
 * ledger's 지출 내역 tab); drawn before the page's own actions, so those keep
 * their place at the right end while tabs come and go. Used by: pages with tabs.
 */
export function HeaderActions({ children }: { children: ReactNode }) {
  const { extra } = useContext(HeaderSlots);
  return extra ? createPortal(children, extra) : null;
}

/**
 * A row that scrolls sideways when it is wider than its box (.tabs, .seg):
 * returns the ref for the row, the classes "more-left" / "more-right" while
 * items are hidden that way (styles.css fades that edge out), and the scroll
 * handler for the row. The chosen child (`.on`) is kept in view whenever
 * `value` or `count` changes.
 */
function useScrollEdges(value: unknown, count: number) {
  const bar = useRef<HTMLDivElement>(null);
  const [edges, setEdges] = useState("");
  // Which sides have items scrolled out of view.
  const measure = () => {
    const el = bar.current;
    if (!el) return;
    const l = el.scrollLeft > 2, r = el.scrollLeft + el.clientWidth < el.scrollWidth - 2;
    const next = `${l ? "more-left" : ""} ${r ? "more-right" : ""}`.trim();
    setEdges((p) => (p === next ? p : next));
  };
  // Scroll the chosen item into view (only the row, never the page).
  useLayoutEffect(() => {
    const el = bar.current;
    const on = el?.querySelector<HTMLElement>(":scope > .on");
    if (el && on && el.scrollWidth > el.clientWidth) {
      const b = el.getBoundingClientRect(), t = on.getBoundingClientRect();
      // Clear of the faded edge (styles.css --fade, 20px), but never more than the
      // room there is (a short row keeps its item whole). An item already in full
      // view does not move the row.
      const pad = Math.min(20, Math.max(0, (b.width - t.width) / 2));
      if (t.left < b.left + pad) el.scrollLeft += t.left - b.left - pad;
      else if (t.right > b.right - pad) el.scrollLeft += t.right - b.right + pad;
    }
    measure();
  }, [value, count]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  return { bar, edges, measure };
}

/**
 * A tab bar; `items` = [key, label] pairs, `value` = the key shown.
 * Only draws the bar: the caller shows the content for `value`.
 * Keys: ←/→ (and Home/End) move to the neighbouring tab; only the chosen tab
 * is a Tab stop. When the bar is wider than the screen it scrolls sideways:
 * the chosen tab is kept in view, and a faded edge (.more-left / .more-right)
 * shows there are more tabs that way.
 * Used by: features (goals/GoalDetail, ledger, settings, tasks, work).
 */
export function Tabs<T extends string>({ value, onChange, items, label }: { value: T; onChange: (v: T) => void; items: readonly (readonly [T, ReactNode])[]; label?: string }) {
  const { bar, edges, measure } = useScrollEdges(value, items.length);
  const onKey = (e: RKeyboardEvent<HTMLDivElement>) => {
    const i = items.findIndex(([k]) => k === value);
    const last = items.length - 1;
    const to = { ArrowRight: Math.min(last, i + 1), ArrowLeft: Math.max(0, i - 1), Home: 0, End: last }[e.key];
    if (to === undefined || to === i) return;
    e.preventDefault();
    // Focus the new tab itself (the bar's children are in `items` order), not
    // ".tab.on" after a frame: a tab that changes the route (가계부) is drawn
    // as chosen later than that, and focus would stay one tab behind.
    bar.current?.querySelectorAll<HTMLElement>(":scope > .tab")[to]?.focus();
    onChange(items[to][0]);
  };
  return (
    <div ref={bar} className={`tabs ${edges}`} role="tablist" aria-label={label} onScroll={measure} onKeyDown={onKey}>
      {items.map(([k, text]) => (
        <button key={k} type="button" role="tab" aria-selected={value === k} tabIndex={value === k ? 0 : -1} className={`tab ${value === k ? "on" : ""}`} onClick={() => onChange(k)}>
          {text}
        </button>
      ))}
    </div>
  );
}

/**
 * A row of joined toggle buttons where exactly one is on (e.g. 주 | 월). More
 * than five ("many") stand closer together on a phone, to fit without sliding.
 * `fill`: on a phone it is as wide as the page, like the controls above and below it
 * (one in a form field always is).
 * Used by: components/Period, features/daily/Daily, features/goals/Goals,
 * features/ledger (Dashboard, Expenses), features/home/widgets (settings).
 */
export function Seg<T extends string | number>({ value, items, onChange, title, style, buttonType, fill }: {
  value: T;
  items: readonly (readonly [T, ReactNode])[];
  onChange: (v: T) => void;
  title?: string;
  style?: CSSProperties;
  /** "button" inside forms/dialogs, so a press never submits anything. */
  buttonType?: "button";
  fill?: boolean;
}) {
  // On a narrow screen the row scrolls sideways: the chosen button stays in
  // view and a faded edge shows there are more buttons that way.
  const { bar, edges, measure } = useScrollEdges(value, items.length);
  return (
    <div ref={bar} className={`seg ${fill ? "fill" : ""} ${items.length > 5 ? "many" : ""} ${edges}`} role="group" aria-label={title} title={title} style={style} onScroll={measure}>
      {items.map(([k, label]) => (
        <button key={String(k)} type={buttonType} aria-pressed={value === k} className={value === k ? "on" : ""} onClick={() => onChange(k)}>{label}</button>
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

/**
 * Like Field, but not a <label>: for a field that holds buttons, a rich text's own ones included.
 * A label presses the first of them when anything in it is clicked, so a press into a note took the
 * cursor away again (and closed a phone's keyboard). Give an input in it its own aria-label.
 * Used by: features (calendar, ledger, work).
 */
export function Block({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  const id = useId();
  return (
    <div className="field" role="group" aria-labelledby={id}>
      <span className="field-label" id={id}>{label}</span>
      {children}
      {hint && <span className="field-hint">{hint}</span>}
    </div>
  );
}

/** A small count beside a name ("알림함 3"); nothing for 0, "99+" above 99. `what` is read out before it. Used by: app, features/ledger. */
export function CountBadge({ n, what }: { n: number; what: string }) {
  return n > 0 ? <span className="count-badge"><span className="sr-only">{what} </span>{n > 99 ? "99+" : n}</span> : null;
}

/**
 * Why a dialog's save button did nothing, in its footer between the buttons: that room is
 * always there, so the message moves nothing when it comes and goes. Used by: features (calendar, ledger).
 */
export const FootError = ({ children }: { children: ReactNode }) => <span className="spacer foot-error" role="alert">{children}</span>;

/**
 * The grey "nothing here" message of an empty list. `action`: a real button
 * to start with (e.g. "+ 추가"), shown under the text, so the message never
 * has to point at a header button that phones show as an icon only.
 */
export function Empty({ children, action }: { children: ReactNode; action?: ReactNode }) {
  return (
    <div className="empty">
      {children}
      {action && <div className="empty-action">{action}</div>}
    </div>
  );
}

/**
 * Keyboard support for a clickable element that is not a <button> (a list row,
 * a card, a calendar cell): spread it on the element, `<div className="list-row click" {...pressable(open)}>`.
 * It adds role="button", a Tab stop, the click, and Enter / Space presses
 * (only when the element itself has focus, not an input or button inside it).
 * styles.css draws the focus ring ([role="button"]:focus-visible).
 * Prefer a real <button className="row-btn"> when the content has no other controls.
 */
export function pressable(fn: (e: SyntheticEvent<HTMLElement>) => void, opts?: { label?: string; disabled?: boolean }) {
  return {
    role: "button" as const,
    tabIndex: opts?.disabled ? -1 : 0,
    "aria-label": opts?.label,
    "aria-disabled": opts?.disabled || undefined,
    onClick: (e: RMouseEvent<HTMLElement>) => {
      if (!opts?.disabled) fn(e);
    },
    onKeyDown: (e: RKeyboardEvent<HTMLElement>) => {
      if (opts?.disabled || e.target !== e.currentTarget || e.nativeEvent.isComposing) return;
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        fn(e);
      }
    },
  };
}

/**
 * The ↑ / ↓ buttons that move item `index` of `count` one place (`onMove(-1 | 1)`).
 * Disabled at the ends; `label` (the item's name) makes each button's name
 * unique for a screen reader ("영양제 위로").
 * Used by: features/settings (listEdit rows, sidebar menus); any ordered list.
 */
export function MoveButtons({ index, count, label, onMove }: { index: number; count: number; label: string; onMove: (d: -1 | 1) => void }) {
  return (
    <>
      <button type="button" className="icon-btn" disabled={index <= 0} onClick={() => onMove(-1)} aria-label={`${label} 위로`} title="위로"><Icon svg={arrowUpIcon} size={20} /></button>
      <button type="button" className="icon-btn" disabled={index >= count - 1} onClick={() => onMove(1)} aria-label={`${label} 아래로`} title="아래로"><Icon svg={arrowDownIcon} size={20} /></button>
    </>
  );
}

/**
 * A small coloured label (category, tag). The colour goes to CSS as the
 * variable --c (grey when none); styles.css tints the chip from it.
 * Used by: components/MultiFilter, OptionChip below, features (daily, goals, home widgets, work).
 */
export function Chip({ label, color, faded, onClick, icon }: { label: string; color?: string | null; faded?: boolean; onClick?: () => void; icon?: ReactNode }) {
  return (
    <span className={`chip ${faded ? "faded" : ""} ${onClick ? "clickable" : ""} ${icon ? "with-icon" : ""}`} style={{ ["--c" as any]: color || "#9b9b9b" }} {...(onClick ? pressable(onClick) : {})}>
      {icon}
      {label}
    </span>
  );
}

/**
 * A text that changes in place (a filter button's choice, a count, 저장 / 저장 중…)
 * without changing its width: `sizes` = the other texts it can show, drawn
 * invisibly under it, so what stands beside it never moves. A text longer than
 * all of them is cut with "…" (give the button a `title` then).
 * Used by: components/MultiFilter, features.
 */
export function SteadyText({ children, sizes }: { children: ReactNode; sizes: readonly string[] }) {
  return (
    <span className="steady-text">
      <span className="steady-now">{children}</span>
      {sizes.map((s) => <span key={s} className="steady-size" aria-hidden>{s}</span>)}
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
  // The highlight moved by a key (or the list just opened): only then does the
  // list scroll to it. Under the mouse it would slide away from the pointer.
  const follow = useRef(true);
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
    follow.current = true;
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
    // A resize's target is the window (not a Node), which contains() rejects.
    const move = (e: Event) => !(e.target instanceof Node && list.current?.contains(e.target)) && place();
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
    if (open && follow.current) list.current?.children[active]?.scrollIntoView({ block: "nearest" });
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
      follow.current = true;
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
                onMouseEnter={() => { follow.current = false; setActive(i); }}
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
export function SearchBox({ value, onChange, placeholder = "검색", label, className }: { value: string; onChange: (v: string) => void; placeholder?: string; label?: string; className?: string }) {
  return <input className={`search ${className ?? ""}`} type="search" value={value} placeholder={placeholder} aria-label={label ?? placeholder} onChange={(e) => onChange(e.target.value)} />;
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
 * The body is not drawn at all while folded. Used by: features/settings (OptionsSection, TemplateSections), features/goals/GoalDetail.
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
