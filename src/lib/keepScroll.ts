import type { SyntheticEvent } from "react";
import { keyboardHeight } from "./safeArea";

/**
 * Keeps the page scrolled where it is when a press makes it shorter (another
 * tab, a folded card, a filter). Without it a page shorter than its scroll
 * position is scrolled back up by the browser, and the tab or card head just
 * pressed jumps down the screen.
 *
 * The click handler (capture phase) of the page scroller, .content: on every
 * press, before what it changes is drawn, the page's (last) outer element gets
 * the least height that still reaches the bottom of the window from here. A
 * page that is not scrolled reserves nothing. Presses in a dialog or pop-up the
 * page opened count too (React passes them up through the page).
 * Used by: app/App (Shell).
 */
export function keepScroll(e: SyntheticEvent<HTMLElement>) {
  const page = e.currentTarget;
  const el = page.lastElementChild;
  // The chat does not scroll here, and the home grid sets its own height.
  if (!(el instanceof HTMLElement) || page.classList.contains("full") || page.classList.contains("home-content")) return;
  const box = el.getBoundingClientRect();
  const top = page.getBoundingClientRect().top;
  // What stands below the element (the page's bottom padding).
  const below = page.scrollHeight - page.scrollTop - (box.bottom - top);
  // The press may close the on-screen keyboard, which makes the window taller.
  const need = page.clientHeight + keyboardHeight() - (box.top - top) - below;
  el.style.minHeight = page.scrollTop > 0 && need > 0 ? `${Math.ceil(need)}px` : "";
}

/**
 * Sends the page back to its top, for another page or another day: the height
 * keepScroll reserved goes too, or a short page could be scrolled into blank space.
 * Used by: app/App (Shell), components/Period (openDay).
 */
export function toTop() {
  const page = document.querySelector<HTMLElement>(".content");
  if (!page) return;
  if (page.lastElementChild instanceof HTMLElement) page.lastElementChild.style.minHeight = "";
  page.scrollTop = 0;
}
