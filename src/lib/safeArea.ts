/**
 * The safe-area insets (status bar on top, navigation bar at the bottom) in
 * CSS px, read through a hidden probe element since env() is not readable
 * from script. On an edge-to-edge Android WebView the window reaches under
 * both bars, so innerHeight alone would let a popup hide behind them.
 * Used by: placePopup below, components/MultiFilter, components/ui (OptionSelect).
 */
export function safeInsets(): { top: number; bottom: number } {
  const probe = document.createElement("div");
  probe.style.cssText =
    "position:fixed;left:0;top:0;width:0;visibility:hidden;pointer-events:none;" +
    "padding-top:env(safe-area-inset-top,0px);padding-bottom:env(safe-area-inset-bottom,0px)";
  document.body.appendChild(probe);
  const cs = getComputedStyle(probe);
  const out = { top: parseFloat(cs.paddingTop) || 0, bottom: parseFloat(cs.paddingBottom) || 0 };
  probe.remove();
  return out;
}

/**
 * For how long after a popup opens by a long press a press outside it does
 * not close it, in ms. On a phone the popup opens while the finger is still
 * down; the WebView's own long-press handling can then still send events for
 * that same press, aimed at whatever is under the finger by then.
 * Used by: features/home/Home (widget menu), features/ledger/Dashboard (bar breakdown).
 */
export const POPUP_GRACE_MS = 500;

/**
 * Places a fixed popup of the measured size near the press point (x, y) so
 * all of it stays in the visible area: below the point, or above it when
 * there is no room below, then clamped to the edges. The visible area is the
 * visual viewport minus the system bars, so it does not depend on whether the
 * keyboard is open (adjustResize already shrinks the WebView for it).
 * Used by: features/home/Home (widget menu), features/ledger/Dashboard (bar breakdown).
 */
export function placePopup(el: HTMLElement, x: number, y: number) {
  const M = 8;
  const vv = window.visualViewport;
  const ins = safeInsets();
  const minX = (vv?.offsetLeft ?? 0) + M;
  const maxX = (vv ? vv.offsetLeft + vv.width : window.innerWidth) - M;
  const minY = (vv?.offsetTop ?? 0) + ins.top + M;
  const maxY = (vv ? vv.offsetTop + vv.height : window.innerHeight) - ins.bottom - M;
  const { width: w, height: h } = el.getBoundingClientRect();
  const left = Math.max(minX, Math.min(x, maxX - w));
  let top = y + h <= maxY ? y : y - h;
  top = Math.max(minY, Math.min(top, maxY - h));
  el.style.left = `${left}px`;
  el.style.top = `${top}px`;
}

/** The boxes that bring up the on-screen keyboard. Used by: below, lib/followCaret. */
export const TYPING = "input:not([type='checkbox'], [type='radio'], [type='range'], [type='date']), textarea, [contenteditable='true']";

/**
 * Keeps the CSS variable --full-h: the window's height without the on-screen
 * keyboard, in px (system bars included, like 100dvh). The keyboard makes the WebView (and 100dvh)
 * shorter; boxes sized to the screen (the home grid, an empty diary page) use
 * this height instead, so they do not shrink under the finger that tapped them.
 * And the attribute data-keyboard on <html> while that keyboard is open: the
 * bottom menu bar makes room then (styles.css).
 * Used by: main.tsx (Android only; a PC window has no such keyboard).
 */
export function trackFullHeight() {
  let width = 0;
  const set = () => {
    // Shorter while a text is being edited = the keyboard. Any other change
    // (rotation, split screen) counts.
    const typing = document.activeElement?.matches(TYPING);
    if (typing && window.innerWidth === width && window.innerHeight <= full) return;
    // Turned with the keyboard open: the height without it is the width from before.
    const turned = typing && width > 0 && Math.abs(window.innerWidth - full) < 2;
    full = turned ? Math.max(window.innerHeight, width) : window.innerHeight;
    width = window.innerWidth;
    document.documentElement.style.setProperty("--full-h", `${full}px`);
  };
  set();
  window.addEventListener("resize", () => {
    set();
    document.documentElement.toggleAttribute("data-keyboard", keyboardHeight() > 120);
  });
  // The keyboard can be closed while the box keeps the focus: a change made then is read once it loses it.
  window.addEventListener("focusout", () => setTimeout(set, 500));
}
// The height last stored in --full-h (0 on a PC).
let full = 0;

/** How much of the window the on-screen keyboard takes now, in px (0 on a PC). Used by: lib/keepScroll, lib/followCaret. */
export const keyboardHeight = () => Math.max(0, full - window.innerHeight);
