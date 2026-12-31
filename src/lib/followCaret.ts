import { keyboardHeight, safeInsets, TYPING } from "./safeArea";

/** Room left under the text being written, in CSS px: about one more line. */
const ROOM = 24;

/** Where the writing goes on: the line of the cursor in a rich text, else the whole box. */
function caretBox(el: Element): DOMRect {
  const sel = el.matches("[contenteditable]") ? window.getSelection() : null;
  const at = sel?.focusNode;
  if (!sel || !at || !el.contains(at)) return el.getBoundingClientRect();
  const caret = document.createRange();
  caret.setStart(at, sel.focusOffset);
  // An empty line has no text to measure: its own box, with the hint in it.
  return caret.getClientRects()[0] ?? (at instanceof Element ? at : at.parentElement ?? el).getBoundingClientRect();
}

/**
 * Scrolls whatever holds the box being written in, just enough to bring its cursor out from under
 * the keyboard; it stays where it is when `spare` px under the cursor are free already.
 */
function reveal(spare: number) {
  const el = document.activeElement;
  if (!el?.matches(TYPING)) return;
  const view = window.visualViewport;
  // The window reaches under the keyboard by the navigation bar's height (MainActivity.kt).
  const floor = (view ? view.offsetTop + view.height : window.innerHeight) - safeInsets().bottom;
  for (let box = el.parentElement; box; box = box.parentElement) {
    if (box.scrollHeight <= box.clientHeight || !/auto|scroll/.test(getComputedStyle(box).overflowY)) continue;
    const area = box.getBoundingClientRect();
    let bottom = Math.min(area.bottom, floor);
    // A save row that stays at the bottom of the screen lies over the text.
    for (const bar of box.querySelectorAll(".save-bar")) {
      const r = bar.getBoundingClientRect();
      if (r.top < bottom && r.bottom >= bottom) bottom = r.top;
    }
    const caret = caretBox(el);
    // A box of lines too tall to fit, seen in part: only the browser knows where in it the cursor
    // is, and shows that line as it is typed.
    if (caret.height > bottom - area.top && caret.top < bottom - ROOM && caret.bottom > area.top + ROOM) continue;
    let by = caret.bottom + spare > bottom ? caret.bottom + ROOM - bottom : 0;
    // Never past its own top, and back down to it when it is above the area.
    if (caret.top - by < area.top) by = caret.top - area.top;
    box.scrollTop += by;
  }
}

/**
 * Keeps the place being written in view while the on-screen keyboard is open, in every box of the
 * app: when the keyboard opens (the window gets shorter), when another box takes the focus, and when
 * the cursor moves to a line it hides. Older WebViews do the first by themselves (seen with 124 and
 * 138), newer ones leave the text covered in a dialog (seen with 145).
 * A page the user scrolled away stays there: closing the keyboard moves nothing.
 * Used by: main.tsx (Android only; a PC window has no such keyboard).
 */
export function followCaret() {
  let frame = 0;
  let spare = 0;
  const soon = (room: number) => {
    spare = Math.max(spare, room);
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      // Asked only here: trackFullHeight hears of the same resize. Without a keyboard (the phone
      // turned while reading) a box that kept the focus pulls nothing back.
      if (keyboardHeight() > 120) reveal(spare);
      spare = 0;
    });
  };
  const view = window.visualViewport;
  const size = () => ({ w: window.innerWidth, h: view?.height ?? window.innerHeight });
  let last = size();
  (view ?? window).addEventListener("resize", () => {
    const now = size();
    if (now.h < last.h || now.w !== last.w) soon(ROOM);
    last = now;
  });
  // A press on a line that is seen moves nothing.
  document.addEventListener("focusin", () => soon(0));
  document.addEventListener("selectionchange", () => {
    // Not a selection of several letters: "select all" would jump to its end.
    if (window.getSelection()?.isCollapsed !== false) soon(0);
  });
}
