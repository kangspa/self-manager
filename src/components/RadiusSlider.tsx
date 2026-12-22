import { RADIUS_MAX, setBlockRadius, useBlockRadius } from "../lib/blockRadius";

/**
 * The slider for how round text backgrounds and blocks are (lib/blockRadius):
 * 0 = square. No props: it sets the one shared value.
 * Used by: components/RichEditor (배경 색 pop-up), features/settings/GeneralSection.
 */
export function RadiusSlider() {
  const r = useBlockRadius();
  return (
    // The toolbar cancels mouse presses to keep the text selected; the slider needs them to be dragged.
    <label className="radius-slider" onMouseDown={(e) => e.stopPropagation()}>
      <span>모서리</span>
      <input type="range" min={0} max={RADIUS_MAX} value={r} aria-valuetext={r ? `${r}픽셀` : "각지게"} onChange={(e) => setBlockRadius(Number(e.target.value))} />
      <span className="tabnum">{r}px</span>
    </label>
  );
}
