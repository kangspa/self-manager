import { ComponentType, lazy, useState } from "react";

/*
 * Code that is not part of the start bundle but is fetched quietly while the
 * app is idle, so that opening it draws it at once: no "불러오는 중…" and no
 * plain stand-in that jumps into the real thing a moment later.
 * Used by: app/App (the menu pages), components/RichText (the editor).
 */

/** Runs `fn` when the page has nothing to do (at the latest after 3 seconds). */
export const whenIdle: (fn: () => void) => void =
  "requestIdleCallback" in window ? (fn) => void requestIdleCallback(fn, { timeout: 3000 }) : (fn) => void setTimeout(fn, 500);

/**
 * Like React's lazy(), with a `preload()`: once the code is there, the
 * component is drawn directly. (lazy() alone still shows the Suspense fallback
 * for a frame the first time, even when its code was fetched before.)
 */
export function preloadable<P extends object>(load: () => Promise<{ default: ComponentType<P> }>) {
  let ready: ComponentType<P> | null = null;
  const get = () =>
    load().then((m) => {
      ready = m.default;
      return m;
    });
  const Lazy = lazy(get) as unknown as ComponentType<P>;
  function Preloadable(props: P) {
    // Decided once per mount: swapping the component later would remount it.
    const [Ready] = useState<ComponentType<P> | null>(() => ready);
    return Ready ? <Ready {...props} /> : <Lazy {...props} />;
  }
  // A failed early load is not an error: opening the component tries again.
  Preloadable.preload = () => get().then(() => undefined, () => undefined);
  return Preloadable;
}
