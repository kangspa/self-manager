/**
 * The safe-area insets (status bar on top, navigation bar at the bottom) in
 * CSS px, read through a hidden probe element since env() is not readable
 * from script. On an edge-to-edge Android WebView the window reaches under
 * both bars, so innerHeight alone would let a popup hide behind them.
 * Used by: features/home/Home (widget menu), components/MultiFilter, components/ui (OptionSelect).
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
